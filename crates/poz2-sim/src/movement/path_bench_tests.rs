//! Issue #173 gates: columns get through the narrow places of the retail maps, whoever comes
//! the other way; a hull told to back keeps its front where it was; men stay with their squad.
//! The scenarios are those of [`super::path_bench`].
use poz2_map::portable_math::PortableMath;

use super::path_bench::{
    CAR, FOOT, HALFTRACK, HEAVY, MAPS, MEDIUM, Tally, click, clicks, convoy, empty_field, past_parked,
    reverse, turnabout, walk,
};
use crate::movement::infantry_gait_tests::{gap, go, stand, world};
use crate::movement::travel_progress::{GuardAction, Replanner, guard_travel_progress_with};
use crate::pathing::NavAgent;
use crate::*;

/// `run` on an empty `map`, or nothing where the game is not installed.
fn on(map: &str, run: impl Fn(&SimWorld) -> Tally) -> Option<Tally> {
    let lv = combat::veterancy_and_ballistics_tests::live()?;
    let t = run(&empty_field(&lv, map, Faction::Wehrmacht));
    eprintln!("{map}: {}", t.line());
    Some(t)
}

/// Every vehicle came to the end of its way. (One that had arrived may have made room for the
/// next: it stands at most `aside` metres off.)
fn all_there(t: &Tally, least: u32, aside: f32) {
    assert!(t.runs >= least, "only {} drives", t.runs);
    assert_eq!(t.under_way, 0, "still under way: {:#?}", t.failed);
    assert!(t.short <= aside, "{:.1} m short: {:#?}", t.short, t.failed);
}

fn columns(map: &str) {
    for (stem, sides) in [
        (MEDIUM, (4, 0)),
        (MEDIUM, (1, 1)),
        (MEDIUM, (4, 4)),
        (HEAVY, (2, 2)),
        (CAR, (2, 2)),
    ] {
        let Some(t) = on(map, |w| convoy(w, stem, sides, 6)) else {
            return;
        };
        all_there(&t, 4, 10.0);
        assert!(t.longest < 2 * SIM_TICK_HZ, "stood {} ticks", t.longest);
    }
}

#[test]
fn live_columns_pass_the_chokes_of_hamburg() {
    columns(MAPS[1]);
}

#[test]
fn live_columns_pass_the_bridges_of_the_rhine() {
    columns(MAPS[2]);
}

#[test]
fn live_columns_pass_the_lanes_of_langres() {
    columns(MAPS[0]);
}

#[test]
fn live_a_column_passes_a_parked_tank() {
    for map in MAPS {
        let Some(t) = on(map, |w| past_parked(w, MEDIUM, 6)) else {
            return;
        };
        all_there(&t, 4, 10.0);
        assert!(t.overlaps <= 2, "through him for {} ticks", t.overlaps);
    }
}

/// Round every corner of the way, and when it is told so in the middle of a drive.
#[test]
fn live_a_hull_told_to_back_never_turns_round() {
    for map in MAPS {
        for stem in [MEDIUM, HEAVY, CAR] {
            let Some(t) = on(map, |w| reverse(w, stem, 12)) else {
                return;
            };
            all_there(&t, 6, 5.0);
            assert_eq!(t.flips, 0, "{map}, {stem}: {:#?}", t.failed);
            let most = if stem == CAR { 5.0 } else { 0.1 };
            assert!(t.nose_first < most, "{map}, {stem}: {} m nose first", t.nose_first);
        }
        let t = on(map, |w| turnabout(w, MEDIUM, 12)).unwrap();
        all_there(&t, 8, 5.0);
        assert_eq!(t.flips, 0, "{map}: {:#?}", t.failed);
    }
}

/// Round houses and walls, and over what they can hop.
#[test]
fn live_men_stay_with_their_squad() {
    for map in MAPS {
        for vaults in [false, true] {
            let Some(t) = on(map, |w| walk(w, FOOT, vaults, 10)) else {
                return;
            };
            all_there(&t, 5, 5.0);
            assert!(t.farthest < 18.0, "{map}: a man {:.1} m off", t.farthest);
        }
        let t = on(map, |w| click(w, FOOT, 16, (20.0, 150.0))).unwrap();
        all_there(&t, 12, 5.0);
        assert!(t.farthest < 18.0, "{map}: a man {:.1} m off", t.farthest);
        let per_walk = t.lost as f32 / t.runs as f32;
        assert!(per_walk < 10.0, "{map}: {per_walk:.1} man-ticks behind");
    }
}

