//! Milestone 85 (BUG-586, BUG-587): men on foot and the vehicles among them.
//!
//! **Driving by.** A squad in the way of a vehicle used to be shoved aside as one block: its
//! centre moved 0.375 m a tick, and its men slid along with it, whatever they were doing and
//! wherever each of them stood. Now each man looks to himself. The way of a vehicle is worked
//! out tick by tick, as it will drive it ([`course`]). Who would be at the same spot at the same
//! time as its hull if he went on as he means to takes the way that costs him least
//! ([`make_way`]): he waits a moment, slows down, hurries across, passes behind its tail, or
//! steps out of its way and back. Nobody else stirs.
//!
//! The first form of the rule drew a line from the vehicle to its next corner, and whoever had
//! that line between himself and his place stood. It held men behind a vehicle that drove away,
//! or twenty metres before it: 67 men of 60 matches stood for four to fifteen seconds while
//! their squads walked off. And the line of a car that turned round swept over the men before it
//! and led them up to 25 m away.
//!
//! **Standing.** A vehicle that stands is a thing to walk round, like a wreck: nobody takes his
//! place in it ([`SimWorld::m85_parked_hulls_near`]).

use poz2_map::portable_math::PortableMath;
use crate::vehicles::tank_hulls::{Hull, SOLDIER_HULL_CLEARANCE_M};
use crate::{
    brakes_in, curve_pace, dist_sq, wrap_angle, BESIDE_GOAL_M, LIGHT_VEHICLE_SIDESTEP_MIN_SPEED,
    NEAR_GOAL_M, ON_GOAL_M, PIVOT_ENTER, PIVOT_EXIT, ROLLS_MPS, SHORT_WAY_M, SIM_DT, SIM_TICK_HZ,
    SimWorld, Squad, THREE_POINT_TURN_RAD, TURNS_EARLY_M, TeamId, WHEELED_TURN_RADIUS_M,
};

/// The way of a vehicle is worked out for so many ticks (2.25 s).
const AHEAD_TICKS: usize = 18;
/// A man does something about it so many ticks (1.5 s) before they meet, and not farther than
/// so far (m) from there.
const WARN_TICKS: usize = 12;
const WARN_M: f32 = 5.0;
/// Men keep this much more (m) than they need between themselves and a hull that drives by ...
const ROOM_M: f32 = 0.25;
/// ... and are gone from its way so many ticks before it comes.
const SPARE_TICKS: usize = 3;
/// What it is worth to a man, in strides, not to be so near a hull for a tick, or in it.
const NEAR_COST: f32 = 3.0;
const HIT_COST: f32 = 25.0;
/// A plan lasts so many ticks before he goes on, or stands.
const PLAN_TICKS: [usize; 10] = [1, 2, 3, 4, 5, 6, 8, 10, 13, 18];
/// He may walk in so many directions, at one of these paces (strides a tick).
const DIRECTIONS: usize = 16;
const PACES: [f32; 3] = [0.5, 1.0, 1.4];
/// What a stride out of his way costs him over what he falls behind ...
const DETOUR_COST: f32 = 0.25;
/// ... one he has to hurry ...
const HURRY_COST: f32 = 0.5;
/// ... and changing his step by a stride.
const CHANGE_COST: f32 = 0.5;
/// Slower than this (m a tick) is standing.
const STANDS_M: f32 = 0.02;

/// Where a vehicle's hull is at some tick to come.
#[derive(Debug, Clone, Copy)]
struct Pose {
    /// Its middle, and the direction it drives in.
    at: (f32, f32),
    dir: (f32, f32),
    /// Whether it gets on, or stands or turns on the spot.
    moves: bool,
}

impl Pose {
    /// How far `p` lies ahead of the middle of the hull, and how far to the left.
    fn local(&self, p: (f32, f32)) -> (f32, f32) {
        let (x, z) = (p.0 - self.at.0, p.1 - self.at.1);
        (
            x * self.dir.0 + z * self.dir.1,
            z * self.dir.0 - x * self.dir.1,
        )
    }
}

