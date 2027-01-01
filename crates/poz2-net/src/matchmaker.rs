//! Milestone 78 (BUG-441 and BUG-442): the `poz2-server` matchmaker.
//!
//! [`MatchmakerServer`] listens beside the session port (by convention the session port plus
//! one) and speaks [`DirectoryMsg`]:
//!
//! - **Match list.** Every custom session the server runs ([`Self::set_custom_sessions`]) and
//!   every automatch it made, as [`MatchListing`]s.
//! - **Automatch.** Players queue with a mode, an army and up to three map vetoes. A clock
//!   thread runs [`AutomatchQueue::try_match`]; each pairing gets its own [`GameServer`], a room
//!   on the server's session port ([`SessionHub`]) or one on a port of its own, with an [`AutomatchPlan`] (preset map, reserved seats, auto start), and each
//!   matched player is told [`DirectoryMsg::MatchFound`]. The players then join that session
//!   with the ordinary [`crate::GamePeer`].
//!   One search may cover several queues and both sides ([`AutomatchSearch`]). Clients that ask
//!   ([`DirectoryMsg::QueryQueuePulse`]) are told how many players wait where, and told again when
//!   that changes.
//!   Matched players first meet in the session's room
//!   ([`MatchmakerConfig::automatch_countdown_ms`]). Whoever leaves it calls the match off and
//!   pays with Elo, never with waiting time; the others go back to the front of the queue
//!   ([`DirectoryMsg::MatchAborted`]). A room that nobody at all reached costs nobody anything.
//! - **Against the AI.** The same queue also puts players of one side together against the AI.
//!   These matches are not rated, and leaving one costs nothing.
//! - **Identity.** Every connection is sent a challenge. Who signs it with their key holds their
//!   name ([`IdentityStore`]): nobody without a key can queue under it. Several players may hold one
//!   name. Everything a player owns goes by the key, and where two of one name are in sight, the
//!   other one is shown as `Name#1234` ([`poz2_version::format_tag`]). The receiver always reads
//!   their own name without a tag: clients find themselves by it. Wherever a client names a
//!   player, it may use the tagged form.
//! - **Several computers.** Everything here goes by the key of the player's *account*. Whoever
//!   proves the key of a computer that `poz2-web` added to it is that player
//!   ([`IdentityStore::account_of`]), from several connections at once if they like. A connection
//!   whose computer is added or removed while it is open changes with it.
//! - **Device codes.** A player takes their key to another computer encrypted; this server keeps it
//!   for five minutes, hands it out once and cannot read it ([`crate::device_pairing`]).
//! - **Parties.** Friends find each other with a party code and queue as one ([`PartyBook`]).
//!   Whoever disconnects leaves the party and takes it out of the queue.
//!   A party may search for both sides at once ([`PartyBook::set_both_sides`]); it plays on the
//!   one that finds a match first, and its search for the other ends there.
//!   They can also ask each other in directly ([`DirectoryMsg::InviteToParty`]).
//! - **Friends.** Verified players keep a list of friends ([`FriendStore`]) and are told when one
//!   of them comes, goes, searches or plays, within a second.
//! - **Direct messages.** Friends write to each other ([`DirectoryMsg::SendDirectMessage`]). Whoever
//!   is here gets a message at once, whoever is not finds it when they sign in. The book of them
//!   ([`DirectMessageStore`]) is saved about a second after it changed.
//! - **Room codes.** A P2P host gets a six-character code for its room's ticket
//!   ([`crate::room_registry`]). No game goes through here.
//! - **Ladder.** When an automatch session reports its result, the [`LadderStore`] in the
//!   data folder moves every player's Elo and Rank 1-20 for that army and queue, saves
//!   atomically and sends [`DirectoryMsg::LadderUpdate`] to the players still connected. The
//!   result itself goes into the [`MatchHistory`] beside it.
//! - **Watch Live.** The list says which matches can be watched and how far behind their
//!   spectators are; a finished session stays open until its spectators have seen the end. A
//!   match with a player who does not want to be watched ([`SearchOptions::allow_spectators`]) is
//!   not listed as one to watch and lets nobody in.
//!
//! [`DirectoryClient`] is the client side: one connection with a reader thread, polled from
//! the Bevy frame loop without blocking. [`query_matches`] is the one-shot browser query.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, anyhow};
use poz2_sim::stats_hash::short_hash;
use poz2_version::{same_name, split_tag, tag_among, tag_is_of, tell_apart};

use crate::automatch::{
    AutomatchConfig, AutomatchPairing, AutomatchQueue, AutomatchRequest, AutomatchSearch, MAX_PARTY, ModeQueueCount,
    PartyBook, PartyProfile, PoolArmy, QueuedPlayer, SearchOptions, normalize_party_code, player_name,
};
use crate::chat::{CHAT_TOO_FAST, ChatLimiter};
use crate::crowd::{Allowance, Crowd, Place, Throttle, counted_address, hold_back};
use crate::device_pairing::{DEVICE_CODE_TTL, DEVICE_PAIRING_FEATURE, DevicePairingRefusal, PairingRelay, SealedBundle};
use crate::direct_messages::{
    DIRECT_MESSAGE_BURST, DIRECT_MESSAGE_WINDOW_MS, DIRECT_MESSAGES_KEPT, DirectMessage, DirectMessageRefusal,
    DirectMessageStore, clean_direct_message,
};
use crate::directory::{DeviceView, DirectoryMsg, MatchKind, MatchListing, ServerInfo};
use crate::elo::PrivateEloStore;
use crate::draft::TeamSize;
use crate::friends::{FriendEntry, FriendRequestView, FriendStatus, FriendStore, RequestOutcome};
use crate::geoip::GeoIp;
use crate::identity::{
    IdentityRecord, IdentityStore, KEY_WITHDRAWN, LinkedDevice, PlayerIdentity, name_key, new_challenge, normalize_pubkey,
    player_id_of, verify_challenge,
};
use crate::ladder::{
    LADDER_FACTIONS, LadderChange, LadderEntry, LadderKey, LadderStanding, LadderStore, MatchHistory, MatchPlayer,
    MatchRecord, PlayerCard, Rated, RatedPlayer, faction_is_allied, standing,
};
use crate::metrics::{AUTOMATCH, AUTOMATCH_VS_AI, Presence, ServerMetrics};
use crate::outbox::{CLOSE_GRACE, Outbox, turn_away};
use crate::protocol::{
    FrameBuf, MAX_STRANGER_FRAME_BYTES, NetMessage, from_payload, pump, to_payload, write_frame,
};
use crate::room_registry::RoomRegistry;
use crate::server::{GameServer, SessionWatch};
use crate::session::{AUTOMATCH_COUNTDOWN_MS, AutomatchPlan, ReservedSeat, ServerEvent, SessionConfig, SpectatorPolicy};
use crate::session_hub::SessionHub;
use crate::session_proto::{SeatStatus, SessionPhase, SessionSeat, room_id_of};
use crate::stats_check::{clean_hash, ranked_stats_refusal};

/// Most rows one leaderboard request returns.
pub const MAX_LEADERBOARD_ROWS: u32 = 100;

/// Most results one history request returns.
pub const MAX_HISTORY_ROWS: u32 = 50;

/// Most players of one name an answer lists or tells about.
const MAX_NAMESAKES: usize = 8;

/// A running automatch nobody is connected to is given up after this long.
const ABANDONED_MS: u64 = 30_000;

/// How long a called-off match stays open, so that its players still read why.
const CALLED_OFF_MS: u64 = 1_000;

/// How long somebody let down by a dodger may take to search again and still come first.
const PRIORITY_KEPT_MS: u64 = 600_000;

/// Told to the players of a match nobody of them reached.
const UNREACHED: &str = "Nobody reached the match's room: the server's port may be shut. No Elo was lost.";

/// Proofs one connection may send.
const MAX_AUTH_ATTEMPTS: u8 = 20;

/// The book of direct messages is written no more often: friends who chat would keep the disk busy.
/// A server that is killed, as by a restart of its service, loses what came since.
const SAVE_MESSAGES_EVERY: Duration = Duration::from_secs(1);

/// Matchmaker knobs.
#[derive(Debug, Clone)]
pub struct MatchmakerConfig {
    /// Shown in the browser's server column.
    pub server_name: String,
    /// Title of the server's custom lobby.
    pub custom_title: String,
    /// Where `ladder.json`, `match_history.json`, `identities.json`, `friends.json` and
    /// `direct_messages.json` live; `None` keeps them in memory (tests).
    pub data_dir: Option<PathBuf>,
    /// Address automatch sessions bind (`"0.0.0.0"` on a server, `"127.0.0.1"` in tests).
    pub session_host: String,
    /// Ports automatch sessions may use (inclusive), one each. `None` puts them all on the hub of
    /// [`MatchmakerServer::bind_with`], or each on any free port when there is none.
    pub session_ports: Option<(u16, u16)>,
    /// Settings every automatch session starts from (its team size and plan are filled in).
    pub session_template: SessionConfig,
    pub automatch: AutomatchConfig,
    /// An automatch is called off when not every player joined within this.
    pub join_timeout_ms: u64,
    /// How long matched players have in the room before the start
    /// ([`AutomatchPlan::countdown_ms`]). `0` starts as soon as all are there, with the start
    /// positions the rules give them.
    pub automatch_countdown_ms: u64,
    /// Tells the country of a player's address for their card. The address itself is neither
    /// kept nor sent to anyone.
    pub geoip: Option<Arc<GeoIp>>,
    /// The stats hash a player needs to search, alone or in a party
    /// ([`crate::ranked_stats_refusal`]); the sessions made for them ask for it again. `None`,
    /// the default, takes everybody and matches equal stats.
    pub expected_stats_hash: Option<String>,
    /// A finished automatch stays listed this long.
    pub finished_linger_ms: u64,
    /// Most connections one address of the internet may have open, one or two for each client.
    /// `0` sets no limit, here and below: right behind a relay with a public address, from which
    /// all players seem to come. The local network is never counted.
    pub connections_per_address: usize,
    /// Most unfinished automatches with nobody but players of one address, as every match a
    /// player has against the AI.
    pub matches_per_address: usize,
    /// New player keys one address may register in an hour. Each is kept for good.
    pub new_players_per_address: u32,
}

impl Default for MatchmakerConfig {
    fn default() -> Self {
        Self {
            server_name: "POZ2 server".to_string(),
            custom_title: "Custom match".to_string(),
            data_dir: None,
            session_host: "0.0.0.0".to_string(),
            session_ports: None,
            session_template: SessionConfig::default(),
            automatch: AutomatchConfig::default(),
            join_timeout_ms: 60_000,
            automatch_countdown_ms: AUTOMATCH_COUNTDOWN_MS,
            geoip: None,
            expected_stats_hash: None,
            finished_linger_ms: 120_000,
            connections_per_address: 256,
            matches_per_address: 64,
            new_players_per_address: 200,
        }
    }
}

/// Most connections at once.
const MAX_CONNS: usize = 1024;

/// Most automatches at once. Whoever is matched beyond it waits in the queue until one is over.
const MAX_MATCHES: usize = 256;

/// What one connection may ask for in a second, in the units of [`price`], and at once.
const UNITS_PER_SEC: u32 = 200;
const UNITS_AT_ONCE: u32 = 2_000;

/// A client that only waits says nothing, so one that is gone without a word shows only when it is
/// written to. Every client takes an answer it did not ask for.
const PROBE_EVERY_MS: u64 = 60_000;

/// The log names the limit for one address no more often, or a flood would fill it.
const TELL_CROWDED_EVERY_MS: u64 = 60_000;

/// One connected client.
struct Visitor {
    /// Where it calls from, if that counts ([`counted_address`]).
    ip: Option<IpAddr>,
    _place: Place,
    outbox: Outbox,
    country: Option<String>,
    /// The challenge that is open, good for one answer.
    nonce: Option<String>,
    attempts: u8,
    /// Who this client is: the key of the account whose key it proved.
    pubkey: Option<String>,
    /// The key it proved, which is that of its computer.
    device: Option<String>,
    /// The [`DirectoryMsg::Account`] it was sent last.
    account: Option<(String, Vec<DeviceView>)>,
    /// The queue counts this client was last sent. `None` until it asks for them.
    pulse: Option<Vec<ModeQueueCount>>,
    /// Codes of the parties this client was asked into and has not answered.
    invites: BTreeSet<String>,
    /// The key whose direct messages this client was sent when it signed in.
    messages_of: Option<String>,
    /// Counts them as here, once it is clear that they are a player and no server browser.
    presence: Option<Presence>,
}

struct LiveAutomatch {
    server: GameServer,
    pairing: AutomatchPairing,
    /// `(name, matchmaker connection)` of every matched player.
    players: Vec<(String, u64)>,
    /// The address every one of them called from, if it is the same and counts.
    all_from: Option<IpAddr>,
    created_ms: u64,
    started: bool,
    called_off_ms: Option<u64>,
    finished_ms: Option<u64>,
    /// Since when nobody has been connected to the running match.
    empty_since_ms: Option<u64>,
}

struct State {
    /// The port automatch sessions share, see [`MatchmakerConfig::session_ports`].
    hub: Option<SessionHub>,
    queue: AutomatchQueue,
    parties: PartyBook,
    rooms: RoomRegistry,
    ladder: LadderStore,
    history: MatchHistory,
    identities: IdentityStore,
    friends: FriendStore,
    messages: DirectMessageStore,
    /// The latest trouble with `direct_messages.json`, so that it is logged once.
    message_trouble: Option<String>,
    /// How much every key has written lately, on whatever connection.
    message_limits: BTreeMap<String, ChatLimiter>,
    /// What every verified player was doing when their friends were last told. Whoever is not in it
    /// is offline.
    presence: BTreeMap<String, FriendStatus>,
    /// The latest trouble with `identities.json`, so that it is logged once.
    identity_trouble: Option<String>,
    /// [`IdentityStore::revision`] when friends and messages were last brought in line with it.
    merged: Option<u64>,
    /// Encrypted player keys on their way from one computer to another.
    pairing: PairingRelay,
    /// Players ([`Rated::id`]) whose next search comes first, and until when.
    let_down: BTreeMap<String, u64>,
    conns: BTreeMap<u64, Visitor>,
    next_conn: u64,
    custom: Vec<SessionWatch>,
    matches: Vec<LiveAutomatch>,
    log: Vec<String>,
    last_status_ms: u64,
    last_probe_ms: u64,
    /// When the log last said that an address has too many connections.
    told_crowded_ms: Option<u64>,
    new_keys: Allowance,
    metrics: Option<ServerMetrics>,
}

struct Shared {
    crowd: Crowd,
    cfg: MatchmakerConfig,
    state: Mutex<State>,
    stop: AtomicBool,
    epoch: Instant,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    fn spawn(&self, name: String, body: impl FnOnce() + Send + 'static) -> anyhow::Result<()> {
        let handle = thread::Builder::new().name(name).spawn(body).context("spawn matchmaker thread")?;
        let mut threads = self.threads.lock().unwrap_or_else(|err| err.into_inner());
        threads.retain(|h| !h.is_finished());
        threads.push(handle);
        Ok(())
    }
}

