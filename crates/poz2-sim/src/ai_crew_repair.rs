//! US Forces AI: a damaged vehicle's own crew climbs out and mends it.
//!
//! Every US vehicle but the ambulance and the assault half-track carries a Vehicle Crew that
//! repairs (1.6 hp per man and second). A damaged vehicle that is out of the fight on its own
//! side's ground no longer waits for a Rear Echelon squad ([`TacticalAiController::crew_repairs`]):
//!
//! 1. it stops, and its crew climbs out and repairs it;
//! 2. the crew climbs back in once it is whole, or at once when an enemy or a shell comes
//!    near, and when the work does not get on;
//! 3. a vehicle whose crew died outside gets a new one from the nearest squad.
//!
//! While they work, neither the crew nor the parked vehicle gets any other order.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ai::TacticalAiController;
use crate::ai_objectives::SEC;
use crate::vehicles::vehicle_crew_repair::DISMOUNT_MAX_SPEED_MPS;
use crate::{
    OrderKind, PlayerId, PlayerObservation, SIM_TICK_HZ, SimCommand, SimWorld, SquadId,
    US_VEHICLE_CREW_SQUAD, dist_sq,
};

/// A stopped vehicle with less health than this is worth climbing out for ...
const CLIMB_OUT_HP: f32 = 0.85;
/// ... and one under way stops for it below this.
const PULL_OVER_HP: f32 = 0.7;
/// Whole again.
const WHOLE_HP: f32 = 0.995;
/// Out of the fight for this long (s) before the crew leaves its armor.
const CALM_SECS: f32 = 8.0;
/// An enemy seen this near (m) within the last [`THREAT_TICKS`] is a threat.
const THREAT_M: f32 = 60.0;
const THREAT_TICKS: u64 = 6 * SEC;
/// This near its own HQ (m) a vehicle is at home, whoever holds the nearest point.
const HOME_M: f32 = 45.0;
/// A repair that gains nothing for this long is given up.
const STUCK_TICKS: u64 = 25 * SEC;
/// The crew stays in for this long after a threat, and after a repair that got nowhere.
const STAY_IN_TICKS: u64 = 10 * SEC;
const GIVEN_UP_TICKS: u64 = 60 * SEC;
/// A squad this near (m) mans a vehicle whose crew is dead.
const NEW_CREW_M: f32 = 60.0;

/// One of the player's US vehicles that has a Vehicle Crew, in or out of it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CrewedHull {
    pub hull: SquadId,
    /// Nobody is inside.
    pub parked: bool,
    /// Its crew, when that is out and alive.
    pub crew: Option<SquadId>,
    /// The crew could climb out now, but for the speed.
    pub can_leave: bool,
    pub stopped: bool,
    /// It has a critical that a repair clears.
    pub critical: bool,
    /// Seconds since it last fired or was hit.
    pub calm_secs: f32,
}

/// Repairs under way, by vehicle.
#[derive(Debug, Clone, Default)]
pub(crate) struct AiCrewRepair {
    /// Best health so far, and when it last rose.
    jobs: BTreeMap<SquadId, (f32, u64)>,
    /// The crew stays in until this tick.
    stay_in: BTreeMap<SquadId, u64>,
}

/// What [`TacticalAiController::crew_repairs`] decided.
#[derive(Debug, Default)]
pub(crate) struct CrewOrders {
    pub(crate) cmds: Vec<SimCommand>,
    /// Vehicles and squads with an errand here: no other order this think.
    pub(crate) busy: Vec<SquadId>,
    /// Crews outside: the rest of the AI does not count them as squads.
    pub(crate) crews: Vec<SquadId>,
}

impl SimWorld {
    /// `player`'s US vehicles that have a Vehicle Crew.
    pub(crate) fn crewed_hulls(&self, player: PlayerId) -> Vec<CrewedHull> {
        self.squads
            .values()
            .filter(|v| v.owner == player && v.models > 0)
            .filter(|v| crate::us_dismount_squad(v) == Some(US_VEHICLE_CREW_SQUAD))
            .map(|v| {
                let last = v.last_combat_tick.max(v.last_damaged_tick);
                CrewedHull {
                    hull: v.id,
                    parked: v.abandoned_vehicle,
                    crew: self
                        .squads
                        .values()
                        .find(|c| {
                            v.abandoned_vehicle
                                && c.crew_of_vehicle == Some(v.id)
                                && c.owner == player
                                && c.models > 0
                        })
                        .map(|c| c.id),
                    can_leave: self.can_dismount_crew(player, v.id),
                    stopped: v.cur_speed.abs() <= DISMOUNT_MAX_SPEED_MPS
                        && v.target_pos.is_none()
                        && v.waypoints.is_empty(),
                    critical: v.engine_damaged || v.engine_destroyed || v.main_gun_destroyed,
                    calm_secs: last.map_or(f32::MAX, |t| {
                        self.tick.saturating_sub(t) as f32 / SIM_TICK_HZ as f32
                    }),
                }
            })
            .collect()
    }
}

