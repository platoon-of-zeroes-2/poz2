//! Smoke and white-phosphorus waves of off-map strikes.
//!
//! * **Off-map smoke and white phosphorus (BUG-061).** A smoke mortar round
//!   (`smoke_mortar_round_mp`) spawns `smoke_cloud_mortar` (8 m simbox, `tp_light` cover
//!   8 m), `smoke_shot_block` and `smoke_mortar_los_block` (6.5 m line-of-sight blocking
//!   box), each `duration` 20 s. The off-map white-phosphorus shell
//!   (`offmap_artillery_projectile_white_phosphorous`) spawns `smoke_shot_block` (12 s)
//!   and `smoke_mortar_los_block` (20 s); its weapon
//!   (`rifle_company_white_phosphorous_mp`) adds `damage_over_time` for 19 s over 6 m,
//!   one `pack_howitzer_75mm_white_phosphorous_dot_mp` shot every 0.2 s. That shot has no
//!   penetration, so it always deflects: 0.75 damage to each soldier
//!   (`on_deflected_actions` `damage` 0.75 for infantry, 3.75 per second) and
//!   `posture_speed_modifier` -2 for 1 s (the burn slow).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use crate::{PlayerId, SIM_DT, SIM_TICK_HZ, SimWorld, SmokeCloud, SquadId, TeamId};
use crate::base::reinforcement_points::OfficerRetreatPoint;
use crate::visibility::squad_camouflage::StrikeOn;
use crate::indirect::retail_barrages::{LIVE_BARRAGE_SMOKE_DAMAGE, RetailSalvoGroup};

// ---- off-map smoke and white-phosphorus waves (BUG-061) -----------------------------------

/// Lifetime of the smoke a smoke or white-phosphorus shell leaves: the retail
/// `smoke_mortar_los_block` `spawn_entity` `duration` (s).
pub const OFFMAP_SMOKE_SECS: f32 = 20.0;
/// Radius of the screen every smoke or white-phosphorus round leaves (m): the box that blocks
/// sight and shots (`smoke_mortar_los_block`, `smoke_shot_block`) reaches 6.5 m from its
/// middle. Milestone 85 (BUG-514): `scale` and `blocking_box` are half extents, as on every
/// wall and hull; the sim halved them again.
pub const SMOKE_ROUND_RADIUS_M: f32 = 6.5;
/// White phosphorus `damage_over_time`: radius (m) and duration (s).
pub const OFFMAP_WP_BURN_RADIUS_M: f32 = 6.0;
pub const OFFMAP_WP_BURN_SECS: f32 = 19.0;
/// White phosphorus burn per soldier: 0.75 every 0.2 s (HP/s).
pub const OFFMAP_WP_BURN_DPS: f32 = 0.75 / 0.2;
/// White phosphorus `posture_speed_modifier` on soldiers in the burn (m/s, added).
pub const OFFMAP_WP_SPEED_ADD: f32 = -2.0;
/// ...re-applied each burn tick for 1 s.
pub const OFFMAP_WP_SLOW_SECS: f32 = 1.0;
/// Seconds each white-phosphorus burn tick keeps a vehicle's weapons off (retail
/// `pack_howitzer_75mm_white_phosphorous_dot_mp` `enable_weapon_modifier`, BUG-070).
pub const OFFMAP_WP_GUNS_OFF_SECS: f32 = 1.0;
/// Slowest a burning soldier walks (fraction of his speed): the engine never stops a
/// squad outright with a speed modifier.
pub const OFFMAP_WP_MIN_SPEED_FRAC: f32 = 0.25;

/// White phosphorus wears a soldier down to this share of his health and no further: its
/// `damage` action causes no criticals, so nobody dies of it.
pub const WP_HEALTH_FLOOR_FRAC: f32 = 0.05;

/// `dmg` to each soldier in `models`, down to the floor. Returns the health removed.
pub(crate) fn wear_down_models(sq: &mut crate::Squad, models: &[usize], dmg: f32) -> f32 {
    let floor = sq.hp_per_model * WP_HEALTH_FLOOR_FRAC;
    let mut removed = 0.0;
    for &i in models {
        if let Some(hp) = sq.model_hps.get_mut(i) {
            let cut = dmg.min(*hp - floor).max(0.0);
            *hp -= cut;
            removed += cut;
        }
    }
    sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
    removed
}

/// What a non-lethal off-map shell leaves where it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OffmapScreen {
    /// A smoke round: a line-of-sight blocking cloud.
    Smoke,
    /// White phosphorus: a smaller screen and a burn that slows and hurts infantry.
    WhitePhosphorus,
}

impl OffmapScreen {
    /// The screen a barrage action's shell leaves, from its weapon and projectile stems;
    /// `None` for HE (handled as shells), markers and propaganda leaflets.
    pub fn of(group: &RetailSalvoGroup) -> Option<Self> {
        if group.damage() >= LIVE_BARRAGE_SMOKE_DAMAGE {
            return None;
        }
        let projectile = group.shell.as_ref().map_or("", |s| s.projectile.as_str());
        let named = |needle: &str| group.weapon.contains(needle) || projectile.contains(needle);
        if named("white_phosph") {
            Some(Self::WhitePhosphorus)
        } else if named("smoke") {
            Some(Self::Smoke)
        } else {
            None
        }
    }

