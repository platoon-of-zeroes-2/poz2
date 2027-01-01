//! Parties, the match history and Watch Live through a real matchmaker on 127.0.0.1.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    AutomatchRequest, DirectoryClient, DirectoryMsg, GamePeer, MatchKind, MatchmakerConfig, MatchmakerServer, NetMsg,
    PartyView, PeerConfig, PeerEvent, SessionConfig, SessionPhase, TeamSize, query_matches, session_addr_on,
};

const WAIT: Duration = Duration::from_secs(15);

fn matchmaker(dir: Option<PathBuf>, session: SessionConfig) -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        data_dir: dir,
        session_host: "127.0.0.1".into(),
        session_template: session,
        automatch_countdown_ms: 0,
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).expect("bind matchmaker")
}

fn by_hand() -> SessionConfig {
    SessionConfig { tick_hz: 0, grace_ms: 200, ..SessionConfig::default() }
}

/// A player's connection to the matchmaker and what it has not looked at yet.
struct Player {
    name: String,
    client: DirectoryClient,
    buf: Vec<DirectoryMsg>,
}

struct Found {
    port: u16,
    team: u8,
    roster: [Vec<(String, String)>; 2],
    room_id: String,
}

impl Player {
    fn new(addr: &str, name: &str) -> Self {
        Self { name: name.into(), client: DirectoryClient::connect(addr, WAIT).unwrap(), buf: Vec::new() }
    }

    fn send(&self, msg: DirectoryMsg) {
        self.client.send(msg).unwrap();
    }

    fn wait(&mut self, what: &str, pred: impl Fn(&DirectoryMsg) -> bool) -> DirectoryMsg {
        let found = self.client.wait_for(WAIT, &mut self.buf, pred);
        found.unwrap_or_else(|| panic!("{}: no {what}; have {:?}", self.name, self.buf))
    }

    /// The next look at the party that `pred` accepts.
    fn party(&mut self, what: &str, pred: impl Fn(&PartyView) -> bool) -> PartyView {
        let DirectoryMsg::PartyState(view) = self.wait(what, |m| matches!(m, DirectoryMsg::PartyState(v) if pred(v)))
        else {
            unreachable!()
        };
        view
    }

    fn error(&mut self) -> String {
        let DirectoryMsg::Error { message } = self.wait("refusal", |m| matches!(m, DirectoryMsg::Error { .. })) else {
            unreachable!()
        };
        message
    }

    fn create(&mut self, mode: TeamSize, faction: &str) -> String {
        self.send(DirectoryMsg::PartyCreate {
            name: self.name.clone(),
            mode,
            faction: faction.into(),
            client_version: poz2_version::wire_version(),
            stats_hash: String::new(),
        });
        self.party("party", |v| v.members.len() == 1).code
    }

    fn join(&self, code: &str, faction: &str) {
        self.send(DirectoryMsg::PartyJoin {
            code: code.into(),
            name: self.name.clone(),
            faction: faction.into(),
            client_version: poz2_version::wire_version(),
            stats_hash: String::new(),
        });
    }

    fn queue(&self, mode: TeamSize, faction: &str) {
        self.send(DirectoryMsg::QueueAutomatch(AutomatchRequest {
            name: self.name.clone(),
            mode,
            faction: faction.into(),
            vetoes: Vec::new(),
            client_version: poz2_version::wire_version(),
            stats_hash: String::new(),
            ..Default::default()
        }));
    }

    fn found(&mut self) -> Found {
        match self.wait("match", |m| matches!(m, DirectoryMsg::MatchFound { .. })) {
            DirectoryMsg::MatchFound { port, team, roster, room_id, .. } => Found { port, team, roster, room_id },
            _ => unreachable!(),
        }
    }
}

/// `names` as a party, everybody ready. The first one leads.
fn party(addr: &str, mode: TeamSize, names: &[&str], armies: &[&str]) -> Vec<Player> {
    let mut players: Vec<Player> = names.iter().map(|n| Player::new(addr, n)).collect();
    let code = players[0].create(mode, armies[0]);
    for (i, player) in players.iter_mut().enumerate().skip(1) {
        player.join(&code, armies[i]);
        player.party("welcome", |v| v.members.len() == i + 1);
        player.send(DirectoryMsg::PartyReady { ready: true });
    }
    players[0].party("ready party", |v| v.members.len() == names.len() && v.blocked.is_none());
    players
}

fn peer(addr: &str, name: &str, spectator: bool) -> GamePeer {
    let cfg = PeerConfig { name: name.into(), spectator, ..PeerConfig::default() };
    GamePeer::connect(addr, cfg).expect("join the session")
}

