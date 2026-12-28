//! Reconnaissance flown by a plane: the ground is seen from the aircraft, not from the click.
//!
//! - A recon call sends an [`ActiveAircraft`] from the caller's side of the map over the
//!   target and out the other side. Each tick it lifts the fog right under itself
//!   ([`ReconReveal`] for a tick); what it leaves behind lingers for
//!   [`crate::FOW_LINGER_SECS`] ([`SimWorld::linger_expiring_recon`]).
//! - A loiter (`loiter_area_radius`, 60 s) does the same round and round the target before it
//!   flies on.
//! - Shot down ([`SimWorld::damage_aircraft`]), it sees no more.
//!
//! Flares, spies and radio intercepts have no plane and stay a [`ReconReveal`] at the target.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::doctrine::DoctrineAbility;
use crate::match_play::queued_orders::mix_u64;
use crate::*;

/// Recon aircraft cruise like the smoke run's Stuka (`target_attack_distance` 150 m in 3 s).
pub const RECON_PLANE_SPEED_MPS: f32 = SMOKE_PLANE_SPEED_MPS;
/// The plane is at least this far (m) out when it is called, 5 s from its target, and flies at
/// least as far past it.
pub const RECON_APPROACH_M: f32 = 250.0;
/// A call of at least this many seconds loiters; a shorter one is a single pass.
pub const RECON_LOITER_MIN_SECS: f32 = 30.0;
/// Share of a loiter's radius the plane circles at; it sees the rest from there. A lap of the
/// widest loiter (75 m) takes as long as its wake lingers, so the whole disc stays lit.
const LOITER_ORBIT_SHARE: f32 = 0.4;

/// What one recon plane sees, and how it circles. Keyed by [`ActiveAircraft::id`] in
/// [`crate::M72State::recon_flights`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ReconFlight {
    /// Metres around the point under the plane it lifts the fog.
    pub reveal_radius_m: f32,
    pub orbit: Option<ReconOrbit>,
}

/// Laps a loitering plane flies about its target, joined and left along its line.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ReconOrbit {
    pub x: f32,
    pub z: f32,
    pub radius_m: f32,
    /// Metres down the line ([`ActiveAircraft::flown_m`]) where the first lap begins.
    pub joins_at_m: f32,
    /// Radians flown round the target, and those still to fly.
    pub turned: f32,
    pub left: f32,
}

impl ReconFlight {
    /// Fly `a` on by `metres`: down its line, and round its target while laps are left.
    pub(crate) fn advance(&mut self, a: &mut ActiveAircraft, metres: f32) {
        let mut go = metres;
        let heading = (a.end_x - a.start_x).patan2(a.end_z - a.start_z);
        if let Some(o) = &mut self.orbit
            && o.left > 0.0
            && a.flown_m + go >= o.joins_at_m
        {
            go -= (o.joins_at_m - a.flown_m).max(0.0);
            a.flown_m = o.joins_at_m;
            let turn = (go / o.radius_m).min(o.left);
            o.left -= turn;
            o.turned += turn;
            go -= turn * o.radius_m;
            if o.left > 0.0 {
                let side = heading + o.turned - std::f32::consts::FRAC_PI_2;
                a.yaw = crate::wrap_angle(heading + o.turned);
                a.x = o.x + side.psin() * o.radius_m;
                a.z = o.z + side.pcos() * o.radius_m;
                return;
            }
        }
        a.flown_m += go;
        a.yaw = heading;
        (a.x, a.z) = a.pos_at(a.flown_m);
    }
}

/// Whether the recon card `row` sends a plane: flares and listening posts do not.
pub(crate) fn flies_recon(row: &DoctrineAbility) -> bool {
    let key = row.key();
    !["flare", "early_warning", "spy_network", "radio"]
        .iter()
        .any(|w| key.contains(w))
}

impl SimWorld {
    /// What aircraft `id` sees, when it is a recon plane.
    pub fn recon_flight(&self, id: u32) -> Option<&ReconFlight> {
        self.m72.recon_flights.get(&id)
    }

