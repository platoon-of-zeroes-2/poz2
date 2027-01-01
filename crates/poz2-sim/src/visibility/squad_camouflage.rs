//! What a squad's own files say about its camouflage: when it is hidden, how soon it hides
//! again after firing, how near an enemy finds it and what its first shot out of hiding does.
//!
//! * [`CamoRule`]: one ability that switches `camouflage_enable`. Some are always there and go
//!   by the cover the squad stands in, others are an order (a tank's ambush, a gun's net).
//! * [`SquadCamouflage`]: `camouflage_ext` of the squad's first soldier, hull or gun.
//!
//! Both are part of the squad's card ([`crate::squad_kits`]), so `retail_squad_kits.json` holds
//! them for worlds without the game; `regenerate_offline_kit_table` rewrites it.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::requirements::Requirement;
use crate::squad_kits::{ref_stem, RetailAbilitySpec, RetailSquadKit};
use crate::squads::ambush_camouflage::{ambush_camo_squad, AMBUSH_ABILITY};
use crate::visibility::camouflage::CamoProfile;
use crate::{is_commando_squad, CoverLevel, SimWorld, Squad, SquadId, SquadRole, SquadUpgrade, SIM_TICK_HZ};

/// Within this speed a squad stands still (m/s).
const STILL_SPEED: f32 = 0.25;
/// A `weapon_penetration_modifier` that adds this much goes through anything.
pub(crate) const PIERCES_ALL: f32 = 1_000.0;

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}
fn is_one(v: &f32) -> bool {
    *v == 1.0
}
fn one() -> f32 {
    1.0
}
fn is_false(v: &bool) -> bool {
    !v
}
fn no_rank(v: &u8) -> bool {
    *v == 0
}

/// When an ability keeps its squad camouflaged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CamoRule {
    /// Out of combat this long (`in_combat_since`, s).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub calm_secs: f32,
    /// Only in light or heavy cover (`required_in_cover`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub covered: bool,
    /// How long it lasts after the squad left cover (s).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub grace_secs: f32,
    /// Only while the squad stands still (`not_moving`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub still: bool,
    /// The crew needs this long after the order (`delay`, s).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub start_secs: f32,
    /// `speed_maximum_modifier` while `camouflaged`.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub hidden_speed: f32,
    /// The order keeps it where it stands: `move_enable_modifier` -1, or for an assault gun
    /// `facing_only_enable`, which lets it turn.
    #[serde(default, skip_serializing_if = "is_false")]
    pub planted: bool,
    /// Its other guns, or its crew's rifles, do not open fire by themselves while it is hidden
    /// (`auto_target_enable_weapon_modifier` -1).
    #[serde(default, skip_serializing_if = "is_false")]
    pub others_silent: bool,
    /// `detect_global_camouflage_radius` while it is calm enough to hide.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub sense_mult: f32,
    /// Gone from this rank on (`required_not` of a `required_squad_veterancy`), 0 for never.
    #[serde(default, skip_serializing_if = "no_rank")]
    pub until_vet: u8,
}

impl Default for CamoRule {
    fn default() -> Self {
        Self {
            calm_secs: 0.0,
            covered: false,
            grace_secs: 0.0,
            still: false,
            start_secs: 0.0,
            hidden_speed: 1.0,
            planted: false,
            others_silent: false,
            sense_mult: 1.0,
            until_vet: 0,
        }
    }
}

/// One of the `first_strike_actions`: what the shot out of hiding, and those of the next
/// seconds, do better.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FirstStrike {
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub accuracy: f32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub damage: f32,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub penetration: f32,
    /// No armour stops it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub pierces: bool,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub reload: f32,
    /// How long (s).
    pub secs: f32,
    /// Only after so many seconds out of combat...
    #[serde(default, skip_serializing_if = "is_zero")]
    pub calm_secs: f32,
    /// ...standing still...
    #[serde(default, skip_serializing_if = "is_false")]
    pub still: bool,
    /// ...from this rank on...
    #[serde(default, skip_serializing_if = "no_rank")]
    pub vet: u8,
    /// ...with this upgrade...
    #[serde(default, skip_serializing_if = "Requirement::is_empty")]
    pub requires: Requirement,
    /// ...and for this weapon alone (`required_active_weapon`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub weapon: String,
}

