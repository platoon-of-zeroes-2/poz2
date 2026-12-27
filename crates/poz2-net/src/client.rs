//! Non-blocking match client.
//!
//! [`NetClient::connect`] performs the TCP handshake and the lobby `Hello` on the caller, then a
//! background thread reads frames into a channel. [`NetClient::poll_messages`] never blocks.

use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use poz2_sim::SimCommand;

use crate::directory::DirectoryMsg;
use crate::ping::PingMeter;
use crate::protocol::{
    ClientMsg, FrameBuf, ModSet, NetMessage, ServerMsg, TickBundle, from_payload, pump, to_payload, write_frame,
};
use crate::session_proto::NetMsg;
use crate::reject::{NO_ANSWER, NO_WELCOME, RejectKind};
use crate::stats_check::stats_conflict;

/// A host that has not answered the hello by now never will. A P2P tunnel may have to dial the
/// other machine again first, which it gives up on sooner ([`crate::p2p`]).
const WELCOME_TIMEOUT: Duration = Duration::from_secs(20);

/// What the reader thread and the game know about the line.
#[derive(Debug, Default)]
struct Line {
    connected: AtomicBool,
    /// The host has let this client in.
    joined: AtomicBool,
    /// The host's latest refusal, if nothing but its answers to pings came after it.
    last_words: Mutex<Option<String>>,
}

impl Line {
    fn last_words(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.last_words.lock().unwrap_or_else(|err| err.into_inner())
    }
}

/// Connection to a [`crate::NetHost`].
///
/// The client never waits in silence. Whoever is not let in finds a [`ServerMsg::Error`] in
/// [`Self::poll_messages`], in the host's words or, when the line just closed or nobody answered,
/// in the client's own; [`Self::is_connected`] then turns false. It does not come back by itself.
///
/// Dropping the client shuts the socket down and joins the reader thread.
#[must_use]
pub struct NetClient {
    stop: Arc<AtomicBool>,
    line: Arc<Line>,
    writer: Arc<Mutex<TcpStream>>,
    incoming: Mutex<Receiver<ServerMsg>>,
    ping: Arc<PingMeter>,
    io_thread: Option<JoinHandle<()>>,
}

impl NetClient {
    /// Connect to `addr`, then send [`ClientMsg::Hello`].
    ///
    /// Pass `rejoin_token` from an earlier [`ServerMsg::Welcome`](crate::ServerMsg::Welcome) or
    /// [`ServerMsg::RejoinCatchup`](crate::ServerMsg::RejoinCatchup) to reclaim that human seat.
    /// `preferred_slot` is not set by this constructor; the host assigns the first open seat.
    pub fn connect(
        addr: &str,
        player_name: &str,
        rejoin_token: Option<String>,
    ) -> anyhow::Result<Self> {
        Self::connect_as(addr, player_name, rejoin_token, poz2_version::wire_version())
    }

    /// [`Self::connect`] announcing `client_version` as this client's build.
    pub fn connect_as(
        addr: &str,
        player_name: &str,
        rejoin_token: Option<String>,
        client_version: String,
    ) -> anyhow::Result<Self> {
        Self::open(addr, player_name, rejoin_token, client_version, ModSet::default(), String::new())
    }

    /// [`Self::connect`] for a player whose game runs `mods`. A host that plays with another
    /// set refuses the join, with the reason in a [`ServerMsg::Error`].
    pub fn connect_with_mods(
        addr: &str,
        player_name: &str,
        rejoin_token: Option<String>,
        mods: ModSet,
    ) -> anyhow::Result<Self> {
        Self::connect_with_setup(addr, player_name, rejoin_token, mods, String::new())
    }

    /// [`Self::connect_with_mods`] for a player whose game loaded the stats `stats_hash`
    /// stands for ([`MatchLobbyConfig::stats_hash`](crate::MatchLobbyConfig::stats_hash)). A
    /// host with other stats refuses the join too.
    pub fn connect_with_setup(
        addr: &str,
        player_name: &str,
        rejoin_token: Option<String>,
        mods: ModSet,
        stats_hash: String,
    ) -> anyhow::Result<Self> {
        Self::open(addr, player_name, rejoin_token, poz2_version::wire_version(), mods, stats_hash)
    }

