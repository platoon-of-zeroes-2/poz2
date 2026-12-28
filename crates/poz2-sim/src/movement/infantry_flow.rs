//! Milestone 80 track 2 (BUG-456): infantry that flows.
//!
//! Measured on retail maps, a walking squad swung its facing by a full radian a tick,
//! bent its line of march by up to 135° on one waypoint, and after its centre had stopped
//! its soldiers walked another ten metres between them, some of them setting off again a
//! second or two later. Four causes, four rules:
//!
//! * **Corners.** A squad walked to the exact waypoint, dropped what was left of its stride
//!   there and turned on the spot. It now aims [`LOOK_AHEAD_M`] along its route and rounds
//!   the corner wherever the straight line to that point is open ([`look_ahead`]).
//! * **Slots belong to men.** Formation slots came in the solver's order and soldier `i`
//!   took slot `i`, so every order, arrival and re-solve sent men through one another.
//!   [`assign_slots`] hands each slot to the man nearest to it, and the marching wedge keeps
//!   one such assignment for the whole walk ([`drill`]).
//! * **One formation per arrival.** The order solved a formation at the goal, and the idle
//!   solver threw it away for its own on the first tick after the squad stopped. A settled
//!   squad now keeps the seats it has until another set is really better cover
//!   ([`SimWorld::m80_keep_seats`]): turning to shoot at someone else moves nobody.
//! * **Turning.** Soldiers turn at [`INFANTRY_TURN_RAD_PER_SEC`]; the ordered facing is
//!   turned to after arrival, never snapped to.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};

use crate::{
    CoverLevel, NavAgent, NavGrid, OrderKind, SimWorld, Squad, SquadId, cover_from_u8, cover_max,
    cover_rank, dist_sq, formation, wrap_angle,
};

/// How far along its route (m) a squad on foot aims.
pub const LOOK_AHEAD_M: f32 = 2.6;
/// Top turn rate (rad/s) of a squad on foot: about 30° a tick.
pub const INFANTRY_TURN_RAD_PER_SEC: f32 = 4.2;
/// A squad on foot slows down over its last metres.
pub const BRAKING_M: f32 = 1.4;
/// Slower than this share of its pace it never walks in.
pub const BRAKING_FLOOR: f32 = 0.4;
/// The wedge hands its slots out again once the squad has turned this far (rad).
const WEDGE_REASSIGN_RAD: f32 = 0.9;
/// How early a marching squad opens into its ordered formation: this many times the
/// longest way a man has to his slot, and never farther out than [`HAND_OVER_MAX_M`] or
/// nearer than [`HAND_OVER_MIN_M`].
const HAND_OVER_LEAD: f32 = 2.0;
pub(crate) const HAND_OVER_MAX_M: f32 = 9.0;
const HAND_OVER_MIN_M: f32 = 2.5;
/// A work party leaves the wedge for its marks this far (m) from its site.
const WORK_PARTY_OPENS_M: f32 = 3.0;
/// Swapping two men's slots has to save this much (m², summed squares).
const SWAP_GAIN_M2: f32 = 0.05;
/// Two slots this close together are the same slot.
const SAME_SLOT_M: f32 = 0.25;
/// Cover levels, over the whole squad, that new seats have to add before anyone moves.
const RESEAT_GAIN: u32 = 2;
/// A squad that stopped this close to its ordered point has the formation it was ordered.
const ORDERED_GOAL_M: f32 = 1.0;
/// Width (m) of the ground beside a piece of cover that counts as behind it.
const HUG_M: f32 = 1.1;

/// Per-squad state of the marching wedge.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MarchState {
    /// `wedge[i]` is the wedge slot of soldier `i`; empty while the squad is not marching.
    #[serde(default)]
    pub wedge: Vec<u8>,
    /// Heading of the wedge the slots were handed out at.
    #[serde(default)]
    pub yaw: f32,
    /// The goal the squad has begun to open out for: it does not close up again on the way.
    #[serde(default)]
    pub opened_for: Option<(f32, f32)>,
    /// The spot the squad's goal slots were solved for by its order.
    #[serde(default)]
    pub formed_for: Option<(f32, f32)>,
}

