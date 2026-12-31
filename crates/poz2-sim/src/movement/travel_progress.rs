//! Milestone 29: fixes the `poz2 soak-test` harness caught.
//!
//! **Travel progress guard.** A squad whose step is refused (the last metres of its goal sit
//! inside a house footprint or a builder disc, or another squad already stands on the spot)
//! used to re-accelerate every tick and stay "moving" forever: full `cur_speed`, frozen
//! position, an order that never finished, so the AI never saw it idle again. The guard
//! measures progress toward the squad's final goal while it travels and
//!
//! 1. stops a squad that has stalled for [`NEAR_STALL_TICKS`] within [`NEAR_GOAL_M`] of its
//!    goal right where it stands (it has arrived as far as the ground allows),
//! 2. re-plans the route from where it stands after [`REPLAN_STALL_TICKS`] without progress,
//! 3. drops a move that has made no progress for [`GIVE_UP_STALL_TICKS`] (never a retreat:
//!    [`crate::RETREAT_STUCK_SECS`] owns those).
//!
//! **Displacement watchdog (Milestone 34).** The progress guard above measures progress
//! toward the leg being driven and starts afresh whenever that leg target shifts by more than
//! [`GOAL_SHIFT_M`]. The 20-minute City 17 soak caught two ways round it: a half-track wedged
//! against a house 1 m short of its leg target, whose route [`crate::SimWorld`] rewrote every
//! few ticks (the A* re-path and the footprint detour pass each moved the first waypoint about
//! 2.1 m, so every rewrite read as a new goal), ran at 6.8 m/s in place forever; and Pioneers
//! shoved sideways each tick that crept 0.25 m closer every few seconds, which counted as
//! progress. The watchdog ignores goals altogether: a squad driving at more than
//! [`WATCH_MIN_SPEED_MPS`] that has not left a [`WATCH_MOVE_M`] circle
//!
//! 1. stops after [`NEAR_STALL_TICKS`] when its final goal is near (it is there, as far as
//!    the ground allows),
//! 2. re-plans from where it stands at [`WATCH_REPLAN_TICKS`] and twice that,
//! 3. halts at [`WATCH_GIVE_UP_TICKS`] (5 s, inside the soak test's 6 s stuck window) and drops
//!    a work-at-target chase ([`drops_unreachable_order`]): a `RepairVehicle` whose hull cannot
//!    be reached ends instead of re-planning into the same wall every tick.
//!
//! A vehicle the watchdog sees spinning in place ([`Squad::wheels_spinning`]) is no longer a
//! moving vehicle to the infantry round it: no lane sidestep, no dodge, no crush.
//!
//! **Wide watchdog and foot-aware re-plans (Milestone 45b, BUG-014).** The M45 soak caught
//! retreats stuck for the rest of the match. Houses keep squads on foot out with the
//! Milestone 35 foot discs, which the nav grid's A* does not know: it routed a Nordwind
//! retreat through a 2 m gap two overlapping padded discs close, and a Red Ball Express one
//! round a house whose detour corner sat in a hedgerow. The squads bounced about 2 m in
//! place, each bounce re-centring the 1 m watchdog circle, and retreats are never given up.
//! Now every re-plan of a squad on foot runs on a [`Replanner`] grid with the foot discs
//! stamped blocked, and [`watch_wide`] counts ticks at speed inside a [`WIDE_WATCH_M`]
//! circle: it re-plans after [`WIDE_REPLAN_TICKS`] (a retreat again every
//! [`WIDE_REPLAN_TICKS`]) and drops a move after [`WIDE_GIVE_UP_TICKS`].
//!
//! **Trail watchdog (Milestone 71, BUG-305).** Both circles start afresh when a squad steps
//! over their edge, so one that steps to and fro across it was never counted for long
//! enough. [`watch_trail`] keeps the last 5.5 s of positions and stops a squad that is where
//! it began and has been nowhere else; a retreat is squeezed past the obstacle instead.
//!
//! **Reachable base buildings.** `BuildStructure` checked spacing and map bounds only, so on
//! hedgerow maps (Red Ball Express) the AI put a Support Depot in a field its own infantry
//! could not walk into: the engineers ran against the hedge for the rest of the match and
//! the army never teched. A base building now needs [`SITE_REACH_MIN`] of
//! [`SITE_REACH_SAMPLES`] points round its rim that the owner's infantry can walk to from
//! the HQ (and tracked vehicles too, for the vehicle buildings, whose tanks must drive out).

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};

use crate::pathing::{NavAgent, NavGrid};
use crate::{
    BuildingKind, OrderKind, PlayerId, Squad, building_obstacle_radius, dist_sq, wrap_angle,
};

/// Progress (m) toward the goal that counts as getting somewhere.
pub const PROGRESS_STEP_M: f32 = 0.25;
/// Milestone 62 (BUG-191): a reached waypoint counts as progress when the squad stands at
/// least this far (m) from where the last one counted: most of a nav cell.
pub const WAYPOINT_CREDIT_M: f32 = 1.5;
/// A goal that moves further than this (m) is a new goal (new order, chase re-plan).
pub const GOAL_SHIFT_M: f32 = 2.0;
/// Infantry this close to its goal (m) that stops progressing has arrived: two nav cells,
/// so a goal point just inside a wall or wood still counts as reached.
pub const NEAR_GOAL_M: f32 = 4.0;
/// Vehicles this close to their goal (m) that stop progressing have arrived.
pub const NEAR_GOAL_VEHICLE_M: f32 = 4.5;
/// 2 s without progress near the goal: stop there.
pub const NEAR_STALL_TICKS: u16 = 16;
/// 3 s without progress: plan a fresh route from here (again at twice that).
pub const REPLAN_STALL_TICKS: u16 = 24;
/// 10 s without progress: drop the move.
pub const GIVE_UP_STALL_TICKS: u16 = 80;

