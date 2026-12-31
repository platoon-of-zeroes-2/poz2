//! Players who share a display name, through a real matchmaker on 127.0.0.1: each keeps their own
//! rating, friends and matches, and `Name#1234` says who is meant.

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    AutomatchRequest, DirectoryClient, DirectoryMsg, FriendEntry, GamePeer, LadderStanding, MatchRecord,
    MatchmakerConfig, MatchmakerServer, NetMsg, PeerConfig, PeerEvent, PlayerCard, PlayerIdentity, SessionConfig,
    TeamSize, format_tag, session_addr_on,
};

const WAIT: Duration = Duration::from_secs(10);
const DUEL: TeamSize = TeamSize::OneVOne;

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
    key: PlayerIdentity,
    rest: Vec<DirectoryMsg>,
}

impl Player {
    fn with_key(mm: &MatchmakerServer, name: &str, key: PlayerIdentity) -> Self {
        let client = DirectoryClient::connect(&mm.local_addr().to_string(), WAIT).unwrap();
        let mut player = Self { client, name: name.into(), key, rest: Vec::new() };
        let nonce = player.wait("challenge", |m| match m {
            DirectoryMsg::AuthChallenge { nonce_hex } => Some(nonce_hex.clone()),
            _ => None,
        });
        player.client.answer_challenge(&player.key, &nonce, name).unwrap();
        let (ok, message) = player.wait("answer", |m| match m {
            DirectoryMsg::AuthResult { ok, message, .. } => Some((*ok, message.clone())),
            _ => None,
        });
        assert!(ok, "{name}: {message}");
        player
    }

    fn new(mm: &MatchmakerServer, name: &str) -> Self {
        Self::with_key(mm, name, PlayerIdentity::generate().unwrap())
    }

    /// `Name#1234`.
    fn tag(&self) -> String {
        format_tag(&self.name, &self.key.pubkey_hex())
    }

    fn send(&self, msg: DirectoryMsg) {
        self.client.send(msg).unwrap();
    }

    fn wait<T>(&mut self, what: &str, pick: impl Fn(&DirectoryMsg) -> Option<T>) -> T {
        let found = self.client.wait_for(WAIT, &mut self.rest, |m| pick(m).is_some());
        found.as_ref().and_then(pick).unwrap_or_else(|| panic!("{}: no {what}, only {:?}", self.name, self.rest))
    }

    fn error(&mut self) -> String {
        self.wait("refusal", |m| if let DirectoryMsg::Error { message } = m { Some(message.clone()) } else { None })
    }

    fn queue(&self, faction: &str) {
        self.send(DirectoryMsg::QueueAutomatch(AutomatchRequest {
            name: self.name.clone(),
            mode: DUEL,
            faction: faction.into(),
            client_version: poz2_version::wire_version(),
            ..Default::default()
        }));
    }

    /// Port and names of the match found.
    fn found(&mut self) -> (u16, Vec<String>) {
        self.wait("match", |m| match m {
            DirectoryMsg::MatchFound { port, roster, .. } => {
                Some((*port, roster.iter().flatten().map(|(name, _)| name.clone()).collect()))
            }
            _ => None,
        })
    }

    fn play(&self, port: u16) -> GamePeer {
        let cfg = PeerConfig { name: self.name.clone(), pubkey_hex: Some(self.key.pubkey_hex()), ..PeerConfig::default() };
        let mut peer = GamePeer::connect(&session_addr_on(self.client.addr(), port), cfg).unwrap();
        until("a seat", || {
            peer.poll();
            peer.player_id().is_some()
        });
        peer
    }

    fn aborted(&mut self) -> (Vec<String>, String, bool) {
        self.wait("end of the match", |m| match m {
            DirectoryMsg::MatchAborted { dodgers, reason, priority_requeue, .. } => {
                Some((dodgers.clone(), reason.clone(), *priority_requeue))
            }
            _ => None,
        })
    }

    fn card(&mut self, name: &str) -> Option<PlayerCard> {
        self.send(DirectoryMsg::GetPlayerCard { name: name.into(), mode: DUEL, faction: None });
        self.wait("card", |m| if let DirectoryMsg::PlayerCard(card) = m { Some(card.clone()) } else { None })
    }

