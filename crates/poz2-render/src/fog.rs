//! Dynamic 3D fog-of-war shroud and world territory overlay.
//!
//! Two sheets, each with its own 512×512 texture (bilinear, clamp-to-edge). M82: they
//! used to be one 96-quad sheet 0.48 m over the ground, so the sector borders floated at
//! knee height (and slid over walls as the camera moved), and the sheet dipped under the
//! water of every deep pool and under the lip of every steep bank, where the fog then
//! showed sharp-edged bright cutouts.
//!
//! * Territory (bottom, [`build_territory_mesh`]): a mesh of the terrain's own triangles
//!   under the border lines only, [`TERRITORY_LINE_LIFT_M`] over the ground (and over the
//!   water where the ground is flooded). Sector borders only, the way retail draws them on the
//!   battlefield (M31, JD: "sectors should be shaded on minimap, but not on map, just
//!   the borders"). Thin dashed neutral and owned borders, the twin stripes of the front between
//!   the two teams and a solid cut-off border that pulses; the ground inside a sector
//!   carries no tint. The shaded sectors live on the minimap and tactical map
//!   (`minimap.rs`). The 2 m `TRTY` cells are smoothed into rounded shapes
//!   ([`smooth_sectors`]) and every border is anti-aliased, so no staircase of grid
//!   cells shows. The layer is cached and repainted only when ownership or supply
//!   changes; the cut-off pulse rewrites only its own border texels.
//! * Fog (top, [`build_shroud_mesh_over`]): unseen ground is shrouded. The sheet rides
//!   [`SHROUD_LIFT`] over the highest visible surface around each of its vertices (ground,
//!   ice or water, [`SurfaceGrid`]), so nothing it should darken reaches through it and it
//!   never passes under a water sheet. The sheet is the sim's own sight (BUG-100):
//!   every circle of `SimWorld::team_sight_circles`, cut by smoke, hedgerows, tall walls
//!   and houses exactly where `SimWorld::is_point_revealed_to_team` cuts it (squads and
//!   the HQ stop at all of them, static sources and lingers see through smoke, recon,
//!   planes and flares see from above). Smoke, walls and houses are tested per texel with
//!   the sim's own segment rules (BUG-286, `SimWorld::sight_blockers`), bocage centre
//!   lines with sight rays. Ridgelines hide nothing, because the sim's sight ignores
//!   them: ground the sheet clears is ground the sim reveals. Each circle
//!   has a 3.5 m soft rim and a 5-tap separable binomial blur, so sight edges and
//!   shadows have no pixel steps.
//!
//! Vision is rebuilt on every sim tick (BUG-234), with a 14 Hz fallback while the sim
//! does not step. A rebuild with no changed input is skipped, a squad
//! that has not moved reuses its cached footprint, and squads that moved cast their
//! rays in parallel.
//! Ground that leaves sight fades back under the shroud over [`LINGER_SECS`]. M87: that is
//! all the memory the sheet has of its own. The 3.8 s a team goes on seeing where its men
//! walked or fell are the sim's (`SimWorld::fow_lingers`), units there included; the sheet
//! used to hold the ground lit for 3.8 s *more*, over enemies the sim no longer showed.
//! While the ground fades, whoever stands on it is drawn too ([`FogShroudState::lit`]).
//! The eased mask uploads at 30 Hz.
//! In observer mode the fog layer fades out and the territory layer stays.

use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use poz2_map::{ScenarioMap, TerritoryGrid};
use poz2_sim::visibility::fog_of_war::{SightCircle, SightSource};
use poz2_sim::visibility::true_sight::SightBlocker;
use poz2_sim::{SimWorld, SquadId};
// Every sight circle comes from the sim (BUG-100, `SimWorld::team_sight_circles`): the
// shroud clears exactly what `SimWorld::is_point_revealed_to_team` reveals, so an enemy
// standing in visually clear fog is always one the sim sees. Test-only helpers below still
// name the Milestone 35 radii to check that agreement.
#[cfg(test)]
use poz2_sim::visibility::static_vision::{building_vision_m, POINT_VISION_M};

use crate::engine_helpers::pixels;
use crate::lobby::ReplayPlaybackState;
use crate::{FogPov, SimResource, accessibility};

/// Shroud texture size. On a 256-512 m map one texel is 0.5-1 m, and bilinear
/// filtering plus [`soften_patch`] keep circles round at any zoom.
const TEX_WIDTH: usize = 512;
const TEX_HEIGHT: usize = 512;
/// Texel of the territory lines, fine enough for the 0.44 m line and its dashes. On the
/// shroud's own grid a texel of a large map is a metre, and the dashes of the neutral borders
/// smeared into white blobs that read as mist on the ground.
const TERRITORY_TEXEL_M: f32 = 0.4;
/// Most texels along the longer side of that layer: a cut-off border pulses in it 15 times a
/// second, and each step uploads the whole of it.
const TERRITORY_TEX_MOST: f32 = 1024.0;
/// Quads across the playable area. 96×96 follows the heightfield without a huge mesh.
const MESH_SEGMENTS: usize = 96;
/// Lift of the fog sheet above the visible surface. Road ribbons sit at +0.02 m and
/// decals at +0.015 m; 0.48 m also keeps grass, rubble and other low clutter under the
/// shroud. M82: each vertex takes the highest surface within one sheet step
/// ([`SurfaceGrid::max_in`]), so the lift is a floor, never eaten by a bank or a pool.
const SHROUD_LIFT: f32 = 0.48;
/// M82: lift of the territory border lines above the ground they are draped on. The
/// line mesh uses the terrain's own vertices and triangles, so this only has to beat
/// depth precision; the lines then lie on the ground like the decals (+0.015 m) and run
/// under walls and props instead of floating at knee height.
pub(crate) const TERRITORY_LINE_LIFT_M: f32 = 0.03;
/// Blend order of the territory lines: after the water sheets (3), before the fog (8),
/// which therefore still darkens them.
const TERRITORY_DEPTH_BIAS: f32 = 5.0;
/// Extra depth bias so the sheet still wins against road ribbons (bias 2) and decals
/// (bias 1) where the lift alone z-fights at a grazing camera.
const SHROUD_DEPTH_BIAS: f32 = 8.0;
/// Unseen ground. A deep, cool slate shroud: dark enough that the fog boundary is unmistakable,
/// a shade off black so roads, snow and water sink into one colour under it.
const FOG_ALPHA: f32 = 0.88;
const SHROUD_RGB: [u8; 3] = [13, 18, 26];
/// Subtle cool-blue rim tint right on the vision frontier for a crisp CoH2 fog edge.
const EDGE_RGB: [u8; 3] = [40, 46, 55];
/// Soft rim of every sight circle: full clear inside `radius - FEATHER_M`, full fog at
/// `radius`, a smoothstep between. 3.5 m reads as a soft, anti-aliased edge.
const FEATHER_M: f32 = 3.5;
/// Fallback vision mask refresh, about 14 Hz, for frames where the sim does not step
/// (pause, replay seek). While the sim runs the mask is rebuilt on every sim tick, in
/// the same frame as the tick (BUG-234).
const VISION_INTERVAL: f32 = 1.0 / 14.0;
/// Rate at which a cell entering live sight clears (BUG-234). With
/// `1 - exp(-rate * t)` the reveal is 98 % done 0.09 s after the sim tick that saw the
/// ground, so the shroud never trails a moving unit or a newly spotted enemy. Cells
/// leaving sight are governed by the linger memory and the slower [`LERP_RATE`].
const REVEAL_RATE: f32 = 45.0;
/// Exponential ease speed toward the displayed target, per second.
const LERP_RATE: f32 = 10.0;
/// Seconds between eased shroud uploads (30 Hz). Easing and re-uploading the 512² mask
/// on every 140 Hz frame would cost a megabyte upload and a bind group rebuild per
/// frame; at 30 Hz the frontier and the linger fade still glide.
const EASE_INTERVAL: f32 = 1.0 / 30.0;
/// Unveiled ground stays remembered this long after live sight leaves the cell: just the
/// fade back into the shroud, on a smoothstep. The sim's own linger comes before it.
const LINGER_SECS: f32 = 0.8;
/// Share of the full shroud below which ground reads as lit ([`FogShroudState::lit`]): the
/// middle of every soft rim, a metre or two inside the sim's own edge of sight.
const LIT_SHARE: f32 = 0.5;
/// Half-width in texels of the binomial blur on the live sight mask.
const SOFTEN_RADIUS: usize = 2;
/// 5-tap binomial (`[1, 4, 6, 4, 1] / 16`), run once along x and once along z.
const SOFTEN_WEIGHTS: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];

/// Sight rays cast around each squad.
const LOS_RAYS: usize = 256;
/// Bits per ray. A ray's step grows past `LOS_MIN_STEP_M * LOS_STEPS` metres of sight.
const LOS_STEPS: usize = 64;
const LOS_MIN_STEP_M: f32 = 1.25;
/// Eye and target heights for the ridge test. A bump lower than the target never hides it.
const EYE_HEIGHT_M: f32 = 2.2;
const TARGET_HEIGHT_M: f32 = 1.6;
/// A squad always sees the ground right around it, even inside smoke.
const NEAR_SIGHT_M: f32 = 4.0;
/// Rays see this far into a wall so the ground hugging the facade is not black.
const WALL_REVEAL_M: f32 = 1.0;
/// Each heavy-hedgerow sight wall runs this far past its segment's ends, so the
/// seams between chained bocage segments leak no sight. The sim's direct-fire check
/// extends its hedge lines by the same `poz2_sim::HEDGEROW_LOS_SEAM_M`.
const HEDGE_SEAM_M: f32 = 0.35;
/// Rays see this far past a hedgerow's centre line: the hedge itself shows, the
/// ground behind it stays in shadow.
const HEDGE_REVEAL_M: f32 = 0.5;
/// Side of one bucket in the hedgerow sight-blocker grid ([`HedgeBlockers`]).
const HEDGE_CELL_M: f32 = 16.0;
/// Cap on buckets per axis, so a stray far-off prop cannot blow up the grid.
const HEDGE_MAX_CELLS: usize = 256;

const CUTOFF_RGB: [u8; 3] = [236, 148, 56];
/// Sector border strokes (M30): crisp retail line colours, a clean light grey for
/// neutral ground; M71: the steel blue and dark red of `attrib/ui_territory`, blue for the
/// local player's team and red for the other.
const NEUTRAL_BORDER_RGB: [u8; 3] = [218, 222, 226];
const BORDER_TEAM0_RGB: [u8; 3] = [90, 130, 180];
const BORDER_TEAM1_RGB: [u8; 3] = [200, 0, 0];
/// How bright the unlit line sheet is drawn, against its own colours: full strength is a light
/// source in the shade of a wood or on a wet dock, this is paint on the ground. One factor for
/// every line and both palettes, so no hue moves against another.
const TERRITORY_PAINT: f32 = 0.62;
const BORDER_TEAM_ALPHA: f32 = 0.62;
const BORDER_FRONT_ALPHA: f32 = 0.82;
const BORDER_CUTOFF_ALPHA: f32 = 0.82;
const BORDER_NEUTRAL_ALPHA: f32 = 0.42;
/// Half-width of a sector border line on the ground: a crisp 0.44 m retail line (M30;
/// it was a 1 m line held at least two texels wide, which bilinear sampling smeared
/// into a 2.5-3 m milky band). Never under [`BORDER_MIN_HALF_PX`]: on a 1 m texel the
/// line is one texel of box-filtered coverage, so it stays continuous but thin.
const BORDER_HALF_M: f32 = 0.22;
const BORDER_MIN_HALF_PX: f32 = 0.5;
/// #84: a front is two solid stripes, one on each owner's ground: how far the middle of each
/// lies from the shared edge. No retail field sets it (`ui_territory` has one line per owner).
/// Never under [`BORDER_TWIN_MIN_OFFSET_PX`], so the two colours keep texels of their own.
const BORDER_TWIN_OFFSET_M: f32 = 0.40;
const BORDER_TWIN_MIN_OFFSET_PX: f32 = 0.75;
/// World-space dash of the neutral and owned sector borders: 2.2 m drawn, 1.4 m gap,
/// measured along the border. Fronts and cut-off borders stay solid warnings.
pub(crate) const BORDER_DASH_ON_M: f32 = 2.2;
pub(crate) const BORDER_DASH_GAP_M: f32 = 1.4;
/// Cut-off border pulse (M31): the solid orange warning line breathes between
/// [`CUTOFF_PULSE_MIN`] and full strength once every [`CUTOFF_PULSE_SECS`].
const CUTOFF_PULSE_SECS: f32 = 1.2;
const CUTOFF_PULSE_MIN: f32 = 0.35;
/// The pulse re-uploads the sheet at most this often (15 Hz), and only while a
/// cut-off border is on the map.
const CUTOFF_PULSE_INTERVAL: f32 = 1.0 / 15.0;
/// Radius of the capture circle that is drawn: the one the simulation counts in (#142).
pub(crate) use poz2_sim::POINT_CAPTURE_RADIUS_M as CAPTURE_RADIUS_M;
/// Half-width of the dark backing band painted under every capture circle, so the
/// 3D ring always has contrast over any ground.
const CAPTURE_HALO_HALF_M: f32 = 0.7;
const CAPTURE_HALO_RGB: [u8; 3] = [10, 9, 8];
const CAPTURE_HALO_ALPHA: f32 = 0.42;

/// Width of one box pass of the territory smoothing kernel. Three separable box
/// passes of this width make a quadratic B-spline 6 m across, enough to round the
/// 2 m `TRTY` staircase into smooth curves while keeping each sector's shape.
pub(crate) const SECTOR_BOX_M: f32 = 2.0;

/// Which POV the smoothed mask currently belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewLatch {
    /// No team mask yet. Alphas start fully shrouded and ease open.
    Unseen,
    Active(u8),
    /// Observer mode. The last team's mask is kept so returning to it can resume.
    Hidden(u8),
}

/// Smoothed fog-of-war texture and the mesh that displays it.
#[derive(Resource)]
pub struct FogShroudState {
    pub image_handle: Handle<Image>,
    /// The sheet's material. Touched on every upload, see [`upload`].
    pub material_handle: Handle<StandardMaterial>,
    /// Height of the sheet over the playable map ([`sheet_height_grid`]), for the shade on what
    /// stands through it ([`crate::fog_shade`]).
    pub(crate) sheet_heights: Handle<Image>,
    /// M82: texture, material and mesh of the ground-hugging territory line sheet.
    territory_image: Handle<Image>,
    territory_material: Handle<StandardMaterial>,
    territory_mesh: Handle<Mesh>,
    /// Hash of the capture points the line mesh was built for (`None`: not built yet).
    territory_mesh_key: Option<u64>,
    /// The next territory upload rewrites every texel, not only the pulsing alphas.
    territory_repaint: bool,
    /// Visible surface (ground, ice or water) at every heightfield vertex.
    surface: SurfaceGrid,
    pub redraw_timer: f32,
    /// Sim tick the vision mask was last rebuilt for; a new tick rebuilds at once.
    last_sim_tick: Option<u64>,
    /// Time banked toward the next eased upload, see [`EASE_INTERVAL`].
    pub ease_timer: f32,
    pub width: usize,
    pub height: usize,
    /// Per-cell opacity, `0.0` clear through `FOG_ALPHA` unseen, eased every upload.
    pub current_alpha: Vec<f32>,
    /// Live sight opacity from the last vision rebuild, soft rims and blur included.
    target_alpha: Vec<f32>,
    /// Seconds of unveiled memory left in each cell. Refreshed to [`LINGER_SECS`]
    /// while the cell is in live sight, then counted down. Gameplay reads it through
    /// [`FogShroudState::reveals`].
    pub linger_secs: Vec<f32>,
    /// Display memory: the clearest visibility (`0..=1`) the cell showed lately...
    seen_vis: Vec<f32>,
    /// ...and how many seconds ago. See [`linger_fade`].
    seen_age: Vec<f32>,
    /// Cells inside a live sight circle this vision rebuild: units, buildings,
    /// owned points, recon, flares and explosions. Line-of-sight shadows are not set.
    actively_visible: Vec<bool>,
    /// Cells inside some squad's sight radius whose rays are all blocked.
    los_shadow: Vec<bool>,
    /// Hash of every input of the last vision rebuild; an identical rebuild is skipped.
    vision_inputs: Option<u64>,
    /// M86: the masks lie open for the observer; nothing to clear until a team looks again.
    open_for_observer: bool,
    /// M86: every cell shows what it should and no memory is ageing. Until the sight changes
    /// there is nothing to ease, so a quiet scene costs no pass over the cells.
    settled: bool,
    /// Per-squad sight footprints, reused while the squad and the occluders stay put.
    sight_cache: HashMap<SquadId, CachedSight>,
    /// Softened footprints of plain circles (buildings, points, recon...), by centre and
    /// radius, kept while they are stamped each rebuild.
    circle_cache: HashMap<(u32, u32, u32), (u32, StampPatch)>,
    /// Footprints of static ground sight sources with a heavy hedgerow in reach (the sim
    /// stops their sight at the hedge), by centre and radius, with the hedge signature
    /// they were cast for.
    static_ray_cache: HashMap<(u32, u32, u32), (u64, StampPatch)>,
    /// During a rebuild, the plain circles stamped so far (keys into `circle_cache`).
    collect_circles: Option<Vec<(u32, u32, u32)>>,
    sight_generation: u32,
    /// Intact heavy hedgerows as bucketed sight walls, rebuilt only when one breaks.
    hedges: HedgeBlockers,
    /// Standing hedges, walls and houses that cut ground sight (BUG-286).
    true_sight: TrueSightBoxes,
    /// Straight-alpha territory layer under the fog.
    territory: Vec<[u8; 4]>,
    territory_dirty: bool,
    /// The colorblind palette, owner and supply of every sector plus the capture points the
    /// layer was painted for. The layer repaints only when this changes.
    territory_key: Vec<u8>,
    /// Cut-off border texels of the layer and their full-strength alpha, which the
    /// pulse ([`pulse_cutoff_borders`]) scales. Empty when no sector is cut off.
    cutoff_texels: Vec<(u32, u8)>,
    /// Seconds into the cut-off pulse, and time banked toward its next upload.
    cutoff_phase: f32,
    cutoff_timer: f32,
    /// Smoothed sector shapes per texel. Empty when the map has no territory grid.
    sectors: SmoothSectors,
    /// Sector ids present on the sheet, ascending.
    sector_ids: Vec<u8>,
    playable_width: f32,
    playable_height: f32,
    latch: ViewLatch,
    /// Opacity of the off-map skirt: the unseen shroud while a team looks, easing
    /// clear for the observer. Painted into the sheet's outer texel ring, which the
    /// clamp-to-edge sampler stretches over the whole skirt ([`paint_offmap_ring`]).
    offmap_alpha: f32,
}

impl FogShroudState {
    /// True when `(x, z)` lies in a line-of-sight shadow: inside a squad's sight
    /// radius but behind a building, smoke or a ridge, and seen by nobody else.
    /// Enemies standing there are hidden even when the sim's radius check sees them, but
    /// never while the sheet still shows the ground lit (M87).
    pub fn in_sight_shadow(&self, x: f32, z: f32) -> bool {
        match world_to_cell(
            x,
            z,
            self.playable_width,
            self.playable_height,
            self.width,
            self.height,
        ) {
            Some(cell) => self.los_shadow.get(cell).copied().unwrap_or(false) && !self.cell_lit(cell),
            None => false,
        }
    }

    /// Metres the sheet covers, centred on the origin.
    pub(crate) fn playable_size(&self) -> Vec2 {
        Vec2::new(self.playable_width, self.playable_height)
    }

    /// M87: whether the sheet shows the ground at `(x, z)` lit this frame, read from the
    /// very opacities on screen. Whatever a team sees in the open must be drawn there:
    /// the sim forgets ground between two frames, the sheet takes [`LINGER_SECS`] to
    /// darken it, and an enemy who vanished first left lit, empty ground behind.
    pub fn lit(&self, x: f32, z: f32) -> bool {
        world_to_cell(x, z, self.playable_width, self.playable_height, self.width, self.height)
            .is_some_and(|cell| self.cell_lit(cell))
    }

    fn cell_lit(&self, cell: usize) -> bool {
        self.current_alpha.get(cell).is_some_and(|a| *a < FOG_ALPHA * LIT_SHARE)
    }

    /// True when the point of view sees `(x, z)` now or still remembers it (linger).
    /// Points off the fog texture count as seen.
    pub fn reveals(&self, x: f32, z: f32) -> bool {
        match world_to_cell(
            x,
            z,
            self.playable_width,
            self.playable_height,
            self.width,
            self.height,
        ) {
            Some(cell) => {
                self.actively_visible.get(cell).copied().unwrap_or(true)
                    || self.linger_secs.get(cell).is_some_and(|l| *l > 0.0)
            }
            None => true,
        }
    }

    fn geom(&self) -> SheetGeom {
        SheetGeom {
            pw: self.playable_width,
            ph: self.playable_height,
            width: self.width,
            height: self.height,
        }
    }

    /// Fresh, fully shrouded state for a `width × height` sheet over a `pw × ph` rect.
    fn blank(
        pw: f32,
        ph: f32,
        width: usize,
        height: usize,
        image_handle: Handle<Image>,
        material_handle: Handle<StandardMaterial>,
    ) -> Self {
        let cells = width * height;
        Self {
            image_handle,
            material_handle,
            sheet_heights: Handle::default(),
            territory_image: Handle::default(),
            territory_material: Handle::default(),
            territory_mesh: Handle::default(),
            territory_mesh_key: None,
            territory_repaint: true,
            surface: SurfaceGrid::default(),
            // First update rebuilds the mask immediately, then holds the 14 Hz cadence.
            redraw_timer: VISION_INTERVAL,
            last_sim_tick: None,
            ease_timer: 0.0,
            width,
            height,
            current_alpha: vec![FOG_ALPHA; cells],
            target_alpha: vec![FOG_ALPHA; cells],
            linger_secs: vec![0.0; cells],
            seen_vis: vec![0.0; cells],
            seen_age: vec![LINGER_SECS; cells],
            actively_visible: vec![false; cells],
            los_shadow: vec![false; cells],
            vision_inputs: None,
            open_for_observer: false,
            settled: false,
            sight_cache: HashMap::new(),
            circle_cache: HashMap::new(),
            static_ray_cache: HashMap::new(),
            collect_circles: None,
            sight_generation: 0,
            hedges: HedgeBlockers::default(),
            true_sight: TrueSightBoxes::default(),
            territory: vec![[0u8; 4]; cells],
            territory_dirty: true,
            territory_key: Vec::new(),
            cutoff_texels: Vec::new(),
            cutoff_phase: 0.0,
            cutoff_timer: 0.0,
            sectors: SmoothSectors::default(),
            sector_ids: Vec::new(),
            playable_width: pw,
            playable_height: ph,
            latch: ViewLatch::Unseen,
            offmap_alpha: FOG_ALPHA,
        }
    }
}

#[cfg(test)]
/// Where a squad sees from and how far: exactly its circle in
/// [`SimWorld::team_sight_circles`] (the squad's own position, garrisoned or not) and the
/// sim's [`SimWorld::effective_sight_radius`], which already adds
/// `poz2_sim::GARRISON_SIGHT_BONUS_M` to a garrisoned squad, so the fog sheet and the
/// sim's spotting agree to the metre (BUG-100).
pub(crate) fn squad_sight_origin(world: &SimWorld, sq: &poz2_sim::Squad) -> (f32, f32, f32) {
    (sq.x, sq.z, world.effective_sight_radius(sq))
}

/// Marker for the shroud sheet.
#[derive(Component)]
pub struct FogShroudMesh;

/// Marker for the ground-hugging territory line sheet (M82).
#[derive(Component)]
pub struct TerritoryLineMesh;

/// Build the lifted terrain sheet, the dynamic shroud image, and its unlit material.
///
/// On a winter map pass the frozen basins' `ice`: the sheet then rides over the
/// ice instead of the sunken lakebed, so fog still covers a lake.
pub fn spawn_fog_shroud_over_ice(
    commands: &mut Commands,
    map: &ScenarioMap,
    ice: Option<&crate::terrain::IceSheetLayout>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> FogShroudState {
    let playable_width = map.info.playable_width.max(32.0);
    let playable_height = map.info.playable_height.max(32.0);
    let width = TEX_WIDTH;
    let height = TEX_HEIGHT;
    let current_alpha = vec![FOG_ALPHA; width * height];

    // M82: the fog texture carries the fog only; the territory lines have their own.
    let mut bytes = paint_bytes(&current_alpha, &[]);
    paint_offmap_ring(&mut bytes, width, height, FOG_ALPHA);
    let mut image = Image::new(
        Extent3d {
            width: width as u32,
            height: height as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.label = Some("fog of war");
    image.sampler = shroud_sampler();
    let image_handle = images.add(image);

    let surface = SurfaceGrid::build(map, ice);
    let mesh = meshes.add(build_shroud_mesh_over(map, &surface, playable_width, playable_height));
    let material = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(image_handle.clone()),
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        cull_mode: None,
        // Scene distance-fog would wash the slate-black shroud out to a grey haze.
        fog_enabled: false,
        depth_bias: SHROUD_DEPTH_BIAS,
        perceptual_roughness: 1.0,
        metallic: 0.0,
        ..default()
    });

    commands.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(material.clone()),
        Transform::IDENTITY,
        Visibility::Visible,
        bevy::light::NotShadowCaster,
        FogShroudMesh,
    ));

    // M82: the territory lines lie on the ground, on a mesh of their own that is filled
    // in once the capture points are known ([`sync_territory_mesh`]).
    let (line_w, line_h) = territory_texels(playable_width, playable_height);
    let mut territory_image = Image::new(
        Extent3d {
            width: line_w as u32,
            height: line_h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0u8; line_w * line_h * 4],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    territory_image.texture_descriptor.label = Some("territory lines");
    territory_image.sampler = shroud_sampler();
    let territory_image = images.add(territory_image);
    let territory_mesh = meshes.add(territory_placeholder_mesh());
    let territory_material = materials.add(StandardMaterial {
        base_color: Color::linear_rgb(TERRITORY_PAINT, TERRITORY_PAINT, TERRITORY_PAINT),
        base_color_texture: Some(territory_image.clone()),
        unlit: true,
        alpha_mode: AlphaMode::Blend,
        cull_mode: None,
        fog_enabled: false,
        depth_bias: TERRITORY_DEPTH_BIAS,
        perceptual_roughness: 1.0,
        metallic: 0.0,
        ..default()
    });
    commands.spawn((
        Mesh3d(territory_mesh.clone()),
        MeshMaterial3d(territory_material.clone()),
        Transform::IDENTITY,
        Visibility::Visible,
        bevy::light::NotShadowCaster,
        // The mesh is swapped in later; its first bounds are the placeholder's.
        bevy::camera::visibility::NoFrustumCulling,
        TerritoryLineMesh,
        crate::ground_sheets::LiesOnGround,
        // Leaves with the map, like the fog sheet.
        crate::MapScopedEntity,
        // Shell craters re-seat the lines on the dug ground, like the decals.
        crate::terrain::TerrainOverlaySurface { kind: crate::terrain::TerrainOverlayKind::Decal },
    ));

    let mut state = FogShroudState::blank(
        playable_width,
        playable_height,
        width,
        height,
        image_handle,
        material,
    );
    let heights = sheet_height_grid(&surface, playable_width, playable_height);
    state.sheet_heights = images.add(crate::fog_shade::height_image(&heights, MESH_SEGMENTS + 1));
    state.territory_image = territory_image;
    state.territory_material = territory_material;
    state.territory_mesh = territory_mesh;
    state.surface = surface;
    if let Some(grid) = map.territory.as_ref() {
        state.sectors = sheet_sectors(grid, playable_width, playable_height, line_w, line_h);
        state.sector_ids = state.sectors.present();
    }
    state
}

/// Width and height of the territory line texture on a map of `pw` by `ph` metres. Its texels
/// are square: the lines are measured in them.
fn territory_texels(pw: f32, ph: f32) -> (usize, usize) {
    let texel = TERRITORY_TEXEL_M.max(pw.max(ph) / TERRITORY_TEX_MOST);
    ((pw / texel).round() as usize, (ph / texel).round() as usize)
}

/// Smoothed sectors for the territory lines: texel centres span the playable rect.
fn sheet_sectors(
    grid: &TerritoryGrid,
    pw: f32,
    ph: f32,
    width: usize,
    height: usize,
) -> SmoothSectors {
    let mut sectors = smooth_sectors(grid, pw, ph, width, height, SECTOR_BOX_M, |px, py| {
        Some((
            -pw * 0.5 + (px as f32 + 0.5) / width as f32 * pw,
            -ph * 0.5 + (py as f32 + 0.5) / height as f32 * ph,
        ))
    });
    measure_borders(&mut sectors, pw / width.max(1) as f32);
    sectors
}

/// Work out how far along its border each texel of a line lies, from one end of the border to
/// the other. The dashes are laid out by it. Measured along a compass direction instead, they
/// fell apart into beads wherever a border ran between two of those.
fn measure_borders(s: &mut SmoothSectors, texel_m: f32) {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    /// Steps to the texels round about, and their lengths in thousandths of a texel. With the
    /// knight's moves a slanting border comes out no more than three hundredths too long.
    const STEPS: [(isize, isize, u32); 16] = {
        const D: u32 = 1414;
        const K: u32 = 2236;
        [
            (1, 0, 1000), (-1, 0, 1000), (0, 1, 1000), (0, -1, 1000),
            (1, 1, D), (1, -1, D), (-1, 1, D), (-1, -1, D),
            (1, 2, K), (1, -2, K), (-1, 2, K), (-1, -2, K),
            (2, 1, K), (2, -1, K), (-2, 1, K), (-2, -1, K),
        ]
    };
    let (w, h) = (s.width, s.height);
    // The stroke and its soft rim, and half a texel more to hold it together.
    let reach_m = (BORDER_HALF_M / texel_m).max(BORDER_MIN_HALF_PX) * texel_m + texel_m;
    let pair = |i: usize| (s.near[i].min(s.far[i]), s.near[i].max(s.far[i]));
    let on_line = |i: usize| s.near[i] != s.far[i] && s.edge_m[i] <= reach_m;
    // The texels of the same border a step from `i`, and how far off.
    let beside = |i: usize| {
        STEPS.into_iter().filter_map(move |(dx, dy, length)| {
            let x = (i % w).checked_add_signed(dx).filter(|&x| x < w)?;
            let y = (i / w).checked_add_signed(dy).filter(|&y| y < h)?;
            let n = y * w + x;
            (on_line(n) && pair(n) == pair(i)).then_some((n, length))
        })
    };
    // From `start` through its whole border; the texel reached last is the farthest.
    let sweep = |start: usize, from: &mut [u32]| {
        let mut heap = BinaryHeap::from([Reverse((0u32, start))]);
        from[start] = 0;
        let mut last = start;
        while let Some(Reverse((far, i))) = heap.pop() {
            if far > from[i] {
                continue;
            }
            last = i;
            for (n, length) in beside(i) {
                if far + length < from[n] {
                    from[n] = far + length;
                    heap.push(Reverse((far + length, n)));
                }
            }
        }
        last
    };
    let mut anywhere = vec![u32::MAX; w * h];
    let mut along = vec![u32::MAX; w * h];
    for i in 0..w * h {
        if on_line(i) && anywhere[i] == u32::MAX {
            let end = sweep(i, &mut anywhere);
            sweep(end, &mut along);
        }
    }
    s.along_m = along.into_iter().map(|far| if far == u32::MAX { 0.0 } else { far as f32 * 1.0e-3 * texel_m }).collect();
}

/// Bilinear, clamped sampling for the shroud sheet. Nearest filtering would put the
/// texel grid back on every fog circle and border.
fn shroud_sampler() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    })
}

/// The sim POV a replay's fog choice stands for.
pub fn replay_fog_pov(replay: &ReplayPlaybackState) -> FogPov {
    match replay.pov_team(replay.fow_mode) {
        None => FogPov::ObserverAll,
        Some(0) => FogPov::Team0Blue,
        Some(_) => FogPov::Team1Red,
    }
}

/// The POV the shroud draws: a playing replay's fog choice wins over the match POV.
pub fn effective_fog_pov(sim_pov: FogPov, replay: Option<&ReplayPlaybackState>) -> FogPov {
    match replay {
        Some(r) if r.active => replay_fog_pov(r),
        _ => sim_pov,
    }
}

