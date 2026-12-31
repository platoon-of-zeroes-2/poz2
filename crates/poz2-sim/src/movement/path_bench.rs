//! How well vehicles and squads get about on retail maps, measured (issue #173).
//!
//! Every scenario starts on a fresh copy of the map with nobody else on it, gives its units
//! one order each and follows them tick by tick. The same numbers are printed by
//! [`bench_retail_pathfinding`] and held to limits by the `live_` tests of
//! [`super::path_bench_tests`].
use crate::combat::veterancy_and_ballistics_tests::Live;
use crate::movement::infantry_gait_tests::{gap, live_world};
use crate::pathing::{NavAgent, NavGrid};
use crate::*;
use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

type Point = (f32, f32);

/// The three maps of the issue: hedgerows and farm walls, docks, a river with bridges.
pub(crate) const MAPS: [&str; 3] = [
    "langres.sgb",
    "8p_port_of_hamburg.sgb",
    "4p_across_the_rhine.sgb",
];

/// It got there: this near (m) to the end of the route it was given.
const THERE_M: f32 = 5.0;
/// It stands: less than so far (m) in so many ticks, with somewhere to go.
const STILL_M: f32 = 1.0;
const STILL_TICKS: usize = 48;
/// The hull turned so far (rad) more than its way bent: right round for nothing.
const FLIP_RAD: f32 = 2.6;

/// What a set of runs looked like, added up.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tally {
    pub runs: u32,
    pub arrived: u32,
    /// Unit-ticks from the order to the halt.
    pub ticks: u32,
    /// Unit-ticks it stood with somewhere to go, not turning on the spot.
    pub still: u32,
    /// Longest such stand (ticks).
    pub longest: u32,
    /// Metres driven, and metres of the routes as first planned.
    pub driven: f32,
    pub planned: f32,
    /// Radians the hulls (or lines of march) turned, and the routes bent.
    pub turned: f32,
    pub bends: f32,
    /// Ticks tracked hulls turned on the spot.
    pub pivots: u32,
    /// A* searches of the whole field.
    pub plans: u32,
    /// Reverse orders: metres driven nose first, and hulls that turned right round.
    pub nose_first: f32,
    pub flips: u32,
    /// Man-ticks farther than 12 m from the squad's middle, and the farthest (m).
    pub lost: u32,
    pub farthest: f32,
    /// Friendly hulls nearer to each other than 3 m (pair-ticks).
    pub overlaps: u32,
    /// Hull-ticks with something no such hull drives through less than 1.5 m from its middle.
    pub scrapes: u32,
    /// Seconds the routes take at full speed.
    pub ideal: f32,
    /// Length (m) of the routes pulled taut: the best that ground allows.
    pub taut: f32,
    /// Those still under way when time was up, and how far (m) the farthest halted one stands
    /// from its goal.
    pub under_way: u32,
    pub short: f32,
    /// Those that did not get there.
    pub failed: Vec<String>,
}

impl Tally {
    pub(crate) fn add(&mut self, o: &Self) {
        self.runs += o.runs;
        self.arrived += o.arrived;
        self.ticks += o.ticks;
        self.still += o.still;
        self.longest = self.longest.max(o.longest);
        self.driven += o.driven;
        self.planned += o.planned;
        self.turned += o.turned;
        self.bends += o.bends;
        self.pivots += o.pivots;
        self.plans += o.plans;
        self.nose_first += o.nose_first;
        self.flips += o.flips;
        self.lost += o.lost;
        self.farthest = self.farthest.max(o.farthest);
        self.overlaps += o.overlaps;
        self.scrapes += o.scrapes;
        self.ideal += o.ideal;
        self.taut += o.taut;
        self.under_way += o.under_way;
        self.short = self.short.max(o.short);
        self.failed.extend(o.failed.iter().cloned());
    }

    pub(crate) fn line(&self) -> String {
        format!(
            "{:3}/{:3} there | {:5.1} s each, x{:.2} ideal | still {:4} (longest {:3}) | driven/planned \
             {:.3}, /taut {:.3} | turned {:5.2} rad each, bends {:5.2} | pivots {:5} | plans {:.1} | nose first \
             {:6.1} m, flips {:2} | lost {:4}, farthest {:4.1} | overlaps {} | scrapes {}",
            self.arrived,
            self.runs,
            self.ticks as f32 * SIM_DT / self.runs.max(1) as f32,
            self.ticks as f32 * SIM_DT / self.ideal.max(0.1),
            self.still,
            self.longest,
            self.driven / self.planned.max(1.0),
            self.planned / self.taut.max(1.0),
            self.turned / self.runs.max(1) as f32,
            self.bends / self.runs.max(1) as f32,
            self.pivots,
            self.plans as f32 / self.runs.max(1) as f32,
            self.nose_first,
            self.flips,
            self.lost,
            self.farthest,
            self.overlaps,
            self.scrapes,
        )
    }
}

/// Map `query` with one army's tanks to come and nobody on it.
pub(crate) fn empty_field(lv: &Live, query: &str, army: Faction) -> SimWorld {
    let mut w = live_world(lv, query, 173, |_| army);
    for p in &mut w.players {
        p.popcap_max = 500;
    }
    w.squads.clear();
    // Nobody shoots: what is measured is the driving.
    w.field_defenses.retain(|d| d.team == 0);
    w.buildings.retain(|b| b.team == 0);
    w.step();
    w
}

