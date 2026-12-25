//! Auto-Reinforce, Auto-Repair and the host rule that forbids both.
use super::*;

fn world_with(rules: &MatchRules) -> SimWorld {
    let mut w = SimWorld::from_map_with_rules(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 87,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
        rules,
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.popcap_max = 500;
    }
    w.step();
    w
}

fn world() -> SimWorld {
    world_with(&MatchRules::default())
}

fn classic() -> MatchRules {
    MatchRules {
        qol_helpers_allowed: false,
        ..MatchRules::default()
    }
}

fn squad(w: &mut SimWorld, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(0, role).expect("spawned");
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    id
}

/// A Conscript squad beside player 0's headquarters with two of its men gone.
fn worn_squad(w: &mut SimWorld) -> SquadId {
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let id = squad(w, SquadRole::LineInfantry, hx + 14.0, hz);
    lose_men(w, id, 2);
    id
}

fn lose_men(w: &mut SimWorld, id: SquadId, men: u32) {
    let sq = w.squads.get_mut(&id).unwrap();
    sq.models -= men;
    sq.model_hps.truncate(sq.models as usize);
}

fn hurt(w: &mut SimWorld, tank: SquadId, hp: f32) {
    let t = w.squads.get_mut(&tank).unwrap();
    t.current_model_hp = hp;
    if let Some(last) = t.model_hps.last_mut() {
        *last = hp;
    }
}

fn steps(w: &mut SimWorld, n: usize) {
    for _ in 0..n {
        w.step();
    }
}

/// Engineers in the open and a damaged, parked tank `gap` metres away.
fn repair_scene(w: &mut SimWorld, gap: f32) -> (SquadId, SquadId) {
    let eng = squad(w, SquadRole::Pioneer, -40.0, -60.0);
    let tank = squad(w, SquadRole::LightTank, -40.0 + gap, -60.0);
    let half = w.squads[&tank].hp_per_model * 0.5;
    hurt(w, tank, half);
    (eng, tank)
}

const REINFORCE_ALL: SimCommand = SimCommand::SetAutoReinforceDefault { enabled: true };
const REPAIR_ALL: SimCommand = SimCommand::SetAutoRepairDefault { enabled: true };

#[test]
fn a_worn_squad_refills_by_itself_and_pays_the_button_price() {
    let mut by_hand = world();
    let mut auto = world();
    let a = worn_squad(&mut by_hand);
    let b = worn_squad(&mut auto);
    let full = auto.squads[&b].max_models;
    auto.apply_commands(0, &[REINFORCE_ALL]);
    by_hand.apply_commands(0, &[SimCommand::Reinforce { squad_id: a }]);
    by_hand.step();
    auto.step();
    assert_eq!(auto.squads[&b].reinforce_queue, 1, "one man at a time");
    assert!(
        (auto.players[0].resources.manpower - by_hand.players[0].resources.manpower).abs() < 0.01
    );
    steps(&mut auto, 400);
    assert_eq!(auto.squads[&b].models, full);
    assert_eq!(auto.squads[&b].reinforce_queue, 0, "and it stops when full");
}

#[test]
fn nothing_reinforces_until_a_player_asks_for_it() {
    let mut w = world();
    let id = worn_squad(&mut w);
    let men = w.squads[&id].models;
    steps(&mut w, 60);
    assert_eq!(w.squads[&id].models, men);
    assert_eq!(w.qol, qol::QolState::default());
}

#[test]
fn a_squads_own_setting_beats_its_players_default() {
    let mut w = world();
    let off = worn_squad(&mut w);
    let on = worn_squad(&mut w);
    w.apply_commands(
        0,
        &[
            REINFORCE_ALL,
            SimCommand::SetAutoReinforce { squad_id: off, enabled: false },
        ],
    );
    assert!(w.auto_reinforce_enabled(on) && !w.auto_reinforce_enabled(off));
    w.step();
    assert_eq!(w.squads[&off].reinforce_queue, 0);
    assert_eq!(w.squads[&on].reinforce_queue, 1);
    w.apply_commands(
        0,
        &[
            SimCommand::SetAutoReinforceDefault { enabled: false },
            SimCommand::SetAutoReinforce { squad_id: off, enabled: true },
        ],
    );
    assert!(!w.auto_reinforce_enabled(on) && w.auto_reinforce_enabled(off));
}

#[test]
fn auto_reinforce_waits_for_range_manpower_and_a_squad_that_can_take_men() {
    let mut w = world();
    let id = worn_squad(&mut w);
    w.apply_commands(0, &[REINFORCE_ALL]);
    let home = (w.squads[&id].x, w.squads[&id].z);
    let queued = |w: &mut SimWorld| {
        w.step_qol_helpers();
        let n = w.squads[&id].reinforce_queue;
        w.squads.get_mut(&id).unwrap().reinforce_queue = 0;
        n
    };

    gameplay_tests::place(&mut w, id, 0.0, -90.0);
    assert_eq!(queued(&mut w), 0, "out of reach of any reinforcement point");
    gameplay_tests::place(&mut w, id, home.0, home.1);

    w.players[0].resources.manpower = 1.0;
    assert_eq!(queued(&mut w), 0, "too poor");
    w.players[0].resources.manpower = 500.0;

    w.squads.get_mut(&id).unwrap().retreating = true;
    assert_eq!(queued(&mut w), 0, "on the run");
    w.squads.get_mut(&id).unwrap().retreating = false;

    w.squads.get_mut(&id).unwrap().suppression_status = SuppressionStatus::Pinned;
    assert_eq!(queued(&mut w), 0, "pinned");
    w.squads.get_mut(&id).unwrap().suppression_status = SuppressionStatus::default();

    assert_eq!(queued(&mut w), 1, "and refills once nothing is in the way");
}

