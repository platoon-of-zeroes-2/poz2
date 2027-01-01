//! Direct messages between friends: what one says, and the server's book of what was said.
//!
//! Only friends ([`crate::friends`]) write to each other, and like friendships their messages go by
//! player key. The matchmaker checks who may write to whom, passes a message on at once when the
//! other one is there, and keeps the latest for whoever is not ([`crate::DirectoryMsg::DirectMessages`]).
//! It also keeps how far each of the two has read, so that a badge is right on every machine.
//!
//! The book is `direct_messages.json` in the server's data folder. It has an end in both
//! directions: [`DIRECT_MESSAGES_KEPT`] for two friends and [`MAX_STORED`] for all of them. The
//! server's own user alone may read the file. A friendship that ends takes its messages along.

use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::ladder::write_atomic_through;

/// The book of messages inside the server's data folder.
pub const DIRECT_MESSAGES_FILE: &str = "direct_messages.json";
pub const DIRECT_MESSAGES_SCHEMA: &str = "poz2.direct-messages.v1";

/// Longest direct message, in characters. A longer one is refused, never cut.
pub const MAX_DIRECT_MESSAGE_CHARS: usize = 400;
/// Messages one player may send within [`DIRECT_MESSAGE_WINDOW_MS`], to all friends together.
pub const DIRECT_MESSAGE_BURST: usize = 5;
pub const DIRECT_MESSAGE_WINDOW_MS: u64 = 10_000;
/// Messages kept for two friends; the oldest go first.
pub const DIRECT_MESSAGES_KEPT: usize = 50;
/// The latest messages of each friend in a [`crate::DirectoryMsg::DirectMessages`] about all of them.
pub const DIRECT_MESSAGES_PREVIEW: usize = 10;
/// Messages in a [`crate::DirectoryMsg::DirectMessages`] about all friends. Friends beyond it are
/// listed with what is unread, but without messages.
pub const DIRECT_MESSAGES_LISTED: usize = 200;
/// Messages kept on one server.
const MAX_STORED: usize = 10_000;
/// No clock makes ids this large: a book with one is damaged.
const MAX_ID: u64 = u64::MAX / 2;

/// One message, as one of the two friends sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectMessage {
    /// Grows with every message of the server, so it orders them and tells them apart.
    pub id: u64,
    /// Written by the receiver of this frame, not by their friend.
    pub outgoing: bool,
    /// One line without control characters.
    pub text: String,
    /// When the server got it, in seconds since 1970.
    pub sent_unix: u64,
}

/// What two friends said last, as one of them sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectConversation {
    pub friend_pubkey: String,
    /// The name they hold now.
    pub friend_name: String,
    /// How many of the friend's messages the receiver has not read, listed here or not.
    #[serde(default)]
    pub unread: u32,
    /// These are all the server has. Otherwise ask for this friend alone.
    #[serde(default)]
    pub complete: bool,
    /// The oldest first.
    #[serde(default)]
    pub messages: Vec<DirectMessage>,
}

/// Why the server did not take a message, or a question about messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DirectMessageRefusal {
    /// The sender has not proved a key.
    NotVerified,
    /// The other one is no friend (any more), or the sender themselves.
    NotFriends,
    /// The friend's key was replaced: nobody can sign in with it to read this.
    Unreachable,
    /// Nothing to read in it.
    Empty,
    /// Over [`MAX_DIRECT_MESSAGE_CHARS`].
    TooLong,
    /// Over [`DIRECT_MESSAGE_BURST`]. The same message goes through a few seconds later.
    TooFast,
    /// A reason of a newer server's.
    #[serde(other)]
    Other,
}

