//! Session peer: what a game client (or the hosting player) runs against a [`GameServer`].
//!
//! [`GamePeer::poll`] never blocks for long: it drains frames the reader thread queued and
//! advances the reconnect / failover state machine. The game owns the simulation, so the peer
//! hands it everything sim-shaped as [`PeerEvent`]s and takes back hashes, snapshots and
//! resync acknowledgements through plain method calls.
//!
//! # Failover
//!
//! When the host connection drops mid-match the peer tries, in order: the old host once (a
//! blip on our side reconnects there), then each candidate of the last
//! [`NetMsg::FailoverRoster`] (lowest `PlayerId` first), giving each
//! [`PeerConfig::target_timeout`]. When the next candidate is this peer, [`PeerEvent::PromoteRequired`]
//! asks the game for its world, and [`GamePeer::promote_to_host`] starts a [`GameServer`] on
//! the listener reserved at join time, seeded with that world, then rejoins it over loopback.
//! Every surviving peer computes the same order, so they converge on the same host.
//!
//! A host that is alive and closes the connection says why first. When the reason will not go
//! away (another build, another connection of the same player, a world that cannot be brought
//! in step), the peer stops with [`PeerEvent::Disconnected`] instead of coming back for ever;
//! so it does after a few returns that did not last.
//!
//! # Snapshots
//!
//! A world on a large 4v4 map is bigger than a frame may be. Peers pack the snapshots they send
//! ([`GamePeer::pack_snapshot`]) and unpack the ones they get, so the game sees plain ones and
//! the host only relays bytes.

use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use poz2_sim::{PlayerId, SimCommand};

use crate::directory::DirectoryMsg;
use crate::elo::PrivateEloStore;
use crate::ping::PingMeter;
use crate::protocol::{
    FrameBuf, NetMessage, ServerMsg, TickBundle, from_payload, pump, to_payload, write_frame,
};
use crate::reject::{self, RejectKind};
use crate::server::GameServer;
use crate::session::{OPENING_HOLD_MS, ServerSeed, SessionConfig, SpectatorPolicy};
use crate::session_proto::{NetMsg, ResumePoint, SeatStatus, SessionLobby, SessionPhase};

/// How a peer joins and how it behaves if the host dies.
#[derive(Debug, Clone)]
pub struct PeerConfig {
    pub name: String,
    pub spectator: bool,
    /// Token from an earlier [`NetMsg::Welcome`], to reclaim a seat.
    pub reconnect_token: Option<u64>,
    /// Where this peer's world stands, so a reconnect can skip the snapshot.
    pub resume: Option<ResumePoint>,
    /// Reserve a listener here (e.g. `"0.0.0.0:0"`) and offer to host if the host dies.
    pub failover_listen: Option<String>,
    /// Address other peers should dial for that listener (defaults to its local address).
    pub failover_advertise: Option<String>,
    /// Server settings used if this peer is promoted (tick rate and hash interval come from
    /// the running match).
    pub failover_template: SessionConfig,
    /// How long to keep trying one failover candidate before moving to the next.
    pub target_timeout: Duration,
    /// Milestone 65: the build announced in [`NetMsg::Hello`]; defaults to this binary's
    /// [`poz2_version::wire_version`].
    pub client_version: String,
    /// The hash of this game's stats, announced in [`NetMsg::Hello`]; empty (the default)
    /// when it is not known.
    pub stats_hash: String,
    /// This player's key ([`crate::PlayerIdentity::pubkey_hex`]). Whoever queued as a verified
    /// player must send it: their seat in the match is held for that key.
    pub pubkey_hex: Option<String>,
    /// The room to ask for on a server with several ([`crate::room_id_of`]), until a
    /// [`NetMsg::Welcome`] names the session this peer belongs to.
    pub room_id: Option<String>,
}

impl Default for PeerConfig {
    fn default() -> Self {
        Self {
            name: "player".to_string(),
            spectator: false,
            reconnect_token: None,
            resume: None,
            failover_listen: None,
            failover_advertise: None,
            // For the matches after the one that is taken over.
            failover_template: SessionConfig { opening_hold_ms: OPENING_HOLD_MS, ..SessionConfig::default() },
            target_timeout: Duration::from_secs(3),
            client_version: poz2_version::wire_version(),
            stats_hash: String::new(),
            pubkey_hex: None,
            room_id: None,
        }
    }
}

/// What [`GamePeer::poll`] reports.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant, reason = "Net carries every server frame; boxing it would add an allocation per frame")]
pub enum PeerEvent {
    /// A server frame, passed through unchanged.
    Net(NetMsg),
    /// The host connection dropped mid-match; failover started. `elected` is the first
    /// roster candidate (`None` when nobody offered to host).
    HostLost { elected: Option<PlayerId> },
    /// This peer is the next failover host: call [`GamePeer::promote_to_host`] with the
    /// world at `tick` (the last tick this peer applied).
    PromoteRequired { tick: u64 },
    /// Hosting now on `addr`.
    Promoted { addr: SocketAddr },
    /// Connected to a host again (old host or failover host); a Welcome follows.
    Reconnected { addr: String },
    /// Gone for good (not in a match, or no candidate answered).
    Disconnected { reason: String },
}