impl Default for FirstStrike {
    fn default() -> Self {
        Self {
            accuracy: 1.0,
            damage: 1.0,
            penetration: 1.0,
            pierces: false,
            reload: 1.0,
            secs: 0.0,
            calm_secs: 0.0,
            still: false,
            vet: 0,
            requires: Requirement::default(),
            weapon: String::new(),
        }
    }
}

/// A first strike that is on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StrikeOn {
    pub until: u64,
    pub strike: FirstStrike,
}

/// `camouflage_ext` of the squad's first entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SquadCamouflage {
    pub profile: CamoProfile,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strikes: Vec<FirstStrike>,
    /// The `on_fire_actions` of its gun keep it out of camouflage this long (s).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gun_hold_secs: f32,
}

// ---- reading ---------------------------------------------------------------------------------

/// What the requirements around an action ask for.
#[derive(Clone, Default)]
struct Around {
    calm: f32,
    fighting: f32,
    in_cover: bool,
    out_of_cover: bool,
    still: bool,
    hidden: bool,
    vet: u8,
    delay: f32,
    lasts: f32,
    weapon: String,
    upgrades: Requirement,
    /// An asked-for `unit_type` the entity is not.
    other_type: bool,
    /// Something is asked at all.
    conditional: bool,
}

pub(super) fn number(v: &Value, key: &str) -> f32 {
    v.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32
}

pub(super) fn kind(v: &Value) -> String {
    v.get("$REF").and_then(Value::as_str).map(ref_stem).unwrap_or_default()
}

pub(super) fn children(v: &Value) -> Vec<&Value> {
    match v {
        Value::Object(map) => map.values().collect(),
        Value::Array(list) => list.iter().collect(),
        _ => Vec::new(),
    }
}

fn asks(v: &Value, negated: bool, types: &[String], out: &mut Around) {
    let yes = |key: &str| v.get(key).and_then(Value::as_bool).unwrap_or(false);
    match kind(v).as_str() {
        "required_in_state" => {
            let since = number(v, "in_combat_since").max(0.0);
            if negated {
                out.calm = out.calm.max(since);
            } else {
                out.fighting = out.fighting.max(since);
                out.still |= yes("not_moving");
                out.hidden |= yes("camouflaged");
            }
        }
        "required_in_cover" if negated => out.out_of_cover = true,
        "required_in_cover" => out.in_cover = true,
        "required_squad_veterancy" if !negated => out.vet = out.vet.max(number(v, "veterancy_rank") as u8),
        "required_active_weapon" if !negated => {
            out.weapon = ref_stem(v.get("weapon").and_then(Value::as_str).unwrap_or(""));
        }
        "required_unit_type" => {
            let asked = v.get("unit_type").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
            out.other_type |= types.contains(&asked) == negated;
        }
        "required_not" => children(v).into_iter().for_each(|c| asks(c, !negated, types, out)),
        _ => children(v).into_iter().for_each(|c| asks(c, negated, types, out)),
    }
}

/// Every action and modifier under `v`, with what is asked around it.
fn actions(v: &Value, around: &Around, types: &[String], found: &mut dyn FnMut(&str, &Value, &Around)) {
    let name = kind(v);
    let mut here = around.clone();
    match name.as_str() {
        "requirement_action" => {
            here.conditional = true;
            if let Some(table) = v.get("requirement_table") {
                asks(table, false, types, &mut here);
                let upgrades = Requirement::read(table);
                if !upgrades.is_empty() {
                    here.upgrades.and(upgrades);
                }
            }
        }
        "delay" => here.delay += number(v, "delay").max(0.0),
        "timed_action" | "apply_modifiers_action" if number(v, "duration") > 0.0 => {
            here.lasts = number(v, "duration");
        }
        _ => {}
    }
    if !name.is_empty() {
        found(&name, v, &here);
    }
    match v {
        Value::Object(map) => {
            for (_, c) in map.iter().filter(|(k, _)| *k != "requirement_table") {
                actions(c, &here, types, found);
            }
        }
        _ => children(v).into_iter().for_each(|c| actions(c, &here, types, found)),
    }
}

