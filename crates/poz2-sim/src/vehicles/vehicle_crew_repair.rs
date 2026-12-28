//! Dismounted US vehicle crews repair vehicles.
//!
//! *  **USF vehicle crews** (`vehicle_crew_squad_mp`): the existing
//!    [`crate::SimCommand::DismountVehicleCrew`] now needs the vehicle stopped; the crew
//!    auto-repairs its parked vehicle (`vehicle_crew_auto_repair`: 10 m, 8 s out of combat,
//!    standing still) at the retail `aef_repair_ability_vehicle_crew_mp` rate (1.6 hp per
//!    crewman per second, +0.9 from Vet 2, +0.5 with Elite Vehicle Crews), clearing criticals
//!    at full health, then climbs back in with [`crate::SimCommand::RecrewVehicle`].
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use crate::*;

/// `vehicle_crew_auto_repair` `area_info/radius`.
pub const VEHICLE_CREW_AUTO_REPAIR_RADIUS_M: f32 = 10.0;
/// `vehicle_crew_auto_repair` `required_in_state/in_combat_since` (s).
pub const VEHICLE_CREW_OUT_OF_COMBAT_SECS: f32 = 8.0;
/// `aef_repair_ability_vehicle_crew_mp` `heal_action/amount`: hp each crewman adds per second.
pub const VEHICLE_CREW_REPAIR_HP_PER_MAN_SEC: f32 = 1.6;
/// The Vet 2 `heal_action` on top.
pub const VEHICLE_CREW_VET2_REPAIR_BONUS: f32 = 0.9;
/// The `elite_vehicle_crews` `heal_action` on top.
pub const VEHICLE_CREW_ELITE_REPAIR_BONUS: f32 = 0.5;
/// A vehicle faster than this is not stopped: its crew cannot dismount (m/s).
pub const DISMOUNT_MAX_SPEED_MPS: f32 = 0.5;

impl SimWorld {
    // ---- 4. USF vehicle crews ----------------------------------------------------------

    /// Hit points per second a US vehicle crew `crew` repairs at (retail
    /// `aef_repair_ability_vehicle_crew_mp`).
    pub fn vehicle_crew_repair_rate(&self, crew: &Squad) -> f32 {
        let mut per_man = VEHICLE_CREW_REPAIR_HP_PER_MAN_SEC;
        if crew.vet_level >= 2 {
            per_man += VEHICLE_CREW_VET2_REPAIR_BONUS;
        }
        if self.players.get(crew.owner as usize).is_some_and(|p| {
            p.doctrine_unlocks
                .iter()
                .any(|k| k.ends_with("elite_vehicle_crews.rgd"))
        }) {
            per_man += VEHICLE_CREW_ELITE_REPAIR_BONUS;
        }
        per_man * crew.models as f32
    }

    /// `vehicle_crew_auto_repair`: a dismounted crew standing still, out of combat for 8 s,
    /// mends its own parked vehicle (or the nearest damaged friendly vehicle) within 10 m.
    pub(crate) fn m42_step_vehicle_crew_repairs(&mut self) {
        let quiet = (VEHICLE_CREW_OUT_OF_COMBAT_SECS * SIM_TICK_HZ as f32).round() as u64;
        let tick = self.tick;
        let crews: Vec<(SquadId, f32, f32, TeamId, Option<SquadId>, f32)> = self
            .squads
            .values()
            .filter(|s| {
                s.retail_squad == crate::US_VEHICLE_CREW_SQUAD && s.models > 0 && !s.retreating
            })
            .filter(|s| s.target_pos.is_none() && s.waypoints.is_empty() && s.cur_speed < 0.1)
            .filter(|s| {
                !matches!(
                    s.order,
                    OrderKind::RepairVehicle(_) | OrderKind::RecrewVehicle(_)
                )
            })
            .filter(|s| {
                s.last_combat_tick
                    .is_none_or(|t| tick.saturating_sub(t) >= quiet)
            })
            .map(|s| {
                (
                    s.id,
                    s.x,
                    s.z,
                    s.team,
                    s.crew_of_vehicle,
                    self.vehicle_crew_repair_rate(s),
                )
            })
            .collect();
        let r2 = VEHICLE_CREW_AUTO_REPAIR_RADIUS_M * VEHICLE_CREW_AUTO_REPAIR_RADIUS_M;
        for (cid, cx, cz, team, own, rate) in crews {
            let needs = |v: &Squad| {
                v.team == team
                    && v.role.is_vehicle()
                    && v.models > 0
                    && (v.current_model_hp < v.hp_per_model - 0.1 || v.has_vehicle_critical())
                    && dist_sq(v.x, v.z, cx, cz) <= r2
            };
            let target = own
                .filter(|id| self.squads.get(id).is_some_and(needs))
                .or_else(|| {
                    self.squads
                        .values()
                        .filter(|v| needs(v))
                        .min_by(|a, b| {
                            dist_sq(a.x, a.z, cx, cz).total_cmp(&dist_sq(b.x, b.z, cx, cz))
                        })
                        .map(|v| v.id)
                });
            let Some(tid) = target else {
                continue;
            };
            self.m86_note_work(cid, crate::combat::situational_modifiers::Work::Repair);
            let mut done = None;
            if let Some(t) = self.squads.get_mut(&tid) {
                t.current_model_hp = (t.current_model_hp + rate * SIM_DT).min(t.hp_per_model);
                if let Some(last) = t.model_hps.last_mut() {
                    *last = t.current_model_hp;
                }
                clear_criticals_if_repaired(t);
                if t.current_model_hp >= t.hp_per_model - 0.1 {
                    done = Some((t.x, t.z));
                }
            }
            let (tx, tz) = self
                .squads
                .get(&tid)
                .map(|t| (t.x, t.z))
                .unwrap_or((cx, cz));
            if let Some(c) = self.squads.get_mut(&cid) {
                c.facing_yaw = (tx - cx).patan2(tz - cz);
            }
            if let Some((x, z)) = done {
                self.push_ticker(x, z, "VEHICLE REPAIRED!", TickerKind::Xp);
            }
        }
    }
}