/// Net displacement (m) that counts as moving for the watchdog.
pub const WATCH_MOVE_M: f32 = 1.0;
/// Driving speed (m/s) above which the watchdog counts a still squad as stalled (the soak
/// test's stuck speed; a pinned crawl is slower and never counts).
pub const WATCH_MIN_SPEED_MPS: f32 = 0.35;
/// 2 s driving without leaving the circle: plan a fresh route (again at twice that).
pub const WATCH_REPLAN_TICKS: u16 = 16;
/// 5 s driving without leaving the circle: halt and drop the move.
pub const WATCH_GIVE_UP_TICKS: u16 = 40;
/// A vehicle this long still at speed is spinning in place, not a moving vehicle.
pub const SPINNING_TICKS: u16 = 12;

/// Milestone 45b: a squad that drives at speed without leaving a circle this wide (m) is
/// trapped. The [`WATCH_MOVE_M`] watchdog circle misses a squad that bounces about 2 m
/// between a detour corner and the rim it is pushed back onto, or a tank shoved to and fro
/// in a hedgerow pocket by its neighbour: each bounce re-centres the small circle.
pub const WIDE_WATCH_M: f32 = 2.5;
/// 3 s trapped: re-plan round every house (a retreat again every 3 s while trapped).
pub const WIDE_REPLAN_TICKS: u16 = 24;
/// 5 s trapped (inside the soak test's 6 s stuck window): halt and drop the move. Never a
/// retreat: [`crate::RETREAT_STUCK_SECS`] owns those.
pub const WIDE_GIVE_UP_TICKS: u16 = 40;
/// Extra margin (m) stamped round each foot disc's padded rim on the foot-aware re-plan
/// grid, so a string-pulled leg between open cells stays clear of the rim the per-tick
/// detour pass ([`crate::SimWorld`] `route_squads_around_structures`) tests against.
pub const FOOT_REPLAN_MARGIN_M: f32 = 1.0;

/// Milestone 71 (BUG-305): positions [`watch_trail`] keeps, one every half second, so a full
/// trail covers 5.5 s: inside the soak test's 6 s stuck window.
pub const TRAIL_SAMPLES: usize = 12;
/// Ticks between two samples for a squad at walking pace or faster.
pub const TRAIL_STEP_TICKS: f32 = 4.0;
/// Pace (m/s) below which the samples lie further apart, so the trail is always as long as
/// the squad needs for 5 m (a crawl under fire is travel, not a stall).
pub const TRAIL_PACE_MPS: f32 = 1.0;
/// A squad whose full trail ends this near (m) where it began ...
pub const TRAIL_NET_M: f32 = 1.6;
/// ... and never went further than this (m) from there is getting nowhere.
pub const TRAIL_ROAM_M: f32 = 3.0;
/// Two three-point turns begun this near each other (m) are one spot a car cannot get out of.
pub const TURN_AGAIN_M: f32 = 6.0;
/// A final goal that moves further than this (m) starts a new trail: it is another order.
pub const TRAIL_NEW_GOAL_M: f32 = 8.0;

/// A vehicle that has not been this far (m) from one spot ...
pub const DWELL_M: f32 = 4.0;
/// ... for 15 s does not get to its goal.
pub const DWELL_TICKS: u16 = 120;

/// Points sampled round a base building's rim for the reach test.
pub const SITE_REACH_SAMPLES: usize = 16;
/// Rim points that must be reachable from the HQ (room for a builder squad to work).
pub const SITE_REACH_MIN: usize = 4;
/// Distance of the rim samples beyond the footprint (m): where builders stand.
pub const SITE_REACH_RIM_M: f32 = 2.5;

/// Milestone 29 per-match state.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct M29State {
    /// Vehicle footprints last stamped as the nav grid's vehicle-clearance overlay.
    pub(crate) vehicle_discs: Vec<(f32, f32, f32)>,
    /// Capture-flag and base structure discs last stamped as the nav grid's foot-clearance
    /// overlay (M62, M71).
    #[serde(default)]
    pub(crate) flag_discs: Vec<(f32, f32, f32)>,
    /// `flag_discs` as a squad's centre keeps clear of them (M85, BUG-495).
    #[serde(default)]
    pub(crate) centre_discs: Vec<(f32, f32, f32)>,
    /// `vehicle_discs` as a hull keeps clear of them (M85, BUG-498).
    #[serde(default)]
    pub(crate) hull_discs: Vec<(f32, f32, f32)>,
}

/// Per-squad travel progress, kept by [`guard_travel_progress`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct NavProgress {
    /// Final goal being measured (`None` while not travelling).
    pub goal: Option<(f32, f32)>,
    /// Closest the squad has come to `goal` (m).
    pub best: f32,
    /// Travelling ticks since the squad last got [`PROGRESS_STEP_M`] closer.
    pub stall_ticks: u16,
    /// Where the watchdog's [`WATCH_MOVE_M`] circle is centred (`None` while not travelling).
    #[serde(default)]
    pub anchor: Option<(f32, f32)>,
    /// Ticks driven above [`WATCH_MIN_SPEED_MPS`] without leaving the anchor circle.
    #[serde(default)]
    pub still_ticks: u16,
    /// Milestone 45b: centre of the wide [`WIDE_WATCH_M`] circle.
    #[serde(default)]
    pub wide_anchor: Option<(f32, f32)>,
    /// Milestone 45b: ticks driven at speed without leaving the wide circle.
    #[serde(default)]
    pub wide_still_ticks: u16,
    /// Milestone 62 (BUG-191): waypoints left on the route when the guard last looked, so
    /// it can tell a waypoint that was reached from a goal that only shifted.
    #[serde(default)]
    pub legs_left: u16,
    /// Milestone 62 (BUG-191): where the squad stood when a reached waypoint last counted
    /// as progress.
    #[serde(default)]
    pub credit_at: Option<(f32, f32)>,
    /// Milestone 71 (BUG-305): where the squad stood at each of the last samples it drove at
    /// speed, oldest first ([`watch_trail`]).
    #[serde(default)]
    pub trail: [(f32, f32); TRAIL_SAMPLES],
    /// How many of `trail` are filled in.
    #[serde(default)]
    pub trail_len: u8,
    /// Share of a sample gone by since the last one (0 to 1).
    #[serde(default)]
    pub trail_phase: f32,
    /// The final goal the trail was walked for.
    #[serde(default)]
    pub trail_goal: Option<(f32, f32)>,
    /// Where a retreat was last squeezed past an obstacle ([`unwedge`]).
    #[serde(default)]
    pub squeezed_at: Option<(f32, f32)>,
    /// Where a car last began a three-point turn, and how often in that place.
    #[serde(default)]
    pub turn: Option<((f32, f32), u8)>,
    /// Milestone 85 (BUG-498): the leg's end a car on a three-point turn swings its nose
    /// round to, and the least angle (rad) it was off it so far.
    #[serde(default)]
    pub swing: Option<((f32, f32), f32)>,
    /// PT-22: the way round (sign) a tracked hull turns on the spot, held while its way lies
    /// almost dead astern ([`crate::vehicles::vehicle_facing::held_pivot`]); 0 while it does
    /// not pivot.
    #[serde(default)]
    pub pivot_sign: f32,
    /// PT-22: the goal it turns on the spot for, and how far (rad) it has turned for it
    /// without driving on.
    #[serde(default)]
    pub spun: Option<((f32, f32), f32)>,
    /// The ground the last move order named ([`route_under_way`]).
    #[serde(default)]
    pub move_goal: Option<(f32, f32)>,
    /// Milestone 85 (BUG-597): the goal a vehicle has made up its mind to drive forward to.
    #[serde(default)]
    pub forward: Option<(f32, f32)>,
    /// Issue #173: a vehicle of its own side holds this one up. To wait for him is no stall.
    #[serde(default)]
    pub queues: bool,
    /// Milestone 85 (BUG-594): where a vehicle on its way has been for some time
    /// ([`watch_dwell`]).
    #[serde(default)]
    pub dwell: Option<Dwell>,
}

