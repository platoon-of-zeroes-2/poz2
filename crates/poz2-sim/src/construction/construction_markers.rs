//! Milestone 27 lane A: retail construction touch markers and the vehicle repair rim.
//!
//! Retail has no engineer stand-off constant. Every buildable entity blueprint carries
//! named model markers under `marker_ext/Markers` with `subtype = "construction"` and
//! `type = "synch point"`, named `build_sync_01..NN` (the Soviet Repair Station uses
//! `build_marker_001..012`). Each builder walks to one of them and faces the building;
//! `construction_ext/max_engineers` is 8 on every blueprint. The marker keys are lookup2
//! hashes ([`KEY_TRANSFORM_M30`], [`KEY_TRANSFORM_M32`]; the simbox vector keys
//! [`KEY_VEC_X`], [`KEY_VEC_Z`]), and `entity_blueprint_ext/simbox/scale` is the box's
//! half extent.
//!
//! Milestone 26 un-mirrored every model with `S_x = diag(-1, 1, 1)` in model space, so a
//! marker's local `x` is negated here once, at decode time ([`decode_build_markers`]):
//! local `+Z` stays the model's front and the markers line up with the rendered meshes.
//!
//! [`ArmyStatsDb::load_from_vfs`] reads the marker sets of every base building of the five
//! armies, every engineer-menu construction and every default field-defense blueprint, and
//! the simbox half extents of every multiplayer vehicle. The embedded table
//! (`build_markers.json`) is the same data from patch 4.0.24336.0 for offline runs.
//! A blueprint without markers falls back to points [`ENGINEER_TOUCH_GAP_M`] outside its
//! simbox (or its sim footprint when the simbox is unknown too).
//!
//! The planner ([`SimWorld::approach_marker_site`]) gives every living builder model the
//! nearest free marker around the site (up to [`MAX_BUILDERS_PER_SITE`] models over all
//! the squads on it), walks the squad up and eases each man onto his marker, facing in.
//! Work counts per man: a model adds build progress only within
//! [`MARKER_WORK_REACH_M`] of his marker.
//!
//! Vehicles carry no repair markers (the T-34's six `slot_marker0N` are rider slots), so
//! vehicle repair lines the men along the hull's simbox box: retail
//! `soviet_repair_ability_mp` `ability_bag.range` is 2.0 m from that edge
//! ([`VEHICLE_REPAIR_RANGE_M`]); repair advances once a man is within
//! [`VEHICLE_REPAIR_REACH_M`] of it.
//!
//! Winter (checked against the live 4.0.24336.0 archives): the maps' `.options` carry only
//! `uses_ice`; `tuning.rgd` `cold_system/multiplayer` has `default_chill_per_second 0` and
//! `default_heat_per_second 0`; the only multiplayer blizzard script
//! (`2-4_langres_winter.scar` -> `MP_BlizzardInit`) returns at once when
//! `Game_ColdTechDisabled()`, and `8p_nordwind.scar` imports none. Competitive multiplayer
//! has no blizzards or cold deaths, so the sim carries none.
use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;
use std::sync::Arc;

use poz2_rgd::{RgdFile, RgdTable, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

use crate::protocol::{BULLETIN_FIELD_DEFENSES, FieldDefense, FieldDefenseKind};
use crate::worksite::{ENGINEER_TOUCH_GAP_M, WorkShape};
use crate::*;

/// lookup2 key of a marker's `transform_m30` (local x).
pub const KEY_TRANSFORM_M30: u32 = 0xf8a3_ff95;
/// lookup2 key of a marker's `transform_m31` (local y).
pub const KEY_TRANSFORM_M31: u32 = 0x396c_8b83;
/// lookup2 key of a marker's `transform_m32` (local z).
pub const KEY_TRANSFORM_M32: u32 = 0xc67c_e680;
/// lookup2 keys of a marker's `transform_m10` and `transform_m12`: the ground direction a
/// `combat slot` looks out along.
pub const KEY_TRANSFORM_M10: u32 = 0x1c76_d3a1;
pub const KEY_TRANSFORM_M12: u32 = 0x338c_f42f;
/// lookup2 key of a simbox vector's `x`.
pub const KEY_VEC_X: u32 = 0xd6d9_af33;
/// lookup2 key of a simbox vector's `y`.
pub const KEY_VEC_Y: u32 = 0x80fb_84f8;
/// lookup2 key of a simbox vector's `z`.
pub const KEY_VEC_Z: u32 = 0x433a_c680;

/// A builder model works only within this distance of his assigned marker (m).
pub const MARKER_WORK_REACH_M: f32 = 0.65;
/// A walking builder counts as arrived on his marker within this distance (m).
pub const MARKER_ARRIVAL_M: f32 = 0.35;
/// Retail `soviet_repair_ability_mp` `ability_bag.range`: reach from the hull's simbox edge (m).
pub const VEHICLE_REPAIR_RANGE_M: f32 = 2.0;
/// Repair advances once at least one man stands this close to the hull's simbox edge (m).
pub const VEHICLE_REPAIR_REACH_M: f32 = 2.2;
/// Fallback touch slots around a blueprint without markers: about one per this many metres.
const FALLBACK_SLOT_SPACING_M: f32 = 1.1;

/// Schema tag of the embedded offline table.
pub const OFFLINE_MARKER_SCHEMA: &str = "opencoh2.build-markers.v1";
const OFFLINE_MARKERS_JSON: &str = include_str!("build_markers.json");

/// One blueprint's construction geometry, in engine model space (local `x` already
/// mirrored by `S_x`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuildMarkerSet {
    /// `entity_blueprint_ext/simbox/scale` x and z: the box's half extents (m).
    pub half_x: f32,
    pub half_z: f32,
    /// `entity_blueprint_ext/simbox/offset` x and z (m).
    pub offset_x: f32,
    pub offset_z: f32,
    /// `build_sync_NN` / `build_marker_NNN` synch points `(x, z)`, in name order.
    pub markers: Vec<(f32, f32)>,
}