    /// Send a recon plane from `player_id`'s side over `(x, z)`: one pass that sees `radius`
    /// metres around itself, or, for [`RECON_LOITER_MIN_SECS`] and more, `secs` of laps that
    /// keep `radius` metres around the target in sight. Returns the aircraft id.
    pub fn launch_recon_flight(
        &mut self,
        player_id: PlayerId,
        (x, z): (f32, f32),
        radius: f32,
        secs: f32,
        name: String,
    ) -> u32 {
        self.launch_recon(player_id, (x, z), radius, (secs >= RECON_LOITER_MIN_SECS).then_some(secs), name)
    }

    /// [`Self::launch_recon_flight`] with the loiter time, if any, said outright.
    pub(crate) fn launch_recon(
        &mut self,
        player_id: PlayerId,
        (x, z): (f32, f32),
        radius: f32,
        loiter_secs: Option<f32>,
        name: String,
    ) -> u32 {
        let (team, hx, hz) = self
            .players
            .get(player_id as usize)
            .map_or((0, 0.0, 0.0), |p| (p.team, p.hq_x, p.hq_z));
        let (dx, dz) = (x - hx, z - hz);
        let d = dx.phypot(dz);
        let (ux, uz) = if d > 1.0 { (dx / d, dz / d) } else { (0.0, 1.0) };
        let yaw = ux.patan2(uz);
        let orbit_m = loiter_secs.map(|_| radius * LOITER_ORBIT_SHARE);
        let sees = radius - orbit_m.unwrap_or(0.0);
        // The line passes the target, or touches its circle.
        let side = yaw - std::f32::consts::FRAC_PI_2;
        let off = orbit_m.unwrap_or(0.0);
        let (cx, cz) = (x + side.psin() * off, z + side.pcos() * off);
        let (hw, hh) = (self.playable_width * 0.5, self.playable_height * 0.5);
        // Metres from the target to the border along a direction, and out of sight of it.
        let reach = |ux: f32, uz: f32| {
            let axis = |p: f32, u: f32, half: f32| {
                if u.abs() < 1.0e-3 {
                    f32::MAX
                } else {
                    (half * u.signum() - p) / u
                }
            };
            (axis(cx, ux, hw).min(axis(cz, uz, hh)).max(0.0) + sees).max(RECON_APPROACH_M)
        };
        let (back, on) = (reach(-ux, -uz), reach(ux, uz));
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let mut plane = ActiveAircraft {
            id,
            owner: player_id,
            team,
            mission: AircraftMission::SmokeRun,
            start_x: cx - ux * back,
            start_z: cz - uz * back,
            end_x: cx + ux * on,
            end_z: cz + uz * on,
            x: 0.0,
            z: 0.0,
            yaw,
            flown_m: SMOKE_PLANE_LEAD_IN_M,
            speed_mps: RECON_PLANE_SPEED_MPS,
            // It looks straight down (`ReconFlight::reveal_radius_m`), not ahead.
            sight_radius_m: 0.0,
            drops_done: 0,
            drops_total: 0,
            name,
        };
        (plane.x, plane.z) = plane.pos_at(plane.flown_m);
        self.active_aircraft.push(plane);
        let orbit = loiter_secs.zip(orbit_m).map(|(secs, r)| {
            let lap = std::f32::consts::TAU;
            let laps = (secs * RECON_PLANE_SPEED_MPS / (r * lap)).round().max(1.0);
            ReconOrbit {
                x,
                z,
                radius_m: r,
                joins_at_m: SMOKE_PLANE_LEAD_IN_M + back,
                turned: 0.0,
                left: laps * lap,
            }
        });
        self.m72.recon_flights.insert(
            id,
            ReconFlight {
                reveal_radius_m: sees,
                orbit,
            },
        );
        id
    }

    /// Hash of the planes in the air and what the recon ones see.
    pub(crate) fn hash_recon_flights(&self, h: &mut u64) {
        let f = |v: f32| u64::from(v.to_bits());
        for (id, r) in &self.m72.recon_flights {
            mix_u64(h, u64::from(*id) ^ f(r.reveal_radius_m) << 32);
            if let Some(o) = &r.orbit {
                mix_u64(h, f(o.turned) ^ f(o.left) << 32);
            }
        }
        for a in &self.active_aircraft {
            mix_u64(h, u64::from(a.id) ^ f(a.flown_m) << 32);
            mix_u64(h, f(a.x) ^ f(a.z) << 32);
        }
    }
}