/// The camouflage the ability `bag` switches for a squad whose entity is of `types`.
pub(crate) fn read_rule(bag: &Value, types: &[String]) -> Option<CamoRule> {
    let mut rule = CamoRule::default();
    let mut switches = false;
    actions(bag.get("action_list")?, &Around::default(), types, &mut |name, v, a| {
        let value = number(v, "value");
        match name {
            "camouflage_enable" if value > 0.0 && a.out_of_cover => {
                // Still on for a while in the open.
                rule.grace_secs = rule.grace_secs.max(a.lasts);
            }
            "camouflage_enable" if value > 0.0 => {
                switches = true;
                rule.calm_secs = rule.calm_secs.max(a.calm);
                rule.covered |= a.in_cover;
                rule.still |= a.still;
                rule.start_secs = rule.start_secs.max(a.delay);
            }
            "camouflage_enable" if a.out_of_cover => {
                switches = true;
                rule.covered = true;
                rule.grace_secs = rule.grace_secs.max(a.delay);
            }
            "camouflage_enable" => rule.calm_secs = rule.calm_secs.max(a.fighting),
            "detect_global_camouflage_radius" => rule.sense_mult *= value,
            "speed_maximum_modifier" if a.hidden => rule.hidden_speed = value.max(0.0),
            "facing_only_enable" if value > 0.0 && !a.other_type => rule.planted = true,
            "move_enable_modifier" if value < 0.0 && !a.other_type => rule.planted = true,
            "auto_target_enable_weapon_modifier" if value < 0.0 => rule.others_silent = true,
            _ => {}
        }
    });
    let mut left = Vec::new();
    ranks_it_ends_at(bag.get("requirements"), false, &mut left);
    rule.until_vet = left.into_iter().min().unwrap_or(0);
    switches.then_some(rule)
}

fn ranks_it_ends_at(v: Option<&Value>, negated: bool, out: &mut Vec<u8>) {
    let Some(v) = v else { return };
    let name = kind(v);
    if name == "required_squad_veterancy" && negated {
        out.push(number(v, "veterancy_rank") as u8);
    }
    let negated = negated != (name == "required_not");
    children(v).into_iter().for_each(|c| ranks_it_ends_at(Some(c), negated, out));
}

/// [`SquadCamouflage`] of an entity whose gun is `gun`.
pub(crate) fn read_profile(entity: &Value, types: &[String], gun: Option<&Value>) -> Option<SquadCamouflage> {
    let ext = entity.get("camouflage_ext")?;
    let profile = CamoProfile {
        revert_secs: number(ext, "revert_time"),
        revert_multiplier: number(ext, "revert_multiplier"),
        revert_max_secs: number(ext, "revert_max"),
        combat_reset_secs: number(ext, "combat_reset_time"),
        detection_radius: number(ext, "detection_radius"),
    };
    let mut strikes: Vec<FirstStrike> = Vec::new();
    if let Some(list) = ext.get("first_strike_actions") {
        actions(list, &Around::default(), types, &mut |name, v, a| {
            // No time given: its length is not known, and it is left out.
            if a.lasts <= 0.0 || a.other_type {
                return;
            }
            let mut strike = FirstStrike {
                secs: a.lasts,
                calm_secs: a.calm,
                still: a.still,
                vet: a.vet,
                requires: a.upgrades.clone(),
                weapon: a.weapon.clone(),
                ..FirstStrike::default()
            };
            let value = number(v, "value");
            match name {
                "accuracy_weapon_modifier" => strike.accuracy = value,
                "damage_weapon_modifier" => strike.damage = value,
                "reload_weapon_modifier" => strike.reload = value,
                "weapon_penetration_modifier" if value >= PIERCES_ALL => strike.pierces = true,
                "weapon_penetration_modifier" => strike.penetration = value,
                _ => return,
            }
            strikes.push(strike);
        });
    }
    let mut gun_hold_secs = 0.0f32;
    if let Some(list) = gun.and_then(|g| g.pointer("/weapon_bag/fire/on_fire_actions")) {
        actions(list, &Around::default(), types, &mut |name, v, a| {
            // A sniper's is for shots fired in the open only.
            if name == "camouflage_enable" && number(v, "value") < 0.0 && !a.conditional {
                gun_hold_secs = gun_hold_secs.max(a.delay + a.lasts);
            }
        });
    }
    Some(SquadCamouflage { profile, strikes, gun_hold_secs })
}