/// An enemy, or a shell about to land, near `(x, z)`.
fn threatened(obs: &PlayerObservation, x: f32, z: f32) -> bool {
    obs.enemies.iter().any(|e| {
        e.models > 0
            && e.ticks_since_seen <= THREAT_TICKS
            && dist_sq(e.x, e.z, x, z) <= THREAT_M * THREAT_M
    }) || obs
        .incoming_hazards
        .iter()
        .any(|h| dist_sq(h.x, h.z, x, z) <= (h.radius + 8.0).powi(2))
}

/// `(x, z)` lies at home or on ground whose nearest point the team holds.
fn on_own_ground(obs: &PlayerObservation, x: f32, z: f32) -> bool {
    dist_sq(x, z, obs.hq.0, obs.hq.1) <= HOME_M * HOME_M
        || obs
            .points
            .iter()
            .min_by(|a, b| {
                dist_sq(a.x, a.z, x, z)
                    .total_cmp(&dist_sq(b.x, b.z, x, z))
                    .then(a.id.cmp(&b.id))
            })
            .is_some_and(|p| p.owner_team == Some(obs.team))
}

impl TacticalAiController {
    /// Send the crews of damaged vehicles out to mend them, and back in.
    pub(crate) fn crew_repairs(&mut self, obs: &PlayerObservation) -> CrewOrders {
        let mut out = CrewOrders::default();
        let hulls = &obs.m85.crewed_hulls;
        let tick = obs.tick;
        let climbs_out = self.skill().repairs_vehicles;
        let state = &mut self.crew_repair;
        state
            .jobs
            .retain(|id, _| hulls.iter().any(|h| h.hull == *id && h.parked));
        state.stay_in.retain(|_, until| *until > tick);
        for h in hulls {
            let Some(sq) = obs.own_squads.iter().find(|s| s.id == h.hull) else {
                continue;
            };
            let threat = threatened(obs, sq.x, sq.z);
            let whole = sq.hp_ratio >= WHOLE_HP && !h.critical;
            if !h.parked {
                let hurt = |hp: f32| sq.hp_ratio < hp || h.critical;
                if !climbs_out
                    || !h.can_leave
                    || threat
                    || h.calm_secs < CALM_SECS
                    || state.stay_in.contains_key(&h.hull)
                    || !on_own_ground(obs, sq.x, sq.z)
                {
                    continue;
                }
                if h.stopped && hurt(CLIMB_OUT_HP) {
                    out.cmds
                        .push(SimCommand::DismountVehicleCrew { squad_id: h.hull });
                    out.busy.push(h.hull);
                } else if !h.stopped && hurt(PULL_OVER_HP) {
                    out.cmds.push(SimCommand::Stop { squad_id: h.hull });
                    out.busy.push(h.hull);
                }
                continue;
            }
            out.busy.push(h.hull);
            let Some(crew) = h.crew else {
                // Its crew is dead: the nearest squad mans it.
                let manned = obs
                    .own_squads
                    .iter()
                    .any(|s| s.order == OrderKind::RecrewVehicle(h.hull));
                let next = obs
                    .own_squads
                    .iter()
                    .filter(|s| s.role.is_infantry() && !s.role.is_team_weapon())
                    .filter(|s| s.idle && !s.in_combat && !out.busy.contains(&s.id))
                    .filter(|s| !hulls.iter().any(|h| h.crew == Some(s.id)))
                    .map(|s| (dist_sq(s.x, s.z, sq.x, sq.z), s.id))
                    .filter(|d| d.0 <= NEW_CREW_M * NEW_CREW_M)
                    .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                if !manned
                    && !threat
                    && let Some((_, squad_id)) = next
                {
                    out.cmds.push(SimCommand::RecrewVehicle {
                        squad_id,
                        vehicle_id: h.hull,
                    });
                    out.busy.push(squad_id);
                }
                continue;
            };
            out.crews.push(crew);
            let job = state.jobs.entry(h.hull).or_insert((sq.hp_ratio, tick));
            if sq.hp_ratio > job.0 + 1e-3 {
                *job = (sq.hp_ratio, tick);
            }
            let stuck = tick.saturating_sub(job.1) >= STUCK_TICKS;
            let order = obs
                .own_squads
                .iter()
                .find(|s| s.id == crew)
                .map_or(OrderKind::None, |s| s.order);
            if whole || threat || stuck {
                if !whole {
                    let wait = if threat { STAY_IN_TICKS } else { GIVEN_UP_TICKS };
                    state.stay_in.insert(h.hull, tick + wait);
                }
                if order != OrderKind::RecrewVehicle(h.hull) {
                    out.cmds.push(SimCommand::RecrewVehicle {
                        squad_id: crew,
                        vehicle_id: h.hull,
                    });
                }
            } else if order != OrderKind::RepairVehicle(h.hull) && sq.hp_ratio < WHOLE_HP {
                out.cmds.push(SimCommand::RepairVehicle {
                    squad_id: crew,
                    target_squad_id: h.hull,
                });
            }
        }
        out
    }
}