impl BuildMarkerSet {
    /// Gap from each marker to the simbox edge (negative inside), for audits and tests.
    pub fn rim_gaps(&self) -> Vec<f32> {
        let shape = WorkShape::Box {
            x: self.offset_x,
            z: self.offset_z,
            t: (1.0, 0.0),
            n: (0.0, 1.0),
            half_len: self.half_x,
            half_depth: self.half_z,
        };
        self.markers
            .iter()
            .map(|&(x, z)| {
                let out = shape.rim_distance(x, z);
                if out > 0.0 {
                    out
                } else {
                    // Inside: minus the distance to the nearest face.
                    let dx = self.half_x - (x - self.offset_x).abs();
                    let dz = self.half_z - (z - self.offset_z).abs();
                    -dx.min(dz)
                }
            })
            .collect()
    }
}

/// Marker sets by entity blueprint stem.
pub type BuildMarkerTable = Arc<BTreeMap<String, BuildMarkerSet>>;
/// Vehicle simbox half extents `(x, z)` by squad blueprint stem.
pub type VehicleHullTable = Arc<BTreeMap<String, (f32, f32)>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OfflineMarkers {
    schema: String,
    markers: BTreeMap<String, BuildMarkerSet>,
    hulls: BTreeMap<String, (f32, f32)>,
}

fn offline() -> OfflineMarkers {
    serde_json::from_str(OFFLINE_MARKERS_JSON).unwrap_or(OfflineMarkers {
        schema: String::new(),
        markers: BTreeMap::new(),
        hulls: BTreeMap::new(),
    })
}

/// The embedded marker table (patch 4.0.24336.0).
pub fn offline_build_markers() -> BuildMarkerTable {
    Arc::new(offline().markers)
}

/// The embedded vehicle hull table (patch 4.0.24336.0).
pub fn offline_vehicle_hulls() -> VehicleHullTable {
    Arc::new(offline().hulls)
}

/// The offline table as JSON, as [`load_build_markers_from_vfs`] and
/// [`load_vehicle_hulls_from_vfs`] read it from a live archive (for regenerating
/// `build_markers.json`).
pub fn offline_markers_json(markers: &BuildMarkerTable, hulls: &VehicleHullTable) -> String {
    let doc = OfflineMarkers {
        schema: OFFLINE_MARKER_SCHEMA.to_string(),
        markers: (**markers).clone(),
        hulls: (**hulls).clone(),
    };
    serde_json::to_string(&doc).unwrap_or_default()
}

fn num(v: &RgdValue) -> Option<f32> {
    v.as_f32().or_else(|| v.as_i32().map(|n| n as f32))
}

fn round3(v: f32) -> f32 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn simbox_vec(root: &RgdTable, field: &str) -> Option<(f32, f32)> {
    let t = root
        .get_path(&["entity_blueprint_ext", "simbox", field])?
        .as_table()?;
    Some((
        num(t.get_by_hash(KEY_VEC_X)?)?,
        num(t.get_by_hash(KEY_VEC_Z)?)?,
    ))
}

/// Simbox half extents `(x, z)` of an entity blueprint (absolute values).
pub fn decode_simbox_half(root: &RgdTable) -> Option<(f32, f32)> {
    let (hx, hz) = simbox_vec(root, "scale")?;
    (hx.abs() > 0.0 || hz.abs() > 0.0).then_some((round3(hx.abs()), round3(hz.abs())))
}

