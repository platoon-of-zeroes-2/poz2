//! Milestone 85 (BUG-484, BUG-486): how one soldier walks, and how a squad gets through a
//! narrow place.
//!
//! **Gait.** A soldier had no gait of his own: every tick he was carried along with his
//! squad's centre and moved up to nine tenths of a stride more toward his slot, in any
//! direction, whatever he had done the tick before. He went from standing to almost twice
//! the squad's pace in an eighth of a second, stopped as abruptly, and turned back on
//! himself whenever his slot swung past him. Now each man remembers his last step
//! ([`Gait::steps`]): he gains pace or turns by a third of a stride a tick at most, and slows
//! by six tenths of one. He hurries when
//! he is out of place and runs only when he has fallen behind, at the installed game's own
//! pace ratios, brakes in time to stop on his slot, and waits for a squad that comes up
//! from behind instead of walking back to it.
//!
//! **Narrows.** The marching wedge is six metres wide whatever lies ahead. A man whose place
//! was beyond a hedge followed it on the wrong side to its dead end and sprinted ten or
//! twenty metres back round it. The squad now looks [`LOOK_AHEAD_M`] along its route, and a
//! man whose lane is shut, or cut off from the squad's, closes in on the squad's own track in
//! time, down to a file that walks exactly where its centre walked ([`march_places`]).
//!
//! Retail numbers (`AttribArchive.sga`):
//! * `tuning/posture/pace_speeds`: medium 3.6 m/s, fast 5.4 m/s; every line infantryman's
//!   `moving_ext/speed_max` is 3.0 m/s. A man out of place hurries at 1.2 times his squad's
//!   pace and one left behind runs at 1.8 times it.
//! * `formations/*/formation_bag`: `look_ahead_time` 2.5 s, `rotation_rate` 60 degrees a
//!   second and `rotation_time_max` 1 s: a marching formation swings round slowly, but never
//!   takes longer than a second. Ours turned with the squad's facing, 240 degrees a second,
//!   and swept its outer men round with it. `follower_move_slop` 1 m: a man that near his
//!   place does not hurry for it.

use poz2_map::portable_math::PortableMath;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use serde::{Deserialize, Serialize};

use crate::garrison::house_footprints::HouseBox;
use crate::vehicles::tank_hulls::{Hull, SOLDIER_HULL_CLEARANCE_M};
use crate::pathing::{FOOT_WALL_PAD_M, FootGap, FootWall};
use crate::{NavAgent, NavGrid, SIM_DT, SimWorld, Squad, SquadId, formation, wrap_angle};

/// A man out of place walks at most this many of his squad's strides (retail 3.6 / 3.0 m/s).
pub const HURRY_STRIDES: f32 = 1.2;
/// A man left behind runs at most this many (retail 5.4 / 3.0 m/s).
pub const RUN_STRIDES: f32 = 1.8;
/// Up to this far from his place (m) he does not hurry more than [`HURRY_STRIDES`]
/// (retail `follower_move_slop`) ...
const HURRY_WITHIN_M: f32 = 1.0;
/// ... and from this far on he runs flat out.
const RUN_FROM_M: f32 = 4.5;
/// Most a man's step gains or turns in one tick, in strides: at full pace in three.
pub const GATHER_STRIDES: f32 = 0.34;
/// Most it shortens in one tick: he stops quicker than he starts.
pub const CHECK_STRIDES: f32 = 0.6;
/// Retail `formation_bag/rotation_rate` (rad/s) and `rotation_time_max` (s).
pub const FORMATION_TURN_RAD_PER_SEC: f32 = 60.0 * std::f32::consts::PI / 180.0;
pub const FORMATION_TURN_MAX_SECS: f32 = 1.0;
/// A turn of more than this (rad) is an about turn: the formation is made anew.
const ABOUT_TURN_RAD: f32 = 1.4;
/// Nearer his slot than this (m) a man is in it.
const IN_PLACE_M: f32 = 0.04;
/// How far along its route a marching squad looks for narrow places: retail
/// `formation_bag/look_ahead_time` 2.5 s at a line infantryman's 3 m/s.
pub const LOOK_AHEAD_M: f32 = 7.5;
/// Something between him and his squad here and at the end of [`LOOK_AHEAD_M`] is a hedge
/// along the way, not a tree he passes on its other side.
const CUT_OFF_FROM_M: f32 = 5.0;
/// Men in a file walk this far apart (m).
const FILE_SPACING_M: f32 = 1.1;
/// How much of his place in the formation a man may keep where the way is narrow.
const LANES: [f32; 3] = [1.0, 0.6, 0.3];
/// Time a formation takes to close to a file, and to open out again (s).
const CLOSE_SECS: f32 = 1.5;
const OPEN_SECS: f32 = 2.0;
/// The squad's own track: a point every so many metres, and so many of them.
const TRAIL_STEP_M: f32 = 0.5;
const TRAIL_POINTS: usize = 14;

/// How a squad's men walk, tick to tick.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Gait {
    /// Each man's last step (m a tick, world frame), index as [`Squad::slot_offsets`].
    #[serde(default)]
    pub steps: Vec<(f32, f32)>,
    /// How long (s) vehicles have held each man up. Below zero: the time he has left to push
    /// past them (BUG-586).
    #[serde(default)]
    pub waits: Vec<f32>,
    /// Heading of the marching wedge; `None` while the squad does not march in one.
    #[serde(default)]
    pub yaw: Option<f32>,
    /// How much of his place in the marching formation each man keeps: 1 all of it, 0 none,
    /// he walks in file on the squad's track. Empty while the squad does not march.
    #[serde(default)]
    pub reach: Vec<f32>,
    /// Where the squad's centre has just walked, oldest first.
    #[serde(default)]
    pub trail: Vec<(f32, f32)>,
    /// The side the squad steps to round the units in its way: 1 right, -1 left, 0 neither.
    #[serde(default)]
    pub veer: f32,
    /// How far (m, world frame) the marching wedge has dropped back behind friends on the same
    /// route ([`SimWorld::wedges_apart`](crate::SimWorld)).
    #[serde(default)]
    pub behind: (f32, f32),
    /// Where each man of a squad that stands, or does its last steps, stands or walks to (m
    /// from its middle): his seat, or
    /// the ground beside it where a wall or a mate is in the way. Solved anew every tick.
    #[serde(default)]
    pub places: Vec<(f32, f32)>,
    /// When the squad, standing, last set out for the spot of its attack-move or for the
    /// target of its attack, and on how many ticks in a row it has.
    #[serde(default)]
    pub set_out: (u64, u8),
    /// The way a vehicle rolls: tail first.
    #[serde(default)]
    pub backs: bool,
}

/// BUG-526: setting out for a spot on this many ticks in a row and standing still again
/// every time, a squad is as near to it as it gets.
const NO_NEARER_TICKS: u8 = 4;
/// BUG-529: this near (m) to where its hidden target was last seen, a squad has lost it.
pub(crate) const LOST_TARGET_M: f32 = 4.0;

impl Gait {
    /// BUG-526: a standing squad sets out at `tick` for the spot of its attack-move.
    /// `true` when there is no getting nearer to it: a flag, a hull or a wall stands there.
    ///
    /// The order only ended within 1.2 m of its spot, and the middle of a squad keeps 2.2 m
    /// from a flag. Whoever attack-moved onto one had a squad that was never done: it stood
    /// there, "busy", its queued orders waiting behind it. The AI, which gives such orders
    /// to hold its supply line, left squads standing beside a flag for ten minutes.
    pub(crate) fn no_nearer(&mut self, tick: u64) -> bool {
        let (last, n) = self.set_out;
        let n = if last + 1 == tick {
            n.saturating_add(1)
        } else {
            1
        };
        self.set_out = (tick, n);
        n > NO_NEARER_TICKS
    }

    /// The march is over: nothing of it carries into the next one but the men's steps, and
    /// the side the squad's centre, which may still be walking, passes others on.
    pub(crate) fn halt(&mut self) {
        self.yaw = None;
        self.reach.clear();
        self.trail.clear();
        self.behind = (0.0, 0.0);
    }

    /// The wedge drops back, or closes up, one pace toward `want`; how far back it is now.
    pub(crate) fn fall_back(&mut self, want: (f32, f32)) -> (f32, f32) {
        let (dx, dz) = (want.0 - self.behind.0, want.1 - self.behind.1);
        let k = (crate::movement::elbow_floor::WEDGE_EASE_M / dx.phypot(dz).max(1e-6)).min(1.0);
        self.behind = (self.behind.0 + dx * k, self.behind.1 + dz * k);
        self.behind
    }
}

/// The fastest step from which a man slowing by `check` a tick still stops within `d`.
fn stopping_step(d: f32, check: f32) -> f32 {
    0.5 * ((check * check + 8.0 * check * d).sqrt() - check)
}

/// How many strides a man may take who has `d` metres more to go than his squadmates.
pub(crate) fn hurry(d: f32) -> f32 {
    let t = ((d - HURRY_WITHIN_M) / (RUN_FROM_M - HURRY_WITHIN_M)).clamp(0.0, 1.0);
    HURRY_STRIDES + (RUN_STRIDES - HURRY_STRIDES) * t
}

/// The middle one of `values` (0 of none): what holds for most of a squad's men.
pub(crate) fn middle(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    let n = values.len();
    if n == 0 { 0.0 } else { values[(n - 1) / 2] }
}

/// Most of a squad's men this far (m) behind its centre are still with it ...
const WAIT_FROM_M: f32 = 1.0;
/// ... every metre more takes this much off the centre's pace ...
const WAIT_PER_M: f32 = 0.15;
/// ... down to this share of it.
const WAIT_FLOOR: f32 = 0.55;

