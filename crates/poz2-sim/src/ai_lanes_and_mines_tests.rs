//! Milestone 71 (sim lane): team lanes (BUG-303), the AI's mines (BUG-304) and stalls
//! (BUG-305 on). Each test names its bug.
use super::*;
use poz2_map::{MapPoint, ScenarioMap};

use crate::ai_team_lanes::{LanePlan, MINE_GAP_SECS, MINE_RESERVE_MUN, MINE_SWEEPER_RESERVE_MUN};
use crate::movement::travel_progress::{
    guard_travel_progress_with, GuardAction, NavProgress, Replanner, TRAIL_SAMPLES,
};
use crate::vehicles::bulletins_and_crush_tests::put;
use crate::ai_observed_team::{MINE_ROUTES_FROM_TICK, MineSide};

/// Open ground, 256 m square, bases on the west and east edge, twelve points in three
/// columns and four rows: a row in front of each of four start positions.
fn team_map(per_side: usize) -> ScenarioMap {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    map.info.max_players = per_side as u32 * 2;
    let point = |x: f32, y: f32, owner_id: i32, name: &str| MapPoint {
        x,
        y,
        owner_id,
        ebp_name: name.into(),
    };
    let mut points = Vec::new();
    for side in 0..2 {
        for i in 0..per_side {
            let z = (i as f32 + 0.5) * 220.0 / per_side as f32 - 110.0;
            points.push(point(
                if side == 0 { -112.0 } else { 112.0 },
                z,
                (side * per_side + i) as i32,
                "starting_position",
            ));
        }
    }
    for z in [-84.0, -28.0, 28.0, 84.0] {
        points.push(point(-48.0, z, -1, "territory_munitions_point_mp"));
        points.push(point(0.0, z, -1, "victory_point"));
        points.push(point(48.0, z, -1, "territory_fuel_point_mp"));
    }
    map.info.points = points;
    map
}

fn team_world(per_side: usize, seed: u64) -> SimWorld {
    const ALLIES: [Faction; 4] = [
        Faction::Soviet,
        Faction::UsForces,
        Faction::British,
        Faction::Soviet,
    ];
    const AXIS: [Faction; 4] = [
        Faction::Wehrmacht,
        Faction::Okw,
        Faction::Wehrmacht,
        Faction::Okw,
    ];
    let players = ALLIES[..per_side]
        .iter()
        .map(|f| (0, *f))
        .chain(AXIS[..per_side].iter().map(|f| (1, *f)))
        .collect();
    SimWorld::from_map_with_setup(
        team_map(per_side),
        ArmyStatsDb::defaults(),
        &MatchSetup { seed, players },
    )
}

fn step_with(w: &mut SimWorld, ais: &mut [TacticalAiController]) -> Vec<(PlayerId, SimCommand)> {
    let mut sent = Vec::new();
    for (pid, ai) in ais.iter_mut().enumerate() {
        if ai.thinks_at(w.tick) {
            let cmds = ai.decide(&w.observe(pid as PlayerId));
            sent.extend(cmds.into_iter().map(|c| (pid as PlayerId, c)));
        }
    }
    for (pid, c) in &sent {
        w.apply_commands(*pid, std::slice::from_ref(c));
    }
    w.step();
    sent
}

// ---- BUG-303: lanes -------------------------------------------------------------------

#[test]
fn bug303_each_player_of_a_big_team_gets_the_lane_in_front_of_its_base() {
    for per_side in [3usize, 4] {
        let w = team_world(per_side, 3);
        for team in 0..2usize {
            let mut lanes = std::collections::BTreeSet::new();
            for i in 0..per_side {
                let pid = (team * per_side + i) as PlayerId;
                let obs = w.observe(pid);
                let plan = LanePlan::new(&obs);
                assert!(plan.active());
                assert!(
                    lanes.insert(plan.lane),
                    "{per_side}v{per_side}: player {pid} shares lane {}",
                    plan.lane
                );
                // The victory point nearest its own start position is its own business.
                let home = w.players[pid as usize].hq_z;
                let vp = obs
                    .points
                    .iter()
                    .filter(|p| p.kind == PointKind::Victory)
                    .min_by(|a, b| (a.z - home).abs().total_cmp(&(b.z - home).abs()))
                    .unwrap();
                assert!(
                    plan.owns(vp.id),
                    "player {pid}'s lane misses the point in front of it"
                );
                assert_eq!(plan.penalty(vp.id, false), 0.0);
                let far = obs
                    .points
                    .iter()
                    .max_by(|a, b| (a.z - home).abs().total_cmp(&(b.z - home).abs()))
                    .unwrap();
                assert!(plan.penalty(far.id, false) >= 70.0);
            }
        }
    }
    // A pair plays the whole map, as before.
    let w = team_world(2, 3);
    let plan = LanePlan::new(&w.observe(0));
    assert_eq!(plan, LanePlan::default());
    assert_eq!(plan.penalty(1, false), 0.0);
}

#[test]
fn bug303_a_falling_victory_point_next_door_and_an_armour_push_call_for_help() {
    let w = team_world(4, 5);
    let mut obs = w.observe(0);
    obs.enemies.clear();
    let plan = LanePlan::new(&obs);
    let next = obs
        .points
        .iter()
        .find(|p| {
            p.kind == PointKind::Victory
                && plan
                    .lane_of(p.id)
                    .is_some_and(|l| l.abs_diff(plan.lane) == 1)
        })
        .unwrap()
        .clone();
    assert!(plan.penalty(next.id, true) > 0.0);

    let far = w.squads.values().find(|s| s.team == 1).unwrap().id;
    let foe = |i: u32, role: SquadRole| ObservedEnemy {
        squad_id: far + i,
        owner: 4,
        role,
        x: next.x + 4.0 * i as f32,
        z: next.z,
        ticks_since_seen: 0,
        garrisoned: false,
        models: 4,
    };
    // The team holds it, nobody stands there and two enemy squads walk in.
    let p = obs.points.iter_mut().find(|p| p.id == next.id).unwrap();
    p.owner_team = Some(0);
    p.capture_progress = 0.5;
    obs.enemies = vec![
        foe(0, SquadRole::LineInfantry),
        foe(1, SquadRole::LineInfantry),
        foe(2, SquadRole::LineInfantry),
    ];
    let plan = LanePlan::new(&obs);
    assert_eq!(plan.penalty(next.id, false), 0.0, "everyone may go");

    // Two tanks at a point the team does not hold: anti-tank squads only.
    obs.points
        .iter_mut()
        .find(|p| p.id == next.id)
        .unwrap()
        .owner_team = Some(1);
    obs.enemies = vec![foe(0, SquadRole::LightTank), foe(1, SquadRole::LightTank)];
    let plan = LanePlan::new(&obs);
    assert_eq!(plan.penalty(next.id, true), 0.0);
    assert!(plan.penalty(next.id, false) > 0.0);
    let (hx, hz) = obs.hq;
    assert!(plan.engages(&obs, hx, hz, next.x, next.z));
}

/// Where the players of each team fight: the share of samples in which three players of one
/// team stand in one 45 m clump, and the mean number of map rows (of four) the team is in.
fn spread(per_side: usize, seed: u64, secs: u32) -> (f32, f32, u64) {
    let mut w = team_world(per_side, seed);
    let mut ais: Vec<TacticalAiController> = w
        .players
        .iter()
        .map(|p| TacticalAiController::new_with_level(p.id, 15))
        .collect();
    let (mut clumped, mut rows, mut n) = (0u32, 0u32, 0u32);
    for t in 0..secs * SIM_TICK_HZ {
        step_with(&mut w, &mut ais);
        if t < 90 * SIM_TICK_HZ || t % 40 != 0 {
            continue;
        }
        for team in 0..2 {
            let men: Vec<&Squad> = w
                .squads
                .values()
                .filter(|s| s.team == team && s.models > 0 && !s.retreating && s.x.abs() < 90.0)
                .collect();
            if men.len() < per_side {
                continue;
            }
            n += 1;
            let owners = |x: f32, z: f32| {
                let near = men
                    .iter()
                    .filter(|s| dist_sq(s.x, s.z, x, z) <= 22.5 * 22.5);
                near.map(|s| s.owner)
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
            };
            clumped += u32::from(men.iter().any(|s| owners(s.x, s.z) >= 3));
            let held: std::collections::BTreeSet<i32> = men
                .iter()
                .map(|s| ((s.z + 112.0) / 56.0).floor() as i32)
                .collect();
            rows += held.len() as u32;
        }
    }
    assert!(n > 20);
    (
        clumped as f32 / n as f32,
        rows as f32 / n as f32,
        w.state_hash(),
    )
}

