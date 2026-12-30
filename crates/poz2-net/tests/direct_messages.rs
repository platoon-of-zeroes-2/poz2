//! Direct messages between friends, through a real matchmaker on 127.0.0.1.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use poz2_net::{
    DIRECT_MESSAGE_BURST, DIRECT_MESSAGES_FILE, DIRECT_MESSAGES_KEPT, DIRECT_MESSAGES_PREVIEW, DirectConversation,
    DirectMessage, DirectMessageRefusal, DirectoryClient, DirectoryMsg, MAX_DIRECT_MESSAGE_CHARS, MatchmakerConfig,
    MatchmakerServer, PlayerIdentity,
};

use DirectMessageRefusal::{Empty, NotFriends, NotVerified, TooFast, TooLong, Unreachable};

const WAIT: Duration = Duration::from_secs(10);
/// Long enough for a message that must not come.
const QUIET: Duration = Duration::from_millis(300);

fn matchmaker(data_dir: Option<&Path>) -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        data_dir: data_dir.map(Path::to_path_buf),
        session_host: "127.0.0.1".into(),
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("poz2-net-direct-messages-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn new_key() -> PlayerIdentity {
    PlayerIdentity::generate().unwrap()
}

/// What a [`DirectoryMsg::DirectMessage`] says.
#[derive(Debug, Clone, PartialEq)]
struct News {
    friend: String,
    message: DirectMessage,
    unread: u32,
    tag: u64,
}

struct Player {
    client: DirectoryClient,
    name: String,
    pubkey: String,
    rest: Vec<DirectoryMsg>,
}

impl Player {
    /// Connected, but known by nothing.
    fn stranger(mm: &MatchmakerServer, name: &str, key: &PlayerIdentity) -> Self {
        let client = DirectoryClient::connect(&mm.local_addr().to_string(), WAIT).unwrap();
        Self { client, name: name.into(), pubkey: key.pubkey_hex(), rest: Vec::new() }
    }

    /// Connected and signed in with `key`, with the messages the server had for them.
    fn back(mm: &MatchmakerServer, name: &str, key: &PlayerIdentity) -> (Self, Vec<DirectConversation>) {
        let mut player = Self::stranger(mm, name, key);
        let nonce = player.wait("challenge", |m| match m {
            DirectoryMsg::AuthChallenge { nonce_hex } => Some(nonce_hex.clone()),
            _ => None,
        });
        player.client.answer_challenge(key, &nonce, name).unwrap();
        let ok = player.wait("answer", |m| if let DirectoryMsg::AuthResult { ok, .. } = m { Some(*ok) } else { None });
        assert!(ok);
        let missed = player.conversations();
        (player, missed)
    }

    fn new(mm: &MatchmakerServer, name: &str) -> Self {
        let (player, missed) = Self::back(mm, name, &new_key());
        assert_eq!(missed, [], "a new player has none, and is told so");
        player
    }

    fn wait<T>(&mut self, what: &str, pick: impl Fn(&DirectoryMsg) -> Option<T>) -> T {
        let found = self.client.wait_for(WAIT, &mut self.rest, |m| pick(m).is_some());
        found.as_ref().and_then(pick).unwrap_or_else(|| panic!("{}: no {what}, only {:?}", self.name, self.rest))
    }

    fn conversations(&mut self) -> Vec<DirectConversation> {
        self.wait("conversations", |m| match m {
            DirectoryMsg::DirectMessages { conversations } => Some(conversations.clone()),
            _ => None,
        })
    }

    fn write(&self, friend: &Player, text: &str, tag: u64) {
        self.client.send_direct_message(&friend.pubkey, text, tag).unwrap();
    }

    fn news(&mut self) -> News {
        self.wait("message", |m| match m {
            DirectoryMsg::DirectMessage { friend_name, message, unread, tag, .. } => {
                Some(News { friend: friend_name.clone(), message: message.clone(), unread: *unread, tag: *tag })
            }
            _ => None,
        })
    }

