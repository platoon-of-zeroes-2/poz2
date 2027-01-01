//! Milestone 72: what a retail squad upgrade does, read from the archive and applied whole.
//!
//! An upgrade file lists its own actions (`upgrade_bag.actions`), and the squad and entity
//! blueprints react to it as well: a `requirement_action` in `squad_action_apply_ext` or
//! `action_apply_ext` whose requirement names the upgrade runs while the squad holds it.
//! That second half carries most of what the player reads on the tooltip: the Veteran Squad
//! Leader's extra soldier, Spotting Scopes' sight while halted, Mobilize Reserves' faster
//! fire from cover. [`read_effects`] collects both halves into [`UpgradeEffects`], and
//! [`SimWorld::m72_fit_effects`] / [`SimWorld::step_m72`] apply them.
//!
//! A modifier's `condition` follows the requirement beside the upgrade's: in cover, out of
//! cover, halted, out of combat. Body modifiers (speed, sight, armor, health, turn rate)
//! change the squad's fields while they hold; weapon and squad modifiers are combined into
//! [`crate::Squad::upgrade_mods`], which [`crate::Squad::vet_mods`] folds into the
//! veterancy modifiers every shot already reads.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::abilities::ability_effects::Disarm;
use crate::stats::{VetAbilityMod, VetRankModifiers};
use crate::{CoverLevel, SIM_DT, SIM_TICK_HZ, SimWorld, Squad, SquadId};

/// When a modifier of an upgrade holds (retail requirement beside the upgrade's own).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum UpgradeCondition {
    #[default]
    Always,
    /// `required_in_cover` (light, heavy, garrison).
    InCover,
    /// `required_not(required_in_cover)`.
    OutOfCover,
    /// `required_in_state not_moving`, after the action's 1.5 s delay.
    Stationary,
    /// `required_not(required_in_state in_combat_since 10)`.
    OutOfCombat,
}

impl UpgradeCondition {
    fn bit(self) -> u8 {
        match self {
            Self::Always => 0,
            Self::InCover => 1,
            Self::OutOfCover => 2,
            Self::Stationary => 4,
            Self::OutOfCombat => 8,
        }
    }

    /// Whether it holds under the squad's current condition bits.
    fn holds(self, mask: u8) -> bool {
        self.bit() & mask == self.bit()
    }

    fn is_always(&self) -> bool {
        *self == Self::Always
    }
}

/// One retail modifier an upgrade applies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpgradeModifier {
    /// Modifier file stem (`sight_radius_modifier`).
    pub name: String,
    /// `usage_type` `addition` (else a multiplication).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub add: bool,
    pub value: f32,
    /// `target_type_name` of an `apply_to_ability` modifier: the ability it reaches.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ability: String,
    #[serde(default, skip_serializing_if = "UpgradeCondition::is_always")]
    pub condition: UpgradeCondition,
}

impl UpgradeModifier {
    /// A modifier that always holds.
    pub(crate) fn plain(name: &str, add: bool, value: f32) -> Self {
        Self {
            name: name.to_string(),
            add,
            value,
            ability: String::new(),
            condition: UpgradeCondition::Always,
        }
    }
}

/// Everything an upgrade does to its squad besides handing out slot items.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UpgradeEffects {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modifiers: Vec<UpgradeModifier>,
    /// Soldiers `add_to_squad_loadout_action` adds to the squad.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub soldiers_added: u8,
    /// Weapons `change_weapon` / `add_weapon` puts on the unit's own hardpoints, in
    /// hardpoint order: every soldier's new gun, or a half-track's two flamethrowers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guns: Vec<String>,
    /// Weapons its `slot_item_remove` actions take back (the Tank Hunters hand in their
    /// Boys rifles for PIATs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weapons_removed: Vec<String>,
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

impl UpgradeEffects {
    pub fn is_empty(&self) -> bool {
        self.modifiers.is_empty()
            && self.soldiers_added == 0
            && self.guns.is_empty()
            && self.weapons_removed.is_empty()
    }