/// A message as the friend may see it: one trimmed line, with nothing in it that cannot be seen or
/// that turns the text around it. `Err` is the reason and what to tell the sender.
pub(crate) fn clean_direct_message(text: &str) -> Result<String, (DirectMessageRefusal, String)> {
    let breaks = |c: char| matches!(c, '\n' | '\r' | '\t' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}');
    // Soft hyphen, zero width space and joiner, marks that change the direction, byte order mark.
    let hidden = |c: &char| matches!(c, '\u{ad}' | '\u{200b}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let parts = text.split(breaks).map(|part| part.chars().filter(|c| !c.is_control() && !hidden(c)).collect::<String>());
    let parts: Vec<String> = parts.map(|part| part.trim().to_string()).filter(|part| !part.is_empty()).collect();
    let line = parts.join(" ");
    // Emoji and some scripts need the joiners, which say nothing by themselves.
    if line.chars().all(|c| c.is_whitespace() || matches!(c, '\u{200c}'..='\u{200f}')) {
        return Err((DirectMessageRefusal::Empty, "Type a message first.".into()));
    }
    let long = line.chars().count();
    if long > MAX_DIRECT_MESSAGE_CHARS {
        let why = format!("Your message is too long: {long} of at most {MAX_DIRECT_MESSAGE_CHARS} characters.");
        return Err((DirectMessageRefusal::TooLong, why));
    }
    Ok(line)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredMessage {
    id: u64,
    /// Which of [`Conversation::players`] wrote it.
    from: usize,
    sent_unix: u64,
    text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Conversation {
    /// In order.
    players: [String; 2],
    /// The latest message each of them has read.
    #[serde(default)]
    read: [u64; 2],
    messages: VecDeque<StoredMessage>,
}

impl Conversation {
    fn unread(&self, me: usize) -> usize {
        self.messages.iter().filter(|m| m.from != me && m.id > self.read[me]).count()
    }
}

#[derive(Serialize, Deserialize)]
struct MessageFile {
    #[serde(default)]
    schema: String,
    #[serde(default)]
    conversations: Vec<Conversation>,
}

/// The two players in the order of the book, and which of them `me` is.
fn pair(me: &str, friend: &str) -> ([String; 2], usize) {
    if me <= friend { ([me.into(), friend.into()], 0) } else { ([friend.into(), me.into()], 1) }
}

/// Every direct message one server keeps. Keys are written as
/// [`crate::identity::normalize_pubkey`] does, and whether two players are friends is up to the caller.
///
/// People write far more often than they make friends, so a change is not saved at once: whoever
/// owns the book takes what is unsaved now and then ([`Self::take_unsaved`]) and writes it out
/// while others go on.
#[derive(Debug)]
pub(crate) struct DirectMessageStore {
    path: Option<PathBuf>,
    conversations: BTreeMap<[String; 2], Conversation>,
    stored: usize,
    /// How many of them each player wrote.
    written: BTreeMap<String, usize>,
    most: usize,
    last_id: u64,
    unsaved: bool,
}

impl DirectMessageStore {
    pub(crate) fn in_memory() -> Self {
        Self {
            path: None,
            conversations: BTreeMap::new(),
            stored: 0,
            written: BTreeMap::new(),
            most: MAX_STORED,
            last_id: 0,
            unsaved: false,
        }
    }

    /// `<dir>/direct_messages.json` (a missing file is an empty book), without the messages of those
    /// who are not `friends`.
    pub(crate) fn load_in(dir: &Path, friends: impl Fn(&str, &str) -> bool) -> anyhow::Result<Self> {
        let path = dir.join(DIRECT_MESSAGES_FILE);
        let file: MessageFile = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))?,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Ok(Self { path: Some(path), ..Self::in_memory() });
            }
            Err(err) => return Err(err).with_context(|| format!("read {}", path.display())),
        };
        if !file.schema.is_empty() && file.schema != DIRECT_MESSAGES_SCHEMA {
            bail!("{} has the schema {}, not {DIRECT_MESSAGES_SCHEMA}", path.display(), file.schema);
        }
        if file.conversations.iter().flat_map(|c| &c.messages).any(|m| m.id > MAX_ID || m.from > 1) {
            bail!("{} is damaged: it has a message that no server wrote", path.display());
        }
        let mut book = Self { path: Some(path), ..Self::in_memory() };
        for mut conversation in file.conversations {
            let [a, b] = &conversation.players;
            let Some(last) = conversation.messages.back().map(|m| m.id).filter(|_| a < b && friends(a, b)) else {
                // The server stopped before it could write that they are gone.
                book.unsaved = true;
                continue;
            };
            let extra = conversation.messages.len().saturating_sub(DIRECT_MESSAGES_KEPT);
            conversation.messages.drain(..extra);
            conversation.read = conversation.read.map(|id| id.min(last));
            book.last_id = book.last_id.max(last);
            for message in &conversation.messages {
                book.stored += 1;
                *book.written.entry(conversation.players[message.from].clone()).or_default() += 1;
            }
            book.conversations.insert(conversation.players.clone(), conversation);
        }
        book.make_room();
        Ok(book)
    }

    /// `from` writes `text` to `to`. Returns it as `from` sees it.
    pub(crate) fn push(&mut self, from: &str, to: &str, text: String, now_unix: u64) -> DirectMessage {
        // Going by the clock, ids stay new even when the last second before a crash was not saved.
        self.last_id = (self.last_id + 1).max(now_unix.saturating_mul(1_000));
        let id = self.last_id;
        let (players, me) = pair(from, to);
        let conversation = self.conversations.entry(players).or_insert_with_key(|players| Conversation {
            players: players.clone(),
            read: [0; 2],
            messages: VecDeque::new(),
        });
        conversation.messages.push_back(StoredMessage { id, from: me, sent_unix: now_unix, text: text.clone() });
        let full = conversation.messages.len() > DIRECT_MESSAGES_KEPT;
        let extra = if full { conversation.messages.pop_front() } else { None };
        self.stored += 1;
        *self.written.entry(from.to_string()).or_default() += 1;
        if let Some(extra) = extra {
            self.uncount(if extra.from == me { from } else { to });
        }
        self.make_room();
        self.unsaved = true;
        DirectMessage { id, outgoing: true, text, sent_unix: now_unix }
    }

    /// One message of `writer`'s is gone.
    fn uncount(&mut self, writer: &str) {
        self.stored -= 1;
        if let Some(count) = self.written.get_mut(writer) {
            *count -= 1;
            if *count == 0 {
                self.written.remove(writer);
            }
        }
    }

    /// Over the limit whoever wrote most loses their oldest message. So whoever fills the server up
    /// pays for it, over however many friends they spread their messages.
    fn make_room(&mut self) {
        while self.stored > self.most {
            let Some(writer) = self.written.iter().max_by_key(|(_, count)| **count).map(|(key, _)| key.clone()) else {
                return;
            };
            let theirs = self.conversations.values_mut().filter_map(|c| {
                let me = c.players.iter().position(|key| *key == writer)?;
                let at = c.messages.iter().position(|m| m.from == me)?;
                Some((c.messages[at].id, at, c))
            });
            let Some((_, at, conversation)) = theirs.min_by_key(|(id, ..)| *id) else { return };
            conversation.messages.remove(at);
            if conversation.messages.is_empty() {
                let players = conversation.players.clone();
                self.conversations.remove(&players);
            }
            self.uncount(&writer);
        }
    }

    /// How many of `friend`'s messages `me` has not read.
    pub(crate) fn unread(&self, me: &str, friend: &str) -> u32 {
        let (players, me) = pair(me, friend);
        self.conversations.get(&players).map_or(0, |c| c.unread(me) as u32)
    }

    /// The latest `most` messages of `me` and `friend`, who is called `name`.
    pub(crate) fn conversation(&self, me: &str, friend: &str, name: String, most: usize) -> DirectConversation {
        let (players, me) = pair(me, friend);
        let known = self.conversations.get(&players);
        let first = known.map_or(0, |c| c.messages.len().saturating_sub(most));
        let messages = known.into_iter().flat_map(|c| c.messages.iter().skip(first)).map(|m| DirectMessage {
            id: m.id,
            outgoing: m.from == me,
            text: m.text.clone(),
            sent_unix: m.sent_unix,
        });
        DirectConversation {
            friend_pubkey: friend.to_string(),
            friend_name: name,
            unread: known.map_or(0, |c| c.unread(me) as u32),
            complete: first == 0,
            messages: messages.collect(),
        }
    }

    /// The latest messages of `me` with each of `friends` (key and name), whoever wrote last first.
    pub(crate) fn latest<'a>(
        &self,
        me: &str,
        friends: impl Iterator<Item = (&'a str, String)>,
    ) -> Vec<DirectConversation> {
        let of = |(friend, name)| self.conversation(me, friend, name, DIRECT_MESSAGES_PREVIEW);
        let mut all: Vec<DirectConversation> = friends.map(of).filter(|c| !c.messages.is_empty()).collect();
        all.sort_by_key(|c| Reverse(c.messages.last().map(|m| m.id)));
        let mut room = DIRECT_MESSAGES_LISTED;
        for conversation in &mut all {
            if conversation.messages.len() > room {
                conversation.messages.clear();
                conversation.complete = false;
                room = 0;
            }
            room -= conversation.messages.len();
        }
        all
    }

    /// `me` has read what `friend` wrote, up to the message `up_to_id`. Returns how far they have read
    /// now, or `None` when that is no news.
    pub(crate) fn mark_read(&mut self, me: &str, friend: &str, up_to_id: u64) -> Option<u64> {
        let (players, me) = pair(me, friend);
        let conversation = self.conversations.get_mut(&players)?;
        // Nobody has read what is not written yet.
        let last = conversation.messages.back().map_or(0, |m| m.id);
        let before = conversation.unread(me);
        conversation.read[me] = conversation.read[me].max(up_to_id.min(last));
        let news = conversation.unread(me) != before;
        self.unsaved |= news;
        news.then_some(conversation.read[me])
    }

    /// The two are no longer friends.
    pub(crate) fn forget(&mut self, a: &str, b: &str) {
        if let Some(gone) = self.conversations.remove(&pair(a, b).0) {
            for message in &gone.messages {
                self.uncount(&gone.players[message.from]);
            }
            self.unsaved = true;
        }
    }

    /// Every player in `moved` (old key to new) goes by another key now: what they wrote and were
    /// sent under the old one joins what is under the new, in the order it was written. What was
    /// unread under either stays unread.
    pub(crate) fn merge(&mut self, moved: &BTreeMap<String, String>) {
        let old = |pair: &[String; 2]| pair.iter().any(|key| moved.contains_key(key));
        let pairs: Vec<[String; 2]> = self.conversations.keys().filter(|pair| old(pair)).cloned().collect();
        for players in pairs {
            let Some(from) = self.conversations.remove(&players) else { continue };
            self.unsaved = true;
            for message in &from.messages {
                self.uncount(&from.players[message.from]);
            }
            let now = players.each_ref().map(|key| moved.get(key).unwrap_or(key).clone());
            if now[0] == now[1] {
                // Notes from one computer to the other, by a player who is one person now.
                continue;
            }
            let (pair, first) = pair(&now[0], &now[1]);
            let into = self.conversations.entry(pair.clone()).or_insert_with(|| Conversation {
                players: pair,
                read: [0; 2],
                messages: VecDeque::new(),
            });
            for message in &into.messages {
                self.stored -= 1;
                if let Some(count) = self.written.get_mut(&into.players[message.from]) {
                    *count -= 1;
                }
            }
            let turned = Conversation {
                players: into.players.clone(),
                read: if first == 0 { from.read } else { [from.read[1], from.read[0]] },
                messages: from.messages.into_iter().map(|m| StoredMessage { from: m.from ^ first, ..m }).collect(),
            };
            let read = [0, 1].map(|me| {
                let unread = |c: &Conversation| c.messages.iter().filter(|m| m.from != me && m.id > c.read[me]).map(|m| m.id).min();
                let oldest = unread(into).into_iter().chain(unread(&turned)).min();
                oldest.map_or(into.read[me].max(turned.read[me]), |id| id - 1)
            });
            let mut all: Vec<StoredMessage> = into.messages.drain(..).chain(turned.messages).collect();
            all.sort_by_key(|message| message.id);
            let extra = all.len().saturating_sub(DIRECT_MESSAGES_KEPT);
            into.messages = all.into_iter().skip(extra).collect();
            into.read = read;
            for message in &into.messages {
                self.stored += 1;
                *self.written.entry(into.players[message.from].clone()).or_default() += 1;
            }
            self.written.retain(|_, count| *count > 0);
        }
    }

    /// A copy of the book to write out, if it has changed since the last one.
    pub(crate) fn take_unsaved(&mut self) -> Option<UnsavedMessages> {
        let path = self.path.clone().filter(|_| self.unsaved)?;
        self.unsaved = false;
        Some(UnsavedMessages { path, conversations: self.conversations.values().cloned().collect() })
    }

    /// The copy could not be written: there is still something to save.
    pub(crate) fn not_saved(&mut self) {
        self.unsaved = true;
    }
}

