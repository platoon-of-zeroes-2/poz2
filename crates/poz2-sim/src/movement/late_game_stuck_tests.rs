//! Milestone 34: regressions for the late-game stuck squads the 20-minute City 17 soak
//! (`poz2 soak-test --full`, t = 8967..9508) caught.
//!
//! 1. An SdKfz 250/7 wedged against a house 1 m short of its leg target ran at 6.8 m/s in
//!    place for the rest of the match: the A* re-path and the footprint detour pass took
//!    turns rewriting its first waypoint about 2.1 m apart, and every rewrite read as a new
//!    goal to the M29 progress guard, so the guard never fired.
//! 2. Two Pioneer squads chasing a vehicle to repair stood in that half-track's "lane": its
//!    phantom speed shoved them sideways every tick, they crept 0.25 m closer every few
//!    seconds (enough to reset the progress guard), and `RepairVehicle` re-planned the chase
//!    the moment anything stopped them.
use crate::*;
use crate::movement::travel_progress::{
    guard_travel_progress, GuardAction, SPINNING_TICKS, WATCH_GIVE_UP_TICKS,
};

// ---- helpers ------------------------------------------------------------------------

/// The flat test map on a 2 m nav grid (128 x 128 cells over 256 m).
fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 3434,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.hold_fire = true;
}

/// Drive the guard on a squad that cannot move while its route's first waypoint flips
/// between `a` and `b` every 8 ticks (the City 17 re-path / detour tug of war). Returns the
/// tick the guard acted with something other than a re-plan, and what it did.
fn flipping_route(
    sq: &mut Squad,
    nav: &NavGrid,
    a: (f32, f32),
    b: (f32, f32),
    end: (f32, f32),
) -> Option<(u32, GuardAction)> {
    for t in 0..200u32 {
        let first = if (t / 8) % 2 == 0 { a } else { b };
        sq.target_pos?;
        sq.waypoints = vec![first, end];
        sq.target_pos = Some(first);
        sq.cur_speed = 6.8;
        match guard_travel_progress(sq, nav) {
            GuardAction::None | GuardAction::Replanned => {}
            done => return Some((t, done)),
        }
    }
    None
}

// ---- 1. a vehicle running in place against a near, blocked goal -----------------------

#[test]
fn a_halftrack_whose_route_is_rewritten_every_few_ticks_still_settles_beside_its_goal() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let ht = w.spawn_squad(1, SquadRole::Halftrack).unwrap();
    put(&mut w, ht, 0.0, 0.0);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&ht).unwrap();
    assert!(sq.role.is_vehicle());
    // Leg targets 1 m off and 2.4 m apart; the final goal 2.9 m away, behind the house.
    let (a, b, end) = ((0.7, -0.7), (-1.0, -2.0), (1.45, -2.5));
    assert!(
        dist_sq(a.0, a.1, b.0, b.1).sqrt() > crate::movement::travel_progress::GOAL_SHIFT_M,
        "each flip is a 'new goal'"
    );
    sq.waypoints = vec![a, end];
    sq.target_pos = Some(a);
    let acted = flipping_route(sq, nav, a, b, end);
    let Some((t, action)) = acted else {
        panic!("the guard never stopped a half-track running in place at 6.8 m/s");
    };
    assert_eq!(action, GuardAction::ArrivedNear);
    assert!(
        t < 48,
        "settled after {t} ticks, inside the soak's 6 s stuck window"
    );
    assert_eq!(sq.cur_speed, 0.0, "the engine stops");
    assert!(
        sq.target_pos.is_none() && sq.waypoints.is_empty(),
        "and the route is cleared"
    );
}

#[test]
fn a_halftrack_trapped_far_from_its_goal_gives_up_before_the_soak_window() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let ht = w.spawn_squad(1, SquadRole::Halftrack).unwrap();
    put(&mut w, ht, 0.0, 0.0);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&ht).unwrap();
    let (a, b, end) = ((0.7, -0.7), (-1.0, -2.0), (60.0, -40.0));
    sq.waypoints = vec![a, end];
    sq.target_pos = Some(a);
    let (t, action) = flipping_route(sq, nav, a, b, end).expect("the guard acts");
    assert_eq!(action, GuardAction::GaveUp);
    assert!(
        t < WATCH_GIVE_UP_TICKS as u32 + 1 && t < 48,
        "gave up after {t} ticks"
    );
    assert_eq!(sq.cur_speed, 0.0);
    assert!(sq.target_pos.is_none());
}

#[test]
fn a_vehicle_spinning_in_place_clears_no_infantry_lane() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let ht = w.spawn_squad(1, SquadRole::Halftrack).unwrap();
    let inf = w.spawn_squad(1, SquadRole::Pioneer).unwrap();
    put(&mut w, ht, 0.0, 0.0);
    put(&mut w, inf, 0.0, 4.0);
    {
        let sq = w.squads.get_mut(&ht).unwrap();
        assert!(
            !sq.can_crush_infantry(),
            "a light vehicle: they make way, they do not dodge"
        );
        sq.facing_yaw = 0.0; // driving toward +z, straight at the Pioneers
        sq.cur_speed = 6.8;
        sq.target_pos = Some((0.0, 30.0));
        sq.waypoints = vec![(0.0, 30.0)];
    }
    // The farthest any of the Pioneers goes in a tick.
    let step = |w: &mut SimWorld| {
        let was = movement::infantry_gait_tests::men(w, inf);
        w.step_movement();
        let now = movement::infantry_gait_tests::men(w, inf);
        let far = was
            .iter()
            .zip(&now)
            .map(|(a, b)| movement::infantry_gait_tests::gap(*a, *b));
        far.fold(0.0f32, f32::max)
    };
    let mut still = w.clone();
    // Really driving: whoever is in its way steps out of it (M85: each man himself).
    let moved = step(&mut w);
    assert!(
        moved > 0.05,
        "a moving half-track clears its lane ({moved:.3} m)"
    );
    // Spinning in place: nobody moves.
    still.squads.get_mut(&ht).unwrap().nav_progress.still_ticks = SPINNING_TICKS;
    assert!(still.squads[&ht].wheels_spinning());
    let moved = step(&mut still);
    assert!(
        moved < 1e-3,
        "sent {moved:.3} m aside by a hull that stands"
    );
}

