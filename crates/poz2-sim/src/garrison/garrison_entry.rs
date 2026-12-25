//! Reaching a house's door when the way to it is blocked.
//!
//! - **House entry (BUG-467).** A Garrison order whose door point could not be planned to
//!   got a straight line through the wall, stalled, re-walked once and was dropped. The
//!   squad now walks to the reachable ground beside the door, boards when it stands as
//!   close as the ground lets it, and re-walks up to [`GARRISON_REPATHS`] times.

use crate::*;

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // BUG-467: house entry
    // -----------------------------------------------------------------------------------

    /// BUG-467: the reachable ground a squad at `from` boards house `bid` from (beside a
    /// door, else against a wall).
    pub(crate) fn m82_garrison_ground_from(
        &self,
        bid: u32,
        from: (f32, f32),
    ) -> Option<(f32, f32)> {
        let b = self.world_buildings.iter().find(|b| b.id == bid)?;
        let reach = self.nav.reach_from_for(from.0, from.1, NavAgent::Infantry);
        self.garrison_ground(b, &reach, from).map(|(_, g)| g)
    }

    /// BUG-467: a stalled Garrison order of `sid` into `bid` boards when the squad already
    /// stands on (or next to) the closest ground it can reach beside the house.
    pub(crate) fn m82_garrison_close_enough(&self, sid: SquadId, bid: u32) -> bool {
        let Some((x, z)) = self.squads.get(&sid).map(|s| (s.x, s.z)) else {
            return false;
        };
        self.m82_garrison_ground_from(bid, (x, z)).is_some_and(|g| {
            let r = crate::match_play::map_audit::GARRISON_BOARD_ARRIVE_M + 1.0;
            dist_sq(x, z, g.0, g.1) <= r * r
        })
    }
}

/// A pending Garrison order re-walks to its door at most this many times before it is
/// given up (BUG-467; it used to be once).
pub const GARRISON_REPATHS: u8 = 3;
/// A squad whose walks all stopped short boards anyway when it stands this close to the
/// house's walls (m), instead of having its order dropped beside the house (BUG-467).
pub const GARRISON_LAST_RESORT_WALL_M: f32 = 6.0;
