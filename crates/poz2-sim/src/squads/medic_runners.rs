//! Ambulances and the medics who run out to the wounded.
//!
//! *  **Walking medics** ([`MedicRunner`], [`crate::SimWorld::active_medics`]): the medic
//!    attendants of Medical Bunkers, Battlegroup HQs, Soviet HQs, forward HQs and rally
//!    points, plus two runners that jog out of every healing WC54 ambulance.
//! * **Healing.** The WC54 heal area and USF medic auto-heal reach 20 m as in the sim; the
//!   heal rates are SCAR-scripted (`AE_MedicHeal`), not in the archive.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::*;

/// Ambulance runners each healing WC54 keeps on the field.
pub const AMBULANCE_RUNNERS: usize = 2;
/// Walking medic jog speed (m/s), the retail medic soldier speed.
pub const MEDIC_RUNNER_SPEED: f32 = crate::attendants::ATTENDANT_SPEED;

/// Where a walking medic comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MedicRunnerSource {
    /// A building or field-defense medic ([`crate::BuildingAttendant`] of that id).
    Attendant { attendant_id: u32 },
    /// A runner of a healing WC54 ambulance.
    Ambulance { squad_id: SquadId },
}

/// What a walking medic is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MedicRunnerState {
    /// Waiting at its post.
    Idle,
    /// Jogging out to a wounded squad.
    Jogging,
    /// Kneeling beside the squad, healing.
    Healing,
    /// Jogging back to its post.
    Returning,
}

/// One walking medic for the renderer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MedicRunner {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub faction: Faction,
    pub source: MedicRunnerSource,
    pub x: f32,
    pub z: f32,
    /// `atan2(dx, dz)`, as [`crate::Squad::facing_yaw`].
    pub facing_yaw: f32,
    pub home_x: f32,
    pub home_z: f32,
    pub target_squad: Option<SquadId>,
    pub state: MedicRunnerState,
    pub cur_speed: f32,
}

/// Ambulance runner ids start here, clear of the attendant ids.
const AMBULANCE_RUNNER_ID_BASE: u32 = 0x4000_0000;

impl SimWorld {
    // ---- 6. walking medics -------------------------------------------------------------