/// Eight matches: one alone lies anywhere from 7% to 37% (seeds 300 to 315, M87), and seed
/// 303 sat on the limit.
#[test]
fn bug303_a_four_player_ai_team_fights_on_several_lanes() {
    let matches: Vec<(f32, f32, u64)> = std::thread::scope(|s| {
        let runs: Vec<_> = (300..308u64)
            .map(|seed| s.spawn(move || spread(4, seed, 240)))
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let mean = |f: fn(&(f32, f32, u64)) -> f32| {
        matches.iter().map(f).sum::<f32>() / matches.len() as f32
    };
    let (clumped, rows, hash) = (mean(|m| m.0), mean(|m| m.1), matches[3].2);
    assert!(
        clumped <= 0.25,
        "three players in one clump {:.0}% of the time",
        clumped * 100.0
    );
    assert!(rows >= 3.0, "on {rows:.1} of 4 lanes on average");
    assert_eq!(spread(4, 303, 240).2, hash, "same seed, same match");
}

#[test]
fn bug303_a_three_player_ai_team_fights_on_several_lanes() {
    let (clumped, rows, _) = spread(3, 304, 240);
    assert!(
        clumped <= 0.25,
        "three players in one clump {:.0}% of the time",
        clumped * 100.0
    );
    assert!(rows >= 2.5, "on {rows:.1} of 4 lanes on average");
}

// ---- BUG-304: mines -------------------------------------------------------------------

/// A quiet two-player field: team 0 holds every point on its half, an engineer stands behind
/// the middle and munitions are plenty. Returns the world, the engineer and its AI.
fn mine_scene(f0: Faction) -> (SimWorld, SquadId, TacticalAiController) {
    let mut w = SimWorld::from_map_with_setup(
        team_map(1),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 71,
            players: vec![(0, f0), (1, Faction::Wehrmacht)],
        },
    );
    w.squads
        .retain(|_, s| s.role == SquadRole::Pioneer && s.team == 0);
    let sid = match w.squads.keys().next() {
        Some(&id) => id,
        None => w.spawn_squad(0, SquadRole::Pioneer).unwrap(),
    };
    w.squads.retain(|id, _| *id == sid);
    put(&mut w, sid, -30.0, 20.0);
    for p in &mut w.points {
        if p.x < 10.0 {
            p.owner_team = Some(0);
            p.capture_progress = 1.0;
        }
    }
    w.players[0].resources.munitions = 400.0;
    w.players[0].resources.manpower = 0.0;
    w.players[0].resources.fuel = 0.0;
    w.tick = MINE_ROUTES_FROM_TICK.max(180 * u64::from(SIM_TICK_HZ));
    for _ in 0..w.points.len() * 2 {
        w.step_m71();
    }
    (w, sid, TacticalAiController::new_with_level(0, 15))
}

/// The AI's mine order, if this think gives one: `(x, z)`.
fn mine_order(cmds: &[SimCommand]) -> Option<(f32, f32)> {
    cmds.iter().find_map(|c| match c {
        SimCommand::BuildRetailConstruction { ebp, x, z, .. }
            if crate::ai_observed_team::mine_target(ebp).is_some() =>
        {
            Some((*x, *z))
        }
        _ => None,
    })
}

/// Let the AI play until it orders a mine or `secs` are over.
fn play_until_mine(
    w: &mut SimWorld,
    ai: &mut TacticalAiController,
    secs: u32,
) -> Option<(f32, f32)> {
    for _ in 0..secs * SIM_TICK_HZ {
        w.players[0].resources.manpower = 0.0;
        let sent = step_with(w, std::slice::from_mut(ai));
        if let Some(at) = mine_order(&sent.into_iter().map(|c| c.1).collect::<Vec<_>>()) {
            return Some(at);
        }
    }
    None
}

#[test]
fn bug304_an_engineer_out_of_combat_lays_its_own_armys_mine_on_a_road() {
    for f in [Faction::Soviet, Faction::Wehrmacht, Faction::Okw] {
        let (mut w, sid, mut ai) = mine_scene(f);
        let (x, z) =
            play_until_mine(&mut w, &mut ai, 60).unwrap_or_else(|| panic!("{f:?} laid no mine"));
        assert!(
            w.m71
                .mine_spots
                .iter()
                .any(|m| m.team == 0 && dist_sq(m.x, m.z, x, z) < 0.01),
            "on a planned road"
        );
        let site = w
            .field_defenses
            .iter()
            .find(|d| d.team == 0 && d.kind.is_mine())
            .expect("a mine site")
            .id;
        assert_eq!(w.squads[&sid].order, OrderKind::ConstructDefense(site));
        for _ in 0..90 * SIM_TICK_HZ {
            step_with(&mut w, std::slice::from_mut(&mut ai));
        }
        let mine = w
            .field_defenses
            .iter()
            .find(|d| d.id == site)
            .expect("still there");
        assert!(mine.build_progress >= 0.999, "{f:?}: finished, not dropped");
    }
}

#[test]
fn bug304_no_mine_without_spare_munitions() {
    let (mut w, sid, mut ai) = mine_scene(Faction::Soviet);
    let cost = w
        .m71_observation(0)
        .mine_options
        .iter()
        .map(|o| o.cost_mun)
        .fold(f32::INFINITY, f32::min);
    assert!(cost.is_finite(), "the engineer has a mine on its menu");
    let obs_with = |w: &SimWorld, mun: f32| {
        let mut obs = w.observe(0);
        obs.resources.munitions = mun;
        obs
    };
    let obs = obs_with(&w, cost + MINE_RESERVE_MUN - 1.0);
    let mut m = crate::ai_team_lanes::AiM71::default();
    assert!(
        m.lay(&obs, &LanePlan::default(), 3, |s| s.id == sid)
            .is_none()
    );
    let obs = obs_with(&w, cost + MINE_RESERVE_MUN + 1.0);
    assert!(
        m.lay(&obs, &LanePlan::default(), 3, |s| s.id == sid)
            .is_some()
    );
    // In a fight, or with the enemy near, the engineer has better things to do.
    put(&mut w, sid, -30.0, 20.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, -12.0, 20.0);
    for _ in 0..8 {
        w.step();
    }
    assert!(mine_order(&ai.decide(&w.observe(0))).is_none());
}

/// BUG-620: no mine for the munitions a weapon was bought with in the same think. The rules
/// that lay mines and throw grenades after a fleeing squad counted them a second time.
#[test]
fn bug620_a_mine_is_not_paid_with_the_munitions_of_a_weapon() {
    let (mut w, _, _) = mine_scene(Faction::Soviet);
    let line = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, line, -60.0, 20.0);
    let mut obs = w.observe(0);
    let costs = obs.m71.mine_options.iter().map(|o| o.cost_mun);
    let cost = costs.fold(f32::INFINITY, f32::min);
    obs.resources.munitions = cost + MINE_RESERVE_MUN + 20.0;
    let offer = crate::ai_observed_match::ArmsOffer {
        squad: line,
        upgrade: SquadUpgrade::Dp28,
        munitions: 50.0,
        away: 0.0,
        second: false,
    };
    for arms in [Vec::new(), vec![offer]] {
        obs.m85.arms = arms.clone();
        let cmds = TacticalAiController::new_with_level(0, 15).decide(&obs);
        let bought = cmds
            .iter()
            .any(|c| matches!(c, SimCommand::UpgradeSquad { squad_id, .. } if *squad_id == line));
        assert_eq!(bought, !arms.is_empty(), "{cmds:?}");
        assert_eq!(mine_order(&cmds).is_some(), arms.is_empty(), "{cmds:?}");
    }
}

