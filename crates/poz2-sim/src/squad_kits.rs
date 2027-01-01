//! Milestone 23 wave 1: the retail command card of every playable multiplayer squad.
//!
//! A [`RetailSquadKit`] lists the player-visible abilities and squad upgrades one `sbps`
//! carries in the installed game's `AttribArchive.sga`: `squad_ability_ext`,
//! `squad_upgrade_ext` and the `ability_ext` / `upgrade_ext` of every `squad_loadout_ext`
//! entity, read with the extraction rules of the Stage 1 audit
//! (`crates/poz2-cli/src/squad_kit_audit.rs`):
//!
//! - an ability or upgrade is visible when it has a `ui_info` icon and a UCS screen name
//!   (nameless passives stay when they are camouflage or ambush);
//! - single-player and Theater of War rows are dropped;
//! - every visible row is kept, including variants that share one command-card button
//!   (a Vet 1 Molotov, a two-gun rebuy); [`RetailSquadKit::buttons`] folds those variants
//!   into one button per archetype and `ui_position`.
//!
//! [`crate::ArmyStatsDb::load_from_vfs`] reads the kits live from the archive; without a game
//! install the sim falls back to the compact table in `retail_squad_kits.json` (mechanical
//! numbers, identifiers and button labels only), generated from the same archive by the
//! ignored test `abilities::squad_kit_tests::regenerate_offline_kit_table`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use poz2_rgd::{KeyDictionary, RgdFile, UcsTable};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::protocol::{Faction, SquadRole};
use crate::requirements::Requirement;
use crate::visibility::sight_files::{CARD_DETECTION, SquadSight, card_eyes, sight_orders};
use crate::visibility::squad_camouflage::{self, CamoRule, SquadCamouflage};
use crate::stats::ArmyStatsDb;

/// Schema tag of `retail_squad_kits.json`.
pub const OFFLINE_KIT_SCHEMA: &str = "opencoh2.retail-squad-kits.v1";

/// The compact offline table (see the module docs).
const OFFLINE_KITS_JSON: &str = include_str!("retail_squad_kits.json");

// ---------------------------------------------------------------------------------------
// Public kit types
// ---------------------------------------------------------------------------------------

/// What a retail ability does, folded into the effects the sim implements.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum AbilityArchetype {
    HoldFire,
    StanceToggle,
    VehicleSelfRepair,
    SpeedBurst,
    FireMode,
    BarrageHe,
    BarrageSmoke,
    BarrageIncendiary,
    BarrageWhitePhosphorus,
    BarrageFlare,
    BarrageDelayedFuse,
    BarrageRocket,
    BarrageCreeping,
    CounterBattery,
    GrenadeFrag,
    GrenadeBundle,
    GrenadeIncendiary,
    SmokeGrenade,
    RifleGrenade,
    AtGrenade,
    Satchel,
    DemolitionCharge,
    FieldDemolition,
    OfficerAura,
    SpecialRoundsAntiTank,
    SpecialRoundsAntiInfantry,
    SpottingMarkTarget,
    Heal,
    Camouflage,
    VehicleSmoke,
    Repair,
    MineLaying,
    Tripwire,
    Prioritize,
    Airburst,
    EquipWeapon,
    HqDeploy,
    Offmap,
    Ram,
    Propaganda,
    FlameAttack,
    #[default]
    Other,
}

impl AbilityArchetype {
    /// Every archetype, in declaration order.
    pub const ALL: [AbilityArchetype; 42] = [
        Self::HoldFire,
        Self::StanceToggle,
        Self::VehicleSelfRepair,
        Self::SpeedBurst,
        Self::FireMode,
        Self::BarrageHe,
        Self::BarrageSmoke,
        Self::BarrageIncendiary,
        Self::BarrageWhitePhosphorus,
        Self::BarrageFlare,
        Self::BarrageDelayedFuse,
        Self::BarrageRocket,
        Self::BarrageCreeping,
        Self::CounterBattery,
        Self::GrenadeFrag,
        Self::GrenadeBundle,
        Self::GrenadeIncendiary,
        Self::SmokeGrenade,
        Self::RifleGrenade,
        Self::AtGrenade,
        Self::Satchel,
        Self::DemolitionCharge,
        Self::FieldDemolition,
        Self::OfficerAura,
        Self::SpecialRoundsAntiTank,
        Self::SpecialRoundsAntiInfantry,
        Self::SpottingMarkTarget,
        Self::Heal,
        Self::Camouflage,
        Self::VehicleSmoke,
        Self::Repair,
        Self::MineLaying,
        Self::Tripwire,
        Self::Prioritize,
        Self::Airburst,
        Self::EquipWeapon,
        Self::HqDeploy,
        Self::Offmap,
        Self::Ram,
        Self::Propaganda,
        Self::FlameAttack,
        Self::Other,
    ];

    /// The Stage 1 audit's archetype key (`barrage_he`, `grenade_frag`, ...) plus the stem,
    /// folded into the sim's archetypes.
    pub fn from_audit(key: &str, stem: &str) -> Self {
        let s = stem.to_ascii_lowercase();
        // BUG-673: the Riflemen's and Panzerfusiliers' AT rifle grenades are filed with the
        // rifle grenades, but retail aims them at a vehicle like every other snare.
        if crate::stats::retail_at_snare(&s).is_some() {
            return Self::AtGrenade;
        }
        if s == crate::abilities::target_priority_toggles::HEAVY_HOLD_FIRE {
            return Self::HoldFire;
        }
        match key {
            "hold_fire" => Self::HoldFire,
            "stance_toggle" => Self::StanceToggle,
            "vehicle_self_repair" => Self::VehicleSelfRepair,
            "speed_burst" => Self::SpeedBurst,
            "fire_mode" => Self::FireMode,
            "barrage_he" | "barrage_victor_target" | "suppressive_barrage" => {
                if s.contains("delay") {
                    Self::BarrageDelayedFuse
                } else {
                    Self::BarrageHe
                }
            }
            "barrage_smoke" => Self::BarrageSmoke,
            "barrage_incendiary" => Self::BarrageIncendiary,
            "barrage_white_phosphorus" => Self::BarrageWhitePhosphorus,
            "barrage_flare" | "flare" => Self::BarrageFlare,
            "barrage_rocket" => Self::BarrageRocket,
            "barrage_creeping" => Self::BarrageCreeping,
            "barrage_counter_battery" => Self::CounterBattery,
            "barrage_airburst" => Self::Airburst,
            "barrage_propaganda" => Self::Propaganda,
            "grenade_frag" => Self::GrenadeFrag,
            "grenade_bundle" => Self::GrenadeBundle,
            "grenade_incendiary" => Self::GrenadeIncendiary,
            "smoke_grenade" => Self::SmokeGrenade,
            "rifle_grenade" => Self::RifleGrenade,
            "at_grenade" => Self::AtGrenade,
            "satchel_charge" => Self::Satchel,
            "demolition_charge" => Self::DemolitionCharge,
            "field_demolition" => Self::FieldDemolition,
            "officer_aura" => Self::OfficerAura,
            "special_rounds_anti_tank" => Self::SpecialRoundsAntiTank,
            "special_rounds_anti_infantry" => Self::SpecialRoundsAntiInfantry,
            "spotting_mark_target" => {
                if s.contains("button") {
                    Self::SpecialRoundsAntiTank
                } else {
                    Self::SpottingMarkTarget
                }
            }
            "heal" => Self::Heal,
            "camouflage" => Self::Camouflage,
            "vehicle_smoke" => Self::VehicleSmoke,
            "repair" => Self::Repair,
            "mine_laying" => Self::MineLaying,
            "tripwire_flare" => Self::Tripwire,
            "prioritize_vehicles" => Self::Prioritize,
            "equip_weapon" => Self::EquipWeapon,
            "hq_deploy" => Self::HqDeploy,
            "offmap_call_in" => Self::Offmap,
            "ram" => Self::Ram,
            "flame_attack" | "flame_burst" => Self::FlameAttack,
            _ => Self::Other,
        }
    }

    /// Indirect-fire barrages that walk shells onto a ground point one at a time.
    pub fn is_barrage(self) -> bool {
        matches!(
            self,
            Self::BarrageHe
                | Self::BarrageSmoke
                | Self::BarrageIncendiary
                | Self::BarrageWhitePhosphorus
                | Self::BarrageFlare
                | Self::BarrageDelayedFuse
                | Self::BarrageRocket
                | Self::BarrageCreeping
                | Self::Airburst
                | Self::Propaganda
        )
    }

    /// Hand-thrown or rifle-launched projectiles.
    pub fn is_grenade(self) -> bool {
        matches!(
            self,
            Self::GrenadeFrag
                | Self::GrenadeBundle
                | Self::GrenadeIncendiary
                | Self::SmokeGrenade
                | Self::RifleGrenade
                | Self::AtGrenade
                | Self::Satchel
        )
    }
}

/// How the player aims an ability.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum AbilityTargetMode {
    #[default]
    Instant,
    Toggle,
    GroundPoint,
    DirectionalLine,
    EnemyUnit,
    EnemyVehicle,
    FriendlyUnit,
    BuildingOrGround,
}

impl AbilityTargetMode {
    /// Instant and toggle abilities leave the squad's move or attack order alone; targeted
    /// ones replace it (the squad walks into range first).
    pub fn replaces_order(self) -> bool {
        !matches!(self, Self::Instant | Self::Toggle)
    }

    /// The click names an enemy unit.
    pub fn aims_at_enemy(self) -> bool {
        matches!(self, Self::EnemyUnit | Self::EnemyVehicle)
    }
}

/// What a retail squad upgrade fits.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
pub enum UpgradeArchetype {
    Lmg,
    AssaultWeapon,
    AtWeapon,
    Flamethrower,
    Minesweeper,
    Medkit,
    Camouflage,
    Optics,
    VehicleCommander,
    Pintle,
    VehicleArmor,
    SquadSize,
    #[default]
    Other,
}

impl UpgradeArchetype {
    /// The audit's `upgrade_*` key folded into the sim's upgrade archetypes.
    pub fn from_audit(key: &str) -> Self {
        match key {
            "upgrade_lmg" => Self::Lmg,
            "upgrade_assault_weapon" => Self::AssaultWeapon,
            "upgrade_at_weapon" => Self::AtWeapon,
            "upgrade_flamethrower" => Self::Flamethrower,
            "upgrade_minesweeper" => Self::Minesweeper,
            "upgrade_medkit" => Self::Medkit,
            "upgrade_camouflage" => Self::Camouflage,
            "upgrade_optics" => Self::Optics,
            "upgrade_vehicle_commander" => Self::VehicleCommander,
            "upgrade_pintle_mg" => Self::Pintle,
            "upgrade_vehicle_armor" => Self::VehicleArmor,
            "upgrade_squad_size" | "upgrade_veteran_leader" => Self::SquadSize,
            _ => Self::Other,
        }
    }

    /// Handheld weapons that fill weapon slots.
    pub fn is_slot_weapon(self) -> bool {
        matches!(
            self,
            Self::Lmg | Self::AssaultWeapon | Self::AtWeapon | Self::Flamethrower
        )
    }
}

fn one() -> f32 {
    1.0
}

