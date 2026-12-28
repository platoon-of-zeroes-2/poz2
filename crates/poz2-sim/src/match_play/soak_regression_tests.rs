//! Milestone 29: regressions for the simulation faults the five-army soak harness
//! (`poz2 soak-test`) caught. Each test names the soak finding it pins down.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::movement::travel_progress::{guard_travel_progress, GuardAction};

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
            seed: 2929,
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

/// A closed ring wall (inner radius `r0`, outer `r1`) around `(x, z)`, open inside.
fn ring_wall(w: &mut SimWorld, x: f32, z: f32, r0: f32, r1: f32) {
    w.nav.set_obstacle_disc(x, z, r1, true);
    w.nav.set_obstacle_disc(x, z, r0, false);
}

// ---- seeds ---------------------------------------------------------------------------

#[test]
fn every_seed_rolls_its_own_dice() {
    // Soak `--seed`: every seed below 2^63 started the same xorshift state.
    let states: Vec<u64> = [0u64, 1, 2, 7, 42, 1234, u64::MAX]
        .iter()
        .map(|&s| rng_state_for_seed(s))
        .collect();
    for (i, a) in states.iter().enumerate() {
        assert_ne!(*a, 0, "xorshift never starts at zero");
        for b in &states[i + 1..] {
            assert_ne!(a, b, "distinct seeds, distinct dice");
        }
    }
    assert_eq!(
        rng_state_for_seed(0),
        0x9e37_79b9_7f4a_7c15,
        "seed 0 keeps the old stream"
    );
    assert_ne!(rng_state_for_seed(0x9e37_79b9_7f4a_7c15), 0);
}

// ---- path planning -------------------------------------------------------------------

#[test]
fn a_goal_inside_blocked_ground_ends_on_an_open_cell() {
    // Soak: half-tracks and a ZiS-3 crew ground at full speed against a goal point inside a
    // wood or hedge, forever.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.nav.set_obstacle_disc(20.0, 0.0, 6.0, true);
    for agent in [NavAgent::Infantry, NavAgent::Wheeled, NavAgent::Tracked] {
        let path = w.nav.find_path_for(-20.0, 0.0, 20.0, 0.0, agent);
        let end = *path.last().unwrap();
        assert!(
            !w.nav.is_blocked_world_for(end.0, end.1, agent),
            "{agent:?} ends in the open: {end:?}"
        );
        assert!(
            dist_sq(end.0, end.1, 20.0, 0.0).sqrt() < 9.0,
            "{agent:?} ends beside the goal: {end:?}"
        );
    }
}

#[test]
fn a_walled_off_goal_plans_to_the_nearest_reachable_cell() {
    // Soak: no A* route used to fall back to the straight line, through the wall.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    ring_wall(&mut w, 40.0, 40.0, 8.0, 12.0);
    let agent = NavAgent::Tracked;
    let reach = w.nav.reach_from_for(-40.0, -40.0, agent);
    assert!(!reach.contains(40.0, 40.0), "the pocket is sealed");
    let path = w.nav.find_path_for(-40.0, -40.0, 40.0, 40.0, agent);
    let end = *path.last().unwrap();
    assert!(
        reach.contains(end.0, end.1),
        "the route ends somewhere reachable: {end:?}"
    );
    assert!(
        dist_sq(end.0, end.1, 40.0, 40.0).sqrt() <= 16.5,
        "next to the pocket: {end:?}"
    );
    // A reachable goal is untouched.
    let open = w.nav.find_path_for(-40.0, -40.0, 40.0, -40.0, agent);
    assert_eq!(open.last().copied(), Some((40.0, -40.0)));
}

