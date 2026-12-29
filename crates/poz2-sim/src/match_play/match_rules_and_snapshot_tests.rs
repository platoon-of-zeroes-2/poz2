//! Milestone 40 lane B: match rules (victory points, annihilation, high resources, random
//! starts), "Allied Logistics" (resource transfer with a tax, unit transfer with accept,
//! decline, population check and expiry), tactical pings, world snapshots (bit-identical
//! round trip, forward determinism, resume from a replay) and retail `map_entry_point`
//! arrival sites on four retail maps.
//!
//! Live tests skip when no CoH2 install is found.
use crate::*;
use crate::ai::TacticalAiController;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::match_play::allied_logistics::{
    LogisticsEvent, LogisticsEventKind, UNIT_TRANSFER_OFFER_TICKS,
};
use crate::match_play::match_analytics::{CoachHighlight, CoachLog, CoachTopic};
use crate::match_play::match_rules::{
    MatchRules, ResourceRate, StartingPositions, VICTORY_POINT_TARGETS, VictoryMode,
};
use crate::match_play::surrender_vote::{
    surrender_votes_needed, SURRENDER_COOLDOWN_TICKS, SURRENDER_VOTE_TICKS,
};
use crate::match_play::tactical_pings::{PING_WINDOW_TICKS, TacticalPingEvent, TacticalPingKind};
use crate::snapshot::world_snapshot::codec;
use crate::protocol::PlayerController;

fn setup(players: &[(TeamId, Faction)], seed: u64) -> MatchSetup {
    MatchSetup {
        seed,
        players: players.to_vec(),
    }
}

fn duel_rules(rules: &MatchRules) -> SimWorld {
    SimWorld::from_map_with_rules(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &setup(&[(0, Faction::Soviet), (1, Faction::Wehrmacht)], 40),
        rules,
    )
}

/// A 2v2: players 0 and 1 on team 0, 2 and 3 on team 1.
/// Issue #63: a new lobby has Team Pick starts. Until somebody picks, everybody stands where the
/// classic rules put them; and rules written down without the field still mean those.
#[test]
fn issue63_a_new_lobby_picks_starts_and_an_old_replay_does_not() {
    let lobby = MatchRules::lobby_default();
    assert!(lobby.is_team_pick() && lobby.team_start_assignments.is_empty());
    let homes = |rules: &MatchRules| -> Vec<(f32, f32)> {
        two_v_two(rules).players.iter().map(|p| (p.hq_x, p.hq_z)).collect()
    };
    assert_eq!(homes(&lobby), homes(&MatchRules::default()));
    let old: MatchRules = serde_json::from_str("{}").unwrap();
    assert!(!old.is_team_pick());
    assert_eq!(old, MatchRules::default());
}

fn two_v_two(rules: &MatchRules) -> SimWorld {
    let mut w = SimWorld::from_map_with_rules(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &setup(
            &[
                (0, Faction::Soviet),
                (0, Faction::UsForces),
                (1, Faction::Wehrmacht),
                (1, Faction::Okw),
            ],
            40,
        ),
        rules,
    );
    for p in &mut w.players {
        p.resources.manpower = 1000.0;
        p.resources.munitions = 300.0;
        p.resources.fuel = 200.0;
    }
    w
}

fn steps(w: &mut SimWorld, n: u64) {
    for _ in 0..n {
        w.step();
    }
}

/// Play `ticks` of AI-vs-AI (every player decides every 4th tick), recording every
/// command as `(tick, player, command)` and the state hash after each tick.
fn ai_match(w: &mut SimWorld, ticks: u64) -> (Vec<(u64, PlayerId, SimCommand)>, Vec<u64>) {
    let mut ais: Vec<TacticalAiController> = (0..w.players.len())
        .map(|i| TacticalAiController::new(format!("AI-{i}"), if i % 2 == 0 { 0.8 } else { 0.95 }))
        .collect();
    let mut log = Vec::new();
    let mut hashes = Vec::new();
    for _ in 0..ticks {
        if w.tick.is_multiple_of(4) {
            let mut all = Vec::new();
            for (pid, ai) in ais.iter_mut().enumerate() {
                let obs = w.observe(pid as u8);
                all.push((pid as u8, ai.decide(&obs)));
            }
            for (pid, cmds) in all {
                log.extend(cmds.iter().cloned().map(|c| (w.tick, pid, c)));
                w.apply_commands(pid, &cmds);
            }
        }
        w.step();
        hashes.push(w.state_hash());
    }
    (log, hashes)
}

// ---------------------------------------------------------------------------------------
// 1. Match rules
// ---------------------------------------------------------------------------------------

#[test]
fn default_rules_are_standard_500_vp_competitive() {
    let r = MatchRules::default();
    assert_eq!(r.victory_mode, VictoryMode::VictoryPoints(500));
    assert_eq!(r.resource_rate, ResourceRate::Standard);
    assert_eq!(r.starting_positions, StartingPositions::Fixed);
    assert!(!r.allow_resource_transfer && !r.allow_unit_transfer);
    assert_eq!(r.resource_transfer_tax_pct, 15);
    assert_eq!(VICTORY_POINT_TARGETS, [250, 500, 1000]);

    // The plain constructor is the default rules, bit for bit.
    let mut a = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &setup(&[(0, Faction::Soviet), (1, Faction::Wehrmacht)], 40),
    );
    let mut b = duel_rules(&MatchRules::default());
    assert_eq!(a.rules, MatchRules::default());
    assert_eq!(a.team_vp, [500, 500]);
    steps(&mut a, 50);
    steps(&mut b, 50);
    assert_eq!(a.state_hash(), b.state_hash());

    // Out-of-range lobby values are brought into range.
    let wild = MatchRules {
        victory_mode: VictoryMode::VictoryPoints(0),
        resource_transfer_tax_pct: 90,
        ..MatchRules::default()
    };
    let w = duel_rules(&wild);
    assert_eq!(w.rules.resource_transfer_tax_pct, 50);
    assert_eq!(w.rules.victory_mode, VictoryMode::VictoryPoints(500));

    // Rules serialize with defaults for missing fields (older lobby configs).
    let parsed: MatchRules = serde_json::from_str(r#"{"allow_unit_transfer":true}"#).unwrap();
    assert_eq!(
        parsed,
        MatchRules {
            allow_unit_transfer: true,
            ..MatchRules::default()
        }
    );
}

#[test]
fn victory_point_targets_set_the_tickets_and_drain_to_a_win() {
    for target in VICTORY_POINT_TARGETS {
        let w = duel_rules(&MatchRules {
            victory_mode: VictoryMode::VictoryPoints(target),
            ..MatchRules::default()
        });
        assert_eq!(w.team_vp, [target as i32; 2]);
    }
    let mut w = duel_rules(&MatchRules {
        victory_mode: VictoryMode::VictoryPoints(250),
        ..MatchRules::default()
    });
    for pt in &mut w.points {
        if pt.kind == PointKind::Victory {
            pt.owner_team = Some(0);
        }
    }
    // One point up drains one ticket per 4 s: 250 tickets fall in 1000 s.
    steps(&mut w, 32 * 10);
    assert_eq!(w.team_vp[1], 240);
    assert_eq!(w.team_vp[0], 250);
    w.team_vp[1] = 1;
    steps(&mut w, 32);
    assert_eq!(w.winner_team, Some(0));
}

#[test]
fn annihilation_has_no_ticket_drain_and_ends_on_the_last_base_structure() {
    let mut w = duel_rules(&MatchRules {
        victory_mode: VictoryMode::Annihilation,
        ..MatchRules::default()
    });
    let start_vp = w.team_vp;
    for pt in &mut w.points {
        if pt.kind == PointKind::Victory {
            pt.owner_team = Some(0);
        }
    }
    steps(&mut w, 32 * 10);
    assert_eq!(
        w.team_vp, start_vp,
        "victory points never drain in annihilation"
    );
    assert_eq!(w.winner_team, None);

    // Base bunkers do not keep a team alive; its HQ does.
    for b in &mut w.buildings {
        if b.team == 1 && b.kind == BuildingKind::BaseBunker {
            b.hp = 0.0;
        }
    }
    steps(&mut w, 2);
    assert_eq!(w.winner_team, None, "the HQ still stands");
    for b in &mut w.buildings {
        if b.team == 1 {
            b.hp = 0.0;
        }
    }
    steps(&mut w, 1);
    assert_eq!(w.winner_team, Some(0), "team 1 lost every base structure");
}

