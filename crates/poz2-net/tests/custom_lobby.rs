//! A custom lobby on a server as its host sets it up: the map, the AI, the seats and who may find
//! it (#105, #117). Driven by hand, with a clock of its own.

use std::collections::BTreeMap;
use std::time::Duration;

use poz2_net::{
    AutomatchPlan, ConnId, DraftMode, GamePeer, MapSides, MatchKind, MatchListing, MatchStatus,
    MatchmakerConfig, MatchmakerServer, NetMsg, Outbound, PeerConfig, PrivateEloStore,
    ReservedSeat, SeatStatus, ServerSeed, SessionConfig, SessionCore, SessionHub, SessionLobby,
    SessionPhase, TeamSize, query_matches, ranked_map_pool, room_id_of,
};

/// What a seat says whose army is withheld.
const HIDDEN_FACTION: &str = "hidden";

const HOST: ConnId = 1;
const GUEST: ConnId = 2;

struct Room {
    core: SessionCore,
    now: u64,
    inbox: BTreeMap<ConnId, Vec<NetMsg>>,
}

impl Room {
    fn with(cfg: SessionConfig, players: ConnId) -> Self {
        let core = SessionCore::new(cfg, PrivateEloStore::in_memory());
        let mut room = Self {
            core,
            now: 50,
            inbox: BTreeMap::new(),
        };
        (1..=players).for_each(|conn| room.join(conn));
        room.inbox.clear();
        room
    }

    /// `players` people in a lobby for `size`; the first is its host.
    fn new(size: TeamSize, players: ConnId) -> Self {
        Self::with(cfg(size), players)
    }