impl State {
    fn send(&self, conn: u64, msg: DirectoryMsg) {
        if let Some(c) = self.conns.get(&conn)
            && let Ok(payload) = to_payload(&NetMessage::Directory(msg))
        {
            c.outbox.push(Arc::new(payload));
        }
    }

    /// Whoever is on `conn` is a player, and announced `client_version` if that is not empty.
    fn count_in(&mut self, conn: u64, client_version: &str) {
        if let (Some(metrics), Some(visitor)) = (&self.metrics, self.conns.get_mut(&conn)) {
            metrics.welcome(&mut visitor.presence, visitor.pubkey.as_deref(), client_version);
        }
    }

    fn pubkey_of(&self, conn: u64) -> Option<String> {
        self.conns.get(&conn)?.pubkey.clone()
    }

    /// The connections that proved `key`.
    fn conns_of(&self, key: &str) -> Vec<u64> {
        self.conns.iter().filter(|(_, v)| v.pubkey.as_deref() == Some(key)).map(|(conn, _)| *conn).collect()
    }

    fn send_to_key(&self, key: &str, msg: &DirectoryMsg) {
        for conn in self.conns_of(key) {
            self.send(conn, msg.clone());
        }
    }

    /// The key and the name of the verified player on `conn`. `Err` is what to tell anybody else who
    /// wants `what`.
    fn verified_player(&mut self, conn: u64, what: &str) -> Result<(String, String), String> {
        self.refresh_identities();
        let signed_in = self.pubkey_of(conn).and_then(|key| {
            let record = self.identities.get(&key).filter(|record| !record.revoked)?;
            Some(record.claimed_name().to_string()).filter(|name| !name.is_empty()).map(|name| (key, name))
        });
        signed_in.ok_or_else(|| {
            format!("{what} needs a verified player. Pick a player name of your own and connect to the server again.")
        })
    }

    /// The name `key` holds now, or something to call them by.
    fn name_of(&self, key: &str) -> String {
        let name = self.identities.get(key).map(IdentityRecord::claimed_name).filter(|name| !name.is_empty());
        name.map_or_else(|| format!("Player {}", player_id_of(key).unwrap_or_default()), str::to_string)
    }

    /// What every verified player who is around is doing.
    fn presence_now(&self) -> BTreeMap<String, FriendStatus> {
        let searching: BTreeSet<u64> = self.queue.conns().into_iter().collect();
        let mut seen: BTreeMap<String, FriendStatus> = BTreeMap::new();
        for (conn, visitor) in &self.conns {
            if let Some(key) = &visitor.pubkey {
                let status = if searching.contains(conn) { FriendStatus::InQueue } else { FriendStatus::InMenu };
                let known = seen.entry(key.clone()).or_default();
                *known = status.max(*known);
            }
        }
        let seated = |status| matches!(status, SeatStatus::Connected | SeatStatus::Resyncing);
        for live in self.matches.iter().filter(|m| m.called_off_ms.is_none() && m.finished_ms.is_none()) {
            let lobby = live.server.lobby();
            for p in live.pairing.players() {
                let id = p.pubkey_hex.as_deref().and_then(player_id_of);
                let theirs = |s: &SessionSeat| {
                    same_name(&s.name, &p.name) && s.card.as_ref().is_none_or(|card| id.is_none() || card.player_id == id)
                };
                let playing = lobby.seats.iter().any(|s| seated(s.status) && theirs(s));
                let on_the_way = !live.started && self.conns.contains_key(&p.conn);
                if let Some(key) = p.pubkey_hex.as_ref().filter(|_| playing || on_the_way) {
                    seen.insert(key.clone(), FriendStatus::InMatch);
                }
            }
        }
        // A custom session knows names only, so they count just for players who are here as well, and
        // only while one alone of that name is.
        for lobby in self.custom.iter().filter(|w| !w.is_closed()).map(SessionWatch::lobby) {
            if lobby.phase != SessionPhase::InMatch {
                continue;
            }
            for seat in lobby.seats.iter().filter(|s| seated(s.status) && s.ai_difficulty.is_none()) {
                let holders = self.identities.holders_of(&seat.name).map(|holder| holder.pubkey_hex.to_ascii_lowercase());
                let here: Vec<String> = holders.filter(|key| seen.contains_key(key)).collect();
                if let [key] = &here[..] {
                    seen.insert(key.clone(), FriendStatus::InMatch);
                }
            }
        }
        seen
    }

    /// Tell everybody whose friends came, went or took up something else since the last time.
    fn tell_presence(&mut self) {
        let now = self.presence_now();
        let before = std::mem::replace(&mut self.presence, now);
        let doing = |book: &BTreeMap<String, FriendStatus>, key: &str| book.get(key).copied().unwrap_or_default();
        let keys: BTreeSet<&String> = before.keys().chain(self.presence.keys()).collect();
        for key in keys {
            let status = doing(&self.presence, key);
            if status == doing(&before, key) {
                continue;
            }
            let mut friends = self.friends.friends_of(key).filter(|friend| self.presence.contains_key(*friend)).peekable();
            if friends.peek().is_some() {
                let msg = DirectoryMsg::FriendPresence { pubkey_hex: key.clone(), name: self.name_of(key), status };
                friends.for_each(|friend| self.send_to_key(friend, &msg));
            }
        }
    }

    fn friends_list(&self, key: &str, presence: &BTreeMap<String, FriendStatus>) -> DirectoryMsg {
        let entry = |friend: &str| FriendEntry {
            pubkey_hex: friend.to_string(),
            name: self.name_of(friend),
            verified: self.identities.get(friend).is_some_and(|record| !record.revoked),
            status: presence.get(friend).copied().unwrap_or_default(),
        };
        let mut friends: Vec<FriendEntry> = self.friends.friends_of(key).map(entry).collect();
        let names: Vec<_> = friends.iter().map(|f| (f.name.as_str(), Some(f.pubkey_hex.as_str()))).collect();
        let names = tell_apart(&names);
        for (friend, name) in friends.iter_mut().zip(names) {
            friend.name = name;
        }
        friends.sort_by_cached_key(|friend| friend.name.to_lowercase());
        let requests = self.friends.requests_to(key).iter();
        let incoming_requests = requests.map(|r| self.request_view(&r.from, r.created_unix)).collect();
        DirectoryMsg::FriendsList { friends, incoming_requests }
    }

    fn request_view(&self, from: &str, created_unix: u64) -> FriendRequestView {
        // Whoever is asked must be able to tell a stranger from the friend whose name they took.
        let name = self.name_of(from);
        let holders = self.identities.holders_of(&name).map(|r| r.pubkey_hex.as_str());
        let others: Vec<&str> = holders.filter(|key| !key.eq_ignore_ascii_case(from)).collect();
        let from_name = tag_among(&name, Some(from), !others.is_empty(), others);
        FriendRequestView { from_pubkey_hex: from.to_string(), from_name, created_unix }
    }

    /// Send each of `keys` their list of friends, if they are here.
    fn tell_friends(&self, keys: &[&str]) {
        let presence = self.presence_now();
        for key in keys {
            self.send_to_key(key, &self.friends_list(key, &presence));
        }
    }

    /// What came of a change to the book of friends, with trouble writing it logged and put into
    /// words for the player.
    fn friends_saved<T>(&mut self, result: anyhow::Result<T>) -> Result<T, String> {
        result.map_err(|err| {
            self.log.push(format!("friends not saved: {err:#}"));
            "The server could not save your friends list. Try again later.".to_string()
        })
    }

    /// `conn` has just proved a key: send the latest messages of all friends, once for each key. That
    /// they come at all tells the client that this server passes messages on.
    fn greet_with_messages(&mut self, conn: u64) {
        let Ok((me, _)) = self.verified_player(conn, "Messaging friends") else {
            return;
        };
        if let Some(visitor) = self.conns.get_mut(&conn).filter(|v| v.messages_of.as_ref() != Some(&me)) {
            visitor.messages_of = Some(me.clone());
            self.send(conn, self.latest_messages(&me));
        }
    }

    /// The latest messages of `key` with every friend, whoever wrote last first.
    fn latest_messages(&self, key: &str) -> DirectoryMsg {
        let friends = self.friends.friends_of(key).map(|friend| (friend, self.name_of(friend)));
        DirectoryMsg::DirectMessages { conversations: self.messages.latest(key, friends) }
    }

    /// Send `conn` a new challenge, unless it has used up its attempts.
    fn challenge(&mut self, conn: u64) {
        let Some(visitor) = self.conns.get_mut(&conn).filter(|v| v.attempts < MAX_AUTH_ATTEMPTS) else {
            return;
        };
        match new_challenge() {
            Ok(nonce_hex) => {
                visitor.nonce = Some(nonce_hex.clone());
                self.send(conn, DirectoryMsg::AuthChallenge { nonce_hex });
            }
            Err(err) => self.log.push(format!("no challenge for a player: {err:#}")),
        }
    }

    /// Take in what `poz2-web` wrote to the book of players.
    fn refresh_identities(&mut self) {
        let trouble = match self.identities.refresh() {
            Ok(changed) => {
                if changed {
                    self.settle();
                    self.recognise_players();
                }
                None
            }
            Err(err) => Some(format!("{err:#}")),
        };
        if let Some(why) = trouble.as_ref().filter(|_| trouble != self.identity_trouble) {
            self.log.push(format!("player identities not reloaded: {why}"));
        }
        self.identity_trouble = trouble;
    }

    /// Bring the ladder and the results in line with the book of players ([`LadderStore::settle`]).
    fn settle(&mut self) {
        if let Err(err) = self.ladder.settle(&self.identities, &mut self.history) {
            self.log.push(format!("ladder not saved after a change to the player identities: {err:#}"));
        }
        let revision = self.identities.revision();
        if self.merged == Some(revision) {
            return;
        }
        // The friends and messages of a computer that was added to an account are the account's.
        let moved = self.identities.moved_keys();
        match self.friends.merge(&moved) {
            Ok(changed) => {
                self.messages.merge(&moved);
                self.merged = Some(revision);
                self.tell_friends(&changed.iter().map(String::as_str).collect::<Vec<_>>());
                for key in changed.iter().filter(|key| !self.conns_of(key).is_empty()) {
                    self.send_to_key(key, &self.latest_messages(key));
                }
            }
            Err(err) => self.log.push(format!("friends not saved after a change to the player identities: {err:#}")),
        }
    }

    /// `poz2-web` added a computer to an account, or took one away, while it was connected: whoever
    /// is here under the key it concerns is somebody else now, or nobody.
    fn recognise_players(&mut self) {
        let who = |visitor: &Visitor| {
            let device = visitor.device.as_deref()?;
            let account = self.identities.account_key_of(device);
            // Nobody in the book: a proven key that has no name yet.
            let now = account.or_else(|| self.identities.get(device).is_none().then_some(device));
            (now != visitor.pubkey.as_deref()).then(|| now.map(str::to_string))
        };
        let news: Vec<(u64, Option<String>)> =
            self.conns.iter().filter_map(|(conn, visitor)| Some((*conn, who(visitor)?))).collect();
        for (conn, now) in news {
            // Search and party are in the name of the player it was.
            self.leave_party(conn);
            if self.queue.cancel(conn) {
                self.send(conn, DirectoryMsg::QueueLeft);
                let message = "This computer's player account has changed. Search again.".into();
                self.send(conn, DirectoryMsg::Error { message });
            }
            let signed_in = now.is_some();
            if let Some(visitor) = self.conns.get_mut(&conn) {
                visitor.pubkey = now;
                visitor.messages_of = None;
                visitor.account = None;
            }
            let record = self.pubkey_of(conn).and_then(|key| self.identities.get(&key)).cloned().unwrap_or_default();
            let message = if signed_in { format!("Signed in as {}.", record.claimed_name()) } else { KEY_WITHDRAWN.into() };
            self.send_auth_result(conn, signed_in, message, record);
            self.greet_with_messages(conn);
        }
        let conns: Vec<u64> = self.conns.keys().copied().collect();
        conns.into_iter().for_each(|conn| self.tell_account(conn));
    }

    /// Tell `conn` which account it is signed in to, unless it knows.
    fn tell_account(&mut self, conn: u64) {
        let Some(visitor) = self.conns.get(&conn) else { return };
        let Some(key) = visitor.pubkey.clone() else { return };
        let devices = self.identities.get(&key).map_or(&[][..], |record| &record.linked_devices);
        let view = |device: &LinkedDevice| DeviceView {
            label: device.label.clone(),
            added_unix: device.added_unix,
            last_seen_unix: device.last_seen_unix,
            this_one: visitor.device.as_ref().is_some_and(|own| own.eq_ignore_ascii_case(device.pubkey_hex.trim())),
        };
        let account = (key, devices.iter().map(view).collect::<Vec<_>>());
        if visitor.account.as_ref() != Some(&account) {
            let (account_key, devices) = account.clone();
            self.send(conn, DirectoryMsg::Account { account_key, devices });
            if let Some(visitor) = self.conns.get_mut(&conn) {
                visitor.account = Some(account);
            }
        }
    }

    fn send_auth_result(&self, conn: u64, ok: bool, message: String, record: IdentityRecord) {
        let who = Rated::new(record.claimed_name(), Some(record.pubkey_hex.as_str()).filter(|key| !key.is_empty()));
        let reply = DirectoryMsg::AuthResult {
            ok,
            verified: self.pubkey_of(conn).is_some(),
            steam_linked: record.steam_linked(),
            global_elo: self.ladder.global_elo_for(who, record.coh2_imported_elo),
            player_id: record.player_id.clone(),
            message,
        };
        self.send(conn, reply);
    }

    /// A player searches once: whoever of `searching` is out of the queue now that `by` is in it had
    /// the same player's search on another computer.
    fn tell_replaced(&self, searching: &[u64], by: u64) {
        for conn in searching.iter().filter(|conn| **conn != by && !self.queue.is_queued(**conn)) {
            self.send(*conn, DirectoryMsg::QueueLeft);
            let message = "The search goes on at another of your computers.".into();
            self.send(*conn, DirectoryMsg::Error { message });
        }
    }

    /// The key of the player `text` means, whichever of their keys it is.
    fn player_key(&self, text: &str) -> Option<String> {
        let key = normalize_pubkey(text)?;
        Some(self.identities.successor_of(&key).map_or(key.clone(), str::to_string))
    }

    /// `Err` when `name` belongs to a verified player and `conn` has proved no key.
    fn check_name(&mut self, conn: u64, name: &str) -> Result<(), String> {
        self.refresh_identities();
        self.identities.check_name(&player_name(name)?, self.pubkey_of(conn).as_deref())
    }

    /// Whether the address of `conn` may have one more match made for it. Matches with somebody from
    /// elsewhere do not count: of those, nobody can have more than there are others to play.
    fn check_matches(&self, cfg: &MatchmakerConfig, conn: u64) -> Result<(), String> {
        let ip = self.conns.get(&conn).and_then(|visitor| visitor.ip);
        let running = self.matches.iter().filter(|m| m.finished_ms.is_none() && m.called_off_ms.is_none());
        let open = ip.map_or(0, |ip| running.filter(|m| m.all_from == Some(ip)).count());
        if cfg.matches_per_address > 0 && open >= cfg.matches_per_address {
            return Err("Too many matches of players from your address alone are still open. Search again when one of them is over.".into());
        }
        Ok(())
    }

