//! Threaded TCP host around [`SessionCore`]: the dedicated `poz2-server` binary and the
//! client-hosted fallback both run this.
//!
//! One accept thread, one reader and one writer thread per connection, and one clock thread
//! that runs [`SessionCore::update`] (timers and automatic tick sealing). Every core call
//! happens under one mutex, and outbound frames are queued to the per-connection writer
//! channels before the mutex is released, so each peer sees frames in core order. Writers
//! never take the core lock, so a slow or dead peer cannot stall the match for the others.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;

use crate::crowd::{Throttle, counted_address, hold_back};
use crate::elo::PrivateEloStore;
use crate::metrics::{Presence, ServerMetrics};
use crate::outbox::{CLOSE_GRACE, Outbox, turn_away};
use crate::protocol::{
    FIRST_FRAME_TIMEOUT, FrameBuf, MAX_FRAME_BYTES, MAX_STRANGER_FRAME_BYTES, NetMessage, TickBundle, from_payload,
    pump, to_payload,
};
use crate::reject;
use crate::session::{BroadcastInfo, ConnId, Outbound, ServerEvent, ServerSeed, SessionConfig, SessionCore};
use crate::session_proto::{NetMsg, SessionLobby, SessionPhase};

/// Ceiling on buffered events when nobody drains them (a headless server logs and drains).
const MAX_BUFFERED_EVENTS: usize = 4096;

/// Most connections at once (players, spectators and peers still saying hello).
const MAX_CONNS: usize = 64;

/// What one connection may ask for in a second, in the units of [`price`], and at once. A player
/// needs a small part of it.
pub(crate) const UNITS_PER_SEC: u32 = 2_000;
pub(crate) const UNITS_AT_ONCE: u32 = 20_000;

/// How long a closing server lets its last words reach the players.
const DROP_GRACE: Duration = Duration::from_millis(250);

struct State {
    core: SessionCore,
    conns: BTreeMap<ConnId, Line>,
    next_conn: ConnId,
    events: Vec<ServerEvent>,
    /// Set by `Drop` under the lock: a dying server tells nobody anything more (late
    /// disconnect broadcasts would hand peers a half-empty failover roster).
    closing: bool,
}

/// One open connection.
struct Line {
    outbox: Outbox,
    /// Where it calls from, if that counts ([`counted_address`]).
    from: Option<IpAddr>,
    /// Counts them as here, once they have joined.
    presence: Option<Presence>,
}

pub(crate) struct Shared {
    state: Mutex<State>,
    metrics: Option<ServerMetrics>,
    stop: AtomicBool,
    epoch: Instant,
    accept: Mutex<Option<JoinHandle<()>>>,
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
        let handle = thread::Builder::new()
            .name(name)
            .spawn(body)
            .context("spawn server thread")?;
        let mut threads = self.threads.lock().unwrap_or_else(|err| err.into_inner());
        threads.retain(|handle| !handle.is_finished());
        threads.push(handle);
        Ok(())
    }

    /// The server is gone or going. A [`SessionWatch`] can still hold this much of it.
    pub(crate) fn is_closed(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// Whether anybody is connected, and all of them from `ip`.
    pub(crate) fn is_held_by(&self, ip: IpAddr) -> bool {
        let state = self.lock();
        !state.conns.is_empty() && state.conns.values().all(|line| line.from == Some(ip))
    }

    /// Whether nobody is connected.
    pub(crate) fn is_empty(&self) -> bool {
        self.lock().conns.is_empty()
    }

    /// Ask the session something.
    pub(crate) fn ask<T>(&self, question: impl FnOnce(&SessionCore) -> T) -> T {
        question(&self.lock().core)
    }
}