/// A unit of retail squad `stem` of player 0 at `at`.
pub(crate) fn put(w: &mut SimWorld, stem: &str, at: Point, yaw: f32) -> SquadId {
    let bp = w
        .stats
        .retail_unit_blueprint(stem)
        .unwrap_or_else(|| panic!("{stem}: not fielded"))
        .clone();
    let id = w.spawn_blueprint(0, bp).expect(stem);
    movement::infantry_gait_tests::set_down(w, id, at, yaw);
    w.squads.get_mut(&id).unwrap().hold_fire = true;
    id
}

fn length(from: Point, path: &[Point]) -> f32 {
    let mut at = from;
    path.iter().map(|&p| gap(std::mem::replace(&mut at, p), p)).sum()
}

/// How long `path` is when it is pulled taut between points a metre apart on it, as far as the
/// bare ground lets a unit's middle through.
fn taut(nav: &NavGrid, from: Point, path: &[Point], agent: NavAgent) -> f32 {
    let mut line = vec![from];
    let mut at = from;
    for &p in path {
        let far = gap(at, p);
        let n = far.ceil().max(1.0) as usize;
        for m in 1..=n {
            let t = m as f32 / n as f32;
            line.push((at.0 + (p.0 - at.0) * t, at.1 + (p.1 - at.1) * t));
        }
        at = p;
    }
    let mut best = vec![f32::INFINITY; line.len()];
    best[0] = 0.0;
    for i in 0..line.len() {
        for j in i + 1..line.len() {
            let far = best[i] + gap(line[i], line[j]);
            if far < best[j] && (j == i + 1 || nav.leg_clear_for(line[i], line[j], agent)) {
                best[j] = far;
            }
        }
    }
    best[line.len() - 1]
}

fn bends(from: Point, path: &[Point]) -> f32 {
    let mut at = from;
    let mut dir: Option<f32> = None;
    let mut sum = 0.0;
    for &p in path {
        if gap(at, p) > 0.05 {
            let d = (p.0 - at.0).patan2(p.1 - at.1);
            sum += dir.map_or(0.0, |l| wrap_angle(d - l).abs());
            dir = Some(d);
            at = p;
        }
    }
    sum
}

/// The bearing of the first leg of `path` worth the name.
pub(crate) fn first_bearing(from: Point, path: &[Point]) -> f32 {
    let to = path.iter().find(|p| gap(from, **p) > 1.0);
    to.map_or(0.0, |p| (p.0 - from.0).patan2(p.1 - from.1))
}

/// Ground where a hull stands with room round it, within 8 m of `p`.
pub(crate) fn stand_near(nav: &NavGrid, p: Point, agent: NavAgent, taken: &[Point]) -> Option<Point> {
    let free = |q: Point| {
        taken.iter().all(|t| gap(*t, q) > 6.5)
            && !nav.is_blocked_world_for(q.0, q.1, agent)
            && (0..8).all(|k| {
                let (s, c) = (k as f32 * std::f32::consts::FRAC_PI_4).psin_cos();
                !nav.is_blocked_world_for(q.0 + s * 3.0, q.1 + c * 3.0, agent)
            })
    };
    (0..10).find_map(|ring| {
        (0..12).find_map(|k| {
            let (s, c) = (k as f32 * std::f32::consts::TAU / 12.0).psin_cos();
            let q = (p.0 + s * ring as f32 * 1.5, p.1 + c * ring as f32 * 1.5);
            free(q).then_some(q)
        })
    })
}

/// Ways across the map: from every point to a near, a middling and a far one, at most `most`.
pub(crate) fn ways(w: &SimWorld, agent: NavAgent, most: usize) -> Vec<(Point, Point)> {
    let nav = &w.nav;
    let spots: Vec<Point> = w
        .points
        .iter()
        .filter_map(|p| stand_near(nav, (p.x + 4.0, p.z + 3.0), agent, &[]))
        .collect();
    let mut out = Vec::new();
    for (i, &a) in spots.iter().enumerate() {
        let mut others: Vec<Point> = spots
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, p)| *p)
            .collect();
        others.sort_by(|p, q| gap(a, *p).total_cmp(&gap(a, *q)));
        for k in [0, others.len() / 3, 2 * others.len() / 3] {
            let Some(&b) = others.get(k) else { continue };
            let path = nav.find_path_for(a.0, a.1, b.0, b.1, agent);
            if path.last().is_some_and(|e| gap(*e, b) < THERE_M) {
                out.push((a, b));
            }
        }
    }
    let step = out.len().div_ceil(most.max(1)).max(1);
    out.into_iter().step_by(step).collect()
}

/// The next number of a fixed row of random ones.
fn dice(state: &mut u64) -> f32 {
    *state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    ((*state >> 40) as f32) / (1u64 << 24) as f32
}

/// Orders as a player clicks them: from anywhere a unit may stand to anywhere on the map, on a
/// wall or in a house as well, `near` to `far` metres away. The goal is where the route ends.
pub(crate) fn clicks(
    w: &SimWorld,
    agent: NavAgent,
    most: usize,
    (near, far): (f32, f32),
) -> Vec<(Point, Point)> {
    let bounds = w.playable_bounds_share(0.45);
    let (pw, ph) = (w.playable_width * 0.45, w.playable_height * 0.45);
    // The ground the bases stand on, not a closed yard.
    let home = w.points[0].clone();
    let reach = w.nav.reach_from_for(home.x + 4.0, home.z + 3.0, agent);
    let mut state = 0x5EED_0173u64;
    let mut out = Vec::new();
    for _ in 0..most * 200 {
        if out.len() == most {
            break;
        }
        let mut roll = |half: f32| (dice(&mut state) * 2.0 - 1.0) * half;
        let (a, b) = ((roll(pw), roll(ph)), (roll(pw), roll(ph)));
        let Some(a) = stand_near(&w.nav, a, agent, &[]) else { continue };
        if !bounds.contains(a.0, a.1)
            || !bounds.contains(b.0, b.1)
            || !(near..far).contains(&gap(a, b))
            || !reach.contains(a.0, a.1)
        {
            continue;
        }
        out.push((a, b));
    }
    out
}

