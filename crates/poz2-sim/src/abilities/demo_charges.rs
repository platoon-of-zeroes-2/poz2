//! Demolition charges: planting, the fuse and the blast.

use serde::{Deserialize, Serialize};
use crate::*;

/// Demolition charge: damage, blast radius and the fuse after it is planted.
pub const DEMO_CHARGE_DAMAGE: f32 = 400.0;
pub const DEMO_CHARGE_RADIUS_M: f32 = 8.0;
pub const DEMO_CHARGE_FUSE_SECS: f32 = 8.0;
/// Structure damage of a demolition charge (wrecks a house).
pub const DEMO_CHARGE_STRUCTURE_DAMAGE: f32 = 1200.0;
/// Seconds a planter needs at the spot before the charge is set: retail `engineer_demo_mp`,
/// `combat_engineer_timed_demo_mp`, `commando_demo_mp`, `ranger_limited_demo_mp` and
/// `avre_crew_demolition_charge_mp` `start_target_actions/delay` 10 s (progress bar on),
/// `paratrooper_timed_demo_mp` 5 s ([`demo_charge_plant_secs`]).
pub const DEMO_CHARGE_PLANT_SECS: f32 = 10.0;
/// Retail `paratrooper_timed_demo_mp` plant delay.
pub const PARATROOPER_DEMO_PLANT_SECS: f32 = 5.0;
/// The planter must stay within this distance of the charge while planting: retail ability
/// `range` 4 m plus 2 m for the squad's spread.
pub const DEMO_CHARGE_PLANT_REACH_M: f32 = 6.0;

/// Seconds the retail ability `stem` spends planting its charge.
pub fn demo_charge_plant_secs(stem: &str) -> f32 {
    if stem == "paratrooper_timed_demo_mp" {
        PARATROOPER_DEMO_PLANT_SECS
    } else {
        DEMO_CHARGE_PLANT_SECS
    }
}

/// A planted demolition charge ([`SimWorld::demo_charges`]).
///
/// Two retail kinds share it. Timed charges (`paratrooper_timed_demo_mp` spawns
/// `timed_charge`, "on a 5 second timer") count `fuse_secs` down and go off. Player-
/// triggered charges (every ability that spawns a `demolition_charge_ext` entity, see
/// [`demo_charge_is_player_triggered`]) finish planting (`arm_secs`), then wait, armed,
/// until their owner sends [`crate::SimCommand::DetonateDemoCharge`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DemoCharge {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub x: f32,
    pub z: f32,
    /// Seconds until it goes off: a timed charge's fuse, or the last tick of a triggered one.
    pub fuse_secs: f32,
    pub damage: f32,
    pub radius: f32,
    pub planted_by: SquadId,
    /// Waits for its owner's `DetonateDemoCharge` instead of a fuse.
    #[serde(default)]
    pub player_triggered: bool,
    /// Seconds of planting left (Milestone 35: every charge, timed or triggered). While it
    /// is above zero the planter must stay within [`DEMO_CHARGE_PLANT_REACH_M`], standing,
    /// not retreating and alive, or the planting is interrupted and the charge is gone.
    /// Only a planted charge counts down or can be fired. Progress for the UI:
    /// [`SimWorld::demo_charge_build_progress`].
    #[serde(default)]
    pub arm_secs: f32,
    /// The owner fired it: it goes off when `fuse_secs` runs out (next tick).
    #[serde(default)]
    pub detonating: bool,
}

impl DemoCharge {
    /// Planted and waiting for its owner's trigger.
    pub fn is_armed(&self) -> bool {
        self.is_planted() && self.player_triggered && !self.detonating && self.arm_secs <= 0.0
    }

    /// The planter finished setting it.
    pub fn is_planted(&self) -> bool {
        self.arm_secs <= 0.0
    }

    /// Still counting toward a blast (timed, or triggered and going off).
    fn is_counting_down(&self) -> bool {
        self.is_planted() && (!self.player_triggered || self.detonating)
    }
}

/// Retail abilities whose charge waits for the owner's trigger: each spawns an entity with
/// `demolition_charge_ext` (`demo_charge_mp`, `demo_charge_usf_rangers`,
/// `avre_crew_demo_charge`), the "Player triggered." charge of the UCS help text. The
/// paratroopers' `timed_charge` (no `demolition_charge_ext`, 5 s timer) and the booby
/// traps keep their fuse.
pub fn demo_charge_is_player_triggered(ability_stem: &str) -> bool {
    matches!(
        ability_stem,
        "engineer_demo_mp"
            | "combat_engineer_timed_demo_mp"
            | "commando_demo_mp"
            | "ranger_limited_demo_mp"
            | "avre_crew_demolition_charge_mp"
    )
}

