//! Milestone 85 (BUG-594, BUG-596, BUG-603): vehicles that hung.
//!
//! In 100 matches between AIs 151 vehicles had somewhere to go and got no four metres away for
//! a quarter of a minute or longer, 254 minutes in all, four supply trucks among them for good.
//! Three things kept most of them there, and each has its answer here:
//!
//! - **The route** ([`route_round`]). A hull keeps 2.6 m off every structure and house, and a
//!   waypoint nearer than that was pushed out, with no look at what lay there: into a hedge,
//!   off the map, behind the next building. Now a point moves only onto ground a hull can
//!   stand on and drive on from; where there is none it stays, and the vehicle squeezes by.
//! - **The gap** ([`Solid`]). 2.6 m is comfort, [`HULL_SQUEEZE_M`] is what a hull needs. The
//!   planner knew neither and led through lanes 45 cm wide; now it knows the second
//!   ([`crate::pathing::NavGrid::set_hull_room`]).
//! - **The step** ([`HullGround::step`]). What stops a hull it goes along. It used to be
//!   shoved a quarter of a metre to the side, and back the tick after.
//!
//! And a car looks along its curve before it drives it ([`HullGround::curve_shut`]): where
//! something stands on it, it backs and fills.

use poz2_map::portable_math::PortableMath;
use crate::garrison::house_footprints::HouseBox;
use crate::pathing::{NavAgent, NavGrid};
use crate::{
    STRUCTURE_VEHICLE_CLEARANCE, SimWorld, Squad, WHEELED_CURVE_RAD, detour_around_disc, dist_sq,
    project_outside_discs, segment_disc_hit, wrap_angle,
};

/// `(x, z, radius)`.
type Disc = (f32, f32, f32);
type Point = (f32, f32);

/// The least room (m) between a hull's middle and a building where it has to squeeze by: half
/// the widest one and a hand's breadth (a Tiger is 3.6 m wide over its tracks).
pub(crate) const HULL_SQUEEZE_M: f32 = 1.9;
/// What a waypoint beside a building tries, in turn, to keep off it.
const ROUTE_PADS_M: [f32; 3] = [STRUCTURE_VEHICLE_CLEARANCE, 2.25, HULL_SQUEEZE_M];
/// A leg cuts a building's clearance when it passes this deep (as a share) inside it: one that
/// only grazes it is driven along the rim.
const LEG_CUTS: f32 = 0.6;
/// A corner keeps so much (m) farther off than the leg it bends.
const CORNER_GAIN_M: f32 = 0.1;
/// Corners one pass puts into a route, and points one may have.
const MOST_CORNERS: usize = 8;
const MOST_POINTS: usize = 64;
/// How far (m) round a waypoint no hull can stand on another is looked for.
const LOOK_ROUND_M: f32 = 4.0;
/// A step along an obstacle gets a hull on when so much of it leads its way.
const GETS_ON: f32 = 0.3;
/// It moves so far (m) aside for a corner it clips ...
const ASIDE_M: f32 = 1.0;
/// ... where so much (m) of the way ahead is free, and at least so far (m) a tick.
const FREE_AHEAD_M: f32 = 0.5;
const ASIDE_STEP_M: f32 = 0.1;
/// It looks past a corner of its way from so far (m) before it.
const LOOKS_PAST_M: f32 = 12.0;
/// ... that lies farther than this (rad) off either end of it.
const LOOKS_PAST_RAD: f32 = 0.3;
/// A standing vehicle is moved out of a building's clearance so far (m) a tick.
const MAKE_ROOM_M: f32 = 0.15;
/// ... and out from under a new one so far: a Stuart was thrown three and a half metres at once
/// when a command post was founded beside it.
const PUT_OUT_M: f32 = 0.35;

/// What no hull drives through, as it stands on the field.
#[derive(Debug, Clone, Default)]
pub(crate) struct Solid {
    /// Base structures, rubble and capture flags.
    pub discs: Vec<Disc>,
    pub houses: Vec<HouseBox>,
}

impl Solid {
    pub(crate) fn len(&self) -> usize {
        self.discs.len() + self.houses.len()
    }

    /// The middle of the `k`th of them and how far it reaches from there.
    pub(crate) fn reach(&self, k: usize) -> Disc {
        self.discs.get(k).copied().unwrap_or_else(|| {
            let h = &self.houses[k - self.discs.len()];
            (h.at.0, h.at.1, h.half.0.phypot(h.half.1))
        })
    }

