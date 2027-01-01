//! IO-free session core shared by the dedicated `poz2-server` and the client-hosted
//! fallback ([`crate::GameServer`] wraps it in threads and sockets).
//!
//! The core never touches a socket or a clock: callers pass `now_ms` and connection ids in,
//! and drain [`Outbound`] frames and [`ServerEvent`]s out. That keeps reconnect, AI takeover,
//! desync recovery and failover seeding testable without timing races.
//!
//! The core is sim-agnostic. It relays commands and compares the hashes peers report; when a
//! peer needs a world it asks a healthy peer for a snapshot ([`NetMsg::SnapshotRequest`]) and
//! forwards it with the buffered bundles since that tick. So a headless server needs no game
//! data, no GPU and very little memory.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use poz2_sim::{PlayerId, SIM_TICK_HZ, SimCommand};
use serde::{Deserialize, Serialize};

use crate::chat::{CHAT_TOO_FAST, ChatLimiter, clean_chat};
use crate::draft::{DraftAction, DraftMode, DraftPlayer, DraftState, TeamSize, splitmix64};
use crate::elo::{EloChange, PrivateEloStore};
use crate::ladder::PlayerCard;
use crate::metrics::ServerMetrics;
use crate::protocol::{MAX_FRAME_BYTES, MAX_PLAYER_TICK_BYTES, TickBundle, json_len, wire_size};
use crate::session_proto::{
    HIDDEN_FACTION,
    NetMsg, PauseVoteTally, ResumePoint, ResyncBase, ResyncReason, SeatStatus, SessionLobby,
    SessionPhase, SessionSeat, TELESTRATOR_MAX_POINTS, token_digest,
};
use crate::reject;
use crate::sides::{ArmySides, MapSides, army_for_side, stock_faction, team_is_allied};
use crate::start_countdown::{Attendee, MIN_PLAYERS, START_COUNTDOWN_MS, StartCountdown, cancelled_by};
use crate::stats_check::{clean_hash, ranked_stats_refusal, stats_conflict};

/// Connection handle the IO layer assigns.
pub type ConnId = u64;

/// Server knobs. [`Default`] is the production dedicated-server setup.
#[derive(Debug, Clone)]
pub struct SessionConfig {
    pub team_size: TeamSize,
    /// How long a dropped player keeps their army before the AI takes it (default 5 s).
    pub grace_ms: u64,
    /// Peers report a state hash every this many ticks (default 8, one second at 8 Hz).
    pub hash_interval: u64,
    /// Ticks the core seals per second inside [`SessionCore::update`]; `0` = only
    /// [`SessionCore::seal_tick`] seals (tests and embedders that drive their own clock).
    pub tick_hz: u32,
    pub max_spectators: usize,
    /// A snapshot provider that does not answer within this is skipped.
    pub snapshot_timeout_ms: u64,
    /// Client-host mode: this seat is the hosting player. It is lobby host and never a
    /// failover candidate (it dies with the host).
    pub host_player: Option<PlayerId>,
    /// Where `replays/` go.
    pub data_dir: Option<PathBuf>,
    pub save_replays: bool,
    /// Match rules the lobby opens with (the lobby host may change them before the start).
    pub rules: poz2_sim::MatchRules,
    /// Let the lobby host switch the tactical pause without a vote. Off by default: the
    /// pause then needs half of each team ([`PauseVoteTally`]).
    pub host_pause_override: bool,
    /// Milestone 78: an automatch session. The map is preset, every seat is reserved for
    /// one queued player and army, and the match starts by itself once all have joined.
    pub automatch: Option<AutomatchPlan>,
    /// Milestone 86: mid-match, a peer that has pinged before and then sends nothing for this
    /// long counts as dropped, so a half-open connection cannot hold its army (and the hash
    /// rounds) until TCP gives up. `0` turns the check off.
    pub silence_ms: u64,
    /// The same for every connection whenever no match runs: in the lobby, the draft, a pause and
    /// after the end, spectators included. A machine that lost its power would else keep its seat,
    /// and with it the whole room, for ever. Games ping while they load, so nobody who is there is
    /// this quiet. `0` turns the check off.
    pub idle_silence_ms: u64,
    /// How many ticks spectators are kept behind the running match, so that nobody can tell
    /// a player what the enemy is doing right now (default [`SPECTATOR_DELAY_TICKS`]). `0`
    /// shows them the match as it happens. [`SpectatorPolicy::Live`] sets it aside.
    pub spectator_delay_ticks: u64,
    /// Whether anybody may watch, and how closely. The lobby host changes it with
    /// [`NetMsg::SetSpectatorPolicy`].
    pub spectator_policy: SpectatorPolicy,
    /// The stats hash every player has to announce, as ranked matches ask for
    /// ([`crate::ranked_stats_refusal`]). `None`, the default, only asks for the same stats
    /// as the players already seated.
    pub expected_stats_hash: Option<String>,
    /// Which end of the map each team starts from in the first match. [`MapSides::Random`] asks
    /// the coin of the new lobby's session id.
    pub map_sides: MapSides,
    /// Which team is the Allies until somebody picks an army. An automatch has its armies
    /// from its players and does not ask.
    pub army_sides: ArmySides,
    /// How long the players have to call off a start by the lobby host
    /// ([`NetMsg::ForceStart`]), when there are two or more of them. `0` starts at once.
    pub start_countdown_ms: u32,
    /// How long the first tick waits once every player's battlefield stands
    /// ([`NetMsg::WorldReady`]), for the count they are shown ([`NetMsg::OpeningCount`]).
    /// `0`, the default, waits for nobody. What people play on uses [`OPENING_HOLD_MS`].
    pub opening_hold_ms: u32,
    /// Counts who joins and what is played, on a dedicated server. The session itself does not
    /// look at it: whoever runs it does.
    pub metrics: Option<ServerMetrics>,
}

/// The [`SessionConfig::opening_hold_ms`] of the servers people play on: 3, 2, 1.
pub const OPENING_HOLD_MS: u32 = 3_000;

/// How long after its start a match waits for a player who is still reading the map.
pub const OPENING_WAIT_MS: u64 = 15_000;

/// Who may watch a match.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpectatorPolicy {
    /// Spectators run [`SessionConfig::spectator_delay_ticks`] behind the players: two minutes,
    /// unless the server was set up with another delay.
    #[default]
    Delayed2m,
    /// Spectators see the match as it happens.
    Live,
    /// Nobody watches, and the match is not on the Watch Live list.
    Disabled,
}

impl SessionConfig {
    /// How many ticks spectators are kept behind under [`Self::spectator_policy`]. With nobody
    /// watching there is nothing to hold back.
    pub fn effective_spectator_delay(&self) -> u64 {
        match self.spectator_policy {
            SpectatorPolicy::Delayed2m => self.spectator_delay_ticks,
            SpectatorPolicy::Live | SpectatorPolicy::Disabled => 0,
        }
    }

    /// How many spectators are let in under [`Self::spectator_policy`].
    pub fn effective_max_spectators(&self) -> usize {
        if self.spectator_policy == SpectatorPolicy::Disabled { 0 } else { self.max_spectators }
    }
}

/// The default [`SessionConfig::spectator_delay_ticks`]: two minutes of play.
pub const SPECTATOR_DELAY_TICKS: u64 = 120 * SIM_TICK_HZ as u64;

/// Milestone 78: who an automatch session waits for, and on which map.
///
/// With a countdown the matched players first meet in a room: they talk, see each other's
/// [`PlayerCard`] and pick starts ([`NetMsg::ClaimStartSpot`], if the rules are Team Pick). The
/// match starts once all of them are there and either everybody is ready or the countdown is
/// over. Whoever leaves the room, or never comes, calls the match off
/// ([`ServerEvent::AutomatchDodged`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AutomatchPlan {
    /// Scenario stem the automatcher picked.
    pub map: String,
    pub seats: Vec<ReservedSeat>,
    /// How long the room stays open, from the first player's arrival. `0` starts the match as
    /// soon as everybody is there; until then they may come and go.
    pub countdown_ms: u64,
    /// How long to wait for everybody to arrive; `0` waits for ever.
    pub join_timeout_ms: u64,
    /// Seats missing from [`Self::seats`] are the AI's, at the level `ai_difficulty`.
    pub vs_ai: bool,
    /// 1..=20.
    pub ai_difficulty: u8,
}

impl Default for AutomatchPlan {
    fn default() -> Self {
        Self {
            map: String::new(),
            seats: Vec::new(),
            countdown_ms: AUTOMATCH_COUNTDOWN_MS,
            join_timeout_ms: 60_000,
            vs_ai: false,
            ai_difficulty: poz2_sim::AiLevel::DEFAULT,
        }
    }
}

/// The default [`AutomatchPlan::countdown_ms`].
pub const AUTOMATCH_COUNTDOWN_MS: u64 = 30_000;

/// One reserved automatch seat.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReservedSeat {
    pub name: String,
    /// `0` or `1`.
    pub team: u8,
    pub faction_code: String,
    /// The key the queued player proved. Only a [`NetMsg::Hello`] with the same one gets the
    /// seat; without one the name is enough.
    pub pubkey_hex: Option<String>,
    /// Further keys of the same player, any of which gets the seat as well: a game sends the key of
    /// the computer it runs on.
    pub device_keys: Vec<String>,
    pub card: Option<PlayerCard>,
    /// The build they queued with; nobody joins on another one. Empty takes any.
    pub client_version: String,
    /// An AI army of this level: nobody is waited for.
    pub ai_difficulty: Option<u8>,
}

/// An open tactical pause vote lapses after this long without passing.
pub const PAUSE_VOTE_TIMEOUT_MS: u64 = 30_000;

/// Connected players of one team who must agree to switch the tactical pause: half,
/// rounded up (`0` for a team with nobody connected).
pub fn pause_votes_needed(connected: usize) -> usize {
    connected.div_ceil(2)
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            team_size: TeamSize::TwoVTwo,
            grace_ms: 5_000,
            hash_interval: 8,
            tick_hz: SIM_TICK_HZ,
            max_spectators: 8,
            snapshot_timeout_ms: 5_000,
            host_player: None,
            data_dir: None,
            save_replays: false,
            rules: poz2_sim::MatchRules::lobby_default(),
            host_pause_override: false,
            automatch: None,
            silence_ms: 20_000,
            idle_silence_ms: 120_000,
            spectator_delay_ticks: SPECTATOR_DELAY_TICKS,
            spectator_policy: SpectatorPolicy::default(),
            expected_stats_hash: None,
            map_sides: MapSides::Standard,
            army_sides: ArmySides::AlliesFirst,
            start_countdown_ms: START_COUNTDOWN_MS,
            opening_hold_ms: 0,
            metrics: None,
        }
    }
}

/// A frame for the IO layer to write, or a connection to close.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant, reason = "Send is the common case; boxing its message would add an allocation per frame")]
pub enum Outbound {
    Send { to: Vec<ConnId>, msg: NetMsg },
    Close(ConnId),
}

/// Things worth logging or showing; drained with [`SessionCore::drain_events`].
#[derive(Debug, Clone, PartialEq)]
pub enum ServerEvent {
    PlayerJoined {
        player_id: PlayerId,
        name: String,
    },
    PlayerLeft {
        player_id: PlayerId,
        name: String,
    },
    PlayerReconnected {
        player_id: PlayerId,
        name: String,
    },
    SpectatorJoined {
        name: String,
    },
    AiTakeover {
        player_id: PlayerId,
        enabled: bool,
    },
    DesyncDetected {
        tick: u64,
        player_id: PlayerId,
        expected: u64,
        got: u64,
    },
    Resynced {
        player_id: Option<PlayerId>,
        tick: u64,
        reason: ResyncReason,
    },
    DraftStarted {
        mode: DraftMode,
    },
    MatchStarted {
        match_id: u64,
        map: Option<String>,
    },
    Paused {
        paused: bool,
        by: PlayerId,
    },
    MatchFinished {
        winning_team: u8,
    },
    EloUpdated(Vec<EloChange>),
    ReplaySaved(PathBuf),
    Rematch {
        swap_sides: bool,
    },
    /// An automatch was called off before its start because of the `dodgers`, who left or never
    /// came. The `stayers` did nothing wrong. Nobody is to blame when `dodgers` is empty (the
    /// players run different builds). `reached` is false when no player at all ever got into the
    /// room: then the server is more likely out of reach than everybody a dodger.
    AutomatchDodged {
        dodgers: Vec<String>,
        /// The key each of the dodgers' seats was held for, in their order. Two players of one match
        /// may share a name.
        dodger_keys: Vec<Option<String>>,
        stayers: Vec<String>,
        reached: bool,
    },
    Log(String),
}

/// What a promoted failover host starts from.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerSeed {
    /// The last lobby the old host broadcast (seats, map, seed, tick rate).
    pub lobby: SessionLobby,
    /// From the old host's [`NetMsg::FailoverRoster`]; checks returning players' tokens.
    pub seat_digests: Vec<(PlayerId, u64)>,
    /// The promoted peer's world: tick, hash and serialized snapshot.
    pub tick: u64,
    pub state_hash: u64,
    pub snapshot_bytes: Vec<u8>,
    /// Bundles the promoted peer applied (for catch-up and replay archival).
    pub history: Vec<TickBundle>,
}

/// A finished (or running) match as written to `replays/`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayArchive {
    pub lobby: SessionLobby,
    pub winning_team: Option<u8>,
    pub ticks: Vec<TickBundle>,
}

#[derive(Debug, Clone)]
struct Seat {
    view: SessionSeat,
    token: Option<u64>,
    digest: Option<u64>,
    conn: Option<ConnId>,
    failover_addr: Option<String>,
    /// When the seat last fell out of sync (dropped, desynced): the grace window's start.
    since_ms: u64,
    /// The tick this seat's world was last resynced to. It reports no hashes at or before it.
    synced_at: u64,
    /// The stats this seat's player announced; empty when they announced none, and on a
    /// failover host until they are back.
    stats_hash: String,
    /// See [`ReservedSeat::pubkey_hex`].
    pubkey_hex: Option<String>,
    /// See [`ReservedSeat::device_keys`].
    device_keys: Vec<String>,
    /// See [`ReservedSeat::client_version`].
    reserved_build: String,
}

impl Seat {
    fn is_ai(&self) -> bool {
        self.view.ai_difficulty.is_some()
    }

    /// Someone (or the AI) is there to play this army.
    fn is_filled(&self) -> bool {
        self.is_ai() || self.view.status == SeatStatus::Connected
    }

    /// Whoever sends `pubkey_hex` may have this reserved seat: a seat without a key is anybody's.
    fn is_held_for(&self, pubkey_hex: Option<&str>) -> bool {
        let Some(own) = &self.pubkey_hex else { return true };
        let sent = pubkey_hex.map(str::trim);
        let fits = |held: &String| sent.is_some_and(|sent| sent.eq_ignore_ascii_case(held));
        fits(own) || self.device_keys.iter().any(fits)
    }

    fn give_to_ai(&mut self, level: u8) {
        self.view.ai_difficulty = Some(poz2_sim::AiLevel::new(level).get());
        self.view.status = SeatStatus::AiTakeover;
        self.view.ready = true;
    }

    /// The player's game knows every message this program has.
    fn runs_this_build(&self) -> bool {
        poz2_version::builds_match(&self.view.client_version, &poz2_version::wire_version())
    }

    /// Somebody plays from here, as opposed to the AI.
    fn is_a_persons(&self) -> bool {
        !self.is_ai() && self.view.status != SeatStatus::Open
    }

    /// Nobody's seat, on `team`'s side.
    fn open(player_id: PlayerId, team: u8, allies_team: u8) -> Self {
        Self {
            view: SessionSeat {
                player_id,
                name: String::new(),
                team,
                start_position: 0,
                faction_code: stock_faction(team, allies_team).to_string(),
                commanders: Vec::new(),
                bulletins: Vec::new(),
                status: SeatStatus::Open,
                ai_takeover: false,
                ready: false,
                client_version: String::new(),
                card: None,
                ai_difficulty: None,
                closed: false,
            },
            token: None,
            digest: None,
            conn: None,
            failover_addr: None,
            since_ms: 0,
            synced_at: 0,
            stats_hash: String::new(),
            pubkey_hex: None,
            device_keys: Vec::new(),
            reserved_build: String::new(),
        }
    }
}

/// An automatch before its start, see [`AutomatchPlan`].
#[derive(Debug, Default)]
struct Room {
    /// When it began to wait for the players.
    since_ms: Option<u64>,
    /// When the first of them came.
    countdown_from_ms: Option<u64>,
    /// The countdown second everybody was last told.
    told_secs: Option<u64>,
    /// One of the players has had a seat here.
    reached: bool,
    called_off: bool,
}

/// The time between a match's start and its first tick, see [`SessionConfig::opening_hold_ms`].
#[derive(Debug)]
struct Opening {
    since_ms: u64,
    /// Whose battlefield stands.
    ready: BTreeSet<PlayerId>,
    /// When the count began. It is not called off again.
    count_from_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
enum Role {
    Pending,
    Player(PlayerId),
    Spectator(String),
}

/// The fields of one [`NetMsg::Hello`], handed to `SessionCore::handle_hello`.
struct HelloArgs {
    name: String,
    token: Option<u64>,
    failover_addr: Option<String>,
    resume: Option<ResumePoint>,
    spectator: bool,
    client_version: String,
    stats_hash: String,
    pubkey_hex: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobState {
    Waiting { provider: ConnId, since_ms: u64 },
    /// `cached`: the core's own cached snapshot was sent, not a peer's fresh one.
    Sent { provider: Option<ConnId>, cached: bool },
}

#[derive(Debug, Clone)]
struct ResyncJob {
    target: ConnId,
    reason: ResyncReason,
    state: JobState,
    attempts: u32,
    tried: Vec<ConnId>,
    /// Providers given up on whose snapshot may still be on its way. The first one in serves.
    late: Vec<ConnId>,
    /// The cached snapshot already failed this target.
    skip_cached: bool,
}

#[derive(Debug, Clone)]
struct Snapshot {
    tick: u64,
    state_hash: u64,
    bytes: Vec<u8>,
}

/// What spectators may know by now. Everything a running match tells its players goes in at
/// the end of [`Self::held`] and comes out for the spectators once the match is
/// [`SessionConfig::spectator_delay_ticks`] further on. A spectator is only ever sent what
/// has come out, so there is no path from the live state to them.
#[derive(Debug, Default)]
struct SpectatorFeed {
    /// One step per sealed tick. Once the match is over it runs on by the wall clock, so the
    /// spectators see the end at the pace it was played.
    clock: u64,
    /// When the clock last took a step.
    clock_ms: u64,
    /// What spectators do not know yet, with the clock's reading when it happened.
    held: VecDeque<(u64, NetMsg)>,
    /// The lobby as spectators know it while something is held back.
    lobby: Option<SessionLobby>,
    /// The match spectators are watching, as it started, and its ticks so far.
    start: Option<SessionLobby>,
    ticks: Vec<TickBundle>,
    /// This host took the match over without its first ticks: nobody can start watching it.
    incomplete: bool,
}

/// How a session's match looks from outside, for the match list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BroadcastInfo {
    /// A match is being played.
    pub running: bool,
    /// Ticks the match has been played for.
    pub elapsed_ticks: u64,
    pub delay_ticks: u64,
    pub max_spectators: u32,
    /// The match is over, but spectators have yet to see its end.
    pub draining: bool,
    /// A new spectator can be let in.
    pub open: bool,
    pub policy: SpectatorPolicy,
}

const HASH_LOG_KEEP: usize = 4096;
const MAX_RESYNC_ATTEMPTS: u32 = 3;
/// Longest a desync holds the match up for one player's resync.
const DESYNC_PAUSE_MAX_MS: u64 = 60_000;
const MAX_CATCHUP_TICKS_PER_UPDATE: u64 = 8;
/// Largest catch-up put into one [`NetMsg::ResyncSnapshot`]; later ticks follow as ordinary
/// [`NetMsg::Tick`] frames, so a long match never outgrows the frame limit.
const CATCH_UP_FRAME_BYTES: usize = 8 * 1024 * 1024;
/// A hash round older than this many report intervals settles without the missing reports, if
/// more than half of the in-sync players reported.
const STALE_ROUND_INTERVALS: u64 = 4;
/// A hash round older than this many report intervals is given up.
const DEAD_ROUND_INTERVALS: u64 = 64;
/// Two [`SessionCore::update`] calls further apart than this mean the host itself slept.
const HOST_STALL_MS: u64 = 2_000;
const MAX_LOADOUT_ENTRIES: usize = 16;
const MAX_LOADOUT_CHARS: usize = 96;
const MAX_ADDR_CHARS: usize = 256;
const MAX_FACTION_CHARS: usize = 32;
const MAX_MAP_CHARS: usize = 64;

/// Deterministic session state machine.
pub struct SessionCore {
    cfg: SessionConfig,
    session_id: u64,
    phase: SessionPhase,
    map: Option<String>,
    /// The map of the lobby before the draft that is running, for when it comes to nothing.
    map_before_draft: Option<String>,
    /// See [`SessionLobby::listed`].
    listed: bool,
    seats: Vec<Seat>,
    conns: BTreeMap<ConnId, Role>,
    /// The lobby host when somebody last took a seat, see [`Self::lobby_host`].
    host: Option<PlayerId>,
    draft: Option<DraftState>,
    match_id: u64,
    seed: u64,
    sides_swapped: bool,
    /// See [`SessionLobby::sides_randomized`].
    sides_randomized: bool,
    /// The team that is the Allies as long as no army says otherwise.
    allies_team: u8,
    paused: bool,
    pause_votes: BTreeSet<PlayerId>,
    /// When the open pause vote got its first vote.
    pause_vote_since_ms: u64,
    /// Since when the match waits for desynced players. `None` when nobody is desynced, and when the
    /// players had paused it already.
    desync_pause_since_ms: Option<u64>,
    rules: poz2_sim::MatchRules,
    /// The seats with an army in the match that was started last, as every game was told them;
    /// empty in a lobby.
    playing: Vec<PlayerId>,
    /// Milestone 47 Team Pick: each seat's claimed start on its team's side (secret from
    /// the other team until the match starts).
    start_picks: BTreeMap<PlayerId, usize>,
    rematch_votes: BTreeMap<PlayerId, bool>,
    result_votes: BTreeMap<PlayerId, u8>,
    winning_team: Option<u8>,
    current_tick: u64,
    clock_base_ms: u64,
    clock_ticks: u64,
    pending: BTreeMap<PlayerId, Vec<SimCommand>>,
    /// Encoded size of what each player queued for the next tick.
    pending_bytes: BTreeMap<PlayerId, usize>,
    /// When each connection was last heard from.
    heard: BTreeMap<ConnId, u64>,
    /// The players who have pinged since the match began: [`SessionConfig::silence_ms`] is for
    /// them, and [`SessionConfig::idle_silence_ms`] for everybody else.
    pinged: BTreeSet<ConnId>,
    last_update_ms: u64,
    history: Vec<TickBundle>,
    reports: BTreeMap<u64, BTreeMap<PlayerId, u64>>,
    hash_log: BTreeMap<u64, u64>,
    snapshot: Option<Snapshot>,
    jobs: Vec<ResyncJob>,
    #[allow(clippy::type_complexity, reason = "private scratch state, read in one place")]
    last_roster: Option<(Vec<(PlayerId, String)>, Vec<(PlayerId, u64)>)>,
    elo: PrivateEloStore,
    feed: SpectatorFeed,
    room: Room,
    /// The start the lobby host asked for, while the players may still call it off.
    countdown: Option<StartCountdown>,
    /// The second of it everybody knows about.
    told_countdown_ms: Option<u32>,
    /// The match has started and seals no tick yet.
    opening: Option<Opening>,
    chat_limits: BTreeMap<ConnId, ChatLimiter>,
    rng: u64,
    now_ms: u64,
    out: Vec<Outbound>,
    events: Vec<ServerEvent>,
}

/// 64 random bits from the OS-seeded std hasher (no `rand` dependency needed).
pub(crate) fn entropy() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    if let Ok(elapsed) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        hasher.write_u128(elapsed.as_nanos());
    }
    splitmix64(hasher.finish())
}