/// Refresh team vision and territory, then ease the shadow.
pub fn update_fog_shroud(
    time: Res<Time>,
    sim: Res<SimResource>,
    replay: Option<Res<ReplayPlaybackState>>,
    mut fog: ResMut<FogShroudState>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut shrouds: Query<&mut Visibility, With<FogShroudMesh>>,
    mut jumped: crate::battlefield_jump::Jumped,
) {
    let viewer = match effective_fog_pov(sim.fog_pov, replay.as_deref()) {
        FogPov::ObserverAll => None,
        FogPov::Team0Blue => Some(0u8),
        FogPov::Team1Red => Some(1u8),
    };

    let jumped = jumped.take();
    // The sheet carries the territory layer, so it stays up for the observer too.
    for mut vis in &mut shrouds {
        if *vis != Visibility::Visible {
            *vis = Visibility::Visible;
        }
    }

    let fog = &mut *fog;
    let dt = time.delta_secs().min(0.1);
    fog.redraw_timer += dt;
    let mut due = fog.redraw_timer >= VISION_INTERVAL;
    // BUG-234: the sim's sight changes only when it steps, so every new tick rebuilds
    // the mask in the same frame (this system runs right after `step_simulation`)
    // instead of waiting for the next 14 Hz slot.
    let tick = sim.world.tick;
    let new_tick = fog.last_sim_tick != Some(tick);
    if new_tick {
        fog.last_sim_tick = Some(tick);
        due = true;
    }
    let mut snap = false;
    // A team change must not keep the other side's unveiled memory.
    let mut clear_linger = false;
    match viewer {
        None => {
            match fog.latch {
                ViewLatch::Active(prev) => {
                    fog.latch = ViewLatch::Hidden(prev);
                    due = true;
                }
                // A replay opens on the whole map: there is no shroud to lift off it.
                ViewLatch::Unseen => {
                    fog.latch = ViewLatch::Hidden(0);
                    snap = true;
                    due = true;
                }
                ViewLatch::Hidden(_) => {}
            }
        }
        Some(team) => {
            let prev_team = match fog.latch {
                ViewLatch::Active(prev) | ViewLatch::Hidden(prev) => Some(prev),
                ViewLatch::Unseen => None,
            };
            let resume = matches!(fog.latch, ViewLatch::Hidden(_));
            let startup = matches!(fog.latch, ViewLatch::Unseen);
            // Team changes snap so one side's revealed ground never eases into the other's.
            // Startup snaps too, so the first frame already shows the base clear and the
            // rest of the map shrouded. Same-team resume eases, the moving-vision case.
            // So does another moment of the match, where nothing was seen a second ago.
            if jumped {
                fog.vision_inputs = None;
            }
            snap = startup || jumped || (prev_team.is_some() && prev_team != Some(team));
            clear_linger = snap && !startup;
            fog.latch = ViewLatch::Active(team);
            due |= snap || resume || startup;
        }
    }

    if due {
        // A tick-driven rebuild restarts the fallback clock; otherwise keep the 14 Hz
        // cadence even when frames do not divide it evenly.
        fog.redraw_timer = if new_tick {
            0.0
        } else {
            (fog.redraw_timer - VISION_INTERVAL).clamp(0.0, VISION_INTERVAL)
        };
        // The latch moves only together with `due`.
        fog.settled &= !(snap || clear_linger);
        if clear_linger {
            fog.linger_secs.fill(0.0);
            fog.seen_vis.fill(0.0);
            fog.seen_age.fill(LINGER_SECS);
        }
        match viewer {
            Some(team) => rebuild_targets(fog, &sim.world, team),
            None if fog.open_for_observer => {}
            None => {
                fog.settled = false;
                fog.open_for_observer = true;
                fog.target_alpha.fill(0.0);
                fog.los_shadow.fill(false);
                fog.actively_visible.fill(false);
                // The team mask must be rebuilt in full when its POV returns.
                fog.vision_inputs = None;
            }
        }
        let local_team = sim.world.players.get(sim.local_player_id as usize).map_or(0, |p| p.team);
        if rebuild_territory(fog, &sim.world, local_team) {
            fog.territory_dirty = true;
            fog.territory_repaint = true;
        }
        sync_territory_mesh(fog, &sim.world, &mut meshes);
        if snap {
            tick_linger(fog, dt);
            settle_display(fog);
            fog.offmap_alpha = offmap_target(fog.latch);
            upload(fog, &mut images, &mut materials);
            upload_territory(fog, &mut images, &mut materials);
            fog.territory_dirty = false;
            fog.ease_timer = 0.0;
            return;
        }
    }

    if pulse_cutoff_borders(fog, dt) {
        fog.territory_dirty = true;
    }
    // M82: the lines have their own texture, so a border change or the cut-off pulse
    // uploads it at once and never re-uploads the fog mask with it.
    if fog.territory_dirty {
        upload_territory(fog, &mut images, &mut materials);
        fog.territory_dirty = false;
    }

    fog.ease_timer += dt;
    // A fresh mask eases in the same frame, so newly seen ground starts clearing at once.
    if fog.ease_timer < EASE_INTERVAL && !due {
        return;
    }
    if fog.settled {
        // Nothing to ease, but the slots keep their rhythm: the next change starts its fade
        // when it would have.
        fog.ease_timer = 0.0;
        return;
    }
    let step = fog.ease_timer.min(0.25);
    fog.ease_timer = 0.0;
    // Gameplay memory and the display fade both age by the real time banked since the
    // last ease, so the 3.8 s linger is the same at 30 or 240 FPS.
    let ageing = tick_linger(fog, step);
    let remember = matches!(fog.latch, ViewLatch::Active(_));
    let mut eased = ease_display(fog, step, remember);
    eased.repaint |= ease_offmap(fog, step);
    eased.moving |= fog.offmap_alpha != offmap_target(fog.latch);
    fog.settled = !(ageing || eased.moving);
    if eased.repaint {
        upload(fog, &mut images, &mut materials);
    }
}

/// Opacity the off-map skirt eases toward: the unseen shroud while a team looks.
fn offmap_target(latch: ViewLatch) -> f32 {
    match latch {
        ViewLatch::Active(_) | ViewLatch::Unseen => FOG_ALPHA,
        ViewLatch::Hidden(_) => 0.0,
    }
}

/// Ease the off-map skirt like any cell. Returns whether its uploaded byte changes.
fn ease_offmap(fog: &mut FogShroudState, step: f32) -> bool {
    let target = offmap_target(fog.latch);
    let blend = 1.0 - (-step.max(0.0) * LERP_RATE).exp();
    let mut next = fog.offmap_alpha + (target - fog.offmap_alpha) * blend;
    if (next - target).abs() < 1.0e-3 {
        next = target;
    }
    let dirty = quantize(next) != quantize(fog.offmap_alpha);
    fog.offmap_alpha = next;
    dirty
}

/// Refresh live sight to [`LINGER_SECS`] and age every cell that live sight has left.
/// Returns whether some cell still has memory left to lose.
fn tick_linger(fog: &mut FogShroudState, dt: f32) -> bool {
    let dt = dt.max(0.0);
    let mut ageing = false;
    for (linger, &active) in fog.linger_secs.iter_mut().zip(fog.actively_visible.iter()) {
        *linger = if active {
            LINGER_SECS
        } else {
            (*linger - dt).max(0.0)
        };
        ageing |= !active && *linger > 0.0;
    }
    ageing
}

/// Share of remembered visibility left `age` seconds after live sight left a cell: a
/// smoothstep from 1 down to 0 at [`LINGER_SECS`], so the shroud creeps back in instead of
/// snapping.
fn linger_fade(age: f32) -> f32 {
    let t = (age / LINGER_SECS).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// Visibility `0..=1` of a live sight opacity.
fn live_visibility(live_alpha: f32) -> f32 {
    (1.0 - live_alpha / FOG_ALPHA).clamp(0.0, 1.0)
}

/// Opacity a cell should show after `step` seconds, updating its display memory.
///
/// Live sight wins and refreshes the memory whenever it is at least as clear as what
/// is remembered; otherwise the memory ages and the cell shows the clearer of the two.
/// With `remember` off (observer mode) the memory only ages.
fn display_target(live_alpha: f32, vis: &mut f32, age: &mut f32, step: f32, remember: bool) -> f32 {
    let live = live_visibility(live_alpha);
    let held = *vis * linger_fade(*age + step);
    if remember && live > 0.0 && live >= held {
        *vis = live;
        *age = 0.0;
        return FOG_ALPHA * (1.0 - live);
    }
    *age = (*age + step).min(LINGER_SECS + 1.0);
    if *age >= LINGER_SECS {
        *vis = 0.0;
    }
    if remember {
        FOG_ALPHA * (1.0 - live.max(held))
    } else {
        live_alpha
    }
}

/// What one ease did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Eased {
    /// An uploaded byte changed.
    repaint: bool,
    /// Some cell is not there yet, or its memory goes on ageing: the next ease has work too.
    moving: bool,
}

/// Ease every cell toward [`display_target`]. Row bands run in parallel on Bevy's compute pool.
fn ease_display(fog: &mut FogShroudState, step: f32, remember: bool) -> Eased {
    let blend = EaseBlend::for_step(step);
    let chunk = (fog.current_alpha.len() / 16).max(8192);
    let bands = fog
        .current_alpha
        .chunks_mut(chunk)
        .zip(fog.target_alpha.chunks(chunk))
        .zip(fog.seen_vis.chunks_mut(chunk))
        .zip(fog.seen_age.chunks_mut(chunk));
    let pool = bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    pool.scope(|s| {
        for (((current, live), vis), age) in bands {
            s.spawn(async move { ease_cells(current, live, vis, age, step, blend, remember) });
        }
    })
    .into_iter()
    .fold(Eased::default(), |all, band| Eased { repaint: all.repaint | band.repaint, moving: all.moving | band.moving })
}

/// Per-step blend factors: fast for cells clearing, slower for cells darkening.
#[derive(Clone, Copy)]
struct EaseBlend {
    reveal: f32,
    shroud: f32,
}

impl EaseBlend {
    fn for_step(step: f32) -> Self {
        let step = step.max(0.0);
        Self {
            reveal: 1.0 - (-step * REVEAL_RATE).exp(),
            shroud: 1.0 - (-step * LERP_RATE).exp(),
        }
    }
}

fn ease_cells(
    current: &mut [f32],
    live: &[f32],
    vis: &mut [f32],
    age: &mut [f32],
    step: f32,
    blend: EaseBlend,
    remember: bool,
) -> Eased {
    let mut eased = Eased::default();
    let cells = current
        .iter_mut()
        .zip(live)
        .zip(vis.iter_mut())
        .zip(age.iter_mut());
    for (((current, &live), vis), age) in cells {
        // Unseen, unremembered and settled: most of the map on most frames.
        if *vis == 0.0 && live >= FOG_ALPHA && *current == live {
            continue;
        }
        let target = display_target(live, vis, age, step, remember);
        let rate = if target < *current { blend.reveal } else { blend.shroud };
        let mut next = *current + (target - *current) * rate;
        // Land exactly on the target once the ease is within a quarter of a byte.
        if (next - target).abs() < 1.0e-3 {
            next = target;
        }
        eased.repaint |= quantize(*current) != quantize(next);
        // Live sight holds its own memory at age zero; any other memory is running out.
        eased.moving |= next != target || (*vis > 0.0 && *age > 0.0);
        *current = next;
    }
    eased
}

/// Snap the display to live sight (startup and team changes) and seed the memory.
fn settle_display(fog: &mut FogShroudState) {
    let remember = matches!(fog.latch, ViewLatch::Active(_));
    let cells = fog
        .current_alpha
        .iter_mut()
        .zip(fog.target_alpha.iter())
        .zip(fog.seen_vis.iter_mut())
        .zip(fog.seen_age.iter_mut());
    for (((current, &live), vis), age) in cells {
        *current = display_target(live, vis, age, 0.0, remember);
    }
}

/// A circular sight blocker on the ground plane.
#[derive(Clone, Copy, Debug)]
struct Disc {
    x: f32,
    z: f32,
    r: f32,
}

/// Visibility bits along each sight ray around one viewer.
struct SightRays {
    masks: Vec<u64>,
    step: f32,
}

impl SightRays {
    fn sees(&self, dx: f32, dz: f32, dist: f32) -> bool {
        if dist <= NEAR_SIGHT_M {
            return true;
        }
        let f = (fast_atan2(dz, dx) / TAU).rem_euclid(1.0) * LOS_RAYS as f32;
        let i0 = (f.floor() as usize) % LOS_RAYS;
        let i1 = (i0 + 1) % LOS_RAYS;
        let k = ((dist / self.step).round() as isize - 1).clamp(0, LOS_STEPS as isize - 1) as u32;
        let bit = 1u64 << k;
        (self.masks[i0] & bit) != 0 || (self.masks[i1] & bit) != 0
    }
}

/// Distance along a unit ray to where it enters a disc, if it does.
fn ray_disc_entry(sx: f32, sz: f32, dx: f32, dz: f32, disc: &Disc) -> Option<f32> {
    let ox = disc.x - sx;
    let oz = disc.z - sz;
    let along = ox * dx + oz * dz;
    let perp2 = ox * ox + oz * oz - along * along;
    let r2 = disc.r * disc.r;
    if perp2 > r2 {
        return None;
    }
    let half = (r2 - perp2).max(0.0).sqrt();
    let entry = along - half;
    if along + half < 0.0 {
        return None;
    }
    Some(entry.max(0.0))
}

/// One intact heavy hedgerow's centre line as a sight wall on the ground plane.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Wall {
    ax: f32,
    az: f32,
    bx: f32,
    bz: f32,
    /// Half the hedge's thickness: a viewer this close to the line stands inside it.
    half_depth: f32,
}

impl Wall {
    fn from_object(o: &poz2_map::CoverObject) -> Self {
        let h = o.half_len + HEDGE_SEAM_M;
        Self {
            ax: o.x - o.tangent_x * h,
            az: o.z - o.tangent_z * h,
            bx: o.x + o.tangent_x * h,
            bz: o.z + o.tangent_z * h,
            half_depth: o.half_depth.max(0.0),
        }
    }

    /// Distance along the unit ray `(dx, dz)` from `(sx, sz)` to where it crosses
    /// this wall's line, if it does. A ray running along the hedge never crosses it.
    fn ray_hit(&self, sx: f32, sz: f32, dx: f32, dz: f32) -> Option<f32> {
        let (ex, ez) = (self.bx - self.ax, self.bz - self.az);
        let denom = dx * ez - dz * ex;
        if denom.abs() < 1e-9 {
            return None;
        }
        let (wx, wz) = (self.ax - sx, self.az - sz);
        let t = (wx * ez - wz * ex) / denom;
        let u = (wx * dz - wz * dx) / denom;
        (t >= 0.0 && (0.0..=1.0).contains(&u)).then_some(t)
    }