#[test]
fn bug304_a_seen_engineer_drops_the_mine_at_once_for_the_full_refund() {
    let (mut w, sid, mut ai) = mine_scene(Faction::Soviet);
    play_until_mine(&mut w, &mut ai, 60).expect("a mine is ordered");
    let site = w
        .field_defenses
        .iter()
        .find(|d| d.kind.is_mine())
        .unwrap()
        .clone();
    let paid = w.players[0].resources.munitions;
    // An enemy squad walks up and both sides see each other.
    let (ex, ez) = (w.squads[&sid].x + 24.0, w.squads[&sid].z);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, ex, ez);
    let mut cancelled = None;
    for t in 0..3 * SIM_TICK_HZ {
        let sent = step_with(&mut w, std::slice::from_mut(&mut ai));
        if sent.iter().any(|(_, c)| matches!(c, SimCommand::CancelFieldDefense { defense_id } if *defense_id == site.id)) {
            cancelled = Some(t);
            break;
        }
    }
    let t = cancelled.expect("the job is dropped");
    assert!(t <= 12, "after {t} ticks");
    assert!(
        !w.field_defenses
            .iter()
            .any(|d| d.id == site.id && !d.destroyed),
        "the site is gone"
    );
    assert!(
        w.players[0].resources.munitions > paid,
        "the munitions came back"
    );
    assert_ne!(w.squads[&sid].order, OrderKind::ConstructDefense(site.id));
    // Nobody is sent straight back to the same place.
    for _ in 0..20 * SIM_TICK_HZ {
        let sent = step_with(&mut w, std::slice::from_mut(&mut ai));
        let again = mine_order(&sent.into_iter().map(|c| c.1).collect::<Vec<_>>());
        assert!(again.is_none_or(|(x, z)| dist_sq(x, z, site.x, site.z) > 20.0 * 20.0));
    }
}

#[test]
fn bug304_an_engineer_under_fire_drops_the_mine() {
    let (mut w, sid, mut ai) = mine_scene(Faction::Soviet);
    play_until_mine(&mut w, &mut ai, 60).expect("a mine is ordered");
    let site = w
        .field_defenses
        .iter()
        .find(|d| d.kind.is_mine())
        .unwrap()
        .id;
    // Rounds from somewhere in the fog.
    let mut obs = w.observe(0);
    obs.tick += 8;
    let s = obs.own_squads.iter_mut().find(|s| s.id == sid).unwrap();
    s.in_combat = true;
    s.suppression = 0.3;
    let cmds = ai.decide(&obs);
    assert!(
        cmds.iter().any(
            |c| matches!(c, SimCommand::CancelFieldDefense { defense_id } if *defense_id == site)
        ),
        "{cmds:?}"
    );
}

#[test]
fn bug304_enemy_sweepers_make_mines_rarer_and_push_them_back() {
    let (w, sid, _) = mine_scene(Faction::Soviet);
    let spots = w.m71.mine_spots.clone();
    let side_of = |c: &SimCommand| match c {
        SimCommand::BuildRetailConstruction { x, z, .. } => {
            spots
                .iter()
                .find(|m| m.team == 0 && dist_sq(m.x, m.z, *x, *z) < 0.01)
                .expect("a planned spot")
                .side
        }
        _ => panic!("{c:?}"),
    };
    let sides = |obs: &PlayerObservation, sweepers: bool| {
        // Ask for one mine after another, each time with the last one standing.
        let (mut obs, mut m) = (obs.clone(), crate::ai_team_lanes::AiM71::default());
        let mut out = Vec::new();
        for _ in 0..6 {
            if sweepers {
                obs.m71.enemy_sweepers = vec![9999];
            }
            m.watch(&obs);
            if let Some(c) = m.lay(&obs, &LanePlan::default(), 9, |s| s.id == sid) {
                if let SimCommand::BuildRetailConstruction { x, z, .. } = c {
                    obs.m71.team_mines.push((x, z));
                }
                out.push(side_of(&c));
            }
            obs.tick += MINE_GAP_SECS * u64::from(SIM_TICK_HZ);
        }
        out
    };
    let mut obs = w.observe(0);
    obs.resources.munitions = 1000.0;
    let plain = sides(&obs, false);
    let swept = sides(&obs, true);
    assert!(plain.contains(&MineSide::Forward), "{plain:?}");
    assert!(
        !swept.is_empty() && swept.iter().all(|s| *s == MineSide::Backline),
        "{swept:?}"
    );
    assert!(
        swept.len() * 2 <= plain.len(),
        "{plain:?} against {swept:?}"
    );
    // And from a fatter bank.
    let cost = obs
        .m71
        .mine_options
        .iter()
        .map(|o| o.cost_mun)
        .fold(f32::INFINITY, f32::min);
    obs.resources.munitions = cost + MINE_RESERVE_MUN + MINE_SWEEPER_RESERVE_MUN - 1.0;
    assert!(!sides(&obs, false).is_empty());
    assert!(sides(&obs, true).is_empty());
}

#[test]
fn bug304_the_ai_only_hears_of_enemies_its_team_sees() {
    let (mut w, sid, mut ai) = mine_scene(Faction::Soviet);
    play_until_mine(&mut w, &mut ai, 60).expect("a mine is ordered");
    assert!(w.observe(0).m71.spotted.is_empty());
    let foe = w.spawn_squad(1, SquadRole::Pioneer).unwrap();
    let (x, z) = (w.squads[&sid].x, w.squads[&sid].z);
    put(&mut w, foe, (x + 150.0).min(110.0), z);
    w.squads.get_mut(&foe).unwrap().has_minesweeper = true;
    w.step();
    assert!(!w.is_squad_visible_to_team(foe, 0));
    let far = w.observe(0).m71;
    assert!(far.spotted.is_empty() && far.enemy_sweepers.is_empty());
    put(&mut w, foe, x + 20.0, z);
    w.step();
    let near = w.observe(0).m71;
    assert_eq!((near.spotted, near.enemy_sweepers), (vec![sid], vec![foe]));
}

// ---- BUG-305 on: stalls ---------------------------------------------------------------

#[test]
fn bug305_a_squad_bouncing_in_place_is_stopped_before_the_stuck_window_ends() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "conscript_squad_mp", 0.0, -40.0);
    let nav = w.nav.clone();
    // `goal` away, two metres to and fro every two seconds, on the run.
    let bounce = |goal: (f32, f32), retreating: bool| {
        let mut sq = w.squads[&id].clone();
        sq.nav_progress = NavProgress::default();
        sq.waypoints = vec![goal];
        sq.target_pos = Some(goal);
        sq.retreating = retreating;
        let mut plan = Replanner::plain(&nav);
        for t in 1..=48u32 {
            sq.cur_speed = 3.0;
            let k = (t % 16) as f32 / 8.0;
            (sq.x, sq.z) = (0.0, -40.0 + 2.0 * if k > 1.0 { 2.0 - k } else { k });
            let was = (sq.x, sq.z);
            let action = guard_travel_progress_with(&mut sq, &mut plan, true);
            if matches!(action, GuardAction::ArrivedNear | GuardAction::GaveUp)
                || (sq.x, sq.z) != was
            {
                return (t, action, sq);
            }
        }
        panic!("bounced for 6 s");
    };
    let (_, action, sq) = bounce((1.0, -38.0), false);
    assert_eq!(action, GuardAction::ArrivedNear);
    assert_eq!((sq.target_pos, sq.cur_speed), (None, 0.0));
    let (_, action, sq) = bounce((40.0, 20.0), false);
    assert_eq!(action, GuardAction::GaveUp);
    assert_eq!((sq.target_pos, sq.cur_speed), (None, 0.0));
    // A retreat goes on, past whatever held it.
    let (_, action, sq) = bounce((0.0, 60.0), true);
    assert_eq!(action, GuardAction::Replanned);
    assert!(sq.retreating && sq.target_pos.is_some() && sq.z > -38.5);
}