impl State {
    /// Move core output onto the writer queues (call with the lock held).
    fn flush(&mut self) {
        if self.closing {
            self.core.drain_outbound();
            self.core.drain_events();
            return;
        }
        for out in self.core.drain_outbound() {
            match out {
                Outbound::Send { to, msg } => {
                    let payload = match to_payload(&NetMessage::Session(msg)) {
                        Ok(payload) => payload,
                        Err(err) => {
                            self.events.push(ServerEvent::Log(format!("frame for conns {to:?} not sent: {err:#}")));
                            continue;
                        }
                    };
                    let payload = Arc::new(payload);
                    for conn in to {
                        if let Some(line) = self.conns.get(&conn) {
                            line.outbox.push(Arc::clone(&payload));
                        }
                    }
                }
                Outbound::Close(conn) => {
                    // The writer still sends the queued frames (the error reason) and then
                    // shuts the socket.
                    if let Some(line) = self.conns.remove(&conn) {
                        line.outbox.finish(CLOSE_GRACE);
                    }
                }
            }
        }
        self.events.extend(self.core.drain_events());
        if self.events.len() > MAX_BUFFERED_EVENTS {
            let excess = self.events.len() - MAX_BUFFERED_EVENTS;
            self.events.drain(..excess);
        }
    }
}

/// Session host: dedicated server or client-host fallback.
///
/// Dropping it closes every connection, which is what peers see when a host dies. Outside a match
/// they are told that the room closed.
#[must_use]
pub struct GameServer {
    shared: Arc<Shared>,
    local_addr: SocketAddr,
}

impl GameServer {
    /// Bind `addr` (`"0.0.0.0:7777"` for a dedicated box, `"127.0.0.1:0"` in tests).
    pub fn bind(addr: &str, cfg: SessionConfig, elo: PrivateEloStore) -> anyhow::Result<Self> {
        let listener = TcpListener::bind(addr).with_context(|| format!("bind {addr}"))?;
        Self::from_listener(listener, cfg, elo, None)
    }

    /// Host on an already bound listener; with `seed`, carry on a match as failover host.
    pub fn from_listener(
        listener: TcpListener,
        cfg: SessionConfig,
        elo: PrivateEloStore,
        seed: Option<ServerSeed>,
    ) -> anyhow::Result<Self> {
        listener
            .set_nonblocking(true)
            .context("set listener nonblocking")?;
        let local_addr = listener.local_addr().context("listener address")?;
        let server = Self::start(cfg, elo, seed, local_addr)?;
        let accept_shared = Arc::clone(&server.shared);
        let accept = thread::Builder::new()
            .name("coh2-session-accept".to_string())
            .spawn(move || accept_loop(listener, accept_shared))
            .context("spawn accept thread")?;
        *server.shared.accept.lock().unwrap_or_else(|err| err.into_inner()) = Some(accept);
        Ok(server)
    }