    fn push(&mut self, m: UpgradeModifier) {
        // Several entities of one squad list the same modifier, each for itself.
        if !self.modifiers.contains(&m) {
            self.modifiers.push(m);
        }
    }
}

/// Spotting Scopes, and their sight on most vehicles (`sight_radius_modifier`).
pub const OPTICS_UPGRADE: &str = "vehicles_optics";
pub const OPTICS_SIGHT_MULT: f32 = 2.0;
/// The Wehrmacht 251's flame projectors: its passengers climb out for good
/// (`enable_hold_action switch_on false`).
pub const FLAME_HALFTRACK_UPGRADE: &str = "sdkfz_251_halftrack_flammpanzerwagen_upgrade_mp";
/// Seconds a vehicle must stand still before its scopes extend its sight (`delay` 1.5).
pub const STATIONARY_DELAY_SECS: f32 = 1.5;
/// Seconds without a shot fired or taken that count as out of combat (`in_combat_since`).
pub const OUT_OF_COMBAT_SECS: f32 = 10.0;
/// Upgrades an entity lists that are no squad's kit button: the shell selectors and the
/// second tube of the British mortar emplacement, which the sim fields as a field defense
/// ([`crate::FieldDefenseKind::MortarPit`]) and sells on the pit's own card (Milestone 74,
/// [`crate::SimCommand::UpgradeMortarPit`]).
fn is_marker_upgrade(stem: &str) -> bool {
    stem.starts_with("ability_lock_out_") || stem == "mortar_pit_second_mortar"
}

/// Whether `stem`, listed on an entity's `upgrade_ext.standard_upgrades`, is a kit button
/// (BUG-340). The M5's Quad .50 and the Universal Carrier's packages keep their own buttons
/// (Milestones 53 and 56).
pub fn entity_upgrade_is_kit_button(stem: &str) -> bool {
    !crate::vehicles::quad_halftrack::is_m5_quad_stem(stem)
        && !crate::vehicles::universal_carrier::is_uc_upgrade_stem(stem)
        && !is_marker_upgrade(stem)
}

// ---------------------------------------------------------------------------------------
// Reading the archive
// ---------------------------------------------------------------------------------------

/// What a requirement tree asks, as far as upgrades are concerned: a conjunction.
#[derive(Debug, Clone, Default)]
struct Literals {
    upgrades: Vec<String>,
    condition: UpgradeCondition,
    /// Something the sim does not evaluate stands beside it (kept, never blocking) or the
    /// upgrade must be absent (never applies).
    impossible: bool,
}

fn kind_of(map: &serde_json::Map<String, Value>) -> String {
    map.get("$REF")
        .and_then(Value::as_str)
        .map(crate::squad_kits::ref_stem)
        .unwrap_or_default()
}

fn str_of<'a>(map: &'a serde_json::Map<String, Value>, key: &str) -> &'a str {
    map.get(key).and_then(Value::as_str).unwrap_or("")
}