fn is_one(v: &f32) -> bool {
    *v == 1.0
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_instant(v: &AbilityTargetMode) -> bool {
    *v == AbilityTargetMode::Instant
}

/// One player-visible retail ability of a squad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RetailAbilitySpec {
    /// `attrib/abilities/**/<stem>.rgd`.
    pub stem: String,
    /// UCS `ability_bag.ui_info.screen_name` (the button label).
    pub display_name: String,
    /// `ui_info.icon_name`, a `coh2ui.gfx` symbol.
    pub icon_name: String,
    /// `ability_bag.ui_position` (`row * 10 + column`); `u32::MAX` when unset.
    pub ui_pos_raw: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost_mp: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost_mun: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost_fuel: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub recharge_secs: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub range_min: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub range_max: f32,
    /// Veterancy rank the ability needs (`required_squad_veterancy`), `0` when none.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub vet_required: u8,
    /// The first gate token (see [`Self::gates`]), empty when the ability is always offered.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub req_upgrade: String,
    pub archetype: AbilityArchetype,
    #[serde(default, skip_serializing_if = "is_instant")]
    pub target_mode: AbilityTargetMode,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_passive: bool,
    /// Barrage shells (`artillery_attack` `num_salvo` times the burst), `0` for non-barrages.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub shells: u8,
    /// Seconds between two barrage shells: the barrage weapon's fire cycle
    /// (aim + wind-up + wind-down + cooldown + reload), or the action's explicit
    /// `time_range_between_shells`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub shell_interval_secs: f32,
    /// Blast radius of the ability's weapon (m).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub aoe_radius: f32,
    /// `weapon_bag.damage.max` of the ability's weapon.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub damage: f32,
    /// `area_effect/aoe_penetration/near` of the ability's weapon: what its blast gets
    /// through (Milestone 72, BUG-377).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blast_pen: f32,
    /// `ability_bag.duration_time` (s), `0` when instant.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub duration_secs: f32,
    /// Wind-up before the projectile leaves: `aim/ready_aim_time` + `fire/wind_up` (s).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub windup_secs: f32,
    /// `scatter/distance_scatter_max` of a barrage weapon (m).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub scatter: f32,
    /// `scatter/distance_scatter_ratio` of a barrage weapon: scatter grows by this many metres
    /// per metre of shot distance, up to [`Self::scatter`] (Milestone 26).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub scatter_ratio: f32,
    /// Every requirement token: `player:<upgrade>` (commander or tech), `squad:<upgrade>`,
    /// `slot:<slot item>`, `structure:<ebps>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<String>,
    /// Negated requirements (`player:<upgrade>` or `squad:<upgrade>`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden: Vec<String>,
    /// Gates whose retail requirement `reason` is `usage_and_display` (or `display`): until
    /// one is met the button is not on the card at all, rather than greyed out (Milestone
    /// 39). Plain `required_player_upgrade` / `required_squad_upgrade` requirements give
    /// `player:<u>` / `squad:<u>`; a hiding any-of list gives `any:<gate>|<gate>…`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub display_gates: Vec<String>,
    /// The whole `requirements` tree, as far as the sim can answer it: what locks the button.
    /// [`Self::gates`] is the same flattened, for the text and the art.
    #[serde(default, skip_serializing_if = "Requirement::is_empty")]
    pub requires: Requirement,
    /// The `heal_action`s of a repair ability and what each asks for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heals: Vec<HealStep>,
    /// When it keeps its squad camouflaged, if it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camo: Option<CamoRule>,
    /// Switches the extended sight of its squad on (`extended_sight_enable`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extends_sight: bool,
    /// What it leaves of the angle its squad sees through (`sight_cone_angle_modifier`).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub cone_mult: f32,
    /// `ability_bag.shared_timer`: using one ability of a timer puts every other ability of
    /// that timer on the same recharge. Empty when the ability recharges alone.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shared_timer: String,
    /// `ability_bag.shared_timer_player_wide`: the timer runs for all the player's squads,
    /// not only the one that used it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub shared_timer_player_wide: bool,
}

/// One `heal_action` of a repair ability: hit points a second, from each man of an engineer
/// squad or from the crew of a vehicle that mends itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct HealStep {
    /// `heal_action/amount`.
    pub hp: f32,
    /// Rank it needs (`required_squad_veterancy`).
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub vet: u8,
    /// Seconds out of combat it needs (`required_not` of an `in_combat_since`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub calm_secs: f32,
    /// The `delay`s it runs behind, together (s).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub after_secs: f32,
    /// The upgrades it needs.
    #[serde(default, skip_serializing_if = "Requirement::is_empty")]
    pub requires: Requirement,
}

/// Every `heal_action` under `value`, with what the actions around it ask for.
fn heal_steps(value: &Value, around: &HealStep, out: &mut Vec<HealStep>) {
    fn calm(value: &Value, negated: bool) -> f32 {
        match value {
            Value::Object(map) => {
                let kind = map.get("$REF").and_then(Value::as_str).map(ref_stem).unwrap_or_default();
                let since = map.get("in_combat_since").and_then(Value::as_f64).unwrap_or(0.0).max(0.0) as f32;
                let here = if negated && kind == "required_in_state" { since } else { 0.0 };
                let negated = negated != (kind == "required_not");
                map.values().map(|v| calm(v, negated)).fold(here, f32::max)
            }
            Value::Array(items) => items.iter().map(|v| calm(v, negated)).fold(0.0, f32::max),
            _ => 0.0,
        }
    }
    let map = match value {
        Value::Object(map) => map,
        Value::Array(items) => return items.iter().for_each(|v| heal_steps(v, around, out)),
        _ => return,
    };
    let mut step = around.clone();
    match map.get("$REF").and_then(Value::as_str).map(ref_stem).unwrap_or_default().as_str() {
        "heal_action" => {
            step.hp = num(value, "amount").unwrap_or(0.0) as f32;
            out.push(step);
            return;
        }
        "delay" => step.after_secs += num(value, "delay").unwrap_or(0.0).max(0.0) as f32,
        "requirement_action" => {
            if let Some(asked) = map.get("requirement_table") {
                let mut reqs = Requirements::default();
                walk_requirements(asked, false, &mut reqs);
                step.vet = step.vet.max(reqs.vet_required.unwrap_or(0.0).clamp(0.0, 255.0) as u8);
                step.calm_secs = step.calm_secs.max(calm(asked, false));
                let asked = Requirement::read(asked);
                if !asked.is_empty() {
                    step.requires.and(asked);
                }
            }
        }
        _ => {}
    }
    map.iter().filter(|(k, _)| *k != "requirement_table").for_each(|(_, v)| heal_steps(v, &step, out));
}

/// One player-visible retail squad upgrade.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RetailSquadUpgradeSpec {
    /// `attrib/upgrade/**/<stem>.rgd`.
    pub stem: String,
    pub display_name: String,
    pub icon_name: String,
    /// `upgrade_bag.ui_position`; `u32::MAX` when unset.
    pub ui_pos_raw: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost_mp: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost_mun: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cost_fuel: f32,
    /// `time_cost/time_seconds`: install time.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub time_secs: f32,
    /// Weapon slots it fills (`required_slot_item_size`), `0` when it fills none.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub slot_item_size: u8,
    /// Weapon slots the upgrade then holds (Milestone 63): `slot_item_bag.slot_size` of the
    /// items its `slot_item_add` actions hand out, less those its `slot_item_remove`
    /// actions take back. Not always [`Self::slot_item_size`]: a Thompson package needs two
    /// free slots and holds one, a flamethrower holds one.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub slots_taken: u8,
    /// Weapons the upgrade hands out: its added slot items that carry a real weapon, less
    /// the removed ones of the same weapon. `0` when it hands out none.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub weapons_granted: u8,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub vet_required: u8,
    /// How many squads of one player may have it at once (`global_max_limit`), `0` for any
    /// number. One squad fits it once, whatever its `local_max_limit`.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub player_limit: u8,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub req_upgrade: String,
    pub archetype: UpgradeArchetype,
    /// The whole `requirements` tree, as far as the sim can answer it: what locks the button.
    /// [`Self::gates`] is the same flattened, for the text and the art.
    #[serde(default, skip_serializing_if = "Requirement::is_empty")]
    pub requires: Requirement,
    /// Weapon of the first slot item it grants (`slot_item_bag.weapon.weapon`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub weapon_stem: String,
    /// Slot items it grants (`upgrade_bag.actions` `slot_item`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grants_slot_items: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden: Vec<String>,
    /// Gates that hide the button until met (retail `reason` `usage_and_display`), same
    /// tokens as [`RetailAbilitySpec::display_gates`] (Milestone 57, BUG-121: the
    /// Riflemen's M1 carbine package needs the commander's `riflemen_carbine_specialization`
    /// and is off the stock card).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub display_gates: Vec<String>,
    /// What it does besides handing out slot items (Milestone 72, BUG-341): modifiers,
    /// soldiers and the squad's own weapon, from the upgrade and the blueprints' reactions.
    #[serde(default, skip_serializing_if = "crate::abilities::upgrade_effects::UpgradeEffects::is_empty")]
    pub effects: crate::abilities::upgrade_effects::UpgradeEffects,
    /// Switches the extended sight of its squad on for good (the Sd.Kfz. 221's radio).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub extends_sight: bool,
}

/// The retail command card of one squad blueprint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RetailSquadKit {
    /// `attrib/sbps/**/<sbps>.rgd` stem.
    pub sbps: String,
    /// `squad_item_slot_ext/num_slots`: weapon slots for upgrades and pickups.
    pub max_weapon_slots: u8,
    pub abilities: Vec<RetailAbilitySpec>,
    pub upgrades: Vec<RetailSquadUpgradeSpec>,
    /// Army folder of the blueprint (`soviet`, `german`, `aef`, `west_german`, `british`).
    #[serde(default)]
    pub faction: String,
    /// Upgrades the squad has from the start: its `squad_upgrade_apply_ext` list and the
    /// `upgrade_add` actions of its `squad_action_apply_ext` that hang on no requirement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spawn_upgrades: Vec<String>,
    /// How the squad hides, where one of its abilities hides it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camouflage: Option<SquadCamouflage>,
    /// Cover the squad's own gun gives its crew.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gun_cover: Option<GunCover>,
    /// How it sees.
    #[serde(default, skip_serializing_if = "SquadSight::is_usual")]
    pub sight: SquadSight,
}

/// `obj_cover_ext` of a gun with `cover_type` `tp_zz_team_weapon_heavy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GunCover {
    /// `is_cover_directional`: a shield to the front. Without it the gun covers all round.
    pub directional: bool,
}

impl GunCover {
    fn read(entity: &Value) -> Option<Self> {
        let cover = entity.get("obj_cover_ext")?;
        (cover.get("cover_type")?.as_str()? == "tp_zz_team_weapon_heavy").then(|| Self {
            directional: cover.get("is_cover_directional").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

impl RetailSquadKit {
    pub fn ability(&self, stem: &str) -> Option<&RetailAbilitySpec> {
        self.abilities.iter().find(|a| a.stem == stem)
    }

    pub fn upgrade(&self, stem: &str) -> Option<&RetailSquadUpgradeSpec> {
        self.upgrades.iter().find(|u| u.stem == stem)
    }

    pub fn has_archetype(&self, archetype: AbilityArchetype) -> bool {
        self.abilities
            .iter()
            .any(|a| a.archetype == archetype && !a.is_passive)
    }

    pub fn has_upgrade_archetype(&self, archetype: UpgradeArchetype) -> bool {
        self.upgrades.iter().any(|u| u.archetype == archetype)
    }

    /// Active abilities of one archetype, in command-card order.
    pub fn abilities_of(
        &self,
        archetype: AbilityArchetype,
    ) -> impl Iterator<Item = &RetailAbilitySpec> {
        self.abilities
            .iter()
            .filter(move |a| a.archetype == archetype && !a.is_passive)
    }

    /// Ability variants folded into command-card buttons: one entry per
    /// `(archetype, ui_pos_raw)`, each listing its variants in kit order.
    pub fn buttons(&self) -> Vec<Vec<&RetailAbilitySpec>> {
        let mut out: Vec<Vec<&RetailAbilitySpec>> = Vec::new();
        for a in &self.abilities {
            match out
                .iter_mut()
                .find(|b| b[0].archetype == a.archetype && b[0].ui_pos_raw == a.ui_pos_raw)
            {
                Some(button) => button.push(a),
                None => out.push(vec![a]),
            }
        }
        out
    }

    /// Upgrade variants folded the same way (`(archetype, ui_pos_raw)`).
    pub fn upgrade_buttons(&self) -> Vec<Vec<&RetailSquadUpgradeSpec>> {
        let mut out: Vec<Vec<&RetailSquadUpgradeSpec>> = Vec::new();
        for u in &self.upgrades {
            match out
                .iter_mut()
                .find(|b| b[0].archetype == u.archetype && b[0].ui_pos_raw == u.ui_pos_raw)
            {
                Some(button) => button.push(u),
                None => out.push(vec![u]),
            }
        }
        out
    }

    /// Every icon symbol on the card.
    pub fn icon_symbols(&self) -> impl Iterator<Item = &str> {
        self.abilities
            .iter()
            .map(|a| a.icon_name.as_str())
            .chain(self.upgrades.iter().map(|u| u.icon_name.as_str()))
            .filter(|s| !s.is_empty())
    }
}

/// The squad kits of one archive, shared between clones of the stats database.
pub type SquadKitTable = Arc<HashMap<String, RetailSquadKit>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OfflineKitFile {
    schema: String,
    #[serde(default)]
    kits: Vec<RetailSquadKit>,
}

/// The compact offline kit table embedded in the crate (empty when the file holds none).
pub fn offline_squad_kits() -> SquadKitTable {
    offline_table_static().clone()
}

fn offline_table_static() -> &'static SquadKitTable {
    static TABLE: OnceLock<SquadKitTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let file: Option<OfflineKitFile> = serde_json::from_str(OFFLINE_KITS_JSON).ok();
        let kits = file.map(|f| f.kits).unwrap_or_default();
        Arc::new(
            kits.into_iter()
                .map(|mut k| {
                    crate::abilities::firefly_tulips::patch_retail_kit(&mut k);
                    crate::abilities::target_priority_toggles::correct_target_toggles(&mut k);
                    (k.sbps.clone(), k)
                })
                .collect(),
        )
    })
}

/// One squad's kit from the embedded offline table, borrowed for the life of the process.
pub fn offline_kit_static(sbps: &str) -> Option<&'static RetailSquadKit> {
    if sbps.is_empty() {
        return None;
    }
    offline_table_static().get(sbps)
}

