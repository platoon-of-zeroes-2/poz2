//! Whoever a LAN or P2P host does not let in hears why, and whoever drops out of a running match
//! gets back in, as often as it takes.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    GamePeer, LobbySlot, MatchLobbyConfig, ModSet, NetClient, NetHost, NetMessage, PeerConfig, PeerEvent, RejectKind,
    ServerMsg, ServerRoomCode, SlotController, TickBundle, default_ai_level,
};
use poz2_sim::SimCommand;

const WAIT: Duration = Duration::from_secs(10);

/// The host in seat 1 and open seats for everybody else.
fn room(seats: u8) -> MatchLobbyConfig {
    let slot = |player_id: u8| LobbySlot {
        player_id,
        team: 1 - player_id % 2,
        faction_code: if player_id % 2 == 1 { "soviet" } else { "german" }.into(),
        controller: if player_id == 1 {
            SlotController::Human { name: "Host".into(), connected: true }
        } else {
            SlotController::Empty
        },
        ready: false,
        ai_level: default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    };
    MatchLobbyConfig {
        match_id: 94,
        map_path: "data/maps/2p_langres".into(),
        seed: 94,
        slots: (1..=seats).map(slot).collect(),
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
    }
}

fn next(client: &NetClient, what: &str, mut take: impl FnMut(ServerMsg) -> bool) {
    let start = Instant::now();
    loop {
        for msg in client.poll_messages() {
            if take(msg) {
                return;
            }
        }
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn token_of(client: &NetClient) -> String {
    let mut token = String::new();
    next(client, "the welcome", |msg| match msg {
        ServerMsg::Welcome { rejoin_token, .. } => {
            token = rejoin_token;
            true
        }
        ServerMsg::Error { message } => panic!("refused: {message}"),
        _ => false,
    });
    token
}

/// The client is refused in words, and then the line is closed.
fn refused(client: &NetClient, kind: RejectKind) -> String {
    let mut words = String::new();
    next(client, "a refusal", |msg| match msg {
        ServerMsg::Error { message } => {
            words = message;
            true
        }
        _ => false,
    });
    let start = Instant::now();
    while client.is_connected() {
        assert!(start.elapsed() < WAIT, "still connected after: {words}");
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(client.close_reason(), Some((kind, words.clone())));
    words
}

#[test]
fn every_kind_of_refusal_is_said_and_closes_the_line() {
    let host = NetHost::bind("127.0.0.1:0", room(2)).unwrap();
    let addr = host.local_addr().unwrap().to_string();

    let lost = NetClient::connect(&addr, "lost", Some("no-such-token".into())).unwrap();
    refused(&lost, RejectKind::BadToken);
    assert!(!lost.has_joined());
    let mods = ModSet { active_mods: vec!["a@1".into()], mod_set_hash: "ff".into() };
    let modded = NetClient::connect_with_mods(&addr, "modded", None, mods).unwrap();
    refused(&modded, RejectKind::SetupMismatch);

    let ann = NetClient::connect(&addr, "ann", None).unwrap();
    let token = token_of(&ann);
    assert!(ann.has_joined());
    let late = NetClient::connect(&addr, "late", None).unwrap();
    refused(&late, RejectKind::Full);

    host.start_match().unwrap();
    host.seal_and_broadcast_tick(0, None);
    let late = NetClient::connect(&addr, "late", None).unwrap();
    refused(&late, RejectKind::AlreadyStarted);

    // Another build: nobody can be brought in step with it, now or the next time.
    let other = "0.64.0+0ddba11";
    let old = NetClient::connect_as(&addr, "ann", Some(token.clone()), other.into()).unwrap();
    let why = refused(&old, RejectKind::VersionMismatch);
    assert!(why.contains("0.64.0") && RejectKind::VersionMismatch.is_final(), "{why}");
    assert!(ann.is_connected(), "a refused rejoin does not cost the seat's player their place");

    // The same release built from changed files differs in its stamp alone.
    let local = poz2_version::wire_version();
    let stamped = format!("{}.t1", local.split(".t").next().unwrap());
    assert_ne!(stamped, local);
    let changed = NetClient::connect_as(&addr, "ann", Some(token), stamped).unwrap();
    refused(&changed, RejectKind::VersionMismatch);

    drop(host);
    refused(&ann, RejectKind::Closed);
}

#[test]
fn a_session_player_who_finds_a_lan_room_is_told_so_and_stops() {
    let host = NetHost::bind("127.0.0.1:0", room(2)).unwrap();
    let mut peer = GamePeer::connect(&host.local_addr().unwrap().to_string(), PeerConfig::default()).unwrap();
    let start = Instant::now();
    let why = loop {
        let end = peer.poll().into_iter().find_map(|event| match event {
            PeerEvent::Disconnected { reason } => Some(reason),
            _ => None,
        });
        if let Some(reason) = end {
            break reason;
        }
        assert!(start.elapsed() < WAIT, "never told");
        thread::sleep(Duration::from_millis(5));
    };
    assert!(why.contains("LAN or P2P room"), "{why}");
}

#[test]
fn a_line_that_closes_without_a_word_is_still_explained() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let host = thread::spawn(move || {
        let (mut line, _) = listener.accept().unwrap();
        let _ = line.read(&mut [0u8; 4096]);
    });
    let client = NetClient::connect(&addr, "ann", None).unwrap();
    refused(&client, RejectKind::Unreachable);
    host.join().unwrap();
}

/// The P2P tunnel's end on the guest's machine takes a connection whether or not anybody is
/// behind it. That used to show "Connected" for ever.
#[test]
fn a_host_that_never_answers_is_given_up_on() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let client = NetClient::connect(&addr, "ann", None).unwrap();
    let _line = listener.accept().unwrap();
    let start = Instant::now();
    while client.is_connected() {
        assert!(!client.has_joined());
        assert!(start.elapsed() < Duration::from_secs(30), "waits for ever");
        thread::sleep(Duration::from_millis(20));
    }
    refused(&client, RejectKind::Unreachable);
}

#[test]
fn garbage_is_answered_with_a_version_mismatch() {
    let host = NetHost::bind("127.0.0.1:0", room(2)).unwrap();
    let mut line = TcpStream::connect(host.local_addr().unwrap()).unwrap();
    line.set_read_timeout(Some(WAIT)).unwrap();
    let payload = br#"{"Client":{"HelloFromTheFuture":{}}}"#;
    line.write_all(&(payload.len() as u32).to_be_bytes()).unwrap();
    line.write_all(payload).unwrap();
    let mut answer = Vec::new();
    line.read_to_end(&mut answer).unwrap();
    assert!(String::from_utf8_lossy(&answer).contains("version mismatch"));
}

#[test]
fn a_seat_the_host_gives_away_is_said_to_its_player() {
    let host = NetHost::bind("127.0.0.1:0", room(2)).unwrap();
    let ann = NetClient::connect(&host.local_addr().unwrap().to_string(), "ann", None).unwrap();
    token_of(&ann);
    host.update_slot(1, "german".into(), 1, SlotController::TacticalAi);
    refused(&ann, RejectKind::Closed);
}

/// The whole match so far, however many frames it comes in.
fn catch_up(client: &NetClient, last: u64) -> Vec<TickBundle> {
    let mut got: Vec<TickBundle> = Vec::new();
    next(client, "the catch-up", |msg| {
        match msg {
            ServerMsg::RejoinCatchup { history, .. } => {
                assert!(got.is_empty(), "one catch-up only");
                got = history;
            }
            ServerMsg::TickAdvance(bundle) => got.push(bundle),
            ServerMsg::Error { message } => panic!("refused: {message}"),
            _ => {}
        }
        got.last().is_some_and(|bundle| bundle.tick >= last)
    });
    got
}

/// A match with about 10 MB of orders behind it, which is more than one catch-up frame holds.
#[test]
fn many_rejoins_into_a_long_match_each_get_all_of_it() {
    let host = NetHost::bind("127.0.0.1:0", room(2)).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let ann = NetClient::connect(&addr, "ann", None).unwrap();
    let token = token_of(&ann);
    host.start_match().unwrap();
    drop(ann);
    let orders: Vec<SimCommand> = (0..100).map(|squad_id| SimCommand::Retreat { squad_id }).collect();
    let mut tick = 0;
    for _ in 0..3500 {
        host.submit_local_commands(1, orders.clone());
        host.seal_and_broadcast_tick(tick, Some(tick));
        tick += 1;
    }
    for round in 0..6 {
        let back = NetClient::connect(&addr, "ann", Some(token.clone())).unwrap();
        // The match goes on while the player catches up.
        for _ in 0..20 {
            host.seal_and_broadcast_tick(tick, Some(tick));
            tick += 1;
        }
        let got = catch_up(&back, tick - 1);
        assert!(got.iter().map(|bundle| bundle.tick).eq(0..tick), "round {round}: gaps or repeats");
        assert!(back.is_connected() && back.has_joined());
    }
}

/// Clicking Rejoin again and again while the one before is still catching up.
#[test]
fn a_burst_of_rejoins_leaves_the_last_one_in_and_tells_the_others() {
    let host = NetHost::bind("127.0.0.1:0", room(2)).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let ann = NetClient::connect(&addr, "ann", None).unwrap();
    let token = token_of(&ann);
    host.start_match().unwrap();
    for tick in 0..200 {
        host.seal_and_broadcast_tick(tick, Some(tick));
    }
    let mut lines = vec![ann];
    for _ in 0..30 {
        let back = NetClient::connect(&addr, "ann", Some(token.clone())).unwrap();
        catch_up(&back, 199);
        lines.push(back);
    }
    let last = lines.pop().unwrap();
    for line in &lines {
        let start = Instant::now();
        while line.is_connected() {
            assert!(start.elapsed() < WAIT, "an old line is still up");
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(line.close_reason().map(|(kind, _)| kind), Some(RejectKind::Superseded));
    }
    host.seal_and_broadcast_tick(200, None);
    assert_eq!(catch_up_live(&last), 200);
    assert!(last.is_connected());
}

fn catch_up_live(client: &NetClient) -> u64 {
    let mut tick = 0;
    next(client, "the next tick", |msg| match msg {
        ServerMsg::TickAdvance(bundle) => {
            tick = bundle.tick;
            true
        }
        _ => false,
    });
    tick
}

/// Loading the map and replaying the match keep the game thread busy for longer than the host
/// waits for a silent player (20 s).
#[test]
fn a_player_whose_game_is_busy_loading_is_not_dropped() {
    let host = NetHost::bind("127.0.0.1:0", room(2)).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let ann = NetClient::connect(&addr, "ann", None).unwrap();
    let token = token_of(&ann);
    host.start_match().unwrap();
    drop(ann);
    host.seal_and_broadcast_tick(0, None);
    let back = NetClient::connect(&addr, "ann", Some(token)).unwrap();
    catch_up(&back, 0);
    thread::sleep(Duration::from_secs(24));
    assert!(back.is_connected(), "{:?}", back.close_reason());
    host.seal_and_broadcast_tick(1, None);
    assert_eq!(catch_up_live(&back), 1);
}

fn on_a_server() -> ServerRoomCode {
    ServerRoomCode { addr: "203.0.113.9:7777".into(), session_id: 96 }
}

/// The host opens the match on a server: guests on its build are told the room, nobody else, and
/// whoever stays behind is sent away with a reason.
#[test]
fn a_host_leads_its_guests_to_a_server_and_turns_the_rest_away() {
    let host = NetHost::bind("127.0.0.1:0", room(4)).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    assert!(host.guests().is_empty());
    let ann = NetClient::connect(&addr, "ann", None).unwrap();
    token_of(&ann);
    let old = NetClient::connect_as(&addr, "old", None, "0.96.1+0000001".into()).unwrap();
    token_of(&old);
    let guests = host.guests();
    let seat = |name: &str| guests.iter().find(|s| matches!(&s.controller, SlotController::Human { name: n, .. } if n == name)).unwrap().player_id;
    assert_eq!(guests.len(), 2);

    assert!(!host.lead_to_server(1, &on_a_server()), "the host's own seat has no line");
    assert!(!host.lead_to_server(seat("old"), &on_a_server()), "an older build hangs up on the message");
    let nowhere = ServerRoomCode { addr: "nowhere".into(), session_id: 1 };
    assert!(!host.lead_to_server(seat("ann"), &nowhere));
    assert!(host.lead_to_server(seat("ann"), &on_a_server()));
    let mut said = String::new();
    next(&ann, "the way there", |msg| match msg {
        ServerMsg::MovedToServer { room } => {
            said = room;
            true
        }
        _ => false,
    });
    assert_eq!(ServerRoomCode::decode(&said).unwrap(), on_a_server());

    host.turn_away(seat("old"), "the match moved to a server");
    let words = loop {
        if let Some((_, words)) = old.close_reason() {
            break words;
        }
        thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(words, "the match moved to a server");
    assert!(!old.poll_messages().iter().any(|msg| matches!(msg, ServerMsg::MovedToServer { .. })));
    assert_eq!(host.guests().len(), 1, "the seat is free at once");
    assert!(ann.is_connected());

    host.start_match().unwrap();
    assert!(!host.lead_to_server(seat("ann"), &on_a_server()), "nobody is led out of a match");
}

/// Whoever hosts could send anything: only a room on a server, in the lobby the player was let
/// into, is passed on to the game.
#[test]
fn a_client_follows_only_out_of_the_lobby_and_only_into_a_room_on_a_server() {
    fn frame(line: &mut TcpStream, msg: ServerMsg) {
        let payload = serde_json::to_vec(&NetMessage::Server(msg)).unwrap();
        line.write_all(&u32::try_from(payload.len()).unwrap().to_be_bytes()).unwrap();
        line.write_all(&payload).unwrap();
    }
    let moved = |room: &str| ServerMsg::MovedToServer { room: room.into() };
    let good = on_a_server().encode().unwrap();
    let chat = |text: &str| ServerMsg::Chat { sender: "Host".into(), text: text.into(), team_only: false };
    let welcome = || ServerMsg::Welcome { assigned_player_id: 2, rejoin_token: "t".into(), lobby: room(2) };
    let cases = [
        (vec![moved(&good), welcome()], 0, "before the host let the player in"),
        (vec![welcome(), moved("203.0.113.9:7777"), moved("POZ2S-AAAA"), moved("")], 0, "no such room"),
        (vec![welcome(), ServerMsg::MatchStarted { lobby: room(2) }, moved(&good)], 0, "in the match"),
        (vec![welcome(), moved(&good)], 1, "in the lobby"),
    ];
    for (script, passed, what) in cases {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let last = chat("done");
        let host = thread::spawn(move || {
            let (mut line, _) = listener.accept().unwrap();
            let _ = line.read(&mut [0u8; 4096]);
            script.into_iter().chain([last]).for_each(|msg| frame(&mut line, msg));
            // The line stays open until the client is done with it.
            while line.read(&mut [0u8; 4096]).is_ok_and(|read| read > 0) {}
        });
        let client = NetClient::connect(&addr, "ann", None).unwrap();
        let mut got = 0;
        next(&client, what, |msg| match msg {
            ServerMsg::MovedToServer { room } => {
                assert_eq!(room, good);
                got += 1;
                false
            }
            ServerMsg::Chat { .. } => true,
            _ => false,
        });
        assert_eq!(got, passed, "{what}");
        assert!(client.is_connected(), "{what}: the lobby goes on");
        drop(client);
        host.join().unwrap();
    }
}