    fn standings(&mut self, name: &str) -> Vec<LadderStanding> {
        self.send(DirectoryMsg::Standings { name: name.into() });
        self.wait("standings", |m| match m {
            DirectoryMsg::StandingsRows { name: asked, rows } if asked == name => Some(rows.clone()),
            _ => None,
        })
    }

    fn board(&mut self) -> Vec<String> {
        self.send(DirectoryMsg::Leaderboard { mode: DUEL, faction: None, limit: 10 });
        names(&self.wait("board", |m| match m {
            DirectoryMsg::LeaderboardRows { rows, .. } => Some(rows.clone()),
            _ => None,
        }))
    }

    fn search(&mut self, text: &str) -> Vec<String> {
        self.send(DirectoryMsg::LadderSearch { mode: DUEL, name: text.into(), limit: 10 });
        names(&self.wait("rows", |m| match m {
            DirectoryMsg::LadderSearchRows { name, rows, .. } if name == text => Some(rows.clone()),
            _ => None,
        }))
    }

    fn history(&mut self, of: &str) -> Vec<MatchRecord> {
        self.send(DirectoryMsg::MatchHistory { name: Some(of.into()), mode: None, limit: 10 });
        self.wait("results", |m| match m {
            DirectoryMsg::MatchHistoryRows { name, rows, .. } if name.as_deref() == Some(of) => Some(rows.clone()),
            _ => None,
        })
    }

    fn add(&self, name: &str) {
        self.send(DirectoryMsg::AddFriend { target_name: name.into() });
    }

    fn friends(&mut self) -> Vec<FriendEntry> {
        self.wait("friends", |m| match m {
            DirectoryMsg::FriendsList { friends, .. } => Some(friends.clone()),
            _ => None,
        })
    }

    /// Who asks to be friends, as the player reads it, and their key.
    fn asked(&mut self) -> (String, String) {
        self.wait("request", |m| match m {
            DirectoryMsg::FriendRequestReceived(r) => Some((r.from_name.clone(), r.from_pubkey_hex.clone())),
            _ => None,
        })
    }

    fn accept(&self, whom: &Player) {
        self.send(DirectoryMsg::RespondFriendRequest { requester_pubkey: whom.key.pubkey_hex(), accept: true });
    }
}

