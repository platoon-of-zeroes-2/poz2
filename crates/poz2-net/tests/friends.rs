//! Friends, what they are doing, and party invitations, through a real matchmaker on 127.0.0.1.

use std::path::PathBuf;
use std::time::Duration;

use poz2_net::{
    AutomatchRequest, DirectoryClient, DirectoryMsg, FriendEntry, FriendRequestView, FriendStatus, GamePeer,
    GameServer, MatchmakerConfig, MatchmakerServer, NetMsg, PartyProfile, PartyView, PeerConfig, PlayerIdentity,
    PrivateEloStore, SessionConfig, TeamSize, session_addr_on,
};

use FriendStatus::{InMatch, InMenu, InQueue, Offline};

const WAIT: Duration = Duration::from_secs(10);
/// Long enough for a message that must not come.
const QUIET: Duration = Duration::from_millis(300);

fn matchmaker(data_dir: Option<PathBuf>) -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        data_dir,
        session_host: "127.0.0.1".into(),
        session_template: SessionConfig { tick_hz: 0, ..SessionConfig::default() },
        automatch_countdown_ms: 0,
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
    /// Connected, but known by nothing.
    fn stranger(mm: &MatchmakerServer, name: &str, key: PlayerIdentity) -> Self {
        let client = DirectoryClient::connect(&mm.local_addr().to_string(), WAIT).unwrap();
        Self { client, name: name.into(), key, rest: Vec::new() }
    }

    /// Connected and signed in with `key`.
    fn with_key(mm: &MatchmakerServer, name: &str, key: PlayerIdentity) -> Self {
        let mut player = Self::stranger(mm, name, key);
        let nonce = player.wait("challenge", |m| match m {
            DirectoryMsg::AuthChallenge { nonce_hex } => Some(nonce_hex.clone()),
            _ => None,
        });
        player.client.answer_challenge(&player.key, &nonce, name).unwrap();
        let verified = player.wait("answer", |m| match m {
            DirectoryMsg::AuthResult { ok, verified, .. } => Some(*ok && *verified),
            _ => None,
        });
        assert!(verified);
        player
    }

    fn new(mm: &MatchmakerServer, name: &str) -> Self {
        Self::with_key(mm, name, PlayerIdentity::generate().unwrap())
    }

    fn pubkey(&self) -> String {
        self.key.pubkey_hex()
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

    /// The next list of friends and open requests.
    fn list(&mut self) -> (Vec<FriendEntry>, Vec<FriendRequestView>) {
        self.wait("friends", |m| match m {
            DirectoryMsg::FriendsList { friends, incoming_requests } => Some((friends.clone(), incoming_requests.clone())),
            _ => None,
        })
    }

    fn query(&mut self) -> (Vec<FriendEntry>, Vec<FriendRequestView>) {
        self.send(DirectoryMsg::QueryFriends);
        self.list()
    }

    fn add(&self, name: &str) {
        self.send(DirectoryMsg::AddFriend { target_name: name.into() });
    }

    fn answer(&self, whom: &Player, accept: bool) {
        self.send(DirectoryMsg::RespondFriendRequest { requester_pubkey: whom.pubkey(), accept });
    }

    /// Wait until `friend` is reported to do this.
    fn sees(&mut self, friend: &str, doing: FriendStatus) {
        self.wait(&format!("{friend} {doing:?}"), |m| match m {
            DirectoryMsg::FriendPresence { name, status, .. } => (name == friend && *status == doing).then_some(()),
            _ => None,
        });
    }

    fn profile(&self, faction: &str) -> PartyProfile {
        PartyProfile {
            name: self.name.clone(),
            faction: faction.into(),
            client_version: poz2_version::wire_version(),
            ..Default::default()
        }
    }

    fn invite(&self, whom: &str, faction: &str) {
        self.send(DirectoryMsg::InviteToParty { target_pubkey: whom.into(), profile: self.profile(faction) });
    }

    /// `(code, from, members, places)` of the next invitation.
    fn invited(&mut self) -> (String, String, u8, u8) {
        self.wait("invitation", |m| match m {
            DirectoryMsg::PartyInviteReceived { party_code, from_name, member_count, max_members, .. } => {
                Some((party_code.clone(), from_name.clone(), *member_count, *max_members))
            }
            _ => None,
        })
    }

    fn respond(&self, code: &str, accept: bool, faction: &str) {
        let profile = self.profile(faction);
        self.send(DirectoryMsg::RespondPartyInvite { party_code: code.into(), accept, profile });
    }

    fn party(&mut self, members: usize) -> PartyView {
        self.wait("party", |m| match m {
            DirectoryMsg::PartyState(view) if view.members.len() == members => Some(view.clone()),
            _ => None,
        })
    }

    fn queue(&self, faction: &str) {
        self.send(DirectoryMsg::QueueAutomatch(AutomatchRequest {
            name: self.name.clone(),
            faction: faction.into(),
            client_version: poz2_version::wire_version(),
            ..Default::default()
        }));
    }

    fn found(&mut self) -> u16 {
        self.wait("match", |m| if let DirectoryMsg::MatchFound { port, .. } = m { Some(*port) } else { None })
    }

    fn nothing(&mut self, what: &str, is_it: impl Fn(&DirectoryMsg) -> bool) {
        assert_eq!(self.client.wait_for(QUIET, &mut self.rest, is_it), None, "{what}");
    }
}