fn truthy(map: &serde_json::Map<String, Value>, key: &str) -> bool {
    map.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Collect the literals of requirement tree `v`. Under an odd number of `required_not`
/// (`neg`) an any-of list is a conjunction of its negated parts, so the Tank Hunter's
/// `not (Boys rifle or in cover or not PIATs)` reads as "PIATs, out of cover".
fn walk_requirement(v: &Value, neg: bool, out: &mut Literals) {
    match v {
        Value::Object(map) => match kind_of(map).as_str() {
            "required_not" => {
                map.iter()
                    .filter(|(k, _)| *k != "$REF")
                    .for_each(|(_, c)| walk_requirement(c, !neg, out));
            }
            "required_squad_upgrade" | "required_entity_upgrade" | "required_squad_upgrade_v2" => {
                let present = map
                    .get("is_present")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let stem = str_of(map, "upgrade_name").to_ascii_lowercase();
                if stem.is_empty() {
                } else if present != neg {
                    out.upgrades.push(stem);
                } else {
                    out.impossible = true;
                }
            }
            "required_in_cover" => {
                out.condition = if neg {
                    UpgradeCondition::OutOfCover
                } else {
                    UpgradeCondition::InCover
                };
            }
            "required_in_state" => {
                let since = map
                    .get("in_combat_since")
                    .and_then(Value::as_f64)
                    .unwrap_or(-1.0);
                if truthy(map, "not_moving") && !neg {
                    out.condition = UpgradeCondition::Stationary;
                } else if since >= 0.0 && neg {
                    out.condition = UpgradeCondition::OutOfCombat;
                } else if truthy(map, "garrisoned")
                    && !neg
                    && out.condition == UpgradeCondition::Always
                {
                    out.condition = UpgradeCondition::InCover;
                }
            }
            _ => map
                .iter()
                .filter(|(k, _)| *k != "$REF")
                .for_each(|(_, c)| walk_requirement(c, neg, out)),
        },
        Value::Array(items) => items.iter().for_each(|c| walk_requirement(c, neg, out)),
        _ => {}
    }
}

/// Soldiers `(entity stem, count)` a tree of actions adds, beside its other effects.
struct Walk<'a> {
    /// The upgrade whose effects are collected.
    upgrade: &'a str,
    effects: UpgradeEffects,
    added: Vec<String>,
    /// `(hardpoint, weapon)` of every gun swap.
    guns: Vec<(u8, String)>,
}

impl Walk<'_> {
    /// `active`: the actions here run because the squad holds the upgrade.
    fn actions(&mut self, v: &Value, active: bool, condition: UpgradeCondition) {
        let map = match v {
            Value::Array(items) => {
                items
                    .iter()
                    .for_each(|c| self.actions(c, active, condition));
                return;
            }
            Value::Object(map) => map,
            _ => return,
        };
        let kind = kind_of(map);
        let raw_ref = str_of(map, "$REF").replace('\\', "/").to_ascii_lowercase();
        if raw_ref.starts_with("modifiers/") {
            if active {
                self.modifier(map, &kind, condition);
            }
            return;
        }
        match kind.as_str() {
            "requirement_action" => {
                let mut lit = Literals::default();
                if let Some(r) = map.get("requirement_table") {
                    walk_requirement(r, false, &mut lit);
                }
                if lit.impossible {
                    return;
                }
                let names_it = lit.upgrades.iter().any(|u| u == self.upgrade);
                // Another upgrade is asked for too: not this one's effect alone.
                let other = lit.upgrades.iter().any(|u| u != self.upgrade);
                let cond = if lit.condition == UpgradeCondition::Always {
                    condition
                } else {
                    lit.condition
                };
                if let Some(a) = map.get("action_table") {
                    self.actions(a, (active || names_it) && !other, cond);
                }
            }
            "add_to_squad_loadout_action" if active => {
                let n = map
                    .get("count")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    .clamp(0.0, 8.0) as u8;
                self.effects.soldiers_added = self.effects.soldiers_added.saturating_add(n);
                self.added.push(
                    crate::squad_kits::ref_stem(str_of(map, "unit_type")).to_ascii_lowercase(),
                );
            }
            "change_weapon" | "add_weapon" if active => {
                let hp = map
                    .get("hardpoint")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    .clamp(1.0, 255.0) as u8;
                let weapon = map.get("weapon").map_or("", |w| {
                    w.as_str()
                        .or_else(|| w.get("weapon").and_then(Value::as_str))
                        .unwrap_or("")
                });
                let weapon = crate::squad_kits::ref_stem(weapon).to_ascii_lowercase();
                let gun = (hp, weapon);
                if !gun.1.is_empty()
                    && !crate::vehicles::vehicle_secondary_weapons::is_dummy_weapon_stem(&gun.1)
                    && !self.guns.contains(&gun)
                {
                    self.guns.push(gun);
                }
            }
            "change_move_data_action" if active => {
                for (key, name) in [
                    ("acceleration_multiplier", "acceleration_multiplier"),
                    ("deceleration_multiplier", "deceleration_multiplier"),
                ] {
                    if let Some(v) = map
                        .get(key)
                        .and_then(Value::as_f64)
                        .filter(|v| *v > 0.0 && (*v - 1.0).abs() > 1e-3)
                    {
                        self.effects.push(UpgradeModifier {
                            name: name.to_string(),
                            add: false,
                            value: round3(v),
                            ability: String::new(),
                            condition,
                        });
                    }
                }
            }
            _ => map
                .iter()
                .filter(|(k, _)| *k != "$REF")
                .for_each(|(_, c)| self.actions(c, active, condition)),
        }
    }

    fn modifier(
        &mut self,
        map: &serde_json::Map<String, Value>,
        name: &str,
        condition: UpgradeCondition,
    ) {
        let Some(value) = map.get("value").and_then(Value::as_f64) else {
            return;
        };
        let usage = str_of(map, "usage_type");
        let target = str_of(map, "target_type_name");
        let to_ability = str_of(map, "application_type") == "apply_to_ability";
        // Other hardpoints than the modeled one keep their own numbers.
        if str_of(map, "application_type") == "apply_to_weapon"
            && !matches!(target, "" | "hardpoint_01")
        {
            return;
        }
        if usage == "enable" || !models_modifier(name) {
            return;
        }
        self.effects.push(UpgradeModifier {
            name: name.to_string(),
            add: usage == "addition",
            value: round3(value),
            ability: if to_ability {
                target.to_string()
            } else {
                String::new()
            },
            condition,
        });
    }
}