fn names(rows: &[LadderStanding]) -> Vec<String> {
    rows.iter().map(|row| row.name.clone()).collect()
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("poz2-net-shared-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Both players play a match that team 0 wins.
fn finish(peers: &mut [GamePeer; 2]) {
    for peer in peers.iter_mut() {
        peer.send(NetMsg::SetReady { ready: true }).unwrap();
    }
    let mut started = [false; 2];
    until("the start", || {
        for (peer, started) in peers.iter_mut().zip(&mut started) {
            *started |= peer.poll().iter().any(|e| matches!(e, PeerEvent::Net(NetMsg::MatchStart { .. })));
        }
        started == [true; 2]
    });
    for peer in peers.iter_mut() {
        peer.send(NetMsg::ReportResult { winning_team: 0 }).unwrap();
    }
}

#[test]
fn two_of_one_name_play_each_other_and_keep_their_own_rating() {
    let dir = temp_dir("duel");
    let mm = matchmaker(Some(dir.clone()));
    let (mut one, mut two) = (Player::new(&mm, "Ann"), Player::new(&mm, "ann"));
    let mut bob = Player::new(&mm, "Bob");
    one.queue("soviet");
    two.queue("okw");
    // Both find themselves by their plain name, as every client does.
    let (port, seen) = one.found();
    assert_eq!(sorted(seen.clone()), sorted(vec!["Ann".into(), two.tag()]));
    assert_eq!(sorted(two.found().1), sorted(vec!["ann".into(), one.tag()]));
    let one_won = seen[0] == "Ann";
    let mut peers = [one.play(port), two.play(port)];
    let cards = peers[0].lobby().unwrap().seats.iter().map(|s| s.card.clone().unwrap().player_id).collect::<Vec<_>>();
    assert!(cards.contains(&Some(one.key.player_id())) && cards.contains(&Some(two.key.player_id())));
    finish(&mut peers);
    let update = |p: &mut Player| {
        p.wait("new rating", |m| match m {
            DirectoryMsg::LadderUpdate(changes) => {
                Some(changes.iter().map(|c| (c.name.clone(), c.new_elo > c.old_elo)).collect::<Vec<_>>())
            }
            _ => None,
        })
    };
    let (first, second) = (update(&mut one), update(&mut two));
    assert!(first.contains(&("Ann".into(), one_won)) && first.contains(&(two.tag(), !one_won)), "{first:?}");
    assert!(second.contains(&("ann".into(), !one_won)) && second.contains(&(one.tag(), one_won)), "{second:?}");

    // Everybody else reads both with a tag, and can ask about either with it.
    let both = sorted(vec![one.tag(), two.tag()]);
    assert_eq!(sorted(bob.board()), both);
    assert_eq!(sorted(bob.search("AN")), both);
    assert_eq!(sorted(names(&bob.standings("Ann"))), both);
    assert_eq!(bob.history("Ann").len(), 1);
    assert_eq!(sorted(one.board()), sorted(vec!["Ann".into(), two.tag()]));
    assert_eq!(names(&one.standings("Ann")), ["Ann"], "one's own name means oneself");
    for (player, won) in [(&one, one_won), (&two, !one_won)] {
        let tag = player.tag();
        let typed = format!(" {} ", tag.to_uppercase().replace('#', " # "));
        assert_eq!(bob.search(&typed), std::slice::from_ref(&tag), "{typed}");
        let rows = bob.standings(&typed);
        assert_eq!((rows.len(), &rows[0].name, rows[0].wins), (1, &tag, u32::from(won)));
        let players = bob.history(&tag).remove(0).players;
        assert_eq!(sorted(players.into_iter().map(|p| p.name).collect()), both);
        let card = bob.card(&tag).unwrap();
        assert_eq!((&card.name, card.wins, card.player_id), (&tag, u32::from(won), Some(player.key.player_id())));
        assert!(card.namesakes.is_empty());
    }
    let card = bob.card("ann").unwrap();
    assert_eq!(sorted([vec![card.name], card.namesakes].concat()), both, "the first, and who else it could be");
    assert_eq!(bob.card("Ann#12"), None);

    // Both ratings are still there after a restart.
    let ladder = mm.ladder();
    assert_eq!(ladder.len(), 2);
    drop((peers, bob, one.client, two.client, mm));
    let mm = matchmaker(Some(dir.clone()));
    for player in [&one.key, &two.key] {
        let key = player.pubkey_hex();
        let score = |ladder: &poz2_net::LadderStore| {
            let row = ladder.standings_of(poz2_net::Rated::new("Ann", Some(&key))).remove(0);
            (row.name, row.wins, row.losses, row.elo.round())
        };
        assert_eq!(score(&mm.ladder()), score(&ladder));
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_the_one_who_dodged_pays() {
    let mm = matchmaker(None);
    let (mut one, mut two) = (Player::new(&mm, "Ann"), Player::new(&mm, "Ann"));
    one.queue("soviet");
    two.queue("okw");
    let port = one.found().0;
    two.found();
    let (ones, twos) = (one.play(port), two.play(port));
    drop(twos);
    let (dodgers, reason, again) = one.aborted();
    assert_eq!((dodgers, again), (vec![two.tag()], true), "not herself");
    assert!(reason.starts_with(&format!("{} left", two.tag())), "{reason}");
    let (dodgers, reason, again) = two.aborted();
    assert_eq!((dodgers, again), (vec!["Ann".to_string()], false));
    assert!(reason.contains("It cost you 15 Elo"), "{reason}");
    until("the new search", || mm.queued() == 1);
    let ladder = mm.ladder();
    let elo = |of: &Player, army| {
        let key = of.key.pubkey_hex();
        ladder.elo(&poz2_net::LadderKey::of(poz2_net::Rated::new("Ann", Some(&key)), army, DUEL))
    };
    assert_eq!((elo(&one, "soviet"), elo(&two, "okw"), ladder.len()), (1000.0, 985.0, 1));
    drop(ones);
}

#[test]
fn a_friend_is_added_by_tag_when_the_name_is_shared() {
    let mm = matchmaker(None);
    let mut ann = Player::new(&mm, "Ann");
    let mut bob = Player::new(&mm, "Bob");
    // One Bob: the name will do, as it always has.
    ann.add(" bOB ");
    ann.friends();
    assert_eq!(bob.asked(), ("Ann".into(), ann.key.pubkey_hex()));
    bob.accept(&ann);
    assert_eq!(ann.friends()[0].name, "Bob");

    let mut other = Player::new(&mm, "BOB");
    let mut cid = Player::new(&mm, "Cid");
    cid.add("Bob");
    let why = cid.error();
    assert!(why.contains(&bob.tag()) && why.contains(&other.tag()), "{why}");
    // Older clients know by the word that this is not about their search for a match.
    assert!(why.contains("friend") && why.contains("2 players"), "{why}");
    let nobody = "Bob#".to_string() + if [bob.tag(), other.tag()].iter().any(|t| t.ends_with("0000")) { "0001" } else { "0000" };
    cid.add(&nobody);
    assert!(cid.error().contains("No verified player"));
    cid.add(&format!(" {} ", other.tag().to_lowercase()));
    cid.friends();
    assert_eq!(other.asked().1, cid.key.pubkey_hex());

    // Ann has one Bob and gets a request from the other. She can see that it is somebody else.
    other.add("Ann");
    other.friends();
    assert_eq!(ann.asked(), (other.tag(), other.key.pubkey_hex()));
    ann.accept(&other);
    let mut friends = Vec::new();
    until("both friends", || {
        friends = ann.friends();
        friends.len() == 2
    });
    assert_eq!(sorted(friends.into_iter().map(|f| f.name).collect()), sorted(vec![bob.tag(), other.tag()]));

    // One's own name means the other player who has it, and a tag may be one's own.
    bob.add("Bob");
    bob.friends();
    assert_eq!(other.asked().1, bob.key.pubkey_hex());
    bob.add(&bob.tag());
    assert!(bob.error().contains("yourself"));
}

/// A server's data folder as v0.98 left it.
#[test]
fn the_files_of_before_shared_names_go_on() {
    let dir = temp_dir("old-files");
    std::fs::create_dir_all(&dir).unwrap();
    let (ann, bob) = (PlayerIdentity::generate().unwrap(), PlayerIdentity::generate().unwrap());
    let (a, b) = (ann.pubkey_hex(), bob.pubkey_hex());
    let write = |file: &str, json: serde_json::Value| std::fs::write(dir.join(file), json.to_string()).unwrap();
    write("identities.json", serde_json::json!({ "players": {
        &a: { "pubkey_hex": a, "player_id": ann.player_id(), "display_name": "Ann" },
        &b: { "pubkey_hex": b, "player_id": bob.player_id(), "display_name": "Bob", "steam_id": "7", "steam_name": "bob" },
    }}));
    write("friends.json", serde_json::json!({ "players": { &a: { "friends": [b] }, &b: { "friends": [a] } } }));
    write("ladder.json", serde_json::json!({ "schema": "", "entries": { "ann|soviet|1v1": {
        "name": "Ann", "faction": "soviet", "mode": "OneVOne", "elo": 1234.0, "wins": 8, "losses": 1, "streak": 2,
    }}}));

    let mm = matchmaker(Some(dir.clone()));
    // Somebody else calls themself Ann, and is quicker.
    let mut new = Player::new(&mm, "Ann");
    assert!(names(&new.standings("Ann")).is_empty(), "the rating is not theirs");
    let mut ann = Player::with_key(&mm, "Ann", ann);
    assert_eq!(ann.standings("Ann")[0].wins, 8);
    assert_eq!(new.board(), [ann.tag()], "not to be mistaken for oneself");
    ann.send(DirectoryMsg::QueryFriends);
    let friends = ann.friends();
    assert_eq!((friends[0].name.as_str(), friends[0].pubkey_hex.as_str()), ("Bob", b.as_str()));
    let mut bob = Player::with_key(&mm, "Bob", bob);
    assert_eq!(bob.board(), ["Ann"], "one Ann alone is on the ladder");
    drop((new, ann, bob, mm));
    let book: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("identities.json")).unwrap()).unwrap();
    assert_eq!(book["players"].as_object().unwrap().len(), 3);
    assert_eq!(book["players"][&b]["steam_id"], "7");
    let _ = std::fs::remove_dir_all(dir);
}
