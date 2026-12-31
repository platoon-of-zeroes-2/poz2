//! How one squad takes, shows and shakes off suppression, read from its own blueprint.
//!
//! Every number here is the squad's retail `squad_combat_behaviour_ext/suppression`:
//!
//! * `recover_rate`, `noncombat_delay`, `noncombat_recover_multiplier` and
//!   `cover_info/<cover>/recover_multiplier`: how fast it recovers, and where;
//! * the four `*_threshold` fields: when it turns yellow and red, and back;
//! * `can_be_suppressed`: whether it is suppressed at all;
//! * `suppressed_activate_actions` and `pin_down_activate_actions`: what being yellow or red
//!   does to its weapons, its movement and its capturing, and the delayed
//!   `received_accuracy_modifier` that ends the shelter of lying pinned.
//!
//! The sim used to type one set of these for everyone. Offline (no installed game) that set is
//! still what a squad gets ([`SuppressionProfile::offline`]).

use poz2_rgd::{RgdTable, RgdValue};
use serde::{Deserialize, Serialize};

use crate::protocol::SuppressionState;
use crate::{CoverLevel, SquadRole, SuppressionThresholds};

/// What a suppression state does to the fire of one kind of weapon.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StateFire {
    pub accuracy: f32,
    pub cooldown: f32,
    pub reload: f32,
    pub scatter: f32,
    /// Share of its suppression the weapon still lays (`weapon_suppression_modifier`).
    pub suppression: f32,
    /// `enable_weapon_modifier` below zero: the weapon does not fire at all.
    pub silent: bool,
}

impl StateFire {
    pub const NONE: Self = Self {
        accuracy: 1.0,
        cooldown: 1.0,
        reload: 1.0,
        scatter: 1.0,
        suppression: 1.0,
        silent: false,
    };
}

/// What being yellow, or being red, does to a squad.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StateEffects {
    /// The squad's own weapons; for a crewed weapon, the gun.
    pub gun: StateFire,
    /// The small arms of a crewed weapon's crew.
    pub crew: StateFire,
    /// `capture_enable_squad_modifier` below zero: it takes no point.
    pub no_capture: bool,
    /// `received_suppression_squad_modifier`: share of further suppression it takes.
    pub received_suppression: f32,
}

impl StateEffects {
    pub const NONE: Self = Self {
        gun: StateFire::NONE,
        crew: StateFire::NONE,
        no_capture: false,
        received_suppression: 1.0,
    };
}

/// `cover_info/<cover>/recover_multiplier`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CoverRecovery {
    pub open: f32,
    pub light: f32,
    pub heavy: f32,
    pub negative: f32,
    pub garrison: f32,
    pub trench: f32,
    pub halftrack: f32,
}

/// Where a squad is while it recovers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryPlace {
    Ground { cover: CoverLevel, negative: bool },
    House,
    Trench,
    Vehicle,
}

impl CoverRecovery {
    pub fn at(&self, place: RecoveryPlace) -> f32 {
        match place {
            RecoveryPlace::House => self.garrison,
            RecoveryPlace::Trench => self.trench,
            RecoveryPlace::Vehicle => self.halftrack,
            RecoveryPlace::Ground { cover, negative } => match cover {
                CoverLevel::Heavy => self.heavy,
                CoverLevel::Light => self.light,
                CoverLevel::Open if negative => self.negative,
                CoverLevel::Open => self.open,
            },
        }
    }
}

/// The whole block of one squad.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SuppressionProfile {
    /// `None` offline: the squad's kind decides ([`super::suppression::immune_to_suppression`]).
    pub can_be_suppressed: Option<bool>,
    pub recover_per_sec: f32,
    pub noncombat_delay_secs: f32,
    pub noncombat_recover: f32,
    pub thresholds: SuppressionThresholds,
    pub cover: CoverRecovery,
    pub suppressed: StateEffects,
    pub pinned: StateEffects,
    /// Seconds pinned before [`Self::pinned_too_long_accuracy`] applies.
    pub pinned_too_long_secs: f32,
    /// Received accuracy of a squad pinned that long.
    pub pinned_too_long_accuracy: f32,
}

impl Default for SuppressionProfile {
    fn default() -> Self {
        Self::offline(SquadRole::LineInfantry)
    }
}

