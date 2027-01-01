//! One player on several computers, through a real matchmaker on 127.0.0.1: computers added to a
//! Steam account by `poz2-web`, and a player key taken to another computer with a device code.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use poz2_net::device_pairing::{DEVICE_PAIRING_FEATURE, MAX_SEALED_BUNDLE_CHARS};
use poz2_net::{
    AutomatchRequest, DeviceBundle, DeviceCode, DeviceView, DevicePairingRefusal, DirectoryClient, DirectoryMsg, FriendStatus,
    GamePeer, LadderStore, MatchmakerConfig, MatchmakerServer, PeerConfig, PlayerIdentity, RatedPlayer, SealedBundle, SessionConfig, TeamSize,
    player_id_from_pubkey, session_addr_on,
};
use serde_json::{Value, json};

const WAIT: Duration = Duration::from_secs(10);
const QUIET: Duration = Duration::from_millis(300);
const STEAM: &str = "76561198000000001";

fn matchmaker(dir: &Path) -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        data_dir: Some(dir.to_path_buf()),
        session_host: "127.0.0.1".into(),
        session_template: SessionConfig { tick_hz: 0, spectator_delay_ticks: 0, ..SessionConfig::default() },
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("poz2-net-multi-device-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_key() -> PlayerIdentity {
    PlayerIdentity::generate().unwrap()
}

fn read(dir: &Path, file: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(file)).unwrap()).unwrap()
}

/// Write the book of players as `poz2-web` does, in one go.
fn write_book(dir: &Path, book: &Value) {
    let tmp = dir.join("identities.json.web.tmp");
    std::fs::write(&tmp, book.to_string()).unwrap();
    std::fs::rename(tmp, dir.join("identities.json")).unwrap();
}

/// What `poz2-web` does to the book when `laptop` signs in with the Steam account of `pc`.
fn add_device(dir: &Path, pc: &str, laptop: &str) {
    let mut book = read(dir, "identities.json");
    let device = |key: &str, label: &str| json!({ "pubkey_hex": key, "label": label, "added_unix": 9, "last_seen_unix": 0 });
    book["players"][pc]["linked_devices"] = json!([device(pc, "Windows PC"), device(laptop, "Linux PC")]);
    book["players"][laptop]["steam_id"] = STEAM.into();
    book["players"][laptop]["revoked"] = true.into();
    write_book(dir, &book);
}

fn remove_device(dir: &Path, pc: &str, gone: &str) {
    let mut book = read(dir, "identities.json");
    book["players"][pc]["linked_devices"].as_array_mut().unwrap().retain(|device| device["pubkey_hex"] != gone);
    write_book(dir, &book);
}

struct Player {
    client: DirectoryClient,
    name: String,
    rest: Vec<DirectoryMsg>,
}

/// An [`DirectoryMsg::AuthResult`].
#[derive(Debug, PartialEq)]
struct SignedIn {
    ok: bool,
    verified: bool,
    steam_linked: bool,
    player_id: String,
    message: String,
}

impl Player {
    fn stranger(mm: &MatchmakerServer, name: &str) -> Self {
        let client = DirectoryClient::connect(&mm.local_addr().to_string(), WAIT).unwrap();
        Self { client, name: name.into(), rest: Vec::new() }
    }

    fn prove(mm: &MatchmakerServer, name: &str, key: &PlayerIdentity) -> (Self, SignedIn) {
        let mut player = Self::stranger(mm, name);
        let nonce = player.wait("challenge", |m| match m {
            DirectoryMsg::AuthChallenge { nonce_hex } => Some(nonce_hex.clone()),
            _ => None,
        });
        player.client.answer_challenge(key, &nonce, name).unwrap();
        let answer = player.signed_in();
        (player, answer)
    }

    fn new(mm: &MatchmakerServer, name: &str, key: &PlayerIdentity) -> Self {
        let (player, answer) = Self::prove(mm, name, key);
        assert!(answer.ok && answer.verified, "{answer:?}");
        player
    }

