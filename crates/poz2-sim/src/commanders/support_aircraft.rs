//! Aircraft that fly over the map, and the directional smoke run.
//!
//! - Directional smoke bombing runs flown by an [`ActiveAircraft`] that sees as it flies.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::*;

/// Stuka smoke run (`abilities/german/modal_ability/commander_ability/stuka_smoke_bomb`,
/// `air_strike_action`): `target_attack_distance` 150 m flown in `target_attack_time_sec` 3 s.
pub const SMOKE_PLANE_SPEED_MPS: f32 = 50.0;
/// Aircraft `stuka_smoke_bomb` sight: a 90 deg cone of radius 100 m, modelled as the circle
/// inscribed in that cone (centre 58.6 m ahead of the plane, radius 41.4 m).
pub const SMOKE_PLANE_SIGHT_M: f32 = 41.4;
pub const SMOKE_PLANE_SIGHT_AHEAD_M: f32 = 58.6;
/// `target_lead_in_distance` 15 m before the first bomb.
pub const SMOKE_PLANE_LEAD_IN_M: f32 = 15.0;
/// `stuka_nc_50kg_smoke_bomb` `burst/rate_of_fire` 1.5-3 /s over the 3 s attack: at least
/// 4.5 bombs, rounded to five smoke zones along the line.
pub const SMOKE_RUN_DROPS: u8 = 5;
/// Each `smoke_50kg_bomb` spawns `smoke_cloud_mortar` (LOS block box 6.5 m) for 20 s.
pub const SMOKE_RUN_RADIUS_M: f32 = 6.5;
pub const SMOKE_RUN_SMOKE_SECS: f32 = 20.0;
/// Longest line a smoke run may be aimed along (m): the ability reticule's 14 m radius
/// either side of the aim point.
pub const SMOKE_RUN_MAX_LENGTH_M: f32 = 28.0;
/// Ability range (`ability_bag/range` 85 m) from the player's own territory edge is not
/// modelled; the base-sector rule still applies.
pub const SMOKE_RUN_ABILITY_RANGE_M: f32 = 85.0;

// ---------------------------------------------------------------------------------------
// Aircraft
// ---------------------------------------------------------------------------------------

/// What an [`ActiveAircraft`] is flying for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AircraftMission {
    /// Smoke bombing run: drops smoke along its line.
    SmokeRun,
}

/// Metres before its lead-in a smoke run appears: two seconds out when it is called, so that
/// nothing falls before the plane is there.
pub const SMOKE_PLANE_APPROACH_M: f32 = 100.0;

/// A plane flying a commander run along a line. It comes in from [`SMOKE_PLANE_LEAD_IN_M`]
/// (and its approach) before `start`, flies through `end` and leaves the lead-in past it. While over the map it
/// lifts the fog in [`SMOKE_PLANE_SIGHT_M`] around itself for its team.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveAircraft {
    pub id: u32,
    pub owner: PlayerId,
    pub team: TeamId,
    pub mission: AircraftMission,
    pub start_x: f32,
    pub start_z: f32,
    pub end_x: f32,
    pub end_z: f32,
    /// Current position and heading (`atan2(dx, dz)`, the squad facing convention).
    pub x: f32,
    pub z: f32,
    pub yaw: f32,
    /// Metres flown since the lead-in; negative on the approach to it.
    pub flown_m: f32,
    pub speed_mps: f32,
    pub sight_radius_m: f32,
    /// Drops already made and the number it makes.
    pub drops_done: u8,
    pub drops_total: u8,
    /// Display name of the run (UCS name of the commander ability).
    pub name: String,
}

impl ActiveAircraft {
    fn line(&self) -> ((f32, f32), f32) {
        let (dx, dz) = (self.end_x - self.start_x, self.end_z - self.start_z);
        let len = (dx * dx + dz * dz).sqrt().max(0.01);
        ((dx / len, dz / len), len)
    }

    /// Total path length: lead-in, the aimed line, and the same distance out.
    pub fn path_len(&self) -> f32 {
        self.line().1 + 2.0 * SMOKE_PLANE_LEAD_IN_M
    }

