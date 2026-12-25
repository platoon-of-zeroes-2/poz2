//! A set-up machine gun swings at its retail traverse rate.
//!
//! * **HMG traverse and fog.** A set-up HMG swings its gun ([`Squad::turret_yaw`]) at the
//!   weapon's retail traverse rate inside its arc and fires only once within
//!   [`HMG_FIRE_ALIGN_DEG`] of the enemy; its nearby suppression never reaches squads its
//!   team cannot see.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{wrap_angle, SIM_DT, Squad};

// ------------------------------------------------------------------ HMG traverse

/// A set-up HMG fires only once its gun points within this many degrees of the enemy.
pub const HMG_FIRE_ALIGN_DEG: f32 = 8.0;
/// Traverse (deg/s) for a gun whose weapon authors none.
pub const HMG_DEFAULT_TRAVERSE_DEG_PER_SEC: f32 = 45.0;

/// Swing a set-up HMG's gun toward `to_target_yaw` for one tick (inside the arc of
/// `half_arc` radians round its carriage facing) and report whether it may fire.
pub fn traverse_hmg(sq: &mut Squad, to_target_yaw: f32, half_arc: f32) -> bool {
    let rate = if sq.weapon.traverse_deg_per_sec > 0.0 {
        sq.weapon.traverse_deg_per_sec
    } else {
        HMG_DEFAULT_TRAVERSE_DEG_PER_SEC
    };
    // The gun sits on the carriage: clamp the wanted line into the arc.
    let rel_want = wrap_angle(to_target_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let rel_now = wrap_angle(sq.turret_yaw - sq.facing_yaw).clamp(-half_arc, half_arc);
    let max_t = rate.to_radians() * SIM_DT;
    let rel_next = rel_now + (rel_want - rel_now).clamp(-max_t, max_t);
    sq.turret_yaw = wrap_angle(sq.facing_yaw + rel_next);
    wrap_angle(to_target_yaw - sq.turret_yaw).abs() <= HMG_FIRE_ALIGN_DEG.to_radians()
}