    pub fn smoke_radius(self) -> f32 {
        SMOKE_ROUND_RADIUS_M
    }
}

/// An off-map smoke or white-phosphorus shell in the air.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PendingScreenShell {
    pub x: f32,
    pub z: f32,
    /// Seconds until it lands (fire time plus incoming flight).
    pub secs: f32,
    pub kind: OffmapScreen,
    pub team: TeamId,
    pub player: PlayerId,
    pub source_name: String,
}

/// Milestone 50 per-match state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M50State {
    /// Off-map smoke and white-phosphorus shells still in the air (BUG-061).
    #[serde(default)]
    pub pending_screens: Vec<PendingScreenShell>,
    /// White-phosphorus burns still on the ground: (fire zone id, x, z, owning team).
    #[serde(default)]
    pub wp_burns: Vec<(u32, f32, f32, TeamId)>,
    /// Soldiers slowed by white phosphorus: squad -> seconds of slow left.
    #[serde(default)]
    pub wp_slowed: BTreeMap<SquadId, f32>,
    /// Vehicles whose weapons white phosphorus has switched off: squad -> seconds left
    /// (Milestone 58, BUG-070).
    #[serde(default)]
    pub wp_guns_off: BTreeMap<SquadId, f32>,
    /// Camouflage breaks: squad -> (tick of the last break, revert seconds it drew), for
    /// the retail `revert_multiplier` / `revert_max` escalation inside `combat_reset_time`.
    #[serde(default)]
    pub camo_breaks: BTreeMap<SquadId, (u64, f32)>,
    /// The last tick a squad whose camouflage outlasts its cover stood in some
    /// ([`crate::visibility::squad_camouflage`]).
    #[serde(default)]
    pub last_in_cover: BTreeMap<SquadId, u64>,
    /// When a vehicle whose crew needs a while to camouflage it was told to.
    #[serde(default)]
    pub camo_ordered: BTreeMap<SquadId, u64>,
    /// USF Major retreat points (`officer_retreat_point_mp`): Major squad -> point.
    #[serde(default)]
    pub retreat_points: BTreeMap<SquadId, OfficerRetreatPoint>,
}

impl M50State {
    pub fn is_empty(&self) -> bool {
        self.pending_screens.is_empty()
            && self.wp_burns.is_empty()
            && self.wp_slowed.is_empty()
            && self.wp_guns_off.is_empty()
            && self.camo_breaks.is_empty()
            && self.last_in_cover.is_empty()
            && self.camo_ordered.is_empty()
            && self.retreat_points.is_empty()
    }
}

/// Movement multiplier for a squad slowed by white phosphorus, `base_speed` its top speed.
pub fn wp_speed_mult(state: &M50State, id: SquadId, base_speed: f32) -> f32 {
    if !state.wp_slowed.contains_key(&id) || base_speed <= 0.0 {
        return 1.0;
    }
    ((base_speed + OFFMAP_WP_SPEED_ADD) / base_speed).max(OFFMAP_WP_MIN_SPEED_FRAC)
}

