//! Squads are kept out of deep water.
//!
//! * **Water (BUG-444, BUG-445).** Shallow water (deeper than
//!   [`poz2_map::SHALLOW_WATER_MIN_DEPTH_M`]) is Negative (red) cover: `poz2-map` stamps it
//!   into the cover grid ([`poz2_map::ScenarioMap::stamp_shallow_water_negative_cover`]).
//!   Deep water (over [`poz2_map::DEEP_WATER_DEPTH_M`]) is closed in the nav grid for every
//!   agent, and [`SimWorld::m79_keep_out_of_deep_water`] puts back any squad a vault, a
//!   push-out or a separation shove left in it.

use crate::{SimWorld, SquadId};

impl SimWorld {
    /// BUG-445: no squad ends a tick in deep water. One that a vault, a push-out or a
    /// shove left there goes back to the last spot it stood dry, and stops.
    pub(crate) fn m79_keep_out_of_deep_water(&mut self) {
        if self.map.is_winter_climate() || self.map.water_mask().is_dry() {
            return;
        }
        let ids: Vec<SquadId> = self.squads.keys().copied().collect();
        for id in ids {
            let Some(sq) = self.squads.get(&id) else {
                continue;
            };
            if sq.models == 0 || sq.garrisoned_in.is_some() || sq.boarded_in.is_some() {
                continue;
            }
            let (x, z) = (sq.x, sq.z);
            // A bridge deck re-opens the nav cell over the water: only a closed cell counts.
            let deep = self.nav.is_blocked_world(x, z) && self.map.is_deep_water(x, z);
            if !deep {
                self.m79.last_dry.insert(id, (x, z));
                continue;
            }
            let back = self.m79.last_dry.get(&id).copied().or_else(|| {
                self.nav
                    .plan_start_world(x, z, crate::pathing::NavAgent::Infantry)
            });
            let Some((bx, bz)) = back else {
                continue;
            };
            // Soldiers stand at offsets from the centre, so they come back with it.
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.x = bx;
                sq.z = bz;
                sq.cur_speed = 0.0;
            }
        }
        let alive: Vec<SquadId> = self.m79.last_dry.keys().copied().collect();
        for id in alive {
            if !self.squads.contains_key(&id) {
                self.m79.last_dry.remove(&id);
            }
        }
    }
}
