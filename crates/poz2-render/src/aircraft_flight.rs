//! How the planes of a call fly.
//!
//! Retail's attack planes come straight at their target in a shallow dive: the guns open 100
//! to 250 m out (`target_attack_distance`), the plane passes 10 to 18 m over the target
//! (`preferred_height_dive`) and climbs away. The client took `flight_ext/speed` for metres a
//! second (retail writes km/h), so a strike was gone in half a second; it flew them above the
//! camera's own height, let every bump of the ground shake them, and had the planes of a
//! patrol appear out of the empty air on their circle and vanish from it again.
//!
//! This is what they share: retail's numbers ([`Flight`]), height and lean with some weight
//! ([`Trim`]) over the ground and the roofs ([`Skyline`]), and the pilot of a patrol
//! ([`Pilot`]), who flies in from out of sight, attacks when the sim has him attack, comes
//! round for the next run or circles, and goes home.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use poz2_sim::commanders::loiter_strikes::{loiter_strike, LoiterStrike, P47_ROCKET_LOITER};
use poz2_sim::commanders::commander_cards::{air_plan, Hunts};
use poz2_sim::{SIM_DT, SimWorld};

use crate::soldier_pose::damp;
use crate::props::PropMeshBounds;

// ---------------------------------------------------------------------------------------
// The aircraft
// ---------------------------------------------------------------------------------------

/// How an aircraft flies: `flight_ext` of its retail entity, and the
/// `target_attack_distance` of the ability that sends it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Flight {
    /// Over the ground (m/s).
    pub speed: f32,
    /// Height (m) coming in, over its target, and going home.
    pub approach: f32,
    pub dive: f32,
    pub exit: f32,
    /// How far (m) before its target it opens fire.
    pub reach: f32,
}

const fn flight(kmh: f32, approach: f32, dive: f32, exit: f32, reach: f32) -> Flight {
    Flight { speed: kmh / 3.6, approach, dive, exit, reach }
}

/// By `attrib/sbps` stem. The reach of a plane that only looks is never asked for.
pub(crate) const FLIGHTS: &[(&str, Flight)] = &[
    // The directional strikes.
    ("il-2_stumovik_strafing_run_mp", flight(160.0, 15.0, 15.0, 18.0, 200.0)),
    ("il-2_stumovik_squad_advanced_mp", flight(160.0, 15.0, 15.0, 18.0, 225.0)),
    ("il-2_stumovik_squad_rocket_strafe_mp", flight(160.0, 15.0, 15.0, 18.0, 225.0)),
    ("il-2_sturmovik_rocket_squad_mp", flight(145.0, 80.0, 50.0, 60.0, 100.0)),
    ("il-2_sturmovik_anti_tank_bomb_squad_mp", flight(175.0, 60.0, 10.0, 15.0, 100.0)),
    ("stuka_ground_attack_squad", flight(185.0, 30.0, 18.0, 18.0, 225.0)),
    ("stuka_ground_attack_squad_officer_mp", flight(185.0, 30.0, 18.0, 18.0, 225.0)),
    ("stuka_ground_anti_tank_squad_superiority", flight(150.0, 40.0, 18.0, 18.0, 225.0)),
    ("stuka_ground_fragmentation_squad", flight(275.0, 25.0, 18.0, 18.0, 150.0)),
    ("stuka_incendiary_bomb_squad", flight(175.0, 25.0, 18.0, 18.0, 100.0)),
    ("tactical_bomber_heinkel_mp", flight(175.0, 80.0, 80.0, 100.0, 200.0)),
    ("p47_strafes", flight(200.0, 15.0, 15.0, 18.0, 250.0)),
    // The patrols.
    ("strafe_hawker_typhoon_mp", flight(175.0, 26.0, 15.0, 70.0, 225.0)),
    ("rocket_hawker_typhoon_mp", flight(140.0, 26.0, 15.0, 70.0, 225.0)),
    ("stuka_ground_anti_tank_squad", flight(185.0, 40.0, 18.0, 18.0, 225.0)),
    ("il-2_stumovik_squad_mp", flight(185.0, 15.0, 15.0, 18.0, 225.0)),
    ("stuka_ground_attack_west_germans_squad", flight(185.0, 30.0, 18.0, 18.0, 100.0)),
    ("stuka_ground_attack_squad_sector_assault_mp", flight(185.0, 80.0, 15.0, 40.0, 225.0)),
    ("hawker_typhoon_air_superiority_mp", flight(200.0, 15.0, 15.0, 18.0, 225.0)),
    ("p47_rockets", flight(140.0, 26.0, 15.0, 40.0, 200.0)),
    ("tactical_bombers", flight(175.0, 80.0, 80.0, 100.0, 100.0)),
    ("tactical_bombers_accurate", flight(175.0, 80.0, 80.0, 100.0, 100.0)),
    // Reconnaissance and smoke.
    ("il-2_sturmovik_recon_squad_mp", flight(175.0, 18.0, 15.0, 40.0, 0.0)),
    ("p47_recon", flight(125.0, 18.0, 15.0, 40.0, 0.0)),
    ("stuka_air_cap_squad", flight(175.0, 18.0, 15.0, 40.0, 0.0)),
    ("recon_hawker_typhoon_mp", flight(175.0, 26.0, 15.0, 70.0, 0.0)),
    ("il-2_sturmovik_mark_vehicle_squad_mp", flight(175.0, 26.0, 15.0, 70.0, 0.0)),
    ("stuka_smoke_squad", flight(175.0, 60.0, 10.0, 15.0, 150.0)),
];

pub(crate) fn flight_of(squad: &str) -> Option<&'static Flight> {
    FLIGHTS.iter().find(|(s, _)| *s == squad).map(|(_, f)| f)
}

/// `flight_ext/speed` in m/s. The sim hands on retail's figure, 100 to 275 km/h; anything a
/// plane could fly in m/s is taken as it is.
pub(crate) fn metres_a_second(speed: f32) -> f32 {
    if speed > 90.0 { speed / 3.6 } else { speed }
}

/// Seconds a round takes to its impact from a plane that is still `short_by` m short of it
/// when it lands, at `mps` m/s: the plane flies on behind its round.
pub(crate) fn secs_ahead_of_plane(short_by: f32, plane_mps: f32, mps: f32) -> f32 {
    short_by / (mps - plane_mps).max(1.0)
}

/// `0` to `1` as `t` goes from `0` to `1`, without a corner.
pub(crate) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Metres short of the target at which a plane has dived to the height of its run, and at
/// which it starts to (`distance_to_dive`).
const DIVE_DONE_M: f32 = 50.0;
const DIVE_FROM_M: f32 = 225.0;
/// Metres past the target over which it climbs away.
const CLIMB_FROM_M: f32 = 10.0;
const CLIMB_DONE_M: f32 = 140.0;

