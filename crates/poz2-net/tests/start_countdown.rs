//! The five seconds between Start and the match, in which every player may still call it off:
//! on a LAN/P2P host with real clients on 127.0.0.1, and in a session with a clock of its own.

use std::collections::BTreeMap;
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    ClientMsg, ConnId, DraftMode, HostEvent, LobbySlot, MatchLobbyConfig, NetClient, NetHost, NetMsg, Outbound,
    PrivateEloStore, RejectKind, START_COUNTDOWN_MS, ServerMsg, SessionConfig, SessionCore, SessionLobby,
    SessionPhase, SlotController, TeamSize, default_ai_level,
};

const WAIT: Duration = Duration::from_secs(15);

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

// ---- LAN and P2P host ------------------------------------------------------------------

const HOST: u8 = 1;

fn slot(player_id: u8, team: u8, controller: SlotController) -> LobbySlot {
    LobbySlot {
        player_id,
        team,
        faction_code: if team == 0 { "soviet" } else { "german" }.into(),
        controller,
        ready: false,
        ai_level: default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    }
}

/// A 2v2 with the host in seat 1 and the AI in seat 4. Guests take seat 3 (Axis), then 2.
fn room() -> NetHost {
    let lobby = MatchLobbyConfig {
        match_id: 94,
        map_path: "data/maps/4p_semois".into(),
        seed: 1,
        slots: vec![
            slot(HOST, 0, SlotController::Human { name: "Host".into(), connected: true }),
            slot(3, 1, SlotController::Empty),
            slot(2, 0, SlotController::Empty),
            slot(4, 1, SlotController::TacticalAi),
        ],
        started: false,
        rules: poz2_sim::MatchRules::default(),
        host_release: None,
        active_mods: Vec::new(),
        mod_set_hash: String::new(),
        stats_hash: String::new(),
        start_picks: Vec::new(),
        map_sides_randomized: false,
        swap_map_sides: false,
        launch_countdown_ms: None,
        tuning_mods: Default::default(),
    };
    NetHost::bind("127.0.0.1:0", lobby).unwrap()
}

struct Guest {
    client: NetClient,
    seat: u8,
    lobby: MatchLobbyConfig,
    /// Every value of the countdown this guest was sent, in order, without repeats.
    seconds: Vec<Option<u32>>,
    errors: Vec<String>,
}