/// The room (m) across the way `dir` at `p`, up to 12 m either side.
fn room_across(nav: &NavGrid, p: Point, dir: Point, agent: NavAgent) -> f32 {
    let side = |s: f32| {
        (1..=24)
            .map(|k| k as f32 * 0.5)
            .find(|d| nav.is_blocked_world_for(p.0 + dir.1 * d * s, p.1 - dir.0 * d * s, agent))
            .unwrap_or(12.0)
    };
    side(1.0) + side(-1.0)
}

/// The narrowest places on the ways across the map, each with a stretch of the way before and
/// behind it: where columns meet. `(from, to, room)`, narrowest first.
pub(crate) fn chokes(w: &SimWorld, agent: NavAgent, most: usize) -> Vec<(Point, Point, f32)> {
    const RUN_UP_M: f32 = 32.0;
    let nav = &w.nav;
    let mut found: Vec<(f32, Point, Point, Point)> = Vec::new();
    let all = ways(w, agent, 60).into_iter().chain(clicks(w, agent, 60, (60.0, 200.0)));
    for (a, b) in all {
        let mut at = a;
        // The way in steps of a metre.
        let mut line = vec![a];
        for p in nav.find_path_for(a.0, a.1, b.0, b.1, agent) {
            let far = gap(at, p);
            for m in 1..=far as usize {
                let t = m as f32 / far;
                line.push((at.0 + (p.0 - at.0) * t, at.1 + (p.1 - at.1) * t));
            }
            at = p;
        }
        let end = *line.last().unwrap();
        if gap(end, b) > THERE_M {
            continue;
        }
        let run = RUN_UP_M as usize;
        if line.len() < 2 * run + 2 {
            continue;
        }
        let narrow = (run..line.len() - run)
            .map(|i| {
                let (p, q) = (line[i - 1], line[i + 1]);
                let far = gap(p, q).max(1e-3);
                let dir = ((q.0 - p.0) / far, (q.1 - p.1) / far);
                (room_across(nav, line[i], dir, agent), i)
            })
            .min_by(|p, q| p.0.total_cmp(&q.0).then(p.1.cmp(&q.1)));
        if let Some((room, i)) = narrow {
            found.push((room, line[i], line[i - run], line[i + run]));
        }
    }
    found.sort_by(|p, q| p.0.total_cmp(&q.0).then(p.1.0.total_cmp(&q.1.0)).then(p.1.1.total_cmp(&q.1.1)));
    let mut out: Vec<(f32, Point, Point, Point)> = Vec::new();
    for c in found {
        if out.iter().all(|o| gap(o.1, c.1) > 12.0) {
            out.push(c);
        }
    }
    out.into_iter().take(most).map(|(room, _, a, b)| (a, b, room)).collect()
}

/// Something a hull cannot crush stands less than 1.5 m from its middle.
fn scrapes(nav: &NavGrid, at: Point, agent: NavAgent) -> bool {
    (0..12).any(|k| {
        let (s, c) = (k as f32 * std::f32::consts::TAU / 12.0).psin_cos();
        nav.is_blocked_world_for(at.0 + s * 1.5, at.1 + c * 1.5, agent)
    })
}

/// What to follow a unit by.
struct Track {
    id: SquadId,
    goal: Point,
    trail: Vec<Point>,
    yaw: f32,
    march: Option<f32>,
    still_run: u32,
    halted: Option<u32>,
    reversed: bool,
    lost: Vec<(u32, Point, Point)>,
}