    fn open(
        addr: &str,
        player_name: &str,
        rejoin_token: Option<String>,
        client_version: String,
        mods: ModSet,
        stats_hash: String,
    ) -> anyhow::Result<Self> {
        let stream = dial(addr)?;
        stream.set_nodelay(true).context("tcp nodelay")?;
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .context("write timeout")?;
        let reader = stream.try_clone().context("clone client socket")?;
        reader
            .set_read_timeout(Some(Duration::from_millis(100)))
            .context("read timeout")?;
        let hello = ClientMsg::Hello {
            player_name: player_name.to_string(),
            rejoin_token,
            preferred_slot: None,
            client_version,
            active_mods: mods.active_mods.clone(),
            mod_set_hash: mods.mod_set_hash.clone(),
            stats_hash: stats_hash.clone(),
        };
        // The reader thread pings, and the hello has to come first.
        write_frame(&stream, &to_payload(&NetMessage::Client(hello))?).context("failed to send")?;
        let writer = Arc::new(Mutex::new(stream));
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let line = Arc::new(Line { connected: AtomicBool::new(true), ..Line::default() });
        let ping = Arc::new(PingMeter::default());
        let reading = Reader {
            stop: Arc::clone(&stop),
            line: Arc::clone(&line),
            writer: Arc::clone(&writer),
            ping: Arc::clone(&ping),
            setup: (mods, stats_hash),
            tx,
        };
        let io_thread = thread::Builder::new()
            .name("poz2-net-read".to_string())
            .spawn(move || reading.run(reader))
            .context("spawn client reader")?;
        Ok(Self {
            stop,
            line,
            writer,
            incoming: Mutex::new(rx),
            ping,
            io_thread: Some(io_thread),
        })
    }

    /// Non-blocking drain of every [`ServerMsg`] received since the last call.
    ///
    /// Ticks come strictly in order and each one once: those that overtook the
    /// [`ServerMsg::RejoinCatchup`] follow it, and those its history already holds are dropped.
    #[must_use]
    pub fn poll_messages(&self) -> Vec<ServerMsg> {
        self.ping.polled(Instant::now());
        let rx = self.incoming.lock().unwrap_or_else(|err| err.into_inner());
        let mut out = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            out.push(msg);
        }
        out
    }

    pub fn send(&self, msg: ClientMsg) -> anyhow::Result<()> {
        if !self.is_connected() {
            anyhow::bail!("not connected");
        }
        send_on(&self.writer, msg).inspect_err(|_| self.line.connected.store(false, Ordering::SeqCst))
    }

    /// Send this player's orders. `seat` is the lobby seat the host assigned in
    /// [`ServerMsg::Welcome`](crate::ServerMsg::Welcome), not the 0-based sim player.
    pub fn send_commands(&self, seat: u8, cmds: Vec<SimCommand>) -> anyhow::Result<()> {
        self.send(ClientMsg::SubmitCommands {
            player_id: seat,
            commands: cmds,
        })
    }

    /// Round trip to the host in milliseconds (`None` until the first answer).
    pub fn ping_ms(&self) -> Option<u32> {
        self.ping.ms(Instant::now())
    }

    pub fn is_connected(&self) -> bool {
        self.line.connected.load(Ordering::SeqCst)
    }

    /// Whether the host has let this client in ([`ServerMsg::Welcome`] or
    /// [`ServerMsg::RejoinCatchup`]). An open connection alone says nothing: a P2P tunnel takes
    /// one before it has reached the host.
    pub fn has_joined(&self) -> bool {
        self.line.joined.load(Ordering::SeqCst)
    }

    /// Why the host closed the connection, and what kind of reason that is
    /// ([`RejectKind::is_final`]: joining again would end the same way). `None` while connected,
    /// and when the line just broke.
    pub fn close_reason(&self) -> Option<(RejectKind, String)> {
        if self.is_connected() {
            return None;
        }
        let message = self.line.last_words().clone()?;
        Some((RejectKind::of(&message), message))
    }
}

impl Drop for NetClient {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.line.connected.store(false, Ordering::SeqCst);
        {
            let sock = self.writer.lock().unwrap_or_else(|err| err.into_inner());
            let _ = sock.shutdown(Shutdown::Both);
        }
        if let Some(handle) = self.io_thread.take() {
            let _ = handle.join();
        }
    }
}