/// A vehicle on its way to `goal` has been about `at` for so many `ticks`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Dwell {
    pub at: (f32, f32),
    pub goal: (f32, f32),
    pub ticks: u16,
}

impl NavProgress {
    /// Milestone 71 (BUG-311): a car starts a three-point turn at `at`. `true` when it began
    /// one within [`TURN_AGAIN_M`] of there before on this drive.
    pub(crate) fn turns_again(&mut self, at: (f32, f32)) -> bool {
        match &mut self.turn {
            Some((p, n)) if dist_sq(p.0, p.1, at.0, at.1) <= TURN_AGAIN_M * TURN_AGAIN_M => {
                *n = n.saturating_add(1);
                true
            }
            _ => {
                self.turn = Some((at, 1));
                false
            }
        }
    }

    /// Milestone 85 (BUG-498): whether a car `off` radians from the heading of its leg to
    /// `goal` is nearer to it than it ever was on this leg.
    fn swings_on(&mut self, goal: (f32, f32), off: f32) -> bool {
        let least = match self.swing {
            Some((g, least)) if dist_sq(g.0, g.1, goal.0, goal.1) < 0.01 => least,
            _ => f32::INFINITY,
        };
        let on = off < least - 0.02;
        if on {
            self.swing = Some((goal, off));
        }
        on
    }

    /// Whether the turn under way is a repeated one ([`Self::turns_again`]).
    pub(crate) fn turning_again(&self) -> bool {
        self.turn.is_some_and(|(_, n)| n > 1)
    }
}

/// Milestone 71 (BUG-309): the route of a squad already walking to `goal` on a move order, for
/// the same order given again. Planning it afresh starts from the centre of the cell the
/// squad is crossing, often a step back: an AI that repeated its order every half second
/// kept Sturmpioneers on Langres and a Pak 40 on Nordwind stepping to and fro.
pub(crate) fn route_under_way(sq: &Squad, goal: (f32, f32)) -> Option<Vec<(f32, f32)>> {
    let end = *sq.waypoints.last()?;
    let near = |a: (f32, f32), r: f32| dist_sq(a.0, a.1, goal.0, goal.1) <= r * r;
    let same = sq.nav_progress.move_goal.is_some_and(|g| near(g, 0.3)) && near(end, NEAR_GOAL_M);
    let walking = sq.target_pos.is_some()
        && sq.order == OrderKind::None
        && sq.capturing_point.is_none()
        && !sq.retreating;
    (same && walking).then(|| sq.waypoints.clone())
}

impl Squad {
    /// Whether this squad is driving at speed without getting anywhere (the watchdog has
    /// seen it still for [`SPINNING_TICKS`]). Such a vehicle threatens no infantry.
    pub fn wheels_spinning(&self) -> bool {
        self.nav_progress.still_ticks >= SPINNING_TICKS
    }
}

/// Orders that walk a squad up to a target and re-plan whenever it stands still: when the
/// guard gives up on reaching the target, the order ends rather than looping.
pub fn drops_unreachable_order(order: &OrderKind) -> bool {
    matches!(
        order,
        OrderKind::RepairVehicle(_)
            | OrderKind::RepairBaseModule(_)
            | OrderKind::RecrewWeapon(_)
            | OrderKind::PickupSlotItem(_)
            | OrderKind::ReverseMove { .. }
    )
}

fn give_up(sq: &mut Squad) {
    halt(sq);
    if drops_unreachable_order(&sq.order) {
        sq.order = OrderKind::None;
    }
}

/// Plans the guard's fresh routes. Squads on foot are kept out of every map house by the
/// Milestone 35 foot discs (and out of base structures by their padded discs), but the nav
/// grid's A* knows nothing of the house discs: it routes straight through a 2 m gap between
/// two houses whose padded discs overlap, or round a house corner whose detour point lands
/// in a hedgerow. A re-plan for a squad on foot therefore runs on a copy of the grid with
/// every foot disc stamped blocked (built on first use, once per tick at most).
pub(crate) struct Replanner<'a> {
    nav: &'a NavGrid,
    foot_discs: &'a [(f32, f32, f32)],
    foot_grid: Option<NavGrid>,
    /// Squads [`watch_trail`] caught running on the spot.
    pub(crate) bounced: u32,
}

