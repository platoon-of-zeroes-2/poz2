//! Reconnaissance flown by a plane: the ground is seen from the aircraft, not from the click.
//!
//! - A recon call sends an [`ActiveAircraft`] from the caller's side of the map over the
//!   target and out the other side; a sweep ([`DIRECTIONAL_RECON`]) flies the bearing it is
//!   given instead. Each tick it lifts the fog right under itself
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
/// Half the width (m) of the lane a recon plane sees on a pass: `sight_ext/sight_package`
/// `outer_radius` across its `cone_angle`. Retail looks 100 m ahead through 90 degrees
/// (`stuka_air_superiority_recon`), 120 degrees (`p47_recon`) or all round
/// (`typhoon_recon_plane_sweep`, `recon_hawker_typhoon_mp`); a sector that wide reaches
/// 100 m x sin(half the angle) to each side of the line it flies. The Il-2 and the Stuka of
/// Reconnaissance Overflight see 50 m through 90 degrees, and circle.
pub const STUKA_RECON_LANE_M: f32 = 70.7;
pub const P47_RECON_LANE_M: f32 = 86.6;
pub const TYPHOON_RECON_SIGHT_M: f32 = 100.0;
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

/// Recon sweeps retail aims with a second click for the bearing:
/// `ability_bag/ui_direction_requirement` is `directional` (the loiters' is not). Checked by
/// `live_directional_recon_matches_the_archive`.
pub const DIRECTIONAL_RECON: &[&str] = &[
    "stuka_aerial_superiority_recon",
    "luftwaffe_officer_recon_mp",
    "officer_recon_sweep",
    "major_quick_recon_run",
    "major_quick_recon_run_improved",
    UHU_RECON_STEM,
];
/// The Uhu half-track's Stuka sweep.
pub(crate) const UHU_RECON_STEM: &str = "stuka_half_track_recon_sweep";

/// Whether the squad ability `stem` is a recon sweep that takes a bearing
/// (`end` of [`SimCommand::ActivateSquadAbility`]; optional).
pub fn is_directional_recon(stem: &str) -> bool {
    DIRECTIONAL_RECON.contains(&stem)
}

/// The same for a commander card's row.
pub fn is_directional_recon_card(row: &DoctrineAbility) -> bool {
    row.abilities.iter().any(|a| is_directional_recon(a))
}

/// The bearing (radians, 0 toward +Z) from a first click, the tail, to a second, the nose.
/// `None` for two clicks on one spot.
pub fn bearing(tail: (f32, f32), nose: (f32, f32)) -> Option<f32> {
    let (dx, dz) = (nose.0 - tail.0, nose.1 - tail.1);
    (dx.is_finite() && dz.is_finite() && dx.phypot(dz) >= 1.0).then(|| dx.patan2(dz))
}

/// The line of a recon plane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReconPath {
    pub heading: f32,
    /// Where the plane appears and where it is gone, both off the map.
    pub entry: (f32, f32),
    pub exit: (f32, f32),
    /// Where the line crosses the border of the map.
    pub edge_in: (f32, f32),
    pub edge_out: (f32, f32),
    /// Metres from `entry` to the point flown over.
    pub back_m: f32,
}

/// The line over `over` along the unit vector `(ux, uz)` across a map of half extents
/// `(hw, hh)`, for a plane that sees `sees` metres.
pub fn recon_path(
    (hw, hh): (f32, f32),
    over: (f32, f32),
    (ux, uz): (f32, f32),
    sees: f32,
) -> ReconPath {
    // Metres to the border along a direction.
    let edge = |ux: f32, uz: f32| {
        let axis = |p: f32, u: f32, half: f32| {
            if u.abs() < 1.0e-3 {
                f32::MAX
            } else {
                (half * u.signum() - p) / u
            }
        };
        axis(over.0, ux, hw).min(axis(over.1, uz, hh)).max(0.0)
    };
    let (edge_back, edge_on) = (edge(-ux, -uz), edge(ux, uz));
    // Out of sight of the map, and far enough to be heard coming.
    let back = (edge_back + sees).max(RECON_APPROACH_M);
    let on = (edge_on + sees).max(RECON_APPROACH_M);
    ReconPath {
        heading: ux.patan2(uz),
        entry: (over.0 - ux * back, over.1 - uz * back),
        exit: (over.0 + ux * on, over.1 + uz * on),
        edge_in: (over.0 - ux * edge_back, over.1 - uz * edge_back),
        edge_out: (over.0 + ux * edge_on, over.1 + uz * edge_on),
        back_m: back,
    }
}