impl SuppressionProfile {
    /// The stand-in for a squad whose blueprint nobody read: line infantry's block, and for a
    /// crewed weapon a gun that slows down and does not fall silent.
    pub fn offline(role: SquadRole) -> Self {
        let slowed = |accuracy, slower| StateFire {
            accuracy,
            cooldown: slower,
            reload: slower,
            ..StateFire::NONE
        };
        let yellow = slowed(crate::SUPPRESSED_ACCURACY_MULT, crate::SUPPRESSED_COOLDOWN_MULT);
        let red = slowed(crate::PINNED_ACCURACY_MULT, 1.0 / crate::PINNED_FIRE_RATE_MULT);
        let silent = StateFire {
            silent: true,
            ..StateFire::NONE
        };
        Self {
            can_be_suppressed: None,
            recover_per_sec: crate::SUPPRESSION_RECOVER_PER_SEC,
            noncombat_delay_secs: crate::SUPPRESSION_NONCOMBAT_DELAY_SECS,
            noncombat_recover: crate::SUPPRESSION_NONCOMBAT_RECOVER_MULT,
            thresholds: SuppressionThresholds::default(),
            cover: CoverRecovery {
                open: crate::suppression_cover_recover_mult(CoverLevel::Open, false),
                light: crate::suppression_cover_recover_mult(CoverLevel::Light, false),
                heavy: crate::suppression_cover_recover_mult(CoverLevel::Heavy, false),
                negative: crate::suppression_cover_recover_mult(CoverLevel::Open, false),
                garrison: crate::suppression_cover_recover_mult(CoverLevel::Open, true),
                trench: 1.0,
                halftrack: 1.0,
            },
            suppressed: StateEffects {
                gun: yellow,
                crew: yellow,
                ..StateEffects::NONE
            },
            pinned: StateEffects {
                gun: if role.is_team_weapon() { red } else { silent },
                crew: silent,
                no_capture: true,
                ..StateEffects::NONE
            },
            pinned_too_long_secs: super::pinned_infantry::PINNED_TOO_LONG_SECS,
            pinned_too_long_accuracy: super::pinned_infantry::PINNED_TOO_LONG_RECEIVED_ACCURACY_MULT,
        }
    }

    /// The squad's block out of its `sbps` table. `gun_types` and `crew_types` are the
    /// `type_ext/unit_type_list` of its gun and of the men who serve it (the same list twice
    /// for a squad of soldiers): the actions of most gun crews spare a `team_weapon`.
    /// `None` when the squad authors no block.
    pub fn read(sbps: &RgdTable, gun_types: &[String], crew_types: &[String]) -> Option<Self> {
        let block = sbps
            .get_path(&["squad_combat_behaviour_ext", "suppression"])?
            .as_table()?;
        let num = |path: &[&str]| block.get_path(path).and_then(RgdValue::as_f32);
        let cover = |name: &str| num(&["cover_info", name, "recover_multiplier"]).unwrap_or(1.0);
        let effects = |phase: &str| {
            let actions = block.get(phase).and_then(RgdValue::as_table);
            let on = |types: &[String]| {
                let mut out = Phase::new();
                if let Some(t) = actions {
                    out.walk(t, types, false);
                }
                out
            };
            let (gun, crew) = (on(gun_types), on(crew_types));
            (
                StateEffects {
                    gun: gun.now.fire,
                    crew: crew.now.fire,
                    no_capture: gun.now.no_capture || crew.now.no_capture,
                    received_suppression: crew.now.received_suppression,
                },
                crew.late,
            )
        };
        let (suppressed, _) = effects("suppressed_activate_actions");
        let (pinned, late) = effects("pin_down_activate_actions");
        let (pinned_too_long_secs, pinned_too_long_accuracy) = late.unwrap_or((0.0, 1.0));
        Some(Self {
            can_be_suppressed: block.get("can_be_suppressed").and_then(RgdValue::as_bool),
            recover_per_sec: num(&["recover_rate"])?,
            noncombat_delay_secs: num(&["noncombat_delay"])?,
            noncombat_recover: num(&["noncombat_recover_multiplier"])?,
            thresholds: SuppressionThresholds {
                pin_activate: num(&["pin_down_activate_threshold"])?,
                pin_recover: num(&["pin_down_recover_threshold"])?,
                suppressed_activate: num(&["suppressed_activate_threshold"])?,
                suppressed_recover: num(&["suppressed_recover_threshold"])?,
            },
            cover: CoverRecovery {
                // Plain ground is `tp_defcover` for every weapon and every squad; `tp_open` is a
                // red-cover type (its icon is `Negative_Cover`, BUG-289).
                open: cover("tp_defcover"),
                light: cover("tp_light"),
                heavy: cover("tp_heavy"),
                negative: cover("tp_negative"),
                garrison: cover("tp_garrison_cover"),
                trench: cover("tp_trench"),
                halftrack: cover("tp_garrison_halftrack"),
            },
            suppressed,
            pinned,
            pinned_too_long_secs,
            pinned_too_long_accuracy,
        })
    }

    /// What `state` does to the squad.
    pub fn effects(&self, state: SuppressionState) -> &StateEffects {
        match state {
            SuppressionState::None => &StateEffects::NONE,
            SuppressionState::Suppressed => &self.suppressed,
            SuppressionState::Pinned => &self.pinned,
        }
    }

    pub fn noncombat_delay_ticks(&self) -> u32 {
        (self.noncombat_delay_secs.max(0.0) * crate::SIM_TICK_HZ as f32).round() as u32
    }
}

/// The modifiers one action list puts on an entity of some types.
struct Phase {
    now: Mods,
    /// `(delay, received accuracy)` of the first delayed `received_accuracy_modifier`.
    late: Option<(f32, f32)>,
}

