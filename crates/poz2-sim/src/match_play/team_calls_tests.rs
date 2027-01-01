//! #151: an AI teammate does what a player's Attack, Defend and Capture pings ask of it, carries
//! itself as it is asked to, and everybody in the match sees the same.
use super::tactical_pings::TacticalPingKind as Kind;
use super::team_calls::*;
use crate::ai::TacticalAiController;
use crate::*;
use poz2_map::portable_math::PortableMath;

/// Player 0 (a person) and player 1 (a computer) against two computers.
fn world() -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 151,
            players: vec![
                (0, Faction::Soviet),
                (0, Faction::UsForces),
                (1, Faction::Wehrmacht),
                (1, Faction::Okw),
            ],
        },
    );
    w.set_computer_players([1, 2, 3]);
    for p in &mut w.players {
        p.popcap_max = 200;
    }
    w
}

/// `roles` for player `owner`, standing round `at`.
fn field(w: &mut SimWorld, owner: PlayerId, roles: &[SquadRole], at: (f32, f32)) -> Vec<SquadId> {
    roles
        .iter()
        .enumerate()
        .map(|(k, role)| {
            let id = w.spawn_squad(owner, *role).unwrap();
            let (x, z) = fan_out_slot(at.0, at.1, k as u32, 8.0);
            let s = w.squads.get_mut(&id).unwrap();
            (s.x, s.z, s.target_pos) = (x, z, None);
            s.waypoints.clear();
            id
        })
        .collect()
}

fn ping(w: &mut SimWorld, by: PlayerId, kind: Kind, x: f32, z: f32) {
    w.apply_commands(by, &[SimCommand::TacticalPing { kind, x, z }]);
}

/// Let the AI of player 1 play `secs`, and return what it ordered.
fn play(w: &mut SimWorld, ai: &mut TacticalAiController, secs: u64) -> Vec<SimCommand> {
    let mut all = Vec::new();
    for _ in 0..secs * u64::from(SIM_TICK_HZ) {
        if w.tick.is_multiple_of(4) {
            let cmds = ai.decide(&w.observe(1));
            w.apply_commands(1, &cmds);
            all.extend(cmds);
        }
        w.step();
    }
    all
}

fn away(w: &SimWorld, id: SquadId, at: (f32, f32)) -> f32 {
    w.squads.get(&id).map_or(f32::MAX, |s| dist_sq(s.x, s.z, at.0, at.1).sqrt())
}

const ARMY: [SquadRole; 6] = [
    SquadRole::LineInfantry,
    SquadRole::LineInfantry,
    SquadRole::LineInfantry,
    SquadRole::MachineGun,
    SquadRole::AtGun,
    SquadRole::LightTank,
];

/// A spot within a minute's walk of the base with no flag near it, so nobody goes there on his own.
fn quiet_spot(w: &SimWorld) -> (f32, f32) {
    let (hx, hz) = (w.players[1].hq_x, w.players[1].hq_z);
    (0..400)
        .map(|k| ((k % 20) as f32 * 8.0 - 76.0, (k / 20) as f32 * 8.0 - 76.0))
        .filter(|(x, z)| x.abs() < w.playable_width * 0.5 - 12.0 && z.abs() < w.playable_height * 0.5 - 12.0)
        .filter(|(x, z)| (55.0 * 55.0..100.0 * 100.0).contains(&dist_sq(*x, *z, hx, hz)))
        .max_by(|a, b| {
            let gap = |p: &(f32, f32)| {
                (w.points.iter().map(|pt| dist_sq(pt.x, pt.z, p.0, p.1))).fold(f32::MAX, f32::min)
            };
            gap(a).total_cmp(&gap(b))
        })
        .unwrap()
}

#[test]
fn an_attack_ping_brings_a_strike_group() {
    let run = |called: bool| {
        let mut w = world();
        let hq = (w.players[1].hq_x, w.players[1].hq_z);
        let squads = field(&mut w, 1, &ARMY, hq);
        let at = quiet_spot(&w);
        if called {
            ping(&mut w, 0, Kind::Attack, at.0, at.1);
        }
        let mut ai = TacticalAiController::new("mate", 0.8);
        play(&mut w, &mut ai, 45);
        squads.iter().filter(|id| away(&w, **id, at) <= 32.0).count()
    };
    let (without, with) = (run(false), run(true));
    assert!(with >= 2 && with > without, "{with} squads came, {without} go there anyway");
}

