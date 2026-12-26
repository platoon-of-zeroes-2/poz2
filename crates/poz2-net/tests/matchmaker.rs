//! Milestone 78 loopback tests of the `poz2-server` matchmaker on 127.0.0.1: the match
//! browser list, the 1v1 automatch queue (pairing on an unvetoed map and the session it
//! opens) and the persistent Rank 1-20 ladder across a server reload.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    AutomatchRequest, DirectoryClient, DirectoryMsg, GamePeer, GameServer, MatchKind, MatchStatus,
    MatchmakerConfig, MatchmakerServer, NetMsg, PeerConfig, PeerEvent, PrivateEloStore, SessionConfig,
    SessionPhase, TeamSize, query_matches, ranked_map_pool, rank_from_elo, session_addr_on,
};

const WAIT: Duration = Duration::from_secs(15);

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("poz2-m78-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn matchmaker(dir: Option<PathBuf>) -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        server_name: "Test server".into(),
        custom_title: "Friday lobby".into(),
        data_dir: dir,
        session_host: "127.0.0.1".into(),
        session_template: SessionConfig { tick_hz: 0, grace_ms: 200, ..SessionConfig::default() },
        automatch_countdown_ms: 0,
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).expect("bind matchmaker")
}

fn queue(client: &DirectoryClient, name: &str, faction: &str, vetoes: &[String]) {
    client
        .send(DirectoryMsg::QueueAutomatch(AutomatchRequest {
            name: name.into(),
            mode: TeamSize::OneVOne,
            faction: faction.into(),
            vetoes: vetoes.to_vec(),
            client_version: poz2_version::wire_version(),
            stats_hash: String::new(),
            ..Default::default()
        }))
        .expect("queue");
}

struct Found {
    map: String,
    port: u16,
    team: u8,
    room_id: String,
}

fn wait_found(client: &DirectoryClient, buf: &mut Vec<DirectoryMsg>) -> Found {
    match client.wait_for(WAIT, buf, |m| matches!(m, DirectoryMsg::MatchFound { .. })) {
        Some(DirectoryMsg::MatchFound { map, port, team, room_id, mode, roster, .. }) => {
            assert_eq!(mode, TeamSize::OneVOne);
            assert_eq!(roster[0].len(), 1);
            assert_eq!(roster[1].len(), 1);
            Found { map, port, team, room_id }
        }
        other => panic!("no MatchFound: {other:?}; have {buf:?}"),
    }
}

fn peer(addr: &str, name: &str) -> GamePeer {
    GamePeer::connect(addr, PeerConfig { name: name.into(), ..PeerConfig::default() }).expect("join automatch session")
}