// ---- in play ---------------------------------------------------------------------------------

fn ticks(secs: f32) -> u64 {
    (secs * SIM_TICK_HZ as f32).round() as u64
}

fn calm(sq: &Squad, tick: u64, secs: f32) -> bool {
    sq.last_combat_tick.is_none_or(|t| tick.saturating_sub(t) >= ticks(secs))
}

fn still(sq: &Squad) -> bool {
    sq.cur_speed < STILL_SPEED && sq.target_pos.is_none()
}

/// The card a squad without one of its own (an offline squad, a mod's) hides by.
fn stand_in(sq: &Squad) -> Option<&'static str> {
    Some(match sq.role {
        _ if sq.has_upgrade(SquadUpgrade::AmbushCamo) && ambush_camo_squad(sq) => match sq.role {
            SquadRole::MachineGun => "mg42_heavy_machine_gun_squad_mp",
            SquadRole::EliteInfantry => "panzer_grenadier_squad_mp",
            _ => "grenadier_squad_mp",
        },
        role if crate::retail_mechanics::is_pathfinder(sq) && role.is_infantry() => "pathfinder_squad_mp",
        SquadRole::Sniper => "sniper_squad_mp",
        _ if is_commando_squad(sq) => "commando_squad_mp",
        role if role.is_vehicle() && sq.is_luchs() => "panzer_ii_luchs_squad_mp",
        _ => return None,
    })
}