// ---- 2. a Pioneer chasing a repair it cannot reach ------------------------------------

#[test]
fn a_pioneer_creeping_on_a_repair_chase_drops_the_order() {
    // Creeping 0.1 m every 8 ticks passes the 0.25 m progress step every ~20 ticks, which
    // kept resetting the M29 guard; the displacement watchdog is not fooled.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = w.spawn_squad(1, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, 0.0, 0.0);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&eng).unwrap();
    sq.order = OrderKind::RepairVehicle(9999);
    sq.waypoints = vec![(-30.0, -30.0)];
    sq.target_pos = Some((-30.0, -30.0));
    let mut gave_up = None;
    for t in 0..200u32 {
        sq.x -= 0.0125;
        sq.z -= 0.0125;
        sq.cur_speed = 3.0;
        if guard_travel_progress(sq, nav) == GuardAction::GaveUp {
            gave_up = Some(t);
            break;
        }
        if sq.target_pos.is_none() {
            break;
        }
    }
    let t = gave_up.expect("the creeping chase is given up");
    assert!(
        t < 48,
        "gave up after {t} ticks, inside the soak's 6 s window"
    );
    assert_eq!(
        sq.order,
        OrderKind::None,
        "the unreachable repair ends instead of re-planning"
    );
    assert_eq!(sq.cur_speed, 0.0);
}

#[test]
fn a_plain_move_keeps_its_order_when_the_guard_gives_up() {
    // Only work-at-target chases end: an attack chase or a retreat keeps its order.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, 0.0);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&id).unwrap();
    sq.order = OrderKind::AttackSquad(4242);
    sq.waypoints = vec![(40.0, 0.0)];
    sq.target_pos = Some((40.0, 0.0));
    let mut acted = GuardAction::None;
    for _ in 0..60 {
        sq.cur_speed = 3.0;
        acted = guard_travel_progress(sq, nav);
        if acted == GuardAction::GaveUp {
            break;
        }
    }
    assert_eq!(acted, GuardAction::GaveUp);
    assert_eq!(sq.order, OrderKind::AttackSquad(4242));
}

#[test]
fn a_repair_of_a_hull_behind_a_sealed_wall_ends_instead_of_looping() {
    // The repair target sits in a walled yard the Pioneers cannot walk into: they go as far
    // as the ground allows, the order ends, and they never run in place.
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, tank, 40.0, 0.0);
    put(&mut w, eng, 0.0, 0.0);
    w.nav.set_obstacle_disc(40.0, 0.0, 14.0, true);
    w.nav.set_obstacle_disc(40.0, 0.0, 9.0, false);
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.current_model_hp = t.hp_per_model * 0.5;
        t.hold_fire = true;
    }
    w.apply_commands(
        0,
        &[SimCommand::RepairVehicle {
            squad_id: eng,
            target_squad_id: tank,
        }],
    );
    assert_eq!(w.squads[&eng].order, OrderKind::RepairVehicle(tank));
    let mut ran_in_place = 0u32;
    let mut worst = 0u32;
    let mut last = (0.0, 0.0);
    let mut ended_at = None;
    for t in 0..(20 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&eng];
        if sq.cur_speed > 0.35 && dist_sq(sq.x, sq.z, last.0, last.1) < 0.01 {
            ran_in_place += 1;
            worst = worst.max(ran_in_place);
        } else {
            ran_in_place = 0;
        }
        last = (sq.x, sq.z);
        if sq.order == OrderKind::None {
            ended_at = Some(t);
            break;
        }
    }
    let sq = &w.squads[&eng];
    assert!(
        ended_at.is_some(),
        "the repair never ended; Pioneers at ({:.1}, {:.1})",
        sq.x,
        sq.z
    );
    assert!(
        sq.x > 15.0,
        "they walked up to the wall first: x {:.1}",
        sq.x
    );
    assert!(worst < 6 * SIM_TICK_HZ, "ran in place for {worst} ticks");
    assert!(
        w.squads[&tank].current_model_hp < w.squads[&tank].hp_per_model * 0.6,
        "no repair through a wall"
    );
}

#[test]
fn a_reachable_repair_still_welds_the_hull_back() {
    // The new give-up rules never cut short a repair the Pioneers can reach.
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, tank, 40.0, 0.0);
    put(&mut w, eng, 0.0, 0.0);
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.current_model_hp = t.hp_per_model * 0.5;
        t.hold_fire = true;
    }
    w.apply_commands(
        0,
        &[SimCommand::RepairVehicle {
            squad_id: eng,
            target_squad_id: tank,
        }],
    );
    for _ in 0..(90 * SIM_TICK_HZ) {
        w.step();
        if w.squads[&tank].current_model_hp >= w.squads[&tank].hp_per_model - 0.1 {
            break;
        }
    }
    let t = &w.squads[&tank];
    assert!(
        t.current_model_hp >= t.hp_per_model - 0.1,
        "repaired to {:.0}/{:.0}",
        t.current_model_hp,
        t.hp_per_model
    );
}
