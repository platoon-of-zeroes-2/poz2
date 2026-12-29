//! Players whose games loaded different unit stats never share a match: a LAN host and a
//! custom session turn them away at the door, and ranked play takes only the stats the server
//! asks for.

use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    AutomatchRequest, ConnId, DirectoryClient, DirectoryMsg, GamePeer, LobbySlot, MatchLobbyConfig, MatchmakerConfig,
    MatchmakerServer, ModSet, NetClient, NetHost, NetMsg, Outbound, PeerConfig, PeerEvent, PrivateEloStore,
    RANKED_STATS_REFUSAL, ServerMsg, SessionConfig, SessionCore, SessionPhase, SlotController, TeamSize,
};
use poz2_sim::ArmyStatsDb;
use poz2_sim::stats_hash::OFFICIAL_VANILLA_STATS_HASH as OFFICIAL;

const LONG: Duration = Duration::from_secs(20);

/// The hash of stats somebody edited by a hundredth of a hit point.
fn tampered() -> String {
    let mut stats = ArmyStatsDb::defaults();
    stats.german_tiger.hp_per_model += 0.01;
    stats.content_hash()
}

fn wait<T>(what: &str, mut poll: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(got) = poll() {
            return got;
        }
        assert!(start.elapsed() < LONG, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

// ---- LAN -------------------------------------------------------------------------------

fn lan_lobby(stats_hash: &str) -> MatchLobbyConfig {
    let slot = |player_id: u8, controller: SlotController| LobbySlot {
        player_id,
        team: player_id % 2,
        faction_code: if player_id.is_multiple_of(2) { "soviet" } else { "german" }.into(),
        controller,
        ready: false,
        ai_level: poz2_net::default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    };
    MatchLobbyConfig {
        match_id: 92,
        map_path: "data/maps/2p_langres".into(),
        seed: 92,
        slots: vec![
            slot(1, SlotController::Human { name: "Host".into(), connected: true }),
            slot(2, SlotController::Empty),
            slot(3, SlotController::Empty),
            slot(4, SlotController::TacticalAi),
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
        stats_hash: stats_hash.into(),
    }
}

fn lan_join(host: &NetHost, stats_hash: &str, token: Option<String>) -> (NetClient, ServerMsg) {
    let addr = host.local_addr().unwrap().to_string();
    let client = NetClient::connect_with_setup(&addr, "Bob", token, ModSet::default(), stats_hash.into()).unwrap();
    let answer = wait("the host's answer", || {
        client.poll_messages().into_iter().find(|m| {
            matches!(m, ServerMsg::Welcome { .. } | ServerMsg::RejoinCatchup { .. } | ServerMsg::Error { .. })
        })
    });
    (client, answer)
}

#[test]
fn a_lan_host_refuses_other_stats_and_shows_both_hashes() {
    let edited = tampered();
    let host = NetHost::bind("127.0.0.1:0", lan_lobby(OFFICIAL)).unwrap();
    let (_client, answer) = lan_join(&host, &edited, None);
    let ServerMsg::Error { message } = answer else { panic!("expected a refusal, got {answer:?}") };
    for part in ["stats mismatch", &OFFICIAL[..8], &edited[..8], "AttribArchive.sga", "CoH2 patch", "local stat edits"] {
        assert!(message.contains(part), "no {part:?} in: {message}");
    }
    assert_eq!(host.lobby().slots[1].controller, SlotController::Empty, "nobody was seated");

    // The same stats get in and read the host's hash.
    let (_client, answer) = lan_join(&host, OFFICIAL, None);
    let ServerMsg::Welcome { lobby, .. } = answer else { panic!("expected a welcome, got {answer:?}") };
    assert_eq!(lobby.stats_hash, OFFICIAL);
    assert!(!lobby.has_non_standard_stats());
}

/// A host with edited stats plays with friends who have the same ones, under the warning.
#[test]
fn equally_edited_stats_play_together_and_are_flagged() {
    let edited = tampered();
    let host = NetHost::bind("127.0.0.1:0", lan_lobby(&edited)).unwrap();
    let (_client, answer) = lan_join(&host, &edited, None);
    let ServerMsg::Welcome { mut lobby, .. } = answer else { panic!("expected a welcome, got {answer:?}") };
    assert!(lobby.has_non_standard_stats());
    lobby.set_mods(ModSet { active_mods: vec!["big-guns@1.0.0".into()], mod_set_hash: "ab".into() });
    assert!(!lobby.has_non_standard_stats(), "a mod explains them");
}

#[test]
fn whoever_does_not_say_is_let_in_as_before() {
    let host = NetHost::bind("127.0.0.1:0", lan_lobby(OFFICIAL)).unwrap();
    assert!(matches!(lan_join(&host, "", None).1, ServerMsg::Welcome { .. }));
    let host = NetHost::bind("127.0.0.1:0", lan_lobby("")).unwrap();
    assert!(matches!(lan_join(&host, &tampered(), None).1, ServerMsg::Welcome { .. }));

    // Nothing new on the wire for them, and nothing missed when it is not there.
    let json = serde_json::to_value(lan_lobby("")).unwrap();
    assert!(json.get("stats_hash").is_none() && json["slots"][0].get("ai_persona").is_none());
    let back: MatchLobbyConfig = serde_json::from_value(json).unwrap();
    assert_eq!(back, lan_lobby(""));
    let hello = r#"{"Hello":{"name":"Old"}}"#;
    let NetMsg::Hello { stats_hash, .. } = serde_json::from_str(hello).unwrap() else { panic!("expected a hello") };
    assert_eq!(stats_hash, "");
}

#[test]
fn a_lan_rejoin_needs_the_stats_of_the_match() {
    let host = NetHost::bind("127.0.0.1:0", lan_lobby(OFFICIAL)).unwrap();
    let (client, answer) = lan_join(&host, OFFICIAL, None);
    let ServerMsg::Welcome { rejoin_token, .. } = answer else { panic!("expected a welcome") };
    assert!(host.set_stats_hash(tampered()).unwrap_err().contains("have joined"));
    host.start_match().unwrap();
    assert!(host.set_stats_hash(tampered()).unwrap_err().contains("has started"));
    drop(client);
    let (_client, answer) = lan_join(&host, &tampered(), Some(rejoin_token.clone()));
    assert!(matches!(&answer, ServerMsg::Error { message } if message.starts_with("stats mismatch")), "{answer:?}");
    assert!(matches!(lan_join(&host, OFFICIAL, Some(rejoin_token)).1, ServerMsg::RejoinCatchup { .. }));
}

/// BUG-726: guests read the general the host gave a CPU, and see him go with the CPU.
#[test]
fn guests_see_the_generals_the_host_picked() {
    let host = NetHost::bind("127.0.0.1:0", lan_lobby("")).unwrap();
    host.set_ai_persona(3, "general:zhukov");
    host.set_ai_persona(1, "general:patton");
    let (client, answer) = lan_join(&host, "", None);
    let ServerMsg::Welcome { lobby, .. } = answer else { panic!("expected a welcome") };
    assert_eq!(lobby.slots[3].ai_persona, "general:zhukov");
    assert_eq!(lobby.slots[1].ai_persona, "", "an open seat has none");
    let next = |want: &str| {
        wait(want, || {
            client
                .poll_messages()
                .into_iter()
                .any(|m| matches!(m, ServerMsg::LobbyUpdated { lobby } if lobby.slots[3].ai_persona == want))
                .then_some(())
        });
    };
    host.set_ai_persona(3, "general:guderian");
    next("general:guderian");
    host.update_slot(3, "soviet".into(), 0, SlotController::Empty);
    next("");
}

// ---- sessions --------------------------------------------------------------------------

struct Door {
    core: SessionCore,
}

impl Door {
    fn new(expected: Option<&str>) -> Self {
        let cfg = SessionConfig {
            team_size: TeamSize::OneVOne,
            tick_hz: 0,
            expected_stats_hash: expected.map(str::to_string),
            start_countdown_ms: 0,
            ..SessionConfig::default()
        };
        Self { core: SessionCore::new(cfg, PrivateEloStore::in_memory()) }
    }

    fn hello(&mut self, conn: ConnId, stats_hash: &str, token: Option<u64>, spectator: bool) -> Result<u64, String> {
        self.core.on_connect(conn, 0);
        let hello = NetMsg::Hello {
            name: format!("p{conn}"),
            reconnect_token: token,
            failover_addr: None,
            resume: None,
            spectator,
            client_version: poz2_version::wire_version(),
            stats_hash: stats_hash.into(),
            pubkey_hex: None,
            room_id: None,
        };
        self.core.on_message(conn, hello, 0);
        for out in self.core.drain_outbound() {
            match out {
                Outbound::Send { to, msg } if to.contains(&conn) => match msg {
                    NetMsg::Welcome { reconnect_token, .. } => return Ok(reconnect_token),
                    NetMsg::Error { message } => return Err(message),
                    _ => {}
                },
                _ => {}
            }
        }
        panic!("no answer for {conn}");
    }

    fn join(&mut self, conn: ConnId, stats_hash: &str) -> Result<u64, String> {
        self.hello(conn, stats_hash, None, false)
    }
}

#[test]
fn a_custom_session_plays_with_the_first_players_stats() {
    let edited = tampered();
    let mut door = Door::new(None);
    door.join(1, &edited).unwrap();
    let why = door.join(2, OFFICIAL).unwrap_err();
    assert!(why.contains("stats mismatch") && why.contains(&edited[..8]) && why.contains(&OFFICIAL[..8]), "{why}");
    assert!(door.hello(3, OFFICIAL, None, true).unwrap_err().contains("stats mismatch"), "nor can he watch");
    assert_eq!(door.core.lobby().occupied().count(), 1);
    // Whoever sends no hash gets in, and the first known one keeps deciding.
    let token = door.join(4, "").unwrap();
    assert_eq!(door.core.lobby().occupied().count(), 2);

    door.core.on_message(1, NetMsg::SetReady { ready: true }, 0);
    door.core.on_message(4, NetMsg::SetReady { ready: true }, 0);
    if door.core.phase() == SessionPhase::Lobby {
        door.core.on_message(1, NetMsg::ForceStart, 0);
    }
    assert_eq!(door.core.phase(), SessionPhase::InMatch);
    door.core.on_disconnect(4, 0);
    door.core.drain_outbound();
    assert!(door.hello(5, OFFICIAL, Some(token), false).unwrap_err().contains("stats mismatch"));
    door.hello(6, &edited, Some(token), false).unwrap();
}

#[test]
fn an_empty_lobby_forgets_the_stats_of_who_left() {
    let mut door = Door::new(None);
    door.join(1, &tampered()).unwrap();
    door.core.on_disconnect(1, 0);
    door.core.drain_outbound();
    door.join(2, OFFICIAL).unwrap();
}

#[test]
fn a_ranked_session_takes_only_the_expected_stats() {
    let mut door = Door::new(Some(OFFICIAL));
    for bad in [tampered().as_str(), ""] {
        assert_eq!(door.join(1, bad).unwrap_err(), RANKED_STATS_REFUSAL);
    }
    door.join(2, OFFICIAL).unwrap();
}

// ---- matchmaker ------------------------------------------------------------------------

fn matchmaker(expected: Option<&str>) -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        session_host: "127.0.0.1".into(),
        session_template: SessionConfig { tick_hz: 0, start_countdown_ms: 0, ..SessionConfig::default() },
        expected_stats_hash: expected.map(str::to_string),
        automatch_countdown_ms: 0,
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
}

fn dial(mm: &MatchmakerServer) -> DirectoryClient {
    DirectoryClient::connect(&mm.local_addr().to_string(), Duration::from_secs(5)).unwrap()
}

fn queue(client: &DirectoryClient, name: &str, faction: &str, stats_hash: &str) {
    let request = AutomatchRequest {
        name: name.into(),
        mode: TeamSize::OneVOne,
        faction: faction.into(),
        vetoes: Vec::new(),
        client_version: poz2_version::wire_version(),
        stats_hash: stats_hash.into(),
        ..Default::default()
    };
    client.send(DirectoryMsg::QueueAutomatch(request)).unwrap();
}

/// The first message that says how the last request went.
fn answer(client: &DirectoryClient) -> DirectoryMsg {
    wait("an answer", || {
        client.poll().into_iter().find(|m| {
            matches!(
                m,
                DirectoryMsg::Queued(_) | DirectoryMsg::Error { .. } | DirectoryMsg::MatchFound { .. } | DirectoryMsg::PartyState(_)
            )
        })
    })
}

fn refusal(client: &DirectoryClient) -> String {
    match answer(client) {
        DirectoryMsg::Error { message } => message,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn port_of(client: &DirectoryClient) -> u16 {
    wait("a match", || {
        client.poll().into_iter().find_map(|m| match m {
            DirectoryMsg::MatchFound { port, .. } => Some(port),
            _ => None,
        })
    })
}

#[test]
fn ranked_automatch_refuses_tampered_stats_before_the_queue_and_at_the_match() {
    let mm = matchmaker(Some(OFFICIAL));
    let cheat = dial(&mm);
    for bad in [tampered().as_str(), ""] {
        queue(&cheat, "Cheat", "soviet", bad);
        assert_eq!(refusal(&cheat), RANKED_STATS_REFUSAL);
        assert_eq!(mm.queued(), 0);
    }
    assert!(mm.poll_log().iter().any(|l| l.contains("Cheat") && l.contains(&tampered()[..8])));

    let (ann, bob) = (dial(&mm), dial(&mm));
    queue(&ann, "Ann", "soviet", OFFICIAL);
    queue(&bob, "Bob", "german", OFFICIAL);
    let addr = format!("127.0.0.1:{}", port_of(&ann));
    assert_eq!(addr, format!("127.0.0.1:{}", port_of(&bob)));
    // Queueing honestly and then playing with edited stats fails at the match's own door.
    let play = |name: &str, stats_hash: &str| {
        let cfg = PeerConfig { name: name.into(), stats_hash: stats_hash.into(), ..PeerConfig::default() };
        let mut peer = GamePeer::connect(&addr, cfg).unwrap();
        let answer = wait("the session's answer", || {
            peer.poll().into_iter().find_map(|event| match event {
                PeerEvent::Net(NetMsg::Welcome { .. }) => Some(Ok(())),
                PeerEvent::Net(NetMsg::Error { message }) => Some(Err(message)),
                _ => None,
            })
        });
        (peer, answer)
    };
    assert_eq!(play("Bob", &tampered()).1, Err(RANKED_STATS_REFUSAL.to_string()));
    let (_ann, welcome) = play("Ann", OFFICIAL);
    assert_eq!(welcome, Ok(()));
    let (_bob, welcome) = play("Bob", OFFICIAL);
    assert_eq!(welcome, Ok(()));
}

#[test]
fn ranked_parties_refuse_tampered_stats() {
    let mm = matchmaker(Some(OFFICIAL));
    let create = |client: &DirectoryClient, stats_hash: &str| {
        client
            .send(DirectoryMsg::PartyCreate {
                name: "Ann".into(),
                mode: TeamSize::TwoVTwo,
                faction: "soviet".into(),
                client_version: poz2_version::wire_version(),
                stats_hash: stats_hash.into(),
            })
            .unwrap();
    };
    let join = |client: &DirectoryClient, code: &str, stats_hash: &str| {
        client
            .send(DirectoryMsg::PartyJoin {
                code: code.into(),
                name: "Bob".into(),
                faction: "soviet".into(),
                client_version: poz2_version::wire_version(),
                stats_hash: stats_hash.into(),
            })
            .unwrap();
    };
    let (ann, bob) = (dial(&mm), dial(&mm));
    create(&ann, &tampered());
    assert_eq!(refusal(&ann), RANKED_STATS_REFUSAL);
    create(&ann, OFFICIAL);
    let DirectoryMsg::PartyState(party) = answer(&ann) else { panic!("expected a party") };
    join(&bob, &party.code, &tampered());
    assert_eq!(refusal(&bob), RANKED_STATS_REFUSAL);
    join(&bob, &party.code, OFFICIAL);
    let DirectoryMsg::PartyState(party) = answer(&bob) else { panic!("expected a party") };
    assert_eq!(party.members.len(), 2);

    // A server that takes any stats still keeps a party to one set of them.
    let mm = matchmaker(None);
    let (ann, bob) = (dial(&mm), dial(&mm));
    create(&ann, &tampered());
    let DirectoryMsg::PartyState(party) = answer(&ann) else { panic!("expected a party") };
    join(&bob, &party.code, OFFICIAL);
    assert!(refusal(&bob).contains("other unit stats"));
}

#[test]
fn a_server_that_takes_any_stats_matches_only_equal_ones() {
    let mm = matchmaker(None);
    let (ann, bob, cid) = (dial(&mm), dial(&mm), dial(&mm));
    queue(&ann, "Ann", "soviet", &tampered());
    queue(&bob, "Bob", "german", OFFICIAL);
    assert!(matches!(answer(&ann), DirectoryMsg::Queued(_)) && matches!(answer(&bob), DirectoryMsg::Queued(_)));
    thread::sleep(Duration::from_millis(300));
    assert_eq!((mm.queued(), mm.live_automatches()), (2, 0));
    queue(&cid, "Cid", "german", &tampered());
    assert_eq!(port_of(&ann), port_of(&cid));
    assert_eq!(mm.queued(), 1);
}
