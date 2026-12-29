//! Many rooms on one port, over real sockets (#115): custom lobbies and automatches side by side,
//! each found by the hello of whoever comes in.

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    AutomatchPlan, AutomatchRequest, CustomRooms, DirectoryClient, DirectoryMsg, GamePeer, GameServer, MatchKind,
    MatchStatus, MatchmakerConfig, MatchmakerServer, NetMsg, PeerConfig, PeerEvent, PrivateEloStore, RejectKind,
    ReservedSeat, SeatStatus, SessionConfig, SessionHub, SessionPhase, TeamSize, query_matches, room_id_of,
    session_addr_on,
};

const WAIT: Duration = Duration::from_secs(10);

fn cfg() -> SessionConfig {
    SessionConfig { team_size: TeamSize::OneVOne, tick_hz: 0, spectator_delay_ticks: 0, ..SessionConfig::default() }
}

fn automatch(names: [&str; 2]) -> SessionConfig {
    let seats = names.iter().zip(["soviet", "okw"]).zip(0u8..).map(|((name, army), team)| ReservedSeat {
        name: name.to_string(),
        team,
        faction_code: army.into(),
        ..Default::default()
    });
    let plan = AutomatchPlan { map: "2p_test".into(), seats: seats.collect(), countdown_ms: 0, ..Default::default() };
    SessionConfig { automatch: Some(plan), ..cfg() }
}

fn hub() -> SessionHub {
    SessionHub::bind("127.0.0.1:0").unwrap()
}

fn room(hub: &SessionHub, cfg: SessionConfig) -> GameServer {
    hub.open(cfg, PrivateEloStore::in_memory()).unwrap()
}

fn dial(hub: &SessionHub, cfg: PeerConfig) -> GamePeer {
    GamePeer::connect(&hub.local_addr().to_string(), cfg).unwrap()
}

fn named(name: &str) -> PeerConfig {
    PeerConfig { name: name.into(), ..PeerConfig::default() }
}

fn bound_for(name: &str, room: &GameServer) -> PeerConfig {
    PeerConfig { room_id: Some(room_id_of(room.session_id())), ..named(name) }
}

#[track_caller]
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// The session `peer` was let into.
#[track_caller]
fn welcomed(mut peer: GamePeer) -> GamePeer {
    until("a welcome", || {
        let refused = peer.poll().into_iter().find(|event| matches!(event, PeerEvent::Disconnected { .. }));
        assert_eq!(refused, None);
        peer.session_id().is_some()
    });
    peer
}

#[track_caller]
fn refusal(mut peer: GamePeer) -> String {
    let mut why = None;
    until("a refusal", || {
        why = peer.poll().into_iter().find_map(|event| match event {
            PeerEvent::Disconnected { reason } => Some(reason),
            _ => None,
        });
        why.is_some()
    });
    why.unwrap()
}

#[test]
fn rooms_share_a_port_and_a_hello_finds_its_own() {
    let hub = hub();
    let rooms = [room(&hub, cfg()), room(&hub, automatch(["Ann", "Bob"])), room(&hub, cfg())];
    for server in &rooms {
        assert_eq!(server.local_addr(), hub.local_addr());
        let peer = welcomed(dial(&hub, bound_for("Ann", server)));
        assert_eq!(peer.session_id(), Some(server.session_id()));
        // One in the lobby is no reason to send the next one elsewhere.
        let peer = welcomed(dial(&hub, bound_for("Bob", server)));
        assert_eq!(peer.session_id(), Some(server.session_id()));
    }
}

#[test]
fn an_unknown_room_is_refused_as_closed() {
    let hub = hub();
    let gone = room(&hub, cfg());
    let there = room(&hub, cfg());
    let to_gone = bound_for("Ann", &gone);
    drop(gone);
    for lost in [to_gone, PeerConfig { room_id: Some("no such room".into()), ..named("Ann") }] {
        let why = refusal(dial(&hub, lost));
        assert_eq!(RejectKind::of(&why), RejectKind::Closed, "{why}");
    }
    assert_eq!(there.lobby().occupied().count(), 0, "nobody is put into another room instead");
    // A hub without a custom lobby has nothing for somebody who names no room.
    drop(there);
    let _matched = room(&hub, automatch(["Ann", "Bob"]));
    assert_eq!(RejectKind::of(&refusal(dial(&hub, named("Ann")))), RejectKind::Closed);
}