fn round3(v: f64) -> f32 {
    ((v * 1000.0).round() / 1000.0) as f32
}

/// Retail modifiers the sim has a number for.
fn models_modifier(name: &str) -> bool {
    matches!(
        name,
        "accuracy_weapon_modifier"
            | "received_accuracy_modifier"
            | "received_damage_modifier"
            | "cooldown_weapon_modifier"
            | "reload_weapon_modifier"
            | "damage_weapon_modifier"
            | "weapon_penetration_modifier"
            | "penetration_weapon_modifier"
            | "range_weapon_modifier"
            | "weapon_suppression_modifier"
            | "armor_modifier"
            | "health_maximum_modifier"
            | "health_regeneration_modifier"
            | "speed_maximum_modifier"
            | "rotation_speed_modifier"
            | "sight_radius_modifier"
            | "detect_global_camouflage_radius"
            | "capture_rate_squad_modifier"
            | "capture_revert_rate_squad_modifier"
            | "squad_cost_manpower_modifier"
            | "received_experience_squad_modifier"
            | "ability_cost_munition_multiplier"
            | "ability_recharge_time_modifier"
            | "construction_rate"
    )
}

/// What upgrade `stem` does to a squad: its own `upgrade_bag.actions` plus the reactions in
/// the squad's and its entities' blueprints. `soldier` reads the blueprint of a soldier the
/// upgrade adds (an attached medic heals the whole squad).
pub(crate) fn read_effects(
    stem: &str,
    upgrade: &Value,
    squad: &Value,
    entities: &[std::rc::Rc<Value>],
    mut soldier: impl FnMut(&str) -> Option<std::rc::Rc<Value>>,
) -> UpgradeEffects {
    let walk = || Walk {
        upgrade: stem,
        effects: UpgradeEffects::default(),
        added: Vec::new(),
        guns: Vec::new(),
    };
    let mut w = walk();
    if let Some(a) = upgrade.get("upgrade_bag").and_then(|b| b.get("actions")) {
        w.actions(a, true, UpgradeCondition::Always);
    }
    if let Some(a) = squad.get("squad_action_apply_ext") {
        w.actions(a, false, UpgradeCondition::Always);
    }
    for e in entities {
        if let Some(a) = e.get("action_apply_ext") {
            w.actions(a, false, UpgradeCondition::Always);
        }
    }
    w.guns.sort();
    w.effects.guns = std::mem::take(&mut w.guns)
        .into_iter()
        .map(|g| g.1)
        .collect();
    let added = std::mem::take(&mut w.added);
    for unit in added {
        // Only what he does for the whole squad (`apply_to_squad` regeneration).
        if let Some(doc) = soldier(&unit)
            && let Some(a) = doc.get("action_apply_ext")
        {
            let mut s = walk();
            s.actions(a, true, UpgradeCondition::Always);
            for m in s
                .effects
                .modifiers
                .into_iter()
                .filter(|m| m.name == "health_regeneration_modifier")
            {
                w.effects.push(m);
            }
        }
    }
    // Retail forgot the scopes' sight on six vehicles that sell them (both Tigers, the
    // Command Panther, the OKW Ostwind, the 221, the 234): they cost munitions and do
    // nothing. Here they work as on every other vehicle (BUG-343, a deliberate deviation).
    if stem == OPTICS_UPGRADE && w.effects.modifiers.is_empty() {
        w.effects.push(UpgradeModifier {
            name: "sight_radius_modifier".into(),
            add: false,
            value: OPTICS_SIGHT_MULT,
            ability: String::new(),
            condition: UpgradeCondition::Stationary,
        });
    }
    w.effects
}

