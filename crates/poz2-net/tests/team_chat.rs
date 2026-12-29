//! Team chat stays on its team, on the session server and on a LAN host, and nobody can flood
//! either of them.

use std::collections::BTreeMap;
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    CHAT_BURST, CHAT_WINDOW_MS, ClientMsg, ConnId, DraftMode, GamePeer, GameServer, HostEvent, LobbySlot,
    MAX_CHAT_CHARS, MatchLobbyConfig, NetClient, NetHost, NetMsg, Outbound, PeerConfig, PeerEvent, PrivateEloStore,
    ServerMsg, SessionConfig, SessionCore, SessionPhase, SlotController, TeamSize,
};

/// Seats fill team 0, team 1, team 0, team 1.
const ANN: ConnId = 1;
const BOB: ConnId = 2;
const ANNS_MATE: ConnId = 3;
const BOBS_MATE: ConnId = 4;
const EYE: ConnId = 5;
const EVERYONE: [ConnId; 5] = [ANN, BOB, ANNS_MATE, BOBS_MATE, EYE];

struct Room {
    core: SessionCore,
    now: u64,
    inbox: BTreeMap<ConnId, Vec<NetMsg>>,
}

impl Room {
    fn new(spectator_delay_ticks: u64) -> Self {
        let cfg = SessionConfig { tick_hz: 0, spectator_delay_ticks, start_countdown_ms: 0, ..SessionConfig::default() };
        let mut room =
            Self { core: SessionCore::new(cfg, PrivateEloStore::in_memory()), now: 0, inbox: BTreeMap::new() };
        for conn in EVERYONE {
            room.core.on_connect(conn, 0);
            let hello = format!(r#"{{"Hello":{{"name":"p{conn}","spectator":{}}}}}"#, conn == EYE);
            room.send(conn, serde_json::from_str(&hello).unwrap());
        }
        room
    }

    fn send(&mut self, conn: ConnId, msg: NetMsg) {
        self.core.on_message(conn, msg, self.now);
        for out in self.core.drain_outbound() {
            match out {
                Outbound::Send { to, msg } => {
                    for conn in to {
                        self.inbox.entry(conn).or_default().push(msg.clone());
                    }
                }
                Outbound::Close(conn) => panic!("conn {conn} was thrown out"),
            }
        }
    }

    /// Who reads `text` when `conn` sends it, and what the line says about its sender.
    fn say(&mut self, conn: ConnId, text: &str, team_only: bool) -> (Vec<ConnId>, Option<(bool, Option<u8>)>) {
        // Everyone waits long enough to talk again.
        self.now += CHAT_WINDOW_MS;
        self.inbox.clear();
        self.send(conn, NetMsg::Chat { text: text.into(), team_only });
        let mut line = None;
        let mut readers = Vec::new();
        for (conn, got) in &self.inbox {
            for msg in got {
                if let NetMsg::ChatFrom { text: read, team_only, sender_team, .. } = msg {
                    assert_eq!(read, text);
                    readers.push(*conn);
                    line = Some((*team_only, *sender_team));
                }
            }
        }
        (readers, line)
    }

    fn errors(&self, conn: ConnId) -> usize {
        self.inbox.get(&conn).map_or(0, |got| got.iter().filter(|m| matches!(m, NetMsg::Error { .. })).count())
    }

    fn check_team_lines(&mut self) {
        let phase = self.core.phase();
        assert_eq!(self.say(ANN, "push left", true), (vec![ANN, ANNS_MATE], Some((true, Some(0)))), "{phase:?}");
        assert_eq!(self.say(BOBS_MATE, "mines", true), (vec![BOB, BOBS_MATE], Some((true, Some(1)))), "{phase:?}");
        assert_eq!(self.say(EYE, "psst", true), (vec![], None), "{phase:?}: a spectator has no team");
        assert_eq!(self.errors(EYE), 1);
        assert_eq!(self.say(EYE, "hello", false), (EVERYONE.to_vec(), Some((false, None))), "{phase:?}");
    }
}

#[test]
fn a_team_line_reaches_the_team_and_nobody_else_in_every_phase() {
    let mut room = Room::new(0);
    room.check_team_lines();
    assert_eq!(room.say(BOB, "gl hf", false), (EVERYONE.to_vec(), Some((false, Some(1)))));

    room.send(ANN, NetMsg::StartDraft { mode: DraftMode::RollUntilReady });
    assert_eq!(room.core.phase(), SessionPhase::Drafting);
    // The draft deals the teams anew.
    let lobby = room.core.lobby();
    let team = |conn: ConnId| lobby.seats.iter().find(|s| s.name == format!("p{conn}")).unwrap().team;
    let mates: Vec<ConnId> = (1..=4).filter(|conn| team(*conn) == team(ANN)).collect();
    assert_eq!(room.say(ANN, "take the bridge", true), (mates, Some((true, Some(team(ANN))))));

    let mut room = Room::new(0);
    room.send(ANN, NetMsg::ForceStart);
    assert_eq!(room.core.phase(), SessionPhase::InMatch);
    room.check_team_lines();
    for conn in [ANN, BOB, ANNS_MATE] {
        room.send(conn, NetMsg::ReportResult { winning_team: 0 });
    }
    assert_eq!(room.core.phase(), SessionPhase::Finished);
    room.check_team_lines();
}

#[test]
fn delayed_spectators_never_read_a_team_line_not_even_late() {
    let mut room = Room::new(3);
    room.send(ANN, NetMsg::ForceStart);
    assert_eq!(room.say(ANN, "king tiger", true).0, [ANN, ANNS_MATE]);
    assert_eq!(room.say(ANN, "nice shot", false).0, [ANN, BOB, ANNS_MATE, BOBS_MATE]);
    room.inbox.clear();
    for _ in 0..10 {
        room.core.seal_tick().unwrap();
    }
    room.send(ANN, NetMsg::Ping { seq: 1 });
    let wire = serde_json::to_string(&room.inbox[&EYE]).unwrap();
    assert!(wire.contains("nice shot") && !wire.contains("king tiger"));
}

#[test]
fn a_flood_is_dropped_with_a_word_to_its_sender_only() {
    let mut room = Room::new(0);
    for n in 0..CHAT_BURST + 3 {
        room.now = n as u64 * 10;
        room.send(ANN, NetMsg::Chat { text: format!("line {n}"), team_only: n % 2 == 0 });
    }
    let lines = |room: &Room, conn| {
        room.inbox[&conn].iter().filter(|m| matches!(m, NetMsg::ChatFrom { .. })).count()
    };
    assert_eq!(lines(&room, ANNS_MATE), CHAT_BURST);
    assert_eq!((room.errors(ANN), room.errors(ANNS_MATE), room.errors(BOB)), (3, 0, 0));
    // The others have their own allowance, and the window slides.
    room.send(BOB, NetMsg::Chat { text: "calm down".into(), team_only: false });
    assert_eq!(room.errors(BOB), 0);
    room.now = CHAT_WINDOW_MS;
    room.inbox.clear();
    room.send(ANN, NetMsg::Chat { text: "sorry".into(), team_only: false });
    assert_eq!((lines(&room, BOB), room.errors(ANN)), (1, 0));
    room.send(ANN, NetMsg::Chat { text: "again".into(), team_only: false });
    assert_eq!(room.errors(ANN), 1, "only the first line has left the window");
}

#[test]
fn lines_are_cleaned_before_anybody_reads_them() {
    let mut room = Room::new(0);
    room.send(ANN, NetMsg::Chat { text: " \u{1b}[31m\u{7} \n".into(), team_only: false });
    room.send(ANN, NetMsg::Chat { text: "\n\t\u{0}".into(), team_only: false });
    room.send(ANN, NetMsg::Chat { text: "é".repeat(5_000), team_only: false });
    let read: Vec<&String> = room.inbox[&BOB]
        .iter()
        .filter_map(|m| if let NetMsg::ChatFrom { text, .. } = m { Some(text) } else { None })
        .collect();
    assert_eq!(read, ["[31m", &"é".repeat(MAX_CHAT_CHARS)]);
}

const WAIT: Duration = Duration::from_secs(10);

#[test]
fn a_peer_sends_both_kinds_over_the_wire() {
    let cfg = SessionConfig { team_size: TeamSize::OneVOne, tick_hz: 0, start_countdown_ms: 0, ..SessionConfig::default() };
    let server = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let join = |name: &str| {
        let mut peer = GamePeer::connect(&addr, PeerConfig { name: name.into(), ..PeerConfig::default() }).unwrap();
        let start = Instant::now();
        while peer.player_id().is_none() {
            assert!(start.elapsed() < WAIT);
            peer.poll();
            thread::sleep(Duration::from_millis(2));
        }
        peer
    };
    let (mut ann, mut bob) = (join("Ann"), join("Bob"));
    ann.send_chat_scoped("secret", true).unwrap();
    ann.send_chat("hello").unwrap();
    let start = Instant::now();
    let mut read = Vec::new();
    while !read.iter().any(|(text, _)| text == "hello") {
        assert!(start.elapsed() < WAIT);
        for event in bob.poll() {
            if let PeerEvent::Net(NetMsg::ChatFrom { text, team_only, .. }) = event {
                read.push((text, team_only));
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(read, [("hello".to_string(), false)]);
}

/// Seats 1 and 2 are team 0, seats 3 and 4 team 1. The hosting player has seat 1.
fn lan_host() -> NetHost {
    let slot = |player_id: u8, controller| LobbySlot {
        player_id,
        team: (player_id - 1) / 2,
        faction_code: if player_id < 3 { "soviet" } else { "german" }.into(),
        controller,
        ready: false,
        ai_level: poz2_net::default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    };
    let lobby = MatchLobbyConfig {
        match_id: 1,
        map_path: "data/maps/4p_test".into(),
        seed: 1,
        slots: vec![
            slot(1, SlotController::Human { name: "Host".into(), connected: true }),
            slot(2, SlotController::Empty),
            slot(3, SlotController::Empty),
            slot(4, SlotController::Empty),
        ],
        started: false,
        start_picks: Vec::new(),
        map_sides_randomized: false,
        swap_map_sides: false,
        launch_countdown_ms: None,
        tuning_mods: Default::default(),
        rules: poz2_sim::MatchRules::default(),
        host_release: None,
        active_mods: Vec::new(),
        mod_set_hash: String::new(),
        stats_hash: String::new(),
    };
    NetHost::bind("127.0.0.1:0", lobby).unwrap()
}

/// Everything `client` was sent up to the answer to its ping: `(text, team_only)` of the lines
/// and the number of refusals.
fn read_lan(client: &NetClient, seq: u32) -> (Vec<(String, bool)>, usize) {
    client.send(ClientMsg::Ping { seq }).unwrap();
    let (mut lines, mut refusals) = (Vec::new(), 0);
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < WAIT);
        for msg in client.poll_messages() {
            match msg {
                ServerMsg::Chat { text, team_only, .. } => lines.push((text, team_only)),
                ServerMsg::Error { .. } => refusals += 1,
                ServerMsg::Pong { seq: s } if s == seq => return (lines, refusals),
                _ => {}
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_lan_host_keeps_team_lines_on_the_team_too() {
    let host = lan_host();
    let addr = host.local_addr().unwrap().to_string();
    let clients: Vec<NetClient> = ["Mate", "Foe1", "Foe2"]
        .iter()
        .map(|name| {
            let client = NetClient::connect(&addr, name, None).unwrap();
            // Its seat is taken once the welcome is there.
            read_lan(&client, 1);
            client
        })
        .collect();
    let hosts_lines = || -> Vec<String> {
        let events = host.poll_events().into_iter();
        events.filter_map(|e| if let HostEvent::Chat { text, .. } = e { Some(text) } else { None }).collect()
    };
    let say = |client: &NetClient, text: &str, team_only| {
        client.send(ClientMsg::Chat { text: text.into(), team_only }).unwrap();
        read_lan(client, 2)
    };
    let line = |text: &str, team_only| vec![(text.to_string(), team_only)];
    assert_eq!(say(&clients[1], "axis only", true), (line("axis only", true), 0));
    assert_eq!(read_lan(&clients[2], 3).0, line("axis only", true));
    assert!(read_lan(&clients[0], 3).0.is_empty());
    assert!(hosts_lines().is_empty(), "the hosting player is an enemy");
    say(&clients[0], "allies only", true);
    assert!(read_lan(&clients[1], 4).0.is_empty() && read_lan(&clients[2], 4).0.is_empty());
    assert_eq!(hosts_lines(), ["allies only"]);

    for n in 0..CHAT_BURST + 1 {
        clients[2].send(ClientMsg::Chat { text: format!("{n}"), team_only: false }).unwrap();
    }
    let (lines, refusals) = read_lan(&clients[2], 5);
    assert_eq!((lines.len(), refusals), (CHAT_BURST, 1));
    assert_eq!(hosts_lines().len(), CHAT_BURST);
}

/// The hosting player's own lines: team lines stay on the team, all lines reach every guest, and
/// nobody can be made to say something they did not.
#[test]
fn a_lan_host_talks_to_the_team_or_to_everybody() {
    let host = lan_host();
    let addr = host.local_addr().unwrap().to_string();
    let clients: Vec<NetClient> = ["Mate", "Foe1", "Foe2"]
        .iter()
        .map(|name| {
            let client = NetClient::connect(&addr, name, None).unwrap();
            read_lan(&client, 1);
            client
        })
        .collect();
    let _ = host.poll_events();
    let (me, guest) = (1, 2);
    let read = |seq: u32| clients.iter().map(|c| read_lan(c, seq).0).collect::<Vec<_>>();
    let line = |text: &str, team_only| vec![(text.to_string(), team_only)];

    assert!(host.send_chat(me, "  flank left\n", true));
    assert_eq!(read(2), [line("flank left", true), vec![], vec![]]);
    assert!(host.send_chat(me, "gl hf", false));
    assert_eq!(read(3), [line("gl hf", false), line("gl hf", false), line("gl hf", false)]);

    assert!(!host.send_chat(me, " \n\t", false), "nothing to read");
    assert!(!host.send_chat(guest, "I am a guest", false), "a guest speaks for themselves");
    assert!(!host.send_chat(99, "nobody", false));
    assert_eq!(read(4), [vec![], vec![], vec![]]);
    let heard = host.poll_events().into_iter().any(|e| matches!(e, HostEvent::Chat { .. }));
    assert!(!heard, "the host has read their own line already");
}