/// A blueprint's simbox and construction synch points, mirrored into engine model space.
/// `None` when it has neither.
pub fn decode_build_markers(root: &RgdTable) -> Option<BuildMarkerSet> {
    let half = decode_simbox_half(root);
    let (ox, oz) = simbox_vec(root, "offset").unwrap_or((0.0, 0.0));
    let mut named: Vec<(String, (f32, f32))> = root
        .get_path(&["marker_ext", "Markers"])
        .and_then(RgdValue::as_table)
        .map(|markers| {
            markers
                .entries
                .iter()
                .filter_map(|e| e.value.as_table())
                .filter_map(|m| {
                    let name = m
                        .get("name")
                        .and_then(RgdValue::as_str)?
                        .to_ascii_lowercase();
                    let subtype = m.get("subtype").and_then(RgdValue::as_str).unwrap_or("");
                    let kind = m.get("type").and_then(RgdValue::as_str).unwrap_or("");
                    let named_sync =
                        name.starts_with("build_sync") || name.starts_with("build_marker");
                    if !(named_sync && subtype == "construction" && kind == "synch point") {
                        return None;
                    }
                    let x = m
                        .get_by_hash(KEY_TRANSFORM_M30)
                        .and_then(num)
                        .unwrap_or(0.0);
                    let z = m
                        .get_by_hash(KEY_TRANSFORM_M32)
                        .and_then(num)
                        .unwrap_or(0.0);
                    // `S_x`: local x -> -x, z unchanged.
                    Some((name, (round3(-x), round3(z))))
                })
                .collect()
        })
        .unwrap_or_default();
    if half.is_none() && named.is_empty() {
        return None;
    }
    named.sort_by(|a, b| a.0.cmp(&b.0));
    let (half_x, half_z) = half.unwrap_or((0.0, 0.0));
    Some(BuildMarkerSet {
        half_x,
        half_z,
        offset_x: round3(-ox),
        offset_z: round3(oz),
        markers: named.into_iter().map(|(_, p)| p).collect(),
    })
}

/// Base building blueprint of `kind` for `faction` (`None` where the army has none).
pub fn building_marker_ebp(faction: Faction, kind: BuildingKind) -> Option<&'static str> {
    use BuildingKind as K;
    use Faction as F;
    Some(match (faction, kind) {
        (F::Soviet, K::Hq) => "hq_mp",
        (F::Soviet, K::BaseBunker) => return None,
        (F::Soviet, K::Barracks) => "barracks_mp",
        (F::Soviet, K::SupportDepot) => "weapon_support_center_mp",
        (F::Soviet, K::MotorPool) => "motorpool_mp",
        (F::Soviet, K::TankDepot) => "tank_depot_mp",
        (F::Wehrmacht, K::Hq) => "german_hq_mp",
        (F::Wehrmacht | F::Okw, K::BaseBunker) => "axis_bunker_starting_position_mp",
        (F::Wehrmacht, K::Barracks) => "bereich_festung_mp",
        (F::Wehrmacht, K::SupportDepot) => "dolch_aktionen_mp",
        (F::Wehrmacht, K::MotorPool) => "hintere_panzerwerk_mp",
        (F::Wehrmacht, K::TankDepot) => "schweres_kriegswerk_mp",
        (F::UsForces, K::Hq) => "rifle_command_mp",
        (F::UsForces, K::BaseBunker) => "aef_mg_nest_aef_base",
        (F::UsForces, K::Barracks) => "armored_rifle_command_mp",
        (F::UsForces, K::SupportDepot) => "company_weapons_pool_mp",
        (F::UsForces, K::MotorPool | K::TankDepot) => "armor_command_mp",
        (F::Okw, K::Hq) => "west_german_hq_mp",
        (F::Okw, K::Barracks) => "heavy_armor_support_mp",
        (F::Okw, K::SupportDepot) => "light_armor_support_mp",
        (F::Okw, K::MotorPool | K::TankDepot) => "infantry_support_mp",
        (F::British, K::Hq) => "british_hq_truck_mp",
        (F::British, K::BaseBunker) => "british_bunker_starting_position_mp",
        (F::British, K::Barracks) => "british_building_1_mp",
        (F::British, K::SupportDepot | K::MotorPool | K::TankDepot) => "british_building_2_mp",
    })
}

