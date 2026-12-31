//! Vehicle criticals that repairs clear, and abandoned vehicles any infantry can recrew.
//!
//! - `attrib/critical/vehicle_damage_engine.rgd`: `speed_maximum_modifier` x0.4 and
//!   `rotation_speed_modifier` x0.6, `repairable`.
//! - `attrib/critical/vehicle_destroy_maingun.rgd`: `enable_weapon_modifier` -1 on the main
//!   gun hardpoints only, so coaxial and hull machine guns keep firing; `repairable`.
//! - `attrib/critical/vehicle_blind.rgd` and `vehicle_optics_damaged.rgd`: sight
//!   `sight_radius_modifier` x0 (8 s) and main-gun accuracy x0.25 (15 s), both `repairable`.
//!   The sim keeps one Optics Damaged state that cuts sight to [`OPTICS_DAMAGED_SIGHT_M`]
//!   until the hull is repaired to full health (JD's M33 brief).
//! - `attrib/critical/vehicle_abandon.rgd`: `abandon_action`, then `trigger_critical_action`
//!   `vehicle_destroy_engine` with `remove_at_health` 1.0; not repairable (a crew ends it).
//! - `attrib/ebps/races/*/vehicles/*` `health_ext/criticals`: band 0.2 rolls
//!   `vehicle_destroy_maingun` 10 against `_no_critical` 90; band 0.0 (the killing hit)
//!   rolls `vehicle_destroy` 65, `vehicle_out_of_control_fast` 20 and `vehicle_abandon` 5
//!   (most hulls; some add `vehicle_destroy_brew_up`).
//! * **Optics (BUG-450).** Optics Damaged lasts [`OPTICS_DAMAGED_SECS`] and comes only from
//!   special hits (Target Weak Point, Blind, critical shots); routine penetrations no longer
//!   roll it.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::vehicles::crew_veterancy::CrewVeterancy;
use crate::{
    is_ambulance, kill_model_at, OrderKind, SIM_DT, SimWorld, Squad, SquadId, TickerKind,
    US_MEDIC_SQUAD, US_VEHICLE_CREW_SQUAD,
};

/// Retail `vehicle_damage_engine` `speed_maximum_modifier` (x0.4 top speed).
pub const ENGINE_DAMAGED_SPEED_MULT: f32 = 0.4;
/// Retail `vehicle_damage_engine` `rotation_speed_modifier` (x0.6 hull rotation).
pub const ENGINE_DAMAGED_ROTATION_MULT: f32 = 0.6;
/// Sight of a vehicle with damaged optics (m) until it is repaired to full health.
pub const OPTICS_DAMAGED_SIGHT_M: f32 = 12.0;
/// Retail `health_ext/criticals` band at which a penetration can destroy the main gun.
pub const MAIN_GUN_CRITICAL_HP_RATIO: f32 = 0.20;
/// Retail weight of `vehicle_destroy_maingun` in that band: 10 against `_no_critical` 90.
pub const MAIN_GUN_CRITICAL_CHANCE: f32 = 0.10;
/// Optics Damaged chance on a penetration below 40% health. Retail rolls its optics
/// criticals from weapon and ability actions rather than the hull table; the sim folds
/// them into the penetration roll at this sim-chosen rate.
pub const OPTICS_CRITICAL_CHANCE: f32 = 0.05;
/// Retail weight of `vehicle_abandon` on the killing hit: 5 of 90 (`vehicle_destroy` 65,
/// `vehicle_out_of_control_fast` 20, `vehicle_abandon` 5), the table 56 of the 86
/// multiplayer vehicles that can be abandoned use (Panzer IV, T-34 and most others; the
/// Sherman's adds `vehicle_destroy_brew_up` 20 for 5 of 110).
pub const VEHICLE_ABANDON_CHANCE: f32 = 5.0 / 90.0;
/// Health share an abandoned hull keeps after the killing hit (sim choice: low, still
/// standing, one or two more shells finish it).
pub const ABANDONED_VEHICLE_HP_RATIO: f32 = 0.10;
/// Soldiers a recrewing infantry squad hands over to an abandoned vehicle. A squad of this
/// size or smaller climbs in whole.
pub const RECREW_TRANSFER_MODELS: u32 = 2;
/// [`crate::det_roll`] salt of the abandon roll, so it never disturbs the shared RNG.
pub(crate) const ABANDON_ROLL_SALT: u32 = 0x33_ab_4d;