#[test]
fn a_move_into_a_wood_stops_instead_of_running_in_place() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.nav.set_obstacle_disc(30.0, 0.0, 7.0, true);
    let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    put(&mut w, gun, 0.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: gun,
            x: 30.0,
            z: 0.0,
            facing: None,
        }],
    );
    let mut ran_in_place = 0;
    let mut last = (0.0, 0.0);
    for _ in 0..(25 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&gun];
        if sq.target_pos.is_some()
            && sq.cur_speed > 0.35
            && dist_sq(sq.x, sq.z, last.0, last.1) < 0.01
        {
            ran_in_place += 1;
        }
        last = (sq.x, sq.z);
    }
    let sq = &w.squads[&gun];
    assert!(
        sq.target_pos.is_none(),
        "the move ended at ({:.1}, {:.1})",
        sq.x,
        sq.z
    );
    assert!(!w.nav.is_blocked_world_for(sq.x, sq.z, sq.nav_agent()));
    assert!(sq.x > 15.0, "it got to the wood's edge: x {:.1}", sq.x);
    assert!(
        ran_in_place < 6 * SIM_TICK_HZ,
        "ran in place for {ran_in_place} ticks"
    );
}

// ---- the travel progress guard -------------------------------------------------------

#[test]
fn the_progress_guard_halts_a_squad_grinding_beside_its_goal() {
    // Soak: infantry froze at full speed beside an unreachable goal and the order never
    // finished, so the AI never saw the squad idle again.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, 0.0);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&id).unwrap();
    sq.waypoints = vec![(3.0, 0.0)];
    sq.target_pos = Some((3.0, 0.0));
    sq.cur_speed = sq.speed;
    let mut actions = Vec::new();
    for _ in 0..40 {
        let a = guard_travel_progress(sq, nav);
        actions.push(a);
        if a == GuardAction::ArrivedNear {
            break;
        }
    }
    assert_eq!(
        actions.last(),
        Some(&GuardAction::ArrivedNear),
        "{actions:?}"
    );
    assert!(sq.target_pos.is_none() && sq.waypoints.is_empty() && sq.cur_speed == 0.0);
}

#[test]
fn the_progress_guard_replans_then_gives_up_far_from_the_goal() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, 0.0);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&id).unwrap();
    sq.waypoints = vec![(40.0, 0.0)];
    sq.target_pos = Some((40.0, 0.0));
    let mut replans = 0;
    let mut gave_up_at = None;
    for t in 0..200 {
        match guard_travel_progress(sq, nav) {
            GuardAction::Replanned => replans += 1,
            GuardAction::GaveUp => {
                gave_up_at = Some(t);
                break;
            }
            _ => {}
        }
    }
    assert_eq!(replans, 2, "two fresh routes before giving up");
    assert!(
        gave_up_at.is_some_and(|t| t <= 90),
        "gave up at {gave_up_at:?}"
    );
    assert!(sq.target_pos.is_none());
}

#[test]
fn a_route_leg_that_runs_away_from_the_goal_is_not_a_stall() {
    // Measuring progress against the final goal re-planned (cut the corner of) every
    // L-shaped route; progress is measured against the leg being driven.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, 0.0);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&id).unwrap();
    sq.waypoints = vec![(0.0, 30.0), (10.0, -5.0)];
    sq.target_pos = Some((0.0, 30.0));
    for _ in 0..60 {
        sq.z += 0.4;
        assert_eq!(guard_travel_progress(sq, nav), GuardAction::None);
    }
}

// ---- walk-ons ------------------------------------------------------------------------

#[test]
fn a_walk_on_never_enters_a_walled_off_pocket() {
    // Soak: Guards Rifles walked on at Red Ball's east edge into a free cell walled off from
    // the map, and ran in place there for the rest of the match.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    ring_wall(&mut w, 118.0, 0.0, 3.0, 7.0);
    let id = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
    put(&mut w, id, 118.0, 0.0);
    {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.waypoints = vec![(-40.0, 0.0)];
        sq.target_pos = Some((-40.0, 0.0));
    }
    w.begin_walk_on(id);
    for _ in 0..(30 * SIM_TICK_HZ) {
        if !w.squad_walking_on(id) {
            break;
        }
        w.step();
    }
    assert!(!w.squad_walking_on(id), "the walk-on finished");
    let sq = &w.squads[&id];
    let reach = w.nav.reach_from_for(sq.x, sq.z, sq.nav_agent());
    assert!(
        reach.contains(-40.0, 0.0),
        "entered connected ground at ({:.1}, {:.1})",
        sq.x,
        sq.z
    );
}

