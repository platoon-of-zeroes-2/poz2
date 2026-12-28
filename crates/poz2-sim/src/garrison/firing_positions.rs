//! The prone Firing Positions stance.
//!
//! * **Firing Positions.** The Guards' `guard_hit_the_dirt_mp` lays the squad prone and
//!   pins it in place (retail `facing_only_enable` + `posture_prone_modifier`) with the
//!   retail weapon buffs (cooldown x0.75, range +2.5 m).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{dist_sq, Squad};

impl Squad {
    /// The Guards' "Firing Positions" is on: render lays the squad prone.
    pub fn is_prone_firing_positions(&self) -> bool {
        self.firing_positions_active
    }
}

// ------------------------------------------------------------------ Firing Positions

/// Live `guard_hit_the_dirt_mp` `cooldown_weapon_modifier` (multiplication).
pub const FIRING_POSITIONS_COOLDOWN_MULT: f32 = 0.75;
/// Live `guard_hit_the_dirt_mp` `range_weapon_modifier` (addition, m).
pub const FIRING_POSITIONS_RANGE_ADD_M: f32 = 2.5;

/// Whether an ability stem / name key is the Guards' "Firing Positions" stance.
pub fn is_firing_positions_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("hit_the_dirt") || k.contains("firing_position") || k.contains("firing position")
}

/// A Firing Positions squad given a move: it stays put and turns to face where it was sent.
pub fn hold_prone_squad(sq: &mut Squad) {
    let dest = sq.waypoints.last().copied().or(sq.target_pos);
    if let Some((x, z)) = dest
        && dist_sq(sq.x, sq.z, x, z) > 0.25
    {
        let yaw = (x - sq.x).patan2(z - sq.z);
        sq.facing_yaw = yaw;
        sq.turret_yaw = yaw;
    }
    sq.waypoints.clear();
    sq.target_pos = None;
    sq.cur_speed = 0.0;
}