/// The share of its pace the centre of a squad walks at while its men come up, marching in
/// direction `dir` (unit).
///
/// A squad called back from the cover it had spread out into, five to eight metres ahead of
/// its centre, saw the centre walk off at full pace and all its men sprint after it.
pub(crate) fn waits_for_men(sq: &Squad, dir: (f32, f32)) -> f32 {
    if sq.retreating || sq.role.is_team_weapon() || sq.role.is_vehicle() {
        return 1.0;
    }
    let men = sq.slot_offsets.iter().take(sq.models as usize);
    let behind = middle(men.map(|o| -(o.0 * dir.0 + o.1 * dir.1)).collect());
    (1.0 - (behind - WAIT_FROM_M) * WAIT_PER_M).clamp(WAIT_FLOOR, 1.0)
}

/// The step a man makes this tick. `last` is the step he made before, `squad` the step the
/// formation he keeps up with just made, `off` the way from where that would carry him to
/// his slot, `stride` one stride of his and `top` the longest step he may make (all metres,
/// world frame).
pub(crate) fn step(
    last: (f32, f32),
    squad: (f32, f32),
    off: (f32, f32),
    stride: f32,
    top: f32,
) -> (f32, f32) {
    let want = wanted(squad, off, stride, top);
    let d = off.0.phypot(off.1);
    let carried = squad.0.phypot(squad.1);
    let pace = stride.max(carried).max(0.02);
    let check = CHECK_STRIDES * pace;
    let near = d > IN_PLACE_M && d <= check.min(top);
    if near && carried <= 0.05 * pace && last.0.phypot(last.1) <= check * 1.2 {
        // The squad stands and the slot is a step away.
        return off;
    }
    ease_into(last, want, pace)
}

/// The step he would make if he could change his pace at will.
pub(crate) fn wanted(squad: (f32, f32), off: (f32, f32), stride: f32, top: f32) -> (f32, f32) {
    let d = off.0.phypot(off.1);
    let carried = squad.0.phypot(squad.1);
    let pace = stride.max(carried).max(0.02);
    if d <= IN_PLACE_M {
        // In his place: he keeps step with the squad.
        return (squad.0 + off.0, squad.1 + off.1);
    }
    // Closing on his slot no faster than he can stop in it.
    let close = stopping_step(d, GATHER_STRIDES * pace).min(pace.max(top));
    let to = (off.0 / d * close, off.1 / d * close);
    let mut want = (squad.0 + to.0, squad.1 + to.1);
    if carried > 0.05 * pace {
        // His slot is behind him and the squad is coming up: he waits for it.
        let dir = (squad.0 / carried, squad.1 / carried);
        let along = want.0 * dir.0 + want.1 * dir.1;
        if along < 0.0 {
            want = (want.0 - dir.0 * along, want.1 - dir.1 * along);
        }
    }
    let l = want.0.phypot(want.1);
    if l > top {
        want = (want.0 / l * top, want.1 / l * top);
    }
    want
}

/// `want`, changed from the `last` step by no more than a man can.
pub(crate) fn ease_into(last: (f32, f32), want: (f32, f32), pace: f32) -> (f32, f32) {
    let (dx, dz) = (want.0 - last.0, want.1 - last.1);
    let change = dx.phypot(dz);
    let slowing = want.0.phypot(want.1) < last.0.phypot(last.1);
    let most = pace
        * if slowing {
            CHECK_STRIDES
        } else {
            GATHER_STRIDES
        };
    if change <= most {
        want
    } else {
        (last.0 + dx / change * most, last.1 + dz / change * most)
    }
}

/// How much of its route a squad has left to walk (m).
pub(crate) fn route_left(sq: &Squad) -> f32 {
    let mut at = (sq.x, sq.z);
    let mut left = 0.0;
    let direct = sq.target_pos.filter(|_| sq.waypoints.is_empty());
    for next in sq.waypoints.iter().copied().chain(direct) {
        left += (next.0 - at.0).phypot(next.1 - at.1);
        at = next;
    }
    left
}

/// Milestone 85 (BUG-562): the spot the ordered places of `sq` ([`Squad::slot_goal_offsets`])
/// lie round: its centre when it stands, the end of its route once that is near. On the way
/// there they are nowhere yet. They were looked for round the marching centre, and one that
/// fell into a house on the way was pushed out of it tick after tick, so the houses a squad
/// went past dragged its places up to eighteen metres off; its men ran there on arrival, and
/// back.
pub(crate) fn places_lie_round(sq: &Squad) -> Option<(f32, f32)> {
    let end = sq.waypoints.last().copied().or(sq.target_pos);
    let near = || route_left(sq) <= crate::movement::infantry_flow::HAND_OVER_MAX_M * 1.5;
    end.map_or(Some((sq.x, sq.z)), |end| near().then_some(end))
}

/// The squad's route from where its centre stands, at most `len` metres of it.
pub(crate) fn way_ahead(sq: &Squad, len: f32) -> Vec<(f32, f32)> {
    let mut way = vec![(sq.x, sq.z)];
    let mut left = len;
    let legs = sq.waypoints.iter().copied();
    let direct = sq.target_pos.filter(|_| sq.waypoints.is_empty());
    for next in legs.chain(direct) {
        let at = way[way.len() - 1];
        let (dx, dz) = (next.0 - at.0, next.1 - at.1);
        let leg = dx.phypot(dz);
        if leg < 1e-3 {
            continue;
        }
        if leg >= left {
            way.push((at.0 + dx / leg * left, at.1 + dz / leg * left));
            break;
        }
        way.push(next);
        left -= leg;
    }
    way
}

/// The spot `s` metres along the polyline `way` (its end when it is shorter).
fn along(way: impl Iterator<Item = (f32, f32)>, mut s: f32) -> Option<(f32, f32)> {
    let mut at: Option<(f32, f32)> = None;
    for next in way {
        if let Some(from) = at {
            let (dx, dz) = (next.0 - from.0, next.1 - from.1);
            let leg = dx.phypot(dz);
            if leg >= s && leg > 1e-4 {
                return Some((from.0 + dx / leg * s, from.1 + dz / leg * s));
            }
            s -= leg;
        }
        at = Some(next);
    }
    at
}

/// Where each man of a marching squad belongs this tick (world): his place `offs[i]` in the
/// formation round its centre, drawn in toward the squad's own track as far as the way
/// ahead asks for. `open` says whether a man may walk a leg, `blocked` whether a spot is
/// closed ground.
pub(crate) fn march_places(
    sq: &mut Squad,
    offs: &[(f32, f32)],
    open: &dyn Fn((f32, f32), (f32, f32)) -> bool,
    blocked: &dyn Fn(f32, f32) -> bool,
) -> Vec<(f32, f32)> {
    let c = (sq.x, sq.z);
    let far = |p: &(f32, f32)| (p.0 - c.0).phypot(p.1 - c.1) >= TRAIL_STEP_M;
    if sq.gait.trail.last().is_none_or(far) {
        sq.gait.trail.push(c);
        if sq.gait.trail.len() > TRAIL_POINTS {
            sq.gait.trail.remove(0);
        }
    }
    let way = way_ahead(sq, LOOK_AHEAD_M);
    let track = [CUT_OFF_FROM_M, LOOK_AHEAD_M].map(|s| along(way.iter().copied(), s).unwrap_or(c));
    // A squad that has only just set off has no track to file along yet: the file stands
    // straight behind it, not all of its men on one spot (issue #93).
    let tail = sq.gait.trail.first().copied().unwrap_or(c);
    let behind = way.get(1).map_or(tail, |&a| {
        let k = offs.len() as f32 * FILE_SPACING_M / (a.0 - c.0).phypot(a.1 - c.1).max(1e-3);
        (tail.0 - (a.0 - c.0) * k, tail.1 - (a.1 - c.1) * k)
    });
    let n = offs.len();
    sq.gait.reach.resize(n, 1.0);
    (0..n)
        .map(|i| {
            // His spot in the file, the point man first, the squad's centre in the middle.
            let rank = sq.march.wedge.get(i).map_or(i, |&g| g as usize);
            let s = (0.5 * (n as f32 - 1.0) - rank as f32) * FILE_SPACING_M;
            let file = if s >= 0.0 {
                along(way.iter().copied(), s)
            } else {
                let back = sq.gait.trail.iter().rev().copied();
                let on_track = along(std::iter::once(c).chain(back.clone()), -s);
                let straight = along(std::iter::once(c).chain(back).chain([behind]), -s);
                straight
                    .filter(|p| !blocked(p.0, p.1) && on_track.is_some_and(|t| open(t, *p)))
                    .or(on_track)
            }
            .unwrap_or(c);
            let (fx, fz) = (file.0 - c.0, file.1 - c.1);
            let place = |k: f32| (fx + (offs[i].0 - fx) * k, fz + (offs[i].1 - fz) * k);
            let lane = |k: f32| {
                let o = place(k);
                way.windows(2)
                    .all(|l| open((l[0].0 + o.0, l[0].1 + o.1), (l[1].0 + o.0, l[1].1 + o.1)))
                    && track.iter().any(|&p| open(p, (p.0 + o.0, p.1 + o.1)))
            };
            let want = LANES.into_iter().find(|&k| lane(k)).unwrap_or(0.0);
            let was = sq.gait.reach[i];
            let now = was + (want - was).clamp(-SIM_DT / CLOSE_SECS, SIM_DT / OPEN_SECS);
            sq.gait.reach[i] = now;
            let o = place(now);
            formation::clamp_ray(file, (c.0 + o.0, c.1 + o.1), blocked)
        })
        .collect()
}

