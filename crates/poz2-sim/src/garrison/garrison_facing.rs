//! Garrisons ordered to face a direction.
//!
//! * **Garrison facing.** [`crate::SimCommand::FaceGarrison`] (and a directed move onto
//!   the squad's own house) moves a garrisoned HMG or AT gun to the windows facing that
//!   way after the retail reposition time.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::{wrap_angle, PlayerId, SimWorld, SquadId, SquadRole};
use crate::abilities::satchel_charges::footprint_gap;

// ------------------------------------------------------------------ state

/// Milestone 47 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M47State {
    /// Garrisoned HMGs and AT guns ordered to face a direction: squad -> yaw.
    #[serde(default)]
    pub garrison_facing: BTreeMap<SquadId, f32>,
}

impl SimWorld {
    /// `SimCommand::FaceGarrison`: a garrisoned HMG or AT gun moves to the windows facing
    /// `yaw` (after [`crate::garrison::garrison_windows::GARRISON_WINDOW_REPOSITION_SECS`]). Returns whether the
    /// order was taken.
    pub(crate) fn order_face_garrison(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        yaw: f32,
    ) -> bool {
        let ok = self.squads.get(&squad_id).is_some_and(|s| {
            s.owner == player_id
                && s.models > 0
                && s.garrisoned_in.is_some()
                && matches!(s.role, SquadRole::MachineGun | SquadRole::AtGun)
        });
        if ok {
            self.m47.garrison_facing.insert(squad_id, wrap_angle(yaw));
        }
        ok
    }

    /// The yaw a garrisoned gun was ordered to face, if any.
    pub fn garrison_facing_order(&self, squad_id: SquadId) -> Option<f32> {
        self.m47.garrison_facing.get(&squad_id).copied()
    }

    /// The window yaw a faced garrison gun wants: the window of house `bid` that looks
    /// most nearly along the ordered yaw.
    pub(crate) fn m47_faced_window_yaw(&self, squad_id: SquadId, bid: u32) -> Option<f32> {
        let yaw = *self.m47.garrison_facing.get(&squad_id)?;
        let b = self
            .world_buildings
            .iter()
            .find(|b| b.id == bid && !b.destroyed)?;
        let (tx, tz) = (b.x + yaw.psin() * 60.0, b.z + yaw.pcos() * 60.0);
        b.windows_facing(tx, tz)
            .first()
            .map(|w| w.yaw)
            .or(Some(yaw))
    }

    /// Whether a click at `(x, z)` lands on the house squad `squad_id` is garrisoned in.
    /// PT-05: on the house, not on the ground beside it: a gun sent to the foot of its own
    /// wall turned in its window and stayed inside.
    pub(crate) fn m47_click_on_own_house(&self, squad_id: SquadId, x: f32, z: f32) -> bool {
        let Some(bid) = self.squads.get(&squad_id).and_then(|s| s.garrisoned_in) else {
            return false;
        };
        self.world_buildings
            .iter()
            .find(|b| b.id == bid && !b.destroyed)
            .is_some_and(|b| footprint_gap(b, x, z) <= 0.1)
    }

    /// Per-tick Milestone 47 upkeep: forget facing orders of guns that left their house,
    /// keep model origins in step, and hold Firing Positions squads in place.
    pub(crate) fn step_m47(&mut self) {
        let squads = &self.squads;
        self.m47.garrison_facing.retain(|id, _| {
            squads
                .get(id)
                .is_some_and(|s| s.models > 0 && s.garrisoned_in.is_some())
        });
        for sq in self.squads.values_mut() {
            sq.sync_model_origins();
        }
    }
}