/// Default blueprint a field defense of `kind` placed by `faction` stands for (a retail
/// engineer-menu construction keeps its own, [`SimWorld::defense_marker_ebp`]).
pub fn defense_marker_ebp(faction: Faction, kind: FieldDefenseKind) -> &'static str {
    use Faction as F;
    use FieldDefenseKind as D;
    if let Some((_, _, ebp)) = BULLETIN_FIELD_DEFENSES
        .iter()
        .find(|(f, k, _)| *f == faction && *k == kind)
    {
        return ebp;
    }
    match (faction, kind) {
        (F::Soviet, D::Sandbags) => "sand_bag_soviet__construction__mp",
        (F::UsForces, D::Sandbags) => "aef_sandbagwall_cover_specialization__construction__",
        (F::Okw, D::Sandbags) => "wg_sandbag_fence__construction__mp",
        (F::British, D::Sandbags) => "brit_sandbag_fence_sapper__construction__",
        (_, D::Sandbags) => "german_sandbag_fence__construction__",
        // Milestone 57 (BUG-122): the USF Rear Echelon menu builds its own wire and Czech
        // hedgehogs (`aef_tank_trap_mp`, 500 HP, `hedgehog_03.rgm`), not the Soviet wire or
        // the German concrete dragon's teeth.
        (F::UsForces, D::BarbedWire) => "aef_barbed_wire_fence__construction__mp",
        (_, D::BarbedWire) => "barbed_wire_fence__construction__mp",
        (F::UsForces, D::LandMine) => "m7_mines_mp",
        (_, D::LandMine) => "soviet_mine_mp",
        (_, D::TellerMine) => "teller_mine_mp",
        (_, D::SMineField) => "mine_field_mp",
        (F::Soviet, D::TankTrap) => "tanktrap",
        (F::UsForces, D::TankTrap) => "aef_tank_trap__construction__mp",
        (_, D::TankTrap) => "tank_trap__construction__",
        (F::Soviet, D::Bunker) => "dshk_38_commander_machine_gun_nest_mp",
        (F::UsForces, D::Bunker) => "fighting_position_mp",
        (_, D::Bunker) => "bunker_mp",
        (F::Soviet, D::FuelCache) => "observation_post_fuel_mp",
        (F::UsForces, D::FuelCache) => "observation_post_fuel_aef_mp",
        (F::British, D::FuelCache) => "observation_post_fuel_british_mp",
        (_, D::FuelCache) => "fuel_post_german_mp",
        (F::Soviet, D::MunitionsCache) => "observation_post_munition_mp",
        (F::UsForces, D::MunitionsCache) => "observation_post_munition_aef_mp",
        (F::British, D::MunitionsCache) => "observation_post_munition_british_mp",
        (_, D::MunitionsCache) => "munition_post_german_mp",
        (F::British, D::SlitTrench) => "slit_trench_sapper_mp",
        (_, D::SlitTrench) => "slit_trench_german_mp",
        (_, D::MortarPit) => "brit_3_inch_mortar_emplacement",
        (_, D::Pak43) => "pak43_88mm_at_gun_mp",
        (_, D::Bofors) => "brit_bofors_40mm_autocannon_mp",
        (_, D::SeventeenPounder) => "brit_17_pounder_pit_mp",
    }
}

const ALL_FACTIONS: [Faction; 5] = [
    Faction::Soviet,
    Faction::Wehrmacht,
    Faction::UsForces,
    Faction::Okw,
    Faction::British,
];
const ALL_BUILDINGS: [BuildingKind; 6] = [
    BuildingKind::Hq,
    BuildingKind::BaseBunker,
    BuildingKind::Barracks,
    BuildingKind::SupportDepot,
    BuildingKind::MotorPool,
    BuildingKind::TankDepot,
];
const ALL_DEFENSES: [FieldDefenseKind; 14] = [
    FieldDefenseKind::Sandbags,
    FieldDefenseKind::BarbedWire,
    FieldDefenseKind::LandMine,
    FieldDefenseKind::TankTrap,
    FieldDefenseKind::Bunker,
    FieldDefenseKind::MortarPit,
    FieldDefenseKind::Pak43,
    FieldDefenseKind::SlitTrench,
    FieldDefenseKind::Bofors,
    FieldDefenseKind::SeventeenPounder,
    FieldDefenseKind::FuelCache,
    FieldDefenseKind::MunitionsCache,
    FieldDefenseKind::TellerMine,
    FieldDefenseKind::SMineField,
];

/// Every blueprint stem the sim may build: all base buildings, all default defenses and
/// every engineer-menu construction in `constructions`.
pub fn buildable_ebps(
    constructions: &crate::construction::retail_constructions::RetailConstructionTable,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in ALL_FACTIONS {
        out.extend(
            ALL_BUILDINGS
                .iter()
                .filter_map(|&k| building_marker_ebp(f, k))
                .map(str::to_string),
        );
        out.extend(
            ALL_DEFENSES
                .iter()
                .map(|&k| defense_marker_ebp(f, k).to_string()),
        );
    }
    out.extend(constructions.iter().map(|r| r.spec.ebp.clone()));
    out.sort();
    out.dedup();
    out
}