    /// Squared distance from `(x, z)` to the wall's centre line.
    fn dist2_to(&self, x: f32, z: f32) -> f32 {
        let (ex, ez) = (self.bx - self.ax, self.bz - self.az);
        let len2 = ex * ex + ez * ez;
        let u = if len2 > 0.0 {
            (((x - self.ax) * ex + (z - self.az) * ez) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (px, pz) = (self.ax + ex * u, self.az + ez * u);
        (x - px).powi(2) + (z - pz).powi(2)
    }

    /// Whether `(x, z)` lies inside the hedge's body.
    fn contains(&self, x: f32, z: f32) -> bool {
        self.dist2_to(x, z) <= self.half_depth * self.half_depth
    }
}

/// Intact heavy hedgerows (`CoverObject::is_heavy_hedgerow`, hp left, not in
/// `SimWorld::destroyed_props`: the sim's own direct-fire rule) as sight walls,
/// bucketed on a [`HEDGE_CELL_M`] grid.
///
/// The walls and buckets are rebuilt only when the set of intact hedges changes, so a
/// breach recasts sight on the very next vision rebuild and a quiet map pays one
/// signature scan per rebuild.
#[derive(Default)]
struct HedgeBlockers {
    /// Signature of the hedges the walls were built from.
    sig: Option<u64>,
    walls: Vec<Wall>,
    /// Wall indices per bucket, row-major.
    cells: Vec<Vec<u32>>,
    cols: usize,
    rows: usize,
    min_x: f32,
    min_z: f32,
}

impl HedgeBlockers {
    /// Refresh from the world's cover props and return the hedge signature (`0` when
    /// the map has no intact heavy hedgerow).
    fn refresh(&mut self, world: &SimWorld) -> u64 {
        self.refresh_from(&world.map().cover.objects, &world.destroyed_props)
    }

    fn refresh_from(
        &mut self,
        objects: &[poz2_map::CoverObject],
        destroyed: &std::collections::BTreeSet<u32>,
    ) -> u64 {
        let intact = |o: &&poz2_map::CoverObject| {
            o.is_heavy_hedgerow() && o.hp > 0.0 && !destroyed.contains(&o.entity_id)
        };
        // FNV-1a over id and centre of each intact hedge. Damage that leaves a hedge
        // standing does not change it; a breach does.
        let mut sig = 0xcbf2_9ce4_8422_2325u64;
        let mut count = 0u64;
        for o in objects.iter().filter(intact) {
            for v in [
                u64::from(o.entity_id),
                u64::from(o.x.to_bits()),
                u64::from(o.z.to_bits()),
            ] {
                sig = (sig ^ v).wrapping_mul(0x0100_0000_01b3);
            }
            count += 1;
        }
        let sig = if count == 0 { 0 } else { sig ^ count };
        if self.sig == Some(sig) {
            return sig;
        }
        let walls: Vec<Wall> = objects
            .iter()
            .filter(intact)
            .map(Wall::from_object)
            .collect();
        self.rebuild(walls);
        self.sig = Some(sig);
        sig
    }

    fn rebuild(&mut self, walls: Vec<Wall>) {
        self.cells.clear();
        self.walls = walls;
        if self.walls.is_empty() {
            (self.cols, self.rows) = (0, 0);
            return;
        }
        let (mut x0, mut z0, mut x1, mut z1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for w in &self.walls {
            x0 = x0.min(w.ax.min(w.bx));
            z0 = z0.min(w.az.min(w.bz));
            x1 = x1.max(w.ax.max(w.bx));
            z1 = z1.max(w.az.max(w.bz));
        }
        let cell = HEDGE_CELL_M;
        self.cols = (((x1 - x0) / cell).floor() as usize + 1).min(HEDGE_MAX_CELLS);
        self.rows = (((z1 - z0) / cell).floor() as usize + 1).min(HEDGE_MAX_CELLS);
        (self.min_x, self.min_z) = (x0, z0);
        self.cells = vec![Vec::new(); self.cols * self.rows];
        for (i, w) in self.walls.iter().enumerate() {
            let (c0, c1) = self.span(w.ax.min(w.bx), w.ax.max(w.bx), true);
            let (r0, r1) = self.span(w.az.min(w.bz), w.az.max(w.bz), false);
            for r in r0..=r1 {
                for c in c0..=c1 {
                    self.cells[r * self.cols + c].push(i as u32);
                }
            }
        }
    }

    /// Bucket range covering `lo..=hi` on one axis, clamped to the grid.
    fn span(&self, lo: f32, hi: f32, x_axis: bool) -> (usize, usize) {
        let (origin, n) = if x_axis {
            (self.min_x, self.cols)
        } else {
            (self.min_z, self.rows)
        };
        let at = |v: f32| (((v - origin) / HEDGE_CELL_M).floor().max(0.0) as usize).min(n - 1);
        (at(lo), at(hi))
    }

    /// Walls a viewer at `(sx, sz)` can reach within `radius`, each once. A hedge the
    /// viewer stands inside is skipped, the way a garrison sees out of its house.
    fn near(&self, sx: f32, sz: f32, radius: f32) -> Vec<Wall> {
        if self.walls.is_empty() {
            return Vec::new();
        }
        let (c0, c1) = self.span(sx - radius, sx + radius, true);
        let (r0, r1) = self.span(sz - radius, sz + radius, false);
        let mut ids: Vec<u32> = Vec::new();
        for r in r0..=r1 {
            for c in c0..=c1 {
                ids.extend_from_slice(&self.cells[r * self.cols + c]);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        let r2 = radius * radius;
        ids.into_iter()
            .map(|i| self.walls[i as usize])
            .filter(|w| w.dist2_to(sx, sz) <= r2 && !w.contains(sx, sz))
            .collect()
    }
}

/// The sim's sight-blocking boxes ([`SimWorld::sight_blockers`]: thick hedges, tall walls,
/// groves and every standing house, BUG-286), refetched only when
/// [`SimWorld::sight_blockers_revision`] moves.
#[derive(Default)]
struct TrueSightBoxes {
    revision: Option<u64>,
    /// Signature of `boxes`, `0` when there are none. A crushed fence moves the revision
    /// but not this, so cached sight survives it.
    sig: u64,
    boxes: Vec<SightBlocker>,
}

impl TrueSightBoxes {
    fn refresh(&mut self, world: &SimWorld) -> u64 {
        let revision = world.sight_blockers_revision();
        if self.revision != Some(revision) {
            self.revision = Some(revision);
            self.boxes = world.sight_blockers();
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for b in &self.boxes {
                (b.entity_id, b.x.to_bits(), b.z.to_bits()).hash(&mut h);
            }
            self.sig = if self.boxes.is_empty() { 0 } else { h.finish() | 1 };
        }
        self.sig
    }

    /// What can cut the sight of a viewer at `(x, z)` looking `radius` metres far, or `None`
    /// when nothing stands in reach.
    fn around(&self, x: f32, z: f32, radius: f32) -> Option<BoxShadows> {
        BoxShadows::new(&self.boxes, x, z, radius)
    }
}

/// The sight-blocking boxes round one viewer, sorted by the direction they lie in, so a
/// texel is tested only against the boxes on its own bearing. The test itself is the sim's
/// [`SightBlocker::crosses`]: the shroud's shadow falls exactly where units stop seeing.
struct BoxShadows {
    x: f32,
    z: f32,
    boxes: Vec<SightBlocker>,
    /// Indices into `boxes` per [`LOS_RAYS`]-th of the circle.
    bearings: Vec<Vec<u16>>,
}

impl BoxShadows {
    fn new(all: &[SightBlocker], x: f32, z: f32, radius: f32) -> Option<Self> {
        let mut out = Self { x, z, boxes: Vec::new(), bearings: Vec::new() };
        for b in all {
            let reach = radius + b.half_len.hypot(b.half_depth);
            let (cx, cz) = (b.x - x, b.z - z);
            if cx * cx + cz * cz > reach * reach {
                continue;
            }
            let (along, across) = (cx * b.tangent_x + cz * b.tangent_z, -cx * b.tangent_z + cz * b.tangent_x);
            if along.abs() <= b.half_len && across.abs() <= b.half_depth {
                continue; // The viewer stands in it and sees out.
            }
            // Seen from outside, a box spans less than half the circle round its centre.
            let mid = cz.atan2(cx);
            let (mut lo, mut hi) = (0.0f32, 0.0f32);
            for (l, d) in [(1.0f32, 1.0f32), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                let (l, d) = (l * b.half_len, d * b.half_depth);
                let (px, pz) = (cx + l * b.tangent_x - d * b.tangent_z, cz + l * b.tangent_z + d * b.tangent_x);
                let off = (pz.atan2(px) - mid + PI).rem_euclid(TAU) - PI;
                lo = lo.min(off);
                hi = hi.max(off);
            }
            if out.bearings.is_empty() {
                out.bearings = vec![Vec::new(); LOS_RAYS];
            }
            let id = out.boxes.len() as u16;
            out.boxes.push(*b);
            let cell = |a: f32| (a / TAU * LOS_RAYS as f32).floor() as i32;
            for c in cell(mid + lo - 1e-3)..=cell(mid + hi + 1e-3) {
                out.bearings[c.rem_euclid(LOS_RAYS as i32) as usize].push(id);
            }
        }
        (!out.boxes.is_empty()).then_some(out)
    }

    /// Whether some box stands between the viewer and the ground `(dx, dz)` away.
    fn hides(&self, dx: f32, dz: f32) -> bool {
        let c = ((fast_atan2(dz, dx) / TAU).rem_euclid(1.0) * LOS_RAYS as f32) as usize % LOS_RAYS;
        self.bearings[c]
            .iter()
            .any(|&i| self.boxes[i as usize].crosses(self.x, self.z, self.x + dx, self.z + dz))
    }
}

/// Cast `LOS_RAYS` sight rays out to `radius`.
///
/// A ray stops at a building (after `WALL_REVEAL_M`), the edge of a smoke cloud or
/// an intact heavy hedgerow (after `HEDGE_REVEAL_M`). A viewer standing inside a
/// building or hedge ignores it, so garrisons see out. A viewer inside smoke is blind
/// past `NEAR_SIGHT_M`, matching the sim's smoke rule. Along the ray, ground is
/// visible while its target point stays above the steepest terrain slope seen so far.
fn cast_sight_rays(
    sx: f32,
    sz: f32,
    radius: f32,
    buildings: &[Disc],
    smoke: &[Disc],
    hedges: &[Wall],
    height: &dyn Fn(f32, f32) -> f32,
) -> SightRays {
    let step = (radius / LOS_STEPS as f32).max(LOS_MIN_STEP_M);
    let mut masks = vec![0u64; LOS_RAYS];
    let in_smoke = smoke
        .iter()
        .any(|s| (s.x - sx).powi(2) + (s.z - sz).powi(2) <= s.r * s.r);
    if in_smoke {
        return SightRays { masks, step };
    }
    // Only occluders a ray can reach: outside the viewer, within sight radius of it.
    let reach = |d: &Disc| {
        let d2 = (d.x - sx).powi(2) + (d.z - sz).powi(2);
        d2 <= (radius + d.r).powi(2)
    };
    let blockers: Vec<Disc> = buildings
        .iter()
        .filter(|b| (b.x - sx).powi(2) + (b.z - sz).powi(2) > b.r * b.r && reach(b))
        .copied()
        .collect();
    let smoke: Vec<Disc> = smoke.iter().filter(|s| reach(s)).copied().collect();
    let hedges: Vec<Wall> = hedges
        .iter()
        .filter(|w| !w.contains(sx, sz) && w.dist2_to(sx, sz) <= radius * radius)
        .copied()
        .collect();
    let eye = height(sx, sz) + EYE_HEIGHT_M;
    let steps = ((radius / step).ceil() as usize).clamp(1, LOS_STEPS);
    for (i, mask) in masks.iter_mut().enumerate() {
        let a = i as f32 / LOS_RAYS as f32 * TAU;
        let (dz, dx) = a.sin_cos();
        let mut block = radius;
        for b in &blockers {
            if let Some(t) = ray_disc_entry(sx, sz, dx, dz, b) {
                block = block.min(t + WALL_REVEAL_M);
            }
        }
        for s in &smoke {
            if let Some(t) = ray_disc_entry(sx, sz, dx, dz, s) {
                block = block.min(t);
            }
        }
        for w in &hedges {
            if let Some(t) = w.ray_hit(sx, sz, dx, dz) {
                block = block.min(t + HEDGE_REVEAL_M);
            }
        }
        let mut max_slope = f32::NEG_INFINITY;
        for k in 0..steps {
            let d = (k + 1) as f32 * step;
            if d > block {
                break;
            }
            let ground = height(sx + dx * d, sz + dz * d);
            let target_slope = (ground + TARGET_HEIGHT_M - eye) / d;
            if target_slope >= max_slope {
                *mask |= 1u64 << k;
            }
            max_slope = max_slope.max((ground - eye) / d);
        }
    }
    SightRays { masks, step }
}

/// `atan2` within 1e-5 rad (Abramowitz & Stegun 4.4.49), several times cheaper than
/// libm's. Rays are 0.0245 rad apart, so the error never picks the wrong ray.
fn fast_atan2(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    if ax == 0.0 && ay == 0.0 {
        return 0.0;
    }
    let swap = ay > ax;
    let a = if swap { ax / ay } else { ay / ax };
    let s = a * a;
    let mut r =
        a * (0.999_866 + s * (-0.330_299_5 + s * (0.180_141 + s * (-0.085_133 + s * 0.020_835_1))));
    if swap {
        r = FRAC_PI_2 - r;
    }
    if x < 0.0 {
        r = PI - r;
    }
    if y < 0.0 { -r } else { r }
}

/// A squad's stamped sight, kept while its eye, its radius and every occluder stay put.
struct CachedSight {
    key: (u32, u32, u32, u64),
    generation: u32,
    patch: StampPatch,
}

/// Hash of every building and smoke disc plus the hedgerow signature: when it
/// changes, cached sight is stale.
fn occluder_hash(buildings: &[Disc], smoke: &[Disc], hedges: u64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for d in buildings.iter().chain(smoke.iter()) {
        d.x.to_bits().hash(&mut h);
        d.z.to_bits().hash(&mut h);
        d.r.to_bits().hash(&mut h);
    }
    buildings.len().hash(&mut h);
    hedges.hash(&mut h);
    h.finish()
}

#[cfg(test)]
/// `team`'s static ground sight sources as `(x, z, radius)`: its living base buildings,
/// the points it owns and its finished caches and emplacements, with the retail radii of
/// `poz2_sim::combat::team_weapon_crews` (`HQ_VISION_M`, `BUILDING_VISION_M`, `POINT_VISION_M`,
/// `CACHE_VISION_M`, `EMPLACEMENT_VISION_M`, `MORTAR_EMPLACEMENT_VISION_M`). These are
/// exactly the ground circles `SimWorld::static_vision_reaches` tests (Milestone 35).
pub(crate) fn static_ground_sight_sources(world: &SimWorld, team: u8) -> Vec<(f32, f32, f32)> {
    let buildings = world
        .buildings
        .iter()
        .filter(|b| b.team == team && b.hp > 0.0)
        .map(|b| (b.x, b.z, building_vision_m(b.kind)));
    let points = world
        .points
        .iter()
        .filter(|p| p.owner_team == Some(team))
        .map(|p| (p.x, p.z, POINT_VISION_M));
    let defenses = world
        .field_defenses
        .iter()
        .filter(|d| d.team == team && !d.destroyed && d.build_progress >= 0.999)
        .filter_map(|d| poz2_sim::base::bunker_upgrades::defense_vision_m(d).map(|r| (d.x, d.z, r)));
    buildings.chain(points).chain(defenses).collect()
}

/// A squad's narrow forward sight cone (SU-85 Focused Sight): `yaw` is the hull
/// facing (sim convention, `atan2(dx, dz)`), `half` the cone's half angle, `range` its
/// reach, and `inner` the all-round radius the vehicle still sees elsewhere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SightCone {
    pub yaw: f32,
    pub half: f32,
    pub range: f32,
    pub inner: f32,
}

impl SightCone {
    /// Whether ground `(dx, dz)` from the viewer, `dist` away, lies in this sight.
    fn covers(&self, dx: f32, dz: f32, dist: f32) -> bool {
        if dist <= self.inner {
            return true;
        }
        if dist > self.range {
            return false;
        }
        let d = (dx.atan2(dz) - self.yaw + PI).rem_euclid(TAU) - PI;
        d.abs() <= self.half
    }
}

/// The Focused Sight cone of `sq` (Pass 1's [`SimWorld::squad_focused_sight_cone`]),
/// with `radius` (its shrunk all-round sight) as the inner circle.
pub(crate) fn squad_sight_cone(
    world: &SimWorld,
    sq: &poz2_sim::Squad,
    radius: f32,
) -> Option<SightCone> {
    world
        .squad_focused_sight_cone(sq)
        .map(|(yaw, half, range)| SightCone {
            yaw,
            half,
            range: range.max(radius),
            inner: radius,
        })
}

/// One viewing squad: id, eye, sight reach, cache key and Focused Sight cone.
type Viewer = (
    SquadId,
    f32,
    f32,
    f32,
    (u32, u32, u32, u64),
    Option<SightCone>,
);

/// Which blockers cut a sight circle of `source`, `(smoke, terrain)`, exactly as
/// [`SimWorld::is_point_revealed_to_team`] applies them: squads and the HQ stop at smoke
/// and terrain (hedgerows, walls, houses); base buildings, owned points, emplacements,
/// linger bubbles and radio beacons stop only at terrain; recon, aircraft and burning flares see from
/// above (BUG-100).
fn sight_source_blockers(source: SightSource) -> (bool, bool) {
    match source {
        SightSource::Squad | SightSource::Headquarters => (true, true),
        SightSource::Building
        | SightSource::Point
        | SightSource::Defense
        | SightSource::Linger
        | SightSource::RadioBeacon => (false, true),
        SightSource::Recon | SightSource::Aircraft | SightSource::Flare => (false, false),
    }
}

/// The sim's smoke rule (`SimWorld::line_blocked_by_smoke`), verbatim: the segment from
/// the eye `(ax, az)` to `(bx, bz)` is blocked when its closest point to some cloud's
/// centre lies inside that cloud. A viewer inside smoke is blind, and so is a look into it.
fn segment_blocked_by_smoke(ax: f32, az: f32, bx: f32, bz: f32, smoke: &[Disc]) -> bool {
    let (abx, abz) = (bx - ax, bz - az);
    let ab2 = abx * abx + abz * abz;
    if ab2 < 1e-4 {
        return false;
    }
    smoke.iter().any(|s| {
        let t = (((s.x - ax) * abx + (s.z - az) * abz) / ab2).clamp(0.0, 1.0);
        let (px, pz) = (ax + abx * t, az + abz * t);
        (px - s.x).powi(2) + (pz - s.z).powi(2) <= s.r * s.r
    })
}

/// Smoke clouds a circle of `radius` around `(x, z)` can look into.
fn smoke_in_reach(smoke: &[Disc], x: f32, z: f32, radius: f32) -> Vec<Disc> {
    smoke
        .iter()
        .filter(|s| (s.x - x).powi(2) + (s.z - z).powi(2) <= (radius + s.r).powi(2))
        .copied()
        .collect()
}

/// Rebuild the live sight mask for `team` from the sim's own sight (BUG-100): every
/// circle of [`SimWorld::team_sight_circles`], cut by smoke, hedgerows, walls and houses
/// exactly where [`SimWorld::is_point_revealed_to_team`] cuts it
/// ([`sight_source_blockers`], [`segment_blocked_by_smoke`]). The shroud keeps no sight
/// radius, source or blocker of its own: a texel the sheet clears is one the sim reveals,
/// and a revealed enemy is never drawn under the shroud.
///
/// Nothing is redrawn when no circle and no blocker changed. Squads that did not move
/// reuse their cached footprint; the ones that moved stamp in parallel on Bevy's
/// compute pool.
fn rebuild_targets(fog: &mut FogShroudState, world: &SimWorld, team: u8) {
    // Every cloud the sim's smoke test reads (it drops expired clouds itself).
    let smoke: Vec<Disc> = world
        .smoke_clouds
        .iter()
        .filter(|s| s.radius > 0.0 && s.x.is_finite() && s.z.is_finite())
        .map(|s| Disc {
            x: s.x,
            z: s.z,
            r: s.radius,
        })
        .collect();
    let hedge_sig = fog.hedges.refresh(world) ^ fog.true_sight.refresh(world).rotate_left(17);
    let occluders = occluder_hash(&[], &smoke, hedge_sig);
    let circles = world.team_sight_circles(team);

    // Squad circles carry the squad's id (its cache slot) and its Focused Sight cone; the
    // sim lists them at the squad's own position.
    let mut squads_at: HashMap<(u32, u32), Vec<&poz2_sim::Squad>> = HashMap::new();
    for sq in world.squads.values() {
        if sq.team == team && sq.models > 0 && sq.boarded_in.is_none() {
            squads_at.entry((sq.x.to_bits(), sq.z.to_bits())).or_default().push(sq);
        }
    }
    let mut viewers: Vec<Viewer> = Vec::new();
    let mut others: Vec<SightCircle> = Vec::new();
    for c in circles {
        if c.source == SightSource::Squad
            && let Some(sq) = squads_at.get_mut(&(c.x.to_bits(), c.z.to_bits())).and_then(|v| v.pop())
        {
            let cone = squad_sight_cone(world, sq, c.radius);
            let reach = cone.map_or(c.radius, |k| k.range.max(c.radius));
            let cone_bits = cone.map_or(0u64, |k| {
                ((k.yaw.to_bits() as u64) << 32 | k.half.to_bits() as u64) ^ 0x9e37_79b9_7f4a_7c15
            });
            viewers.push((
                sq.id,
                c.x,
                c.z,
                reach,
                (c.x.to_bits(), c.z.to_bits(), reach.to_bits(), occluders ^ cone_bits),
                cone,
            ));
            continue;
        }
        others.push(c);
    }
    viewers.sort_by_key(|v| v.0);

    let mut h = std::collections::hash_map::DefaultHasher::new();
    team.hash(&mut h);
    for v in &viewers {
        v.0.hash(&mut h);
        v.4.hash(&mut h);
    }
    for c in &others {
        c.x.to_bits().hash(&mut h);
        c.z.to_bits().hash(&mut h);
        c.radius.to_bits().hash(&mut h);
        (c.source as u8).hash(&mut h);
    }
    occluders.hash(&mut h);
    let inputs = h.finish();
    if fog.vision_inputs == Some(inputs) {
        return;
    }
    fog.vision_inputs = Some(inputs);
    fog.open_for_observer = false;
    fog.settled = false;

    fog.target_alpha.fill(FOG_ALPHA);
    fog.los_shadow.fill(false);
    fog.actively_visible.fill(false);

    // Stamp the moved squads in parallel; the rest come from the cache.
    let geom = fog.geom();
    let mut cache = std::mem::take(&mut fog.sight_cache);
    let stale: Vec<_> = viewers
        .iter()
        .filter(|v| cache.get(&v.0).is_none_or(|c| c.key != v.4))
        .copied()
        .collect();
    // Each moved squad's hedgerows and smoke come from around it, not the whole map.
    let stale_blockers: Vec<Blockers> = stale
        .iter()
        .map(|&(_, ex, ez, radius, _, _)| {
            (fog.hedges.near(ex, ez, radius), smoke_in_reach(&smoke, ex, ez, radius), fog.true_sight.around(ex, ez, radius))
        })
        .collect();
    let squad_patch = |ex: f32, ez: f32, radius: f32, cone: Option<SightCone>, (hedges, smoke, boxes): &Blockers| {
        let rays = (!hedges.is_empty()).then(|| cast_sight_rays(ex, ez, radius, &[], &[], hedges, &|_, _| 0.0));
        stamp_patch_cone(geom, ex, ez, radius, rays.as_ref(), cone, smoke, boxes.as_ref())
    };
    let fresh: Vec<(SquadId, (u32, u32, u32, u64), Option<StampPatch>)> = if stale.len() > 1 {
        let pool = bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
        let squad_patch = &squad_patch;
        pool.scope(|s| {
            for (&(id, ex, ez, radius, key, cone), blockers) in stale.iter().zip(&stale_blockers) {
                s.spawn(async move { (id, key, squad_patch(ex, ez, radius, cone, blockers)) });
            }
        })
    } else {
        stale
            .iter()
            .zip(&stale_blockers)
            .map(|(&(id, ex, ez, radius, key, cone), blockers)| {
                (id, key, squad_patch(ex, ez, radius, cone, blockers))
            })
            .collect()
    };
    fog.sight_generation = fog.sight_generation.wrapping_add(1);
    let generation = fog.sight_generation;
    for (id, key, patch) in fresh {
        match patch {
            Some(patch) => {
                cache.insert(
                    id,
                    CachedSight {
                        key,
                        generation,
                        patch,
                    },
                );
            }
            None => {
                cache.remove(&id);
            }
        }
    }
    for v in &viewers {
        if let Some(c) = cache.get_mut(&v.0) {
            c.generation = generation;
        }
    }
    cache.retain(|_, c| c.generation == generation);
    fog.sight_cache = cache;

    // Plain circles only name their cached patch here; everything merges at the end.
    fog.collect_circles = Some(Vec::new());
    // Every other circle: plain when nothing that cuts it is in reach, otherwise cut by
    // its hedgerows and smoke exactly as the sim cuts it (cached until they change).
    // Terrain shadows nothing: the sim's sight ignores it.
    let mut blocked_keys: HashSet<(u32, u32, u32)> = HashSet::new();
    let mut ray_cache = std::mem::take(&mut fog.static_ray_cache);
    for c in &others {
        let (x, z, r) = (c.x, c.z, c.radius);
        let (cut_by_smoke, cut_by_terrain) = sight_source_blockers(c.source);
        let hedges: Vec<Wall> = if cut_by_terrain {
            fog.hedges
                .near(x, z, r)
                .into_iter()
                .filter(|w| !w.contains(x, z) && w.dist2_to(x, z) <= r * r)
                .collect()
        } else {
            Vec::new()
        };
        let smoke_near = if cut_by_smoke { smoke_in_reach(&smoke, x, z, r) } else { Vec::new() };
        // A circle that only ever sees one spot keeps its footprint: look boxes up once.
        let key = (x.to_bits(), z.to_bits(), r.to_bits());
        let sig = hedge_sig ^ occluder_hash(&[], &smoke_near, u64::from(cut_by_terrain)).rotate_left(1);
        if ray_cache.get(&key).is_some_and(|(have, _)| *have == sig) {
            blocked_keys.insert(key);
            continue;
        }
        let boxes = if cut_by_terrain { fog.true_sight.around(x, z, r) } else { None };
        if hedges.is_empty() && smoke_near.is_empty() && boxes.is_none() {
            stamp(fog, x, z, r, None);
            continue;
        }
        let rays = (!hedges.is_empty()).then(|| cast_sight_rays(x, z, r, &[], &[], &hedges, &|_, _| 0.0));
        let Some(patch) = stamp_patch_cone(fog.geom(), x, z, r, rays.as_ref(), None, &smoke_near, boxes.as_ref()) else {
            ray_cache.remove(&key);
            continue;
        };
        ray_cache.insert(key, (sig, patch));
        blocked_keys.insert(key);
    }
    ray_cache.retain(|k, _| blocked_keys.contains(k));
    fog.static_ray_cache = ray_cache;

    let circles = fog.collect_circles.take().unwrap_or_default();
    fog.circle_cache.retain(|_, (used, _)| *used == generation);
    let sight = std::mem::take(&mut fog.sight_cache);
    let round = std::mem::take(&mut fog.circle_cache);
    let statics = std::mem::take(&mut fog.static_ray_cache);
    let patches: Vec<&StampPatch> = viewers
        .iter()
        .filter_map(|v| sight.get(&v.0).map(|c| &c.patch))
        .chain(circles.iter().filter_map(|k| round.get(k).map(|(_, p)| p)))
        .chain(statics.values().map(|(_, p)| p))
        .collect();
    merge_patches(fog, &patches);
    fog.sight_cache = sight;
    fog.circle_cache = round;
    fog.static_ray_cache = statics;
}

/// The hedgerows, smoke and sight-blocking boxes round one viewer.
type Blockers = (Vec<Wall>, Vec<Disc>, Option<BoxShadows>);

/// Merge every stamped footprint into the freshly cleared mask in parallel row bands,
/// then clear the shadow flag wherever some source sees the ground anyway.
fn merge_patches(fog: &mut FogShroudState, patches: &[&StampPatch]) {
    let (width, height) = (fog.width, fog.height);
    if width == 0 || height == 0 {
        return;
    }
    let rows = (height / 16).max(8);
    let bands = fog
        .target_alpha
        .chunks_mut(rows * width)
        .zip(fog.actively_visible.chunks_mut(rows * width))
        .zip(fog.los_shadow.chunks_mut(rows * width))
        .enumerate();
    let pool = bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    pool.scope(|s| {
        for (band, ((target, seen), shadow)) in bands {
            let z_lo = band * rows;
            s.spawn(async move {
                let mut mask = MaskRows {
                    z_lo,
                    width,
                    target,
                    seen,
                    shadow,
                };
                for patch in patches {
                    mask.apply(patch);
                }
                // A cell another source sees is not in shadow: one it clears, and (M35)
                // one inside any source's sight at all, its soft rim included, so a
                // revealed cell never hides the enemy standing in it.
                for ((shadow, alpha), seen) in mask
                    .shadow
                    .iter_mut()
                    .zip(mask.target.iter())
                    .zip(mask.seen.iter())
                {
                    if *shadow && (*seen || *alpha < FOG_ALPHA * 0.5) {
                        *shadow = false;
                    }
                }
            });
        }
    });
}

#[cfg(test)]
/// Recon flights and flares of doctrine abilities: open circles of sight for their team,
/// from above, so nothing occludes them.
fn stamp_recon_reveals(fog: &mut FogShroudState, reveals: &[poz2_sim::ReconReveal], team: u8) {
    for reveal in reveals {
        if reveal.team == team && reveal.remaining_secs > 0.0 {
            stamp(fog, reveal.x, reveal.z, reveal.radius, None);
        }
    }
}

#[cfg(test)]
/// Sight of a plane in flight, `(x, z, radius)`: the circle inscribed in its forward
/// 90 degree sight cone, [`poz2_sim::SMOKE_PLANE_SIGHT_AHEAD_M`] ahead along its heading
/// (`atan2(dx, dz)`, so forward is `(sin yaw, cos yaw)`), the same circle the sim lifts
/// for targeting each tick.
pub(crate) fn aircraft_sight_circle(a: &poz2_sim::ActiveAircraft) -> (f32, f32, f32) {
    let (fx, fz) = (a.yaw.sin(), a.yaw.cos());
    (
        a.x + fx * poz2_sim::SMOKE_PLANE_SIGHT_AHEAD_M,
        a.z + fz * poz2_sim::SMOKE_PLANE_SIGHT_AHEAD_M,
        a.sight_radius_m,
    )
}

#[cfg(test)]
/// Friendly aircraft (smoke runs) see as they fly: their sight moves with them every
/// rebuild, from above like a recon flight, instead of waiting on the sim's one-tick
/// recon reveal.
fn stamp_active_aircraft(fog: &mut FogShroudState, planes: &[poz2_sim::ActiveAircraft], team: u8) {
    for a in planes {
        if a.team == team {
            let (x, z, r) = aircraft_sight_circle(a);
            stamp(fog, x, z, r, None);
        }
    }
}

#[cfg(test)]
/// A tripped Conscript tripwire flare lights [`poz2_sim::TRIPWIRE_FLARE_REVEAL_RADIUS_M`]
/// around itself for the planter's team while it burns, from above like a recon flare.
/// A set (unburnt) wire gives no sight.
fn stamp_tripwire_flares(fog: &mut FogShroudState, flares: &[poz2_sim::TripwireFlare], team: u8) {
    for f in flares {
        if f.team == team && f.burning_secs.is_some_and(|left| left > 0.0) {
            stamp(
                fog,
                f.x,
                f.z,
                poz2_sim::TRIPWIRE_FLARE_REVEAL_RADIUS_M,
                None,
            );
        }
    }
}

#[cfg(test)]
/// The sim's lingering sight (`SimWorld::fow_lingers`: unit trails, death reveals, blasts and
/// flares) for `team`, stamped from above like a recon reveal so the sheet clears exactly
/// where `SimWorld::retail_reveal_at` says the team sees.
fn stamp_fow_lingers(fog: &mut FogShroudState, lingers: &[poz2_sim::FowLinger], team: u8) {
    for linger in lingers {
        if linger.team == team && linger.remaining_secs > 0.0 {
            stamp(fog, linger.x, linger.z, linger.radius, None);
        }
    }
}

#[cfg(test)]
/// A working Pathfinder radio beacon gives its team sight (`RADIO_BEACON_SIGHT_RADIUS_M`).
fn stamp_radio_beacons(fog: &mut FogShroudState, beacons: &[poz2_sim::RadioBeacon], team: u8) {
    for beacon in beacons {
        if beacon.team == team && beacon.is_built() {
            stamp(
                fog,
                beacon.x,
                beacon.z,
                poz2_sim::RADIO_BEACON_SIGHT_RADIUS_M,
                None,
            );
        }
    }
}

#[cfg(test)]
/// Shells, grenades and collapsing buildings lift the shroud for whoever is watching.
/// The blast has no team: it is a world event, and the memory fades with [`LINGER_SECS`].
fn stamp_explosions(fog: &mut FogShroudState, explosions: &[poz2_sim::ExplosionEvent]) {
    for boom in explosions {
        if boom.remaining_secs > 0.0 {
            stamp(fog, boom.x, boom.z, boom.radius, None);
        }
    }
}

/// Size and extent of the shroud sheet, all a stamp needs.
#[derive(Clone, Copy, Debug)]
struct SheetGeom {
    pw: f32,
    ph: f32,
    width: usize,
    height: usize,
}

/// One stamped vision circle over a rectangle of texels: its softened opacity
/// (`FOG_ALPHA` where it adds nothing) and per texel whether it sees there
/// ([`PATCH_SEEN`]) or its rays are blocked ([`PATCH_SHADOW`]).
#[derive(Clone, Debug)]
struct StampPatch {
    x0: usize,
    z0: usize,
    w: usize,
    h: usize,
    alpha: Vec<f32>,
    flags: Vec<u8>,
}

const PATCH_SEEN: u8 = 1;
const PATCH_SHADOW: u8 = 2;

/// Stamp one vision circle. `radius` is the outer edge; the last `FEATHER_M` feathers to full fog.
/// With `rays`, cells the rays cannot see stay fogged and are marked as shadow candidates.
/// Plain circles are cached by centre and radius, so a standing HQ or an owned point
/// costs one copy per rebuild.
fn stamp(fog: &mut FogShroudState, cx: f32, cz: f32, radius: f32, rays: Option<&SightRays>) {
    if rays.is_some() {
        if let Some(patch) = stamp_patch(fog.geom(), cx, cz, radius, rays) {
            apply_patch(fog, &patch);
        }
        return;
    }
    let key = (cx.to_bits(), cz.to_bits(), radius.to_bits());
    let generation = fog.sight_generation;
    let mut cache = std::mem::take(&mut fog.circle_cache);
    if !cache.contains_key(&key)
        && let Some(patch) = stamp_patch(fog.geom(), cx, cz, radius, None)
    {
        cache.insert(key, (generation, patch));
    }
    if let Some((used, patch)) = cache.get_mut(&key) {
        *used = generation;
        match fog.collect_circles.as_mut() {
            Some(pending) => pending.push(key),
            None => apply_patch(fog, patch),
        }
    }
    fog.circle_cache = cache;
}

/// Rasterise a vision circle into a softened [`StampPatch`] without touching the mask.
///
/// Opacity ramps over the outer [`FEATHER_M`] on a smoothstep, then the patch gets a
/// separable 5-tap binomial blur ([`soften_patch`]), so circle rims and ray-shadow
/// edges come out smooth at texel scale.
fn stamp_patch(
    g: SheetGeom,
    cx: f32,
    cz: f32,
    radius: f32,
    rays: Option<&SightRays>,
) -> Option<StampPatch> {
    stamp_patch_cone(g, cx, cz, radius, rays, None, &[], None)
}

/// [`stamp_patch`] limited to a [`SightCone`]: ground outside both the cone and its
/// inner circle stays fogged (it is out of sight, not in a line-of-sight shadow). The
/// cone's sides are as crisp as the rays and the blur allow. A texel whose sight line
/// from the centre crosses a cloud of `smoke` is a sight shadow, tested per texel with
/// the sim's own rule ([`segment_blocked_by_smoke`]), so smoke cuts the sheet exactly
/// where it cuts [`SimWorld::is_point_revealed_to_team`]. Houses, walls and thick hedges
/// (`boxes`) are tested the same way.
#[allow(clippy::too_many_arguments)]
fn stamp_patch_cone(
    g: SheetGeom,
    cx: f32,
    cz: f32,
    radius: f32,
    rays: Option<&SightRays>,
    cone: Option<SightCone>,
    smoke: &[Disc],
    boxes: Option<&BoxShadows>,
) -> Option<StampPatch> {
    if !cx.is_finite() || !cz.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return None;
    }
    let (x0, x1) = cell_span(cx, radius, g.pw, g.width)?;
    let (z0, z1) = cell_span(cz, radius, g.ph, g.height)?;
    // Room for the blur to spread past the rim.
    let r = SOFTEN_RADIUS;
    let (x0, x1) = (x0.saturating_sub(r), (x1 + r).min(g.width - 1));
    let (z0, z1) = (z0.saturating_sub(r), (z1 + r).min(g.height - 1));

    let feather = FEATHER_M.min(radius);
    let inner = radius - feather;
    let (w, h) = (x1 - x0 + 1, z1 - z0 + 1);
    let mut alpha = vec![FOG_ALPHA; w * h];
    let mut flags = vec![0u8; w * h];

    for py in z0..=z1 {
        let wz = -g.ph * 0.5 + (py as f32 + 0.5) / g.height as f32 * g.ph;
        let dz = wz - cz;
        let row = (py - z0) * w;
        for px in x0..=x1 {
            let wx = -g.pw * 0.5 + (px as f32 + 0.5) / g.width as f32 * g.pw;
            let dx = wx - cx;
            let dist2 = dx * dx + dz * dz;
            if dist2 >= radius * radius {
                continue;
            }
            let dist = dist2.sqrt();
            let i = row + px - x0;
            if cone.is_some_and(|c| !c.covers(dx, dz, dist)) {
                continue;
            }
            if !smoke.is_empty() && segment_blocked_by_smoke(cx, cz, wx, wz, smoke) {
                flags[i] = PATCH_SHADOW;
                continue;
            }
            if boxes.is_some_and(|b| b.hides(dx, dz)) {
                flags[i] = PATCH_SHADOW;
                continue;
            }
            if let Some(rays) = rays
                && !rays.sees(dx, dz, dist)
            {
                flags[i] = PATCH_SHADOW;
                continue;
            }
            flags[i] = PATCH_SEEN;
            alpha[i] = if dist <= inner || feather <= 1.0e-4 {
                0.0
            } else {
                let t = ((dist - inner) / feather).clamp(0.0, 1.0);
                FOG_ALPHA * t * t * (3.0 - 2.0 * t)
            };
        }
    }
    soften_patch(&mut alpha, w, h);
    Some(StampPatch {
        x0,
        z0,
        w,
        h,
        alpha,
        flags,
    })
}

/// Separable 5-tap binomial blur (`[1, 4, 6, 4, 1] / 16` along x, then z) of a
/// `w × h` opacity patch, clamped at its edges. The patch carries a fog margin of
/// [`SOFTEN_RADIUS`] texels, so the rim spreads into it.
fn soften_patch(alpha: &mut [f32], w: usize, h: usize) {
    if w == 0 || h == 0 || alpha.len() != w * h {
        return;
    }
    let r = SOFTEN_RADIUS;
    let mut tmp = vec![0.0f32; w * h];
    for z in 0..h {
        let row = &alpha[z * w..(z + 1) * w];
        for x in 0..w {
            tmp[z * w + x] = SOFTEN_WEIGHTS
                .iter()
                .enumerate()
                .map(|(k, wt)| row[(x + k).saturating_sub(r).min(w - 1)] * wt)
                .sum();
        }
    }
    for z in 0..h {
        for x in 0..w {
            let v: f32 = SOFTEN_WEIGHTS
                .iter()
                .enumerate()
                .map(|(k, wt)| tmp[(z + k).saturating_sub(r).min(h - 1) * w + x] * wt)
                .sum();
            alpha[z * w + x] = v.clamp(0.0, FOG_ALPHA);
        }
    }
}

/// Merge a stamped circle into the mask now: the clearest opacity wins.
fn apply_patch(fog: &mut FogShroudState, patch: &StampPatch) {
    let width = fog.width;
    MaskRows {
        z_lo: 0,
        width,
        target: &mut fog.target_alpha,
        seen: &mut fog.actively_visible,
        shadow: &mut fog.los_shadow,
    }
    .apply(patch);
}

/// A band of whole mask rows starting at row `z_lo`.
struct MaskRows<'a> {
    z_lo: usize,
    width: usize,
    target: &'a mut [f32],
    seen: &'a mut [bool],
    shadow: &'a mut [bool],
}

impl MaskRows<'_> {
    /// Merge the rows of `patch` that fall in this band.
    fn apply(&mut self, patch: &StampPatch) {
        let width = self.width;
        if width == 0 || patch.x0 + patch.w > width {
            return;
        }
        let z_hi = self.z_lo + self.target.len() / width;
        let first = patch.z0.max(self.z_lo);
        let last = (patch.z0 + patch.h).min(z_hi);
        for z in first..last {
            let oz = z - patch.z0;
            let src = oz * patch.w..(oz + 1) * patch.w;
            let base = (z - self.z_lo) * width + patch.x0;
            let target = &mut self.target[base..base + patch.w];
            for (t, &a) in target.iter_mut().zip(&patch.alpha[src.clone()]) {
                if a < *t {
                    *t = a;
                }
            }
            for (ox, &f) in patch.flags[src].iter().enumerate() {
                match f {
                    PATCH_SEEN => self.seen[base + ox] = true,
                    PATCH_SHADOW => self.shadow[base + ox] = true,
                    _ => {}
                }
            }
        }
    }
}

fn cell_span(center: f32, radius: f32, extent: f32, cells: usize) -> Option<(usize, usize)> {
    if extent <= 0.0 || cells == 0 {
        return None;
    }
    let scale = cells as f32 / extent;
    let min_f = (center - radius + extent * 0.5) * scale;
    let max_f = (center + radius + extent * 0.5) * scale;
    if max_f < 0.0 || min_f >= cells as f32 {
        return None;
    }
    let last = cells as isize - 1;
    let min = (min_f.floor() as isize).clamp(0, last) as usize;
    let max = (max_f.ceil() as isize).clamp(0, last) as usize;
    if min > max { None } else { Some((min, max)) }
}

fn world_to_cell(x: f32, z: f32, pw: f32, ph: f32, width: usize, height: usize) -> Option<usize> {
    if !x.is_finite() || !z.is_finite() || pw <= 0.0 || ph <= 0.0 {
        return None;
    }
    let fx = (x + pw * 0.5) / pw * width as f32;
    let fz = (z + ph * 0.5) / ph * height as f32;
    if fx < 0.0 || fz < 0.0 || fx >= width as f32 || fz >= height as f32 {
        return None;
    }
    Some(fz as usize * width + fx as usize)
}

/// Rounded sector shapes on a texel canvas, shared by the shroud sheet, the bezel
/// minimap and the tactical map.
///
/// Each texel knows its dominant sector after smoothing (`near`), the runner-up
/// across the closest border (`far`), and how far the texel centre sits from the
/// rounded `0.5` contour between them (`edge_m`). Painters turn that distance into
/// anti-aliased fills and border strokes with [`near_share`] and [`line_cover`].
#[derive(Clone, Debug, Default)]
pub(crate) struct SmoothSectors {
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Dominant sector per texel: the rounded partition. `0` = no territory.
    pub(crate) near: Vec<u8>,
    /// Runner-up sector, equal to `near` away from every border.
    pub(crate) far: Vec<u8>,
    /// Metres from the texel centre to the contour between `near` and `far`, `>= 0`;
    /// `f32::INFINITY` where the smoothing kernel sees one sector only.
    pub(crate) edge_m: Vec<f32>,
    /// Metres along its border of each texel on or beside a line ([`measure_borders`]); only the
    /// lines on the ground are measured, elsewhere it is empty.
    along_m: Vec<f32>,
}

impl SmoothSectors {
    /// Distinct non-zero sector ids on the canvas, ascending.
    pub(crate) fn present(&self) -> Vec<u8> {
        let mut seen = [false; 256];
        for &s in self.near.iter().chain(self.far.iter()) {
            seen[s as usize] = true;
        }
        (1..=255u8).filter(|&s| seen[s as usize]).collect()
    }
}

/// Quadratic B-spline, the kernel of three separable unit box passes. `u` is in box widths.
#[cfg(test)]
fn bspline2(u: f32) -> f32 {
    let u = u.abs();
    if u <= 0.5 {
        0.75 - u * u
    } else if u < 1.5 {
        let t = 1.5 - u;
        0.5 * t * t
    } else {
        0.0
    }
}

/// Cumulative weight of [`bspline2`] up to `u` box widths.
fn bspline2_cdf(u: f32) -> f32 {
    if u <= -1.5 {
        0.0
    } else if u < -0.5 {
        let t = 1.5 + u;
        t * t * t / 6.0
    } else if u <= 0.5 {
        0.5 + 0.75 * u - u * u * u / 3.0
    } else if u < 1.5 {
        let t = 1.5 - u;
        1.0 - t * t * t / 6.0
    } else {
        1.0
    }
}

/// Box widths between a straight contour and a point where the near side holds the
/// smoothed share `f` (`0.5..=1`): the inverse of [`bspline2_cdf`].
fn bspline2_inverse_cdf(f: f32) -> f32 {
    let f = f.clamp(0.5, 1.0);
    if f >= 1.0 {
        return 1.5;
    }
    if f > 5.0 / 6.0 {
        return 1.5 - (6.0 * (1.0 - f)).cbrt();
    }
    // 0.5 + 0.75 u - u³ / 3 = f on 0..=0.5, monotonic: a few Newton steps.
    let mut u = ((f - 0.5) / 0.75).min(0.5);
    for _ in 0..4 {
        let g = 0.5 + 0.75 * u - u * u * u / 3.0 - f;
        u = (u - g / (0.75 - u * u)).clamp(0.0, 0.5);
    }
    u
}

/// Box width that lets painters draw up to `reach_px` texels from a contour on a
/// canvas with `px_per_m` texels per metre. The kernel reaches 1.5 box widths; the
/// contour distance is resolved to about 1.4.
pub(crate) fn sector_box_for(reach_px: f32, px_per_m: f32) -> f32 {
    let reach_m = reach_px / px_per_m.max(1.0e-3);
    SECTOR_BOX_M.max(reach_m / 1.4)
}

/// Weights of the grid cells `first..` along one axis under a kernel centred at `c`:
/// the exact integral of the B-spline over each cell (`cell` metres wide, the axis
/// starting at `origin`).
fn axis_weights(c: f32, box_m: f32, origin: f32, cell: f32, cells: usize) -> (usize, Vec<f32>) {
    let reach = 1.5 * box_m;
    let first = (((c - reach - origin) / cell).floor().max(0.0) as usize).min(cells - 1);
    let last = (((c + reach - origin) / cell).floor().max(0.0) as usize).min(cells - 1);
    let w = (first..=last)
        .map(|g| {
            let a = origin + g as f32 * cell;
            bspline2_cdf((a + cell - c) / box_m) - bspline2_cdf((a - c) / box_m)
        })
        .collect();
    (first, w)
}

/// Smooth the `TRTY` sector grid onto a `width × height` canvas.
///
/// Each sector's mask is blurred by three separable box passes `box_m` wide (a
/// quadratic B-spline 3 × `box_m` across), evaluated exactly: the kernel's integral
/// over every 2 m cell it touches, which is the limit of upsampling the mask before
/// filtering, so the result moves continuously with the texel and shows no tap
/// pattern. The sector with the largest weight owns the texel, so stair-stepped cell
/// corners round off, and the share of the top two gives the distance to the rounded
/// `0.5` contour. Texels whose kernel covers one sector skip the work. `texel_world`
/// maps a texel to its world centre, or `None` outside the playable rect (sector `0`,
/// no border).
pub(crate) fn smooth_sectors(
    grid: &TerritoryGrid,
    pw: f32,
    ph: f32,
    width: usize,
    height: usize,
    box_m: f32,
    texel_world: impl Fn(usize, usize) -> Option<(f32, f32)>,
) -> SmoothSectors {
    let (gw, gh) = (grid.width, grid.height);
    if width == 0
        || height == 0
        || gw == 0
        || gh == 0
        || grid.sectors.len() < gw.saturating_mul(gh)
        || !(pw > 0.0 && ph > 0.0)
    {
        return SmoothSectors::default();
    }
    let n = width * height;
    let mut out = SmoothSectors {
        width,
        height,
        near: vec![0; n],
        far: vec![0; n],
        edge_m: vec![f32::INFINITY; n],
        along_m: Vec::new(),
    };
    let box_m = box_m.max(1.0e-3);
    let reach = 1.5 * box_m;
    let (cell_w, cell_h) = (pw / gw as f32, ph / gh as f32);
    let (ox, oz) = (-pw * 0.5, -ph * 0.5);
    let gx_of = |x: f32| (((x - ox) / cell_w).max(0.0) as usize).min(gw - 1);
    let gz_of = |z: f32| (((z - oz) / cell_h).max(0.0) as usize).min(gh - 1);

    for py in 0..height {
        for px in 0..width {
            let Some((wx, wz)) = texel_world(px, py) else {
                continue;
            };
            let i = py * width + px;
            let (cx, cz) = (wx.clamp(ox, -ox), wz.clamp(oz, -oz));
            let here = grid.sectors[gz_of(cz) * gw + gx_of(cx)];
            out.near[i] = here;
            out.far[i] = here;
            // Interior: every grid cell under the kernel holds the same sector.
            let (gx0, gx1) = (gx_of(cx - reach), gx_of(cx + reach));
            let (gz0, gz1) = (gz_of(cz - reach), gz_of(cz + reach));
            let uniform = (gz0..=gz1).all(|gz| {
                grid.sectors[gz * gw + gx0..=gz * gw + gx1]
                    .iter()
                    .all(|&s| s == here)
            });
            if uniform {
                continue;
            }
            let (fx, wxs) = axis_weights(cx, box_m, ox, cell_w, gw);
            let (fz, wzs) = axis_weights(cz, box_m, oz, cell_h, gh);
            let mut acc = [(0u8, 0.0f32); 8];
            let mut len = 0usize;
            for (j, &wj) in wzs.iter().enumerate() {
                if wj <= 0.0 {
                    continue;
                }
                let row = (fz + j) * gw + fx;
                for (k, &wk) in wxs.iter().enumerate() {
                    if wk <= 0.0 {
                        continue;
                    }
                    let s = grid.sectors[row + k];
                    let w = wj * wk;
                    if let Some(slot) = acc[..len].iter_mut().find(|(id, _)| *id == s) {
                        slot.1 += w;
                    } else if len < acc.len() {
                        acc[len] = (s, w);
                        len += 1;
                    }
                }
            }
            let (mut first, mut second) = ((here, 0.0f32), (here, 0.0f32));
            for &(s, w) in &acc[..len] {
                if w > first.1 {
                    second = first;
                    first = (s, w);
                } else if w > second.1 {
                    second = (s, w);
                }
            }
            out.near[i] = first.0;
            if second.1 <= 0.0 || second.0 == first.0 {
                out.far[i] = first.0;
                continue;
            }
            out.far[i] = second.0;
            let share = first.1 / (first.1 + second.1);
            out.edge_m[i] = bspline2_inverse_cdf(share) * box_m;
        }
    }
    out
}

/// Share of a texel on its `near` side of the contour (`0.5..=1`), from the texel's
/// distance to the contour in texels: a one-texel anti-aliasing ramp.
pub(crate) fn near_share(edge_px: f32) -> f32 {
    (0.5 + edge_px).clamp(0.5, 1.0)
}

/// Coverage of a line `half_px` texels either side of the contour, with a one-texel
/// anti-aliased rim.
pub(crate) fn line_cover(edge_px: f32, half_px: f32) -> f32 {
    (half_px + 0.5 - edge_px).clamp(0.0, 1.0)
}

/// Coverage of anti-aliased diagonal stripes at `t = x + y + 1` (texel centres):
/// stripes `on` units wide every `period` units, with a one-unit ramp at each edge.
pub(crate) fn stripe_cover(t: f32, period: f32, on: f32) -> f32 {
    let c = on * 0.5;
    let d = ((t - c + period * 0.5).rem_euclid(period) - period * 0.5).abs();
    (c - d + 0.5).clamp(0.0, 1.0)
}

/// Owner and supply state of one sector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
struct SectorLook {
    owner: Option<u8>,
    cut_off: bool,
}

/// Recompute the territory layer when ownership, supply, the capture points or the
/// colorblind palette change.
/// Returns whether any texel changed.
fn rebuild_territory(fog: &mut FogShroudState, world: &SimWorld, local_team: u8) -> bool {
    let (width, height) = (fog.sectors.width, fog.sectors.height);
    if width == 0 || height == 0 {
        return false;
    }
    let mut looks = [SectorLook::default(); 256];
    let mut key = Vec::with_capacity(1 + fog.sector_ids.len() * 3 + world.points.len() * 8);
    key.push(accessibility::palette() as u8);
    for &sec in &fog.sector_ids {
        let owner = world.sector_owner(sec);
        // Seen from the local seat: 0 is his own team, as on the flags and the rings.
        let seat = owner.map(|team| u8::from(team != local_team));
        let look = SectorLook {
            owner: seat,
            cut_off: owner.is_some_and(|team| !world.is_sector_supplied(team, sec)),
        };
        looks[sec as usize] = look;
        key.extend_from_slice(&[sec, seat.unwrap_or(255), look.cut_off as u8]);
    }
    for p in &world.points {
        key.extend_from_slice(&p.x.to_bits().to_le_bytes());
        key.extend_from_slice(&p.z.to_bits().to_le_bytes());
    }
    if key == fog.territory_key {
        return false;
    }
    fog.territory_key = key;
    let texel_m = fog.playable_width / width as f32;
    let (mut fresh, cutoff) = paint_territory_borders(&fog.sectors, &looks, texel_m);
    let points: Vec<(f32, f32)> = world.points.iter().map(|p| (p.x, p.z)).collect();
    paint_capture_halos(
        &mut fresh,
        &points,
        fog.playable_width,
        fog.playable_height,
        width,
        height,
    );
    // The pulse scales each cut-off texel from what the halos left there.
    fog.cutoff_texels = cutoff
        .into_iter()
        .map(|i| (i, fresh[i as usize][3]))
        .collect();
    let level = cutoff_pulse_level(fog.cutoff_phase);
    for &(i, base) in &fog.cutoff_texels {
        fresh[i as usize][3] = scale_alpha(base, level);
    }
    if fresh == fog.territory {
        return false;
    }
    fog.territory = fresh;
    true
}

/// Strength of the cut-off border pulse `phase` seconds in: a smooth cosine breath
/// from full strength down to [`CUTOFF_PULSE_MIN`] and back.
fn cutoff_pulse_level(phase: f32) -> f32 {
    let t = (phase / CUTOFF_PULSE_SECS).fract();
    let wave = 0.5 + 0.5 * (t * TAU).cos();
    CUTOFF_PULSE_MIN + (1.0 - CUTOFF_PULSE_MIN) * wave
}

fn scale_alpha(base: u8, level: f32) -> u8 {
    (base as f32 * level).round().clamp(0.0, 255.0) as u8
}

/// Advance the cut-off border pulse and rewrite those texels' alpha in the cached
/// layer. Returns whether the layer changed (and needs an upload). Costs nothing
/// while no sector is cut off.
fn pulse_cutoff_borders(fog: &mut FogShroudState, dt: f32) -> bool {
    if fog.cutoff_texels.is_empty() {
        fog.cutoff_phase = 0.0;
        fog.cutoff_timer = 0.0;
        return false;
    }
    fog.cutoff_phase = (fog.cutoff_phase + dt) % CUTOFF_PULSE_SECS;
    fog.cutoff_timer += dt;
    if fog.cutoff_timer < CUTOFF_PULSE_INTERVAL {
        return false;
    }
    fog.cutoff_timer = 0.0;
    let level = cutoff_pulse_level(fog.cutoff_phase);
    let mut changed = false;
    for &(i, base) in &fog.cutoff_texels {
        let a = scale_alpha(base, level);
        if let Some(t) = fog.territory.get_mut(i as usize)
            && t[3] != a
        {
            t[3] = a;
            changed = true;
        }
    }
    changed
}

/// Crisp border stroke colour of a side: [`BORDER_TEAM0_RGB`] for the local team (`0`),
/// [`BORDER_TEAM1_RGB`] for the enemy (`1`), or the colorblind palette's own two, as on the
/// minimap.
fn team_border_rgb(team: u8) -> Option<[u8; 3]> {
    let retail = match team {
        0 => BORDER_TEAM0_RGB,
        1 => BORDER_TEAM1_RGB,
        _ => return None,
    };
    Some(accessibility::side_rgb(team == 0).unwrap_or(retail))
}

fn rgba(rgb: [u8; 3], alpha: f32) -> [u8; 4] {
    [rgb[0], rgb[1], rgb[2], quantize(alpha)]
}

/// Do the grounds of two teams meet here?
fn is_front(here: SectorLook, there: SectorLook) -> bool {
    matches!((here.owner, there.owner), (Some(a), Some(b)) if a != b)
}

/// Coverage of the stripe on this side of a front, `edge_px` texels from the shared edge.
fn twin_cover(edge_px: f32, texel_m: f32) -> f32 {
    let half_px = (BORDER_HALF_M / texel_m).max(BORDER_MIN_HALF_PX);
    let mid_px = (BORDER_TWIN_OFFSET_M / texel_m).max(BORDER_TWIN_MIN_OFFSET_PX);
    line_cover((edge_px - mid_px).abs(), half_px)
}

/// Border colour on the ground of sector `here` where it meets sector `there`. Each side of a
/// front wears the colour of its own owner.
fn border_texel(here: SectorLook, there: SectorLook) -> [u8; 4] {
    if is_front(here, there) {
        return here.owner.and_then(team_border_rgb).map_or([0; 4], |rgb| rgba(rgb, BORDER_FRONT_ALPHA));
    }
    if (here.owner.is_some() && here.cut_off) || (there.owner.is_some() && there.cut_off) {
        return rgba(CUTOFF_RGB, BORDER_CUTOFF_ALPHA);
    }
    match here.owner.or(there.owner).and_then(team_border_rgb) {
        Some(rgb) => rgba(rgb, BORDER_TEAM_ALPHA),
        None => rgba(NEUTRAL_BORDER_RGB, BORDER_NEUTRAL_ALPHA),
    }
}

/// Neutral and owned borders are dashed; the two stripes of a front and a cut-off border stay
/// solid so they read as warnings.
fn border_dashed(here: SectorLook, there: SectorLook) -> bool {
    !is_front(here, there) && !border_is_cutoff(here, there)
}

/// Coverage of the border dash at `s` metres along the border: [`BORDER_DASH_ON_M`]
/// drawn every [`BORDER_DASH_ON_M`] + [`BORDER_DASH_GAP_M`], with a one-texel
/// anti-aliased ramp at each dash end.
pub(crate) fn border_dash_cover(s: f32, texel_m: f32) -> f32 {
    let period = BORDER_DASH_ON_M + BORDER_DASH_GAP_M;
    let c = BORDER_DASH_ON_M * 0.5;
    let d = ((s - c + period * 0.5).rem_euclid(period) - period * 0.5).abs();
    ((c - d) / texel_m.max(0.05) + 0.5).clamp(0.0, 1.0)
}

/// Premultiplied RGBA: colour channels `0..=255` times alpha, alpha `0..=1`.
type Premul = [f32; 4];

fn premul(c: [u8; 4]) -> Premul {
    let a = c[3] as f32 / 255.0;
    [c[0] as f32 * a, c[1] as f32 * a, c[2] as f32 * a, a]
}

fn mix_premul(a: Premul, b: Premul, t: f32) -> Premul {
    std::array::from_fn(|c| a[c] * (1.0 - t) + b[c] * t)
}

fn unpremul(p: Premul) -> [u8; 4] {
    if p[3] <= 1.0e-5 {
        return [0; 4];
    }
    let ch = |c: usize| (p[c] / p[3]).round().clamp(0.0, 255.0) as u8;
    [
        ch(0),
        ch(1),
        ch(2),
        (p[3] * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

/// Is the border between `here` and `there` the cut-off warning line?
fn border_is_cutoff(here: SectorLook, there: SectorLook) -> bool {
    if is_front(here, there) {
        return false;
    }
    (here.owner.is_some() && here.cut_off) || (there.owner.is_some() && there.cut_off)
}

/// The battlefield territory layer: border lines only, never an interior tint (M31).
/// Borders are a thin 0.44 m line ([`BORDER_HALF_M`]) with an anti-aliased rim on the
/// rounded sector shapes, dashed along the border for neutral and owned sectors
/// ([`border_dash_cover`]). Where two teams meet, a solid stripe of each one's colour runs on
/// its own side of the edge ([`twin_cover`]). Every texel away from a border is fully
/// transparent.
#[cfg(test)]
fn paint_territory_layer(
    sectors: &SmoothSectors,
    looks: &[SectorLook; 256],
    texel_m: f32,
) -> Vec<[u8; 4]> {
    paint_territory_borders(sectors, looks, texel_m).0
}

/// [`paint_territory_layer`], plus the indices of the cut-off border texels the pulse
/// animates.
fn paint_territory_borders(
    sectors: &SmoothSectors,
    looks: &[SectorLook; 256],
    texel_m: f32,
) -> (Vec<[u8; 4]>, Vec<u32>) {
    let (width, height) = (sectors.width, sectors.height);
    let mut out = vec![[0u8; 4]; width * height];
    let mut cutoff = Vec::new();
    if sectors.near.len() != width * height || texel_m <= 0.0 {
        return (out, cutoff);
    }
    let look = |sec: u8| -> SectorLook {
        if sec == 0 {
            SectorLook::default()
        } else {
            looks[sec as usize]
        }
    };
    let half_px = (BORDER_HALF_M / texel_m).max(BORDER_MIN_HALF_PX);
    for (i, texel) in out.iter_mut().enumerate() {
        let (near, far) = (sectors.near[i], sectors.far[i]);
        if near == far {
            continue;
        }
        let (here, there) = (look(near), look(far));
        let edge_px = sectors.edge_m[i] / texel_m;
        // The stroke with a one-texel anti-aliased rim; neutral and owned borders are
        // dashed in world space.
        let mut cover = if is_front(here, there) {
            twin_cover(edge_px, texel_m)
        } else {
            line_cover(edge_px, half_px)
        };
        if cover <= 0.0 {
            continue;
        }
        if border_dashed(here, there) {
            let along = sectors.along_m.get(i).copied().unwrap_or(BORDER_DASH_ON_M * 0.5);
            cover *= border_dash_cover(along, texel_m);
        }
        if cover <= 0.0 {
            continue;
        }
        *texel = unpremul(mix_premul(
            [0.0; 4],
            premul(border_texel(here, there)),
            cover,
        ));
        if border_is_cutoff(here, there) {
            cutoff.push(i as u32);
        }
    }
    (out, cutoff)
}

/// A dark band under each capture circle (radius [`CAPTURE_RADIUS_M`]), painted over
/// the wash and the cut-off hatch with anti-aliased rims. The bright 3D capture ring
/// drawn on top always has a dark edge behind it, whatever the sector colour under it.
fn paint_capture_halos(
    out: &mut [[u8; 4]],
    points: &[(f32, f32)],
    pw: f32,
    ph: f32,
    width: usize,
    height: usize,
) {
    if out.len() != width * height || pw <= 0.0 || ph <= 0.0 || width == 0 {
        return;
    }
    let texel_m = pw / width as f32;
    let outer = CAPTURE_RADIUS_M + CAPTURE_HALO_HALF_M + texel_m;
    let halo = premul(rgba(CAPTURE_HALO_RGB, CAPTURE_HALO_ALPHA));
    for &(cx, cz) in points {
        let (Some((x0, x1)), Some((y0, y1))) = (
            cell_span(cx, outer, pw, width),
            cell_span(cz, outer, ph, height),
        ) else {
            continue;
        };
        for py in y0..=y1 {
            let wz = -ph * 0.5 + (py as f32 + 0.5) / height as f32 * ph;
            for px in x0..=x1 {
                let wx = -pw * 0.5 + (px as f32 + 0.5) / width as f32 * pw;
                let off = ((wx - cx).hypot(wz - cz) - CAPTURE_RADIUS_M).abs();
                let cover = line_cover(off / texel_m, CAPTURE_HALO_HALF_M / texel_m);
                if cover > 0.0 {
                    let i = py * width + px;
                    out[i] = unpremul(mix_premul(premul(out[i]), halo, cover));
                }
            }
        }
    }
}

/// Write the mask into the shroud image and make the GPU show it.
///
/// Bevy may upload a modified `Image` as a new GPU texture, and a
/// `StandardMaterial` keeps the bind group it built against the old texture
/// until the material itself changes. Without the touch below the sheet keeps
/// drawing its first upload, a uniform 0.88 shroud over the whole map with no
/// sight holes, which reads as a dim scene with no fog of war at all.
fn upload(
    fog: &FogShroudState,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) {
    let Some(mut image) = images.get_mut(&fog.image_handle) else {
        return;
    };
    let expected = fog.width.saturating_mul(fog.height).saturating_mul(4);
    if pixels(&image).len() != expected || fog.current_alpha.len() * 4 != expected {
        return;
    }
    let Some(texels) = &mut image.data else { return };
    // M82: fog only. The territory lines are drawn by their own sheet under this one.
    paint_into(texels, &fog.current_alpha, &[]);
    paint_offmap_ring(texels, fog.width, fog.height, fog.offmap_alpha);
    touch(materials, &fog.material_handle);
}

/// Queues `AssetEvent::Modified`, which rebuilds the bind group a new texture is read through.
fn touch(materials: &mut Assets<StandardMaterial>, handle: &Handle<StandardMaterial>) {
    if let Some(material) = materials.get_mut(handle) {
        material.into_inner();
    }
}

/// M82: write the territory layer into the line sheet's own texture. A repaint (borders
/// or owners changed) rewrites every texel; the cut-off pulse rewrites only the alpha of
/// its own texels.
fn upload_territory(
    fog: &mut FogShroudState,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) {
    let Some(mut image) = images.get_mut(&fog.territory_image) else {
        return;
    };
    if pixels(&image).len() != fog.territory.len() * 4 {
        return;
    }
    let Some(texels) = &mut image.data else { return };
    if fog.territory_repaint {
        territory_bytes_into(texels, &fog.territory, fog.sectors.width, fog.sectors.height);
        fog.territory_repaint = false;
    } else {
        for &(i, _) in &fog.cutoff_texels {
            if let Some(t) = fog.territory.get(i as usize) {
                texels[i as usize * 4 + 3] = t[3];
            }
        }
    }
    touch(materials, &fog.territory_material);
}

/// The territory layer as straight-alpha RGBA8 for its own texture. A clear texel beside
/// a line takes that line's colour (with alpha 0), so bilinear filtering fades the line
/// out in its own colour instead of toward black.
pub(crate) fn territory_bytes_into(data: &mut [u8], territory: &[[u8; 4]], width: usize, height: usize) {
    if data.len() < territory.len() * 4 || territory.len() != width * height {
        return;
    }
    for (i, t) in territory.iter().enumerate() {
        let dst = i * 4;
        if t[3] != 0 {
            data[dst..dst + 4].copy_from_slice(t);
            continue;
        }
        let (x, y) = (i % width, i / width);
        // Nearly all of the layer is far from any line.
        let (x0, x1) = (x.saturating_sub(1), (x + 1).min(width - 1));
        let lined = (y.saturating_sub(1)..=(y + 1).min(height - 1))
            .any(|ny| territory[ny * width + x0..=ny * width + x1].iter().any(|n| n[3] != 0));
        if !lined {
            data[dst..dst + 4].copy_from_slice(&[0; 4]);
            continue;
        }
        let (mut sum, mut weight) = ([0u32; 3], 0u32);
        for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
            for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                let n = territory[ny * width + nx];
                if n[3] != 0 {
                    let a = u32::from(n[3]);
                    for c in 0..3 {
                        sum[c] += u32::from(n[c]) * a;
                    }
                    weight += a;
                }
            }
        }
        for c in 0..3 {
            data[dst + c] = sum[c].checked_div(weight).unwrap_or(0) as u8;
        }
        data[dst + 3] = 0;
    }
}

/// Hash of the capture points the territory line mesh covers.
fn territory_points_key(world: &SimWorld) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in &world.points {
        p.x.to_bits().hash(&mut h);
        p.z.to_bits().hash(&mut h);
    }
    world.points.len().hash(&mut h);
    h.finish()
}

/// Build the territory line mesh the first time the capture points are known (and again
/// if they ever change): the terrain's own cells under every border and capture halo.
fn sync_territory_mesh(fog: &mut FogShroudState, world: &SimWorld, meshes: &mut Assets<Mesh>) {
    let key = territory_points_key(world);
    if fog.territory_mesh_key == Some(key) {
        return;
    }
    let points: Vec<(f32, f32)> = world.points.iter().map(|p| (p.x, p.z)).collect();
    let mesh = build_territory_mesh(
        &fog.surface,
        &fog.sectors,
        &points,
        fog.playable_width,
        fog.playable_height,
    );
    if let Some(mut slot) = meshes.get_mut(&fog.territory_mesh) {
        *slot = mesh;
        fog.territory_mesh_key = Some(key);
    }
}

/// Paint the sheet's outermost texel ring as off-map shroud (no territory, never
/// unveiled). The sheet runs on over the whole off-map skirt with UVs past `0..1`, so
/// the clamp-to-edge sampler stretches this ring across it: the skirt shows exactly
/// the unexplored shroud, with no bright strip or colour seam at the playable edge.
fn paint_offmap_ring(data: &mut [u8], width: usize, height: usize, alpha: f32) {
    if width == 0 || height == 0 || data.len() < width * height * 4 {
        return;
    }
    let q = quantize(alpha);
    let rgb = shroud_palette()[q as usize];
    let mut put = |i: usize| {
        data[i * 4..i * 4 + 3].copy_from_slice(&rgb);
        data[i * 4 + 3] = q;
    };
    for x in 0..width {
        put(x);
        put((height - 1) * width + x);
    }
    for z in 0..height {
        put(z * width);
        put(z * width + width - 1);
    }
}

fn paint_bytes(alpha: &[f32], territory: &[[u8; 4]]) -> Vec<u8> {
    let mut data = vec![0u8; alpha.len() * 4];
    paint_into(&mut data, alpha, territory);
    data
}

/// Shroud colour at opacity `a`: slate black with a cool-blue mist band along the
/// vision frontier so the fog boundary reads cleanly.
fn shroud_rgb(a: f32) -> [f32; 3] {
    let norm = (a / FOG_ALPHA).clamp(0.0, 1.0);
    let edge = (4.0 * norm * (1.0 - norm)).powi(2);
    std::array::from_fn(|c| SHROUD_RGB[c] as f32 * (1.0 - edge) + EDGE_RGB[c] as f32 * edge)
}

/// [`shroud_rgb`] per uploaded alpha byte, for the common texel with no territory.
fn shroud_palette() -> &'static [[u8; 3]; 256] {
    static PALETTE: OnceLock<[[u8; 3]; 256]> = OnceLock::new();
    PALETTE.get_or_init(|| {
        std::array::from_fn(|q| {
            let rgb = shroud_rgb(q as f32 / 255.0);
            std::array::from_fn(|c| rgb[c].round().clamp(0.0, 255.0) as u8)
        })
    })
}

