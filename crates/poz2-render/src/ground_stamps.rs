//! Milestone 85: the worn ground that structures stand on.
//!
//! In retail nearly every base building, bunker and emplacement lays a stamp on the ground
//! when it is placed ([`poz2_art::stamp`]): trodden earth, mud, ruts, litter. The US Forces
//! and the British start on one for their whole yard, duckboards and all. Here every one of
//! them stood on the bare map.
//!
//! [`lay_stamps`] finds what each structure lays and has it painted in the background
//! ([`ground_paint`]), [`spread_sheets`] lays the pictures over the terrain, and
//! [`paint_patches`] paints the same ground, together with the map's own roads and decals,
//! for the feet of the structures ([`PaintPatches`]).

use std::collections::HashMap;
use std::f32::consts::TAU;
use std::ops::RangeInclusive;
use std::sync::Arc;

use bevy::asset::RenderAssetUsages;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::camera::primitives::Aabb;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use bevy::transform::TransformSystems;
use poz2_art::stamp::{self, STAMP_YAW, Stamp};
use poz2_sim::{BaseModuleKind, BuildingKind, Faction, PlacedBuilding, SimWorld};
use poz2_vfs::Vfs;

use crate::battlefield_jump::BattleTime;
use crate::ground_paint::{Canvas, Finish, Piece, Pose, Shelf, picture};
use crate::scouted::Known;
use crate::seated::{PaintPatch, PaintPatches, SkirtMeshes};
use crate::lobby::GameOptions;
use crate::terrain::{self, SurfaceGeom, TerrainMeshGrid};
use crate::texture_pack::{self, Sheet as Texels};
use crate::texture_upload::TextureUpload;
use crate::units::{UnitArtKind, UnitRenderLibrary};
use crate::{MapScopedEntity, MapSurface, SimResource, TerrainSurface, VfsResource};

/// Texels a metre of the ground painted under a structure, and of that painted for its feet.
pub(crate) const TEXELS_PER_M: (f32, f32) = (40.0, 24.0);

/// Lays what structures stand on. Add after [`crate::seated::SeatedPlugin`].
pub(crate) struct GroundStampsPlugin;

impl Plugin for GroundStampsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Grounds>().add_systems(
            PostUpdate,
            (lay_stamps, spread_sheets, sink_sheets, paint_patches, fade_in)
                .chain()
                .before(TransformSystems::Propagate),
        );
    }
}

/// Ground around the paint that is left clear, so that a sheet never shows its edge.
const CLEAR_RIM_M: f32 = 1.5;
/// A sheet comes up in this time.
const FADE_IN_S: f32 = 1.2;
/// How far a sheet lies over the terrain, metres: its triangles are the terrain's own. Low, for
/// the floors of the structures lie over it.
const SHEET_LIFT_M: f32 = 0.01;
/// How much of the paint a shell burns off in the middle of its crater.
const BURNT_OFF: f32 = 0.9;

/// The stamp a structure drawn as `art` lays (`data/art/stamps/<name>.stamp`). What stands in
/// the yard of an army that has one lays none of its own.
fn stamp_of(art: UnitArtKind) -> Option<&'static str> {
    use UnitArtKind as K;
    Some(match art {
        K::SovietHq => "soviet_hq",
        K::SovietBuilding1 => "soviet_bb1",
        K::SovietBuilding2 => "soviet_bb2",
        K::SovietMotorPool => "soviet_bb3",
        K::SovietTankDepot => "soviet_bb4",
        K::SovietBunker => "soviet_mg_nest",
        K::GermanHq => "german_hq",
        K::GermanBuilding1 => "german_bb1",
        K::GermanBuilding2 => "german_bb2",
        K::GermanMotorPool => "german_bb3",
        K::GermanTankDepot => "german_bb4",
        K::GermanBunker | K::BritishMgPit => "german_bunker",
        K::OkwHq => "west_german_hq",
        K::FightingPosition => "aef_fighting_position",
        K::BritishForwardAssembly => "british_fwd_hq",
        K::BritishBofors => "british_emp_small_01",
        K::BritishSeventeenPounder => "british_emp_large_01",
        K::BritishMortarPit => "british_emp_mortar",
        K::BritishSlitTrench | K::MortarPit => "german_slit_trench",
        _ => return None,
    })
}

/// The Field HQ in the yard of the British (`british_base.stamp`), which is laid around it.
const BRITISH_HQ_IN_YARD: Vec2 = Vec2::new(0.99, -5.63);

/// What a structure lays, and where.
#[derive(Clone, Debug)]
struct Order {
    stamp: &'static str,
    pose: Pose,
    groups: Vec<Group>,
    /// Every piece of paint goes with the nearest group, not only what lies under it.
    all: bool,
}

/// Structures of a yard. Retail stands them elsewhere than this game does, and the paint
/// around them goes where they are.
#[derive(Clone, Debug)]
struct Group {
    /// Their blueprints in the stamp.
    blueprints: &'static [&'static str],
    /// The ground one of them covers, in its own frame.
    floor: Rect,
    /// Where the group stands here, in the frame of the stamp. `None`: where it does there.
    here: Option<Pose>,
}

impl Order {
    /// Names the picture: two structures with the same one share it.
    fn key(&self) -> String {
        // Whole centimetres and thousandths of a turn, so that no `-0.00` tells two apart.
        let mut key = self.stamp.to_string();
        for pose in self.groups.iter().filter_map(|g| g.here) {
            let turn = (pose.yaw.rem_euclid(TAU) / TAU * 1000.0).round() as i32 % 1000;
            key += &format!(" {} {} {turn}", (pose.at.x * 100.0).round() as i32, (pose.at.y * 100.0).round() as i32);
        }
        key
    }

    /// Building `b`, drawn as `art` at `pose`.
    fn of_building(world: &SimWorld, lib: &UnitRenderLibrary, b: &PlacedBuilding, art: UnitArtKind, pose: Pose) -> Option<Self> {
        let drawn = |kind: BaseModuleKind| {
            let module = world.base_modules.iter().find(|m| m.owner == b.owner && m.kind == kind)?;
            let (x, z, yaw) = crate::base_module_draw_pose(world, module);
            Some(Pose { at: Vec2::new(x, z), yaw })
        };
        let floor = |art: UnitArtKind| {
            let (lo, hi) = lib.bounds.get(&art).copied().unwrap_or_default();
            Rect::from_corners(Vec2::new(lo.x, lo.z), Vec2::new(hi.x, hi.z))
        };
        use {BaseModuleKind as M, UnitArtKind as K};
        match (art, b.kind) {
            (K::UsfBuilding1, BuildingKind::Hq) => {
                // The yard is a ring that opens to the front of the base. The HQ stands in its
                // middle, crosswise.
                let yard = Pose { at: pose.at, yaw: b.yaw + STAMP_YAW };
                let group = |blueprint: &'static [&'static str], art, at: Option<Pose>| Group {
                    blueprints: blueprint,
                    floor: floor(art),
                    here: at.map(|at| yard.carry_pose(Pose::STAMP, at)),
                };
                Some(Self {
                    stamp: "aefbasestamp",
                    pose: yard,
                    groups: vec![
                        group(&["rifle_command_mp"], K::UsfBuilding1, Some(pose)),
                        group(&["armored_rifle_command_mp"], K::UsfBuilding3, drawn(M::UsfPlatoonPost)),
                        group(&["company_weapons_pool_mp"], K::UsfBuilding2, drawn(M::UsfCompanyPost)),
                        group(&["armor_command_mp"], K::UsfTankDepot, drawn(M::UsfBattalionPost)),
                    ],
                    all: false,
                })
            }
            (K::BritishHq, BuildingKind::Hq) => {
                let at = pose.at - Vec2::from(stamp::turned(BRITISH_HQ_IN_YARD.into(), pose.yaw));
                let yard = Pose { at, yaw: pose.yaw };
                let group = |blueprints: &'static [&'static str], art, at: Option<Pose>| Group {
                    blueprints,
                    floor: floor(art),
                    here: at.map(|at| yard.carry_pose(Pose::STAMP, at)),
                };
                // The two racks stand on one piece of ground between them.
                let racks = drawn(M::BritishWeaponRack).zip(drawn(M::BritishPiatRack));
                let racks = racks.map(|(a, b)| Pose { at: a.at.midpoint(b.at), yaw: pose.yaw });
                Some(Self {
                    stamp: "british_base",
                    pose: yard,
                    groups: vec![
                        group(&["british_hq_truck_mp"], K::BritishHq, None),
                        group(&["british_building_1_unbuilt_mp"], K::BritishBuilding1, drawn(M::BritishPlatoonPost)),
                        group(&["british_building_2_unbuilt_mp"], K::BritishBuilding2, drawn(M::BritishCompanyPost)),
                        group(
                            &["brit_weapon_rack_bren_lmg_mp", "brit_weapon_rack_piat_launcher_mp"],
                            K::BritishWeaponRackBren,
                            racks,
                        ),
                    ],
                    all: true,
                })
            }
            _ => Self::of_art(art, pose),
        }
    }

    /// Any other structure drawn as `art`.
    fn of_art(art: UnitArtKind, pose: Pose) -> Option<Self> {
        Some(Self { stamp: stamp_of(art)?, pose, groups: Vec::new(), all: false })
    }

    /// The paint of `stamp` with that of each group where the group stands here. A coat that
    /// other structures stand on as well is laid for each of them.
    fn arranged(&self, stamp: &Stamp) -> Vec<Piece> {
        struct Unit {
            members: Vec<Pose>,
            floor: Rect,
            from: Pose,
            to: Pose,
            /// The ground each member stands on, by points half a metre apart.
            stands_on: Vec<Vec<Vec2>>,
        }
        /// Counts as what a structure stands on: its floor and this much around it.
        const APRON_M: f32 = 1.5;
        let unit = |g: &Group| {
            let of_group = |o: &&stamp::StampObject| g.blueprints.contains(&o.blueprint.as_str());
            let members: Vec<Pose> =
                stamp.objects.iter().filter(of_group).map(|o| Pose { at: Vec2::new(o.x, o.z), yaw: o.yaw }).collect();
            let from = match members.as_slice() {
                [] => return None,
                [one] => *one,
                more => {
                    let middle = more.iter().map(|m| m.at).sum::<Vec2>() / more.len() as f32;
                    Pose { at: middle, yaw: STAMP_YAW }
                }
            };
            let ground = g.floor.inflate(APRON_M);
            let steps = (ground.size() * 2.0).ceil().as_uvec2();
            let points = (0..=steps.y).flat_map(|z| (0..=steps.x).map(move |x| UVec2::new(x, z).as_vec2() * 0.5));
            let points: Vec<Vec2> = points.map(|p| ground.min + p).collect();
            let own = Pose { at: Vec2::ZERO, yaw: 0.0 };
            let stands_on = members.iter().map(|m| points.iter().map(|p| own.carry(*m, *p)).collect()).collect();
            Some(Unit { members, floor: g.floor, from, to: g.here.unwrap_or(from), stands_on })
        };
        impl Unit {
            /// How far `p` is from the nearest of its members.
            fn from(&self, p: Vec2) -> f32 {
                let own = Pose { at: Vec2::ZERO, yaw: 0.0 };
                let off = |member: &Pose| {
                    let p = member.carry(own, p);
                    p.distance(p.clamp(self.floor.min, self.floor.max))
                };
                self.members.iter().map(off).fold(f32::MAX, f32::min)
            }
        }
        let units: Vec<Unit> = self.groups.iter().filter_map(unit).collect();
        let mut pieces = Vec::new();
        for piece in Piece::of_stamp(stamp) {
            let points = piece.points();
            let far = |u: &Unit| points.iter().map(|p| u.from(*p)).sum::<f32>() / points.len().max(1) as f32;
            let nearest = units.iter().map(|u| (far(u), u)).min_by(|a, b| a.0.total_cmp(&b.0));
            let its = nearest.filter(|(far, _)| self.all || *far <= 0.0).map(|(_, u)| u);
            // Where it is laid: along with each structure that stands on it, one that stands
            // where retail has it needing less of it, and at last along with its own.
            let moves = |u: &Unit| (u.from != u.to).then_some((u.from, u.to));
            let enough = |u: &Unit| if u.from == u.to { 0.15 } else { 0.5 };
            let stands = |u: &&Unit| u.stands_on.iter().any(|ground| piece.share_under(ground) >= enough(u));
            let own = its.and_then(moves);
            let mut laid = Vec::new();
            for way in units.iter().filter(stands).map(moves).filter(|w| *w != own).chain([own]) {
                if !laid.contains(&way) {
                    laid.push(way);
                    pieces.push(way.map_or_else(|| piece.clone(), |(from, to)| piece.clone().carried(from, to)));
                }
            }
        }
        pieces
    }
}