    fn join(&mut self, conn: ConnId) {
        self.core.on_connect(conn, self.now);
        self.send(
            conn,
            serde_json::from_str(&format!(r#"{{"Hello":{{"name":"p{conn}"}}}}"#)).unwrap(),
        );
    }

    fn send(&mut self, conn: ConnId, msg: NetMsg) {
        self.core.on_message(conn, msg, self.now);
        self.deliver();
    }

    fn deliver(&mut self) {
        for out in self.core.drain_outbound() {
            if let Outbound::Send { to, msg } = out {
                to.into_iter()
                    .for_each(|conn| self.inbox.entry(conn).or_default().push(msg.clone()));
            }
        }
    }

    fn wait(&mut self, ms: u64) {
        for _ in 0..ms / 10 {
            self.now += 10;
            self.core.update(self.now);
        }
        self.deliver();
    }

    /// What `conn` is told about `msg`, if anything is wrong with it.
    fn refusal(&mut self, conn: ConnId, msg: NetMsg) -> Option<String> {
        self.inbox.clear();
        let before = self.core.lobby();
        self.send(conn, msg);
        let got = self.inbox.get(&conn).into_iter().flatten();
        let why = got
            .filter_map(|msg| {
                if let NetMsg::Error { message } = msg {
                    Some(message.clone())
                } else {
                    None
                }
            })
            .next();
        if why.is_some() {
            assert_eq!(self.core.lobby(), before, "a refusal changes nothing");
        }
        why
    }

    #[track_caller]
    fn refused(&mut self, conn: ConnId, msg: NetMsg, why: &str) {
        let got = self.refusal(conn, msg.clone());
        assert!(
            got.as_ref().is_some_and(|got| got.contains(why)),
            "{msg:?}: {got:?}"
        );
    }

    #[track_caller]
    fn accepted(&mut self, conn: ConnId, msg: NetMsg) -> SessionLobby {
        assert_eq!(self.refusal(conn, msg), None);
        self.core.lobby()
    }

    /// The last lobby `conn` was sent.
    fn seen_by(&self, conn: ConnId) -> &SessionLobby {
        let got = self.inbox.get(&conn).into_iter().flatten().rev();
        got.filter_map(|msg| {
            if let NetMsg::Lobby(lobby) = msg {
                Some(lobby)
            } else {
                None
            }
        })
        .next()
        .expect("a lobby")
    }

    fn seat_ids(&self) -> Vec<(u8, u8)> {
        self.core
            .lobby()
            .seats
            .iter()
            .map(|seat| (seat.player_id, seat.team))
            .collect()
    }
}

fn cfg(size: TeamSize) -> SessionConfig {
    SessionConfig {
        team_size: size,
        tick_hz: 0,
        spectator_delay_ticks: 0,
        ..SessionConfig::default()
    }
}

fn ai(player_id: u8, difficulty: u8) -> NetMsg {
    NetMsg::SetSeatAi {
        player_id,
        difficulty: Some(difficulty),
        faction: None,
        closed: false,
    }
}

fn empty(player_id: u8, closed: bool) -> NetMsg {
    NetMsg::SetSeatAi {
        player_id,
        difficulty: None,
        faction: None,
        closed,
    }
}

fn map(name: &str) -> NetMsg {
    NetMsg::SetMap { map: name.into() }
}

/// Every message of a host who sets the room up.
fn setup() -> [NetMsg; 4] {
    [
        map("2p_test"),
        ai(4, 5),
        NetMsg::SetTeamSize {
            size: TeamSize::ThreeVThree,
        },
        NetMsg::SetListed { listed: false },
    ]
}

#[test]
fn a_custom_room_has_a_map_from_the_first_hello() {
    for size in [
        TeamSize::OneVOne,
        TeamSize::TwoVTwo,
        TeamSize::ThreeVThree,
        TeamSize::FourVFour,
    ] {
        let mut room = Room::new(size, 0);
        room.join(HOST);
        let lobby = room.core.lobby();
        assert!(
            ranked_map_pool(size).contains(lobby.map.as_ref().unwrap()),
            "{:?}",
            lobby.map
        );
        let welcomed = room.inbox[&HOST].iter().find_map(|msg| match msg {
            NetMsg::Welcome { lobby, .. } => Some(lobby),
            _ => None,
        });
        assert_eq!(welcomed.unwrap().map, lobby.map);
        assert!(lobby.same_build(&poz2_version::wire_version()) && lobby.listed);
    }
}

#[test]
fn the_host_picks_the_map_and_everybody_sees_it() {
    let mut room = Room::new(TeamSize::TwoVTwo, 2);
    room.accepted(HOST, map(" 4p_\u{7}test "));
    assert_eq!(room.seen_by(GUEST).map.as_deref(), Some("4p_test"));
    room.refused(HOST, map("  \n"), "not a map");
    room.send(HOST, NetMsg::ForceStart);
    room.wait(6_000);
    assert_eq!(room.core.phase(), SessionPhase::InMatch);
    assert_eq!(
        room.core.lobby().map.as_deref(),
        Some("4p_test"),
        "and it is played"
    );
}

#[test]
fn only_the_host_sets_the_room_up_and_only_before_the_start() {
    let mut room = Room::new(TeamSize::TwoVTwo, 2);
    for msg in setup() {
        room.refused(GUEST, msg, "only the lobby host may");
    }
    room.send(HOST, NetMsg::ForceStart);
    let [map, ai, size, listed] = setup();
    for msg in [&map, &ai, &size] {
        room.refused(HOST, msg.clone(), "about to start");
    }
    assert!(
        !room.accepted(HOST, listed).listed,
        "who can find the room is no part of the match"
    );
    room.wait(6_000);
    assert_eq!(room.core.phase(), SessionPhase::InMatch);
    for msg in setup() {
        room.refused(HOST, msg, "too late");
    }

    let seats = ["p1", "p2"]
        .iter()
        .zip(0u8..)
        .map(|(name, team)| ReservedSeat {
            name: name.to_string(),
            team,
            faction_code: ["soviet", "german"][usize::from(team)].into(),
            ..ReservedSeat::default()
        });
    let plan = AutomatchPlan {
        map: "2p_test".into(),
        seats: seats.collect(),
        countdown_ms: 60_000,
        ..Default::default()
    };
    let mut matched = Room::with(
        SessionConfig {
            automatch: Some(plan),
            ..cfg(TeamSize::OneVOne)
        },
        1,
    );
    for msg in setup() {
        matched.refused(HOST, msg, "the matchmaker sets this match up");
    }
}

#[test]
fn an_ai_seat_plays_and_can_be_opened_or_closed() {
    let mut room = Room::new(TeamSize::TwoVTwo, 1);
    let lobby = room.accepted(HOST, ai(2, 99));
    let seat = lobby.seat(2).unwrap();
    assert_eq!(
        (seat.name.as_str(), seat.ai_difficulty, seat.status),
        ("CPU 1", Some(20), SeatStatus::AiTakeover)
    );
    assert_eq!(lobby.army_conflict(), None, "its army can fight the host's");
    let lobby = room.accepted(HOST, ai(4, 0));
    assert_eq!(
        (
            lobby.seat(4).unwrap().name.as_str(),
            lobby.seat(4).unwrap().ai_difficulty
        ),
        ("CPU 2", Some(1))
    );
    // Another level, another army: the same computer.
    let army = |code: &str| NetMsg::SetSeatAi {
        player_id: 2,
        difficulty: Some(7),
        faction: Some(code.into()),
        closed: false,
    };
    let lobby = room.accepted(HOST, army("okw"));
    let seat = lobby.seat(2).unwrap();
    assert_eq!(
        (
            seat.name.as_str(),
            seat.ai_difficulty,
            seat.faction_code.as_str()
        ),
        ("CPU 1", Some(7), "okw")
    );
    assert_eq!(
        room.accepted(HOST, ai(2, 8)).seat(2).unwrap().faction_code,
        "okw",
        "a new level keeps the army"
    );
    room.refused(HOST, army(HIDDEN_FACTION), "not an army");

    // Freed, its name is free as well.
    assert!(room.accepted(HOST, empty(2, true)).seat(2).unwrap().closed);
    let lobby = room.accepted(HOST, empty(2, false));
    let seat = lobby.seat(2).unwrap();
    assert!(
        seat.is_free() && seat.ai_difficulty.is_none() && seat.name.is_empty(),
        "{seat:?}"
    );
    assert_eq!(room.accepted(HOST, ai(3, 5)).seat(3).unwrap().name, "CPU 1");
    room.refused(HOST, ai(1, 5), "a player sits there");
    room.refused(HOST, ai(77, 5), "no such seat");

    room.send(HOST, NetMsg::ForceStart);
    room.wait(6_000);
    let lobby = room.core.lobby();
    assert_eq!(lobby.phase, SessionPhase::InMatch);
    let driven: Vec<u8> = lobby
        .seats
        .iter()
        .filter(|seat| seat.ai_takeover)
        .map(|seat| seat.player_id)
        .collect();
    assert_eq!(
        (driven, lobby.ai_driver()),
        (vec![3, 4], Some(1)),
        "the open seat is nobody's"
    );
}

/// The host picks the enemy AI's army, so they have to see it. People's stay secret.
#[test]
fn the_enemy_ai_has_no_secret_army() {
    let mut room = Room::new(TeamSize::TwoVTwo, 2);
    room.accepted(
        HOST,
        NetMsg::SetSeatAi {
            player_id: 4,
            difficulty: Some(5),
            faction: Some("okw".into()),
            closed: false,
        },
    );
    let seen = room.seen_by(HOST);
    assert_eq!(seen.seat(4).unwrap().faction_code, "okw");
    assert_eq!(seen.seat(2).unwrap().faction_code, HIDDEN_FACTION);
}

#[test]
fn nobody_sits_in_a_closed_seat_and_the_match_starts_without_it() {
    let mut room = Room::new(TeamSize::OneVOne, 1);
    let lobby = room.accepted(HOST, empty(2, true));
    let row = |lobby: &SessionLobby| {
        let row = MatchListing::from_lobby(lobby, "", "", 1, MatchKind::Custom);
        (row.filled, row.max, row.status)
    };
    assert_eq!(row(&lobby), (1, 1, MatchStatus::Full));
    room.join(GUEST);
    assert_eq!(
        room.core.lobby().occupied().count(),
        1,
        "a guest finds the lobby full"
    );
    room.refused(
        HOST,
        NetMsg::SwitchTeam { player_id: None },
        "the other team is full",
    );
    room.refused(HOST, NetMsg::ForceStart, "both teams need");
    assert_eq!(
        row(&room.accepted(HOST, empty(2, false))),
        (1, 2, MatchStatus::Open)
    );

    let mut room = Room::new(TeamSize::TwoVTwo, 2);
    room.accepted(HOST, empty(3, true));
    room.accepted(HOST, empty(4, true));
    for conn in [HOST, GUEST] {
        room.send(conn, NetMsg::SetReady { ready: true });
    }
    room.wait(6_000);
    assert_eq!(
        room.core.phase(),
        SessionPhase::InMatch,
        "everybody there is may be ready"
    );
}

#[test]
fn the_room_shrinks_only_as_far_as_its_people_fit() {
    let size = |size| NetMsg::SetTeamSize { size };
    let mut room = Room::new(TeamSize::ThreeVThree, 3);
    room.accepted(HOST, ai(4, 5));
    assert_eq!(
        room.seat_ids(),
        [(1, 0), (2, 1), (3, 0), (4, 1), (5, 0), (6, 1)]
    );
    room.refused(
        HOST,
        size(TeamSize::OneVOne),
        "Team 1 has 2 players, too many for a 1v1",
    );
    let lobby = room.accepted(HOST, size(TeamSize::TwoVTwo));
    assert_eq!(
        room.seat_ids(),
        [(1, 0), (2, 1), (3, 0), (4, 1)],
        "the open seats go before the AI's"
    );
    assert!(
        ranked_map_pool(TeamSize::TwoVTwo).contains(lobby.map.as_ref().unwrap()),
        "{:?}",
        lobby.map
    );

    // Guest and mate stay where they are; whoever comes next gets an id nobody has.
    room.core.on_disconnect(HOST, room.now);
    room.wait(10);
    let host = room.core.lobby().lobby_host.unwrap();
    assert_eq!(host, 2);
    assert_eq!(room.accepted(GUEST, size(TeamSize::OneVOne)).seats.len(), 2);
    assert_eq!(room.seat_ids(), [(2, 1), (3, 0)]);
    let picked = ranked_map_pool(TeamSize::TwoVTwo).swap_remove(0);
    room.accepted(GUEST, size(TeamSize::TwoVTwo));
    room.accepted(GUEST, map(&picked));
    assert_eq!(room.seat_ids().len(), 4);
    let ids: std::collections::BTreeSet<u8> = room.seat_ids().iter().map(|seat| seat.0).collect();
    assert_eq!(ids.len(), 4, "{ids:?}");
    let per_team = |team| room.seat_ids().iter().filter(|seat| seat.1 == team).count();
    assert_eq!((per_team(0), per_team(1)), (2, 2));
}

/// The seats fill from the lowest id up, and whoever came later once took the lobby over with one.
#[test]
fn the_host_stays_host_whoever_sits_down() {
    const LATE: ConnId = 7;
    let mut room = Room::new(TeamSize::TwoVTwo, 3);
    assert_eq!(room.core.lobby().lobby_host, Some(1));
    room.core.on_disconnect(HOST, room.now);
    assert_eq!(room.core.lobby().lobby_host, Some(2), "the next one takes over");
    room.join(LATE);
    let lobby = room.core.lobby();
    assert_eq!(lobby.seat(1).unwrap().name, "p7");
    assert_eq!(lobby.lobby_host, Some(2));
    assert_eq!(room.seen_by(LATE).lobby_host, Some(2), "and everybody is told so");
    room.refused(LATE, map("2p_test"), "only the lobby host may");
    room.accepted(GUEST, map("2p_test"));
    // New seats with low ids make no difference either.
    room.core.on_disconnect(LATE, room.now);
    let small = NetMsg::SetTeamSize { size: TeamSize::OneVOne };
    room.accepted(GUEST, small);
    assert_eq!(room.seat_ids(), [(2, 1), (3, 0)]);
    room.accepted(GUEST, NetMsg::SetTeamSize { size: TeamSize::TwoVTwo });
    room.join(LATE);
    assert_eq!(room.core.lobby().seat(1).unwrap().name, "p7");
    assert_eq!(room.core.lobby().lobby_host, Some(2));
    // When nobody is left, whoever comes next is host.
    [GUEST, 3, LATE].into_iter().for_each(|conn| room.core.on_disconnect(conn, room.now));
    assert_eq!(room.core.lobby().lobby_host, None);
    room.join(8);
    room.join(9);
    assert_eq!(room.core.lobby().lobby_host, Some(1));
}

/// A line that breaks in a match takes the seat from nobody, nor what goes with it.
#[test]
fn a_host_who_comes_back_to_the_match_is_host_again() {
    let mut room = Room::new(TeamSize::OneVOne, 0);
    room.join(HOST);
    let token = room.inbox[&HOST].iter().find_map(|msg| match msg {
        NetMsg::Welcome { reconnect_token, .. } => Some(*reconnect_token),
        _ => None,
    });
    room.join(GUEST);
    room.send(HOST, NetMsg::ForceStart);
    room.wait(6_000);
    assert_eq!(room.core.phase(), SessionPhase::InMatch);
    room.core.on_disconnect(HOST, room.now);
    assert_eq!(room.core.lobby().lobby_host, Some(2));
    room.core.on_connect(7, room.now);
    let hello = format!(r#"{{"Hello":{{"name":"p1","reconnect_token":{}}}}}"#, token.unwrap());
    room.send(7, serde_json::from_str(&hello).unwrap());
    assert_eq!(room.core.lobby().lobby_host, Some(1));
}

/// A failover host builds its seats from what the old one's lobby had, odd ids included.
#[test]
fn a_promoted_host_has_the_same_seats() {
    let mut room = Room::new(TeamSize::TwoVTwo, 3);
    room.core.on_disconnect(HOST, room.now);
    room.wait(10);
    room.accepted(
        GUEST,
        NetMsg::SetTeamSize {
            size: TeamSize::OneVOne,
        },
    );
    room.accepted(GUEST, NetMsg::SetListed { listed: false });
    let lobby = room.core.lobby();
    let seed = ServerSeed {
        lobby: lobby.clone(),
        seat_digests: Vec::new(),
        tick: 0,
        state_hash: 0,
        snapshot_bytes: Vec::new(),
        history: Vec::new(),
    };
    let promoted = SessionCore::from_seed(
        cfg(TeamSize::OneVOne),
        PrivateEloStore::in_memory(),
        seed,
        5,
    )
    .lobby();
    let ids = |lobby: &SessionLobby| {
        lobby
            .seats
            .iter()
            .map(|seat| (seat.player_id, seat.team))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&promoted), ids(&lobby));
    assert_eq!((promoted.listed, promoted.map), (false, lobby.map));
}

#[test]
fn a_draft_needs_people_and_gives_the_map_back_when_it_is_called_off() {
    let mut room = Room::new(TeamSize::OneVOne, 1);
    let draft = || NetMsg::StartDraft {
        mode: DraftMode::RollUntilReady,
    };
    room.accepted(HOST, ai(2, 5));
    room.refused(HOST, draft(), "a draft needs a player in every seat");
    room.accepted(HOST, empty(2, true));
    room.refused(HOST, draft(), "a draft needs a player in every seat");
    room.accepted(HOST, empty(2, false));
    room.accepted(HOST, map("2p_mine"));
    room.join(GUEST);
    assert_eq!(room.accepted(HOST, draft()).phase, SessionPhase::Drafting);
    assert_ne!(
        room.core.lobby().map.as_deref(),
        Some("2p_mine"),
        "a draft picks from the ranked maps"
    );
    room.core.on_disconnect(GUEST, room.now);
    room.wait(10);
    let lobby = room.core.lobby();
    assert_eq!(
        (lobby.phase, lobby.map.as_deref()),
        (SessionPhase::Lobby, Some("2p_mine"))
    );
}

#[test]
fn the_coin_and_the_choice_are_told_apart() {
    let mut room = Room::with(
        SessionConfig {
            map_sides: MapSides::Random,
            ..cfg(TeamSize::OneVOne)
        },
        1,
    );
    assert!(room.core.lobby().sides_randomized, "nobody has chosen yet");
    let coin = room.core.lobby().sides_swapped;
    let same = if coin {
        MapSides::Swapped
    } else {
        MapSides::Standard
    };
    let chosen = room.accepted(HOST, NetMsg::SetMapSides { sides: same });
    assert_eq!(
        (chosen.sides_swapped, chosen.sides_randomized),
        (coin, false)
    );
    assert!(
        !room.seen_by(HOST).sides_randomized,
        "sent although the sides are the same"
    );
    let back = room.accepted(
        HOST,
        NetMsg::SetMapSides {
            sides: MapSides::Random,
        },
    );
    assert_eq!((back.sides_swapped, back.sides_randomized), (coin, true));
}

/// Taken off the match list, a room is found by whoever has its id, and by nobody else.
#[test]
fn an_unlisted_room_is_found_by_its_id_only() {
    let wait = Duration::from_secs(10);
    let until = |what: &str, done: &mut dyn FnMut() -> bool| {
        let start = std::time::Instant::now();
        while !done() {
            assert!(start.elapsed() < wait, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let hub = SessionHub::bind("127.0.0.1:0").unwrap();
    let private = hub
        .open(cfg(TeamSize::TwoVTwo), PrivateEloStore::in_memory())
        .unwrap();
    let public = hub
        .open(cfg(TeamSize::TwoVTwo), PrivateEloStore::in_memory())
        .unwrap();
    let mm = MatchmakerServer::bind("127.0.0.1:0", MatchmakerConfig::default()).unwrap();
    mm.set_custom_sessions(vec![private.watch(), public.watch()]);
    let rows = || {
        let (_, rows, _) = query_matches(&mm.local_addr().to_string(), wait).unwrap();
        rows.into_iter()
            .filter(|row| row.kind == MatchKind::Custom)
            .map(|row| row.room_id)
            .collect::<Vec<_>>()
    };
    let dial = |name: &str, room: Option<&poz2_net::GameServer>| {
        let cfg = PeerConfig {
            name: name.into(),
            room_id: room.map(|room| room_id_of(room.session_id())),
            ..PeerConfig::default()
        };
        let mut peer = GamePeer::connect(&hub.local_addr().to_string(), cfg).unwrap();
        until("a welcome", &mut || {
            peer.poll();
            peer.session_id().is_some()
        });
        peer
    };
    let mut ann = dial("Ann", Some(&private));
    assert_eq!(rows().len(), 2);
    ann.send(NetMsg::SetListed { listed: false }).unwrap();
    until("the room off the list", &mut || {
        rows() == [room_id_of(public.session_id())]
    });
    let stranger = dial("Bob", None);
    assert_eq!(stranger.session_id(), Some(public.session_id()));
    let friend = dial("Cid", Some(&private));
    assert_eq!(friend.session_id(), Some(private.session_id()));
    ann.send(NetMsg::SetListed { listed: true }).unwrap();
    until("the room on the list", &mut || rows().len() == 2);
    assert_eq!(
        private.lobby().occupied().count(),
        2,
        "nobody had to leave for it"
    );
}