// ---------------------------------------------------------------------------------------
// Applying
// ---------------------------------------------------------------------------------------

/// Fold `m` into the modifiers every shot reads; body modifiers are [`apply_body`]'s.
fn fold_modifier(m: &UpgradeModifier, dst: &mut VetRankModifiers) {
    let v = m.value;
    if !m.ability.is_empty() {
        let mut a = VetAbilityMod::new(&m.ability);
        match (m.name.as_str(), m.add) {
            ("ability_cost_munition_multiplier", _) => a.cost_mun_mult = v,
            ("ability_recharge_time_modifier", true) => a.recharge_add = v,
            ("ability_recharge_time_modifier", false) => a.recharge_mult = v,
            _ => return,
        }
        dst.ability_mod_mut(&m.ability).combine(&a);
        return;
    }
    match (m.name.as_str(), m.add) {
        ("accuracy_weapon_modifier", false) => dst.accuracy_mult *= v,
        ("received_accuracy_modifier", false) => dst.received_accuracy_mult *= v,
        ("received_damage_modifier", false) => dst.received_damage_mult *= v,
        ("cooldown_weapon_modifier", false) => dst.cooldown_mult *= v,
        ("reload_weapon_modifier", false) => dst.reload_mult *= v,
        ("damage_weapon_modifier", false) => dst.damage_mult *= v,
        ("damage_weapon_modifier", true) => dst.damage_add += v,
        ("weapon_penetration_modifier" | "penetration_weapon_modifier", false) => {
            dst.penetration_mult *= v
        }
        ("range_weapon_modifier", false) => dst.range_mult *= v,
        ("range_weapon_modifier", true) => dst.range_add += v,
        ("weapon_suppression_modifier", false) => dst.suppression_mult *= v,
        ("detect_global_camouflage_radius", true) => dst.detect_camo_add += v,
        ("detect_global_camouflage_radius", false) => dst.detect_camo_mult *= v,
        ("capture_rate_squad_modifier", false) => dst.capture_rate_mult *= v,
        ("capture_revert_rate_squad_modifier", false) => dst.capture_revert_rate_mult *= v,
        ("squad_cost_manpower_modifier", false) => dst.squad_cost_mp_mult *= v,
        ("received_experience_squad_modifier", false) => dst.received_xp_mult *= v,
        ("capture_rate_squad_modifier", true) => dst.capture_rate_mult *= 1.0 + v,
        ("capture_revert_rate_squad_modifier", true) => dst.capture_revert_rate_mult *= 1.0 + v,
        ("weapon_burst_length_modifier", false) => dst.burst_length_mult *= v,
        ("weapon_scatter_modifier", false) => dst.scatter_mult *= v,
        ("horizontal_speed_weapon_modifier", false) => dst.turret_traverse_mult *= v,
        ("weapon_suppression_modifier", true) => dst.live.suppression_add += v,
        (crate::abilities::ability_effects::COAX_SUPP, true) => dst.live.secondary_suppression_add += v,
        ("weapon_penetration_modifier", true) => dst.live.penetration_add += v,
        ("posture_speed_modifier", true) => dst.live.speed_add += v,
        ("received_suppression_squad_modifier", false) => dst.live.received_suppression_mult *= v,
        _ => {}
    }
}

