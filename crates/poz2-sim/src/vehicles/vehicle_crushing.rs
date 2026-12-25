//! Running infantry over, and the crusher's slowdown.
//!
//! * **Crush.** `crush_ext` on the T-34/76 (`t_34_76_mp`): `crushes_humans` true,
//!   `default_crush_mode` `crush_medium`, and `crush_mode_actions_medium` slows the crusher to
//!   `speed_maximum` x 0.5 for 1.5 s after a 0.5 s delay ([`CRUSH_MEDIUM_SLOW_MULT`]). Heavy
//!   and light crush modes author no slowdown. No ebps authors a crush speed gate.
//! * **Retreat.** `squad_retreat_ext/modifiers` (`riflemen_squad_mp`) adds 2 m/s, takes
//!   `received_accuracy` x 0.4 and `received_suppression` x 0, and switches
//!   `reaction_enabled_squad_modifier` off. It grants no crush immunity, so a retreating
//!   squad does not dodge a tank and can be run over.
//! * **BUG-098** retreating infantry is never run over ([`crush_immune`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::{OrderKind, SIM_DT, SimWorld, Squad, SquadId};

// ---- crush and dodge ---------------------------------------------------------------------

/// Seconds a healthy squad needs to notice a tank bearing down on it before it sprints out
/// of the lane (a human reaction; retail authors none). A tank that closes faster than this
/// can catch a squad that would otherwise have dodged.
pub const CRUSH_DODGE_REACTION_SECS: f32 = 0.4;
/// Retail `crush_mode_actions_medium`: the crusher's top speed multiplier after a crush...
pub const CRUSH_MEDIUM_SLOW_MULT: f32 = 0.5;
/// ...starting this long after the crush...
pub const CRUSH_MEDIUM_SLOW_DELAY_SECS: f32 = 0.5;
/// ...for this long.
pub const CRUSH_MEDIUM_SLOW_SECS: f32 = 1.5;

// ---- vehicles ----------------------------------------------------------------------------

/// Fastest sideways slide (m/s) of a vehicle giving way to an oncoming or crossing vehicle.
/// The old slide added up to 0.7 m a tick (5.6 m/s) and drove yielding hulls into walls.
pub const VEHICLE_YIELD_SLIDE_MPS: f32 = 2.4;

/// Milestone 49 per-match state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M49State {
    /// Off-map shell (grenade id) -> its retail suppression on impact (BUG-055).
    #[serde(default)]
    pub shell_suppression: BTreeMap<u32, f32>,
    /// Medium crushers slowed after running a soldier over: tank -> (delay left, slow left).
    #[serde(default)]
    pub crush_slow: BTreeMap<SquadId, (f32, f32)>,
}

/// Top speed multiplier of a tank still slowed by a medium crush.
pub(crate) fn crush_speed_mult(slow: &BTreeMap<SquadId, (f32, f32)>, id: SquadId) -> f32 {
    match slow.get(&id) {
        Some(&(delay, left)) if delay <= 0.0 && left > 0.0 => CRUSH_MEDIUM_SLOW_MULT,
        _ => 1.0,
    }
}

impl SimWorld {
    /// Record a soldier run over by `tank`: a medium crusher slows (retail
    /// `crush_mode_actions_medium`).
    pub(crate) fn m49_note_crush(&mut self, tank: SquadId) {
        let medium = self
            .squads
            .get(&tank)
            .and_then(|t| t.crush_tier())
            .is_some_and(|t| t == poz2_map::CrushTier::Medium);
        if medium {
            self.m49
                .crush_slow
                .entry(tank)
                .and_modify(|e| e.1 = e.1.max(CRUSH_MEDIUM_SLOW_SECS))
                .or_insert((CRUSH_MEDIUM_SLOW_DELAY_SECS, CRUSH_MEDIUM_SLOW_SECS));
        }
    }

    /// Per-tick Milestone 49 work after movement: crush slowdowns count down and reverse
    /// latches of squads with no move clear.
    pub(crate) fn step_m49_after_movement(&mut self) {
        let squads = &self.squads;
        self.m49.crush_slow.retain(|id, (delay, left)| {
            if !squads.contains_key(id) {
                return false;
            }
            if *delay > 0.0 {
                *delay = (*delay - SIM_DT).max(0.0);
            } else {
                *left -= SIM_DT;
            }
            *left > 0.0
        });
        for sq in self.squads.values_mut() {
            // The latch lives as long as the move: arriving (or a halt) clears it, and an
            // explicit reverse order needs none.
            if sq.reverse_latch.is_some()
                && ((sq.target_pos.is_none() && sq.waypoints.is_empty())
                    || matches!(sq.order, OrderKind::ReverseMove { .. }))
            {
                sq.reverse_latch = None;
            }
        }
    }
}

// =======================================================================================
// BUG-098: crush immunity
// =======================================================================================

/// Whether no vehicle may crush `sq`: JD's M55 rule, retreating infantry is never run over
/// (retail `squad_retreat_ext` authors no crush modifier: received accuracy x0.4, received
/// suppression x0, speed +2; JD rules the immunity); the garrisoned, the boarded and the
/// dead never stand in a lane.
pub fn crush_immune(sq: &Squad) -> bool {
    sq.retreating || sq.models == 0 || sq.garrisoned_in.is_some() || sq.boarded_in.is_some()
}
