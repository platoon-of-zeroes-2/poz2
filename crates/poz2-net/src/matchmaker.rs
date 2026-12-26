//! Milestone 78 (BUG-441 and BUG-442): the `poz2-server` matchmaker.
//!
//! [`MatchmakerServer`] listens beside the session port (by convention the session port plus
//! one) and speaks [`DirectoryMsg`]:
//!
//! - **Match list.** Every custom session the server runs ([`Self::set_custom_sessions`]) and
//!   every automatch it made, as [`MatchListing`]s.
//! - **Automatch.** Players queue with a mode, an army and up to three map vetoes. A clock
//!   thread runs [`AutomatchQueue::try_match`]; each pairing gets its own [`GameServer`] on a
//!   fresh port with an [`AutomatchPlan`] (preset map, reserved seats, auto start), and each
//!   matched player is told [`DirectoryMsg::MatchFound`]. The players then join that session
//!   with the ordinary [`crate::GamePeer`].
//! - **Parties.** Friends find each other with a party code and queue as one ([`PartyBook`]).
//!   Whoever disconnects leaves the party and takes it out of the queue.
//! - **Ladder.** When an automatch session reports its result, the [`LadderStore`] in the
//!   data folder moves every player's Elo and Rank 1-20 for that army and queue, saves
//!   atomically and sends [`DirectoryMsg::LadderUpdate`] to the players still connected. The
//!   result itself goes into the [`MatchHistory`] beside it.
//! - **Watch Live.** The list says which matches can be watched and how far behind their
//!   spectators are; a finished session stays open until its spectators have seen the end.
//!
//! [`DirectoryClient`] is the client side: one connection with a reader thread, polled from
//! the Bevy frame loop without blocking. [`query_matches`] is the one-shot browser query.

use std::collections::BTreeMap;
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, anyhow};
use poz2_sim::stats_hash::short_hash;

use crate::automatch::{AutomatchConfig, AutomatchPairing, AutomatchQueue, PartyBook};
use crate::directory::{DirectoryMsg, MatchKind, MatchListing, ServerInfo};
use crate::elo::PrivateEloStore;
use crate::ladder::{LadderChange, LadderKey, LadderStore, MatchHistory, MatchPlayer, MatchRecord};
use crate::outbox::{CLOSE_GRACE, Outbox};
use crate::protocol::{
    FrameBuf, MAX_STRANGER_FRAME_BYTES, NetMessage, from_payload, pump, to_payload, write_frame,
};
use crate::server::{GameServer, SessionWatch};
use crate::session::{AutomatchPlan, ReservedSeat, ServerEvent, SessionConfig};
use crate::session_proto::{SeatStatus, SessionPhase};
use crate::stats_check::{clean_hash, ranked_stats_refusal};

/// Most rows one leaderboard request returns.
pub const MAX_LEADERBOARD_ROWS: u32 = 100;

/// Most results one history request returns.
pub const MAX_HISTORY_ROWS: u32 = 50;

/// A running automatch nobody is connected to is given up after this long.
const ABANDONED_MS: u64 = 30_000;

/// Matchmaker knobs.
#[derive(Debug, Clone)]
pub struct MatchmakerConfig {
    /// Shown in the browser's server column.
    pub server_name: String,
    /// Title of the server's custom lobby.
    pub custom_title: String,
    /// Where `ladder.json` and `match_history.json` live; `None` keeps both in memory (tests).
    pub data_dir: Option<PathBuf>,
    /// Address automatch sessions bind (`"0.0.0.0"` on a server, `"127.0.0.1"` in tests).
    pub session_host: String,
    /// Ports automatch sessions may use (inclusive). `None` takes any free port.
    pub session_ports: Option<(u16, u16)>,
    /// Settings every automatch session starts from (its team size and plan are filled in).
    pub session_template: SessionConfig,
    pub automatch: AutomatchConfig,
    /// An automatch is called off when not every player joined within this.
    pub join_timeout_ms: u64,
    /// The stats hash a player needs to search, alone or in a party
    /// ([`crate::ranked_stats_refusal`]); the sessions made for them ask for it again. `None`,
    /// the default, takes everybody and matches equal stats.
    pub expected_stats_hash: Option<String>,
    /// A finished automatch stays listed this long.
    pub finished_linger_ms: u64,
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
            expected_stats_hash: None,
            finished_linger_ms: 120_000,
        }
    }
}

