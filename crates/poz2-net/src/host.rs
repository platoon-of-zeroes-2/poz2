//! Authoritative match host.
//!
//! The accept loop and one read thread per connection block on sockets. The game thread only
//! calls the methods on [`NetHost`], which take a mutex, enqueue work, and return.
//!
//! Frames go to each connection's [`Outbox`], whose own thread does the writing, so a stalled
//! client never holds up a tick. They are queued while `inner` is locked: every client gets
//! them in the order the state changed.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use poz2_sim::SimCommand;

use crate::chat::{CHAT_TOO_FAST, ChatLimiter, clean_chat};
use crate::outbox::{CLOSE_GRACE, Outbox};
use crate::protocol::{
    ClientMsg, FIRST_FRAME_TIMEOUT, FrameBuf, LobbySlot, MAX_FRAME_BYTES, MAX_PLAYER_TICK_BYTES,
    MAX_STRANGER_FRAME_BYTES, MatchLobbyConfig, ModSet, NetMessage, ServerMsg, SlotController, TickBundle, from_payload,
    json_len, pump, to_payload, wire_size,
};
use crate::stats_check::{clean_hash, stats_conflict};

/// Most connections at once.
const MAX_CONNS: usize = 64;
/// Largest history put into one [`ServerMsg::RejoinCatchup`]; later ticks follow it as
/// ordinary [`ServerMsg::TickAdvance`] frames, so a long match never outgrows a frame.
const CATCH_UP_FRAME_BYTES: usize = 8 * 1024 * 1024;
/// Mid-match, a client that pings and then sends nothing for this long counts as dropped.
const SILENCE: Duration = Duration::from_secs(20);
/// How long a closing host lets its last words reach the clients.
const DROP_GRACE: Duration = Duration::from_millis(250);

/// Something the game loop may want to show or react to. Drained by [`NetHost::poll_events`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostEvent {
    PlayerJoined {
        player_id: u8,
        name: String,
    },
    PlayerDisconnected {
        player_id: u8,
        name: String,
    },
    PlayerRejoined {
        player_id: u8,
        name: String,
    },
    /// A line the hosting player may read: one for everybody, or for their own team.
    Chat {
        sender: String,
        text: String,
    },
    LobbyUpdated,
    MatchStarted,
    /// A sim player (remote or [`NetHost::submit_local_commands`]) queued commands for the
    /// next seal.
    CommandsQueued {
        player_id: u8,
        count: usize,
    },
}

/// Host-authoritative lobby and lockstep tick broadcaster.
///
/// Dropping the host sets the stop flag, shuts sockets down, and joins background threads.
#[must_use]
pub struct NetHost {
    stop: Arc<AtomicBool>,
    shared: Arc<Shared>,
    events: Mutex<Receiver<HostEvent>>,
    accept_thread: Option<JoinHandle<()>>,
    local_addr: SocketAddr,
}

struct Shared {
    stop: Arc<AtomicBool>,
    inner: Mutex<Inner>,
    events: Sender<HostEvent>,
    started: Instant,
    joins: Mutex<Vec<JoinHandle<()>>>,
}

struct Inner {
    lobby: MatchLobbyConfig,
    /// Stable rejoin tokens for human seats, keyed by `player_id`.
    tokens: BTreeMap<u8, String>,
    /// Seat of every sim player, fixed when the match starts ([`MatchLobbyConfig::sim_seats`]).
    sim_seats: Vec<u8>,
    /// Commands for the next seal, by sim player.
    pending: BTreeMap<u8, Vec<SimCommand>>,
    /// Encoded size of what remote players queued for the next seal, by sim player.
    pending_bytes: BTreeMap<u8, usize>,
    history: Vec<TickBundle>,
    current_tick: u64,
    conns: Vec<Conn>,
    next_conn_id: u64,
}

struct Conn {
    id: u64,
    player_id: Option<u8>,
    name: String,
    chat: ChatLimiter,
    outbox: Outbox,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|err| err.into_inner())
    }
}

impl NetHost {
    /// Bind `bind_addr` (use `"127.0.0.1:0"` for an ephemeral port) and start accepting.
    pub fn bind(bind_addr: &str, initial_lobby: MatchLobbyConfig) -> anyhow::Result<Self> {
        let listener =
            TcpListener::bind(bind_addr).with_context(|| format!("failed to bind {bind_addr}"))?;
        listener
            .set_nonblocking(true)
            .context("set listener nonblocking")?;
        let local_addr = listener.local_addr().context("read listener address")?;
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let mut inner = Inner {
            lobby: initial_lobby,
            tokens: BTreeMap::new(),
            sim_seats: Vec::new(),
            pending: BTreeMap::new(),
            pending_bytes: BTreeMap::new(),
            history: Vec::new(),
            current_tick: 0,
            conns: Vec::new(),
            next_conn_id: 0,
        };
        stamp_local_builds(&mut inner);
        let shared = Arc::new(Shared {
            stop: Arc::clone(&stop),
            inner: Mutex::new(inner),
            events: tx,
            started: Instant::now(),
            joins: Mutex::new(Vec::new()),
        });
        let thread_shared = Arc::clone(&shared);
        let accept_thread = thread::Builder::new()
            .name("poz2-net-accept".to_string())
            .spawn(move || accept_loop(listener, thread_shared))
            .context("spawn accept thread")?;
        Ok(Self {
            stop,
            shared,
            events: Mutex::new(rx),
            accept_thread: Some(accept_thread),
            local_addr,
        })
    }

