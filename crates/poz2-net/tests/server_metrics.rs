//! What a server counts, over real sockets: players by their key, versions, and finished matches.

use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    AutomatchConfig, AutomatchRequest, CustomRooms, DirectoryClient, DirectoryMsg, GamePeer, MatchmakerConfig,
    MatchmakerServer, NetMsg, PeerConfig, PlayerIdentity, ServerMetrics, SessionConfig, SessionHub, SessionPhase,
    TeamSize, query_matches,
};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(15);

struct Server {
    metrics: ServerMetrics,
    hub: SessionHub,
    rooms: CustomRooms,
    mm: MatchmakerServer,
}

/// Everything `poz2-server` runs, on ports of its own.
fn server() -> Server {
    let metrics = ServerMetrics::in_memory();
    let cfg = SessionConfig {
        team_size: TeamSize::OneVOne,
        tick_hz: 0,
        start_countdown_ms: 0,
        metrics: Some(metrics.clone()),
        ..SessionConfig::default()
    };
    let hub = SessionHub::bind("127.0.0.1:0").unwrap();
    let rooms = CustomRooms::new(hub.clone(), cfg.clone(), 4).unwrap();
    let cfg = MatchmakerConfig {
        session_template: cfg,
        automatch: AutomatchConfig { vs_ai_fill_ms: 0, ..AutomatchConfig::default() },
        automatch_countdown_ms: 0,
        ..MatchmakerConfig::default()
    };
    let mm = MatchmakerServer::bind_with("127.0.0.1:0", cfg, Some(hub.clone())).unwrap();
    Server { metrics, hub, rooms, mm }
}