/// The ground a vehicle is about to drive over.
#[derive(Debug, Clone)]
pub(crate) struct Lane {
    team: TeamId,
    /// It runs the other side's soldiers over: they sprint out of its way instead.
    crusher: bool,
    /// Where its hull is now, and after each of the next ticks.
    poses: Vec<Pose>,
    /// Half the width and half the length (m) of the hull.
    hull: f32,
    nose: f32,
    /// How far (m) from where the vehicle is now all of this lies.
    reach: f32,
}

/// Where the vehicle `sq` will be after each of the next ticks, and in which direction it will
/// drive there: the steering of `step_vehicle_travel` on open ground. Where it stops is the last
/// of these spots.
pub(crate) fn course(sq: &Squad) -> Vec<((f32, f32), (f32, f32))> {
    let direct = sq.target_pos.filter(|_| sq.waypoints.is_empty());
    let way: Vec<(f32, f32)> = sq.waypoints.iter().copied().chain(direct).collect();
    let (wheeled, back) = (sq.uses_wheeled_drive(), crate::vehicles::vehicle_facing::drives_reversed(sq));
    let (accel, decel) = (sq.acceleration.max(0.05), sq.deceleration.max(0.05));
    let hurt = |mult: f32| if sq.engine_damaged { mult } else { 1.0 };
    let swing = sq.rotation_rate_rad.max(0.05) * hurt(crate::vehicles::vehicle_criticals::ENGINE_DAMAGED_ROTATION_MULT);
    let top = sq.speed * hurt(crate::vehicles::vehicle_criticals::ENGINE_DAMAGED_SPEED_MULT) * if back { 0.78 } else { 1.0 };
    let top = top.max(sq.cur_speed);
    let heading = |yaw: f32, back: bool| {
        let (s, c) = yaw.psin_cos();
        if back { (-s, -c) } else { (s, c) }
    };
    let (mut at, mut yaw, mut speed) = ((sq.x, sq.z), sq.facing_yaw, sq.cur_speed);
    // On the spot (tracks), or backwards and forwards (wheels).
    let mut turns = sq.hull_pivoting;
    let mut next = 0;
    // Backwards, but for a car that backs and fills: forwards then.
    let gear = |turns: bool| back != (wheeled && turns);
    // The way it rolls until it has come to a stand.
    let mut rolls = sq.gait.backs;
    let mut out = vec![(at, heading(yaw, gear(turns)))];
    while out.len() <= AHEAD_TICKS {
        let Some(&to) = way.get(next) else {
            // Nowhere to go (any more).
            speed = (speed - decel * SIM_DT).max(0.0);
            if speed == 0.0 {
                return out;
            }
            let dir = heading(yaw, rolls);
            at = (at.0 + dir.0 * speed * SIM_DT, at.1 + dir.1 * speed * SIM_DT);
            out.push((at, heading(yaw, back)));
            continue;
        };
        let (dx, dz) = (to.0 - at.0, to.1 - at.1);
        let dist = dx.phypot(dz);
        let last = next + 1 == way.len();
        let turned = if back { std::f32::consts::PI } else { 0.0 };
        let off = wrap_angle(dx.patan2(dz) + turned - yaw);
        turns = match (wheeled, turns) {
            // A goal inside its turning circle: it backs and fills.
            (true, false) => {
                let end = way[way.len() - 1];
                let near = (end.0 - at.0).phypot(end.1 - at.1) < 18.0;
                let dir = heading(yaw, back);
                let r = (speed / sq.rotation_rate_rad.max(0.05)).max(WHEELED_TURN_RADIUS_M);
                let (on, beside) = (dx * dir.0 + dz * dir.1, (dx * dir.1 - dz * dir.0).abs());
                near && off.abs() > THREE_POINT_TURN_RAD && on.phypot(beside - r) < r
            }
            (true, true) => off.abs() > 0.40,
            (false, on) => {
                let near_by = last && dist < SHORT_WAY_M && speed == 0.0;
                off.abs()
                    > if on || near_by {
                        PIVOT_EXIT
                    } else {
                        PIVOT_ENTER
                    }
            }
        };
        let rate = match (wheeled, turns) {
            (true, false) => (speed / 5.5).clamp(swing * 0.08, swing),
            (false, false) if last && dist < SHORT_WAY_M => {
                swing * (0.45 + 0.55 * dist / SHORT_WAY_M)
            }
            _ => swing,
        };
        yaw = wrap_angle(yaw + off.clamp(-rate * SIM_DT, rate * SIM_DT));
        let spins = turns && !wheeled;
        if spins || rolls != gear(turns) && speed > ROLLS_MPS {
            let (on, drove) = (speed > ROLLS_MPS, speed > 0.0);
            speed = (speed - decel * SIM_DT).max(0.0);
            if on {
                let dir = heading(yaw, rolls);
                at = (at.0 + dir.0 * speed * SIM_DT, at.1 + dir.1 * speed * SIM_DT);
            }
            out.push((at, heading(yaw, back)));
            let there = dist_sq(at.0, at.1, to.0, to.1) < BESIDE_GOAL_M * BESIDE_GOAL_M;
            if spins && last && drove && there && speed <= ROLLS_MPS {
                return out;
            }
            continue;
        }
        if std::mem::replace(&mut rolls, gear(turns)) != gear(turns) {
            speed = 0.0;
        }
        let dir = heading(yaw, gear(turns));
        let ahead = dx * dir.0 + dz * dir.1;
        let mut most = if turns { top.min(1.35) } else { top };
        if !turns {
            if wheeled || !last || dist > BESIDE_GOAL_M {
                let rate = if wheeled { swing } else { rate };
                most = most.min(curve_pace(wheeled, rate, off.abs(), dist));
            }
            let turns_there = |next: &(f32, f32)| {
                let on = (next.0 - to.0).patan2(next.1 - to.1);
                !wheeled && wrap_angle(on - dx.patan2(dz)).abs() > PIVOT_ENTER
            };
            if way.get(next + 1).is_some_and(turns_there) {
                most = most.min(brakes_in(dist, decel));
            }
        }
        if last && !turns {
            let left = if dist < BESIDE_GOAL_M || ahead > 0.5 * dist {
                ahead.clamp(0.0, dist)
            } else {
                dist
            };
            most = most.min(brakes_in(left, decel));
        }
        speed = if speed < most {
            (speed + accel * SIM_DT).min(most)
        } else {
            (speed - decel * SIM_DT).max(most)
        };
        let step = speed * SIM_DT * (1.0 - 0.20 * (off.abs() / 1.35).min(1.0));
        at = (at.0 + dir.0 * step, at.1 + dir.1 * step);
        out.push((at, dir));
        if last {
            let there = step.max(ON_GOAL_M);
            let beside = !turns && dist < BESIDE_GOAL_M && ahead <= there;
            if dist <= there || beside || (dist <= NEAR_GOAL_M && speed <= 1.0) {
                return out;
            }
        } else {
            let passed = (to.0 - at.0) * dir.0 + (to.1 - at.1) * dir.1 <= 0.0;
            if dist <= TURNS_EARLY_M || passed && dist < 4.5 {
                next += 1;
            }
        }
    }
    out
}