    fn send(&self, msg: DirectoryMsg) {
        self.client.send(msg).unwrap();
    }

    fn wait<T>(&mut self, what: &str, pick: impl Fn(&DirectoryMsg) -> Option<T>) -> T {
        let found = self.client.wait_for(WAIT, &mut self.rest, |m| pick(m).is_some());
        found.as_ref().and_then(pick).unwrap_or_else(|| panic!("{}: no {what}, only {:?}", self.name, self.rest))
    }

    fn signed_in(&mut self) -> SignedIn {
        self.wait("answer to the proof", |m| match m.clone() {
            DirectoryMsg::AuthResult { ok, verified, steam_linked, player_id, message, .. } => {
                Some(SignedIn { ok, verified, steam_linked, player_id, message })
            }
            _ => None,
        })
    }

    fn account(&mut self) -> (String, Vec<DeviceView>) {
        self.wait("account", |m| match m.clone() {
            DirectoryMsg::Account { account_key, devices } => Some((account_key, devices)),
            _ => None,
        })
    }

    /// The names and the status of all friends, and who asks to be one.
    fn friends(&mut self) -> (Vec<(String, FriendStatus)>, Vec<String>) {
        self.rest.retain(|m| !matches!(m, DirectoryMsg::FriendsList { .. }));
        // Whatever list is on its way comes before the answer to this.
        self.send(DirectoryMsg::QueryFriends);
        self.send(DirectoryMsg::Ping { seq: 77 });
        self.wait("pong", |m| matches!(m, DirectoryMsg::Pong { seq: 77 }).then_some(()));
        let lists: Vec<DirectoryMsg> = self.rest.extract_if(.., |m| matches!(m, DirectoryMsg::FriendsList { .. })).collect();
        let Some(DirectoryMsg::FriendsList { friends, incoming_requests }) = lists.last().cloned() else {
            panic!("no list")
        };
        (
            friends.into_iter().map(|f| (f.name, f.status)).collect(),
            incoming_requests.into_iter().map(|r| r.from_name).collect(),
        )
    }

    fn befriend(&mut self, key: &PlayerIdentity, other: &mut Player) {
        self.send(DirectoryMsg::AddFriend { target_name: other.name.clone() });
        other.wait("request", |m| matches!(m, DirectoryMsg::FriendRequestReceived(_)).then_some(()));
        other.send(DirectoryMsg::RespondFriendRequest { requester_pubkey: key.pubkey_hex(), accept: true });
        let name = other.name.clone();
        self.wait("new friend", |m| match m {
            DirectoryMsg::FriendsList { friends, .. } => friends.iter().any(|f| f.name == name).then_some(()),
            _ => None,
        });
    }

    fn hears(&mut self, text: &str) -> u32 {
        self.wait(text, |m| match m {
            DirectoryMsg::DirectMessage { message, unread, .. } if message.text == text => Some(*unread),
            _ => None,
        })
    }

    /// Everything the server has of the messages with the player of this key.
    fn messages_with(&mut self, friend: &str) -> Vec<String> {
        self.rest.retain(|m| !matches!(m, DirectoryMsg::DirectMessages { .. }));
        self.client.query_direct_messages(Some(friend)).unwrap();
        self.wait("conversation", |m| match m {
            DirectoryMsg::DirectMessages { conversations } => match conversations.as_slice() {
                [one] if one.friend_pubkey == friend && one.complete => Some(one.messages.iter().map(|m| m.text.clone()).collect()),
                _ => None,
            },
            _ => None,
        })
    }

    fn queue(&self, faction: &str) {
        self.send(DirectoryMsg::QueueAutomatch(AutomatchRequest {
            name: self.name.clone(),
            mode: TeamSize::OneVOne,
            faction: faction.into(),
            client_version: poz2_version::wire_version(),
            ..Default::default()
        }));
        self.client.send(DirectoryMsg::Ping { seq: 1 }).unwrap();
    }