/// Milestone 72: why a player whose seat belongs to the match on build `seat` may not come back
/// to it on build `now`, or `None` when the builds agree.
pub(crate) fn rejoin_conflict(seat: &str, now: &str) -> Option<String> {
    (!poz2_version::builds_match(seat, now)).then(|| {
        format!(
            "version mismatch: this match runs {} and you are on {}; start the same POZ2 build to rejoin",
            poz2_version::display_wire(seat),
            poz2_version::display_wire(now)
        )
    })
}

/// A client-sent label: printable, trimmed and short.
fn clean_label(text: &str, max: usize) -> String {
    text.trim().chars().filter(|c| !c.is_control()).take(max).collect()
}

/// What the `n`th computer of a lobby is called.
fn cpu_name(n: usize) -> String {
    format!("CPU {n}")
}

/// The map a custom lobby has until its host picks one: any of its size's ranked maps, the same
/// for everybody and known from the start.
fn default_map(size: TeamSize, session_id: u64) -> Option<String> {
    let mut pool = crate::draft::ranked_map_pool(size);
    let pick = (session_id % pool.len().max(1) as u64) as usize;
    (pick < pool.len()).then(|| pool.swap_remove(pick))
}

fn clean_labels(list: Vec<String>) -> Vec<String> {
    list.iter().take(MAX_LOADOUT_ENTRIES).map(|entry| clean_label(entry, MAX_LOADOUT_CHARS)).collect()
}

impl SessionCore {
    /// Fresh lobby with `team_size.seats()` open seats (player ids `1..=seats`).
    pub fn new(cfg: SessionConfig, elo: PrivateEloStore) -> Self {
        // Public, so it must not reveal the generator behind the draft's coin flips.
        let session_id = entropy();
        let allies_team = if cfg.automatch.is_some() { 0 } else { cfg.army_sides.allies_team(session_id) };
        let seats = 0..cfg.team_size.seats();
        let mut seats: Vec<Seat> =
            seats.map(|index| Seat::open(index as PlayerId + 1, (index % 2) as u8, allies_team)).collect();
        if let Some(plan) = &cfg.automatch {
            // Team 0 holds the even seats and team 1 the odd ones, as in a fresh lobby.
            let mut next = [0usize, 1usize];
            for reserved in &plan.seats {
                let team = usize::from(reserved.team.min(1));
                if let Some(seat) = seats.get_mut(next[team]) {
                    seat.view.name = reserved.name.clone();
                    seat.view.faction_code = reserved.faction_code.clone();
                    seat.view.card = reserved.card.clone();
                    seat.pubkey_hex = reserved.pubkey_hex.clone();
                    seat.device_keys.clone_from(&reserved.device_keys);
                    seat.reserved_build = reserved.client_version.clone();
                    if let Some(level) = reserved.ai_difficulty {
                        seat.give_to_ai(level);
                    }
                    next[team] += 2;
                }
            }
            for (index, seat) in seats.iter_mut().enumerate() {
                if plan.vs_ai && index >= next[index % 2] {
                    seat.give_to_ai(plan.ai_difficulty);
                }
            }
            for (n, seat) in seats.iter_mut().filter(|seat| seat.is_ai()).enumerate() {
                if seat.view.name.is_empty() {
                    seat.view.name = cpu_name(n + 1);
                }
            }
        }
        let map = match &cfg.automatch {
            Some(plan) => Some(plan.map.clone()),
            None => default_map(cfg.team_size, session_id),
        };
        let rng = entropy();
        let mut rules = cfg.rules.sanitized();
        // Start picks travel only through `ClaimStartSpot`: the lobby is public to both teams.
        rules.team_start_assignments.clear();
        let sides_swapped = cfg.map_sides.swapped(session_id);
        let sides_randomized = cfg.map_sides == MapSides::Random;
        let mut core = Self {
            cfg,
            session_id,
            phase: SessionPhase::Lobby,
            map,
            map_before_draft: None,
            listed: true,
            seats,
            conns: BTreeMap::new(),
            host: None,
            draft: None,
            match_id: 0,
            seed: 0,
            sides_swapped,
            sides_randomized,
            allies_team,
            paused: false,
            pause_votes: BTreeSet::new(),
            pause_vote_since_ms: 0,
            desync_pause_since_ms: None,
            rules,
            playing: Vec::new(),
            start_picks: BTreeMap::new(),
            rematch_votes: BTreeMap::new(),
            result_votes: BTreeMap::new(),
            winning_team: None,
            current_tick: 0,
            clock_base_ms: 0,
            clock_ticks: 0,
            pending: BTreeMap::new(),
            pending_bytes: BTreeMap::new(),
            heard: BTreeMap::new(),
            pinged: BTreeSet::new(),
            last_update_ms: 0,
            history: Vec::new(),
            reports: BTreeMap::new(),
            hash_log: BTreeMap::new(),
            snapshot: None,
            jobs: Vec::new(),
            last_roster: None,
            elo,
            feed: SpectatorFeed::default(),
            room: Room::default(),
            countdown: None,
            told_countdown_ms: None,
            opening: None,
            chat_limits: BTreeMap::new(),
            rng,
            now_ms: 0,
            out: Vec::new(),
            events: Vec::new(),
        };
        core.recompute_positions();
        core
    }

    /// A failover host: the match carries on at `seed.tick` with every seat waiting for its
    /// player to come back (grace window running from `now_ms`).
    pub fn from_seed(
        mut cfg: SessionConfig,
        elo: PrivateEloStore,
        seed: ServerSeed,
        now_ms: u64,
    ) -> Self {
        let lobby = seed.lobby;
        cfg.team_size = lobby.team_size;
        cfg.tick_hz = lobby.tick_hz;
        cfg.hash_interval = lobby.hash_interval.max(1);
        let mut core = Self::new(cfg, elo);
        core.now_ms = now_ms;
        core.last_update_ms = now_ms;
        core.session_id = lobby.session_id;
        core.phase = SessionPhase::InMatch;
        core.map = lobby.map.clone();
        core.match_id = lobby.match_id;
        core.seed = lobby.seed;
        core.sides_swapped = lobby.sides_swapped;
        core.sides_randomized = lobby.sides_randomized;
        core.listed = lobby.listed;
        core.rules = lobby.rules.clone();
        let digests: BTreeMap<PlayerId, u64> = seed.seat_digests.into_iter().collect();
        core.seats = lobby
            .seats
            .into_iter()
            .map(|mut view| {
                if view.status != SeatStatus::Open && view.ai_difficulty.is_none() {
                    view.status = SeatStatus::Disconnected;
                }
                view.ready = false;
                Seat {
                    digest: digests.get(&view.player_id).copied(),
                    view,
                    token: None,
                    conn: None,
                    failover_addr: None,
                    since_ms: now_ms,
                    synced_at: 0,
                    stats_hash: String::new(),
                    pubkey_hex: None,
                    device_keys: Vec::new(),
                    reserved_build: String::new(),
                }
            })
            .collect();
        // Another host tossed its own coin; the armies say how that one fell.
        let armies = core.seats.iter().map(|seat| (seat.view.team, seat.view.faction_code.as_str()));
        core.allies_team = u8::from(!team_is_allied(armies, 0, 0));
        // The seats that stayed out of the match open again for the next one.
        core.playing = core.seats.iter().map(|seat| seat.view.player_id).collect();
        for mut seat in Self::new(core.cfg.clone(), PrivateEloStore::in_memory()).seats {
            let team_is_full = core.seats.iter().filter(|s| s.view.team == seat.view.team).count()
                >= core.cfg.team_size.per_team();
            // A host who changed the team size may have left ids the new lobby does not have.
            let room_left = core.seats.len() < core.cfg.team_size.seats();
            if room_left && core.seat_index(seat.view.player_id).is_none() {
                if team_is_full {
                    seat.view.team = 1 - seat.view.team.min(1);
                }
                if core.cfg.automatch.is_none() {
                    seat.view.faction_code = stock_faction(seat.view.team, core.allies_team).to_string();
                }
                core.seats.push(seat);
            }
        }
        core.seats.sort_by_key(|seat| seat.view.player_id);
        core.current_tick = seed.tick;
        core.history = seed
            .history
            .into_iter()
            .filter(|bundle| bundle.tick <= seed.tick)
            .collect();
        core.history.sort_by_key(|bundle| bundle.tick);
        core.history.dedup_by_key(|bundle| bundle.tick);
        // The old host may have announced a takeover it never sealed into a tick. What counts
        // is what the worlds applied, or the army would stay without anybody driving it.
        let whole = core.history_covers(0);
        for seat in &mut core.seats {
            let applied = core.history.iter().rev().find_map(|bundle| {
                let (_, commands) = bundle.player_commands.iter().find(|(p, _)| *p == seat.view.player_id)?;
                commands.iter().rev().find_map(|command| match command {
                    SimCommand::SetAiTakeover { enabled } => Some(*enabled),
                    _ => None,
                })
            });
            match applied {
                Some(enabled) => seat.view.ai_takeover = enabled,
                None if whole => seat.view.ai_takeover = false,
                None => {}
            }
        }
        core.hash_log.insert(seed.tick, seed.state_hash);
        core.snapshot = Some(Snapshot {
            tick: seed.tick,
            state_hash: seed.state_hash,
            bytes: seed.snapshot_bytes,
        });
        core.reset_clock();
        core.seed_feed();
        core.events.push(ServerEvent::Log(format!(
            "failover host seeded at tick {} for session {:016x}",
            core.current_tick, core.session_id
        )));
        core
    }

    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    pub fn phase(&self) -> SessionPhase {
        self.phase
    }

    pub fn current_tick(&self) -> u64 {
        self.current_tick
    }

    pub fn history(&self) -> &[TickBundle] {
        &self.history
    }

    pub fn config(&self) -> &SessionConfig {
        &self.cfg
    }

    pub fn elo(&self) -> &PrivateEloStore {
        &self.elo
    }

    /// Agreed hash for `tick`, if verification (or a seed) fixed one.
    pub fn verified_hash(&self, tick: u64) -> Option<u64> {
        self.hash_log.get(&tick).copied()
    }

    pub fn drain_outbound(&mut self) -> Vec<Outbound> {
        std::mem::take(&mut self.out)
    }

    pub fn drain_events(&mut self) -> Vec<ServerEvent> {
        std::mem::take(&mut self.events)
    }

    /// Authoritative lobby view.
    pub fn lobby(&self) -> SessionLobby {
        SessionLobby {
            session_id: self.session_id,
            team_size: self.cfg.team_size,
            phase: self.phase,
            map: self.map.clone(),
            seats: self
                .seats
                .iter()
                .filter(|seat| self.playing.is_empty() || self.playing.contains(&seat.view.player_id))
                .map(|seat| seat.view.clone())
                .collect(),
            lobby_host: self.lobby_host(),
            spectators: self
                .conns
                .values()
                .filter_map(|role| match role {
                    Role::Spectator(name) => Some(name.clone()),
                    _ => None,
                })
                .collect(),
            draft: self.draft.clone(),
            sides_swapped: self.sides_swapped,
            sides_randomized: self.sides_randomized,
            match_id: self.match_id,
            seed: self.seed,
            paused: self.paused,
            tick_hz: self.cfg.tick_hz,
            hash_interval: self.cfg.hash_interval,
            rules: self.rules.clone(),
            automatch_countdown_ms: self.countdown_left(),
            launch_countdown_ms: self.countdown.as_ref().map(|countdown| countdown.left_ms(self.now_ms)),
            is_automatch: self.is_automatch(),
            server_build: poz2_version::wire_version(),
            listed: self.listed,
        }
    }

    /// The lobby as spectators may see it. Before an automatch starts they learn no army: a
    /// player could be watching with a second client.
    fn spectator_lobby(&self) -> SessionLobby {
        let lobby = self.lobby();
        if self.is_automatch() { lobby.viewed_from_team(u8::MAX) } else { lobby }
    }

    /// The lobby as `conn` may see it: a player gets the enemy team's loadouts only once
    /// the match has started ([`SessionLobby::viewed_from_team`]); spectators see all, except
    /// before an automatch.
    fn lobby_for(&self, conn: ConnId) -> SessionLobby {
        let lobby = self.lobby();
        match self.conns.get(&conn) {
            // A player without a seat belongs to neither team and is shown neither.
            Some(Role::Player(pid)) => {
                let team = lobby.seat(*pid).map_or(u8::MAX, |seat| seat.team);
                lobby.viewed_from_team(team)
            }
            _ => self.spectator_lobby(),
        }
    }

    /// Send everyone a frame built round the lobby as that connection may see it. Views
    /// that are the same share one frame.
    fn send_lobby_views(&mut self, frame: impl Fn(SessionLobby) -> NetMsg) {
        let mut views: Vec<(SessionLobby, Vec<ConnId>)> = Vec::new();
        let hiding = self.hiding();
        if hiding {
            let msg = frame(self.spectator_lobby());
            self.hold(msg);
        }
        let to = if hiding { self.player_conns() } else { self.all_conns() };
        for conn in to {
            let view = self.lobby_for(conn);
            match views.iter_mut().find(|(seen, _)| *seen == view) {
                Some((_, to)) => to.push(conn),
                None => views.push((view, vec![conn])),
            }
        }
        for (view, to) in views {
            self.send(to, frame(view));
        }
    }

    /// The match rules the next (or running) match uses.
    pub fn rules(&self) -> &poz2_sim::MatchRules {
        &self.rules
    }

    /// The open tactical pause vote: the state it would switch to and its tally per team.
    pub fn pause_vote(&self) -> (bool, PauseVoteTally) {
        (!self.paused, self.pause_tally())
    }

    /// Snapshot of the match so far, for `replays/` or a spectator archive.
    pub fn replay_archive(&self) -> ReplayArchive {
        ReplayArchive {
            lobby: self.lobby(),
            winning_team: self.winning_team,
            ticks: self.history.clone(),
        }
    }

    pub fn on_connect(&mut self, conn: ConnId, now_ms: u64) {
        self.now_ms = now_ms;
        self.room.since_ms.get_or_insert(now_ms);
        self.conns.insert(conn, Role::Pending);
    }

    /// Somebody may still take a seat here: a custom lobby before its draft, with one free.
    pub(crate) fn has_free_seat(&self) -> bool {
        let open = self.seats.iter().any(|seat| seat.view.is_free());
        !self.is_automatch() && self.phase == SessionPhase::Lobby && open
    }

    /// See [`SessionLobby::listed`].
    pub(crate) fn is_listed(&self) -> bool {
        self.listed
    }

    /// Whether somebody who cannot name their room belongs in this one: they hold the token of a
    /// seat here, or this automatch waits for a player of that name and key.
    pub(crate) fn holds_seat_for(&self, name: &str, token: Option<u64>, pubkey_hex: Option<&str>) -> bool {
        if token.is_some() {
            return self.seats.iter().any(|seat| seat.token == token);
        }
        let name = clean_label(name, 32);
        self.in_room()
            && self.seats.iter().any(|seat| {
                seat.view.status == SeatStatus::Open
                    && seat.view.name.eq_ignore_ascii_case(&name)
                    && seat.is_held_for(pubkey_hex)
            })
    }

    /// Whether `conn` got past its Hello (as a player or spectator).
    pub fn has_joined(&self, conn: ConnId) -> bool {
        self.conns.get(&conn).is_some_and(|role| *role != Role::Pending)
    }

    pub fn on_message(&mut self, conn: ConnId, msg: NetMsg, now_ms: u64) {
        self.now_ms = now_ms;
        let Some(role) = self.conns.get(&conn).cloned() else {
            return;
        };
        self.heard.insert(conn, now_ms);
        // Spectators hold no army. They may go quiet while their world catches up.
        if self.phase == SessionPhase::InMatch && matches!(role, Role::Player(_)) && matches!(msg, NetMsg::Ping { .. }) {
            self.pinged.insert(conn);
        }
        if let NetMsg::Hello {
            name,
            reconnect_token,
            failover_addr,
            resume,
            spectator,
            client_version,
            stats_hash,
            pubkey_hex,
            // Whoever got here is in the room they asked for.
            room_id: _,
        } = msg
        {
            if role == Role::Pending {
                self.handle_hello(
                    conn,
                    HelloArgs {
                        name,
                        token: reconnect_token,
                        failover_addr,
                        resume,
                        spectator,
                        client_version,
                        stats_hash,
                        pubkey_hex,
                    },
                );
            } else {
                self.error(conn, "already joined");
            }
            return;
        }
        match role {
            Role::Pending => self.error(conn, "send Hello first"),
            Role::Spectator(name) => match msg {
                NetMsg::Chat { team_only: true, .. } => {
                    self.error(conn, "Spectators have no team chat. Write to everyone instead.");
                }
                // They know nothing the other spectators do not, so their lines go out at once.
                NetMsg::Chat { text, .. } => {
                    if let Some(text) = self.chat_line(conn, &text) {
                        let all = self.all_conns();
                        self.send(all, NetMsg::ChatFrom { sender: name, text, team_only: false, sender_team: None });
                    }
                }
                NetMsg::Ping { seq } => self.send(vec![conn], NetMsg::Pong { seq }),
                NetMsg::ResyncAck {
                    tick,
                    state_hash,
                    ok,
                } => self.resync_ack(conn, None, tick, state_hash, ok),
                _ => self.error(conn, "spectators may only chat"),
            },
            Role::Player(pid) => self.player_msg(conn, pid, msg),
        }
    }