/// Everything a part of an ability changes, body and weapons, as one set of modifiers: what a
/// unit's figures come to while it runs.
pub(crate) fn modifiers_of(part: &crate::abilities::ability_effects::Part) -> VetRankModifiers {
    let mut all = VetRankModifiers::default();
    for m in crate::abilities::ability_effects::part_modifiers(part) {
        fold_modifier(&m, &mut all);
        let v = m.value;
        match (m.name.as_str(), m.add) {
            ("armor_modifier", false) => all.armor_mult *= v,
            ("armor_modifier", true) => all.armor_add += v,
            ("speed_maximum_modifier", false) => all.speed_mult *= v,
            ("speed_maximum_modifier", true) => all.live.speed_add += v,
            ("rotation_speed_modifier", false) => all.rotation_mult *= v,
            ("acceleration_multiplier", false) => all.acceleration_mult *= v,
            ("deceleration_multiplier", false) => all.deceleration_mult *= v,
            ("sight_radius_modifier", false) => all.sight_mult *= v,
            ("sight_radius_modifier", true) => all.sight_add += v,
            ("health_maximum_modifier", false) => all.max_hp_mult *= v,
            ("health_maximum_modifier", true) => all.bonus_hp += v,
            _ => {}
        }
    }
    all
}

/// Switch a body modifier on or off on the squad's own fields.
pub(crate) fn apply_body(m: &UpgradeModifier, sq: &mut Squad, on: bool) {
    let k = if on { m.value } else { 1.0 / m.value.max(1e-3) };
    let d = if on { m.value } else { -m.value };
    match (m.name.as_str(), m.add) {
        ("armor_modifier", false) => {
            sq.armor_front *= k;
            sq.armor_rear *= k;
        }
        ("armor_modifier", true) => {
            sq.armor_front = (sq.armor_front + d).max(0.0);
            sq.armor_rear = (sq.armor_rear + d).max(0.0);
        }
        ("speed_maximum_modifier", false) => sq.speed *= k,
        ("speed_maximum_modifier", true) => sq.speed += d,
        ("rotation_speed_modifier", false) => sq.rotation_rate_rad *= k,
        ("acceleration_multiplier", false) => sq.acceleration *= k,
        ("deceleration_multiplier", false) => sq.deceleration *= k,
        ("sight_radius_modifier", false) => sq.vision_radius *= k,
        ("sight_radius_modifier", true) => sq.vision_radius = (sq.vision_radius + d).max(0.0),
        ("health_maximum_modifier", add) => {
            let full = if add {
                sq.hp_per_model + d
            } else {
                sq.hp_per_model * k
            };
            let grow = |hp: f32| if add { hp + d } else { hp * k };
            sq.hp_per_model = full.max(1.0);
            for hp in &mut sq.model_hps {
                *hp = grow(*hp).max(1.0);
            }
            sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(sq.hp_per_model);
        }
        _ => {}
    }
}

/// Take back the weapons an upgrade's `slot_item_remove` names, before it hands out its own
/// (the Fallschirmjäger give up two FG 42s for four).
pub(crate) fn take_back_weapons(sq: &mut Squad, removed: &[String]) {
    let held = |sq: &Squad| sq.slot_weapons.iter().map(|s| s.item_slots).sum::<u8>();
    let before = held(sq);
    sq.slot_weapons
        .retain(|s| !removed.contains(&s.weapon.weapon_stem));
    sq.laid_down
        .retain(|s| !removed.contains(&s.weapon.weapon_stem));
    sq.weapon_slots_used = sq.weapon_slots_used.saturating_sub(before - held(sq));
}