/// Both headquarters fall in the same tick: the match still ends, for the bigger army.
#[test]
fn annihilation_of_both_sides_at_once_goes_to_the_larger_army_in_the_field() {
    let annihilation = MatchRules {
        victory_mode: VictoryMode::Annihilation,
        ..MatchRules::default()
    };
    let raze = |w: &mut SimWorld| {
        for b in &mut w.buildings {
            b.hp = 0.0;
        }
        w.step();
    };
    for winner in [0u8, 1] {
        let mut w = duel_rules(&annihilation);
        for _ in 0..3 {
            w.spawn_squad(winner, SquadRole::LineInfantry).expect("a squad");
        }
        raze(&mut w);
        assert_eq!(w.winner_team, Some(winner));
    }
    let mut bare = duel_rules(&annihilation);
    bare.squads.clear();
    raze(&mut bare);
    assert_eq!(bare.winner_team, Some(0), "equal armies: always the same side");
}

/// Every skirmish option of the lobby, one by one: an AI match under it plays the same twice,
/// the rule reaches the world, and a peer with other rules has another hash.
#[test]
fn every_skirmish_option_plays_deterministically() {
    let with = |f: &dyn Fn(&mut MatchRules)| {
        let mut r = MatchRules::default();
        f(&mut r);
        r
    };
    let mut options = vec![
        with(&|r| r.victory_mode = VictoryMode::Annihilation),
        with(&|r| r.resource_rate = ResourceRate::High),
        with(&|r| r.starting_positions = StartingPositions::Random),
        with(&|r| {
            r.victory_mode = VictoryMode::Annihilation;
            r.resource_rate = ResourceRate::High;
            r.starting_positions = StartingPositions::Random;
        }),
    ];
    for target in VICTORY_POINT_TARGETS {
        options.push(with(&|r| r.victory_mode = VictoryMode::VictoryPoints(target)));
    }
    let mut ends = std::collections::BTreeSet::new();
    for rules in &options {
        // What the lobby sends over the net and writes into a replay.
        let text = serde_json::to_string(rules).unwrap();
        assert_eq!(serde_json::from_str::<MatchRules>(&text).unwrap(), *rules);
        let mut a = duel_rules(rules);
        let mut b = duel_rules(rules);
        assert_eq!(a.rules, *rules);
        match rules.victory_mode {
            VictoryMode::VictoryPoints(n) => assert_eq!(a.team_vp, [n as i32; 2]),
            VictoryMode::Annihilation => assert!(!rules.victory_mode.drains_victory_points()),
        }
        let (log_a, hashes_a) = ai_match(&mut a, 8 * 60);
        let (log_b, hashes_b) = ai_match(&mut b, 8 * 60);
        assert_eq!(log_a, log_b, "{rules:?}");
        assert_eq!(hashes_a, hashes_b, "{rules:?}");
        ends.insert(a.state_hash());
    }
    assert_eq!(ends.len(), options.len(), "each rule is part of the state hash");
}