impl SimWorld {
    /// The card `sq` hides by, if it can hide at all.
    fn camo_kit<'a>(&'a self, sq: &Squad) -> Option<&'a RetailSquadKit> {
        self.squad_kit(sq)
            .filter(|k| k.camouflage.is_some())
            .or_else(|| self.stats.squad_kits.get(stand_in(sq)?))
    }

    /// `camouflage_ext` of `sq`.
    pub(crate) fn squad_camouflage<'a>(&'a self, sq: &Squad) -> Option<&'a SquadCamouflage> {
        self.camo_kit(sq)?.camouflage.as_ref()
    }

    /// How `sq` hides, how soon again after firing and how near it is found.
    pub fn camo_profile(&self, sq: &Squad) -> Option<CamoProfile> {
        Some(self.squad_camouflage(sq)?.profile)
    }

    /// The Ambush package's rule, on the card of `sq` or on the stock one of its role.
    pub(crate) fn ambush_rule<'a>(&'a self, sq: &Squad) -> Option<&'a CamoRule> {
        self.camo_kit(sq)?.ability(AMBUSH_ABILITY)?.camo.as_ref()
    }

    fn camo_abilities<'a>(&'a self, sq: &Squad) -> impl Iterator<Item = (&'a RetailAbilitySpec, &'a CamoRule)> + use<'a> {
        self.camo_kit(sq)
            .into_iter()
            .flat_map(|k| &k.abilities)
            .filter_map(|a| Some((a, a.camo.as_ref()?)))
            .filter(|(a, _)| a.stem != AMBUSH_ABILITY)
    }

    /// The camouflage `sq` has without being told, at its rank and with what it carries.
    pub(crate) fn camo_habit<'a>(&'a self, sq: &Squad) -> Option<(&'a RetailAbilitySpec, &'a CamoRule)> {
        let (kit, rank) = (self.camo_kit(sq)?, sq.vet_level);
        self.camo_abilities(sq)
            .filter(|(a, r)| a.is_passive && rank >= a.vet_required && (r.until_vet == 0 || rank < r.until_vet))
            .find(|(a, _)| self.requirement_surely_met(sq, Some(kit), &a.requires))
    }

    /// The camouflage order on the card of `sq`, given or not.
    pub fn camo_order<'a>(&'a self, sq: &Squad) -> Option<&'a CamoRule> {
        self.camo_order_button(sq).map(|(_, r)| r)
    }

    /// The button of that order too.
    pub(crate) fn camo_order_button<'a>(&'a self, sq: &Squad) -> Option<(&'a RetailAbilitySpec, &'a CamoRule)> {
        self.camo_abilities(sq).find(|(a, _)| !a.is_passive)
    }

    /// Nobody is left aboard the abandoned tank `id` to hide it: its order is over, and a new
    /// crew gives its own.
    pub(crate) fn end_camo_order(&mut self, id: SquadId) {
        let Some(sq) = self.squads.get(&id) else { return };
        let orders: Vec<String> = self.camo_abilities(sq).map(|(a, _)| a.stem.clone()).collect();
        if let Some(state) = self.m23.squads.get_mut(&id) {
            state.active_toggles.retain(|stem| !orders.contains(stem));
        }
        if let Some(sq) = self.squads.get_mut(&id) {
            sq.stealthed = false;
            sq.vehicle_camo = false;
        }
    }

    /// The camouflage order `sq` is under.
    pub(crate) fn camo_order_on<'a>(&'a self, sq: &Squad) -> Option<&'a CamoRule> {
        let (spec, rule) = self.camo_order_button(sq)?;
        // The Luchs has a command of its own beside the card's button.
        let given = if sq.role.is_vehicle() && sq.is_luchs() {
            sq.vehicle_camo
        } else {
            self.m23.squads.get(&sq.id).is_some_and(|s| s.active_toggles.contains(&spec.stem))
        };
        given.then_some(rule)
    }

    /// The camouflage order of soldiers that holds them in place or slows them: its ability, and
    /// whether it is on.
    pub(crate) fn slowing_camo(&self, sq: &Squad) -> Option<(String, bool)> {
        let (a, rule) = self.camo_order_button(sq)?;
        let usable = sq.vet_level >= a.vet_required && self.requirement_surely_met(sq, self.camo_kit(sq), &a.requires);
        (!sq.role.is_vehicle() && usable && (rule.planted || rule.hidden_speed < 1.0))
            .then(|| (a.stem.clone(), self.camo_order_on(sq).is_some()))
    }

    /// Whether something keeps `sq` hidden when it may: firing then shows it for a while.
    pub(crate) fn hides(&self, sq: &Squad) -> bool {
        sq.has_upgrade(SquadUpgrade::AmbushCamo)
            || self.camo_order_on(sq).is_some()
            || self.camo_habit(sq).is_some()
    }

    /// How far `seer` sees camouflaged enemies, less while it sneaks itself.
    pub(crate) fn camo_sense_m(&self, seer: &Squad) -> f32 {
        let sneaks = (self.camo_order_on(seer)).filter(|r| calm(seer, self.tick, r.calm_secs)).map_or(1.0, |r| r.sense_mult);
        super::camouflage::squad_camo_detection_radius(seer) * sneaks
    }

    /// Who is camouflaged this tick by the cover it stands in or by order.
    pub(crate) fn step_squad_camouflage(&mut self) {
        let tick = self.tick;
        let mut hidden: Vec<(SquadId, bool)> = Vec::with_capacity(self.squads.len());
        let mut seen_cover: Vec<SquadId> = Vec::new();
        let mut ordered: Vec<SquadId> = Vec::new();
        for sq in self.squads.values() {
            let order = self.camo_order_on(sq);
            if order.is_some_and(|r| r.start_secs > 0.0) {
                ordered.push(sq.id);
            }
            let active = sq.models > 0
                && !sq.abandoned_vehicle
                && !sq.retreating
                && sq.boarded_in.is_none()
                && sq.garrisoned_in.is_none();
            let Some(rule) = order.or_else(|| self.camo_habit(sq).map(|(_, r)| r)).filter(|_| active) else {
                hidden.push((sq.id, false));
                continue;
            };
            let since = |from: &std::collections::BTreeMap<SquadId, u64>| from.get(&sq.id).map(|&t| tick.saturating_sub(t));
            let covered = !rule.covered || {
                let cover = if sq.role.is_vehicle() { self.cover_at(sq.x, sq.z) } else { sq.cover };
                let now = cover != CoverLevel::Open;
                if now && rule.grace_secs > 0.0 {
                    seen_cover.push(sq.id);
                }
                now || rule.grace_secs > 0.0 && since(&self.m50.last_in_cover).is_some_and(|t| t < ticks(rule.grace_secs))
            };
            let ready = rule.start_secs <= 0.0 || since(&self.m50.camo_ordered).is_some_and(|t| t >= ticks(rule.start_secs));
            hidden.push((
                sq.id,
                covered
                    && ready
                    && calm(sq, tick, rule.calm_secs)
                    && (!rule.still || still(sq))
                    && sq.stealth_reveal_ticks == 0,
            ));
        }
        for (id, now) in hidden {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.stealthed = now;
            }
        }
        for id in seen_cover {
            self.m50.last_in_cover.insert(id, tick);
        }
        let squads = &self.squads;
        self.m50.last_in_cover.retain(|id, _| squads.contains_key(id));
        self.m50.camo_ordered.retain(|id, _| ordered.contains(id));
        for id in ordered {
            self.m50.camo_ordered.entry(id).or_insert(tick);
        }
    }

    /// The pace of every squad a camouflage order slows or keeps where it is.
    pub(crate) fn camo_paces(&self) -> std::collections::BTreeMap<SquadId, f32> {
        self.squads
            .values()
            .filter(|s| !s.retreating)
            .filter_map(|s| {
                let rule = self.camo_order_on(s)?;
                let pace = if rule.planted {
                    0.0
                } else if s.stealthed {
                    rule.hidden_speed
                } else {
                    1.0
                };
                (pace < 1.0).then_some((s.id, pace))
            })
            .collect()
    }

    /// Whether `sq` lies in hiding with only its gun free to open fire.
    pub(crate) fn others_hold_fire(&self, sq: &Squad) -> bool {
        sq.stealthed && self.camo_order_on(sq).is_some_and(|r| r.others_silent)
    }

    /// `id` is about to fire: out of hiding, its first strikes begin.
    pub(crate) fn note_first_strike(&mut self, id: SquadId) {
        let tick = self.tick;
        let Some(sq) = self.squads.get(&id).filter(|s| s.stealthed) else { return };
        let Some(camo) = self.squad_camouflage(sq) else { return };
        let on: Vec<StrikeOn> = camo
            .strikes
            .iter()
            .filter(|s| sq.vet_level >= s.vet && calm(sq, tick, s.calm_secs) && (!s.still || still(sq)))
            .filter(|s| self.requirement_surely_met(sq, self.camo_kit(sq), &s.requires))
            .map(|s| StrikeOn { until: tick + ticks(s.secs).max(1), strike: s.clone() })
            .collect();
        if !on.is_empty() {
            self.m22.first_strikes.insert(id, on);
        }
    }

    /// What the first strike of `id` does for a shot of `weapon` now.
    pub(crate) fn first_strike(&self, id: SquadId, weapon: &str) -> FirstStrike {
        let mut out = FirstStrike::default();
        for s in (self.m22.first_strikes.get(&id).into_iter().flatten())
            .filter(|s| s.until > self.tick)
            .map(|s| &s.strike)
            .filter(|s| s.weapon.is_empty() || s.weapon == weapon)
        {
            out.accuracy *= s.accuracy;
            out.damage *= s.damage;
            out.penetration *= s.penetration;
            out.reload *= s.reload;
            out.pierces |= s.pierces;
        }
        out
    }

    /// `id` has fired: it shows itself for its `revert_time`, and as long as its gun's
    /// `on_fire_actions` say.
    pub(crate) fn camo_broken_by_fire(&mut self, id: SquadId) {
        let Some(sq) = self.squads.get(&id) else { return };
        let gun = ticks(self.squad_camouflage(sq).map_or(0.0, |c| c.gun_hold_secs)) as u32;
        let revert = self.m50_camo_break_ticks(id);
        if gun == 0 && revert.is_none() {
            return;
        }
        if let Some(sq) = self.squads.get_mut(&id) {
            sq.stealthed = false;
            sq.stealth_reveal_ticks = revert.unwrap_or(0).max(gun);
        }
    }
}