fn befriend(a: &mut Player, b: &mut Player) {
    a.add(&b.name);
    a.list();
    b.answer(a, true);
    assert_eq!((a.list().0.len(), b.list().0.len()), (1, 1));
}

#[test]
fn a_request_reaches_its_player_and_makes_friends_of_both() {
    let mm = matchmaker(None);
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    ann.add(" bOB ");
    let request = bob.wait("request", |m| match m {
        DirectoryMsg::FriendRequestReceived(request) => Some(request.clone()),
        _ => None,
    });
    assert_eq!((request.from_pubkey_hex.as_str(), request.from_name.as_str()), (ann.pubkey().as_str(), "Ann"));
    assert!(request.created_unix > 1_700_000_000);
    assert_eq!(ann.list(), (Vec::new(), Vec::new()));
    // Asking again is not refused and bothers nobody.
    ann.add("Bob");
    ann.list();
    bob.nothing("a second request", |m| matches!(m, DirectoryMsg::FriendRequestReceived(_)));
    assert_eq!(bob.query(), (Vec::new(), vec![request]));

    bob.answer(&ann, true);
    let friend = |of: &Player| FriendEntry { pubkey_hex: of.pubkey(), name: of.name.clone(), verified: true, status: InMenu };
    assert_eq!(ann.list(), (vec![friend(&bob)], Vec::new()));
    assert_eq!(bob.list(), (vec![friend(&ann)], Vec::new()));

    bob.send(DirectoryMsg::RemoveFriend { pubkey_hex: ann.pubkey().to_uppercase() });
    assert!(bob.list().0.is_empty() && ann.list().0.is_empty(), "both are told");

    // Asking each other is an answer; a refusal is told to nobody else.
    ann.add("Bob");
    ann.list();
    bob.add("Ann");
    assert_eq!((ann.list().0.len(), bob.list().0.len()), (1, 1));
    let mut cid = Player::new(&mm, "Cid");
    cid.add("Ann");
    cid.list();
    ann.answer(&cid, false);
    assert!(ann.list().1.is_empty());
    cid.nothing("word of the refusal", |m| matches!(m, DirectoryMsg::FriendsList { .. }));
}

#[test]
fn friends_need_a_key_and_a_name() {
    let mm = matchmaker(None);
    let mut ann = Player::new(&mm, "Ann");
    let mut eve = Player::stranger(&mm, "Eve", PlayerIdentity::generate().unwrap());
    for msg in [
        DirectoryMsg::QueryFriends,
        DirectoryMsg::AddFriend { target_name: "Ann".into() },
        DirectoryMsg::RespondFriendRequest { requester_pubkey: ann.pubkey(), accept: true },
        DirectoryMsg::RemoveFriend { pubkey_hex: ann.pubkey() },
        DirectoryMsg::InviteToParty { target_pubkey: ann.pubkey(), profile: eve.profile("soviet") },
    ] {
        eve.send(msg.clone());
        assert!(eve.error().contains("needs a verified player"), "{msg:?}");
    }
    for (name, why) in [("Eve", "No verified player"), ("  ", "Type the name"), ("ann", "yourself")] {
        ann.add(name);
        assert!(ann.error().contains(why), "{name}");
    }
    ann.answer(&eve, true);
    assert!(ann.error().contains("no longer open"));
    ann.send(DirectoryMsg::RespondFriendRequest { requester_pubkey: "nonsense".into(), accept: true });
    assert!(ann.error().contains("not a player key"));
}