impl<'a> Replanner<'a> {
    /// Re-plans on the plain nav grid only (no foot discs known).
    #[cfg(test)]
    pub(crate) fn plain(nav: &'a NavGrid) -> Self {
        Self {
            nav,
            foot_discs: &[],
            foot_grid: None,
            bounced: 0,
        }
    }

    /// Re-plans squads on foot round `foot_discs` (`(x, z, radius)`, unpadded).
    pub(crate) fn with_foot_discs(nav: &'a NavGrid, foot_discs: &'a [(f32, f32, f32)]) -> Self {
        Self {
            nav,
            foot_discs,
            foot_grid: None,
            bounced: 0,
        }
    }

    fn foot_grid(&mut self) -> &NavGrid {
        let (nav, discs) = (self.nav, self.foot_discs);
        self.foot_grid
            .get_or_insert_with(|| foot_replan_grid(nav, discs))
    }

    /// Whether `sq` may stand at `at`: open ground and, on foot, outside every foot disc.
    fn open_for(&self, sq: &Squad, at: (f32, f32), foot_aware: bool) -> bool {
        let pad = crate::STRUCTURE_INFANTRY_CLEARANCE;
        !self.nav.is_blocked_world_for(at.0, at.1, sq.nav_agent())
            && (!foot_aware
                || self
                    .foot_discs
                    .iter()
                    .all(|&(x, z, r)| dist_sq(at.0, at.1, x, z) >= (r + pad) * (r + pad)))
    }

    /// A fresh route for `sq` from where it stands to `end` (empty when none).
    pub(crate) fn path(
        &mut self,
        sq: &Squad,
        end: (f32, f32),
        foot_aware: bool,
    ) -> Vec<(f32, f32)> {
        let agent = sq.nav_agent();
        if foot_aware && !sq.role.is_vehicle() && !self.foot_discs.is_empty() {
            let path = self
                .foot_grid()
                .find_path_for(sq.x, sq.z, end.0, end.1, agent);
            if !path.is_empty() {
                return path;
            }
        }
        self.nav.find_path_for(sq.x, sq.z, end.0, end.1, agent)
    }
}

/// `nav` with every foot disc stamped blocked out to its padded rim plus
/// [`FOOT_REPLAN_MARGIN_M`].
pub(crate) fn foot_replan_grid(nav: &NavGrid, foot_discs: &[(f32, f32, f32)]) -> NavGrid {
    let mut grid = nav.clone();
    let pad = crate::STRUCTURE_INFANTRY_CLEARANCE + FOOT_REPLAN_MARGIN_M;
    for &(x, z, r) in foot_discs {
        grid.set_obstacle_disc(x, z, r + pad, true);
    }
    grid
}

fn replan_from_here(
    sq: &mut Squad,
    plan: &mut Replanner<'_>,
    end: (f32, f32),
    foot_aware: bool,
) -> bool {
    // Milestone 71 (BUG-308): sandbags or wire went up all round a standing squad (City 17
    // soak, an Infantry Section in its own cover): no route leads out, so it ran into them
    // until its retreat was cancelled. It climbs over the nearest one.
    if let Some(out) = plan.nav.pocket_exit(sq.x, sq.z, sq.nav_agent()) {
        (sq.x, sq.z) = out;
    }
    let path = plan.path(sq, end, foot_aware);
    if path.is_empty() {
        return false;
    }
    sq.waypoints = path;
    sq.target_pos = sq.waypoints.first().copied();
    true
}

/// Milestone 45b: the wide watchdog. A squad that bounces round one spot (pushed back out
/// of a house's foot disc onto the same rim every tick, chasing a detour corner that sits
/// in a hedgerow, or shoved to and fro by a neighbour) re-plans round every house after
/// [`WIDE_REPLAN_TICKS`]; a move is dropped after [`WIDE_GIVE_UP_TICKS`], a retreat
/// re-plans again every [`WIDE_REPLAN_TICKS`]. Retreats are never given up by the guard,
/// so before this a trapped one ran in place until [`crate::RETREAT_STUCK_SECS`] cancelled
/// it, and the AI ordered it straight back into the same trap.
fn watch_wide(
    sq: &mut Squad,
    plan: &mut Replanner<'_>,
    foot_aware: bool,
    pivot: bool,
) -> Option<GuardAction> {
    let here = (sq.x, sq.z);
    let p = &mut sq.nav_progress;
    match p.wide_anchor {
        Some(a) if dist_sq(a.0, a.1, here.0, here.1) <= WIDE_WATCH_M * WIDE_WATCH_M => {}
        _ => {
            p.wide_anchor = Some(here);
            p.wide_still_ticks = 0;
            return None;
        }
    }
    // A tank swinging its hull round in place, or a squad crawling pinned, is not stalled.
    // A wheeled car's three-point turn is driving, and counts (see [`pivots_in_place`]).
    if pivot || sq.cur_speed <= WATCH_MIN_SPEED_MPS {
        return None;
    }
    p.wide_still_ticks = p.wide_still_ticks.saturating_add(1);
    let still = p.wide_still_ticks;
    // Milestone 62 (BUG-199): a squad crawling under fire is not trapped until it has had
    // time to leave the circle twice over at its pace (see `watch_displacement`).
    if f32::from(still) * sq.cur_speed * crate::SIM_DT < 2.0 * WIDE_WATCH_M {
        return None;
    }
    if still >= WIDE_GIVE_UP_TICKS && !sq.retreating {
        give_up(sq);
        return Some(GuardAction::GaveUp);
    }
    if !still.is_multiple_of(WIDE_REPLAN_TICKS) {
        return None;
    }
    let end = sq.waypoints.last().copied().or(sq.target_pos)?;
    replan_from_here(sq, plan, end, foot_aware);
    Some(GuardAction::Replanned)
}