/// Turn the marching wedge of `sq` toward its line of march by one tick and return its
/// heading. A squad setting off forms up for where it goes, not for where it looked.
pub(crate) fn wedge_yaw(sq: &mut Squad) -> f32 {
    let toward = sq
        .waypoints
        .iter()
        .copied()
        .chain(sq.target_pos)
        .map(|(x, z)| (x - sq.x, z - sq.z))
        .find(|(dx, dz)| dx.phypot(*dz) > 1.5)
        .map_or(sq.facing_yaw, |(dx, dz)| dx.patan2(dz));
    let now = match sq.gait.yaw {
        // About turn: the men form up anew for the new way (`movement::infantry_flow::drill`
        // hands the slots out again), rather than swing round like a gate.
        Some(yaw) if wrap_angle(toward - yaw).abs() < ABOUT_TURN_RAD => {
            let left = wrap_angle(toward - yaw);
            let rate = FORMATION_TURN_RAD_PER_SEC.max(left.abs() / FORMATION_TURN_MAX_SECS);
            wrap_angle(yaw + left.clamp(-rate * SIM_DT, rate * SIM_DT))
        }
        _ => toward,
    };
    sq.gait.yaw = Some(now);
    now
}

/// Nearer to a squadmate than this (m) a man stands in him: a soldier is half a metre broad.
pub(crate) const ELBOW_ROOM_M: f32 = 0.7;

/// BUG-493: no two of the first `men` places are one. A seat behind a wall or in a wreck is
/// pulled back to the last ground a man can reach, and several of them often to the same
/// spot; the later man now takes the nearest one beside it that is `free`, given his mate's
/// place and the spot.
pub(crate) fn elbow_room(
    places: &mut [(f32, f32)],
    men: usize,
    free: &dyn Fn((f32, f32), (f32, f32)) -> bool,
) {
    for i in 1..men.min(places.len()) {
        let (taken, rest) = places.split_at_mut(i);
        let crowded = |p: (f32, f32)| {
            taken
                .iter()
                .find(|q| (q.0 - p.0).phypot(q.1 - p.1) < ELBOW_ROOM_M)
                .copied()
        };
        let at = rest[0];
        let Some(mate) = crowded(at) else {
            continue;
        };
        // Away from his mate first, then round to the other side.
        let away = if at == mate {
            i as f32 * 2.4
        } else {
            (at.0 - mate.0).patan2(at.1 - mate.1)
        };
        let beside = [1.0f32, 1.5, 2.2, 3.0].into_iter().find_map(|k| {
            (0..12).find_map(|n| {
                let turn = (n + 1) as f32 * 0.5;
                let side = if n % 2 == 0 { 1.0 } else { -1.0 };
                let a = away + side * turn.floor() * std::f32::consts::FRAC_PI_6;
                let r = ELBOW_ROOM_M * 1.05 * k;
                let p = (mate.0 + a.psin() * r, mate.1 + a.pcos() * r);
                (crowded(p).is_none() && free(mate, p)).then_some(p)
            })
        });
        if let Some(p) = beside {
            rest[0] = p;
        }
    }
}

/// Round a corner: a way at most this many times as long as the crow flies, and this (m) more.
const CORNER_DETOUR: f32 = 1.25;
const CORNER_SLACK_M: f32 = 0.5;

/// Whether a man on foot gets from `a` to `b` without going far out of his way.
///
/// A seat along a wall the squad's middle stands at the end of is not in its sight. The man
/// was called back from it to the middle, and stood there in his squadmates.
pub(crate) fn round_corner(nav: &NavGrid, a: (f32, f32), b: (f32, f32), foot: NavAgent) -> bool {
    let path = nav.find_path_for(a.0, a.1, b.0, b.1, foot);
    if path.last() != Some(&b) || (path.len() == 1 && !nav.leg_clear_for(a, b, foot)) {
        return false;
    }
    let mut at = a;
    let mut way = 0.0;
    for p in path {
        way += (p.0 - at.0).phypot(p.1 - at.1);
        at = p;
    }
    way <= (b.0 - a.0).phypot(b.1 - a.1) * CORNER_DETOUR + CORNER_SLACK_M
}

/// A soldier keeps this far (m) from the edge of the map. His squad may be sent up to two
/// metres from it.
const MAP_EDGE_M: f32 = 0.5;

/// Whether `(x, z)` is off the battlefield `bounds` for a soldier.
///
/// BUG-569: it used to be a hundredth of the map's width, 4.8 m on Semois. A squad may walk
/// there and the planner leads it there, so a gun crew that rounded the corner of a warehouse
/// three metres from the edge stood at the corner, its gun 25 m away, until each man in turn
/// had been stuck for long enough to push on regardless.
pub(crate) fn off_the_map(bounds: &poz2_map::PlayableBounds, x: f32, z: f32) -> bool {
    !bounds.inset(MAP_EDGE_M).contains(x, z)
}

/// A man goes round a thing this much wider (m) than he has to. More of it would shut the
/// gaps he only just fits through.
const WIDER_M: f32 = 0.02;
/// The corners of the ring round a flag or a base structure.
const DISC_CORNERS: usize = 12;
/// A man the push has just put outside of one stands on its rim, give or take this much (m).
const RIM_M: f32 = 0.002;

/// Whether a man can walk the straight way `a → b` without stepping into a hull.
pub(crate) fn clear_of_hulls(hulls: &[Hull], a: (f32, f32), b: (f32, f32)) -> bool {
    !hulls
        .iter()
        .any(|h| h.hit_by(a, b, SOLDIER_HULL_CLEARANCE_M))
}

/// What a man finds his own way round. The route planner knows nothing of the wrecks of this
/// battle, it leads him through the clearance of a flag or a base structure, it knows a house
/// by the cells of its grid only, and it does not see how he gets from where he stands to the
/// first point of his route.
#[derive(Debug, Clone, Copy, PartialEq)]
enum InTheWay<'a> {
    Wreck(&'a Hull),
    /// A piece of wall or a solid prop.
    Wall(&'a FootWall),
    /// `(x, z)` and how near (m) a man comes to it.
    Disc(f32, f32, f32),
    House(&'a HouseBox),
}

impl InTheWay<'_> {
    fn middle(&self) -> (f32, f32) {
        match *self {
            Self::Wreck(h) => h.centre(),
            Self::Wall(w) => (w.x, w.z),
            Self::Disc(x, z, _) => (x, z),
            Self::House(h) => h.at,
        }
    }

    /// The radius (m) of a circle round it and its clearance.
    fn reach(&self) -> f32 {
        match *self {
            Self::Wreck(h) => {
                let far = h.corners(SOLDIER_HULL_CLEARANCE_M);
                far.iter().map(|c| gap(*c, h.centre())).fold(0.0, f32::max)
            }
            Self::Wall(w) => (w.half_len + FOOT_WALL_PAD_M).phypot(w.half_depth + FOOT_WALL_PAD_M),
            Self::Disc(_, _, r) => r,
            Self::House(h) => h.half.0.phypot(h.half.1),
        }
    }

    /// How far (m) `p` lies from it, or a little less.
    fn room(&self, p: (f32, f32)) -> f32 {
        gap(self.middle(), p) - self.reach()
    }

    /// No man stands at `p`.
    fn holds(&self, p: (f32, f32)) -> bool {
        match *self {
            Self::Wreck(h) => h.clips(p.0, p.1, SOLDIER_HULL_CLEARANCE_M),
            Self::Wall(w) => w.contains(p.0, p.1, FOOT_WALL_PAD_M),
            Self::Disc(x, z, r) => gap(p, (x, z)) < r - RIM_M,
            Self::House(h) => h.holds(p),
        }
    }

    /// The straight way `a → b` leads through it.
    fn hit_by(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        match *self {
            Self::Wreck(h) => h.hit_by(a, b, SOLDIER_HULL_CLEARANCE_M),
            Self::Wall(w) => w.segment_hits(a, b, FOOT_WALL_PAD_M),
            Self::Disc(x, z, r) => from_leg(a, b, (x, z)) < r - RIM_M,
            Self::House(h) => h.hit_by(a, b),
        }
    }

    /// It keeps a man from walking straight from `p` to `q`. One who stands nearer to a wall
    /// than anyone would walk may leave it, but not cross it.
    fn stops(&self, p: (f32, f32), q: (f32, f32)) -> bool {
        match *self {
            Self::Wall(w) if w.contains(p.0, p.1, FOOT_WALL_PAD_M) => w.segment_hits(p, q, 0.05),
            _ => self.hit_by(p, q),
        }
    }

    /// Where a man turns on his way round it.
    fn corners(&self) -> Vec<(f32, f32)> {
        match *self {
            Self::Wreck(h) => h.corners(SOLDIER_HULL_CLEARANCE_M + WIDER_M).to_vec(),
            Self::Wall(w) => {
                let out = FOOT_WALL_PAD_M + WIDER_M;
                let (a, c) = (w.half_len + out, w.half_depth + out);
                [(a, c), (a, -c), (-a, -c), (-a, c)]
                    .map(|(a, c)| w.world(a, c))
                    .to_vec()
            }
            // Outside the ground it puts him off, and by where.
            Self::House(h) => h.corners(0.05 + WIDER_M).to_vec(),
            Self::Disc(x, z, r) => {
                // The straight way from one to the next stays outside.
                let half = std::f32::consts::PI / DISC_CORNERS as f32;
                let ring = (r + 0.5 * WIDER_M) / half.pcos();
                (0..DISC_CORNERS)
                    .map(|k| {
                        let (s, c) = (2.0 * half * k as f32).psin_cos();
                        (x + ring * s, z + ring * c)
                    })
                    .collect()
            }
        }
    }
}

fn gap(p: (f32, f32), q: (f32, f32)) -> f32 {
    (q.0 - p.0).phypot(q.1 - p.1)
}

/// How far (m) `p` lies from the straight way `a → b`.
fn from_leg(a: (f32, f32), b: (f32, f32), p: (f32, f32)) -> f32 {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let k = ((p.0 - a.0) * dx + (p.1 - a.1) * dz) / (dx * dx + dz * dz).max(1e-6);
    let k = k.clamp(0.0, 1.0);
    gap(p, (a.0 + dx * k, a.1 + dz * k))
}

/// Where a man heads next on a way of his own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Detour {
    pub to: (f32, f32),
    /// No way leads round the wrecks: he climbs over them.
    pub shut: bool,
    /// He climbs the fence in between.
    pub over: bool,
}

