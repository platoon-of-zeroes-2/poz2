//! Who is friends with whom: the server's book of friendships and open requests.
//!
//! Friends are kept by player key ([`crate::PlayerIdentity`]), not by name, so a friend who
//! changes their name stays one and nobody can slip into a list under somebody else's name. Only
//! a connection that proved its key gets this far; the matchmaker sees to that, finds the key
//! behind a name and tells friends what each other is doing ([`FriendStatus`]).
//!
//! The book is `friends.json` in the server's data folder ([`FriendStore`]). It holds keys and
//! times only. A friendship is written down on both sides, a request with the player it is for.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::ladder::write_atomic;

/// The book of friends inside the server's data folder.
pub const FRIENDS_FILE: &str = "friends.json";
pub const FRIENDS_SCHEMA: &str = "poz2.friends.v1";

/// Most friends one player has, and most requests they have open with others.
pub const MAX_FRIENDS: usize = 200;
/// Most requests that wait for one player's answer.
pub const MAX_FRIEND_REQUESTS: usize = 50;

/// What a friend is doing. Of two connections with one key the higher counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum FriendStatus {
    #[default]
    Offline,
    /// Connected to the matchmaker, and neither of the below.
    InMenu,
    /// Searching for an automatch.
    InQueue,
    /// In a match of this server, or in the room before one.
    InMatch,
}

/// One friend in [`crate::DirectoryMsg::FriendsList`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendEntry {
    pub pubkey_hex: String,
    /// The name they hold now.
    pub name: String,
    /// `false` when their key was replaced by a newer one, so they cannot come back under it.
    pub verified: bool,
    pub status: FriendStatus,
}

/// Somebody who asks to be friends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendRequestView {
    pub from_pubkey_hex: String,
    pub from_name: String,
    /// When they asked, in seconds since 1970.
    pub created_unix: u64,
}

/// An open request in the book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FriendRequest {
    pub from: String,
    pub created_unix: u64,
}

/// What came of [`FriendStore::request`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestOutcome {
    /// A new request waits for the other player.
    Asked,
    /// The same request is waiting already, or the two are friends. Nothing changed.
    Unchanged,
    /// The other player had asked first: they are friends now.
    Accepted,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
struct FriendRecord {
    #[serde(default)]
    friends: BTreeSet<String>,
    /// Requests this player has not answered, the oldest first.
    #[serde(default)]
    incoming: Vec<FriendRequest>,
}

impl FriendRecord {
    fn is_empty(&self) -> bool {
        self.friends.is_empty() && self.incoming.is_empty()
    }

    fn asked_by(&self, key: &str) -> bool {
        self.incoming.iter().any(|request| request.from == key)
    }

    fn befriend(&mut self, key: &str) {
        self.incoming.retain(|request| request.from != key);
        self.friends.insert(key.to_string());
    }
}

#[derive(Serialize, Deserialize)]
struct FriendFile {
    #[serde(default)]
    schema: String,
    #[serde(default)]
    players: BTreeMap<String, FriendRecord>,
}

/// Every friendship on one server, optionally backed by `friends.json`. Keys are written as
/// [`crate::identity::normalize_pubkey`] does; callers pass them that way.
///
/// Where a method returns two results, the outer error is trouble with the file (the book stays as
/// it was) and the inner one is what to tell the player.
#[derive(Debug, Clone, Default)]
pub struct FriendStore {
    path: Option<PathBuf>,
    players: BTreeMap<String, FriendRecord>,
}

