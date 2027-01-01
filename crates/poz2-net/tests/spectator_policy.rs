//! Who may watch: the lobby host of a custom room decides, and any one player of an automatch can
//! keep it to themselves.

use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    AutomatchRequest, AutomatchSearch, DirectoryClient, DirectoryMsg, GamePeer, GameServer, MatchListing,
    MatchmakerConfig, MatchmakerServer, NetMsg, PeerConfig, PeerEvent, PrivateEloStore, SearchOptions, SessionConfig,
    SessionPhase, SpectatorPolicy, TeamSize, ranked_map_pool, session_addr_on,
};

const WAIT: Duration = Duration::from_secs(10);
const REFUSAL: &str = "Spectating is disabled for this match.";

fn session() -> SessionConfig {
    SessionConfig { team_size: TeamSize::OneVOne, tick_hz: 0, start_countdown_ms: 0, ..SessionConfig::default() }
}

fn matchmaker(session_template: SessionConfig) -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        session_host: "127.0.0.1".into(),
        session_template,
        automatch_countdown_ms: 0,
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
}

fn peer(addr: &str, name: &str, spectator: bool) -> GamePeer {
    GamePeer::connect(addr, PeerConfig { name: name.into(), spectator, ..PeerConfig::default() }).unwrap()
}

/// Poll `peer` until `done`, and return what came meanwhile.
fn until(peer: &mut GamePeer, what: &str, mut done: impl FnMut(&GamePeer, &[PeerEvent]) -> bool) -> Vec<PeerEvent> {
    let (start, mut seen) = (Instant::now(), Vec::new());
    loop {
        seen.extend(peer.poll());
        if done(peer, &seen) {
            return seen;
        }
        assert!(start.elapsed() < WAIT, "no {what}: {seen:?}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn turned_away(peer: &mut GamePeer) {
    let bye = |e: &PeerEvent| matches!(e, PeerEvent::Disconnected { reason } if reason == REFUSAL);
    until(peer, "refusal", |_, seen| seen.iter().any(bye));
}

fn started(peer: &mut GamePeer) {
    until(peer, "start", |p, _| p.lobby().is_some_and(|lobby| lobby.phase == SessionPhase::InMatch));
}

#[test]
fn the_lobby_host_decides_who_watches() {
    let mm = matchmaker(session());
    let server = GameServer::bind("127.0.0.1:0", session(), PrivateEloStore::in_memory()).unwrap();
    mm.set_custom_sessions(vec![server.watch()]);
    let addr = server.local_addr().to_string();
    let mut ann = peer(&addr, "Ann", false);
    until(&mut ann, "seat", |p, _| p.player_id().is_some());
    let mut bob = peer(&addr, "Bob", false);
    until(&mut bob, "seat", |p, _| p.player_id().is_some());
    let mut eye = peer(&addr, "Eye", true);
    until(&mut eye, "welcome", |p, _| p.lobby().is_some());
    let info = server.broadcast_info();
    assert_eq!((info.policy, info.delay_ticks), (SpectatorPolicy::Delayed2m, poz2_net::SPECTATOR_DELAY_TICKS));

    let refused = |e: &PeerEvent| matches!(e, PeerEvent::Net(NetMsg::Error { message }) if message.contains("lobby host"));
    bob.send(NetMsg::SetSpectatorPolicy(SpectatorPolicy::Live)).unwrap();
    until(&mut bob, "refusal", |_, seen| seen.iter().any(refused));

    ann.send(NetMsg::SetSpectatorPolicy(SpectatorPolicy::Live)).unwrap();
    for player in [&mut ann, &mut bob] {
        until(player, "news", |p, _| p.spectator_policy() == SpectatorPolicy::Live);
    }
    let at_once = |e: &PeerEvent| matches!(e, PeerEvent::Net(NetMsg::SpectatorFeed { delay_ticks: 0, .. }));
    until(&mut eye, "news", |_, seen| seen.iter().any(at_once));
    assert_eq!(server.broadcast_info().delay_ticks, 0);

    ann.send(NetMsg::SetSpectatorPolicy(SpectatorPolicy::Disabled)).unwrap();
    until(&mut bob, "news", |p, _| p.spectator_policy() == SpectatorPolicy::Disabled);
    turned_away(&mut eye);
    turned_away(&mut peer(&addr, "Late", true));
    ann.send(NetMsg::ForceStart).unwrap();
    started(&mut ann);
    turned_away(&mut peer(&addr, "Later", true));
    let info = server.broadcast_info();
    assert_eq!((info.running, info.open, info.max_spectators), (true, false, 0));
    let row: MatchListing = mm.listings().remove(0);
    assert!(row.live.is_none() && !row.watchable(), "not on the Watch Live list");

    // It is settled for this match, and stays for the next one until the host changes it.
    ann.send(NetMsg::SetSpectatorPolicy(SpectatorPolicy::Live)).unwrap();
    let locked = |e: &PeerEvent| matches!(e, PeerEvent::Net(NetMsg::Error { message }) if message.contains("locked"));
    until(&mut ann, "refusal", |_, seen| seen.iter().any(locked));
    assert_eq!(server.broadcast_info().policy, SpectatorPolicy::Disabled);
}

/// Live means live: the tick a spectator gets is the one the players get.
#[test]
fn a_live_match_is_watched_as_it_happens() {
    let cfg = SessionConfig { spectator_policy: SpectatorPolicy::Live, ..session() };
    let server = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let mut ann = peer(&addr, "Ann", false);
    until(&mut ann, "word of the policy", |p, _| p.spectator_policy() == SpectatorPolicy::Live);
    let mut bob = peer(&addr, "Bob", false);
    until(&mut bob, "seat", |p, _| p.player_id().is_some());
    let mut eye = peer(&addr, "Eye", true);
    until(&mut eye, "welcome", |p, _| p.lobby().is_some());
    ann.send(NetMsg::ForceStart).unwrap();
    for one in [&mut ann, &mut eye] {
        started(one);
    }
    server.seal_tick().unwrap();
    until(&mut eye, "first tick", |_, seen| seen.iter().any(|e| matches!(e, PeerEvent::Net(NetMsg::Tick(b)) if b.tick == 1)));
}

/// The match goes to another host, and is still nobody else's business.
#[test]
fn a_failover_host_keeps_spectators_out() {
    let cfg = SessionConfig { spectator_policy: SpectatorPolicy::Disabled, ..session() };
    let server = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let join = |name: &str| {
        let cfg = PeerConfig {
            name: name.into(),
            failover_listen: Some("127.0.0.1:0".into()),
            failover_template: session(),
            ..PeerConfig::default()
        };
        let mut peer = GamePeer::connect(&addr, cfg).unwrap();
        until(&mut peer, "seat", |p, _| p.player_id().is_some() && p.roster().len() == p.lobby().unwrap().occupied().count());
        peer
    };
    let mut ann = join("Ann");
    let mut bob = join("Bob");
    ann.send(NetMsg::ForceStart).unwrap();
    for player in [&mut ann, &mut bob] {
        started(player);
        assert_eq!(player.spectator_policy(), SpectatorPolicy::Disabled);
    }
    drop(server);
    until(&mut ann, "promotion", |_, seen| seen.iter().any(|e| matches!(e, PeerEvent::PromoteRequired { .. })));
    let addr = ann.promote_to_host(0, 1, vec![1, 2, 3]).unwrap();
    assert_eq!(ann.hosted().unwrap().broadcast_info().policy, SpectatorPolicy::Disabled);
    turned_away(&mut peer(&addr.to_string(), "Eye", true));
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

    fn search(&self, faction: &str, options: SearchOptions) {
        let request = AutomatchRequest {
            name: self.name.clone(),
            faction: faction.into(),
            client_version: poz2_version::wire_version(),
            ..Default::default()
        };
        self.client.send(DirectoryMsg::search_with(AutomatchSearch::from(request), options)).unwrap();
    }

    fn wait<T>(&mut self, what: &str, pick: impl Fn(&DirectoryMsg) -> Option<T>) -> T {
        let found = self.client.wait_for(WAIT, &mut self.rest, |m| pick(m).is_some());
        found.as_ref().and_then(pick).unwrap_or_else(|| panic!("{}: no {what}, only {:?}", self.name, self.rest))
    }

    /// Port and map.
    fn found(&mut self) -> (u16, String) {
        self.wait("match", |m| match m {
            DirectoryMsg::MatchFound { port, map, .. } => Some((*port, map.clone())),
            _ => None,
        })
    }
}

fn play(mm: &MatchmakerServer, port: u16, names: [&str; 2]) -> [GamePeer; 2] {
    let addr = session_addr_on(&mm.local_addr().to_string(), port);
    let mut peers = names.map(|name| peer(&addr, name, false));
    peers.iter_mut().for_each(started);
    peers
}

#[test]
fn one_player_keeps_an_automatch_off_the_list() {
    let mm = matchmaker(session());
    let private = SearchOptions { allow_spectators: false, ..Default::default() };
    for (theirs, watchable) in [(SearchOptions::default(), true), (private, false)] {
        let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
        ann.search("soviet", SearchOptions::default());
        bob.search("okw", theirs);
        let port = ann.found().0;
        assert_eq!(bob.found().0, port);
        let mut peers = play(&mm, port, ["Ann", "Bob"]);
        let row = mm.listings().into_iter().find(|row| row.port == port).unwrap();
        assert_eq!((row.live.is_some(), row.watchable()), (watchable, watchable));
        let mut eye = peer(&session_addr_on(&mm.local_addr().to_string(), port), "Eye", true);
        if watchable {
            assert_eq!(row.live.unwrap().delay_secs, 120);
            until(&mut eye, "welcome", |p, _| p.lobby().is_some());
        } else {
            turned_away(&mut eye);
        }
        // Here the matchmaker decides, not the players.
        peers[0].send(NetMsg::SetSpectatorPolicy(SpectatorPolicy::Live)).unwrap();
        let refused = |e: &PeerEvent| matches!(e, PeerEvent::Net(NetMsg::Error { message }) if message.contains("matchmaker"));
        until(&mut peers[0], "refusal", |_, seen| seen.iter().any(refused));
    }
}

/// The leader's word goes for the party, against the AI alone as well.
#[test]
fn a_party_searches_with_its_leaders_options() {
    let mm = matchmaker(session());
    let (mut ann, bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    let version = poz2_version::wire_version;
    let (name, faction) = ("Ann".to_string(), "soviet".to_string());
    ann.client
        .send(DirectoryMsg::PartyCreate { name, mode: TeamSize::TwoVTwo, faction, client_version: version(), stats_hash: String::new() })
        .unwrap();
    let code = ann.wait("party", |m| if let DirectoryMsg::PartyState(v) = m { Some(v.code.clone()) } else { None });
    let (name, faction) = ("Bob".to_string(), "aef".to_string());
    bob.client
        .send(DirectoryMsg::PartyJoin { code, name, faction, client_version: version(), stats_hash: String::new() })
        .unwrap();
    bob.client.send(DirectoryMsg::PartyReady { ready: true }).unwrap();
    ann.wait("ready party", |m| matches!(m, DirectoryMsg::PartyState(v) if v.blocked.is_none()).then_some(()));

    let search = |maps: &[String]| DirectoryMsg::PartySearchWith {
        vetoes: Vec::new(),
        extra_modes: Vec::new(),
        also_vs_ai: None,
        vs_ai: Some(5),
        options: SearchOptions { mode_vetoes: vec![(TeamSize::TwoVTwo, maps.to_vec())], allow_spectators: false, ..Default::default() },
    };
    let pool = ranked_map_pool(TeamSize::TwoVTwo);
    ann.client.send(search(&pool[..4])).unwrap();
    let why = ann.wait("refusal", |m| if let DirectoryMsg::Error { message } = m { Some(message.clone()) } else { None });
    assert!(why.contains("at most 3 map vetoes for 2v2"), "{why}");
    ann.client.send(search(&pool[..3])).unwrap();
    let (port, map) = ann.found();
    assert!(!pool[..3].contains(&map));
    let _peers = play(&mm, port, ["Ann", "Bob"]);
    assert!(mm.listings()[0].live.is_none());
    turned_away(&mut peer(&session_addr_on(&mm.local_addr().to_string(), port), "Eye", true));
}