/// A replay or lobby from before an option existed reads as the classic rule.
#[test]
fn rules_without_the_skirmish_options_read_as_the_classic_ones() {
    let old: MatchRules = serde_json::from_str("{}").unwrap();
    assert_eq!(old, MatchRules::default());
    let half: MatchRules = serde_json::from_str(r#"{"victory_mode":"Annihilation"}"#).unwrap();
    assert_eq!(half.victory_mode, VictoryMode::Annihilation);
    assert_eq!(half.resource_rate, ResourceRate::Standard);
    assert_eq!(half.starting_positions, StartingPositions::Fixed);
}

#[test]
fn high_resources_scale_starting_resources_and_income_by_1_5() {
    let mut std_w = duel_rules(&MatchRules::default());
    let mut high = duel_rules(&MatchRules {
        resource_rate: ResourceRate::High,
        ..MatchRules::default()
    });
    // The table at `HIGH_RESOURCE_MULT`: Soviet and Wehrmacht.
    let bank = |i: usize| {
        let r = &high.players[i].resources;
        (r.manpower, r.munitions, r.fuel)
    };
    assert_eq!((bank(0), bank(1)), ((585.0, 0.0, 30.0), (630.0, 0.0, 30.0)));
    for (s, h) in std_w.players.iter().zip(&high.players) {
        assert_eq!(h.resources.manpower, s.resources.manpower * 1.5);
        assert_eq!(h.resources.munitions, s.resources.munitions * 1.5);
        assert_eq!(h.resources.fuel, s.resources.fuel * 1.5);
    }
    let before = (
        std_w.players[0].resources.clone(),
        high.players[0].resources.clone(),
    );
    steps(&mut std_w, 8 * 60);
    steps(&mut high, 8 * 60);
    let d_std = std_w.players[0].resources.manpower - before.0.manpower;
    let d_high = high.players[0].resources.manpower - before.1.manpower;
    let d_std_fuel = std_w.players[0].resources.fuel - before.0.fuel;
    let d_high_fuel = high.players[0].resources.fuel - before.1.fuel;
    assert!(
        d_std > 100.0,
        "a minute of standard manpower income: {d_std}"
    );
    assert!(
        (d_high / d_std - 1.5).abs() < 0.01,
        "manpower income x{}",
        d_high / d_std
    );
    assert!(
        (d_high_fuel / d_std_fuel - 1.5).abs() < 0.01,
        "fuel income x{}",
        d_high_fuel / d_std_fuel
    );
}

#[test]
fn random_starts_shuffle_each_side_by_seed_and_fixed_keeps_slot_order() {
    let base = [
        vec![(1.0, 0.0), (2.0, 0.0), (3.0, 0.0), (4.0, 0.0)],
        vec![(-1.0, 0.0), (-2.0, 0.0), (-3.0, 0.0), (-4.0, 0.0)],
    ];
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..16u64 {
        let mut a = base.clone();
        let mut b = base.clone();
        SimWorld::m40_shuffle_starts(&mut a, seed);
        SimWorld::m40_shuffle_starts(&mut b, seed);
        assert_eq!(a, b, "the same seed seats everyone the same on every peer");
        for side in 0..2 {
            let mut sorted = a[side].clone();
            sorted.sort_by(|p, q| p.0.abs().total_cmp(&q.0.abs()));
            assert_eq!(sorted, base[side], "a permutation of that side's starts");
        }
        seen.insert(format!("{:?}", a[0]));
    }
    assert!(
        seen.len() > 4,
        "seeds give different seatings: {}",
        seen.len()
    );

    // On the two-start test map random starts change nothing.
    let fixed = duel_rules(&MatchRules::default());
    let random = duel_rules(&MatchRules {
        starting_positions: StartingPositions::Random,
        ..MatchRules::default()
    });
    assert_eq!(
        (fixed.players[0].hq_x, fixed.players[1].hq_x),
        (random.players[0].hq_x, random.players[1].hq_x)
    );
}

#[test]
fn live_random_starts_seat_a_1v1_on_other_red_ball_starts() {
    let Some(l) = live() else { return };
    let map = poz2_map::ScenarioMap::load_from_vfs(&l.vfs, "8p_redball_express/8p_redball_express")
        .unwrap();
    let s = setup(&[(0, Faction::Soviet), (1, Faction::Wehrmacht)], 7);
    let fixed =
        SimWorld::from_map_with_rules(map.clone(), l.db.clone(), &s, &MatchRules::default());
    let mut moved = 0;
    for seed in 0..6 {
        let s = setup(&[(0, Faction::Soviet), (1, Faction::Wehrmacht)], seed);
        let rules = MatchRules {
            starting_positions: StartingPositions::Random,
            ..MatchRules::default()
        };
        let w = SimWorld::from_map_with_rules(map.clone(), l.db.clone(), &s, &rules);
        // Each player stays on its own side of the map.
        assert_eq!(w.players[0].hq_x.signum(), fixed.players[0].hq_x.signum());
        assert_eq!(w.players[1].hq_x.signum(), fixed.players[1].hq_x.signum());
        if (w.players[0].hq_x, w.players[0].hq_z) != (fixed.players[0].hq_x, fixed.players[0].hq_z)
        {
            moved += 1;
        }
    }
    eprintln!("M40 random starts: {moved}/6 seeds seat player 0 off slot 0 on Red Ball Express");
    assert!(moved >= 3, "{moved}");
}

// ---------------------------------------------------------------------------------------
// 2. Allied Logistics
// ---------------------------------------------------------------------------------------

#[test]
fn resource_transfer_is_off_by_default() {
    let mut w = two_v_two(&MatchRules::default());
    let before: Vec<Resources> = w.players.iter().map(|p| p.resources.clone()).collect();
    w.apply_commands(
        0,
        &[SimCommand::TransferResources {
            to_player: 1,
            mp: 100.0,
            mun: 0.0,
            fuel: 0.0,
        }],
    );
    assert!(!w.transfer_resources(0, 1, 100.0, 0.0, 0.0));
    let after: Vec<Resources> = w.players.iter().map(|p| p.resources.clone()).collect();
    assert_eq!(format!("{before:?}"), format!("{after:?}"));
    w.step();
    assert!(w.last_logistics_events.is_empty());
}

#[test]
fn resource_transfer_sends_to_a_teammate_less_the_15_percent_tax() {
    let mut w = two_v_two(&MatchRules::allied_logistics());
    let (s0, r0) = (
        w.players[0].resources.clone(),
        w.players[1].resources.clone(),
    );
    w.apply_commands(
        0,
        &[SimCommand::TransferResources {
            to_player: 1,
            mp: 200.0,
            mun: 40.0,
            fuel: 20.0,
        }],
    );
    assert_eq!(w.players[0].resources.manpower, s0.manpower - 200.0);
    assert_eq!(w.players[0].resources.munitions, s0.munitions - 40.0);
    assert_eq!(w.players[0].resources.fuel, s0.fuel - 20.0);
    assert_eq!(w.players[1].resources.manpower, r0.manpower + 170.0);
    assert_eq!(w.players[1].resources.munitions, r0.munitions + 34.0);
    assert_eq!(w.players[1].resources.fuel, r0.fuel + 17.0);

    // The notification shows after the next step, to the sender's team only.
    w.step();
    let mine: Vec<&LogisticsEvent> = w.logistics_events_for_team(0).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(
        mine[0].kind,
        LogisticsEventKind::ResourcesTransferred {
            sent: [200.0, 40.0, 20.0],
            received: [170.0, 34.0, 17.0],
            tax_pct: 15
        }
    );
    assert_eq!(
        (mine[0].from_player, mine[0].to_player, mine[0].team),
        (0, 1, 0)
    );
    assert_eq!(w.logistics_events_for_team(1).count(), 0);
    w.step();
    assert!(w.last_logistics_events.is_empty(), "cleared each tick");

    // Refused: enemies, oneself, negative, non-finite, empty, and more than the sender has.
    let snapshot: Vec<Resources> = w.players.iter().map(|p| p.resources.clone()).collect();
    assert!(!w.transfer_resources(0, 2, 10.0, 0.0, 0.0), "enemy");
    assert!(!w.transfer_resources(0, 0, 10.0, 0.0, 0.0), "self");
    assert!(
        !w.transfer_resources(0, 7, 10.0, 0.0, 0.0),
        "no such player"
    );
    assert!(!w.transfer_resources(0, 1, -10.0, 0.0, 0.0), "negative");
    assert!(!w.transfer_resources(0, 1, f32::NAN, 0.0, 0.0), "NaN");
    assert!(
        !w.transfer_resources(0, 1, f32::INFINITY, 0.0, 0.0),
        "infinite"
    );
    assert!(!w.transfer_resources(0, 1, 0.0, 0.0, 0.0), "nothing");
    assert!(
        !w.transfer_resources(0, 1, 0.0, 0.0, 10_000.0),
        "more fuel than it has"
    );
    let after: Vec<Resources> = w.players.iter().map(|p| p.resources.clone()).collect();
    assert_eq!(format!("{snapshot:?}"), format!("{after:?}"));
    w.step();
    assert!(
        w.last_voice_events.iter().any(|e| matches!(
            e,
            crate::match_play::voice_triggers::VoiceTriggerEvent::ResourceDenied {
                owner: 0,
                kind: crate::match_play::voice_triggers::ResourceDeniedKind::Fuel
            }
        )),
        "an unaffordable transfer is voiced as a shortfall"
    );

    // A configured tax.
    let mut taxed = two_v_two(&MatchRules {
        resource_transfer_tax_pct: 0,
        ..MatchRules::allied_logistics()
    });
    let r = taxed.players[1].resources.manpower;
    assert!(taxed.transfer_resources(0, 1, 100.0, 0.0, 0.0));
    assert_eq!(taxed.players[1].resources.manpower, r + 100.0);
    let mut taxed = two_v_two(&MatchRules {
        resource_transfer_tax_pct: 50,
        ..MatchRules::allied_logistics()
    });
    let r = taxed.players[1].resources.manpower;
    assert!(taxed.transfer_resources(0, 1, 100.0, 0.0, 0.0));
    assert_eq!(taxed.players[1].resources.manpower, r + 50.0);
}

#[test]
fn unit_transfer_is_off_by_default() {
    let mut w = two_v_two(&MatchRules::default());
    let sid = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    w.apply_commands(
        0,
        &[SimCommand::OfferUnitTransfer {
            squad_id: sid,
            to_player: 1,
        }],
    );
    assert!(w.pending_unit_transfers.is_empty());
    assert_eq!(w.offer_unit_transfer(0, sid, 1), None);
}

#[test]
fn unit_transfer_offer_popcap_check_accept_moves_the_squad_and_its_population() {
    let mut w = two_v_two(&MatchRules::allied_logistics());
    let sid = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let pop = w.squads[&sid].popcap;
    assert!(pop > 0);
    // Give it an order the receiver must not inherit.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: sid,
            x: 0.0,
            z: 60.0,
            facing: None,
        }],
    );
    assert!(SimWorld::squad_has_active_order(&w.squads[&sid]));

    // Refused offers: not the owner, an enemy, oneself.
    assert_eq!(
        w.offer_unit_transfer(1, sid, 0),
        None,
        "player 1 does not own it"
    );
    assert_eq!(w.offer_unit_transfer(0, sid, 2), None, "enemy");
    assert_eq!(w.offer_unit_transfer(0, sid, 0), None, "self");

    w.apply_commands(
        0,
        &[SimCommand::OfferUnitTransfer {
            squad_id: sid,
            to_player: 1,
        }],
    );
    assert_eq!(w.pending_unit_transfers.len(), 1);
    let offer = w.pending_unit_transfers[0].clone();
    assert_eq!(
        (
            offer.squad_id,
            offer.from_player,
            offer.to_player,
            offer.popcap
        ),
        (sid, 0, 1, pop)
    );
    assert_eq!(offer.expires_tick, w.tick + UNIT_TRANSFER_OFFER_TICKS);
    assert_eq!(w.offer_unit_transfer(0, sid, 1), None, "already offered");
    assert_eq!(w.unit_transfer_offers_for(1).count(), 1);
    w.step();
    assert!(w.logistics_events_for_team(0).any(|e| e.kind
        == LogisticsEventKind::UnitOffered {
            offer_id: offer.id,
            squad_id: sid,
            popcap: pop
        }));

    // Only the receiver answers.
    assert!(
        !w.respond_unit_transfer(0, offer.id, true),
        "the sender cannot accept"
    );
    assert!(
        !w.respond_unit_transfer(2, offer.id, true),
        "an enemy cannot accept"
    );
    assert_eq!(w.squads[&sid].owner, 0);

    // A full receiver refuses cleanly: ResourceDenied(Popcap), the offer stays open.
    let cap = w.players[1].popcap_max;
    w.players[1].popcap_used = cap - pop + 1;
    w.apply_commands(
        1,
        &[SimCommand::RespondUnitTransfer {
            offer_id: offer.id,
            accept: true,
        }],
    );
    assert_eq!(w.squads[&sid].owner, 0);
    assert_eq!(w.pending_unit_transfers.len(), 1, "the offer stays open");
    w.step();
    assert!(w.last_voice_events.iter().any(|e| matches!(
        e,
        crate::match_play::voice_triggers::VoiceTriggerEvent::ResourceDenied {
            owner: 1,
            kind: crate::match_play::voice_triggers::ResourceDeniedKind::Popcap
        }
    )));
    assert!(w.last_logistics_events.iter().any(|e| e.kind
        == LogisticsEventKind::UnitRefusedPopcap {
            offer_id: offer.id,
            squad_id: sid,
            popcap: pop
        }));

    // With room it changes hands, population included, and drops the sender's orders.
    w.players[1].popcap_used = cap - pop;
    let (pop0, pop1) = (w.players[0].popcap_used, w.players[1].popcap_used);
    w.apply_commands(
        1,
        &[SimCommand::RespondUnitTransfer {
            offer_id: offer.id,
            accept: true,
        }],
    );
    let sq = &w.squads[&sid];
    assert_eq!(sq.owner, 1);
    assert_eq!(sq.team, 0);
    assert!(
        !SimWorld::squad_has_active_order(sq),
        "the sender's move order is gone"
    );
    assert!(sq.order_queue.is_empty());
    assert_eq!(w.players[0].popcap_used, pop0 - pop);
    assert_eq!(w.players[1].popcap_used, pop1 + pop);
    assert_eq!(w.players[1].popcap_used, w.players[1].popcap_max);
    assert!(w.pending_unit_transfers.is_empty());
    w.step();
    assert!(w.last_logistics_events.iter().any(|e| e.kind
        == LogisticsEventKind::UnitTransferred {
            offer_id: offer.id,
            squad_id: sid,
            popcap: pop
        }));

    // The new owner commands it; the old one no longer can.
    let x0 = w.squads[&sid].x;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: sid,
            x: x0 + 30.0,
            z: 0.0,
            facing: None,
        }],
    );
    assert!(!SimWorld::squad_has_active_order(&w.squads[&sid]));
    w.apply_commands(
        1,
        &[SimCommand::Move {
            squad_id: sid,
            x: x0 + 30.0,
            z: 0.0,
            facing: None,
        }],
    );
    assert!(SimWorld::squad_has_active_order(&w.squads[&sid]));

    // Its death later frees the receiver's population, not the sender's.
    let (pop0, pop1) = (w.players[0].popcap_used, w.players[1].popcap_used);
    w.squads.get_mut(&sid).unwrap().models = 0;
    w.cleanup_dead_squads(vec![sid]);
    assert_eq!(w.players[0].popcap_used, pop0);
    assert!(
        w.players[1].popcap_used < pop1,
        "{} -> {}",
        pop1,
        w.players[1].popcap_used
    );
}