#[derive(Debug, Clone, PartialEq)]
enum Target {
    OldHost(String),
    Peer(PlayerId, String),
    Me,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FoPhase {
    Dialing,
    /// Connected; waiting this long for a Welcome before trying the next candidate.
    AwaitWelcome(Instant, Duration),
    AwaitPromotion,
}

#[derive(Debug, Clone)]
struct Failover {
    targets: Vec<Target>,
    index: usize,
    started: Instant,
    next_attempt: Instant,
    phase: FoPhase,
}

struct Link {
    writer: std::sync::Arc<Mutex<TcpStream>>,
    rx: Receiver<NetMsg>,
    alive: std::sync::Arc<AtomicBool>,
    /// The hello is out, so the reader thread may ping.
    greeted: std::sync::Arc<AtomicBool>,
    stop: std::sync::Arc<AtomicBool>,
    ping: std::sync::Arc<PingMeter>,
    reader: Option<JoinHandle<()>>,
}

impl Link {
    fn open(addr: &str, timeout: Duration) -> anyhow::Result<Self> {
        let mut last = None;
        let mut stream = None;
        for sockaddr in addr
            .to_socket_addrs()
            .with_context(|| format!("resolve {addr}"))?
        {
            match TcpStream::connect_timeout(&sockaddr, timeout) {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(err) => last = Some(err),
            }
        }
        let stream = match (stream, last) {
            (Some(stream), _) => stream,
            (None, Some(err)) => return Err(err).with_context(|| format!("connect {addr}")),
            (None, None) => anyhow::bail!("no address resolved for {addr}"),
        };
        stream.set_nodelay(true).context("tcp nodelay")?;
        stream
            .set_write_timeout(Some(Duration::from_secs(5)))
            .context("write timeout")?;
        let mut reader = stream.try_clone().context("clone socket")?;
        reader
            .set_read_timeout(Some(Duration::from_millis(100)))
            .context("read timeout")?;
        let (tx, rx) = mpsc::channel();
        let alive = std::sync::Arc::new(AtomicBool::new(true));
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let ping = std::sync::Arc::new(PingMeter::default());
        let greeted = std::sync::Arc::new(AtomicBool::new(false));
        let writer = std::sync::Arc::new(Mutex::new(stream));
        let (thread_alive, thread_stop, thread_ping) = (alive.clone(), stop.clone(), ping.clone());
        let (thread_greeted, thread_writer) = (greeted.clone(), writer.clone());
        let handle = thread::Builder::new()
            .name("coh2-peer-read".to_string())
            .spawn(move || {
                let mut dec = FrameBuf::new();
                'read: while !thread_stop.load(Ordering::SeqCst) {
                    if thread_greeted.load(Ordering::SeqCst)
                        && let Some(seq) = thread_ping.due(Instant::now())
                    {
                        // A line that is really gone ends the read below.
                        let _ = send_on(&thread_writer, NetMsg::Ping { seq });
                    }
                    match pump(&mut reader, &mut dec) {
                        Ok(None) | Err(_) => break,
                        Ok(Some(frames)) => {
                            for frame in frames {
                                match from_payload(&frame) {
                                    Ok(NetMessage::Session(NetMsg::Pong { seq }))
                                        if thread_ping.pong(seq, Instant::now()) => {}
                                    Ok(NetMessage::Session(mut msg)) => {
                                        if let NetMsg::ResyncSnapshot { snapshot_bytes, .. } = &mut msg
                                            && let Some(plain) = pack::unpack(snapshot_bytes)
                                        {
                                            *snapshot_bytes = plain;
                                        }
                                        if tx.send(msg).is_err() {
                                            break 'read;
                                        }
                                    }
                                    // A LAN room or a matchmaker: the wrong address.
                                    Ok(
                                        NetMessage::Server(ServerMsg::Error { message })
                                        | NetMessage::Directory(DirectoryMsg::Error { message }),
                                    ) => {
                                        let _ = tx.send(NetMsg::Error { message });
                                        break 'read;
                                    }
                                    Ok(_) => {}
                                    Err(_) => {
                                        let _ = tx.send(NetMsg::Error { message: reject::unreadable_host() });
                                        break 'read;
                                    }
                                }
                            }
                        }
                    }
                }
                thread_alive.store(false, Ordering::SeqCst);
                // The host waits for this before it lets go of the line.
                let _ = reader.shutdown(Shutdown::Both);
            })
            .context("spawn peer reader")?;
        Ok(Self {
            writer,
            rx,
            alive,
            greeted,
            stop,
            ping,
            reader: Some(handle),
        })
    }

    fn send(&mut self, msg: NetMsg) -> anyhow::Result<()> {
        // Too large a message is not sent, and says nothing about the line.
        let payload = to_payload(&NetMessage::Session(msg))?;
        let mut sock = self.writer.lock().unwrap_or_else(|err| err.into_inner());
        write_frame(&mut *sock, &payload).context("send to host").inspect_err(|_| self.alive.store(false, Ordering::SeqCst))
    }

    fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }
}

fn send_on(writer: &Mutex<TcpStream>, msg: NetMsg) -> anyhow::Result<()> {
    let payload = to_payload(&NetMessage::Session(msg))?;
    let mut sock = writer.lock().unwrap_or_else(|err| err.into_inner());
    write_frame(&mut *sock, &payload).context("send to host")
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.writer.lock().unwrap_or_else(|err| err.into_inner()).shutdown(Shutdown::Both);
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
    }
}

/// `0.0.0.0:p` → `127.0.0.1:p` (and `[::]` → `[::1]`) so a host can dial its own listener.
fn dialable(addr: SocketAddr) -> String {
    if addr.ip().is_unspecified() {
        let ip: std::net::IpAddr = if addr.is_ipv4() {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        };
        SocketAddr::new(ip, addr.port()).to_string()
    } else {
        addr.to_string()
    }
}

