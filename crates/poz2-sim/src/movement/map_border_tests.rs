//! The battlefield is the frame painted on the minimap (#33): what is on the ground stays inside
//! it, what comes, flees or flies crosses it.
use poz2_map::PlayableBounds;

use crate::*;

/// Off-centre on a map of 256 by 256 m, as the painted frames are.
const FRAME: PlayableBounds = PlayableBounds {
    min_x: -110.0,
    max_x: 100.0,
    min_z: -90.0,
    max_z: 118.0,
};

fn field() -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 33,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    w.continue_after_victory = true;
    w.squads.clear();
    w.playable_frame = Some(FRAME);
    for p in &mut w.players {
        p.popcap_max = 500;
    }
    w
}

fn steps(w: &mut SimWorld, secs: u32) {
    for _ in 0..secs * SIM_TICK_HZ {
        w.step();
    }
}

#[test]
fn the_frame_is_the_border_and_need_not_be_centred() {
    let mut w = field();
    assert_eq!(w.playable_bounds(), FRAME);
    assert!(w.is_inside_playable(-109.0, 117.0));
    for (x, z) in [(-111.0, 0.0), (101.0, 0.0), (0.0, -91.0), (0.0, 119.0)] {
        assert!(!w.is_inside_playable(x, z), "({x}, {z})");
    }
    assert_eq!(w.playable_half_extents(), (99.5, 89.5));
    w.playable_frame = None;
    assert_eq!(w.playable_bounds(), w.whole_map_bounds());
    assert!(w.is_inside_playable(127.0, -127.0));
}

#[test]
fn soldiers_and_vehicles_stop_at_the_frame() {
    for role in [SquadRole::LineInfantry, SquadRole::LightTank] {
        for (from, to) in [
            ((80.0, 40.0), (126.0, 40.0)),
            ((-90.0, 40.0), (-126.0, 40.0)),
            ((30.0, -70.0), (30.0, -126.0)),
            ((30.0, 100.0), (30.0, 126.0)),
        ] {
            let mut w = field();
            let id = w.spawn_squad(0, role).unwrap();
            gameplay_tests::place(&mut w, id, from.0, from.1);
            let order = SimCommand::Move { squad_id: id, x: to.0, z: to.1, facing: None };
            w.apply_commands(0, &[order]);
            for _ in 0..25 * SIM_TICK_HZ {
                w.step();
                let sq = &w.squads[&id];
                assert!(w.is_inside_playable(sq.x, sq.z), "{role:?} at ({}, {})", sq.x, sq.z);
            }
            let sq = &w.squads[&id];
            let [west, east, north, south] = FRAME.edges_from(sq.x, sq.z).map(|(gap, _)| gap);
            let gap = west.min(east).min(north).min(south);
            assert!(gap < 8.0, "{role:?} sent to {to:?} went up to the frame: {gap} m short");
        }
    }
}

#[test]
fn a_call_in_walks_on_from_outside_the_frame() {
    let mut w = field();
    for role in [SquadRole::LineInfantry, SquadRole::LightTank] {
        let bp = w.stats.get_for_faction(Faction::Soviet, role).clone();
        let id = w.deploy_call_in(0, bp, "ARRIVED", (0.0, 20.0)).unwrap();
        let at = (w.squads[&id].x, w.squads[&id].z);
        assert!(!w.is_inside_playable(at.0, at.1), "{role:?} appears at {at:?}");
        steps(&mut w, 40);
        let sq = &w.squads[&id];
        assert!(FRAME.inset(5.0).contains(sq.x, sq.z), "{role:?} came to ({}, {})", sq.x, sq.z);
    }
}

#[test]
fn a_fleeing_crew_leaves_over_the_frame() {
    let w = field();
    for (from, side) in [
        ((85.0, 0.0), (Some(99.5), None)),
        ((-95.0, 0.0), (Some(-109.5), None)),
        ((0.0, -75.0), (None, Some(-89.5))),
        ((0.0, 103.0), (None, Some(117.5))),
    ] {
        let ((x, z), _) = w.nearest_border_run(from.0, from.1);
        assert!(side.0.is_none_or(|s| (x - s).abs() < 0.6), "{from:?} to ({x}, {z})");
        assert!(side.1.is_none_or(|s| (z - s).abs() < 0.6), "{from:?} to ({x}, {z})");
    }
}

#[test]
fn planes_cross_the_frame_and_a_snapshot_keeps_it() {
    let mut w = field();
    let id = w.launch_recon_flight(0, (0.0, 0.0), 40.0, 0.0, "Recon".into());
    let mut outside = 0;
    while let Some(a) = w.active_aircraft.iter().find(|a| a.id == id) {
        outside += u32::from(!w.is_inside_playable(a.x, a.z));
        w.step();
    }
    assert!(outside > 0);
    let back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.playable_bounds(), FRAME);
    assert_eq!(back.state_hash(), w.state_hash());
}

/// On a real map: the frame is known, every start and point lies inside it, and the ground
/// beyond it is shut to everyone who finds a way.
#[test]
fn live_the_ground_outside_the_painted_frame_is_shut() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for map in ["4p_minsk_pocket_frontline", "8p_redball_express"] {
        let w = movement::infantry_gait_tests::live_world(&lv, map, 7, |_| Faction::Soviet);
        let (b, all) = (w.playable_bounds(), w.whole_map_bounds());
        assert_ne!(b, all, "{map} has a frame");
        assert!(w.players.iter().all(|p| b.contains(p.hq_x, p.hq_z)), "{map}");
        assert!(w.points.iter().all(|p| b.contains(p.x, p.z)), "{map}");
        let cell = 4.0;
        for (x, z) in [
            (b.min_x - cell, 0.0),
            (b.max_x + cell, 0.0),
            (0.0, b.min_z - cell),
            (0.0, b.max_z + cell),
        ] {
            if all.contains(x, z) {
                assert!(w.nav.is_blocked_world(x, z), "{map}: open at ({x}, {z})");
            }
        }
    }
}