/// Fog over territory, "over" compositing with straight alpha, in parallel row bands.
fn paint_into(data: &mut [u8], alpha: &[f32], territory: &[[u8; 4]]) {
    if data.len() < alpha.len() * 4 {
        return;
    }
    let chunk = (alpha.len() / 16).max(8192);
    let pool = bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    pool.scope(|s| {
        for (k, (bytes, alpha)) in data
            .chunks_mut(chunk * 4)
            .zip(alpha.chunks(chunk))
            .enumerate()
        {
            let start = (k * chunk).min(territory.len());
            let end = (start + alpha.len()).min(territory.len());
            let territory = &territory[start..end];
            s.spawn(async move { paint_cells(bytes, alpha, territory) });
        }
    });
}

fn paint_cells(data: &mut [u8], alpha: &[f32], territory: &[[u8; 4]]) {
    let palette = shroud_palette();
    for (i, &a) in alpha.iter().enumerate() {
        let dst = i * 4;
        let t = territory.get(i).copied().unwrap_or([0; 4]);
        if t[3] == 0 {
            let q = quantize(a);
            data[dst..dst + 3].copy_from_slice(&palette[q as usize]);
            data[dst + 3] = q;
            continue;
        }
        let fog_rgb = shroud_rgb(a);
        let af = a.clamp(0.0, 1.0);
        let at = t[3] as f32 / 255.0;
        let out_a = af + at * (1.0 - af);
        for c in 0..3 {
            let v = if out_a > 1.0e-5 {
                (fog_rgb[c] * af + t[c] as f32 * at * (1.0 - af)) / out_a
            } else {
                fog_rgb[c]
            };
            data[dst + c] = v.round().clamp(0.0, 255.0) as u8;
        }
        data[dst + 3] = quantize(out_a);
    }
}

fn quantize(alpha: f32) -> u8 {
    (alpha.clamp(0.0, 1.0) * 255.0) as u8
}

/// Sheet vertex coordinates along one axis: the playable span in `segs` even steps,
/// then on outward at the same step to the heightfield's edge (`full_half`), so the
/// shroud also covers the off-map skirt. Returns `(world, uv)` pairs; uv runs `0..1`
/// over the playable span and past it on the skirt.
fn sheet_axis(playable: f32, full_half: f32, segs: usize) -> Vec<(f32, f32)> {
    let step = playable / segs as f32;
    let half = playable * 0.5;
    let mut out: Vec<f32> = (0..=segs).map(|k| -half + k as f32 * step).collect();
    if full_half > half + 0.05 && step > 0.0 {
        let extra = ((full_half - half) / step).ceil() as usize;
        let mut outward: Vec<f32> = (1..=extra)
            .map(|k| (half + k as f32 * step).min(full_half))
            .collect();
        outward.dedup();
        let mut before: Vec<f32> = outward.iter().rev().map(|w| -w).collect();
        before.extend(out);
        before.extend(outward);
        out = before;
    }
    out.into_iter()
        .map(|w| (w, (w + half) / playable))
        .collect()
}

/// Extra lift (m) of the sheet over the off-map skirt, reached one step past the edge,
/// so the coarser skirt terrain never pokes up through the shroud.
const SKIRT_EXTRA_LIFT_M: f32 = 0.6;

/// M82: the visible surface at every heightfield vertex: the ground, the ice over a
/// frozen basin, or the water sheet over a flooded one, whichever is highest. Both fog
/// sheets are seated on it, so neither can pass under the water or the terrain.
#[derive(Clone, Debug, Default)]
pub(crate) struct SurfaceGrid {
    width: usize,
    height: usize,
    cell: f32,
    half_w: f32,
    half_h: f32,
    /// Row-major over `+z`, like `Heightfield::heights`.
    y: Vec<f32>,
}

impl SurfaceGrid {
    pub(crate) fn build(map: &ScenarioMap, ice: Option<&crate::terrain::IceSheetLayout>) -> Self {
        let hf = &map.heightfield;
        let cell = if hf.cell_size.is_finite() && hf.cell_size > 0.0 { hf.cell_size } else { 1.0 };
        let (width, height) = (hf.width.max(2), hf.height.max(2));
        let half_w = (width - 1) as f32 * cell * 0.5;
        let half_h = (height - 1) as f32 * cell * 0.5;
        let water = crate::terrain::flood_water_cells(map);
        // Only on a map so large that the terrain mesh skips heightfield samples.
        let drawn = crate::terrain::drawn_ground_heights(map).filter(|d| d.len() == width * height);
        let mut y = Vec::with_capacity(width * height);
        for gz in 0..height {
            let wz = -half_h + gz as f32 * cell;
            for gx in 0..width {
                let wx = -half_w + gx as f32 * cell;
                let mut h = crate::terrain::frozen_surface_height(map, ice, wx, wz);
                if let Some(drawn) = &drawn {
                    h = h.max(drawn[gz * width + gx]);
                }
                if let Some(w) = water.surface_at(wx, wz) {
                    h = h.max(w);
                }
                y.push(if h.is_finite() { h } else { 0.0 });
            }
        }
        Self { width, height, cell, half_w, half_h, y }
    }

    fn is_empty(&self) -> bool {
        self.y.is_empty()
    }

    fn world_x(&self, gx: usize) -> f32 {
        -self.half_w + gx as f32 * self.cell
    }

    fn world_z(&self, gz: usize) -> f32 {
        -self.half_h + gz as f32 * self.cell
    }

    fn at(&self, gx: usize, gz: usize) -> f32 {
        self.y[gz * self.width + gx]
    }

    /// Grid index range whose cells cover `[lo, hi]` along an axis `count` vertices long.
    fn span(&self, lo: f32, hi: f32, half: f32, count: usize) -> (usize, usize) {
        let last = (count - 1) as f32;
        let a = ((lo + half) / self.cell).floor().clamp(0.0, last);
        let b = ((hi + half) / self.cell).ceil().clamp(0.0, last);
        (a as usize, (b as usize).max(a as usize))
    }

    /// The highest surface over the rect `[x0, x1] x [z0, z1]`: the highest vertex of
    /// every heightfield cell the rect touches (the surface is linear inside a cell).
    pub(crate) fn max_in(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> f32 {
        if self.is_empty() {
            return 0.0;
        }
        let (ax, bx) = self.span(x0, x1, self.half_w, self.width);
        let (az, bz) = self.span(z0, z1, self.half_h, self.height);
        let mut top = f32::NEG_INFINITY;
        for gz in az..=bz {
            for &h in &self.y[gz * self.width + ax..=gz * self.width + bx] {
                top = top.max(h);
            }
        }
        top
    }
}

/// The fog sheet over `map` without a prepared [`SurfaceGrid`].
#[cfg(test)]
fn build_shroud_mesh(
    map: &ScenarioMap,
    ice: Option<&crate::terrain::IceSheetLayout>,
    playable_width: f32,
    playable_height: f32,
) -> Mesh {
    build_shroud_mesh_over(map, &SurfaceGrid::build(map, ice), playable_width, playable_height)
}

/// Fog sheet height at one of its vertices: [`SHROUD_LIFT`] over the highest surface
/// within one sheet step each way. Every corner of a sheet cell then stands at least
/// that far over every point of the cell, so the flat triangles between them can never
/// cut under a bank, a wall of a pit or the water of a pool (M82).
fn shroud_vertex_height(surface: &SurfaceGrid, wx: f32, wz: f32, step_x: f32, step_z: f32) -> f32 {
    surface.max_in(wx - step_x, wz - step_z, wx + step_x, wz + step_z) + SHROUD_LIFT
}

/// The sheet's height at its vertices over the playable map, row by row from the north-west
/// corner.
fn sheet_height_grid(surface: &SurfaceGrid, playable_width: f32, playable_height: f32) -> Vec<f32> {
    let (step_x, step_z) = (playable_width / MESH_SEGMENTS as f32, playable_height / MESH_SEGMENTS as f32);
    (0..=MESH_SEGMENTS)
        .flat_map(|iz| (0..=MESH_SEGMENTS).map(move |ix| (ix, iz)))
        .map(|(ix, iz)| {
            let (x, z) = (ix as f32 * step_x - playable_width * 0.5, iz as f32 * step_z - playable_height * 0.5);
            shroud_vertex_height(surface, x, z, step_x, step_z)
        })
        .collect()
}

fn build_shroud_mesh_over(
    map: &ScenarioMap,
    surface: &SurfaceGrid,
    playable_width: f32,
    playable_height: f32,
) -> Mesh {
    let hf = &map.heightfield;
    let cell = if hf.cell_size.is_finite() && hf.cell_size > 0.0 {
        hf.cell_size
    } else {
        1.0
    };
    let full_half_w = (hf.width.max(2) - 1) as f32 * cell * 0.5;
    let full_half_h = (hf.height.max(2) - 1) as f32 * cell * 0.5;
    let xs = sheet_axis(playable_width, full_half_w, MESH_SEGMENTS);
    let zs = sheet_axis(playable_height, full_half_h, MESH_SEGMENTS);
    let verts_x = xs.len();
    let verts_z = zs.len();
    let segs_x = verts_x - 1;
    let segs_z = verts_z - 1;
    let step_x = playable_width / MESH_SEGMENTS as f32;
    let step_z = playable_height / MESH_SEGMENTS as f32;

    let mut positions = Vec::with_capacity(verts_x * verts_z);
    let mut uvs = Vec::with_capacity(verts_x * verts_z);

    for &(wz, vz) in &zs {
        for &(wx, ux) in &xs {
            let out_x = (wx.abs() - playable_width * 0.5).max(0.0);
            let out_z = (wz.abs() - playable_height * 0.5).max(0.0);
            // Off map the sheet rides a little higher still, over the coarser skirt.
            let t = (out_x / step_x).max(out_z / step_z).min(1.0);
            let y = shroud_vertex_height(surface, wx, wz, step_x, step_z) + SKIRT_EXTRA_LIFT_M * t;
            positions.push([wx, y, wz]);
            uvs.push([ux, vz]);
        }
    }

    let mut normals = Vec::with_capacity(positions.len());
    for iz in 0..verts_z {
        for ix in 0..verts_x {
            let i = iz * verts_x + ix;
            let y_l = if ix > 0 {
                positions[i - 1][1]
            } else {
                positions[i][1]
            };
            let y_r = if ix + 1 < verts_x {
                positions[i + 1][1]
            } else {
                positions[i][1]
            };
            let y_d = if iz > 0 {
                positions[i - verts_x][1]
            } else {
                positions[i][1]
            };
            let y_u = if iz + 1 < verts_z {
                positions[i + verts_x][1]
            } else {
                positions[i][1]
            };
            let mut n = Vec3::new(
                (y_l - y_r) / (2.0 * step_x),
                1.0,
                (y_d - y_u) / (2.0 * step_z),
            );
            let len = n.length();
            if len > 1.0e-5 && n.is_finite() {
                n /= len;
            } else {
                n = Vec3::Y;
            }
            if n.y < 0.05 {
                n = Vec3::Y;
            }
            normals.push([n.x, n.y, n.z]);
        }
    }

    let mut indices = Vec::with_capacity(segs_x * segs_z * 6);
    for iz in 0..segs_z {
        for ix in 0..segs_x {
            let a = (iz * verts_x + ix) as u32;
            let b = a + 1;
            let c = ((iz + 1) * verts_x + ix) as u32;
            let d = c + 1;
            // Counter-clockwise winding facing +Y, matching the terrain mesh. `fog_shade.wesl`
            // works out the sheet's height from the same split.
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// What the territory line entity draws until its real mesh is built: one collapsed
/// triangle under the map.
fn territory_placeholder_mesh() -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, -1.0e4, 0.0]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; 3]);
    mesh.insert_indices(Indices::U32(vec![0, 1, 2]));
    mesh
}

/// Texels of the territory layer a border line or a capture halo can ever paint,
/// whoever owns the sectors: the whole stroke under the dashes, both stripes of a front, and
/// every halo band.
pub(crate) fn territory_line_mask(
    sectors: &SmoothSectors,
    points: &[(f32, f32)],
    pw: f32,
    ph: f32,
) -> Vec<bool> {
    let (width, height) = (sectors.width, sectors.height);
    let mut mask = vec![false; width * height];
    if width == 0 || height == 0 || pw <= 0.0 || ph <= 0.0 {
        return mask;
    }
    let texel_m = pw / width as f32;
    if sectors.near.len() == width * height {
        let half_px = (BORDER_HALF_M / texel_m).max(BORDER_MIN_HALF_PX);
        for (i, m) in mask.iter_mut().enumerate() {
            let edge_px = sectors.edge_m[i] / texel_m;
            *m = sectors.near[i] != sectors.far[i]
                && (line_cover(edge_px, half_px) > 0.0 || twin_cover(edge_px, texel_m) > 0.0);
        }
    }
    let outer = CAPTURE_RADIUS_M + CAPTURE_HALO_HALF_M + texel_m;
    for &(cx, cz) in points {
        let (Some((x0, x1)), Some((y0, y1))) =
            (cell_span(cx, outer, pw, width), cell_span(cz, outer, ph, height))
        else {
            continue;
        };
        for py in y0..=y1 {
            let wz = -ph * 0.5 + (py as f32 + 0.5) / height as f32 * ph;
            for px in x0..=x1 {
                let wx = -pw * 0.5 + (px as f32 + 0.5) / width as f32 * pw;
                let off = ((wx - cx).hypot(wz - cz) - CAPTURE_RADIUS_M).abs();
                if line_cover(off / texel_m, CAPTURE_HALO_HALF_M / texel_m) > 0.0 {
                    mask[py * width + px] = true;
                }
            }
        }
    }
    mask
}