fn dial(addr: &str) -> anyhow::Result<TcpStream> {
    let mut last_err = None;
    let mut saw_addr = false;
    for sockaddr in addr
        .to_socket_addrs()
        .with_context(|| format!("resolve {addr}"))?
    {
        saw_addr = true;
        match TcpStream::connect_timeout(&sockaddr, Duration::from_secs(5)) {
            Ok(stream) => return Ok(stream),
            Err(err) => last_err = Some(err),
        }
    }
    match last_err {
        Some(err) => Err(err).context(format!("connect {addr}")),
        None if !saw_addr => anyhow::bail!("no address resolved for {addr}"),
        None => anyhow::bail!("connect {addr} failed"),
    }
}

/// Puts the tick stream in order around a (re)join. The host writes the catch-up and the live
/// ticks from different threads, so a tick can overtake the catch-up it continues.
#[derive(Debug, Default)]
struct TickGate {
    /// A match start or catch-up has come in, so ticks may pass.
    open: bool,
    /// The last tick handed on.
    last: Option<u64>,
    held: Vec<TickBundle>,
}

impl TickGate {
    fn pass(&mut self, msg: ServerMsg, out: &mut Vec<ServerMsg>) {
        match msg {
            ServerMsg::TickAdvance(bundle) if !self.open => self.held.push(bundle),
            ServerMsg::TickAdvance(bundle) => {
                if self.last.is_none_or(|last| bundle.tick > last) {
                    self.last = Some(bundle.tick);
                    out.push(ServerMsg::TickAdvance(bundle));
                }
            }
            msg => {
                let last = match &msg {
                    ServerMsg::MatchStarted { .. } => Some(None),
                    ServerMsg::RejoinCatchup { history, .. } => Some(history.last().map(|b| b.tick)),
                    _ => None,
                };
                out.push(msg);
                if let Some(last) = last {
                    self.open = true;
                    self.last = last;
                    for bundle in std::mem::take(&mut self.held) {
                        self.pass(ServerMsg::TickAdvance(bundle), out);
                    }
                }
            }
        }
    }
}

/// Why this client, with its mods and its stats hash, must leave the match it was just let
/// into: a host that does not compare them seats everyone, whatever they run.
fn welcome_conflict((mods, stats_hash): &(ModSet, String), msg: &ServerMsg) -> Option<String> {
    match msg {
        ServerMsg::Welcome { lobby, .. } | ServerMsg::RejoinCatchup { lobby, .. } => {
            mods.conflict_with_host(&lobby.mod_set()).or_else(|| stats_conflict(&lobby.stats_hash, stats_hash))
        }
        _ => None,
    }
}

fn send_on(writer: &Mutex<TcpStream>, msg: ClientMsg) -> anyhow::Result<()> {
    let payload = to_payload(&NetMessage::Client(msg))?;
    let mut sock = writer.lock().unwrap_or_else(|err| err.into_inner());
    write_frame(&mut *sock, &payload).context("failed to send")
}

/// The background half of a [`NetClient`].
struct Reader {
    stop: Arc<AtomicBool>,
    line: Arc<Line>,
    writer: Arc<Mutex<TcpStream>>,
    ping: Arc<PingMeter>,
    /// This client's mods and stats hash.
    setup: (ModSet, String),
    tx: mpsc::Sender<ServerMsg>,
}

