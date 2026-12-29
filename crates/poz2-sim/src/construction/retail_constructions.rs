//! Milestone 25: engineer constructions read from the retail menus.
//!
//! Every item the five builder squads' `squad_engineer_ext` construction menus list
//! (`combat_engineer_squad_mp`, `pioneer_squad_mp`, `rear_echelon_squad_mp`,
//! `assault_pioneer_squad_mp`, `sapper_squad_mp`; the base-building "advanced" menus stay with
//! `SimCommand::BuildStructure`) is a [`RetailConstructionSpec`]: the entity blueprint, its UCS
//! name and icon, the menu slot, the `cost_ext/time_cost` price and time, and the commander
//! upgrades that unlock it. [`ArmyStatsDb::load_from_vfs`] reads each blueprint live from
//! `AttribArchive.sga` ([`load_retail_constructions_from_vfs`]); the embedded table below is the
//! same data from patch 4.0.24336.0 for offline runs.
//!
//! `SimCommand::BuildRetailConstruction` places one by blueprint. It lands as a
//! [`FieldDefense`] of the nearest existing kind (so the renderer, sweepers, demolition and
//! repairs all see it) and keeps its own retail behaviour in [`SimWorld::retail_construction`]:
//!
//! - Mines with their retail trigger, weapon and critical: PMD-6 (`anti_personnel_mines`,
//!   `axis_mine_anti_personnel_mp` 40 damage, infantry only), PMD-6M
//!   (`light_anti_vehicle_mines`, 40 damage, vehicles only, `vehicle_re_mine_debuff`: speed and
//!   rotation x0.5 for 8 s), M7 (`m7_mines_mp`, `rear_echelon_mines_mp` 80 damage, vehicles only,
//!   the same debuff) and the Schu-Mine 42 (`schu_mine_42_mp`, `tm-35_mine_mp` 200 damage and a
//!   damaged engine, infantry and light vehicles). Each arms `mine_ext/initial_delay_seconds`
//!   2.5 s after it is laid.
//! - The Reinforced HMG Bunker (`concrete_bunker_commander_mp`, 960 hp, `pillbox_mg42_mp`,
//!   `spawner_ext/reinforce_radius` 15 m) fires as an MG bunker and reinforces.
//! - The Reinforced Repair Bunker and the Soviet Repair Station
//!   (`concrete_repair_bunker_commander_mp` 960 hp, `repair_station_mp` 300 hp,
//!   `repair_station_ext`) keep repair pioneers that mend friendly vehicles.
//! - The OKW Flak Emplacement (`flak_emplacement`, 470 hp, `flak_emplacement_20mm`: 20 damage,
//!   40 m, 3 rounds/s for 2.25 s then 3.5 s cooldown) shoots infantry and light vehicles.
//! - The Soviet Field Camp and British Forward Assembly (`soviet_forward_hq_urban_defense_mp`
//!   640 hp, `brit_forward_hq_mp` 600 hp) reinforce within `spawner_ext/reinforce_radius` 20 m
//!   and keep medics that heal infantry.
//! - The standard defenses (wire, tank traps, sandbags, trenches, bunkers, Teller mines, mine
//!   fields, caches, emplacements) behave as their [`FieldDefenseKind`].
//!
//! Since Milestone 42 howitzer emplacements become their crewed guns and the Soviet rally
//! point reinforces, heals and takes retreats ([`crate::construction::engineer_constructions`]); only camp fires are listed
//! but not built ([`RetailConstructionView::simulated`] is false).
use std::sync::Arc;

use poz2_rgd::{RgdFile, UcsTable};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

use crate::protocol::{BunkerUpgrade, FieldDefense, FieldDefenseKind};
use crate::*;

/// What a construction is, for menus and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConstructionCategory {
    AntiPersonnelMine,
    LightAtMine,
    HeavyAtMine,
    StandardMine,
    MineField,
    Bunker,
    RepairBunker,
    FlakEmplacement,
    Howitzer,
    ForwardHq,
    Sandbags,
    BarbedWire,
    TankTrap,
    SlitTrench,
    FuelCache,
    MunitionsCache,
    Other,
}

/// One retail engineer-menu construction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetailConstructionSpec {
    /// Entity blueprint stem (`attrib/ebps/**/<ebp>.rgd`).
    pub ebp: String,
    /// `ui_ext/screen_name` from the UCS table.
    pub display_name: String,
    /// `ui_ext/icon_name`.
    pub icon_name: String,
    /// Menu slot as the archive stores it (`ui_position`: tens are the row, units the column).
    pub ui_pos_raw: u32,
    /// `cost_ext/time_cost/cost`.
    pub cost_mp: f32,
    pub cost_mun: f32,
    pub cost_fuel: f32,
    /// `cost_ext/time_cost/time_seconds`.
    pub build_secs: f32,
    /// Upgrades that unlock it: any one entry suffices; an entry `a+b` needs both, and
    /// `structure:<ebp>` needs that completed building (the British command posts). Empty means
    /// always available.
    pub req_upgrades: Vec<String>,
    pub category: ConstructionCategory,
}

/// One row of the construction table: who builds it and where its blueprint lives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetailConstructionRow {
    /// Builder squad blueprint stem.
    pub builder_sbps: String,
    pub faction: Faction,
    /// `attrib/ebps/**` path of the blueprint.
    pub rgd_path: String,
    /// `health_ext/hitpoints`.
    pub hitpoints: f32,
    pub spec: RetailConstructionSpec,
}

/// The construction table [`ArmyStatsDb`] carries.
pub type RetailConstructionTable = Arc<Vec<RetailConstructionRow>>;

/// A construction as one squad's menu offers it now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RetailConstructionView {
    pub builder_sbps: String,
    pub spec: RetailConstructionSpec,
    /// Price and time with the owner's retail bulletins on the blueprint.
    pub cost_mp: f32,
    pub cost_mun: f32,
    pub cost_fuel: f32,
    pub build_secs: f32,
    /// The owner has what [`RetailConstructionSpec::req_upgrades`] asks for.
    pub unlocked: bool,
    /// This build places and runs it (camp fires are listed only).
    pub simulated: bool,
    /// The player can pay for it now.
    pub affordable: bool,
}

/// Who sets a retail mine off (`mine_ext/trigger_type`, and the weapon's damage table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MineTrigger {
    Infantry,
    Vehicles,
    InfantryAndLightVehicles,
}

/// The critical a mine's weapon puts on a vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum MineVehicleCritical {
    None,
    /// `vehicle_re_mine_debuff`: speed and rotation x0.5 for this many seconds.
    Debuff(f32),
    /// `vehicle_damage_engine`: the engine stays damaged until repaired.
    EngineDamage,
    /// `vehicle_lose_treads_or_wheels` (BUG-249, M67): the treads or wheels are blown off and
    /// the vehicle is immobilized (`engine_destroyed`) until repaired to full health. The
    /// heavy AT mines: Riegel 43 and the M20's M6.
    EngineDestroyed,
}

/// Retail weapon of a mine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailMineProfile {
    /// `attrib/weapon/**` stem.
    pub weapon: &'static str,
    pub trigger: MineTrigger,
    /// `weapon_bag/damage/max` against infantry (after its target-type multiplier).
    pub infantry_damage: f32,
    /// `weapon_bag/damage/max` against vehicles.
    pub vehicle_damage: f32,
    /// `area_effect/area_info/radius` and the far distance the full damage reaches (m).
    pub blast_radius: f32,
    pub full_damage_m: f32,
    pub vehicle_critical: MineVehicleCritical,
}

/// [`RetailMineProfile`] as it is written into a world snapshot (Milestone 40): the
/// weapon stem owned, interned back to `&'static str` on load.
#[derive(serde::Serialize, serde::Deserialize)]
struct RetailMineProfileData {
    weapon: String,
    trigger: MineTrigger,
    infantry_damage: f32,
    vehicle_damage: f32,
    blast_radius: f32,
    full_damage_m: f32,
    vehicle_critical: MineVehicleCritical,
}

impl From<RetailMineProfileData> for RetailMineProfile {
    fn from(d: RetailMineProfileData) -> Self {
        Self {
            weapon: crate::snapshot::serde_shared::serde_static_str::intern(&d.weapon),
            trigger: d.trigger,
            infantry_damage: d.infantry_damage,
            vehicle_damage: d.vehicle_damage,
            blast_radius: d.blast_radius,
            full_damage_m: d.full_damage_m,
            vehicle_critical: d.vehicle_critical,
        }
    }
}

impl serde::Serialize for RetailMineProfile {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        RetailMineProfileData::from(*self).serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for RetailMineProfile {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        RetailMineProfileData::deserialize(d).map(Self::from)
    }
}

impl From<RetailMineProfile> for RetailMineProfileData {
    fn from(p: RetailMineProfile) -> Self {
        Self {
            weapon: p.weapon.to_owned(),
            trigger: p.trigger,
            infantry_damage: p.infantry_damage,
            vehicle_damage: p.vehicle_damage,
            blast_radius: p.blast_radius,
            full_damage_m: p.full_damage_m,
            vehicle_critical: p.vehicle_critical,
        }
    }
}

/// Riegel 43 heavy AT mine (BUG-249, M67): `weapon/axis/explosive_weapons/mines/axis_riegel_43_mine_mp`
/// (4.0.24336.0): damage 320 (penetration 1000), infantry `target_type_table` x0.35 (112),
/// `area_effect` radius 5 with distance 1.25 / 2.5 / 3.75; `on_penetrated_actions` vs vehicle:
/// 100% `trigger_critical_action` `vehicle_lose_treads_or_wheels`. `mine_ext/trigger_type`
/// vehicle. Laid by the 251 (`lay_heavy_at_mine` spawns `halftrack_riegel_43_mine_mp`) and
/// built as `riegel_43_mine_mp` (60 munitions, 30 s); both carry this weapon.
pub const RIEGEL_43_MINE: RetailMineProfile = RetailMineProfile {
    weapon: "axis_riegel_43_mine_mp",
    trigger: MineTrigger::Vehicles,
    infantry_damage: 112.0,
    vehicle_damage: 320.0,
    blast_radius: 5.0,
    full_damage_m: 3.75,
    vehicle_critical: MineVehicleCritical::EngineDestroyed,
};