#[test]
fn bug305_a_crawl_is_no_stall() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "conscript_squad_mp", 0.0, -40.0);
    let nav = w.nav.clone();
    let sq = w.squads.get_mut(&id).unwrap();
    sq.waypoints = vec![(0.0, 40.0)];
    sq.target_pos = Some((0.0, 40.0));
    let mut plan = Replanner::plain(&nav);
    for _ in 0..TRAIL_SAMPLES * 16 {
        sq.cur_speed = 0.4;
        sq.z += 0.4 * SIM_DT;
        assert_eq!(
            guard_travel_progress_with(sq, &mut plan, true),
            GuardAction::None
        );
    }
}

#[test]
fn bug306_every_leg_of_a_planned_route_is_clear_on_the_ground() {
    // Scattered blocked cells, and routes between points anywhere in their cells.
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let mut nav = NavGrid::from_map(&map);
    let mut rng = 0x9e37_79b9u32;
    let mut roll = |n: u32| {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        rng % n
    };
    for _ in 0..420 {
        let (x, z) = nav.cell_center(roll(60) as usize + 30, roll(60) as usize + 30);
        nav.set_obstacle_disc(x, z, 0.9, true);
    }
    let mut routes = 0;
    for _ in 0..600 {
        let mut p = || {
            (
                roll(1200) as f32 * 0.1 - 60.0,
                roll(1200) as f32 * 0.1 - 60.0,
            )
        };
        let (a, b) = (p(), p());
        if nav.is_blocked_world(a.0, a.1)
            || nav.is_blocked_world(b.0, b.1)
            || !nav.reach_from(a.0, a.1).contains(b.0, b.1)
        {
            continue;
        }
        routes += 1;
        let mut from = a;
        for to in nav.find_path(a.0, a.1, b.0, b.1) {
            assert!(
                nav.leg_clear_for(from, to, NavAgent::Infantry),
                "{a:?} -> {b:?}: leg {from:?} -> {to:?}"
            );
            // As the mover tests it: no point of the leg lies in a blocked cell.
            for i in 1..=200 {
                let t = i as f32 / 200.0;
                let q = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
                assert!(!nav.is_blocked_world(q.0, q.1), "{a:?} -> {b:?}: {q:?}");
            }
            from = to;
        }
        assert!(dist_sq(from.0, from.1, b.0, b.1) < 0.01);
    }
    assert!(routes > 200, "{routes}");
}

#[test]
fn bug307_a_walk_goes_round_the_gap_beside_a_us_headquarters() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::UsForces, Faction::Wehrmacht);
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
        .map(|b| (b.x, b.z))
        .unwrap();
    // A post 10 m beside it: the footprints leave a strip no squad fits through.
    let mut post = w.buildings.iter().find(|b| b.owner == 0).unwrap().clone();
    (post.id, post.kind, post.x, post.z) = (9000, BuildingKind::Barracks, hq.0, hq.1 + 10.0);
    w.buildings.retain(|b| b.kind == BuildingKind::Hq);
    w.nav
        .set_obstacle_disc(post.x, post.z, building_obstacle_radius(post.kind), true);
    w.buildings.push(post);
    w.step();
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "riflemen_squad_mp", hq.0 - 14.0, hq.1 + 5.4);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: hq.0 + 14.0,
            z: hq.1 + 5.4,
            facing: None,
        }],
    );
    let mut still = 0;
    for _ in 0..30 * SIM_TICK_HZ {
        let was = (w.squads[&id].x, w.squads[&id].z);
        w.step();
        let s = &w.squads[&id];
        if s.target_pos.is_none() {
            break;
        }
        still = if dist_sq(s.x, s.z, was.0, was.1) < 0.01 {
            still + 1
        } else {
            0
        };
        assert!(
            still < 6,
            "stalled at ({:.1}, {:.1})",
            s.x - hq.0,
            s.z - hq.1
        );
    }
    let s = &w.squads[&id];
    assert!(
        dist_sq(s.x, s.z, hq.0 + 14.0, hq.1 + 5.4) < 9.0,
        "at ({:.1}, {:.1})",
        s.x - hq.0,
        s.z - hq.1
    );
}

#[test]
fn bug308_a_squad_walled_in_by_sandbags_climbs_out() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "conscript_squad_mp", 1.0, -39.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    let (cx, cz) = w.nav.cell_at(1.0, -39.0);
    let (x, z) = w.nav.cell_center(cx, cz);
    let (nx, _) = w.nav.cell_center(cx + 1, cz);
    let step = nx - x;
    put(&mut w, id, x, z);
    for (dx, dz) in [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (1.0, 1.0),
        (1.0, -1.0),
        (-1.0, 1.0),
        (-1.0, -1.0),
    ] {
        w.nav
            .set_obstacle_disc(x + dx * step, z + dz * step, 0.5, true);
    }
    assert!(
        !w.nav
            .reach_from_for(x, z, NavAgent::Infantry)
            .contains(-60.0, -39.0),
        "walled in"
    );
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: id }]);
    for _ in 0..5 * SIM_TICK_HZ {
        w.step();
    }
    let s = &w.squads[&id];
    assert!(
        dist_sq(s.x, s.z, x, z) > 6.0 * 6.0,
        "still at ({:.1}, {:.1}) from the middle",
        s.x - x,
        s.z - z
    );
    // On open ground there is no pocket to leave.
    assert!(w.nav.pocket_exit(-60.0, 60.0, NavAgent::Infantry).is_none());
}

#[test]
fn bug309_the_same_move_order_given_again_keeps_the_route() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "conscript_squad_mp", -40.0, -40.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    for i in 0..6 {
        w.nav
            .set_obstacle_disc(-20.0, -50.0 + 4.0 * i as f32, 2.4, true);
    }
    let order = |x: f32| {
        [SimCommand::Move {
            squad_id: id,
            x,
            z: -40.0,
            facing: None,
        }]
    };
    w.apply_commands(0, &order(10.0));
    assert!(w.squads[&id].waypoints.len() > 1, "round the wall");
    for t in 0..80 {
        let before = w.squads[&id].waypoints.clone();
        if t % 4 == 0 {
            w.apply_commands(0, &order(10.0));
            assert_eq!(w.squads[&id].waypoints, before, "tick {t}");
        }
        w.step();
    }
    w.apply_commands(0, &order(-60.0));
    assert!(
        dist_sq(w.squads[&id].waypoints.last().unwrap().0, 0.0, -60.0, 0.0) < 0.1,
        "another goal is another route"
    );
}

#[test]
fn bug310_a_gun_swinging_its_trail_round_reads_as_standing() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Wehrmacht, Faction::Soviet);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "pak40_75mm_at_gun_squad_mp", 0.0, -40.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: 0.0,
            z: 0.0,
            facing: None,
        }],
    );
    for _ in 0..6 * SIM_TICK_HZ {
        w.step();
    }
    assert!(w.squads[&id].cur_speed > 1.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: 40.0,
            z: w.squads[&id].z,
            facing: None,
        }],
    );
    let mut swung = 0;
    for _ in 0..4 * SIM_TICK_HZ {
        let was = (w.squads[&id].x, w.squads[&id].z);
        w.step();
        let s = &w.squads[&id];
        if (s.x, s.z) == was && s.target_pos.is_some() {
            swung += 1;
            assert!(s.cur_speed <= 0.35, "{:.2} m/s on the spot", s.cur_speed);
        }
    }
    assert!(swung > 0);
}

