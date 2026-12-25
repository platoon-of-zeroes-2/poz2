//! Milestone 35 lane A: JD's playtest fixes in the simulation.
//!
//! - Static vision sources (owned points, base buildings, caches and emplacements, aircraft
//!   and burning tripwire flares) count in [`SimWorld::is_point_visible_to_team`] exactly as
//!   they lift the renderer's fog, so an enemy standing in revealed fog is always shown.
//! - Team-weapon crewmen who do not serve the gun fire their own rifles and pistols all
//!   round ([`SimWorld::fire_crew_sidearms`]).
//! - A team weapon picked up off the ground packs up and deploys before it fires, and the
//!   soldiers who crew it keep their health; donor squads that walk over whole are reported
//!   in [`SimWorld::last_recrewed_donor_ids`], never as deaths.
//! - Slot weapons (LMGs, AT rifles) drop when their carrier dies (retail `slot_item`
//!   `drop_rate`), and the single-weapon replacement upgrades show only then
//!   ([`SimWorld::kit_upgrade_hidden`]).
//! - Suppressed and pinned soldiers are harder to hit ([`target_suppression_mods`]).
//!
//! Retail numbers are read from `AttribArchive.sga` 4.0.24336.0; each constant names its
//! source.

use serde::{Deserialize, Serialize};

use crate::protocol::{Faction, FieldDefenseKind, SuppressionState};
use crate::squad_kits::{RetailSquadKit, RetailSquadUpgradeSpec};
use crate::stats::{self, WeaponStats};
use crate::{
    BuildingKind, DamageSource, PlayerId, SIM_DT, ShotEvent, SimWorld, Squad, SquadId, TeamId,
    det_roll, dist_sq,
};

// ---------------------------------------------------------------------------------------
// 13. Vision parity
// ---------------------------------------------------------------------------------------

/// Sight around a player's headquarters (m): retail `sight_ext/sight_package/outer_radius`
/// of every army's HQ (`german_hq_mp`, `hq_mp`, `west_german_hq_mp`, `rifle_command_mp`,
/// `british_hq_truck_mp`): 35.
pub const HQ_VISION_M: f32 = 35.0;
/// Sight around any other base building (m): retail 35 (`barracks_mp`, `tank_depot_mp`,
/// `armor_command_mp`, ...).
pub const BUILDING_VISION_M: f32 = 35.0;
/// Sight around a territory point the team owns (m): retail `territory_point_command`,
/// `territory_fuel_point_mp` and `victory_point` 5.
pub const POINT_VISION_M: f32 = 5.0;
/// Sight around a finished munitions or fuel cache (m): retail `fuel_post_german_mp`,
/// `observation_post_*_mp` 10.
pub const CACHE_VISION_M: f32 = 10.0;
/// Sight around a finished weapon emplacement or bunker (m): retail `bunker_mp`,
/// `brit_17_pounder_pit_mp`, `brit_bofors_40mm_autocannon_mp`, `pak43_88mm_at_gun_mp` 35.
pub const EMPLACEMENT_VISION_M: f32 = 35.0;
/// Sight around a machine-gun nest (m): retail `machine_gun_nest_mp` 45.
pub const MG_NEST_VISION_M: f32 = 45.0;
/// Sight around the British 3-inch mortar emplacement (m): retail
/// `brit_3_inch_mortar_emplacement` 10 (it fires on what others spot).
pub const MORTAR_EMPLACEMENT_VISION_M: f32 = 10.0;

/// Sight radius (m) a finished field defense of `kind` gives its team, if any (a bunker's
/// upgrade adds to it: [`crate::m69::defense_vision_m`]).
pub fn field_defense_vision_m(kind: FieldDefenseKind) -> Option<f32> {
    match kind {
        FieldDefenseKind::FuelCache | FieldDefenseKind::MunitionsCache => Some(CACHE_VISION_M),
        FieldDefenseKind::MortarPit => Some(MORTAR_EMPLACEMENT_VISION_M),
        k if k.is_weapon_emplacement() => Some(EMPLACEMENT_VISION_M),
        _ => None,
    }
}

/// Sight radius (m) of a base building of `kind`.
pub fn building_vision_m(kind: BuildingKind) -> f32 {
    if kind == BuildingKind::Hq {
        HQ_VISION_M
    } else {
        BUILDING_VISION_M
    }
}