impl SimWorld {
    /// Queue the smoke or white-phosphorus shells of one off-map action: each lands at its
    /// retail fire time plus its incoming flight, scattered in the action's disc.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn m50_queue_screen_group(
        &mut self,
        kind: OffmapScreen,
        group: &RetailSalvoGroup,
        player: PlayerId,
        team: TeamId,
        name: &str,
        x: f32,
        z: f32,
        time_scale: f32,
        flight: f32,
    ) {
        for fire in self.m48_fire_times(group, time_scale) {
            let r = group.radius.max(0.0) * self.next_rand_f32().sqrt();
            let a = self.next_rand_f32() * std::f32::consts::TAU;
            self.m50.pending_screens.push(PendingScreenShell {
                x: x + r * a.psin(),
                z: z + r * a.pcos(),
                secs: fire.max(SIM_DT) + flight,
                kind,
                team,
                player,
                source_name: name.to_string(),
            });
        }
    }

    /// White phosphorus burns at `(x, z)`, costing each soldier in it `dps` health a second.
    pub(crate) fn m50_light_phosphorus(
        &mut self,
        x: f32,
        z: f32,
        team: TeamId,
        dps: f32,
        source: &crate::DamageSource,
    ) {
        let zone = self.next_fx_id;
        let ticks = (OFFMAP_WP_BURN_SECS * SIM_TICK_HZ as f32).round() as u32;
        self.spawn_fire_zone(x, z, OFFMAP_WP_BURN_RADIUS_M, team, ticks, dps, source);
        self.m50.wp_burns.push((zone, x, z, team));
    }

    /// Land the smoke and white-phosphorus shells whose time has come, keep white
    /// phosphorus slowing the soldiers in its burn, and age the slows.
    pub(crate) fn step_m50(&mut self) {
        if self.m50.is_empty() {
            return;
        }
        self.m50_step_camo_breaks();
        self.m50_step_retreat_points();
        let mut landed = Vec::new();
        for s in &mut self.m50.pending_screens {
            s.secs -= SIM_DT;
            if s.secs <= 1e-4 {
                landed.push(s.clone());
            }
        }
        self.m50.pending_screens.retain(|s| s.secs > 1e-4);
        for s in landed {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.smoke_clouds.push(SmokeCloud {
                id,
                x: s.x,
                z: s.z,
                radius: s.kind.smoke_radius(),
                remaining_secs: OFFMAP_SMOKE_SECS,
            });
            if s.kind == OffmapScreen::WhitePhosphorus {
                let source = crate::DamageSource::labeled(
                    s.player,
                    s.source_name.clone(),
                    crate::SquadRole::LineInfantry,
                    true,
                );
                self.m50_light_phosphorus(s.x, s.z, s.team, OFFMAP_WP_BURN_DPS, &source);
            }
        }
        // Burns end with their fire zone.
        let live: std::collections::BTreeSet<u32> = self.fire_zones.iter().map(|f| f.id).collect();
        self.m50.wp_burns.retain(|b| live.contains(&b.0));
        for v in self.m50.wp_slowed.values_mut() {
            *v -= SIM_DT;
        }
        self.m50.wp_slowed.retain(|_, v| *v > 1e-4);
        for v in self.m50.wp_guns_off.values_mut() {
            *v -= SIM_DT;
        }
        self.m50.wp_guns_off.retain(|_, v| *v > 1e-4);
        let r2 = OFFMAP_WP_BURN_RADIUS_M * OFFMAP_WP_BURN_RADIUS_M;
        let burns = self.m50.wp_burns.clone();
        for sq in self.squads.values() {
            if sq.models == 0 || sq.boarded_in.is_some() || sq.garrisoned_in.is_some() {
                continue;
            }
            // Milestone 58 (BUG-070): the same burn tick switches a vehicle's weapons off
            // (`enable_weapon_modifier` -1 on `hardpoint_01`..`04` for 1 s, whatever its
            // state); it neither hurts nor slows the vehicle.
            if sq.role.is_vehicle() {
                if burns
                    .iter()
                    .any(|&(_, bx, bz, _)| crate::dist_sq(sq.x, sq.z, bx, bz) <= r2)
                {
                    self.m50.wp_guns_off.insert(sq.id, OFFMAP_WP_GUNS_OFF_SECS);
                }
                continue;
            }
            // `required_in_state not_retreating`: a retreating squad runs through.
            if sq.retreating {
                continue;
            }
            // One man in the burn slows them all: a squad walks at the pace of its slowest.
            let caught = burns.iter().any(|&(_, bx, bz, _)| {
                (0..sq.model_hps.len()).any(|i| {
                    let (x, z) = crate::model_world_pos(sq, i);
                    crate::dist_sq(x, z, bx, bz) <= r2
                })
            });
            if caught {
                self.m50.wp_slowed.insert(sq.id, OFFMAP_WP_SLOW_SECS);
            }
        }
    }

    /// Lockstep words of the Milestone 50 state; empty (hash unchanged) when idle.
    pub(crate) fn m50_hash_words(&self) -> Vec<u64> {
        let mut out = Vec::new();
        for s in &self.m50.pending_screens {
            out.push(u64::from(s.x.to_bits()) | u64::from(s.z.to_bits()) << 32);
            out.push(u64::from(s.secs.to_bits()) | (s.kind as u64) << 32 | u64::from(s.team) << 40);
        }
        for b in &self.m50.wp_burns {
            out.push(u64::from(b.0) | u64::from(b.3) << 32);
        }
        for (id, secs) in &self.m50.wp_slowed {
            out.push(u64::from(*id) << 32 | u64::from(secs.to_bits()));
        }
        for (id, secs) in &self.m50.wp_guns_off {
            out.push(u64::from(*id) << 32 | u64::from(secs.to_bits()) | 1 << 63);
        }
        for (id, (tick, secs)) in &self.m50.camo_breaks {
            out.push(u64::from(*id) << 32 | u64::from(secs.to_bits()));
            out.push(*tick);
        }
        for (id, tick) in self.m50.last_in_cover.iter().chain(&self.m50.camo_ordered) {
            out.push(u64::from(*id) << 32 | *tick);
        }
        for (id, p) in &self.m50.retreat_points {
            out.push(u64::from(*id) << 32 | u64::from(p.owner));
            out.push(u64::from(p.x.to_bits()) | u64::from(p.z.to_bits()) << 32);
            out.push(p.active_tick);
        }
        for (id, on) in &self.m22.first_strikes {
            for StrikeOn { until, strike } in on {
                let pair = |a: f32, b: f32| u64::from(a.to_bits()) | u64::from(b.to_bits()) << 32;
                out.push(u64::from(*id) << 1 | u64::from(strike.pierces));
                out.push(*until);
                out.push(pair(strike.accuracy, strike.damage));
                out.push(pair(strike.penetration, strike.reload));
                out.push(crate::fnv1a(strike.weapon.as_bytes()));
            }
        }
        out
    }
}
