//! Milestone 79 lane A: JD's playtest fixes in the sim (BUG-444 to BUG-455).
//!
//! * **Water (BUG-444, BUG-445).** Shallow water (deeper than
//!   [`poz2_map::SHALLOW_WATER_MIN_DEPTH_M`]) is Negative (red) cover: `poz2-map` stamps it
//!   into the cover grid ([`poz2_map::ScenarioMap::stamp_shallow_water_negative_cover`]).
//!   Deep water (over [`poz2_map::DEEP_WATER_DEPTH_M`]) is closed in the nav grid for every
//!   agent, and [`SimWorld::m79_keep_out_of_deep_water`] puts back any squad a vault, a
//!   push-out or a separation shove left in it.
//! * **Retreat (BUG-446).** Retail `squad_retreat_ext` (Conscripts and Riflemen alike):
//!   `received_accuracy_modifier` x0.4, `received_suppression_squad_modifier` x0.0,
//!   `posture_speed_modifier` +2. No received damage, target size or blast modifier. The sim
//!   had the accuracy but still let suppression pile onto a retreating squad, which slowed
//!   it under fire into a pinned crawl and melted it.
//! * **AT guns (BUG-447).** Every AT gun squad (PaK 40, PaK 43, ZiS-3, 45 mm, M1 57 mm,
//!   6-pounder, 17-pounder, Raketenwerfer) authors
//!   `squad_combat_behaviour_ext/suppression/can_be_suppressed` false. A gun with its trails
//!   even partly down lifts them all the way before the carriage moves
//!   ([`begin_team_weapon_pack_up`], [`at_gun_holds_for_pack_up`]).
//! * **Snares (BUG-448).** Infantry AT snares never roll accuracy: thrown, they home on the
//!   hull and only the penetration roll decides; a deflected snare still lands its
//!   weapon's retail `deflection_damage_multiplier` ([`SNARE_DEFLECTION_DAMAGE`]) of its
//!   damage, and never snares the engine.
//! * **Casemates (BUG-449).** A turretless gun fires only once its barrel lies inside the
//!   retail `fire_cone_angle` (5°) of the target, and the barrel never leaves the hull's
//!   `tracking/normal` arc.
//! * **Optics (BUG-450).** Optics Damaged lasts [`OPTICS_DAMAGED_SECS`] and comes only from
//!   special hits (Target Weak Point, Blind, critical shots); routine penetrations no longer
//!   roll it.
//! * **Vehicles and team weapons (BUG-451).** A vehicle's route bends round every stationary
//!   friendly team weapon (and, for a vehicle that cannot crush them, every enemy one) with
//!   the same turning detours it takes round buildings; a deployed gun is never shoved aside
//!   by a vehicle's separation.
//! * **Wire (BUG-452).** No vault lands in standing barbed wire; a squad already in wire
//!   may vault or walk out.
//! * **AI (BUG-454).** Wehrmacht openings field a Panzer IV or an Ostwind as their first
//!   armor, not a StuG III G; US Forces tech to the Motor Pool before their side research;
//!   an HMG that meets enemies on the march sets up where it stands, facing them; mortars,
//!   leIGs, pack howitzers and rocket artillery hold [`crate::ai::INDIRECT_STANDOFF_M`]
//!   behind the point they cover and never closer than [`crate::ai::INDIRECT_MIN_ENEMY_GAP_M`]
//!   to a seen enemy; ambulances do not fight like tanks (since Milestone 85 they stand at
//!   home, where the squads come to be healed: BUG-538).
//! * **US Forces base (BUG-455).** The 17 m sandbag ring round a US Forces HQ (13 of 14
//!   slots, open toward the map centre, as the renderer draws it) is Heavy (green) cover,
//!   and three .50 cal pillboxes stand inside the ring on top of the map's base defenses
//!   ([`USF_INNER_PILLBOX_SITES`]).
//! * **Infantry micro-movement (BUG-453).** An idle squad's formation is solved once and
//!   kept in world space while its centre drifts less than [`SEAT_HYSTERESIS_M`] (separation
//!   nudges, push-outs), so soldiers stop re-projecting onto new slots every tick; idle
//!   infantry separate only past a [`SEPARATION_DEADZONE_M`] overlap; a shuffle shorter than
//!   [`TINY_MOVE_FACING_M`] does not swing the squad's facing.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{FieldDefenseKind, SIM_DT, SimWorld, Squad, SquadId, SquadRole};