#[test]
fn friends_see_each_other_come_search_play_and_go() {
    let mm = matchmaker(None);
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    befriend(&mut ann, &mut bob);
    let foe = Player::new(&mm, "Foe");
    bob.queue("soviet");
    ann.sees("Bob", InQueue);
    assert_eq!(ann.query().0[0].status, InQueue);
    bob.send(DirectoryMsg::CancelAutomatch);
    ann.sees("Bob", InMenu);
    bob.queue("soviet");
    foe.queue("okw");
    let port = bob.found();
    ann.sees("Bob", InMatch);
    ann.nothing("news of somebody else", |m| matches!(m, DirectoryMsg::FriendPresence { name, .. } if name != "Bob"));

    // In the match he counts even when his game has hung up on the matchmaker, and once he has left
    // it for good he is gone.
    let key = PlayerIdentity::load_or_create(&temp_dir("spare")).unwrap();
    let addr = session_addr_on(bob.client.addr(), port);
    let join = |player: &Player| {
        let cfg = PeerConfig { name: player.name.clone(), pubkey_hex: Some(player.pubkey()), ..PeerConfig::default() };
        let mut peer = GamePeer::connect(&addr, cfg).unwrap();
        while peer.player_id().is_none() {
            peer.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        peer
    };
    let peers = (join(&bob), join(&foe));
    let old = std::mem::replace(&mut bob, Player::with_key(&mm, "Somebody", key));
    drop(old.client);
    std::thread::sleep(Duration::from_millis(1_200));
    assert_eq!(ann.query().0[0].status, InMatch);
    drop(peers);
    ann.sees("Bob", Offline);
    let back = Player::with_key(&mm, "Bob", old.key);
    ann.sees("Bob", InMenu);
    drop(back);
    ann.sees("Bob", Offline);
}

/// A custom room of the same server counts as a match too, for whoever is connected here as well.
#[test]
fn a_custom_match_counts_as_one() {
    let mm = matchmaker(None);
    let cfg = SessionConfig { team_size: TeamSize::OneVOne, tick_hz: 0, start_countdown_ms: 0, ..SessionConfig::default() };
    let session = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
    mm.set_custom_sessions(vec![session.watch()]);
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    befriend(&mut ann, &mut bob);
    let addr = session.local_addr().to_string();
    let mut peers = ["Bob", "Foe"].map(|name| {
        let mut peer = GamePeer::connect(&addr, PeerConfig { name: name.into(), ..PeerConfig::default() }).unwrap();
        while peer.player_id().is_none() {
            peer.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        peer
    });
    assert_eq!(ann.query().0[0].status, InMenu, "a lobby is no match yet");
    peers[0].send(NetMsg::ForceStart).unwrap();
    ann.sees("Bob", InMatch);
    drop(peers);
    ann.sees("Bob", InMenu);
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("poz2-net-friends-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn friends_and_requests_survive_a_restart_and_a_new_name() {
    let dir = temp_dir("restart");
    let mm = matchmaker(Some(dir.clone()));
    let (mut ann, mut bob, mut cid) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"), Player::new(&mm, "Cid"));
    befriend(&mut ann, &mut bob);
    let (ann_key, bob_key) = (ann.key, bob.key);
    drop(ann.client);
    cid.add("Ann");
    cid.list();
    drop((bob.client, cid));
    drop(mm);

    let mm = matchmaker(Some(dir.clone()));
    let mut ann = Player::with_key(&mm, "Ann", ann_key);
    let (friends, requests) = ann.query();
    assert_eq!((friends[0].name.as_str(), friends[0].status), ("Bob", Offline));
    assert_eq!((requests.len(), requests[0].from_name.as_str()), (1, "Cid"), "asked while she was away");
    let _robert = Player::with_key(&mm, "Robert", bob_key);
    ann.sees("Robert", InMenu);
    assert_eq!(ann.query().0[0].name, "Robert");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn one_click_invites_into_a_new_party() {
    let mm = matchmaker(None);
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    ann.queue("soviet");
    ann.wait("place", |m| matches!(m, DirectoryMsg::Queued(_)).then_some(()));
    ann.invite(&bob.pubkey(), "soviet");
    let own = ann.party(1);
    assert!(own.is_leader() && own.mode == TeamSize::TwoVTwo);
    assert_eq!(mm.queued(), 0, "she no longer searches alone");
    let (code, from, members, places) = bob.invited();
    assert_eq!((&code, from.as_str(), members, places), (&own.code, "Ann", 1, 4));

    // A refusal reaches the leader once, and the party goes on.
    bob.respond(&code, false, "aef");
    bob.respond(&code, false, "aef");
    let declined = |m: &DirectoryMsg| match m {
        DirectoryMsg::PartyInviteDeclined { from_name } => Some(from_name.clone()),
        _ => None,
    };
    assert_eq!(ann.wait("refusal", declined), "Bob");
    ann.nothing("a second refusal", |m| declined(m).is_some());

    ann.invite(&bob.pubkey(), "soviet");
    assert_eq!(bob.invited().0, code, "the same party");
    bob.respond(&code, true, "aef");
    assert_eq!((ann.party(2).members[1].name.as_str(), bob.party(2).you), ("Bob", 1));
    ann.invite(&bob.pubkey(), "soviet");
    assert!(ann.error().contains("in your party already"));

    // Members may ask others in, the code still works by hand, and four is all.
    let (mut cid, mut dee, eve) = (Player::new(&mm, "Cid"), Player::new(&mm, "Dee"), Player::new(&mm, "Eve"));
    bob.invite(&cid.pubkey(), "aef");
    let (code, from, members, _) = cid.invited();
    assert_eq!((from.as_str(), members), ("Bob", 2));
    // Without an army of their own, newcomers get one of the party's side.
    let bare = PartyProfile { client_version: poz2_version::wire_version(), ..Default::default() };
    cid.send(DirectoryMsg::RespondPartyInvite { party_code: code.clone(), accept: true, profile: bare });
    assert_eq!(cid.party(3).members[2].faction, "soviet");
    dee.send(DirectoryMsg::PartyJoin {
        code,
        name: "Dee".into(),
        faction: "soviet".into(),
        client_version: poz2_version::wire_version(),
        stats_hash: String::new(),
    });
    dee.party(4);
    ann.invite(&eve.pubkey(), "soviet");
    assert!(ann.error().contains("full (4/4)"));
}

#[test]
fn an_invitation_that_cannot_be_sent_opens_no_party() {
    let mm = matchmaker(None);
    let (mut ann, bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    let away = bob.pubkey();
    drop(bob);
    let nobody = PlayerIdentity::generate().unwrap().pubkey_hex();
    std::thread::sleep(QUIET);
    for (target, why) in [(away.as_str(), "Bob is offline"), (&nobody, "is offline"), (&ann.pubkey(), "yourself"), ("x", "not a player key")] {
        ann.invite(target, "soviet");
        let message = ann.error();
        assert!(message.contains(why), "{message}");
    }
    ann.nothing("a party", |m| matches!(m, DirectoryMsg::PartyState(_)));

    // A party in the queue takes nobody in, so it asks nobody either.
    let (mut bob, cid) = (Player::new(&mm, "Bobby"), Player::new(&mm, "Cid"));
    ann.invite(&bob.pubkey(), "soviet");
    let code = bob.invited().0;
    bob.respond(&code, true, "soviet");
    bob.party(2);
    bob.send(DirectoryMsg::PartyReady { ready: true });
    ann.wait("ready party", |m| matches!(m, DirectoryMsg::PartyState(v) if v.blocked.is_none()).then_some(()));
    ann.send(DirectoryMsg::PartyQueue { vetoes: Vec::new() });
    ann.wait("place", |m| matches!(m, DirectoryMsg::Queued(_)).then_some(()));
    ann.invite(&cid.pubkey(), "soviet");
    assert!(ann.error().contains("in the queue"));
}