impl SimWorld {
    /// [`SimCommand::DetonateDemoCharge`]: the owner fires an armed, player-triggered
    /// charge. It goes off on this tick's [`Self::step_demo_charges`] (blast, full AoE
    /// damage, structure damage), so the renderer shows the blast at once. Returns whether
    /// the charge was fired; another player's charge, a timed charge and one still being
    /// planted are refused.
    /// Planting progress of demolition charge `charge_id`, 0 to 1 (1 once planted, and for
    /// a charge that is not there).
    pub fn demo_charge_build_progress(&self, charge_id: u32) -> f32 {
        let Some(c) = self.demo_charges.iter().find(|c| c.id == charge_id) else {
            return 1.0;
        };
        if c.is_planted() {
            return 1.0;
        }
        let total = self
            .m23
            .demo_plant_secs
            .get(&charge_id)
            .copied()
            .unwrap_or(DEMO_CHARGE_PLANT_SECS)
            .max(SIM_DT);
        (1.0 - c.arm_secs / total).clamp(0.0, 1.0)
    }

    pub fn detonate_demo_charge(&mut self, player_id: PlayerId, charge_id: u32) -> bool {
        let Some(c) = self
            .demo_charges
            .iter_mut()
            .find(|c| c.id == charge_id && c.owner == player_id)
        else {
            return false;
        };
        if !c.is_armed() {
            return false;
        }
        c.detonating = true;
        c.fuse_secs = SIM_DT;
        true
    }

    pub(crate) fn step_demo_charges(&mut self) {
        // Planting: the planter stays by the charge, standing, or the planting is lost.
        let mut interrupted = Vec::new();
        for i in 0..self.demo_charges.len() {
            let c = &self.demo_charges[i];
            if c.is_planted() {
                continue;
            }
            let ok = self.squads.get(&c.planted_by).is_some_and(|s| {
                s.models > 0
                    && !s.retreating
                    && s.target_pos.is_none()
                    && s.garrisoned_in.is_none()
                    && s.boarded_in.is_none()
                    && dist_sq(s.x, s.z, c.x, c.z)
                        <= DEMO_CHARGE_PLANT_REACH_M * DEMO_CHARGE_PLANT_REACH_M
            });
            if !ok {
                interrupted.push((c.id, c.x, c.z));
                continue;
            }
            let c = &mut self.demo_charges[i];
            c.arm_secs = (c.arm_secs - SIM_DT).max(0.0);
            if c.arm_secs <= 0.0 {
                let id = c.id;
                self.m23.demo_plant_secs.remove(&id);
            }
        }
        for (id, x, z) in interrupted {
            self.demo_charges.retain(|c| c.id != id);
            self.m23.demo_plant_secs.remove(&id);
            self.push_ticker(x, z, "DEMOLITION INTERRUPTED", TickerKind::Bounce);
        }
        let mut blown = Vec::new();
        for c in &mut self.demo_charges {
            if !c.is_counting_down() {
                continue;
            }
            c.fuse_secs -= SIM_DT;
            if c.fuse_secs <= 0.0 {
                blown.push(c.clone());
            }
        }
        self.demo_charges
            .retain(|c| !c.is_counting_down() || c.fuse_secs > 0.0);
        for c in blown {
            let source =
                DamageSource::labeled(c.owner, "DEMOLITION CHARGE", SquadRole::Pioneer, false);
            // The satchel pipeline breaches hedgerows, wrecks props and shakes squads.
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.grenades.push(ActiveGrenade {
                id,
                owner_team: c.team,
                start_x: c.x,
                start_z: c.z,
                target_x: c.x,
                target_z: c.z,
                fuse_total: SIM_DT,
                fuse_remaining: SIM_DT * 0.5,
                payload: GrenadePayload::SatchelCharge,
                source_player: c.owner,
                source_name: "Demolition Charge".to_string(),
                source_role: SquadRole::Pioneer,
                source_mortar: false,
                source_squad: Some(c.planted_by),
            });
            // Everything inside the blast takes the full charge, the planter's own side too
            // (Milestone 55, BUG-103: JD's rule over retail `engineer_demoliion_mp`'s 0.25).
            let victims: Vec<(SquadId, bool)> = self
                .squads
                .values()
                .filter(|s| s.models > 0 && dist_sq(s.x, s.z, c.x, c.z) <= c.radius * c.radius)
                .map(|s| (s.id, s.team == c.team))
                .collect();
            let mut dead = Vec::new();
            for (v, friendly) in victims {
                let ff = if friendly {
                    crate::combat::friendly_fire::DEMOLITION_FRIENDLY_FIRE.near
                } else {
                    1.0
                };
                let dmg = c.damage * ff;
                if self.hurt_and_record(v, dmg, &source) {
                    dead.push(v);
                }
            }
            self.cleanup_dead_squads(dead);
            self.damage_world_buildings_near(c.x, c.z, DEMO_CHARGE_STRUCTURE_DAMAGE, Some(&source));
            // A demolition charge leaves a deep crater: Heavy cover, never heals.
            self.add_demolition_crater(c.x, c.z);
            self.push_ticker(c.x, c.z, "DEMOLITION!", TickerKind::Critical);
        }
    }
}
