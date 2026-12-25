//! The Universal Carrier's Vickers K, Wasp and firing arc.
//!
//! The Vickers K and Wasp are entity upgrades (the squad card lists none).
//!
//! * **Vickers K (BUG-404).** `vickers_k_universal_carrier` `tracking/normal` `max_left` -45,
//!   `max_right` 45: it fires only inside 45° either side of the hull's nose.
//! * **Universal Carrier arc (BUG-477).** The carrier's hull weapons (stock gun, Vickers K,
//!   Wasp) lay only [`UC_FORWARD_HALF_ARC_DEG`] either side of the nose; a halted carrier
//!   turns its hull onto a target outside it, one on the move holds its fire.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{PlayerId, Squad, SquadId, SquadRole};
use crate::abilities::squad_kit_card::{RetailUpgradeView, UpgradeLockReason};
use crate::indirect::base_artillery::platoon_open;
use crate::squad_kits::{RetailSquadUpgradeSpec, UpgradeArchetype};
use crate::stats::{CoverMods, WeaponStats};

/// `universal_carrier_vickers_k_package_upgrade_mp`: 60 munitions, 20 s, ui position 1.
pub const UC_VICKERS_STEM: &str = "universal_carrier_vickers_k_package_upgrade_mp";
/// `universal_carrier_wasp_package_upgrade_mp`: 75 munitions, 20 s, ui position 2.
pub const UC_WASP_STEM: &str = "universal_carrier_wasp_package_upgrade_mp";

pub const UC_VICKERS_COST_MUN: f32 = 60.0;
pub const UC_WASP_COST_MUN: f32 = 75.0;
pub const UC_UPGRADE_SECS: f32 = 20.0;

pub fn is_uc_upgrade_stem(stem: &str) -> bool {
    stem == UC_VICKERS_STEM || stem == UC_WASP_STEM
}

pub fn is_universal_carrier(sq: &Squad) -> bool {
    sq.role == SquadRole::ScoutVehicle
        && (sq.retail_squad.contains("universal_carrier")
            || sq
                .display_name
                .to_ascii_lowercase()
                .contains("universal carrier"))
}

pub fn vickers_k_weapon(base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    w.name = "Vickers K".to_string();
    w.weapon_stem = "vickers_k_universal_carrier".to_string();
    w.damage = 4.0;
    w.range_near = 0.0;
    w.range_mid = 20.0;
    // `range.max` 40 is how far it fires; `distance.far` 35 only starts the far band.
    w.range_far = 40.0;
    w.range_far_band = 35.0;
    w.acc_near = 0.60;
    w.acc_mid = 0.55;
    w.acc_far = 0.50;
    w.pen_near = 2.6;
    w.pen_mid = 2.5;
    w.pen_far = 2.4;
    w.cooldown_secs = 1.375;
    w.reload_secs = 4.35;
    w.mag_size = 10;
    w.rounds_per_burst = 8;
    w.burst_duration_secs = 0.625;
    w.burst_rate_of_fire = 12.0;
    w.aoe_radius = 2.0;
    w.is_cannon = false;
    w.is_mortar = false;
    w.disable_moving_firing = false;
    w.moving_acc_mult = 0.6;
    w.moving_cooldown_mult = 0.25;
    w.cover_table.heavy = CoverMods::new(0.5, 0.5, 0.1);
    w.cover_table.light = CoverMods::new(0.5, 1.0, 0.5);
    w.cover_table.garrison = CoverMods::new(0.55, 0.5, 0.0);
    w.cover_table.negative = CoverMods::new(1.25, 1.25, 1.5);
    w
}

pub fn wasp_weapon(base: &WeaponStats) -> WeaponStats {
    let mut w = base.clone();
    w.name = "Wasp Flamethrower".to_string();
    w.weapon_stem = "universal_carrier_ronson_flamethrower_system_mp".to_string();
    w.projectile_stem = "churchill_vehicle_flamethrowers_mp".to_string();
    w.damage = 10.0;
    w.range_near = 10.0;
    w.range_mid = 20.0;
    w.range_far = 30.0;
    w.acc_near = 1.0;
    w.acc_mid = 1.0;
    w.acc_far = 1.0;
    w.pen_near = 2.5;
    w.pen_mid = 2.5;
    w.pen_far = 2.5;
    w.cooldown_secs = 2.5;
    w.reload_secs = 4.5;
    w.mag_size = 7;
    w.rounds_per_burst = 1;
    w.burst_duration_secs = 2.0;
    w.aoe_radius = 2.0;
    w.is_cannon = false;
    w.is_mortar = false;
    w.disable_moving_firing = false;
    w.moving_acc_mult = 0.5;
    // Live `tp_*` rows: only garrison cover takes extra damage (×1.25).
    w.cover_table.garrison = CoverMods::new(1.0, 1.25, 0.0);
    w.cover_table.heavy = CoverMods::new(1.0, 1.0, 0.1);
    w.cover_table.light = CoverMods::new(1.0, 1.0, 0.5);
    w.cover_table.negative = CoverMods::new(1.0, 1.0, 1.5);
    w
}