#[test]
fn idle_engineers_walk_over_and_repair_a_damaged_vehicle() {
    let mut w = world();
    let (eng, tank) = repair_scene(&mut w, 16.0);
    let before = w.squads[&tank].current_model_hp;
    w.apply_commands(0, &[REPAIR_ALL]);
    w.step();
    assert_eq!(w.squads[&eng].order, OrderKind::RepairVehicle(tank));
    steps(&mut w, 200);
    assert!(w.squads[&tank].current_model_hp > before + 1.0);
}

#[test]
fn auto_repair_leaves_busy_fighting_and_distant_squads_alone() {
    let ordered = |change: &dyn Fn(&mut SimWorld, SquadId, SquadId)| {
        let mut w = world();
        let (eng, tank) = repair_scene(&mut w, 16.0);
        w.apply_commands(0, &[REPAIR_ALL]);
        change(&mut w, eng, tank);
        w.step_qol_helpers();
        w.squads[&eng].order == OrderKind::RepairVehicle(tank)
    };
    assert!(ordered(&|_, _, _| {}));
    assert!(!ordered(&|w, _, tank| gameplay_tests::place(w, tank, 40.0, -60.0)), "too far");
    assert!(!ordered(&|w, eng, _| {
        let t = w.tick;
        w.squads.get_mut(&eng).unwrap().last_combat_tick = Some(t);
    }), "engineers in combat");
    assert!(!ordered(&|w, _, tank| {
        let t = w.tick;
        w.squads.get_mut(&tank).unwrap().last_combat_tick = Some(t);
    }), "vehicle in combat");
    assert!(!ordered(&|w, eng, _| {
        w.squads.get_mut(&eng).unwrap().target_pos = Some((0.0, 0.0));
    }), "on the move");
    assert!(!ordered(&|w, eng, _| {
        w.squads.get_mut(&eng).unwrap().retreating = true;
    }), "retreating");
    assert!(!ordered(&|w, eng, _| {
        w.apply_commands(0, &[SimCommand::ToggleHoldPosition { squad_id: eng }]);
    }), "told to hold position");
    assert!(!ordered(&|w, eng, _| {
        w.apply_commands(0, &[SimCommand::SetAutoRepair { squad_id: eng, enabled: false }]);
    }), "turned off for this squad");
    assert!(!ordered(&|w, _, tank| {
        let full = w.squads[&tank].hp_per_model;
        hurt(w, tank, full);
    }), "nothing to mend");
}

#[test]
fn a_player_who_calls_engineers_off_a_vehicle_is_obeyed() {
    let mut w = world();
    let (eng, tank) = repair_scene(&mut w, 16.0);
    w.apply_commands(0, &[REPAIR_ALL]);
    w.step();
    assert_eq!(w.squads[&eng].order, OrderKind::RepairVehicle(tank));
    w.apply_commands(0, &[SimCommand::Stop { squad_id: eng }]);
    steps(&mut w, 40);
    assert_eq!(w.squads[&eng].order, OrderKind::None, "it does not go straight back");
    w.apply_commands(
        0,
        &[SimCommand::RepairVehicle { squad_id: eng, target_squad_id: tank }],
    );
    w.step();
    assert_eq!(w.squads[&eng].order, OrderKind::RepairVehicle(tank));
    assert!(w.qol.auto_repairing.is_empty(), "a repair by hand is not the helper's to end");
}

#[test]
fn auto_repair_stops_when_the_shooting_starts() {
    let mut w = world();
    let (eng, tank) = repair_scene(&mut w, 16.0);
    w.apply_commands(0, &[REPAIR_ALL]);
    w.step();
    let t = w.tick;
    w.squads.get_mut(&eng).unwrap().last_combat_tick = Some(t);
    w.step_qol_helpers();
    assert_ne!(w.squads[&eng].order, OrderKind::RepairVehicle(tank));
}