    /// Distance along the path of drop `i` (evenly spread over the aimed line).
    fn drop_at(&self, i: u8) -> f32 {
        let (_, len) = self.line();
        let n = self.drops_total.max(1) as f32;
        let t = if n <= 1.0 { 0.5 } else { i as f32 / (n - 1.0) };
        SMOKE_PLANE_LEAD_IN_M + t * len
    }

    pub(crate) fn pos_at(&self, flown: f32) -> (f32, f32) {
        let ((ux, uz), _) = self.line();
        let along = flown - SMOKE_PLANE_LEAD_IN_M;
        (self.start_x + ux * along, self.start_z + uz * along)
    }
}

impl SimWorld {
    // -----------------------------------------------------------------------------------
    // 7. Directional smoke runs
    // -----------------------------------------------------------------------------------

    /// Slot `slot` of `player_id`'s commander aimed along `start -> end`: smoke runs, air
    /// strikes and recon sweeps. Any other slot falls back to its point-target use at `end`.
    pub(crate) fn use_directional_commander_ability(
        &mut self,
        player_id: PlayerId,
        slot: u8,
        start: (f32, f32),
        end: (f32, f32),
    ) {
        let Some(commander) = self.active_retail_commander(player_id) else {
            return;
        };
        let Some(row) = commander.doctrine().get(slot as usize).copied() else {
            return;
        };
        // Milestone 55 (BUG-096): a directional air strike or recon sweep flies the drag,
        // over the click; a drag under 1 m comes in from the caster's base.
        let flies_the_drag = crate::commanders::directional_air_strikes::doctrine_directional_air_strike(row).is_some()
            || crate::commanders::recon_flights::is_directional_recon_card(row);
        if !row.is_smoke_plane_run() && flies_the_drag {
            let (dx, dz) = (end.0 - start.0, end.1 - start.1);
            if dx * dx + dz * dz >= 1.0 {
                self.m55_call_directional(player_id, slot, start, dx.patan2(dz));
            } else {
                self.use_retail_commander_ability(player_id, slot, start.0, start.1);
            }
            return;
        }
        if !row.is_smoke_plane_run() {
            self.use_retail_commander_ability(player_id, slot, end.0, end.1);
            return;
        }
        if self.retail_ability_block(player_id, slot).is_some() {
            return;
        }
        // No vision needed; an HQ sector still refuses the run.
        let (mx, mz) = ((start.0 + end.0) * 0.5, (start.1 + end.1) * 0.5);
        if let Some(block) = self.retail_ability_target_block(player_id, slot, mx, mz) {
            self.push_ticker(mx, mz, block.ticker_text(), TickerKind::Bounce);
            return;
        }
        let Some(terms) = self.doctrine_terms(player_id, row) else {
            return;
        };
        {
            let p = &mut self.players[player_id as usize];
            p.resources.manpower -= terms.manpower;
            p.resources.munitions -= terms.munitions;
            p.resources.fuel -= terms.fuel;
            if terms.recharge_secs > 0.0 && !terms.is_passive {
                p.doctrine_cooldowns
                    .insert(row.rgd_path.to_string(), terms.recharge_secs);
            }
        }
        let name = self
            .stats
            .doctrine_ability(row.rgd_path)
            .map(|s| s.display_name.clone())
            .unwrap_or_else(|| row.name.to_string());
        self.launch_smoke_run(player_id, start, end, name);
    }