    /// Run the session itself. Its connections come from a listener of its own, or from the
    /// [`crate::SessionHub`] it is a room of; `local_addr` is where that listens.
    pub(crate) fn start(
        cfg: SessionConfig,
        elo: PrivateEloStore,
        seed: Option<ServerSeed>,
        local_addr: SocketAddr,
    ) -> anyhow::Result<Self> {
        let epoch = Instant::now();
        let metrics = cfg.metrics.clone();
        let core = match seed {
            Some(seed) => SessionCore::from_seed(cfg, elo, seed, 0),
            None => SessionCore::new(cfg, elo),
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                core,
                conns: BTreeMap::new(),
                next_conn: 0,
                events: Vec::new(),
                closing: false,
            }),
            metrics,
            stop: AtomicBool::new(false),
            epoch,
            accept: Mutex::new(None),
            threads: Mutex::new(Vec::new()),
        });
        let clock_shared = Arc::clone(&shared);
        shared.spawn("coh2-session-clock".to_string(), move || {
            clock_loop(clock_shared);
        })?;
        Ok(Self { shared, local_addr })
    }

    pub(crate) fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn session_id(&self) -> u64 {
        self.shared.lock().core.session_id()
    }

    pub fn lobby(&self) -> SessionLobby {
        self.shared.lock().core.lobby()
    }

    /// A copy of the private rating table (and the file it saves to, if any).
    pub fn elo(&self) -> PrivateEloStore {
        self.shared.lock().core.elo().clone()
    }

    pub fn phase(&self) -> SessionPhase {
        self.shared.lock().core.phase()
    }

    pub fn current_tick(&self) -> u64 {
        self.shared.lock().core.current_tick()
    }

    /// The running match as spectators may find it.
    pub fn broadcast_info(&self) -> BroadcastInfo {
        self.shared.lock().core.broadcast_info()
    }

    pub fn verified_hash(&self, tick: u64) -> Option<u64> {
        self.shared.lock().core.verified_hash(tick)
    }

    pub fn history(&self) -> Vec<TickBundle> {
        self.shared.lock().core.history().to_vec()
    }

    /// Seal one tick by hand (for `tick_hz == 0` sessions).
    pub fn seal_tick(&self) -> Option<TickBundle> {
        let mut state = self.shared.lock();
        let bundle = state.core.seal_tick();
        state.flush();
        bundle
    }

    /// Run the core's timers now instead of waiting for the clock thread.
    pub fn update(&self) {
        let now = self.shared.now_ms();
        let mut state = self.shared.lock();
        state.core.update(now);
        state.flush();
    }

    /// Write the current match to `<dir>/replays/`.
    pub fn save_replay(&self, dir: &std::path::Path) -> anyhow::Result<std::path::PathBuf> {
        self.shared.lock().core.save_replay(dir)
    }

    /// Drain buffered [`ServerEvent`]s.
    #[must_use]
    pub fn poll_events(&self) -> Vec<ServerEvent> {
        std::mem::take(&mut self.shared.lock().events)
    }

    /// Milestone 78: a read-only view of this session for the match browser.
    pub fn watch(&self) -> SessionWatch {
        SessionWatch {
            shared: Arc::clone(&self.shared),
            port: self.local_addr.port(),
        }
    }
}

/// Milestone 78: a cheap, cloneable read-only view of a [`GameServer`]'s lobby, for the
/// matchmaker's match list. It stays valid (frozen) after the server is dropped.
#[derive(Clone)]
pub struct SessionWatch {
    shared: Arc<Shared>,
    port: u16,
}

impl SessionWatch {
    pub fn lobby(&self) -> SessionLobby {
        self.shared.lock().core.lobby()
    }

    /// The running match as spectators may find it.
    pub fn broadcast_info(&self) -> BroadcastInfo {
        self.shared.lock().core.broadcast_info()
    }

    /// The session's port.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Whether the server behind it has shut down.
    pub fn is_closed(&self) -> bool {
        self.shared.is_closed()
    }
}