    /// `(reason, tag, words)` of the next refusal.
    fn refusal(&mut self) -> (DirectMessageRefusal, u64, String) {
        self.wait("refusal", |m| match m {
            DirectoryMsg::DirectMessageRefused { reason, tag, message, .. } => Some((*reason, *tag, message.clone())),
            _ => None,
        })
    }

    fn all_with(&mut self, friend: &Player) -> DirectConversation {
        self.client.query_direct_messages(Some(&friend.pubkey)).unwrap();
        let mut answer = self.conversations();
        assert_eq!(answer.len(), 1);
        answer.remove(0)
    }

    /// No message came, nor a refusal of the kind that would end a search.
    fn hears_nothing(&mut self) {
        let news = |m: &DirectoryMsg| matches!(m, DirectoryMsg::DirectMessage { .. } | DirectoryMsg::Error { .. });
        assert_eq!(self.client.wait_for(QUIET, &mut self.rest, news), None, "{}", self.name);
    }
}

fn befriend(a: &mut Player, b: &mut Player) {
    let listed = |m: &DirectoryMsg| if let DirectoryMsg::FriendsList { friends, .. } = m { Some(friends.len()) } else { None };
    a.client.send(DirectoryMsg::AddFriend { target_name: b.name.clone() }).unwrap();
    let before = a.wait("friends", listed);
    let answer = DirectoryMsg::RespondFriendRequest { requester_pubkey: a.pubkey.clone(), accept: true };
    b.client.send(answer).unwrap();
    assert_eq!(a.wait("friends", listed), before + 1);
    b.wait("friends", listed);
}

fn texts(conversation: &DirectConversation) -> Vec<&str> {
    conversation.messages.iter().map(|m| m.text.as_str()).collect()
}

#[test]
fn friends_who_are_here_get_messages_at_once() {
    let mm = matchmaker(None);
    let bob_key = new_key();
    let (mut ann, (mut bob, _)) = (Player::new(&mm, "Ann"), Player::back(&mm, "Bob", &bob_key));
    let mut cid = Player::new(&mm, "Cid");
    befriend(&mut ann, &mut bob);
    befriend(&mut cid, &mut bob);
    // The same player on a second machine.
    let (mut laptop, _) = Player::back(&mm, "Bob", &bob_key);

    ann.client.send_direct_message(&bob.pubkey.to_uppercase(), "  hold the\nbridge ", 7).unwrap();
    let sent = ann.news();
    assert_eq!((sent.friend.as_str(), sent.unread, sent.tag), ("Bob", 0, 7));
    assert!(sent.message.outgoing && sent.message.text == "hold the bridge" && sent.message.sent_unix > 1_700_000_000);
    let theirs = DirectMessage { outgoing: false, ..sent.message.clone() };
    for bob in [&mut bob, &mut laptop] {
        assert_eq!(bob.news(), News { friend: "Ann".into(), message: theirs.clone(), unread: 1, tag: 0 });
    }

    // Read on one machine is read on the other, and nobody else hears of it.
    let read = |m: &DirectoryMsg| match m {
        DirectoryMsg::DirectMessagesRead { friend_pubkey, up_to_id, unread } => {
            Some((friend_pubkey.clone(), *up_to_id, *unread))
        }
        _ => None,
    };
    bob.client.mark_direct_messages_read(&ann.pubkey, u64::MAX).unwrap();
    for bob in [&mut bob, &mut laptop] {
        assert_eq!(bob.wait("reading", read), (ann.pubkey.clone(), theirs.id, 0));
    }

    bob.write(&ann, "on my way", 3);
    assert_eq!((bob.news().tag, laptop.news().tag), (3, 0), "only the one that sent it knows the tag");
    let answer = ann.news();
    assert_eq!((answer.friend.as_str(), answer.message.text.as_str(), answer.unread), ("Bob", "on my way", 1));
    assert!(answer.message.id > sent.message.id);
    // Her next message may have crossed his on the way: only she can say what she has seen.
    ann.write(&bob, "hurry", 0);
    assert_eq!(ann.news().unread, 1);
    assert_eq!(bob.news().unread, 1);
    assert_eq!(ann.client.wait_for(QUIET, &mut ann.rest, |m| read(m).is_some()), None);
    cid.hears_nothing();

    // A question about one friend, and one about all: whoever wrote last comes first.
    let both = ann.all_with(&bob);
    assert_eq!((texts(&both), both.unread, both.complete), (vec!["hold the bridge", "on my way", "hurry"], 1, true));
    cid.write(&bob, "hello", 0);
    bob.news();
    bob.client.query_direct_messages(None).unwrap();
    let all = bob.conversations();
    assert_eq!(all.iter().map(|c| (c.friend_name.as_str(), c.unread)).collect::<Vec<_>>(), [("Cid", 1), ("Ann", 1)]);
}