/// BUG-446: retail `squad_retreat_ext` `received_suppression_squad_modifier` (x0.0).
pub const RETREAT_RECEIVED_SUPPRESSION_MULT: f32 = 0.0;

/// BUG-450: seconds a vehicle's optics stay damaged (blind / reduced sight).
pub const OPTICS_DAMAGED_SECS: f32 = 5.0;

/// BUG-448: retail `weapon_bag/deflection/deflection_damage_multiplier` of every infantry
/// AT snare weapon (`has_deflection_damage` true on all of them): the share of its damage a
/// deflected snare still lands. Read from `AttribArchive.sga` 4.0.24336.0.
pub const SNARE_DEFLECTION_DAMAGE: &[(&str, f32)] = &[
    ("conscript_rpg_40_anti_tank_grenade_assault_mp", 0.8),
    ("grenadier_kar_98k_antitank_rifle_grenade_mp", 0.0),
    ("heat_grenade", 0.8),
    ("panzerfaust_atw_mp", 0.45),
    ("panzerfusilier_at_rifle_grenade", 0.8),
    ("rifleman_at_rifle_grenade", 0.8),
    ("rpg_43_anti_tank_grenade_mp", 0.8),
    ("volksgrenadier_panzerfaust_atw_mp", 0.8),
];

/// BUG-448: share of its damage a deflected snare from `weapon` lands; `0` when unknown.
pub fn snare_deflection_damage_mult(weapon: &str) -> f32 {
    SNARE_DEFLECTION_DAMAGE
        .iter()
        .find(|(w, _)| *w == weapon)
        .map_or(0.0, |&(_, m)| m)
}

/// BUG-449: retail `weapon_bag/fire_cone_angle` (deg) of every casemate main gun.
pub const CASEMATE_FIRE_CONE_DEG: f32 = 5.0;

/// BUG-451: footprint radius (m) of a stationary team weapon a vehicle routes round.
pub const TEAM_WEAPON_VEHICLE_DISC_M: f32 = 1.6;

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

/// BUG-455: slots of the US Forces base ring (the renderer's `USF_BASE_WALL_SLOTS`); slot 0,
/// facing the map centre, is the gate.
pub const USF_BASE_RING_SLOTS: usize = 14;
/// BUG-455: half the ring wall's depth (m) the cover stamp covers either side of the radius.
pub const USF_BASE_RING_HALF_DEPTH_M: f32 = 1.0;
/// BUG-455: pillbox sites `(side, forward)` from the HQ in its frame (forward looks out of
/// the base), tried in order until three fit clear of the HQ and the module pads.
///
/// BUG-522 (M85): in the ring, not in the yard. Retail `aefbasestamp.stamp` stands two nests
/// in its left and right gates, at `(-14.4, -3.8)` and `(14.7, 3.8)`, looking out; the third,
/// JD's, guards the front gate beside the Captain's post. The rest are for bases with no
/// ground there.
pub const USF_INNER_PILLBOX_SITES: &[(f32, f32)] = &[
    (-14.41, -3.76),
    (14.52, 3.33),
    (5.62, 13.9),
    (-5.62, 13.9),
    (14.7, -2.5),
    (-14.7, 1.0),
    (0.6, -14.9),
    (9.2, 11.8),
    (-13.4, -6.6),
    (0.0, 12.2),
];
/// BUG-455: pillboxes inside the US Forces ring.
pub const USF_INNER_PILLBOXES: usize = 3;