/// Follow `ids`, which have their orders, until all have halted or `limit` seconds are over.
pub(crate) fn follow(w: &mut SimWorld, ids: &[SquadId], limit: u32, what: &str) -> Tally {
    let mut t = Tally::default();
    let mut tracks: Vec<Track> = ids
        .iter()
        .map(|id| {
            let sq = &w.squads[id];
            let at = (sq.x, sq.z);
            t.runs += 1;
            t.planned += length(at, &sq.waypoints);
            t.bends += bends(at, &sq.waypoints);
            t.ideal += length(at, &sq.waypoints) / sq.speed.max(0.5);
            t.taut += taut(&w.nav, at, &sq.waypoints, sq.nav_agent());
            Track {
                id: *id,
                goal: sq.waypoints.last().copied().unwrap_or(at),
                trail: vec![at],
                yaw: sq.facing_yaw,
                march: None,
                still_run: 0,
                halted: None,
                reversed: matches!(sq.order, OrderKind::ReverseMove { .. }),
                lost: Vec::new(),
            }
        })
        .collect();
    let traced = std::env::var("PATH_TRACE").is_ok();
    let mut trace = String::new();
    let mut idle_for = 0;
    let searched = crate::pathing::searches();
    for tick in 0..limit * SIM_TICK_HZ {
        w.step();
        let mut busy = false;
        for k in &mut tracks {
            let sq = &w.squads[&k.id];
            let at = (sq.x, sq.z);
            let was = *k.trail.last().unwrap();
            let (dx, dz) = (at.0 - was.0, at.1 - was.1);
            let made = dx.phypot(dz);
            k.trail.push(at);
            let turned = wrap_angle(sq.facing_yaw - k.yaw);
            k.yaw = sq.facing_yaw;
            if sq.role.is_vehicle() {
                t.turned += turned.abs();
            } else {
                if made > 0.05 {
                    let dir = dx.patan2(dz);
                    t.turned += k.march.map_or(0.0, |m| wrap_angle(dir - m).abs());
                    k.march = Some(dir);
                }
                for o in sq.slot_offsets.iter().take(sq.models as usize) {
                    let off = o.0.phypot(o.1);
                    if off > 12.0 {
                        k.lost.push((tick, at, (at.0 + o.0, at.1 + o.1)));
                    }
                    t.lost += u32::from(off > 12.0);
                    t.farthest = t.farthest.max(off);
                }
            }
            if sq.target_pos.is_none() && sq.order == OrderKind::None {
                k.halted.get_or_insert(tick);
                continue;
            }
            k.halted = None;
            busy = true;
            t.ticks += 1;
            t.driven += made;
            t.pivots += u32::from(sq.hull_pivoting && !sq.uses_wheeled_drive());
            if sq.role.is_vehicle() {
                t.scrapes += u32::from(scrapes(&w.nav, at, sq.nav_agent()));
            }
            if k.reversed && made > 0.05 {
                let (s, c) = sq.facing_yaw.psin_cos();
                if dx * s + dz * c > 0.02 {
                    t.nose_first += made;
                }
            }
            let n = k.trail.len();
            let turning = sq.hull_pivoting && turned.abs() > 0.01;
            if n > STILL_TICKS && !turning && gap(k.trail[n - 1 - STILL_TICKS], at) < STILL_M {
                t.still += 1;
                k.still_run += 1;
                t.longest = t.longest.max(k.still_run);
            } else {
                k.still_run = 0;
            }
        }
        for (i, a) in tracks.iter().enumerate() {
            for b in &tracks[i + 1..] {
                let (p, q) = (&w.squads[&a.id], &w.squads[&b.id]);
                if p.role.is_vehicle() && q.role.is_vehicle() {
                    t.overlaps += u32::from(gap((p.x, p.z), (q.x, q.z)) < 3.0);
                }
            }
        }
        if traced && tick % 4 == 0 {
            for k in &tracks {
                let sq = &w.squads[&k.id];
                let to = sq.target_pos.unwrap_or((0.0, 0.0));
                trace += &format!(
                    "\n      {tick:4} {} ({:6.1},{:6.1}) yaw {:5.2} v {:4.1} -> ({:6.1},{:6.1}) {} left{}",
                    k.id, sq.x, sq.z, sq.facing_yaw, sq.cur_speed, to.0, to.1, sq.waypoints.len(),
                    if sq.hull_pivoting { " pivots" } else { "" },
                );
            }
        }
        idle_for = if busy { 0 } else { idle_for + 1 };
        if idle_for > 24 {
            break;
        }
    }
    t.plans = crate::pathing::searches() - searched;
    for k in &tracks {
        let sq = &w.squads[&k.id];
        let at = (sq.x, sq.z);
        t.under_way += u32::from(k.halted.is_none());
        t.short = t.short.max(gap(at, k.goal));
        if k.halted.is_some() && gap(at, k.goal) <= THERE_M {
            t.arrived += 1;
        } else {
            t.failed.push(format!(
                "{what}: {} from ({:.1}, {:.1}) to ({:.1}, {:.1}) is at ({:.1}, {:.1}), {:.1} m short{}",
                sq.retail_squad,
                k.trail[0].0,
                k.trail[0].1,
                k.goal.0,
                k.goal.1,
                at.0,
                at.1,
                gap(at, k.goal),
                if k.halted.is_some() { ", halted" } else { "" },
            ));
            t.failed.last_mut().unwrap().push_str(&trace);
        }
        if traced && let (Some(a), Some(b)) = (k.lost.first(), k.lost.last()) {
            t.failed.push(format!("{what}: {} man-ticks behind, {a:.1?} .. {b:.1?}, from {:.1?} to {:.1?}", k.lost.len(), k.trail[0], k.goal));
        }
        if k.reversed && flipped(&k.trail, &w.squads[&k.id]) {
            t.flips += 1;
            t.failed.push(format!("{what}: turned round, from {:?} to {:?}{trace}", k.trail[0], k.goal));
        }
    }
    t
}

/// A hull that was to back all the way stands nose first on the way it came by.
fn flipped(trail: &[Point], sq: &Squad) -> bool {
    let end = *trail.last().unwrap();
    let Some(from) = trail.iter().rev().find(|p| gap(**p, end) > 6.0) else {
        return false;
    };
    let came = (end.0 - from.0).patan2(end.1 - from.1);
    let off_tail = wrap_angle(sq.facing_yaw + std::f32::consts::PI - came).abs();
    off_tail > FLIP_RAD
}

pub(crate) fn go(w: &mut SimWorld, id: SquadId, to: Point) {
    movement::infantry_gait_tests::go(w, id, to.0, to.1, None);
}

pub(crate) fn back(w: &mut SimWorld, id: SquadId, to: Point) {
    w.apply_commands(
        0,
        &[SimCommand::ReverseMove {
            squad_id: id,
            x: to.0,
            z: to.1,
        }],
    );
}

fn agent_of(w: &SimWorld, stem: &str) -> NavAgent {
    let mut w = w.clone();
    let id = put(&mut w, stem, (0.0, 0.0), 0.0);
    w.squads[&id].nav_agent()
}