/// A structure of the simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Of {
    Building(u32),
    Defense(u32),
    /// Of another moment of the match: whatever stands in the same place takes it over.
    Nothing,
}

/// A structure as it is drawn.
struct Structure {
    of: Of,
    art: UnitArtKind,
    pose: Pose,
    finished: bool,
}

/// Those the viewer knows of: what one in the fog has laid on the ground would give it away.
fn structures(known: Known, lib: &UnitRenderLibrary) -> Vec<Structure> {
    let world = known.world;
    let buildings = known.buildings().into_iter().map(|b| {
        let faction = world.players.get(b.owner as usize).map(|p| p.faction);
        let faction = faction.unwrap_or(if b.team == 0 { Faction::Soviet } else { Faction::Wehrmacht });
        let (x, z, yaw) = crate::building_draw_pose(world, b);
        Structure {
            of: Of::Building(b.id),
            art: crate::building_art_kind(b, faction, lib),
            pose: Pose { at: Vec2::new(x, z), yaw },
            finished: b.is_complete(),
        }
    });
    let defenses = known.defenses().into_iter().filter(|d| !d.kind.is_mine()).map(|d| Structure {
        of: Of::Defense(d.id),
        art: crate::field_defense_art(d, known, lib),
        pose: Pose { at: Vec2::new(d.x, d.z), yaw: d.yaw },
        finished: d.build_progress >= 0.999,
    });
    buildings.chain(defenses).collect()
}

/// Everything laid on the map being played.
#[derive(Resource)]
pub(crate) struct Grounds {
    /// Texels to the metre of a sheet, and of a patch. Retail's splats have 32.
    fineness: (f32, f32),
    terrain: Option<Entity>,
    tick: u64,
    /// Whose knowledge of the structures is laid.
    viewer: Option<u8>,
    shelf: Option<Arc<Shelf>>,
    /// What the map itself has on the ground.
    map: Arc<Vec<Piece>>,
    yards: HashMap<String, Yard>,
    /// The structures there were when they were last looked at.
    standing: Vec<(Of, UnitArtKind)>,
    sites: Vec<Site>,
    patches: Vec<Patch>,
    /// Structures, or their paint, came or went since the patches were last looked at.
    changed: bool,
    /// Sheets laid so far: each lies a little over the one before it.
    laid: usize,
}

impl Default for Grounds {
    fn default() -> Self {
        Self {
            fineness: TEXELS_PER_M,
            terrain: None,
            tick: 0,
            viewer: None,
            shelf: None,
            map: Arc::default(),
            yards: HashMap::new(),
            standing: Vec::new(),
            sites: Vec::new(),
            patches: Vec::new(),
            changed: false,
            laid: 0,
        }
    }
}

/// Where a structure laid its stamp. It stays when the structure is destroyed.
struct Site {
    of: Of,
    order: Order,
    key: String,
    /// The structure was finished at some time. One that is called off takes its paint along.
    finished: bool,
    sheets: Option<Vec<Entity>>,
}

/// The paint of an [`Order`], in the frame of its stamp.
enum Yard {
    Painting(Task<Option<Painted>>),
    Done(Arc<Vec<Piece>>, Vec<Sheet>),
}

struct Painted {
    pieces: Vec<Piece>,
    sheets: Vec<(Canvas, Rect, bool, Image, Option<Image>)>,
}

/// One picture of a yard: all its splats, or the strips over them.
#[derive(Clone)]
struct Sheet {
    canvas: Canvas,
    /// The part of it that is painted.
    reach: Rect,
    strips: bool,
    colours: Handle<Image>,
    bumps: Option<Handle<Image>>,
}

/// Paints the yard of `order`.
fn paint_yard(vfs: &Vfs, shelf: &Shelf, order: &Order, per_m: f32, packed: texture_pack::Finish) -> Option<Painted> {
    let path = format!("data/art/stamps/{}.stamp", order.stamp);
    let stamp = Stamp::parse(&vfs.read(&path).ok()?).ok()?;
    let pieces = order.arranged(&stamp);
    let (splats, strips): (Vec<Piece>, Vec<Piece>) = pieces.iter().cloned().partition(Piece::is_splat);
    let sheets = [(splats, false), (strips, true)]
        .into_iter()
        .filter(|(pieces, _)| !pieces.is_empty())
        .map(|(pieces, strips)| {
            let reach = pieces.iter().fold(Rect::EMPTY, |all, p| all.union(p.bounds()));
            let canvas = Canvas::over(reach.inflate(CLEAR_RIM_M), per_m);
            let (colours, bumps) = picture(canvas, &pieces, shelf, Finish::Sheet);
            let (colours, bumps) = (packed.finish(colours, Texels::Alpha(None)), bumps.map(|b| packed.finish(b, Texels::Pair)));
            (canvas, reach, strips, colours, bumps)
        })
        .collect();
    Some(Painted { pieces, sheets })
}

/// A piece of the ground as the feet of the structures on it wear it.
struct Patch {
    of: Of,
    ground: Rect,
    /// The sites whose paint is on it.
    sites: Vec<Of>,
    painting: Option<Task<Option<(Canvas, Image)>>>,
    /// In [`PaintPatches`].
    worn: Option<u32>,
}