/// Milestone 85 (BUG-594): the last watchdog of a vehicle. To the others every new point of a
/// fresh route is progress, and one blocked at walking pace or less is no stall: a supply
/// truck was given the same way into the same wall 300 times in a quarter of an hour. One that
/// has not been [`DWELL_M`] from where it was for [`DWELL_TICKS`], on its way to the same goal,
/// stops. A hull that turns on the spot takes the time it needs.
fn watch_dwell(sq: &mut Squad) -> Option<GuardAction> {
    let goal = sq.waypoints.last().copied().or(sq.target_pos)?;
    if !sq.role.is_vehicle() {
        return None;
    }
    let (here, turns) = ((sq.x, sq.z), pivots_in_place(sq));
    let within = |a: (f32, f32), b: (f32, f32), r: f32| dist_sq(a.0, a.1, b.0, b.1) <= r * r;
    match &mut sq.nav_progress.dwell {
        Some(d) if within(d.at, here, DWELL_M) && within(d.goal, goal, GOAL_SHIFT_M) => {
            d.ticks += u16::from(!turns);
            if d.ticks < DWELL_TICKS {
                return None;
            }
            give_up(sq);
            Some(GuardAction::GaveUp)
        }
        dwell => {
            *dwell = Some(Dwell {
                at: here,
                goal,
                ticks: 0,
            });
            None
        }
    }
}

/// Whether `sq` is a tracked hull swinging round on the spot, which is no stall. BUG-246
/// (M66): a wheeled car's three-point turn sets the same flag while it backs and fills at
/// 1.35 m/s, and one boxed in by a wall corner, or circling a goal inside its turning
/// circle, turned for good (Nordwind and City 17 soak, British AEC armoured cars): the
/// watchdogs never counted it. They count it now, so it re-plans and then gives up like
/// any squad; a turn in the open leaves the [`WIDE_WATCH_M`] circle before that.
fn pivots_in_place(sq: &Squad) -> bool {
    sq.hull_pivoting && !sq.uses_wheeled_drive()
}

/// The goal-free half of the guard: counts ticks driven at speed inside one small circle.
fn watch_displacement(
    sq: &mut Squad,
    plan: &mut Replanner<'_>,
    foot_aware: bool,
    pivot: bool,
) -> Option<GuardAction> {
    let here = (sq.x, sq.z);
    let p = &mut sq.nav_progress;
    match p.anchor {
        Some(a) if dist_sq(a.0, a.1, here.0, here.1) <= WATCH_MOVE_M * WATCH_MOVE_M => {}
        _ => {
            p.anchor = Some(here);
            p.still_ticks = 0;
            return None;
        }
    }
    // A tank swinging its hull round in place, or a squad crawling pinned, is not stalled.
    // A wheeled car's three-point turn is driving, and counts (see [`pivots_in_place`]).
    if pivot || sq.cur_speed <= WATCH_MIN_SPEED_MPS {
        return None;
    }
    p.still_ticks = p.still_ticks.saturating_add(1);
    let still = p.still_ticks;
    // Milestone 62 (BUG-199): the circle is [`WATCH_MOVE_M`] wide whatever the squad's pace.
    // A squad crawling at 0.6 m/s (enemy barbed wire used to slow one down so) needs most of
    // the 2 s limit just to cross it, so the crawl read as a stall, and the fresh route
    // (planned without the sandbag walls the squad was walking round) sent a Panzerfüsilier
    // squad on Nordwind back and forth between two routes. It counts as stalled once it has
    // had time to walk out of the circle twice over at the pace it is making.
    if f32::from(still) * sq.cur_speed * crate::SIM_DT < 2.0 * WATCH_MOVE_M {
        return None;
    }
    let end = sq.waypoints.last().copied().or(sq.target_pos)?;
    let near = if sq.role.is_vehicle() {
        NEAR_GOAL_VEHICLE_M
    } else {
        NEAR_GOAL_M
    };
    if still >= NEAR_STALL_TICKS && dist_sq(sq.x, sq.z, end.0, end.1) <= near * near {
        halt(sq);
        return Some(GuardAction::ArrivedNear);
    }
    if still >= WATCH_GIVE_UP_TICKS && !sq.retreating {
        give_up(sq);
        return Some(GuardAction::GaveUp);
    }
    if still == WATCH_REPLAN_TICKS || still == WATCH_REPLAN_TICKS * 2 {
        replan_from_here(sq, plan, end, foot_aware);
        return Some(GuardAction::Replanned);
    }
    None
}

/// Milestone 71 (BUG-305): the trail watchdog. Both circles above are centred on a place the
/// squad happened to stand, and start afresh when it steps over their edge. A squad that
/// steps back to a cell centre and forward into the same corner, over and over, crosses an
/// edge now and then and was never counted for long enough. This one keeps the squad's last
/// 5 s of positions and asks what the soak test asks: is it where it was, and has it been
/// anywhere else since? Such a squad is stopped, like any other that cannot get on, and a
/// retreat is set on open ground along its route ([`unwedge`]).
fn watch_trail(
    sq: &mut Squad,
    plan: &mut Replanner<'_>,
    foot_aware: bool,
    pivot: bool,
) -> Option<GuardAction> {
    if pivot || sq.cur_speed <= WATCH_MIN_SPEED_MPS {
        return None;
    }
    let here = (sq.x, sq.z);
    let end = sq.waypoints.last().copied().or(sq.target_pos)?;
    let p = &mut sq.nav_progress;
    if p.trail_goal
        .is_none_or(|g| dist_sq(g.0, g.1, end.0, end.1) > TRAIL_NEW_GOAL_M * TRAIL_NEW_GOAL_M)
    {
        p.trail_goal = Some(end);
        p.trail = [here; TRAIL_SAMPLES];
        p.trail_len = 1;
        p.trail_phase = 0.0;
        return None;
    }
    p.trail_phase += (sq.cur_speed / TRAIL_PACE_MPS).min(1.0) / TRAIL_STEP_TICKS;
    if p.trail_phase < 0.999 {
        return None;
    }
    p.trail_phase = 0.0;
    let len = usize::from(p.trail_len);
    if len < TRAIL_SAMPLES {
        p.trail[len] = here;
        p.trail_len += 1;
    } else {
        p.trail.rotate_left(1);
        p.trail[TRAIL_SAMPLES - 1] = here;
    }
    if usize::from(p.trail_len) < TRAIL_SAMPLES {
        return None;
    }
    let from = p.trail[0];
    let within = |q: (f32, f32), r: f32| dist_sq(from.0, from.1, q.0, q.1) < r * r;
    if !within(here, TRAIL_NET_M) || !p.trail.iter().all(|&q| within(q, TRAIL_ROAM_M)) {
        return None;
    }
    p.trail_goal = None;
    plan.bounced += 1;
    let near = if sq.role.is_vehicle() {
        NEAR_GOAL_VEHICLE_M
    } else {
        NEAR_GOAL_M
    };
    if dist_sq(here.0, here.1, end.0, end.1) <= near * near {
        halt(sq);
        return Some(GuardAction::ArrivedNear);
    }
    if sq.retreating {
        unwedge(sq, plan, end, foot_aware);
        return Some(GuardAction::Replanned);
    }
    give_up(sq);
    Some(GuardAction::GaveUp)
}

