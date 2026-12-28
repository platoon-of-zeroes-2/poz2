//! Taking cover behind tank traps.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{SimWorld, Squad};

// ---------------------------------------------------------------------------------------
// BUG-253: cover behind tank traps
// ---------------------------------------------------------------------------------------

/// Nobody's slot lies closer than this to a tank trap's centre (m): the steel is there.
pub const TANK_TRAP_STAND_OFF_M: f32 = 0.9;
/// A squad within this of a finished tank trap (m) seats itself against the threat.
pub const TANK_TRAP_SEAT_RADIUS_M: f32 = 10.0;
/// Enemies this close (m) set the threat side.
pub const TANK_TRAP_THREAT_RANGE_M: f32 = 60.0;

impl SimWorld {
    /// BUG-253: the heading from idle squad `sq` to the nearest enemy its team sees within
    /// [`TANK_TRAP_THREAT_RANGE_M`], when a finished tank trap stands within
    /// [`TANK_TRAP_SEAT_RADIUS_M`]. The formation solver then puts the trap between the
    /// soldiers and that enemy.
    pub(crate) fn m68_tank_trap_threat_yaw(&self, sq: &Squad) -> Option<f32> {
        let r2 = TANK_TRAP_SEAT_RADIUS_M * TANK_TRAP_SEAT_RADIUS_M;
        let near_trap = self.field_defenses.iter().any(|d| {
            !d.destroyed
                && d.build_progress >= 0.999
                && d.kind == crate::FieldDefenseKind::TankTrap
                && crate::dist_sq(d.x, d.z, sq.x, sq.z) <= r2
        });
        if !near_trap {
            return None;
        }
        let t2 = TANK_TRAP_THREAT_RANGE_M * TANK_TRAP_THREAT_RANGE_M;
        self.squads
            .values()
            .filter(|e| e.team != sq.team && e.models > 0 && e.boarded_in.is_none())
            .map(|e| (crate::dist_sq(e.x, e.z, sq.x, sq.z), e))
            .filter(|(d2, _)| *d2 <= t2)
            .filter(|(_, e)| self.is_squad_visible_to_team(e.id, sq.team))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)))
            .map(|(_, e)| (e.x - sq.x).patan2(e.z - sq.z))
    }
}