/// Whoever types the server's address meets the others who did, as when there was one room.
#[test]
fn without_a_room_id_one_lands_in_an_open_custom_room() {
    let hub = hub();
    // A matched player of the same name is waited for. The address alone does not mean them.
    let matched = room(&hub, automatch(["Ann", "Bob"]));
    let (first, second) = (room(&hub, cfg()), room(&hub, cfg()));
    let peers = ["Ann", "Cid", "Dan"].map(|name| welcomed(dial(&hub, named(name))));
    let ids = peers.each_ref().map(|peer| peer.session_id().unwrap());
    assert_eq!(ids, [first.session_id(), first.session_id(), second.session_id()], "a full one is passed over");
    assert_eq!(matched.lobby().occupied().count(), 0);
    let _last = welcomed(dial(&hub, named("Eve")));
    assert!(refusal(dial(&hub, named("Fay"))).contains("lobby is full"), "the room itself says why");

    // Spectators go to the match that is being played.
    for peer in peers {
        drop(peer);
    }
    until("an empty lobby", || first.lobby().occupied().count() == 0);
    let mut play = ["Dan", "Eve"].map(|name| welcomed(dial(&hub, bound_for(name, &first))));
    play[0].send(NetMsg::SetReady { ready: true }).unwrap();
    play[1].send(NetMsg::SetReady { ready: true }).unwrap();
    until("the match", || first.phase() == SessionPhase::InMatch);
    let eye = welcomed(dial(&hub, PeerConfig { spectator: true, ..named("Eye") }));
    assert_eq!(eye.session_id(), Some(first.session_id()));
}

/// Clients from before v0.96.2 dial the port of their match and cannot say more. The seat held
/// for them does.
#[test]
fn an_older_client_still_finds_the_match_it_was_made_for() {
    let hub = hub();
    let custom = room(&hub, cfg());
    let matched = room(&hub, automatch(["Ann", "Bob"]));
    let old = |name: &str| PeerConfig { client_version: "0.96.1+0000001".into(), ..named(name) };
    let ann = welcomed(dial(&hub, old("ANN")));
    assert_eq!(ann.session_id(), Some(matched.session_id()));
    let other = welcomed(dial(&hub, old("Cid")));
    assert_eq!(other.session_id(), Some(custom.session_id()));
    // Back in the match by the token alone.
    let bob = welcomed(dial(&hub, old("Bob")));
    until("the match", || matched.phase() == SessionPhase::InMatch);
    let token = bob.reconnect_token();
    drop(bob);
    until("Bob's drop", || matched.lobby().seats[1].status == SeatStatus::Disconnected);
    let back = welcomed(dial(&hub, PeerConfig { reconnect_token: token, ..old("Bob") }));
    assert_eq!((back.session_id(), back.player_id()), (Some(matched.session_id()), Some(2)));
}

#[test]
fn a_player_comes_back_to_the_same_room_by_token() {
    let hub = hub();
    let _open = room(&hub, cfg());
    let matched = room(&hub, automatch(["Ann", "Bob"]));
    let [ann, bob] = ["Ann", "Bob"].map(|name| welcomed(dial(&hub, bound_for(name, &matched))));
    until("the match", || matched.phase() == SessionPhase::InMatch);
    let token = bob.reconnect_token();
    drop(bob);
    until("Bob's drop", || matched.lobby().seats[1].status == SeatStatus::Disconnected);
    let back = welcomed(dial(&hub, PeerConfig { reconnect_token: token, ..bound_for("Bob", &matched) }));
    assert_eq!((back.session_id(), back.player_id()), (ann.session_id(), Some(2)));
}

/// Every connection of a [`Cable`], and what the client has said over it.
type Lines = Arc<Mutex<Vec<(TcpStream, Vec<u8>)>>>;

/// A line to `to` that can be cut.
struct Cable {
    addr: String,
    heard: Lines,
}