/// Which goal each man takes: `result[i]` is the index into `goals` for the man at
/// `men[i]`. Every man has exactly one goal; together they walk (close to) the least summed
/// squared distance, so no two paths cross. Men already in the right slot keep it.
pub fn slot_assignment(men: &[(f32, f32)], goals: &[(f32, f32)]) -> Vec<usize> {
    let n = men.len().min(goals.len());
    let d = |i: usize, g: usize| dist_sq(men[i].0, men[i].1, goals[g].0, goals[g].1);
    let mut take: Vec<usize> = (0..n).collect();
    // Pairwise exchange from the order given until no exchange saves anything worth while.
    for _ in 0..n * n {
        let mut swapped = false;
        for i in 0..n {
            for j in i + 1..n {
                let (a, b) = (take[i], take[j]);
                if d(i, a) + d(j, b) > d(i, b) + d(j, a) + SWAP_GAIN_M2 {
                    take.swap(i, j);
                    swapped = true;
                }
            }
        }
        if !swapped {
            break;
        }
    }
    take
}

/// Reorder the first `count` of `goals` so each of the first `count` `men` gets his own.
pub fn assign_slots(men: &[(f32, f32)], goals: &mut [(f32, f32)], count: usize) {
    let n = count.min(men.len()).min(goals.len());
    let take = slot_assignment(&men[..n], &goals[..n]);
    let from = goals[..n].to_vec();
    for (i, g) in take.into_iter().enumerate() {
        goals[i] = from[g];
    }
}

/// How the men of a squad place themselves this tick (Milestone 85).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Drill {
    /// On their goal slots round the squad's centre.
    Form,
    /// Marching in these offsets round the moving centre: the wedge, or a crew's own layout.
    March(Vec<(f32, f32)>),
    /// Each man straight to his goal slot round the spot the squad is going to.
    Arrive((f32, f32)),
}

/// What the men of `sq` do this tick. Hands out the wedge slots once a march and keeps them.
///
/// Milestone 85 (BUG-486): the wedge has a heading of its own and swings round slowly
/// ([`crate::movement::infantry_gait::wedge_yaw`]), and a squad running home keeps to it like any other:
/// its men used to hold whatever shape they were caught in, six metres wide through every
/// gap, and only sorted themselves out once they were home. Once the squad opens out, every
/// man walks straight to where he will stand, not to a slot that is still on the move.
pub(crate) fn drill(sq: &mut Squad) -> Drill {
    let end = sq.waypoints.last().copied().or(sq.target_pos);
    let Some(end) = end.filter(|_| {
        sq.target_pos.is_some() && !sq.role.is_vehicle() && !sq.slot_goal_offsets.is_empty()
    }) else {
        fall_out(sq);
        return Drill::Form;
    };
    let offs = if sq.role.is_team_weapon() {
        sq.slot_goal_offsets.clone()
    } else {
        let yaw = crate::movement::infantry_gait::wedge_yaw(sq);
        formation::moving_skirmish(sq, yaw)
    };
    if walks_into_goals(sq, &offs, end) {
        fall_out(sq);
        sq.march.opened_for = Some(end);
        return if has_ordered_formation(sq, end) {
            Drill::Arrive(end)
        } else {
            Drill::Form
        };
    }
    if sq.role.is_team_weapon() {
        return Drill::March(offs);
    }
    let n = offs.len();
    let yaw = sq.gait.yaw.unwrap_or(sq.facing_yaw);
    let turned = wrap_angle(yaw - sq.march.yaw).abs() > WEDGE_REASSIGN_RAD;
    if sq.march.wedge.len() != n || turned {
        let men: Vec<(f32, f32)> = (0..n)
            .map(|i| sq.slot_offsets.get(i).copied().unwrap_or(offs[i]))
            .collect();
        sq.march.wedge = slot_assignment(&men, &offs)
            .into_iter()
            .map(|g| g as u8)
            .collect();
        sq.march.yaw = yaw;
    }
    Drill::March(sq.march.wedge.iter().map(|&g| offs[g as usize]).collect())
}

/// From the wedge into the ordered slots: each man the one nearest to him.
fn fall_out(sq: &mut Squad) {
    sq.gait.halt();
    if !sq.march.wedge.is_empty() {
        sq.march.wedge.clear();
        if !crate::worksite::works_at_rim(sq.order) {
            take_nearest_goals(sq);
        }
    }
}

