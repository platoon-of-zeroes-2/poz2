use poz2_map::portable_math::PortableMath;
use std::collections::HashMap;

use poz2_rgd::{RgdFile, RgdTable, RgdValue, UcsTable};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::TeamId;
use crate::{CommanderAbilityKind, CommanderId, Faction, SquadRole};

/// Cumulative or per-rank veterancy stat modifiers extracted directly from `squad_veterancy_ext`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VetRankModifiers {
    pub rank: u8,
    pub xp_required: f32,
    pub accuracy_mult: f32,
    pub received_accuracy_mult: f32,
    pub received_damage_mult: f32,
    pub cooldown_mult: f32,
    pub reload_mult: f32,
    pub armor_mult: f32,
    pub speed_mult: f32,
    pub penetration_mult: f32,
    pub range_mult: f32,
    pub sight_mult: f32,
    pub suppression_mult: f32,
    pub bonus_hp: f32,
    pub label: String,
    /// Retail `entity_veterency_experience_modifier` (`multiply_add`): how much more
    /// experience an enemy earns for damaging this squad once it holds this rank.
    #[serde(default = "one_f32")]
    pub kill_xp_mult: f32,
    /// Retail `damage_weapon_modifier` on the modeled weapon's hardpoint.
    #[serde(default = "one_f32")]
    pub damage_mult: f32,
    /// Retail `range_weapon_modifier` `addition` (m) on the modeled weapon's hardpoint.
    #[serde(default)]
    pub range_add: f32,
    /// Retail `sight_radius_modifier` `addition` (m).
    #[serde(default)]
    pub sight_add: f32,
    /// Retail `armor_modifier` `addition`.
    #[serde(default)]
    pub armor_add: f32,
    /// Retail `health_maximum_modifier` `multiplication` (per model).
    #[serde(default = "one_f32")]
    pub max_hp_mult: f32,
    /// Retail `rotation_speed_modifier`: hull (or team-weapon pivot) turn rate.
    #[serde(default = "one_f32")]
    pub rotation_mult: f32,
    /// Retail `horizontal_speed_weapon_modifier`: turret traverse of the modeled weapon.
    #[serde(default = "one_f32")]
    pub turret_traverse_mult: f32,
    /// Retail `change_move_data_action` `acceleration_multiplier`.
    #[serde(default = "one_f32")]
    pub acceleration_mult: f32,
    /// Retail `change_move_data_action` `deceleration_multiplier`.
    #[serde(default = "one_f32")]
    pub deceleration_mult: f32,
    /// Retail `weapon_scatter` on the modeled weapon's hardpoint.
    #[serde(default = "one_f32")]
    pub scatter_mult: f32,
    /// Accuracy bonus a rank gives only while the squad moves (a `requirement_action`
    /// gated on `required_not(required_in_state not_moving)`: Panther and Panzer IV J Vet 5,
    /// Rangers).
    #[serde(default = "one_f32")]
    pub moving_accuracy_mult: f32,
    /// Received-accuracy bonus a rank gives only while the squad moves (Rangers).
    #[serde(default = "one_f32")]
    pub moving_received_accuracy_mult: f32,
    /// Retail `weapon_burst_length_modifier` on the modeled weapon's hardpoint (Milestone 63).
    #[serde(default = "one_f32")]
    pub burst_length_mult: f32,
    /// Retail `weapon_burst_rate_of_fire_modifier` on the modeled weapon's hardpoint.
    #[serde(default = "one_f32")]
    pub burst_rof_mult: f32,
    /// Retail `reinforce_radius_modifier`: reach of a half-track's reinforcement point.
    #[serde(default = "one_f32")]
    pub reinforce_radius_mult: f32,
    /// Retail `squad_cost_manpower_modifier`: the squad's manpower price, and with it the
    /// price of each soldier it reinforces (Royal Engineers Vet 3).
    #[serde(default = "one_f32")]
    pub squad_cost_mp_mult: f32,
    /// Retail `capture_rate_squad_modifier` (Panzerfüsiliers Vet 4).
    #[serde(default = "one_f32")]
    pub capture_rate_mult: f32,
    /// Retail `capture_revert_rate_squad_modifier` (decapture; Panzerfüsiliers Vet 4).
    #[serde(default = "one_f32")]
    pub capture_revert_rate_mult: f32,
    /// Retail `damage_weapon_modifier` `addition` on the modeled weapon's hardpoint
    /// (Sherman Firefly Vet 3: +40, SU-76M Vet 2: +20).
    #[serde(default)]
    pub damage_add: f32,
    /// Retail `detect_global_camouflage_radius` `addition` (m; M20 Utility Car Vet 3: +10).
    #[serde(default)]
    pub detect_camo_add: f32,
    /// ... and its `multiplication` (the infrared half-track's sweep: 1.5).
    #[serde(default = "one_f32")]
    pub detect_camo_mult: f32,
    /// Retail `received_experience_squad_modifier` of a squad upgrade (Milestone 72).
    #[serde(default = "one_f32")]
    pub received_xp_mult: f32,
    /// Retail modifiers aimed at one ability of the squad (`apply_to_ability`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ability_mods: Vec<VetAbilityMod>,
    /// What only running abilities change (Milestone 72, [`crate::abilities::ability_effects`]).
    #[serde(default)]
    pub live: LiveModifiers,
}

/// Retail modifiers no veterancy rank carries, only an ability while it runs (Milestone 72).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LiveModifiers {
    /// `weapon_suppression_modifier` `addition` on the main gun, per round.
    pub suppression_add: f32,
    /// The same on the mounts after the main gun.
    pub secondary_suppression_add: f32,
    /// `weapon_penetration_modifier` `addition`.
    pub penetration_add: f32,
    /// `posture_speed_modifier` `addition` (m/s).
    pub speed_add: f32,
    /// `received_suppression_squad_modifier`.
    pub received_suppression_mult: f32,
    /// `enable_weapon_modifier` off.
    pub disarmed: bool,
    /// The same on the mounts after the main gun.
    pub secondaries_disarmed: bool,
    /// `capture_enable_squad_modifier`: a vehicle captures points by itself.
    pub captures: bool,
}

impl Default for LiveModifiers {
    fn default() -> Self {
        Self {
            suppression_add: 0.0,
            secondary_suppression_add: 0.0,
            penetration_add: 0.0,
            speed_add: 0.0,
            received_suppression_mult: 1.0,
            disarmed: false,
            secondaries_disarmed: false,
            captures: false,
        }
    }
}

impl LiveModifiers {
    fn combine(&mut self, o: &Self) {
        self.suppression_add += o.suppression_add;
        self.secondary_suppression_add += o.secondary_suppression_add;
        self.penetration_add += o.penetration_add;
        self.speed_add += o.speed_add;
        self.received_suppression_mult *= o.received_suppression_mult;
        self.disarmed |= o.disarmed;
        self.secondaries_disarmed |= o.secondaries_disarmed;
        self.captures |= o.captures;
    }
}

/// Retail veterancy modifiers aimed at one ability (`application_type` `apply_to_ability`,
/// `target_type_name` = the ability's file name): `ability_recharge_time_modifier`,
/// `ability_max_range_modifier`, `ability_cost_munition_multiplier` and
/// `ability_duration_time_modifier`. A value is `(base + addition) * multiplication`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VetAbilityMod {
    pub ability: String,
    #[serde(default = "one_f32")]
    pub recharge_mult: f32,
    #[serde(default)]
    pub recharge_add: f32,
    #[serde(default = "one_f32")]
    pub range_mult: f32,
    #[serde(default)]
    pub range_add: f32,
    #[serde(default = "one_f32")]
    pub cost_mun_mult: f32,
    #[serde(default)]
    pub cost_mun_add: f32,
    #[serde(default = "one_f32")]
    pub duration_mult: f32,
}

impl VetAbilityMod {
    pub fn new(ability: &str) -> Self {
        Self {
            ability: ability.to_string(),
            recharge_mult: 1.0,
            recharge_add: 0.0,
            range_mult: 1.0,
            range_add: 0.0,
            cost_mun_mult: 1.0,
            cost_mun_add: 0.0,
            duration_mult: 1.0,
        }
    }

    pub(crate) fn combine(&mut self, other: &Self) {
        self.recharge_mult *= other.recharge_mult;
        self.recharge_add += other.recharge_add;
        self.range_mult *= other.range_mult;
        self.range_add += other.range_add;
        self.cost_mun_mult *= other.cost_mun_mult;
        self.cost_mun_add += other.cost_mun_add;
        self.duration_mult *= other.duration_mult;
    }

    /// Recharge time (s) of the ability once this modifier applies.
    pub fn recharge(&self, base: f32) -> f32 {
        if base <= 0.0 {
            base
        } else {
            ((base + self.recharge_add) * self.recharge_mult).max(0.0)
        }
    }

    /// Maximum cast range (m); an ability without a range keeps none.
    pub fn range(&self, base: f32) -> f32 {
        if base <= 0.0 {
            base
        } else {
            ((base + self.range_add) * self.range_mult).max(0.0)
        }
    }

    /// Munitions price; a free ability stays free.
    pub fn cost_mun(&self, base: f32) -> f32 {
        if base <= 0.0 {
            base
        } else {
            ((base + self.cost_mun_add) * self.cost_mun_mult).max(0.0)
        }
    }

    /// Duration (s).
    pub fn duration(&self, base: f32) -> f32 {
        base * self.duration_mult
    }
}

impl Default for VetRankModifiers {
    fn default() -> Self {
        Self {
            rank: 0,
            xp_required: 0.0,
            accuracy_mult: 1.0,
            received_accuracy_mult: 1.0,
            received_damage_mult: 1.0,
            cooldown_mult: 1.0,
            reload_mult: 1.0,
            armor_mult: 1.0,
            speed_mult: 1.0,
            penetration_mult: 1.0,
            range_mult: 1.0,
            sight_mult: 1.0,
            suppression_mult: 1.0,
            bonus_hp: 0.0,
            label: String::new(),
            kill_xp_mult: 1.0,
            damage_mult: 1.0,
            range_add: 0.0,
            sight_add: 0.0,
            armor_add: 0.0,
            max_hp_mult: 1.0,
            rotation_mult: 1.0,
            turret_traverse_mult: 1.0,
            acceleration_mult: 1.0,
            deceleration_mult: 1.0,
            scatter_mult: 1.0,
            moving_accuracy_mult: 1.0,
            moving_received_accuracy_mult: 1.0,
            burst_length_mult: 1.0,
            burst_rof_mult: 1.0,
            reinforce_radius_mult: 1.0,
            squad_cost_mp_mult: 1.0,
            capture_rate_mult: 1.0,
            capture_revert_rate_mult: 1.0,
            damage_add: 0.0,
            detect_camo_add: 0.0,
            detect_camo_mult: 1.0,
            received_xp_mult: 1.0,
            ability_mods: Vec::new(),
            live: LiveModifiers::default(),
        }
    }
}

impl VetRankModifiers {
    pub fn combine(&mut self, other: &Self) {
        self.accuracy_mult *= other.accuracy_mult;
        self.received_accuracy_mult *= other.received_accuracy_mult;
        self.received_damage_mult *= other.received_damage_mult;
        self.cooldown_mult *= other.cooldown_mult;
        self.reload_mult *= other.reload_mult;
        self.armor_mult *= other.armor_mult;
        self.speed_mult *= other.speed_mult;
        self.penetration_mult *= other.penetration_mult;
        self.range_mult *= other.range_mult;
        self.sight_mult *= other.sight_mult;
        self.suppression_mult *= other.suppression_mult;
        self.bonus_hp += other.bonus_hp;
        self.kill_xp_mult *= other.kill_xp_mult;
        self.damage_mult *= other.damage_mult;
        self.range_add += other.range_add;
        self.sight_add += other.sight_add;
        self.armor_add += other.armor_add;
        self.max_hp_mult *= other.max_hp_mult;
        self.rotation_mult *= other.rotation_mult;
        self.turret_traverse_mult *= other.turret_traverse_mult;
        self.acceleration_mult *= other.acceleration_mult;
        self.deceleration_mult *= other.deceleration_mult;
        self.scatter_mult *= other.scatter_mult;
        self.moving_accuracy_mult *= other.moving_accuracy_mult;
        self.moving_received_accuracy_mult *= other.moving_received_accuracy_mult;
        self.burst_length_mult *= other.burst_length_mult;
        self.burst_rof_mult *= other.burst_rof_mult;
        self.reinforce_radius_mult *= other.reinforce_radius_mult;
        self.squad_cost_mp_mult *= other.squad_cost_mp_mult;
        self.capture_rate_mult *= other.capture_rate_mult;
        self.capture_revert_rate_mult *= other.capture_revert_rate_mult;
        self.damage_add += other.damage_add;
        self.detect_camo_add += other.detect_camo_add;
        self.detect_camo_mult *= other.detect_camo_mult;
        self.received_xp_mult *= other.received_xp_mult;
        self.live.combine(&other.live);
        for m in &other.ability_mods {
            self.ability_mod_mut(&m.ability).combine(m);
        }
    }

    /// The modifiers this rank set aims at ability `stem`, if any.
    pub fn ability_mod(&self, stem: &str) -> Option<&VetAbilityMod> {
        self.ability_mods.iter().find(|m| m.ability == stem)
    }

    pub(crate) fn ability_mod_mut(&mut self, stem: &str) -> &mut VetAbilityMod {
        let i = match self.ability_mods.iter().position(|m| m.ability == stem) {
            Some(i) => i,
            None => {
                self.ability_mods.push(VetAbilityMod::new(stem));
                self.ability_mods.len() - 1
            }
        };
        &mut self.ability_mods[i]
    }

    /// Maximum range of a weapon whose retail far range is `range_far` once these
    /// modifiers apply (`range_weapon_modifier`: multiplication, then addition).
    pub fn weapon_range(&self, range_far: f32) -> f32 {
        if range_far <= 0.0 {
            return range_far;
        }
        (range_far * self.range_mult + self.range_add).max(0.0)
    }

    /// Vision radius once these modifiers apply (`sight_radius_modifier`).
    pub fn sight_radius(&self, base: f32) -> f32 {
        (base * self.sight_mult + self.sight_add).max(0.0)
    }

    /// Armor value once these modifiers apply (`armor_modifier`).
    pub fn armor(&self, base: f32) -> f32 {
        if base <= 0.0 {
            return base;
        }
        (base * self.armor_mult + self.armor_add).max(0.0)
    }

    /// Tooltip parts for the modifiers Milestone 32 decodes (damage, additive range and
    /// sight, maximum health, turn rate and on-the-move accuracy).
    pub fn extra_tooltip_parts(&self) -> Vec<String> {
        let mut out = Vec::new();
        let pct = |v: f32| (v - 1.0) * 100.0;
        if (self.damage_mult - 1.0).abs() > 0.01 {
            out.push(format!("{:+.0}% Dmg", pct(self.damage_mult)));
        }
        if (self.range_mult - 1.0).abs() > 0.01 {
            out.push(format!("{:+.0}% Rng", pct(self.range_mult)));
        }
        if self.range_add.abs() > 0.01 {
            out.push(format!("{:+.0}m Rng", self.range_add));
        }
        if self.sight_add.abs() > 0.01 {
            out.push(format!("{:+.0}m Sight", self.sight_add));
        }
        if (self.max_hp_mult - 1.0).abs() > 0.01 {
            out.push(format!("{:+.0}% HP", pct(self.max_hp_mult)));
        }
        if (self.rotation_mult - 1.0).abs() > 0.01 {
            out.push(format!("{:+.0}% Turn", pct(self.rotation_mult)));
        }
        if (self.moving_accuracy_mult - 1.0).abs() > 0.01 {
            out.push(format!(
                "{:+.0}% Acc moving",
                pct(self.moving_accuracy_mult)
            ));
        }
        out
    }

    /// True when the rank changes nothing the sim models (an ability unlock only).
    pub fn is_ability_only(&self) -> bool {
        let one = |v: f32| (v - 1.0).abs() < 1e-4;
        let zero = |v: f32| v.abs() < 1e-4;
        one(self.accuracy_mult)
            && one(self.received_accuracy_mult)
            && one(self.received_damage_mult)
            && one(self.cooldown_mult)
            && one(self.reload_mult)
            && one(self.armor_mult)
            && one(self.speed_mult)
            && one(self.penetration_mult)
            && one(self.range_mult)
            && one(self.sight_mult)
            && one(self.suppression_mult)
            && zero(self.bonus_hp)
            && one(self.damage_mult)
            && zero(self.range_add)
            && zero(self.sight_add)
            && zero(self.armor_add)
            && one(self.max_hp_mult)
            && one(self.rotation_mult)
            && one(self.turret_traverse_mult)
            && one(self.acceleration_mult)
            && one(self.deceleration_mult)
            && one(self.scatter_mult)
            && one(self.moving_accuracy_mult)
            && one(self.moving_received_accuracy_mult)
    }
}

fn one_f32() -> f32 {
    1.0
}

/// One row of `weapon_bag.cover_table` (`accuracy` / `damage` / `suppression`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CoverMods {
    #[serde(default = "one_f32")]
    pub accuracy_multiplier: f32,
    #[serde(default = "one_f32")]
    pub damage_multiplier: f32,
    #[serde(default = "one_f32")]
    pub suppression_multiplier: f32,
}

impl CoverMods {
    pub const fn new(accuracy: f32, damage: f32, suppression: f32) -> Self {
        Self {
            accuracy_multiplier: accuracy,
            damage_multiplier: damage,
            suppression_multiplier: suppression,
        }
    }

    pub fn as_tuple(self) -> (f32, f32, f32) {
        (
            self.accuracy_multiplier,
            self.damage_multiplier,
            self.suppression_multiplier,
        )
    }
}

/// Retail rifle cover rows used when an RGD omits `cover_table`.
/// Heavy `0.5/0.5/0.5`, Light `0.5/1/0.75`, Garrison `0.45/0.5/0.25`, Negative `1.25/1.25/1.25`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WeaponCoverTable {
    pub heavy: CoverMods,
    pub light: CoverMods,
    pub garrison: CoverMods,
    pub negative: CoverMods,
}

impl Default for WeaponCoverTable {
    fn default() -> Self {
        default_cover_table()
    }
}

/// A weapon without its file counts as small arms.
fn default_point_blank() -> bool {
    true
}

fn default_cover_table() -> WeaponCoverTable {
    WeaponCoverTable {
        heavy: CoverMods::new(0.5, 0.5, 0.5),
        light: CoverMods::new(0.5, 1.0, 0.75),
        garrison: CoverMods::new(0.45, 0.5, 0.25),
        negative: CoverMods::new(1.25, 1.25, 1.25),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeaponStats {
    pub name: String,
    pub damage: f32,
    pub range_near: f32,
    pub range_mid: f32,
    pub range_far: f32,
    /// Raw CoH2 weapon accuracy (multiplied by `target.target_size` in combat!).
    pub acc_near: f32,
    pub acc_mid: f32,
    pub acc_far: f32,
    pub pen_near: f32,
    pub pen_mid: f32,
    pub pen_far: f32,
    pub cooldown_secs: f32,
    pub mag_size: u32,
    pub reload_secs: f32,
    /// Number of rounds fired per burst cycle (`1` for bolt-action rifles & cannons, `>1` for SMGs/HMGs).
    pub rounds_per_burst: u32,
    pub moving_acc_mult: f32,
    pub moving_cooldown_mult: f32,
    pub disable_moving_firing: bool,
    pub suppression_per_shot: f32,
    /// Retail `suppression.nearby_suppression_radius` (m): HMGs also suppress nearby enemy infantry.
    #[serde(default)]
    pub nearby_suppression_radius: f32,
    /// Retail `suppression.nearby_suppression_multiplier`: share of suppression applied to nearby squads.
    #[serde(default)]
    pub nearby_suppression_mult: f32,
    pub aoe_radius: f32,
    pub is_cannon: bool,
    pub is_mortar: bool,
    /// Retail `deflection_damage_multiplier` (`weapon+0xbc`).
    /// A bounce deals `damage * multiplier` only when this is `> 0`.
    /// `has_deflection_damage == 0` forces it to zero (clean deflect).
    #[serde(default)]
    pub deflection_damage_multiplier: f32,
    /// Average of `aim.fire_aim_time` min/max. Multiplied by the distance aim curve.
    #[serde(default)]
    pub aim_time_secs: f32,
    #[serde(default = "one_f32")]
    pub aim_mult_near: f32,
    #[serde(default = "one_f32")]
    pub aim_mult_mid: f32,
    #[serde(default = "one_f32")]
    pub aim_mult_far: f32,
    /// `fire.wind_up` seconds before the shot or burst.
    #[serde(default)]
    pub wind_up_secs: f32,
    /// `fire.wind_down` seconds after the shot or burst.
    #[serde(default)]
    pub wind_down_secs: f32,
    /// `cooldown.duration_multiplier` near/mid/far.
    #[serde(default = "one_f32")]
    pub cd_mult_near: f32,
    #[serde(default = "one_f32")]
    pub cd_mult_mid: f32,
    #[serde(default = "one_f32")]
    pub cd_mult_far: f32,
    /// `reload.duration_multiplier` near/mid/far.
    #[serde(default = "one_f32")]
    pub reload_mult_near: f32,
    #[serde(default = "one_f32")]
    pub reload_mult_mid: f32,
    #[serde(default = "one_f32")]
    pub reload_mult_far: f32,
    /// Average `burst.duration` when `burst.can_burst` is set. `0` for single-fire weapons.
    #[serde(default)]
    pub burst_duration_secs: f32,
    /// Retail `burst.duration_multiplier` near/mid/far: the burst shortens with range
    /// (MP40 `0.75 / 0.5 / 0.25`) and lengthens up close on HMGs (MG42 `1.5 / 1.25 / 1`).
    #[serde(default = "one_f32")]
    pub burst_dur_mult_near: f32,
    #[serde(default = "one_f32")]
    pub burst_dur_mult_mid: f32,
    #[serde(default = "one_f32")]
    pub burst_dur_mult_far: f32,
    /// Retail `burst.rate_of_fire_multiplier` near/mid/far (MP40 `1 / 0.875 / 0.75`).
    #[serde(default = "one_f32")]
    pub burst_rof_mult_near: f32,
    #[serde(default = "one_f32")]
    pub burst_rof_mult_mid: f32,
    #[serde(default = "one_f32")]
    pub burst_rof_mult_far: f32,
    /// Retail `moving.burst_multiplier`: burst length while walking (MP40 `0.375`).
    #[serde(default = "one_f32")]
    pub moving_burst_mult: f32,
    /// Milestone 48: average retail `burst.rate_of_fire` (rounds a second) of a burst
    /// weapon, so a burst's rounds follow `duration * rate` at every range without the
    /// rounding of [`Self::rounds_per_burst`]. `0` on single-fire and offline weapons.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub burst_rate_of_fire: f32,
    /// Milestone 48: average retail `aim.ready_aim_time`, spent once when the weapon takes a
    /// new target (not part of the shot cycle).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub ready_aim_time_secs: f32,
    /// Per-weapon `weapon_bag.cover_table` rows.
    #[serde(default = "default_cover_table")]
    pub cover_table: WeaponCoverTable,
    /// Retail `behaviour.point_blank`: cover is worth nothing against it within
    /// `tuning.rgd` `combat.point_blank_range`. True of small arms, false of most cannons.
    #[serde(default = "default_point_blank")]
    pub point_blank: bool,
    /// Retail `area_effect` falloff and per-squad member cap for this weapon's blasts.
    #[serde(default)]
    pub aoe: AoeProfile,
    /// Retail `tracking.normal.speed_horizontal` (degrees per second): how fast a turret
    /// or a gun on its carriage traverses. `0` when the weapon authors none.
    #[serde(default)]
    pub traverse_deg_per_sec: f32,
    /// Retail `range.distance.far` when it is shorter than `range.max`: the far accuracy and
    /// penetration band. [`Self::range_far`] is the maximum firing range (`range.max`).
    /// `0` means the band ends at the maximum range.
    #[serde(default)]
    pub range_far_band: f32,
    /// Retail `suppression.target_suppressed_multipliers.accuracy_multiplier`: this weapon's
    /// accuracy against a suppressed (yellow) soldier. 0.5 on most retail weapons.
    #[serde(default = "default_target_suppressed_acc")]
    pub target_suppressed_acc_mult: f32,
    /// Retail `target_suppressed_multipliers.damage_multiplier` (1.0 on line weapons).
    #[serde(default = "one_f32")]
    pub target_suppressed_dmg_mult: f32,
    /// Retail `suppression.target_pinned_multipliers.accuracy_multiplier`: accuracy against
    /// a pinned (red) soldier. 0.25 on most retail weapons.
    #[serde(default = "default_target_pinned_acc")]
    pub target_pinned_acc_mult: f32,
    /// Retail `target_pinned_multipliers.damage_multiplier` (1.0 on line weapons).
    #[serde(default = "one_f32")]
    pub target_pinned_dmg_mult: f32,
    /// Milestone 53 (BUG-092): retail `weapon_bag.target_type_table` row for
    /// `unit_type infantry`, `weapon_multipliers.accuracy_multiplier`: applied to every shot
    /// at a soldier squad. Live 4.0.24336.0: 1.0 on the ZiS-3 (`zis3_76mm_m1942__at_gun_mp`).
    #[serde(default = "one_f32")]
    pub infantry_acc_mult: f32,
    /// The same row's `damage_multiplier`: ZiS-3 0.25, so a 160 HP shell deals 40 to a
    /// soldier. 1.0 on weapons without the row (the SU-76 gun authors an empty table).
    #[serde(default = "one_f32")]
    pub infantry_dmg_mult: f32,
    /// Retail `suppression.target_suppressed_multipliers.suppression_multiplier`: the share of
    /// this weapon's suppression a squad already suppressed (yellow) still takes, per round
    /// (Milestone 52, BUG-081). Live 4.0.24336.0: 0.5 on nearly every weapon, the Maxim 0.65.
    #[serde(
        default = "default_target_suppressed_supp",
        skip_serializing_if = "is_default_target_suppressed_supp"
    )]
    pub target_suppressed_supp_mult: f32,
    /// Retail `suppression.target_pinned_multipliers.suppression_multiplier`: the share a
    /// pinned (red) squad still takes (0.1 on every live weapon).
    #[serde(
        default = "default_target_pinned_supp",
        skip_serializing_if = "is_default_target_pinned_supp"
    )]
    pub target_pinned_supp_mult: f32,
    /// Retail `area_effect.suppression` `[near, mid, far]`: suppression a blast lays on
    /// squads in its near / mid / far band (the GrW 34 81 mm mortar `1.0 / 0.75 / 0.5`).
    /// All zero for weapons without a blast.
    #[serde(default, skip_serializing_if = "is_zero_triplet")]
    pub aoe_suppression: [f32; 3],
    /// Retail `area_effect.damage_friendly` `[near, mid, far]`: what a blast deals the firer's
    /// own side at each band, in place of `area_effect.damage`. All zero without
    /// `has_friendly_fire`; `None` where no weapon file was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aoe_friendly: Option<[f32; 3]>,
    /// Retail weapon blueprint stem this profile was read from (`panzer_4_75mm_mp`), the
    /// key Milestone 38 picks per-weapon sounds by. Empty for offline profiles.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub weapon_stem: String,
    /// Retail `damage.on_penetrated_actions` `trigger_critical_action soldier_sniped`
    /// (Milestone 63): a hit on a foot soldier at or below this share of his full health
    /// kills him. `1.0` for the sniper rifles (whose `damage` is 0: the critical is
    /// the kill), 0.75 for the Jaeger Light Infantry G43, 0.4 for the Pathfinders' scoped
    /// Garand. `0` for every other weapon.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub snipe_health_frac: f32,
    /// Milestone 63: the retail weapon authors `damage` 0 and kills through the sniped
    /// critical alone (the G43 and Mosin sniper rifles). [`Self::damage`] is then only the
    /// stand-in that carries the hit: vehicles and structures take nothing from it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub snipe_only: bool,
    /// Retail `behaviour.attack_ground_type` is not 0: the weapon takes an Attack Ground
    /// order. `None`: no weapon file was read (`combat::attack_ground` goes by role).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_ground: Option<bool>,
    /// Retail `priority.penetration`: how much this weapon's automatic targeting cares
    /// whether it penetrates (40 a tank gun, 2 a rifle; `combat::target_choice`). `0`: not
    /// read.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub penetration_priority: f32,
    /// Retail `scatter.angle_scatter` (degrees): the lateral spread cone of a missed shot.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub scatter_angle_deg: f32,
    /// Retail `scatter.distance_scatter_max` (m): the longest a miss lands short or long.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub scatter_distance_max: f32,
    /// Retail `scatter.distance_scatter_ratio`: short/long miss per metre of range.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub scatter_distance_ratio: f32,
    /// Retail `scatter.distance_scatter_offset`.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub scatter_distance_offset: f32,
    /// Retail `scatter.fow_angle_multiplier` / `fow_distance_multiplier`: how much wider and
    /// deeper it scatters round a point its side does not see.
    #[serde(default = "one_f32", skip_serializing_if = "is_one_f32")]
    pub scatter_fow_angle_mult: f32,
    #[serde(default = "one_f32", skip_serializing_if = "is_one_f32")]
    pub scatter_fow_distance_mult: f32,
    /// Retail `projectile.projectile` entity stem (shells, rockets, mortar rounds).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub projectile_stem: String,
    /// Retail `projectile_ext.speed` (m/s) of [`Self::projectile_stem`]. `0`: hitscan.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub projectile_speed: f32,
    /// Retail `fx_tracer_speed` (m/s) of small arms tracers.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub tracer_speed: f32,
    /// Milestone 70 (BUG-288): what the blueprint says about structures: blast penetration,
    /// `building_damage` bands and the `target_type_table` rows naming a structure type.
    #[serde(
        default,
        skip_serializing_if = "crate::combat::structure_armor::StructureProfile::is_default"
    )]
    pub structure: crate::combat::structure_armor::StructureProfile,
    /// Milestone 52: half the retail `aim.fire_aim_time` `max - min` (s). Each soldier
    /// draws his own aim time inside `aim_time_secs ± this` ([`Self::cycle_jitter_secs`]).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub aim_time_spread_secs: f32,
    /// Milestone 52: half the retail `cooldown.duration` `max - min` (s).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub cooldown_spread_secs: f32,
    /// Milestone 52: half the retail `burst.duration` `max - min` (s).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub burst_duration_spread_secs: f32,
    /// Milestone 52: half the retail `reload.duration` `max - min` (s).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub reload_spread_secs: f32,
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

/// Retail default (955 of 1,286 weapons): suppressed soldiers are hit at half accuracy.
pub const RETAIL_TARGET_SUPPRESSED_ACC_MULT: f32 = 0.5;
/// Retail default: pinned soldiers are hit at a quarter of the accuracy.
pub const RETAIL_TARGET_PINNED_ACC_MULT: f32 = 0.25;

/// Retail `target_suppressed_multipliers.suppression_multiplier` of nearly every weapon.
pub const RETAIL_TARGET_SUPPRESSED_SUPP_MULT: f32 = 0.5;
/// Retail `target_pinned_multipliers.suppression_multiplier` of every weapon.
pub const RETAIL_TARGET_PINNED_SUPP_MULT: f32 = 0.1;

fn default_target_suppressed_supp() -> f32 {
    RETAIL_TARGET_SUPPRESSED_SUPP_MULT
}

fn default_target_pinned_supp() -> f32 {
    RETAIL_TARGET_PINNED_SUPP_MULT
}

fn is_default_target_suppressed_supp(v: &f32) -> bool {
    *v == RETAIL_TARGET_SUPPRESSED_SUPP_MULT
}

fn is_default_target_pinned_supp(v: &f32) -> bool {
    *v == RETAIL_TARGET_PINNED_SUPP_MULT
}

fn is_one_f32(v: &f32) -> bool {
    *v == 1.0
}

fn is_zero_triplet(v: &[f32; 3]) -> bool {
    v.iter().all(|x| *x == 0.0)
}

fn default_target_suppressed_acc() -> f32 {
    RETAIL_TARGET_SUPPRESSED_ACC_MULT
}

fn default_target_pinned_acc() -> f32 {
    RETAIL_TARGET_PINNED_ACC_MULT
}

/// Retail `weapon_bag.area_effect` damage falloff. Distances are metres from the impact;
/// multipliers are relative to the blast's damage at its centre (`near` is `1.0`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AoeProfile {
    /// `distance.near / mid / far` as fractions of the blast radius.
    pub near_frac: f32,
    pub mid_frac: f32,
    pub far_frac: f32,
    /// `damage.mid / damage.near` and `damage.far / damage.near`.
    pub mid_mult: f32,
    pub far_mult: f32,
    /// `damage_max_members_per_squad`: soldiers of one squad a single blast may hurt,
    /// closest first. Negative means every soldier in the radius.
    pub max_members: i32,
    /// Retail `damage.near` (Milestone 63): the share of the weapon's damage a blast deals
    /// at its centre. Mortars author 0.85, the Tiger and IS-2 guns 0.75, the Luchs 0.6.
    #[serde(default = "default_aoe_near_mult")]
    pub near_mult: f32,
}

fn default_aoe_near_mult() -> f32 {
    1.0
}

impl Default for AoeProfile {
    /// The retail 81 mm mortar's shape (`m1_81mm_mortar_barrage_mp`: radius 4, bands
    /// 1 / 2 / 3 m, damage 0.85 / 0.5 / 0.25, no member cap), scaled to any radius.
    fn default() -> Self {
        Self {
            near_frac: 0.25,
            mid_frac: 0.5,
            far_frac: 0.75,
            mid_mult: 0.5 / 0.85,
            far_mult: 0.25 / 0.85,
            max_members: -1,
            near_mult: 1.0,
        }
    }
}

impl AoeProfile {
    /// Damage multiplier `d` metres from the impact of a `radius` m blast: the retail
    /// `near` share inside `near`, linear to `mid` and `far`, `far` out to the radius,
    /// nothing beyond.
    pub fn falloff(&self, d: f32, radius: f32) -> f32 {
        self.near_mult * self.shape(d, radius)
    }

    /// [`Self::falloff`] relative to the centre (`1.0` inside `near`).
    pub fn shape(&self, d: f32, radius: f32) -> f32 {
        let r = radius.max(0.01);
        if d > r {
            return 0.0;
        }
        let near = self.near_frac * r;
        let mid = (self.mid_frac * r).max(near);
        let far = (self.far_frac * r).max(mid);
        if d <= near {
            1.0
        } else if d <= mid {
            let t = (d - near) / (mid - near).max(1e-4);
            1.0 + (self.mid_mult - 1.0) * t
        } else if d <= far {
            let t = (d - mid) / (far - mid).max(1e-4);
            self.mid_mult + (self.far_mult - self.mid_mult) * t
        } else {
            self.far_mult
        }
    }
}

impl Default for WeaponStats {
    fn default() -> Self {
        Self {
            name: String::new(),
            damage: 0.0,
            range_near: 0.0,
            range_mid: 0.0,
            range_far: 0.0,
            acc_near: 0.0,
            acc_mid: 0.0,
            acc_far: 0.0,
            pen_near: 0.0,
            pen_mid: 0.0,
            pen_far: 0.0,
            cooldown_secs: 0.0,
            mag_size: 1,
            reload_secs: 0.0,
            rounds_per_burst: 1,
            moving_acc_mult: 1.0,
            moving_cooldown_mult: 1.0,
            disable_moving_firing: false,
            suppression_per_shot: 0.0,
            nearby_suppression_radius: 0.0,
            nearby_suppression_mult: 0.0,
            aoe_radius: 0.0,
            is_cannon: false,
            is_mortar: false,
            deflection_damage_multiplier: 0.0,
            aim_time_secs: 0.0,
            aim_mult_near: 1.0,
            aim_mult_mid: 1.0,
            aim_mult_far: 1.0,
            wind_up_secs: 0.0,
            wind_down_secs: 0.0,
            cd_mult_near: 1.0,
            cd_mult_mid: 1.0,
            cd_mult_far: 1.0,
            reload_mult_near: 1.0,
            reload_mult_mid: 1.0,
            reload_mult_far: 1.0,
            burst_duration_secs: 0.0,
            burst_dur_mult_near: 1.0,
            burst_dur_mult_mid: 1.0,
            burst_dur_mult_far: 1.0,
            burst_rof_mult_near: 1.0,
            burst_rof_mult_mid: 1.0,
            burst_rof_mult_far: 1.0,
            moving_burst_mult: 1.0,
            burst_rate_of_fire: 0.0,
            ready_aim_time_secs: 0.0,
            cover_table: default_cover_table(),
            point_blank: default_point_blank(),
            aoe: AoeProfile::default(),
            snipe_health_frac: 0.0,
            snipe_only: false,
            attack_ground: None,
            penetration_priority: 0.0,
            traverse_deg_per_sec: 0.0,
            range_far_band: 0.0,
            target_suppressed_acc_mult: RETAIL_TARGET_SUPPRESSED_ACC_MULT,
            target_suppressed_dmg_mult: 1.0,
            target_pinned_acc_mult: RETAIL_TARGET_PINNED_ACC_MULT,
            target_pinned_dmg_mult: 1.0,
            infantry_acc_mult: 1.0,
            infantry_dmg_mult: 1.0,
            target_suppressed_supp_mult: RETAIL_TARGET_SUPPRESSED_SUPP_MULT,
            target_pinned_supp_mult: RETAIL_TARGET_PINNED_SUPP_MULT,
            aoe_suppression: [0.0; 3],
            aoe_friendly: None,
            weapon_stem: String::new(),
            scatter_angle_deg: 0.0,
            scatter_distance_max: 0.0,
            scatter_distance_ratio: 0.0,
            scatter_distance_offset: 0.0,
            scatter_fow_angle_mult: 1.0,
            scatter_fow_distance_mult: 1.0,
            projectile_stem: String::new(),
            projectile_speed: 0.0,
            tracer_speed: 0.0,
            structure: Default::default(),
            aim_time_spread_secs: 0.0,
            cooldown_spread_secs: 0.0,
            burst_duration_spread_secs: 0.0,
            reload_spread_secs: 0.0,
        }
    }
}

/// Floor (s) on a computed magazine cycle, so a blank profile divides by something.
pub const MIN_CYCLE_SECS: f32 = 0.125;

impl WeaponStats {
    /// Whether the retail scatter block was read (`angle_scatter` or distance scatter).
    pub fn has_retail_scatter(&self) -> bool {
        self.scatter_angle_deg > 0.0 || self.scatter_distance_max > 0.0
    }

    /// Retail miss scatter at `dist` m: `(lateral half-width, short/long half-depth)` in m.
    /// Lateral spread is the `angle_scatter` cone; depth is `distance_scatter_ratio` per
    /// metre of range, capped at `distance_scatter_max`.
    pub fn scatter_extent(&self, dist: f32) -> (f32, f32) {
        let d = dist.max(0.0);
        let lateral = d * (self.scatter_angle_deg.max(0.0).to_radians() * 0.5).ptan();
        let depth =
            (d * self.scatter_distance_ratio.max(0.0)).min(self.scatter_distance_max.max(0.0));
        (lateral, depth)
    }

    /// The gun aims at a point its side does not see: it scatters by its fog multipliers.
    pub fn aim_into_fog(&mut self) {
        self.scatter_angle_deg *= self.scatter_fow_angle_mult;
        self.scatter_distance_ratio *= self.scatter_fow_distance_mult;
        self.scatter_distance_max *= self.scatter_fow_distance_mult;
    }

    /// Where a missed shell lands: `(x, z)` around `(tx, tz)` fired from `(ax, az)`, from two
    /// uniform rolls in `[0, 1)`. `None` without retail scatter numbers.
    /// `distance_scatter_offset` takes that share off the short side, as it does for a barrage
    /// ([`crate::indirect::retail_barrages::RetailShell::scatter`]): a miss tends to go long.
    pub fn scatter_point(
        &self,
        ax: f32,
        az: f32,
        tx: f32,
        tz: f32,
        u_lat: f32,
        u_depth: f32,
    ) -> Option<(f32, f32)> {
        if !self.has_retail_scatter() {
            return None;
        }
        let (dx, dz) = (tx - ax, tz - az);
        let dist = (dx * dx + dz * dz).sqrt();
        if dist < 1e-3 {
            return Some((tx, tz));
        }
        let (fx, fz) = (dx / dist, dz / dist);
        let (lat, depth) = self.scatter_extent(dist);
        let l = (u_lat * 2.0 - 1.0) * lat;
        let short = (1.0 - self.scatter_distance_offset).clamp(0.0, 1.0);
        let d = (u_depth * (short + 1.0) - short) * depth;
        Some((tx + fx * d + fz * l, tz + fz * d - fx * l))
    }

    /// Seconds a round takes to fly `dist` m: the projectile's speed, else the tracer's.
    /// `0` for weapons that author neither.
    pub fn flight_secs(&self, dist: f32) -> f32 {
        let v = if self.projectile_speed > 0.0 {
            self.projectile_speed
        } else {
            self.tracer_speed
        };
        if v > 0.0 { dist.max(0.0) / v } else { 0.0 }
    }

    /// Where the far accuracy / penetration band starts: retail `range.distance.far`
    /// ([`Self::range_far_band`]) or, without one, the maximum range.
    pub fn far_breakpoint(&self) -> f32 {
        if self.range_far_band > 0.0 {
            self.range_far_band.min(self.range_far.max(0.0))
        } else {
            self.range_far
        }
    }

    pub fn interp_accuracy(&self, dist: f32) -> f32 {
        let (near, mid, far) =
            fixup_distance_breakpoints(self.range_near, self.range_mid, self.far_breakpoint());
        let dist = clamp_shot_distance(dist, 0.0, self.range_far.max(0.0));
        interp3(
            dist,
            near,
            mid,
            far,
            self.acc_near,
            self.acc_mid,
            self.acc_far,
        )
    }

    pub fn interp_penetration(&self, dist: f32) -> f32 {
        let (near, mid, far) =
            fixup_distance_breakpoints(self.range_near, self.range_mid, self.far_breakpoint());
        let dist = clamp_shot_distance(dist, 0.0, self.range_far.max(0.0));
        interp3(
            dist,
            near,
            mid,
            far,
            self.pen_near,
            self.pen_mid,
            self.pen_far,
        )
    }

    fn distance_sample(&self, dist: f32, near_v: f32, mid_v: f32, far_v: f32) -> f32 {
        let (near, mid, far) =
            fixup_distance_breakpoints(self.range_near, self.range_mid, self.far_breakpoint());
        let dist = clamp_shot_distance(dist, 0.0, self.range_far.max(0.0));
        interp3(dist, near, mid, far, near_v, mid_v, far_v)
    }

    /// Seconds one burst lasts at `dist`: retail `burst.duration` times
    /// `burst.duration_multiplier(dist)`, times `moving.burst_multiplier` on the move.
    /// German Pioneer MP40 (`1.75-2.5 s`, `0.75 / 0.5 / 0.25`): 1.59 s near, 1.06 s mid,
    /// 0.53 s far. `0` for single-fire weapons.
    pub fn burst_secs(&self, dist: f32, moving: bool) -> f32 {
        let mv = if moving {
            self.moving_burst_mult.max(0.0)
        } else {
            1.0
        };
        (self.burst_duration_secs.max(0.0)
            * self
                .distance_sample(
                    dist,
                    self.burst_dur_mult_near,
                    self.burst_dur_mult_mid,
                    self.burst_dur_mult_far,
                )
                .max(0.0)
            * mv)
            .max(0.0)
    }

    /// Rounds one soldier fires in one burst at `dist`: [`Self::rounds_per_burst`] (the
    /// unscaled `burst.duration * burst.rate_of_fire`) scaled by the distance duration and
    /// rate-of-fire curves and the moving burst multiplier. At least `1`. Weapons with a
    /// single round per burst stay at `1`.
    pub fn rounds_in_burst(&self, dist: f32, moving: bool) -> u32 {
        let full = self.rounds_per_burst.max(1);
        if (full <= 1 && self.burst_rate_of_fire <= 0.0) || self.burst_duration_secs <= 0.0 {
            return full;
        }
        // Milestone 48: round once, from the exact retail count (rounding the flat
        // `rounds_per_burst` first and scaling it after drifted a round on some guns).
        (self.burst_rounds_exact(dist, moving).round() as u32).max(1)
    }

    /// Rounds one burst fires, from a uniform `roll` in `[0, 1)`: the whole rounds of
    /// [`Self::burst_rounds_exact`], and one more as often as its fraction says, so that bursts
    /// average what the file fires. Rounding each to the nearest cost a Thompson at long range
    /// 15% of its fire and gave an MP 44 there 16% more than it has.
    pub fn rounds_this_burst(&self, dist: f32, moving: bool, roll: f32) -> u32 {
        let exact = self.burst_rounds_exact(dist, moving);
        let whole = exact.floor();
        // A hair under a whole number is that number (float noise of the curves).
        let more = exact - whole > roll.clamp(0.0, 0.999) && exact - whole > 1e-3;
        (whole as u32 + u32::from(more)).max(1)
    }

    /// Milestone 48: the retail average rounds in one burst at `dist`, unrounded:
    /// `burst.duration * duration_mult(dist) * moving * rate_of_fire * rate_mult(dist)`,
    /// at least one. Single-fire weapons fire `1`; offline weapons without a decoded rate
    /// scale [`Self::rounds_per_burst`].
    pub fn burst_rounds_exact(&self, dist: f32, moving: bool) -> f32 {
        if self.burst_duration_secs <= 0.0 {
            return self.rounds_per_burst.max(1) as f32;
        }
        let rate = if self.burst_rate_of_fire > 0.0 {
            self.burst_rate_of_fire
        } else {
            self.rounds_per_burst.max(1) as f32 / self.burst_duration_secs
        };
        let rof_scale = self
            .distance_sample(
                dist,
                self.burst_rof_mult_near,
                self.burst_rof_mult_mid,
                self.burst_rof_mult_far,
            )
            .max(0.0);
        (self.burst_secs(dist, moving) * rate * rof_scale).max(1.0)
    }

    /// Retail time between shots that do not reload the magazine.
    /// `aim * aim_mult(dist) + wind_up + burst(dist) + wind_down + cooldown * cd_mult(dist) * moving * vet`.
    pub fn effective_shot_cycle_secs(&self, dist: f32, moving: bool, vet_cd_mult: f32) -> f32 {
        let aim = self.aim_time_secs.max(0.0)
            * self
                .distance_sample(
                    dist,
                    self.aim_mult_near,
                    self.aim_mult_mid,
                    self.aim_mult_far,
                )
                .max(0.0);
        let moving_cd = if moving {
            self.moving_cooldown_mult
        } else {
            1.0
        };
        let cooldown = self.cooldown_secs.max(0.0)
            * self
                .distance_sample(dist, self.cd_mult_near, self.cd_mult_mid, self.cd_mult_far)
                .max(0.0)
            * moving_cd.max(0.0)
            * vet_cd_mult.max(0.0);
        (aim + self.wind_up_secs.max(0.0)
            + self.burst_secs(dist, moving)
            + self.wind_down_secs.max(0.0)
            + cooldown)
            .max(0.0)
    }

    /// Shot-to-shot time when the clip runs dry: the retail weapon state machine still
    /// aims, winds up, fires and winds down for the last round, then reloads instead of
    /// cooling down. `aim + wind_up + burst + wind_down + reload` (no `cooldown`).
    ///
    /// Single-shot guns (`reload/frequency 0`: every AT gun, tank cannon and launcher)
    /// take this cycle on every shot: ZiS-3 `0.19 + 0.125 + 1.0 + 4.425 = 5.74 s`, PaK 40
    /// and 6-pounder `0.19 + 0.25 + 0.5 + 3.8 = 4.74 s`, M1 57 mm
    /// `0.125 + 0.3 + 1.5 + 2.25 = 4.18 s`, Raketenwerfer 43 `0.31 + 0 + 0.5 + 4.05 = 4.86 s`.
    pub fn effective_reload_cycle_secs(&self, dist: f32, vet_reload_mult: f32) -> f32 {
        let aim = self.aim_time_secs.max(0.0)
            * self
                .distance_sample(
                    dist,
                    self.aim_mult_near,
                    self.aim_mult_mid,
                    self.aim_mult_far,
                )
                .max(0.0);
        aim + self.wind_up_secs.max(0.0)
            + self.burst_secs(dist, false)
            + self.wind_down_secs.max(0.0)
            + self.effective_reload_secs(dist, vet_reload_mult)
    }

    /// Milestone 47: the full retail shell-to-shell time of an indirect-fire weapon:
    /// `aim + wind_up + burst + wind_down + cooldown + reload`. Every multiplayer mortar in
    /// the live archive reloads after each shell (`reload/frequency 0`) and authors either a
    /// cooldown or a reload, never both: M1 81 mm `0.5 + 2.0 + 2.0 + 6.0 = 10.5 s`, GrW 34
    /// `10.5 s`, PM-41 82 mm `0.5 + 2.125 + 1.0 + 7.5 = 11.1 s`, HM-38 120 mm
    /// `0.5 + 1.5 + 1.125 + 8.9 = 12.0 s`, ML 3-inch `1.0 + 2.1 + 1.2 + 6.0 = 10.3 s`,
    /// M2 60 mm `8.5 s`, GrW 34 half-track `0.5 + 2.3 + 1.5 + 6.0 = 10.3 s`. A weapon
    /// with a magazine reloads once per clip (the reload is shared out over the clip).
    pub fn mortar_shot_cycle_secs(&self, dist: f32, vet_cd_mult: f32, vet_reload_mult: f32) -> f32 {
        let reload =
            self.effective_reload_secs(dist, vet_reload_mult) / self.mag_size.max(1) as f32;
        self.effective_shot_cycle_secs(dist, false, vet_cd_mult) + reload
    }

    /// `reload.duration * reload.duration_multiplier(dist) * vet`.
    pub fn effective_reload_secs(&self, dist: f32, vet_reload_mult: f32) -> f32 {
        (self.reload_secs.max(0.0)
            * self
                .distance_sample(
                    dist,
                    self.reload_mult_near,
                    self.reload_mult_mid,
                    self.reload_mult_far,
                )
                .max(0.0)
            * vet_reload_mult.max(0.0))
        .max(0.0)
    }

    /// Milestone 52: one soldier's deviation (s) from the average shot cycle, drawn from the
    /// retail `min..max` spreads of the phases that cycle holds: fire aim (times the
    /// distance aim curve), burst (times its distance and moving curves) and cooldown (times
    /// its distance, moving and veterancy multipliers), or reload instead of cooldown when
    /// the clip runs dry. `u` are three uniform rolls in `0..1`. Each phase is uniform in
    /// retail, so the deviation averages zero: the squad's fire rate is unchanged, only
    /// each soldier's rhythm drifts apart from his squadmates'.
    #[allow(clippy::too_many_arguments)]
    pub fn cycle_jitter_secs(
        &self,
        dist: f32,
        moving: bool,
        vet_cd_mult: f32,
        vet_reload_mult: f32,
        reload: bool,
        u: [f32; 3],
    ) -> f32 {
        let centred = |r: f32| (r.clamp(0.0, 1.0) - 0.5) * 2.0;
        let aim = self.aim_time_spread_secs.max(0.0)
            * self
                .distance_sample(
                    dist,
                    self.aim_mult_near,
                    self.aim_mult_mid,
                    self.aim_mult_far,
                )
                .max(0.0);
        let mv = if moving && !reload {
            self.moving_burst_mult.max(0.0)
        } else {
            1.0
        };
        let burst = self.burst_duration_spread_secs.max(0.0)
            * self
                .distance_sample(
                    dist,
                    self.burst_dur_mult_near,
                    self.burst_dur_mult_mid,
                    self.burst_dur_mult_far,
                )
                .max(0.0)
            * mv;
        let last = if reload {
            self.reload_spread_secs.max(0.0)
                * self
                    .distance_sample(
                        dist,
                        self.reload_mult_near,
                        self.reload_mult_mid,
                        self.reload_mult_far,
                    )
                    .max(0.0)
                * vet_reload_mult.max(0.0)
        } else {
            let moving_cd = if moving {
                self.moving_cooldown_mult.max(0.0)
            } else {
                1.0
            };
            self.cooldown_spread_secs.max(0.0)
                * self
                    .distance_sample(dist, self.cd_mult_near, self.cd_mult_mid, self.cd_mult_far)
                    .max(0.0)
                * moving_cd
                * vet_cd_mult.max(0.0)
        };
        aim * centred(u[0]) + burst * centred(u[1]) + last * centred(u[2])
    }

    /// Accuracy, damage, and suppression multipliers from this weapon's `cover_table`.
    /// Open ground is `1`. Garrison uses `tp_garrison_cover` instead of the terrain row.
    pub fn received_cover_mods(
        &self,
        garrisoned: bool,
        cover: crate::CoverLevel,
    ) -> (f32, f32, f32) {
        if garrisoned {
            return self.cover_table.garrison.as_tuple();
        }
        match cover {
            crate::CoverLevel::Open => (1.0, 1.0, 1.0),
            crate::CoverLevel::Light => self.cover_table.light.as_tuple(),
            crate::CoverLevel::Heavy => self.cover_table.heavy.as_tuple(),
        }
    }

    /// [`Self::received_cover_mods`] for a target that may stand on open road. A
    /// target with no positive cover on Negative ground takes `cover_table.negative`
    /// (retail `tp_negative`: x1.25 accuracy and damage, x1.5 suppression).
    pub fn received_cover_mods_on(
        &self,
        garrisoned: bool,
        cover: crate::CoverLevel,
        on_negative_cover: bool,
    ) -> (f32, f32, f32) {
        if !garrisoned && on_negative_cover && cover == crate::CoverLevel::Open {
            return self.cover_table.negative.as_tuple();
        }
        self.received_cover_mods(garrisoned, cover)
    }
}

/// Clamp a shot distance into `[range_min, range_max]` before the near/mid/far curve
/// (`dist = min(dist, range.max)` then `dist = max(dist, range.min)`).
/// One retail infantry anti-tank snare: the ability, the weapon its accessory slot item
/// fires, and the numbers (`AttribArchive.sga`: `attrib/abilities/**/<ability>.rgd`
/// `ability_bag.range/cost/recharge_time` → `accessory_weapon_item` →
/// `attrib/slot_item/**` → `attrib/weapon/**/<weapon>.rgd weapon_bag.damage`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailAtSnare {
    pub ability: &'static str,
    pub weapon: &'static str,
    pub damage: f32,
    /// Ability cast range (m).
    pub range: f32,
    pub cost_mun: f32,
    pub recharge_secs: f32,
    /// Milestone 48: `weapon_bag.penetration` near / mid / far, rolled against the facing
    /// armor like any shot ([`Self::penetration_at`]).
    pub penetration: [f32; 3],
    /// `weapon_bag.range.max` of the snare weapon (m): every snare weapon authors `-1`
    /// distance bands, so the bands run from 0 to this range.
    pub weapon_range: f32,
    /// `post_damage_actions` weight of the `vehicle_damage_engine_snare` critical
    /// (95 for Panzerfausts and HEAT, 50 for grenades and rifle grenades); the critical
    /// only lands on a hull below 75% health.
    pub engine_snare_weight: u32,
}

/// Every retail infantry AT snare, audited against `AttribArchive.sga`. Every Panzerfaust,
/// RPG-43, M9A1 AT rifle grenade and No. 73 HEAT grenade deals 100; the Assault RPG-40
/// deals 50 and the Grenadier Gw.Gr.61 AT rifle grenade 40.
pub const RETAIL_AT_SNARES: &[RetailAtSnare] = &[
    RetailAtSnare {
        ability: "anti_tank_grenade_mp",
        weapon: "rpg_43_anti_tank_grenade_mp",
        damage: 100.0,
        range: 15.0,
        cost_mun: 25.0,
        recharge_secs: 30.0,
        penetration: [100.0, 100.0, 100.0],
        weapon_range: 20.0,
        engine_snare_weight: 50,
    },
    RetailAtSnare {
        ability: "anti_tank_grenade_partisan_mp",
        weapon: "rpg_43_anti_tank_grenade_mp",
        damage: 100.0,
        range: 15.0,
        cost_mun: 25.0,
        recharge_secs: 30.0,
        penetration: [100.0, 100.0, 100.0],
        weapon_range: 20.0,
        engine_snare_weight: 50,
    },
    RetailAtSnare {
        ability: "conscript_anti_tank_grenade_assault_mp",
        weapon: "conscript_rpg_40_anti_tank_grenade_assault_mp",
        damage: 50.0,
        range: 18.0,
        cost_mun: 25.0,
        recharge_secs: 30.0,
        penetration: [150.0, 150.0, 150.0],
        weapon_range: 50.0,
        engine_snare_weight: 50,
    },
    RetailAtSnare {
        ability: "grenadier_panzerfaust_mp",
        weapon: "panzerfaust_atw_mp",
        damage: 100.0,
        range: 18.0,
        cost_mun: 25.0,
        recharge_secs: 20.0,
        penetration: [160.0, 150.0, 140.0],
        weapon_range: 30.0,
        engine_snare_weight: 95,
    },
    RetailAtSnare {
        ability: "osttruppen_panzerfaust_mp",
        weapon: "panzerfaust_atw_mp",
        damage: 100.0,
        range: 15.0,
        cost_mun: 25.0,
        recharge_secs: 20.0,
        penetration: [160.0, 150.0, 140.0],
        weapon_range: 30.0,
        engine_snare_weight: 95,
    },
    RetailAtSnare {
        ability: "grenadier_antitank_rifle_grenade_ability_mp",
        weapon: "grenadier_kar_98k_antitank_rifle_grenade_mp",
        damage: 40.0,
        range: 35.0,
        cost_mun: 15.0,
        recharge_secs: 30.0,
        penetration: [300.0, 300.0, 300.0],
        weapon_range: 45.0,
        engine_snare_weight: 0,
    },
    RetailAtSnare {
        ability: "volksgrenadier_panzerfaust_mp",
        weapon: "volksgrenadier_panzerfaust_atw_mp",
        damage: 100.0,
        range: 15.0,
        cost_mun: 25.0,
        recharge_secs: 20.0,
        penetration: [150.0, 140.0, 130.0],
        weapon_range: 20.0,
        engine_snare_weight: 95,
    },
    RetailAtSnare {
        ability: "volks_panzerfaust_mp",
        weapon: "panzerfaust_atw_mp",
        damage: 100.0,
        range: 18.0,
        cost_mun: 25.0,
        recharge_secs: 20.0,
        penetration: [160.0, 150.0, 140.0],
        weapon_range: 30.0,
        engine_snare_weight: 95,
    },
    RetailAtSnare {
        ability: "fallschirmjaeger_panzerfaust",
        weapon: "panzerfaust_atw_mp",
        damage: 100.0,
        range: 18.0,
        cost_mun: 25.0,
        recharge_secs: 20.0,
        penetration: [160.0, 150.0, 140.0],
        weapon_range: 30.0,
        engine_snare_weight: 95,
    },
    RetailAtSnare {
        ability: "panzerfusilier_at_rifle_grenade",
        weapon: "panzerfusilier_at_rifle_grenade",
        damage: 100.0,
        range: 18.0,
        cost_mun: 25.0,
        recharge_secs: 30.0,
        penetration: [100.0, 100.0, 100.0],
        weapon_range: 30.0,
        engine_snare_weight: 50,
    },
    RetailAtSnare {
        ability: "rifleman_at_rifle_grenade_vet",
        weapon: "rifleman_at_rifle_grenade",
        damage: 100.0,
        range: 15.0,
        cost_mun: 25.0,
        recharge_secs: 30.0,
        penetration: [100.0, 100.0, 100.0],
        weapon_range: 30.0,
        engine_snare_weight: 50,
    },
    RetailAtSnare {
        ability: "tommy_heat_grenade_mp",
        weapon: "heat_grenade",
        damage: 100.0,
        range: 15.0,
        cost_mun: 25.0,
        recharge_secs: 30.0,
        penetration: [100.0, 100.0, 100.0],
        weapon_range: 20.0,
        engine_snare_weight: 95,
    },
    RetailAtSnare {
        ability: "sapper_heat_grenade_mp",
        weapon: "heat_grenade",
        damage: 100.0,
        range: 15.0,
        cost_mun: 25.0,
        recharge_secs: 20.0,
        penetration: [100.0, 100.0, 100.0],
        weapon_range: 20.0,
        engine_snare_weight: 95,
    },
];

impl RetailAtSnare {
    /// Penetration at `dist` m, sampled exactly as the sim samples a fielded weapon whose
    /// file authors `-1` distance bands ([`patch_weapon_from_rgd`]: near at a quarter of
    /// `range.max`, far at `range.max`, mid half way). Panzerfaust (30 m): 160 out to
    /// 7.5 m, 150 at 18.75 m, 140 at 30 m.
    pub fn penetration_at(&self, dist: f32) -> f32 {
        let near = self.weapon_range * 0.25;
        WeaponStats {
            range_near: near,
            range_mid: (near + self.weapon_range) * 0.5,
            range_far: self.weapon_range,
            pen_near: self.penetration[0],
            pen_mid: self.penetration[1],
            pen_far: self.penetration[2],
            ..Default::default()
        }
        .interp_penetration(dist)
    }
}

/// The retail snare named by its ability stem.
pub fn retail_at_snare(ability: &str) -> Option<&'static RetailAtSnare> {
    RETAIL_AT_SNARES
        .iter()
        .find(|s| s.ability.eq_ignore_ascii_case(ability))
}

/// The AT snare a squad throws, by its retail `sbps` stem, falling back to the faction's
/// mainline snare (Conscript RPG-43, Grenadier Panzerfaust, Volksgrenadier Panzerfaust,
/// Riflemen AT rifle grenade, Infantry Section HEAT grenade).
pub fn retail_at_snare_for_squad(faction: Faction, retail_squad: &str) -> &'static RetailAtSnare {
    let key = retail_squad.to_ascii_lowercase();
    let by_squad = [
        ("partisan", "anti_tank_grenade_partisan_mp"),
        ("conscript", "anti_tank_grenade_mp"),
        ("ostruppen", "osttruppen_panzerfaust_mp"),
        ("osttruppen", "osttruppen_panzerfaust_mp"),
        ("volksgrenadier", "volksgrenadier_panzerfaust_mp"),
        ("fallschirmjaeger", "fallschirmjaeger_panzerfaust"),
        ("panzerfusilier", "panzerfusilier_at_rifle_grenade"),
        ("grenadier", "grenadier_panzerfaust_mp"),
        ("jaeger_officer", "grenadier_panzerfaust_mp"),
        ("sapper", "sapper_heat_grenade_mp"),
        ("tommy", "tommy_heat_grenade_mp"),
        ("rifle", "rifleman_at_rifle_grenade_vet"),
    ];
    let ability = by_squad
        .iter()
        .find(|(k, _)| key.contains(k))
        .map(|(_, a)| *a)
        .unwrap_or(match faction {
            Faction::Soviet => "anti_tank_grenade_mp",
            Faction::Wehrmacht => "grenadier_panzerfaust_mp",
            Faction::Okw => "volksgrenadier_panzerfaust_mp",
            Faction::UsForces => "rifleman_at_rifle_grenade_vet",
            Faction::British => "tommy_heat_grenade_mp",
        });
    retail_at_snare(ability).unwrap_or(&RETAIL_AT_SNARES[0])
}

pub fn clamp_shot_distance(dist: f32, range_min: f32, range_max: f32) -> f32 {
    let lo = range_min.min(range_max);
    let hi = range_max.max(range_min);
    if !dist.is_finite() {
        return lo;
    }
    dist.clamp(lo, hi)
}

/// Weapon range-breakpoint normalization.
/// `far < near` becomes `far = near`. `mid < 0` (the `-1` sentinel) becomes `(near + far) * 0.5`.
pub fn fixup_distance_breakpoints(near: f32, mid: f32, far: f32) -> (f32, f32, f32) {
    let mut far = far;
    let mut mid = mid;
    if far < near {
        far = near;
    }
    if mid < 0.0 {
        mid = (near + far) * 0.5;
    }
    (near, mid, far)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SquadAbilitySpec {
    pub id: String,
    pub display_name: String,
    pub cost_mp: f32,
    pub cost_mun: f32,
    pub cost_fuel: f32,
    pub recharge_secs: f32,
    pub range: f32,
    pub icon_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommanderAbilitySpec {
    pub kind: CommanderAbilityKind,
    pub display_name: String,
    pub description: String,
    pub icon_name: String,
    pub cp_required: u32,
    pub cost_mp: f32,
    pub cost_mun: f32,
    pub cost_fuel: f32,
    pub recharge_secs: f32,
    pub needs_map_target: bool,
    pub is_passive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommanderInfo {
    pub id: CommanderId,
    pub display_name: String,
    pub portrait_icon: String,
    pub abilities: [CommanderAbilityKind; 5],
}

/// One retail commander ability as this install states it (live from `AttribArchive.sga`, or
/// the doctrine table's numbers when no install is mounted). Keyed by its archive path in
/// [`ArmyStatsDb::doctrine_abilities`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctrineAbilitySpec {
    pub rgd_path: String,
    pub display_name: String,
    pub description: String,
    /// `coh2ui.gfx` symbol of the ability button.
    pub icon_name: String,
    pub cp_required: u32,
    /// What casting costs: the ability's own price, or for a call-in the squad's price.
    pub cost_mp: f32,
    pub cost_mun: f32,
    pub cost_fuel: f32,
    pub recharge_secs: f32,
    pub needs_map_target: bool,
    pub is_passive: bool,
    /// Whether the numbers came from the mounted archive.
    pub live: bool,
    /// A call-in with no price of its own: casting costs its squads' production price, so
    /// cost bulletins on those squads apply.
    #[serde(default)]
    pub priced_by_squads: bool,
}

fn default_acceleration() -> f32 {
    10.0
}

fn default_deceleration() -> f32 {
    14.0
}

fn default_rotation_rate_deg() -> f32 {
    870.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitBlueprintStats {
    pub display_name: String,
    pub help_text: String,
    pub brief_text: String,
    /// Retail `extra_text`: the line under the help, what the squad is good against.
    #[serde(default)]
    pub extra_text: String,
    pub role: SquadRole,
    pub models: u32,
    pub hp_per_model: f32,
    pub armor_front: f32,
    pub armor_rear: f32,
    pub target_size: f32,
    pub speed: f32,
    /// m/s² from CoH2 `moving_ext.acceleration`. Infantry 10, T-34/76 2.3.
    #[serde(default = "default_acceleration")]
    pub acceleration: f32,
    /// m/s² from CoH2 `moving_ext.deceleration`.
    #[serde(default = "default_deceleration")]
    pub deceleration: f32,
    /// Degrees per second from CoH2 `moving_ext.rotation_rate`.
    #[serde(default = "default_rotation_rate_deg")]
    pub rotation_rate_deg: f32,
    /// Retail `cost_ext.time_cost.time_seconds`. `0` is filled by the role fallback.
    #[serde(default)]
    pub build_time_secs: f32,
    /// Manpower to reinforce one model. `0` derives `0.5 * cost_mp / models`.
    #[serde(default)]
    pub reinforce_cost_mp: f32,
    /// Seconds to add one model once the squad is at a reinforce point.
    #[serde(default)]
    pub reinforce_time_per_model_secs: f32,
    pub vision_radius: f32,
    pub cost_mp: f32,
    pub cost_mun: f32,
    pub cost_fuel: f32,
    pub popcap: u32,
    pub weapon: WeaponStats,
    pub vet_ranks: Vec<VetRankModifiers>,
    /// Retail `attrib/sbps/**` stem this blueprint fields (`conscript_squad_mp`), the key of
    /// [`crate::protocol::RetailUnitIdentity`]. Empty for a blueprint with no retail squad.
    #[serde(default)]
    pub retail_squad: String,
    /// Live vehicle secondary weapons (Milestone 36): every `combat_ext.hardpoints` weapon
    /// beside the modeled one, and the pintles squad upgrades fit (silent until bought).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secondary_weapons: Vec<crate::vehicles::vehicle_secondary_weapons::VehicleSecondaryWeapon>,
    /// Retail visual-state triggers: vet-rank, spawn and upgrade `animator_set_state`
    /// actions and pintle models (Milestone 36, read by [`crate::Squad::visual_states`]).
    #[serde(default)]
    pub retail_visuals: crate::squads::squad_visual_states::RetailVisualProfile,
    /// Weapons some of the squad's soldiers hold from the moment it is fielded, beside
    /// [`Self::weapon`] (Milestone 63): the slot items its spawn upgrades and spawn actions
    /// add (Guards' two PTRS-41, Fallschirmjäger's two FG 42) and the own weapon of a
    /// soldier entity that differs from the squad's most common one (an officer's pistol).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spawn_weapons: Vec<SpawnWeapon>,
    /// Retail `squad_item_slot_ext.num_slots` of a foot squad: handheld weapon slots.
    /// `None` keeps the role default (two for infantry).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weapon_slots: Option<u8>,
    /// Retail `squad_combat_behaviour_ext.suppression`. `None` for a blueprint nobody read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suppression: Option<crate::combat::suppression_profile::SuppressionProfile>,
    /// Retail `squad_capture_strategic_point_ext`. `None` for a blueprint nobody read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_rates: Option<crate::squads::capture_rates::CaptureRates>,
}

/// One weapon a squad is fielded with beside its primary one ([`UnitBlueprintStats::spawn_weapons`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpawnWeapon {
    pub weapon: WeaponStats,
    /// Soldiers holding it.
    pub carriers: u32,
    /// Weapon slots its slot items fill together (`slot_item_bag.slot_size` summed); `0`
    /// for a soldier entity's own weapon and for the free items (Jaeger Command G43).
    pub slots: u8,
    /// Retail `slot_item_bag.drop_rate`: the chance a dying carrier leaves it on the ground.
    /// `0` (and every soldier entity's own weapon) never leaves the squad.
    pub drop_rate: f32,
}

impl UnitBlueprintStats {
    /// Better Info Mod (`coh2_better-info-mod`) compact combat stat line.
    pub fn better_info_stats_line(&self) -> String {
        let w = &self.weapon;
        let hp_str = if self.models > 1 {
            format!("{:.0}x{}", self.hp_per_model, self.models)
        } else {
            format!("{:.0}", self.hp_per_model)
        };
        let pen_str = if (w.pen_near - w.pen_far).abs() < 0.5 {
            format!("{:.0}", w.pen_near)
        } else {
            format!("{:.0}/{:.0}/{:.0}", w.pen_near, w.pen_mid, w.pen_far)
        };
        format!(
            "HP {}  |  Arm {:.0};{:.0}  |  Spd {:.1}  |  Sight {:.0}  |  Dmg {:.0}  |  Pen {}  |  Rng {:.0}  |  Mov {:.0}%  |  Rel {:.1}s",
            hp_str,
            self.armor_front,
            self.armor_rear,
            self.speed,
            self.vision_radius,
            w.damage,
            pen_str,
            w.range_far,
            w.moving_acc_mult * 100.0,
            w.reload_secs,
        )
    }

    /// Better Info Mod exact numerical Veterancy breakdown across Ranks 1–3.
    pub fn better_info_vet_line(&self) -> String {
        if self.vet_ranks.is_empty() {
            return String::new();
        }
        let mut parts = Vec::new();
        for r in &self.vet_ranks {
            let mut mods = Vec::new();
            if (r.accuracy_mult - 1.0).abs() > 0.01 {
                mods.push(format!("{:+.0}% Acc", (r.accuracy_mult - 1.0) * 100.0));
            }
            if (r.received_accuracy_mult - 1.0).abs() > 0.01 {
                mods.push(format!(
                    "{:+.0}% rAcc",
                    (r.received_accuracy_mult - 1.0) * 100.0
                ));
            }
            if (r.received_damage_mult - 1.0).abs() > 0.01 {
                mods.push(format!(
                    "{:+.0}% rDmg",
                    (r.received_damage_mult - 1.0) * 100.0
                ));
            }
            if (r.cooldown_mult - 1.0).abs() > 0.01 {
                mods.push(format!("{:+.0}% CD", (r.cooldown_mult - 1.0) * 100.0));
            }
            if (r.reload_mult - 1.0).abs() > 0.01 {
                mods.push(format!("{:+.0}% Rel", (r.reload_mult - 1.0) * 100.0));
            }
            if (r.armor_mult - 1.0).abs() > 0.01 {
                mods.push(format!("{:+.0}% Arm", (r.armor_mult - 1.0) * 100.0));
            }
            if (r.speed_mult - 1.0).abs() > 0.01 {
                mods.push(format!("{:+.0}% Spd", (r.speed_mult - 1.0) * 100.0));
            }
            if (r.penetration_mult - 1.0).abs() > 0.01 {
                mods.push(format!("{:+.0}% Pen", (r.penetration_mult - 1.0) * 100.0));
            }
            mods.extend(r.extra_tooltip_parts());
            if (r.sight_mult - 1.0).abs() > 0.01 {
                mods.push(format!("{:+.0}% Sight", (r.sight_mult - 1.0) * 100.0));
            }
            if r.bonus_hp > 0.5 {
                mods.push(format!("+{:.0} HP", r.bonus_hp));
            }
            let detail = if mods.is_empty() {
                "Ability Unlock".to_string()
            } else {
                mods.join(", ")
            };
            parts.push(format!(
                "Vet {} ({:.0} XP): {}",
                r.rank, r.xp_required, detail
            ));
        }
        parts.join("   |   ")
    }
    /// Compute cumulative veterancy multipliers for a given rank (0..=3).
    pub fn cumulative_vet(&self, rank: u8) -> VetRankModifiers {
        let mut acc = VetRankModifiers {
            rank,
            ..Default::default()
        };
        for r in &self.vet_ranks {
            if r.rank > 0 && r.rank <= rank {
                acc.combine(r);
            }
        }
        acc
    }

    /// XP required to reach `next_rank` (1, 2, or 3), or `None` if already max rank.
    pub fn xp_for_rank(&self, next_rank: u8) -> Option<f32> {
        self.vet_ranks
            .iter()
            .find(|r| r.rank == next_rank)
            .map(|r| r.xp_required)
    }
}

impl UnitBlueprintStats {
    /// Drop the words that came with a copied blueprint: they describe another squad.
    pub(crate) fn forget_texts(&mut self) {
        self.help_text.clear();
        self.brief_text.clear();
        self.extra_text.clear();
    }
}

/// What one soldier for a depleted squad costs ([`ArmyStatsDb::reinforce_terms`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReinforceTerms {
    pub manpower: f32,
    pub secs: f32,
    /// The squad's own retail price, which veterancy and upgrades cut. The army's price for its
    /// role stays as it is.
    pub own: bool,
}

impl ReinforceTerms {
    /// The same for a squad whose veterancy and upgrades multiply the price by `cost_mult`.
    pub fn drilled(self, cost_mult: f32) -> Self {
        if !self.own {
            return self;
        }
        Self { manpower: self.manpower * cost_mult, ..self }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ArmyStatsDb {
    /// The match's global numbers (`tuning.rgd`).
    #[serde(default)]
    pub tuning: crate::match_tuning::MatchTuning,
    // Core Soviet & Ostheer units
    pub soviet_engineer: UnitBlueprintStats,
    pub soviet_conscript: UnitBlueprintStats,
    pub soviet_maxim: UnitBlueprintStats,
    pub soviet_t34: UnitBlueprintStats,
    pub german_pioneer: UnitBlueprintStats,
    pub german_grenadier: UnitBlueprintStats,
    pub german_mg42: UnitBlueprintStats,
    pub german_panzer4: UnitBlueprintStats,
    /// Soviet M1942 ZiS-3 76mm anti-tank gun (T2 Support Weapon Kampaneya).
    pub soviet_zis3: UnitBlueprintStats,
    /// Ostheer 7.5 cm PaK 40 anti-tank gun (T2 Support Armor Korps).
    pub ostheer_pak40: UnitBlueprintStats,

    // Doctrinal / Call-in Soviet units (100% live-decoded from AttribArchive.sga)
    pub soviet_guards: UnitBlueprintStats,
    pub soviet_shocks: UnitBlueprintStats,
    pub soviet_hm120: UnitBlueprintStats,
    pub soviet_t34_85: UnitBlueprintStats,
    pub soviet_kv8: UnitBlueprintStats,
    pub soviet_kv1: UnitBlueprintStats,
    pub soviet_is2: UnitBlueprintStats,

    /// Ostheer Tiger I (Jaeger Armor heavy call-in).
    pub german_tiger: UnitBlueprintStats,
    pub aef_rear_echelon: UnitBlueprintStats,
    pub aef_riflemen: UnitBlueprintStats,
    pub aef_m2hb: UnitBlueprintStats,
    pub aef_m1_57mm: UnitBlueprintStats,
    pub aef_sherman: UnitBlueprintStats,
    pub aef_pershing: UnitBlueprintStats,
    pub okw_sturmpioneer: UnitBlueprintStats,
    pub okw_volksgrenadier: UnitBlueprintStats,
    pub okw_mg34: UnitBlueprintStats,
    pub okw_raketenwerfer: UnitBlueprintStats,
    pub okw_panzer4: UnitBlueprintStats,
    pub okw_king_tiger: UnitBlueprintStats,
    pub british_engineer: UnitBlueprintStats,
    pub british_section: UnitBlueprintStats,
    pub british_vickers: UnitBlueprintStats,
    pub british_6pdr: UnitBlueprintStats,
    pub british_cromwell: UnitBlueprintStats,
    pub british_churchill: UnitBlueprintStats,

    // Squad abilities (live-decoded from AttribArchive.sga + UCS)
    pub soviet_molotov: SquadAbilitySpec,
    pub soviet_at_grenade: SquadAbilitySpec,
    pub soviet_oorah: SquadAbilitySpec,
    pub german_rifle_grenade: SquadAbilitySpec,
    pub german_panzerfaust: SquadAbilitySpec,
    pub smoke_grenade: SquadAbilitySpec,

    // Commanders & commander abilities (live-decoded from AttribArchive.sga + UCS)
    pub commanders: HashMap<CommanderId, CommanderInfo>,
    pub commander_abilities: HashMap<CommanderAbilityKind, CommanderAbilitySpec>,
    /// Extended T1–T4 faction roster (Penals, Sniper, M3A1, 82mm Mortar, M5, SU-76M, SU-85, Katyusha, etc.).
    pub extended_roster: HashMap<(Faction, SquadRole), UnitBlueprintStats>,
    /// Every retail commander ability the 67 multiplayer commanders slot, by archive path.
    pub doctrine_abilities: HashMap<String, DoctrineAbilitySpec>,
    /// Every squad a retail commander ability calls in, by `attrib/sbps/**` path.
    pub doctrine_units: HashMap<String, UnitBlueprintStats>,
    /// Retail roster units ([`crate::protocol::RETAIL_ROSTER`]) with no core or extended
    /// row of their own (Ostwind, Brummbär, Luchs, Puma, officers, ambulance, ...), by stem.
    pub roster_units: HashMap<String, UnitBlueprintStats>,
    /// US Forces dismounted vehicle crews by retail squad stem (`vehicle_crew_squad_mp`,
    /// `usf_medic_squad_mp`), the `recrewable_ext` `driver_squad_blueprint` of each vehicle.
    pub dismount_squads: HashMap<String, UnitBlueprintStats>,
    /// Retail command cards (abilities and upgrades) by squad stem: read live from the
    /// archive by [`ArmyStatsDb::load_from_vfs`], the embedded offline table otherwise.
    #[serde(with = "crate::snapshot::serde_shared::serde_arc")]
    pub squad_kits: crate::squad_kits::SquadKitTable,
    /// Retail engineer-menu constructions of the five builder squads: read live by
    /// [`ArmyStatsDb::load_from_vfs`], the embedded table otherwise.
    #[serde(with = "crate::snapshot::serde_shared::serde_arc")]
    pub retail_constructions: crate::construction::retail_constructions::RetailConstructionTable,
    /// The game's words for abilities, upgrades and constructions; empty offline.
    #[serde(default, with = "crate::snapshot::serde_shared::serde_arc")]
    pub ui_texts: crate::ui_text::UiTextTable,
    /// Retail `build_sync` construction markers by entity blueprint stem (Milestone 27):
    /// read live by [`ArmyStatsDb::load_from_vfs`], the embedded table otherwise.
    #[serde(with = "crate::snapshot::serde_shared::serde_arc")]
    pub build_markers: crate::construction::construction_markers::BuildMarkerTable,
    /// Retail vehicle simbox half extents by squad blueprint stem (Milestone 27).
    #[serde(with = "crate::snapshot::serde_shared::serde_arc")]
    pub vehicle_hulls: crate::construction::construction_markers::VehicleHullTable,
    /// Every retail handheld slot weapon read live (Milestone 36), by weapon stem. `None`
    /// offline: [`retail_slot_weapon`] then answers from its embedded table.
    #[serde(with = "crate::snapshot::serde_shared::serde_arc_opt")]
    pub live_slot_weapons: Option<std::sync::Arc<HashMap<String, WeaponStats>>>,
    /// Retail slot item stem -> the weapon stem it puts in a soldier's hands (live only).
    pub slot_item_weapons: std::collections::BTreeMap<String, String>,
    /// Retail squad stems whose blueprint was read from the archive (Milestone 36): a
    /// stem missing here fights on an offline fallback.
    pub live_squads: std::collections::BTreeSet<String>,
    /// Milestone 48: live off-map strike barrages by doctrine `rgd_path` (shells, prep
    /// delay, shell interval, scatter, blast), read by [`ArmyStatsDb::load_from_vfs`].
    /// Empty offline, where the keyword profiles stand in.
    #[serde(default)]
    pub retail_barrages: std::collections::BTreeMap<String, crate::indirect::retail_barrages::RetailBarrage>,
    /// Milestone 48: off-map kit barrages by ability stem (read live; empty offline).
    #[serde(default)]
    pub retail_kit_barrages: std::collections::BTreeMap<String, crate::indirect::retail_barrages::RetailBarrage>,
    /// Milestone 49: every retail artillery projectile's arc by projectile stem
    /// ([`crate::indirect::shell_flight::ArtilleryArc`]), read live; empty offline.
    #[serde(default)]
    pub retail_projectile_arcs: std::collections::BTreeMap<String, crate::indirect::shell_flight::ArtilleryArc>,
    /// Milestone 85: every fielded barrage and the shells it fires, read live, else the
    /// embedded book.
    #[serde(
        default = "crate::indirect::indirect_fire::offline_book",
        with = "crate::snapshot::serde_shared::serde_arc"
    )]
    pub indirect: std::sync::Arc<crate::indirect::indirect_fire::IndirectBook>,
    /// `cover_table` of the weapon each kind of hand-thrown charge is
    /// ([`crate::GrenadePayload::retail_weapon`]), by weapon stem. Empty offline.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub thrown_weapons: std::collections::BTreeMap<String, BlastRows>,
    /// The T-70M production variant read live from `t-70m_mp` (Milestone 36); `None`
    /// offline, where [`crate::variant_blueprint`] builds it on top of the T-34/76.
    pub live_t70: Option<UnitBlueprintStats>,

    pub ucs_loaded: usize,
    pub rgds_loaded: usize,

    // Global mod tuning-pack overrides (populated via `apply_tuning_patch`).
    pub manpower_income_mult: f32,
    pub fuel_income_mult: f32,
    pub munitions_income_mult: f32,
    pub popcap_override: Option<u32>,
    pub vp_start_override: Option<u32>,
    pub damage_mult: f32,
    /// Native mod packs in play and what they added (`apply_mod_packs`).
    #[serde(default)]
    pub mods: crate::mod_overrides::ModState,
}

impl Default for ArmyStatsDb {
    fn default() -> Self {
        Self::defaults()
    }
}

impl ArmyStatsDb {
    /// Load 100% live Company of Heroes 2 unit, weapon, veterancy, squad-ability, and commander
    /// stats directly from `AttribArchive.sga` (`.rgd`) and `RelicCoH2.English.ucs`.
    pub fn load_from_vfs(vfs: &Vfs) -> Self {
        let mut db = Self::defaults();
        db.tuning = crate::match_tuning::MatchTuning::load(vfs);
        let ucs = UcsTable::load_from_coh2_dir(&vfs.root_dir, "english").unwrap_or_default();
        db.ucs_loaded = ucs.len();

        let idx = RgdPathIndex::build(vfs);
        let mut loaded = 0usize;

        // 1. Core units for all 5 factions (followed straight from sbps -> ebps -> weapon + vet)
        #[allow(
            clippy::type_complexity,
            reason = "local snapshot tuple, used only in this function"
        )]
        let unit_specs: Vec<(&str, fn(&mut ArmyStatsDb) -> &mut UnitBlueprintStats, bool)> = vec![
            (
                "attrib/sbps/races/soviet/soldiers/combat_engineer_squad/combat_engineer_squad_mp.rgd",
                |d| &mut d.soviet_engineer,
                false,
            ),
            (
                "attrib/sbps/races/soviet/soldiers/conscript_squad/conscript_squad_mp.rgd",
                |d| &mut d.soviet_conscript,
                false,
            ),
            (
                "attrib/sbps/races/soviet/soldiers/m1910_maxim_hmg_squad/m1910_maxim_heavy_machine_gun_squad_mp.rgd",
                |d| &mut d.soviet_maxim,
                false,
            ),
            (
                "attrib/sbps/races/soviet/vehicles/t_34_squad/t_34_76_squad_mp.rgd",
                |d| &mut d.soviet_t34,
                true,
            ),
            (
                "attrib/sbps/races/german/soldiers/pioneer_squad/pioneer_squad_mp.rgd",
                |d| &mut d.german_pioneer,
                false,
            ),
            (
                "attrib/sbps/races/german/soldiers/grenadier_squad/grenadier_squad_mp.rgd",
                |d| &mut d.german_grenadier,
                false,
            ),
            (
                "attrib/sbps/races/german/soldiers/mg42_heavy_machine_gun_squad/mg42_heavy_machine_gun_squad_mp.rgd",
                |d| &mut d.german_mg42,
                false,
            ),
            (
                "attrib/sbps/races/german/vehicles/panzer_iv_squad/panzer_iv_squad_mp.rgd",
                |d| &mut d.german_panzer4,
                true,
            ),
            // Doctrinal / Call-in units
            (
                "attrib/sbps/races/soviet/soldiers/troops/guards_troops_mp.rgd",
                |d| &mut d.soviet_guards,
                false,
            ),
            (
                "attrib/sbps/races/soviet/soldiers/troops/shock_troops_mp.rgd",
                |d| &mut d.soviet_shocks,
                false,
            ),
            (
                "attrib/sbps/races/soviet/soldiers/mortar_squad/hm-120_38_mortar_squad_mp.rgd",
                |d| &mut d.soviet_hm120,
                false,
            ),
            (
                "attrib/sbps/races/soviet/vehicles/t_34_squad/t_34_85_squad_mp.rgd",
                |d| &mut d.soviet_t34_85,
                true,
            ),
            (
                "attrib/sbps/races/soviet/vehicles/kv-8/kv-8_mp.rgd",
                |d| &mut d.soviet_kv8,
                true,
            ),
            (
                "attrib/sbps/races/soviet/vehicles/kv-1/kv-1_commander_mp.rgd",
                |d| &mut d.soviet_kv1,
                true,
            ),
            (
                "attrib/sbps/races/soviet/vehicles/is-2/is-2_mp.rgd",
                |d| &mut d.soviet_is2,
                true,
            ),
            (
                "attrib/sbps/races/soviet/vehicles/soviet_at_gun_squads/m1942_zis-3_76mm_at_gun_squad_mp.rgd",
                |d| &mut d.soviet_zis3,
                false,
            ),
            (
                "attrib/sbps/races/german/vehicles/at_gun_squad/pak40_75mm_at_gun_squad_mp.rgd",
                |d| &mut d.ostheer_pak40,
                false,
            ),
            (
                "attrib/sbps/races/german/vehicles/tiger_squad/tiger_squad_mp.rgd",
                |d| &mut d.german_tiger,
                true,
            ),
            (
                "attrib/sbps/races/aef/soldiers/rear_echelon_squad/rear_echelon_squad_mp.rgd",
                |d| &mut d.aef_rear_echelon,
                false,
            ),
            (
                "attrib/sbps/races/aef/soldiers/riflemen_squad/riflemen_squad_mp.rgd",
                |d| &mut d.aef_riflemen,
                false,
            ),
            (
                "attrib/sbps/races/aef/team_weapons/m2hb_50cal_hmg_squad/m2hb_50cal_hmg_squad_mp.rgd",
                |d| &mut d.aef_m2hb,
                false,
            ),
            (
                "attrib/sbps/races/aef/team_weapons/m1_57mm_at_gun_squad/m1_57mm_at_gun_squad_mp.rgd",
                |d| &mut d.aef_m1_57mm,
                false,
            ),
            (
                "attrib/sbps/races/aef/vehicles/m4a3_sherman_squad/m4a3_sherman_squad_mp.rgd",
                |d| &mut d.aef_sherman,
                true,
            ),
            (
                "attrib/sbps/races/aef/vehicles/m26_pershing/m26_pershing_mp.rgd",
                |d| &mut d.aef_pershing,
                true,
            ),
            (
                "attrib/sbps/races/west_german/soldiers/assault_pioneer_squad/assault_pioneer_squad_mp.rgd",
                |d| &mut d.okw_sturmpioneer,
                false,
            ),
            (
                "attrib/sbps/races/west_german/soldiers/volksgrenadier_squad/volksgrenadier_squad_mp.rgd",
                |d| &mut d.okw_volksgrenadier,
                false,
            ),
            (
                "attrib/sbps/races/west_german/team_weapons/mg34_heavy_machine_gun_squad/mg34_heavy_machine_gun_squad_mp.rgd",
                |d| &mut d.okw_mg34,
                false,
            ),
            (
                "attrib/sbps/races/west_german/team_weapons/at_gun_squad/raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp.rgd",
                |d| &mut d.okw_raketenwerfer,
                false,
            ),
            (
                "attrib/sbps/races/west_german/vehicles/panzer_iv_squad/panzer_iv_ausf_j_battle_group_mp.rgd",
                |d| &mut d.okw_panzer4,
                true,
            ),
            (
                "attrib/sbps/races/west_german/vehicles/king_tiger_squad/king_tiger_squad_mp.rgd",
                |d| &mut d.okw_king_tiger,
                true,
            ),
            (
                "attrib/sbps/races/british/soldiers/sapper_squad/sapper_squad_mp.rgd",
                |d| &mut d.british_engineer,
                false,
            ),
            (
                "attrib/sbps/races/british/soldiers/tommy_squad/tommy_squad_mp.rgd",
                |d| &mut d.british_section,
                false,
            ),
            (
                "attrib/sbps/races/british/team_weapons/british_machine_gun_squad/british_machine_gun_squad_mp.rgd",
                |d| &mut d.british_vickers,
                false,
            ),
            (
                "attrib/sbps/races/british/team_weapons/at_gun_6_pounder/brit_6_pounder_at_gun_squad_mp.rgd",
                |d| &mut d.british_6pdr,
                false,
            ),
            (
                "attrib/sbps/races/british/vehicles/cromwell_squad_mp/cromwell_mk4_75mm_squad_mp.rgd",
                |d| &mut d.british_cromwell,
                true,
            ),
            (
                "attrib/sbps/races/british/vehicles/churchill_squad/churchill_default_squad_mp.rgd",
                |d| &mut d.british_churchill,
                true,
            ),
        ];

        for (sbps_path, accessor, is_vehicle) in unit_specs {
            if patch_unit_from_sbps(vfs, &idx, &ucs, sbps_path, accessor(&mut db), is_vehicle) {
                loaded += 1;
            }
        }
        db.soviet_hm120.weapon.is_mortar = true;
        // Crewed guns are not vehicles, but their cannon must still trace and penetrate armor.
        seal_at_gun(&mut db.soviet_zis3, 6.0, (180.0, 170.0, 160.0));
        seal_at_gun(&mut db.ostheer_pak40, 4.7, (220.0, 200.0, 180.0));
        seal_at_gun(&mut db.aef_m1_57mm, 5.2, (170.0, 150.0, 130.0));
        seal_at_gun(&mut db.okw_raketenwerfer, 6.5, (240.0, 180.0, 90.0));
        seal_at_gun(&mut db.british_6pdr, 5.0, (170.0, 150.0, 125.0));
        if db.soviet_hm120.weapon.aoe_radius < 4.5 {
            db.soviet_hm120.weapon.aoe_radius = 6.5;
        }

        // 2. Squad abilities (Molotov, AT Grenade, Oorah, Rifle Grenade, Panzerfaust)
        #[allow(
            clippy::type_complexity,
            reason = "local snapshot tuple, used only in this function"
        )]
        let squad_ab_specs: [(&str, fn(&mut ArmyStatsDb) -> &mut SquadAbilitySpec); 5] = [
            (
                "attrib/abilities/soviet/modal_ability/grenades/conscript_molotov_cocktail_mp.rgd",
                |d| &mut d.soviet_molotov,
            ),
            (
                "attrib/abilities/soviet/modal_ability/grenades/anti_tank_grenade_mp.rgd",
                |d| &mut d.soviet_at_grenade,
            ),
            (
                "attrib/abilities/soviet/timed_ability/conscript_oorah_mp.rgd",
                |d| &mut d.soviet_oorah,
            ),
            (
                "attrib/abilities/german/modal_ability/accessory_weapons/grenadier_rifle_grenade_ability_mp.rgd",
                |d| &mut d.german_rifle_grenade,
            ),
            (
                "attrib/abilities/german/modal_ability/accessory_weapons/grenadier_panzerfaust_mp.rgd",
                |d| &mut d.german_panzerfaust,
            ),
        ];
        for (ab_path, accessor) in squad_ab_specs {
            if patch_squad_ability_from_rgd(vfs, &ucs, ab_path, accessor(&mut db)) {
                loaded += 1;
            }
        }

        // 3. Base-game Soviet Commanders (live UCS names & portraits from commander/*.rgd)
        let cmdr_paths = [
            (
                CommanderId::GuardMotor,
                "attrib/commander/soviet/guard_motor_coordination_tactics.rgd",
            ),
            (
                CommanderId::ShockRifle,
                "attrib/commander/soviet/shock_rifle_frontline_tactics.rgd",
            ),
            (
                CommanderId::CombinedArms,
                "attrib/commander/soviet/guard_rifle_anti_tank_tactics.rgd",
            ),
            (
                CommanderId::FestungArmor,
                "attrib/commander/german/festung_armor_doctrine.rgd",
            ),
            (
                CommanderId::FestungSupport,
                "attrib/commander/german/festung_support_doctrine.rgd",
            ),
            (
                CommanderId::JaegerArmor,
                "attrib/commander/german/jaeger_armor_doctrine.rgd",
            ),
            (
                CommanderId::AirborneCompany,
                "attrib/commander/aef/usf_airborne_company.rgd",
            ),
            (
                CommanderId::InfantryCompany,
                "attrib/commander/aef/usf_infantry_company.rgd",
            ),
            (
                CommanderId::ArmorCompany,
                "attrib/commander/aef/usf_armor_company.rgd",
            ),
            (
                CommanderId::SpecialOperations,
                "attrib/commander/west_german/okw_special_operations_doctrine.rgd",
            ),
            (
                CommanderId::LuftwaffeGround,
                "attrib/commander/west_german/okw_luftwaffe_ground_forces_doctrine.rgd",
            ),
            (
                CommanderId::Breakthrough,
                "attrib/commander/west_german/okw_breakthrough_doctrine.rgd",
            ),
            (
                CommanderId::RoyalArtillery,
                "attrib/commander/british/british_artillery_company.rgd",
            ),
            (
                CommanderId::CommandoRegiment,
                "attrib/commander/british/british_commando_company.rgd",
            ),
            (
                CommanderId::RoyalEngineer,
                "attrib/commander/british/british_engineer_company.rgd",
            ),
        ];
        for (cid, path) in cmdr_paths {
            if let Some(info) = db.commanders.get_mut(&cid)
                && patch_commander_from_rgd(vfs, &ucs, path, info)
            {
                loaded += 1;
            }
        }

        // 4. All 14 Commander Abilities (live CP, MP/Mun/Fuel, recharge CD, icon, UCS name/desc)
        for (kind, ca_path, up_path, ab_path) in SOVIET_ABILITY_FILES {
            if let Some(spec) = db.commander_abilities.get_mut(&kind)
                && patch_commander_ability_from_rgd(vfs, &ucs, ca_path, up_path, ab_path, spec)
            {
                loaded += 1;
            }
        }

        // Western Front + extra Ostheer doctrinal abilities. Upgrade paths mirror the
        // commander_ability tree (`attrib/upgrade/...`), which is where CP requirements live.
        for (kind, ca_path) in DOCTRINE_ABILITY_FILES {
            let upgrade = ca_path.replacen("attrib/commander_ability/", "attrib/upgrade/", 1);
            if let Some(spec) = db.commander_abilities.get_mut(kind)
                && patch_commander_ability_from_rgd(vfs, &ucs, ca_path, Some(&upgrade), None, spec)
            {
                loaded += 1;
            }
        }

        // For doctrinal T4 tank unlocks (whose cmd_* RGD has 0 cost because they unlock production
        // at T4 Tankoviy Battalion Command), bind their exact ebps MP/Fuel costs from the decoded
        // vehicle RGD so deploying them costs the exact real patch 4.0.24336.0 resources!
        let t3485_cost = (db.soviet_t34_85.cost_mp, db.soviet_t34_85.cost_fuel);
        let kv8_cost = (db.soviet_kv8.cost_mp, db.soviet_kv8.cost_fuel);
        let kv1_cost = (db.soviet_kv1.cost_mp, db.soviet_kv1.cost_fuel);
        let tiger_cost = (db.german_tiger.cost_mp, db.german_tiger.cost_fuel);
        let pershing_cost = (db.aef_pershing.cost_mp, db.aef_pershing.cost_fuel);
        let king_tiger_cost = (db.okw_king_tiger.cost_mp, db.okw_king_tiger.cost_fuel);
        let churchill_cost = (db.british_churchill.cost_mp, db.british_churchill.cost_fuel);
        for (kind, (mp, fuel), min_cd) in [
            (CommanderAbilityKind::CallInT3485, t3485_cost, 90.0f32),
            (CommanderAbilityKind::CallInKv8, kv8_cost, 60.0f32),
            (CommanderAbilityKind::CallInKv1, kv1_cost, 60.0f32),
            (CommanderAbilityKind::CallInTiger, tiger_cost, 90.0f32),
            (CommanderAbilityKind::CallInPershing, pershing_cost, 90.0f32),
            (
                CommanderAbilityKind::CallInKingTiger,
                king_tiger_cost,
                90.0f32,
            ),
            (
                CommanderAbilityKind::CallInChurchill,
                churchill_cost,
                90.0f32,
            ),
        ] {
            if let Some(spec) = db.commander_abilities.get_mut(&kind) {
                if mp > 0.0 {
                    spec.cost_mp = mp;
                }
                if fuel > 0.0 {
                    spec.cost_fuel = fuel;
                }
                if spec.recharge_secs <= 0.0 {
                    spec.recharge_secs = min_cd;
                }
            }
        }

        // HM-38 120mm Mortar Squad is a real unit call-in (2 CP / 340 MP / 60s CD), NOT a 60 Mun strike!
        if let Some(spec) = db
            .commander_abilities
            .get_mut(&CommanderAbilityKind::HeavyMortarBarrage)
        {
            spec.needs_map_target = false;
        }

        // Guards Rifle Infantry spawn with 2x PTRS-41 AT rifles in retail. The sim gives them
        // as slot weapons at spawn (`retail_slot_loadout`); the Mosins keep their own numbers.

        db.rgds_loaded = loaded;
        db.assign_retail_squads();
        db.apply_roster_prices();
        db.build_doctrine_fallbacks();
        db.rgds_loaded += db.load_doctrine_from_vfs(vfs, &idx, &ucs);
        // Every legacy commander ability's CP is its bound retail card's gate.
        for (kind, spec) in db.commander_abilities.iter_mut() {
            let Some(path) = commander_ability_file(*kind) else {
                continue;
            };
            let row = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
                .iter()
                .find(|r| r.rgd_path == path);
            if let Some(cp) = decode_commander_ability_cp(
                vfs,
                &idx,
                path,
                row.map_or(&[][..], |r| r.abilities),
                row.map_or(&[][..], |r| r.squads),
            ) {
                spec.cp_required = cp;
            }
        }
        db.rgds_loaded += db.load_extended_vehicles_from_vfs(vfs, &idx, &ucs);
        db.build_roster_units();
        db.rgds_loaded += db.load_roster_from_vfs(vfs, &idx, &ucs);
        db.rgds_loaded += db.load_dismount_squads_from_vfs(vfs, &idx, &ucs);
        // 9. Retail command cards of every playable squad.
        let live_kits = crate::squad_kits::load_squad_kits_from_vfs(vfs, &ucs, &db);
        if !live_kits.is_empty() {
            db.squad_kits = live_kits;
        }
        // 10. Retail engineer constructions.
        db.retail_constructions =
            crate::construction::retail_constructions::load_retail_constructions_from_vfs(vfs, &ucs);
        db.ui_texts = crate::ui_text::load_ui_texts(vfs, &idx, &ucs, &db);
        // 11. Retail construction touch markers and vehicle hulls (Milestone 27).
        let markers =
            crate::construction::construction_markers::load_build_markers_from_vfs(vfs, &db.retail_constructions);
        if !markers.is_empty() {
            db.build_markers = markers;
        }
        let hulls = crate::construction::construction_markers::load_vehicle_hulls_from_vfs(vfs);
        if !hulls.is_empty() {
            db.vehicle_hulls = hulls;
        }
        // 12. Milestone 36: the T-70M variant read live (it was hand-built from the T-34),
        // then live slot weapons, vehicle secondaries and visual triggers.
        if let Some(path) = idx.sbps.get("t-70m_mp").cloned() {
            let mut bp = crate::variant_blueprint(&db, crate::UnitVariant::T70);
            if patch_unit_from_sbps(vfs, &idx, &ucs, &path, &mut bp, true) {
                bp.role = SquadRole::LightTank;
                bp.retail_squad = "t-70m_mp".to_string();
                if bp.models == 0 {
                    bp.models = 1;
                }
                db.live_t70 = Some(bp);
                db.rgds_loaded += 1;
            }
        }
        db.rgds_loaded += db.attach_m36_from_vfs(vfs, &idx);
        db.rgds_loaded += db.attach_m48_barrages_from_vfs(vfs, &idx);
        db.retail_projectile_arcs = crate::indirect::shell_flight::read_retail_projectile_arcs(vfs);
        let mut book = crate::indirect::indirect_fire::live_book(vfs, &idx, &db.squad_kits);
        if !book.is_empty() {
            book.learn_strikes(&db.retail_barrages);
            db.indirect = std::sync::Arc::new(book);
        }
        let strikes = crate::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES;
        let planes = crate::commanders::commander_cards::AIR_PLANS;
        db.thrown_weapons = crate::GrenadePayload::THROWN
            .iter()
            .filter_map(|p| p.retail_weapon())
            .chain(strikes.iter().map(|s| s.weapon))
            .chain(planes.iter().flat_map(|p| p.sorties).map(|s| s.gun.weapon))
            .chain([crate::combat::friendly_fire::ASSAULT_SATCHEL.1])
            .filter_map(|stem| {
                let file = read_rgd(vfs, idx.weapons.get(stem)?)?;
                let bag = file.root.get("weapon_bag").and_then(RgdValue::as_table)?;
                Some((
                    stem.to_string(),
                    BlastRows {
                        cover: read_cover_table(bag),
                        friendly: read_friendly_bands(bag)?,
                    },
                ))
            })
            .collect();
        db
    }

    /// Milestone 48: the live off-map barrage of every commander strike whose ability fires
    /// an artillery action ([`crate::indirect::retail_barrages::decode_retail_barrage`]).
    fn attach_m48_barrages_from_vfs(&mut self, vfs: &Vfs, idx: &RgdPathIndex) -> usize {
        let mut out = std::collections::BTreeMap::new();
        for row in crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES {
            if !matches!(
                row.effect(),
                crate::doctrine::DoctrineEffect::Barrage { .. }
            ) {
                continue;
            }
            let race = row.rgd_path.split('/').nth(2).unwrap_or("");
            for stem in row.abilities {
                let Some(path) = idx.ability(stem, race) else {
                    continue;
                };
                let weapon_path = |w: &str| idx.weapons.get(&w.to_ascii_lowercase()).cloned();
                if let Some(b) = crate::indirect::retail_barrages::decode_retail_barrage(vfs, path, weapon_path) {
                    out.insert(row.rgd_path.to_string(), b);
                    break;
                }
            }
        }
        let mut kits = std::collections::BTreeMap::new();
        for kit in self.squad_kits.values() {
            let race = kit.faction.as_str();
            for a in kit.abilities.iter().filter(|a| a.shells > 0) {
                if kits.contains_key(&a.stem) {
                    continue;
                }
                let Some(path) = idx.ability(&a.stem, race) else {
                    continue;
                };
                let weapon_path = |w: &str| idx.weapons.get(&w.to_ascii_lowercase()).cloned();
                if let Some(b) = crate::indirect::retail_barrages::decode_retail_barrage(vfs, path, weapon_path)
                    .filter(crate::indirect::retail_barrages::is_offmap_kit_barrage)
                {
                    kits.insert(a.stem.clone(), b);
                }
            }
        }
        let n = out.len() + kits.len();
        self.retail_barrages = out;
        self.retail_kit_barrages = kits;
        n
    }

    /// Milestone 48: a doctrine row's effect with its live barrage numbers, when read.
    pub fn live_doctrine_effect(
        &self,
        row: &crate::doctrine::DoctrineAbility,
    ) -> crate::doctrine::DoctrineEffect {
        crate::indirect::retail_barrages::live_barrage_effect(row.effect(), self.retail_barrages.get(row.rgd_path))
    }

    /// Every blueprint the db holds, for passes that touch them all.
    pub(crate) fn blueprints_mut(&mut self) -> Vec<&mut UnitBlueprintStats> {
        let mut v: Vec<&mut UnitBlueprintStats> = vec![
            &mut self.soviet_engineer,
            &mut self.soviet_conscript,
            &mut self.soviet_maxim,
            &mut self.soviet_t34,
            &mut self.german_pioneer,
            &mut self.german_grenadier,
            &mut self.german_mg42,
            &mut self.german_panzer4,
            &mut self.soviet_zis3,
            &mut self.ostheer_pak40,
            &mut self.soviet_guards,
            &mut self.soviet_shocks,
            &mut self.soviet_hm120,
            &mut self.soviet_t34_85,
            &mut self.soviet_kv8,
            &mut self.soviet_kv1,
            &mut self.soviet_is2,
            &mut self.german_tiger,
            &mut self.aef_rear_echelon,
            &mut self.aef_riflemen,
            &mut self.aef_m2hb,
            &mut self.aef_m1_57mm,
            &mut self.aef_sherman,
            &mut self.aef_pershing,
            &mut self.okw_sturmpioneer,
            &mut self.okw_volksgrenadier,
            &mut self.okw_mg34,
            &mut self.okw_raketenwerfer,
            &mut self.okw_panzer4,
            &mut self.okw_king_tiger,
            &mut self.british_engineer,
            &mut self.british_section,
            &mut self.british_vickers,
            &mut self.british_6pdr,
            &mut self.british_cromwell,
            &mut self.british_churchill,
        ];
        v.extend(self.extended_roster.values_mut());
        v.extend(self.doctrine_units.values_mut());
        v.extend(self.roster_units.values_mut());
        v.extend(self.dismount_squads.values_mut());
        v.extend(self.live_t70.as_mut());
        v
    }

    /// Milestone 36 pass over every blueprint with a retail squad: vehicle secondaries
    /// (hardpoints and upgrade pintles), the visual-state profile, a real primary for
    /// transports whose modeled hardpoint is a dummy, and the live slot weapon table.
    fn attach_m36_from_vfs(&mut self, vfs: &Vfs, idx: &RgdPathIndex) -> usize {
        let swapped_guns = self
            .squad_kits
            .values()
            .flat_map(|kit| {
                kit.upgrades
                    .iter()
                    .flat_map(|u| u.effects.guns.iter().cloned())
            })
            .collect();
        let (weapons, items) = crate::combat::live_slot_weapons::load_live_slot_weapons(vfs, idx, &swapped_guns);
        let mut loaded = 0usize;
        if !weapons.is_empty() {
            loaded += weapons.len();
            self.live_slot_weapons = Some(std::sync::Arc::new(weapons));
            self.slot_item_weapons = items;
        }
        let kit_upgrades: HashMap<String, Vec<String>> = self
            .squad_kits
            .iter()
            .map(|(k, kit)| {
                (
                    k.clone(),
                    kit.upgrades.iter().map(|u| u.stem.clone()).collect(),
                )
            })
            .collect();
        let mut cache: HashMap<(String, bool), Option<M36Unit>> = HashMap::new();
        let mut live = std::collections::BTreeSet::new();
        for bp in self.blueprints_mut() {
            if bp.retail_squad.is_empty() {
                continue;
            }
            let vehicle = bp.role.is_vehicle();
            let key = (bp.retail_squad.clone(), vehicle);
            let unit = cache.entry(key).or_insert_with(|| {
                decode_m36_unit(
                    vfs,
                    idx,
                    &bp.retail_squad,
                    kit_upgrades
                        .get(&bp.retail_squad)
                        .map_or(&[][..], Vec::as_slice),
                    vehicle,
                )
            });
            let Some(u) = unit else {
                continue;
            };
            live.insert(bp.retail_squad.clone());
            bp.secondary_weapons = u.secondaries.clone();
            bp.retail_visuals = u.visuals.clone();
            let transport = matches!(bp.role, SquadRole::Halftrack | SquadRole::ScoutVehicle);
            if let Some(i) = u.promoted_primary.filter(|_| transport) {
                let sw = bp.secondary_weapons.remove(i);
                bp.retail_visuals.main_hardpoint = Some(sw.hardpoint);
                let mut w = sw.weapon;
                // A promoted transport MG keeps the vehicle-weapon cycle rules, not a shell's.
                w.is_cannon = w.pen_near >= 10.0;
                bp.weapon = w;
            } else if vehicle
                && (u.primary_stem.is_empty()
                    || transport && crate::vehicles::vehicle_secondary_weapons::is_dummy_weapon_stem(&u.primary_stem))
            {
                // Retail mounts nothing that fires on its own (a truck, the glider, the
                // Goliath, the WC51 before its .50 cal is bought): the stand-in gun goes.
                let mut w = m5_unarmed_weapon();
                w.name = "Unarmed".into();
                bp.weapon = w;
            }
            // A light vehicle whose modeled gun is its open MG (Kübelwagen, M20, M3A1, 251,
            // M5) shows that MG on its pintle from the factory.
            if vehicle
                && bp.retail_visuals.stock_pintle.is_none()
                && bp.weapon.damage > 0.0
                && bp.weapon.pen_near < 10.0
                && !bp.weapon.weapon_stem.contains("hull")
                && (transport
                    || crate::vehicles::vehicle_secondary_weapons::SecondaryMount::classify(&bp.weapon.weapon_stem, -1, 1, false)
                        == crate::vehicles::vehicle_secondary_weapons::SecondaryMount::Pintle)
            {
                bp.retail_visuals.stock_pintle =
                    crate::squads::squad_visual_states::PintleVisualKind::from_weapon_stem(&bp.weapon.weapon_stem);
            }
        }
        loaded += live.len();
        self.live_squads = live;
        loaded
    }

    /// What one soldier of the squad `sbps` costs an army and how long he takes, before
    /// veterancy: the squad's own retail price (body `cost_ext.time_cost` scaled by
    /// `squad_reinforce_ext.time_cost_percentage`), else that of `faction`'s squad in `role`.
    pub fn reinforce_terms(&self, faction: Faction, sbps: &str, role: SquadRole) -> ReinforceTerms {
        if self.live_squads.contains(sbps)
            && let Some(bp) = self.retail_unit_blueprint(sbps)
            && bp.reinforce_cost_mp > 0.0
            && bp.reinforce_time_per_model_secs > 0.0
        {
            return ReinforceTerms {
                manpower: bp.reinforce_cost_mp,
                secs: bp.reinforce_time_per_model_secs,
                own: true,
            };
        }
        let bp = self.get_for_faction(faction, role);
        let manpower = if bp.reinforce_cost_mp > 0.1 {
            bp.reinforce_cost_mp
        } else if bp.models <= 1 {
            30.0
        } else {
            (0.5 * bp.cost_mp / bp.models as f32).clamp(18.0, 42.0)
        };
        ReinforceTerms {
            manpower,
            secs: bp.reinforce_time_per_model_secs.max(4.0),
            own: false,
        }
    }

    /// The handheld slot weapon `stem`: live when the archive was read, else the embedded
    /// offline table ([`retail_slot_weapon`]).
    pub fn slot_weapon(&self, stem: &str) -> Option<WeaponStats> {
        self.live_slot_weapons
            .as_ref()
            .and_then(|t| t.get(stem).cloned())
            .or_else(|| retail_slot_weapon(stem))
    }

    /// Test shorthand: `0` is the Soviet row, anything else the Wehrmacht's. A match seats any
    /// army on either team (BUG-292), so the game itself asks [`Self::get_for_faction`].
    #[cfg(test)]
    pub(crate) fn get(&self, team: TeamId, role: SquadRole) -> &UnitBlueprintStats {
        let faction = if team == 0 {
            Faction::Soviet
        } else {
            Faction::Wehrmacht
        };
        self.get_for_faction(faction, role)
    }

    pub fn get_for_faction(&self, faction: Faction, role: SquadRole) -> &UnitBlueprintStats {
        match (faction, role) {
            (Faction::Soviet, SquadRole::Pioneer) => &self.soviet_engineer,
            (Faction::Soviet, SquadRole::LineInfantry) => &self.soviet_conscript,
            (Faction::Soviet, SquadRole::MachineGun) => &self.soviet_maxim,
            (Faction::Soviet, SquadRole::AtGun) => &self.soviet_zis3,
            (Faction::Soviet, SquadRole::LightTank) => &self.soviet_t34,
            (Faction::Wehrmacht, SquadRole::Pioneer) => &self.german_pioneer,
            (Faction::Wehrmacht, SquadRole::LineInfantry) => &self.german_grenadier,
            (Faction::Wehrmacht, SquadRole::MachineGun) => &self.german_mg42,
            (Faction::Wehrmacht, SquadRole::AtGun) => &self.ostheer_pak40,
            (Faction::Wehrmacht, SquadRole::LightTank) => &self.german_panzer4,
            (Faction::UsForces, SquadRole::Pioneer) => &self.aef_rear_echelon,
            (Faction::UsForces, SquadRole::LineInfantry) => &self.aef_riflemen,
            (Faction::UsForces, SquadRole::MachineGun) => &self.aef_m2hb,
            (Faction::UsForces, SquadRole::AtGun) => &self.aef_m1_57mm,
            (Faction::UsForces, SquadRole::LightTank) => &self.aef_sherman,
            (Faction::Okw, SquadRole::Pioneer) => &self.okw_sturmpioneer,
            (Faction::Okw, SquadRole::LineInfantry) => &self.okw_volksgrenadier,
            (Faction::Okw, SquadRole::MachineGun) => &self.okw_mg34,
            (Faction::Okw, SquadRole::AtGun) => &self.okw_raketenwerfer,
            (Faction::Okw, SquadRole::LightTank) => &self.okw_panzer4,
            (Faction::British, SquadRole::Pioneer) => &self.british_engineer,
            (Faction::British, SquadRole::LineInfantry) => &self.british_section,
            (Faction::British, SquadRole::MachineGun) => &self.british_vickers,
            (Faction::British, SquadRole::AtGun) => &self.british_6pdr,
            (Faction::British, SquadRole::LightTank) => &self.british_cromwell,
            (fac, ext_role) => self
                .extended_roster
                .get(&(fac, ext_role))
                .unwrap_or(&self.soviet_conscript),
        }
    }

    /// Bind every fielded blueprint to the retail squad blueprint it is
    /// ([`UnitBlueprintStats::retail_squad`]), so intel bulletins can find it. The core and
    /// call-in rows are the `sbps` files `load_from_vfs` reads; the extended roster rows are
    /// the retail squads their names give.
    pub fn assign_retail_squads(&mut self) {
        #[allow(
            clippy::type_complexity,
            reason = "local snapshot tuple, used only in this function"
        )]
        let core: [(&str, fn(&mut ArmyStatsDb) -> &mut UnitBlueprintStats); 36] = [
            ("combat_engineer_squad_mp", |d| &mut d.soviet_engineer),
            ("conscript_squad_mp", |d| &mut d.soviet_conscript),
            ("m1910_maxim_heavy_machine_gun_squad_mp", |d| {
                &mut d.soviet_maxim
            }),
            ("t_34_76_squad_mp", |d| &mut d.soviet_t34),
            ("m1942_zis-3_76mm_at_gun_squad_mp", |d| &mut d.soviet_zis3),
            ("guards_troops_mp", |d| &mut d.soviet_guards),
            ("shock_troops_mp", |d| &mut d.soviet_shocks),
            ("hm-120_38_mortar_squad_mp", |d| &mut d.soviet_hm120),
            ("t_34_85_squad_mp", |d| &mut d.soviet_t34_85),
            ("kv-8_mp", |d| &mut d.soviet_kv8),
            ("kv-1_commander_mp", |d| &mut d.soviet_kv1),
            ("is-2_mp", |d| &mut d.soviet_is2),
            ("pioneer_squad_mp", |d| &mut d.german_pioneer),
            ("grenadier_squad_mp", |d| &mut d.german_grenadier),
            ("mg42_heavy_machine_gun_squad_mp", |d| &mut d.german_mg42),
            ("panzer_iv_squad_mp", |d| &mut d.german_panzer4),
            ("pak40_75mm_at_gun_squad_mp", |d| &mut d.ostheer_pak40),
            ("tiger_squad_mp", |d| &mut d.german_tiger),
            ("rear_echelon_squad_mp", |d| &mut d.aef_rear_echelon),
            ("riflemen_squad_mp", |d| &mut d.aef_riflemen),
            ("m2hb_50cal_hmg_squad_mp", |d| &mut d.aef_m2hb),
            ("m1_57mm_at_gun_squad_mp", |d| &mut d.aef_m1_57mm),
            ("m4a3_sherman_squad_mp", |d| &mut d.aef_sherman),
            ("m26_pershing_mp", |d| &mut d.aef_pershing),
            ("assault_pioneer_squad_mp", |d| &mut d.okw_sturmpioneer),
            ("volksgrenadier_squad_mp", |d| &mut d.okw_volksgrenadier),
            ("mg34_heavy_machine_gun_squad_mp", |d| &mut d.okw_mg34),
            ("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp", |d| {
                &mut d.okw_raketenwerfer
            }),
            ("panzer_iv_ausf_j_battle_group_mp", |d| &mut d.okw_panzer4),
            ("king_tiger_squad_mp", |d| &mut d.okw_king_tiger),
            ("sapper_squad_mp", |d| &mut d.british_engineer),
            ("tommy_squad_mp", |d| &mut d.british_section),
            ("british_machine_gun_squad_mp", |d| &mut d.british_vickers),
            ("brit_6_pounder_at_gun_squad_mp", |d| &mut d.british_6pdr),
            ("cromwell_mk4_75mm_squad_mp", |d| &mut d.british_cromwell),
            ("churchill_default_squad_mp", |d| &mut d.british_churchill),
        ];
        for (sbps, accessor) in core {
            accessor(self).retail_squad = sbps.to_string();
        }
        for ((faction, role), bp) in self.extended_roster.iter_mut() {
            if let Some(sbps) = extended_roster_sbps(*faction, *role) {
                bp.retail_squad = sbps.to_string();
            }
        }
    }

    pub fn heavy_tank_for_faction(&self, faction: Faction) -> &UnitBlueprintStats {
        match faction {
            Faction::Soviet => &self.soviet_is2,
            Faction::Wehrmacht => &self.german_tiger,
            Faction::UsForces => &self.aef_pershing,
            Faction::Okw => &self.okw_king_tiger,
            Faction::British => &self.british_churchill,
        }
    }

    /// The live (or fallback) numbers of the retail commander ability at `rgd_path`.
    pub fn doctrine_ability(&self, rgd_path: &str) -> Option<&DoctrineAbilitySpec> {
        self.doctrine_abilities.get(rgd_path)
    }

    /// The blueprint a doctrine call-in fields for the squad at `sbps_path`.
    pub fn doctrine_unit(&self, sbps_path: &str) -> Option<&UnitBlueprintStats> {
        self.doctrine_units.get(sbps_path)
    }

    /// The blueprint `unit` trains as: the core or extended row already bound to its retail
    /// squad, else its own roster row ([`Self::roster_units`]), else the role blueprint with
    /// the roster's name, price, popcap and build time.
    pub fn roster_blueprint(&self, unit: &crate::protocol::RetailRosterUnit) -> UnitBlueprintStats {
        if let Some(bp) = self.mods.trained.get(unit.sbps) {
            return bp.clone();
        }
        // BUG-278 (M69): a commander unit is the squad its doctrine row names, at the price,
        // population and build time of the building that trains it.
        if crate::base::commander_roster::commander_build(unit.sbps).is_some()
            && let Some(bp) = self.doctrine_units.get(unit.sbps_path)
        {
            let mut bp = bp.clone();
            reprice_to_roster(&mut bp, unit);
            bp.popcap = unit.popcap;
            bp.build_time_secs = unit.build_secs;
            return bp;
        }
        if let Some(bp) = self.blueprint_for_retail_squad(unit.sbps) {
            let mut bp = bp.clone();
            // BUG-236 (M66): the Company Post's Churchill trains at its retail spawner price.
            if crate::base::british_company_tanks::british_spec_unit(unit.sbps).is_some() {
                reprice_to_roster(&mut bp, unit);
                bp.popcap = unit.popcap;
                bp.build_time_secs = unit.build_secs;
            }
            return bp;
        }
        if let Some(bp) = self.roster_units.get(unit.sbps) {
            return bp.clone();
        }
        roster_fallback(self, unit)
    }

    /// Offline blueprints for the roster units without a core or extended row.
    fn build_roster_units(&mut self) {
        let mut units = HashMap::new();
        for unit in crate::protocol::RETAIL_ROSTER
            .iter()
            .chain(crate::base::british_company_tanks::BRITISH_SPEC_ROSTER)
        {
            if self.blueprint_for_retail_squad(unit.sbps).is_some() {
                continue;
            }
            units.insert(unit.sbps.to_string(), roster_fallback(self, unit));
        }
        self.roster_units = units;
    }

    /// Patch the extended-roster rows (each army's scout vehicle, half-track, assault
    /// gun, tank destroyer and rocket launcher rows) from their live `sbps` -> `ebps` ->
    /// weapon files and veterancy. Price, popcap and build time stay the roster's. Before
    /// this the Kubelwagen, for one, fought with an offline "M2HB / 20mm" placeholder and
    /// had no OKW veterancy table.
    fn load_extended_vehicles_from_vfs(
        &mut self,
        vfs: &Vfs,
        idx: &RgdPathIndex,
        ucs: &UcsTable,
    ) -> usize {
        let mut sbps_paths: HashMap<String, String> = HashMap::new();
        for e in vfs.iter() {
            let path = e.vfs_path.as_str();
            if !path.starts_with("attrib/sbps/") || !path.ends_with(".rgd") {
                continue;
            }
            if let Some(stem) = path.rsplit('/').next().and_then(|f| f.strip_suffix(".rgd")) {
                sbps_paths
                    .entry(stem.to_string())
                    .or_insert_with(|| path.to_string());
            }
        }
        let mut loaded = 0usize;
        for ((faction, role), bp) in self.extended_roster.iter_mut() {
            let Some(stem) = extended_roster_sbps(*faction, *role) else {
                continue;
            };
            let Some(path) = sbps_paths.get(stem) else {
                continue;
            };
            let mut live = bp.clone();
            let unarmed = bp.weapon.damage <= 0.0;
            // Milestone 32: the infantry and team-weapon rows (Penals, Panzergrenadiers,
            // Paratroopers, Obersoldaten, Commandos, every sniper and mortar) are read live
            // as well. Before, they fought with an offline placeholder rifle and had no
            // veterancy table at all.
            if !patch_unit_from_sbps(vfs, idx, ucs, path, &mut live, role.is_vehicle()) {
                continue;
            }
            live.role = *role;
            live.retail_squad = stem.to_string();
            // BUG-145 (M58): the live population and build time stay. The offline row's were
            // role placeholders (every light vehicle 26 s, every tank destroyer 46 s, foot
            // squads at their soldier count), so 34 units trained up to 26 s off retail and
            // 11 squads took up to 5 population too little. The price stays the offline
            // row's, which the retail-price gates pin.
            live.cost_mp = bp.cost_mp;
            live.cost_mun = bp.cost_mun;
            live.cost_fuel = bp.cost_fuel;
            // Offline-unarmed rows stay unarmed only when the archive arms them with nothing
            // (the M5 half-track carries a live M2HB, `m5_halftrack_m2hb_hmg_mp`).
            if unarmed && live.weapon.damage <= 0.0 {
                live.weapon = bp.weapon.clone();
            }
            *bp = live;
            loaded += 1;
        }
        loaded
    }

    /// Patch the roster-only units from their live `sbps` -> `ebps` -> weapon files. The
    /// retail roster price, popcap and build time stay (they are the truth-file numbers).
    fn load_roster_from_vfs(&mut self, vfs: &Vfs, idx: &RgdPathIndex, ucs: &UcsTable) -> usize {
        let mut loaded = 0usize;
        // BUG-289 (M70): the Company Post's Comet too. It was left out, and fought with the
        // Cromwell's 640 HP, 160 armor and 75 mm gun.
        for unit in crate::protocol::RETAIL_ROSTER
            .iter()
            .chain(crate::base::british_company_tanks::BRITISH_SPEC_ROSTER)
        {
            let Some(mut bp) = self.roster_units.get(unit.sbps).cloned() else {
                continue;
            };
            let unarmed = bp.weapon.damage <= 0.0;
            if patch_unit_from_sbps(
                vfs,
                idx,
                ucs,
                unit.sbps_path,
                &mut bp,
                unit.role.is_vehicle(),
            ) {
                bp.role = unit.role;
                bp.retail_squad = unit.sbps.to_string();
                // BUG-145 (M58): the live population stays (squad share plus every soldier's);
                // the roster table only knows a foot squad's soldier count.
                reprice_to_roster(&mut bp, unit);
                bp.build_time_secs = unit.build_secs;
                // The live loadout is the squad size (Milestone 36); the roster count only
                // stands in when the archive lists no soldiers.
                if unit.models > 0 && bp.models == 0 {
                    bp.models = unit.models;
                }
                if unarmed && bp.weapon.damage <= 0.0 {
                    bp.weapon = m5_unarmed_weapon();
                    bp.weapon.name = "Unarmed".into();
                }
                loaded += 1;
                self.roster_units.insert(unit.sbps.to_string(), bp);
            }
        }
        loaded
    }

    /// Patch the US Forces dismounted crews from their retail `sbps` (loadout size, soldier
    /// hit points, weapon). They stay free and take no population, as in retail.
    fn load_dismount_squads_from_vfs(
        &mut self,
        vfs: &Vfs,
        idx: &RgdPathIndex,
        ucs: &UcsTable,
    ) -> usize {
        let mut loaded = 0usize;
        for (stem, path) in DISMOUNT_SQUAD_PATHS {
            let Some(mut bp) = self.dismount_squads.get(stem).cloned() else {
                continue;
            };
            if patch_unit_from_sbps(vfs, idx, ucs, path, &mut bp, false) {
                bp.retail_squad = stem.to_string();
                bp.role = SquadRole::LineInfantry;
                bp.popcap = 0;
                bp.cost_mp = 0.0;
                bp.cost_mun = 0.0;
                bp.cost_fuel = 0.0;
                bp.weapon.suppression_per_shot = 0.0;
                bp.weapon.name = dismount_weapon_label(&bp.weapon.weapon_stem, &bp.weapon.name);
                loaded += 1;
                self.dismount_squads.insert(stem.to_string(), bp);
            }
        }
        loaded
    }

    /// The dismounted crew blueprint for retail squad `stem`
    /// (`vehicle_crew_squad_mp`, `usf_medic_squad_mp`, `assault_engineer_squad_mp`).
    pub fn dismount_blueprint(&self, stem: &str) -> Option<UnitBlueprintStats> {
        if let Some(bp) = self.dismount_squads.get(stem) {
            return Some(bp.clone());
        }
        let mut bp = self
            .doctrine_units
            .iter()
            .find(|(k, _)| k.ends_with(&format!("/{stem}.rgd")))
            .map(|(_, v)| v.clone())
            .or_else(|| self.dismount_squads.get("vehicle_crew_squad_mp").cloned())?;
        bp.popcap = 0;
        bp.cost_mp = 0.0;
        bp.cost_mun = 0.0;
        bp.cost_fuel = 0.0;
        Some(bp)
    }

    /// The blueprint the sim fields for retail squad `stem` (`grenadier_squad_mp`): a core
    /// or extended-roster row, else a roster-only row, else a commander call-in, else a
    /// dismounted crew. `None` for a squad the sim does not field.
    pub fn retail_unit_blueprint(&self, stem: &str) -> Option<&UnitBlueprintStats> {
        if let Some(bp) = self.blueprint_for_retail_squad(stem) {
            return Some(bp);
        }
        if let Some(bp) = self.roster_units.get(stem) {
            return Some(bp);
        }
        let suffix = format!("/{stem}.rgd");
        let mut doctrine: Vec<_> = self
            .doctrine_units
            .iter()
            .filter(|(k, _)| k.ends_with(&suffix))
            .collect();
        doctrine.sort_by(|a, b| a.0.cmp(b.0));
        if let Some((_, bp)) = doctrine.first() {
            return Some(bp);
        }
        self.dismount_squads.get(stem)
    }

    /// A fielded blueprint already bound to the retail squad `stem`, if any.
    fn blueprint_for_retail_squad(&self, stem: &str) -> Option<&UnitBlueprintStats> {
        let core = [
            &self.soviet_engineer,
            &self.soviet_conscript,
            &self.soviet_maxim,
            &self.soviet_t34,
            &self.soviet_zis3,
            &self.soviet_guards,
            &self.soviet_shocks,
            &self.soviet_hm120,
            &self.soviet_t34_85,
            &self.soviet_kv8,
            &self.soviet_kv1,
            &self.soviet_is2,
            &self.german_pioneer,
            &self.german_grenadier,
            &self.german_mg42,
            &self.german_panzer4,
            &self.ostheer_pak40,
            &self.german_tiger,
            &self.aef_rear_echelon,
            &self.aef_riflemen,
            &self.aef_m2hb,
            &self.aef_m1_57mm,
            &self.aef_sherman,
            &self.aef_pershing,
            &self.okw_sturmpioneer,
            &self.okw_volksgrenadier,
            &self.okw_mg34,
            &self.okw_raketenwerfer,
            &self.okw_panzer4,
            &self.okw_king_tiger,
            &self.british_engineer,
            &self.british_section,
            &self.british_vickers,
            &self.british_6pdr,
            &self.british_cromwell,
            &self.british_churchill,
        ];
        core.into_iter()
            .chain(self.extended_roster.values())
            .find(|bp| bp.retail_squad == stem)
    }

    fn blueprint_for_retail_squad_mut(&mut self, stem: &str) -> Option<&mut UnitBlueprintStats> {
        let core = [
            &mut self.soviet_engineer,
            &mut self.soviet_conscript,
            &mut self.soviet_maxim,
            &mut self.soviet_t34,
            &mut self.soviet_zis3,
            &mut self.soviet_guards,
            &mut self.soviet_shocks,
            &mut self.soviet_hm120,
            &mut self.soviet_t34_85,
            &mut self.soviet_kv8,
            &mut self.soviet_kv1,
            &mut self.soviet_is2,
            &mut self.german_pioneer,
            &mut self.german_grenadier,
            &mut self.german_mg42,
            &mut self.german_panzer4,
            &mut self.ostheer_pak40,
            &mut self.german_tiger,
            &mut self.aef_rear_echelon,
            &mut self.aef_riflemen,
            &mut self.aef_m2hb,
            &mut self.aef_m1_57mm,
            &mut self.aef_sherman,
            &mut self.aef_pershing,
            &mut self.okw_sturmpioneer,
            &mut self.okw_volksgrenadier,
            &mut self.okw_mg34,
            &mut self.okw_raketenwerfer,
            &mut self.okw_panzer4,
            &mut self.okw_king_tiger,
            &mut self.british_engineer,
            &mut self.british_section,
            &mut self.british_vickers,
            &mut self.british_6pdr,
            &mut self.british_cromwell,
            &mut self.british_churchill,
        ];
        core.into_iter()
            .chain(self.extended_roster.values_mut())
            .find(|bp| bp.retail_squad == stem)
    }

    /// Price every core and extended blueprint bound to a retail roster squad like the roster
    /// (the truth-file numbers), so `Produce` and `ProduceRetail` charge the same.
    fn apply_roster_prices(&mut self) {
        for unit in crate::protocol::RETAIL_ROSTER {
            if let Some(bp) = self.blueprint_for_retail_squad_mut(unit.sbps) {
                reprice_to_roster(bp, unit);
            }
        }
    }

    /// BUG-145 (M58): give every offline blueprint bound to a retail squad that squad's
    /// retail population and build time ([`crate::squads::retail_roster_tables::RETAIL_SQUAD_POP_BUILD`]), so the
    /// tables match the archive when it is not mounted. Build times follow the live
    /// loader's clamp (emplaced guns author their construction time there).
    fn apply_retail_pop_and_build_times(&mut self) {
        for bp in self.blueprints_mut() {
            let Some((pop, secs)) = crate::squads::retail_roster_tables::retail_pop_build(&bp.retail_squad) else {
                continue;
            };
            bp.popcap = pop;
            if secs >= 2.0 {
                bp.build_time_secs = secs.clamp(6.0, 90.0);
            }
        }
    }

    /// Offline doctrine numbers and call-in blueprints: the doctrine table's catalog values,
    /// the hand-tuned legacy spec where a slot has one, and the fielded blueprint of the
    /// same retail squad (else the role's blueprint) for each call-in squad.
    fn build_doctrine_fallbacks(&mut self) {
        use crate::doctrine::{DoctrineEffect, role_for_sbps, sbps_stem};
        use crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES;
        use crate::protocol::RETAIL_COMMANDERS;
        let mut units = HashMap::new();
        for row in RETAIL_DOCTRINE_ABILITIES {
            for sbps in row.squads.iter().chain(row.fielded_squads()) {
                if units.contains_key(*sbps) {
                    continue;
                }
                let stem = sbps_stem(sbps);
                let role = role_for_sbps(sbps);
                let faction = sbps
                    .split('/')
                    .nth(3)
                    .and_then(Faction::from_code)
                    .or_else(|| row.race())
                    .unwrap_or(Faction::Soviet);
                let mut bp = match self.blueprint_for_retail_squad(stem) {
                    Some(bp) => bp.clone(),
                    // Not the role's (Panzergrenadier) blueprint: its own retail soldiers.
                    None if stem == crate::JAEGER_COMMAND_SQUAD => {
                        crate::jaeger_command_blueprint(&self.german_grenadier)
                    }
                    None => {
                        let mut bp = self.get_for_faction(faction, role).clone();
                        bp.display_name = row.name.to_string();
                        bp.forget_texts();
                        bp
                    }
                };
                if let Some(build) = crate::base::commander_roster::commander_build(stem) {
                    bp.display_name = build.unit.name.to_string();
                }
                bp.role = role;
                bp.retail_squad = stem.to_string();
                units.insert(sbps.to_string(), bp);
            }
        }
        self.doctrine_units = units;
        let mut specs = HashMap::new();
        for row in RETAIL_DOCTRINE_ABILITIES {
            let legacy = RETAIL_COMMANDERS
                .iter()
                .flat_map(|c| c.abilities.iter())
                .find(|slot| slot.rgd_path == row.rgd_path)
                .and_then(|slot| slot.sim_kind)
                .map(|k| k.spec());
            let mut spec = DoctrineAbilitySpec {
                rgd_path: row.rgd_path.to_string(),
                display_name: row.name.to_string(),
                description: String::new(),
                icon_name: row.icon.to_string(),
                cp_required: row.cp,
                cost_mp: row.mp,
                cost_mun: row.mun,
                cost_fuel: row.fuel,
                recharge_secs: row.fallback_recharge(),
                needs_map_target: row.needs_target(),
                is_passive: row.is_passive(),
                live: false,
                // No cast ability of its own: the unlock is paid at the squads' price.
                priced_by_squads: matches!(row.effect(), DoctrineEffect::CallIn { .. })
                    && row.abilities.is_empty(),
            };
            // Milestone 72 (BUG-362): the price and recharge of the ability the card opens.
            if let Some(c) = crate::commanders::commander_cards::card_ability(row.key()) {
                [spec.cost_mp, spec.cost_mun, spec.cost_fuel] = c.cost;
                spec.priced_by_squads = false;
            }
            if let Some((_, mp, mun, fuel, _)) = legacy {
                // CP stays the table's (the installed game's gate, 0 included: Panzerfüsiliers,
                // Assault Engineers and the T4 tank unlocks are 0-CP cards in retail).
                if spec.cost_mp + spec.cost_mun + spec.cost_fuel <= 0.0 {
                    (spec.cost_mp, spec.cost_mun, spec.cost_fuel) = (mp, mun, fuel);
                }
            }
            if spec.priced_by_squads && row.squads.len() == 1 && spec.cost_mp + spec.cost_fuel > 0.0
            {
                // Offline, the doctrine row's price is the squad's retail price.
                if let Some(bp) = self.doctrine_units.get_mut(row.squads[0]) {
                    (bp.cost_mp, bp.cost_mun, bp.cost_fuel) =
                        (spec.cost_mp, spec.cost_mun, spec.cost_fuel);
                }
            }
            self.price_call_in(row, &mut spec);
            if let DoctrineEffect::Passive(_) = row.effect() {
                spec.recharge_secs = 0.0;
            }
            if spec.is_passive {
                // BUG-095: the retail upgrade is free (`upgrade_bag/time_cost` all zero).
                (spec.cost_mp, spec.cost_mun, spec.cost_fuel) = (0.0, 0.0, 0.0);
                spec.priced_by_squads = false;
            }
            specs.insert(row.rgd_path.to_string(), spec);
        }
        self.doctrine_abilities = specs;
    }

    /// A call-in with no price of its own costs what its squads cost.
    fn price_call_in(
        &self,
        row: &crate::doctrine::DoctrineAbility,
        spec: &mut DoctrineAbilitySpec,
    ) {
        if !matches!(row.effect(), crate::doctrine::DoctrineEffect::CallIn { .. }) {
            return;
        }
        if spec.cost_mp + spec.cost_mun + spec.cost_fuel > 0.0 {
            return;
        }
        for sbps in row.squads {
            if let Some(bp) = self.doctrine_units.get(*sbps) {
                spec.cost_mp += bp.cost_mp;
                spec.cost_mun += bp.cost_mun;
                spec.cost_fuel += bp.cost_fuel;
            }
        }
    }

    /// Read every doctrine ability and call-in squad live from the archive: names, effect
    /// text and icons from `commander_ability_bag`, CP from the granted upgrade or the
    /// ability, cost, recharge and targeting from `ability_bag`, and the call-in squads from
    /// their `sbps` -> `ebps` -> weapon files. Returns how many files it read.
    fn load_doctrine_from_vfs(&mut self, vfs: &Vfs, idx: &RgdPathIndex, ucs: &UcsTable) -> usize {
        use crate::doctrine::{DoctrineEffect, role_for_sbps};
        use crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES;
        let mut loaded = 0usize;
        let squads: Vec<String> = self.doctrine_units.keys().cloned().collect();
        for sbps in squads {
            let role = role_for_sbps(&sbps);
            let Some(mut bp) = self.doctrine_units.get(&sbps).cloned() else {
                continue;
            };
            if patch_unit_from_sbps(vfs, idx, ucs, &sbps, &mut bp, role.is_vehicle()) {
                bp.role = role;
                loaded += 1;
                self.doctrine_units.insert(sbps, bp);
            }
        }
        for row in RETAIL_DOCTRINE_ABILITIES {
            let Some(mut spec) = self.doctrine_abilities.get(row.rgd_path).cloned() else {
                continue;
            };
            let race = row.race().map(Faction::code).unwrap_or_default();
            let upgrade = row
                .rgd_path
                .replacen("attrib/commander_ability/", "attrib/upgrade/", 1);
            let ability = row.cast_ability().and_then(|stem| idx.ability(stem, race));
            let mut live = spec.clone();
            // The CP the doctrine needs, and the ability's own price, recharge and targeting.
            live.cp_required = 0;
            live.cost_mp = 0.0;
            live.cost_mun = 0.0;
            live.cost_fuel = 0.0;
            let mut cmd = CommanderAbilitySpec {
                kind: CommanderAbilityKind::SupplyDrop,
                display_name: live.display_name.clone(),
                description: String::new(),
                icon_name: live.icon_name.clone(),
                cp_required: 0,
                cost_mp: 0.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                recharge_secs: 0.0,
                needs_map_target: false,
                is_passive: spec.is_passive,
            };
            if !patch_commander_ability_from_rgd(
                vfs,
                ucs,
                row.rgd_path,
                Some(&upgrade),
                ability,
                &mut cmd,
            ) {
                continue;
            }
            loaded += 1;
            spec.live = true;
            if !cmd.display_name.is_empty() {
                spec.display_name = cmd.display_name;
            }
            if !cmd.description.is_empty() {
                spec.description = cmd.description;
            }
            if !cmd.icon_name.is_empty() {
                spec.icon_name = cmd.icon_name;
            }
            // CP is the requirement of the upgrade the commander ability grants
            // (`commander_ability_bag.upgrade`, which may differ from the mirrored path, as
            // Scorched Earth's NKVD upgrade does). Heavy call-ins whose unlock upgrade has
            // an empty requirement list keep the doctrine's CP (the requirement sits on the
            // production side in retail).
            let bag_upgrade = read_rgd(vfs, row.rgd_path).and_then(|ca| {
                ca.root
                    .get("commander_ability_bag")
                    .and_then(RgdValue::as_table)
                    .and_then(|bag| bag.get("upgrade"))
                    .and_then(RgdValue::as_str)
                    .filter(|stem| !stem.is_empty())
                    .map(str::to_string)
            });
            let granted = bag_upgrade
                .iter()
                .flat_map(|stem| {
                    let dir = upgrade.rsplit_once('/').map_or("", |(d, _)| d);
                    let root = format!("attrib/upgrade/{race}/commander");
                    [
                        format!("{dir}/{stem}.rgd"),
                        format!("{root}/ability/{stem}.rgd"),
                        format!("{root}/passive/{stem}.rgd"),
                    ]
                })
                .chain(std::iter::once(upgrade.clone()))
                .find_map(|path| {
                    let up = read_rgd(vfs, &path)?;
                    let bag = up.root.get("upgrade_bag").and_then(RgdValue::as_table)?;
                    find_required_command_points(bag)
                });
            // The cast ability can gate higher than its upgrade (Combined Arms: upgrade 4,
            // ability 8); the effective requirement is the larger.
            let cast_cp = ability.and_then(|path| {
                let ab = read_rgd(vfs, path)?;
                let bag = ab.root.get("ability_bag").and_then(RgdValue::as_table)?;
                find_required_command_points(bag)
            });
            let gate = granted.unwrap_or(0).max(cast_cp.unwrap_or(0));
            // The installed game's gate: the unlock upgrade, the cast ability and the call-in
            // squads' own `squad_requirement_ext` (where heavy tanks keep theirs). A card
            // none of them gates is a 0-CP card.
            spec.cp_required = decode_commander_ability_cp(
                vfs,
                idx,
                row.rgd_path,
                row.abilities,
                row.fielded_squads(),
            )
            .unwrap_or(gate);
            if cmd.cost_mp + cmd.cost_mun + cmd.cost_fuel > 0.0 {
                spec.cost_mp = cmd.cost_mp;
                spec.cost_mun = cmd.cost_mun;
                spec.cost_fuel = cmd.cost_fuel;
                spec.priced_by_squads = false;
            } else if matches!(row.effect(), DoctrineEffect::CallIn { .. }) {
                spec.priced_by_squads = true;
                spec.cost_mp = 0.0;
                spec.cost_mun = 0.0;
                spec.cost_fuel = 0.0;
                self.price_call_in(row, &mut spec);
            }
            if cmd.recharge_secs > 0.0 && !spec.is_passive {
                spec.recharge_secs = cmd.recharge_secs;
            }
            if cmd.needs_map_target && !spec.is_passive {
                spec.needs_map_target = true;
            }
            if spec.is_passive {
                // BUG-095: retail buys the bare upgrade, free at its CP; the old modal
                // ability a row may still name (`forward_hq`) is not what the card casts.
                (spec.cost_mp, spec.cost_mun, spec.cost_fuel) = (0.0, 0.0, 0.0);
                spec.priced_by_squads = false;
                spec.recharge_secs = 0.0;
                spec.needs_map_target = false;
            }
            self.doctrine_abilities
                .insert(row.rgd_path.to_string(), spec);
        }
        loaded
    }

    pub fn commander_info(&self, id: CommanderId) -> Option<&CommanderInfo> {
        self.commanders.get(&id)
    }

    pub fn commander_ability(&self, kind: CommanderAbilityKind) -> Option<&CommanderAbilitySpec> {
        self.commander_abilities.get(&kind)
    }

    pub fn grenade_for_faction(&self, faction: Faction) -> &SquadAbilitySpec {
        match faction {
            Faction::Soviet => &self.soviet_molotov,
            Faction::Wehrmacht | Faction::Okw | Faction::UsForces | Faction::British => {
                &self.german_rifle_grenade
            }
        }
    }

    pub fn defaults() -> Self {
        let mut commanders = HashMap::new();
        for faction in Faction::all() {
            for cid in faction.default_commanders() {
                commanders.insert(
                    cid,
                    CommanderInfo {
                        id: cid,
                        display_name: cid.display_name().to_string(),
                        portrait_icon: cid.portrait_icon().to_string(),
                        abilities: cid.abilities(),
                    },
                );
            }
        }

        let mut commander_abilities = HashMap::new();
        let mut kinds = std::collections::BTreeSet::new();
        for faction in Faction::all() {
            for cid in faction.default_commanders() {
                for kind in cid.abilities() {
                    kinds.insert(kind);
                }
            }
        }
        for kind in kinds {
            let (cp, mp, mun, fuel, target) = kind.spec();
            commander_abilities.insert(
                kind,
                CommanderAbilitySpec {
                    kind,
                    display_name: kind.display_name().to_string(),
                    description: String::new(),
                    icon_name: String::new(),
                    cp_required: cp,
                    cost_mp: mp,
                    cost_mun: mun,
                    cost_fuel: fuel,
                    recharge_secs: 60.0,
                    needs_map_target: target,
                    is_passive: kind.is_passive(),
                },
            );
        }

        let mut db = Self {
            tuning: crate::match_tuning::MatchTuning::default(),
            soviet_engineer: UnitBlueprintStats {
                display_name: "Combat Engineer Squad".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::Pioneer,
                models: 4,
                hp_per_model: 80.0,
                armor_front: 1.0,
                armor_rear: 1.0,
                target_size: 1.0,
                speed: 3.0,
                vision_radius: 35.0,
                cost_mp: 170.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                popcap: 5,
                weapon: WeaponStats {
                    name: "Mosin Carbine".into(),
                    damage: 10.0,
                    range_near: 7.0,
                    range_mid: 18.0,
                    range_far: 35.0,
                    acc_near: 0.68,
                    acc_mid: 0.45,
                    acc_far: 0.25,
                    pen_near: 1.0,
                    pen_mid: 1.0,
                    pen_far: 1.0,
                    cooldown_secs: 1.35,
                    mag_size: 6,
                    reload_secs: 2.6,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.5,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 0.0,
                    is_cannon: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_conscript: UnitBlueprintStats {
                display_name: "Conscript Squad".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LineInfantry,
                models: 6,
                hp_per_model: 80.0,
                armor_front: 1.0,
                armor_rear: 1.0,
                target_size: 1.0,
                speed: 3.0,
                vision_radius: 35.0,
                cost_mp: 240.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                popcap: 6,
                weapon: WeaponStats {
                    name: "Mosin-Nagant Rifle".into(),
                    damage: 12.0,
                    range_near: 8.75,
                    range_mid: 25.0,
                    range_far: 35.0,
                    acc_near: 0.757,
                    acc_mid: 0.660,
                    acc_far: 0.557,
                    pen_near: 1.0,
                    pen_mid: 1.0,
                    pen_far: 1.0,
                    cooldown_secs: 1.5,
                    mag_size: 8,
                    reload_secs: 2.8,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.5,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 0.0,
                    is_cannon: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    // mosin_nagant_rifle_conscript_mp.rgd: aim 0.5s × (0.25/2.25/3.5),
                    // wind_down 1.625s, cooldown 1.5s × (0.25/1.0/1.875).
                    aim_time_secs: 0.5,
                    aim_mult_near: 0.25,
                    aim_mult_mid: 2.25,
                    aim_mult_far: 3.5,
                    wind_up_secs: 0.0,
                    wind_down_secs: 1.625,
                    cd_mult_near: 0.25,
                    cd_mult_mid: 1.0,
                    cd_mult_far: 1.875,
                    burst_duration_secs: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_maxim: UnitBlueprintStats {
                display_name: "M1910 Maxim Heavy Machine Gun".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::MachineGun,
                models: 6,
                hp_per_model: 80.0,
                armor_front: 1.0,
                armor_rear: 1.0,
                target_size: 1.0,
                speed: 2.5,
                vision_radius: 35.0,
                cost_mp: 240.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                popcap: 7,
                weapon: WeaponStats {
                    name: "M1910 Maxim 7.62mm".into(),
                    damage: 6.0,
                    range_near: 11.25,
                    range_mid: 27.0,
                    range_far: 45.0,
                    acc_near: 0.58,
                    acc_mid: 0.48,
                    acc_far: 0.36,
                    pen_near: 2.2,
                    pen_mid: 1.8,
                    pen_far: 1.4,
                    cooldown_secs: 0.32,
                    mag_size: 28,
                    reload_secs: 3.2,
                    rounds_per_burst: 12,
                    moving_acc_mult: 0.0,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: true,
                    // Milestone 52: retail `maxim_m1910_hmg_mp` lays 0.0065 a round, 0.0618/s;
                    // this stand-in fires 28.4 rounds/s, so 0.00218 a round keeps that per
                    // second. A suppressed squad still takes 0.65 of it.
                    suppression_per_shot: 0.00218,
                    target_suppressed_supp_mult: 0.65,
                    nearby_suppression_radius: 15.0,
                    nearby_suppression_mult: 1.1,
                    aoe_radius: 0.0,
                    is_cannon: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_t34: UnitBlueprintStats {
                display_name: "T-34/76 Medium Tank".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LightTank,
                models: 1,
                hp_per_model: 640.0,
                armor_front: 150.0,
                armor_rear: 75.0,
                target_size: 20.0,
                speed: 6.5,
                vision_radius: 35.0,
                cost_mp: 300.0,
                cost_mun: 0.0,
                cost_fuel: 90.0,
                popcap: 12,
                weapon: WeaponStats {
                    name: "76mm F-34 Cannon".into(),
                    damage: 160.0,
                    range_near: 10.0,
                    range_mid: 24.0,
                    range_far: 40.0,
                    acc_near: 0.05,
                    acc_mid: 0.0375,
                    acc_far: 0.025,
                    pen_near: 120.0,
                    pen_mid: 100.0,
                    pen_far: 80.0,
                    cooldown_secs: 5.5,
                    mag_size: 1,
                    reload_secs: 5.5,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 3.5,
                    is_cannon: true,
                    point_blank: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            german_pioneer: UnitBlueprintStats {
                display_name: "Pioneer Squad".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::Pioneer,
                models: 4,
                hp_per_model: 80.0,
                armor_front: 1.0,
                armor_rear: 1.0,
                target_size: 1.0,
                speed: 3.0,
                vision_radius: 42.0,
                cost_mp: 200.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                popcap: 5,
                weapon: WeaponStats {
                    name: "MP40 SMG".into(),
                    damage: 7.5,
                    range_near: 7.0,
                    range_mid: 18.0,
                    range_far: 35.0,
                    acc_near: 0.72,
                    acc_mid: 0.42,
                    acc_far: 0.20,
                    pen_near: 1.0,
                    pen_mid: 1.0,
                    pen_far: 1.0,
                    cooldown_secs: 0.65,
                    mag_size: 14,
                    reload_secs: 2.5,
                    rounds_per_burst: 4,
                    moving_acc_mult: 0.75,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 0.0,
                    is_cannon: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            german_grenadier: UnitBlueprintStats {
                display_name: "Grenadier Squad".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LineInfantry,
                models: 4,
                hp_per_model: 80.0,
                armor_front: 1.0,
                armor_rear: 1.0,
                target_size: 0.91,
                speed: 3.0,
                vision_radius: 35.0,
                cost_mp: 240.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                popcap: 7,
                weapon: WeaponStats {
                    // kar98k grenadier rifle as live-decoded from the retail AttribArchive:
                    // aim 0.375s x (0.125/2.5/3.25), wind_down 1.3s, cooldown 1.0s x (0.25/1/1.5).
                    name: "Kar98k Rifle".into(),
                    damage: 16.0,
                    range_near: 8.75,
                    range_mid: 25.0,
                    range_far: 35.0,
                    acc_near: 0.748,
                    acc_mid: 0.661,
                    acc_far: 0.598,
                    pen_near: 1.0,
                    pen_mid: 1.0,
                    pen_far: 1.0,
                    cooldown_secs: 1.0,
                    mag_size: 7,
                    reload_secs: 2.05,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.5,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 0.0,
                    is_cannon: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    aim_time_secs: 0.375,
                    aim_mult_near: 0.125,
                    aim_mult_mid: 2.5,
                    aim_mult_far: 3.25,
                    wind_down_secs: 1.3,
                    cd_mult_near: 0.25,
                    cd_mult_mid: 1.0,
                    cd_mult_far: 1.5,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            german_mg42: UnitBlueprintStats {
                display_name: "MG42 Heavy Machine Gun".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::MachineGun,
                models: 4,
                hp_per_model: 80.0,
                armor_front: 1.0,
                armor_rear: 1.0,
                target_size: 1.0,
                speed: 2.4,
                vision_radius: 35.0,
                cost_mp: 260.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                popcap: 7,
                weapon: WeaponStats {
                    name: "MG42 7.92mm".into(),
                    damage: 6.5,
                    range_near: 11.25,
                    range_mid: 27.0,
                    range_far: 45.0,
                    acc_near: 0.60,
                    acc_mid: 0.52,
                    acc_far: 0.40,
                    pen_near: 2.5,
                    pen_mid: 2.0,
                    pen_far: 1.6,
                    cooldown_secs: 0.25,
                    mag_size: 32,
                    reload_secs: 3.1,
                    rounds_per_burst: 16,
                    moving_acc_mult: 0.0,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: true,
                    // Milestone 52: retail `hmg_team_mg42_mp` lays 0.012 a round (0.00012 x
                    // infantry 100), 0.0932/s; this stand-in fires 47.2 rounds/s.
                    suppression_per_shot: 0.00197,
                    nearby_suppression_radius: 13.0,
                    nearby_suppression_mult: 0.8,
                    aoe_radius: 0.0,
                    is_cannon: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            german_panzer4: UnitBlueprintStats {
                display_name: "Panzer IV Medium Tank".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LightTank,
                models: 1,
                hp_per_model: 640.0,
                armor_front: 180.0,
                armor_rear: 90.0,
                target_size: 20.0,
                speed: 6.3,
                vision_radius: 35.0,
                cost_mp: 350.0,
                cost_mun: 0.0,
                cost_fuel: 120.0,
                popcap: 14,
                weapon: WeaponStats {
                    name: "75mm KwK 40 L/48".into(),
                    damage: 160.0,
                    range_near: 10.0,
                    range_mid: 24.0,
                    range_far: 40.0,
                    acc_near: 0.05,
                    acc_mid: 0.0375,
                    acc_far: 0.025,
                    pen_near: 125.0,
                    pen_mid: 115.0,
                    pen_far: 110.0,
                    cooldown_secs: 5.5,
                    mag_size: 1,
                    reload_secs: 5.5,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 3.5,
                    is_cannon: true,
                    point_blank: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_zis3: at_gun_fallback(
                "M1942 ZiS-3 76mm AT Gun",
                "76mm ZiS-3",
                6.0,
                180.0,
                170.0,
                160.0,
            ),
            ostheer_pak40: at_gun_fallback(
                "PaK 40 75mm AT Gun",
                "75mm PaK 40",
                4.7,
                220.0,
                200.0,
                180.0,
            ),
            soviet_guards: UnitBlueprintStats {
                display_name: "Guards Rifle Infantry".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LineInfantry,
                models: 6,
                hp_per_model: 80.0,
                armor_front: 1.0,
                armor_rear: 1.0,
                target_size: 0.85,
                speed: 3.0,
                vision_radius: 35.0,
                cost_mp: 360.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                popcap: 9,
                weapon: WeaponStats {
                    name: "Mosin + PTRS-41".into(),
                    damage: 16.0,
                    range_near: 8.75,
                    range_mid: 21.0,
                    range_far: 35.0,
                    acc_near: 0.78,
                    acc_mid: 0.68,
                    acc_far: 0.56,
                    pen_near: 70.0,
                    pen_mid: 60.0,
                    pen_far: 50.0,
                    cooldown_secs: 1.25,
                    mag_size: 5,
                    reload_secs: 2.6,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.5,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 0.0,
                    is_cannon: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                // Retail `guards_troops_mp`: `ptrs_41_at_rifle_package_guard_troop_mp` hands two
                // soldiers a PTRS-41 at spawn (two of the squad's four weapon slots).
                spawn_weapons: retail_slot_weapon("guard_troop_ptrs_41_mp")
                    .map(|weapon| SpawnWeapon { weapon, carriers: 2, slots: 2, drop_rate: 0.1 })
                    .into_iter()
                    .collect(),
                weapon_slots: Some(4),
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_shocks: UnitBlueprintStats {
                display_name: "Shock Troops".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LineInfantry,
                models: 6,
                hp_per_model: 80.0,
                armor_front: 1.5,
                armor_rear: 1.5,
                target_size: 0.85,
                speed: 3.0,
                vision_radius: 35.0,
                cost_mp: 360.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                popcap: 9,
                weapon: WeaponStats {
                    name: "PPSh-41 SMG".into(),
                    damage: 8.0,
                    range_near: 7.0,
                    range_mid: 16.0,
                    range_far: 28.0,
                    acc_near: 0.72,
                    acc_mid: 0.42,
                    acc_far: 0.16,
                    pen_near: 1.0,
                    pen_mid: 1.0,
                    pen_far: 1.0,
                    cooldown_secs: 0.45,
                    mag_size: 30,
                    reload_secs: 2.8,
                    rounds_per_burst: 5,
                    moving_acc_mult: 0.75,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 0.0,
                    is_cannon: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_hm120: UnitBlueprintStats {
                display_name: "HM-38 120mm Mortar Squad".into(),
                help_text: "Heavy long-range mortar team effective against dug-in infantry and team weapons.".into(),
                brief_text: "Indirect fire support. High explosive blast.".into(),
                extra_text: String::new(),
                role: SquadRole::Mortar,
                models: 5,
                hp_per_model: 80.0,
                armor_front: 1.0,
                armor_rear: 1.0,
                target_size: 1.2,
                speed: 3.0,
                vision_radius: 35.0,
                cost_mp: 340.0,
                cost_mun: 0.0,
                cost_fuel: 0.0,
                popcap: 8,
                weapon: WeaponStats {
                    name: "HM-38 120mm Mortar".into(),
                    damage: 160.0,
                    range_near: 25.0,
                    range_mid: 60.0,
                    range_far: 100.0,
                    acc_near: 0.75,
                    acc_mid: 0.65,
                    acc_far: 0.55,
                    pen_near: 45.0,
                    pen_mid: 45.0,
                    pen_far: 45.0,
                    cooldown_secs: 6.5,
                    mag_size: 1,
                    reload_secs: 6.5,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.0,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: true,
                    suppression_per_shot: 0.0,
                    aoe_radius: 6.5,
                    is_cannon: false,
                    is_mortar: true,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_t34_85: UnitBlueprintStats {
                display_name: "T-34/85 Medium Tank".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LightTank,
                models: 1,
                hp_per_model: 800.0,
                armor_front: 160.0,
                armor_rear: 80.0,
                target_size: 20.0,
                speed: 6.3,
                vision_radius: 35.0,
                cost_mp: 380.0,
                cost_mun: 0.0,
                cost_fuel: 130.0,
                popcap: 14,
                weapon: WeaponStats {
                    name: "ZiS-S-53 85mm Gun".into(),
                    damage: 160.0,
                    range_near: 10.0,
                    range_mid: 24.0,
                    range_far: 40.0,
                    acc_near: 0.05,
                    acc_mid: 0.0375,
                    acc_far: 0.025,
                    pen_near: 160.0,
                    pen_mid: 140.0,
                    pen_far: 120.0,
                    cooldown_secs: 6.15,
                    mag_size: 1,
                    reload_secs: 6.15,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 3.5,
                    is_cannon: true,
                    point_blank: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_kv8: UnitBlueprintStats {
                display_name: "KV-8 Flamethrower Tank".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LightTank,
                models: 1,
                hp_per_model: 960.0,
                armor_front: 260.0,
                armor_rear: 145.0,
                target_size: 23.0,
                speed: 5.1,
                vision_radius: 35.0,
                cost_mp: 390.0,
                cost_mun: 0.0,
                cost_fuel: 145.0,
                popcap: 15,
                weapon: WeaponStats {
                    name: "ATO-41 Flamethrower".into(),
                    damage: 10.0,
                    range_near: 10.0,
                    range_mid: 20.0,
                    range_far: 30.0,
                    acc_near: 1.0,
                    acc_mid: 1.0,
                    acc_far: 1.0,
                    pen_near: 2.5,
                    pen_mid: 2.5,
                    pen_far: 2.5,
                    cooldown_secs: 3.0,
                    mag_size: 1,
                    reload_secs: 3.0,
                    rounds_per_burst: 5,
                    burst_duration_secs: 5.0,
                    burst_rate_of_fire: 1.0,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 3.0,
                    is_cannon: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_kv1: UnitBlueprintStats {
                display_name: "KV-1 Heavy Tank".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LightTank,
                models: 1,
                hp_per_model: 960.0,
                armor_front: 260.0,
                armor_rear: 145.0,
                target_size: 23.0,
                speed: 5.1,
                vision_radius: 35.0,
                cost_mp: 390.0,
                cost_mun: 0.0,
                cost_fuel: 145.0,
                popcap: 15,
                weapon: WeaponStats {
                    name: "76mm ZiS-5 Cannon".into(),
                    damage: 160.0,
                    range_near: 10.0,
                    range_mid: 24.0,
                    range_far: 40.0,
                    acc_near: 0.05,
                    acc_mid: 0.0375,
                    acc_far: 0.025,
                    pen_near: 120.0,
                    pen_mid: 100.0,
                    pen_far: 80.0,
                    cooldown_secs: 5.8,
                    mag_size: 1,
                    reload_secs: 5.8,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 3.5,
                    is_cannon: true,
                    point_blank: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            soviet_is2: UnitBlueprintStats {
                display_name: "IS-2 Heavy Tank".into(),
                help_text: String::new(),
                brief_text: String::new(),
                extra_text: String::new(),
                role: SquadRole::LightTank,
                models: 1,
                hp_per_model: 1040.0,
                armor_front: 340.0,
                armor_rear: 140.0,
                target_size: 25.0,
                speed: 5.0,
                vision_radius: 35.0,
                cost_mp: 640.0,
                cost_mun: 0.0,
                cost_fuel: 230.0,
                popcap: 21,
                weapon: WeaponStats {
                    name: "122mm D-25T Heavy Gun".into(),
                    damage: 160.0,
                    range_near: 10.0,
                    range_mid: 25.0,
                    range_far: 45.0,
                    acc_near: 0.05,
                    acc_mid: 0.0375,
                    acc_far: 0.025,
                    pen_near: 260.0,
                    pen_mid: 230.0,
                    pen_far: 200.0,
                    cooldown_secs: 7.5,
                    mag_size: 1,
                    reload_secs: 7.5,
                    rounds_per_burst: 1,
                    moving_acc_mult: 0.5,
                    moving_cooldown_mult: 1.0,
                    disable_moving_firing: false,
                    suppression_per_shot: 0.0,
                    aoe_radius: 5.5,
                    is_cannon: true,
                    point_blank: false,
                    is_mortar: false,
                    deflection_damage_multiplier: 0.0,
                    ..Default::default()
                },
                acceleration: 10.0,
                deceleration: 14.0,
                rotation_rate_deg: 870.0,
                build_time_secs: 0.0,
                reinforce_cost_mp: 0.0,
                reinforce_time_per_model_secs: 0.0,
                vet_ranks: Vec::new(),
                secondary_weapons: Vec::new(),
                retail_visuals: Default::default(),
                spawn_weapons: Vec::new(),
                weapon_slots: None,
                suppression: None,
                capture_rates: None,
                retail_squad: String::new(),            },
            german_tiger: tank_fallback(
                "Tiger PzKpfw VI",
                "88mm KwK 36",
                960.0,
                280.0,
                120.0,
                5.2,
                640.0,
                230.0,
                18,
                200.0,
                (260.0, 220.0, 180.0),
                7.2,
            ),
            aef_rear_echelon: rifle_squad(
                "Rear Echelon Troops",
                "M1 Carbine",
                SquadRole::Pioneer,
                4,
                200.0,
                5,
                8.0,
                35.0,
                0.85,
                15,
                2.4,
                2,
                0.65,
                0.0,
                3.0,
            ),
            aef_riflemen: rifle_squad(
                "Riflemen",
                "M1 Garand",
                SquadRole::LineInfantry,
                5,
                280.0,
                7,
                16.0,
                35.0,
                1.15,
                8,
                2.4,
                1,
                0.5,
                0.0,
                3.0,
            ),
            aef_m2hb: hmg_fallback(
                "M2HB .50 cal Machine Gun Team",
                "M2HB .50 cal",
                4,
                260.0,
                6,
                10.0,
                // Milestone 52: retail `m2hb_50cal_mp` 0.054 a round, 0.102/s; this stand-in
                // fires 17.6 rounds/s.
                0.00579,
                8,
                4.0,
            ),
            aef_m1_57mm: at_gun_fallback(
                "M1 57mm Anti-Tank Gun",
                "57mm M1",
                5.2,
                170.0,
                150.0,
                130.0,
            ),
            aef_sherman: tank_fallback(
                "M4A3 Sherman Medium Tank",
                "75mm M3 Cannon",
                640.0,
                160.0,
                80.0,
                6.2,
                380.0,
                100.0,
                12,
                160.0,
                (130.0, 110.0, 90.0),
                5.4,
            ),
            aef_pershing: tank_fallback(
                "M26 Pershing Heavy Tank",
                "90mm M3 Cannon",
                960.0,
                260.0,
                110.0,
                5.4,
                680.0,
                200.0,
                16,
                200.0,
                (240.0, 200.0, 160.0),
                6.8,
            ),
            okw_sturmpioneer: rifle_squad(
                "Sturmpioneer Squad",
                "MP40 SMG",
                SquadRole::Pioneer,
                4,
                240.0,
                6,
                8.0,
                32.0,
                0.55,
                14,
                2.5,
                4,
                0.75,
                0.0,
                3.0,
            ),
            okw_volksgrenadier: rifle_squad(
                "Volksgrenadiers",
                "Kar98k Rifle",
                SquadRole::LineInfantry,
                5,
                250.0,
                6,
                14.0,
                35.0,
                1.35,
                5,
                2.6,
                1,
                0.5,
                0.0,
                3.0,
            ),
            okw_mg34: hmg_fallback(
                "MG34 Heavy Machine Gun Team",
                "MG34 7.92mm",
                4,
                250.0,
                6,
                6.0,
                // Milestone 52: retail `hmg_team_mg34_mp` 0.0125 a round, 0.0909/s; this
                // stand-in fires 31.1 rounds/s.
                0.00292,
                12,
                3.4,
            ),
            okw_raketenwerfer: at_gun_fallback(
                "Raketenwerfer 43 Anti-Tank Rocket Launcher",
                "88mm Raketenwerfer 43",
                6.5,
                240.0,
                180.0,
                90.0,
            ),
            okw_panzer4: tank_fallback(
                "Panzer IV Ausf. J Medium Tank",
                "75mm KwK 40 L/48",
                640.0,
                180.0,
                90.0,
                6.1,
                360.0,
                110.0,
                14,
                160.0,
                (125.0, 115.0, 110.0),
                5.6,
            ),
            okw_king_tiger: tank_fallback(
                "Tiger B 'Königstiger'",
                "88mm KwK 43",
                1280.0,
                360.0,
                150.0,
                4.6,
                720.0,
                220.0,
                18,
                240.0,
                (320.0, 280.0, 220.0),
                8.0,
            ),
            british_engineer: rifle_squad(
                "Royal Engineers",
                "Sten SMG",
                SquadRole::Pioneer,
                4,
                220.0,
                5,
                8.0,
                32.0,
                0.7,
                8,
                3.15,
                3,
                0.7,
                0.0,
                3.0,
            ),
            british_section: rifle_squad(
                "Infantry Section",
                "Lee-Enfield Rifle",
                SquadRole::LineInfantry,
                4,
                270.0,
                7,
                16.0,
                35.0,
                1.2,
                10,
                2.5,
                1,
                0.5,
                0.0,
                3.0,
            ),
            british_vickers: hmg_fallback(
                "Vickers Heavy Machine Gun Team",
                "Vickers .303",
                4,
                260.0,
                6,
                7.0,
                // Milestone 52: retail `vickers_hmg_mp` 0.0081 a round, 0.0734/s; this
                // stand-in fires 37.7 rounds/s.
                0.00195,
                14,
                3.3,
            ),
            british_6pdr: at_gun_fallback(
                "Ordnance QF 6-Pounder Anti-Tank Gun",
                "QF 6-Pounder",
                5.0,
                170.0,
                150.0,
                125.0,
            ),
            british_cromwell: tank_fallback(
                "Cromwell Mk. IV Cruiser Tank",
                "75mm ROQF",
                640.0,
                140.0,
                70.0,
                7.2,
                360.0,
                100.0,
                12,
                160.0,
                (120.0, 100.0, 80.0),
                5.2,
            ),
            british_churchill: tank_fallback(
                "Churchill Mk. VII Infantry Tank",
                "75mm ROQF",
                1040.0,
                320.0,
                160.0,
                4.2,
                440.0,
                145.0,
                15,
                160.0,
                (140.0, 120.0, 100.0),
                6.0,
            ),
            soviet_molotov: SquadAbilitySpec {
                id: "conscript_molotov_cocktail_mp".into(),
                display_name: "Molotov Cocktail".into(),
                cost_mp: 0.0,
                cost_mun: 20.0,
                cost_fuel: 0.0,
                recharge_secs: 30.0,
                range: 20.0,
                icon_name: "Icons_abilities_ability_soviet_molotov_cocktail".into(),
            },
            soviet_at_grenade: SquadAbilitySpec {
                id: "anti_tank_grenade_mp".into(),
                display_name: "RPG-43 AT Grenade".into(),
                cost_mp: 0.0,
                cost_mun: 25.0,
                cost_fuel: 0.0,
                recharge_secs: 30.0,
                range: 22.0,
                icon_name: "Icons_abilities_ability_soviet_rpg_43_anti_tank_grenade".into(),
            },
            soviet_oorah: SquadAbilitySpec {
                id: "conscript_oorah_mp".into(),
                display_name: "Oorah!".into(),
                cost_mp: 0.0,
                cost_mun: 15.0,
                cost_fuel: 0.0,
                recharge_secs: 40.0,
                range: 0.0,
                icon_name: "Icons_abilities_ability_soviet_oorah".into(),
            },
            german_rifle_grenade: SquadAbilitySpec {
                id: "grenadier_rifle_grenade_ability_mp".into(),
                display_name: "Rifle Grenade".into(),
                cost_mp: 0.0,
                cost_mun: 30.0,
                cost_fuel: 0.0,
                recharge_secs: 30.0,
                range: 30.0,
                icon_name: "Icons_abilities_ability_german_rifle_grenade".into(),
            },
            german_panzerfaust: SquadAbilitySpec {
                id: "grenadier_panzerfaust_mp".into(),
                display_name: "Panzerfaust".into(),
                cost_mp: 0.0,
                cost_mun: 25.0,
                cost_fuel: 0.0,
                recharge_secs: 20.0,
                range: 18.0,
                icon_name: "Icons_abilities_ability_german_panzerfaust".into(),
            },
            smoke_grenade: SquadAbilitySpec {
                id: "smoke_grenade".into(),
                display_name: "Smoke Grenade".into(),
                cost_mp: 0.0,
                cost_mun: 15.0,
                cost_fuel: 0.0,
                recharge_secs: 25.0,
                range: 25.0,
                icon_name: "Icons_abilities_ability_soviet_smoke_grenade".into(),
            },
            commanders,
            commander_abilities,
            ucs_loaded: 0,
            rgds_loaded: 0,
            manpower_income_mult: 1.0,
            fuel_income_mult: 1.0,
            munitions_income_mult: 1.0,
            popcap_override: None,
            vp_start_override: None,
            damage_mult: 1.0,
            extended_roster: build_extended_roster(),
            doctrine_abilities: HashMap::new(),
            doctrine_units: HashMap::new(),
            roster_units: HashMap::new(),
            dismount_squads: HashMap::new(),
            squad_kits: crate::squad_kits::offline_squad_kits(),
            retail_constructions: crate::construction::retail_constructions::offline_retail_constructions(),
            ui_texts: Default::default(),
            build_markers: crate::construction::construction_markers::offline_build_markers(),
            vehicle_hulls: crate::construction::construction_markers::offline_vehicle_hulls(),
            live_slot_weapons: None,
            slot_item_weapons: Default::default(),
            live_squads: Default::default(),
            retail_barrages: crate::indirect::indirect_fire::offline_book().offmap_strikes(),
            retail_kit_barrages: crate::indirect::indirect_fire::offline_book().offmap_calls(),
            retail_projectile_arcs: Default::default(),
            indirect: crate::indirect::indirect_fire::offline_book(),
            thrown_weapons: Default::default(),
            live_t70: None,
            mods: Default::default(),
        };
        apply_authentic_motion(&mut db);
        db.assign_retail_squads();
        db.apply_roster_prices();
        db.build_doctrine_fallbacks();
        db.build_roster_units();
        db.apply_retail_pop_and_build_times();
        for bp in db.blueprints_mut() {
            crate::combat::situational_modifiers::apply_retail_range(bp);
        }
        db.dismount_squads = build_dismount_squads(&db);
        for bp in db.dismount_squads.values_mut() {
            crate::combat::situational_modifiers::apply_retail_range(bp);
        }
        db
    }

    /// Apply a merged [`poz2_vfs::ModTuningPatch`] (from native `tuning.json` mods) deterministically
    /// onto this `ArmyStatsDb`. Returns the number of unit override entries matched.
    pub fn apply_tuning_patch(&mut self, patch: &poz2_vfs::ModTuningPatch) -> usize {
        if let Some(m) = patch.manpower_income_mult
            && m.is_finite()
            && m > 0.0
        {
            self.manpower_income_mult = m as f32;
        }
        if let Some(m) = patch.fuel_income_mult
            && m.is_finite()
            && m > 0.0
        {
            self.fuel_income_mult = m as f32;
        }
        if let Some(m) = patch.munitions_income_mult
            && m.is_finite()
            && m > 0.0
        {
            self.munitions_income_mult = m as f32;
        }
        if let Some(v) = patch.popcap_override
            && v.is_finite()
            && v >= 10.0
        {
            self.popcap_override = Some(v.round().clamp(10.0, 2000.0) as u32);
        }
        if let Some(v) = patch.vp_start_override
            && v.is_finite()
            && v >= 10.0
        {
            self.vp_start_override = Some(v.round().clamp(10.0, 100_000.0) as u32);
        }
        if let Some(m) = patch.damage_mult
            && m.is_finite()
            && m > 0.0
        {
            let scale = m as f32;
            self.damage_mult *= scale;
            for bp in self.all_unit_blueprints_mut() {
                bp.weapon.damage *= scale;
            }
        }

        let mut matched = 0usize;
        for (raw_key, ov) in &patch.units {
            let key = raw_key.trim().to_ascii_lowercase().replace(['-', ' '], "_");
            if let Some(bp) = self.unit_blueprint_by_mod_key_mut(&key) {
                apply_unit_override(bp, ov);
                matched += 1;
            }
        }
        matched
    }

    fn all_unit_blueprints_mut(&mut self) -> [&mut UnitBlueprintStats; 36] {
        [
            &mut self.soviet_engineer,
            &mut self.soviet_conscript,
            &mut self.soviet_maxim,
            &mut self.soviet_t34,
            &mut self.german_pioneer,
            &mut self.german_grenadier,
            &mut self.german_mg42,
            &mut self.german_panzer4,
            &mut self.soviet_zis3,
            &mut self.ostheer_pak40,
            &mut self.soviet_guards,
            &mut self.soviet_shocks,
            &mut self.soviet_hm120,
            &mut self.soviet_t34_85,
            &mut self.soviet_kv8,
            &mut self.soviet_kv1,
            &mut self.soviet_is2,
            &mut self.german_tiger,
            &mut self.aef_rear_echelon,
            &mut self.aef_riflemen,
            &mut self.aef_m2hb,
            &mut self.aef_m1_57mm,
            &mut self.aef_sherman,
            &mut self.aef_pershing,
            &mut self.okw_sturmpioneer,
            &mut self.okw_volksgrenadier,
            &mut self.okw_mg34,
            &mut self.okw_raketenwerfer,
            &mut self.okw_panzer4,
            &mut self.okw_king_tiger,
            &mut self.british_engineer,
            &mut self.british_section,
            &mut self.british_vickers,
            &mut self.british_6pdr,
            &mut self.british_cromwell,
            &mut self.british_churchill,
        ]
    }

    pub(crate) fn unit_blueprint_by_mod_key_mut(&mut self, key: &str) -> Option<&mut UnitBlueprintStats> {
        match key {
            "soviet_engineer" | "combat_engineer" | "combat_engineer_squad" => {
                Some(&mut self.soviet_engineer)
            }
            "soviet_conscript" | "conscript" | "conscripts" | "conscript_squad" => {
                Some(&mut self.soviet_conscript)
            }
            "soviet_maxim" | "maxim" | "m1910_maxim" => Some(&mut self.soviet_maxim),
            "soviet_t34" | "t34" | "t_34" | "t34_76" | "t_34_76" => Some(&mut self.soviet_t34),
            "german_pioneer" | "pioneer" | "pioneers" | "pioneer_squad" => {
                Some(&mut self.german_pioneer)
            }
            "german_grenadier" | "grenadier" | "grenadiers" | "grenadier_squad" => {
                Some(&mut self.german_grenadier)
            }
            "german_mg42" | "mg42" | "mg_42" => Some(&mut self.german_mg42),
            "german_panzer4" | "panzer4" | "panzer_iv" | "pz4" | "ostheer_panzer4" => {
                Some(&mut self.german_panzer4)
            }
            "soviet_zis3" | "zis3" | "zis_3" => Some(&mut self.soviet_zis3),
            "ostheer_pak40" | "german_pak40" | "pak40" | "pak_40" => Some(&mut self.ostheer_pak40),
            "soviet_guards" | "guards" | "guards_rifle" => Some(&mut self.soviet_guards),
            "soviet_shocks" | "shocks" | "shock_troops" => Some(&mut self.soviet_shocks),
            "soviet_hm120" | "hm120" | "hm_120" | "mortar" => Some(&mut self.soviet_hm120),
            "soviet_t34_85" | "t34_85" | "t_34_85" => Some(&mut self.soviet_t34_85),
            "soviet_kv8" | "kv8" | "kv_8" => Some(&mut self.soviet_kv8),
            "soviet_kv1" | "kv1" | "kv_1" => Some(&mut self.soviet_kv1),
            "soviet_is2" | "is2" | "is_2" => Some(&mut self.soviet_is2),
            "german_tiger" | "tiger" | "tiger_i" => Some(&mut self.german_tiger),
            "aef_rear_echelon" | "usf_rear_echelon" | "rear_echelon" => {
                Some(&mut self.aef_rear_echelon)
            }
            "aef_riflemen" | "usf_riflemen" | "riflemen" => Some(&mut self.aef_riflemen),
            "aef_m2hb" | "usf_m2hb" | "m2hb" | "50cal" => Some(&mut self.aef_m2hb),
            "aef_m1_57mm" | "usf_57mm" | "57mm" | "m1_57mm" => Some(&mut self.aef_m1_57mm),
            "aef_sherman" | "usf_sherman" | "sherman" | "m4a3" => Some(&mut self.aef_sherman),
            "aef_pershing" | "usf_pershing" | "pershing" => Some(&mut self.aef_pershing),
            "okw_sturmpioneer" | "sturmpioneer" | "sturmpioneers" => {
                Some(&mut self.okw_sturmpioneer)
            }
            "okw_volksgrenadier" | "volksgrenadier" | "volksgrenadiers" | "volks" => {
                Some(&mut self.okw_volksgrenadier)
            }
            "okw_mg34" | "mg34" | "mg_34" => Some(&mut self.okw_mg34),
            "okw_raketenwerfer" | "raketenwerfer" | "raketen" => Some(&mut self.okw_raketenwerfer),
            "okw_panzer4" | "okw_pz4" | "panzer4_j" => Some(&mut self.okw_panzer4),
            "okw_king_tiger" | "king_tiger" | "tiger_ii" | "konigstiger" => {
                Some(&mut self.okw_king_tiger)
            }
            "british_engineer" | "royal_engineer" | "royal_engineers" => {
                Some(&mut self.british_engineer)
            }
            "british_section" | "infantry_section" | "section" | "tommies" => {
                Some(&mut self.british_section)
            }
            "british_vickers" | "vickers" => Some(&mut self.british_vickers),
            "british_6pdr" | "6pdr" | "6_pounder" => Some(&mut self.british_6pdr),
            "british_cromwell" | "cromwell" => Some(&mut self.british_cromwell),
            "british_churchill" | "churchill" => Some(&mut self.british_churchill),
            _ => None,
        }
    }
}

fn apply_unit_override(bp: &mut UnitBlueprintStats, ov: &poz2_vfs::UnitOverride) {
    if let Some(hp) = ov.hp.filter(|v| v.is_finite() && *v > 0.0) {
        bp.hp_per_model = hp as f32;
    }
    if let Some(speed) = ov.speed.filter(|v| v.is_finite() && *v > 0.0) {
        bp.speed = speed as f32;
    }
    if let Some(mp) = ov.cost_mp.filter(|v| v.is_finite() && *v >= 0.0) {
        bp.cost_mp = mp as f32;
    }
    if let Some(fuel) = ov.cost_fuel.filter(|v| v.is_finite() && *v >= 0.0) {
        bp.cost_fuel = fuel as f32;
    }
    if let Some(pop) = ov.popcap.filter(|v| v.is_finite() && *v >= 0.0) {
        bp.popcap = pop.round().clamp(0.0, 200.0) as u32;
    }
    if let Some(dmg) = ov.damage.filter(|v| v.is_finite() && *v >= 0.0) {
        bp.weapon.damage = dmg as f32;
    }
    if let Some(range) = ov.range.filter(|v| v.is_finite() && *v > 0.0) {
        let new_far = range as f32;
        if bp.weapon.range_far > 0.01 {
            let ratio = new_far / bp.weapon.range_far;
            bp.weapon.range_near *= ratio;
            bp.weapon.range_mid *= ratio;
            bp.weapon.range_far_band *= ratio;
        } else {
            bp.weapon.range_near = new_far * 0.25;
            bp.weapon.range_mid = new_far * 0.6;
        }
        bp.weapon.range_far = new_far;
    }
    if let Some(acc) = ov.accuracy.filter(|v| v.is_finite() && *v > 0.0) {
        let target_acc = acc as f32;
        if bp.weapon.acc_mid > 0.001 {
            let ratio = target_acc / bp.weapon.acc_mid;
            bp.weapon.acc_near *= ratio;
            bp.weapon.acc_mid = target_acc;
            bp.weapon.acc_far *= ratio;
        } else {
            bp.weapon.acc_near = target_acc;
            bp.weapon.acc_mid = target_acc;
            bp.weapon.acc_far = target_acc;
        }
    }
    if let Some(pen) = ov.penetration.filter(|v| v.is_finite() && *v >= 0.0) {
        let target_pen = pen as f32;
        if bp.weapon.pen_mid > 0.001 {
            let ratio = target_pen / bp.weapon.pen_mid;
            bp.weapon.pen_near *= ratio;
            bp.weapon.pen_mid = target_pen;
            bp.weapon.pen_far *= ratio;
        } else {
            bp.weapon.pen_near = target_pen;
            bp.weapon.pen_mid = target_pen;
            bp.weapon.pen_far = target_pen;
        }
    }
    if let Some(cd) = ov.cooldown.filter(|v| v.is_finite() && *v > 0.0) {
        bp.weapon.cooldown_secs = cd as f32;
    }
    if let Some(af) = ov.armor_front.filter(|v| v.is_finite() && *v >= 0.0) {
        bp.armor_front = af as f32;
    }
    if let Some(ar) = ov.armor_rear.filter(|v| v.is_finite() && *v >= 0.0) {
        bp.armor_rear = ar as f32;
    }
    if let Some(sight) = ov.sight.filter(|v| v.is_finite() && *v > 0.0) {
        bp.vision_radius = sight as f32;
    }
}

/// Authentic CoH2 hull motion used when `moving_ext` omits a field or stores a zero.
fn authentic_motion(display_name: &str, role: SquadRole) -> (f32, f32, f32) {
    // M56 BUG-117: an anti-tank gun rolls on its carriage (Pak 40 / 6-pounder `moving_ext`
    // 3.0 / 4.0 / 75 deg/s; the Raketenwerfer 2.5 / 3.5), not on the crew's 10 / 14 / 870.
    if role == SquadRole::AtGun {
        let n = display_name.to_ascii_lowercase();
        return if n.contains("raketenwerfer") {
            (2.5, 3.5, 75.0)
        } else {
            (3.0, 4.0, 75.0)
        };
    }
    if !role.is_vehicle() {
        return (10.0, 14.0, 870.0);
    }
    let n = display_name.to_ascii_lowercase();
    if role == SquadRole::ScoutVehicle
        || role == SquadRole::Halftrack
        || role == SquadRole::RocketArtillery
    {
        (3.4, 6.2, 52.0)
    } else if n.contains("panzer iv") {
        (2.1, 4.2, 32.0)
    } else if n.contains("t-34") || n.contains("t34") || n.contains("su-76") || n.contains("su-85")
    {
        (2.3, 4.5, 36.0)
    } else if n.contains("sherman")
        || n.contains("cromwell")
        || n.contains("stug")
        || n.contains("panther")
    {
        (2.2, 4.4, 35.0)
    } else if n.contains("is-2")
        || n.contains("tiger")
        || n.contains("pershing")
        || n.contains("churchill")
        || n.contains("kv-1")
        || n.contains("kv-8")
        || n.contains("kv1")
        || n.contains("kv8")
    {
        (1.5, 3.5, 24.0)
    } else {
        (2.2, 4.4, 35.0)
    }
}

/// Retail `moving_ext` values that disagree with the coarse buckets above.
/// `None` leaves the bucket (or the blueprint speed) alone. Sentinels whose retail
/// field is `-1` are not in this table, so engineers stay at 10 / 14 / 870.
#[allow(
    clippy::type_complexity,
    reason = "tuple result, destructured at its few call sites"
)]
fn retail_motion_gap(name: &str) -> Option<(Option<f32>, Option<f32>, Option<f32>, Option<f32>)> {
    let s = Some;
    let n = None;
    // (speed, acceleration, deceleration, rotation deg/s)
    Some(match name {
        "Penal Battalion" => (n, s(5.0), s(8.0), s(150.0)),
        "Pathfinders" => (s(3.0), s(5.0), s(8.0), s(150.0)),
        "Obersoldaten" => (n, n, n, s(150.0)),
        "Commandos" => (n, n, n, s(150.0)),
        "Paratroopers" => (n, s(5.0), s(8.0), s(150.0)),
        "Panzergrenadiers" => (n, n, n, s(150.0)),
        "PM-41 82mm Mortar Team" => (s(3.0), n, n, s(150.0)),
        "M1 81mm Mortar" => (s(3.0), n, n, s(150.0)),
        "GrW 34 81mm Mortar" => (s(3.0), n, n, s(300.0)),
        "leIG 18 Support Gun" => (s(3.0), n, n, s(300.0)),
        "Sniper" => (s(3.0), n, n, s(300.0)),
        "Land Mattress" => (s(3.0), n, n, s(150.0)),
        "M4A3 Calliope" => (s(4.8), s(1.6), s(3.1), s(25.0)),
        "Panzerwerfer 42" => (s(6.8), s(1.9), s(4.2), s(32.0)),
        "BM-13 Katyusha" => (s(6.9), s(1.9), s(4.2), s(34.0)),
        "SU-85 Tank Destroyer" => (s(5.7), s(2.1), s(4.3), s(22.0)),
        "M5 Half-Track" => (s(7.0), s(2.0), s(5.9), s(40.0)),
        "SdKfz 251 Half-Track" => (s(7.2), s(2.1), s(5.3), s(40.0)),
        "M15A1 Half-Track" => (s(6.0), s(4.0), s(5.3), s(40.0)),
        "Jagdpanzer IV" => (s(5.5), s(1.9), s(3.6), s(20.0)),
        "Stuka zu Fuss" => (s(6.0), s(3.75), s(5.3), s(40.0)),
        "M20 Utility Car" => (s(7.8), s(3.5), s(5.4), s(40.0)),
        "Universal Carrier" => (s(5.8), s(5.8), s(5.5), s(60.0)),
        "StuG III Ausf. G" => (s(6.0), s(2.1), s(3.9), s(28.0)),
        "M3A1 Scout Car" => (s(7.3), s(2.0), s(5.0), s(45.0)),
        "Kubelwagen" => (n, s(4.5), s(5.8), s(46.0)),
        "Panther Medium Tank" | "Panther Ausf. G" => (s(6.6), s(2.4), s(4.5), s(30.0)),
        "M36 Jackson" => (s(6.5), s(3.0), s(4.3), s(30.0)),
        "Sherman Firefly" => (s(5.3), s(1.6), s(4.0), s(32.0)),
        "M10 Wolverine" => (s(7.0), s(3.2), n, s(32.0)),
        "AEC Armored Car" => (s(7.2), s(3.0), s(5.8), n),
        "SdKfz 222 Scout Car" => (s(7.2), s(3.0), s(5.3), s(50.0)),
        "SU-76M Assault Gun" => (s(6.3), n, s(4.4), s(34.0)),
        _ => return None,
    })
}

fn apply_authentic_motion(db: &mut ArmyStatsDb) {
    let mut units: Vec<&mut UnitBlueprintStats> = vec![
        &mut db.soviet_engineer,
        &mut db.soviet_conscript,
        &mut db.soviet_maxim,
        &mut db.soviet_t34,
        &mut db.german_pioneer,
        &mut db.german_grenadier,
        &mut db.german_mg42,
        &mut db.german_panzer4,
        &mut db.soviet_zis3,
        &mut db.ostheer_pak40,
        &mut db.soviet_guards,
        &mut db.soviet_shocks,
        &mut db.soviet_hm120,
        &mut db.soviet_t34_85,
        &mut db.soviet_kv8,
        &mut db.soviet_kv1,
        &mut db.soviet_is2,
        &mut db.german_tiger,
        &mut db.aef_rear_echelon,
        &mut db.aef_riflemen,
        &mut db.aef_m2hb,
        &mut db.aef_m1_57mm,
        &mut db.aef_sherman,
        &mut db.aef_pershing,
        &mut db.okw_sturmpioneer,
        &mut db.okw_volksgrenadier,
        &mut db.okw_mg34,
        &mut db.okw_raketenwerfer,
        &mut db.okw_panzer4,
        &mut db.okw_king_tiger,
        &mut db.british_engineer,
        &mut db.british_section,
        &mut db.british_vickers,
        &mut db.british_6pdr,
        &mut db.british_cromwell,
        &mut db.british_churchill,
    ];
    units.extend(db.extended_roster.values_mut());
    for unit in units {
        let (accel, decel, rot) = authentic_motion(&unit.display_name, unit.role);
        unit.acceleration = accel;
        unit.deceleration = decel;
        unit.rotation_rate_deg = rot;
        if let Some((speed, accel, decel, rot)) = retail_motion_gap(&unit.display_name) {
            if let Some(v) = speed {
                unit.speed = v;
            }
            if let Some(v) = accel {
                unit.acceleration = v;
            }
            if let Some(v) = decel {
                unit.deceleration = v;
            }
            if let Some(v) = rot {
                unit.rotation_rate_deg = v;
            }
        }
        if unit.build_time_secs <= 0.1 {
            unit.build_time_secs = match unit.role {
                SquadRole::Pioneer => 18.0,
                SquadRole::LineInfantry => 22.0,
                SquadRole::EliteInfantry => 28.0,
                SquadRole::Sniper => 32.0,
                SquadRole::ScoutVehicle => 26.0,
                SquadRole::MachineGun => 28.0,
                SquadRole::Mortar => 30.0,
                SquadRole::AtGun => 34.0,
                SquadRole::Halftrack => 34.0,
                SquadRole::AssaultGun => 38.0,
                SquadRole::RocketArtillery => 44.0,
                SquadRole::TankDestroyer => 46.0,
                SquadRole::LightTank => {
                    if unit.hp_per_model >= 800.0 {
                        58.0
                    } else {
                        44.0
                    }
                }
            };
        }
        if unit.reinforce_cost_mp <= 0.1 {
            unit.reinforce_cost_mp = if unit.role.is_vehicle() || unit.models <= 1 {
                0.0
            } else {
                (0.5 * unit.cost_mp / unit.models.max(1) as f32)
                    .round()
                    .clamp(18.0, 42.0)
            };
        }
        if unit.reinforce_time_per_model_secs <= 0.1 {
            unit.reinforce_time_per_model_secs = match unit.role {
                SquadRole::Pioneer => 4.5,
                SquadRole::LineInfantry => 5.0,
                SquadRole::EliteInfantry => 5.5,
                SquadRole::MachineGun | SquadRole::Mortar => 5.5,
                SquadRole::AtGun => 6.0,
                SquadRole::Sniper
                | SquadRole::ScoutVehicle
                | SquadRole::Halftrack
                | SquadRole::AssaultGun
                | SquadRole::LightTank
                | SquadRole::TankDestroyer
                | SquadRole::RocketArtillery => 0.0,
            };
        }
    }
}

/// M5 Half-track top speed (m/s). Retail `moving_ext` on the M5 is 7.0.
pub const M5_HALFTRACK_SPEED: f32 = 7.0;
/// Munitions the M17 Quad .50 AA package costs (`m5_halftrack_72k_aa_gun_package_mp` 90 MU).
pub const QUAD_FIFTY_COST_MUN: f32 = 90.0;
/// Seconds the crew needs to fit the Quad .50 package before it can fire (`time_seconds` 30).
pub const QUAD_FIFTY_INSTALL_SECS: f32 = 30.0;

/// Placeholder weapon of the bare M5 Half-track: it carries troops, it does not shoot.
/// Retail `sbps` of the US Forces dismounted crews.
pub const DISMOUNT_SQUAD_PATHS: [(&str, &str); 2] = [
    (
        "vehicle_crew_squad_mp",
        "attrib/sbps/races/aef/soldiers/vehicle_crew_squad/vehicle_crew_squad_mp.rgd",
    ),
    (
        "usf_medic_squad_mp",
        "attrib/sbps/races/aef/soldiers/usf_medic_squad/usf_medic_squad_mp.rgd",
    ),
];

/// BUG-130 (M58): the label of a dismounted crew's weapon. Retail's
/// `medic_m1911_45cal_pistol_mp` carries the internal `weapon_bag/name` "Nagant Revolver"
/// (copied from the Soviet officer's sidearm; the game never shows it), so the ambulance
/// medics read as armed with a Soviet revolver. The stem names the weapon: an M1911. The
/// crew's "M3 Grease Gun (Vehicle Crew)" loses its developer suffix.
pub(crate) fn dismount_weapon_label(weapon_stem: &str, live_name: &str) -> String {
    if weapon_stem.contains("m1911") {
        return "M1911 Pistol".to_string();
    }
    live_name
        .split(" (")
        .next()
        .unwrap_or(live_name)
        .trim()
        .to_string()
}

/// US Forces dismounted crews before the archive patches them. Values are the retail ones:
/// `vehicle_crew_squad_mp` is 4 `vehicle_crew_troop_mp` (80 HP, M3 Grease Gun
/// `m3_grease_gun_vehicle_crew_mp`: 2 damage, 10/18/30 m, accuracy 0.46/0.115/0.058);
/// `usf_medic_squad_mp` is 3 `usf_medic_mp` (80 HP, M1911 pistol
/// `medic_m1911_45cal_pistol_mp`: 5 damage, 10/20/30 m, accuracy 0.6/0.4/0.2).
fn build_dismount_squads(db: &ArmyStatsDb) -> HashMap<String, UnitBlueprintStats> {
    let base = |name: &str, stem: &str, models: u32| {
        let mut bp = db.aef_rear_echelon.clone();
        bp.display_name = name.into();
        bp.help_text = String::new();
        bp.brief_text = String::new();
        bp.role = SquadRole::LineInfantry;
        bp.models = models;
        bp.hp_per_model = 80.0;
        bp.popcap = 0;
        bp.cost_mp = 0.0;
        bp.cost_mun = 0.0;
        bp.cost_fuel = 0.0;
        bp.retail_squad = stem.into();
        bp
    };
    let mut crew = base("Vehicle Crew", "vehicle_crew_squad_mp", 4);
    crew.weapon.name = "M3 Grease Gun".into();
    crew.weapon.damage = 2.0;
    (
        crew.weapon.range_near,
        crew.weapon.range_mid,
        crew.weapon.range_far,
    ) = (10.0, 18.0, 30.0);
    (
        crew.weapon.acc_near,
        crew.weapon.acc_mid,
        crew.weapon.acc_far,
    ) = (0.46, 0.115, 0.058);
    (
        crew.weapon.cd_mult_near,
        crew.weapon.cd_mult_mid,
        crew.weapon.cd_mult_far,
    ) = (0.5, 1.25, 3.0);
    crew.weapon.cooldown_secs = 1.0;
    crew.weapon.reload_secs = 3.15;
    crew.weapon.mag_size = 7;
    crew.weapon.suppression_per_shot = 0.0;
    let mut medic = base("Medics", "usf_medic_squad_mp", 3);
    medic.weapon.name = "M1911 Pistol".into();
    medic.weapon.damage = 5.0;
    (
        medic.weapon.range_near,
        medic.weapon.range_mid,
        medic.weapon.range_far,
    ) = (10.0, 20.0, 30.0);
    (
        medic.weapon.acc_near,
        medic.weapon.acc_mid,
        medic.weapon.acc_far,
    ) = (0.6, 0.4, 0.2);
    medic.weapon.suppression_per_shot = 0.0;
    HashMap::from([
        ("vehicle_crew_squad_mp".to_string(), crew),
        ("usf_medic_squad_mp".to_string(), medic),
    ])
}

/// Milestone 48 (BUG-007): the stock M5 Half-track's `m5_halftrack_m2hb_hmg_mp` on
/// `hardpoint_01`, for the offline tables. Live `m5_halftrack_mp`, `m5_halftrack_usf_mp`
/// and `m5_halftrack_british_mp` all mount it from the factory, crewed by a `Gunner`
/// (`sync_on_create`), with no modifier that disables it; the Quad .50 package
/// (`change_weapon` on hardpoint 1) replaces it. Damage 8, accuracy 0.62 / 0.54 / 0.46,
/// penetration 1.75 / 1.5 / 1.25, range 35 m (near 10 m), fire aim 0.125-0.5 s
/// (x0.5 / 0.75 / 1), bursts of 1.25-2 s at 8 rounds/s (x1.3 / 1.15 / 1 and x1.1 / 1.05 / 1),
/// cooldown 4.4 s and reload 5-6 s (both x0.5 / 0.75 / 1) after 8-9 bursts.
pub fn m5_m2hb_weapon() -> WeaponStats {
    WeaponStats {
        name: "M2 .50 Machine Gun".into(),
        weapon_stem: "m5_halftrack_m2hb_hmg_mp".into(),
        damage: 8.0,
        range_near: 10.0,
        range_mid: 22.5,
        range_far: 35.0,
        acc_near: 0.62,
        acc_mid: 0.54,
        acc_far: 0.46,
        pen_near: 1.75,
        pen_mid: 1.5,
        pen_far: 1.25,
        cooldown_secs: 4.4,
        cd_mult_near: 0.5,
        cd_mult_mid: 0.75,
        cd_mult_far: 1.0,
        mag_size: 10,
        reload_secs: 5.5,
        reload_mult_near: 0.5,
        reload_mult_mid: 0.75,
        reload_mult_far: 1.0,
        aim_time_secs: 0.3125,
        ready_aim_time_secs: 0.125,
        aim_mult_near: 0.5,
        aim_mult_mid: 0.75,
        aim_mult_far: 1.0,
        burst_duration_secs: 1.625,
        burst_rate_of_fire: 8.0,
        rounds_per_burst: 13,
        burst_dur_mult_near: 1.3,
        burst_dur_mult_mid: 1.15,
        burst_dur_mult_far: 1.0,
        burst_rof_mult_near: 1.1,
        burst_rof_mult_mid: 1.05,
        burst_rof_mult_far: 1.0,
        moving_acc_mult: 0.5,
        traverse_deg_per_sec: 25.0,
        scatter_angle_deg: 5.0,
        scatter_distance_max: 15.0,
        scatter_distance_ratio: 0.8,
        scatter_distance_offset: 0.8,
        tracer_speed: 120.0,
        ..Default::default()
    }
}

pub fn m5_unarmed_weapon() -> WeaponStats {
    WeaponStats {
        name: "Unarmed (fit M17 Quad .50)".into(),
        damage: 0.0,
        range_near: 0.0,
        range_mid: 0.0,
        range_far: 0.0,
        ..Default::default()
    }
}

/// Retail handheld weapons that squad weapon upgrades put into soldiers' slots
/// (`upgrade_bag.actions.slot_item_add` -> `slot_item_bag.weapon.weapon`, patch 4.0.24336.0),
/// and the M5 half-track's Quad .50.
pub const RETAIL_SLOT_WEAPON_STEMS: &[&str] = &[
    "conscript_svt_rifle_mp",
    "grenadier_mg42lmg_mp",
    "guard_troop_dp-28_light_machine_gun_mp",
    "tommy_bren_light_machine_gun_mp",
    "riflemen_bar_30_06_light_machine_gun_mp",
    "volksgrenadier_mp44_smg_mp",
    "panzerschreck_54_atw_mp",
    "m9_bazooka_mp",
    "piat_launcher_mp",
    "guard_troop_ptrs_41_mp",
    "riflemen_30cal_lmg_mp",
    "paratrooper_m1919a6_lmg_moving_mp",
    "m9_bazooka_paratrooper_mp",
    "conscipt_ptrs_41_mp",
    // Milestone 63 (BUG-216): upgrades outside the LMG / assault / anti-tank archetypes.
    "fallschirmjager_gewehr_42_mp",
    "grenadier_mp44_smg_mp",
    // Milestone 64 (BUG-217, BUG-218): the Jaeger Light Infantry G43s and the Heavy
    // Engineers' Vickers K.
    "jaeger_g43_rifle_mp",
    "jaeger_panzergren_g43_rifle_mp",
    "infantry_vickers_k_machine_gun_mp",
    // Milestone 69 (BUG-284): the M5 half-track's Quad .50 package.
    "m5_halftrack_quad_50_cal_m2hb_mp",
    // Milestone 72 (BUG-342): guns an upgrade swaps for every soldier's own.
    "partisan_ppsh-41_sub_machine_gun_mp",
    "shock troops_ppsh-41_sub_machine_gun_mp",
    "stormtrooper_mp40_smg_mp",
    "halftrack_flammenwerfer_right_mp",
    "halftrack_flammenwerfer_mp",
    // Milestone 72 (BUG-344): each army's own flamethrower.
    "flamethrower_roks3_mp",
    "pioneer_flamethrower_mp",
    "assault_engineer_flamethrower",
    // Milestone 72 (BUG-348): the KV-8's two guns.
    "kv8_ato-41_flamethrower_mp",
    "kv-8_45mm_mp",
    // The Universal Carrier's Wasp package.
    "universal_carrier_ronson_flamethrower_system_mp",
    // Milestone 72 (BUG-351): the shells and single shots abilities load.
    "sherman_m3_75mm_he_shell_mp",
    "sherman_m3_75mm_mp",
    "sherman_76mm_hvap_gun",
    "sherman_76mm_gun",
    "isu152_ml-20s_152mm_howitzer_gun_mp",
    "isu152_ml-20s_152mm_armor_piercing_mp",
    "53k_45mm_m1937_at_gun_canister_mp",
    "53k_45mm_m1937_at_gun_mp",
    "m10_m5_3inch_ap_gun_mp",
    "m10_m5_3inch_gun_mp",
    "m36_m4_90mm_ap_gun_mp",
    "m36_m4_90mm_gun_mp",
    "jagdtiger_pak_44_128mm_piercing_gun_mp",
    "jagdtiger_pak_44_128mm_gun_mp",
    "m5_stuart_shell_shock_shot_mp",
    "m5a1_stuart_m6_37mm_mp",
    "kv2_m10_152mm_indirect",
    "kv2_m10_152mm",
    "aec_tread_shot_mp",
    "m5_stuart_damage_engine_shot_mp",
    "stug_e_critical_shot_mp",
    "boys_at_rifle_sniper_critical_shot_mp",
    "m26_pershing_90mm_hvap_piercing_shot_mp",
    "isu152_ml-20s_152mm_howitzer_gun_piercing_shot_mp",
    "sdkfz_234_puma_aimed_shot_mp",
    "b4_203_direct_fire_accessory_weapon_mp",
    "churchill_avre_spigot_mortar_mp",
    "churchill_avre_spigot_mortar_vet_3_mp",
    "is2_d25t_122mm_fragmentation_mp",
    "m8_greyhound_m6_37mm_canister_shot_mp",
    "m1a1_carbine_snipe_pathfinder_mp",
    "g43_sniper_incendiary_mp",
    "sherman_firefly_rocket_left_mp",
    // Milestone 72 (BUG-376): the hand weapons of the remaining squad packages, so an
    // offline match hands out the real ones too.
    "assault_grenadier_mp40",
    "conscript_ppsh-41_sub_machine_gun_mp",
    "guard_troop_dp-28_light_machine_gun_moving_mp",
    "jaeger_light_recon_g43",
    "m1a1_carbine_rifleman_spec_mp",
    "obersoldaten_mg34_lmg_moving_no_prone_mp",
    "panzerbusche_39_mp",
    "panzerfusilier_g43",
    "panzerschreck_atw_mp",
    "paratrooper_m1_thompson_mp",
    "penal_ptrs_41_mp",
    "rear_echelon_m17_rifle_grenade_commander_mp",
    "waffen_mp44_infrared",
];

/// Decode one retail weapon file by stem the same way a squad's primary weapon loads.
pub fn decode_retail_weapon(vfs: &Vfs, stem: &str) -> Option<WeaponStats> {
    let suffix = format!("/{stem}.rgd");
    let path = vfs
        .iter()
        .find(|e| e.vfs_path.starts_with("attrib/weapon/") && e.vfs_path.ends_with(&suffix))?
        .vfs_path
        .clone();
    let mut w = WeaponStats::default();
    patch_weapon_from_rgd(vfs, &path, &mut w, false);
    Some(w)
}

/// [`RETAIL_SLOT_WEAPON_STEMS`] as `decode_retail_weapon` reads them from the installed game
/// (`print_retail_slot_weapons`; `retail_slot_weapons_match_the_installed_game` checks it).
const RETAIL_SLOT_WEAPONS_JSON: &str = r#"{"53k_45mm_m1937_at_gun_canister_mp":{"name":"M1937_45mm_AT","damage":60.0,"range_near":8.75,"range_mid":21.875,"range_far":35.0,"acc_near":0.06,"acc_mid":0.05,"acc_far":0.04,"pen_near":3.0,"pen_mid":3.0,"pen_far":3.0,"cooldown_secs":2.625,"mag_size":1,"reload_secs":2.625,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":5.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.1875,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.125,"wind_down_secs":0.5,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.2,"mid_frac":0.4,"far_frac":0.8,"mid_mult":0.75,"far_mult":0.5,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":20.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":0.25,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"53k_45mm_m1937_at_gun_canister_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":6.0,"scatter_distance_max":5.5,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"soviet_45mm_canister_mp","projectile_speed":75.0,"structure":{"aoe_penetration":[3.75,3.375,3.04],"building_damage":[1.0,1.0,1.0],"rows":[]},"aim_time_spread_secs":0.0625,"reload_spread_secs":0.125},"53k_45mm_m1937_at_gun_mp":{"name":"M1937_45mm_AT","damage":80.0,"range_near":15.0,"range_mid":37.5,"range_far":60.0,"acc_near":0.06,"acc_mid":0.05,"acc_far":0.04,"pen_near":140.0,"pen_mid":110.0,"pen_far":90.0,"cooldown_secs":2.625,"mag_size":1,"reload_secs":2.625,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":true,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.1875,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.125,"wind_down_secs":0.5,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":20.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":0.25,"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"53k_45mm_m1937_at_gun_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":3.5,"scatter_distance_max":10.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"soviet_45mm_mp","projectile_speed":75.0,"structure":{"aoe_penetration":[50.0,40.0,30.0],"building_damage":[1.0,1.0,1.0],"rows":[]},"aim_time_spread_secs":0.0625,"reload_spread_secs":0.125},"aec_tread_shot_mp":{"name":"AEC Tread Shot","damage":40.0,"range_near":10.0,"range_mid":30.0,"range_far":50.0,"acc_near":0.06,"acc_mid":0.045,"acc_far":0.035,"pen_near":1000.0,"pen_mid":1000.0,"pen_far":1000.0,"cooldown_secs":2.0,"mag_size":1,"reload_secs":2.0,"rounds_per_burst":1,"moving_acc_mult":0.4166667,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.5,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":2.0,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.375,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":60.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"aec_tread_shot_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":6.0,"scatter_distance_max":6.5,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"british_75mm_shell_mp","projectile_speed":80.0,"structure":{"aoe_penetration":[1000.0,1000.0,1000.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"assault_engineer_flamethrower":{"name":"Pioneer Flamethrower","damage":16.0,"range_near":5.0,"range_mid":12.5,"range_far":20.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":2.5,"pen_mid":2.5,"pen_far":2.5,"cooldown_secs":1.5,"mag_size":7,"reload_secs":2.5,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":2.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.25,"wind_down_secs":0.125,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"burst_rate_of_fire":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":1.25,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":1.0,"damage_multiplier":1.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":1.0,"mid_frac":1.0,"far_frac":1.0,"mid_mult":1.0,"far_mult":1.0,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":45.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.25,0.25,0.25],"weapon_stem":"assault_engineer_flamethrower","attack_ground":true,"penetration_priority":80.0,"scatter_angle_deg":6.0,"scatter_distance_max":6.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"portable_flamethrowers_mp","projectile_speed":200.0,"structure":{"aoe_penetration":[2.5,2.5,2.5],"building_damage":[1.0,1.0,1.0],"rows":[{"unit_type":"commonwealth_emplacements","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"building","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"defence_building","accuracy":1.0,"damage":1.5,"penetration":4.0}]},"cooldown_spread_secs":0.25,"reload_spread_secs":0.5},"assault_grenadier_mp40":{"name":"MP40 Sub Machine Gun Pioneer","damage":4.0,"range_near":10.0,"range_mid":17.0,"range_far":35.0,"acc_near":0.66,"acc_mid":0.375,"acc_far":0.12,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.625,"mag_size":7,"reload_secs":2.8,"rounds_per_burst":17,"moving_acc_mult":0.75,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.375,"aim_mult_mid":1.25,"aim_mult_far":2.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":1.0,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":2.125,"burst_dur_mult_near":0.75,"burst_dur_mult_mid":0.5,"burst_dur_mult_far":0.2,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":0.875,"burst_rof_mult_far":0.75,"moving_burst_mult":0.375,"burst_rate_of_fire":8.0,"ready_aim_time_secs":0.3125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":30.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.5,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"assault_grenadier_mp40","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":10.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.375,"burst_duration_spread_secs":0.375},"b4_203_direct_fire_accessory_weapon_mp":{"name":"203 direct fire","damage":400.0,"range_near":62.5,"range_mid":156.25,"range_far":250.0,"acc_near":11.0,"acc_mid":11.0,"acc_far":11.0,"pen_near":1000.0,"pen_mid":1000.0,"pen_far":1000.0,"cooldown_secs":7.3,"mag_size":1,"reload_secs":7.3,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":10.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.5,"wind_down_secs":4.975,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":1.0,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.2,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.325,"far_mult":0.15,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":25.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[1.0,0.75,0.25],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"b4_203_direct_fire_accessory_weapon_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":5.0,"scatter_distance_ratio":0.09,"scatter_distance_offset":0.5,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"203mm_b-4_projectile_direct_fire_mp","projectile_speed":75.0,"structure":{"aoe_penetration":[170.0,150.0,130.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"boys_at_rifle_sniper_critical_shot_mp":{"name":"Boys AT Rifle - Critical Shot [Sniper]","damage":40.0,"range_near":12.5,"range_mid":31.25,"range_far":50.0,"acc_near":2.0,"acc_mid":2.0,"acc_far":2.0,"pen_near":1000.0,"pen_mid":1000.0,"pen_far":1000.0,"cooldown_secs":2.2,"mag_size":5,"reload_secs":4.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.75,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":1.6,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":1.3125,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.325,"damage_multiplier":1.0,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":15.0,"range_far_band":0.0,"target_suppressed_acc_mult":1.0,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":1.0,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"boys_at_rifle_sniper_critical_shot_mp","snipe_health_frac":1.0,"attack_ground":false,"penetration_priority":140.0,"scatter_angle_deg":7.5,"scatter_distance_max":5.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"aim_time_spread_secs":0.125},"churchill_avre_spigot_mortar_mp":{"name":"290mm Spigot Mortar","damage":440.0,"range_near":15.0,"range_mid":27.5,"range_far":35.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":1000.0,"pen_mid":1000.0,"pen_far":1000.0,"cooldown_secs":2.0,"mag_size":1,"reload_secs":2.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":8.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.5,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.125,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":1.75,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.75,"damage_multiplier":0.75,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":1.0,"mid_mult":0.5,"far_mult":0.1,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":25.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"churchill_avre_spigot_mortar_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":2.0,"scatter_distance_max":1.0,"scatter_distance_ratio":0.5,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"british_avre_290mm_mortar","projectile_speed":30.0,"structure":{"aoe_penetration":[150.0,150.0,150.0],"building_damage":[1.0,1.0,0.0077],"rows":[{"unit_type":"building","accuracy":1.0,"damage":1.45,"penetration":1.0}]}},"churchill_avre_spigot_mortar_vet_3_mp":{"name":"290mm Spigot Mortar - Vet 3","damage":440.0,"range_near":15.0,"range_mid":27.5,"range_far":35.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":1000.0,"pen_mid":1000.0,"pen_far":1000.0,"cooldown_secs":2.0,"mag_size":1,"reload_secs":2.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":8.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.5,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.125,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":1.75,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.75,"damage_multiplier":0.75,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":1.0,"mid_mult":0.5,"far_mult":0.1,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":25.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"churchill_avre_spigot_mortar_vet_3_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":2.0,"scatter_distance_max":1.0,"scatter_distance_ratio":0.5,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"british_avre_290mm_mortar_vet_3","projectile_speed":30.0,"structure":{"aoe_penetration":[150.0,150.0,150.0],"building_damage":[1.0,1.0,0.0077],"rows":[{"unit_type":"building","accuracy":1.0,"damage":1.45,"penetration":1.0}]}},"conscipt_ptrs_41_mp":{"name":"AT Rifle","damage":14.0,"range_near":10.0,"range_mid":25.0,"range_far":40.0,"acc_near":0.15,"acc_mid":0.105,"acc_far":0.06,"pen_near":100.0,"pen_mid":85.0,"pen_far":70.0,"cooldown_secs":2.2,"mag_size":6,"reload_secs":3.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.25,"aim_time_secs":0.75,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":1.6,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.5,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":90.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.428571,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"conscipt_ptrs_41_mp","attack_ground":true,"penetration_priority":140.0,"scatter_angle_deg":7.5,"scatter_distance_max":5.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"ptrs_14.5mm_mp","projectile_speed":75.0,"aim_time_spread_secs":0.25},"conscript_ppsh-41_sub_machine_gun_mp":{"name":"PPSh 41 SMG","damage":4.0,"range_near":10.0,"range_mid":16.0,"range_far":35.0,"acc_near":0.621,"acc_mid":0.43,"acc_far":0.2,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.0,"mag_size":7,"reload_secs":2.35,"rounds_per_burst":8,"moving_acc_mult":0.75,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.5,"aim_mult_mid":1.25,"aim_mult_far":2.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":1.25,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.25,"burst_dur_mult_near":0.875,"burst_dur_mult_mid":0.375,"burst_dur_mult_far":0.125,"burst_rof_mult_near":1.5,"burst_rof_mult_mid":0.83333,"burst_rof_mult_far":0.66667,"moving_burst_mult":0.5,"burst_rate_of_fire":6.0,"ready_aim_time_secs":0.4375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":30.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.5,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"conscript_ppsh-41_sub_machine_gun_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":10.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.45,"tracer_speed":55.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.25,"reload_spread_secs":0.45},"conscript_svt_rifle_mp":{"name":"SVT","damage":10.0,"range_near":6.0,"range_mid":16.0,"range_far":35.0,"acc_near":0.7,"acc_mid":0.65,"acc_far":0.45,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.0,"mag_size":11,"reload_secs":2.75,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":0.75,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.5,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.25,"cd_mult_near":0.25,"cd_mult_mid":0.75,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.5,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"conscript_svt_rifle_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":5.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"reload_spread_secs":0.75},"fallschirmjager_gewehr_42_mp":{"name":"Fg42","damage":8.0,"range_near":8.0,"range_mid":21.0,"range_far":35.0,"acc_near":0.6,"acc_mid":0.54,"acc_far":0.48,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.0,"mag_size":4,"reload_secs":3.6,"rounds_per_burst":7,"moving_acc_mult":0.6,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.5,"aim_mult_mid":1.25,"aim_mult_far":1.5,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":1.25,"cd_mult_far":1.35,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.9375,"burst_dur_mult_near":1.375,"burst_dur_mult_mid":1.25,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":0.5,"burst_rate_of_fire":7.0,"ready_aim_time_secs":0.375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"fallschirmjager_gewehr_42_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":15.0,"scatter_distance_max":8.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.4,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.3125,"reload_spread_secs":0.39999998},"flamethrower_roks3_mp":{"name":"ROKS-3 Flamethrower","damage":16.0,"range_near":5.0,"range_mid":12.5,"range_far":20.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":2.5,"pen_mid":2.5,"pen_far":2.5,"cooldown_secs":1.5,"mag_size":7,"reload_secs":2.5,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":2.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.25,"wind_down_secs":0.125,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"burst_rate_of_fire":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":1.25,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":1.0,"damage_multiplier":1.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":1.0,"mid_frac":1.0,"far_frac":1.0,"mid_mult":1.0,"far_mult":1.0,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":45.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.25,0.25,0.25],"weapon_stem":"flamethrower_roks3_mp","attack_ground":true,"penetration_priority":80.0,"scatter_angle_deg":6.0,"scatter_distance_max":6.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"portable_flamethrowers_mp","projectile_speed":200.0,"structure":{"aoe_penetration":[2.5,2.5,2.5],"building_damage":[1.0,1.0,1.0],"rows":[{"unit_type":"commonwealth_emplacements","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"building","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"defence_building","accuracy":1.0,"damage":1.5,"penetration":4.0}]},"cooldown_spread_secs":0.25,"reload_spread_secs":0.5},"g43_sniper_incendiary_mp":{"name":"G43 sniper incendiary","damage":0.0,"range_near":10.0,"range_mid":30.0,"range_far":50.0,"acc_near":11.0,"acc_mid":11.0,"acc_far":11.0,"pen_near":5.0,"pen_mid":5.0,"pen_far":5.0,"cooldown_secs":3.75,"mag_size":2,"reload_secs":1.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.4,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":1.625,"cd_mult_near":0.75,"cd_mult_mid":1.125,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":2.75,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":60.0,"range_far_band":0.0,"target_suppressed_acc_mult":1.0,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":1.0,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"g43_sniper_incendiary_mp","snipe_health_frac":1.0,"snipe_only":true,"attack_ground":false,"penetration_priority":20.0,"projectile_stem":"g43_7mm_pz_explosive_round_mp","projectile_speed":200.0,"tracer_speed":120.0,"aim_time_spread_secs":0.099999994,"cooldown_spread_secs":0.75},"grenadier_mg42lmg_mp":{"name":"MG42 LMG","damage":4.0,"range_near":8.75,"range_mid":28.0,"range_far":35.0,"acc_near":0.575,"acc_mid":0.449,"acc_far":0.38,"pen_near":1.2,"pen_mid":1.1,"pen_far":1.0,"cooldown_secs":1.75,"mag_size":7,"reload_secs":5.0,"rounds_per_burst":12,"moving_acc_mult":0.75,"moving_cooldown_mult":0.25,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.75,"aim_mult_mid":0.875,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":0.875,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.75,"burst_dur_mult_near":0.75,"burst_dur_mult_mid":1.25,"burst_dur_mult_far":1.5,"burst_rof_mult_near":0.82,"burst_rof_mult_mid":1.125,"burst_rof_mult_far":1.25,"moving_burst_mult":0.5,"burst_rate_of_fire":16.0,"ready_aim_time_secs":0.8125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"grenadier_mg42lmg_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":5.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.25},"grenadier_mp44_smg_mp":{"name":"MP44 Sub Machine Gun","damage":4.0,"range_near":7.0,"range_mid":23.0,"range_far":35.0,"acc_near":0.575,"acc_mid":0.4,"acc_far":0.37,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.625,"mag_size":6,"reload_secs":3.15,"rounds_per_burst":9,"moving_acc_mult":0.75,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.3125,"aim_mult_near":0.125,"aim_mult_mid":1.0,"aim_mult_far":1.5,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.8,"cd_mult_mid":1.0,"cd_mult_far":1.15,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.0,"burst_dur_mult_near":1.5,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":0.43,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":0.375,"burst_rate_of_fire":9.0,"ready_aim_time_secs":0.3125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.5,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"grenadier_mp44_smg_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":10.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.0625,"cooldown_spread_secs":0.125,"reload_spread_secs":0.35000002},"guard_troop_dp-28_light_machine_gun_moving_mp":{"name":"DP-28 Light Machine Gun (Moving Fire)","damage":5.0,"range_near":8.75,"range_mid":28.0,"range_far":35.0,"acc_near":0.56,"acc_mid":0.45,"acc_far":0.39,"pen_near":1.1,"pen_mid":1.05,"pen_far":1.0,"cooldown_secs":1.75,"mag_size":7,"reload_secs":6.0,"rounds_per_burst":6,"moving_acc_mult":0.75,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.75,"aim_mult_mid":0.875,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":0.875,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.75,"burst_dur_mult_near":0.75,"burst_dur_mult_mid":1.25,"burst_dur_mult_far":1.5,"burst_rof_mult_near":0.82,"burst_rof_mult_mid":1.125,"burst_rof_mult_far":1.25,"moving_burst_mult":0.5,"burst_rate_of_fire":8.0,"ready_aim_time_secs":0.8125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"guard_troop_dp-28_light_machine_gun_moving_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":3.0,"scatter_distance_max":8.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.2,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.25,"reload_spread_secs":1.0},"guard_troop_dp-28_light_machine_gun_mp":{"name":"DP-28 Light Machine Gun","damage":5.0,"range_near":8.75,"range_mid":28.0,"range_far":35.0,"acc_near":0.644,"acc_mid":0.518,"acc_far":0.449,"pen_near":1.1,"pen_mid":1.05,"pen_far":1.0,"cooldown_secs":1.75,"mag_size":7,"reload_secs":6.0,"rounds_per_burst":6,"moving_acc_mult":0.75,"moving_cooldown_mult":0.25,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.75,"aim_mult_mid":0.875,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":0.875,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.75,"burst_dur_mult_near":0.75,"burst_dur_mult_mid":1.25,"burst_dur_mult_far":1.5,"burst_rof_mult_near":0.82,"burst_rof_mult_mid":1.125,"burst_rof_mult_far":1.25,"moving_burst_mult":0.5,"burst_rate_of_fire":8.0,"ready_aim_time_secs":0.8125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"guard_troop_dp-28_light_machine_gun_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":3.0,"scatter_distance_max":8.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.2,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.25,"reload_spread_secs":1.0},"guard_troop_ptrs_41_mp":{"name":"AT Rifle","damage":14.0,"range_near":10.0,"range_mid":25.0,"range_far":40.0,"acc_near":0.69,"acc_mid":0.575,"acc_far":0.253,"pen_near":100.0,"pen_mid":85.0,"pen_far":70.0,"cooldown_secs":2.2,"mag_size":6,"reload_secs":3.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.25,"aim_time_secs":0.75,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":1.6,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.5,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":90.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.928571,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"guard_troop_ptrs_41_mp","attack_ground":true,"penetration_priority":140.0,"scatter_angle_deg":7.5,"scatter_distance_max":5.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"ptrs_14.5mm_mp","projectile_speed":75.0,"aim_time_spread_secs":0.25},"halftrack_flammenwerfer_mp":{"name":"Halftrack Flammenwerfer","damage":10.0,"range_near":7.5,"range_mid":18.75,"range_far":30.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":2.5,"pen_mid":2.5,"pen_far":2.5,"cooldown_secs":3.5,"mag_size":1,"reload_secs":3.0,"rounds_per_burst":3,"moving_acc_mult":1.0,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":2.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":1.0,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":3.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"burst_rate_of_fire":1.0,"ready_aim_time_secs":1.0,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":1.0,"mid_frac":1.0,"far_frac":1.0,"mid_mult":1.0,"far_mult":0.5,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":90.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.25,0.25,0.25],"weapon_stem":"halftrack_flammenwerfer_mp","attack_ground":true,"penetration_priority":80.0,"scatter_angle_deg":6.0,"scatter_distance_max":6.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"portable_flamethrowers_mp","projectile_speed":200.0,"structure":{"aoe_penetration":[2.5,2.5,2.5],"building_damage":[1.0,1.0,1.0],"rows":[{"unit_type":"commonwealth_emplacements","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"building","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"defence_building","accuracy":1.0,"damage":1.5,"penetration":4.0}]},"cooldown_spread_secs":0.5},"halftrack_flammenwerfer_right_mp":{"name":"Halftrack Flamethrower Right","damage":10.0,"range_near":7.5,"range_mid":18.75,"range_far":30.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":2.5,"pen_mid":2.5,"pen_far":2.5,"cooldown_secs":3.5,"mag_size":1,"reload_secs":3.0,"rounds_per_burst":3,"moving_acc_mult":1.0,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":2.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":1.0,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":3.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"burst_rate_of_fire":1.0,"ready_aim_time_secs":1.0,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":1.0,"mid_frac":1.0,"far_frac":1.0,"mid_mult":1.0,"far_mult":0.5,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":90.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.25,0.25,0.25],"weapon_stem":"halftrack_flammenwerfer_right_mp","attack_ground":true,"penetration_priority":80.0,"scatter_angle_deg":6.0,"scatter_distance_max":6.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"portable_flamethrowers_mp","projectile_speed":200.0,"structure":{"aoe_penetration":[2.5,2.5,2.5],"building_damage":[1.0,1.0,1.0],"rows":[{"unit_type":"commonwealth_emplacements","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"building","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"defence_building","accuracy":1.0,"damage":1.5,"penetration":4.0}]},"cooldown_spread_secs":0.5},"infantry_vickers_k_machine_gun_mp":{"name":"Vickers K Light Machine Gun (Engineer)","damage":6.0,"range_near":4.0,"range_mid":16.0,"range_far":35.0,"acc_near":0.675,"acc_mid":0.545,"acc_far":0.375,"pen_near":1.1,"pen_mid":1.05,"pen_far":1.0,"cooldown_secs":1.75,"mag_size":8,"reload_secs":5.0,"rounds_per_burst":11,"moving_acc_mult":0.25,"moving_cooldown_mult":0.75,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.75,"aim_mult_mid":0.875,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":1.0,"cd_mult_far":1.2,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.75,"burst_dur_mult_near":1.25,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":0.675,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":0.75,"burst_rate_of_fire":6.0,"ready_aim_time_secs":0.25,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"infantry_vickers_k_machine_gun_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":3.0,"scatter_distance_max":8.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.2,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.25},"is2_d25t_122mm_fragmentation_mp":{"name":"D25t 122mm IS2 gun","damage":120.0,"range_near":10.0,"range_mid":25.0,"range_far":40.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":250.0,"pen_mid":220.0,"pen_far":190.0,"cooldown_secs":6.3999996,"mag_size":1,"reload_secs":6.3999996,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":8.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.5,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":2.75,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.01875,"mid_frac":0.25,"far_frac":1.0,"mid_mult":0.5,"far_mult":0.3,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":19.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"is2_d25t_122mm_fragmentation_mp","attack_ground":true,"penetration_priority":40.0,"scatter_angle_deg":3.0,"scatter_distance_max":5.7,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"d25t_122mm_he_mp","projectile_speed":80.0,"structure":{"aoe_penetration":[80.0,45.0,20.0],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":0.20000005},"isu152_ml-20s_152mm_armor_piercing_mp":{"name":"ML-20 152mm Armor Piercing Round","damage":240.0,"range_near":5.0,"range_mid":37.5,"range_far":70.0,"acc_near":0.055,"acc_mid":0.0425,"acc_far":0.03,"pen_near":260.0,"pen_mid":230.0,"pen_far":200.0,"cooldown_secs":10.0,"mag_size":1,"reload_secs":10.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":1.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.5,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.4,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":12.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"isu152_ml-20s_152mm_armor_piercing_mp","attack_ground":true,"penetration_priority":60.0,"scatter_angle_deg":5.0,"scatter_distance_max":8.7,"scatter_distance_ratio":0.087,"scatter_distance_offset":0.5,"scatter_fow_angle_mult":2.5,"scatter_fow_distance_mult":2.5,"projectile_stem":"isu_152_shell_mp","projectile_speed":100.0,"structure":{"aoe_penetration":[130.0,115.0,100.0],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":1.0},"isu152_ml-20s_152mm_howitzer_gun_mp":{"name":"ML-20 152mm Howitzer Round","damage":240.0,"range_near":5.0,"range_mid":37.5,"range_far":60.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":90.0,"pen_mid":55.0,"pen_far":30.0,"cooldown_secs":10.0,"mag_size":1,"reload_secs":10.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":6.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.1667,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.4,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.041666668,"mid_frac":0.18333334,"far_frac":1.0,"mid_mult":0.25,"far_mult":0.15,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":12.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"isu152_ml-20s_152mm_howitzer_gun_mp","attack_ground":true,"penetration_priority":1.0,"scatter_angle_deg":6.5,"scatter_distance_max":10.0,"scatter_distance_ratio":0.087,"scatter_fow_angle_mult":2.5,"scatter_fow_distance_mult":2.5,"projectile_stem":"isu_152_shell_he_mp","projectile_speed":100.0,"structure":{"aoe_penetration":[67.5,60.75,54.68],"building_damage":[1.0,1.0,0.0077],"rows":[]},"reload_spread_secs":1.0},"isu152_ml-20s_152mm_howitzer_gun_piercing_shot_mp":{"name":"ml-20s 152mm gun main gun","damage":240.0,"range_near":7.0,"range_mid":38.5,"range_far":70.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":1000.0,"pen_mid":1000.0,"pen_far":1000.0,"cooldown_secs":0.0,"mag_size":1,"reload_secs":0.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":6.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.333,"aim_time_secs":1.0,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0125,"wind_down_secs":1.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":3.0,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.041666668,"mid_frac":0.25,"far_frac":1.0,"mid_mult":0.25,"far_mult":0.15,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":12.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"isu152_ml-20s_152mm_howitzer_gun_piercing_shot_mp","attack_ground":true,"penetration_priority":60.0,"scatter_distance_ratio":0.1,"scatter_distance_offset":0.5,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"isu_152_shell_piercing_shot_mp","projectile_speed":75.0,"structure":{"aoe_penetration":[200.0,175.0,150.0],"building_damage":[1.0,1.0,0.0077],"rows":[]}},"jaeger_g43_rifle_mp":{"name":"G43 sniper","damage":16.0,"range_near":6.0,"range_mid":18.0,"range_far":35.0,"acc_near":0.633,"acc_mid":0.483,"acc_far":0.426,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":0.75,"mag_size":9,"reload_secs":2.75,"rounds_per_burst":1,"moving_acc_mult":0.8,"moving_cooldown_mult":0.5,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.25,"aim_mult_mid":1.5,"aim_mult_far":3.5,"wind_up_secs":0.0,"wind_down_secs":0.25,"cd_mult_near":0.25,"cd_mult_mid":0.75,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"jaeger_g43_rifle_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":5.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"reload_spread_secs":0.75},"jaeger_light_recon_g43":{"name":"G43 sniper","damage":16.0,"range_near":8.75,"range_mid":25.0,"range_far":35.0,"acc_near":0.575,"acc_mid":0.92,"acc_far":1.15,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.5999999,"mag_size":9,"reload_secs":2.75,"rounds_per_burst":1,"moving_acc_mult":0.1,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":1.4,"aim_mult_near":1.5,"aim_mult_mid":2.0,"aim_mult_far":2.5,"wind_up_secs":0.0,"wind_down_secs":0.25,"cd_mult_near":1.0,"cd_mult_mid":1.25,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.875,"cover_table":{"heavy":{"accuracy_multiplier":0.9,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.9,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.9,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"jaeger_light_recon_g43","snipe_health_frac":0.75,"attack_ground":false,"penetration_priority":30.0,"scatter_angle_deg":5.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.100000024,"cooldown_spread_secs":0.3,"reload_spread_secs":0.75},"jaeger_panzergren_g43_rifle_mp":{"name":"G43 sniper (Panzer Grenadier)","damage":16.0,"range_near":6.0,"range_mid":18.0,"range_far":35.0,"acc_near":0.78,"acc_mid":0.65,"acc_far":0.61,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":0.75,"mag_size":9,"reload_secs":2.75,"rounds_per_burst":1,"moving_acc_mult":0.8,"moving_cooldown_mult":0.5,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.25,"aim_mult_mid":1.5,"aim_mult_far":2.75,"wind_up_secs":0.0,"wind_down_secs":0.25,"cd_mult_near":0.25,"cd_mult_mid":0.75,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"jaeger_panzergren_g43_rifle_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":5.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"reload_spread_secs":0.75},"jagdtiger_pak_44_128mm_gun_mp":{"name":"12.8cm PaK 44 L/55 Anti-Tank Gun","damage":300.0,"range_near":17.5,"range_mid":32.5,"range_far":70.0,"acc_near":0.06,"acc_mid":0.05,"acc_far":0.035,"pen_near":550.0,"pen_mid":525.0,"pen_far":500.0,"cooldown_secs":8.55,"mag_size":1,"reload_secs":8.55,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":1.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":12.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"jagdtiger_pak_44_128mm_gun_mp","attack_ground":true,"penetration_priority":60.0,"scatter_angle_deg":7.5,"scatter_distance_max":6.8,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.06,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"pak44_128mm_shell_mp","projectile_speed":100.0,"structure":{"aoe_penetration":[275.0,250.0,225.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"jagdtiger_pak_44_128mm_piercing_gun_mp":{"name":"12.8cm PaK 44 L/55 Anti-Tank Gun (APCBC-HE)","damage":300.0,"range_near":17.5,"range_mid":32.5,"range_far":70.0,"acc_near":0.06,"acc_mid":0.05,"acc_far":0.035,"pen_near":550.0,"pen_mid":525.0,"pen_far":500.0,"cooldown_secs":8.55,"mag_size":1,"reload_secs":8.55,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":1.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":12.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"jagdtiger_pak_44_128mm_piercing_gun_mp","attack_ground":true,"penetration_priority":60.0,"scatter_angle_deg":7.5,"scatter_distance_max":6.8,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.06,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"pak44_128mm_piercing_shell_mp","projectile_speed":200.0,"structure":{"aoe_penetration":[275.0,250.0,225.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"kv-8_45mm_mp":{"name":"45mm KV-8","damage":80.0,"range_near":10.0,"range_mid":25.0,"range_far":40.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":140.0,"pen_mid":80.0,"pen_far":60.0,"cooldown_secs":4.75,"mag_size":1,"reload_secs":4.75,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":48.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"kv-8_45mm_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":7.5,"scatter_distance_max":5.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"soviet_45mm_kv8_mp","projectile_speed":75.0,"structure":{"aoe_penetration":[50.0,50.0,50.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"kv2_m10_152mm":{"name":"Kv2 maingun","damage":240.0,"range_near":10.0,"range_mid":25.0,"range_far":40.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":170.0,"pen_mid":150.0,"pen_far":140.0,"cooldown_secs":9.0,"mag_size":1,"reload_secs":9.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":6.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.5,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.4,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.041666668,"mid_frac":0.18333334,"far_frac":1.0,"mid_mult":0.25,"far_mult":0.15,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":19.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"kv2_m10_152mm","attack_ground":true,"penetration_priority":40.0,"scatter_angle_deg":5.0,"scatter_distance_max":7.4,"scatter_distance_ratio":0.185,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"soviet_kv2_direct_fire","projectile_speed":50.0,"structure":{"aoe_penetration":[67.5,60.75,54.68],"building_damage":[1.0,1.0,0.0077],"rows":[]}},"kv2_m10_152mm_indirect":{"name":"Kv2 maingun INDIRECT","damage":240.0,"range_near":17.5,"range_mid":43.75,"range_far":70.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":170.0,"pen_mid":150.0,"pen_far":140.0,"cooldown_secs":11.0,"mag_size":1,"reload_secs":11.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":6.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.5,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.4,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.041666668,"mid_frac":0.18333334,"far_frac":1.0,"mid_mult":0.25,"far_mult":0.15,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":19.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"kv2_m10_152mm_indirect","attack_ground":true,"penetration_priority":40.0,"scatter_angle_deg":7.5,"scatter_distance_max":7.4,"scatter_distance_ratio":1.0,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"soviet_kv2_150mm_indirect","projectile_speed":40.0,"structure":{"aoe_penetration":[67.5,60.75,54.68],"building_damage":[1.0,1.0,0.0077],"rows":[]},"reload_spread_secs":1.0},"kv8_ato-41_flamethrower_mp":{"name":"ATO-41 Flame Thrower","damage":10.0,"range_near":7.5,"range_mid":18.75,"range_far":30.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":2.5,"pen_mid":2.5,"pen_far":2.5,"cooldown_secs":3.0,"mag_size":1,"reload_secs":3.0,"rounds_per_burst":5,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":3.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":1.0,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":5.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"burst_rate_of_fire":1.0,"ready_aim_time_secs":0.75,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":1.0,"damage_multiplier":1.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":1.0,"mid_frac":1.0,"far_frac":1.0,"mid_mult":1.0,"far_mult":1.0,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":48.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.25,0.25,0.25],"weapon_stem":"kv8_ato-41_flamethrower_mp","attack_ground":true,"penetration_priority":80.0,"scatter_angle_deg":6.0,"scatter_distance_max":6.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"vehicle_flamethrowers_mp","projectile_speed":200.0,"structure":{"aoe_penetration":[2.5,2.5,2.5],"building_damage":[1.0,1.0,1.0],"rows":[{"unit_type":"commonwealth_emplacements","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"building","accuracy":1.0,"damage":1.25,"penetration":4.0}]},"burst_duration_spread_secs":1.0},"m10_m5_3inch_ap_gun_mp":{"name":"f34 76mm T-34 Gun","damage":160.0,"range_near":12.5,"range_mid":31.25,"range_far":50.0,"acc_near":0.06,"acc_mid":0.05,"acc_far":0.04,"pen_near":250.0,"pen_mid":225.0,"pen_far":200.0,"cooldown_secs":4.25,"mag_size":1,"reload_secs":4.25,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.2,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.6,"wind_down_secs":0.75,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":36.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m10_m5_3inch_ap_gun_mp","attack_ground":true,"penetration_priority":60.0,"scatter_angle_deg":7.5,"scatter_distance_max":8.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_m36_m10_ap_round","projectile_speed":150.0,"structure":{"aoe_penetration":[90.0,80.0,70.0],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":0.25},"m10_m5_3inch_gun_mp":{"name":"f34 76mm T-34 Gun","damage":160.0,"range_near":12.5,"range_mid":31.25,"range_far":50.0,"acc_near":0.06,"acc_mid":0.05,"acc_far":0.03,"pen_near":180.0,"pen_mid":160.0,"pen_far":140.0,"cooldown_secs":4.25,"mag_size":1,"reload_secs":4.25,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.2,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.6,"wind_down_secs":0.75,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":36.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m10_m5_3inch_gun_mp","attack_ground":true,"penetration_priority":60.0,"scatter_angle_deg":7.5,"scatter_distance_max":8.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_75mm_tank_shell_mp","projectile_speed":80.0,"structure":{"aoe_penetration":[90.0,80.0,70.0],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":0.25},"m1a1_carbine_rifleman_spec_mp":{"name":"M1-A1 Carbine (Paratrooper)","damage":10.0,"range_near":4.0,"range_mid":22.0,"range_far":35.0,"acc_near":0.805,"acc_mid":0.518,"acc_far":0.403,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.25,"mag_size":15,"reload_secs":3.15,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":10.0,"nearby_suppression_mult":0.1,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.5,"aim_mult_near":0.25,"aim_mult_mid":0.75,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.2,"cd_mult_near":0.125,"cd_mult_mid":0.75,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"m1a1_carbine_rifleman_spec_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":7.5,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"reload_spread_secs":0.44999993},"m1a1_carbine_snipe_pathfinder_mp":{"name":"Sniper M1-A1 Carbine (Pathfinder)","damage":10.0,"range_near":4.0,"range_mid":22.0,"range_far":35.0,"acc_near":0.7,"acc_mid":0.45,"acc_far":0.35,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.25,"mag_size":15,"reload_secs":3.15,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":10.0,"nearby_suppression_mult":0.1,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.5,"aim_mult_near":0.25,"aim_mult_mid":0.75,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.2,"cd_mult_near":0.125,"cd_mult_mid":0.75,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"m1a1_carbine_snipe_pathfinder_mp","snipe_health_frac":1.0,"attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":7.5,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"reload_spread_secs":0.44999993},"m26_pershing_90mm_hvap_piercing_shot_mp":{"name":"M26 Pershing Heavy Tank HVAP Gun","damage":240.0,"range_near":7.0,"range_mid":38.5,"range_far":70.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":1000.0,"pen_mid":1000.0,"pen_far":1000.0,"cooldown_secs":6.1,"mag_size":1,"reload_secs":6.1,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":6.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.333,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":1.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":2.5,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.20833333,"mid_frac":0.45833334,"far_frac":0.75,"mid_mult":0.25,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":35.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m26_pershing_90mm_hvap_piercing_shot_mp","attack_ground":true,"penetration_priority":60.0,"scatter_distance_ratio":0.1,"scatter_distance_offset":0.5,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_m26_90mm_m82_apc_round","projectile_speed":100.0,"structure":{"aoe_penetration":[200.0,175.0,150.0],"building_damage":[1.0,1.0,0.0077],"rows":[]}},"m36_m4_90mm_ap_gun_mp":{"name":"M36 Tank Destroyer Main Gun","damage":200.0,"range_near":15.0,"range_mid":30.0,"range_far":60.0,"acc_near":0.06,"acc_mid":0.05,"acc_far":0.04,"pen_near":300.0,"pen_mid":280.0,"pen_far":250.0,"cooldown_secs":5.5,"mag_size":1,"reload_secs":5.5,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.2,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.44,"wind_down_secs":1.1,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":35.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m36_m4_90mm_ap_gun_mp","attack_ground":true,"penetration_priority":60.0,"scatter_angle_deg":5.0,"scatter_distance_max":8.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_m36_m10_ap_round","projectile_speed":150.0,"structure":{"aoe_penetration":[92.5,85.0,77.5],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":0.3000002},"m36_m4_90mm_gun_mp":{"name":"M36 Tank Destroyer Main Gun","damage":160.0,"range_near":15.0,"range_mid":30.0,"range_far":60.0,"acc_near":0.05,"acc_mid":0.045,"acc_far":0.035,"pen_near":260.0,"pen_mid":240.0,"pen_far":220.0,"cooldown_secs":4.675,"mag_size":1,"reload_secs":4.675,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.2,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.5,"wind_down_secs":1.125,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":35.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m36_m4_90mm_gun_mp","attack_ground":true,"penetration_priority":60.0,"scatter_angle_deg":5.0,"scatter_distance_max":8.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_m36_90mm","projectile_speed":100.0,"structure":{"aoe_penetration":[92.5,85.0,77.5],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":0.29999995},"m5_halftrack_quad_50_cal_m2hb_mp":{"name":"Quad 50 cal ","damage":12.0,"range_near":10.0,"range_mid":27.5,"range_far":45.0,"acc_near":0.34,"acc_mid":0.28,"acc_far":0.125,"pen_near":1.75,"pen_mid":1.5,"pen_far":1.25,"cooldown_secs":2.5,"mag_size":13,"reload_secs":4.0,"rounds_per_burst":35,"moving_acc_mult":0.25,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.009000001,"nearby_suppression_radius":13.0,"nearby_suppression_mult":0.8,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.5625,"aim_mult_near":0.5,"aim_mult_mid":0.75,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":0.75,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.75,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.125,"burst_dur_mult_far":1.25,"burst_rof_mult_near":1.15,"burst_rof_mult_mid":1.12,"burst_rof_mult_far":1.0,"moving_burst_mult":0.75,"burst_rate_of_fire":20.0,"ready_aim_time_secs":0.3125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"m5_halftrack_quad_50_cal_m2hb_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":15.0,"scatter_distance_max":6.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.4375,"burst_duration_spread_secs":0.25},"m5_stuart_damage_engine_shot_mp":{"name":"Canister Shot 37mm Cannon (M8 Greyhound)","damage":40.0,"range_near":10.0,"range_mid":25.0,"range_far":40.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":0.0,"pen_mid":0.0,"pen_far":0.0,"cooldown_secs":2.15,"mag_size":1,"reload_secs":2.15,"rounds_per_burst":1,"moving_acc_mult":1.0,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":1.75,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":1.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":1.5,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25142857,"mid_frac":0.5,"far_frac":0.7485714,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":100.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m5_stuart_damage_engine_shot_mp","attack_ground":true,"penetration_priority":1.0,"scatter_angle_deg":2.0,"scatter_distance_max":1.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"soviet_45mm_t70_mp","projectile_speed":75.0,"structure":{"aoe_penetration":[3.75,3.38,3.04],"building_damage":[1.0,1.0,1.0],"rows":[]}},"m5_stuart_shell_shock_shot_mp":{"name":"Shell Shock Weapon (M5 Stuart)","damage":40.0,"range_near":8.0,"range_mid":15.0,"range_far":40.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":60.0,"pen_mid":45.0,"pen_far":40.0,"cooldown_secs":1.75,"mag_size":1,"reload_secs":1.75,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":1.75,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.875,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25142857,"mid_frac":0.5,"far_frac":0.7485714,"mid_mult":0.35,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":52.0,"range_far_band":30.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m5_stuart_shell_shock_shot_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":5.0,"scatter_distance_max":4.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.15,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"soviet_45mm_t70_mp","projectile_speed":75.0,"structure":{"aoe_penetration":[30.0,22.5,20.0],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":0.25},"m5a1_stuart_m6_37mm_mp":{"name":"37mm (Stuart)","damage":80.0,"range_near":8.0,"range_mid":15.0,"range_far":40.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":75.0,"pen_mid":60.0,"pen_far":55.0,"cooldown_secs":3.65,"mag_size":1,"reload_secs":3.65,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":1.75,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25142857,"mid_frac":0.5,"far_frac":0.7485714,"mid_mult":0.35,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":52.0,"range_far_band":30.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":0.75,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m5a1_stuart_m6_37mm_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":5.0,"scatter_distance_max":4.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.15,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"soviet_45mm_t70_mp","projectile_speed":75.0,"structure":{"aoe_penetration":[30.0,22.5,20.0],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":0.75},"m8_greyhound_m6_37mm_canister_shot_mp":{"name":"Canister Shot 37mm Cannon (M8 Greyhound)","damage":80.0,"range_near":10.0,"range_mid":25.0,"range_far":40.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":5.0,"pen_mid":5.0,"pen_far":5.0,"cooldown_secs":2.15,"mag_size":1,"reload_secs":2.15,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":5.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":1.0,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":1.0,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.2,"mid_frac":0.5,"far_frac":0.8,"mid_mult":0.2777778,"far_mult":0.16666667,"max_members":-1,"near_mult":0.9},"traverse_deg_per_sec":100.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m8_greyhound_m6_37mm_canister_shot_mp","attack_ground":true,"penetration_priority":15.0,"scatter_angle_deg":2.0,"scatter_distance_max":1.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_greyhound_canistershot_mp","projectile_speed":50.0,"structure":{"aoe_penetration":[3.75,3.375,3.04],"building_damage":[1.0,1.0,1.0],"rows":[]}},"m9_bazooka_mp":{"name":"M9 Bazooka Anti Tank Weapon","damage":26.0,"range_near":8.75,"range_mid":21.875,"range_far":35.0,"acc_near":0.063,"acc_mid":0.048,"acc_far":0.034,"pen_near":130.0,"pen_mid":120.0,"pen_far":110.0,"cooldown_secs":5.75,"mag_size":1,"reload_secs":5.75,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.25,"aim_time_secs":0.625,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.625,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":0.5,"infantry_dmg_mult":0.75,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m9_bazooka_mp","attack_ground":true,"penetration_priority":140.0,"scatter_angle_deg":18.0,"scatter_distance_max":14.0,"scatter_distance_ratio":0.55,"scatter_distance_offset":0.6,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_m9_bazooka_rocket","projectile_speed":50.0,"structure":{"aoe_penetration":[65.0,60.0,55.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"m9_bazooka_paratrooper_mp":{"name":"M9 Bazooka Anti Tank Weapon","damage":34.0,"range_near":8.75,"range_mid":21.875,"range_far":35.0,"acc_near":0.063,"acc_mid":0.048,"acc_far":0.034,"pen_near":160.0,"pen_mid":150.0,"pen_far":140.0,"cooldown_secs":5.75,"mag_size":1,"reload_secs":5.75,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.25,"aim_time_secs":0.625,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.625,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":0.5,"infantry_dmg_mult":0.75,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"m9_bazooka_paratrooper_mp","attack_ground":true,"penetration_priority":140.0,"scatter_angle_deg":18.0,"scatter_distance_max":14.0,"scatter_distance_ratio":0.55,"scatter_distance_offset":0.6,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_m9_bazooka_rocket","projectile_speed":50.0,"structure":{"aoe_penetration":[65.0,60.0,55.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"obersoldaten_mg34_lmg_moving_no_prone_mp":{"name":"MG34 LMG [Obersoldaten] (No Prone)","damage":6.0,"range_near":8.75,"range_mid":28.0,"range_far":35.0,"acc_near":0.587,"acc_mid":0.46,"acc_far":0.391,"pen_near":1.2,"pen_mid":1.1,"pen_far":1.0,"cooldown_secs":1.75,"mag_size":7,"reload_secs":4.45,"rounds_per_burst":12,"moving_acc_mult":0.75,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.75,"aim_mult_mid":0.875,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":0.875,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.75,"burst_dur_mult_near":0.75,"burst_dur_mult_mid":1.25,"burst_dur_mult_far":1.5,"burst_rof_mult_near":0.82,"burst_rof_mult_mid":1.125,"burst_rof_mult_far":1.25,"moving_burst_mult":0.5,"burst_rate_of_fire":16.0,"ready_aim_time_secs":0.5625,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"obersoldaten_mg34_lmg_moving_no_prone_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":5.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.25,"reload_spread_secs":0.7499999},"panzerbusche_39_mp":{"name":"AT Rifle","damage":60.0,"range_near":10.0,"range_mid":25.0,"range_far":40.0,"acc_near":0.06,"acc_mid":0.045,"acc_far":0.034,"pen_near":115.0,"pen_mid":115.0,"pen_far":115.0,"cooldown_secs":1.25,"mag_size":6,"reload_secs":6.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":1.625,"aim_mult_near":1.0,"aim_mult_mid":1.125,"aim_mult_far":1.25,"wind_up_secs":0.0,"wind_down_secs":1.625,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":2.0,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":90.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"panzerbusche_39_mp","attack_ground":false,"penetration_priority":20.0,"scatter_angle_deg":7.5,"scatter_distance_max":10.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"aim_time_spread_secs":0.375,"cooldown_spread_secs":0.25},"panzerfusilier_g43":{"name":"G43 Panzerfusilier","damage":14.0,"range_near":6.0,"range_mid":18.0,"range_far":35.0,"acc_near":0.633,"acc_mid":0.483,"acc_far":0.426,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":0.75,"mag_size":9,"reload_secs":2.75,"rounds_per_burst":1,"moving_acc_mult":0.8,"moving_cooldown_mult":0.5,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.25,"aim_mult_mid":1.5,"aim_mult_far":3.5,"wind_up_secs":0.0,"wind_down_secs":0.25,"cd_mult_near":0.25,"cd_mult_mid":0.75,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"panzerfusilier_g43","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":5.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"reload_spread_secs":0.75},"panzerschreck_54_atw_mp":{"name":"Panzerschreck Anti Tank Weapon","damage":120.0,"range_near":8.75,"range_mid":17.5,"range_far":35.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":180.0,"pen_mid":170.0,"pen_far":160.0,"cooldown_secs":7.75,"mag_size":1,"reload_secs":7.75,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.25,"aim_time_secs":0.625,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.625,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":0.5,"infantry_dmg_mult":0.25,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"panzerschreck_54_atw_mp","attack_ground":true,"penetration_priority":140.0,"scatter_angle_deg":16.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.6,"scatter_distance_offset":0.55,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"panzerschreck_mp","projectile_speed":30.0,"structure":{"aoe_penetration":[90.0,85.0,80.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"panzerschreck_atw_mp":{"name":"Panzerschreck Anti Tank Weapon","damage":40.0,"range_near":8.75,"range_mid":17.5,"range_far":35.0,"acc_near":0.069,"acc_mid":0.052,"acc_far":0.028,"pen_near":180.0,"pen_mid":170.0,"pen_far":160.0,"cooldown_secs":7.75,"mag_size":1,"reload_secs":7.75,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.25,"aim_time_secs":0.625,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.625,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":0.5,"infantry_dmg_mult":0.75,"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"panzerschreck_atw_mp","attack_ground":true,"penetration_priority":140.0,"scatter_angle_deg":16.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.6,"scatter_distance_offset":0.55,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"panzerschreck_mp","projectile_speed":30.0,"structure":{"aoe_penetration":[90.0,85.0,80.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"paratrooper_m1919a6_lmg_moving_mp":{"name":"M1919A6 LMG (Paratrooper)","damage":5.0,"range_near":8.75,"range_mid":28.0,"range_far":35.0,"acc_near":0.61,"acc_mid":0.494,"acc_far":0.437,"pen_near":1.2,"pen_mid":1.1,"pen_far":1.0,"cooldown_secs":1.75,"mag_size":9,"reload_secs":5.5,"rounds_per_burst":11,"moving_acc_mult":0.25,"moving_cooldown_mult":0.5,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":12.0,"nearby_suppression_mult":0.5,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.4375,"aim_mult_near":0.5,"aim_mult_mid":0.75,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":0.875,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.3125,"burst_dur_mult_near":0.75,"burst_dur_mult_mid":1.25,"burst_dur_mult_far":1.5,"burst_rof_mult_near":0.82,"burst_rof_mult_mid":1.125,"burst_rof_mult_far":1.25,"moving_burst_mult":0.5,"burst_rate_of_fire":8.0,"ready_aim_time_secs":0.8125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.75,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"paratrooper_m1919a6_lmg_moving_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":15.0,"scatter_distance_max":8.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.4,"tracer_speed":120.0,"aim_time_spread_secs":0.1875,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.1875,"reload_spread_secs":0.5},"paratrooper_m1_thompson_mp":{"name":"Thompson SMG (Paratrooper)","damage":5.0,"range_near":10.0,"range_mid":19.0,"range_far":35.0,"acc_near":0.575,"acc_mid":0.43,"acc_far":0.2,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.0,"mag_size":7,"reload_secs":2.65,"rounds_per_burst":15,"moving_acc_mult":0.65,"moving_cooldown_mult":0.375,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.3125,"aim_mult_near":0.375,"aim_mult_mid":1.75,"aim_mult_far":2.5,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.625,"cd_mult_mid":0.875,"cd_mult_far":1.375,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.25,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":0.625,"burst_dur_mult_far":0.25,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":0.875,"burst_rof_mult_far":0.625,"moving_burst_mult":0.5,"burst_rate_of_fire":12.0,"ready_aim_time_secs":0.4375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":30.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.75,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"paratrooper_m1_thompson_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":20.0,"scatter_distance_max":5.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.4,"tracer_speed":50.0,"aim_time_spread_secs":0.1875,"cooldown_spread_secs":0.125,"burst_duration_spread_secs":0.25,"reload_spread_secs":0.5500001},"partisan_ppsh-41_sub_machine_gun_mp":{"name":"PPSh 41 SMG","damage":4.0,"range_near":10.0,"range_mid":16.0,"range_far":35.0,"acc_near":0.621,"acc_mid":0.43,"acc_far":0.2,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.0,"mag_size":7,"reload_secs":2.75,"rounds_per_burst":8,"moving_acc_mult":0.7,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.5,"aim_mult_mid":1.25,"aim_mult_far":2.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":1.25,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.25,"burst_dur_mult_near":0.875,"burst_dur_mult_mid":0.375,"burst_dur_mult_far":0.125,"burst_rof_mult_near":1.5,"burst_rof_mult_mid":0.83333,"burst_rof_mult_far":0.66667,"moving_burst_mult":0.5,"burst_rate_of_fire":6.0,"ready_aim_time_secs":0.4375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":30.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.5,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"partisan_ppsh-41_sub_machine_gun_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":10.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.45,"tracer_speed":55.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.25,"reload_spread_secs":0.45000005},"penal_ptrs_41_mp":{"name":"AT Rifle","damage":14.0,"range_near":10.0,"range_mid":25.0,"range_far":40.0,"acc_near":0.3,"acc_mid":0.21,"acc_far":0.16,"pen_near":100.0,"pen_mid":85.0,"pen_far":70.0,"cooldown_secs":2.2,"mag_size":6,"reload_secs":3.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.25,"aim_time_secs":0.75,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":1.6,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.5,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":90.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.428571,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"penal_ptrs_41_mp","attack_ground":true,"penetration_priority":140.0,"scatter_angle_deg":7.5,"scatter_distance_max":5.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"ptrs_14.5mm_mp","projectile_speed":75.0,"aim_time_spread_secs":0.25},"piat_launcher_mp":{"name":"PIAT Launcher","damage":33.0,"range_near":8.75,"range_mid":25.0,"range_far":35.0,"acc_near":0.063,"acc_mid":0.04217,"acc_far":0.028,"pen_near":130.0,"pen_mid":116.0,"pen_far":110.0,"cooldown_secs":5.75,"mag_size":1,"reload_secs":5.75,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.25,"aim_time_secs":0.625,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.625,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.3,"mid_frac":0.4,"far_frac":0.5,"mid_mult":0.3,"far_mult":0.1,"max_members":-1,"near_mult":0.5},"traverse_deg_per_sec":240.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":0.5,"infantry_dmg_mult":0.75,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.25,0.075,0.025],"weapon_stem":"piat_launcher_mp","attack_ground":true,"penetration_priority":140.0,"scatter_angle_deg":10.0,"scatter_distance_max":6.75,"scatter_distance_ratio":0.225,"scatter_distance_offset":0.75,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"british_piat_spigot_mortar_mp","projectile_speed":10.0,"structure":{"aoe_penetration":[130.0,120.0,110.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"pioneer_flamethrower_mp":{"name":"Pioneer Flamethrower","damage":16.0,"range_near":5.0,"range_mid":12.5,"range_far":20.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":2.5,"pen_mid":2.5,"pen_far":2.5,"cooldown_secs":1.5,"mag_size":7,"reload_secs":2.5,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":2.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.25,"wind_down_secs":0.125,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"burst_rate_of_fire":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":1.25,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":1.0,"damage_multiplier":1.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":1.0,"mid_frac":1.0,"far_frac":1.0,"mid_mult":1.0,"far_mult":1.0,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":45.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.25,0.25,0.25],"weapon_stem":"pioneer_flamethrower_mp","attack_ground":true,"penetration_priority":80.0,"scatter_angle_deg":6.0,"scatter_distance_max":6.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"portable_flamethrowers_mp","projectile_speed":200.0,"structure":{"aoe_penetration":[2.5,2.5,2.5],"building_damage":[1.0,1.0,1.0],"rows":[{"unit_type":"commonwealth_emplacements","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"building","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"defence_building","accuracy":1.0,"damage":1.5,"penetration":4.0}]},"cooldown_spread_secs":0.25,"reload_spread_secs":0.5},"rear_echelon_m17_rifle_grenade_commander_mp":{"name":"M17 Rifle Grenade","damage":40.0,"range_near":20.0,"range_mid":25.0,"range_far":35.0,"acc_near":0.0,"acc_mid":0.0,"acc_far":0.0,"pen_near":10.0,"pen_mid":10.0,"pen_far":10.0,"cooldown_secs":5.5,"mag_size":1,"reload_secs":5.5,"rounds_per_burst":1,"moving_acc_mult":1.0,"moving_cooldown_mult":1.0,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":4.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":4.0,"aim_mult_near":0.0,"aim_mult_mid":0.0,"aim_mult_far":0.0,"wind_up_secs":1.5,"wind_down_secs":1.625,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":0.75,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.0,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.125,"mid_frac":0.375,"far_frac":1.0,"mid_mult":0.5,"far_mult":0.3,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":90.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.1,0.1,0.1],"aoe_friendly":[0.25,0.25,0.25],"weapon_stem":"rear_echelon_m17_rifle_grenade_commander_mp","attack_ground":true,"penetration_priority":2.0,"scatter_angle_deg":2.0,"scatter_distance_max":3.0,"scatter_distance_ratio":0.075,"scatter_distance_offset":0.1,"scatter_fow_angle_mult":1.5,"scatter_fow_distance_mult":1.5,"projectile_stem":"aef_m17_rifle_grenade_mp","projectile_speed":15.0,"structure":{"aoe_penetration":[10.0,10.0,10.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"riflemen_30cal_lmg_mp":{"name":"M1919A6 LMG","damage":5.0,"range_near":8.75,"range_mid":28.0,"range_far":35.0,"acc_near":0.656,"acc_mid":0.541,"acc_far":0.483,"pen_near":1.2,"pen_mid":1.1,"pen_far":1.0,"cooldown_secs":1.75,"mag_size":9,"reload_secs":5.5,"rounds_per_burst":9,"moving_acc_mult":0.25,"moving_cooldown_mult":0.5,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":12.0,"nearby_suppression_mult":0.5,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.4375,"aim_mult_near":0.5,"aim_mult_mid":0.75,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":0.875,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.0625,"burst_dur_mult_near":0.75,"burst_dur_mult_mid":1.25,"burst_dur_mult_far":1.5,"burst_rof_mult_near":0.82,"burst_rof_mult_mid":1.125,"burst_rof_mult_far":1.25,"moving_burst_mult":0.5,"burst_rate_of_fire":8.0,"ready_aim_time_secs":0.8125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.75,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"riflemen_30cal_lmg_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":15.0,"scatter_distance_max":8.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.4,"tracer_speed":120.0,"aim_time_spread_secs":0.1875,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.1875,"reload_spread_secs":0.5},"riflemen_bar_30_06_light_machine_gun_mp":{"name":"M1918 Browning Automatic Rifle","damage":8.0,"range_near":5.0,"range_mid":14.0,"range_far":35.0,"acc_near":0.747,"acc_mid":0.575,"acc_far":0.403,"pen_near":1.2,"pen_mid":1.1,"pen_far":1.0,"cooldown_secs":0.8125,"mag_size":6,"reload_secs":3.3,"rounds_per_burst":3,"moving_acc_mult":0.7,"moving_cooldown_mult":0.1,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":2.0,"nearby_suppression_mult":0.25,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.25,"aim_mult_near":0.75,"aim_mult_mid":1.0,"aim_mult_far":1.25,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.5,"cd_mult_mid":1.0,"cd_mult_far":1.25,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.5,"burst_dur_mult_near":1.375,"burst_dur_mult_mid":1.25,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":0.5,"burst_rate_of_fire":6.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.75,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"riflemen_bar_30_06_light_machine_gun_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":15.0,"scatter_distance_max":8.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.4,"tracer_speed":55.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.1875,"burst_duration_spread_secs":0.125},"sdkfz_234_puma_aimed_shot_mp":{"name":"Puma - Aimed Shot (Tank Sniper)","damage":120.0,"range_near":25.0,"range_mid":40.0,"range_far":80.0,"acc_near":2.0,"acc_mid":2.0,"acc_far":2.0,"pen_near":200.0,"pen_mid":160.0,"pen_far":120.0,"cooldown_secs":0.0,"mag_size":1,"reload_secs":0.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.5,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":1.0,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":2.0,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.375,"far_frac":0.5,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":40.0,"range_far_band":50.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"sdkfz_234_puma_aimed_shot_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":7.5,"scatter_distance_max":10.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"sdkfz_234_kwk39_5cm_shell_mp","projectile_speed":80.0,"structure":{"aoe_penetration":[80.0,60.0,40.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"sherman_76mm_gun":{"name":"sherman 76mm","damage":160.0,"range_near":10.0,"range_mid":20.0,"range_far":40.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":140.0,"pen_mid":130.0,"pen_far":120.0,"cooldown_secs":5.05,"mag_size":1,"reload_secs":5.05,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":2.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.35,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":35.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"sherman_76mm_gun","attack_ground":true,"penetration_priority":40.0,"scatter_angle_deg":7.5,"scatter_distance_max":5.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_76mm_high_velocity_tank_shell_mp","projectile_speed":85.0,"structure":{"aoe_penetration":[70.0,65.0,60.0],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":0.20000005},"sherman_76mm_hvap_gun":{"name":"sherman 76mm HVAP","damage":160.0,"range_near":10.0,"range_mid":20.0,"range_far":40.0,"acc_near":0.06,"acc_mid":0.0425,"acc_far":0.035,"pen_near":220.0,"pen_mid":180.0,"pen_far":165.0,"cooldown_secs":6.1,"mag_size":1,"reload_secs":6.1,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.25,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.6,"mid_frac":0.8,"far_frac":1.0,"mid_mult":0.6,"far_mult":0.2,"max_members":-1,"near_mult":0.25},"traverse_deg_per_sec":35.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"sherman_76mm_hvap_gun","attack_ground":true,"penetration_priority":40.0,"scatter_angle_deg":7.5,"scatter_distance_max":5.0,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_76mm_high_velocity_tank_shell_mp","projectile_speed":85.0,"structure":{"aoe_penetration":[120.0,105.0,90.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"sherman_firefly_rocket_left_mp":{"name":"60lb Tulip Left","damage":120.0,"range_near":10.0,"range_mid":35.0,"range_far":60.0,"acc_near":0.06,"acc_mid":0.045,"acc_far":0.035,"pen_near":1000.0,"pen_mid":1000.0,"pen_far":1000.0,"cooldown_secs":10.0,"mag_size":1,"reload_secs":10.0,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.2,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":2.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.3333,"aim_time_secs":0.125,"aim_mult_near":0.5,"aim_mult_mid":0.5,"aim_mult_far":0.5,"wind_up_secs":0.375,"wind_down_secs":5.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":1.0,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.125,"mid_frac":0.25,"far_frac":0.5,"mid_mult":1.0,"far_mult":1.0,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":18.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":0.33,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"sherman_firefly_rocket_left_mp","attack_ground":true,"penetration_priority":60.0,"scatter_angle_deg":1.0,"scatter_distance_ratio":0.167,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"firefly_tulip_60lb_rocket_left_mp","projectile_speed":1.0,"structure":{"aoe_penetration":[1000.0,1000.0,1000.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"sherman_m3_75mm_he_shell_mp":{"name":"M3 75mm HE Shells","damage":160.0,"range_near":10.0,"range_mid":20.0,"range_far":40.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":25.0,"pen_mid":25.0,"pen_far":25.0,"cooldown_secs":5.8,"mag_size":1,"reload_secs":5.8,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":4.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.35,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.125,"mid_frac":0.3125,"far_frac":0.5625,"mid_mult":0.35,"far_mult":0.1,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":40.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"sherman_m3_75mm_he_shell_mp","attack_ground":true,"penetration_priority":1.0,"scatter_angle_deg":6.0,"scatter_distance_max":5.5,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_75mm_tank_shell_mp","projectile_speed":80.0,"structure":{"aoe_penetration":[18.75,16.88,15.19],"building_damage":[1.0023,0.5,0.0077],"rows":[]},"reload_spread_secs":0.20000005},"sherman_m3_75mm_mp":{"name":"M3 75mm Main Gun","damage":160.0,"range_near":10.0,"range_mid":20.0,"range_far":40.0,"acc_near":0.05,"acc_mid":0.0375,"acc_far":0.025,"pen_near":140.0,"pen_mid":120.0,"pen_far":100.0,"cooldown_secs":5.8,"mag_size":1,"reload_secs":5.8,"rounds_per_burst":1,"moving_acc_mult":0.75,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":2.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":0.125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.35,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":40.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"sherman_m3_75mm_mp","attack_ground":true,"penetration_priority":40.0,"scatter_angle_deg":6.0,"scatter_distance_max":6.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"aef_75mm_tank_shell_mp","projectile_speed":80.0,"structure":{"aoe_penetration":[65.0,50.0,35.0],"building_damage":[1.0,1.0,1.0],"rows":[]},"reload_spread_secs":0.20000005},"shock troops_ppsh-41_sub_machine_gun_mp":{"name":"PPSh 41 SMG","damage":4.0,"range_near":10.0,"range_mid":17.0,"range_far":35.0,"acc_near":0.816,"acc_mid":0.35,"acc_far":0.12,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.0,"mag_size":7,"reload_secs":2.35,"rounds_per_burst":8,"moving_acc_mult":0.8,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.5,"aim_mult_mid":0.85,"aim_mult_far":2.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":0.85,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.25,"burst_dur_mult_near":0.875,"burst_dur_mult_mid":0.65,"burst_dur_mult_far":0.125,"burst_rof_mult_near":1.5,"burst_rof_mult_mid":0.83333,"burst_rof_mult_far":0.66667,"moving_burst_mult":0.5,"burst_rate_of_fire":6.0,"ready_aim_time_secs":0.4375,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":30.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.5,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"shock troops_ppsh-41_sub_machine_gun_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":10.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.45,"tracer_speed":200.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.25,"reload_spread_secs":0.45},"stormtrooper_mp40_smg_mp":{"name":"MP40 Sub Machine Gun Stormtrooper","damage":5.0,"range_near":10.0,"range_mid":17.0,"range_far":35.0,"acc_near":0.81,"acc_mid":0.485,"acc_far":0.197,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.5,"mag_size":7,"reload_secs":2.8,"rounds_per_burst":8,"moving_acc_mult":0.85,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.375,"aim_mult_mid":1.25,"aim_mult_far":2.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.15,"cd_mult_mid":0.45,"cd_mult_far":1.5,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":0.65,"burst_dur_mult_far":0.35,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":0.75,"burst_rof_mult_far":0.125,"moving_burst_mult":0.4,"burst_rate_of_fire":8.0,"ready_aim_time_secs":0.3125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":30.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.5,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"stormtrooper_mp40_smg_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":10.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25},"stug_e_critical_shot_mp":{"name":"Stug Target Weak Point","damage":40.0,"range_near":12.5,"range_mid":31.25,"range_far":50.0,"acc_near":1000.0,"acc_mid":1000.0,"acc_far":1000.0,"pen_near":1000.0,"pen_mid":1000.0,"pen_far":1000.0,"cooldown_secs":0.0,"mag_size":1,"reload_secs":0.0,"rounds_per_burst":1,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":1.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":1.0,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":0.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"ready_aim_time_secs":1.5,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.4,"damage_multiplier":0.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.15,"far_mult":0.05,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":15.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_suppression":[0.2,0.15,0.1],"aoe_friendly":[0.5,0.075,0.025],"weapon_stem":"stug_e_critical_shot_mp","attack_ground":true,"penetration_priority":20.0,"scatter_angle_deg":7.5,"scatter_distance_max":6.5,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.25,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"kwk_40_75mm_panzeriv_tank_gun_mp","projectile_speed":75.0,"structure":{"aoe_penetration":[130.0,120.0,110.0],"building_damage":[1.0,1.0,1.0],"rows":[]}},"tommy_bren_light_machine_gun_mp":{"name":"Bren Light Machine Gun (Tommy)","damage":5.0,"range_near":8.75,"range_mid":25.0,"range_far":35.0,"acc_near":0.575,"acc_mid":0.4144,"acc_far":0.391,"pen_near":1.1,"pen_mid":1.05,"pen_far":1.0,"cooldown_secs":1.75,"mag_size":7,"reload_secs":6.5,"rounds_per_burst":11,"moving_acc_mult":0.5,"moving_cooldown_mult":0.125,"disable_moving_firing":true,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.375,"aim_mult_near":0.75,"aim_mult_mid":0.875,"aim_mult_far":1.0,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":0.875,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.75,"burst_dur_mult_near":0.75,"burst_dur_mult_mid":1.25,"burst_dur_mult_far":1.5,"burst_rof_mult_near":0.75,"burst_rof_mult_mid":1.125,"burst_rof_mult_far":1.25,"moving_burst_mult":0.5,"burst_rate_of_fire":6.0,"ready_aim_time_secs":0.6875,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":120.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"tommy_bren_light_machine_gun_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":3.0,"scatter_distance_max":8.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.2,"tracer_speed":120.0,"aim_time_spread_secs":0.125,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.25},"universal_carrier_ronson_flamethrower_system_mp":{"name":"Ronson Flamethrower System (Universal Carrier)","damage":10.0,"range_near":7.5,"range_mid":18.75,"range_far":30.0,"acc_near":1.0,"acc_mid":1.0,"acc_far":1.0,"pen_near":2.5,"pen_mid":2.5,"pen_far":2.5,"cooldown_secs":2.5,"mag_size":7,"reload_secs":4.5,"rounds_per_burst":2,"moving_acc_mult":0.5,"moving_cooldown_mult":1.0,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":2.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.125,"aim_mult_near":1.0,"aim_mult_mid":1.0,"aim_mult_far":1.0,"wind_up_secs":0.25,"wind_down_secs":0.125,"cd_mult_near":1.0,"cd_mult_mid":1.0,"cd_mult_far":1.0,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":2.0,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":1.0,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":1.0,"burst_rate_of_fire":1.0,"ready_aim_time_secs":0.5,"cover_table":{"heavy":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":1.0,"damage_multiplier":1.25,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.0,"damage_multiplier":1.0,"suppression_multiplier":1.5}},"point_blank":false,"aoe":{"near_frac":1.0,"mid_frac":1.0,"far_frac":1.0,"mid_mult":1.0,"far_mult":1.0,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":35.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.5,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.25,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.25,0.25,0.25],"weapon_stem":"universal_carrier_ronson_flamethrower_system_mp","attack_ground":true,"penetration_priority":80.0,"scatter_angle_deg":6.0,"scatter_distance_max":6.2,"scatter_distance_ratio":1.0,"scatter_distance_offset":0.3,"scatter_fow_angle_mult":1.25,"scatter_fow_distance_mult":1.25,"projectile_stem":"churchill_vehicle_flamethrowers_mp","projectile_speed":200.0,"structure":{"aoe_penetration":[2.5,2.5,2.5],"building_damage":[1.0,1.0,1.0],"rows":[{"unit_type":"commonwealth_emplacements","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"building","accuracy":1.0,"damage":1.25,"penetration":4.0},{"unit_type":"defence_building","accuracy":1.0,"damage":1.5,"penetration":4.0}]},"cooldown_spread_secs":0.5,"reload_spread_secs":0.5},"volksgrenadier_mp44_smg_mp":{"name":"MP44 Sub Machine Gun","damage":4.0,"range_near":7.0,"range_mid":23.0,"range_far":35.0,"acc_near":0.55,"acc_mid":0.4,"acc_far":0.37,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":1.625,"mag_size":6,"reload_secs":3.15,"rounds_per_burst":9,"moving_acc_mult":0.75,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.0,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.3125,"aim_mult_near":0.125,"aim_mult_mid":1.0,"aim_mult_far":1.5,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.8,"cd_mult_mid":1.0,"cd_mult_far":1.15,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.0,"burst_dur_mult_near":1.2,"burst_dur_mult_mid":1.0,"burst_dur_mult_far":0.43,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":0.375,"burst_rate_of_fire":9.0,"ready_aim_time_secs":0.3125,"cover_table":{"heavy":{"accuracy_multiplier":0.5,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.5,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.55,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.5,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"volksgrenadier_mp44_smg_mp","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":10.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.0625,"cooldown_spread_secs":0.125,"reload_spread_secs":0.35000002},"waffen_mp44_infrared":{"name":"MP44 Sub Machine Gun","damage":6.0,"range_near":8.0,"range_mid":16.0,"range_far":35.0,"acc_near":0.69,"acc_mid":0.575,"acc_far":0.472,"pen_near":1.0,"pen_mid":1.0,"pen_far":1.0,"cooldown_secs":0.875,"mag_size":6,"reload_secs":3.15,"rounds_per_burst":14,"moving_acc_mult":0.9,"moving_cooldown_mult":0.25,"disable_moving_firing":false,"suppression_per_shot":0.001,"nearby_suppression_radius":0.0,"nearby_suppression_mult":0.0,"aoe_radius":0.0,"is_cannon":false,"is_mortar":false,"deflection_damage_multiplier":0.0,"aim_time_secs":0.3125,"aim_mult_near":0.125,"aim_mult_mid":1.25,"aim_mult_far":1.5,"wind_up_secs":0.0,"wind_down_secs":0.0,"cd_mult_near":0.75,"cd_mult_mid":1.25,"cd_mult_far":1.75,"reload_mult_near":1.0,"reload_mult_mid":1.0,"reload_mult_far":1.0,"burst_duration_secs":1.375,"burst_dur_mult_near":1.0,"burst_dur_mult_mid":0.625,"burst_dur_mult_far":0.25,"burst_rof_mult_near":1.0,"burst_rof_mult_mid":1.0,"burst_rof_mult_far":1.0,"moving_burst_mult":0.5,"burst_rate_of_fire":10.0,"ready_aim_time_secs":0.3125,"cover_table":{"heavy":{"accuracy_multiplier":0.9,"damage_multiplier":0.5,"suppression_multiplier":0.1},"light":{"accuracy_multiplier":0.9,"damage_multiplier":1.0,"suppression_multiplier":0.5},"garrison":{"accuracy_multiplier":0.9,"damage_multiplier":0.5,"suppression_multiplier":0.0},"negative":{"accuracy_multiplier":1.25,"damage_multiplier":1.25,"suppression_multiplier":1.5}},"point_blank":true,"aoe":{"near_frac":0.25,"mid_frac":0.5,"far_frac":0.75,"mid_mult":0.625,"far_mult":0.25,"max_members":-1,"near_mult":1.0},"traverse_deg_per_sec":360.0,"range_far_band":0.0,"target_suppressed_acc_mult":0.75,"target_suppressed_dmg_mult":1.0,"target_pinned_acc_mult":0.5,"target_pinned_dmg_mult":1.0,"infantry_acc_mult":1.0,"infantry_dmg_mult":1.0,"aoe_friendly":[0.0,0.0,0.0],"weapon_stem":"waffen_mp44_infrared","attack_ground":false,"penetration_priority":2.0,"scatter_angle_deg":10.0,"scatter_distance_max":15.0,"scatter_distance_ratio":0.8,"scatter_distance_offset":0.8,"tracer_speed":120.0,"aim_time_spread_secs":0.0625,"cooldown_spread_secs":0.25,"burst_duration_spread_secs":0.375,"reload_spread_secs":0.35000002}}"#;

/// One retail handheld slot weapon by weapon stem (offline table, see
/// [`RETAIL_SLOT_WEAPON_STEMS`]).
pub fn retail_slot_weapon(stem: &str) -> Option<WeaponStats> {
    if let Some(w) = crate::combat::live_slot_weapons::scoped_live_slot_weapon(stem) {
        return Some(w);
    }
    static TABLE: std::sync::OnceLock<HashMap<String, WeaponStats>> = std::sync::OnceLock::new();
    TABLE
        .get_or_init(|| serde_json::from_str(RETAIL_SLOT_WEAPONS_JSON).unwrap_or_default())
        .get(stem)
        .cloned()
}

/// The Quad .50 the M5 half-track's `m5_halftrack_72k_aa_gun_package_mp` fits (the British
/// and US packages fit the same gun): live `m5_halftrack_quad_50_cal_m2hb_mp`. Until
/// Milestone 69 (BUG-284) its numbers were made up: 5 damage at 40 m instead of 12 at 45 m,
/// with twice the suppression a round.
pub fn quad_fifty_weapon() -> WeaponStats {
    retail_slot_weapon("m5_halftrack_quad_50_cal_m2hb_mp").unwrap_or_default()
}

/// Set `bp`'s price to the retail roster's, and its popcap where the truth file's is whole
/// ([`crate::protocol::RetailRosterUnit::truth_popcap_reliable`]).
fn reprice_to_roster(bp: &mut UnitBlueprintStats, unit: &crate::protocol::RetailRosterUnit) {
    bp.cost_mp = unit.manpower;
    bp.cost_mun = unit.munitions;
    bp.cost_fuel = unit.fuel;
    if unit.truth_popcap_reliable() {
        bp.popcap = unit.popcap;
    }
}

/// Offline blueprint of a roster unit with no core or extended row: the closest fielded
/// blueprint, renamed and repriced to the retail roster, with its own gun and hull numbers.
fn roster_fallback(
    db: &ArmyStatsDb,
    unit: &crate::protocol::RetailRosterUnit,
) -> UnitBlueprintStats {
    use SquadRole as R;
    let base_role = match unit.sbps {
        // US officers fight with Garands like Riflemen, not as Paratroopers.
        "lieutenant_squad_mp" | "captain_squad_mp" | "major_squad_mp" => R::LineInfantry,
        _ => unit.role,
    };
    let mut bp = db.get_for_faction(unit.faction, base_role).clone();
    bp.role = unit.role;
    bp.display_name = unit.name.to_string();
    bp.forget_texts();
    bp.retail_squad = unit.sbps.to_string();
    reprice_to_roster(&mut bp, unit);
    bp.build_time_secs = unit.build_secs;
    if unit.models > 0 {
        bp.models = unit.models;
    }
    let gun = |w: &mut WeaponStats,
               name: &str,
               damage: f32,
               range: f32,
               pen: (f32, f32, f32),
               cd: f32| {
        w.name = name.to_string();
        w.damage = damage;
        w.range_far = range;
        w.range_mid = range * 0.65;
        w.range_near = range * 0.3;
        (w.pen_near, w.pen_mid, w.pen_far) = pen;
        w.cooldown_secs = cd;
    };
    match unit.sbps {
        "sws_halftrack_squad_mp" => {
            // `sws_halftrack_mp`: 300 HP, armor 4 / 4.5, unarmed (`dummy_set_up`).
            bp.help_text = "sWS supply half-track: drives out and sets up as a Battlegroup, \
                            Mechanized or Schwerer Panzer Headquarters."
                .into();
            bp.brief_text = "Deploys into an OKW headquarters.".into();
            bp.weapon = m5_unarmed_weapon();
            bp.weapon.name = "Unarmed".into();
            bp.hp_per_model = 300.0;
            bp.armor_front = 4.0;
            bp.armor_rear = 4.5;
            bp.vision_radius = 35.0;
        }
        "ostwind_squad_mp" => {
            bp.help_text = "Flakpanzer IV with a twin 3.7 cm Flak 43: shreds infantry, light \
                            vehicles and aircraft."
                .into();
            bp.brief_text = "Anti-infantry flak tank.".into();
            gun(
                &mut bp.weapon,
                "3.7 cm Flak 43",
                40.0,
                40.0,
                (55.0, 40.0, 35.0),
                0.35,
            );
            // `ostwind_flak_43_37mm_mp`: eight rounds, then a 5 s reload.
            bp.weapon.aim_time_secs = 0.125;
            bp.weapon.mag_size = 8;
            bp.weapon.reload_secs = 5.0;
            bp.weapon.aoe_radius = 2.0;
            bp.hp_per_model = 640.0;
            bp.armor_front = 110.0;
            bp.armor_rear = 55.0;
            bp.target_size = 22.0;
        }
        "brummbar_squad_mp" => {
            bp.help_text = "Sturmpanzer IV assault gun: its 15 cm howitzer levels infantry \
                            and buildings at short range."
                .into();
            bp.brief_text = "Heavy assault gun, anti-infantry and buildings.".into();
            gun(
                &mut bp.weapon,
                "15 cm StuH 43",
                160.0,
                35.0,
                (140.0, 120.0, 100.0),
                8.25,
            );
            (bp.weapon.acc_near, bp.weapon.acc_mid, bp.weapon.acc_far) = (0.05, 0.0375, 0.025);
            bp.weapon.reload_secs = 8.25;
            bp.weapon.aoe_radius = 6.0;
            bp.hp_per_model = 800.0;
            bp.armor_front = 260.0;
            bp.armor_rear = 105.0;
            bp.target_size = 22.0;
            bp.speed = 5.7;
            bp.vision_radius = 35.0;
        }
        "sdkfz_251_17_flak_halftrack_squad_mp" => {
            bp.help_text =
                "SdKfz 251/17 with a 2 cm Flak 38: suppresses and shreds infantry.".into();
            bp.brief_text = "Anti-infantry flak half-track.".into();
            gun(
                &mut bp.weapon,
                "2 cm Flak 38",
                10.0,
                45.0,
                (12.0, 10.0, 8.0),
                0.35,
            );
            bp.weapon.suppression_per_shot = 0.03;
            bp.hp_per_model = 320.0;
            bp.armor_front = 20.0;
            bp.armor_rear = 10.0;
        }
        "sdkfz_251_20_ir_searchlight_halftrack_squad_mp" => {
            bp.help_text = "SdKfz 251/20 with an infrared searchlight: finds camouflaged enemies \
                            and shows what is near on the minimap. Unarmed."
                .into();
            bp.brief_text = "Reconnaissance half-track.".into();
            bp.weapon = m5_unarmed_weapon();
            bp.weapon.name = "Unarmed".into();
            bp.hp_per_model = 320.0;
            bp.armor_front = 11.0;
            bp.armor_rear = 5.5;
            bp.target_size = 20.0;
            bp.speed = 6.0;
            bp.vision_radius = 35.0;
        }
        "brit_medic_squad_mp" => {
            bp.help_text = "Three medics with pistols who heal the infantry around them.".into();
            bp.brief_text = "Heals infantry.".into();
            // `brit_medic_pistol_mp`.
            gun(
                &mut bp.weapon,
                "Medic Pistol",
                5.0,
                35.0,
                (1.0, 1.0, 1.0),
                0.75,
            );
            (bp.weapon.acc_near, bp.weapon.acc_mid, bp.weapon.acc_far) = (0.6, 0.4, 0.2);
            bp.hp_per_model = 80.0;
            bp.vision_radius = 35.0;
        }
        "panzer_ii_luchs_squad_mp" => {
            bp.help_text = "Fast light tank with a 2 cm KwK 38 autocannon. Hunts infantry and \
                            scout vehicles."
                .into();
            bp.brief_text = "Light tank, anti-infantry.".into();
            gun(
                &mut bp.weapon,
                "2 cm KwK 38",
                16.0,
                40.0,
                (20.0, 20.0, 20.0),
                0.4,
            );
            bp.hp_per_model = 400.0;
            bp.armor_front = 55.0;
            bp.armor_rear = 35.0;
            bp.target_size = 18.0;
            bp.speed = 6.7;
        }
        "armored_car_sdkfz_234_squad_mp" => {
            bp.help_text = "SdKfz 234 Puma heavy armored car with a 5 cm KwK 39: fast light \
                            vehicle hunter."
                .into();
            bp.brief_text = "Armored car, anti-light-vehicle.".into();
            gun(
                &mut bp.weapon,
                "5 cm KwK 39",
                120.0,
                50.0,
                (160.0, 120.0, 80.0),
                3.85,
            );
            (bp.weapon.acc_near, bp.weapon.acc_mid, bp.weapon.acc_far) = (0.05, 0.0375, 0.025);
            (bp.weapon.reload_secs, bp.weapon.mag_size) = (3.85, 1);
            bp.weapon.is_cannon = true;
            bp.weapon.point_blank = false;
            bp.hp_per_model = 400.0;
            bp.armor_front = 25.0;
            bp.armor_rear = 12.5;
            bp.target_size = 18.0;
            bp.speed = 7.2;
            bp.vision_radius = 42.0;
        }
        "m5a1_stuart_squad_mp" => {
            bp.help_text = "M5A1 Stuart light tank with a 37mm M6 gun. Fast; hunts light \
                            vehicles and can stun a tank's crew."
                .into();
            bp.brief_text = "Light tank, anti-light-vehicle.".into();
            gun(
                &mut bp.weapon,
                "37mm M6",
                80.0,
                40.0,
                (75.0, 60.0, 55.0),
                3.65,
            );
            bp.weapon.reload_secs = 3.65;
            bp.hp_per_model = 400.0;
            bp.armor_front = 80.0;
            bp.armor_rear = 50.0;
            bp.target_size = 19.0;
            bp.speed = 7.0;
        }
        "m8a1_hmc_squad_mp" => {
            bp.help_text = "M8A1 Howitzer Motor Carriage: a 75mm howitzer on a Stuart hull.".into();
            bp.brief_text = "Light assault gun, anti-infantry.".into();
            gun(
                &mut bp.weapon,
                "75mm M3 Howitzer",
                100.0,
                50.0,
                (40.0, 40.0, 40.0),
                3.575,
            );
            (bp.weapon.acc_near, bp.weapon.acc_mid, bp.weapon.acc_far) = (0.05, 0.0375, 0.025);
            bp.weapon.reload_secs = 3.575;
            bp.weapon.aoe_radius = 4.0;
            bp.hp_per_model = 400.0;
            bp.armor_front = 70.0;
            bp.armor_rear = 50.0;
            bp.target_size = 19.0;
            bp.vision_radius = 35.0;
        }
        "m1_75mm_pack_howitzer_squad_mp" => {
            bp.help_text = "M1 75mm Pack Howitzer: indirect fire support from the Company \
                            Command Post."
                .into();
            gun(
                &mut bp.weapon,
                "75mm M1 Pack Howitzer",
                80.0,
                80.0,
                (40.0, 35.0, 30.0),
                6.0,
            );
            bp.weapon.aoe_radius = 3.5;
            bp.weapon.is_mortar = true;
        }
        "dodge_wc51_ambulance_squad_mp" => {
            bp.help_text = "WC54 ambulance: heals nearby wounded infantry and lets them \
                            reinforce beside it. Unarmed."
                .into();
            bp.brief_text = "Mobile medic and reinforce point.".into();
            bp.weapon = m5_unarmed_weapon();
            bp.weapon.name = "Unarmed".into();
            bp.hp_per_model = 240.0;
            bp.armor_front = 6.0;
            bp.armor_rear = 6.0;
        }
        "lieutenant_squad_mp" => {
            bp.help_text = "Platoon Command Post officer. Leads nearby squads and calls Focus \
                            Fire."
                .into();
            bp.brief_text = "Officer, anti-infantry.".into();
        }
        "captain_squad_mp" => {
            bp.help_text = "Company Command Post officer. Rallies nearby squads with On Me!".into();
            bp.brief_text = "Officer, anti-infantry.".into();
        }
        "major_squad_mp" => {
            bp.help_text = "Battalion Command Post officer. Sets up forward retreat points and \
                            calls recon flights and barrages."
                .into();
            bp.brief_text = "Officer, support.".into();
            gun(
                &mut bp.weapon,
                "M1911 .45 Pistol",
                5.0,
                35.0,
                (1.0, 1.0, 1.0),
                1.2,
            );
        }
        _ => {}
    }
    bp
}

/// Retail squad blueprint an extended-roster row stands for, by the unit its name gives.
pub fn extended_roster_sbps(faction: Faction, role: SquadRole) -> Option<&'static str> {
    use SquadRole as R;
    Some(match (faction, role) {
        (Faction::Soviet, R::EliteInfantry) => "penal_battalion_mp",
        (Faction::Soviet, R::Sniper) => "sniper_team_mp",
        (Faction::Soviet, R::ScoutVehicle) => "m3a1_scout_car_squad_mp",
        (Faction::Soviet, R::Mortar) => "pm-82_41_mortar_squad_mp",
        (Faction::Soviet, R::Halftrack) => "m5_halftrack_squad_mp",
        (Faction::Soviet, R::AssaultGun) => "su-76m_mp",
        (Faction::Soviet, R::TankDestroyer) => "su-85_mp",
        (Faction::Soviet, R::RocketArtillery) => "katyusha_bm-13n_squad_mp",
        (Faction::Wehrmacht, R::EliteInfantry) => "panzer_grenadier_squad_mp",
        (Faction::Wehrmacht, R::Sniper) => "sniper_squad_mp",
        (Faction::Wehrmacht, R::ScoutVehicle) => "scoutcar_sdkfz222_mp",
        (Faction::Wehrmacht, R::Mortar) => "mortar_team_81mm_mp",
        (Faction::Wehrmacht, R::Halftrack) => "sdkfz_251_halftrack_squad_mp",
        (Faction::Wehrmacht, R::AssaultGun) => "stug_iii_squad_mp",
        (Faction::Wehrmacht, R::TankDestroyer) => "panther_squad_mp",
        (Faction::Wehrmacht, R::RocketArtillery) => "panzerwerfer_squad_mp",
        (Faction::UsForces, R::EliteInfantry) => "paratrooper_squad_mp",
        (Faction::UsForces, R::Sniper) => "pathfinder_squad_mp",
        (Faction::UsForces, R::ScoutVehicle) => "m20_utility_car_squad_mp",
        (Faction::UsForces, R::Mortar) => "m1_81mm_mortar_squad_mp",
        (Faction::UsForces, R::Halftrack) => "m15a1_aa_halftrack_squad_mp",
        (Faction::UsForces, R::AssaultGun) => "m10_tank_destroyer_squad_mp",
        (Faction::UsForces, R::TankDestroyer) => "m36_tank_destroyer_squad_mp",
        (Faction::UsForces, R::RocketArtillery) => "t34_calliope_squad_mp",
        (Faction::Okw, R::EliteInfantry) => "obersoldaten_squad_mp",
        (Faction::Okw, R::Sniper) => "jaeger_light_infantry_recon_squad_mp",
        (Faction::Okw, R::ScoutVehicle) => "kubelwagen_squad_mp",
        (Faction::Okw, R::Mortar) => "le_ig_18_inf_support_gun_squad_mp",
        (Faction::Okw, R::Halftrack) => "sdkfz_251_halftrack_squad_mp_2",
        (Faction::Okw, R::AssaultGun) => "jagdpanzer_tank_destroyer_squad_mp",
        (Faction::Okw, R::TankDestroyer) => "panther_ausf_g_squad_mp",
        (Faction::Okw, R::RocketArtillery) => "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
        (Faction::British, R::EliteInfantry) => "commando_squad_mp",
        (Faction::British, R::Sniper) => "sniper_british_squad_mp",
        (Faction::British, R::ScoutVehicle) => "universal_carrier_squad_mp",
        (Faction::British, R::Mortar) => "brit_3_inch_mortar_team_mp",
        (Faction::British, R::Halftrack) => "m5_halftrack_squad_brits_mp",
        (Faction::British, R::AssaultGun) => "aec_armoured_car_squad_mp",
        (Faction::British, R::TankDestroyer) => "sherman_firefly_squad_mp",
        (Faction::British, R::RocketArtillery) => "brit_land_mattress_launcher_squad_mp",
        _ => return None,
    })
}

/// Hull and gun of an assault gun or tank destroyer, for a game without the archive: what
/// its `ebps` and `weapon` files say (`AttribArchive.sga`, patch 4.0.24336.0).
struct ArmorRow {
    sbps: &'static str,
    /// Front and rear armor, target size, metres a second, sight.
    hull: (f32, f32, f32, f32, f32),
    gun: &'static str,
    damage: f32,
    /// Near, middle and far: metres, accuracy per point of target size, penetration.
    range: (f32, f32, f32),
    accuracy: (f32, f32, f32),
    penetration: (f32, f32, f32),
    reload: f32,
    /// Seconds of wind-up before the shot and of wind-down after it.
    wind: (f32, f32),
}

/// These ten shared one hull (140 / 60, or 220 / 80 for the tank destroyers) and the SU-76's
/// or SU-85's gun until the behavioral parity audit; the Jagdpanzer IV met the SU-76 with 40
/// damage and 90 points of front armor too few.
#[rustfmt::skip]
const ARMOR_ROWS: [ArmorRow; 10] = [
    ArmorRow { sbps: "su-76m_mp", hull: (70.0, 35.0, 20.0, 6.3, 35.0), gun: "ZiS-3 76mm Assault Gun", damage: 120.0, range: (15.0, 37.5, 60.0), accuracy: (0.05, 0.04, 0.0375), penetration: (180.0, 170.0, 160.0), reload: 4.15, wind: (0.0, 0.875) },
    ArmorRow { sbps: "su-85_mp", hull: (140.0, 70.0, 18.0, 5.7, 35.0), gun: "D-5S 85mm High-Velocity AT Gun", damage: 160.0, range: (15.0, 37.5, 60.0), accuracy: (0.055, 0.045, 0.04), penetration: (240.0, 230.0, 220.0), reload: 5.4, wind: (0.0, 0.0) },
    ArmorRow { sbps: "stug_iii_squad_mp", hull: (140.0, 70.0, 17.0, 6.0, 35.0), gun: "7.5 cm StuK 40", damage: 160.0, range: (12.5, 31.25, 50.0), accuracy: (0.06, 0.05, 0.04), penetration: (200.0, 185.0, 170.0), reload: 5.0, wind: (0.0, 0.0) },
    ArmorRow { sbps: "panther_squad_mp", hull: (260.0, 90.0, 24.0, 6.6, 35.0), gun: "7.5 cm KwK 42", damage: 160.0, range: (12.5, 25.0, 50.0), accuracy: (0.065, 0.05, 0.04), penetration: (260.0, 240.0, 220.0), reload: 5.4, wind: (0.0, 1.0) },
    ArmorRow { sbps: "m10_tank_destroyer_squad_mp", hull: (120.0, 57.5, 22.0, 7.0, 35.0), gun: "3 inch M7", damage: 160.0, range: (12.5, 31.25, 50.0), accuracy: (0.06, 0.05, 0.03), penetration: (180.0, 160.0, 140.0), reload: 4.25, wind: (0.6, 0.75) },
    ArmorRow { sbps: "m36_tank_destroyer_squad_mp", hull: (110.0, 60.0, 24.0, 6.5, 35.0), gun: "90mm M3", damage: 160.0, range: (15.0, 30.0, 60.0), accuracy: (0.05, 0.045, 0.035), penetration: (260.0, 240.0, 220.0), reload: 4.675, wind: (0.5, 1.125) },
    ArmorRow { sbps: "jagdpanzer_tank_destroyer_squad_mp", hull: (230.0, 80.0, 17.0, 5.5, 45.0), gun: "7.5 cm Pak 42", damage: 160.0, range: (15.0, 30.0, 60.0), accuracy: (0.06, 0.05, 0.04), penetration: (200.0, 185.0, 170.0), reload: 4.75, wind: (0.0, 0.0) },
    ArmorRow { sbps: "panther_ausf_g_squad_mp", hull: (260.0, 90.0, 24.0, 6.6, 35.0), gun: "7.5 cm KwK 42", damage: 160.0, range: (12.5, 25.0, 50.0), accuracy: (0.065, 0.05, 0.04), penetration: (260.0, 240.0, 220.0), reload: 5.4, wind: (0.0, 1.0) },
    ArmorRow { sbps: "aec_armoured_car_squad_mp", hull: (55.0, 12.5, 18.0, 7.2, 42.0), gun: "QF 75mm", damage: 120.0, range: (10.0, 30.0, 40.0), accuracy: (0.05, 0.0375, 0.03125), penetration: (120.0, 100.0, 80.0), reload: 3.85, wind: (0.0, 0.0) },
    ArmorRow { sbps: "sherman_firefly_squad_mp", hull: (160.0, 95.0, 23.0, 5.3, 35.0), gun: "QF 17-pounder", damage: 200.0, range: (15.0, 45.0, 60.0), accuracy: (0.06, 0.05, 0.04), penetration: (260.0, 240.0, 210.0), reload: 8.0, wind: (0.0, 0.0) },
];

impl ArmorRow {
    fn put_on(&self, bp: &mut UnitBlueprintStats) {
        (bp.armor_front, bp.armor_rear, bp.target_size, bp.speed, bp.vision_radius) = self.hull;
        let w = &mut bp.weapon;
        w.name = self.gun.to_string();
        w.damage = self.damage;
        (w.range_near, w.range_mid, w.range_far) = self.range;
        (w.acc_near, w.acc_mid, w.acc_far) = self.accuracy;
        (w.pen_near, w.pen_mid, w.pen_far) = self.penetration;
        // One shell a cycle, as the archive loader gives it.
        (w.cooldown_secs, w.reload_secs, w.mag_size) = (self.reload, self.reload, 1);
        (w.wind_up_secs, w.wind_down_secs) = self.wind;
        (w.aim_time_secs, w.aoe_radius) = (0.125, 0.5);
    }
}

fn build_extended_roster() -> HashMap<(Faction, SquadRole), UnitBlueprintStats> {
    let mut map = HashMap::new();
    let mk_unit = |role: SquadRole,
                   name: &str,
                   help: &str,
                   models: u32,
                   hp: f32,
                   armor_front: f32,
                   armor_rear: f32,
                   speed: f32,
                   vision: f32,
                   mp: f32,
                   fuel: f32,
                   pop: u32,
                   w: WeaponStats| UnitBlueprintStats {
        role,
        display_name: name.to_string(),
        help_text: help.to_string(),
        brief_text: help.to_string(),
        extra_text: String::new(),
        models,
        hp_per_model: hp,
        armor_front,
        armor_rear,
        target_size: if role.is_vehicle() { 20.0 } else { 1.0 },
        speed,
        acceleration: 0.0,
        deceleration: 0.0,
        rotation_rate_deg: 0.0,
        vision_radius: vision,
        cost_mp: mp,
        cost_mun: 0.0,
        cost_fuel: fuel,
        popcap: pop,
        build_time_secs: 0.0,
        reinforce_cost_mp: 0.0,
        reinforce_time_per_model_secs: 0.0,
        weapon: w,
        vet_ranks: Vec::new(),
        secondary_weapons: Vec::new(),
        retail_visuals: Default::default(),
        spawn_weapons: Vec::new(),
        weapon_slots: None,
        suppression: None,
        capture_rates: None,
        retail_squad: String::new(),
    };

    let mk_weapon = |name: &str,
                     damage: f32,
                     range_near: f32,
                     range_far: f32,
                     acc_near: f32,
                     acc_far: f32,
                     pen_near: f32,
                     pen_far: f32,
                     cooldown_secs: f32,
                     reload_secs: f32,
                     mag_size: u32,
                     rounds_per_burst: u32,
                     suppression_per_shot: f32,
                     aoe_radius: f32,
                     is_cannon: bool,
                     is_mortar: bool| WeaponStats {
        name: name.to_string(),
        damage,
        range_near,
        range_mid: (range_near + range_far) * 0.5,
        range_far,
        acc_near,
        acc_mid: (acc_near + acc_far) * 0.5,
        acc_far,
        pen_near,
        pen_mid: (pen_near + pen_far) * 0.5,
        pen_far,
        cooldown_secs,
        mag_size,
        reload_secs,
        rounds_per_burst,
        moving_acc_mult: if is_mortar { 0.0 } else { 0.55 },
        moving_cooldown_mult: 1.25,
        disable_moving_firing: is_mortar,
        suppression_per_shot,
        nearby_suppression_radius: 0.0,
        nearby_suppression_mult: 0.0,
        aoe_radius,
        is_cannon,
        is_mortar,
        deflection_damage_multiplier: 0.0,
        aim_time_secs: 0.45,
        aim_mult_near: 0.85,
        aim_mult_mid: 1.0,
        aim_mult_far: 1.25,
        wind_up_secs: 0.2,
        wind_down_secs: 0.4,
        cd_mult_near: 0.85,
        cd_mult_mid: 1.0,
        cd_mult_far: 1.2,
        reload_mult_near: 1.0,
        reload_mult_mid: 1.0,
        reload_mult_far: 1.0,
        burst_duration_secs: if rounds_per_burst > 1 { 0.9 } else { 0.0 },
        cover_table: default_cover_table(),
        point_blank: !(is_cannon || is_mortar),
        aoe: AoeProfile::default(),
        traverse_deg_per_sec: 0.0,
        range_far_band: 0.0,
        target_suppressed_acc_mult: RETAIL_TARGET_SUPPRESSED_ACC_MULT,
        target_suppressed_dmg_mult: 1.0,
        target_pinned_acc_mult: RETAIL_TARGET_PINNED_ACC_MULT,
        target_pinned_dmg_mult: 1.0,
        infantry_acc_mult: 1.0,
        infantry_dmg_mult: 1.0,
        ..WeaponStats::default()
    };

    let elite_svt = mk_weapon(
        "SVT-40 Semi-Auto Rifle",
        16.0,
        10.0,
        35.0,
        0.72,
        0.44,
        2.0,
        1.5,
        1.15,
        2.6,
        10,
        1,
        0.0,
        0.0,
        false,
        false,
    );
    let sniper_rifle = mk_weapon(
        "Scoped Mosin-Nagant Sniper Rifle",
        80.0,
        15.0,
        55.0,
        0.98,
        0.96,
        3.0,
        2.5,
        3.2,
        3.4,
        5,
        1,
        0.0,
        0.0,
        false,
        false,
    );
    // The armies whose squad in this role is a real sniper: `soldier_sniped` at any health.
    // The Pathfinders' and Jaeger Light Infantry's own rifles never execute, only the scoped
    // ones they carry in weapon slots (`live_offline_snipe_fractions_match_the_files`).
    let true_sniper_rifle = WeaponStats {
        snipe_health_frac: 1.0,
        ..sniper_rifle.clone()
    };
    let scout_mg = mk_weapon(
        "M2HB / 20mm Scout Gun",
        14.0,
        12.0,
        38.0,
        0.68,
        0.36,
        14.0,
        8.0,
        1.2,
        3.0,
        30,
        5,
        0.0,
        0.0,
        false,
        false,
    );
    let mut mortar_82 = mk_weapon(
        "PM-41 82mm Mortar",
        80.0,
        18.0,
        80.0,
        0.85,
        0.72,
        25.0,
        20.0,
        4.8,
        5.2,
        1,
        1,
        0.0,
        4.2,
        true,
        true,
    );
    // `pm41_82mm_mortar_mp`: two seconds of wind-up before every shell and 7.5 s of reload
    // after it, here split between the reload and the cooldown.
    (mortar_82.wind_up_secs, mortar_82.cooldown_secs) = (2.125, 2.3);
    let su76_gun = mk_weapon(
        "ZiS-3 76mm Assault Gun",
        120.0,
        15.0,
        55.0,
        0.80,
        0.56,
        170.0,
        145.0,
        4.0,
        4.5,
        1,
        1,
        0.0,
        2.5,
        true,
        false,
    );
    let su85_gun = mk_weapon(
        "D-5S 85mm High-Velocity AT Gun",
        160.0,
        15.0,
        60.0,
        0.84,
        0.64,
        220.0,
        185.0,
        4.8,
        5.0,
        1,
        1,
        0.0,
        1.8,
        true,
        false,
    );
    let katyusha_rockets = mk_weapon(
        "BM-13 132mm Katyusha Rockets",
        110.0,
        30.0,
        120.0,
        0.72,
        0.58,
        45.0,
        40.0,
        1.2,
        6.5,
        4,
        1,
        0.0,
        5.5,
        true,
        true,
    );

    // Retail cost / health / popcap per row (`AttribArchive.sga`, parity audit 2026-12-06):
    // (models, hp per model, manpower, fuel, popcap).
    struct Row {
        models: u32,
        hp: f32,
        mp: f32,
        fuel: f32,
        pop: u32,
    }
    let row = |models, hp, mp, fuel, pop| Row {
        models,
        hp,
        mp,
        fuel,
        pop,
    };

    // Soviet T1–T4 extended roster
    let r = row(6, 80.0, 300.0, 0.0, 6);
    map.insert(
        (Faction::Soviet, SquadRole::EliteInfantry),
        mk_unit(
            SquadRole::EliteInfantry,
            "Penal Battalion",
            "6-man SVT-40 assault infantry from Special Rifle Command (T1). Satchel Charge.",
            r.models,
            r.hp,
            1.0,
            1.0,
            3.0,
            35.0,
            r.mp,
            r.fuel,
            r.pop,
            elite_svt.clone(),
        ),
    );
    let r = row(1, 82.0, 340.0, 0.0, 8);
    map.insert(
        (Faction::Soviet, SquadRole::Sniper),
        mk_unit(
            SquadRole::Sniper,
            "Sniper",
            "Precision marksman from Special Rifle Command (T1) — 1-shots infantry models.",
            r.models,
            r.hp,
            1.0,
            1.0,
            3.1,
            45.0,
            r.mp,
            r.fuel,
            r.pop,
            true_sniper_rifle.clone(),
        ),
    );
    let r = row(1, 240.0, 190.0, 15.0, 3);
    map.insert(
        (Faction::Soviet, SquadRole::ScoutVehicle),
        mk_unit(
            SquadRole::ScoutVehicle,
            "M3A1 Scout Car",
            "Fast armored reconnaissance car from Special Rifle Command (T1).",
            r.models,
            r.hp,
            12.0,
            8.0,
            7.6,
            40.0,
            r.mp,
            r.fuel,
            r.pop,
            scout_mg.clone(),
        ),
    );
    map.insert(
        (Faction::Soviet, SquadRole::Mortar),
        mk_unit(
            SquadRole::Mortar,
            "PM-41 82mm Mortar Team",
            "Indirect fire support from Support Weapon Kampaneya (T2).",
            4,
            80.0,
            1.0,
            1.0,
            2.7,
            35.0,
            240.0,
            0.0,
            6,
            mortar_82.clone(),
        ),
    );
    let r = row(1, 320.0, 240.0, 30.0, 5);
    map.insert((Faction::Soviet, SquadRole::Halftrack), mk_unit(SquadRole::Halftrack, "M5 Half-Track", "Mobile reinforcement carrier from Tankoviy Battalion Command (T3), armed with an M2HB .50 cal. The M17 Quad .50 package replaces it with the quad mount.", r.models, r.hp, 18.0, 10.0, M5_HALFTRACK_SPEED, 38.0, r.mp, r.fuel, r.pop, m5_m2hb_weapon()));
    let r = row(1, 400.0, 280.0, 75.0, 8);
    map.insert(
        (Faction::Soviet, SquadRole::AssaultGun),
        mk_unit(
            SquadRole::AssaultGun,
            "SU-76M Assault Gun",
            "Light 76mm self-propelled gun from Tankoviy Battalion Command (T3).",
            r.models,
            r.hp,
            75.0,
            35.0,
            6.2,
            38.0,
            r.mp,
            r.fuel,
            r.pop,
            su76_gun.clone(),
        ),
    );
    let r = row(1, 640.0, 350.0, 130.0, 15);
    map.insert(
        (Faction::Soviet, SquadRole::TankDestroyer),
        mk_unit(
            SquadRole::TankDestroyer,
            "SU-85 Tank Destroyer",
            "Long-range 85mm tank destroyer from Mechanized Armor Kampaneya (T4).",
            r.models,
            r.hp,
            130.0,
            60.0,
            6.0,
            42.0,
            r.mp,
            r.fuel,
            r.pop,
            su85_gun.clone(),
        ),
    );
    let r = row(1, 160.0, 360.0, 85.0, 12);
    map.insert(
        (Faction::Soviet, SquadRole::RocketArtillery),
        mk_unit(
            SquadRole::RocketArtillery,
            "BM-13 Katyusha",
            "Mobile 132mm rocket artillery truck from Mechanized Armor Kampaneya (T4).",
            r.models,
            r.hp,
            10.0,
            6.0,
            6.4,
            35.0,
            r.mp,
            r.fuel,
            r.pop,
            katyusha_rockets.clone(),
        ),
    );

    // Wehrmacht / USF / OKW / British authentic counterparts:
    // (army, [elite, sniper, scout, mortar, half-track, assault gun, tank destroyer, rockets]).
    let rosters: [(Faction, [(&str, Row); 8]); 4] = [
        (
            Faction::Wehrmacht,
            [
                ("Panzergrenadiers", row(4, 80.0, 340.0, 0.0, 4)),
                ("Sniper", row(1, 82.0, 340.0, 0.0, 9)),
                ("SdKfz 222 Scout Car", row(1, 320.0, 200.0, 30.0, 4)),
                ("GrW 34 81mm Mortar", row(4, 80.0, 240.0, 0.0, 6)),
                ("SdKfz 251 Half-Track", row(1, 320.0, 200.0, 30.0, 5)),
                ("StuG III Ausf. G", row(1, 560.0, 280.0, 90.0, 10)),
                ("Panther Medium Tank", row(1, 960.0, 490.0, 185.0, 18)),
                ("Panzerwerfer 42", row(1, 160.0, 360.0, 85.0, 12)),
            ],
        ),
        (
            Faction::UsForces,
            [
                ("Paratroopers", row(6, 80.0, 340.0, 0.0, 6)),
                ("Pathfinders", row(1, 80.0, 240.0, 0.0, 4)),
                ("M20 Utility Car", row(1, 240.0, 240.0, 20.0, 4)),
                ("M1 81mm Mortar", row(4, 80.0, 230.0, 0.0, 6)),
                ("M15A1 Half-Track", row(1, 320.0, 310.0, 50.0, 6)),
                ("M10 Wolverine", row(1, 560.0, 300.0, 80.0, 10)),
                ("M36 Jackson", row(1, 640.0, 400.0, 145.0, 16)),
                ("M4A3 Calliope", row(1, 320.0, 380.0, 115.0, 15)),
            ],
        ),
        (
            Faction::Okw,
            [
                ("Obersoldaten", row(4, 80.0, 340.0, 0.0, 4)),
                ("Jaeger Light Infantry", row(1, 80.0, 280.0, 0.0, 4)),
                ("Kubelwagen", row(1, 192.0, 210.0, 0.0, 3)),
                ("leIG 18 Support Gun", row(4, 80.0, 270.0, 0.0, 7)),
                // Milestone 63 (BUG-210): `halftrack_sdkfz_251_mp_2` costs 200 manpower
                // (the row held the 251/17 Flak half-track's 270).
                ("SdKfz 251 Half-Track", row(1, 320.0, 200.0, 30.0, 7)),
                ("Jagdpanzer IV", row(1, 640.0, 400.0, 135.0, 15)),
                ("Panther Ausf. G", row(1, 960.0, 490.0, 185.0, 18)),
                ("Stuka zu Fuss", row(1, 160.0, 390.0, 100.0, 12)),
            ],
        ),
        (
            Faction::British,
            [
                ("Commandos", row(5, 80.0, 350.0, 0.0, 5)),
                ("Sniper", row(1, 82.0, 340.0, 0.0, 9)),
                ("Universal Carrier", row(1, 240.0, 260.0, 5.0, 3)),
                // Retail 3-inch Mortar Emplacement: one 700 HP emplacement, not a crew.
                ("3-inch Mortar", row(1, 700.0, 250.0, 0.0, 8)),
                ("M5 Half-Track", row(1, 320.0, 240.0, 30.0, 5)),
                ("AEC Armored Car", row(1, 400.0, 280.0, 60.0, 6)),
                ("Sherman Firefly", row(1, 640.0, 440.0, 145.0, 15)),
                ("Land Mattress", row(1, 80.0, 300.0, 40.0, 10)),
            ],
        ),
    ];
    for (fac, units) in rosters {
        let [
            (elite, re),
            (snp, rs),
            (scout, rsc),
            (mort, rm),
            (ht, rh),
            (ag, ra),
            (td, rt),
            (rkt, rr),
        ] = units;
        map.insert(
            (fac, SquadRole::EliteInfantry),
            mk_unit(
                SquadRole::EliteInfantry,
                elite,
                "Elite frontline assault infantry.",
                re.models,
                re.hp,
                1.0,
                1.0,
                3.0,
                35.0,
                re.mp,
                re.fuel,
                re.pop,
                elite_svt.clone(),
            ),
        );
        map.insert(
            (fac, SquadRole::Sniper),
            mk_unit(
                SquadRole::Sniper,
                snp,
                "Long-range precision sniper.",
                rs.models,
                rs.hp,
                1.0,
                1.0,
                3.1,
                45.0,
                rs.mp,
                rs.fuel,
                rs.pop,
                match fac {
                    Faction::UsForces | Faction::Okw => sniper_rifle.clone(),
                    _ => true_sniper_rifle.clone(),
                },
            ),
        );
        map.insert(
            (fac, SquadRole::ScoutVehicle),
            mk_unit(
                SquadRole::ScoutVehicle,
                scout,
                "Fast reconnaissance armored car.",
                rsc.models,
                rsc.hp,
                16.0,
                10.0,
                7.6,
                40.0,
                rsc.mp,
                rsc.fuel,
                rsc.pop,
                scout_mg.clone(),
            ),
        );
        map.insert(
            (fac, SquadRole::Mortar),
            mk_unit(
                SquadRole::Mortar,
                mort,
                "Indirect-fire mortar team.",
                rm.models,
                rm.hp,
                1.0,
                1.0,
                2.7,
                35.0,
                rm.mp,
                rm.fuel,
                rm.pop,
                mortar_82.clone(),
            ),
        );
        let ht_unit = if ht.to_ascii_lowercase().contains("m5") {
            mk_unit(
                SquadRole::Halftrack,
                ht,
                "Mobile reinforcement half-track armed with an M2HB .50 cal. The M17 Quad .50 package replaces it with the quad mount.",
                rh.models,
                rh.hp,
                18.0,
                10.0,
                M5_HALFTRACK_SPEED,
                38.0,
                rh.mp,
                rh.fuel,
                rh.pop,
                m5_m2hb_weapon(),
            )
        } else {
            mk_unit(
                SquadRole::Halftrack,
                ht,
                "Mobile reinforcement half-track.",
                rh.models,
                rh.hp,
                18.0,
                10.0,
                6.8,
                38.0,
                rh.mp,
                rh.fuel,
                rh.pop,
                scout_mg.clone(),
            )
        };
        map.insert((fac, SquadRole::Halftrack), ht_unit);
        map.insert(
            (fac, SquadRole::AssaultGun),
            mk_unit(
                SquadRole::AssaultGun,
                ag,
                "Tier 3 armored assault gun.",
                ra.models,
                ra.hp,
                140.0,
                60.0,
                6.0,
                38.0,
                ra.mp,
                ra.fuel,
                ra.pop,
                su76_gun.clone(),
            ),
        );
        map.insert(
            (fac, SquadRole::TankDestroyer),
            mk_unit(
                SquadRole::TankDestroyer,
                td,
                "Tier 4 heavy anti-armor vehicle.",
                rt.models,
                rt.hp,
                220.0,
                80.0,
                6.4,
                40.0,
                rt.mp,
                rt.fuel,
                rt.pop,
                su85_gun.clone(),
            ),
        );
        map.insert(
            (fac, SquadRole::RocketArtillery),
            mk_unit(
                SquadRole::RocketArtillery,
                rkt,
                "Tier 4 mobile rocket artillery.",
                rr.models,
                rr.hp,
                14.0,
                8.0,
                6.2,
                35.0,
                rr.mp,
                rr.fuel,
                rr.pop,
                katyusha_rockets.clone(),
            ),
        );
    }
    for (&(faction, role), bp) in &mut map {
        if let Some(row) = extended_roster_sbps(faction, role)
            .and_then(|sbps| ARMOR_ROWS.iter().find(|r| r.sbps == sbps))
        {
            row.put_on(bp);
        }
    }
    map
}

/// Fast basename -> VFS path index for `attrib/ebps/`, `attrib/weapon/`, etc.
pub(crate) struct RgdPathIndex {
    pub(crate) ebps: HashMap<String, String>,
    pub(crate) weapons: HashMap<String, String>,
    /// `attrib/upgrade/**` paths by stem; one stem can exist under several races.
    pub(crate) upgrades: HashMap<String, Vec<String>>,
    /// `attrib/abilities/**` paths by stem; one stem can exist under several races.
    pub(crate) abilities: HashMap<String, Vec<String>>,
    /// `attrib/sbps/**` paths by stem (Milestone 36).
    pub(crate) sbps: HashMap<String, String>,
    /// `attrib/slot_item/**` paths by stem (Milestone 36).
    pub(crate) slot_items: HashMap<String, String>,
}

impl RgdPathIndex {
    pub(crate) fn build(vfs: &Vfs) -> Self {
        let mut sbps = HashMap::with_capacity(1200);
        let mut slot_items = HashMap::with_capacity(400);
        let mut ebps = HashMap::with_capacity(3200);
        let mut weapons = HashMap::with_capacity(1100);
        let mut abilities: HashMap<String, Vec<String>> = HashMap::with_capacity(2400);
        let mut upgrades: HashMap<String, Vec<String>> = HashMap::with_capacity(2400);
        for entry in vfs.iter() {
            if !entry.vfs_path.ends_with(".rgd") {
                continue;
            }
            if let Some(stem) = entry
                .vfs_path
                .rsplit('/')
                .next()
                .and_then(|f| f.strip_suffix(".rgd"))
            {
                if entry.vfs_path.starts_with("attrib/ebps/") {
                    ebps.entry(stem.to_string())
                        .or_insert_with(|| entry.vfs_path.clone());
                } else if entry.vfs_path.starts_with("attrib/weapon/") {
                    weapons
                        .entry(stem.to_string())
                        .or_insert_with(|| entry.vfs_path.clone());
                } else if entry.vfs_path.starts_with("attrib/abilities/") {
                    abilities
                        .entry(stem.to_string())
                        .or_default()
                        .push(entry.vfs_path.clone());
                } else if entry.vfs_path.starts_with("attrib/upgrade/") {
                    upgrades
                        .entry(stem.to_string())
                        .or_default()
                        .push(entry.vfs_path.clone());
                } else if entry.vfs_path.starts_with("attrib/sbps/") {
                    sbps.entry(stem.to_string())
                        .or_insert_with(|| entry.vfs_path.clone());
                } else if entry.vfs_path.starts_with("attrib/slot_item/") {
                    slot_items
                        .entry(stem.to_string())
                        .or_insert_with(|| entry.vfs_path.clone());
                }
            }
        }
        for paths in abilities.values_mut().chain(upgrades.values_mut()) {
            paths.sort();
        }
        Self {
            ebps,
            weapons,
            upgrades,
            abilities,
            sbps,
            slot_items,
        }
    }

    /// The `attrib/abilities/**` file with this stem, preferring `race`'s folder.
    pub(crate) fn ability(&self, stem: &str, race: &str) -> Option<&str> {
        Self::of_race(self.abilities.get(stem)?, race)
    }

    /// The `attrib/upgrade/**` file with this stem, preferring `race`'s folder.
    pub(crate) fn upgrade(&self, stem: &str, race: &str) -> Option<&str> {
        Self::of_race(self.upgrades.get(stem)?, race)
    }

    fn of_race<'a>(paths: &'a [String], race: &str) -> Option<&'a str> {
        paths
            .iter()
            .find(|p| p.split('/').nth(2) == Some(race))
            .or_else(|| paths.first())
            .map(String::as_str)
    }
}

/// The command points the installed game requires before a commander ability can be used:
/// the highest `required_resource.command` among the upgrade the card grants
/// (`commander_ability_bag.upgrade`, or the upgrade mirroring the card's path), the ability it
/// casts (`commander_ability_bag.ability` / the doctrine row's ability) and the squads it calls
/// in (`squad_requirement_ext`, where heavy tanks keep theirs). `None` when the card itself
/// does not load.
fn decode_commander_ability_cp(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    rgd_path: &str,
    abilities: &[&str],
    squads: &[&str],
) -> Option<u32> {
    let card = read_rgd(vfs, rgd_path)?;
    let bag = card
        .root
        .get("commander_ability_bag")
        .and_then(RgdValue::as_table)?;
    let race = rgd_path.split('/').nth(2).unwrap_or("");
    let stem_of = |key: &str| {
        bag.get(key)
            .and_then(RgdValue::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let in_race = |paths: &Vec<String>| -> Option<String> {
        paths
            .iter()
            .find(|p| p.split('/').nth(2) == Some(race))
            .or_else(|| paths.first())
            .cloned()
    };
    let mut gate = 0u32;
    let mut upgrade_paths =
        vec![rgd_path.replacen("attrib/commander_ability/", "attrib/upgrade/", 1)];
    if let Some(stem) = stem_of("upgrade") {
        let dir = upgrade_paths[0]
            .rsplit_once('/')
            .map_or("", |(d, _)| d)
            .to_string();
        upgrade_paths.insert(0, format!("{dir}/{stem}.rgd"));
        if let Some(p) = idx.upgrades.get(&stem).and_then(in_race) {
            upgrade_paths.push(p);
        }
    }
    if let Some(cp) = upgrade_paths.iter().find_map(|path| {
        let up = read_rgd(vfs, path)?;
        let bag = up.root.get("upgrade_bag").and_then(RgdValue::as_table)?;
        Some(find_required_command_points(bag).unwrap_or(0))
    }) {
        gate = gate.max(cp);
    }
    let mut ability_stems: Vec<String> = abilities.iter().map(|s| s.to_string()).collect();
    if let Some(stem) = stem_of("ability") {
        ability_stems.insert(0, stem);
    }
    for stem in &ability_stems {
        let cp = idx.ability(stem, race).and_then(|path| {
            let ab = read_rgd(vfs, path)?;
            let bag = ab.root.get("ability_bag").and_then(RgdValue::as_table)?;
            find_required_command_points(bag)
        });
        gate = gate.max(cp.unwrap_or(0));
    }
    for sbps in squads {
        let cp = read_rgd(vfs, sbps).and_then(|sq| {
            let req = sq
                .root
                .get("squad_requirement_ext")
                .and_then(RgdValue::as_table)?;
            find_required_command_points(req)
        });
        gate = gate.max(cp.unwrap_or(0));
    }
    Some(gate)
}

pub(crate) fn read_rgd(vfs: &Vfs, path: &str) -> Option<RgdFile> {
    let bytes = vfs.read(path).ok()?;
    RgdFile::parse(&bytes).ok()
}

pub(crate) fn resolve_ucs_val(ucs: &UcsTable, val: &RgdValue) -> Option<String> {
    match val {
        RgdValue::Int(id) if *id != 0 => ucs.get(*id).map(|s| s.trim().to_string()),
        RgdValue::String(s) | RgdValue::WString(s) => {
            ucs.resolve_locstring(s).map(|t| t.trim().to_string())
        }
        _ => None,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn rifle_squad(
    display_name: &str,
    weapon_name: &str,
    role: SquadRole,
    models: u32,
    cost_mp: f32,
    popcap: u32,
    damage: f32,
    range_far: f32,
    cooldown: f32,
    mag: u32,
    reload: f32,
    burst: u32,
    moving_acc: f32,
    suppression: f32,
    speed: f32,
) -> UnitBlueprintStats {
    UnitBlueprintStats {
        display_name: display_name.into(),
        help_text: String::new(),
        brief_text: String::new(),
        extra_text: String::new(),
        role,
        models,
        hp_per_model: 80.0,
        armor_front: 1.0,
        armor_rear: 1.0,
        target_size: 1.0,
        speed,
        vision_radius: 35.0,
        cost_mp,
        cost_mun: 0.0,
        cost_fuel: 0.0,
        popcap,
        weapon: WeaponStats {
            name: weapon_name.into(),
            damage,
            range_near: 8.0,
            range_mid: 20.0,
            range_far,
            acc_near: 0.72,
            acc_mid: 0.55,
            acc_far: 0.35,
            pen_near: 1.0,
            pen_mid: 1.0,
            pen_far: 1.0,
            cooldown_secs: cooldown,
            mag_size: mag,
            reload_secs: reload,
            rounds_per_burst: burst,
            moving_acc_mult: moving_acc,
            moving_cooldown_mult: 1.25,
            disable_moving_firing: false,
            suppression_per_shot: suppression,
            aoe_radius: 0.0,
            is_cannon: false,
            is_mortar: false,
            deflection_damage_multiplier: 0.0,
            ..Default::default()
        },
        acceleration: 10.0,
        deceleration: 14.0,
        rotation_rate_deg: 870.0,
        build_time_secs: 0.0,
        reinforce_cost_mp: 0.0,
        reinforce_time_per_model_secs: 0.0,
        vet_ranks: Vec::new(),
        secondary_weapons: Vec::new(),
        retail_visuals: Default::default(),
        spawn_weapons: Vec::new(),
        weapon_slots: None,
        suppression: None,
        capture_rates: None,
        retail_squad: String::new(),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn hmg_fallback(
    display_name: &str,
    weapon_name: &str,
    models: u32,
    cost_mp: f32,
    popcap: u32,
    damage: f32,
    suppression: f32,
    burst: u32,
    reload: f32,
) -> UnitBlueprintStats {
    UnitBlueprintStats {
        display_name: display_name.into(),
        help_text: String::new(),
        brief_text: String::new(),
        extra_text: String::new(),
        role: SquadRole::MachineGun,
        models,
        hp_per_model: 80.0,
        armor_front: 1.0,
        armor_rear: 1.0,
        target_size: 1.0,
        speed: 2.4,
        vision_radius: 35.0,
        cost_mp,
        cost_mun: 0.0,
        cost_fuel: 0.0,
        popcap,
        weapon: WeaponStats {
            name: weapon_name.into(),
            damage,
            range_near: 11.25,
            range_mid: 27.0,
            range_far: 45.0,
            acc_near: 0.58,
            acc_mid: 0.48,
            acc_far: 0.36,
            pen_near: 2.4,
            pen_mid: 1.8,
            pen_far: 1.4,
            cooldown_secs: 0.30,
            mag_size: burst.saturating_mul(3).max(12),
            reload_secs: reload,
            rounds_per_burst: burst,
            moving_acc_mult: 0.0,
            moving_cooldown_mult: 1.0,
            disable_moving_firing: true,
            suppression_per_shot: suppression,
            nearby_suppression_radius: 13.0,
            nearby_suppression_mult: 0.8,
            aoe_radius: 0.0,
            is_cannon: false,
            is_mortar: false,
            deflection_damage_multiplier: 0.0,
            ..Default::default()
        },
        acceleration: 10.0,
        deceleration: 14.0,
        rotation_rate_deg: 870.0,
        build_time_secs: 0.0,
        reinforce_cost_mp: 0.0,
        reinforce_time_per_model_secs: 0.0,
        vet_ranks: Vec::new(),
        secondary_weapons: Vec::new(),
        retail_visuals: Default::default(),
        spawn_weapons: Vec::new(),
        weapon_slots: None,
        suppression: None,
        capture_rates: None,
        retail_squad: String::new(),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn tank_fallback(
    display_name: &str,
    weapon_name: &str,
    hp: f32,
    armor_front: f32,
    armor_rear: f32,
    speed: f32,
    cost_mp: f32,
    cost_fuel: f32,
    popcap: u32,
    damage: f32,
    pen: (f32, f32, f32),
    reload: f32,
) -> UnitBlueprintStats {
    UnitBlueprintStats {
        display_name: display_name.into(),
        help_text: String::new(),
        brief_text: String::new(),
        extra_text: String::new(),
        role: SquadRole::LightTank,
        models: 1,
        hp_per_model: hp,
        armor_front,
        armor_rear,
        target_size: 22.0,
        speed,
        vision_radius: 35.0,
        cost_mp,
        cost_mun: 0.0,
        cost_fuel,
        popcap,
        weapon: WeaponStats {
            name: weapon_name.into(),
            damage,
            range_near: 10.0,
            range_mid: 24.0,
            range_far: 40.0,
            acc_near: 0.05,
            acc_mid: 0.0375,
            acc_far: 0.025,
            pen_near: pen.0,
            pen_mid: pen.1,
            pen_far: pen.2,
            cooldown_secs: reload,
            mag_size: 1,
            reload_secs: reload,
            rounds_per_burst: 1,
            moving_acc_mult: 0.5,
            moving_cooldown_mult: 1.0,
            disable_moving_firing: false,
            suppression_per_shot: 0.0,
            aoe_radius: 3.5,
            is_cannon: true,
            point_blank: false,
            is_mortar: false,
            deflection_damage_multiplier: 0.0,
            ..Default::default()
        },
        acceleration: 10.0,
        deceleration: 14.0,
        rotation_rate_deg: 870.0,
        build_time_secs: 0.0,
        reinforce_cost_mp: 0.0,
        reinforce_time_per_model_secs: 0.0,
        vet_ranks: Vec::new(),
        secondary_weapons: Vec::new(),
        retail_visuals: Default::default(),
        spawn_weapons: Vec::new(),
        weapon_slots: None,
        suppression: None,
        capture_rates: None,
        retail_squad: String::new(),
    }
}

/// Authentic crewed anti-tank gun used when `AttribArchive.sga` is not mounted.
/// Live decode overwrites these numbers from the squad RGD when the archive is present.
fn at_gun_fallback(
    display_name: &str,
    weapon_name: &str,
    reload_secs: f32,
    pen_near: f32,
    pen_mid: f32,
    pen_far: f32,
) -> UnitBlueprintStats {
    UnitBlueprintStats {
        display_name: display_name.into(),
        help_text: String::new(),
        brief_text: String::new(),
        extra_text: String::new(),
        role: SquadRole::AtGun,
        models: 4,
        hp_per_model: 80.0,
        armor_front: 1.0,
        armor_rear: 1.0,
        target_size: 1.0,
        speed: 3.6,
        vision_radius: 35.0,
        cost_mp: 320.0,
        cost_mun: 0.0,
        cost_fuel: 0.0,
        popcap: 7,
        weapon: WeaponStats {
            name: weapon_name.into(),
            damage: 160.0,
            range_near: 15.0,
            range_mid: 35.0,
            range_far: 60.0,
            acc_near: 0.055,
            acc_mid: 0.042,
            acc_far: 0.030,
            pen_near,
            pen_mid,
            pen_far,
            cooldown_secs: reload_secs,
            mag_size: 1,
            reload_secs,
            rounds_per_burst: 1,
            moving_acc_mult: 0.0,
            moving_cooldown_mult: 1.0,
            disable_moving_firing: true,
            suppression_per_shot: 0.0,
            aoe_radius: crate::construction::construction_orders::AT_GUN_AP_AOE_RADIUS_M,
            is_cannon: true,
            point_blank: false,
            is_mortar: false,
            deflection_damage_multiplier: 0.0,
            ..Default::default()
        },
        acceleration: 3.0,
        deceleration: 4.0,
        rotation_rate_deg: 75.0,
        build_time_secs: 0.0,
        reinforce_cost_mp: 0.0,
        reinforce_time_per_model_secs: 0.0,
        vet_ranks: Vec::new(),
        secondary_weapons: Vec::new(),
        retail_visuals: Default::default(),
        spawn_weapons: Vec::new(),
        weapon_slots: None,
        suppression: None,
        capture_rates: None,
        retail_squad: String::new(),
    }
}

/// Team-weapon decode marks cannons only when `is_vehicle` is set. AT guns are crewed
/// infantry squads, so force the cannon profile after the live RGD patch.
/// If the decoded hardpoint is a crew rifle (no real anti-armor pen), restore the
/// authentic fallback cannon instead of keeping that rifle.
fn seal_at_gun(unit: &mut UnitBlueprintStats, reload_secs: f32, pen: (f32, f32, f32)) {
    unit.role = SquadRole::AtGun;
    let cannon_ok = unit.weapon.pen_near >= 20.0 && unit.weapon.range_far >= 45.0;
    if !cannon_ok {
        unit.weapon.damage = 160.0;
        unit.weapon.range_near = 15.0;
        unit.weapon.range_mid = 35.0;
        unit.weapon.range_far = 60.0;
        unit.weapon.range_far_band = 0.0;
        unit.weapon.pen_near = pen.0;
        unit.weapon.pen_mid = pen.1;
        unit.weapon.pen_far = pen.2;
        unit.weapon.reload_secs = reload_secs;
        unit.weapon.acc_near = 0.055;
        unit.weapon.acc_mid = 0.042;
        unit.weapon.acc_far = 0.030;
        unit.weapon.suppression_per_shot = 0.0;
    }
    unit.weapon.is_cannon = true;
    unit.weapon.point_blank = false;
    unit.weapon.is_mortar = false;
    unit.weapon.disable_moving_firing = true;
    unit.weapon.rounds_per_burst = 1;
    if unit.weapon.reload_secs > 0.5 {
        unit.weapon.cooldown_secs = unit.weapon.reload_secs;
        unit.weapon.mag_size = 1;
    }
    // Retail AP round of every AT gun: `area_effect/area_info/radius` 0.5 m (Milestone 26;
    // the old 3.2 m blast made AT guns anti-infantry weapons).
    if unit.weapon.aoe_radius <= 0.0 || unit.weapon.aoe_radius >= 1.5 {
        unit.weapon.aoe_radius = crate::construction::construction_orders::AT_GUN_AP_AOE_RADIUS_M;
    }
    if unit.models < 2 {
        unit.models = 4;
    }
    if unit.popcap < 2 {
        unit.popcap = 7;
    }
    if unit.cost_mp < 50.0 {
        unit.cost_mp = 320.0;
    }
    // Carriage motion. `rotation_rate_stand` is 870 deg/s of deployed traverse; the
    // moving carriage is `rotation_rate` 75. A crew body or the old fallback leaves the
    // snap (BUG-117). Raketenwerfer's 2.5 / 3.5 stay under these floors.
    if unit.rotation_rate_deg >= 200.0 {
        unit.rotation_rate_deg = 75.0;
    }
    if unit.acceleration >= 9.5 {
        unit.acceleration = 3.0;
    }
    if unit.deceleration >= 13.0 {
        unit.deceleration = 4.0;
    }
    if unit.speed < 3.5 {
        unit.speed = 3.6;
    }
}

/// What the Milestone 36 pass reads for one retail squad.
#[derive(Debug, Clone)]
struct M36Unit {
    secondaries: Vec<crate::vehicles::vehicle_secondary_weapons::VehicleSecondaryWeapon>,
    visuals: crate::squads::squad_visual_states::RetailVisualProfile,
    /// Index in `secondaries` of a transport's first real hardpoint weapon when its
    /// modeled one is a dummy: it becomes the primary.
    promoted_primary: Option<usize>,
    /// The retail primary weapon stem (`""` when the loadout mounts none) and whether it
    /// is a dummy that never fires.
    primary_stem: String,
}

/// String values of a list-or-single RGD entry (`upgrade`, `standard_upgrades.upgrade`).
fn rgd_strings(t: Option<&RgdTable>, key: &str) -> Vec<String> {
    let Some(t) = t else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for v in t.get_all(key) {
        if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
            out.push(s.to_ascii_lowercase());
        } else if let Some(list) = v.as_table() {
            out.extend(
                list.entries
                    .iter()
                    .filter_map(|e| e.value.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_ascii_lowercase),
            );
        }
    }
    out
}

fn decode_m36_unit(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    stem: &str,
    kit_upgrades: &[String],
    is_vehicle: bool,
) -> Option<M36Unit> {
    let sbps_path = idx.sbps.get(stem)?;
    let sbps = read_rgd(vfs, sbps_path)?;
    let race = sbps_path.split('/').nth(3).unwrap_or("");
    // The loadout entity holding the modeled weapon, as `patch_unit_from_sbps` picks it.
    let mut body: Option<(RgdFile, u8, String)> = None;
    if let Some(list) = sbps
        .root
        .get_path(&["squad_loadout_ext", "unit_list"])
        .and_then(RgdValue::as_table)
    {
        for e in &list.entries {
            let Some(ty) = e
                .value
                .as_table()
                .and_then(|t| t.get("type"))
                .and_then(RgdValue::as_str)
            else {
                continue;
            };
            let Some(ep) = idx.ebps.get(&ty.to_ascii_lowercase()) else {
                continue;
            };
            let Some(ebps) = read_rgd(vfs, ep) else {
                continue;
            };
            if let Some((w, hp)) = spawn_primary_weapon(vfs, idx, &ebps.root, race) {
                body = Some((ebps, hp, w.to_ascii_lowercase()));
                break;
            }
            if body.is_none() {
                body = Some((ebps, 1, String::new()));
            }
        }
    }
    let (ebps, primary_hp, primary_stem) = match body {
        Some((e, hp, w)) => (Some(e), hp, w),
        None => (None, 1, String::new()),
    };
    let spawn_upgrades = rgd_strings(
        sbps.root
            .get_path(&["squad_upgrade_apply_ext", "upgrades"])
            .and_then(RgdValue::as_table),
        "upgrade",
    );
    let mut upgrades: Vec<String> = kit_upgrades.to_vec();
    upgrades.extend(spawn_upgrades.iter().cloned());
    upgrades.extend(rgd_strings(
        sbps.root
            .get_path(&["squad_upgrade_ext", "upgrades"])
            .and_then(RgdValue::as_table),
        "upgrade",
    ));
    if let Some(e) = &ebps {
        upgrades.extend(rgd_strings(
            e.root
                .get_path(&["upgrade_ext", "standard_upgrades"])
                .and_then(RgdValue::as_table),
            "upgrade",
        ));
    }
    let mut secondaries = match (&ebps, is_vehicle) {
        (Some(e), true) => {
            crate::vehicles::vehicle_secondary_weapons::decode_hardpoint_secondaries(vfs, idx, &e.root, primary_hp, race)
        }
        _ => Vec::new(),
    };
    let (mut visuals, gated) = crate::squads::squad_visual_states::decode_visual_profile(
        vfs,
        idx,
        &sbps.root,
        ebps.as_ref().map(|e| &e.root),
        &secondaries,
        &upgrades,
        race,
        primary_hp,
    );
    let mut promoted_primary = None;
    if is_vehicle {
        for g in gated {
            let dup = secondaries.iter().any(|s| {
                s.weapon_stem == g.weapon_stem && s.required_upgrade == g.required_upgrade
            });
            if !dup {
                secondaries.push(g);
            }
        }
        if crate::vehicles::vehicle_secondary_weapons::is_dummy_weapon_stem(&primary_stem) {
            promoted_primary = secondaries.iter().position(|s| s.is_stock());
        }
    }
    visuals.spawn_upgrades = spawn_upgrades;
    visuals.main_hardpoint = (primary_hp != 1).then_some(primary_hp);
    Some(M36Unit {
        secondaries,
        visuals,
        promoted_primary,
        primary_stem,
    })
}

fn patch_unit_from_sbps(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    ucs: &UcsTable,
    sbps_path: &str,
    dst: &mut UnitBlueprintStats,
    is_vehicle: bool,
) -> bool {
    let Some(sbps) = read_rgd(vfs, sbps_path) else {
        return false;
    };

    // 1. The squad's own words: a text the game leaves blank is blank here, not the text of
    //    the blueprint this one was copied from (issue #68). Only a name is never blanked.
    if !ucs.is_empty() && sbps.root.get("squad_ui_ext").is_some() {
        // `attrib/sbps/races/<race>/`
        let race = sbps_path.split('/').nth(3).unwrap_or_default();
        let text = |key| crate::ui_text::squad_field(&sbps.root, race, ucs, key);
        let name = text("screen_name");
        if !name.is_empty() {
            dst.display_name = name;
        }
        dst.help_text = text("help_text");
        dst.brief_text = text("brief_text");
        dst.extra_text = text("extra_text");
    }

    dst.capture_rates = crate::squads::capture_rates::CaptureRates::read(&sbps.root);

    // 2. Squad base population (added to sum of entity populations)
    let squad_base_pop = sbps
        .root
        .get_path(&["squad_population_ext", "personnel_pop"])
        .and_then(RgdValue::as_f32)
        .unwrap_or(0.0);

    // 3. Loadout entries: (count, ebps_name)
    let mut loadout: Vec<(u32, String)> = Vec::new();
    if let Some(unit_list) = sbps
        .root
        .get_path(&["squad_loadout_ext", "unit_list"])
        .and_then(RgdValue::as_table)
    {
        for entry in &unit_list.entries {
            if let Some(t) = entry.value.as_table() {
                let num = t
                    .get("num")
                    .and_then(RgdValue::as_f32)
                    .unwrap_or(0.0)
                    .round() as u32;
                if num > 0
                    && let Some(ebps_name) = t.get("type").and_then(RgdValue::as_str)
                    && !ebps_name.is_empty()
                {
                    loadout.push((num, ebps_name.to_ascii_lowercase()));
                }
            }
        }
    }

    let mut primary_hardpoint = 1u8;
    if !loadout.is_empty() {
        let mut total_mp = 0.0f32;
        let mut total_mun = 0.0f32;
        let mut total_fuel = 0.0f32;
        let mut total_time = 0.0f32;
        let mut total_pop = squad_base_pop;
        let mut primary_weapon_name: Option<String> = None;
        let mut primary_is_team_gun = false;
        let mut crew_models = 0u32;
        let mut applied_body = false;
        // Milestone 36: `(count, manpower, seconds, stem, is the team gun)` of every entity,
        // for the live squad size and reinforcement price.
        let mut entities: Vec<(u32, f32, f32, String, bool)> = Vec::new();
        // Milestone 63: `(count, weapon stem, hardpoint)` of every soldier entity, in
        // loadout order, and whether every entity of the squad is a soldier.
        let mut soldier_weapons: Vec<(u32, String, u8)> = Vec::new();
        let mut all_soldiers = true;
        // `type_ext/unit_type_list` of the gun and of the first man of the squad.
        let mut gun_types: Option<Vec<String>> = None;
        let mut men_types: Option<Vec<String>> = None;
        dst.spawn_weapons.clear();
        dst.weapon_slots = None;

        for (count, ebps_stem) in &loadout {
            let Some(ebps_path) = idx.ebps.get(ebps_stem) else {
                continue;
            };
            let Some(ebps) = read_rgd(vfs, ebps_path) else {
                continue;
            };

            // Sum costs and popcap across every entity in squad loadout!
            if let Some(cost_tbl) = ebps
                .root
                .get_path(&["cost_ext", "time_cost", "cost"])
                .and_then(RgdValue::as_table)
            {
                let fcount = *count as f32;
                total_mp += cost_tbl
                    .get("manpower")
                    .and_then(RgdValue::as_f32)
                    .unwrap_or(0.0)
                    * fcount;
                total_mun += cost_tbl
                    .get("munition")
                    .and_then(RgdValue::as_f32)
                    .unwrap_or(0.0)
                    * fcount;
                total_fuel += cost_tbl
                    .get("fuel")
                    .and_then(RgdValue::as_f32)
                    .unwrap_or(0.0)
                    * fcount;
            }
            if let Some(secs) = ebps
                .root
                .get_path(&["cost_ext", "time_cost", "time_seconds"])
                .and_then(RgdValue::as_f32)
                && secs > 0.0
            {
                total_time += secs * (*count as f32);
            }
            if let Some(pop) = ebps
                .root
                .get_path(&["population_ext", "personnel_pop"])
                .and_then(RgdValue::as_f32)
            {
                total_pop += pop * (*count as f32);
            }

            // Pick the primary weapon: the first loadout entry that carries one. A team
            // weapon's gun is its single (`num` 1) entity wherever the loadout lists it: the
            // British 6-pounder lists its four crewmen first, and reading their Lee-Enfield
            // used to leave the gun on the generic fallback cannon.
            // Milestone 63 (BUG-209): the archive files the gun under `team_weapons/`
            // whatever role the sim gives the squad. Going by the role alone counted the
            // 45 mm M-42 and the Land Mattress launcher as one more soldier.
            let team_gun = loadout.len() > 1
                && *count == 1
                && (dst.role.is_team_weapon() || ebps_path.contains("/team_weapons/"));
            let types = if team_gun { &mut gun_types } else { &mut men_types };
            types.get_or_insert_with(|| crate::combat::suppression_profile::unit_types(&ebps.root));
            entities.push((
                *count,
                ebps.root
                    .get_path(&["cost_ext", "time_cost", "cost", "manpower"])
                    .and_then(RgdValue::as_f32)
                    .unwrap_or(0.0),
                ebps.root
                    .get_path(&["cost_ext", "time_cost", "time_seconds"])
                    .and_then(RgdValue::as_f32)
                    .unwrap_or(0.0),
                ebps_stem.clone(),
                team_gun,
            ));
            let own_weapon = spawn_primary_weapon(
                vfs,
                idx,
                &ebps.root,
                sbps_path.split('/').nth(3).unwrap_or(""),
            );
            if ebps_path.contains("/soldiers/") {
                if let Some((w, hp)) = &own_weapon {
                    soldier_weapons.push((*count, w.to_ascii_lowercase(), *hp));
                }
            } else {
                all_soldiers = false;
            }
            if (primary_weapon_name.is_none() || (team_gun && !primary_is_team_gun))
                && let Some((w, hp)) = own_weapon
            {
                primary_weapon_name = Some(w);
                primary_hardpoint = hp;
                primary_is_team_gun = team_gun;
            }

            // For team weapons (loadout.len() > 1), the crew entry (count > 1) holds model HP & speed;
            // for single-entry squads (infantry & vehicles), the sole entry holds everything.
            let is_body_entry = loadout.len() == 1 || *count > 1;
            if is_body_entry && !applied_body {
                applied_body = true;
                crew_models = *count;
                apply_entity_body_stats(&ebps.root, dst, is_vehicle);
            } else if !applied_body {
                crew_models = *count;
            }
        }

        // Milestone 63 (BUG-203, BUG-204): what a foot squad's soldiers hold when fielded.
        // The squad's weapon is the one most of its soldier entities carry (first listed on
        // a tie); the others keep their own (an officer's pistol beside four MP 40). The
        // first entity's weapon used to arm every soldier: five Lugers for an Assault
        // Officer squad. Spawn slot items come on top, each in one soldier's hands.
        if !is_vehicle && !dst.role.is_team_weapon() && all_soldiers && !soldier_weapons.is_empty()
        {
            let mut tally: Vec<(String, u32, u8)> = Vec::new();
            for (n, stem, hp) in &soldier_weapons {
                match tally.iter_mut().find(|t| &t.0 == stem) {
                    Some(t) => t.1 += n,
                    None => tally.push((stem.clone(), *n, *hp)),
                }
            }
            let most = tally.iter().map(|t| t.1).max().unwrap_or(0);
            let main = tally.iter().position(|t| t.1 == most).unwrap_or(0);
            primary_weapon_name = Some(tally[main].0.clone());
            primary_hardpoint = tally[main].2;
            let decode = |stem: &str| {
                let path = idx.weapons.get(stem)?;
                let mut w = WeaponStats::default();
                patch_weapon_from_rgd(vfs, path, &mut w, false);
                Some(w)
            };
            for (i, (stem, n, _)) in tally.iter().enumerate() {
                if i == main {
                    continue;
                }
                if let Some(weapon) = decode(stem) {
                    dst.spawn_weapons.push(SpawnWeapon {
                        weapon,
                        carriers: *n,
                        slots: 0,
                        drop_rate: 0.0,
                    });
                }
            }
            let race = sbps_path.split('/').nth(3).unwrap_or("");
            let mut items: Vec<(String, u32, u8, f32)> = Vec::new();
            for (stem, size, drop) in crate::vehicles::vehicle_secondary_weapons::spawn_slot_items(vfs, idx, &sbps.root, race) {
                match items.iter_mut().find(|t| t.0 == stem) {
                    Some(t) => {
                        t.1 += 1;
                        t.2 = t.2.saturating_add(size);
                        t.3 = t.3.max(drop);
                    }
                    None => items.push((stem, 1, size, drop)),
                }
            }
            for (stem, carriers, slots, drop_rate) in items {
                if let Some(weapon) = decode(&stem) {
                    dst.spawn_weapons.push(SpawnWeapon {
                        weapon,
                        carriers,
                        slots,
                        drop_rate,
                    });
                }
            }
            dst.weapon_slots = sbps
                .root
                .get_path(&["squad_item_slot_ext", "num_slots"])
                .and_then(RgdValue::as_f32)
                .map(|n| n.clamp(0.0, 255.0) as u8);
        }

        // Live squad size: every soldier the loadout spawns, the team gun not counted
        // (officer squads list their officer and their men as separate entities).
        let soldiers: u32 = entities.iter().filter(|e| !e.4).map(|e| e.0).sum();
        if soldiers > 0 {
            dst.models = soldiers;
        } else if crew_models > 0 {
            dst.models = crew_models;
        }
        // Milestone 63 (BUG-210): with every loadout entity read, the price is the sum
        // of their `cost_ext`, zero and half manpower included. A fuel or manpower of 0
        // used to keep the role placeholder (the 45 mm M-42 "cost" 90 fuel, a Goliath
        // 380 manpower and 140 fuel), and 337.5 manpower was rounded to 338.
        if entities.len() == loadout.len() {
            dst.cost_mp = total_mp;
            dst.cost_mun = total_mun;
            dst.cost_fuel = total_fuel;
        } else {
            if total_mp >= 50.0 {
                dst.cost_mp = total_mp.round();
            }
            if total_mun > 0.0 {
                dst.cost_mun = total_mun.round();
            }
            if total_fuel > 0.0 {
                dst.cost_fuel = total_fuel.round();
            }
        }
        // BUG-145 (M58): a retail population of zero is a value too (Goliath, ZiS-6 supply
        // truck, Commando glider); it used to keep the role placeholder's (14 for a Goliath).
        if total_pop >= 1.0 || !entities.is_empty() {
            dst.popcap = total_pop.round() as u32;
        }
        // The retail build time, inside the Milestone 58 clamp (emplaced guns author their
        // 210-270 s field construction time there; the production queue caps it at 90 s).
        // Milestone 63 (BUG-210): a fully read loadout with no build time keeps none.
        if total_time >= 2.0 {
            dst.build_time_secs = total_time.clamp(6.0, 90.0);
        } else if entities.len() == loadout.len() {
            dst.build_time_secs = total_time.max(0.0);
        }
        // Retail reinforcement (Milestone 36): one soldier of the squad's body entity (the
        // first non-gun entity with more than one model, else the first non-gun entity)
        // costs its `cost_ext` manpower times `squad_reinforce_ext` `cost_percentage` and
        // takes its `time_seconds` times `time_percentage`. No `squad_reinforce_ext` (every
        // vehicle) or an emplacement body: it cannot reinforce.
        let pct = |k: &str| {
            sbps.root
                .get_path(&["squad_reinforce_ext", "time_cost_percentage", k])
                .and_then(RgdValue::as_f32)
        };
        let body = entities
            .iter()
            .filter(|e| !e.4)
            .find(|e| e.0 > 1)
            .or_else(|| entities.iter().find(|e| !e.4));
        match (pct("cost_percentage"), pct("time_percentage"), body) {
            (Some(cp), tp, Some(b)) if !b.3.contains("emplacement") => {
                dst.reinforce_cost_mp = (b.1 * cp).round().max(0.0);
                dst.reinforce_time_per_model_secs = (b.2 * tp.unwrap_or(1.0)).max(0.0);
            }
            _ => {
                dst.reinforce_cost_mp = 0.0;
                dst.reinforce_time_per_model_secs = 0.0;
            }
        }

        // The gun entity (`count == 1`) holds the carriage `moving_ext`. The crew body
        // (`count > 1`) was applied above and does not (BUG-117). Only towed anti-tank
        // guns roll on a carriage: an MG42 or mortar entity authors `speed_max` 0 and
        // `acceleration` -1, and its crew keeps infantry motion.
        //
        // Milestone 63 (BUG-211): the same holds for every gun the archive gives a
        // carriage (a `speed_max` and a `rotation_rate` under 200 deg/s), whatever its
        // role: the 120 mm mortar, the pack howitzer, the leIG 18 and the Land Mattress
        // roll at 3.6 m/s and turn at 75 deg/s; they used to walk and turn like riflemen.
        if let Some(gun) = entities.iter().find(|e| e.4)
            && let Some(ebps) = idx.ebps.get(&gun.3).and_then(|path| read_rgd(vfs, path))
        {
            let num = |k: &str| {
                ebps.root
                    .get_path(&["moving_ext", k])
                    .and_then(RgdValue::as_f32)
                    .unwrap_or(0.0)
            };
            let carriage = num("speed_max") > 0.5 && (1.0..200.0).contains(&num("rotation_rate"));
            if dst.role == SquadRole::AtGun || carriage {
                apply_at_gun_carriage(&ebps.root, dst);
            }
        }

        if let Some(w_stem) = primary_weapon_name
            && let Some(w_path) = idx.weapons.get(&w_stem.to_ascii_lowercase())
        {
            patch_weapon_from_rgd(vfs, w_path, &mut dst.weapon, is_vehicle);
        }

        let men = men_types.or_else(|| gun_types.clone()).unwrap_or_default();
        dst.suppression = crate::combat::suppression_profile::SuppressionProfile::read(
            &sbps.root,
            gun_types.as_ref().unwrap_or(&men),
            &men,
        );
    }

    // 4. Parse real Veterancy XP thresholds & rank 1..=5 stat modifiers from squad_veterancy_ext!
    // A squad the archive gives no ranks (Goliath, WC54 ambulance, glider) has none.
    dst.vet_ranks = parse_squad_veterancy_on(&sbps.root, ucs, primary_hardpoint);

    true
}

/// Carriage rates on the gun entity. Relic stores `-1` for "use the default" on the
/// ZiS-3 and the M1 57 mm; those become the Pak 40's 3.0 / 4.0. `rotation_rate_stand`
/// (870, deployed traverse) is not the carriage turn.
fn apply_at_gun_carriage(root: &RgdTable, dst: &mut UnitBlueprintStats) {
    if let Some(spd) = root
        .get_path(&["moving_ext", "speed_max"])
        .and_then(RgdValue::as_f32)
        && spd > 0.5
    {
        dst.speed = spd;
    }
    match root
        .get_path(&["moving_ext", "acceleration"])
        .and_then(RgdValue::as_f32)
    {
        Some(a) if (0.05..40.0).contains(&a) => dst.acceleration = a,
        Some(a) if a < 0.0 => dst.acceleration = 3.0,
        _ => {}
    }
    match root
        .get_path(&["moving_ext", "deceleration"])
        .and_then(RgdValue::as_f32)
    {
        Some(d) if (0.05..60.0).contains(&d) => dst.deceleration = d,
        Some(d) if d < 0.0 => dst.deceleration = 4.0,
        _ => {}
    }
    if let Some(rate) = root
        .get_path(&["moving_ext", "rotation_rate"])
        .and_then(RgdValue::as_f32)
        && (1.0..200.0).contains(&rate)
    {
        dst.rotation_rate_deg = rate;
    }
}

fn apply_entity_body_stats(root: &RgdTable, dst: &mut UnitBlueprintStats, is_vehicle: bool) {
    if let Some(health) = root.get("health_ext").and_then(RgdValue::as_table) {
        if let Some(hp) = health.get("hitpoints").and_then(RgdValue::as_f32)
            && hp > 10.0
        {
            dst.hp_per_model = hp;
        }
        // Milestone 63 (BUG-212): a vehicle's authored armour of 0 is a value (the
        // Goliath has none at all, the Commando glider none behind); it used to keep the
        // role placeholder (a Goliath fought with a light tank's 234 / 90).
        if let Some(arm) = health.get("armor").and_then(RgdValue::as_f32)
            && (arm > 0.0 || (is_vehicle && arm == 0.0))
        {
            dst.armor_front = arm;
        }
        if let Some(rarm) = health.get("rear_armor").and_then(RgdValue::as_f32) {
            if rarm > 0.0 || (is_vehicle && rarm == 0.0) {
                dst.armor_rear = rarm;
            }
        } else if !is_vehicle {
            dst.armor_rear = dst.armor_front;
        }
        if let Some(ts) = health.get("target_size").and_then(RgdValue::as_f32)
            && ts > 0.0
        {
            dst.target_size = ts;
        }
    }
    if let Some(spd) = root
        .get_path(&["moving_ext", "speed_max"])
        .and_then(RgdValue::as_f32)
        && spd > 0.5
    {
        dst.speed = spd;
    }
    // Zero or absurd relic values keep the authentic fallback set by `apply_authentic_motion`.
    if let Some(accel) = root
        .get_path(&["moving_ext", "acceleration"])
        .and_then(RgdValue::as_f32)
        && (0.05..40.0).contains(&accel)
    {
        dst.acceleration = accel;
    }
    if let Some(decel) = root
        .get_path(&["moving_ext", "deceleration"])
        .and_then(RgdValue::as_f32)
        && (0.05..60.0).contains(&decel)
    {
        dst.deceleration = decel;
    }
    if let Some(rate) = root
        .get_path(&["moving_ext", "rotation_rate"])
        .and_then(RgdValue::as_f32)
        && (1.0..1500.0).contains(&rate)
    {
        dst.rotation_rate_deg = rate;
    }
    if let Some(vis) = root
        .get_path(&["sight_ext", "sight_package", "outer_radius"])
        .and_then(RgdValue::as_f32)
        && vis > 10.0
    {
        dst.vision_radius = vis;
    }
}

/// The modeled weapon of an entity: the first named weapon in `combat_ext.hardpoints`,
/// with its 1-based hardpoint number (the `hardpoint_NN` veterancy modifiers aim at).
pub(crate) fn extract_primary_weapon(root: &RgdTable) -> Option<(String, u8)> {
    let hardpoints = root
        .get_path(&["combat_ext", "hardpoints"])
        .and_then(RgdValue::as_table)?;
    for (hp_index, hp_entry) in hardpoints.entries.iter().enumerate() {
        let hp_num = u8::try_from(hp_index + 1).unwrap_or(u8::MAX);
        let Some(hp_tbl) = hp_entry.value.as_table() else {
            continue;
        };
        let Some(wt) = hp_tbl.get("weapon_table").and_then(RgdValue::as_table) else {
            continue;
        };
        for w_entry in &wt.entries {
            if let Some(w_tbl) = w_entry.value.as_table()
                && let Some(w_name) = w_tbl.get("weapon").and_then(RgdValue::as_str)
                && !w_name.is_empty()
            {
                return Some((w_name.to_string(), hp_num));
            }
        }
    }
    None
}

/// [`extract_primary_weapon`] of the entity as it takes the field: a spawn upgrade's gun
/// replaces the one on its hardpoint (Milestone 69, BUG-280: the Sd.Kfz. 222's 2 cm KwK 38).
fn spawn_primary_weapon(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    root: &RgdTable,
    race: &str,
) -> Option<(String, u8)> {
    let own = extract_primary_weapon(root);
    let fitted = crate::vehicles::vehicle_secondary_weapons::spawn_upgrade_weapons(vfs, idx, root, race).fitted;
    match own {
        Some((w, hp)) => Some((
            fitted.into_iter().find(|f| f.0 == hp).map_or(w, |f| f.1),
            hp,
        )),
        None => fitted.into_iter().next().map(|(hp, w)| (w, hp)),
    }
}

fn assign_nmf(tbl: &RgdTable, near: &mut f32, mid: &mut f32, far: &mut f32) {
    if let Some(n) = tbl.get("near").and_then(RgdValue::as_f32) {
        *near = n.max(0.0);
    }
    if let Some(m) = tbl.get("mid").and_then(RgdValue::as_f32) {
        *mid = m.max(0.0);
    }
    if let Some(f) = tbl.get("far").and_then(RgdValue::as_f32) {
        *far = f.max(0.0);
    }
}

/// `weapon_bag.cover_table` over the retail rifle rows.
pub(crate) fn read_cover_table(wb: &RgdTable) -> WeaponCoverTable {
    read_cover_table_over(wb, default_cover_table())
}

fn read_cover_table_over(wb: &RgdTable, base: WeaponCoverTable) -> WeaponCoverTable {
    let mut out = base;
    let Some(table) = wb.get("cover_table").and_then(RgdValue::as_table) else {
        return out;
    };
    for (key, row) in [
        ("tp_heavy", &mut out.heavy),
        ("tp_light", &mut out.light),
        ("tp_garrison_cover", &mut out.garrison),
        ("tp_negative", &mut out.negative),
    ] {
        if let Some(t) = table.get(key).and_then(RgdValue::as_table) {
            *row = read_cover_row(t, *row);
        }
    }
    out
}

/// Every `weapon_bag.target_type_table` row: what the weapon does to one unit type.
pub(crate) fn read_target_rows(wb: &RgdTable) -> Vec<crate::combat::structure_armor::StructureRow> {
    let Some(table) = wb.get("target_type_table").and_then(RgdValue::as_table) else {
        return Vec::new();
    };
    table
        .entries
        .iter()
        .filter_map(|entry| {
            let row = entry.value.as_table()?;
            let unit_type = row
                .get("unit_type")
                .and_then(RgdValue::as_str)?
                .to_ascii_lowercase();
            let m = |leaf: &str| {
                row.get_path(&["weapon_multipliers", leaf])
                    .and_then(RgdValue::as_f32)
                    .filter(|v| *v >= 0.0 && v.is_finite())
                    .unwrap_or(1.0)
            };
            Some(crate::combat::structure_armor::StructureRow {
                accuracy: m("accuracy_multiplier"),
                damage: m("damage_multiplier"),
                penetration: m("penetration_multiplier"),
                unit_type,
            })
        })
        .collect()
}

fn read_cover_row(tbl: &RgdTable, fallback: CoverMods) -> CoverMods {
    CoverMods {
        accuracy_multiplier: tbl
            .get("accuracy_multiplier")
            .and_then(RgdValue::as_f32)
            .unwrap_or(fallback.accuracy_multiplier)
            .max(0.0),
        damage_multiplier: tbl
            .get("damage_multiplier")
            .and_then(RgdValue::as_f32)
            .unwrap_or(fallback.damage_multiplier)
            .max(0.0),
        suppression_multiplier: tbl
            .get("suppression_multiplier")
            .and_then(RgdValue::as_f32)
            .unwrap_or(fallback.suppression_multiplier)
            .max(0.0),
    }
}

pub(crate) fn patch_weapon_from_rgd(
    vfs: &Vfs,
    path: &str,
    dst: &mut WeaponStats,
    is_vehicle: bool,
) {
    let Some(rgd) = read_rgd(vfs, path) else {
        return;
    };
    let Some(wb) = rgd.root.get("weapon_bag").and_then(RgdValue::as_table) else {
        return;
    };
    if let Some(n) = wb.get("name").and_then(RgdValue::as_str)
        && !n.is_empty()
    {
        dst.name = n.to_string();
    }
    if let Some(dmg) = wb.get("damage").and_then(RgdValue::as_table) {
        let mn = dmg.get("min").and_then(RgdValue::as_f32).unwrap_or(0.0);
        let mx = dmg.get("max").and_then(RgdValue::as_f32).unwrap_or(0.0);
        let avg = if mn > 0.0 && mx > 0.0 {
            (mn + mx) * 0.5
        } else {
            mx.max(mn)
        };
        if avg > 0.0 {
            dst.damage = avg;
        }
    }
    if let Some(rng) = wb.get("range").and_then(RgdValue::as_table) {
        let max_r = rng
            .get("max")
            .and_then(RgdValue::as_f32)
            .unwrap_or(dst.range_far);
        if max_r > 5.0 {
            let dist_tbl = rng.get("distance").and_then(RgdValue::as_table);
            let near_raw = dist_tbl
                .and_then(|t| t.get("near"))
                .and_then(RgdValue::as_f32);
            let mid_raw = dist_tbl
                .and_then(|t| t.get("mid"))
                .and_then(RgdValue::as_f32);
            let far_raw = dist_tbl
                .and_then(|t| t.get("far"))
                .and_then(RgdValue::as_f32);
            // Missing or non-positive near/far keep the historical fallback spacing.
            // A negative mid is the retail `-1` sentinel, not a missing key.
            let rn = near_raw.filter(|&v| v > 0.0).unwrap_or(max_r * 0.25);
            let authored_far = far_raw.filter(|&v| v > 0.0).unwrap_or(max_r);
            let authored_mid = match mid_raw {
                Some(v) if v < 0.0 => v,
                Some(v) if v > 0.0 => v,
                _ => max_r * 0.60,
            };
            let (rn, mut rm, mut rf) = fixup_distance_breakpoints(rn, authored_mid, authored_far);
            let retail_mid = matches!(mid_raw, Some(v) if v < 0.0);
            let retail_far = matches!(
                (near_raw, far_raw),
                (Some(near), Some(far)) if far > 0.0 && near > 0.0 && far < near
            );
            // Positive authored curves keep the historical 0.5 m spacing so loaded
            // stats do not shift. Retail fixups (mid < 0, far < near) are left as written.
            if !retail_mid {
                rm = rm.max(rn + 0.5);
            }
            if !retail_mid && !retail_far {
                rf = rf.max(rm + 0.5);
            }
            dst.range_near = rn;
            dst.range_mid = rm;
            // `range.max` is how far the weapon fires; `distance.far` only starts the far
            // accuracy band (retail MP40 / Sten 35 m with a 30 m band, Stuart 40 / 30 m,
            // Tiger and King Tiger 88 mm 45 / 40 m).
            if max_r > rf + 0.01 && far_raw.is_some_and(|v| v > 0.0) {
                dst.range_far = max_r;
                dst.range_far_band = rf;
            } else {
                dst.range_far = rf;
                dst.range_far_band = 0.0;
            }
        }
    }
    if let Some(acc) = wb.get("accuracy").and_then(RgdValue::as_table) {
        // Milestone 48: mortars and light artillery author accuracy 0 / 0 / 0: every shell
        // lands by its scatter ellipse, never by a direct-hit roll. The GrW 34 mortar
        // half-track (`grw34_81mm_mortar_halftrack_mp`) kept the fallback's 0.68 / 0.52 /
        // 0.36 and, not marked a mortar, fired its 81 mm shell like a direct-fire gun.
        let authored_zero = ["near", "mid", "far"]
            .iter()
            .all(|k| acc.get(k).and_then(RgdValue::as_f32) == Some(0.0));
        let indirect_path = path.contains("/mortar/")
            || path.contains("/light_artillery/")
            || path.contains("/artillery/");
        if authored_zero && indirect_path {
            (dst.acc_near, dst.acc_mid, dst.acc_far) = (0.0, 0.0, 0.0);
            if path.contains("/mortar/") {
                dst.is_mortar = true;
            }
        }
        if let Some(n) = acc.get("near").and_then(RgdValue::as_f32)
            && n > 0.0
        {
            dst.acc_near = n;
        }
        if let Some(m) = acc.get("mid").and_then(RgdValue::as_f32)
            && m > 0.0
        {
            dst.acc_mid = m;
        }
        if let Some(f) = acc.get("far").and_then(RgdValue::as_f32)
            && f > 0.0
        {
            dst.acc_far = f;
        }
    }
    if let Some(pen) = wb.get("penetration").and_then(RgdValue::as_table) {
        if let Some(n) = pen.get("near").and_then(RgdValue::as_f32)
            && n > 0.0
        {
            dst.pen_near = n;
        }
        if let Some(m) = pen.get("mid").and_then(RgdValue::as_f32)
            && m > 0.0
        {
            dst.pen_mid = m;
        }
        if let Some(f) = pen.get("far").and_then(RgdValue::as_f32)
            && f > 0.0
        {
            dst.pen_far = f;
        }
    }
    if let Some(rel) = wb.get("reload").and_then(RgdValue::as_table) {
        if let Some(dur) = rel.get("duration").and_then(RgdValue::as_table) {
            let mn = dur.get("min").and_then(RgdValue::as_f32).unwrap_or(0.0);
            let mx = dur.get("max").and_then(RgdValue::as_f32).unwrap_or(0.0);
            let avg = (mn + mx) * 0.5;
            dst.reload_spread_secs = ((mx - mn) * 0.5).max(0.0);
            // Milestone 48: an authored zero is the retail value, not a missing one (the
            // GrW 34 and M21 mortar half-tracks and the rocket launchers' no-fire weapons
            // author `reload 0` and kept a made-up 3-6.5 s).
            if avg > 0.2 || dur.get("max").is_some() {
                dst.reload_secs = avg.max(0.0);
            }
        }
        if let Some(freq) = rel.get("frequency").and_then(RgdValue::as_table) {
            let mn = freq.get("min").and_then(RgdValue::as_f32).unwrap_or(0.0);
            let mx = freq.get("max").and_then(RgdValue::as_f32).unwrap_or(0.0);
            let avg = ((mn + mx) * 0.5).round() as u32;
            dst.mag_size = avg + 1;
        }
        if let Some(mult) = rel.get("duration_multiplier").and_then(RgdValue::as_table) {
            assign_nmf(
                mult,
                &mut dst.reload_mult_near,
                &mut dst.reload_mult_mid,
                &mut dst.reload_mult_far,
            );
        }
    }
    if let Some(cd) = wb.get("cooldown").and_then(RgdValue::as_table) {
        if let Some(dur) = cd.get("duration").and_then(RgdValue::as_table) {
            let mn = dur.get("min").and_then(RgdValue::as_f32).unwrap_or(0.0);
            let mx = dur.get("max").and_then(RgdValue::as_f32).unwrap_or(0.0);
            let avg = (mn + mx) * 0.5;
            dst.cooldown_spread_secs = ((mx - mn) * 0.5).max(0.0);
            if avg > 0.05 {
                dst.cooldown_secs = avg;
            } else if dst.reload_secs > 0.5
                && dst.mag_size <= 1
                && !dst.is_mortar
                && !path.contains("/mortar/")
            {
                // Single-shot guns (tank cannons, AT guns, launchers: `reload/frequency 0`)
                // author 0 cooldown and reload after every shot. The fire path always takes
                // the reload cycle for them; the cooldown only stands in for the reload on
                // the paths that read a bare shot cycle (building and ground attacks).
                // Autocannons with a magazine (Luchs KwK 38: `reload/frequency 8`, 9 rounds,
                // 0.25 s fire aim) keep their 0.0 cooldown: a rapid string of shots, then
                // the reload.
                dst.cooldown_secs = dst.reload_secs;
            } else {
                // Milestone 47: crewed mortars author no cooldown (the reload after every
                // shell is the wait), so a built-in fallback cooldown must not survive the
                // patch (the HM-38 kept a made-up 6.5 s and fired every 18.5 s).
                // Milestone 48: the same for every weapon with a magazine: the British
                // sniper's Boys AT rifle (`cooldown 0`, 5 shots a clip) kept a made-up 3.2 s
                // cooldown and fired 21% slower than retail.
                dst.cooldown_secs = 0.0;
            }
        }
        if let Some(mult) = cd.get("duration_multiplier").and_then(RgdValue::as_table) {
            assign_nmf(
                mult,
                &mut dst.cd_mult_near,
                &mut dst.cd_mult_mid,
                &mut dst.cd_mult_far,
            );
        }
    }
    if let Some(aim) = wb.get("aim").and_then(RgdValue::as_table) {
        if let Some(fat) = aim.get("fire_aim_time").and_then(RgdValue::as_table) {
            let mn = fat.get("min").and_then(RgdValue::as_f32).unwrap_or(0.0);
            let mx = fat.get("max").and_then(RgdValue::as_f32).unwrap_or(mn);
            dst.aim_time_secs = ((mn + mx) * 0.5).max(0.0);
            dst.aim_time_spread_secs = ((mx - mn) * 0.5).max(0.0);
        }
        if let Some(rat) = aim.get("ready_aim_time").and_then(RgdValue::as_table) {
            let mn = rat.get("min").and_then(RgdValue::as_f32).unwrap_or(0.0);
            let mx = rat.get("max").and_then(RgdValue::as_f32).unwrap_or(mn);
            dst.ready_aim_time_secs = ((mn + mx) * 0.5).max(0.0);
        }
        if let Some(mult) = aim.get("aim_time_multiplier").and_then(RgdValue::as_table) {
            assign_nmf(
                mult,
                &mut dst.aim_mult_near,
                &mut dst.aim_mult_mid,
                &mut dst.aim_mult_far,
            );
        }
    }
    if let Some(fire) = wb.get("fire").and_then(RgdValue::as_table) {
        if let Some(wind) = fire.get("wind_up").and_then(RgdValue::as_f32) {
            dst.wind_up_secs = wind.max(0.0);
        }
        if let Some(wind) = fire.get("wind_down").and_then(RgdValue::as_f32) {
            dst.wind_down_secs = wind.max(0.0);
        }
    }
    if let Some(burst) = wb.get("burst").and_then(RgdValue::as_table) {
        if burst
            .get("can_burst")
            .and_then(RgdValue::as_bool)
            .unwrap_or(false)
        {
            let d_mn = burst
                .get_path(&["duration", "min"])
                .and_then(RgdValue::as_f32)
                .unwrap_or(0.0);
            let d_mx = burst
                .get_path(&["duration", "max"])
                .and_then(RgdValue::as_f32)
                .unwrap_or(d_mn);
            let rof_mn = burst
                .get_path(&["rate_of_fire", "min"])
                .and_then(RgdValue::as_f32)
                .unwrap_or(0.0);
            let rof_mx = burst
                .get_path(&["rate_of_fire", "max"])
                .and_then(RgdValue::as_f32)
                .unwrap_or(rof_mn);
            let dur_avg = ((d_mn + d_mx) * 0.5).max(0.0);
            let rof_avg = ((rof_mn + rof_mx) * 0.5).max(0.0);
            dst.burst_duration_secs = dur_avg;
            dst.burst_duration_spread_secs = ((d_mx - d_mn) * 0.5).max(0.0);
            dst.burst_rate_of_fire = rof_avg;
            // Burst length is its own term in the shot cycle. Do not fold it into cooldown.
            let bullets = (dur_avg * rof_avg).round().max(1.0);
            dst.rounds_per_burst = bullets as u32;
            // Range curves on the burst (Milestone 46, JD: "fire rate on german pioneers
            // is super low"): without them every MP40 burst lasted the full 2.1 s at any
            // range, stretching the Pioneer cycle to 5.3 s at 30 m (retail 3.7 s).
            if let Some(mult) = burst
                .get("duration_multiplier")
                .and_then(RgdValue::as_table)
            {
                assign_nmf(
                    mult,
                    &mut dst.burst_dur_mult_near,
                    &mut dst.burst_dur_mult_mid,
                    &mut dst.burst_dur_mult_far,
                );
            }
            if let Some(mult) = burst
                .get("rate_of_fire_multiplier")
                .and_then(RgdValue::as_table)
            {
                assign_nmf(
                    mult,
                    &mut dst.burst_rof_mult_near,
                    &mut dst.burst_rof_mult_mid,
                    &mut dst.burst_rof_mult_far,
                );
            }
        } else {
            dst.rounds_per_burst = 1;
            dst.burst_duration_secs = 0.0;
            dst.burst_rate_of_fire = 0.0;
        }
    }
    dst.cover_table = read_cover_table_over(wb, dst.cover_table);
    if let Some(flag) = wb
        .get_path(&["behaviour", "point_blank"])
        .and_then(RgdValue::as_bool)
    {
        dst.point_blank = flag;
    }
    if let Some(mov) = wb.get("moving").and_then(RgdValue::as_table) {
        if let Some(am) = mov.get("accuracy_multiplier").and_then(RgdValue::as_f32) {
            dst.moving_acc_mult = am.clamp(0.0, 2.0);
        }
        if let Some(cm) = mov.get("cooldown_multiplier").and_then(RgdValue::as_f32)
            && cm > 0.0
        {
            // Milestone 48: retail LMGs fire faster on the move (Bren / Commando Bren /
            // Hetzer pintle `0.125`, BAR `0.1`); the old 0.25 floor halved that.
            dst.moving_cooldown_mult = cm.clamp(0.01, 4.0);
        }
        if let Some(bm) = mov.get("burst_multiplier").and_then(RgdValue::as_f32)
            && bm > 0.0
        {
            dst.moving_burst_mult = bm.clamp(0.1, 4.0);
        }
        if let Some(dis) = mov.get("disable_moving_firing").and_then(RgdValue::as_bool) {
            dst.disable_moving_firing = dis;
        }
    }
    // Retail HMGs author `suppression.amount` around ~1e-4 and multiply it by `target_type_table`
    // (`unit_type == "infantry"` -> `weapon_multipliers.suppression_multiplier`, typically 100.0).
    // Milestone 53 (BUG-092): the same infantry row's accuracy and damage multipliers.
    let infantry_row = |leaf: &str| {
        wb.get("target_type_table")
            .and_then(RgdValue::as_table)
            .and_then(|ttt| {
                ttt.entries.iter().find_map(|entry| {
                    let row = entry.value.as_table()?;
                    let ut = row.get("unit_type").and_then(RgdValue::as_str)?;
                    ut.eq_ignore_ascii_case("infantry")
                        .then(|| {
                            row.get_path(&["weapon_multipliers", leaf])
                                .and_then(RgdValue::as_f32)
                        })
                        .flatten()
                        .filter(|v| *v >= 0.0 && v.is_finite())
                })
            })
    };
    dst.infantry_acc_mult = infantry_row("accuracy_multiplier").unwrap_or(1.0);
    dst.infantry_dmg_mult = infantry_row("damage_multiplier").unwrap_or(1.0);
    let infantry_supp_mult = wb
        .get("target_type_table")
        .and_then(RgdValue::as_table)
        .and_then(|ttt| {
            ttt.entries.iter().find_map(|entry| {
                let row = entry.value.as_table()?;
                let ut = row.get("unit_type").and_then(RgdValue::as_str)?;
                if ut.eq_ignore_ascii_case("infantry") {
                    row.get_path(&["weapon_multipliers", "suppression_multiplier"])
                        .and_then(RgdValue::as_f32)
                        .filter(|&v| v > 0.0)
                } else {
                    None
                }
            })
        })
        .unwrap_or(1.0);
    if let Some(supp) = wb
        .get_path(&["suppression", "amount"])
        .and_then(RgdValue::as_f32)
    {
        // Retail rifles, SMGs, carbines, LMGs, snipers and tank guns author `0.0`: they
        // never suppress, so a zero overwrites the offline fallback as well.
        dst.suppression_per_shot = supp.max(0.0) * infantry_supp_mult;
    }
    // Accuracy / damage against suppressed and pinned soldiers. Two retail weapons author
    // an all-zero row (an unused table); only positive values replace the defaults.
    for (key, field, acc) in [
        ("target_suppressed_multipliers", 0usize, true),
        ("target_suppressed_multipliers", 1, false),
        ("target_pinned_multipliers", 2, true),
        ("target_pinned_multipliers", 3, false),
    ] {
        let leaf = if acc {
            "accuracy_multiplier"
        } else {
            "damage_multiplier"
        };
        if let Some(v) = wb
            .get_path(&["suppression", key, leaf])
            .and_then(RgdValue::as_f32)
            .filter(|v| *v > 0.0 && v.is_finite())
        {
            match field {
                0 => dst.target_suppressed_acc_mult = v,
                1 => dst.target_suppressed_dmg_mult = v,
                2 => dst.target_pinned_acc_mult = v,
                _ => dst.target_pinned_dmg_mult = v,
            }
        }
    }
    // Milestone 52 (BUG-081): the share of suppression a yellow / red squad still takes.
    for (key, pinned) in [
        ("target_suppressed_multipliers", false),
        ("target_pinned_multipliers", true),
    ] {
        if let Some(v) = wb
            .get_path(&["suppression", key, "suppression_multiplier"])
            .and_then(RgdValue::as_f32)
            .filter(|v| *v >= 0.0 && v.is_finite())
        {
            if pinned {
                dst.target_pinned_supp_mult = v;
            } else {
                dst.target_suppressed_supp_mult = v;
            }
        }
    }
    // Milestone 52: a blast's own suppression bands (`area_effect.suppression`).
    for (i, band) in ["near", "mid", "far"].into_iter().enumerate() {
        if let Some(v) = wb
            .get_path(&["area_effect", "suppression", band])
            .and_then(RgdValue::as_f32)
            .filter(|v| v.is_finite())
        {
            dst.aoe_suppression[i] = v.max(0.0);
        }
    }
    if let Some(nr) = wb
        .get_path(&["suppression", "nearby_suppression_radius"])
        .and_then(RgdValue::as_f32)
    {
        // Milestone 63 (BUG-208): an authored 0 is "no nearby suppression" (the Puma's
        // gun, the M3 grease gun); it used to keep the role placeholder's 10 or 12 m.
        if nr.is_finite() {
            dst.nearby_suppression_radius = nr.max(0.0);
        }
    }
    if let Some(nm) = wb
        .get_path(&["suppression", "nearby_suppression_multiplier"])
        .and_then(RgdValue::as_f32)
        && nm > 0.0
    {
        dst.nearby_suppression_mult = nm;
    }
    if let Some(share) = crate::combat::weapon_cycle::deflection_share(wb) {
        dst.deflection_damage_multiplier = share;
    }
    dst.aoe_friendly = read_friendly_bands(wb).or(dst.aoe_friendly);
    // Milestone 63 (BUG-206): the blast radius is the weapon's own
    // `area_effect.area_info.radius`, for every weapon. It used to be read only for vehicle
    // weapons, from `outer_radius`, and floored at 2.5 m: a tank destroyer's 0.5 m
    // armour-piercing round splashed like a medium tank's shell, the IS-2 kept 3 m of its
    // 5, and mortars and howitzers kept their role placeholder.
    if let Some(r) = wb
        .get_path(&["area_effect", "area_info", "radius"])
        .and_then(RgdValue::as_f32)
        .filter(|r| r.is_finite())
    {
        dst.aoe_radius = r.max(0.0);
    }
    if let Some(ae) = wb.get("area_effect").and_then(RgdValue::as_table) {
        dst.aoe = parse_aoe_profile(ae, dst.aoe);
    }
    // Milestone 70 (BUG-288): structures.
    let bands = |key: &str, fallback: f32| {
        ["near", "mid", "far"].map(|b| {
            wb.get_path(&["area_effect", key, b])
                .and_then(RgdValue::as_f32)
                .filter(|v| v.is_finite())
                .unwrap_or(fallback)
        })
    };
    // Only a weapon with a blast needs its blast penetration.
    dst.structure = Default::default();
    if dst.aoe_radius > 0.0 {
        dst.structure.aoe_penetration = bands("aoe_penetration", 0.0);
        dst.structure.building_damage = bands("building_damage", 1.0);
    }
    dst.structure.rows = read_target_rows(wb)
        .into_iter()
        .filter(|r| crate::combat::structure_armor::STRUCTURE_TYPES.contains(&r.unit_type.as_str()))
        .collect();
    if let Some(trav) = wb
        .get_path(&["tracking", "normal", "speed_horizontal"])
        .and_then(RgdValue::as_f32)
    {
        dst.traverse_deg_per_sec = trav.max(0.0);
    }
    dst.snipe_health_frac = wb
        .get("damage")
        .and_then(RgdValue::as_table)
        .and_then(|d| sniped_health_share(d, 1.0))
        .unwrap_or(0.0);
    dst.attack_ground = wb
        .get_path(&["behaviour", "attack_ground_type"])
        .and_then(|v| v.as_i32().or_else(|| v.as_f32().map(|f| f as i32)))
        .map(|kind| kind != 0);
    dst.snipe_only = dst.snipe_health_frac > 0.0
        && wb
            .get_path(&["damage", "max"])
            .and_then(RgdValue::as_f32)
            .is_some_and(|d| d <= 0.0);
    dst.penetration_priority = wb
        .get_path(&["priority", "penetration"])
        .and_then(RgdValue::as_f32)
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
        .max(0.0);
    // Milestone 36: provenance, scatter and projectile flight.
    if let Some(stem) = path.rsplit('/').next().and_then(|f| f.strip_suffix(".rgd")) {
        dst.weapon_stem = stem.to_ascii_lowercase();
    }
    if let Some(sc) = wb.get("scatter").and_then(RgdValue::as_table) {
        let g = |k: &str| {
            sc.get(k)
                .and_then(RgdValue::as_f32)
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                .max(0.0)
        };
        dst.scatter_angle_deg = g("angle_scatter");
        dst.scatter_distance_max = g("distance_scatter_max");
        dst.scatter_distance_ratio = g("distance_scatter_ratio");
        dst.scatter_distance_offset = g("distance_scatter_offset");
        // Nothing for "no multiplier": grenades and charges author 0.
        let fog = |k: &str| Some(g(k)).filter(|v| *v > 0.0).unwrap_or(1.0);
        dst.scatter_fow_angle_mult = fog("fow_angle_multiplier");
        dst.scatter_fow_distance_mult = fog("fow_distance_multiplier");
    }
    if let Some(v) = wb
        .get("fx_tracer_speed")
        .and_then(RgdValue::as_f32)
        .filter(|v| *v > 0.0)
    {
        dst.tracer_speed = v;
    }
    if let Some(proj) = wb
        .get_path(&["projectile", "projectile"])
        .and_then(RgdValue::as_str)
        .filter(|p| !p.is_empty())
    {
        let proj = proj.to_ascii_lowercase();
        let ppath = format!("attrib/ebps/projectile/{proj}.rgd");
        if let Some(speed) = read_rgd(vfs, &ppath)
            .and_then(|r| {
                r.root
                    .get_path(&["projectile_ext", "speed"])
                    .and_then(RgdValue::as_f32)
            })
            .filter(|v| *v > 0.0)
        {
            dst.projectile_speed = speed;
        }
        dst.projectile_stem = proj;
    }
    // A tank's flamethrower (the KV-8's ATO-41) fires no shells. A towed anti-tank gun does,
    // whoever serves it: the commander guns (45 mm, PaK 43, M1 57 mm) had no cannon, and so
    // shot through houses and rolled hits as rifles do.
    let towed_gun = path.contains("/anti_tank_gun/")
        && !["canister", "barrage", "dummy"].iter().any(|k| path.contains(k));
    dst.is_cannon = (is_vehicle || towed_gun) && !path.contains("/flame_throwers/");
}

/// Retail `area_effect` bands (`distance`), damage multipliers (`damage`) and member cap
/// (`damage_max_members_per_squad`), relative to `area_info.radius`.
/// The health share at or below which a weapon's `soldier_sniped` critical kills the
/// soldier it hit: the `trigger_critical_action` under `t`, bounded by the
/// `required_health.health_range_max_percentage` of the `requirement_action`s around it
/// (none: any health). `None` when the weapon has no such critical.
fn sniped_health_share(t: &RgdTable, health_max: f32) -> Option<f32> {
    let kind = t.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
    if kind.ends_with("trigger_critical_action.lua") {
        return (t.get("critical").and_then(RgdValue::as_str) == Some("soldier_sniped"))
            .then_some(health_max);
    }
    let mut bound = health_max;
    if kind.ends_with("requirement_action.lua")
        && let Some(h) = t
            .get_path(&[
                "requirement_table",
                "required_health",
                "health_range_max_percentage",
            ])
            .and_then(RgdValue::as_f32)
    {
        bound = bound.min(h.clamp(0.0, 1.0));
    }
    t.entries
        .iter()
        .filter_map(|e| e.value.as_table())
        .filter_map(|sub| sniped_health_share(sub, bound))
        .reduce(f32::max)
}

/// What a thrown or dropped weapon's blast does by its own file, besides its damage.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BlastRows {
    /// `cover_table`.
    pub cover: WeaponCoverTable,
    /// `area_effect.damage_friendly` ([`WeaponStats::aoe_friendly`]).
    pub friendly: [f32; 3],
}

/// `area_effect.damage_friendly` of a `weapon_bag`, nothing where `has_friendly_fire` is off.
fn read_friendly_bands(wb: &RgdTable) -> Option<[f32; 3]> {
    let ae = wb.get("area_effect").and_then(RgdValue::as_table)?;
    if !ae.get("has_friendly_fire").and_then(RgdValue::as_bool)? {
        return Some([0.0; 3]);
    }
    let band = |b: &str| ae.get_path(&["damage_friendly", b]).and_then(RgdValue::as_f32);
    Some([band("near")?, band("mid")?, band("far")?].map(|v| v.max(0.0)))
}

fn parse_aoe_profile(ae: &RgdTable, fallback: AoeProfile) -> AoeProfile {
    let num = |path: &[&str]| ae.get_path(path).and_then(RgdValue::as_f32);
    let radius = num(&["area_info", "radius"])
        .or_else(|| num(&["area_info", "outer_radius"]))
        .filter(|r| *r > 0.05);
    let mut out = fallback;
    if let (Some(r), Some(n), Some(m), Some(f)) = (
        radius,
        num(&["distance", "near"]),
        num(&["distance", "mid"]),
        num(&["distance", "far"]),
    ) {
        out.near_frac = (n / r).clamp(0.0, 1.0);
        out.mid_frac = (m / r).clamp(out.near_frac, 1.0);
        // The Greyhound's far band (1.875 m) lies beyond its 1.75 m blast: the curve is cut off
        // at the radius on its way there (BUG-289).
        out.far_frac = (f / r).max(out.mid_frac);
    }
    if let (Some(n), Some(m), Some(f)) = (
        num(&["damage", "near"]),
        num(&["damage", "mid"]),
        num(&["damage", "far"]),
    ) && n > 1e-4
    {
        out.mid_mult = (m / n).clamp(0.0, 1.0);
        out.far_mult = (f / n).clamp(0.0, 1.0);
        // Milestone 63 (BUG-206): the centre share itself was dropped, so a mortar
        // shell (0.85) hit as hard as its nominal damage.
        out.near_mult = n.clamp(0.0, 10.0);
    }
    if let Some(cap) = ae
        .get("damage_max_members_per_squad")
        .and_then(|v| v.as_i32().or_else(|| v.as_f32().map(|f| f.round() as i32)))
    {
        out.max_members = cap;
    }
    out
}

/// Decode `squad_veterancy_ext` for a squad whose modeled weapon sits on combat hardpoint
/// `primary_hardpoint` (1-based, `hardpoint_01` = 1). Weapon modifiers aimed at any other
/// hardpoint (a coax MG, a second howitzer barrel slot) are not the modeled weapon's.
pub(crate) fn parse_squad_veterancy_on(
    root: &RgdTable,
    ucs: &UcsTable,
    primary_hardpoint: u8,
) -> Vec<VetRankModifiers> {
    let Some(vet_ext) = root.get("squad_veterancy_ext").and_then(RgdValue::as_table) else {
        return Vec::new();
    };
    let Some(race_list) = vet_ext.get("race_list").and_then(RgdValue::as_table) else {
        return Vec::new();
    };
    // Retail OKW squads (Kubelwagen, Luchs, Volksgrenadiers…) author two
    // `race_list` entries: a legacy 3-rank table and the live 5-rank OKW table
    // (patch 4.0.24336.0). The entry with the most ranks is the one the game
    // uses, so pick it instead of the first.
    let mut best: Vec<VetRankModifiers> = Vec::new();
    for entry in &race_list.entries {
        let Some(race_tbl) = entry.value.as_table() else {
            continue;
        };
        let Some(rank_info) = race_tbl
            .get_path(&["info", "veterancy_rank_info"])
            .and_then(RgdValue::as_table)
        else {
            continue;
        };
        let mut out = Vec::new();
        let mut rank_num = 0u8;
        for rv in rank_info.get_all("veterancy_rank") {
            let Some(rt) = rv.as_table() else {
                continue;
            };
            rank_num += 1;
            let mut mods = VetRankModifiers {
                rank: rank_num,
                xp_required: rt
                    .get("experience_value")
                    .and_then(RgdValue::as_f32)
                    .unwrap_or(0.0),
                label: rt
                    .get("screen_name")
                    .and_then(|v| resolve_ucs_val(ucs, v))
                    .unwrap_or_default(),
                ..Default::default()
            };
            // Only the action lists the engine runs on promotion; never the screen-name
            // or art fields beside them.
            for section in [
                "squad_actions",
                "squad_entity_actions",
                "leader_actions",
                "non_leader_actions",
            ] {
                if let Some(t) = rt.get(section).and_then(RgdValue::as_table) {
                    collect_vet_modifiers_on(t, &mut mods, primary_hardpoint, VetCondition::Always);
                }
            }
            out.push(mods);
        }
        if out.len() > best.len() {
            best = out;
        }
    }
    best
}

/// When a veterancy modifier is live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VetCondition {
    /// Permanent from the rank on.
    Always,
    /// Only while the squad moves (`required_not(required_in_state not_moving)`).
    Moving,
    /// Behind a squad state the sim does not track (out of combat, garrisoned, ...).
    Untracked,
}

/// The condition a `requirement_action`'s `requirement_table` puts on its actions.
fn vet_requirement_condition(req: &RgdTable) -> VetCondition {
    let mut cond = VetCondition::Always;
    for e in &req.entries {
        let Some(sub) = e.value.as_table() else {
            continue;
        };
        let Some(r) = sub.get("$REF").and_then(RgdValue::as_str) else {
            continue;
        };
        let r = r
            .trim_start_matches("requirements\\")
            .trim_start_matches("requirements/");
        let here = match r {
            // The entity-type gate of team weapons (the gun entity, not the crew) and the
            // veterancy gate itself hold whenever the rank does.
            "required_unit_type.lua" | "required_squad_veterancy.lua" => VetCondition::Always,
            "required_not.lua" => {
                let inner = sub.get("requirement_table").and_then(RgdValue::as_table);
                let only_not_moving = inner.is_some_and(|t| {
                    t.entries.len() == 1
                        && t.entries[0].value.as_table().is_some_and(|st| {
                            st.get("$REF")
                                .and_then(RgdValue::as_str)
                                .is_some_and(|x| x.ends_with("required_in_state.lua"))
                                && st.get("not_moving").and_then(RgdValue::as_bool) == Some(true)
                                && st
                                    .get("in_combat_since")
                                    .and_then(RgdValue::as_f32)
                                    .is_none_or(|f| f < 0.0)
                        })
                });
                if only_not_moving {
                    VetCondition::Moving
                } else {
                    VetCondition::Untracked
                }
            }
            _ => VetCondition::Untracked,
        };
        cond = match (cond, here) {
            (VetCondition::Untracked, _) | (_, VetCondition::Untracked) => VetCondition::Untracked,
            (VetCondition::Moving, _) | (_, VetCondition::Moving) => VetCondition::Moving,
            _ => VetCondition::Always,
        };
    }
    cond
}

/// `hardpoint_NN` -> `NN`; `None` for an empty or non-hardpoint target.
fn vet_target_hardpoint(tbl: &RgdTable) -> Option<u8> {
    let t = tbl.get("target_type_name").and_then(RgdValue::as_str)?;
    t.strip_prefix("hardpoint_")?.parse::<u8>().ok()
}

fn collect_vet_modifiers_on(
    tbl: &RgdTable,
    dst: &mut VetRankModifiers,
    primary_hp: u8,
    cond: VetCondition,
) {
    let ref_str = tbl.get("$REF").and_then(RgdValue::as_str).unwrap_or("");
    // A CoH2 modifier (`$REF` starts with "modifiers\\").
    if let Some(mod_file) = ref_str
        .strip_prefix("modifiers\\")
        .or_else(|| ref_str.strip_prefix("modifiers/"))
    {
        apply_vet_modifier(tbl, mod_file, dst, primary_hp, cond);
        return;
    }
    let action = ref_str
        .strip_prefix("action\\")
        .or_else(|| ref_str.strip_prefix("action/"))
        .unwrap_or("");
    match action {
        "requirement_action.lua" => {
            let here = tbl
                .get("requirement_table")
                .and_then(RgdValue::as_table)
                .map_or(VetCondition::Always, vet_requirement_condition);
            let cond = match (cond, here) {
                (VetCondition::Untracked, _) | (_, VetCondition::Untracked) => {
                    VetCondition::Untracked
                }
                (VetCondition::Moving, _) | (_, VetCondition::Moving) => VetCondition::Moving,
                _ => VetCondition::Always,
            };
            if cond == VetCondition::Untracked {
                return;
            }
            if let Some(a) = tbl.get("action_table").and_then(RgdValue::as_table) {
                collect_vet_modifiers_on(a, dst, primary_hp, cond);
            }
            return;
        }
        "apply_modifiers_action.lua" => {
            // A timed buff (`duration > 0`, not permanent) is no rank modifier.
            let permanent = tbl
                .get("permanent")
                .and_then(RgdValue::as_bool)
                .unwrap_or(true);
            let duration = tbl
                .get("duration")
                .and_then(RgdValue::as_f32)
                .unwrap_or(0.0);
            if !permanent && duration > 0.0 {
                return;
            }
        }
        "change_move_data_action.lua" => {
            if cond == VetCondition::Always {
                let m = |k: &str| tbl.get(k).and_then(RgdValue::as_f32).filter(|v| *v > 0.0);
                if let Some(a) = m("acceleration_multiplier") {
                    dst.acceleration_mult *= a;
                }
                if let Some(d) = m("deceleration_multiplier") {
                    dst.deceleration_mult *= d;
                }
            }
            return;
        }
        // UI-only and timed or scripted actions carry no permanent stat modifier.
        "ui_unit_modifier_action.lua" | "delay.lua" | "scar_function_call.lua" | "add_aura.lua" => {
            return;
        }
        _ => {}
    }
    for entry in &tbl.entries {
        if let Some(sub) = entry.value.as_table() {
            collect_vet_modifiers_on(sub, dst, primary_hp, cond);
        }
    }
}

fn apply_vet_modifier(
    tbl: &RgdTable,
    mod_file: &str,
    dst: &mut VetRankModifiers,
    primary_hp: u8,
    cond: VetCondition,
) {
    let usage = tbl
        .get("usage_type")
        .and_then(RgdValue::as_str)
        .unwrap_or("multiplication");
    let Some(val) = tbl.get("value").and_then(RgdValue::as_f32) else {
        return;
    };
    // Weapon modifiers count only on the modeled weapon's hardpoint (once, however many
    // other hardpoints the rank also lists).
    let on_weapon =
        tbl.get("application_type").and_then(RgdValue::as_str) == Some("apply_to_weapon");
    if on_weapon
        && let Some(hp) = vet_target_hardpoint(tbl)
        && hp != primary_hp
    {
        return;
    }
    let factor = match usage {
        "multiplication" => Some(val),
        "multiply_add" => Some(1.0 + val),
        _ => None,
    };
    let add = (usage == "addition").then_some(val);
    let mul = |slot: &mut f32| {
        if let Some(f) = factor {
            *slot *= f;
        }
    };
    // Milestone 63: modifiers aimed at one ability of the squad.
    if cond == VetCondition::Always
        && tbl.get("application_type").and_then(RgdValue::as_str) == Some("apply_to_ability")
    {
        let target = tbl
            .get("target_type_name")
            .and_then(RgdValue::as_str)
            .unwrap_or("");
        if target.is_empty() {
            return;
        }
        let m = dst.ability_mod_mut(target);
        let (f, a) = (factor.unwrap_or(1.0), add.unwrap_or(0.0));
        match mod_file {
            "ability_recharge_time_modifier.lua" => {
                m.recharge_mult *= f;
                m.recharge_add += a;
            }
            "ability_max_range_modifier.lua" => {
                m.range_mult *= f;
                m.range_add += a;
            }
            "ability_cost_munition_multiplier.lua" => {
                m.cost_mun_mult *= f;
                m.cost_mun_add += a;
            }
            "ability_duration_time_modifier.lua" => m.duration_mult *= f,
            _ => {}
        }
        if *m == VetAbilityMod::new(target) {
            dst.ability_mods.retain(|x| x.ability != target);
        }
        return;
    }
    if cond == VetCondition::Moving {
        match mod_file {
            "accuracy_weapon_modifier.lua" => {
                if let Some(f) = factor {
                    dst.moving_accuracy_mult *= f;
                }
            }
            "received_accuracy_modifier.lua" => {
                if let Some(f) = factor {
                    dst.moving_received_accuracy_mult *= f;
                }
            }
            _ => {}
        }
        return;
    }
    match mod_file {
        "accuracy_weapon_modifier.lua" => mul(&mut dst.accuracy_mult),
        "received_accuracy_modifier.lua" => mul(&mut dst.received_accuracy_mult),
        "received_damage_modifier.lua" => mul(&mut dst.received_damage_mult),
        "cooldown_weapon_modifier.lua" => mul(&mut dst.cooldown_mult),
        "reload_weapon_modifier.lua" => mul(&mut dst.reload_mult),
        "damage_weapon_modifier.lua" => {
            mul(&mut dst.damage_mult);
            if let Some(a) = add {
                dst.damage_add += a;
            }
        }
        "detect_global_camouflage_radius.lua" => {
            if let Some(a) = add {
                dst.detect_camo_add += a;
            }
        }
        "armor_modifier.lua" => {
            mul(&mut dst.armor_mult);
            if let Some(a) = add {
                dst.armor_add += a;
            }
        }
        "speed_maximum_modifier.lua" => mul(&mut dst.speed_mult),
        // Retail names the file `weapon_penetration_modifier`; the older spelling is kept
        // for workshop packs that use it.
        "weapon_penetration_modifier.lua" | "penetration_weapon_modifier.lua" => {
            mul(&mut dst.penetration_mult)
        }
        "range_weapon_modifier.lua" => {
            mul(&mut dst.range_mult);
            if let Some(a) = add {
                dst.range_add += a;
            }
        }
        "sight_radius_modifier.lua" => {
            mul(&mut dst.sight_mult);
            if let Some(a) = add {
                dst.sight_add += a;
            }
        }
        "weapon_suppression_modifier.lua" | "suppression_weapon_modifier.lua" => {
            mul(&mut dst.suppression_mult)
        }
        "health_maximum_modifier.lua" => {
            if let Some(a) = add {
                dst.bonus_hp += a;
            }
            mul(&mut dst.max_hp_mult);
        }
        "rotation_speed_modifier.lua" => mul(&mut dst.rotation_mult),
        "horizontal_speed_weapon_modifier.lua" => mul(&mut dst.turret_traverse_mult),
        "weapon_scatter.lua" => mul(&mut dst.scatter_mult),
        "entity_veterency_experience_modifier.lua" => mul(&mut dst.kill_xp_mult),
        "weapon_burst_length_modifier.lua" => mul(&mut dst.burst_length_mult),
        "weapon_burst_rate_of_fire_modifier.lua" => mul(&mut dst.burst_rof_mult),
        "reinforce_radius_modifier.lua" => mul(&mut dst.reinforce_radius_mult),
        "squad_cost_manpower_modifier.lua" => mul(&mut dst.squad_cost_mp_mult),
        "capture_rate_squad_modifier.lua" => mul(&mut dst.capture_rate_mult),
        "capture_revert_rate_squad_modifier.lua" => mul(&mut dst.capture_revert_rate_mult),
        _ => {}
    }
}

fn patch_squad_ability_from_rgd(
    vfs: &Vfs,
    ucs: &UcsTable,
    path: &str,
    dst: &mut SquadAbilitySpec,
) -> bool {
    let Some(rgd) = read_rgd(vfs, path) else {
        return false;
    };
    let Some(ab) = rgd.root.get("ability_bag").and_then(RgdValue::as_table) else {
        return false;
    };
    if let Some(cost) = ab.get("cost").and_then(RgdValue::as_table) {
        dst.cost_mp = cost
            .get("manpower")
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0);
        dst.cost_mun = cost
            .get("munition")
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0);
        dst.cost_fuel = cost.get("fuel").and_then(RgdValue::as_f32).unwrap_or(0.0);
    }
    if let Some(cd) = ab.get("recharge_time").and_then(RgdValue::as_f32)
        && cd > 0.0
    {
        dst.recharge_secs = cd;
    }
    if let Some(rng) = ab.get("range").and_then(RgdValue::as_f32)
        && rng > 0.0
    {
        dst.range = rng;
    }
    if let Some(ui) = ab.get("ui_info").and_then(RgdValue::as_table) {
        if let Some(name) = ui.get("screen_name").and_then(|v| resolve_ucs_val(ucs, v))
            && !name.is_empty()
        {
            dst.display_name = name;
        }
        if let Some(icon) = ui.get("icon_name").and_then(RgdValue::as_str)
            && !icon.is_empty()
        {
            dst.icon_name = icon.to_string();
        }
    }
    true
}

fn patch_commander_from_rgd(
    vfs: &Vfs,
    ucs: &UcsTable,
    path: &str,
    dst: &mut CommanderInfo,
) -> bool {
    let Some(rgd) = read_rgd(vfs, path) else {
        return false;
    };
    let Some(cb) = rgd.root.get("commander_bag").and_then(RgdValue::as_table) else {
        return false;
    };
    if let Some(name) = cb.get("name").and_then(|v| resolve_ucs_val(ucs, v))
        && !name.is_empty()
    {
        dst.display_name = name;
    }
    if let Some(icon) = cb.get("icon").and_then(RgdValue::as_str)
        && !icon.is_empty()
    {
        dst.portrait_icon = icon.to_string();
    }
    true
}

fn patch_commander_ability_from_rgd(
    vfs: &Vfs,
    ucs: &UcsTable,
    ca_path: &str,
    up_path: Option<&str>,
    ab_path: Option<&str>,
    dst: &mut CommanderAbilitySpec,
) -> bool {
    let mut any = false;

    if let Some(ca) = read_rgd(vfs, ca_path)
        && let Some(bag) = ca
            .root
            .get("commander_ability_bag")
            .and_then(RgdValue::as_table)
    {
        if let Some(name) = bag.get("name").and_then(|v| resolve_ucs_val(ucs, v))
            && !name.is_empty()
        {
            dst.display_name = name;
        }
        if let Some(desc) = bag.get("description").and_then(|v| resolve_ucs_val(ucs, v))
            && !desc.is_empty()
        {
            dst.description = desc;
        }
        if let Some(icon) = bag.get("icon").and_then(RgdValue::as_str)
            && !icon.is_empty()
        {
            dst.icon_name = icon.to_string();
        }
        any = true;
    }

    // Read authoritative CP requirement from upgrade_bag.requirements
    let mut found_cp: Option<u32> = None;
    if let Some(up) = up_path.and_then(|p| read_rgd(vfs, p))
        && let Some(bag) = up.root.get("upgrade_bag").and_then(RgdValue::as_table)
    {
        if let Some(cp) = find_required_command_points(bag) {
            found_cp = Some(cp);
        } else {
            // Upgrade exists with empty requirements -> 0 CP tech-tree unlock (e.g. T-34/85, KV-8, KV-1)
            found_cp = Some(0);
        }
        any = true;
    }

    // Read authoritative MP/Mun/Fuel cost, recharge_time, and targeting mode from ability_bag
    if let Some(ab) = ab_path.and_then(|p| read_rgd(vfs, p))
        && let Some(bag) = ab.root.get("ability_bag").and_then(RgdValue::as_table)
    {
        if let Some(cost) = bag.get("cost").and_then(RgdValue::as_table) {
            let mp = cost
                .get("manpower")
                .and_then(RgdValue::as_f32)
                .unwrap_or(0.0);
            let mun = cost
                .get("munition")
                .and_then(RgdValue::as_f32)
                .unwrap_or(0.0);
            let fuel = cost.get("fuel").and_then(RgdValue::as_f32).unwrap_or(0.0);
            if mp > 0.0 || mun > 0.0 || fuel > 0.0 {
                dst.cost_mp = mp;
                dst.cost_mun = mun;
                dst.cost_fuel = fuel;
            }
        }
        if let Some(cd) = bag.get("recharge_time").and_then(RgdValue::as_f32) {
            dst.recharge_secs = cd;
        }
        if let Some(cp) = find_required_command_points(bag) {
            found_cp = Some(cp);
        }
        if let Some(act) = bag.get("activation").and_then(RgdValue::as_str)
            && act == "targeted"
        {
            dst.needs_map_target = true;
        }
        any = true;
    }

    if let Some(cp) = found_cp {
        dst.cp_required = cp;
    }

    any
}

fn find_required_command_points(tbl: &RgdTable) -> Option<u32> {
    if let Some(req) = tbl.get("required_resource").and_then(RgdValue::as_table)
        && let Some(cp) = req
            .get_path(&["resource", "command"])
            .and_then(RgdValue::as_f32)
        && cp >= 0.0
    {
        return Some(cp.round() as u32);
    }
    for entry in &tbl.entries {
        if let Some(sub) = entry.value.as_table()
            && let Some(found) = find_required_command_points(sub)
        {
            return Some(found);
        }
    }
    None
}

/// Near/mid/far piecewise linear interpolation sample.
/// `d < 0` is 0. Then close, then far, then the mid→far lerp, then the close→mid lerp.
fn interp3(
    d: f32,
    near_r: f32,
    mid_r: f32,
    far_r: f32,
    close_v: f32,
    mid_v: f32,
    far_v: f32,
) -> f32 {
    if d < 0.0 {
        return 0.0;
    }
    if d <= near_r {
        close_v
    } else if d >= far_r {
        far_v
    } else if d >= mid_r {
        let t = (d - mid_r) / (far_r - mid_r).max(0.1);
        mid_v + (far_v - mid_v) * t
    } else {
        let t = (d - near_r) / (mid_r - near_r).max(0.1);
        close_v + (mid_v - close_v) * t
    }
}

/// Soviet commander abilities and the retail files `ArmyStatsDb::load_from_vfs` reads them
/// from: `(kind, commander_ability, upgrade, ability)`.
const SOVIET_ABILITY_FILES: [(CommanderAbilityKind, &str, Option<&str>, Option<&str>); 14] = [
    (
        CommanderAbilityKind::CallInGuards,
        "attrib/commander_ability/soviet/commander/passive/guard_troops.rgd",
        Some("attrib/upgrade/soviet/commander/passive/guard_troops.rgd"),
        Some("attrib/abilities/soviet/timed_ability/throw_away_hack_ui/cmd_guard_troops.rgd"),
    ),
    (
        CommanderAbilityKind::HeavyMortarBarrage,
        "attrib/commander_ability/soviet/commander/passive/hm120_mortar_unlock.rgd",
        Some("attrib/upgrade/soviet/commander/passive/hm120_mortar_unlock.rgd"),
        Some("attrib/abilities/soviet/timed_ability/throw_away_hack_ui/cmd_120mm_mortar_crew.rgd"),
    ),
    (
        CommanderAbilityKind::VehicleCrewRepair,
        "attrib/commander_ability/soviet/commander/passive/vehicle_self_repair_training.rgd",
        Some("attrib/upgrade/soviet/commander/passive/vehicle_self_repair_training.rgd"),
        Some(
            "attrib/abilities/soviet/timed_ability/throw_away_hack_ui/cmd_vehicle_crew_repair_training.rgd",
        ),
    ),
    (
        CommanderAbilityKind::MarkVehicle,
        "attrib/commander_ability/soviet/commander/ability/mark_vehicle.rgd",
        Some("attrib/upgrade/soviet/commander/ability/mark_vehicle.rgd"),
        Some("attrib/abilities/soviet/modal_ability/commander_ability/mark_vehicle.rgd"),
    ),
    (
        CommanderAbilityKind::CallInT3485,
        "attrib/commander_ability/soviet/commander/passive/t34_85_unlock.rgd",
        Some("attrib/upgrade/soviet/commander/passive/t34_85_unlock.rgd"),
        Some("attrib/abilities/soviet/timed_ability/throw_away_hack_ui/cmd_t34_85_medium_tank.rgd"),
    ),
    (
        CommanderAbilityKind::CallInShocks,
        "attrib/commander_ability/soviet/commander/passive/shock_troops.rgd",
        Some("attrib/upgrade/soviet/commander/passive/shock_troops.rgd"),
        Some("attrib/abilities/soviet/timed_ability/throw_away_hack_ui/cmd_shock_troops.rgd"),
    ),
    (
        CommanderAbilityKind::AtAmbushTactics,
        "attrib/commander_ability/soviet/commander/passive/anti_tank_gun_ambush_tactics.rgd",
        Some("attrib/upgrade/soviet/commander/passive/anti_tank_gun_ambush_tactics.rgd"),
        Some(
            "attrib/abilities/soviet/timed_ability/throw_away_hack_ui/cmd_at_gun_ambush_tactics_mp.rgd",
        ),
    ),
    (
        CommanderAbilityKind::IncendiaryBarrage,
        "attrib/commander_ability/soviet/commander/ability/fire_artillery.rgd",
        Some("attrib/upgrade/soviet/commander/ability/fire_artillery.rgd"),
        Some("attrib/abilities/soviet/modal_ability/commander_ability/fire_artillery.rgd"),
    ),
    (
        CommanderAbilityKind::CallInKv8,
        "attrib/commander_ability/soviet/commander/passive/kv-8_unlock.rgd",
        Some("attrib/upgrade/soviet/commander/passive/kv-8_unlock.rgd"),
        Some("attrib/abilities/soviet/timed_ability/throw_away_hack_ui/cmd_kv-8_unlock_mp.rgd"),
    ),
    (
        CommanderAbilityKind::CallInIs2,
        "attrib/commander_ability/soviet/commander/passive/is-2_support.rgd",
        Some("attrib/upgrade/soviet/commander/passive/is-2_support.rgd"),
        Some("attrib/abilities/soviet/timed_ability/throw_away_hack_ui/cmd_is2_heavy_tank.rgd"),
    ),
    (
        CommanderAbilityKind::SupplyDrop,
        "attrib/commander_ability/soviet/commander/ability/allied_air_supplies.rgd",
        Some("attrib/upgrade/soviet/commander/ability/allied_air_supplies.rgd"),
        Some("attrib/abilities/soviet/modal_ability/commander_ability/allied_air_supplies.rgd"),
    ),
    (
        CommanderAbilityKind::Il2ReconSmoke,
        "attrib/commander_ability/soviet/commander/ability/il-2_recon.rgd",
        Some("attrib/upgrade/soviet/commander/ability/il-2_recon.rgd"),
        Some("attrib/abilities/soviet/modal_ability/commander_ability/il-2_recon.rgd"),
    ),
    (
        CommanderAbilityKind::CallInKv1,
        "attrib/commander_ability/soviet/commander/passive/kv1_unlock.rgd",
        Some("attrib/upgrade/soviet/commander/passive/kv1_unlock.rgd"),
        Some("attrib/abilities/soviet/timed_ability/throw_away_hack_ui/cmd_kv-1_unlock.rgd"),
    ),
    (
        CommanderAbilityKind::Il2SturmovikRun,
        "attrib/commander_ability/soviet/commander/ability/il-2_sturmovik_attack_advanced.rgd",
        Some("attrib/upgrade/soviet/commander/ability/il-2_sturmovik_attack_advanced.rgd"),
        Some(
            "attrib/abilities/soviet/modal_ability/commander_ability/il-2_sturmovik_attack_advanced.rgd",
        ),
    ),
];

/// Western Front and extra Ostheer doctrinal abilities and their `commander_ability` files.
/// The upgrade path mirrors the file under `attrib/upgrade/`.
const DOCTRINE_ABILITY_FILES: &[(CommanderAbilityKind, &str)] = &[
    (
        CommanderAbilityKind::PanzerTactician,
        "attrib/commander_ability/german/commander/passive/panzer_tactician.rgd",
    ),
    (
        CommanderAbilityKind::Pak43Emplacement,
        "attrib/commander_ability/german/commander/passive/pak_43_emplacement.rgd",
    ),
    (
        CommanderAbilityKind::HullDown,
        "attrib/commander_ability/german/commander/passive/hull_down.rgd",
    ),
    (
        CommanderAbilityKind::PanzerIvJ,
        "attrib/commander_ability/german/commander/passive/panzer_iv_j.rgd",
    ),
    (
        CommanderAbilityKind::RailwayArtillery,
        "attrib/commander_ability/german/commander/ability/railway_artillery_support.rgd",
    ),
    (
        CommanderAbilityKind::ForwardRepairStation,
        "attrib/commander_ability/german/commander/ability/forward_repair_station.rgd",
    ),
    (
        CommanderAbilityKind::MortarHalftrack,
        "attrib/commander_ability/german/commander/passive/mortar_halftrack.rgd",
    ),
    (
        CommanderAbilityKind::ReliefInfantry,
        "attrib/commander_ability/german/commander/ability/relief_infantry.rgd",
    ),
    (
        CommanderAbilityKind::SectorArtillery,
        "attrib/commander_ability/german/commander/ability/sector_artillery.rgd",
    ),
    (
        CommanderAbilityKind::ArmorCommander,
        "attrib/commander_ability/german/commander/ability/armor_commander.rgd",
    ),
    (
        CommanderAbilityKind::MobileObservation,
        "attrib/commander_ability/german/commander/passive/mobile_observation_251.rgd",
    ),
    (
        CommanderAbilityKind::ReconPlane,
        "attrib/commander_ability/german/commander/ability/recon_plane.rgd",
    ),
    (
        CommanderAbilityKind::StationaryLos,
        "attrib/commander_ability/german/commander/passive/stationary_los_gain.rgd",
    ),
    (
        CommanderAbilityKind::BreakthroughEquipment,
        "attrib/commander_ability/german/commander/passive/breakthrough_equipment.rgd",
    ),
    (
        CommanderAbilityKind::CallInTiger,
        "attrib/commander_ability/german/commander/passive/elefant_unlock.rgd",
    ),
    (
        CommanderAbilityKind::CallInParatroopers,
        "attrib/commander_ability/aef/commander/ability/paratroopers_mp.rgd",
    ),
    (
        CommanderAbilityKind::ParadropAtGun,
        "attrib/commander_ability/aef/commander/ability/paradrop_anti_tank_gun.rgd",
    ),
    (
        CommanderAbilityKind::ParadropMg,
        "attrib/commander_ability/aef/commander/ability/paradrop_machine_gun.rgd",
    ),
    (
        CommanderAbilityKind::P47RocketAttack,
        "attrib/commander_ability/aef/commander/ability/p47_rocket_attack.rgd",
    ),
    (
        CommanderAbilityKind::CallInPathfinders,
        "attrib/commander_ability/aef/commander/ability/pathfinders.rgd",
    ),
    (
        CommanderAbilityKind::PriestDispatch,
        "attrib/commander_ability/aef/commander/ability/priest_dispatch.rgd",
    ),
    (
        CommanderAbilityKind::TimeOnTarget,
        "attrib/commander_ability/aef/commander/ability/time_on_target_artillery.rgd",
    ),
    (
        CommanderAbilityKind::MortarHalftrackUs,
        "attrib/commander_ability/aef/commander/ability/m21_mortar_halftrack_dispatch.rgd",
    ),
    (
        CommanderAbilityKind::RiflemenLmg,
        "attrib/commander_ability/aef/commander/passive/riflemen_30_caliber_lmg.rgd",
    ),
    (
        CommanderAbilityKind::RiflemenDefenses,
        "attrib/commander_ability/aef/commander/passive/riflemen_defensive_buildings.rgd",
    ),
    (
        CommanderAbilityKind::ShermanBulldozer,
        "attrib/commander_ability/aef/commander/ability/sherman_bulldozer_dispatch.rgd",
    ),
    (
        CommanderAbilityKind::AssaultEngineers,
        "attrib/commander_ability/aef/commander/ability/assault_engineer_dispatch.rgd",
    ),
    (
        CommanderAbilityKind::Siege240mm,
        "attrib/commander_ability/aef/commander/ability/siege_240mm_artillery.rgd",
    ),
    (
        CommanderAbilityKind::EliteVehicleCrews,
        "attrib/commander_ability/aef/commander/passive/elite_vehicle_crews.rgd",
    ),
    (
        CommanderAbilityKind::CallInPershing,
        "attrib/commander_ability/aef/commander/ability/m26_pershing_dispatch.rgd",
    ),
    (
        CommanderAbilityKind::AssaultArtillery,
        "attrib/commander_ability/west_german/commander/ability/assault_artillery.rgd",
    ),
    (
        CommanderAbilityKind::BreakthroughTactics,
        "attrib/commander_ability/west_german/commander/passive/breakthrough_tactics.rgd",
    ),
    (
        CommanderAbilityKind::PanzerfusilierDispatch,
        "attrib/commander_ability/west_german/commander/ability/panzerfusiler_dispatch.rgd",
    ),
    (
        CommanderAbilityKind::CallInKingTiger,
        "attrib/commander_ability/west_german/commander/ability/jagdtiger.rgd",
    ),
    (
        CommanderAbilityKind::TerrorOfficer,
        "attrib/commander_ability/west_german/commander/ability/terror_officer.rgd",
    ),
    (
        CommanderAbilityKind::Fallschirmjager,
        "attrib/commander_ability/west_german/commander/ability/fallschrimjager_dispatch.rgd",
    ),
    (
        CommanderAbilityKind::StukaSmoke,
        "attrib/commander_ability/west_german/commander/ability/stuka_smoke_bomb_okw.rgd",
    ),
    (
        CommanderAbilityKind::ValiantAssault,
        "attrib/commander_ability/west_german/commander/ability/valiant_assault.rgd",
    ),
    (
        CommanderAbilityKind::HeavyFortifications,
        "attrib/commander_ability/west_german/commander/passive/heavy_fortifications.rgd",
    ),
    (
        CommanderAbilityKind::AirborneAssault,
        "attrib/commander_ability/west_german/commander/ability/airborne_assault.rgd",
    ),
    (
        CommanderAbilityKind::InfiltrationTactics,
        "attrib/commander_ability/west_german/commander/passive/infiltration_tactics.rgd",
    ),
    (
        CommanderAbilityKind::RadioSilence,
        "attrib/commander_ability/west_german/commander/passive/radio_silence.rgd",
    ),
    (
        CommanderAbilityKind::CommandPanther,
        "attrib/commander_ability/west_german/commander/ability/command_panther.rgd",
    ),
    (
        CommanderAbilityKind::InfraredStg44,
        "attrib/commander_ability/west_german/commander/passive/infrared_stg44.rgd",
    ),
    (
        CommanderAbilityKind::EarlyWarning,
        "attrib/commander_ability/british/commander/ability/early_warning.rgd",
    ),
    (
        CommanderAbilityKind::DirectBarrage,
        "attrib/commander_ability/british/commander/ability/direct_barrage.rgd",
    ),
    (
        CommanderAbilityKind::ObservationValentine,
        "attrib/commander_ability/british/commander/ability/observation_valentine.rgd",
    ),
    (
        CommanderAbilityKind::SextonDispatch,
        "attrib/commander_ability/british/commander/ability/sexton_dispatch.rgd",
    ),
    (
        CommanderAbilityKind::Overwatch,
        "attrib/commander_ability/british/commander/ability/overwatch.rgd",
    ),
    (
        CommanderAbilityKind::MortarArtillery,
        "attrib/commander_ability/british/commander/ability/mortar_artillery.rgd",
    ),
    (
        CommanderAbilityKind::CallInCommandos,
        "attrib/commander_ability/british/commander/ability/glider_commandos_only.rgd",
    ),
    (
        CommanderAbilityKind::SmokeAssault,
        "attrib/commander_ability/british/commander/ability/smoke_assault.rgd",
    ),
    (
        CommanderAbilityKind::CommandoAssault,
        "attrib/commander_ability/british/commander/ability/assault.rgd",
    ),
    (
        CommanderAbilityKind::StrategicBombing,
        "attrib/commander_ability/british/commander/ability/allied_strategic_bombing.rgd",
    ),
    (
        CommanderAbilityKind::CallInChurchill,
        "attrib/commander_ability/british/commander/ability/churchill_avre.rgd",
    ),
    (
        CommanderAbilityKind::FieldRecovery,
        "attrib/commander_ability/british/commander/ability/field_recovery.rgd",
    ),
    (
        CommanderAbilityKind::MortarFireArtillery,
        "attrib/commander_ability/british/commander/ability/mortar_fire_artillery.rgd",
    ),
    (
        CommanderAbilityKind::CommandVehicle,
        "attrib/commander_ability/british/commander/passive/command_vehicle.rgd",
    ),
    (
        CommanderAbilityKind::CrewRepair,
        "attrib/commander_ability/british/commander/ability/crew_repair.rgd",
    ),
];

/// The retail `attrib/commander_ability/...rgd` file the stats loader binds `kind` to.
pub fn commander_ability_file(kind: CommanderAbilityKind) -> Option<&'static str> {
    SOVIET_ABILITY_FILES
        .iter()
        .map(|(k, path, _, _)| (*k, *path))
        .chain(DOCTRINE_ABILITY_FILES.iter().copied())
        .find(|(k, _)| *k == kind)
        .map(|(_, path)| path)
}

// ─── Retail commander and intel-bulletin roster (live decode) ───────────────────────────
//
// The same fields `protocol::RETAIL_COMMANDERS` and `protocol::RETAIL_BULLETINS` were
// seeded from, read from the mounted archives. The filters match the seed's: they keep the
// multiplayer rows and leave out Theatre of War, campaign, reward, persistent-mode and
// placeholder files.

/// A retail multiplayer commander as the installed game's `commander_bag` states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveRetailCommander {
    pub rgd_path: String,
    pub server_id: Option<i32>,
    /// `server_item.races` codes (`soviet`, `german`, `aef`, `west_german`, `british`).
    pub races: Vec<String>,
    pub name: String,
    pub portrait_icon: String,
    /// `(attrib/commander_ability file, UCS name)` per slot, in `commander_bag` order. The
    /// file is empty when no `commander_ability` file has the slot's key.
    pub abilities: Vec<(String, String)>,
}

/// A retail multiplayer intel bulletin as the installed game's `intel_bag` states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveRetailBulletin {
    pub rgd_path: String,
    pub server_id: Option<i32>,
    pub races: Vec<String>,
    pub name: String,
    pub effect: String,
    pub icon: String,
    pub category: String,
    pub rarity: String,
}

/// Bulletin folders that hold no multiplayer bulletins. `ardennes_rewards` is not one of
/// them: its twelve US Forces bulletins carry `server_item` ids and are slotted in
/// multiplayer like any other (M25).
const NON_MP_BULLETIN_DIRS: [&str; 4] =
    ["campaign_awards", "tow_awards", "custom_commander", "dlc3"];

fn rgd_races(item: Option<&RgdTable>) -> Vec<String> {
    item.and_then(|item| item.get("races"))
        .and_then(RgdValue::as_table)
        .map(|races| {
            races
                .get_all("race")
                .filter_map(RgdValue::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn ucs_field(ucs: &UcsTable, table: &RgdTable, key: &str) -> String {
    table
        .get(key)
        .and_then(|value| resolve_ucs_val(ucs, value))
        .unwrap_or_default()
}

fn str_field(table: &RgdTable, key: &str) -> String {
    table
        .get(key)
        .and_then(RgdValue::as_str)
        .unwrap_or_default()
        .to_string()
}

fn sorted_rgd_paths(vfs: &Vfs, prefix: &str) -> Vec<String> {
    let mut paths: Vec<String> = vfs
        .iter()
        .map(|entry| entry.vfs_path.clone())
        .filter(|path| path.starts_with(prefix) && path.ends_with(".rgd"))
        .collect();
    paths.sort();
    paths
}

/// Decode every retail multiplayer commander from `attrib/commander/<race>/*.rgd`, in path
/// order.
pub fn decode_retail_commanders(vfs: &Vfs) -> Vec<LiveRetailCommander> {
    let ucs = UcsTable::load_from_coh2_dir(&vfs.root_dir, "english").unwrap_or_default();
    // `attrib/commander_ability/<race>/commander/<ability|passive>/<key>.rgd`, by key.
    let mut ability_files: HashMap<String, Vec<String>> = HashMap::new();
    for path in sorted_rgd_paths(vfs, "attrib/commander_ability/") {
        if path.split('/').count() != 6 {
            continue;
        }
        let stem = path
            .rsplit('/')
            .next()
            .and_then(|file| file.strip_suffix(".rgd"))
            .unwrap_or_default()
            .to_string();
        ability_files.entry(stem).or_default().push(path);
    }

    let mut out = Vec::new();
    for path in sorted_rgd_paths(vfs, "attrib/commander/") {
        let parts: Vec<&str> = path.split('/').collect();
        if parts.len() != 4 {
            continue;
        }
        let (race, stem) = (parts[2], parts[3].trim_end_matches(".rgd"));
        // Theatre of War commanders stay out, except the Soviet Combined Arms Army (6120),
        // which multiplayer lobbies also offer.
        let tow = stem.starts_with("1941_tow_") && stem != "1941_tow_soviet_combined_arms_army";
        if tow || stem.ends_with("_edition") {
            continue;
        }
        let Some(rgd) = read_rgd(vfs, &path) else {
            continue;
        };
        let Some(bag) = rgd.root.get("commander_bag").and_then(RgdValue::as_table) else {
            continue;
        };
        let name = ucs_field(&ucs, bag, "name");
        if name.is_empty() {
            continue;
        }
        let item = bag.get("server_item").and_then(RgdValue::as_table);
        let keys: Vec<String> = bag
            .get("commander_abilities")
            .and_then(RgdValue::as_table)
            .map(|list| {
                list.get_all("commander_ability")
                    .filter_map(RgdValue::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let abilities = keys
            .iter()
            .map(|key| {
                let candidates = ability_files.get(key).cloned().unwrap_or_default();
                let own = candidates
                    .iter()
                    .find(|file| file.split('/').nth(2) == Some(race))
                    .or_else(|| candidates.first())
                    .cloned()
                    .unwrap_or_default();
                let ability_name = read_rgd(vfs, &own)
                    .and_then(|rgd| {
                        rgd.root
                            .get("commander_ability_bag")
                            .and_then(RgdValue::as_table)
                            .map(|bag| ucs_field(&ucs, bag, "name"))
                    })
                    .unwrap_or_default();
                (own, ability_name)
            })
            .collect();
        out.push(LiveRetailCommander {
            server_id: item
                .and_then(|i| i.get("server_id"))
                .and_then(RgdValue::as_i32),
            races: rgd_races(item),
            name,
            portrait_icon: str_field(bag, "icon"),
            abilities,
            rgd_path: path,
        });
    }
    out
}

/// Decode every retail multiplayer intel bulletin from `attrib/intel_bulletin/**.rgd`, in
/// path order.
pub fn decode_retail_bulletins(vfs: &Vfs) -> Vec<LiveRetailBulletin> {
    let ucs = UcsTable::load_from_coh2_dir(&vfs.root_dir, "english").unwrap_or_default();
    let mut out = Vec::new();
    for path in sorted_rgd_paths(vfs, "attrib/intel_bulletin/") {
        let folder = path.split('/').nth(2).unwrap_or_default();
        if NON_MP_BULLETIN_DIRS.contains(&folder) || path.contains("server_test") {
            continue;
        }
        let Some(rgd) = read_rgd(vfs, &path) else {
            continue;
        };
        let Some(bag) = rgd.root.get("intel_bag").and_then(RgdValue::as_table) else {
            continue;
        };
        let name = ucs_field(&ucs, bag, "name");
        if name.is_empty() {
            continue;
        }
        let item = bag.get("server_item").and_then(RgdValue::as_table);
        out.push(LiveRetailBulletin {
            server_id: item
                .and_then(|i| i.get("server_id"))
                .and_then(RgdValue::as_i32),
            races: rgd_races(item),
            name,
            effect: ucs_field(&ucs, bag, "description").replace('\n', " "),
            icon: str_field(bag, "icon"),
            category: item
                .map(|i| str_field(i, "inventory_item_category"))
                .unwrap_or_default(),
            rarity: item.map(|i| str_field(i, "rarity")).unwrap_or_default(),
            rgd_path: path,
        });
    }
    out
}

// ─── Retail intel-bulletin effects and unit identities (live decode) ────────────────────

/// One modifier of a retail bulletin's reward upgrade, as `upgrade_bag.actions` states it.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveBulletinModifier {
    /// `player`, `unit:<unit_type>`, `squad:<squad_type>` or `unsupported`.
    pub filter: String,
    /// Modifier file stem (`reload_weapon_modifier`) or, for an action, its stem
    /// (`change_move_data_action`, `add_aura`).
    pub modifier: String,
    /// `application_type`; empty for an action.
    pub application_type: String,
    /// `usage_type`; empty for an action.
    pub usage_type: String,
    /// `target_type_name`.
    pub target: String,
    /// `value`, or `acceleration_multiplier` of a `change_move_data_action`.
    pub value: f32,
}

/// A retail bulletin's reward upgrade, decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveBulletinEffects {
    pub rgd_path: String,
    pub server_id: Option<i32>,
    pub reward_upgrade: String,
    pub modifiers: Vec<LiveBulletinModifier>,
}

fn ref_stem(table: &RgdTable) -> String {
    let full = table
        .get("$REF")
        .and_then(RgdValue::as_str)
        .unwrap_or_default();
    let file = full.rsplit(['\\', '/']).next().unwrap_or(full);
    file.strip_suffix(".lua").unwrap_or(file).to_string()
}

/// The filter a `filter_action` puts on its actions.
fn filter_action_filter(action: &RgdTable) -> String {
    let field = |key: &str| str_field(action, key);
    if !field("deprecated_entity_type").is_empty() || !field("deprecated_squad_type").is_empty() {
        return "unsupported".to_string();
    }
    // A unit class wins over a `required_unit_type`, which wins over a squad class.
    let mut filter = "player".to_string();
    let squad = field("deprecated_squad_class_type");
    if !squad.is_empty() {
        filter = format!("squad:{squad}");
    }
    if let Some(reqs) = action
        .get("target_requirements")
        .and_then(RgdValue::as_table)
    {
        for entry in &reqs.entries {
            let Some(req) = entry.value.as_table() else {
                continue;
            };
            let search_load_out = req
                .get("search_load_out")
                .and_then(RgdValue::as_bool)
                .unwrap_or(false);
            if ref_stem(req) == "required_unit_type" && !search_load_out {
                filter = format!("unit:{}", str_field(req, "unit_type"));
            } else {
                return "unsupported".to_string();
            }
        }
    }
    let unit = field("deprecated_unit_class_type");
    if !unit.is_empty() {
        filter = format!("unit:{unit}");
    }
    filter
}

fn walk_bulletin_actions(actions: &RgdTable, filter: &str, out: &mut Vec<LiveBulletinModifier>) {
    for entry in &actions.entries {
        let Some(action) = entry.value.as_table() else {
            continue;
        };
        match ref_stem(action).as_str() {
            "filter_action" => {
                let inner = filter_action_filter(action);
                if let Some(table) = action.get("action_table").and_then(RgdValue::as_table) {
                    walk_bulletin_actions(table, &inner, out);
                }
            }
            "player_target_action" => {
                if let Some(table) = action.get("subactions").and_then(RgdValue::as_table) {
                    walk_bulletin_actions(table, "player", out);
                }
            }
            "apply_modifiers_action" => {
                let Some(mods) = action.get("modifiers").and_then(RgdValue::as_table) else {
                    continue;
                };
                for m in mods.entries.iter().filter_map(|e| e.value.as_table()) {
                    out.push(LiveBulletinModifier {
                        filter: filter.to_string(),
                        modifier: ref_stem(m),
                        application_type: str_field(m, "application_type"),
                        usage_type: str_field(m, "usage_type"),
                        target: str_field(m, "target_type_name"),
                        value: m.get("value").and_then(RgdValue::as_f32).unwrap_or(0.0),
                    });
                }
            }
            other => out.push(LiveBulletinModifier {
                filter: filter.to_string(),
                modifier: other.to_string(),
                application_type: String::new(),
                usage_type: String::new(),
                target: String::new(),
                value: action
                    .get("acceleration_multiplier")
                    .and_then(RgdValue::as_f32)
                    .unwrap_or(1.0),
            }),
        }
    }
}

/// Decode every retail multiplayer bulletin's reward upgrade (`intel_bag.reward_upgrade` ->
/// `attrib/upgrade/intel_bulletins/**/<reward_upgrade>.rgd` `upgrade_bag.actions`), in the
/// same order as [`decode_retail_bulletins`].
pub fn decode_retail_bulletin_effects(vfs: &Vfs) -> Vec<LiveBulletinEffects> {
    let upgrades: HashMap<String, String> =
        sorted_rgd_paths(vfs, "attrib/upgrade/intel_bulletins/")
            .into_iter()
            .rev()
            .map(|path| {
                let stem = path.rsplit('/').next().unwrap_or_default();
                (stem.trim_end_matches(".rgd").to_string(), path)
            })
            .collect();
    decode_retail_bulletins(vfs)
        .into_iter()
        .map(|row| {
            let reward_upgrade = read_rgd(vfs, &row.rgd_path)
                .and_then(|rgd| {
                    rgd.root
                        .get_path(&["intel_bag", "reward_upgrade"])
                        .and_then(RgdValue::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_default();
            let mut modifiers = Vec::new();
            if let Some(actions) = upgrades
                .get(&reward_upgrade)
                .and_then(|path| read_rgd(vfs, path))
                .and_then(|rgd| {
                    rgd.root
                        .get_path(&["upgrade_bag", "actions"])
                        .and_then(RgdValue::as_table)
                        .cloned()
                })
            {
                walk_bulletin_actions(&actions, "player", &mut modifiers);
            }
            LiveBulletinEffects {
                rgd_path: row.rgd_path,
                server_id: row.server_id,
                reward_upgrade,
                modifiers,
            }
        })
        .collect()
}

/// A retail squad blueprint's identity fields, decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveRetailUnit {
    pub sbps_path: String,
    pub squad_types: Vec<String>,
    /// Weapon entity: the first `squad_loadout_ext.unit_list` entity typed `team_weapon`,
    /// else the first.
    pub ebps: String,
    pub unit_types: Vec<String>,
    /// Weapon blueprints per `combat_ext` hardpoint, in hardpoint order (1-based index + 1).
    pub hardpoint_weapons: Vec<Vec<String>>,
}

fn string_values(table: Option<&RgdTable>) -> Vec<String> {
    let mut values: Vec<String> = table
        .map(|t| {
            t.entries
                .iter()
                .filter_map(|e| e.value.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    values.sort();
    values.dedup();
    values
}

/// Decode the identity of the retail squad blueprint with this stem.
pub fn decode_retail_unit(vfs: &Vfs, sbps: &str) -> Option<LiveRetailUnit> {
    let file = format!("/{sbps}.rgd");
    let sbps_path = sorted_rgd_paths(vfs, "attrib/sbps/")
        .into_iter()
        .find(|p| p.ends_with(&file))?;
    let squad = read_rgd(vfs, &sbps_path)?;
    let squad_types = string_values(
        squad
            .root
            .get_path(&["squad_type_ext", "squad_type_list"])
            .and_then(RgdValue::as_table),
    );
    let loadout: Vec<String> = squad
        .root
        .get_path(&["squad_loadout_ext", "unit_list"])
        .and_then(RgdValue::as_table)?
        .entries
        .iter()
        .filter_map(|e| e.value.as_table())
        .filter_map(|unit| unit.get("type").and_then(RgdValue::as_str))
        .map(str::to_string)
        .collect();
    let ebps_paths = sorted_rgd_paths(vfs, "attrib/ebps/");
    let entities: Vec<(String, RgdFile, Vec<String>)> = loadout
        .into_iter()
        .filter_map(|ebps| {
            let file = format!("/{ebps}.rgd");
            let path = ebps_paths.iter().find(|p| p.ends_with(&file))?;
            let entity = read_rgd(vfs, path)?;
            let unit_types = string_values(
                entity
                    .root
                    .get_path(&["type_ext", "unit_type_list"])
                    .and_then(RgdValue::as_table),
            );
            Some((ebps, entity, unit_types))
        })
        .collect();
    // The weapon entity: the first typed `team_weapon` (a team weapon's gun), else the first.
    let pick = entities
        .iter()
        .position(|(_, _, types)| types.iter().any(|t| t == "team_weapon"))
        .unwrap_or(0);
    let (ebps, entity, unit_types) = entities.into_iter().nth(pick)?;
    let hardpoint_weapons = entity
        .root
        .get_path(&["combat_ext", "hardpoints"])
        .and_then(RgdValue::as_table)
        .map(|hps| {
            hps.get_all("hardpoint")
                .filter_map(RgdValue::as_table)
                .map(|hp| {
                    hp.get("weapon_table")
                        .and_then(RgdValue::as_table)
                        .map(|wt| {
                            wt.get_all("weapon")
                                .filter_map(RgdValue::as_table)
                                .map(|w| str_field(w, "weapon"))
                                .filter(|w| !w.is_empty())
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    Some(LiveRetailUnit {
        sbps_path,
        squad_types,
        ebps,
        unit_types,
        hardpoint_weapons,
    })
}

#[cfg(test)]
mod retail_roster_tests {
    use super::*;
    use crate::protocol::{RETAIL_BULLETINS, RETAIL_COMMANDERS};

    fn installed_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    fn num(vfs: &Vfs, path: &str, keys: &[&str]) -> f32 {
        let rgd = read_rgd(vfs, path).unwrap_or_else(|| panic!("no {path}"));
        rgd.root
            .get_path(keys)
            .and_then(RgdValue::as_f32)
            .unwrap_or_else(|| panic!("{path}: no {keys:?}"))
    }

    /// Prints the retail slot weapons as the JSON table `retail_slot_weapon` embeds:
    /// `cargo test -p poz2-sim --lib print_retail_slot_weapons -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_retail_slot_weapons() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let mut map = std::collections::BTreeMap::new();
        for stem in RETAIL_SLOT_WEAPON_STEMS {
            map.insert(*stem, decode_retail_weapon(&vfs, stem).expect(stem));
        }
        println!("{}", serde_json::to_string(&map).unwrap());
    }

    /// The embedded slot weapon table is exactly what the installed game's weapon files say.
    #[test]
    fn retail_slot_weapons_match_the_installed_game() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        for stem in RETAIL_SLOT_WEAPON_STEMS {
            let live = decode_retail_weapon(&vfs, stem).expect(stem);
            let table = retail_slot_weapon(stem).expect(stem);
            assert_eq!(
                serde_json::to_value(&live).unwrap(),
                serde_json::to_value(&table).unwrap(),
                "{stem}"
            );
        }
    }

    /// Prints every commander CP the sim disagrees with the installed game on:
    /// `cargo test -p poz2-sim --lib print_commander_cp_mismatches -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_commander_cp_mismatches() {
        use crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES;
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let idx = RgdPathIndex::build(&vfs);
        let truth = |path: &str| {
            let row = RETAIL_DOCTRINE_ABILITIES
                .iter()
                .find(|r| r.rgd_path == path);
            decode_commander_ability_cp(
                &vfs,
                &idx,
                path,
                row.map_or(&[][..], |r| r.abilities),
                row.map_or(&[][..], |r| r.squads),
            )
        };
        for row in RETAIL_DOCTRINE_ABILITIES {
            let t = truth(row.rgd_path).unwrap();
            if t != row.cp {
                println!("ROW {} table {} archive {t}", row.rgd_path, row.cp);
            }
        }
        let mut kinds = std::collections::BTreeSet::new();
        for c in RETAIL_COMMANDERS {
            for slot in &c.abilities {
                if let Some(k) = slot.sim_kind
                    && kinds.insert(format!("{k:?}"))
                {
                    let path = commander_ability_file(k).unwrap_or(slot.rgd_path);
                    let t = truth(path).unwrap();
                    if t != k.spec().0 {
                        println!("KIND {k:?} spec {} archive {t} ({path})", k.spec().0);
                    }
                }
            }
        }
    }

    /// Milestone 19 CP audit: every one of the 340 abilities the 68 retail commanders slot
    /// needs exactly the command points the installed game gates it behind (its unlock
    /// upgrade, cast ability and call-in squads), in the generated table, the offline and
    /// live stats, and the legacy sim ability it is bound to. Zero mismatches.
    #[test]
    fn commander_cp_matches_the_installed_game() {
        use crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES;
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let idx = RgdPathIndex::build(&vfs);
        let live = ArmyStatsDb::load_from_vfs(&vfs);
        let offline = ArmyStatsDb::defaults();
        let truth = |path: &str| {
            let row = RETAIL_DOCTRINE_ABILITIES
                .iter()
                .find(|r| r.rgd_path == path);
            decode_commander_ability_cp(
                &vfs,
                &idx,
                path,
                row.map_or(&[][..], |r| r.abilities),
                row.map_or(&[][..], |r| r.squads),
            )
            .unwrap_or_else(|| panic!("{path} does not load"))
        };
        assert_eq!(RETAIL_COMMANDERS.len(), 68);
        let mut slots = 0usize;
        let mut mismatches = Vec::new();
        for c in RETAIL_COMMANDERS {
            for slot in &c.abilities {
                slots += 1;
                let cp = truth(slot.rgd_path);
                let at = format!("{} / {}", c.name, slot.rgd_path);
                let row = RETAIL_DOCTRINE_ABILITIES
                    .iter()
                    .find(|r| r.rgd_path == slot.rgd_path);
                match row {
                    Some(row) if row.cp != cp => {
                        mismatches.push(format!("{at}: table {} vs {cp}", row.cp))
                    }
                    Some(_) => {}
                    None => mismatches.push(format!("{at}: no table row")),
                }
                for (which, db) in [("offline", &offline), ("live", &live)] {
                    let got = db.doctrine_ability(slot.rgd_path).map(|s| s.cp_required);
                    if got != Some(cp) {
                        mismatches.push(format!("{at}: {which} doctrine {got:?} vs {cp}"));
                    }
                }
                if let Some(kind) = slot.sim_kind {
                    let bound = commander_ability_file(kind).unwrap_or(slot.rgd_path);
                    let want = truth(bound);
                    if kind.spec().0 != want {
                        mismatches.push(format!("{at}: {kind:?} spec {} vs {want}", kind.spec().0));
                    }
                    for (which, db) in [("offline", &offline), ("live", &live)] {
                        let got = db.commander_ability(kind).map(|s| s.cp_required);
                        if got.is_some_and(|g| g != want) {
                            mismatches.push(format!("{at}: {which} {kind:?} {got:?} vs {want}"));
                        }
                    }
                }
            }
        }
        assert_eq!(slots, 340, "68 commanders x 5 slots");
        assert!(
            mismatches.is_empty(),
            "{} CP mismatches:\n{}",
            mismatches.len(),
            mismatches.join("\n")
        );
        // The cards JD named: Panzerfüsiliers are a 0-CP card.
        let pzf =
            "attrib/commander_ability/west_german/commander/ability/panzerfusiler_dispatch.rgd";
        assert_eq!(live.doctrine_ability(pzf).map(|s| s.cp_required), Some(0));
        assert_eq!(
            offline.doctrine_ability(pzf).map(|s| s.cp_required),
            Some(0)
        );
        assert_eq!(CommanderAbilityKind::PanzerfusilierDispatch.spec().0, 0);
    }

    /// Milestone 18 retail numbers: the 0-CP dispatches' initial recharge, the US base
    /// .50 cal, the medics' heal radius and each US vehicle's dismount squad.
    #[test]
    fn milestone18_retail_values_match_the_installed_game() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let idx = RgdPathIndex::build(&vfs);
        let db = ArmyStatsDb::load_from_vfs(&vfs);
        let mut checked = 0usize;
        for (key, ability, recharge) in crate::doctrine::RETAIL_INITIAL_RECHARGE {
            checked += 1;
            let path = idx
                .abilities
                .get(ability)
                .and_then(|p| p.first())
                .unwrap_or_else(|| panic!("no ability {ability}"));
            assert_eq!(
                num(&vfs, path, &["ability_bag", "recharge_time"]),
                recharge,
                "{ability}"
            );
            let row = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
                .iter()
                .find(|r| r.key() == key)
                .unwrap_or_else(|| panic!("no doctrine row {key}"));
            assert_eq!(row.cp, 0, "{key} costs no CP");
            assert_eq!(
                db.doctrine_ability(row.rgd_path).map(|s| s.cp_required),
                Some(0),
                "{key} live CP"
            );
        }

        let w =
            "attrib/weapon/aef/small_arms/machine_gun/heavy_machine_gun/aef_base_m2hb_50cal_mp.rgd";
        assert_eq!(
            num(&vfs, w, &["weapon_bag", "range", "max"]),
            crate::US_BASE_MG_RANGE_M
        );
        assert_eq!(
            num(&vfs, w, &["weapon_bag", "damage", "max"]),
            crate::US_BASE_MG_DAMAGE
        );
        assert_eq!(
            num(&vfs, w, &["weapon_bag", "tracking", "normal", "max_right"]),
            45.0
        );
        let supp = num(&vfs, w, &["weapon_bag", "suppression", "amount"]) * 100.0;
        assert!(
            (supp - crate::US_BASE_MG_SUPPRESSION).abs() < 1e-4,
            "{supp}"
        );
        for (k, d, a, p) in [
            ("near", 10.0, 0.6, 3.0),
            ("mid", 25.0, 0.55, 2.0),
            ("far", 45.0, 0.4, 1.5),
        ] {
            assert_eq!(num(&vfs, w, &["weapon_bag", "range", "distance", k]), d);
            assert!((num(&vfs, w, &["weapon_bag", "accuracy", k]) - a).abs() < 1e-4);
            assert!((num(&vfs, w, &["weapon_bag", "penetration", k]) - p).abs() < 1e-4);
        }
        let heal = "attrib/abilities/aef/always_on_ability/medic_auto_heal.rgd";
        let heal_radius = read_rgd(&vfs, heal).and_then(|r| {
            r.root
                .get_path(&[
                    "ability_bag",
                    "action_list",
                    "start_self_actions",
                    "target",
                    "area_info",
                    "radius",
                ])
                .and_then(RgdValue::as_f32)
        });
        assert_eq!(heal_radius, Some(crate::US_MEDIC_HEAL_RADIUS_M));

        // Each US vehicle's `recrewable_ext` driver squad.
        for (ebps, driver) in [
            (
                "attrib/ebps/races/aef/vehicles/dodge_wc51/dodge_wc51_ambulance_mp.rgd",
                "usf_medic_squad_mp",
            ),
            (
                "attrib/ebps/races/aef/vehicles/m4a3_sherman/m4a3_sherman_mp.rgd",
                "vehicle_crew_squad_mp",
            ),
            (
                "attrib/ebps/races/aef/vehicles/m8_greyhound/m8_greyhound_mp.rgd",
                "vehicle_crew_squad_mp",
            ),
        ] {
            let rgd = read_rgd(&vfs, ebps).unwrap_or_else(|| panic!("no {ebps}"));
            let list = rgd
                .root
                .get_path(&["recrewable_ext", "race_list"])
                .and_then(RgdValue::as_table)
                .unwrap();
            let found = list
                .get_all_by_hash(0x9e16_07e9)
                .chain(list.get_all("race"))
                .any(|v| {
                    let entries: Vec<&RgdTable> = match v.as_table() {
                        Some(t) if t.get("ext_key").is_some() => vec![t],
                        Some(t) => t
                            .entries
                            .iter()
                            .filter_map(|e| e.value.as_table())
                            .collect(),
                        None => Vec::new(),
                    };
                    entries.iter().any(|e| {
                        e.get("ext_key").and_then(RgdValue::as_str) == Some("aef")
                            && e.get_path(&["info", "driver_squad_blueprint"])
                                .and_then(RgdValue::as_str)
                                == Some(driver)
                    })
                });
            assert!(found, "{ebps} dismounts {driver}");
            checked += 1;
        }
        eprintln!(
            "milestone 18: {checked} retail checks against {}",
            vfs.root_dir.display()
        );
    }

    fn race(faction: Faction) -> &'static str {
        faction.code()
    }

    /// The seeded commander rows are exactly what the installed game states.
    #[test]
    fn retail_commanders_match_the_installed_game() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let live = decode_retail_commanders(&vfs);
        assert_eq!(live.len(), RETAIL_COMMANDERS.len());
        for (seed, live) in RETAIL_COMMANDERS.iter().zip(&live) {
            assert_eq!(seed.rgd_path, live.rgd_path);
            assert_eq!(
                Some(seed.server_id as i32),
                live.server_id,
                "{}",
                seed.rgd_path
            );
            assert_eq!(vec![race(seed.faction).to_string()], live.races);
            assert_eq!(seed.name, live.name);
            assert_eq!(seed.portrait_icon, live.portrait_icon);
            let seeded: Vec<_> = seed
                .abilities
                .iter()
                .map(|slot| (slot.rgd_path.to_string(), slot.name.to_string()))
                .collect();
            assert_eq!(seeded, live.abilities, "{}", seed.rgd_path);
        }
    }

    /// The seeded bulletin rows are exactly what the installed game states.
    #[test]
    fn retail_bulletins_match_the_installed_game() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let live = decode_retail_bulletins(&vfs);
        assert_eq!(live.len(), RETAIL_BULLETINS.len());
        for (seed, live) in RETAIL_BULLETINS.iter().zip(&live) {
            assert_eq!(seed.rgd_path, live.rgd_path);
            assert_eq!(
                Some(seed.server_id as i32),
                live.server_id,
                "{}",
                seed.rgd_path
            );
            let mut races = live.races.clone();
            races.sort_by_key(|code| Faction::from_code(code).map(|f| f as u8));
            let seeded: Vec<_> = seed.factions.iter().map(|f| race(*f).to_string()).collect();
            assert_eq!(seeded, races, "{}", seed.rgd_path);
            assert_eq!(seed.name, live.name);
            assert_eq!(seed.effect, live.effect);
            assert_eq!(seed.icon, live.icon);
            assert_eq!(seed.category, live.category);
            assert_eq!(seed.rarity, live.rarity);
        }
    }

    /// A slot's `sim_kind` is set exactly when the stats loader binds that kind to the
    /// slot's retail file, so the picker never shows a slot as working that the sim does
    /// not load.
    #[test]
    fn retail_slot_kinds_follow_the_stats_bindings() {
        let bound: Vec<(CommanderAbilityKind, &str)> = SOVIET_ABILITY_FILES
            .iter()
            .map(|(kind, path, _, _)| (*kind, *path))
            .chain(DOCTRINE_ABILITY_FILES.iter().copied())
            .collect();
        for commander in RETAIL_COMMANDERS {
            for slot in &commander.abilities {
                let binding = bound.iter().find(|(_, path)| *path == slot.rgd_path);
                assert_eq!(
                    slot.sim_kind,
                    binding.map(|(kind, _)| *kind),
                    "{} slot {}",
                    commander.name,
                    slot.rgd_path
                );
            }
        }
        for (kind, _) in &bound {
            assert_eq!(
                commander_ability_file(*kind),
                bound.iter().find(|(k, _)| k == kind).map(|(_, path)| *path)
            );
        }
    }
}

#[cfg(test)]
mod retail_bulletin_effect_tests {
    use super::*;
    use crate::protocol::{
        BULLETIN_GRENADE_ABILITIES, BulletinApply, BulletinFilter, BulletinSupport, ModifierOp,
        ModifierReach, RETAIL_BULLETIN_EFFECTS, RETAIL_BULLETINS, RETAIL_UNIT_IDENTITIES,
        RetailBulletin, RetailUnitIdentity,
    };

    fn installed_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    fn filter_text(filter: BulletinFilter) -> String {
        match filter {
            BulletinFilter::Player => "player".to_string(),
            BulletinFilter::UnitType(t) => format!("unit:{t}"),
            BulletinFilter::SquadType(t) => format!("squad:{t}"),
            BulletinFilter::Unsupported => "unsupported".to_string(),
        }
    }

    fn apply_text(apply: BulletinApply) -> &'static str {
        match apply {
            BulletinApply::Weapon(_) => "apply_to_weapon",
            BulletinApply::WeaponType => "apply_to_weapon_type",
            BulletinApply::Entity => "apply_to_entity",
            BulletinApply::Squad => "apply_to_squad",
            BulletinApply::SquadType => "apply_to_squad_type",
            BulletinApply::EntityType => "apply_to_entity_type",
            BulletinApply::Ability => "apply_to_ability",
            BulletinApply::Upgrade => "apply_to_upgrade",
        }
    }

    /// Every seeded bulletin effect is exactly what the installed game's reward upgrade
    /// states: filter, modifier, application, target, usage and value.
    #[test]
    fn retail_bulletin_effects_match_the_installed_game() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let live = decode_retail_bulletin_effects(&vfs);
        assert_eq!(live.len(), RETAIL_BULLETIN_EFFECTS.len());
        for (seed, live) in RETAIL_BULLETIN_EFFECTS.iter().zip(&live) {
            let at = &live.rgd_path;
            assert_eq!(Some(seed.server_id as i32), live.server_id, "{at}");
            assert_eq!(seed.reward_upgrade, live.reward_upgrade, "{at}");
            assert_eq!(seed.modifiers.len(), live.modifiers.len(), "{at}");
            // The archive's entry order groups repeated action keys differently from the
            // seed; compare the rows as sets.
            let key = |filter: String, modifier: &str, target: String, value: f32| {
                (modifier.to_string(), filter, target, value.to_bits())
            };
            let mut seeded: Vec<_> = seed.modifiers.iter().collect();
            seeded.sort_by_key(|m| {
                let target = match m.apply {
                    BulletinApply::Weapon(hp) => format!("hardpoint_{hp:02}"),
                    _ => m.target.to_string(),
                };
                key(
                    filter_text(m.filter),
                    m.stat.retail_modifier(),
                    target,
                    m.value,
                )
            });
            let mut lived: Vec<_> = live.modifiers.iter().collect();
            lived.sort_by_key(|l| {
                let target = match l.target.strip_prefix("hardpoint_") {
                    Some(n) => format!("hardpoint_{:02}", n.parse::<u8>().unwrap_or(0)),
                    None => l.target.clone(),
                };
                key(l.filter.clone(), &l.modifier, target, l.value)
            });
            for (m, l) in seeded.into_iter().zip(lived) {
                assert_eq!(filter_text(m.filter), l.filter, "{at}");
                assert_eq!(m.stat.retail_modifier(), l.modifier, "{at}");
                assert_eq!(m.value, l.value, "{at} {}", l.modifier);
                let is_action = l.application_type.is_empty();
                if is_action {
                    continue;
                }
                assert_eq!(apply_text(m.apply), l.application_type, "{at}");
                let usage = match m.op {
                    ModifierOp::Multiply => "multiplication",
                    ModifierOp::Add => "addition",
                    ModifierOp::Enable => "enable",
                };
                assert_eq!(usage, l.usage_type, "{at}");
                match m.apply {
                    BulletinApply::Weapon(hp) => {
                        let live_hp: u8 = l
                            .target
                            .trim_start_matches("hardpoint_")
                            .parse()
                            .expect("hardpoint target");
                        assert_eq!(hp, live_hp, "{at}");
                    }
                    _ => assert_eq!(m.target, l.target, "{at}"),
                }
            }
        }
    }

    /// The generated doctrine table (`tools/doctrine-table/gen_doctrine_table.py`) is what
    /// the installed game states: every one of the 218 abilities the 67 commanders use loads
    /// live, with its name, icon, CP and price, and every call-in squad reads its own sbps.
    #[test]
    fn doctrine_table_matches_the_installed_game() {
        use crate::doctrine::DoctrineEffect;
        use crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES;
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let db = ArmyStatsDb::load_from_vfs(&vfs);
        let mut mismatches = Vec::new();
        for row in RETAIL_DOCTRINE_ABILITIES {
            let spec = db.doctrine_ability(row.rgd_path).unwrap();
            assert!(spec.live, "{} did not load live", row.rgd_path);
            assert!(!spec.display_name.is_empty() && !spec.icon_name.is_empty());
            let granted = read_rgd(&vfs, row.rgd_path).and_then(|ca| {
                let bag = ca.root.get("commander_ability_bag")?.as_table()?;
                bag.get("upgrade")?.as_str().map(str::to_string)
            });
            // Two British cards grant no upgrade; their row keeps the one they touch.
            if granted
                .as_deref()
                .is_some_and(|g| !g.is_empty() && g != row.upgrade)
            {
                mismatches.push(format!(
                    "{} upgrade {granted:?} vs {}",
                    row.rgd_path, row.upgrade
                ));
            }
            if spec.cp_required != row.cp && row.cp > 0 {
                mismatches.push(format!(
                    "{} cp {} vs {}",
                    row.rgd_path, spec.cp_required, row.cp
                ));
            }
            if spec.icon_name != row.icon {
                mismatches.push(format!(
                    "{} icon {} vs {}",
                    row.rgd_path, spec.icon_name, row.icon
                ));
            }
            if row.is_construction_unlock() || row.is_base_unit_unlock() {
                // BUG-095: the card is the bare retail upgrade (`upgrade_bag/time_cost` all
                // zero); the table's fallback price (`forward_hq` 250/40) is the old modal
                // ability the card no longer casts.
                if spec.cost_mp + spec.cost_mun + spec.cost_fuel > 0.0 {
                    mismatches.push(format!("{} is a free retail upgrade", row.rgd_path));
                }
            } else if matches!(row.key(), "pathfinders_recon" | "heat_shells") {
                // Milestone 72 (BUG-363, BUG-372): the table prices the ability the squad or
                // vehicle uses later, not the card.
                // `live_m72_card_numbers_match_the_archive` holds the card.
            } else if row.mp + row.mun + row.fuel > 0.0
                && ((spec.cost_mp - row.mp).abs() > 0.5
                    || (spec.cost_mun - row.mun).abs() > 0.5
                    || (spec.cost_fuel - row.fuel).abs() > 0.5)
            {
                mismatches.push(format!(
                    "{} cost {}/{}/{} vs {}/{}/{}",
                    row.rgd_path,
                    spec.cost_mp,
                    spec.cost_mun,
                    spec.cost_fuel,
                    row.mp,
                    row.mun,
                    row.fuel
                ));
            }
            if let DoctrineEffect::CallIn { squads, .. } = row.effect() {
                for sbps in squads {
                    let bp = db.doctrine_unit(sbps).unwrap();
                    assert!(!bp.display_name.is_empty(), "{sbps}");
                    // Retail prices the Commando glider at nothing (`cost_ext` 0): the call-in
                    // carries the price, checked below (Milestone 63, BUG-210).
                    // The Goliath is paid in munitions alone.
                    assert!(
                        bp.cost_mp + bp.cost_mun + bp.cost_fuel > 0.0 || sbps.contains("/glider/"),
                        "{sbps} has no price"
                    );
                    assert!(bp.hp_per_model > 0.0, "{sbps}");
                }
                assert!(
                    spec.cost_mp + spec.cost_mun + spec.cost_fuel > 0.0,
                    "{}",
                    row.rgd_path
                );
            }
        }
        assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    }

    /// Prints the `u(...)` identity rows of every doctrine call-in squad that has none yet:
    /// `cargo test -p poz2-sim --lib print_doctrine_unit_identities -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn print_doctrine_unit_identities() {
        use crate::doctrine::{role_for_sbps, sbps_stem};
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let mut seen = std::collections::BTreeSet::new();
        for row in crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES {
            for sbps in row.squads {
                let stem = sbps_stem(sbps);
                if RetailUnitIdentity::by_sbps(stem).is_some() || !seen.insert(stem.to_string()) {
                    continue;
                }
                let Some(live) = decode_retail_unit(&vfs, stem) else {
                    println!("// no decode: {stem}");
                    continue;
                };
                let faction = sbps.split('/').nth(3).and_then(Faction::from_code).unwrap();
                let role = role_for_sbps(sbps);
                let body = if role.is_vehicle() {
                    "Vehicle"
                } else if role.is_team_weapon() {
                    "TeamWeapon"
                } else {
                    "Infantry"
                };
                let indirect = matches!(role, SquadRole::Mortar | SquadRole::RocketArtillery);
                let hp = live
                    .hardpoint_weapons
                    .iter()
                    .position(|w| !w.is_empty())
                    .map(|i| format!("Some({})", i + 1))
                    .unwrap_or_else(|| "None".into());
                let list = |v: &[String]| {
                    v.iter()
                        .map(|t| format!("{t:?}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                println!(
                    "    u({stem:?}, {:?}, Faction::{faction:?}, UnitBody::{body}, {indirect}, {hp}, &[], None, &[{}], &[{}]),",
                    live.ebps,
                    list(&live.squad_types),
                    list(&live.unit_types)
                );
            }
        }
    }

    /// Every unit identity is what its retail squad blueprint and first entity state.
    #[test]
    fn retail_unit_identities_match_the_installed_game() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        for unit in RETAIL_UNIT_IDENTITIES {
            let live =
                decode_retail_unit(&vfs, unit.sbps).unwrap_or_else(|| panic!("{}", unit.sbps));
            assert!(
                live.sbps_path
                    .contains(&format!("/races/{}/", unit.faction.code())),
                "{} lives under {}",
                unit.sbps,
                live.sbps_path
            );
            assert_eq!(unit.ebps, live.ebps, "{}", unit.sbps);
            assert_eq!(
                unit.squad_types,
                live.squad_types.as_slice(),
                "{}",
                unit.sbps
            );
            assert_eq!(unit.unit_types, live.unit_types.as_slice(), "{}", unit.sbps);
            for hp in unit.weapon_hardpoint.iter().chain(unit.barrage_hardpoints) {
                let weapons = live
                    .hardpoint_weapons
                    .get(*hp as usize - 1)
                    .unwrap_or_else(|| panic!("{} hardpoint {hp}", unit.sbps));
                assert!(!weapons.is_empty(), "{} hardpoint {hp} is empty", unit.sbps);
            }
        }
    }

    /// The effect table lines up with the catalog, and every modifier names armies the
    /// bulletin serves.
    #[test]
    fn every_retail_bulletin_has_its_effects_row() {
        assert_eq!(RETAIL_BULLETIN_EFFECTS.len(), RETAIL_BULLETINS.len());
        for (row, fx) in RETAIL_BULLETINS.iter().zip(RETAIL_BULLETIN_EFFECTS) {
            assert_eq!(row.server_id, fx.server_id, "{}", row.rgd_path);
            assert!(std::ptr::eq(row.effects(), fx));
            for m in fx.modifiers {
                assert!(!m.armies.is_empty(), "{}", row.rgd_path);
                assert!(
                    m.armies.iter().all(|f| row.factions.contains(f)),
                    "{} modifier armies {:?} outside {:?}",
                    row.rgd_path,
                    m.armies,
                    row.factions
                );
                assert!(m.value.is_finite());
            }
        }
    }

    /// Every blueprint the sim fields names a retail squad with an identity of its own
    /// army, and every identity is fielded.
    #[test]
    fn sim_blueprints_carry_their_retail_squad() {
        for db in [ArmyStatsDb::defaults()] {
            let mut fielded: Vec<(Faction, String)> = Vec::new();
            for faction in Faction::all() {
                for role in [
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
                ] {
                    let bp = db.get_for_faction(faction, role);
                    fielded.push((faction, bp.retail_squad.clone()));
                }
                fielded.push((
                    faction,
                    db.heavy_tank_for_faction(faction).retail_squad.clone(),
                ));
            }
            for bp in [
                &db.soviet_guards,
                &db.soviet_shocks,
                &db.soviet_hm120,
                &db.soviet_t34_85,
                &db.soviet_kv8,
                &db.soviet_kv1,
            ] {
                fielded.push((Faction::Soviet, bp.retail_squad.clone()));
            }
            fielded.push((Faction::Soviet, "t-70m_mp".to_string()));
            // The WC51 Ambulance is trained from the US Forces HQ roster.
            assert!(
                crate::protocol::RETAIL_ROSTER
                    .iter()
                    .any(|unit| unit.sbps == "dodge_wc51_ambulance_squad_mp")
            );
            fielded.push((
                Faction::UsForces,
                "dodge_wc51_ambulance_squad_mp".to_string(),
            ));
            // The rest of the retail roster and the British Company Post tanks.
            for unit in crate::protocol::RETAIL_ROSTER
                .iter()
                .chain(crate::base::british_company_tanks::BRITISH_SPEC_ROSTER)
            {
                fielded.push((unit.faction, db.roster_blueprint(unit).retail_squad));
            }
            // Doctrine call-ins field the commander's own squads.
            for row in crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES {
                let faction = row.race().expect("doctrine row race");
                for path in row.squads {
                    let bp = db
                        .doctrine_unit(path)
                        .unwrap_or_else(|| panic!("no doctrine unit {path}"));
                    fielded.push((faction, bp.retail_squad.clone()));
                }
            }
            for (faction, sbps) in &fielded {
                let unit = RetailUnitIdentity::by_sbps(sbps)
                    .unwrap_or_else(|| panic!("{faction:?} fields {sbps:?} with no identity"));
                assert_eq!(unit.faction, *faction, "{sbps}");
            }
            for unit in RETAIL_UNIT_IDENTITIES {
                assert!(
                    fielded.iter().any(|(_, sbps)| sbps == unit.sbps),
                    "{} is not fielded",
                    unit.sbps
                );
            }
        }
        let db = ArmyStatsDb::defaults();
        assert_eq!(
            db.grenade_for_faction(Faction::Soviet).id,
            BULLETIN_GRENADE_ABILITIES[0].0
        );
    }

    /// Spot checks of the support rule against the retail files.
    #[test]
    fn bulletin_support_follows_what_the_sim_models() {
        let row = |id| RetailBulletin::by_server_id(id).unwrap();
        // Officer Training: Infantry — reload on Conscripts / Grenadiers.
        assert_eq!(
            row(6100).support(Faction::Soviet),
            BulletinSupport::Supported
        );
        assert_eq!(
            row(6100).support(Faction::Wehrmacht),
            BulletinSupport::Supported
        );
        assert_eq!(
            row(6100).support(Faction::UsForces),
            BulletinSupport::WrongArmy
        );
        // Brotherly Love — Maxim burst rate of fire, now scaled on the burst length.
        assert_eq!(
            row(5834).support(Faction::Soviet),
            BulletinSupport::Supported
        );
        // Cunning Tiger — turret traverse on the modeled main gun
        // (`Squad::turret_traverse_rad_per_sec`, milestone 18).
        assert_eq!(
            row(389793).support(Faction::Wehrmacht),
            BulletinSupport::Supported
        );
        // Turn It Around! — ZiS-3 gun-entity rotation pivots the team weapon (milestone 18).
        assert_eq!(
            row(387936).support(Faction::Soviet),
            BulletinSupport::Supported
        );
        // Stick to Your Guns — PaK 40 gun-entity received accuracy (milestone 70).
        assert_eq!(
            row(388396).support(Faction::Wehrmacht),
            BulletinSupport::Supported
        );
        // 10-lb High Explosive Shell: the retail upgrade has no actions.
        assert_eq!(
            row(450515).support(Faction::British),
            BulletinSupport::NoRetailEffect
        );
        // Outranged — ML-20 reload on weapon hardpoints 2 and 4: the barrage guns
        // (milestone 70).
        let outranged = RETAIL_BULLETINS
            .iter()
            .find(|b| b.rgd_path.ends_with("ml20/kill_fh18_ml20.rgd"))
            .unwrap();
        assert_eq!(
            outranged.support(Faction::Soviet),
            BulletinSupport::Supported
        );
        // Artillery Production II: ML-20 build time now reaches the call-in.
        assert_eq!(
            row(5858).support(Faction::Soviet),
            BulletinSupport::Supported
        );
        // Artillery Production I: the Katyusha half is Soviet, the Panzerwerfer half German.
        let fx = row(5857);
        assert!(
            fx.modifiers_for(Faction::Soviet)
                .all(|m| m.target == "katyusha_bm-13n_squad_mp")
        );
        assert_eq!(fx.support(Faction::Soviet), BulletinSupport::Supported);
        assert_eq!(fx.support(Faction::Wehrmacht), BulletinSupport::Supported);
        // Infantry Production II: Guards and Shock call-ins plus Penal build time.
        assert_eq!(
            row(5864).support(Faction::Soviet),
            BulletinSupport::Supported
        );
        for m in row(5864).modifiers_for(Faction::Soviet) {
            assert_eq!(m.reach(Faction::Soviet), ModifierReach::Applied, "{m:?}");
        }
    }

    /// Prints every bulletin's support per army: `cargo test -p poz2-sim --lib
    /// bulletin_support_report -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn bulletin_support_report() {
        for faction in Faction::all() {
            for row in faction.bulletin_roster() {
                let support = row.support(faction);
                let reaches: Vec<String> = row
                    .modifiers_for(faction)
                    .map(|m| format!("{}={:?}", m.stat.label(), m.reach(faction)))
                    .collect();
                println!(
                    "{faction:?}\t{:?}\t{}\t{}\t{}",
                    support,
                    row.name,
                    row.effect,
                    reaches.join(", ")
                );
            }
        }
    }

    /// Per-army counts: sourced rows, equippable rows (with effect / inert) and locked rows
    /// by reason. A change here means the sim gained or lost a mechanic; update on purpose.
    #[test]
    fn bulletin_support_counts_by_army() {
        let mut lines = Vec::new();
        for faction in Faction::all() {
            let roster = faction.bulletin_roster();
            let (mut supported, mut inert, mut absent, mut missing) = (0, 0, 0, 0);
            for row in &roster {
                match row.support(faction) {
                    BulletinSupport::Supported => supported += 1,
                    BulletinSupport::NoRetailEffect => inert += 1,
                    BulletinSupport::NotInThisBuild => absent += 1,
                    BulletinSupport::MechanicMissing(_) => missing += 1,
                    BulletinSupport::WrongArmy => unreachable!(),
                }
            }
            lines.push((faction, roster.len(), supported, inert, absent, missing));
        }
        for line in &lines {
            println!("{line:?}");
        }
        let total: usize = lines.iter().map(|l| l.1).sum();
        assert!(total >= RETAIL_BULLETINS.len());
        assert!(lines.iter().all(|l| l.1 == l.2 + l.3 + l.4 + l.5));
        // (army, sourced, supported, inert in retail, units not in this build, mechanic missing)
        assert_eq!(
            lines,
            vec![
                // Before the doctrine engine: Soviet (108, 84, 1, 17, 6), Wehrmacht
                // (103, 66, 0, 32, 5), USF (59, 30, 1, 27, 1), OKW (58, 27, 0, 26, 5),
                // British (40, 21, 2, 17, 0). Before milestone 18 (team-weapon pivot, turret
                // traverse): Soviet (108, 96, 1, 9, 2), Wehrmacht (103, 84, 0, 17, 2),
                // USF (59, 41, 1, 16, 1), OKW (58, 40, 0, 16, 2).
                // Milestone 70 (BUG-290): auras, emplacements, kit abilities and upgrades,
                // barrage reload and thirteen more unit identities. No mechanic is missing;
                // what stays inert names a unit the sim does not field. Milestone 72: the
                // Centaur is fielded (BUG-146) and the vehicles' own packages are on the card
                // (BUG-340). The behavioral parity audit fields the British Assault Officer, #55
                // the infrared half-track.
                (Faction::Soviet, 108, 107, 1, 0, 0),
                (Faction::Wehrmacht, 103, 102, 0, 1, 0),
                (Faction::UsForces, 71, 70, 1, 0, 0),
                (Faction::Okw, 58, 57, 0, 1, 0),
                (Faction::British, 40, 38, 2, 0, 0),
            ]
        );
        // Unique retail bulletins some army can equip: 191 of 320 before the doctrine
        // engine, 313 before milestone 18, 318 before milestone 25, 329 of 332 before milestone 70,
        // which opened the last three: a gun's received accuracy (PaK 40) and the two officer
        // auras.
        let equippable = RETAIL_BULLETINS
            .iter()
            .filter(|b| b.factions.iter().any(|f| b.support(*f).is_equippable()))
            .count();
        assert_eq!(equippable, 332);
        let slots: usize = lines.iter().map(|l| l.2 + l.3 + l.4).sum();
        assert_eq!((slots, total), (380, 380));
    }
}