/// How far (m) [`unwedge`] may set a retreating squad's centre from where it stands.
pub const UNWEDGE_M: f32 = 3.0;

/// Milestone 71 (BUG-305): a retreat that has run on the spot for 5 s squeezes past what holds
/// it. Its centre goes to the first open point of a fresh route home, at most [`UNWEDGE_M`]
/// off and never through a wall piece; the men run after it as they always do. Once per
/// place: a retreat that comes back to the same trap is left to [`crate::RETREAT_STUCK_SECS`].
fn unwedge(sq: &mut Squad, plan: &mut Replanner<'_>, end: (f32, f32), foot_aware: bool) {
    if !replan_from_here(sq, plan, end, foot_aware) {
        return;
    }
    let here = (sq.x, sq.z);
    let again = |p: (f32, f32)| dist_sq(p.0, p.1, here.0, here.1) <= WIDE_WATCH_M * WIDE_WATCH_M;
    if sq.nav_progress.squeezed_at.is_some_and(again) {
        return;
    }
    sq.nav_progress.squeezed_at = Some(here);
    let agent = sq.nav_agent();
    let Some(&(wx, wz)) = sq.waypoints.first() else {
        return;
    };
    let d = dist_sq(sq.x, sq.z, wx, wz).sqrt();
    let k = if d > UNWEDGE_M { UNWEDGE_M / d } else { 1.0 };
    let to = (sq.x + (wx - sq.x) * k, sq.z + (wz - sq.z) * k);
    let vaulting = agent == NavAgent::InfantryVaulting;
    let through = plan
        .nav
        .foot_wall_crossed_pad((sq.x, sq.z), to, vaulting, 0.05);
    if plan.open_for(sq, to, foot_aware) && !through {
        (sq.x, sq.z) = to;
    }
}

/// What the guard did this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardAction {
    None,
    ArrivedNear,
    Replanned,
    GaveUp,
}

fn halt(sq: &mut Squad) {
    sq.waypoints.clear();
    sq.target_pos = None;
    sq.cur_speed = 0.0;
    sq.hull_pivoting = false;
    sq.nav_progress = NavProgress::default();
    if sq.retreating {
        // Home as far as the ground allows: same end as `arrive_squad`.
        sq.retreating = false;
        sq.suppression = 0.0;
        sq.suppression_status = crate::SuppressionStatus::Normal;
    }
}

/// Call once per tick for a squad that just tried to travel ([`crate::SimWorld::step`]),
/// re-planning on the plain nav grid.
#[cfg(test)]
pub(crate) fn guard_travel_progress(sq: &mut Squad, nav: &NavGrid) -> GuardAction {
    guard_travel_progress_with(sq, &mut Replanner::plain(nav), true)
}

#[cfg(test)]
thread_local! {
    static ACTS: std::cell::Cell<[u32; 3]> = const { std::cell::Cell::new([0; 3]) };
}

/// How often the guard planned anew, gave up and called it arrived on this thread
/// ([`super::path_bench`]).
#[cfg(test)]
pub(crate) fn acts() -> [u32; 3] {
    ACTS.with(std::cell::Cell::get)
}

/// [`guard_travel_progress`] with a [`Replanner`] that knows the foot discs. `foot_aware`
/// is false for a squad walking in to garrison a house (its house stays open to it).
pub(crate) fn guard_travel_progress_with(
    sq: &mut Squad,
    plan: &mut Replanner<'_>,
    foot_aware: bool,
) -> GuardAction {
    let act = guard_progress(sq, plan, foot_aware);
    #[cfg(test)]
    ACTS.with(|n| {
        let mut a = n.get();
        match act {
            GuardAction::None => {}
            GuardAction::Replanned => a[0] += 1,
            GuardAction::GaveUp => a[1] += 1,
            GuardAction::ArrivedNear => a[2] += 1,
        }
        n.set(a);
    });
    act
}