const DIAL_TIMEOUT: Duration = Duration::from_millis(250);
const RETRY_EVERY: Duration = Duration::from_millis(100);
const OLD_HOST_WELCOME: Duration = Duration::from_millis(400);
/// A host that has not answered the first hello by now never will.
const WELCOME_TIMEOUT: Duration = Duration::from_secs(20);
/// How often in a row a peer goes back to its match by itself without getting in step with it.
/// Whatever keeps throwing it out will do so again.
const MAX_RETURNS: u32 = 5;

/// One player's (or spectator's) connection to the session host.
///
/// Dropping a peer that hosts (see [`GamePeer::host`] and [`GamePeer::promote_to_host`]) also
/// stops its server.
pub struct GamePeer {
    cfg: PeerConfig,
    link: Option<Link>,
    host_addr: String,
    session_id: Option<u64>,
    player_id: Option<PlayerId>,
    token: Option<u64>,
    lobby: Option<SessionLobby>,
    /// Who may watch, as the host last said.
    spectator_policy: SpectatorPolicy,
    roster: Vec<(PlayerId, String)>,
    digests: Vec<(PlayerId, u64)>,
    history: Vec<TickBundle>,
    last_applied: Option<ResumePoint>,
    listener: Option<TcpListener>,
    advertise: Option<String>,
    failover: Option<Failover>,
    /// The host being dialed is not the one `history` came from.
    new_host: bool,
    closed: bool,
    queued: Vec<PeerEvent>,
    hosted: Option<GameServer>,
    /// When the hello went out that nobody has answered yet.
    greeted: Option<Instant>,
    /// The host's latest refusal, if nothing came after it.
    last_words: Option<String>,
    /// Returns to the match since this peer was last in step with it.
    returns: u32,
}

/// `msg` without the orders a session server of another build hangs up on
/// ([`SimCommand::for_older_server`]).
fn orders_for_older_server(msg: NetMsg) -> NetMsg {
    let known = |orders: Vec<SimCommand>| orders.into_iter().filter_map(SimCommand::for_older_server).collect();
    match msg {
        NetMsg::Commands { commands } => NetMsg::Commands { commands: known(commands) },
        NetMsg::AiCommands { player_id, commands } => NetMsg::AiCommands { player_id, commands: known(commands) },
        other => other,
    }
}

impl GamePeer {
    /// Dial `addr` and send [`NetMsg::Hello`].
    pub fn connect(addr: &str, cfg: PeerConfig) -> anyhow::Result<Self> {
        let (listener, advertise) = match &cfg.failover_listen {
            Some(bind) => {
                let listener = TcpListener::bind(bind)
                    .with_context(|| format!("reserve failover listener {bind}"))?;
                let local = listener.local_addr().context("failover listener address")?;
                let advertise = cfg
                    .failover_advertise
                    .clone()
                    .unwrap_or_else(|| local.to_string());
                (Some(listener), Some(advertise))
            }
            None => (None, None),
        };
        let mut peer = Self {
            token: cfg.reconnect_token,
            last_applied: cfg.resume,
            cfg,
            link: None,
            host_addr: addr.to_string(),
            session_id: None,
            player_id: None,
            lobby: None,
            spectator_policy: SpectatorPolicy::default(),
            roster: Vec::new(),
            digests: Vec::new(),
            history: Vec::new(),
            listener,
            advertise,
            failover: None,
            new_host: false,
            closed: false,
            queued: Vec::new(),
            hosted: None,
            greeted: None,
            last_words: None,
            returns: 0,
        };
        peer.link = Some(Link::open(addr, Duration::from_secs(5))?);
        peer.hello()?;
        Ok(peer)
    }

    /// Client-host fallback: start a [`GameServer`] on `bind` and join it as its first
    /// player (seat 1, lobby host, never a failover candidate).
    ///
    /// BUG-016: with `session.data_dir` set and an in-memory `elo`, the server rates from
    /// that directory's `elo.json` (loaded now, saved after every rated match), so a
    /// friend group's ratings outlive the game night.
    pub fn host(
        bind: &str,
        mut session: SessionConfig,
        elo: PrivateEloStore,
        cfg: PeerConfig,
    ) -> anyhow::Result<Self> {
        session.host_player = Some(1);
        let elo = match (&session.data_dir, elo.path()) {
            (Some(dir), None) => PrivateEloStore::load_in(dir)?,
            _ => elo,
        };
        let server = GameServer::bind(bind, session, elo)?;
        let addr = dialable(server.local_addr());
        let mut peer = Self::connect(&addr, cfg)?;
        peer.hosted = Some(server);
        Ok(peer)
    }