/// One unit at a time on every way.
pub(crate) fn solo(base: &SimWorld, stem: &str, most: usize) -> Tally {
    let agent = agent_of(base, stem);
    let mut t = Tally::default();
    for (a, b) in ways(base, agent, most) {
        let mut w = base.clone();
        let id = put(&mut w, stem, a, 0.0);
        go(&mut w, id, b);
        t.add(&follow(&mut w, &[id], 120, "solo"));
    }
    t
}

/// One tank backs every way, its tail to the way to begin with.
pub(crate) fn reverse(base: &SimWorld, stem: &str, most: usize) -> Tally {
    let agent = agent_of(base, stem);
    let mut t = Tally::default();
    for (a, b) in ways(base, agent, most) {
        let path = base.nav.find_path_for(a.0, a.1, b.0, b.1, agent);
        let mut w = base.clone();
        let yaw = wrap_angle(first_bearing(a, &path) + std::f32::consts::PI);
        let id = put(&mut w, stem, a, yaw);
        back(&mut w, id, b);
        t.add(&follow(&mut w, &[id], 150, "reverse"));
    }
    t
}

/// `with` hulls one way through each choke and `against` the other way.
pub(crate) fn convoy(
    base: &SimWorld,
    stem: &str,
    (with, against): (usize, usize),
    most: usize,
) -> Tally {
    let agent = agent_of(base, stem);
    let mut t = Tally::default();
    for (a, b, room) in chokes(base, agent, most) {
        let mut w = base.clone();
        let mut sides: Vec<(Point, Point)> = Vec::new();
        let (mut at_a, mut at_b) = (Vec::new(), Vec::new());
        for _ in 0..with.max(against) {
            at_a.extend(stand_near(&base.nav, a, agent, &at_a));
            at_b.extend(stand_near(&base.nav, b, agent, &at_b));
        }
        if at_a.len() < with.max(against) || at_b.len() < with.max(against) {
            continue;
        }
        sides.extend((0..with).map(|i| (at_a[i], at_b[i])));
        sides.extend((0..against).map(|i| (at_b[i], at_a[i])));
        let ids: Vec<SquadId> = sides
            .iter()
            .map(|&(from, to)| {
                let path = base.nav.find_path_for(from.0, from.1, to.0, to.1, agent);
                put(&mut w, stem, from, first_bearing(from, &path))
            })
            .collect();
        for (id, (_, to)) in ids.iter().zip(&sides) {
            go(&mut w, *id, *to);
        }
        t.add(&follow(
            &mut w,
            &ids,
            90,
            &format!("{with}+{against} through {room:.1} m"),
        ));
    }
    t
}

/// One squad on foot on every way, hopping walls or not.
pub(crate) fn walk(base: &SimWorld, stem: &str, vaults: bool, most: usize) -> Tally {
    let mut t = Tally::default();
    for (a, b) in ways(base, NavAgent::Infantry, most) {
        let mut w = base.clone();
        w.set_auto_vault(0, vaults);
        let id = put(&mut w, stem, a, 0.0);
        w.step();
        go(&mut w, id, b);
        t.add(&follow(&mut w, &[id], 150, "walk"));
    }
    t
}

/// One unit at a time, from anywhere to anywhere.
pub(crate) fn click(base: &SimWorld, stem: &str, most: usize, span: (f32, f32)) -> Tally {
    let agent = agent_of(base, stem);
    let mut t = Tally::default();
    for (i, (a, b)) in clicks(base, agent, most, span).into_iter().enumerate() {
        let mut w = base.clone();
        let id = put(&mut w, stem, a, i as f32 * 2.4);
        go(&mut w, id, b);
        t.add(&follow(&mut w, &[id], 150, "click"));
    }
    t
}

/// One tank backs from anywhere to anywhere, looking anywhere to begin with.
pub(crate) fn back_click(base: &SimWorld, stem: &str, most: usize, span: (f32, f32)) -> Tally {
    let agent = agent_of(base, stem);
    let mut t = Tally::default();
    for (i, (a, b)) in clicks(base, agent, most, span).into_iter().enumerate() {
        let mut w = base.clone();
        let path = base.nav.find_path_for(a.0, a.1, b.0, b.1, agent);
        // Its tail up to 60 degrees off the way.
        let off = (i % 5) as f32 * 0.5 - 1.0;
        let yaw = wrap_angle(first_bearing(a, &path) + std::f32::consts::PI + off);
        let id = put(&mut w, stem, a, yaw);
        back(&mut w, id, b);
        t.add(&follow(&mut w, &[id], 150, "back"));
    }
    t
}

/// A tank on its way forward for four seconds that is told to back to where it came from.
pub(crate) fn turnabout(base: &SimWorld, stem: &str, most: usize) -> Tally {
    let agent = agent_of(base, stem);
    let mut t = Tally::default();
    for (a, b) in clicks(base, agent, most, (40.0, 120.0)) {
        let mut w = base.clone();
        let path = base.nav.find_path_for(a.0, a.1, b.0, b.1, agent);
        let id = put(&mut w, stem, a, first_bearing(a, &path));
        go(&mut w, id, b);
        for _ in 0..10 * SIM_TICK_HZ {
            w.step();
        }
        back(&mut w, id, a);
        t.add(&follow(&mut w, &[id], 90, "turnabout"));
    }
    t
}