/// The spec the pending-upgrade timer installs. The Carrier's squad card does not list
/// these, so the kit lookup would drop the timer without fitting the weapon.
pub fn uc_upgrade_spec(stem: &str) -> Option<RetailSquadUpgradeSpec> {
    let (display, icon, ui, mun, weapon) = match stem {
        UC_VICKERS_STEM => (
            "Vickers K Machine Gun",
            "Icons_upgrades_icon_upgrade_british_vickers",
            1u32,
            UC_VICKERS_COST_MUN,
            "vickers_k_universal_carrier",
        ),
        UC_WASP_STEM => (
            "Wasp Flamethrower",
            "Icons_upgrades_icon_upgrade_british_wasp",
            2,
            UC_WASP_COST_MUN,
            "universal_carrier_ronson_flamethrower_system_mp",
        ),
        _ => return None,
    };
    Some(RetailSquadUpgradeSpec {
        stem: stem.to_string(),
        display_name: display.to_string(),
        icon_name: icon.to_string(),
        ui_pos_raw: ui,
        cost_mun: mun,
        time_secs: UC_UPGRADE_SECS,
        archetype: UpgradeArchetype::Other,
        weapon_stem: weapon.to_string(),
        ..RetailSquadUpgradeSpec::default()
    })
}

/// Fit a finished Carrier package. Vickers K goes on the empty hardpoint 2 (the Bren on
/// hardpoint 1 stays). Wasp replaces hardpoint 1 (the Bren), adds 1.2 armour and switches
/// the `variant` animator to `flamer`. The stem in `installed_upgrades` turns the troop
/// hold off ([`crate::Squad`] transport checks).
pub fn apply_uc_package(sq: &mut Squad, stem: &str) {
    match stem {
        UC_VICKERS_STEM => {
            if sq
                .slot_weapons
                .iter()
                .any(|s| s.weapon.weapon_stem == "vickers_k_universal_carrier")
            {
                return;
            }
            let weapon = vickers_k_weapon(&sq.weapon);
            let mag = weapon.mag_size.max(1);
            sq.slot_weapons.push(crate::SlotWeapon {
                upgrade: None,
                commander_upgrade: None,
                weapon,
                carriers: 1,
                cooldown_secs: 0.0,
                mag_remaining: mag,
                fixed: false,
                item_slots: 0,
            });
        }
        UC_WASP_STEM => {
            if sq.weapon.weapon_stem == "universal_carrier_ronson_flamethrower_system_mp" {
                return;
            }
            sq.weapon = wasp_weapon(&sq.weapon);
            sq.armor_front += 1.2;
            sq.armor_rear += 1.2;
            let state = crate::squads::squad_visual_states::AnimatorState {
                machine: "variant".to_string(),
                state: "flamer".to_string(),
            };
            if !sq
                .retail_visuals
                .upgrade_states
                .iter()
                .any(|(u, s)| u == stem && s.state == "flamer")
            {
                sq.retail_visuals
                    .upgrade_states
                    .push((stem.to_string(), state));
            }
        }
        _ => {}
    }
}

impl crate::SimWorld {
    /// Buy a Universal Carrier package (retail `universal_carrier_*_package_upgrade_mp`):
    /// 60 or 75 munitions, a finished Platoon Command Post (`required_structure
    /// british_building_1_mp`), and neither package fitted or queued (`required_entity_upgrade
    /// is_present false include_queued true`). The 20 s timer then fits the weapon, and on
    /// completion `enable_hold_action switch_on false` turns the troop hold off.
    pub(crate) fn m56_buy_uc_upgrade(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        stem: &str,
    ) -> bool {
        if !is_uc_upgrade_stem(stem) {
            return false;
        }
        let Some(sq) = self.squads.get(&squad_id) else {
            return false;
        };
        if sq.owner != player_id || sq.models == 0 || sq.retreating || !is_universal_carrier(sq) {
            return false;
        }
        if sq.pending_upgrade.is_some() || sq.pending_commander_upgrade.is_some() {
            return false;
        }
        if sq.installed_upgrades.iter().any(|s| is_uc_upgrade_stem(s)) {
            return false;
        }
        if self
            .m23
            .squads
            .get(&squad_id)
            .is_some_and(|s| s.pending_kit_upgrade.is_some())
        {
            return false;
        }
        // BUG-115 (M58): both packages need supplied territory.
        if !platoon_open(self, player_id) || self.upgrade_out_of_supply(sq, stem) {
            return false;
        }
        let cost = if stem == UC_WASP_STEM {
            UC_WASP_COST_MUN
        } else {
            UC_VICKERS_COST_MUN
        };
        let cost = cost
            * self.bulletin_target_mult(player_id, stem, crate::BulletinStat::UpgradeMunitionCost);
        if self
            .players
            .get(player_id as usize)
            .is_none_or(|p| p.resources.munitions < cost)
        {
            self.note_resource_denied(player_id, 0.0, cost, 0.0, 0);
            return false;
        }
        self.players[player_id as usize].resources.munitions -= cost;
        self.m23
            .squads
            .entry(squad_id)
            .or_default()
            .pending_kit_upgrade = Some((stem.to_string(), UC_UPGRADE_SECS, UC_UPGRADE_SECS));
        true
    }