/// Add `n` soldiers to the squad, on the field at once.
pub(crate) fn add_soldiers(sq: &mut Squad, n: u8) {
    for _ in 0..n {
        sq.max_models += 1;
        sq.models += 1;
        sq.model_hps.push(sq.hp_per_model);
        while sq.slot_offsets.len() < sq.models as usize {
            let k = sq.slot_offsets.len() as f32;
            sq.slot_offsets
                .push(((k * 1.3).psin() * 1.6, (k * 1.3).pcos() * 1.6));
        }
    }
    sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(sq.hp_per_model);
}

impl Squad {
    /// `received_suppression_squad_modifier` of the abilities running on it.
    pub(crate) fn received_suppression_mult(&self) -> f32 {
        self.upgrade_mods
            .as_ref()
            .map_or(1.0, |m| m.live.received_suppression_mult)
    }

    /// An ability has its weapons switched off (`enable_weapon_modifier`): Recon Mode, a
    /// crew changing shells.
    pub(crate) fn is_disarmed(&self) -> bool {
        self.upgrade_mods.as_ref().is_some_and(|m| m.live.disarmed)
    }

    pub(crate) fn secondaries_disarmed(&self) -> bool {
        self.upgrade_mods
            .as_ref()
            .is_some_and(|m| m.live.secondaries_disarmed)
    }

    /// Experience this squad earns relative to a stock one (`received_experience_squad_modifier`
    /// of the upgrades it holds).
    pub fn xp_gain_mult(&self) -> f32 {
        self.upgrade_mods
            .as_ref()
            .map_or(1.0, |m| m.received_xp_mult)
    }
}

impl SimWorld {
    /// Apply everything upgrade `fx` does the moment it is fitted: soldiers, a new primary
    /// weapon and the modifiers that always hold. The conditional ones follow each tick.
    pub(crate) fn m72_fit_effects(&mut self, squad_id: SquadId, fx: &UpgradeEffects) {
        // The guns not already on a secondary mount of their own replace the modeled one.
        let gun = self.squads.get(&squad_id).and_then(|sq| {
            fx.guns.iter().find(|g| {
                !sq.secondary_weapons
                    .iter()
                    .any(|s| s.required_upgrade.is_some() && s.weapon_stem == **g)
            })
        });
        let weapon = gun.and_then(|g| Some((g, self.stats.slot_weapon(g)?)));
        let mask = self
            .m23
            .squads
            .get(&squad_id)
            .map_or(0, |s| s.upgrade_conditions);
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        for m in fx.modifiers.iter().filter(|m| m.condition.holds(mask)) {
            apply_body(m, sq, true);
        }
        add_soldiers(sq, fx.soldiers_added);
        if !fx.guns.is_empty() && sq.role.is_vehicle() {
            // Retail `apply_crew_action` removal: the old guns' gunners climb out.
            sq.secondary_weapons
                .retain(|s| s.required_upgrade.is_some());
        }
        if let Some((stem, mut w)) = weapon {
            if w.weapon_stem.is_empty() {
                w.weapon_stem = stem.clone();
            }
            sq.bulletin_mods.apply_weapon(&mut w);
            for mods in &sq.bulletin_weapon_types {
                mods.apply(stem, &mut w);
            }
            sq.mag_remaining = w.mag_size.max(1);
            if sq.base_weapon.is_some() {
                sq.base_weapon = Some(w.clone());
            }
            sq.weapon = w;
        }
        self.m72_refresh_mods(squad_id);
    }