fn guard_progress(sq: &mut Squad, plan: &mut Replanner<'_>, foot_aware: bool) -> GuardAction {
    // Progress is measured toward the leg being driven (the current waypoint): a route's
    // first leg can run away from the final goal (round a wall, an L-shaped road), and
    // that is travel, not a stall. Reaching a waypoint moves the leg target, which counts
    // as progress.
    let Some(goal) = sq.target_pos.or(sq.waypoints.first().copied()) else {
        sq.nav_progress = NavProgress::default();
        return GuardAction::None;
    };
    // Milestone 85 (BUG-498): a car that swings its nose round to its route gets on too. On
    // Lienne Forest a scout car turned 130° out of its base, was given another way round
    // just before it was done, turned back 170° and had its order dropped before that. (Its
    // tail, if it drives backwards: BUG-596.)
    let turning = sq.hull_pivoting && {
        let to = (goal.0 - sq.x).patan2(goal.1 - sq.z);
        let tail = if crate::vehicles::vehicle_facing::drives_reversed(sq) {
            std::f32::consts::PI
        } else {
            0.0
        };
        let off = wrap_angle(to - sq.facing_yaw - tail).abs();
        sq.nav_progress.swings_on(goal, off)
    };
    let pivot = pivots_in_place(sq) || turning;
    if let Some(action) = watch_dwell(sq) {
        return action;
    }
    // Issue #173: five seconds in the queue before a narrow lane and a tank forgot its order.
    // How long it waits [`watch_dwell`] sees to. Near its goal it has arrived.
    let end = sq.waypoints.last().copied().unwrap_or(goal);
    let far = dist_sq(sq.x, sq.z, end.0, end.1) > NEAR_GOAL_VEHICLE_M * NEAR_GOAL_VEHICLE_M;
    if sq.nav_progress.queues && far {
        let p = &mut sq.nav_progress;
        (p.still_ticks, p.wide_still_ticks, p.stall_ticks) = (0, 0, 0);
        p.trail_goal = None;
        return GuardAction::None;
    }
    if let Some(action) = watch_trail(sq, plan, foot_aware, pivot) {
        return action;
    }
    if let Some(action) = watch_wide(sq, plan, foot_aware, pivot) {
        return action;
    }
    if let Some(action) = watch_displacement(sq, plan, foot_aware, pivot) {
        return action;
    }
    let last_leg = sq.waypoints.len() <= 1;
    let legs = sq.waypoints.len().min(usize::from(u16::MAX)) as u16;
    let d = dist_sq(sq.x, sq.z, goal.0, goal.1).sqrt();
    let p = &mut sq.nav_progress;
    // Milestone 62 (BUG-191): ticking a waypoint off is progress however near the next
    // one lies. A route along a wall or down an alley is a chain of waypoints one nav cell
    // apart, no further than `GOAL_SHIFT_M`, so each new leg read as the same goal now a
    // cell further away than the squad had already been: a squad walking steadily down
    // an alley "stalled", was re-planned after 3 s and dropped its order after 10 s.
    //
    // It only counts when the squad has also moved on since the last waypoint that counted
    // ([`WAYPOINT_CREDIT_M`]): a squad circling a goal another squad stands on re-plans
    // through the same cell centre again and again, and that is no progress at all.
    let here = (sq.x, sq.z);
    let reached = legs.checked_add(1) == Some(p.legs_left)
        && p.goal
            .is_some_and(|g| dist_sq(g.0, g.1, goal.0, goal.1) > 0.01)
        && p.credit_at.is_none_or(|c| {
            dist_sq(c.0, c.1, here.0, here.1) > WAYPOINT_CREDIT_M * WAYPOINT_CREDIT_M
        });
    let new_goal = reached
        || p.goal
            .is_none_or(|g| dist_sq(g.0, g.1, goal.0, goal.1) > GOAL_SHIFT_M * GOAL_SHIFT_M);
    if new_goal || d < p.best - PROGRESS_STEP_M {
        let credit_at = if reached || p.goal.is_none() {
            Some(here)
        } else {
            p.credit_at
        };
        *p = NavProgress {
            goal: Some(goal),
            best: d,
            stall_ticks: 0,
            legs_left: legs,
            credit_at,
            ..*p
        };
        return GuardAction::None;
    }
    p.goal = Some(goal);
    p.legs_left = legs;
    // A tank swinging its hull round in place is not stalled.
    if sq.hull_pivoting {
        return GuardAction::None;
    }
    p.stall_ticks = p.stall_ticks.saturating_add(1);
    let stall = p.stall_ticks;
    let near = if sq.role.is_vehicle() {
        NEAR_GOAL_VEHICLE_M
    } else {
        NEAR_GOAL_M
    };
    if stall >= NEAR_STALL_TICKS && d <= near && last_leg {
        halt(sq);
        // Milestone 85 (BUG-594): an order to go to a spot is carried out then. A tank told
        // to back to where another one stood set out again every two seconds.
        if matches!(
            sq.order,
            OrderKind::ReverseMove { .. } | OrderKind::AttackMove { .. }
        ) {
            sq.order = OrderKind::None;
        }
        return GuardAction::ArrivedNear;
    }
    if stall >= GIVE_UP_STALL_TICKS && !sq.retreating {
        give_up(sq);
        return GuardAction::GaveUp;
    }
    if stall == REPLAN_STALL_TICKS || stall == REPLAN_STALL_TICKS * 2 + 8 {
        let end = sq.waypoints.last().copied().unwrap_or(goal);
        let path = plan.path(sq, end, foot_aware);
        if !path.is_empty() {
            sq.waypoints = path;
            sq.target_pos = sq.waypoints.first().copied();
            // The new leg must not read as fresh progress, or a squad that re-plans into
            // the same wall every 24 ticks would never reach the give-up limit.
            if let Some(t) = sq.target_pos {
                sq.nav_progress.legs_left = sq.waypoints.len().min(usize::from(u16::MAX)) as u16;
                sq.nav_progress.goal = Some(t);
                sq.nav_progress.best = dist_sq(sq.x, sq.z, t.0, t.1).sqrt();
            }
        }
        return GuardAction::Replanned;
    }
    GuardAction::None
}

impl crate::SimWorld {
    /// Re-stamp the nav grid's vehicle-clearance overlay when a footprint appeared, moved or
    /// went away (a building placed or destroyed, a house collapsed).
    pub(crate) fn refresh_vehicle_clearance(&mut self) {
        let discs = self.vehicle_footprints();
        if discs != self.m29.vehicle_discs || self.m29.hull_discs.len() != discs.len() {
            let hulls = crate::movement::infantry_gait::hull_discs(&discs);
            self.nav
                .set_vehicle_clearance(&hulls, crate::STRUCTURE_VEHICLE_CLEARANCE);
            self.nav.set_hull_room(&self.m85_solid());
            self.m29.vehicle_discs = discs;
            self.m29.hull_discs = hulls;
        }
        // Milestone 62 (BUG-181): the foot planner knows each capture flag's keep-out ring.
        // Milestone 71 (BUG-307): and every base structure's. The mover keeps a squad
        // [`crate::STRUCTURE_INFANTRY_CLEARANCE`] off a headquarters, while the grid only
        // blocks the footprint itself, so the planner sent squads into the gap between a US
        // headquarters and the post 10 m from it, where they stalled before going round.
        let flags: Vec<(f32, f32, f32)> = self.structure_footprints();
        if flags != self.m29.flag_discs || self.m29.centre_discs.len() != flags.len() {
            let centre = crate::movement::infantry_gait::centre_discs(&flags);
            self.nav
                .set_foot_clearance(&centre, crate::STRUCTURE_INFANTRY_CLEARANCE);
            self.nav.set_foot_gaps(&crate::movement::infantry_gait::shut_gaps(&flags));
            self.nav
                .set_foot_pockets(&flags, crate::movement::infantry_gait::SQUEEZE_M);
            self.m29.flag_discs = flags;
            self.m29.centre_discs = centre;
        }
    }