/// A player who clicks the same spot again and again, a little beside it each time.
pub(crate) fn spam(base: &SimWorld, stem: &str, most: usize) -> Tally {
    let agent = agent_of(base, stem);
    let mut t = Tally::default();
    for (a, b) in clicks(base, agent, most, (40.0, 120.0)) {
        let mut w = base.clone();
        let id = put(&mut w, stem, a, 0.0);
        go(&mut w, id, b);
        let planned = w.squads[&id].waypoints.clone();
        let mut part = Tally::default();
        for k in 0..12u32 {
            let off = [(0.4, 0.0), (0.0, 0.4), (-0.4, 0.0), (0.0, -0.4)][k as usize % 4];
            let was = (w.squads[&id].x, w.squads[&id].z);
            let yaw = w.squads[&id].facing_yaw;
            for _ in 0..5 {
                w.step();
            }
            let sq = &w.squads[&id];
            part.ticks += 5;
            part.driven += gap(was, (sq.x, sq.z));
            part.turned += wrap_angle(sq.facing_yaw - yaw).abs();
            go(&mut w, id, (b.0 + off.0, b.1 + off.1));
        }
        let rest = follow(&mut w, &[id], 150, "spam");
        part.add(&rest);
        part.planned = length(a, &planned);
        part.bends = bends(a, &planned);
        part.ideal = part.planned / w.squads[&id].speed;
        part.taut = taut(&base.nav, a, &planned, agent);
        t.add(&part);
    }
    t
}

/// Hulls sent through each choke past one of their own side that stands in it.
pub(crate) fn past_parked(base: &SimWorld, stem: &str, most: usize) -> Tally {
    let agent = agent_of(base, stem);
    let mut t = Tally::default();
    for (a, b, room) in chokes(base, agent, most) {
        let path = base.nav.find_path_for(a.0, a.1, b.0, b.1, agent);
        // Half way along.
        let (mut at, mut left) = (a, length(a, &path) * 0.5);
        for &p in &path {
            let far = gap(at, p);
            if far >= left {
                at = (at.0 + (p.0 - at.0) * left / far, at.1 + (p.1 - at.1) * left / far);
                break;
            }
            left -= far;
            at = p;
        }
        let mut w = base.clone();
        put(&mut w, stem, at, first_bearing(a, &path));
        let mut taken = Vec::new();
        for _ in 0..2 {
            taken.extend(stand_near(&base.nav, a, agent, &taken));
        }
        let ids: Vec<SquadId> = taken
            .iter()
            .map(|&p| put(&mut w, stem, p, first_bearing(a, &path)))
            .collect();
        for (i, id) in ids.iter().enumerate() {
            go(&mut w, *id, (b.0 + i as f32 * 6.0, b.1));
        }
        t.add(&follow(&mut w, &ids, 90, &format!("past a parked one, {room:.1} m")));
    }
    t
}

/// A mixed group under one order, spread out as the client spreads it: in a row, 5 m apart.
pub(crate) fn group(base: &SimWorld, most: usize) -> Tally {
    const GROUP: [&str; 7] = [FOOT, FOOT, MG, HALFTRACK, MEDIUM, MEDIUM, HEAVY];
    let agent = NavAgent::Tracked;
    let mut t = Tally::default();
    for (a, b) in clicks(base, agent, most, (60.0, 180.0)) {
        let mut w = base.clone();
        let mut at = Vec::new();
        for _ in GROUP {
            at.extend(stand_near(&base.nav, a, agent, &at));
        }
        if at.len() < GROUP.len() {
            continue;
        }
        let ids: Vec<SquadId> = GROUP.iter().zip(&at).map(|(s, p)| put(&mut w, s, *p, 0.0)).collect();
        for (i, id) in ids.iter().enumerate() {
            go(&mut w, *id, (b.0 + (i as f32 - 3.0) * 5.0, b.1));
        }
        t.add(&follow(&mut w, &ids, 150, "group"));
    }
    t
}

/// The armies' cars, half-tracks, medium and heavy tanks: `(army, retail squad)`.
pub(crate) const CAR: &str = "scoutcar_sdkfz222_mp";
pub(crate) const HALFTRACK: &str = "sdkfz_251_halftrack_squad_mp";
pub(crate) const MEDIUM: &str = "panzer_iv_squad_mp";
pub(crate) const HEAVY: &str = "tiger_squad_mp";
pub(crate) const FOOT: &str = "grenadier_squad_mp";
pub(crate) const GUN: &str = "pak40_75mm_at_gun_squad_mp";
pub(crate) const MG: &str = "mg42_heavy_machine_gun_squad_mp";

