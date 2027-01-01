//! One search in several queues and on both sides, and the live queue counts, through a real
//! matchmaker on 127.0.0.1.

use std::path::PathBuf;
use std::time::Duration;

use poz2_net::{
    AiBrackets, AiLevels, AutomatchRequest, AutomatchSearch, DirectoryClient, DirectoryMsg, GamePeer, LadderKey,
    LadderStore, MatchmakerConfig, MatchmakerServer, ModeQueueCount, PeerConfig, SearchOptions, SearchStatus,
    SessionConfig, TeamSize, query_matches, session_addr_on,
};

use TeamSize::{OneVOne, ThreeVThree, TwoVTwo};

const WAIT: Duration = Duration::from_secs(10);

fn matchmaker(data_dir: Option<PathBuf>) -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        data_dir,
        session_host: "127.0.0.1".into(),
        session_template: SessionConfig { tick_hz: 0, ..SessionConfig::default() },
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
}

struct Player {
    client: DirectoryClient,
    name: String,
    rest: Vec<DirectoryMsg>,
}

impl Player {
    fn new(mm: &MatchmakerServer, name: &str) -> Self {
        let client = DirectoryClient::connect(&mm.local_addr().to_string(), WAIT).unwrap();
        Self { client, name: name.into(), rest: Vec::new() }
    }

    fn send(&self, msg: DirectoryMsg) {
        self.client.send(msg).unwrap();
    }

    fn wait<T>(&mut self, what: &str, pick: impl Fn(&DirectoryMsg) -> Option<T>) -> T {
        let found = self.client.wait_for(WAIT, &mut self.rest, |m| pick(m).is_some());
        found.as_ref().and_then(pick).unwrap_or_else(|| panic!("{}: no {what}, only {:?}", self.name, self.rest))
    }

    fn search(&self, modes: &[TeamSize], armies: &[&str]) {
        self.send(DirectoryMsg::search(AutomatchSearch {
            request: AutomatchRequest {
                name: self.name.clone(),
                mode: modes[0],
                faction: armies[0].into(),
                client_version: poz2_version::wire_version(),
                ..Default::default()
            },
            extra_modes: modes[1..].to_vec(),
            side_factions: armies.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        }));
    }

    fn searching(&mut self) -> SearchStatus {
        self.wait("search", |m| if let DirectoryMsg::Searching(s) = m { Some(s.clone()) } else { None })
    }

    /// Port, queue and the teams' Elo of the match found.
    fn found(&mut self) -> (u16, TeamSize, [f64; 2]) {
        self.wait("match", |m| match m {
            DirectoryMsg::MatchFound { port, mode, team_elo, .. } => Some((*port, *mode, *team_elo)),
            _ => None,
        })
    }

    /// Wait until `mode` is counted like this.
    fn pulse(&mut self, mode: TeamSize, allied: u32, axis: u32, flex: u32) {
        let wanted = ModeQueueCount { mode, allied, axis, flex };
        self.wait("queue count", |m| matches!(m, DirectoryMsg::QueuePulse(rows) if rows.contains(&wanted)).then_some(()));
    }

    fn error(&mut self) -> String {
        self.wait("refusal", |m| if let DirectoryMsg::Error { message } = m { Some(message.clone()) } else { None })
    }
}