    pub fn local_addr(&self) -> anyhow::Result<SocketAddr> {
        Ok(self.local_addr)
    }

    pub fn lobby(&self) -> MatchLobbyConfig {
        self.shared.lock().lobby.clone()
    }

    /// Replace the map and grow or shrink the slot list to `max_players`.
    ///
    /// Existing seats keep their controllers. New seats are empty. Seats that fall off the end
    /// lose their rejoin tokens.
    pub fn set_map(&self, map_path: String, max_players: usize) {
        self.change_lobby(|inner| {
            inner.lobby.map_path = map_path;
            resize_slots(inner, max_players);
            true
        });
    }

    /// Replace the match rules every client launches with (Milestone 41b).
    pub fn set_rules(&self, rules: poz2_sim::MatchRules) {
        self.change_lobby(|inner| {
            let changed = inner.lobby.rules != rules;
            inner.lobby.rules = rules;
            changed
        });
    }

    /// Replace the mods this match is played with. Refused once somebody has joined with the
    /// current ones, or the match runs.
    pub fn set_mods(&self, mods: ModSet) -> Result<(), String> {
        let mut inner = self.shared.lock();
        if inner.lobby.mod_set() == mods {
            return Ok(());
        }
        if inner.lobby.started {
            return Err("the match has started, so its mods are fixed".to_string());
        }
        if inner.conns.iter().any(|conn| conn.player_id.is_some()) {
            return Err("other players have joined with these mods; change them before anyone joins".to_string());
        }
        inner.lobby.set_mods(mods);
        let _ = self.shared.events.send(HostEvent::LobbyUpdated);
        Ok(())
    }

    /// Replace the hash of the stats this match is played with
    /// ([`MatchLobbyConfig::stats_hash`]). Refused like [`Self::set_mods`]: who has joined was
    /// let in for the current ones.
    pub fn set_stats_hash(&self, hash: String) -> Result<(), String> {
        let mut inner = self.shared.lock();
        if inner.lobby.stats_hash == hash {
            return Ok(());
        }
        if inner.lobby.started {
            return Err("the match has started, so its unit stats are fixed".to_string());
        }
        if inner.conns.iter().any(|conn| conn.player_id.is_some()) {
            return Err("other players have joined with these unit stats; change them before anyone joins".to_string());
        }
        inner.lobby.stats_hash = hash;
        let _ = self.shared.events.send(HostEvent::LobbyUpdated);
        Ok(())
    }

    /// Change the lobby under the lock; when `change` says so, tell the game and every client.
    fn change_lobby(&self, change: impl FnOnce(&mut Inner) -> bool) {
        let mut inner = self.shared.lock();
        if change(&mut inner) {
            let _ = self.shared.events.send(HostEvent::LobbyUpdated);
            inner.broadcast_lobby();
        }
    }

    /// Replace faction, team, and controller for `slot_idx`.
    ///
    /// A non-human controller drops that seat's rejoin token. Tokens for humans are minted when
    /// the player connects, so an empty or placeholder seat stays claimable.
    pub fn update_slot(
        &self,
        slot_idx: usize,
        faction_code: String,
        team: u8,
        controller: SlotController,
    ) {
        self.change_lobby(|inner| {
            let Some(slot) = inner.lobby.slots.get_mut(slot_idx) else {
                return false;
            };
            let player_id = slot.player_id;
            let keep_token = matches!(controller, SlotController::Human { .. });
            slot.faction_code = faction_code;
            slot.team = team;
            if controller != SlotController::TacticalAi {
                slot.ai_persona.clear();
            }
            slot.controller = controller;
            if !keep_token {
                inner.tokens.remove(&player_id);
            }
            stamp_local_builds(inner);
            true
        });
    }

    /// BUG-028: set the CPU skill level (`1..=20`, clamped) of `slot_idx` and tell every
    /// client. No message when it is unchanged.
    pub fn set_ai_level(&self, slot_idx: usize, level: u8) {
        let level = poz2_sim::AiLevel::new(level).get();
        self.change_lobby(|inner| {
            let Some(slot) = inner.lobby.slots.get_mut(slot_idx) else {
                return false;
            };
            let changed = slot.ai_level != level;
            slot.ai_level = level;
            changed
        });
    }