    /// Vickers K and Wasp buttons of a Universal Carrier (empty for every other squad; the
    /// Carrier's squad card lists neither, so they are not shown twice). The other package
    /// reads [`UpgradeLockReason::MutuallyExclusive`] once one is fitted or being fitted.
    pub(crate) fn m56_uc_upgrade_views(&self, sq: &Squad) -> Vec<RetailUpgradeView> {
        if !is_universal_carrier(sq) {
            return Vec::new();
        }
        let pending = self
            .m23
            .squads
            .get(&sq.id)
            .and_then(|s| s.pending_kit_upgrade.clone())
            .filter(|(s, _, _)| is_uc_upgrade_stem(s));
        let other_pending = self
            .m23
            .squads
            .get(&sq.id)
            .is_some_and(|s| s.pending_kit_upgrade.is_some());
        let fitted = sq
            .installed_upgrades
            .iter()
            .find(|s| is_uc_upgrade_stem(s))
            .cloned();
        let tech = platoon_open(self, sq.owner) && !self.upgrade_out_of_supply(sq, UC_VICKERS_STEM);
        let mun = self
            .players
            .get(sq.owner as usize)
            .map(|p| p.resources.munitions)
            .unwrap_or(0.0);
        [UC_VICKERS_STEM, UC_WASP_STEM]
            .into_iter()
            .filter_map(|stem| {
                let spec = uc_upgrade_spec(stem)?;
                let in_progress = pending.as_ref().is_some_and(|(s, _, _)| s == stem);
                let installed = fitted.as_deref() == Some(stem);
                let progress = if installed {
                    1.0
                } else if let Some((_, left, total)) =
                    pending.as_ref().filter(|(s, _, _)| s == stem)
                {
                    (1.0 - left / total.max(1e-3)).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let locked_reason = if installed || in_progress {
                    None
                } else if fitted.is_some()
                    || pending.is_some()
                    || other_pending
                    || sq.pending_upgrade.is_some()
                    || sq.pending_commander_upgrade.is_some()
                {
                    Some(UpgradeLockReason::MutuallyExclusive)
                } else if !tech {
                    Some(UpgradeLockReason::Tech)
                } else if mun < spec.cost_mun {
                    Some(UpgradeLockReason::Resources)
                } else {
                    None
                };
                Some(RetailUpgradeView {
                    spec,
                    installed,
                    in_progress,
                    progress,
                    locked_reason,
                })
            })
            .collect()
    }
}

/// Weapon the Universal Carrier's Vickers K package fits on hardpoint 2.
pub const UC_VICKERS_K_WEAPON: &str = "vickers_k_universal_carrier";
/// `vickers_k_universal_carrier` `weapon_bag/tracking/normal/max_right` (= -`max_left`).
pub const UC_VICKERS_K_HALF_ARC_DEG: f32 = 45.0;

/// BUG-404: half the arc (rad) a vehicle's slot weapon fires in about the hull's nose, for
/// a mount retail limits (the Universal Carrier's Vickers K); `None` all round.
pub fn slot_weapon_hull_half_arc(attacker: &Squad, weapon_stem: &str) -> Option<f32> {
    // BUG-477 (M84): every slot weapon of a Universal Carrier lays inside its forward arc
    // (and fires within the casemate fire cone of it), not the Vickers K's retail 45°.
    if attacker.role.is_vehicle() && crate::vehicles::universal_carrier::is_universal_carrier(attacker) {
        return Some(
            (crate::vehicles::universal_carrier::UC_FORWARD_HALF_ARC_DEG + crate::vehicles::vehicle_facing::CASEMATE_FIRE_CONE_DEG).to_radians(),
        );
    }
    (attacker.role.is_vehicle() && weapon_stem == UC_VICKERS_K_WEAPON)
        .then(|| UC_VICKERS_K_HALF_ARC_DEG.to_radians())
}

// ---------------------------------------------------------------------------------------
// BUG-477: the Universal Carrier fires ahead only
// ---------------------------------------------------------------------------------------

/// Half the arc (deg) either side of the nose in which the Universal Carrier lays its hull
/// weapons (sim choice at JD's word: retail tracks the Vickers K 45°, which reads as
/// firing sideways). The gun fires within the casemate fire cone of that, 20° in all.
pub const UC_FORWARD_HALF_ARC_DEG: f32 = 15.0;

/// BUG-477: whether `key` (lower-case `retail_squad display_name`, `_` for spaces) names a
/// Universal Carrier.
pub fn is_universal_carrier_key(key: &str) -> bool {
    key.contains("universal_carrier") || key.contains("bren_carrier")
}