#[test]
fn bug311_a_car_turns_three_point_once_in_a_place_and_then_on_the_spot() {
    let mut p = NavProgress::default();
    assert!(!p.turns_again((0.0, 0.0)) && !p.turning_again());
    assert!(p.turns_again((3.0, 0.0)) && p.turning_again());
    assert!(
        !p.turns_again((20.0, 0.0)) && !p.turning_again(),
        "further on it has room again"
    );

    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::British, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::ScoutVehicle).unwrap();
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    w.squads.get_mut(&id).unwrap().display_name = "AEC Mk. III 75mm Armored Car".into();
    assert!(w.squads[&id].uses_wheeled_drive());
    // The goal lies behind it, inside its turning circle.
    let mut backed = |again: bool| {
        put(&mut w, id, 0.0, -40.0);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.waypoints = vec![(3.0, -44.0), (12.0, -38.0)];
        sq.target_pos = Some((3.0, -44.0));
        sq.hull_pivoting = false;
        sq.nav_progress = NavProgress {
            turn: again.then_some(((0.0, -38.0), 1)),
            ..Default::default()
        };
        let mut far = 0.0f32;
        for _ in 0..SIM_TICK_HZ * 3 / 2 {
            w.step();
            let s = &w.squads[&id];
            if !s.hull_pivoting {
                break;
            }
            far = far.max(dist_sq(s.x, s.z, 0.0, -40.0).sqrt());
        }
        far
    };
    assert!(backed(false) > 0.8);
    let far = backed(true);
    assert!(far < 0.3, "{far:.2} m");
}

#[test]
fn bug312_the_ai_does_not_send_a_squad_to_and_fro_between_two_goals() {
    let w = team_world(1, 12);
    let mut obs = w.observe(0);
    let id = obs
        .own_squads
        .iter()
        .find(|s| !s.role.is_vehicle())
        .unwrap()
        .id;
    let squad = |obs: &mut PlayerObservation, idle: bool| {
        obs.tick += 4;
        obs.own_squads.iter_mut().find(|s| s.id == id).unwrap().idle = idle;
    };
    let mut m = crate::ai_team_lanes::AiM71::default();
    let walk = |x: f32| {
        vec![
            SimCommand::Move {
                squad_id: id,
                x,
                z: 0.0,
                facing: None,
            },
            SimCommand::Queued(Box::new(SimCommand::Capture {
                squad_id: id,
                point_id: 1,
            })),
        ]
    };
    let fight = || {
        vec![SimCommand::AttackSquad {
            squad_id: id,
            target_id: 77,
        }]
    };
    let mut give = |obs: &PlayerObservation, mut cmds: Vec<SimCommand>| {
        m.hold_course(
            obs,
            &mut cmds,
            |c| matches!(c, SimCommand::Move { z, .. } if *z == 9.0),
        );
        cmds.len()
    };
    squad(&mut obs, false);
    assert_eq!(give(&obs, walk(-40.0)), 2);
    squad(&mut obs, false);
    assert_eq!(give(&obs, fight()), 1);
    squad(&mut obs, false);
    assert_eq!(
        give(&obs, walk(-41.0)),
        0,
        "called away from there half a second ago"
    );
    assert_eq!(give(&obs, fight()), 1, "its newest order may be repeated");
    assert_eq!(give(&obs, walk(30.0)), 2, "somewhere new is fine");
    let away = || {
        vec![SimCommand::Move {
            squad_id: id,
            x: -40.0,
            z: 9.0,
            facing: None,
        }]
    };
    assert_eq!(give(&obs, away()), 1, "out of danger");
    assert_eq!(give(&obs, fight()), 0, "and not straight back into it");
    assert_eq!(
        give(
            &obs,
            vec![SimCommand::AttackSquad {
                squad_id: id,
                target_id: 78
            }]
        ),
        1
    );
    assert_eq!(give(&obs, away()), 1, "danger always counts");
    assert_eq!(give(&obs, vec![SimCommand::Retreat { squad_id: id }]), 1);
    squad(&mut obs, true);
    assert_eq!(
        give(&obs, walk(-40.0)),
        2,
        "an idle squad takes every order"
    );
    squad(&mut obs, false);
    assert_eq!(give(&obs, fight()), 1);
    obs.tick += 28;
    assert_eq!(give(&obs, fight()), 1);
    obs.tick += 20;
    assert_eq!(give(&obs, walk(-40.0)), 2, "it was sent there long ago");
    squad(&mut obs, false);
    assert_eq!(
        give(&obs, fight()),
        0,
        "it was still told to fight two and a half seconds ago"
    );
}

#[test]
fn bug313_sandbags_down_the_route_are_planned_round_at_once() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "conscript_squad_mp", 0.0, -40.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: 0.0,
            z: 0.0,
            facing: None,
        }],
    );
    // Laid across its way, 20 m ahead, once it is walking.
    w.field_defenses.push(vehicles::bulletins_and_crush_tests::built(
        9300,
        Faction::Wehrmacht,
        FieldDefenseKind::Sandbags,
        0.0,
        -20.0,
    ));
    for _ in 0..=SIM_TICK_HZ {
        w.step();
    }
    let s = &w.squads[&id];
    assert!(s.z < -30.0, "still far from the wall, at {:.1}", s.z);
    assert!(
        s.waypoints.len() > 1,
        "a way round it already: {:?}",
        s.waypoints
    );
    let (mut back, mut z) = (0.0f32, s.z);
    for _ in 0..25 * SIM_TICK_HZ {
        w.step();
        back = back.max(z - w.squads[&id].z);
        z = z.max(w.squads[&id].z);
    }
    let s = &w.squads[&id];
    assert!(
        dist_sq(s.x, s.z, 0.0, 0.0) < 9.0,
        "arrived, at ({:.1}, {:.1})",
        s.x,
        s.z
    );
    assert!(back < 1.0, "walked back {back:.1} m");
}

/// Player 0's view of a lone bare Conscript squad at the origin and Panzers at `tanks`.
fn tank_view(tanks: &[(f32, f32)]) -> (PlayerObservation, SquadId) {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "conscript_squad_mp", 0.0, 0.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    put(&mut w, id, 0.0, 0.0);
    let mut obs = w.observe(0);
    obs.placement_obstacles.clear();
    obs.m60.snares.clear();
    obs.m66.anti_tank.clear();
    obs.enemies = tanks
        .iter()
        .zip(900..)
        .map(|(&(x, z), squad_id)| ObservedEnemy {
            squad_id,
            owner: 1,
            role: SquadRole::LightTank,
            x,
            z,
            models: 1,
            ticks_since_seen: 0,
            garrisoned: false,
        })
        .collect();
    (obs, id)
}

#[test]
fn bug314_infantry_between_two_tanks_steps_out_sideways_once() {
    let tanks = [(0.0, 20.0), (0.0, -20.5)];
    let (mut obs, id) = tank_view(&tanks);
    obs.hq = (0.0, -100.0);
    let gap = |x: f32, z: f32| {
        tanks
            .iter()
            .map(|t| dist_sq(x, z, t.0, t.1).sqrt())
            .fold(f32::INFINITY, f32::min)
    };
    let mut st = crate::ai_danger_avoidance::AiM66::default();
    let (mut at, mut goals) = ((0.0f32, 0.0f32), Vec::new());
    let mut goal = None;
    for _ in 0..40 {
        let me = obs.own_squads.iter_mut().find(|s| s.id == id).unwrap();
        (me.x, me.z, me.idle) = (at.0, at.1, goal.is_none());
        let mut cmds = Vec::new();
        crate::ai_danger_avoidance::orders(&mut st, &obs, &mut cmds, |_| false);
        for c in &cmds {
            if let SimCommand::Move { x, z, .. } = c {
                assert!(
                    gap(*x, *z) > gap(at.0, at.1),
                    "({x:.1}, {z:.1}) is nearer to a tank"
                );
                goals.push((*x, *z));
                goal = Some((*x, *z));
            }
        }
        // It walks 1.5 m a think.
        if let Some((x, z)) = goal {
            let d = dist_sq(at.0, at.1, x, z).sqrt();
            let t = (1.5 / d.max(0.01)).min(1.0);
            at = (at.0 + (x - at.0) * t, at.1 + (z - at.1) * t);
            goal = goal.filter(|_| t < 1.0);
        }
        obs.tick += 4;
    }
    assert!((1..=4).contains(&goals.len()), "{goals:?}");
    assert!(
        gap(at.0, at.1) > 30.0,
        "ended {:.1} m from a tank",
        gap(at.0, at.1)
    );
    // Tanks all round: it stays put rather than run at one of them.
    let (obs, _) = tank_view(&[
        (0.0, 15.0),
        (0.0, -15.0),
        (15.0, 0.0),
        (-15.0, 0.0),
        (11.0, 11.0),
        (-11.0, 11.0),
        (11.0, -11.0),
        (-11.0, -11.0),
    ]);
    let mut cmds = Vec::new();
    crate::ai_danger_avoidance::orders(
        &mut crate::ai_danger_avoidance::AiM66::default(),
        &obs,
        &mut cmds,
        |_| false,
    );
    for c in &cmds {
        assert!(
            !matches!(c, SimCommand::Move { x, z, .. } if dist_sq(*x, *z, 0.0, 0.0) < 15.0 * 15.0),
            "{c:?}"
        );
    }
}