/// Most connections at once.
const MAX_CONNS: usize = 1024;

struct LiveAutomatch {
    server: GameServer,
    pairing: AutomatchPairing,
    /// `(name, matchmaker connection)` of every matched player.
    players: Vec<(String, u64)>,
    created_ms: u64,
    started: bool,
    finished_ms: Option<u64>,
    /// Since when nobody has been connected to the running match.
    empty_since_ms: Option<u64>,
}

struct State {
    queue: AutomatchQueue,
    parties: PartyBook,
    ladder: LadderStore,
    history: MatchHistory,
    conns: BTreeMap<u64, Outbox>,
    next_conn: u64,
    custom: Vec<SessionWatch>,
    matches: Vec<LiveAutomatch>,
    log: Vec<String>,
    last_status_ms: u64,
}

struct Shared {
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
            c.push(Arc::new(payload));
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

/// The matchmaker service of a `poz2-server`.
#[must_use]
pub struct MatchmakerServer {
    shared: Arc<Shared>,
    local_addr: SocketAddr,
}

impl MatchmakerServer {
    /// Bind `addr` and load the ladder from `cfg.data_dir`.
    pub fn bind(addr: &str, cfg: MatchmakerConfig) -> anyhow::Result<Self> {
        let listener = TcpListener::bind(addr).with_context(|| format!("bind matchmaker {addr}"))?;
        listener.set_nonblocking(true).context("matchmaker nonblocking")?;
        let local_addr = listener.local_addr().context("matchmaker address")?;
        let (ladder, history) = match &cfg.data_dir {
            Some(dir) => (LadderStore::load_in(dir)?, MatchHistory::load_in(dir)?),
            None => (LadderStore::in_memory(), MatchHistory::in_memory()),
        };
        let seed = crate::session::entropy();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: AutomatchQueue::new(cfg.automatch.clone(), seed),
                parties: PartyBook::new(crate::session::entropy()),
                ladder,
                history,
                conns: BTreeMap::new(),
                next_conn: 0,
                custom: Vec::new(),
                matches: Vec::new(),
                log: Vec::new(),
                last_status_ms: 0,
            }),
            cfg,
            stop: AtomicBool::new(false),
            epoch: Instant::now(),
            threads: Mutex::new(Vec::new()),
        });
        let accept_shared = Arc::clone(&shared);
        shared.spawn("poz2-mm-accept".into(), move || accept_loop(listener, accept_shared))?;
        let clock_shared = Arc::clone(&shared);
        shared.spawn("poz2-mm-clock".into(), move || clock_loop(clock_shared))?;
        Ok(Self { shared, local_addr })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The custom sessions to list (the server's own lobby; replace after a rebind).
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
            conn.kill();
        }
        drop(matches);
        let threads = std::mem::take(&mut *self.shared.threads.lock().unwrap_or_else(|e| e.into_inner()));
        for handle in threads {
            let _ = handle.join();
        }
    }
}