    /// Drain server frames and advance reconnect / failover. Never blocks for long.
    pub fn poll(&mut self) -> Vec<PeerEvent> {
        let mut events = std::mem::take(&mut self.queued);
        if let Some(link) = &self.link {
            link.ping.polled(Instant::now());
        }
        self.drain(&mut events);
        if self.greeted.is_some_and(|at| at.elapsed() >= WELCOME_TIMEOUT) && self.failover.is_none() {
            self.give_up(reject::NO_WELCOME.to_string(), &mut events);
        }
        let dead = self.link.as_ref().is_some_and(|link| !link.is_alive());
        if dead {
            self.drain(&mut events);
            self.link = None;
            let words = self.last_words.take();
            let kind = words.as_deref().map_or(RejectKind::Other, RejectKind::of);
            // The old host is there and does not want this game in the match. Going to the next
            // candidate, or back again, would tear the match apart or never end.
            let old_host = self.failover.as_ref().is_none_or(|fo| {
                matches!(fo.targets.get(fo.index), Some(Target::OldHost(_)))
            });
            let unwanted = matches!(
                kind,
                RejectKind::VersionMismatch | RejectKind::SetupMismatch | RejectKind::Superseded | RejectKind::ResyncFailed
            );
            if let Some(why) = words.clone().filter(|_| unwanted && old_host && !self.closed) {
                self.give_up(why, &mut events);
            } else if let Some(fo) = self.failover.as_mut() {
                // The candidate we were waiting on hung up: try the next one.
                fo.index += 1;
                fo.phase = FoPhase::Dialing;
                fo.started = Instant::now();
                fo.next_attempt = fo.started;
            } else if !self.closed {
                if self.in_match() && self.player_id.is_some() && self.returns >= MAX_RETURNS {
                    let why = words.unwrap_or_else(|| "the connection broke every time".to_string());
                    let why = format!("gave up after {MAX_RETURNS} returns to the match that did not last: {why}");
                    self.give_up(why, &mut events);
                } else if self.in_match() && self.player_id.is_some() {
                    let elected = self.start_failover();
                    events.push(PeerEvent::HostLost { elected });
                } else {
                    events.push(PeerEvent::Disconnected {
                        reason: words.unwrap_or_else(|| "host connection closed".to_string()),
                    });
                }
            }
        }
        self.drive_failover(&mut events);
        events
    }

    /// This match is over for us, and why.
    fn give_up(&mut self, reason: String, events: &mut Vec<PeerEvent>) {
        self.link = None;
        self.failover = None;
        self.greeted = None;
        self.closed = true;
        events.push(PeerEvent::Disconnected { reason });
    }

    /// Round trip to the current host in milliseconds. `None` while disconnected and until
    /// the first answer.
    pub fn ping_ms(&self) -> Option<u32> {
        self.link.as_ref().filter(|link| link.is_alive())?.ping.ms(Instant::now())
    }

    pub fn send(&mut self, msg: NetMsg) -> anyhow::Result<()> {
        let msg = if self.server_reads_every_order() { msg } else { orders_for_older_server(msg) };
        match self.link.as_mut() {
            Some(link) => link.send(msg),
            None => anyhow::bail!("not connected to a host"),
        }
    }

    /// Whether the server is of this build, or has not said yet of which it is.
    fn server_reads_every_order(&self) -> bool {
        self.lobby().is_none_or(|lobby| lobby.same_build(&poz2_version::wire_version()))
    }

    pub fn send_commands(&mut self, commands: Vec<SimCommand>) -> anyhow::Result<()> {
        self.send(NetMsg::Commands { commands })
    }

    /// A chat line for everybody.
    pub fn send_chat(&mut self, text: impl Into<String>) -> anyhow::Result<()> {
        self.send_chat_scoped(text, false)
    }

    /// A chat line for everybody, or with `team_only` for this player's team alone.
    pub fn send_chat_scoped(&mut self, text: impl Into<String>, team_only: bool) -> anyhow::Result<()> {
        self.send(NetMsg::Chat { text: text.into(), team_only })
    }

    /// Record the world hash after applying `tick`; sent to the host every
    /// `hash_interval` ticks.
    pub fn report_hash(&mut self, tick: u64, hash: u64) {
        self.last_applied = Some(ResumePoint {
            tick,
            state_hash: hash,
        });
        let interval = self
            .lobby
            .as_ref()
            .map_or(8, |lobby| lobby.hash_interval.max(1));
        if self.player_id.is_some() && tick > 0 && tick.is_multiple_of(interval) {
            let _ = self.send(NetMsg::StateHash { tick, hash });
        }
    }

    /// Ask for the match's world in place of this player's: a [`NetMsg::ResyncSnapshot`] follows,
    /// as after a desync the server found itself.
    pub fn request_resync(&mut self) -> anyhow::Result<()> {
        self.send(NetMsg::RequestResync)
    }

    /// Answer a [`NetMsg::SnapshotRequest`] with the world at `tick`.
    pub fn provide_snapshot(&mut self, tick: u64, state_hash: u64, snapshot_bytes: Vec<u8>) {
        let _ = self.send(NetMsg::SnapshotOffer {
            tick,
            state_hash,
            snapshot_bytes: Self::pack_snapshot(&snapshot_bytes),
        });
    }

    /// A world snapshot as it crosses the wire: about a quarter of its size.
    pub fn pack_snapshot(plain: &[u8]) -> Vec<u8> {
        pack::pack(plain)
    }

    /// Undo [`Self::pack_snapshot`]. `None` when `bytes` are not packed, or damaged.
    pub fn unpack_snapshot(bytes: &[u8]) -> Option<Vec<u8>> {
        pack::unpack(bytes)
    }

    /// After loading a [`NetMsg::ResyncSnapshot`] and its catch-up: the world is at `tick`
    /// with `state_hash`; `ok` says whether the snapshot's own hash checked out.
    pub fn ack_resync(&mut self, tick: u64, state_hash: u64, ok: bool) {
        self.last_applied = Some(ResumePoint { tick, state_hash });
        let _ = self.send(NetMsg::ResyncAck {
            tick,
            state_hash,
            ok,
        });
    }