/// An ability spec from the embedded offline table (the first kit that lists the stem).
pub fn offline_ability_static(stem: &str) -> Option<&'static RetailAbilitySpec> {
    static INDEX: OnceLock<HashMap<String, (String, usize)>> = OnceLock::new();
    let index = INDEX.get_or_init(|| {
        let mut m = HashMap::new();
        let mut keys: Vec<&String> = offline_table_static().keys().collect();
        keys.sort();
        for k in keys {
            for (i, a) in offline_table_static()[k].abilities.iter().enumerate() {
                m.entry(a.stem.clone()).or_insert((k.clone(), i));
            }
        }
        m
    });
    let (kit, i) = index.get(stem)?;
    offline_table_static().get(kit)?.abilities.get(*i)
}

/// The offline table as JSON (sorted by army and stem), for regenerating
/// `retail_squad_kits.json` from a live archive.
pub fn offline_table_json(kits: &HashMap<String, RetailSquadKit>) -> String {
    let mut list: Vec<RetailSquadKit> = kits.values().cloned().collect();
    list.sort_by(|a, b| {
        faction_ord(&a.faction)
            .cmp(&faction_ord(&b.faction))
            .then(a.sbps.cmp(&b.sbps))
    });
    let file = OfflineKitFile {
        schema: OFFLINE_KIT_SCHEMA.to_string(),
        kits: list,
    };
    let mut out = String::from("{\"schema\":");
    out.push_str(&serde_json::to_string(&file.schema).unwrap_or_default());
    out.push_str(",\"kits\":[\n");
    for (i, kit) in file.kits.iter().enumerate() {
        if i > 0 {
            out.push_str(",\n");
        }
        out.push_str(&serde_json::to_string(kit).unwrap_or_default());
    }
    out.push_str("\n]}\n");
    out
}

/// Target mode an ability stem is aimed with, from the offline table (every squad that
/// carries it). `None` when no offline kit lists the stem.
pub fn offline_ability_target_mode(stem: &str) -> Option<AbilityTargetMode> {
    static MODES: OnceLock<HashMap<String, AbilityTargetMode>> = OnceLock::new();
    MODES
        .get_or_init(|| {
            let mut m = HashMap::new();
            for kit in offline_squad_kits().values() {
                for a in &kit.abilities {
                    m.entry(a.stem.clone()).or_insert(a.target_mode);
                }
            }
            m
        })
        .get(stem)
        .copied()
}

/// Whether an `ActivateSquadAbility` with this stem replaces the squad's current order:
/// targeted and barrage abilities do, instant and toggle abilities do not. Unknown stems
/// fall back to the command's own aim (a target squad or a drag end).
pub fn ability_stem_replaces_order(stem: &str, has_target_squad: bool, has_line: bool) -> bool {
    let mode = offline_ability_target_mode(stem)
        .or_else(|| crate::abilities::ability_orders::target_mode(stem));
    match mode {
        Some(mode) => mode.replaces_order(),
        None => has_target_squad || has_line,
    }
}

// ---------------------------------------------------------------------------------------
// Live extraction
// ---------------------------------------------------------------------------------------

/// Read every playable multiplayer squad's kit live from the mounted archive. Results are
/// cached per install directory for the life of the process (the archive does not change
/// under a running game), except with a mod's files over it. Returns an empty table when no `attrib/*.rgd` is mounted.
pub fn load_squad_kits_from_vfs(vfs: &Vfs, ucs: &UcsTable, stats: &ArmyStatsDb) -> SquadKitTable {
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, SquadKitTable>>> = OnceLock::new();
    if vfs.is_overlaid() {
        return Arc::new(extract_squad_kits(vfs, ucs, stats));
    }
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(&vfs.root_dir)
    {
        return hit.clone();
    }
    let table = Arc::new(extract_squad_kits(vfs, ucs, stats));
    if !table.is_empty()
        && let Ok(mut guard) = cache.lock()
    {
        guard.insert(vfs.root_dir.clone(), table.clone());
    }
    table
}

/// Uncached extraction (see [`load_squad_kits_from_vfs`]).
pub fn extract_squad_kits(
    vfs: &Vfs,
    ucs: &UcsTable,
    stats: &ArmyStatsDb,
) -> HashMap<String, RetailSquadKit> {
    let mut ctx = Ctx::new(vfs, ucs);
    let mut out = HashMap::new();
    if ctx.rgd_count == 0 {
        return out;
    }
    let mut targets = kit_targets(stats);
    // Offline rows name squads the roster tables may not reach on a modded archive.
    for (stem, kit) in offline_squad_kits().iter() {
        if !targets.iter().any(|t| &t.stem == stem)
            && let Some(f) = faction_of_code(&kit.faction)
        {
            targets.push(Target {
                faction: f,
                stem: stem.clone(),
                path_hint: None,
            });
        }
    }
    for target in &targets {
        if let Some(mut kit) = extract_kit(&mut ctx, target) {
            crate::abilities::firefly_tulips::patch_retail_kit(&mut kit);
            crate::abilities::target_priority_toggles::correct_target_toggles(&mut kit);
            out.insert(kit.sbps.clone(), kit);
        }
    }
    out
}

#[derive(Debug, Clone)]
struct Target {
    faction: Faction,
    stem: String,
    path_hint: Option<String>,
}

const KIT_ROLES: [SquadRole; 13] = [
    SquadRole::Pioneer,
    SquadRole::LineInfantry,
    SquadRole::EliteInfantry,
    SquadRole::Sniper,
    SquadRole::ScoutVehicle,
    SquadRole::MachineGun,
    SquadRole::AtGun,
    SquadRole::Mortar,
    SquadRole::Halftrack,
    SquadRole::AssaultGun,
    SquadRole::LightTank,
    SquadRole::TankDestroyer,
    SquadRole::RocketArtillery,
];

const KIT_CORE_ROLES: [SquadRole; 5] = [
    SquadRole::Pioneer,
    SquadRole::LineInfantry,
    SquadRole::MachineGun,
    SquadRole::AtGun,
    SquadRole::LightTank,
];

/// Every playable multiplayer squad: the retail roster, commander tier-4 call-ins, each
/// army's core and extended roles, heavy tanks, unit identities and doctrine call-ins
/// (the Stage 1 audit's target list).
fn kit_targets(stats: &ArmyStatsDb) -> Vec<Target> {
    let mut by_stem: BTreeMap<String, Target> = BTreeMap::new();
    let mut add = |faction: Faction, stem: &str, path: Option<&str>| {
        if stem.is_empty() {
            return;
        }
        let entry = by_stem.entry(stem.to_string()).or_insert_with(|| Target {
            faction,
            stem: stem.to_string(),
            path_hint: None,
        });
        if entry.path_hint.is_none() {
            entry.path_hint = path.map(str::to_string);
        }
    };
    for unit in crate::protocol::RETAIL_ROSTER {
        add(unit.faction, unit.sbps, Some(unit.sbps_path));
    }
    for unit in crate::squads::soviet_army_rules::COMMANDER_T4_ROSTER
        .iter()
        .chain(crate::base::british_company_tanks::BRITISH_SPEC_ROSTER)
    {
        add(unit.faction, unit.sbps, Some(unit.sbps_path));
    }
    for faction in Faction::all() {
        for role in KIT_ROLES {
            let core = KIT_CORE_ROLES.contains(&role);
            if !core && crate::stats::extended_roster_sbps(faction, role).is_none() {
                continue;
            }
            let bp = stats.get_for_faction(faction, role);
            let stem = if bp.retail_squad.is_empty() {
                crate::stats::extended_roster_sbps(faction, role).unwrap_or("")
            } else {
                bp.retail_squad.as_str()
            };
            add(faction, stem, None);
        }
        let heavy = stats.heavy_tank_for_faction(faction);
        add(faction, &heavy.retail_squad, None);
    }
    for unit in crate::protocol::RETAIL_UNIT_IDENTITIES {
        add(unit.faction, unit.sbps, None);
    }
    for ability in crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES {
        let Some(faction) = faction_of_path(ability.rgd_path) else {
            continue;
        };
        for path in ability.squads {
            add(faction, stem_of(path), Some(path));
        }
        // Milestone 72 (BUG-363, BUG-372): squads the doctrine table leaves out. The Cargo
        // Truck borrows the ZIS-6's card.
        for path in ability
            .fielded_squads()
            .iter()
            .filter(|p| stem_of(p) != crate::commanders::commander_cards::CARGO_TRUCK)
        {
            add(faction, stem_of(path), Some(path));
        }
    }
    by_stem.into_values().collect()
}

struct Ctx<'a> {
    vfs: &'a Vfs,
    ucs: &'a UcsTable,
    dict: KeyDictionary,
    by_stem: HashMap<String, Vec<String>>,
    rgd_count: usize,
    cache: HashMap<String, Option<Rc<Value>>>,
}

impl<'a> Ctx<'a> {
    fn new(vfs: &'a Vfs, ucs: &'a UcsTable) -> Self {
        let mut by_stem: HashMap<String, Vec<String>> = HashMap::new();
        let mut rgd_count = 0;
        for entry in vfs.iter() {
            let path = &entry.vfs_path;
            if path.starts_with("attrib/") && path.ends_with(".rgd") {
                rgd_count += 1;
                by_stem
                    .entry(stem_of(path).to_string())
                    .or_default()
                    .push(path.clone());
            }
        }
        for paths in by_stem.values_mut() {
            paths.sort();
        }
        Self {
            vfs,
            ucs,
            dict: KeyDictionary::from_coh2_dir(&vfs.root_dir),
            by_stem,
            rgd_count,
            cache: HashMap::new(),
        }
    }

    fn doc(&mut self, path: &str) -> Option<Rc<Value>> {
        if let Some(hit) = self.cache.get(path) {
            return hit.clone();
        }
        let parsed = self
            .vfs
            .read(path)
            .ok()
            .and_then(|bytes| RgdFile::parse(&bytes).ok())
            .map(|rgd| Rc::new(rgd.to_json(&self.dict)));
        self.cache.insert(path.to_string(), parsed.clone());
        parsed
    }

    /// Best `attrib/<kind>/…/<stem>.rgd`: no AI / campaign copies, the army's own folder first.
    fn resolve(&self, kind: &str, stem: &str, faction: Option<&str>) -> Option<String> {
        let prefix = format!("attrib/{kind}/");
        self.by_stem
            .get(stem)?
            .iter()
            .filter(|p| p.starts_with(&prefix))
            .min_by_key(|p| {
                let off = faction.is_some_and(|f| faction_code_of_path(p) != Some(f));
                (u8::from(is_noise(p)), u8::from(off), p.len())
            })
            .cloned()
    }

    fn doc_for(
        &mut self,
        kind: &str,
        stem: &str,
        faction: Option<&str>,
    ) -> Option<(String, Rc<Value>)> {
        let path = self.resolve(kind, stem, faction)?;
        let doc = self.doc(&path)?;
        Some((path, doc))
    }