    /// The book's record of the player with the key `who` proved, if they go by the name they hold.
    fn identity(&self, who: Rated) -> Option<&IdentityRecord> {
        let record = self.identities.get(who.pubkey_hex?).filter(|record| !record.revoked)?;
        same_name(record.claimed_name(), who.name).then_some(record)
    }

    /// Elo from the CoH2 standings `who` linked, whatever they call themselves now.
    fn imported_elo(&self, who: Rated) -> Option<f64> {
        self.identities.get(who.pubkey_hex?).filter(|record| !record.revoked)?.coh2_imported_elo
    }

    /// Whom `text` can mean when `conn` asks about a player: with a tag (`Ann#1234`) the one it
    /// belongs to. A bare name means the player on `conn` if it is theirs, else whoever of that name
    /// is on the ladder, else everybody who holds it. Several are for the asker to choose from.
    fn meant(&self, conn: u64, text: &str) -> Vec<(String, Option<String>)> {
        if let Some((name, tag)) = split_tag(text) {
            let mut tagged = self.players_called(name);
            tagged.retain(|(_, key)| key.as_deref().is_some_and(|key| tag_is_of(&tag, key)));
            if !tagged.is_empty() {
                return tagged;
            }
        }
        let mut found = self.players_called(text);
        let me = self.pubkey_of(conn);
        if me.is_some() && found.iter().any(|(_, key)| *key == me) {
            found.retain(|(_, key)| *key == me);
        }
        let on_ladder = |(name, key): &(String, Option<String>)| {
            let linked = key.as_deref().and_then(|key| self.identities.get(key)).is_some_and(IdentityRecord::steam_linked);
            linked || self.ladder.best_standing(Rated::new(name, key.as_deref())).is_some()
        };
        if found.len() > 1 && found.iter().any(on_ladder) {
            found.retain(on_ladder);
        }
        found
    }

    /// Everybody who holds the name or has ladder rows under it, with their key.
    fn players_called(&self, name: &str) -> Vec<(String, Option<String>)> {
        let holders = self.identities.holders_of(name).map(|r| (r.claimed_name(), Some(r.pubkey_hex.to_ascii_lowercase())));
        let rated = self.ladder.players_called(name).map(|who| (who.name, who.pubkey_hex.map(str::to_string)));
        let mut found: Vec<(String, Option<String>)> = Vec::new();
        for (name, key) in holders.chain(rated) {
            if !found.iter().any(|(_, known)| *known == key) {
                found.push((name.to_string(), key));
            }
        }
        found
    }

    /// The ladder rows of `rows`, with names for the player on `conn` to read.
    fn rows_for(&self, conn: u64, rows: Vec<(u32, &LadderEntry)>) -> Vec<LadderStanding> {
        let names = Names::new(self, conn);
        rows.into_iter().map(|(at, e)| LadderStanding { name: names.shown(e.who()), ..standing(at, e) }).collect()
    }

    /// Put the key `conn` proved on its request, and rate it.
    fn rate(&self, conn: u64, mut req: AutomatchRequest) -> (AutomatchRequest, f64) {
        req.pubkey_hex = self.pubkey_of(conn);
        let who = Rated::new(&req.name, req.pubkey_hex.as_deref());
        let imported = self.imported_elo(who);
        let elo_with = |army: &str| self.ladder.seeded_elo(&LadderKey::of(who, army, req.mode), imported);
        if req.pool.is_empty() {
            let elo = elo_with(&req.faction);
            return (req, elo);
        }
        // Issue #113: any of these armies may be drawn, so they are matched by the mean.
        let pool: Vec<PoolArmy> =
            req.pool.iter().map(|army| PoolArmy { elo: Some(elo_with(&army.faction)), ..army.clone() }).collect();
        let elo = pool.iter().filter_map(|army| army.elo).sum::<f64>() / pool.len() as f64;
        (AutomatchRequest { pool, ..req }, elo)
    }

    /// Whoever was let down lately and could not be put back at once comes first now.
    fn use_priority(&mut self, conn: u64, name: &str, now: u64) {
        let player = Rated::new(name, self.pubkey_of(conn).as_deref()).id();
        if self.let_down.remove(&player).is_some_and(|until| now < until) {
            self.queue.prioritize(conn);
        }
    }

    fn tell_queue_status(&self, conn: u64, now: u64) {
        if let Some(status) = self.queue.status(conn, now) {
            self.send(conn, DirectoryMsg::Queued(status));
        }
        if let Some(search) = self.queue.search_status(conn) {
            self.send(conn, DirectoryMsg::Searching(search));
        }
    }

    /// Send the queue counts to every client that asked for them and has seen others last.
    fn tell_pulse(&mut self) {
        let pulse = self.queue.pulse();
        let behind = |v: &Visitor| v.pulse.as_ref().is_some_and(|seen| *seen != pulse);
        let conns: Vec<u64> = self.conns.iter().filter(|(_, v)| behind(v)).map(|(conn, _)| *conn).collect();
        for conn in conns {
            self.send_pulse(conn, pulse.clone());
        }
    }

    fn send_pulse(&mut self, conn: u64, pulse: Vec<ModeQueueCount>) {
        if let Some(visitor) = self.conns.get_mut(&conn) {
            visitor.pulse = Some(pulse.clone());
            self.send(conn, DirectoryMsg::QueuePulse(pulse));
        }
    }

    /// Show every member of the party how it stands.
    fn tell_party(&self, code: &str) {
        for conn in self.parties.conns(code) {
            if let Some(view) = self.parties.view_for(conn) {
                self.send(conn, DirectoryMsg::PartyState(view));
            }
        }
    }

    /// Take the party out of the queue, if it is in it, and tell its members.
    fn stop_party_search(&mut self, code: &str) {
        let conns = self.parties.conns(code);
        self.parties.set_queued(code, false, false);
        for conn in conns {
            if self.queue.cancel(conn) {
                for member in self.parties.conns(code) {
                    self.send(member, DirectoryMsg::QueueLeft);
                }
            }
        }
    }

    /// `conn` leaves its party. The others stay together, out of the queue.
    fn leave_party(&mut self, conn: u64) {
        let Some(code) = self.parties.code_of(conn) else {
            return;
        };
        self.stop_party_search(&code);
        self.parties.leave(conn);
        self.tell_party(&code);
    }
}

/// What to call the players on lists that one client gets: `Name#1234` for whoever shares the name
/// with somebody else on the ladder (rated, or with a Steam account) or with the client itself.
struct Names<'a> {
    state: &'a State,
    /// The client's key.
    viewer: Option<String>,
    /// The keys on the ladder by [`name_key`], `None` for rows without one.
    rated: HashMap<String, BTreeSet<Option<&'a str>>>,
}

impl<'a> Names<'a> {
    fn new(state: &'a State, conn: u64) -> Self {
        let mut rated: HashMap<String, BTreeSet<Option<&str>>> = HashMap::new();
        for who in state.ladder.players() {
            rated.entry(name_key(who.name)).or_default().insert(who.pubkey_hex);
        }
        Self { state, viewer: state.pubkey_of(conn), rated }
    }

    fn shown(&self, who: Rated) -> String {
        let held = |key: &str| self.state.identities.get(key).map(IdentityRecord::claimed_name).filter(|name| !name.is_empty());
        let name = who.pubkey_hex.and_then(held).unwrap_or(who.name);
        if who.pubkey_hex.is_some() && who.pubkey_hex == self.viewer.as_deref() {
            return name.to_string();
        }
        let mut others = self.rated.get(&name_key(name)).cloned().unwrap_or_default();
        let linked = self.state.identities.holders_of(name).filter(|record| record.steam_linked());
        others.extend(linked.map(|record| Some(record.pubkey_hex.as_str())));
        let viewer = self.viewer.as_deref();
        others.extend(viewer.filter(|key| held(key).is_some_and(|own| same_name(own, name))).map(Some));
        others.remove(&who.pubkey_hex);
        tag_among(name, who.pubkey_hex, !others.is_empty(), others.into_iter().flatten())
    }
}

/// The names of a match's players, team 0 first, for the one on `conn` to read: `Name#1234` for
/// another player who shares a name with somebody in the match.
fn names_in(pairing: &AutomatchPairing, conn: u64) -> Vec<String> {
    let players: Vec<_> = pairing.players().map(|p| (p.name.as_str(), p.pubkey_hex.as_deref())).collect();
    let names = pairing.players().zip(tell_apart(&players));
    names.map(|(p, name)| if p.conn == conn { p.name.clone() } else { name }).collect()
}

/// The matchmaker service of a `poz2-server`.
#[must_use]
pub struct MatchmakerServer {
    shared: Arc<Shared>,
    local_addr: SocketAddr,
}

impl MatchmakerServer {
    /// Bind `addr` and load the ladder from `cfg.data_dir`.
    pub fn bind(addr: &str, cfg: MatchmakerConfig) -> anyhow::Result<Self> {
        Self::bind_with(addr, cfg, None)
    }

    /// [`Self::bind`], with the matches it makes as rooms of `hub`.
    pub fn bind_with(addr: &str, cfg: MatchmakerConfig, hub: Option<SessionHub>) -> anyhow::Result<Self> {
        let listener = TcpListener::bind(addr).with_context(|| format!("bind matchmaker {addr}"))?;
        listener.set_nonblocking(true).context("matchmaker nonblocking")?;
        let local_addr = listener.local_addr().context("matchmaker address")?;
        let (ladder, history, identities) = match &cfg.data_dir {
            Some(dir) => (LadderStore::load_in(dir)?, MatchHistory::load_in(dir)?, IdentityStore::load_in(dir)?),
            None => (LadderStore::in_memory(), MatchHistory::in_memory(), IdentityStore::in_memory()),
        };
        let friends = cfg.data_dir.as_deref().map_or_else(|| Ok(FriendStore::in_memory()), FriendStore::load_in)?;
        let messages = match &cfg.data_dir {
            // The server may have stopped after the friends of an added computer were moved to its
            // account and before the messages were.
            Some(dir) => DirectMessageStore::load_in(dir, |a, b| {
                let account = |key: &str| identities.successor_of(key).unwrap_or(key).to_string();
                friends.are_friends(a, b) || friends.are_friends(&account(a), &account(b))
            })?,
            None => DirectMessageStore::in_memory(),
        };
        let seed = crate::session::entropy();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                hub,
                queue: AutomatchQueue::new(cfg.automatch.clone(), seed),
                parties: PartyBook::new(crate::session::entropy()),
                rooms: RoomRegistry::new(crate::session::entropy()),
                ladder,
                history,
                identities,
                friends,
                messages,
                message_trouble: None,
                message_limits: BTreeMap::new(),
                presence: BTreeMap::new(),
                identity_trouble: None,
                merged: None,
                pairing: PairingRelay::new(),
                let_down: BTreeMap::new(),
                conns: BTreeMap::new(),
                next_conn: 0,
                custom: Vec::new(),
                matches: Vec::new(),
                log: Vec::new(),
                last_status_ms: 0,
                last_probe_ms: 0,
                told_crowded_ms: None,
                new_keys: Allowance::new(cfg.new_players_per_address, Duration::from_secs(60 * 60)),
                metrics: cfg.session_template.metrics.clone(),
            }),
            crowd: Crowd::default(),
            cfg,
            stop: AtomicBool::new(false),
            epoch: Instant::now(),
            threads: Mutex::new(Vec::new()),
        });
        shared.lock().settle();
        let accept_shared = Arc::clone(&shared);
        shared.spawn("poz2-mm-accept".into(), move || accept_loop(listener, accept_shared))?;
        let clock_shared = Arc::clone(&shared);
        shared.spawn("poz2-mm-clock".into(), move || clock_loop(clock_shared))?;
        let save_shared = Arc::clone(&shared);
        shared.spawn("poz2-mm-save".into(), move || save_loop(save_shared))?;
        Ok(Self { shared, local_addr })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The custom sessions to list (the server's own lobbies; replace them as they open and close).
    pub fn set_custom_sessions(&self, sessions: Vec<SessionWatch>) {
        self.shared.lock().custom = sessions;
    }

    /// Everything the browser would list right now.
    pub fn listings(&self) -> Vec<MatchListing> {
        listings(&self.shared.cfg, &self.shared.lock())
    }

    /// A copy of the ladder.
    pub fn ladder(&self) -> LadderStore {
        self.shared.lock().ladder.clone()
    }

    /// A copy of the latest results.
    pub fn history(&self) -> MatchHistory {
        self.shared.lock().history.clone()
    }

    /// A copy of the book of verified players.
    pub fn identities(&self) -> IdentityStore {
        self.shared.lock().identities.clone()
    }

    /// A copy of the book of friends.
    pub fn friends(&self) -> FriendStore {
        self.shared.lock().friends.clone()
    }

    /// Players waiting in all queues.
    pub fn queued(&self) -> usize {
        self.shared.lock().queue.len()
    }

    /// Automatch sessions alive (waiting, playing or lingering after the result).
    pub fn live_automatches(&self) -> usize {
        self.shared.lock().matches.len()
    }

    /// Drain the log lines (matches made, results, ladder saves).
    #[must_use]
    pub fn poll_log(&self) -> Vec<String> {
        std::mem::take(&mut self.shared.lock().log)
    }
}

impl Drop for MatchmakerServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let (conns, matches) = {
            let mut state = self.shared.lock();
            (std::mem::take(&mut state.conns), std::mem::take(&mut state.matches))
        };
        for conn in conns.into_values() {
            conn.outbox.kill();
        }
        drop(matches);
        let threads = std::mem::take(&mut *self.shared.threads.lock().unwrap_or_else(|e| e.into_inner()));
        for handle in threads {
            let _ = handle.join();
        }
        // Nobody is left who could change it.
        save_messages(&self.shared);
    }
}