/// A Tiger goes through what a half-track goes round, each gets there, and no route is longer
/// for a heavier hull.
#[test]
fn live_a_heavy_tank_takes_the_short_way_through_a_wall() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut through = 0;
    for map in MAPS {
        let w = empty_field(&lv, map, Faction::Wehrmacht);
        for (a, b) in clicks(&w, NavAgent::LightTracked, 60, (30.0, 150.0)) {
            let far = |agent| {
                let path = w.nav.find_path_for(a.0, a.1, b.0, b.1, agent);
                let mut at = a;
                let mut sum = 0.0;
                for p in path {
                    assert!(w.nav.leg_clear_for(at, p, agent) || at == a, "{map}: {at:?} to {p:?}");
                    sum += gap(at, p);
                    at = p;
                }
                // (A click into the river ends on the nearest bank.)
                (gap(at, b) < 5.0).then_some(sum)
            };
            let (light, heavy) = (far(NavAgent::LightTracked), far(NavAgent::HeavyTracked));
            let (Some(light), Some(heavy)) = (light, heavy) else { continue };
            assert!(heavy < 1.1 * light + 4.0, "{map}: {heavy:.0} m, light {light:.0} m");
            through += u32::from(heavy < light - 8.0);
        }
        for stem in [HALFTRACK, HEAVY] {
            all_there(&click(&w, stem, 10, (30.0, 150.0)), 6, 5.0);
        }
    }
    assert!(through >= 3, "the Tiger cut {through} ways short");
}

// ---- on a bare field --------------------------------------------------------------------------

fn field() -> SimWorld {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    w
}

/// Two tanks of one side meet on one line: they pass, and neither turns out of the other's way
/// to the same side.
#[test]
fn two_friends_who_meet_head_on_pass_each_other() {
    for aside in [0.0f32, 1.0, -1.0, 2.5] {
        let mut w = field();
        let north = stand(&mut w, 0, SquadRole::LightTank, (0.0, -30.0), 0.0);
        let south = stand(&mut w, 0, SquadRole::LightTank, (aside, 30.0), std::f32::consts::PI);
        go(&mut w, north, 0.0, 30.0, None);
        go(&mut w, south, aside, -30.0, None);
        let mut nearest = f32::MAX;
        for _ in 0..25 * SIM_TICK_HZ {
            w.step();
            let (a, b) = (&w.squads[&north], &w.squads[&south]);
            nearest = nearest.min(gap((a.x, a.z), (b.x, b.z)));
        }
        let (a, b) = (&w.squads[&north], &w.squads[&south]);
        assert!(gap((a.x, a.z), (0.0, 30.0)) < 1.5, "{aside}: at ({}, {})", a.x, a.z);
        assert!(gap((b.x, b.z), (aside, -30.0)) < 1.5, "{aside}: at ({}, {})", b.x, b.z);
        assert!(nearest > 3.4, "{aside}: they passed at {nearest:.1} m");
    }
}

/// A tank held up by the one before it keeps its order; one that nobody holds up does not run
/// on the spot for ever, and nor does one in a queue that never moves.
#[test]
fn a_tank_in_a_queue_keeps_its_order() {
    let halted_after = |queues: bool| {
        let mut w = field();
        let id = stand(&mut w, 0, SquadRole::LightTank, (0.0, -30.0), 0.0);
        go(&mut w, id, 0.0, 30.0, None);
        let nav = w.nav.clone();
        let sq = w.squads.get_mut(&id).unwrap();
        (1..60 * SIM_TICK_HZ).find(|_| {
            // It creeps on the spot.
            sq.cur_speed = 0.8;
            sq.nav_progress.queues = queues;
            guard_travel_progress_with(sq, &mut Replanner::plain(&nav), true) == GuardAction::GaveUp
        })
    };
    let (alone, queued) = (halted_after(false).unwrap(), halted_after(true).unwrap());
    assert!(alone <= 7 * SIM_TICK_HZ, "{alone} ticks");
    assert!(queued >= 14 * SIM_TICK_HZ, "{queued} ticks");
}