    pub(crate) fn m42_step_ambulance_runners(&mut self) {
        // Milestone 57 (BUG-125): retail WC54s heal in place and send nobody out.
        if !crate::squads::dismounted_crews::AMBULANCE_SENDS_RUNNERS {
            self.m42.ambulance_runners.clear();
            return;
        }
        // Healing ambulances keep two runners each; one that stops healing calls them in.
        let ambulances: Vec<(SquadId, PlayerId, TeamId, Faction, f32, f32)> = self
            .squads
            .values()
            .filter(|s| s.models > 0 && is_ambulance(s) && ambulance_heals_now(s))
            .map(|s| (s.id, s.owner, s.team, s.origin_faction, s.x, s.z))
            .collect();
        let healing: std::collections::BTreeSet<SquadId> = ambulances.iter().map(|a| a.0).collect();
        self.m42.ambulance_runners.retain(|r| match r.source {
            MedicRunnerSource::Ambulance { squad_id } => healing.contains(&squad_id),
            MedicRunnerSource::Attendant { .. } => false,
        });
        for &(aid, owner, team, faction, ax, az) in &ambulances {
            let have = self
                .m42
                .ambulance_runners
                .iter()
                .filter(|r| r.source == MedicRunnerSource::Ambulance { squad_id: aid })
                .count();
            for slot in have..AMBULANCE_RUNNERS {
                let id = AMBULANCE_RUNNER_ID_BASE + self.m42.next_runner_id;
                self.m42.next_runner_id += 1;
                let side = if slot == 0 { -1.5 } else { 1.5 };
                self.m42.ambulance_runners.push(MedicRunner {
                    id,
                    owner,
                    team,
                    faction,
                    source: MedicRunnerSource::Ambulance { squad_id: aid },
                    x: ax + side,
                    z: az,
                    facing_yaw: 0.0,
                    home_x: ax + side,
                    home_z: az,
                    target_squad: None,
                    state: MedicRunnerState::Idle,
                    cur_speed: 0.0,
                });
            }
        }
        let r2 = AMBULANCE_HEAL_RADIUS_M * AMBULANCE_HEAL_RADIUS_M;
        let reach2 = crate::attendants::MEDIC_WORK_REACH_M.powi(2);
        let n = self.m42.ambulance_runners.len();
        for i in 0..n {
            let r = self.m42.ambulance_runners[i].clone();
            let MedicRunnerSource::Ambulance { squad_id: aid } = r.source else {
                continue;
            };
            let Some((ax, az)) = self.squads.get(&aid).map(|a| (a.x, a.z)) else {
                continue;
            };
            let wounded = |s: &Squad| {
                s.team == r.team
                    && s.models > 0
                    && s.role.is_infantry()
                    && s.boarded_in.is_none()
                    && s.garrisoned_in.is_none()
                    && s.model_hps
                        .iter()
                        .take(s.models as usize)
                        .any(|hp| *hp < s.hp_per_model - 0.5)
                    && dist_sq(s.x, s.z, ax, az) <= r2
            };
            let taken: Vec<SquadId> = self
                .m42
                .ambulance_runners
                .iter()
                .filter(|o| o.id != r.id && o.source == r.source)
                .filter_map(|o| o.target_squad)
                .collect();
            let target = r
                .target_squad
                .filter(|t| self.squads.get(t).is_some_and(wounded))
                .or_else(|| {
                    self.squads
                        .values()
                        .filter(|s| wounded(s) && !taken.contains(&s.id))
                        .min_by(|a, b| {
                            dist_sq(a.x, a.z, r.x, r.z).total_cmp(&dist_sq(b.x, b.z, r.x, r.z))
                        })
                        .map(|s| s.id)
                });
            // Home is beside the ambulance wherever it parked.
            let side = if (r.id - AMBULANCE_RUNNER_ID_BASE).is_multiple_of(2) {
                -1.5
            } else {
                1.5
            };
            let home = (ax + side, az);
            let goal = target.and_then(|t| self.squads.get(&t).map(|s| (s.x, s.z)));
            let run = &mut self.m42.ambulance_runners[i];
            run.home_x = home.0;
            run.home_z = home.1;
            run.target_squad = target;
            let (gx, gz, working_state) = match goal {
                Some((sx, sz)) => (sx, sz, MedicRunnerState::Healing),
                None => (home.0, home.1, MedicRunnerState::Idle),
            };
            let d2 = dist_sq(run.x, run.z, gx, gz);
            let reach = if goal.is_some() { reach2 } else { 0.25 };
            if d2 <= reach {
                run.cur_speed = 0.0;
                run.state = working_state;
                continue;
            }
            let d = d2.sqrt();
            let step = (MEDIC_RUNNER_SPEED * SIM_DT).min(d);
            run.x += (gx - run.x) / d * step;
            run.z += (gz - run.z) / d * step;
            run.facing_yaw = (gx - run.x).patan2(gz - run.z);
            run.cur_speed = MEDIC_RUNNER_SPEED;
            run.state = if goal.is_some() {
                MedicRunnerState::Jogging
            } else {
                MedicRunnerState::Returning
            };
        }
    }

    /// Rebuild [`SimWorld::active_medics`]: every live medic attendant and ambulance runner.
    pub(crate) fn m42_refresh_active_medics(&mut self) {
        use crate::attendants::AttendantKind;
        let mut out: Vec<MedicRunner> = self
            .attendants
            .iter()
            .filter(|a| a.alive && a.kind == AttendantKind::Medic)
            .map(|a| {
                let (px, pz) = a.idle_post();
                let state = if a.working {
                    MedicRunnerState::Healing
                } else if a.target_squad.is_some() {
                    MedicRunnerState::Jogging
                } else if dist_sq(a.x, a.z, px, pz) > 0.5 * 0.5 {
                    MedicRunnerState::Returning
                } else {
                    MedicRunnerState::Idle
                };
                MedicRunner {
                    id: a.id,
                    owner: a.owner,
                    team: a.team,
                    faction: a.faction,
                    source: MedicRunnerSource::Attendant { attendant_id: a.id },
                    x: a.x,
                    z: a.z,
                    facing_yaw: a.facing_yaw,
                    home_x: a.home_x,
                    home_z: a.home_z,
                    target_squad: a.target_squad,
                    state,
                    cur_speed: a.cur_speed,
                }
            })
            .collect();
        out.extend(self.m42.ambulance_runners.iter().cloned());
        self.active_medics = out;
    }
}