/// #48: metres a plane comes in and circles over what its retail entity asks for (`flight_ext/
/// preferred_height_approach`), so that it stands clear of the ground it flies over. On purpose
/// not retail's. The run keeps retail's own height, which its guns and bombs are timed
/// by, and much more than this puts a plane over the camera, which never looks up.
pub(crate) const CRUISE_LIFT_M: f32 = 3.0;

impl Flight {
    /// Height (m) over the ground `along` m past the target (negative on the way in), climbing
    /// to `after` once it is by.
    pub(crate) fn height(&self, along: f32, after: f32) -> f32 {
        if along <= 0.0 {
            let up = smooth((-along - DIVE_DONE_M) / (DIVE_FROM_M - DIVE_DONE_M));
            self.dive + (self.approach + CRUISE_LIFT_M - self.dive) * up
        } else {
            self.dive + (after - self.dive) * smooth((along - CLIMB_FROM_M) / (CLIMB_DONE_M - CLIMB_FROM_M))
        }
    }

    /// Height (m) of its circle: as it approaches, below the camera and clear of the trees.
    pub(crate) fn circling(&self) -> f32 {
        self.approach.clamp(18.0, 32.0) + CRUISE_LIFT_M
    }
}

// ---------------------------------------------------------------------------------------
// Height
// ---------------------------------------------------------------------------------------

/// The tops of the map's houses and trees, by squares of the ground.
#[derive(Resource, Debug, Default)]
pub(crate) struct Skyline {
    tops: HashMap<(i32, i32), f32>,
}

const SQUARE_M: f32 = 8.0;
/// Half a wing.
const WING_M: f32 = 4.0;

impl Skyline {
    pub(crate) fn of(bounds: &PropMeshBounds) -> Self {
        let mut sky = Self::default();
        for b in bounds.by_entity.values() {
            let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            for i in 0..8 {
                let pick = |bit: i32, min: f32, max: f32| if i & bit == 0 { min } else { max };
                let corner = Vec3::new(pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z));
                let p = b.transform.transform_point(corner);
                (lo, hi) = (lo.min(p), hi.max(p));
            }
            sky.raise(lo, hi);
        }
        sky
    }

    /// Something standing from `lo` to `hi`. Walls, wires and poles are nothing to a plane, and
    /// a box as big as a hill is a backdrop's.
    fn raise(&mut self, lo: Vec3, hi: Vec3) {
        let size = hi - lo;
        let wide = size.x.min(size.z);
        if !(4.0..=30.0).contains(&size.y) || wide < 3.0 || size.x.max(size.z) > 120.0 {
            return;
        }
        let square = |v: f32| (v / SQUARE_M).floor() as i32;
        for i in square(lo.x - WING_M)..=square(hi.x + WING_M) {
            for k in square(lo.z - WING_M)..=square(hi.z + WING_M) {
                let top = self.tops.entry((i, k)).or_insert(f32::MIN);
                *top = top.max(hi.y);
            }
        }
    }

    /// Height in the world of the highest thing on the square of `at`.
    pub(crate) fn top(&self, at: Vec2) -> Option<f32> {
        self.tops.get(&((at.x / SQUARE_M).floor() as i32, (at.y / SQUARE_M).floor() as i32)).copied()
    }
}

/// Keep the [`Skyline`] with the map.
pub(crate) fn raise_skyline(bounds: Option<Res<PropMeshBounds>>, mut sky: ResMut<Skyline>) {
    match bounds {
        Some(b) if b.is_changed() => *sky = Skyline::of(&b),
        None if !sky.tops.is_empty() => *sky = Skyline::default(),
        _ => {}
    }
}

/// `lowest_height_above_ground` and `lowest_height_above_buildings` of every retail aircraft.
const OVER_GROUND_M: f32 = 8.0;
const OVER_ROOF_M: f32 = 4.0;
/// How steeply (m a metre) a plane climbs to clear something, and how far (m) before it it is
/// up there.
const CLIMB_SLOPE: f32 = 0.3;
const EARLY_M: f32 = 16.0;

/// How fast (1/s) a plane answers. It lags a steady climb by [`ANSWER_SECS`], and is told
/// that much ahead.
const ANSWER_RATE: f32 = 2.5;
pub(crate) const ANSWER_SECS: f32 = 2.0 / ANSWER_RATE;
/// The most a plane is told to climb and to dive in a second (m), however far it has to go.
const MOST_CLIMB_MPS: f32 = 25.0;
const MOST_DIVE_MPS: f32 = 32.0;

/// Height in the world that a plane at `at`, flying `going` (m/s), is told to keep: `height`
/// over the lie of the land, and clear of whatever stands in its way.
pub(crate) fn told_height(world: &SimWorld, sky: Option<&Skyline>, at: Vec2, going: Vec2, height: f32) -> f32 {
    let dir = going.normalize_or_zero();
    let ahead = at + going * ANSWER_SECS;
    let (mut land, mut least, mut n) = (0.0, f32::MIN, 0.0);
    for k in -5..=8 {
        let off = k as f32 * SQUARE_M;
        let p = ahead + dir * off;
        let y = world.surface_at(p.x, p.y);
        let down = CLIMB_SLOPE * (off.abs() - EARLY_M).max(0.0);
        least = least.max(y + OVER_GROUND_M - down);
        if let Some(top) = sky.and_then(|s| s.top(p)) {
            least = least.max(top + OVER_ROOF_M - down);
        }
        land += y;
        n += 1.0;
    }
    (land / n + height).max(least)
}

/// A plane's height in the world and its lean, which follow what it is told with some weight.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Trim {
    pub y: f32,
    /// The height it is making for at the moment.
    told: f32,
    climb: f32,
    /// Lean (rad): positive dips the wing on local +X.
    pub lean: f32,
    rolling: f32,
}

impl Trim {
    pub(crate) fn at(y: f32, lean: f32) -> Self {
        Self { y, told: y, lean, ..default() }
    }

    /// `secs` on, told to fly at `y` and lean by `lean`. A jump in time starts afresh.
    pub(crate) fn follow(&mut self, y: f32, lean: f32, secs: f32) {
        if !(0.0..0.6).contains(&secs) {
            *self = Self::at(y, lean);
            return;
        }
        let told = self.told + (y - self.told).clamp(-MOST_DIVE_MPS * secs, MOST_CLIMB_MPS * secs);
        let off = Vec3::new(self.y - told, self.lean - lean, 0.0);
        let (off, going) = damp(off, Vec3::new(self.climb, self.rolling, 0.0), ANSWER_RATE, secs);
        *self = Self { y: told + off.x, told, climb: going.x, lean: lean + off.y, rolling: going.y };
    }

    /// The plane's turn (model +Z on the nose), flying `speed` m/s on `heading`.
    pub(crate) fn rotation(&self, heading: f32, speed: f32) -> Quat {
        attitude(heading, self.climb / speed.max(1.0), self.lean)
    }
}