/// One retail vehicle critical the sim models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VehicleCritical {
    /// `vehicle_damage_engine`: top speed x0.4, hull rotation x0.6.
    EngineDamaged,
    /// `vehicle_destroy_engine`: immobile.
    EngineDestroyed,
    /// `vehicle_destroy_maingun`: the cannon is silent; coaxial and hull MGs still fire.
    MainGunDestroyed,
    /// `vehicle_blind` / `vehicle_optics_damaged`: sight cut to 12 m.
    OpticsDamaged,
    /// `vehicle_crew_shocked`: no moving or firing for 5 s.
    CrewShocked,
    /// `vehicle_abandon`: the crew bailed out; any infantry squad may recrew it.
    Abandoned,
}

impl VehicleCritical {
    /// Kicker text shown when the critical lands.
    pub fn ticker_text(self) -> &'static str {
        match self {
            Self::EngineDamaged => "ENGINE DAMAGED!",
            Self::EngineDestroyed => "ENGINE DESTROYED!",
            Self::MainGunDestroyed => "MAIN GUN DESTROYED!",
            Self::OpticsDamaged => "OPTICS DAMAGED!",
            Self::CrewShocked => "CREW SHOCKED!",
            Self::Abandoned => "VEHICLE ABANDONED!",
        }
    }

    /// Whether repairing the hull back to full health clears it.
    pub fn repairable(self) -> bool {
        !matches!(self, Self::CrewShocked | Self::Abandoned)
    }
}

impl Squad {
    /// Sight radius after vehicle criticals: Optics Damaged caps it at
    /// [`OPTICS_DAMAGED_SIGHT_M`].
    pub fn effective_vision_radius(&self) -> f32 {
        let sight = self.vision_radius + self.m86.sight_add;
        if self.optics_damaged {
            sight.min(OPTICS_DAMAGED_SIGHT_M)
        } else {
            sight
        }
    }

    /// Every vehicle critical active on this squad, for the HUD.
    pub fn vehicle_criticals(&self) -> Vec<VehicleCritical> {
        let mut out = Vec::new();
        if self.engine_destroyed {
            out.push(VehicleCritical::EngineDestroyed);
        } else if self.engine_damaged {
            out.push(VehicleCritical::EngineDamaged);
        }
        if self.main_gun_destroyed {
            out.push(VehicleCritical::MainGunDestroyed);
        }
        if self.optics_damaged {
            out.push(VehicleCritical::OpticsDamaged);
        }
        if self.crew_shocked_ticks > 0 {
            out.push(VehicleCritical::CrewShocked);
        }
        if self.abandoned_vehicle {
            out.push(VehicleCritical::Abandoned);
        }
        out
    }
}

/// The retail band-0.0 roll on a vehicle's killing hit: `true` ([`VEHICLE_ABANDON_CHANCE`])
/// when the crew bails out and the hull stays. A [`crate::det_roll`], so it never draws from
/// the shared RNG stream.
pub(crate) fn lethal_hit_abandons(tick: u64, vehicle_id: SquadId) -> bool {
    crate::det_roll(tick, vehicle_id, ABANDON_ROLL_SALT) < VEHICLE_ABANDON_CHANCE
}

/// A dismounted US crew or medic squad: it climbs into a hull whole.
pub(crate) fn is_dedicated_vehicle_crew(sq: &Squad) -> bool {
    sq.crew_of_vehicle.is_some()
        || sq.retail_squad == US_VEHICLE_CREW_SQUAD
        || sq.retail_squad == US_MEDIC_SQUAD
}

