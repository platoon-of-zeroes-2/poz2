//! Wehrmacht Ambush camouflage.
//!
//! - Wehrmacht Ambush camouflage ([`SquadUpgrade::AmbushCamo`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::*;
use crate::protocol::{Faction, SquadRole, SquadUpgrade};
use crate::squads::jaeger_command_squad::is_jaeger_command_squad;

/// `upgrade/german/commander/ability/ambush_camou_package`: 20 MU...
pub const AMBUSH_CAMO_COST_MUN: f32 = 20.0;
/// ...`time_seconds` 30.
pub const AMBUSH_CAMO_INSTALL_SECS: f32 = 30.0;
/// `camouflage_ext/first_strike_actions`: `accuracy_weapon_modifier` x1.25 (modifier id
/// `first_strike_ambush`); no damage or suppression modifier.
pub const AMBUSH_ACCURACY_MULT: f32 = 1.25;
pub const AMBUSH_DAMAGE_MULT: f32 = 1.0;
/// ...for `duration` 5 s.
pub const AMBUSH_BONUS_SECS: f32 = 5.0;
/// `camouflage_ext/revert_time` 1.5 s before a squad that fired can hide again.
pub const AMBUSH_REVEAL_SECS: f32 = 1.5;
/// `ambush_camouflage_upgrade`: camouflage needs `required_in_state/in_combat_since` 5 s.
pub const AMBUSH_OUT_OF_COMBAT_SECS: f32 = 5.0;

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // 3. Ambush camouflage
    // -----------------------------------------------------------------------------------

    /// Squads that may buy Ambush camouflage ([`ambush_camo_squad`]) of a Wehrmacht player
    /// whose commander bought Ambush Training.
    pub(crate) fn ambush_camo_offered(&self, sq: &Squad) -> bool {
        let Some(p) = self.players.get(sq.owner as usize) else {
            return false;
        };
        p.faction == Faction::Wehrmacht
            && self.has_doctrine_unlock(sq.owner, crate::DoctrineUnlock::AmbushCamouflage)
            && !sq.has_upgrade(SquadUpgrade::AmbushCamo)
            && ambush_camo_squad(sq)
    }

    /// Per tick after the stealth pass: an Ambush-camouflaged squad hides while it stands
    /// still in cover (a team weapon set up in place counts) and has not just fired.
    pub(crate) fn step_ambush_camo(&mut self) {
        let tick = self.tick;
        let calm_ticks = (AMBUSH_OUT_OF_COMBAT_SECS * SIM_TICK_HZ as f32).round() as u64;
        for sq in self.squads.values_mut() {
            if !sq.has_upgrade(SquadUpgrade::AmbushCamo) {
                continue;
            }
            // `ambush_camouflage_upgrade`: infantry in light or heavy cover, team weapons
            // set up in place, not retreating and out of combat for 5 s.
            let active = sq.models > 0
                && !sq.retreating
                && sq.boarded_in.is_none()
                && sq.garrisoned_in.is_none();
            let stationary =
                sq.cur_speed < 0.25 && sq.target_pos.is_none() && sq.waypoints.is_empty();
            let placed = if sq.role.is_team_weapon() {
                stationary
            } else {
                sq.cover != CoverLevel::Open && sq.cur_speed < 0.25
            };
            let calm = sq
                .last_combat_tick
                .is_none_or(|t| tick.saturating_sub(t) >= calm_ticks);
            sq.stealthed = active && placed && calm && sq.stealth_reveal_ticks == 0;
        }
        self.m22.ambush_until.retain(|_, until| *until > tick);
    }

    /// A camouflaged ambusher opening fire: it breaks camouflage and fights with the ambush
    /// bonus for [`AMBUSH_BONUS_SECS`].
    pub(crate) fn note_ambush_shot(&mut self, squad_id: SquadId) {
        let tick = self.tick;
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        if !sq.has_upgrade(SquadUpgrade::AmbushCamo) {
            return;
        }
        if sq.stealthed {
            let until = tick + (AMBUSH_BONUS_SECS * SIM_TICK_HZ as f32).round() as u64;
            self.m22.ambush_until.insert(squad_id, until);
        }
        sq.stealthed = false;
        sq.stealth_reveal_ticks = sq
            .stealth_reveal_ticks
            .max((AMBUSH_REVEAL_SECS * SIM_TICK_HZ as f32).round() as u32);
    }

    /// `(accuracy, damage)` multipliers of a squad's ambush first strike, `(1, 1)` otherwise.
    pub fn ambush_strike_mults(&self, squad_id: SquadId) -> (f32, f32) {
        if self
            .m22
            .ambush_until
            .get(&squad_id)
            .is_some_and(|&t| t > self.tick)
        {
            (AMBUSH_ACCURACY_MULT, AMBUSH_DAMAGE_MULT)
        } else {
            (1.0, 1.0)
        }
    }
}

/// Squads whose `squad_upgrade_ext` lists `ambush_camou_package` (Wehrmacht side):
/// `grenadier_squad_mp`, `panzer_grenadier_squad_mp`, `mg42_heavy_machine_gun_squad_mp`.
/// The PaK 40 crew does not carry it in this build. Offline squads without a retail stem
/// count by role (line infantry, elite infantry, machine gun).
pub fn ambush_camo_squad(sq: &Squad) -> bool {
    if is_jaeger_command_squad(sq) {
        return false;
    }
    match sq.retail_squad.as_str() {
        "grenadier_squad_mp" | "panzer_grenadier_squad_mp" | "mg42_heavy_machine_gun_squad_mp" => {
            true
        }
        "" => matches!(
            sq.role,
            SquadRole::LineInfantry | SquadRole::EliteInfantry | SquadRole::MachineGun
        ),
        _ => false,
    }
}