fn wait_started(peers: &mut [&mut GamePeer]) {
    let start = Instant::now();
    let mut started = vec![false; peers.len()];
    while started.iter().any(|s| !s) {
        assert!(start.elapsed() < WAIT, "the automatch never started");
        for (i, p) in peers.iter_mut().enumerate() {
            for event in p.poll() {
                if matches!(event, PeerEvent::Net(NetMsg::MatchStart { .. })) {
                    started[i] = true;
                }
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// BUG-442 (a): two players in the 1v1 queue are paired on a map neither struck, and the
/// session the matchmaker opens takes exactly them and starts on its own.
#[test]
fn m78_two_1v1_players_are_paired_on_an_unvetoed_map() {
    let mm = matchmaker(None);
    let addr = mm.local_addr().to_string();
    let pool = ranked_map_pool(TeamSize::OneVOne);
    let ann_vetoes: Vec<String> = pool[..3].to_vec();
    let bo_vetoes: Vec<String> = pool[3..6].to_vec();

    let ann = DirectoryClient::connect(&addr, WAIT).unwrap();
    let bo = DirectoryClient::connect(&addr, WAIT).unwrap();
    let (mut ann_buf, mut bo_buf) = (Vec::new(), Vec::new());
    queue(&ann, "Ann", "soviet", &ann_vetoes);
    let queued = ann.wait_for(WAIT, &mut ann_buf, |m| matches!(m, DirectoryMsg::Queued(_)));
    assert!(matches!(queued, Some(DirectoryMsg::Queued(ref s)) if s.queued == 1 && s.position == 1), "{queued:?}");
    queue(&bo, "Bo", "OKW", &bo_vetoes);

    let a = wait_found(&ann, &mut ann_buf);
    let b = wait_found(&bo, &mut bo_buf);
    assert_eq!(a.room_id, b.room_id);
    assert_eq!(a.port, b.port);
    assert_eq!(a.map, b.map);
    assert!(pool.contains(&a.map));
    assert!(!ann_vetoes.contains(&a.map) && !bo_vetoes.contains(&a.map), "{} was vetoed", a.map);
    assert_eq!((a.team, b.team), (0, 1), "Allies (Soviet) team 0, Axis (OKW) team 1");
    assert_eq!(mm.queued(), 0);

    // The browser lists the new automatch.
    let (info, list, _ping) = query_matches(&addr, WAIT).unwrap();
    assert_eq!(info.name, "Test server");
    let row = list.iter().find(|l| l.room_id == a.room_id).expect("automatch listed");
    assert_eq!(row.kind, MatchKind::Automatch);
    assert_eq!(row.mode, "1v1");
    assert_eq!(row.map, a.map);

    // A stranger cannot take a reserved seat.
    let session_addr = session_addr_on(&addr, a.port);
    let mut stranger = peer(&session_addr, "Mallory");
    let start = Instant::now();
    let mut refused = false;
    while !refused && start.elapsed() < WAIT {
        refused = stranger.poll().iter().any(|e| {
            matches!(e, PeerEvent::Net(NetMsg::Error { message }) if message.contains("reserved"))
                || matches!(e, PeerEvent::Disconnected { .. })
        });
        thread::sleep(Duration::from_millis(5));
    }
    assert!(refused, "the reserved session refused a stranger");

    let mut ann_peer = peer(&session_addr, "Ann");
    let mut bo_peer = peer(&session_addr, "Bo");
    wait_started(&mut [&mut ann_peer, &mut bo_peer]);
    let lobby = ann_peer.lobby().expect("lobby").clone();
    assert_eq!(lobby.phase, SessionPhase::InMatch);
    assert_eq!(lobby.map.as_deref(), Some(a.map.as_str()));
    let ann_seat = lobby.seats.iter().find(|s| s.name == "Ann").unwrap();
    let bo_seat = lobby.seats.iter().find(|s| s.name == "Bo").unwrap();
    assert_eq!((ann_seat.team, ann_seat.faction_code.as_str()), (0, "soviet"));
    assert_eq!((bo_seat.team, bo_seat.faction_code.as_str()), (1, "west_german"));
}

/// BUG-442 (b): a finished automatch moves both players' Elo and Rank 1-20 for that army
/// and queue, both are told, and the ladder survives a server restart.
#[test]
fn m78_match_result_updates_elo_and_rank_and_persists_across_reload() {
    let dir = temp_dir("ladder");
    let mm = matchmaker(Some(dir.clone()));
    let addr = mm.local_addr().to_string();
    let ann = DirectoryClient::connect(&addr, WAIT).unwrap();
    let bo = DirectoryClient::connect(&addr, WAIT).unwrap();
    let (mut ann_buf, mut bo_buf) = (Vec::new(), Vec::new());
    queue(&ann, "Ann", "aef", &[]);
    queue(&bo, "Bo", "german", &[]);
    let found = wait_found(&ann, &mut ann_buf);
    wait_found(&bo, &mut bo_buf);
    let session_addr = session_addr_on(&addr, found.port);
    let mut ann_peer = peer(&session_addr, "Ann");
    let mut bo_peer = peer(&session_addr, "Bo");
    wait_started(&mut [&mut ann_peer, &mut bo_peer]);

    // Both report that team 0 (Ann, USF) won.
    ann_peer.send(NetMsg::ReportResult { winning_team: 0 }).unwrap();
    bo_peer.send(NetMsg::ReportResult { winning_team: 0 }).unwrap();
    let update = ann.wait_for(WAIT, &mut ann_buf, |m| matches!(m, DirectoryMsg::LadderUpdate(_)));
    let Some(DirectoryMsg::LadderUpdate(changes)) = update else {
        panic!("Ann got no ladder update; have {ann_buf:?}");
    };
    assert!(bo.wait_for(WAIT, &mut bo_buf, |m| matches!(m, DirectoryMsg::LadderUpdate(_))).is_some());
    let ann_change = changes.iter().find(|c| c.name == "Ann").unwrap();
    let bo_change = changes.iter().find(|c| c.name == "Bo").unwrap();
    assert!(ann_change.won && !bo_change.won);
    assert!(ann_change.new_elo > ann_change.old_elo && bo_change.new_elo < bo_change.old_elo);
    assert_eq!(ann_change.new_rank, rank_from_elo(ann_change.new_elo));
    assert_eq!((ann_change.wins, ann_change.losses), (1, 0));
    assert_eq!(ann_change.faction, "aef");
    assert!(dir.join("ladder.json").exists(), "the ladder is on disk");

    // Restart: the ladder comes back from disk with the same numbers.
    drop((ann_peer, bo_peer, ann, bo));
    drop(mm);
    let mm = matchmaker(Some(dir.clone()));
    let client = DirectoryClient::connect(&mm.local_addr().to_string(), WAIT).unwrap();
    let mut buf = Vec::new();
    client.send(DirectoryMsg::Standings { name: "ann".into() }).unwrap();
    let Some(DirectoryMsg::StandingsRows { rows, .. }) =
        client.wait_for(WAIT, &mut buf, |m| matches!(m, DirectoryMsg::StandingsRows { .. }))
    else {
        panic!("no standings");
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].mode, TeamSize::OneVOne);
    assert!((rows[0].elo - ann_change.new_elo).abs() < 1e-9);
    assert_eq!(rows[0].rank, ann_change.new_rank);
    assert_eq!((rows[0].wins, rows[0].losses, rows[0].position), (1, 0, 1));
    client
        .send(DirectoryMsg::Leaderboard { mode: TeamSize::OneVOne, faction: None, limit: 10 })
        .unwrap();
    let Some(DirectoryMsg::LeaderboardRows { rows, .. }) =
        client.wait_for(WAIT, &mut buf, |m| matches!(m, DirectoryMsg::LeaderboardRows { .. }))
    else {
        panic!("no leaderboard");
    };
    assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Ann", "Bo"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// BUG-441: the server's custom lobby is listed with its title, map, mode, seats, build and
/// status, and the list follows the lobby as players join.
#[test]
fn m78_browser_lists_the_custom_session() {
    let mm = matchmaker(None);
    let session = GameServer::bind(
        "127.0.0.1:0",
        SessionConfig { team_size: TeamSize::TwoVTwo, tick_hz: 0, ..SessionConfig::default() },
        PrivateEloStore::in_memory(),
    )
    .unwrap();
    mm.set_custom_sessions(vec![session.watch()]);
    let addr = mm.local_addr().to_string();
    let (_, list, ping) = query_matches(&addr, WAIT).unwrap();
    assert!(ping < 5_000);
    assert_eq!(list.len(), 1);
    let row = &list[0];
    assert_eq!((row.title.as_str(), row.mode.as_str(), row.filled, row.max), ("Friday lobby", "2v2", 0, 4));
    assert_eq!(row.status, MatchStatus::Open);
    assert_eq!(row.port, session.local_addr().port());
    assert!(row.joinable());
    assert!(row.compatible_with(&poz2_version::wire_version()));

    let mut host = peer(&session_addr_on(&addr, row.port), "Hostess");
    let start = Instant::now();
    loop {
        let _ = host.poll();
        let (_, list, _) = query_matches(&addr, WAIT).unwrap();
        if list[0].filled == 1 {
            assert_eq!(list[0].host_name, "Hostess");
            break;
        }
        assert!(start.elapsed() < WAIT, "the list never showed the joined player");
        thread::sleep(Duration::from_millis(20));
    }
}
