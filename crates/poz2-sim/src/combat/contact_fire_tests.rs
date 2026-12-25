//! Milestone 81 track 2 gates (BUG-461): infantry stop & shoot / close & fire on contact
//! instead of walking past each other.
use crate::*;

fn open_world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 81,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.popcap_max = 500;
    }
    w
}

fn squad(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawned");
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.desired_facing = None;
    id
}

fn gap(w: &SimWorld, a: SquadId, b: SquadId) -> f32 {
    dist_sq(w.squads[&a].x, w.squads[&a].z, w.squads[&b].x, w.squads[&b].z).sqrt()
}

/// The test map with one strategic point on each side of a road along z = 50, each held by
/// the team on the *far* side of it, so each army's squad has to cross the other's.
fn road_world(f0: Faction, f1: Faction) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    map.info
        .points
        .retain(|p| p.ebp_name.starts_with("starting_position"));
    for x in [-45.0f32, 45.0] {
        map.info.points.push(poz2_map::MapPoint {
            x,
            y: 50.0,
            owner_id: -1,
            ebp_name: "territory_point_mp".into(),
        });
    }
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 81,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 0.0;
    }
    for pt in &mut w.points {
        pt.owner_team = Some(if pt.x < 0.0 { 0 } else { 1 });
        pt.capture_progress = 1.0;
    }
    w
}

fn drive_ais(w: &mut SimWorld, ais: &mut [crate::TacticalAiController]) {
    let mut all = Vec::new();
    for (pid, ai) in ais.iter_mut().enumerate() {
        if ai.thinks_at(w.tick) {
            let obs = w.observe(pid as PlayerId);
            all.push((pid as PlayerId, ai.decide(&obs)));
        }
    }
    for (pid, cmds) in &all {
        w.apply_commands(*pid, cmds);
    }
}

/// BUG-461: two opposing rifle squads marching toward each other on AttackMove stop on
/// contact at weapon range and shoot instead of walking past each other.
#[test]
fn bug461_attack_move_rifles_stop_and_engage_on_contact() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let a = squad(&mut w, 0, SquadRole::LineInfantry, -70.0, 50.0);
    let b = squad(&mut w, 1, SquadRole::LineInfantry, 70.0, 53.0);
    w.apply_commands(0, &[SimCommand::AttackMove { squad_id: a, x: 80.0, z: 50.0 }]);
    w.apply_commands(1, &[SimCommand::AttackMove { squad_id: b, x: -80.0, z: 53.0 }]);
    let mut min_gap = f32::MAX;
    for _ in 0..35 * SIM_TICK_HZ {
        w.step();
        if !w.squads.contains_key(&a) || !w.squads.contains_key(&b) {
            break;
        }
        min_gap = min_gap.min(gap(&w, a, b));
    }
    assert!(
        min_gap >= 25.0,
        "opposing AttackMove rifle squads should stop at range, not walk past (min_gap={min_gap:.1})"
    );
}

/// BUG-461: a close-range Pioneer squad on AttackMove closes distance on contact and fires
/// instead of walking past an opposing rifle squad.
#[test]
fn bug461_attack_move_close_range_closes_and_fires() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let a = squad(&mut w, 0, SquadRole::LineInfantry, -70.0, 50.0);
    let b = squad(&mut w, 1, SquadRole::Pioneer, 70.0, 53.0);
    w.apply_commands(0, &[SimCommand::AttackMove { squad_id: a, x: 80.0, z: 50.0 }]);
    w.apply_commands(1, &[SimCommand::AttackMove { squad_id: b, x: -80.0, z: 53.0 }]);
    let mut min_gap = f32::MAX;
    let mut crossed = false;
    for _ in 0..40 * SIM_TICK_HZ {
        w.step();
        let (Some(sa), Some(sb)) = (w.squads.get(&a), w.squads.get(&b)) else {
            break;
        };
        min_gap = min_gap.min(gap(&w, a, b));
        if sb.x < sa.x - 10.0 {
            crossed = true;
        }
    }
    assert!(min_gap <= 15.0, "Pioneer should close to short range (min_gap={min_gap:.1})");
    assert!(!crossed, "Pioneer must not walk past the enemy squad");
}

/// BUG-461: two opposing AI infantry squads ordered toward opposite capture points along
/// the same road stop and engage on contact instead of walking past each other.
#[test]
fn bug461_ai_infantry_on_road_engage_instead_of_walking_past() {
    for level in [5u8, 12, 20] {
        let mut w = road_world(Faction::Soviet, Faction::Wehrmacht);
        let a = squad(&mut w, 0, SquadRole::LineInfantry, -45.0, 50.0);
        let b = squad(&mut w, 1, SquadRole::LineInfantry, 45.0, 50.0);
        let mut ais: Vec<_> = w
            .players
            .iter()
            .map(|p| crate::TacticalAiController::new_with_level(p.id, level))
            .collect();
        let mut crossed = false;
        let mut fought = false;
        for _ in 0..45 * SIM_TICK_HZ {
            drive_ais(&mut w, &mut ais);
            w.step();
            let (Some(sa), Some(sb)) = (w.squads.get(&a), w.squads.get(&b)) else {
                fought = true;
                break;
            };
            if sa.models < 6 || sb.models < 4 || sa.retreating || sb.retreating {
                fought = true;
            }
            if !sa.retreating && !sb.retreating && sa.x > sb.x + 8.0 {
                crossed = true;
            }
        }
        assert!(fought, "L{level}: AI squads meeting on the road must engage");
        assert!(!crossed, "L{level}: AI squads must not walk past each other on the road");
    }
}

/// BUG-461: an explicit human plain Move order still moves past enemies as ordered.
#[test]
fn bug461_explicit_human_move_still_obeys_player_micro() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let a = squad(&mut w, 0, SquadRole::LineInfantry, -30.0, 50.0);
    let _b = squad(&mut w, 1, SquadRole::LineInfantry, 0.0, 56.0);
    w.apply_commands(0, &[SimCommand::Move { squad_id: a, x: 35.0, z: 50.0, facing: None }]);
    for _ in 0..30 * SIM_TICK_HZ {
        w.step();
        if !w.squads.contains_key(&a) {
            break;
        }
    }
    if let Some(sa) = w.squads.get(&a) {
        assert!(sa.x > 15.0, "explicit Move should keep moving past (x={:.1})", sa.x);
    }
}