    /// Become the failover host with this peer's world (answer to
    /// [`PeerEvent::PromoteRequired`]). Returns the address the new server listens on.
    pub fn promote_to_host(
        &mut self,
        tick: u64,
        state_hash: u64,
        snapshot_bytes: Vec<u8>,
    ) -> anyhow::Result<SocketAddr> {
        let awaiting = self
            .failover
            .as_ref()
            .is_some_and(|fo| fo.phase == FoPhase::AwaitPromotion);
        if !awaiting {
            anyhow::bail!("no promotion was requested");
        }
        let result = self.try_promote(tick, state_hash, snapshot_bytes);
        if result.is_err()
            && let Some(fo) = self.failover.as_mut()
        {
            fo.index += 1;
            fo.phase = FoPhase::Dialing;
            fo.started = Instant::now();
            fo.next_attempt = fo.started;
        }
        result
    }

    fn try_promote(
        &mut self,
        tick: u64,
        state_hash: u64,
        snapshot_bytes: Vec<u8>,
    ) -> anyhow::Result<SocketAddr> {
        let lobby = self.lobby.clone().context("no lobby to carry on")?;
        let listener = self
            .listener
            .take()
            .context("no failover listener reserved")?;
        let mut session = self.cfg.failover_template.clone();
        session.host_player = self.player_id;
        session.spectator_policy = self.spectator_policy;
        // Ticks this world never played are not part of the match that goes on here.
        self.history.retain(|bundle| bundle.tick <= tick);
        let elo = match &session.data_dir {
            Some(dir) => PrivateEloStore::load_in(dir)?,
            None => PrivateEloStore::in_memory(),
        };
        let seed = ServerSeed {
            lobby,
            seat_digests: self.digests.clone(),
            tick,
            state_hash,
            snapshot_bytes: Self::pack_snapshot(&snapshot_bytes),
            history: self.history.clone(),
        };
        let server = GameServer::from_listener(listener, session, elo, Some(seed))?;
        let addr = server.local_addr();
        let dial = dialable(addr);
        self.hosted = Some(server);
        self.advertise = None;
        self.last_applied = Some(ResumePoint { tick, state_hash });
        self.link = Some(Link::open(&dial, Duration::from_secs(2))?);
        self.host_addr = dial;
        self.failover = None;
        self.new_host = false;
        self.hello()?;
        self.queued.push(PeerEvent::Promoted { addr });
        Ok(addr)
    }

    /// Leave on purpose (no failover).
    pub fn close(&mut self) {
        self.closed = true;
        self.failover = None;
        self.link = None;
    }

    pub fn player_id(&self) -> Option<PlayerId> {
        self.player_id
    }

    pub fn session_id(&self) -> Option<u64> {
        self.session_id
    }

    pub fn reconnect_token(&self) -> Option<u64> {
        self.token
    }

    pub fn lobby(&self) -> Option<&SessionLobby> {
        self.lobby.as_ref()
    }

    /// Who may watch the session, as its host last said ([`NetMsg::SetSpectatorPolicy`]).
    pub fn spectator_policy(&self) -> SpectatorPolicy {
        self.spectator_policy
    }

    pub fn roster(&self) -> &[(PlayerId, String)] {
        &self.roster
    }

    pub fn host_addr(&self) -> &str {
        &self.host_addr
    }

    /// Address offered to the roster, while this peer can still be promoted.
    pub fn failover_addr(&self) -> Option<&str> {
        self.advertise.as_deref()
    }

    pub fn is_connected(&self) -> bool {
        self.link.as_ref().is_some_and(Link::is_alive)
    }

    pub fn is_failing_over(&self) -> bool {
        self.failover.is_some()
    }

    /// The server this peer runs (client-host fallback or after promotion).
    pub fn hosted(&self) -> Option<&GameServer> {
        self.hosted.as_ref()
    }

    /// Bundles received this match.
    pub fn history(&self) -> &[TickBundle] {
        &self.history
    }

    pub fn last_applied(&self) -> Option<ResumePoint> {
        self.last_applied
    }

    fn in_match(&self) -> bool {
        self.lobby
            .as_ref()
            .is_some_and(|lobby| lobby.phase == SessionPhase::InMatch)
    }