impl Detour {
    pub(crate) fn straight(to: (f32, f32)) -> Self {
        Self {
            to,
            shut: false,
            over: false,
        }
    }
}

/// How far along his route a man looks for things to go round (m): farther than the way of
/// nearly every man to his place.
const ROUTE_AHEAD_M: f32 = 48.0;
/// A man this near (m) to a leg of his route is on it, and needs no way to where it begins.
const ON_LEG_M: f32 = 0.05;
/// A man who is on his way turns on his heel only where that saves him more than this (m).
const TURN_BACK_M: f32 = 4.0;
/// He takes the route as planned when it is no longer (m) than this over the shortest way.
/// Less than [`TURN_BACK_M`]: once he is on the shortest way no other route calls him back.
const LONG_WAY_M: f32 = 3.0;
/// He sees that a wreck shuts his way from this far (m) off.
const SEES_SHUT_M: f32 = 3.0;
/// He begins to climb a fence this far (m) before its clearance.
const AT_FENCE_M: f32 = 0.5;
/// A route that ends farther (m) than this from a man's place does not lead there.
pub(crate) const ENDS_SHORT_M: f32 = 3.0;
/// How far (m) round himself a man no route leads to his squad looks for a gap.
const GAP_REACH_M: f32 = 10.0;
/// A man's own search ends at this many things in his way ...
const IN_THE_WAY_MAX: usize = 32;
/// ... or corners of them.
const CORNERS_MAX: usize = 160;
/// He goes round this much (cells) of a wood or a cliff at a time.
const BLOCK_REACH: usize = 8;

/// What a man's look for a way of his own comes to.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// The first turn of the shortest one.
    By((f32, f32)),
    /// There is none.
    Shut,
    /// There is too much about to tell.
    Unclear,
}

/// What a man has found in his way so far.
#[derive(Default)]
struct Known<'a> {
    things: Vec<InTheWay<'a>>,
    cells: BTreeSet<usize>,
}

/// What a man on a way of his own walks among: the grid his route was planned on, and what
/// the planner did not see.
#[derive(Clone, Copy)]
pub(crate) struct Surroundings<'a> {
    pub nav: &'a NavGrid,
    /// The battle wrecks near his squad.
    pub hulls: &'a [Hull],
    /// Structures and flags, `(x, z, r)`.
    pub discs: &'a [(f32, f32, f32)],
    pub houses: &'a [HouseBox],
    pub foot: NavAgent,
    /// The battlefield.
    pub map: poz2_map::PlayableBounds,
}

impl<'a> Surroundings<'a> {
    /// The way out of what a man at `at` stands in, if he does: a piece of wall or a prop, a
    /// wreck unless he `climbs` it, a structure founded over him ([`way_out`]).
    ///
    /// None of them leads into something else that puts him back as long as there is another.
    /// Between a house and a fence along it two men stood for half a minute (BUG-576). An
    /// armoured car died beside a barracks, among the crew of a mortar: the building put one
    /// of them out into the clearance of the wreck and the wreck put him back, every tick,
    /// until his squad was seventy-five metres away (BUG-600).
    pub(crate) fn exit(&self, at: (f32, f32), climbs: bool) -> Option<(f32, f32)> {
        let clear = SOLDIER_HULL_CLEARANCE_M;
        let wreck = |p: (f32, f32)| {
            let mut hulls = self.hulls.iter().filter(|_| !climbs);
            hulls.find(|h| h.clips(p.0, p.1, clear))
        };
        let founded = |p: (f32, f32)| {
            let reach = |d: &(f32, f32, f32)| d.2 + crate::STRUCTURE_MODEL_CLEARANCE - RIM_M;
            self.discs.iter().any(|d| gap((d.0, d.1), p) < reach(d))
        };
        let outdoors = |p: (f32, f32)| !self.houses.iter().any(|h| h.holds(p));
        let open = |p: (f32, f32)| outdoors(p) && wreck(p).is_none() && !founded(p);
        let vaulting = self.foot == NavAgent::InfantryVaulting;
        if !climbs {
            let wall = self.nav.foot_exit_where(at, vaulting, open);
            let wall = wall.or_else(|| self.nav.foot_exit_where(at, vaulting, outdoors));
            if wall.is_some() {
                return wall;
            }
        }
        let beside = |hull: &Hull| {
            crate::vehicles::tank_hulls::nearest_free(hull, at, |p| {
                open(p)
                    && !self.nav.is_blocked_world_for(p.0, p.1, NavAgent::Infantry)
                    && self.nav.foot_walls_at(p.0, p.1, vaulting).next().is_none()
                    && !walls_between(self.nav, at, p, self.foot)
            })
        };
        if let Some(out) = wreck(at).and_then(beside) {
            return Some(out);
        }
        let out = way_out(self.nav, self.discs, at, self.foot, outdoors)?;
        Some(wreck(out).and_then(beside).unwrap_or(out))
    }

