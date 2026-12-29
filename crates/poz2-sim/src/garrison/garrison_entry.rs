//! Who may go into a house, and reaching its door when the way to it is blocked.
//!
//! - **Several squads share a house (#123).** Retail `hold_ext/num_squad_slots` limits the
//!   squads and `hold_ext/num_slots` the men; the house belongs to one team at a time.
//!   Both are asked when a squad goes in, so reinforcing inside may exceed the men.
//! - **House entry (BUG-467).** A Garrison order whose door point could not be planned to
//!   got a straight line through the wall, stalled, re-walked once and was dropped. The
//!   squad now walks to the reachable ground beside the door, boards when it stands as
//!   close as the ground lets it, and re-walks up to [`GARRISON_REPATHS`] times.

use crate::*;

/// Most squads a map house holds: the largest `hold_ext/num_squad_slots` in
/// `ebps/environment` (checked by `live_no_map_house_holds_more_squads`).
pub const MOST_HOUSE_SQUADS: u32 = 4;

impl WorldBuilding {
    /// Whether a squad of `men` fits into the empty house (`hold_ext/num_slots`; 0 in a
    /// hand-built house means no limit).
    pub fn holds_men(&self, men: u32) -> bool {
        self.num_slots == 0 || men <= self.num_slots
    }
}

impl SimWorld {
    /// Living squads inside `b`, in the order they went in.
    pub fn house_garrison<'a>(
        &'a self,
        b: &'a WorldBuilding,
    ) -> impl Iterator<Item = &'a Squad> + 'a {
        b.occupants
            .iter()
            .filter_map(|id| self.squads.get(id))
            .filter(|s| s.models > 0 && s.garrisoned_in == Some(b.id))
    }

    /// The team that holds `b`.
    pub fn house_team(&self, b: &WorldBuilding) -> Option<TeamId> {
        self.house_garrison(b).next().map(|s| s.team)
    }

    /// Whether the whole of `sq` finds a place in `b` now (or is inside already).
    pub fn house_has_room_for(&self, b: &WorldBuilding, sq: &Squad) -> bool {
        self.house_has_room_beside(b, sq, &[])
    }

    /// [`Self::house_has_room_for`] once the squads `coming` have gone in as well.
    pub fn house_has_room_beside(&self, b: &WorldBuilding, sq: &Squad, coming: &[&Squad]) -> bool {
        if b.destroyed {
            return false;
        }
        let (mut squads, mut men) = (0, sq.models);
        for other in self.house_garrison(b).chain(coming.iter().copied()) {
            if other.id == sq.id {
                return true;
            }
            if other.team != sq.team {
                return false;
            }
            squads += 1;
            men += other.models;
        }
        squads < b.num_squad_slots.max(1) && b.holds_men(men)
    }

    /// Take `id` off the list of the house it was in.
    pub(crate) fn forget_garrison(&mut self, id: SquadId) {
        for b in &mut self.world_buildings {
            b.occupants.retain(|&o| o != id);
        }
    }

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