fn listings(cfg: &MatchmakerConfig, state: &State) -> Vec<MatchListing> {
    let mut out: Vec<MatchListing> = state
        .custom
        .iter()
        .filter(|w| !w.is_closed())
        .map(|w| {
            let lobby = w.lobby();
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
            Ok((stream, _)) => {
                if let Err(err) = attach(&shared, stream) {
                    shared.lock().log.push(format!("matchmaker accept failed: {err:#}"));
                }
            }
            Err(_) => thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn attach(shared: &Arc<Shared>, stream: TcpStream) -> anyhow::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let reader = stream.try_clone()?;
    reader.set_read_timeout(Some(Duration::from_millis(100)))?;
    let outbox = Outbox::new(stream);
    let writer = outbox.clone();
    let conn = {
        let mut state = shared.lock();
        if state.conns.len() >= MAX_CONNS {
            return Err(anyhow!("{MAX_CONNS} connections are open already"));
        }
        state.next_conn += 1;
        let conn = state.next_conn;
        state.conns.insert(conn, outbox);
        conn
    };
    let read_shared = Arc::clone(shared);
    let spawned = shared
        .spawn(format!("poz2-mm-write-{conn}"), move || writer.run())
        .and_then(|()| shared.spawn(format!("poz2-mm-read-{conn}"), move || read_loop(read_shared, conn, reader)));
    if spawned.is_err()
        && let Some(outbox) = shared.lock().conns.remove(&conn)
    {
        outbox.kill();
    }
    spawned
}

fn read_loop(shared: Arc<Shared>, conn: u64, mut reader: TcpStream) {
    let mut dec = FrameBuf::with_limit(MAX_STRANGER_FRAME_BYTES);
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
    if let Some(c) = state.conns.remove(&conn) {
        // The reason for closing, if any, is still on its way.
        c.finish(CLOSE_GRACE);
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
            };
            let matches = listings(cfg, state);
            state.send(conn, DirectoryMsg::MatchList { server, matches });
        }
        DirectoryMsg::QueueAutomatch(_) if state.parties.code_of(conn).is_some() => {
            let message = "you are in a party: its leader starts the search, or leave it first".into();
            state.send(conn, DirectoryMsg::Error { message });
        }
        DirectoryMsg::QueueAutomatch(req) => {
            let elo = state.ladder.elo(&LadderKey::new(&req.name, &req.faction, req.mode));
            let queued = check_stats(cfg, state, &req.name, &req.stats_hash)
                .and_then(|()| state.queue.enqueue(conn, req, elo, now));
            let reply = match queued {
                Ok(status) => DirectoryMsg::Queued(status),
                Err(message) => DirectoryMsg::Error { message },
            };
            state.send(conn, reply);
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
        | DirectoryMsg::PartyReady { .. }
        | DirectoryMsg::PartyQueue { .. } => {
            if let Err(message) = handle_party(cfg, state, conn, msg, now) {
                state.send(conn, DirectoryMsg::Error { message });
            }
        }
        DirectoryMsg::Leaderboard { mode, faction, limit } => {
            let rows = state
                .ladder
                .leaderboard(mode, faction.as_deref(), limit.min(MAX_LEADERBOARD_ROWS) as usize);
            state.send(conn, DirectoryMsg::LeaderboardRows { mode, faction, rows });
        }
        DirectoryMsg::Standings { name } => {
            let rows = state.ladder.standings_of(&name);
            state.send(conn, DirectoryMsg::StandingsRows { name, rows });
        }
        DirectoryMsg::LadderSearch { mode, name, limit } => {
            let rows = state.ladder.search(mode, &name, limit.min(MAX_LEADERBOARD_ROWS) as usize);
            state.send(conn, DirectoryMsg::LadderSearchRows { mode, name, rows });
        }
        DirectoryMsg::MatchHistory { name, mode, limit } => {
            let rows = state.history.recent(name.as_deref(), mode, limit.min(MAX_HISTORY_ROWS) as usize);
            state.send(conn, DirectoryMsg::MatchHistoryRows { name, mode, rows });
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
            check_stats(cfg, state, &name, &stats_hash)?;
            state.parties.create(conn, &name, mode, &faction, &client_version, &stats_hash)?;
            stop_solo_search(state, conn);
        }
        DirectoryMsg::PartyJoin { code, name, faction, client_version, stats_hash } => {
            check_stats(cfg, state, &name, &stats_hash)?;
            state.parties.join(conn, &code, &name, &faction, &client_version, &stats_hash)?;
            stop_solo_search(state, conn);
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
        DirectoryMsg::PartyFaction { faction } => state.parties.set_faction(conn, &faction)?,
        DirectoryMsg::PartyReady { ready } => {
            if !ready && let Some(code) = state.parties.code_of(conn) {
                state.stop_party_search(&code);
            }
            state.parties.set_ready(conn, ready)?;
        }
        DirectoryMsg::PartyQueue { vetoes } => {
            let (code, tickets) = state.parties.tickets(conn, &vetoes)?;
            let rated = tickets
                .into_iter()
                .map(|(member, req)| {
                    let elo = state.ladder.elo(&LadderKey::new(&req.name, &req.faction, req.mode));
                    (member, req, elo)
                })
                .collect();
            state.queue.enqueue_party(&code, rated, now)?;
            state.parties.set_queued(&code, true, false);
            for member in state.parties.conns(&code) {
                if let Some(status) = state.queue.status(member, now) {
                    state.send(member, DirectoryMsg::Queued(status));
                }
            }
        }
        _ => {}
    }
    if let Some(code) = state.parties.code_of(conn) {
        state.tell_party(&code);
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

fn tick(cfg: &MatchmakerConfig, state: &mut State, now: u64) {
    for pairing in state.queue.try_match(now) {
        let mut parties: Vec<String> = pairing.teams.iter().flatten().filter_map(|p| p.party.clone()).collect();
        parties.dedup();
        open_automatch(cfg, state, pairing, now);
        for code in parties {
            state.parties.set_queued(&code, false, true);
            state.tell_party(&code);
        }
    }
    if now.saturating_sub(state.last_status_ms) >= 1_000 {
        state.last_status_ms = now;
        for conn in state.queue.conns() {
            if let Some(status) = state.queue.status(conn, now) {
                state.send(conn, DirectoryMsg::Queued(status));
            }
        }
    }
    let mut results = Vec::new();
    for (i, live) in state.matches.iter_mut().enumerate() {
        for event in live.server.poll_events() {
            match event {
                ServerEvent::MatchStarted { .. } => live.started = true,
                ServerEvent::MatchFinished { winning_team } if live.finished_ms.is_none() => {
                    live.finished_ms = Some(now);
                    results.push((i, winning_team, live.server.current_tick()));
                }
                _ => {}
            }
        }
    }
    for (i, winning_team, ticks) in results {
        let live = &state.matches[i];
        let (mode, roster, players) = (live.pairing.mode, live.pairing.roster(), live.players.clone());
        let (pairing, id) = (live.pairing.clone(), format!("{:016x}", live.server.session_id()));
        match state.ladder.apply_result(mode, [&roster[0], &roster[1]], winning_team) {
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
                    ended_unix: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_secs()),
                    players: history_players(&pairing, &changes),
                };
                if let Err(err) = state.history.push(record) {
                    state.log.push(format!("match history save failed: {err:#}"));
                }
                for (_, conn) in &players {
                    state.send(*conn, DirectoryMsg::LadderUpdate(changes.clone()));
                }
            }
            Err(err) => state.log.push(format!("ladder save failed: {err:#}")),
        }
    }
    let join_timeout = cfg.join_timeout_ms;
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
        let keep = if let Some(done) = live.finished_ms {
            still_watched
                || now.saturating_sub(done) < linger && !(nobody_left && lobby.phase == SessionPhase::Finished)
        } else if !live.started {
            now.saturating_sub(live.created_ms) < join_timeout
        } else {
            live.empty_since_ms.is_none_or(|since| now.saturating_sub(since) < empty_grace)
        };
        if !keep && !live.started {
            retired.push(live.players.clone());
        }
        keep
    });
    for players in retired {
        for (_, conn) in players {
            state.send(
                conn,
                DirectoryMsg::Error {
                    message: "the automatch was called off: not every player joined in time".into(),
                },
            );
        }
    }
}