    /// Everything within `reach` metres of `a` that the route planner knows nothing of.
    fn unseen(&self, a: (f32, f32), reach: f32) -> Vec<InTheWay<'a>> {
        let pad = crate::STRUCTURE_MODEL_CLEARANCE;
        let discs = self.discs.iter();
        let discs = discs.map(|d| InTheWay::Disc(d.0, d.1, d.2 + pad));
        let houses = self.houses.iter().map(InTheWay::House);
        let wrecks = self.hulls.iter().map(InTheWay::Wreck);
        let all = wrecks.chain(discs).chain(houses);
        all.filter(|t| t.room(a) < reach).collect()
    }

    /// He goes round a flag or a base structure himself: its cells do not stop him.
    fn under_a_disc(&self) -> impl Fn((f32, f32)) -> bool + 'a {
        let discs = self.discs;
        move |c| discs.iter().any(|d| gap(c, (d.0, d.1)) <= d.2 + 0.05)
    }

    /// The first closed cell on the straight way `p → q`.
    fn cell_on(&self, p: (f32, f32), q: (f32, f32)) -> Option<usize> {
        self.nav
            .soldier_cell_under((p, q), self.foot, self.under_a_disc())
    }

    /// The walls, and those of the things `near`, that stop a man on the straight way `p → q`.
    fn stops(
        &self,
        near: &[InTheWay<'a>],
        p: (f32, f32),
        q: (f32, f32),
    ) -> impl Iterator<Item = InTheWay<'a>> {
        let climbs = self.foot == NavAgent::InfantryVaulting;
        let walls = self.nav.foot_walls_on_leg(p, q, climbs);
        let walls = walls.into_iter().map(InTheWay::Wall);
        let all = walls.chain(near.iter().copied());
        all.filter(move |t| t.stops(p, q))
    }

    /// Nothing at all stops him on the straight way `p → q`.
    fn open(&self, near: &[InTheWay<'a>], p: (f32, f32), q: (f32, f32)) -> bool {
        self.stops(near, p, q).next().is_none() && self.cell_on(p, q).is_none()
    }

    /// A man can stand at `p`.
    fn free(&self, near: &[InTheWay<'a>], p: (f32, f32)) -> bool {
        !near.iter().any(|t| t.holds(p))
            && !off_the_map(&self.map, p.0, p.1)
            && !crate::soldier_nav_blocked_for(self.nav, self.discs, p.0, p.1, self.foot)
    }

    /// `at`, or when nobody can stand there the nearest spot where a man who comes from `a` can.
    fn outside(&self, near: &[InTheWay<'a>], at: (f32, f32), a: (f32, f32)) -> (f32, f32) {
        let climbs = self.foot == NavAgent::InfantryVaulting;
        let mut at = at;
        for _ in 0..4 {
            at = match near.iter().find(|t| t.holds(at)) {
                Some(InTheWay::Wreck(_)) => crate::vehicles::tank_hulls::clear_of(self.nav, self.hulls, at.0, at.1),
                Some(&InTheWay::Disc(x, z, r)) => {
                    let from = if gap(at, (x, z)) > 1e-3 { at } else { a };
                    let k = r / gap(from, (x, z)).max(1e-3);
                    (x + (from.0 - x) * k, z + (from.1 - z) * k)
                }
                Some(InTheWay::House(h)) => h.outside(at),
                _ => match self.nav.foot_exit_point(at.0, at.1, climbs) {
                    Some(out) => out,
                    None => return at,
                },
            };
        }
        at
    }

    /// Where a man turns on his way round `things` and the closed cells about `cell`: their
    /// corners. When something else covers one of them he goes round that as well, so its
    /// corners count too. All of it is `known` from then on, and what was known is left out.
    fn turns(
        &self,
        near: &[InTheWay<'a>],
        known: &mut Known<'a>,
        mut things: Vec<InTheWay<'a>>,
        cell: Option<usize>,
    ) -> Vec<(f32, f32)> {
        let climbs = self.foot == NavAgent::InfantryVaulting;
        let mut cells = Vec::from_iter(cell);
        let mut turns = Vec::new();
        while known.things.len() <= IN_THE_WAY_MAX {
            let corners = if let Some(thing) = things.pop() {
                if known.things.contains(&thing) {
                    continue;
                }
                known.things.push(thing);
                thing.corners()
            } else if let Some(cell) = cells.pop() {
                if known.cells.contains(&cell) {
                    continue;
                }
                let (size, under) = ((WIDER_M, BLOCK_REACH), self.under_a_disc());
                let (block, corners) = self.nav.soldier_cells_round(cell, self.foot, size, under);
                known.cells.extend(block);
                corners
            } else {
                break;
            };
            for p in corners {
                if off_the_map(&self.map, p.0, p.1) {
                    continue;
                }
                let before = things.len() + cells.len();
                things.extend(near.iter().filter(|t| t.holds(p)));
                let walls = self.nav.foot_walls_at(p.0, p.1, climbs);
                things.extend(walls.map(InTheWay::Wall));
                let under = self.under_a_disc();
                cells.extend(self.nav.soldier_cell_at(p, self.foot, under));
                if things.len() + cells.len() == before {
                    turns.push(p);
                }
            }
        }
        turns
    }

    /// Where a man at `a` heads first to get onto the ground of his squad (`home`,
    /// [`NavGrid::foot_ground`]), on his way to `to`, when no route leads there: by a gap
    /// between walls, props and houses that is wide enough for him, and that the grid of the
    /// planner does not show.
    ///
    /// BUG-577: a man of a squad that had filed through the rubble of City 17 in formation
    /// was sent to the middle of the cell he stood in, the nearest he could get to them on
    /// the grid, and stood there while they went on.
    pub(crate) fn squeeze(
        &self,
        a: (f32, f32),
        last: (f32, f32),
        to: (f32, f32),
        home: &[bool],
    ) -> Option<Detour> {
        let there = |p| self.nav.on_ground(home, p, self.foot);
        let near = self.unseen(a, GAP_REACH_M);
        let mut spots = vec![a];
        let cells = self.nav.foot_cells_near(a, GAP_REACH_M).into_iter();
        spots.extend(cells.filter(|&c| there(c) && self.free(&near, c)));
        match self.find(&near, spots, last, to, |_, p| there(p), f32::MAX) {
            Way::By(turn) => Some(Detour::straight(turn)),
            _ => None,
        }
    }

    /// Where a man at `a` heads first on the shortest way to his place `to`, when his `route`
    /// as planned ends beside it because the grid shuts the ground there.
    ///
    /// BUG-584: he walked to the middle of the nearest open cell and stood there, up to four
    /// metres off his place behind the corner of a fence, for as long as his squad did.
    ///
    /// BUG-589: fences may shut him in there, `cut_off` from the ground of his squad. He
    /// climbs over one, as he does where the planner knows no route at all ([`Self::round`]).
    /// Between a house and a fence he had the one kind of ground on one side of a step and the
    /// other kind on the other: he set off for the fence, and was sent back to the middle of
    /// his cell, for ten seconds.
    pub(crate) fn way_to_place(
        &self,
        a: (f32, f32),
        last: (f32, f32),
        route: &[(f32, f32)],
        to: (f32, f32),
        cut_off: bool,
    ) -> Option<Detour> {
        let ends = *route.last()?;
        let mut spots = route_ahead(a, route);
        if gap(ends, to) <= HERE_M || gap(ends, spots[spots.len() - 1]) > HERE_M {
            return None;
        }
        let near = self.unseen(a, ROUTE_AHEAD_M);
        let to = self.outside(&near, to, a);
        let end = spots.len();
        spots.push(to);
        match self.find(&near, spots.clone(), last, to, |k, _| k == end, f32::MAX) {
            Way::By(turn) => Some(Detour::straight(turn)),
            Way::Shut if cut_off => self.over_a_fence(&near, spots, last),
            _ => None,
        }
    }

    /// BUG-583: fences shut a man in at the first of `way`, his last step having been `last`.
    /// Where he heads to climb over one of them, on the shortest way there is then to the last
    /// of `way`.
    fn over_a_fence(
        &self,
        near: &[InTheWay<'a>],
        way: Vec<(f32, f32)>,
        last: (f32, f32),
    ) -> Option<Detour> {
        if self.foot != NavAgent::Infantry {
            return None;
        }
        let climbing = Self {
            foot: NavAgent::InfantryVaulting,
            ..*self
        };
        let (a, end) = (way[0], way.len() - 1);
        let to = way[end];
        let Way::By(turn) = climbing.find(near, way, last, to, |k, _| k == end, f32::MAX) else {
            return None;
        };
        let k = (AT_FENCE_M / gap(a, turn)).min(1.0);
        let ahead = (a.0 + (turn.0 - a.0) * k, a.1 + (turn.1 - a.1) * k);
        Some(Detour {
            over: self.nav.foot_wall_crossed(a, ahead, false),
            ..Detour::straight(turn)
        })
    }

    /// Where a man at `a` whose last step was `last` heads next on his `route` (as planned,
    /// his destination last): the next point of it he can walk straight to, unless something
    /// lies on it or it is a long way round; then the first turn of the shortest way there is
    /// ([`Self::find`]).
    ///
    /// The planner's route used to be followed as it was. A man trod on the spot in front of
    /// a wreck (BUG-491) or a flagpole (BUG-565), a route that starts from the middle of a
    /// grid cell sent him into the corner of a prop (BUG-573), and he hung there until his
    /// squad was a hundred metres away.
    pub(crate) fn round(&self, a: (f32, f32), last: (f32, f32), route: &[(f32, f32)]) -> Detour {
        let mut way = route_ahead(a, route);
        let end = way.len() - 1;
        if end == 0 {
            return Detour::straight(a);
        }
        let near = self.unseen(a, ROUTE_AHEAD_M);
        way[end] = self.outside(&near, way[end], a);
        let back = turning(a, last);
        let planned = |open: &dyn Fn((f32, f32), (f32, f32)) -> bool| {
            // He need not go by every spot of it.
            let on = |k: usize| from_leg(way[k], way[k + 1], a) < ON_LEG_M;
            let mut next = 1;
            while next < end && (on(next) || open(a, way[next + 1])) {
                next += 1;
            }
            next
        };
        let open = |p, q| self.open(&near, p, q);
        let (mut next, mut most) = (0, f32::MAX);
        let to = way[end];
        if way.windows(2).all(|leg| open(leg[0], leg[1])) {
            next = planned(&open);
            let rest = way[next..].windows(2).map(|leg| gap(leg[0], leg[1]));
            most = back(way[next]) + gap(a, way[next]) + rest.sum::<f32>() - LONG_WAY_M;
            if most <= gap(a, to) {
                return Detour::straight(way[next]);
            }
        }
        let find = |s: &Self, near: &[InTheWay<'a>], most| {
            s.find(near, way.clone(), last, to, |k, _| k == end, most)
        };
        let found = find(self, &near, most);
        if let Way::By(turn) = found {
            return Detour::straight(turn);
        }
        if next > 0 {
            return Detour::straight(way[next]);
        }
        // BUG-571: a wreck shuts the only way on. He climbs over it.
        let is_wreck = |t: &InTheWay| matches!(t, InTheWay::Wreck(_));
        let at_wreck = near.iter().any(|t| is_wreck(t) && t.room(a) < SEES_SHUT_M);
        let but_wrecks: Vec<InTheWay> = near.iter().copied().filter(|t| !is_wreck(t)).collect();
        if but_wrecks.len() < near.len() {
            let bare = Self {
                hulls: &[],
                ..*self
            };
            if let Way::By(turn) = find(&bare, &but_wrecks, f32::MAX) {
                return Detour {
                    shut: at_wreck,
                    ..Detour::straight(turn)
                };
            }
        }
        // Fences do.
        if found == Way::Shut
            && let Some(over) = self.over_a_fence(&near, way.clone(), last)
        {
            return over;
        }
        // Failing everything he takes his route as planned.
        let walls_only = |p, q| self.open(&[], p, q);
        Detour {
            shut: at_wreck && route.len() > 1,
            ..Detour::straight(way[planned(&walls_only)])
        }
    }

    /// The shortest way from `spots[0]`, where a man stands whose last step was `last`, by the
    /// other `spots` to the first that is `there`, on his way to `to`; `Way::Shut` also when
    /// it would come to more than `most` metres.
    ///
    /// A leg is good when nothing at all stops him on it: no wall, none of the things `near`,
    /// no closed cell. What stops him on the best leg left is gone round: its corners join the
    /// spots. That is A* on the corners of everything about, of which only those are looked at
    /// that matter, so the way found is the shortest there is, wherever on it he asks again.
    ///
    /// The searches before this one each knew part of what was about, and what they did not
    /// know of sent him back. An engineer at one corner of a wreck set off for the next, found
    /// the first one nearer again a step later, and went to and fro until the match was over
    /// and his squad 90 m away (BUG-567). Things were gone round one after the other: from a
    /// flag into the wreck beside it and back, for three minutes (BUG-570). The search and the
    /// planner each led round another side, and a step on the way of the one brought him where
    /// the other had the say (BUG-575; turning on his heel has a price since,
    /// [`TURN_BACK_M`]). And a way was good that led through a barracks, when that was not
    /// among the things it had thought of (BUG-580).
    fn find(
        &self,
        near: &[InTheWay<'a>],
        mut spots: Vec<(f32, f32)>,
        last: (f32, f32),
        to: (f32, f32),
        there: impl Fn(usize, (f32, f32)) -> bool,
        most: f32,
    ) -> Way {
        let a = spots[0];
        let back = turning(a, last);
        let leg = |from: usize, so_far: f32, p: (f32, f32), to_spot: usize, q: (f32, f32)| {
            let turn = if from == 0 { back(q) } else { 0.0 };
            let so_far = so_far + gap(p, q) + turn;
            Leg {
                least: so_far + gap(q, to),
                so_far,
                from,
                to: to_spot,
            }
        };
        let most_spots = spots.len() + CORNERS_MAX;
        let mut known = Known::default();
        let mut from: Vec<Option<usize>> = vec![None; spots.len()];
        // The spots he has found the shortest way to, and how long that is.
        let mut reached = vec![(0usize, 0.0f32)];
        let mut legs: BinaryHeap<Leg> = (1..spots.len())
            .map(|k| leg(0, 0.0, a, k, spots[k]))
            .collect();
        while let Some(best) = legs.pop() {
            if best.least > most {
                return Way::Shut;
            }
            if from[best.to].is_some() {
                continue;
            }
            let (p, q) = (spots[best.from], spots[best.to]);
            let things: Vec<InTheWay> = self.stops(near, p, q).collect();
            let cell = things.is_empty().then(|| self.cell_on(p, q)).flatten();
            if things.is_empty() && cell.is_none() {
                from[best.to] = Some(best.from);
                if there(best.to, q) {
                    let mut first = best.to;
                    while let Some(before) = from[first].filter(|&k| k != 0) {
                        first = before;
                    }
                    return Way::By(spots[first]);
                }
                reached.push((best.to, best.so_far));
                let ahead = (1..spots.len()).filter(|&k| from[k].is_none());
                legs.extend(ahead.map(|k| leg(best.to, best.so_far, q, k, spots[k])));
                continue;
            }
            let turns = self.turns(near, &mut known, things, cell);
            if known.things.len() > IN_THE_WAY_MAX || spots.len() + turns.len() > most_spots {
                return Way::Unclear;
            }
            for turn in turns.into_iter().filter(|&p| gap(a, p) > HERE_M) {
                let k = spots.len();
                spots.push(turn);
                from.push(None);
                let ways_there = reached.iter();
                legs.extend(ways_there.map(|&(r, so_far)| leg(r, so_far, spots[r], k, turn)));
            }
        }
        Way::Shut
    }
}

/// The part of his `route` a man at `a` looks at, himself first. It ends a set way along the
/// route: when it ended at one of its turns, that end jumped by up to twenty metres as soon as
/// a step had brought the next one within reach.
fn route_ahead(a: (f32, f32), route: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut spots = vec![a];
    let mut left = ROUTE_AHEAD_M;
    for &p in route.iter().filter(|&&p| gap(a, p) > HERE_M) {
        let from = spots[spots.len() - 1];
        let leg = gap(from, p);
        if leg >= left {
            let k = left / leg;
            spots.push((from.0 + (p.0 - from.0) * k, from.1 + (p.1 - from.1) * k));
            break;
        }
        left -= leg;
        spots.push(p);
    }
    spots
}

/// Nearer (m) than this is here. From anywhere as near to a spot he can walk on from as from
/// the spot itself ([`WIDER_M`]).
const HERE_M: f32 = 0.005;

/// One leg of a way from spot to spot. The greatest of them is the one that makes for the
/// shortest way.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Leg {
    /// The least a way by it comes to (m) ...
    least: f32,
    /// ... and the part of it up to the end of the leg.
    so_far: f32,
    from: usize,
    to: usize,
}

impl Eq for Leg {}

impl Ord for Leg {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let least = other.least.total_cmp(&self.least);
        least.then_with(|| (other.to, other.from).cmp(&(self.to, self.from)))
    }
}

impl PartialOrd for Leg {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// What it costs a man at `a` whose last step was `last` to set off toward a spot (m), on top
/// of the way there: nothing unless he has to turn back.
fn turning(a: (f32, f32), last: (f32, f32)) -> impl Fn((f32, f32)) -> f32 {
    move |p| {
        let (dx, dz) = (p.0 - a.0, p.1 - a.1);
        let (was, len) = (last.0.phypot(last.1), dx.phypot(dz));
        if was < 0.005 || len < HERE_M {
            return 0.0;
        }
        TURN_BACK_M * (-(dx * last.0 + dz * last.1) / (was * len)).max(0.0)
    }
}

/// Nobody is sent to the far side of a structure whose radius (m) is more than this.
const FAR_SIDE_M: f32 = 2.0;

/// Where a man stands whose place `at` lies in the clearance of a flag or a structure of
/// `discs`: beside it, on the side where the middle of his squad is (`centre`).
///
/// BUG-582: such a place was left where it was. A man came as near to it as he could, slid
/// along the clearance or stood against it and looked for a way in, and one whose place lay
/// past the middle of a barracks went round to the back of it, away from his squad.
pub(crate) fn beside(discs: &[(f32, f32, f32)], centre: (f32, f32), at: (f32, f32)) -> (f32, f32) {
    let reach = |d: &(f32, f32, f32)| d.2 + crate::STRUCTURE_MODEL_CLEARANCE;
    let holds = |d: &&(f32, f32, f32)| gap((d.0, d.1), at) < reach(d) - RIM_M;
    let Some(d) = discs.iter().find(holds) else {
        return at;
    };
    let seen = |p: (f32, f32)| (p.0 - d.0).patan2(p.1 - d.1);
    let (own, mut turn) = (seen(centre), wrap_angle(seen(at) - seen(centre)));
    if d.2 > FAR_SIDE_M {
        let side = std::f32::consts::FRAC_PI_2;
        turn = turn.clamp(-side, side);
    }
    let ((s, c), ring) = ((own + turn).psin_cos(), reach(d) + RIM_M);
    (d.0 + ring * s, d.1 + ring * c)
}

/// How far (m) a place on closed ground is moved at most, and in what steps.
const OPEN_WITHIN_M: f32 = 3.0;
const OPEN_STEP_M: f32 = 0.25;

/// The nearest spot to a man's place `at` where he can stand, on this side of every wall, and
/// of two as near the one nearer to `centre`; `at` itself when there is none about.
///
/// BUG-584: the grid shuts whole cells, up to a metre beyond the outline of a house. The middle
/// of a squad that is put out of the house stands in there, and so do the places round it. The
/// men came as near as they could from outside and went to and fro there for good.
pub(crate) fn open_ground(
    at: (f32, f32),
    centre: (f32, f32),
    blocked: &dyn Fn(f32, f32) -> bool,
    wall_between: &dyn Fn((f32, f32), (f32, f32)) -> bool,
) -> (f32, f32) {
    if !blocked(at.0, at.1) {
        return at;
    }
    let rings = (OPEN_WITHIN_M / OPEN_STEP_M) as usize;
    (1..=rings)
        .find_map(|ring| {
            let r = ring as f32 * OPEN_STEP_M;
            (0..16)
                .map(|k| {
                    let (s, c) = (k as f32 * std::f32::consts::TAU / 16.0).psin_cos();
                    (at.0 + r * s, at.1 + r * c)
                })
                .filter(|&p| !blocked(p.0, p.1) && !wall_between(at, p))
                .min_by(|p, q| gap(*p, centre).total_cmp(&gap(*q, centre)))
        })
        .unwrap_or(at)
}

/// A man farther (m) than this inside a structure's clearance walks out of it, and the push
/// that keeps everyone outside moves nobody farther.
pub(crate) const FOUNDED_OVER_M: f32 = 0.15;

/// BUG-566: where a man at `at` whom a building was founded over walks to get out of it: the
/// nearest spot outside `discs` he can reach without crossing a wall. `None` when he stands
/// outside, or so little inside that the push sees to it.
///
/// The structures' push used to put him there at once. An OKW truck that set up among four
/// Sturmpioneers threw them four metres apart in one tick, and so did a barracks placed on
/// a squad.
pub(crate) fn way_out(
    nav: &NavGrid,
    discs: &[(f32, f32, f32)],
    at: (f32, f32),
    foot: NavAgent,
    stand: impl Fn((f32, f32)) -> bool,
) -> Option<(f32, f32)> {
    let gap = |d: &(f32, f32, f32), p: (f32, f32)| (d.0 - p.0).phypot(d.1 - p.1);
    let reach = |d: &(f32, f32, f32)| d.2 + crate::STRUCTURE_MODEL_CLEARANCE;
    let deep = |d: &(f32, f32, f32)| reach(d) - gap(d, at);
    let over = discs
        .iter()
        .filter(|d| deep(d) > FOUNDED_OVER_M)
        .max_by(|a, b| deep(a).total_cmp(&deep(b)))?;
    let own = (at.0 - over.0).patan2(at.1 - over.1);
    let ring = reach(over) + 0.02;
    let spot = |turn: f32| {
        let (s, c) = (own + turn).psin_cos();
        (over.0 + ring * s, over.1 + ring * c)
    };
    let free = |p: &(f32, f32)| {
        !crate::soldier_nav_blocked_for(nav, discs, p.0, p.1, foot)
            && !discs.iter().any(|d| gap(d, *p) < reach(d))
            && stand(*p)
            && !walls_between(nav, at, *p, foot)
    };
    // Every fifteen degrees round the building, from his own side on.
    let turns = (0..=12).flat_map(|k| [k as f32, -(k as f32)]);
    let out = turns.map(|k| spot(k * 0.2618)).find(free);
    Some(out.unwrap_or_else(|| spot(0.0)))
}

/// Whether a wall stands on the straight way from `a` to `b`, looked at metre by metre: a
/// single look only knows the walls near its two ends.
fn walls_between(nav: &NavGrid, a: (f32, f32), b: (f32, f32), foot: NavAgent) -> bool {
    let vaulting = foot == NavAgent::InfantryVaulting;
    let n = (b.0 - a.0).phypot(b.1 - a.1).ceil().max(1.0);
    let at = |i: f32| (a.0 + (b.0 - a.0) * i / n, a.1 + (b.1 - a.1) * i / n);
    (0..n as i32).any(|i| nav.foot_step_crosses_for(at(i as f32), at(i as f32 + 1.0), vaulting))
}

/// The vehicle hulls a squad on foot has to do with this tick.
#[derive(Debug, Clone, Default)]
pub(crate) struct NearHulls {
    /// Wrecks, the map's own included (BUG-640), and standing vehicles (BUG-587) among its
    /// men: they walk round these. The nav grid does not know them.
    pub wrecks: Vec<Hull>,
    /// Every hull, the map's own included, where the squad stands or is about to stop:
    /// nobody takes his place in one or against it.
    pub parked: Vec<Hull>,
}

impl SimWorld {
    /// BUG-491: the hulls near each squad on foot; squads without any are left out.
    pub(crate) fn m85_hulls_by_squad(&self) -> BTreeMap<SquadId, NearHulls> {
        let widest = |offs: &[(f32, f32)], men: usize| {
            let far = offs.iter().take(men).map(|o| o.0.phypot(o.1));
            far.fold(0.0f32, f32::max)
        };
        self.squads
            .values()
            .filter(|s| {
                s.models > 0
                    && !s.role.is_vehicle()
                    && s.garrisoned_in.is_none()
                    && s.boarded_in.is_none()
            })
            .filter_map(|s| {
                let men = s.models as usize;
                let reach = widest(&s.slot_offsets, men) + LOOK_AHEAD_M;
                let mut wrecks = self.m84_wreck_hulls_near(s.x, s.z, reach);
                wrecks.extend(self.m85_parked_hulls_near(s.x, s.z, reach));
                let end = s.waypoints.last().copied().or(s.target_pos);
                let (x, z) = end.unwrap_or((s.x, s.z));
                let parked = if route_left(s) <= crate::movement::infantry_flow::HAND_OVER_MAX_M * 1.5 {
                    let reach = widest(&s.slot_goal_offsets, men) + SOLDIER_HULL_CLEARANCE_M + 1.0;
                    let mut hulls = self.m84_hulls_near(x, z, reach);
                    hulls.extend(self.m85_parked_hulls_near(x, z, reach));
                    hulls
                } else {
                    Vec::new()
                };
                let near = NearHulls { wrecks, parked };
                (!near.wrecks.is_empty() || !near.parked.is_empty()).then_some((s.id, near))
            })
            .collect()
    }

    /// BUG-473: no soldier of a halted squad has his place in a vehicle hull or against it.
    ///
    /// BUG-491: his place is moved, and he walks there. He used to be moved himself, up to
    /// 6 m in a tick; and a man whose way led past a hull was put back every time he took a
    /// step on it, and trod on the spot for as long as his squad stood.
    pub(crate) fn m85_places_clear_of_hulls(&mut self, near: &BTreeMap<SquadId, NearHulls>) {
        for (id, hulls) in near.iter().filter(|(_, n)| !n.parked.is_empty()) {
            let Some(sq) = self.squads.get_mut(id) else {
                continue;
            };
            if sq.target_pos.is_some() || !sq.waypoints.is_empty() || !sq.role.is_infantry() {
                continue;
            }
            let (x, z) = (sq.x, sq.z);
            let men = sq.slot_goal_offsets.iter().take(sq.models as usize);
            let mut spots: Vec<_> = men.map(|o| (x + o.0, z + o.1)).collect();
            if crate::vehicles::tank_hulls::spots_clear_of_hulls(&self.nav, &hulls.parked, &mut spots) {
                for (o, at) in sq.slot_goal_offsets.iter_mut().zip(spots) {
                    *o = (at.0 - x, at.1 - z);
                }
            }
        }
    }
}

/// Farthest from the squad's middle the place of a man who fell is kept (m).
const VACANT_REACH_M: f32 = 3.0;

/// BUG-488: where round the squad's middle the next man to join takes slot `i`: the slot's
/// own seat when that is near enough, otherwise a spot close by.
pub(crate) fn vacant_place(i: usize, seat: Option<(f32, f32)>) -> (f32, f32) {
    seat.filter(|s| s.0.phypot(s.1) <= VACANT_REACH_M)
        .unwrap_or_else(|| {
            // Round the middle by the golden angle: no two of them on one spot.
            let a = i as f32 * 2.4;
            (1.4 * a.psin(), 1.4 * a.pcos())
        })
}

/// Men still file through a gap this wide (m) between two base structures.
const NARROW_SHUT_M: f32 = 2.0 * SQUEEZE_M;
/// How far off its middle line (m) the squad's centre may pass through one.
const NARROW_PLAY_M: f32 = 0.3;

/// Pairs `(i, k, gap)` of the footprints `discs` whose rims are less than `within` m apart.
fn close_pairs(
    discs: &[(f32, f32, f32)],
    within: f32,
) -> impl Iterator<Item = (usize, usize, f32)> + '_ {
    discs
        .iter()
        .enumerate()
        .flat_map(move |(i, &(ax, az, ar))| {
            discs
                .iter()
                .enumerate()
                .skip(i + 1)
                .filter_map(move |(k, &(bx, bz, br))| {
                    let apart = ar + br + within;
                    let (dx, dz) = (bx - ax, bz - az);
                    let near = dx.abs() < apart && dz.abs() < apart;
                    let gap = near.then(|| dx.phypot(dz) - ar - br)?;
                    (gap < within).then_some((i, k, gap))
                })
        })
}

/// BUG-495: the footprints `discs` of the base structures as a squad's *centre* keeps
/// [`crate::STRUCTURE_INFANTRY_CLEARANCE`] off them. Where two stand so near each other that
/// this would shut a gap the men can walk through one behind the other, both give way.
///
/// The clearance is there for the men beside the centre, but a squad goes through a narrow
/// place in file. On The Steppes two pillboxes of a British base stand 2.2 m apart. The
/// ground between them is open, so every way home led through there, and the centre stopped
/// in the middle of it for want of ten centimetres a side: the squad ran on the spot between
/// its own pillboxes until the retreat was called off (open since M84b).
pub(crate) fn centre_discs(discs: &[(f32, f32, f32)]) -> Vec<(f32, f32, f32)> {
    give_way(discs, crate::STRUCTURE_INFANTRY_CLEARANCE, SQUEEZE_M)
}

/// `discs` for something whose middle keeps `full` metres off them, and has to have `least`:
/// two that stand too near each other for `full` give way to it.
fn give_way(discs: &[(f32, f32, f32)], full: f32, least: f32) -> Vec<(f32, f32, f32)> {
    let mut out = discs.to_vec();
    for (i, k, gap) in close_pairs(discs, 2.0 * (full + NARROW_PLAY_M)) {
        let off = (0.5 * gap - NARROW_PLAY_M).max(least);
        if gap >= 2.0 * least && off < full {
            for j in [i, k] {
                out[j].2 = out[j].2.min(discs[j].2 + off - full);
            }
        }
    }
    out
}

/// BUG-498: the footprints `discs` that stop vehicles as a hull keeps
/// [`crate::STRUCTURE_VEHICLE_CLEARANCE`] off them, giving way like [`centre_discs`]. The
/// planner sent tanks between a headquarters and a post 5.16 m apart, and they stopped at the
/// mouth of the gap for want of four centimetres until their order was dropped.
pub(crate) fn hull_discs(discs: &[(f32, f32, f32)]) -> Vec<(f32, f32, f32)> {
    let (full, least) = (
        crate::STRUCTURE_VEHICLE_CLEARANCE,
        crate::vehicles::vehicle_drive::HULL_SQUEEZE_M,
    );
    give_way(discs, full, least)
}

/// BUG-495, the other half: the pairs of base structures nobody fits between. The planner
/// must not lead anyone there: two bunkers of a Minsk Pocket base stand 0.9 m apart.
pub(crate) fn shut_gaps(discs: &[(f32, f32, f32)]) -> Vec<FootGap> {
    close_pairs(discs, NARROW_SHUT_M)
        .map(|(i, k, _)| ((discs[i].0, discs[i].1), (discs[k].0, discs[k].1)))
        .collect()
}

/// The least room (m) a squad's centre leaves between itself and a house or base structure
/// where it has to squeeze by.
pub(crate) const SQUEEZE_M: f32 = crate::STRUCTURE_MODEL_CLEARANCE + 0.05;
/// ... and what it tries before that.
pub(crate) const SQUEEZE_PADS_M: [f32; 3] = [0.9, 0.7, SQUEEZE_M];

/// How far (m) the centre of `sq`, on foot, keeps from the footprints `discs` on its way to
/// `to`: the usual clearance, or [`SQUEEZE_M`] where its route runs nearer by one than that
/// (BUG-496).
pub(crate) fn clearance(sq: &Squad, discs: &[(f32, f32, f32)], to: (f32, f32)) -> f32 {
    let full = crate::structure_clearance(sq.role);
    let near = |p: (f32, f32)| {
        discs
            .iter()
            .any(|&(x, z, r)| (p.0 - x).powi(2) + (p.1 - z).powi(2) < (r + full - 0.02).powi(2))
    };
    if near(to) || near((sq.x, sq.z)) {
        SQUEEZE_M
    } else {
        full
    }
}

/// BUG-496: a squad on foot that would be pushed to `out` to keep its clearance is on its way
/// through a narrow place: `out` is no ground to stand on, or its next leg is open from where
/// it stands and not from there, or its route leads through the ring round one of `discs`
/// and it would be pushed out of that again at every step it takes in.
pub(crate) fn squeezes_by(
    sq: &Squad,
    nav: &NavGrid,
    discs: &[(f32, f32, f32)],
    out: (f32, f32),
) -> bool {
    let agent = sq.nav_agent();
    let at = (sq.x, sq.z);
    let ring = crate::structure_clearance(sq.role) - 0.02;
    sq.target_pos.is_some_and(|to| {
        discs
            .iter()
            .any(|&(x, z, r)| (to.0 - x).powi(2) + (to.1 - z).powi(2) < (r + ring).powi(2))
            || (nav.is_blocked_world_for(out.0, out.1, agent)
                && !nav.is_blocked_world_for(at.0, at.1, agent))
            || (nav.leg_clear_for(at, to, agent) && !nav.leg_clear_for(out, to, agent))
    })
}

/// Farthest a crewman's seat lies from his gun (m).
pub const CREW_REACH_M: f32 = 4.5;
/// Seats `(right, forward)` of a crew round its gun: retail
/// `squad_formations/team_weapon_hmg_reverse_wedge`, a pair either side at 3 m
/// (`formations/squad_hmg_team_weapon`) with each second man 2.75 m behind his mate
/// (`element_wt_hmg_*_flank_line`), and one 4 m behind the gun.
const CREW_SPOTS_M: [(f32, f32); 6] = [
    (-3.0, 0.25),
    (3.0, 0.25),
    (-0.2, -4.0),
    (-1.9, -2.5),
    (1.9, -2.5),
    (0.0, -2.2),
];
/// Two seats nearer than this (m) are one.
const CREW_SPACING_M: f32 = 1.0;
/// A crew this close (m) to where it is ordered, looking within this (rad) of where it is
/// told to look, is there already.
pub(crate) const CREW_HOLDS_M: f32 = 1.0;
pub(crate) const CREW_HOLDS_RAD: f32 = 0.25;
/// A gun turned by more than this (rad) takes its crew round with it; up to there they keep
/// their seats.
pub(crate) const CREW_TURN_RAD: f32 = 0.5;

/// An order spent where the squad stands: whatever it was told before is over.
fn order_spent(sq: &mut Squad) {
    sq.capturing_point = None;
    sq.order = crate::OrderKind::None;
    sq.focus_target = None;
    sq.focus_building = None;
}

/// BUG-492: a standing squad on foot told to walk onto ground it cannot reach, whose route
/// ends where it already stands (`end`): it stays, and turns to `facing`. Its men used to
/// form up for the spot it could not reach and, the tick after, to settle back, every time
/// the order came again: a machine-gun crew at the edge of a pond on Crossing in the Woods
/// trod to and fro for as long as its AI wanted it on the far bank.
pub(crate) fn goes_nowhere(sq: &mut Squad, end: (f32, f32), facing: Option<f32>) -> bool {
    let standing = !sq.role.is_vehicle()
        && sq.models > 0
        && sq.target_pos.is_none()
        && sq.waypoints.is_empty()
        && !sq.retreating;
    if !standing || (sq.x - end.0).phypot(sq.z - end.1) > CREW_HOLDS_M {
        return false;
    }
    if let Some(f) = facing {
        // A gun that is set up is packed before it turns (`step_movement`).
        sq.desired_facing = Some(f);
    }
    order_spent(sq);
    true
}

/// BUG-487: an order that sends a standing gun crew where it already stands. What it was told
/// to do besides is over, and it turns to `facing`; `true` when that was all.
///
/// The AI holds its guns with such an order every second. Each one solved the crew's seats
/// anew by the order's rules, and the next tick by the idle rules again: with the two at
/// odds, the men ran to and fro between two formations for as long as the gun stood there
/// (and until BUG-483 they were put there without walking). A crew told to look elsewhere is
/// seated for that by the idle rules alone.
pub(crate) fn crew_stays_put(sq: &mut Squad, (x, z): (f32, f32), facing: Option<f32>) -> bool {
    let standing = sq.role.is_team_weapon()
        && sq.models > 0
        && sq.target_pos.is_none()
        && sq.waypoints.is_empty()
        && !sq.retreating
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none();
    if !standing || (sq.x - x).phypot(sq.z - z) > CREW_HOLDS_M {
        return false;
    }
    let looks = sq.desired_facing.unwrap_or(sq.facing_yaw);
    if let Some(f) = facing.filter(|f| wrap_angle(f - looks).abs() > CREW_HOLDS_RAD) {
        // `step_movement` packs the gun up first, when it has to.
        sq.desired_facing = Some(f);
        sq.gun_crew.turned_for = None;
        sq.cover_facing = None;
    }
    order_spent(sq);
    true
}

impl SimWorld {
    /// The base structures' footprints as a squad's centre keeps clear of them
    /// ([`centre_discs`]).
    pub(crate) fn m85_centre_discs(&self) -> Vec<(f32, f32, f32)> {
        let discs = self.structure_footprints();
        if discs == self.m29.flag_discs && self.m29.centre_discs.len() == discs.len() {
            return self.m29.centre_discs.clone();
        }
        centre_discs(&discs)
    }

    /// The footprints that stop vehicles as a hull keeps clear of them ([`hull_discs`]).
    pub(crate) fn m85_hull_discs(&self) -> Vec<(f32, f32, f32)> {
        let discs = self.vehicle_footprints();
        if discs == self.m29.vehicle_discs && self.m29.hull_discs.len() == discs.len() {
            return self.m29.hull_discs.clone();
        }
        hull_discs(&discs)
    }

    /// BUG-487: seats for the crew of a gun at `(x, z)` that looks along `yaw`. `seats`
    /// (world) come from the cover search every squad uses, which looks nine metres round
    /// for a wall to line up on: four of six Maxim gunners knelt eight metres from their
    /// gun. A man seated farther than [`CREW_REACH_M`] from it gets the first free spot of
    /// the retail crew layout instead.
    pub(crate) fn m85_crew_seats(
        &self,
        (x, z): (f32, f32),
        yaw: f32,
        mut seats: Vec<(f32, f32)>,
    ) -> Vec<(f32, f32)> {
        let near = |p: (f32, f32)| (p.0 - x).phypot(p.1 - z) <= CREW_REACH_M;
        if seats.iter().all(|&p| near(p)) {
            return seats;
        }
        let discs = self.structure_footprints();
        let mut spots: Vec<(f32, f32)> = CREW_SPOTS_M
            .into_iter()
            .map(|o| formation::rotate_local(o, yaw))
            .map(|o| self.clamp_to_reachable((x, z), (x + o.0, z + o.1), &discs))
            .collect();
        for i in 0..seats.len() {
            if near(seats[i]) {
                continue;
            }
            let free = spots.iter().position(|s| {
                seats
                    .iter()
                    .enumerate()
                    .all(|(k, p)| k == i || (p.0 - s.0).phypot(p.1 - s.1) >= CREW_SPACING_M)
            });
            seats[i] = match free {
                Some(k) => spots.remove(k),
                // Boxed in: beside the gun.
                None => (x, z),
            };
        }
        seats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three metres a second at 8 Hz.
    const PACE: f32 = 0.375;

    fn walk_to(mut left: f32) -> (Vec<f32>, f32) {
        let mut steps = Vec::new();
        let mut last = (0.0, 0.0);
        for _ in 0..200 {
            last = step(last, (0.0, 0.0), (left, 0.0), PACE, PACE);
            left -= last.0;
            steps.push(last.0);
            if left.abs() < 1e-4 && last.0.abs() < 1e-4 {
                break;
            }
        }
        (steps, left)
    }

    #[test]
    fn bug484_a_man_gathers_pace_and_stops_on_his_slot() {
        for d in [0.3f32, 0.9, 2.0, 5.0] {
            let (steps, left) = walk_to(d);
            assert!(left.abs() < 1e-3, "{d} m: stops {left:.3} m off his slot");
            assert!(
                steps.iter().all(|s| *s > -1e-4),
                "{d} m: walks back {steps:?}"
            );
            for w in steps.windows(2) {
                assert!(
                    w[1] - w[0] <= GATHER_STRIDES * PACE + 1e-4,
                    "{d} m: leaps from {:.2} to {:.2}",
                    w[0],
                    w[1]
                );
            }
            assert!(steps.iter().all(|s| *s <= PACE + 1e-4), "{d} m: at a walk");
        }
    }

    #[test]
    fn bug484_a_man_out_of_place_hurries_and_one_left_behind_runs() {
        let march = (PACE, 0.0);
        let steady = |off: f32| {
            let mut last = march;
            for _ in 0..20 {
                last = step(last, march, (off, 0.0), PACE, PACE * hurry(off.abs()));
            }
            last.0 / PACE
        };
        assert!((steady(0.8) - HURRY_STRIDES).abs() < 0.01);
        assert!((steady(6.0) - RUN_STRIDES).abs() < 0.01);
        // Ahead of the squad he waits; he does not walk back into it.
        assert!(steady(-3.0).abs() < 0.01, "{}", steady(-3.0));
    }
}
