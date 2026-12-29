//! Taking cover behind tank traps.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::{SimWorld, Squad};

// ---------------------------------------------------------------------------------------
// BUG-253: cover behind tank traps
// ---------------------------------------------------------------------------------------

/// Half the side of a built tank trap (m), live `simbox/scale` of `tank_trap` and
/// `aef_tank_trap_mp`. The Soviet `tanktrap` is as wide but far thinner; it takes this box too.
pub const TANK_TRAP_HALF_EXTENT_M: f32 = 1.1;
/// Men crouch this far from the middle of a tank trap (m), and this far aside of it: two on
/// each side, both with the trap between them and whoever is in front.
const TANK_TRAP_SEAT_OUT_M: f32 = 1.35;
const TANK_TRAP_SEAT_ASIDE_M: f32 = 0.7;
/// A squad within this of a finished tank trap (m) seats itself against the threat.
pub const TANK_TRAP_SEAT_RADIUS_M: f32 = 10.0;
/// Enemies this close (m) set the threat side.
pub const TANK_TRAP_THREAT_RANGE_M: f32 = 60.0;

/// The places round a tank trap at `(x, z)` a man may crouch at, two a side.
pub(crate) fn tank_trap_seats(x: f32, z: f32, yaw: f32) -> [(f32, f32); 8] {
    let (ax, az) = crate::protocol::defense_axis(yaw);
    let (out, aside) = (TANK_TRAP_SEAT_OUT_M, TANK_TRAP_SEAT_ASIDE_M);
    [
        (-aside, out),
        (aside, out),
        (out, aside),
        (out, -aside),
        (aside, -out),
        (-aside, -out),
        (-out, -aside),
        (-out, aside),
    ]
    .map(|(along, across)| (x + ax * along - az * across, z + az * along + ax * across))
}

/// Whether `(px, pz)` lies inside the trap at `(x, z)`: nobody's slot does, the steel is there.
pub(crate) fn inside_tank_trap((x, z): (f32, f32), yaw: f32, px: f32, pz: f32) -> bool {
    let (ax, az) = crate::protocol::defense_axis(yaw);
    let (dx, dz) = (px - x, pz - z);
    (dx * ax + dz * az).abs() < TANK_TRAP_HALF_EXTENT_M
        && (dz * ax - dx * az).abs() < TANK_TRAP_HALF_EXTENT_M
}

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