fn open_automatch(cfg: &MatchmakerConfig, state: &mut State, pairing: AutomatchPairing, now: u64) {
    let plan = AutomatchPlan {
        map: pairing.map.clone(),
        seats: pairing
            .teams
            .iter()
            .enumerate()
            .flat_map(|(team, players)| {
                players.iter().map(move |p| ReservedSeat {
                    name: p.name.clone(),
                    team: team as u8,
                    faction_code: p.faction.clone(),
                })
            })
            .collect(),
    };
    let session = SessionConfig {
        team_size: pairing.mode,
        automatch: Some(plan),
        save_replays: cfg.session_template.save_replays && cfg.data_dir.is_some(),
        data_dir: cfg.data_dir.clone(),
        expected_stats_hash: cfg.expected_stats_hash.clone(),
        ..cfg.session_template.clone()
    };
    let server = match bind_session(cfg, session) {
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
    let room_id = format!("{:016x}", server.session_id());
    let roster = pairing.roster();
    let team_elo = [pairing.mean_elo(0), pairing.mean_elo(1)];
    let mut players = Vec::new();
    for (team, side) in pairing.teams.iter().enumerate() {
        for p in side {
            players.push((p.name.clone(), p.conn));
            state.send(
                p.conn,
                DirectoryMsg::MatchFound {
                    room_id: room_id.clone(),
                    mode: pairing.mode,
                    map: pairing.map.clone(),
                    port,
                    team: team as u8,
                    roster: roster.clone(),
                    team_elo,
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
    state.matches.push(LiveAutomatch {
        server,
        pairing,
        players,
        created_ms: now,
        started: false,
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

fn bind_session(cfg: &MatchmakerConfig, session: SessionConfig) -> anyhow::Result<GameServer> {
    let elo = PrivateEloStore::in_memory();
    match cfg.session_ports {
        None => GameServer::bind(&format!("{}:0", cfg.session_host), session, elo),
        Some((lo, hi)) => {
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

