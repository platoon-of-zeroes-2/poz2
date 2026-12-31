//! Friendly vehicles give each other room: one that comes up behind a parked hull of its own
//! side steers round it, and one that follows another keeps a hull's length behind it.
//!
//! The pass-by slide in `step_vehicle_travel` only answers oncoming and crossing hulls. A column
//! sent to the same place drove its noses into the tails before it, and the separation push
//! then shoved whoever stood there out of his firing position.
use poz2_map::portable_math::PortableMath;
use crate::{SquadId, TeamId};

/// Another vehicle seen at the start of the tick, for right-hand pass-by steering.
pub(crate) struct VehNear {
    pub(crate) id: SquadId,
    pub(crate) team: TeamId,
    pub(crate) x: f32,
    pub(crate) z: f32,
    /// The way it drives (the tail's, when it backs).
    pub(crate) fx: f32,
    pub(crate) fz: f32,
    pub(crate) speed: f32,
    /// It has nowhere to go.
    pub(crate) parked: bool,
}

/// Two tanks whose centres pass at this distance (m) do not push one another aside: that starts
/// at 5.2 m (the squad separation gives each 2.6 m).
const PASS_M: f32 = 5.6;
/// A parked hull nearer to the way than this (m) is in it.
const LANE_M: f32 = 5.3;
/// It looks this far (m) ahead at a stand, and this much further for every metre a second.
const LOOK_AHEAD_M: f32 = 8.0;
const LOOK_AHEAD_SECS: f32 = 1.6;
/// The furthest (rad) it turns off its way for a parked hull: tracks stay below the angle at
/// which they stop and turn on the spot.
const SWERVE_RAD: f32 = 0.8;
/// Behind a hull that drives the same way it keeps this far (m, centre to centre), and slows
/// down from this far on.
const FOLLOW_M: f32 = 7.0;
const FOLLOW_FROM_M: f32 = 11.0;
/// It never waits altogether (m/s): the one in front may be stuck.
const CREEP_MPS: f32 = 0.8;

/// Two that come towards each other look so many seconds of their closing speed ahead.
const MEET_SECS: f32 = 2.2;
/// They keep to the right, unless each has the other this far (m) to its right already.
const KEEPS_LEFT_M: f32 = 1.5;
/// Two hulls get past each other side by side at this distance (m), where there is no more room.
const SQUEEZE_BY_M: f32 = 4.2;

/// Half as wide (m) as a hull is.
const HALF_HULL_M: f32 = 1.6;

/// How a driver passes one of its own side who comes towards it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Meeting {
    pub(crate) with: SquadId,
    /// It passes to the right of him (1) or to the left (-1).
    pub(crate) side: f32,
    /// How far (rad) it turns off its way for that.
    pub(crate) turn: f32,
}

/// The vehicle that looks out: who it is, where, which way its next waypoint lies (rad), how
/// far (m), and its speed.
pub(crate) struct Driver {
    pub(crate) id: SquadId,
    pub(crate) team: TeamId,
    pub(crate) at: (f32, f32),
    pub(crate) way: f32,
    pub(crate) left: f32,
    pub(crate) speed: f32,
}