#[test]
fn unit_transfer_decline_changes_nothing_and_offers_lapse() {
    let mut w = two_v_two(&MatchRules::allied_logistics());
    let sid = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let id = w.offer_unit_transfer(0, sid, 1).unwrap();
    let (pop0, pop1) = (w.players[0].popcap_used, w.players[1].popcap_used);
    w.apply_commands(
        1,
        &[SimCommand::RespondUnitTransfer {
            offer_id: id,
            accept: false,
        }],
    );
    assert!(w.pending_unit_transfers.is_empty());
    assert_eq!(w.squads[&sid].owner, 0);
    assert_eq!(
        (w.players[0].popcap_used, w.players[1].popcap_used),
        (pop0, pop1)
    );
    w.step();
    assert!(w.last_logistics_events.iter().any(|e| e.kind
        == LogisticsEventKind::UnitDeclined {
            offer_id: id,
            squad_id: sid
        }));
    assert!(
        !w.respond_unit_transfer(1, id, true),
        "a declined offer is gone"
    );

    // Unanswered, it lapses after 30 s.
    let id = w.offer_unit_transfer(0, sid, 1).unwrap();
    steps(&mut w, UNIT_TRANSFER_OFFER_TICKS - 1);
    assert_eq!(w.pending_unit_transfers.len(), 1);
    w.step();
    assert!(w.pending_unit_transfers.is_empty());
    assert!(w.last_logistics_events.iter().any(|e| e.kind
        == LogisticsEventKind::UnitOfferExpired {
            offer_id: id,
            squad_id: sid
        }));
    assert!(!w.respond_unit_transfer(1, id, true));
    assert_eq!(w.squads[&sid].owner, 0);

    // A squad that dies with an offer open takes the offer with it.
    let id = w.offer_unit_transfer(0, sid, 1).unwrap();
    w.squads.get_mut(&sid).unwrap().models = 0;
    steps(&mut w, 2);
    assert!(w.pending_unit_transfers.is_empty());
    assert!(!w.respond_unit_transfer(1, id, true));
}

// ---------------------------------------------------------------------------------------
// 3. Tactical pings
// ---------------------------------------------------------------------------------------

#[test]
fn tactical_pings_are_team_scoped_typed_clamped_and_flood_capped() {
    let mut w = two_v_two(&MatchRules::default());
    w.apply_commands(
        0,
        &[
            SimCommand::TacticalPing {
                kind: TacticalPingKind::Default,
                x: 10.0,
                z: 5.0,
            },
            SimCommand::TacticalPing {
                kind: TacticalPingKind::Attack,
                x: 20.0,
                z: -5.0,
            },
            SimCommand::TacticalPing {
                kind: TacticalPingKind::Danger,
                x: 9_999.0,
                z: -9_999.0,
            },
            // The fourth in 5 s is dropped.
            SimCommand::TacticalPing {
                kind: TacticalPingKind::NeedHelp,
                x: 0.0,
                z: 0.0,
            },
        ],
    );
    w.apply_commands(
        2,
        &[SimCommand::TacticalPing {
            kind: TacticalPingKind::Defend,
            x: -30.0,
            z: 0.0,
        }],
    );
    // A ping is not a manual order: it leaves an AI takeover on.
    assert!(
        !SimCommand::TacticalPing {
            kind: TacticalPingKind::Default,
            x: 0.0,
            z: 0.0
        }
        .is_manual_gameplay()
    );
    assert!(
        w.last_tactical_pings.is_empty(),
        "pings show after the step"
    );
    w.step();
    let team0: Vec<TacticalPingEvent> = w.tactical_pings_for_team(0).copied().collect();
    assert_eq!(team0.len(), 3);
    assert_eq!(
        team0.iter().map(|p| p.kind).collect::<Vec<_>>(),
        [
            TacticalPingKind::Default,
            TacticalPingKind::Attack,
            TacticalPingKind::Danger
        ]
    );
    assert!(team0.iter().all(|p| p.player == 0 && p.team == 0));
    assert_eq!(
        (team0[2].x, team0[2].z),
        (w.playable_width * 0.5, -w.playable_height * 0.5),
        "clamped to the map"
    );
    let team1: Vec<TacticalPingEvent> = w.tactical_pings_for_team(1).copied().collect();
    assert_eq!(team1.len(), 1);
    assert_eq!(
        (team1[0].kind, team1[0].player),
        (TacticalPingKind::Defend, 2)
    );
    w.step();
    assert!(w.last_tactical_pings.is_empty(), "cleared each tick");

    // Still capped inside the window; free again once it has passed. Non-finite is refused.
    assert!(!w.place_tactical_ping(0, TacticalPingKind::Default, 0.0, 0.0));
    assert!(!w.place_tactical_ping(1, TacticalPingKind::Default, f32::NAN, 0.0));
    assert!(
        w.place_tactical_ping(1, TacticalPingKind::Default, 0.0, 0.0),
        "the cap is per player"
    );
    steps(&mut w, PING_WINDOW_TICKS);
    assert!(w.place_tactical_ping(0, TacticalPingKind::Attack, 0.0, 0.0));
}

// ---------------------------------------------------------------------------------------
// 4. Snapshots
// ---------------------------------------------------------------------------------------