/// Turn a vehicle whose crew just bailed out into an abandoned hull: no orders, no fire,
/// engine destroyed until repaired to full health (retail `vehicle_abandon` triggers
/// `vehicle_destroy_engine`). A hull the killing hit emptied keeps
/// [`ABANDONED_VEHICLE_HP_RATIO`] of its health.
///
/// Its veterancy, XP and kills go with the crew ([`crate::vehicles::crew_veterancy`]).
pub(crate) fn abandon_in_place(sq: &mut Squad) {
    CrewVeterancy::take_from(sq);
    if sq.model_hps.is_empty() {
        sq.model_hps
            .push((sq.hp_per_model * ABANDONED_VEHICLE_HP_RATIO).max(1.0));
        sq.models = 1;
        sq.current_model_hp = sq.model_hps[0];
    }
    sq.abandoned_vehicle = true;
    sq.engine_destroyed = true;
    sq.crew_shocked_ticks = 0;
    sq.ambulance_heal_active = false;
    sq.waypoints.clear();
    sq.target_pos = None;
    sq.order = OrderKind::None;
    sq.order_queue.clear();
    sq.focus_target = None;
    sq.focus_building = None;
    sq.cur_speed = 0.0;
    sq.capturing_point = None;
}

impl SimWorld {
    /// Land critical `crit` on vehicle `squad_id` directly (scripted damage, abilities,
    /// tests). Returns `false` when it is not a live vehicle.
    pub fn apply_vehicle_critical(&mut self, squad_id: SquadId, crit: VehicleCritical) -> bool {
        let Some(v) = self
            .squads
            .get_mut(&squad_id)
            .filter(|v| v.role.is_vehicle() && v.models > 0)
        else {
            return false;
        };
        let (x, z) = (v.x, v.z);
        match crit {
            VehicleCritical::EngineDamaged => v.engine_damaged = true,
            VehicleCritical::EngineDestroyed => {
                v.engine_destroyed = true;
                v.engine_damaged = true;
                v.cur_speed = 0.0;
            }
            VehicleCritical::MainGunDestroyed => v.main_gun_destroyed = true,
            VehicleCritical::OpticsDamaged => v.optics_damaged = true,
            VehicleCritical::CrewShocked => {
                v.crew_shocked_ticks = crate::CREW_SHOCK_TICKS;
                v.cur_speed = 0.0;
            }
            VehicleCritical::Abandoned => return self.abandon_vehicle(squad_id),
        }
        self.push_ticker(x, z, crit.ticker_text(), TickerKind::Critical);
        true
    }

    /// The crew of `vehicle_id` bails out (retail `vehicle_abandon`): the hull stays where it
    /// is, takes no orders and does not fire until any infantry squad recrews it
    /// ([`crate::SimCommand::RecrewVehicle`]). Returns `false` when it is not a live,
    /// crewed vehicle.
    pub fn abandon_vehicle(&mut self, vehicle_id: SquadId) -> bool {
        let Some(v) = self
            .squads
            .get_mut(&vehicle_id)
            .filter(|v| v.role.is_vehicle() && v.models > 0 && !v.abandoned_vehicle)
        else {
            return false;
        };
        let (x, z) = (v.x, v.z);
        abandon_in_place(v);
        self.after_vehicle_abandoned(vehicle_id, x, z);
        true
    }

    /// Side effects of a fresh abandonment: passengers climb out, the kicker shows.
    pub(crate) fn after_vehicle_abandoned(&mut self, vehicle_id: SquadId, x: f32, z: f32) {
        self.m53_drop_bursts_of(vehicle_id);
        if self
            .squads
            .get(&vehicle_id)
            .is_some_and(|v| v.transport_occupant.is_some())
        {
            self.unload_transport(vehicle_id, false);
        }
        self.push_ticker(
            x,
            z,
            VehicleCritical::Abandoned.ticker_text(),
            TickerKind::Critical,
        );
    }