    pub fn on_disconnect(&mut self, conn: ConnId, now_ms: u64) {
        self.now_ms = now_ms;
        let Some(role) = self.conns.remove(&conn) else {
            return;
        };
        self.heard.remove(&conn);
        self.pinged.remove(&conn);
        self.chat_limits.remove(&conn);
        self.jobs.retain(|job| job.target != conn);
        match role {
            Role::Pending => {}
            Role::Spectator(name) => {
                self.events
                    .push(ServerEvent::Log(format!("spectator {name} left")));
                self.broadcast_lobby();
            }
            Role::Player(pid) => {
                let Some(index) = self.seat_index(pid) else {
                    return;
                };
                self.seats[index].conn = None;
                let name = self.seats[index].view.name.clone();
                if self.in_room() && self.room.countdown_from_ms.is_some() {
                    self.events.push(ServerEvent::PlayerLeft { player_id: pid, name });
                    self.call_off(&[index], None);
                    return;
                }
                let had_pause_vote = self.pause_votes.remove(&pid);
                self.rematch_votes.remove(&pid);
                self.result_votes.remove(&pid);
                if self.phase == SessionPhase::InMatch {
                    let seat = &mut self.seats[index];
                    // A seat that never got back in sync keeps its old grace window, so a
                    // peer that reconnects and fails over and over does not idle its army.
                    if seat.view.status == SeatStatus::Connected {
                        seat.since_ms = now_ms;
                    }
                    seat.view.status = if seat.view.ai_takeover {
                        SeatStatus::AiTakeover
                    } else {
                        SeatStatus::Disconnected
                    };
                    self.drop_reports_of(pid);
                    self.broadcast_seat(index);
                } else {
                    self.free_seat(index);
                    if self.phase == SessionPhase::Drafting {
                        self.draft = None;
                        self.phase = SessionPhase::Lobby;
                        self.map = self.map_before_draft.take();
                        self.events.push(ServerEvent::Log(
                            "draft cancelled: a player left".to_string(),
                        ));
                    }
                }
                self.events.push(ServerEvent::PlayerLeft {
                    player_id: pid,
                    name,
                });
                self.broadcast_lobby();
                self.broadcast_roster(None);
                // A smaller team needs fewer votes: the open vote may pass now.
                if self.phase == SessionPhase::InMatch && (had_pause_vote || !self.pause_votes.is_empty()) {
                    self.settle_pause_vote(None);
                }
            }
        }
        self.reroute_from(conn);
        self.settle_desync_pause();
    }

    /// Jobs that were waiting on this connection's snapshot go elsewhere.
    fn reroute_from(&mut self, conn: ConnId) {
        let stranded: Vec<usize> = (0..self.jobs.len())
            .filter(|&i| matches!(self.jobs[i].state, JobState::Waiting { provider, .. } if provider == conn))
            .collect();
        for i in stranded {
            self.jobs[i].tried.push(conn);
            self.route_job(i);
        }
    }

    /// Close a joined connection from this side: say why, then handle it as a disconnect, so
    /// the seat waits for its player (or the AI) like any other dropped seat.
    fn drop_conn(&mut self, conn: ConnId, message: &str) {
        self.error(conn, message);
        self.out.push(Outbound::Close(conn));
        self.on_disconnect(conn, self.now_ms);
    }

    /// Drop whoever went quiet (see [`SessionConfig::silence_ms`] and
    /// [`SessionConfig::idle_silence_ms`]).
    fn drop_silent_peers(&mut self) {
        let gap = self.now_ms.saturating_sub(self.last_update_ms);
        self.last_update_ms = self.now_ms;
        // Whoever was refused is gone already.
        self.heard.retain(|conn, _| self.conns.contains_key(conn));
        if gap >= HOST_STALL_MS {
            // This host slept, not its peers: everybody gets a fresh window.
            for heard in self.heard.values_mut() {
                *heard = self.now_ms;
            }
        }
        let running = self.phase == SessionPhase::InMatch && (!self.paused || self.desync_pause_since_ms.is_some());
        let mut silent = Vec::new();
        for (&conn, &heard) in &self.heard {
            let in_play = running && self.pinged.contains(&conn);
            let (limit, since) = if in_play {
                (self.cfg.silence_ms, heard.max(self.clock_base_ms))
            } else {
                (self.cfg.idle_silence_ms, heard)
            };
            if limit > 0 && self.now_ms.saturating_sub(since) >= limit {
                silent.push((conn, limit));
            }
        }
        for (conn, limit) in silent {
            self.events.push(ServerEvent::Log(format!("conn {conn} sent nothing for {limit} ms; dropping it")));
            self.drop_conn(conn, reject::SILENT);
        }
    }

    /// Timers: AI takeover after the grace window, snapshot-provider timeouts, stale hash
    /// rounds, and automatic tick sealing when `tick_hz > 0`.
    pub fn update(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        self.run_feed_clock();
        self.run_room();
        self.run_countdown();
        self.drop_silent_peers();
        if self.phase != SessionPhase::InMatch {
            return;
        }
        if !self.pause_votes.is_empty()
            && now_ms.saturating_sub(self.pause_vote_since_ms) >= PAUSE_VOTE_TIMEOUT_MS
        {
            self.pause_votes.clear();
            self.broadcast_pause_vote();
        }
        for index in 0..self.seats.len() {
            let seat = &self.seats[index];
            if seat.view.status == SeatStatus::Disconnected
                && !seat.view.ai_takeover
                && now_ms.saturating_sub(seat.since_ms) >= self.cfg.grace_ms
            {
                self.set_ai_takeover(index, true);
            }
        }
        let timed_out: Vec<usize> = (0..self.jobs.len())
            .filter(|&i| {
                matches!(self.jobs[i].state, JobState::Waiting { since_ms, .. }
                    if now_ms.saturating_sub(since_ms) >= self.cfg.snapshot_timeout_ms)
            })
            .collect();
        for i in timed_out {
            if let JobState::Waiting { provider, .. } = self.jobs[i].state {
                self.events.push(ServerEvent::Log(format!(
                    "snapshot provider conn {provider} timed out"
                )));
                self.jobs[i].tried.push(provider);
                self.jobs[i].late.push(provider);
            }
            self.route_job(i);
        }
        self.end_overdue_desync_pause();
        let interval = self.cfg.hash_interval.max(1);
        let stale_before = self.current_tick.saturating_sub(STALE_ROUND_INTERVALS * interval);
        let stale: Vec<u64> = self.reports.range(..stale_before).map(|(t, _)| *t).collect();
        for tick in stale {
            self.finalize(tick, true);
        }
        let dead_before = self.current_tick.saturating_sub(DEAD_ROUND_INTERVALS * interval);
        self.reports.retain(|tick, _| *tick >= dead_before);
        if self.cfg.tick_hz > 0 && !self.opening_holds() && !self.paused {
            let due =
                now_ms.saturating_sub(self.clock_base_ms) * u64::from(self.cfg.tick_hz) / 1000;
            if due > self.clock_ticks + MAX_CATCHUP_TICKS_PER_UPDATE {
                self.clock_ticks = due - MAX_CATCHUP_TICKS_PER_UPDATE;
            }
            while self.clock_ticks < due {
                self.clock_ticks += 1;
                self.seal_tick();
            }
        }
    }

    /// Whether the first tick still waits: for the battlefields of the players, then for the
    /// count. Somebody who drops is waited for no longer, and nobody for ever.
    fn opening_holds(&mut self) -> bool {
        let Some(opening) = &self.opening else {
            return false;
        };
        let (since_ms, counting_from) = (opening.since_ms, opening.count_from_ms);
        if let Some(from) = counting_from {
            if self.now_ms.saturating_sub(from) < u64::from(self.cfg.opening_hold_ms) {
                return true;
            }
            self.opening = None;
            self.reset_clock();
            return false;
        }
        // Only a game on this build says that its battlefield stands, or knows the count.
        let hears: Vec<(PlayerId, ConnId)> =
            self.seats.iter().filter(|seat| seat.runs_this_build()).filter_map(|s| Some((s.view.player_id, s.conn?))).collect();
        let missing = hears.iter().any(|(pid, _)| !opening.ready.contains(pid));
        if missing && self.now_ms.saturating_sub(since_ms) < OPENING_WAIT_MS {
            return true;
        }
        if hears.is_empty() {
            self.opening = None;
            self.reset_clock();
            return false;
        }
        if let Some(opening) = &mut self.opening {
            opening.count_from_ms = Some(self.now_ms);
        }
        let to = hears.into_iter().map(|(_, conn)| conn).collect();
        self.send(to, NetMsg::OpeningCount { ms: self.cfg.opening_hold_ms });
        true
    }

    /// [`NetMsg::WorldReady`]. One about another match, or about one under way, says nothing.
    fn world_ready(&mut self, pid: PlayerId, match_id: u64) {
        if let Some(opening) = self.opening.as_mut().filter(|_| match_id == self.match_id) {
            opening.ready.insert(pid);
        }
    }

    /// Whoever comes back while the others are counted down to the start gets what is left of it.
    fn send_opening_count(&mut self, conn: ConnId, index: usize) {
        let from = self.opening.as_ref().and_then(|opening| opening.count_from_ms);
        if let Some(from) = from.filter(|_| self.seats[index].runs_this_build()) {
            let gone = self.now_ms.saturating_sub(from);
            let ms = u64::from(self.cfg.opening_hold_ms).saturating_sub(gone) as u32;
            self.send(vec![conn], NetMsg::OpeningCount { ms });
        }
    }

    /// Seal the next tick from queued commands and send it. `None` outside a running,
    /// unpaused match.
    pub fn seal_tick(&mut self) -> Option<TickBundle> {
        if self.phase != SessionPhase::InMatch || self.paused {
            return None;
        }
        let tick = self.current_tick + 1;
        self.pending_bytes.clear();
        let player_commands: Vec<(u8, Vec<SimCommand>)> = std::mem::take(&mut self.pending)
            .into_iter()
            .filter(|(_, cmds)| !cmds.is_empty())
            .collect();
        let bundle = TickBundle {
            tick,
            player_commands,
            host_state_hash: None,
        };
        self.history.push(bundle.clone());
        self.current_tick = tick;
        let targets = self.tick_targets();
        self.send(targets, NetMsg::Tick(bundle.clone()));
        if self.hiding() {
            self.feed.clock += 1;
            self.hold(NetMsg::Tick(bundle.clone()));
        }
        Some(bundle)
    }

    // ---- hello / seats -------------------------------------------------------------------

    fn handle_hello(&mut self, conn: ConnId, hello: HelloArgs) {
        let HelloArgs {
            name,
            token,
            failover_addr,
            resume,
            spectator,
            client_version,
            stats_hash,
            pubkey_hex,
        } = hello;
        if self.room.called_off {
            self.reject(conn, "this match was called off");
            return;
        }
        let stats_hash = clean_hash(&stats_hash);
        let name = clean_label(&name, 32);
        let failover_addr = failover_addr
            .filter(|addr| addr.len() <= MAX_ADDR_CHARS && addr.chars().all(|c| c.is_ascii_graphic()));
        // Milestone 65: kept short and printable; it is only ever compared and shown.
        let client_version: String = client_version
            .trim()
            .chars()
            .filter(|c| c.is_ascii_graphic())
            .take(48)
            .collect();
        if spectator {
            if self.cfg.spectator_policy == SpectatorPolicy::Disabled {
                self.reject(conn, reject::SPECTATING_DISABLED);
                return;
            }
            let count = self.spectator_count();
            if count >= self.cfg.effective_max_spectators() {
                self.reject(conn, "spectator seats are full");
                return;
            }
            // Other stats play the same ticks to another end, like another build below.
            if let Some(why) = self.stats_refusal(None, &stats_hash) {
                self.reject(conn, &why);
                return;
            }
            let hiding = self.hiding();
            if hiding {
                if self.feed.incomplete {
                    self.reject(conn, "this match has moved to another host and can no longer be watched");
                    return;
                }
                // Another build plays the same ticks to another end.
                let played_on = self.seats.iter().map(|seat| &seat.view.client_version).find(|v| !v.is_empty());
                if let Some(played_on) = played_on
                    && !poz2_version::builds_match(played_on, &client_version)
                {
                    let why = format!(
                        "version mismatch: this match runs {} and you are on {}; use the same POZ2 build to watch",
                        poz2_version::display_wire(played_on),
                        poz2_version::display_wire(&client_version)
                    );
                    self.reject(conn, &why);
                    return;
                }
            }
            let name = if name.is_empty() {
                format!("spectator{conn}")
            } else {
                name
            };
            self.conns.insert(conn, Role::Spectator(name.clone()));
            self.send(
                vec![conn],
                NetMsg::Welcome {
                    session_id: self.session_id,
                    player_id: None,
                    reconnect_token: 0,
                    lobby: self.feed.lobby.clone().filter(|_| hiding).unwrap_or_else(|| self.spectator_lobby()),
                },
            );
            if self.cfg.effective_spectator_delay() > 0 {
                let notice = self.feed_notice();
                self.send(vec![conn], notice);
            }
            let all = self.all_conns();
            self.send(
                all,
                NetMsg::SpectatorJoin {
                    name: name.clone(),
                    spectators: (count + 1) as u32,
                },
            );
            self.events.push(ServerEvent::SpectatorJoined { name });
            self.broadcast_lobby();
            if hiding {
                self.show_match_so_far(conn);
            } else if self.phase == SessionPhase::InMatch {
                self.start_job(conn, ResyncReason::Spectator);
            }
            return;
        }

        if let Some(token) = token {
            let digest = token_digest(token, self.session_id);
            let found = self.seats.iter().position(|seat| {
                seat.view.status != SeatStatus::Open
                    && (seat.token == Some(token)
                        || (seat.token.is_none() && seat.digest == Some(digest)))
            });
            let Some(index) = found else {
                self.reject(conn, "unknown reconnect token");
                return;
            };
            // Milestone 72: a match in progress cannot take a world from another build back in.
            // Nor may a matched player call the match off for free by changing builds.
            if (self.phase == SessionPhase::InMatch || self.in_room())
                && let Some(why) = rejoin_conflict(&self.seats[index].view.client_version, &client_version)
            {
                self.events.push(ServerEvent::Log(format!("seat {}: {why}", self.seats[index].view.player_id)));
                self.reject(conn, &why);
                return;
            }
            let pid = self.seats[index].view.player_id;
            if let Some(why) = self.player_stats_refusal(Some(index), &stats_hash) {
                self.events.push(ServerEvent::Log(format!("seat {pid}: {why}")));
                self.reject(conn, &why);
                return;
            }
            let replaced = self.seats[index].conn.take();
            if let Some(old) = replaced {
                // Without a reason the replaced peer takes its host for dead, comes back with the
                // same token and pushes this connection out, and so on.
                self.error(old, reject::SUPERSEDED);
                self.conns.remove(&old);
                self.heard.remove(&old);
                self.pinged.remove(&old);
                self.chat_limits.remove(&old);
                self.jobs.retain(|job| job.target != old);
                self.out.push(Outbound::Close(old));
            }
            {
                let seat = &mut self.seats[index];
                seat.token = Some(token);
                seat.digest = Some(digest);
                seat.conn = Some(conn);
                seat.failover_addr = failover_addr;
                seat.view.client_version = client_version;
                if !stats_hash.is_empty() {
                    seat.stats_hash = stats_hash;
                }
                if seat.view.name.is_empty() {
                    seat.view.name = if name.is_empty() {
                        format!("player{pid}")
                    } else {
                        name
                    };
                }
            }
            self.conns.insert(conn, Role::Player(pid));
            self.events.push(ServerEvent::PlayerReconnected {
                player_id: pid,
                name: self.seats[index].view.name.clone(),
            });
            if self.phase == SessionPhase::InMatch {
                if self.seats[index].view.status == SeatStatus::Connected {
                    self.seats[index].since_ms = self.now_ms;
                }
                self.seats[index].view.status = SeatStatus::Resyncing;
                self.welcome(conn, pid, token);
                self.send_opening_count(conn, index);
                if let Some(old) = replaced {
                    // The old connection's reports and promised snapshot died with it.
                    self.drop_reports_of(pid);
                    self.reroute_from(old);
                }
                let current = self.current_tick;
                match resume {
                    Some(point)
                        if point.tick == current
                            && self.known_hash(point.tick) == Some(point.state_hash) =>
                    {
                        self.seats[index].synced_at = point.tick;
                        self.set_connected(index);
                        self.events.push(ServerEvent::Resynced {
                            player_id: Some(pid),
                            tick: point.tick,
                            reason: ResyncReason::Reconnect,
                        });
                    }
                    Some(point)
                        if point.tick < current
                            && self.known_hash(point.tick) == Some(point.state_hash)
                            && self.history_covers(point.tick) =>
                    {
                        self.send_resync(
                            conn,
                            point.tick,
                            point.state_hash,
                            Vec::new(),
                            ResyncBase::KeepWorld,
                            ResyncReason::Reconnect,
                        );
                        self.jobs.push(ResyncJob {
                            target: conn,
                            reason: ResyncReason::Reconnect,
                            state: JobState::Sent { provider: None, cached: false },
                            attempts: 0,
                            tried: Vec::new(),
                            late: Vec::new(),
                            skip_cached: false,
                        });
                    }
                    _ => self.start_job(conn, ResyncReason::Reconnect),
                }
                self.broadcast_seat(index);
            } else {
                self.seats[index].view.status = SeatStatus::Connected;
                self.welcome(conn, pid, token);
                self.send_own_start_picks(conn, index);
            }
            self.broadcast_lobby();
            self.broadcast_roster(Some(conn));
            return;
        }

        if self.phase != SessionPhase::Lobby {
            self.reject(
                conn,
                "match in progress: reconnect with your token or join as a spectator",
            );
            return;
        }
        let index = if self.cfg.automatch.is_some() {
            // Milestone 78: an automatch seat belongs to the queued player of that name, and to the
            // one with the right key where several have it.
            let named = |seat: &&Seat| seat.view.status == SeatStatus::Open && seat.view.name.eq_ignore_ascii_case(&name);
            let fits = |seat: &Seat| named(&seat) && seat.is_held_for(pubkey_hex.as_deref());
            let Some(index) = self.seats.iter().position(fits) else {
                self.reject(
                    conn,
                    if self.seats.iter().any(|seat| named(&seat)) {
                        "this seat is held for a verified player, and your client did not send their key"
                    } else {
                        "this automatch is reserved for the matched players"
                    },
                );
                return;
            };
            let queued_on = &self.seats[index].reserved_build;
            if !queued_on.is_empty()
                && let Some(why) = rejoin_conflict(queued_on, &client_version)
            {
                self.reject(conn, &why);
                return;
            }
            index
        } else {
            let Some(index) = self
                .seats
                .iter()
                .position(|seat| seat.view.is_free())
            else {
                self.reject(conn, "lobby is full");
                return;
            };
            index
        };
        if let Some(why) = self.player_stats_refusal(None, &stats_hash) {
            self.events.push(ServerEvent::Log(format!("{name} refused: {why}")));
            self.reject(conn, &why);
            return;
        }
        // Whoever is host now stays it, also when the newcomer gets a lower seat.
        self.host = self.lobby_host();
        let token = entropy();
        let pid = self.seats[index].view.player_id;
        {
            let reserved = self.cfg.automatch.is_some();
            let seat = &mut self.seats[index];
            if !reserved {
                seat.view.name = if name.is_empty() { format!("player{pid}") } else { name };
            }
            seat.view.status = SeatStatus::Connected;
            seat.view.ready = false;
            seat.view.ai_takeover = false;
            seat.view.client_version = client_version;
            seat.stats_hash = stats_hash;
            seat.token = Some(token);
            seat.digest = Some(token_digest(token, self.session_id));
            seat.conn = Some(conn);
            seat.failover_addr = failover_addr;
        }
        if self.cfg.automatch.is_none() {
            self.fit_army(index);
        }
        self.conns.insert(conn, Role::Player(pid));
        self.room.reached = true;
        if self.in_room() && self.cfg.automatch.as_ref().is_some_and(|plan| plan.countdown_ms > 0) {
            self.room.countdown_from_ms.get_or_insert(self.now_ms);
        }
        self.events.push(ServerEvent::PlayerJoined {
            player_id: pid,
            name: self.seats[index].view.name.clone(),
        });
        self.welcome(conn, pid, token);
        self.send_own_start_picks(conn, index);
        self.broadcast_lobby();
        self.broadcast_roster(Some(conn));
        self.run_room();
    }

    /// Why nobody can take a seat with `stats_hash`: this session asks for certain stats
    /// ([`SessionConfig::expected_stats_hash`]), or [`Self::stats_refusal`].
    fn player_stats_refusal(&self, returning: Option<usize>, stats_hash: &str) -> Option<String> {
        ranked_stats_refusal(self.cfg.expected_stats_hash.as_deref(), stats_hash)
            .or_else(|| self.stats_refusal(returning, stats_hash))
    }

    /// Why nobody with `stats_hash` can play or watch along: the players seated here hold
    /// other stats. The first of them decides, and they are all alike. `returning` is the seat
    /// a player reclaims. In the lobby they may come back with new stats; in a match they need
    /// the ones it started with.
    fn stats_refusal(&self, returning: Option<usize>, stats_hash: &str) -> Option<String> {
        let own = returning.filter(|_| self.phase != SessionPhase::InMatch);
        let first = self.seats.iter().enumerate().find(|(i, seat)| Some(*i) != own && !seat.stats_hash.is_empty());
        stats_conflict(&first?.1.stats_hash, stats_hash)
    }

    /// An automatch that has not started yet, nor been called off.
    fn in_room(&self) -> bool {
        self.is_automatch() && self.phase == SessionPhase::Lobby && self.match_id == 0 && !self.room.called_off
    }

    /// What is left of the room's countdown, once it runs.
    fn countdown_left(&self) -> Option<u64> {
        let plan = self.cfg.automatch.as_ref().filter(|_| self.in_room())?;
        let gone = self.now_ms.saturating_sub(self.room.countdown_from_ms?);
        Some(plan.countdown_ms.saturating_sub(gone))
    }