impl Lane {
    /// The way of vehicle `sq`, whose hull reaches `half` `(across, along)` from its middle.
    fn of(sq: &Squad, half: (f32, f32)) -> Self {
        let course = course(sq);
        let gets_on = |k: usize| {
            let (a, b) = (course[k - 1].0, course[k].0);
            (b.0 - a.0).phypot(b.1 - a.1) > 0.06
        };
        let poses: Vec<Pose> = course
            .iter()
            .enumerate()
            .map(|(k, &(at, dir))| Pose {
                at,
                dir,
                moves: course.len() > 1 && gets_on(k.max(1)),
            })
            .collect();
        let far = |p: &Pose| (p.at.0 - sq.x).phypot(p.at.1 - sq.z);
        Self {
            team: sq.team,
            crusher: sq.can_crush_infantry(),
            hull: half.0,
            nose: half.1,
            reach: poses.iter().map(far).fold(0.0, f32::max) + half.0.phypot(half.1),
            poses,
        }
    }

    /// Where the vehicle is now.
    fn at(&self) -> (f32, f32) {
        self.poses[0].at
    }

    /// Whether `p` is on the ground men keep clear of the hull, `ticks` from now.
    fn holds(&self, ticks: usize, p: (f32, f32), room: f32) -> bool {
        let (on, side) = self.poses[ticks.min(self.poses.len() - 1)].local(p);
        on.abs() < self.nose + SOLDIER_HULL_CLEARANCE_M
            && side.abs() < self.hull + SOLDIER_HULL_CLEARANCE_M + room
    }
}