/// The turn of a plane on `heading` that climbs `slope` m a metre and leans by `lean`.
pub(crate) fn attitude(heading: f32, slope: f32, lean: f32) -> Quat {
    Quat::from_rotation_y(heading) * Quat::from_rotation_x(-slope.atan()) * Quat::from_rotation_z(-lean)
}

/// Most a plane leans into a turn (rad), and how much a turn of 1 rad/s makes it.
pub(crate) const MOST_LEAN_RAD: f32 = 0.6;
const LEAN_A_RAD_PER_SEC: f32 = 0.55;

/// The lean of a plane whose heading grows by `turning` rad/s.
pub(crate) fn lean_into(turning: f32) -> f32 {
    (turning * LEAN_A_RAD_PER_SEC).clamp(-MOST_LEAN_RAD, MOST_LEAN_RAD)
}

// ---------------------------------------------------------------------------------------
// Ways
// ---------------------------------------------------------------------------------------

/// The way a heading points (`atan2(dx, dz)`, the sim's convention), as (x, z).
pub(crate) fn dir(heading: f32) -> Vec2 {
    Vec2::new(heading.sin(), heading.cos())
}

/// The side a growing heading turns to.
fn side(heading: f32) -> Vec2 {
    Vec2::new(heading.cos(), -heading.sin())
}

/// A place, and the way it is passed.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fix {
    at: Vec2,
    heading: f32,
}

/// A stretch of a way: straight, or round a circle.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Leg {
    from: Fix,
    /// Rad the heading grows by in a metre.
    curve: f32,
    metres: f32,
}

impl Leg {
    fn after(&self, s: f32) -> Fix {
        let Fix { at, heading } = self.from;
        let turned = self.curve * s;
        let to = heading + turned;
        let moved = if turned.abs() < 1.0e-3 {
            dir(heading + turned * 0.5) * s
        } else {
            Vec2::new(heading.cos() - to.cos(), to.sin() - heading.sin()) / self.curve
        };
        Fix { at: at + moved, heading: to }
    }

    fn end(&self) -> Fix {
        self.after(self.metres)
    }
}

/// How far (rad) it is from heading `a` to `b`, turning to `way` (`1` or `-1`).
fn round_to(a: f32, b: f32, way: f32) -> f32 {
    let r = (way * (b - a)).rem_euclid(TAU);
    // Next to a full circle is next to nothing.
    if r > TAU - 1.0e-3 { 0.0 } else { r }
}

fn length(legs: &[Leg]) -> f32 {
    legs.iter().map(|l| l.metres).sum()
}

/// The shortest way from `a` to `b` of a turn, a straight and a turn, both of `radius`.
fn way(a: Fix, b: Fix, radius: f32) -> [Leg; 3] {
    let turn = |from: Fix, to: f32, s: f32| Leg { from, curve: s / radius, metres: radius * round_to(from.heading, to, s) };
    let mut best = [Leg { from: a, curve: 0.0, metres: f32::MAX }; 3];
    for (s1, s2) in [(1.0, 1.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0)] {
        // The straight touches both circles.
        let between = (b.at + side(b.heading) * s2 * radius) - (a.at + side(a.heading) * s1 * radius);
        let (apart, across) = (between.length(), (s2 - s1) * radius);
        if apart < across.abs() {
            continue;
        }
        let heading = if apart < 1.0e-3 { a.heading } else { between.x.atan2(between.y) - (across / apart).asin() };
        let first = turn(a, heading, s1);
        let straight = Leg { from: first.end(), curve: 0.0, metres: (apart * apart - across * across).max(0.0).sqrt() };
        let last = turn(straight.end(), b.heading, s2);
        let legs = [first, straight, last];
        if best[0].metres == f32::MAX || length(&legs) < length(&best) {
            best = legs;
        }
    }
    best
}

/// A way from `a` to `b` of `metres`, if there is one that long: straight on for as long as
/// there is time to spare, and then round.
fn way_of(a: Fix, b: Fix, radius: f32, metres: f32) -> Vec<Leg> {
    let by_way_of = |on: f32| {
        let ahead = Leg { from: a, curve: 0.0, metres: on };
        let rest = way(ahead.end(), b, radius);
        [ahead, rest[0], rest[1], rest[2]]
    };
    let (mut lo, mut hi) = (0.0, metres.max(0.0));
    if length(&by_way_of(0.0)) < metres {
        for _ in 0..24 {
            let on = (lo + hi) * 0.5;
            if length(&by_way_of(on)) < metres { lo = on } else { hi = on }
        }
    }
    by_way_of(lo).into_iter().filter(|l| l.metres > 1.0e-3).collect()
}

/// A turn of `radius` toward `spot` and straight on to it, if it is not too near for that.
fn way_through(a: Fix, spot: Vec2, radius: f32) -> Option<[Leg; 2]> {
    let off = (spot - a.at).normalize_or_zero();
    let s = if off.dot(side(a.heading)) >= 0.0 { 1.0 } else { -1.0 };
    let between = spot - (a.at + side(a.heading) * s * radius);
    let apart = between.length();
    if apart <= radius {
        return None;
    }
    let heading = between.x.atan2(between.y) + (s * radius / apart).asin();
    let turn = Leg { from: a, curve: s / radius, metres: radius * round_to(a.heading, heading, s) };
    Some([turn, Leg { from: turn.end(), curve: 0.0, metres: (apart * apart - radius * radius).sqrt() }])
}

/// A way and its timetable.
#[derive(Debug, Clone, PartialEq)]
struct Course {
    legs: Vec<Leg>,
    /// What it goes on with after the last of them.
    beyond: Leg,
    /// When it begins and ends, and how fast (m/s) it is flown then.
    from: f32,
    to: f32,
    v0: f32,
    v1: f32,
}

/// Where a plane is over the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Flown {
    pub at: Vec2,
    pub heading: f32,
    pub speed: f32,
    /// Rad/s its heading grows by.
    pub turning: f32,
}

impl Course {
    /// Straight through `fix`, passed at `t`.
    fn straight(at: Vec2, heading: f32, t: f32, speed: f32) -> Self {
        let beyond = Leg { from: Fix { at, heading }, curve: 0.0, metres: f32::MAX };
        Self { legs: Vec::new(), beyond, from: t, to: t, v0: speed, v1: speed }
    }

    /// `legs` from `now`, which is at `t`, in `secs` seconds, then on with `curve`.
    fn along(now: &Flown, t: f32, legs: Vec<Leg>, secs: f32, speed: f32, curve: f32) -> Self {
        let from = legs.last().map_or(Fix { at: now.at, heading: now.heading }, Leg::end);
        let beyond = Leg { from, curve, metres: f32::MAX };
        Self { legs, beyond, from: t, to: t + secs, v0: now.speed, v1: speed }
    }

