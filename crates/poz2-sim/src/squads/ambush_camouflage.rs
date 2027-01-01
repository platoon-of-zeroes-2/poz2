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
/// The ability the package switches on, `camouflage_enable` in light or heavy cover.
pub(crate) const AMBUSH_ABILITY: &str = "ambush_camouflage_upgrade";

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

    /// Per tick after the stealth pass: an Ambush-camouflaged squad hides in cover, a team
    /// weapon only while it stands, once it is out of combat and has not just fired.
    pub(crate) fn step_ambush_camo(&mut self) {
        let tick = self.tick;
        let hidden: Vec<(SquadId, bool)> = (self.squads.values())
            .filter(|sq| sq.has_upgrade(SquadUpgrade::AmbushCamo))
            .filter_map(|sq| Some((sq, self.ambush_rule(sq)?)))
            .map(|(sq, rule)| {
                let calm_ticks = (rule.calm_secs * SIM_TICK_HZ as f32).round() as u64;
                let active = sq.models > 0
                    && !sq.retreating
                    && sq.boarded_in.is_none()
                    && sq.garrisoned_in.is_none();
                let still = sq.cur_speed < 0.25 && sq.target_pos.is_none() && sq.waypoints.is_empty();
                let placed = (!rule.covered || sq.cover != CoverLevel::Open) && (still || !sq.role.is_team_weapon());
                let calm = sq.last_combat_tick.is_none_or(|t| tick.saturating_sub(t) >= calm_ticks);
                (sq.id, active && placed && calm && sq.stealth_reveal_ticks == 0)
            })
            .collect();
        for (id, now) in hidden {
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.stealthed = now;
            }
        }
        self.m22.first_strikes.retain(|_, on| on.iter().any(|s| s.until > tick));
    }

    /// Accuracy and length (s) of the first strike the Ambush package gives `sq`.
    pub fn ambush_strike(&self, sq: &Squad) -> Option<(f32, f32)> {
        let strikes = &self.squad_camouflage(sq)?.strikes;
        strikes.iter().find(|s| s.accuracy > 1.0).map(|s| (s.accuracy, s.secs))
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