#[test]
fn a_host_who_forbids_the_helpers_overrules_every_player() {
    let mut w = world_with(&classic());
    let worn = worn_squad(&mut w);
    let (eng, _) = repair_scene(&mut w, 16.0);
    let men = w.squads[&worn].models;
    w.apply_commands(
        0,
        &[
            REINFORCE_ALL,
            REPAIR_ALL,
            SimCommand::SetAutoReinforce { squad_id: worn, enabled: true },
            SimCommand::SetAutoRepair { squad_id: eng, enabled: true },
        ],
    );
    assert_eq!(w.qol, qol::QolState::default(), "every command is refused");
    // Even state that got in some other way does nothing.
    w.qol.auto_reinforce_default.insert(0);
    w.qol.auto_repair_default.insert(0);
    assert!(!w.auto_reinforce_enabled(worn) && !w.auto_repair_enabled(eng));
    steps(&mut w, 60);
    assert_eq!(w.squads[&worn].models, men);
    assert_eq!(w.squads[&eng].order, OrderKind::None);
    // The buttons still work by hand.
    w.apply_commands(0, &[SimCommand::Reinforce { squad_id: worn }]);
    assert_eq!(w.squads[&worn].reinforce_queue, 1);
}

#[test]
fn nobody_can_set_another_players_squad() {
    let mut w = world();
    let id = worn_squad(&mut w);
    w.apply_commands(1, &[SimCommand::SetAutoReinforce { squad_id: id, enabled: true }]);
    assert!(w.qol.auto_reinforce.is_empty());
    let tank = squad(&mut w, SquadRole::LightTank, -40.0, -60.0);
    w.apply_commands(
        0,
        &[
            SimCommand::SetAutoReinforce { squad_id: tank, enabled: true },
            SimCommand::SetAutoRepair { squad_id: id, enabled: true },
        ],
    );
    assert_eq!(w.qol, qol::QolState::default(), "tanks do not reinforce, Conscripts do not weld");
}

#[test]
fn peers_with_the_same_orders_stay_in_step() {
    let run = || {
        let mut w = world();
        worn_squad(&mut w);
        worn_squad(&mut w);
        let (eng, _) = repair_scene(&mut w, 16.0);
        w.apply_commands(0, &[REINFORCE_ALL, REPAIR_ALL]);
        let mut hashes = Vec::new();
        for i in 0..300 {
            if i == 120 {
                w.apply_commands(0, &[SimCommand::SetAutoRepair { squad_id: eng, enabled: false }]);
            }
            w.step();
            hashes.push(w.state_hash());
        }
        hashes
    };
    assert_eq!(run(), run());
}

#[test]
fn the_hash_moves_only_once_a_helper_is_used() {
    let mut w = world();
    assert!(w.qol_hash_words().is_empty());
    let before = w.state_hash();
    w.apply_commands(0, &[REINFORCE_ALL]);
    assert_ne!(w.state_hash(), before);
    w.apply_commands(0, &[SimCommand::SetAutoReinforceDefault { enabled: false }]);
    assert_eq!(w.state_hash(), before);
}

#[test]
fn match_rules_saved_before_the_helpers_allow_them() {
    let mut old = serde_json::to_value(MatchRules::default()).unwrap();
    old.as_object_mut().unwrap().remove("qol_helpers_allowed").expect("the field is saved");
    let read: MatchRules = serde_json::from_value(old).unwrap();
    assert!(read.qol_helpers_allowed);
    assert_eq!(read, MatchRules::default());
    let back: MatchRules =
        serde_json::from_str(&serde_json::to_string(&classic()).unwrap()).unwrap();
    assert!(!back.qol_helpers_allowed, "the host's choice travels with the match");
    assert!(!classic().sanitized().qol_helpers_allowed);
}

#[test]
fn the_commands_survive_a_replay_file() {
    for cmd in [
        REINFORCE_ALL,
        REPAIR_ALL,
        SimCommand::SetAutoReinforce { squad_id: 4, enabled: true },
        SimCommand::SetAutoRepair { squad_id: 4, enabled: false },
    ] {
        let json = serde_json::to_string(&cmd).unwrap();
        assert_eq!(serde_json::from_str::<SimCommand>(&json).unwrap(), cmd);
        assert!(!cmd.replaces_squad_order(), "a setting never ends a squad's order");
    }
}

#[test]
fn a_replay_of_a_match_with_the_helpers_ends_in_the_same_state() {
    let setup = MatchSetup {
        seed: 9,
        players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
    };
    let rules = MatchRules::default();
    let map = || gameplay_tests::test_map(false);
    let tape = vec![
        (3u64, 0u8, REINFORCE_ALL),
        (3, 0, REPAIR_ALL),
        (5, 0, SimCommand::Produce { role: SquadRole::LineInfantry }),
        (40, 1, REINFORCE_ALL),
    ];
    let mut live = SimWorld::from_map_with_rules(map(), ArmyStatsDb::defaults(), &setup, &rules);
    for tick in 0..240 {
        for (_, pid, cmd) in tape.iter().filter(|(at, ..)| *at == tick) {
            live.apply_commands(*pid, std::slice::from_ref(cmd));
        }
        live.step();
    }
    let replayed = SimWorld::resume_from_replay_with_rules(
        map(),
        ArmyStatsDb::defaults(),
        &setup,
        &rules,
        &tape,
        240,
    )
    .unwrap();
    assert!(replayed.auto_reinforce_default(0) && replayed.auto_reinforce_default(1));
    assert_eq!(replayed.state_hash(), live.state_hash());
}