/// The M20's M6 heavy AT mine (BUG-249, M67): `weapon/aef/explosive_weapons/mines/m20_m6_mine_mp`
/// (4.0.24336.0): damage 400 (penetration 1000, no target-type multiplier), `area_effect`
/// radius 5 with distance 1.5 / 2 / 2.5; `on_penetrated_actions` vs vehicle:
/// `trigger_critical_action` `vehicle_lose_treads_or_wheels`. `mine_ext/trigger_type` vehicle.
/// `m8_lay_heavy_mine` (60 munitions, 12 s) and its Vet 3 copy (7 s) spawn `m20_m6_at_mine_mp`.
pub const M20_M6_MINE: RetailMineProfile = RetailMineProfile {
    weapon: "m20_m6_mine_mp",
    trigger: MineTrigger::Vehicles,
    infantry_damage: 400.0,
    vehicle_damage: 400.0,
    blast_radius: 5.0,
    full_damage_m: 2.5,
    vehicle_critical: MineVehicleCritical::EngineDestroyed,
};

/// Ticker shown over a vehicle a heavy AT mine immobilizes (BUG-249).
pub const MINE_TREADS_DESTROYED_TICKER: &str = "TREADS DESTROYED! IMMOBILIZED!";

/// The mine blueprint a retail mine-laying ability spawns (`spawn_entity/entity_blueprint`)
/// when that mine has its own [`RetailMineProfile`] (BUG-249, M67).
pub fn ability_mine_ebp(ability_stem: &str) -> Option<&'static str> {
    match ability_stem {
        "lay_heavy_at_mine" => Some("halftrack_riegel_43_mine_mp"),
        // The Vet 3 copy spawns the same blueprint, faster.
        "m8_lay_heavy_mine" | "m8_lay_heavy_mine_vet_3" => Some("m20_m6_at_mine_mp"),
        _ => None,
    }
}

/// Display name of an ability-laid retail mine (not on any builder menu).
fn ability_mine_display_name(ebp: &str) -> Option<&'static str> {
    match ebp {
        "riegel_43_mine_mp" | "halftrack_riegel_43_mine_mp" => Some("Riegel 43 Anti-tank Mine"),
        "m20_m6_at_mine_mp" | "m20_m6_at_mine_vet_3_mp" => Some("M6 Anti-Tank Mine"),
        _ => None,
    }
}

/// Hit points of an ability-laid retail mine (`health_ext/hitpoints` 20).
const ABILITY_MINE_HP: f32 = 20.0;

/// Seconds a laid retail mine waits before it can go off (`mine_ext/initial_delay_seconds`).
pub const RETAIL_MINE_ARM_SECS: f32 = 2.5;
/// A trigger within this distance of the mine sets it off (m): retail `detonate_radius` 0.01
/// against the victim's footprint.
pub const RETAIL_MINE_TRIGGER_M: f32 = 2.0;
/// `flak_emplacement_20mm`: range, damage, burst and cooldown.
pub const FLAK_EMPLACEMENT_RANGE_M: f32 = 40.0;
pub const FLAK_EMPLACEMENT_DAMAGE: f32 = 20.0;
pub const FLAK_EMPLACEMENT_BURST_SECS: f32 = 2.25;
pub const FLAK_EMPLACEMENT_RATE_OF_FIRE: f32 = 3.0;
pub const FLAK_EMPLACEMENT_COOLDOWN_SECS: f32 = 3.5;

/// How a placed construction runs.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ConstructionRuntime {
    /// Exactly a field defense of this kind.
    Field(FieldDefenseKind),
    /// A retail mine (placed as a [`FieldDefenseKind::LandMine`]).
    Mine(RetailMineProfile),
    /// A bunker; `mg` fires as an MG bunker, `reinforce_m` is its reinforce radius (0: none).
    Bunker { mg: bool, reinforce_m: f32 },
    /// Repair pioneers mend friendly vehicles.
    Repair,
    /// Flak emplacement.
    Flak,
    /// Forward HQ: reinforces within `reinforce_m` and keeps medics.
    ForwardHq { reinforce_m: f32 },
    /// Listed, not built in this build.
    Unsimulated,
}

impl ConstructionRuntime {
    /// The field defense kind a placed construction uses.
    pub fn field_kind(self) -> Option<FieldDefenseKind> {
        match self {
            Self::Field(kind) => Some(kind),
            Self::Mine(_) => Some(FieldDefenseKind::LandMine),
            Self::Bunker { .. } | Self::Repair | Self::Flak | Self::ForwardHq { .. } => {
                Some(FieldDefenseKind::Bunker)
            }
            Self::Unsimulated => None,
        }
    }
}

/// How the construction `ebp` runs.
pub fn construction_runtime(ebp: &str) -> ConstructionRuntime {
    use ConstructionRuntime as R;
    use FieldDefenseKind as K;
    match ebp {
        "anti_personnel_mines" => R::Mine(RetailMineProfile {
            weapon: "axis_mine_anti_personnel_mp",
            trigger: MineTrigger::Infantry,
            infantry_damage: 40.0,
            vehicle_damage: 0.0,
            blast_radius: 5.0,
            full_damage_m: 3.75,
            vehicle_critical: MineVehicleCritical::None,
        }),
        "light_anti_vehicle_mines" => R::Mine(RetailMineProfile {
            weapon: "light_anti_vehicle_mines",
            trigger: MineTrigger::Vehicles,
            infantry_damage: 0.0,
            vehicle_damage: 40.0,
            blast_radius: 5.0,
            full_damage_m: 2.5,
            vehicle_critical: MineVehicleCritical::Debuff(8.0),
        }),
        "m7_mines_mp" => R::Mine(RetailMineProfile {
            weapon: "rear_echelon_mines_mp",
            trigger: MineTrigger::Vehicles,
            infantry_damage: 30.0,
            vehicle_damage: 80.0,
            blast_radius: 5.0,
            full_damage_m: 3.75,
            vehicle_critical: MineVehicleCritical::Debuff(8.0),
        }),
        "schu_mine_42_mp" => R::Mine(RetailMineProfile {
            weapon: "tm-35_mine_mp",
            trigger: MineTrigger::InfantryAndLightVehicles,
            infantry_damage: 200.0,
            vehicle_damage: 200.0,
            blast_radius: 5.0,
            full_damage_m: 2.5,
            vehicle_critical: MineVehicleCritical::EngineDamage,
        }),
        // BUG-249 (M67): the heavy AT mines break treads instead of damaging the engine.
        "riegel_43_mine_mp" | "halftrack_riegel_43_mine_mp" => R::Mine(RIEGEL_43_MINE),
        "m20_m6_at_mine_mp" | "m20_m6_at_mine_vet_3_mp" => R::Mine(M20_M6_MINE),
        "soviet_mine_mp" | "brit_mine_mp" => R::Field(K::LandMine),
        "teller_mine_mp" => R::Field(K::TellerMine),
        "mine_field_mp" | "mine_field_westgerman_mp" => R::Field(K::SMineField),
        "bunker_mp" => R::Field(K::Bunker),
        "concrete_bunker_commander_mp" => R::Bunker {
            mg: true,
            reinforce_m: 15.0,
        },
        "dshk_38_commander_machine_gun_nest_mp" => R::Bunker {
            mg: true,
            reinforce_m: 0.0,
        },
        "fighting_position_mp" | "fighting_position_riflemen_mp" => R::Bunker {
            mg: false,
            reinforce_m: 0.0,
        },
        "bunker_westgerman_mp" => R::Bunker {
            mg: false,
            reinforce_m: 0.0,
        },
        "aef_mine_riflemen_mp" | "aef_mine_mp" | "tommy_aef_mine_mp" => R::Field(K::LandMine),
        "concrete_repair_bunker_commander_mp" | "repair_station_mp" => R::Repair,
        "flak_emplacement" => R::Flak,
        "soviet_forward_hq_urban_defense_mp"
        | "brit_forward_hq_mp"
        | "brit_forward_hq_commander_mp" => R::ForwardHq { reinforce_m: 20.0 },
        "barbed_wire_fence__construction__mp"
        | "aef_barbed_wire_fence__construction__mp"
        | "reinforced_barbed_wire_fence__construction__mp"
        | "barbed_wire_fence_cmd__construction__mp"
        | "barbed_wire_fence_volk__construction__mp"
        | "british_barbed_wire_fence_cmd__construction__mp" => R::Field(K::BarbedWire),
        "tanktrap" | "tank_trap__construction__" | "aef_tank_trap__construction__mp" => {
            R::Field(K::TankTrap)
        }
        "german_sandbag_fence__construction__"
        | "wg_sandbag_fence__construction__mp"
        | "aef_sandbagwall_cover_specialization__construction__"
        | "aef_sandbagwall_cover_specialization"
        | "brit_sandbag_fence_sapper__construction__"
        | "brit_sandbag_fence__construction__"
        | "german_sandbag_fence_cmd__construction__mp"
        | "sand_bag_soviet__construction__mp" => R::Field(K::Sandbags),
        "slit_trench_german_mp" | "slit_trench_sapper_mp" => R::Field(K::SlitTrench),
        "observation_post_fuel_aef_mp" | "observation_post_fuel_british_mp" => {
            R::Field(K::FuelCache)
        }
        "observation_post_munition_aef_mp" | "observation_post_munition_british_mp" => {
            R::Field(K::MunitionsCache)
        }
        "pak43_88mm_at_gun_mp" | "pak43_88mm_at_gun_westgerman_mp" => R::Field(K::Pak43),
        // Milestone 42: a howitzer emplacement is built as a site and becomes its crewed gun
        // (`crate::construction::engineer_constructions::HOWITZER_EMPLACEMENTS`); the Airborne Rally Point reinforces within
        // its retail `spawner_ext/reinforce_radius`, keeps medics and is a retreat point.
        "howitzer_105mm_le_fh18_mp"
        | "okw_howitzer_105mm_le_fh18_mp"
        | "m1937_152mm_ml_20_artillery_mp"
        | "m1931_203mm_b-4_howitzer_artillery_commander_mp" => R::Field(K::Bunker),
        "soviet_rally_point_airbourne_mp" => R::Bunker {
            mg: false,
            reinforce_m: crate::construction::engineer_constructions::RALLY_POINT_REINFORCE_M,
        },
        "brit_3_inch_mortar_emplacement" | "brit_3_inch_mortar_emplacement_commander_mp" => {
            R::Field(K::MortarPit)
        }
        "brit_17_pounder_pit_mp" | "brit_17_pounder_pit_commander_mp" => {
            R::Field(K::SeventeenPounder)
        }
        "brit_bofors_40mm_autocannon_mp" | "brit_bofors_40mm_autocannon_commander_mp" => {
            R::Field(K::Bofors)
        }
        _ => R::Unsimulated,
    }
}