    /// Crew `crew_id` climbs into abandoned vehicle `vehicle_id`. A dedicated US crew (or any
    /// squad of [`RECREW_TRANSFER_MODELS`] soldiers or fewer) goes in whole; a larger squad
    /// hands over that many soldiers and keeps the rest. The hull changes hands to the
    /// crew's player (popcap moves with it) and takes orders and fires again; an engine
    /// destroyed by the abandonment stays destroyed until repaired to full health.
    ///
    /// A dedicated crew brings its veterancy, XP and kills; with any other squad the vehicle
    /// starts at rank 0 ([`crate::vehicles::crew_veterancy`]).
    pub(crate) fn board_recrew(&mut self, crew_id: SquadId, vehicle_id: SquadId) {
        let Some(c) = self.squads.get(&crew_id) else {
            return;
        };
        let (new_owner, new_team, crew_pop, models) = (c.owner, c.team, c.popcap, c.models);
        let dedicated = is_dedicated_vehicle_crew(c);
        let earned = if dedicated {
            CrewVeterancy::of(c)
        } else {
            CrewVeterancy::default()
        };
        if dedicated || models <= RECREW_TRANSFER_MODELS {
            // The crew climbs in: not a death (Milestone 35, [`SimWorld::last_recrewed_donor_ids`]).
            self.squads.remove(&crew_id);
            self.last_recrewed_donor_ids.push(crew_id);
            self.last_recrew_transfers.push(crate::combat::team_weapon_crews::RecrewTransfer {
                donor: crew_id,
                crew: vehicle_id,
                models,
                donor_consumed: true,
            });
            if let Some(p) = self.players.get_mut(new_owner as usize) {
                p.popcap_used = p.popcap_used.saturating_sub(crew_pop);
            }
        } else if let Some(c) = self.squads.get_mut(&crew_id) {
            for _ in 0..RECREW_TRANSFER_MODELS {
                let last = c.model_hps.len().saturating_sub(1);
                kill_model_at(c, last);
            }
            c.slot_weapon_models_seen = c.models;
            self.last_recrew_transfers.push(crate::combat::team_weapon_crews::RecrewTransfer {
                donor: crew_id,
                crew: vehicle_id,
                models: RECREW_TRANSFER_MODELS,
                donor_consumed: false,
            });
            let Some(c) = self.squads.get_mut(&crew_id) else {
                return;
            };
            c.order = OrderKind::None;
            c.waypoints.clear();
            c.target_pos = None;
        }
        let Some(v) = self.squads.get_mut(&vehicle_id) else {
            return;
        };
        let (old_owner, v_pop) = (v.owner, v.popcap);
        v.abandoned_vehicle = false;
        earned.give_to(v);
        v.ambulance_heal_active = is_ambulance(v);
        v.order = OrderKind::None;
        v.order_queue.clear();
        v.focus_target = None;
        v.focus_building = None;
        v.owner = new_owner;
        v.team = new_team;
        if old_owner != new_owner {
            if let Some(p) = self.players.get_mut(old_owner as usize) {
                p.popcap_used = p.popcap_used.saturating_sub(v_pop);
            }
            if let Some(p) = self.players.get_mut(new_owner as usize) {
                p.popcap_used = p.popcap_used.saturating_add(v_pop);
            }
            // The new side's squads stop shooting their own tank.
            for s in self.squads.values_mut() {
                if s.team == new_team && s.focus_target == Some(vehicle_id) {
                    s.focus_target = None;
                    if matches!(s.order, OrderKind::AttackSquad(t) if t == vehicle_id) {
                        s.order = OrderKind::None;
                    }
                }
            }
        }
    }
}

/// BUG-450: seconds a vehicle's optics stay damaged (blind / reduced sight).
pub const OPTICS_DAMAGED_SECS: f32 = 5.0;

impl SimWorld {
    /// BUG-450: count down every damaged optic and clear it after [`OPTICS_DAMAGED_SECS`].
    /// Whatever set it (an ability's Blind, a critical shot, a test) starts the clock.
    pub(crate) fn m79_step_optics(&mut self) {
        let m79 = &mut self.m79;
        for (id, sq) in self.squads.iter_mut() {
            if !sq.optics_damaged {
                m79.optics_secs.remove(id);
                continue;
            }
            let left = m79.optics_secs.entry(*id).or_insert(OPTICS_DAMAGED_SECS);
            *left -= SIM_DT;
            if *left <= 1e-4 {
                sq.optics_damaged = false;
                m79.optics_secs.remove(id);
            }
        }
        m79.optics_secs.retain(|id, _| self.squads.contains_key(id));
    }
}