/// The whole benchmark: `cargo test --release -p poz2-sim --lib bench_retail_pathfinding --
/// --ignored --nocapture`.
#[test]
#[ignore = "prints numbers; needs the installed game"]
fn bench_retail_pathfinding() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    type Job<'a> = (&'a str, Box<dyn Fn(&SimWorld) -> Tally + Send + Sync>);
    let jobs: Vec<Job> = vec![
        ("solo car", Box::new(|w| solo(w, CAR, 24))),
        ("solo halftrack", Box::new(|w| solo(w, HALFTRACK, 24))),
        ("solo medium", Box::new(|w| solo(w, MEDIUM, 24))),
        ("solo heavy", Box::new(|w| solo(w, HEAVY, 24))),
        ("reverse medium", Box::new(|w| reverse(w, MEDIUM, 24))),
        ("reverse heavy", Box::new(|w| reverse(w, HEAVY, 24))),
        ("reverse car", Box::new(|w| reverse(w, CAR, 24))),
        ("convoy 4 same", Box::new(|w| convoy(w, MEDIUM, (4, 0), 12))),
        ("convoy 1 v 1", Box::new(|w| convoy(w, MEDIUM, (1, 1), 12))),
        ("convoy 2 v 2", Box::new(|w| convoy(w, MEDIUM, (2, 2), 12))),
        ("convoy cars", Box::new(|w| convoy(w, CAR, (2, 2), 12))),
        ("convoy 4 v 4", Box::new(|w| convoy(w, MEDIUM, (4, 4), 12))),
        ("convoy heavy", Box::new(|w| convoy(w, HEAVY, (2, 2), 12))),
        ("past parked", Box::new(|w| past_parked(w, MEDIUM, 16))),
        ("click car", Box::new(|w| click(w, CAR, 60, (30.0, 200.0)))),
        ("click halftrack", Box::new(|w| click(w, HALFTRACK, 60, (30.0, 200.0)))),
        ("click medium", Box::new(|w| click(w, MEDIUM, 60, (30.0, 200.0)))),
        ("click heavy", Box::new(|w| click(w, HEAVY, 60, (30.0, 200.0)))),
        ("click short", Box::new(|w| click(w, MEDIUM, 60, (3.0, 25.0)))),
        ("click short car", Box::new(|w| click(w, CAR, 60, (3.0, 25.0)))),
        ("back medium", Box::new(|w| back_click(w, MEDIUM, 40, (15.0, 120.0)))),
        ("back car", Box::new(|w| back_click(w, CAR, 40, (15.0, 120.0)))),
        ("turnabout", Box::new(|w| turnabout(w, MEDIUM, 30))),
        ("turnabout car", Box::new(|w| turnabout(w, CAR, 30))),
        ("spam medium", Box::new(|w| spam(w, MEDIUM, 30))),
        ("spam car", Box::new(|w| spam(w, CAR, 30))),
        ("spam foot", Box::new(|w| spam(w, FOOT, 30))),
        ("click foot", Box::new(|w| click(w, FOOT, 60, (20.0, 150.0)))),
        ("click gun", Box::new(|w| click(w, GUN, 40, (20.0, 150.0)))),
        ("group", Box::new(|w| group(w, 16))),
        ("walk", Box::new(|w| walk(w, FOOT, false, 24))),
        ("walk, vaulting", Box::new(|w| walk(w, FOOT, true, 24))),
        ("walk, gun team", Box::new(|w| walk(w, MG, false, 24))),
    ];
    let only = std::env::var("PATH_BENCH").unwrap_or_default();
    let fields: Vec<SimWorld> = MAPS
        .iter()
        .map(|q| empty_field(&lv, q, Faction::Wehrmacht))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(std::collections::BTreeMap::new());
    std::thread::scope(|s| {
        for _ in 0..12 {
            s.spawn(|| loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let (j, m) = (k / MAPS.len(), k % MAPS.len());
                let Some((name, job)) = jobs.get(j) else { break };
                if name.contains(&only) {
                    let t = job(&fields[m]);
                    done.lock().unwrap().insert((j, m), t);
                }
            });
        }
    });
    let done = done.into_inner().unwrap();
    for (j, (name, _)) in jobs.iter().enumerate() {
        let mut all = Tally::default();
        for (m, map) in MAPS.iter().enumerate() {
            if let Some(t) = done.get(&(j, m)) {
                println!("{name:15} {map:24} {}", t.line());
                all.add(t);
            }
        }
        if all.runs > 0 {
            println!("{name:15} {:24} {}", "ALL", all.line());
            for f in &all.failed {
                println!("    {f}");
            }
        }
    }
}

/// Clicks on ground the unit can reach whose route ends somewhere else.
#[test]
#[ignore = "prints numbers; needs the installed game"]
fn bench_cut_short() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for q in MAPS {
        let w = empty_field(&lv, q, Faction::Wehrmacht);
        for agent in [
            NavAgent::Infantry,
            NavAgent::Wheeled,
            NavAgent::LightTracked,
            NavAgent::Tracked,
            NavAgent::HeavyTracked,
        ] {
            let all = clicks(&w, agent, 200, (20.0, 250.0));
            let (mut short, mut lost) = (Vec::new(), 0);
            let (mut spent, mut worst) = (0.0f64, 0.0f64);
            for (a, b) in &all {
                let clock = std::time::Instant::now();
                let end = w.nav.find_path_for(a.0, a.1, b.0, b.1, agent).last().copied().unwrap_or(*a);
                let ms = clock.elapsed().as_secs_f64() * 1e3;
                (spent, worst) = (spent + ms, worst.max(ms));
                if gap(end, *b) > 5.0 {
                    let there = w.nav.reach_from_for(a.0, a.1, agent).contains(b.0, b.1);
                    lost += u32::from(!there);
                    if there {
                        short.push((*a, *b, end));
                    }
                }
            }
            println!("{q} {agent:?}: {} clicks, {:.2} ms a route, worst {worst:.1}, {lost} out of reach, {} cut short {:.0?}", all.len(), spent / all.len().max(1) as f64, short.len(), &short[..short.len().min(4)]);
        }
    }
}