fn listings(cfg: &MatchmakerConfig, state: &State) -> Vec<MatchListing> {
    let mut out: Vec<MatchListing> = state
        .custom
        .iter()
        .filter(|w| !w.is_closed())
        .map(|w| (w, w.lobby()))
        // A lobby its host took off the list is for those who know its code.
        .filter(|(_, lobby)| lobby.listed)
        .map(|(w, lobby)| {
            MatchListing::from_lobby(&lobby, &cfg.custom_title, &cfg.server_name, w.port(), MatchKind::Custom)
                .with_broadcast(&lobby, &w.broadcast_info())
        })
        .collect();
    for live in &state.matches {
        let title = format!("Automatch {}", live.pairing.mode.label());
        let lobby = live.server.lobby();
        let port = live.server.local_addr().port();
        out.push(
            MatchListing::from_lobby(&lobby, &title, &cfg.server_name, port, MatchKind::Automatch)
                .with_broadcast(&lobby, &live.server.broadcast_info()),
        );
    }
    out
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let country = shared.cfg.geoip.as_ref().and_then(|geoip| geoip.country(peer.ip()));
                if let Err(err) = attach(&shared, stream, peer.ip(), country) {
                    shared.lock().log.push(format!("matchmaker accept failed: {err:#}"));
                }
            }
            Err(_) => thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn attach(shared: &Arc<Shared>, stream: TcpStream, ip: IpAddr, country: Option<String>) -> anyhow::Result<()> {
    // Not a word to them: it would take a moment that everybody behind them waits for as well.
    let most = shared.cfg.connections_per_address;
    let Some(place) = shared.crowd.enter(ip, most) else {
        let now = shared.now_ms();
        let mut state = shared.lock();
        if state.told_crowded_ms.is_none_or(|told| now.saturating_sub(told) >= TELL_CROWDED_EVERY_MS) {
            state.told_crowded_ms = Some(now);
            state.log.push(format!(
                "one address has {most} connections open and gets no more (--connections-per-address; 0 = no limit)"
            ));
        }
        return Ok(());
    };
    let ip = counted_address(ip);
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let reader = stream.try_clone()?;
    reader.set_read_timeout(Some(Duration::from_millis(100)))?;
    if shared.lock().conns.len() >= MAX_CONNS {
        turn_away(&stream, &NetMessage::Directory(DirectoryMsg::Error { message: crate::reject::HOST_BUSY.into() }));
        return Err(anyhow!("{MAX_CONNS} connections are open already"));
    }
    let outbox = Outbox::new(stream);
    let writer = outbox.clone();
    let conn = {
        // Only this thread adds connections, so there is still room.
        let mut state = shared.lock();
        state.next_conn += 1;
        let conn = state.next_conn;
        let invites = BTreeSet::new();
        let visitor = Visitor {
            ip,
            _place: place,
            outbox,
            country,
            nonce: None,
            attempts: 0,
            pubkey: None,
            device: None,
            account: None,
            pulse: None,
            invites,
            messages_of: None,
            presence: None,
        };
        state.conns.insert(conn, visitor);
        state.send(conn, DirectoryMsg::Features { features: vec![DEVICE_PAIRING_FEATURE.into()] });
        state.challenge(conn);
        conn
    };
    let read_shared = Arc::clone(shared);
    let spawned = shared
        .spawn(format!("poz2-mm-write-{conn}"), move || writer.run())
        .and_then(|()| shared.spawn(format!("poz2-mm-read-{conn}"), move || read_loop(read_shared, conn, reader)));
    if spawned.is_err()
        && let Some(visitor) = shared.lock().conns.remove(&conn)
    {
        visitor.outbox.kill();
    }
    spawned
}

fn read_loop(shared: Arc<Shared>, conn: u64, mut reader: TcpStream) {
    let mut dec = FrameBuf::with_limit(MAX_STRANGER_FRAME_BYTES);
    let mut throttle = Throttle::new(UNITS_PER_SEC, UNITS_AT_ONCE, Instant::now());
    let gone = || shared.stop.load(Ordering::SeqCst) || !shared.lock().conns.contains_key(&conn);
    'read: while !shared.stop.load(Ordering::SeqCst) {
        match pump(&mut reader, &mut dec) {
            Ok(None) | Err(_) => break,
            Ok(Some(frames)) => {
                for frame in frames {
                    let Ok(NetMessage::Directory(msg)) = from_payload(&frame) else {
                        let state = shared.lock();
                        state.send(
                            conn,
                            DirectoryMsg::Error {
                                message: format!(
                                    "this is the POZ2 matchmaker ({}); it speaks directory messages only",
                                    poz2_version::build_version_label()
                                ),
                            },
                        );
                        break 'read;
                    };
                    hold_back(throttle.spend(price(&msg, frame.len()), Instant::now()), gone);
                    let now = shared.now_ms();
                    let mut state = shared.lock();
                    if !state.conns.contains_key(&conn) {
                        break 'read;
                    }
                    handle(&shared.cfg, &mut state, conn, msg, now);
                }
            }
        }
    }
    let mut state = shared.lock();
    state.leave_party(conn);
    state.queue.cancel(conn);
    state.rooms.forget(conn);
    state.pairing.forget(conn);
    if let Some(c) = state.conns.remove(&conn) {
        // The reason for closing, if any, is still on its way.
        c.outbox.finish(CLOSE_GRACE);
    }
}

/// What `msg` of `bytes` costs a connection of its [`UNITS_PER_SEC`]. Most answers are far longer
/// than the question.
fn price(msg: &DirectoryMsg, bytes: usize) -> u32 {
    match msg {
        DirectoryMsg::Ping { .. } => 1,
        DirectoryMsg::QueryDirectMessages { friend_pubkey: Some(_) } => 40,
        DirectoryMsg::QueryDirectMessages { friend_pubkey: None } | DirectoryMsg::RedeemDevicePairing { .. } => UNITS_PER_SEC,
        _ => 10 + u32::try_from(bytes / 64).unwrap_or(u32::MAX - 10),
    }
}

fn handle(cfg: &MatchmakerConfig, state: &mut State, conn: u64, msg: DirectoryMsg, now: u64) {
    match msg {
        DirectoryMsg::ListMatches => {
            let server = ServerInfo {
                name: cfg.server_name.clone(),
                version: poz2_version::wire_version(),
                queued: state
                    .queue
                    .counts()
                    .into_iter()
                    .map(|(mode, n)| (mode.label().to_string(), n))
                    .collect(),
                queue_pulse: state.queue.pulse(),
            };
            let matches = listings(cfg, state);
            state.send(conn, DirectoryMsg::MatchList { server, matches });
        }
        DirectoryMsg::QueueAutomatch(_) | DirectoryMsg::SearchAutomatch(_) | DirectoryMsg::SearchAutomatchWith { .. }
            if state.parties.code_of(conn).is_some() =>
        {
            let message = "you are in a party: its leader starts the search, or leave it first".into();
            state.send(conn, DirectoryMsg::Error { message });
        }
        DirectoryMsg::QueueAutomatch(req) => search(cfg, state, conn, &req.into(), &SearchOptions::default(), now),
        DirectoryMsg::SearchAutomatch(wanted) => search(cfg, state, conn, &wanted, &SearchOptions::default(), now),
        DirectoryMsg::SearchAutomatchWith { search: wanted, options } => search(cfg, state, conn, &wanted, &options, now),
        DirectoryMsg::QueryQueuePulse => {
            let pulse = state.queue.pulse();
            state.send_pulse(conn, pulse);
        }
        DirectoryMsg::LaunchVsAi => {
            let alone = state.parties.code_of(conn).is_none();
            if !(alone || state.parties.leads(conn)) {
                let message = "only the party leader starts the match".into();
                state.send(conn, DirectoryMsg::Error { message });
            } else if !state.queue.launch_vs_ai(conn) {
                let message = "you are not searching for a match against the AI".into();
                state.send(conn, DirectoryMsg::Error { message });
            }
        }
        DirectoryMsg::AuthProof { pubkey_hex, signature_hex, display_name, client_version } => {
            authenticate(state, conn, &pubkey_hex, &signature_hex, &display_name, now);
            if state.pubkey_of(conn).is_some() {
                state.count_in(conn, &client_version);
            }
        }
        DirectoryMsg::GetPlayerCard { name, mode, faction } => {
            state.refresh_identities();
            let found = state.meant(conn, &name);
            let found: Vec<Rated> = found.iter().map(|(name, key)| Rated::new(name, key.as_deref())).collect();
            let card = found.first().map(|&who| {
                let card = state.ladder.player_card(who, mode, faction.as_deref(), state.identity(who));
                let all: Vec<_> = found.iter().map(|who| (who.name, who.pubkey_hex)).collect();
                let mut names = tell_apart(&all);
                let name = if found.len() > 1 { names.remove(0) } else { Names::new(state, conn).shown(who) };
                names.truncate(MAX_NAMESAKES);
                PlayerCard { name, namesakes: if found.len() > 1 { names } else { Vec::new() }, ..card }
            });
            state.send(conn, DirectoryMsg::PlayerCard(card));
        }
        DirectoryMsg::CancelAutomatch => match state.parties.code_of(conn) {
            Some(_) if !state.parties.leads(conn) => {
                let message = "only the party leader stops the search (you can take back your ready)".into();
                state.send(conn, DirectoryMsg::Error { message });
            }
            Some(code) => {
                state.stop_party_search(&code);
                state.tell_party(&code);
            }
            None => {
                state.queue.cancel(conn);
                state.send(conn, DirectoryMsg::QueueLeft);
            }
        },
        DirectoryMsg::PartyCreate { .. }
        | DirectoryMsg::PartyJoin { .. }
        | DirectoryMsg::PartyLeave
        | DirectoryMsg::PartyDisband
        | DirectoryMsg::PartyKick { .. }
        | DirectoryMsg::PartyMode { .. }
        | DirectoryMsg::PartyFaction { .. }
        | DirectoryMsg::PartyBothSides { .. }
        | DirectoryMsg::PartyAltFaction { .. }
        | DirectoryMsg::PartyReady { .. }
        | DirectoryMsg::PartyQueue { .. }
        | DirectoryMsg::PartyQueueAi { .. }
        | DirectoryMsg::PartySearch { .. }
        | DirectoryMsg::PartySearchWith { .. }
        | DirectoryMsg::InviteToParty { .. }
        | DirectoryMsg::RespondPartyInvite { .. } => {
            if let Err(message) = handle_party(cfg, state, conn, msg, now) {
                state.send(conn, DirectoryMsg::Error { message });
            }
        }
        DirectoryMsg::AddFriend { .. }
        | DirectoryMsg::RespondFriendRequest { .. }
        | DirectoryMsg::RemoveFriend { .. }
        | DirectoryMsg::QueryFriends => {
            if let Err(message) = handle_friends(state, conn, msg) {
                state.send(conn, DirectoryMsg::Error { message });
            }
        }
        DirectoryMsg::SendDirectMessage { friend_pubkey, text, tag } => {
            if let Err((reason, message)) = send_direct_message(state, conn, &friend_pubkey, &text, tag, now) {
                state.send(conn, DirectoryMsg::DirectMessageRefused { friend_pubkey, tag, reason, message });
            }
        }
        DirectoryMsg::QueryDirectMessages { friend_pubkey } => {
            if let Err((reason, message)) = query_direct_messages(state, conn, friend_pubkey.as_deref()) {
                let friend_pubkey = friend_pubkey.unwrap_or_default();
                state.send(conn, DirectoryMsg::DirectMessageRefused { friend_pubkey, tag: 0, reason, message });
            }
        }
        DirectoryMsg::MarkDirectMessagesRead { friend_pubkey, up_to_id } => {
            if let Err((reason, message)) = mark_direct_messages_read(state, conn, &friend_pubkey, up_to_id) {
                state.send(conn, DirectoryMsg::DirectMessageRefused { friend_pubkey, tag: 0, reason, message });
            }
        }
        DirectoryMsg::Leaderboard { mode, faction, limit } => {
            let mut rows = state.ladder.places(mode, faction.as_deref());
            rows.truncate(limit.min(MAX_LEADERBOARD_ROWS) as usize);
            let rows = state.rows_for(conn, rows);
            state.send(conn, DirectoryMsg::LeaderboardRows { mode, faction, rows });
        }
        DirectoryMsg::Standings { name } => {
            let names = Names::new(state, conn);
            let mut rows = Vec::new();
            for (name, key) in state.meant(conn, &name).iter().take(MAX_NAMESAKES) {
                let who = Rated::new(name, key.as_deref());
                let theirs = state.ladder.standings_of(who).into_iter();
                rows.extend(theirs.map(|row| LadderStanding { name: names.shown(who), ..row }));
            }
            rows.sort_by(|a, b| b.elo.total_cmp(&a.elo));
            state.send(conn, DirectoryMsg::StandingsRows { name, rows });
        }
        DirectoryMsg::LadderSearch { mode, name, limit } => {
            let mut rows = state.ladder.found(mode, &name);
            rows.truncate(limit.min(MAX_LEADERBOARD_ROWS) as usize);
            let rows = state.rows_for(conn, rows);
            state.send(conn, DirectoryMsg::LadderSearchRows { mode, name, rows });
        }
        DirectoryMsg::MatchHistory { name, mode, limit } => {
            let ids = name.as_deref().map(|name| {
                let mut ids: BTreeSet<String> =
                    state.meant(conn, name).iter().map(|(name, key)| Rated::new(name, key.as_deref()).id()).collect();
                if ids.is_empty() {
                    // Nobody on the ladder: a result may still have the bare name.
                    ids.insert(name_key(name));
                }
                ids
            });
            let names = Names::new(state, conn);
            let mut rows = Vec::new();
            for (mut record, keys) in state.history.recent_of(ids.as_ref(), mode, limit.min(MAX_HISTORY_ROWS) as usize) {
                for (player, key) in record.players.iter_mut().zip(&keys) {
                    player.name = names.shown(Rated::new(&player.name, key.as_deref()));
                }
                rows.push(record);
            }
            state.send(conn, DirectoryMsg::MatchHistoryRows { name, mode, rows });
        }
        DirectoryMsg::RegisterRoomCode { ticket } => {
            let answer = match state.rooms.register(conn, &ticket, now) {
                Ok(code) => DirectoryMsg::RoomCodeRegistered { code },
                Err(message) => DirectoryMsg::Error { message },
            };
            state.send(conn, answer);
        }
        DirectoryMsg::ResolveRoomCode { code } => {
            let answer = match state.rooms.resolve(conn, &code, now) {
                Ok((code, ticket)) => DirectoryMsg::RoomCodeResolved { code, ticket },
                Err(message) => DirectoryMsg::Error { message },
            };
            state.send(conn, answer);
        }
        // What is in these is a player's secret key, if only encrypted: nothing of them is logged.
        DirectoryMsg::OfferDevicePairing { lookup_hex, sealed_hex } => {
            let offered = match state.verified_player(conn, "A device code") {
                Ok((owner, _)) => {
                    let from = (conn, state.conns.get(&conn).and_then(|visitor| visitor.ip));
                    state.pairing.offer(from, &owner, SealedBundle { lookup_hex: lookup_hex.clone(), sealed_hex }, now)
                }
                Err(_) => Err(DevicePairingRefusal::NotVerified),
            };
            let expires_in_secs = DEVICE_CODE_TTL.as_secs() as u32;
            state.send(conn, match offered {
                Ok(()) => DirectoryMsg::DevicePairingOffered { lookup_hex, expires_in_secs },
                Err(reason) => DirectoryMsg::DevicePairingRefused { reason },
            });
        }
        DirectoryMsg::WithdrawDevicePairing => {
            if let Some(owner) = state.pubkey_of(conn) {
                state.pairing.withdraw(&owner);
            }
        }
        DirectoryMsg::RedeemDevicePairing { lookup_hex } => {
            let from = (conn, state.conns.get(&conn).and_then(|visitor| visitor.ip));
            match state.pairing.redeem(from, &lookup_hex, now) {
                Ok((sealed_hex, offered_by)) => {
                    state.send(offered_by, DirectoryMsg::DevicePairingTaken { lookup_hex: lookup_hex.clone() });
                    state.send(conn, DirectoryMsg::DevicePairingBundle { lookup_hex, sealed_hex });
                }
                Err(reason) => state.send(conn, DirectoryMsg::DevicePairingRefused { reason }),
            }
        }
        DirectoryMsg::Ping { seq } => state.send(conn, DirectoryMsg::Pong { seq }),
        _ => state.send(
            conn,
            DirectoryMsg::Error {
                message: "the matchmaker does not take that message".into(),
            },
        ),
    }
}

