//! Milestone 65 loopback tests: every client announces its build in `Hello`, the lobby
//! relays it per seat, clients see a mismatch banner, and the session server refuses to
//! start a match while builds differ. Real TCP sockets on 127.0.0.1, both lobby protocols.

use std::io::Write;
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    GamePeer, GameServer, LobbySlot, MatchLobbyConfig, NetClient, NetHost, NetMsg, PeerConfig,
    PeerEvent, PrivateEloStore, SessionConfig, SessionPhase, SlotController, TeamSize,
};

const LONG: Duration = Duration::from_secs(20);
const OLD_BUILD: &str = "0.64.0+0ddba11";

fn local() -> String {
    poz2_version::wire_version()
}

struct Peer {
    peer: GamePeer,
    errors: Vec<String>,
}

impl Peer {
    fn connect(addr: &str, name: &str, build: &str) -> Self {
        let cfg = PeerConfig {
            name: name.to_string(),
            client_version: build.to_string(),
            ..PeerConfig::default()
        };
        Self {
            peer: GamePeer::connect(addr, cfg).expect("connect"),
            errors: Vec::new(),
        }
    }

    fn pump(&mut self) {
        for event in self.peer.poll() {
            if let PeerEvent::Net(NetMsg::Error { message }) = event {
                self.errors.push(message);
            }
        }
    }
}