    /// Start the automatch when it is time, call it off when somebody does not come, and tell
    /// everyone about every second in between.
    fn run_room(&mut self) {
        let Some(plan) = self.cfg.automatch.as_ref().filter(|_| self.in_room()) else {
            return;
        };
        let (countdown_ms, join_timeout_ms) = (plan.countdown_ms, plan.join_timeout_ms);
        let since_ms = *self.room.since_ms.get_or_insert(self.now_ms);
        let missing: Vec<usize> = (0..self.seats.len()).filter(|index| !self.seats[*index].is_filled()).collect();
        let left = self.countdown_left();
        if missing.is_empty() {
            let all_ready = self.seats.iter().all(|seat| seat.is_ai() || seat.view.ready);
            if countdown_ms == 0 || left == Some(0) || all_ready {
                match self.build_conflict() {
                    Some(why) => self.call_off(&[], Some(why)),
                    None => self.start_match(),
                }
                return;
            }
        } else if join_timeout_ms > 0 && self.now_ms.saturating_sub(since_ms) >= join_timeout_ms {
            self.call_off(&missing, None);
            return;
        }
        let secs = left.map(|ms| ms.div_ceil(1000));
        if secs != self.room.told_secs {
            self.room.told_secs = secs;
            self.broadcast_lobby();
        }
    }

    /// End the automatch before it began, because of the players in the seats `absent` or for the
    /// reason `why`.
    fn call_off(&mut self, absent: &[usize], why: Option<String>) {
        self.room.called_off = true;
        let dodgers: Vec<String> = absent.iter().map(|index| self.seats[*index].view.name.clone()).collect();
        let dodger_keys = absent.iter().map(|index| self.seats[*index].pubkey_hex.clone()).collect();
        let stayers: Vec<String> = self
            .seats
            .iter()
            .enumerate()
            .filter(|(index, seat)| !seat.is_ai() && !absent.contains(index))
            .map(|(_, seat)| seat.view.name.clone())
            .collect();
        let message = match why {
            Some(why) => format!("The match was called off: {why}"),
            None => format!("The match was called off: {} left or did not join.", dodgers.join(", ")),
        };
        self.events.push(ServerEvent::Log(message.clone()));
        let conns: Vec<ConnId> = self.conns.keys().copied().collect();
        self.send(conns.clone(), NetMsg::Error { message });
        self.out.extend(conns.into_iter().map(Outbound::Close));
        self.conns.clear();
        self.chat_limits.clear();
        self.start_picks.clear();
        for index in 0..self.seats.len() {
            if !self.seats[index].is_ai() {
                self.free_seat(index);
            }
        }
        self.events.push(ServerEvent::AutomatchDodged { dodgers, dodger_keys, stayers, reached: self.room.reached });
    }

    /// Milestone 78: whether this session was made by the automatcher.
    pub fn is_automatch(&self) -> bool {
        self.cfg.automatch.is_some()
    }

    fn welcome(&mut self, conn: ConnId, pid: PlayerId, token: u64) {
        self.send(
            vec![conn],
            NetMsg::Welcome {
                session_id: self.session_id,
                player_id: Some(pid),
                reconnect_token: token,
                lobby: self.lobby_for(conn),
            },
        );
        if self.cfg.spectator_policy != SpectatorPolicy::default() {
            self.tell_spectator_policy(conn);
        }
    }

    fn free_seat(&mut self, index: usize) {
        let team = self.seats[index].view.team;
        // Milestone 78: an automatch seat stays reserved for its queued player and army.
        let reserved = self.cfg.automatch.is_some();
        let allies_team = self.allies_team;
        let seat = &mut self.seats[index];
        if !reserved {
            seat.view.name.clear();
            seat.view.faction_code = stock_faction(team, allies_team).to_string();
            seat.view.ai_difficulty = None;
        }
        seat.view.status = SeatStatus::Open;
        seat.view.ready = false;
        seat.view.ai_takeover = false;
        seat.view.commanders.clear();
        seat.view.bulletins.clear();
        seat.view.client_version.clear();
        seat.stats_hash.clear();
        seat.token = None;
        seat.digest = None;
        seat.conn = None;
        seat.failover_addr = None;
        // The next player in this seat must not inherit (or hold) the leaver's start.
        let pid = seat.view.player_id;
        if self.start_picks.remove(&pid).is_some() {
            self.send_team_start_picks(team);
        }
    }

    /// Give the seat an army of its team's side if it has one of the other side. The seat's own
    /// army does not count when the team's side is looked for.
    fn fit_army(&mut self, index: usize) {
        let own = self.seats[index].view.player_id;
        let allied = {
            let others = self.seats.iter().filter(|s| s.view.status != SeatStatus::Open && s.view.player_id != own);
            let armies = others.map(|seat| (seat.view.team, seat.view.faction_code.as_str()));
            team_is_allied(armies, self.seats[index].view.team, self.allies_team)
        };
        let seat = &mut self.seats[index].view;
        let army = army_for_side(&seat.faction_code, allied);
        if army != seat.faction_code {
            seat.faction_code = army;
            seat.commanders.clear();
            seat.bulletins.clear();
        }
    }

    /// Exchange teams between `pid` and an open seat of the other team, or else an AI's.
    fn switch_team(&mut self, conn: ConnId, pid: PlayerId) {
        if self.phase != SessionPhase::Lobby {
            self.error(conn, "teams are locked once the draft or match starts");
            return;
        }
        let Some(index) = self.seat_index(pid).filter(|&i| self.seats[i].view.status == SeatStatus::Connected) else {
            self.error(conn, "no player sits in that seat");
            return;
        };
        let team = self.seats[index].view.team;
        let place = |fits: &dyn Fn(&Seat) -> bool| self.seats.iter().position(|s| s.view.team != team && fits(s));
        let Some(other) = place(&|s| s.view.is_free()).or_else(|| place(&Seat::is_ai)) else {
            self.error(conn, "the other team is full");
            return;
        };
        let new_team = self.seats[other].view.team;
        self.seats[index].view.team = new_team;
        self.seats[other].view.team = team;
        self.seats[index].view.ready = false;
        for i in [index, other] {
            let seat = self.seats[i].view.player_id;
            self.start_picks.remove(&seat);
            if self.seats[i].view.status == SeatStatus::Open {
                self.seats[i].view.faction_code =
                    stock_faction(self.seats[i].view.team, self.allies_team).to_string();
            } else {
                self.fit_army(i);
            }
        }
        self.recompute_positions();
        self.broadcast_lobby();
        self.send_all_start_picks();
    }

    /// Whether `conn` may change how the lobby is set up; whoever may not is told why.
    /// `during_countdown`: the change is no concern of a start that is being counted down to.
    fn may_set_up(&mut self, conn: ConnId, is_host: bool, what: &str, during_countdown: bool) -> bool {
        let why = if !is_host {
            format!("only the lobby host may {what}")
        } else if self.phase != SessionPhase::Lobby {
            format!("it is too late to {what}: the draft or match has started")
        } else if self.countdown.is_some() && !during_countdown {
            format!("the match is about to start; cancel that before you {what}")
        } else {
            return true;
        };
        self.error(conn, why);
        false
    }

    /// [`NetMsg::SetMap`], from the host.
    fn set_map(&mut self, conn: ConnId, map: &str) {
        let map = clean_label(map, MAX_MAP_CHARS);
        if map.is_empty() {
            self.error(conn, "that is not a map");
        } else if self.map.as_deref() != Some(map.as_str()) {
            self.map = Some(map);
            // The claimed starts were on the old map.
            self.start_picks.clear();
            self.broadcast_lobby();
            self.send_all_start_picks();
        }
    }

    /// [`NetMsg::SetSeatAi`], from the host.
    fn set_seat_ai(&mut self, conn: ConnId, pid: PlayerId, level: Option<u8>, faction: Option<String>, closed: bool) {
        let Some(index) = self.seat_index(pid) else {
            self.error(conn, "there is no such seat");
            return;
        };
        if self.seats[index].is_a_persons() {
            self.error(conn, "a player sits there");
            return;
        }
        let army = faction.map(|code| clean_label(&code, MAX_FACTION_CHARS)).filter(|code| !code.is_empty());
        if army.as_deref() == Some(HIDDEN_FACTION) {
            self.error(conn, "that is not an army");
            return;
        }
        match level {
            Some(level) => {
                let taken = |n: &usize| self.seats.iter().any(|seat| seat.view.name == cpu_name(*n));
                let name = cpu_name((1..).find(|n| !taken(n)).unwrap_or_default());
                let seat = &mut self.seats[index];
                let new_here = !seat.is_ai();
                seat.view.closed = false;
                seat.give_to_ai(level);
                if new_here {
                    seat.view.name = name;
                }
                // An army the host asks for stands, as in a lobby of their own; whether the teams
                // may fight each other is looked at before the start.
                match army {
                    Some(army) => seat.view.faction_code = army,
                    None if new_here => self.fit_army(index),
                    None => {}
                }
            }
            None => {
                self.free_seat(index);
                self.seats[index].view.closed = closed;
            }
        }
        self.broadcast_lobby();
    }

    /// [`NetMsg::SetTeamSize`], from the host. Everybody keeps seat and team; seats without a
    /// person go, the open ones first, and new ones are open.
    fn set_team_size(&mut self, conn: ConnId, size: TeamSize) {
        if size == self.cfg.team_size {
            return;
        }
        let per_team = size.per_team();
        for team in 0..2u8 {
            let people = self.seats.iter().filter(|seat| seat.view.team == team && seat.is_a_persons()).count();
            if people > per_team {
                self.error(conn, format!("Team {} has {people} players, too many for a {}", team + 1, size.label()));
                return;
            }
        }
        let seats_of = |seats: &[Seat], team: u8| seats.iter().filter(|seat| seat.view.team == team).count();
        for team in 0..2u8 {
            while seats_of(&self.seats, team) > per_team {
                let spare = self.seats.iter().enumerate();
                let spare = spare.filter(|(_, seat)| seat.view.team == team && !seat.is_a_persons());
                let Some((index, _)) = spare.max_by_key(|(_, seat)| (!seat.is_ai(), seat.view.player_id)) else { break };
                self.seats.remove(index);
            }
        }
        for _ in 0..per_team {
            for team in 0..2u8 {
                if seats_of(&self.seats, team) < per_team
                    && let Some(pid) = (1..PlayerId::MAX).find(|pid| self.seat_index(*pid).is_none())
                {
                    self.seats.push(Seat::open(pid, team, self.allies_team));
                }
            }
        }
        self.seats.sort_by_key(|seat| seat.view.player_id);
        self.cfg.team_size = size;
        let of_this_size = |map: &String| crate::draft::ranked_map_pool(size).contains(map);
        if !self.map.as_ref().is_some_and(of_this_size) {
            self.map = default_map(size, self.session_id);
        }
        self.start_picks.clear();
        self.recompute_positions();
        self.broadcast_lobby();
        self.send_all_start_picks();
    }

    /// Both teams get their own picks: some have become void, or a player has changed teams.
    fn send_all_start_picks(&mut self) {
        if self.rules.is_team_pick() {
            self.send_team_start_picks(0);
            self.send_team_start_picks(1);
        }
    }

    /// Why this lobby may not start: its players run different builds, or it is not Allies
    /// against Axis. The matchmaker may pair a side with itself when a server allows that.
    fn start_conflict(&self) -> Option<String> {
        let lobby = self.lobby();
        lobby.build_conflict().or_else(|| lobby.army_conflict().filter(|_| !self.is_automatch()))
    }

    // ---- player messages -----------------------------------------------------------------

    fn player_msg(&mut self, conn: ConnId, pid: PlayerId, msg: NetMsg) {
        let Some(index) = self.seat_index(pid) else {
            return;
        };
        let is_host = self.lobby_host() == Some(pid);
        match msg {
            NetMsg::StartDraft { .. } | NetMsg::ForceStart | NetMsg::SetMatchRules { .. }
            | NetMsg::SwitchTeam { .. } | NetMsg::SetMapSides { .. } | NetMsg::SetSpectatorPolicy(_)
            | NetMsg::SetMap { .. } | NetMsg::SetSeatAi { .. } | NetMsg::SetTeamSize { .. } | NetMsg::SetListed { .. }
                if self.is_automatch() => {
                self.error(conn, "the matchmaker sets this match up");
            }
            NetMsg::SetLoadout {
                faction_code,
                commanders,
                bulletins,
            } => {
                if self.phase == SessionPhase::InMatch {
                    self.error(conn, "loadouts are locked once the match starts");
                    return;
                }
                if faction_code.as_deref().is_some_and(|f| clean_label(f, MAX_FACTION_CHARS) == HIDDEN_FACTION) {
                    self.error(conn, "that is not an army");
                    return;
                }
                let automatch = self.cfg.automatch.is_some();
                let seat = &mut self.seats[index].view;
                // Milestone 78: an automatch army is the one the player queued with.
                if let Some(faction) = faction_code.filter(|_| !automatch) {
                    seat.faction_code = clean_label(&faction, MAX_FACTION_CHARS);
                }
                if let Some(commanders) = commanders {
                    seat.commanders = clean_labels(commanders);
                }
                if let Some(bulletins) = bulletins {
                    seat.bulletins = clean_labels(bulletins);
                }
                seat.ready = false;
                self.broadcast_lobby();
            }
            NetMsg::SetReady { ready } => match self.phase {
                SessionPhase::Drafting => {
                    self.draft_action(conn, pid, is_host, DraftAction::Ready { ready });
                }
                SessionPhase::Lobby => {
                    self.seats[index].view.ready = ready;
                    self.broadcast_ready_check();
                    self.broadcast_lobby();
                    if self.in_room() {
                        self.run_room();
                    } else if self.both_teams_play()
                        && self.seats.iter().all(|seat| seat.view.closed || seat.is_filled() && seat.view.ready)
                    {
                        if let Some(why) = self.start_conflict() {
                            self.error_all(why);
                        } else {
                            self.start_match();
                        }
                    }
                }
                _ => self.error(conn, "no ready check is running"),
            },
            NetMsg::StartDraft { mode } => {
                if !is_host {
                    self.error(conn, "only the lobby host may start the draft");
                } else if self.phase != SessionPhase::Lobby {
                    self.error(conn, "a draft or match is already running");
                } else if self.countdown.is_some() {
                    self.error(conn, "the match is about to start; cancel that before you open a draft");
                } else if self.seats.iter().any(|seat| seat.is_ai() || seat.view.closed) {
                    self.error(conn, "a draft needs a player in every seat");
                } else if let Some(why) = self.build_conflict() {
                    self.error_all(why);
                } else {
                    let players: Vec<DraftPlayer> = self
                        .seats
                        .iter()
                        .filter(|seat| seat.view.status != SeatStatus::Open)
                        .map(|seat| DraftPlayer {
                            player_id: seat.view.player_id,
                            name: seat.view.name.clone(),
                            elo: self.elo.rating(&seat.view.name),
                        })
                        .collect();
                    let seed = self.roll();
                    match DraftState::new(mode, self.cfg.team_size, players, seed) {
                        Ok(draft) => {
                            self.draft = Some(draft);
                            self.map_before_draft.clone_from(&self.map);
                            self.phase = SessionPhase::Drafting;
                            for seat in &mut self.seats {
                                seat.view.ready = false;
                            }
                            self.sync_draft_to_seats();
                            self.events.push(ServerEvent::DraftStarted { mode });
                            self.broadcast_lobby();
                        }
                        Err(err) => self.error(conn, err.to_string()),
                    }
                }
            }
            NetMsg::Draft(action) => {
                if self.phase == SessionPhase::Drafting {
                    self.draft_action(conn, pid, is_host, action);
                } else {
                    self.error(conn, "no draft is running");
                }
            }
            NetMsg::ForceStart => {
                if !is_host {
                    self.error(conn, "only the lobby host may force-start");
                } else if !matches!(self.phase, SessionPhase::Lobby | SessionPhase::Drafting) {
                    self.error(conn, "nothing to start");
                } else if !self.both_teams_play() {
                    self.error(conn, "both teams need a player");
                } else if let Some(why) = self.start_conflict() {
                    self.error_all(why);
                } else if self.countdown.is_none() {
                    self.begin_start();
                }
            }
            NetMsg::CancelStart => {
                if self.countdown.take().is_some() {
                    let name = self.seats[index].view.name.clone();
                    self.error_all(cancelled_by(&name));
                    self.broadcast_lobby();
                }
            }
            NetMsg::Commands { commands } => {
                if self.phase != SessionPhase::InMatch {
                    self.error(conn, "commands rejected: match has not started");
                } else if self.seats[index].view.status == SeatStatus::Connected
                    && !commands.is_empty()
                {
                    self.queue_commands(conn, pid, commands);
                }
            }
            NetMsg::StateHash { tick, hash } => {
                if self.phase == SessionPhase::InMatch {
                    self.record_hash(pid, tick, hash);
                }
            }
            NetMsg::SnapshotOffer {
                tick,
                state_hash,
                snapshot_bytes,
            } => self.snapshot_offer(conn, pid, tick, state_hash, snapshot_bytes),
            NetMsg::ResyncAck {
                tick,
                state_hash,
                ok,
            } => self.resync_ack(conn, Some(index), tick, state_hash, ok),
            NetMsg::RequestResync => self.request_resync(conn, index),
            NetMsg::WorldReady { match_id } => self.world_ready(pid, match_id),
            NetMsg::TacticalPause { paused, .. } => {
                if self.phase != SessionPhase::InMatch {
                    self.error(conn, "no match to pause");
                } else if paused == self.paused {
                    // Asking for the current state withdraws the vote for a change.
                    if self.pause_votes.remove(&pid) {
                        self.broadcast_pause_vote();
                    }
                } else if is_host && self.cfg.host_pause_override {
                    self.set_pause(paused, pid);
                } else {
                    if self.pause_votes.is_empty() {
                        self.pause_vote_since_ms = self.now_ms;
                    }
                    self.pause_votes.insert(pid);
                    self.settle_pause_vote(Some(pid));
                }
            }
            NetMsg::SetMatchRules { rules } => {
                if !is_host {
                    self.error(conn, "only the lobby host sets the match rules");
                } else if self.phase != SessionPhase::Lobby {
                    self.error(conn, "match rules are locked once the draft or match starts");
                } else {
                    self.rules = rules.sanitized();
                    // Start picks travel only through `ClaimStartSpot`, never the host's rules.
                    self.rules.team_start_assignments.clear();
                    let void = !self.rules.is_team_pick() && !self.start_picks.is_empty();
                    if void {
                        self.start_picks.clear();
                    }
                    self.broadcast_lobby();
                    if void {
                        self.send_team_start_picks(0);
                        self.send_team_start_picks(1);
                    }
                }
            }
            NetMsg::SwitchTeam { player_id } => {
                let whom = player_id.unwrap_or(pid);
                if whom != pid && !is_host {
                    self.error(conn, "only the lobby host moves other players");
                } else {
                    self.switch_team(conn, whom);
                }
            }
            NetMsg::SetMapSides { sides } => {
                if !is_host {
                    self.error(conn, "only the lobby host chooses the map sides");
                } else if self.phase != SessionPhase::Lobby {
                    self.error(conn, "map sides are locked once the draft or match starts");
                } else {
                    let (swapped, randomized) = (sides.swapped(self.session_id), sides == MapSides::Random);
                    let same_origin = randomized == self.sides_randomized;
                    self.sides_randomized = randomized;
                    if swapped != self.sides_swapped {
                        // The claimed starts lie on the side the team has just left.
                        self.sides_swapped = swapped;
                        self.start_picks.clear();
                        self.recompute_positions();
                        self.broadcast_lobby();
                        self.send_all_start_picks();
                    } else if !same_origin {
                        self.broadcast_lobby();
                    }
                }
            }
            NetMsg::SetMap { map } => {
                if self.may_set_up(conn, is_host, "change the map", false) {
                    self.set_map(conn, &map);
                }
            }
            NetMsg::SetSeatAi { player_id, difficulty, faction, closed } => {
                if self.may_set_up(conn, is_host, "change the seats", false) {
                    self.set_seat_ai(conn, player_id, difficulty, faction, closed);
                }
            }
            NetMsg::SetTeamSize { size } => {
                if self.may_set_up(conn, is_host, "change the team size", false) {
                    self.set_team_size(conn, size);
                }
            }
            NetMsg::SetListed { listed } => {
                if self.may_set_up(conn, is_host, "decide who can find this lobby", true) && listed != self.listed {
                    self.listed = listed;
                    self.broadcast_lobby();
                }
            }
            NetMsg::SetSpectatorPolicy(policy) => {
                if !is_host {
                    self.error(conn, "only the lobby host decides who may watch");
                } else if self.phase != SessionPhase::Lobby {
                    self.error(conn, "who may watch is locked once the draft or match starts");
                } else if policy != self.cfg.spectator_policy {
                    self.set_spectator_policy(policy);
                }
            }
            NetMsg::ClaimStartSpot { spot_index } => self.claim_start_spot(conn, pid, index, spot_index),
            NetMsg::AiCommands { player_id, commands } => {
                let driver = self.lobby().ai_driver();
                let target_ok = self.seat_index(player_id).is_some_and(|i| {
                    let t = &self.seats[i].view;
                    t.ai_takeover && t.status != SeatStatus::Connected
                });
                if self.phase != SessionPhase::InMatch {
                    self.error(conn, "AI orders rejected: match has not started");
                } else if driver != Some(pid) {
                    self.error(conn, "only the AI driver seat relays AI orders");
                } else if !target_ok {
                    self.error(conn, "that seat is not under AI takeover");
                } else if !commands.is_empty() {
                    self.queue_commands(conn, player_id, commands);
                }
            }
            NetMsg::TelestratorStroke { color_idx, mut points, .. } => {
                // A non-finite number has no JSON form: relayed, it would cut off every teammate.
                points.retain(|point| point.0.is_finite() && point.1.is_finite());
                if points.len() >= 2 {
                    points.truncate(TELESTRATOR_MAX_POINTS);
                    let team = self.seats[index].view.team;
                    let to: Vec<ConnId> = self
                        .seats
                        .iter()
                        .filter(|seat| seat.view.team == team && seat.view.player_id != pid)
                        .filter_map(|seat| seat.conn)
                        .collect();
                    self.send(
                        to,
                        NetMsg::TelestratorStroke {
                            team,
                            color_idx,
                            points,
                            from: Some(pid),
                        },
                    );
                }
            }
            NetMsg::RequestRematch { swap_sides } => {
                if self.phase != SessionPhase::Finished {
                    self.error(conn, "rematch needs a finished match");
                } else if is_host {
                    self.rematch(swap_sides);
                } else {
                    self.rematch_votes.insert(pid, swap_sides);
                    if self.rematch_votes.len() * 2 > self.connected_players() {
                        self.rematch(swap_sides);
                    }
                }
            }
            NetMsg::ReportResult { winning_team } => {
                if self.phase == SessionPhase::InMatch && winning_team < 2 {
                    self.result_votes.insert(pid, winning_team);
                    let agree = self
                        .result_votes
                        .values()
                        .filter(|team| **team == winning_team)
                        .count();
                    if agree * 2 > self.connected_players() {
                        self.finish(winning_team);
                    }
                }
            }
            NetMsg::SetEloVisibility { public } => {
                let name = self.seats[index].view.name.clone();
                if let Err(err) = self.elo.set_public(&name, public) {
                    self.events
                        .push(ServerEvent::Log(format!("elo store write failed: {err:#}")));
                }
            }
            NetMsg::Chat { text, team_only } => self.chat(conn, index, &text, team_only),
            NetMsg::Ping { seq } => self.send(vec![conn], NetMsg::Pong { seq }),
            NetMsg::Hello { .. } => self.error(conn, "already joined"),
            _ => self.error(conn, "that message is server-only"),
        }
    }