    fn loc(&self, value: Option<&Value>) -> String {
        let id = match value {
            Some(Value::Number(n)) => n.as_f64().map(|f| f as i64),
            Some(Value::String(s)) => s.trim().trim_start_matches('$').parse::<i64>().ok(),
            _ => None,
        };
        match id {
            Some(id) if id > 0 => self
                .ucs
                .get(id as i32)
                .map(|t| t.trim().to_string())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Requirements {
    vet_required: Option<f64>,
    player_upgrades: Vec<String>,
    squad_upgrades: Vec<String>,
    forbidden_upgrades: Vec<String>,
    structures: Vec<String>,
    slot_items: Vec<String>,
    /// Milestone 53 (BUG-085): retail `required_slot_item` rows with `max_owned 0`, the
    /// items the squad must NOT carry (a flamethrower and a minesweeper exclude each other).
    forbidden_slot_items: Vec<String>,
}

impl Requirements {
    fn gates(&self) -> Vec<String> {
        let mut out = Vec::new();
        for u in &self.player_upgrades {
            push_unique(&mut out, format!("player:{u}"));
        }
        for u in &self.squad_upgrades {
            push_unique(&mut out, format!("squad:{u}"));
        }
        for s in &self.slot_items {
            push_unique(&mut out, format!("slot:{s}"));
        }
        for s in &self.structures {
            push_unique(&mut out, format!("structure:{s}"));
        }
        out
    }

    fn forbidden(&self) -> Vec<String> {
        self.forbidden_upgrades
            .iter()
            .map(|f| match f.strip_prefix("squad:") {
                Some(rest) => format!("squad:{rest}"),
                None => format!("player:{f}"),
            })
            .chain(
                self.forbidden_slot_items
                    .iter()
                    .map(|s| format!("slot:{s}")),
            )
            .fold(Vec::new(), |mut out, f| {
                push_unique(&mut out, f);
                out
            })
    }

    fn sp_only(&self) -> bool {
        self.player_upgrades.iter().any(|u| {
            u.contains("theatre_of_war") || u.contains("theater_of_war") || u.ends_with("_sp")
        })
    }
}

#[derive(Debug, Clone, Default)]
struct WeaponNumbers {
    damage: f64,
    aoe_radius: f64,
    blast_pen: f64,
    range_min: Option<f64>,
    windup: f64,
    scatter: f64,
    scatter_ratio: f64,
    interval: Option<f64>,
    can_burst: bool,
    burst_duration: f64,
    burst_rof: f64,
}

fn extract_kit(ctx: &mut Ctx<'_>, target: &Target) -> Option<RetailSquadKit> {
    let fcode = faction_code(target.faction);
    let sbps_path = target
        .path_hint
        .clone()
        .filter(|p| ctx.vfs.get(p).is_some())
        .or_else(|| ctx.resolve("sbps", &target.stem, Some(fcode)))?;
    let doc = ctx.doc(&sbps_path)?;
    let unit_types = list_strings(doc.get("squad_type_ext"))
        .into_iter()
        .map(|s| s.to_ascii_lowercase())
        .collect::<Vec<_>>();
    let is_vehicle_squad = unit_types.iter().any(|t| is_vehicle_type(t));

    // Loadout entities: their hardpoint weapons and whether each is vehicle-like.
    let mut entities: Vec<(String, Vec<String>, bool, Rc<Value>)> = Vec::new();
    for (ebp, _count) in loadout_of(&doc) {
        let Some((_, edoc)) = ctx.doc_for("ebps", &ebp, Some(fcode)) else {
            continue;
        };
        let hardpoints = hardpoint_weapons(&edoc);
        let types = list_strings(edoc.get("type_ext"))
            .into_iter()
            .map(|s| s.to_ascii_lowercase())
            .collect::<Vec<_>>();
        let vehicle_like = is_vehicle_squad || types.iter().any(|t| is_vehicle_type(t));
        entities.push((ebp, hardpoints, vehicle_like, edoc));
    }

    // The gun answers for its crew; the 6-pounder's file lists a crewman before it.
    let types_of = |e: &Value| -> Vec<String> {
        list_strings(e.get("type_ext")).into_iter().map(|s| s.to_ascii_lowercase()).collect()
    };
    let lead = (entities.iter().find(|e| types_of(&e.3).iter().any(|t| t == "team_weapon"))).or(entities.first());
    let lead_types = lead.map(|e| types_of(&e.3)).unwrap_or_default();
    let mut ability_sources: Vec<(String, Option<usize>)> = Vec::new();
    for stem in list_strings(at(&doc, "squad_ability_ext/abilities")) {
        ability_sources.push((stem, None));
    }
    for (i, (_, _, _, edoc)) in entities.iter().enumerate() {
        for stem in list_strings(at(edoc, "ability_ext/abilities")) {
            ability_sources.push((stem, Some(i)));
        }
    }
    let mut seen = BTreeSet::new();
    let mut abilities: Vec<RetailAbilitySpec> = Vec::new();
    for (stem, entity_index) in ability_sources {
        if !seen.insert(stem.clone()) {
            continue;
        }
        let casters: Vec<(Vec<String>, bool)> = match entity_index {
            Some(i) => entities
                .get(i)
                .map(|(_, h, v, _)| (h.clone(), *v))
                .into_iter()
                .collect(),
            None => entities
                .iter()
                .map(|(_, h, v, _)| (h.clone(), *v))
                .collect(),
        };
        if let Some(mut spec) = ability_spec(ctx, &stem, fcode, &casters, is_vehicle_squad) {
            if let Some((_, adoc)) = ctx.doc_for("abilities", &stem, Some(fcode)) {
                spec.camo = adoc.get("ability_bag").and_then(|bag| squad_camouflage::read_rule(bag, &lead_types));
            }
            abilities.push(spec);
        }
    }

    let mut upgrade_sources: Vec<String> = list_strings(at(&doc, "squad_upgrade_ext/upgrades"));
    for (_, _, _, edoc) in &entities {
        // Milestone 72 (BUG-340): retail files a vehicle's pintle gunners, side skirts, dozer
        // blade and tank commander under `standard_upgrades`.
        for stem in list_strings(at(edoc, "upgrade_ext/standard_upgrades")) {
            if !upgrade_sources.contains(&stem) && crate::abilities::upgrade_effects::entity_upgrade_is_kit_button(&stem) {
                upgrade_sources.push(stem);
            }
        }
    }
    let starts = starting_slot_items(ctx, &doc, fcode);
    let mut upgrades: Vec<RetailSquadUpgradeSpec> = Vec::new();
    for stem in upgrade_sources {
        if let Some(mut spec) = upgrade_spec(ctx, &stem, fcode, &starts) {
            if let Some((_, udoc)) = ctx.doc_for("upgrade", &stem, Some(fcode)) {
                let edocs: Vec<Rc<Value>> = entities.iter().map(|e| e.3.clone()).collect();
                let weapons_removed = std::mem::take(&mut spec.effects.weapons_removed);
                spec.effects = crate::abilities::upgrade_effects::read_effects(&stem, &udoc, &doc, &edocs, |unit| {
                    ctx.doc_for("ebps", unit, Some(fcode)).map(|(_, d)| d)
                });
                spec.effects.weapons_removed = weapons_removed;
            }
            upgrades.push(spec);
        }
    }
    abilities.retain(|a| !withheld_from_kit(&target.stem, &a.stem));
    abilities.sort_by(|a, b| a.ui_pos_raw.cmp(&b.ui_pos_raw).then(a.stem.cmp(&b.stem)));
    upgrades.sort_by(|a, b| a.ui_pos_raw.cmp(&b.ui_pos_raw).then(a.stem.cmp(&b.stem)));
    let slots = num(&doc, "squad_item_slot_ext/num_slots").unwrap_or(0.0);
    let camouflage = lead.filter(|_| abilities.iter().any(|a| a.camo.is_some())).and_then(|e| {
        let gun = e.1.first().and_then(|stem| ctx.doc_for("weapon", stem, Some(fcode)));
        squad_camouflage::read_profile(&e.3, &lead_types, gun.as_ref().map(|(_, d)| d.as_ref()))
    });
    let mut sight = SquadSight::read(&doc, lead.map(|e| &*e.3), entities.iter().map(|e| &*e.3));
    if target.faction == Faction::Soviet && !sight.extended.is_empty()
        && let Some((_, card)) = ctx.doc_for("abilities", CARD_DETECTION, Some(fcode))
    {
        let named = card_eyes(&card);
        sight.by_card = entities.iter().any(|e| named.iter().any(|n| e.0.eq_ignore_ascii_case(n)));
    }
    Some(RetailSquadKit {
        sbps: target.stem.clone(),
        max_weapon_slots: slots.clamp(0.0, 255.0) as u8,
        abilities,
        upgrades,
        faction: fcode.to_string(),
        spawn_upgrades: spawn_upgrades(&doc),
        camouflage,
        gun_cover: entities.iter().find_map(|e| GunCover::read(&e.3)),
        sight,
    })
}

/// Abilities a retail file lists on a unit that can never use them. The KV-8 names
/// `german_hulldown_disable`, but nothing digs a KV-8 in: only the KV-1 has
/// `kv1_hulldown_mp`, and Ostheer pioneers dig in their own armor.
fn withheld_from_kit(sbps: &str, ability: &str) -> bool {
    sbps == "kv-8_mp" && ability.contains("hulldown")
}

fn ui_pos_raw(value: Option<&Value>) -> u32 {
    value
        .and_then(Value::as_f64)
        .filter(|v| *v >= 0.0)
        .map(|v| v as u32)
        .unwrap_or(u32::MAX)
}

fn ability_spec(
    ctx: &mut Ctx<'_>,
    stem: &str,
    fcode: &str,
    casters: &[(Vec<String>, bool)],
    is_vehicle_squad: bool,
) -> Option<RetailAbilitySpec> {
    let (path, doc) = ctx.doc_for("abilities", stem, Some(fcode))?;
    let bag = doc.get("ability_bag").cloned().unwrap_or(Value::Null);
    let ui = bag.get("ui_info").cloned().unwrap_or(Value::Null);
    let display_name = ctx.loc(ui.get("screen_name"));
    let icon_name = text(&ui, "icon_name");
    let lname = display_name.to_ascii_lowercase();
    let activation = match text(&bag, "activation").as_str() {
        "always_on" => "passive".to_string(),
        _ if lname.starts_with("(passive")
            || stem.ends_with("_ui_mp")
            || stem.contains("_icon_")
            || (stem.starts_with("elite_") && lname.contains("experts")) =>
        {
            "passive".to_string()
        }
        "" => "unknown".to_string(),
        other => other.to_string(),
    };
    let mut reqs = Requirements::default();
    if let Some(r) = bag.get("requirements") {
        walk_requirements(r, false, &mut reqs);
    }

    // Barrage actions and the weapon each one fires.
    let mut barrages: Vec<(Option<f64>, Option<WeaponNumbers>)> = Vec::new();
    let mut is_barrage = false;
    if let Some(actions) = bag.get("action_list") {
        let mut raw = Vec::new();
        collect_barrage_actions(actions, &mut raw);
        for (action, num_salvo, use_hardpoint, weapon_ref, explicit) in raw {
            if num_salvo.is_some() || action.contains("artillery") {
                is_barrage = true;
            }
            let weapon_stem = if let Some(item) = weapon_ref.strip_prefix("slot_item:") {
                ctx.doc_for("slot_item", item, Some(fcode))
                    .map(|(_, sdoc)| ref_stem(&text(&sdoc, "slot_item_bag/weapon/weapon")))
                    .filter(|w| !w.is_empty())
            } else if !weapon_ref.is_empty() {
                Some(weapon_ref)
            } else {
                use_hardpoint.and_then(|hp| {
                    casters.iter().find_map(|(hps, _)| {
                        usize::try_from(hp - 1)
                            .ok()
                            .and_then(|i| hps.get(i))
                            .cloned()
                    })
                })
            };
            let mut weapon = weapon_stem.and_then(|ws| weapon_numbers(ctx, &ws, fcode));
            if let (Some(i), Some(w)) = (explicit, weapon.as_mut()) {
                w.interval = Some(i);
            }
            barrages.push((num_salvo, weapon));
        }
    }
    // A non-barrage ability's own weapon: an accessory slot item (grenades) or a weapon key.
    let mut own_weapon: Option<WeaponNumbers> = None;
    if !is_barrage && let Some(actions) = bag.get("action_list") {
        for item in deep_strings(actions, "accessory_weapon_item") {
            if let Some((_, sdoc)) = ctx.doc_for("slot_item", &item, Some(fcode)) {
                let ws = text(&sdoc, "slot_item_bag/weapon/weapon");
                if !ws.is_empty() {
                    own_weapon = weapon_numbers(ctx, &ref_stem(&ws), fcode);
                }
            }
            if own_weapon.is_some() {
                break;
            }
        }
        if own_weapon.is_none() {
            for key in ["weapon", "weapon_name", "weapon_blueprint"] {
                for ws in deep_strings(actions, key) {
                    own_weapon = weapon_numbers(ctx, &ws, fcode);
                    if own_weapon.is_some() {
                        break;
                    }
                }
                if own_weapon.is_some() {
                    break;
                }
            }
        }
    }

    let name_known = !display_name.is_empty();
    let icon_known = !icon_name.is_empty();
    let key = format!("{stem} {display_name}").to_ascii_lowercase();
    let camo_like = ["camo", "ambush", "infiltrat", "stealth"]
        .iter()
        .any(|w| key.contains(w))
        && !key.contains("deep_snow");
    let sp_only = stem.ends_with("_sp") || reqs.sp_only();
    let visible =
        !sp_only && ((name_known && icon_known) || (activation == "passive" && camo_like));
    if !visible {
        return None;
    }
    let is_vehicle_caster = casters.iter().any(|(_, v)| *v) || is_vehicle_squad;
    let audit_key = classify_ability(&key, &activation, is_barrage, is_vehicle_caster);
    let archetype = AbilityArchetype::from_audit(audit_key, stem);
    let is_passive = activation == "passive";
    let target_mode = target_mode_for(&activation, archetype, &key);

    let first = barrages.iter().find(|(salvo, _)| salvo.is_some());
    let mut shells = 0u8;
    let mut interval = 0.0f64;
    let mut range_min = 0.0f64;
    let (mut damage, mut aoe, mut windup, mut scatter) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut scatter_ratio = 0.0f64;
    let mut blast_pen = 0.0f64;
    let mut off_map = false;
    if let Some((Some(salvo), weapon)) = first {
        let per_salvo = weapon
            .as_ref()
            .filter(|w| w.can_burst)
            .map(|w| (w.burst_duration * w.burst_rof).round().max(1.0))
            .unwrap_or(1.0);
        // Milestone 85 (BUG-505, BUG-506): a creeping box and every tube and step of the
        // action list count, as a fresh squad fires them; an `off_map_artillery` salvo is one
        // shell whatever burst its weapon file kept (BUG-513).
        let read = crate::indirect::retail_barrages::read_barrage_actions(ctx.vfs, &path, true);
        let groups = read.as_ref().map_or(&[][..], |b| &b.groups);
        let all: u32 = groups
            .iter()
            .filter(|g| g.gate.is_none_or(|gate| gate.open_at_order(0)))
            .map(crate::indirect::retail_barrages::RetailSalvoGroup::shells)
            .sum();
        off_map = !groups.is_empty() && groups.iter().all(|g| g.action == "off_map_artillery");
        let fired = if off_map {
            f64::from(all)
        } else {
            (salvo * per_salvo).round().max(f64::from(all))
        };
        shells = fired.clamp(0.0, 255.0) as u8;
        if let Some(w) = weapon {
            interval = groups
                .first()
                .filter(|_| off_map)
                .and_then(|g| g.shell_interval_secs)
                .map_or(w.interval.unwrap_or(0.0), f64::from);
            damage = w.damage;
            aoe = w.aoe_radius;
            blast_pen = w.blast_pen;
            windup = w.windup;
            scatter = w.scatter;
            scatter_ratio = w.scatter_ratio;
        }
    }
    // Milestone 85 (BUG-520): how near its own gun an off-map shell may fall is nothing to
    // the squad that calls it (the Commissar's leaflets had to land at exactly 35 m).
    if !off_map
        && let Some(w) = barrages
            .iter()
            .filter_map(|(_, w)| w.as_ref())
            .find(|w| w.range_min.is_some())
    {
        range_min = w.range_min.unwrap_or(0.0);
    }
    if let Some(w) = &own_weapon {
        damage = w.damage;
        aoe = w.aoe_radius;
        blast_pen = w.blast_pen;
        windup = w.windup;
    }
    let gates = reqs.gates();
    let mut display_gates = Vec::new();
    if let Some(r) = bag.get("requirements") {
        walk_display_gates(r, false, false, &mut display_gates);
    }
    let cost = bag.get("cost");
    Some(RetailAbilitySpec {
        stem: stem.to_string(),
        display_name,
        icon_name,
        ui_pos_raw: ui_pos_raw(bag.get("ui_position")),
        cost_mp: cost_num(cost, "manpower"),
        cost_mun: cost_num(cost, "munition"),
        cost_fuel: cost_num(cost, "fuel"),
        recharge_secs: num(&bag, "recharge_time").unwrap_or(0.0).max(0.0) as f32,
        range_min: range_min as f32,
        range_max: num(&bag, "range").filter(|r| *r > 0.0).unwrap_or(0.0) as f32,
        vet_required: reqs.vet_required.unwrap_or(0.0).clamp(0.0, 255.0) as u8,
        req_upgrade: gates.first().cloned().unwrap_or_default(),
        archetype,
        target_mode,
        is_passive,
        shells,
        shell_interval_secs: round3(interval) as f32,
        aoe_radius: round3(aoe) as f32,
        damage: round3(damage) as f32,
        blast_pen: round3(blast_pen) as f32,
        duration_secs: num(&bag, "duration_time")
            .filter(|d| *d > 0.0)
            .unwrap_or(0.0) as f32,
        windup_secs: round3(windup) as f32,
        scatter: round3(scatter) as f32,
        scatter_ratio: round3(scatter_ratio) as f32,
        gates,
        forbidden: reqs.forbidden(),
        display_gates,
        requires: bag.get("requirements").map(Requirement::read).unwrap_or_default(),
        heals: {
            let mut out = Vec::new();
            if matches!(archetype, AbilityArchetype::Repair | AbilityArchetype::VehicleSelfRepair) {
                heal_steps(&bag, &HealStep::default(), &mut out);
            }
            out
        },
        camo: None,
        extends_sight: sight_orders(&bag).0,
        cone_mult: sight_orders(&bag).1,
        shared_timer: bag.get("shared_timer").and_then(Value::as_str).unwrap_or_default().to_string(),
        shared_timer_player_wide: bag
            .get("shared_timer_player_wide")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Gates of a requirement tree that hide the button until met: positive
/// `required_player_upgrade` / `required_squad_upgrade` (`required_entity_upgrade`) leaves
/// whose `reason` is `usage_and_display` or `display`, outside any `required_not` and any
/// `required_any_in_list`.
fn walk_display_gates(value: &Value, negated: bool, in_any: bool, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            let kind = map
                .get("$REF")
                .and_then(Value::as_str)
                .filter(|r| r.starts_with("requirements"))
                .map(ref_stem)
                .unwrap_or_default();
            let (mut neg, mut any) = (negated, in_any);
            match kind.as_str() {
                "required_not" => neg = !negated,
                "required_any_in_list" => {
                    any = true;
                    // A hiding any-of list: one token, met when any upgrade inside is.
                    let reason = map.get("reason").and_then(Value::as_str).unwrap_or("");
                    if !negated && !in_any && reason.contains("display") {
                        let mut leaves = Vec::new();
                        any_list_leaves(value, &mut leaves);
                        if !leaves.is_empty() {
                            push_unique(out, format!("any:{}", leaves.join("|")));
                        }
                    }
                }
                "required_player_upgrade"
                | "required_squad_upgrade"
                | "required_entity_upgrade" => {
                    let present = map
                        .get("is_present")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let reason = map.get("reason").and_then(Value::as_str).unwrap_or("");
                    let name = ref_stem(
                        map.get("upgrade_name")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    );
                    if present
                        && !negated
                        && !in_any
                        && !name.is_empty()
                        && reason.contains("display")
                    {
                        let tag = if kind == "required_player_upgrade" {
                            "player"
                        } else {
                            "squad"
                        };
                        push_unique(out, format!("{tag}:{name}"));
                    }
                }
                _ => {}
            }
            for (k, child) in map {
                if k != "$REF" {
                    walk_display_gates(child, neg, any, out);
                }
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|i| walk_display_gates(i, negated, in_any, out)),
        _ => {}
    }
}

/// The positive upgrade leaves (`player:<u>`, `squad:<u>`) under an any-of list.
fn any_list_leaves(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            let kind = map
                .get("$REF")
                .and_then(Value::as_str)
                .map(ref_stem)
                .unwrap_or_default();
            if kind == "required_not" {
                return;
            }
            if matches!(
                kind.as_str(),
                "required_player_upgrade" | "required_squad_upgrade" | "required_entity_upgrade"
            ) {
                let present = map
                    .get("is_present")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let name = ref_stem(
                    map.get("upgrade_name")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                );
                if present && !name.is_empty() {
                    let tag = if kind == "required_player_upgrade" {
                        "player"
                    } else {
                        "squad"
                    };
                    push_unique(out, format!("{tag}:{name}"));
                }
            }
            for (k, child) in map {
                if k != "$REF" {
                    any_list_leaves(child, out);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|i| any_list_leaves(i, out)),
        _ => {}
    }
}

/// How the player aims an ability of this activation and archetype.
fn target_mode_for(activation: &str, archetype: AbilityArchetype, key: &str) -> AbilityTargetMode {
    use AbilityArchetype as A;
    use AbilityTargetMode as M;
    let stem = key.split(' ').next().unwrap_or(key);
    if let Some(mode) = crate::abilities::ability_orders::target_mode(stem) {
        return mode;
    }
    match activation {
        "toggle" => return M::Toggle,
        "passive" | "timed" | "always_on" | "unknown" | "" => return M::Instant,
        _ => {}
    }
    match archetype {
        A::AtGrenade | A::Ram | A::SpecialRoundsAntiTank => M::EnemyVehicle,
        A::SpottingMarkTarget if key.contains("vehicle") || key.contains("tank") => M::EnemyVehicle,
        A::SpottingMarkTarget => M::EnemyUnit,
        A::Heal | A::Repair => M::FriendlyUnit,
        // BUG-684: `has_unit_type "vehicle"`.
        A::Satchel if crate::homing_satchels::is_homing_satchel(stem) => M::EnemyVehicle,
        A::DemolitionCharge | A::FieldDemolition | A::Satchel => M::BuildingOrGround,
        A::BarrageCreeping => M::DirectionalLine,
        A::OfficerAura if key.contains("retreat") => M::EnemyUnit,
        _ => M::GroundPoint,
    }
}

/// [`RetailSquadKit::spawn_upgrades`] of the squad blueprint `squad`.
fn spawn_upgrades(squad: &Value) -> Vec<String> {
    fn unconditional(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => match map.get("$REF").and_then(Value::as_str).map(ref_stem).unwrap_or_default().as_str() {
                "requirement_action" => {}
                "upgrade_add" => push_unique(out, ref_stem(&text(value, "upgrade"))),
                _ => map.values().for_each(|c| unconditional(c, out)),
            },
            Value::Array(items) => items.iter().for_each(|c| unconditional(c, out)),
            _ => {}
        }
    }
    let mut out = list_strings(at(squad, "squad_upgrade_apply_ext/upgrades"));
    if let Some(actions) = at(squad, "squad_action_apply_ext/actions") {
        unconditional(actions, &mut out);
    }
    out.retain(|u| !u.is_empty());
    out
}

/// The slot items a squad is fielded with: those its `squad_action_apply_ext` adds and those
/// of each `squad_upgrade_apply_ext` upgrade it starts with. The same sources as
/// [`crate::vehicles::vehicle_secondary_weapons::spawn_slot_items`]; items behind a
/// `requirement_action` are not among them.
fn starting_slot_items(ctx: &mut Ctx<'_>, squad: &Value, fcode: &str) -> Vec<String> {
    fn unconditional(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                let kind = map
                    .get("$REF")
                    .and_then(Value::as_str)
                    .map(ref_stem)
                    .unwrap_or_default();
                match kind.as_str() {
                    "requirement_action" => {}
                    "slot_item_add" => slot_item_actions(value, out, &mut Vec::new()),
                    _ => map.values().for_each(|c| unconditional(c, out)),
                }
            }
            Value::Array(items) => items.iter().for_each(|c| unconditional(c, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(actions) = at(squad, "squad_action_apply_ext/actions") {
        unconditional(actions, &mut out);
    }
    for stem in list_strings(at(squad, "squad_upgrade_apply_ext/upgrades")) {
        if let Some((_, doc)) = ctx.doc_for("upgrade", &stem, Some(fcode))
            && let Some(actions) = at(&doc, "upgrade_bag/actions")
        {
            unconditional(actions, &mut out);
        }
    }
    out
}

/// `starts`: the slot items the squad is fielded with ([`starting_slot_items`]).
fn upgrade_spec(
    ctx: &mut Ctx<'_>,
    stem: &str,
    fcode: &str,
    starts: &[String],
) -> Option<RetailSquadUpgradeSpec> {
    let (_, doc) = ctx.doc_for("upgrade", stem, Some(fcode))?;
    let bag = doc.get("upgrade_bag").cloned().unwrap_or(Value::Null);
    let ui = bag.get("ui_info").cloned().unwrap_or(Value::Null);
    let display_name = ctx.loc(ui.get("screen_name"));
    let icon_name = text(&ui, "icon_name");
    if display_name.is_empty() || icon_name.is_empty() {
        return None;
    }
    let mut reqs = Requirements::default();
    if let Some(r) = bag.get("requirements") {
        walk_requirements(r, false, &mut reqs);
    }
    // Upgrades gated only by single-player Theatre of War unlocks stay on the card (retail
    // shows them) but can never be bought in multiplayer: their player gate is never met.
    if stem.ends_with("_sp") {
        return None;
    }
    let mut granted = Vec::new();
    if let Some(actions) = bag.get("actions") {
        for item in deep_strings(actions, "slot_item") {
            push_unique(&mut granted, item);
        }
    }
    // Milestone 63: what the purchase does to the squad's weapon slots and rifles.
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    if let Some(actions) = bag.get("actions") {
        slot_item_actions(actions, &mut added, &mut removed);
    }
    let mut item_info = |item: &String| -> (f64, String) {
        ctx.doc_for("slot_item", item, Some(fcode))
            .map_or((0.0, String::new()), |(_, sdoc)| {
                (
                    num(&sdoc, "slot_item_bag/slot_size").unwrap_or(0.0),
                    ref_stem(&text(&sdoc, "slot_item_bag/weapon/weapon")),
                )
            })
    };
    let real = |w: &str| !w.is_empty() && !crate::vehicles::vehicle_secondary_weapons::is_dummy_weapon_stem(w);
    let mut taken_back: Vec<String> = Vec::new();
    let added_info: Vec<(f64, String)> = added.iter().map(&mut item_info).collect();
    let removed_info: Vec<(f64, String)> = removed.iter().map(&mut item_info).collect();
    for (_, w) in removed_info.iter().filter(|i| real(&i.1)) {
        push_unique(&mut taken_back, w.clone());
    }
    // Only an item the squad really holds gives its slots back. Retail also names items it
    // may not carry: the Obersoldaten's infrared StG 44s take away the MG 34 of the rival
    // package, which an MG 34 squad cannot buy them beside.
    let mut held_from_start = starts.to_vec();
    let handed: Vec<&(f64, String)> = removed
        .iter()
        .zip(&removed_info)
        .filter(|(item, _)| {
            let at = held_from_start.iter().position(|s| s == *item);
            at.map(|i| held_from_start.remove(i)).is_some()
        })
        .map(|(_, info)| info)
        .collect();
    let handed_back: f64 = handed.iter().map(|i| i.0).sum();
    let first_weapon = added_info
        .iter()
        .map(|i| i.1.clone())
        .find(|w| real(w))
        .unwrap_or_default();
    let requires = bag.get("requirements").map(Requirement::read).unwrap_or_default();
    // An upgrade that asks for free slots cannot hold more than those (and the ones it
    // hands back first): a rebuy adds two bazookas into its one free slot and one fits.
    let mut room = match requires.free_slots() {
        0 => f64::INFINITY,
        n => f64::from(n) + handed_back,
    };
    let (mut held, mut armed) = (0.0f64, 0i64);
    for (size, weapon) in &added_info {
        if *size <= room {
            room -= size;
            held += size;
            if real(weapon) && *weapon == first_weapon {
                armed += 1;
            }
        }
    }
    armed -= handed
        .iter()
        .filter(|i| real(&i.1) && i.1 == first_weapon)
        .count() as i64;
    let slots_taken = (held - handed_back).clamp(0.0, 255.0) as u8;
    let weapons_granted = armed.clamp(0, 255) as u8;
    let mut weapon_stem = String::new();
    for item in &granted {
        if let Some((_, sdoc)) = ctx.doc_for("slot_item", item, Some(fcode)) {
            let ws = ref_stem(&text(&sdoc, "slot_item_bag/weapon/weapon"));
            if !ws.is_empty() {
                weapon_stem = ws;
                break;
            }
        }
    }
    let mut key = format!("{stem} {display_name}").to_ascii_lowercase();
    // The Assault Pioneers' Support Package hands out a mine detector (BUG-342).
    if granted.iter().any(|g| g.contains("minesweeper")) {
        key = "minesweeper".to_string();
    }
    // A slot-item gate the upgrade grants itself only says "not already carried".
    let gates: Vec<String> = reqs
        .gates()
        .into_iter()
        .filter(|g| {
            !g.strip_prefix("slot:")
                .is_some_and(|s| granted.iter().any(|x| x == s))
        })
        .collect();
    let requires = granted.iter().fold(requires, |r, item| r.without(&Requirement::Item(item.clone())));
    let cost = at(&bag, "time_cost/cost");
    Some(RetailSquadUpgradeSpec {
        extends_sight: sight_orders(&bag).0,
        player_limit: num(&doc, "upgrade_bag/global_max_limit").unwrap_or(0.0).clamp(0.0, 255.0) as u8,
        stem: stem.to_string(),
        display_name,
        icon_name,
        ui_pos_raw: ui_pos_raw(bag.get("ui_position")),
        cost_mp: cost_num(cost, "manpower"),
        cost_mun: cost_num(cost, "munition"),
        cost_fuel: cost_num(cost, "fuel"),
        time_secs: num(&bag, "time_cost/time_seconds").unwrap_or(0.0).max(0.0) as f32,
        slot_item_size: requires.free_slots(),
        requires,
        slots_taken,
        weapons_granted,
        vet_required: reqs.vet_required.unwrap_or(0.0).clamp(0.0, 255.0) as u8,
        req_upgrade: gates.first().cloned().unwrap_or_default(),
        archetype: UpgradeArchetype::from_audit(classify_upgrade(&key)),
        weapon_stem,
        grants_slot_items: granted,
        gates,
        forbidden: reqs.forbidden(),
        display_gates: {
            let mut out = Vec::new();
            if let Some(r) = bag.get("requirements") {
                walk_display_gates(r, false, false, &mut out);
            }
            out
        },
        effects: crate::abilities::upgrade_effects::UpgradeEffects {
            weapons_removed: taken_back,
            ..Default::default()
        },
    })
}

fn cost_num(cost: Option<&Value>, key: &str) -> f32 {
    cost.and_then(|c| num(c, key)).unwrap_or(0.0).max(0.0) as f32
}

/// `(action $REF, num_salvo, use_hardpoint, weapon ref, explicit shell interval)` of every
/// artillery action under `value`.
#[allow(clippy::type_complexity)]
/// Fewest `use_accessory_weapon/number_of_shots` that make an ability a barrage (BUG-093).
const MIN_ACCESSORY_BARRAGE_SHOTS: f64 = 3.0;

#[allow(
    clippy::type_complexity,
    reason = "tuple result, destructured at its few call sites"
)]
fn collect_barrage_actions(
    value: &Value,
    out: &mut Vec<(String, Option<f64>, Option<i64>, String, Option<f64>)>,
) {
    match value {
        Value::Object(map) => {
            let refname = map
                .get("$REF")
                .and_then(Value::as_str)
                .map(ref_stem)
                .unwrap_or_default();
            // Milestone 53 (BUG-093): a gun barrage that fires an accessory weapon
            // `number_of_shots` times (SU-76 `su-76_barrage_ability_mp`: 6 HE rounds from
            // `su76m_he_round_item_mp`) is a barrage of that many shells. Thrown grenades
            // (one shot) and two-round aimed shots (`aec_tread_shot_vet_1mp`) are not.
            if let (Some(shots), Some(item)) = (
                map.get("number_of_shots")
                    .and_then(Value::as_f64)
                    .filter(|n| *n >= MIN_ACCESSORY_BARRAGE_SHOTS),
                map.get("accessory_weapon_item")
                    .and_then(Value::as_str)
                    .map(ref_stem)
                    .filter(|s| !s.is_empty()),
            ) {
                out.push((
                    refname.clone(),
                    Some(round3(shots)),
                    None,
                    format!("slot_item:{item}"),
                    None,
                ));
            }
            // Milestone 85 (BUG-505): a creeping barrage names its tube and its sections'
            // shots, not a salvo.
            if refname == "creeping_barrage" {
                out.push((
                    refname.clone(),
                    Some(1.0),
                    map.get("hardpoint")
                        .and_then(Value::as_f64)
                        .map(|f| f as i64)
                        .filter(|h| *h > 0),
                    String::new(),
                    None,
                ));
            }
            if map.contains_key("num_salvo") || refname.contains("artillery") {
                let weapon_ref = ["weapon", "weapon_name", "weapon_blueprint"]
                    .iter()
                    .find_map(|k| map.get(*k).and_then(Value::as_str))
                    .map(ref_stem)
                    .unwrap_or_default();
                let lo = map
                    .get("time_range_between_shells_min")
                    .and_then(Value::as_f64);
                let hi = map
                    .get("time_range_between_shells_max")
                    .and_then(Value::as_f64);
                let explicit = match (lo, hi) {
                    (Some(a), Some(b)) => Some(round3((a + b) / 2.0)),
                    (Some(a), None) | (None, Some(a)) => Some(round3(a)),
                    _ => None,
                };
                out.push((
                    refname,
                    map.get("num_salvo").and_then(Value::as_f64).map(round3),
                    map.get("use_hardpoint")
                        .and_then(Value::as_f64)
                        .map(|f| f as i64)
                        .filter(|h| *h > 0),
                    weapon_ref,
                    explicit,
                ));
            }
            for child in map.values() {
                collect_barrage_actions(child, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|i| collect_barrage_actions(i, out)),
        _ => {}
    }
}

/// Damage, blast and fire-cycle numbers of one `attrib/weapon/**` blueprint.
fn weapon_numbers(ctx: &mut Ctx<'_>, stem: &str, fcode: &str) -> Option<WeaponNumbers> {
    let (_, doc) = ctx.doc_for("weapon", stem, Some(fcode))?;
    let bag = doc.get("weapon_bag")?;
    let avg = |path_min: &str, path_max: &str| -> Option<f64> {
        match (num(bag, path_min), num(bag, path_max)) {
            (Some(a), Some(b)) => Some((a + b) / 2.0),
            (Some(a), None) | (None, Some(a)) => Some(a),
            _ => None,
        }
    };
    let aim = avg("aim/fire_aim_time/min", "aim/fire_aim_time/max");
    // Milestone 85: the mean of the range, as everywhere since Milestone 48.
    let ready = match (
        num(bag, "aim/ready_aim_time/min"),
        num(bag, "aim/ready_aim_time/max"),
    ) {
        (Some(lo), Some(hi)) => Some((lo + hi) * 0.5),
        (lo, hi) => hi.or(lo).or_else(|| num(bag, "aim/ready_aim_time")),
    };
    let wind_up = num(bag, "fire/wind_up");
    let wind_down = num(bag, "fire/wind_down");
    let cooldown = avg("cooldown/duration/min", "cooldown/duration/max");
    let reload = avg("reload/duration/min", "reload/duration/max");
    let freq = avg("reload/frequency/min", "reload/frequency/max");
    let can_burst = at(bag, "burst/can_burst")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let burst_duration = avg("burst/duration/min", "burst/duration/max").unwrap_or(0.0);
    let burst_rof = avg("burst/rate_of_fire/min", "burst/rate_of_fire/max").unwrap_or(0.0);
    let interval = {
        let parts = [aim, wind_up, wind_down];
        if parts.iter().all(Option::is_none) && cooldown.is_none() && reload.is_none() {
            None
        } else {
            // Milestone 85 (BUG-501): the reload takes the cooldown's place after the last
            // shot of a clip.
            let mut sum: f64 = parts.iter().flatten().sum();
            let cooldown = cooldown.unwrap_or(0.0);
            let clip = freq.unwrap_or(0.0).max(0.0).round() + 1.0;
            sum += match reload.filter(|r| *r > 0.0) {
                Some(r) => (cooldown * (clip - 1.0) + r) / clip,
                None => cooldown,
            };
            if can_burst {
                sum += burst_duration;
            }
            Some(round3(sum))
        }
    };
    Some(WeaponNumbers {
        damage: num(bag, "damage/max").unwrap_or(0.0),
        aoe_radius: num(bag, "area_effect/area_info/radius").unwrap_or(0.0),
        blast_pen: num(bag, "area_effect/aoe_penetration/near").unwrap_or(0.0),
        range_min: num(bag, "range/min"),
        windup: ready.unwrap_or(0.0) + wind_up.unwrap_or(0.0),
        scatter: num(bag, "scatter/distance_scatter_max").unwrap_or(0.0),
        scatter_ratio: num(bag, "scatter/distance_scatter_ratio").unwrap_or(0.0),
        interval,
        can_burst,
        burst_duration,
        burst_rof,
    })
}

fn walk_requirements(value: &Value, negated: bool, out: &mut Requirements) {
    match value {
        Value::Object(map) => {
            let kind = map
                .get("$REF")
                .and_then(Value::as_str)
                .filter(|r| r.starts_with("requirements"))
                .map(ref_stem)
                .unwrap_or_default();
            let mut child_negated = negated;
            if !kind.is_empty() {
                let present = map
                    .get("is_present")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let positive = present != negated;
                let upgrade_name = || {
                    ref_stem(
                        map.get("upgrade_name")
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    )
                };
                match kind.as_str() {
                    "required_not" => child_negated = !negated,
                    "required_squad_veterancy" | "required_entity_veterancy" if !negated => {
                        if let Some(rank) = map.get("veterancy_rank").and_then(Value::as_f64) {
                            out.vet_required = Some(out.vet_required.unwrap_or(0.0).max(rank));
                        }
                    }
                    "required_player_upgrade" => {
                        let name = upgrade_name();
                        if !name.is_empty() {
                            if positive {
                                push_unique(&mut out.player_upgrades, name);
                            } else {
                                push_unique(&mut out.forbidden_upgrades, name);
                            }
                        }
                    }
                    "required_squad_upgrade" | "required_entity_upgrade" => {
                        let name = upgrade_name();
                        if !name.is_empty() {
                            if positive {
                                push_unique(&mut out.squad_upgrades, name);
                            } else {
                                push_unique(&mut out.forbidden_upgrades, format!("squad:{name}"));
                            }
                        }
                    }
                    "required_structure"
                    | "required_entity"
                    | "required_structure_entity"
                    | "required_entity_blueprint" => {
                        let name = [
                            "structure_name",
                            "entity_blueprint_name",
                            "entity_blueprint",
                            "structure_blueprint",
                        ]
                        .iter()
                        .find_map(|k| map.get(*k).and_then(Value::as_str))
                        .map(ref_stem)
                        .unwrap_or_default();
                        if !name.is_empty() && positive {
                            push_unique(&mut out.structures, name);
                        }
                    }
                    "required_slot_item" => {
                        let name =
                            ref_stem(map.get("slot_item").and_then(Value::as_str).unwrap_or(""));
                        // Retail `max_owned 0` means "carries none of it": an exclusion, not
                        // a gate (BUG-085: the flamethrower and minesweeper rows).
                        let none_allowed =
                            map.get("max_owned").and_then(Value::as_f64) == Some(0.0);
                        let wants_item = positive != none_allowed;
                        if !name.is_empty() {
                            if wants_item {
                                push_unique(&mut out.slot_items, name);
                            } else {
                                push_unique(&mut out.forbidden_slot_items, name);
                            }
                        }
                    }
                    _ => {}
                }
            }
            for (k, child) in map {
                if k == "$REF" {
                    continue;
                }
                walk_requirements(child, child_negated, out);
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|i| walk_requirements(i, negated, out)),
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------
// JSON helpers (the Stage 1 audit's)
// ---------------------------------------------------------------------------------------

fn at<'v>(value: &'v Value, path: &str) -> Option<&'v Value> {
    let mut cur = value;
    for part in path.split('/').filter(|p| !p.is_empty()) {
        cur = match cur {
            Value::Object(map) => map.get(part)?,
            Value::Array(items) => items.iter().find_map(|item| item.get(part))?,
            _ => return None,
        };
    }
    Some(cur)
}

fn num(value: &Value, path: &str) -> Option<f64> {
    at(value, path).and_then(Value::as_f64).map(round3)
}

fn text(value: &Value, path: &str) -> String {
    at(value, path)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn list_strings(value: Option<&Value>) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => {
                let s = ref_stem(s);
                if !s.is_empty() && !out.contains(&s) {
                    out.push(s);
                }
            }
            Value::Array(items) => items.iter().for_each(|i| walk(i, out)),
            Value::Object(map) => {
                for (k, child) in map {
                    if k != "$REF" {
                        walk(child, out);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(v) = value {
        walk(v, &mut out);
    }
    out
}

/// Slot items of every `slot_item_add` (`added`) and `slot_item_remove` (`removed`) action
/// under `value`, one entry per action.
fn slot_item_actions(value: &Value, added: &mut Vec<String>, removed: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            let kind = map
                .get("$REF")
                .and_then(Value::as_str)
                .map(ref_stem)
                .unwrap_or_default();
            let item = || ref_stem(map.get("slot_item").and_then(Value::as_str).unwrap_or(""));
            match kind.as_str() {
                "slot_item_add" if !item().is_empty() => added.push(item()),
                "slot_item_remove" if !item().is_empty() => removed.push(item()),
                _ => map
                    .values()
                    .for_each(|c| slot_item_actions(c, added, removed)),
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|c| slot_item_actions(c, added, removed)),
        _ => {}
    }
}

fn deep_strings(value: &Value, key: &str) -> Vec<String> {
    fn walk(v: &Value, key: &str, out: &mut Vec<String>) {
        match v {
            Value::Object(map) => {
                for (k, child) in map {
                    if k == key
                        && let Some(s) = child.as_str()
                    {
                        let s = ref_stem(s);
                        if !s.is_empty() && !out.contains(&s) {
                            out.push(s);
                        }
                        continue;
                    }
                    walk(child, key, out);
                }
            }
            Value::Array(items) => items.iter().for_each(|i| walk(i, key, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(value, key, &mut out);
    out
}

fn flatten_rows<'v>(value: &'v Value, out: &mut Vec<&'v Value>) {
    match value {
        Value::Array(items) => {
            for item in items {
                flatten_rows(item, out);
            }
        }
        Value::Object(map) => {
            let is_row = map.keys().any(|k| !k.starts_with("0x") && k != "$REF");
            if is_row {
                out.push(value);
            } else {
                for child in map.values() {
                    flatten_rows(child, out);
                }
            }
        }
        _ => {}
    }
}

fn loadout_of(doc: &Value) -> Vec<(String, f64)> {
    let mut rows = Vec::new();
    if let Some(list) = at(doc, "squad_loadout_ext/unit_list") {
        flatten_rows(list, &mut rows);
    }
    let mut out: Vec<(String, f64)> = Vec::new();
    for row in rows {
        let ebp = ref_stem(&text(row, "type"));
        if ebp.is_empty() {
            continue;
        }
        let n = num(row, "num").unwrap_or(1.0);
        if let Some(e) = out.iter_mut().find(|(s, _)| *s == ebp) {
            e.1 += n;
        } else {
            out.push((ebp, n));
        }
    }
    out
}

fn hardpoint_weapons(edoc: &Value) -> Vec<String> {
    let mut rows = Vec::new();
    if let Some(h) = at(edoc, "combat_ext/hardpoints") {
        flatten_rows(h.get("hardpoint").unwrap_or(h), &mut rows);
    }
    rows.iter()
        .filter(|r| r.get("weapon_table").is_some())
        .map(|r| {
            r.get("weapon_table")
                .map(|t| {
                    deep_strings(t, "weapon")
                        .into_iter()
                        .next()
                        .unwrap_or_default()
                })
                .unwrap_or_default()
        })
        .collect()
}

fn is_vehicle_type(t: &str) -> bool {
    matches!(
        t,
        "vehicle"
            | "tank"
            | "light_vehicle"
            | "heavy_vehicle"
            | "armour"
            | "armor"
            | "halftrack"
            | "light_armour"
            | "heavy_armour"
    )
}

fn round3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

pub(crate) fn ref_stem(raw: &str) -> String {
    let s = raw.trim();
    let last = s.rsplit(['\\', '/']).next().unwrap_or(s);
    last.trim_end_matches(".lua")
        .trim_end_matches(".rgd")
        .to_string()
}

fn stem_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".rgd").unwrap_or(name)
}

fn push_unique(out: &mut Vec<String>, value: String) {
    if !out.contains(&value) {
        out.push(value);
    }
}

/// Retail race folder of an army.
pub fn faction_code(f: Faction) -> &'static str {
    match f {
        Faction::Soviet => "soviet",
        Faction::Wehrmacht => "german",
        Faction::UsForces => "aef",
        Faction::Okw => "west_german",
        Faction::British => "british",
    }
}

pub(crate) fn faction_of_code(code: &str) -> Option<Faction> {
    match code {
        "soviet" => Some(Faction::Soviet),
        "german" => Some(Faction::Wehrmacht),
        "aef" => Some(Faction::UsForces),
        "west_german" => Some(Faction::Okw),
        "british" => Some(Faction::British),
        _ => None,
    }
}

fn faction_ord(code: &str) -> u8 {
    match code {
        "soviet" => 0,
        "german" => 1,
        "aef" => 2,
        "west_german" => 3,
        "british" => 4,
        _ => 9,
    }
}

fn faction_code_of_path(path: &str) -> Option<&'static str> {
    let parts: Vec<&str> = path.split('/').collect();
    let race = parts
        .iter()
        .position(|p| *p == "races")
        .and_then(|i| parts.get(i + 1))
        .or_else(|| parts.get(2))?;
    match *race {
        "soviet" => Some("soviet"),
        "german" => Some("german"),
        "aef" => Some("aef"),
        "west_german" => Some("west_german"),
        "british" => Some("british"),
        _ => None,
    }
}

fn faction_of_path(path: &str) -> Option<Faction> {
    faction_of_code(faction_code_of_path(path)?)
}

fn is_noise(path: &str) -> bool {
    path.starts_with("attrib/ai_")
        || [
            "/campaign/",
            "/sp/",
            "/scenario",
            "/test",
            "/dev/",
            "/theater_of_war/",
            "/tow/",
            "/fatality/",
        ]
        .iter()
        .any(|w| path.contains(w))
}

// ---------------------------------------------------------------------------------------
// Archetype classifiers (verbatim from the Stage 1 audit)
// ---------------------------------------------------------------------------------------

fn any(key: &str, words: &[&str]) -> bool {
    words.iter().any(|w| key.contains(w))
}

/// Ability archetype from the stem, English name and icon, plus the barrage flag.
pub(crate) fn classify_ability(
    key: &str,
    activation: &str,
    barrage: bool,
    vehicle: bool,
) -> &'static str {
    if any(
        key,
        &[
            "counter_barrage",
            "counter barrage",
            "counter_battery",
            "counter-battery",
            "counter battery",
        ],
    ) {
        return "barrage_counter_battery";
    }
    if any(
        key,
        &[
            "prioritiz",
            "prioritis",
            "vehicle_hold_fire",
            "free_fire",
            "free fire",
        ],
    ) {
        return "prioritize_vehicles";
    }
    if key.contains("repair") {
        return if vehicle
            || any(
                key,
                &["emergency", "critical", "crew_repair", "self_repair"],
            ) {
            "vehicle_self_repair"
        } else {
            "repair"
        };
    }
    if key.contains("propaganda") {
        return "barrage_propaganda";
    }
    if any(key, &["self_defense", "self defense", "nahvw"]) {
        return "grenade_frag";
    }
    if any(
        key,
        &[
            "strafe",
            "strafing",
            "il-2",
            "il_2",
            "air_strike",
            "airstrike",
            "bombing_run",
            "bomb_run",
            "recon_plane",
            "recon run",
            "loiter",
        ],
    ) {
        return "offmap_call_in";
    }
    let barrage = barrage || (key.contains("barrage") && !key.contains("hold"));
    if barrage {
        if key.contains("victor") {
            return "barrage_victor_target";
        }
        if key.contains("flare") {
            return "barrage_flare";
        }
        if any(key, &["white_phos", "white phos", "phosph", "_wp_"]) {
            return "barrage_white_phosphorus";
        }
        if key.contains("smoke") {
            return "barrage_smoke";
        }
        // Flame artillery leaves burning ground (Milestone 26): Walking Stuka napalm
        // (`walking_stuka_rocket_barrage_napalm_mp`), Crocodile flame burst, incendiary shells.
        if any(key, &["incendiary", "napalm", "flame"]) {
            return "barrage_incendiary";
        }
        if key.contains("creeping") {
            return "barrage_creeping";
        }
        if key.contains("airburst") {
            return "barrage_airburst";
        }
        if any(key, &["flame", "croc"]) {
            return "flame_burst";
        }
        if any(
            key,
            &[
                "rocket",
                "katyusha",
                "kaytusha",
                "werfer",
                "calliope",
                "mattress",
                "stuka",
                "wurfrahmen",
                "tulip",
            ],
        ) {
            return "barrage_rocket";
        }
        if any(key, &["centaur", "bofors", "weapon_burst", "suppressive"]) {
            return "suppressive_barrage";
        }
        return "barrage_he";
    }
    if any(key, &["hold_fire", "hold fire"]) {
        return "hold_fire";
    }
    if any(key, &["tripwire", "trip_flare", "trip flare", "trip-wire"]) {
        return "tripwire_flare";
    }
    if (key.contains("merge") && !key.contains("emergency")) || key.contains("reinforce_other") {
        return "merge";
    }
    if key.contains("vault") {
        return "vault";
    }
    if key.contains("satchel") {
        return "satchel_charge";
    }
    if any(key, &["molotov", "cocktail"]) {
        return "grenade_incendiary";
    }
    if any(
        key,
        &[
            "panzerfaust",
            "faust",
            "rpg-43",
            "rpg_43",
            "rpg43",
            "at_grenade",
            "at grenade",
            "anti_tank_grenade",
            "anti-tank grenade",
            "anti tank grenade",
            "sticky",
            "no_74",
            "no. 74",
            "rifle_at_",
            "m9a1",
            "panzer_grenade",
            "panzergranate",
        ],
    ) {
        return "at_grenade";
    }
    if any(
        key,
        &[
            "grenade",
            "mills",
            "gammon",
            "bundle",
            "stielhand",
            "pinapple",
            "pineapple",
            "rgd-33",
            "rgd_33",
            "rgd-5",
            "rgd_5",
            "f1_",
        ],
    ) && !key.contains("launcher")
    {
        if key.contains("smoke") {
            return "smoke_grenade";
        }
        if key.contains("incendiary") {
            return "grenade_incendiary";
        }
        if any(
            key,
            &[
                "rifle_grenade",
                "rifle grenade",
                "gewehr",
                "grenade_launcher",
                "m9_rifle",
            ],
        ) {
            return "rifle_grenade";
        }
        if any(key, &["bundle", "gammon"]) {
            return "grenade_bundle";
        }
        return "grenade_frag";
    }
    if any(
        key,
        &[
            "demolition",
            "demo_charge",
            "demo charge",
            "engineer_demo",
            "_demo_",
            "booby",
            "explosive_charge",
            "detonat",
            "_trap",
            " trap",
        ],
    ) {
        return "demolition_charge";
    }
    if any(key, &["mine", "minefield", "mines"])
        && !any(key, &["minesweeper", "sweeper", "determine"])
    {
        return "mine_laying";
    }
    if key.contains("smoke") {
        return if vehicle {
            "vehicle_smoke"
        } else {
            "smoke_grenade"
        };
    }
    if key.contains("flare") {
        return "flare";
    }
    if any(
        key,
        &[
            "destroy_cover",
            "destroy cover",
            "destroy_barrier",
            "destroy barrier",
            "wire_cutting",
            "wire cutters",
            "scuttle",
        ],
    ) {
        return "field_demolition";
    }
    if any(key, &["garrisoned_squad_facing", "direct face"]) {
        return "garrison_facing";
    }
    if any(key, &["equip_", "equip "]) {
        return "equip_weapon";
    }
    if any(
        key,
        &[
            "fragmentation",
            "assassinate",
            "petard",
            "spigot",
            "canister",
            "he_round",
            "he round",
            "he_shell",
            "high_explosive",
            "high explosive",
            "incendiary_round",
            "incendiary round",
            "incendiary_ammo",
            "incendiary rounds",
            "he_ammo",
            "airburst",
            "he shells",
            "he-shell",
            "shrapnel",
        ],
    ) {
        return "special_rounds_anti_infantry";
    }
    if any(
        key,
        &[
            "shell_shock",
            "shell shock",
            "crippling",
            "damage_engine",
            "hvap",
            "apcr",
            "armor_piercing",
            "armour_piercing",
            "armor piercing",
            "armour piercing",
            "armor-piercing",
            "ap_round",
            "ap round",
            "ap_ammo",
            "ap rounds",
            "weak_point",
            "weak point",
            "tungsten",
            "sabot",
            "apds",
            "piercing",
            "critical_shot",
            "critical shot",
            "stun_shot",
            "stun shot",
            "precision_shot",
            "precision shot",
            "tread",
            "immobiliz",
            "disabling",
            "accurate_shot",
        ],
    ) {
        return "special_rounds_anti_tank";
    }
    if any(key, &["incendiary", "flame", "flamethrower"]) {
        return "flame_attack";
    }
    if any(
        key,
        &[
            "button",
            "mark_target",
            "mark target",
            "mark_vehicle",
            "mark vehicle",
            "marked",
            "target_vehicle",
            "spot",
            "scope",
            "binocular",
            "recon",
            "sight",
            "observ",
            "reveal",
            "radio",
            "intel",
            "detect",
            "scout",
        ],
    ) {
        return "spotting_mark_target";
    }
    if any(
        key,
        &[
            "camo",
            "camouflage",
            "ambush",
            "infiltrat",
            "stealth",
            "prowl",
            "cautious",
            "hide",
            "concealed",
        ],
    ) {
        return "camouflage";
    }
    if any(key, &["repair", "maintenance", "salvage"]) {
        return "repair";
    }
    if any(
        key,
        &[
            "heal",
            "medkit",
            "medic",
            "first_aid",
            "first aid",
            "bandage",
            "aid_station",
            "triage",
        ],
    ) {
        return "heal";
    }
    if any(
        key,
        &[
            "pintle",
            "top_gunner",
            "coax",
            "mg_mode",
            "machine_gun_toggle",
        ],
    ) {
        return "pintle_mg";
    }
    if any(key, &["ramming", "_ram_", "ram_mp", "crush"]) {
        return "ram";
    }
    if any(key, &["secure mode", "point_capture", "secure_mode"]) {
        return "stance_toggle";
    }
    if any(
        key,
        &[
            "blitz",
            "overdrive",
            "emergency",
            "speed",
            "sprint",
            "oorah",
            "ura!",
            "fire_up",
            "fire up",
            "double_time",
            "double time",
            "flank",
            "full_throttle",
            "full throttle",
            "rush",
            "evasive",
            "smoke_and_run",
            "move_fast",
            "assault_move",
            "tactical assault",
            "maneuver",
            "hunt",
        ],
    ) {
        return "speed_burst";
    }
    if any(
        key,
        &[
            "handbrake",
            "hunker",
            "spearhead",
            "hull_down",
            "hull down",
            "hulldown",
            "lockdown",
            "lock_down",
            "brace",
            "dig_in",
            "dig in",
            "entrench",
            "firing_position",
            "firing position",
            "hit_the_dirt",
            "hit the dirt",
            "stand_fast",
            "stand fast",
            "setup",
            "deploy",
            "emplace",
            "fortify",
            "hold_the_line",
            "hold the line",
            "defensive",
            "assault_position",
        ],
    ) {
        return "stance_toggle";
    }
    if any(
        key,
        &[
            "supervise",
            "step_back",
            "step back",
            "on_me",
            "on me",
            "take_position",
            "take position",
            "inspire",
            "rally",
            "officer",
            "command",
            "tactics",
            "aura",
            "coordinat",
            "for_the_motherland",
            "motherland",
            "fear",
            "propaganda",
            "valor",
            "morale",
            "leader",
            "smoke_and",
            "fire_and_movement",
            "fire and movement",
            "artillery_officer",
            "requisition",
            "call",
        ],
    ) {
        return "officer_aura";
    }
    if any(
        key,
        &[
            "direct_fire",
            "direct fire",
            "tracking",
            "take_aim",
            "take aim",
            "covering_fire",
            "fire_superiority",
            "fire superiority",
            "reload",
            "suppress",
            "suppressive",
            "pin_down",
            "sustained",
            "focus",
            "barrage_fire",
            "concentrated",
            "overwatch",
            "volley",
            "marksman",
            "rapid_fire",
            "rapid fire",
            "fire_at_will",
            "aimed",
            "assault_fire",
        ],
    ) {
        return "fire_mode";
    }
    if any(
        key,
        &[
            "capture", "defuse", "decrew", "recrew", "abandon", "dismount", "bail", "unload",
            "load_", "put_away",
        ],
    ) {
        return "crew_utility";
    }
    if any(key, &["prioritiz", "prioritis", "target_priority"]) {
        return "prioritize_vehicles";
    }
    if any(
        key,
        &["convert", "construct", "hq", "headquarters", "truck"],
    ) {
        return "hq_deploy";
    }
    if activation == "passive" {
        return "passive_other";
    }
    "other"
}

fn classify_upgrade(key: &str) -> &'static str {
    if any(key, &["mobilize", "7_man", "seven"]) {
        return "upgrade_squad_size";
    }
    if any(
        key,
        &[
            "quad_", "quad .50", "quad50", "m17", "anti_air", "anti-air", "flak",
        ],
    ) {
        return "upgrade_aa_package";
    }
    if any(
        key,
        &[
            "veteran_squad_leader",
            "squad leader",
            "squad_leader",
            "veteran",
        ],
    ) {
        return "upgrade_veteran_leader";
    }
    if any(key, &["minesweeper", "sweeper", "hazard", "mine_detector"]) {
        return "upgrade_minesweeper";
    }
    if any(key, &["flame", "flammen"]) {
        return "upgrade_flamethrower";
    }
    if any(key, &["ambush", "camo", "camouflage"]) {
        return "upgrade_camouflage";
    }
    if any(
        key,
        &[
            "pintle",
            "top_gunner",
            "top gunner",
            "mg_upgrade",
            "mg42_pintle",
            "pintle_mg",
            "cupola",
            "vickers_k",
            "coax",
        ],
    ) {
        return "upgrade_pintle_mg";
    }
    if any(
        key,
        &[
            "skirt",
            "schuerzen",
            "armor_upgrade",
            "armour",
            "armor kit",
            "sandbag_armor",
            "applique",
            "track",
            "add_on_armor",
        ],
    ) {
        return "upgrade_vehicle_armor";
    }
    if any(key, &["commander", "panzer_commander", "hatch"]) {
        return "upgrade_vehicle_commander";
    }
    if any(key, &["scope", "optics", "spotting"]) {
        return "upgrade_optics";
    }
    if any(
        key,
        &[
            "ptrs",
            "schreck",
            "bazooka",
            "piat",
            "boys",
            "_at_",
            "anti-tank",
            "anti_tank",
            "panzerbuchse",
            "m1919a6_at",
        ],
    ) {
        return "upgrade_at_weapon";
    }
    if any(
        key,
        &[
            "lmg",
            "dp-28",
            "dp28",
            "bren",
            "m1919",
            "_bar",
            "bar_",
            "m1918",
            "browning",
            "mg34",
            "mg42",
            "light machine",
            "vickers",
        ],
    ) {
        return "upgrade_lmg";
    }
    if any(
        key,
        &[
            "ppsh",
            "mp40",
            "mp44",
            "stg",
            "thompson",
            "smg",
            "assault",
            "sten",
            "m3_grease",
            "cqc",
            "sub_machine",
            "submachine",
            "g43",
            "fg42",
            "rifle",
            "carbine",
            "sniper",
            "infrared",
        ],
    ) {
        return "upgrade_assault_weapon";
    }
    if any(key, &["medkit", "medic", "heal", "aid"]) {
        return "upgrade_medkit";
    }
    if any(key, &["grenade", "launcher"]) {
        return "upgrade_grenades";
    }
    if any(key, &["repair", "salvage", "heavy_squad", "heavy engineer"]) {
        return "upgrade_repair_package";
    }
    "upgrade_other"
}
