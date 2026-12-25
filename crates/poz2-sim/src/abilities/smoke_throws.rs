//! Smoke grenades that leave a soldier's hand after the wind-up.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{SIM_DT, SimWorld, SquadId};
use crate::abilities::grenade_aim::throw_origin;

/// A smoke grenade thrown by a squad: wound up in the thrower's hand, then in flight.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SmokeThrow {
    pub squad_id: SquadId,
    /// Where it leaves the hand (the soldier nearest the target).
    pub from: (f32, f32),
    pub target: (f32, f32),
    /// Seconds of wind-up left before it leaves the hand.
    pub windup_secs: f32,
    /// Seconds of flight once thrown.
    pub flight_secs: f32,
    pub radius: f32,
    pub duration_secs: f32,
}

/// BUG-410: retail `cover_smoke_grenades` / `smoke_cover_grenade` throw: `ready_aim_time`
/// 0.125 + `fire/wind_up` 0.619 before the canister leaves the hand.
pub const SMOKE_THROW_WINDUP_SECS: f32 = 0.744;
/// Seconds a thrown smoke canister flies before it starts to smoke.
pub const SMOKE_THROW_FLIGHT_SECS: f32 = 0.75;

impl SimWorld {
    /// BUG-410: squad `squad_id` winds up a smoke canister at `target`: it leaves the hand
    /// of the soldier nearest the target after `windup` (the ability weapon's
    /// `ready_aim_time` + `wind_up`; default [`SMOKE_THROW_WINDUP_SECS`]) and smokes on
    /// landing.
    pub(crate) fn m75_throw_smoke(
        &mut self,
        squad_id: SquadId,
        target: (f32, f32),
        radius: f32,
        duration_secs: f32,
        windup: Option<f32>,
    ) {
        let Some(sq) = self.squads.get_mut(&squad_id) else {
            return;
        };
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
        sq.facing_yaw = (target.0 - sq.x).atan2(target.1 - sq.z);
        let from = throw_origin(sq, target.0, target.1);
        self.m75.smoke_throws.push(SmokeThrow {
            squad_id,
            from,
            target,
            windup_secs: windup.unwrap_or(SMOKE_THROW_WINDUP_SECS),
            flight_secs: SMOKE_THROW_FLIGHT_SECS,
            radius,
            duration_secs,
        });
    }

    /// Smoke canisters still in a hand or in the air (renderer).
    pub fn m75_smoke_throws(&self) -> &[SmokeThrow] {
        &self.m75.smoke_throws
    }

    /// BUG-410: wind up, throw, and land smoke canisters.
    pub(crate) fn step_m75_smoke_throws(&mut self) {
        if self.m75.smoke_throws.is_empty() {
            return;
        }
        let mut landed = Vec::new();
        let squads = &self.squads;
        self.m75.smoke_throws.retain_mut(|t| {
            if t.windup_secs > 0.0 {
                // The throw is called off if the thrower dies or runs.
                let held = squads
                    .get(&t.squad_id)
                    .is_some_and(|s| s.models > 0 && !s.retreating);
                if !held {
                    return false;
                }
                t.windup_secs -= SIM_DT;
                return true;
            }
            t.flight_secs -= SIM_DT;
            if t.flight_secs <= 1e-4 {
                landed.push(*t);
                return false;
            }
            true
        });
        for t in landed {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.smoke_clouds.push(crate::SmokeCloud {
                id,
                x: t.target.0,
                z: t.target.1,
                radius: t.radius,
                remaining_secs: t.duration_secs,
            });
        }
    }
}