fn stem_index(vfs: &Vfs, root: &str) -> BTreeMap<String, String> {
    let mut idx: BTreeMap<String, String> = BTreeMap::new();
    for e in vfs.iter() {
        let p = &e.vfs_path;
        if !p.starts_with(root) || !p.ends_with(".rgd") {
            continue;
        }
        let stem = p
            .rsplit('/')
            .next()
            .unwrap_or(p)
            .trim_end_matches(".rgd")
            .to_ascii_lowercase();
        // Keep the first path in sorted order, so a duplicate stem resolves the same way.
        match idx.get(&stem) {
            Some(old) if old.as_str() <= p.as_str() => {}
            _ => {
                idx.insert(stem, p.clone());
            }
        }
    }
    idx
}

fn read_root(vfs: &Vfs, path: &str) -> Option<RgdTable> {
    let bytes = vfs.read(path).ok()?;
    Some(RgdFile::parse(&bytes).ok()?.root)
}

/// Read every buildable blueprint's marker set from the live archive. Empty when the
/// archive has none of them.
pub fn load_build_markers_from_vfs(
    vfs: &Vfs,
    constructions: &crate::construction::retail_constructions::RetailConstructionTable,
) -> BuildMarkerTable {
    let idx = stem_index(vfs, "attrib/ebps/");
    let mut out = BTreeMap::new();
    for ebp in buildable_ebps(constructions) {
        let Some(path) = idx.get(&ebp) else {
            continue;
        };
        if let Some(set) = read_root(vfs, path).as_ref().and_then(decode_build_markers) {
            out.insert(ebp, set);
        }
    }
    Arc::new(out)
}

/// Simbox half extents of every multiplayer vehicle squad (`attrib/sbps/races/*/vehicles/
/// **_mp.rgd`), from the first entity of its `squad_loadout_ext/unit_list`.
pub fn load_vehicle_hulls_from_vfs(vfs: &Vfs) -> VehicleHullTable {
    let ebps = stem_index(vfs, "attrib/ebps/");
    let sbps = stem_index(vfs, "attrib/sbps/races/");
    let mut out = BTreeMap::new();
    for (stem, path) in &sbps {
        if !path.contains("/vehicles/") || !stem.ends_with("_mp") {
            continue;
        }
        let Some(root) = read_root(vfs, path) else {
            continue;
        };
        let first = root
            .get_path(&["squad_loadout_ext", "unit_list"])
            .and_then(RgdValue::as_table)
            .and_then(|list| {
                list.entries
                    .iter()
                    .filter_map(|e| e.value.as_table())
                    .find_map(|u| u.get("type").and_then(RgdValue::as_str).map(str::to_string))
            });
        let Some(unit) = first else {
            continue;
        };
        let unit_stem = unit
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(epath) = ebps.get(&unit_stem) else {
            continue;
        };
        if let Some(half) = read_root(vfs, epath).as_ref().and_then(decode_simbox_half) {
            out.insert(stem.clone(), half);
        }
    }
    Arc::new(out)
}

/// Simbox half extents `(x, z)` by role when a squad's blueprint is not in the hull table
/// (retail T-34/76 `1.81 x 3.44` for medium tanks).
pub fn role_hull_fallback(role: SquadRole) -> (f32, f32) {
    match role {
        SquadRole::ScoutVehicle => (1.1, 2.4),
        SquadRole::Halftrack => (1.3, 3.1),
        SquadRole::AssaultGun => (1.6, 3.0),
        SquadRole::LightTank => (1.81, 3.44),
        SquadRole::TankDestroyer => (1.8, 3.6),
        SquadRole::RocketArtillery => (1.3, 3.0),
        _ => (1.0, 1.0),
    }
}

/// Damaged-vehicle effect stage: `0` none (not a vehicle, or at least half its health),
/// `1` engine smoke (25% to under 50%), `2` heavy smoke and an engine fire (under 25%).
pub fn vehicle_damage_stage(sq: &Squad) -> u8 {
    let r = sq.hp_ratio();
    if !sq.role.is_vehicle() || r >= 0.50 {
        0
    } else if r >= 0.25 {
        1
    } else {
        2
    }
}

/// `(lx, lz)` of a model turned by `Quat::from_rotation_y(yaw)` (buildings and point
/// defenses) into a world offset.
fn rotate_point(lx: f32, lz: f32, yaw: f32) -> (f32, f32) {
    let (s, c) = yaw.psin_cos();
    (lx * c + lz * s, -lx * s + lz * c)
}

/// Something builders work on.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum WorkSite {
    Building(BuildingId),
    Defense(u32),
}

/// One squad's claim on a site's touch slots: the slot index of each of its models in
/// model order (`None`: no free slot, the man waits beside the work).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SlotClaim {
    pub site: WorkSite,
    pub slots: Vec<Option<usize>>,
    /// Ticks the crew has stood at the site without one man on his marker (BUG-549, M85).
    #[serde(default)]
    pub idle: u16,
}

/// Milestone 27 bookkeeping.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M27State {
    /// Touch-slot claims of builder squads.
    pub claims: BTreeMap<SquadId, SlotClaim>,
}