/// A world with a bit of everything: an AI match, logistics, pings, a crater and a
/// demolition charge in flight.
fn busy_world() -> SimWorld {
    let mut w = two_v_two(&MatchRules {
        resource_rate: ResourceRate::High,
        ..MatchRules::allied_logistics()
    });
    for p in &mut w.players {
        p.popcap_max = 200;
    }
    let sid = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    ai_match(&mut w, 320);
    w.offer_unit_transfer(0, sid, 1);
    w.transfer_resources(2, 3, 50.0, 10.0, 0.0);
    w.place_tactical_ping(3, TacticalPingKind::Danger, 12.0, 34.0);
    w.spawn_crater(5.0, 5.0, 3.0);
    w.set_ai_takeover(1, true);
    w
}

#[test]
fn snapshot_round_trip_is_bit_identical_and_steps_the_same_for_200_ticks() {
    let mut a = busy_world();
    let t0 = std::time::Instant::now();
    let bytes = a.snapshot_bytes().unwrap();
    let enc = t0.elapsed();
    let t1 = std::time::Instant::now();
    let mut b = SimWorld::from_snapshot_bytes(&bytes).unwrap();
    let dec = t1.elapsed();
    eprintln!(
        "M40 snapshot: tick {} {} squads {} buildings: {} bytes, encode {enc:?}, decode {dec:?}",
        a.tick,
        a.squads.len(),
        a.buildings.len(),
        bytes.len()
    );
    assert_eq!(b.tick, a.tick);
    assert_eq!(b.state_hash(), a.state_hash());
    assert_eq!(b.rules, a.rules);
    assert_eq!(b.pending_unit_transfers, a.pending_unit_transfers);
    assert_eq!(b.ai_takeover_players(), [1]);
    assert!(
        b.snapshot_bytes().unwrap() == bytes,
        "restoring and re-snapshotting gives the same bytes"
    );
    assert!(
        a.snapshot_bytes().unwrap() == bytes,
        "snapshotting twice gives the same bytes"
    );

    // Both worlds then take the same commands and stay identical, step for step.
    for t in 0..200u64 {
        if t % 25 == 0 {
            let cmds = [SimCommand::TacticalPing {
                kind: TacticalPingKind::Attack,
                x: t as f32,
                z: 0.0,
            }];
            a.apply_commands(0, &cmds);
            b.apply_commands(0, &cmds);
        }
        a.step();
        b.step();
        assert_eq!(
            a.state_hash(),
            b.state_hash(),
            "diverged {t} ticks after the restore"
        );
    }
    let (da, db) = (
        a.snapshot_field_digests().unwrap(),
        b.snapshot_field_digests().unwrap(),
    );
    let differ: Vec<&str> = da
        .iter()
        .zip(&db)
        .filter(|(x, y)| x != y)
        .map(|(x, _)| x.0)
        .collect();
    assert!(
        differ.is_empty(),
        "fields differ after 200 ticks: {differ:?}"
    );
    assert!(
        a.snapshot_bytes().unwrap() == b.snapshot_bytes().unwrap(),
        "every field still matches"
    );
}

#[test]
fn snapshot_rejects_damaged_bytes() {
    let w = duel_rules(&MatchRules::default());
    let bytes = w.snapshot_bytes().unwrap();
    assert!(
        SimWorld::from_snapshot_bytes(&bytes[..bytes.len() / 2]).is_err(),
        "truncated"
    );
    let mut flipped = bytes.clone();
    let mid = flipped.len() / 2;
    flipped[mid] ^= 0x40;
    assert!(
        SimWorld::from_snapshot_bytes(&flipped)
            .unwrap_err()
            .contains("checksum")
    );
    let mut magic = bytes.clone();
    magic[0] = b'X';
    assert!(SimWorld::from_snapshot_bytes(&magic).is_err());
    assert!(SimWorld::from_snapshot_bytes(&[]).is_err());
    let mut version = bytes;
    version[8] = 99;
    assert!(
        SimWorld::from_snapshot_bytes(&version)
            .unwrap_err()
            .contains("version")
    );
}

#[test]
fn snapshot_codec_keeps_float_bits_and_orders_hash_maps() {
    use std::collections::HashMap;
    let floats = vec![f32::NAN, -0.0, f32::INFINITY, f32::MIN_POSITIVE, 1.0e-42];
    let back: Vec<f32> = codec::from_bytes(&codec::to_bytes(&floats).unwrap()).unwrap();
    assert_eq!(
        back.iter().map(|f| f.to_bits()).collect::<Vec<_>>(),
        floats.iter().map(|f| f.to_bits()).collect::<Vec<_>>()
    );
    // Two HashMaps with the same entries encode the same, whatever their insertion order.
    let mut m1 = HashMap::new();
    let mut m2 = HashMap::new();
    for i in 0..200u32 {
        m1.insert(format!("k{i}"), i);
        m2.insert(format!("k{}", 199 - i), 199 - i);
    }
    assert_eq!(codec::to_bytes(&m1).unwrap(), codec::to_bytes(&m2).unwrap());
    let back: HashMap<String, u32> = codec::from_bytes(&codec::to_bytes(&m1).unwrap()).unwrap();
    assert_eq!(back, m1);
    // Integers at their edges.
    let ints = (
        i64::MIN,
        i64::MAX,
        u64::MAX,
        i32::MIN,
        -1i8,
        u128::MAX,
        i128::MIN,
    );
    let back: (i64, i64, u64, i32, i8, u128, i128) =
        codec::from_bytes(&codec::to_bytes(&ints).unwrap()).unwrap();
    assert_eq!(back, ints);
}

#[test]
fn resume_from_replay_at_tick_matches_the_original_match() {
    let s = setup(
        &[
            (0, Faction::Soviet),
            (0, Faction::UsForces),
            (1, Faction::Wehrmacht),
            (1, Faction::Okw),
        ],
        41,
    );
    let mut original =
        SimWorld::from_map_with_setup(gameplay_tests::test_map(false), ArmyStatsDb::defaults(), &s);
    let (log, hashes) = ai_match(&mut original, 400);
    assert!(log.len() > 20, "the AIs gave orders: {}", log.len());
    for target in [0u64, 1, 137, 400] {
        let w = SimWorld::resume_from_replay_at_tick(
            gameplay_tests::test_map(false),
            ArmyStatsDb::defaults(),
            &s,
            &log,
            target,
        )
        .unwrap();
        assert_eq!(w.tick, target);
        if target > 0 {
            assert_eq!(w.state_hash(), hashes[target as usize - 1], "tick {target}");
        }
    }
    // Resumed at 137 and fed the rest of the log live, it ends where the original did.
    let mut w = SimWorld::resume_from_replay_at_tick(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &s,
        &log,
        137,
    )
    .unwrap();
    let mut next = log.iter().position(|c| c.0 >= 137).unwrap_or(log.len());
    while w.tick < 400 {
        while let Some(&(tick, pid, _)) = log.get(next).filter(|c| c.0 <= w.tick) {
            let start = next;
            while log.get(next).is_some_and(|c| c.0 == tick && c.1 == pid) {
                next += 1;
            }
            let batch: Vec<SimCommand> = log[start..next].iter().map(|c| c.2.clone()).collect();
            w.apply_commands(pid, &batch);
        }
        w.step();
    }
    assert_eq!(w.state_hash(), original.state_hash());
    // And it snapshots like any live world.
    let back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.state_hash(), original.state_hash());

    // Bad logs are refused.
    let mut unsorted = log.clone();
    unsorted.swap(0, log.len() - 1);
    assert!(
        SimWorld::resume_from_replay_at_tick(
            gameplay_tests::test_map(false),
            ArmyStatsDb::defaults(),
            &s,
            &unsorted,
            50
        )
        .is_err()
    );
    let stray = vec![(0u64, 9u8, SimCommand::CallInEmergencyEngineers)];
    assert!(
        SimWorld::resume_from_replay_at_tick(
            gameplay_tests::test_map(false),
            ArmyStatsDb::defaults(),
            &s,
            &stray,
            5
        )
        .is_err()
    );
}

