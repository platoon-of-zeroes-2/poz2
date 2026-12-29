//! Milestone 62, Wave 2A gates: movement faults the ranked map audit and the 4v4 soaks caught
//! (BUG-195, 196, 199, 200). Each test names the soak finding it pins down.
use crate::*;
use crate::movement::travel_progress::{guard_travel_progress, GuardAction};
use crate::pathing::FootWall;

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
            seed: 6262,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.desired_facing = None;
}

/// BUG-199 (Nordwind, Panzerfüsiliers in barbed wire): a squad making a slow, crooked
/// crawl is not stalled after the 2 s and 3 s limits that fit a walking squad. A squad
/// that stands still at walking pace still is.
#[test]
fn the_stall_watchdogs_allow_for_a_crawl() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, 0.0);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&id).unwrap();
    sq.waypoints = vec![(40.0, 0.0)];
    sq.target_pos = Some((40.0, 0.0));
    // 0.6 m/s through wire, making 0.05 m a tick over the ground: 0.8 m in 2 s, 1.2 m in 3 s.
    for tick in 0..60 {
        sq.cur_speed = 0.6;
        sq.x += 0.05;
        let action = guard_travel_progress(sq, nav);
        assert_eq!(
            action,
            GuardAction::None,
            "tick {tick}: a crawling squad was called stalled"
        );
    }
    assert!(sq.target_pos.is_some(), "the crawl keeps its order");

    // Walking pace on the spot: re-planned within 3 s as before.
    put(&mut w, id, 0.0, 0.0);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&id).unwrap();
    sq.waypoints = vec![(40.0, 0.0)];
    sq.target_pos = Some((40.0, 0.0));
    let mut acted = None;
    for tick in 0..24 {
        sq.cur_speed = sq.speed;
        if guard_travel_progress(sq, nav) != GuardAction::None {
            acted = Some(tick);
            break;
        }
    }
    assert!(
        acted.is_some(),
        "a squad running on the spot is still caught"
    );
}

/// BUG-200 (City 17, a frozen retreat): a squad standing in a fence's margin with a capture
/// flag's ring in front of it steps out at an angle, on its own side of the fence.
#[test]
fn a_squad_in_a_fence_margin_beside_a_flag_ring_steps_out_at_an_angle() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    // A fence along x through the origin; the squad stands 0.35 m south of its line.
    w.nav.set_foot_walls(vec![FootWall {
        entity_id: 1,
        x: 0.0,
        z: 0.0,
        tangent_x: 1.0,
        tangent_z: 0.0,
        half_len: 3.0,
        half_depth: 0.2,
        vaultable: true,
        breakable: false,
    }]);
    put(&mut w, id, 0.0, -0.35);
    let SimWorld { squads, nav, .. } = &mut w;
    let sq = squads.get_mut(&id).unwrap();
    assert!(
        nav.is_blocked_world_for(sq.x, sq.z, sq.nav_agent()),
        "the squad stands in the fence's margin"
    );
    // The flag's ring: the squad is just outside it, one step west is inside it.
    let ring = 1.0 + structure_clearance(sq.role);
    let flag = (
        -0.9,
        -0.35 - ((ring + 0.08) * (ring + 0.08) - 0.81).sqrt(),
        1.0,
    );
    let discs = [flag];
    let step = 0.375;
    let (nx, nz) = (sq.x - step, sq.z);
    assert!(
        dist_sq(nx, nz, flag.0, flag.1) < ring * ring,
        "the straight step west runs into the ring"
    );
    let moved = try_slide_commit(sq, nav, &discs, nx, nz, -20.0, sq.z, -1.0, 0.0);
    assert!(moved, "the squad stayed frozen in the margin");
    assert!(sq.x < -0.1, "it made ground west: x {:.2}", sq.x);
    assert!(
        sq.z < 0.0,
        "it stayed on its own side of the fence: z {:.2}",
        sq.z
    );
    assert!(
        dist_sq(sq.x, sq.z, flag.0, flag.1) >= ring * ring,
        "it did not step into the flag's ring"
    );
}

/// Road to Arnhem and Wolfheze: a man a hand's breadth off the middle of his cell walks a
/// first leg that is clear from where he stands, not only from that middle.
#[test]
fn a_route_is_clear_from_where_the_man_stands_near_the_middle_of_his_cell() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let (middle, from) = ((1.0, 1.0), (1.23, 1.13));
    let goal = (43.0, -47.0);
    let foot = NavAgent::Infantry;
    let mut clipped = 0;
    // The end of a trench wall, slid a little at a time over the straight way.
    for k in 0..40 {
        w.nav.set_foot_walls(vec![FootWall {
            entity_id: 1,
            x: 28.0 + k as f32 * 0.05,
            z: -28.9,
            tangent_x: 0.52,
            tangent_z: -0.854,
            half_len: 2.31,
            half_depth: 0.16,
            vaultable: true,
            breakable: false,
        }]);
        let route = w.nav.find_path_for(from.0, from.1, goal.0, goal.1, foot);
        assert!(w.nav.leg_clear_for(from, route[0], foot), "wall {k}: {route:?}");
        clipped += usize::from(route[0] == middle);
    }
    assert!(clipped > 0, "the wall never stood between him and a way clear from the middle");
}

/// BUG-195 / BUG-196 (Steppes, a Kübelwagen nose-in against a house; AEC armoured cars
/// in their base): a wheeled car parked between two walls with its route behind it swings
/// round where it stands and drives off, instead of grinding into the wall at speed.
#[test]
fn a_car_boxed_in_nose_first_turns_on_the_spot_and_drives_off() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let car = w
        .spawn_squad(0, SquadRole::ScoutVehicle)
        .expect("a scout car");
    assert!(
        w.squads[&car].uses_wheeled_drive(),
        "the test needs a wheeled car"
    );
    // A lane along x, one nav cell wide: walls on the rows north and south of z = 1.
    for x in [-1.0_f32, 1.0, 3.0] {
        w.nav.set_obstacle_disc(x, 3.0, 0.9, true);
        w.nav.set_obstacle_disc(x, -1.0, 0.9, true);
    }
    put(&mut w, car, 1.0, 1.0);
    // Nose to the north-east, into the wall; the goal is far to the west.
    w.squads.get_mut(&car).unwrap().facing_yaw = 0.6;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: car,
            x: -41.0,
            z: 1.0,
            facing: None,
        }],
    );
    let mut grinding = 0;
    let mut last = (1.0_f32, 1.0_f32);
    let mut left_at = None;
    for tick in 0..240 {
        w.step();
        let sq = &w.squads[&car];
        if sq.cur_speed > 0.35 && dist_sq(sq.x, sq.z, last.0, last.1) < 1.0e-4 {
            grinding += 1;
        }
        last = (sq.x, sq.z);
        if sq.x < -9.0 {
            left_at = Some(tick);
            break;
        }
    }
    let sq = &w.squads[&car];
    assert!(
        left_at.is_some(),
        "the car never left: at ({:.1}, {:.1}) yaw {:.2} speed {:.2}",
        sq.x,
        sq.z,
        sq.facing_yaw,
        sq.cur_speed
    );
    assert!(
        grinding < SIM_TICK_HZ as usize,
        "it ran its wheels against the wall for {grinding} ticks"
    );
}