/// Where a recon plane is sent, and the bearing it flies over it on. Without one it comes
/// from the caller's base.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReconAim {
    pub at: (f32, f32),
    pub heading: Option<f32>,
}

impl From<(f32, f32)> for ReconAim {
    fn from(at: (f32, f32)) -> Self {
        Self { at, heading: None }
    }
}

/// Whether the recon card `row` sends a plane: flares and listening posts do not.
pub(crate) fn flies_recon(row: &DoctrineAbility) -> bool {
    let key = row.key();
    !["flare", "early_warning", "spy_network", "radio"]
        .iter()
        .any(|w| key.contains(w))
}

/// Metres the plane of recon card `row` sees round itself at least: the P-47 of the American
/// loiter outsees the circle it flies.
pub(crate) fn lane_of(row: &DoctrineAbility) -> f32 {
    if row.key() == "recon_loiter" {
        P47_RECON_LANE_M
    } else {
        0.0
    }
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
        self.launch_recon(player_id, (x, z), radius, 0.0, (secs >= RECON_LOITER_MIN_SECS).then_some(secs), name)
    }

    /// [`Self::launch_recon_flight`] with the loiter time, if any, said outright. The plane
    /// itself sees at least `lane` metres round itself, however small the circle it flies.
    /// Aimed at a bare point it comes from the caller's base; a [`ReconAim`] can carry the
    /// bearing to fly over the point on.
    pub(crate) fn launch_recon(
        &mut self,
        player_id: PlayerId,
        aim: impl Into<ReconAim>,
        radius: f32,
        lane: f32,
        loiter_secs: Option<f32>,
        name: String,
    ) -> u32 {
        let ReconAim { at: (x, z), heading } = aim.into();
        let team = self.players.get(player_id as usize).map_or(0, |p| p.team);
        let (ux, uz) = self.recon_line(player_id, (x, z), heading);
        let yaw = ux.patan2(uz);
        let orbit_m = loiter_secs.map(|_| radius * LOITER_ORBIT_SHARE);
        let sees = (radius - orbit_m.unwrap_or(0.0)).max(lane);
        // The line passes the target, or touches its circle.
        let side = yaw - std::f32::consts::FRAC_PI_2;
        let off = orbit_m.unwrap_or(0.0);
        let over = (x + side.psin() * off, z + side.pcos() * off);
        let half = (self.playable_width * 0.5, self.playable_height * 0.5);
        let path = recon_path(half, over, (ux, uz), sees);
        let id = self.next_fx_id;
        self.next_fx_id += 1;
        let mut plane = ActiveAircraft {
            id,
            owner: player_id,
            team,
            mission: AircraftMission::SmokeRun,
            start_x: path.entry.0,
            start_z: path.entry.1,
            end_x: path.exit.0,
            end_z: path.exit.1,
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
                joins_at_m: SMOKE_PLANE_LEAD_IN_M + path.back_m,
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

    /// The unit vector a recon plane of `player_id` flies over `at` along: `heading`, else
    /// from the caller's base.
    fn recon_line(&self, player_id: PlayerId, at: (f32, f32), heading: Option<f32>) -> (f32, f32) {
        if let Some(h) = heading.filter(|h| h.is_finite()) {
            return (h.psin(), h.pcos());
        }
        let (hx, hz) = self
            .players
            .get(player_id as usize)
            .map_or((0.0, 0.0), |p| (p.hq_x, p.hq_z));
        let (dx, dz) = (at.0 - hx, at.1 - hz);
        let d = dx.phypot(dz);
        if d > 1.0 { (dx / d, dz / d) } else { (0.0, 1.0) }
    }

    /// Whether commander slot `slot` of `player_id` is a recon sweep aimed with a second
    /// click ([`SimCommand::CallOffMapDirectional`]; without one, a plain
    /// [`SimCommand::UseRetailCommanderAbility`]).
    pub fn ability_is_directional_recon(&self, player_id: PlayerId, slot: u8) -> bool {
        self.active_retail_commander(player_id)
            .and_then(|c| c.doctrine().get(slot as usize).copied())
            .is_some_and(is_directional_recon_card)
    }

    /// The line a recon sweep called over `tail` would fly, for a preview: `edge_in` and
    /// `edge_out` are where it crosses the border of the map.
    pub fn recon_call_path(
        &self,
        player_id: PlayerId,
        tail: (f32, f32),
        heading: Option<f32>,
    ) -> ReconPath {
        let half = (self.playable_width * 0.5, self.playable_height * 0.5);
        recon_path(half, tail, self.recon_line(player_id, tail, heading), 0.0)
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