/// Finds the structures that came and went, and has painted what the new ones lay.
fn lay_stamps(
    mut commands: Commands,
    sim: Option<Res<SimResource>>,
    vfs: Option<Res<VfsResource>>,
    lib: Option<Res<UnitRenderLibrary>>,
    terrain: Query<Entity, With<TerrainSurface>>,
    mut grounds: ResMut<Grounds>,
    mut patches: ResMut<PaintPatches>,
    (upload, options): (TextureUpload, Option<Res<GameOptions>>),
) {
    let (Some(sim), Some(vfs), Some(lib)) = (sim, vfs, lib) else { return };
    let Some(ground) = terrain.iter().last() else { return };
    let known = Known::of(&sim);
    let (world, grounds) = (&sim.world, &mut *grounds);
    if grounds.terrain != Some(ground) {
        // Another map. Its sheets went with it.
        for sheet in grounds.sites.drain(..).filter_map(|s| s.sheets).flatten() {
            if let Ok(mut sheet) = commands.get_entity(sheet) {
                sheet.despawn();
            }
        }
        for worn in grounds.patches.drain(..).filter_map(|p| p.worn) {
            patches.remove(worn);
        }
        *grounds = Grounds {
            fineness: options.map_or(grounds.fineness, |o| o.graphics_quality.profile().yard_texels_per_m),
            terrain: Some(ground),
            shelf: Some(Arc::new(Shelf::new(vfs.vfs.clone()))),
            map: Arc::new(Piece::of_map(&vfs.vfs, world.map())),
            changed: true,
            ..default()
        };
    } else if world.tick < grounds.tick || known.viewer != grounds.viewer {
        // An earlier moment of a replay, or the other side of it.
        for site in &mut grounds.sites {
            (site.of, site.finished) = (Of::Nothing, false);
        }
    } else if world.tick == grounds.tick {
        return;
    }
    (grounds.tick, grounds.viewer) = (world.tick, known.viewer);

    let there = structures(known, &lib);
    let standing: Vec<(Of, UnitArtKind)> = there.iter().map(|s| (s.of, s.art)).collect();
    if grounds.standing != standing {
        (grounds.standing, grounds.changed) = (standing, true);
    }
    for s in &there {
        if let Some(site) = grounds.sites.iter_mut().find(|site| site.of == s.of) {
            site.finished |= s.finished;
            continue;
        }
        let building = known.buildings().into_iter().find(|b| s.of == Of::Building(b.id));
        let order = match building {
            Some(b) => Order::of_building(world, &lib, b, s.art, s.pose),
            None => Order::of_art(s.art, s.pose),
        };
        let Some(order) = order else { continue };
        let key = order.key();
        // Built up again on the same spot: the ground is worn already.
        let again = |site: &&mut Site| {
            site.key == key && site.order.pose.at.distance(order.pose.at) < 0.5 && (site.order.pose.yaw - order.pose.yaw).cos() > 0.99
        };
        if let Some(site) = grounds.sites.iter_mut().find(again) {
            (site.of, site.finished) = (s.of, site.finished || s.finished);
            grounds.changed = true;
            continue;
        }
        if let (false, Some(shelf)) = (grounds.yards.contains_key(&key), &grounds.shelf) {
            let (vfs, shelf, order, per_m) = (vfs.vfs.clone(), shelf.clone(), order.clone(), grounds.fineness.0);
            let finish = upload.finish(None);
            let task = AsyncComputeTaskPool::get().spawn(async move { paint_yard(&vfs, &shelf, &order, per_m, finish) });
            grounds.yards.insert(key.clone(), Yard::Painting(task));
        }
        grounds.sites.push(Site { of: s.of, order, key, finished: s.finished, sheets: None });
    }
    let before = grounds.sites.len();
    grounds.sites.retain(|site| {
        let stays = site.finished || there.iter().any(|s| s.of == site.of);
        if !stays {
            for sheet in site.sheets.iter().flatten() {
                commands.entity(*sheet).despawn();
            }
        }
        stays
    });
    grounds.changed |= grounds.sites.len() < before;
}

/// A sheet on the ground.
#[derive(Component)]
struct Spread {
    canvas: Canvas,
    reach: Rect,
    pose: Pose,
    /// [`Spread::look_of`] the ground it was made for.
    look: u64,
}

/// It comes up slowly, for this long already.
#[derive(Component)]
struct FadesIn(f32);

/// Lays the pictures that are done over the terrain.
#[allow(clippy::too_many_arguments)]
fn spread_sheets(
    mut commands: Commands,
    sim: Option<Res<SimResource>>,
    surface: Option<Res<MapSurface>>,
    terrain: Query<&Mesh3d, With<TerrainSurface>>,
    mut grounds: ResMut<Grounds>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let grounds = &mut *grounds;
    for yard in grounds.yards.values_mut() {
        let Yard::Painting(task) = yard else { continue };
        let Some(done) = block_on(poll_once(task)) else { continue };
        let done = done.unwrap_or(Painted { pieces: Vec::new(), sheets: Vec::new() });
        let sheets = done.sheets.into_iter().map(|(canvas, reach, strips, colours, bumps)| Sheet {
            canvas,
            reach,
            strips,
            colours: images.add(colours),
            bumps: bumps.map(|b| images.add(b)),
        });
        *yard = Yard::Done(Arc::new(done.pieces), sheets.collect());
    }
    let (Some(sim), Some(ground)) = (sim, terrain.iter().last()) else { return };
    for site in grounds.sites.iter_mut().filter(|s| s.sheets.is_none()) {
        let Some(Yard::Done(_, sheets)) = grounds.yards.get(&site.key) else { continue };
        grounds.changed = true;
        let mut spread = Vec::new();
        for sheet in sheets {
            let Some(ground) = meshes.get(&ground.0) else { continue };
            let mut lies = Spread { canvas: sheet.canvas, reach: sheet.reach, pose: site.order.pose, look: 0 };
            lies.look = lies.look_of(ground);
            let Some(mesh) = lies.mesh(ground, Some(sim.world.map()), surface.as_deref()) else { continue };
            let base = if sheet.strips { terrain::STAMP_STRIPS_DEPTH_BIAS } else { terrain::STAMP_SPLATS_DEPTH_BIAS };
            grounds.laid += 1;
            let material = StandardMaterial {
                base_color: Color::WHITE.with_alpha(0.0),
                ..terrain::overlay_material(sheet.colours.clone(), sheet.bumps.clone(), base + 0.001 * (grounds.laid % 500) as f32)
            };
            let entity = commands.spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(materials.add(material)),
                Transform::IDENTITY,
                NotShadowCaster,
                crate::ground_sheets::LiesOnGround,
                MapScopedEntity,
                lies,
                FadesIn(0.0),
            ));
            spread.push(entity.id());
        }
        site.sheets = Some(spread);
    }
}

fn fade_in(
    mut commands: Commands,
    time: BattleTime,
    mut sheets: Query<(Entity, &MeshMaterial3d<StandardMaterial>, &mut FadesIn)>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (entity, material, mut since) in &mut sheets {
        since.0 += time.frame_secs(0.25);
        let shown = (since.0 / FADE_IN_S).min(1.0);
        if let Some(mut material) = materials.get_mut(&material.0) {
            material.base_color.set_alpha(shown);
        }
        if shown >= 1.0 {
            commands.entity(entity).remove::<FadesIn>();
        }
    }
}

/// Shells dig into the terrain: the sheets there go down with it, and burn.
fn sink_sheets(
    mut commands: Commands,
    sim: Option<Res<SimResource>>,
    surface: Option<Res<MapSurface>>,
    terrain: Query<&Mesh3d, With<TerrainSurface>>,
    mut changes: MessageReader<AssetEvent<Mesh>>,
    mut sheets: Query<(Entity, &Mesh3d, &mut Spread)>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Some(ground) = terrain.iter().last() else { return };
    let dug = changes.read().filter(|e| e.is_modified(&ground.0)).count() > 0;
    if !dug {
        return;
    }
    let map = sim.as_ref().map(|s| s.world.map());
    for (entity, mesh, mut spread) in &mut sheets {
        let Some(terrain) = meshes.get(&ground.0) else { return };
        let look = spread.look_of(terrain);
        if look == spread.look {
            continue;
        }
        spread.look = look;
        if let Some(now) = spread.mesh(terrain, map, surface.as_deref()) {
            crate::engine_helpers::put(&mut meshes, &mesh.0, now);
            // Its bounds are worked out again.
            commands.entity(entity).remove::<Aabb>();
        }
    }
}

impl Spread {
    /// The cells of the terrain that may show any of the sheet: along x, and along z.
    fn cells(&self, grid: &TerrainMeshGrid) -> [RangeInclusive<usize>; 2] {
        let ground = turned_rect(self.reach, self.pose);
        let cells = |from: f32, lo: f32, hi: f32, step: f32, count: usize| {
            let cell = |v: f32| ((v - from) / step).floor().clamp(0.0, (count - 2) as f32) as usize;
            cell(lo)..=cell(hi)
        };
        [
            cells(grid.x0, ground.min.x, ground.max.x, grid.dx, grid.verts_x),
            cells(grid.z0, ground.min.y, ground.max.y, grid.dz, grid.verts_z),
        ]
    }