    fn draft_action(&mut self, conn: ConnId, pid: PlayerId, is_host: bool, action: DraftAction) {
        let ready_action = matches!(action, DraftAction::Ready { .. });
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        if let Err(err) = draft.apply(pid, is_host, action) {
            self.error(conn, format!("draft: {err}"));
            return;
        }
        self.sync_draft_to_seats();
        if ready_action {
            self.broadcast_ready_check();
        }
        if self.draft.as_ref().is_some_and(DraftState::is_complete) {
            if let Some(why) = self.start_conflict() {
                // Milestone 65: someone rejoined mid-draft on another build, or took an army of
                // the other side. Back to the lobby rather than launching a match that would
                // desync.
                self.draft = None;
                self.phase = SessionPhase::Lobby;
                for seat in &mut self.seats {
                    seat.view.ready = false;
                }
                self.error_all(why);
                self.broadcast_lobby();
            } else {
                self.start_match();
            }
        } else {
            self.broadcast_lobby();
        }
    }

    /// Milestone 65: two occupied seats announced different builds (see
    /// [`SessionLobby::build_conflict`]); no draft or match may start.
    fn build_conflict(&self) -> Option<String> {
        self.lobby().build_conflict()
    }

    /// Tell every connection (and the server log) why something was refused.
    fn error_all(&mut self, message: String) {
        self.events.push(ServerEvent::Log(message.clone()));
        self.tell_all(NetMsg::Error { message });
    }

    fn sync_draft_to_seats(&mut self) {
        let Some(draft) = &self.draft else {
            return;
        };
        let teams = draft.teams.clone();
        let ready = draft.ready.clone();
        let mut fresh: Vec<usize> = Vec::new();
        self.map.clone_from(&draft.map);
        let mut left: Vec<u8> = Vec::new();
        let allies_team = self.allies_team;
        for (index, seat) in self.seats.iter_mut().enumerate() {
            let pid = seat.view.player_id;
            if let Some(team) = teams.iter().position(|t| t.contains(&pid)) {
                let team = team as u8;
                if seat.view.team != team {
                    left.push(seat.view.team);
                    fresh.push(index);
                    seat.view.team = team;
                    seat.view.faction_code = stock_faction(team, allies_team).to_string();
                    // The old army's picks mean nothing to the new one.
                    seat.view.commanders.clear();
                    seat.view.bulletins.clear();
                    self.start_picks.remove(&pid);
                }
            }
            seat.view.ready = ready.contains(&pid);
        }
        if !left.is_empty() {
            // The armies that stayed say which side each team fights on.
            for index in fresh {
                self.fit_army(index);
            }
            // Whoever changed sides saw the old team's secret starts: that team picks again.
            // Both teams then get their own current picks (the newcomer has none yet).
            let seats = &self.seats;
            self.start_picks.retain(|pid, _| {
                seats.iter().any(|seat| seat.view.player_id == *pid && !left.contains(&seat.view.team))
            });
            self.send_all_start_picks();
        }
        self.recompute_positions();
    }

    /// Each team has somebody in it, a person or the AI.
    fn both_teams_play(&self) -> bool {
        let plays = |team: u8| self.seats.iter().any(|s| s.view.team == team && s.view.status != SeatStatus::Open);
        plays(0) && plays(1)
    }

    /// The lobby host's start: at once for one person, after a countdown for more.
    fn begin_start(&mut self) {
        let players = self.attendees();
        if players.len() < MIN_PLAYERS || self.cfg.start_countdown_ms == 0 {
            self.force_start();
            return;
        }
        let map = self.map.clone().unwrap_or_default();
        self.countdown = Some(StartCountdown::new(self.now_ms, self.cfg.start_countdown_ms, &map, players));
        self.told_countdown_ms = None;
        self.run_countdown();
    }

    /// Tell everybody about the next second before the start, or start the match.
    fn run_countdown(&mut self) {
        let Some(left_ms) = self.countdown.as_ref().map(|countdown| countdown.left_ms(self.now_ms)) else {
            return;
        };
        if left_ms == 0 {
            // Every change to the lobby went through `broadcast_lobby`, so it may still start.
            self.force_start();
        } else if self.told_countdown_ms != Some(left_ms) {
            self.told_countdown_ms = Some(left_ms);
            self.broadcast_lobby();
        }
    }

    /// Call the start off when the lobby is no longer the one it was for.
    fn check_countdown(&mut self) {
        if self.countdown.is_none() {
            return;
        }
        let (players, conflict) = (self.attendees(), self.start_conflict());
        let map = self.map.as_deref().unwrap_or_default();
        let broken = self.countdown.as_mut().and_then(|countdown| countdown.broken_by(map, players, conflict));
        if let Some(why) = broken {
            self.countdown = None;
            self.error_all(why);
        }
    }

    /// The people who play, as opposed to the AI and empty seats.
    fn attendees(&self) -> Vec<Attendee> {
        let there = self.seats.iter().filter(|seat| seat.conn.is_some());
        there
            .map(|seat| Attendee { seat: seat.view.player_id, name: seat.view.name.clone(), team: seat.view.team })
            .collect()
    }

    /// Start with the current teams, on a random map when a draft has not got to one yet.
    fn force_start(&mut self) {
        if self.map.is_none() {
            let pool = crate::draft::ranked_map_pool(self.cfg.team_size);
            let pick = (self.roll() % pool.len().max(1) as u64) as usize;
            self.map = pool.get(pick).cloned();
        }
        self.start_match();
    }

    fn start_match(&mut self) {
        self.countdown = None;
        if self.cfg.effective_spectator_delay() > 0 && !self.hiding() {
            self.feed.lobby = Some(self.spectator_lobby());
        }
        self.phase = SessionPhase::InMatch;
        self.match_id = self.roll();
        self.seed = self.roll();
        self.current_tick = 0;
        self.history.clear();
        self.pending.clear();
        self.pending_bytes.clear();
        self.pinged.clear();
        self.reports.clear();
        self.hash_log.clear();
        self.snapshot = None;
        self.jobs.clear();
        self.paused = false;
        self.desync_pause_since_ms = None;
        self.pause_votes.clear();
        self.result_votes.clear();
        self.rematch_votes.clear();
        self.winning_team = None;
        self.draft = None;
        for seat in &mut self.seats {
            seat.view.ready = false;
            seat.view.ai_takeover = false;
            seat.synced_at = 0;
            if seat.view.status != SeatStatus::Open {
                seat.view.status = if seat.is_ai() {
                    SeatStatus::AiTakeover
                } else if seat.conn.is_some() {
                    SeatStatus::Connected
                } else {
                    SeatStatus::Disconnected
                };
                seat.since_ms = self.now_ms;
            }
        }
        // An open seat has no army in the match. Told of one, every game would put one on the map
        // for it, of that seat's stock faction and with nobody to play it, and count the armies
        // after it one further on. (An automatch holds its seats for its players or the AI.)
        let automatch = self.is_automatch();
        let playing = self.seats.iter().filter(|seat| automatch || seat.view.status != SeatStatus::Open);
        self.playing = playing.map(|seat| seat.view.player_id).collect();
        self.recompute_positions();
        self.reset_clock();
        self.opening = (self.cfg.opening_hold_ms > 0 && self.cfg.tick_hz > 0).then(|| Opening {
            since_ms: self.now_ms,
            ready: BTreeSet::new(),
            count_from_ms: None,
        });
        // Milestone 47: the teams' secret start picks go out only now, in the match rules.
        if self.rules.is_team_pick() {
            let mut picks = self.team_start_assignments();
            if automatch {
                self.fill_start_picks(&mut picks);
            }
            self.rules.team_start_assignments = picks;
        }
        let lobby = self.lobby();
        self.tell_all(NetMsg::MatchStart { lobby });
        self.notify_spectators();
        self.events.push(ServerEvent::MatchStarted {
            match_id: self.match_id,
            map: self.map.clone(),
        });
        // The first tick hands the AI its own armies, as it does a dropped player's.
        for index in 0..self.seats.len() {
            if self.seats[index].is_ai() {
                self.set_ai_takeover(index, true);
            }
        }
        self.broadcast_roster(None);
    }

    /// Tally of the open pause vote: each team's voters against half of its connected
    /// players ([`pause_votes_needed`]).
    fn pause_tally(&self) -> PauseVoteTally {
        let mut connected = [0usize; 2];
        let mut yes = [0usize; 2];
        for seat in &self.seats {
            let team = usize::from(seat.view.team.min(1));
            if seat.conn.is_some() {
                connected[team] += 1;
                if self.pause_votes.contains(&seat.view.player_id) {
                    yes[team] += 1;
                }
            }
        }
        let clamp = |n: usize| n.min(usize::from(u8::MAX)) as u8;
        PauseVoteTally {
            team0_yes: clamp(yes[0]),
            team0_needed: clamp(pause_votes_needed(connected[0])),
            team1_yes: clamp(yes[1]),
            team1_needed: clamp(pause_votes_needed(connected[1])),
            voters: self.pause_votes.iter().copied().collect(),
        }
    }

    fn broadcast_pause_vote(&mut self) {
        let msg = NetMsg::TacticalPauseVote {
            target_paused: !self.paused,
            tally: self.pause_tally(),
        };
        self.tell_all(msg);
    }

    /// Switch the pause when half of each team voted for it; otherwise share the tally.
    fn settle_pause_vote(&mut self, by: Option<PlayerId>) {
        let tally = self.pause_tally();
        if tally.passes() {
            let by = by.or_else(|| tally.voters.first().copied()).unwrap_or(0);
            self.set_pause(!self.paused, by);
        } else {
            self.broadcast_pause_vote();
        }
    }

    fn set_pause(&mut self, paused: bool, by: PlayerId) {
        self.paused = paused;
        self.desync_pause_since_ms = None;
        self.pause_votes.clear();
        self.reset_clock();
        self.tell_all(NetMsg::TacticalPause { paused, by });
        self.notify_spectators();
        self.events.push(ServerEvent::Paused { paused, by });
    }

    fn finish(&mut self, winning_team: u8) {
        self.phase = SessionPhase::Finished;
        self.winning_team = Some(winning_team);
        self.result_votes.clear();
        let team_names = |team: u8| -> Vec<String> {
            self.seats
                .iter()
                .filter(|seat| seat.view.status != SeatStatus::Open && seat.view.team == team)
                .map(|seat| seat.view.name.clone())
                .collect()
        };
        let teams = [team_names(0), team_names(1)];
        // Result first, then each player's private rating.
        self.tell_all(NetMsg::MatchFinished { winning_team });
        // Beating the AI says nothing about anybody's rating.
        let rated = if self.seats.iter().any(Seat::is_ai) {
            Ok(Vec::new())
        } else {
            self.elo.apply_match([&teams[0], &teams[1]], winning_team)
        };
        match rated {
            Ok(changes) if changes.is_empty() => {}
            Ok(changes) => {
                let board = self.elo.public_board();
                for seat in &self.seats {
                    let (Some(conn), Some(change)) = (
                        seat.conn,
                        changes.iter().find(|change| change.name == seat.view.name),
                    ) else {
                        continue;
                    };
                    self.out.push(Outbound::Send {
                        to: vec![conn],
                        msg: NetMsg::PrivateEloStore {
                            rating: change.new,
                            delta: change.delta(),
                            games: change.games,
                            public_board: board.clone(),
                        },
                    });
                }
                self.events.push(ServerEvent::EloUpdated(changes));
            }
            Err(err) => self
                .events
                .push(ServerEvent::Log(format!("elo update failed: {err:#}"))),
        }
        self.events
            .push(ServerEvent::MatchFinished { winning_team });
        if self.cfg.save_replays
            && let Some(dir) = self.cfg.data_dir.clone()
        {
            match self.save_replay(&dir) {
                Ok(path) => self.events.push(ServerEvent::ReplaySaved(path)),
                Err(err) => self
                    .events
                    .push(ServerEvent::Log(format!("replay archive failed: {err:#}"))),
            }
        }
        self.broadcast_lobby();
    }

    /// Write [`Self::replay_archive`] to `<dir>/replays/<session>-<match>.json`.
    pub fn save_replay(&self, dir: &std::path::Path) -> anyhow::Result<PathBuf> {
        let folder = dir.join("replays");
        std::fs::create_dir_all(&folder)?;
        let path = folder.join(format!(
            "{:016x}-{:016x}.json",
            self.session_id, self.match_id
        ));
        std::fs::write(&path, serde_json::to_vec(&self.replay_archive())?)?;
        Ok(path)
    }

    /// Milestone 47: a seat claims a start on its team's side (Team Pick).
    fn claim_start_spot(&mut self, conn: ConnId, pid: PlayerId, index: usize, spot_index: usize) {
        if !matches!(self.phase, SessionPhase::Lobby | SessionPhase::Drafting) {
            self.error(conn, "start spots are locked once the match starts");
            return;
        }
        if !self.rules.is_team_pick() {
            self.error(conn, "this lobby does not use Team Pick starts");
            return;
        }
        if spot_index >= self.cfg.team_size.per_team() {
            self.error(conn, "no such start on your side");
            return;
        }
        let team = self.seats[index].view.team;
        let clash = self.start_picks.iter().any(|(&other, &spot)| {
            other != pid
                && spot == spot_index
                && self.seat_index(other).is_some_and(|i| self.seats[i].view.team == team)
        });
        if clash {
            self.error(conn, "a teammate already claimed that start");
            return;
        }
        if self.start_picks.get(&pid) == Some(&spot_index) {
            self.start_picks.remove(&pid);
        } else {
            self.start_picks.insert(pid, spot_index);
        }
        self.send_team_start_picks(team);
    }