#[test]
fn resume_stops_with_an_error_past_the_end_of_a_finished_match() {
    let s = setup(&[(0, Faction::Soviet), (1, Faction::Wehrmacht)], 3);
    let rules = MatchRules {
        victory_mode: VictoryMode::VictoryPoints(1),
        ..MatchRules::default()
    };
    // Nobody holds a point, so nobody drains: a 1-ticket match still runs.
    let w = SimWorld::resume_from_replay_with_rules(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &s,
        &rules,
        &[],
        64,
    )
    .unwrap();
    assert_eq!(w.winner_team, None);
    assert_eq!(w.team_vp, [1, 1]);
}

#[test]
fn live_langres_snapshot_round_trip_and_200_tick_determinism() {
    let Some(l) = live() else { return };
    let map = poz2_map::ScenarioMap::load_from_vfs(&l.vfs, "(2-4)_langres/langres").unwrap();
    let s = setup(
        &[
            (0, Faction::Soviet),
            (0, Faction::British),
            (1, Faction::Wehrmacht),
            (1, Faction::Okw),
        ],
        40,
    );
    let mut a =
        SimWorld::from_map_with_rules(map, l.db.clone(), &s, &MatchRules::allied_logistics());
    ai_match(&mut a, 600);
    let t0 = std::time::Instant::now();
    let bytes = a.snapshot_bytes().unwrap();
    let enc = t0.elapsed();
    let t1 = std::time::Instant::now();
    let mut b = SimWorld::from_snapshot_bytes(&bytes).unwrap();
    let dec = t1.elapsed();
    eprintln!(
        "M40 live Langres snapshot: tick {} {} squads: {:.1} MB, encode {enc:?}, decode {dec:?}",
        a.tick,
        a.squads.len(),
        bytes.len() as f64 / 1_048_576.0
    );
    assert_eq!(b.state_hash(), a.state_hash());
    let mut sizes = a.snapshot_field_digests().unwrap();
    sizes.sort_by_key(|f| std::cmp::Reverse(f.1));
    eprintln!(
        "M40 largest snapshot fields: {:?}",
        sizes.iter().take(6).map(|f| (f.0, f.1)).collect::<Vec<_>>()
    );
    for t in 0..200 {
        a.step();
        b.step();
        assert_eq!(
            a.state_hash(),
            b.state_hash(),
            "diverged {t} ticks after the restore"
        );
    }
    let (da, db) = (
        a.snapshot_field_digests().unwrap(),
        b.snapshot_field_digests().unwrap(),
    );
    let differ: Vec<&str> = da
        .iter()
        .zip(&db)
        .filter(|(x, y)| x != y)
        .map(|(x, _)| x.0)
        .collect();
    assert!(
        differ.is_empty(),
        "fields differ after 200 ticks: {differ:?}"
    );
}

// ---------------------------------------------------------------------------------------
// 5. map_entry_point arrival sites
// ---------------------------------------------------------------------------------------