/// `conn` searches alone.
fn search(
    cfg: &MatchmakerConfig,
    state: &mut State,
    conn: u64,
    wanted: &AutomatchSearch,
    extra: &SearchOptions,
    now: u64,
) {
    let name = wanted.request.name.clone();
    let searching = state.queue.conns();
    let queued = check_stats(cfg, state, &name, &wanted.request.stats_hash)
        .and_then(|()| state.check_name(conn, &name))
        .and_then(|()| state.check_matches(cfg, conn))
        .and_then(|()| wanted.options_with(extra))
        .and_then(|options| {
            let rated = options.into_iter().map(|req| state.rate(conn, req)).collect();
            state.queue.enqueue_options(conn, rated, now)
        });
    match queued {
        Ok(_) => {
            if !extra.allow_spectators {
                state.queue.forbid_spectators(conn);
            }
            state.count_in(conn, &wanted.request.client_version);
            state.use_priority(conn, &name, now);
            state.tell_queue_status(conn, now);
            state.tell_replaced(&searching, conn);
        }
        Err(message) => state.send(conn, DirectoryMsg::Error { message }),
    }
}

/// Check the answer to a challenge and register the name with the key. The client gets a new
/// challenge with every answer, in case it wants to try another name.
fn authenticate(state: &mut State, conn: u64, pubkey_hex: &str, signature_hex: &str, display_name: &str, now: u64) {
    let Some(visitor) = state.conns.get_mut(&conn) else {
        return;
    };
    let (country, ip) = (visitor.country.clone(), visitor.ip);
    let nonce = visitor.nonce.take();
    visitor.attempts = visitor.attempts.saturating_add(1);
    let signed = nonce.is_some_and(|nonce| verify_challenge(pubkey_hex, &nonce, display_name, signature_hex));
    let newcomer = signed && normalize_pubkey(pubkey_hex).is_some_and(|key| state.identities.get(&key).is_none());
    let claimed = if newcomer && !state.new_keys.allows(ip, now) {
        Err("Too many new players from your address. Try again in an hour.".to_string())
    } else if signed {
        match player_name(display_name).map(|name| state.identities.claim(pubkey_hex, &name, country.as_deref())) {
            Ok(Ok(claimed)) => {
                // A refused name put nobody into the book.
                if newcomer && claimed.is_ok() {
                    state.new_keys.spend(ip, now);
                }
                claimed
            }
            Ok(Err(err)) => {
                state.log.push(format!("player identity not saved: {err:#}"));
                Err("The server could not save your player key. Try again later.".to_string())
            }
            Err(why) => Err(why),
        }
    } else {
        Err("The signature does not fit your player key. Connect again.".to_string())
    };
    if signed {
        // The claim may also have read what `poz2-web` wrote.
        let news = state.merged != Some(state.identities.revision());
        state.settle();
        if news {
            state.recognise_players();
        }
    }
    let device = normalize_pubkey(pubkey_hex).filter(|_| signed);
    let known = device.as_deref().and_then(|key| state.identities.account_of(key)).cloned();
    // A refused name does not make the key any less proven, a withdrawn key proves nothing.
    let unknown = device.as_deref().filter(|key| state.identities.get(key).is_none());
    let account = device.as_deref().and_then(|key| state.identities.account_key_of(key)).or(unknown).map(str::to_string);
    if let Some(account) = account
        && let Some(visitor) = state.conns.get_mut(&conn)
    {
        visitor.pubkey = Some(account);
        visitor.device = device;
    }
    let (ok, message) = match &claimed {
        Ok(record) => (true, format!("Signed in as {}.", record.display_name)),
        Err(why) => (false, why.clone()),
    };
    state.send_auth_result(conn, ok, message, claimed.ok().or(known).unwrap_or_default());
    state.tell_account(conn);
    state.greet_with_messages(conn);
    state.challenge(conn);
}

/// Ranked play asks for certain stats ([`MatchmakerConfig::expected_stats_hash`]), and here is
/// the door to it. `Err` is what to tell the player.
fn check_stats(cfg: &MatchmakerConfig, state: &mut State, name: &str, stats_hash: &str) -> Result<(), String> {
    let Some(why) = ranked_stats_refusal(cfg.expected_stats_hash.as_deref(), stats_hash.trim()) else {
        return Ok(());
    };
    let hash = clean_hash(stats_hash);
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(32).collect();
    let has = if hash.is_empty() { "announced no unit stats".into() } else { format!("has unit stats {}", short_hash(&hash)) };
    state.log.push(format!("ranked refused: {name} {has}"));
    Err(why)
}

/// The party messages. `Err` is what to tell the sender.
fn handle_party(
    cfg: &MatchmakerConfig,
    state: &mut State,
    conn: u64,
    msg: DirectoryMsg,
    now: u64,
) -> Result<(), String> {
    match msg {
        DirectoryMsg::PartyCreate { name, mode, faction, client_version, stats_hash } => {
            open_party(cfg, state, conn, &PartyProfile { name, mode, faction, client_version, stats_hash })?;
        }
        DirectoryMsg::PartyJoin { code, name, faction, client_version, stats_hash } => {
            let mode = TeamSize::default();
            join_party(cfg, state, conn, &code, &PartyProfile { name, mode, faction, client_version, stats_hash })?;
        }
        DirectoryMsg::InviteToParty { target_pubkey, profile } => invite(cfg, state, conn, &target_pubkey, profile)?,
        DirectoryMsg::RespondPartyInvite { party_code, accept, profile } => {
            let code = normalize_party_code(&party_code).ok_or("that is not a party code")?;
            if !accept {
                decline_invite(state, conn, &code);
                return Ok(());
            }
            accept_invite(cfg, state, conn, &code, profile)?;
        }
        DirectoryMsg::PartyLeave => {
            state.leave_party(conn);
            state.send(conn, DirectoryMsg::PartyClosed { reason: "You left the party.".into() });
        }
        DirectoryMsg::PartyDisband => {
            let code = state.parties.code_of(conn).filter(|_| state.parties.leads(conn));
            if let Some(code) = code {
                state.stop_party_search(&code);
            }
            for member in state.parties.disband(conn)? {
                let reason = if member == conn { "You closed the party." } else { "The leader closed the party." };
                state.send(member, DirectoryMsg::PartyClosed { reason: reason.into() });
            }
        }
        DirectoryMsg::PartyKick { name } => {
            let code = state.parties.code_of(conn).filter(|_| state.parties.leads(conn));
            if let Some(code) = code {
                state.stop_party_search(&code);
            }
            let gone = state.parties.kick(conn, &name)?;
            let reason = "The leader removed you from the party.".into();
            state.send(gone, DirectoryMsg::PartyClosed { reason });
        }
        DirectoryMsg::PartyMode { mode } => state.parties.set_mode(conn, mode)?,
        DirectoryMsg::PartyFaction { faction, pool } => state.parties.set_faction(conn, &faction, &pool)?,
        DirectoryMsg::PartyBothSides { both_sides } => state.parties.set_both_sides(conn, both_sides)?,
        DirectoryMsg::PartyAltFaction { faction, pool } => {
            state.parties.set_alt_faction(conn, faction.as_deref(), &pool)?;
        }
        DirectoryMsg::PartyReady { ready } => {
            if !ready && let Some(code) = state.parties.code_of(conn) {
                state.stop_party_search(&code);
            }
            state.parties.set_ready(conn, ready)?;
        }
        DirectoryMsg::PartyQueue { vetoes } => {
            queue_party(cfg, state, conn, &vetoes, &SearchOptions::default(), AutomatchSearch::from, now)?;
        }
        DirectoryMsg::PartyQueueAi { vetoes, ai_difficulty } => {
            let wanted = |req| AutomatchRequest { vs_ai: true, ai_difficulty, ..req }.into();
            queue_party(cfg, state, conn, &vetoes, &SearchOptions::default(), wanted, now)?;
        }
        DirectoryMsg::PartySearch { vetoes, extra_modes, also_vs_ai } => {
            let options = SearchOptions::default();
            let msg = DirectoryMsg::PartySearchWith { vetoes, extra_modes, also_vs_ai, vs_ai: None, options };
            return handle_party(cfg, state, conn, msg, now);
        }
        DirectoryMsg::PartySearchWith { vetoes, extra_modes, also_vs_ai, vs_ai, options } => {
            let wanted = |req: AutomatchRequest| AutomatchSearch {
                request: match vs_ai {
                    Some(ai_difficulty) => AutomatchRequest { vs_ai: true, ai_difficulty, ..req },
                    None => req,
                },
                extra_modes: extra_modes.clone(),
                also_vs_ai,
                ..Default::default()
            };
            queue_party(cfg, state, conn, &vetoes, &options, wanted, now)?;
        }
        _ => {}
    }
    if let Some(code) = state.parties.code_of(conn) {
        state.tell_party(&code);
    }
    Ok(())
}

/// `conn` opens a party and stops searching alone. Returns the party's code.
fn open_party(cfg: &MatchmakerConfig, state: &mut State, conn: u64, who: &PartyProfile) -> Result<String, String> {
    check_stats(cfg, state, &who.name, &who.stats_hash)?;
    state.check_name(conn, &who.name)?;
    let key = state.pubkey_of(conn);
    let code = state.parties.create(conn, who, key.as_deref())?;
    state.count_in(conn, &who.client_version);
    stop_solo_search(state, conn);
    Ok(code)
}

/// `conn` joins the party `code` and stops searching alone.
fn join_party(
    cfg: &MatchmakerConfig,
    state: &mut State,
    conn: u64,
    code: &str,
    who: &PartyProfile,
) -> Result<(), String> {
    check_stats(cfg, state, &who.name, &who.stats_hash)?;
    state.check_name(conn, &who.name)?;
    let key = state.pubkey_of(conn);
    state.parties.join(conn, code, who, key.as_deref())?;
    state.count_in(conn, &who.client_version);
    stop_solo_search(state, conn);
    Ok(())
}

/// `conn` asks the player with the key `target` into its party, which is opened if there is none.
/// Nothing is opened for an invitation that cannot be sent.
fn invite(
    cfg: &MatchmakerConfig,
    state: &mut State,
    conn: u64,
    target: &str,
    mut profile: PartyProfile,
) -> Result<(), String> {
    let (from_pubkey, from_name) = state.verified_player(conn, "Inviting somebody")?;
    let target = state.player_key(target).ok_or("That is not a player key.")?;
    if target == from_pubkey {
        return Err("You cannot invite yourself.".into());
    }
    let there = state.conns_of(&target);
    if there.is_empty() {
        return Err(format!("{} is offline.", state.name_of(&target)));
    }
    let code = match state.parties.code_of(conn) {
        Some(code) => {
            let (members, queued) = state.parties.state_of(&code).unwrap_or_default();
            if state.parties.conns(&code).iter().any(|member| there.contains(member)) {
                return Err(format!("{} is in your party already.", state.name_of(&target)));
            }
            if members >= MAX_PARTY {
                return Err(format!("Your party is full ({members}/{MAX_PARTY})."));
            }
            if queued {
                return Err("Your party is in the queue. Stop the search before you invite somebody.".into());
            }
            code
        }
        None => {
            if profile.name.trim().is_empty() {
                profile.name.clone_from(&from_name);
            }
            if profile.faction.trim().is_empty() {
                profile.faction = LADDER_FACTIONS[0].to_string();
            }
            profile.mode = profile.mode.max(TeamSize::TwoVTwo);
            open_party(cfg, state, conn, &profile)?
        }
    };
    let (members, _) = state.parties.state_of(&code).unwrap_or_default();
    for conn in there {
        if let Some(visitor) = state.conns.get_mut(&conn) {
            // Parties that are gone need no answer.
            visitor.invites.retain(|code| state.parties.state_of(code).is_some());
            visitor.invites.insert(code.clone());
        }
        let msg = DirectoryMsg::PartyInviteReceived {
            party_code: code.clone(),
            from_name: from_name.clone(),
            from_pubkey: from_pubkey.clone(),
            member_count: members as u8,
            max_members: MAX_PARTY as u8,
        };
        state.send(conn, msg);
    }
    Ok(())
}

fn accept_invite(
    cfg: &MatchmakerConfig,
    state: &mut State,
    conn: u64,
    code: &str,
    mut profile: PartyProfile,
) -> Result<(), String> {
    if profile.name.trim().is_empty() {
        profile.name = state.verified_player(conn, "Joining a party without a name")?.1;
    }
    let leader = state.parties.conns(code).first().and_then(|leader| state.parties.view_for(*leader));
    if let Some(view) = leader.filter(|_| profile.faction.trim().is_empty()) {
        profile.faction.clone_from(&view.members[0].faction);
    }
    join_party(cfg, state, conn, code, &profile)?;
    if let Some(visitor) = state.conns.get_mut(&conn) {
        visitor.invites.remove(code);
    }
    Ok(())
}

/// Tell the party's leader, unless `conn` was never asked or has answered.
fn decline_invite(state: &mut State, conn: u64, code: &str) {
    let Some(visitor) = state.conns.get_mut(&conn).filter(|visitor| visitor.invites.contains(code)) else {
        return;
    };
    visitor.invites.remove(code);
    let from_name = state.pubkey_of(conn).map(|key| state.name_of(&key)).unwrap_or_default();
    if let Some(leader) = state.parties.conns(code).first() {
        state.send(*leader, DirectoryMsg::PartyInviteDeclined { from_name });
    }
}

/// The friend messages. `Err` is what to tell the sender.
fn handle_friends(state: &mut State, conn: u64, msg: DirectoryMsg) -> Result<(), String> {
    let (me, _) = state.verified_player(conn, "A friends list")?;
    match msg {
        DirectoryMsg::AddFriend { target_name } => {
            let target = friend_called(&state.identities, &me, &target_name)?;
            let now_unix = unix_now();
            let asked = state.friends.request(&me, &target, now_unix);
            match state.friends_saved(asked)?? {
                RequestOutcome::Asked => {
                    let request = state.request_view(&me, now_unix);
                    state.send_to_key(&target, &DirectoryMsg::FriendRequestReceived(request));
                    state.tell_friends(&[&me]);
                }
                RequestOutcome::Unchanged => state.tell_friends(&[&me]),
                RequestOutcome::Accepted => state.tell_friends(&[&me, &target]),
            }
        }
        DirectoryMsg::RespondFriendRequest { requester_pubkey, accept } => {
            let requester = state.player_key(&requester_pubkey).ok_or("That is not a player key.")?;
            let answered = state.friends.respond(&me, &requester, accept);
            state.friends_saved(answered)??;
            let both = [me.as_str(), &requester];
            state.tell_friends(if accept { &both } else { &both[..1] });
        }
        DirectoryMsg::RemoveFriend { pubkey_hex } => {
            let friend = state.player_key(&pubkey_hex).ok_or("That is not a player key.")?;
            let removed = state.friends.remove(&me, &friend);
            let removed = state.friends_saved(removed)?;
            if removed {
                state.messages.forget(&me, &friend);
            }
            let both = [me.as_str(), &friend];
            state.tell_friends(if removed { &both } else { &both[..1] });
        }
        _ => state.send(conn, state.friends_list(&me, &state.presence_now())),
    }
    Ok(())
}