    fn refusal(&mut self) -> DevicePairingRefusal {
        self.wait("refusal", |m| if let DirectoryMsg::DevicePairingRefused { reason } = m { Some(*reason) } else { None })
    }

    fn redeem(&mut self, lookup_hex: &str) -> Result<String, DevicePairingRefusal> {
        self.send(DirectoryMsg::RedeemDevicePairing { lookup_hex: lookup_hex.into() });
        self.wait("bundle", |m| match m {
            DirectoryMsg::DevicePairingBundle { sealed_hex, .. } => Some(Ok(sealed_hex.clone())),
            DirectoryMsg::DevicePairingRefused { reason } => Some(Err(*reason)),
            _ => None,
        })
    }
}

/// A server with Ann on a PC (with Steam) and, as far as it knows, somebody else on a laptop. Both
/// have friends, messages and a place on the ladder of their own.
struct Town {
    dir: PathBuf,
    keys: [PlayerIdentity; 4],
}

impl Town {
    fn new(tag: &str) -> Self {
        let town = Self { dir: temp_dir(tag), keys: [(); 4].map(|()| new_key()) };
        let [pc, laptop, bob, cid] = &town.keys;
        let mm = matchmaker(&town.dir);
        let [mut ann, mut lap, mut b, mut c] =
            [("Ann", pc), ("Ann on the road", laptop), ("Bob", bob), ("Cid", cid)].map(|(name, key)| Player::new(&mm, name, key));
        ann.befriend(pc, &mut b);
        lap.befriend(laptop, &mut c);
        lap.befriend(laptop, &mut b);
        b.client.send_direct_message(&pc.pubkey_hex(), "to the PC", 0).unwrap();
        assert_eq!((ann.hears("to the PC"), b.hears("to the PC")), (1, 0));
        lap.client.send_direct_message(&bob.pubkey_hex(), "from the laptop", 0).unwrap();
        b.hears("from the laptop");
        c.client.send_direct_message(&laptop.pubkey_hex(), "only the laptop", 0).unwrap();
        lap.hears("only the laptop");
        drop((ann, lap, b, c, mm));
        let mut book = read(&town.dir, "identities.json");
        book["players"][pc.pubkey_hex()]["steam_id"] = STEAM.into();
        write_book(&town.dir, &book);
        // Each has a row of their own on the ladder.
        let mut ladder = LadderStore::load_in(&town.dir).unwrap();
        let player = |name: &str, faction: &str, key: Option<&PlayerIdentity>| RatedPlayer {
            name: name.into(),
            faction: faction.into(),
            pubkey_hex: key.map(PlayerIdentity::pubkey_hex),
            ..Default::default()
        };
        let foe = [player("Foe", "okw", None)];
        for (key, name, winners) in [(pc, "Ann", &[0, 0, 0, 1][..]), (laptop, "Ann on the road", &[0, 0])] {
            for winner in winners {
                ladder.apply_rated(TeamSize::OneVOne, [&[player(name, "soviet", Some(key))], &foe], *winner).unwrap();
            }
        }
        town
    }

    fn pubkeys(&self) -> [String; 4] {
        self.keys.each_ref().map(PlayerIdentity::pubkey_hex)
    }
}