impl SimWorld {
    /// Whether one of `team`'s static sight sources sees `(x, z)`: its base buildings, the
    /// points it owns, its finished caches and emplacements, its aircraft and its burning
    /// tripwire flares. These are the circles the renderer's fog shroud clears, so sim
    /// visibility and the fog agree. Ground sources stop at intact heavy hedgerows; the
    /// air-dropped ones (aircraft, flares) do not.
    pub fn static_vision_reaches(&self, team: TeamId, x: f32, z: f32) -> bool {
        let ground = |sx: f32, sz: f32, r: f32| {
            dist_sq(sx, sz, x, z) <= r * r && !self.terrain_blocks_sight(sx, sz, x, z)
        };
        self.buildings
            .iter()
            .any(|b| b.team == team && b.hp > 0.0 && ground(b.x, b.z, building_vision_m(b.kind)))
            || self
                .points
                .iter()
                .any(|p| p.owner_team == Some(team) && ground(p.x, p.z, POINT_VISION_M))
            || self.field_defenses.iter().any(|d| {
                d.team == team
                    && !d.destroyed
                    && d.build_progress >= 0.999
                    && crate::m69::defense_vision_m(d).is_some_and(|r| ground(d.x, d.z, r))
            })
            || self.active_aircraft.iter().any(|a| {
                let (fx, fz) = (a.yaw.sin(), a.yaw.cos());
                let (cx, cz) = (
                    a.x + fx * crate::SMOKE_PLANE_SIGHT_AHEAD_M,
                    a.z + fz * crate::SMOKE_PLANE_SIGHT_AHEAD_M,
                );
                a.team == team && dist_sq(cx, cz, x, z) <= a.sight_radius_m * a.sight_radius_m
            })
            || self.tripwire_flares.iter().any(|f| {
                f.team == team
                    && f.burning_secs.is_some_and(|left| left > 0.0)
                    && dist_sq(f.x, f.z, x, z)
                        <= crate::TRIPWIRE_FLARE_REVEAL_RADIUS_M
                            * crate::TRIPWIRE_FLARE_REVEAL_RADIUS_M
            })
    }
}

// ---------------------------------------------------------------------------------------
// 2 and 6. Suppression on the target
// ---------------------------------------------------------------------------------------

/// Received accuracy of a suppressed (yellow) soldier under most retail weapons
/// (`weapon_bag/suppression/target_suppressed_multipliers/accuracy_multiplier`, 955 of the
/// 1,286 retail weapons). The per-weapon value lives in
/// [`crate::stats::WeaponStats::target_suppressed_acc_mult`].
pub const SUPPRESSED_RECEIVED_ACCURACY_MULT: f32 = crate::stats::RETAIL_TARGET_SUPPRESSED_ACC_MULT;
/// Received accuracy of a pinned (red) soldier under most retail weapons (0.25).
pub const PINNED_RECEIVED_ACCURACY_MULT: f32 = crate::stats::RETAIL_TARGET_PINNED_ACC_MULT;
/// Seconds a squad may stay pinned before it loses the cover of lying prone: retail line
/// infantry `squad_combat_behaviour_ext/suppression/pin_down_activate_actions/delay` 10 s.
pub const PINNED_TOO_LONG_SECS: f32 = 10.0;
/// Received accuracy of a squad pinned for [`PINNED_TOO_LONG_SECS`]: the delayed
/// `received_accuracy_modifier` x4, which cancels the weapons' x0.25 against pinned men.
pub const PINNED_TOO_LONG_RECEIVED_ACCURACY_MULT: f32 = 4.0;

/// Extra received-accuracy multiplier on `sq` for staying pinned too long (1 otherwise).
pub fn pinned_too_long_mult(sq: &Squad) -> f32 {
    if sq.role.is_infantry()
        && sq.suppression_state() == SuppressionState::Pinned
        && sq.pinned_secs >= PINNED_TOO_LONG_SECS
    {
        PINNED_TOO_LONG_RECEIVED_ACCURACY_MULT
    } else {
        1.0
    }
}

impl SimWorld {
    /// Count how long each squad has been pinned ([`Squad::pinned_secs`]).
    pub(crate) fn step_pinned_timers(&mut self) {
        for sq in self.squads.values_mut() {
            if sq.suppression_state() == SuppressionState::Pinned {
                sq.pinned_secs += SIM_DT;
            } else {
                sq.pinned_secs = 0.0;
            }
        }
    }
}

/// `(accuracy, damage)` multipliers `weapon` applies against infantry in `state` (retail
/// `target_suppressed_multipliers` / `target_pinned_multipliers`).
pub fn target_suppression_mods(weapon: &WeaponStats, state: SuppressionState) -> (f32, f32) {
    match state {
        SuppressionState::None => (1.0, 1.0),
        SuppressionState::Suppressed => (
            weapon.target_suppressed_acc_mult,
            weapon.target_suppressed_dmg_mult,
        ),
        SuppressionState::Pinned => (weapon.target_pinned_acc_mult, weapon.target_pinned_dmg_mult),
    }
}

// ---------------------------------------------------------------------------------------
// 3. Team-weapon crew sidearms
// ---------------------------------------------------------------------------------------

/// Crewmen who serve a machine gun: the gunner alone (retail HMG crews fire the gun with
/// one man; the rest carry their sidearms and join the fight).
pub const HMG_GUN_SERVERS: u32 = 1;
/// Crewmen who serve a mortar or anti-tank gun: gunner and loader.
pub const TEAM_WEAPON_GUN_SERVERS: u32 = 2;

/// Crewmen of a team weapon of `role` who serve the gun.
pub fn team_weapon_gun_servers(role: crate::SquadRole) -> u32 {
    if role == crate::SquadRole::MachineGun {
        HMG_GUN_SERVERS
    } else {
        TEAM_WEAPON_GUN_SERVERS
    }
}