/// Whether a marching squad is near enough to the formation it was ordered to start walking
/// into it: far enough out that the man with the longest way has reached his slot when the
/// squad stops. A squad without a formation for where it goes keeps its wedge.
fn walks_into_goals(sq: &Squad, wedge: &[(f32, f32)], end: (f32, f32)) -> bool {
    if !has_ordered_formation(sq, end) {
        // A work party goes to the marks round its site, which are its goal slots already.
        return crate::worksite::works_at_rim(sq.order)
            && dist_sq(end.0, end.1, sq.x, sq.z) <= WORK_PARTY_OPENS_M * WORK_PARTY_OPENS_M;
    }
    // Along its route, not as the crow flies: the spot may lie behind a wall.
    let left = crate::movement::infantry_gait::route_left(sq);
    if sq.march.opened_for == Some(end) {
        // It does not close up again, unless a new route takes it a long way round.
        return left <= HAND_OVER_MAX_M * 1.5;
    }
    if left > HAND_OVER_MAX_M {
        return false;
    }
    let n = (sq.models as usize).min(sq.slot_goal_offsets.len());
    let goals = &sq.slot_goal_offsets[..n];
    let take = slot_assignment(&wedge[..n.min(wedge.len())], goals);
    let longest = take
        .iter()
        .enumerate()
        .map(|(i, &g)| dist_sq(wedge[i].0, wedge[i].1, goals[g].0, goals[g].1).sqrt())
        .fold(0.0f32, f32::max);
    left <= (longest * HAND_OVER_LEAD).max(HAND_OVER_MIN_M)
}

/// The squad's goal slots were solved for `end`, where it is going.
fn has_ordered_formation(sq: &Squad, end: (f32, f32)) -> bool {
    !sq.retreating
        && sq.march.formed_for.is_some_and(|g| {
            let r = crate::movement::travel_progress::NEAR_GOAL_M;
            dist_sq(g.0, g.1, end.0, end.1) <= r * r
        })
}

/// Hand the squad's goal slots out again by who stands nearest.
pub(crate) fn take_nearest_goals(sq: &mut Squad) {
    let n = sq.models as usize;
    let men = sq.slot_offsets.clone();
    assign_slots(&men, &mut sq.slot_goal_offsets, n);
}

/// Point the squad at `goal` (offsets in any order): every man takes the slot nearest to
/// him, so nobody crosses the squad to stand where another man already stands.
pub(crate) fn set_formation_goal_nearest(sq: &mut Squad, mut goal: Vec<(f32, f32)>) {
    if let Some(same) = same_slots(sq, &goal) {
        // The formation it already has, in whatever order it came: nobody trades places.
        goal = same;
    } else {
        let men = sq.slot_offsets.clone();
        assign_slots(&men, &mut goal, sq.models as usize);
    }
    crate::set_formation_goal(sq, goal);
}

/// `goal` in the order the squad's men already hold it, when it is the same set of slots, or
/// most of them are the same.
///
/// Milestone 85 (BUG-574): a single slot that had been moved, out of the house it lay in,
/// had all of them handed out again every tick, by who stood nearest at the moment. The men
/// of a mortar nine metres away changed places, and with them their ways round a fence, for
/// as long as twenty seconds before the last had found his.
fn same_slots(sq: &Squad, goal: &[(f32, f32)]) -> Option<Vec<(f32, f32)>> {
    let n = sq.models as usize;
    if n == 0 || goal.len() < n || sq.slot_goal_offsets.len() < n {
        return None;
    }
    let held = &sq.slot_goal_offsets[..n];
    let mut left = goal[..n].to_vec();
    let mut out: Vec<Option<(f32, f32)>> = vec![None; n];
    // First the slots that are still there, then the moved ones.
    for within in [SAME_SLOT_M, f32::INFINITY] {
        for (slot, g) in out.iter_mut().zip(held).filter(|(slot, _)| slot.is_none()) {
            let (i, d2) = left
                .iter()
                .enumerate()
                .map(|(i, o)| (i, dist_sq(o.0, o.1, g.0, g.1)))
                .min_by(|a, b| a.1.total_cmp(&b.1))?;
            if d2 <= within * within {
                *slot = Some(left.swap_remove(i));
            }
        }
        if left.len() * 2 > n {
            return None;
        }
    }
    let kept = out.into_iter().flatten();
    Some(kept.chain(goal[n..].iter().copied()).collect())
}