impl Guest {
    fn join(host: &NetHost, name: &str) -> Self {
        let client = NetClient::connect(&host.local_addr().unwrap().to_string(), name, None).unwrap();
        let start = Instant::now();
        loop {
            for msg in client.poll_messages() {
                if let ServerMsg::Welcome { assigned_player_id, lobby, .. } = msg {
                    return Self { client, seat: assigned_player_id, lobby, seconds: vec![None], errors: Vec::new() };
                }
            }
            assert!(start.elapsed() < WAIT, "{name} was not let in");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn sees(&mut self, what: &str, pred: impl Fn(&Self) -> bool) {
        until(what, || {
            for msg in self.client.poll_messages() {
                match msg {
                    ServerMsg::LobbyUpdated { lobby } | ServerMsg::MatchStarted { lobby } => {
                        if self.seconds.last() != Some(&lobby.launch_countdown_ms) {
                            self.seconds.push(lobby.launch_countdown_ms);
                        }
                        self.lobby = lobby;
                    }
                    ServerMsg::Error { message } => self.errors.push(message),
                    _ => {}
                }
            }
            pred(self)
        });
    }

    fn counting(&self) -> bool {
        self.lobby.launch_countdown_ms.is_some()
    }
}

/// The host's lobby with two guests in it, and everybody watching the countdown.
fn counting_room() -> (NetHost, Guest, Guest) {
    let host = room();
    let (mut ann, mut bob) = (Guest::join(&host, "ann"), Guest::join(&host, "bob"));
    host.begin_start().unwrap();
    for guest in [&mut ann, &mut bob] {
        guest.sees("the countdown", Guest::counting);
    }
    assert!(!host.lobby().started);
    let _ = host.poll_events();
    (host, ann, bob)
}

/// Everybody who is still there reads `why` and is back in an idle lobby, which can start again.
fn called_off(host: &NetHost, guests: &mut [&mut Guest], why: &str) {
    let mut told = Vec::new();
    until("the host hears of it", || {
        told.extend(host.poll_events());
        told.iter().any(|event| matches!(event, HostEvent::StartCancelled { message } if message == why))
    });
    for guest in guests {
        guest.sees("an idle lobby", |guest| !guest.counting());
        assert_eq!(guest.errors, [why], "each guest reads it once");
        assert!(!guest.lobby.started && guest.client.is_connected());
    }
    assert_eq!(RejectKind::of(why), RejectKind::Other, "nobody was thrown out");
    assert_eq!(host.lobby().launch_countdown_ms, None);
    assert!(!host.lobby().started);
}

#[test]
fn the_host_counts_down_five_seconds_for_everybody_and_starts() {
    let host = room();
    let (mut ann, mut bob) = (Guest::join(&host, "ann"), Guest::join(&host, "bob"));
    let pressed = Instant::now();
    host.begin_start().unwrap();
    assert_eq!(host.lobby().launch_countdown_ms, Some(START_COUNTDOWN_MS));
    // A second press is no second countdown, and no short cut.
    host.begin_start().unwrap();
    for guest in [&mut ann, &mut bob] {
        guest.sees("the match", |guest| guest.lobby.started);
        assert_eq!(guest.seconds, [None, Some(5000), Some(4000), Some(3000), Some(2000), Some(1000), None]);
        assert!(guest.errors.is_empty());
    }
    let took = pressed.elapsed();
    assert!(took >= Duration::from_millis(4_900), "started after {took:?}");
    let events = host.poll_events();
    assert_eq!(events.iter().filter(|event| **event == HostEvent::MatchStarted).count(), 1);
    assert!(!host.cancel_start(HOST), "too late");
}

#[test]
fn any_guest_calls_the_start_off_and_everybody_reads_who() {
    let (host, mut ann, mut bob) = counting_room();
    bob.client.send(ClientMsg::CancelStart).unwrap();
    called_off(&host, &mut [&mut ann, &mut bob], "Start cancelled by bob");
    // The host tries again; this time the host changes their mind.
    host.begin_start().unwrap();
    ann.sees("the second countdown", Guest::counting);
    bob.sees("the second countdown", Guest::counting);
    ann.errors.clear();
    bob.errors.clear();
    assert!(host.cancel_start(HOST));
    called_off(&host, &mut [&mut ann, &mut bob], "Start cancelled by Host");
    assert!(!host.cancel_start(HOST), "nothing left to call off");
    // Out of a countdown the button is a dud, not an error.
    ann.client.send(ClientMsg::CancelStart).unwrap();
    ann.client.send(ClientMsg::UpdateSlot { player_id: ann.seat, faction_code: None, team: None, ready: Some(true) }).unwrap();
    ann.sees("ready", |guest| guest.lobby.slots.iter().any(|slot| slot.player_id == guest.seat && slot.ready));
    assert_eq!(ann.errors.len(), 1);
}

#[test]
fn a_guest_who_leaves_or_changes_teams_calls_the_start_off() {
    let (host, mut ann, bob) = counting_room();
    drop(bob);
    called_off(&host, &mut [&mut ann], "Start cancelled: bob left");

    let (host, mut ann, mut bob) = counting_room();
    // Into the AI's seat: every other one is taken.
    bob.client.send(ClientMsg::SwitchTeam).unwrap();
    called_off(&host, &mut [&mut ann, &mut bob], "Start cancelled: bob switched teams");
}

#[test]
fn what_would_refuse_a_start_also_stops_a_running_one() {
    let (host, mut ann, mut bob) = counting_room();
    let german = ClientMsg::UpdateSlot { player_id: bob.seat, faction_code: Some("german".into()), team: None, ready: None };
    bob.client.send(german).unwrap();
    bob.sees("the end of the countdown", |guest| !guest.counting());
    let why = bob.errors[0].clone();
    assert!(why.starts_with("Start cancelled: ") && why.contains("Team 1 has both"), "{why}");
    called_off(&host, &mut [&mut ann, &mut bob], &why);
    assert!(host.begin_start().is_err(), "and it is refused as before");
    assert_eq!(host.lobby().launch_countdown_ms, None);

    let (host, mut ann, mut bob) = counting_room();
    host.set_map("data/maps/4p_other".into(), 4);
    called_off(&host, &mut [&mut ann, &mut bob], "Start cancelled: the map was changed");
}

#[test]
fn alone_against_the_ai_there_is_nobody_to_wait_for() {
    let host = room();
    host.begin_start().unwrap();
    assert!(host.lobby().started);
    assert_eq!(host.lobby().launch_countdown_ms, None);
}

#[test]
fn a_lobby_from_an_older_host_has_no_countdown() {
    let lobby = room().lobby();
    let json = serde_json::to_value(&lobby).unwrap();
    assert!(json.get("launch_countdown_ms").is_none(), "and an older guest is sent nothing new");
    assert_eq!(serde_json::from_value::<MatchLobbyConfig>(json).unwrap(), lobby);
}

// ---- sessions --------------------------------------------------------------------------

/// Seats 1 and 2, the lobby host and an enemy, and a spectator. Connection 3 is ANN's mate.
const ANN: ConnId = 1;
const BOB: ConnId = 2;
const EYE: ConnId = 9;

struct Session {
    core: SessionCore,
    now: u64,
    inbox: BTreeMap<ConnId, Vec<NetMsg>>,
}

impl Session {
    fn new(players: &[ConnId]) -> Self {
        let cfg = SessionConfig { team_size: TeamSize::TwoVTwo, tick_hz: 0, spectator_delay_ticks: 0, ..SessionConfig::default() };
        let mut session =
            Self { core: SessionCore::new(cfg, PrivateEloStore::in_memory()), now: 50, inbox: BTreeMap::new() };
        for conn in players {
            session.core.on_connect(*conn, 0);
            let hello = format!(r#"{{"Hello":{{"name":"p{conn}","spectator":{}}}}}"#, *conn == EYE);
            session.send(*conn, serde_json::from_str(&hello).unwrap());
        }
        session.inbox.clear();
        session
    }

    fn deliver(&mut self) {
        for out in self.core.drain_outbound() {
            if let Outbound::Send { to, msg } = out {
                for conn in to {
                    self.inbox.entry(conn).or_default().push(msg.clone());
                }
            }
        }
    }

    fn send(&mut self, conn: ConnId, msg: NetMsg) {
        self.core.on_message(conn, msg, self.now);
        self.deliver();
    }

    /// Let `ms` pass in the small steps of a server's loop.
    fn wait(&mut self, ms: u64) {
        for _ in 0..ms / 10 {
            self.now += 10;
            self.core.update(self.now);
        }
        self.deliver();
    }

    fn errors(&self, conn: ConnId) -> Vec<&str> {
        let got = self.inbox.get(&conn).into_iter().flatten();
        got.filter_map(|msg| if let NetMsg::Error { message } = msg { Some(message.as_str()) } else { None }).collect()
    }

    fn lobbies(&self, conn: ConnId) -> Vec<&SessionLobby> {
        let got = self.inbox.get(&conn).into_iter().flatten();
        got.filter_map(|msg| if let NetMsg::Lobby(lobby) = msg { Some(lobby) } else { None }).collect()
    }

    fn called_off(&mut self, readers: &[ConnId], why: &str) {
        for conn in readers {
            assert_eq!(self.errors(*conn), [why], "p{conn}");
            assert_eq!(self.lobbies(*conn).last().unwrap().launch_countdown_ms, None, "p{conn}");
        }
        self.wait(10_000);
        assert_eq!(self.core.phase(), SessionPhase::Lobby, "it stays off");
    }
}

#[test]
fn a_session_counts_down_five_seconds_for_everybody_and_starts() {
    let mut session = Session::new(&[ANN, BOB, EYE]);
    let map = session.core.lobby().map;
    session.send(ANN, NetMsg::ForceStart);
    assert_eq!(session.core.phase(), SessionPhase::Lobby);
    session.wait(2_000);
    session.send(ANN, NetMsg::ForceStart);
    session.wait(2_990);
    assert_eq!(session.core.phase(), SessionPhase::Lobby, "the second press neither restarts nor skips it");
    session.wait(10);
    assert_eq!(session.core.phase(), SessionPhase::InMatch);
    for conn in [ANN, BOB, EYE] {
        let seconds: Vec<Option<u32>> = session.lobbies(conn).iter().map(|lobby| lobby.launch_countdown_ms).collect();
        assert_eq!(seconds, [5000, 4000, 3000, 2000, 1000].map(Some), "p{conn}");
        let start = session.inbox[&conn].iter().find_map(|msg| match msg {
            NetMsg::MatchStart { lobby } => Some(lobby),
            _ => None,
        });
        let start = start.expect("the match start");
        assert_eq!(start.launch_countdown_ms, None);
        assert!(start.map.is_some() && start.map == map, "it is on the map the lobby had all along");
    }
}

#[test]
fn any_session_player_calls_the_start_off_and_a_spectator_does_not() {
    let mut session = Session::new(&[ANN, BOB, EYE]);
    let map = session.core.lobby().map;
    session.send(ANN, NetMsg::ForceStart);
    session.wait(1_000);
    session.send(EYE, NetMsg::CancelStart);
    assert!(session.core.lobby().launch_countdown_ms.is_some());
    session.inbox.clear();
    session.send(BOB, NetMsg::CancelStart);
    session.called_off(&[ANN, BOB, EYE], "Start cancelled by p2");
    assert_eq!(session.core.lobby().map, map, "the lobby keeps its map");

    // The next start counts from the top.
    session.send(ANN, NetMsg::ForceStart);
    assert_eq!(session.core.lobby().launch_countdown_ms, Some(START_COUNTDOWN_MS));
    session.inbox.clear();
    session.send(ANN, NetMsg::CancelStart);
    session.called_off(&[ANN, BOB], "Start cancelled by p1");
    session.inbox.clear();
    session.send(BOB, NetMsg::CancelStart);
    assert!(session.inbox.is_empty(), "nothing left to call off");
}

#[test]
fn a_session_player_who_leaves_or_changes_teams_calls_the_start_off() {
    let mut session = Session::new(&[ANN, BOB, 3]);
    session.send(ANN, NetMsg::ForceStart);
    session.inbox.clear();
    session.core.on_disconnect(BOB, session.now);
    session.deliver();
    session.called_off(&[ANN, 3], "Start cancelled: p2 left");

    let mut session = Session::new(&[ANN, BOB, 3]);
    session.send(ANN, NetMsg::ForceStart);
    session.inbox.clear();
    session.send(3, NetMsg::SwitchTeam { player_id: None });
    session.called_off(&[ANN, BOB, 3], "Start cancelled: p3 switched teams");
}

#[test]
fn an_army_of_the_wrong_side_stops_a_running_session_start() {
    let mut session = Session::new(&[ANN, BOB]);
    session.send(ANN, NetMsg::ForceStart);
    session.inbox.clear();
    session.send(BOB, NetMsg::SetLoadout { faction_code: Some("soviet".into()), commanders: None, bulletins: None });
    let why = session.errors(ANN)[0].to_string();
    assert!(why.starts_with("Start cancelled: "), "{why}");
    session.called_off(&[ANN, BOB], &why);
}

#[test]
fn a_late_player_joins_the_countdown_and_no_draft_opens_under_it() {
    let mut session = Session::new(&[ANN, BOB]);
    session.send(ANN, NetMsg::ForceStart);
    session.wait(1_000);
    session.core.on_connect(3, session.now);
    session.send(3, serde_json::from_str(r#"{"Hello":{"name":"p3"}}"#).unwrap());
    assert_eq!(session.lobbies(3).last().unwrap().launch_countdown_ms, Some(4000));
    session.inbox.clear();
    session.send(ANN, NetMsg::StartDraft { mode: DraftMode::RollUntilReady });
    assert_eq!(session.errors(ANN).len(), 1);
    session.wait(4_000);
    assert_eq!(session.core.phase(), SessionPhase::InMatch);
}

#[test]
fn a_refused_session_start_counts_nothing_down() {
    let mut session = Session::new(&[ANN]);
    session.send(ANN, NetMsg::ForceStart);
    assert_eq!(session.errors(ANN), ["both teams need a player"]);
    assert_eq!(session.core.lobby().launch_countdown_ms, None);
}

/// A lobby stays started after its match. The next start is the rematch: every guest hears of
/// it, at once.
#[test]
fn a_rematch_reaches_every_guest_without_a_countdown() {
    let host = room();
    let mut guests = [Guest::join(&host, "ann"), Guest::join(&host, "bob")];
    host.start_match().unwrap();
    for guest in &mut guests {
        guest.sees("the first match", |g| g.lobby.started);
    }
    let _ = host.poll_events();
    host.begin_start().unwrap();
    assert!(host.poll_events().contains(&HostEvent::MatchStarted));
    for guest in &guests {
        let mut again = false;
        until("the rematch", || {
            again |= guest.client.poll_messages().iter().any(|msg| matches!(msg, ServerMsg::MatchStarted { .. }));
            again
        });
    }
    assert!(host.lobby().started && host.lobby().launch_countdown_ms.is_none());
}