#[test]
fn a_defend_ping_posts_infantry_and_guns_that_look_at_the_enemy() {
    let mut w = world();
    let hq = (w.players[1].hq_x, w.players[1].hq_z);
    let squads = field(&mut w, 1, &ARMY, hq);
    let at = quiet_spot(&w);
    ping(&mut w, 0, Kind::Defend, at.0, at.1);
    let mut ai = TacticalAiController::new("mate", 0.8);
    let orders = play(&mut w, &mut ai, 60);
    let on_it = ai.call.members();
    let roles: Vec<SquadRole> = on_it.iter().map(|id| w.squads[id].role).collect();
    assert!(roles.contains(&SquadRole::MachineGun) && roles.contains(&SquadRole::AtGun), "{roles:?}");
    assert!(roles.iter().all(|r| !r.is_vehicle()), "tanks are not tied down: {roles:?}");
    for id in &on_it {
        assert!(away(&w, *id, at) <= 32.0, "{:?} is {} m off", w.squads[id].role, away(&w, *id, at));
    }
    // Every post looks toward the enemy's side.
    let faced = orders.iter().filter_map(|c| match c {
        SimCommand::Move { squad_id, x, z, facing: Some(f) }
            if on_it.contains(squad_id) && dist_sq(*x, *z, at.0, at.1) <= 20.0 * 20.0 => Some(*f),
        _ => None,
    });
    let foes: Vec<(f32, f32)> = w.players.iter().filter(|p| p.team == 1).map(|p| (p.hq_x, p.hq_z)).collect();
    let mut posts = 0;
    for yaw in faced {
        posts += 1;
        let best = foes
            .iter()
            .map(|f| wrap_angle((f.0 - at.0).patan2(f.1 - at.1) - yaw).abs())
            .fold(f32::MAX, f32::min);
        assert!(best < 0.6, "a post looks {best} rad past the enemy");
    }
    assert!(posts >= on_it.len().min(3), "{posts} posts");
    assert!(on_it.len() <= 4 && on_it.len() < squads.len(), "some stay free");
}

#[test]
fn a_capture_ping_takes_the_nearest_open_point_and_ends_there() {
    let mut w = world();
    let hq = (w.players[1].hq_x, w.players[1].hq_z);
    field(&mut w, 1, &ARMY, hq);
    // The point farthest from the AI's base, which it would take last.
    let (id, at) = (w.points.iter())
        .max_by(|a, b| dist_sq(a.x, a.z, hq.0, hq.1).total_cmp(&dist_sq(b.x, b.z, hq.0, hq.1)))
        .map(|p| (p.id, (p.x, p.z)))
        .unwrap();
    ping(&mut w, 0, Kind::Capture, at.0 + 3.0, at.1 - 2.0);
    let mut ai = TacticalAiController::new("mate", 0.8);
    let first = play(&mut w, &mut ai, 1);
    assert!(
        first.iter().any(|c| matches!(c, SimCommand::Capture { point_id, .. } if *point_id == id)),
        "{first:?}"
    );
    assert!(!ai.call.members().is_empty());
    // Ours: the squads are free again, and the call is over although it has not lapsed.
    let p = w.points.iter_mut().find(|p| p.id == id).unwrap();
    (p.owner_team, p.capture_progress) = (Some(0), 1.0);
    play(&mut w, &mut ai, 1);
    assert!(ai.call.members().is_empty());
}

#[test]
fn a_call_lapses_and_a_newer_one_takes_its_place() {
    let mut w = world();
    let hq = (w.players[1].hq_x, w.players[1].hq_z);
    field(&mut w, 1, &ARMY, hq);
    let mut ai = TacticalAiController::new("mate", 0.8);
    ping(&mut w, 0, Kind::Attack, 20.0, 0.0);
    play(&mut w, &mut ai, 2);
    assert!(!ai.call.members().is_empty());
    ping(&mut w, 0, Kind::Defend, -20.0, 0.0);
    let calls = w.observe(1).team_orders.calls;
    assert_eq!(calls.len(), 1, "one call a player");
    assert_eq!((calls[0].kind, calls[0].x), (Kind::Defend, -20.0));
    for _ in 0..TEAM_CALL_TICKS {
        w.step();
    }
    assert!(w.observe(1).team_orders.calls.is_empty());
    play(&mut w, &mut ai, 1);
    assert!(ai.call.members().is_empty());
}