/// The key of the player `me` means by `text`: a name that one other player holds, or a name with
/// a tag (`Ann#1234`). `Err` is what to tell them, with the names to choose from when there are
/// several. It speaks of a friend, by which clients know what the refusal is about: any other one
/// would end their search for a match.
fn friend_called(book: &IdentityStore, me: &str, text: &str) -> Result<String, String> {
    let name = player_name(text).map_err(|_| "Type the name of a player first.")?;
    // The tag comes off before a long name is cut.
    let tagged = split_tag(text).and_then(|(name, tag)| Some(format!("{}#{tag}", player_name(name).ok()?)));
    let mut found = tagged.map(|text| book.find(&text)).unwrap_or_default();
    if found.is_empty() {
        found = book.find(&name);
    }
    let others: Vec<&IdentityRecord> = found.iter().copied().filter(|r| !r.pubkey_hex.eq_ignore_ascii_case(me)).collect();
    match (&others[..], found.is_empty()) {
        ([one], _) => Ok(one.pubkey_hex.to_ascii_lowercase()),
        // The book of friends has words for this.
        ([], false) => Ok(me.to_string()),
        ([], true) => Err(format!(
            "No verified player is called \"{name}\". They have to connect to this server under that name first."
        )),
        (several, _) => {
            let all: Vec<_> = several.iter().map(|r| (r.claimed_name(), Some(r.pubkey_hex.as_str()))).collect();
            let names = tell_apart(&all);
            let more = names.len().saturating_sub(MAX_NAMESAKES);
            let more = if more > 0 { format!(" (and {more} more)") } else { String::new() };
            Err(format!(
                "{} players are called \"{name}\". Add your friend by name and tag: {}{more}.",
                names.len(),
                names[..names.len().min(MAX_NAMESAKES)].join(", ")
            ))
        }
    }
}

/// Why a direct message goes nowhere, and what to tell the sender.
type Refused = (DirectMessageRefusal, String);

/// The keys of the verified player on `conn` and of the friend they mean, and the player's name.
fn with_friend(state: &mut State, conn: u64, friend: &str) -> Result<(String, String, String), Refused> {
    let signed_in = state.verified_player(conn, "Messaging friends");
    let (me, name) = signed_in.map_err(|why| (DirectMessageRefusal::NotVerified, why))?;
    let stranger = |why: &str| (DirectMessageRefusal::NotFriends, why.to_string());
    let friend = state.player_key(friend).ok_or_else(|| stranger("That is not a player key."))?;
    if friend == me {
        return Err(stranger("You cannot send messages to yourself."));
    }
    if !state.friends.are_friends(&me, &friend) {
        return Err(stranger("You can only send messages to your friends. Add this player first."));
    }
    Ok((me, friend, name))
}

/// `conn` writes to a friend. Both see it at once, wherever they are signed in.
fn send_direct_message(state: &mut State, conn: u64, friend: &str, text: &str, tag: u64, now: u64) -> Result<(), Refused> {
    let (me, friend, name) = with_friend(state, conn, friend)?;
    let text = clean_direct_message(text)?;
    let friend_name = state.name_of(&friend);
    if state.identities.get(&friend).is_none_or(|record| record.revoked) {
        let why = format!("{friend_name} has a new player key and cannot read this. Add them as a friend again.");
        return Err((DirectMessageRefusal::Unreachable, why));
    }
    // By key: more connections do not make anybody faster. What is refused does not count.
    let limiter = state.message_limits.entry(me.clone()).or_default();
    if !limiter.allow_within(now, DIRECT_MESSAGE_BURST, DIRECT_MESSAGE_WINDOW_MS) {
        return Err((DirectMessageRefusal::TooFast, CHAT_TOO_FAST.into()));
    }
    let message = state.messages.push(&me, &friend, text, unix_now());
    let theirs = DirectoryMsg::DirectMessage {
        friend_pubkey: me.clone(),
        friend_name: name,
        message: DirectMessage { outgoing: false, ..message.clone() },
        unread: state.messages.unread(&friend, &me),
        tag: 0,
    };
    state.send_to_key(&friend, &theirs);
    let unread = state.messages.unread(&me, &friend);
    for own in state.conns_of(&me) {
        let (friend_pubkey, friend_name, message) = (friend.clone(), friend_name.clone(), message.clone());
        let tag = if own == conn { tag } else { 0 };
        state.send(own, DirectoryMsg::DirectMessage { friend_pubkey, friend_name, message, unread, tag });
    }
    Ok(())
}

fn query_direct_messages(state: &mut State, conn: u64, friend: Option<&str>) -> Result<(), Refused> {
    let answer = if let Some(friend) = friend {
        let (me, friend, _) = with_friend(state, conn, friend)?;
        let conversation = state.messages.conversation(&me, &friend, state.name_of(&friend), DIRECT_MESSAGES_KEPT);
        DirectoryMsg::DirectMessages { conversations: vec![conversation] }
    } else {
        let signed_in = state.verified_player(conn, "Messaging friends");
        let (me, _) = signed_in.map_err(|why| (DirectMessageRefusal::NotVerified, why))?;
        state.latest_messages(&me)
    };
    state.send(conn, answer);
    Ok(())
}

fn mark_direct_messages_read(state: &mut State, conn: u64, friend: &str, up_to_id: u64) -> Result<(), Refused> {
    let (me, friend, _) = with_friend(state, conn, friend)?;
    if let Some(up_to_id) = state.messages.mark_read(&me, &friend, up_to_id) {
        let unread = state.messages.unread(&me, &friend);
        state.send_to_key(&me, &DirectoryMsg::DirectMessagesRead { friend_pubkey: friend, up_to_id, unread });
    }
    Ok(())
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs())
}

/// `conn` starts the search of the party it leads. `wanted` makes a member's search out of their
/// request for the party's own queue; the armies are the party's
/// ([`AutomatchSearch::side_factions`]). `extra` is the leader's choice.
fn queue_party(
    cfg: &MatchmakerConfig,
    state: &mut State,
    conn: u64,
    vetoes: &[String],
    extra: &SearchOptions,
    wanted: impl Fn(AutomatchRequest) -> AutomatchSearch,
    now: u64,
) -> Result<(), String> {
    state.check_matches(cfg, conn)?;
    let (code, tickets) = state.parties.tickets(conn, vetoes)?;
    // The level of the AI is the same for everybody.
    let for_all = SearchOptions::default().with_ai_levels(extra.ai_levels());
    let mut rated = Vec::new();
    let mut names = Vec::new();
    for (member, own) in tickets {
        let req = own.request;
        // Somebody may have claimed the name since its bearer joined the party.
        state.check_name(member, &req.name)?;
        names.push((member, req.name.clone()));
        let search = AutomatchSearch {
            side_factions: own.side_factions,
            allied_pool: own.allied_pool,
            axis_pool: own.axis_pool,
            ..wanted(req)
        };
        // Like the other vetoes, those per queue count once, for the leader.
        let options = if member == conn { search.options_with(extra)? } else { search.options_with(&for_all)? };
        for option in options {
            let (req, elo) = state.rate(member, option);
            rated.push((member, req, elo));
        }
    }
    let searching = state.queue.conns();
    state.queue.enqueue_party(&code, rated, now)?;
    state.tell_replaced(&searching, conn);
    if !extra.allow_spectators {
        state.queue.forbid_spectators(conn);
    }
    state.parties.set_queued(&code, true, false);
    for (member, name) in &names {
        state.use_priority(*member, name, now);
    }
    for (member, _) in names {
        state.tell_queue_status(member, now);
    }
    Ok(())
}

/// Whoever gets into a party stops searching alone.
fn stop_solo_search(state: &mut State, conn: u64) {
    if state.queue.cancel(conn) {
        state.send(conn, DirectoryMsg::QueueLeft);
    }
}