impl Drop for Town {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Games won and lost under this key.
fn games(mm: &MatchmakerServer, key: &str) -> (u32, u32) {
    let rows = mm.ladder().standings_of(poz2_net::Rated::new("Ann", Some(key)));
    (rows.iter().map(|r| r.wins).sum(), rows.iter().map(|r| r.losses).sum())
}

/// Nothing is lost and nobody has to link again when the second computer is added, whether the
/// server runs at that moment or not.
#[test]
fn an_added_computer_is_the_same_player_with_everything_both_had() {
    for running in [true, false] {
        let town = Town::new(if running { "running" } else { "stopped" });
        let [pc, laptop, bob, cid] = &town.keys;
        let [pc_key, laptop_key, bob_key, cid_key] = town.pubkeys();
        let mut mm = matchmaker(&town.dir);
        assert_eq!((games(&mm, &pc_key), games(&mm, &laptop_key)), ((3, 1), (2, 0)), "two players so far");

        let (mut ann, mut road) = if running {
            let (ann, mut road) = (Player::new(&mm, "Ann", pc), Player::new(&mm, "Ann on the road", laptop));
            assert_eq!(road.account(), (laptop_key.clone(), Vec::new()));
            add_device(&town.dir, &pc_key, &laptop_key);
            let news = road.signed_in();
            assert!(news.ok && news.verified && news.steam_linked, "the open connection moves with it: {news:?}");
            assert_eq!(Some(news.player_id), player_id_from_pubkey(&pc_key));
            (ann, road)
        } else {
            drop(mm);
            add_device(&town.dir, &pc_key, &laptop_key);
            mm = matchmaker(&town.dir);
            let (road, hello) = Player::prove(&mm, "Ann", laptop);
            assert_eq!((hello.ok, Some(hello.player_id)), (true, player_id_from_pubkey(&pc_key)), "the PC's ID, and with it the tag");
            (Player::new(&mm, "Ann", pc), road)
        };
        // Each hears which of the two it is.
        for (player, own) in [(&mut ann, "Windows PC"), (&mut road, "Linux PC")] {
            loop {
                let (key, devices) = player.account();
                assert_eq!(key, pc_key);
                if devices.is_empty() {
                    continue;
                }
                let labels: Vec<&str> = devices.iter().map(|d| d.label.as_str()).collect();
                assert_eq!(labels, ["Windows PC", "Linux PC"]);
                assert_eq!(devices.iter().filter(|d| d.this_one).map(|d| d.label.as_str()).collect::<Vec<_>>(), [own]);
                break;
            }
        }

        assert_eq!((games(&mm, &pc_key), games(&mm, &laptop_key)), ((5, 1), (0, 0)), "one row with every game");
        let (mut b, c) = (Player::new(&mm, "Bob", bob), Player::new(&mm, "Cid", cid));
        for player in [&mut ann, &mut road] {
            let names: Vec<String> = player.friends().0.into_iter().map(|(name, _)| name).collect();
            assert_eq!(names, ["Bob", "Cid"]);
            assert_eq!(player.messages_with(&bob_key), ["to the PC", "from the laptop"]);
            assert_eq!(player.messages_with(&cid_key), ["only the laptop"]);
        }
        let of_bob = b.friends().0;
        assert_eq!(of_bob.len(), 1, "one friend, not two: {of_bob:?}");

        // A message reaches both, and an answer from either shows on the other. Somebody whose game
        // still knows the laptop by its own key gets through as well.
        b.client.send_direct_message(&pc_key, "hello both", 0).unwrap();
        c.client.send_direct_message(&laptop_key, "hello you", 0).unwrap();
        for player in [&mut ann, &mut road] {
            player.hears("hello both");
            player.hears("hello you");
        }
        road.client.send_direct_message(&bob_key, "hi", 0).unwrap();
        ann.hears("hi");

        // Friends see them here until the last one is gone.
        drop(ann);
        std::thread::sleep(Duration::from_millis(1_300));
        assert_eq!(b.friends().0[0].1, FriendStatus::InMenu);
        drop(road);
        b.wait("farewell", |m| match m {
            DirectoryMsg::FriendPresence { pubkey_hex, status: FriendStatus::Offline, .. } => (*pubkey_hex == pc_key).then_some(()),
            _ => None,
        });

        // And everything is still there after a restart.
        drop((b, c, mm));
        let mm = matchmaker(&town.dir);
        let mut ann = Player::new(&mm, "Ann", laptop);
        assert_eq!(ann.messages_with(&bob_key).len(), 4);
        assert_eq!((ann.friends().0.len(), games(&mm, &pc_key)), (2, (5, 1)));
        let text = ["friends.json", "direct_messages.json"].map(|f| std::fs::read_to_string(town.dir.join(f)).unwrap());
        assert!(text.iter().all(|text| !text.contains(&laptop_key) && text.contains(&pc_key)));
    }
}

/// The server died after it had moved the friends and before it had moved the messages.
#[test]
fn messages_survive_a_crash_half_way_through_the_move() {
    let town = Town::new("crash");
    let [pc, ..] = &town.keys;
    let [pc_key, laptop_key, bob_key, cid_key] = town.pubkeys();
    let messages = std::fs::read(town.dir.join("direct_messages.json")).unwrap();
    add_device(&town.dir, &pc_key, &laptop_key);
    drop(matchmaker(&town.dir));
    std::fs::write(town.dir.join("direct_messages.json"), messages).unwrap();
    let mm = matchmaker(&town.dir);
    let mut ann = Player::new(&mm, "Ann", pc);
    assert_eq!(ann.messages_with(&bob_key), ["to the PC", "from the laptop"]);
    assert_eq!(ann.messages_with(&cid_key), ["only the laptop"]);
}

#[test]
fn a_removed_computer_is_out_at_once_and_the_rest_stay() {
    let town = Town::new("removed");
    let [pc, laptop, ..] = &town.keys;
    let [pc_key, laptop_key, bob_key, _] = town.pubkeys();
    add_device(&town.dir, &pc_key, &laptop_key);
    let mm = matchmaker(&town.dir);
    let (mut ann, mut road) = (Player::new(&mm, "Ann", pc), Player::new(&mm, "Ann", laptop));
    road.queue("soviet");
    road.wait("place in the queue", |m| matches!(m, DirectoryMsg::Queued(_)).then_some(()));

    remove_device(&town.dir, &pc_key, &laptop_key);
    let news = road.signed_in();
    assert!(!news.ok && !news.verified && news.message.contains("removed from its account"), "{news:?}");
    assert_eq!(mm.queued(), 0, "nor does it search for Ann any more");
    road.client.query_direct_messages(Some(&bob_key)).unwrap();
    road.wait("refusal", |m| matches!(m, DirectoryMsg::DirectMessageRefused { .. }).then_some(()));
    let (_, again) = Player::prove(&mm, "Ann", laptop);
    assert!(!again.ok && !again.verified);
    assert_eq!(ann.messages_with(&bob_key).len(), 2, "the other one notices nothing");

    // Removing the first one instead leaves the player who they are.
    add_device(&town.dir, &pc_key, &laptop_key);
    remove_device(&town.dir, &pc_key, &pc_key);
    assert!(!ann.signed_in().verified);
    let (mut road, hello) = Player::prove(&mm, "Ann", laptop);
    assert_eq!((hello.ok, Some(hello.player_id)), (true, player_id_from_pubkey(&pc_key)));
    assert_eq!((road.messages_with(&bob_key).len(), games(&mm, &pc_key)), (2, (5, 1)));
}

/// A game sends the key of its own computer with its Hello, and v0.99.3 knows no other.
#[test]
fn either_computer_searches_for_the_player_and_gets_their_seat() {
    let town = Town::new("seat");
    let [pc, laptop, bob, _] = &town.keys;
    let [pc_key, laptop_key, ..] = town.pubkeys();
    add_device(&town.dir, &pc_key, &laptop_key);
    let mm = matchmaker(&town.dir);
    let (mut ann, mut road) = (Player::new(&mm, "Ann", pc), Player::new(&mm, "Ann", laptop));
    ann.queue("soviet");
    ann.wait("place in the queue", |m| matches!(m, DirectoryMsg::Queued(_)).then_some(()));
    road.queue("okw");
    road.wait("place in the queue", |m| matches!(m, DirectoryMsg::Queued(_)).then_some(()));
    let why = ann.wait("news that its search is over", |m| if let DirectoryMsg::Error { message } = m { Some(message.clone()) } else { None });
    assert!(why.contains("another of your computers"), "{why}");
    std::thread::sleep(QUIET);
    assert_eq!((mm.queued(), mm.live_automatches()), (1, 0), "nobody is matched with themselves");
    let b = Player::new(&mm, "Bob", bob);
    b.queue("soviet");
    let port = road.wait("match", |m| if let DirectoryMsg::MatchFound { port, .. } = m { Some(*port) } else { None });

    let join = |key: String| {
        let cfg = PeerConfig { name: "Ann".into(), pubkey_hex: Some(key), ..PeerConfig::default() };
        let mut peer = GamePeer::connect(&session_addr_on(road.client.addr(), port), cfg).unwrap();
        let start = std::time::Instant::now();
        while peer.player_id().is_none() && peer.is_connected() && start.elapsed() < WAIT {
            peer.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        peer
    };
    assert!(join(new_key().pubkey_hex()).player_id().is_none(), "somebody else of that name");
    assert!(join(laptop_key).player_id().is_some());
}

fn bundle(key: &PlayerIdentity) -> DeviceBundle {
    // There is no copying a player key, on purpose: take it from its file.
    let dir = temp_dir(&format!("copy-{}", key.player_id()));
    key.install_in(&dir).unwrap();
    let identity = PlayerIdentity::load_or_create(&dir).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    DeviceBundle { identity: Arc::new(identity), display_name: "Ann".into(), settings: json!({ "loadouts": [1, 2] }) }
}

fn offer(from: &mut Player, sealed: &SealedBundle) {
    let SealedBundle { lookup_hex, sealed_hex } = sealed.clone();
    from.send(DirectoryMsg::OfferDevicePairing { lookup_hex: lookup_hex.clone(), sealed_hex });
    let secs = from.wait("offer", |m| match m {
        DirectoryMsg::DevicePairingOffered { lookup_hex: of, expires_in_secs } => (*of == lookup_hex).then_some(*expires_in_secs),
        _ => None,
    });
    assert_eq!(secs, 300);
}

/// No Steam account anywhere: the whole way from one computer to the other.
#[test]
fn a_device_code_makes_the_new_computer_the_same_player() {
    let dir = temp_dir("code");
    let mm = matchmaker(&dir);
    let (key, bob_key) = (new_key(), new_key());
    let (mut ann, mut bob) = (Player::new(&mm, "Ann", &key), Player::new(&mm, "Bob", &bob_key));
    ann.befriend(&key, &mut bob);
    let (code, sealed) = bundle(&key).seal().unwrap();
    offer(&mut ann, &sealed);

    // The new computer has played already, and has no name worth registering.
    let home = temp_dir("code-home");
    let old = PlayerIdentity::load_or_create(&home).unwrap();
    let mut new = Player::stranger(&mm, "Commander");
    new.wait("features", |m| match m {
        DirectoryMsg::Features { features } => features.iter().any(|f| f == DEVICE_PAIRING_FEATURE).then_some(()),
        _ => None,
    });
    let keys = DeviceCode::parse(&code.shown().to_lowercase()).unwrap().keys().unwrap();
    let got = keys.open(&new.redeem(keys.lookup_hex()).unwrap()).unwrap();
    ann.wait("news that it was fetched", |m| matches!(m, DirectoryMsg::DevicePairingTaken { .. }).then_some(()));
    assert_eq!(got.settings, json!({ "loadouts": [1, 2] }));
    let backup = got.identity.install_in(&home).unwrap().unwrap();
    assert_eq!(PlayerIdentity::load(&backup).unwrap().unwrap().pubkey_hex(), old.pubkey_hex());
    assert_eq!(new.redeem(keys.lookup_hex()), Err(DevicePairingRefusal::NotFound), "a code works once");
    drop(new);

    let installed = PlayerIdentity::load_or_create(&home).unwrap();
    let (mut laptop, hello) = Player::prove(&mm, &got.display_name, &installed);
    assert_eq!((hello.ok, hello.player_id), (true, key.player_id()));
    assert_eq!(laptop.friends().0.len(), 1);
    // Both are here at once.
    bob.client.send_direct_message(&key.pubkey_hex(), "both?", 0).unwrap();
    ann.hears("both?");
    laptop.hears("both?");
    for dir in [dir, home] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Everything the server was sent, wrote to its disk or logged.
#[test]
fn the_server_never_has_the_key_or_the_code() {
    let dir = temp_dir("blind");
    let mm = matchmaker(&dir);
    let key = new_key();
    let mut ann = Player::new(&mm, "Ann", &key);
    let home = temp_dir("blind-home");
    key.install_in(&home).unwrap();
    let secret = std::fs::read_to_string(home.join("player_identity.key")).unwrap().trim().to_string();
    let (code, sealed) = bundle(&key).seal().unwrap();
    offer(&mut ann, &sealed);
    let fetched = Player::stranger(&mm, "New").redeem(&sealed.lookup_hex).unwrap();
    assert_eq!(fetched, sealed.sealed_hex);

    let in_hex = |text: &str| text.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    let sent = format!("{} {}", sealed.lookup_hex, sealed.sealed_hex);
    let log = mm.poll_log().join("\n");
    drop((ann, mm));
    let files: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|f| std::fs::read_to_string(f.unwrap().path()).unwrap()).collect();
    let bare = code.shown().replace('-', "");
    for hidden in [secret.clone(), in_hex(&secret), code.shown(), bare.clone(), in_hex(&bare), in_hex(&code.shown())] {
        for (what, seen) in [("sent", &sent), ("logged", &log), ("kept", &files.join("\n"))] {
            assert!(!seen.to_lowercase().contains(&hidden.to_lowercase()), "the server was {what} a secret");
        }
    }
    for kept in [&sealed.lookup_hex, &sealed.sealed_hex] {
        assert!(!log.contains(kept) && !files.iter().any(|file| file.contains(kept)), "nor is what it was sent written down");
    }
    for dir in [dir, home] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn the_server_takes_few_codes_and_fewer_guesses() {
    let dir = temp_dir("limits");
    let mm = matchmaker(&dir);
    let key = new_key();
    let token = |n: u8| format!("{n:02x}").repeat(32);
    let sealed = |n: u8| SealedBundle { lookup_hex: token(n), sealed_hex: "ab".repeat(64) };
    let send = |player: &Player, SealedBundle { lookup_hex, sealed_hex }| {
        player.send(DirectoryMsg::OfferDevicePairing { lookup_hex, sealed_hex });
    };

    let mut nobody = Player::stranger(&mm, "Commander");
    send(&nobody, sealed(1));
    assert_eq!(nobody.refusal(), DevicePairingRefusal::NotVerified);
    let mut ann = Player::new(&mm, "Ann", &key);
    send(&ann, SealedBundle { sealed_hex: "ab".repeat(MAX_SEALED_BUNDLE_CHARS / 2 + 1), ..sealed(1) });
    assert_eq!(ann.refusal(), DevicePairingRefusal::Malformed);
    offer(&mut ann, &sealed(2));
    offer(&mut ann, &sealed(3));
    ann.send(DirectoryMsg::WithdrawDevicePairing);
    offer(&mut ann, &sealed(4));

    let answers: Vec<_> = [token(2), token(3), token(9), token(9), "x".into(), token(4)].iter().map(|t| nobody.redeem(t)).collect();
    use DevicePairingRefusal::{NotFound, TooMany};
    assert_eq!(answers, [Err(NotFound), Err(NotFound), Err(NotFound), Err(NotFound), Err(NotFound), Err(TooMany)]);
    assert!(Player::stranger(&mm, "New").redeem(&token(4)).is_ok(), "it was not burnt by the guessing");
    assert!(!nobody.rest.iter().any(|msg| matches!(msg, DirectoryMsg::Error { .. })));
    assert!(nobody.client.is_connected(), "the connection is good for everything else");
    let _ = std::fs::remove_dir_all(dir);
}