impl Reader {
    fn run(self, mut stream: TcpStream) {
        let opened = Instant::now();
        let mut dec = FrameBuf::new();
        let mut gate = TickGate::default();
        'read: while !self.stop.load(Ordering::SeqCst) {
            if let Some(seq) = self.ping.due(Instant::now()) {
                // A line that is really gone ends the read below.
                let _ = send_on(&self.writer, ClientMsg::Ping { seq });
            }
            let answered = self.line.joined.load(Ordering::SeqCst) || self.line.last_words().is_some();
            if !answered && opened.elapsed() >= WELCOME_TIMEOUT {
                self.refused(NO_WELCOME.to_string());
                break;
            }
            let Ok(Some(frames)) = pump(&mut stream, &mut dec) else {
                break;
            };
            for frame in frames {
                if !self.take(&frame, &mut gate) {
                    break 'read;
                }
            }
        }
        let silent = !self.line.joined.load(Ordering::SeqCst) && self.line.last_words().is_none();
        if silent && !self.stop.load(Ordering::SeqCst) {
            self.refused(NO_ANSWER.to_string());
        }
        self.line.connected.store(false, Ordering::SeqCst);
        // The host waits for this before it lets go of the line.
        let _ = stream.shutdown(Shutdown::Both);
    }

    /// Hand one frame on. `false` ends the connection.
    fn take(&self, frame: &[u8], gate: &mut TickGate) -> bool {
        let msg = match from_payload(frame) {
            Ok(NetMessage::Server(ServerMsg::Pong { seq })) if self.ping.pong(seq, Instant::now()) => return true,
            Ok(NetMessage::Server(msg)) => msg,
            // Another kind of server answers in its own tongue. This is the wrong address.
            Ok(NetMessage::Session(NetMsg::Error { message }) | NetMessage::Directory(DirectoryMsg::Error { message })) => {
                self.refused(message);
                return false;
            }
            Ok(NetMessage::Client(_) | NetMessage::Session(_) | NetMessage::Directory(_)) => return true,
            Err(_) => {
                self.refused(crate::reject::unreadable_host());
                return false;
            }
        };
        if let Some(message) = welcome_conflict(&self.setup, &msg) {
            self.refused(message);
            return false;
        }
        match &msg {
            ServerMsg::Welcome { .. } | ServerMsg::RejoinCatchup { .. } => {
                self.line.joined.store(true, Ordering::SeqCst);
                *self.line.last_words() = None;
            }
            ServerMsg::Error { message } => *self.line.last_words() = Some(message.clone()),
            _ => *self.line.last_words() = None,
        }
        let mut ordered = Vec::new();
        gate.pass(msg, &mut ordered);
        ordered.into_iter().all(|msg| self.tx.send(msg).is_ok())
    }

    /// Tell the game what ends this connection.
    fn refused(&self, message: String) {
        *self.line.last_words() = Some(message.clone());
        let _ = self.tx.send(ServerMsg::Error { message });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::MatchLobbyConfig;

    fn tick(tick: u64) -> ServerMsg {
        ServerMsg::TickAdvance(TickBundle { tick, player_commands: Vec::new(), host_state_hash: None })
    }

    fn lobby() -> MatchLobbyConfig {
        MatchLobbyConfig {
            match_id: 1,
            map_path: String::new(),
            seed: 1,
            slots: Vec::new(),
            started: true,
            rules: poz2_sim::MatchRules::default(),
            host_release: None, active_mods: Vec::new(), mod_set_hash: String::new(), stats_hash: String::new(),
            start_picks: Vec::new(), map_sides_randomized: false, swap_map_sides: false, launch_countdown_ms: None,
        }
    }

    fn passed(gate: &mut TickGate, msgs: Vec<ServerMsg>) -> Vec<String> {
        let mut out = Vec::new();
        for msg in msgs {
            gate.pass(msg, &mut out);
        }
        out.iter()
            .map(|msg| match msg {
                ServerMsg::TickAdvance(bundle) => bundle.tick.to_string(),
                ServerMsg::RejoinCatchup { .. } => "catchup".to_string(),
                ServerMsg::MatchStarted { .. } => "start".to_string(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    /// Ticks 4 and 5 overtake the catch-up, whose history runs to 4.
    #[test]
    fn ticks_that_overtake_the_catchup_follow_it_once_and_in_order() {
        let history = (0..=4)
            .map(|tick| TickBundle { tick, player_commands: Vec::new(), host_state_hash: None })
            .collect();
        let catchup = ServerMsg::RejoinCatchup {
            assigned_player_id: 2,
            rejoin_token: String::new(),
            lobby: lobby(),
            current_tick: 4,
            expected_state_hash: None,
            history,
        };
        let mut gate = TickGate::default();
        let got = passed(&mut gate, vec![tick(4), tick(5), catchup, tick(5), tick(6)]);
        assert_eq!(got, ["catchup", "5", "6"]);
    }

    #[test]
    fn every_match_start_opens_a_fresh_tick_stream_from_zero() {
        let mut gate = TickGate::default();
        let start = || ServerMsg::MatchStarted { lobby: lobby() };
        let got = passed(&mut gate, vec![start(), tick(0), tick(1), tick(1), start(), tick(0)]);
        assert_eq!(got, ["start", "0", "1", "start", "0"]);
    }
}
