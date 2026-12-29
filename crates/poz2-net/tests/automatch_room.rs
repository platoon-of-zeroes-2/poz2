//! The room matched players meet in before an automatch starts, and matches against the AI, on
//! the IO-free session core.

use std::collections::BTreeMap;

use poz2_net::{
    AutomatchPlan, ConnId, NetMsg, Outbound, PlayerCard, PrivateEloStore, ReservedSeat, SeatStatus, ServerEvent,
    SessionConfig, SessionCore, SessionLobby, SessionPhase, TeamSize,
};
use poz2_sim::SimCommand;

fn seat(name: &str, team: u8, faction: &str) -> ReservedSeat {
    let card = PlayerCard { name: name.into(), global_elo: 1234.0, ..Default::default() };
    ReservedSeat { name: name.into(), team, faction_code: faction.into(), card: Some(card), ..Default::default() }
}

fn four() -> AutomatchPlan {
    AutomatchPlan {
        map: "4p_semois".into(),
        seats: vec![
            seat("ann", 0, "british"),
            seat("abe", 0, "soviet"),
            seat("bob", 1, "west_german"),
            seat("bea", 1, "german"),
        ],
        ..Default::default()
    }
}

const FOUR: [&str; 4] = ["ann", "abe", "bob", "bea"];

struct Room {
    core: SessionCore,
    now: u64,
    inbox: BTreeMap<ConnId, Vec<NetMsg>>,
    closed: Vec<ConnId>,
    events: Vec<ServerEvent>,
}

impl Room {
    fn new(team_size: TeamSize, plan: AutomatchPlan) -> Self {
        let cfg = SessionConfig {
            team_size,
            tick_hz: 0,
            rules: poz2_sim::MatchRules::default().with_team_pick(),
            automatch: Some(plan),
            ..SessionConfig::default()
        };
        Self {
            core: SessionCore::new(cfg, PrivateEloStore::in_memory()),
            now: 0,
            inbox: BTreeMap::new(),
            closed: Vec::new(),
            events: Vec::new(),
        }
    }

    /// All four are there; each one's connection is their place in [`FOUR`] plus one.
    fn full() -> Self {
        let mut room = Self::new(TeamSize::TwoVTwo, four());
        for (i, name) in FOUR.iter().enumerate() {
            room.join(i as ConnId + 1, name);
        }
        assert!(room.closed.is_empty());
        room
    }

    fn collect(&mut self) {
        for out in self.core.drain_outbound() {
            match out {
                Outbound::Send { to, msg } => {
                    for conn in to {
                        self.inbox.entry(conn).or_default().push(msg.clone());
                    }
                }
                Outbound::Close(conn) => self.closed.push(conn),
            }
        }
        self.events.extend(self.core.drain_events());
    }

    fn send(&mut self, conn: ConnId, msg: NetMsg) {
        self.core.on_message(conn, msg, self.now);
        self.collect();
    }

