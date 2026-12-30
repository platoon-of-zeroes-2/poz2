//! What the matchmaker does for and to matched players, over TCP: dodges, who holds a name,
//! player cards, and matches against the AI.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    AutomatchConfig, AutomatchRequest, DirectoryClient, DirectoryMsg, GamePeer, GeoIp, IdentityStore, LadderKey,
    MatchmakerConfig, MatchmakerServer, NetMsg, PeerConfig, PeerEvent, PlayerCard, PlayerIdentity, QueueStatus,
    SessionConfig, TeamSize, session_addr_on,
};

const WAIT: Duration = Duration::from_secs(10);

fn config() -> MatchmakerConfig {
    MatchmakerConfig {
        session_host: "127.0.0.1".into(),
        session_template: SessionConfig { tick_hz: 0, spectator_delay_ticks: 0, ..SessionConfig::default() },
        ..MatchmakerConfig::default()
    }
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

    fn request(&self, mode: TeamSize, faction: &str) -> AutomatchRequest {
        AutomatchRequest {
            name: self.name.clone(),
            mode,
            faction: faction.into(),
            client_version: poz2_version::wire_version(),
            ..Default::default()
        }
    }

    fn queue(&self, mode: TeamSize, faction: &str) {
        self.send(DirectoryMsg::QueueAutomatch(self.request(mode, faction)));
    }

    fn queued(&mut self) -> QueueStatus {
        self.wait("place in the queue", |m| if let DirectoryMsg::Queued(s) = m { Some(s.clone()) } else { None })
    }

    /// Port and roster of the match found.
    fn found(&mut self) -> (u16, [Vec<String>; 2]) {
        self.wait("match", |m| match m {
            DirectoryMsg::MatchFound { port, roster, .. } => {
                Some((*port, roster.each_ref().map(|t| t.iter().map(|(name, _)| name.clone()).collect())))
            }
            _ => None,
        })
    }

    fn aborted(&mut self) -> (Vec<String>, bool) {
        self.wait("end of the match", |m| match m {
            DirectoryMsg::MatchAborted { dodgers, priority_requeue, .. } => Some((dodgers.clone(), *priority_requeue)),
            _ => None,
        })
    }

    fn error(&mut self) -> String {
        self.wait("refusal", |m| if let DirectoryMsg::Error { message } = m { Some(message.clone()) } else { None })
    }

    /// Answer the open challenge: `(ok, verified, message)`.
    fn sign_in(&mut self, identity: &PlayerIdentity) -> (bool, bool, String) {
        let nonce = self.wait("challenge", |m| match m {
            DirectoryMsg::AuthChallenge { nonce_hex } => Some(nonce_hex.clone()),
            _ => None,
        });
        self.client.answer_challenge(identity, &nonce, &self.name).unwrap();
        self.auth_result()
    }

    fn auth_result(&mut self) -> (bool, bool, String) {
        self.wait("answer to the proof", |m| match m {
            DirectoryMsg::AuthResult { ok, verified, message, .. } => Some((*ok, *verified, message.clone())),
            _ => None,
        })
    }

    fn card(&mut self, name: &str) -> Option<PlayerCard> {
        self.send(DirectoryMsg::GetPlayerCard { name: name.into(), mode: TeamSize::OneVOne, faction: None });
        self.wait("card", |m| if let DirectoryMsg::PlayerCard(card) = m { Some(card.clone()) } else { None })
    }

    fn play(&self, port: u16, pubkey_hex: Option<String>) -> GamePeer {
        let cfg = PeerConfig { name: self.name.clone(), pubkey_hex, ..PeerConfig::default() };
        GamePeer::connect(&session_addr_on(self.client.addr(), port), cfg).unwrap()
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn joined(peer: &mut GamePeer) {
    until("a seat", || {
        peer.poll();
        peer.player_id().is_some()
    });
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("poz2-matched-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn a_dodger_pays_with_elo_and_nobody_waits() {
    let dir = temp_dir("dodge");
    let mm = MatchmakerServer::bind("127.0.0.1:0", MatchmakerConfig { data_dir: Some(dir.clone()), ..config() }).unwrap();
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    ann.queue(TeamSize::OneVOne, "soviet");
    bob.queue(TeamSize::OneVOne, "okw");
    let (port, _) = ann.found();
    bob.found();
    let (mut anns, mut bobs) = (ann.play(port, None), bob.play(port, None));
    joined(&mut anns);
    joined(&mut bobs);
    let lobby = anns.lobby().unwrap();
    assert!(lobby.is_automatch && lobby.rules.is_team_pick());
    assert!(lobby.seats.iter().all(|s| s.card.as_ref().is_some_and(|c| c.name == s.name && !c.verified)));
    ann.rest.clear();
    drop(bobs);
    assert_eq!(ann.aborted(), (vec!["Bob".to_string()], true));
    assert_eq!(bob.aborted(), (vec!["Bob".to_string()], false));
    ann.queued();
    assert_eq!(mm.queued(), 1, "Ann searches again without doing anything");
    until("the end of Ann's connection", || {
        anns.poll().iter().any(|e| matches!(e, PeerEvent::Disconnected { .. }))
    });
    // It is on the disk, too.
    let ladder = poz2_net::LadderStore::load_in(&dir).unwrap();
    assert_eq!(ladder, mm.ladder());
    let elo = |name: &str, army: &str| ladder.elo(&LadderKey::new(name, army, TeamSize::OneVOne));
    assert_eq!((elo("Bob", "okw"), elo("Ann", "soviet")), (985.0, 1000.0));

    // Bob may search again at once, and somebody who waited longer than Ann comes after her.
    bob.queue(TeamSize::OneVOne, "okw");
    let (_, roster) = ann.found();
    assert_eq!(roster, [vec!["Ann".to_string()], vec!["Bob".to_string()]]);
    let _ = std::fs::remove_dir_all(dir);
}

/// The server's port is shut, or its room is gone: neither player is a dodger. They are told why
/// nothing came of it, and nobody is put back into a queue that would only do the same again.
#[test]
fn a_room_nobody_reaches_costs_no_elo() {
    let dir = temp_dir("unreached");
    let cfg = MatchmakerConfig { data_dir: Some(dir.clone()), join_timeout_ms: 1_000, ..config() };
    let mm = MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap();
    let mut players = ["Ann", "Bob"].map(|name| Player::new(&mm, name));
    let armies = ["soviet", "okw"];
    let mut ports = [0; 2];
    for (player, army) in players.iter().zip(armies) {
        player.queue(TeamSize::OneVOne, army);
    }
    for (player, port) in players.iter_mut().zip(&mut ports) {
        *port = player.found().0;
        let (reason, dodgers, requeue) = player.wait("end of the match", |m| match m {
            DirectoryMsg::MatchAborted { reason, dodgers, priority_requeue, .. } => {
                Some((reason.clone(), dodgers.clone(), *priority_requeue))
            }
            _ => None,
        });
        assert_eq!((dodgers, requeue), (Vec::new(), false));
        assert!(reason.contains("Nobody reached") && reason.contains("No Elo was lost"), "{reason}");
    }
    assert_eq!(mm.queued(), 0);
    let log = mm.poll_log();
    assert!(log.iter().any(|line| line.contains(&format!("nobody reached the room on port {}", ports[0]))), "{log:?}");
    let ladder = mm.ladder();
    for name in ["Ann", "Bob"] {
        assert!(!ladder.knows(name), "{name} has no row, so nothing was taken");
    }
    // Their next search comes before that of somebody who waits already.
    let mut early = Player::new(&mm, "Early");
    early.queue(TeamSize::TwoVTwo, "soviet");
    assert_eq!(early.queued().position, 1);
    players[0].rest.clear();
    players[0].queue(TeamSize::TwoVTwo, "soviet");
    assert_eq!(players[0].queued().position, 1);

    // One of them comes to the next one: the other could have, and pays.
    let mut pair = ["Cid", "Dan"].map(|name| Player::new(&mm, name));
    for (player, army) in pair.iter().zip(armies) {
        player.queue(TeamSize::OneVOne, army);
    }
    let port = pair.each_mut().map(|player| player.found().0)[0];
    let _cid = pair[0].play(port, None);
    assert_eq!(pair[1].aborted(), (vec!["Dan".to_string()], false));
    assert_eq!(mm.ladder().elo(&LadderKey::new("Dan", "okw", TeamSize::OneVOne)), 985.0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_match_found_says_whether_it_is_rated() {
    let mm = MatchmakerServer::bind("127.0.0.1:0", config()).unwrap();
    let rated = |player: &mut Player| {
        player.wait("match", |m| match m {
            DirectoryMsg::MatchFound { rated, room_id, .. } => Some((*rated, room_id.clone())),
            _ => None,
        })
    };
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    ann.queue(TeamSize::OneVOne, "soviet");
    bob.queue(TeamSize::OneVOne, "okw");
    let (found, room) = rated(&mut ann);
    assert!(found);
    assert_eq!(rated(&mut bob), (true, room));
    // A search for players that also takes the AI, and gets it.
    let mut cid = Player::new(&mm, "Cid");
    let search = poz2_net::AutomatchSearch { also_vs_ai: Some(4), ..cid.request(TeamSize::OneVOne, "aef").into() };
    cid.send(DirectoryMsg::SearchAutomatch(search));
    cid.queued();
    cid.send(DirectoryMsg::LaunchVsAi);
    assert!(!rated(&mut cid).0);
}

#[test]
fn a_party_goes_back_whole_and_a_broken_one_keeps_its_priority() {
    let cfg = MatchmakerConfig { join_timeout_ms: 2_500, ..config() };
    let mm = MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap();
    let mut players = ["Ann", "Bob", "Cid", "Dan"].map(|name| Player::new(&mm, name));
    let version = poz2_version::wire_version;
    players[0].send(DirectoryMsg::PartyCreate {
        name: "Ann".into(),
        mode: TeamSize::TwoVTwo,
        faction: "soviet".into(),
        client_version: version(),
        stats_hash: String::new(),
    });
    let party = |p: &mut Player| p.wait("party", |m| if let DirectoryMsg::PartyState(v) = m { Some(v.clone()) } else { None });
    let code = party(&mut players[0]).code;
    players[1].send(DirectoryMsg::PartyJoin {
        code,
        name: "Bob".into(),
        faction: "aef".into(),
        client_version: version(),
        stats_hash: String::new(),
    });
    players[1].send(DirectoryMsg::PartyReady { ready: true });
    until("Bob's ready", || party(&mut players[0]).blocked.is_none());
    players[0].send(DirectoryMsg::PartyQueue { vetoes: Vec::new() });
    players[2].queue(TeamSize::TwoVTwo, "okw");
    players[3].queue(TeamSize::TwoVTwo, "german");
    let port = players.each_mut().map(|p| p.found().0)[0];
    for p in &mut players {
        p.rest.clear();
    }
    // Dan never comes.
    let mut peers: Vec<GamePeer> = players[..3].iter().map(|p| p.play(port, None)).collect();
    peers.iter_mut().for_each(joined);
    let tags: Vec<Option<u8>> =
        peers[0].lobby().unwrap().seats.iter().map(|s| s.card.as_ref().unwrap().party_tag).collect();
    assert_eq!(tags, [Some(1), None, Some(1), None]);
    for p in &mut players[..3] {
        assert_eq!(p.aborted(), (vec!["Dan".to_string()], true));
        p.queued();
    }
    assert_eq!(mm.queued(), 3);
    let dans = LadderKey::new("Dan", "german", TeamSize::TwoVTwo);
    assert_eq!(mm.ladder().elo(&dans), 985.0);

    // Next time it is Ann who stays away. Bob cannot search on with half a party, but whenever
    // he does search, he comes first.
    players[3].queue(TeamSize::TwoVTwo, "german");
    let port = players.each_mut().map(|p| p.found().0)[0];
    let mut peers: Vec<GamePeer> = players[1..].iter().map(|p| p.play(port, None)).collect();
    peers.iter_mut().for_each(joined);
    players.iter_mut().for_each(|p| p.rest.clear());
    assert_eq!(players[1].aborted(), (vec!["Ann".to_string()], true));
    until("the others' search", || mm.queued() == 2);
    players[1].send(DirectoryMsg::PartyLeave);
    let first = Player::new(&mm, "Early");
    first.queue(TeamSize::ThreeVThree, "aef");
    until("Early's search", || mm.queued() == 3);
    players[1].rest.clear();
    players[1].queue(TeamSize::ThreeVThree, "aef");
    assert_eq!(players[1].queued().position, 1);
}

#[test]
fn a_name_belongs_to_whoever_proved_their_key() {
    let dir = temp_dir("names");
    let geoip = GeoIp::parse("198.51.100.0/24,SE\n");
    let cfg = MatchmakerConfig { data_dir: Some(dir.clone()), geoip: Some(geoip.into()), ..config() };
    let mm = MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap();
    let key = PlayerIdentity::generate().unwrap();
    let mut ann = Player::new(&mm, "Ann");
    assert_eq!(ann.card("Ann"), None);
    let (ok, verified, _) = ann.sign_in(&key);
    assert!(ok && verified);
    let card = ann.card("ANN").unwrap();
    assert!(card.verified && !card.steam_linked && card.country_code.is_none());

    // Neither an old client nor another key gets it, in no spelling.
    let mut thief = Player::new(&mm, "aNN");
    thief.queue(TeamSize::OneVOne, "soviet");
    assert!(thief.error().contains("claimed by a verified player"));
    thief.send(DirectoryMsg::PartyCreate {
        name: "Ann".into(),
        mode: TeamSize::TwoVTwo,
        faction: "soviet".into(),
        client_version: String::new(),
        stats_hash: String::new(),
    });
    assert!(thief.error().contains("claimed"));
    // Somebody else's key in the request proves nothing.
    let forged = AutomatchRequest { pubkey_hex: Some(key.pubkey_hex()), ..thief.request(TeamSize::OneVOne, "aef") };
    thief.send(DirectoryMsg::QueueAutomatch(forged));
    assert!(thief.error().contains("claimed"));
    let other = PlayerIdentity::generate().unwrap();
    let (ok, verified, why) = thief.sign_in(&other);
    assert!(!ok && verified && why.contains("claimed"), "{why}");
    // A challenge is good once, and only under the name that was signed.
    let nonce = thief.wait("challenge", |m| match m {
        DirectoryMsg::AuthChallenge { nonce_hex } => Some(nonce_hex.clone()),
        _ => None,
    });
    let proof = |display_name: &str| DirectoryMsg::AuthProof {
        pubkey_hex: other.pubkey_hex(),
        signature_hex: other.sign_challenge(&nonce, "Eve"),
        display_name: display_name.into(),
        client_version: String::new(),
    };
    thief.send(proof("Eva"));
    assert!(!thief.auth_result().0);
    thief.send(proof("Eve"));
    assert!(!thief.auth_result().0);
    // Each answer brought a new challenge, and only the last one is open.
    thief.wait("challenge", |m| matches!(m, DirectoryMsg::AuthChallenge { .. }).then_some(()));
    thief.name = "Eve".into();
    assert!(thief.sign_in(&other).0);

    // Both play. The seat is held for the key, and the card shows who is real.
    ann.queue(TeamSize::OneVOne, "soviet");
    thief.queue(TeamSize::OneVOne, "okw");
    let port = ann.found().0;
    let mut impostor = ann.play(port, None);
    until("the impostor's refusal", || {
        impostor.poll().iter().any(|e| matches!(e, PeerEvent::Net(NetMsg::Error { message }) if message.contains("verified")))
    });
    let mut anns = ann.play(port, Some(key.pubkey_hex()));
    joined(&mut anns);
    let lobby = anns.lobby().unwrap();
    assert!(lobby.seats.iter().all(|s| s.card.as_ref().unwrap().verified));
    let wire = serde_json::to_string(lobby).unwrap();
    assert!(!wire.contains(&key.pubkey_hex()) && !wire.contains("127.0.0.1"));

    // The website links Steam and brings a CoH2 rating: it counts at once.
    let path = dir.join("identities.json");
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let record = &mut json["players"][key.pubkey_hex()];
    record["steam_id"] = "1".into();
    record["coh2_imported_elo"] = 1500.0.into();
    record["coh2_imported_rank"] = 17.into();
    std::fs::write(&path, json.to_string()).unwrap();
    let card = ann.card("Ann").unwrap();
    assert!(card.steam_linked && card.global_elo == 1500.0 && card.coh2_imported_rank == Some(17));
    drop((ann, mm));
    assert_eq!(IdentityStore::load_in(&dir).unwrap().len(), 2);
    let _ = std::fs::remove_dir_all(dir);
}

/// Everybody starts as "Commander", so it is nobody's: it cannot be registered, and playing
/// under it without a claim goes on as before.
#[test]
fn the_default_name_cannot_be_registered() {
    let dir = temp_dir("default-name");
    let mm = MatchmakerServer::bind("127.0.0.1:0", MatchmakerConfig { data_dir: Some(dir.clone()), ..config() }).unwrap();
    let key = PlayerIdentity::generate().unwrap();
    for name in ["Commander", " cOMMANDER "] {
        let mut player = Player::new(&mm, name);
        let (ok, verified, why) = player.sign_in(&key);
        assert!(!ok && verified && why.contains("Pick a name of your own"), "{name}: {why}");
        assert_eq!(player.card("Commander"), None);
        player.queue(TeamSize::OneVOne, "soviet");
        player.queued();
    }
    assert!(IdentityStore::load_in(&dir).unwrap().is_empty());
    let mut player = Player::new(&mm, "Ann");
    assert!(player.sign_in(&key).0, "the key is as good as before");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn players_against_the_ai_start_without_opponents_and_risk_nothing() {
    let cfg = MatchmakerConfig {
        automatch: AutomatchConfig { vs_ai_fill_ms: 60_000, ..AutomatchConfig::default() },
        ..config()
    };
    let mm = MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap();
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    let ai = |p: &Player, mode| AutomatchRequest { vs_ai: true, ai_difficulty: 7, ..p.request(mode, "okw") };

    ann.send(DirectoryMsg::QueueAutomatch(ai(&ann, TeamSize::OneVOne)));
    let (port, roster) = ann.found();
    assert_eq!(roster, [vec!["Ann".to_string()], vec!["CPU 1".to_string()]]);
    let mut peer = ann.play(port, None);
    joined(&mut peer);
    let cpu = peer.lobby().unwrap().seats.iter().find(|s| s.name == "CPU 1").unwrap().clone();
    assert_eq!((cpu.team, cpu.ai_difficulty), (1, Some(7)));
    peer.send(NetMsg::SetReady { ready: true }).unwrap();
    let mut armies = Vec::new();
    until("the start", || {
        for event in peer.poll() {
            if let PeerEvent::Net(NetMsg::MatchStart { lobby }) = event {
                armies = lobby.seats.iter().map(|s| s.faction_code.clone()).collect();
            }
        }
        !armies.is_empty()
    });
    assert_eq!(armies[0], "west_german");
    assert_eq!(poz2_net::faction_is_allied(&armies[1]), Some(true));
    peer.send(NetMsg::ReportResult { winning_team: 0 }).unwrap();
    until("the result", || peer.poll().iter().any(|e| matches!(e, PeerEvent::Net(NetMsg::MatchFinished { .. }))));
    until("the log", || mm.poll_log().iter().any(|line| line.contains("against AI level 7")));

    // Two in the 2v2 queue. One of them leaves the room, and that is all right.
    ann.send(DirectoryMsg::QueueAutomatch(ai(&ann, TeamSize::TwoVTwo)));
    ann.queued();
    bob.send(DirectoryMsg::QueueAutomatch(ai(&bob, TeamSize::TwoVTwo)));
    let (port, roster) = bob.found();
    assert_eq!(roster[0], ["Ann", "Bob"]);
    assert_eq!(roster[1], ["CPU 1", "CPU 2"]);
    let mut peers = [ann.play(port, None), bob.play(port, None)];
    peers.iter_mut().for_each(joined);
    let [anns, bobs] = peers;
    drop(bobs);
    assert_eq!(ann.aborted(), (vec!["Bob".to_string()], true));
    until("Ann's new search", || mm.queued() == 1);
    drop(anns);
    // She has waited enough.
    ann.rest.clear();
    ann.send(DirectoryMsg::LaunchVsAi);
    assert_eq!(ann.found().1, [["Ann", "CPU 1"], ["CPU 2", "CPU 3"]].map(|t| t.map(String::from).to_vec()));
    bob.send(DirectoryMsg::LaunchVsAi);
    assert!(bob.error().contains("not searching"));
    assert!(mm.ladder().is_empty() && mm.history().is_empty(), "nothing of this is rated");
}
