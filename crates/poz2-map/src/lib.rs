use crate::portable_math::PortableMath;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Mutex, OnceLock};

use byteorder::{LittleEndian, ReadBytesExt};
use poz2_chunky::ChunkyFile;
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum MapError {
    #[error("VFS error: {0}")]
    Vfs(#[from] poz2_vfs::VfsError),
    #[error("Chunky error: {0}")]
    Chunky(#[from] poz2_chunky::ChunkyError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("scenario not found: {0}")]
    NotFound(String),
    #[error("invalid scenario data: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, MapError>;

pub mod atmosphere;
pub mod catalog;
pub mod clumps;
pub mod community_maps;
pub mod cover_table;
pub mod crush;
pub mod decks;
pub mod decks_table;
pub mod holds;
pub mod shots;
pub mod sight;
pub mod large_props;
pub mod painted_ice;
pub mod playable_frame;
pub mod portable_math;
pub mod solids;
pub mod type_cover;
pub mod vehicle_props;
pub mod walls;
pub mod water;
pub use atmosphere::{
    ATMOSPHERE_DATA_VERSION, AtmoAmbientLight, AtmoColour, Atmosphere, GradientStop,
    parse_atmosphere, parse_atmosphere_from_sgb,
};
pub use catalog::{
    AutomatchBracket, MapCatalogEntry, RETAIL_AUTOMATCH_LINEUP, automatch_brackets,
    automatch_lineup, is_automatch_scenario_path, is_official_scenario_path, scan_all_mp_maps,
    scan_official_mp_maps,
};
pub use clumps::{
    CLUMP_COVER_SKIRT_M, dense_clump_footprint, dense_clump_prop, is_dense_tree_clump,
    standing_solid_prop,
};
pub use community_maps::{
    CommunityMap, CommunityMapScan, IssueLevel, MapIssue, MapSpawn, check_map_file,
    community_map_roots, scan_community_maps, user_maps_dir,
};
pub use cover_table::{
    RETAIL_PROP_COVER, RETAIL_PROP_COVER_SIDES, retail_cover_level, retail_cover_sides,
};
pub use crush::{
    CrushTier, HEDGEROW_HP, HEDGEROW_SIMBOX, RETAIL_PROP_CRUSH, crush_profile_for_prop,
    PropDurability, RetailPropRow, hedgerow_footprint, is_heavy_hedgerow, retail_crush_profile,
    retail_prop_durability,
};
pub use decks::{MapDecks, RetailWalkDeck, retail_walk_deck};
pub use painted_ice::{FrozenBasins, PaintedIce};
pub use holds::{CLOSED_HOUSES, RETAIL_HOLDS, is_retail_hold, retail_hold};
pub use shots::{RETAIL_SHOT_BLOCKERS, ShotBlockerBox, retail_shot_blocker};
pub use sight::{
    RETAIL_HOUSES_SEEN_THROUGH, RETAIL_SIGHT_BLOCKERS, house_blocks_sight, retail_sight_blocker,
};
pub use large_props::{RETAIL_LARGE_COVER_PROPS, large_cover_footprint, large_cover_prop};
pub use playable_frame::{PlayableBounds, RETAIL_PLAYABLE_FRAMES, retail_playable_frame};
pub use solids::{RETAIL_SOLID_PROPS, RetailSolidProp, SolidFootprint, retail_solid_prop};
pub use vehicle_props::{
    RETAIL_VEHICLE_PROPS, RetailVehicleProp, VehiclePropGroup, retail_vehicle_prop,
};
pub use walls::{RETAIL_WALL_PROPS, RetailWallProp, retail_wall_prop};
pub use water::{
    DEEP_WATER_DEPTH_M, SHALLOW_WATER_MIN_DEPTH_M, WaterDepthClass, WaterMask, classify_water_depth,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MapPoint {
    pub x: f32,
    pub y: f32,
    pub owner_id: i32,
    pub ebp_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioInfo {
    pub scenario_name: String,
    pub max_players: u32,
    pub playable_width: f32,
    pub playable_height: f32,
    pub points: Vec<MapPoint>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Heightfield {
    pub width: usize,
    pub height: usize,
    pub cell_size: f32,
    pub heights: Vec<f32>,
    pub min_height: f32,
    pub max_height: f32,
}

impl Heightfield {
    /// Sample terrain height at centered world coordinates `(-W/2..W/2, -H/2..H/2)`.
    ///
    /// `heights` is row-major (`heights[z * width + x]`) in engine axes: `x` maps to
    /// world `+X`, row 0 is engine `-Z` (relic `+Z`, the `HFLD` rows reversed on load,
    /// [`relic_rows_to_engine`]), and heights are meters at 1:1. Each cell is two
    /// triangles split along retail's relic `(x0, z0)-(x0+1, z0+1)` diagonal, which
    /// after the row reversal is the engine `(x0, z0+1)-(x0+1, z0)` diagonal: on
    /// Langres, Vilshanka, Hill 331 and Minsk Pocket 82-97 % of placed `.sgb` props
    /// sit within 1 mm of this surface, against 45-87 % for a bilinear blend and
    /// 35-82 % for the other diagonal.
    pub fn sample_world(&self, wx: f32, wz: f32) -> f32 {
        if self.width == 0 || self.height == 0 || self.heights.len() < self.width * self.height {
            return 0.0;
        }
        let total_w = (self.width.saturating_sub(1)) as f32 * self.cell_size;
        let total_h = (self.height.saturating_sub(1)) as f32 * self.cell_size;
        let gx = ((wx + total_w * 0.5) / self.cell_size).clamp(0.0, (self.width - 1) as f32);
        let gz = ((wz + total_h * 0.5) / self.cell_size).clamp(0.0, (self.height - 1) as f32);
        if !gx.is_finite() || !gz.is_finite() {
            return self.heights[0];
        }

        let x0 = (gx.floor() as usize).min(self.width.saturating_sub(2));
        let z0 = (gz.floor() as usize).min(self.height.saturating_sub(2));
        let x1 = (x0 + 1).min(self.width - 1);
        let z1 = (z0 + 1).min(self.height - 1);
        let tx = (gx - x0 as f32).clamp(0.0, 1.0);
        let tz = (gz - z0 as f32).clamp(0.0, 1.0);

        let h00 = self.heights[z0 * self.width + x0];
        let h10 = self.heights[z0 * self.width + x1];
        let h01 = self.heights[z1 * self.width + x0];
        let h11 = self.heights[z1 * self.width + x1];

        // Split along the (x0, z1)-(x1, z0) edge (retail's diagonal, rows reversed).
        if tx + tz <= 1.0 {
            h00 + (h10 - h00) * tx + (h01 - h00) * tz
        } else {
            h11 + (h01 - h11) * (1.0 - tx) + (h10 - h11) * (1.0 - tz)
        }
    }
}

/// Reverse the rows of a row-major relic grid in place, so row 0 is engine `-Z`.
///
/// POZ2 runs retail's left-handed (D3D) map data in right-handed Bevy by one
/// reflection, `z_engine = -z_relic`, applied once where the data enters the engine
/// (M25 blueprint §3). Relic grids (`HFLD`, `IMPS`, `TRTY`, `TCVR`, `TIPA`) store
/// row 0 at relic `-Z`, which is engine `+Z`; reversing the rows keeps every grid
/// row-major from engine `-Z` to `+Z`, so `(x + W/2, z + H/2)` lookups stay valid.
pub fn relic_rows_to_engine<T>(cells: &mut [T], width: usize) {
    if width == 0 {
        return;
    }
    let rows = cells.len() / width;
    for r in 0..rows / 2 {
        let (head, tail) = cells.split_at_mut((rows - 1 - r) * width);
        head[r * width..(r + 1) * width].swap_with_slice(&mut tail[..width]);
    }
}

/// Bring one SGB `ENTI` placement (basis rows and translation, relic left-handed
/// row-vector convention: `world = local · B + pos`) into the engine frame.
///
/// The world is reflected by `S_z = diag(1, 1, -1)` (`z_engine = -z_relic`). Model
/// space is reflected by `S_x = diag(-1, 1, 1)` (`poz2_art` mirrors `.rgm` meshes,
/// skeletons and `.rga` keys across X): that is the same `S_z` mirror composed with
/// a fixed half turn about Y (`S_x = R_y(π) · S_z`), so models keep facing local `+Z`
/// and every `Quat::from_rotation_y(yaw)` / `(sin yaw, cos yaw)` heading convention
/// in the sim and renderer is unchanged. With `local_engine = local_relic · S_x` and
/// `world_engine = world_relic · S_z`:
///
/// `world_engine = local_engine · (S_x · B · S_z) + pos · S_z`
///
/// so `B' = S_x · B · S_z` and `pos' = (x, y, -z)`. Row by row: every row's `z`
/// negates (`· S_z`) and the `x` row negates as a whole (`S_x ·`). `det(B') =
/// det(S_x) · det(B) · det(S_z) = det(B)`, so a proper rotation stays proper, and a
/// placement's local `+Z` (third row) maps to `S_z` of its relic facing.
pub fn relic_entity_to_engine(
    basis_x: [f32; 3],
    basis_y: [f32; 3],
    basis_z: [f32; 3],
    pos: [f32; 3],
) -> ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
    (
        [-basis_x[0], -basis_x[1], basis_x[2]],
        [basis_y[0], basis_y[1], -basis_y[2]],
        [basis_z[0], basis_z[1], -basis_z[2]],
        [pos[0], pos[1], -pos[2]],
    )
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImpassGrid {
    pub width: usize,
    pub height: usize,
    /// Per-cell impassability bitmask over the playable area (`0x00` = passable, non-zero bitmask e.g. `0x3f` = blocked).
    pub cells: Vec<u8>,
}

impl ImpassGrid {
    /// The raw cell under a world point, `None` off the grid.
    pub fn cell_world(&self, wx: f32, wz: f32, playable_w: f32, playable_h: f32) -> Option<u8> {
        let fx = (wx + playable_w * 0.5) / playable_w * self.width as f32;
        let fz = (wz + playable_h * 0.5) / playable_h * self.height as f32;
        if fx < 0.0 || fz < 0.0 || fx >= self.width as f32 || fz >= self.height as f32 {
            return None;
        }
        self.cells
            .get(fz as usize * self.width + fx as usize)
            .copied()
    }

    pub fn is_passable_world(&self, wx: f32, wz: f32, playable_w: f32, playable_h: f32) -> bool {
        let fx = (wx + playable_w * 0.5) / playable_w * self.width as f32;
        let fz = (wz + playable_h * 0.5) / playable_h * self.height as f32;
        if fx < 0.0 || fz < 0.0 || fx >= self.width as f32 || fz >= self.height as f32 {
            return false;
        }
        let ix = fx as usize;
        let iz = fz as usize;
        self.cells[iz * self.width + ix] == 0
    }

    pub fn passable_ratio(&self) -> f32 {
        if self.cells.is_empty() {
            return 0.0;
        }
        let passable = self.cells.iter().filter(|&&b| b == 0).count();
        passable as f32 / self.cells.len() as f32
    }
}

#[derive(Debug, Clone)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    /// Top-to-bottom RGBA8 pixels (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
}

/// One placed retail vehicle prop, from [`ScenarioMap::map_vehicle_props`].
#[derive(Debug, Clone, PartialEq)]
pub struct MapVehicleProp {
    pub entity_id: u32,
    pub ebp_name: String,
    /// Retail model (`data/art/.../*.rgm`) from the blueprint's animator.
    pub rgm: &'static str,
    pub group: VehiclePropGroup,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Heading of the placement's local `+Z` (same convention as entry points).
    pub yaw: f32,
    /// Retail simbox half extents scaled by the placement (m).
    pub half_len: f32,
    pub half_width: f32,
    pub hp: f32,
    /// `0` none, `1` light, `2` heavy.
    pub cover_level: u8,
}

/// The hull of a placed vehicle prop on the ground: the turned box soldiers stand outside
/// of. [`ScenarioMap::map_vehicle_props`] and the cover grid both read it here, so the
/// cover line always lies on the hull the sim keeps soldiers out of.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PlacedHull {
    /// Heading of the placement's local `+Z`, the way the vehicle drives.
    yaw: f32,
    /// Half extent along `yaw` (m).
    half_len: f32,
    /// Half extent across it (m).
    half_width: f32,
}

impl PlacedHull {
    fn of(e: &PlacedEntity, row: &RetailVehicleProp) -> Self {
        let scale = |b: &[f32; 3]| {
            let s = (b[0].powi(2) + b[2].powi(2)).sqrt();
            if s > 0.01 { s } else { 1.0 }
        };
        Self {
            yaw: e.basis_z[0].patan2(e.basis_z[2]),
            half_len: row.half_len * scale(&e.basis_x),
            half_width: row.half_width * scale(&e.basis_z),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlacedEntity {
    pub id: u32,
    pub ebp_name: String,
    /// 3x3 rotation/scale basis rows from SGB `ENTI`.
    pub basis_x: [f32; 3],
    pub basis_y: [f32; 3],
    pub basis_z: [f32; 3],
    /// World `(x, y, z)` translation from SGB `ENTI`.
    pub pos: [f32; 3],
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TerrainPaintLayer {
    pub name: String,
    pub scale_u: f32,
    pub scale_v: f32,
    /// UV rotation in radians. This is the third float of `TIPA/LAYR`.
    pub rotation_rad: f32,
    pub mask_width: usize,
    pub mask_height: usize,
    /// Per-cell 0..255 blend weights covering the full terrain grid.
    pub mask: Vec<u8>,
}

impl TerrainPaintLayer {
    /// Bilinearly sample the 0.0..1.0 paint mask at normalized terrain coordinates `(u, v)` in `[0, 1]`.
    pub fn sample_mask(&self, u: f32, v: f32) -> f32 {
        if self.mask.is_empty() || self.mask_width == 0 || self.mask_height == 0 {
            return 0.0;
        }
        let fx = (u.clamp(0.0, 1.0)) * (self.mask_width - 1) as f32;
        let fz = (v.clamp(0.0, 1.0)) * (self.mask_height - 1) as f32;
        let x0 = fx.floor() as usize;
        let z0 = fz.floor() as usize;
        let x1 = (x0 + 1).min(self.mask_width - 1);
        let z1 = (z0 + 1).min(self.mask_height - 1);
        let tx = fx - x0 as f32;
        let tz = fz - z0 as f32;

        let m00 = self.mask[z0 * self.mask_width + x0] as f32 / 255.0;
        let m10 = self.mask[z0 * self.mask_width + x1] as f32 / 255.0;
        let m01 = self.mask[z1 * self.mask_width + x0] as f32 / 255.0;
        let m11 = self.mask[z1 * self.mask_width + x1] as f32 / 255.0;

        let mx0 = m00 + (m10 - m00) * tx;
        let mx1 = m01 + (m11 - m01) * tx;
        mx0 + (mx1 - mx0) * tz
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TerritoryGrid {
    pub width: usize,
    pub height: usize,
    /// Per-cell sector id (`0` = outside/neutral, `1..=255` = territory sector).
    pub sectors: Vec<u8>,
}

impl TerritoryGrid {
    pub fn sector_at_world(&self, wx: f32, wz: f32, playable_w: f32, playable_h: f32) -> u8 {
        let fx = (wx + playable_w * 0.5) / playable_w * self.width as f32;
        let fz = (wz + playable_h * 0.5) / playable_h * self.height as f32;
        if fx < 0.0 || fz < 0.0 || fx >= self.width as f32 || fz >= self.height as f32 {
            return 0;
        }
        self.sectors[fz as usize * self.width + fx as usize]
    }

    /// Return decimated border segments `((x0, z0), (x1, z1), sector_a, sector_b)` between adjacent sectors.
    #[allow(
        clippy::type_complexity,
        reason = "tuple result, destructured at its few call sites"
    )]
    pub fn border_segments(
        &self,
        playable_w: f32,
        playable_h: f32,
    ) -> Vec<((f32, f32), (f32, f32), u8, u8)> {
        let mut segs = Vec::new();
        if self.width < 2 || self.height < 2 {
            return segs;
        }
        let cw = playable_w / self.width as f32;
        let ch = playable_h / self.height as f32;
        let step = 2; // 4m dashes — reads just like CoH2's dashed territory lines!
        for z in (0..self.height).step_by(step) {
            for x in (0..self.width).step_by(step) {
                let s = self.sectors[z * self.width + x];
                if x + step < self.width {
                    let sr = self.sectors[z * self.width + (x + step)];
                    if s != sr && (s != 0 || sr != 0) {
                        let wx = -playable_w * 0.5 + (x + step / 2) as f32 * cw;
                        let wz0 = -playable_h * 0.5 + z as f32 * ch;
                        let wz1 = wz0 + ch * 1.4;
                        segs.push(((wx, wz0), (wx, wz1), s, sr));
                    }
                }
                if z + step < self.height {
                    let sd = self.sectors[(z + step) * self.width + x];
                    if s != sd && (s != 0 || sd != 0) {
                        let wx0 = -playable_w * 0.5 + x as f32 * cw;
                        let wx1 = wx0 + cw * 1.4;
                        let wz = -playable_h * 0.5 + (z + step / 2) as f32 * ch;
                        segs.push(((wx0, wz), (wx1, wz), s, sd));
                    }
                }
            }
        }
        segs
    }

    /// Build undirected adjacency list of neighboring non-zero territory sectors for supply-cutoff BFS.
    pub fn adjacency(&self) -> std::collections::BTreeMap<u8, Vec<u8>> {
        let mut adj: std::collections::BTreeMap<u8, std::collections::BTreeSet<u8>> =
            std::collections::BTreeMap::new();
        for z in 0..self.height {
            for x in 0..self.width {
                let s = self.sectors[z * self.width + x];
                if s == 0 {
                    continue;
                }
                adj.entry(s).or_default();
                if x + 1 < self.width {
                    let sr = self.sectors[z * self.width + x + 1];
                    if sr != 0 && sr != s {
                        adj.entry(s).or_default().insert(sr);
                        adj.entry(sr).or_default().insert(s);
                    }
                }
                if z + 1 < self.height {
                    let sd = self.sectors[(z + 1) * self.width + x];
                    if sd != 0 && sd != s {
                        adj.entry(s).or_default().insert(sd);
                        adj.entry(sd).or_default().insert(s);
                    }
                }
            }
        }
        adj.into_iter()
            .map(|(k, v)| (k, v.into_iter().collect()))
            .collect()
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CoverObject {
    pub entity_id: u32,
    pub destructible: bool,
    pub x: f32,
    pub z: f32,
    /// Unit tangent along the cover line (e.g. along a fence, hedge, or cottage wall).
    pub tangent_x: f32,
    pub tangent_z: f32,
    /// Unit normal perpendicular to the cover line.
    pub normal_x: f32,
    pub normal_z: f32,
    pub half_len: f32,
    pub half_depth: f32,
    /// `1` = Light cover, `2` = Heavy cover.
    pub level: u8,
    /// Lightest vehicle crush class that drives through it (retail `impass_ext`).
    pub crush_tier: CrushTier,
    /// Remaining hitpoints. Blasts and cannon shells wear them down; at 0 the prop breaks.
    pub hp: f32,
    /// Retail `health_ext/hitpoints`; 0 for one that cannot be destroyed.
    pub max_hp: f32,
    /// A hedgerow segment ([`is_heavy_hedgerow`]): infantry cannot walk through it.
    pub blocks_infantry: bool,
    /// Retail `is_cover_directional`: it shelters a man only while it stands between him and
    /// the shooter. Without it the cover is all round.
    #[serde(default = "has_a_side")]
    pub directional: bool,
    /// Retail `is_shoot_through`: a bush or wire fence. A shot that crosses it finds its target
    /// in this cover, wherever the target stands.
    #[serde(default)]
    pub shoot_through: bool,
    /// How far past its box the cover it stamped into [`CoverGrid::cells`] can reach (m).
    #[serde(default)]
    pub halo_m: f32,
}

/// [`CoverObject::directional`] of a prop saved without it.
fn has_a_side() -> bool {
    true
}

impl Default for CoverObject {
    fn default() -> Self {
        Self {
            entity_id: 0,
            destructible: true,
            x: 0.0,
            z: 0.0,
            tangent_x: 1.0,
            tangent_z: 0.0,
            normal_x: 0.0,
            normal_z: 1.0,
            half_len: 1.0,
            half_depth: 0.5,
            level: 1,
            crush_tier: CrushTier::Light,
            hp: 140.0,
            max_hp: 140.0,
            blocks_infantry: false,
            directional: true,
            shoot_through: false,
            halo_m: 0.0,
        }
    }
}

impl CoverObject {
    /// A heavy hedgerow segment (`Heavy` tier and infantry-blocking).
    pub fn is_heavy_hedgerow(&self) -> bool {
        self.blocks_infantry && self.crush_tier == CrushTier::Heavy
    }

    /// Shortest distance from `(wx, wz)` to this object's centre line (m).
    pub fn distance_to_line(&self, wx: f32, wz: f32) -> f32 {
        let dx = wx - self.x;
        let dz = wz - self.z;
        let along =
            (dx * self.tangent_x + dz * self.tangent_z).clamp(-self.half_len, self.half_len);
        let px = self.x + self.tangent_x * along;
        let pz = self.z + self.tangent_z * along;
        ((wx - px).powi(2) + (wz - pz).powi(2)).sqrt()
    }

    /// Distance from `(wx, wz)` to this object's footprint (m), 0 inside it.
    pub fn distance_to_box(&self, wx: f32, wz: f32) -> f32 {
        let (dx, dz) = (wx - self.x, wz - self.z);
        let along = (dx * self.tangent_x + dz * self.tangent_z).abs() - self.half_len;
        let across = (dz * self.tangent_x - dx * self.tangent_z).abs() - self.half_depth;
        let (along, across) = (along.max(0.0), across.max(0.0));
        (along * along + across * across).sqrt()
    }
}

/// Result of [`CoverGrid::wear_objects_near`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CoverDamageReport {
    /// SGB entity ids of props that broke (despawn them).
    pub destroyed: Vec<u32>,
    /// `(entity_id, hp left)` of props that took damage and still stand.
    pub damaged: Vec<(u32, f32)>,
    /// How far from the hit (m) the ground of a broken prop can lie: a long one reaches out
    /// of the blast that broke it.
    pub reach: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct CoverSlot {
    pub x: f32,
    pub z: f32,
    /// `0` = Open, `1` = Light cover, `2` = Heavy cover.
    pub level: u8,
    /// Direction (yaw radians, `dx.atan2(dz)`) looking *over* the cover toward incoming fire.
    /// `None` when in open ground.
    pub cover_facing: Option<f32>,
}

/// [`CoverGrid::cells`] byte: open ground.
pub const COVER_CELL_OPEN: u8 = 0;
/// [`CoverGrid::cells`] byte: Light (yellow) cover.
pub const COVER_CELL_LIGHT: u8 = 1;
/// [`CoverGrid::cells`] byte: Heavy (green) cover.
pub const COVER_CELL_HEAVY: u8 = 2;
/// [`CoverGrid::cells`] byte: Negative (red) cover, open road surface. Retail
/// `tp_negative`: received accuracy and damage x1.25, suppression x1.5.
///
/// [`CoverGrid::cover_at_world`] reports these cells as `0` (open) so callers that
/// rank cover by byte value never mistake a road for better-than-heavy cover; ask
/// [`CoverGrid::cover_cell_at_world`] or [`CoverGrid::is_negative_cover_at_world`].
pub const COVER_CELL_NEGATIVE: u8 = 3;

/// Fraction of a road ribbon's authored width that counts as road surface. Retail
/// ribbons feather their outer edges into the ground texture.
pub const ROAD_NEGATIVE_COVER_WIDTH_FRAC: f32 = 0.8;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CoverGrid {
    pub width: usize,
    pub height: usize,
    /// `0` = Open, `1` = Light cover, `2` = Heavy cover, `3` = Negative cover
    /// ([`COVER_CELL_NEGATIVE`], open road surface).
    pub cells: Vec<u8>,
    /// Oriented cover objects (fences, hedges, walls, cottages, vehicles) for true directional cover snapping.
    pub objects: Vec<CoverObject>,
}

impl CoverGrid {
    /// Destroy all destructible cover objects within `radius_m` of `(wx, wz)`, clearing their grid cells
    /// and returning their SGB `entity_id`s so the 3D renderer can despawn them immediately.
    pub fn destroy_objects_near(
        &mut self,
        wx: f32,
        wz: f32,
        radius_m: f32,
        playable_w: f32,
        playable_h: f32,
    ) -> Vec<u32> {
        let r2 = radius_m * radius_m;
        self.remove_objects_where(playable_w, playable_h, |obj| {
            (obj.x - wx).powi(2) + (obj.z - wz).powi(2) <= r2
        })
    }

    /// Clear the cover halo of each removed prop at `(x, z, radius)`.
    fn clear_cells_around(
        &mut self,
        centers: &[(f32, f32, f32)],
        playable_w: f32,
        playable_h: f32,
    ) {
        if self.width == 0 || self.height == 0 {
            return;
        }
        for &(ox, oz, clear_r) in centers {
            let cx = (ox + playable_w * 0.5) / playable_w * self.width as f32;
            let cz = (oz + playable_h * 0.5) / playable_h * self.height as f32;
            let rc = (clear_r / (playable_w / self.width as f32)).ceil() as isize;
            let icx = cx.round() as isize;
            let icz = cz.round() as isize;
            for dz in -rc..=rc {
                let nz = icz + dz;
                if nz < 0 || nz >= self.height as isize {
                    continue;
                }
                for dx in -rc..=rc {
                    let nx = icx + dx;
                    if nx < 0 || nx >= self.width as isize {
                        continue;
                    }
                    self.cells[nz as usize * self.width + nx as usize] = 0;
                }
            }
        }
    }

    /// Remove the props selected by `pick`, clearing their halos; returns their ids.
    fn remove_objects_where(
        &mut self,
        playable_w: f32,
        playable_h: f32,
        mut pick: impl FnMut(&CoverObject) -> bool,
    ) -> Vec<u32> {
        let mut destroyed = Vec::new();
        let mut cleared = Vec::new();
        self.objects.retain(|obj| {
            if obj.destructible && pick(obj) {
                destroyed.push(obj.entity_id);
                cleared.push((obj.x, obj.z, obj.half_len.max(obj.half_depth) + 1.5));
                false
            } else {
                true
            }
        });
        self.clear_cells_around(&cleared, playable_w, playable_h);
        destroyed
    }

    /// A vehicle of crush class `crusher` rolls over `(wx, wz)`: destroy the props within
    /// `radius_m` of their centre line that give way under it ([`CrushTier::crushed_by`]).
    /// Heavier props stay standing.
    pub fn crush_objects_near(
        &mut self,
        wx: f32,
        wz: f32,
        radius_m: f32,
        crusher: CrushTier,
        playable_w: f32,
        playable_h: f32,
    ) -> Vec<u32> {
        self.remove_objects_where(playable_w, playable_h, |obj| {
            obj.crush_tier.crushed_by(crusher) && obj.distance_to_line(wx, wz) <= radius_m
        })
    }

    /// Every destructible prop whose box is within `radius_m` of `(wx, wz)` loses the
    /// hitpoints `damage(prop, gap in metres)` answers, whatever its crush tier, and breaks
    /// at 0. A prop with no `max_hp` is invincible in retail and never breaks.
    pub fn wear_objects_near(
        &mut self,
        wx: f32,
        wz: f32,
        radius_m: f32,
        playable_w: f32,
        playable_h: f32,
        mut damage: impl FnMut(&CoverObject, f32) -> f32,
    ) -> CoverDamageReport {
        let mut report = CoverDamageReport::default();
        for obj in &mut self.objects {
            if !obj.destructible || obj.max_hp <= 0.0 {
                continue;
            }
            let gap = obj.distance_to_box(wx, wz);
            if gap > radius_m {
                continue;
            }
            let dealt = damage(obj, gap);
            if dealt <= 0.0 {
                continue;
            }
            obj.hp = (obj.hp - dealt).max(0.0);
            if obj.hp > 0.0 {
                report.damaged.push((obj.entity_id, obj.hp));
            } else {
                let far = gap + 2.0 * (obj.half_len + obj.half_depth);
                report.reach = report.reach.max(far);
            }
        }
        report.destroyed = self.remove_objects_where(playable_w, playable_h, |obj| {
            obj.max_hp > 0.0 && obj.hp <= 0.0
        });
        report
    }

    /// [`Self::wear_objects_near`] with the same `damage` for every prop in reach.
    pub fn damage_objects_near(
        &mut self,
        wx: f32,
        wz: f32,
        radius_m: f32,
        damage: f32,
        playable_w: f32,
        playable_h: f32,
    ) -> CoverDamageReport {
        self.wear_objects_near(wx, wz, radius_m, playable_w, playable_h, |_, _| damage)
    }

    /// A demolition or satchel charge goes off at `(wx, wz)`: every destructible prop whose
    /// centre line is within `radius_m` is blown apart, hedgerows included.
    pub fn breach_objects_near(
        &mut self,
        wx: f32,
        wz: f32,
        radius_m: f32,
        playable_w: f32,
        playable_h: f32,
    ) -> Vec<u32> {
        self.remove_objects_where(playable_w, playable_h, |obj| {
            obj.max_hp > 0.0 && obj.distance_to_line(wx, wz) <= radius_m
        })
    }

    /// Positive cover at `(wx, wz)`: `0` open, `1` Light, `2` Heavy. Negative (road)
    /// cells read as `0`; see [`Self::cover_cell_at_world`].
    pub fn cover_at_world(&self, wx: f32, wz: f32, playable_w: f32, playable_h: f32) -> u8 {
        match self.cover_cell_at_world(wx, wz, playable_w, playable_h) {
            COVER_CELL_NEGATIVE => COVER_CELL_OPEN,
            c => c,
        }
    }

    /// Raw cell byte at `(wx, wz)`, [`COVER_CELL_NEGATIVE`] included. `0` off the grid.
    pub fn cover_cell_at_world(&self, wx: f32, wz: f32, playable_w: f32, playable_h: f32) -> u8 {
        self.cell_index_at_world(wx, wz, playable_w, playable_h)
            .and_then(|i| self.cells.get(i).copied())
            .unwrap_or(COVER_CELL_OPEN)
    }

    /// `(wx, wz)` stands on open road surface (Negative cover).
    pub fn is_negative_cover_at_world(
        &self,
        wx: f32,
        wz: f32,
        playable_w: f32,
        playable_h: f32,
    ) -> bool {
        self.cover_cell_at_world(wx, wz, playable_w, playable_h) == COVER_CELL_NEGATIVE
    }

    /// Index into [`Self::cells`] of the cell holding `(wx, wz)`.
    pub fn cell_index_at_world(
        &self,
        wx: f32,
        wz: f32,
        playable_w: f32,
        playable_h: f32,
    ) -> Option<usize> {
        if self.width == 0 || self.height == 0 || playable_w <= 0.0 || playable_h <= 0.0 {
            return None;
        }
        let fx = (wx + playable_w * 0.5) / playable_w * self.width as f32;
        let fz = (wz + playable_h * 0.5) / playable_h * self.height as f32;
        if !(fx >= 0.0 && fz >= 0.0 && fx < self.width as f32 && fz < self.height as f32) {
            return None;
        }
        Some(fz as usize * self.width + fx as usize)
    }

    /// World centre of cell `(gx, gz)`.
    fn cell_center_world(
        &self,
        gx: usize,
        gz: usize,
        playable_w: f32,
        playable_h: f32,
    ) -> (f32, f32) {
        (
            (gx as f32 + 0.5) / self.width as f32 * playable_w - playable_w * 0.5,
            (gz as f32 + 0.5) / self.height as f32 * playable_h - playable_h * 0.5,
        )
    }

    /// Stamp Negative cover along every open-road ribbon in `splines`
    /// ([`is_negative_cover_road_stem`]). Only open cells change: sandbags, walls,
    /// crates and craters on or beside a road keep their Light or Heavy cover.
    /// Returns the number of cells stamped.
    pub fn stamp_negative_road_cover(
        &mut self,
        splines: &[TerrainSpline],
        playable_w: f32,
        playable_h: f32,
    ) -> usize {
        if self.width == 0 || self.height == 0 || playable_w <= 0.0 || playable_h <= 0.0 {
            return 0;
        }
        if self.cells.len() < self.width * self.height {
            return 0;
        }
        let cell_w = playable_w / self.width as f32;
        let cell_h = playable_h / self.height as f32;
        // A narrow lane still marks the cells its centre line crosses.
        let min_half = cell_w.max(cell_h) * std::f32::consts::FRAC_1_SQRT_2 + 1e-3;
        let mut stamped = 0usize;
        for spline in splines {
            if !is_negative_cover_road_stem(&spline.texture_stem) {
                continue;
            }
            for seg in spline.points.windows(2) {
                let (a, b) = (&seg[0], &seg[1]);
                let ha = (a.width * 0.5 * ROAD_NEGATIVE_COVER_WIDTH_FRAC).max(min_half);
                let hb = (b.width * 0.5 * ROAD_NEGATIVE_COVER_WIDTH_FRAC).max(min_half);
                let reach = ha.max(hb);
                if reach <= 0.0 {
                    continue;
                }
                let (min_x, max_x) = (a.x.min(b.x) - reach, a.x.max(b.x) + reach);
                let (min_z, max_z) = (a.z.min(b.z) - reach, a.z.max(b.z) + reach);
                let gx0 = (((min_x + playable_w * 0.5) / cell_w).floor().max(0.0)) as usize;
                let gz0 = (((min_z + playable_h * 0.5) / cell_h).floor().max(0.0)) as usize;
                let gx1f = ((max_x + playable_w * 0.5) / cell_w).floor();
                let gz1f = ((max_z + playable_h * 0.5) / cell_h).floor();
                if gx1f < 0.0 || gz1f < 0.0 {
                    continue;
                }
                let gx1 = (gx1f as usize).min(self.width - 1);
                let gz1 = (gz1f as usize).min(self.height - 1);
                if gx0 > gx1 || gz0 > gz1 {
                    continue;
                }
                let (dx, dz) = (b.x - a.x, b.z - a.z);
                let len2 = dx * dx + dz * dz;
                for gz in gz0..=gz1 {
                    for gx in gx0..=gx1 {
                        let idx = gz * self.width + gx;
                        if self.cells[idx] != COVER_CELL_OPEN {
                            continue;
                        }
                        let (px, pz) = self.cell_center_world(gx, gz, playable_w, playable_h);
                        let t = if len2 > 1e-6 {
                            (((px - a.x) * dx + (pz - a.z) * dz) / len2).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let half = ha + (hb - ha) * t;
                        let (qx, qz) = (a.x + dx * t, a.z + dz * t);
                        if (px - qx).powi(2) + (pz - qz).powi(2) <= half * half {
                            self.cells[idx] = COVER_CELL_NEGATIVE;
                            stamped += 1;
                        }
                    }
                }
            }
        }
        stamped
    }

    /// Stamp Negative cover where a road-surface paint layer
    /// ([`is_negative_cover_layer_name`]) dominates (mask >= 0.5). Only open cells
    /// change. `full_w`/`full_h` are the heightfield extents the masks cover.
    pub fn stamp_negative_layer_cover(
        &mut self,
        layers: &[TerrainPaintLayer],
        playable_w: f32,
        playable_h: f32,
        full_w: f32,
        full_h: f32,
    ) -> usize {
        if self.width == 0 || self.height == 0 || self.cells.len() < self.width * self.height {
            return 0;
        }
        let road_layers: Vec<&TerrainPaintLayer> = layers
            .iter()
            .filter(|l| is_negative_cover_layer_name(&l.name) && !l.mask.is_empty())
            .collect();
        if road_layers.is_empty() {
            return 0;
        }
        let axis = |w: f32, full: f32| {
            if full > 1.0 {
                ((w + full * 0.5) / full).clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        let mut stamped = 0usize;
        for gz in 0..self.height {
            for gx in 0..self.width {
                let idx = gz * self.width + gx;
                if self.cells[idx] != COVER_CELL_OPEN {
                    continue;
                }
                let (px, pz) = self.cell_center_world(gx, gz, playable_w, playable_h);
                let (u, v) = (axis(px, full_w), axis(pz, full_h));
                if road_layers.iter().any(|l| l.sample_mask(u, v) >= 0.5) {
                    self.cells[idx] = COVER_CELL_NEGATIVE;
                    stamped += 1;
                }
            }
        }
        stamped
    }

    /// Number of Negative (open road) cells.
    pub fn negative_cell_count(&self) -> usize {
        self.cells
            .iter()
            .filter(|&&c| c == COVER_CELL_NEGATIVE)
            .count()
    }

    /// Compute true CoH2 directional cover-conforming soldier positions around `(cx, cz)`.
    ///
    /// - If near a directional cover object (fence, wall, hedge, cottage, truck), all `count` dots
    ///   form a tight line strictly on **the side of the cover the cursor (or RMB-drag) is on**,
    ///   facing *over* the cover obstacle.
    /// - Otherwise falls back to a clean tactical formation facing `yaw`.
    #[allow(
        clippy::too_many_arguments,
        reason = "flat helper: bundling its inputs into a struct would only move the list"
    )]
    pub fn compute_formation(
        &self,
        cx: f32,
        cz: f32,
        yaw: f32,
        has_explicit_facing: bool,
        count: usize,
        playable_w: f32,
        playable_h: f32,
    ) -> Vec<CoverSlot> {
        let count = count.clamp(1, 6);

        // 1. Find the closest oriented cover object within 6.0m of the cursor
        let mut best_obj: Option<(&CoverObject, f32, f32, f32)> = None;
        for obj in &self.objects {
            let dx = cx - obj.x;
            let dz = cz - obj.z;
            let along = dx * obj.tangent_x + dz * obj.tangent_z;
            let side = dx * obj.normal_x + dz * obj.normal_z;
            let clamped_along = along.clamp(-obj.half_len, obj.half_len);
            let dist_along = (along - clamped_along).abs();
            let dist_side = (side.abs() - obj.half_depth).max(0.0);
            let dist = (dist_along * dist_along + dist_side * dist_side).sqrt();
            if dist <= 6.0 {
                let score = dist - (obj.level as f32) * 0.6;
                if best_obj.map(|(_, bs, _, _)| score < bs).unwrap_or(true) {
                    best_obj = Some((obj, score, along, side));
                }
            }
        }

        if let Some((obj, _, along, side)) = best_obj {
            // Determine WHICH side of the wall/fence/cottage the squad stands on:
            // - If player dragged an explicit facing vector `F`, stand on the `-F` side looking `+F` over cover!
            // - Otherwise stand strictly on the side of the object where the player's cursor is!
            let side_sign = if has_explicit_facing {
                let fx = yaw.psin();
                let fz = yaw.pcos();
                let dot_n = fx * obj.normal_x + fz * obj.normal_z;
                if dot_n.abs() > 0.25 {
                    if dot_n > 0.0 { -1.0 } else { 1.0 }
                } else if side >= 0.0 {
                    1.0
                } else {
                    -1.0
                }
            } else if side >= 0.0 {
                1.0
            } else {
                -1.0
            };

            // For rectangular cottages/sheds, check if cursor is actually on one of the two end-caps
            // rather than the long sides, and swap tangent/normal if closer to an end face!
            let (tx, tz, nx, nz, half_l, half_d, use_along, use_side_sign) = if obj.half_depth
                >= 1.5
                && (along.abs() - obj.half_len) > (side.abs() - obj.half_depth)
            {
                let end_sign = if along >= 0.0 { 1.0 } else { -1.0 };
                (
                    obj.normal_x,
                    obj.normal_z,
                    obj.tangent_x,
                    obj.tangent_z,
                    obj.half_depth,
                    obj.half_len,
                    side,
                    end_sign,
                )
            } else {
                (
                    obj.tangent_x,
                    obj.tangent_z,
                    obj.normal_x,
                    obj.normal_z,
                    obj.half_len,
                    obj.half_depth,
                    along,
                    side_sign,
                )
            };

            // Cover normal points FROM the player's side OVER the cover toward the far side!
            let look_x = -use_side_sign * nx;
            let look_z = -use_side_sign * nz;
            let cover_yaw = look_x.patan2(look_z);

            let stand_dist = half_d + 1.25;
            let spacing = 1.55f32;
            let center_along = use_along.clamp(-half_l, half_l);

            let mut slots = Vec::with_capacity(count);
            for i in 0..count {
                let offset_along = (i as f32 - (count as f32 - 1.0) * 0.5) * spacing;
                let a = center_along + offset_along;
                // Keep soldiers aligned tightly on the player's chosen side of the cover line
                let sx = obj.x + tx * a + nx * (use_side_sign * stand_dist);
                let sz = obj.z + tz * a + nz * (use_side_sign * stand_dist);
                // If extending beyond a short fence segment, verify whether that soldier still has cover
                let slot_lvl = if a.abs() <= half_l + 2.2 {
                    obj.level
                } else {
                    self.cover_at_world(sx, sz, playable_w, playable_h)
                };
                slots.push(CoverSlot {
                    x: sx,
                    z: sz,
                    level: slot_lvl,
                    cover_facing: if slot_lvl > 0 { Some(cover_yaw) } else { None },
                });
            }
            return slots;
        }

        // 2. Fallback: clean rotated tactical formation in open ground (or terrain crater cover)
        let default_offsets: &[(f32, f32)] = &[
            (0.0, 0.0),
            (-1.8, -1.1),
            (1.8, -1.1),
            (-1.6, 1.4),
            (1.6, 1.4),
            (0.0, 2.2),
        ];
        let sin_y = yaw.psin();
        let cos_y = yaw.pcos();
        let mut slots = Vec::with_capacity(count);
        for &(ox, oz) in default_offsets.iter().take(count) {
            let rx = ox * cos_y + oz * sin_y;
            let rz = -ox * sin_y + oz * cos_y;
            let wx = cx + rx;
            let wz = cz + rz;
            let cov = self.cover_at_world(wx, wz, playable_w, playable_h);
            slots.push(CoverSlot {
                x: wx,
                z: wz,
                level: cov,
                cover_facing: if cov > 0 { Some(yaw) } else { None },
            });
        }
        slots
    }
}

/// One placed ground decal from `RCSP/SPLT` (crater, cobble, puddle, mud, flora).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TerrainDecal {
    /// Splat texture stem, backslashes, no extension.
    pub texture_stem: String,
    pub x: f32,
    pub z: f32,
    pub scale_x: f32,
    pub scale_z: f32,
    pub rotation_rad: f32,
    /// RGBA tint. The last byte is opacity.
    pub tint: [u8; 4],
}

/// One control point of an `RCST` road or dirt-track ribbon.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TerrainSplinePoint {
    /// World X in heightfield space.
    pub x: f32,
    /// World Z in heightfield space.
    pub z: f32,
    /// Ribbon width in meters.
    pub width: f32,
    /// Added to the heightfield sample when the ribbon is projected.
    pub y_offset: f32,
}

/// One water-body sample from `SCEN/MEAD/TRED/H2OE/MARK`.
///
/// `y` is the water plane in meters. A map can have several, at different
/// heights, when a stream and a pond are not the same body.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterMark {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

/// Marks this close in height are one plane. Faymonville's two shores are
/// about 5 m apart and must stay separate.
const WATER_PLANE_SPAN_M: f32 = 0.75;

fn water_mark_table() -> &'static Mutex<HashMap<String, Vec<WaterMark>>> {
    static TABLE: OnceLock<Mutex<HashMap<String, Vec<WaterMark>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with_water_marks<R>(f: impl FnOnce(&mut HashMap<String, Vec<WaterMark>>) -> R) -> R {
    let mut guard = water_mark_table()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    f(&mut guard)
}

fn with_ice_flags<R>(f: impl FnOnce(&mut HashMap<String, bool>) -> R) -> R {
    static TABLE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let mut guard = TABLE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    f(&mut guard)
}

/// `uses_ice = true` in a scenario `.options` sidecar.
fn options_uses_ice(text: &str) -> bool {
    text.lines().any(|raw| {
        raw.split_once('=').is_some_and(|(k, rhs)| {
            k.trim() == "uses_ice"
                && matches!(rhs.trim().trim_end_matches(',').trim(), "true" | "1")
        })
    })
}

/// Milestone 82 (BUG-465): ground (m) a start needs inside the playable rect for its base:
/// the HQ, the British posts against its flanks (17.1 m out), its racks and its yard.
pub const START_BUBBLE_RADIUS_M: f32 = 24.0;

/// Group `starting_position` points into two opposing teams ([`ScenarioMap::team_starting_positions`]).
pub fn team_start_groups(points: &[MapPoint]) -> [Vec<(f32, f32)>; 2] {
    let mut starts: Vec<(i32, usize, f32, f32)> = points
        .iter()
        .enumerate()
        .filter(|(_, p)| p.ebp_name.contains("starting_position"))
        .map(|(i, p)| (p.owner_id, i, p.x, p.y))
        .collect();
    if starts.is_empty() {
        return [Vec::new(), Vec::new()];
    }
    if starts.len() == 1 {
        return [vec![(starts[0].2, starts[0].3)], Vec::new()];
    }
    starts.sort_by_key(|&(owner, idx, _, _)| (owner, idx));
    let half = starts.len() / 2;
    let owner_a: Vec<(f32, f32)> = starts[..half].iter().map(|s| (s.2, s.3)).collect();
    let owner_b: Vec<(f32, f32)> = starts[half..].iter().map(|s| (s.2, s.3)).collect();
    if clean_clusters(&owner_a, &owner_b) {
        return [owner_a, owner_b];
    }
    // Spatial fallback: project on the axis through the farthest pair, split in half.
    let pts: Vec<(f32, f32)> = starts.iter().map(|s| (s.2, s.3)).collect();
    let mut far = (0usize, 1usize, -1.0f32);
    for i in 0..pts.len() {
        for j in (i + 1)..pts.len() {
            let d = (pts[i].0 - pts[j].0).powi(2) + (pts[i].1 - pts[j].1).powi(2);
            if d > far.2 {
                far = (i, j, d);
            }
        }
    }
    let (ax, az) = pts[far.0];
    let (bx, bz) = pts[far.1];
    let (dx, dz) = (bx - ax, bz - az);
    let mut order: Vec<(f32, usize)> = pts
        .iter()
        .enumerate()
        .map(|(i, &(x, z))| ((x - ax) * dx + (z - az) * dz, i))
        .collect();
    order.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    let mut side_a: Vec<usize> = order[..half.max(1)].iter().map(|o| o.1).collect();
    let mut side_b: Vec<usize> = order[half.max(1)..].iter().map(|o| o.1).collect();
    // Keep slot order (owner id) inside each side; the side with the lowest owner is team 0.
    side_a.sort_unstable();
    side_b.sort_unstable();
    if side_b.first() < side_a.first() {
        std::mem::swap(&mut side_a, &mut side_b);
    }
    [
        side_a.into_iter().map(|i| pts[i]).collect(),
        side_b.into_iter().map(|i| pts[i]).collect(),
    ]
}

/// The two groups are separate clusters: every start sits nearer its own group's centroid,
/// and the centroids are further apart than any start is from its own.
fn clean_clusters(a: &[(f32, f32)], b: &[(f32, f32)]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let centroid = |g: &[(f32, f32)]| {
        let n = g.len() as f32;
        (
            g.iter().map(|p| p.0).sum::<f32>() / n,
            g.iter().map(|p| p.1).sum::<f32>() / n,
        )
    };
    let (ca, cb) = (centroid(a), centroid(b));
    let d2 = |p: (f32, f32), c: (f32, f32)| (p.0 - c.0).powi(2) + (p.1 - c.1).powi(2);
    // The two sides stand further apart than either side is wide: interleaved slots (one
    // north row, one south row across both bases) fail and fall back to the spatial split.
    let spread = a
        .iter()
        .map(|&p| d2(p, ca))
        .chain(b.iter().map(|&p| d2(p, cb)))
        .fold(0.0f32, f32::max);
    d2(ca, cb) > spread
        && a.iter().all(|&p| d2(p, ca) < d2(p, cb))
        && b.iter().all(|&p| d2(p, cb) < d2(p, ca))
}

/// Bit of a compiled `WLDI/IMPS` layer-2 cell that marks it impassable (other bits carry
/// further pathfinding flags).
pub const COMPILED_IMPASS_BLOCKED: u8 = 0x01;
/// Bit of a compiled `WLDI/IMPS` cell: nothing on the ground passes (`impass_ext/land`, or
/// impassable terrain). The crush bits below mean something only where this one is set.
pub const COMPILED_IMPASS_LAND: u8 = 0x20;
/// Bits of a compiled `WLDI/IMPS` cell: a light, medium or heavy crusher cannot drive
/// through either (`impass_ext` `light_crush`, `medium_crush`, `heavy_crush`).
pub const COMPILED_IMPASS_LIGHT_CRUSH: u8 = 0x08;
pub const COMPILED_IMPASS_MEDIUM_CRUSH: u8 = 0x04;
pub const COMPILED_IMPASS_HEAVY_CRUSH: u8 = 0x02;

/// Who a cell of the compiled grid's first block stops (Milestone 64c): `None` when the
/// ground is open, else the lightest crush class that still drives through it. `Light`
/// stops soldiers only; `Uncrushable` (terrain, a boulder, a `movement_blocker`) stops
/// everyone. Other bits (`0x80` no building, `0x10`, `0x01` editor terrain) are ignored.
pub fn compiled_cell_blocks(cell: u8) -> Option<CrushTier> {
    if cell & COMPILED_IMPASS_LAND == 0 {
        return None;
    }
    Some(if cell & COMPILED_IMPASS_LIGHT_CRUSH == 0 {
        CrushTier::Light
    } else if cell & COMPILED_IMPASS_MEDIUM_CRUSH == 0 {
        CrushTier::Medium
    } else if cell & COMPILED_IMPASS_HEAVY_CRUSH == 0 {
        CrushTier::Heavy
    } else {
        CrushTier::Uncrushable
    })
}

/// [`decode_compiled_impass`] for a loaded map (its `.sgb` is read again):
/// `(with props, terrain only)`.
pub fn load_compiled_impass(vfs: &Vfs, map: &ScenarioMap) -> Option<(ImpassGrid, ImpassGrid)> {
    let bytes = vfs.read(&format!("{}.sgb", map.vfs_base)).ok()?;
    let chunky = ChunkyFile::parse(&bytes).ok()?;
    decode_compiled_impass(&chunky)
}

/// The compiled impassability grid `SCEN/GEWD/SMEG/WRLD/WLDI/IMPS` (v2031): an 8-byte
/// header (`u32` tag, `f32` cell size 1.0 m), then two blocks of `u32` width, `u32` height
/// and `width * height` `u8` cells.
///
/// * The **first** block is the map the game paths on: the terrain with every placed
///   prop's footprint stamped in ([`compiled_cell_blocks`] reads a cell).
/// * The **second** is the terrain alone: the editor grid `SCEN/MEAD/IMPE/imps` plus a few
///   cells the world builder adds. On City 17, Langres and Red Ball Express every
///   editor-blocked cell is blocked there too, and only about 0.3% more are, so loading
///   the editor grid never over-blocks a road or exit.
///
/// Returns `(with props, terrain only)`.
pub fn decode_compiled_impass(chunky: &ChunkyFile<'_>) -> Option<(ImpassGrid, ImpassGrid)> {
    let data = chunky
        .find_path(&["SCEN", "GEWD", "SMEG", "WRLD", "WLDI", "IMPS"])?
        .data;
    let block = |at: usize| -> Option<(ImpassGrid, usize)> {
        let w = u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize;
        let h = u32::from_le_bytes(data.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let n = w.checked_mul(h)?;
        if n == 0 {
            return None;
        }
        let mut cells = data.get(at + 8..at + 8 + n)?.to_vec();
        relic_rows_to_engine(&mut cells, w);
        Some((
            ImpassGrid {
                width: w,
                height: h,
                cells,
            },
            at + 8 + n,
        ))
    };
    let (with_props, next) = block(8)?;
    let (terrain, _) = block(next)?;
    Some((with_props, terrain))
}

fn register_water_marks(vfs_base: &str, marks: Vec<WaterMark>) {
    if vfs_base.is_empty() {
        return;
    }
    with_water_marks(|table| {
        table.insert(vfs_base.to_string(), marks);
    });
    water::forget_mask(vfs_base);
}

/// One `RCST` road or dirt-track spline (`SDTA` material plus `STSP` points).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TerrainSpline {
    /// Splat texture stem, backslashes, no extension.
    pub texture_stem: String,
    /// Texture repeat scale from `SDTA`. Not the ribbon width.
    pub tex_scale: f32,
    pub points: Vec<TerrainSplinePoint>,
}

/// Retail entity blueprint of an authored base-defense site.
pub const BASE_DEFENSE_MARKER: &str = "bunker_marker";
/// Farthest an authored marker sits from its starting position on the official rotation
/// (Hill 331, 64 m). Markers farther out belong to no base.
pub const BASE_DEFENSE_MARKER_MAX_DIST_M: f32 = 75.0;

/// One authored base-defense site (`bunker_marker`) of a scenario.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuthoredBaseDefense {
    /// SGB entity id of the marker.
    pub entity_id: u32,
    pub x: f32,
    pub z: f32,
    /// Firing facing (radians, `atan2(dx, dz)` convention: `0` faces +Z).
    pub yaw: f32,
    /// Index into [`ScenarioMap::starting_positions`] of the nearest start.
    pub nearest_start_idx: usize,
    /// Distance to that start (m).
    pub start_dist: f32,
    /// The marker stands on map-passable ground (a few authored markers sit on cliffs).
    pub passable: bool,
}

/// Retail entity blueprint of an authored off-map arrival site (Milestone 40).
pub const MAP_ENTRY_POINT_MARKER: &str = "map_entry_point";

/// One authored off-map arrival site (`map_entry_point`) of a scenario: retail spawns
/// `spawn_at_map_entry_point` call-ins and reinforcing vehicles on these markers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AuthoredEntryPoint {
    /// SGB entity id of the marker.
    pub entity_id: u32,
    pub x: f32,
    pub z: f32,
    /// Marker facing (radians, `atan2(dx, dz)` convention: `0` faces +Z).
    pub yaw: f32,
    /// Index into [`ScenarioMap::starting_positions`] of the nearest start.
    pub nearest_start_idx: usize,
    /// Distance to that start (m).
    pub start_dist: f32,
    /// Distance to the nearest edge of the playable rect (m): positive inside it,
    /// negative outside.
    pub edge_dist: f32,
    /// The marker stands on map-passable ground.
    pub passable: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScenarioMap {
    pub vfs_base: String,
    pub info: ScenarioInfo,
    pub heightfield: Heightfield,
    pub impass: Option<ImpassGrid>,
    pub territory: Option<TerritoryGrid>,
    pub cover: CoverGrid,
    pub placed_entities: Vec<PlacedEntity>,
    pub terrain_layers: Vec<TerrainPaintLayer>,
    pub terrain_decals: Vec<TerrainDecal>,
    pub terrain_splines: Vec<TerrainSpline>,
}

impl ScenarioMap {
    /// Water-body samples parsed from `H2OE/MARK`. Empty when the scenario has
    /// no water plane. Stored beside the struct so existing `ScenarioMap { .. }`
    /// literals in other crates keep compiling; an empty `vfs_base` is always
    /// none.
    pub fn water_marks(&self) -> Vec<WaterMark> {
        if self.vfs_base.is_empty() {
            return Vec::new();
        }
        with_water_marks(|table| table.get(&self.vfs_base).cloned().unwrap_or_default())
    }

    /// One shared water plane, when every mark sits within 0.75 m.
    /// Separate basins (Faymonville, Minsk Pocket) return `None`; use
    /// [`Self::water_marks`] for those.
    pub fn water_height(&self) -> Option<f32> {
        let mut ys: Vec<f32> = self
            .water_marks()
            .into_iter()
            .map(|mark| mark.y)
            .filter(|y| y.is_finite())
            .collect();
        if ys.is_empty() {
            return None;
        }
        ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let span = ys[ys.len() - 1] - ys[0];
        if span > WATER_PLANE_SPAN_M {
            return None;
        }
        let mid = ys.len() / 2;
        if ys.len() % 2 == 1 {
            Some(ys[mid])
        } else {
            Some((ys[mid - 1] + ys[mid]) * 0.5)
        }
    }

    /// Attach water marks to this scenario's `vfs_base`. No-op when the base
    /// path is empty, so test maps that never came from an `.sgb` stay dry.
    pub fn set_water_marks(&self, marks: Vec<WaterMark>) {
        register_water_marks(&self.vfs_base, marks);
    }

    /// Base-defense sites the map author placed (`bunker_marker` entities in the `.sgb`),
    /// each tied to the nearest starting position. Retail places every army's base emplacement
    /// (MG bunker, US .50 cal nest, OKW flak) on these markers. Derived from
    /// [`Self::placed_entities`], so existing `ScenarioMap { .. }` literals stay valid.
    pub fn authored_base_defenses(&self) -> Vec<AuthoredBaseDefense> {
        let starts = self.starting_positions();
        let pw = self.info.playable_width;
        let ph = self.info.playable_height;
        let mut out: Vec<AuthoredBaseDefense> =
            self.placed_entities
                .iter()
                .filter(|e| e.ebp_name.eq_ignore_ascii_case(BASE_DEFENSE_MARKER))
                .map(|e| {
                    let (x, z) = (e.pos[0], e.pos[2]);
                    // The marker's local +Z (third basis row) is the emplacement's firing facing.
                    let yaw = e.basis_z[0].patan2(e.basis_z[2]);
                    let (nearest_start_idx, start_dist) = starts
                        .iter()
                        .enumerate()
                        .map(|(i, &(sx, sz))| (i, ((sx - x).powi(2) + (sz - z).powi(2)).sqrt()))
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .unwrap_or((usize::MAX, f32::INFINITY));
                    let passable = self.impass.as_ref().is_none_or(|im| {
                        pw <= 0.0 || ph <= 0.0 || im.is_passable_world(x, z, pw, ph)
                    });
                    AuthoredBaseDefense {
                        entity_id: e.id,
                        x,
                        z,
                        yaw,
                        nearest_start_idx,
                        start_dist,
                        passable,
                    }
                })
                .collect();
        out.sort_by_key(|d| (d.nearest_start_idx, d.entity_id));
        out
    }

    /// The authored base-defense sites of the starting position at `(sx, sz)`: markers whose
    /// nearest start is that one, within [`BASE_DEFENSE_MARKER_MAX_DIST_M`], on passable
    /// ground.
    pub fn authored_base_defenses_near(&self, sx: f32, sz: f32) -> Vec<AuthoredBaseDefense> {
        let starts = self.starting_positions();
        let Some(idx) = starts
            .iter()
            .position(|&(x, z)| (x - sx).abs() < 1.0 && (z - sz).abs() < 1.0)
        else {
            return Vec::new();
        };
        self.authored_base_defenses()
            .into_iter()
            .filter(|d| {
                d.nearest_start_idx == idx
                    && d.passable
                    && d.start_dist <= BASE_DEFENSE_MARKER_MAX_DIST_M
            })
            .collect()
    }

    /// Off-map arrival sites the map author placed (`map_entry_point` entities in the
    /// `.sgb`), each tied to the nearest starting position, sorted by that start then entity
    /// id. Derived from [`Self::placed_entities`], so existing `ScenarioMap { .. }` literals
    /// stay valid (Milestone 40).
    pub fn authored_entry_points(&self) -> Vec<AuthoredEntryPoint> {
        let starts = self.starting_positions();
        let pw = self.info.playable_width;
        let ph = self.info.playable_height;
        let mut out: Vec<AuthoredEntryPoint> = self
            .placed_entities
            .iter()
            .filter(|e| e.ebp_name.eq_ignore_ascii_case(MAP_ENTRY_POINT_MARKER))
            .map(|e| {
                let (x, z) = (e.pos[0], e.pos[2]);
                let yaw = e.basis_z[0].patan2(e.basis_z[2]);
                let (nearest_start_idx, start_dist) = starts
                    .iter()
                    .enumerate()
                    .map(|(i, &(sx, sz))| (i, ((sx - x).powi(2) + (sz - z).powi(2)).sqrt()))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap_or((usize::MAX, f32::INFINITY));
                let edge_dist = (pw * 0.5 - x.abs()).min(ph * 0.5 - z.abs());
                let passable = edge_dist >= 0.0
                    && self.impass.as_ref().is_none_or(|im| {
                        pw <= 0.0 || ph <= 0.0 || im.is_passable_world(x, z, pw, ph)
                    });
                AuthoredEntryPoint {
                    entity_id: e.id,
                    x,
                    z,
                    yaw,
                    nearest_start_idx,
                    start_dist,
                    edge_dist,
                    passable,
                }
            })
            .collect();
        out.sort_by_key(|d| (d.nearest_start_idx, d.entity_id));
        out
    }

    /// Every placed retail vehicle prop (wrecked tanks, parked trucks, tractors, aircraft;
    /// [`vehicle_props::RETAIL_VEHICLE_PROPS`]) in entity order, with its model, footprint
    /// and hitpoints (Milestone 57, BUG-123). General Mud places seven Panzer IV and two
    /// Sherman wrecks. Derived from [`Self::placed_entities`], so `ScenarioMap { .. }`
    /// literals stay valid.
    pub fn map_vehicle_props(&self) -> Vec<MapVehicleProp> {
        self.placed_entities
            .iter()
            .filter_map(|e| {
                let row = retail_vehicle_prop(&e.ebp_name)?;
                let hull = PlacedHull::of(e, row);
                Some(MapVehicleProp {
                    entity_id: e.id,
                    ebp_name: e.ebp_name.clone(),
                    rgm: row.rgm,
                    group: row.group,
                    x: e.pos[0],
                    y: e.pos[1],
                    z: e.pos[2],
                    yaw: hull.yaw,
                    half_len: hull.half_len,
                    half_width: hull.half_width,
                    hp: row.hp,
                    cover_level: row.cover_level,
                })
            })
            .collect()
    }

    /// Starting positions in `.info` order (`starting_position*` points), as `(x, z)`.
    pub fn starting_positions(&self) -> Vec<(f32, f32)> {
        self.info
            .points
            .iter()
            .filter(|p| p.ebp_name.contains("starting_position"))
            .map(|p| (p.x, p.y))
            .collect()
    }

    /// The way the base at the start nearest `(x, z)` looks: out of its own ground, radians,
    /// `0` toward `+Z`. `None` on a map whose starts are no authored entities (a hand-made
    /// test map).
    ///
    /// Retail stands a headquarters, and round it the whole yard of a US Forces or British
    /// base, at the heading of the map's own `starting_position` entity, whose back is to the
    /// field: on 199 of the 224 starts of the ranked maps it points more than 120° away from
    /// the middle of the map, on none less than 60°. The base looks the other way.
    pub fn start_front(&self, x: f32, z: f32) -> Option<f32> {
        /// A start no farther than this (m) from the point asked about is meant.
        const SAME_START_M: f32 = 12.0;
        self.placed_entities
            .iter()
            .filter(|e| e.ebp_name.contains("starting_position"))
            .map(|e| ((e.pos[0] - x).phypot(e.pos[2] - z), e))
            .filter(|(d, _)| *d <= SAME_START_M)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, e)| (-e.basis_z[0]).patan2(-e.basis_z[2]))
    }

    /// Starting positions grouped into the two opposing teams, each ordered by slot.
    ///
    /// Retail `.info` files give every `starting_position` an `owner_id` of `1000 + slot`,
    /// and the lobby seats slots `0 .. n/2` on one team and `n/2 .. n` on the other. On every
    /// official 2p-8p layout the two halves are two clusters on opposite sides of the map
    /// (City 17, Red Ball Express, Whiteball Express, Nordwind, Steppes, Hill 331, Langres,
    /// Minsk Pocket, Faymonville). Index 0 is the half holding the lowest `owner_id`.
    ///
    /// When the owner split is not two clean clusters (a hand-made test map, or ids out of
    /// order), the starts are split spatially along the axis through the farthest pair.
    pub fn team_starting_positions(&self) -> [Vec<(f32, f32)>; 2] {
        team_start_groups(&self.info.points)
    }

    /// Milestone 82 (BUG-465): the smallest distance (m) from any start to the playable
    /// rect's border. A base (HQ, its attached posts, racks and yard) needs
    /// [`START_BUBBLE_RADIUS_M`] round its start.
    pub fn start_bubble_margin(&self) -> f32 {
        let (hw, hh) = (
            self.info.playable_width * 0.5,
            self.info.playable_height * 0.5,
        );
        self.starting_positions()
            .into_iter()
            .map(|(x, z)| (hw - x.abs()).min(hh - z.abs()))
            .fold(f32::INFINITY, f32::min)
    }

    /// Load the scenario's top-down TGA minimap (`_mm_high.tga` or `_mm.tga`) as RGBA8
    /// pixels in world-grid order ([`decode_minimap_tga`]): row 0 is the playable rect's
    /// engine `-Z` edge (retail's top, relic `+Z`), like the loaded `HFLD`, `IMPS` and `TRTY`.
    pub fn load_minimap_rgba(&self, vfs: &Vfs) -> Option<RgbaImage> {
        let candidates = [
            format!("{}_mm_high.tga", self.vfs_base),
            format!("{}_mm.tga", self.vfs_base),
            format!("{}_mm_preview.tga", self.vfs_base),
            format!("{}_mm_low.tga", self.vfs_base),
        ];
        for path in candidates {
            if let Ok(bytes) = vfs.read(&path)
                && let Some(img) = decode_minimap_tga(&bytes)
            {
                return Some(img);
            }
        }
        None
    }

    /// Locate and load a scenario from the mounted VFS by substring match (e.g. `"2p_coh2_resistance"` or `"langreskaya"`).
    pub fn load_from_vfs(vfs: &Vfs, query: &str) -> Result<Self> {
        let q = query.to_ascii_lowercase();
        let sgb_entry = vfs
            .iter()
            .find(|e| e.vfs_path.ends_with(".sgb") && e.vfs_path.contains(&q))
            .ok_or_else(|| MapError::NotFound(query.to_string()))?;

        let vfs_base = sgb_entry
            .vfs_path
            .strip_suffix(".sgb")
            .unwrap_or(&sgb_entry.vfs_path)
            .to_string();

        let sgb_bytes = vfs.read_entry(sgb_entry)?;
        let info_path = format!("{vfs_base}.info");
        let info = if let Ok(info_bytes) = vfs.read(&info_path) {
            parse_info_lua(&String::from_utf8_lossy(&info_bytes))
        } else {
            ScenarioInfo {
                scenario_name: vfs_base.clone(),
                max_players: 2,
                playable_width: 256.0,
                playable_height: 256.0,
                points: Vec::new(),
            }
        };

        let uses_ice = vfs
            .read(&format!("{vfs_base}.options"))
            .map(|bytes| options_uses_ice(&String::from_utf8_lossy(&bytes)))
            .unwrap_or(false);
        let ebp_folders = EbpFolderIndex::build(vfs);
        let map =
            Self::from_sgb_bytes_with_folders(vfs_base, info, &sgb_bytes, Some(&ebp_folders))?;
        map.set_uses_ice(uses_ice);
        map.read_painted_ice(&sgb_bytes, vfs);
        Ok(map)
    }

    /// Retail `.options` `uses_ice` flag (frozen lakes and rivers), recorded by
    /// [`Self::load_from_vfs`]. Kept beside the struct, like [`Self::water_marks`], so
    /// `ScenarioMap { .. }` literals in other crates keep compiling.
    pub fn uses_ice(&self) -> bool {
        if self.vfs_base.is_empty() {
            return false;
        }
        with_ice_flags(|table| table.get(&self.vfs_base).copied().unwrap_or(false))
    }

    /// Retail per-map atmosphere decoded from the `.sgb` (`SCEN/GEWD/ATMO/TRNS/DATA`
    /// v2048): sun, fog, sky, exposure, snow. Recorded by [`Self::from_sgb_bytes`] and kept
    /// beside the struct, like [`Self::water_marks`], so `ScenarioMap { .. }` literals in
    /// other crates keep compiling. `None` for maps that never came from an `.sgb`.
    pub fn atmosphere(&self) -> Option<&Atmosphere> {
        atmosphere::lookup_atmosphere(&self.vfs_base)
    }

    /// Attach (or with `None`, clear) the atmosphere for this scenario's `vfs_base`.
    /// No-op for an empty base.
    pub fn set_atmosphere(&self, atmo: Option<Atmosphere>) {
        atmosphere::register_atmosphere(&self.vfs_base, atmo);
    }

    /// Record the `uses_ice` flag for this scenario's `vfs_base` (no-op for an empty base).
    pub fn set_uses_ice(&self, uses_ice: bool) {
        if self.vfs_base.is_empty() {
            return;
        }
        with_ice_flags(|table| {
            table.insert(self.vfs_base.clone(), uses_ice);
        });
    }

    /// Snow or winter climate: retail `uses_ice`, or a winter / snow scenario name
    /// (`city_17_winter`, `crossroadswx`), or snow-painted terrain layers.
    pub fn is_winter_climate(&self) -> bool {
        if self.uses_ice() {
            return true;
        }
        let base = self.vfs_base.to_ascii_lowercase();
        let name = self.info.scenario_name.to_ascii_lowercase();
        let stem = base.rsplit('/').next().unwrap_or(&base);
        if ["winter", "snow"]
            .iter()
            .any(|k| base.contains(k) || name.contains(k))
            || stem.ends_with("wx")
        {
            return true;
        }
        let snowy = self
            .terrain_layers
            .iter()
            .filter(|l| {
                let n = l.name.to_ascii_lowercase();
                n.contains("snow") || n.contains("ice")
            })
            .count();
        !self.terrain_layers.is_empty() && snowy * 2 >= self.terrain_layers.len()
    }

    /// Water plane height at `(wx, wz)`: the nearest `H2OE/MARK` sample's `y`.
    ///
    /// This is the nearest mark, not the basin that actually reaches `(wx, wz)`.
    /// Ground under a far pond's plane stays dry when a rim holds that pond back;
    /// use [`Self::water_mask`] or [`Self::is_underwater`] for that.
    pub fn water_plane_at(&self, wx: f32, wz: f32) -> Option<f32> {
        self.water_marks()
            .into_iter()
            .filter(|m| m.y.is_finite())
            .min_by(|a, b| {
                let da = (a.x - wx).powi(2) + (a.z - wz).powi(2);
                let db = (b.x - wx).powi(2) + (b.z - wz).powi(2);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|m| m.y)
    }

    /// Flooded basins of this map (BUG-388). Cached for a loaded scenario.
    pub fn water_mask(&self) -> WaterMask {
        water::cached_mask(self)
    }

    /// `(wx, wz)` lies at least `depth_m` under a flooded basin.
    ///
    /// The nearest mark's plane is not enough: Whiteball Express's west bases sit
    /// under the pond's 10.70 m plane and a 10.725 m rim keeps them dry (BUG-388).
    pub fn is_underwater(&self, wx: f32, wz: f32, depth_m: f32) -> bool {
        self.water_mask()
            .depth_at(self, wx, wz)
            .is_some_and(|d| d >= depth_m)
    }

    /// BUG-444/445 (M79): dry, shallow (red cover) or deep (impassable) water at `(wx, wz)`.
    pub fn water_class_at(&self, wx: f32, wz: f32) -> WaterDepthClass {
        classify_water_depth(self.water_mask().depth_at(self, wx, wz))
    }

    /// BUG-445 (M79): `(wx, wz)` lies in deep water no unit may enter.
    pub fn is_deep_water(&self, wx: f32, wz: f32) -> bool {
        self.water_class_at(wx, wz) == WaterDepthClass::Deep
    }

    /// BUG-444 (M79): stamp Negative (red) cover on every open cover cell over shallow
    /// water (deeper than [`SHALLOW_WATER_MIN_DEPTH_M`]). Deep cells are stamped too, so a
    /// unit somehow standing there is never better off. Light and Heavy cells (a wall on a
    /// bank, sandbags in a ford) keep their cover, and so does the water under a bridge: who
    /// crosses there walks on the deck. Returns the number of cells stamped.
    pub fn stamp_shallow_water_negative_cover(&mut self) -> usize {
        let (pw, ph) = (self.info.playable_width, self.info.playable_height);
        let (gw, gh) = (self.cover.width, self.cover.height);
        if gw == 0 || gh == 0 || pw <= 0.0 || ph <= 0.0 || self.cover.cells.len() < gw * gh {
            return 0;
        }
        let mask = self.water_mask();
        if mask.is_dry() {
            return 0;
        }
        let decks = self.decks();
        let mut stamped = 0usize;
        for gz in 0..gh {
            for gx in 0..gw {
                let i = gz * gw + gx;
                if self.cover.cells[i] != COVER_CELL_OPEN {
                    continue;
                }
                let (wx, wz) = self.cover.cell_center_world(gx, gz, pw, ph);
                if classify_water_depth(mask.depth_at(self, wx, wz)) != WaterDepthClass::Dry
                    && !decks
                        .height_at(wx, wz, |_| true)
                        .is_some_and(|deck| mask.plane_at(wx, wz).is_none_or(|water| deck > water))
                {
                    self.cover.cells[i] = COVER_CELL_NEGATIVE;
                    stamped += 1;
                }
            }
        }
        stamped
    }

    pub fn from_sgb_bytes(vfs_base: String, info: ScenarioInfo, bytes: &[u8]) -> Result<Self> {
        Self::from_sgb_bytes_with_folders(vfs_base, info, bytes, None)
    }

    /// [`Self::from_sgb_bytes`] with blueprint folders, so walls, barrels and sandbags
    /// classify as cover by their retail `attrib/ebps` folder ([`classify_cover_prop`]).
    pub fn from_sgb_bytes_with_folders(
        vfs_base: String,
        mut info: ScenarioInfo,
        bytes: &[u8],
        ebp_folders: Option<&EbpFolderIndex>,
    ) -> Result<Self> {
        let chunky = ChunkyFile::parse(bytes)?;

        // Terrain INFO for cell size & playable dimensions
        let mut cell_size = 1.0f32;
        if let Some(terr_info) = chunky.find_path(&["SCEN", "GEWD", "TERR", "INFO"])
            && terr_info.data.len() >= 24
        {
            let mut c = Cursor::new(terr_info.data);
            let _w_verts = c.read_u32::<LittleEndian>()?;
            let _h_verts = c.read_u32::<LittleEndian>()?;
            let cs = c.read_f32::<LittleEndian>()?;
            let _unk = c.read_f32::<LittleEndian>()?;
            let pw = c.read_f32::<LittleEndian>()?;
            let ph = c.read_f32::<LittleEndian>()?;
            if cs.is_finite() && cs > 0.0 {
                cell_size = cs;
            }
            if info.playable_width <= 0.0 && pw > 0.0 {
                info.playable_width = pw;
                info.playable_height = ph;
            }
        }

        let hfld = chunky
            .find_path(&["SCEN", "GEWD", "TERR", "HITE", "HFLD"])
            .ok_or_else(|| MapError::Invalid("missing TERR/HITE/HFLD heightfield chunk".into()))?;
        if hfld.data.len() < 8 {
            return Err(MapError::Invalid("HFLD chunk truncated".into()));
        }
        let mut hc = Cursor::new(hfld.data);
        let width = hc.read_u32::<LittleEndian>()? as usize;
        let height = hc.read_u32::<LittleEndian>()? as usize;
        let count = width.saturating_mul(height);
        if 8 + count * 4 > hfld.data.len() {
            return Err(MapError::Invalid(format!(
                "HFLD size mismatch: {width}x{height} floats exceed {} bytes",
                hfld.data.len()
            )));
        }

        let mut heights = Vec::with_capacity(count);
        let mut min_h = f32::INFINITY;
        let mut max_h = f32::NEG_INFINITY;
        for _ in 0..count {
            let h = hc.read_f32::<LittleEndian>()?;
            if h < min_h {
                min_h = h;
            }
            if h > max_h {
                max_h = h;
            }
            heights.push(h);
        }

        // Row 0 of `HFLD` is relic `-Z`; engine `z = -z_relic`, so reverse the rows to keep
        // row 0 at engine `-Z` ([`relic_rows_to_engine`]).
        relic_rows_to_engine(&mut heights, width);
        let heightfield = Heightfield {
            width,
            height,
            cell_size,
            heights,
            min_height: min_h,
            max_height: max_h,
        };

        let impass = chunky
            .find_path(&["SCEN", "MEAD", "IMPE", "imps"])
            .and_then(|chunk| {
                if chunk.data.len() < 8 {
                    return None;
                }
                let mut ic = Cursor::new(chunk.data);
                let iw = ic.read_u32::<LittleEndian>().ok()? as usize;
                let ih = ic.read_u32::<LittleEndian>().ok()? as usize;
                let expected = iw.checked_mul(ih)?;
                if 8 + expected > chunk.data.len() {
                    return None;
                }
                let mut cells = chunk.data[8..8 + expected].to_vec();
                relic_rows_to_engine(&mut cells, iw);
                Some(ImpassGrid {
                    width: iw,
                    height: ih,
                    cells,
                })
            });

        let placed_entities = parse_smeg_entities(&chunky);
        atmosphere::register_atmosphere(&vfs_base, parse_atmosphere(&chunky));
        let water_marks = parse_h2oe_marks(&chunky);
        register_water_marks(&vfs_base, water_marks);
        let terrain_layers = parse_tipa_layers(&chunky);
        let terrain_decals = parse_rcsp_decals(&chunky);
        let terrain_splines = parse_rcst_splines(&chunky);
        let territory = parse_territory_grid(&chunky);
        let cover = build_cover_grid(
            &chunky,
            &placed_entities,
            info.playable_width,
            info.playable_height,
            ebp_folders,
        );
        // BUG-401 (M75): Negative cover is only what the map paints (`TCVR`, read in
        // `build_cover_grid`). Retail does not turn road ribbons or road paint red: on
        // Langreskaya, Minsk Pocket and Red Ball Express no cell is painted `tp_negative`,
        // and on City 17 and Kholodnaya Ferma the road splines cross painted negative cells
        // no more often than grass edges or branches do. `stamp_negative_road_cover` and
        // `stamp_negative_layer_cover` stay for scenarios built in code.

        let mut map = Self {
            vfs_base,
            info,
            heightfield,
            impass,
            territory,
            cover,
            placed_entities,
            terrain_layers,
            terrain_decals,
            terrain_splines,
        };
        // BUG-444 (M79): shallow water the map does not paint `tp_water` is red cover too.
        map.stamp_shallow_water_negative_cover();
        Ok(map)
    }

    /// Render a compact ASCII tactical overview showing elevation, impassability, and capture points.
    pub fn render_ascii_preview(&self, cols: usize, rows: usize) -> String {
        let mut grid = vec![vec![' '; cols]; rows];
        let pw = self.info.playable_width.max(1.0);
        let ph = self.info.playable_height.max(1.0);
        let span = (self.heightfield.max_height - self.heightfield.min_height).max(0.01);
        let shades = ['.', ':', '-', '=', '+', '*', '#'];

        for (r, grid_row) in grid.iter_mut().enumerate() {
            let wz = -ph * 0.5 + (r as f32 + 0.5) / rows as f32 * ph;
            for (c, cell) in grid_row.iter_mut().enumerate() {
                let wx = -pw * 0.5 + (c as f32 + 0.5) / cols as f32 * pw;
                let passable = self
                    .impass
                    .as_ref()
                    .map(|im| im.is_passable_world(wx, wz, pw, ph))
                    .unwrap_or(true);
                if !passable {
                    *cell = 'X';
                } else {
                    let h = self.heightfield.sample_world(wx, wz);
                    let norm = ((h - self.heightfield.min_height) / span).clamp(0.0, 0.999);
                    let idx = (norm * shades.len() as f32) as usize;
                    *cell = shades[idx];
                }
            }
        }

        // Overlay strategic / victory / starting points
        for pt in &self.info.points {
            let cx = ((pt.x + pw * 0.5) / pw * cols as f32) as isize;
            let cz = ((pt.y + ph * 0.5) / ph * rows as f32) as isize;
            if cx >= 0 && cz >= 0 && (cx as usize) < cols && (cz as usize) < rows {
                let ch = if pt.ebp_name.contains("victory") {
                    'V'
                } else if pt.ebp_name.contains("starting_position") {
                    'H'
                } else if pt.ebp_name.contains("fuel") {
                    'F'
                } else if pt.ebp_name.contains("munition") {
                    'M'
                } else {
                    'S'
                };
                grid[cz as usize][cx as usize] = ch;
            }
        }

        let mut out = String::new();
        for row in grid {
            for ch in row {
                out.push(ch);
            }
            out.push('\n');
        }
        out
    }
}

/// Lightweight parser for CoH2 `.info` Lua table (`HeaderInfo`).
pub fn parse_info_lua(text: &str) -> ScenarioInfo {
    let mut scenario_name = String::new();
    let mut max_players = 2u32;
    let mut mapsize = Vec::new();
    let mut in_mapsize = false;
    let mut in_points = false;
    let mut cur_point: Option<MapPoint> = None;
    let mut points = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("scenarioname") {
            if let Some(s) = extract_quoted(line) {
                scenario_name = s;
            }
        } else if line.starts_with("maxplayers") {
            if let Some(v) = extract_after_eq(line).and_then(|s| s.parse::<u32>().ok()) {
                max_players = v;
            }
        } else if line.starts_with("mapsize") {
            in_mapsize = true;
        } else if in_mapsize {
            if line.starts_with('}') {
                in_mapsize = false;
            } else if let Ok(v) = line.trim_end_matches(',').parse::<f32>() {
                mapsize.push(v);
            }
        } else if line.starts_with("point_positions") {
            in_points = true;
        } else if in_points {
            if line == "{" {
                if cur_point.is_none() {
                    cur_point = Some(MapPoint {
                        x: 0.0,
                        y: 0.0,
                        owner_id: 0,
                        ebp_name: String::new(),
                    });
                }
            } else if line.starts_with('}') {
                if let Some(pt) = cur_point.take() {
                    if !pt.ebp_name.is_empty() {
                        points.push(pt);
                    }
                } else {
                    in_points = false;
                }
            } else if let Some(ref mut pt) = cur_point {
                if line.starts_with("x =") || line.starts_with("x=") {
                    if let Some(v) = extract_after_eq(line).and_then(|s| s.parse::<f32>().ok()) {
                        pt.x = v;
                    }
                } else if line.starts_with("y =") || line.starts_with("y=") {
                    // `.info` `y` is relic world `z`; engine `z = -z_relic`.
                    if let Some(v) = extract_after_eq(line).and_then(|s| s.parse::<f32>().ok()) {
                        pt.y = -v;
                    }
                } else if line.starts_with("owner_id") {
                    if let Some(v) = extract_after_eq(line).and_then(|s| s.parse::<i32>().ok()) {
                        pt.owner_id = v;
                    }
                } else if line.starts_with("ebp_name")
                    && let Some(s) = extract_quoted(line)
                {
                    pt.ebp_name = s;
                }
            }
        }
    }

    let playable_width = mapsize.first().copied().unwrap_or(256.0);
    let playable_height = mapsize.get(1).copied().unwrap_or(playable_width);

    ScenarioInfo {
        scenario_name,
        max_players,
        playable_width,
        playable_height,
        points,
    }
}

fn extract_after_eq(line: &str) -> Option<&str> {
    let (_, rhs) = line.split_once('=')?;
    Some(rhs.trim().trim_end_matches(',').trim())
}

fn extract_quoted(line: &str) -> Option<String> {
    let start = line.find('"')? + 1;
    let end = line[start..].find('"')? + start;
    Some(line[start..end].to_string())
}

/// Minimal clean-room TGA decoder supporting uncompressed (type 2) and RLE (type 10) 24/32-bit images.
pub fn decode_tga_rgba(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.len() < 18 {
        return None;
    }
    let id_len = bytes[0] as usize;
    let color_map_type = bytes[1];
    let image_type = bytes[2];
    if color_map_type != 0 || (image_type != 2 && image_type != 10) {
        return None;
    }
    let width = u16::from_le_bytes([bytes[12], bytes[13]]) as usize;
    let height = u16::from_le_bytes([bytes[14], bytes[15]]) as usize;
    let bpp = bytes[16] as usize;
    let desc = bytes[17];
    if width == 0 || height == 0 || (bpp != 24 && bpp != 32) {
        return None;
    }
    let bytes_per_px = bpp / 8;
    let top_origin = (desc & 0x20) != 0;
    let pixel_count = width.checked_mul(height)?;
    let mut raw_pixels = Vec::with_capacity(pixel_count * 4);
    let mut pos = 18 + id_len;

    if image_type == 2 {
        let needed = pixel_count * bytes_per_px;
        if pos + needed > bytes.len() {
            return None;
        }
        for _ in 0..pixel_count {
            let b = bytes[pos];
            let g = bytes[pos + 1];
            let r = bytes[pos + 2];
            let a = if bytes_per_px == 4 {
                bytes[pos + 3]
            } else {
                255
            };
            raw_pixels.extend_from_slice(&[r, g, b, a]);
            pos += bytes_per_px;
        }
    } else {
        while raw_pixels.len() < pixel_count * 4 && pos < bytes.len() {
            let header = bytes[pos];
            pos += 1;
            let run_len = (header & 0x7f) as usize + 1;
            if (header & 0x80) != 0 {
                if pos + bytes_per_px > bytes.len() {
                    return None;
                }
                let b = bytes[pos];
                let g = bytes[pos + 1];
                let r = bytes[pos + 2];
                let a = if bytes_per_px == 4 {
                    bytes[pos + 3]
                } else {
                    255
                };
                pos += bytes_per_px;
                for _ in 0..run_len {
                    raw_pixels.extend_from_slice(&[r, g, b, a]);
                }
            } else {
                if pos + run_len * bytes_per_px > bytes.len() {
                    return None;
                }
                for _ in 0..run_len {
                    let b = bytes[pos];
                    let g = bytes[pos + 1];
                    let r = bytes[pos + 2];
                    let a = if bytes_per_px == 4 {
                        bytes[pos + 3]
                    } else {
                        255
                    };
                    raw_pixels.extend_from_slice(&[r, g, b, a]);
                    pos += bytes_per_px;
                }
            }
        }
        if raw_pixels.len() < pixel_count * 4 {
            return None;
        }
    }

    // Flip vertically if bottom-origin so output is standard top-to-bottom RGBA8
    let rgba = if top_origin {
        raw_pixels
    } else {
        let row_bytes = width * 4;
        let mut flipped = vec![0u8; pixel_count * 4];
        for y in 0..height {
            let src_y = height - 1 - y;
            flipped[y * row_bytes..(y + 1) * row_bytes]
                .copy_from_slice(&raw_pixels[src_y * row_bytes..(src_y + 1) * row_bytes]);
        }
        flipped
    };

    Some(RgbaImage {
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

/// Decode a retail scenario minimap TGA into world-grid row order: row 0 is the
/// playable rect's engine `-Z` edge, rows run toward `+Z`, columns run `-X` to `+X`,
/// the order of the loaded `HFLD`, `IMPS`, `TRTY` and `TIPA` grids and the
/// renderer's minimap layout.
///
/// Retail minimaps are top-down renders whose top row, once the TGA origin bit is
/// honoured ([`decode_tga_rgba`]), is the relic `+Z` edge: on Red Ball Express and
/// Langres the `_mm.tga` texture lines up with the placed `.sgb` props only with
/// rows read relic `+Z` first, and Langres' `_mm_high.tga` (bottom-origin) and
/// `_mm.tga` (top-origin) agree once both bits are honoured. Relic `+Z` is engine
/// `-Z` (`z_engine = -z_relic`, [`relic_rows_to_engine`]), so the decoded rows are
/// already in world-grid order and screen-up, as in retail.
pub fn decode_minimap_tga(bytes: &[u8]) -> Option<RgbaImage> {
    decode_tga_rgba(bytes)
}

/// `H2OE/MARK` is 28 bytes: `u32 id`, then `f32 x, y, z`, then a unit-Y axis
/// `(0, 1, 0)`. `y` is the water plane. The empty `VIZ/NODE/WATR` chunk is not
/// a plane, and `mark_count == 0` (no `MARK` children) means dry ground.
fn parse_h2oe_marks(chunky: &ChunkyFile<'_>) -> Vec<WaterMark> {
    let Some(h2oe) = chunky.find_path(&["SCEN", "MEAD", "TRED", "H2OE"]) else {
        return Vec::new();
    };
    let mut marks = Vec::new();
    for child in &h2oe.children {
        if child.id_str() != "MARK" || child.data.len() < 16 {
            continue;
        }
        let mut cursor = Cursor::new(child.data);
        if cursor.read_u32::<LittleEndian>().is_err() {
            continue;
        }
        let Ok(x) = cursor.read_f32::<LittleEndian>() else {
            continue;
        };
        let Ok(y) = cursor.read_f32::<LittleEndian>() else {
            continue;
        };
        let Ok(z) = cursor.read_f32::<LittleEndian>() else {
            continue;
        };
        if x.is_finite() && y.is_finite() && z.is_finite() {
            marks.push(WaterMark { x, y, z: -z });
        }
    }
    marks
}

fn parse_smeg_entities(chunky: &ChunkyFile<'_>) -> Vec<PlacedEntity> {
    let Some(smeg) = chunky.find_path(&["SCEN", "GEWD", "SMEG"]) else {
        return Vec::new();
    };
    let Some(ebpt) = smeg.find_child("EBPT") else {
        return Vec::new();
    };
    let Some(entl) = smeg.find_child("ENTL") else {
        return Vec::new();
    };

    // Parse EBPT string table
    let mut ebps = Vec::new();
    if ebpt.data.len() >= 4 {
        let mut c = Cursor::new(ebpt.data);
        if let Ok(cnt) = c.read_u32::<LittleEndian>() {
            let mut pos = 4usize;
            for _ in 0..cnt {
                if pos + 4 > ebpt.data.len() {
                    break;
                }
                let slen = u32::from_le_bytes(ebpt.data[pos..pos + 4].try_into().unwrap()) as usize;
                pos += 4;
                if pos + slen > ebpt.data.len() {
                    break;
                }
                ebps.push(String::from_utf8_lossy(&ebpt.data[pos..pos + slen]).into_owned());
                pos += slen;
            }
        }
    }

    let mut out = Vec::with_capacity(entl.children.len());
    for enty in &entl.children {
        let Some(enti) = enty.find_child("ENTI") else {
            continue;
        };
        if enti.data.len() < 56 {
            continue;
        }
        let mut c = Cursor::new(enti.data);
        let Ok(id) = c.read_u32::<LittleEndian>() else {
            continue;
        };
        let Ok(ebp_idx) = c.read_u32::<LittleEndian>() else {
            continue;
        };
        let Some(ebp_name) = ebps.get(ebp_idx as usize) else {
            continue;
        };
        let mut f = [0.0f32; 12];
        let mut ok = true;
        for slot in &mut f {
            match c.read_f32::<LittleEndian>() {
                Ok(v) if v.is_finite() => *slot = v,
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        let (basis_x, basis_y, basis_z, pos) = relic_entity_to_engine(
            [f[0], f[1], f[2]],
            [f[3], f[4], f[5]],
            [f[6], f[7], f[8]],
            [f[9], f[10], f[11]],
        );
        out.push(PlacedEntity {
            id,
            ebp_name: ebp_name.clone(),
            basis_x,
            basis_y,
            basis_z,
            pos,
        });
    }
    out
}

fn parse_tipa_layers(chunky: &ChunkyFile<'_>) -> Vec<TerrainPaintLayer> {
    let Some(tipa) = chunky.find_path(&["SCEN", "MEAD", "TRED", "TIPA"]) else {
        return Vec::new();
    };
    let mut layers = Vec::new();
    for child in &tipa.children {
        if child.id_str() != "LAYR" || child.data.len() < 24 {
            continue;
        }
        let d = child.data;
        let slen = u32::from_le_bytes(d[0..4].try_into().unwrap()) as usize;
        if 4 + slen + 20 > d.len() {
            continue;
        }
        let name = String::from_utf8_lossy(&d[4..4 + slen]).into_owned();
        let mut c = Cursor::new(&d[4 + slen..4 + slen + 20]);
        let Ok(scale_u) = c.read_f32::<LittleEndian>() else {
            continue;
        };
        let Ok(scale_v) = c.read_f32::<LittleEndian>() else {
            continue;
        };
        let Ok(rotation_rad) = c.read_f32::<LittleEndian>() else {
            continue;
        };
        let Ok(mw) = c.read_u32::<LittleEndian>() else {
            continue;
        };
        let Ok(mh) = c.read_u32::<LittleEndian>() else {
            continue;
        };
        let mw = mw as usize;
        let mh = mh as usize;
        let mask_start = 4 + slen + 20;
        let mask_len = mw.saturating_mul(mh);
        if mask_len == 0 || mask_start + mask_len > d.len() {
            continue;
        }
        let mut mask = d[mask_start..mask_start + mask_len].to_vec();
        relic_rows_to_engine(&mut mask, mw);
        layers.push(TerrainPaintLayer {
            name,
            scale_u: if scale_u.is_finite() && scale_u > 0.05 {
                scale_u
            } else {
                1.0
            },
            scale_v: if scale_v.is_finite() && scale_v > 0.05 {
                scale_v
            } else {
                1.0
            },
            rotation_rad: if rotation_rad.is_finite() {
                rotation_rad
            } else {
                0.0
            },
            mask_width: mw,
            mask_height: mh,
            mask,
        });
    }
    layers
}

/// Compiled territory grid the game reads: `SCEN/GEWD/SMEG/WRLD/WLDI/TRTY/TCEL/CELL`.
const TERRITORY_CELL_PATH: [&str; 8] = [
    "SCEN", "GEWD", "SMEG", "WRLD", "WLDI", "TRTY", "TCEL", "CELL",
];
/// World Builder's copy, `SCEN/GEWD/TRTY/TCEL/CELL`. Every official map ships it all zero.
const TERRITORY_EDITOR_CELL_PATH: [&str; 5] = ["SCEN", "GEWD", "TRTY", "TCEL", "CELL"];

/// Territory sectors, from the compiled `WLDI` grid.
///
/// Every official `.sgb` carries two `TRTY/TCEL/CELL` grids. The editor one under
/// `SCEN/GEWD/TRTY` is all zero on all 149 official maps (City 17, Red Ball and
/// Whiteball Express, Nordwind, Langres, Faymonville, Minsk Pocket, Steppes...), so
/// reading it left every sector `0`: no ownership wash, no sector lines, no supply
/// cut-offs, only the flag icons lit. The real grid sits under
/// `SMEG/WRLD/WLDI/TRTY` (version 1003): `u32 width, u32 height` (half the playable
/// size, 2 m cells, row-major, `+x`/`+z` like the heightfield), one byte per cell,
/// sector ids `1..`. Bit `0x80` marks the capture circle around each flag
/// (`145 = 0x80 | 17`), so it is masked off and the circle joins its sector.
fn parse_territory_grid(chunky: &ChunkyFile<'_>) -> Option<TerritoryGrid> {
    let compiled = chunky
        .find_path(&TERRITORY_CELL_PATH)
        .and_then(|cell| decode_territory_cells(cell.data));
    if compiled
        .as_ref()
        .is_some_and(|g| g.sectors.iter().any(|&s| s != 0))
    {
        return compiled;
    }
    let editor = chunky
        .find_path(&TERRITORY_EDITOR_CELL_PATH)
        .and_then(|cell| decode_territory_cells(cell.data));
    if editor
        .as_ref()
        .is_some_and(|g| g.sectors.iter().any(|&s| s != 0))
    {
        return editor;
    }
    compiled.or(editor)
}

fn decode_territory_cells(data: &[u8]) -> Option<TerritoryGrid> {
    if data.len() < 8 {
        return None;
    }
    let mut c = Cursor::new(data);
    let w = c.read_u32::<LittleEndian>().ok()? as usize;
    let h = c.read_u32::<LittleEndian>().ok()? as usize;
    let count = w.checked_mul(h)?;
    if w == 0 || h == 0 || 8 + count > data.len() {
        return None;
    }
    let mut sectors: Vec<u8> = data[8..8 + count].iter().map(|&b| b & 0x7F).collect();
    relic_rows_to_engine(&mut sectors, w);
    Some(TerritoryGrid {
        width: w,
        height: h,
        sectors,
    })
}

/// Largest cover-grid side, in 2 m cells (1024 m of map).
const COVER_GRID_MAX_CELLS: usize = 512;

/// How one placed prop counts as cover, from [`classify_cover_prop`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoverClass {
    /// `1` = Light (yellow) cover, `2` = Heavy (green) cover.
    pub level: u8,
    /// Radius of the cover halo stamped into [`CoverGrid::cells`] (m).
    pub radius_m: f32,
    pub half_len: f32,
    pub half_depth: f32,
    /// Tanks crush it and explosions break it ([`CoverGrid::destroy_objects_near`]).
    pub destructible: bool,
    /// Its cover has a side ([`CoverObject::directional`]).
    pub directional: bool,
    /// Shots go through it ([`CoverObject::shoot_through`]).
    pub shoot_through: bool,
}

impl CoverClass {
    const fn new(level: u8, radius_m: f32, half_len: f32, half_depth: f32) -> Self {
        Self {
            level,
            radius_m,
            half_len,
            half_depth,
            destructible: true,
            directional: true,
            shoot_through: false,
        }
    }
}

/// Extra half length on each heavy hedgerow piece so neighbouring pieces in a bocage row
/// overlap instead of leaving slits infantry slip through.
pub const HEDGEROW_OVERLAP_M: f32 = 0.35;

const HEAVY_WALL: CoverClass = CoverClass::new(2, 3.8, 2.8, 0.7);
const WALL_POST: CoverClass = CoverClass::new(2, 2.4, 0.8, 0.8);
const LIGHT_FENCE: CoverClass = CoverClass::new(1, 3.2, 2.6, 0.45);
const SANDBAGS: CoverClass = CoverClass::new(2, 3.4, 2.2, 0.6);
const BARRELS: CoverClass = CoverClass::new(1, 2.6, 1.0, 0.8);
const CRATES: CoverClass = CoverClass::new(1, 3.0, 1.8, 1.1);

/// Classify a placed `.sgb` blueprint as cover.
///
/// `ebp_folder` is the blueprint's `attrib/ebps/...` directory when the VFS is at hand
/// ([`EbpFolderIndex`]). Retail files every wall, barrel and sandbag by type there, which
/// names alone do not show: City 17's tall concrete walls are `concrete_l_04` and
/// `concrete_m_03/04` under `objects/walls/stone`, its barrels `wood_dark_l_01` and
/// `metal_m_01` under `objects/barrels`, its sandbag lines `sandbag_section_02/03`.
/// None of those were cover before, so tanks drove through them and they never broke.
///
/// Walls, fences, barrels, crates, sandbags and hedges are destructible: tanks crush them
/// and blasts break them. Houses, factories and apartments (anything under
/// `.../buildings/`) return `None`; they stay solid through the impass map and garrison
/// logic. Cottages keep their old non-destructible cover footprint.
///
/// The level comes from retail's `obj_cover_ext.cover_type` whenever the blueprint has one
/// ([`cover_table::RETAIL_PROP_COVER`]): wooden fences, crates, corpses and sandbag piles
/// are Light; haystacks, sandbag walls, stone walls, tank traps and wrecks are Heavy. The
/// name and folder rules below keep each prop's footprint and cover the blueprints retail
/// gives no `obj_cover_ext` (hedgerows, tall fences). Whether the cover has a side and lets
/// shots through is retail's too ([`cover_table::RETAIL_PROP_COVER_SIDES`]).
pub fn classify_cover_prop(ebp_name: &str, ebp_folder: Option<&str>) -> Option<CoverClass> {
    let (directional, shoot_through) = retail_cover_sides(ebp_name);
    cover_class_of(ebp_name, ebp_folder).map(|class| CoverClass {
        directional,
        shoot_through,
        ..class
    })
}

/// Level and footprint of [`classify_cover_prop`].
fn cover_class_of(ebp_name: &str, ebp_folder: Option<&str>) -> Option<CoverClass> {
    let heuristic = heuristic_cover_prop(ebp_name, ebp_folder);
    let in_buildings = ebp_folder.is_some_and(|folder| {
        let f = folder.to_ascii_lowercase().replace('\\', "/");
        f.contains("/buildings/") || f.ends_with("/buildings")
    });
    if in_buildings {
        return heuristic;
    }
    // Vehicle props (wrecks, parked trucks): retail's own simbox, not the generic
    // 1.5 x 1.0 m prop box, so a Panzer IV wreck shelters a whole squad (BUG-123).
    if let Some(row) = retail_vehicle_prop(ebp_name).filter(|r| r.cover_level > 0) {
        let level = cover_table::retail_cover_level(ebp_name).unwrap_or(row.cover_level);
        return Some(CoverClass::new(
            level,
            row.half_len.max(row.half_width) + 1.0,
            row.half_len,
            row.half_width,
        ));
    }
    let class = match (cover_table::retail_cover_level(ebp_name), heuristic) {
        (Some(level), Some(class)) if class.destructible => Some(CoverClass { level, ..class }),
        (Some(2), None) => Some(RETAIL_HEAVY_PROP),
        // Lamp posts, pillars and snow edges: an object on the map that shelters nobody.
        (Some(0), None) => Some(CoverClass { level: 0, ..RETAIL_HEAVY_PROP }),
        (Some(_), None) => Some(RETAIL_LIGHT_PROP),
        (_, class) => class,
    };
    // Milestone 80 (BUG-460): a stand of trees is as wide as retail's box and permanent.
    if let (Some(c), Some(clump)) = (class, clumps::dense_clump_prop(ebp_name)) {
        return Some(CoverClass {
            destructible: false,
            radius_m: clump.half_x.phypot(clump.half_z) + CLUMP_COVER_SKIRT_M,
            half_len: clump.half_x,
            half_depth: clump.half_z,
            ..c
        });
    }
    class.map(|c| with_retail_wall_footprint(c, ebp_name))
}

/// Widest retail wall piece (half thickness, m) that still counts as a line of cover.
const WALL_LINE_MAX_HALF_DEPTH_M: f32 = 1.5;

/// Milestone 60 (BUG-178): a retail wall piece ([`walls::retail_wall_prop`]) takes its own
/// simbox as footprint. The name rules gave every stone wall piece, gate and gate post a
/// 5.6 m line (`HEAVY_WALL`) and every fence piece 5.2 m (`LIGHT_FENCE`): a 1.4 m gate
/// post closed 2 m of road on each side of it, so Langres' 7.5 m road gate into the west
/// base was shut for everything that cannot crush a stone wall (the T-70).
fn with_retail_wall_footprint(class: CoverClass, ebp_name: &str) -> CoverClass {
    if !class.destructible || is_heavy_hedgerow(ebp_name) {
        return class;
    }
    match walls::retail_wall_prop(ebp_name) {
        Some(w) if w.half_depth <= WALL_LINE_MAX_HALF_DEPTH_M => CoverClass {
            half_len: w.half_len,
            half_depth: w.half_depth.max(0.1),
            ..class
        },
        _ => class,
    }
}

/// Footprints for props retail gives cover that the name rules do not know
/// (gravestones, supply stacks, wrecks, rubble, corpses).
const RETAIL_HEAVY_PROP: CoverClass = CoverClass::new(2, 3.0, 1.5, 1.0);
const RETAIL_LIGHT_PROP: CoverClass = CoverClass::new(1, 2.8, 1.4, 0.9);

fn heuristic_cover_prop(ebp_name: &str, ebp_folder: Option<&str>) -> Option<CoverClass> {
    let nl = ebp_name.to_ascii_lowercase();
    if nl.contains("cottage") {
        return Some(CoverClass {
            destructible: false,
            ..CoverClass::new(2, 6.0, 5.2, 3.6)
        });
    }
    if nl.contains("shed") {
        return Some(CoverClass::new(2, 4.5, 3.4, 2.2));
    }
    if let Some(folder) = ebp_folder {
        let f = folder.to_ascii_lowercase().replace('\\', "/");
        if f.contains("/buildings/") || f.ends_with("/buildings") {
            return None;
        }
        if f.contains("/objects/walls/") || f.ends_with("/objects/walls") {
            return Some(if f.contains("/walls/wood") || f.contains("/walls/metal") {
                LIGHT_FENCE
            } else if f.contains("/walls/support") {
                WALL_POST
            } else {
                HEAVY_WALL
            });
        }
        if f.contains("/objects/barrels") {
            return Some(BARRELS);
        }
        if f.contains("/sandbags") {
            return Some(SANDBAGS);
        }
        if f.contains("/objects/crates") {
            return Some(CRATES);
        }
    }
    Some(if nl.contains("truck") || nl.contains("tractor") {
        CoverClass::new(2, 4.0, 3.0, 1.3)
    } else if nl.contains("sandbag") {
        SANDBAGS
    } else if nl.contains("fence") {
        LIGHT_FENCE
    } else if nl.contains("wall")
        || nl.contains("rough_m")
        || nl.contains("logstack")
        || is_masonry_wall_piece(&nl)
    {
        HEAVY_WALL
    } else if nl.contains("well_") {
        CoverClass::new(2, 3.0, 1.4, 1.4)
    } else if let Some((half_len, half_depth)) = hedgerow_footprint(&nl) {
        // Bocage: infantry cannot cross it and only heavy tanks crush it, so the
        // footprint is retail's full simbox, padded so pieces laid end to end overlap.
        CoverClass::new(1, half_len + 1.0, half_len + HEDGEROW_OVERLAP_M, half_depth)
    } else if nl.contains("hedge") || nl.contains("bush_row") {
        CoverClass::new(1, 3.5, 3.0, 0.9)
    } else if nl.contains("hay") || nl.contains("straw") {
        // Authentic CoH2: hay bales and haystacks are Green (Heavy) cover.
        CoverClass::new(2, 3.2, 1.9, 1.2)
    } else if nl.contains("barrel") {
        BARRELS
    } else if nl.contains("crate") || nl.contains("wagon") {
        CRATES
    } else if nl.contains("oak") || nl.contains("pine") || nl.contains("birch") {
        CoverClass::new(1, 2.6, 0.9, 0.9)
    } else {
        return None;
    })
}

/// `concrete_l_04`, `concrete_m_03`, `metalpanel_concrete_m_02`, `brick_m_01`,
/// `stone_s_02`: retail's `objects/walls/stone` pieces, named by material and size.
fn is_masonry_wall_piece(nl: &str) -> bool {
    let body = nl.strip_prefix("metalpanel_").unwrap_or(nl);
    ["concrete_", "brick_", "stone_", "cinderblock_"]
        .iter()
        .any(|mat| {
            body.strip_prefix(mat).is_some_and(|rest| {
                let mut parts = rest.split('_');
                matches!(parts.next(), Some("s" | "m" | "l" | "xl"))
                    && parts
                        .next()
                        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
            })
        })
}

/// Blueprint name → `attrib/ebps/...` folder, for [`classify_cover_prop`].
#[derive(Debug, Clone, Default)]
pub struct EbpFolderIndex {
    folders: HashMap<String, String>,
}

impl EbpFolderIndex {
    /// Index every `attrib/ebps/environment/**/<name>.rgd` in the mounted VFS.
    pub fn build(vfs: &Vfs) -> Self {
        let mut folders = HashMap::new();
        for entry in vfs.iter() {
            let path = entry.vfs_path.as_str();
            if !path.starts_with("attrib/ebps/environment/") || !path.ends_with(".rgd") {
                continue;
            }
            let Some((dir, file)) = path.rsplit_once('/') else {
                continue;
            };
            let stem = file.trim_end_matches(".rgd").to_ascii_lowercase();
            folders.entry(stem).or_insert_with(|| dir.to_string());
        }
        Self { folders }
    }

    /// Build from `(name, folder)` pairs (tests and tools).
    pub fn from_pairs<'a>(pairs: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        Self {
            folders: pairs
                .into_iter()
                .map(|(n, f)| (n.to_ascii_lowercase(), f.to_string()))
                .collect(),
        }
    }

    pub fn folder_of(&self, ebp_name: &str) -> Option<&str> {
        self.folders
            .get(&ebp_name.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.folders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }
}

/// A road splat stem (`RCST` ribbon texture) whose open surface gives Negative cover.
///
/// Paved, cobbled and dirt road surfaces qualify (`road_asphalt/*`, `stone_road/*`,
/// `nm_road_dirt/{grassy_road, pebbly_spline, road_dust, road_sandy}*`,
/// `nm_tracks/field_road*`). Retail marks the exceptions in the stem itself
/// (City 17's `country_road_smooth_01_no_neg_cover`), and edge or trim strips, foot
/// paths, mud tracks, rails, rivers, cliffs, trenches, hedges, fences, fields and flora
/// never do.
pub fn is_negative_cover_road_stem(stem: &str) -> bool {
    let s = stem.to_ascii_lowercase().replace('/', "\\");
    const NEVER: &[&str] = &[
        "no_neg_cover",
        "no_cover",
        "_edge",
        "edge_",
        "trim",
        "river",
        "cliff",
        "trench",
        "hedge",
        "fence",
        "rail",
        "foot_path",
        "muck",
        "mud",
        "flora",
        "field\\",
        "farm",
        "branch",
        "footprint",
        "bridge",
        "water",
    ];
    if NEVER.iter().any(|n| s.contains(n)) {
        return false;
    }
    let (folder, name) = s.rsplit_once('\\').unwrap_or(("", s.as_str()));
    match folder.rsplit('\\').next().unwrap_or("") {
        "road_asphalt" | "stone_road" | "road_cobble" | "road_paved" => true,
        "nm_road_dirt" => ["grassy_road", "pebbly_spline", "road_dust", "road_sandy"]
            .iter()
            .any(|k| name.starts_with(k)),
        "nm_tracks" => name.starts_with("field_road"),
        _ => {
            ["asphalt", "cobble", "paved", "highway"]
                .iter()
                .any(|k| name.contains(k))
                || name.contains("road")
        }
    }
}

/// A terrain paint layer whose texture is road surface (asphalt, cobble, paving).
pub fn is_negative_cover_layer_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    if ["no_neg_cover", "no_cover", "edge", "trim", "rubble"]
        .iter()
        .any(|k| n.contains(k))
    {
        return false;
    }
    ["road", "asphalt", "cobble", "paved", "pavement"]
        .iter()
        .any(|k| n.contains(k))
}

/// `TCVR` cell byte: the index of its retail `attrib/type_cover/*` blueprint in name order
/// (`tp_defcover` 0, `tp_defcover_narrow` 1, `tp_garrison_cover` 2, `tp_garrison_halftrack`
/// 3, `tp_heavy` 4, `tp_light` 5, `tp_negative` 6, `tp_open` 7, `tp_smoke` 8, `tp_trench` 9,
/// `tp_water` 10, ...). `0` is unpainted ground.
pub const TCVR_HEAVY: u8 = 4;
/// `TCVR` byte of painted `tp_light`.
pub const TCVR_LIGHT: u8 = 5;
/// `TCVR` byte of painted `tp_negative`.
pub const TCVR_NEGATIVE: u8 = 6;
/// `TCVR` byte of painted `tp_water` (fords and shallows: received accuracy and damage x1.5).
pub const TCVR_WATER: u8 = 10;

/// The [`CoverGrid::cells`] byte a retail `TCVR` byte paints, `None` for unpainted ground
/// and the types the sim does not stamp from the map (garrison, smoke, trench...).
pub fn tcvr_cover_cell(v: u8) -> Option<u8> {
    match v {
        TCVR_HEAVY => Some(COVER_CELL_HEAVY),
        TCVR_LIGHT => Some(COVER_CELL_LIGHT),
        // Retail shows painted water as red cover too; the sim has no separate water row.
        TCVR_NEGATIVE | TCVR_WATER => Some(COVER_CELL_NEGATIVE),
        _ => None,
    }
}

/// Seed `cells` (`gw` x `gh`, engine rows) from the body of a retail `TCVR` chunk.
///
/// The chunk paints one byte a metre, rows from relic `-Z` ([`type_cover::read_type_cover`]).
/// Read so, the painted `tp_water` of the installed maps lies in their flooded basins. BUG-401
/// had read it as half-metre columns in engine row order, which laid the painted cover in the
/// wrong places. A grid cell takes the painted type that covers at least half of it.
pub fn seed_retail_tcvr_cover(data: &[u8], cells: &mut [u8], gw: usize, gh: usize) -> usize {
    if gw == 0 || gh == 0 || cells.len() < gw * gh {
        return 0;
    }
    let Some(type_cover::TypeCoverGrid { cols: w, rows: th, cells: body }) =
        type_cover::read_type_cover(data)
    else {
        return 0;
    };
    let mut seeded = 0usize;
    for gz in 0..gh {
        let (z0, z1) = (gz * th / gh, ((gz + 1) * th / gh).max(gz * th / gh + 1).min(th));
        for gx in 0..gw {
            let (x0, x1) = (gx * w / gw, ((gx + 1) * w / gw).max(gx * w / gw + 1).min(w));
            let mut counts = [0u16; 4];
            let mut total = 0u16;
            for tz in z0..z1 {
                for tx in x0..x1 {
                    total += 1;
                    if let Some(c) = tcvr_cover_cell(body[tz * w + tx]) {
                        counts[c as usize] += 1;
                    }
                }
            }
            let (best, n) = counts
                .iter()
                .enumerate()
                .skip(1)
                .max_by_key(|&(i, &n)| (n, i))
                .map(|(i, &n)| (i as u8, n))
                .unwrap_or((0, 0));
            if n > 0 && n * 2 >= total {
                cells[gz * gw + gx] = best;
                seeded += 1;
            }
        }
    }
    seeded
}

/// Cover of a dense tree clump or large prop: the cells its box holds and `skirt` (m) round it.
fn stamp_clump_cover(
    clump: &CoverObject,
    skirt: f32,
    cells: &mut [u8],
    gw: usize,
    gh: usize,
    playable_w: f32,
    playable_h: f32,
) {
    let (cw, ch) = (playable_w / gw as f32, playable_h / gh as f32);
    let (hl, hd) = (
        clump.half_len + skirt,
        clump.half_depth + skirt,
    );
    let reach = hl.phypot(hd);
    let span = |c: f32, size: f32, cell: f32, n: usize| {
        let lo = ((c - reach + size * 0.5) / cell).floor().max(0.0) as usize;
        let hi = ((c + reach + size * 0.5) / cell).ceil().clamp(0.0, n as f32) as usize;
        lo..hi
    };
    for gz in span(clump.z, playable_h, ch, gh) {
        for gx in span(clump.x, playable_w, cw, gw) {
            let dx = (gx as f32 + 0.5) * cw - playable_w * 0.5 - clump.x;
            let dz = (gz as f32 + 0.5) * ch - playable_h * 0.5 - clump.z;
            let along = dx * clump.tangent_x + dz * clump.tangent_z;
            let across = dx * clump.normal_x + dz * clump.normal_z;
            if along.abs() > hl || across.abs() > hd {
                continue;
            }
            let cell = &mut cells[gz * gw + gx];
            if clump.level > 0 && (*cell == COVER_CELL_NEGATIVE || *cell < clump.level) {
                *cell = clump.level;
            }
        }
    }
}

fn build_cover_grid(
    chunky: &ChunkyFile<'_>,
    placed: &[PlacedEntity],
    playable_w: f32,
    playable_h: f32,
    ebp_folders: Option<&EbpFolderIndex>,
) -> CoverGrid {
    // 2 m cells on every axis. The old 256 cap squeezed City 17 (544 x 608 m) into
    // 2.1 x 2.4 m cells and Red Ball / Whiteball (544 m wide) into 2.1 m columns.
    let gw = (playable_w.round() as usize / 2).clamp(64, COVER_GRID_MAX_CELLS);
    let gh = (playable_h.round() as usize / 2).clamp(64, COVER_GRID_MAX_CELLS);
    let mut cells = vec![0u8; gw * gh];

    // 1. Seed from the retail painted cover map (`SGB WLDI/TCVR`, BUG-401).
    if let Some(tcvr) = chunky.find_path(&["SCEN", "GEWD", "SMEG", "WRLD", "WLDI", "TCVR"]) {
        seed_retail_tcvr_cover(tcvr.data, &mut cells, gw, gh);
    }

    // 2. Stamp realistic Heavy (2) and Light (1) cover halos AND oriented CoverObjects from placed props
    let mut objects = Vec::new();
    for ent in placed {
        let folder = ebp_folders.and_then(|idx| idx.folder_of(&ent.ebp_name));
        let Some(class) = classify_cover_prop(&ent.ebp_name, folder) else {
            continue;
        };
        let CoverClass {
            level: cover_val,
            radius_m,
            half_len,
            half_depth,
            destructible,
            directional,
            shoot_through,
        } = class;

        // Extract horizontal unit tangent & normal from ENTI 3x3 rotation matrix
        let tx_raw = ent.basis_x[0];
        let tz_raw = ent.basis_x[2];
        let tlen = (tx_raw * tx_raw + tz_raw * tz_raw).sqrt();
        let (tx, tz) = if tlen > 0.01 {
            (tx_raw / tlen, tz_raw / tlen)
        } else {
            (1.0, 0.0)
        };
        // Walls and fences are long along their local x axis, vehicles along z, the way they
        // drive. A wreck's cover line took the x axis like a wall's and lay across the hull,
        // so the spots "behind" it were inside the armour (BUG-640).
        let hull = retail_vehicle_prop(&ent.ebp_name).map(|row| PlacedHull::of(ent, row));
        let (tx, tz) = hull.map_or((tx, tz), |h| h.yaw.psin_cos());
        let (nx, nz) = (-tz, tx);
        let (crush_tier, max_hp) = crush_profile_for_prop(&ent.ebp_name, folder);
        let blocks_infantry = is_heavy_hedgerow(&ent.ebp_name);
        // A hedgerow's simbox follows the placed piece's own scale (`ENTI` basis rows), and
        // so does a wall piece's now that it carries its retail simbox (Milestone 60).
        let retail_wall = destructible
            && walls::retail_wall_prop(&ent.ebp_name)
                .is_some_and(|w| w.half_depth <= WALL_LINE_MAX_HALF_DEPTH_M);
        let (half_len, half_depth) = if let Some(h) = hull {
            (h.half_len, h.half_width)
        } else if blocks_infantry || retail_wall {
            let zlen = (ent.basis_z[0].powi(2) + ent.basis_z[2].powi(2)).sqrt();
            let sx = if tlen > 0.01 { tlen } else { 1.0 };
            let sz = if zlen > 0.01 { zlen } else { 1.0 };
            (half_len * sx, half_depth * sz)
        } else {
            (half_len, half_depth)
        };
        if let Some(f) = clumps::dense_clump_footprint(ent) {
            let object = CoverObject {
                entity_id: ent.id,
                destructible: false,
                x: f.x,
                z: f.z,
                tangent_x: f.tangent_x,
                tangent_z: f.tangent_z,
                normal_x: -f.tangent_z,
                normal_z: f.tangent_x,
                half_len: f.half_len,
                half_depth: f.half_depth,
                level: cover_val,
                crush_tier: CrushTier::Uncrushable,
                hp: max_hp,
                max_hp,
                // The nav grid's solid box stops soldiers; this flag means a hedgerow.
                blocks_infantry: false,
                directional,
                shoot_through,
                halo_m: CLUMP_COVER_SKIRT_M,
            };
            stamp_clump_cover(
                &object,
                CLUMP_COVER_SKIRT_M,
                &mut cells,
                gw,
                gh,
                playable_w,
                playable_h,
            );
            objects.push(object);
            continue;
        }
        // BUG-677: a railway car or fallen hall is cover along its own walls, not a crate's
        // box in its middle. Vehicle props already have their hull.
        if let Some(f) = large_props::large_cover_footprint(ent).filter(|_| hull.is_none()) {
            let object = CoverObject {
                entity_id: ent.id,
                destructible: true,
                x: f.x,
                z: f.z,
                tangent_x: f.tangent_x,
                tangent_z: f.tangent_z,
                normal_x: -f.tangent_z,
                normal_z: f.tangent_x,
                half_len: f.half_len,
                half_depth: f.half_depth,
                level: cover_val,
                crush_tier: CrushTier::Uncrushable,
                hp: max_hp,
                max_hp,
                blocks_infantry: false,
                directional,
                shoot_through,
                halo_m: large_props::LARGE_PROP_COVER_SKIRT_M,
            };
            stamp_clump_cover(
                &object,
                large_props::LARGE_PROP_COVER_SKIRT_M,
                &mut cells,
                gw,
                gh,
                playable_w,
                playable_h,
            );
            objects.push(object);
            continue;
        }
        objects.push(CoverObject {
            entity_id: ent.id,
            destructible,
            x: ent.pos[0],
            z: ent.pos[2],
            tangent_x: tx,
            tangent_z: tz,
            normal_x: nx,
            normal_z: nz,
            half_len,
            half_depth,
            level: cover_val,
            crush_tier,
            hp: max_hp,
            max_hp,
            blocks_infantry,
            directional,
            shoot_through,
            halo_m: radius_m - half_len.min(half_depth),
        });

        // Fractional cell coordinates of the prop; a cell joins the halo when its
        // centre lies within `radius_m`, so the prop's own cell is always covered.
        let cx = (ent.pos[0] + playable_w * 0.5) / playable_w * gw as f32;
        let cz = (ent.pos[2] + playable_h * 0.5) / playable_h * gh as f32;
        let r_cells = (radius_m / (playable_w / gw as f32)).ceil() as isize + 1;
        let r2 = (radius_m / (playable_w / gw as f32)).powi(2);

        let icx = cx.floor() as isize;
        let icz = cz.floor() as isize;
        for dz in -r_cells..=r_cells {
            let nz = icz + dz;
            if nz < 0 || nz >= gh as isize {
                continue;
            }
            for dx in -r_cells..=r_cells {
                let nx = icx + dx;
                if nx < 0 || nx >= gw as isize {
                    continue;
                }
                let ddx = nx as f32 + 0.5 - cx;
                let ddz = nz as f32 + 0.5 - cz;
                if ddx * ddx + ddz * ddz <= r2 || (dx == 0 && dz == 0) {
                    let idx = nz as usize * gw + nx as usize;
                    // A sandbag or wall on painted negative ground still gives its cover.
                    let held = if cells[idx] == COVER_CELL_NEGATIVE { 0 } else { cells[idx] };
                    if cover_val > held {
                        cells[idx] = cover_val;
                    }
                }
            }
        }
    }

    CoverGrid {
        width: gw,
        height: gh,
        cells,
        objects,
    }
}

fn read_finite_f32(cursor: &mut Cursor<&[u8]>) -> Option<f32> {
    let value = cursor.read_f32::<LittleEndian>().ok()?;
    value.is_finite().then_some(value)
}

fn relic_name(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// `RCSP/SPLT` v2004. Length is `4 + 4 + name_len + 20 + 4 + 4 + 4 + 2`.
fn parse_splat_decal(data: &[u8]) -> Option<TerrainDecal> {
    if data.len() < 8 {
        return None;
    }
    let name_len = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
    // Five f32s, RGBA tint, order id, type tag, u16 tail.
    let total = 8usize.checked_add(name_len)?.checked_add(34)?;
    if data.len() != total || name_len == 0 {
        return None;
    }
    let texture_stem = relic_name(&data[8..8 + name_len]);
    if texture_stem.is_empty() {
        return None;
    }
    let mut cursor = Cursor::new(&data[8 + name_len..]);
    let x = read_finite_f32(&mut cursor)?;
    let z = read_finite_f32(&mut cursor)?;
    let scale_x = read_finite_f32(&mut cursor)?;
    let scale_z = read_finite_f32(&mut cursor)?;
    let rotation_rad = read_finite_f32(&mut cursor)?;
    let tint_at = 8 + name_len + 20;
    let tint = data[tint_at..tint_at + 4].try_into().ok()?;
    // Engine `z = -z_relic`. The decal's ground rotation mirrors with the map (an angle
    // measured in the XZ plane changes sign under `z -> -z`); the renderer mirrors the
    // splat's texture `v` so its artwork reads as in retail.
    Some(TerrainDecal {
        texture_stem,
        x,
        z: -z,
        scale_x,
        scale_z,
        rotation_rad: -rotation_rad,
        tint,
    })
}

fn parse_rcsp_decals(chunky: &ChunkyFile<'_>) -> Vec<TerrainDecal> {
    let Some(rcsp) = chunky.find_path(&["SCEN", "GEWD", "TERR", "TTEX", "COMP", "RCSP"]) else {
        return Vec::new();
    };
    rcsp.children
        .iter()
        .filter(|child| child.id_str() == "SPLT")
        .filter_map(|child| parse_splat_decal(child.data))
        .collect()
}

/// `RCST/SDTA` v2003. Length is `4 + 4 + name_len + 4 + 4 + 4 + 2`.
fn parse_spline_material(data: &[u8]) -> Option<(String, f32)> {
    if data.len() < 8 {
        return None;
    }
    let name_len = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
    let total = 8usize.checked_add(name_len)?.checked_add(14)?;
    if data.len() != total || name_len == 0 {
        return None;
    }
    let texture_stem = relic_name(&data[8..8 + name_len]);
    if texture_stem.is_empty() {
        return None;
    }
    let mut cursor = Cursor::new(&data[8 + name_len..]);
    let tex_scale = read_finite_f32(&mut cursor)?;
    Some((texture_stem, tex_scale))
}

/// `RCST/STSP/DATA` v2002. Three parallel arrays, length `12 + point_count * 16`.
fn parse_spline_points(data: &[u8]) -> Option<Vec<TerrainSplinePoint>> {
    if data.len() < 12 {
        return None;
    }
    let mut cursor = Cursor::new(data);
    let count = cursor.read_u32::<LittleEndian>().ok()? as usize;
    let expected = 12usize.checked_add(count.checked_mul(16)?)?;
    if expected != data.len() {
        return None;
    }
    let mut xz = Vec::with_capacity(count);
    for _ in 0..count {
        let x = read_finite_f32(&mut cursor)?;
        let z = read_finite_f32(&mut cursor)?;
        xz.push((x, z));
    }
    let width_count = cursor.read_u32::<LittleEndian>().ok()? as usize;
    if width_count != count {
        return None;
    }
    let mut widths = Vec::with_capacity(count);
    for _ in 0..count {
        widths.push(read_finite_f32(&mut cursor)?);
    }
    let offset_count = cursor.read_u32::<LittleEndian>().ok()? as usize;
    if offset_count != count {
        return None;
    }
    let mut y_offsets = Vec::with_capacity(count);
    for _ in 0..count {
        y_offsets.push(read_finite_f32(&mut cursor)?);
    }
    Some(
        xz.into_iter()
            .zip(widths)
            .zip(y_offsets)
            .map(|(((x, z), width), y_offset)| TerrainSplinePoint {
                x,
                z: -z,
                width,
                y_offset,
            })
            .collect(),
    )
}

fn stsp_points(chunk: &poz2_chunky::Chunk<'_>) -> Option<Vec<TerrainSplinePoint>> {
    if let Some(data) = chunk.find_child("DATA")
        && let Some(points) = parse_spline_points(data.data)
    {
        return Some(points);
    }
    parse_spline_points(chunk.data)
}

fn parse_rcst_splines(chunky: &ChunkyFile<'_>) -> Vec<TerrainSpline> {
    let Some(rcst) = chunky.find_path(&["SCEN", "GEWD", "TERR", "TTEX", "COMP", "RCST"]) else {
        return Vec::new();
    };
    // SDTA, COLS, and STSP are interleaved. Pair by encounter order so a
    // COLS tint block between them cannot shift the material off its points.
    let mut materials = Vec::new();
    let mut point_sets = Vec::new();
    for child in &rcst.children {
        match child.id_str() {
            "SDTA" => materials.push(parse_spline_material(child.data)),
            "STSP" => point_sets.push(stsp_points(child)),
            _ => {}
        }
    }
    materials
        .into_iter()
        .zip(point_sets)
        .filter_map(|(material, points)| {
            let (texture_stem, tex_scale) = material?;
            Some(TerrainSpline {
                texture_stem,
                tex_scale,
                points: points?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_f32(buf: &mut Vec<u8>, value: f32) {
        buf.extend_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn splat_record_reads_world_pose_and_tint() {
        let name = b"mud\\mud_track_01";
        let mut data = Vec::new();
        data.extend_from_slice(&7u32.to_le_bytes());
        data.extend_from_slice(&(name.len() as u32).to_le_bytes());
        data.extend_from_slice(name);
        for value in [12.5f32, -4.0, 8.0, 8.0, -3.115] {
            push_f32(&mut data, value);
        }
        data.extend_from_slice(&[0xEF, 0xC0, 0x80, 0xFF]);
        data.extend_from_slice(&3u32.to_le_bytes());
        data.extend_from_slice(&3_145_728u32.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());

        let decal = parse_splat_decal(&data).expect("splat");
        assert_eq!(decal.texture_stem, "mud\\mud_track_01");
        // Engine axes: `z = -z_relic`, and the ground rotation mirrors with it.
        assert_eq!(decal.x, 12.5);
        assert_eq!(decal.z, 4.0);
        assert_eq!(decal.scale_x, 8.0);
        assert_eq!(decal.scale_z, 8.0);
        assert_eq!(decal.rotation_rad, 3.115);
        assert_eq!(decal.tint, [0xEF, 0xC0, 0x80, 0xFF]);
        assert!(parse_splat_decal(&data[..data.len() - 1]).is_none());
    }

    #[test]
    fn spline_points_are_three_parallel_arrays() {
        let count = 2u32;
        let mut data = Vec::new();
        data.extend_from_slice(&count.to_le_bytes());
        for value in [1.0f32, 2.0, 3.0, 4.0] {
            push_f32(&mut data, value);
        }
        data.extend_from_slice(&count.to_le_bytes());
        push_f32(&mut data, 5.0);
        push_f32(&mut data, 6.5);
        data.extend_from_slice(&count.to_le_bytes());
        push_f32(&mut data, 0.0);
        push_f32(&mut data, 0.25);

        let points = parse_spline_points(&data).expect("points");
        assert_eq!(data.len(), 12 + 2 * 16);
        assert_eq!(points.len(), 2);
        // Engine axes: `z = -z_relic`.
        assert_eq!(points[0].x, 1.0);
        assert_eq!(points[0].z, -2.0);
        assert_eq!(points[0].width, 5.0);
        assert_eq!(points[0].y_offset, 0.0);
        assert_eq!(points[1].x, 3.0);
        assert_eq!(points[1].z, -4.0);
        assert_eq!(points[1].width, 6.5);
        assert_eq!(points[1].y_offset, 0.25);

        let mut name = Vec::new();
        let stem = b"nm_road_dirt\\grassy_road_01";
        name.extend_from_slice(&1u32.to_le_bytes());
        name.extend_from_slice(&(stem.len() as u32).to_le_bytes());
        name.extend_from_slice(stem);
        push_f32(&mut name, 32.0);
        name.extend_from_slice(&0u32.to_le_bytes());
        name.extend_from_slice(&8u32.to_le_bytes());
        name.extend_from_slice(&0u16.to_le_bytes());
        let (texture_stem, tex_scale) = parse_spline_material(&name).expect("sdta");
        assert_eq!(texture_stem, "nm_road_dirt\\grassy_road_01");
        assert_eq!(tex_scale, 32.0);
    }

    fn det3(r: [[f32; 3]; 3]) -> f32 {
        r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
            - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0])
    }

    /// Row-vector transform `local · B + pos` of SGB `ENTI`.
    fn place(b: [[f32; 3]; 3], pos: [f32; 3], v: [f32; 3]) -> [f32; 3] {
        let mut out = pos;
        for (axis, &c) in v.iter().enumerate() {
            for k in 0..3 {
                out[k] += c * b[axis][k];
            }
        }
        out
    }

    /// `B' = S_x · B · S_z` keeps every placement a proper rotation and commutes with
    /// the two reflections: placing an engine-space (`S_x`-mirrored) model point with
    /// `B'` lands on `S_z` of the relic placement, and the placement's local `+Z`
    /// (yaw `atan2(bz.x, bz.z)`) is the relic facing mirrored across X.
    #[test]
    fn entity_placement_conjugates_into_the_engine_frame() {
        let yaw = 0.6f32;
        let (s, c) = yaw.psin_cos();
        let tilt = 0.15f32;
        // A yawed, slightly tilted and scaled relic basis (rows = local axes in world).
        let b = [
            [c * 1.2, 0.0, -s * 1.2],
            [s * tilt.psin(), tilt.pcos(), c * tilt.psin()],
            [s * 0.9, -tilt.psin() * 0.9, c * 0.9],
        ];
        let pos = [12.0, 3.5, -40.0];
        let (bx, by, bz, p) = relic_entity_to_engine(b[0], b[1], b[2], pos);
        let be = [bx, by, bz];
        assert_eq!(p, [12.0, 3.5, 40.0]);
        assert!((det3(be) - det3(b)).abs() < 1e-5, "determinant kept");
        for v in [
            [0.5, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 2.0],
            [-1.0, 0.4, 0.7],
        ] {
            let relic = place(b, pos, v);
            let engine = place(be, p, [-v[0], v[1], v[2]]);
            let want = [relic[0], relic[1], -relic[2]];
            for k in 0..3 {
                assert!(
                    (engine[k] - want[k]).abs() < 1e-5,
                    "{v:?}: {engine:?} vs {want:?}"
                );
            }
        }
        // The facing the sim and renderer read stays local +Z; its yaw mirrors.
        let engine_yaw = bz[0].patan2(bz[2]);
        assert!(
            (engine_yaw - (std::f32::consts::PI - yaw)).abs() < 1e-5,
            "{engine_yaw}"
        );
    }

    #[test]
    fn relic_rows_reverse_in_place() {
        let mut g: Vec<u8> = (0..12).collect();
        relic_rows_to_engine(&mut g, 4);
        assert_eq!(g, vec![8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3]);
        let mut odd: Vec<u8> = (0..4).collect();
        relic_rows_to_engine(&mut odd, 2);
        assert_eq!(odd, vec![2, 3, 0, 1]);
    }

    #[test]
    fn info_point_y_is_relic_z_and_loads_mirrored() {
        let info = parse_info_lua(
            "scenarioname = \"t\"\nmapsize = {\n256,\n256,\n}\npoint_positions = {\n{\nebp_name = \"starting_position_shared_territory\",\nowner_id = 1000,\nx = 10.5,\ny = -80.25,\n},\n}\n",
        );
        assert_eq!(info.points.len(), 1);
        assert_eq!((info.points[0].x, info.points[0].y), (10.5, 80.25));
    }

    #[test]
    fn heightfield_splits_cells_along_the_retail_diagonal() {
        // A 2x2 relic grid, cell 1 m, centered: corners at -0.5 / +0.5. Relic row 0 is
        // relic -Z; the relic (x0,z0)-(x1,z1) corner is the high one.
        let mut heights = vec![0.0, 0.0, 0.0, 4.0];
        relic_rows_to_engine(&mut heights, 2);
        assert_eq!(
            heights,
            vec![0.0, 4.0, 0.0, 0.0],
            "rows reversed: row 0 is engine -Z"
        );
        let hf = Heightfield {
            width: 2,
            height: 2,
            cell_size: 1.0,
            heights,
            min_height: 0.0,
            max_height: 4.0,
        };
        // Relic corners land at engine (x, -z).
        assert_eq!(hf.sample_world(-0.5, 0.5), 0.0);
        assert_eq!(hf.sample_world(0.5, -0.5), 4.0);
        // On retail's diagonal the surface is the straight edge, not the bilinear
        // saddle (bilinear gives 1.0 at the centre).
        assert!((hf.sample_world(0.0, 0.0) - 2.0).abs() < 1e-6);
        // Off the diagonal each triangle is planar: relic (0.25, -0.25) and
        // (-0.25, 0.25) are both 1.0 on retail's split.
        assert!((hf.sample_world(0.25, 0.25) - 1.0).abs() < 1e-6);
        assert!((hf.sample_world(-0.25, -0.25) - 1.0).abs() < 1e-6);
        // Every engine sample equals retail's split read at relic (x, -z).
        let relic = |x: f32, z: f32| {
            let (tx, tz) = ((x + 0.5).clamp(0.0, 1.0), (z + 0.5).clamp(0.0, 1.0));
            if tx >= tz { 4.0 * tz } else { 4.0 * tx }
        };
        for i in 0..=8 {
            for j in 0..=8 {
                let (x, z) = (i as f32 / 8.0 - 0.5, j as f32 / 8.0 - 0.5);
                assert!(
                    (hf.sample_world(x, -z) - relic(x, z)).abs() < 1e-5,
                    "({x}, {z})"
                );
            }
        }
        // Outside the grid clamps to the edge.
        assert_eq!(hf.sample_world(9.0, -9.0), 4.0);
    }

    /// Placed `.sgb` props, walls and houses store their authored world
    /// `(x, y, z)`. They must sit on `sample_world(x, z)`: this pins `HFLD`
    /// row order, axis orientation, centering, vertical scale and the cell
    /// triangulation against retail data. The transposed and flipped
    /// readings are checked to be far off, so the match is not luck.
    #[test]
    fn installed_maps_props_sit_on_the_heightfield() {
        let Some(dir) = poz2_vfs::discover_coh2_install(None).ok() else {
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        for (query, min_on_surface) in [
            ("(2-4)_langres/langres", 0.95),
            ("vilshanka/vilshanka", 0.95),
            ("6p_hill_331/6p_hill_331", 0.90),
            ("2p_faymonville_approach/2p_faymonville_approach", 0.88),
            ("2p_minsk_pocket_frontline/2p_minsk_pocket_frontline", 0.80),
        ] {
            let map = ScenarioMap::load_from_vfs(&vfs, query).expect("load map");
            let hf = &map.heightfield;
            assert_eq!(hf.cell_size, 1.0, "{query}: TERR/INFO cell size");
            assert_eq!(hf.heights.len(), hf.width * hf.height);
            let ents = &map.placed_entities;
            assert!(ents.len() > 1000, "{query}: {} entities", ents.len());
            let err = |f: &dyn Fn(f32, f32) -> f32| -> (f32, f32) {
                let mut e: Vec<f32> = ents
                    .iter()
                    .map(|p| (p.pos[1] - f(p.pos[0], p.pos[2])).abs())
                    .collect();
                let on = e.iter().filter(|v| **v < 0.001).count() as f32 / e.len() as f32;
                e.sort_by(|a, b| a.partial_cmp(b).unwrap());
                (e[e.len() / 2], on)
            };
            let (median, on) = err(&|x, z| hf.sample_world(x, z));
            let (flip_z, on_fz) = err(&|x, z| hf.sample_world(x, -z));
            let (flip_x, on_fx) = err(&|x, z| hf.sample_world(-x, z));
            let (swap, on_sw) = err(&|x, z| hf.sample_world(z, x));
            println!(
                "{query} {}x{}: |entity.y - sample_world| median {median:.5}, {:.1}% within 1 mm; (x,-z) {flip_z:.3}, (-x,z) {flip_x:.3}, (z,x) {swap:.3}",
                hf.width,
                hf.height,
                on * 100.0
            );
            assert!(median < 0.0005, "{query}: median {median}");
            assert!(
                on > min_on_surface,
                "{query}: {:.1}% on the surface",
                on * 100.0
            );
            for (name, m, alt_on) in [
                ("(x,-z)", flip_z, on_fz),
                ("(-x,z)", flip_x, on_fx),
                ("(z,x)", swap, on_sw),
            ] {
                assert!(
                    m > 0.1 && alt_on < 0.2,
                    "{query}: {name} reading also fits (median {m:.3}, {:.1}% on), orientation unproven",
                    alt_on * 100.0
                );
            }
        }
    }

    fn load_installed_langres() -> Option<ScenarioMap> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        let vfs = poz2_vfs::Vfs::mount(&dir, "english").ok()?;
        let entry = vfs
            .iter()
            .find(|e| e.vfs_path == "data/scenarios/mp/(2-4)_langres/langres.sgb")?;
        let bytes = vfs.read_entry(entry).expect("read langres.sgb");
        let info = ScenarioInfo {
            scenario_name: "langres".into(),
            max_players: 2,
            playable_width: 0.0,
            playable_height: 0.0,
            points: Vec::new(),
        };
        Some(
            ScenarioMap::from_sgb_bytes(
                "data/scenarios/mp/(2-4)_langres/langres".into(),
                info,
                &bytes,
            )
            .expect("parse langres.sgb"),
        )
    }

    #[test]
    fn langres_terrain_layers_keep_uv_rotation() {
        let Some(map) = load_installed_langres() else {
            return;
        };
        assert_eq!(map.terrain_layers.len(), 9);
        assert!(map.info.playable_width > 300.0 && map.info.playable_height > 300.0);
        assert!(
            map.terrain_layers
                .iter()
                .all(|layer| layer.rotation_rad.is_finite())
        );
        let grass = map
            .terrain_layers
            .iter()
            .find(|layer| layer.name.ends_with("grass_mixed_06"))
            .expect("grass_mixed_06");
        assert!(
            (grass.scale_u - 0.8).abs() < 0.001,
            "scale {}",
            grass.scale_u
        );
        assert!(
            (grass.rotation_rad - 0.593).abs() < 0.01,
            "rotation {}",
            grass.rotation_rad
        );
        let rocky = map
            .terrain_layers
            .iter()
            .find(|layer| layer.name.ends_with("dirt_rocky_01"))
            .expect("dirt_rocky_01");
        assert!(
            (rocky.rotation_rad - 0.611).abs() < 0.01,
            "rotation {}",
            rocky.rotation_rad
        );
    }

    #[test]
    fn langres_ground_decals_parse() {
        let Some(map) = load_installed_langres() else {
            return;
        };
        assert_eq!(map.terrain_decals.len(), 819);
        let half_w = map.info.playable_width * 0.5;
        let half_h = map.info.playable_height * 0.5;
        let half_fw =
            (map.heightfield.width.saturating_sub(1)) as f32 * map.heightfield.cell_size * 0.5;
        let half_fh =
            (map.heightfield.height.saturating_sub(1)) as f32 * map.heightfield.cell_size * 0.5;
        let mut outside_playable = 0usize;
        for decal in &map.terrain_decals {
            assert!(!decal.texture_stem.is_empty(), "empty decal stem");
            assert!(!decal.texture_stem.contains('\0'));
            assert!(decal.x.is_finite() && decal.z.is_finite());
            assert!(decal.scale_x > 0.0 && decal.scale_z > 0.0);
            assert!(decal.rotation_rad.is_finite());
            assert!(
                decal.x.abs() <= half_fw && decal.z.abs() <= half_fh,
                "decal {} at ({}, {}) outside heightfield ±{half_fw} x ±{half_fh}",
                decal.texture_stem,
                decal.x,
                decal.z
            );
            if decal.x.abs() > half_w || decal.z.abs() > half_h {
                outside_playable += 1;
            }
        }
        // Five centers sit on the terrain skirt, past the 352 m playable rect and
        // still inside the 544 m heightfield.
        assert_eq!(outside_playable, 5, "decals outside the playable rect");
        assert!(
            map.terrain_decals.iter().any(|decal| {
                let stem = decal.texture_stem.to_ascii_lowercase();
                stem.contains("haydecal") || stem.contains("mud_track")
            }),
            "expected a hay or mud decal stem"
        );
    }

    #[test]
    fn langres_road_splines_parse() {
        let Some(map) = load_installed_langres() else {
            return;
        };
        assert_eq!(map.terrain_splines.len(), 323);
        let half_fw =
            (map.heightfield.width.saturating_sub(1)) as f32 * map.heightfield.cell_size * 0.5;
        let half_fh =
            (map.heightfield.height.saturating_sub(1)) as f32 * map.heightfield.cell_size * 0.5;
        for spline in &map.terrain_splines {
            assert!(!spline.texture_stem.is_empty(), "empty spline stem");
            assert!(!spline.texture_stem.contains('\0'));
            assert!(spline.tex_scale.is_finite() && spline.tex_scale > 0.0);
            assert!(
                spline.points.len() >= 2,
                "{} has {} points",
                spline.texture_stem,
                spline.points.len()
            );
            for point in &spline.points {
                assert!(point.x.is_finite() && point.z.is_finite());
                assert!(point.y_offset.is_finite());
                assert!(
                    point.x.abs() <= half_fw && point.z.abs() <= half_fh,
                    "{} point ({}, {}) outside heightfield",
                    spline.texture_stem,
                    point.x,
                    point.z
                );
                assert!(
                    point.width > 0.0,
                    "{} width {}",
                    spline.texture_stem,
                    point.width
                );
            }
        }
        assert!(
            map.terrain_splines.iter().any(|spline| {
                let stem = spline.texture_stem.to_ascii_lowercase();
                stem.contains("grassy_road") || stem.contains("road_sandy")
            }),
            "expected a grassy or sandy road stem"
        );
    }

    fn chunk_data(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"DATA");
        out.extend_from_slice(id);
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn chunk_fold(id: &[u8; 4], children: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"FOLD");
        out.extend_from_slice(id);
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(children.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(children);
        out
    }

    fn chunky_bytes(roots: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"Relic Chunky\r\n\x1a\0");
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&36u32.to_le_bytes());
        out.extend_from_slice(&28u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(roots);
        out
    }

    fn hfld_payload(heights: &[f32]) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&2u32.to_le_bytes());
        payload.extend_from_slice(&2u32.to_le_bytes());
        for h in heights {
            payload.extend_from_slice(&h.to_le_bytes());
        }
        payload
    }

    fn mark_payload(id: u32, x: f32, y: f32, z: f32) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&id.to_le_bytes());
        for v in [x, y, z, 0.0, 1.0, 0.0] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload
    }

    fn tiny_info(name: &str) -> ScenarioInfo {
        ScenarioInfo {
            scenario_name: name.into(),
            max_players: 2,
            playable_width: 32.0,
            playable_height: 32.0,
            points: Vec::new(),
        }
    }

    fn sgb_with_marks(marks: &[(u32, f32, f32, f32)]) -> Vec<u8> {
        let hfld = chunk_data(b"HFLD", &hfld_payload(&[1.0, 2.0, 3.0, 4.0]));
        let hite = chunk_fold(b"HITE", &hfld);
        let terr = chunk_fold(b"TERR", &hite);
        let gewd = chunk_fold(b"GEWD", &terr);
        let mut h2oe_body = Vec::new();
        for (id, x, y, z) in marks {
            h2oe_body.extend(chunk_data(b"MARK", &mark_payload(*id, *x, *y, *z)));
        }
        let h2oe = chunk_fold(b"H2OE", &h2oe_body);
        let tred = chunk_fold(b"TRED", &h2oe);
        let mead = chunk_fold(b"MEAD", &tred);
        let mut scen_body = gewd;
        scen_body.extend(mead);
        chunky_bytes(&chunk_fold(b"SCEN", &scen_body))
    }

    #[test]
    fn h2oe_mark_y_is_the_water_plane_and_separate_basins_stay_separate() {
        let bytes = sgb_with_marks(&[(7, -168.0, 15.0, 23.0), (8, 185.0, 20.172, 1.0)]);
        let map = ScenarioMap::from_sgb_bytes(
            "synthetic-h2oe-two-basins".into(),
            tiny_info("two"),
            &bytes,
        )
        .expect("parse");
        let marks = map.water_marks();
        assert_eq!(marks.len(), 2);
        assert!(
            (marks[0].x - -168.0).abs() < 1e-4,
            "id must not be read as x"
        );
        assert!((marks[0].y - 15.0).abs() < 1e-4);
        assert!((marks[0].z - -23.0).abs() < 1e-4, "engine z = -z_relic");
        assert!((marks[1].y - 20.172).abs() < 1e-3);
        assert!(map.water_height().is_none(), "5 m apart is two bodies");

        let one = sgb_with_marks(&[(1, -3.5, 19.7, -23.0)]);
        let map =
            ScenarioMap::from_sgb_bytes("synthetic-h2oe-one-plane".into(), tiny_info("one"), &one)
                .expect("parse one");
        let marks = map.water_marks();
        assert_eq!(marks.len(), 1);
        assert!((marks[0].x - -3.5).abs() < 1e-4);
        assert!((marks[0].y - 19.7).abs() < 1e-4);
        assert!((map.water_height().unwrap() - 19.7).abs() < 1e-4);

        let dry = sgb_with_marks(&[]);
        let map = ScenarioMap::from_sgb_bytes(
            "synthetic-h2oe-one-plane".into(),
            tiny_info("cleared"),
            &dry,
        )
        .expect("parse dry reload");
        assert!(
            map.water_marks().is_empty(),
            "reload with no MARK clears the plane"
        );
        assert!(map.water_height().is_none());

        let mut blank = map.clone();
        blank.vfs_base.clear();
        blank.set_water_marks(vec![WaterMark {
            x: 0.0,
            y: 4.0,
            z: 0.0,
        }]);
        assert!(blank.water_marks().is_empty(), "empty vfs_base stays dry");
    }

    fn playable_samples(map: &ScenarioMap, step: f32) -> (f32, f32) {
        let pw = map.info.playable_width;
        let ph = map.info.playable_height;
        let mut min_h = f32::INFINITY;
        let mut max_h = f32::NEG_INFINITY;
        let mut z = -ph * 0.5;
        while z <= ph * 0.5 {
            let mut x = -pw * 0.5;
            while x <= pw * 0.5 {
                let h = map.heightfield.sample_world(x, z);
                min_h = min_h.min(h);
                max_h = max_h.max(h);
                x += step;
            }
            z += step;
        }
        (min_h, max_h)
    }

    /// Official-rotation elevation audit. Heights are authored meters (cell
    /// size 1). The playable interior is a subset of the same `HFLD`, props
    /// sit on `sample_world(x, z)`, and water comes from `H2OE/MARK` when the
    /// map has any.
    #[test]
    fn official_rotation_elevation_props_and_water() {
        let Some(dir) = poz2_vfs::discover_coh2_install(None).ok() else {
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        let catalog = scan_official_mp_maps(&vfs, None);
        assert!(
            !catalog.iter().any(|row| {
                row.lobby_visible && row.scenario_path.to_ascii_lowercase().contains("kiel")
            }),
            "no kiel scenario is in the live rotation; the name does not match an .sgb"
        );

        #[derive(Clone, Copy)]
        enum WaterExpect {
            Dry,
            Plane(f32),
            Basins(&'static [f32]),
        }
        struct Row {
            query: &'static str,
            min_span: f32,
            max_median: f32,
            min_on: f32,
            water: WaterExpect,
        }
        let rows = [
            Row {
                query: "(2-4)_langres/langres.sgb",
                min_span: 7.0,
                max_median: 0.001,
                min_on: 0.90,
                water: WaterExpect::Dry,
            },
            Row {
                query: "2p_faymonville_approach/2p_faymonville_approach.sgb",
                min_span: 3.0,
                max_median: 0.001,
                min_on: 0.75,
                water: WaterExpect::Basins(&[15.0, 20.172]),
            },
            Row {
                query: "2p_crossing_in_the_woods/2p_crossing_in_the_woods.sgb",
                min_span: 5.0,
                max_median: 0.001,
                min_on: 0.85,
                water: WaterExpect::Plane(19.7),
            },
            Row {
                query: "2p_kholodnaya_ferma_battlefield.sgb",
                min_span: 6.0,
                max_median: 0.001,
                min_on: 0.75,
                water: WaterExpect::Dry,
            },
            Row {
                query: "2p_minsk_pocket_frontline/2p_minsk_pocket_frontline.sgb",
                min_span: 12.0,
                max_median: 0.001,
                min_on: 0.75,
                water: WaterExpect::Basins(&[0.707, 3.18]),
            },
            Row {
                query: "6p_hill_331/6p_hill_331.sgb",
                min_span: 3.0,
                max_median: 0.001,
                min_on: 0.80,
                water: WaterExpect::Dry,
            },
            Row {
                query: "2p_angoville_farms/2p_angoville_farms.sgb",
                min_span: 12.0,
                max_median: 0.001,
                min_on: 0.85,
                water: WaterExpect::Dry,
            },
            Row {
                query: "4p_semois/4p_semois.sgb",
                min_span: 8.0,
                max_median: 0.001,
                min_on: 0.75,
                water: WaterExpect::Plane(18.99),
            },
            Row {
                query: "8p_coh2_thesteppes_frontline.sgb",
                min_span: 3.0,
                max_median: 0.001,
                min_on: 0.70,
                water: WaterExpect::Plane(5.507),
            },
            Row {
                query: "8p_redball_express/8p_redball_express.sgb",
                min_span: 3.0,
                max_median: 0.001,
                min_on: 0.70,
                water: WaterExpect::Plane(11.735),
            },
            Row {
                query: "8p_whiteball_express/8p_whiteball_express.sgb",
                min_span: 3.0,
                max_median: 0.001,
                min_on: 0.70,
                water: WaterExpect::Plane(10.7),
            },
            Row {
                query: "8p_port_of_hamburg/8p_port_of_hamburg.sgb",
                min_span: 2.0,
                max_median: 0.001,
                min_on: 0.50,
                water: WaterExpect::Plane(10.75),
            },
            Row {
                query: "2p_sturzdorf/2p_sturzdorf.sgb",
                min_span: 10.0,
                max_median: 0.001,
                min_on: 0.70,
                water: WaterExpect::Basins(&[9.453, 11.29]),
            },
            Row {
                query: "vilshanka/vilshanka.sgb",
                min_span: 3.0,
                max_median: 0.001,
                min_on: 0.85,
                water: WaterExpect::Plane(9.5),
            },
            Row {
                query: "4p_ettelbruck_station/4p_ettelbruck_station.sgb",
                min_span: 8.0,
                max_median: 0.04,
                min_on: 0.40,
                water: WaterExpect::Plane(7.0),
            },
            Row {
                query: "2p_road_to_kharkov/2p_road_to_kharkov.sgb",
                min_span: 12.0,
                max_median: 0.001,
                min_on: 0.85,
                water: WaterExpect::Plane(19.356),
            },
        ];
        assert!(rows.len() >= 10);

        for row in rows {
            let stem = row
                .query
                .trim_end_matches(".sgb")
                .split('/')
                .next_back()
                .unwrap_or(row.query);
            let hits: Vec<_> = catalog
                .iter()
                .filter(|entry| entry.scenario_path.contains(stem))
                .collect();
            assert!(!hits.is_empty(), "{stem} is not in the official mp catalog");
            // Sturzdorf is an official scenario, but its `.options` leaves it
            // out of `visible_in_lobby`. Every other row is in the lobby rotation.
            assert!(
                hits.iter().any(|entry| entry.lobby_visible) || stem.contains("sturzdorf"),
                "{stem} is in the catalog but hidden from the lobby: {}",
                hits[0].scenario_path
            );
            let map = ScenarioMap::load_from_vfs(&vfs, row.query).expect(row.query);
            assert!(
                map.vfs_base.contains(row.query.trim_end_matches(".sgb")),
                "{} loaded {}",
                row.query,
                map.vfs_base
            );
            let hf = &map.heightfield;
            assert_eq!(hf.cell_size, 1.0, "{}", row.query);
            assert_eq!(hf.heights.len(), hf.width * hf.height, "{}", row.query);
            assert!(hf.min_height.is_finite() && hf.max_height.is_finite());
            let (play_min, play_max) = playable_samples(&map, 8.0);
            let span = play_max - play_min;
            assert!(
                play_min + 0.05 >= hf.min_height && play_max - 0.05 <= hf.max_height,
                "{} playable {:.2}..{:.2} escaped the HFLD {:.2}..{:.2}",
                row.query,
                play_min,
                play_max,
                hf.min_height,
                hf.max_height
            );
            assert!(
                span > row.min_span,
                "{} playable span {span:.2} ({play_min:.2}..{play_max:.2}) is flatter than the authored heightfield",
                row.query
            );

            let ents = &map.placed_entities;
            assert!(
                ents.len() > 200,
                "{} has {} entities",
                row.query,
                ents.len()
            );
            let stats = |f: &dyn Fn(f32, f32) -> f32| -> (f32, f32) {
                let mut err: Vec<f32> = ents
                    .iter()
                    .map(|p| (p.pos[1] - f(p.pos[0], p.pos[2])).abs())
                    .collect();
                let on = err.iter().filter(|v| **v < 0.001).count() as f32 / err.len() as f32;
                err.sort_by(|a, b| a.partial_cmp(b).unwrap());
                (err[err.len() / 2], on)
            };
            let (median, on) = stats(&|x, z| hf.sample_world(x, z));
            let (flip_z, on_fz) = stats(&|x, z| hf.sample_world(x, -z));
            let (flip_x, on_fx) = stats(&|x, z| hf.sample_world(-x, z));
            let (swap, on_sw) = stats(&|x, z| hf.sample_world(z, x));
            let marks = map.water_marks();
            let mut ys: Vec<f32> = marks.iter().map(|m| m.y).collect();
            ys.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!(
                "{:48} play {play_min:7.2}..{play_max:7.2} span {span:6.2}  full {:>7.2}..{:<7.2}  props {:5.1}% med {:.4}  water {:?} marks {ys:?}",
                row.query,
                hf.min_height,
                hf.max_height,
                on * 100.0,
                median,
                map.water_height(),
            );
            assert!(median < row.max_median, "{} median {median}", row.query);
            assert!(
                on > row.min_on,
                "{} {:.1}% on the surface",
                row.query,
                on * 100.0
            );
            assert!(
                median + 0.02 < flip_z
                    && median + 0.02 < flip_x
                    && median + 0.02 < swap
                    && on > on_fz
                    && on > on_fx
                    && on > on_sw,
                "{} orientation: correct med {median:.4} ({:.1}%) vs (x,-z) {flip_z:.3} ({:.1}%) (-x,z) {flip_x:.3} ({:.1}%) (z,x) {swap:.3} ({:.1}%)",
                row.query,
                on * 100.0,
                on_fz * 100.0,
                on_fx * 100.0,
                on_sw * 100.0
            );
            match row.water {
                WaterExpect::Dry => {
                    assert!(
                        marks.is_empty(),
                        "{} unexpectedly has water {ys:?}",
                        row.query
                    );
                    assert!(map.water_height().is_none());
                }
                WaterExpect::Plane(y) => {
                    let got = map.water_height().unwrap_or_else(|| {
                        panic!("{} has no single plane, marks {ys:?}", row.query)
                    });
                    assert!((got - y).abs() < 0.05, "{} plane {got} != {y}", row.query);
                }
                WaterExpect::Basins(expect) => {
                    assert!(
                        map.water_height().is_none(),
                        "{} basins collapsed to one plane",
                        row.query
                    );
                    for want in expect {
                        assert!(
                            ys.iter().any(|got| (got - want).abs() < 0.05),
                            "{} missing water {want}, have {ys:?}",
                            row.query
                        );
                    }
                }
            }
        }
    }

    fn marker(id: u32, x: f32, z: f32, yaw: f32) -> PlacedEntity {
        PlacedEntity {
            id,
            ebp_name: BASE_DEFENSE_MARKER.into(),
            basis_x: [yaw.pcos(), 0.0, -yaw.psin()],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [yaw.psin(), 0.0, yaw.pcos()],
            pos: [x, 0.0, z],
        }
    }

    fn start(x: f32, z: f32, owner_id: i32) -> MapPoint {
        MapPoint {
            x,
            y: z,
            owner_id,
            ebp_name: "starting_position_shared_territory".into(),
        }
    }

    /// `bunker_marker` entities become base-defense sites tied to their nearest start, with
    /// the marker's +Z basis as the facing; far markers and other entities are left out.
    #[test]
    fn authored_base_defenses_come_from_bunker_markers() {
        let bytes = sgb_with_marks(&[]);
        let mut map =
            ScenarioMap::from_sgb_bytes("synthetic-base-defense".into(), tiny_info("bd"), &bytes)
                .expect("parse");
        map.info.playable_width = 400.0;
        map.info.playable_height = 400.0;
        map.info.points = vec![start(-120.0, 0.0, 1000), start(120.0, 0.0, 1001)];
        map.placed_entities = vec![
            marker(1, -90.0, 10.0, std::f32::consts::FRAC_PI_2),
            marker(2, -95.0, -12.0, 1.2),
            marker(3, 90.0, 0.0, -std::f32::consts::FRAC_PI_2),
            marker(4, 0.0, 0.0, 0.0),
            PlacedEntity {
                ebp_name: "territory_point_mp".into(),
                ..marker(5, -100.0, 0.0, 0.0)
            },
        ];
        let all = map.authored_base_defenses();
        assert_eq!(all.len(), 4, "only bunker_marker entities");
        let west = map.authored_base_defenses_near(-120.0, 0.0);
        assert_eq!(west.iter().map(|d| d.entity_id).collect::<Vec<_>>(), [1, 2]);
        assert!((west[0].yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((west[1].yaw - 1.2).abs() < 1e-5);
        assert!((west[0].start_dist - (30.0f32.powi(2) + 10.0f32.powi(2)).sqrt()).abs() < 1e-3);
        let east = map.authored_base_defenses_near(120.0, 0.0);
        assert_eq!(east.iter().map(|d| d.entity_id).collect::<Vec<_>>(), [3]);
        // The centre marker is 120 m from both starts: no base claims it.
        assert!(
            all.iter()
                .any(|d| d.entity_id == 4 && d.start_dist > BASE_DEFENSE_MARKER_MAX_DIST_M)
        );
        assert!(
            map.authored_base_defenses_near(0.0, 0.0).is_empty(),
            "not a start"
        );
    }

    /// `map_entry_point` entities become arrival sites tied to their nearest start, with
    /// their distance inside the playable border (Milestone 40).
    #[test]
    fn authored_entry_points_come_from_map_entry_point_markers() {
        let bytes = sgb_with_marks(&[]);
        let mut map =
            ScenarioMap::from_sgb_bytes("synthetic-entry-point".into(), tiny_info("ep"), &bytes)
                .expect("parse");
        map.info.playable_width = 400.0;
        map.info.playable_height = 300.0;
        map.info.points = vec![start(-120.0, 0.0, 1000), start(120.0, 0.0, 1001)];
        map.placed_entities = vec![
            PlacedEntity {
                ebp_name: MAP_ENTRY_POINT_MARKER.into(),
                ..marker(7, -170.0, 20.0, -std::f32::consts::FRAC_PI_2)
            },
            PlacedEntity {
                ebp_name: "MAP_ENTRY_POINT".into(),
                ..marker(3, 199.0, -10.0, std::f32::consts::FRAC_PI_2)
            },
            PlacedEntity {
                ebp_name: MAP_ENTRY_POINT_MARKER.into(),
                ..marker(9, 210.0, 0.0, 0.0)
            },
            marker(1, -90.0, 10.0, 0.0),
        ];
        let eps = map.authored_entry_points();
        assert_eq!(
            eps.iter().map(|e| e.entity_id).collect::<Vec<_>>(),
            [7, 3, 9],
            "by start, then id"
        );
        assert_eq!(eps[0].nearest_start_idx, 0);
        assert!(
            (eps[0].edge_dist - 30.0).abs() < 1e-4,
            "{}",
            eps[0].edge_dist
        );
        assert!((eps[0].start_dist - (50.0f32.powi(2) + 20.0f32.powi(2)).sqrt()).abs() < 1e-3);
        assert!((eps[0].yaw + std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!(eps[0].passable);
        assert_eq!(eps[1].nearest_start_idx, 1);
        assert!((eps[1].edge_dist - 1.0).abs() < 1e-4);
        assert!(
            eps[2].edge_dist < 0.0 && !eps[2].passable,
            "outside the playable rect"
        );
    }

    /// Per-map base-defense audit of the official rotation: every map's authored
    /// `bunker_marker` sites (count, distance to their start, passability, facing). Two-player
    /// maps give each start two or more sites; every site sits 20-65 m from its start (clear
    /// of the HQ, inside the base); the sites mostly face the front.
    #[test]
    fn official_rotation_base_defense_markers() {
        let Some(dir) = poz2_vfs::discover_coh2_install(None).ok() else {
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&dir, "english") else {
            return;
        };
        // (scenario, starts, authored markers, impassable markers), read from the archive.
        let rows: [(&str, usize, usize, usize); 14] = [
            ("(2-4)_langres/langres.sgb", 2, 7, 0),
            (
                "2p_faymonville_approach/2p_faymonville_approach.sgb",
                2,
                8,
                0,
            ),
            (
                "2p_crossing_in_the_woods/2p_crossing_in_the_woods.sgb",
                2,
                6,
                0,
            ),
            ("2p_kholodnaya_ferma_battlefield.sgb", 2, 6, 0),
            (
                "2p_minsk_pocket_frontline/2p_minsk_pocket_frontline.sgb",
                2,
                5,
                0,
            ),
            ("6p_hill_331/6p_hill_331.sgb", 8, 14, 0),
            ("2p_angoville_farms/2p_angoville_farms.sgb", 2, 9, 0),
            ("4p_semois/4p_semois.sgb", 4, 8, 0),
            ("8p_coh2_thesteppes_frontline.sgb", 8, 16, 0),
            ("8p_redball_express/8p_redball_express.sgb", 8, 10, 0),
            ("8p_whiteball_express/8p_whiteball_express.sgb", 8, 22, 2),
            ("8p_port_of_hamburg/8p_port_of_hamburg.sgb", 8, 13, 0),
            ("vilshanka/vilshanka.sgb", 2, 9, 0),
            ("2p_road_to_kharkov/2p_road_to_kharkov.sgb", 2, 4, 0),
        ];
        for (query, n_starts, n_markers, n_blocked) in rows {
            let map = ScenarioMap::load_from_vfs(&vfs, query).expect(query);
            let starts = map.starting_positions();
            assert_eq!(starts.len(), n_starts, "{query} starts");
            let sites = map.authored_base_defenses();
            assert_eq!(sites.len(), n_markers, "{query} bunker_marker count");
            let blocked = sites.iter().filter(|d| !d.passable).count();
            assert_eq!(blocked, n_blocked, "{query} markers on impassable ground");
            let center = (0.0f32, 0.0f32);
            let mut per_start = vec![0usize; starts.len()];
            let (mut front_sum, mut front_pos) = (0.0f32, 0usize);
            for d in &sites {
                assert!(
                    d.nearest_start_idx < starts.len(),
                    "{query} {}",
                    d.entity_id
                );
                assert!(
                    (20.0..=65.0).contains(&d.start_dist),
                    "{query} marker {} is {:.1} m from its start",
                    d.entity_id,
                    d.start_dist
                );
                let (sx, sz) = starts[d.nearest_start_idx];
                let (fx, fz) = (d.yaw.psin(), d.yaw.pcos());
                let tc = (center.0 - sx, center.1 - sz);
                let tl = (tc.0 * tc.0 + tc.1 * tc.1).sqrt().max(1e-3);
                let front = (fx * tc.0 + fz * tc.1) / tl;
                front_sum += front;
                front_pos += usize::from(front > 0.0);
                if d.passable {
                    per_start[d.nearest_start_idx] += 1;
                }
                let near = map.authored_base_defenses_near(sx, sz);
                assert_eq!(near.iter().any(|n| n.entity_id == d.entity_id), d.passable);
            }
            // The marker's +Z basis is its firing facing: across the rotation the sites face
            // the front (the map centre from their start), a few covering a flank road.
            let n = sites.len().max(1) as f32;
            assert!(
                front_sum / n > 0.1,
                "{query} sites face the front (mean {:.2})",
                front_sum / n
            );
            assert!(
                front_pos as f32 / n >= 0.6,
                "{query}: {front_pos}/{} sites face the front hemisphere",
                sites.len()
            );
            if n_starts == 2 {
                assert!(
                    per_start.iter().all(|&n| n >= 2),
                    "{query}: every start has two or more base-defense sites {per_start:?}"
                );
            }
            assert!(
                per_start.iter().filter(|&&n| n > 0).count() >= 2,
                "{query} {per_start:?}"
            );
        }
    }

    fn mount_installed() -> Option<poz2_vfs::Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        poz2_vfs::Vfs::mount(&dir, "english").ok()
    }

    /// The big and non-square maps JD plays: every HQ start and capture point sits
    /// inside the `.info` playable rect, the `.info` size matches the terrain header
    /// (`TERR/INFO`, not swapped), the territory grid covers that rect at 2 m, and
    /// every start and flag falls in a real sector.
    #[test]
    fn installed_big_and_non_square_maps_keep_starts_and_points_inside_the_playable_rect() {
        let Some(vfs) = mount_installed() else {
            return;
        };
        for (query, want_w, want_h) in [
            ("8p_coh2_city_17_spring_frontline", 544.0, 608.0),
            ("8p_redball_express/8p_redball_express", 544.0, 384.0),
            ("8p_whiteball_express/8p_whiteball_express", 544.0, 384.0),
            ("8p_nordwind/8p_nordwind", 480.0, 480.0),
            (
                "2p_faymonville_approach/2p_faymonville_approach",
                384.0,
                320.0,
            ),
            (
                "2p_minsk_pocket_frontline/2p_minsk_pocket_frontline",
                320.0,
                416.0,
            ),
            ("(2-4)_langres/langres", 352.0, 352.0),
        ] {
            let map = ScenarioMap::load_from_vfs(&vfs, query).expect("load map");
            let (pw, ph) = (map.info.playable_width, map.info.playable_height);
            assert_eq!(
                (pw, ph),
                (want_w, want_h),
                "{query} .info mapsize is [width, height]"
            );

            let bytes = vfs.read(&format!("{}.sgb", map.vfs_base)).expect("sgb");
            let chunky = ChunkyFile::parse(&bytes).expect("chunky");
            let terr = chunky
                .find_path(&["SCEN", "GEWD", "TERR", "INFO"])
                .expect("TERR/INFO");
            let f = |o: usize| f32::from_le_bytes(terr.data[o..o + 4].try_into().unwrap());
            assert_eq!((f(16), f(20)), (pw, ph), "{query} TERR/INFO playable size");

            let starts = map.starting_positions();
            assert!(starts.len() >= 2, "{query}");
            let half_w = pw * 0.5;
            let half_h = ph * 0.5;
            let inside = |x: f32, z: f32| x > -half_w && x < half_w && z > -half_h && z < half_h;
            for &(x, z) in &starts {
                assert!(inside(x, z), "{query} start ({x}, {z}) outside {pw}x{ph}");
            }
            let flags: Vec<&MapPoint> = map
                .info
                .points
                .iter()
                .filter(|p| !p.ebp_name.contains("starting_position"))
                .collect();
            assert!(flags.len() >= 5, "{query}");
            for p in &flags {
                assert!(
                    inside(p.x, p.y),
                    "{query} {} ({}, {}) outside",
                    p.ebp_name,
                    p.x,
                    p.y
                );
            }
            // Each `.info` start is also an `.sgb` entity at the same (x, z): one axis convention.
            for &(x, z) in &starts {
                assert!(
                    map.placed_entities.iter().any(|e| {
                        e.ebp_name.contains("starting_position")
                            && (e.pos[0] - x).abs() < 0.5
                            && (e.pos[2] - z).abs() < 0.5
                    }),
                    "{query} start ({x}, {z}) has no matching sgb entity"
                );
            }

            let terr = map.territory.as_ref().expect("territory");
            assert_eq!(
                (terr.width * 2, terr.height * 2),
                (pw as usize, ph as usize),
                "{query} territory is 2 m cells over the playable rect"
            );
            for &(x, z) in &starts {
                assert_ne!(
                    terr.sector_at_world(x, z, pw, ph),
                    0,
                    "{query} start sector"
                );
            }
            for p in &flags {
                assert_ne!(
                    terr.sector_at_world(p.x, p.y, pw, ph),
                    0,
                    "{query} {} at ({}, {}) has no sector",
                    p.ebp_name,
                    p.x,
                    p.y
                );
            }
            let distinct: std::collections::BTreeSet<u8> =
                terr.sectors.iter().copied().filter(|&s| s != 0).collect();
            assert!(distinct.len() >= 10, "{query} sectors {distinct:?}");
            assert!(terr.adjacency().values().all(|n| !n.is_empty()), "{query}");
            assert!(
                map.cover.width * 2 >= pw as usize && map.cover.height * 2 >= ph as usize,
                "{query} cover grid {}x{} keeps 2 m cells",
                map.cover.width,
                map.cover.height
            );
        }

        let c17 = ScenarioMap::load_from_vfs(&vfs, "8p_coh2_city_17_spring_frontline").unwrap();
        assert_eq!((c17.heightfield.width, c17.heightfield.height), (865, 929));
        let t = c17.territory.as_ref().unwrap();
        let distinct: std::collections::BTreeSet<u8> =
            t.sectors.iter().copied().filter(|&s| s != 0).collect();
        assert_eq!(distinct.len(), 22, "City 17 has 22 sectors");
        // Same-team starts share their HQ sector (two per corner).
        let starts = c17.starting_positions();
        let sec = |i: usize| t.sector_at_world(starts[i].0, starts[i].1, 544.0, 608.0);
        assert_eq!(sec(0), sec(1));
        assert_eq!(sec(2), sec(3));
    }

    /// Every official map: `.info` mapsize equals the terrain header, and the compiled
    /// `WLDI` territory grid holds sectors while the editor copy is empty.
    #[test]
    fn installed_official_maps_carry_their_territory_in_the_compiled_world_grid() {
        let Some(vfs) = mount_installed() else {
            return;
        };
        let rows = crate::catalog::scan_official_mp_maps(&vfs, None);
        assert!(rows.len() > 100);
        let mut editor_empty = 0usize;
        for row in &rows {
            let base = row.scenario_path.trim_end_matches(".sgb");
            let info = parse_info_lua(&String::from_utf8_lossy(
                &vfs.read(&format!("{base}.info")).unwrap(),
            ));
            let bytes = vfs.read(&row.scenario_path).unwrap();
            let chunky = ChunkyFile::parse(&bytes).unwrap();
            let terr = chunky.find_path(&["SCEN", "GEWD", "TERR", "INFO"]).unwrap();
            let f = |o: usize| f32::from_le_bytes(terr.data[o..o + 4].try_into().unwrap());
            assert_eq!(
                (f(16), f(20)),
                (info.playable_width, info.playable_height),
                "{}",
                row.scenario_path
            );
            let grid = parse_territory_grid(&chunky).expect("territory");
            assert!(
                grid.sectors.iter().any(|&s| s != 0),
                "{} territory empty",
                row.scenario_path
            );
            let editor = chunky
                .find_path(&TERRITORY_EDITOR_CELL_PATH)
                .and_then(|c| decode_territory_cells(c.data));
            if editor.is_none_or(|g| g.sectors.iter().all(|&s| s == 0)) {
                editor_empty += 1;
            }
        }
        assert_eq!(
            editor_empty,
            rows.len(),
            "editor TRTY grid is a zero placeholder"
        );
    }

    #[test]
    fn territory_prefers_the_compiled_world_grid() {
        let grid = decode_territory_cells(&[2, 0, 0, 0, 1, 0, 0, 0, 0x83, 4]).unwrap();
        assert_eq!((grid.width, grid.height), (2, 1));
        assert_eq!(
            grid.sectors,
            vec![3, 4],
            "capture-circle bit 0x80 is masked off"
        );
        assert!(decode_territory_cells(&[2, 0, 0, 0, 2, 0, 0, 0, 1]).is_none());
    }

    #[test]
    fn cover_classes_by_folder_and_by_name() {
        let folders = EbpFolderIndex::from_pairs([
            (
                "concrete_l_04",
                "attrib/ebps/environment/art_ambient/objects/walls/stone",
            ),
            (
                "concrete_m_03",
                "attrib/ebps/environment/art_ambient/objects/walls/stone",
            ),
            (
                "support_03",
                "attrib/ebps/environment/art_ambient/objects/walls/support",
            ),
            (
                "fence_wall_01",
                "attrib/ebps/environment/art_ambient/objects/walls/wood",
            ),
            (
                "iron_gate_l_01",
                "attrib/ebps/environment/art_ambient/objects/walls/metal",
            ),
            (
                "wood_dark_l_01",
                "attrib/ebps/environment/art_ambient/objects/barrels",
            ),
            (
                "metal_m_01",
                "attrib/ebps/environment/art_ambient/objects/barrels",
            ),
            (
                "sandbag_section_02",
                "attrib/ebps/environment/art_ambient/objects/defenses/sandbags",
            ),
            (
                "brick01_3x3x3_residential",
                "attrib/ebps/environment/art_ambient/buildings/normandy_industrial/buildings/brick01_3x3x3_residential",
            ),
            (
                "brickwall_house_02",
                "attrib/ebps/environment/art_ambient/buildings/rural/brickwall_house_02",
            ),
        ]);
        let class = |n: &str| classify_cover_prop(n, folders.folder_of(n));
        // Retail `obj_cover_ext`: concrete_m_03 is a low slab (tp_light); the tall
        // concrete_l_04 has no cover_ext and keeps the folder's heavy wall class.
        for n in ["concrete_l_04", "support_03", "sandbag_section_02"] {
            let c = class(n).unwrap_or_else(|| panic!("{n}"));
            assert_eq!(c.level, 2, "{n} is heavy cover");
            assert!(c.destructible, "{n} breaks");
        }
        for n in [
            "concrete_m_03",
            "fence_wall_01",
            "iron_gate_l_01",
            "wood_dark_l_01",
            "metal_m_01",
        ] {
            let c = class(n).unwrap_or_else(|| panic!("{n}"));
            assert_eq!(c.level, 1, "{n} is light cover");
            assert!(c.destructible, "{n} breaks");
        }
        // Buildings stay solid, even with "wall" in the name.
        assert!(class("brick01_3x3x3_residential").is_none());
        assert!(class("brickwall_house_02").is_none());
        let cottage = classify_cover_prop("stone_cottage_01", None).unwrap();
        assert!(!cottage.destructible);

        // Without folders the names still carry the obvious cases.
        for (n, level) in [
            ("concrete_l_04", 2),
            ("metalpanel_concrete_m_02", 2),
            ("brick_m_01", 2),
            ("sandbag_section_03", 2),
            ("fuel_barrel_stack_02", 2),
            ("fence_wall_01", 1),
            ("russian_fence_01", 1),
            ("bush_row_03", 1),
        ] {
            let c = classify_cover_prop(n, None).unwrap_or_else(|| panic!("{n}"));
            assert_eq!(c.level, level, "{n}");
            assert!(c.destructible, "{n}");
        }
        for n in ["brick01_3x1_01", "concrete_slab", "victory_point"] {
            assert!(classify_cover_prop(n, None).is_none(), "{n}");
        }
        // Retail files the concrete trench post as tp_heavy cover.
        assert_eq!(
            classify_cover_prop("trench_concrete_post_01", None).map(|c| c.level),
            Some(2)
        );
    }

    /// JD: City 17's tall concrete walls and barrels never broke when driven through.
    /// They were not cover objects at all. Now they are, and the houses are not.
    #[test]
    fn installed_city_17_walls_barrels_and_sandbags_are_crushable_cover() {
        let Some(vfs) = mount_installed() else {
            return;
        };
        let mut map = ScenarioMap::load_from_vfs(&vfs, "8p_coh2_city_17_spring_frontline").unwrap();
        let by_id: HashMap<u32, &CoverObject> =
            map.cover.objects.iter().map(|o| (o.entity_id, o)).collect();
        let mut seen = HashMap::<&str, usize>::new();
        for e in &map.placed_entities {
            let n = e.ebp_name.as_str();
            let crushable = [
                "concrete_l_04",
                "concrete_m_03",
                "concrete_m_04",
                "metalpanel_concrete_m_02",
                "brick_m_01",
                "fuel_barrel_stack_02",
                "wood_dark_l_01",
                "metal_m_01",
                "rusted_metal_m_01",
                "sandbag_section_02",
                "sandbag_section_03",
                "fence_wall_01",
                "russian_fence_01",
                "crates_wood_l_01",
                "bush_row_01",
                "wild_hedge_fall_02",
            ];
            if crushable.contains(&n) {
                let obj = by_id
                    .get(&e.id)
                    .unwrap_or_else(|| panic!("{n} #{} not cover", e.id));
                assert!(obj.destructible, "{n} must be crushable");
                *seen.entry(n).or_default() += 1;
            }
            if n.starts_with("brick01_") || n.contains("residential") || n.contains("warehouse") {
                assert!(
                    !by_id.contains_key(&e.id),
                    "{n} is a solid building, not cover"
                );
            }
        }
        assert_eq!(seen.get("concrete_l_04"), Some(&189));
        assert_eq!(seen.get("sandbag_section_02"), Some(&38));
        assert_eq!(seen.get("fuel_barrel_stack_02"), Some(&12));

        // A tank rolling over a concrete wall knocks it down.
        let wall = map
            .placed_entities
            .iter()
            .find(|e| e.ebp_name == "concrete_l_04")
            .unwrap()
            .clone();
        let crushed = map
            .cover
            .destroy_objects_near(wall.pos[0], wall.pos[2], 3.2, 544.0, 608.0);
        assert!(crushed.contains(&wall.id));
    }

    // ---- Milestone 20 ----------------------------------------------------------------

    fn slot_start(owner_id: i32, x: f32, y: f32) -> MapPoint {
        MapPoint {
            x,
            y,
            owner_id,
            ebp_name: "starting_position_shared_territory".into(),
        }
    }

    /// Retail slots 1000.. split into halves: the lower half is one team, the upper the
    /// other, whatever order the `.info` lists them in.
    #[test]
    fn team_start_groups_split_the_retail_slots_in_halves() {
        let pts = vec![
            slot_start(1005, -200.0, 40.0),
            slot_start(1000, 210.0, -60.0),
            slot_start(1003, 205.0, 90.0),
            slot_start(1004, -190.0, -80.0),
            slot_start(1001, 200.0, 10.0),
            slot_start(1006, -210.0, 100.0),
            slot_start(1002, 190.0, -120.0),
            slot_start(1007, -205.0, -20.0),
            MapPoint {
                x: 0.0,
                y: 0.0,
                owner_id: -1,
                ebp_name: "victory_point".into(),
            },
        ];
        let [a, b] = team_start_groups(&pts);
        assert_eq!(
            a,
            vec![
                (210.0, -60.0),
                (200.0, 10.0),
                (190.0, -120.0),
                (205.0, 90.0)
            ]
        );
        assert_eq!(
            b,
            vec![
                (-190.0, -80.0),
                (-200.0, 40.0),
                (-210.0, 100.0),
                (-205.0, -20.0)
            ]
        );
        // Two starts with no owner ids keep their listed order (the legacy 1v1).
        let two = vec![slot_start(0, -80.0, 0.0), slot_start(0, 80.0, 0.0)];
        assert_eq!(
            team_start_groups(&two),
            [vec![(-80.0, 0.0)], vec![(80.0, 0.0)]]
        );
        // Owner ids that interleave the sides fall back to a spatial split.
        let mixed = vec![
            slot_start(1000, -100.0, 0.0),
            slot_start(1001, 100.0, 0.0),
            slot_start(1002, -100.0, 30.0),
            slot_start(1003, 100.0, 30.0),
        ];
        let [a, b] = team_start_groups(&mixed);
        assert!(
            a.iter().all(|p| p.0 < 0.0) && b.iter().all(|p| p.0 > 0.0),
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn a_shell_wears_a_prop_by_the_distance_to_its_footprint() {
        let boat = CoverObject {
            entity_id: 7,
            half_len: 12.0,
            half_depth: 2.0,
            hp: 100.0,
            max_hp: 100.0,
            ..Default::default()
        };
        assert_eq!(boat.distance_to_box(11.0, 1.0), 0.0);
        assert!((boat.distance_to_box(15.0, 6.0) - 5.0).abs() < 1e-5);
        let rock = CoverObject { entity_id: 8, x: 13.0, max_hp: 0.0, hp: 0.0, ..boat.clone() };
        let mut grid = CoverGrid { width: 0, height: 0, cells: Vec::new(), objects: vec![boat, rock] };
        let near = grid.wear_objects_near(13.0, 0.0, 4.0, 100.0, 100.0, |_, gap| 60.0 - gap);
        assert_eq!(near.damaged, vec![(7, 41.0)], "one metre off its bow");
        assert!(near.destroyed.is_empty());
        let gone = grid.wear_objects_near(13.0, 0.0, 4.0, 100.0, 100.0, |_, _| 60.0);
        assert_eq!(gone.destroyed, vec![7]);
        assert!(gone.reach >= 25.0, "its stern lies {} m off", gone.reach);
        assert_eq!(grid.objects.len(), 1, "nothing breaks a prop without hitpoints");
        assert!(grid.breach_objects_near(13.0, 0.0, 4.0, 100.0, 100.0).is_empty());
    }

    #[test]
    fn crush_tiers_follow_retail_impass_ext() {
        assert!(CrushTier::Light.crushed_by(CrushTier::Light));
        assert!(!CrushTier::Medium.crushed_by(CrushTier::Light));
        assert!(CrushTier::Medium.crushed_by(CrushTier::Medium));
        assert!(!CrushTier::Heavy.crushed_by(CrushTier::Medium));
        assert!(CrushTier::Heavy.crushed_by(CrushTier::Heavy));
        assert!(!CrushTier::Uncrushable.crushed_by(CrushTier::Heavy));
        let sorted = RETAIL_PROP_CRUSH.windows(2).all(|w| w[0].0 < w[1].0);
        assert!(
            sorted,
            "RETAIL_PROP_CRUSH must stay sorted for the binary search"
        );
        assert_eq!(
            retail_crush_profile("wild_hedge_01"),
            Some((CrushTier::Heavy, HEDGEROW_HP))
        );
        assert!(is_heavy_hedgerow("wild_hedge_01") && is_heavy_hedgerow("winter_hedge_02"));
        assert!(!is_heavy_hedgerow("dead_hedge_01"));
        assert_eq!(
            crush_profile_for_prop("wild_hedge_02", None).0,
            CrushTier::Heavy
        );
        assert_eq!(
            crush_profile_for_prop("some_unknown_bush", None).0,
            CrushTier::Light
        );
    }

    /// A blast chips a hedgerow (350 HP) until it breaks; a demolition charge breaches it
    /// outright; a medium crusher leaves it, a heavy one flattens it.
    #[test]
    fn hedgerow_takes_damage_breach_and_heavy_crush() {
        let hedge = |id: u32, x: f32| CoverObject {
            entity_id: id,
            x,
            z: 0.0,
            half_len: 3.0,
            half_depth: 1.0,
            crush_tier: CrushTier::Heavy,
            hp: HEDGEROW_HP,
            max_hp: HEDGEROW_HP,
            blocks_infantry: true,
            ..CoverObject::default()
        };
        let mut grid = CoverGrid {
            width: 64,
            height: 64,
            cells: vec![1; 64 * 64],
            objects: vec![hedge(1, 0.0), hedge(2, 20.0)],
        };
        assert!(
            grid.crush_objects_near(0.0, 0.5, 2.0, CrushTier::Medium, 128.0, 128.0)
                .is_empty()
        );
        let r = grid.damage_objects_near(0.0, 1.0, 4.0, 160.0, 128.0, 128.0);
        assert!(r.destroyed.is_empty());
        assert_eq!(r.damaged, vec![(1, HEDGEROW_HP - 160.0)]);
        let r = grid.damage_objects_near(0.0, 1.0, 4.0, 160.0, 128.0, 128.0);
        assert!(r.destroyed.is_empty());
        let r = grid.damage_objects_near(0.0, 1.0, 4.0, 160.0, 128.0, 128.0);
        assert_eq!(r.destroyed, vec![1], "the third AT shell opens it");
        assert_eq!(
            grid.breach_objects_near(20.0, 1.0, 3.0, 128.0, 128.0),
            vec![2]
        );
        grid.objects.push(hedge(3, -20.0));
        assert_eq!(
            grid.crush_objects_near(-20.0, 0.5, 1.8, CrushTier::Heavy, 128.0, 128.0),
            vec![3]
        );
    }

    /// The first block's cell values as the ranked maps hold them: open ground, the four
    /// `impass_ext` flag ladders with and without the no-building bit, and terrain.
    #[test]
    fn compiled_cells_read_as_the_crush_tier_they_stop() {
        for open in [0x00u8, 0x10, 0x1f, 0x80, 0x90] {
            assert_eq!(compiled_cell_blocks(open), None, "{open:#04x}");
        }
        for (cell, tier) in [
            (0x30u8, CrushTier::Light),
            (0xb0, CrushTier::Light),
            (0x38, CrushTier::Medium),
            (0xb8, CrushTier::Medium),
            (0x3c, CrushTier::Heavy),
            (0xbc, CrushTier::Heavy),
            (0x3e, CrushTier::Uncrushable),
            (0xbe, CrushTier::Uncrushable),
            (0x3f, CrushTier::Uncrushable),
            (0xbf, CrushTier::Uncrushable),
        ] {
            assert_eq!(compiled_cell_blocks(cell), Some(tier), "{cell:#04x}");
        }
        let grid = ImpassGrid {
            width: 4,
            height: 2,
            cells: vec![0, 0x30, 0, 0, 0, 0, 0, 0xbe],
        };
        assert_eq!(grid.cell_world(-0.5, -0.5, 4.0, 2.0), Some(0x30));
        assert_eq!(grid.cell_world(1.5, 0.5, 4.0, 2.0), Some(0xbe));
        assert_eq!(grid.cell_world(2.5, 0.5, 4.0, 2.0), None);
    }

    /// Compiled `WLDI/IMPS` layer 2 holds every editor-blocked cell (`MEAD/IMPE/imps`) on
    /// City 17, Langres and Red Ball Express, with only a fraction of a percent more, so the
    /// editor grid the sim loads never blocks a road or a doorway the retail game leaves open.
    #[test]
    fn compiled_impass_contains_the_editor_grid() {
        let Some(vfs) = mount_installed() else {
            return;
        };
        for query in [
            "8p_coh2_city_17_spring_frontline",
            "(2-4)_langres/langres",
            "8p_redball_express/8p_redball_express",
        ] {
            let map = ScenarioMap::load_from_vfs(&vfs, query).expect("load map");
            let bytes = vfs.read(&format!("{}.sgb", map.vfs_base)).expect("sgb");
            let chunky = ChunkyFile::parse(&bytes).expect("chunky");
            let (_, compiled) = decode_compiled_impass(&chunky).expect("WLDI/IMPS");
            let editor = map.impass.as_ref().expect("editor impass");
            assert_eq!(
                (compiled.width, compiled.height),
                (editor.width, editor.height),
                "{query}"
            );
            let mut editor_only = 0usize;
            let mut compiled_only = 0usize;
            for (e, c) in editor.cells.iter().zip(&compiled.cells) {
                match (*e != 0, *c & COMPILED_IMPASS_BLOCKED != 0) {
                    (true, false) => editor_only += 1,
                    (false, true) => compiled_only += 1,
                    _ => {}
                }
            }
            let n = editor.cells.len();
            assert_eq!(
                editor_only, 0,
                "{query}: editor blocks cells the game leaves open"
            );
            assert!(
                compiled_only * 100 < n,
                "{query}: {compiled_only} of {n} only in the compiled grid"
            );
        }
    }

    /// Retail slot halves sit on opposite sides of every 8-player map (owner 1000-1003 vs
    /// 1004-1007), and a 1v1 between the two first slots spans most of the map.
    #[test]
    fn installed_team_starts_face_each_other() {
        let Some(vfs) = mount_installed() else {
            return;
        };
        let mut queries: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.ends_with(".sgb"))
            .filter(|e| {
                let p = e.vfs_path.to_ascii_lowercase();
                p.contains("city_17") || p.contains("redball") || p.contains("whiteball")
            })
            .map(|e| e.vfs_path.trim_end_matches(".sgb").to_string())
            .collect();
        queries.sort();
        queries.dedup();
        assert!(queries.len() >= 3, "{queries:?}");
        for q in queries {
            let Ok(map) = ScenarioMap::load_from_vfs(&vfs, &q) else {
                continue;
            };
            let [a, b] = map.team_starting_positions();
            assert!(!a.is_empty() && a.len() == b.len(), "{q}: {a:?} {b:?}");
            let centroid = |g: &[(f32, f32)]| {
                let n = g.len() as f32;
                (
                    g.iter().map(|p| p.0).sum::<f32>() / n,
                    g.iter().map(|p| p.1).sum::<f32>() / n,
                )
            };
            let (ca, cb) = (centroid(&a), centroid(&b));
            let span = map.info.playable_width.max(map.info.playable_height);
            let apart = ((ca.0 - cb.0).powi(2) + (ca.1 - cb.1).powi(2)).sqrt();
            assert!(
                apart > span * 0.5,
                "{q}: team centroids {ca:?} {cb:?} only {apart:.0} m apart"
            );
            let first = ((a[0].0 - b[0].0).powi(2) + (a[0].1 - b[0].1).powi(2)).sqrt();
            assert!(
                first > span * 0.5,
                "{q}: 1v1 slots {:?} {:?} only {first:.0} m apart",
                a[0],
                b[0]
            );
        }
    }

    #[test]
    fn winter_maps_flag_ice() {
        let Some(vfs) = mount_installed() else {
            return;
        };
        let summer =
            ScenarioMap::load_from_vfs(&vfs, "8p_coh2_city_17_spring_frontline").expect("city 17");
        assert!(!summer.uses_ice() && !summer.is_winter_climate());
        if let Ok(semois) = ScenarioMap::load_from_vfs(&vfs, "2p_semois_winter") {
            assert!(semois.uses_ice(), "{} .options uses_ice", semois.vfs_base);
            assert!(semois.is_winter_climate());
        }
    }
}

#[cfg(test)]
mod m21_cover_tests {
    use super::*;

    fn mount() -> Option<poz2_vfs::Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        poz2_vfs::Vfs::mount(&dir, "english").ok()
    }

    /// The retail cover table agrees with the archive on the props the brief names.
    #[test]
    fn retail_cover_table_is_sorted_and_names_the_classic_props() {
        assert!(RETAIL_PROP_COVER.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(RETAIL_PROP_COVER.len() > 800);
        for (n, level) in [
            ("farmfence_01", 1),
            ("white_fence", 1),
            ("crates_wood_l_01", 1),
            ("sandbag_pile_01", 1),
            ("hay_bail_01", 1),
            ("hedgehog_02", 1),
            ("haystack_l_01", 2),
            ("haystack_m_01", 2),
            ("sandbag_wall_01", 2),
            ("sandbag_section_02", 2),
            ("rough_m_01", 2),
            ("brick_m_01", 2),
            ("soviet_tank_trap_01", 2),
            ("fuel_barrel_stack_02", 2),
        ] {
            assert_eq!(retail_cover_level(n), Some(level), "{n}");
        }
        // Retail gives hedgerows and tall fences no obj_cover_ext.
        assert_eq!(retail_cover_level("wild_hedge_01"), None);
        // Props retail calls cover that the name rules missed now count.
        let grave = classify_cover_prop("gravestone_m_01", None).expect("gravestone");
        assert_eq!(grave.level, 2);
        let trap = classify_cover_prop("soviet_tank_trap_01", None).expect("tank trap");
        assert_eq!(trap.level, 2);
    }

    #[test]
    fn prop_cover_sides_are_sorted_and_reach_the_class() {
        assert!(RETAIL_PROP_COVER_SIDES.windows(2).all(|w| w[0].0 < w[1].0));
        for &(stem, directional, shoot_through) in RETAIL_PROP_COVER_SIDES {
            assert_ne!((directional, shoot_through), (true, false), "{stem} is the usual kind");
            assert!(retail_cover_level(stem).is_some(), "{stem} is no cover");
            assert_eq!(retail_cover_sides(stem), (directional, shoot_through));
            if let Some(class) = classify_cover_prop(stem, None) {
                let sides = (class.directional, class.shoot_through);
                assert_eq!(sides, (directional, shoot_through), "{stem}");
            }
        }
        // A stone wall and a hedgerow, which retail gives no cover of its own.
        for stem in ["rough_m_01", "wild_hedge_01"] {
            assert_eq!(retail_cover_sides(stem), (true, false), "{stem}");
        }
        let bush = classify_cover_prop("bush_row_01", None).expect("a bush");
        assert!(!bush.directional && bush.shoot_through);
    }

    /// Bocage pieces take retail's simbox, thick enough that infantry cannot slip through.
    #[test]
    fn hedgerow_class_uses_the_retail_simbox() {
        let c = classify_cover_prop("wild_hedge_01", None).unwrap();
        assert_eq!(c.level, 1);
        assert!((c.half_len - (3.4 + HEDGEROW_OVERLAP_M)).abs() < 1e-4);
        assert!((c.half_depth - 2.0).abs() < 1e-4);
        assert_eq!(hedgerow_footprint("wild_hedge_04"), Some((3.0, 2.4)));
        assert_eq!(hedgerow_footprint("farmfence_01"), None);
        assert_eq!(
            crush_profile_for_prop("wild_hedge_03", None).0,
            CrushTier::Heavy
        );
    }

    /// JD: wooden fences are yellow, haystacks, sandbag walls and stone walls green, on the
    /// maps he plays (Langres and Red Ball Express), read live from the archive.
    #[test]
    fn installed_langres_and_red_ball_cover_levels_match_retail() {
        let Some(vfs) = mount() else {
            return;
        };
        let expect: &[(&str, &[(&str, u8)])] = &[
            (
                "(2-4)_langres/langres",
                &[
                    ("farmfence_01", 1),
                    ("farmfence_02", 1),
                    ("fieldfence_01", 1),
                    ("haystack_m_01", 2),
                    ("rough_m_01", 2),
                    ("wild_hedge_01", 1),
                ],
            ),
            (
                "8p_redball_express/8p_redball_express",
                &[
                    ("farmfence_01", 1),
                    ("white_fence", 1),
                    ("fence_long_01", 1),
                    ("haystack_m_01", 2),
                    ("haystack_l_01", 2),
                    ("hay_pile_m_01", 2),
                    ("sandbag_wall_01", 2),
                    ("sandbag_section_02", 2),
                    ("rough_m_01", 2),
                    ("stone_low_rough", 2),
                    ("sandbag_pile_01", 1),
                ],
            ),
        ];
        for (query, props) in expect {
            let map = ScenarioMap::load_from_vfs(&vfs, query).expect("load map");
            let by_id: HashMap<u32, &CoverObject> =
                map.cover.objects.iter().map(|o| (o.entity_id, o)).collect();
            for (name, level) in props.iter() {
                let ents: Vec<_> = map
                    .placed_entities
                    .iter()
                    .filter(|e| e.ebp_name.eq_ignore_ascii_case(name))
                    .collect();
                assert!(!ents.is_empty(), "{query}: no {name} placed");
                for e in ents {
                    let obj = by_id
                        .get(&e.id)
                        .unwrap_or_else(|| panic!("{query}: {name} #{} is not cover", e.id));
                    assert_eq!(obj.level, *level, "{query}: {name}");
                }
            }
        }
    }

    /// JD: Red Ball's bounds looked too big and its hedgerows too thin. The `.info` mapsize
    /// is the inner playable rect (the terrain runs 144 m / 128 m further on each side),
    /// and every hedgerow is a heavy-crush, infantry-blocking box of retail size whose
    /// pieces overlap along each row.
    #[test]
    fn installed_red_ball_bounds_and_hedgerows() {
        let Some(vfs) = mount() else {
            return;
        };
        let map = ScenarioMap::load_from_vfs(&vfs, "8p_redball_express/8p_redball_express")
            .expect("red ball");
        assert_eq!(
            (map.info.playable_width, map.info.playable_height),
            (544.0, 384.0)
        );
        let terrain_w = (map.heightfield.width - 1) as f32 * map.heightfield.cell_size;
        let terrain_h = (map.heightfield.height - 1) as f32 * map.heightfield.cell_size;
        assert_eq!((terrain_w, terrain_h), (832.0, 640.0));
        let im = map.impass.as_ref().expect("impass");
        assert_eq!(
            (im.width, im.height),
            (544, 384),
            "impass grid is the playable rect at 1 m"
        );

        let hedges: Vec<&CoverObject> = map
            .cover
            .objects
            .iter()
            .filter(|o| o.blocks_infantry)
            .collect();
        let placed = map
            .placed_entities
            .iter()
            .filter(|e| is_heavy_hedgerow(&e.ebp_name))
            .count();
        assert!(placed >= 370, "{placed} hedgerow pieces");
        assert_eq!(
            hedges.len(),
            placed,
            "every hedgerow piece is a blocking cover object"
        );
        let mut slits = 0;
        for a in &hedges {
            assert_eq!(a.crush_tier, CrushTier::Heavy);
            assert!(
                a.half_len >= 3.3 && a.half_depth >= 1.9,
                "{} x {}",
                a.half_len,
                a.half_depth
            );
            let gap = hedges
                .iter()
                .filter(|b| !std::ptr::eq(*a, **b))
                .filter_map(|b| {
                    let (dx, dz) = (b.x - a.x, b.z - a.z);
                    let across = (dx * a.normal_x + dz * a.normal_z).abs();
                    (across <= a.half_depth + b.half_depth).then(|| {
                        (dx * a.tangent_x + dz * a.tangent_z).abs() - a.half_len - b.half_len
                    })
                })
                .fold(f32::MAX, f32::min);
            if gap > 0.0 && gap < 4.0 {
                slits += 1;
            }
        }
        assert!(
            slits <= 4,
            "{slits} infantry-sized slits between hedgerow pieces"
        );
    }
}

/// Map orientation on the installed retail maps: the non-square 8-player Red Ball
/// Express against 2-player Langres. Every world-space table the loader returns shares
/// one frame (grid row `+Z`, column `+X`), and the minimap comes back in that frame too.
#[cfg(test)]
mod orientation_tests {
    use super::*;

    const RED_BALL: &str = "data/scenarios/mp/8p_redball_express/8p_redball_express";
    const LANGRES: &str = "data/scenarios/mp/(2-4)_langres/langres";

    fn mount() -> Option<poz2_vfs::Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        poz2_vfs::Vfs::mount(&dir, "english").ok()
    }

    fn corr(a: &[f32], b: &[f32]) -> f32 {
        let n = a.len().min(b.len()) as f32;
        let (ma, mb) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
        let (mut ab, mut aa, mut bb) = (0.0f32, 0.0f32, 0.0f32);
        for (x, y) in a.iter().zip(b) {
            ab += (x - ma) * (y - mb);
            aa += (x - ma) * (x - ma);
            bb += (y - mb) * (y - mb);
        }
        ab / (aa * bb).sqrt().max(1e-9)
    }

    /// Mean of `(2k+1)²` neighbours, clamped at the edges.
    fn box_blur(src: &[f32], n: usize, k: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; n * n];
        for r in 0..n {
            for c in 0..n {
                let (r0, r1) = (r.saturating_sub(k), (r + k + 1).min(n));
                let (c0, c1) = (c.saturating_sub(k), (c + k + 1).min(n));
                let mut s = 0.0;
                for rr in r0..r1 {
                    s += src[rr * n + c0..rr * n + c1].iter().sum::<f32>();
                }
                out[r * n + c] = s / ((r1 - r0) * (c1 - c0)) as f32;
            }
        }
        out
    }

    /// Image luminance box-averaged onto an `n x n` grid over the whole image.
    fn luma_grid(img: &RgbaImage, n: usize) -> Vec<f32> {
        let (w, h) = (img.width as usize, img.height as usize);
        let mut out = vec![0.0f32; n * n];
        for r in 0..n {
            for c in 0..n {
                let (y0, y1) = (r * h / n, ((r + 1) * h / n).max(r * h / n + 1));
                let (x0, x1) = (c * w / n, ((c + 1) * w / n).max(c * w / n + 1));
                let mut s = 0.0f32;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = (y * w + x) * 4;
                        s += (img.rgba[i] as f32 + img.rgba[i + 1] as f32 + img.rgba[i + 2] as f32)
                            / 3.0;
                    }
                }
                out[r * n + c] = s / ((y1 - y0) * (x1 - x0)) as f32;
            }
        }
        out
    }

    fn flip_rows(grid: &[f32], n: usize) -> Vec<f32> {
        (0..n)
            .rev()
            .flat_map(|r| grid[r * n..(r + 1) * n].to_vec())
            .collect()
    }

    /// Correlation of the minimap's local texture (trees, walls, houses) with the density
    /// of placed `.sgb` props, for the image as given and with its rows reversed.
    fn prop_texture_corr(map: &ScenarioMap, img: &RgbaImage) -> (f32, f32) {
        const N: usize = 192;
        let (pw, ph) = (map.info.playable_width, map.info.playable_height);
        let lum = luma_grid(img, N);
        let smooth = box_blur(&lum, N, 2);
        let detail: Vec<f32> = lum
            .iter()
            .zip(&smooth)
            .map(|(a, b)| (a - b).abs())
            .collect();
        let energy = box_blur(&detail, N, 1);
        let mut density = vec![0.0f32; N * N];
        for e in &map.placed_entities {
            let c = ((e.pos[0] + pw * 0.5) / pw * N as f32).floor();
            let r = ((e.pos[2] + ph * 0.5) / ph * N as f32).floor();
            if c >= 0.0 && r >= 0.0 && (c as usize) < N && (r as usize) < N {
                density[r as usize * N + c as usize] += 1.0;
            }
        }
        let density = box_blur(&density, N, 1);
        (
            corr(&energy, &density),
            corr(&flip_rows(&energy, N), &density),
        )
    }

    /// Mutual information of two equally sized grids, each quantised into 16 quantile bins.
    fn mutual_info(a: &[f32], b: &[f32]) -> f32 {
        const BINS: usize = 16;
        let quantise = |v: &[f32]| -> Vec<usize> {
            let mut sorted = v.to_vec();
            sorted.sort_by(f32::total_cmp);
            v.iter()
                .map(|x| sorted.partition_point(|s| s <= x) * BINS / (v.len() + 1))
                .collect()
        };
        let (qa, qb) = (quantise(a), quantise(b));
        let mut joint = [[0.0f32; BINS]; BINS];
        for (&i, &j) in qa.iter().zip(&qb) {
            joint[i][j] += 1.0 / qa.len() as f32;
        }
        let pa: Vec<f32> = joint.iter().map(|row| row.iter().sum()).collect();
        let pb: Vec<f32> = (0..BINS)
            .map(|j| joint.iter().map(|row| row[j]).sum())
            .collect();
        let mut mi = 0.0;
        for i in 0..BINS {
            for j in 0..BINS {
                if joint[i][j] > 0.0 {
                    mi += joint[i][j] * (joint[i][j] / (pa[i] * pb[j])).pln();
                }
            }
        }
        mi
    }

    fn crop(grid: &[f32], n: usize, m: usize) -> Vec<f32> {
        (m..n - m)
            .flat_map(|r| grid[r * n + m..r * n + n - m].to_vec())
            .collect()
    }

    /// The loaded data share one frame on both maps: props sit on `sample_world(x, z)`,
    /// every capture flag sits inside its own compiled `TRTY` capture circle (bit `0x80`)
    /// only under `(x, z)`, and Red Ball's 544 x 384 rect is not read transposed.
    #[test]
    fn red_ball_and_langres_world_tables_share_one_frame() {
        let Some(vfs) = mount() else {
            return;
        };
        for base in [RED_BALL, LANGRES] {
            let map = ScenarioMap::load_from_vfs(&vfs, base).expect("load map");
            assert_eq!(
                map.vfs_base, base,
                "substring query picked another scenario"
            );
            let hf = &map.heightfield;
            let (pw, ph) = (map.info.playable_width, map.info.playable_height);
            let on = |f: &dyn Fn(f32, f32) -> f32| {
                map.placed_entities
                    .iter()
                    .filter(|e| (e.pos[1] - f(e.pos[0], e.pos[2])).abs() < 0.001)
                    .count() as f32
                    / map.placed_entities.len() as f32
            };
            let id = on(&|x, z| hf.sample_world(x, z));
            assert!(
                id > 0.65,
                "{base}: {:.1}% of props on the surface",
                id * 100.0
            );
            for (name, alt) in [
                ("(x,-z)", on(&|x, z| hf.sample_world(x, -z))),
                ("(-x,z)", on(&|x, z| hf.sample_world(-x, z))),
                ("(-x,-z)", on(&|x, z| hf.sample_world(-x, -z))),
            ] {
                assert!(alt < 0.05, "{base}: {name} also fits ({:.1}%)", alt * 100.0);
            }

            let bytes = vfs.read(&format!("{base}.sgb")).expect("read sgb");
            let chunky = ChunkyFile::parse(&bytes).expect("parse sgb");
            let cell = chunky
                .find_path(&TERRITORY_CELL_PATH)
                .expect("compiled TRTY");
            let w = u32::from_le_bytes(cell.data[0..4].try_into().unwrap()) as usize;
            let h = u32::from_le_bytes(cell.data[4..8].try_into().unwrap()) as usize;
            assert_eq!(
                (w as f32 * 2.0, h as f32 * 2.0),
                (pw, ph),
                "{base}: TRTY is 2 m cells"
            );
            // The raw chunk is in relic rows; engine `z` reads it at relic `-z`.
            let in_circle = |x: f32, z: f32| {
                let fx = (x + pw * 0.5) / pw * w as f32;
                let fz = (-z + ph * 0.5) / ph * h as f32;
                fx >= 0.0
                    && fz >= 0.0
                    && (fx as usize) < w
                    && (fz as usize) < h
                    && cell.data[8 + fz as usize * w + fx as usize] & 0x80 != 0
            };
            let flags: Vec<&MapPoint> = map
                .info
                .points
                .iter()
                .filter(|p| !p.ebp_name.contains("starting_position"))
                .collect();
            assert!(flags.len() >= 15, "{base}: {} flags", flags.len());
            let hits = |f: &dyn Fn(f32, f32) -> (f32, f32)| {
                flags
                    .iter()
                    .filter(|p| {
                        let (x, z) = f(p.x, p.y);
                        in_circle(x, z)
                    })
                    .count()
            };
            assert_eq!(
                hits(&|x, z| (x, z)),
                flags.len(),
                "{base}: flags off their circles"
            );
            for (name, n) in [
                ("(x,-z)", hits(&|x, z| (x, -z))),
                ("(-x,z)", hits(&|x, z| (-x, z))),
                ("(-x,-z)", hits(&|x, z| (-x, -z))),
            ] {
                assert!(
                    n * 3 < flags.len() * 2,
                    "{base}: {name} puts {n} flags on circles"
                );
            }
        }
    }

    /// Red Ball Express: team 0 (owners 1000-1003) holds the `+X` edge, team 1 the `-X`
    /// edge, and every authored base-defense marker faces in toward the map centre.
    #[test]
    fn red_ball_teams_hold_opposite_x_edges_and_defenses_face_inward() {
        let Some(vfs) = mount() else {
            return;
        };
        let map = ScenarioMap::load_from_vfs(&vfs, RED_BALL).expect("load red ball");
        let [a, b] = map.team_starting_positions();
        assert_eq!((a.len(), b.len()), (4, 4));
        assert!(a.iter().all(|&(x, _)| x > 200.0), "team 0 {a:?}");
        assert!(b.iter().all(|&(x, _)| x < -200.0), "team 1 {b:?}");
        let defs = map.authored_base_defenses();
        assert!(defs.len() >= 8);
        for d in defs {
            let (fx, fz) = (d.yaw.psin(), d.yaw.pcos());
            assert!(
                fx * -d.x + fz * -d.z > 0.0,
                "marker {} at ({:.0}, {:.0}) faces yaw {:.2}, away from the centre",
                d.entity_id,
                d.x,
                d.z,
                d.yaw
            );
        }
    }

    /// The minimap comes back in world-grid rows (row 0 = engine `-Z` = relic `+Z`):
    /// with the map loaded as `z_engine = -z_relic`, the raw TGA rows (top row first,
    /// origin bit honoured, no reversal) are already world-grid rows, and the sharp
    /// `_mm.tga` render lines up with the placed props only that way, on both maps.
    /// Langres' stylised `_mm_high.tga`, which `load_minimap_rgba` prefers, shares its rows.
    #[test]
    fn minimaps_load_in_world_grid_rows() {
        let Some(vfs) = mount() else {
            return;
        };
        for base in [RED_BALL, LANGRES] {
            let map = ScenarioMap::load_from_vfs(&vfs, base).expect("load map");
            let bytes = vfs.read(&format!("{base}_mm.tga")).expect("_mm.tga");
            let mm = decode_minimap_tga(&bytes).expect("decode _mm.tga");
            let raw = decode_tga_rgba(&bytes).expect("raw _mm.tga");
            assert_eq!(
                mm.rgba, raw.rgba,
                "{base}: minimap rows are the raw TGA rows"
            );
            let (same, flipped) = prop_texture_corr(&map, &mm);
            println!("{base}: _mm.tga texture vs props {same:.3}, rows reversed {flipped:.3}");
            assert!(
                same > 0.3 && same > 4.0 * flipped.max(0.0),
                "{base}: {same} vs {flipped}"
            );
        }

        let red_ball = ScenarioMap::load_from_vfs(&vfs, RED_BALL).unwrap();
        let loaded = red_ball.load_minimap_rgba(&vfs).expect("red ball minimap");
        assert_eq!(
            (loaded.width, loaded.height),
            (768, 542),
            "red ball uses _mm.tga"
        );
        let (same, flipped) = prop_texture_corr(&red_ball, &loaded);
        assert!(
            same > 0.3 && same > 4.0 * flipped.max(0.0),
            "{same} vs {flipped}"
        );

        let langres = ScenarioMap::load_from_vfs(&vfs, LANGRES).unwrap();
        let high = langres.load_minimap_rgba(&vfs).expect("langres minimap");
        let reference =
            decode_minimap_tga(&vfs.read(&format!("{LANGRES}_mm.tga")).unwrap()).unwrap();
        const N: usize = 128;
        let (h, r) = (luma_grid(&high, N), crop(&luma_grid(&reference, N), N, 16));
        let same = mutual_info(&crop(&h, N, 16), &r);
        let flipped = mutual_info(&crop(&flip_rows(&h, N), N, 16), &r);
        println!("langres _mm_high vs _mm: MI {same:.4}, rows reversed {flipped:.4}");
        assert!(
            same > 1.5 * flipped,
            "_mm_high rows disagree with _mm: {same} vs {flipped}"
        );
    }
}

#[cfg(test)]
mod negative_road_cover_tests {
    use super::*;

    fn road(stem: &str, pts: &[(f32, f32)], width: f32) -> TerrainSpline {
        TerrainSpline {
            texture_stem: stem.into(),
            tex_scale: 1.0,
            points: pts
                .iter()
                .map(|&(x, z)| TerrainSplinePoint {
                    x,
                    z,
                    width,
                    y_offset: 0.0,
                })
                .collect(),
        }
    }

    fn open_grid() -> CoverGrid {
        CoverGrid {
            width: 64,
            height: 64,
            cells: vec![0; 64 * 64],
            objects: Vec::new(),
        }
    }

    #[test]
    fn road_stems_are_negative_and_everything_else_is_not() {
        for stem in [
            "road_asphalt\\rural_highway_01",
            "road_asphalt\\country_road_smooth_01",
            "road_asphalt\\road_sandy_spline_cover_01",
            "stone_road\\bia_stone_road_rough",
            "stone_road\\bia_stone_path_rough",
            "nm_road_dirt\\pebbly_spline_01",
            "nm_road_dirt\\grassy_road_01",
            "nm_road_dirt\\road_sandy_spline_03",
            "nm_road_dirt\\road_dust_spline_03",
            "nm_tracks\\field_road_01",
            "ROAD_ASPHALT/RURAL_HIGHWAY_01",
        ] {
            assert!(is_negative_cover_road_stem(stem), "{stem} should be a road");
        }
        for stem in [
            "stone_road\\country_road_smooth_01_no_neg_cover",
            "stone_road\\rural_highway_01_no_neg_cover",
            "stone_road\\bia_cobble_stone_edge_02",
            "nm_road_dirt\\road_edge",
            "nm_road_trim\\country_road_dry_strip_02",
            "nm_road_trim\\edge_grassy_wet_01",
            "nm_tracks\\muck_tracks_spline",
            "nm_tracks\\mud_tracks_02",
            "nm_tracks\\railway_tracks",
            "nm_tracks\\foot_path_01",
            "dirt\\bia_foot_path",
            "stone_natural\\river_bed_wet_01",
            "stone_natural\\stone_river_02",
            "stone_natural\\cliff_grass_sand_03",
            "wood\\trench_floor_02_no_cover",
            "wood\\branch_spline_01",
            "field\\farm_harvest",
            "nm_flora\\grass_edge_spline_08",
            "nm_tech_tree\\hq_footprint",
            "dirt\\dirt_mound_spline",
            "mud\\mud_strip",
        ] {
            assert!(
                !is_negative_cover_road_stem(stem),
                "{stem} must not be negative cover"
            );
        }
        assert!(is_negative_cover_layer_name("road\\cobble_square_01"));
        assert!(!is_negative_cover_layer_name("grass\\grass_mixed_06"));
        assert!(!is_negative_cover_layer_name("rubble\\brick_rubble_01"));
    }

    #[test]
    fn road_stamps_only_open_cells_and_hides_from_positive_queries() {
        let mut grid = open_grid();
        // 128 m map, 2 m cells. A sandbag halo sits on the road at x = 10.
        let (pw, ph) = (128.0, 128.0);
        let sandbag = grid.cell_index_at_world(10.0, 0.0, pw, ph).unwrap();
        grid.cells[sandbag] = COVER_CELL_HEAVY;
        let crate_cell = grid.cell_index_at_world(-10.0, 0.0, pw, ph).unwrap();
        grid.cells[crate_cell] = COVER_CELL_LIGHT;
        let n = grid.stamp_negative_road_cover(
            &[
                road(
                    "road_asphalt\\rural_highway_01",
                    &[(-40.0, 0.0), (40.0, 0.0)],
                    8.0,
                ),
                road(
                    "nm_tracks\\muck_tracks_spline",
                    &[(-40.0, 20.0), (40.0, 20.0)],
                    8.0,
                ),
            ],
            pw,
            ph,
        );
        assert!(n > 60, "stamped {n}");
        assert_eq!(grid.negative_cell_count(), n);
        assert!(grid.is_negative_cover_at_world(0.0, 0.5, pw, ph));
        assert!(grid.is_negative_cover_at_world(-30.0, -2.0, pw, ph));
        assert_eq!(
            grid.cover_cell_at_world(0.0, 0.5, pw, ph),
            COVER_CELL_NEGATIVE
        );
        // Positive-cover API never reports a road as cover.
        assert_eq!(grid.cover_at_world(0.0, 0.5, pw, ph), 0);
        // Props on the road keep their cover.
        assert_eq!(grid.cover_at_world(10.0, 0.0, pw, ph), COVER_CELL_HEAVY);
        assert_eq!(grid.cover_at_world(-10.0, 0.0, pw, ph), COVER_CELL_LIGHT);
        // Off the 80% road surface and on the mud track: open.
        assert!(!grid.is_negative_cover_at_world(0.0, 6.0, pw, ph));
        assert!(!grid.is_negative_cover_at_world(0.0, 20.0, pw, ph));
        // Deterministic: the same input stamps the same cells.
        let mut again = open_grid();
        again.cells[sandbag] = COVER_CELL_HEAVY;
        again.cells[crate_cell] = COVER_CELL_LIGHT;
        again.stamp_negative_road_cover(
            &[road(
                "road_asphalt\\rural_highway_01",
                &[(-40.0, 0.0), (40.0, 0.0)],
                8.0,
            )],
            pw,
            ph,
        );
        assert_eq!(again.cells, grid.cells);
    }

    #[test]
    fn formation_and_positive_cover_ignore_roads() {
        let mut grid = open_grid();
        grid.stamp_negative_road_cover(
            &[road(
                "stone_road\\bia_stone_road_rough",
                &[(-40.0, 0.0), (40.0, 0.0)],
                8.0,
            )],
            128.0,
            128.0,
        );
        let slots = grid.compute_formation(0.0, 0.0, 0.0, false, 5, 128.0, 128.0);
        assert!(
            slots
                .iter()
                .all(|s| s.level == 0 && s.cover_facing.is_none())
        );
    }
}

#[cfg(test)]
mod map_audit_tests;
#[cfg(test)]
mod cover_audit_tests;
#[cfg(test)]
mod water_tests;
#[cfg(test)]
mod start_bounds_tests;
#[cfg(test)]
mod vehicle_cover_tests;