#[test]
fn bug315_a_suppressed_squad_throws_its_snare_but_chases_no_tank() {
    for (suppression, chases) in [(0.0, true), (0.3, false)] {
        let (mut obs, id) = tank_view(&[(0.0, 22.0)]);
        obs.m60.snares = vec![(id, 15.0, 25.0)];
        obs.resources.munitions = 100.0;
        obs.own_squads
            .iter_mut()
            .find(|s| s.id == id)
            .unwrap()
            .suppression = suppression;
        let think = |obs: &PlayerObservation| {
            let mut cmds = Vec::new();
            crate::ai_snares_and_mines::orders(&mut crate::ai_snares_and_mines::AiM60::default(), obs, true, &mut cmds);
            cmds
        };
        assert_eq!(
            think(&obs)
                .iter()
                .any(|c| matches!(c, SimCommand::Move { .. })),
            chases,
            "{suppression}"
        );
        obs.enemies[0].z = 9.0;
        assert!(
            think(&obs)
                .iter()
                .any(|c| matches!(c, SimCommand::ThrowAtGrenade { .. })),
            "{suppression}"
        );
    }
}

#[test]
fn bug316_a_suppressed_squad_waits_a_strike_out_at_its_exit() {
    for (suppression, waits) in [(0.0, false), (0.25, true)] {
        let (mut obs, id) = tank_view(&[]);
        let mut st = crate::ai_danger_avoidance::AiM66::default();
        let mut think = |obs: &PlayerObservation| {
            let mut cmds = vec![SimCommand::AttackMove {
                squad_id: id,
                x: -60.0,
                z: 0.0,
            }];
            crate::ai_danger_avoidance::orders(&mut st, obs, &mut cmds, |_| false);
            cmds
        };
        obs.m66.artillery = vec![crate::ai_observed_dangers::ArtilleryZone {
            x: -4.0,
            z: 0.0,
            radius: 10.0,
            secs_left: 10.0,
                    unmarked: None,
        }];
        let out = think(&obs);
        let [SimCommand::Move { x, z, .. }] = out[..] else {
            panic!("{out:?}")
        };
        // At its exit, with the strike's outline gone for a moment.
        obs.tick += 24;
        obs.m66.artillery.clear();
        let me = obs.own_squads.iter_mut().find(|s| s.id == id).unwrap();
        (me.x, me.z, me.suppression) = (x, z, suppression);
        assert_eq!(think(&obs).is_empty(), waits, "{suppression}");
        obs.tick += 80;
        assert_eq!(think(&obs).len(), 1, "the strike is over");
    }
}

#[test]
fn bug317_an_attack_move_does_not_start_and_stop_at_the_edge_of_its_range() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::UsForces, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    // The tank shoots farther than it sees: somebody spots for it (BUG-530).
    let spotter = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id, foe, spotter]);
    put(&mut w, id, 0.0, -40.0);
    let range = w.squads[&id].vet_weapon_range_far();
    put(&mut w, spotter, 12.0, range - 40.0);
    let at = |w: &mut SimWorld, d: f32| {
        let (x, z) = (w.squads[&id].x, w.squads[&id].z);
        let s = w.squads.get_mut(&foe).unwrap();
        (s.x, s.z) = (x, z + d);
    };
    w.apply_commands(
        0,
        &[SimCommand::AttackMove {
            squad_id: id,
            x: 0.0,
            z: 60.0,
        }],
    );
    assert!(w.squads[&id].target_pos.is_some());
    // In range one tick, half a metre out of it for the next two.
    for t in 0..24 {
        at(&mut w, if t % 3 == 0 { range - 0.5 } else { range + 0.5 });
        w.prepare_special_orders();
        assert!(w.squads[&id].target_pos.is_none(), "tick {t}: drove on");
        w.tick += 1;
    }
    // Really gone: it drives on a second later.
    for _ in 0..crate::ai_observed_team::ATTACK_HOLD_TICKS {
        at(&mut w, range + 20.0);
        w.prepare_special_orders();
        w.tick += 1;
    }
    assert!(w.squads[&id].target_pos.is_some());
}

#[test]
fn bug318_a_goal_in_blocked_ground_is_left_for_open_ground_on_a_map_with_fences() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "conscript_squad_mp", 0.0, -40.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    // One fence far away is enough for men to plan from their own side of a wall.
    w.nav.set_foot_walls(vec![crate::pathing::FootWall {
        entity_id: 77,
        x: 80.0,
        z: 80.0,
        tangent_x: 1.0,
        tangent_z: 0.0,
        half_len: 2.0,
        half_depth: 0.1,
        vaultable: true,
        breakable: true,
    }]);
    w.nav.set_obstacle_disc(0.0, -20.0, 4.0, true);
    for goal in [(0.0, -23.0), (-2.5, -21.5), (2.5, -19.0)] {
        assert!(
            w.nav
                .is_blocked_world_for(goal.0, goal.1, NavAgent::Infantry),
            "{goal:?}"
        );
        let path = w
            .nav
            .find_path_for(0.0, -40.0, goal.0, goal.1, NavAgent::Infantry);
        let end = *path.last().unwrap();
        assert!(
            !w.nav.is_blocked_world_for(end.0, end.1, NavAgent::Infantry),
            "{goal:?} ends at {end:?}"
        );
        assert!(
            dist_sq(end.0, end.1, goal.0, goal.1) < 6.0 * 6.0,
            "{goal:?} ends at {end:?}"
        );
    }
}

#[test]
fn bug316_nobody_just_out_of_a_strike_is_led_back_across_it() {
    let (mut obs, id) = tank_view(&[]);
    let mut st = crate::ai_danger_avoidance::AiM66::default();
    let mut think = |obs: &PlayerObservation, cmd: SimCommand| {
        let mut cmds = vec![cmd];
        crate::ai_danger_avoidance::orders(&mut st, obs, &mut cmds, |_| false);
        cmds
    };
    let beyond = || SimCommand::ReverseMove {
        squad_id: id,
        x: -60.0,
        z: 0.0,
    };
    obs.m66.artillery = vec![crate::ai_observed_dangers::ArtilleryZone {
        x: -4.0,
        z: 0.0,
        radius: 10.0,
        secs_left: 10.0,
                    unmarked: None,
    }];
    let out = think(&obs, beyond());
    let [SimCommand::Move { x, z, .. }] = out[..] else {
        panic!("{out:?}")
    };
    obs.tick += 24;
    let me = obs.own_squads.iter_mut().find(|s| s.id == id).unwrap();
    (me.x, me.z) = (x, z);
    assert!(
        think(&obs, beyond()).is_empty(),
        "straight back through the shells"
    );
    let aside = SimCommand::Move {
        squad_id: id,
        x: x + 30.0,
        z: z + 20.0,
        facing: None,
    };
    assert_eq!(think(&obs, aside).len(), 1, "any other way is open");
    obs.m66.artillery.clear();
    assert_eq!(think(&obs, beyond()).len(), 1, "the strike is over");
}