    /// How far (m) `p` is from the `k`th; negative within it.
    pub(crate) fn gap(&self, k: usize, p: Point) -> f32 {
        match self.discs.get(k) {
            Some(d) => (p.0 - d.0).phypot(p.1 - d.1) - d.2,
            None => self.houses[k - self.discs.len()].gap(p),
        }
    }

    /// How far (m) `p` is from the nearest of them.
    pub(crate) fn room(&self, p: Point) -> f32 {
        (0..self.len())
            .map(|k| self.gap(k, p))
            .fold(f32::INFINITY, f32::min)
    }

    /// Those within `reach` metres of `p`.
    fn near(&self, p: Point, reach: f32) -> Self {
        Self {
            discs: self
                .discs
                .iter()
                .copied()
                .filter(|d| dist_sq(p.0, p.1, d.0, d.1) < (d.2 + reach).powi(2))
                .collect(),
            houses: self
                .houses
                .iter()
                .copied()
                .filter(|h| h.near(p, reach))
                .collect(),
        }
    }

    /// `p`, or the spot `least` metres off whatever is nearer to it than that.
    fn out(&self, mut p: Point, least: f32) -> Point {
        for _ in 0..4 {
            let nearest = (0..self.len())
                .map(|k| (self.gap(k, p), k))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((gap, k)) = nearest.filter(|n| n.0 < least) else {
                break;
            };
            let (x, z) = match self.discs.get(k) {
                Some(d) => {
                    let (x, z) = (p.0 - d.0, p.1 - d.1);
                    let far = x.phypot(z).max(1e-3);
                    (x / far, z / far)
                }
                None => self.houses[k - self.discs.len()].away(p),
            };
            let by = least + 0.01 - gap;
            p = (p.0 + x * by, p.1 + z * by);
        }
        p
    }
}

/// How much (m) nearer to one of `rings` the straight way `a → b` leads than either of its
/// ends is, within its clearance.
fn cut(rings: &[Disc], a: Point, b: Point) -> f32 {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let len2 = (dx * dx + dz * dz).max(1e-6);
    rings
        .iter()
        .map(|&(x, z, r)| {
            let gap = |p: Point| (p.0 - x).phypot(p.1 - z);
            let t = (((x - a.0) * dx + (z - a.1) * dz) / len2).clamp(0.0, 1.0);
            let ends = gap(a).min(gap(b)).min(r + STRUCTURE_VEHICLE_CLEARANCE);
            ends - gap((a.0 + dx * t, a.1 + dz * t))
        })
        .fold(0.0, f32::max)
}

/// Whether `p` lies in the clearance of any of `rings`.
fn in_ring(rings: &[Disc], p: Point) -> bool {
    let pad = STRUCTURE_VEHICLE_CLEARANCE - 0.02;
    rings
        .iter()
        .any(|d| dist_sq(p.0, p.1, d.0, d.1) < (d.2 + pad).powi(2))
}

/// The ground round a vehicle.
#[derive(Clone)]
pub(crate) struct HullGround<'a> {
    nav: &'a NavGrid,
    agent: NavAgent,
    /// What it keeps [`STRUCTURE_VEHICLE_CLEARANCE`] off ...
    rings: &'a [Disc],
    /// ... and, where it is `tight`, [`HULL_SQUEEZE_M`].
    solid: Solid,
    tight: bool,
}

impl<'a> HullGround<'a> {
    /// The ground round `sq` on its way to `to`. It is tight where either lies in the
    /// clearance of one of `rings`.
    pub(crate) fn of(
        sq: &Squad,
        to: Point,
        nav: &'a NavGrid,
        rings: &'a [Disc],
        solid: &Solid,
    ) -> Self {
        let at = (sq.x, sq.z);
        Self {
            nav,
            agent: sq.nav_agent(),
            rings,
            solid: solid.near(at, 2.0 * LOOK_ROUND_M),
            tight: in_ring(rings, at) || in_ring(rings, to),
        }
    }

    /// `p` is nearer to something than a hull may come, and nearer than `from`.
    fn too_near(&self, from: Point, p: Point) -> bool {
        if self.tight {
            let room = self.solid.room(p);
            return room < HULL_SQUEEZE_M && room < self.solid.room(from) - 1e-3;
        }
        self.rings.iter().any(|&(x, z, r)| {
            let d2 = dist_sq(p.0, p.1, x, z);
            d2 < (r + STRUCTURE_VEHICLE_CLEARANCE).powi(2)
                && d2 < dist_sq(from.0, from.1, x, z) - 1e-3
        })
    }