    /// Set the general ([`LobbySlot::ai_persona`]) of the CPU in `slot_idx` and tell every
    /// client. No message when it is unchanged; nobody else has one.
    pub fn set_ai_persona(&self, slot_idx: usize, persona: &str) {
        self.change_lobby(|inner| {
            let Some(slot) = inner.lobby.slots.get_mut(slot_idx) else {
                return false;
            };
            let persona = if slot.controller == SlotController::TacticalAi { persona } else { "" };
            let changed = slot.ai_persona != persona;
            slot.ai_persona = persona.to_string();
            changed
        });
    }

    /// Mark the lobby started and send [`ServerMsg::MatchStarted`] to every connected client.
    ///
    /// Refused, with the reason also sent to every client, while the players run different
    /// builds: their worlds would drift apart.
    pub fn start_match(&self) -> Result<(), String> {
        let mut inner = self.shared.lock();
        if let Some(message) = inner.lobby.build_conflict() {
            inner.broadcast(ServerMsg::Error { message: message.clone() });
            return Err(message);
        }
        inner.lobby.started = true;
        inner.sim_seats = inner.lobby.sim_seats();
        // A match starts with an empty tape, whatever was played on this host before.
        inner.pending.clear();
        inner.pending_bytes.clear();
        inner.history.clear();
        inner.current_tick = 0;
        let _ = self.shared.events.send(HostEvent::MatchStarted);
        inner.broadcast(ServerMsg::MatchStarted { lobby: inner.lobby.clone() });
        Ok(())
    }

    /// Queue commands from a local human or AI. They are merged into the next sealed tick.
    /// `player_id` is the 0-based sim player, like the ids in the sealed bundle.
    ///
    /// An order with no JSON form (a NaN or infinite coordinate) is dropped: sealed, it would
    /// make the tick unreadable for every client.
    pub fn submit_local_commands(&self, player_id: u8, mut cmds: Vec<SimCommand>) {
        if wire_size(&cmds).is_none() {
            cmds.retain(|cmd| wire_size(&vec![cmd.clone()]).is_some());
        }
        let count = cmds.len();
        if count > 0 {
            let mut inner = self.shared.lock();
            inner.pending.entry(player_id).or_default().extend(cmds);
        }
        let _ = self
            .shared
            .events
            .send(HostEvent::CommandsQueued { player_id, count });
    }

    /// Drain queued commands into `tick`, append that bundle to the rejoin log, and broadcast it.
    ///
    /// Command lists are sorted by `player_id` so every client applies them in the same order.
    /// The returned bundle is the one that was broadcast.
    pub fn seal_and_broadcast_tick(&self, tick: u64, state_hash: Option<u64>) -> TickBundle {
        {
            let mut inner = self.shared.lock();
            inner.pending_bytes.clear();
            let mut player_commands: Vec<(u8, Vec<SimCommand>)> =
                std::mem::take(&mut inner.pending).into_iter().collect();
            player_commands.sort_by_key(|(player_id, _)| *player_id);
            let bundle = TickBundle {
                tick,
                player_commands,
                host_state_hash: state_hash,
            };
            inner.history.push(bundle.clone());
            inner.current_tick = tick;
            inner.broadcast(ServerMsg::TickAdvance(bundle.clone()));
            bundle
        }
    }

    /// Say `text` as the player at this machine, whose lobby seat is `player_id`: to everybody,
    /// or with `team_only` to that seat's team. Returns whether the line went out: not when
    /// nothing readable is in it, nor for a seat that is no player here.
    ///
    /// No [`HostEvent::Chat`] follows: whoever typed the line has read it.
    pub fn send_chat(&self, player_id: u8, text: &str, team_only: bool) -> bool {
        let Some(text) = clean_chat(text) else {
            return false;
        };
        let inner = self.shared.lock();
        let slots = &inner.lobby.slots;
        let Some(slot) = slots.iter().find(|slot| slot.player_id == player_id) else {
            return false;
        };
        let SlotController::Human { name, .. } = &slot.controller else {
            return false;
        };
        // A seat with a connection speaks for itself.
        if inner.conns.iter().any(|conn| conn.player_id == Some(player_id)) {
            return false;
        }
        let line = ServerMsg::Chat { sender: fallback_name(name, player_id), text, team_only };
        if !team_only {
            inner.broadcast(line);
            return true;
        }
        for conn in &inner.conns {
            let on_team = |id: u8| slots.iter().any(|mate| mate.player_id == id && mate.team == slot.team);
            if conn.player_id.is_some_and(on_team) {
                deliver(&conn.outbox, line.clone());
            }
        }
        true
    }