/// The retail builder squad of a `faction`'s engineer role.
pub fn retail_builder_sbps(faction: Faction) -> &'static str {
    match faction {
        Faction::Soviet => "combat_engineer_squad_mp",
        Faction::Wehrmacht => "pioneer_squad_mp",
        Faction::UsForces => "rear_echelon_squad_mp",
        Faction::Okw => "assault_pioneer_squad_mp",
        Faction::British => "sapper_squad_mp",
    }
}

#[allow(clippy::too_many_arguments)]
fn seed(
    builder: &str,
    faction: Faction,
    rgd_path: &str,
    ebp: &str,
    name: &str,
    icon: &str,
    ui: u32,
    mp: f32,
    mun: f32,
    fuel: f32,
    secs: f32,
    hp: f32,
    reqs: &[&str],
    category: ConstructionCategory,
) -> RetailConstructionRow {
    RetailConstructionRow {
        builder_sbps: builder.to_string(),
        faction,
        rgd_path: rgd_path.to_string(),
        hitpoints: hp,
        spec: RetailConstructionSpec {
            ebp: ebp.to_string(),
            display_name: name.to_string(),
            icon_name: icon.to_string(),
            ui_pos_raw: ui,
            cost_mp: mp,
            cost_mun: mun,
            cost_fuel: fuel,
            build_secs: secs,
            req_upgrades: reqs.iter().map(|r| r.to_string()).collect(),
            category,
        },
    }
}