/// The distance from `(cx, cz)` to the segment `a → b`.
fn segment_gap(a: (f32, f32), b: (f32, f32), cx: f32, cz: f32) -> f32 {
    let (dx, dz) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dz * dz;
    let t = if len2 < 1e-9 {
        0.0
    } else {
        (((cx - a.0) * dx + (cz - a.1) * dz) / len2).clamp(0.0, 1.0)
    };
    dist_sq(a.0 + dx * t, a.1 + dz * t, cx, cz).sqrt()
}

/// The straight line `a → b` is open ground for soldiers, `pad` clear of every disc.
fn line_open(
    nav: &NavGrid,
    discs: &[(f32, f32, f32)],
    pad: f32,
    a: (f32, f32),
    b: (f32, f32),
) -> bool {
    // Never over a wall the route did not choose to vault: plain infantry rules.
    let (x0, x1) = (a.0.min(b.0) - pad, a.0.max(b.0) + pad);
    let (z0, z1) = (a.1.min(b.1) - pad, a.1.max(b.1) + pad);
    let beside =
        |cx: f32, cz: f32, r: f32| cx + r < x0 || cx - r > x1 || cz + r < z0 || cz - r > z1;
    discs
        .iter()
        .all(|&(cx, cz, r)| beside(cx, cz, r) || segment_gap(a, b, cx, cz) >= r + pad)
        && nav.leg_clear_for(a, b, NavAgent::Infantry)
}

/// Round the next corner: while the squad's next waypoint is nearer than [`LOOK_AHEAD_M`]
/// and the ground is open, the waypoint slides along the leg after it, so the line of march
/// bends over a few metres instead of on a point. The last waypoint never moves.
pub(crate) fn look_ahead(sq: &mut Squad, nav: &NavGrid, discs: &[(f32, f32, f32)], pad: f32) {
    let at = (sq.x, sq.z);
    while sq.waypoints.len() >= 2 {
        let (next, after) = (sq.waypoints[0], sq.waypoints[1]);
        let spare = LOOK_AHEAD_M - dist_sq(at.0, at.1, next.0, next.1).sqrt();
        if spare <= 0.05 {
            break;
        }
        let leg = dist_sq(next.0, next.1, after.0, after.1).sqrt();
        // As far round the corner as the ground allows: a tight one is cut a little less.
        let cut = [1.0f32, 0.6, 0.3].into_iter().find_map(|share| {
            let ahead = spare * share;
            let whole = ahead >= leg - 0.05;
            let aim = if whole {
                after
            } else {
                let t = ahead / leg;
                (
                    next.0 + (after.0 - next.0) * t,
                    next.1 + (after.1 - next.1) * t,
                )
            };
            // From there on it walks the leg the route planned.
            line_open(nav, discs, pad, at, aim).then_some((whole, aim))
        });
        let Some((whole, aim)) = cut else {
            break;
        };
        if whole {
            sq.waypoints.remove(0);
        } else {
            sq.waypoints[0] = aim;
        }
        sq.target_pos = sq.waypoints.first().copied();
        if !whole {
            // The travel guard measures progress to this waypoint: it moved, the squad did
            // not fall back. Without this a steady walk round a corner reads as a stall.
            if sq.nav_progress.goal.is_some() {
                let was = dist_sq(at.0, at.1, next.0, next.1).sqrt();
                let now = dist_sq(at.0, at.1, aim.0, aim.1).sqrt();
                sq.nav_progress.goal = Some(aim);
                sq.nav_progress.best += now - was;
            }
            break;
        }
    }
}

/// BUG-532: with a man this near the flag (m) the squad is well inside the capture circle
/// ([`crate::POINT_CAPTURE_RADIUS_M`] 10 m).
const ON_THE_FLAG_M: f32 = 8.5;

/// BUG-532: whether one of the places `seats` (offsets from `from`) is in the capture circle
/// of the flag at `flag`.
pub(crate) fn on_the_flag(flag: (f32, f32), seats: &[(f32, f32)], from: (f32, f32)) -> bool {
    seats.iter().any(|s| {
        dist_sq(from.0 + s.0, from.1 + s.1, flag.0, flag.1) <= ON_THE_FLAG_M * ON_THE_FLAG_M
    })
}