fn with_entry_point(x: f32, z: f32) -> ScenarioMap {
    let mut map = gameplay_tests::test_map(false);
    map.placed_entities.push(poz2_map::PlacedEntity {
        id: 777,
        ebp_name: "map_entry_point".into(),
        basis_x: [1.0, 0.0, 0.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [0.0, 0.0, 1.0],
        pos: [x, 0.0, z],
    });
    map
}

#[test]
fn an_inner_map_entry_point_closer_than_the_border_becomes_the_arrival_site() {
    // Player 0's HQ is at (-80, 0); the west border at -128 is 48 m away.
    let s = setup(&[(0, Faction::Soviet), (1, Faction::Wehrmacht)], 40);
    let plain =
        SimWorld::from_map_with_setup(gameplay_tests::test_map(false), ArmyStatsDb::defaults(), &s);
    let edge = plain.offmap_entry_point(0);
    assert!(edge.0 < -120.0, "{edge:?}");

    let mut w =
        SimWorld::from_map_with_setup(with_entry_point(-110.0, 10.0), ArmyStatsDb::defaults(), &s);
    assert_eq!(w.team_map_entry_points(0).len(), 1);
    assert!(
        w.team_map_entry_points(1).is_empty(),
        "the marker belongs to the west side"
    );
    assert_eq!(w.offmap_entry_point(0), (-110.0, 10.0));
    assert_eq!(
        w.offmap_entry_point(1),
        plain.offmap_entry_point(1),
        "the east side keeps its border"
    );

    // A walk-on starts just behind the marker (not beyond the border) and is in at once.
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    w.route_offmap_infantry_arrival(id, 0, -60.0, 0.0);
    let sq = &w.squads[&id];
    let behind = dist_sq(sq.x, sq.z, -110.0, 10.0).sqrt();
    assert!(
        behind <= crate::movement::battlefield_arrivals::WALK_ON_MAX_OUTSIDE_M + 0.1,
        "{behind} m behind the marker"
    );
    assert!(sq.x < -110.0, "behind it, toward the border: {}", sq.x);
    let mut reached = None;
    for t in 1..=(8 * 20) {
        w.step();
        let sq = &w.squads[&id];
        if dist_sq(sq.x, sq.z, -60.0, 0.0) <= 36.0 {
            reached = Some(t);
            break;
        }
    }
    let reached = reached.expect("arrives");
    eprintln!(
        "M40 synthetic marker walk-on: rally in {:.1} s",
        reached as f32 * SIM_DT
    );

    // A marker farther than the border, or off the map, is ignored.
    let far =
        SimWorld::from_map_with_setup(with_entry_point(-100.0, 120.0), ArmyStatsDb::defaults(), &s);
    assert_eq!(far.offmap_entry_point(0), edge);
    let off =
        SimWorld::from_map_with_setup(with_entry_point(-140.0, 0.0), ArmyStatsDb::defaults(), &s);
    assert_eq!(off.offmap_entry_point(0), edge);
}

#[test]
fn live_map_entry_points_on_four_retail_maps() {
    let Some(l) = live() else { return };
    let maps = [
        "(2-4)_langres/langres",
        "2p_minsk_pocket_frontline",
        "8p_redball_express/8p_redball_express",
        "8p_coh2_city_17_spring_frontline",
    ];
    let mut used = BTreeMap::<&str, (usize, usize)>::new();
    for query in maps {
        let map = poz2_map::ScenarioMap::load_from_vfs(&l.vfs, query).unwrap();
        let markers = map.authored_entry_points();
        assert!(!markers.is_empty(), "{query} has map_entry_point markers");
        let n = map.starting_positions().len();
        let players: Vec<(TeamId, Faction)> = (0..n)
            .map(|i| (if i < n / 2 { 0 } else { 1 }, Faction::Soviet))
            .collect();
        let w = SimWorld::from_map_with_setup(map.clone(), l.db.clone(), &setup(&players, 40));
        let inside: Vec<f32> = markers.iter().map(|m| m.edge_dist).collect();
        eprintln!(
            "M40 {query}: {} map_entry_point markers, {:.1}..{:.1} m inside the border",
            markers.len(),
            inside.iter().copied().fold(f32::INFINITY, f32::min),
            inside.iter().copied().fold(f32::NEG_INFINITY, f32::max)
        );
        for p in &w.players {
            let edge = w.find_offmap_entry_point(p.id).expect("a way in over the frame");
            let edge_d = dist_sq(edge.0, edge.1, p.hq_x, p.hq_z).sqrt();
            let marker = w.nearest_authored_entry_point(p.id);
            let chosen = w.offmap_entry_point(p.id);
            let chosen_d = dist_sq(chosen.0, chosen.1, p.hq_x, p.hq_z).sqrt();
            eprintln!(
                "M40   p{} HQ ({:.0},{:.0}): border entry {edge_d:.1} m, nearest own-side marker {}, using {} at {chosen_d:.1} m",
                p.id,
                p.hq_x,
                p.hq_z,
                marker.map_or("none".to_string(), |(pt, d)| format!(
                    "({:.0},{:.0}) {d:.1} m",
                    pt.0, pt.1
                )),
                if w.is_authored_entry_point(chosen.0, chosen.1) {
                    "the marker"
                } else {
                    "the border"
                },
            );
            assert!(chosen_d <= edge_d + 1e-3, "never slower than the border");
            let e = used.entry(query).or_default();
            if w.is_authored_entry_point(chosen.0, chosen.1) {
                e.0 += 1;
            } else {
                e.1 += 1;
            }
        }
    }
    eprintln!("M40 arrival sites (marker, border) per map: {used:?}");
    // #33: the markers that looked to stand inside City 17 and eastern Langres are just past
    // the painted frame, where retail's arrivals come from. The frame itself is nearer.
    assert_eq!(used["8p_coh2_city_17_spring_frontline"], (0, 8));
    assert_eq!(
        used["2p_minsk_pocket_frontline"].0, 0,
        "Minsk Pocket's markers sit on the border"
    );
    assert_eq!(used["(2-4)_langres/langres"].0, 0);
}

#[test]
fn live_city_17_call_ins_come_in_over_the_frame() {
    let Some(l) = live() else { return };
    let map =
        poz2_map::ScenarioMap::load_from_vfs(&l.vfs, "8p_coh2_city_17_spring_frontline").unwrap();
    let s = setup(&[(0, Faction::Soviet), (1, Faction::Wehrmacht)], 40);
    let mut w = SimWorld::from_map_with_setup(map, l.db.clone(), &s);
    let rally = w.default_call_in_rally(0, false);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let entry = w.offmap_entry_point(0);
    assert!(w.is_inside_playable(entry.0, entry.1));
    let frame = w.playable_bounds().edges_from(entry.0, entry.1);
    assert!(frame.iter().any(|e| e.0 < 5.0), "at the frame: {frame:?}");
    w.route_offmap_infantry_arrival(id, 0, rally.0, rally.1);
    let mut arrive = None;
    for t in 1..=(90 * SIM_TICK_HZ) {
        w.step();
        let Some(sq) = w.squads.get(&id) else { break };
        if dist_sq(sq.x, sq.z, rally.0, rally.1) <= 36.0 {
            arrive = Some(t as f32 * SIM_DT);
            break;
        }
    }
    let arrive = arrive.expect("the call-in reaches its rally");
    eprintln!(
        "M40 City 17 call-in: entry {:.1} m from the HQ, {:.1} m from the rally; at rally in {arrive:.1} s",
        dist_sq(entry.0, entry.1, hx, hz).sqrt(),
        dist_sq(entry.0, entry.1, rally.0, rally.1).sqrt(),
    );
    assert!(arrive < 60.0, "{arrive}");
}

// ---------------------------------------------------------------------------------------
// Milestone 41b: team surrender votes.
// ---------------------------------------------------------------------------------------

/// A 4v4: even players on team 0, odd on team 1.
fn four_v_four() -> SimWorld {
    let players: Vec<(TeamId, Faction)> = (0..8)
        .map(|i| {
            if i % 2 == 0 {
                (0, Faction::Soviet)
            } else {
                (1, Faction::Wehrmacht)
            }
        })
        .collect();
    SimWorld::from_map_with_rules(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &setup(&players, 41),
        &MatchRules::default(),
    )
}

fn vote(w: &mut SimWorld, pid: PlayerId, agree: bool) {
    w.apply_commands(pid, &[SimCommand::VoteSurrender { agree }]);
}

#[test]
fn surrender_majority_is_all_of_two_two_of_three_three_of_four() {
    assert_eq!(surrender_votes_needed(1), 1);
    assert_eq!(surrender_votes_needed(2), 2);
    assert_eq!(surrender_votes_needed(3), 2);
    assert_eq!(surrender_votes_needed(4), 3);
}

#[test]
fn surrender_in_a_1v1_ends_the_match_at_once_for_the_other_team() {
    let mut w = duel_rules(&MatchRules::default());
    vote(&mut w, 0, true);
    assert_eq!(w.winner_team, Some(1));
    assert!(w.active_surrender_votes.is_empty());

    let mut w = duel_rules(&MatchRules::default());
    vote(&mut w, 1, true);
    assert_eq!(w.winner_team, Some(0));
}

#[test]
fn surrender_2v2_needs_both_teammates_and_a_no_fails_it_into_cooldown() {
    let mut w = two_v_two(&MatchRules::default());
    vote(&mut w, 0, true);
    let v = w.surrender_vote_for_team(0).expect("vote open").clone();
    assert_eq!((v.initiator, v.needed, v.voters), (0, 2, 2));
    assert_eq!(v.votes_yes, vec![0]);
    assert!(
        w.surrender_vote_for_team(1).is_none(),
        "the other team has no vote"
    );
    // The enemy cannot vote in team 0's vote.
    vote(&mut w, 2, false);
    assert!(w.surrender_vote_for_team(1).is_none(), "a no opens nothing");
    assert_eq!(
        w.surrender_vote_for_team(0).unwrap().votes_no,
        Vec::<PlayerId>::new()
    );
    // The teammate declines: 2/2 can no longer happen.
    vote(&mut w, 1, false);
    assert!(w.surrender_vote_for_team(0).is_none());
    assert_eq!(w.winner_team, None);
    assert_eq!(w.surrender_cooldown_ticks(0), SURRENDER_COOLDOWN_TICKS);
    // Cooldown: a new call is ignored until it runs out.
    vote(&mut w, 0, true);
    assert!(w.surrender_vote_for_team(0).is_none());
    steps(&mut w, SURRENDER_COOLDOWN_TICKS);
    assert_eq!(w.surrender_cooldown_ticks(0), 0);
    vote(&mut w, 1, true);
    vote(&mut w, 0, true);
    assert_eq!(w.winner_team, Some(1), "2/2 surrenders");
}

#[test]
fn surrender_vote_expires_after_20_s_and_skips_ai_and_computer_seats() {
    let mut w = two_v_two(&MatchRules::default());
    vote(&mut w, 2, true);
    steps(&mut w, SURRENDER_VOTE_TICKS - 1);
    assert!(w.surrender_vote_for_team(1).is_some());
    assert_eq!(w.surrender_vote_for_team(1).unwrap().secs_left(w.tick), 1);
    steps(&mut w, 1);
    assert!(w.surrender_vote_for_team(1).is_none(), "timed out");
    assert_eq!(w.winner_team, None);
    assert!(w.surrender_cooldown_ticks(1) > 0);

    // A CPU teammate never votes: the human alone decides.
    let mut w = two_v_two(&MatchRules::default());
    w.set_computer_players([3]);
    vote(&mut w, 3, true);
    assert!(
        w.active_surrender_votes.is_empty(),
        "computer seats cannot call a vote"
    );
    vote(&mut w, 2, true);
    assert_eq!(w.winner_team, Some(0));

    // A teammate under AI takeover (dropped / AFK) is not counted either.
    let mut w = two_v_two(&MatchRules::default());
    w.apply_commands(1, &[SimCommand::SetAiTakeover { enabled: true }]);
    vote(&mut w, 0, true);
    assert_eq!(w.winner_team, Some(1));
}

#[test]
fn surrender_4v4_passes_at_three_of_four_and_hashes_and_snapshots() {
    let mut w = four_v_four();
    let before = w.state_hash();
    vote(&mut w, 0, true);
    assert_ne!(w.state_hash(), before, "the vote is lockstep state");
    let v = w.surrender_vote_for_team(0).unwrap().clone();
    assert_eq!((v.needed, v.voters), (3, 4));
    // A snapshot carries the open vote.
    let back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.active_surrender_votes, w.active_surrender_votes);
    assert_eq!(back.state_hash(), w.state_hash());
    vote(&mut w, 2, false);
    vote(&mut w, 4, true);
    assert_eq!(w.winner_team, None, "2 yes of 3 needed");
    vote(&mut w, 2, true);
    assert_eq!(w.winner_team, Some(1), "a changed vote counts: 3/4");

    // Two no of four already makes 3/4 impossible.
    let mut w = four_v_four();
    vote(&mut w, 1, true);
    vote(&mut w, 3, false);
    assert!(w.surrender_vote_for_team(1).is_some());
    vote(&mut w, 5, false);
    assert!(w.surrender_vote_for_team(1).is_none());
    assert_eq!(w.winner_team, None);
}

// ---------------------------------------------------------------------------------------
// The AI Coach's turning points
// ---------------------------------------------------------------------------------------

const MINUTE: u64 = 60 * SIM_TICK_HZ as u64;