    fn hello(&mut self) -> anyhow::Result<()> {
        let last_tick = self.history.last().map_or(0, |bundle| bundle.tick);
        let msg = NetMsg::Hello {
            name: self.cfg.name.clone(),
            reconnect_token: self.token,
            failover_addr: if self.listener.is_some() {
                self.advertise.clone()
            } else {
                None
            },
            // Before the first Welcome this is the caller's own resume point.
            resume: if self.in_match() || self.lobby.is_none() {
                // The game reports a hash only every few ticks, so its world may be past the
                // resume point. The old host sealed those ticks and knows them; a new host may
                // never have seen them, and would leave this world on a line of its own.
                self.last_applied.filter(|point| !self.new_host || last_tick <= point.tick)
            } else {
                None
            },
            spectator: self.cfg.spectator,
            client_version: self.cfg.client_version.clone(),
            stats_hash: self.cfg.stats_hash.clone(),
            pubkey_hex: self.cfg.pubkey_hex.clone(),
            room_id: self.session_id.map(crate::room_id_of).or_else(|| self.cfg.room_id.clone()),
        };
        self.send(msg)?;
        self.greeted = Some(Instant::now());
        self.last_words = None;
        if let Some(link) = &self.link {
            link.greeted.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    fn drain(&mut self, events: &mut Vec<PeerEvent>) {
        while let Some(msg) = self.link.as_ref().and_then(|link| link.rx.try_recv().ok()) {
            if self.is_foreign_welcome(&msg) {
                // Some other session answered on that address: not our host.
                self.link = None;
                if let Some(fo) = self.failover.as_mut() {
                    fo.index += 1;
                    fo.phase = FoPhase::Dialing;
                    fo.started = Instant::now();
                    fo.next_attempt = fo.started;
                }
                break;
            }
            self.observe(&msg);
            events.push(PeerEvent::Net(msg));
        }
    }

    fn is_foreign_welcome(&self, msg: &NetMsg) -> bool {
        match (msg, self.session_id) {
            (NetMsg::Welcome { session_id, .. }, Some(ours)) => {
                self.failover.is_some() && *session_id != ours
            }
            _ => false,
        }
    }

    fn observe(&mut self, msg: &NetMsg) {
        match msg {
            NetMsg::Error { message } => self.last_words = Some(message.clone()),
            NetMsg::Pong { .. } => {}
            _ => self.last_words = None,
        }
        if self.greeted.is_some() && !matches!(msg, NetMsg::Pong { .. }) {
            self.greeted = None;
        }
        match msg {
            NetMsg::Welcome {
                session_id,
                player_id,
                reconnect_token,
                lobby,
            } => {
                self.session_id = Some(*session_id);
                self.player_id = *player_id;
                if player_id.is_some() {
                    self.token = Some(*reconnect_token);
                }
                self.lobby = Some(lobby.clone());
                // Any other policy follows.
                self.spectator_policy = SpectatorPolicy::default();
                if self.failover.take().is_some() {
                    self.returns += 1;
                }
                self.new_host = false;
            }
            NetMsg::Lobby(lobby) => self.lobby = Some(lobby.clone()),
            NetMsg::SetSpectatorPolicy(policy) => self.spectator_policy = *policy,
            NetMsg::MatchStart { lobby } => {
                self.lobby = Some(lobby.clone());
                self.history.clear();
                self.last_applied = None;
            }
            NetMsg::Rematch { lobby, .. } => self.lobby = Some(lobby.clone()),
            NetMsg::FailoverRoster {
                peers,
                seat_digests,
                ..
            } => {
                self.roster.clone_from(peers);
                self.digests.clone_from(seat_digests);
            }
            NetMsg::Tick(bundle) => self.remember(bundle),
            NetMsg::ResyncSnapshot { tick, catch_up, .. } => {
                // What the host sends from here on is the match. A tick remembered beyond it may
                // be one that only the last host sealed.
                self.history.retain(|bundle| bundle.tick <= *tick);
                for bundle in catch_up {
                    self.remember(bundle);
                }
            }
            NetMsg::SeatStatus {
                player_id,
                status,
                ai_takeover,
            } => {
                if Some(*player_id) == self.player_id && *status == SeatStatus::Connected {
                    self.returns = 0;
                }
                if let Some(seat) = self
                    .lobby
                    .as_mut()
                    .and_then(|lobby| lobby.seats.iter_mut().find(|s| s.player_id == *player_id))
                {
                    seat.status = *status;
                    seat.ai_takeover = *ai_takeover;
                }
            }
            NetMsg::TacticalPause { paused, .. } => {
                if let Some(lobby) = self.lobby.as_mut() {
                    lobby.paused = *paused;
                }
            }
            NetMsg::MatchFinished { .. } => {
                if let Some(lobby) = self.lobby.as_mut() {
                    lobby.phase = SessionPhase::Finished;
                }
            }
            _ => {}
        }
    }

    fn remember(&mut self, bundle: &TickBundle) {
        if self
            .history
            .last()
            .is_none_or(|last| bundle.tick > last.tick)
        {
            self.history.push(bundle.clone());
        }
    }

    fn start_failover(&mut self) -> Option<PlayerId> {
        let mut targets = vec![Target::OldHost(self.host_addr.clone())];
        for (pid, addr) in &self.roster {
            if Some(*pid) == self.player_id {
                if self.listener.is_some() {
                    targets.push(Target::Me);
                }
            } else {
                targets.push(Target::Peer(*pid, addr.clone()));
            }
        }
        let now = Instant::now();
        self.failover = Some(Failover {
            targets,
            index: 0,
            started: now,
            next_attempt: now,
            phase: FoPhase::Dialing,
        });
        self.roster.first().map(|(pid, _)| *pid)
    }

    fn drive_failover(&mut self, events: &mut Vec<PeerEvent>) {
        loop {
            let now = Instant::now();
            let target_timeout = self.cfg.target_timeout;
            let Some(fo) = self.failover.as_mut() else {
                return;
            };
            match fo.phase {
                FoPhase::AwaitPromotion => return,
                FoPhase::AwaitWelcome(since, budget) => {
                    if now.duration_since(since) < budget {
                        return;
                    }
                    // Connected but nobody answered (a candidate that never promoted).
                    fo.index += 1;
                    fo.phase = FoPhase::Dialing;
                    fo.started = now;
                    fo.next_attempt = now;
                    self.link = None;
                    continue;
                }
                FoPhase::Dialing => {}
            }
            let Some(target) = fo.targets.get(fo.index).cloned() else {
                self.failover = None;
                events.push(PeerEvent::Disconnected {
                    reason: "no failover host answered".to_string(),
                });
                return;
            };
            self.new_host = !matches!(target, Target::OldHost(_));
            let (addr, budget, welcome_budget) = match target {
                Target::Me => {
                    fo.phase = FoPhase::AwaitPromotion;
                    let tick = self.last_applied.map_or(0, |point| point.tick);
                    events.push(PeerEvent::PromoteRequired { tick });
                    return;
                }
                // One quick try: a live old host welcomes at once, and anything slower (a
                // half-dead host, or a stranger that reused its port) must not delay the
                // elected candidate past everyone else's patience.
                Target::OldHost(addr) => {
                    (addr, Duration::ZERO, OLD_HOST_WELCOME.min(target_timeout))
                }
                Target::Peer(_, addr) => (addr, target_timeout, target_timeout),
            };
            if now < fo.next_attempt {
                return;
            }
            match Link::open(&addr, DIAL_TIMEOUT) {
                Ok(link) => {
                    fo.phase = FoPhase::AwaitWelcome(now, welcome_budget);
                    self.link = Some(link);
                    self.host_addr.clone_from(&addr);
                    if self.hello().is_err() {
                        self.link = None;
                        if let Some(fo) = self.failover.as_mut() {
                            fo.index += 1;
                            fo.phase = FoPhase::Dialing;
                            fo.started = now;
                            fo.next_attempt = now;
                        }
                        continue;
                    }
                    events.push(PeerEvent::Reconnected { addr });
                    return;
                }
                Err(_) => {
                    if now.duration_since(fo.started) >= budget {
                        fo.index += 1;
                        fo.started = now;
                        fo.next_attempt = now;
                        continue;
                    }
                    fo.next_attempt = now + RETRY_EVERY;
                    return;
                }
            }
        }
    }
}

/// The packing of a snapshot: a header and one LZ77 block in the LZ4 block layout. It takes a
/// few hundredths of a second for the largest map, on the game's own thread. What it unpacks
/// is checked by the snapshot's own checksum, not here.
mod pack {
    const MAGIC: &[u8; 8] = b"P2SNPLZ1";
    const HEADER: usize = MAGIC.len() + 8;
    const MIN_MATCH: usize = 4;
    /// Matches may not reach into the last bytes, so that the search can read whole words.
    const TAIL: usize = 12;
    const WINDOW: usize = u16::MAX as usize;
    const HASH_BITS: u32 = 16;
    /// The largest world a header may claim.
    const MAX_PLAIN: u64 = 256 * 1024 * 1024;

    fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    /// The rest of a length whose first 15 are in the token.
    fn push_len(out: &mut Vec<u8>, len: usize) {
        if len >= 15 {
            let rest = len - 15;
            out.resize(out.len() + rest / 255, 255);
            out.push((rest % 255) as u8);
        }
    }

    /// `literals`, then a match of `len` bytes from `back` bytes ago (none at the end).
    fn push_run(out: &mut Vec<u8>, literals: &[u8], matched: Option<(usize, usize)>) {
        let extra = matched.map_or(0, |(_, len)| len - MIN_MATCH);
        out.push(((literals.len().min(15) << 4) | extra.min(15)) as u8);
        push_len(out, literals.len());
        out.extend_from_slice(literals);
        if let Some((back, _)) = matched {
            out.extend_from_slice(&(back as u16).to_le_bytes());
            push_len(out, extra);
        }
    }

    pub fn pack(plain: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + plain.len() / 3);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(plain.len() as u64).to_le_bytes());
        // Where each hashed word was last seen, plus one.
        let mut seen = vec![0u32; 1 << HASH_BITS];
        let end = plain.len().saturating_sub(TAIL);
        let (mut at, mut from, mut misses) = (0, 0, 0usize);
        while at < end {
            let here = word(plain, at);
            let slot = (here.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize;
            let before = seen[slot] as usize;
            seen[slot] = at as u32 + 1;
            if before == 0 || at + 1 - before > WINDOW || word(plain, before - 1) != here {
                // Bytes that never repeat are walked over faster and faster.
                misses += 1;
                at += 1 + (misses >> 6);
                continue;
            }
            let start = before - 1;
            let len = MIN_MATCH
                + plain[..end]
                    .iter()
                    .skip(at + MIN_MATCH)
                    .zip(&plain[start + MIN_MATCH..])
                    .take_while(|(a, b)| a == b)
                    .count();
            push_run(&mut out, &plain[from..at], Some((at - start, len)));
            at += len;
            (from, misses) = (at, 0);
        }
        push_run(&mut out, &plain[from..], None);
        out
    }

    fn read_len(bytes: &mut std::slice::Iter<'_, u8>, first: u8) -> Option<usize> {
        let mut len = usize::from(first);
        if first == 15 {
            loop {
                let more = *bytes.next()?;
                len += usize::from(more);
                if more != 255 {
                    break;
                }
            }
        }
        Some(len)
    }

    pub fn unpack(bytes: &[u8]) -> Option<Vec<u8>> {
        let body = bytes.strip_prefix(MAGIC)?;
        let (size, body) = body.split_first_chunk::<8>()?;
        let size = u64::from_le_bytes(*size);
        // No byte of a block stands for more than 255, whatever the header says.
        if size > MAX_PLAIN || size > body.len() as u64 * 255 {
            return None;
        }
        let size = size as usize;
        let mut out = Vec::with_capacity(size);
        let mut bytes = body.iter();
        while let Some(&token) = bytes.next() {
            let literals = read_len(&mut bytes, token >> 4)?;
            let rest = bytes.as_slice();
            out.extend_from_slice(rest.get(..literals)?);
            bytes = rest[literals..].iter();
            if bytes.as_slice().is_empty() {
                break;
            }
            let back = usize::from(u16::from_le_bytes([*bytes.next()?, *bytes.next()?]));
            let len = read_len(&mut bytes, token & 15)? + MIN_MATCH;
            let start = out.len().checked_sub(back).filter(|_| back > 0)?;
            if out.len() + len > size {
                return None;
            }
            // A match may run into the bytes it is writing.
            let mut left = len;
            while left > 0 {
                let part = left.min(out.len() - start);
                out.extend_from_within(start..start + part);
                left -= part;
            }
        }
        (out.len() == size).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_unpack_to_what_was_packed_and_damage_is_refused() {
        let noise = |n: u32| (0..n).map(|i| (i.wrapping_mul(0x9E37_79B1) >> 13) as u8).collect::<Vec<u8>>();
        let rows = noise(700).repeat(300);
        let mixed = [noise(5_000), vec![0; 100_000], rows.clone(), noise(33)].concat();
        for plain in [Vec::new(), vec![7], noise(12), noise(13), vec![0; 300], noise(200_000), rows, mixed.clone()] {
            let packed = GamePeer::pack_snapshot(&plain);
            assert_eq!(GamePeer::unpack_snapshot(&packed).as_ref(), Some(&plain), "{} bytes", plain.len());
        }
        // A repeat that ends anywhere near the end.
        for len in 0..200 {
            for period in [1, 3, 5, 17] {
                let odd = |i: usize| if i < len / 2 { 0 } else { (i / 40) as u8 };
                let plain: Vec<u8> = (0..len).map(|i| (i % period) as u8 ^ odd(i)).collect();
                assert_eq!(GamePeer::unpack_snapshot(&GamePeer::pack_snapshot(&plain)), Some(plain));
            }
        }
        let packed = GamePeer::pack_snapshot(&mixed);
        assert!(packed.len() < mixed.len() / 10, "{} of {}", packed.len(), mixed.len());
        assert_eq!(GamePeer::unpack_snapshot(&mixed), None, "plain bytes are left alone");
        assert_eq!(GamePeer::unpack_snapshot(&packed[..packed.len() - 40]), None);
        for at in 0..packed.len() {
            let mut bad = packed.clone();
            bad[at] ^= 0x5A;
            let _ = GamePeer::unpack_snapshot(&bad); // whatever it says, it returns
        }
    }

    /// A server of before v0.99.2 hangs up on an order it cannot read: what is new since stays home
    /// or goes as what it knew, and everything else goes as it is.
    #[test]
    fn a_server_of_another_build_is_sent_no_order_it_cannot_read() {
        use poz2_sim::{AiStance, AttackStance, StanceUnitClass, TacticalPingKind};
        let stance = |class| SimCommand::SetClassAttackStance { class, stance: Some(AttackStance::StandGround) };
        let ping = |kind| SimCommand::TacticalPing { kind, x: 3.0, z: 4.0 };
        let given = vec![
            stance(StanceUnitClass::CloseInfantry),
            stance(StanceUnitClass::Infantry),
            SimCommand::SetAiStance { player: 1, stance: AiStance::Defensive },
            ping(TacticalPingKind::Capture),
            ping(TacticalPingKind::Attack),
            SimCommand::Retreat { squad_id: 7 },
        ];
        let known = vec![
            stance(StanceUnitClass::Infantry),
            ping(TacticalPingKind::Default),
            ping(TacticalPingKind::Attack),
            SimCommand::Retreat { squad_id: 7 },
        ];
        let sent = orders_for_older_server(NetMsg::Commands { commands: given.clone() });
        assert_eq!(sent, NetMsg::Commands { commands: known.clone() });
        let sent = orders_for_older_server(NetMsg::AiCommands { player_id: 2, commands: given });
        assert_eq!(sent, NetMsg::AiCommands { player_id: 2, commands: known });
        let chat = NetMsg::Chat { text: "gl".into(), team_only: false };
        assert_eq!(orders_for_older_server(chat.clone()), chat);
    }

    /// BUG-016: `GamePeer::host` with a data directory rates from its `elo.json`.
    #[test]
    fn self_host_loads_its_elo_from_the_data_dir() {
        let dir = std::env::temp_dir().join(format!("poz2-net-peer-elo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        PrivateEloStore::load_in(&dir).unwrap().set_rating("JD", 1234.0).unwrap();
        let session = SessionConfig {
            tick_hz: 0,
            data_dir: Some(dir.clone()),
            ..SessionConfig::default()
        };
        let cfg = PeerConfig {
            name: "JD".to_string(),
            ..PeerConfig::default()
        };
        let mut peer = GamePeer::host("127.0.0.1:0", session, PrivateEloStore::in_memory(), cfg).unwrap();
        let elo = peer.hosted().expect("hosting").elo();
        assert_eq!(elo.path(), Some(dir.join("elo.json").as_path()));
        assert_eq!(elo.rating("JD"), Some(1234.0));
        peer.close();
        drop(peer);
        // Without a data directory the self-host stays in memory, as before.
        let cfg = PeerConfig::default();
        let session = SessionConfig { tick_hz: 0, ..SessionConfig::default() };
        let peer = GamePeer::host("127.0.0.1:0", session, PrivateEloStore::in_memory(), cfg).unwrap();
        assert!(peer.hosted().unwrap().elo().path().is_none());
        drop(peer);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