#[test]
fn a_squad_that_runs_for_its_life_is_left_to_it() {
    let mut w = world();
    let hq = (w.players[1].hq_x, w.players[1].hq_z);
    let squads = field(&mut w, 1, &[SquadRole::LineInfantry; 3], (hq.0 * 0.4, hq.1 * 0.4));
    ping(&mut w, 0, Kind::Attack, 0.0, 0.0);
    let mut ai = TacticalAiController::new("mate", 0.8);
    play(&mut w, &mut ai, 1);
    let on_it = ai.call.members();
    assert!(!on_it.is_empty() && on_it.iter().all(|id| squads.contains(id)));
    w.apply_commands(1, &[SimCommand::Retreat { squad_id: on_it[0] }]);
    let orders = play(&mut w, &mut ai, 1);
    assert!(w.squads[&on_it[0]].retreating);
    assert!(!ai.call.members().contains(&on_it[0]));
    assert!(!orders.iter().any(|c| c.squad_id() == Some(on_it[0]) && matches!(c, SimCommand::AttackMove { .. })));
}

#[test]
fn only_a_persons_call_reaches_the_ai_of_his_own_team() {
    let mut w = world();
    for p in 1..4 {
        let hq = (w.players[p].hq_x, w.players[p].hq_z);
        field(&mut w, p as u8, &ARMY, hq);
    }
    // Classic, Danger and Need Help pings ask for nothing, and a computer's ping is no call.
    for (by, kind) in [(0, Kind::Default), (0, Kind::Danger), (0, Kind::NeedHelp), (2, Kind::Attack)] {
        ping(&mut w, by, kind, 0.0, 0.0);
    }
    w.step();
    assert!((0..4).all(|p| w.observe(p).team_orders.calls.is_empty()));
    assert_eq!(w.call_answers(0).count() + w.call_answers(1).count(), 0);

    for _ in 0..50 {
        w.step();
    }
    ping(&mut w, 0, Kind::Attack, 0.0, 0.0);
    assert_eq!(w.observe(1).team_orders.calls.len(), 1);
    assert_eq!(w.observe(1).team_orders.people, [0]);
    assert!(w.observe(0).team_orders.calls.is_empty(), "nobody calls himself");
    assert!(w.observe(2).team_orders.calls.is_empty(), "the other team hears nothing");

    // The AI that holds an absent player's army is a teammate like any other.
    w.set_computer_players([2, 3]);
    assert!(w.observe(1).team_orders.people == [0] && !w.is_ai_played(1));
    w.set_ai_takeover(1, true);
    assert!(w.is_ai_played(1));
    assert!(w.observe(0).team_orders.people.is_empty());
}

#[test]
fn answers_come_from_one_ai_and_not_too_often() {
    let mut w = world();
    let answers = |w: &mut SimWorld, kind| {
        ping(w, 0, kind, 0.0, 0.0);
        w.step();
        w.call_answers(0).map(|a| (a.player, a.caller, a.kind)).collect::<Vec<_>>()
    };
    w.squads.clear();
    assert!(answers(&mut w, Kind::Attack).is_empty(), "nobody to send, nothing promised");
    let hq = (w.players[1].hq_x, w.players[1].hq_z);
    field(&mut w, 1, &[SquadRole::MachineGun], hq);
    assert!(answers(&mut w, Kind::Attack).is_empty(), "a machine gun does not storm");
    assert_eq!(answers(&mut w, Kind::Defend), [(1, 0, Kind::Defend)]);
    w.step();
    assert_eq!(w.call_answers(0).count(), 0, "shown once");
    for _ in 0..6 * SIM_TICK_HZ {
        w.step();
    }
    assert!(answers(&mut w, Kind::Defend).is_empty(), "too soon");
    assert_eq!(w.observe(1).team_orders.calls.len(), 1, "but the AI has heard it");
    for _ in 0..CALL_ANSWER_GAP_TICKS {
        w.step();
    }
    assert_eq!(answers(&mut w, Kind::Defend).len(), 1);
    assert_eq!(w.call_answers(1).count(), 0, "the enemy does not listen in");
}