impl Server {
    /// Wait until the metrics say `wanted` at `path`.
    #[track_caller]
    fn says(&mut self, path: &str, wanted: &Value) {
        let start = Instant::now();
        loop {
            let _log = self.rooms.tick();
            let json = self.metrics.json();
            let found = json.pointer(path).unwrap_or(&Value::Null);
            if found == wanted {
                return;
            }
            assert!(start.elapsed() < WAIT, "{path} is {found}, not {wanted}: {json:#}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The only day there is in `list`. (A test that runs over midnight has two and fails.)
    fn day(&self, list: &str) -> Value {
        let json = self.metrics.json();
        let days = json[list].as_object().unwrap();
        assert_eq!(days.len(), 1, "{list}: {days:?}");
        days.values().next().unwrap().clone()
    }

    fn desk(&self) -> DirectoryClient {
        DirectoryClient::connect(&self.mm.local_addr().to_string(), WAIT).unwrap()
    }

    /// Join the session `room_id`, or the open custom lobby.
    fn seat(&self, name: &str, key: Option<&PlayerIdentity>, version: &str, room_id: Option<String>) -> GamePeer {
        let cfg = PeerConfig {
            name: name.into(),
            pubkey_hex: key.map(PlayerIdentity::pubkey_hex),
            client_version: version.into(),
            room_id,
            ..PeerConfig::default()
        };
        GamePeer::connect(&self.hub.local_addr().to_string(), cfg).unwrap()
    }
}

fn nonce(client: &DirectoryClient) -> String {
    match client.wait_for(WAIT, &mut Vec::new(), |m| matches!(m, DirectoryMsg::AuthChallenge { .. })) {
        Some(DirectoryMsg::AuthChallenge { nonce_hex }) => nonce_hex,
        other => panic!("no challenge: {other:?}"),
    }
}

fn queue(client: &DirectoryClient, name: &str, army: &str, vs_ai: bool, version: &str) {
    let request = AutomatchRequest {
        name: name.into(),
        mode: TeamSize::OneVOne,
        faction: army.into(),
        client_version: version.into(),
        vs_ai,
        ..Default::default()
    };
    client.send(DirectoryMsg::QueueAutomatch(request)).unwrap();
}

fn found(client: &DirectoryClient) -> String {
    let mut skipped = Vec::new();
    match client.wait_for(WAIT, &mut skipped, |m| matches!(m, DirectoryMsg::MatchFound { .. })) {
        Some(DirectoryMsg::MatchFound { room_id, .. }) => room_id,
        _ => panic!("no match: {skipped:?}"),
    }
}

#[track_caller]
fn in_match(peers: &mut [GamePeer]) {
    let start = Instant::now();
    while !peers.iter_mut().all(|peer| {
        peer.poll();
        peer.lobby().is_some_and(|lobby| lobby.phase == SessionPhase::InMatch)
    }) {
        assert!(start.elapsed() < WAIT, "the match never started");
        thread::sleep(Duration::from_millis(5));
    }
}

fn finish(peers: &mut [GamePeer]) {
    for peer in peers {
        peer.send(NetMsg::ReportResult { winning_team: 0 }).unwrap();
    }
}

#[test]
fn a_player_counts_once_wherever_they_are_connected() {
    let mut server = server();
    let ann = PlayerIdentity::generate().unwrap();
    // Somebody who looks at the list of matches does not play, and neither does a silent line.
    query_matches(&server.mm.local_addr().to_string(), WAIT).unwrap();
    let _silent = server.desk();
    let desk = server.desk();
    desk.answer_challenge(&ann, &nonce(&desk), "Ann").unwrap();
    server.says("/current_online", &json!(1));
    let own = poz2_version::POZ2_VERSION;
    server.says("/current_online_by_version", &json!({ own: 1 }));

    // The same player in a room, and one without a key on an older build.
    let peer = server.seat("Ann", Some(&ann), "0.96.1", None);
    server.says("/current_online_by_version", &json!({ "0.96.1": 1 }));
    let guest = server.seat("Bob", None, "0.96.1+abc1234", None);
    server.says("/current_online", &json!(2));
    server.says("/active_players/dau", &json!(2));
    assert_eq!(server.day("versions_daily"), json!({ own: 1, "0.96.1": 2 }));
    drop((peer, guest));
    server.says("/current_online", &json!(1));
    drop(desk);
    server.says("/current_online", &json!(0));
    server.says("/active_players", &json!({
        "day": server.metrics.json()["active_players"]["day"], "dau": 2, "wau": 2, "mau": 2
    }));
    assert_eq!(server.day("peak_concurrent_daily"), json!(2));
}

/// Clients from before v0.97 do not say what they run when they sign in.
#[test]
fn an_older_client_tells_its_version_when_it_searches() {
    let mut server = server();
    let ann = PlayerIdentity::generate().unwrap();
    let desk = server.desk();
    let nonce_hex = nonce(&desk);
    let old = json!({ "AuthProof": {
        "pubkey_hex": ann.pubkey_hex(),
        "signature_hex": ann.sign_challenge(&nonce_hex, "Ann"),
        "display_name": "Ann",
    }});
    desk.send(serde_json::from_value(old).unwrap()).unwrap();
    server.says("/current_online_by_version", &json!({ "unknown": 1 }));
    server.says("/versions_daily", &json!({}));
    queue(&desk, "Ann", "soviet", false, "0.96.2+abc1234");
    server.says("/current_online_by_version", &json!({ "0.96.2": 1 }));
    assert_eq!(server.day("versions_daily"), json!({ "0.96.2": 1 }));
}

#[test]
fn finished_matches_count_by_mode_and_kind() {
    let mut server = server();
    let build = poz2_version::wire_version();
    // A custom match, and another in the same room.
    let mut custom = [server.seat("Ann", None, &build, None), server.seat("Bob", None, &build, None)];
    let start = Instant::now();
    while !custom.iter_mut().all(|p| {
        p.poll();
        p.lobby().is_some_and(|lobby| lobby.occupied().count() == 2)
    }) {
        assert!(start.elapsed() < WAIT);
        thread::sleep(Duration::from_millis(5));
    }
    for peer in &mut custom {
        peer.send(NetMsg::SetReady { ready: true }).unwrap();
    }
    in_match(&mut custom);
    server.says("/matches_completed_daily", &json!({}));
    finish(&mut custom);
    server.says("/totals/matches_completed", &json!({ "custom": { "1v1": 1 } }));

    // Two who were matched.
    let desks = [server.desk(), server.desk()];
    queue(&desks[0], "Cid", "soviet", false, &build);
    queue(&desks[1], "Dan", "german", false, &build);
    let room = desks.each_ref().map(found)[0].clone();
    let mut matched = ["Cid", "Dan"].map(|name| server.seat(name, None, &build, Some(room.clone())));
    in_match(&mut matched);
    finish(&mut matched);
    server.says("/totals/matches_completed", &json!({ "automatch": { "1v1": 1 }, "custom": { "1v1": 1 } }));

    // And one against the AI.
    let desk = server.desk();
    queue(&desk, "Eve", "soviet", true, &build);
    let room = found(&desk);
    let mut alone = [server.seat("Eve", None, &build, Some(room))];
    in_match(&mut alone);
    finish(&mut alone);
    let all = json!({ "automatch": { "1v1": 1 }, "automatch_vs_ai": { "1v1": 1 }, "custom": { "1v1": 1 } });
    server.says("/totals/matches_completed", &all);
    assert_eq!(server.day("matches_completed_daily"), all);
}