impl Cable {
    fn new(to: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let heard = Lines::default();
        let book = Arc::clone(&heard);
        thread::spawn(move || {
            for near in listener.incoming().map_while(Result::ok) {
                let far = TcpStream::connect(to).unwrap();
                let line = {
                    let mut book = book.lock().unwrap();
                    book.push((near.try_clone().unwrap(), Vec::new()));
                    book.len() - 1
                };
                let (mut up_from, mut up_to) = (near.try_clone().unwrap(), far.try_clone().unwrap());
                let book = Arc::clone(&book);
                thread::spawn(move || {
                    let mut buf = [0; 4096];
                    while let Ok(n) = up_from.read(&mut buf)
                        && n > 0
                        && up_to.write_all(&buf[..n]).is_ok()
                    {
                        book.lock().unwrap()[line].1.extend(&buf[..n]);
                    }
                    let _ = up_to.shutdown(Shutdown::Both);
                });
                let (mut far, mut near) = (far, near);
                thread::spawn(move || {
                    let _ = std::io::copy(&mut far, &mut near);
                    let _ = near.shutdown(Shutdown::Both);
                });
            }
        });
        Self { addr, heard }
    }

    fn cut(&self) {
        self.heard.lock().unwrap().iter().for_each(|(line, _)| drop(line.shutdown(Shutdown::Both)));
    }
}