/// BUG-455: `(side, forward)` lies on the ring wall (not in its gate).
pub fn on_usf_base_ring(side: f32, forward: f32) -> bool {
    let r = (side * side + forward * forward).sqrt();
    if (r - crate::m68::USF_BASE_RING_RADIUS_M).abs() > USF_BASE_RING_HALF_DEPTH_M {
        return false;
    }
    // Slot k spans k ± half a slot round from the forward axis; slot 0 is the gate.
    let theta = side.atan2(forward);
    let slot = std::f32::consts::TAU / USF_BASE_RING_SLOTS as f32;
    theta.abs() > slot * 0.5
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

/// BUG-454: a medical vehicle squad (the WC54 ambulance) the AI keeps behind the front.
pub fn is_ambulance(retail_squad: &str) -> bool {
    retail_squad.contains("ambulance")
}

/// BUG-453: a route this short (m) is a shuffle, not a walk.
pub fn is_tiny_nudge(route_left_m: f32) -> bool {
    route_left_m < TINY_MOVE_FACING_M
}

/// BUG-451: a team weapon standing still (set up, or idle with nowhere to go).
pub fn team_weapon_is_stationary(sq: &Squad) -> bool {
    sq.role.is_team_weapon()
        && sq.models > 0
        && sq.target_pos.is_none()
        && sq.waypoints.is_empty()
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
        && (sq.setup_progress > 0.0 || sq.cur_speed < 0.1)
}

/// BUG-447: a squad retail never suppresses: vehicles (`can_be_suppressed` false on every
/// vehicle squad) and every AT gun crew.
pub fn immune_to_suppression(sq: &Squad) -> bool {
    sq.role.is_vehicle() || sq.role == SquadRole::AtGun
}

/// BUG-446/447: multiplier on suppression `sq` receives from its retreat and its kind.
pub fn received_suppression_state_mult(sq: &Squad) -> f32 {
    if immune_to_suppression(sq) {
        0.0
    } else if sq.retreating {
        RETREAT_RECEIVED_SUPPRESSION_MULT
    } else {
        1.0
    }
}

/// BUG-447: start a team weapon's pack-up before it moves. A gun with its trails (or
/// tripod) even partly down lifts them for the retail teardown time scaled by how far down
/// they are; one already packing up keeps its timer. Always leaves `setup_progress` at 0.
pub fn begin_team_weapon_pack_up(sq: &mut Squad) {
    if !sq.role.is_team_weapon() {
        return;
    }
    if sq.packup_timer_secs <= 0.0 && sq.setup_progress > 0.0 {
        let teardown = crate::m35::team_weapon_teardown_secs(sq);
        let share = if sq.setup_progress >= 0.99 {
            1.0
        } else if sq.role == SquadRole::AtGun {
            sq.setup_progress
        } else {
            // A tripod half down is no worse than a moving crew: only towed guns brace.
            0.0
        };
        if share > 0.0 && teardown > 0.0 {
            sq.packup_timer_secs = (teardown * share).max(SIM_DT);
        }
    }
    sq.setup_progress = 0.0;
}

/// BUG-447: an AT gun with somewhere to go but its trails still (partly) down starts lifting
/// them now and holds this tick. `true` while it must not translate.
pub fn at_gun_holds_for_pack_up(sq: &mut Squad) -> bool {
    if sq.role != SquadRole::AtGun {
        return false;
    }
    let wants_to_move = sq.target_pos.is_some() || !sq.waypoints.is_empty();
    if wants_to_move && sq.setup_progress > 0.0 && sq.packup_timer_secs <= 0.0 {
        begin_team_weapon_pack_up(sq);
    }
    sq.packup_timer_secs > 0.0
}

/// BUG-449: half the fire cone (rad) inside which a casemate gun may fire.
pub fn casemate_fire_cone_rad() -> f32 {
    CASEMATE_FIRE_CONE_DEG.to_radians()
}

impl SimWorld {
    /// BUG-451: discs `(x, z, r)` of the stationary team weapons a vehicle of `team` routes
    /// round: friendly ones always, enemy ones unless it is a crusher that runs them over.
    pub(crate) fn m79_team_weapon_discs(
        &self,
        team: crate::TeamId,
        crusher: bool,
    ) -> Vec<(f32, f32, f32)> {
        self.squads
            .values()
            .filter(|s| team_weapon_is_stationary(s) && (s.team == team || !crusher))
            .map(|s| (s.x, s.z, TEAM_WEAPON_VEHICLE_DISC_M))
            .collect()
    }

    /// BUG-451: bend every moving vehicle's route round the stationary team weapons in its
    /// way, with the same turning detours it takes round a building.
    pub(crate) fn m79_route_vehicles_around_team_weapons(&mut self) {
        let (pw, ph) = (self.playable_width, self.playable_height);
        let movers: Vec<(SquadId, crate::TeamId, bool)> = self
            .squads
            .values()
            .filter(|s| {
                s.role.is_vehicle()
                    && s.models > 0
                    && s.target_pos.is_some()
                    && s.garrisoned_in.is_none()
                    && s.boarded_in.is_none()
            })
            .map(|s| (s.id, s.team, s.can_crush_infantry()))
            .collect();
        if movers.is_empty() {
            return;
        }
        let solid = self.m85_solid();
        for (id, team, crusher) in movers {
            let discs = self.m79_team_weapon_discs(team, crusher);
            if discs.is_empty() {
                continue;
            }
            if let Some(sq) = self.squads.get_mut(&id) {
                // The goal itself on a gun (a tow, a crew order) is left alone.
                let goal = sq.waypoints.last().copied().or(sq.target_pos);
                let discs: Vec<(f32, f32, f32)> = discs
                    .into_iter()
                    .filter(|&(cx, cz, r)| {
                        goal.is_none_or(|g| crate::dist_sq(g.0, g.1, cx, cz) > (r + 3.0).powi(2))
                    })
                    .collect();
                // Milestone 85 (BUG-594): where there is room. A light tank on Crossing in the
                // Woods was led round two machine guns into the hedge beside them, for 74 s.
                crate::m85_drive::route_round(sq, &self.nav, &discs, &solid, (pw, ph), false);
            }
        }
    }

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
            ^ ((self.craters.len() as u64) << 32)
            ^ (ruins << 48)
    }

    /// BUG-453: forget the seats of squads that moved off, died or left the field.
    pub(crate) fn m79_prune_seats(&mut self) {
        let squads = &self.squads;
        self.m79.seats.retain(|id, _| {
            squads
                .get(id)
                .is_some_and(|s| s.target_pos.is_none() && s.models > 0)
        });
    }

    /// BUG-455: lay a US Forces player's base ring cover and its three inner pillboxes.
    /// No-op for every other army or a player with no HQ.
    pub(crate) fn m79_lay_usf_base(&mut self, pid: crate::PlayerId) {
        let Some((hx, hz, team, faction)) = self
            .players
            .get(pid as usize)
            .map(|p| (p.hq_x, p.hq_z, p.team, p.faction))
        else {
            return;
        };
        if faction != crate::Faction::UsForces {
            return;
        }
        let Some(hq_yaw) = self
            .buildings
            .iter()
            .find(|b| b.owner == pid && b.kind == crate::BuildingKind::Hq)
            .map(|b| b.yaw)
        else {
            return;
        };
        let (fx, fz) = (hq_yaw.sin(), hq_yaw.cos());
        let (rx, rz) = (fz, -fx);
        // 1. The ring is Heavy cover where it stands: every cover cell the wall passes
        //    through, sampled along the arc and across its depth.
        let (pw, ph) = (self.playable_width, self.playable_height);
        let (gw, gh) = (self.map.cover.width, self.map.cover.height);
        if gw > 0 && gh > 0 && self.map.cover.cells.len() >= gw * gh {
            let r = crate::m68::USF_BASE_RING_RADIUS_M;
            let cells: std::collections::BTreeSet<usize> = (0..720)
                .flat_map(|k| {
                    let theta = k as f32 * std::f32::consts::TAU / 720.0;
                    [-1.0f32, -0.5, 0.0, 0.5, 1.0].map(move |d| {
                        let rr = r + d * USF_BASE_RING_HALF_DEPTH_M * 0.95;
                        (rr * theta.sin(), rr * theta.cos())
                    })
                })
                .filter(|&(side, fwd)| on_usf_base_ring(side, fwd))
                .filter_map(|(side, fwd)| {
                    let (x, z) = (hx + rx * side + fx * fwd, hz + rz * side + fz * fwd);
                    self.map.cover.cell_index_at_world(x, z, pw, ph)
                })
                .collect();
            let map = std::sync::Arc::make_mut(&mut self.map);
            for i in cells {
                map.cover.cells[i] = poz2_map::COVER_CELL_HEAVY;
            }
        }
        // 2. Three .50 cal pillboxes in the ring, clear of the pads (the posts on them stand
        //    from the start).
        let r = crate::building_obstacle_radius(crate::BuildingKind::BaseBunker);
        let mut taken: Vec<(f32, f32, f32)> = self
            .base_modules
            .iter()
            .filter(|m| m.kind.faction() == faction)
            .map(|m| (m.x, m.z, crate::m68::usf_module_radius(m.kind)))
            .collect();
        let mut sites: Vec<(f32, f32, f32)> = Vec::new();
        for &(side, fwd) in USF_INNER_PILLBOX_SITES {
            if sites.len() >= USF_INNER_PILLBOXES {
                break;
            }
            let (x, z) = (hx + rx * side + fx * fwd, hz + rz * side + fz * fwd);
            if !self.usf_pad_clear(x, z, crate::BuildingKind::BaseBunker, r, &taken, None) {
                continue;
            }
            // Facing out of the base, over the ring.
            let yaw = (x - hx).atan2(z - hz);
            taken.push((x, z, r));
            sites.push((x, z, yaw));
        }
        let hp = crate::BaseDefenseKind::for_faction(faction).max_hp();
        for (x, z, yaw) in sites {
            let id = self.next_building_id;
            self.next_building_id += 1;
            self.buildings.push(crate::PlacedBuilding {
                id,
                owner: pid,
                team,
                kind: crate::BuildingKind::BaseBunker,
                x,
                z,
                yaw,
                hp,
                max_hp: hp,
                fire_cooldown: 0.0,
                build_progress: 1.0,
                build_time_secs: 0.0,
                rally_point: None,
                production_queue: Vec::new(),
            });
            self.nav.set_obstacle_disc(x, z, r, true);
        }
    }

    /// BUG-455: `b` is one of the pillboxes inside a US Forces base ring (not a map base
    /// defense).
    pub fn m79_is_usf_inner_pillbox(&self, b: &crate::PlacedBuilding) -> bool {
        b.kind == crate::BuildingKind::BaseBunker
            && self.players.get(b.owner as usize).is_some_and(|p| {
                p.faction == crate::Faction::UsForces
                    && crate::dist_sq(p.hq_x, p.hq_z, b.x, b.z)
                        < crate::m68::USF_BASE_RING_RADIUS_M.powi(2)
            })
    }

    /// BUG-452: `(x, z)` stands in a finished, standing barbed-wire line.
    pub fn m79_in_barbed_wire(&self, x: f32, z: f32) -> bool {
        self.field_defenses.iter().any(|d| {
            d.kind == FieldDefenseKind::BarbedWire
                && !d.destroyed
                && d.build_progress >= 0.999
                && crate::m66::wire_denies_cover(d.x, d.z, d.yaw, x, z)
        })
    }

    /// BUG-452: a vault from `from` to `to` would land in barbed wire the squad is not
    /// already standing in. Vaulting out of wire (or along inside it) stays allowed.
    pub fn m79_vault_lands_in_wire(&self, from: (f32, f32), to: (f32, f32)) -> bool {
        self.m79_in_barbed_wire(to.0, to.1) && !self.m79_in_barbed_wire(from.0, from.1)
    }

    /// Milestone 79 per-tick upkeep, after movement.
    pub(crate) fn m79_step(&mut self) {
        self.m79_step_optics();
        self.m79_clear_immune_suppression();
        self.m79_keep_out_of_deep_water();
    }

    /// BUG-450: count down every damaged optic and clear it after [`OPTICS_DAMAGED_SECS`].
    /// Whatever set it (an ability's Blind, a critical shot, a test) starts the clock.
    fn m79_step_optics(&mut self) {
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

    /// BUG-447: suppression set straight onto an immune squad (an ability, a legacy path)
    /// never sticks.
    fn m79_clear_immune_suppression(&mut self) {
        for sq in self.squads.values_mut() {
            if sq.role == SquadRole::AtGun && sq.suppression > 0.0 {
                sq.suppression = 0.0;
                sq.refresh_suppression_status();
            }
        }
    }

    /// BUG-445: no squad ends a tick in deep water. One that a vault, a push-out or a
    /// shove left there goes back to the last spot it stood dry, and stops.
    pub(crate) fn m79_keep_out_of_deep_water(&mut self) {
        if self.map.is_winter_climate() || self.map.water_mask().is_dry() {
            return;
        }
        let ids: Vec<SquadId> = self.squads.keys().copied().collect();
        for id in ids {
            let Some(sq) = self.squads.get(&id) else {
                continue;
            };
            if sq.models == 0 || sq.garrisoned_in.is_some() || sq.boarded_in.is_some() {
                continue;
            }
            let (x, z) = (sq.x, sq.z);
            // A bridge deck re-opens the nav cell over the water: only a closed cell counts.
            let deep = self.nav.is_blocked_world(x, z) && self.map.is_deep_water(x, z);
            if !deep {
                self.m79.last_dry.insert(id, (x, z));
                continue;
            }
            let back = self.m79.last_dry.get(&id).copied().or_else(|| {
                self.nav
                    .plan_start_world(x, z, crate::pathing::NavAgent::Infantry)
            });
            let Some((bx, bz)) = back else {
                continue;
            };
            // Soldiers stand at offsets from the centre, so they come back with it.
            if let Some(sq) = self.squads.get_mut(&id) {
                sq.x = bx;
                sq.z = bz;
                sq.cur_speed = 0.0;
            }
        }
        let alive: Vec<SquadId> = self.m79.last_dry.keys().copied().collect();
        for id in alive {
            if !self.squads.contains_key(&id) {
                self.m79.last_dry.remove(&id);
            }
        }
    }
}
