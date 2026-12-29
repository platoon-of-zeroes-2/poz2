//! Short room codes over a real matchmaker on 127.0.0.1.

use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    DirectoryClient, DirectoryMsg, MatchmakerConfig, MatchmakerServer, RoomCode, RoomCodeLease, SHORT_ROOM_CODE_LEN,
    ServerRoomCode, resolve_room_code,
};

const WAIT: Duration = Duration::from_secs(10);

fn matchmaker() -> (MatchmakerServer, String) {
    let server = MatchmakerServer::bind("127.0.0.1:0", MatchmakerConfig::default()).unwrap();
    let addr = server.local_addr().to_string();
    (server, addr)
}

fn ticket(n: u8) -> String {
    let addrs = vec!["127.0.0.1:4433".parse().unwrap()];
    RoomCode { endpoint_id: [n; 32], relay_url: Some("https://relay.example./".into()), addrs }.encode()
}

fn ask(client: &DirectoryClient, msg: DirectoryMsg) -> DirectoryMsg {
    client.send(msg).unwrap();
    let answer = client.wait_for(WAIT, &mut Vec::new(), |m| {
        matches!(
            m,
            DirectoryMsg::RoomCodeRegistered { .. } | DirectoryMsg::RoomCodeResolved { .. } | DirectoryMsg::Error { .. }
        )
    });
    answer.expect("an answer")
}

#[test]
fn a_registered_room_is_found_by_its_code_until_its_host_leaves() {
    let (_server, addr) = matchmaker();
    let host = DirectoryClient::connect(&addr, WAIT).unwrap();
    let DirectoryMsg::RoomCodeRegistered { code } = ask(&host, DirectoryMsg::RegisterRoomCode { ticket: ticket(1) }) else {
        panic!("no code")
    };
    assert_eq!(code.len(), SHORT_ROOM_CODE_LEN);
    assert!(code.bytes().all(|b| b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ".contains(&b)), "{code}");

    let guest = DirectoryClient::connect(&addr, WAIT).unwrap();
    let typed = format!(" {}-{}", code[..3].to_lowercase(), code[3..].to_lowercase());
    let found = ask(&guest, DirectoryMsg::ResolveRoomCode { code: typed });
    assert_eq!(found, DirectoryMsg::RoomCodeResolved { code: code.clone(), ticket: Some(ticket(1)) });

    drop(host);
    let start = Instant::now();
    loop {
        match ask(&guest, DirectoryMsg::ResolveRoomCode { code: code.clone() }) {
            DirectoryMsg::RoomCodeResolved { ticket: None, .. } => break,
            DirectoryMsg::RoomCodeResolved { .. } => {}
            other => panic!("{other:?}"),
        }
        assert!(start.elapsed() < WAIT, "the code outlived its host");
        // Slowly: a connection may only ask so often.
        thread::sleep(Duration::from_millis(500));
    }
}

#[test]
fn unknown_codes_and_broken_tickets_are_answered() {
    let (_server, addr) = matchmaker();
    let client = DirectoryClient::connect(&addr, WAIT).unwrap();
    let unknown = ask(&client, DirectoryMsg::ResolveRoomCode { code: "k7m2qx".into() });
    assert_eq!(unknown, DirectoryMsg::RoomCodeResolved { code: "K7M2QX".into(), ticket: None });
    for bad in ["", "nonsense", "POZ2-NOTATICKET", &ticket(1).repeat(20)] {
        let answer = ask(&client, DirectoryMsg::RegisterRoomCode { ticket: bad.into() });
        assert!(matches!(&answer, DirectoryMsg::Error { message } if message.contains("ticket")), "{answer:?}");
    }
    // The connection is still good.
    let good = ask(&client, DirectoryMsg::RegisterRoomCode { ticket: ticket(1) });
    assert!(matches!(good, DirectoryMsg::RoomCodeRegistered { .. }));
}

#[test]
fn a_guest_may_type_the_short_code_or_paste_the_whole_ticket() {
    let (server, addr) = matchmaker();
    let lease = RoomCodeLease::open(&addr, &ticket(2), WAIT).unwrap();
    let code = lease.poll().expect("the code");
    assert_eq!(resolve_room_code(&addr, &code.to_lowercase(), WAIT).unwrap(), ticket(2));
    // A ticket needs no server at all.
    assert_eq!(resolve_room_code("127.0.0.1:1", &ticket(3), WAIT).unwrap(), ticket(3));
    // An unlisted room on a server has a ticket of its own kind, with a short code just the same.
    let room = ServerRoomCode { addr: "game.example.invalid:7477".into(), session_id: 42 };
    let private = RoomCodeLease::open(&addr, &room.encode().unwrap(), WAIT).unwrap();
    let found = resolve_room_code(&addr, &private.poll().unwrap(), WAIT).unwrap();
    assert_eq!(ServerRoomCode::decode(&found), Ok(room));
    let err = resolve_room_code(&addr, "ZZZZZZ", WAIT).unwrap_err().to_string();
    assert!(err.contains("no open room"), "{err}");
    assert!(resolve_room_code(&addr, "hello there", WAIT).is_err());
    assert!(RoomCodeLease::open(&addr, "POZ2-NOTATICKET", WAIT).is_err());

    drop(server);
    let start = Instant::now();
    while lease.poll().is_some() {
        assert!(start.elapsed() < WAIT, "the lease never noticed that its server is gone");
        thread::sleep(Duration::from_millis(20));
    }
}