impl SimWorld {
    /// Milestone 85 (BUG-532): the places of `men` in open order round `(x, z)`.
    ///
    /// A squad sent to take a flag was seated along whatever cover its spot had near it, even
    /// a wall on the far side: its middle stood 4.5 m from the flag, its men 11 to 12.6 m, all
    /// of them outside the 10 m circle. The capture never began, nor did the order ever end.
    /// Where the cover leaves nobody in the circle the squad now stands in the open.
    pub(crate) fn m85_open_order(
        &self,
        (x, z): (f32, f32),
        yaw: f32,
        men: usize,
    ) -> Vec<(f32, f32)> {
        let discs = self.structure_footprints();
        crate::formation::open_skirmish_world(men, yaw)
            .into_iter()
            .map(|(ox, oz)| self.clamp_to_reachable((x, z), (x + ox, z + oz), &discs))
            .collect()
    }

    /// Solve the formation squad `id` takes at `(x, z)` while it is still on its way there,
    /// so its men walk straight into it; `flag` is the one it is to take there, if any.
    pub(crate) fn m80_form_up_at(&mut self, id: SquadId, x: f32, z: f32, flag: Option<(f32, f32)>) {
        let Some((from, yaw, men, crew)) = self
            .squads
            .get(&id)
            .filter(|s| !s.role.is_vehicle() && s.models > 0)
            .map(|s| {
                let crew = s.role.is_team_weapon();
                ((s.x, s.z), s.facing_yaw, s.max_models as usize, crew)
            })
        else {
            return;
        };
        let (dx, dz) = (x - from.0, z - from.1);
        let yaw = if dx * dx + dz * dz > 0.1 {
            dx.patan2(dz)
        } else {
            yaw
        };
        let mut seats: Vec<(f32, f32)> = self
            .preview_formation(x, z, yaw, false, men)
            .into_iter()
            .map(|s| (s.x, s.z))
            .collect();
        if flag.is_some_and(|f| !on_the_flag(f, &seats, (0.0, 0.0))) {
            seats = self.m85_open_order((x, z), yaw, men);
        }
        if crew {
            seats = self.m85_crew_seats((x, z), yaw, seats);
        }
        let goal = seats.into_iter().map(|s| (s.0 - x, s.1 - z)).collect();
        if let Some(sq) = self.squads.get_mut(&id) {
            sq.march.formed_for = Some((x, z));
            set_formation_goal_nearest(sq, goal);
        }
    }

    /// Whether a Capture order to `(x, z)` for `point` changes nothing: the squad is already
    /// walking there to take it, or stands on its spot taking it.
    pub(crate) fn m80_capture_under_way(
        &self,
        id: SquadId,
        point: crate::PointId,
        x: f32,
        z: f32,
    ) -> bool {
        self.squads.get(&id).is_some_and(|s| {
            let at = s.waypoints.last().copied().unwrap_or((s.x, s.z));
            s.capturing_point == Some(point)
                && s.order == OrderKind::None
                && s.waypoints.is_empty() == s.target_pos.is_none()
                && dist_sq(at.0, at.1, x, z) <= ORDERED_GOAL_M * ORDERED_GOAL_M
        })
    }

    /// What cover the men of a formation have: the sum over the slots, the best one, and
    /// whether somebody's slot is on closed ground.
    fn seat_quality(
        &self,
        (x, z): (f32, f32),
        seats: &[(f32, f32)],
        yaw: f32,
    ) -> (u32, CoverLevel, bool) {
        let nearby = self.cover_neighbors(x, z);
        let (fx, fz) = (yaw.psin() * 1.2, yaw.pcos() * 1.2);
        let (mut sum, mut best, mut blocked) = (0u32, CoverLevel::Open, false);
        for &(px, pz) in seats {
            blocked |= self.nav.is_blocked_world_for(px, pz, NavAgent::Infantry);
            let mut level = cover_max(
                self.slot_cover_level_ext(px, pz, &nearby, false),
                self.slot_cover_level(px + fx, pz + fz, &nearby),
            );
            for o in &nearby.objects {
                let (dx, dz) = (px - o.x, pz - o.z);
                let along = dx * o.tangent_x + dz * o.tangent_z;
                let side = dx * o.normal_x + dz * o.normal_z;
                if along.abs() <= o.half_len + 0.3 && side.abs() <= o.half_depth + HUG_M {
                    level = cover_max(level, cover_from_u8(o.level));
                }
            }
            if self.slot_blocked(px + fx, pz + fz) {
                level = CoverLevel::Heavy;
            }
            sum += u32::from(cover_rank(level));
            best = cover_max(best, level);
        }
        (sum, best, blocked)
    }