    fn blocked(&self, p: Point) -> bool {
        self.nav.is_blocked_world_for(p.0, p.1, self.agent)
    }

    /// A hull at `from` cannot be at `p`.
    pub(crate) fn shut(&self, from: Point, p: Point) -> bool {
        self.blocked(p) || self.too_near(from, p)
    }

    /// No hull can stand at `p`.
    pub(crate) fn no_place(&self, p: Point) -> bool {
        self.blocked(p)
            || if self.tight {
                self.solid.room(p) < HULL_SQUEEZE_M - 0.02
            } else {
                in_ring(self.rings, p)
            }
    }

    /// BUG-603: something stands on the arc of `radius` metres on which a car at `from` that
    /// drives in the direction `yaw` comes round to `to`.
    pub(crate) fn curve_shut(&self, from: Point, mut yaw: f32, to: Point, radius: f32) -> bool {
        const STEP_M: f32 = 1.0;
        let most = STEP_M / radius;
        let mut at = from;
        for _ in 0..(std::f32::consts::PI * radius / STEP_M) as u32 {
            let off = wrap_angle((to.0 - at.0).patan2(to.1 - at.1) - yaw);
            if off.abs() < WHEELED_CURVE_RAD {
                return false;
            }
            yaw += off.clamp(-most, most);
            let (x, z) = yaw.psin_cos();
            let next = (at.0 + x * STEP_M, at.1 + z * STEP_M);
            if self.shut(at, next) {
                return true;
            }
            at = next;
        }
        false
    }

    /// Nothing keeps a hull from the straight step `from → p`, nor does it slip between two
    /// closed cells that touch at a corner: out of the pocket behind them there is no route.
    fn free(&self, from: Point, p: Point) -> bool {
        !self.too_near(from, p)
            && !self
                .nav
                .step_blocked_for(from.0, from.1, p.0, p.1, self.agent)
    }

    /// Where a hull at `from` gets that means to drive to `to` this tick: there, or along
    /// what is in its way; `None` when it does not get on.
    fn go(&self, from: Point, to: Point) -> Option<Point> {
        if self.free(from, to) {
            return Some(to);
        }
        // One that stands on closed ground (it was pushed there, or something went up round
        // it) drives on until it is off it, but through no house (BUG-118).
        let inside = self.blocked(from) && !self.nav.is_house_world(from.0, from.1);
        if inside && !self.nav.is_house_world(to.0, to.1) && !self.too_near(from, to) {
            return Some(to);
        }
        let by = (to.0 - from.0, to.1 - from.1);
        let len = by.0.phypot(by.1);
        if len < 1e-4 {
            return None;
        }
        // Along the rim of the clearance, or the face of the closed cell.
        let rim = if self.tight {
            self.solid.out(to, HULL_SQUEEZE_M)
        } else {
            project_outside_discs(
                to.0,
                to.1,
                self.rings,
                STRUCTURE_VEHICLE_CLEARANCE,
                from,
                0.0,
            )
        };
        let gets_on = |p: &Point| {
            let (x, z) = (p.0 - from.0, p.1 - from.1);
            x * by.0 + z * by.1 >= GETS_ON * len * len && x.phypot(z) <= 1.5 * len
        };
        let along = [rim, (to.0, from.1), (from.0, to.1)]
            .into_iter()
            .find(|p| gets_on(p) && self.free(from, *p));
        if along.is_some() {
            return along;
        }
        // Past a corner it clips: aside, to the nearer side the way ahead is free on. That
        // side stays the nearer one until it is by.
        let on = (by.0 / len, by.1 / len);
        let aside = |off: f32| (from.0 - on.1 * off, from.1 + on.0 * off);
        let ahead = len.max(FREE_AHEAD_M);
        let clears = |off: &f32| {
            let at = aside(*off);
            self.free(from, at) && self.free(at, (at.0 + on.0 * ahead, at.1 + on.1 * ahead))
        };
        let offs = (1..=4).flat_map(|k| [0.25 * k as f32, -0.25 * k as f32]);
        if let Some(off) = offs.filter(|o| o.abs() <= ASIDE_M).find(clears) {
            let step = off.abs().min(len.max(ASIDE_STEP_M));
            return Some(aside(step.copysign(off))).filter(|p| self.free(from, *p));
        }
        // Off closed ground at any angle (BUG-200).
        inside.then_some(())?;
        const TURNS: [f32; 5] = [0.785, -0.785, 2.356, -2.356, std::f32::consts::PI];
        TURNS
            .into_iter()
            .map(|turn| {
                let ((s, c), far) = (turn.psin_cos(), len.max(0.25));
                let (x, z) = (on.0 * c + on.1 * s, on.1 * c - on.0 * s);
                (from.0 + x * far, from.1 + z * far)
            })
            .find(|p| !self.too_near(from, *p) && !self.nav.is_house_world(p.0, p.1))
    }