    /// A number that changes when the terrain under the sheet does.
    fn look_of(&self, ground: &Mesh) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut look = DefaultHasher::new();
        if let (Some(VertexAttributeValues::Float32x3(positions)), Some(VertexAttributeValues::Float32x4(shades))) =
            (ground.attribute(Mesh::ATTRIBUTE_POSITION), ground.attribute(Mesh::ATTRIBUTE_COLOR))
            && let Some(grid) = TerrainMeshGrid::from_positions(positions)
        {
            let [across, along] = self.cells(&grid);
            for iz in *along.start()..=along.end() + 1 {
                let row = iz * grid.verts_x + across.start()..=iz * grid.verts_x + across.end() + 1;
                for (p, c) in positions[row.clone()].iter().zip(&shades[row]) {
                    [p[1], c[0], c[1], c[2], c[3]].map(f32::to_bits).hash(&mut look);
                }
            }
        }
        look.finish()
    }

    /// The sheet as a skin of the terrain `ground`: the terrain's own triangles, a little over
    /// them, with their shade. `map` and `surface` say where they are under water.
    fn mesh(&self, ground: &Mesh, map: Option<&poz2_map::ScenarioMap>, surface: Option<&MapSurface>) -> Option<Mesh> {
        let VertexAttributeValues::Float32x3(positions) = ground.attribute(Mesh::ATTRIBUTE_POSITION)? else { return None };
        let VertexAttributeValues::Float32x3(normals) = ground.attribute(Mesh::ATTRIBUTE_NORMAL)? else { return None };
        let VertexAttributeValues::Float32x4(shades) = ground.attribute(Mesh::ATTRIBUTE_COLOR)? else { return None };
        let grid = TerrainMeshGrid::from_positions(positions)?;
        let Rect { min, max } = self.reach;
        let [across, along] = self.cells(&grid);
        let mut geom = SurfaceGeom {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            alpha: Vec::new(),
            shade: Vec::new(),
        };
        let own = |v: usize| self.pose.carry(Pose::STAMP, Vec2::new(positions[v][0], positions[v][2]));
        let mut taken: HashMap<usize, u32> = HashMap::new();
        for iz in along {
            for ix in across.clone() {
                let a = iz * grid.verts_x + ix;
                let quad = [a, a + 1, a + grid.verts_x, a + grid.verts_x + 1];
                let lies = quad.map(own);
                let (lo, hi) = (lies.into_iter().reduce(Vec2::min)?, lies.into_iter().reduce(Vec2::max)?);
                if hi.cmple(min).any() || lo.cmpge(max).any() {
                    continue;
                }
                let [a, b, c, d] = quad.map(|v| {
                    *taken.entry(v).or_insert_with(|| {
                        let [x, y, z] = positions[v];
                        geom.positions.push([x, y + SHEET_LIFT_M, z]);
                        // The terrain's shader leans its own normals as much.
                        let lean = Vec3::new(terrain::TERRAIN_MACRO_RELIEF_GAIN, 1.0, terrain::TERRAIN_MACRO_RELIEF_GAIN);
                        geom.normals.push((Vec3::from(normals[v]) * lean).normalize_or(Vec3::Y).into());
                        geom.uvs.push(((own(v) - self.canvas.corner) / self.canvas.size()).into());
                        geom.shade.push(terrain::decode_contact_shade(shades[v]).0);
                        geom.alpha.push(1.0 - BURNT_OFF * (1.0 - shades[v][3]).clamp(0.0, 1.0));
                        geom.positions.len() as u32 - 1
                    })
                });
                geom.indices.extend([a, c, b, c, d, b]);
            }
        }
        if geom.indices.is_empty() {
            return None;
        }
        if let (Some(map), Some(surface)) = (map, surface.and_then(|s| s.classifier.as_ref())) {
            terrain::submerge_overlay_geometry(map, &surface.water, &mut geom);
        }
        // `u` of the picture runs along the stamp's own `+X`.
        let [x, z] = stamp::turned([1.0, 0.0], self.pose.yaw);
        let tangents: Vec<[f32; 4]> = geom
            .normals
            .iter()
            .map(|n| (Vec3::new(x, 0.0, z).reject_from_normalized(Vec3::from(*n)).normalize_or(Vec3::X).extend(1.0)).into())
            .collect();
        let colours: Vec<[f32; 4]> = geom.shade.iter().zip(&geom.alpha).map(|(s, a)| [*s, *s, *s, *a]).collect();
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, geom.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, geom.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, geom.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colours);
        mesh.insert_indices(Indices::U32(geom.indices));
        Some(mesh)
    }
}

/// Has the ground painted that the feet of the structures wear.
fn paint_patches(
    sim: Option<Res<SimResource>>,
    lib: Option<Res<UnitRenderLibrary>>,
    skirts: Res<SkirtMeshes>,
    mut grounds: ResMut<Grounds>,
    mut patches: ResMut<PaintPatches>,
    mut images: ResMut<Assets<Image>>,
    upload: TextureUpload,
) {
    let grounds = &mut *grounds;
    for patch in &mut grounds.patches {
        let Some(done) = patch.painting.as_mut().and_then(|task| block_on(poll_once(task))) else { continue };
        patch.painting = None;
        let new = done.map(|(canvas, image)| {
            patches.add(PaintPatch { corner: canvas.corner, size: canvas.size(), image: images.add(image) })
        });
        if let Some(old) = std::mem::replace(&mut patch.worn, new) {
            patches.remove(old);
        }
    }
    let (true, Some(sim), Some(lib), Some(shelf)) = (grounds.changed, sim, lib, grounds.shelf.clone()) else { return };
    grounds.changed = false;

    // Where the paint of each site lies, in the order it was laid.
    let laid: Vec<(Of, Arc<Vec<Piece>>, Pose, Rect)> = grounds
        .sites
        .iter()
        .filter(|s| s.sheets.is_some())
        .filter_map(|s| {
            let Some(Yard::Done(pieces, sheets)) = grounds.yards.get(&s.key) else { return None };
            let reach = sheets.iter().fold(Rect::EMPTY, |all, s| all.union(s.reach));
            (!reach.is_empty()).then(|| (s.of, pieces.clone(), s.order.pose, turned_rect(reach, s.order.pose)))
        })
        .collect();
    // The ground of every structure that has a foot; one that stands in the yard of another
    // needs none of its own.
    let has_skirt = |art: UnitArtKind| lib.parts.get(&art).is_some_and(|parts| parts.iter().any(|(m, _)| skirts.0.contains_key(&m.id())));
    let mut wanted: Vec<(Of, Rect)> = structures(Known::of(&sim), &lib)
        .into_iter()
        .filter(|s| has_skirt(s.art))
        .map(|s| {
            let (lo, hi) = lib.bounds.get(&s.art).copied().unwrap_or_default();
            let far = lo.abs().max(hi.abs());
            let own = Rect::from_center_half_size(s.pose.at, Vec2::splat(far.x.hypot(far.z)));
            (s.of, laid.iter().filter(|l| l.0 == s.of).fold(own, |all, l| all.union(l.3)))
        })
        .collect();
    wanted.sort_by(|a, b| b.1.size().element_product().total_cmp(&a.1.size().element_product()));
    let mut patched: Vec<(Of, Rect)> = Vec::new();
    for (of, ground) in wanted {
        if !patched.iter().any(|p| p.1.contains(ground.min) && p.1.contains(ground.max)) {
            patched.push((of, ground));
        }
    }

    grounds.patches.retain(|p| {
        let stays = patched.iter().any(|w| w.0 == p.of && w.1 == p.ground);
        if let (false, Some(worn)) = (stays, p.worn) {
            patches.remove(worn);
        }
        stays
    });
    for (of, ground) in patched {
        let here: Vec<_> = laid.iter().filter(|l| !l.3.intersect(ground).is_empty()).cloned().collect();
        let sites: Vec<Of> = here.iter().map(|l| l.0).collect();
        let known = grounds.patches.iter().position(|p| p.of == of);
        if known.is_some_and(|i| grounds.patches[i].sites == sites) {
            continue;
        }
        let (map, shelf, per_m, packed) = (grounds.map.clone(), shelf.clone(), grounds.fineness.1, upload.finish(None));
        let painting = AsyncComputeTaskPool::get().spawn(async move {
            let pieces = pieces_on(ground, &map, here.iter().map(|(_, pieces, pose, _)| (pieces.as_slice(), *pose)));
            if pieces.is_empty() {
                return None;
            }
            let canvas = Canvas::over(ground, per_m);
            Some((canvas, packed.finish(picture(canvas, &pieces, &shelf, Finish::Mixed).0, Texels::Alpha(None))))
        });
        let i = known.unwrap_or_else(|| {
            grounds.patches.push(Patch { of, ground, sites: Vec::new(), painting: None, worn: None });
            grounds.patches.len() - 1
        });
        (grounds.patches[i].sites, grounds.patches[i].painting) = (sites, Some(painting));
    }
}

/// Everything painted on `ground`, in the order it is drawn: the map's decals, the splats of
/// every yard, the map's roads, and the strips of every yard.
fn pieces_on<'a>(ground: Rect, map: &[Piece], yards: impl Iterator<Item = (&'a [Piece], Pose)>) -> Vec<Piece> {
    let near = |p: &Piece| !p.bounds().intersect(ground).is_empty();
    let own = map.iter().filter(|p| near(p)).cloned();
    let laid = yards.flat_map(|(pieces, pose)| pieces.iter().map(move |p| p.clone().carried(Pose::STAMP, pose)));
    let (mut splats, roads): (Vec<Piece>, Vec<Piece>) = own.partition(Piece::is_splat);
    let (more, strips): (Vec<Piece>, Vec<Piece>) = laid.filter(near).partition(Piece::is_splat);
    splats.extend(more);
    splats.extend(roads);
    splats.extend(strips);
    splats
}