    /// Whether squad `sid` is still walking on from beyond the map edge (a call-in or a
    /// reinforcement wave entering the playable area).
    pub fn squad_walking_on(&self, sid: crate::SquadId) -> bool {
        self.m21.walk_ons.contains_key(&sid)
    }

    /// Friendly strategic points `team` may put a resource cache on right now.
    pub fn cache_spots_for(&self, team: crate::TeamId) -> Vec<(crate::PointId, f32, f32)> {
        self.points
            .iter()
            .enumerate()
            .filter(|(i, p)| {
                p.kind == crate::PointKind::Strategic && self.cache_site(team, p.x, p.z) == Ok(*i)
            })
            .map(|(_, p)| (p.id, p.x, p.z))
            .collect()
    }

    /// Whether `sq` can throw its army's AT snare now (Conscript RPG-43, Grenadier and
    /// Volksgrenadier Panzerfaust): researched, on its retail card, recharged.
    pub fn squad_can_snare(&self, sq: &Squad) -> bool {
        let Some(p) = self.players.get(sq.owner as usize) else {
            return false;
        };
        // Milestone 60 (BUG-175): all five armies; see `m60_snare_unlocked`.
        crate::abilities::at_snares::snare_role(p.faction, sq.role)
            && self.m60_snare_unlocked(sq.owner)
            && sq.models > 0
            && sq.at_grenade_cooldown_ticks == 0
            && !sq.retreating
            && self.m60_kit_carries_snare(sq)
    }

    /// Whether `player`'s builders can walk from the HQ to a `kind` base building at `(x, z)`
    /// (and, for the Motor Pool and Tank Depot, whether tracked vehicles can drive out).
    pub fn base_site_reachable(
        &self,
        player: PlayerId,
        x: f32,
        z: f32,
        kind: BuildingKind,
    ) -> bool {
        let Some(p) = self.players.get(player as usize) else {
            return false;
        };
        let r = building_obstacle_radius(kind) + SITE_REACH_RIM_M;
        let rim: Vec<(f32, f32)> = (0..SITE_REACH_SAMPLES)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / SITE_REACH_SAMPLES as f32;
                (x + a.pcos() * r, z + a.psin() * r)
            })
            .collect();
        let mut agents = vec![NavAgent::Infantry];
        if matches!(kind, BuildingKind::MotorPool | BuildingKind::TankDepot) {
            agents.push(NavAgent::Tracked);
        }
        agents.into_iter().all(|agent| {
            let reach = self.nav.reach_from_for(p.hq_x, p.hq_z, agent);
            rim.iter()
                .filter(|&&(rx, rz)| reach.contains(rx, rz))
                .count()
                >= SITE_REACH_MIN
        })
    }

    /// Whether the navigation grid blocks `(x, z)` for squad `sid`'s kind of agent (houses,
    /// walls, hedgerows, cliffs, base structures). Diagnostics for the soak harness.
    pub fn nav_blocks_squad_at(&self, sid: crate::SquadId, x: f32, z: f32) -> bool {
        self.squads
            .get(&sid)
            .is_some_and(|sq| self.nav.is_blocked_world_for(x, z, sq.nav_agent()))
    }

    /// Why squad `sid` could not stand at `(x, z)`: `(nav cell blocked, footprint discs hit
    /// as (x, z, padded radius))`. Diagnostics for the soak harness's `--trace-squad`.
    pub fn motion_probe(
        &self,
        sid: crate::SquadId,
        x: f32,
        z: f32,
    ) -> (bool, Vec<(f32, f32, f32)>) {
        let Some(sq) = self.squads.get(&sid) else {
            return (false, Vec::new());
        };
        let nav = self.nav.is_blocked_world_for(x, z, sq.nav_agent());
        let (discs, pad) = if sq.role.is_vehicle() {
            (self.m85_hull_discs(), crate::STRUCTURE_VEHICLE_CLEARANCE)
        } else {
            // Squads on foot are also kept out of map houses (Milestone 35 foot discs).
            let pending = self.pending_garrison.get(&sid).copied();
            let foot =
                crate::garrison::house_footprints::foot_discs(&self.m85_centre_discs(), &self.house_foot_discs(), pending);
            (foot, crate::STRUCTURE_INFANTRY_CLEARANCE)
        };
        let hits = discs
            .into_iter()
            .filter(|&(cx, cz, r)| dist_sq(x, z, cx, cz) < (r + pad) * (r + pad))
            .map(|(cx, cz, r)| (cx, cz, r + pad))
            .collect();
        (nav, hits)
    }

    /// The path squad `sid` would plan from where it stands to `(x, z)` (diagnostics).
    pub fn debug_path_for_squad(&self, sid: crate::SquadId, x: f32, z: f32) -> Vec<(f32, f32)> {
        self.squads
            .get(&sid)
            .map(|sq| self.nav.find_path_for(sq.x, sq.z, x, z, sq.nav_agent()))
            .unwrap_or_default()
    }

    /// Whether squad `sid` can walk from where it stands to `(x, z)` (flood fill).
    pub fn nav_squad_reaches(&self, sid: crate::SquadId, x: f32, z: f32) -> bool {
        self.squads.get(&sid).is_some_and(|sq| {
            self.nav
                .reach_from_for(sq.x, sq.z, sq.nav_agent())
                .contains(x, z)
        })
    }
}