#[test]
fn a_teammate_sets_the_stance_and_the_ai_weighs_things_by_it() {
    let mut w = world();
    let set = |w: &mut SimWorld, by, player, stance| {
        w.apply_commands(by, &[SimCommand::SetAiStance { player, stance }]);
        w.ai_stance(player)
    };
    assert_eq!(w.ai_stance(1), AiStance::Balanced);
    assert_eq!(set(&mut w, 0, 1, AiStance::Aggressive), AiStance::Aggressive);
    assert_eq!(set(&mut w, 0, 2, AiStance::Defensive), AiStance::Balanced, "not the enemy's");
    assert_eq!(set(&mut w, 2, 3, AiStance::Defensive), AiStance::Balanced, "not by a computer");
    assert_eq!(set(&mut w, 0, 9, AiStance::Defensive), AiStance::Balanced, "nobody there");

    let hq = (w.players[1].hq_x, w.players[1].hq_z);
    field(&mut w, 1, &ARMY, hq);
    let mut by_the_base = w.points[0].clone();
    by_the_base.id = w.points.iter().map(|p| p.id).max().unwrap() + 1;
    (by_the_base.x, by_the_base.z) = (hq.0 * 0.9, hq.1 * 0.9);
    w.points.push(by_the_base);
    let far = (w.points.iter())
        .max_by(|a, b| dist_sq(a.x, a.z, hq.0, hq.1).total_cmp(&dist_sq(b.x, b.z, hq.0, hq.1)))
        .map(|p| (p.x, p.z))
        .unwrap();
    w.squads.retain(|_, s| s.owner != 0);
    field(&mut w, 0, &[SquadRole::LineInfantry], far);
    let weighs = |w: &mut SimWorld, stance| {
        set(w, 0, 1, stance);
        let mut ai = TacticalAiController::new("mate", 0.8);
        ai.decide(&w.observe(1));
        (ai.m85.posture, ai.m85.leans.clone())
    };
    let (plain, no_lean) = weighs(&mut w, AiStance::Balanced);
    let (bold, _) = weighs(&mut w, AiStance::Aggressive);
    let (wary, _) = weighs(&mut w, AiStance::Defensive);
    assert!(bold.bold > plain.bold && plain.bold > wary.bold);
    assert!(bold.careful < plain.careful && plain.careful < wary.careful);
    assert!(bold.guard < plain.guard && plain.guard < wary.guard);
    let (_, lean) = weighs(&mut w, AiStance::SupportPlayer);
    let points = w.observe(1).points;
    let at = |want: (f32, f32)| points.iter().position(|p| (p.x, p.z) == want).unwrap();
    let home = (points.iter())
        .min_by(|a, b| dist_sq(a.x, a.z, hq.0, hq.1).total_cmp(&dist_sq(b.x, b.z, hq.0, hq.1)))
        .map(|p| (p.x, p.z))
        .unwrap();
    assert!(lean[at(far)] > lean[at(home)], "{lean:?}");
    assert!(no_lean.iter().all(|l| *l == 1.0));
}

#[test]
fn calls_and_stances_are_match_state() {
    let hashes = |calls: bool| {
        let mut w = world();
        for p in 1..4 {
            let hq = (w.players[p].hq_x, w.players[p].hq_z);
            field(&mut w, p as u8, &ARMY, hq);
        }
        let mut ais: Vec<_> = (0..4).map(|p| TacticalAiController::new(format!("AI {p}"), 0.8)).collect();
        let mut out = Vec::new();
        for _ in 0..30 * SIM_TICK_HZ {
            if calls && w.tick == 20 {
                ping(&mut w, 0, Kind::Attack, 10.0, 10.0);
                w.apply_commands(0, &[SimCommand::SetAiStance { player: 1, stance: AiStance::SupportPlayer }]);
            }
            let thinks = w.tick.is_multiple_of(4);
            for p in (1..4).filter(|_| thinks) {
                let cmds = ais[p].decide(&w.observe(p as u8));
                w.apply_commands(p as u8, &cmds);
            }
            // A peer that joins now goes on from the same state.
            if w.tick == 24 {
                let back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
                assert_eq!(back.state_hash(), w.state_hash());
                assert_eq!(back.ai_stance(1), w.ai_stance(1));
                assert_eq!(back.observe(1).team_orders.calls, w.observe(1).team_orders.calls);
                w = back;
            }
            w.step();
            out.push(w.state_hash());
        }
        out
    };
    let (a, b, without) = (hashes(true), hashes(true), hashes(false));
    assert_eq!(a, b);
    assert_eq!(a[..20], without[..20]);
    assert_ne!(a[21], without[21], "the state knows of the call");
}

#[test]
fn a_server_of_before_is_sent_only_what_it_reads() {
    let at = |kind| SimCommand::TacticalPing { kind, x: 1.0, z: 2.0 };
    let kind_sent = |kind| match at(kind).for_older_server() {
        Some(SimCommand::TacticalPing { kind, x, z }) if (x, z) == (1.0, 2.0) => kind,
        other => panic!("{other:?}"),
    };
    assert_eq!(kind_sent(Kind::Capture), Kind::Default);
    assert_eq!(kind_sent(Kind::Attack), Kind::Attack);
    let stance = SimCommand::SetAiStance { player: 1, stance: AiStance::Aggressive };
    assert!(stance.clone().for_older_server().is_none());
    // Neither takes an army back from the AI.
    assert!(!stance.is_manual_gameplay() && !at(Kind::Capture).is_manual_gameplay());
}