/// A line that breaks in the middle of a match is dialed again by the peer itself. It asks for its
/// own room then, whether or not it asked for one the first time.
#[test]
fn a_peer_that_lost_its_line_finds_its_room_by_itself() {
    let hub = hub();
    let first = room(&hub, cfg());
    let cable = Cable::new(hub.local_addr());
    let mut ann = welcomed(GamePeer::connect(&cable.addr, named("Ann")).unwrap());
    assert_eq!(ann.session_id(), Some(first.session_id()));
    let mut bob = welcomed(dial(&hub, named("Bob")));
    ann.send(NetMsg::SetReady { ready: true }).unwrap();
    bob.send(NetMsg::SetReady { ready: true }).unwrap();
    until("the match", || {
        ann.poll();
        ann.lobby().is_some_and(|lobby| lobby.phase == SessionPhase::InMatch)
    });
    let _open = room(&hub, cfg());
    cable.cut();
    until("Ann's return", || {
        ann.poll().iter().any(|event| matches!(event, PeerEvent::Net(NetMsg::Welcome { .. })))
    });
    assert_eq!((ann.session_id(), ann.player_id()), (Some(first.session_id()), Some(1)));
    let asked = |line: usize| {
        let said = String::from_utf8_lossy(&cable.heard.lock().unwrap()[line].1).into_owned();
        said.contains(&format!(r#""room_id":"{}""#, room_id_of(first.session_id())))
    };
    assert_eq!((asked(0), asked(1)), (false, true));
}

#[test]
fn closing_one_room_leaves_the_other_alone() {
    let hub = hub();
    let (one, two) = (room(&hub, cfg()), room(&hub, cfg()));
    let ann = welcomed(dial(&hub, bound_for("Ann", &one)));
    let mut bob = welcomed(dial(&hub, bound_for("Bob", &two)));
    drop(one);
    assert_eq!(RejectKind::of(&refusal(ann)), RejectKind::Closed);
    let _cid = welcomed(dial(&hub, bound_for("Cid", &two)));
    until("Cid in Bob's lobby", || {
        assert!(!bob.poll().iter().any(|event| matches!(event, PeerEvent::Disconnected { .. })));
        bob.lobby().unwrap().occupied().count() == 2
    });
    // Without the hub nobody new comes in, and the port is free. Those inside stay.
    let addr = hub.local_addr();
    drop(hub);
    TcpListener::bind(addr).unwrap();
    bob.send(NetMsg::SetReady { ready: true }).unwrap();
    until("Bob's ready", || two.lobby().seats[0].ready);
}

#[test]
fn a_stranger_who_says_nothing_blocks_nobody() {
    let hub = hub();
    let open = room(&hub, cfg());
    let silent: Vec<TcpStream> = (0..100).map(|_| TcpStream::connect(hub.local_addr()).unwrap()).collect();
    let start = Instant::now();
    let _ann = welcomed(dial(&hub, bound_for("Ann", &open)));
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    assert_eq!(silent.len(), 100);

    // Many who do speak, at the same moment: the room lets in what it has room for.
    drop(silent);
    let id = room_id_of(open.session_id());
    let addr = hub.local_addr().to_string();
    let crowd: Vec<_> = (0..80)
        .map(|i| {
            let cfg = PeerConfig { room_id: Some(id.clone()), spectator: true, ..named(&format!("eye{i}")) };
            let addr = addr.clone();
            thread::spawn(move || GamePeer::connect(&addr, cfg).unwrap())
        })
        .collect();
    let mut crowd: Vec<GamePeer> = crowd.into_iter().map(|thread| thread.join().unwrap()).collect();
    until("an answer for everybody", || {
        crowd.iter_mut().for_each(|peer| drop(peer.poll()));
        crowd.iter().all(|peer| peer.session_id().is_some() || !peer.is_connected())
    });
    assert_eq!(open.lobby().spectators.len(), SessionConfig::default().max_spectators);
}

/// What a `poz2-server` runs: custom lobbies and automatches, all reached through one port.
#[test]
fn custom_lobbies_and_automatches_live_on_the_session_port() {
    let hub = hub();
    let mut rooms = CustomRooms::new(hub.clone(), cfg(), 3).unwrap();
    let config = MatchmakerConfig {
        session_template: cfg(),
        automatch_countdown_ms: 0,
        // Never bound: the hub has the port.
        session_host: "no.such.host".into(),
        ..MatchmakerConfig::default()
    };
    let mm = MatchmakerServer::bind_with("127.0.0.1:0", config, Some(hub.clone())).unwrap();
    let mm_addr = mm.local_addr().to_string();
    let lobbies = |rooms: &mut CustomRooms| {
        let log = rooms.tick();
        mm.set_custom_sessions(rooms.watches());
        let (_, listed, _) = query_matches(&mm_addr, WAIT).unwrap();
        assert!(listed.iter().all(|row| row.port == hub.local_addr().port()));
        (log, listed.into_iter().filter(|row| row.kind == MatchKind::Custom).collect::<Vec<_>>())
    };

    // One free lobby waits. Taken, it is joined by the next one.
    let (_, listed) = lobbies(&mut rooms);
    assert_eq!(listed.iter().map(|row| (row.filled, row.status)).collect::<Vec<_>>(), [(0, MatchStatus::Open)]);
    let ann = welcomed(dial(&hub, PeerConfig { room_id: Some(listed[0].room_id.clone()), ..named("Ann") }));
    let (_, listed) = lobbies(&mut rooms);
    assert_eq!(listed.iter().map(|row| row.filled).collect::<Vec<_>>(), [1, 0]);

    // Two matches are made meanwhile, on the same port, and everybody gets into their own.
    let queue = |name: &str, army: &str| {
        let client = DirectoryClient::connect(&mm_addr, WAIT).unwrap();
        let request = AutomatchRequest {
            name: name.into(),
            faction: army.into(),
            client_version: poz2_version::wire_version(),
            ..Default::default()
        };
        client.send(DirectoryMsg::QueueAutomatch(request)).unwrap();
        client
    };
    let mut matches = Vec::new();
    for pair in [[("Bob", "soviet"), ("Cid", "okw")], [("Dan", "aef"), ("Eve", "german")]] {
        let clients = pair.map(|(name, army)| (name, queue(name, army)));
        matches.push(clients.map(|(name, client)| {
            let found = client.wait_for(WAIT, &mut Vec::new(), |msg| matches!(msg, DirectoryMsg::MatchFound { .. }));
            let Some(DirectoryMsg::MatchFound { port, room_id, rated, .. }) = found else { panic!("no match for {name}") };
            assert!(rated && port == hub.local_addr().port());
            let cfg = PeerConfig { room_id: Some(room_id), ..named(name) };
            GamePeer::connect(&session_addr_on(client.addr(), port), cfg).unwrap()
        }));
    }
    let matches = matches.into_iter().map(|pair| pair.map(welcomed)).collect::<Vec<_>>();
    for [one, other] in &matches {
        assert_eq!(one.session_id(), other.session_id());
        assert!(one.lobby().unwrap().is_automatch);
    }
    assert_ne!(matches[0][0].session_id(), matches[1][0].session_id());
    until("both matches", || {
        let (_, listed, _) = query_matches(&mm_addr, WAIT).unwrap();
        listed.iter().filter(|row| row.kind == MatchKind::Automatch && row.status == MatchStatus::InGame).count() == 2
    });
    assert_eq!(mm.live_automatches(), 2);
    assert!(!ann.lobby().unwrap().is_automatch, "the custom lobby has nothing to do with it");

    // Ann leaves. Her lobby closes, and the free one is still there.
    let hers = room_id_of(ann.session_id().unwrap());
    drop(ann);
    until("the end of Ann's lobby", || {
        let (log, listed) = lobbies(&mut rooms);
        let closed = log.iter().any(|line| line.contains(&hers) && line.contains("closes"));
        assert!(!closed || listed.iter().all(|row| row.room_id != hers) && listed.len() == 1);
        closed
    });
}

/// Every client that vanished without a word used to take one of the server's rooms for good.
#[test]
fn a_room_whose_people_have_vanished_closes() {
    let hub = hub();
    // A client pings every second.
    let config = SessionConfig { idle_silence_ms: 2_500, ..cfg() };
    let mut rooms = CustomRooms::new(hub.clone(), config, 2).unwrap();
    // An open line with nobody at the other end.
    let mut ghost = TcpStream::connect(hub.local_addr()).unwrap();
    let hello = br#"{"Session":{"Hello":{"name":"Ghost"}}}"#;
    ghost.write_all(&(hello.len() as u32).to_be_bytes()).unwrap();
    ghost.write_all(hello).unwrap();
    let count = |rooms: &mut CustomRooms| {
        let _ = rooms.tick();
        rooms.watches().iter().map(|room| room.lobby().occupied().count()).collect::<Vec<_>>()
    };
    until("the ghost's seat", || count(&mut rooms) == [1, 0]);
    let mut ann = welcomed(dial(&hub, PeerConfig { room_id: Some(room_id_of(rooms.watches()[1].lobby().session_id)), ..named("Ann") }));
    until("the end of the ghost's room", || {
        ann.poll();
        count(&mut rooms) == [1, 0] && rooms.watches()[0].lobby().session_id == ann.session_id().unwrap()
    });
    // Ann, who only waits, is still there.
    let since = Instant::now();
    while since.elapsed() < Duration::from_millis(3_000) {
        assert!(ann.poll().iter().all(|event| !matches!(event, PeerEvent::Disconnected { .. })));
        assert_eq!(count(&mut rooms), [1, 0]);
        thread::sleep(Duration::from_millis(20));
    }
}

/// A match in which everybody dropped waits for them for the grace window.
#[test]
fn a_custom_match_outlives_its_players_for_the_grace_window() {
    let hub = hub();
    let config = SessionConfig { grace_ms: 2_000, ..cfg() };
    let mut rooms = CustomRooms::new(hub.clone(), config, 2).unwrap();
    let mut pair = ["Ann", "Bob"].map(|name| welcomed(dial(&hub, named(name))));
    let id = pair[0].session_id().unwrap();
    pair.iter_mut().for_each(|peer| peer.send(NetMsg::SetReady { ready: true }).unwrap());
    let phase_of = |rooms: &CustomRooms| {
        rooms.watches().iter().map(|room| room.lobby()).find(|lobby| lobby.session_id == id).map(|lobby| lobby.phase)
    };
    until("the match", || {
        let _ = rooms.tick();
        phase_of(&rooms) == Some(SessionPhase::InMatch)
    });
    // Both rooms are taken now, so no third one opens.
    let _cid = welcomed(dial(&hub, named("Cid")));
    for _ in 0..3 {
        let _ = rooms.tick();
    }
    assert_eq!(rooms.watches().len(), 2);
    let token = pair[0].reconnect_token();
    drop(pair);
    let left = Instant::now();
    until("nobody in the match", || {
        let _ = rooms.tick();
        let lobbies = rooms.watches().iter().map(|room| room.lobby()).collect::<Vec<_>>();
        let lobby = lobbies.iter().find(|lobby| lobby.session_id == id).expect("the match waits");
        lobby.seats.iter().all(|seat| seat.status != SeatStatus::Connected)
    });
    // Ann makes it back in time.
    let ann = welcomed(dial(&hub, PeerConfig { reconnect_token: token, room_id: Some(room_id_of(id)), ..named("Ann") }));
    while left.elapsed() < Duration::from_millis(2_500) {
        let _ = rooms.tick();
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(phase_of(&rooms), Some(SessionPhase::InMatch));
    drop(ann);
    until("the end of the match", || {
        let _ = rooms.tick();
        phase_of(&rooms).is_none()
    });
    assert_eq!(rooms.watches().len(), 2, "there is a free lobby again");
}