/// A soldier and what he is about to do.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Man {
    pub at: (f32, f32),
    /// The step (m) he would make in a tick, and how far he has to go like that.
    pub want: (f32, f32),
    pub rest: f32,
    /// The step he made last, and the one he walks at (m).
    pub last: (f32, f32),
    pub stride: f32,
}

/// What he does about a vehicle: `step` (m a tick) for so many `ticks`, then he goes on as he
/// meant to, or stands.
#[derive(Debug, Clone, Copy)]
struct Plan {
    step: (f32, f32),
    ticks: usize,
    goes_on: bool,
}

impl Man {
    /// Where he is after `k` ticks of `plan`.
    fn after(&self, plan: &Plan, k: usize) -> (f32, f32) {
        // He gathers pace, and turns, no faster than he can.
        let lag = |from: (f32, f32), to: (f32, f32)| {
            let change = (to.0 - from.0).phypot(to.1 - from.1);
            0.5 * change / (crate::movement::infantry_gait::GATHER_STRIDES * self.stride)
        };
        let first = (k.min(plan.ticks) as f32 - lag(self.last, plan.step)).max(0.0);
        let at = (
            self.at.0 + plan.step.0 * first,
            self.at.1 + plan.step.1 * first,
        );
        let want = self.want.0.phypot(self.want.1);
        if !plan.goes_on || want < STANDS_M || k <= plan.ticks {
            return at;
        }
        let then = (k - plan.ticks) as f32 - lag(plan.step, self.want);
        let then = then.clamp(0.0, self.rest / want);
        (at.0 + self.want.0 * then, at.1 + self.want.1 * then)
    }

    /// What `plan` costs him, in strides: how far it leaves him behind, the way he walks for
    /// nothing, the hurry and the change of step.
    fn cost(&self, plan: &Plan, free: (f32, f32)) -> f32 {
        let end = self.after(plan, AHEAD_TICKS);
        let behind = (end.0 - free.0).phypot(end.1 - free.1);
        let pace = plan.step.0.phypot(plan.step.1);
        let walked = pace * plan.ticks as f32;
        let hurried = (pace - self.stride).max(0.0) * plan.ticks as f32;
        let change = (plan.step.0 - self.last.0).phypot(plan.step.1 - self.last.1);
        (behind + DETOUR_COST * walked + HURRY_COST * hurried + CHANGE_COST * change) / self.stride
    }