    fn at(&self, t: f32) -> Flown {
        let secs = self.to - self.from;
        let (mut s, mut speed, mut leg) = (self.v1 * (t - self.to), self.v1, &self.beyond);
        if t < self.to && secs > 0.0 && !self.legs.is_empty() {
            // The speed goes from the one to the other without a jump, and the way is done in time.
            let (u, all) = (((t - self.from) / secs).max(0.0), length(&self.legs));
            let (u2, u3) = (u * u, u * u * u);
            s = secs * (self.v0 * (u3 - 2.0 * u2 + u) + self.v1 * (u3 - u2)) + all * (3.0 * u2 - 2.0 * u3);
            speed = self.v0 * (3.0 * u2 - 4.0 * u + 1.0) + self.v1 * (3.0 * u2 - 2.0 * u) + all / secs * 6.0 * (u - u2);
            for l in &self.legs {
                leg = l;
                if s <= l.metres {
                    break;
                }
                s -= l.metres;
            }
        }
        let fix = leg.after(s);
        Flown { at: fix.at, heading: fix.heading, speed, turning: speed * leg.curve }
    }
}

// ---------------------------------------------------------------------------------------
// The pilots of a patrol
// ---------------------------------------------------------------------------------------

/// Speed (m/s) at which the sim takes a plane round its circle.
const RING_MPS: f32 = P47_ROCKET_LOITER.orbit_speed_mps;
/// Radius (m) a plane turns with (retail's `flight_max_turning_degree`: 40 to 100 m).
const TURN_M: f32 = 40.0;
/// Seconds before it opens fire that a plane comes into sight, 400 m out.
const SEEN_SECS: f32 = 4.0;
/// Metres it is lined up for before it opens fire.
const LINED_UP_M: f32 = 30.0;
/// Seconds it flies straight on once it is over its target.
const PAST_SECS: f32 = 0.5;
/// Seconds before an attack from the circle that it turns in.
const TURN_IN_SECS: f32 = 1.2;
/// With less than this (s) left it goes home and does not circle first.
const LAP_SECS: f32 = 8.0;
/// Seconds on its way home after which it is out of sight.
const HOME_SECS: f32 = 7.0;

/// What the sim has in store for one plane of a patrol.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Orders {
    centre: Vec2,
    /// Radius (m) of its circle.
    ring: f32,
    /// Strike seconds of the tick, and those between which it is on station.
    now: f32,
    arrive: f32,
    leave: f32,
    /// When it attacks next, if it does.
    next: Option<f32>,
    /// Where on the circle it is (rad).
    orbit: f32,
    /// Whom it would attack now.
    prey: Option<Vec2>,
}

impl Orders {
    pub(crate) fn of(world: &SimWorld, l: &LoiterStrike, plane: usize) -> Option<Self> {
        let p = l.planes.get(plane)?;
        let (radius, hunts) = match air_plan(&l.ability) {
            Some(plan) => (plan.radius, plan.sorties.get(plane)?.hunts),
            None => (loiter_strike(&l.ability)?.radius_m, Hunts::Vehicles),
        };
        let centre = Vec2::new(l.x, l.z);
        // As the sim looks for it (`m72_air_pass`).
        let prey = match hunts {
            Hunts::Point => Some(centre),
            hunts => world
                .squads
                .values()
                .filter(|s| s.team != l.team && s.models > 0 && s.boarded_in.is_none())
                .filter(|s| match hunts {
                    Hunts::Infantry => !s.role.is_vehicle(),
                    Hunts::Vehicles => s.role.is_vehicle(),
                    _ => true,
                })
                .map(|s| (Vec2::new(s.x, s.z), s.id))
                .filter(|(at, _)| at.distance_squared(centre) <= radius * radius)
                .min_by(|a, b| {
                    a.0.distance_squared(centre).total_cmp(&b.0.distance_squared(centre)).then(a.1.cmp(&b.1))
                })
                .map(|(at, _)| at),
        };
        Some(Self {
            centre,
            ring: radius * 0.8,
            now: l.elapsed_secs,
            arrive: p.arrive_secs,
            leave: p.leave_secs,
            next: (p.attacks_left > 0 && p.next_attack_secs < p.leave_secs).then_some(p.next_attack_secs),
            orbit: p.orbit,
            prey,
        })
    }

    /// Where on its circle the sim has it at `t`. It stands still until it is on station.
    fn on_ring(&self, t: f32) -> Fix {
        let flown = |t: f32| if t < self.arrive { 0.0 } else { t - self.arrive + SIM_DT };
        let orbit = self.orbit + RING_MPS / self.ring * (flown(t) - flown(self.now));
        Fix { at: self.centre + dir(orbit) * self.ring, heading: orbit + FRAC_PI_2 }
    }

    /// The heading of an attack on `prey` at `t`: the sim's line of fire starts on the circle.
    fn line(&self, t: f32, prey: Vec2) -> f32 {
        let d = prey - self.on_ring(t).at;
        d.x.atan2(d.y)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Errand {
    /// At its target: over it at `over`, its guns open at `opens`.
    Run { opens: f32, over: f32 },
    /// Round and round, where the sim has it.
    Circle,
    Home { since: f32 },
}

/// Who flies a plane of a patrol.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pilot {
    flight: Flight,
    errand: Errand,
    course: Course,
    /// When he last made a plan, and for what target.
    planned: f32,
    aim: Vec2,
    trim: Trim,
    t: f32,
}

impl Pilot {
    /// The plane with `orders` at strike second `t`: on its way in, or on its circle if it has
    /// been there for a while. `None` while it is still out of sight, and when it has left.
    pub(crate) fn new(orders: &Orders, flight: Flight, t: f32) -> Option<Self> {
        if t < orders.arrive - SEEN_SECS || t >= orders.leave {
            return None;
        }
        let aim = orders.prey.unwrap_or(orders.centre);
        let (errand, course) = if t < orders.arrive + PAST_SECS {
            let (opens, heading) = (orders.arrive, orders.line(orders.arrive, aim));
            let over = opens + flight.reach / flight.speed;
            (Errand::Run { opens, over }, Course::straight(aim, heading, over, flight.speed))
        } else {
            let at = orders.on_ring(t);
            let mut course = Course::straight(at.at, at.heading, t, RING_MPS);
            course.beyond.curve = 1.0 / orders.ring;
            (Errand::Circle, course)
        };
        // Its first height is the one it is told: it was never anywhere else.
        Some(Self { flight, errand, course, planned: t, aim, trim: default(), t: f32::NEG_INFINITY })
    }

    pub(crate) fn flown(&self, t: f32) -> Flown {
        self.course.at(t)
    }

    /// Whether it circles, as the sim has it.
    #[cfg(test)]
    pub(crate) fn circles(&self) -> bool {
        self.errand == Errand::Circle
    }