impl Driver {
    /// The friendly vehicles, how far ahead each is on the way, and how far to its right-hand
    /// side (negative: to the left).
    fn friends<'a>(
        &'a self,
        others: &'a [VehNear],
    ) -> impl Iterator<Item = (&'a VehNear, f32, f32)> {
        let (sin, cos) = self.way.psin_cos();
        others
            .iter()
            .filter(|o| o.id != self.id && o.team == self.team)
            .map(move |o| {
                let (dx, dz) = (o.x - self.at.0, o.z - self.at.1);
                (o, dx * sin + dz * cos, dx * cos - dz * sin)
            })
    }

    /// Issue #173: the friend it meets head-on, and how the two pass. Each goes half the way
    /// aside, and both work out the same side from the same numbers: they used to notice each
    /// other at 7.5 m, too late to steer, and drove through one another.
    pub(crate) fn meets(
        &self,
        others: &[VehNear],
        shut: impl Fn((f32, f32)) -> bool,
    ) -> Option<Meeting> {
        let own = others.iter().find(|o| o.id == self.id)?;
        let (o, ahead, right, along) = others
            .iter()
            .filter(|o| o.id != self.id && o.team == self.team && !o.parked)
            .filter(|o| own.fx * o.fx + own.fz * o.fz < -0.5)
            .filter_map(|o| {
                // The line the two meet on: seen from him it is the same, turned round.
                let (x, z) = (own.fx - o.fx, own.fz - o.fz);
                let len = x.phypot(z).max(1e-3);
                let along = (x / len, z / len);
                let (dx, dz) = (o.x - own.x, o.z - own.z);
                let ahead = dx * along.0 + dz * along.1;
                let right = dx * along.1 - dz * along.0;
                let look = LOOK_AHEAD_M + MEET_SECS * (own.speed + o.speed);
                (ahead > 1.0 && ahead <= look && right.abs() < LANE_M)
                    .then_some((o, ahead, right, along))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.id.cmp(&b.0.id)))?;
        let first = if right > KEEPS_LEFT_M { -1.0 } else { 1.0 };
        // Half way between them, each so far to its own side.
        let mid = ((own.x + o.x) * 0.5, (own.z + o.z) * 0.5);
        let beside = |off: f32| (mid.0 + along.1 * off, mid.1 - along.0 * off);
        let (side, half) = [PASS_M, SQUEEZE_BY_M]
            .into_iter()
            .flat_map(|room| [(first, room * 0.5), (-first, room * 0.5)])
            .find(|&(side, half)| {
                // Room for the whole of each hull, not for its middle alone.
                let open = |off: f32| !shut(beside(off)) && !shut(beside(off + HALF_HULL_M.copysign(off)));
                open(side * half) && open(-side * half)
            })?;
        let across = right * 0.5 + side * half;
        // Off the line they meet on, and that off its way.
        let to = along.0.patan2(along.1) + across.patan2(ahead * 0.5);
        let turn = crate::wrap_angle(to - self.way);
        Some(Meeting {
            with: o.id,
            side,
            turn: turn.clamp(-SWERVE_RAD, SWERVE_RAD),
        })
    }

    /// How far (rad) it turns off its way to pass the parked friend it would run into. Zero if
    /// there is none, if it is sent right to him, or if neither side of him is open.
    pub(crate) fn swerve(&self, others: &[VehNear], shut: impl Fn((f32, f32)) -> bool) -> f32 {
        let look = LOOK_AHEAD_M + LOOK_AHEAD_SECS * self.speed;
        let in_lane = |along: f32, lat: f32| {
            along > 1.0 && along <= look && lat.abs() < LANE_M && self.left > along + PASS_M
        };
        let Some((_, along, lat)) = self
            .friends(others)
            .filter(|(o, along, lat)| o.parked && in_lane(*along, *lat))
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.id.cmp(&b.0.id)))
        else {
            return 0.0;
        };
        let (sin, cos) = self.way.psin_cos();
        let spot = |side: f32| {
            let across = lat + side * PASS_M;
            let at = (
                self.at.0 + sin * along + cos * across,
                self.at.1 + cos * along - sin * across,
            );
            (across, at)
        };
        // The side he leaves open; right in front of it, the right-hand one.
        let near = if lat > 0.2 { -1.0 } else { 1.0 };
        [near, -near]
            .into_iter()
            .map(spot)
            .find(|(_, at)| {
                !shut(*at)
                    && !others.iter().any(|o| {
                        o.id != self.id && o.parked && (o.x - at.0).phypot(o.z - at.1) < LANE_M
                    })
            })
            .map_or(0.0, |(across, _)| {
                across.patan2(along).clamp(-SWERVE_RAD, SWERVE_RAD)
            })
    }

    /// The most (m/s) it drives behind a friend who goes the same way.
    pub(crate) fn pace(&self, others: &[VehNear]) -> f32 {
        let (sin, cos) = self.way.psin_cos();
        self.friends(others)
            .filter(|(o, along, lat)| {
                !o.parked
                    && *along > 2.5
                    && *along < FOLLOW_FROM_M
                    && lat.abs() < 3.0
                    && o.fx * sin + o.fz * cos > 0.55
            })
            .map(|(o, along, _)| (o.speed + 0.6 * (along - FOLLOW_M)).max(CREEP_MPS))
            .fold(f32::MAX, f32::min)
    }
}