    /// Send a smoke-run plane along `start -> end` (clamped to [`SMOKE_RUN_MAX_LENGTH_M`];
    /// a click with no drag runs toward the map centre). Returns the aircraft id.
    pub fn launch_smoke_run(
        &mut self,
        player_id: PlayerId,
        start: (f32, f32),
        end: (f32, f32),
        name: String,
    ) -> u32 {
        let team = self.players.get(player_id as usize).map_or(0, |p| p.team);
        let mut start = start;
        let (mut dx, mut dz) = (end.0 - start.0, end.1 - start.1);
        let mut len = (dx * dx + dz * dz).sqrt();
        if len < 1.0 {
            // A plain click: fly from the player's side across the target, centred on it.
            let (hx, hz) = self
                .players
                .get(player_id as usize)
                .map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z));
            let (tx, tz) = (start.0 - hx, start.1 - hz);
            let tl = (tx * tx + tz * tz).sqrt().max(0.01);
            dx = tx / tl * SMOKE_RUN_MAX_LENGTH_M;
            dz = tz / tl * SMOKE_RUN_MAX_LENGTH_M;
            len = SMOKE_RUN_MAX_LENGTH_M;
            start = (start.0 - dx * 0.5, start.1 - dz * 0.5);
        }
        let k = (SMOKE_RUN_MAX_LENGTH_M / len).min(1.0);
        let end = (start.0 + dx * k, start.1 + dz * k);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let mut plane = ActiveAircraft {
            id,
            owner: player_id,
            team,
            mission: AircraftMission::SmokeRun,
            start_x: start.0,
            start_z: start.1,
            end_x: end.0,
            end_z: end.1,
            x: 0.0,
            z: 0.0,
            yaw: dx.patan2(dz),
            flown_m: -SMOKE_PLANE_APPROACH_M,
            speed_mps: SMOKE_PLANE_SPEED_MPS,
            sight_radius_m: SMOKE_PLANE_SIGHT_M,
            drops_done: 0,
            drops_total: SMOKE_RUN_DROPS,
            name: name.clone(),
        };
        let (px, pz) = plane.pos_at(plane.flown_m);
        plane.x = px;
        plane.z = pz;
        self.active_aircraft.push(plane);
        self.push_ticker(
            start.0,
            start.1,
            format!("{} INBOUND!", name.to_uppercase()),
            TickerKind::Xp,
        );
        id
    }

    /// Per tick: aircraft fly on, see around themselves and make their drops.
    pub(crate) fn step_aircraft(&mut self) {
        let mut smoke: Vec<(f32, f32)> = Vec::new();
        let mut sight: Vec<(TeamId, f32, f32, f32)> = Vec::new();
        for a in &mut self.active_aircraft {
            let step = a.speed_mps * SIM_DT;
            if let Some(flight) = self.m72.recon_flights.get_mut(&a.id) {
                flight.advance(a, step);
                sight.push((a.team, a.x, a.z, flight.reveal_radius_m));
                continue;
            }
            a.flown_m += step;
            let (x, z) = a.pos_at(a.flown_m);
            a.x = x;
            a.z = z;
            while a.drops_done < a.drops_total && a.flown_m >= a.drop_at(a.drops_done) {
                let (dx, dz) = a.pos_at(a.drop_at(a.drops_done));
                smoke.push((dx, dz));
                a.drops_done += 1;
            }
            // The forward sight cone, as its inscribed circle ahead of the plane.
            let (fx, fz) = (a.yaw.psin(), a.yaw.pcos());
            sight.push((
                a.team,
                x + fx * SMOKE_PLANE_SIGHT_AHEAD_M,
                z + fz * SMOKE_PLANE_SIGHT_AHEAD_M,
                a.sight_radius_m,
            ));
        }
        self.active_aircraft.retain(|a| a.flown_m < a.path_len());
        let flying = &self.active_aircraft;
        self.m72
            .recon_flights
            .retain(|id, _| flying.iter().any(|a| a.id == *id));
        let (hw, hh) = (self.playable_width * 0.5, self.playable_height * 0.5);
        for (team, x, z, r) in sight {
            // Nothing to lift beyond the map edge.
            if x.abs() > hw + r || z.abs() > hh + r {
                continue;
            }
            // Refreshed every tick and gone a tick later: the fog follows the plane and its
            // wake lingers ([`SimWorld::linger_expiring_recon`]).
            self.recon_reveals.push(ReconReveal {
                team,
                x,
                z,
                radius: r,
                remaining_secs: SIM_DT * 1.5,
            });
        }
        for (x, z) in smoke {
            let id = self.next_fx_id;
            self.next_fx_id += 1;
            self.smoke_clouds.push(SmokeCloud {
                id,
                x,
                z,
                radius: SMOKE_RUN_RADIUS_M,
                remaining_secs: SMOKE_RUN_SMOKE_SECS,
            });
        }
    }
}

// ---------------------------------------------------------------------------------------
// 8. US Forces and British base modules
// ---------------------------------------------------------------------------------------

/// Pending smoke shells of a base artillery smoke mission: `(seconds left, x, z, radius)`.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(crate) struct PendingSmokeShell {
    pub(crate) secs: f32,
    pub(crate) x: f32,
    pub(crate) z: f32,
    pub(crate) radius: f32,
}