fn wait_net(peers: &mut [GamePeer], what: &str, pred: impl Fn(&NetMsg) -> bool) {
    let start = Instant::now();
    let mut seen = vec![false; peers.len()];
    while seen.iter().any(|s| !s) {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        for (peer, seen) in peers.iter_mut().zip(&mut seen) {
            *seen |= peer.poll().iter().any(|e| matches!(e, PeerEvent::Net(m) if pred(m)));
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// Everyone goes to the session the matchmaker opened, and it starts.
fn play(addr: &str, port: u16, names: &[&str]) -> Vec<GamePeer> {
    let session = session_addr_on(addr, port);
    let mut peers: Vec<GamePeer> = names.iter().map(|n| peer(&session, n, false)).collect();
    wait_net(&mut peers, "the start", |m| matches!(m, NetMsg::MatchStart { .. }));
    peers
}

#[test]
fn two_friends_in_the_2v2_queue_play_side_by_side() {
    let mm = matchmaker(None, by_hand());
    let addr = mm.local_addr().to_string();
    // Strangers were here first, one of them on the friends' side.
    let mut strangers = [Player::new(&addr, "S1"), Player::new(&addr, "S2"), Player::new(&addr, "S3")];
    strangers[0].queue(TeamSize::TwoVTwo, "aef");
    strangers[1].queue(TeamSize::TwoVTwo, "okw");
    for s in &mut strangers[..2] {
        s.wait("place in the queue", |m| matches!(m, DirectoryMsg::Queued(_)));
    }
    let mut friends = party(&addr, TeamSize::TwoVTwo, &["Ann", "Bob"], &["soviet", "british"]);
    friends[1].send(DirectoryMsg::PartyQueue { vetoes: Vec::new() });
    assert!(friends[1].error().contains("leader"));
    friends[0].send(DirectoryMsg::PartyQueue { vetoes: Vec::new() });
    for f in &mut friends {
        f.party("search", |v| v.queued);
        f.wait("place in the queue", |m| matches!(m, DirectoryMsg::Queued(_)));
    }
    assert_eq!(mm.queued(), 4);
    strangers[2].queue(TeamSize::TwoVTwo, "german");
    let (a, b) = (friends[0].found(), friends[1].found());
    assert_eq!((a.team, b.team, &a.room_id), (0, 0, &b.room_id));
    let team = |t: usize| a.roster[t].iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>();
    assert_eq!((team(0), team(1)), (vec!["Ann", "Bob"], vec!["S2", "S3"]));
    // The session seats them so, and the party is there for the next match.
    let peers = play(&addr, a.port, &["Ann", "Bob", "S2", "S3"]);
    let lobby = peers[0].lobby().unwrap();
    let team_of = |n: &str| lobby.seats.iter().find(|s| s.name == n).unwrap().team;
    assert_eq!([team_of("Ann"), team_of("Bob"), team_of("S2")], [0, 0, 1]);
    let after = friends[0].party("party after the match", |v| !v.queued && v.members.iter().all(|m| !m.ready));
    assert_eq!(after.members.len(), 2);
    assert_eq!(mm.queued(), 1, "the other stranger still waits");
}

#[test]
fn four_friends_meet_four_others_in_the_4v4_queue() {
    let mm = matchmaker(None, by_hand());
    let addr = mm.local_addr().to_string();
    let axis = ["okw", "german", "okw", "german"];
    let allies = ["soviet", "aef", "british", "soviet"];
    let mut reds = party(&addr, TeamSize::FourVFour, &["A1", "A2", "A3", "A4"], &axis);
    let mut blues = party(&addr, TeamSize::FourVFour, &["B1", "B2", "B3", "B4"], &allies);
    reds[0].send(DirectoryMsg::PartyQueue { vetoes: Vec::new() });
    blues[0].send(DirectoryMsg::PartyQueue { vetoes: Vec::new() });
    let red: Vec<Found> = reds.iter_mut().map(Player::found).collect();
    let blue: Vec<Found> = blues.iter_mut().map(Player::found).collect();
    assert!(red.iter().all(|f| f.team == 1 && f.room_id == red[0].room_id));
    assert!(blue.iter().all(|f| f.team == 0 && f.room_id == red[0].room_id));
    let names: Vec<&str> = red[0].roster[1].iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["A1", "A2", "A3", "A4"]);
}

#[test]
fn a_party_falls_apart_cleanly() {
    let mm = matchmaker(None, by_hand());
    let addr = mm.local_addr().to_string();
    let mut trio = party(&addr, TeamSize::FourVFour, &["Ann", "Bob", "Cid"], &["soviet"; 3]);
    let code = trio[0].party("trio", |v| v.members.len() == 3).code;
    // Nobody queues past their party.
    trio[1].queue(TeamSize::OneVOne, "soviet");
    assert!(trio[1].error().contains("party"));
    trio[0].send(DirectoryMsg::PartyQueue { vetoes: Vec::new() });
    trio[2].party("search", |v| v.queued);
    assert_eq!(mm.queued(), 3);
    trio[1].send(DirectoryMsg::CancelAutomatch);
    assert!(trio[1].error().contains("leader"));
    // Taking the ready back stops the search for all.
    trio[1].send(DirectoryMsg::PartyReady { ready: false });
    for p in &mut trio {
        p.wait("end of the search", |m| matches!(m, DirectoryMsg::QueueLeft));
    }
    assert_eq!(mm.queued(), 0);
    trio[1].send(DirectoryMsg::PartyReady { ready: true });
    trio[0].party("ready again", |v| !v.queued && v.blocked.is_none());
    trio[0].send(DirectoryMsg::PartyQueue { vetoes: Vec::new() });
    trio[1].party("search", |v| v.queued);

    // The leader's game crashes: the search ends and the next one leads.
    drop(trio.remove(0));
    let view = trio[0].party("lead", PartyView::is_leader);
    assert!(view.members.len() == 2 && !view.queued && view.code == code);
    assert_eq!(mm.queued(), 0);
    trio[0].send(DirectoryMsg::PartyDisband);
    for p in &mut trio {
        p.wait("goodbye", |m| matches!(m, DirectoryMsg::PartyClosed { .. }));
    }
    trio[1].join(&code, "soviet");
    assert!(trio[1].error().contains("no party"));
}

/// The result of a match is still there, with its Elo, after the server came up again.
#[test]
fn ratings_and_history_survive_a_restart() {
    let dir = std::env::temp_dir().join(format!("poz2-party-history-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mm = matchmaker(Some(dir.clone()), SessionConfig { tick_hz: 200, spectator_delay_ticks: 0, ..by_hand() });
    let addr = mm.local_addr().to_string();
    let mut friends = party(&addr, TeamSize::TwoVTwo, &["Ann", "Bob"], &["soviet", "aef"]);
    let foes = [Player::new(&addr, "X1"), Player::new(&addr, "X2")];
    foes[0].queue(TeamSize::TwoVTwo, "okw");
    foes[1].queue(TeamSize::TwoVTwo, "german");
    friends[0].send(DirectoryMsg::PartyQueue { vetoes: Vec::new() });
    let found = friends[0].found();
    let mut peers = play(&addr, found.port, &["Ann", "Bob", "X1", "X2"]);
    wait_net(&mut peers, "two seconds of play", |m| matches!(m, NetMsg::Tick(b) if b.tick >= 420));
    for p in &mut peers {
        p.send(NetMsg::ReportResult { winning_team: 1 }).unwrap();
    }
    let DirectoryMsg::LadderUpdate(changes) =
        friends[0].wait("ladder update", |m| matches!(m, DirectoryMsg::LadderUpdate(_)))
    else {
        unreachable!()
    };
    drop((friends, foes, peers));
    let ladder = mm.ladder();
    drop(mm);

    let mm = matchmaker(Some(dir.clone()), by_hand());
    assert_eq!(mm.ladder(), ladder);
    let mut anyone = Player::new(&mm.local_addr().to_string(), "Anyone");
    let mut ask = |name: Option<&str>| {
        anyone.send(DirectoryMsg::MatchHistory { name: name.map(String::from), mode: None, limit: 10 });
        match anyone.wait("history", |m| matches!(m, DirectoryMsg::MatchHistoryRows { .. })) {
            DirectoryMsg::MatchHistoryRows { rows, .. } => rows,
            _ => unreachable!(),
        }
    };
    let rows = ask(Some("ann"));
    assert_eq!(rows.len(), 1);
    assert!(ask(Some("nobody")).is_empty());
    assert_eq!(ask(None), rows);
    let game = &rows[0];
    assert_eq!((game.id.as_str(), game.mode, game.winning_team), (found.room_id.as_str(), TeamSize::TwoVTwo, 1));
    assert!(game.duration_secs >= 2 && !game.map.is_empty() && game.ended_unix > 1_700_000_000);
    assert_eq!(game.players.len(), 4);
    for change in &changes {
        let player = game.player(&change.name).unwrap();
        assert_eq!((player.old_elo, player.new_elo), (change.old_elo, change.new_elo));
        assert_eq!(player.party, ["Ann", "Bob"].contains(&player.name.as_str()));
        assert_eq!(player.team == 1, player.new_elo > player.old_elo);
    }
    anyone.send(DirectoryMsg::LadderSearch { mode: TeamSize::TwoVTwo, name: "x".into(), limit: 10 });
    let DirectoryMsg::LadderSearchRows { rows, .. } =
        anyone.wait("search", |m| matches!(m, DirectoryMsg::LadderSearchRows { .. }))
    else {
        unreachable!()
    };
    assert_eq!(rows.iter().map(|r| r.position).collect::<Vec<_>>(), [1, 2]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A running automatch is listed for watching, and stays open until its spectators, who run
/// behind, have seen the end.
#[test]
fn a_spectator_finds_the_match_and_sees_it_to_the_end() {
    let session = SessionConfig { tick_hz: 100, spectator_delay_ticks: 150, grace_ms: 200, ..SessionConfig::default() };
    let mm = matchmaker(None, session);
    let addr = mm.local_addr().to_string();
    let mut players = [Player::new(&addr, "Ann"), Player::new(&addr, "Bob")];
    players[0].queue(TeamSize::OneVOne, "soviet");
    players[1].queue(TeamSize::OneVOne, "okw");
    let port = players[0].found().port;
    players[1].found();
    let row = |mm: &MatchmakerServer| mm.listings().into_iter().next();
    assert!(!row(&mm).unwrap().watchable(), "nothing to see yet");
    let mut peers = play(&addr, port, &["Ann", "Bob"]);
    let (_, list, _) = query_matches(&addr, WAIT).unwrap();
    let live = list[0].live.clone().expect("a running match");
    assert!(list[0].watchable() && list[0].kind == MatchKind::Automatch);
    assert_eq!(live.teams[0], [("Ann".to_string(), "soviet".to_string())]);
    assert_eq!(live.teams[1], [("Bob".to_string(), "west_german".to_string())]);
    assert_eq!((live.delay_secs, live.max_spectators), (1, 8));

    let mut eye = [peer(&session_addr_on(&addr, list[0].port), "Eye", true)];
    wait_net(&mut peers, "some play", |m| matches!(m, NetMsg::Tick(b) if b.tick >= 200));
    for p in &mut peers {
        p.send(NetMsg::ReportResult { winning_team: 0 }).unwrap();
    }
    wait_net(&mut peers, "the result", |m| matches!(m, NetMsg::MatchFinished { .. }));
    drop(peers);
    wait_net(&mut eye, "the end", |m| matches!(m, NetMsg::MatchFinished { winning_team: 0 }));
    let seen = eye[0].history().last().map(|b| b.tick);
    assert!(seen >= Some(200), "{seen:?}");
    assert_eq!(eye[0].lobby().unwrap().phase, SessionPhase::Finished);
    let start = Instant::now();
    while mm.live_automatches() > 0 {
        assert!(start.elapsed() < WAIT, "the session is given up once everybody has seen it");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Two friends ready for either side wait once on each, take the side that fills first with the
/// army they named for it, and are out of the queue for the other.
#[test]
fn two_friends_on_both_sides_take_the_match_that_pops_first() {
    let mm = matchmaker(None, by_hand());
    let addr = mm.local_addr().to_string();
    let mut friends = [Player::new(&addr, "Ann"), Player::new(&addr, "Bob")];
    let code = friends[0].create(TeamSize::TwoVTwo, "soviet");
    friends[1].join(&code, "aef");
    friends[1].party("welcome", |v| v.members.len() == 2);
    friends[1].send(DirectoryMsg::PartyBothSides { both_sides: true });
    assert!(friends[1].error().contains("leader"));
    friends[0].send(DirectoryMsg::PartyBothSides { both_sides: true });
    let view = friends[0].party("both sides", |v| v.both_sides);
    assert!(view.blocked.unwrap().contains("Axis army"));
    for (friend, army) in friends.iter().zip(["german", "okw"]) {
        friend.send(DirectoryMsg::PartyAltFaction { faction: Some(army.into()), pool: Vec::new() });
    }
    friends[1].send(DirectoryMsg::PartyReady { ready: true });
    let view = friends[0].party("ready party", |v| v.blocked.is_none());
    assert_eq!(view.members[1].alt_faction.as_deref(), Some("west_german"));
    friends[0].send(DirectoryMsg::PartySearch { vetoes: Vec::new(), extra_modes: Vec::new(), also_vs_ai: None });
    for friend in &mut friends {
        friend.party("search", |v| v.queued);
        let sides = |m: &DirectoryMsg| matches!(m, DirectoryMsg::Searching(s) if s.active_factions.len() == 2);
        friend.wait("search on both sides", sides);
    }
    assert_eq!(mm.queued(), 2, "each friend counts once");

    let mut foes = [Player::new(&addr, "S1"), Player::new(&addr, "S2")];
    for (foe, army) in foes.iter().zip(["soviet", "british"]) {
        foe.queue(TeamSize::TwoVTwo, army);
    }
    let found = friends[0].found();
    assert_eq!((found.team, friends[1].found().team, foes[0].found().team), (1, 1, 0));
    let own: Vec<&str> = found.roster[1].iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(own, ["Ann", "Bob"]);
    assert_eq!(mm.queued(), 0, "nobody waits for the Allied side any more");
}