    /// How dangerous `plan` is, in strides, as far as `most`, and after how many ticks he would
    /// first be in the way.
    fn danger(&self, plan: &Plan, lanes: &[&Lane], most: f32) -> (f32, Option<usize>) {
        let (mut danger, mut first) = (0.0, None);
        let mut track = [(0.0, 0.0); AHEAD_TICKS + 1];
        for k in 0..=AHEAD_TICKS {
            track[k] = self.after(plan, k);
            let was = track[k.saturating_sub(SPARE_TICKS)];
            for lane in lanes {
                let near = lane.holds(k, track[k], ROOM_M) || lane.holds(k, was, ROOM_M);
                if near {
                    first = first.or(Some(k));
                    let hit = lane.holds(k, track[k], 0.0);
                    danger += if hit { HIT_COST } else { NEAR_COST };
                }
            }
            if danger >= most {
                break;
            }
        }
        (danger, first)
    }
}

/// The step (m) `man` makes for one of the vehicles of `lanes`, if it changes what he does.
/// `free` says whether he can walk straight to a spot and stand there.
pub(crate) fn make_way(
    lanes: &[&Lane],
    man: &Man,
    free: &dyn Fn((f32, f32)) -> bool,
) -> Option<(f32, f32)> {
    if lanes.is_empty() || man.stride < STANDS_M {
        return None;
    }
    let goes_on = Plan {
        step: man.want,
        ticks: 0,
        goes_on: true,
    };
    let (danger, first) = man.danger(&goes_on, lanes, f32::MAX);
    let soon = |k: &usize| {
        let there = man.after(&goes_on, *k);
        let way = (there.0 - man.at.0).phypot(there.1 - man.at.1);
        *k <= WARN_TICKS && way <= WARN_M
    };
    first.filter(soon)?;
    let want = man.want.0.phypot(man.want.1);
    let walks = want >= STANDS_M;
    // The directions count from the one he means to go in, or from across the vehicle's way.
    let ahead = if walks {
        (man.want.0 / want, man.want.1 / want)
    } else {
        let dir = lanes[0].poses[0].dir;
        (-dir.1, dir.0)
    };
    let mut steps = vec![(0.0, 0.0)];
    for k in 0..DIRECTIONS {
        let (s, c) = (k as f32 * std::f32::consts::TAU / DIRECTIONS as f32).psin_cos();
        let dir = (ahead.0 * c - ahead.1 * s, ahead.0 * s + ahead.1 * c);
        for pace in PACES {
            // He slows down on his way; aside he steps briskly.
            if pace >= 1.0 || walks && c > 0.6 {
                steps.push((dir.0 * pace * man.stride, dir.1 * pace * man.stride));
            }
        }
    }
    let end = man.after(&goes_on, AHEAD_TICKS);
    let mut plans: Vec<(f32, Plan)> = Vec::with_capacity(steps.len() * PLAN_TICKS.len() * 2);
    for &step in &steps {
        for ticks in PLAN_TICKS {
            for goes_on in [true, false] {
                if walks || !goes_on {
                    let plan = Plan {
                        step,
                        ticks,
                        goes_on,
                    };
                    plans.push((man.cost(&plan, end), plan));
                }
            }
        }
    }
    plans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut best: (f32, Option<Plan>) = (danger, None);
    for (cost, plan) in &plans {
        if *cost >= best.0 {
            break;
        }
        let total = cost + man.danger(plan, lanes, best.0 - cost).0;
        let stop = man.after(plan, plan.ticks.min(4));
        let stands = plan.step == (0.0, 0.0);
        if total < best.0 && (stands || free(stop)) {
            best = (total, Some(*plan));
        }
    }
    best.1.map(|plan| plan.step)
}

/// Whether vehicle `sq` is on its way; one that stands, creeps or spins its wheels is a thing
/// to walk round.
fn drives(sq: &Squad) -> bool {
    sq.cur_speed >= LIGHT_VEHICLE_SIDESTEP_MIN_SPEED && !sq.wheels_spinning()
}

/// ... or sets off, or turns on the spot.
fn stirs(sq: &Squad) -> bool {
    let off = sq.target_pos.is_some() && (sq.cur_speed > 0.1 || sq.hull_pivoting);
    drives(sq) || off && !sq.wheels_spinning()
}

