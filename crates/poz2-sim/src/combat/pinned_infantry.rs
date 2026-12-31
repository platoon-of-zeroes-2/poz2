//! Suppressed and pinned soldiers are harder to hit, until they stay pinned too long.
//!
//! - Suppressed and pinned soldiers are harder to hit ([`target_suppression_mods`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{SIM_DT, SimWorld, Squad};
use crate::protocol::SuppressionState;
use crate::stats::WeaponStats;

// ---------------------------------------------------------------------------------------
// 2 and 6. Suppression on the target
// ---------------------------------------------------------------------------------------

/// Received accuracy of a suppressed (yellow) soldier under most retail weapons
/// (`weapon_bag/suppression/target_suppressed_multipliers/accuracy_multiplier`, 955 of the
/// 1,286 retail weapons). The per-weapon value lives in
/// [`crate::stats::WeaponStats::target_suppressed_acc_mult`].
pub const SUPPRESSED_RECEIVED_ACCURACY_MULT: f32 = crate::stats::RETAIL_TARGET_SUPPRESSED_ACC_MULT;
/// Received accuracy of a pinned (red) soldier under most retail weapons (0.25).
pub const PINNED_RECEIVED_ACCURACY_MULT: f32 = crate::stats::RETAIL_TARGET_PINNED_ACC_MULT;
/// Seconds a squad may stay pinned before it loses the cover of lying prone: retail line
/// infantry `squad_combat_behaviour_ext/suppression/pin_down_activate_actions/delay` 10 s.
pub const PINNED_TOO_LONG_SECS: f32 = 10.0;
/// Received accuracy of a squad pinned for [`PINNED_TOO_LONG_SECS`]: the delayed
/// `received_accuracy_modifier` x4, which cancels the weapons' x0.25 against pinned men.
pub const PINNED_TOO_LONG_RECEIVED_ACCURACY_MULT: f32 = 4.0;

/// Extra received-accuracy multiplier on `sq` for staying pinned too long (1 otherwise).
pub fn pinned_too_long_mult(sq: &Squad) -> f32 {
    if sq.role.is_infantry()
        && sq.suppression_state() == SuppressionState::Pinned
        && sq.pinned_secs >= sq.suppression_profile.pinned_too_long_secs
    {
        sq.suppression_profile.pinned_too_long_accuracy
    } else {
        1.0
    }
}

impl SimWorld {
    /// Count how long each squad has been pinned ([`Squad::pinned_secs`]).
    pub(crate) fn step_pinned_timers(&mut self) {
        for sq in self.squads.values_mut() {
            if sq.suppression_state() == SuppressionState::Pinned {
                sq.pinned_secs += SIM_DT;
            } else {
                sq.pinned_secs = 0.0;
            }
        }
    }
}

/// `(accuracy, damage)` multipliers `weapon` applies against infantry in `state` (retail
/// `target_suppressed_multipliers` / `target_pinned_multipliers`).
pub fn target_suppression_mods(weapon: &WeaponStats, state: SuppressionState) -> (f32, f32) {
    match state {
        SuppressionState::None => (1.0, 1.0),
        SuppressionState::Suppressed => (
            weapon.target_suppressed_acc_mult,
            weapon.target_suppressed_dmg_mult,
        ),
        SuppressionState::Pinned => (weapon.target_pinned_acc_mult, weapon.target_pinned_dmg_mult),
    }
}