/// One sidearm shot of a team-weapon crewman this tick ([`SimWorld::last_crew_shots`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CrewShotEvent {
    /// The team weapon whose crewman fired.
    pub squad_id: SquadId,
    /// Index of the shot in [`SimWorld::last_shots`].
    pub shot_index: usize,
    /// Index into the squad's `model_hps` / `slot_offsets` of the crewman who fired (a
    /// non-gunner: never below [`team_weapon_gun_servers`] of the squad's role).
    pub crew_model_index: u32,
    pub from: (f32, f32),
    pub to: (f32, f32),
    /// World yaw from the gun toward the target ([`Squad::crew_aim_yaw`]).
    pub yaw: f32,
}

/// Soldiers of a team weapon who carry a sidearm instead of serving the gun.
pub fn crew_sidearm_count(sq: &Squad) -> u32 {
    if !sq.role.is_team_weapon() {
        return 0;
    }
    sq.models.saturating_sub(team_weapon_gun_servers(sq.role))
}

/// The retail personal weapon a team weapon's spare crewmen carry, by army.
///
/// | Army | Retail weapon | Damage | Accuracy near/mid/far | Cooldown |
/// | --- | --- | --- | --- | --- |
/// | Soviet | `mosin_nagant_rifle_weapon_crew_mp` | 16 | 0.20 / 0.13 / 0.11 | 1.25-1.75 s |
/// | Wehrmacht | `weapon_crew_&_pioneer_mp40_smg_mp` | 2 a round | 0.42 / 0.25 / 0.10 | 8 rounds/s bursts |
/// | OKW | `weapon_crew_kar_98k_rifle_mp` | 12 | 0.25 / 0.175 / 0.15 | 1.0 s |
/// | US Forces | `m1_garand_rifle_mortar_crew_mp` | 16 | 0.50 / 0.375 / 0.25 | 4.0 s |
/// | British | `weapon_crew_lee_enfield_rifle_mp` | 10 | 0.55 / 0.475 / 0.42 | 1.25-2.0 s |
pub fn crew_sidearm_weapon(faction: Faction) -> WeaponStats {
    let mut w = WeaponStats {
        rounds_per_burst: 1,
        disable_moving_firing: false,
        moving_acc_mult: 0.5,
        ..WeaponStats::default()
    };
    (w.pen_near, w.pen_mid, w.pen_far) = (1.0, 1.0, 1.0);
    w.range_far = 35.0;
    match faction {
        Faction::Soviet => {
            w.name = "mosin_nagant_rifle_weapon_crew_mp".into();
            w.damage = 16.0;
            (w.range_near, w.range_mid) = (4.0, 20.0);
            (w.acc_near, w.acc_mid, w.acc_far) = (0.20, 0.13, 0.11);
            w.aim_time_secs = 0.5;
            w.cooldown_secs = 1.5;
            w.mag_size = 9;
            w.reload_secs = 2.9;
        }
        Faction::Wehrmacht => {
            w.name = "weapon_crew_&_pioneer_mp40_smg_mp".into();
            w.damage = 2.0;
            (w.range_near, w.range_mid) = (10.0, 17.0);
            w.range_far_band = 30.0;
            (w.acc_near, w.acc_mid, w.acc_far) = (0.42, 0.25, 0.10);
            w.aim_time_secs = 0.375;
            // 8 rounds a second for 1.75-2.5 s.
            w.burst_duration_secs = 2.125;
            w.rounds_per_burst = 17;
            w.cooldown_secs = 1.625;
            w.mag_size = 5;
            w.reload_secs = 3.15;
            w.moving_acc_mult = 0.6;
        }
        Faction::Okw => {
            w.name = "weapon_crew_kar_98k_rifle_mp".into();
            w.damage = 12.0;
            (w.range_near, w.range_mid) = (4.0, 20.0);
            (w.acc_near, w.acc_mid, w.acc_far) = (0.25, 0.175, 0.15);
            w.aim_time_secs = 0.5;
            w.cooldown_secs = 1.0;
            w.mag_size = 6;
            w.reload_secs = 2.05;
        }
        Faction::UsForces => {
            w.name = "m1_garand_rifle_mortar_crew_mp".into();
            w.damage = 16.0;
            // Retail `distance.mid` / `far` are -1: one band from 10 m to 35 m.
            (w.range_near, w.range_mid) = (10.0, 22.5);
            (w.acc_near, w.acc_mid, w.acc_far) = (0.5, 0.375, 0.25);
            w.aim_time_secs = 1.5;
            w.cooldown_secs = 4.0;
            w.mag_size = 4;
            w.reload_secs = 2.9;
        }
        Faction::British => {
            w.name = "weapon_crew_lee_enfield_rifle_mp".into();
            w.damage = 10.0;
            (w.range_near, w.range_mid) = (0.0, 25.0);
            (w.acc_near, w.acc_mid, w.acc_far) = (0.55, 0.475, 0.42);
            w.aim_time_secs = 0.375;
            w.cooldown_secs = 1.625;
            w.mag_size = 9;
            w.reload_secs = 2.3;
        }
    }
    w
}