/// The embedded construction table (patch 4.0.24336.0): 125 menu items, the five builders'
/// 52, the USF Riflemen's 5 (Milestone 57) and the other infantry squads' 68 (Milestone 69).
pub fn offline_retail_constructions() -> RetailConstructionTable {
    static TABLE: std::sync::OnceLock<RetailConstructionTable> = std::sync::OnceLock::new();
    TABLE
        .get_or_init(|| {
            use ConstructionCategory as C;
            Arc::new(vec![
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/soviet_mine_mp.rgd", "soviet_mine_mp", "TM-35 Mine", "Icons_abilities_ability_soviet_tm35_mines", 11, 0.0, 30.0, 0.0, 40.0, 20.0, &[], C::StandardMine),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence__construction__mp.rgd", "barbed_wire_fence__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 12.0, 110.0, &[], C::BarbedWire),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/team_weapons/soviet_field_artillery/m1931_203mm_b-4_howitzer_artillery_commander_mp.rgd", "m1931_203mm_b-4_howitzer_artillery_commander_mp", "B-4 203mm Howitzer", "Icons_vehicles_vehicle_soviet_b4_artillery_gun", 13, 100.0, 0.0, 50.0, 240.0, 400.0, &["howtizer_203mm"], C::Howitzer),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/team_weapons/soviet_field_artillery/m1937_152mm_ml_20_artillery_mp.rgd", "m1937_152mm_ml_20_artillery_mp", "ML-20 152mm Gun-Howitzer", "Icons_vehicles_vehicle_soviet_ml20_artillery_gun", 13, 160.0, 0.0, 50.0, 240.0, 400.0, &["ml_20_howitzer_unlock"], C::Howitzer),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/soviet_rally_point_airbourne_mp.rgd", "soviet_rally_point_airbourne_mp", "Rally Point", "Icons_commander_rally_point", 13, 100.0, 0.0, 15.0, 90.0, 240.0, &["rally_point"], C::Other),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/tanktrap.rgd", "tanktrap", "Tank Trap", "Icons_buildings_building_soviet_tank_traps", 13, 0.0, 0.0, 0.0, 30.0, 500.0, &["tank_traps", "light_anti_vehicle_mines"], C::TankTrap),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/anti_personnel_mines.rgd", "anti_personnel_mines", "PMD-6 Anti-Personnel Mine", "Icons_commander_cmdr_german_mine_pmd6", 21, 0.0, 7.0, 0.0, 10.0, 20.0, &["anti_personnel_mines", "tank_traps"], C::AntiPersonnelMine),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/light_anti_vehicle_mines.rgd", "light_anti_vehicle_mines", "PMD-6M Light Anti-Vehicle Mines", "Icons_buildings_building_soviet_at_mine", 21, 0.0, 10.0, 0.0, 25.0, 20.0, &["light_anti_vehicle_mines"], C::LightAtMine),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/repair_station_mp.rgd", "repair_station_mp", "Repair Station", "Icons_buildings_building_common_support_bay", 21, 125.0, 45.0, 0.0, 60.0, 300.0, &["repair_bunker"], C::RepairBunker),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/soviet_forward_hq_urban_defense_mp.rgd", "soviet_forward_hq_urban_defense_mp", "Field Camp", "Icons_buildings_building_common_radio_hq", 21, 200.0, 0.0, 25.0, 150.0, 640.0, &["forward_hq"], C::ForwardHq),
    seed("combat_engineer_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/dshk_38_commander_machine_gun_nest_mp.rgd", "dshk_38_commander_machine_gun_nest_mp", "Bunker", "Icons_buildings_building_soviet_mg_nest", 22, 150.0, 0.0, 0.0, 60.0, 480.0, &["tank_traps", "light_anti_vehicle_mines"], C::Bunker),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/bunker/bunker_mp.rgd", "bunker_mp", "Bunker", "Icons_buildings_building_german_bunker", 11, 150.0, 0.0, 0.0, 60.0, 480.0, &[], C::Bunker),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence__construction__mp.rgd", "barbed_wire_fence__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 12.0, 110.0, &[], C::BarbedWire),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/teller_mine_mp.rgd", "teller_mine_mp", "Teller Mines", "Icons_buildings_building_german_mines", 13, 0.0, 50.0, 0.0, 30.0, 20.0, &[], C::HeavyAtMine),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/mine_field_mp.rgd", "mine_field_mp", "S-Mine Field", "Icons_buildings_building_german_mine_field", 14, 0.0, 15.0, 0.0, 10.0, 20.0, &[], C::MineField),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/german_sandbag_fence__construction__.rgd", "german_sandbag_fence__construction__", "Sandbags", "Icons_buildings_building_west_german_sandbags", 21, 0.0, 0.0, 0.0, 45.0, 240.0, &[], C::Sandbags),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 22, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/tank_trap__construction__.rgd", "tank_trap__construction__", "Tank Trap", "Icons_buildings_building_german_tank_traps", 22, 0.0, 0.0, 0.0, 30.0, 500.0, &["defensive_fortifications", "heavy_fortifications", "advanced_defensive_fortifications"], C::TankTrap),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/slit_trench_german_mp.rgd", "slit_trench_german_mp", "Trench", "Icons_buildings_building_german_slit_trench", 23, 0.0, 0.0, 0.0, 60.0, 600.0, &["defensive_fortifications", "heavy_fortifications", "advanced_defensive_fortifications", "trench"], C::SlitTrench),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/team_weapons/german_field_artillery/howitzer_105mm_le_fh18_mp.rgd", "howitzer_105mm_le_fh18_mp", "leFH 18 Artillery", "Icons_vehicles_vehicle_german_howitzer", 24, 160.0, 0.0, 50.0, 240.0, 400.0, &["howitzer_105mm_emplacement"], C::Howitzer),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/bunker/concrete_repair_bunker_commander_mp.rgd", "concrete_repair_bunker_commander_mp", "Reinforced Repair Bunker", "Icons_buildings_building_german_concrete_repair_bunker", 31, 300.0, 0.0, 0.0, 140.0, 960.0, &["advanced_defensive_fortifications", "forward_repair_station"], C::RepairBunker),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/bunker/concrete_bunker_commander_mp.rgd", "concrete_bunker_commander_mp", "Reinforced HMG Bunker", "Icons_buildings_building_german_concrete_mg_bunker", 32, 300.0, 0.0, 0.0, 140.0, 960.0, &["advanced_defensive_fortifications"], C::Bunker),
    seed("pioneer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/team_weapons/at_gun/pak43_88mm_at_gun_mp.rgd", "pak43_88mm_at_gun_mp", "Pak 43 88mm AT Gun", "Icons_commander_cmdr_german_pak_43_at_gun", 33, 170.0, 0.0, 45.0, 192.0, 640.0, &["pak_43_emplacement"], C::Other),
    seed("rear_echelon_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/aef_barbed_wire_fence__construction__mp.rgd", "aef_barbed_wire_fence__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 11, 0.0, 0.0, 0.0, 24.0, 110.0, &[], C::BarbedWire),
    seed("rear_echelon_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/aef_tank_trap__construction__mp.rgd", "aef_tank_trap__construction__mp", "Tank Trap", "Icons_buildings_building_german_tank_traps", 12, 0.0, 0.0, 0.0, 30.0, 500.0, &[], C::TankTrap),
    seed("rear_echelon_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/fighting_position/fighting_position_mp.rgd", "fighting_position_mp", "Fighting Position", "Icons_buildings_building_aef_fighting_position", 13, 125.0, 0.0, 0.0, 60.0, 400.0, &[], C::Bunker),
    seed("rear_echelon_squad_mp", Faction::UsForces, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("rear_echelon_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/observation_post/observation_post_munition_aef_mp.rgd", "observation_post_munition_aef_mp", "Munitions Cache", "Icons_buildings_building_soviet_munitions", 21, 250.0, 0.0, 0.0, 80.0, 500.0, &[], C::MunitionsCache),
    seed("rear_echelon_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/observation_post/observation_post_fuel_aef_mp.rgd", "observation_post_fuel_aef_mp", "Fuel Cache", "Icons_buildings_building_soviet_fuel", 22, 250.0, 0.0, 0.0, 80.0, 500.0, &[], C::FuelCache),
    seed("rear_echelon_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/pm/buildings/defensive_structures/aef_sandbagwall_cover_specialization__construction__.rgd", "aef_sandbagwall_cover_specialization__construction__", "Sandbag Wall", "Icons_buildings_building_soviet_sandbags", 23, 0.0, 0.0, 0.0, 90.0, 500.0, &["cover_specialization"], C::Sandbags),
    seed("rear_echelon_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/m7_mines_mp.rgd", "m7_mines_mp", "M7 Light Anti-Vehicle Mines", "Icons_buildings_building_aef_m7_light_at_mine", 23, 0.0, 10.0, 0.0, 20.0, 20.0, &[], C::LightAtMine),
    // Milestone 57 (BUG-121): `riflemen_squad_mp`'s `squad_engineer_ext` menu. Everything but the
    // fire pit is hidden (`usage_and_display`) until Riflemen Field Defenses
    // (`riflemen_defensive_buildings`, a free passive of Infantry/Rifle/Heavy Cavalry Company)
    // is owned; stock Riflemen build nothing in retail. The sandbag fence sits at retail
    // `ui_position` 0; the Sandbag Wall (slot 23) needs a commander's `cover_specialization`.
    seed("riflemen_squad_mp", Faction::UsForces, "attrib/ebps/races/west_german/buildings/defensive_structures/wg_sandbag_fence__construction__mp.rgd", "wg_sandbag_fence__construction__mp", "Sandbags", "Icons_buildings_building_west_german_sandbags", 0, 0.0, 0.0, 0.0, 90.0, 240.0, &["riflemen_defensive_buildings"], C::Sandbags),
    seed("riflemen_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/aef_mine_riflemen_mp.rgd", "aef_mine_riflemen_mp", "M5 Mine", "Icons_abilities_ability_aef_mine", 11, 0.0, 30.0, 0.0, 40.0, 20.0, &["riflemen_defensive_buildings"], C::StandardMine),
    seed("riflemen_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/fighting_position/fighting_position_riflemen_mp.rgd", "fighting_position_riflemen_mp", "Fighting Position", "Icons_buildings_building_aef_fighting_position", 13, 125.0, 0.0, 0.0, 60.0, 400.0, &["riflemen_defensive_buildings"], C::Bunker),
    seed("riflemen_squad_mp", Faction::UsForces, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("riflemen_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/pm/buildings/defensive_structures/aef_sandbagwall_cover_specialization__construction__.rgd", "aef_sandbagwall_cover_specialization__construction__", "Sandbag Wall", "Icons_buildings_building_soviet_sandbags", 23, 0.0, 0.0, 0.0, 90.0, 500.0, &["cover_specialization"], C::Sandbags),
    seed("assault_pioneer_squad_mp", Faction::Okw, "attrib/ebps/races/west_german/buildings/defensive_structures/schu_mine_42_mp.rgd", "schu_mine_42_mp", "Schu-Mine 42", "Icons_buildings_building_west_german_schu_mine", 11, 0.0, 30.0, 0.0, 40.0, 20.0, &[], C::StandardMine),
    seed("assault_pioneer_squad_mp", Faction::Okw, "attrib/ebps/races/west_german/buildings/defensive_structures/reinforced_barbed_wire_fence__construction__mp.rgd", "reinforced_barbed_wire_fence__construction__mp", "Reinforced Steel Barricade", "Icons_buildings_building_reinforced_barbwire", 12, 0.0, 0.0, 0.0, 36.0, 200.0, &[], C::BarbedWire),
    seed("assault_pioneer_squad_mp", Faction::Okw, "attrib/ebps/races/german/buildings/defensive_structure/tank_trap__construction__.rgd", "tank_trap__construction__", "Tank Trap", "Icons_buildings_building_german_tank_traps", 13, 0.0, 0.0, 0.0, 30.0, 500.0, &["defensive_fortifications", "heavy_fortifications", "advanced_defensive_fortifications"], C::TankTrap),
    seed("assault_pioneer_squad_mp", Faction::Okw, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("assault_pioneer_squad_mp", Faction::Okw, "attrib/ebps/races/german/buildings/defensive_structure/slit_trench_german_mp.rgd", "slit_trench_german_mp", "Trench", "Icons_buildings_building_german_slit_trench", 21, 0.0, 0.0, 0.0, 60.0, 600.0, &["defensive_fortifications", "heavy_fortifications", "advanced_defensive_fortifications", "trench"], C::SlitTrench),
    seed("assault_pioneer_squad_mp", Faction::Okw, "attrib/ebps/races/west_german/buildings/defensive_structures/mine_field_westgerman_mp.rgd", "mine_field_westgerman_mp", "S-Mine Field", "Icons_buildings_building_german_mine_field", 22, 0.0, 15.0, 0.0, 10.0, 20.0, &["heavy_fortifications"], C::MineField),
    seed("assault_pioneer_squad_mp", Faction::Okw, "attrib/ebps/races/west_german/team_weapons/german_field_artillery/okw_howitzer_105mm_le_fh18_mp.rgd", "okw_howitzer_105mm_le_fh18_mp", "leFH 18 Artillery", "Icons_vehicles_vehicle_german_howitzer", 23, 160.0, 0.0, 50.0, 240.0, 400.0, &["howitzer_105mm_emplacement_okw"], C::Howitzer),
    seed("assault_pioneer_squad_mp", Faction::Okw, "attrib/ebps/races/west_german/team_weapons/at_gun/pak43_88mm_at_gun_westgerman_mp.rgd", "pak43_88mm_at_gun_westgerman_mp", "Pak 43 88mm AT Gun", "Icons_commander_cmdr_german_pak_43_at_gun", 24, 170.0, 0.0, 45.0, 192.0, 640.0, &["pak_43_emplacement"], C::Other),
    seed("assault_pioneer_squad_mp", Faction::Okw, "attrib/ebps/races/west_german/buildings/defensive_structures/flak_emplacement.rgd", "flak_emplacement", "Flak Emplacement", "Icons_buildings_building_west_german_flak_emplacement", 31, 200.0, 0.0, 20.0, 90.0, 470.0, &["heavy_fortifications"], C::FlakEmplacement),
    seed("sapper_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/defensive_structures/brit_mine_mp.rgd", "brit_mine_mp", "Modified M6 Mine", "Icons_abilities_ability_british_ap_mine_no_3_mk1", 11, 0.0, 30.0, 0.0, 40.0, 20.0, &[], C::StandardMine),
    seed("sapper_squad_mp", Faction::British, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence__construction__mp.rgd", "barbed_wire_fence__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 12.0, 110.0, &[], C::BarbedWire),
    seed("sapper_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/defensive_structures/brit_sandbag_fence_sapper__construction__.rgd", "brit_sandbag_fence_sapper__construction__", "Sandbags", "Icons_buildings_building_west_german_sandbags", 13, 0.0, 0.0, 0.0, 68.0, 240.0, &["defensive_operations"], C::Sandbags),
    seed("sapper_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/defensive_structure/slit_trench_sapper_mp.rgd", "slit_trench_sapper_mp", "Trench", "Icons_buildings_building_german_slit_trench", 14, 0.0, 0.0, 0.0, 60.0, 600.0, &["defensive_operations"], C::SlitTrench),
    seed("sapper_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/defensive_structures/brit_forward_hq_mp.rgd", "brit_forward_hq_mp", "Forward Assembly", "Icons_buildings_building_british_forward_assembly", 21, 200.0, 0.0, 0.0, 150.0, 600.0, &["structure:british_building_1_mp"], C::ForwardHq),
    seed("sapper_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/emplacements/brit_3_inch_mortar_emplacement.rgd", "brit_3_inch_mortar_emplacement", "3-inch Mortar Emplacement", "Icons_buildings_building_british_mortar_pit", 22, 250.0, 0.0, 0.0, 90.0, 700.0, &["structure:british_building_1_mp"], C::Other),
    seed("sapper_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/emplacements/brit_17_pounder_pit_mp.rgd", "brit_17_pounder_pit_mp", "QF 17-Pounder AT Gun Emplacement", "Icons_buildings_building_british_17_pounder", 23, 400.0, 0.0, 75.0, 160.0, 900.0, &["structure:british_building_2_mp"], C::Other),
    seed("sapper_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/emplacements/brit_bofors_40mm_autocannon_mp.rgd", "brit_bofors_40mm_autocannon_mp", "Bofors QF 40mm Emplacement", "Icons_buildings_building_british_bofors", 24, 280.0, 0.0, 30.0, 120.0, 1000.0, &["platoon_bofors_research_mp+structure:british_building_1_mp"], C::FlakEmplacement),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/observation_post/observation_post_munition_british_mp.rgd", "observation_post_munition_british_mp", "Munitions Cache", "Icons_buildings_building_soviet_munitions", 31, 250.0, 0.0, 0.0, 80.0, 500.0, &[], C::MunitionsCache),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/observation_post/observation_post_fuel_british_mp.rgd", "observation_post_fuel_british_mp", "Fuel Cache", "Icons_buildings_building_soviet_fuel", 32, 250.0, 0.0, 0.0, 80.0, 500.0, &[], C::FuelCache),
    seed("sapper_squad_mp", Faction::British, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 33, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    // Milestone 69 (BUG-276): every infantry squad's own `squad_engineer_ext` menu. Grenadiers,
    // Assault Grenadiers and Osttruppen build the `bunker_mp` their Pioneers do.
    seed("grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/bunker/bunker_mp.rgd", "bunker_mp", "Bunker", "Icons_buildings_building_german_bunker", 11, 150.0, 0.0, 0.0, 60.0, 480.0, &[], C::Bunker),
    seed("grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence_cmd__construction__mp.rgd", "barbed_wire_fence_cmd__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 20.0, 110.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::BarbedWire),
    seed("grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/german_sandbag_fence_cmd__construction__mp.rgd", "german_sandbag_fence_cmd__construction__mp", "Sandbags", "Icons_buildings_building_west_german_sandbags", 21, 0.0, 0.0, 0.0, 60.0, 240.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::Sandbags),
    seed("grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/slit_trench_german_mp.rgd", "slit_trench_german_mp", "Trench", "Icons_buildings_building_german_slit_trench", 22, 0.0, 0.0, 0.0, 60.0, 600.0, &["advanced_defensive_fortifications", "defensive_fortifications", "heavy_fortifications", "trench"], C::SlitTrench),
    seed("assault_grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/bunker/bunker_mp.rgd", "bunker_mp", "Bunker", "Icons_buildings_building_german_bunker", 11, 150.0, 0.0, 0.0, 60.0, 480.0, &[], C::Bunker),
    seed("assault_grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence_cmd__construction__mp.rgd", "barbed_wire_fence_cmd__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 20.0, 110.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::BarbedWire),
    seed("assault_grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("assault_grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/german_sandbag_fence_cmd__construction__mp.rgd", "german_sandbag_fence_cmd__construction__mp", "Sandbags", "Icons_buildings_building_west_german_sandbags", 21, 0.0, 0.0, 0.0, 60.0, 240.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::Sandbags),
    seed("assault_grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/slit_trench_german_mp.rgd", "slit_trench_german_mp", "Trench", "Icons_buildings_building_german_slit_trench", 24, 0.0, 0.0, 0.0, 60.0, 600.0, &["advanced_defensive_fortifications", "defensive_fortifications", "heavy_fortifications", "trench"], C::SlitTrench),
    seed("ostruppen_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/bunker/bunker_mp.rgd", "bunker_mp", "Bunker", "Icons_buildings_building_german_bunker", 11, 150.0, 0.0, 0.0, 60.0, 480.0, &[], C::Bunker),
    seed("ostruppen_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence_cmd__construction__mp.rgd", "barbed_wire_fence_cmd__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 20.0, 110.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::BarbedWire),
    seed("ostruppen_squad_mp", Faction::Wehrmacht, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("ostruppen_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/german_sandbag_fence_cmd__construction__mp.rgd", "german_sandbag_fence_cmd__construction__mp", "Sandbags", "Icons_buildings_building_west_german_sandbags", 21, 0.0, 0.0, 0.0, 60.0, 240.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::Sandbags),
    seed("ostruppen_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/slit_trench_german_mp.rgd", "slit_trench_german_mp", "Trench", "Icons_buildings_building_german_slit_trench", 22, 0.0, 0.0, 0.0, 60.0, 600.0, &["advanced_defensive_fortifications", "defensive_fortifications", "heavy_fortifications", "trench"], C::SlitTrench),
    seed("panzer_grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence_cmd__construction__mp.rgd", "barbed_wire_fence_cmd__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 20.0, 110.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::BarbedWire),
    seed("panzer_grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/german_sandbag_fence_cmd__construction__mp.rgd", "german_sandbag_fence_cmd__construction__mp", "Sandbags", "Icons_buildings_building_west_german_sandbags", 21, 0.0, 0.0, 0.0, 60.0, 240.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::Sandbags),
    seed("panzer_grenadier_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/slit_trench_german_mp.rgd", "slit_trench_german_mp", "Trench", "Icons_buildings_building_german_slit_trench", 22, 0.0, 0.0, 0.0, 60.0, 600.0, &["advanced_defensive_fortifications", "defensive_fortifications", "heavy_fortifications", "trench"], C::SlitTrench),
    seed("jaeger_officer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence_cmd__construction__mp.rgd", "barbed_wire_fence_cmd__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 20.0, 110.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::BarbedWire),
    seed("jaeger_officer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/german_sandbag_fence_cmd__construction__mp.rgd", "german_sandbag_fence_cmd__construction__mp", "Sandbags", "Icons_buildings_building_west_german_sandbags", 21, 0.0, 0.0, 0.0, 60.0, 240.0, &["advanced_defensive_fortifications", "defensive_fortifications", "trench"], C::Sandbags),
    seed("jaeger_officer_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/slit_trench_german_mp.rgd", "slit_trench_german_mp", "Trench", "Icons_buildings_building_german_slit_trench", 24, 0.0, 0.0, 0.0, 60.0, 600.0, &["advanced_defensive_fortifications", "defensive_fortifications", "heavy_fortifications", "trench"], C::SlitTrench),
    seed("stormtrooper_squad_mp", Faction::Wehrmacht, "attrib/ebps/races/german/buildings/defensive_structure/slit_trench_german_mp.rgd", "slit_trench_german_mp", "Trench", "Icons_buildings_building_german_slit_trench", 24, 0.0, 0.0, 0.0, 60.0, 600.0, &["advanced_defensive_fortifications", "defensive_fortifications", "heavy_fortifications", "trench"], C::SlitTrench),
    seed("volksgrenadier_squad_mp", Faction::Okw, "attrib/ebps/races/west_german/buildings/defensive_structures/wg_sandbag_fence__construction__mp.rgd", "wg_sandbag_fence__construction__mp", "Sandbags", "Icons_buildings_building_west_german_sandbags", 11, 0.0, 0.0, 0.0, 90.0, 240.0, &[], C::Sandbags),
    seed("volksgrenadier_squad_mp", Faction::Okw, "attrib/ebps/races/west_german/buildings/defensive_structures/barbed_wire_fence_volk__construction__mp.rgd", "barbed_wire_fence_volk__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 20.0, 110.0, &["heavy_fortifications"], C::BarbedWire),
    seed("volksgrenadier_squad_mp", Faction::Okw, "attrib/ebps/races/west_german/buildings/defensive_structures/bunker/bunker_westgerman_mp.rgd", "bunker_westgerman_mp", "Bunker", "Icons_buildings_building_german_bunker", 13, 150.0, 0.0, 0.0, 60.0, 480.0, &["heavy_fortifications"], C::Bunker),
    seed("volksgrenadier_squad_mp", Faction::Okw, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 21, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("conscript_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/sand_bag_soviet__construction__mp.rgd", "sand_bag_soviet__construction__mp", "Sandbag Fighting Position", "Icons_buildings_building_soviet_sandbags", 11, 0.0, 0.0, 0.0, 108.0, 240.0, &[], C::Sandbags),
    seed("conscript_squad_mp", Faction::Soviet, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 12, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("conscript_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/light_anti_vehicle_mines.rgd", "light_anti_vehicle_mines", "PMD-6M Light Anti-Vehicle Mines", "Icons_buildings_building_soviet_at_mine", 22, 0.0, 10.0, 0.0, 25.0, 20.0, &["light_anti_vehicle_mines"], C::LightAtMine),
    seed("penal_battalion_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/light_anti_vehicle_mines.rgd", "light_anti_vehicle_mines", "PMD-6M Light Anti-Vehicle Mines", "Icons_buildings_building_soviet_at_mine", 22, 0.0, 10.0, 0.0, 25.0, 20.0, &["light_anti_vehicle_mines"], C::LightAtMine),
    seed("partisans_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/soviet_mine_mp.rgd", "soviet_mine_mp", "TM-35 Mine", "Icons_abilities_ability_soviet_tm35_mines", 11, 0.0, 30.0, 0.0, 40.0, 20.0, &[], C::StandardMine),
    seed("partisans_squad_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence__construction__mp.rgd", "barbed_wire_fence__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 12.0, 110.0, &[], C::BarbedWire),
    seed("partisans_squad_mp", Faction::Soviet, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("partisans_rifle_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/soviet_mine_mp.rgd", "soviet_mine_mp", "TM-35 Mine", "Icons_abilities_ability_soviet_tm35_mines", 11, 0.0, 30.0, 0.0, 40.0, 20.0, &[], C::StandardMine),
    seed("partisans_rifle_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence__construction__mp.rgd", "barbed_wire_fence__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 12.0, 110.0, &[], C::BarbedWire),
    seed("partisans_rifle_mp", Faction::Soviet, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("partisans_smg_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/soviet_mine_mp.rgd", "soviet_mine_mp", "TM-35 Mine", "Icons_abilities_ability_soviet_tm35_mines", 11, 0.0, 30.0, 0.0, 40.0, 20.0, &[], C::StandardMine),
    seed("partisans_smg_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence__construction__mp.rgd", "barbed_wire_fence__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 12.0, 110.0, &[], C::BarbedWire),
    seed("partisans_smg_mp", Faction::Soviet, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("partisans_lmg_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/soviet_mine_mp.rgd", "soviet_mine_mp", "TM-35 Mine", "Icons_abilities_ability_soviet_tm35_mines", 11, 0.0, 30.0, 0.0, 40.0, 20.0, &[], C::StandardMine),
    seed("partisans_lmg_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/barbed_wire_fence__construction__mp.rgd", "barbed_wire_fence__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 12, 0.0, 0.0, 0.0, 12.0, 110.0, &[], C::BarbedWire),
    seed("partisans_lmg_mp", Faction::Soviet, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("guards_airbourne_mp", Faction::Soviet, "attrib/ebps/races/soviet/buildings/defensive_structures/soviet_rally_point_airbourne_mp.rgd", "soviet_rally_point_airbourne_mp", "Rally Point", "Icons_commander_rally_point", 11, 100.0, 0.0, 15.0, 90.0, 240.0, &["rally_point"], C::Other),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/german/buildings/defensive_structure/slit_trench_german_mp.rgd", "slit_trench_german_mp", "Trench", "Icons_buildings_building_german_slit_trench", 11, 0.0, 0.0, 0.0, 60.0, 600.0, &[], C::SlitTrench),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/defensive_structures/brit_sandbag_fence__construction__.rgd", "brit_sandbag_fence__construction__", "Sandbags", "Icons_buildings_building_west_german_sandbags", 12, 0.0, 0.0, 0.0, 68.0, 240.0, &[], C::Sandbags),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/defensive_structures/british_barbed_wire_fence_cmd__construction__mp.rgd", "british_barbed_wire_fence_cmd__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 13, 0.0, 0.0, 0.0, 20.0, 110.0, &["defensive_operations"], C::BarbedWire),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/defensive_structures/tommy_aef_mine_mp.rgd", "tommy_aef_mine_mp", "M5 Mine", "Icons_abilities_ability_aef_mine", 14, 0.0, 30.0, 0.0, 40.0, 20.0, &["defensive_operations"], C::StandardMine),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/defensive_structures/brit_forward_hq_commander_mp.rgd", "brit_forward_hq_commander_mp", "Forward Assembly", "Icons_buildings_building_british_forward_assembly", 23, 200.0, 0.0, 0.0, 150.0, 600.0, &["defensive_operations+structure:british_building_1_mp"], C::ForwardHq),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/emplacements/brit_3_inch_mortar_emplacement_commander_mp.rgd", "brit_3_inch_mortar_emplacement_commander_mp", "3-inch Mortar Emplacement", "Icons_buildings_building_british_mortar_pit", 24, 250.0, 0.0, 0.0, 90.0, 700.0, &["defensive_operations+structure:british_building_1_mp"], C::Other),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 31, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/emplacements/brit_bofors_40mm_autocannon_commander_mp.rgd", "brit_bofors_40mm_autocannon_commander_mp", "Bofors QF 40mm Emplacement", "Icons_buildings_building_british_bofors", 31, 280.0, 0.0, 30.0, 150.0, 1000.0, &["platoon_bofors_research_mp+defensive_operations+structure:british_building_1_mp"], C::FlakEmplacement),
    seed("tommy_squad_mp", Faction::British, "attrib/ebps/races/british/buildings/emplacements/brit_17_pounder_pit_commander_mp.rgd", "brit_17_pounder_pit_commander_mp", "QF 17-Pounder AT Gun Emplacement", "Icons_buildings_building_british_17_pounder", 32, 400.0, 0.0, 75.0, 190.0, 900.0, &["defensive_operations+structure:british_building_2_mp"], C::Other),
    seed("assault_engineer_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/aef_barbed_wire_fence__construction__mp.rgd", "aef_barbed_wire_fence__construction__mp", "Razor Wire", "Icons_buildings_building_barbwire", 11, 0.0, 0.0, 0.0, 24.0, 110.0, &[], C::BarbedWire),
    seed("assault_engineer_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/fighting_position/fighting_position_mp.rgd", "fighting_position_mp", "Fighting Position", "Icons_buildings_building_aef_fighting_position", 12, 125.0, 0.0, 0.0, 60.0, 400.0, &[], C::Bunker),
    seed("assault_engineer_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/aef_mine_mp.rgd", "aef_mine_mp", "M5 Mine", "Icons_abilities_ability_aef_mine", 13, 0.0, 30.0, 0.0, 40.0, 20.0, &[], C::StandardMine),
    seed("assault_engineer_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/observation_post/observation_post_munition_aef_mp.rgd", "observation_post_munition_aef_mp", "Munitions Cache", "Icons_buildings_building_soviet_munitions", 21, 250.0, 0.0, 0.0, 80.0, 500.0, &[], C::MunitionsCache),
    seed("assault_engineer_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/observation_post/observation_post_fuel_aef_mp.rgd", "observation_post_fuel_aef_mp", "Fuel Cache", "Icons_buildings_building_soviet_fuel", 22, 250.0, 0.0, 0.0, 80.0, 500.0, &[], C::FuelCache),
    seed("assault_engineer_squad_mp", Faction::UsForces, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 23, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("assault_engineer_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/pm/buildings/defensive_structures/aef_sandbagwall_cover_specialization__construction__.rgd", "aef_sandbagwall_cover_specialization__construction__", "Sandbag Wall", "Icons_buildings_building_soviet_sandbags", 24, 0.0, 0.0, 0.0, 90.0, 500.0, &["cover_specialization"], C::Sandbags),
    seed("pathfinder_squad_mp", Faction::UsForces, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 11, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("pathfinder_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/pm/buildings/defensive_structures/aef_sandbagwall_cover_specialization__construction__.rgd", "aef_sandbagwall_cover_specialization__construction__", "Sandbag Wall", "Icons_buildings_building_soviet_sandbags", 13, 0.0, 0.0, 0.0, 90.0, 500.0, &["cover_specialization"], C::Sandbags),
    seed("paratrooper_squad_mp", Faction::UsForces, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 11, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("paratrooper_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/pm/buildings/defensive_structures/aef_sandbagwall_cover_specialization__construction__.rgd", "aef_sandbagwall_cover_specialization__construction__", "Sandbag Wall", "Icons_buildings_building_soviet_sandbags", 13, 0.0, 0.0, 0.0, 90.0, 500.0, &["cover_specialization"], C::Sandbags),
    seed("riflemen_cavalry_squad_mp", Faction::UsForces, "attrib/ebps/races/west_german/buildings/defensive_structures/wg_sandbag_fence__construction__mp.rgd", "wg_sandbag_fence__construction__mp", "Sandbags", "Icons_buildings_building_west_german_sandbags", 0, 0.0, 0.0, 0.0, 90.0, 240.0, &["riflemen_defensive_buildings"], C::Sandbags),
    seed("riflemen_cavalry_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/aef_mine_riflemen_mp.rgd", "aef_mine_riflemen_mp", "M5 Mine", "Icons_abilities_ability_aef_mine", 11, 0.0, 30.0, 0.0, 40.0, 20.0, &["riflemen_defensive_buildings"], C::StandardMine),
    seed("riflemen_cavalry_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/buildings/defensive_structures/fighting_position/fighting_position_riflemen_mp.rgd", "fighting_position_riflemen_mp", "Fighting Position", "Icons_buildings_building_aef_fighting_position", 13, 125.0, 0.0, 0.0, 60.0, 400.0, &["riflemen_defensive_buildings"], C::Bunker),
    seed("riflemen_cavalry_squad_mp", Faction::UsForces, "attrib/ebps/gameplay/buildable_campfire_mp.rgd", "buildable_campfire_mp", "Fire Pit", "Icons_commands_icon_command_build_fire", 14, 50.0, 0.0, 0.0, 5.0, 70.0, &["allow_building_campfires"], C::Other),
    seed("riflemen_cavalry_squad_mp", Faction::UsForces, "attrib/ebps/races/aef/pm/buildings/defensive_structures/aef_sandbagwall_cover_specialization.rgd", "aef_sandbagwall_cover_specialization", "Sandbags", "Icons_buildings_building_soviet_sandbags", 23, 0.0, 0.0, 0.0, 90.0, 500.0, &["cover_specialization"], C::Sandbags),
            ])
        })
        .clone()
}

/// The construction table read live from the archive: each embedded row's blueprint gives its
/// price, time, hit points, name and icon. Rows whose blueprint is missing keep the embedded
/// values.
pub fn load_retail_constructions_from_vfs(vfs: &Vfs, ucs: &UcsTable) -> RetailConstructionTable {
    let rows = offline_retail_constructions()
        .iter()
        .map(|row| {
            let mut row = row.clone();
            let Some(rgd) = vfs
                .read(&row.rgd_path)
                .ok()
                .and_then(|b| RgdFile::parse(&b).ok())
            else {
                return row;
            };
            let num = |path: &[&str]| rgd.root.get_path(path).and_then(|v| v.as_f32());
            let cost = ["cost_ext", "time_cost", "cost"];
            if let Some(v) = num(&[cost[0], cost[1], cost[2], "manpower"]) {
                row.spec.cost_mp = v;
            }
            if let Some(v) = num(&[cost[0], cost[1], cost[2], "munition"]) {
                row.spec.cost_mun = v;
            }
            if let Some(v) = num(&[cost[0], cost[1], cost[2], "fuel"]) {
                row.spec.cost_fuel = v;
            }
            if let Some(v) = num(&["cost_ext", "time_cost", "time_seconds"]) {
                row.spec.build_secs = v;
            }
            if let Some(v) = num(&["health_ext", "hitpoints"]) {
                row.hitpoints = v;
            }
            if let Some(icon) = rgd
                .root
                .get_path(&["ui_ext", "icon_name"])
                .and_then(|v| match v {
                    poz2_rgd::RgdValue::String(s) => Some(s.clone()),
                    _ => None,
                })
                .filter(|s| !s.is_empty())
            {
                row.spec.icon_name = icon;
            }
            if let Some(name) = rgd
                .root
                .get_path(&["ui_ext", "screen_name"])
                .and_then(|v| crate::stats::resolve_ucs_val(ucs, v))
                .filter(|s| !s.is_empty())
            {
                row.spec.display_name = name;
            }
            row
        })
        .collect();
    Arc::new(rows)
}

/// A placed retail construction's own state (beside its [`FieldDefense`]).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PlacedRetailConstruction {
    pub ebp: String,
    pub category: ConstructionCategory,
    pub runtime: ConstructionRuntime,
    /// Tick a mine arms at, once laid.
    pub armed_at: Option<u64>,
    /// Flak: seconds until the next burst.
    pub fire_cd: f32,
    /// `(manpower, munitions, fuel)` paid when placed: a cancel refunds exactly this.
    pub paid: (f32, f32, f32),
}

impl SimWorld {
    /// The retail construction rows `squad_id`'s menu lists.
    fn retail_rows_for(&self, squad_id: SquadId) -> Vec<RetailConstructionRow> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        let Some(p) = self.players.get(sq.owner as usize) else {
            return Vec::new();
        };
        let table = &self.stats.retail_constructions;
        let own: Vec<_> = table
            .iter()
            .filter(|r| r.builder_sbps == sq.retail_squad)
            .cloned()
            .collect();
        if !own.is_empty() {
            return own;
        }
        if sq.role != SquadRole::Pioneer {
            return Vec::new();
        }
        // An engineer spawned without a retail squad builds its army's builder menu.
        let builder = retail_builder_sbps(p.faction);
        table
            .iter()
            .filter(|r| r.builder_sbps == builder)
            .cloned()
            .collect()
    }

    /// Whether `player_id` owns the retail upgrade or structure `name` (one
    /// [`RetailConstructionSpec::req_upgrades`] term).
    pub fn has_retail_requirement(&self, player_id: PlayerId, name: &str) -> bool {
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        if let Some(structure) = name.strip_prefix("structure:") {
            return match structure {
                "british_building_1_mp" => p.unlocked_platoon_post,
                "british_building_2_mp" => p.unlocked_company_post,
                _ => false,
            };
        }
        // `platoon_bofors_research_building_mp` at the Platoon Command Post grants the player
        // upgrade the Bofors asks for (M69: no name matched, so the retail row never opened).
        if name == "platoon_bofors_research_mp" {
            return p
                .building_techs
                .contains(&crate::BuildingTech::BritishBoforsRequisition);
        }
        crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
            .iter()
            .any(|row| {
                row.upgrade == name
                    && (p.doctrine_unlocks.contains(row.rgd_path)
                        || self.commander_card_upgrade_granted(player_id, row))
            })
            || p.faction_techs.iter().any(|t| t.retail_blueprint() == name)
            || p.building_techs
                .iter()
                .any(|t| t.retail_blueprint() == name)
    }

    /// Milestone 54b (BUG-095): whether the locked-in commander's card `row`, one that casts
    /// an ability of its own, has granted its `commander_ability_bag.upgrade`. Retail applies
    /// a card's upgrade once the player reaches the upgrade's CP gate, whether the card is a
    /// passive (recorded in `doctrine_unlocks` when bought) or casts an ability: Festung
    /// Support, Joint Operations and Urban Assault's Forward Supply Station grants
    /// `forward_repair_station` at 5 CP, one of the two upgrades the Reinforced Repair Bunker
    /// accepts.
    pub fn commander_card_upgrade_granted(
        &self,
        player_id: PlayerId,
        row: &crate::doctrine::DoctrineAbility,
    ) -> bool {
        if row.upgrade.is_empty() || row.is_passive() {
            return false;
        }
        let Some(p) = self.players.get(player_id as usize) else {
            return false;
        };
        let Some(commander) = self.active_retail_commander(player_id) else {
            return false;
        };
        if !commander
            .doctrine()
            .iter()
            .any(|r| r.rgd_path == row.rgd_path)
        {
            return false;
        }
        let cp = self
            .stats
            .doctrine_ability(row.rgd_path)
            .map_or(row.cp, |spec| spec.cp_required);
        p.command_points >= cp
    }

    /// Whether `player_id` meets a spec's requirements (any entry; `a+b` needs both).
    pub fn retail_construction_unlocked(
        &self,
        player_id: PlayerId,
        spec: &RetailConstructionSpec,
    ) -> bool {
        spec.req_upgrades.is_empty()
            || spec.req_upgrades.iter().any(|entry| {
                entry
                    .split('+')
                    .all(|term| self.has_retail_requirement(player_id, term))
            })
    }

    /// `(manpower, munitions, fuel, seconds)` of a spec for `player_id`, with the retail
    /// bulletin cost and `cost_ticks` modifiers on its blueprint.
    pub fn retail_construction_terms(
        &self,
        player_id: PlayerId,
        spec: &RetailConstructionSpec,
    ) -> (f32, f32, f32, f32) {
        let mult = |stat| self.bulletin_target_mult(player_id, &spec.ebp, stat);
        (
            spec.cost_mp * mult(BulletinStat::CostManpower),
            spec.cost_mun * mult(BulletinStat::CostMunition),
            spec.cost_fuel * mult(BulletinStat::CostFuel),
            spec.build_secs * mult(BulletinStat::BuildTime),
        )
    }

    /// Every construction `squad_id`'s retail menu offers, in menu order, priced for its owner.
    pub fn squad_retail_constructions(&self, squad_id: SquadId) -> Vec<RetailConstructionView> {
        let Some(owner) = self.squads.get(&squad_id).map(|s| s.owner) else {
            return Vec::new();
        };
        let Some(res) = self
            .players
            .get(owner as usize)
            .map(|p| p.resources.clone())
        else {
            return Vec::new();
        };
        let mut rows = self.retail_rows_for(squad_id);
        rows.sort_by_key(|r| r.spec.ui_pos_raw);
        rows.into_iter()
            .map(|row| {
                let (mp, mun, fuel, secs) = self.retail_construction_terms(owner, &row.spec);
                RetailConstructionView {
                    unlocked: self.retail_construction_unlocked(owner, &row.spec),
                    simulated: construction_runtime(&row.spec.ebp)
                        != ConstructionRuntime::Unsimulated,
                    affordable: res.manpower >= mp && res.munitions >= mun && res.fuel >= fuel,
                    builder_sbps: row.builder_sbps,
                    spec: row.spec,
                    cost_mp: mp,
                    cost_mun: mun,
                    cost_fuel: fuel,
                    build_secs: secs,
                }
            })
            .collect()
    }

    /// The retail construction behind field defense `defense_id`, when it was placed by
    /// `SimCommand::BuildRetailConstruction`.
    pub fn retail_construction(&self, defense_id: u32) -> Option<&PlacedRetailConstruction> {
        self.retail_placed.get(&defense_id)
    }

    /// PT-07: whether defense `defense_id` is an anti-aircraft gun in its pit (the OKW Flak
    /// Emplacement, the British Bofors). Its [`FieldDefense::kind`] is the generic
    /// [`FieldDefenseKind::Bunker`] of every emplacement, so whoever draws or names it has to
    /// ask here before it takes it for a concrete bunker.
    pub fn is_flak_emplacement(&self, defense_id: u32) -> bool {
        self.retail_construction(defense_id)
            .is_some_and(|p| p.runtime == ConstructionRuntime::Flak)
    }

    /// `SimCommand::BuildRetailConstruction`: pay, plant and send the engineers to build.
    pub(crate) fn order_build_retail_construction(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        ebp: &str,
        x: f32,
        z: f32,
        yaw: f32,
    ) -> Option<u32> {
        let (sx, sz) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && s.models > 0 && !s.retreating)
            .map(|s| (s.x, s.z))?;
        let row = self
            .retail_rows_for(squad_id)
            .into_iter()
            .find(|r| r.spec.ebp == ebp)?;
        let runtime = construction_runtime(ebp);
        let kind = runtime.field_kind()?;
        if !self.retail_construction_unlocked(player_id, &row.spec) {
            self.push_ticker(x, z, "REQUIRES COMMANDER UPGRADE", TickerKind::Bounce);
            return None;
        }
        let (faction, team) = self
            .players
            .get(player_id as usize)
            .map(|p| (p.faction, p.team))?;
        // BUG-245 (M66), BUG-281 (M69): the blueprint's retail territory flags.
        if let Some(block) = self.field_defense_territory_block(player_id, kind, x, z) {
            self.push_ticker(x, z, block.text(), TickerKind::Bounce);
            return None;
        }
        let mut point_index = None;
        let (mut x, mut z, mut yaw) = (x, z, yaw);
        if kind.is_resource_cache() {
            match self.cache_site(team, x, z) {
                Ok(i) => {
                    point_index = Some(i);
                    x = self.points[i].x;
                    z = self.points[i].z;
                    yaw = 0.0;
                }
                Err(block) => {
                    self.push_ticker(x, z, block.ticker_text(), TickerKind::Bounce);
                    return None;
                }
            }
        }
        let (mp, mun, fuel, secs) = self.retail_construction_terms(player_id, &row.spec);
        let paid_nothing = mp + mun + fuel <= 0.0;
        {
            let r = &self.players[player_id as usize].resources;
            if r.manpower < mp || r.munitions < mun || r.fuel < fuel {
                self.note_resource_denied(player_id, mp, mun, fuel, 0);
                return None;
            }
            let r = &mut self.players[player_id as usize].resources;
            r.manpower -= mp;
            r.munitions -= mun;
            r.fuel -= fuel;
        }
        let max_hp = if row.hitpoints > 0.0 {
            row.hitpoints
        } else {
            kind.max_hp()
        };
        let bunker_upgrade = match runtime {
            ConstructionRuntime::Bunker { mg: true, .. } => BunkerUpgrade::Mg,
            _ => BunkerUpgrade::None,
        };
        let id = self.next_defense_id;
        self.next_defense_id += 1;
        self.field_defenses.push(FieldDefense {
            id,
            owner: player_id,
            team,
            faction,
            kind,
            x,
            z,
            yaw,
            hp: if paid_nothing {
                crate::construction::defense_blueprints::initial_defense_hp(kind, max_hp)
            } else {
                max_hp * 0.20
            },
            max_hp,
            build_progress: 0.0,
            build_time_secs: secs.max(0.05),
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade,
            point_index,
            squares_built: 0,
            squares_target: if kind == FieldDefenseKind::SMineField {
                SMINE_FIELD_SQUARES
            } else {
                0
            },
            square_mines: Vec::new(),
        });
        self.retail_placed.insert(
            id,
            PlacedRetailConstruction {
                ebp: ebp.to_string(),
                category: row.spec.category,
                runtime,
                armed_at: None,
                fire_cd: 0.0,
                paid: (mp, mun, fuel),
            },
        );
        self.release_garrison_for_order(player_id, squad_id);
        let close = dist_sq(sx, sz, x, z) <= 7.5 * 7.5;
        let path = if close {
            Vec::new()
        } else {
            let agent = self.squads.get(&squad_id).map(|s| s.nav_agent())?;
            self.nav.find_path_for(sx, sz, x, z, agent)
        };
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::ConstructDefense(id);
            sq.capturing_point = None;
            if close {
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
            } else {
                sq.waypoints = if path.is_empty() { vec![(x, z)] } else { path };
                sq.target_pos = sq.waypoints.first().copied();
            }
        }
        Some(id)
    }

    /// A retail mine laid whole by an ability (the 251's Riegel 43, the M20's M6): it stands
    /// finished at once and arms [`RETAIL_MINE_ARM_SECS`] later. `None` when `ebp` is not a
    /// retail mine.
    pub(crate) fn lay_ability_retail_mine(
        &mut self,
        owner: PlayerId,
        ebp: &str,
        at: (f32, f32),
    ) -> Option<u32> {
        let runtime = construction_runtime(ebp);
        if !matches!(runtime, ConstructionRuntime::Mine(_)) {
            return None;
        }
        let kind = runtime.field_kind()?;
        let (faction, team) = self
            .players
            .get(owner as usize)
            .map(|p| (p.faction, p.team))?;
        let id = self.next_defense_id;
        self.next_defense_id += 1;
        self.field_defenses.push(FieldDefense {
            id,
            owner,
            team,
            faction,
            kind,
            x: at.0,
            z: at.1,
            yaw: 0.0,
            hp: ABILITY_MINE_HP,
            max_hp: ABILITY_MINE_HP,
            build_progress: 1.0,
            build_time_secs: kind.build_secs(),
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
        self.retail_placed.insert(
            id,
            PlacedRetailConstruction {
                ebp: ebp.to_string(),
                category: ConstructionCategory::HeavyAtMine,
                runtime,
                armed_at: None,
                fire_cd: 0.0,
                paid: (0.0, 0.0, 0.0),
            },
        );
        Some(id)
    }

    /// Whether field defense `id` is a retail mine with its own trigger.
    pub(crate) fn is_retail_mine(&self, id: u32) -> bool {
        self.retail_placed
            .get(&id)
            .is_some_and(|p| matches!(p.runtime, ConstructionRuntime::Mine(_)))
    }

    /// Complete forward HQs and reinforcing bunkers: `(team, x, z, radius²)`.
    pub(crate) fn retail_reinforce_anchors(&self) -> Vec<(TeamId, f32, f32, f32)> {
        self.field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0 && d.build_progress >= 0.999)
            .filter_map(|d| {
                // BUG-277 (M69): the Command Post reinforces, the Medic Station does not. It
                // goes on when its ground is cut off or lost (issue #96): retail asks for
                // supplied ground to buy `bunker_command_mp` (`required_in_territory`), and
                // `bunker_mp` `spawner_ext` has no `reinforce_requirements`.
                if d.kind == FieldDefenseKind::Bunker
                    && d.bunker_upgrade.has(BunkerUpgrade::Command)
                {
                    let r = crate::base::bunker_upgrades::COMMAND_BUNKER_REINFORCE_M;
                    return Some((d.team, d.x, d.z, r * r));
                }
                let reach = match self.retail_placed.get(&d.id)?.runtime {
                    ConstructionRuntime::ForwardHq { reinforce_m } => reinforce_m,
                    ConstructionRuntime::Bunker { reinforce_m, .. } if reinforce_m > 0.0 => {
                        reinforce_m
                    }
                    _ if self.retail_placed.get(&d.id)?.ebp
                        == crate::commanders::commander_cards::FORWARD_STATION =>
                    {
                        crate::commanders::commander_cards::STATION_REACH_M
                    }
                    _ => return None,
                };
                Some((d.team, d.x, d.z, reach * reach))
            })
            .collect()
    }

    /// Repair pioneers (repair bunkers and stations) and medics (forward HQs) these
    /// constructions keep: `(defense id, kind)`.
    pub(crate) fn retail_attendant_sources(&self) -> Vec<(u32, crate::attendants::AttendantKind)> {
        use crate::attendants::AttendantKind;
        self.field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.hp > 0.0 && d.build_progress >= 0.999)
            .filter_map(|d| match self.retail_placed.get(&d.id)?.runtime {
                ConstructionRuntime::Repair => Some((d.id, AttendantKind::RepairPioneer)),
                // BUG-228 (M66): a British Forward Assembly keeps medics only once its
                // medical station is researched.
                ConstructionRuntime::ForwardHq { .. }
                    if crate::base::forward_assembly::is_forward_assembly_ebp(&self.retail_placed.get(&d.id)?.ebp) =>
                {
                    if self.m72_assembly_repairs(d.id) {
                        return Some((d.id, AttendantKind::RepairPioneer));
                    }
                    self.forward_assembly_has(
                        d.id,
                        crate::base::forward_assembly::ForwardAssemblyUpgrade::MedicStation,
                    )
                    .then_some((d.id, AttendantKind::Medic))
                }
                ConstructionRuntime::ForwardHq { .. } => Some((d.id, AttendantKind::Medic)),
                // The rally point's `repair_station_ext` medics (Milestone 42).
                _ if self.is_rally_point(d.id) => Some((d.id, AttendantKind::Medic)),
                _ => None,
            })
            .collect()
    }

    /// Arm laid retail mines, set off armed ones, and fire flak emplacements.
    pub(crate) fn step_retail_constructions(&mut self) {
        if self.retail_placed.is_empty() {
            return;
        }
        let gone: Vec<u32> = self
            .retail_placed
            .keys()
            .copied()
            .filter(|id| {
                !self
                    .field_defenses
                    .iter()
                    .any(|d| d.id == *id && !d.destroyed)
            })
            .collect();
        for id in gone {
            self.retail_placed.remove(&id);
        }
        let arm_ticks = (RETAIL_MINE_ARM_SECS * SIM_TICK_HZ as f32).round() as u64;
        let tick = self.tick;
        for d in &self.field_defenses {
            if d.build_progress < 0.999 || d.destroyed {
                continue;
            }
            if let Some(p) = self.retail_placed.get_mut(&d.id)
                && matches!(p.runtime, ConstructionRuntime::Mine(_))
                && p.armed_at.is_none()
            {
                p.armed_at = Some(tick + arm_ticks);
            }
        }
        self.trigger_retail_mines();
        self.fire_retail_flak();
    }

    /// Whether `sq` sets off a mine that `trigger` arms against.
    fn retail_mine_trips(trigger: MineTrigger, sq: &Squad) -> bool {
        let light = matches!(sq.role, SquadRole::ScoutVehicle | SquadRole::Halftrack)
            || RetailUnitIdentity::by_sbps(&sq.retail_squad)
                .is_some_and(|u| u.unit_types.contains(&"light_vehicle"));
        match trigger {
            MineTrigger::Infantry => sq.role.is_infantry(),
            MineTrigger::Vehicles => sq.role.is_vehicle(),
            MineTrigger::InfantryAndLightVehicles => {
                sq.role.is_infantry() || (sq.role.is_vehicle() && light)
            }
        }
    }

    fn trigger_retail_mines(&mut self) {
        let tick = self.tick;
        let hits: Vec<(u32, SquadId)> = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.build_progress >= 0.999)
            .filter_map(|d| {
                let placed = self.retail_placed.get(&d.id)?;
                let ConstructionRuntime::Mine(profile) = placed.runtime else {
                    return None;
                };
                if placed.armed_at.is_none_or(|t| tick < t) {
                    return None;
                }
                let r2 = RETAIL_MINE_TRIGGER_M * RETAIL_MINE_TRIGGER_M;
                self.squads
                    .values()
                    .filter(|s| {
                        s.team != d.team
                            && s.models > 0
                            && s.boarded_in.is_none()
                            && s.garrisoned_in.is_none()
                            && dist_sq(s.x, s.z, d.x, d.z) <= r2
                            && Self::retail_mine_trips(profile.trigger, s)
                    })
                    .min_by(|a, b| {
                        dist_sq(a.x, a.z, d.x, d.z).total_cmp(&dist_sq(b.x, b.z, d.x, d.z))
                    })
                    .map(|s| (d.id, s.id))
            })
            .collect();
        for (did, victim) in hits {
            self.detonate_retail_mine(did, victim);
        }
    }

    fn detonate_retail_mine(&mut self, defense_id: u32, victim: SquadId) {
        let Some(ConstructionRuntime::Mine(profile)) =
            self.retail_placed.get(&defense_id).map(|p| p.runtime)
        else {
            return;
        };
        let ebp = self
            .retail_placed
            .get(&defense_id)
            .map(|p| p.ebp.as_str())
            .unwrap_or_default();
        let display = self
            .stats
            .retail_constructions
            .iter()
            .find(|r| r.spec.ebp == ebp)
            .map(|r| r.spec.display_name.clone())
            .or_else(|| ability_mine_display_name(ebp).map(str::to_string))
            .unwrap_or_else(|| "Mine".to_string());
        let Some((x, z, owner)) = self
            .field_defenses
            .iter_mut()
            .find(|d| d.id == defense_id && !d.destroyed)
            .map(|d| {
                d.destroyed = true;
                d.hp = 0.0;
                (d.x, d.z, d.owner)
            })
        else {
            return;
        };
        self.retail_placed.remove(&defense_id);
        let source = DamageSource::labeled(owner, display.clone(), SquadRole::Pioneer, false);
        let hits: Vec<(SquadId, bool)> = self
            .squads
            .values()
            .filter(|s| s.models > 0 && s.boarded_in.is_none())
            .filter(|s| {
                let reach = if s.id == victim {
                    profile.blast_radius
                } else {
                    profile.full_damage_m
                };
                dist_sq(s.x, s.z, x, z) <= reach * reach
            })
            .map(|s| (s.id, s.role.is_vehicle()))
            .collect();
        let mut dead = Vec::new();
        let mut crits: Vec<(f32, f32, &'static str)> = Vec::new();
        for (sid, vehicle) in hits {
            if vehicle {
                // Only the vehicle that set it off is struck; light AT mines spare the rest.
                if sid != victim || profile.vehicle_damage <= 0.0 {
                    continue;
                }
                if self.hurt_and_record(sid, profile.vehicle_damage, &source) {
                    dead.push(sid);
                }
                if let Some(sq) = self.squads.get_mut(&sid) {
                    match profile.vehicle_critical {
                        MineVehicleCritical::None => {}
                        MineVehicleCritical::Debuff(secs) => {
                            let ticks = (secs * SIM_TICK_HZ as f32).round() as u32;
                            sq.engine_damaged_ticks = sq.engine_damaged_ticks.max(ticks);
                            crits.push((sq.x, sq.z, "ENGINE DEBUFFED!"));
                        }
                        MineVehicleCritical::EngineDamage => {
                            let ticks = (crate::TELLER_MINE_ENGINE_SNARE_SECS * SIM_TICK_HZ as f32)
                                .round() as u32;
                            sq.engine_damaged_ticks = sq.engine_damaged_ticks.max(ticks);
                            sq.engine_damaged = true;
                            crits.push((sq.x, sq.z, "ENGINE DAMAGED!"));
                        }
                        MineVehicleCritical::EngineDestroyed => {
                            // `vehicle_lose_treads_or_wheels`: immobile until fully repaired.
                            sq.engine_destroyed = true;
                            sq.cur_speed = 0.0;
                            crits.push((sq.x, sq.z, MINE_TREADS_DESTROYED_TICKER));
                        }
                    }
                }
            } else if profile.infantry_damage > 0.0 {
                let frac = (profile.full_damage_m / profile.blast_radius).clamp(0.05, 1.0);
                let aoe = stats::AoeProfile {
                    near_frac: frac * 0.34,
                    mid_frac: frac * 0.67,
                    far_frac: frac,
                    mid_mult: 1.0,
                    far_mult: 1.0,
                    max_members: -1,
                    near_mult: 1.0,
                };
                if self.blast_and_record(
                    sid,
                    x,
                    z,
                    profile.blast_radius,
                    profile.infantry_damage,
                    &aoe,
                    &source,
                ) {
                    dead.push(sid);
                }
            }
        }
        self.cleanup_dead_squads(dead);
        for (cx, cz, text) in crits {
            self.push_ticker(cx, cz, text, TickerKind::Critical);
        }
        let boom = ExplosionEvent {
            x,
            z,
            radius: profile.blast_radius.min(4.5),
            remaining_secs: 0.7,
        };
        self.explosions.push(boom);
        self.last_explosions.push(boom);
        self.push_ticker(
            x,
            z,
            format!("{} DETONATED!", display.to_uppercase()),
            TickerKind::Critical,
        );
    }

    fn fire_retail_flak(&mut self) {
        let flak: Vec<u32> = self
            .retail_placed
            .iter()
            .filter(|(_, p)| p.runtime == ConstructionRuntime::Flak)
            .map(|(id, _)| *id)
            .collect();
        for id in flak {
            let Some((team, owner, x, z)) = self
                .field_defenses
                .iter()
                .find(|d| d.id == id && !d.destroyed && d.build_progress >= 0.999)
                .map(|d| (d.team, d.owner, d.x, d.z))
            else {
                continue;
            };
            let Some(p) = self.retail_placed.get_mut(&id) else {
                continue;
            };
            p.fire_cd = (p.fire_cd - SIM_DT).max(0.0);
            if p.fire_cd > 0.0 {
                continue;
            }
            let Some((tid, tx, tz, _)) =
                self.nearest_enemy(team, x, z, FLAK_EMPLACEMENT_RANGE_M, 0.0, false, true)
            else {
                continue;
            };
            if let Some(p) = self.retail_placed.get_mut(&id) {
                p.fire_cd = FLAK_EMPLACEMENT_BURST_SECS + FLAK_EMPLACEMENT_COOLDOWN_SECS;
            }
            // One burst: 2.25 s at 3 rounds/s, each round its own shell (Milestone 69,
            // BUG-279: the whole burst used to land on one soldier, always on target).
            let rounds =
                (FLAK_EMPLACEMENT_BURST_SECS * FLAK_EMPLACEMENT_RATE_OF_FIRE).round() as u32;
            let source =
                DamageSource::labeled(owner, "Flak Emplacement", SquadRole::MachineGun, false);
            let (hit, pen_ok) = self.fire_structure_gun(
                &crate::combat::structure_guns::flak_emplacement_gun(),
                rounds,
                (x, z),
                tid,
                &source,
            );
            self.last_shots.push(ShotEvent {
                shooter_id: None,
                hardpoint: Some(1),
                from: (x, z),
                to: (tx, tz),
                team,
                is_cannon: false,
                hit,
                penetrated: pen_ok,
                is_sniper: false,
                sniper_kill: false,
                weapon_stem: crate::combat::weapon_stem::WeaponStem::EMPTY,
            });
        }
    }
}