/// World touch slots of a site, and whether they are retail markers.
#[derive(Debug, Clone, PartialEq)]
pub struct SiteSlots {
    pub centre: (f32, f32),
    pub slots: Vec<(f32, f32)>,
    pub from_markers: bool,
}

/// `count` evenly spaced points [`ENGINEER_TOUCH_GAP_M`] outside `shape`'s rim.
fn rim_slots(shape: &WorkShape) -> Vec<(f32, f32)> {
    let gap = ENGINEER_TOUCH_GAP_M;
    let perim = match *shape {
        WorkShape::Disc { r, .. } => std::f32::consts::TAU * (r + gap),
        WorkShape::Box {
            half_len,
            half_depth,
            ..
        } => 4.0 * (half_len + gap) + 4.0 * (half_depth + gap),
    };
    let n = ((perim / FALLBACK_SLOT_SPACING_M).floor() as usize).clamp(4, 24);
    let step = perim / n as f32;
    (0..n)
        .map(|i| shape.rim_point(gap, step * (i as f32 + 0.5)).0)
        .collect()
}

impl SimWorld {
    /// Blueprint whose markers a field defense uses: its retail construction's, else the
    /// default for its army and kind.
    pub fn defense_marker_ebp(&self, def: &FieldDefense) -> String {
        self.retail_construction(def.id)
            .map(|p| p.ebp.clone())
            .unwrap_or_else(|| defense_marker_ebp(def.faction, def.kind).to_string())
    }

    /// Simbox half extents `(x, z)` of vehicle squad `sq`.
    pub fn vehicle_hull_half(&self, sq: &Squad) -> (f32, f32) {
        self.stats
            .vehicle_hulls
            .get(&sq.retail_squad)
            .copied()
            .unwrap_or_else(|| role_hull_fallback(sq.role))
    }

    /// The hull of vehicle squad `sq` as a footprint: its simbox turned by its facing.
    pub fn vehicle_work_shape(&self, sq: &Squad) -> WorkShape {
        let (hx, hz) = self.vehicle_hull_half(sq);
        let (s, c) = sq.facing_yaw.psin_cos();
        WorkShape::Box {
            x: sq.x,
            z: sq.z,
            t: (c, -s),
            n: (s, c),
            half_len: hx,
            half_depth: hz,
        }
    }