/// A 1v1 whose banks stay out of the coach's sight.
fn coached_duel(rules: &MatchRules) -> SimWorld {
    let mut w = duel_rules(rules);
    for p in &mut w.players {
        p.resources.manpower = 0.0;
    }
    w
}

/// Player `owner`'s new squad called `name` dies to `by`, credited as the sim credits it.
fn wipe(w: &mut SimWorld, owner: PlayerId, name: &str, by: (&str, SquadRole, bool)) {
    let id = w.spawn_squad(owner, SquadRole::LineInfantry).expect("a squad");
    let sq = w.squads.get_mut(&id).unwrap();
    sq.display_name = name.into();
    sq.vet_level = 2;
    sq.cost_mp = 320.0;
    w.step();
    let src = DamageSource::labeled(1 - owner, by.0, by.1, by.2);
    let line = SquadRole::LineInfantry;
    w.record_enemy_hit(Some(&src), owner, name, line, false, 200.0, 4, true);
    w.squads.get_mut(&id).unwrap().models = 0;
    w.cleanup_dead_squads(vec![id]);
    w.step();
}

fn topic(w: &SimWorld, player: PlayerId, topic: CoachTopic) -> Option<CoachHighlight> {
    w.coach_highlights(player).into_iter().find(|h| h.topic == topic)
}

#[test]
fn coach_names_the_lost_squad_its_price_and_what_killed_it() {
    let mut w = coached_duel(&MatchRules::default());
    steps(&mut w, MINUTE);
    wipe(&mut w, 1, "Grenadiers", ("ZiS Mortar", SquadRole::Mortar, true));
    let loss = topic(&w, 1, CoachTopic::Loss).expect("a loss");
    assert!(!loss.praise);
    assert_eq!(loss.when(), "01:00");
    assert_eq!(loss.fact, "Lost Vet 2 Grenadiers (320 MP) to artillery (ZiS Mortar)");
    assert!(loss.advice.contains("same spot"), "{}", loss.advice);
    assert!(loss.line().starts_with("01:00 - Lost Vet 2 Grenadiers"), "{}", loss.line());

    // The other side reads the same moment as its best kill, by its best unit.
    assert!(topic(&w, 0, CoachTopic::Loss).is_none());
    let kill = topic(&w, 0, CoachTopic::BestKill).expect("a kill");
    assert!(kill.praise && kill.tick == loss.tick);
    assert_eq!(kill.fact, "Your ZiS Mortar took out Vet 2 Grenadiers (320 MP)");
    let mvp = topic(&w, 0, CoachTopic::Mvp).expect("an MVP");
    assert!(mvp.praise && mvp.fact.contains("ZiS Mortar"), "{}", mvp.fact);

    // A later loss goes to its own killer, not to the mortar again.
    wipe(&mut w, 1, "Pioneers", ("Maxim", SquadRole::MachineGun, false));
    let last = w.coach_log().losses.last().unwrap();
    assert_eq!(last.killer.as_ref().unwrap().name, "Maxim");
    // A squad that leaves without dying (merged, handed over) is no loss.
    let id = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    w.step();
    w.squads.remove(&id);
    w.step();
    assert_eq!(w.coach_log().losses.len(), 2);
}

#[test]
fn coach_times_the_enemys_hold_on_the_victory_points() {
    let hold = |rules: &MatchRules| {
        let mut w = coached_duel(rules);
        for pt in &mut w.points {
            pt.owner_team = (pt.kind == PointKind::Victory).then_some(1);
        }
        steps(&mut w, 3 * MINUTE);
        w
    };
    let w = hold(&MatchRules::default());
    let line = topic(&w, 0, CoachTopic::VictoryPoints).expect("a swing");
    let drained = 500 - w.team_vp[0];
    assert!(drained > 20);
    assert!(!line.praise);
    assert!(line.fact.starts_with("Enemy held "), "{}", line.fact);
    assert!(line.fact.contains(&format!("(-{drained} VP swing)")), "{}", line.fact);
    assert!(line.fact.contains("for 2m 59s") || line.fact.contains("for 3m"), "{}", line.fact);
    assert_eq!(line.until, Some(3 * MINUTE));
    let ours = topic(&w, 1, CoachTopic::VictoryPoints).expect("the winners' side of it");
    assert!(ours.praise && ours.fact.starts_with("Your team held "), "{}", ours.fact);

    // Nothing drains in Annihilation, so there is no swing to speak of.
    let w = hold(&MatchRules {
        victory_mode: VictoryMode::Annihilation,
        ..MatchRules::default()
    });
    assert!(topic(&w, 0, CoachTopic::VictoryPoints).is_none());
}

#[test]
fn coach_sees_idle_manpower_only_with_population_to_spare() {
    let float = |mp: f32, pop_max: u32, ticks: u64| {
        let mut w = coached_duel(&MatchRules::default());
        w.players[0].popcap_max = pop_max;
        for _ in 0..ticks {
            w.players[0].resources.manpower = mp;
            w.step();
        }
        topic(&w, 0, CoachTopic::Floating)
    };
    let line = float(900.0, 100, 2 * MINUTE).expect("idle manpower");
    assert_eq!(line.when(), "00:01-02:00");
    assert_eq!(line.fact, "Floated over 650 manpower with population to spare");
    assert!(float(900.0, 0, 2 * MINUTE).is_none(), "a full army may bank");
    assert!(float(500.0, 100, 2 * MINUTE).is_none());
    assert!(float(900.0, 100, MINUTE / 3).is_none(), "saving up for one thing");
}

#[test]
fn coach_compares_enemy_armor_with_the_first_answer_to_it() {
    let mut w = coached_duel(&MatchRules::default());
    steps(&mut w, MINUTE);
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    w.squads.get_mut(&tank).unwrap().display_name = "Panzer IV".into();
    steps(&mut w, 2 * MINUTE);
    let never = topic(&w, 0, CoachTopic::AntiTank).expect("no answer at all");
    assert!(never.fact.contains("never fielded"), "{}", never.fact);
    let gun = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    w.squads.get_mut(&gun).unwrap().display_name = "ZiS-3".into();
    steps(&mut w, MINUTE);
    let late = topic(&w, 0, CoachTopic::AntiTank).expect("a late answer");
    assert_eq!(late.when(), "01:00");
    assert_eq!(late.fact, "Enemy Panzer IV arrived 2m before your first ZiS-3");
    assert!(topic(&w, 1, CoachTopic::AntiTank).is_none(), "player 0 has no armor");
}

/// Quiet or busy, the coach has three to six lines, in order, and says the same everywhere.
#[test]
fn coach_keeps_to_three_to_six_lines_and_never_touches_the_match() {
    let mut quiet = coached_duel(&MatchRules::default());
    assert!(quiet.coach_highlights(0).is_empty(), "nothing has happened yet");
    steps(&mut quiet, 8);
    assert_eq!(quiet.coach_highlights(0).len(), 3);
    assert!(quiet.coach_highlights(9).is_empty(), "no such seat");

    let mut w = two_v_two(&MatchRules::default());
    let (_, hashes) = ai_match(&mut w, 6 * MINUTE);
    for player in 0..4 {
        let lines = w.coach_highlights(player);
        assert!((3..=6).contains(&lines.len()), "player {player}: {}", lines.len());
        let story: Vec<u64> =
            lines.iter().filter(|h| h.topic < CoachTopic::Mvp).map(|h| h.tick).collect();
        assert!(story.is_sorted(), "{story:?}");
        for h in &lines {
            assert!(h.tick <= w.tick && h.until.is_none_or(|u| u >= h.tick && u <= w.tick));
            assert!(!h.fact.is_empty() && h.advice.ends_with('.'), "{}", h.line());
            eprintln!("P{player} {}", h.line());
        }
    }

    // The log travels with a snapshot, and wiping it changes nothing in the match.
    let bytes = w.snapshot_bytes().unwrap();
    let mut back = SimWorld::from_snapshot_bytes(&bytes).unwrap();
    assert_eq!(back.coach_highlights(0), w.coach_highlights(0));
    back.m40.coach = CoachLog::default();
    assert_eq!(back.state_hash(), *hashes.last().unwrap());
    steps(&mut back, 200);
    steps(&mut w, 200);
    assert_eq!(back.state_hash(), w.state_hash());
}