    /// Whether it is on its way home, and out of sight by `t`.
    pub(crate) fn is_gone(&self, t: f32) -> bool {
        matches!(self.errand, Errand::Home { since } if t > since + HOME_SECS)
    }

    /// Whether time went backwards for it (a replay wound back).
    pub(crate) fn is_ahead_of(&self, t: f32) -> bool {
        t < self.t - 0.5
    }

    /// Think again at `t`. `fell`: the middle of the rounds it has just been given to fire.
    pub(crate) fn think(&mut self, orders: &Orders, t: f32, fell: Option<Vec2>) {
        if matches!(self.errand, Errand::Home { .. }) {
            return;
        }
        if let Some(spot) = fell {
            self.turn_on(spot, t);
            return;
        }
        match self.errand {
            Errand::Run { over, .. } if t > over + PAST_SECS => {
                let again = orders.next.zip(orders.prey).is_some_and(|(next, prey)| self.attack(orders, prey, next, t));
                if !again {
                    if orders.leave - t > LAP_SECS { self.circle(orders, t) } else { self.go_home(t) }
                }
            }
            // The target moved, or is another one now.
            Errand::Run { opens, .. } if opens - t > 1.5 && t - self.planned > 1.0 => {
                if let Some(prey) = orders.prey.filter(|p| p.distance(self.aim) > 8.0) {
                    self.planned = t;
                    self.run(orders, prey, opens, t);
                }
            }
            Errand::Circle if t >= orders.leave => self.go_home(t),
            Errand::Circle => {
                if let (Some(next), Some(prey)) = (orders.next, orders.prey) {
                    if next - t <= TURN_IN_SECS {
                        self.turn_on(prey, t);
                    } else if t - self.planned > 0.5 {
                        self.planned = t;
                        self.attack(orders, prey, next, t);
                    }
                }
            }
            _ => {}
        }
    }

    /// Without orders (the sim is done with the patrol): finish the run and go home.
    pub(crate) fn finish(&mut self, t: f32) {
        match self.errand {
            Errand::Run { over, .. } if t <= over + PAST_SECS => {}
            Errand::Home { .. } => {}
            _ => self.go_home(t),
        }
    }

    /// Make for `prey`, which the sim attacks at `next`: with a run of its own if there is time
    /// for one, else once round and over it. `false`: there is no time for that either.
    fn attack(&mut self, orders: &Orders, prey: Vec2, next: f32, t: f32) -> bool {
        self.run(orders, prey, next, t) || self.come_round(prey, next, t)
    }

    /// Straight on, round, and over `prey` when a run that opens fire at `opens` would be.
    fn come_round(&mut self, prey: Vec2, opens: f32, t: f32) -> bool {
        let (now, speed) = (self.flown(t), self.flight.speed);
        let over = opens + self.flight.reach / speed;
        let metres = speed * (over - t);
        let by_way_of = |on: f32| {
            let ahead = Leg { from: Fix { at: now.at, heading: now.heading }, curve: 0.0, metres: on };
            way_through(ahead.end(), prey, TURN_M).map(|[turn, back]| [ahead, turn, back])
        };
        let (mut lo, mut hi) = (0.0, metres.max(0.0));
        for _ in 0..24 {
            let on = (lo + hi) * 0.5;
            if by_way_of(on).is_none_or(|legs| length(&legs) < metres) { lo = on } else { hi = on }
        }
        let Some(legs) = by_way_of(lo).or_else(|| by_way_of(hi)) else { return false };
        if !(0.8..1.15).contains(&(length(&legs) / metres.max(1.0))) {
            return false;
        }
        self.course = Course::along(&now, t, legs.to_vec(), over - t, speed, 0.0);
        self.errand = Errand::Run { opens, over };
        (self.planned, self.aim) = (t, prey);
        true
    }

    /// Fly out and round for a run at `prey` that opens fire at `opens`, from as far off as
    /// there is time for. `false`: there is none.
    fn run(&mut self, orders: &Orders, prey: Vec2, opens: f32, t: f32) -> bool {
        let (now, speed) = (self.flown(t), self.flight.speed);
        let secs = opens - t - LINED_UP_M / speed;
        if secs < 1.0 {
            return false;
        }
        let heading = orders.line(opens, prey);
        for share in [1.0, 0.8, 0.6, 0.45] {
            let reach = self.flight.reach * share;
            let start = Fix { at: prey - dir(heading) * (reach + LINED_UP_M), heading };
            let legs = way_of(Fix { at: now.at, heading: now.heading }, start, TURN_M, speed * secs);
            // A little haste is no harm.
            if !(0.7..1.15).contains(&(length(&legs) / (speed * secs))) {
                continue;
            }
            self.course = Course::along(&now, t, legs, secs, speed, 0.0);
            self.errand = Errand::Run { opens, over: opens + reach / speed };
            (self.planned, self.aim) = (t, prey);
            return true;
        }
        false
    }

    /// Turn at `spot` and over it, as gently as there is room for.
    fn turn_on(&mut self, spot: Vec2, t: f32) {
        let (now, speed) = (self.flown(t), self.flight.speed);
        let from = Fix { at: now.at, heading: now.heading };
        let opens = match self.errand {
            Errand::Run { opens, .. } => opens,
            _ => t,
        };
        self.aim = spot;
        self.planned = t;
        let way = [150.0, 100.0, 65.0, TURN_M]
            .into_iter()
            .filter_map(|r| way_through(from, spot, r))
            .find(|[turn, on]| turn.metres * turn.curve.abs() < PI * 0.75 && on.metres > turn.metres * 0.5);
        let Some(way) = way else {
            // Too near to turn at: it is over it as good as now.
            self.errand = Errand::Run { opens, over: t };
            return;
        };
        let secs = length(&way) / ((now.speed + speed) * 0.5).max(1.0);
        self.course = Course::along(&now, t, way.to_vec(), secs, speed, 0.0);
        self.errand = Errand::Run { opens, over: t + secs };
    }

    /// Fall in with the sim on its circle.
    fn circle(&mut self, orders: &Orders, t: f32) {
        let now = self.flown(t);
        let from = Fix { at: now.at, heading: now.heading };
        let mut best: Option<(f32, f32, Vec<Leg>)> = None;
        for k in 8..=64 {
            let secs = k as f32 * 0.25;
            let legs = way(from, orders.on_ring(t + secs), TURN_M);
            let off = (length(&legs) / (RING_MPS * secs) - 1.0).abs();
            if best.as_ref().is_none_or(|b| off < b.0) {
                best = Some((off, secs, legs.to_vec()));
            }
            if off < 0.06 {
                break;
            }
        }
        if let Some((_, secs, legs)) = best {
            self.course = Course::along(&now, t, legs, secs, RING_MPS, 1.0 / orders.ring);
        }
        self.errand = Errand::Circle;
        self.planned = t;
    }