struct Mods {
    fire: StateFire,
    no_capture: bool,
    received_suppression: f32,
}

fn field<'a>(t: &'a RgdTable, key: &str) -> &'a str {
    t.get(key).and_then(RgdValue::as_str).unwrap_or_default()
}

/// `modifiers\\accuracy_weapon_modifier.lua` -> `accuracy_weapon_modifier`.
fn kind(t: &RgdTable) -> &str {
    let file = field(t, "$REF");
    let file = file.rsplit(['\\', '/']).next().unwrap_or(file);
    file.strip_suffix(".lua").unwrap_or(file)
}

impl Phase {
    fn new() -> Self {
        Self {
            now: Mods {
                fire: StateFire::NONE,
                no_capture: false,
                received_suppression: 1.0,
            },
            late: None,
        }
    }

    /// Every action below `actions` that reaches an entity of `types`.
    fn walk(&mut self, actions: &RgdTable, types: &[String], delayed: bool) {
        for action in actions.entries.iter().filter_map(|e| e.value.as_table()) {
            match kind(action) {
                "apply_modifiers_action" => {
                    let Some(mods) = action.get("modifiers").and_then(RgdValue::as_table) else {
                        continue;
                    };
                    for m in mods.entries.iter().filter_map(|e| e.value.as_table()) {
                        if !delayed {
                            self.apply(m);
                        }
                    }
                }
                "change_target_action" => {
                    if let Some(sub) = action.get("actions").and_then(RgdValue::as_table) {
                        self.walk(sub, types, delayed);
                    }
                }
                "requirement_action" => {
                    let met = action
                        .get("requirement_table")
                        .and_then(RgdValue::as_table)
                        .is_some_and(|r| all_met(r, types));
                    if met && let Some(sub) = action.get("action_table").and_then(RgdValue::as_table) {
                        self.walk(sub, types, delayed);
                    }
                }
                "delay" => {
                    let secs = action.get("delay").and_then(RgdValue::as_f32).unwrap_or(0.0);
                    let Some(sub) = action.get("delayed_actions").and_then(RgdValue::as_table) else {
                        continue;
                    };
                    for a in sub.entries.iter().filter_map(|e| e.value.as_table()) {
                        let Some(mods) = a.get("modifiers").and_then(RgdValue::as_table) else {
                            continue;
                        };
                        for m in mods.entries.iter().filter_map(|e| e.value.as_table()) {
                            if kind(m) == "received_accuracy_modifier" && self.late.is_none() {
                                let v = m.get("value").and_then(RgdValue::as_f32).unwrap_or(1.0);
                                self.late = Some((secs, v));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn apply(&mut self, m: &RgdTable) {
        // A modifier on an ability (the shorter throw of a suppressed squad) is
        // `abilities::grenade_aim`'s; this block is the squad's own state and weapons.
        if field(m, "application_type") == "apply_to_ability" {
            return;
        }
        let v = m.get("value").and_then(RgdValue::as_f32).unwrap_or(1.0);
        let now = &mut self.now;
        match kind(m) {
            "accuracy_weapon_modifier" => now.fire.accuracy *= v,
            "cooldown_weapon_modifier" => now.fire.cooldown *= v,
            "reload_weapon_modifier" => now.fire.reload *= v,
            "weapon_scatter" => now.fire.scatter *= v,
            "weapon_suppression_modifier" => now.fire.suppression *= v,
            "enable_weapon_modifier" => now.fire.silent |= v < 0.0,
            "capture_enable_squad_modifier" => now.no_capture |= v < 0.0,
            "received_suppression_squad_modifier" => now.received_suppression *= v,
            _ => {}
        }
    }
}

/// Whether an entity of `types` meets every requirement in `reqs`. Only unit types are known
/// here: an upgrade nobody has checked (`shock_prevent_pin`) counts as not met.
fn all_met(reqs: &RgdTable, types: &[String]) -> bool {
    let mut any = false;
    for r in reqs.entries.iter().filter_map(|e| e.value.as_table()) {
        any = true;
        let met = match kind(r) {
            "required_unit_type" => types.iter().any(|t| t == field(r, "unit_type")),
            "required_not" => {
                let inner = r.get("requirement_table").and_then(RgdValue::as_table);
                let known = inner.is_some_and(|i| {
                    i.entries
                        .iter()
                        .filter_map(|e| e.value.as_table())
                        .all(|r| kind(r) == "required_unit_type")
                });
                known && inner.is_some_and(|i| !all_met(i, types))
            }
            _ => false,
        };
        if !met {
            return false;
        }
    }
    any
}

/// `type_ext/unit_type_list` of an entity blueprint.
pub(crate) fn unit_types(ebps: &RgdTable) -> Vec<String> {
    ebps.get_path(&["type_ext", "unit_type_list"])
        .and_then(RgdValue::as_table)
        .map(|t| {
            t.entries
                .iter()
                .filter_map(|e| e.value.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_ascii_lowercase)
                .collect()
        })
        .unwrap_or_default()
}