#[test]
fn bug319_machine_gun_fire_suppresses_men_and_never_a_vehicle() {
    for (role, suppressed) in [
        (SquadRole::LineInfantry, true),
        (SquadRole::ScoutVehicle, false),
    ] {
        let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Wehrmacht, Faction::Soviet);
        let id = w.spawn_squad(0, role).unwrap();
        let gun = w.spawn_squad(1, SquadRole::MachineGun).unwrap();
        vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id, gun]);
        put(&mut w, id, 0.0, 0.0);
        put(&mut w, gun, 0.0, 25.0);
        let hp = w.squads[&id].model_hps.clone();
        let mut worst = 0.0f32;
        for _ in 0..15 * SIM_TICK_HZ {
            w.squads.get_mut(&id).unwrap().model_hps.clone_from(&hp);
            w.squads.get_mut(&gun).unwrap().facing_yaw = std::f32::consts::PI;
            w.step();
            worst = worst.max(w.squads[&id].suppression);
        }
        assert!(
            w.squads[&id].last_damaged_tick.is_some(),
            "{role:?}: the gun never hit it"
        );
        assert_eq!(worst > 0.2, suppressed, "{role:?}: {worst}");
    }
}

#[test]
fn bug320_a_squad_between_a_flag_and_a_wall_follows_the_rim() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::British, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "tommy_squad_mp", 0.0, -40.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    let flag = (0.0f32, -40.0f32);
    w.nav.set_foot_walls(vec![crate::pathing::FootWall {
        entity_id: 77,
        x: flag.0 - 2.28,
        z: flag.1 - 2.1,
        tangent_x: -0.88,
        tangent_z: 0.475,
        half_len: 2.59,
        half_depth: 0.64,
        vaultable: true,
        breakable: true,
    }]);
    put(&mut w, id, flag.0 - 1.9, flag.1 - 1.11);
    let (tx, tz) = (flag.0 - 2.34, flag.1 + 2.05);
    let discs = [(flag.0, flag.1, 1.0)];
    let nav = w.nav.clone();
    let sq = w.squads.get_mut(&id).unwrap();
    let mut left = dist_sq(sq.x, sq.z, tx, tz).sqrt();
    for step in 0..12 {
        let (dx, dz) = ((tx - sq.x) / left, (tz - sq.z) / left);
        let len = left.min(0.625);
        assert!(
            try_slide_commit(
                sq,
                &nav,
                &discs,
                sq.x + dx * len,
                sq.z + dz * len,
                tx,
                tz,
                dx,
                dz
            ),
            "step {step}"
        );
        let now = dist_sq(sq.x, sq.z, tx, tz).sqrt();
        assert!(now < left, "step {step}: {now:.2} m left");
        left = now;
        if left < 0.1 {
            return;
        }
    }
    panic!("{left:.2} m left");
}

#[test]
fn bug315_a_suppressed_squad_goes_off_to_clear_no_mine() {
    for (suppression, goes) in [(0.0, true), (0.3, false)] {
        let (mut obs, id) = tank_view(&[]);
        obs.m60.sweepers = vec![id];
        obs.m60.known_mines = vec![crate::ai_observed_field::ObservedMine {
            id: 5,
            x: 30.0,
            z: 20.0,
            trigger_radius: 3.0,
        }];
        obs.own_squads
            .iter_mut()
            .find(|s| s.id == id)
            .unwrap()
            .suppression = suppression;
        let mut cmds = Vec::new();
        crate::ai_snares_and_mines::orders(&mut crate::ai_snares_and_mines::AiM60::default(), &obs, true, &mut cmds);
        assert_eq!(
            cmds.iter().any(|c| matches!(c, SimCommand::Move { .. })),
            goes,
            "{suppression}: {cmds:?}"
        );
    }
}

#[test]
fn bug321_a_squad_between_a_strafe_and_a_strike_takes_one_way_out() {
    let lane = crate::ai_observed_enemies::StrafeLane {
        a: (0.0, -60.0),
        b: (0.0, 60.0),
        half_width: 8.0,
        secs_left: 8.0,
    };
    // The strike lies where the straight way out of the lane ends.
    let strike = crate::ai_observed_dangers::ArtilleryZone {
        x: 20.0,
        z: 0.0,
        radius: 10.0,
        secs_left: 10.0,
                    unmarked: None,
    };
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::RocketArtillery).unwrap();
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    let mut obs = w.observe(0);
    obs.placement_obstacles.clear();
    obs.m66.anti_tank.clear();
    obs.enemies.clear();
    obs.m68b.strafe_lanes = vec![lane];
    obs.m66.artillery = vec![strike];
    let (mut m66, mut m68b) = (
        crate::ai_danger_avoidance::AiM66::default(),
        crate::ai_elite_micro::AiM68b::default(),
    );
    let (mut at, mut goals) = ((4.0f32, 0.0f32), Vec::<(f32, f32)>::new());
    for _ in 0..16 {
        let me = obs.own_squads.iter_mut().find(|s| s.id == id).unwrap();
        (me.x, me.z) = at;
        let mut cmds = Vec::new();
        crate::ai_danger_avoidance::orders(&mut m66, &obs, &mut cmds, |id| m68b.escaping(id));
        crate::ai_elite_micro::strafe_escape(&mut m68b, &obs, &mut cmds);
        for c in &cmds {
            let SimCommand::Move { x, z, .. } = *c else {
                continue;
            };
            assert!(
                !strike.covers(x, z, crate::ai_danger_avoidance::ARTILLERY_MARGIN_M),
                "({x:.1}, {z:.1}) is under the shells"
            );
            if goals.last() != Some(&(x, z)) {
                goals.push((x, z));
            }
        }
        if let Some(&(x, z)) = goals.last() {
            let d = dist_sq(at.0, at.1, x, z).sqrt();
            let t = (2.0 / d.max(0.01)).min(1.0);
            at = (at.0 + (x - at.0) * t, at.1 + (z - at.1) * t);
        }
        obs.tick += 4;
    }
    assert_eq!(goals.len(), 1, "{goals:?}");
    assert!(
        !lane.covers(at.0, at.1, 0.0) && !strike.covers(at.0, at.1, 0.0),
        "ended at {at:?}"
    );
}

#[test]
fn bug322_an_armored_car_is_out_of_a_strike_in_seconds() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::British, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "aec_armoured_car_squad_mp", 0.0, 0.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    put(&mut w, id, 0.0, 0.0);
    // The near edge is at the car's side.
    let strike = crate::ai_observed_dangers::ArtilleryZone {
        x: -10.0,
        z: 0.0,
        radius: 10.0,
        secs_left: 10.0,
                    unmarked: None,
    };
    let mut obs = w.observe(0);
    obs.m66.artillery = vec![strike];
    obs.m66.anti_tank.clear();
    obs.enemies.clear();
    let mut cmds = Vec::new();
    crate::ai_danger_avoidance::orders(
        &mut crate::ai_danger_avoidance::AiM66::default(),
        &obs,
        &mut cmds,
        |_| false,
    );
    assert!(matches!(cmds[..], [SimCommand::Move { .. }]), "{cmds:?}");
    w.apply_commands(0, &cmds);
    let (mut out, mut turning) = (None, 0);
    for t in 0..12 * SIM_TICK_HZ {
        w.step();
        let s = &w.squads[&id];
        turning += u32::from(s.hull_pivoting);
        if out.is_none() && !strike.covers(s.x, s.z, crate::ai_danger_avoidance::ARTILLERY_MARGIN_M) {
            out = Some(t);
        }
    }
    assert!(out.is_some_and(|t| t < 4 * SIM_TICK_HZ), "{out:?}");
    assert!(
        turning < 2 * SIM_TICK_HZ,
        "{turning} ticks of backing and filling"
    );
}

