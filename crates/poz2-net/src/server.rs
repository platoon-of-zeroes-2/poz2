//! Threaded TCP host around [`SessionCore`]: the dedicated `poz2-server` binary and the
//! client-hosted fallback both run this.
//!
//! One accept thread, one reader and one writer thread per connection, and one clock thread
//! that runs [`SessionCore::update`] (timers and automatic tick sealing). Every core call
//! happens under one mutex, and outbound frames are queued to the per-connection writer
//! channels before the mutex is released, so each peer sees frames in core order. Writers
//! never take the core lock, so a slow or dead peer cannot stall the match for the others.

use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;

use crate::elo::PrivateEloStore;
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

/// How long a closing server lets its last words reach the players.
const DROP_GRACE: Duration = Duration::from_millis(250);

struct State {
    core: SessionCore,
    conns: BTreeMap<ConnId, Outbox>,
    next_conn: ConnId,
    events: Vec<ServerEvent>,
    /// Set by `Drop` under the lock: a dying server tells nobody anything more (late
    /// disconnect broadcasts would hand peers a half-empty failover roster).
    closing: bool,
}

struct Shared {
    state: Mutex<State>,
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
                        if let Some(outbox) = self.conns.get(&conn) {
                            outbox.push(Arc::clone(&payload));
                        }
                    }
                }
                Outbound::Close(conn) => {
                    // The writer still sends the queued frames (the error reason) and then
                    // shuts the socket.
                    if let Some(outbox) = self.conns.remove(&conn) {
                        outbox.finish(CLOSE_GRACE);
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
        let epoch = Instant::now();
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
            stop: AtomicBool::new(false),
            epoch,
            accept: Mutex::new(None),
            threads: Mutex::new(Vec::new()),
        });
        let accept_shared = Arc::clone(&shared);
        let accept = thread::Builder::new()
            .name("coh2-session-accept".to_string())
            .spawn(move || accept_loop(listener, accept_shared))
            .context("spawn accept thread")?;
        *shared.accept.lock().unwrap_or_else(|err| err.into_inner()) = Some(accept);
        let clock_shared = Arc::clone(&shared);
        shared.spawn("coh2-session-clock".to_string(), move || {
            clock_loop(clock_shared);
        })?;
        Ok(Self { shared, local_addr })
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
        self.shared.stop.load(Ordering::SeqCst)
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
            std::mem::take(&mut state.conns).into_values().collect()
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
            Ok((stream, _)) => {
                if let Err(err) = attach(&shared, stream) {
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

fn attach(shared: &Arc<Shared>, stream: TcpStream) -> anyhow::Result<()> {
    stream.set_nonblocking(false).context("blocking socket")?;
    stream.set_nodelay(true).context("tcp nodelay")?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .context("write timeout")?;
    let reader = stream.try_clone().context("clone socket")?;
    reader
        .set_read_timeout(Some(Duration::from_millis(100)))
        .context("read timeout")?;
    if shared.lock().conns.len() >= MAX_CONNS {
        turn_away(&stream, &NetMessage::Session(NetMsg::Error { message: reject::HOST_BUSY.into() }));
        anyhow::bail!("{MAX_CONNS} connections are open already");
    }
    let outbox = Outbox::new(stream);
    let writer = outbox.clone();
    let conn = {
        // Only this thread adds connections, so there is still room.
        let mut state = shared.lock();
        state.next_conn += 1;
        let conn = state.next_conn;
        state.conns.insert(conn, outbox);
        let now = shared.now_ms();
        state.core.on_connect(conn, now);
        state.flush();
        conn
    };
    let read_shared = Arc::clone(shared);
    let spawned = shared
        .spawn(format!("coh2-session-write-{conn}"), move || writer.run())
        .and_then(|()| {
            shared.spawn(format!("coh2-session-read-{conn}"), move || {
                read_loop(read_shared, conn, reader);
            })
        });
    if spawned.is_err() {
        // Without both threads the connection would stay half alive forever.
        let mut state = shared.lock();
        state.core.on_disconnect(conn, shared.now_ms());
        if let Some(outbox) = state.conns.remove(&conn) {
            outbox.kill();
        }
        state.flush();
    }
    spawned
}

fn read_loop(shared: Arc<Shared>, conn: ConnId, mut reader: TcpStream) {
    let mut dec = FrameBuf::with_limit(MAX_STRANGER_FRAME_BYTES);
    let mut why: Option<String> = None;
    let mut joined = false;
    let opened = Instant::now();
    'read: while !shared.stop.load(Ordering::SeqCst) {
        if !joined && opened.elapsed() >= FIRST_FRAME_TIMEOUT {
            why = Some(reject::NO_HELLO.to_string());
            break;
        }
        match pump(&mut reader, &mut dec) {
            Ok(None) | Err(_) => break,
            Ok(Some(frames)) => {
                for frame in frames {
                    let msg = match from_payload(&frame) {
                        Ok(NetMessage::Session(msg)) => msg,
                        // A LAN player or a server browser: they came to the wrong port.
                        Ok(_) => {
                            why = Some("this is a POZ2 session server, not a LAN or P2P room or a matchmaker".to_string());
                            break 'read;
                        }
                        // Milestone 72: most likely a client whose build has messages this one lacks.
                        Err(_) => {
                            why = Some(reject::unreadable());
                            break 'read;
                        }
                    };
                    let now = shared.now_ms();
                    let mut state = shared.lock();
                    if !state.conns.contains_key(&conn) {
                        break 'read;
                    }
                    state.core.on_message(conn, msg, now);
                    state.flush();
                    if !joined && state.core.has_joined(conn) {
                        joined = true;
                        dec.set_limit(MAX_FRAME_BYTES);
                    }
                }
            }
        }
    }
    let now = shared.now_ms();
    let mut state = shared.lock();
    state.core.on_disconnect(conn, now);
    if let Some(outbox) = state.conns.remove(&conn) {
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