    /// Drive `sq` to `to` this tick, or as near to it as it gets: whether it went straight
    /// there, or `None` when it did not get on. Where its clearance leaves no way it squeezes
    /// by.
    pub(crate) fn step(&self, sq: &mut Squad, to: Point) -> Option<bool> {
        let from = (sq.x, sq.z);
        let squeezes = || {
            let tight = Self {
                tight: true,
                ..self.clone()
            };
            (!self.tight).then(|| tight.go(from, to)).flatten()
        };
        let at = self.go(from, to).or_else(squeezes)?;
        (sq.x, sq.z) = at;
        Some(at == to)
    }
}

/// Bends the way of vehicle `sq` round `rings`: no point of it lies in the clearance of one,
/// and no leg cuts through one, as far as the ground beside them is open. What stands there
/// besides is `solid`. `must`: a point no hull can stand on is moved wherever one can.
///
/// The planner knows closed cells and nothing nearer than a metre; the rings know nothing of
/// the cells. A supply truck on Red Ball Express had its first point pushed off its own
/// headquarters into the wall behind it, 25 times a minute.
pub(crate) fn route_round(
    sq: &mut Squad,
    nav: &NavGrid,
    rings: &[Disc],
    solid: &Solid,
    (pw, ph): (f32, f32),
    must: bool,
) -> bool {
    let Some(first) = sq.target_pos.filter(|_| !rings.is_empty()) else {
        return false;
    };
    let mut pts = sq.waypoints.clone();
    if pts.is_empty() {
        pts.push(first);
    }
    let (at, agent) = ((sq.x, sq.z), sq.nav_agent());
    let open = |a: Point, b: Point| nav.leg_clear_for(a, b, agent);
    let fits = |p: &Point| {
        !nav.is_blocked_world_for(p.0, p.1, agent) && solid.room(*p) >= HULL_SQUEEZE_M - 0.005
    };
    let off =
        |p: Point, pad: f32, from: Point| project_outside_discs(p.0, p.1, rings, pad, from, 0.0);
    let mut changed = false;
    let mut prev = at;
    for i in 0..pts.len() {
        let p = pts[i];
        if in_ring(rings, p) {
            let next = pts.get(i + 1).copied();
            let through = |q: &Point| fits(q) && open(prev, *q) && next.is_none_or(|n| open(*q, n));
            let round = || {
                (1..=8).flat_map(move |k| {
                    (0..16).map(move |a| {
                        let (s, c) = (a as f32 * std::f32::consts::TAU / 16.0).psin_cos();
                        let far = LOOK_ROUND_M * k as f32 / 8.0;
                        (p.0 + s * far, p.1 + c * far)
                    })
                })
            };
            let q = ROUTE_PADS_M
                .into_iter()
                .map(|pad| off(p, pad, prev))
                .find(through)
                .or_else(|| (!must || fits(&p)).then_some(p))
                .or_else(|| round().find(through))
                .or_else(|| round().find(fits))
                .unwrap_or(p);
            changed |= q != p;
            pts[i] = q;
        }
        prev = pts[i];
    }
    let deep = LEG_CUTS * STRUCTURE_VEHICLE_CLEARANCE;
    let far = |a: Point, b: Point| dist_sq(a.0, a.1, b.0, b.1) >= 0.04;
    let mut from = at;
    let (mut i, mut corners) = (0, 0);
    while i < pts.len() && corners < MOST_CORNERS && pts.len() < MOST_POINTS {
        let to = pts[i];
        // Between two clearances that overlap no corner keeps off both: one that is no gain
        // stays out. A half-track had corners put in to and fro, up to 64 of them, and drove
        // from one to the next on the spot.
        let was = cut(rings, from, to);
        let gains = |p: Point| {
            !in_ring(rings, p) && cut(rings, from, p).max(cut(rings, p, to)) < was - CORNER_GAIN_M
        };
        let corner = |&(x, z, r): &Disc| {
            let ring = r + STRUCTURE_VEHICLE_CLEARANCE;
            let lean = detour_around_disc(from.0, from.1, to.0, to.1, x, z, ring);
            // On the side the leg leans to, wide or close; else on the other.
            [1.0, 0.85, -1.0, -0.85]
                .into_iter()
                .map(|k| (x + (lean.0 - x) * k, z + (lean.1 - z) * k))
                .map(|p| {
                    let (w, h) = (pw * 0.49, ph * 0.49);
                    (p.0.clamp(-w, w), p.1.clamp(-h, h))
                })
                .map(|p| off(p, STRUCTURE_VEHICLE_CLEARANCE, from))
                .find(|&p| {
                    far(p, from)
                        && far(p, to)
                        && fits(&p)
                        && gains(p)
                        && open(from, p)
                        && open(p, to)
                })
        };
        let mut hits: Vec<(f32, Disc)> = rings
            .iter()
            .filter(|d| dist_sq(from.0, from.1, d.0, d.1) >= (d.2 + deep).powi(2))
            .filter_map(|&d| {
                segment_disc_hit(from.0, from.1, to.0, to.1, d.0, d.1, d.2 + deep).map(|t| (t, d))
            })
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        match hits.iter().find_map(|(_, d)| corner(d)) {
            Some(p) => {
                pts.insert(i, p);
                corners += 1;
                changed = true;
            }
            None => {
                from = to;
                i += 1;
            }
        }
    }
    if changed {
        sq.target_pos = pts.first().copied();
        sq.waypoints = pts;
    }
    changed
}