/// Routes that go a long way round, and ground no route leads to.
#[test]
#[ignore = "prints numbers; needs the installed game"]
fn bench_detours() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for q in MAPS {
        let w = empty_field(&lv, q, Faction::Wehrmacht);
        let (gw, gh) = w.nav.dims();
        println!("{q}: {gw} x {gh} cells on {} x {} m", w.playable_width, w.playable_height);
        for (name, agent) in [
            ("foot", NavAgent::Infantry),
            ("vaulting", NavAgent::InfantryVaulting),
            ("car", NavAgent::Wheeled),
            ("light", NavAgent::LightTracked),
            ("medium", NavAgent::Tracked),
            ("heavy", NavAgent::HeavyTracked),
        ] {
            let home = &w.points[0];
            let reach = w.nav.reach_from_for(home.x + 4.0, home.z + 3.0, agent);
            let (mut open, mut cut_off) = (0u32, 0u32);
            for z in 0..gh {
                for x in 0..gw {
                    let p = w.nav.cell_center(x, z);
                    if !w.nav.is_blocked_world_for(p.0, p.1, agent) {
                        open += 1;
                        cut_off += u32::from(!reach.contains(p.0, p.1));
                    }
                }
            }
            let mut found: Vec<(f32, Point, Point, f32)> = clicks(&w, agent, 150, (20.0, 150.0))
                .into_iter()
                .map(|(a, b)| {
                    let path = w.nav.find_path_for(a.0, a.1, b.0, b.1, agent);
                    let end = path.last().copied().unwrap_or(a);
                    (length(a, &path) / gap(a, end).max(5.0), a, b, gap(end, b))
                })
                .collect();
            found.sort_by(|p, q| q.0.total_cmp(&p.0));
            let mean = found.iter().map(|f| f.0).sum::<f32>() / found.len() as f32;
            let short = found.iter().filter(|f| f.3 > 6.0).count();
            println!(
                "  {name:9} open {open:6}, cut off {:4.1}% | way/straight {mean:.3} | {short} of {} end > 6 m off",
                100.0 * cut_off as f32 / open.max(1) as f32,
                found.len(),
            );
            for (r, a, b, off) in found.iter().take(4) {
                println!("      x{r:.2} {a:.0?} -> {b:.0?}, {off:.1} m off");
            }
        }
    }
}

/// How units get about in matches between AIs, and what a tick costs.
#[test]
#[ignore = "prints numbers; needs the installed game"]
fn bench_match_movement() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    std::thread::scope(|s| {
        for q in MAPS {
            for seed in [1u64, 2, 3] {
                let lv = &lv;
                s.spawn(move || println!("{}", match_line(lv, q, seed)));
            }
        }
    });
}

fn match_line(lv: &Live, q: &str, seed: u64) -> String {
    use Faction::{British, Okw, Soviet, UsForces, Wehrmacht};
    let army = |i: usize| [Soviet, UsForces, British, Soviet, Wehrmacht, Okw, Wehrmacht, Okw][i];
    let starts = lv_side(lv, q);
    let mut w = live_world(lv, q, seed, |i| army(if i < starts { i } else { 4 + i - starts }));
    let mut ais = crate::cover::wall_hopping_and_mines_tests::level_ais(&w, 14);
    let mut trails: BTreeMap<SquadId, Vec<Point>> = BTreeMap::new();
    // Unit-ticks under way, standing: cars and tanks, then foot.
    let mut n = [[0u32; 2]; 2];
    let (mut worst, mut spent) = (0.0f64, 0.0f64);
    let mut worst_at = (0, 0);
    let before = crate::pathing::searches();
    let acts = crate::movement::travel_progress::acts();
    while w.tick < 6 * 60 * u64::from(SIM_TICK_HZ) && w.winner_team.is_none() {
        crate::cover::wall_hopping_and_mines_tests::drive_ais(&mut w, &mut ais);
        let (clock, searched) = (std::time::Instant::now(), crate::pathing::searches());
        w.step();
        let ms = clock.elapsed().as_secs_f64() * 1e3;
        spent += ms;
        if ms > worst {
            worst_at = (w.tick, crate::pathing::searches() - searched);
        }
        worst = worst.max(ms);
        for sq in w.squads.values() {
            let t = trails.entry(sq.id).or_default();
            if sq.target_pos.is_none()
                || sq.garrisoned_in.is_some()
                || sq.boarded_in.is_some()
                || sq.is_held_by_pin()
                || sq.packup_timer_secs > 0.0
                || sq.engine_destroyed
                || sq.crew_shocked_ticks > 0
            {
                t.clear();
                continue;
            }
            t.push((sq.x, sq.z));
            let k = usize::from(!sq.role.is_vehicle());
            n[k][0] += 1;
            if t.len() > STILL_TICKS && gap(t[t.len() - 1 - STILL_TICKS], (sq.x, sq.z)) < STILL_M {
                n[k][1] += 1;
            }
        }
    }
    let now = crate::movement::travel_progress::acts();
    let ticks = w.tick.max(1);
    format!(
        "{q:24} seed {seed}: vehicles {:6} unit-ticks, {:4} standing ({:.2}%) | foot {:6}, {:4} ({:.2}%) | \
         searches {:.2} a tick | re-planned {}, gave up {}, near {} | {:.2} ms a tick, worst {:.1} (tick {}, {} searches)",
        n[0][0],
        n[0][1],
        100.0 * n[0][1] as f32 / n[0][0].max(1) as f32,
        n[1][0],
        n[1][1],
        100.0 * n[1][1] as f32 / n[1][0].max(1) as f32,
        f64::from(crate::pathing::searches() - before) / ticks as f64,
        now[0] - acts[0],
        now[1] - acts[1],
        now[2] - acts[2],
        spent / ticks as f64,
        worst,
        worst_at.0,
        worst_at.1,
    )
}

/// Players a side on map `q`.
fn lv_side(lv: &Live, q: &str) -> usize {
    let starts = ScenarioMap::load_from_vfs(&lv.vfs, q).expect(q).team_starting_positions();
    starts[0].len().min(starts[1].len()).clamp(1, 4)
}