fn pump_until(peers: &mut [Peer], what: &str, mut done: impl FnMut(&mut [Peer]) -> bool) {
    let start = Instant::now();
    loop {
        for p in peers.iter_mut() {
            p.pump();
        }
        if done(peers) {
            return;
        }
        assert!(start.elapsed() < LONG, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn session() -> SessionConfig {
    SessionConfig {
        team_size: TeamSize::TwoVTwo,
        tick_hz: 0,
        start_countdown_ms: 0,
        ..SessionConfig::default()
    }
}

fn join_four(addr: &str, builds: [&str; 4]) -> Vec<Peer> {
    let mut peers = Vec::new();
    for (i, build) in builds.iter().enumerate() {
        peers.push(Peer::connect(addr, &format!("p{}", i + 1), build));
        pump_until(&mut peers, "welcome", |ps| ps[i].peer.player_id().is_some());
    }
    pump_until(&mut peers, "full lobby everywhere", |ps| {
        ps.iter()
            .all(|p| p.peer.lobby().is_some_and(|l| l.occupied().count() == 4))
    });
    peers
}

#[test]
fn session_server_relays_builds_and_blocks_a_mismatched_match() {
    let server = GameServer::bind("127.0.0.1:0", session(), PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let me = local();
    let mut peers = join_four(&addr, [&me, &me, &me, OLD_BUILD]);

    // Every client sees every seat's build, its own included.
    let lobby = peers[0].peer.lobby().unwrap().clone();
    let builds: Vec<&str> = lobby.seats.iter().map(|s| s.client_version.as_str()).collect();
    assert_eq!(builds, vec![me.as_str(), me.as_str(), me.as_str(), OLD_BUILD]);

    // The up-to-date clients get the red banner naming p4; p4 gets one naming the others.
    let check = lobby.build_check(peers[0].peer.player_id(), &me);
    let banner = check.banner(&me).expect("mismatch banner");
    assert!(banner.starts_with("VERSION MISMATCH: p4 is on v0.64.0 (0ddba11)"), "{banner}");
    assert!(banner.contains("to avoid desyncs"));
    let old_view = peers[3].peer.lobby().unwrap().build_check(peers[3].peer.player_id(), OLD_BUILD);
    assert!(old_view.is_mismatch());

    // The lobby host's Force Start is refused with the reason, for everyone.
    let host = lobby.lobby_host.expect("lobby host");
    let host_index = peers.iter().position(|p| p.peer.player_id() == Some(host)).unwrap();
    peers[host_index].peer.send(NetMsg::ForceStart).unwrap();
    pump_until(&mut peers, "mismatch errors", |ps| {
        ps.iter().all(|p| p.errors.iter().any(|e| e.starts_with("version mismatch:")))
    });
    assert_eq!(server.lobby().phase, SessionPhase::Lobby);

    // p4 updates: a new client on the same build takes the seat and the match starts.
    let mut old = peers.pop().unwrap();
    old.peer.close();
    pump_until(&mut peers, "p4 left", |ps| {
        ps.iter().all(|p| p.peer.lobby().is_some_and(|l| l.occupied().count() == 3))
    });
    peers.push(Peer::connect(&addr, "p4", &me));
    pump_until(&mut peers, "p4 back on the same build", |ps| {
        ps.iter().all(|p| {
            p.peer.lobby().is_some_and(|l| {
                l.occupied().count() == 4 && !l.build_check(p.peer.player_id(), &me).is_mismatch()
            })
        })
    });
    peers[host_index].peer.send(NetMsg::ForceStart).unwrap();
    pump_until(&mut peers, "match start", |ps| {
        ps.iter().all(|p| p.peer.lobby().is_some_and(|l| l.phase == SessionPhase::InMatch))
    });
}

#[test]
fn session_server_lets_matching_builds_start() {
    let server = GameServer::bind("127.0.0.1:0", session(), PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let me = local();
    let mut peers = join_four(&addr, [&me, &me, &me, &me]);
    for p in &peers {
        let lobby = p.peer.lobby().unwrap();
        assert!(!lobby.build_check(p.peer.player_id(), &me).is_mismatch());
        assert_eq!(lobby.build_conflict(), None);
    }
    let host = peers[0].peer.lobby().unwrap().lobby_host.unwrap();
    let host_index = peers.iter().position(|p| p.peer.player_id() == Some(host)).unwrap();
    peers[host_index].peer.send(NetMsg::ForceStart).unwrap();
    pump_until(&mut peers, "match start", |ps| {
        ps.iter().all(|p| p.peer.lobby().is_some_and(|l| l.phase == SessionPhase::InMatch))
    });
    assert!(peers.iter().all(|p| p.errors.is_empty()));
}

fn lan_lobby(host_name: &str) -> MatchLobbyConfig {
    let slot = |player_id: u8, team: u8, controller: SlotController| LobbySlot {
        player_id,
        team,
        faction_code: if team == 0 { "soviet" } else { "german" }.to_string(),
        controller,
        ready: false,
        ai_level: poz2_net::default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    };
    MatchLobbyConfig {
        match_id: 65,
        map_path: "data/maps/2p_langres".to_string(),
        seed: 65,
        slots: vec![
            slot(1, 0, SlotController::Human { name: host_name.to_string(), connected: true }),
            slot(2, 1, SlotController::Empty),
            slot(3, 0, SlotController::Empty),
        ],
        started: false,
        rules: poz2_sim::MatchRules::default(),
        host_release: None, active_mods: Vec::new(), mod_set_hash: String::new(), stats_hash: String::new(),
        start_picks: Vec::new(), map_sides_randomized: false, swap_map_sides: false, launch_countdown_ms: None, tuning_mods: Default::default(),
    }
}

fn wait_lobby(host: &NetHost, pred: impl Fn(&MatchLobbyConfig) -> bool) -> MatchLobbyConfig {
    let start = Instant::now();
    loop {
        let lobby = host.lobby();
        if pred(&lobby) {
            return lobby;
        }
        assert!(start.elapsed() < LONG, "timed out; lobby {lobby:#?}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn human_count(lobby: &MatchLobbyConfig) -> usize {
    lobby
        .slots
        .iter()
        .filter(|s| matches!(s.controller, SlotController::Human { connected: true, .. }))
        .count()
}

#[test]
fn lan_host_stamps_its_own_seat_and_relays_each_joiner_build() {
    let host = NetHost::bind("127.0.0.1:0", lan_lobby("Host")).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    assert_eq!(host.lobby().slots[0].client_version, local(), "host's own seat");
    assert_eq!(host.lobby().slots[1].client_version, "", "open seat announces nothing");

    // A current client announces its build.
    let _alice = NetClient::connect(&addr, "Alice", None).unwrap();
    let lobby = wait_lobby(&host, |l| human_count(l) == 2);
    let alice = lobby
        .slots
        .iter()
        .find(|s| matches!(&s.controller, SlotController::Human { name, .. } if name == "Alice"))
        .unwrap();
    assert_eq!(alice.client_version, local());

    // A pre-Milestone-65 client: its Hello has no `client_version` at all.
    let mut old = TcpStream::connect(&addr).unwrap();
    let payload = br#"{"Client":{"Hello":{"player_name":"Oldie","rejoin_token":null,"preferred_slot":null}}}"#;
    old.write_all(&(payload.len() as u32).to_be_bytes()).unwrap();
    old.write_all(payload).unwrap();
    old.flush().unwrap();
    let lobby = wait_lobby(&host, |l| human_count(l) == 3);
    let oldie = lobby
        .slots
        .iter()
        .find(|s| matches!(&s.controller, SlotController::Human { name, .. } if name == "Oldie"))
        .unwrap();
    assert_eq!(oldie.client_version, "");

    // The host's lobby check flags exactly the old client.
    let check = poz2_version::check_lobby_builds(
        &local(),
        lobby.slots.iter().filter_map(|s| match &s.controller {
            SlotController::Human { name, connected: true } => Some(poz2_version::SeatBuild {
                name,
                client_version: &s.client_version,
                is_local: s.player_id == 1,
            }),
            _ => None,
        }),
    );
    let banner = check.banner(&local()).expect("mismatch");
    assert!(banner.starts_with("VERSION MISMATCH: Oldie is on an older build (before v0.65)"), "{banner}");
}