/// Vehicle `sq` need not go to the middle of the cell it stands in, where its route begins if
/// the straight way on would clip a corner: it goes aside for a corner by itself. It turned
/// right round for that half metre, and back again.
pub(crate) fn skip_own_cell(sq: &mut Squad, nav: &NavGrid) {
    let at = (sq.x, sq.z);
    let (cx, cz) = nav.cell_at(at.0, at.1);
    let &[first, next, ..] = sq.waypoints.as_slice() else {
        return;
    };
    if first == nav.cell_center(cx, cz) && !walled(nav, sq.nav_agent(), at, next) {
        sq.waypoints.remove(0);
        sq.target_pos = Some(next);
    }
}

/// PT-22: points of its way that vehicle `sq` already stands on are behind it: it drops them,
/// and the return value says that it stands on its goal and has nowhere left to go.
///
/// The bearing to a point a hand's breadth away means nothing. A T-34 whose route began 3 cm
/// beside it turned right round to face that point before it set out, turned back for the
/// order's facing when it had arrived, and did it all again at the next order: it spun on the
/// spot. `near` is how close (m) counts as on it, `aligned` how far (rad) off either end of
/// the hull a last short step may lie to be driven all the same, `rolls` the speed (m/s) up to
/// which a hull stands.
///
/// One that stands drops a corner it would cut if it drove, too ([`crate::TURNS_EARLY_M`]): it
/// does not turn round for two metres with the way on from here open.
pub(crate) fn stands_on_its_way(
    sq: &mut Squad,
    nav: &NavGrid,
    near: f32,
    aligned: f32,
    rolls: f32,
) -> bool {
    let within =
        |sq: &Squad, p: Point, far: f32| dist_sq(sq.x, sq.z, p.0, p.1) <= far * far;
    let on = |sq: &Squad, p: Point| within(sq, p, near);
    let cuts = |sq: &Squad| {
        sq.cur_speed <= rolls
            && within(sq, sq.waypoints[0], crate::TURNS_EARLY_M)
            && nav.leg_clear_for((sq.x, sq.z), sq.waypoints[1], sq.nav_agent())
    };
    while sq.waypoints.len() > 1 && (on(sq, sq.waypoints[0]) || cuts(sq)) {
        sq.waypoints.remove(0);
        sq.target_pos = sq.waypoints.first().copied();
    }
    let Some(to) = sq.target_pos.filter(|_| sq.waypoints.len() <= 1) else {
        return false;
    };
    if !on(sq, to) || sq.cur_speed > rolls {
        return false;
    }
    let off = wrap_angle((to.0 - sq.x).patan2(to.1 - sq.z) - sq.facing_yaw).abs();
    off.min(std::f32::consts::PI - off) > aligned
}