impl FriendStore {
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// `<dir>/friends.json` (a missing file is an empty book).
    pub fn load_in(dir: &Path) -> anyhow::Result<Self> {
        let path = dir.join(FRIENDS_FILE);
        let players = match fs::read(&path) {
            Ok(bytes) => {
                let file: FriendFile =
                    serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))?;
                if !file.schema.is_empty() && file.schema != FRIENDS_SCHEMA {
                    bail!("{} has the schema {}, not {FRIENDS_SCHEMA}", path.display(), file.schema);
                }
                file.players
            }
            Err(err) if err.kind() == ErrorKind::NotFound => BTreeMap::new(),
            Err(err) => return Err(err).with_context(|| format!("read {}", path.display())),
        };
        Ok(Self { path: Some(path), players })
    }

    /// The keys of `key`'s friends.
    pub fn friends_of(&self, key: &str) -> impl Iterator<Item = &str> {
        self.players.get(key).into_iter().flat_map(|record| record.friends.iter().map(String::as_str))
    }

    /// The requests `key` has not answered, the oldest first.
    pub fn requests_to(&self, key: &str) -> &[FriendRequest] {
        self.players.get(key).map_or(&[], |record| &record.incoming)
    }

    pub fn are_friends(&self, a: &str, b: &str) -> bool {
        self.players.get(a).is_some_and(|record| record.friends.contains(b))
    }

    /// `from` asks `to` to be friends.
    pub fn request(&mut self, from: &str, to: &str, now_unix: u64) -> anyhow::Result<Result<RequestOutcome, String>> {
        if from == to {
            return Ok(Err("You cannot add yourself as a friend.".into()));
        }
        if self.are_friends(from, to) || self.players.get(to).is_some_and(|record| record.asked_by(from)) {
            return Ok(Ok(RequestOutcome::Unchanged));
        }
        if self.players.get(from).is_some_and(|record| record.asked_by(to)) {
            return Ok(self.accept(from, to)?.map(|()| RequestOutcome::Accepted));
        }
        if self.friends_of(from).count() >= MAX_FRIENDS {
            return Ok(Err(format!("Your friends list is full ({MAX_FRIENDS}). Remove somebody first.")));
        }
        if self.players.values().filter(|record| record.asked_by(from)).count() >= MAX_FRIENDS {
            return Ok(Err("Too many of your friend requests are still open. Wait for some answers first.".into()));
        }
        if self.requests_to(to).len() >= MAX_FRIEND_REQUESTS {
            return Ok(Err("This player has too many open friend requests. Try again later.".into()));
        }
        self.change([from, to], |[_, to]| {
            to.incoming.push(FriendRequest { from: from.to_string(), created_unix: now_unix });
        })?;
        Ok(Ok(RequestOutcome::Asked))
    }

    /// `key` answers the request of `requester`.
    pub fn respond(&mut self, key: &str, requester: &str, accept: bool) -> anyhow::Result<Result<(), String>> {
        if !self.players.get(key).is_some_and(|record| record.asked_by(requester)) {
            // Answered twice, or the other one was faster.
            let settled = accept && self.are_friends(key, requester);
            return Ok(if settled { Ok(()) } else { Err("That friend request is no longer open.".into()) });
        }
        if accept {
            return self.accept(key, requester);
        }
        self.change([key, requester], |[key, _]| key.incoming.retain(|request| request.from != requester))?;
        Ok(Ok(()))
    }

    /// End a friendship on both sides. `false` when there was none.
    pub fn remove(&mut self, key: &str, friend: &str) -> anyhow::Result<bool> {
        if !self.are_friends(key, friend) {
            return Ok(false);
        }
        self.change([key, friend], |[a, b]| {
            a.friends.remove(friend);
            b.friends.remove(key);
        })?;
        Ok(true)
    }

    fn accept(&mut self, key: &str, requester: &str) -> anyhow::Result<Result<(), String>> {
        if self.friends_of(key).count() >= MAX_FRIENDS {
            return Ok(Err(format!("Your friends list is full ({MAX_FRIENDS}). Remove somebody first.")));
        }
        if self.friends_of(requester).count() >= MAX_FRIENDS {
            return Ok(Err("This player's friends list is full.".into()));
        }
        self.change([key, requester], |[a, b]| {
            a.befriend(requester);
            b.befriend(key);
        })?;
        Ok(Ok(()))
    }

    /// Every player in `moved` (old key to new) goes by another key now: what is kept under the old
    /// one joins what is under the new. Nothing is lost, also when a list gets longer than
    /// [`MAX_FRIENDS`] by it. Returns the players whose lists changed.
    pub fn merge(&mut self, moved: &BTreeMap<String, String>) -> anyhow::Result<BTreeSet<String>> {
        let is_old = |key: &String| moved.contains_key(key);
        let touched = |record: &FriendRecord| {
            record.friends.iter().any(is_old) || record.incoming.iter().any(|request| is_old(&request.from))
        };
        let now = |key: &str| moved.get(key).map_or(key, String::as_str).to_string();
        let changed: BTreeSet<String> =
            self.players.iter().filter(|(key, record)| is_old(key) || touched(record)).map(|(key, _)| now(key)).collect();
        if changed.is_empty() {
            return Ok(changed);
        }
        let mut players: BTreeMap<String, FriendRecord> = BTreeMap::new();
        for (key, record) in &self.players {
            let merged = players.entry(now(key)).or_default();
            merged.friends.extend(record.friends.iter().map(|friend| now(friend)));
            for request in &record.incoming {
                let from = now(&request.from);
                match merged.incoming.iter_mut().find(|known| known.from == from) {
                    Some(known) => known.created_unix = known.created_unix.min(request.created_unix),
                    None => merged.incoming.push(FriendRequest { from, ..request.clone() }),
                }
            }
        }
        for (key, record) in &mut players {
            // Two computers of one player may have been friends.
            record.friends.remove(key);
            let friends = &record.friends;
            record.incoming.retain(|request| request.from != *key && !friends.contains(&request.from));
            record.incoming.sort_by_key(|request| request.created_unix);
        }
        players.retain(|_, record| !record.is_empty());
        let before = std::mem::replace(&mut self.players, players);
        if let Err(err) = self.save() {
            self.players = before;
            return Err(err);
        }
        Ok(changed)
    }

    /// Change the records of two different players and save. Without a save there is no change.
    fn change(&mut self, keys: [&str; 2], edit: impl FnOnce([&mut FriendRecord; 2])) -> anyhow::Result<()> {
        let before = keys.map(|key| self.players.get(key).cloned().unwrap_or_default());
        let [mut a, mut b] = before.clone();
        edit([&mut a, &mut b]);
        self.put(keys, [a, b]);
        let saved = self.save();
        if saved.is_err() {
            self.put(keys, before);
        }
        saved
    }

    fn put(&mut self, keys: [&str; 2], records: [FriendRecord; 2]) {
        for (key, record) in keys.into_iter().zip(records) {
            if record.is_empty() {
                self.players.remove(key);
            } else {
                self.players.insert(key.to_string(), record);
            }
        }
    }

    fn save(&self) -> anyhow::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let file = FriendFile { schema: FRIENDS_SCHEMA.into(), players: self.players.clone() };
        write_atomic(path, &serde_json::to_vec_pretty(&file)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-friends-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn friends(book: &FriendStore, key: &str) -> Vec<String> {
        book.friends_of(key).map(str::to_string).collect()
    }

    #[test]
    fn a_request_is_asked_once_and_makes_friends_of_both() {
        let mut book = FriendStore::in_memory();
        assert_eq!(book.request("ann", "bob", 5).unwrap(), Ok(RequestOutcome::Asked));
        assert_eq!(book.request("ann", "bob", 9).unwrap(), Ok(RequestOutcome::Unchanged));
        assert_eq!(book.requests_to("bob"), [FriendRequest { from: "ann".into(), created_unix: 5 }]);
        assert!(friends(&book, "ann").is_empty() && book.requests_to("ann").is_empty());
        assert!(book.request("ann", "ann", 5).unwrap().is_err());
        assert!(book.respond("ann", "bob", true).unwrap().is_err(), "nobody accepts their own request");

        book.respond("bob", "ann", true).unwrap().unwrap();
        assert_eq!((friends(&book, "ann"), friends(&book, "bob")), (vec!["bob".into()], vec!["ann".into()]));
        assert!(book.requests_to("bob").is_empty());
        assert_eq!(book.respond("bob", "ann", true).unwrap(), Ok(()), "a second click does no harm");
        assert_eq!(book.request("bob", "ann", 9).unwrap(), Ok(RequestOutcome::Unchanged));

        assert!(book.remove("ann", "bob").unwrap() && !book.remove("bob", "ann").unwrap());
        assert!(book.players.is_empty(), "nothing is left of either");
    }

    #[test]
    fn asking_each_other_is_an_answer_and_a_refusal_leaves_nothing() {
        let mut book = FriendStore::in_memory();
        book.request("ann", "bob", 1).unwrap().unwrap();
        assert_eq!(book.request("bob", "ann", 2).unwrap(), Ok(RequestOutcome::Accepted));
        assert!(book.are_friends("ann", "bob") && book.are_friends("bob", "ann"));
        assert!(book.requests_to("ann").is_empty() && book.requests_to("bob").is_empty());

        book.request("cid", "bob", 3).unwrap().unwrap();
        book.respond("bob", "cid", false).unwrap().unwrap();
        assert!(!book.are_friends("bob", "cid") && book.requests_to("bob").is_empty());
        assert!(book.respond("bob", "cid", true).unwrap().is_err(), "it is no longer open");
    }

    #[test]
    fn two_keys_of_one_player_have_one_list() {
        let dir = temp_dir("merge");
        let mut book = FriendStore::load_in(&dir).unwrap();
        for (a, b) in [("pc", "bob"), ("laptop", "cid"), ("laptop", "bob"), ("pc", "laptop"), ("bob", "cid")] {
            book.request(a, b, 1).unwrap().unwrap();
            book.respond(b, a, true).unwrap().unwrap();
        }
        // Asked both, asked one whose other half is a friend, and asked by the laptop.
        for (from, to, at) in [("dan", "pc", 9), ("dan", "laptop", 4), ("eve", "laptop", 6), ("laptop", "fay", 7), ("pc", "fay", 8)] {
            book.request(from, to, at).unwrap().unwrap();
        }
        let moved = BTreeMap::from([("laptop".to_string(), "pc".to_string()), ("unused".into(), "pc".into())]);
        let changed = book.merge(&moved).unwrap();
        assert_eq!(changed.into_iter().collect::<Vec<_>>(), ["bob", "cid", "fay", "pc"]);
        assert_eq!(friends(&book, "pc"), ["bob", "cid"]);
        for friend in ["bob", "cid"] {
            assert!(book.are_friends(friend, "pc") && !book.are_friends(friend, "laptop"));
        }
        let asked = |key: &str| book.requests_to(key).iter().map(|r| (r.from.clone(), r.created_unix)).collect::<Vec<_>>();
        assert_eq!(asked("pc"), [("dan".to_string(), 4), ("eve".into(), 6)]);
        assert_eq!(asked("fay"), [("pc".to_string(), 7)]);
        assert!(!book.players.contains_key("laptop"));

        let written = fs::read_to_string(dir.join(FRIENDS_FILE)).unwrap();
        assert!(!written.contains("laptop") && book.merge(&moved).unwrap().is_empty(), "once is enough");
        assert_eq!(FriendStore::load_in(&dir).unwrap().players, book.players);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn lists_and_requests_have_an_end() {
        let mut book = FriendStore::in_memory();
        for i in 0..MAX_FRIEND_REQUESTS {
            book.request(&format!("fan{i}"), "star", 1).unwrap().unwrap();
        }
        assert!(book.request("late", "star", 1).unwrap().unwrap_err().contains("too many"));
        assert_eq!(book.request("fan0", "star", 1).unwrap(), Ok(RequestOutcome::Unchanged));
        book.respond("star", "fan0", false).unwrap().unwrap();
        assert_eq!(book.request("late", "star", 1).unwrap(), Ok(RequestOutcome::Asked));

        for i in 0..MAX_FRIENDS {
            let friend = format!("friend{i}");
            book.request(&friend, "ann", 1).unwrap().unwrap();
            book.respond("ann", &friend, true).unwrap().unwrap();
        }
        book.request("late", "ann", 1).unwrap().unwrap();
        assert!(book.respond("ann", "late", true).unwrap().unwrap_err().contains("full"));
        assert_eq!(book.requests_to("ann").len(), 1, "the request waits until there is room");
        assert!(book.request("ann", "bob", 1).unwrap().unwrap_err().contains("full"));
        assert!(book.request("ann", "late", 1).unwrap().is_err(), "nor by asking back");
        book.remove("ann", "friend0").unwrap();
        book.respond("ann", "late", true).unwrap().unwrap();
        assert_eq!(friends(&book, "ann").len(), MAX_FRIENDS);

        for i in 0..MAX_FRIENDS {
            book.request("spam", &format!("victim{i}"), 1).unwrap().unwrap();
        }
        assert!(book.request("spam", "bob", 1).unwrap().is_err());
    }

    #[test]
    fn the_book_survives_a_restart_and_a_failed_save_changes_nothing() {
        let dir = temp_dir("book");
        let mut book = FriendStore::load_in(&dir).unwrap();
        book.request("ann", "bob", 1).unwrap().unwrap();
        book.respond("bob", "ann", true).unwrap().unwrap();
        book.request("cid", "bob", 7).unwrap().unwrap();
        let mut back = FriendStore::load_in(&dir).unwrap();
        assert_eq!(back.players, book.players);
        assert_eq!(back.requests_to("bob")[0].created_unix, 7);

        // The folder is gone and a file is in its place: nothing can be written there.
        fs::remove_dir_all(&dir).unwrap();
        fs::write(&dir, "").unwrap();
        assert!(back.respond("bob", "cid", true).is_err());
        assert!(back.remove("ann", "bob").is_err());
        assert_eq!(back.players, book.players);
        fs::remove_file(&dir).unwrap();

        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(FRIENDS_FILE), "{\"players\":").unwrap();
        assert!(FriendStore::load_in(&dir).is_err(), "a damaged book is not started over");
        fs::write(dir.join(FRIENDS_FILE), "{\"schema\":\"poz2.friends.v9\"}").unwrap();
        assert!(FriendStore::load_in(&dir).is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