    /// Tell the seats of `team` (and only them) their team's start picks.
    fn send_team_start_picks(&mut self, team: u8) {
        let members: Vec<PlayerId> =
            self.seats.iter().filter(|s| s.view.team == team).map(|s| s.view.player_id).collect();
        let picks: Vec<(PlayerId, usize)> = self
            .start_picks
            .iter()
            .filter(|(p, _)| members.contains(p))
            .map(|(&p, &k)| (p, k))
            .collect();
        let to: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, role)| matches!(role, Role::Player(p) if members.contains(p)))
            .map(|(&c, _)| c)
            .collect();
        self.send(to, NetMsg::TeamStartPicks { team, picks });
    }

    /// A (re)joining player learns their own team's picks so far, never the other team's.
    fn send_own_start_picks(&mut self, conn: ConnId, index: usize) {
        if !self.rules.is_team_pick()
            || self.start_picks.is_empty()
            || !matches!(self.phase, SessionPhase::Lobby | SessionPhase::Drafting)
        {
            return;
        }
        let team = self.seats[index].view.team;
        let picks: Vec<(PlayerId, usize)> = self
            .start_picks
            .iter()
            .filter(|(pid, _)| self.seat_index(**pid).is_some_and(|i| self.seats[i].view.team == team))
            .map(|(&pid, &spot)| (pid, spot))
            .collect();
        if !picks.is_empty() {
            self.send(vec![conn], NetMsg::TeamStartPicks { team, picks });
        }
    }

    /// Issue #63: every automatch seat that let the countdown run out without a start gets the
    /// lowest one its team has left, in seat order. The sim would put it there anyway
    /// (`poz2_sim`'s `resolve_team_start_slots`); so the match and its replay say who starts where.
    fn fill_start_picks(&self, picks: &mut Vec<(poz2_sim::PlayerId, usize)>) {
        let mut ids = self.playing.clone();
        ids.sort_unstable();
        let teams: Vec<Option<u8>> =
            ids.iter().map(|pid| self.seat_index(*pid).map(|i| self.seats[i].view.team)).collect();
        let team = |sim: poz2_sim::PlayerId| teams.get(usize::from(sim)).copied().flatten();
        for sim in (0..ids.len()).map(|sim| sim as poz2_sim::PlayerId) {
            if picks.iter().any(|(p, _)| *p == sim) {
                continue;
            }
            let taken = |spot: usize| picks.iter().any(|&(p, s)| s == spot && team(p) == team(sim));
            if let Some(spot) = (0..self.cfg.team_size.per_team()).find(|&spot| !taken(spot)) {
                picks.push((sim, spot));
            }
        }
        picks.sort_unstable();
    }

    /// The finished Team Pick assignments for the sim: `(sim player, spot)`, where sim
    /// players are the seats in ascending id order. Picks of seats that changed team or
    /// clash with a teammate's are dropped (the sim gives them a free start).
    fn team_start_assignments(&self) -> Vec<(poz2_sim::PlayerId, usize)> {
        let mut ids: Vec<PlayerId> = self.playing.clone();
        if ids.is_empty() {
            ids.extend(self.seats.iter().map(|s| s.view.player_id));
        }
        ids.sort_unstable();
        let mut used: BTreeSet<(u8, usize)> = BTreeSet::new();
        let mut out = Vec::new();
        for (sim, pid) in ids.iter().enumerate() {
            let Some(&spot) = self.start_picks.get(pid) else {
                continue;
            };
            let Some(i) = self.seat_index(*pid) else {
                continue;
            };
            if used.insert((self.seats[i].view.team, spot)) {
                out.push((sim as poz2_sim::PlayerId, spot));
            }
        }
        out
    }

    fn rematch(&mut self, swap_sides: bool) {
        self.start_picks.clear();
        self.rules.team_start_assignments.clear();
        self.sides_swapped ^= swap_sides;
        self.sides_randomized &= !swap_sides;
        self.phase = SessionPhase::Lobby;
        self.playing.clear();
        self.rematch_votes.clear();
        self.winning_team = None;
        for seat in &mut self.seats {
            seat.view.ready = seat.is_ai();
        }
        // Players who dropped in the last match and never came back open their seats again;
        // otherwise the next match would start with a seat nobody (not even the AI) plays.
        for index in 0..self.seats.len() {
            if !self.seats[index].is_ai() && self.seats[index].conn.is_none() && self.seats[index].view.status != SeatStatus::Open {
                self.free_seat(index);
            }
            self.seats[index].view.ai_takeover = false;
        }
        self.recompute_positions();
        self.send_lobby_views(|lobby| NetMsg::Rematch { swap_sides, lobby });
        self.send_all_start_picks();
        self.events.push(ServerEvent::Rematch { swap_sides });
    }

    /// `text` as the others may read it, or `None` when there is nothing to pass on: it was
    /// blank, or this connection sends too much and has been told so.
    fn chat_line(&mut self, conn: ConnId, text: &str) -> Option<String> {
        let text = clean_chat(text)?;
        if self.chat_limits.entry(conn).or_default().allow(self.now_ms) {
            return Some(text);
        }
        self.error(conn, CHAT_TOO_FAST);
        None
    }

    /// A player's line. A team line goes to the players of that team and nobody else, not even
    /// late to the spectators.
    fn chat(&mut self, conn: ConnId, index: usize, text: &str, team_only: bool) {
        let Some(text) = self.chat_line(conn, text) else {
            return;
        };
        let team = self.seats[index].view.team;
        let msg = NetMsg::ChatFrom {
            sender: self.seats[index].view.name.clone(),
            text,
            team_only,
            sender_team: Some(team),
        };
        if team_only {
            let to = self.seats.iter().filter(|seat| seat.view.team == team).filter_map(|seat| seat.conn).collect();
            self.send(to, msg);
        } else {
            self.tell_all(msg);
        }
    }

    // ---- lockstep verification and resync ------------------------------------------------

    /// Queue a player's orders for the next tick. Orders with no JSON form (an infinite
    /// coordinate) or beyond the per-tick budget are refused: sealed, they would make the
    /// tick unreadable for every other peer.
    fn queue_commands(&mut self, conn: ConnId, pid: PlayerId, commands: Vec<SimCommand>) {
        let Some(size) = wire_size(&commands) else {
            self.error(conn, "orders refused: they hold a value that cannot be sent");
            return;
        };
        let queued = self.pending_bytes.entry(pid).or_default();
        if *queued + size > MAX_PLAYER_TICK_BYTES {
            self.error(conn, "orders refused: too many for one tick");
            return;
        }
        *queued += size;
        self.pending.entry(pid).or_default().extend(commands);
    }

    fn record_hash(&mut self, pid: PlayerId, tick: u64, hash: u64) {
        let Some(index) = self.seat_index(pid) else {
            return;
        };
        if self.seats[index].view.status != SeatStatus::Connected
            || tick == 0
            || tick > self.current_tick
            || !tick.is_multiple_of(self.cfg.hash_interval.max(1))
        {
            return;
        }
        if let Some(&expected) = self.hash_log.get(&tick) {
            if expected != hash {
                self.desync(tick, expected, vec![(pid, hash)]);
            }
            return;
        }
        // The first report of a tick stands.
        self.reports.entry(tick).or_default().entry(pid).or_insert(hash);
        self.finalize(tick, false);
    }

    /// Settle `tick` once every in-sync player reported (or, with `force` for stale rounds,
    /// once more than half of them did): the majority hash wins, ties go to the group holding
    /// the lowest player id, and everyone else is resynced.
    fn finalize(&mut self, tick: u64, force: bool) {
        let Some(round) = self.reports.get(&tick) else {
            return;
        };
        // A seat resynced to a later tick never reports this one.
        let expected: Vec<PlayerId> = self
            .in_sync_players()
            .into_iter()
            .filter(|pid| self.seat_index(*pid).is_some_and(|i| self.seats[i].synced_at < tick))
            .collect();
        let reported = expected.iter().filter(|pid| round.contains_key(pid)).count();
        let settled = if force { reported * 2 > expected.len() } else { reported == expected.len() };
        if !settled {
            return;
        }
        let Some(round) = self.reports.remove(&tick) else {
            return;
        };
        let mut groups: BTreeMap<u64, (usize, PlayerId)> = BTreeMap::new();
        for (pid, hash) in &round {
            let group = groups.entry(*hash).or_insert((0, *pid));
            group.0 += 1;
            group.1 = group.1.min(*pid);
        }
        let Some((&agreed, _)) = groups
            .iter()
            .max_by(|a, b| a.1.0.cmp(&b.1.0).then(b.1.1.cmp(&a.1.1)))
        else {
            return;
        };
        self.hash_log.insert(tick, agreed);
        while self.hash_log.len() > HASH_LOG_KEEP {
            self.hash_log.pop_first();
        }
        let diverged: Vec<(PlayerId, u64)> = round.into_iter().filter(|(_, hash)| *hash != agreed).collect();
        self.desync(tick, agreed, diverged);
    }

    fn recheck_rounds(&mut self) {
        let ticks: Vec<u64> = self.reports.keys().copied().collect();
        for tick in ticks {
            self.finalize(tick, false);
        }
    }

    fn drop_reports_of(&mut self, pid: PlayerId) {
        self.forget_reports(&[pid]);
        self.recheck_rounds();
    }

    fn forget_reports(&mut self, pids: &[PlayerId]) {
        for round in self.reports.values_mut() {
            round.retain(|pid, _| !pids.contains(pid));
        }
        self.reports.retain(|_, round| !round.is_empty());
    }

    /// Report and resync every player whose hash of `tick` differs from the agreed one. All
    /// of them are marked before any later round is looked at, so each is reported at the
    /// first compared tick it diverged on and none is asked for a healthy snapshot.
    fn desync(&mut self, tick: u64, expected: u64, diverged: Vec<(PlayerId, u64)>) {
        let last_good = self.hash_log.range(..tick).next_back().map_or(0, |(t, _)| *t);
        let mut marked: Vec<PlayerId> = Vec::new();
        for (pid, got) in diverged {
            let Some(index) = self.seat_index(pid) else {
                continue;
            };
            if self.seats[index].view.status != SeatStatus::Connected {
                continue;
            }
            self.seats[index].view.status = SeatStatus::Resyncing;
            self.seats[index].since_ms = self.now_ms;
            marked.push(pid);
            self.events.push(ServerEvent::DesyncDetected {
                tick,
                player_id: pid,
                expected,
                got,
            });
            self.events.push(ServerEvent::Log(format!(
                "desync: player {pid} ({}) at tick {tick} hashed {got:016x}, agreed {expected:016x} \
                 (last agreed tick before it: {last_good}; server is at tick {}, {} ticks later); resyncing",
                self.seats[index].view.name,
                self.current_tick,
                self.current_tick.saturating_sub(tick)
            )));
            self.tell_all(NetMsg::DesyncDetected {
                tick,
                player_id: pid,
                expected,
                got,
            });
            self.broadcast_seat(index);
        }
        if marked.is_empty() {
            return;
        }
        self.forget_reports(&marked);
        let names = marked.iter().filter_map(|pid| self.seat_index(*pid)).map(|i| self.seats[i].view.name.clone());
        let names = names.collect();
        self.tell_all(NetMsg::DesyncAlert { tick, players: marked.clone(), names });
        self.pause_for_desync(marked[0]);
        for pid in marked {
            if let Some(conn) = self.seat_index(pid).and_then(|i| self.seats[i].conn) {
                // A snapshot this peer promised would carry its diverged world.
                self.reroute_from(conn);
                self.start_job(conn, ResyncReason::Desync);
            }
        }
        self.recheck_rounds();
    }

    /// Nobody plays on in a match that is two matches. A pause the players called stays theirs.
    fn pause_for_desync(&mut self, by: PlayerId) {
        if !self.paused {
            self.set_pause(true, by);
            self.desync_pause_since_ms = Some(self.now_ms);
        }
    }

    /// Whether a seat still waits for the match's world after a desync.
    fn desynced_seats(&self) -> Vec<usize> {
        (0..self.seats.len())
            .filter(|&i| {
                self.seats[i].view.status == SeatStatus::Resyncing
                    && self.jobs.iter().any(|job| {
                        job.reason == ResyncReason::Desync && Some(job.target) == self.seats[i].conn
                    })
            })
            .collect()
    }

    /// Go on with the match once every desynced player is back in step or gone.
    fn settle_desync_pause(&mut self) {
        if self.phase != SessionPhase::InMatch
            || self.desync_pause_since_ms.is_none()
            || !self.desynced_seats().is_empty()
        {
            return;
        }
        self.tell_all(NetMsg::DesyncResolved { tick: self.current_tick });
        let by = self.lobby_host().unwrap_or_default();
        self.set_pause(false, by);
    }

    /// A game that cannot load the match's world does not hold the others up for ever: it is let
    /// go, and may reconnect.
    fn end_overdue_desync_pause(&mut self) {
        let Some(since) = self.desync_pause_since_ms else {
            return;
        };
        if self.now_ms.saturating_sub(since) < DESYNC_PAUSE_MAX_MS {
            return;
        }
        let overdue: Vec<ConnId> = self.desynced_seats().into_iter().filter_map(|i| self.seats[i].conn).collect();
        for conn in overdue {
            self.drop_conn(conn, reject::RESYNC_OVERDUE);
        }
    }

    /// A player asked for the match's world. Their own is as good as lost: it reports no more
    /// hashes and serves nobody until it is replaced.
    fn request_resync(&mut self, conn: ConnId, index: usize) {
        if self.phase != SessionPhase::InMatch {
            self.error(conn, "no match to resync with");
            return;
        }
        if self.seats[index].view.status != SeatStatus::Connected || self.jobs.iter().any(|job| job.target == conn) {
            return;
        }
        let pid = self.seats[index].view.player_id;
        self.seats[index].view.status = SeatStatus::Resyncing;
        self.seats[index].since_ms = self.now_ms;
        self.broadcast_seat(index);
        self.forget_reports(&[pid]);
        self.reroute_from(conn);
        self.start_job(conn, ResyncReason::Desync);
        self.recheck_rounds();
    }

    fn start_job(&mut self, target: ConnId, reason: ResyncReason) {
        self.jobs.retain(|job| job.target != target);
        self.jobs.push(ResyncJob {
            target,
            reason,
            state: JobState::Sent { provider: None, cached: false },
            attempts: 0,
            tried: Vec::new(),
            late: Vec::new(),
            skip_cached: false,
        });
        let index = self.jobs.len() - 1;
        self.route_job(index);
    }

    /// Ask a healthy peer for a snapshot, or fall back to the cached snapshot / full replay.
    fn route_job(&mut self, index: usize) {
        let target = self.jobs[index].target;
        let reason = self.jobs[index].reason;
        let mut exclude = self.jobs[index].tried.clone();
        exclude.push(target);
        if let Some(provider) = self.healthy_provider(&exclude) {
            let already_asked = self.jobs.iter().enumerate().any(|(i, job)| {
                i != index
                    && matches!(job.state, JobState::Waiting { provider: p, .. } if p == provider)
            });
            self.jobs[index].state = JobState::Waiting {
                provider,
                since_ms: self.now_ms,
            };
            if !already_asked {
                self.send(vec![provider], NetMsg::SnapshotRequest { reason });
            }
            return;
        }
        let from_start = self.history_covers(0);
        // A cached snapshot is no use once the agreed hashes disprove it, when ticks after it
        // are missing, or when this very target already failed on it.
        let snapshot = self.snapshot.clone().filter(|snap| {
            let disproved = self.hash_log.get(&snap.tick).is_some_and(|agreed| *agreed != snap.state_hash);
            !from_start || (!disproved && self.history_covers(snap.tick) && !self.jobs[index].skip_cached)
        });
        self.jobs[index].state = JobState::Sent { provider: None, cached: snapshot.is_some() };
        match snapshot {
            Some(snap) => {
                self.send_resync(target, snap.tick, snap.state_hash, snap.bytes, ResyncBase::Snapshot, reason);
            }
            None => {
                let start_hash = self.hash_log.get(&0).copied().unwrap_or(0);
                self.send_resync(target, 0, start_hash, Vec::new(), ResyncBase::FromStart, reason);
            }
        }
    }

    /// Send a world to resync from and every tick after it. What does not fit into the
    /// [`NetMsg::ResyncSnapshot`] frame follows as ordinary ticks, in order.
    fn send_resync(
        &mut self,
        to: ConnId,
        tick: u64,
        state_hash: u64,
        snapshot_bytes: Vec<u8>,
        base: ResyncBase,
        reason: ResyncReason,
    ) {
        let encoded = snapshot_bytes.len().div_ceil(3) * 4 + 1024;
        let budget = MAX_FRAME_BYTES.saturating_sub(encoded).min(CATCH_UP_FRAME_BYTES);
        let mut catch_up = self.catch_up_after(tick);
        let mut used = 0usize;
        let fits = catch_up
            .iter()
            .take_while(|bundle| {
                used += json_len(bundle) + 1;
                used <= budget
            })
            .count();
        let rest = catch_up.split_off(fits);
        self.send(
            vec![to],
            NetMsg::ResyncSnapshot {
                tick,
                state_hash,
                snapshot_bytes,
                catch_up,
                base,
                reason,
            },
        );
        for bundle in rest {
            self.send(vec![to], NetMsg::Tick(bundle));
        }
    }

    fn snapshot_offer(
        &mut self,
        conn: ConnId,
        pid: PlayerId,
        tick: u64,
        state_hash: u64,
        bytes: Vec<u8>,
    ) {
        let waiting: Vec<usize> = (0..self.jobs.len())
            .filter(|&i| {
                matches!(self.jobs[i].state, JobState::Waiting { provider, .. }
                    if provider == conn || self.jobs[i].late.contains(&conn))
            })
            .collect();
        if waiting.is_empty() {
            return;
        }
        let bad = !self.history_covers(tick)
            || self
                .hash_log
                .get(&tick)
                .is_some_and(|expected| *expected != state_hash);
        if bad {
            let expected = self.hash_log.get(&tick).copied();
            for &i in &waiting {
                self.jobs[i].tried.push(conn);
                self.jobs[i].late.retain(|late| *late != conn);
            }
            for &i in &waiting {
                self.route_job(i);
            }
            if let Some(expected) = expected {
                self.desync(tick, expected, vec![(pid, state_hash)]);
            }
            return;
        }
        if self.snapshot.as_ref().is_none_or(|snap| snap.tick <= tick) {
            self.snapshot = Some(Snapshot {
                tick,
                state_hash,
                bytes: bytes.clone(),
            });
        }
        for i in waiting {
            let job = &mut self.jobs[i];
            job.state = JobState::Sent {
                provider: Some(conn),
                cached: false,
            };
            let (target, reason) = (job.target, job.reason);
            self.send_resync(target, tick, state_hash, bytes.clone(), ResyncBase::Snapshot, reason);
        }
    }

    fn resync_ack(
        &mut self,
        conn: ConnId,
        seat: Option<usize>,
        tick: u64,
        state_hash: u64,
        ok: bool,
    ) {
        let Some(job_index) = self
            .jobs
            .iter()
            .position(|job| job.target == conn && matches!(job.state, JobState::Sent { .. }))
        else {
            return;
        };
        let consistent = tick <= self.current_tick
            && self
                .known_hash(tick)
                .is_none_or(|expected| expected == state_hash);
        if !ok || !consistent {
            let job = &mut self.jobs[job_index];
            job.attempts += 1;
            if let JobState::Sent { provider, cached } = job.state {
                job.tried.extend(provider);
                job.skip_cached |= cached;
            }
            if job.attempts >= MAX_RESYNC_ATTEMPTS {
                self.jobs.remove(job_index);
                self.drop_conn(conn, reject::RESYNC_FAILED);
                return;
            }
            self.route_job(job_index);
            return;
        }
        let job = self.jobs.remove(job_index);
        if let Some(index) = seat {
            self.seats[index].synced_at = tick;
            self.set_connected(index);
        }
        self.events.push(ServerEvent::Resynced {
            player_id: seat.map(|index| self.seats[index].view.player_id),
            tick,
            reason: job.reason,
        });
        self.settle_desync_pause();
    }

    /// Mark a seat in sync and, if the AI held it, hand the army back through the lockstep.
    fn set_connected(&mut self, index: usize) {
        self.seats[index].view.status = SeatStatus::Connected;
        if self.seats[index].view.ai_takeover {
            self.set_ai_takeover(index, false);
        } else {
            self.broadcast_seat(index);
        }
    }

    fn set_ai_takeover(&mut self, index: usize, enabled: bool) {
        let pid = self.seats[index].view.player_id;
        self.seats[index].view.ai_takeover = enabled;
        if enabled {
            self.seats[index].view.status = SeatStatus::AiTakeover;
        }
        self.pending
            .entry(pid)
            .or_default()
            .push(SimCommand::SetAiTakeover { enabled });
        self.events.push(ServerEvent::AiTakeover {
            player_id: pid,
            enabled,
        });
        self.broadcast_seat(index);
    }

    // ---- helpers -------------------------------------------------------------------------

    fn roll(&mut self) -> u64 {
        self.rng = self.rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        splitmix64(self.rng)
    }

    fn reset_clock(&mut self) {
        self.clock_base_ms = self.now_ms;
        self.clock_ticks = 0;
    }

    fn seat_index(&self, pid: PlayerId) -> Option<usize> {
        self.seats
            .iter()
            .position(|seat| seat.view.player_id == pid)
    }

    /// Who sets the lobby up: the hosting player, or else whoever has been here longest as host.
    /// When they leave, the lowest seat takes over.
    fn lobby_host(&self) -> Option<PlayerId> {
        if let Some(host) = self.cfg.host_player
            && self
                .seats
                .iter()
                .any(|seat| seat.view.player_id == host && seat.view.status != SeatStatus::Open)
        {
            return Some(host);
        }
        let here = || self.seats.iter().filter(|seat| seat.conn.is_some()).map(|seat| seat.view.player_id);
        self.host.filter(|host| here().any(|pid| pid == *host)).or_else(|| here().min())
    }

    fn spectator_count(&self) -> usize {
        self.conns
            .values()
            .filter(|role| matches!(role, Role::Spectator(_)))
            .count()
    }

    fn connected_players(&self) -> usize {
        self.seats.iter().filter(|seat| seat.conn.is_some()).count()
    }

    fn in_sync_players(&self) -> Vec<PlayerId> {
        self.seats
            .iter()
            .filter(|seat| seat.conn.is_some() && seat.view.status == SeatStatus::Connected)
            .map(|seat| seat.view.player_id)
            .collect()
    }

    fn healthy_provider(&self, exclude: &[ConnId]) -> Option<ConnId> {
        self.seats
            .iter()
            .filter(|seat| seat.view.status == SeatStatus::Connected)
            .filter_map(|seat| seat.conn)
            .find(|conn| !exclude.contains(conn))
    }

    fn known_hash(&self, tick: u64) -> Option<u64> {
        self.hash_log.get(&tick).copied().or_else(|| {
            self.snapshot
                .as_ref()
                .filter(|snap| snap.tick == tick)
                .map(|snap| snap.state_hash)
        })
    }

    fn history_covers(&self, after: u64) -> bool {
        let start = self.history.partition_point(|bundle| bundle.tick <= after);
        let tail = &self.history[start..];
        self.current_tick.checked_sub(after) == Some(tail.len() as u64)
    }

    fn catch_up_after(&self, tick: u64) -> Vec<TickBundle> {
        let start = self.history.partition_point(|bundle| bundle.tick <= tick);
        self.history[start..].to_vec()
    }

    fn all_conns(&self) -> Vec<ConnId> {
        self.conns
            .iter()
            .filter(|(_, role)| !matches!(role, Role::Pending))
            .map(|(conn, _)| *conn)
            .collect()
    }

    fn player_conns(&self) -> Vec<ConnId> {
        self.conns.iter().filter(|(_, role)| matches!(role, Role::Player(_))).map(|(conn, _)| *conn).collect()
    }

    fn spectator_conns(&self) -> Vec<ConnId> {
        self.conns.iter().filter(|(_, role)| matches!(role, Role::Spectator(_))).map(|(conn, _)| *conn).collect()
    }

    // ---- delayed spectators ----------------------------------------------------------------

    /// Whether something is going on that spectators may not know yet.
    fn hiding(&self) -> bool {
        self.cfg.effective_spectator_delay() > 0 && (self.phase == SessionPhase::InMatch || !self.feed.held.is_empty())
    }

    /// Tell the players now, and the spectators when it is their turn.
    fn tell_all(&mut self, msg: NetMsg) {
        if self.hiding() {
            let players = self.player_conns();
            self.send(players, msg.clone());
            self.hold(msg);
        } else {
            let all = self.all_conns();
            self.send(all, msg);
        }
    }

    fn hold(&mut self, msg: NetMsg) {
        self.feed.held.push_back((self.feed.clock, msg));
        if self.phase != SessionPhase::InMatch && self.cfg.tick_hz == 0 {
            // No clock runs here, and there is no match left to give away.
            self.feed.clock += self.cfg.effective_spectator_delay();
        }
        self.release_held();
    }

    /// Send the spectators what has been held back long enough.
    fn release_held(&mut self) {
        let delay = self.cfg.effective_spectator_delay();
        while self.feed.held.front().is_some_and(|(at, _)| at + delay <= self.feed.clock) {
            let Some((_, msg)) = self.feed.held.pop_front() else {
                break;
            };
            match &msg {
                NetMsg::MatchStart { lobby } => {
                    self.feed.lobby = Some(lobby.clone());
                    self.feed.start = Some(lobby.clone());
                    self.feed.ticks.clear();
                }
                NetMsg::Tick(bundle) => self.feed.ticks.push(bundle.clone()),
                NetMsg::Lobby(lobby) => self.feed.lobby = Some(lobby.clone()),
                NetMsg::SeatStatus { player_id, status, ai_takeover } => {
                    let seats = self.feed.lobby.iter_mut().flat_map(|lobby| &mut lobby.seats);
                    if let Some(seat) = seats.into_iter().find(|seat| seat.player_id == *player_id) {
                        (seat.status, seat.ai_takeover) = (*status, *ai_takeover);
                    }
                }
                NetMsg::Rematch { lobby, .. } => {
                    self.feed.lobby = Some(lobby.clone());
                    self.feed.start = None;
                    self.feed.ticks.clear();
                }
                _ => {}
            }
            let to = self.spectator_conns();
            self.send(to, msg);
        }
        if !self.hiding() {
            // They know all there is to know.
            self.feed.lobby = None;
            self.feed.start = None;
            self.feed.ticks = Vec::new();
            self.feed.incomplete = false;
        }
    }

    /// After the match the feed's clock goes by the wall, until spectators have seen the end.
    fn run_feed_clock(&mut self) {
        if self.phase == SessionPhase::InMatch || self.cfg.tick_hz == 0 || self.feed.held.is_empty() {
            self.feed.clock_ms = self.now_ms;
            return;
        }
        let hz = u64::from(self.cfg.tick_hz);
        let steps = self.now_ms.saturating_sub(self.feed.clock_ms) * hz / 1000;
        if steps > 0 {
            self.feed.clock += steps;
            self.feed.clock_ms += steps * 1000 / hz;
            self.release_held();
        }
    }

    /// A new spectator gets the match from its start up to where the others are, and then who is
    /// in it by now: the lobby it started with knows nobody who has dropped since.
    fn show_match_so_far(&mut self, conn: ConnId) {
        let Some(lobby) = self.feed.start.clone() else {
            return; // the others are waiting for it to begin as well
        };
        self.send(vec![conn], NetMsg::MatchStart { lobby });
        for bundle in self.feed.ticks.clone() {
            self.send(vec![conn], NetMsg::Tick(bundle));
        }
        if let Some(lobby) = self.feed.lobby.clone() {
            self.send(vec![conn], NetMsg::Lobby(lobby));
        }
    }

    /// How far behind spectators are and when their match begins.
    fn feed_notice(&self) -> NetMsg {
        let delay = self.cfg.effective_spectator_delay();
        let starts_in_ticks = self
            .feed
            .held
            .iter()
            .find(|(_, msg)| matches!(msg, NetMsg::MatchStart { .. }))
            .map_or(0, |(at, _)| (at + delay).saturating_sub(self.feed.clock));
        NetMsg::SpectatorFeed {
            delay_ticks: delay,
            starts_in_ticks,
            on_hold: self.phase == SessionPhase::InMatch && self.paused,
        }
    }

    /// Only between matches: the players of a running one agreed to its policy.
    fn set_spectator_policy(&mut self, policy: SpectatorPolicy) {
        self.cfg.spectator_policy = policy;
        // Without a delay, whatever was still held back of the last match comes out now.
        self.release_held();
        let players = self.player_conns();
        for conn in players {
            self.tell_spectator_policy(conn);
        }
        let watching = self.spectator_conns();
        if policy == SpectatorPolicy::Disabled {
            for conn in watching {
                self.drop_conn(conn, reject::SPECTATING_DISABLED);
            }
        } else {
            let notice = self.feed_notice();
            self.send(watching, notice);
        }
    }

    /// Tell the player on `conn` who may watch. A client on another build may not know the
    /// message, and a peer hangs up on what it cannot read, so only this build is told.
    fn tell_spectator_policy(&mut self, conn: ConnId) {
        if self.seats.iter().find(|seat| seat.conn == Some(conn)).is_some_and(Seat::runs_this_build) {
            self.send(vec![conn], NetMsg::SetSpectatorPolicy(self.cfg.spectator_policy));
        }
    }

    fn notify_spectators(&mut self) {
        if self.cfg.effective_spectator_delay() > 0 {
            let (to, msg) = (self.spectator_conns(), self.feed_notice());
            self.send(to, msg);
        }
    }

    /// A promoted host keeps the spectators as far behind as the old one did.
    fn seed_feed(&mut self) {
        let delay = self.cfg.effective_spectator_delay();
        if delay == 0 {
            return;
        }
        self.feed.clock = self.current_tick;
        self.feed.incomplete = !self.history_covers(0);
        let lobby = self.lobby();
        self.feed.lobby = Some(lobby.clone());
        self.feed.held.push_back((0, NetMsg::MatchStart { lobby }));
        let ticks = self.history.iter().map(|bundle| (bundle.tick, NetMsg::Tick(bundle.clone())));
        self.feed.held.extend(ticks);
        self.release_held();
    }

    /// The match as the match list shows it.
    pub fn broadcast_info(&self) -> BroadcastInfo {
        let running = self.phase == SessionPhase::InMatch;
        BroadcastInfo {
            running,
            elapsed_ticks: match self.phase {
                SessionPhase::Lobby | SessionPhase::Drafting => 0,
                SessionPhase::InMatch | SessionPhase::Finished => self.current_tick,
            },
            delay_ticks: self.cfg.effective_spectator_delay(),
            max_spectators: self.cfg.effective_max_spectators() as u32,
            draining: !running && !self.feed.held.is_empty(),
            open: running && !self.feed.incomplete && self.spectator_count() < self.cfg.effective_max_spectators(),
            policy: self.cfg.spectator_policy,
        }
    }

    /// Everyone who plays along live, except connections still waiting for their snapshot:
    /// their catch-up will carry these ticks.
    fn tick_targets(&self) -> Vec<ConnId> {
        let to = if self.hiding() { self.player_conns() } else { self.all_conns() };
        to.into_iter()
            .filter(|conn| {
                !self
                    .jobs
                    .iter()
                    .any(|job| job.target == *conn && matches!(job.state, JobState::Waiting { .. }))
            })
            .collect()
    }

    fn recompute_positions(&mut self) {
        let per_team = self.cfg.team_size.per_team() as u8;
        let swapped = u8::from(self.sides_swapped);
        for team in 0..2u8 {
            let mut ids: Vec<PlayerId> = self
                .seats
                .iter()
                .filter(|seat| seat.view.team == team)
                .map(|seat| seat.view.player_id)
                .collect();
            ids.sort_unstable();
            for (k, pid) in ids.into_iter().enumerate() {
                if let Some(index) = self.seat_index(pid) {
                    self.seats[index].view.start_position = (team ^ swapped) * per_team + k as u8;
                }
            }
        }
    }

    fn send(&mut self, to: Vec<ConnId>, msg: NetMsg) {
        if !to.is_empty() {
            self.out.push(Outbound::Send { to, msg });
        }
    }

    fn error(&mut self, conn: ConnId, message: impl Into<String>) {
        self.send(
            vec![conn],
            NetMsg::Error {
                message: message.into(),
            },
        );
    }

    fn reject(&mut self, conn: ConnId, message: &str) {
        self.error(conn, message);
        self.conns.remove(&conn);
        self.out.push(Outbound::Close(conn));
    }

    fn broadcast_lobby(&mut self) {
        self.check_countdown();
        self.send_lobby_views(NetMsg::Lobby);
    }

    fn broadcast_seat(&mut self, index: usize) {
        let view = &self.seats[index].view;
        let msg = NetMsg::SeatStatus {
            player_id: view.player_id,
            status: view.status,
            ai_takeover: view.ai_takeover,
        };
        self.tell_all(msg);
        self.broadcast_roster(None);
    }

    fn broadcast_ready_check(&mut self) {
        let mut ready = Vec::new();
        let mut waiting = Vec::new();
        for seat in self
            .seats
            .iter()
            .filter(|s| s.view.status != SeatStatus::Open)
        {
            if seat.view.ready {
                ready.push(seat.view.player_id);
            } else {
                waiting.push(seat.view.player_id);
            }
        }
        self.tell_all(NetMsg::ReadyCheck { ready, waiting });
    }

    /// Send the failover roster when it changed (and always to `also`, a new connection).
    fn broadcast_roster(&mut self, also: Option<ConnId>) {
        let mut peers: Vec<(PlayerId, String)> = self
            .seats
            .iter()
            .filter(|seat| {
                seat.conn.is_some()
                    && matches!(
                        seat.view.status,
                        SeatStatus::Connected | SeatStatus::Resyncing
                    )
                    && Some(seat.view.player_id) != self.cfg.host_player
            })
            .filter_map(|seat| {
                seat.failover_addr
                    .clone()
                    .map(|addr| (seat.view.player_id, addr))
            })
            .collect();
        peers.sort_by_key(|(pid, _)| *pid);
        let digests: Vec<(PlayerId, u64)> = self
            .seats
            .iter()
            .filter_map(|seat| seat.digest.map(|digest| (seat.view.player_id, digest)))
            .collect();
        let changed = self.last_roster.as_ref() != Some(&(peers.clone(), digests.clone()));
        let to = if changed {
            self.seats.iter().filter_map(|seat| seat.conn).collect()
        } else {
            also.into_iter().collect()
        };
        self.last_roster = Some((peers.clone(), digests.clone()));
        self.send(
            to,
            NetMsg::FailoverRoster {
                session_id: self.session_id,
                peers,
                seat_digests: digests,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> SessionConfig {
        SessionConfig {
            tick_hz: 0,
            grace_ms: 100,
            hash_interval: 4,
            start_countdown_ms: 0,
            ..SessionConfig::default()
        }
    }

    fn sent_to(out: &[Outbound], conn: ConnId) -> Vec<NetMsg> {
        out.iter()
            .filter_map(|o| match o {
                Outbound::Send { to, msg } if to.contains(&conn) => Some(msg.clone()),
                _ => None,
            })
            .collect()
    }

    fn join(core: &mut SessionCore, conn: ConnId, name: &str) -> (PlayerId, u64) {
        core.on_connect(conn, 0);
        core.on_message(
            conn,
            NetMsg::Hello {
                name: name.into(),
                reconnect_token: None,
                failover_addr: Some(format!("10.0.0.{conn}:7777")),
                resume: None,
                spectator: false,
                client_version: String::new(),
                stats_hash: String::new(),
                pubkey_hex: None,
                room_id: None,
            },
            0,
        );
        let out = core.drain_outbound();
        sent_to(&out, conn)
            .into_iter()
            .find_map(|m| match m {
                NetMsg::Welcome {
                    player_id: Some(pid),
                    reconnect_token,
                    ..
                } => Some((pid, reconnect_token)),
                _ => None,
            })
            .expect("welcome")
    }

    fn join_on_build(core: &mut SessionCore, conn: ConnId, name: &str, build: &str) -> PlayerId {
        core.on_connect(conn, 0);
        core.on_message(
            conn,
            NetMsg::Hello {
                name: name.into(),
                reconnect_token: None,
                failover_addr: None,
                resume: None,
                spectator: false,
                client_version: build.into(),
                stats_hash: String::new(),
                pubkey_hex: None,
                room_id: None,
            },
            0,
        );
        sent_to(&core.drain_outbound(), conn)
            .into_iter()
            .find_map(|m| match m {
                NetMsg::Welcome { player_id: Some(pid), .. } => Some(pid),
                _ => None,
            })
            .expect("welcome")
    }

    fn errors(out: &[Outbound], conn: ConnId) -> Vec<String> {
        sent_to(out, conn)
            .into_iter()
            .filter_map(|m| match m {
                NetMsg::Error { message } => Some(message),
                _ => None,
            })
            .collect()
    }

    fn set_loadout(core: &mut SessionCore, conn: ConnId, faction: &str, tag: &str) {
        core.on_message(
            conn,
            NetMsg::SetLoadout {
                faction_code: Some(faction.into()),
                commanders: Some((1..=3).map(|n| format!("{tag}-commander-{n}")).collect()),
                bulletins: Some((1..=3).map(|n| format!("{tag}-bulletin-{n}")).collect()),
            },
            1,
        );
    }

    /// Every lobby a frame carries, whatever the frame.
    fn lobbies_in(msgs: &[NetMsg]) -> Vec<SessionLobby> {
        msgs.iter()
            .filter_map(|m| match m {
                NetMsg::Lobby(lobby)
                | NetMsg::Welcome { lobby, .. }
                | NetMsg::MatchStart { lobby }
                | NetMsg::Rematch { lobby, .. } => Some(lobby.clone()),
                _ => None,
            })
            .collect()
    }

    /// Conns 1 and 3 play team 0, conns 2 and 4 team 1. Returns each conn's seat id.
    fn seated_2v2(core: &mut SessionCore) -> Vec<PlayerId> {
        let ids: Vec<PlayerId> =
            (1..=4).map(|conn| join_on_build(core, conn, &format!("p{conn}"), "")).collect();
        for (i, pid) in ids.iter().enumerate() {
            assert_eq!(usize::from(core.lobby().seat(*pid).unwrap().team), i % 2);
        }
        ids
    }

    #[test]
    fn enemy_loadouts_never_reach_the_wire_before_the_match_starts() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        let ids = seated_2v2(&mut core);
        core.drain_outbound();
        set_loadout(&mut core, 1, "british", "ally");
        set_loadout(&mut core, 2, "west_german", "axis");
        let out = core.drain_outbound();
        for (conn, enemy_tag, enemy_army) in
            [(1, "axis", "west_german"), (3, "axis", "west_german"), (2, "ally", "british"), (4, "ally", "british")]
        {
            let got = sent_to(&out, conn);
            assert_eq!(lobbies_in(&got).len(), 2, "conn {conn}: one lobby per loadout change");
            // The bytes themselves: nothing a packet sniffer could read.
            let wire = serde_json::to_string(&got).unwrap();
            assert!(!wire.contains(enemy_tag), "conn {conn} was sent {enemy_tag} picks: {wire}");
            assert!(!wire.contains(enemy_army), "conn {conn} was sent the enemy army: {wire}");
        }
        // Teammates see each other's whole loadout; the enemy seats say they are withheld.
        let seen = lobbies_in(&sent_to(&out, 3)).pop().unwrap();
        let mate = seen.seat(ids[0]).unwrap();
        assert_eq!(mate.faction_code, "british");
        assert_eq!((mate.commanders.len(), mate.bulletins.len()), (3, 3));
        assert!(!mate.loadout_hidden());
        for enemy in seen.seats.iter().filter(|s| s.team == 1) {
            assert!(enemy.loadout_hidden() && enemy.commanders.is_empty() && enemy.bulletins.is_empty());
        }
        assert_eq!(seen.seat(ids[1]).unwrap().name, "p2", "names stay public");
        // The server itself keeps the truth.
        assert_eq!(core.lobby().seat(ids[1]).unwrap().faction_code, "west_german");
    }

    #[test]
    fn a_late_joiner_and_a_drafting_lobby_are_scrubbed_and_a_spectator_sees_all() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        join_on_build(&mut core, 1, "p1", "");
        set_loadout(&mut core, 1, "british", "ally");
        core.drain_outbound();
        let hello = |spectator| NetMsg::Hello {
            name: "late".into(),
            reconnect_token: None,
            failover_addr: None,
            resume: None,
            spectator,
            client_version: String::new(),
            stats_hash: String::new(),
            pubkey_hex: None,
            room_id: None,
        };
        core.on_connect(2, 0);
        core.on_message(2, hello(false), 1);
        core.on_connect(9, 0);
        core.on_message(9, hello(true), 1);
        let out = core.drain_outbound();
        let late = serde_json::to_string(&sent_to(&out, 2)).unwrap();
        assert!(late.contains("Welcome") && !late.contains("ally-") && !late.contains("british"), "{late}");
        let watcher = serde_json::to_string(&sent_to(&out, 9)).unwrap();
        assert!(watcher.contains("ally-commander-1") && watcher.contains("ally-bulletin-3"));

        // Loadouts may still change during the draft, so they stay hidden there too.
        join_on_build(&mut core, 3, "p3", "");
        join_on_build(&mut core, 4, "p4", "");
        let host = core.lobby().lobby_host.map(ConnId::from).expect("host");
        core.on_message(host, NetMsg::StartDraft { mode: DraftMode::RollUntilReady }, 2);
        assert_eq!(core.phase(), SessionPhase::Drafting);
        core.drain_outbound();
        set_loadout(&mut core, 1, "aef", "ally");
        let my_team = core.lobby().seat(1).unwrap().team;
        let out = core.drain_outbound();
        for conn in 1..=4 {
            let team = core.lobby().seat(conn as PlayerId).unwrap().team;
            let wire = serde_json::to_string(&sent_to(&out, conn)).unwrap();
            assert_eq!(wire.contains("ally-commander-1"), team == my_team, "conn {conn}: {wire}");
        }
    }

    #[test]
    fn the_match_start_reveals_every_loadout_and_a_rematch_hides_them_again() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        let ids = seated_2v2(&mut core);
        set_loadout(&mut core, 1, "british", "ally");
        set_loadout(&mut core, 2, "west_german", "axis");
        core.drain_outbound();
        let host = core.lobby().lobby_host.map(ConnId::from).expect("host");
        core.on_message(host, NetMsg::ForceStart, 2);
        assert_eq!(core.phase(), SessionPhase::InMatch);
        let out = core.drain_outbound();
        for conn in 1..=4 {
            let lobby = lobbies_in(&sent_to(&out, conn)).pop().expect("match start");
            assert_eq!(lobby.phase, SessionPhase::InMatch);
            let (ally, axis) = (lobby.seat(ids[0]).unwrap(), lobby.seat(ids[1]).unwrap());
            assert_eq!((ally.faction_code.as_str(), axis.faction_code.as_str()), ("british", "west_german"));
            assert_eq!(ally.commanders[2], "ally-commander-3");
            assert_eq!(axis.bulletins[0], "axis-bulletin-1");
            assert!(lobby.seats.iter().all(|s| !s.loadout_hidden()));
        }
        core.rematch(false);
        let out = core.drain_outbound();
        let wire = serde_json::to_string(&sent_to(&out, 1)).unwrap();
        assert!(wire.contains("ally-commander-1") && !wire.contains("axis-"), "{wire}");
    }

    #[test]
    fn no_client_may_claim_the_hidden_army() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        let pid = join_on_build(&mut core, 1, "p1", "");
        let before = core.lobby().seat(pid).unwrap().faction_code.clone();
        core.drain_outbound();
        set_loadout(&mut core, 1, " hidden ", "x");
        assert_eq!(core.lobby().seat(pid).unwrap().faction_code, before);
        assert_eq!(errors(&core.drain_outbound(), 1).len(), 1);
    }

    #[test]
    fn m65_lobby_relays_each_seats_build() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        let a = join_on_build(&mut core, 1, "Ann", "0.65.0+aaaaaaa");
        let b = join_on_build(&mut core, 2, "Bob", "0.64.0+bbbbbbb");
        let lobby = core.lobby();
        assert_eq!(lobby.seat(a).unwrap().client_version, "0.65.0+aaaaaaa");
        assert_eq!(lobby.seat(b).unwrap().client_version, "0.64.0+bbbbbbb");
        // Ann's client sees Bob's build as a mismatch; the banner names him.
        let check = lobby.build_check(Some(a), "0.65.0+aaaaaaa");
        let banner = check.banner("0.65.0+aaaaaaa").expect("mismatch banner");
        assert!(banner.starts_with("VERSION MISMATCH: Bob is on v0.64.0 (bbbbbbb)"), "{banner}");
        // A leaving seat forgets its build.
        core.on_disconnect(2, 1);
        assert_eq!(core.lobby().seat(b).unwrap().client_version, "");
        assert!(!core.lobby().build_check(Some(a), "0.65.0+aaaaaaa").is_mismatch());
    }

    #[test]
    fn m65_server_refuses_to_start_while_builds_differ() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        join_on_build(&mut core, 1, "Ann", "0.65.0+aaaaaaa");
        join_on_build(&mut core, 2, "Bob", "0.65.0+aaaaaaa");
        join_on_build(&mut core, 3, "Cid", "0.65.0+aaaaaaa");
        join_on_build(&mut core, 4, "Old", "");
        core.drain_outbound();
        let host_conn = core.lobby().lobby_host.map(ConnId::from).expect("host");
        core.on_message(host_conn, NetMsg::ForceStart, 1);
        assert_eq!(core.phase(), SessionPhase::Lobby, "force start refused");
        let out = core.drain_outbound();
        for conn in 1..=4 {
            let errs = errors(&out, conn);
            assert!(
                errs.iter().any(|e| e.starts_with("version mismatch:") && e.contains("Old is on an older build")),
                "conn {conn}: {errs:?}"
            );
        }
        core.on_message(host_conn, NetMsg::StartDraft { mode: DraftMode::RollUntilReady }, 2);
        assert_eq!(core.phase(), SessionPhase::Lobby, "draft refused");
        // Everyone ready does not launch either.
        for conn in 1..=4 {
            core.on_message(conn, NetMsg::SetReady { ready: true }, 3);
        }
        assert_eq!(core.phase(), SessionPhase::Lobby, "ready check refused");
        // The old client leaves and an up-to-date one takes the seat: the match starts.
        core.on_disconnect(4, 4);
        join_on_build(&mut core, 5, "New", "0.65.0+aaaaaaa");
        core.on_message(host_conn, NetMsg::ForceStart, 5);
        assert_eq!(core.phase(), SessionPhase::InMatch);
    }

    #[test]
    fn m65_all_old_clients_still_play_on_a_new_server() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        for conn in 1..=4 {
            join_on_build(&mut core, conn, &format!("p{conn}"), "");
        }
        let host_conn = core.lobby().lobby_host.map(ConnId::from).expect("host");
        core.on_message(host_conn, NetMsg::ForceStart, 1);
        assert_eq!(core.phase(), SessionPhase::InMatch);
    }

    #[test]
    fn m65_hello_without_a_build_still_parses() {
        // A pre-Milestone-65 client's Hello has no `client_version`.
        let json = r#"{"Hello":{"name":"Old","reconnect_token":null,"failover_addr":null,"resume":null,"spectator":false}}"#;
        let msg: NetMsg = serde_json::from_str(json).unwrap();
        assert!(matches!(msg, NetMsg::Hello { ref client_version, .. } if client_version.is_empty()));
        // And a pre-Milestone-65 server's seat has none either.
        let seat = r#"{"player_id":1,"name":"A","team":0,"start_position":0,"faction_code":"soviet","status":"Connected"}"#;
        let seat: SessionSeat = serde_json::from_str(seat).unwrap();
        assert_eq!(seat.client_version, "");
    }

    #[test]
    fn grace_window_then_ai_takeover_then_handback_through_lockstep() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        let mut tokens = Vec::new();
        for conn in 1..=4 {
            tokens.push(join(&mut core, conn, &format!("p{conn}")));
        }
        core.on_message(1, NetMsg::ForceStart, 0);
        assert_eq!(core.phase(), SessionPhase::InMatch);
        for _ in 0..8 {
            core.seal_tick();
        }
        core.on_disconnect(3, 10);
        core.update(50);
        assert!(
            core.seal_tick().unwrap().player_commands.is_empty(),
            "no takeover inside grace"
        );
        core.update(110);
        let bundle = core.seal_tick().unwrap();
        assert_eq!(
            bundle.player_commands,
            vec![(3, vec![SimCommand::SetAiTakeover { enabled: true }])]
        );
        // Ticks keep flowing for everyone else.
        assert!(core.seal_tick().is_some());

        // Reconnect: snapshot comes from the lowest in-sync peer (conn 1).
        core.drain_outbound();
        core.on_connect(9, 200);
        core.on_message(
            9,
            NetMsg::Hello {
                name: "p3".into(),
                reconnect_token: Some(tokens[2].1),
                failover_addr: None,
                resume: None,
                spectator: false,
                client_version: String::new(),
                stats_hash: String::new(),
                pubkey_hex: None,
                room_id: None,
            },
            200,
        );
        let out = core.drain_outbound();
        assert!(sent_to(&out, 1).contains(&NetMsg::SnapshotRequest {
            reason: ResyncReason::Reconnect
        }));
        // While waiting, conn 9 gets no ticks.
        core.seal_tick();
        assert!(
            sent_to(&core.drain_outbound(), 9)
                .iter()
                .all(|m| !matches!(m, NetMsg::Tick(_)))
        );
        core.on_message(
            1,
            NetMsg::SnapshotOffer {
                tick: 11,
                state_hash: 77,
                snapshot_bytes: vec![1, 2, 3],
            },
            210,
        );
        let out = core.drain_outbound();
        let resync = sent_to(&out, 9)
            .into_iter()
            .find(|m| matches!(m, NetMsg::ResyncSnapshot { .. }))
            .unwrap();
        let NetMsg::ResyncSnapshot { tick, catch_up, .. } = resync else {
            unreachable!()
        };
        assert_eq!(tick, 11);
        assert_eq!(
            catch_up.iter().map(|b| b.tick).collect::<Vec<_>>(),
            vec![12]
        );
        core.on_message(
            9,
            NetMsg::ResyncAck {
                tick: 12,
                state_hash: 5,
                ok: true,
            },
            220,
        );
        let bundle = core.seal_tick().unwrap();
        assert_eq!(
            bundle.player_commands,
            vec![(3, vec![SimCommand::SetAiTakeover { enabled: false }])]
        );
        assert_eq!(core.lobby().seat(3).unwrap().status, SeatStatus::Connected);
    }

    #[test]
    fn majority_hash_wins_and_minority_is_resynced() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        for conn in 1..=4 {
            join(&mut core, conn, &format!("p{conn}"));
        }
        core.on_message(1, NetMsg::ForceStart, 0);
        for _ in 0..4 {
            core.seal_tick();
        }
        core.drain_outbound();
        for (conn, hash) in [(1, 10), (2, 10), (3, 99), (4, 10)] {
            core.on_message(conn, NetMsg::StateHash { tick: 4, hash }, 5);
        }
        assert_eq!(core.verified_hash(4), Some(10));
        let events = core.drain_events();
        assert!(events.contains(&ServerEvent::DesyncDetected {
            tick: 4,
            player_id: 3,
            expected: 10,
            got: 99
        }));
        assert_eq!(core.lobby().seat(3).unwrap().status, SeatStatus::Resyncing);
        let out = core.drain_outbound();
        assert!(sent_to(&out, 1).contains(&NetMsg::SnapshotRequest {
            reason: ResyncReason::Desync
        }));
    }

    fn errors_to(out: &[Outbound], conn: ConnId) -> Vec<String> {
        sent_to(out, conn)
            .into_iter()
            .filter_map(|m| match m {
                NetMsg::Error { message } => Some(message),
                _ => None,
            })
            .collect()
    }

    fn started_2v2(cfg: SessionConfig) -> SessionCore {
        let mut core = SessionCore::new(cfg, PrivateEloStore::in_memory());
        for conn in 1..=4 {
            join(&mut core, conn, &format!("p{conn}"));
        }
        core.on_message(1, NetMsg::ForceStart, 0);
        core.drain_outbound();
        core
    }

    /// BUG-016: a client-hosted session rating from a data directory writes every rated
    /// match to its `elo.json`, so the ratings are there at the next game night.
    #[test]
    fn rated_matches_persist_to_the_self_hosts_elo_file() {
        let dir = std::env::temp_dir().join(format!("poz2-net-selfhost-elo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut core = SessionCore::new(cfg(), PrivateEloStore::load_in(&dir).unwrap());
        for conn in 1..=4 {
            join(&mut core, conn, &format!("p{conn}"));
        }
        core.on_message(1, NetMsg::ForceStart, 0);
        core.drain_outbound();
        for conn in 1..=3 {
            core.on_message(conn, NetMsg::ReportResult { winning_team: 0 }, 10);
        }
        assert_eq!(core.phase(), SessionPhase::Finished);
        let saved = PrivateEloStore::load_in(&dir).unwrap();
        for name in ["p1", "p2", "p3", "p4"] {
            assert_eq!(saved.entry(name).map(|e| e.games), Some(1), "{name}");
            assert_eq!(saved.rating(name), core.elo().rating(name), "{name}");
        }
        let winners = core.lobby().seats.iter().filter(|s| s.team == 0).map(|s| s.name.clone()).collect::<Vec<_>>();
        assert!(winners.iter().all(|n| saved.rating(n).unwrap() > crate::elo::ELO_START), "{winners:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn pause(core: &mut SessionCore, conn: ConnId, paused: bool) {
        core.on_message(conn, NetMsg::TacticalPause { paused, by: conn as PlayerId }, 10);
    }

    #[test]
    fn pause_votes_need_half_of_each_team_rounded_up() {
        assert_eq!(pause_votes_needed(0), 0);
        assert_eq!(pause_votes_needed(1), 1);
        assert_eq!(pause_votes_needed(2), 1);
        assert_eq!(pause_votes_needed(3), 2);
        assert_eq!(pause_votes_needed(4), 2);

        // Seats 1 and 3 are team 0, 2 and 4 team 1.
        let mut core = started_2v2(cfg());
        pause(&mut core, 1, true);
        assert!(!core.lobby().paused, "team 1 has not agreed");
        let out = core.drain_outbound();
        let tally = sent_to(&out, 4).into_iter().find_map(|m| match m {
            NetMsg::TacticalPauseVote { target_paused: true, tally } => Some(tally),
            _ => None,
        });
        assert_eq!(
            tally,
            Some(PauseVoteTally { team0_yes: 1, team0_needed: 1, team1_yes: 0, team1_needed: 1, voters: vec![1] })
        );
        // A second vote from the same team changes nothing.
        pause(&mut core, 3, true);
        assert!(!core.lobby().paused);
        // Withdraw and re-vote are tracked.
        pause(&mut core, 3, false);
        assert_eq!(core.pause_vote().1.team0_yes, 1);
        pause(&mut core, 4, true);
        assert!(core.lobby().paused, "half of each team agreed");
        assert!(core.seal_tick().is_none(), "no ticks while paused");
        assert_eq!(core.pause_vote().1.voters, Vec::<PlayerId>::new(), "votes reset");
        // Disabling needs both teams too.
        pause(&mut core, 2, false);
        assert!(core.lobby().paused);
        pause(&mut core, 1, false);
        assert!(!core.lobby().paused);
        assert!(core.seal_tick().is_some());
    }

    #[test]
    fn pause_vote_passes_when_a_team_empties_and_lapses_after_30_s_and_host_override_is_opt_in() {
        let mut core = started_2v2(cfg());
        pause(&mut core, 1, true);
        core.on_disconnect(2, 20);
        assert!(!core.lobby().paused, "seat 4 still needs to agree");
        core.on_disconnect(4, 30);
        assert!(core.lobby().paused, "team 1 has nobody left to ask");

        let mut core = started_2v2(cfg());
        pause(&mut core, 2, true);
        core.update(10 + PAUSE_VOTE_TIMEOUT_MS);
        assert!(core.pause_vote().1.voters.is_empty(), "the vote lapsed");
        pause(&mut core, 1, true);
        assert!(!core.lobby().paused);

        let mut core = started_2v2(SessionConfig { host_pause_override: true, ..cfg() });
        pause(&mut core, 1, true);
        assert!(core.lobby().paused, "the lobby host switches the pause alone");
    }

    #[test]
    fn match_rules_are_host_only_lobby_only_and_ride_match_start() {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        for conn in 1..=4 {
            join(&mut core, conn, &format!("p{conn}"));
        }
        core.drain_outbound();
        let rules = poz2_sim::MatchRules {
            victory_mode: poz2_sim::VictoryMode::VictoryPoints(250),
            resource_transfer_tax_pct: 99,
            ..poz2_sim::MatchRules::allied_logistics()
        };
        core.on_message(2, NetMsg::SetMatchRules { rules: rules.clone() }, 1);
        assert!(!errors_to(&core.drain_outbound(), 2).is_empty());
        assert_eq!(core.rules(), &poz2_sim::MatchRules::lobby_default());
        core.on_message(1, NetMsg::SetMatchRules { rules: rules.clone() }, 1);
        assert_eq!(core.rules(), &rules.sanitized(), "sanitized: tax capped");
        assert_eq!(core.lobby().rules.resource_transfer_tax_pct, 50);
        core.drain_outbound();
        core.on_message(1, NetMsg::ForceStart, 2);
        let out = core.drain_outbound();
        let start = sent_to(&out, 3).into_iter().find_map(|m| match m {
            NetMsg::MatchStart { lobby } => Some(lobby),
            _ => None,
        });
        assert_eq!(start.map(|l| l.rules), Some(rules.sanitized()));
        core.on_message(1, NetMsg::SetMatchRules { rules: poz2_sim::MatchRules::default() }, 3);
        assert!(!errors_to(&core.drain_outbound(), 1).is_empty(), "locked in a match");
        // A failover host keeps the rules.
        let seed = ServerSeed {
            lobby: core.lobby(),
            seat_digests: Vec::new(),
            tick: 0,
            state_hash: 0,
            snapshot_bytes: Vec::new(),
            history: Vec::new(),
        };
        let promoted = SessionCore::from_seed(cfg(), PrivateEloStore::in_memory(), seed, 5);
        assert_eq!(promoted.rules(), &rules.sanitized());
    }

    #[test]
    fn ai_driver_relays_orders_for_a_dropped_seat_only() {
        let mut core = started_2v2(cfg());
        core.on_disconnect(4, 0);
        core.update(core.config().grace_ms + 1);
        assert!(core.lobby().seat(4).unwrap().ai_takeover);
        assert_eq!(core.lobby().ai_driver(), Some(1));
        core.drain_outbound();
        let order = SimCommand::Stop { squad_id: 7 };
        let relay = |player_id| NetMsg::AiCommands { player_id, commands: vec![order.clone()] };
        core.on_message(2, relay(4), 200);
        assert!(!errors_to(&core.drain_outbound(), 2).is_empty(), "seat 2 is not the driver");
        core.on_message(1, relay(3), 200);
        assert!(!errors_to(&core.drain_outbound(), 1).is_empty(), "seat 3 is still human");
        core.on_message(1, relay(4), 200);
        assert!(errors_to(&core.drain_outbound(), 1).is_empty());
        let bundle = core.seal_tick().expect("tick");
        let seat4 = bundle.player_commands.iter().find(|(p, _)| *p == 4).expect("seat 4 orders");
        assert!(seat4.1.contains(&order));
        // The driver moves on when seat 1 drops.
        core.on_disconnect(1, 300);
        assert_eq!(core.lobby().ai_driver(), Some(2));
    }
}

#[cfg(test)]
mod m47_tests {
    //! Milestone 47: secret Team Pick start positions.
    use super::*;

    fn cfg() -> SessionConfig {
        SessionConfig { tick_hz: 0, grace_ms: 100, hash_interval: 4, start_countdown_ms: 0, ..SessionConfig::default() }
    }

    fn sent_to(out: &[Outbound], conn: ConnId) -> Vec<NetMsg> {
        out.iter()
            .filter_map(|o| match o {
                Outbound::Send { to, msg } if to.contains(&conn) => Some(msg.clone()),
                _ => None,
            })
            .collect()
    }

    fn join(core: &mut SessionCore, conn: ConnId) -> PlayerId {
        core.on_connect(conn, 0);
        core.on_message(
            conn,
            NetMsg::Hello {
                name: format!("p{conn}"),
                reconnect_token: None,
                failover_addr: None,
                resume: None,
                spectator: false,
                client_version: String::new(),
                stats_hash: String::new(),
                pubkey_hex: None,
                room_id: None,
            },
            0,
        );
        let out = core.drain_outbound();
        sent_to(&out, conn)
            .into_iter()
            .find_map(|m| match m {
                NetMsg::Welcome { player_id: Some(pid), .. } => Some(pid),
                _ => None,
            })
            .expect("welcome")
    }

    fn team_picks(out: &[Outbound], conn: ConnId) -> Vec<(u8, Vec<(PlayerId, usize)>)> {
        sent_to(out, conn)
            .into_iter()
            .filter_map(|m| match m {
                NetMsg::TeamStartPicks { team, picks } => Some((team, picks)),
                _ => None,
            })
            .collect()
    }

    /// Four seats with Team Pick on: `(conn, seat id, team)` for each.
    fn lobby() -> (SessionCore, Vec<(ConnId, PlayerId, u8)>) {
        let mut core = SessionCore::new(cfg(), PrivateEloStore::in_memory());
        let mut seats = Vec::new();
        for conn in 1..=4 {
            let pid = join(&mut core, conn);
            seats.push((conn, pid, 0));
        }
        for s in &mut seats {
            s.2 = core.lobby().seat(s.1).expect("seat").team;
        }
        let rules = poz2_sim::MatchRules::default().with_team_pick();
        let host = core.lobby().lobby_host.expect("host");
        let host_conn = seats.iter().find(|s| s.1 == host).expect("host seat").0;
        core.on_message(host_conn, NetMsg::SetMatchRules { rules }, 1);
        core.drain_outbound();
        assert!(core.rules().is_team_pick());
        (core, seats)
    }

    #[test]
    fn start_picks_reach_only_the_pickers_team() {
        let (mut core, seats) = lobby();
        let (picker, pid, team) = seats[0];
        core.on_message(picker, NetMsg::ClaimStartSpot { spot_index: 1 }, 2);
        let out = core.drain_outbound();
        for &(conn, _, t) in &seats {
            let got = team_picks(&out, conn);
            if t == team {
                assert_eq!(got, vec![(team, vec![(pid, 1)])], "teammate {conn} sees the pick");
            } else {
                assert!(got.is_empty(), "enemy {conn} must never see the pick");
                assert!(
                    sent_to(&out, conn).iter().all(|m| !matches!(m, NetMsg::Lobby(l) if !l.rules.team_start_assignments.is_empty())),
                    "nor through a lobby broadcast"
                );
            }
        }
        // The lobby the enemy can read carries no picks.
        assert!(core.lobby().rules.team_start_assignments.is_empty());
    }

    #[test]
    fn a_teammate_cannot_take_a_claimed_start_but_the_enemy_can() {
        let (mut core, seats) = lobby();
        let (a, _, team) = seats[0];
        let mate = seats.iter().find(|s| s.2 == team && s.0 != a).expect("teammate").0;
        let enemy = seats.iter().find(|s| s.2 != team).expect("enemy").0;
        core.on_message(a, NetMsg::ClaimStartSpot { spot_index: 0 }, 2);
        core.drain_outbound();
        core.on_message(mate, NetMsg::ClaimStartSpot { spot_index: 0 }, 3);
        let out = core.drain_outbound();
        assert!(sent_to(&out, mate).iter().any(|m| matches!(m, NetMsg::Error { .. })), "clash refused");
        core.on_message(enemy, NetMsg::ClaimStartSpot { spot_index: 0 }, 4);
        let out = core.drain_outbound();
        assert!(sent_to(&out, enemy).iter().all(|m| !matches!(m, NetMsg::Error { .. })), "own side, own picks");
        core.on_message(enemy, NetMsg::ClaimStartSpot { spot_index: 7 }, 5);
        let out = core.drain_outbound();
        assert!(sent_to(&out, enemy).iter().any(|m| matches!(m, NetMsg::Error { .. })), "out of range");
    }

    #[test]
    fn match_start_carries_the_finished_picks_as_sim_players() {
        let (mut core, seats) = lobby();
        // Each team's second seat (by id) takes start 0, the first takes start 1.
        for team in 0..2u8 {
            let mut mine: Vec<_> = seats.iter().filter(|s| s.2 == team).copied().collect();
            mine.sort_by_key(|s| s.1);
            core.on_message(mine[0].0, NetMsg::ClaimStartSpot { spot_index: 1 }, 2);
            core.on_message(mine[1].0, NetMsg::ClaimStartSpot { spot_index: 0 }, 2);
        }
        core.drain_outbound();
        let host = core.lobby().lobby_host.expect("host");
        let host_conn = seats.iter().find(|s| s.1 == host).expect("host").0;
        core.on_message(host_conn, NetMsg::ForceStart, 3);
        let out = core.drain_outbound();
        let lobby = sent_to(&out, seats[3].0)
            .into_iter()
            .find_map(|m| match m {
                NetMsg::MatchStart { lobby } => Some(lobby),
                _ => None,
            })
            .expect("match start");
        let mut ids: Vec<PlayerId> = seats.iter().map(|s| s.1).collect();
        ids.sort_unstable();
        let a = &lobby.rules.team_start_assignments;
        assert_eq!(a.len(), 4);
        for team in 0..2u8 {
            let mut mine: Vec<_> = seats.iter().filter(|s| s.2 == team).copied().collect();
            mine.sort_by_key(|s| s.1);
            let sim = |pid: PlayerId| ids.iter().position(|&p| p == pid).unwrap() as poz2_sim::PlayerId;
            assert!(a.contains(&(sim(mine[0].1), 1)));
            assert!(a.contains(&(sim(mine[1].1), 0)));
        }
        // Locked once the match runs.
        core.on_message(seats[0].0, NetMsg::ClaimStartSpot { spot_index: 0 }, 4);
        assert!(sent_to(&core.drain_outbound(), seats[0].0).iter().any(|m| matches!(m, NetMsg::Error { .. })));
    }

    #[test]
    fn claiming_own_start_spot_twice_unclaims_it() {
        let (mut core, seats) = lobby();
        let (conn, pid, _) = seats[0];
        core.on_message(conn, NetMsg::ClaimStartSpot { spot_index: 1 }, 2);
        let claimed = sent_to(&core.drain_outbound(), conn);
        assert!(claimed.iter().any(|m| matches!(m, NetMsg::TeamStartPicks { picks, .. } if picks == &vec![(pid, 1)])));
        core.on_message(conn, NetMsg::ClaimStartSpot { spot_index: 1 }, 3);
        let unclaimed = sent_to(&core.drain_outbound(), conn);
        assert!(unclaimed.iter().any(|m| matches!(m, NetMsg::TeamStartPicks { picks, .. } if picks.is_empty())));
    }

    #[test]
    fn picks_are_refused_without_team_pick_and_the_host_cannot_inject_them() {
        let classic = SessionConfig { rules: poz2_sim::MatchRules::default(), ..cfg() };
        let mut core = SessionCore::new(classic, PrivateEloStore::in_memory());
        let p1 = join(&mut core, 1);
        join(&mut core, 2);
        core.drain_outbound();
        core.on_message(1, NetMsg::ClaimStartSpot { spot_index: 0 }, 1);
        assert!(sent_to(&core.drain_outbound(), 1).iter().any(|m| matches!(m, NetMsg::Error { .. })));
        let host = core.lobby().lobby_host.expect("host");
        let rules = poz2_sim::MatchRules {
            team_start_assignments: vec![(0, 1)],
            ..poz2_sim::MatchRules::default().with_team_pick()
        };
        let host_conn: ConnId = if host == p1 { 1 } else { 2 };
        core.on_message(host_conn, NetMsg::SetMatchRules { rules }, 2);
        assert!(core.rules().team_start_assignments.is_empty(), "host rules carry no picks");
    }
}