/// M82: the ground-hugging sheet of the territory lines.
///
/// Only the heightfield cells under a border line or a capture halo
/// ([`territory_line_mask`], one texel wider for the bilinear rim) are drawn, each with
/// the terrain's own two triangles (the c-b split of `terrain::build_terrain_mesh`) and
/// its own vertex heights, [`TERRITORY_LINE_LIFT_M`] up. The lines therefore follow every
/// bump and ditch exactly, pass under walls and props instead of over them, and ride on
/// the water where the ground is flooded. Away from the lines nothing is drawn at all.
pub(crate) fn build_territory_mesh(
    surface: &SurfaceGrid,
    sectors: &SmoothSectors,
    points: &[(f32, f32)],
    pw: f32,
    ph: f32,
) -> Mesh {
    let mask = territory_line_mask(sectors, points, pw, ph);
    let (tw, th) = (sectors.width, sectors.height);
    if surface.is_empty() || tw == 0 || th == 0 || !mask.iter().any(|&m| m) {
        return territory_placeholder_mesh();
    }
    let (cells_x, cells_z) = (surface.width - 1, surface.height - 1);
    let mut wanted = vec![false; cells_x * cells_z];
    let (texel_x, texel_z) = (pw / tw as f32, ph / th as f32);
    for (i, _) in mask.iter().enumerate().filter(|(_, m)| **m) {
        let (px, py) = (i % tw, i / tw);
        // The texel and its neighbours: bilinear filtering spreads it one texel out.
        let x0 = -pw * 0.5 + (px as f32 - 1.0) * texel_x;
        let z0 = -ph * 0.5 + (py as f32 - 1.0) * texel_z;
        let (ax, bx) = surface.span(x0, x0 + 3.0 * texel_x, surface.half_w, surface.width);
        let (az, bz) = surface.span(z0, z0 + 3.0 * texel_z, surface.half_h, surface.height);
        for cz in az..bz.min(cells_z) {
            for cx in ax..bx.min(cells_x) {
                // Keep to the playable rect: the texture clamps past its edge.
                let (mx, mz) = (surface.world_x(cx) + surface.cell * 0.5, surface.world_z(cz) + surface.cell * 0.5);
                if mx.abs() <= pw * 0.5 && mz.abs() <= ph * 0.5 {
                    wanted[cz * cells_x + cx] = true;
                }
            }
        }
    }
    let mut vertex_id = vec![u32::MAX; surface.width * surface.height];
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for cz in 0..cells_z {
        for cx in 0..cells_x {
            if !wanted[cz * cells_x + cx] {
                continue;
            }
            let mut id = |gx: usize, gz: usize| -> u32 {
                let slot = &mut vertex_id[gz * surface.width + gx];
                if *slot == u32::MAX {
                    let (x, z) = (surface.world_x(gx), surface.world_z(gz));
                    *slot = positions.len() as u32;
                    positions.push([x, surface.at(gx, gz) + TERRITORY_LINE_LIFT_M, z]);
                    uvs.push([(x + pw * 0.5) / pw, (z + ph * 0.5) / ph]);
                }
                *slot
            };
            let (a, b, c, d) = (id(cx, cz), id(cx + 1, cz), id(cx, cz + 1), id(cx + 1, cz + 1));
            // The terrain's own split, so the sheet is parallel to the ground everywhere.
            indices.extend_from_slice(&[a, c, b, c, d, b]);
        }
    }
    if indices.is_empty() {
        return territory_placeholder_mesh();
    }
    let n = positions.len();
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; n]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; n]);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn replay_fog_mode_overrides_the_match_pov_only_while_playing() {
        let mut replay = ReplayPlaybackState::default();
        assert_eq!(effective_fog_pov(FogPov::Team1Red, None), FogPov::Team1Red);
        assert_eq!(
            effective_fog_pov(FogPov::Team1Red, Some(&replay)),
            FogPov::Team1Red,
            "an idle replay state leaves the match POV alone"
        );
        replay.active = true;
        assert_eq!(
            effective_fog_pov(FogPov::Team1Red, Some(&replay)),
            FogPov::ObserverAll,
            "replays open on the observer view"
        );
        replay.cycle_pov(false);
        assert_eq!(
            effective_fog_pov(FogPov::Team1Red, Some(&replay)),
            FogPov::Team0Blue
        );
        replay.cycle_pov(false);
        assert_eq!(
            effective_fog_pov(FogPov::ObserverAll, Some(&replay)),
            FogPov::Team1Red
        );
    }

    fn flat(_: f32, _: f32) -> f32 {
        0.0
    }

    #[test]
    fn a_house_casts_a_sight_shadow_behind_it() {
        let house = [Disc {
            x: 10.0,
            z: 0.0,
            r: 3.0,
        }];
        let rays = cast_sight_rays(0.0, 0.0, 40.0, &house, &[], &[], &flat);
        // In front of the wall and to the side are visible.
        assert!(rays.sees(6.0, 0.0, 6.0));
        assert!(rays.sees(0.0, 20.0, 20.0));
        // Straight behind the house is shadowed.
        assert!(!rays.sees(25.0, 0.0, 25.0));
        assert!(!rays.sees(35.0, 1.0, (35.0f32 * 35.0 + 1.0).sqrt()));
    }

    #[test]
    fn a_garrison_inside_its_building_sees_out() {
        let house = [Disc {
            x: 0.0,
            z: 0.0,
            r: 4.0,
        }];
        let rays = cast_sight_rays(0.5, 0.0, 35.0, &house, &[], &[], &flat);
        assert!(rays.sees(20.0, 0.0, 20.0));
        assert!(rays.sees(-20.0, 5.0, (400.0f32 + 25.0).sqrt()));
    }

    #[test]
    fn smoke_blocks_sight_and_blinds_a_squad_inside_it() {
        let smoke = [Disc {
            x: 12.0,
            z: 0.0,
            r: 4.0,
        }];
        let rays = cast_sight_rays(0.0, 0.0, 40.0, &[], &smoke, &[], &flat);
        assert!(!rays.sees(28.0, 0.0, 28.0));
        assert!(rays.sees(-20.0, 0.0, 20.0));
        let blind = cast_sight_rays(12.0, 0.0, 40.0, &[], &smoke, &[], &flat);
        assert!(blind.sees(2.0, 0.0, 2.0), "near sight survives");
        assert!(!blind.sees(-20.0, 0.0, 20.0));
    }

    #[test]
    fn a_ridge_hides_the_valley_behind_it() {
        // 8 m ridge at x 14..18, valley floor 0 beyond it.
        let ridge = |x: f32, _z: f32| if (14.0..18.0).contains(&x) { 8.0 } else { 0.0 };
        let rays = cast_sight_rays(0.0, 0.0, 40.0, &[], &[], &[], &ridge);
        assert!(rays.sees(10.0, 0.0, 10.0));
        assert!(
            !rays.sees(24.0, 0.0, 24.0),
            "ground just behind the ridge is hidden"
        );
        assert!(rays.sees(0.0, 30.0, 30.0), "the open side stays visible");
    }

    #[test]
    fn territory_layer_draws_borders_frontline_and_cutoff_border_without_any_fill() {
        // Sector 1 | sector 2 | sector 3 over a 96 × 32 m strip, one texel per metre.
        let grid = TerritoryGrid {
            width: 3,
            height: 1,
            sectors: vec![1, 2, 3],
        };
        let (w, h) = (96usize, 32usize);
        let sectors = sheet_sectors(&grid, 96.0, 32.0, w, h);
        let mut looks = [SectorLook::default(); 256];
        looks[1] = SectorLook {
            owner: Some(0),
            cut_off: false,
        };
        looks[2] = SectorLook {
            owner: Some(1),
            cut_off: false,
        };
        looks[3] = SectorLook {
            owner: Some(1),
            cut_off: true,
        };
        let layer = paint_territory_layer(&sectors, &looks, 1.0);
        let row = h / 2;
        // M31: the interior of an owned sector carries no tint on the battlefield.
        assert_eq!(layer[row * w + 12], [0; 4]);
        // The contour sits exactly on the cell edge at x = 32: a solid stripe of each owner's
        // colour runs on its own side of it.
        let front = rgba(BORDER_TEAM0_RGB, BORDER_FRONT_ALPHA);
        let dist = |a: [u8; 4], rgb: [u8; 3]| -> i32 {
            (0..3).map(|c| (a[c] as i32 - rgb[c] as i32).abs()).sum()
        };
        for (x, own, other) in [
            (31, BORDER_TEAM0_RGB, BORDER_TEAM1_RGB),
            (32, BORDER_TEAM1_RGB, BORDER_TEAM0_RGB),
        ] {
            let t = layer[row * w + x];
            assert!(t[3] as i32 >= front[3] as i32 / 2, "x={x}: {t:?}");
            assert!(
                t[3] < front[3],
                "x={x}: a thin stroke, not a two-texel band"
            );
            assert!(
                dist(t, own) < dist(t, other),
                "x={x}: {t:?}"
            );
        }
        // Edge between red 2 and cut-off red 3 reads as the cut-off colour.
        let cut = layer[row * w + 64];
        assert!(
            dist(cut, CUTOFF_RGB) < dist(cut, BORDER_TEAM1_RGB),
            "{cut:?}"
        );
        assert!(cut[3] as i32 >= rgba(CUTOFF_RGB, BORDER_CUTOFF_ALPHA)[3] as i32 / 2);
        // Two texels off the contour the stripes are already gone: crisp, no wide band,
        // and no wash behind them.
        for x in [28, 29, 34, 35] {
            assert_eq!(layer[row * w + x], [0; 4], "x={x}");
        }
        // The cut-off sector has no hatch or tint inside: only its border warns.
        assert!((70..90).all(|x| layer[row * w + x] == [0; 4]));
        // Every row of the solid frontline is drawn, not just one.
        for y in 0..h {
            let t = layer[y * w + 32];
            assert!(t[3] as i32 >= front[3] as i32 / 2, "y={y}: {t:?}");
        }
    }

    /// M30: sector borders are crisp thin lines, never the old 2.5-3 m milky band, and
    /// neutral and owned borders are dashed in world space (2.2 m on, 1.4 m off).
    #[test]
    fn territory_borders_are_thin_crisp_dashed_lines() {
        // Two sectors split at x = 32 m over a 64 × 64 m map.
        let grid = TerritoryGrid {
            width: 2,
            height: 1,
            sectors: vec![1, 2],
        };
        let neutral = [SectorLook::default(); 256];
        let mut owned = neutral;
        owned[1].owner = Some(0);
        let mut front = owned;
        front[2].owner = Some(1);
        for (tex, texel_m) in [(256usize, 0.25f32), (128, 0.5)] {
            let sectors = sheet_sectors(&grid, 64.0, 64.0, tex, tex);
            let layer = paint_territory_layer(&sectors, &neutral, texel_m);
            // Across the line: only the stroke paints neutral ground, so its footprint is
            // the line width plus one anti-aliased texel.
            let max_footprint_m = (2.0 * BORDER_HALF_M).max(texel_m) + 2.0 * texel_m;
            let mut row_peak = Vec::with_capacity(tex);
            for row in 0..tex {
                let lit = (0..tex).filter(|&x| layer[row * tex + x][3] > 0).count();
                assert!(
                    lit as f32 * texel_m <= max_footprint_m + 1.0e-3,
                    "texel {texel_m}: row {row} footprint {lit} texels"
                );
                row_peak.push((0..tex).map(|x| layer[row * tex + x][3]).max().unwrap());
            }
            // Along the line (z): dashes and gaps alternate with the retail period. A row
            // is "on" where the dash covers at least half of it.
            let peak = *row_peak.iter().max().unwrap();
            assert!(peak > 0, "texel {texel_m}: border drawn");
            let on: Vec<bool> = row_peak
                .iter()
                .map(|&a| a as u32 * 2 >= peak as u32)
                .collect();
            let on_share = on.iter().filter(|&&o| o).count() as f32 / tex as f32;
            let want = BORDER_DASH_ON_M / (BORDER_DASH_ON_M + BORDER_DASH_GAP_M);
            assert!(
                (on_share - want).abs() < 0.12,
                "texel {texel_m}: dash share {on_share} vs {want}"
            );
            assert!(
                row_peak.iter().filter(|&&a| a == 0).count() > tex / 16,
                "texel {texel_m}: the gaps are empty"
            );
            let runs = (1..tex).filter(|&y| on[y] && !on[y - 1]).count();
            let period = BORDER_DASH_ON_M + BORDER_DASH_GAP_M;
            let expect = 64.0 / period;
            assert!(
                (runs as f32 - expect).abs() <= 3.0,
                "texel {texel_m}: {runs} dashes over 64 m, want ~{expect}"
            );
            // The strongest texel is the neutral colour at its subtle alpha, never more.
            assert!(peak <= rgba(NEUTRAL_BORDER_RGB, BORDER_NEUTRAL_ALPHA)[3]);
            // Owned borders take the crisp steel blue at the owned alpha.
            let owned_layer = paint_territory_layer(&sectors, &owned, texel_m);
            let blue = (0..tex * tex)
                .map(|i| owned_layer[i])
                .filter(|t| t[3] > 40)
                .collect::<Vec<_>>();
            assert!(!blue.is_empty(), "texel {texel_m}: owned border drawn");
            for t in &blue {
                assert!(t[2] > t[0] && t[3] <= rgba(BORDER_TEAM0_RGB, BORDER_TEAM_ALPHA)[3]);
            }
            // The frontline between the two teams stays a solid, undashed line.
            let front_layer = paint_territory_layer(&sectors, &front, texel_m);
            for row in 0..tex {
                let peak = (0..tex)
                    .map(|x| front_layer[row * tex + x][3])
                    .max()
                    .unwrap();
                assert!(
                    peak as i32 >= rgba(BORDER_TEAM0_RGB, BORDER_FRONT_ALPHA)[3] as i32 / 2,
                    "texel {texel_m}: frontline row {row} has a gap"
                );
            }
        }
    }

    /// Two sectors side by side, split at the middle of a 64 m map, held by these teams.
    fn front_of(left: u8, right: u8) -> (TerritoryGrid, [SectorLook; 256]) {
        let grid = TerritoryGrid { width: 2, height: 1, sectors: vec![1, 2] };
        let mut looks = [SectorLook::default(); 256];
        looks[1].owner = Some(left);
        looks[2].owner = Some(right);
        (grid, looks)
    }

    /// #84: where the grounds of two teams meet, a stripe of each one's colour runs on its own
    /// side of the edge, along its whole length.
    #[test]
    fn a_front_is_two_stripes_each_in_the_colour_of_its_own_ground() {
        for (left, right) in [(0u8, 1u8), (1, 0)] {
            let (grid, looks) = front_of(left, right);
            for (tex, texel_m) in [(256usize, 0.25f32), (64, 1.0)] {
                let sectors = sheet_sectors(&grid, 64.0, 64.0, tex, tex);
                let layer = paint_territory_layer(&sectors, &looks, texel_m);
                for row in 0..tex {
                    let mut lit = [0; 2];
                    for x in 0..tex {
                        let t = layer[row * tex + x];
                        if t[3] == 0 {
                            continue;
                        }
                        let side = usize::from(x >= tex / 2);
                        let own = team_border_rgb([left, right][side]).unwrap();
                        assert!((0..3).all(|c| t[c].abs_diff(own[c]) <= 2), "{texel_m} ({x}, {row}): {t:?}");
                        lit[side] += 1;
                    }
                    assert!(lit[0] > 0 && lit[1] > 0, "{texel_m} row {row}: {lit:?}");
                }
                if texel_m < 0.5 {
                    // Fine enough to see the ground between them.
                    let row = &layer[tex * (tex / 2)..][..tex];
                    let core = row.iter().map(|t| t[3]).max().unwrap();
                    assert!(row[tex / 2][3] < core && row[tex / 2 - 1][3] < core, "a gap at the edge");
                }
            }
        }
    }

    /// The sheet is cut once, before anybody owns anything: it has room for every front.
    #[test]
    fn every_front_texel_lies_on_the_line_sheet() {
        let (grid, looks) = front_of(0, 1);
        for (tex, texel_m) in [(256usize, 0.25f32), (64, 1.0)] {
            let sectors = sheet_sectors(&grid, 64.0, 64.0, tex, tex);
            let layer = paint_territory_layer(&sectors, &looks, texel_m);
            let sheet = territory_line_mask(&sectors, &[], 64.0, 64.0);
            assert!(layer.iter().any(|t| t[3] > 0));
            assert!(layer.iter().zip(&sheet).all(|(t, &on)| t[3] == 0 || on), "{texel_m}");
        }
    }

    /// A border is measured from one end to the other, a metre for each metre of it.
    #[test]
    fn a_border_is_measured_from_end_to_end() {
        let n = 32usize;
        let sectors = (0..n * n).map(|i| if i % n >= i / n { 1 } else { 2 }).collect();
        let grid = TerritoryGrid { width: n, height: n, sectors };
        let tex = 256usize;
        let smooth = sheet_sectors(&grid, 64.0, 64.0, tex, tex);
        // It runs beside x == z, 90.5 m from corner to corner.
        let at = |y: usize| {
            let row = y * tex..(y + 1) * tex;
            let i = row.min_by(|&a, &b| smooth.edge_m[a].total_cmp(&smooth.edge_m[b])).unwrap();
            smooth.along_m[i]
        };
        let turned = at(240) < at(15);
        for k in (15..240).step_by(7) {
            let along = k as f32 * 0.25 * std::f32::consts::SQRT_2;
            let want = if turned { 90.51 - along } else { along };
            assert!((at(k) - want).abs() < 1.5, "{k}: {} m, not {want}", at(k));
        }
        // The dash: full on its centre, empty mid-gap, anti-aliased at its ends.
        assert_eq!(border_dash_cover(BORDER_DASH_ON_M * 0.5, 0.25), 1.0);
        assert_eq!(
            border_dash_cover(BORDER_DASH_ON_M + BORDER_DASH_GAP_M * 0.5, 0.25),
            0.0
        );
        let end = border_dash_cover(BORDER_DASH_ON_M, 0.25);
        assert!(end > 0.0 && end < 1.0, "{end}");
    }

    /// M31 (JD: "sectors should be shaded on minimap, but not on map, just the borders
    /// are shaded on the real map"): over a map of owned, enemy, neutral and cut-off
    /// sectors, every texel farther than the border line plus its anti-aliased rim
    /// from a sector edge is fully transparent. Only border lines paint the ground.
    #[test]
    #[allow(clippy::needless_range_loop)] // walks four parallel per-texel arrays
    fn battlefield_territory_has_zero_interior_tint_only_border_lines() {
        // 4 x 4 sectors of 16 m on a 64 m map, ids 1..=16.
        let n = 4usize;
        let grid = TerritoryGrid {
            width: n,
            height: n,
            sectors: (1..=(n * n) as u8).collect(),
        };
        let mut looks = [SectorLook::default(); 256];
        for (id, look) in looks.iter_mut().enumerate().take(17).skip(1) {
            *look = match id % 4 {
                0 => SectorLook::default(),
                1 => SectorLook {
                    owner: Some(0),
                    cut_off: false,
                },
                2 => SectorLook {
                    owner: Some(1),
                    cut_off: false,
                },
                _ => SectorLook {
                    owner: Some(id as u8 % 2),
                    cut_off: true,
                },
            };
        }
        for (tex, texel_m) in [(256usize, 0.25f32), (64, 1.0)] {
            let sectors = sheet_sectors(&grid, 64.0, 64.0, tex, tex);
            let (layer, cutoff) = paint_territory_borders(&sectors, &looks, texel_m);
            let rim_m = BORDER_TWIN_OFFSET_M.max(BORDER_TWIN_MIN_OFFSET_PX * texel_m)
                + BORDER_HALF_M.max(BORDER_MIN_HALF_PX * texel_m)
                + texel_m;
            let mut interior = 0usize;
            let mut lit = 0usize;
            for i in 0..tex * tex {
                let edge_m = if sectors.near[i] == sectors.far[i] {
                    f32::INFINITY
                } else {
                    sectors.edge_m[i]
                };
                if layer[i][3] > 0 {
                    lit += 1;
                }
                if edge_m > rim_m {
                    interior += 1;
                    assert_eq!(
                        layer[i], [0; 4],
                        "texel {texel_m}: interior texel {i} tinted"
                    );
                }
            }
            assert!(interior > tex * tex / 2, "texel {texel_m}: {interior}");
            assert!(lit > 0, "texel {texel_m}: borders drawn");
            // Lines are thin: they cover a small share of the ground.
            assert!(
                (lit as f32) < (tex * tex) as f32 * 0.25,
                "texel {texel_m}: {lit} lit texels"
            );
            // The cut-off borders are recorded for the pulse, and they are orange.
            assert!(!cutoff.is_empty());
            for &i in &cutoff {
                let t = layer[i as usize];
                assert!(t[3] > 0 && t[0] > t[2], "cut-off texel {t:?}");
            }
        }
    }

    /// The cut-off border breathes: its alpha follows the pulse between
    /// [`CUTOFF_PULSE_MIN`] and full strength, re-uploading at most at 15 Hz, and the
    /// rest of the layer never changes.
    #[test]
    fn cutoff_borders_pulse_and_other_texels_stay_put() {
        assert!((cutoff_pulse_level(0.0) - 1.0).abs() < 1e-6);
        let low = cutoff_pulse_level(CUTOFF_PULSE_SECS * 0.5);
        assert!((low - CUTOFF_PULSE_MIN).abs() < 1e-4, "{low}");
        let grid = TerritoryGrid {
            width: 2,
            height: 1,
            sectors: vec![1, 2],
        };
        let mut fog = blank_fog(64.0, 64.0, 64, 64);
        fog.sectors = sheet_sectors(&grid, 64.0, 64.0, 64, 64);
        let mut looks = [SectorLook::default(); 256];
        looks[1] = SectorLook {
            owner: Some(0),
            cut_off: true,
        };
        let (layer, cutoff) = paint_territory_borders(&fog.sectors, &looks, 1.0);
        assert!(!cutoff.is_empty());
        fog.cutoff_texels = cutoff.iter().map(|&i| (i, layer[i as usize][3])).collect();
        fog.territory = layer.clone();
        // Under the upload interval nothing is rewritten.
        assert!(!pulse_cutoff_borders(&mut fog, CUTOFF_PULSE_INTERVAL * 0.5));
        // Half a pulse later the warning line has dimmed.
        assert!(pulse_cutoff_borders(
            &mut fog,
            CUTOFF_PULSE_SECS * 0.5 - CUTOFF_PULSE_INTERVAL * 0.5
        ));
        for &(i, base) in &fog.cutoff_texels {
            let a = fog.territory[i as usize][3];
            assert!(a < base || base < 3, "texel {i}: {a} vs {base}");
        }
        let untouched: std::collections::HashSet<u32> =
            fog.cutoff_texels.iter().map(|&(i, _)| i).collect();
        for (i, t) in fog.territory.iter().enumerate() {
            if !untouched.contains(&(i as u32)) {
                assert_eq!(*t, layer[i]);
            }
        }
        // No cut-off sector: the pulse is free and silent.
        let mut quiet = blank_fog(64.0, 64.0, 64, 64);
        assert!(!pulse_cutoff_borders(&mut quiet, 1.0));
    }

    /// A stair-stepped sector boundary on the 2 m grid paints as a smooth rounded
    /// curve: the dominant sector follows the diagonal, not the 2 m staircase, and
    /// the fill crosses over through anti-aliased texels instead of hard steps.
    #[test]
    fn staircase_territory_borders_come_out_smooth_and_anti_aliased() {
        // 32 × 32 cells of 2 m: sector 1 below the diagonal x == z, sector 2 above.
        let n = 32usize;
        let sectors: Vec<u8> = (0..n * n)
            .map(|i| if i % n >= i / n { 1 } else { 2 })
            .collect();
        let grid = TerritoryGrid {
            width: n,
            height: n,
            sectors,
        };
        let (pw, tex) = (64.0f32, 256usize);
        let texel_m = pw / tex as f32;
        let smooth = sheet_sectors(&grid, pw, pw, tex, tex);
        let world = |x: usize| -pw * 0.5 + (x as f32 + 0.5) * texel_m;
        // The raw grid assigns (x, z) by the 2 m cell, a staircase; the smoothed owner
        // follows the true diagonal: texels just on either side of x == z flip with it.
        let mut stair_off = 0;
        for py in 40..216 {
            for px in 40..216 {
                let (wx, wz) = (world(px), world(py));
                // Cells with cell_x >= cell_z are sector 1, so the staircase's mean
                // line is x - z = -1 m.
                let d = (wx - wz + 1.0) / std::f32::consts::SQRT_2;
                if d.abs() < 0.3 || d.abs() > 1.5 {
                    continue;
                }
                let raw = grid.sector_at_world(wx, wz, pw, pw);
                let want = if d > 0.0 { 1 } else { 2 };
                if raw != want {
                    stair_off += 1;
                }
                assert_eq!(smooth.near[py * tex + px], want, "({px}, {py}) d={d}");
            }
        }
        assert!(
            stair_off > 100,
            "the raw grid is a staircase ({stair_off} texels)"
        );
        // The contour distance tracks the true diagonal within a quarter metre.
        for py in (48..208).step_by(7) {
            for px in (48..208).step_by(5) {
                let d = ((world(px) - world(py) + 1.0) / std::f32::consts::SQRT_2).abs();
                if d < 1.0 {
                    let e = smooth.edge_m[py * tex + px];
                    assert!((e - d).abs() < 0.25, "({px}, {py}) edge {e} vs {d}");
                }
            }
        }
        // Painted across the border: the stroke fades in and out through partially
        // covered texels on both sides instead of jumping straight from wash to line.
        let mut looks = [SectorLook::default(); 256];
        looks[1].owner = Some(0);
        looks[2].owner = Some(1);
        let layer = paint_territory_layer(&smooth, &looks, texel_m);
        let line_a = rgba(BORDER_TEAM0_RGB, BORDER_FRONT_ALPHA)[3] as i32;
        for row in [64usize, 100, 128, 171, 200] {
            let alphas: Vec<i32> = (0..tex).map(|x| layer[row * tex + x][3] as i32).collect();
            let rims = alphas.iter().filter(|&&a| a > 5 && a < line_a - 5).count();
            assert!(
                rims >= 2,
                "row {row}: anti-aliased rim on both sides, {rims}"
            );
            let max_step = alphas
                .windows(2)
                .map(|p| (p[1] - p[0]).abs())
                .max()
                .unwrap();
            assert!(max_step < 160, "row {row}: no hard step, max {max_step}");
            assert!(
                alphas.contains(&line_a),
                "row {row}: a solid line core"
            );
        }
    }

    /// The dashes of a neutral border are thin and apart on a map of any official size. On the
    /// shroud's 512 texels they were a metre wide on Hamburg and ran together into white mist.
    #[test]
    fn neutral_borders_stay_thin_dashes_on_large_maps() {
        for (pw, ph) in [(256.0, 256.0), (448.0, 448.0), (512.0, 384.0)] {
            let (w, h) = territory_texels(pw, ph);
            let texel = pw / w as f32;
            assert!(texel <= 0.51 && (ph / h as f32 - texel).abs() < 0.01, "{pw}x{ph}: {w}x{h}");
            assert!(w.max(h) <= TERRITORY_TEX_MOST as usize);
            let grid = TerritoryGrid { width: 2, height: 1, sectors: vec![1, 2] };
            let sectors = sheet_sectors(&grid, pw, ph, w, h);
            let layer = paint_territory_layer(&sectors, &[SectorLook::default(); 256], texel);
            let across = |y: usize| layer[y * w..(y + 1) * w].iter().map(|t| f32::from(t[3]) / 255.0 / BORDER_NEUTRAL_ALPHA).sum::<f32>() * texel;
            let widths: Vec<f32> = (h / 4..h * 3 / 4).map(across).collect();
            let widest = widths.iter().copied().fold(0.0, f32::max);
            assert!((0.35..0.6).contains(&widest), "{pw}x{ph}: a line {widest:.2} m wide");
            let gaps = widths.iter().filter(|&&m| m < 0.05).count() as f32 / widths.len() as f32;
            let gap = BORDER_DASH_GAP_M / (BORDER_DASH_ON_M + BORDER_DASH_GAP_M);
            assert!(gaps > gap * 0.6, "{pw}x{ph}: only {gaps:.2} of the border is gap");
        }
    }

    /// A slanting border has dashes as long as a straight one, however far from the middle of
    /// the map it runs: each used to fall apart into beads.
    #[test]
    fn slanting_borders_have_whole_dashes() {
        let cells = 200usize;
        for (run, rise) in [(1, 1), (3, 1), (1, 4), (5, 2), (2, 5), (7, 3)] {
            let sectors = (0..cells * cells).map(|i| if (i % cells) * rise >= (i / cells) * run { 1 } else { 2 }).collect();
            let grid = TerritoryGrid { width: cells, height: cells, sectors };
            let (size, tex) = (400.0, 1000);
            let smooth = sheet_sectors(&grid, size, size, tex, tex);
            let layer = paint_territory_layer(&smooth, &[SectorLook::default(); 256], 0.4);
            // Along the border, a texel at a time: how often a dash begins.
            let len = (run as f32).hypot(rise as f32);
            let (dx, dz) = (run as f32 / len, rise as f32 / len);
            let steps = 0.95 * tex as f32 / dx.max(dz);
            let lit = |along: f32| {
                (-8..=8).map(|k| k as f32 * 0.5).any(|side| {
                    let (x, y) = (along * dx - side * dz, along * dz + side * dx);
                    x >= 0.0 && y >= 0.0 && layer[(y as usize).min(tex - 1) * tex + (x as usize).min(tex - 1)][3] > 50
                })
            };
            let on: Vec<bool> = (20..steps as usize).map(|i| lit(i as f32)).collect();
            let begun = on.windows(2).filter(|w| !w[0] && w[1]).count() as f32;
            let want = on.len() as f32 * 0.4 / (BORDER_DASH_ON_M + BORDER_DASH_GAP_M);
            assert!((begun / want - 1.0).abs() < 0.2, "{run}:{rise}: {begun} dashes where {want:.0} fit");
            // And each is as long as the next: no beads, no double ones.
            let runs: Vec<(bool, usize)> = on.chunk_by(|a, b| a == b).map(|run| (run[0], run.len())).collect();
            for &(lit, texels) in &runs[1..runs.len() - 1] {
                let metres = texels as f32 * 0.4;
                let usual = if lit { BORDER_DASH_ON_M } else { BORDER_DASH_GAP_M };
                assert!((metres - usual).abs() < 1.0, "{run}:{rise}: {metres:.1} m of {usual} (drawn: {lit})");
            }
        }
    }

    /// Ownership and supply are cached: an unchanged sim does not repaint the layer,
    /// a flipped sector does.
    #[test]
    fn territory_layer_repaints_only_when_ownership_changes() {
        let mut map = flat_map();
        map.territory = Some(TerritoryGrid {
            width: 2,
            height: 1,
            sectors: vec![1, 2],
        });
        let world = SimWorld::from_map(map.clone(), 7);
        let mut fog = blank_fog(256.0, 256.0, 128, 128);
        fog.sectors = sheet_sectors(map.territory.as_ref().unwrap(), 256.0, 256.0, 128, 128);
        fog.sector_ids = fog.sectors.present();
        assert_eq!(fog.sector_ids, vec![1, 2]);
        rebuild_territory(&mut fog, &world, 0);
        let key = fog.territory_key.clone();
        assert!(!key.is_empty());
        assert!(
            !rebuild_territory(&mut fog, &world, 0),
            "same owners and supply: cached layer"
        );
        assert_eq!(fog.territory_key, key);
        fog.territory_key[1] ^= 1;
        rebuild_territory(&mut fog, &world, 0);
        assert_eq!(fog.territory_key, key, "a changed key repaints and re-keys");
    }

    /// BUG-726: the lines on the ground wear the palette of the minimap, and take a new one in
    /// the middle of a match. The retail colours are written out: they must not move.
    #[test]
    fn ground_borders_follow_the_colorblind_palette() {
        use crate::accessibility::{ColorPalette, side_rgb, with_palette};
        let owned = |team| SectorLook { owner: Some(team), cut_off: false };
        let none = SectorLook::default();
        let mut map = flat_map();
        // The two bases, and nobody's ground between them.
        map.territory = Some(TerritoryGrid { width: 4, height: 1, sectors: vec![1, 2, 3, 4] });
        let world = SimWorld::from_map(map.clone(), 7);
        let mut fog = blank_fog(256.0, 256.0, 128, 128);
        fog.sectors = sheet_sectors(map.territory.as_ref().unwrap(), 256.0, 256.0, 128, 128);
        fog.sector_ids = fog.sectors.present();

        let mut sides = HashSet::new();
        for palette in ColorPalette::ALL {
            with_palette(palette, || {
                let (ours, theirs) = match palette {
                    ColorPalette::Default => ([90, 130, 180], [200, 0, 0]),
                    _ => (side_rgb(true).unwrap(), side_rgb(false).unwrap()),
                };
                assert!(sides.insert((ours, theirs)), "{palette:?}: colours of its own");
                for (team, rgb) in [(0, ours), (1, theirs)] {
                    let want = rgba(rgb, BORDER_TEAM_ALPHA);
                    assert_eq!(border_texel(owned(team), none), want, "{palette:?}");
                    assert_eq!(border_texel(none, owned(team)), want, "{palette:?}");
                    assert_eq!(border_texel(owned(team), owned(team)), want, "{palette:?}");
                }
                // On a front each side of the edge wears its own.
                assert_eq!(border_texel(owned(0), owned(1)), rgba(ours, BORDER_FRONT_ALPHA), "{palette:?}");
                assert_eq!(border_texel(owned(1), owned(0)), rgba(theirs, BORDER_FRONT_ALPHA), "{palette:?}");
                // Lines that belong to no side keep their colours.
                assert_eq!(border_texel(none, none), rgba([218, 222, 226], BORDER_NEUTRAL_ALPHA));
                let cut = SectorLook { cut_off: true, ..owned(0) };
                assert_eq!(border_texel(cut, none), rgba([236, 148, 56], BORDER_CUTOFF_ALPHA));

                assert!(rebuild_territory(&mut fog, &world, 1), "{palette:?}: painted anew");
                assert!(!rebuild_territory(&mut fog, &world, 1), "{palette:?}: and then cached");
                let painted = |rgb: [u8; 3]| {
                    let near = |t: &[u8; 4]| t[3] > 0 && (0..3).all(|c| t[c].abs_diff(rgb[c]) <= 2);
                    fog.territory.iter().any(near)
                };
                assert!(painted(ours) && painted(theirs), "{palette:?}: on the ground");
            });
        }
    }

    fn blank_fog(pw: f32, ph: f32, width: usize, height: usize) -> FogShroudState {
        let mut fog =
            FogShroudState::blank(pw, ph, width, height, Handle::default(), Handle::default());
        fog.territory_dirty = false;
        fog
    }

    #[test]
    fn doctrine_recon_opens_sight_for_its_team_only() {
        let reveal = |team, secs| poz2_sim::ReconReveal {
            team,
            x: 40.0,
            z: -30.0,
            radius: 25.0,
            remaining_secs: secs,
        };
        let cell = |fog: &FogShroudState| {
            world_to_cell(
                40.0,
                -30.0,
                fog.playable_width,
                fog.playable_height,
                fog.width,
                fog.height,
            )
            .unwrap()
        };
        let mut own = blank_fog(160.0, 160.0, 64, 64);
        stamp_recon_reveals(&mut own, &[reveal(0, 10.0)], 0);
        assert_eq!(own.target_alpha[cell(&own)], 0.0);
        let mut enemy = blank_fog(160.0, 160.0, 64, 64);
        stamp_recon_reveals(&mut enemy, &[reveal(1, 10.0), reveal(0, 0.0)], 0);
        assert_eq!(enemy.target_alpha[cell(&enemy)], FOG_ALPHA);
    }

    pub(crate) fn smoke_plane(team: u8, x: f32, z: f32, yaw: f32) -> poz2_sim::ActiveAircraft {
        poz2_sim::ActiveAircraft {
            id: 7,
            owner: team,
            team,
            mission: poz2_sim::AircraftMission::SmokeRun,
            start_x: x,
            start_z: z,
            end_x: x + yaw.sin() * 20.0,
            end_z: z + yaw.cos() * 20.0,
            x,
            z,
            yaw,
            flown_m: 0.0,
            speed_mps: poz2_sim::SMOKE_PLANE_SPEED_MPS,
            sight_radius_m: poz2_sim::SMOKE_PLANE_SIGHT_M,
            drops_done: 0,
            drops_total: poz2_sim::SMOKE_RUN_DROPS,
            name: "Stuka Smoke Run".into(),
        }
    }

    /// A smoke-run plane lifts the fog in its forward sight circle for its own team only,
    /// and the circle moves with the plane.
    #[test]
    fn a_friendly_smoke_plane_sees_ahead_as_it_flies() {
        let (pw, ph, n) = (400.0, 400.0, 128);
        let cell = |fog: &FogShroudState, x: f32, z: f32| {
            world_to_cell(
                x,
                z,
                fog.playable_width,
                fog.playable_height,
                fog.width,
                fog.height,
            )
            .unwrap()
        };
        // Heading +X (yaw = pi/2): the sight circle sits 58.6 m ahead along +X.
        let yaw = std::f32::consts::FRAC_PI_2;
        let plane = smoke_plane(0, -100.0, 0.0, yaw);
        let (cx, cz, r) = aircraft_sight_circle(&plane);
        assert!((cx - (-100.0 + poz2_sim::SMOKE_PLANE_SIGHT_AHEAD_M)).abs() < 1e-3);
        assert!(cz.abs() < 1e-3 && (r - poz2_sim::SMOKE_PLANE_SIGHT_M).abs() < 1e-3);

        let mut own = blank_fog(pw, ph, n, n);
        stamp_active_aircraft(&mut own, std::slice::from_ref(&plane), 0);
        assert_eq!(own.target_alpha[cell(&own, cx, cz)], 0.0, "ahead is seen");
        assert_eq!(
            own.target_alpha[cell(&own, -180.0, 0.0)],
            FOG_ALPHA,
            "behind is not"
        );

        let mut enemy = blank_fog(pw, ph, n, n);
        stamp_active_aircraft(&mut enemy, std::slice::from_ref(&plane), 1);
        assert_eq!(enemy.target_alpha[cell(&enemy, cx, cz)], FOG_ALPHA);

        // Fifty metres on, the sight has moved with it.
        let later = smoke_plane(0, -50.0, 0.0, yaw);
        let mut moved = blank_fog(pw, ph, n, n);
        stamp_active_aircraft(&mut moved, std::slice::from_ref(&later), 0);
        let (lx, lz, _) = aircraft_sight_circle(&later);
        assert_eq!(moved.target_alpha[cell(&moved, lx + 20.0, lz)], 0.0);
        assert_eq!(
            moved.target_alpha[cell(&moved, -100.0 + 15.0, 0.0)],
            FOG_ALPHA
        );
    }

    /// A tripped tripwire flare lights the ground around it for the planter's team only
    /// while it burns; a set wire gives no sight.
    #[test]
    fn tripped_tripwire_flare_lights_the_fog_for_its_team_only() {
        let flare = |team, burning_secs| poz2_sim::TripwireFlare {
            id: 1,
            owner: 0,
            team,
            x: 40.0,
            z: -30.0,
            burning_secs,
        };
        let edge = poz2_sim::TRIPWIRE_FLARE_REVEAL_RADIUS_M - 3.0;
        let at = |fog: &FogShroudState, dx: f32| {
            world_to_cell(
                40.0 + dx,
                -30.0,
                fog.playable_width,
                fog.playable_height,
                fog.width,
                fog.height,
            )
            .unwrap()
        };
        let mut own = blank_fog(160.0, 160.0, 64, 64);
        stamp_tripwire_flares(&mut own, &[flare(0, Some(5.0))], 0);
        assert_eq!(own.target_alpha[at(&own, 0.0)], 0.0);
        assert!(own.target_alpha[at(&own, edge)] < FOG_ALPHA);
        let mut set = blank_fog(160.0, 160.0, 64, 64);
        stamp_tripwire_flares(&mut set, &[flare(0, None), flare(1, Some(5.0))], 0);
        assert_eq!(set.target_alpha[at(&set, 0.0)], FOG_ALPHA);
    }

    #[test]
    fn sim_fow_lingers_clear_the_sheet_for_their_team_only() {
        let linger = |team, secs| poz2_sim::FowLinger {
            team,
            x: -20.0,
            z: 35.0,
            radius: 12.0,
            remaining_secs: secs,
        };
        let cell = |fog: &FogShroudState, x: f32, z: f32| {
            world_to_cell(
                x,
                z,
                fog.playable_width,
                fog.playable_height,
                fog.width,
                fog.height,
            )
            .unwrap()
        };
        let mut own = blank_fog(160.0, 160.0, 64, 64);
        stamp_fow_lingers(&mut own, &[linger(0, 4.0)], 0);
        // 2.5 m texels: the 5-tap blur reaches 5 m, nearly the soft rim of a 12 m bubble.
        assert!(own.target_alpha[cell(&own, -20.0, 35.0)] < 0.01);
        assert!(own.actively_visible[cell(&own, -20.0, 35.0)]);
        // Outside the bubble the shroud stays.
        assert_eq!(own.target_alpha[cell(&own, 40.0, -40.0)], FOG_ALPHA);

        let mut enemy = blank_fog(160.0, 160.0, 64, 64);
        stamp_fow_lingers(&mut enemy, &[linger(1, 4.0), linger(0, 0.0)], 0);
        assert_eq!(enemy.target_alpha[cell(&enemy, -20.0, 35.0)], FOG_ALPHA);
    }

    #[test]
    fn a_built_radio_beacon_gives_its_team_sight_but_a_planting_one_does_not() {
        let beacon = |team, built| poz2_sim::RadioBeacon {
            id: 1,
            owner: team,
            team,
            x: 30.0,
            z: 30.0,
            yaw: 0.0,
            hp: 100.0,
            max_hp: 100.0,
            built_progress: built,
            revealed: false,
            planted_by: 7,
            planted_tick: 0,
        };
        let idx = |fog: &FogShroudState| {
            world_to_cell(
                30.0,
                30.0,
                fog.playable_width,
                fog.playable_height,
                fog.width,
                fog.height,
            )
            .unwrap()
        };
        let mut built = blank_fog(160.0, 160.0, 64, 64);
        stamp_radio_beacons(&mut built, &[beacon(0, 1.0)], 0);
        assert_eq!(built.target_alpha[idx(&built)], 0.0);
        let mut planting = blank_fog(160.0, 160.0, 64, 64);
        stamp_radio_beacons(&mut planting, &[beacon(0, 0.4), beacon(1, 1.0)], 0);
        assert_eq!(planting.target_alpha[idx(&planting)], FOG_ALPHA);
    }

    #[test]
    fn unseen_ground_settles_on_the_dark_shroud_and_seen_ground_clears() {
        assert!(
            (FOG_ALPHA - 0.88).abs() < 1.0e-6,
            "unseen shroud stays a deep 0.88, not a washed-out veil"
        );
        let [r, g, b] = SHROUD_RGB;
        assert!(r < g && g < b && b <= 32, "a dark slate, cool and not grey: {SHROUD_RGB:?}");
        assert!(
            (3.0..=4.0).contains(&FEATHER_M),
            "sight circles get a soft 3-4 m rim, not a hard step"
        );
        assert!(
            (0.42..=0.55).contains(&SHROUD_LIFT),
            "sheet clears road splines, lift={SHROUD_LIFT}"
        );
        assert!(
            SHROUD_DEPTH_BIAS > 2.0,
            "shroud depth bias must beat road ribbons"
        );

        let mut fog = blank_fog(160.0, 160.0, 64, 64);
        stamp(&mut fog, 0.0, 0.0, 36.0, None);

        let seen = world_to_cell(
            0.0,
            0.0,
            fog.playable_width,
            fog.playable_height,
            fog.width,
            fog.height,
        )
        .expect("origin is on the map");
        assert_eq!(
            fog.target_alpha[seen], 0.0,
            "ground inside the sight disc is fully clear"
        );

        let unseen = world_to_cell(
            70.0,
            70.0,
            fog.playable_width,
            fog.playable_height,
            fog.width,
            fog.height,
        )
        .expect("far cell is on the map");
        assert!(
            (fog.target_alpha[unseen] - FOG_ALPHA).abs() < 1.0e-5,
            "unseen cell stays at the dark shroud alpha"
        );

        fog.current_alpha.copy_from_slice(&fog.target_alpha);
        let bytes = paint_bytes(&fog.current_alpha, &fog.territory);
        let seen_px = seen * 4;
        assert_eq!(
            bytes[seen_px + 3],
            0,
            "a settled seen cell stays fully clear"
        );
        let unseen_px = unseen * 4;
        assert_eq!(&bytes[unseen_px..unseen_px + 3], &SHROUD_RGB);
        assert_eq!(bytes[unseen_px + 3], quantize(FOG_ALPHA));
        assert!(
            bytes[unseen_px + 3] >= 220,
            "uploaded unseen alpha is unmistakably dark"
        );
    }

    #[test]
    fn fog_composites_over_territory() {
        let territory = vec![[255, 0, 0, 255]; 2];
        let data = paint_bytes(&[0.0, FOG_ALPHA], &territory);
        assert_eq!(
            &data[0..4],
            &[255, 0, 0, 255],
            "clear fog shows the territory"
        );
        assert_eq!(data[7], 255, "fog over an opaque layer stays opaque");
        assert!(
            data[4] < 255 && data[4] > 20,
            "fog darkens the territory colour"
        );
    }

    pub(crate) fn flat_map() -> ScenarioMap {
        use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo};
        let start = |x: f32, owner_id| MapPoint {
            x,
            y: 0.0,
            owner_id,
            ebp_name: "starting_position".into(),
        };
        ScenarioMap {
            vfs_base: "test".into(),
            info: ScenarioInfo {
                scenario_name: "test".into(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: vec![start(-80.0, 0), start(80.0, 1)],
            },
            heightfield: Heightfield {
                width: 2,
                height: 2,
                cell_size: 256.0,
                heights: vec![0.0; 4],
                min_height: 0.0,
                max_height: 0.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 8,
                height: 8,
                cells: vec![0u8; 64],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    fn flat_sim(map: ScenarioMap, fog_pov: FogPov) -> SimResource {
        SimResource {
            world: SimWorld::from_map(map, 7),
            ais: Vec::new(),
            ai1_model_bridge: None,
            paused: true,
            speed_mult: 1.0,
            accumulator: 0.0,
            fog_pov,
            show_gizmos: false,
            use_splat_ground: false,
            active_net: crate::lobby::NetMode::Offline,
            local_player_id: 0,
            slot_controllers: Vec::new(),
            pending_net_cmds: Vec::new(),
        }
    }

    #[test]
    fn first_tick_in_team0_pov_shows_the_shroud_and_clears_the_hq() {
        use bevy::ecs::system::RunSystemOnce;
        use bevy::ecs::world::CommandQueue;

        let map = flat_map();
        let sim = flat_sim(map.clone(), FogPov::Team0Blue);
        let (hq_x, hq_z) = (sim.world.players[0].hq_x, sim.world.players[0].hq_z);

        // Bevy's own systems tell of changed materials, after every update.
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default())).init_asset::<StandardMaterial>();
        let mut world = std::mem::take(app.world_mut());
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut queue = CommandQueue::default();
        let state = {
            let mut commands = Commands::new(&mut queue, &world);
            spawn_fog_shroud_over_ice(
                &mut commands,
                &map,
                None,
                &mut meshes,
                &mut materials,
                &mut images,
            )
        };
        queue.apply(&mut world);
        let material = state.material_handle.clone();
        let image = state.image_handle.clone();
        assert_eq!(
            materials
                .get(&material)
                .and_then(|m| m.base_color_texture.clone()),
            Some(image.clone()),
            "the sheet samples the shroud image"
        );
        // Start hidden: the update must show the sheet itself.
        let sheet = world
            .query_filtered::<Entity, With<FogShroudMesh>>()
            .single(&world).unwrap();
        world.entity_mut(sheet).insert(Visibility::Hidden);

        world.insert_resource(sim);
        world.insert_resource(state);
        world.insert_resource(meshes);
        world.insert_resource(materials);
        world.insert_resource(images);
        world.insert_resource(Time::<()>::default());
        // Drop the creation events so only the update's events remain.
        world.run_schedule(PostUpdate);
        world
            .resource_mut::<Messages<AssetEvent<StandardMaterial>>>()
            .clear();

        world
            .run_system_once(update_fog_shroud)
            .expect("one fog update tick");

        assert_eq!(
            *world.get::<Visibility>(sheet).expect("sheet visibility"),
            Visibility::Visible
        );

        let fog = world.resource::<FogShroudState>();
        let alpha_at = |x: f32, z: f32| -> u8 {
            let cell = world_to_cell(
                x,
                z,
                fog.playable_width,
                fog.playable_height,
                fog.width,
                fog.height,
            )
            .expect("on the map");
            pixels(world.resource::<Assets<Image>>().get(&image).expect("shroud image"))[cell * 4 + 3]
        };
        assert_eq!(alpha_at(hq_x, hq_z), 0, "the player's HQ is in clear sight");
        for (x, z) in [(100.0, 100.0), (100.0, -100.0), (0.0, 110.0), (60.0, 0.0)] {
            let a = alpha_at(x, z);
            assert!(
                (215..=230).contains(&a),
                "unseen ground at ({x}, {z}) is shrouded, alpha {a}"
            );
        }

        // The upload must also mark the material modified, or Bevy keeps drawing the
        // first texture and the sheet never shows sight holes.
        world.run_schedule(PostUpdate);
        let events = world.resource::<Messages<AssetEvent<StandardMaterial>>>();
        let mut reader = events.get_cursor();
        assert!(
            reader
                .read(events)
                .any(|e| *e == AssetEvent::Modified { id: material.id() }),
            "uploading the mask marks the sheet material modified"
        );
    }

    #[test]
    fn unveiled_ground_stays_lit_then_fades_after_the_spotter_leaves() {
        // Gameplay memory: live sight holds it at LINGER_SECS, then it counts down.
        let mut fog = blank_fog(160.0, 160.0, 64, 64);
        stamp(&mut fog, 0.0, 0.0, 28.0, None);
        let cell = world_to_cell(
            0.0,
            0.0,
            fog.playable_width,
            fog.playable_height,
            fog.width,
            fog.height,
        )
        .unwrap();
        assert!(fog.actively_visible[cell]);
        tick_linger(&mut fog, 0.016);
        assert!((fog.linger_secs[cell] - LINGER_SECS).abs() < 1.0e-4);
        // Still inside the circle: memory does not tick down.
        tick_linger(&mut fog, 1.5);
        assert!((fog.linger_secs[cell] - LINGER_SECS).abs() < 1.0e-4);
        fog.actively_visible.fill(false);
        tick_linger(&mut fog, 0.6);
        assert!(
            fog.reveals(0.0, 0.0),
            "0.6 s on the ground is still remembered"
        );
        tick_linger(&mut fog, 0.3);
        assert!(!fog.reveals(0.0, 0.0), "after 0.8 s it is not");

        // Display memory: live sight clears the cell and seeds the memory.
        let (mut vis, mut age) = (0.0f32, LINGER_SECS);
        assert_eq!(display_target(0.0, &mut vis, &mut age, 0.05, true), 0.0);
        assert_eq!((vis, age), (1.0, 0.0));
        // The spotter leaves: the ground fades on a smooth curve, sampled at the 30 Hz
        // ease cadence.
        let mut t = 0.0;
        let mut prev = 0.0f32;
        let mut max_rise = 0.0f32;
        let mut at = |secs: f32, t: &mut f32, prev: &mut f32| -> f32 {
            let mut shown = *prev;
            while *t < secs - 1.0e-4 {
                shown = display_target(FOG_ALPHA, &mut vis, &mut age, EASE_INTERVAL, true);
                max_rise = max_rise.max(shown - *prev);
                *prev = shown;
                *t += EASE_INTERVAL;
            }
            shown
        };
        let lit = at(0.1, &mut t, &mut prev);
        assert!(lit < 0.1, "the fade starts gently, alpha {lit}");
        let mid = at(0.4, &mut t, &mut prev);
        assert!(
            (0.25..=0.65).contains(&mid),
            "halfway through the fade at 0.4 s, alpha {mid}"
        );
        let late = at(0.6, &mut t, &mut prev);
        assert!(
            late > mid + 0.1 && late < FOG_ALPHA,
            "still fading, alpha {late}"
        );
        let dark = at(0.9, &mut t, &mut prev);
        assert!(
            (dark - FOG_ALPHA).abs() < 1.0e-4,
            "dark after 0.8 s, alpha {dark}"
        );
        assert!(
            max_rise < 0.06,
            "no 30 Hz step jumps more than 6 % opacity: {max_rise}"
        );

        // A soft rim cell remembers only how clear it was.
        let (mut vis, mut age) = (0.0f32, LINGER_SECS);
        let rim = FOG_ALPHA * 0.5;
        assert!((display_target(rim, &mut vis, &mut age, 0.05, true) - rim).abs() < 1.0e-5);
        let held = display_target(FOG_ALPHA, &mut vis, &mut age, 0.05, true);
        assert!(
            (held - rim).abs() < 0.01,
            "the rim fades from half-lit, {held}"
        );

        // Observer mode shows live sight and does not refresh the memory.
        let (mut vis, mut age) = (0.0f32, LINGER_SECS);
        assert_eq!(display_target(0.0, &mut vis, &mut age, 0.05, false), 0.0);
        assert_eq!(vis, 0.0);
        assert_eq!(linger_fade(0.0), 1.0);
        assert_eq!(linger_fade(LINGER_SECS), 0.0);

        // A blast unveils ground the way a squad does, then the same memory holds it.
        fog.actively_visible.fill(false);
        stamp_explosions(
            &mut fog,
            &[poz2_sim::ExplosionEvent {
                x: 40.0,
                z: -20.0,
                radius: 18.0,
                remaining_secs: 0.4,
            }],
        );
        let boom = world_to_cell(
            40.0,
            -20.0,
            fog.playable_width,
            fog.playable_height,
            fog.width,
            fog.height,
        )
        .unwrap();
        assert!(fog.actively_visible[boom]);
        tick_linger(&mut fog, 0.05);
        assert!((fog.linger_secs[boom] - LINGER_SECS).abs() < 1.0e-4);
    }

    /// Vision rebuilds at 12-15 Hz, the eased mask uploads at 30 Hz, ground fades within a
    /// second (M87: the 3.8 s linger is the sim's alone), and the sheet samples bilinearly.
    #[test]
    fn fog_updates_often_and_samples_bilinear() {
        assert!(
            (1.0 / 15.0..=1.0 / 12.0).contains(&VISION_INTERVAL),
            "vision rebuild every {VISION_INTERVAL} s"
        );
        assert!((EASE_INTERVAL - 1.0 / 30.0).abs() < 1.0e-6);
        const { assert!(LINGER_SECS >= 0.5 && LINGER_SECS <= 1.0) };
        assert!(TEX_WIDTH >= 384 && TEX_HEIGHT >= 384);
        let ImageSampler::Descriptor(d) = shroud_sampler() else {
            panic!("explicit sampler");
        };
        assert!(matches!(d.mag_filter, ImageFilterMode::Linear));
        assert!(matches!(d.min_filter, ImageFilterMode::Linear));
        assert!(matches!(d.address_mode_u, ImageAddressMode::ClampToEdge));
    }

    /// A sight circle has a soft, round rim after the blur: opacity climbs smoothly
    /// over metres, with no texel-sized jump, and the half-fog contour is a circle.
    #[test]
    fn sight_circles_have_soft_round_rims_without_pixel_steps() {
        let (pw, n) = (128.0f32, 256usize);
        let texel_m = pw / n as f32;
        let mut fog = blank_fog(pw, pw, n, n);
        let (cx, cz, r) = (0.3f32, -0.7f32, 20.0f32);
        stamp(&mut fog, cx, cz, r, None);
        let at = |x: f32, z: f32| {
            fog.target_alpha[world_to_cell(x, z, pw, pw, n, n).expect("on the sheet")]
        };
        assert!(at(cx, cz) < 1.0e-6, "the centre is clear");
        assert!((at(cx + r + 4.0, cz) - FOG_ALPHA).abs() < 1.0e-5);
        // Along a ray: monotonic, and the rim spans several texels.
        let samples: Vec<f32> = (0..120).map(|k| at(cx + k as f32 * 0.25, cz)).collect();
        let max_step = samples
            .windows(2)
            .map(|p| p[1] - p[0])
            .fold(0.0f32, f32::max);
        assert!(
            samples.windows(2).all(|p| p[1] >= p[0] - 1.0e-5),
            "monotonic rim"
        );
        assert!(max_step < 0.2, "largest texel step {max_step}");
        let ramp = samples
            .iter()
            .filter(|&&a| a > 0.02 && a < FOG_ALPHA - 0.02)
            .count() as f32
            * 0.25;
        assert!(ramp >= 2.5, "soft rim {ramp} m wide");
        // The half-fog radius is the same all round: a circle, not a staircase.
        let half: Vec<f32> = (0..36)
            .map(|k| {
                let a = k as f32 / 36.0 * TAU;
                let (s, c) = a.sin_cos();
                let mut lo = r - FEATHER_M - 2.0;
                let mut hi = r + 2.0;
                for _ in 0..20 {
                    let mid = (lo + hi) * 0.5;
                    if at(cx + c * mid, cz + s * mid) < FOG_ALPHA * 0.5 {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                lo
            })
            .collect();
        let (min, max) = half
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(
            max - min < texel_m * 1.5,
            "half-fog radius varies {min}..{max} m"
        );
    }

    /// The blur also softens a building's sight shadow, while the gameplay shadow flag
    /// behind the house stays exact.
    #[test]
    fn sight_shadow_edges_are_blurred_but_stay_exact_for_gameplay() {
        let (pw, n) = (128.0f32, 256usize);
        let mut fog = blank_fog(pw, pw, n, n);
        let house = Disc {
            x: 12.0,
            z: 0.0,
            r: 3.0,
        };
        let rays = cast_sight_rays(0.0, 0.0, 30.0, &[house], &[], &[], &flat);
        stamp(&mut fog, 0.0, 0.0, 30.0, Some(&rays));
        assert!(fog.in_sight_shadow(22.0, 0.0), "behind the house");
        assert!(!fog.in_sight_shadow(22.0, 9.0), "beside it");
        // Across the shadow's side edge at x = 22: fog rises through in-between values.
        let column: Vec<f32> = (0..40)
            .map(|k| {
                let z = k as f32 * 0.25;
                fog.target_alpha[world_to_cell(22.0, z, pw, pw, n, n).unwrap()]
            })
            .collect();
        let soft = column
            .iter()
            .filter(|&&a| a > 0.1 && a < FOG_ALPHA - 0.1)
            .count();
        assert!(soft >= 3, "soft shadow edge: {column:?}");
    }

    /// A squad that has not moved reuses its cached sight; moving or dying drops it,
    /// and the cached mask equals a fresh one.
    #[test]
    fn an_idle_squad_reuses_its_cached_sight() {
        let mut world = SimWorld::from_map(flat_map(), 7);
        let id = world
            .spawn_squad(0, poz2_sim::SquadRole::LineInfantry)
            .expect("squad");
        {
            let sq = world.squads.get_mut(&id).unwrap();
            sq.x = 10.0;
            sq.z = 20.0;
        }
        let mut fog = blank_fog(256.0, 256.0, 128, 128);
        rebuild_targets(&mut fog, &world, 0);
        let first = fog.target_alpha.clone();
        let key = fog.sight_cache.get(&id).expect("cached").key;
        rebuild_targets(&mut fog, &world, 0);
        assert_eq!(fog.target_alpha, first, "cached sight paints the same mask");
        assert_eq!(fog.sight_cache[&id].key, key);

        world.squads.get_mut(&id).unwrap().x = 14.0;
        rebuild_targets(&mut fog, &world, 0);
        assert_ne!(fog.sight_cache[&id].key, key, "moving recasts the rays");

        world.squads.get_mut(&id).unwrap().models = 0;
        rebuild_targets(&mut fog, &world, 0);
        assert!(
            !fog.sight_cache.contains_key(&id),
            "a dead squad leaves the cache"
        );
    }

    #[test]
    fn fast_atan2_matches_libm() {
        for k in 0..2000 {
            let a = k as f32 / 2000.0 * TAU - PI;
            for len in [0.01f32, 1.0, 300.0] {
                let (y, x) = (a.sin() * len, a.cos() * len);
                let err = (fast_atan2(y, x) - y.atan2(x)).abs();
                let err = err.min((err - TAU).abs());
                assert!(err < 2.0e-5, "angle {a} len {len} err {err}");
            }
        }
        assert_eq!(fast_atan2(0.0, 0.0), 0.0);
    }

    /// The contour distance inverts the smoothing kernel's cumulative weight.
    #[test]
    fn contour_distance_inverts_the_smoothing_kernel() {
        // Numerical CDF of the quadratic B-spline, then invert it.
        let cdf = |u: f32| {
            let steps = 4000;
            let (a, b) = (-1.5f32, u);
            let h = (b - a) / steps as f32;
            (0..steps)
                .map(|k| bspline2(a + (k as f32 + 0.5) * h) * h)
                .sum::<f32>()
        };
        assert!((cdf(1.5) - 1.0).abs() < 1.0e-3, "unit weight");
        for k in 0..=28 {
            let u = k as f32 * 0.05;
            let back = bspline2_inverse_cdf(cdf(u));
            assert!((back - u).abs() < 2.0e-3, "u {u} -> {back}");
        }
        assert_eq!(bspline2_inverse_cdf(0.5), 0.0);
        assert_eq!(bspline2_inverse_cdf(1.0), 1.5);
    }

    /// Rough CPU budget of one vision rebuild and one eased upload on a busy 512² sheet.
    /// Run with `cargo test --release -p poz2-render fog_cpu_budget -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing; run in release"]
    fn fog_cpu_budget() {
        use std::time::Instant;
        let mut world = SimWorld::from_map(flat_map(), 7);
        for k in 0..60 {
            world.world_buildings.push(poz2_sim::WorldBuilding {
                id: 100 + k,
                entity_id: 1000 + k,
                x: -110.0 + (k % 10) as f32 * 24.0,
                z: -100.0 + (k / 10) as f32 * 36.0,
                radius: 5.0,
                hp: 800.0,
                max_hp: 800.0,
                occupants: Vec::new(),
                destroyed: false,
                num_slots: 6,
                num_squad_slots: 1,
                percent_unload_on_death: 0.0,
                ..Default::default()
            });
        }
        // Thirty squads: one real spawn, cloned past the population cap.
        let first = world
            .spawn_squad(0, poz2_sim::SquadRole::LineInfantry)
            .expect("squad");
        let proto = world.squads[&first].clone();
        let mut ids = Vec::new();
        for k in 0..30u32 {
            let mut sq = proto.clone();
            sq.id = first + 1000 + k;
            sq.x = -100.0 + (k % 6) as f32 * 40.0;
            sq.z = -90.0 + (k / 6) as f32 * 40.0;
            ids.push(sq.id);
            world.squads.insert(sq.id, sq);
        }
        world.squads.remove(&first);
        let mut fog = blank_fog(256.0, 256.0, TEX_WIDTH, TEX_HEIGHT);
        let t = Instant::now();
        rebuild_targets(&mut fog, &world, 0);
        let cold = t.elapsed();
        // Median of 25 runs of `f`.
        let median = |f: &mut dyn FnMut()| {
            let mut runs: Vec<std::time::Duration> = (0..25)
                .map(|_| {
                    let t = Instant::now();
                    f();
                    t.elapsed()
                })
                .collect();
            runs.sort();
            runs[runs.len() / 2]
        };
        let warm = median(&mut || {
            // A third of the squads moved since the last rebuild.
            for id in ids.iter().step_by(3) {
                world.squads.get_mut(id).unwrap().x += 0.4;
            }
            rebuild_targets(&mut fog, &world, 0);
        });
        let one = median(&mut || {
            world.squads.get_mut(&ids[4]).unwrap().z += 0.4;
            rebuild_targets(&mut fog, &world, 0);
        });
        let idle = median(&mut || rebuild_targets(&mut fog, &world, 0));
        fog.latch = ViewLatch::Active(0);
        let ease = median(&mut || {
            tick_linger(&mut fog, EASE_INTERVAL);
            ease_display(&mut fog, EASE_INTERVAL, true);
        });
        let mut bytes = vec![0u8; TEX_WIDTH * TEX_HEIGHT * 4];
        let paint = median(&mut || paint_into(&mut bytes, &fog.current_alpha, &fog.territory));
        println!(
            "fog budget: cold rebuild {cold:?}, 10 squads moving {warm:?}, one moving {one:?}, \
             idle {idle:?}, ease {ease:?}, paint {paint:?}"
        );
    }

    /// M86: a quiet scene stops easing, and what it shows and remembers is to the bit what a
    /// fog that never rests has: while a squad stands, walks off, dies and is forgotten, and
    /// while an observer looks on.
    #[test]
    fn m86_a_settled_fog_rests_and_shows_the_same_as_one_that_never_does() {
        use std::time::Duration;

        use bevy::ecs::system::RunSystemOnce;

        let scene = || {
            let map = flat_map();
            let mut sim = flat_sim(map.clone(), FogPov::Team0Blue);
            let id = sim.world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("squad");
            let sq = sim.world.squads.get_mut(&id).unwrap();
            (sq.x, sq.z, sq.vision_radius) = (0.0, 70.0, 24.0);
            let mut world = World::new();
            let mut queue = bevy::ecs::world::CommandQueue::default();
            let (mut meshes, mut materials, mut images) = (Assets::default(), Assets::default(), Assets::default());
            let mut commands = bevy::prelude::Commands::new(&mut queue, &world);
            let fog = spawn_fog_shroud_over_ice(&mut commands, &map, None, &mut meshes, &mut materials, &mut images);
            queue.apply(&mut world);
            world.insert_resource(sim);
            world.insert_resource(fog);
            world.insert_resource(meshes);
            world.insert_resource(materials);
            world.insert_resource(images);
            world.insert_resource(Time::<()>::default());
            (world, id)
        };
        let ((mut rests, id), (mut never, _)) = (scene(), scene());
        let mut resting = Vec::new();
        for frame in 0..900u32 {
            for (world, may_rest) in [(&mut rests, true), (&mut never, false)] {
                let mut sim = world.resource_mut::<SimResource>();
                match frame {
                    250 => sim.world.squads.get_mut(&id).unwrap().z = 40.0,
                    450 => sim.world.squads.get_mut(&id).unwrap().models = 0,
                    650 => sim.fog_pov = FogPov::ObserverAll,
                    800 => sim.fog_pov = FogPov::Team0Blue,
                    _ => {}
                }
                if !may_rest {
                    world.resource_mut::<FogShroudState>().settled = false;
                }
                world.resource_mut::<Time>().advance_by(Duration::from_millis(40));
                world.run_system_once(update_fog_shroud).expect("fog step");
            }
            let (a, b) = (rests.resource::<FogShroudState>(), never.resource::<FogShroudState>());
            assert!(a.current_alpha == b.current_alpha, "frame {frame}: another picture");
            assert!(a.linger_secs == b.linger_secs, "frame {frame}: another memory");
            assert!(a.offmap_alpha == b.offmap_alpha, "frame {frame}: another rim");
            if a.settled {
                resting.push(frame);
            }
        }
        let rested = |from: u32, to: u32| resting.iter().filter(|f| (from..to).contains(*f)).count();
        // Every quiet stretch (8 s) comes to rest once its fades are over, and no change is slept through.
        for (from, to) in [(0, 250), (250, 450), (450, 650), (650, 800)] {
            assert!(rested(from, to) > 20, "frames {from}..{to}: {} at rest", rested(from, to));
            assert!(from == 0 || rested(from + 1, from + 4) == 0, "frame {from}: it wakes up");
        }
    }

    #[test]
    fn a_spotter_that_dies_leaves_the_cell_lit_then_fades_smoothly() {
        use std::time::Duration;

        use bevy::ecs::system::RunSystemOnce;

        let map = flat_map();
        let mut sim = flat_sim(map.clone(), FogPov::Team0Blue);
        let id = sim
            .world
            .spawn_squad(0, poz2_sim::SquadRole::LineInfantry)
            .expect("squad");
        {
            let sq = sim.world.squads.get_mut(&id).unwrap();
            sq.x = 0.0;
            sq.z = 70.0;
            sq.vision_radius = 24.0;
        }
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);

        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let state = {
            let mut commands = bevy::prelude::Commands::new(&mut queue, &world);
            spawn_fog_shroud_over_ice(
                &mut commands,
                &map,
                None,
                &mut meshes,
                &mut materials,
                &mut images,
            )
        };
        queue.apply(&mut world);
        world.insert_resource(sim);
        world.insert_resource(state);
        world.insert_resource(meshes);
        world.insert_resource(materials);
        world.insert_resource(images);
        world.insert_resource(Time::<()>::default());

        let step = |world: &mut World| {
            world
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(50));
            world.run_system_once(update_fog_shroud).expect("fog step");
        };
        step(&mut world);

        let seen = {
            let fog = world.resource::<FogShroudState>();
            world_to_cell(0.0, 70.0, pw, ph, fog.width, fog.height).unwrap()
        };
        let dark = {
            let fog = world.resource::<FogShroudState>();
            world_to_cell(-70.0, -70.0, pw, ph, fog.width, fog.height).unwrap()
        };
        {
            let fog = world.resource::<FogShroudState>();
            assert!(
                (fog.linger_secs[seen] - LINGER_SECS).abs() < 1.0e-3,
                "live sight refreshes memory"
            );
            assert!(
                fog.current_alpha[seen] < 0.05,
                "the spotter unveils the cell"
            );
            assert_eq!(fog.linger_secs[dark], 0.0);
            assert!((fog.current_alpha[dark] - FOG_ALPHA).abs() < 1.0e-3);
        }

        world
            .resource_mut::<SimResource>()
            .world
            .squads
            .get_mut(&id)
            .unwrap()
            .models = 0;

        // The ground starts to darken at once, gently.
        let read = |world: &World| {
            let fog = world.resource::<FogShroudState>();
            (fog.linger_secs[seen], fog.current_alpha[seen], fog.lit(0.0, 70.0))
        };
        let mut trace = Vec::new();
        for _ in 0..2 {
            step(&mut world);
            trace.push(read(&world).1);
        }
        let (linger, alpha, lit) = read(&world);
        assert!(linger > 0.5, "memory remains, linger {linger}");
        assert!(lit && alpha < 0.1, "the cell is still lit, alpha {alpha}");

        // Mid-fade at 0.45 s: neither clear nor dark.
        for _ in 0..7 {
            step(&mut world);
            trace.push(read(&world).1);
        }
        let (linger, alpha, _) = read(&world);
        assert!(linger > 0.1, "gameplay memory remains, linger {linger}");
        assert!(
            (0.15..=0.75).contains(&alpha),
            "the shroud is creeping back, alpha {alpha}"
        );

        for _ in 0..16 {
            step(&mut world);
            trace.push(read(&world).1);
        }
        let (linger, alpha, lit) = read(&world);
        assert_eq!(linger, 0.0, "the memory expires");
        assert!(!lit && alpha > 0.8, "the shroud has faded back, alpha {alpha}");
        // The whole fade is monotonic and gentle: no 50 ms frame jumps more than 10 %.
        let max_rise = trace.windows(2).map(|p| p[1] - p[0]).fold(0.0f32, f32::max);
        assert!(trace.windows(2).all(|p| p[1] >= p[0] - 1.0e-6), "{trace:?}");
        assert!(max_rise < 0.1, "smooth fade, largest step {max_rise}");
    }

    /// The capture circle always gets a dark band under it, even inside a cut-off
    /// sector, whose ground carries no tint since M31; its rims are anti-aliased.
    #[test]
    fn capture_halo_backs_the_ring_inside_a_cut_off_sector() {
        let (w, h) = (64usize, 64usize);
        let grid = TerritoryGrid {
            width: 1,
            height: 1,
            sectors: vec![1],
        };
        let sectors = sheet_sectors(&grid, 64.0, 64.0, w, h);
        let mut looks = [SectorLook::default(); 256];
        looks[1] = SectorLook {
            owner: Some(0),
            cut_off: true,
        };
        let mut layer = paint_territory_layer(&sectors, &looks, 1.0);
        let before = layer.clone();
        assert!(
            before.iter().all(|t| *t == [0; 4]),
            "no border and no fill inside one sector"
        );
        // 64 m playable on 64 texels: one texel per metre, point at the centre.
        paint_capture_halos(&mut layer, &[(0.0, 0.0)], 64.0, 64.0, w, h);
        let texel = |x: f32, z: f32| world_to_cell(x, z, 64.0, 64.0, w, h).unwrap();
        let halo = rgba(CAPTURE_HALO_RGB, CAPTURE_HALO_ALPHA);
        for a in [0.0f32, 0.8, 1.6, 2.4, 3.3, 4.1, 5.0, 5.8] {
            let t = layer[texel(a.cos() * CAPTURE_RADIUS_M, a.sin() * CAPTURE_RADIUS_M)];
            // A dark, clearly visible band.
            assert!(t[3] > 60 && t[3] <= halo[3], "angle {a}: {t:?}");
            assert!(
                t[0] as u32 + t[1] as u32 + t[2] as u32 <= 3 * 12,
                "angle {a}: {t:?}"
            );
        }
        // Inside and outside the band the ground stays clear.
        for (x, z) in [(0.0, 0.0), (4.0, 0.0), (0.0, 14.0), (-15.0, 3.0)] {
            assert_eq!(layer[texel(x, z)], [0; 4], "({x}, {z})");
        }
        // Anti-aliased rims: along a ray some texels sit between clear and the halo.
        let partial = (0..40)
            .map(|k| layer[texel(6.0 + k as f32 * 0.2, 0.3)])
            .filter(|t| t[3] > 5 && t[3] < halo[3] - 5)
            .count();
        assert!(partial >= 1, "soft halo rims");
    }

    /// A garrisoned squad sees from the centre of its building with 12 m more sight,
    /// and the building it sits in does not block its own rays.
    #[test]
    fn garrisoned_squad_sees_twelve_metres_further_from_its_building() {
        let mut world = SimWorld::from_map(flat_map(), 7);
        world.world_buildings.push(poz2_sim::WorldBuilding {
            id: 9,
            entity_id: 90,
            x: 20.0,
            z: 10.0,
            radius: 6.0,
            hp: 800.0,
            max_hp: 800.0,
            occupants: Vec::new(),
            destroyed: false,
            num_slots: 6,
            num_squad_slots: 1,
            percent_unload_on_death: 0.0,
            ..Default::default()
        });
        let id = world
            .spawn_squad(0, poz2_sim::SquadRole::LineInfantry)
            .expect("squad");
        let open_sight = {
            let sq = world.squads.get_mut(&id).unwrap();
            sq.x = 18.0;
            sq.z = 9.0;
            sq.vision_radius
        };
        assert!(open_sight > 0.0);
        let sq = world.squads[&id].clone();
        assert_eq!(squad_sight_origin(&world, &sq), (18.0, 9.0, open_sight));
        // Six metres past the open-ground radius, on the far side from the house.
        let (fx, fz) = (18.0 + open_sight + 6.0, 9.0);
        let mut fog = blank_fog(256.0, 256.0, 256, 256);
        rebuild_targets(&mut fog, &world, 0);
        let far = world_to_cell(fx, fz, 256.0, 256.0, 256, 256).unwrap();
        assert!(
            fog.target_alpha[far] >= FOG_ALPHA * 0.99,
            "out of open-ground sight before garrisoning"
        );
        assert!(!world.is_point_revealed_to_team(0, fx, fz));

        world.squads.get_mut(&id).unwrap().garrisoned_in = Some(9);
        let sq = world.squads[&id].clone();
        let (ex, ez, r) = squad_sight_origin(&world, &sq);
        // BUG-100: the eye is the sim's own sight circle, at the squad.
        assert_eq!((ex, ez), (18.0, 9.0), "eye where the sim sees from");
        assert!(world
            .team_sight_circles(0)
            .iter()
            .any(|c| c.source == SightSource::Squad && (c.x, c.z) == (ex, ez) && (c.radius - r).abs() < 1e-4));
        // The sim's own radius, added once: never sim bonus + a render bonus on top.
        assert!((r - world.effective_sight_radius(&sq)).abs() < 1e-4);
        assert!((r - (open_sight + poz2_sim::GARRISON_SIGHT_BONUS_M)).abs() < 1e-4);
        assert_eq!(poz2_sim::GARRISON_SIGHT_BONUS_M, 12.0);

        rebuild_targets(&mut fog, &world, 0);
        assert!(
            fog.target_alpha[far] < FOG_ALPHA * 0.5,
            "garrison sight reaches past the open-ground radius: {}",
            fog.target_alpha[far]
        );
        assert!(fog.actively_visible[far] && fog.reveals(fx, fz));
        assert!(world.is_point_revealed_to_team(0, fx, fz), "the sim agrees");
        // The building the squad sits in does not shadow its own view out the far side.
        let behind = world_to_cell(20.0 - open_sight, 10.0, 256.0, 256.0, 256, 256).unwrap();
        assert!(fog.target_alpha[behind] < FOG_ALPHA * 0.5);
    }

    /// One heavy hedgerow (bocage) segment along the z axis at `x`, centred on `z`.
    fn heavy_hedge(entity_id: u32, x: f32, z: f32, half_len: f32) -> poz2_map::CoverObject {
        poz2_map::CoverObject {
            entity_id,
            destructible: true,
            x,
            z,
            tangent_x: 0.0,
            tangent_z: 1.0,
            normal_x: 1.0,
            normal_z: 0.0,
            half_len,
            half_depth: 0.75,
            level: 2,
            crush_tier: poz2_map::CrushTier::Heavy,
            hp: 400.0,
            max_hp: 400.0,
            blocks_infantry: true,
            ..Default::default()
        }
    }

    /// M35 (JD: "with fog of war revealed, I should be able to see any enemy unit there"):
    /// the shroud's static circles are the sim's own `poz2_sim::combat::team_weapon_crews` radii, and every
    /// point the shroud opens around a base building the sim sees too.
    #[test]
    fn m35_static_sight_uses_the_sims_radii_and_agrees_with_it() {
        let mut world = SimWorld::from_map(flat_map(), 7);
        world.squads.clear();
        let hq = world
            .buildings
            .iter()
            .find(|b| b.team == 0 && b.kind == poz2_sim::BuildingKind::Hq)
            .cloned()
            .expect("team 0 HQ");
        let sources = static_ground_sight_sources(&world, 0);
        assert!(sources.contains(&(hq.x, hq.z, poz2_sim::HQ_VISION_M)), "{sources:?}");
        assert_eq!(poz2_sim::visibility::static_vision::building_vision_m(poz2_sim::BuildingKind::Barracks), poz2_sim::BUILDING_VISION_M);
        // An owned point opens exactly the sim's 5 m.
        world.points.push(poz2_sim::CapturePoint {
            id: 900,
            kind: poz2_sim::PointKind::Fuel,
            x: 0.0,
            z: 60.0,
            sector_id: 0,
            owner_team: Some(0),
            capture_progress: 1.0,
            capturing_team: None,
            contested: false,
        });
        let sources = static_ground_sight_sources(&world, 0);
        assert!(sources.contains(&(0.0, 60.0, poz2_sim::POINT_VISION_M)));
        assert!(!static_ground_sight_sources(&world, 1).contains(&(0.0, 60.0, poz2_sim::POINT_VISION_M)));

        let (n, pw) = (256usize, 256.0f32);
        let mut fog = blank_fog(pw, pw, n, n);
        rebuild_targets(&mut fog, &world, 0);
        for (x, z) in [
            (hq.x + poz2_sim::HQ_VISION_M - 1.0, hq.z),
            (hq.x, hq.z + poz2_sim::HQ_VISION_M - 1.0),
            (0.0, 60.0 + poz2_sim::POINT_VISION_M - 1.0),
        ] {
            assert!(fog.reveals(x, z), "fog open at ({x}, {z})");
            assert!(!fog.in_sight_shadow(x, z));
            assert!(world.static_vision_reaches(0, x, z), "sim sees ({x}, {z}) too");
            assert!(world.is_point_visible_to_team(0, x, z));
        }
        assert!(!fog.reveals(0.0, 60.0 + poz2_sim::POINT_VISION_M + 2.0));
    }

    /// M35: a revealed cell never reads as a sight shadow. A house shadows a squad's
    /// sight, but an owned point's circle that reaches the same ground (even only its soft
    /// rim) sees it, so an enemy standing there is shown.
    #[test]
    fn m35_a_cell_another_source_sees_is_never_in_sight_shadow() {
        let (pw, n) = (128.0f32, 256usize);
        let house = Disc { x: 12.0, z: 0.0, r: 3.0 };
        let rays = cast_sight_rays(0.0, 0.0, 30.0, &[house], &[], &[], &flat);
        let mut fog = blank_fog(pw, pw, n, n);
        let squad = stamp_patch(fog.geom(), 0.0, 0.0, 30.0, Some(&rays)).unwrap();
        merge_patches(&mut fog, &[&squad]);
        assert!(fog.in_sight_shadow(22.0, 0.0), "behind the house, nobody else looking");
        // The point's 5 m circle reaches (22, 0) only in its soft rim.
        let mut fog = blank_fog(pw, pw, n, n);
        let point = stamp_patch(fog.geom(), 26.5, 0.0, poz2_sim::POINT_VISION_M, None).unwrap();
        merge_patches(&mut fog, &[&squad, &point]);
        assert!(fog.reveals(22.0, 0.0));
        assert!(!fog.in_sight_shadow(22.0, 0.0), "seen ground is never a shadow");
    }

    /// M35: a heavy hedgerow stops a base building's sight in the shroud exactly where the
    /// sim's `static_vision_reaches` stops it.
    #[test]
    fn m35_a_hedgerow_stops_static_sight_in_the_fog_as_in_the_sim() {
        let probe = SimWorld::from_map(flat_map(), 7);
        let hq = probe
            .buildings
            .iter()
            .find(|b| b.team == 0 && b.kind == poz2_sim::BuildingKind::Hq)
            .cloned()
            .expect("team 0 HQ");
        let mut map = flat_map();
        map.cover.objects.push(heavy_hedge(801, hq.x + 15.0, hq.z, 25.0));
        let mut world = SimWorld::from_map(map, 7);
        world.squads.clear();
        let (n, pw) = (256usize, 256.0f32);
        let mut fog = blank_fog(pw, pw, n, n);
        rebuild_targets(&mut fog, &world, 0);
        let near = (hq.x + 9.0, hq.z);
        let behind = (hq.x + 25.0, hq.z);
        assert!(world.static_vision_reaches(0, near.0, near.1));
        assert!(fog.reveals(near.0, near.1));
        assert!(!world.static_vision_reaches(0, behind.0, behind.1), "sim: hedge blocks");
        assert!(!fog.reveals(behind.0, behind.1), "fog: hedge blocks too");
        // Breach it: both open.
        world.destroyed_props.insert(801);
        rebuild_targets(&mut fog, &world, 0);
        assert!(world.static_vision_reaches(0, behind.0, behind.1));
        assert!(fog.reveals(behind.0, behind.1));
    }

    #[test]
    fn a_heavy_hedgerow_wall_shadows_the_far_side_but_not_the_near_side() {
        let hedge = Wall::from_object(&heavy_hedge(1, 15.0, 0.0, 12.0));
        let rays = cast_sight_rays(0.0, 0.0, 40.0, &[], &[], &[hedge], &flat);
        // Up to the hedge line is seen.
        assert!(rays.sees(8.0, 0.0, 8.0));
        assert!(rays.sees(14.0, 3.0, (14.0f32 * 14.0 + 9.0).sqrt()));
        // Straight and slantwise behind it is shadowed.
        assert!(!rays.sees(20.0, 0.0, 20.0));
        assert!(!rays.sees(32.0, 6.0, (32.0f32 * 32.0 + 36.0).sqrt()));
        // Past its end and on the open side, sight runs on.
        assert!(rays.sees(25.0, 25.0, (1250.0f32).sqrt()));
        assert!(rays.sees(-25.0, 0.0, 25.0));
        // A ray running along the hedge line is not stopped by it.
        assert!(hedge.ray_hit(15.0, -20.0, 0.0, 1.0).is_none());
        // A viewer standing inside the hedge body sees out of both sides.
        let inside = cast_sight_rays(15.0, 0.0, 30.0, &[], &[], &[hedge], &flat);
        assert!(inside.sees(-10.0, 0.0, 10.0) && inside.sees(10.0, 0.0, 10.0));
        // Without the hedge the far side is plain open ground.
        let open = cast_sight_rays(0.0, 0.0, 40.0, &[], &[], &[], &flat);
        assert!(open.sees(20.0, 0.0, 20.0) && open.sees(32.0, 6.0, (32.0f32 * 32.0 + 36.0).sqrt()));
    }

    #[test]
    fn hedgerow_buckets_rebuild_only_when_a_hedge_breaks() {
        let mut objects = vec![
            heavy_hedge(10, 20.0, -20.0, 10.0),
            heavy_hedge(11, 20.0, 0.0, 10.0),
            heavy_hedge(12, 20.0, 20.0, 10.0),
            // Far-off hedge, a light fence and a heavy wall that infantry may cross.
            heavy_hedge(13, 220.0, 0.0, 10.0),
            poz2_map::CoverObject {
                entity_id: 14,
                level: 1,
                ..Default::default()
            },
            poz2_map::CoverObject {
                entity_id: 15,
                crush_tier: poz2_map::CrushTier::Heavy,
                blocks_infantry: false,
                ..Default::default()
            },
        ];
        let none = std::collections::BTreeSet::new();
        let mut hedges = HedgeBlockers::default();
        let sig = hedges.refresh_from(&objects, &none);
        assert_ne!(sig, 0);
        assert_eq!(
            hedges.walls.len(),
            4,
            "only heavy hedgerows are sight walls"
        );
        let built = hedges.walls.as_ptr();
        // A quiet map and a hedge that is only chipped do not rebuild the buckets.
        objects[1].hp = 12.0;
        assert_eq!(hedges.refresh_from(&objects, &none), sig);
        assert_eq!(hedges.walls.as_ptr(), built, "buckets kept");
        // The grid hands a viewer only the hedges around it.
        let near = hedges.near(0.0, 0.0, 35.0);
        assert_eq!(near.len(), 3, "the far hedge is culled: {near:?}");
        assert!(hedges.near(400.0, 400.0, 35.0).is_empty());
        // Chained segments overlap at their seams, so no ray slips between them.
        let rays = cast_sight_rays(0.0, 0.0, 45.0, &[], &[], &near, &flat);
        for k in 0..=40 {
            let z = -24.0 + k as f32 * 1.2;
            let (x, d) = (34.0, (34.0f32 * 34.0 + z * z).sqrt());
            assert!(!rays.sees(x, z, d), "sight leaks through a seam at z {z}");
        }
        // Breaching the middle segment (the sim lists it in `destroyed_props`)...
        let breached: std::collections::BTreeSet<u32> = [11].into();
        let sig2 = hedges.refresh_from(&objects, &breached);
        assert_ne!(sig2, sig, "a breach changes the signature");
        assert_eq!(hedges.walls.len(), 3);
        // ...and so does a segment the cover grid removed outright.
        objects.remove(0);
        let sig3 = hedges.refresh_from(&objects, &breached);
        assert!(sig3 != sig2 && hedges.walls.len() == 2);
        // No hedge left: signature 0 and no walls.
        assert_eq!(hedges.refresh_from(&[], &none), 0);
        assert!(hedges.walls.is_empty() && hedges.near(0.0, 0.0, 50.0).is_empty());
    }

    /// End to end: a squad behind an intact bocage line sees up to it and not past it;
    /// the moment a tank, satchel or shell breaches a segment, the fog opens through
    /// the gap on the next vision rebuild while the intact segments keep their shadow.
    #[test]
    fn an_intact_heavy_hedgerow_blocks_fog_vision_until_it_is_breached() {
        let mut map = flat_map();
        // Bocage line at x = 20 from z = -30 to 30, in three chained segments.
        for (id, z) in [(501u32, -20.0f32), (502, 0.0), (503, 20.0)] {
            map.cover.objects.push(heavy_hedge(id, 20.0, z, 10.0));
        }
        let mut world = SimWorld::from_map(map, 7);
        let id = world
            .spawn_squad(0, poz2_sim::SquadRole::LineInfantry)
            .expect("squad");
        {
            let sq = world.squads.get_mut(&id).unwrap();
            sq.x = 0.0;
            sq.z = 0.0;
        }
        let (_, _, sight) = squad_sight_origin(&world, &world.squads[&id].clone());
        assert!(sight > 26.0, "sight {sight} m reaches past the hedge");
        let far = (20.0 + ((sight - 20.0) * 0.6).min(10.0)).max(23.0);
        let (n, pw) = (256usize, 256.0f32);
        let alpha = |fog: &FogShroudState, x: f32, z: f32| {
            fog.target_alpha[world_to_cell(x, z, pw, pw, n, n).unwrap()]
        };

        let mut fog = blank_fog(pw, pw, n, n);
        rebuild_targets(&mut fog, &world, 0);
        assert!(
            alpha(&fog, 12.0, 0.0) < FOG_ALPHA * 0.5,
            "near side is seen"
        );
        assert!(
            alpha(&fog, 0.0, 18.0) < FOG_ALPHA * 0.5,
            "open flank is seen"
        );
        assert!(
            alpha(&fog, far, 0.0) >= FOG_ALPHA * 0.95,
            "far side of the hedge stays shrouded"
        );
        assert!(fog.in_sight_shadow(far, 0.0), "an enemy there is hidden");
        assert!(fog.in_sight_shadow(far, 5.0));
        let key = fog.sight_cache[&id].key;

        // Same world, nothing moved: the cached sight is reused, hedges included.
        rebuild_targets(&mut fog, &world, 0);
        assert_eq!(fog.sight_cache[&id].key, key);

        // A Churchill crushes the middle segment.
        world.destroyed_props.insert(502);
        rebuild_targets(&mut fog, &world, 0);
        assert_ne!(fog.sight_cache[&id].key, key, "a breach recasts the rays");
        assert!(
            alpha(&fog, far, 0.0) < FOG_ALPHA * 0.5,
            "the breach opens sight at once"
        );
        assert!(!fog.in_sight_shadow(far, 0.0));
        // The ray to (far, 0.85 * far) crosses the hedge line past z = 10, on the
        // intact third segment, so that ground stays hidden.
        let zs = far * 0.85;
        assert!(20.0 * 0.85 > 10.0 + HEDGE_SEAM_M + 1.0);
        if far.hypot(zs) < sight - 1.0 {
            assert!(alpha(&fog, far, zs) >= FOG_ALPHA * 0.95);
            assert!(fog.in_sight_shadow(far, zs));
        }
    }

    // ----- Milestone 26 Pass 2A: off-map skirt and SU-85 Focused Sight -----

    /// The sheet runs on over the whole off-map skirt, its UVs leave `0..1` there, and
    /// the texture's outer ring (what clamp-to-edge stretches over the skirt) is always
    /// the unexplored shroud, even next to ground a squad can see.
    #[test]
    fn shroud_sheet_covers_the_off_map_skirt_with_unexplored_shroud() {
        use bevy::mesh::VertexAttributeValues;
        let mut map = flat_map();
        // A 400 m heightfield around the 256 m playable square.
        map.heightfield = poz2_map::Heightfield {
            width: 401,
            height: 401,
            cell_size: 1.0,
            heights: vec![1.0; 401 * 401],
            min_height: 1.0,
            max_height: 1.0,
        };
        let mesh = build_shroud_mesh(&map, None, 256.0, 256.0);
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
        else {
            panic!("uvs");
        };
        let max_x = pos.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
        let min_z = pos.iter().map(|p| p[2]).fold(f32::MAX, f32::min);
        assert!(
            (max_x - 200.0).abs() < 1e-3 && (min_z + 200.0).abs() < 1e-3,
            "edge of the heightfield"
        );
        assert!(uvs.iter().any(|uv| uv[0] > 1.2) && uvs.iter().any(|uv| uv[1] < -0.2));
        // UV 0 and 1 still land exactly on the playable edges.
        for (p, uv) in pos.iter().zip(uvs.iter()) {
            assert!((uv[0] - (p[0] + 128.0) / 256.0).abs() < 1e-4);
            assert!((uv[1] - (p[2] + 128.0) / 256.0).abs() < 1e-4);
        }
        // Off-map vertices ride higher than the playable sheet so skirt hills stay under.
        let inside = pos
            .iter()
            .find(|p| p[0].abs() < 50.0 && p[2].abs() < 50.0)
            .unwrap();
        let outside = pos.iter().find(|p| p[0] > 180.0).unwrap();
        assert!(outside[1] > inside[1] + 0.3);

        // A fully visible sheet still paints its outer ring as unexplored shroud.
        let (w, h) = (16usize, 16usize);
        let mut data = paint_bytes(&vec![0.0; w * h], &vec![[0, 200, 0, 255]; w * h]);
        paint_offmap_ring(&mut data, w, h, FOG_ALPHA);
        for i in [0, w - 1, (h - 1) * w, w * h - 1, 5 * w, 5 * w + w - 1] {
            assert_eq!(
                &data[i * 4..i * 4 + 3],
                &SHROUD_RGB,
                "ring texel {i} is shroud"
            );
            assert_eq!(data[i * 4 + 3], quantize(FOG_ALPHA));
        }
        let mid = 8 * w + 8;
        assert_eq!(data[mid * 4 + 3], 255, "the inside keeps its territory");
        assert_eq!(data[mid * 4 + 1], 200);

        // The observer's skirt eases clear with the rest of the fog; a team's stays dark.
        let mut fog = blank_fog(256.0, 256.0, 64, 64);
        fog.latch = ViewLatch::Active(0);
        assert!(!ease_offmap(&mut fog, 0.5));
        assert_eq!(fog.offmap_alpha, FOG_ALPHA);
        fog.latch = ViewLatch::Hidden(0);
        for _ in 0..30 {
            ease_offmap(&mut fog, 0.1);
        }
        assert_eq!(fog.offmap_alpha, 0.0);
    }

    /// SU-85 Focused Sight: a crisp narrow cone straight ahead along the hull out to its
    /// long range, a small all-round circle, fog to the sides and rear, and the cone
    /// still stops at line-of-sight blockers.
    #[test]
    fn su85_focused_sight_paints_a_narrow_forward_cone() {
        let mut world = SimWorld::from_map(flat_map(), 7);
        let id = world
            .spawn_squad(0, poz2_sim::SquadRole::TankDestroyer)
            .or_else(|| world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry))
            .expect("squad");
        {
            let sq = world.squads.get_mut(&id).unwrap();
            sq.x = 0.0;
            sq.z = 20.0;
            sq.facing_yaw = 0.0; // hull faces +z
            sq.vision_radius = 65.0;
        }
        world.m26.focused_sight.insert(id);
        let sq = world.squads[&id].clone();
        let cone = squad_sight_cone(&world, &sq, squad_sight_origin(&world, &sq).2).expect("cone");
        assert!((cone.half - poz2_sim::combat::aim_and_sight_buffs::FOCUSED_SIGHT_HALF_ANGLE_RAD).abs() < 1e-6);
        assert!((cone.inner - poz2_sim::combat::aim_and_sight_buffs::FOCUSED_SIGHT_INNER_RADIUS_M).abs() < 1e-6);

        let mut fog = blank_fog(256.0, 256.0, 256, 256);
        rebuild_targets(&mut fog, &world, 0);
        let alpha = |fog: &FogShroudState, x: f32, z: f32| {
            fog.target_alpha[world_to_cell(x, z, 256.0, 256.0, 256, 256).unwrap()]
        };
        assert!(
            alpha(&fog, 0.0, 70.0) < FOG_ALPHA * 0.3,
            "50 m straight ahead is seen"
        );
        assert!(
            alpha(&fog, 0.0, 22.0) < FOG_ALPHA * 0.3,
            "the inner circle is seen"
        );
        assert!(
            alpha(&fog, 25.0, 20.0) >= FOG_ALPHA * 0.95,
            "the side is fogged"
        );
        assert!(
            alpha(&fog, 0.0, -5.0) >= FOG_ALPHA * 0.95,
            "the rear is fogged"
        );
        assert!(
            alpha(&fog, 20.0, 70.0) >= FOG_ALPHA * 0.95,
            "outside the narrow cone"
        );
        // Out of the cone it is plain fog, not a line-of-sight shadow.
        assert!(!fog.in_sight_shadow(25.0, 20.0));

        // BUG-286: a standing house in the cone hides the ground behind it, as it does from
        // the sim's squads; once it has collapsed only a smoke screen does (BUG-100).
        world.world_buildings.push(poz2_sim::WorldBuilding {
            id: 5,
            entity_id: 50,
            x: 0.0,
            z: 45.0,
            radius: 6.0,
            hp: 800.0,
            max_hp: 800.0,
            num_slots: 6,
            num_squad_slots: 1,
            ..Default::default()
        });
        rebuild_targets(&mut fog, &world, 0);
        assert!(alpha(&fog, 0.0, 70.0) >= FOG_ALPHA * 0.95, "the house hides the ground behind it");
        assert!(fog.in_sight_shadow(0.0, 70.0));
        assert!(!world.is_point_revealed_to_team(0, 0.0, 70.0), "from the sim's squads too");
        world.world_buildings.clear();
        rebuild_targets(&mut fog, &world, 0);
        assert!(alpha(&fog, 0.0, 70.0) < FOG_ALPHA * 0.3, "the view opens once it is gone");
        assert!(world.is_point_revealed_to_team(0, 0.0, 70.0));
        world.smoke_clouds.push(poz2_sim::SmokeCloud { id: 77, x: 0.0, z: 45.0, radius: 6.0, remaining_secs: 20.0 });
        rebuild_targets(&mut fog, &world, 0);
        assert!(
            alpha(&fog, 0.0, 70.0) >= FOG_ALPHA * 0.95,
            "behind the smoke stays dark"
        );
        assert!(fog.in_sight_shadow(0.0, 70.0));
        assert!(!world.is_point_revealed_to_team(0, 0.0, 70.0), "the sim agrees");
        world.smoke_clouds.clear();

        // Focused Sight off: plain round sight again.
        world.m26.focused_sight.clear();
        world.world_buildings.clear();
        rebuild_targets(&mut fog, &world, 0);
        assert!(alpha(&fog, 25.0, 20.0) < FOG_ALPHA * 0.3);
    }

    /// One line infantry squad of team 0 at `(x, z)` on the flat test map, alone.
    fn lone_spotter(x: f32, z: f32) -> (SimWorld, SquadId) {
        let mut world = SimWorld::from_map(flat_map(), 7);
        world.squads.clear();
        // Keep only the HQ's sight far away from the probes.
        world.points.clear();
        let id = world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("squad");
        let sq = world.squads.get_mut(&id).unwrap();
        sq.x = x;
        sq.z = z;
        (world, id)
    }

    /// Fog texel at `(x, z)` on a 256 m, 256-texel sheet.
    fn cell(x: f32, z: f32) -> usize {
        world_to_cell(x, z, 256.0, 256.0, 256, 256).expect("on the sheet")
    }

    /// BUG-100 (a), (b), (c): the shroud is the sim's own sight. A point inside a friendly
    /// squad's sight circle with no smoke is clear on the sheet and revealed by
    /// `is_point_revealed_to_team`; a point behind a smoke screen is shadowed on the sheet
    /// and not revealed; a point out of sight is dark in both.
    #[test]
    fn m55_shroud_matches_is_point_revealed_to_team_through_smoke() {
        let (mut world, id) = lone_spotter(-40.0, 30.0);
        let r = world.effective_sight_radius(&world.squads[&id]);
        assert!(r > 20.0, "line infantry sight {r}");
        // (a) inside the circle, no smoke.
        let seen = (-40.0 + r * 0.6, 30.0);
        // (b) the same distance the other way, behind a smoke cloud in between.
        let smoked = (-40.0 - r * 0.6, 30.0);
        // (c) beyond the circle.
        let dark = (-40.0, 30.0 + r + 8.0);
        world.smoke_clouds.push(poz2_sim::SmokeCloud {
            id: 1,
            x: -40.0 - r * 0.3,
            z: 30.0,
            radius: 3.0,
            remaining_secs: 30.0,
        });
        let mut fog = blank_fog(256.0, 256.0, 256, 256);
        rebuild_targets(&mut fog, &world, 0);

        assert!(world.is_point_revealed_to_team(0, seen.0, seen.1));
        assert!(fog.target_alpha[cell(seen.0, seen.1)] < FOG_ALPHA * 0.1, "(a) clear on the sheet");
        assert!(fog.actively_visible[cell(seen.0, seen.1)] && !fog.in_sight_shadow(seen.0, seen.1));

        assert!(!world.is_point_revealed_to_team(0, smoked.0, smoked.1));
        assert!(fog.target_alpha[cell(smoked.0, smoked.1)] >= FOG_ALPHA * 0.95, "(b) dark behind smoke");
        assert!(fog.in_sight_shadow(smoked.0, smoked.1), "(b) a sight shadow, not a gap");
        assert!(!fog.actively_visible[cell(smoked.0, smoked.1)]);

        assert!(!world.is_point_revealed_to_team(0, dark.0, dark.1));
        assert!(fog.target_alpha[cell(dark.0, dark.1)] >= FOG_ALPHA * 0.99, "(c) dark out of sight");
        assert!(!fog.in_sight_shadow(dark.0, dark.1) && !fog.actively_visible[cell(dark.0, dark.1)]);

        // The smoke clears: both open the far side again.
        world.smoke_clouds.clear();
        rebuild_targets(&mut fog, &world, 0);
        assert!(world.is_point_revealed_to_team(0, smoked.0, smoked.1));
        assert!(fog.target_alpha[cell(smoked.0, smoked.1)] < FOG_ALPHA * 0.1);
    }

    /// BUG-100: a squad standing inside smoke is blind, in the sim and on the sheet: no
    /// 4 m "near sight" the sim does not grant.
    #[test]
    fn m55_a_squad_inside_smoke_is_blind_on_the_sheet_as_in_the_sim() {
        let (mut world, _) = lone_spotter(-40.0, 30.0);
        world.smoke_clouds.push(poz2_sim::SmokeCloud { id: 2, x: -40.0, z: 30.0, radius: 5.0, remaining_secs: 30.0 });
        let mut fog = blank_fog(256.0, 256.0, 256, 256);
        rebuild_targets(&mut fog, &world, 0);
        for (x, z) in [(-37.0, 30.0), (-40.0, 40.0), (-20.0, 30.0)] {
            assert!(!world.is_point_revealed_to_team(0, x, z), "sim blind at ({x}, {z})");
            assert!(fog.target_alpha[cell(x, z)] >= FOG_ALPHA * 0.9, "sheet dark at ({x}, {z})");
        }
    }

    /// BUG-100: over a sweep of the sheet, every texel the shroud clears is revealed by the
    /// sim, and every point the sim reveals well inside a circle is clear on the sheet,
    /// with smoke, a hedgerow, an owned point and recon all in play.
    #[test]
    fn m55_shroud_and_sim_agree_texel_by_texel() {
        let mut map = flat_map();
        map.cover.objects.push(heavy_hedge(901, 10.0, -20.0, 20.0));
        let mut world = SimWorld::from_map(map, 7);
        world.squads.clear();
        let id = world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("squad");
        {
            let sq = world.squads.get_mut(&id).unwrap();
            sq.x = -5.0;
            sq.z = -20.0;
        }
        world.smoke_clouds.push(poz2_sim::SmokeCloud { id: 3, x: -5.0, z: 0.0, radius: 4.0, remaining_secs: 30.0 });
        world.recon_reveals.push(poz2_sim::ReconReveal { team: 0, x: 60.0, z: 60.0, radius: 15.0, remaining_secs: 5.0 });
        let mut fog = blank_fog(256.0, 256.0, 256, 256);
        rebuild_targets(&mut fog, &world, 0);
        let circles = world.team_sight_circles(0);
        let (mut clear_checked, mut agree) = (0, 0);
        for gz in (-120..120).step_by(3) {
            for gx in (-120..120).step_by(3) {
                let (x, z) = (gx as f32 + 0.25, gz as f32 + 0.25);
                let i = cell(x, z);
                let sim = world.is_point_revealed_to_team(0, x, z);
                if fog.target_alpha[i] < FOG_ALPHA * 0.5 {
                    // Bilinear blur may spill a soft rim a texel or two past a blocker.
                    let near_edge = circles.iter().any(|c| {
                        let d = ((c.x - x).powi(2) + (c.z - z).powi(2)).sqrt();
                        (d - c.radius).abs() < 1.5
                    }) || world.smoke_clouds.iter().any(|s| ((s.x - x).powi(2) + (s.z - z).powi(2)).sqrt() < s.radius + 6.0)
                        || (x - 10.0).abs() < 2.0;
                    assert!(sim || near_edge, "sheet clear at ({x}, {z}) but the sim does not reveal it");
                    clear_checked += 1;
                }
                let deep = circles.iter().any(|c| {
                    ((c.x - x).powi(2) + (c.z - z).powi(2)).sqrt() < c.radius - FEATHER_M - 1.5
                });
                if sim && deep && !fog.in_sight_shadow(x, z) {
                    assert!(fog.target_alpha[i] < FOG_ALPHA * 0.5, "sim reveals ({x}, {z}) but the sheet is dark");
                    agree += 1;
                }
            }
        }
        assert!(clear_checked > 50 && agree > 50, "sweep too thin: {clear_checked} / {agree}");
    }

    /// BUG-286: a sight-blocking hedge (a map prop no nav or cover grid knows) and a house
    /// each throw a real shadow on the sheet, texel for texel the ground the sim hides, and
    /// the shadow lifts the moment the prop is crushed or the house collapses.
    #[test]
    fn bug286_hedges_and_houses_cast_the_fog_shadow_the_sim_sees() {
        let mut map = flat_map();
        map.placed_entities.push(poz2_map::PlacedEntity {
            id: 7001,
            ebp_name: "wild_hedge_01".into(),
            basis_x: [0.0, 0.0, 1.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [-1.0, 0.0, 0.0],
            pos: [-20.0, 0.0, 15.0],
        });
        let mut world = SimWorld::from_map(map, 7);
        world.squads.clear();
        world.points.clear();
        let id = world.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("squad");
        {
            let sq = world.squads.get_mut(&id).unwrap();
            (sq.x, sq.z) = (-20.0, 0.0);
        }
        let house = poz2_sim::WorldBuilding {
            id: 9,
            entity_id: 90_009,
            x: -20.0,
            z: -15.0,
            radius: 6.0,
            hp: 1000.0,
            max_hp: 1000.0,
            half_w: 6.0,
            half_d: 4.0,
            num_slots: 6,
            num_squad_slots: 1,
            ..Default::default()
        };
        world.world_buildings.push(house);
        let boxes = world.sight_blockers();
        assert_eq!(boxes.len(), 2, "the hedge and the house");

        let mut fog = blank_fog(256.0, 256.0, 256, 256);
        rebuild_targets(&mut fog, &world, 0);
        let dark = |fog: &FogShroudState, x: f32, z: f32| fog.target_alpha[cell(x, z)] >= FOG_ALPHA * 0.95;
        let clear = |fog: &FogShroudState, x: f32, z: f32| fog.target_alpha[cell(x, z)] < FOG_ALPHA * 0.5;
        let (behind_hedge, behind_house) = ((-20.0, 25.0), (-20.0, -25.0));
        for (what, (x, z)) in [("hedge", behind_hedge), ("house", behind_house)] {
            assert!(dark(&fog, x, z) && fog.in_sight_shadow(x, z), "no shadow behind the {what}");
            assert!(!world.is_point_revealed_to_team(0, x, z), "the sim sees past the {what}");
        }
        assert!(clear(&fog, -20.0, 8.0) && clear(&fog, -20.0, -8.0), "the near side stays in sight");
        assert!(clear(&fog, 5.0, 0.0), "open ground at the same range");

        // Every texel of the circle, away from the soft rims: dark exactly where the sim's
        // terrain test cuts the line.
        let r = world.effective_sight_radius(&world.squads[&id]);
        let (mut shadowed, mut open) = (0, 0);
        for gz in -40..40 {
            for gx in -60..20 {
                let (x, z) = (gx as f32 + 0.5, gz as f32 + 0.5);
                if (x + 20.0).hypot(z) > r - FEATHER_M - 2.0 {
                    continue;
                }
                let cut = |dx: f32, dz: f32| world.terrain_blocks_sight(-20.0, 0.0, x + dx, z + dz);
                let here = cut(0.0, 0.0);
                let edge = [(1.6, 0.0), (-1.6, 0.0), (0.0, 1.6), (0.0, -1.6), (1.6, 1.6), (-1.6, -1.6), (1.6, -1.6), (-1.6, 1.6)]
                    .iter()
                    .any(|&(dx, dz)| cut(dx, dz) != here);
                if edge || world.is_point_revealed_to_team(0, x, z) == here {
                    continue;
                }
                if here {
                    assert!(!clear(&fog, x, z), "({x}, {z}) is hidden from the squad but clear on the sheet");
                    shadowed += 1;
                } else {
                    assert!(clear(&fog, x, z), "({x}, {z}) is in sight but dark on the sheet");
                    open += 1;
                }
            }
        }
        assert!(shadowed > 60 && open > 400, "sweep too thin: {shadowed} / {open}");

        // A tank flattens the hedge, the house collapses: both views open.
        world.destroyed_props.insert(7001);
        rebuild_targets(&mut fog, &world, 0);
        assert!(clear(&fog, behind_hedge.0, behind_hedge.1), "the crushed hedge still casts a shadow");
        assert!(dark(&fog, behind_house.0, behind_house.1), "the house still stands");
        world.world_buildings[0].destroyed = true;
        world.destroyed_props.insert(90_009);
        rebuild_targets(&mut fog, &world, 0);
        assert!(clear(&fog, behind_house.0, behind_house.1), "rubble is seen over");
    }

    /// BUG-234: a fog world with one spotter, stepped with real frame times.
    fn m66_fog_world(squad_at: (f32, f32)) -> (World, SquadId) {
        let map = flat_map();
        let mut sim = flat_sim(map.clone(), FogPov::Team0Blue);
        let id = sim
            .world
            .spawn_squad(0, poz2_sim::SquadRole::LineInfantry)
            .expect("squad");
        {
            let sq = sim.world.squads.get_mut(&id).unwrap();
            sq.x = squad_at.0;
            sq.z = squad_at.1;
            sq.vision_radius = 24.0;
        }
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let state = {
            let mut commands = bevy::prelude::Commands::new(&mut queue, &world);
            spawn_fog_shroud_over_ice(&mut commands, &map, None, &mut meshes, &mut materials, &mut images)
        };
        queue.apply(&mut world);
        world.insert_resource(sim);
        world.insert_resource(state);
        world.insert_resource(meshes);
        world.insert_resource(materials);
        world.insert_resource(images);
        world.insert_resource(Time::<()>::default());
        (world, id)
    }

    fn m66_fog_frame(world: &mut World, secs: f32) {
        use bevy::ecs::system::RunSystemOnce;
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(secs));
        world.run_system_once(update_fog_shroud).expect("fog frame");
    }

    /// A replay opens on the whole map: its first frame has no shroud, nor the ground past the
    /// edge of the map.
    #[test]
    fn an_observer_sees_the_whole_map_from_the_first_frame() {
        let (mut world, _) = m66_fog_world((0.0, 70.0));
        world.resource_mut::<SimResource>().fog_pov = FogPov::ObserverAll;
        m66_fog_frame(&mut world, 0.016);
        let fog = world.resource::<FogShroudState>();
        assert!(fog.current_alpha.iter().all(|a| *a == 0.0) && fog.offmap_alpha == 0.0);
        // Resumed live, the player's own fog lies there at once.
        world.resource_mut::<SimResource>().fog_pov = FogPov::Team1Red;
        m66_fog_frame(&mut world, 0.016);
        assert!(m66_alpha_at(&world, 0.0, 70.0) > 0.5 * FOG_ALPHA);
    }

    /// After a jump to another moment nothing is remembered of what was seen before it.
    #[test]
    fn a_jump_leaves_no_ground_unveiled_behind() {
        use crate::battlefield_jump::world_jumped;
        for jump in [false, true] {
            let (mut world, id) = m66_fog_world((0.0, 70.0));
            m66_fog_frame(&mut world, 0.05);
            assert_eq!(m66_alpha_at(&world, 0.0, 70.0), 0.0, "he stands there");
            let world_now = &mut world.resource_mut::<SimResource>().into_inner().world;
            world_now.tick += 1;
            world_now.squads.get_mut(&id).unwrap().z = -90.0;
            if jump {
                world_jumped(&mut world.commands());
                world.flush();
            }
            // The same system every frame, as in the client: it has to notice the jump itself.
            let mut frame = Schedule::default();
            frame.add_systems(update_fog_shroud);
            frame.run(&mut world);
            let fogged = m66_alpha_at(&world, 0.0, 70.0) > 0.5 * FOG_ALPHA;
            assert_eq!(fogged, jump, "ground just left stays clear for a moment, but not over a jump");
        }
    }

    fn m66_alpha_at(world: &World, x: f32, z: f32) -> f32 {
        let fog = world.resource::<FogShroudState>();
        let cell = world_to_cell(x, z, fog.playable_width, fog.playable_height, fog.width, fog.height)
            .expect("on the sheet");
        fog.current_alpha[cell]
    }

    /// Run one sim tick's worth of movement and return the alpha of the newly seen
    /// cell after `window` seconds of frames at `fps`.
    fn m66_reveal_after(fps: f32, window: f32) -> (bool, f32) {
        let (mut world, id) = m66_fog_world((0.0, 70.0));
        m66_fog_frame(&mut world, 0.05);
        // Settle the first mask, then let the 14 Hz fallback clock sit just after a slot.
        for _ in 0..4 {
            m66_fog_frame(&mut world, 1.0 / fps);
        }
        assert!(
            (m66_alpha_at(&world, 0.0, -70.0) - FOG_ALPHA).abs() < 1.0e-3,
            "the far cell starts shrouded"
        );
        // The squad arrives at the far side and the sim ticks.
        {
            let mut sim = world.resource_mut::<SimResource>();
            let sq = sim.world.squads.get_mut(&id).unwrap();
            sq.z = -70.0;
            sim.world.tick += 1;
        }
        m66_fog_frame(&mut world, 1.0 / fps);
        let rebuilt_at_once = {
            let fog = world.resource::<FogShroudState>();
            let cell = world_to_cell(0.0, -70.0, fog.playable_width, fog.playable_height, fog.width, fog.height)
                .unwrap();
            fog.actively_visible[cell]
        };
        let frames = ((window * fps).round() as usize).saturating_sub(1);
        for _ in 0..frames {
            m66_fog_frame(&mut world, 1.0 / fps);
        }
        (rebuilt_at_once, m66_alpha_at(&world, 0.0, -70.0))
    }

    /// BUG-234: the shroud rebuilds in the very frame the sim ticks and newly seen ground
    /// is visually clear within 0.1 s, at 60 and 144 FPS alike.
    #[test]
    fn m66_shroud_reveals_new_sight_within_a_tenth_of_a_second() {
        for fps in [60.0f32, 144.0, 240.0] {
            let (rebuilt, alpha) = m66_reveal_after(fps, 0.10);
            assert!(rebuilt, "{fps} FPS: the mask is rebuilt in the frame of the sim tick");
            assert!(
                alpha < 0.12 * FOG_ALPHA,
                "{fps} FPS: 0.10 s after the tick the cell is at least 88 % clear, alpha {alpha}"
            );
            let (_, alpha) = m66_reveal_after(fps, 0.12);
            assert!(
                alpha < 0.05 * FOG_ALPHA,
                "{fps} FPS: 0.12 s after the tick the cell is clear, alpha {alpha}"
            );
        }
    }

    /// M87: the sheet and the units on it agree on every frame. An enemy the sim loses stays
    /// drawn while the ground under him is lit and goes with the light; one it finds shows
    /// from the first frame; a camouflaged one is never given away by lit ground.
    #[test]
    fn m87_lit_ground_never_hides_an_enemy_on_any_frame() {
        let (mut world, id) = m66_fog_world((0.0, 70.0));
        let foe = {
            let mut sim = world.resource_mut::<SimResource>();
            let foe = sim.world.spawn_squad(1, poz2_sim::SquadRole::LineInfantry).expect("foe");
            let sq = sim.world.squads.get_mut(&foe).unwrap();
            (sq.x, sq.z, sq.firing_reveal_ticks, sq.stealthed) = (4.0, 62.0, 0, false);
            foe
        };
        let interp = crate::SimPoseInterpolation::default();
        // (lit, drawn, seen by the sim)
        let look = |world: &World| {
            let (fog, sim) = (world.resource::<FogShroudState>(), world.resource::<SimResource>());
            (
                fog.lit(4.0, 62.0),
                crate::visible_squad_ids(sim, Some(fog), &interp).contains(&foe),
                sim.world.is_squad_visible_to_team(foe, 0),
            )
        };
        m66_fog_frame(&mut world, 0.016);
        assert_eq!(look(&world), (true, true, true));
        let (mut kept, mut changes) = (0, 0);
        for round in 0..4 {
            // The spotter walks off, and comes back.
            {
                let mut sim = world.resource_mut::<SimResource>();
                sim.world.squads.get_mut(&id).unwrap().z = if round % 2 == 0 { -70.0 } else { 70.0 };
                sim.world.tick += 1;
            }
            let mut before = look(&world).1;
            for frame in 0..90 {
                m66_fog_frame(&mut world, 1.0 / 60.0);
                let (lit, drawn, seen) = look(&world);
                assert!(drawn || !lit, "round {round}, frame {frame}: lit ground hides an enemy");
                assert_eq!(drawn, lit || seen, "round {round}, frame {frame}");
                kept += usize::from(drawn && !seen);
                changes += usize::from(drawn != before);
                before = drawn;
            }
            assert_eq!(look(&world).1, round % 2 == 1, "round {round} ends as the sim has it");
        }
        assert!((10..=80).contains(&kept), "he goes with the light, within half a second: {kept} frames");
        assert!(changes <= 4, "no flicker: {changes}");
        // Camouflage: the sim's word alone.
        let mut sim = world.resource_mut::<SimResource>();
        sim.world.squads.get_mut(&foe).unwrap().stealthed = true;
        let (lit, drawn, seen) = look(&world);
        assert!(lit && drawn == seen, "a camouflaged squad follows the sim's detection only");
    }

    /// BUG-234: the reveal starts in the tick's own frame, not at the next 14 Hz slot.
    #[test]
    fn m66_reveal_begins_in_the_sim_tick_frame() {
        let (mut world, id) = m66_fog_world((0.0, 70.0));
        m66_fog_frame(&mut world, 0.05);
        m66_fog_frame(&mut world, 0.005);
        {
            let mut sim = world.resource_mut::<SimResource>();
            sim.world.squads.get_mut(&id).unwrap().z = -70.0;
            sim.world.tick += 1;
        }
        // Far less than the fallback interval and the 30 Hz ease cadence.
        m66_fog_frame(&mut world, 0.004);
        let alpha = m66_alpha_at(&world, 0.0, -70.0);
        assert!(
            alpha < FOG_ALPHA - 0.05,
            "the newly seen cell starts clearing in the same frame, alpha {alpha}"
        );
    }

    /// BUG-234: the reveal blend is frame-rate independent and fast; going dark stays slow
    /// so the linger memory, not the ease, decides when the shroud returns.
    #[test]
    fn m66_reveal_blend_is_fast_and_frame_rate_independent() {
        for dt in [1.0f32 / 240.0, 1.0 / 144.0, 1.0 / 60.0, 1.0 / 30.0] {
            let mut current = [FOG_ALPHA];
            let mut vis = [0.0f32];
            let mut age = [LINGER_SECS];
            let mut t = 0.0;
            while t < 0.1 - 1.0e-4 {
                ease_cells(&mut current, &[0.0], &mut vis, &mut age, dt, EaseBlend::for_step(dt), true);
                t += dt;
            }
            assert!(current[0] < 0.02, "dt {dt}: reveal done in 0.1 s, alpha {}", current[0]);
        }
        let b = EaseBlend::for_step(EASE_INTERVAL);
        assert!(b.reveal > 0.7, "one 30 Hz step clears most of the gap, {}", b.reveal);
        assert!(b.shroud < b.reveal, "re-shrouding eases more slowly than revealing");
        assert!(REVEAL_RATE >= 35.0, "reveal time constant at most ~30 ms");
    }

    /// A square map `size` m across on a 1 m heightfield whose ground is `ground(x, z)`.
    /// Water marks are kept by map name, so each test map has its own.
    fn m82_map(name: &str, size: usize, ground: impl Fn(f32, f32) -> f32) -> ScenarioMap {
        let mut map = flat_map();
        map.vfs_base = name.into();
        map.info.scenario_name = name.into();
        let n = size + 1;
        let half = size as f32 * 0.5;
        let heights: Vec<f32> = (0..n * n).map(|i| ground((i % n) as f32 - half, (i / n) as f32 - half)).collect();
        map.info.playable_width = size as f32;
        map.info.playable_height = size as f32;
        map.heightfield = poz2_map::Heightfield {
            width: n,
            height: n,
            cell_size: 1.0,
            min_height: heights.iter().copied().fold(f32::MAX, f32::min),
            max_height: heights.iter().copied().fold(f32::MIN, f32::max),
            heights,
        };
        map
    }

    fn m82_positions(mesh: &Mesh) -> Vec<[f32; 3]> {
        use bevy::mesh::VertexAttributeValues;
        let Some(VertexAttributeValues::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("positions");
        };
        pos.clone()
    }

    fn m82_indices(mesh: &Mesh) -> Vec<u32> {
        match mesh.indices() {
            Some(Indices::U32(i)) => i.clone(),
            _ => panic!("u32 indices"),
        }
    }

    /// Sectors 1 and 2 either side of a straight border on `x = border_x`.
    fn m82_two_sectors(texels: usize, size: f32, border_x: f32) -> SmoothSectors {
        let wx = |px: usize| -size * 0.5 + (px as f32 + 0.5) / texels as f32 * size;
        let n = texels * texels;
        let near: Vec<u8> = (0..n).map(|i| if wx(i % texels) < border_x { 1 } else { 2 }).collect();
        let edge_m: Vec<f32> = (0..n).map(|i| (wx(i % texels) - border_x).abs()).collect();
        let far: Vec<u8> = (0..n).map(|i| if edge_m[i] < 3.0 { 3 - near[i] } else { near[i] }).collect();
        SmoothSectors { width: texels, height: texels, near, far, edge_m, along_m: Vec::new() }
    }

    /// M82: territory lines lie on the ground. They were painted on the fog sheet, a
    /// coarse sheet 0.48 m (and more on slopes) over the terrain, so they floated over
    /// the grass and ran across the tops of walls and props.
    #[test]
    fn m82_territory_lines_hug_the_terrain() {
        assert!(TERRITORY_LINE_LIFT_M > 0.0, "clear of the ground's own depth");
        assert!(TERRITORY_LINE_LIFT_M <= 0.08, "{TERRITORY_LINE_LIFT_M} m is floating");
        assert!(TERRITORY_LINE_LIFT_M * 8.0 < SHROUD_LIFT, "far under the fog sheet's {SHROUD_LIFT} m");
        assert!(TERRITORY_DEPTH_BIAS < SHROUD_DEPTH_BIAS, "the fog is drawn over the lines and darkens them");

        // Rolling ground with a 3 m step along z = 20.
        let ground = |x: f32, z: f32| 10.0 + 2.5 * (x * 0.31).sin() + 1.5 * (z * 0.23).cos() + if z >= 20.0 { 3.0 } else { 0.0 };
        let map = m82_map("m82-lines-hills", 64, ground);
        let surface = SurfaceGrid::build(&map, None);
        let sectors = m82_two_sectors(128, 64.0, 0.1);
        let points = [(-16.0f32, 6.0f32)];
        let mask = territory_line_mask(&sectors, &points, 64.0, 64.0);
        let lit = mask.iter().filter(|m| **m).count();
        assert!(lit > 128, "the border and the capture ring are in the mask: {lit}");
        let mesh = build_territory_mesh(&surface, &sectors, &points, 64.0, 64.0);
        let pos = m82_positions(&mesh);
        let idx = m82_indices(&mesh);
        assert!(idx.len() >= 6 * 64, "the border alone crosses 64 cells");

        // Every vertex is a terrain vertex, exactly the lift over the ground.
        for p in &pos {
            assert!((p[0] - p[0].round()).abs() < 1e-4 && (p[2] - p[2].round()).abs() < 1e-4, "{p:?}");
            let over = p[1] - ground(p[0].round(), p[2].round());
            assert!((over - TERRITORY_LINE_LIFT_M).abs() < 1e-3, "{p:?} is {over} m over the ground");
        }
        // Every triangle is one of the terrain's own two in its cell (split from the
        // far-left corner to the near-right one), so the sheet is parallel to the ground
        // over its whole face: no corner cutting through a bump, none bridging a dip.
        let mut cells = std::collections::HashSet::new();
        for tri in idx.as_chunks::<3>().0 {
            let v: Vec<(i32, i32)> = tri.iter().map(|i| (pos[*i as usize][0].round() as i32, pos[*i as usize][2].round() as i32)).collect();
            let (x0, z0) = (v.iter().map(|c| c.0).min().unwrap(), v.iter().map(|c| c.1).min().unwrap());
            assert!(v.iter().all(|c| c.0 - x0 <= 1 && c.1 - z0 <= 1), "{v:?} spans more than a cell");
            assert!(v.contains(&(x0, z0 + 1)) && v.contains(&(x0 + 1, z0)), "{v:?} is not the terrain's split");
            cells.insert((x0, z0));
        }
        assert_eq!(cells.len() * 6, idx.len(), "two triangles a cell, none twice");
        // The lines are all on it...
        for (i, _) in mask.iter().enumerate().filter(|(_, m)| **m) {
            let wx = -32.0 + ((i % 128) as f32 + 0.5) * 0.5;
            let wz = -32.0 + ((i / 128) as f32 + 0.5) * 0.5;
            assert!(cells.contains(&(wx.floor() as i32, wz.floor() as i32)), "no sheet under the line at ({wx}, {wz})");
        }
        // ...and it is a thin strip of ground, not a second map-wide sheet.
        assert!(cells.len() * 6 < 64 * 64, "{} of {} cells", cells.len(), 64 * 64);
        // It reads the line texture over the playable rect.
        use bevy::mesh::VertexAttributeValues;
        let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else {
            panic!("uvs");
        };
        for (p, uv) in pos.iter().zip(uvs) {
            assert!((uv[0] - (p[0] + 32.0) / 64.0).abs() < 1e-5 && (uv[1] - (p[2] + 32.0) / 64.0).abs() < 1e-5);
        }
        // The old home of the lines over the same ground: half a metre up at the least,
        // and over a metre where the sheet's flat cells bridge the step.
        let fog_sheet = m82_positions(&build_shroud_mesh(&map, None, 64.0, 64.0));
        let lowest = fog_sheet
            .iter()
            .filter(|p| p[0].abs() <= 32.0 && p[2].abs() <= 32.0)
            .map(|p| p[1] - ground(p[0], p[2]))
            .fold(f32::MAX, f32::min);
        assert!(lowest > TERRITORY_LINE_LIFT_M * 8.0, "fog sheet {lowest} m up");

        // Over a river the lines ride on the water, not on the bed under it.
        let pool = m82_map("m82-lines-pool", 64, |x, z| if x.abs() <= 10.0 && z.abs() <= 10.0 { 4.0 } else { 6.0 });
        pool.set_water_marks(vec![poz2_map::WaterMark { x: 3.0, y: 5.0, z: 0.0 }]);
        let water = crate::terrain::flood_water_cells(&pool);
        let sheet_y = water.surface_at(0.0, 0.0).expect("the pool is flooded");
        assert!(sheet_y > 5.0 && sheet_y < 5.1);
        let mesh = build_territory_mesh(&SurfaceGrid::build(&pool, None), &sectors, &[], 64.0, 64.0);
        let pos = m82_positions(&mesh);
        let at = |x: f32, z: f32| pos.iter().find(|p| p[0] == x && p[2] == z).unwrap_or_else(|| panic!("no vertex at ({x}, {z})"))[1];
        assert!((at(0.0, 0.0) - (sheet_y + TERRITORY_LINE_LIFT_M)).abs() < 1e-4, "on the water: {}", at(0.0, 0.0));
        assert!((at(0.0, 5.0) - (sheet_y + TERRITORY_LINE_LIFT_M)).abs() < 1e-4);
        assert!((at(0.0, 20.0) - (6.0 + TERRITORY_LINE_LIFT_M)).abs() < 1e-4, "on the bank: {}", at(0.0, 20.0));

        // No lines, nothing to draw.
        let none = SmoothSectors { width: 128, height: 128, near: vec![1; 128 * 128], far: vec![1; 128 * 128], edge_m: vec![f32::INFINITY; 128 * 128], along_m: Vec::new() };
        assert_eq!(m82_indices(&build_territory_mesh(&surface, &none, &[], 64.0, 64.0)).len(), 3, "the placeholder");
    }

    /// M82 (the player's river screenshot): the fog sheet rides over whatever is seen
    /// under it. It was seated on the ground alone, sampled every few metres, so it lay
    /// under the water of every pool deeper than its 0.48 m lift (two sharp-edged
    /// patches of unfogged water in mid-river) and cut under steep banks.
    #[test]
    fn m82_fog_sheet_never_dips_under_the_water_or_the_ground() {
        // Flat ground at 20 m, a pool 1.7 m deep (plane 19.7 m) and a 6 m cliff.
        let ground = |x: f32, z: f32| {
            if x.abs() <= 9.0 && z.abs() <= 7.0 {
                18.0
            } else if x >= 60.0 {
                26.0
            } else {
                20.0
            }
        };
        let map = m82_map("m82-fog-pool", 256, ground);
        map.set_water_marks(vec![poz2_map::WaterMark { x: 0.0, y: 19.7, z: 0.0 }]);
        let water = crate::terrain::flood_water_cells(&map);
        let water_y = water.surface_at(0.0, 0.0).expect("the pool is flooded");
        // The old sheet over the middle of the pool: under the water.
        assert!(18.0 + SHROUD_LIFT < water_y, "the bed's sheet was {} m under the water", water_y - 18.0 - SHROUD_LIFT);

        let mesh = build_shroud_mesh(&map, None, 256.0, 256.0);
        let pos = m82_positions(&mesh);
        let verts_x = pos.iter().take_while(|p| p[2] == pos[0][2]).count();
        let verts_z = pos.len() / verts_x;
        assert_eq!((verts_x, verts_z), (MESH_SEGMENTS + 1, MESH_SEGMENTS + 1), "no finer than before");
        let step = 256.0 / MESH_SEGMENTS as f32;
        // The sheet's own surface at a point: the triangle of its cell (split b to c).
        let sheet_at = |x: f32, z: f32| -> f32 {
            let fx = ((x + 128.0) / step).clamp(0.0, MESH_SEGMENTS as f32 - 1e-3);
            let fz = ((z + 128.0) / step).clamp(0.0, MESH_SEGMENTS as f32 - 1e-3);
            let (ix, iz) = (fx.floor() as usize, fz.floor() as usize);
            let (tx, tz) = (fx - ix as f32, fz - iz as f32);
            let y = |ix: usize, iz: usize| pos[iz * verts_x + ix][1];
            let (a, b, c, d) = (y(ix, iz), y(ix + 1, iz), y(ix, iz + 1), y(ix + 1, iz + 1));
            if tx + tz <= 1.0 { a + (b - a) * tx + (c - a) * tz } else { d + (c - d) * (1.0 - tx) + (b - d) * (1.0 - tz) }
        };
        // Over every square metre of the map, and on a finer grid round the pool and the
        // cliff, the sheet clears the ground and the water by its lift.
        let seen = |x: f32, z: f32| water.surface_at(x, z).map_or(ground(x, z), |w| w.max(ground(x, z)));
        let mut lowest = f32::MAX;
        let mut check = |x: f32, z: f32| {
            let clear = sheet_at(x, z) - seen(x, z);
            assert!(clear >= SHROUD_LIFT - 1e-3, "the sheet is {clear} m over ({x}, {z})");
            lowest = lowest.min(clear);
        };
        for gz in 0..=256 {
            for gx in 0..=256 {
                check(gx as f32 - 128.0, gz as f32 - 128.0);
            }
        }
        for k in 0..=240 {
            let t = k as f32 * 0.1;
            for z in [-7.0, -3.3, 0.0, 6.9, 40.2] {
                check(-12.0 + t, z);
                check(52.0 + t * 0.5, z);
            }
        }
        assert!((lowest - SHROUD_LIFT).abs() < 1e-3, "and no higher than it needs: {lowest}");
        // Mid-pool it rides on the water; on open ground it is where it always was.
        assert!((sheet_at(0.0, 0.0) - (water_y + SHROUD_LIFT)).abs() < 1e-3, "{}", sheet_at(0.0, 0.0));
        assert!((sheet_at(-80.0, 50.0) - (20.0 + SHROUD_LIFT)).abs() < 1e-3);
        assert!((sheet_at(100.0, -30.0) - (26.0 + SHROUD_LIFT)).abs() < 1e-3);
        // It steps up within one sheet cell of the cliff, not sooner.
        assert!((sheet_at(60.0 - 2.5 * step, 0.3 * step) - (20.0 + SHROUD_LIFT)).abs() < 1e-3);
    }

    /// M82: the territory lines have their own texture, sheet and material; the fog
    /// texture carries the fog alone. The lines no longer need the fog texture uploaded
    /// again whenever they pulse, and neither sheet casts a shadow.
    #[test]
    fn m82_territory_lines_have_their_own_sheet_and_texture() {
        use bevy::ecs::world::CommandQueue;
        // The line texture: a line texel as it is, its clear neighbours in its colour
        // with no alpha (so filtering fades the line out, not toward black), the rest clear.
        let line = [[0u8, 0, 0, 0], [200, 40, 30, 255], [0, 0, 0, 0], [0, 0, 0, 0]];
        let mut data = vec![7u8; 16];
        territory_bytes_into(&mut data, &line, 4, 1);
        assert_eq!(data, vec![200, 40, 30, 0, 200, 40, 30, 255, 200, 40, 30, 0, 0, 0, 0, 0]);
        // The fog texture ignores an empty territory layer entirely.
        let fog_only = paint_bytes(&[0.0, FOG_ALPHA, 1.0, 0.25], &[]);
        assert_eq!(fog_only.len(), 16);
        assert!(fog_only[3] == 0 && fog_only[11] == 255, "alpha is the fog's own: {fog_only:?}");

        let map = flat_map();
        let mut world = World::new();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut images = Assets::<Image>::default();
        let mut queue = CommandQueue::default();
        let state = {
            let mut commands = Commands::new(&mut queue, &world);
            spawn_fog_shroud_over_ice(&mut commands, &map, None, &mut meshes, &mut materials, &mut images)
        };
        queue.apply(&mut world);
        assert_ne!(state.territory_image, state.image_handle);
        assert_ne!(state.territory_material, state.material_handle);
        let fog = world.query_filtered::<Entity, With<FogShroudMesh>>().single(&world).unwrap();
        let lines = world.query_filtered::<Entity, With<TerritoryLineMesh>>().single(&world).unwrap();
        assert_ne!(fog, lines);
        for entity in [fog, lines] {
            assert!(world.get::<bevy::light::NotShadowCaster>(entity).is_some(), "no shadow pass");
        }
        assert!(world.get::<crate::MapScopedEntity>(lines).is_some(), "removed with the map");
        assert!(world.get::<crate::terrain::TerrainOverlaySurface>(lines).is_some(), "follows shell craters");
        let line_material = materials.get(&state.territory_material).expect("line material");
        assert!(line_material.unlit && line_material.alpha_mode == AlphaMode::Blend);
        assert_eq!(line_material.base_color_texture, Some(state.territory_image.clone()));
        assert_eq!(line_material.depth_bias, TERRITORY_DEPTH_BIAS);
        let fog_material = materials.get(&state.material_handle).expect("fog material");
        assert_eq!(fog_material.base_color_texture, Some(state.image_handle.clone()));
        assert!(fog_material.depth_bias > line_material.depth_bias);
        let line_image = images.get(&state.territory_image).expect("line image");
        assert!(pixels(line_image).iter().all(|b| *b == 0), "clear until the first territory paint");
        let (w, h) = territory_texels(256.0, 256.0);
        assert_eq!(pixels(line_image).len(), w * h * 4);
    }
}
