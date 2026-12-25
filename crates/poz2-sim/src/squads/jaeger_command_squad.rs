//! The Jaeger Command Squad.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::*;
use crate::protocol::{SquadRole, SquadUpgrade};

// ---------------------------------------------------------------------------------------
// 4. Jaeger Command Squad (`jaeger_officer_squad_mp`)
// ---------------------------------------------------------------------------------------

/// Retail stem of the Jaeger Command Squad the `jaeger_commander` call-in fields.
pub const JAEGER_COMMAND_SQUAD: &str = "jaeger_officer_squad_mp";
/// `squad_loadout_ext`: five `jaeger_officer_mp`.
pub const JAEGER_COMMAND_MODELS: u32 = 5;
/// `jaeger_officer_mp` `health_ext.hitpoints`.
pub const JAEGER_COMMAND_HP: f32 = 80.0;
/// `jaeger_officer_mp` `sight_ext.sight_package.outer_radius`.
pub const JAEGER_COMMAND_SIGHT_M: f32 = 42.0;
/// `jaeger_officer_mp` `combat_ext.target_size`.
pub const JAEGER_COMMAND_TARGET_SIZE: f32 = 0.91;
/// `jaeger_officer_mp` `moving_ext.speed_max`.
pub const JAEGER_COMMAND_SPEED: f32 = 3.0;
/// `squad_population_ext.personnel_pop` 3 plus `population_ext.personnel_pop` 1 for each
/// of the five `jaeger_officer_mp` (BUG-145: the squad share alone was counted before).
pub const JAEGER_COMMAND_POP: u32 = 8;
/// `squad_action_apply_ext`: three permanent `jaeger_g43_rifle_item_mp` at spawn.
pub const JAEGER_COMMAND_G43_CARRIERS: u32 = 3;

/// Retail weapon of `jaeger_g43_rifle_item_mp`.
pub const JAEGER_G43_WEAPON: &str = "jaeger_g43_rifle_mp";

/// Whether `sq` is the Jaeger Command Squad.
pub fn is_jaeger_command_squad(sq: &Squad) -> bool {
    sq.retail_squad == JAEGER_COMMAND_SQUAD
}

/// The Jaeger Command Squad's offline blueprint, built on the Grenadier blueprint (the
/// soldiers' `grenadier_kar_98k_rifle_mp`), never the Panzergrenadier one: retail
/// `jaeger_officer_mp` carries a Kar 98k and a flare pistol, and three of the five also get
/// a G43 at spawn ([`jaeger_g43_weapon`]).
pub fn jaeger_command_blueprint(grenadier: &UnitBlueprintStats) -> UnitBlueprintStats {
    let mut bp = grenadier.clone();
    bp.display_name = "Jaeger Command Squad".to_string();
    bp.help_text = "Jaeger officer squad: camouflaged in cover, rifle grenades, flares and \
                    interrogation."
        .to_string();
    bp.brief_text = "Officer, anti-infantry.".to_string();
    bp.role = SquadRole::EliteInfantry;
    bp.models = JAEGER_COMMAND_MODELS;
    bp.hp_per_model = JAEGER_COMMAND_HP;
    bp.vision_radius = JAEGER_COMMAND_SIGHT_M;
    bp.target_size = JAEGER_COMMAND_TARGET_SIZE;
    bp.speed = JAEGER_COMMAND_SPEED;
    bp.popcap = JAEGER_COMMAND_POP;
    bp.retail_squad = JAEGER_COMMAND_SQUAD.to_string();
    bp
}

/// `jaeger_g43_rifle_mp` (`AttribArchive.sga`): damage 16, range 6 / 18 / 35 m, accuracy
/// 0.633 / 0.483 / 0.426, cooldown 0.5-1.0 s (x0.25 / 0.75 / 1.5), reload 2.0-3.5 s every
/// 8 shots, fire aim 0.25-0.5 s (x0.25 / 1.5 / 3.5), wind-down 0.25 s, moving accuracy x0.8
/// and cooldown x0.5. Cover tables and area effect follow the Kar 98k `base`.
pub fn jaeger_g43_weapon(base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    w.name = "G43 Rifle".to_string();
    w.damage = 16.0;
    (w.range_near, w.range_mid, w.range_far) = (6.0, 18.0, 35.0);
    (w.acc_near, w.acc_mid, w.acc_far) = (0.633, 0.483, 0.426);
    (w.pen_near, w.pen_mid, w.pen_far) = (1.0, 1.0, 1.0);
    w.cooldown_secs = 0.75;
    (w.cd_mult_near, w.cd_mult_mid, w.cd_mult_far) = (0.25, 0.75, 1.5);
    w.reload_secs = 2.75;
    w.mag_size = 9;
    w.rounds_per_burst = 1;
    w.aim_time_secs = 0.375;
    (w.aim_mult_near, w.aim_mult_mid, w.aim_mult_far) = (0.25, 1.5, 3.5);
    w.wind_up_secs = 0.0;
    w.wind_down_secs = 0.25;
    w.moving_acc_mult = 0.8;
    w.moving_cooldown_mult = 0.5;
    w.disable_moving_firing = false;
    w.suppression_per_shot = 0.0;
    w
}

impl SimWorld {
    /// A freshly fielded Jaeger Command Squad: three G43s and Ambush camouflage from the
    /// start (`squad_action_apply_ext`: `slot_item_add` x3, `upgrade_add
    /// ambush_camou_package`).
    pub(crate) fn outfit_jaeger_command_squad(sq: &mut Squad) {
        if !is_jaeger_command_squad(sq) {
            return;
        }
        // Milestone 63 (BUG-205): the live blueprint already hands out the retail
        // `jaeger_g43_rifle_mp` ([`UnitBlueprintStats::spawn_weapons`]); this hand-made copy
        // is the offline stand-in and now carries the G43's own stem, not the Kar 98k's.
        if !sq
            .slot_weapons
            .iter()
            .any(|s| s.weapon.weapon_stem == JAEGER_G43_WEAPON || s.weapon.name == "G43 Rifle")
        {
            let mut weapon = jaeger_g43_weapon(&sq.weapon);
            weapon.weapon_stem = JAEGER_G43_WEAPON.to_string();
            let mag = weapon.mag_size.max(1);
            sq.slot_weapons.push(SlotWeapon {
                upgrade: None,
                commander_upgrade: None,
                weapon,
                carriers: JAEGER_COMMAND_G43_CARRIERS,
                cooldown_secs: 0.0,
                mag_remaining: mag,
                // `jaeger_g43_rifle_item_mp`: `slot_size` 0, `drop_rate` 0.
                fixed: true,
                item_slots: 0,
            });
        }
        if !sq.squad_upgrades.contains(&SquadUpgrade::AmbushCamo) {
            sq.squad_upgrades.push(SquadUpgrade::AmbushCamo);
        }
    }
}