    /// Non-blocking drain of join, leave, chat, lobby, and command events.
    #[must_use]
    pub fn poll_events(&self) -> Vec<HostEvent> {
        let rx = self.events.lock().unwrap_or_else(|err| err.into_inner());
        let mut out = Vec::new();
        while let Ok(event) = rx.try_recv() {
            out.push(event);
        }
        out
    }
}

impl Drop for NetHost {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        for conn in self.shared.lock().conns.drain(..) {
            conn.outbox.finish(DROP_GRACE);
        }
        let handles = {
            let mut joins = self
                .shared
                .joins
                .lock()
                .unwrap_or_else(|err| err.into_inner());
            std::mem::take(&mut *joins)
        };
        for handle in handles {
            let _ = handle.join();
        }
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    while !shared.stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _peer)) => {
                let _ = attach(&shared, stream);
            }
            Err(err) if is_accept_wait(&err) => {
                thread::sleep(Duration::from_millis(10));
            }
            // One failed accept (a client gone again, no free descriptor) must not close the
            // lobby for everybody after it.
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn is_accept_wait(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

fn attach(shared: &Arc<Shared>, stream: TcpStream) -> anyhow::Result<()> {
    // On Windows an accepted socket inherits the listener's non-blocking mode.
    stream.set_nonblocking(false).context("blocking socket")?;
    stream.set_nodelay(true).context("tcp nodelay")?;
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .context("write timeout")?;
    let reader = stream.try_clone().context("clone accepted socket")?;
    reader
        .set_read_timeout(Some(Duration::from_millis(100)))
        .context("read timeout")?;
    let outbox = Outbox::new(stream);
    let conn_id = {
        let mut inner = shared.lock();
        if inner.conns.len() >= MAX_CONNS {
            anyhow::bail!("{MAX_CONNS} connections are open already");
        }
        inner.next_conn_id = inner.next_conn_id.wrapping_add(1);
        let conn_id = inner.next_conn_id;
        inner.conns.push(Conn {
            id: conn_id,
            player_id: None,
            name: String::new(),
            chat: ChatLimiter::default(),
            outbox: outbox.clone(),
        });
        conn_id
    };
    let writer = outbox.clone();
    let shared_for_thread = Arc::clone(shared);
    let spawned = spawn_joined(shared, format!("poz2-net-write-{conn_id}"), move || writer.run()).and_then(|()| {
        spawn_joined(shared, format!("poz2-net-conn-{conn_id}"), move || {
            conn_loop(shared_for_thread, conn_id, reader);
        })
    });
    if spawned.is_err() {
        shared.lock().conns.retain(|conn| conn.id != conn_id);
        outbox.kill();
    }
    spawned
}

/// Start a connection thread that [`NetHost`]'s drop joins.
fn spawn_joined(shared: &Shared, name: String, body: impl FnOnce() + Send + 'static) -> anyhow::Result<()> {
    let handle = thread::Builder::new().name(name).spawn(body).context("spawn connection thread")?;
    let mut joins = shared.joins.lock().unwrap_or_else(|err| err.into_inner());
    joins.retain(|handle| !handle.is_finished());
    joins.push(handle);
    Ok(())
}

fn conn_loop(shared: Arc<Shared>, conn_id: u64, mut reader: TcpStream) {
    let mut dec = FrameBuf::with_limit(MAX_STRANGER_FRAME_BYTES);
    let opened = Instant::now();
    let mut spoke = false;
    let mut joined = false;
    // Milestone 86: the silence check runs once this client has pinged during the match.
    let mut heard: Option<Instant> = None;
    let mut last_turn = Instant::now();
    loop {
        // Gone from the table: replaced by a rejoin, or the host is closing.
        let Some(outbox) = shared.lock().outbox(conn_id) else {
            break;
        };
        if shared.stop.load(Ordering::SeqCst) || outbox.is_dead() {
            break;
        }
        if !spoke && opened.elapsed() >= FIRST_FRAME_TIMEOUT {
            break;
        }
        if last_turn.elapsed() >= Duration::from_secs(2) {
            // This machine slept, not the client.
            heard = heard.map(|_| Instant::now());
        }
        last_turn = Instant::now();
        if heard.is_some_and(|at| at.elapsed() >= SILENCE) {
            break;
        }
        match pump(&mut reader, &mut dec) {
            Ok(None) => break,
            Ok(Some(frames)) => {
                let mut fatal = false;
                for frame in frames {
                    spoke = true;
                    match from_payload(&frame) {
                        Ok(NetMessage::Client(msg)) => {
                            if heard.is_some()
                                || (matches!(msg, ClientMsg::Ping { .. }) && shared.lock().lobby.started)
                            {
                                heard = Some(Instant::now());
                            }
                            handle_client(&shared, conn_id, msg);
                        }
                        Ok(NetMessage::Server(_) | NetMessage::Session(_) | NetMessage::Directory(_)) => {
                            reply_err(&shared, conn_id, "expected a client message");
                        }
                        Err(err) => {
                            reply_err(&shared, conn_id, format!("bad frame: {err}"));
                            fatal = true;
                            break;
                        }
                    }
                }
                if fatal {
                    break;
                }
                if !joined && shared.lock().seat_of(conn_id).is_some() {
                    joined = true;
                    dec.set_limit(MAX_FRAME_BYTES);
                }
            }
            Err(err) => {
                reply_err(&shared, conn_id, format!("read failed: {err}"));
                break;
            }
        }
    }
    on_disconnect(&shared, conn_id);
}

fn handle_client(shared: &Shared, conn_id: u64, msg: ClientMsg) {
    match msg {
        ClientMsg::Hello {
            player_name,
            rejoin_token,
            preferred_slot,
            client_version,
            active_mods,
            mod_set_hash,
            stats_hash,
        } => handle_hello(
            shared,
            conn_id,
            player_name,
            rejoin_token,
            preferred_slot,
            clean_version(&client_version),
            ModSet { active_mods, mod_set_hash },
            &clean_hash(&stats_hash),
        ),
        ClientMsg::UpdateSlot {
            player_id,
            faction_code,
            team,
            ready,
        } => handle_update_slot(shared, conn_id, player_id, faction_code, team, ready),
        ClientMsg::Chat { text, team_only } => handle_chat(shared, conn_id, &text, team_only),
        ClientMsg::SubmitCommands {
            player_id,
            commands,
        } => handle_commands(shared, conn_id, player_id, commands),
        ClientMsg::Ping { seq } => {
            shared.lock().send_to(conn_id, ServerMsg::Pong { seq });
        }
    }
}

/// Milestone 65: an announced build, kept short and printable (it is only compared and shown).
fn clean_version(text: &str) -> String {
    text.trim().chars().filter(|c| c.is_ascii_graphic()).take(48).collect()
}

/// Milestone 65: the host's own human seats (connected, not owned by a remote client) run
/// the host's build; CPU and open seats announce none.
fn stamp_local_builds(inner: &mut Inner) {
    let remote: Vec<u8> = inner.conns.iter().filter_map(|conn| conn.player_id).collect();
    for slot in &mut inner.lobby.slots {
        match slot.controller {
            SlotController::Human { connected: true, .. } if !remote.contains(&slot.player_id) => {
                if slot.client_version.is_empty() {
                    slot.client_version = poz2_version::wire_version();
                }
            }
            SlotController::Human { .. } => {}
            _ => slot.client_version.clear(),
        }
    }
}

#[allow(clippy::too_many_arguments, reason = "the fields of one Hello, all distinct")]
fn handle_hello(
    shared: &Shared,
    conn_id: u64,
    player_name: String,
    rejoin_token: Option<String>,
    preferred_slot: Option<u8>,
    client_version: String,
    mods: ModSet,
    stats_hash: &str,
) {
    let mut inner = shared.lock();
    let inner = &mut *inner;
    let Some(already) = inner.conns.iter().find(|conn| conn.id == conn_id).map(|conn| conn.player_id) else {
        return;
    };
    let player_name = clean_label(&player_name, 32);
    // What both sides chose comes before what nobody may have noticed.
    let setup_conflict = mods
        .conflict_with_host(&inner.lobby.mod_set())
        .or_else(|| stats_conflict(&inner.lobby.stats_hash, stats_hash));
    let refused = if already.is_some() {
        "already joined this match".to_string()
    } else if let Some(token) = rejoin_token.filter(|token| !token.is_empty()) {
        // Copy the id out before mutating `inner`. A match scrutinee would keep the token map borrowed.
        let resumed = inner
            .tokens
            .iter()
            .find(|(_, existing)| *existing == &token)
            .map(|(player_id, _)| *player_id);
        match resumed {
            None => "unknown rejoin token".to_string(),
            Some(player_id) => {
                let seat_exists = inner.lobby.slots.iter().any(|slot| slot.player_id == player_id);
                let conflict = inner.lobby.started.then(|| rejoin_conflict(&inner.lobby, player_id, &client_version)).flatten();
                if let Some(why) = conflict.or(setup_conflict) {
                    why
                } else if seat_exists {
                    let name = fallback_name(&player_name, player_id);
                    accept_player(shared, inner, conn_id, player_id, name, token, true, client_version);
                    return;
                } else {
                    "rejoin seat is gone".to_string()
                }
            }
        }
    } else if inner.lobby.started {
        "match already started".to_string()
    } else {
        match pick_slot(&inner.lobby.slots, &inner.tokens, preferred_slot) {
            None => "lobby is full".to_string(),
            Some(_) if setup_conflict.is_some() => setup_conflict.unwrap_or_default(),
            Some(index) => {
                let player_id = inner.lobby.slots[index].player_id;
                let name = fallback_name(&player_name, player_id);
                let token = mint_token(player_id);
                accept_player(shared, inner, conn_id, player_id, name, token, false, client_version);
                return;
            }
        }
    };
    inner.send_to(conn_id, ServerMsg::Error { message: refused });
}

/// Milestone 72: why a returning player may not rejoin a running match: their seat started
/// it on another build.
fn rejoin_conflict(lobby: &MatchLobbyConfig, seat: u8, client_version: &str) -> Option<String> {
    let slot = lobby.slots.iter().find(|slot| slot.player_id == seat)?;
    crate::session::rejoin_conflict(&slot.client_version, client_version)
}

#[allow(clippy::too_many_arguments, reason = "one call per way of joining, all fields distinct")]
fn accept_player(
    shared: &Shared,
    inner: &mut Inner,
    conn_id: u64,
    player_id: u8,
    name: String,
    token: String,
    rejoined: bool,
    client_version: String,
) {
    let mut index = 0;
    while index < inner.conns.len() {
        let replace =
            inner.conns[index].id != conn_id && inner.conns[index].player_id == Some(player_id);
        if replace {
            inner.conns.remove(index).outbox.kill();
        } else {
            index += 1;
        }
    }

    if let Some(slot) = inner
        .lobby
        .slots
        .iter_mut()
        .find(|slot| slot.player_id == player_id)
    {
        slot.client_version = client_version;
        slot.ai_persona.clear();
        slot.ready = false;
        match &mut slot.controller {
            SlotController::Human {
                connected,
                name: slot_name,
            } => {
                *connected = true;
                if !rejoined || slot_name.is_empty() {
                    *slot_name = name.clone();
                }
            }
            other => {
                *other = SlotController::Human {
                    name: name.clone(),
                    connected: true,
                };
            }
        }
    }

    let slot_name = inner
        .lobby
        .slots
        .iter()
        .find(|slot| slot.player_id == player_id)
        .and_then(|slot| match &slot.controller {
            SlotController::Human { name, .. } => Some(name.clone()),
            _ => None,
        })
        .unwrap_or(name);

    if let Some(conn) = inner.conns.iter_mut().find(|conn| conn.id == conn_id) {
        conn.player_id = Some(player_id);
        conn.name.clone_from(&slot_name);
    }
    inner.tokens.insert(player_id, token.clone());

    let lobby = inner.lobby_for(player_id);
    if rejoined && lobby.started {
        let mut used = 0usize;
        let fits = inner
            .history
            .iter()
            .take_while(|bundle| {
                used += json_len(bundle) + 1;
                used <= CATCH_UP_FRAME_BYTES
            })
            .count();
        let (first, rest) = inner.history.split_at(fits);
        inner.send_to(
            conn_id,
            ServerMsg::RejoinCatchup {
                assigned_player_id: player_id,
                rejoin_token: token,
                lobby,
                current_tick: inner.current_tick,
                expected_state_hash: first.last().and_then(|bundle| bundle.host_state_hash),
                history: first.to_vec(),
            },
        );
        for bundle in rest {
            inner.send_to(conn_id, ServerMsg::TickAdvance(bundle.clone()));
        }
    } else {
        inner.send_to(
            conn_id,
            ServerMsg::Welcome {
                assigned_player_id: player_id,
                rejoin_token: token,
                lobby,
            },
        );
    }
    let event = if rejoined {
        HostEvent::PlayerRejoined {
            player_id,
            name: slot_name.clone(),
        }
    } else {
        HostEvent::PlayerJoined {
            player_id,
            name: slot_name.clone(),
        }
    };
    let _ = shared.events.send(event);
    let _ = shared.events.send(HostEvent::LobbyUpdated);
    inner.broadcast(ServerMsg::PlayerStatus {
        player_id,
        name: slot_name,
        connected: true,
    });
    inner.broadcast_lobby();
}

fn handle_update_slot(
    shared: &Shared,
    conn_id: u64,
    player_id: u8,
    faction_code: Option<String>,
    team: Option<u8>,
    ready: Option<bool>,
) {
    let mut inner = shared.lock();
    let inner = &mut *inner;
    let refused = if inner.seat_of(conn_id) != Some(player_id) {
        "slot update rejected: not your player"
    } else if inner.lobby.started {
        "slot update rejected: match already started"
    } else if team.is_some_and(|team| team > 1) {
        "slot update rejected: no such team"
    } else if let Some(slot) = inner.lobby.slots.iter_mut().find(|slot| slot.player_id == player_id) {
        if let Some(faction_code) = faction_code {
            slot.faction_code = clean_label(&faction_code, 32);
        }
        if let Some(team) = team {
            slot.team = team;
        }
        if let Some(ready) = ready {
            slot.ready = ready;
        }
        let _ = shared.events.send(HostEvent::LobbyUpdated);
        inner.broadcast_lobby();
        return;
    } else {
        "slot update rejected: unknown player"
    };
    inner.send_to(conn_id, ServerMsg::Error { message: refused.to_string() });
}

fn handle_chat(shared: &Shared, conn_id: u64, text: &str, team_only: bool) {
    let now_ms = shared.started.elapsed().as_millis() as u64;
    let mut inner = shared.lock();
    let inner = &mut *inner;
    let Some(conn) = inner.conns.iter_mut().find(|conn| conn.id == conn_id) else {
        return;
    };
    let refuse = |message: &str| ServerMsg::Error { message: message.to_string() };
    let Some(seat) = conn.player_id.filter(|_| !conn.name.is_empty()) else {
        inner.send_to(conn_id, refuse("chat rejected: join the lobby first"));
        return;
    };
    let Some(text) = clean_chat(text) else {
        return;
    };
    if !conn.chat.allow(now_ms) {
        inner.send_to(conn_id, refuse(CHAT_TOO_FAST));
        return;
    }
    let sender = conn.name.clone();
    let line = ServerMsg::Chat { sender: sender.clone(), text: text.clone(), team_only };
    let event = HostEvent::Chat { sender, text };
    if !team_only {
        let _ = shared.events.send(event);
        inner.broadcast(line);
        return;
    }
    let slots = &inner.lobby.slots;
    let Some(team) = slots.iter().find(|slot| slot.player_id == seat).map(|slot| slot.team) else {
        return;
    };
    let mut hosts_team = false;
    for mate in slots.iter().filter(|slot| slot.team == team) {
        match inner.conns.iter().find(|conn| conn.player_id == Some(mate.player_id)) {
            Some(conn) => inner.send_to(conn.id, line.clone()),
            // A human without a connection plays on this machine.
            None => hosts_team |= matches!(mate.controller, SlotController::Human { connected: true, .. }),
        }
    }
    if hosts_team {
        let _ = shared.events.send(event);
    }
}

fn handle_commands(shared: &Shared, conn_id: u64, player_id: u8, commands: Vec<SimCommand>) {
    let mut inner = shared.lock();
    let inner = &mut *inner;
    let Some(assigned) = inner.conns.iter().find(|conn| conn.id == conn_id).map(|conn| conn.player_id) else {
        return;
    };
    // The wire carries the sender's 1-based seat; the sim counts players from 0.
    let sim_player = inner.sim_seats.iter().position(|&seat| seat == player_id);
    let refused = if assigned != Some(player_id) {
        "commands rejected: that seat does not belong to this connection"
    } else if !inner.lobby.started {
        "commands rejected: match has not started"
    } else if let Some(sim_player) = sim_player {
        let player_id = sim_player as u8;
        let count = commands.len();
        let queued = inner.pending_bytes.entry(player_id).or_default();
        match wire_size(&commands) {
            None => "commands rejected: they hold a value that cannot be sent",
            Some(size) if *queued + size > MAX_PLAYER_TICK_BYTES => "commands rejected: too many for one tick",
            Some(size) => {
                *queued += size;
                if count > 0 {
                    inner.pending.entry(player_id).or_default().extend(commands);
                }
                let _ = shared.events.send(HostEvent::CommandsQueued { player_id, count });
                return;
            }
        }
    } else {
        "commands rejected: your seat is not in this match"
    };
    inner.send_to(conn_id, ServerMsg::Error { message: refused.to_string() });
}

fn on_disconnect(shared: &Shared, conn_id: u64) {
    let mut inner = shared.lock();
    let inner = &mut *inner;
    let Some(pos) = inner.conns.iter().position(|conn| conn.id == conn_id) else {
        return;
    };
    let conn = inner.conns.remove(pos);
    // The reason for closing, if any, is still on its way.
    conn.outbox.finish(CLOSE_GRACE);
    let Some(player_id) = conn.player_id else {
        return;
    };
    if let Some(slot) = inner
        .lobby
        .slots
        .iter_mut()
        .find(|slot| slot.player_id == player_id)
        && let SlotController::Human { connected, .. } = &mut slot.controller
    {
        *connected = false;
        slot.ready = false;
    }
    let name = conn.name;
    let _ = shared.events.send(HostEvent::PlayerDisconnected { player_id, name: name.clone() });
    inner.broadcast(ServerMsg::PlayerStatus {
        player_id,
        name,
        connected: false,
    });
    inner.broadcast_lobby();
}

fn reply_err(shared: &Shared, conn_id: u64, message: impl Into<String>) {
    let message = message.into();
    shared.lock().send_to(conn_id, ServerMsg::Error { message });
}

fn deliver(outbox: &Outbox, msg: ServerMsg) {
    if let Ok(payload) = to_payload(&NetMessage::Server(msg)) {
        outbox.push(Arc::new(payload));
    }
}

impl Inner {
    fn outbox(&self, conn_id: u64) -> Option<Outbox> {
        self.conns.iter().find(|conn| conn.id == conn_id).map(|conn| conn.outbox.clone())
    }

    fn seat_of(&self, conn_id: u64) -> Option<u8> {
        self.conns.iter().find(|conn| conn.id == conn_id)?.player_id
    }

    fn send_to(&self, conn_id: u64, msg: ServerMsg) {
        if let Some(conn) = self.conns.iter().find(|conn| conn.id == conn_id) {
            deliver(&conn.outbox, msg);
        }
    }

    /// Send to everyone who has joined. A connection that has not said `Hello` yet gets no
    /// broadcasts: a tick sealed before its catch-up is in the catch-up's history already.
    fn broadcast(&self, msg: ServerMsg) {
        let Ok(payload) = to_payload(&NetMessage::Server(msg)) else {
            return;
        };
        let payload = Arc::new(payload);
        for conn in self.conns.iter().filter(|conn| conn.player_id.is_some()) {
            conn.outbox.push(Arc::clone(&payload));
        }
    }

    /// Send every joined client its own view of the lobby ([`Self::lobby_for`]).
    fn broadcast_lobby(&self) {
        for conn in &self.conns {
            if let Some(player_id) = conn.player_id {
                deliver(&conn.outbox, ServerMsg::LobbyUpdated { lobby: self.lobby_for(player_id) });
            }
        }
    }

    /// The lobby as `player_id` may see it. Until the match starts, Team Pick starts and
    /// enemy human factions stay secret from the other team; from then on every world needs
    /// them all.
    fn lobby_for(&self, player_id: u8) -> MatchLobbyConfig {
        let mut lobby = self.lobby.clone();
        if !lobby.started {
            let team_of = |seat: u8| self.lobby.slots.iter().find(|slot| slot.player_id == seat).map(|slot| slot.team);
            let own = team_of(player_id);
            if !lobby.rules.team_start_assignments.is_empty() {
                let sim_seats = self.lobby.sim_seats();
                lobby.rules.team_start_assignments.retain(|(sim, _)| {
                    own.is_some() && sim_seats.get(usize::from(*sim)).and_then(|&seat| team_of(seat)) == own
                });
            }
            for slot in &mut lobby.slots {
                if matches!(slot.controller, SlotController::Human { .. }) && own != Some(slot.team) {
                    slot.faction_code.clear();
                }
            }
        }
        lobby
    }
}

fn resize_slots(inner: &mut Inner, max_players: usize) {
    if inner.lobby.slots.len() > max_players {
        for slot in inner.lobby.slots.split_off(max_players) {
            inner.tokens.remove(&slot.player_id);
        }
    }
    while inner.lobby.slots.len() < max_players {
        let Some(player_id) = fresh_player_id(&inner.lobby.slots) else {
            break;
        };
        let team = (inner.lobby.slots.len() as u8) % 2;
        inner.lobby.slots.push(LobbySlot {
            player_id,
            team,
            faction_code: String::new(),
            controller: SlotController::Empty,
            ready: false,
            ai_level: crate::protocol::default_ai_level(),
            client_version: String::new(),
            ai_persona: String::new(),
        });
    }
}

fn fresh_player_id(slots: &[LobbySlot]) -> Option<u8> {
    (0..=u8::MAX).find(|id| slots.iter().all(|slot| slot.player_id != *id))
}

fn pick_slot(
    slots: &[LobbySlot],
    tokens: &BTreeMap<u8, String>,
    preferred: Option<u8>,
) -> Option<usize> {
    if let Some(preferred) = preferred
        && let Some(index) = slots.iter().position(|slot| slot.player_id == preferred)
        && slot_is_open(&slots[index], tokens)
    {
        return Some(index);
    }
    slots.iter().position(|slot| slot_is_open(slot, tokens))
}

fn slot_is_open(slot: &LobbySlot, tokens: &BTreeMap<u8, String>) -> bool {
    match &slot.controller {
        SlotController::Empty => true,
        SlotController::Human {
            connected: false, ..
        } => !tokens.contains_key(&slot.player_id),
        _ => false,
    }
}

fn fallback_name(player_name: &str, player_id: u8) -> String {
    if player_name.is_empty() {
        format!("player{player_id}")
    } else {
        player_name.to_string()
    }
}

/// A client-sent label: printable, trimmed and short.
fn clean_label(text: &str, max: usize) -> String {
    text.trim().chars().filter(|c| !c.is_control()).take(max).collect()
}

/// A rejoin token nobody can guess: it is all that stands between a stranger and the seat.
fn mint_token(player_id: u8) -> String {
    format!("p{player_id}-{:016x}{:016x}", crate::session::entropy(), crate::session::entropy())
}
