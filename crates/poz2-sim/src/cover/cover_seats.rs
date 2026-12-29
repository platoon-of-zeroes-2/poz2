//! Idle soldiers keep the places they have in cover.
//!
//! * **AI (BUG-454).** Wehrmacht openings field a Panzer IV or an Ostwind as their first
//!   armor, not a StuG III G; US Forces tech to the Motor Pool before their side research;
//!   an HMG that meets enemies on the march sets up where it stands, facing them; mortars,
//!   leIGs, pack howitzers and rocket artillery hold [`crate::ai::INDIRECT_STANDOFF_M`]
//!   behind the point they cover and never closer than [`crate::ai::INDIRECT_MIN_ENEMY_GAP_M`]
//!   to a seen enemy; ambulances do not fight like tanks (since Milestone 85 they stand at
//!   home, where the squads come to be healed: BUG-538).
//! * **Infantry micro-movement (BUG-453).** An idle squad's formation is solved once and
//!   kept in world space while its centre drifts less than [`SEAT_HYSTERESIS_M`] (separation
//!   nudges, push-outs), so soldiers stop re-projecting onto new slots every tick; idle
//!   infantry separate only past a [`SEPARATION_DEADZONE_M`] overlap; a shuffle shorter than
//!   [`TINY_MOVE_FACING_M`] does not swing the squad's facing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::{SimWorld, SquadId};

/// BUG-453: an idle squad keeps its solved formation while its centre stays this close (m)
/// to where it was solved.
pub const SEAT_HYSTERESIS_M: f32 = 0.6;
/// BUG-453: ... and while its facing stays this close (rad, 20°).
pub const SEAT_YAW_HYSTERESIS_RAD: f32 = 0.35;
/// BUG-453: a kept formation is re-solved at least this often (ticks, 2 s).
pub const SEAT_REFRESH_TICKS: u64 = 16;
/// BUG-453: two idle infantry squads overlapping by less than this (m) leave each other be.
pub const SEPARATION_DEADZONE_M: f32 = 0.15;
/// BUG-453: a move shorter than this (m) does not turn the squad toward it.
pub const TINY_MOVE_FACING_M: f32 = 0.75;

/// BUG-453: where an idle squad's formation was last solved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeatAnchor {
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// World positions of the goal slots.
    pub goals: Vec<(f32, f32)>,
    pub best: crate::CoverLevel,
    pub tick: u64,
    pub epoch: u64,
}

/// Milestone 79 sim state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M79State {
    /// BUG-450: seconds left on each vehicle's damaged optics.
    #[serde(default)]
    pub(crate) optics_secs: BTreeMap<SquadId, f32>,
    /// BUG-445: the last spot each squad stood outside deep water.
    #[serde(default)]
    pub(crate) last_dry: BTreeMap<SquadId, (f32, f32)>,
    /// BUG-453: each idle squad's last solved formation.
    #[serde(default)]
    pub(crate) seats: BTreeMap<SquadId, SeatAnchor>,
}

/// BUG-453: a route this short (m) is a shuffle, not a walk.
pub fn is_tiny_nudge(route_left_m: f32) -> bool {
    route_left_m < TINY_MOVE_FACING_M
}

impl SimWorld {
    /// BUG-453: the formation solved for `id` at a spot within [`SEAT_HYSTERESIS_M`] of
    /// `(x, z)` and facing within [`SEAT_YAW_HYSTERESIS_RAD`] of `yaw`, still fresh, as goal
    /// offsets from `(x, z)` and its best cover.
    pub(crate) fn m79_reuse_seat(
        &self,
        id: SquadId,
        x: f32,
        z: f32,
        yaw: f32,
        count: usize,
        epoch: u64,
    ) -> Option<(Vec<(f32, f32)>, crate::CoverLevel)> {
        let a = self.m79.seats.get(&id)?;
        let fresh = a.epoch == epoch
            && self.tick.saturating_sub(a.tick) < SEAT_REFRESH_TICKS
            && a.goals.len() == count
            && crate::dist_sq(a.x, a.z, x, z) <= SEAT_HYSTERESIS_M * SEAT_HYSTERESIS_M
            && crate::wrap_angle(a.yaw - yaw).abs() <= SEAT_YAW_HYSTERESIS_RAD;
        fresh.then(|| {
            (
                a.goals.iter().map(|&(gx, gz)| (gx - x, gz - z)).collect(),
                a.best,
            )
        })
    }

    /// BUG-453: remember the formation just solved for `id`.
    pub(crate) fn m79_record_seat(&mut self, id: SquadId, anchor: SeatAnchor) {
        self.m79.seats.insert(id, anchor);
    }

    /// BUG-453: a cheap signature of everything a formation's cover depends on: a wall
    /// built, a crater blown, a house knocked down re-solves every seat at once.
    pub(crate) fn m79_cover_epoch(&self) -> u64 {
        let defenses = self
            .field_defenses
            .iter()
            .filter(|d| !d.destroyed && d.build_progress >= 0.999)
            .count() as u64;
        let ruins = self.world_buildings.iter().filter(|b| b.destroyed).count() as u64;
        (self.map.cover.objects.len() as u64)
            ^ (defenses << 16)
            ^ self.crater_epoch()
            ^ (ruins << 48)
    }

    /// BUG-453: forget the seats of squads that moved off, died or left the field. A crew told
    /// to move that is still packing its gun up has not left: until it walks, nobody else is
    /// given its places.
    pub(crate) fn m79_prune_seats(&mut self) {
        let squads = &self.squads;
        self.m79.seats.retain(|id, _| {
            squads.get(id).is_some_and(|s| {
                s.models > 0 && (s.target_pos.is_none() || s.packup_timer_secs > 0.0)
            })
        });
    }

    /// Milestone 79 per-tick upkeep, after movement.
    pub(crate) fn m79_step(&mut self) {
        self.m79_step_optics();
        self.m79_clear_immune_suppression();
        self.m79_keep_out_of_deep_water();
    }
}