/// What [`DirectMessageStore::take_unsaved`] hands out.
pub(crate) struct UnsavedMessages {
    path: PathBuf,
    conversations: Vec<Conversation>,
}

impl UnsavedMessages {
    pub(crate) fn write(self) -> anyhow::Result<()> {
        let file = MessageFile { schema: DIRECT_MESSAGES_SCHEMA.into(), conversations: self.conversations };
        let tmp = self.path.with_extension("json.tmp");
        make_private(&tmp)?;
        write_atomic_through(&self.path, &tmp, &serde_json::to_vec(&file)?)
    }
}

/// Make `path` an empty file that only the server's user may read. Whatever writes to it and
/// renames it leaves that as it is.
pub(crate) fn make_private(path: &Path) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    if let Err(err) = fs::remove_file(path)
        && err.kind() != ErrorKind::NotFound
    {
        return Err(err).with_context(|| format!("remove {}", path.display()));
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("poz2-direct-messages-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn say(book: &mut DirectMessageStore, from: &str, to: &str, text: &str) -> u64 {
        book.push(from, to, text.into(), 1_000).id
    }

    fn texts(book: &DirectMessageStore, me: &str, friend: &str) -> Vec<String> {
        book.conversation(me, friend, String::new(), usize::MAX).messages.into_iter().map(|m| m.text).collect()
    }

    #[test]
    fn two_keys_of_one_player_have_one_conversation_with_each_friend() {
        for (pc, laptop) in [("pc", "a laptop"), ("a pc", "zz laptop")] {
            let mut book = DirectMessageStore::in_memory();
            say(&mut book, "bob", pc, "one");
            let two = say(&mut book, pc, "bob", "two");
            book.mark_read(pc, "bob", two);
            book.mark_read("bob", pc, two);
            say(&mut book, "bob", laptop, "three");
            say(&mut book, laptop, "bob", "four");
            say(&mut book, "bob", pc, "five");
            say(&mut book, laptop, "cid", "only here");
            say(&mut book, laptop, pc, "a note to myself");
            say(&mut book, "bob", "cid", "not mine");
            let moved = BTreeMap::from([(laptop.to_string(), pc.to_string())]);
            book.merge(&moved);
            assert_eq!(texts(&book, pc, "bob"), ["one", "two", "three", "four", "five"]);
            assert_eq!(book.conversation(pc, "bob", String::new(), 9).messages.iter().map(|m| m.outgoing).collect::<Vec<_>>(), [
                false, true, false, true, false
            ]);
            assert_eq!((book.unread(pc, "bob"), book.unread("bob", pc)), (2, 1));
            assert_eq!((texts(&book, pc, "cid"), texts(&book, "bob", "cid")), (vec!["only here".into()], vec!["not mine".into()]));
            assert_eq!((book.stored, book.written.values().sum::<usize>(), book.conversations.len()), (7, 7, 3));
            assert!(!book.written.contains_key(laptop));
            // Again: nothing to do, and no more messages than a conversation holds.
            book.merge(&moved);
            assert_eq!(book.stored, 7);
            for i in 0..DIRECT_MESSAGES_KEPT {
                say(&mut book, laptop, "bob", &format!("more {i}"));
            }
            book.merge(&moved);
            let all = texts(&book, pc, "bob");
            assert_eq!((all.len(), all.last().unwrap().as_str()), (DIRECT_MESSAGES_KEPT, "more 49"));
            assert_eq!(book.stored, DIRECT_MESSAGES_KEPT + 2);
        }
    }

    #[test]
    fn a_message_is_one_clean_line() {
        let clean = |text: &str| clean_direct_message(text).map_err(|(reason, _)| reason);
        assert_eq!(clean("  hold\u{7} the\r\n bridge\n\n now\t "), Ok("hold the bridge now".into()));
        assert_eq!(clean("\u{202e}evil\u{2066} \u{200b}text\u{feff}"), Ok("evil text".into()));
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        assert_eq!(clean(family), Ok(family.into()), "emoji stay whole");
        for nothing in ["", " \n\t\u{0} ", "\u{200b}\u{feff}", " \u{200d} "] {
            assert_eq!(clean(nothing), Err(DirectMessageRefusal::Empty), "{nothing:?}");
        }
        // Characters count, not bytes, and only those that are left.
        let full = "ü".repeat(MAX_DIRECT_MESSAGE_CHARS);
        assert_eq!(clean(&format!(" {full}\n")), Ok(full.clone()));
        assert_eq!(clean(&format!("{full}ü")), Err(DirectMessageRefusal::TooLong));
    }

    #[test]
    fn both_see_the_same_messages_from_their_side() {
        let mut book = DirectMessageStore::in_memory();
        let first = say(&mut book, "bob", "ann", "hi");
        let second = say(&mut book, "bob", "ann", "there?");
        assert!(second > first && first >= 1_000_000, "in order, and by the clock");
        assert_eq!((book.unread("ann", "bob"), book.unread("bob", "ann")), (2, 0));
        assert_eq!(book.mark_read("ann", "bob", first), Some(first));
        assert_eq!(book.mark_read("ann", "bob", first), None, "that is no news");
        assert_eq!(book.unread("ann", "bob"), 1);
        // An answer does not mean the rest has been read: it may have crossed it on the way.
        let answer = say(&mut book, "ann", "bob", "yes");
        assert_eq!((book.unread("ann", "bob"), book.unread("bob", "ann")), (1, 1));
        assert_eq!(book.mark_read("ann", "bob", second), Some(second));
        // What comes later cannot be read ahead.
        assert_eq!(book.mark_read("bob", "ann", u64::MAX), Some(answer));
        say(&mut book, "ann", "bob", "go");
        assert_eq!(book.unread("bob", "ann"), 1);

        let seen = book.conversation("bob", "ann", "Ann".into(), 2);
        assert_eq!((seen.friend_pubkey.as_str(), seen.friend_name.as_str()), ("ann", "Ann"));
        assert_eq!((seen.unread, seen.complete), (1, false));
        assert_eq!(seen.messages.iter().map(|m| (m.outgoing, m.text.as_str())).collect::<Vec<_>>(), [(false, "yes"), (false, "go")]);
        let all = book.conversation("ann", "bob", "Bob".into(), 4);
        assert!(all.complete && !all.messages[0].outgoing && all.messages[2].outgoing);
        let none = book.conversation("ann", "cid", "Cid".into(), 4);
        assert!(none.complete && none.messages.is_empty() && none.unread == 0);

        book.forget("ann", "bob");
        assert!(texts(&book, "ann", "bob").is_empty() && book.stored == 0 && book.written.is_empty());
        assert_eq!(book.unread("bob", "ann"), 0);
    }

    #[test]
    fn the_oldest_messages_go_first_and_whoever_wrote_most_pays() {
        let mut book = DirectMessageStore::in_memory();
        for i in 0..DIRECT_MESSAGES_KEPT + 3 {
            say(&mut book, "ann", "bob", &format!("{i}"));
        }
        let kept = texts(&book, "bob", "ann");
        assert_eq!((kept.len(), kept[0].as_str()), (DIRECT_MESSAGES_KEPT, "3"));
        assert_eq!((book.stored, book.unread("bob", "ann")), (DIRECT_MESSAGES_KEPT, DIRECT_MESSAGES_KEPT as u32));

        // Fay writes a little to each of many friends, and that is more than anybody else.
        let mut book = DirectMessageStore::in_memory();
        book.most = 20;
        for i in 0..8 {
            say(&mut book, ["ann", "bob"][i % 2], ["bob", "ann"][i % 2], &format!("{i}"));
        }
        for i in 0..40 {
            say(&mut book, "fay", &format!("friend{i:02}"), "hello");
        }
        assert_eq!(texts(&book, "ann", "bob").len(), 8, "theirs are the longest conversation, and stay");
        assert!(texts(&book, "fay", "friend27").is_empty() && texts(&book, "fay", "friend28") == ["hello"]);
        assert_eq!((book.stored, book.conversations.len()), (20, 13));
        assert_eq!((book.written["ann"], book.written["bob"], book.written["fay"]), (4, 4, 12));
    }

    #[test]
    fn the_answer_about_all_friends_has_an_end() {
        let mut book = DirectMessageStore::in_memory();
        let friends: Vec<String> = (0..30).map(|i| format!("friend{i:02}")).collect();
        for friend in &friends {
            for _ in 0..DIRECT_MESSAGES_PREVIEW {
                say(&mut book, friend, "ann", "hi");
            }
        }
        let all = book.latest("ann", friends.iter().map(|key| (key.as_str(), key.to_uppercase())));
        assert_eq!((all.len(), all[0].friend_name.as_str(), all[0].complete), (30, "FRIEND29", true));
        assert_eq!(all.iter().map(|c| c.messages.len()).sum::<usize>(), DIRECT_MESSAGES_LISTED);
        let last = all.last().unwrap();
        assert_eq!((last.messages.len(), last.complete, last.unread), (0, false, DIRECT_MESSAGES_PREVIEW as u32));
    }

    #[test]
    fn the_book_survives_a_restart_without_those_who_are_no_friends() {
        let dir = temp_dir("book");
        let mut book = DirectMessageStore::load_in(&dir, |_, _| true).unwrap();
        assert!(book.take_unsaved().is_none(), "nothing has changed");
        let read = say(&mut book, "bob", "ann", "read");
        let last = say(&mut book, "bob", "ann", "unread");
        book.mark_read("ann", "bob", read);
        say(&mut book, "ann", "cid", "gone");
        book.take_unsaved().unwrap().write().unwrap();
        assert!(book.take_unsaved().is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join(DIRECT_MESSAGES_FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "nobody else reads along");
        }

        let mut back = DirectMessageStore::load_in(&dir, |a, b| (a, b) == ("ann", "bob")).unwrap();
        assert_eq!((texts(&back, "ann", "bob"), back.unread("ann", "bob")), (vec!["read".into(), "unread".into()], 1));
        assert_eq!((back.conversations.len(), back.stored), (1, 2));
        back.take_unsaved().expect("what is gone has to go from the file too").write().unwrap();
        assert!(!fs::read_to_string(dir.join(DIRECT_MESSAGES_FILE)).unwrap().contains("gone"));
        assert!(back.push("ann", "bob", "next".into(), 0).id > last, "even when the clock went back");

        // The folder is gone and a file is in its place: nothing can be written there.
        fs::remove_dir_all(&dir).unwrap();
        fs::write(&dir, "").unwrap();
        assert!(back.take_unsaved().unwrap().write().is_err());
        back.not_saved();
        fs::remove_file(&dir).unwrap();
        back.take_unsaved().expect("it is still to be saved").write().unwrap();
        assert_eq!(texts(&DirectMessageStore::load_in(&dir, |_, _| true).unwrap(), "bob", "ann").len(), 3);

        fs::write(dir.join(DIRECT_MESSAGES_FILE), "{\"conversations\":").unwrap();
        assert!(DirectMessageStore::load_in(&dir, |_, _| true).is_err(), "a damaged book is not started over");
        fs::write(dir.join(DIRECT_MESSAGES_FILE), "{\"schema\":\"poz2.direct-messages.v9\"}").unwrap();
        assert!(DirectMessageStore::load_in(&dir, |_, _| true).is_err());
        let book = |id: u64, from: usize| {
            let message = format!(r#"{{"id":{id},"from":{from},"sent_unix":5,"text":"x"}}"#);
            let body = format!(r#"{{"conversations":[{{"players":["ann","bob"],"read":[0,{}],"messages":[{message}]}}]}}"#, u64::MAX);
            fs::write(dir.join(DIRECT_MESSAGES_FILE), body).unwrap();
            DirectMessageStore::load_in(&dir, |_, _| true)
        };
        assert!(book(u64::MAX, 0).is_err() && book(1, 2).is_err());
        let mut book = book(1, 0).unwrap();
        say(&mut book, "ann", "bob", "y");
        assert_eq!(book.unread("bob", "ann"), 1, "nobody has read what was not written yet");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_reason_of_a_newer_server_is_still_a_refusal() {
        let read = |text: &str| serde_json::from_str::<DirectMessageRefusal>(text).unwrap();
        assert_eq!(read("\"TooFast\""), DirectMessageRefusal::TooFast);
        assert_eq!(read("\"Blocked\""), DirectMessageRefusal::Other);
    }
}