    /// Whether squad `id`, standing at `(x, z)`, keeps the seats it has rather than take
    /// `fresh` (world positions, `fresh_best` their best cover): they are its own, nobody
    /// stands on closed ground and the new ones are no better cover. Returns those seats.
    pub(crate) fn m80_keep_seats(
        &self,
        id: SquadId,
        (x, z): (f32, f32),
        yaw: f32,
        fresh: &[(f32, f32)],
        fresh_best: CoverLevel,
    ) -> Option<Vec<(f32, f32)>> {
        let sq = self.squads.get(&id)?;
        if self.m68_tank_trap_threat_yaw(sq).is_some() {
            // BUG-253: behind a tank trap the enemy's side decides, not the cover level.
            return None;
        }
        let n = fresh.len();
        let held: Vec<(f32, f32)> = match self.m79.seats.get(&id) {
            // Milestone 85 (BUG-487): a gun that is turned round has its crew in front of
            // the muzzle. They go round with it.
            Some(a)
                if crate::is_crewed_weapon(sq.role)
                    && crate::wrap_angle(a.yaw - yaw).abs() > crate::movement::infantry_gait::CREW_TURN_RAD =>
            {
                return None;
            }
            Some(a) => {
                let near = crate::cover::cover_seats::SEAT_HYSTERESIS_M;
                (a.goals.len() >= n && dist_sq(a.x, a.z, x, z) <= near * near)
                    .then(|| a.goals.clone())?
            }
            // Just arrived: the formation its order solved for this very spot.
            None => {
                let ordered = sq
                    .march
                    .formed_for
                    .is_some_and(|g| dist_sq(g.0, g.1, x, z) <= ORDERED_GOAL_M * ORDERED_GOAL_M);
                (ordered && sq.slot_goal_offsets.len() >= n).then(|| {
                    sq.slot_goal_offsets
                        .iter()
                        .map(|o| (x + o.0, z + o.1))
                        .collect()
                })?
            }
        };
        let held = held[..n].to_vec();
        let (sum, best, blocked) = self.seat_quality((x, z), &held, yaw);
        if blocked || cover_rank(best) < cover_rank(fresh_best) {
            return None;
        }
        let (fresh_sum, _, _) = self.seat_quality((x, z), fresh, yaw);
        (sum + RESEAT_GAIN > fresh_sum).then_some(held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_crosses_the_squad_to_reach_his_slot() {
        let men = [(0.0, 0.0), (2.0, 0.0), (4.0, 0.0), (6.0, 0.0)];
        // The same line, named from the other end.
        let mut goals = vec![(6.1, 1.0), (4.1, 1.0), (2.1, 1.0), (0.1, 1.0)];
        assign_slots(&men, &mut goals, 4);
        assert_eq!(goals, vec![(0.1, 1.0), (2.1, 1.0), (4.1, 1.0), (6.1, 1.0)]);
        // Asking again changes nothing, and a near tie does not swap.
        let again = goals.clone();
        assign_slots(&men, &mut goals, 4);
        assert_eq!(goals, again);
        let mut tie = vec![(1.005, 0.0), (0.995, 0.0)];
        assign_slots(&[(0.0, 0.0), (2.0, 0.0)], &mut tie, 2);
        assert_eq!(tie, vec![(1.005, 0.0), (0.995, 0.0)]);
    }

    #[test]
    fn only_the_living_men_trade_slots() {
        let mut goals = vec![(5.0, 0.0), (0.0, 0.0), (9.0, 9.0)];
        assign_slots(&[(0.0, 0.0), (5.0, 0.0), (9.0, 9.0)], &mut goals, 2);
        assert_eq!(goals, vec![(0.0, 0.0), (5.0, 0.0), (9.0, 9.0)]);
    }
}