#[test]
fn messages_wait_for_a_friend_who_is_away_even_over_a_restart() {
    let dir = temp_dir("restart");
    let mm = matchmaker(Some(&dir));
    let (ann_key, bob_key) = (new_key(), new_key());
    let (mut ann, mut bob) = (Player::back(&mm, "Ann", &ann_key).0, Player::back(&mm, "Bob", &bob_key).0);
    befriend(&mut ann, &mut bob);
    drop(bob.client);
    let bob = Player::stranger(&mm, "Bob", &bob_key);
    for (tag, text) in ["are you there?", "call me"].into_iter().enumerate() {
        ann.write(&bob, text, tag as u64);
        assert_eq!(ann.news().message.text, text, "it is taken although he is away");
    }

    let (mut bob, missed) = Player::back(&mm, "Bob", &bob_key);
    assert_eq!((missed.len(), missed[0].friend_name.as_str(), missed[0].unread), (1, "Ann", 2));
    assert_eq!((texts(&missed[0]), missed[0].complete), (vec!["are you there?", "call me"], true));
    assert_eq!(missed[0].friend_pubkey, ann.pubkey);
    bob.client.mark_direct_messages_read(&ann.pubkey, missed[0].messages[0].id).unwrap();
    bob.wait("reading", |m| matches!(m, DirectoryMsg::DirectMessagesRead { unread: 1, .. }).then_some(()));

    // Even a server that is killed has the messages by then.
    let start = Instant::now();
    while !std::fs::read_to_string(dir.join(DIRECT_MESSAGES_FILE)).is_ok_and(|text| text.contains("call me")) {
        assert!(start.elapsed() < WAIT, "not saved");
        std::thread::sleep(Duration::from_millis(20));
    }
    ann.write(&bob, "last words", 9);
    ann.news();
    drop((ann.client, bob.client));
    drop(mm);

    let mm = matchmaker(Some(&dir));
    let (mut bob, missed) = Player::back(&mm, "Bob", &bob_key);
    assert_eq!((texts(&missed[0]), missed[0].unread), (vec!["are you there?", "call me", "last words"], 2));
    let (ann, sent) = Player::back(&mm, "Annie", &ann_key);
    assert_eq!((sent[0].unread, sent[0].messages.iter().all(|m| m.outgoing)), (0, true));
    assert_eq!(bob.all_with(&ann).friend_name, "Annie", "by key, whatever the name");
    // New messages come after the old ones.
    ann.write(&bob, "back", 1);
    assert!(bob.news().message.id > missed[0].messages[2].id);
    drop((ann, bob, mm));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_friends_with_a_key_write_to_each_other() {
    let mm = matchmaker(None);
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    let mut eve = Player::stranger(&mm, "Eve", &new_key());
    eve.write(&ann, "hi", 1);
    let (reason, tag, words) = eve.refusal();
    assert_eq!((reason, tag), (NotVerified, 1));
    assert!(words.contains("needs a verified player"), "{words}");
    eve.client.query_direct_messages(None).unwrap();
    assert_eq!(eve.refusal().0, NotVerified);
    eve.client.mark_direct_messages_read(&ann.pubkey, 1).unwrap();
    assert_eq!(eve.refusal().0, NotVerified);

    let ask = |ann: &mut Player, bob: &Player, tag: u64| {
        ann.write(bob, "hi", tag);
        let (reason, about, words) = ann.refusal();
        assert_eq!((reason, about), (NotFriends, tag));
        assert!(words.contains("to your friends"), "{words}");
        ann.client.query_direct_messages(Some(&bob.pubkey)).unwrap();
        assert_eq!(ann.refusal().0, NotFriends);
        ann.client.mark_direct_messages_read(&bob.pubkey, 1).unwrap();
        assert_eq!(ann.refusal().0, NotFriends);
    };
    ask(&mut ann, &bob, 2);
    // A request that waits for an answer makes nobody a friend, on neither side.
    ann.client.send(DirectoryMsg::AddFriend { target_name: "Bob".into() }).unwrap();
    bob.wait("request", |m| matches!(m, DirectoryMsg::FriendRequestReceived(_)).then_some(()));
    ask(&mut ann, &bob, 3);
    ask(&mut bob, &ann, 4);
    for (key, why) in [(ann.pubkey.clone(), "yourself"), ("nonsense".into(), "not a player key")] {
        ann.client.send_direct_message(&key, "hi", 5).unwrap();
        let (reason, _, words) = ann.refusal();
        assert!(reason == NotFriends && words.contains(why), "{words}");
    }
    ann.hears_nothing();
    bob.hears_nothing();
}

#[test]
fn whoever_is_removed_can_write_no_more_and_the_messages_go() {
    let dir = temp_dir("removed");
    let mm = matchmaker(Some(&dir));
    let (mut ann, mut bob) = (Player::new(&mm, "Ann"), Player::new(&mm, "Bob"));
    befriend(&mut ann, &mut bob);
    bob.write(&ann, "secret", 0);
    ann.news();
    bob.news();
    ann.client.send(DirectoryMsg::RemoveFriend { pubkey_hex: bob.pubkey.clone() }).unwrap();
    let alone = |m: &DirectoryMsg| matches!(m, DirectoryMsg::FriendsList { friends, .. } if friends.is_empty()).then_some(());
    ann.wait("no friends", alone);
    bob.wait("no friends", alone);
    bob.write(&ann, "come back", 1);
    assert_eq!(bob.refusal().0, NotFriends);
    ann.write(&bob, "no", 1);
    assert_eq!(ann.refusal().0, NotFriends);
    ann.hears_nothing();
    ann.client.query_direct_messages(None).unwrap();
    assert_eq!(ann.conversations(), []);

    befriend(&mut ann, &mut bob);
    assert!(ann.all_with(&bob).messages.is_empty(), "friends again start afresh");
    drop((ann, bob, mm));
    assert!(!std::fs::read_to_string(dir.join(DIRECT_MESSAGES_FILE)).unwrap().contains("secret"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn empty_long_and_hasty_messages_are_refused() {
    let mm = matchmaker(None);
    let ann_key = new_key();
    let (mut ann, mut bob) = (Player::back(&mm, "Ann", &ann_key).0, Player::new(&mm, "Bob"));
    befriend(&mut ann, &mut bob);
    let full = "ü".repeat(MAX_DIRECT_MESSAGE_CHARS);
    // More refusals than a burst has messages: they do not count.
    for (tag, (text, reason)) in [
        ("", Empty),
        (" \n\t ", Empty),
        ("\u{0}\u{7}", Empty),
        ("\u{200b}\u{202e}", Empty),
        (&format!("{full}!"), TooLong),
        (&"x".repeat(50_000), TooLong),
    ]
    .into_iter()
    .enumerate()
    {
        ann.write(&bob, text, tag as u64);
        let (why, about, _) = ann.refusal();
        assert_eq!((why, about), (reason, tag as u64));
    }
    ann.write(&bob, &full, 0);
    assert_eq!(bob.news().message.text, full);

    // The limit is the player's, not the connection's.
    let (mut again, _) = Player::back(&mm, "Ann", &ann_key);
    for i in 1..DIRECT_MESSAGE_BURST {
        let from = if i % 2 == 0 { &ann } else { &again };
        from.write(&bob, &format!("{i}"), 0);
        assert_eq!(bob.news().message.text, format!("{i}"));
    }
    for hasty in [&mut ann, &mut again] {
        hasty.write(&bob, "too much", 42);
        let (reason, tag, words) = hasty.refusal();
        assert_eq!((reason, tag), (TooFast, 42));
        assert!(words.contains("too fast"), "{words}");
    }
    bob.hears_nothing();
    // Nobody else is held back.
    bob.write(&ann, "slow down", 0);
    assert_eq!(bob.news().message.text, "slow down");
}

#[test]
fn a_long_conversation_comes_in_part_and_whole_when_asked_for() {
    let dir = temp_dir("long");
    let mm = matchmaker(Some(&dir));
    let (ann_key, bob_key) = (new_key(), new_key());
    let (mut ann, mut bob) = (Player::back(&mm, "Ann", &ann_key).0, Player::back(&mm, "Bob", &bob_key).0);
    befriend(&mut ann, &mut bob);
    let mut players = [ann.pubkey.clone(), bob.pubkey.clone()];
    players.sort();
    let from = players.iter().position(|key| *key == ann.pubkey).unwrap();
    drop((ann, bob, mm));
    // Written by hand: a player would need minutes for so many.
    let say = |i: usize| serde_json::json!({ "id": i + 1, "from": from, "sent_unix": 5, "text": format!("{i}") });
    let many: Vec<_> = (0..DIRECT_MESSAGES_KEPT + 2).map(say).collect();
    let book = serde_json::json!({ "conversations": [{ "players": players, "messages": many }] });
    std::fs::write(dir.join(DIRECT_MESSAGES_FILE), book.to_string()).unwrap();

    let mm = matchmaker(Some(&dir));
    let (mut bob, missed) = Player::back(&mm, "Bob", &bob_key);
    assert_eq!((missed[0].messages.len(), missed[0].complete), (DIRECT_MESSAGES_PREVIEW, false));
    assert_eq!(missed[0].unread as usize, DIRECT_MESSAGES_KEPT, "those that are not listed count too");
    let last = format!("{}", DIRECT_MESSAGES_KEPT + 1);
    assert_eq!(missed[0].messages.last().unwrap().text, last);
    let all = bob.all_with(&Player::stranger(&mm, "Ann", &ann_key));
    assert_eq!((all.messages.len(), all.complete), (DIRECT_MESSAGES_KEPT, true));
    assert_eq!((all.messages[0].text.as_str(), all.messages.last().unwrap().text == last), ("2", true));
    drop((bob, mm));
    let _ = std::fs::remove_dir_all(dir);
}

/// Somebody who linked a new key cannot sign in with the old one, and so would never see a message.
#[test]
fn a_replaced_key_takes_no_messages() {
    let dir = temp_dir("replaced");
    let mm = matchmaker(Some(&dir));
    let ann_key = new_key();
    let (mut ann, mut bob) = (Player::back(&mm, "Ann", &ann_key).0, Player::new(&mm, "Bob"));
    befriend(&mut ann, &mut bob);
    let old = bob.pubkey.clone();
    drop((ann, bob, mm));
    let path = dir.join("identities.json");
    let mut book: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    book["players"][&old]["revoked"] = true.into();
    std::fs::write(&path, book.to_string()).unwrap();

    let mm = matchmaker(Some(&dir));
    let (mut ann, _) = Player::back(&mm, "Ann", &ann_key);
    ann.client.send_direct_message(&old, "hi", 1).unwrap();
    let (reason, _, words) = ann.refusal();
    assert!(reason == Unreachable && words.contains("new player key"), "{words}");
    drop((ann, mm));
    let _ = std::fs::remove_dir_all(dir);
}
