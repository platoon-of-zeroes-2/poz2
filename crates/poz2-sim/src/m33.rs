//! Milestone 33 lane A: retail vehicle criticals with repair-to-clear, abandoned vehicles
//! any infantry can recrew, true directional cover (flanking a sandbag or wall negates it)
//! and the per-model formation cover preview the HUD draws while right-click-dragging.
//!
//! Retail numbers come from `AttribArchive.sga` 4.0.24336.0:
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

use serde::{Deserialize, Serialize};

use crate::protocol::{self, FieldDefenseKind};
use crate::{
    CoverLevel, OrderKind, SimWorld, Squad, SquadId, TickerKind, US_MEDIC_SQUAD,
    US_VEHICLE_CREW_SQUAD, cover_from_u8, cover_max, dist_sq, is_ambulance, kill_model_at,
    wrap_angle,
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

/// Linear cover stops protecting once the shooter is more than 75 degrees off the wall's
/// normal (`cos 75deg`).
pub const LINEAR_COVER_FLANK_COS: f32 = 0.258_819;
/// Lopsided area cover (one side open) protects only toward shooters past this dot.
pub const AREA_COVER_DIRECTION_DOT: f32 = 0.2;
/// A soldier counts as behind a sandbag line within this distance of its centre line (m):
/// the heavy-cover disc the finished bags stamp into the cover grid (2.8 m) plus a margin.
const SANDBAG_COVER_BAND_M: f32 = 3.0;
/// A soldier counts as behind a map wall, fence or hedge within this distance of its face (m).
const MAP_LINEAR_COVER_BAND_M: f32 = 1.6;
/// Extra reach past either end of a linear cover object (m).
const LINEAR_COVER_END_PAD_M: f32 = 0.6;
/// The shot line may pass this far past the end of a wall and still be stopped by it (m).
const LINEAR_COVER_RAY_PAD_M: f32 = 1.5;
/// Slit trenches and tank traps shelter from every side inside their stamped disc (m).
const AREA_DEFENSE_RADIUS_M: f32 = 2.8;
/// Linear cover objects farther than this from the squad centre are skipped (m).
const COVER_SCAN_RADIUS_M: f32 = 16.0;
/// Ring radius sampled to tell area cover (all round) from a wall edge (one side) (m).
const AREA_PROBE_RADIUS_M: f32 = 1.6;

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
pub(crate) fn abandon_in_place(sq: &mut Squad) {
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

/// A linear cover source near a defender: a sandbag line or a map wall, fence or hedge.
struct LinearCover {
    x: f32,
    z: f32,
    tx: f32,
    tz: f32,
    nx: f32,
    nz: f32,
    half_len: f32,
    band: f32,
    level: CoverLevel,
}

impl LinearCover {
    /// `None` when `(px, pz)` is not behind this cover; else whether it shelters that
    /// soldier from a shooter at `(ax, az)`.
    fn shelters(&self, px: f32, pz: f32, ax: f32, az: f32) -> Option<bool> {
        let (ox, oz) = (px - self.x, pz - self.z);
        let along = ox * self.tx + oz * self.tz;
        let side = ox * self.nx + oz * self.nz;
        if along.abs() > self.half_len + LINEAR_COVER_END_PAD_M || side.abs() > self.band {
            return None;
        }
        let a_side = (ax - self.x) * self.nx + (az - self.z) * self.nz;
        // Which way the wall lies from the soldier; standing in the line, it faces the shooter.
        let s = if side.abs() < 0.05 {
            -a_side.signum()
        } else {
            side.signum()
        };
        let (wx, wz) = (-s * self.nx, -s * self.nz);
        let (dx, dz) = (ax - px, az - pz);
        let len = (dx * dx + dz * dz).sqrt();
        if len < 1e-3 {
            return Some(false);
        }
        let dot = (dx * wx + dz * wz) / len;
        if dot < LINEAR_COVER_FLANK_COS {
            return Some(false);
        }
        // The shot line must cross the wall's line beside the wall itself, not past its end.
        let denom = side - a_side;
        if denom.abs() < 1e-4 {
            return Some(false);
        }
        let t = side / denom;
        let a_along = (ax - self.x) * self.tx + (az - self.z) * self.tz;
        let cross = along + t * (a_along - along);
        Some(cross.abs() <= self.half_len + LINEAR_COVER_RAY_PAD_M)
    }
}

impl SimWorld {
    /// Cover `defender` really has against a shooter at `(attacker_x, attacker_z)`, plus the
    /// Negative (open road) flag.
    ///
    /// - Craters, slit trenches, tank traps and broad area cover shelter from all 360 deg.
    /// - Linear cover (finished sandbags, map walls, fences, hedges) shelters a soldier only
    ///   while it sits between him and the shooter: a shooter more than 75 deg off the
    ///   wall's normal, past its end, or on the soldier's own side meets
    ///   [`CoverLevel::Open`].
    /// - Grid cover with one open side (a wall edge with no cover object) protects toward
    ///   shooters on its covered side (`dot > 0.2`); grid cover all round is area cover.
    ///
    /// The best soldier decides, as for [`Squad::cover`]. Garrisoned and boarded squads keep
    /// their own cover; vehicles and retreating squads have none. Where no cover source lies
    /// under any soldier (a snap just outside a cover cell) it falls back to `defender.cover`
    /// with the old +-88 deg `cover_facing` check.
    pub fn effective_cover_against(
        &self,
        defender: &Squad,
        attacker_x: f32,
        attacker_z: f32,
    ) -> (CoverLevel, bool) {
        if defender.garrisoned_in.is_some() || defender.boarded_in.is_some() {
            return (defender.cover, defender.negative_cover);
        }
        // A squad seated in a US Forces fighting position has its Heavy cover all round
        // (`obj_cover_ext` `tp_garrison_cover`, Milestone 42).
        if self.in_fighting_position(defender.id) {
            return (CoverLevel::Heavy, false);
        }
        if defender.role.is_vehicle() || defender.retreating || defender.models == 0 {
            return (CoverLevel::Open, false);
        }
        let (pw, ph) = (self.playable_width, self.playable_height);
        let mut linear: Vec<LinearCover> = Vec::new();
        let mut area_defenses: Vec<(f32, f32)> = Vec::new();
        let scan2 = COVER_SCAN_RADIUS_M * COVER_SCAN_RADIUS_M;
        for d in &self.field_defenses {
            if d.destroyed || d.build_progress < 0.999 {
                continue;
            }
            if dist_sq(d.x, d.z, defender.x, defender.z) > scan2 {
                continue;
            }
            match d.kind {
                FieldDefenseKind::Sandbags => {
                    let (tx, tz) = protocol::defense_axis(d.yaw);
                    let (nx, nz) = protocol::defense_normal(d.yaw);
                    linear.push(LinearCover {
                        x: d.x,
                        z: d.z,
                        tx,
                        tz,
                        nx,
                        nz,
                        half_len: self.sandbag_half_len(d.id),
                        band: SANDBAG_COVER_BAND_M,
                        level: CoverLevel::Heavy,
                    });
                }
                FieldDefenseKind::SlitTrench | FieldDefenseKind::TankTrap => {
                    area_defenses.push((d.x, d.z));
                }
                _ => {}
            }
        }
        for o in &self.map.cover.objects {
            let reach = COVER_SCAN_RADIUS_M + o.half_len;
            if dist_sq(o.x, o.z, defender.x, defender.z) > reach * reach || o.level == 0 {
                continue;
            }
            linear.push(LinearCover {
                x: o.x,
                z: o.z,
                tx: o.tangent_x,
                tz: o.tangent_z,
                nx: o.normal_x,
                nz: o.normal_z,
                half_len: o.half_len,
                band: o.half_depth + MAP_LINEAR_COVER_BAND_M,
                level: cover_from_u8(o.level),
            });
        }

        let n = defender.models as usize;
        let mut positions: Vec<(f32, f32)> = defender
            .slot_offsets
            .iter()
            .take(n)
            .map(|&(ox, oz)| (defender.x + ox, defender.z + oz))
            .collect();
        if positions.is_empty() {
            positions.push((defender.x, defender.z));
        }

        let grid_level = |x: f32, z: f32| self.map.cover.cover_at_world(x, z, pw, ph);
        let mut found = false;
        let mut best = CoverLevel::Open;
        for &(px, pz) in &positions {
            // Omnidirectional: craters, slit trenches, tank traps.
            for c in &self.craters {
                if dist_sq(px, pz, c.x, c.z) <= c.radius * c.radius {
                    found = true;
                    let lvl = if c.heavy_cover {
                        CoverLevel::Heavy
                    } else {
                        CoverLevel::Light
                    };
                    best = cover_max(best, lvl);
                }
            }
            if area_defenses.iter().any(|&(x, z)| {
                dist_sq(px, pz, x, z) <= AREA_DEFENSE_RADIUS_M * AREA_DEFENSE_RADIUS_M
            }) {
                found = true;
                best = CoverLevel::Heavy;
            }
            // Directional: a tank wreck's hull between the shooter and the soldier
            // (Milestone 44).
            if let Some(shelters) = self.m44_wreck_shelter(px, pz, attacker_x, attacker_z) {
                found = true;
                if shelters {
                    best = cover_max(best, CoverLevel::Heavy);
                }
                continue;
            }
            // Directional: sandbags, walls, fences, hedges.
            let mut on_linear = false;
            for l in &linear {
                if let Some(shelters) = l.shelters(px, pz, attacker_x, attacker_z) {
                    found = true;
                    on_linear = true;
                    if shelters {
                        best = cover_max(best, l.level);
                    }
                }
            }
            if on_linear {
                continue;
            }
            // Grid cover with no cover object: area cover, unless one side is open.
            let g = grid_level(px, pz);
            if g == 0 || g > 2 {
                continue;
            }
            found = true;
            let lvl = cover_from_u8(g);
            let (mut sx, mut sz, mut covered) = (0.0f32, 0.0f32, 0u32);
            for k in 0..8 {
                let ang = k as f32 * std::f32::consts::FRAC_PI_4;
                let (dx, dz) = (ang.sin(), ang.cos());
                let q = grid_level(px + dx * AREA_PROBE_RADIUS_M, pz + dz * AREA_PROBE_RADIUS_M);
                if q == 1 || q == 2 {
                    sx += dx;
                    sz += dz;
                    covered += 1;
                }
            }
            let mag = (sx * sx + sz * sz).sqrt();
            if covered >= 7 || mag < 1.2 {
                best = cover_max(best, lvl);
            } else {
                let (dx, dz) = (attacker_x - px, attacker_z - pz);
                let len = (dx * dx + dz * dz).sqrt().max(1e-3);
                if (sx * dx + sz * dz) / (mag * len) > AREA_COVER_DIRECTION_DOT {
                    best = cover_max(best, lvl);
                }
            }
        }

        if !found {
            let protects = match defender.cover_facing {
                Some(face) => {
                    let incoming = (attacker_x - defender.x).atan2(attacker_z - defender.z);
                    wrap_angle(incoming - face).abs() <= 1.54
                }
                None => true,
            };
            let level = if protects {
                defender.cover
            } else {
                CoverLevel::Open
            };
            return (level, level == CoverLevel::Open && defender.negative_cover);
        }
        let negative = best == CoverLevel::Open
            && (defender.negative_cover
                || positions.iter().any(|&(x, z)| self.negative_cover_at(x, z)));
        (best, negative)
    }

    /// Per-model destinations a [`crate::SimCommand::Move`] of `squad_id` to
    /// `(dest_x, dest_z)` would give, from the same cover-hugging / open-ground formation
    /// solve the order runs: `(x, z, cover level, on negative road cover)` for each living
    /// soldier. The HUD paints them green (Heavy), yellow (Light), white (Open) or red
    /// (Open on a road) while the player right-click-drags. `facing_yaw` is a dragged
    /// facing; `None` faces along the path as the order does. Vehicles get one point.
    pub fn preview_formation_cover_slots(
        &self,
        squad_id: SquadId,
        dest_x: f32,
        dest_z: f32,
        facing_yaw: Option<f32>,
    ) -> Vec<(f32, f32, CoverLevel, bool)> {
        let Some(sq) = self.squads.get(&squad_id).filter(|s| s.models > 0) else {
            return Vec::new();
        };
        // The same clamp the command gate applies to a Move.
        let hw = (self.playable_width * 0.5 - crate::m21::COMMAND_CLAMP_INSET_M).max(0.0);
        let hh = (self.playable_height * 0.5 - crate::m21::COMMAND_CLAMP_INSET_M).max(0.0);
        let x = if dest_x.is_finite() {
            dest_x.clamp(-hw, hw)
        } else {
            dest_x
        };
        let z = if dest_z.is_finite() {
            dest_z.clamp(-hh, hh)
        } else {
            dest_z
        };
        if sq.role.is_vehicle() {
            return vec![(x, z, CoverLevel::Open, false)];
        }
        let yaw = facing_yaw.unwrap_or_else(|| {
            let (dx, dz) = (x - sq.x, z - sq.z);
            if dx * dx + dz * dz > 0.1 {
                dx.atan2(dz)
            } else {
                sq.facing_yaw
            }
        });
        self.preview_formation(x, z, yaw, facing_yaw.is_some(), sq.max_models as usize)
            .into_iter()
            .take(sq.models as usize)
            .map(|s| {
                let level = cover_from_u8(s.level);
                let negative = level == CoverLevel::Open && self.negative_cover_at(s.x, s.z);
                (s.x, s.z, level, negative)
            })
            .collect()
    }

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
    pub(crate) fn board_recrew(&mut self, crew_id: SquadId, vehicle_id: SquadId) {
        let Some(c) = self.squads.get(&crew_id) else {
            return;
        };
        let (new_owner, new_team, crew_pop, models) = (c.owner, c.team, c.popcap, c.models);
        if is_dedicated_vehicle_crew(c) || models <= RECREW_TRANSFER_MODELS {
            // The crew climbs in: not a death (Milestone 35, [`SimWorld::last_recrewed_donor_ids`]).
            self.squads.remove(&crew_id);
            self.last_recrewed_donor_ids.push(crew_id);
            self.last_recrew_transfers.push(crate::m35::RecrewTransfer {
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
            self.last_recrew_transfers.push(crate::m35::RecrewTransfer {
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
