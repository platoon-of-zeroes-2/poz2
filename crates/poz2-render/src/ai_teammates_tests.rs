use poz2_sim::{Faction, MatchSetup, SquadRole};

use super::*;
use crate::lobby::{GameOptions, OptionsRow, OptionsTab};

/// Player 0 is a person, with the computer of player 1 beside them and two against them.
fn world() -> SimWorld {
    let mut map = crate::fog::tests::flat_map();
    let point = map.info.points[0].clone();
    map.info.points.push(poz2_map::MapPoint { x: 0.0, owner_id: -1, ebp_name: "victory_point".into(), ..point });
    let mut w = SimWorld::from_map_with_setup(
        map,
        poz2_sim::ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 151,
            players: vec![(0, Faction::Soviet), (0, Faction::UsForces), (1, Faction::Wehrmacht), (1, Faction::Okw)],
        },
    );
    w.set_computer_players([1, 2, 3]);
    w.players[1].popcap_max = 200;
    w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    w
}

fn name(pid: PlayerId) -> String {
    format!("P{pid}")
}

#[test]
fn an_ai_teammate_answers_in_team_chat_once() {
    let mut w = world();
    let (mut chat, mut enemy, mut last, mut enemy_last) = (ChatState::default(), ChatState::default(), None, None);
    for (kind, text) in [
        (TacticalPingKind::Attack, "Attacking your mark."),
        (TacticalPingKind::Defend, "Moving to hold your mark."),
        (TacticalPingKind::Capture, "Taking the point at your mark."),
    ] {
        w.apply_commands(0, &[SimCommand::TacticalPing { kind, x: 5.0, z: 5.0 }]);
        w.step();
        // Several frames show one tick.
        for _ in 0..3 {
            show_call_answers(&mut chat, &mut last, &w, 0, name);
            show_call_answers(&mut enemy, &mut enemy_last, &w, 2, name);
        }
        let line = chat.messages.last().unwrap();
        assert_eq!((line.sender.as_str(), line.text.as_str(), line.team_only), ("P1", text, true));
        // A second ping right after gets no second answer.
        w.apply_commands(0, &[SimCommand::TacticalPing { kind, x: 5.0, z: 5.0 }]);
        w.step();
        show_call_answers(&mut chat, &mut last, &w, 0, name);
        for _ in 0..poz2_sim::match_play::team_calls::CALL_ANSWER_GAP_TICKS {
            w.step();
        }
    }
    assert_eq!(chat.messages.len(), 3);
    assert!(enemy.messages.is_empty());
}

#[test]
fn the_answers_are_an_option_that_is_on() {
    let row = OptionsRow::AiPingAnswers;
    let mut o = GameOptions::default();
    assert_eq!((row.label(), o.value_text(row).as_str()), ("AI Ping Acknowledgements", "On"));
    assert!(OptionsRow::ALL.contains(&row) && row.is_toggle() && row.tab() == OptionsTab::Gameplay);
    o.toggle(row);
    assert!(!o.ai_ping_answers);
    let back: GameOptions = serde_json::from_str(&serde_json::to_string(&o).unwrap()).unwrap();
    assert!(!back.ai_ping_answers);
    let old: GameOptions = serde_json::from_str("{}").unwrap();
    assert!(old.ai_ping_answers, "a file from before has them on");
}

#[test]
fn the_lobbys_stances_are_asked_for_until_the_match_has_them() {
    let mut w = world();
    let mut picked = PickedStances::new(BTreeMap::from([(1, AiStance::Defensive)]));
    let orders = picked.orders(&w);
    assert_eq!(orders, [SimCommand::SetAiStance { player: 1, stance: AiStance::Defensive }]);
    w.step();
    assert!(picked.orders(&w).is_empty(), "on its way");
    for _ in 0..RESEND_TICKS {
        w.step();
    }
    assert_eq!(picked.orders(&w), orders, "lost: asked again");
    w.apply_commands(0, &orders);
    assert_eq!(w.ai_stance(1), AiStance::Defensive);
    assert!(picked.orders(&w).is_empty() && picked.left.is_empty());
    // What the player picks in the match stays.
    w.apply_commands(0, &[SimCommand::SetAiStance { player: 1, stance: AiStance::Aggressive }]);
    for _ in 0..2 * RESEND_TICKS {
        w.step();
        assert!(picked.orders(&w).is_empty());
    }
    let mut early = PickedStances::new(BTreeMap::from([(1, AiStance::Defensive)]));
    early.forget(1);
    assert!(early.orders(&w).is_empty());
    assert!(PickedStances::new(BTreeMap::from([(1, AiStance::Balanced)])).left.is_empty());
    // A server that drops the order is not asked for ever.
    let mut unheard = PickedStances::new(BTreeMap::from([(1, AiStance::Defensive)]));
    while w.tick <= ASK_UNTIL_TICK {
        w.step();
    }
    assert!(unheard.orders(&w).is_empty() && unheard.left.is_empty());
}

#[test]
fn the_profile_keeps_the_stances_and_older_files_have_none() {
    let old: crate::lobby::UserProfileStore = serde_json::from_str(r#"{"profiles":[{"name":"Default"}]}"#).unwrap();
    assert!(old.ai_mate_stances.is_empty());
    let mut store = crate::lobby::UserProfileStore::default();
    assert!(!serde_json::to_string(&store).unwrap().contains("ai_mate_stances"));
    store.ai_mate_stances.insert(3, AiStance::SupportPlayer);
    let back: crate::lobby::UserProfileStore = serde_json::from_str(&serde_json::to_string(&store).unwrap()).unwrap();
    assert_eq!(back.ai_mate_stances, store.ai_mate_stances);
    // Its panel line is one a player can read at a glance.
    assert!(AiStance::ALL.iter().all(|s| stance_hint(*s).starts_with(s.label()) && stance_hint(*s).len() <= 46));
}