/// Issue #173: vehicle `sq` drives on to the next point of its way as soon as it has room all
/// the way there. It used to go on to within [`crate::TURNS_EARLY_M`] of a corner it could see
/// past, and one that had been pushed off its line turned right round on the spot for a corner
/// three metres beside it.
pub(crate) fn sees_past_corner(sq: &mut Squad, nav: &NavGrid, rings: &[Disc]) {
    let (at, agent) = ((sq.x, sq.z), sq.nav_agent());
    while let &[corner, next, ..] = sq.waypoints.as_slice() {
        let deep = LEG_CUTS * STRUCTURE_VEHICLE_CLEARANCE;
        // One that lies ahead it drives on to: the route swings wide there for a reason.
        let off = wrap_angle((corner.0 - at.0).patan2(corner.1 - at.1) - sq.facing_yaw).abs();
        let near = dist_sq(at.0, at.1, corner.0, corner.1) <= LOOKS_PAST_M * LOOKS_PAST_M
            && off.min(std::f32::consts::PI - off) > LOOKS_PAST_RAD;
        let cuts = |d: &Disc| {
            segment_disc_hit(at.0, at.1, next.0, next.1, d.0, d.1, d.2 + deep).is_some()
        };
        if !near || !nav.roomy_leg(at, next, agent) || rings.iter().any(cuts) {
            return;
        }
        sq.waypoints.remove(0);
        sq.target_pos = Some(next);
    }
}

/// Something stands across the way `from → to`, wider than a hull gets round by going
/// [`ASIDE_M`] aside.
pub(crate) fn walled(nav: &NavGrid, agent: NavAgent, from: Point, to: Point) -> bool {
    let (dx, dz) = (to.0 - from.0, to.1 - from.1);
    let len = dx.phypot(dz);
    let (ox, oz) = (dz / len.max(1e-3), -dx / len.max(1e-3));
    [0.0, ASIDE_M, -ASIDE_M].into_iter().all(|off| {
        (1..len.floor() as usize).any(|m| {
            let t = m as f32 / len;
            let (x, z) = (from.0 + dx * t + ox * off, from.1 + dz * t + oz * off);
            nav.is_blocked_world_for(x, z, agent)
        })
    })
}

/// Where vehicle `sq` is at the end of a tick, whatever moved it there: as far off everything
/// as a hull fits by, and off all `rings` when it stands, by and by, if there is room.
pub(crate) fn put_out(
    sq: &Squad,
    nav: &NavGrid,
    rings: &[Disc],
    solid: &[Disc],
    fallback_yaw: f32,
) -> Point {
    let (at, agent) = ((sq.x, sq.z), sq.nav_agent());
    let away = sq.target_pos.unwrap_or(at);
    let off = |discs: &[Disc], pad: f32| {
        project_outside_discs(at.0, at.1, discs, pad, away, fallback_yaw)
    };
    let shut = |p: Point| nav.is_blocked_world_for(p.0, p.1, agent);
    let toward = |p: Point, most: f32| {
        let share = (most / dist_sq(at.0, at.1, p.0, p.1).sqrt()).min(1.0);
        (at.0 + (p.0 - at.0) * share, at.1 + (p.1 - at.1) * share)
    };
    let near = off(solid, HULL_SQUEEZE_M);
    if near != at {
        let stays = shut(near) && !shut(at);
        return if stays { at } else { toward(near, PUT_OUT_M) };
    }
    let out = off(rings, STRUCTURE_VEHICLE_CLEARANCE);
    if out == at || sq.target_pos.is_some() || shut(out) || !nav.leg_clear_for(at, out, agent) {
        return at;
    }
    toward(out, MAKE_ROOM_M)
}

impl SimWorld {
    /// What no hull drives through, as it stands.
    pub(crate) fn m85_solid(&self) -> Solid {
        Solid {
            discs: self.structure_footprints(),
            houses: self
                .world_buildings
                .iter()
                .filter(|b| !b.destroyed && b.radius > 0.0)
                .map(HouseBox::of)
                .collect(),
        }
    }
}