    /// World touch slots around `site`: its retail markers turned by its yaw, or points just
    /// outside its simbox (or sim footprint) when its blueprint has none.
    pub fn site_slots(&self, site: WorkSite) -> Option<SiteSlots> {
        match site {
            WorkSite::Building(bid) => {
                let b = self.buildings.iter().find(|b| b.id == bid)?;
                let faction = self.players.get(b.owner as usize).map(|p| p.faction)?;
                let set = building_marker_ebp(faction, b.kind)
                    .and_then(|e| self.stats.build_markers.get(e));
                let place = |p: (f32, f32)| {
                    let (dx, dz) = rotate_point(p.0, p.1, b.yaw);
                    (b.x + dx, b.z + dz)
                };
                Some(match set {
                    Some(set) if !set.markers.is_empty() => SiteSlots {
                        centre: (b.x, b.z),
                        slots: set.markers.iter().map(|&p| place(p)).collect(),
                        from_markers: true,
                    },
                    Some(set) if set.half_x > 0.0 && set.half_z > 0.0 => {
                        let (s, c) = b.yaw.psin_cos();
                        let (ox, oz) = place((set.offset_x, set.offset_z));
                        let shape = WorkShape::Box {
                            x: ox,
                            z: oz,
                            t: (c, -s),
                            n: (s, c),
                            half_len: set.half_x,
                            half_depth: set.half_z,
                        };
                        SiteSlots {
                            centre: (b.x, b.z),
                            slots: rim_slots(&shape),
                            from_markers: false,
                        }
                    }
                    _ => {
                        let shape = WorkShape::Disc {
                            x: b.x,
                            z: b.z,
                            r: building_obstacle_radius(b.kind),
                        };
                        SiteSlots {
                            centre: (b.x, b.z),
                            slots: rim_slots(&shape),
                            from_markers: false,
                        }
                    }
                })
            }
            WorkSite::Defense(did) => {
                let d = self.field_defenses.iter().find(|d| d.id == did)?;
                let shape = crate::worksite::defense_work_shape(
                    d,
                    self.sandbag_half_len(did),
                    self.sandbag_half_depth(did),
                );
                let ebp = self.defense_marker_ebp(d);
                let set = self
                    .stats
                    .build_markers
                    .get(&ebp)
                    .filter(|s| !s.markers.is_empty());
                let Some(set) = set else {
                    return Some(SiteSlots {
                        centre: shape.centre(),
                        slots: rim_slots(&shape),
                        from_markers: false,
                    });
                };
                let line = matches!(
                    d.kind,
                    FieldDefenseKind::Sandbags
                        | FieldDefenseKind::BarbedWire
                        | FieldDefenseKind::TankTrap
                );
                if line {
                    // Spline pieces lay their long axis along `defense_axis(yaw)`, recentred on
                    // the mesh and stretched to the sim's segment length.
                    let (ax, az) = protocol::defense_axis(d.yaw);
                    let (nx, nz) = protocol::defense_normal(d.yaw);
                    let long_x = set.half_x >= set.half_z;
                    let (long_half, short_half) = if long_x {
                        (set.half_x, set.half_z)
                    } else {
                        (set.half_z, set.half_x)
                    };
                    let (sim_half, sim_depth) = match shape {
                        WorkShape::Box {
                            half_len,
                            half_depth,
                            ..
                        } => (half_len, half_depth),
                        WorkShape::Disc { r, .. } => (long_half.max(r), short_half.max(r)),
                    };
                    let stretch = if long_half > 0.05 {
                        sim_half / long_half
                    } else {
                        1.0
                    };
                    // Across the line each marker keeps its retail gap to the face, measured
                    // from the sim wall's own face (the rendered wall is narrowed to it).
                    let across_at = |a: f32| {
                        if a.abs() >= short_half {
                            a.signum() * (sim_depth + a.abs() - short_half)
                        } else if short_half > 0.05 {
                            a * sim_depth / short_half
                        } else {
                            a
                        }
                    };
                    let slots = set
                        .markers
                        .iter()
                        .map(|&(mx, mz)| {
                            let (lx, lz) = (mx - set.offset_x, mz - set.offset_z);
                            // Local (along, across) of a long-x mesh; a long-z mesh is turned
                            // a quarter so its z runs along the line and its -x across it.
                            let (along, across) = if long_x {
                                (lx * stretch, lz)
                            } else {
                                (lz * stretch, -lx)
                            };
                            let across = across_at(across);
                            (
                                d.x + ax * along + nx * across,
                                d.z + az * along + nz * across,
                            )
                        })
                        .collect();
                    return Some(SiteSlots {
                        centre: (d.x, d.z),
                        slots,
                        from_markers: true,
                    });
                }
                let (cx, cz) = if d.kind == FieldDefenseKind::SMineField {
                    // Each S-mine square is laid at its own centre along the field.
                    let last = d.squares_target.max(1).saturating_sub(1);
                    crate::construction::minefields::smine_square_center(d.x, d.z, d.yaw, d.squares_built.min(last))
                } else {
                    (d.x, d.z)
                };
                let slots = set
                    .markers
                    .iter()
                    .map(|&(mx, mz)| {
                        let (dx, dz) = rotate_point(mx, mz, d.yaw);
                        (cx + dx, cz + dz)
                    })
                    .collect();
                Some(SiteSlots {
                    centre: (cx, cz),
                    slots,
                    from_markers: true,
                })
            }
        }
    }

    fn site_of(order: OrderKind) -> Option<WorkSite> {
        match order {
            OrderKind::ConstructBuilding(b) => Some(WorkSite::Building(b)),
            OrderKind::ConstructDefense(d) => Some(WorkSite::Defense(d)),
            _ => None,
        }
    }

    /// World positions of squad `sq`'s living models.
    pub fn model_positions(sq: &Squad) -> Vec<(f32, f32)> {
        let n = sq.models as usize;
        if sq.slot_offsets.is_empty() {
            return vec![(sq.x, sq.z); n];
        }
        (0..n)
            .map(|i| {
                let o = sq.slot_offsets.get(i).copied().unwrap_or((0.0, 0.0));
                (sq.x + o.0, sq.z + o.1)
            })
            .collect()
    }