    /// Straight on and away.
    fn go_home(&mut self, t: f32) {
        let (now, speed) = (self.flown(t), self.flight.speed);
        let on = Leg { from: Fix { at: now.at, heading: now.heading }, curve: 0.0, metres: (now.speed + speed) * 0.5 * 3.0 };
        self.course = Course::along(&now, t, vec![on], 3.0, speed, 0.0);
        self.errand = Errand::Home { since: t };
    }

    /// Height (m) over the ground it wants at `t`.
    fn height(&self, t: f32) -> f32 {
        match self.errand {
            Errand::Run { over, .. } => {
                // It keeps to the height of its circle on the way out and round.
                let short = (over - t) * self.flight.speed;
                self.flight.height(-short, self.flight.circling())
            }
            Errand::Circle => self.flight.circling(),
            Errand::Home { since } => {
                // Some leave lower than they circle: they stay up.
                let from = self.flight.circling();
                from + (self.flight.exit - from).max(0.0) * smooth((t - since) / 4.0)
            }
        }
    }

    /// Where it is a moment after `t`, and the height (m) over the ground it wants there.
    pub(crate) fn ahead(&self, t: f32) -> (Vec2, f32) {
        (self.flown(t + ANSWER_SECS).at, self.height(t + ANSWER_SECS))
    }