#[test]
fn bug323_a_squad_in_a_narrow_lane_between_two_walls_follows_them_out() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Wehrmacht, Faction::Soviet);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "mg34_heavy_machine_gun_squad_mp", 0.0, -40.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    // The two walls either side of the crew on City 17, the crew at (0, -40).
    let wall = |entity_id, x: f32, z: f32, half_len, half_depth| crate::pathing::FootWall {
        entity_id,
        x,
        z: z - 40.0,
        tangent_x: 0.54,
        tangent_z: 0.8417,
        half_len,
        half_depth,
        vaultable: false,
        breakable: false,
    };
    w.nav.set_foot_walls(vec![
        wall(1, -2.17, 0.7, 3.0, 1.6),
        wall(2, 2.04, 0.6, 3.01, 0.98),
    ]);
    put(&mut w, id, 0.0, -40.0);
    let (tx, tz) = (-1.33, -43.36);
    let nav = w.nav.clone();
    let sq = w.squads.get_mut(&id).unwrap();
    assert!(
        !nav.is_blocked_world_for(sq.x, sq.z, NavAgent::Infantry),
        "the crew stands in the open"
    );
    let mut left = dist_sq(sq.x, sq.z, tx, tz).sqrt();
    for step in 0..12 {
        let (dx, dz) = ((tx - sq.x) / left, (tz - sq.z) / left);
        let len = left.min(0.625);
        assert!(
            try_slide_commit(
                sq,
                &nav,
                &[],
                sq.x + dx * len,
                sq.z + dz * len,
                tx,
                tz,
                dx,
                dz
            ),
            "step {step}"
        );
        assert!(
            !nav.is_blocked_world_for(sq.x, sq.z, NavAgent::Infantry),
            "step {step}: in a wall"
        );
        let now = dist_sq(sq.x, sq.z, tx, tz).sqrt();
        assert!(now < left, "step {step}: {now:.2} m left");
        left = now;
        if left < 0.1 {
            return;
        }
    }
    panic!("{left:.2} m left");
}

#[test]
fn bug324_a_squad_crawling_the_last_metres_to_its_goal_gets_there_first() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::British, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "tommy_squad_mp", 0.0, 0.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    let sent = |w: &SimWorld, change: fn(&mut PlayerObservation)| {
        let mut obs = w.observe(0);
        change(&mut obs);
        let mut cmds = vec![SimCommand::Move {
            squad_id: id,
            x: -60.0,
            z: 0.0,
            facing: None,
        }];
        crate::ai_team_lanes::AiM71::default().hold_course(&obs, &mut cmds, |_| false);
        !cmds.is_empty()
    };
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.target_pos, sq.cur_speed) = (Some((3.0, 0.0)), 0.6);
    assert!(!sent(&w, |_| ()), "3 m to go through the wire");
    assert!(
        sent(&w, |o| o.own_squads[0].in_combat = true),
        "a squad in a fight takes every order"
    );
    w.squads.get_mut(&id).unwrap().cur_speed = 3.0;
    assert!(sent(&w, |_| ()), "a squad at a run turns round at once");
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.target_pos, sq.cur_speed) = (Some((30.0, 0.0)), 0.6);
    assert!(sent(&w, |_| ()), "a long way to go");
}

#[test]
fn bug325_the_same_attack_move_again_does_not_turn_a_squad_from_the_enemy_it_closes_on() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "shock_troops_mp", 0.0, 0.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id, foe]);
    put(&mut w, id, 0.0, 0.0);
    put(&mut w, foe, 0.0, 25.0);
    let again = SimCommand::AttackMove {
        squad_id: id,
        x: 0.0,
        z: -60.0,
    };
    w.apply_commands(0, std::slice::from_ref(&again));
    let hp = [id, foe].map(|s| (s, w.squads[&s].model_hps.clone()));
    let mut last = f32::INFINITY;
    for t in 0..5 * SIM_TICK_HZ {
        for (s, hp) in &hp {
            let s = w.squads.get_mut(s).unwrap();
            s.model_hps.clone_from(hp);
            (s.models, s.suppression) = (hp.len() as u32, 0.0);
        }
        if t % 4 == 0 {
            w.apply_commands(0, std::slice::from_ref(&again));
        }
        w.step();
        let (s, f) = (&w.squads[&id], &w.squads[&foe]);
        let d = dist_sq(s.x, s.z, f.x, f.z).sqrt();
        // The first half second may still go down the road.
        assert!(
            t < 8 || d <= last + 0.05,
            "tick {t}: {d:.2} m after {last:.2} m"
        );
        last = d;
    }
    assert!(last < 22.0, "still {last:.1} m off");
    // Another goal is another order.
    w.apply_commands(
        0,
        &[SimCommand::AttackMove {
            squad_id: id,
            x: 30.0,
            z: -60.0,
        }],
    );
    assert!(matches!(w.squads[&id].order, OrderKind::AttackMove { x, .. } if x == 30.0));
}

#[test]
fn bug327_a_gun_just_out_of_a_strafing_lane_is_not_led_back_across_it() {
    let lane = crate::ai_observed_enemies::StrafeLane {
        a: (0.0, -60.0),
        b: (0.0, 60.0),
        half_width: 8.0,
        secs_left: 8.0,
    };
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::RocketArtillery).unwrap();
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    put(&mut w, id, 10.0, 0.0);
    let mut obs = w.observe(0);
    obs.enemies.clear();
    obs.m68b.recon.clear();
    obs.m68b.strafe_lanes = vec![lane];
    let mut st = crate::ai_elite_micro::AiM68b::default();
    let mut think = |obs: &PlayerObservation, x: f32| {
        let mut cmds = vec![SimCommand::ReverseMove {
            squad_id: id,
            x,
            z: 5.0,
        }];
        crate::ai_elite_micro::strafe_escape(&mut st, obs, &mut cmds);
        cmds
    };
    let out = think(&obs, -30.0);
    let [SimCommand::Move { x, z, .. }] = out[..] else {
        panic!("{out:?}")
    };
    assert!(x >= 18.0, "{x}");
    obs.tick += 24;
    (obs.own_squads[0].x, obs.own_squads[0].z) = (x, z);
    assert!(think(&obs, -30.0).is_empty(), "back across the lane");
    assert_eq!(think(&obs, 50.0).len(), 1, "any other way is open");
    obs.m68b.strafe_lanes.clear();
    assert_eq!(think(&obs, -30.0).len(), 1, "the plane is gone");
}

#[test]
fn bug328_a_car_backs_off_for_a_while_before_it_drives_on() {
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::British, Faction::Wehrmacht);
    let id = vehicles::bulletins_and_crush_tests::field(&mut w, 0, "aec_armoured_car_squad_mp", 0.0, 0.0);
    vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[id]);
    let mut obs = w.observe(0);
    assert_eq!(obs.m71.wheeled, [id]);
    let mut st = crate::ai_team_lanes::AiM71::default();
    let back = SimCommand::ReverseMove {
        squad_id: id,
        x: 0.0,
        z: -30.0,
    };
    let on = SimCommand::Move {
        squad_id: id,
        x: 0.0,
        z: 40.0,
        facing: None,
    };
    let mut think = |obs: &PlayerObservation, cmd: &SimCommand, urgent: bool| {
        let mut cmds = vec![cmd.clone()];
        st.hold_course(obs, &mut cmds, |_| urgent);
        !cmds.is_empty()
    };
    assert!(think(&obs, &back, false));
    (obs.own_squads[0].order, obs.own_squads[0].idle) =
        (OrderKind::ReverseMove { x: 0.0, z: -30.0 }, false);
    obs.tick += 20;
    assert!(!think(&obs, &on, false), "still backing off");
    assert!(think(&obs, &on, true), "out of a strike at once");
    assert!(think(&obs, &back, false), "further back is fine");
    obs.own_squads[0].idle = true;
    assert!(think(&obs, &on, false), "it is where it was sent");
    obs.own_squads[0].idle = false;
    obs.tick += 40;
    assert!(think(&obs, &on, false), "5 s are over");
}
