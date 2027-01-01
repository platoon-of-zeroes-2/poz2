//! Team-weapon crews: who serves the gun, crew sidearms, set-up times and recrewing.
//!
//! - Team-weapon crewmen who do not serve the gun fire their own rifles and pistols all
//!   round ([`SimWorld::fire_crew_sidearms`]).
//! - A team weapon picked up off the ground packs up and deploys before it fires, and the
//!   soldiers who crew it keep their health; donor squads that walk over whole are reported
//!   in [`SimWorld::last_recrewed_donor_ids`], never as deaths.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{det_roll, dist_sq, DamageSource, SIM_DT, ShotEvent, SimWorld, Squad, SquadId};
use crate::combat::pinned_infantry::{pinned_too_long_mult, target_suppression_mods};
use crate::protocol::Faction;
use crate::stats::{self, WeaponStats};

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
            // Under its net the gun alone may open fire.
            if self.others_hold_fire(&sq) {
                continue;
            }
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
                    // Their own rifles, not the gun: a mortar's crew does not shoot over a
                    // wall, nor the PaK 43's through it.
                    || self.direct_fire_line_blocked(sq.x, sq.z, t)
                    || self.rubble_blocks_direct_fire(sq.x, sq.z, t.x, t.z)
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
            let yaw = (target.x - sq.x).patan2(target.z - sq.z);
            if let Some(s) = self.squads.get_mut(&id) {
                s.crew_aim_yaw = Some(yaw);
            }
            // What the crew's own suppression does to their small arms.
            let shaken = sq.suppression_effects().crew;
            if sq.crew_sidearm_cd > 0.0 || shaken.silent {
                continue;
            }
            let dist = d2.sqrt();
            if let Some(s) = self.squads.get_mut(&id) {
                s.crew_sidearm_cd = crew_sidearm_cycle_secs(&weapon, dist) * shaken.cooldown;
                s.last_combat_tick = Some(self.tick);
                s.firing_reveal_ticks = crate::FIRING_REVEAL_TICKS;
            }
            let (cover, negative) = self.cover_against_shot(&target, sq.x, sq.z, weapon.point_blank);
            let (cov_acc, cov_dmg, _) =
                weapon.received_cover_mods_on(target.garrisoned_in.is_some(), cover, negative);
            let (supp_acc, supp_dmg) = target_suppression_mods(&weapon, target.suppression_state());
            let supp_acc = supp_acc * pinned_too_long_mult(&target);
            let shooter_supp = shaken.accuracy;
            let retreat = if target.retreating {
                crate::combat::situational_modifiers::retreat_received_accuracy(&target)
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
                let burst_roll = det_roll(self.tick, id, 0xb125_7200 + i);
                for r in 0..weapon.rounds_this_burst(dist, false, burst_roll) {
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
                    shooter_id: Some(id),
                    hardpoint: None,
                    from,
                    to: (target.x, target.z),
                    team: sq.team,
                    is_cannon: false,
                    hit,
                    penetrated: hit,
                    is_sniper: false,
                    sniper_kill: false,
                    weapon_stem: crate::combat::weapon_stem::shot_stem(&weapon),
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
    if let Some((setup, _)) = crate::combat::at_gun_handling::at_gun_trail_secs(sq) {
        return setup;
    }
    retail_team_weapon_setup_teardown(&sq.retail_squad)
        .map_or(FALLBACK_TEAM_WEAPON_SETUP_SECS, |t| t.0)
}

/// Seconds a team weapon of `sq` takes to pack up before it can move (retail
/// `weapon_bag/teardown/duration`).
pub fn team_weapon_teardown_secs(sq: &Squad) -> f32 {
    // BUG-254: a towed AT gun lifts its trails before it moves or turns.
    if let Some((_, teardown)) = crate::combat::at_gun_handling::at_gun_trail_secs(sq) {
        return teardown;
    }
    let secs = retail_team_weapon_setup_teardown(&sq.retail_squad)
        .map_or(FALLBACK_TEAM_WEAPON_TEARDOWN_SECS, |t| t.1);
    if sq.role == crate::SquadRole::MachineGun {
        secs.max(MIN_HMG_TEARDOWN_SECS)
    } else {
        secs
    }
}

/// Least time a machine-gun crew takes to lift its gun (s). The Maxim and the M2HB author
/// `teardown/duration` 0 and leave the pack-up to the crew's animation, which the sim does
/// not wait for: without a floor their gun stood up, turned and rolled off within one tick.
/// The Maxim's own campaign file (`maxim_m1910_hmg`) times the same pack-up at 1.5 s.
pub const MIN_HMG_TEARDOWN_SECS: f32 = 1.5;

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