/// Seconds between one crewman's sidearm volleys at `dist`, with the reload spread over
/// the magazine.
pub fn crew_sidearm_cycle_secs(w: &WeaponStats, dist: f32) -> f32 {
    (w.effective_shot_cycle_secs(dist, false, 1.0) + w.reload_secs / w.mag_size.max(1) as f32)
        .max(0.5)
}

impl SimWorld {
    /// Spare crewmen of every set-up team weapon fire their sidearms at the nearest
    /// enemy infantry they can see in sidearm range, all round, whether or not the gun has a
    /// target or can bear (Milestone 35). Shots join `shots`; hits come back as
    /// `(attacker, target, per-shooter hits, shot index)` for the combat damage pass.
    pub(crate) fn fire_crew_sidearms(
        &mut self,
        shots: &mut Vec<ShotEvent>,
    ) -> Vec<(SquadId, SquadId, Vec<f32>, DamageSource, usize)> {
        let mut out = Vec::new();
        let ids: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| s.role.is_team_weapon())
            .map(|s| s.id)
            .collect();
        for id in ids {
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            sq.crew_sidearm_cd = (sq.crew_sidearm_cd - SIM_DT).max(0.0);
            let spare = crew_sidearm_count(sq);
            let can_fire = spare > 0
                && !sq.retreating
                && !sq.hold_fire
                && sq.garrisoned_in.is_none()
                && sq.boarded_in.is_none()
                && sq.crew_shocked_ticks == 0
                // Crewmen pushing, packing or deploying the gun have their hands full.
                && sq.target_pos.is_none()
                && sq.waypoints.is_empty()
                && sq.packup_timer_secs <= 0.0
                && sq.setup_progress >= 0.99
                && sq.cur_speed < 0.4;
            if !can_fire {
                sq.crew_aim_yaw = None;
                continue;
            }
            let sq = sq.clone();
            let Some(faction) = self
                .players
                .iter()
                .find(|p| p.id == sq.owner)
                .map(|p| p.faction)
            else {
                continue;
            };
            let weapon = crew_sidearm_weapon(faction);
            let range = weapon.range_far;
            // Nearest visible enemy infantry (not a team weapon's crew behind its shield
            // first: any foot soldiers do).
            let mut best: Option<(SquadId, f32)> = None;
            for (&tid, t) in &self.squads {
                if t.team == sq.team
                    || t.models == 0
                    || t.role.is_vehicle()
                    || t.boarded_in.is_some()
                    || t.abandoned_vehicle
                {
                    continue;
                }
                let d2 = dist_sq(sq.x, sq.z, t.x, t.z);
                if d2 > range * range || best.is_some_and(|(_, bd)| d2 >= bd) {
                    continue;
                }
                if !self.is_squad_visible_to_team(tid, sq.team)
                    || self.line_blocked_by_smoke(sq.x, sq.z, t.x, t.z)
                    || self.hedgerow_blocks_direct_fire(&sq, t.x, t.z)
                {
                    continue;
                }
                best = Some((tid, d2));
            }
            let Some((tid, d2)) = best else {
                if let Some(s) = self.squads.get_mut(&id) {
                    s.crew_aim_yaw = None;
                }
                continue;
            };
            let target = self.squads[&tid].clone();
            let yaw = (target.x - sq.x).atan2(target.z - sq.z);
            if let Some(s) = self.squads.get_mut(&id) {
                s.crew_aim_yaw = Some(yaw);
            }
            if sq.crew_sidearm_cd > 0.0 {
                continue;
            }
            let dist = d2.sqrt();
            if let Some(s) = self.squads.get_mut(&id) {
                s.crew_sidearm_cd = crew_sidearm_cycle_secs(&weapon, dist);
                s.last_combat_tick = Some(self.tick);
                s.firing_reveal_ticks = crate::FIRING_REVEAL_TICKS;
            }
            let (cover, negative) = self.effective_cover_against(&target, sq.x, sq.z);
            let (cov_acc, cov_dmg, _) =
                weapon.received_cover_mods_on(target.garrisoned_in.is_some(), cover, negative);
            let (supp_acc, supp_dmg) = target_suppression_mods(&weapon, target.suppression_state());
            let supp_acc = supp_acc * pinned_too_long_mult(&target);
            let shooter_supp = match sq.suppression_state() {
                SuppressionState::None => 1.0,
                SuppressionState::Suppressed => crate::SUPPRESSED_ACCURACY_MULT,
                SuppressionState::Pinned => crate::PINNED_ACCURACY_MULT,
            };
            let retreat = if target.retreating {
                crate::m86::retreat_received_accuracy(&target)
            } else {
                1.0
            };
            let t_vet = target.vet_mods();
            let dist_c = stats::clamp_shot_distance(dist, 0.0, weapon.range_far);
            let acc = (weapon.interp_accuracy(dist_c)
                * target.target_size.max(0.5)
                * t_vet.received_accuracy_mult
                * cov_acc
                * supp_acc
                * shooter_supp
                * retreat)
                .max(0.0);
            let mut hits = Vec::new();
            let servers = team_weapon_gun_servers(sq.role);
            for i in 0..spare {
                // A burst weapon rolls each round; the crewman's tracer shows a hit if any lands.
                let mut hit = false;
                for r in 0..weapon.rounds_in_burst(dist, false) {
                    let roll = det_roll(self.tick, id, 0x35c0 + i * 64 + r);
                    if roll <= acc {
                        hit = true;
                        hits.push(weapon.damage * t_vet.received_damage_mult * cov_dmg * supp_dmg);
                    }
                }
                let shot_index = shots.len();
                let crew_model_index = servers + i;
                let from = sq
                    .slot_offsets
                    .get(crew_model_index as usize)
                    .map_or((sq.x, sq.z), |o| (sq.x + o.0, sq.z + o.1));
                shots.push(ShotEvent {
                    from,
                    to: (target.x, target.z),
                    team: sq.team,
                    is_cannon: false,
                    hit,
                    penetrated: hit,
                    is_sniper: false,
                    sniper_kill: false,
                    weapon_stem: crate::m36::shot_stem(&weapon),
                });
                self.last_crew_shots.push(CrewShotEvent {
                    squad_id: id,
                    shot_index,
                    crew_model_index,
                    from,
                    to: (target.x, target.z),
                    yaw,
                });
            }
            if !hits.is_empty() {
                let idx = shots.len().saturating_sub(1);
                out.push((id, tid, hits, DamageSource::from_squad(&sq), idx));
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------
// 4 and 5. Team weapons picked up off the ground
// ---------------------------------------------------------------------------------------

/// One hand-over of soldiers into another squad this tick
/// ([`SimWorld::last_recrew_transfers`]): a team weapon's new crew, a vehicle's crew, or
/// Conscripts merging into a squad.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecrewTransfer {
    /// The squad the soldiers left.
    pub donor: SquadId,
    /// The squad (team weapon, vehicle, merge target) they joined.
    pub crew: SquadId,
    /// Soldiers who moved.
    pub models: u32,
    /// The donor had no soldiers left and is gone (listed in
    /// [`SimWorld::last_recrewed_donor_ids`]).
    pub donor_consumed: bool,
}

/// Retail `weapon_bag/setup/duration` and `teardown/duration` (seconds) of the gun a team
/// weapon squad of retail stem `stem` serves, or `None` for an unknown stem.
///
/// | Gun | Setup | Teardown |
/// | --- | --- | --- |
/// | Maxim (`maxim_m1910_hmg_mp`) | 3.0 | 0 |
/// | MG42, MG34, Vickers | 3.0 | 2.5 |
/// | M2HB (`m2hb_50cal_mp`) | 2.375 | 0 |
/// | PM-82, GrW34, M2 60 mm, 120 mm | 1.0 | 1.9 |
/// | M1 81 mm, 3-inch | 1.0 | 2.0 |
/// | AT guns (ZiS-3, 45 mm, PaK 40, 57 mm, 6-pounder) | 0 | 0 |
/// | Raketenwerfer | 0.75 | 0 |
pub fn retail_team_weapon_setup_teardown(stem: &str) -> Option<(f32, f32)> {
    let s = stem.to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let t = if s.contains("maxim") {
        (3.0, 0.0)
    } else if s.contains("mg42") || s.contains("mg34") || s.contains("vickers") {
        (3.0, 2.5)
    } else if s.contains("m2hb") || s.contains("50cal") {
        (2.375, 0.0)
    } else if s.contains("raketenwerfer") {
        (0.75, 0.0)
    } else if s.contains("m1_81mm") || s.contains("3_inch") || s.contains("mortar_team_81mm") {
        (1.0, 2.0)
    } else if s.contains("mortar") {
        (1.0, 1.9)
    } else if s.contains("at_gun") || s.contains("zis") || s.contains("pak40") {
        (0.0, 0.0)
    } else {
        return None;
    };
    Some(t)
}

/// Setup / teardown of a team weapon whose retail stem is unknown (old saves, test squads).
pub const FALLBACK_TEAM_WEAPON_SETUP_SECS: f32 = 2.2;
/// See [`FALLBACK_TEAM_WEAPON_SETUP_SECS`].
pub const FALLBACK_TEAM_WEAPON_TEARDOWN_SECS: f32 = 1.6;
/// A team weapon picked up off the ground is never set up for its new crew: it spends at
/// least this long packing up and at least this long deploying before it can fire, even
/// for guns whose retail teardown or setup is instant (Maxim, M2HB, AT guns).
pub const PICKUP_REDEPLOY_MIN_SECS: f32 = 1.0;

/// Seconds a team weapon of `sq` takes to deploy once it stops (retail
/// `weapon_bag/setup/duration`).
pub fn team_weapon_setup_secs(sq: &Squad) -> f32 {
    // BUG-254: a towed AT gun drops and braces its trails (retail animation time; its
    // weapon's own setup is 0).
    if let Some((setup, _)) = crate::m68::at_gun_trail_secs(sq) {
        return setup;
    }
    retail_team_weapon_setup_teardown(&sq.retail_squad)
        .map_or(FALLBACK_TEAM_WEAPON_SETUP_SECS, |t| t.0)
}

/// Seconds a team weapon of `sq` takes to pack up before it can move (retail
/// `weapon_bag/teardown/duration`).
pub fn team_weapon_teardown_secs(sq: &Squad) -> f32 {
    // BUG-254: a towed AT gun lifts its trails before it moves or turns.
    if let Some((_, teardown)) = crate::m68::at_gun_trail_secs(sq) {
        return teardown;
    }
    retail_team_weapon_setup_teardown(&sq.retail_squad)
        .map_or(FALLBACK_TEAM_WEAPON_TEARDOWN_SECS, |t| t.1)
}

/// The crew of a team weapon just picked up off the ground: the gun is not set up, so it
/// packs up first and then deploys (`setup_progress` restarts from 0 once the pack-up is
/// done) before it can fire. [`Squad::pickup_redeploy`] holds the deploy to at least
/// [`PICKUP_REDEPLOY_MIN_SECS`].
pub fn start_pickup_redeploy(sq: &mut Squad) {
    if !sq.role.is_team_weapon() {
        return;
    }
    sq.setup_progress = 0.0;
    sq.packup_timer_secs = team_weapon_teardown_secs(sq).max(PICKUP_REDEPLOY_MIN_SECS);
    sq.pickup_redeploy = true;
}

/// Seconds the deploy of `sq` takes right now: retail setup, or at least
/// [`PICKUP_REDEPLOY_MIN_SECS`] for a gun its crew just picked up.
pub fn current_setup_secs(sq: &Squad) -> f32 {
    let base = team_weapon_setup_secs(sq);
    if sq.pickup_redeploy {
        base.max(PICKUP_REDEPLOY_MIN_SECS)
    } else {
        base
    }
}

/// Retail hit points of a decrewed team weapon (`ebps/races/*/team_weapons/*` `health_ext/
/// hitpoints`): 350 for every MG, mortar and AT gun but the ones below.
pub const DECREWED_WEAPON_HP: f32 = 350.0;
/// Retail `m1937_53-k_45mm_at_gun_mp` hit points.
pub const DECREWED_45MM_HP: f32 = 230.0;
/// Retail `pak43_88mm_at_gun_mp` hit points.
pub const DECREWED_PAK43_HP: f32 = 640.0;
/// Retail armor of every decrewed team weapon (`health_ext/armor` 70): a shot penetrates
/// with chance `penetration / 70`, and the retail `vehicle_destroy_weapon_team` critical
/// breaks the gun when its health reaches zero.
pub const DECREWED_WEAPON_ARMOR: f32 = 70.0;
/// Hit points of a decrewed team weapon its crew (retail stem `stem`) left behind.
pub fn decrewed_weapon_max_hp(stem: &str) -> f32 {
    let s = stem.to_ascii_lowercase();
    if s.contains("45mm") || s.contains("53-k") {
        DECREWED_45MM_HP
    } else if s.contains("pak43") {
        DECREWED_PAK43_HP
    } else {
        DECREWED_WEAPON_HP
    }
}

/// The new crew keeps the health the soldiers had in their old squad (capped at the
/// crew's own per-soldier health).
pub fn transfer_donor_health(sq: &mut Squad, donor_hps: &[f32]) {
    if donor_hps.is_empty() {
        return;
    }
    let cap = sq.hp_per_model.max(1.0);
    for (dst, &hp) in sq.model_hps.iter_mut().zip(donor_hps) {
        *dst = hp.clamp(1.0, cap);
    }
    sq.models = sq.model_hps.len() as u32;
    sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
}

// ---------------------------------------------------------------------------------------
// 10. Houses block everyone on foot
// ---------------------------------------------------------------------------------------

/// Share of a house's half-width its foot-blocking discs cover, so men can still stand in
/// the cover along its walls.
pub const HOUSE_FOOT_DISC_FRAC: f32 = 0.85;

/// Base-structure discs plus every house's foot discs except those of house `open_house`
/// (the one the squad is walking in to garrison).
pub fn foot_discs(
    structures: &[(f32, f32, f32)],
    houses: &[(u32, f32, f32, f32)],
    open_house: Option<u32>,
) -> Vec<(f32, f32, f32)> {
    let mut out = structures.to_vec();
    out.extend(
        houses
            .iter()
            .filter(|h| Some(h.0) != open_house)
            .map(|&(_, x, z, r)| (x, z, r)),
    );
    out
}

impl SimWorld {
    /// Discs `(house id, x, z, radius)` that keep squads on foot out of every intact map
    /// house: a row of discs as wide as the house's short side runs along its long axis, so
    /// a long house blocks end to end without spilling past its long walls.
    pub(crate) fn house_foot_discs(&self) -> Vec<(u32, f32, f32, f32)> {
        let mut out = Vec::new();
        for wb in &self.world_buildings {
            if wb.destroyed || wb.radius <= 0.0 {
                continue;
            }
            let (hw, hd) = wb.footprint_half_extents();
            let (short, long, along_x) = if hw >= hd {
                (hd, hw, true)
            } else {
                (hw, hd, false)
            };
            let r = short * HOUSE_FOOT_DISC_FRAC;
            if r < 0.5 {
                continue;
            }
            let span = (long - short).max(0.0);
            let n = ((2.0 * span) / short.max(0.5)).ceil() as usize + 1;
            let (s, c) = wb.footprint_yaw.sin_cos();
            for i in 0..n {
                let t = if n == 1 {
                    0.0
                } else {
                    -span + 2.0 * span * i as f32 / (n - 1) as f32
                };
                let (lx, lz) = if along_x { (t, 0.0) } else { (0.0, t) };
                // Local x axis = (cos, sin) in world (x, z); local z axis = (-sin, cos).
                out.push((wb.id, wb.x + lx * c - lz * s, wb.z + lx * s + lz * c, r));
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------
// 15. Caches and demolition charges
// ---------------------------------------------------------------------------------------

/// Armor a resource cache gains when finished (retail cache `ebps` completion action
/// `armor_modifier` addition 9, alongside `received_damage_modifier` x0.5). Unbuilt caches
/// have armor 0.
pub const RESOURCE_CACHE_BUILT_ARMOR: f32 = 9.0;

impl SimWorld {
    /// Share of `weapon`'s shots at `dist` that get through the field defense `id`'s armor
    /// ([`Self::defense_target`]).
    pub fn field_defense_pen_mult(&self, id: u32, weapon: &WeaponStats, dist: f32) -> f32 {
        self.defense_target(id).map_or(1.0, |t| {
            crate::penetration_ratio(weapon.interp_penetration(dist), t.armor)
        })
    }
}

// ---------------------------------------------------------------------------------------
// 8. Slot weapons drop, and the replacement upgrades
// ---------------------------------------------------------------------------------------

/// Retail `slot_item` `drop_rate` of the slot item a weapon stem belongs to: the chance a
/// carrier who dies leaves it on the ground instead of a comrade picking it up.
pub fn slot_weapon_drop_rate(weapon_name: &str) -> f32 {
    let n = weapon_name.to_ascii_lowercase();
    if n.contains("ptrs") || n == "at rifle" {
        // `ptrs_41_anti_tank_rifle_guard_troop_mp` 0.1, `..._penal_mp` 0.2.
        0.1
    } else {
        // `dp-28_light_machine_gun_package_mp` and most other weapon slot items: 0.1.
        0.1
    }
}

impl SimWorld {
    /// Soldiers lost since the last check may have carried a slot weapon (Milestone 35):
    /// a dead carrier's weapon drops with its retail `drop_rate` (a comrade picks it up
    /// otherwise), and a squad never keeps more slot weapons than soldiers. A dropped
    /// weapon frees its slot, so the single-weapon replacement upgrade shows.
    pub(crate) fn step_slot_weapon_losses(&mut self) {
        let tick = self.tick;
        let ids: Vec<SquadId> = self.squads.keys().copied().collect();
        for id in ids {
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            let seen = sq.slot_weapon_models_seen;
            if sq.models >= seen || sq.slot_weapons.is_empty() || sq.role.is_vehicle() {
                sq.slot_weapon_models_seen = sq.models;
                continue;
            }
            let mut alive = seen;
            let mut dropped = 0u32;
            // Milestone 63: weapons that never leave the squad (an officer's pistol, the
            // `drop_rate` 0 FG 42) stay out of the roll; their holders only shrink the room
            // the droppable weapons have.
            let fixed: u32 = sq
                .slot_weapons
                .iter()
                .filter(|w| w.fixed)
                .map(|w| w.carriers)
                .sum();
            for i in 0..(seen - sq.models) {
                let carriers: u32 = sq
                    .slot_weapons
                    .iter()
                    .filter(|w| !w.fixed)
                    .map(|w| w.carriers)
                    .sum();
                if carriers == 0 || alive == 0 {
                    break;
                }
                let r_carrier = det_roll(tick, id, 0x5107 + i * 3);
                let r_pick = det_roll(tick, id, 0x5108 + i * 3);
                let r_drop = det_roll(tick, id, 0x5109 + i * 3);
                alive -= 1;
                let was_carrier = r_carrier < carriers as f32 / (alive + 1) as f32;
                let overloaded =
                    carriers > alive.saturating_sub(fixed.min(alive.saturating_sub(1)));
                if !was_carrier && !overloaded {
                    continue;
                }
                // Which carried weapon (weighted by carriers).
                let mut pick = (r_pick * carriers as f32) as u32;
                let mut wi = 0usize;
                for (j, w) in sq.slot_weapons.iter().enumerate() {
                    if w.fixed {
                        continue;
                    }
                    if pick < w.carriers {
                        wi = j;
                        break;
                    }
                    pick -= w.carriers;
                }
                let drops =
                    overloaded || r_drop < slot_weapon_drop_rate(&sq.slot_weapons[wi].weapon.name);
                if !drops {
                    continue;
                }
                let w = &mut sq.slot_weapons[wi];
                if w.fixed {
                    continue;
                }
                w.carriers = w.carriers.saturating_sub(1);
                w.item_slots = w.item_slots.min(w.carriers.min(255) as u8);
                dropped += 1;
            }
            let emptied: Vec<Option<crate::protocol::SquadUpgrade>> = sq
                .slot_weapons
                .iter()
                .filter(|w| w.carriers == 0)
                .map(|w| w.upgrade)
                .collect();
            sq.slot_weapons.retain(|w| w.carriers > 0);
            for up in emptied.into_iter().flatten() {
                sq.squad_upgrades.retain(|u| *u != up);
            }
            sq.weapon_slots_used = sq.weapon_slots_used.saturating_sub(dropped.min(255) as u8);
            sq.slot_weapon_models_seen = sq.models;
            if dropped > 0 {
                let (x, z) = (sq.x, sq.z);
                // A replacement bought before may be bought again.
                if let Some(state) = self.m23.squads.get_mut(&id) {
                    state
                        .installed_kit_upgrades
                        .retain(|s| !is_replacement_stem(s));
                }
                self.push_ticker(x, z, "WEAPON DROPPED", crate::TickerKind::Critical);
            }
        }
    }

    /// Soldiers of `sq` carrying the slot weapon kit upgrade `u` grants.
    pub fn kit_upgrade_owned_carriers(sq: &Squad, u: &RetailSquadUpgradeSpec) -> u32 {
        let Some(name) = stats::retail_slot_weapon(&u.weapon_stem).map(|w| w.name) else {
            return 0;
        };
        sq.slot_weapons
            .iter()
            .filter(|w| w.weapon.name == name)
            .map(|w| w.carriers)
            .sum()
    }

    /// Whether a kit upgrade button is hidden (Milestone 35, JD's playtest): of the two
    /// retail variants that share one button (a full package and its single-weapon
    /// replacement, `guard_ptrs_package_2_mp` / `guard_ptrs_package_1_mp`), the package
    /// shows only while the squad carries none of that weapon (retail `required_slot_item`
    /// `max_owned` 0, or `required_free_slot_size` 2) and the replacement only while it
    /// carries fewer than a full package after a drop (`min_owned` = `max_owned` 1, or
    /// exactly one free slot). Guards spawn with both PTRS-41, so neither PTRS button
    /// shows until one is dropped.
    pub fn kit_upgrade_hidden(
        sq: &Squad,
        kit: &RetailSquadKit,
        u: &RetailSquadUpgradeSpec,
    ) -> bool {
        let sibling = kit.upgrades.iter().find(|o| {
            o.stem != u.stem
                && o.archetype == u.archetype
                && o.ui_pos_raw == u.ui_pos_raw
                && !o.grants_slot_items.is_empty()
                && o.grants_slot_items.first() == u.grants_slot_items.first()
                && o.slot_item_size != u.slot_item_size
        });
        let Some(sibling) = sibling else {
            return false;
        };
        let owned = Self::kit_upgrade_owned_carriers(sq, u);
        let full = u32::from(u.slot_item_size.max(sibling.slot_item_size));
        if u.slot_item_size < sibling.slot_item_size {
            !(owned >= 1 && owned < full)
        } else {
            owned > 0
        }
    }
}

/// Whether a kit upgrade stem is a single-weapon replacement (bought again after a drop).
pub fn is_replacement_stem(stem: &str) -> bool {
    stem.ends_with("_1_mp") || stem.contains("rebuy")
}

// ---------------------------------------------------------------------------------------
// 7. Rally points
// ---------------------------------------------------------------------------------------

impl SimWorld {
    /// [`crate::SimCommand::SetBuildingRallyPoint`] (and its older aliases): set a production
    /// structure's rally point. The building must exist, belong to `player_id` and train
    /// units (every base building but a base bunker); the point is clamped inside the
    /// playable map. Returns whether it was set.
    pub fn set_building_rally_point(
        &mut self,
        player_id: PlayerId,
        building_id: u32,
        x: f32,
        z: f32,
    ) -> bool {
        if !x.is_finite() || !z.is_finite() {
            return false;
        }
        let half_w = (self.playable_width * 0.5 - 1.0).max(1.0);
        let half_h = (self.playable_height * 0.5 - 1.0).max(1.0);
        let (x, z) = (x.clamp(-half_w, half_w), z.clamp(-half_h, half_h));
        let Some(b) = self
            .buildings
            .iter_mut()
            .find(|b| b.id == building_id && b.owner == player_id && b.hp > 0.0)
        else {
            return false;
        };
        if b.kind == BuildingKind::BaseBunker {
            return false;
        }
        b.rally_point = Some((x, z));
        true
    }
}