fn on_the_field(sq: &Squad) -> bool {
    sq.role.is_vehicle() && sq.models > 0 && sq.boarded_in.is_none() && sq.garrisoned_in.is_none()
}

impl SimWorld {
    /// The ways of all vehicles on their way.
    pub(crate) fn m85_lanes(&self) -> Vec<Lane> {
        self.squads
            .values()
            .filter(|s| on_the_field(s) && stirs(s))
            .map(|s| Lane::of(s, self.vehicle_hull_half(s)))
            .collect()
    }

    /// The hull of the vehicle `sq` where it is now.
    pub(crate) fn m85_hull_of(&self, sq: &Squad) -> Hull {
        let (half_width, half_len) = self.vehicle_hull_half(sq);
        Hull::Box {
            x: sq.x,
            z: sq.z,
            yaw: sq.facing_yaw,
            half_len,
            half_width,
        }
    }

    /// The hulls of the vehicles that stand within `reach` (m) of `(x, z)`.
    pub(crate) fn m85_parked_hulls_near(&self, x: f32, z: f32, reach: f32) -> Vec<Hull> {
        self.squads
            .values()
            .filter(|s| on_the_field(s) && !drives(s))
            .filter(|s| {
                let (a, b) = self.vehicle_hull_half(s);
                let r = reach + a.phypot(b);
                dist_sq(x, z, s.x, s.z) <= r * r
            })
            .map(|s| self.m85_hull_of(s))
            .collect()
    }
}

/// The ones of `lanes` near the squad `sq` that it has to do with. Not those of tanks that run
/// it over: `step_tank_crush_and_dodge` sees to these. And who cannot dodge a tank gets out of
/// no one's way.
pub(crate) fn lanes_of<'a>(lanes: &'a [Lane], sq: &Squad) -> Vec<&'a Lane> {
    if crate::squad_dodge_mult(sq) <= 0.0 {
        return Vec::new();
    }
    let men = sq.slot_offsets.iter().take(sq.models as usize);
    let wide = men.map(|o| o.0.phypot(o.1)).fold(0.0f32, f32::max) + 6.0;
    lanes
        .iter()
        .filter(|l| !(l.crusher && l.team != sq.team))
        .filter(|l| {
            let at = l.at();
            dist_sq(sq.x, sq.z, at.0, at.1) <= (l.reach + wide).powi(2)
        })
        .collect()
}

/// Whether the squad `sq`, whose middle marches at `pace` (m/s), waits for a vehicle of `lanes`:
/// when it would walk into its way within the next second, and is not in its way where it
/// stands.
pub(crate) fn waits(lanes: &[&Lane], sq: &Squad, pace: f32) -> bool {
    let at = (sq.x, sq.z);
    let Some(&next) = crate::movement::infantry_gait::way_ahead(sq, 1.0).get(1) else {
        return false;
    };
    let lanes: Vec<&Lane> = lanes.iter().copied().filter(|l| l.poses[0].moves).collect();
    let leg = (next.0 - at.0).phypot(next.1 - at.1);
    if lanes.is_empty() || leg < 1e-3 {
        return false;
    }
    let stride = (pace * SIM_DT).max(STANDS_M);
    let want = (
        (next.0 - at.0) / leg * stride,
        (next.1 - at.1) / leg * stride,
    );
    let middle = Man {
        at,
        want,
        rest: f32::MAX,
        last: want,
        stride,
    };
    let after = |ticks: usize| Plan {
        step: (0.0, 0.0),
        ticks,
        goes_on: true,
    };
    let first = middle.danger(&after(0), &lanes, f32::MAX).1;
    // Not when it is in the way already: then it had better go on.
    first.is_some_and(|k| (1..=SIM_TICK_HZ as usize).contains(&k))
        && (1..=AHEAD_TICKS).any(|ticks| middle.danger(&after(ticks), &lanes, 0.1).1.is_none())
}