// ---- vehicle arrival -----------------------------------------------------------------

#[test]
fn a_vehicle_never_snaps_onto_a_blocked_target() {
    // Soak: a vehicle within its arrival radius snapped up to 2.5 m forward into the
    // nav-blocked cell its target sat in, and could not take a legal step afterwards.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.nav.set_obstacle_disc(10.0, 0.0, 3.0, true);
    let car = w.spawn_squad(0, SquadRole::Halftrack).unwrap();
    put(&mut w, car, -10.0, 0.0);
    {
        // A raw route (as a script or an old save would hand it) into the blocked disc.
        let sq = w.squads.get_mut(&car).unwrap();
        sq.facing_yaw = std::f32::consts::FRAC_PI_2;
        sq.waypoints = vec![(9.0, 0.0)];
        sq.target_pos = Some((9.0, 0.0));
    }
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&car];
        assert!(
            !w.nav.is_blocked_world_for(sq.x, sq.z, sq.nav_agent()),
            "in a blocked cell at ({:.1}, {:.1})",
            sq.x,
            sq.z
        );
    }
    assert!(w.squads[&car].target_pos.is_none(), "the drive ended");
}

// ---- base building -------------------------------------------------------------------

#[test]
fn a_base_site_sealed_off_from_the_hq_is_refused() {
    // Soak: the OKW Support Depot on Red Ball went into a hedgerow-sealed field; the
    // Sturmpioneers ran in place beside it and the army never teched.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    ring_wall(&mut w, -60.0, 40.0, 11.0, 15.0);
    assert!(!w.base_site_reachable(0, -60.0, 40.0, BuildingKind::Barracks));
    let before = w.buildings.len();
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: -60.0,
            z: 40.0,
        }],
    );
    assert_eq!(w.buildings.len(), before, "no site inside the sealed field");
    assert!(w.base_site_reachable(0, -60.0, -40.0, BuildingKind::Barracks));
}

#[test]
fn engineers_stop_beside_a_site_whose_work_spot_is_blocked() {
    // Soak: a Combat Engineer squad's stand spot beside a Motor Pool sat in a nav-blocked
    // cell; it ran in place there for minutes instead of building.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.squads.retain(|_, s| s.role != SquadRole::Pioneer);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, -60.0, -30.0);
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: -60.0,
            z: 10.0,
        }],
    );
    let bid = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Barracks)
        .expect("placed")
        .id;
    // Block a band round the site so every stand spot on the rim is in a blocked cell.
    let shape = w.building_work_shape(bid).unwrap();
    let reach = (0..64)
        .map(|k| {
            let a = k as f32 / 64.0 * std::f32::consts::TAU;
            let mut r = 0.0f32;
            while shape.rim_distance(-60.0 + a.psin() * r, 10.0 + a.pcos() * r) < 0.01 && r < 30.0 {
                r += 0.25;
            }
            r
        })
        .fold(0.0f32, f32::max);
    w.nav.set_obstacle_disc(-60.0, 10.0, reach + 2.0, true);
    w.apply_commands(
        0,
        &[SimCommand::ConstructBuilding {
            squad_id: eng,
            building_id: bid,
        }],
    );
    let mut ran_in_place = 0u32;
    let mut last = (w.squads[&eng].x, w.squads[&eng].z);
    for _ in 0..(30 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&eng];
        if sq.target_pos.is_some()
            && sq.cur_speed > 0.35
            && dist_sq(sq.x, sq.z, last.0, last.1) < 0.01
        {
            ran_in_place += 1;
        }
        last = (sq.x, sq.z);
    }
    let sq = &w.squads[&eng];
    assert!(
        sq.target_pos.is_none(),
        "the squad settled at ({:.1}, {:.1})",
        sq.x,
        sq.z
    );
    assert!(
        shape.rim_distance(sq.x, sq.z) < 8.0,
        "beside the site: {:.1} m",
        shape.rim_distance(sq.x, sq.z)
    );
    assert!(
        ran_in_place < 6 * SIM_TICK_HZ,
        "ran in place for {ran_in_place} ticks"
    );
}