    /// Fly on to strike second `t`, told to keep `height` m over the ground: where the plane
    /// is and how it is turned.
    pub(crate) fn fly(&mut self, world: &SimWorld, sky: Option<&Skyline>, t: f32, height: f32) -> (Vec3, Quat) {
        let f = self.flown(t);
        let y = told_height(world, sky, f.at, dir(f.heading) * f.speed, height);
        self.trim.follow(y, lean_into(f.turning), t - self.t);
        self.t = t;
        (Vec3::new(f.at.x, self.trim.y, f.at.y), self.trim.rotation(f.heading, f.speed))
    }
}

/// Metres between the heights of two planes that cross each other's way, and how near they
/// must be going to come for that: with less room than the second they keep all of it.
const CLEAR_M: f32 = 9.0;
const NEAR_FROM_M: f32 = 90.0;
const NEAR_M: f32 = 35.0;

/// The heights at which planes that will be at `ahead` ([`Pilot::ahead`]) keep out of each
/// other's way. The first has its own; whoever comes after it climbs over it.
pub(crate) fn clear_of_each_other(ahead: &[(Vec2, f32)]) -> Vec<f32> {
    let mut told: Vec<f32> = Vec::with_capacity(ahead.len());
    for (at, wants) in ahead {
        let mut others: Vec<(f32, f32)> = ahead
            .iter()
            .zip(&told)
            .map(|((p, _), height)| (*height, CLEAR_M * smooth((NEAR_FROM_M - p.distance(*at)) / (NEAR_FROM_M - NEAR_M))))
            .collect();
        others.sort_by(|a, b| a.0.total_cmp(&b.0));
        let over = |mine: f32, (theirs, room): (f32, f32)| if (mine - theirs).abs() < room { theirs + room } else { mine };
        told.push(others.into_iter().fold(*wants, over));
    }
    told
}

/// Where on its circle the sim had a plane of patrol `l` `aged` seconds ago, if it was on
/// station then: its line of fire starts there.
pub(crate) fn station(l: &LoiterStrike, plane: usize, aged: f32) -> Option<Vec2> {
    let p = l.planes.get(plane)?;
    let radius = air_plan(&l.ability).map(|a| a.radius).or_else(|| loiter_strike(&l.ability).map(|s| s.radius_m))?;
    let then = l.elapsed_secs - aged;
    let orbit = p.orbit - RING_MPS / (radius * 0.8) * aged;
    (then > p.arrive_secs - SIM_DT * 0.5 && then < p.leave_secs + SIM_DT)
        .then(|| Vec2::new(l.x, l.z) + dir(orbit) * radius * 0.8)
}

/// How a plane of patrol `l` flies, `None` for one that is not known.
pub(crate) fn patrol_flight(l: &LoiterStrike, plane: usize) -> Option<Flight> {
    let squad = match air_plan(&l.ability) {
        Some(plan) => plan.sorties.get(plane)?.squad,
        None => "p47_rockets",
    };
    flight_of(squad).copied()
}

/// Seconds after a plane is due on station that it is over its target, its guns having opened
/// as it came.
pub(crate) fn secs_to_target(l: &LoiterStrike, plane: usize) -> f32 {
    patrol_flight(l, plane).map_or(0.0, |f| f.reach / f.speed)
}

/// Where plane `plane` of patrol `l` is `secs` before it is due on station.
pub(crate) fn way_in(world: &SimWorld, l: &LoiterStrike, plane: usize, secs: f32) -> Option<Vec2> {
    let orders = Orders::of(world, l, plane)?;
    let t = orders.arrive - secs;
    Some(Pilot::new(&orders, patrol_flight(l, plane)?, t)?.flown(t).at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_rgd::RgdValue;

    fn close(a: Fix, b: Fix) -> bool {
        let turn = (a.heading - b.heading + PI).rem_euclid(TAU) - PI;
        a.at.distance(b.at) < 0.1 && turn.abs() < 1.0e-2
    }

    /// Fixes all round the compass and at every distance.
    fn fixes() -> Vec<Fix> {
        let mut out = Vec::new();
        for i in 0..12 {
            for (k, far) in [0.0, 12.0, 55.0, 90.0, 260.0].into_iter().enumerate() {
                let bearing = i as f32 * 0.73 + k as f32;
                out.push(Fix { at: dir(bearing) * far, heading: i as f32 * 1.31 - 4.0 });
            }
        }
        out
    }

    /// #48: every plane cruises a little over what retail asks for, and runs in as low as retail.
    #[test]
    fn planes_cruise_higher_and_still_run_in_low() {
        for (squad, f) in FLIGHTS {
            assert_eq!(f.circling(), f.approach.clamp(18.0, 32.0) + CRUISE_LIFT_M, "{squad}");
            assert!((f.height(-DIVE_FROM_M, f.exit) - f.approach - CRUISE_LIFT_M).abs() < 1.0e-3, "{squad}");
            assert_eq!(f.height(0.0, f.exit), f.dive, "{squad}: the run is retail's");
            // Sent home, it never sinks under its circle.
            let orders = Orders {
                centre: Vec2::ZERO,
                ring: 40.0,
                now: 30.0,
                arrive: 5.0,
                leave: 60.0,
                next: None,
                orbit: 0.0,
                prey: None,
            };
            let mut plane = Pilot::new(&orders, *f, 30.0).expect("in sight");
            plane.go_home(30.0);
            for tenth in 0..80 {
                assert!(plane.height(30.0 + tenth as f32 * 0.1) >= f.circling() - 1.0e-3, "{squad}");
            }
            assert!((plane.height(40.0) - f.exit.max(f.circling())).abs() < 1.0e-3, "{squad}");
        }
    }

    /// A way ends where and how it should, is all of one piece, and turns no tighter than asked.
    #[test]
    fn m85_a_way_leads_where_it_should() {
        let from = Fix { at: Vec2::new(5.0, -3.0), heading: 0.4 };
        for to in fixes() {
            for metres in [0.0, 300.0, 900.0] {
                let legs = way_of(from, to, 40.0, metres);
                let mut at = from;
                for l in &legs {
                    assert!(close(l.from, at), "{to:?}, {metres} m: a leg starts at {:?}, not at {at:?}", l.from);
                    assert!(l.metres >= 0.0 && l.curve.abs() <= 1.0 / 39.9);
                    at = l.end();
                }
                assert!(close(at, to), "{metres} m: ends at {at:?}, not at {to:?}");
                if metres > 0.0 {
                    let long = length(&legs);
                    let shortest = length(&way(from, to, 40.0));
                    assert!(long >= shortest - 0.1, "{to:?}: {long} m of at least {shortest} m");
                    assert!(shortest > metres || (long - metres).abs() < 260.0, "{to:?}: {long} m for {metres} m");
                }
            }
        }
    }

    /// The straight way is straight.
    #[test]
    fn m85_a_way_takes_no_needless_circle() {
        let a = Fix { at: Vec2::ZERO, heading: 0.7 };
        let b = Fix { at: dir(0.7) * 200.0, heading: 0.7 };
        assert!((length(&way(a, b, 40.0)) - 200.0).abs() < 0.1);
        // A hair off it costs next to nothing.
        for off in [-1.0e-4, 1.0e-4, -0.01, 0.01] {
            let b = Fix { at: dir(0.7 + off) * 200.0, heading: 0.7 - off };
            assert!(length(&way(a, b, 40.0)) < 201.0, "{off}: {} m", length(&way(a, b, 40.0)));
        }
    }

    /// A plane that turns at a target passes over it.
    #[test]
    fn m85_a_plane_turns_onto_its_target() {
        let from = Fix { at: Vec2::new(-30.0, 10.0), heading: 1.9 };
        let mut found = 0;
        for to in fixes() {
            let Some([turn, on]) = way_through(from, to.at, 40.0) else { continue };
            found += 1;
            assert!(close(turn.from, from) && close(on.from, turn.end()));
            assert!(on.end().at.distance(to.at) < 0.1, "misses {:?} by {} m", to.at, on.end().at.distance(to.at));
        }
        assert!(found > 40, "{found}");
    }

    /// A timetable is kept, and the speed never jumps.
    #[test]
    fn m85_a_course_keeps_its_time() {
        let now = Flown { at: Vec2::ZERO, heading: 0.0, speed: 45.0, turning: 0.0 };
        let to = Fix { at: Vec2::new(120.0, -90.0), heading: 2.2 };
        let legs = way_of(Fix { at: now.at, heading: now.heading }, to, 40.0, 480.0);
        let c = Course::along(&now, 3.0, legs, 10.0, 51.0, 0.0);
        let mut last = c.at(3.0);
        assert!(last.at.length() < 1.0e-3 && (last.speed - 45.0).abs() < 1.0e-3);
        for i in 1..=(12 * 60) {
            let f = c.at(3.0 + i as f32 / 60.0);
            let step = f.at.distance(last.at) * 60.0;
            assert!((f.speed - last.speed).abs() < 0.5, "{} to {} m/s in a frame", last.speed, f.speed);
            assert!((step - f.speed).abs() < 1.0, "moves {step} m/s at {} m/s", f.speed);
            last = f;
        }
        let end = c.at(13.0);
        assert!(close(Fix { at: end.at, heading: end.heading }, to), "{end:?}");
        assert!((end.speed - 51.0).abs() < 1.0e-3);
    }

    /// A plane is over a roof before it gets there, and back down behind it, without a jolt.
    #[test]
    fn m85_a_plane_clears_the_roofs() {
        let world = crate::m20_replay_tests::flat_world(85);
        let ground = world.height_at(0.0, 0.0);
        let mut sky = Skyline::default();
        // A row of houses of 18 m, a wall and a chimney.
        sky.raise(Vec3::new(-10.0, ground, 0.0), Vec3::new(10.0, ground + 18.0, 24.0));
        sky.raise(Vec3::new(-10.0, ground, -60.0), Vec3::new(10.0, ground + 1.8, -58.0));
        sky.raise(Vec3::new(-10.0, ground, 80.0), Vec3::new(10.0, ground + 38.0, 90.0));
        for speed in [35.0, 51.0, 76.0] {
            let mut trim = Trim::default();
            let (mut z, mut last, mut hardest) = (-300.0, f32::NAN, 0.0f32);
            let mut secs = f32::NAN;
            while z < 320.0 {
                let y = told_height(&world, Some(&sky), Vec2::new(0.0, z), Vec2::new(0.0, speed), 15.0);
                let before = trim.climb;
                trim.follow(y, 0.0, secs);
                if (-4.0..28.0).contains(&z) {
                    assert!(trim.y > ground + 18.5, "{speed} m/s: {} m up over the roof at {z}", trim.y - ground);
                }
                assert!(trim.y > ground + 13.0 && trim.y < ground + 30.0, "{speed} m/s: {} m up at {z}", trim.y - ground);
                if last.is_finite() {
                    hardest = hardest.max((trim.climb - before).abs() * 60.0);
                    assert!((trim.y - last).abs() < 0.45, "{speed} m/s: jumps {} m", trim.y - last);
                }
                last = trim.y;
                secs = 1.0 / 60.0;
                z += speed * secs;
            }
            assert!((trim.y - (ground + 15.0)).abs() < 0.3, "{speed} m/s: {} m up in the end", trim.y - ground);
            assert!(hardest < 60.0, "{speed} m/s: {hardest} m/s²");
        }
    }

    /// Planes that meet do so one over the other, and those that do not keep their heights.
    #[test]
    fn m85_planes_keep_out_of_each_others_way() {
        let apart = clear_of_each_other(&[(Vec2::ZERO, 15.0), (Vec2::new(200.0, 0.0), 15.0), (Vec2::new(0.0, 120.0), 15.0)]);
        assert_eq!(apart, [15.0, 15.0, 15.0]);
        // Four at one place, whatever they want, and one that is high enough as it is.
        for wants in [[18.0; 4], [18.0, 14.0, 26.0, 18.0], [30.0, 22.0, 18.0, 31.0]] {
            let told = clear_of_each_other(&wants.map(|h| (Vec2::ZERO, h)));
            assert_eq!(told[0], wants[0]);
            for i in 0..4 {
                assert!(told[i] >= wants[i] && (0..i).all(|k| (told[i] - told[k]).abs() > CLEAR_M - 1.0e-3), "{wants:?}: {told:?}");
            }
        }
        assert_eq!(clear_of_each_other(&[(Vec2::ZERO, 15.0), (Vec2::ZERO, 70.0)]), [15.0, 70.0]);
        // Two that fly at each other part before they meet, and not with a jump.
        let mut last = 15.0;
        for d in (0..200).rev() {
            let told = clear_of_each_other(&[(Vec2::ZERO, 15.0), (Vec2::new(d as f32, 0.0), 15.0)])[1];
            assert!((told - last).abs() < 0.3 && (d > 35 || told == 15.0 + CLEAR_M), "{d} m: {told}");
            last = told;
        }
    }

    /// What a plane weighs does not hang on the frame rate, and a pause changes nothing.
    #[test]
    fn m85_a_planes_answer_is_the_same_at_any_frame_rate() {
        let run = |fps: usize| {
            let mut t = Trim::at(20.0, 0.0);
            for i in 0..(fps * 2) {
                t.follow(35.0, 0.5, 1.0 / fps as f32);
                if i == fps {
                    t.follow(35.0, 0.5, 0.0);
                }
            }
            t
        };
        let (a, b) = (run(30), run(144));
        assert!((a.y - b.y).abs() < 0.1 && (a.lean - b.lean).abs() < 1.0e-3, "{a:?} {b:?}");
        assert!(a.y > 33.0 && a.y < 35.0, "{a:?}");
        // However far it has to climb, it pulls up and does not shoot up.
        let (mut t, mut hardest, mut fastest) = (Trim::at(15.0, 0.0), 0.0f32, 0.0f32);
        for _ in 0..(64 * 6) {
            let before = t.climb;
            t.follow(80.0, 0.0, 1.0 / 64.0);
            (hardest, fastest) = (hardest.max((t.climb - before).abs() * 64.0), fastest.max(t.climb));
        }
        assert!((t.y - 80.0).abs() < 0.2 && fastest < MOST_CLIMB_MPS + 0.5 && hardest < 26.0, "{t:?}: {fastest} m/s, {hardest} m/s²");
        // The wing on the inside of a turn goes down, the nose goes up in a climb.
        let turn = Trim { climb: 10.0, ..Trim::at(20.0, lean_into(1.0)) }.rotation(0.0, 50.0);
        assert!((turn * Vec3::X).y < -0.3 && (turn * Vec3::Z).y > 0.15, "{turn:?}");
    }

    /// Every plane of every call flies as its retail entity does.
    #[test]
    fn m85_planes_fly_retails_numbers() {
        for spec in poz2_sim::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES {
            let f = flight_of(spec.aircraft_squad).unwrap_or_else(|| panic!("{}: {}", spec.ability, spec.aircraft_squad));
            assert!((metres_a_second(spec.speed) - f.speed).abs() < 0.1, "{}", spec.ability);
            assert_eq!(f.dive, spec.dive_height_m, "{}", spec.ability);
        }
        for s in poz2_sim::commanders::commander_cards::AIR_PLANS.iter().flat_map(|p| p.sorties) {
            assert!(flight_of(s.squad).is_some(), "{}", s.squad);
        }
        let Ok(install) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("no retail install: skipped");
            return;
        };
        let Ok(vfs) = poz2_vfs::Vfs::mount(&install, "english") else { return };
        let index = |dir: &str| -> HashMap<String, String> {
            let inside = format!("attrib/{dir}/");
            vfs.iter()
                .filter(|e| e.vfs_path.starts_with(&inside))
                .filter_map(|e| Some((e.vfs_path.rsplit('/').next()?.strip_suffix(".rgd")?.to_string(), e.vfs_path.clone())))
                .collect()
        };
        let table = |path: &str| poz2_rgd::RgdFile::parse(&vfs.read(path).expect(path)).expect(path).root;
        let (squads, entities, abilities) = (index("sbps"), index("ebps"), index("abilities"));
        for (squad, f) in FLIGHTS {
            let root = table(squads.get(*squad).unwrap_or_else(|| panic!("{squad}: no such squad")));
            let list = root.get_path(&["squad_loadout_ext", "unit_list"]).and_then(RgdValue::as_table).expect(squad);
            let entity = list
                .entries
                .iter()
                .find_map(|e| e.value.as_table()?.get("type")?.as_str())
                .and_then(|t| entities.get(&t.to_ascii_lowercase()))
                .unwrap_or_else(|| panic!("{squad}: no aircraft"));
            let root = table(entity);
            let number = |key: &str| root.get_path(&["flight_ext", key]).and_then(RgdValue::as_f32).unwrap_or_else(|| panic!("{squad}: {key}"));
            assert!((number("speed") / 3.6 - f.speed).abs() < 0.05, "{squad}: {} km/h", number("speed"));
            for (key, have) in [
                ("preferred_height_approach", f.approach),
                ("preferred_height_dive", f.dive),
                ("preferred_height_exit", f.exit),
            ] {
                assert_eq!(number(key), have, "{squad}: {key}");
            }
        }
        let calls = poz2_sim::commanders::directional_air_strikes::DIRECTIONAL_AIR_STRIKES.iter().map(|s| s.ability);
        let calls = calls.chain(poz2_sim::commanders::commander_cards::AIR_PLANS.iter().map(|p| p.ability));
        let mut reaches = Vec::new();
        for path in calls.chain([P47_ROCKET_LOITER.ability, "stuka_smoke_bomb"]).filter_map(|a| abilities.get(a)) {
            attacks(&table(path), &mut reaches);
        }
        assert!(reaches.len() >= 25, "{reaches:?}");
        for (squad, metres) in &reaches {
            // The spotters of a bombing fly over and attack nothing. (Hold the Line! has its
            // rocket Typhoons open fire 25 m later than the strafing run has the same squad.)
            if let Some(f) = flight_of(squad).filter(|f| f.reach > 0.0) {
                let one_of_them = reaches.iter().any(|(s, m)| s == squad && *m == f.reach);
                assert!(one_of_them && (f.reach - metres).abs() <= 25.0, "{squad}: {} m, not {metres} m", f.reach);
            }
        }
    }

    /// The squad and the `target_attack_distance` of every air strike an ability calls.
    fn attacks(t: &poz2_rgd::RgdTable, out: &mut Vec<(String, f32)>) {
        let squad = t.get("aircraft_squad_name").and_then(RgdValue::as_str);
        let metres = t.get_path(&["attack_info", "target_attack_distance"]).and_then(RgdValue::as_f32);
        if let (Some(squad), Some(metres)) = (squad, metres) {
            out.push((squad.to_string(), metres));
        }
        for t in t.entries.iter().filter_map(|e| e.value.as_table()) {
            attacks(t, out);
        }
    }
}