#[test]
fn one_match_ends_the_whole_search_and_the_counts_follow() {
    let dir = std::env::temp_dir().join(format!("poz2-multi-queue-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // Ann has a rating in one of her queues.
    let mut ladder = LadderStore::load_in(&dir).unwrap();
    let side = |name: &str, army: &str| [(name.to_string(), army.to_string())];
    for _ in 0..5 {
        ladder.apply_result(OneVOne, [&side("Ann", "soviet"), &side("Zed", "okw")], 0).unwrap();
    }
    let rating = ladder.elo(&LadderKey::new("Ann", "soviet", OneVOne));

    let mm = matchmaker(Some(dir.clone()));
    let addr = mm.local_addr().to_string();
    let mut watcher = Player::new(&mm, "Watcher");
    watcher.send(DirectoryMsg::QueryQueuePulse);
    watcher.pulse(OneVOne, 0, 0, 0);

    let mut ann = Player::new(&mm, "Ann");
    ann.search(&[OneVOne, TwoVTwo, ThreeVThree], &["soviet", "german"]);
    let search = ann.searching();
    assert_eq!(search.active_modes, [OneVOne, TwoVTwo, ThreeVThree]);
    assert_eq!(search.active_factions, ["soviet", "german"]);
    watcher.pulse(ThreeVThree, 0, 0, 1);
    let (info, _, _) = query_matches(&addr, WAIT).unwrap();
    assert_eq!(info.queue_pulse.len(), 4, "a row for every queue");
    assert_eq!(info.queue_pulse[0], ModeQueueCount { mode: OneVOne, allied: 0, axis: 0, flex: 1 });
    assert_eq!(info.queued, [("1v1".to_string(), 1), ("2v2".into(), 1), ("3v3".into(), 1)]);
    assert_eq!(mm.queued(), 1, "one player");

    // Bob asks the old way.
    let mut bob = Player::new(&mm, "Bob");
    let request = AutomatchRequest {
        name: "Bob".into(),
        faction: "okw".into(),
        client_version: poz2_version::wire_version(),
        ..Default::default()
    };
    bob.send(DirectoryMsg::QueueAutomatch(request));
    let (port, mode, elo) = ann.found();
    assert_eq!((mode, elo[0], bob.found().0), (OneVOne, rating, port));
    assert_eq!(mm.queued(), 0);
    watcher.pulse(ThreeVThree, 0, 0, 0);

    // Bob joins the room and leaves it: Ann is back in all of her queues.
    let play = |name: &str| {
        let cfg = PeerConfig { name: name.into(), ..PeerConfig::default() };
        let mut peer = GamePeer::connect(&session_addr_on(&addr, port), cfg).unwrap();
        let start = std::time::Instant::now();
        while peer.player_id().is_none() {
            assert!(start.elapsed() < WAIT, "no seat for {name}");
            peer.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        peer
    };
    let _ann_plays = play("Ann");
    drop(play("Bob"));
    ann.rest.clear();
    ann.wait("end of the match", |m| matches!(m, DirectoryMsg::MatchAborted { priority_requeue: true, .. }).then_some(()));
    assert_eq!(ann.searching().active_modes, [OneVOne, TwoVTwo, ThreeVThree]);
    watcher.pulse(TwoVTwo, 0, 0, 1);

    // Hanging up ends all of it as well.
    drop(ann);
    watcher.pulse(TwoVTwo, 0, 0, 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_party_searches_in_several_queues_and_leaves_them_together() {
    let mm = matchmaker(None);
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    ann.search(&[OneVOne], &["soviet", "british"]);
    assert!(ann.error().contains("one Allied"));
    let version = poz2_version::wire_version;
    ann.send(DirectoryMsg::PartyCreate {
        name: "Ann".into(),
        mode: TwoVTwo,
        faction: "soviet".into(),
        client_version: version(),
        stats_hash: String::new(),
    });
    let code = ann.wait("party", |m| if let DirectoryMsg::PartyState(v) = m { Some(v.code.clone()) } else { None });
    bob.send(DirectoryMsg::PartyJoin {
        code,
        name: "Bob".into(),
        faction: "aef".into(),
        client_version: version(),
        stats_hash: String::new(),
    });
    bob.send(DirectoryMsg::PartyReady { ready: true });
    ann.wait("ready party", |m| {
        matches!(m, DirectoryMsg::PartyState(v) if v.members.len() == 2 && v.blocked.is_none()).then_some(())
    });
    let search = |extra: &[TeamSize]| DirectoryMsg::PartySearch { vetoes: Vec::new(), extra_modes: extra.to_vec(), also_vs_ai: Some(6) };
    ann.search(&[OneVOne, TwoVTwo], &["soviet"]);
    assert!(ann.error().contains("in a party"));
    ann.send(search(&[OneVOne]));
    assert!(ann.error().contains("do not fit into one 1v1 team"));
    ann.send(search(&[ThreeVThree]));
    for player in [&mut ann, &mut bob] {
        let status = player.searching();
        assert_eq!((status.active_modes, status.vs_ai), (vec![TwoVTwo, ThreeVThree], Some(6)));
    }
    assert_eq!(mm.queued(), 2);
    ann.send(DirectoryMsg::QueryQueuePulse);
    ann.pulse(ThreeVThree, 2, 0, 0);
    ann.send(DirectoryMsg::CancelAutomatch);
    bob.wait("end of the search", |m| matches!(m, DirectoryMsg::QueueLeft).then_some(()));
    assert_eq!(mm.queued(), 0);
}

/// Issues #113 and #116 over the wire: the seats of the match have one army of each pool and an AI
/// of the brackets, and the ladder is asked for every army of a pool.
#[test]
fn the_match_has_armies_out_of_the_pools_and_an_ai_out_of_the_brackets() {
    let dir = std::env::temp_dir().join(format!("poz2-army-pools-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut ladder = LadderStore::load_in(&dir).unwrap();
    let side = |name: &str, army: &str| [(name.to_string(), army.to_string())];
    for _ in 0..5 {
        ladder.apply_result(OneVOne, [&side("Ann", "soviet"), &side("Zed", "okw")], 0).unwrap();
    }
    let with = |army: &str| ladder.seeded_elo(&LadderKey::new("Ann", army, OneVOne), None);
    let ratings = [with("soviet"), with("aef"), with("british")];
    let mean = ratings.iter().sum::<f64>() / 3.0;
    assert!(ratings.iter().all(|r| (r - mean).abs() > 1.0), "{ratings:?}");

    let mm = matchmaker(Some(dir.clone()));
    let addr = mm.local_addr().to_string();
    let search = |name: &str, army: &str, pool: [&[&str]; 2]| AutomatchSearch {
        request: AutomatchRequest {
            name: name.into(),
            faction: army.into(),
            client_version: poz2_version::wire_version(),
            ..Default::default()
        },
        allied_pool: pool[0].iter().map(|a| a.to_string()).collect(),
        axis_pool: pool[1].iter().map(|a| a.to_string()).collect(),
        ..Default::default()
    };
    let seats = |port: u16, name: &str, pick: &dyn Fn(&poz2_net::SessionLobby) -> bool| {
        let cfg = PeerConfig { name: name.into(), ..PeerConfig::default() };
        let mut peer = GamePeer::connect(&session_addr_on(&addr, port), cfg).unwrap();
        let start = std::time::Instant::now();
        loop {
            peer.poll();
            if let Some(lobby) = peer.lobby().filter(|lobby| pick(lobby)) {
                return lobby.seats.clone();
            }
            assert!(start.elapsed() < WAIT, "no room for {name}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    ann.send(DirectoryMsg::search(search("Ann", "soviet", [&["soviet", "aef", "british"], &[]])));
    assert_eq!(ann.searching().active_factions, ["soviet", "aef", "british"]);
    bob.send(DirectoryMsg::search(search("Bob", "okw", [&[], &["german", "okw"]])));
    let (port, _, elo) = ann.found();
    bob.found();
    assert!(ratings.contains(&elo[0]), "the rating of one army, not the mean: {elo:?}");
    let seat = seats(port, "Ann", &|lobby| !lobby.seats.is_empty());
    let own = seat.iter().find(|s| s.name == "Ann").unwrap();
    assert!(poz2_net::faction_is_allied(&own.faction_code) == Some(true), "{own:?}");

    // The brackets of a client of v0.99.2, one rank alone, and a few of them (issue #116).
    let old = SearchOptions { ai_brackets: AiBrackets::from(0b1000), ..Default::default() };
    let new = |levels: AiLevels| SearchOptions::default().with_ai_levels(levels);
    for (name, options, range) in [
        ("Cid", old, 16..=20),
        ("Dee", new(AiLevels::only(20)), 20..=20),
        ("Eve", new(AiLevels::span(18, 20)), 18..=20),
    ] {
        let mut player = Player::new(&mm, name);
        let mut alone = search(name, "german", [&[], &["german", "west_german"]]);
        alone.request.vs_ai = true;
        alone.request.ai_difficulty = 18;
        player.send(DirectoryMsg::search_with(alone, options));
        let status = player.searching();
        assert_eq!((status.vs_ai, status.ai_levels()), (Some(18), range.clone().collect()), "{name}");
        let port = player.found().0;
        let seat = seats(port, name, &|lobby| lobby.seats.len() == 2);
        let level = seat.iter().find_map(|s| s.ai_difficulty).unwrap();
        assert!(range.contains(&level), "{name}: {level}");
        let own = seat.iter().find(|s| s.name == name).unwrap();
        assert_eq!(poz2_net::faction_is_allied(&own.faction_code), Some(false));
    }
    let _ = std::fs::remove_dir_all(dir);
}