    fn join(&mut self, conn: ConnId, name: &str) {
        self.hello(conn, &format!(r#"{{"Hello":{{"name":"{name}"}}}}"#));
    }

    fn hello(&mut self, conn: ConnId, frame: &str) {
        self.core.on_connect(conn, self.now);
        self.send(conn, serde_json::from_str(frame).unwrap());
    }

    fn leave(&mut self, conn: ConnId) {
        self.core.on_disconnect(conn, self.now);
        self.collect();
    }

    fn wait(&mut self, ms: u64) {
        for _ in 0..ms / 10 {
            self.now += 10;
            self.core.update(self.now);
        }
        self.collect();
    }

    fn lobbies(&self, conn: ConnId) -> Vec<&SessionLobby> {
        let got = self.inbox.get(&conn).map_or(&[][..], Vec::as_slice);
        got.iter()
            .filter_map(|m| match m {
                NetMsg::Lobby(lobby) | NetMsg::Welcome { lobby, .. } | NetMsg::MatchStart { lobby } => Some(lobby),
                _ => None,
            })
            .collect()
    }

    fn dodge(&self) -> Option<(Vec<String>, Vec<String>)> {
        self.events.iter().find_map(|e| match e {
            ServerEvent::AutomatchDodged { dodgers, stayers, .. } => Some((dodgers.clone(), stayers.clone())),
            _ => None,
        })
    }

    fn started(&self) -> bool {
        self.core.phase() == SessionPhase::InMatch
    }
}

#[test]
fn the_countdown_runs_from_the_first_arrival_and_starts_the_match() {
    let mut room = Room::new(TeamSize::TwoVTwo, four());
    room.wait(5_000);
    assert_eq!(room.core.lobby().automatch_countdown_ms, None, "nobody is there yet");
    for (i, name) in FOUR.iter().enumerate() {
        room.join(i as ConnId + 1, name);
    }
    let lobby = room.core.lobby();
    assert!(lobby.is_automatch && !room.started());
    assert_eq!(lobby.automatch_countdown_ms, Some(30_000));
    room.inbox.clear();
    room.wait(3_000);
    let left: Vec<u64> = room.lobbies(1).iter().filter_map(|l| l.automatch_countdown_ms).collect();
    assert_eq!(left, [30_000 - 1_000, 30_000 - 2_000, 30_000 - 3_000], "once a second");
    room.wait(26_990);
    assert!(!room.started());
    room.wait(10);
    assert!(room.started());
    assert_eq!(room.core.lobby().automatch_countdown_ms, None);
    assert!(room.dodge().is_none());
    // Now it is a match like any other: leaving hands the army to the AI after a while.
    room.leave(1);
    assert!(room.dodge().is_none() && room.closed.is_empty());
}

#[test]
fn everybody_ready_starts_early_and_the_room_shows_cards_but_no_enemy_army() {
    let mut room = Room::full();
    let seen = *room.lobbies(1).last().unwrap();
    for seat in &seen.seats {
        assert_eq!(seat.card.as_ref().map(|c| (c.name.as_str(), c.global_elo)), Some((seat.name.as_str(), 1234.0)));
        assert_eq!(seat.loadout_hidden(), seat.team == 1, "{}", seat.name);
    }
    // Nor does somebody who only watches learn it.
    room.hello(9, r#"{"Hello":{"name":"eye","spectator":true}}"#);
    assert!(room.lobbies(9).iter().all(|l| l.seats.iter().all(|seat| seat.loadout_hidden())));

    room.send(1, NetMsg::ClaimStartSpot { spot_index: 1 });
    room.send(2, NetMsg::ClaimStartSpot { spot_index: 0 });
    room.send(2, NetMsg::ClaimStartSpot { spot_index: 0 });
    let picks = |conn: ConnId| {
        room.inbox[&conn].iter().rev().find_map(|m| match m {
            NetMsg::TeamStartPicks { picks, .. } => Some(picks.clone()),
            _ => None,
        })
    };
    let anns_seat = room.core.lobby().seats.iter().find(|s| s.name == "ann").unwrap().player_id;
    assert_eq!(picks(2), Some(vec![(anns_seat, 1)]), "the second click gave the other start back");
    assert_eq!((picks(3), picks(9)), (None, None));

    for msg in [NetMsg::ForceStart, NetMsg::SetMatchRules { rules: poz2_sim::MatchRules::default() }] {
        room.send(1, msg);
    }
    assert!(!room.started() && room.core.rules().is_team_pick(), "nobody runs a matchmaker's lobby");
    for conn in 1..=3 {
        room.send(conn, NetMsg::SetReady { ready: true });
    }
    assert!(!room.started());
    room.send(4, NetMsg::SetReady { ready: true });
    assert!(room.started());
    // The others left it to the room: each gets the lowest start their team has left.
    let starts = &room.core.rules().team_start_assignments;
    assert!(starts.contains(&(anns_seat - 1, 1)));
    assert_eq!(starts, &[(0, 1), (1, 0), (2, 0), (3, 1)]);
}

/// Issue #63: when the thirty seconds are over, everybody without a start is given one, and the
/// match says which.
#[test]
fn issue63_the_countdown_gives_a_start_to_everybody_who_has_none() {
    for picker in [None, Some(1), Some(4)] {
        let mut room = Room::full();
        if let Some(conn) = picker {
            room.send(conn, NetMsg::ClaimStartSpot { spot_index: 1 });
        }
        room.wait(30_000);
        assert!(room.started(), "{picker:?}");
        let lobby = *room.lobbies(2).last().unwrap();
        let mut seen: Vec<(u8, usize)> = Vec::new();
        for &(player, spot) in &lobby.rules.team_start_assignments {
            let seat = &lobby.seats[usize::from(player)];
            if picker.is_some_and(|conn| seat.name == FOUR[conn as usize - 1]) {
                assert_eq!(spot, 1, "{picker:?}: a claimed start stays claimed");
            }
            seen.push((seat.team, spot));
        }
        seen.sort_unstable();
        assert_eq!(seen, [(0, 0), (0, 1), (1, 0), (1, 1)], "{picker:?}");
    }
}

#[test]
fn whoever_leaves_the_room_calls_the_match_off_for_all() {
    let mut room = Room::full();
    room.wait(1_000);
    room.leave(3);
    let (dodgers, stayers) = room.dodge().unwrap();
    assert_eq!(dodgers, ["bob"]);
    assert_eq!(stayers.len(), 3);
    for conn in [1, 2, 4] {
        assert!(matches!(room.inbox[&conn].last(), Some(NetMsg::Error { message }) if message.contains("bob")));
        assert!(room.closed.contains(&conn));
    }
    // It is over for good, whoever comes back.
    room.events.clear();
    for conn in [1, 2, 4] {
        room.leave(conn);
    }
    room.join(20, "bob");
    room.wait(120_000);
    assert!(!room.started() && room.dodge().is_none() && room.closed.contains(&20));
}

#[test]
fn a_player_who_never_comes_is_the_dodger() {
    for countdown_ms in [0, 30_000] {
        let plan = AutomatchPlan { join_timeout_ms: 45_000, countdown_ms, ..four() };
        let mut room = Room::new(TeamSize::TwoVTwo, plan);
        for (conn, name) in [(1, "ann"), (2, "abe"), (3, "bob")] {
            room.join(conn, name);
        }
        room.wait(44_000);
        assert!(!room.started() && room.dodge().is_none(), "the countdown alone starts nothing");
        room.wait(1_010);
        assert_eq!(room.dodge().unwrap().0, ["bea"]);
        assert_eq!(room.closed.len(), 3);
    }
    // Late is fine.
    let mut room = Room::new(TeamSize::TwoVTwo, four());
    for (conn, name) in [(1, "ann"), (2, "abe"), (3, "bob")] {
        room.join(conn, name);
    }
    room.wait(40_000);
    room.join(4, "bea");
    assert!(room.started());
}

#[test]
fn a_reserved_seat_asks_for_the_key_and_the_build_it_was_queued_with() {
    let key = "ab".repeat(32);
    let mut plan = four();
    plan.seats[0].pubkey_hex = Some(key.clone());
    plan.seats[0].client_version = "1.0.0".into();
    let mut room = Room::new(TeamSize::TwoVTwo, plan);
    room.join(1, "ann");
    room.hello(2, r#"{"Hello":{"name":"ann","client_version":"1.0.0","pubkey_hex":"00"}}"#);
    room.hello(3, &format!(r#"{{"Hello":{{"name":"ann","client_version":"2.0.0","pubkey_hex":"{key}"}}}}"#));
    assert_eq!(room.closed, [1, 2, 3]);
    let frame = format!(r#"{{"Hello":{{"name":"Ann","client_version":"1.0.0","pubkey_hex":"{}"}}}}"#, key.to_uppercase());
    room.hello(4, &frame);
    assert_eq!(room.closed.len(), 3);
    let wire = serde_json::to_string(&room.core.lobby()).unwrap();
    assert!(!wire.contains(&key), "nobody is told the key");
}

#[test]
fn the_ai_fills_the_seats_of_a_match_against_it() {
    let plan = AutomatchPlan {
        map: "4p_semois".into(),
        seats: vec![seat("ann", 0, "british")],
        vs_ai: true,
        ai_difficulty: 14,
        ..Default::default()
    };
    let mut room = Room::new(TeamSize::TwoVTwo, plan);
    room.join(1, "ann");
    let lobby = room.core.lobby();
    let ai: Vec<_> = lobby.seats.iter().filter(|s| s.ai_difficulty == Some(14)).collect();
    assert_eq!(ai.len(), 3);
    assert!(ai.iter().all(|s| s.ready && s.name.starts_with("CPU ") && s.status == SeatStatus::AiTakeover));
    assert!(!room.started());
    room.send(1, NetMsg::SetReady { ready: true });
    assert!(room.started(), "the AI is always ready");

    // The first tick hands it its armies, and the player's game may order for it.
    let bundle = room.core.seal_tick().unwrap();
    let handed: Vec<u8> = bundle
        .player_commands
        .iter()
        .filter(|(_, c)| c.contains(&SimCommand::SetAiTakeover { enabled: true }))
        .map(|(pid, _)| *pid)
        .collect();
    let ids: Vec<u8> = room.core.lobby().seats.iter().filter(|s| s.ai_takeover).map(|s| s.player_id).collect();
    assert_eq!((handed.len(), &handed), (3, &ids));
    let me = room.core.lobby().ai_driver().unwrap();
    assert!(!ids.contains(&me));
    room.send(1, NetMsg::AiCommands { player_id: ids[0], commands: vec![SimCommand::Stop { squad_id: 7 }] });
    let bundle = room.core.seal_tick().unwrap();
    assert_eq!(bundle.player_commands, [(ids[0], vec![SimCommand::Stop { squad_id: 7 }])]);

    room.send(1, NetMsg::ReportResult { winning_team: 0 });
    assert_eq!(room.core.phase(), SessionPhase::Finished);
    assert!(room.core.elo().public_board().is_empty());
    assert!(!room.events.iter().any(|e| matches!(e, ServerEvent::EloUpdated(_))), "no rating for beating the AI");
    // Once more, with the same opponents.
    room.send(1, NetMsg::RequestRematch { swap_sides: false });
    room.send(1, NetMsg::SetReady { ready: true });
    assert!(room.started());
    assert_eq!(room.core.lobby().seats.iter().filter(|s| s.ai_takeover).count(), 3);
}