/// A tank that rolled past the spot it was to back to stays there. It turned right round to
/// back the last metre, its rear to the enemy.
#[test]
fn a_hull_that_backed_past_its_goal_does_not_turn_round() {
    let mut w = field();
    let id = stand(&mut w, 0, SquadRole::LightTank, (0.0, 0.0), 0.0);
    w.apply_commands(
        0,
        &[SimCommand::ReverseMove {
            squad_id: id,
            x: 4.0,
            z: -24.0,
        }],
    );
    // The last corner lies two metres before the goal, to one side.
    let sq = w.squads.get_mut(&id).unwrap();
    sq.waypoints = vec![(0.0, -22.5), (4.0, -24.0)];
    sq.target_pos = Some((0.0, -22.5));
    for _ in 0..30 * SIM_TICK_HZ {
        w.step();
        let yaw = w.squads[&id].facing_yaw.abs();
        assert!(yaw < 1.6, "turned to {yaw:.2}");
    }
    let sq = &w.squads[&id];
    assert_eq!(sq.order, OrderKind::None);
    assert!(gap((sq.x, sq.z), (4.0, -24.0)) < 5.0, "at ({}, {})", sq.x, sq.z);
}

/// The route round the end of a wall has no more corners than it needs, and none so sharp that
/// a tank stops for it.
#[test]
fn a_hull_goes_round_a_wall_in_gentle_bends() {
    let mut w = field();
    w.nav.set_obstacle_rect(0.0, 0.0, 14.0, 1.0, 0.0, true);
    for agent in [NavAgent::Wheeled, NavAgent::Tracked, NavAgent::HeavyTracked] {
        let from = (0.0, -20.0);
        let path = w.nav.find_path_for(from.0, from.1, 0.0, 20.0, agent);
        let mut line = vec![from];
        line.extend(path);
        assert!(line.len() <= 6, "{agent:?}: {line:?}");
        for k in line.windows(3) {
            let way = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).patan2(b.1 - a.1);
            let bend = wrap_angle(way(k[1], k[2]) - way(k[0], k[1])).abs();
            assert!(bend < 0.96, "{agent:?}: a bend of {bend:.2} at {:?} in {line:?}", k[1]);
        }
    }
}

/// A lane one or two cells wide: its line is straight, not a stair from cell to cell.
#[test]
fn a_narrow_lane_is_driven_straight() {
    let mut w = field();
    for side in [-1.0, 1.0] {
        w.nav.set_obstacle_rect(side * 103.0, 0.0, 100.0, 24.0, 0.0, true);
    }
    for (from, to) in [((-1.0, -34.0), (1.0, 34.0)), ((1.0, -34.0), (-1.0, 34.0))] {
        for agent in [NavAgent::Wheeled, NavAgent::Tracked, NavAgent::Infantry] {
            let path = w.nav.find_path_for(from.0, from.1, to.0, to.1, agent);
            assert!(path.len() <= 4, "{agent:?}: {path:?}");
        }
    }
}

/// A corner beside the hull that it can see past is behind it; one that lies ahead it drives to.
#[test]
fn a_corner_beside_a_hull_is_passed() {
    let corners = |corner: (f32, f32)| {
        let mut w = field();
        let id = stand(&mut w, 0, SquadRole::LightTank, (-12.0, -20.0), 0.0);
        let nav = w.nav.clone();
        let sq = w.squads.get_mut(&id).unwrap();
        sq.waypoints = vec![corner, (-12.0, 20.0)];
        sq.target_pos = Some(corner);
        vehicles::vehicle_drive::sees_past_corner(sq, &nav, &[]);
        assert_eq!(sq.target_pos, sq.waypoints.first().copied());
        sq.waypoints.len()
    };
    assert_eq!(corners((-8.0, -20.0)), 1);
    assert_eq!(corners((-11.0, -10.0)), 2);
}

/// Multi-squad spread goals stay on the clicked side of a wall instead of sending a squad on a detour.
#[test]
fn group_move_spread_never_crosses_a_wall() {
    let mut w = field();
    // Place an impassable wall along x = 2.0 running north-south.
    w.nav.set_obstacle_rect(2.0, 0.0, 1.0, 40.0, 0.0, true);
    let inf = stand(&mut w, 0, SquadRole::LineInfantry, (-10.0, 0.0), 0.0);
    let tank = stand(&mut w, 0, SquadRole::LightTank, (-12.0, -4.0), 0.0);
    let anchor = (-1.5, 0.0);
    // Open-side spread to x = -6.5 stays intact.
    assert_eq!(w.spread_destination_for(inf, anchor, (-6.5, 0.0)), (-6.5, 0.0));
    // Wall-crossing spread to x = +3.5 is pulled back onto the anchor's west side (x < 1.0).
    let snapped_inf = w.spread_destination_for(inf, anchor, (3.5, 0.0));
    assert!(snapped_inf.0 < 1.0, "infantry spread crossed wall: {snapped_inf:?}");
    let snapped_tank = w.spread_destination_for(tank, anchor, (3.5, 0.0));
    assert!(snapped_tank.0 < 1.0, "tank spread crossed wall: {snapped_tank:?}");
}