fn clock_loop(shared: Arc<Shared>) {
    while !shared.stop.load(Ordering::SeqCst) {
        let now = shared.now_ms();
        {
            let mut state = shared.lock();
            tick(&shared.cfg, &mut state, now);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// Write out the book of direct messages whenever it has changed. This has a thread of its own, so
/// that nobody waits for the disk.
fn save_loop(shared: Arc<Shared>) {
    let mut next = Instant::now();
    while !shared.stop.load(Ordering::SeqCst) {
        if Instant::now() >= next && save_messages(&shared) {
            next = Instant::now() + SAVE_MESSAGES_EVERY;
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// `false` when there was nothing to write.
fn save_messages(shared: &Shared) -> bool {
    let Some(unsaved) = shared.lock().messages.take_unsaved() else {
        return false;
    };
    let trouble = unsaved.write().err().map(|err| format!("{err:#}"));
    let mut state = shared.lock();
    if let Some(why) = &trouble {
        state.messages.not_saved();
        if trouble != state.message_trouble {
            state.log.push(format!("direct messages not saved: {why}"));
        }
    }
    state.message_trouble = trouble;
    true
}

fn tick(cfg: &MatchmakerConfig, state: &mut State, now: u64) {
    let pairings = if state.matches.len() < MAX_MATCHES { state.queue.try_match(now) } else { Vec::new() };
    for pairing in pairings {
        let parties: Vec<String> = pairing.party_tags().into_keys().collect();
        open_automatch(cfg, state, pairing, now);
        for code in parties {
            state.parties.set_queued(&code, false, true);
            state.tell_party(&code);
        }
    }
    if now.saturating_sub(state.last_status_ms) >= 1_000 {
        state.last_status_ms = now;
        if now.saturating_sub(state.last_probe_ms) >= PROBE_EVERY_MS {
            state.last_probe_ms = now;
            for conn in state.conns.keys() {
                state.send(*conn, DirectoryMsg::Pong { seq: 0 });
            }
        }
        state.refresh_identities();
        state.rooms.expire(now);
        state.pairing.expire(now);
        state.let_down.retain(|_, until| now < *until);
        state.message_limits.retain(|_, sent| sent.count_within(now, DIRECT_MESSAGE_WINDOW_MS) > 0);
        for conn in state.queue.conns() {
            state.tell_queue_status(conn, now);
        }
        state.tell_pulse();
        state.tell_presence();
    }
    let mut results = Vec::new();
    let mut called_off = Vec::new();
    for (i, live) in state.matches.iter_mut().enumerate() {
        for event in live.server.poll_events() {
            match event {
                ServerEvent::MatchStarted { .. } => live.started = true,
                ServerEvent::MatchFinished { winning_team } if live.finished_ms.is_none() => {
                    live.finished_ms = Some(now);
                    results.push((i, winning_team, live.server.current_tick()));
                }
                ServerEvent::AutomatchDodged { dodgers, dodger_keys, reached, .. } if live.called_off_ms.is_none() => {
                    live.called_off_ms = Some(now);
                    let (room_id, port) = (room_id_of(live.server.session_id()), live.server.local_addr().port());
                    let dodgers = dodgers.into_iter().zip(dodger_keys).collect();
                    called_off.push(CalledOff { pairing: live.pairing.clone(), dodgers, reached, room_id, port });
                }
                _ => {}
            }
        }
    }
    for news in called_off {
        call_off(state, &news, now);
    }
    for (i, winning_team, ticks) in results {
        let live = &state.matches[i];
        let (mode, players) = (live.pairing.mode, live.players.clone());
        let (pairing, id) = (live.pairing.clone(), room_id_of(live.server.session_id()));
        if let Some(metrics) = &state.metrics {
            metrics.match_completed(if pairing.ai_difficulty.is_some() { AUTOMATCH_VS_AI } else { AUTOMATCH }, mode);
        }
        if let Some(level) = pairing.ai_difficulty {
            let won = if winning_team == 0 { "won" } else { "lost" };
            state.log.push(format!("automatch {} against AI level {level} finished: the players {won}", mode.label()));
            continue;
        }
        let tags = pairing.party_tags();
        let sides = pairing.teams.each_ref().map(|side| -> Vec<RatedPlayer> {
            side.iter()
                .map(|p| RatedPlayer {
                    name: p.name.clone(),
                    faction: p.faction.clone(),
                    party: p.party.as_ref().and_then(|code| tags.get(code)).copied(),
                    imported_elo: state.imported_elo(p.who()),
                    pubkey_hex: p.pubkey_hex.clone(),
                })
                .collect()
        });
        match state.ladder.apply_rated(mode, [&sides[0], &sides[1]], winning_team) {
            Ok(changes) => {
                state.log.push(format!(
                    "automatch {} finished: team {} won; ladder saved ({} rows changed)",
                    mode.label(),
                    winning_team + 1,
                    changes.len()
                ));
                let hz = match cfg.session_template.tick_hz {
                    0 => poz2_sim::SIM_TICK_HZ,
                    hz => hz,
                };
                let record = MatchRecord {
                    id,
                    mode,
                    map: pairing.map.clone(),
                    duration_secs: (ticks / u64::from(hz)).min(u64::from(u32::MAX)) as u32,
                    winning_team,
                    ended_unix: unix_now(),
                    players: history_players(&pairing, &changes),
                };
                let keys = pairing.players().map(|p| p.pubkey_hex.clone()).collect();
                if let Err(err) = state.history.push_with_keys(record, keys) {
                    state.log.push(format!("match history save failed: {err:#}"));
                }
                state.settle();
                for (_, conn) in &players {
                    let mut changes = changes.clone();
                    for (change, name) in changes.iter_mut().zip(names_in(&pairing, *conn)) {
                        change.name = name;
                    }
                    state.send(*conn, DirectoryMsg::LadderUpdate(changes));
                }
            }
            Err(err) => state.log.push(format!("ladder save failed: {err:#}")),
        }
    }
    // The session gives up by itself; this is for one that somehow does not.
    let join_timeout = cfg.join_timeout_ms.saturating_add(cfg.automatch_countdown_ms).saturating_add(10_000);
    let linger = cfg.finished_linger_ms;
    let mut retired = Vec::new();
    // A moment without anybody connected (a shared line that blips) must not end a match.
    let empty_grace = cfg.session_template.grace_ms.saturating_mul(4).max(ABANDONED_MS);
    state.matches.retain_mut(|live| {
        let lobby = live.server.lobby();
        let nobody_left = lobby
            .seats
            .iter()
            .all(|s| !matches!(s.status, SeatStatus::Connected | SeatStatus::Resyncing));
        if !nobody_left {
            live.empty_since_ms = None;
        } else if live.started && live.empty_since_ms.is_none() {
            live.empty_since_ms = Some(now);
        }
        // Spectators run behind: they have yet to see how it ended.
        let still_watched = !lobby.spectators.is_empty() && live.server.broadcast_info().draining;
        let keep = if let Some(since) = live.called_off_ms {
            now.saturating_sub(since) < CALLED_OFF_MS
        } else if let Some(done) = live.finished_ms {
            still_watched
                || now.saturating_sub(done) < linger && !(nobody_left && lobby.phase == SessionPhase::Finished)
        } else if !live.started {
            now.saturating_sub(live.created_ms) < join_timeout
        } else {
            live.empty_since_ms.is_none_or(|since| now.saturating_sub(since) < empty_grace)
        };
        if !keep && !live.started && live.called_off_ms.is_none() {
            retired.push((live.players.clone(), room_id_of(live.server.session_id())));
        }
        keep
    });
    for (players, room_id) in retired {
        for (_, conn) in players {
            state.send(
                conn,
                DirectoryMsg::MatchAborted {
                    reason: "The match was called off: not every player joined in time.".into(),
                    dodgers: Vec::new(),
                    priority_requeue: false,
                    room_id: room_id.clone(),
                },
            );
        }
    }
}

/// A match that was made and does not take place.
struct CalledOff {
    pairing: AutomatchPairing,
    /// Who left the room or never came: the name, and the key if they had proved one.
    dodgers: Vec<(String, Option<String>)>,
    /// Somebody got into the room.
    reached: bool,
    room_id: String,
    port: u16,
}

/// Tell the players of a match that it does not take place. The dodgers pay with Elo; everybody
/// else goes back to the front of the queue. When nobody reached the room at all, it was the
/// server's port that kept them out and nobody is a dodger.
fn call_off(state: &mut State, news: &CalledOff, now: u64) {
    let CalledOff { pairing, dodgers, reached, room_id, port } = news;
    if !reached && !dodgers.is_empty() {
        let mode = pairing.mode.label();
        state.log.push(format!("automatch {mode} called off: nobody reached the room on port {port}; is it open?"));
        for p in pairing.players() {
            // Searching on by itself would go round in circles for as long as the port is shut.
            state.let_down.insert(p.who().id(), now + PRIORITY_KEPT_MS);
            let msg = DirectoryMsg::MatchAborted {
                reason: UNREACHED.into(),
                dodgers: Vec::new(),
                priority_requeue: false,
                room_id: room_id.clone(),
            };
            state.send(p.conn, msg);
        }
        return;
    }
    let dodged = |p: &QueuedPlayer| dodgers.iter().any(|(name, key)| Rated::new(name, key.as_deref()).id() == p.who().id());
    // As the player on `conn` knows them.
    let dodgers_for = |conn: u64| -> Vec<String> {
        pairing.players().zip(names_in(pairing, conn)).filter(|(p, _)| dodged(p)).map(|(_, name)| name).collect()
    };
    let who = dodgers.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ");
    state.log.push(match dodgers[..] {
        [] => format!("automatch {} called off", pairing.mode.label()),
        _ => format!("automatch {} called off: {who} left or did not join", pairing.mode.label()),
    });
    for p in pairing.players().filter(|p| dodged(p)) {
        let mut reason = "You left a matched game before it started.".to_string();
        if pairing.ai_difficulty.is_none() {
            let imported = state.imported_elo(p.who());
            let key = LadderKey::of(p.who(), &p.faction, pairing.mode);
            match state.ladder.apply_dodge_penalty(&key, imported) {
                Ok((old, new)) => {
                    reason += &format!(" It cost you {:.0} Elo.", old - new);
                    state.log.push(format!("dodge: {} went from {old:.0} to {new:.0} Elo", p.name));
                }
                Err(err) => state.log.push(format!("ladder save failed: {err:#}")),
            }
        }
        let (dodgers, room_id) = (dodgers_for(p.conn), room_id.clone());
        state.send(p.conn, DirectoryMsg::MatchAborted { reason, dodgers, priority_requeue: false, room_id });
    }
    let stayers: Vec<&QueuedPlayer> = pairing.players().filter(|p| !dodged(p)).collect();
    // Nobody left: the players' builds differ, and searching again would end the same way.
    let priority_requeue = !dodgers.is_empty();
    for p in &stayers {
        let (dodgers, room_id) = (dodgers_for(p.conn), room_id.clone());
        let reason = if priority_requeue {
            let who = dodgers.join(", ");
            format!("{who} left or did not join. You keep your Elo and your place at the front of the queue.")
        } else {
            "The match was called off: the players run different POZ2 builds.".to_string()
        };
        state.send(p.conn, DirectoryMsg::MatchAborted { reason, dodgers, priority_requeue, room_id });
    }
    if !priority_requeue {
        return;
    }
    // Whoever is still around searches again at once, a party only as a whole.
    let mut groups: Vec<Vec<QueuedPlayer>> = Vec::new();
    for p in stayers {
        match groups.iter_mut().find(|g| p.party.is_some() && g[0].party == p.party) {
            Some(group) => group.push(p.clone()),
            None => groups.push(vec![p.clone()]),
        }
    }
    for group in groups {
        if requeue(state, pairing, &group, now) {
            for p in &group {
                state.tell_queue_status(p.conn, now);
            }
        } else {
            for p in &group {
                state.let_down.insert(p.who().id(), now + PRIORITY_KEPT_MS);
            }
        }
        if let Some(code) = &group[0].party {
            state.tell_party(code);
        }
    }
}

/// Put one player or one whole party of `pairing` back into every queue they waited in, if they
/// are as they were.
fn requeue(state: &mut State, pairing: &AutomatchPairing, group: &[QueuedPlayer], now: u64) -> bool {
    let conns: Vec<u64> = group.iter().map(|p| p.conn).collect();
    if !conns.iter().all(|conn| state.conns.contains_key(conn)) {
        return false;
    }
    let tickets = pairing.tickets.iter().filter(|t| conns.contains(&t.conn)).cloned().collect();
    let back = match &group[0].party {
        Some(code) => {
            if !state.parties.resume_search(code, &conns) {
                return false;
            }
            let back = state.queue.requeue(tickets).is_ok();
            if !back {
                state.parties.set_queued(code, false, true);
            }
            back
        }
        // Somebody who joined a party meanwhile searches with it.
        None => state.parties.code_of(conns[0]).is_none() && state.queue.requeue(tickets).is_ok(),
    };
    if back {
        state.queue.restart_ai_wait(conns[0], now);
    }
    back
}

/// The seats of a match: the matched players with their cards, and the AI in every other one.
fn seats(state: &State, pairing: &AutomatchPairing) -> Vec<ReservedSeat> {
    let tags = pairing.party_tags();
    let mut seats = Vec::new();
    for (team, players) in pairing.teams.iter().enumerate() {
        for p in players {
            let identity = state.identity(p.who());
            // One army's record would tell the other team which army it is.
            let mut card = state.ladder.player_card(p.who(), pairing.mode, None, identity);
            card.party_tag = p.party.as_ref().and_then(|code| tags.get(code)).copied();
            // The card has the Steam account's country when there is one.
            if let Some(country) = state.conns.get(&p.conn).and_then(|visitor| visitor.country.as_deref()) {
                card.country_code = Some(identity.map_or(country, |record| record.country_or(country)).to_string());
            }
            seats.push(ReservedSeat {
                name: p.name.clone(),
                team: team as u8,
                faction_code: p.faction.clone(),
                pubkey_hex: p.pubkey_hex.clone(),
                device_keys: p
                    .pubkey_hex
                    .as_deref()
                    .and_then(|key| state.identities.get(key))
                    .map_or_else(Vec::new, IdentityRecord::device_keys),
                card: Some(card),
                client_version: p.client_version.clone(),
                ai_difficulty: None,
            });
        }
    }
    let Some(level) = pairing.ai_difficulty else {
        return seats;
    };
    let players_allied = pairing.teams[0].first().is_none_or(|p| p.allied);
    let mut n = 0;
    for (team, players) in pairing.teams.iter().enumerate() {
        let allied = players_allied == (team == 0);
        let armies: Vec<&str> =
            LADDER_FACTIONS.into_iter().filter(|army| faction_is_allied(army) == Some(allied)).collect();
        for _ in players.len()..pairing.mode.per_team() {
            let army = armies[(pairing.seed.rotate_right(8 * n) % armies.len() as u64) as usize];
            n += 1;
            seats.push(ReservedSeat {
                name: format!("CPU {n}"),
                team: team as u8,
                faction_code: army.to_string(),
                ai_difficulty: Some(level),
                ..Default::default()
            });
        }
    }
    seats
}

fn open_automatch(cfg: &MatchmakerConfig, state: &mut State, pairing: AutomatchPairing, now: u64) {
    let seats = seats(state, &pairing);
    let roster = [0u8, 1].map(|team| -> Vec<(String, String)> {
        let side = seats.iter().filter(|seat| seat.team == team);
        side.map(|seat| (seat.name.clone(), seat.faction_code.clone())).collect()
    });
    let plan = AutomatchPlan {
        map: pairing.map.clone(),
        seats,
        countdown_ms: cfg.automatch_countdown_ms,
        join_timeout_ms: cfg.join_timeout_ms,
        vs_ai: pairing.ai_difficulty.is_some(),
        ai_difficulty: pairing.ai_difficulty.unwrap_or(poz2_sim::AiLevel::DEFAULT),
    };
    let mut rules = cfg.session_template.rules.clone();
    if cfg.automatch_countdown_ms > 0 {
        // There is time to pick starts.
        rules = rules.with_team_pick();
    }
    // One player who does not want to be watched is enough. A server may also allow no spectators at
    // all, but it cannot show a ranked match as it happens.
    let watched = pairing.allows_spectators() && cfg.session_template.spectator_policy != SpectatorPolicy::Disabled;
    let session = SessionConfig {
        team_size: pairing.mode,
        spectator_policy: if watched { SpectatorPolicy::Delayed2m } else { SpectatorPolicy::Disabled },
        automatch: Some(plan),
        rules,
        save_replays: cfg.session_template.save_replays && cfg.data_dir.is_some(),
        data_dir: cfg.data_dir.clone(),
        expected_stats_hash: cfg.expected_stats_hash.clone(),
        ..cfg.session_template.clone()
    };
    let server = match bind_session(cfg, state.hub.as_ref(), session) {
        Ok(server) => server,
        Err(err) => {
            state.log.push(format!("automatch session failed to open: {err:#}"));
            for p in pairing.teams.iter().flatten() {
                state.send(
                    p.conn,
                    DirectoryMsg::Error {
                        message: "the server could not open the match; queue again".into(),
                    },
                );
            }
            return;
        }
    };
    let port = server.local_addr().port();
    let room_id = room_id_of(server.session_id());
    let team_elo = [pairing.mean_elo(0), pairing.mean_elo(1)];
    let mut players = Vec::new();
    for (team, side) in pairing.teams.iter().enumerate() {
        for p in side {
            players.push((p.name.clone(), p.conn));
            let mut roster = roster.clone();
            let known = names_in(&pairing, p.conn);
            let (ours, theirs) = known.split_at(pairing.teams[0].len());
            for (side, names) in roster.iter_mut().zip([ours, theirs]) {
                side.iter_mut().zip(names).for_each(|((shown, _), name)| shown.clone_from(name));
            }
            state.send(
                p.conn,
                DirectoryMsg::MatchFound {
                    room_id: room_id.clone(),
                    mode: pairing.mode,
                    map: pairing.map.clone(),
                    port,
                    team: team as u8,
                    roster,
                    team_elo,
                    rated: pairing.ai_difficulty.is_none(),
                },
            );
        }
    }
    state.log.push(format!(
        "automatch {} made on {} (port {port}): {} vs {}",
        pairing.mode.label(),
        pairing.map,
        names(&roster[0]),
        names(&roster[1])
    ));
    let mut from = players.iter().map(|(_, conn)| state.conns.get(conn)?.ip);
    let first = from.next().flatten();
    let all_from = first.filter(|_| from.all(|ip| ip == first));
    state.matches.push(LiveAutomatch {
        server,
        pairing,
        players,
        all_from,
        created_ms: now,
        started: false,
        called_off_ms: None,
        finished_ms: None,
        empty_since_ms: None,
    });
}

/// Everyone who played, team 0 first, with what the match did to their rating. `changes` is in
/// the pairing's order.
fn history_players(pairing: &AutomatchPairing, changes: &[LadderChange]) -> Vec<MatchPlayer> {
    let players = pairing.teams.iter().enumerate().flat_map(|(team, side)| side.iter().map(move |p| (team, p)));
    players
        .zip(changes)
        .map(|((team, p), change)| MatchPlayer {
            name: change.name.clone(),
            faction: change.faction.clone(),
            team: team as u8,
            old_elo: change.old_elo,
            new_elo: change.new_elo,
            party: p.party.is_some(),
        })
        .collect()
}

fn names(side: &[(String, String)]) -> String {
    side.iter().map(|(n, f)| format!("{n} ({})", crate::ladder::faction_label(f))).collect::<Vec<_>>().join(", ")
}

fn bind_session(cfg: &MatchmakerConfig, hub: Option<&SessionHub>, session: SessionConfig) -> anyhow::Result<GameServer> {
    let elo = PrivateEloStore::in_memory();
    match (cfg.session_ports, hub) {
        (None, Some(hub)) => hub.open(session, elo),
        (None, None) => GameServer::bind(&format!("{}:0", cfg.session_host), session, elo),
        (Some((lo, hi)), _) => {
            let mut last = anyhow!("no session port free in {lo}-{hi}");
            for port in lo..=hi {
                match TcpListener::bind(format!("{}:{port}", cfg.session_host)) {
                    Ok(listener) => return GameServer::from_listener(listener, session, elo, None),
                    Err(err) => last = err.into(),
                }
            }
            Err(last)
        }
    }
}

// ---------------------------------------------------------------------------------------
// Client side
// ---------------------------------------------------------------------------------------

fn dial(addr: &str, timeout: Duration) -> anyhow::Result<TcpStream> {
    let targets: Vec<SocketAddr> = addr
        .to_socket_addrs()
        .with_context(|| format!("resolve {addr}"))?
        .collect();
    let mut last = anyhow!("{addr} did not resolve");
    for target in targets {
        match TcpStream::connect_timeout(&target, timeout) {
            Ok(stream) => return Ok(stream),
            Err(err) => last = anyhow!("connect {target}: {err}"),
        }
    }
    Err(last)
}

/// A connection to a matchmaker, read on a background thread.
#[must_use]
pub struct DirectoryClient {
    addr: String,
    stop: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    writer: Mutex<TcpStream>,
    incoming: Mutex<Receiver<DirectoryMsg>>,
    reader: Option<JoinHandle<()>>,
}

impl DirectoryClient {
    pub fn connect(addr: &str, timeout: Duration) -> anyhow::Result<Self> {
        let stream = dial(addr, timeout)?;
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(Duration::from_secs(3)))?;
        let mut reader = stream.try_clone()?;
        reader.set_read_timeout(Some(Duration::from_millis(100)))?;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let connected = Arc::new(AtomicBool::new(true));
        let (t_stop, t_connected) = (Arc::clone(&stop), Arc::clone(&connected));
        let handle = thread::Builder::new()
            .name("poz2-directory-read".into())
            .spawn(move || {
                let mut dec = FrameBuf::new();
                while !t_stop.load(Ordering::SeqCst) {
                    match pump(&mut reader, &mut dec) {
                        Ok(Some(frames)) => {
                            for frame in frames {
                                if let Ok(NetMessage::Directory(msg)) = from_payload(&frame)
                                    && tx.send(msg).is_err()
                                {
                                    break;
                                }
                            }
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
                t_connected.store(false, Ordering::SeqCst);
            })
            .context("spawn directory reader")?;
        Ok(Self {
            addr: addr.to_string(),
            stop,
            connected,
            writer: Mutex::new(stream),
            incoming: Mutex::new(rx),
            reader: Some(handle),
        })
    }

    pub fn addr(&self) -> &str {
        &self.addr
    }

    pub fn send(&self, msg: DirectoryMsg) -> anyhow::Result<()> {
        let payload = to_payload(&NetMessage::Directory(msg))?;
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        write_frame(&mut *writer, &payload).context("send to matchmaker")
    }

    /// Answer [`DirectoryMsg::AuthChallenge`] as `display_name`.
    pub fn answer_challenge(
        &self,
        identity: &PlayerIdentity,
        nonce_hex: &str,
        display_name: &str,
    ) -> anyhow::Result<()> {
        self.send(DirectoryMsg::AuthProof {
            pubkey_hex: identity.pubkey_hex(),
            signature_hex: identity.sign_challenge(nonce_hex, display_name),
            display_name: display_name.to_string(),
            client_version: poz2_version::wire_version(),
        })
    }

    /// Write `text` to a friend ([`DirectoryMsg::SendDirectMessage`]). [`Self::poll`] has the
    /// answer, with the same `tag`.
    pub fn send_direct_message(&self, friend_pubkey: &str, text: &str, tag: u64) -> anyhow::Result<()> {
        self.send(DirectoryMsg::SendDirectMessage { friend_pubkey: friend_pubkey.into(), text: text.into(), tag })
    }

    /// Ask for the messages with one friend, or for the latest of all of them.
    pub fn query_direct_messages(&self, friend_pubkey: Option<&str>) -> anyhow::Result<()> {
        self.send(DirectoryMsg::QueryDirectMessages { friend_pubkey: friend_pubkey.map(str::to_string) })
    }

    /// The player has seen the friend's messages up to the one with this id.
    pub fn mark_direct_messages_read(&self, friend_pubkey: &str, up_to_id: u64) -> anyhow::Result<()> {
        self.send(DirectoryMsg::MarkDirectMessagesRead { friend_pubkey: friend_pubkey.into(), up_to_id })
    }

    /// Everything received since the last call (never blocks).
    pub fn poll(&self) -> Vec<DirectoryMsg> {
        let rx = self.incoming.lock().unwrap_or_else(|e| e.into_inner());
        rx.try_iter().collect()
    }

    /// Wait up to `timeout` for a message `pred` accepts; others are returned in `skipped`.
    pub fn wait_for(
        &self,
        timeout: Duration,
        skipped: &mut Vec<DirectoryMsg>,
        pred: impl Fn(&DirectoryMsg) -> bool,
    ) -> Option<DirectoryMsg> {
        let start = Instant::now();
        loop {
            if let Some(i) = skipped.iter().position(&pred) {
                return Some(skipped.remove(i));
            }
            if start.elapsed() > timeout {
                return None;
            }
            let more = self.poll();
            if more.is_empty() {
                thread::sleep(Duration::from_millis(5));
            }
            skipped.extend(more);
        }
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }
}

impl Drop for DirectoryClient {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(w) = self.writer.lock() {
            let _ = w.shutdown(Shutdown::Both);
        }
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
    }
}

/// One browser query: the server's info, its matches and the round trip in ms.
pub fn query_matches(addr: &str, timeout: Duration) -> anyhow::Result<(ServerInfo, Vec<MatchListing>, u32)> {
    let client = DirectoryClient::connect(addr, timeout)?;
    let started = Instant::now();
    client.send(DirectoryMsg::Ping { seq: 1 })?;
    client.send(DirectoryMsg::ListMatches)?;
    let mut rest = Vec::new();
    let pong = client.wait_for(timeout, &mut rest, |m| matches!(m, DirectoryMsg::Pong { seq: 1 }));
    let ping_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
    if pong.is_none() {
        return Err(anyhow!("{addr} did not answer"));
    }
    match client.wait_for(timeout, &mut rest, |m| {
        matches!(m, DirectoryMsg::MatchList { .. } | DirectoryMsg::Error { .. })
    }) {
        Some(DirectoryMsg::MatchList { server, matches }) => Ok((server, matches, ping_ms)),
        Some(DirectoryMsg::Error { message }) => Err(anyhow!(message)),
        _ => Err(anyhow!("{addr} sent no match list")),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: Duration = Duration::from_secs(20);

    fn matchmaker() -> MatchmakerServer {
        matchmaker_with(MatchmakerConfig::default())
    }

    /// A matchmaker for tests with the limits of `limits`.
    fn matchmaker_with(limits: MatchmakerConfig) -> MatchmakerServer {
        let automatch = AutomatchConfig { vs_ai_fill_ms: 0, ..AutomatchConfig::default() };
        let session_template = SessionConfig { tick_hz: 0, ..SessionConfig::default() };
        let cfg = MatchmakerConfig {
            automatch,
            session_template,
            session_host: "127.0.0.1".into(),
            data_dir: None,
            ..limits
        };
        MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
    }

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([203, 0, 113, last])
    }

    /// A client that seems to call from `ip`.
    fn client_from(mm: &MatchmakerServer, ip: IpAddr) -> DirectoryClient {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = DirectoryClient::connect(&door.local_addr().unwrap().to_string(), WAIT).unwrap();
        attach(&mm.shared, door.accept().unwrap().0, ip, None).unwrap();
        client
    }

    #[track_caller]
    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[track_caller]
    fn answer(client: &DirectoryClient, pred: impl Fn(&DirectoryMsg) -> bool) -> DirectoryMsg {
        client.wait_for(WAIT, &mut Vec::new(), pred).expect("an answer")
    }

    /// A stranger who opened every connection the server has used to lock everybody else out.
    #[test]
    fn one_address_cannot_take_every_connection() {
        const MOST: usize = 4;
        let mm = matchmaker_with(MatchmakerConfig { connections_per_address: MOST, ..Default::default() });
        let mut crowd: Vec<DirectoryClient> = (0..MOST).map(|_| client_from(&mm, ip(1))).collect();
        let one_more = client_from(&mm, ip(1));
        until("the one too many to be hung up on", || !one_more.is_connected());
        assert!(crowd.iter().all(DirectoryClient::is_connected));
        // Whoever runs the server can find out why nobody more gets in.
        assert!(mm.poll_log().iter().any(|line| line.contains("--connections-per-address")));
        let other = client_from(&mm, ip(2));
        other.send(DirectoryMsg::Ping { seq: 7 }).unwrap();
        answer(&other, |msg| *msg == DirectoryMsg::Pong { seq: 7 });
        crowd.pop();
        until("the free place", || mm.shared.lock().conns.len() == MOST);
        let again = client_from(&mm, ip(1));
        answer(&again, |msg| matches!(msg, DirectoryMsg::AuthChallenge { .. }));
    }

    /// Every match against the AI is a room with threads of its own, and one player can ask for
    /// any number of them.
    #[test]
    fn one_address_cannot_have_matches_made_without_end() {
        const MOST: usize = 3;
        let mm = matchmaker_with(MatchmakerConfig { matches_per_address: MOST, ..Default::default() });
        let client = client_from(&mm, ip(1));
        let search = |name: &str| search(name, "soviet", true);
        for n in 0..MOST {
            client.send(search(&format!("Ann {n}"))).unwrap();
            client.send(DirectoryMsg::LaunchVsAi).unwrap();
            answer(&client, |msg| matches!(msg, DirectoryMsg::MatchFound { .. }));
        }
        client.send(search("Ann")).unwrap();
        let refused = answer(&client, |msg| matches!(msg, DirectoryMsg::Error { .. } | DirectoryMsg::MatchFound { .. }));
        assert!(matches!(&refused, DirectoryMsg::Error { message } if message.contains("still open")), "{refused:?}");
        let other = client_from(&mm, ip(2));
        other.send(search("Bob")).unwrap();
        other.send(DirectoryMsg::LaunchVsAi).unwrap();
        answer(&other, |msg| matches!(msg, DirectoryMsg::MatchFound { .. }));
    }

    /// Players behind one address who play against the rest of the world use nothing up: every such
    /// match has somebody from elsewhere in it.
    #[test]
    fn matches_against_others_do_not_count_for_an_address() {
        let mm = matchmaker_with(MatchmakerConfig { matches_per_address: 1, ..Default::default() });
        let (home, away) = (client_from(&mm, ip(1)), client_from(&mm, ip(2)));
        for n in 0..3 {
            home.send(search(&format!("Ann {n}"), "soviet", false)).unwrap();
            away.send(search(&format!("Bob {n}"), "okw", false)).unwrap();
            for client in [&home, &away] {
                let got = answer(client, |msg| matches!(msg, DirectoryMsg::Error { .. } | DirectoryMsg::MatchFound { .. }));
                assert!(matches!(got, DirectoryMsg::MatchFound { .. }), "match {n}: {got:?}");
            }
        }
        // Two who meet each other from one address could go on for ever.
        let neighbour = client_from(&mm, ip(1));
        home.send(search("Ann", "soviet", false)).unwrap();
        neighbour.send(search("Cid", "okw", false)).unwrap();
        answer(&home, |msg| matches!(msg, DirectoryMsg::MatchFound { .. }));
        home.send(search("Ann", "soviet", false)).unwrap();
        answer(&home, |msg| matches!(msg, DirectoryMsg::Error { message } if message.contains("still open")));
    }

    /// Behind a relay everybody has the relay's address.
    #[test]
    fn a_server_can_do_without_limits_per_address() {
        let mm = matchmaker_with(MatchmakerConfig {
            connections_per_address: 0,
            matches_per_address: 0,
            new_players_per_address: 0,
            ..Default::default()
        });
        for n in 0..3 {
            let client = client_from(&mm, ip(1));
            assert!(sign_in(&client, &PlayerIdentity::generate().unwrap(), &format!("Ann {n}")).0);
            client.send(search(&format!("Ann {n}"), "soviet", true)).unwrap();
            client.send(DirectoryMsg::LaunchVsAi).unwrap();
            answer(&client, |msg| matches!(msg, DirectoryMsg::MatchFound { .. }));
        }
    }

    fn search(name: &str, army: &str, vs_ai: bool) -> DirectoryMsg {
        DirectoryMsg::QueueAutomatch(AutomatchRequest {
            name: name.into(),
            mode: TeamSize::OneVOne,
            faction: army.into(),
            vetoes: Vec::new(),
            client_version: poz2_version::wire_version(),
            stats_hash: String::new(),
            vs_ai,
            ai_difficulty: 1,
            ..Default::default()
        })
    }

    /// Answer the open challenge: whether the server signed `client` in, and what it said.
    fn sign_in(client: &DirectoryClient, key: &PlayerIdentity, name: &str) -> (bool, String) {
        let DirectoryMsg::AuthChallenge { nonce_hex } =
            answer(client, |msg| matches!(msg, DirectoryMsg::AuthChallenge { .. }))
        else {
            unreachable!()
        };
        client.answer_challenge(key, &nonce_hex, name).unwrap();
        match answer(client, |msg| matches!(msg, DirectoryMsg::AuthResult { .. })) {
            DirectoryMsg::AuthResult { ok, message, .. } => (ok, message),
            _ => unreachable!(),
        }
    }

    /// Only a key that is kept counts. Everybody's first try is under the default name.
    #[test]
    fn a_refused_name_costs_an_address_nothing() {
        let mm = matchmaker_with(MatchmakerConfig { new_players_per_address: 1, ..Default::default() });
        let key = PlayerIdentity::generate().unwrap();
        for _ in 0..3 {
            let (ok, message) = sign_in(&client_from(&mm, ip(1)), &key, "Commander");
            assert!(!ok && message.contains("everybody starts with"), "{message}");
        }
        let (ok, message) = sign_in(&client_from(&mm, ip(1)), &key, "Ann");
        assert!(ok, "{message}");
        let (ok, message) = sign_in(&client_from(&mm, ip(1)), &PlayerIdentity::generate().unwrap(), "Bob");
        assert!(!ok && message.contains("new players from your address"), "{message}");
    }

    #[test]
    fn one_address_cannot_fill_the_book_of_players() {
        const MOST: usize = 5;
        let mm = matchmaker_with(MatchmakerConfig { new_players_per_address: MOST as u32, ..Default::default() });
        let keys: Vec<PlayerIdentity> = (0..=MOST).map(|_| PlayerIdentity::generate().unwrap()).collect();
        for (n, key) in keys.iter().enumerate() {
            let (ok, message) = sign_in(&client_from(&mm, ip(1)), key, &format!("Ann {n}"));
            assert_eq!(ok, n < MOST, "player {n}: {message}");
        }
        // A known player is no new one, and other addresses are not affected.
        assert!(sign_in(&client_from(&mm, ip(1)), &keys[0], "Ann 0").0);
        assert!(sign_in(&client_from(&mm, ip(2)), keys.last().unwrap(), "Bob").0);
    }

    /// Answers are up to a hundred times longer than the question.
    #[test]
    fn a_flood_of_questions_is_answered_at_a_walk() {
        const ASKED: usize = 2_000;
        let mm = matchmaker();
        let pest = client_from(&mm, ip(1));
        let start = Instant::now();
        for _ in 0..ASKED {
            pest.send(DirectoryMsg::ListMatches).unwrap();
        }
        thread::sleep(Duration::from_millis(500));
        let answers = pest.poll().iter().filter(|msg| matches!(msg, DirectoryMsg::MatchList { .. })).count();
        let earned = UNITS_AT_ONCE + (start.elapsed().as_secs_f64() * f64::from(UNITS_PER_SEC)).ceil() as u32;
        assert!(answers > 0 && answers <= earned as usize / 10 + 1, "{answers} answers");
        // Nobody else waits, and neither does a server that closes.
        query_matches(&mm.local_addr().to_string(), WAIT).unwrap();
        let closing = Instant::now();
        drop(mm);
        assert!(closing.elapsed() < Duration::from_secs(5));
    }

    /// A client that vanished without a word would keep its place, and be online to its friends,
    /// for as long as the server runs.
    #[test]
    fn whoever_only_waits_is_written_to_now_and_then() {
        let mm = matchmaker();
        let client = client_from(&mm, ip(1));
        tick(&mm.shared.cfg, &mut mm.shared.lock(), PROBE_EVERY_MS);
        answer(&client, |msg| *msg == DirectoryMsg::Pong { seq: 0 });
    }
}