    /// Squad `sid`'s touch-slot claim on `site`, made (or remade) when it has none, works
    /// elsewhere, or lost or gained men: each living model takes the nearest slot no other
    /// builder on the site holds, nearest pairs first, up to [`MAX_BUILDERS_PER_SITE`]
    /// models on the site.
    pub(crate) fn claim_site_slots(
        &mut self,
        sid: SquadId,
        site: WorkSite,
        slots: &[(f32, f32)],
        shape: &WorkShape,
        centre_gap: f32,
    ) -> Vec<Option<usize>> {
        let Some(sq) = self.squads.get(&sid) else {
            return Vec::new();
        };
        let models = sq.models as usize;
        if let Some(c) = self.m27.claims.get(&sid) {
            let valid = c.site == site
                && c.slots.len() == models
                && c.slots.iter().flatten().all(|&i| i < slots.len());
            if valid {
                return c.slots.clone();
            }
        }
        let men = Self::model_positions(sq);
        // Slots other builders on this site still hold.
        let mut taken = vec![false; slots.len()];
        let mut used = 0usize;
        for (oid, c) in &self.m27.claims {
            if *oid == sid || c.site != site {
                continue;
            }
            let active = self
                .squads
                .get(oid)
                .is_some_and(|o| o.models > 0 && Self::site_of(o.order) == Some(site));
            if !active {
                continue;
            }
            for &i in c.slots.iter().flatten() {
                if i < taken.len() && !taken[i] {
                    taken[i] = true;
                    used += 1;
                }
            }
        }
        let cap = MAX_BUILDERS_PER_SITE.min(slots.len()).saturating_sub(used);
        let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
        for (m, p) in men.iter().enumerate() {
            for (k, s) in slots.iter().enumerate() {
                if !taken[k] {
                    pairs.push((dist_sq(p.0, p.1, s.0, s.1), m, k));
                }
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        // BUG-549 (M85): where a wall cuts markers off, the crew takes those it can reach.
        let at = (sq.x, sq.z);
        if let Some(side) = self.open_side(shape, centre_gap, slots, &taken, models, at) {
            pairs.retain(|p| side.contains(&p.2));
        }
        let mut claim = vec![None; models];
        let mut given = 0usize;
        for (_, m, k) in pairs {
            if given >= cap {
                break;
            }
            if claim[m].is_some() || taken[k] {
                continue;
            }
            claim[m] = Some(k);
            taken[k] = true;
            given += 1;
        }
        self.m27.claims.insert(
            sid,
            SlotClaim {
                site,
                slots: claim.clone(),
                idle: 0,
            },
        );
        claim
    }

    /// Living models of squad `sid` standing within [`MARKER_WORK_REACH_M`] of the slot
    /// they hold on `site`.
    pub fn builders_on_slots(&self, sid: SquadId, site: WorkSite) -> usize {
        let (Some(sq), Some(claim)) = (self.squads.get(&sid), self.m27.claims.get(&sid)) else {
            return 0;
        };
        if claim.site != site {
            return 0;
        }
        let Some(slots) = self.site_slots(site) else {
            return 0;
        };
        Self::model_positions(sq)
            .iter()
            .zip(claim.slots.iter())
            .filter(|(p, k)| {
                k.and_then(|k| slots.slots.get(k)).is_some_and(|s| {
                    dist_sq(p.0, p.1, s.0, s.1) <= MARKER_WORK_REACH_M * MARKER_WORK_REACH_M
                })
            })
            .count()
    }

    /// Living models of squad `sid` within [`VEHICLE_REPAIR_REACH_M`] of `shape`'s edge.
    pub fn models_within_rim(&self, sid: SquadId, shape: &WorkShape, reach: f32) -> usize {
        self.squads
            .get(&sid)
            .map(|sq| {
                Self::model_positions(sq)
                    .iter()
                    .filter(|p| shape.rim_distance(p.0, p.1) <= reach)
                    .count()
            })
            .unwrap_or(0)
    }

    /// Centre of the base building each claiming builder squad works on: his men may stand
    /// inside its footprint disc, where some retail markers lie.
    pub(crate) fn builder_site_centres(&self) -> BTreeMap<SquadId, (f32, f32)> {
        self.m27
            .claims
            .iter()
            .filter_map(|(sid, c)| {
                let WorkSite::Building(bid) = c.site else {
                    return None;
                };
                let sq = self.squads.get(sid)?;
                (sq.order == OrderKind::ConstructBuilding(bid)).then_some(())?;
                self.buildings
                    .iter()
                    .find(|b| b.id == bid)
                    .map(|b| (*sid, (b.x, b.z)))
            })
            .collect()
    }

    /// Drop claims of squads that no longer work the site they claimed.
    pub(crate) fn prune_slot_claims(&mut self) {
        let squads = &self.squads;
        self.m27.claims.retain(|sid, c| {
            squads
                .get(sid)
                .is_some_and(|s| s.models > 0 && Self::site_of(s.order) == Some(c.site))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_table_parses_with_the_schema() {
        let doc = offline();
        assert_eq!(doc.schema, OFFLINE_MARKER_SCHEMA);
        assert!(doc.markers.len() >= 40, "{} marker sets", doc.markers.len());
        assert!(doc.hulls.len() >= 40, "{} vehicle hulls", doc.hulls.len());
    }

    #[test]
    fn rotate_point_matches_bevy_rotation_y() {
        // `Quat::from_rotation_y(θ)` maps +X to (cos θ, -sin θ) and +Z to (sin θ, cos θ).
        let t = 0.7f32;
        let (x, z) = rotate_point(1.0, 0.0, t);
        assert!((x - t.pcos()).abs() < 1e-6 && (z + t.psin()).abs() < 1e-6);
        let (x, z) = rotate_point(0.0, 1.0, t);
        assert!((x - t.psin()).abs() < 1e-6 && (z - t.pcos()).abs() < 1e-6);
    }
}