/// The ground, along the world's axes, that `reach` of a stamp covers when it is laid at
/// `pose`.
fn turned_rect(reach: Rect, pose: Pose) -> Rect {
    let Rect { min, max } = reach;
    [min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)]
        .iter()
        .fold(Rect::EMPTY, |all, c| all.union_point(Pose::STAMP.carry(pose, *c)))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::time::{Duration, Instant};

    use poz2_map::ScenarioMap;
    use poz2_sim::{ArmyStatsDb, MatchSetup};

    use super::*;
    use crate::test_pictures::{Picture, Stage};
    use crate::seated::tests::{bare_earth, real_ground, stand, upload};

    fn retail() -> Option<Arc<Vfs>> {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: Company of Heroes 2 is not installed");
            return None;
        };
        Some(Arc::new(Vfs::mount(&dir, "english").expect("mount")))
    }

    /// The art of `kinds`, in a world of its own.
    fn library(vfs: &Vfs, kinds: &[UnitArtKind]) -> UnitRenderLibrary {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>();
        upload(&mut world, vfs, kinds).0
    }

    /// What stands in the yards of the US Forces and the British.
    const YARDS: [UnitArtKind; 9] = [
        UnitArtKind::UsfBuilding1,
        UnitArtKind::UsfBuilding2,
        UnitArtKind::UsfBuilding3,
        UnitArtKind::UsfTankDepot,
        UnitArtKind::BritishHq,
        UnitArtKind::BritishBuilding1,
        UnitArtKind::BritishBuilding2,
        UnitArtKind::BritishWeaponRackBren,
        UnitArtKind::BritishWeaponRackPiat,
    ];

    fn a_match(vfs: &Vfs, map: &str, factions: [Faction; 2]) -> SimWorld {
        let map = ScenarioMap::load_from_vfs(vfs, map).unwrap_or_else(|e| panic!("{map}: {e}"));
        let setup = MatchSetup { seed: 7, players: vec![(0, factions[0]), (1, factions[1])] };
        SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup)
    }

    /// What the HQ of player `owner` lays, and its stamp.
    fn yard_of(vfs: &Vfs, world: &SimWorld, lib: &UnitRenderLibrary, owner: u8) -> (Order, Stamp) {
        let hq = world.buildings.iter().find(|b| b.owner == owner && b.kind == BuildingKind::Hq).expect("an HQ");
        let drawn = structures(Known::to_all(world), lib).into_iter().find(|s| s.of == Of::Building(hq.id)).unwrap();
        let order = Order::of_building(world, lib, hq, drawn.art, drawn.pose).expect("it lays its yard");
        let bytes = vfs.read(&format!("data/art/stamps/{}.stamp", order.stamp)).expect("the stamp");
        (order, Stamp::parse(&bytes).expect("a stamp"))
    }

    #[test]
    fn m85_every_structure_lays_the_stamp_its_blueprint_names() {
        use UnitArtKind as K;
        let Some(vfs) = retail() else { return };
        let of = [
            (K::SovietHq, "soviet/buildings/base_building/hq/hq"),
            (K::SovietBuilding1, "soviet/buildings/base_building/barracks"),
            (K::SovietBuilding2, "soviet/buildings/base_building/weapon_support_center"),
            (K::SovietMotorPool, "soviet/buildings/base_building/motorpool"),
            (K::SovietTankDepot, "soviet/buildings/base_building/tank_depot"),
            (K::SovietBunker, "soviet/buildings/defensive_structures/machine_gun_nest"),
            (K::GermanHq, "german/buildings/base_building/hq/german_hq"),
            (K::GermanBuilding1, "german/buildings/base_building/bereich_festung"),
            (K::GermanBuilding2, "german/buildings/base_building/dolch_aktionen"),
            (K::GermanMotorPool, "german/buildings/base_building/hintere_panzerwerk"),
            (K::GermanTankDepot, "german/buildings/base_building/schweres_kriegswerk"),
            (K::GermanBunker, "german/buildings/defensive_structure/bunker/bunker"),
            (K::OkwHq, "west_german/buildings/base_building/hq/west_german_hq_mp"),
            (K::FightingPosition, "aef/pm/buildings/defensive_structures/fighting_position/pm_aef_fighting_position_teamweapons"),
            (K::BritishMgPit, "british/buildings/defensive_structures/british_bunker_starting_position_mp"),
            (K::BritishForwardAssembly, "british/buildings/defensive_structures/brit_forward_hq_mp"),
            (K::BritishBofors, "british/buildings/emplacements/brit_bofors_40mm_autocannon_mp"),
            (K::BritishSeventeenPounder, "british/buildings/emplacements/brit_17_pounder_pit_mp"),
            (K::BritishMortarPit, "british/buildings/emplacements/brit_3_inch_mortar_emplacement"),
            (K::BritishSlitTrench, "british/buildings/defensive_structures/slit_trench_mp"),
        ];
        let shelf = Shelf::new(vfs.clone());
        for (art, blueprint) in of {
            let name = stamp_of(art).unwrap_or_else(|| panic!("{art:?} lays nothing"));
            let bytes = vfs.read(&format!("attrib/ebps/races/{blueprint}.rgd")).expect(blueprint);
            let names = bytes.to_ascii_lowercase();
            let wanted = format!("art\\stamps\\{name}.stamp");
            assert!(names.windows(wanted.len()).any(|w| w == wanted.as_bytes()), "{blueprint} does not lay {name}");
            let order = Order::of_art(art, Pose { at: Vec2::ZERO, yaw: 0.0 }).unwrap();
            let painted = paint_yard(&vfs, &shelf, &order, 2.0, texture_pack::Finish::default()).expect("it can be read");
            assert!(painted.pieces.len() >= 8 && painted.sheets.len() == 1, "{name}: {} pieces", painted.pieces.len());
            let (canvas, reach, _, colours, bumps) = &painted.sheets[0];
            let texels = crate::engine_helpers::pixels(colours)[..(canvas.texels.element_product() * 4) as usize].as_chunks::<4>().0;
            let hidden = texels.iter().map(|t| f32::from(t[3]) / 255.0).sum::<f32>() / canvas.per_m.powi(2);
            assert!(hidden > 15.0 && bumps.is_some(), "{name} hides {hidden:.0} m² of the ground");
            assert!(reach.size().max_element() < 24.0, "{name} reaches {:?}", reach.size());
        }
        // What stands in the yard of an army lays nothing of its own.
        for art in YARDS {
            assert_eq!(stamp_of(art), None, "{art:?}");
        }
    }

    /// How much of the ground the paint hides, at any place in the frame of the stamp.
    fn cover(pieces: &[Piece], shelf: &Shelf) -> impl Fn(Vec2) -> f32 + use<> {
        let reach = pieces.iter().fold(Rect::EMPTY, |all, p| all.union(p.bounds()));
        let canvas = Canvas::over(reach.inflate(1.0), 6.0);
        let (image, _) = picture(canvas, pieces, shelf, Finish::Mixed);
        move |p| {
            let at = ((p - canvas.corner) * canvas.per_m).floor();
            if at.cmplt(Vec2::ZERO).any() || at.cmpge(canvas.texels.as_vec2()).any() {
                return 0.0;
            }
            f32::from(crate::engine_helpers::pixels(&image)[(at.y as usize * canvas.texels.x as usize + at.x as usize) * 4 + 3]) / 255.0
        }
    }

    const OWN: Pose = Pose { at: Vec2::ZERO, yaw: 0.0 };

    /// The buildings of a yard: blueprint, floor, and where each stands in the stamp and here.
    fn stands(order: &Order, stamp: &Stamp) -> Vec<(String, Rect, Pose, Pose)> {
        let mut all = Vec::new();
        for g in &order.groups {
            let of_group = |o: &&stamp::StampObject| g.blueprints.contains(&o.blueprint.as_str());
            let there: Vec<(String, Pose)> = stamp
                .objects
                .iter()
                .filter(of_group)
                .map(|o| (o.blueprint.clone(), Pose { at: Vec2::new(o.x, o.z), yaw: o.yaw }))
                .collect();
            assert_eq!(there.len(), g.blueprints.len(), "{:?} are in the stamp", g.blueprints);
            let middle = there.iter().map(|t| t.1.at).sum::<Vec2>() / there.len() as f32;
            for (name, t) in there {
                let here = match (g.here, g.blueprints.len()) {
                    (None, _) => t,
                    (Some(here), 1) => here,
                    // The racks' ground goes along as one piece.
                    (Some(here), _) => Pose { at: middle, yaw: STAMP_YAW }.carry_pose(here, t),
                };
                all.push((name, g.floor, t, here));
            }
        }
        all
    }

    /// This game stands some buildings of a yard a few metres from their place in retail, and
    /// the Company Post the other way round. The ground under and round each of them is worn
    /// in the same places all the same, and duckboards are still the floor of the same
    /// building.
    #[test]
    fn m85_the_ground_round_a_building_is_worn_as_in_retail() {
        let Some(vfs) = retail() else { return };
        let lib = library(&vfs, &YARDS);
        let shelf = Shelf::new(vfs.clone());
        let world = a_match(&vfs, "langres", [Faction::UsForces, Faction::British]);
        for owner in [0, 1] {
            let (order, stamp) = yard_of(&vfs, &world, &lib, owner);
            let stands = stands(&order, &stamp);
            assert_eq!(stands.len(), [4, 5][owner as usize]);
            // Where each stands here is where it is drawn.
            for (name, _, _, here) in &stands {
                let drawn = Pose::STAMP.carry_pose(order.pose, *here);
                let near = |x: f32, z: f32| drawn.at.distance(Vec2::new(x, z)) < 0.6;
                let hq = near(world.buildings[owner as usize].x, world.buildings[owner as usize].z);
                let module = world.base_modules.iter().filter(|m| m.owner == owner).any(|m| {
                    let (x, z, _) = crate::base_module_draw_pose(&world, m);
                    near(x, z)
                });
                assert!(hq || module, "{name}: nothing is drawn at {drawn:?}");
            }
            let theirs = cover(&Piece::of_stamp(&stamp), &shelf);
            let pieces = order.arranged(&stamp);
            let ours = cover(&pieces, &shelf);
            let unmoved = cover(&Order { groups: Vec::new(), ..order.clone() }.arranged(&stamp), &shelf);
            // How far each building is off retail, place by place: as arranged, and with the
            // paint left where the stamp has it.
            let mut off = [0.0; 2];
            for (name, floor, there, here) in &stands {
                let ground = floor.inflate(1.5);
                let steps = (ground.size() * 4.0).as_uvec2();
                let places: Vec<Vec2> = (0..steps.y)
                    .flat_map(|z| (0..steps.x).map(move |x| UVec2::new(x, z).as_vec2() * 0.25))
                    .map(|p| ground.min + p)
                    .collect();
                let apart = |f: &dyn Fn(Vec2) -> f32| {
                    let at = |p: &Vec2| (f(OWN.carry(*here, *p)) - theirs(OWN.carry(*there, *p))).abs();
                    places.iter().map(at).sum::<f32>() / places.len() as f32
                };
                let (now, before) = (apart(&ours), apart(&unmoved));
                println!("{name}: the ground of a place is {now:.2} off, and {before:.2} if it were not moved");
                off[0] += now;
                off[1] += before;
                // Round its walls, half a metre and a metre and a half away.
                for (out, at_most) in [(0.5, 0.21), (1.5, 0.26)] {
                    let round: Vec<Vec2> = (0..72)
                        .map(|i| {
                            let dir = Vec2::from_angle(i as f32 / 72.0 * TAU);
                            let half = floor.half_size() + out;
                            floor.center() + dir * (half.x / dir.x.abs().max(1e-4)).min(half.y / dir.y.abs().max(1e-4))
                        })
                        .collect();
                    let mean = |f: &dyn Fn(Vec2) -> f32, stands: Pose| {
                        round.iter().map(|p| f(OWN.carry(stands, *p))).sum::<f32>() / round.len() as f32
                    };
                    let (want, got) = (mean(&theirs, *there), mean(&ours, *here));
                    println!("{name}, {out} m from its walls: {got:.2} of the ground is hidden, in retail {want:.2}");
                    assert!(got > want - at_most, "{name}, {out} m from its walls: {got:.2}, in retail {want:.2}");
                }
            }
            println!("{}: off by {:.2} in all, and by {:.2} if it were not moved", order.stamp, off[0], off[1]);
            assert!(off[0] < off[1], "{}: {off:?}, moving it does no good", order.stamp);
            // The yard as a whole is worn as much.
            let disc = |i: u32| Vec2::from_angle(i as f32 * 2.399_963) * ((i as f32 + 0.5) / 4000.0).sqrt() * 16.0;
            let mean = |f: &dyn Fn(Vec2) -> f32| (0..4000).map(|i| f(disc(i))).sum::<f32>() / 4000.0;
            let (want, got) = (mean(&theirs), mean(&ours));
            assert!((got - want).abs() < 0.12, "{}: {got:.2} of it is hidden, in retail {want:.2}", order.stamp);

            let mut boards = 0;
            for piece in &pieces {
                let Piece::Strip(t) = piece else { continue };
                if !t.texture.ends_with("trench_boards_02") {
                    continue;
                }
                boards += 1;
                let bends = piece.points();
                let along = bends.windows(2).flat_map(|w| (0..=20).map(move |i| w[0].lerp(w[1], i as f32 / 20.0)));
                let along: Vec<Vec2> = along.collect();
                let inside = |p: &&Vec2| stands.iter().any(|(_, floor, _, here)| floor.inflate(0.5).contains(here.carry(OWN, **p)));
                let inside = along.iter().filter(inside).count() as f32 / along.len() as f32;
                assert!(inside > 0.95, "{:.0} % of a duckboard is in a building", inside * 100.0);
            }
            assert_eq!(boards, [0, 8][owner as usize]);
        }
    }

    /// Two bases laid out alike share their pictures, wherever they stand; another layout has
    /// its own.
    #[test]
    fn m85_equal_yards_share_their_pictures() {
        let group = |at: [f32; 2], yaw: f32| Group {
            blueprints: &["one"],
            floor: Rect::default(),
            here: Some(Pose { at: at.into(), yaw }),
        };
        let order = |at: [f32; 2], yaw: f32| Order {
            stamp: "aefbasestamp",
            pose: Pose { at: Vec2::new(at[0] * 9.0, 40.0), yaw },
            groups: vec![group(at, yaw), Group { here: None, ..group(at, yaw) }],
            all: false,
        };
        let one = order([10.0, 0.0], 0.0);
        assert_eq!(one.key(), order([9.999_998, -1e-6], -1e-6).key());
        assert_eq!(one.key(), order([10.0, 0.0], TAU - 1e-6).key());
        assert_ne!(one.key(), order([-10.0, 0.0], 0.0).key());
        assert_ne!(one.key(), order([10.0, 0.0], 0.1).key());
    }

    /// The systems in a match on Langres, with coarse pictures.
    fn playing(vfs: &Arc<Vfs>, lib: UnitRenderLibrary, factions: [Faction; 2]) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .init_resource::<PaintPatches>()
            // However long the paint takes, a sheet that was just laid is still coming up.
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(Duration::from_micros(10)))
            .add_plugins(GroundStampsPlugin);
        let sim = a_match(vfs, "langres", factions);
        let world = app.world_mut();
        let mesh = terrain::build_terrain_mesh(sim.map(), true);
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        world.spawn((Mesh3d(mesh), TerrainSurface));
        begin(world, vfs, lib, sim, 3.0);
        app
    }

    /// Gives `world` a match, with `per_m` texels to the metre of paint.
    fn begin(world: &mut World, vfs: &Arc<Vfs>, lib: UnitRenderLibrary, sim: SimWorld, per_m: f32) {
        world.resource_mut::<Grounds>().fineness = (per_m, per_m);
        world.insert_resource(SkirtMeshes(lib.skirts.clone()));
        world.insert_resource(lib);
        world.insert_resource(MapSurface::build(sim.map(), None));
        world.insert_resource(VfsResource {
            install_dir: Default::default(),
            locale: "english".into(),
            mounted_mod_ids: Vec::new(),
            vfs: vfs.clone(),
            mod_tuning: Default::default(),
        });
        world.insert_resource(crate::m21_render_clarity_tests::sim_with(sim, crate::FogPov::ObserverAll));
    }

    /// Everything that is laid is painted and spread.
    fn is_dry(app: &App) -> bool {
        let grounds = app.world().resource::<Grounds>();
        grounds.sites.iter().all(|s| s.sheets.is_some())
            && !grounds.changed
            && grounds.patches.iter().all(|p| p.painting.is_none())
    }

    fn settle(app: &mut App) {
        let began = Instant::now();
        app.update();
        while !is_dry(app) {
            assert!(began.elapsed() < Duration::from_secs(90), "the paint does not dry");
            std::thread::sleep(Duration::from_millis(2));
            app.update();
        }
        app.update();
    }

    /// A tick later, with whatever `change` does to the match.
    fn tick(app: &mut App, change: impl FnOnce(&mut SimWorld)) {
        let mut sim = app.world_mut().resource_mut::<SimResource>();
        sim.world.tick += 1;
        change(&mut sim.world);
        settle(app);
    }

    fn sheets(app: &mut App) -> Vec<(Entity, Pose, AssetId<Mesh>, f32)> {
        let world = app.world_mut();
        let mut all = world.query::<(Entity, &Spread, &Mesh3d, &MeshMaterial3d<StandardMaterial>)>();
        let materials = world.resource::<Assets<StandardMaterial>>();
        all.iter(world).map(|(e, s, m, l)| (e, s.pose, m.id(), materials.get(l).unwrap().depth_bias)).collect()
    }

    fn vertices(mesh: &Mesh) -> (&[[f32; 3]], &[[f32; 4]]) {
        match (mesh.attribute(Mesh::ATTRIBUTE_POSITION), mesh.attribute(Mesh::ATTRIBUTE_COLOR)) {
            (Some(VertexAttributeValues::Float32x3(p)), Some(VertexAttributeValues::Float32x4(c))) => (p, c),
            _ => panic!("a sheet has positions and shades"),
        }
    }

    /// Every sheet is the skin of the terrain under it, wherever it is painted, also after
    /// a shell has dug into it.
    #[test]
    fn m85_paint_lies_on_the_ground_and_sinks_into_craters() {
        let Some(vfs) = retail() else { return };
        let mut app = playing(&vfs, library(&vfs, &YARDS), [Faction::UsForces, Faction::British]);
        settle(&mut app);
        let ground = {
            let world = app.world_mut();
            world.query_filtered::<&Mesh3d, With<TerrainSurface>>().single(world).unwrap().0.clone()
        };
        let on_the_ground = |app: &mut App| {
            let world = app.world_mut();
            let mut all = world.query::<(&Spread, &Mesh3d)>();
            let meshes = world.resource::<Assets<Mesh>>();
            let (terrain, _) = vertices(meshes.get(&ground).unwrap());
            let grid = TerrainMeshGrid::from_positions(terrain).unwrap();
            let mut count = 0;
            for (spread, mesh) in all.iter(world) {
                count += 1;
                let mesh = meshes.get(&mesh.0).unwrap();
                assert_eq!(mesh.asset_usage, RenderAssetUsages::RENDER_WORLD, "no copy stays in memory");
                let (positions, _) = vertices(mesh);
                let cell = |x: f32, z: f32| {
                    (((x - grid.x0) / grid.dx + 1e-3).floor() as usize, ((z - grid.z0) / grid.dz + 1e-3).floor() as usize)
                };
                for p in positions {
                    let (x, z) = cell(p[0], p[2]);
                    let on = terrain[z * grid.verts_x + x];
                    let off = [p[0] - on[0], p[1] - on[1] - SHEET_LIFT_M, p[2] - on[2]];
                    assert!(off.iter().all(|v| v.abs() < 1e-3), "{p:?} is not on the terrain at {on:?}");
                }
                // The terrain's own two triangles of a cell, and every cell that is painted.
                let Some(Indices::U32(indices)) = mesh.indices() else { panic!("triangles") };
                let mut cells = HashSet::new();
                for quad in indices.as_chunks::<6>().0 {
                    let at = |i: usize| cell(positions[quad[i] as usize][0], positions[quad[i] as usize][2]);
                    let (x, z) = at(0);
                    assert_eq!([at(1), at(2), at(3), at(4), at(5)], [(x, z + 1), (x + 1, z), (x, z + 1), (x + 1, z + 1), (x + 1, z)]);
                    assert!(cells.insert((x, z)), "twice the same cell");
                }
                for i in 0..60 {
                    for j in 0..60 {
                        let own = spread.reach.min + spread.reach.size() * (Vec2::new(i as f32, j as f32) + 0.5) / 60.0;
                        let p = Pose::STAMP.carry(spread.pose, own);
                        assert!(cells.contains(&cell(p.x, p.y)), "{p} is painted and not covered");
                    }
                }
            }
            count
        };
        // The splats of either yard, the strips of the British one, and a patch under every
        // pillbox of theirs.
        let count = on_the_ground(&mut app);
        assert!(count >= 3, "{count} sheets");
        let laid = sheets(&mut app);
        let mut biases: Vec<f32> = laid.iter().map(|s| s.3).collect();
        biases.sort_by(f32::total_cmp);
        assert!(biases.windows(2).all(|w| w[1] - w[0] > 5e-4), "{biases:?}: none may swap with another");
        assert_eq!(biases.iter().filter(|b| **b as i32 == 2).count(), 1, "{biases:?}: one of strips, over all others");
        assert!(biases.iter().all(|b| (1.4..3.0).contains(b)), "{biases:?}: over the map's own paint, under its water");

        // A shell goes down in the yard of the first player.
        let sites = &app.world().resource::<Grounds>().sites;
        let sheet_of = |stamp: &str| sites.iter().find(|s| s.order.stamp == stamp).unwrap().sheets.as_ref().unwrap()[0];
        let [hit, other] = ["aefbasestamp", "british_base"].map(sheet_of).map(|e| laid.iter().find(|s| s.0 == e).unwrap());
        let at = hit.1.at + Vec2::new(3.0, -2.0);
        app.world_mut().resource_mut::<Messages<AssetEvent<Mesh>>>().clear();
        let crater = terrain::CraterDig { x: at.x, z: at.y, radius: 3.0, depth: 0.8, scorch: 1.0, heavy: false };
        assert!(terrain::dig_terrain_craters(&mut app.world_mut().resource_mut::<Assets<Mesh>>().get_mut(&ground).unwrap(), &[crater]) > 9);
        // The renderer is told of it a frame later, and so are the sheets.
        app.update();
        app.update();
        assert_eq!(on_the_ground(&mut app), count);
        let meshes = app.world().resource::<Assets<Mesh>>();
        let (positions, shades) = vertices(meshes.get(hit.2).unwrap());
        let middle = positions.iter().zip(shades).min_by(|a, b| {
            let from = |p: &[f32; 3]| Vec2::new(p[0], p[2]).distance(at);
            from(a.0).total_cmp(&from(b.0))
        });
        let (_, shade) = middle.unwrap();
        assert!(shade[3] < 0.4, "the paint in the crater is burnt off: {shade:?}");
        let events = app.world().resource::<Messages<AssetEvent<Mesh>>>();
        let redone = |id: AssetId<Mesh>| events.iter_current_update_messages().any(|e| e.is_modified(id)) || {
            let mut reader = events.get_cursor();
            reader.read(events).any(|e| e.is_modified(id))
        };
        assert!(redone(hit.2) && !redone(other.2), "only the sheet that was hit is made anew");
    }

    /// Paint comes with a structure, stays when it is destroyed, goes when it is called off,
    /// and a replay that jumps back shows only what stood there then.
    #[test]
    fn m85_paint_comes_and_goes_with_what_lays_it() {
        use UnitArtKind as K;
        let Some(vfs) = retail() else { return };
        let kinds = [K::SovietHq, K::SovietBuilding1, K::GermanHq, K::GermanBunker];
        let mut app = playing(&vfs, library(&vfs, &kinds), [Faction::Soviet, Faction::Wehrmacht]);
        settle(&mut app);
        let count = |app: &mut App| sheets(app).len();
        let patches = |app: &App| app.world().resource::<Grounds>().patches.iter().filter(|p| p.worn.is_some()).count();
        let bare = count(&mut app);
        assert!(bare >= 2, "each army has its HQ, and bunkers perhaps: {bare}");
        assert_eq!(patches(&app), app.world().resource::<Grounds>().patches.len());
        let before = app.world().resource::<SimResource>().world.clone();
        let hq = before.buildings.iter().find(|b| b.owner == 0 && b.kind == BuildingKind::Hq).unwrap().clone();
        let barracks = |id: u32, x: f32, progress: f32| PlacedBuilding {
            id,
            kind: BuildingKind::Barracks,
            x: hq.x + x,
            z: hq.z + 6.0,
            build_progress: progress,
            ..hq.clone()
        };
        // Two are begun, and both lay their ground at once.
        let with_two = |w: &mut SimWorld| w.buildings.extend([barracks(9_001, 26.0, 0.2), barracks(9_002, -26.0, 0.2)]);
        tick(&mut app, with_two);
        assert_eq!(count(&mut app), bare + 2);
        let grounds = app.world().resource::<Grounds>();
        assert_eq!(grounds.yards.keys().filter(|k| k.starts_with("soviet_bb1")).count(), 1, "one picture for both");
        // It does not come up all at once.
        let shown = |app: &mut App| {
            let world = app.world_mut();
            world.query::<&FadesIn>().iter(world).count()
        };
        assert!(shown(&mut app) >= 2);

        // One is finished and destroyed later, the other is called off.
        tick(&mut app, |w| w.buildings.iter_mut().find(|b| b.id == 9_001).unwrap().build_progress = 1.0);
        tick(&mut app, |w| w.buildings.retain(|b| b.id < 9_000));
        assert_eq!(count(&mut app), bare + 1);
        let left = sheets(&mut app).into_iter().map(|s| s.1.at).any(|at| at.distance(Vec2::new(hq.x + 26.0, hq.z + 6.0)) < 1.0);
        assert!(left, "the ground of the one that stood stays worn");
        // Built again on the same spot it has its ground already.
        tick(&mut app, |w| w.buildings.push(barracks(9_003, 26.0, 0.1)));
        assert_eq!(count(&mut app), bare + 1);

        // A replay goes back to the start: the HQs keep theirs, and are not laid anew.
        let kept: HashSet<Entity> = sheets(&mut app).into_iter().map(|s| s.0).collect();
        app.world_mut().resource_mut::<SimResource>().world = before.clone();
        settle(&mut app);
        let now: HashSet<Entity> = sheets(&mut app).into_iter().map(|s| s.0).collect();
        assert!(now.len() == bare && now.is_subset(&kept));

        // Another map: nothing of the old one is left.
        let world = app.world_mut();
        let old = world.query_filtered::<Entity, With<TerrainSurface>>().single(world).unwrap();
        let mesh = world.get::<Mesh3d>(old).unwrap().clone();
        world.despawn(old);
        world.spawn((mesh, TerrainSurface));
        settle(&mut app);
        let new: HashSet<Entity> = sheets(&mut app).into_iter().map(|s| s.0).collect();
        assert!(new.len() == bare && new.is_disjoint(&now));
    }

    /// Draws the roads and decals of `map`, the way the client does.
    fn draw_overlays(world: &mut World, map: &ScenarioMap, vfs: &Vfs) -> Vec<Entity> {
        use bevy::ecs::system::RunSystemOnce;
        let mut overlays = Some(terrain::load_terrain_overlays(map, vfs));
        let spawn = move |mut commands: Commands,
                          mut meshes: ResMut<Assets<Mesh>>,
                          mut materials: ResMut<Assets<StandardMaterial>>,
                          mut images: ResMut<Assets<Image>>| {
            let overlays = overlays.take().unwrap();
            terrain::spawn_terrain_overlays(&mut commands, overlays, &mut meshes, &mut materials, &mut images)
        };
        world.run_system_once(spawn).unwrap()
    }

    /// How far two pictures are apart: in the middle, and nine times in ten.
    fn apart(a: &Picture, b: &Picture, px: u32) -> (i32, i32) {
        let pixels = (4..px - 4).flat_map(|y| (4..px - 4).map(move |x| (x, y)));
        let mut off: Vec<i32> =
            pixels.map(|(x, y)| (0..3).map(|c| (a.at(x, y)[c] - b.at(x, y)[c]).abs()).max().unwrap()).collect();
        off.sort_unstable();
        (off[off.len() / 2], off[off.len() * 9 / 10])
    }

    /// One sheet shows what its splats show when each is drawn on its own, as those of a map
    /// are, one over the other: the same colours in the same places, and the same light on
    /// their bumps.
    #[test]
    fn m85_one_sheet_looks_like_all_its_splats() {
        const PX: u32 = 512;
        const VIEW_M: f32 = 14.0;
        let Some(vfs) = retail() else { return };
        let Some((mut stage, mut map)) = real_ground(&vfs, "langres", PX, PX, |_| {}) else { return };
        let lib = library(&vfs, &YARDS);
        let sim = a_match(&vfs, "langres", [Faction::UsForces, Faction::British]);
        let (order, stamp) = yard_of(&vfs, &sim, &lib, 0);
        let pieces = order.arranged(&stamp);
        // The busiest place of the yard, a little off the HQ.
        let own = Vec2::new(5.0, -5.0);
        let at = Pose::STAMP.carry(order.pose, own);
        let above = Transform::from_xyz(at.x, 200.0, at.y).looking_at(Vec3::new(at.x, 0.0, at.y), Vec3::NEG_Z);
        stage.look(above, VIEW_M, VIEW_M);
        let bare = stage.shoot();

        let reach = Rect::from_center_half_size(own, Vec2::splat(VIEW_M * 0.75));
        let (colours, bumps) = picture(Canvas::over(reach, 40.0), &pieces, &Shelf::new(vfs.clone()), Finish::Sheet);
        let lies = Spread { canvas: Canvas::over(reach, 40.0), reach, pose: order.pose, look: 0 };
        let world = stage.app.world_mut();
        let ground = world.query_filtered::<&Mesh3d, With<TerrainSurface>>().single(world).unwrap().0.clone();
        let mesh = lies.mesh(world.resource::<Assets<Mesh>>().get(&ground).unwrap(), None, None).unwrap();
        let mut turned = mesh.clone();
        let Some(VertexAttributeValues::Float32x4(tangents)) = turned.attribute_mut(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
        tangents.iter_mut().for_each(|t| t[3] = -t[3]);
        let [mesh, turned] = [mesh, turned].map(|m| world.resource_mut::<Assets<Mesh>>().add(m));
        let mut images = world.resource_mut::<Assets<Image>>();
        let (colours, bumps) = (images.add(colours), bumps.map(|b| images.add(b)));
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(terrain::overlay_material(colours, bumps, 1.4));
        let sheet = world.spawn((Mesh3d(mesh), MeshMaterial3d(material), Transform::IDENTITY)).id();
        let one = stage.shoot();
        // Again with nothing but a low sun from the far edge of the pictures: it shows which way
        // the bumps lean.
        let low_sun = |stage: &mut Stage, low: bool| {
            let far = Vec2::from(stamp::turned([0.0, 1.0], order.pose.yaw));
            let world = stage.app.world_mut();
            world.resource_mut::<GlobalAmbientLight>().brightness = if low { 0.0 } else { 300.0 };
            let sun = world.query_filtered::<Entity, With<DirectionalLight>>().single(world).unwrap();
            let from = if low { Vec3::new(far.x, 0.35, far.y) } else { Vec3::new(140.0, 210.0, 105.0) };
            world.entity_mut(sun).insert(Transform::from_translation(from).looking_at(Vec3::ZERO, Vec3::Y));
        };
        low_sun(&mut stage, true);
        let one_low = stage.shoot();
        stage.app.world_mut().entity_mut(sheet).insert(Mesh3d(turned));
        let wrong_low = stage.shoot();
        stage.app.world_mut().despawn(sheet);
        low_sun(&mut stage, false);

        let seen = Rect::from_center_half_size(at, Vec2::splat(0.5 * VIEW_M));
        map.terrain_splines.clear();
        let mut drawn = 0;
        for piece in pieces.into_iter().map(|p| p.carried(Pose::STAMP, order.pose)) {
            let Piece::Splat(s) = &piece else { continue };
            if piece.bounds().intersect(seen).is_empty() {
                continue;
            }
            map.terrain_decals = vec![poz2_map::TerrainDecal {
                texture_stem: s.texture.clone(),
                x: s.x,
                z: s.z,
                scale_x: s.width,
                scale_z: s.depth,
                rotation_rad: s.turn,
                tint: s.tint,
            }];
            let world = stage.app.world_mut();
            let spawned = draw_overlays(world, &map, &vfs);
            assert_eq!(spawned.len(), 1, "one decal, and no water");
            let material = world.get::<MeshMaterial3d<StandardMaterial>>(spawned[0]).unwrap().0.clone();
            drawn += 1;
            world.resource_mut::<Assets<StandardMaterial>>().get_mut(&material).unwrap().depth_bias = 1.0 + 0.001 * drawn as f32;
        }
        let all = stage.shoot();
        low_sun(&mut stage, true);
        let all_low = stage.shoot();
        let (same, bare) = (apart(&one, &all, PX), apart(&bare, &all, PX));
        println!("{drawn} splats against one sheet: {same:?} of 255 apart; bare ground {bare:?}");
        assert!(drawn >= 10 && same.0 <= 4 && same.1 <= 9, "{drawn} splats, {same:?} apart");
        assert!(bare.0 >= 15, "bare {bare:?}");
        let (same, wrong) = (apart(&one_low, &all_low, PX), apart(&wrong_low, &all_low, PX));
        println!("under a low sun {same:?}, with bumps that lean the wrong way {wrong:?}");
        assert!(same.0 <= 6 && wrong.0 >= 2 * same.0 && wrong.1 >= 2 * same.1, "{same:?}, the wrong way {wrong:?}");
    }

    /// The earth at the foot of a building is the painted ground it stands on, the map's own
    /// roads and decals and the yard over them: drawn with and without the building it has
    /// the same colour there.
    #[test]
    fn m85_the_foot_of_a_building_wears_the_paint_of_its_yard() {
        const PX: u32 = 512;
        const VIEW_M: f32 = 24.0;
        let Some(vfs) = retail() else { return };
        let more = |app: &mut App| {
            app.add_plugins(GroundStampsPlugin);
        };
        let Some((mut stage, map)) = real_ground(&vfs, "langres", PX, PX, more) else { return };
        let (lib, models) = upload(stage.app.world_mut(), &vfs, &YARDS);
        let parts = lib.parts.clone();
        let sim = a_match(&vfs, "langres", [Faction::UsForces, Faction::British]);
        let mut there: Vec<(UnitArtKind, Pose)> =
            structures(Known::to_all(&sim), &lib).into_iter().filter(|s| parts.contains_key(&s.art)).map(|s| (s.art, s.pose)).collect();
        for m in &sim.base_modules {
            let (x, z, yaw) = crate::base_module_draw_pose(&sim, m);
            let art = match m.kind {
                BaseModuleKind::UsfPlatoonPost => UnitArtKind::UsfBuilding3,
                BaseModuleKind::UsfCompanyPost => UnitArtKind::UsfBuilding2,
                _ => continue,
            };
            there.push((art, Pose { at: Vec2::new(x, z), yaw }));
        }
        assert_eq!(there.len(), 4, "{there:?}");
        // A bank is lit by its own slope. Light from everywhere leaves the colours alone.
        let world = stage.app.world_mut();
        let sun = world.query_filtered::<Entity, With<DirectionalLight>>().single(world).unwrap();
        world.despawn(sun);
        world.resource_mut::<GlobalAmbientLight>().brightness = 5_000.0;
        assert!(!draw_overlays(world, &map, &vfs).is_empty(), "the map has roads or decals of its own");
        begin(world, &vfs, lib, sim, 24.0);
        let eye = stage.look(Transform::IDENTITY, VIEW_M, VIEW_M);
        stage.run(|app| {
            let world = app.world_mut();
            let fading = world.query::<&FadesIn>().iter(world).count();
            world.resource::<Grounds>().terrain.is_some() && is_dry(app) && fading == 0
        });
        // How far the picture with the building is off the one without it at its foot.
        let off = |stage: &mut Stage, art: UnitArtKind, pose: Pose| {
            let [x, z] = pose.at.to_array();
            let above = Transform::from_xyz(x, 200.0, z).looking_at(Vec3::new(x, 0.0, z), Vec3::NEG_Z);
            stage.app.world_mut().entity_mut(eye).insert(above);
            let without = stage.shoot();
            let root = stand(stage.app.world_mut(), &parts[&art], &map, [x, z], pose.yaw);
            let with = stage.shoot();
            let place = *stage.app.world().get::<GlobalTransform>(root).unwrap();
            stage.app.world_mut().entity_mut(root).despawn();
            let pixel = |p: Vec3| {
                let at = |d: f32| ((d / VIEW_M + 0.5) * PX as f32) as i32;
                let (px, py) = (at(p.x - x), at(p.z - z));
                ((8..PX as i32 - 8).contains(&px) && (8..PX as i32 - 8).contains(&py)).then_some((px as u32, py as u32))
            };
            let mut off: Vec<i32> = bare_earth(&models[&art], &place, &map)
                .into_iter()
                .filter_map(pixel)
                .map(|(x, y)| (0..3).map(|c| (without.at(x, y)[c] - with.at(x, y)[c]).abs()).max().unwrap())
                .collect();
            off.sort_unstable();
            // Where the ground is high it hides the foot.
            (off.len() > 9).then(|| (off[off.len() / 2], off[off.len() * 9 / 10]))
        };
        let mut seen = Vec::new();
        for (art, pose) in &there {
            let Some((middle, most)) = off(&mut stage, *art, *pose) else { continue };
            println!("{art:?}: off by {middle} and {most} of 255");
            assert!(middle <= 4 && most <= 13, "{art:?}: its foot is {middle} and {most} of 255 off its yard");
            seen.push((*art, *pose));
        }
        assert!(seen.len() >= 2, "only {seen:?} show their feet");
        // The same on a foot that knows only the bare ground.
        let ids: Vec<u32> = stage.app.world().resource::<Grounds>().patches.iter().filter_map(|p| p.worn).collect();
        assert!(!ids.is_empty());
        for id in ids {
            stage.app.world_mut().resource_mut::<PaintPatches>().remove(id);
        }
        let (art, pose) = *seen.last().unwrap();
        let (middle, _) = off(&mut stage, art, pose).unwrap();
        println!("{art:?} without the paint: off by {middle}");
        assert!(middle > 12, "a foot without the paint is {middle} of 255 off");
    }
}