    /// Effects of every upgrade the squad holds, in stem order.
    fn m72_held_effects(&self, squad_id: SquadId) -> Vec<UpgradeEffects> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        let (Some(kit), Some(state)) = (self.squad_kit(sq), self.m23.squads.get(&squad_id)) else {
            return Vec::new();
        };
        state
            .installed_kit_upgrades
            .iter()
            .filter_map(|u| kit.upgrade(u))
            .map(|u| u.effects.clone())
            .filter(|e| !e.is_empty())
            .collect()
    }

    /// Recombine the weapon and squad modifiers of the held upgrades and running abilities.
    pub(crate) fn m72_refresh_mods(&mut self, squad_id: SquadId) {
        let mask = self
            .m23
            .squads
            .get(&squad_id)
            .map_or(0, |s| s.upgrade_conditions);
        let mut mods = VetRankModifiers::default();
        let mut any = false;
        for fx in self.m72_held_effects(squad_id) {
            for m in fx.modifiers.iter().filter(|m| m.condition.holds(mask)) {
                fold_modifier(m, &mut mods);
                any = true;
            }
        }
        for (key, buff) in self
            .m23
            .squads
            .get(&squad_id)
            .map(|s| &s.active_buffs)
            .into_iter()
            .flatten()
        {
            let Some(p) = crate::abilities::ability_effects::part_of_key(key) else {
                continue;
            };
            any = true;
            mods.live.disarmed |= matches!(p.disarm, Disarm::Main | Disarm::All);
            mods.live.secondaries_disarmed |= matches!(p.disarm, Disarm::Secondaries | Disarm::All);
            if buff.delay_secs <= 0.0 {
                for m in crate::abilities::ability_effects::part_modifiers(p) {
                    fold_modifier(&m, &mut mods);
                    mods.live.captures |= m.name == "capture_rate_squad_modifier";
                }
            }
        }
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.upgrade_mods = any.then(|| Box::new(mods));
        }
    }

    /// Per tick: switch the conditional modifiers as squads take cover, halt or leave
    /// combat, and let an attached medic heal.
    pub(crate) fn step_m72(&mut self) {
        let holders: Vec<SquadId> = self
            .m23
            .squads
            .iter()
            .filter(|(_, s)| !s.installed_kit_upgrades.is_empty())
            .map(|(id, _)| *id)
            .collect();
        let delay = (STATIONARY_DELAY_SECS * SIM_TICK_HZ as f32).round() as u16;
        let calm = (OUT_OF_COMBAT_SECS * SIM_TICK_HZ as f32) as u64;
        for id in holders {
            let held = self.m72_held_effects(id);
            if !held.iter().any(|fx| {
                fx.modifiers
                    .iter()
                    .any(|m| !m.condition.is_always() || m.name == "health_regeneration_modifier")
            }) {
                continue;
            }
            let tick = self.tick;
            let (Some(sq), Some(state)) = (self.squads.get_mut(&id), self.m23.squads.get_mut(&id))
            else {
                continue;
            };
            let halted = sq.waypoints.is_empty()
                && sq.target_pos.is_none()
                && sq.cur_speed <= 0.2
                && !sq.retreating;
            state.halted_ticks = if halted {
                state.halted_ticks.saturating_add(1)
            } else {
                0
            };
            let in_cover = sq.cover != CoverLevel::Open || sq.garrisoned_in.is_some();
            let mut mask = if in_cover {
                UpgradeCondition::InCover.bit()
            } else {
                UpgradeCondition::OutOfCover.bit()
            };
            if state.halted_ticks >= delay {
                mask |= UpgradeCondition::Stationary.bit();
            }
            if sq
                .last_combat_tick
                .is_none_or(|t| tick.saturating_sub(t) >= calm)
            {
                mask |= UpgradeCondition::OutOfCombat.bit();
            }
            let was = state.upgrade_conditions;
            if mask != was {
                state.upgrade_conditions = mask;
                for m in held.iter().flat_map(|fx| &fx.modifiers) {
                    match (m.condition.holds(was), m.condition.holds(mask)) {
                        (false, true) => apply_body(m, sq, true),
                        (true, false) => apply_body(m, sq, false),
                        _ => {}
                    }
                }
            }
            let regen: f32 = held
                .iter()
                .flat_map(|fx| &fx.modifiers)
                .filter(|m| {
                    m.name == "health_regeneration_modifier" && m.add && m.condition.holds(mask)
                })
                .map(|m| m.value)
                .sum();
            if regen > 0.0 && sq.models > 0 {
                let full = sq.hp_per_model;
                for hp in &mut sq.model_hps {
                    if *hp < full {
                        *hp = (*hp + regen * crate::abilities::ability_orders::REGEN_PER_SEC * SIM_DT).min(full);
                    }
                }
                sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
            }
            if mask != was {
                self.m72_refresh_mods(id);
            }
        }
    }
}