impl Drop for GameServer {
    fn drop(&mut self) {
        // Go silent before anything else: once `stop` is set, reader threads exit and run
        // their disconnect handling, and those broadcasts must not reach peers (each would
        // see a different, shrinking failover roster and elect a different host).
        self.shared.lock().closing = true;
        self.shared.stop.store(true, Ordering::SeqCst);
        // Stop accepting first, so nobody slips in while the server is closing; this also
        // closes the listener.
        let accept = self
            .shared
            .accept
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take();
        if let Some(handle) = accept {
            let _ = handle.join();
        }
        let outboxes: Vec<Outbox> = {
            let mut state = self.shared.lock();
            state.closing = true;
            std::mem::take(&mut state.conns).into_values().map(|line| line.outbox).collect()
        };
        // In a match a word from a dying host would keep its peers from taking over.
        let in_match = self.shared.lock().core.phase() == SessionPhase::InMatch;
        let closed = NetMessage::Session(NetMsg::Error { message: reject::ROOM_CLOSED.into() });
        let farewell = to_payload(&closed).ok().filter(|_| !in_match).map(Arc::new);
        for outbox in outboxes {
            match &farewell {
                Some(payload) => {
                    outbox.push(Arc::clone(payload));
                    outbox.finish(DROP_GRACE);
                }
                None => outbox.kill(),
            }
        }
        let threads = std::mem::take(
            &mut *self
                .shared
                .threads
                .lock()
                .unwrap_or_else(|err| err.into_inner()),
        );
        for handle in threads {
            let _ = handle.join();
        }
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, from)) => {
                if let Err(err) = Caller::new(stream, from.ip()).and_then(|caller| adopt(&shared, caller)) {
                    shared
                        .lock()
                        .events
                        .push(ServerEvent::Log(format!("accept failed: {err:#}")));
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                thread::sleep(Duration::from_millis(5));
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn clock_loop(shared: Arc<Shared>) {
    while !shared.stop.load(Ordering::SeqCst) {
        let now = shared.now_ms();
        {
            let mut state = shared.lock();
            state.core.update(now);
            state.flush();
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// One connection as it is handed to a session.
pub(crate) struct Caller {
    stream: TcpStream,
    /// Where it calls from, if that counts ([`counted_address`]).
    pub(crate) from: Option<IpAddr>,
    pub(crate) reader: TcpStream,
    pub(crate) dec: FrameBuf,
    /// Frames read already, by whoever had to find out which session is meant.
    pub(crate) early: Vec<Vec<u8>>,
}

impl Caller {
    /// Set up the socket of a connection just accepted `from` there.
    pub(crate) fn new(stream: TcpStream, from: IpAddr) -> anyhow::Result<Self> {
        stream.set_nonblocking(false).context("blocking socket")?;
        stream.set_nodelay(true).context("tcp nodelay")?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .context("write timeout")?;
        let reader = stream.try_clone().context("clone socket")?;
        reader
            .set_read_timeout(Some(Duration::from_millis(100)))
            .context("read timeout")?;
        let from = counted_address(from);
        Ok(Self { stream, from, reader, dec: FrameBuf::with_limit(MAX_STRANGER_FRAME_BYTES), early: Vec::new() })
    }

    /// Say why there is no place for them, and hang up.
    pub(crate) fn turn_away(self, message: &str) {
        turn_away(&self.stream, &NetMessage::Session(NetMsg::Error { message: message.into() }));
    }
}

/// What `msg` of `bytes` costs a connection of its [`UNITS_PER_SEC`]: by what the session has to do
/// for it, and by what it keeps or passes on to everybody.
fn price(msg: &NetMsg, bytes: usize) -> u32 {
    // Half of it at most, so that adding to it cannot overflow.
    let size = |per: usize| u32::try_from(bytes / per).map_or(u32::MAX / 2, |units| units.min(u32::MAX / 2));
    let units = match msg {
        // Often, and cheap: a player who replays a long match reports many hashes in a row.
        NetMsg::Ping { .. } | NetMsg::StateHash { .. } | NetMsg::ResyncAck { .. } | NetMsg::WorldReady { .. } => size(16),
        // Kept for as long as the match runs: 32 KB a second.
        NetMsg::Commands { .. } => 10 + size(16),
        // One player gives the orders of every AI army.
        NetMsg::AiCommands { .. } => 10 + size(128),
        // Megabytes, but the server asked for them.
        NetMsg::SnapshotOffer { .. } => size(4096),
        // Another player has to send their whole world.
        NetMsg::RequestResync => UNITS_PER_SEC,
        NetMsg::SetEloVisibility { .. } => 200,
        NetMsg::TelestratorStroke { .. } => 40 + size(16),
        // The whole lobby goes out to everybody.
        _ => 100 + size(16),
    };
    // Nobody is made to wait so long that they seem to be gone.
    units.clamp(1, UNITS_AT_ONCE / 2)
}

/// The session message in `frame`, or what to tell whoever sent something else.
pub(crate) fn session_msg(frame: &[u8]) -> Result<NetMsg, String> {
    match from_payload(frame) {
        Ok(NetMessage::Session(msg)) => Ok(msg),
        // A LAN player or a server browser: they came to the wrong port.
        Ok(_) => Err("this is a POZ2 session server, not a LAN or P2P room or a matchmaker".to_string()),
        // Milestone 72: most likely a client whose build has messages this one lacks.
        Err(_) => Err(reject::unreadable()),
    }
}

/// Take a connection into the session.
pub(crate) fn adopt(shared: &Arc<Shared>, caller: Caller) -> anyhow::Result<()> {
    let (conn, writer, reader, dec, early) = {
        let mut state = shared.lock();
        // Connections come in on several threads at once: the count holds only under this lock.
        let refusal = if state.closing {
            Some((reject::ROOM_CLOSED, "the room is closing".to_string()))
        } else if state.conns.len() >= MAX_CONNS {
            Some((reject::HOST_BUSY, format!("{MAX_CONNS} connections are open already")))
        } else {
            None
        };
        if let Some((message, why)) = refusal {
            drop(state);
            caller.turn_away(message);
            anyhow::bail!(why);
        }
        let Caller { stream, from, reader, dec, early } = caller;
        let outbox = Outbox::new(stream);
        let writer = outbox.clone();
        state.next_conn += 1;
        let conn = state.next_conn;
        state.conns.insert(conn, Line { outbox, from, presence: None });
        let now = shared.now_ms();
        state.core.on_connect(conn, now);
        state.flush();
        (conn, writer, reader, dec, early)
    };
    let read_shared = Arc::clone(shared);
    let spawned = shared
        .spawn(format!("coh2-session-write-{conn}"), move || writer.run())
        .and_then(|()| {
            shared.spawn(format!("coh2-session-read-{conn}"), move || {
                read_loop(read_shared, conn, reader, dec, early);
            })
        });
    if spawned.is_err() {
        // Without both threads the connection would stay half alive forever.
        let mut state = shared.lock();
        state.core.on_disconnect(conn, shared.now_ms());
        if let Some(line) = state.conns.remove(&conn) {
            line.outbox.kill();
        }
        state.flush();
    }
    spawned
}

/// Read what `conn` says, `frames` first: those were read before the session took it in.
fn read_loop(shared: Arc<Shared>, conn: ConnId, mut reader: TcpStream, mut dec: FrameBuf, mut frames: Vec<Vec<u8>>) {
    let mut why: Option<String> = None;
    let mut joined = false;
    let opened = Instant::now();
    let mut throttle = Throttle::new(UNITS_PER_SEC, UNITS_AT_ONCE, opened);
    let gone = || shared.stop.load(Ordering::SeqCst) || !shared.lock().conns.contains_key(&conn);
    'read: while !shared.stop.load(Ordering::SeqCst) {
        for frame in std::mem::take(&mut frames) {
            let msg = match session_msg(&frame) {
                Ok(msg) => msg,
                Err(message) => {
                    why = Some(message);
                    break 'read;
                }
            };
            let wait = throttle.spend(price(&msg, frame.len()), Instant::now());
            hold_back(wait, gone);
            let now = shared.now_ms();
            let mut state = shared.lock();
            if !state.conns.contains_key(&conn) {
                break 'read;
            }
            let hello = shared.metrics.as_ref().filter(|_| !joined).zip(match &msg {
                NetMsg::Hello { pubkey_hex, client_version, .. } => Some((pubkey_hex.clone(), client_version.clone())),
                _ => None,
            });
            state.core.on_message(conn, msg, now);
            state.flush();
            if !joined && state.core.has_joined(conn) {
                joined = true;
                if let Some((metrics, (key, version))) = hello
                    && let Some(line) = state.conns.get_mut(&conn)
                {
                    metrics.welcome(&mut line.presence, key.as_deref(), &version);
                }
                dec.set_limit(MAX_FRAME_BYTES);
            }
        }
        if !joined && opened.elapsed() >= FIRST_FRAME_TIMEOUT {
            why = Some(reject::NO_HELLO.to_string());
            break;
        }
        match pump(&mut reader, &mut dec) {
            Ok(None) | Err(_) => break,
            Ok(Some(more)) => frames = more,
        }
    }
    let now = shared.now_ms();
    let mut state = shared.lock();
    state.core.on_disconnect(conn, now);
    if let Some(Line { outbox, .. }) = state.conns.remove(&conn) {
        // The writer sends the line and then closes the socket.
        if let Some(message) = why
            && let Ok(payload) = to_payload(&NetMessage::Session(NetMsg::Error { message }))
        {
            outbox.push(Arc::new(payload));
            outbox.finish(CLOSE_GRACE);
        } else {
            outbox.kill();
        }
    }
    state.flush();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::write_frame;

    fn say(line: &TcpStream, msg: NetMsg) {
        write_frame(line, &to_payload(&NetMessage::Session(msg)).unwrap()).unwrap();
    }

    fn join(server: &GameServer, name: &str) -> TcpStream {
        let line = TcpStream::connect(server.local_addr()).unwrap();
        line.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        say(&line, NetMsg::Hello {
            name: name.into(),
            reconnect_token: None,
            failover_addr: None,
            resume: None,
            spectator: false,
            client_version: poz2_version::wire_version(),
            stats_hash: String::new(),
            pubkey_hex: None,
            room_id: None,
        });
        line
    }

    fn hear(line: &TcpStream, dec: &mut FrameBuf) -> Vec<NetMsg> {
        let frames = pump(&mut { line }, dec).unwrap().unwrap_or_default();
        frames.iter().map(|frame| session_msg(frame).unwrap()).collect()
    }

    /// Every change of a player's seat goes out to everybody. A stranger who made thousands a
    /// second filled the lines of the others until they were cut off, which costs a matched player
    /// Elo.
    #[test]
    fn one_player_cannot_flood_the_others() {
        const CHANGES: usize = 3_000;
        let server = GameServer::bind("127.0.0.1:0", SessionConfig::default(), PrivateEloStore::in_memory()).unwrap();
        let victim = join(&server, "Ann");
        let pest = join(&server, "Bob");
        let start = Instant::now();
        while server.lobby().occupied().count() < 2 {
            assert!(start.elapsed() < Duration::from_secs(10), "both get a seat");
            thread::sleep(Duration::from_millis(5));
        }
        let start = Instant::now();
        // In a thread: the line fills up while the server does not read on.
        let flood = thread::spawn(move || {
            for n in 0..CHANGES {
                let msg = NetMessage::Session(NetMsg::SetReady { ready: n.is_multiple_of(2) });
                if write_frame(&pest, &to_payload(&msg).unwrap()).is_err() {
                    break;
                }
            }
            pest
        });
        let (mut dec, mut lobbies, mut pong) = (FrameBuf::new(), 0, false);
        say(&victim, NetMsg::Ping { seq: 1 });
        while start.elapsed() < Duration::from_secs(1) {
            for msg in hear(&victim, &mut dec) {
                lobbies += usize::from(matches!(msg, NetMsg::Lobby(_)));
                pong |= matches!(msg, NetMsg::Pong { seq: 1 });
            }
        }
        let earned = UNITS_AT_ONCE + (start.elapsed().as_secs_f64() * f64::from(UNITS_PER_SEC)).ceil() as u32;
        // Two more for the two who came in.
        assert!(lobbies > 0 && lobbies <= earned as usize / 100 + 3, "{lobbies} lobbies");
        assert!(pong, "the others are heard as ever");
        let closing = Instant::now();
        drop(server);
        assert!(closing.elapsed() < Duration::from_secs(5), "a closing server waits for no pest");
        drop(flood.join().unwrap());
    }

    #[test]
    fn a_price_is_by_what_a_message_does_and_never_out_of_reach() {
        let ping = price(&NetMsg::Ping { seq: 1 }, 30);
        let orders = |bytes| price(&NetMsg::Commands { commands: Vec::new() }, bytes);
        assert!(ping < orders(300) && orders(300) < orders(3_000));
        assert!(orders(3_000) < price(&NetMsg::RequestResync, 30));
        assert_eq!(orders(MAX_FRAME_BYTES), UNITS_AT_ONCE / 2);
        // Ten orders of two kilobytes a second are more than anybody gives for long.
        assert!(10 * orders(2_000) < UNITS_PER_SEC);
    }
}
