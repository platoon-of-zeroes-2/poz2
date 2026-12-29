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
use crate::crowd::{Throttle, hold_back};
use crate::outbox::{CLOSE_GRACE, Outbox, turn_away};
use crate::protocol::{
    ClientMsg, FIRST_FRAME_TIMEOUT, FrameBuf, LobbySlot, MAX_FRAME_BYTES, MAX_PLAYER_TICK_BYTES,
    MAX_STRANGER_FRAME_BYTES, MatchLobbyConfig, ModSet, NetMessage, ServerMsg, SlotController, TickBundle, TuningMods, from_payload,
    json_len, pump, to_payload, wire_size,
};
use crate::reject;
use crate::room_code::ServerRoomCode;
use crate::server::{UNITS_AT_ONCE, UNITS_PER_SEC};
use crate::sides::{MapSides, army_for_side, clean_picks, team_is_allied};
use crate::start_countdown::{Attendee, MIN_PLAYERS, START_COUNTDOWN_MS, StartCountdown, cancelled_by};
use crate::stats_check::clean_hash;

#[path = "host_desync.rs"]
mod desync;
pub use desync::DesyncEvent;

/// Most connections at once.
const MAX_CONNS: usize = 64;
/// Largest history put into one [`ServerMsg::RejoinCatchup`]; later ticks follow it as
/// ordinary [`ServerMsg::TickAdvance`] frames, so a long match never outgrows a frame.
const CATCH_UP_FRAME_BYTES: usize = 8 * 1024 * 1024;
/// A match longer than this cannot be replayed to a returning player: what is queued for one
/// connection is bounded ([`crate::outbox`]), and the line would be cut again and again.
const MAX_CATCH_UP_BYTES: usize = 48 * 1024 * 1024;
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
    /// The start that was being counted down to is off, and why, in words for the hosting
    /// player ([`NetHost::begin_start`]).
    StartCancelled {
        message: String,
    },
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
    desyncs: Mutex<Receiver<DesyncEvent>>,
    accept_thread: Option<JoinHandle<()>>,
    local_addr: SocketAddr,
}

struct Shared {
    stop: Arc<AtomicBool>,
    inner: Mutex<Inner>,
    events: Sender<HostEvent>,
    desyncs: Sender<DesyncEvent>,
    started: Instant,
    joins: Mutex<Vec<JoinHandle<()>>>,
}

/// How many players who left the lobby are remembered ([`Inner::left`]).
const MAX_LEFT: usize = 64;

struct Inner {
    lobby: MatchLobbyConfig,
    /// Stable rejoin tokens for human seats, keyed by `player_id`.
    tokens: BTreeMap<u8, String>,
    /// The seats players left before the match started, by their old rejoin tokens: whoever
    /// comes back is given the same one if it is still open.
    left: BTreeMap<String, u8>,
    /// Seat of every sim player, fixed when the match starts ([`MatchLobbyConfig::sim_seats`]).
    sim_seats: Vec<u8>,
    /// Commands for the next seal, by sim player.
    pending: BTreeMap<u8, Vec<SimCommand>>,
    /// Encoded size of what remote players queued for the next seal, by sim player.
    pending_bytes: BTreeMap<u8, usize>,
    history: Vec<TickBundle>,
    /// Encoded size of `history`.
    history_bytes: usize,
    current_tick: u64,
    conns: Vec<Conn>,
    next_conn_id: u64,
    /// The start the hosting player asked for, while the others may still call it off.
    countdown: Option<StartCountdown>,
    /// How long [`NetHost::begin_start`] gives them.
    countdown_ms: u32,
    /// Guests whose world differs from the host's, and the world to give them.
    resync: desync::Resync,
}

struct Conn {
    id: u64,
    player_id: Option<u8>,
    name: String,
    chat: ChatLimiter,
    outbox: Outbox,
}

impl Shared {
    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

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
        let (desyncs_tx, desyncs) = mpsc::channel();
        let mut lobby = initial_lobby;
        if lobby.map_sides_randomized {
            lobby.set_map_sides(MapSides::Random);
        }
        let mut inner = Inner {
            lobby,
            tokens: BTreeMap::new(),
            left: BTreeMap::new(),
            sim_seats: Vec::new(),
            pending: BTreeMap::new(),
            pending_bytes: BTreeMap::new(),
            history: Vec::new(),
            history_bytes: 0,
            current_tick: 0,
            conns: Vec::new(),
            next_conn_id: 0,
            countdown: None,
            countdown_ms: START_COUNTDOWN_MS,
            resync: desync::Resync::default(),
        };
        inner.lobby.launch_countdown_ms = None;
        stamp_local_builds(&mut inner);
        let shared = Arc::new(Shared {
            stop: Arc::clone(&stop),
            inner: Mutex::new(inner),
            events: tx,
            desyncs: desyncs_tx,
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
            desyncs: Mutex::new(desyncs),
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
    /// lose their rejoin tokens, and whoever sat there is told. Claimed starts belong to the old
    /// map and are void.
    pub fn set_map(&self, map_path: String, max_players: usize) {
        self.change_lobby(|inner| {
            if inner.lobby.map_path != map_path || inner.lobby.slots.len() != max_players {
                inner.lobby.start_picks.clear();
            }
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
            if !inner.lobby.rules.is_team_pick() && !inner.lobby.started {
                inner.lobby.start_picks.clear();
            }
            changed
        });
    }

    /// Choose the side of the map each team starts from. Claimed starts lie on the old side and
    /// are void when it changes.
    pub fn set_map_sides(&self, sides: MapSides) {
        self.change_lobby(|inner| {
            if inner.lobby.started {
                return false;
            }
            let before = (inner.lobby.map_sides_randomized, inner.lobby.swap_map_sides);
            inner.lobby.set_map_sides(sides);
            if inner.lobby.swap_map_sides != before.1 {
                inner.lobby.start_picks.clear();
            }
            (inner.lobby.map_sides_randomized, inner.lobby.swap_map_sides) != before
        });
    }

    /// Move the player in seat `player_id`, the one at this machine or a guest, to the other
    /// team: into an open seat, or in exchange with a CPU player. Works like a guest's own
    /// [`ClientMsg::SwitchTeam`]; the refusal is for the hosting player to read.
    pub fn move_seat(&self, player_id: u8) -> Result<(), String> {
        let mut inner = self.shared.lock();
        switch_team(&mut inner, player_id)?;
        lobby_changed(&self.shared, &mut inner);
        Ok(())
    }

    /// Claim start `spot_index` for a seat played at this machine (the hosting player or a CPU
    /// player), under the rules of [`ClientMsg::ClaimStartSpot`].
    pub fn claim_start_spot(&self, player_id: u8, spot_index: usize) -> Result<(), String> {
        let mut inner = self.shared.lock();
        inner.check_local(player_id)?;
        claim_start(&mut inner, player_id, spot_index)?;
        lobby_changed(&self.shared, &mut inner);
        Ok(())
    }

    /// Set the commanders and Intel Bulletins of a seat played at this machine.
    pub fn set_loadout(&self, player_id: u8, commanders: &[u32], bulletins: &[u32]) -> Result<(), String> {
        let mut inner = self.shared.lock();
        inner.check_local(player_id)?;
        if set_loadout(&mut inner, player_id, commanders, bulletins)? {
            lobby_changed(&self.shared, &mut inner);
        }
        Ok(())
    }

    /// The lobby as the player in seat `player_id` may see it: before the match without the
    /// other team's armies, loadouts and claimed starts. [`Self::lobby`] has everything; what
    /// the hosting player is shown belongs in here.
    pub fn lobby_for(&self, player_id: u8) -> MatchLobbyConfig {
        self.shared.lock().lobby_for(player_id)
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

    /// Tell the players which mods are behind those stats ([`MatchLobbyConfig::tuning_mods`]).
    /// Refused like [`Self::set_stats_hash`], so that the two stay together.
    pub fn set_tuning_mods(&self, mods: TuningMods) -> Result<(), String> {
        let mut inner = self.shared.lock();
        if inner.lobby.tuning_mods == mods {
            return Ok(());
        }
        if inner.lobby.started || inner.conns.iter().any(|conn| conn.player_id.is_some()) {
            return Err("other players have joined with these unit stats; change them before anyone joins".to_string());
        }
        inner.lobby.tuning_mods = mods;
        let _ = self.shared.events.send(HostEvent::LobbyUpdated);
        Ok(())
    }

    /// Change the lobby under the lock; when `change` says so, tell the game and every client.
    fn change_lobby(&self, change: impl FnOnce(&mut Inner) -> bool) {
        let mut inner = self.shared.lock();
        if change(&mut inner) {
            lobby_changed(&self.shared, &mut inner);
        }
    }

    /// Replace faction, team, and controller for `slot_idx`.
    ///
    /// A non-human controller drops that seat's rejoin token, and a guest who sat there is told
    /// and let go. Tokens for humans are minted when the player connects, so an empty or
    /// placeholder seat stays claimable.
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
            let moved = slot.team != team || controller == SlotController::Empty;
            slot.faction_code = faction_code;
            slot.team = team;
            if controller != SlotController::TacticalAi {
                slot.ai_persona.clear();
            }
            if !keep_token {
                slot.ready = false;
                slot.commanders.clear();
                slot.bulletins.clear();
            }
            slot.controller = controller;
            if moved || !keep_token {
                inner.drop_pick(player_id);
            }
            if !keep_token {
                inner.tokens.remove(&player_id);
                inner.let_go(player_id, reject::SEAT_TAKEN);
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
    /// builds (their worlds would drift apart) and unless it is Allies against Axis
    /// ([`MatchLobbyConfig::army_conflict`]).
    ///
    /// Nobody is asked: this is for a start that is due. The Start button is
    /// [`Self::begin_start`].
    pub fn start_match(&self) -> Result<(), String> {
        let mut inner = self.shared.lock();
        inner.may_start()?;
        launch(&self.shared, &mut inner);
        Ok(())
    }

    /// The hosting player pressed Start. Refused like [`Self::start_match`]. Alone in the lobby
    /// the match starts at once; with two or more people in it a countdown begins
    /// ([`MatchLobbyConfig::launch_countdown_ms`], sent to everybody each second), at whose end
    /// the match starts by itself ([`HostEvent::MatchStarted`]).
    ///
    /// Until then any player may call it off ([`Self::cancel_start`],
    /// [`ClientMsg::CancelStart`]). So does a player who leaves or changes teams, another map,
    /// and a change that would have the start refused. Pressing Start again changes nothing.
    ///
    /// In a lobby whose match was started before this is the rematch, which starts at once.
    pub fn begin_start(&self) -> Result<(), String> {
        let mut inner = self.shared.lock();
        if inner.countdown.is_some() {
            return Ok(());
        }
        inner.may_start()?;
        let players = inner.attendees();
        if inner.lobby.started || players.len() < MIN_PLAYERS || inner.countdown_ms == 0 {
            launch(&self.shared, &mut inner);
            return Ok(());
        }
        let now_ms = self.shared.now_ms();
        let countdown = StartCountdown::new(now_ms, inner.countdown_ms, &inner.lobby.map_path, players);
        inner.lobby.launch_countdown_ms = Some(countdown.left_ms(now_ms));
        inner.countdown = Some(countdown);
        lobby_changed(&self.shared, &mut inner);
        Ok(())
    }

    /// Call off the start that is being counted down to, in the name of the player in seat
    /// `player_id`: everybody reads who it was, the hosting player as
    /// [`HostEvent::StartCancelled`]. Returns whether there was a countdown.
    pub fn cancel_start(&self, player_id: u8) -> bool {
        let mut inner = self.shared.lock();
        let cancelled = cancel_start(&self.shared, &mut inner, player_id);
        if cancelled {
            lobby_changed(&self.shared, &mut inner);
        }
        cancelled
    }

    /// How long [`Self::begin_start`] counts down, from the next start on. The default is
    /// [`START_COUNTDOWN_MS`](crate::START_COUNTDOWN_MS); with `0` every match starts at once.
    pub fn set_start_countdown_ms(&self, length_ms: u32) {
        self.shared.lock().countdown_ms = length_ms;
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
            inner.history_bytes += json_len(&bundle) + 1;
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

    /// The seats of the players who came in over the network and are here now.
    pub fn guests(&self) -> Vec<LobbySlot> {
        let inner = self.shared.lock();
        let here = |slot: &&LobbySlot| inner.conns.iter().any(|conn| conn.player_id == Some(slot.player_id));
        inner.lobby.slots.iter().filter(here).cloned().collect()
    }

    /// Tell the guest in seat `player_id` that this match goes on in `room`, where their game
    /// follows by itself ([`ServerMsg::MovedToServer`]); the seat is free once they have left.
    /// Returns whether they were told: not once a match was started here, and nobody on another
    /// build, whose game could not read it.
    pub fn lead_to_server(&self, player_id: u8, room: &ServerRoomCode) -> bool {
        let Ok(room) = room.encode() else { return false };
        let inner = self.shared.lock();
        let seat = inner.lobby.slots.iter().find(|slot| slot.player_id == player_id);
        let reads_it = seat.is_some_and(|seat| poz2_version::builds_match(&seat.client_version, &poz2_version::wire_version()));
        let guest = inner.conns.iter().find(|conn| conn.player_id == Some(player_id));
        let told = guest.filter(|_| reads_it && !inner.lobby.started && inner.countdown.is_none());
        if let Some(conn) = told {
            deliver(&conn.outbox, ServerMsg::MovedToServer { room });
        }
        told.is_some()
    }

    /// Send the guest in seat `player_id` out of the lobby, who reads `why`.
    pub fn turn_away(&self, player_id: u8, why: &str) {
        let mut inner = self.shared.lock();
        let guest = inner.conns.iter().find(|conn| conn.player_id == Some(player_id)).map(|conn| conn.id);
        if let Some(conn_id) = guest {
            inner.send_to(conn_id, ServerMsg::Error { message: why.to_string() });
            hang_up(&self.shared, &mut inner, conn_id);
        }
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
            deliver(&conn.outbox, ServerMsg::Error { message: reject::ROOM_CLOSED.into() });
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

/// Start the match for everybody. Whether it may start is settled ([`Inner::may_start`]).
fn launch(shared: &Shared, inner: &mut Inner) {
    inner.end_countdown();
    inner.lobby.started = true;
    inner.sim_seats = inner.lobby.sim_seats();
    inner.left.clear();
    inner.settle_starts();
    // A match starts with an empty tape, whatever was played on this host before.
    inner.pending.clear();
    inner.pending_bytes.clear();
    inner.history.clear();
    inner.history_bytes = 0;
    inner.current_tick = 0;
    inner.resync.clear();
    let _ = shared.events.send(HostEvent::MatchStarted);
    inner.broadcast(ServerMsg::MatchStarted { lobby: inner.lobby.clone() });
}

/// Move the countdown on: tell everybody about the next second, or start the match.
fn run_countdown(shared: &Shared) {
    let mut inner = shared.lock();
    let inner = &mut *inner;
    let Some(left_ms) = inner.countdown.as_ref().map(|countdown| countdown.left_ms(shared.now_ms())) else {
        return;
    };
    if left_ms == 0 {
        // Every change to the lobby went through `lobby_changed`, so it may still start.
        launch(shared, inner);
    } else if inner.lobby.launch_countdown_ms != Some(left_ms) {
        inner.lobby.launch_countdown_ms = Some(left_ms);
        lobby_changed(shared, inner);
    }
}

/// The start is off: say why, to the hosting player and to every guest. The caller sends the
/// lobby after it.
fn call_off_start(shared: &Shared, inner: &mut Inner, message: String) {
    inner.end_countdown();
    inner.broadcast(ServerMsg::Error { message: message.clone() });
    let _ = shared.events.send(HostEvent::StartCancelled { message });
}

/// Seat `player_id` wants no start. Returns whether one was being counted down to.
fn cancel_start(shared: &Shared, inner: &mut Inner, player_id: u8) -> bool {
    let name = inner.attendees().into_iter().find(|player| player.seat == player_id).map(|player| player.name);
    match name {
        Some(name) if inner.countdown.is_some() => {
            call_off_start(shared, inner, cancelled_by(&name));
            true
        }
        _ => false,
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    while !shared.stop.load(Ordering::SeqCst) {
        run_countdown(&shared);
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
    if shared.lock().conns.len() >= MAX_CONNS {
        turn_away(&stream, &NetMessage::Server(ServerMsg::Error { message: reject::HOST_BUSY.into() }));
        anyhow::bail!("{MAX_CONNS} connections are open already");
    }
    let outbox = Outbox::new(stream);
    let conn_id = {
        // Only this thread adds connections, so there is still room.
        let mut inner = shared.lock();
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
    let mut throttle = Throttle::new(UNITS_PER_SEC, UNITS_AT_ONCE, opened);
    let gone = || {
        shared.stop.load(Ordering::SeqCst) || shared.lock().outbox(conn_id).is_none_or(|outbox| outbox.is_dead())
    };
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
            reply_err(&shared, conn_id, reject::NO_HELLO);
            break;
        }
        if last_turn.elapsed() >= Duration::from_secs(2) {
            // This machine slept, not the client.
            heard = heard.map(|_| Instant::now());
        }
        last_turn = Instant::now();
        if heard.is_some_and(|at| at.elapsed() >= SILENCE) {
            reply_err(&shared, conn_id, reject::SILENT);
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
                            hold_back(throttle.spend(price(&msg, frame.len()), Instant::now()), gone);
                            if heard.is_some()
                                || (matches!(msg, ClientMsg::Ping { .. }) && shared.lock().lobby.started)
                            {
                                heard = Some(Instant::now());
                            }
                            handle_client(&shared, conn_id, msg);
                        }
                        // A session player's or server browser's hello: this is no such host.
                        Ok(
                            NetMessage::Server(_)
                            | NetMessage::Resync(_)
                            | NetMessage::Session(_)
                            | NetMessage::Directory(_),
                        ) => {
                            reply_err(&shared, conn_id, "expected a client message: this is a LAN or P2P room");
                            if !joined {
                                fatal = true;
                                break;
                            }
                        }
                        Err(_) => {
                            reply_err(&shared, conn_id, reject::unreadable());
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

/// What `msg` of `bytes` costs a guest of its [`UNITS_PER_SEC`]: by what the host has to do for
/// it, and by what it keeps or passes on to everybody.
fn price(msg: &ClientMsg, bytes: usize) -> u32 {
    let size = u32::try_from(bytes / 16).unwrap_or(u32::MAX);
    let units = match msg {
        ClientMsg::Ping { .. } | ClientMsg::StateHash { .. } | ClientMsg::ResyncAck { .. } => size,
        ClientMsg::SubmitCommands { .. } => size.saturating_add(10),
        // The host has to make a copy of its whole world.
        ClientMsg::RequestResync => UNITS_PER_SEC,
        _ => size.saturating_add(100),
    };
    units.clamp(1, UNITS_AT_ONCE / 2)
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
        ClientMsg::SwitchTeam => own_seat(shared, conn_id, |inner, seat| switch_team(inner, seat).map(|()| true)),
        ClientMsg::CancelStart => {
            own_seat(shared, conn_id, |inner, seat| Ok(cancel_start(shared, inner, seat)));
        }
        ClientMsg::ClaimStartSpot { spot_index } => {
            own_seat(shared, conn_id, |inner, seat| claim_start(inner, seat, spot_index).map(|()| true));
        }
        ClientMsg::SetLoadout { commanders, bulletins } => {
            own_seat(shared, conn_id, |inner, seat| set_loadout(inner, seat, &commanders, &bulletins));
        }
        ClientMsg::Chat { text, team_only } => handle_chat(shared, conn_id, &text, team_only),
        ClientMsg::SubmitCommands {
            player_id,
            commands,
        } => handle_commands(shared, conn_id, player_id, commands),
        ClientMsg::StateHash { tick, hash } => {
            let mut inner = shared.lock();
            if let Some(seat) = inner.seat_of(conn_id).filter(|_| inner.lobby.started) {
                desync::state_hash(shared, &mut inner, seat, tick, hash);
            }
        }
        ClientMsg::RequestResync => {
            own_seat(shared, conn_id, |inner, seat| desync::request(shared, inner, seat).map(|()| false));
        }
        ClientMsg::ResyncAck { tick, state_hash } => {
            let mut inner = shared.lock();
            if let Some(seat) = inner.seat_of(conn_id) {
                desync::acknowledge(shared, &mut inner, seat, tick, state_hash);
            }
        }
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
    let setup_conflict = inner.lobby.setup_conflict(&mods, stats_hash);
    if already.is_some() {
        inner.send_to(conn_id, ServerMsg::Error { message: "already joined this match".into() });
        return;
    }
    // A player who left this lobby holds no seat any more: they join it like anybody else.
    let old_seat = rejoin_token.as_ref().filter(|_| !inner.lobby.started).and_then(|token| inner.left.get(token).copied());
    let preferred_slot = old_seat.or(preferred_slot);
    let rejoin_token = rejoin_token.filter(|token| !token.is_empty() && old_seat.is_none());
    let refused = if let Some(token) = rejoin_token {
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
                } else if inner.lobby.started && inner.history_bytes > MAX_CATCH_UP_BYTES {
                    reject::TOO_LONG.to_string()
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
    inner.refuse(conn_id, refused);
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
    // The newest connection of a player counts. The one it replaces has to hear why: a client
    // that only sees its line go dead comes back, pushes this one out, and the two never stop.
    inner.let_go(player_id, reject::SUPERSEDED);
    // Whoever comes back builds the match anew.
    desync::left(shared, inner, player_id);

    if let Some(slot) = inner
        .lobby
        .slots
        .iter_mut()
        .find(|slot| slot.player_id == player_id)
    {
        slot.client_version = client_version;
        slot.ai_persona.clear();
        slot.ready = false;
        if !rejoined {
            slot.commanders.clear();
            slot.bulletins.clear();
        }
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
    inner.broadcast(ServerMsg::PlayerStatus {
        player_id,
        name: slot_name,
        connected: true,
    });
    lobby_changed(shared, inner);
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
    let team_now = inner.lobby.slots.iter().find(|slot| slot.player_id == player_id).map(|slot| slot.team);
    let refused = if inner.seat_of(conn_id) != Some(player_id) {
        "slot update rejected: not your player".to_string()
    } else if inner.lobby.started {
        "slot update rejected: match already started".to_string()
    } else if team.is_some_and(|team| team > 1) {
        "slot update rejected: no such team".to_string()
    } else if team_now.is_none() {
        "slot update rejected: unknown player".to_string()
    } else if let Some(Err(why)) = team.filter(|_| team != team_now).map(|_| switch_team(inner, player_id)) {
        why
    } else {
        if let Some(slot) = inner.lobby.slots.iter_mut().find(|slot| slot.player_id == player_id) {
            if let Some(faction_code) = faction_code {
                let faction_code = clean_label(&faction_code, 32);
                if slot.faction_code != faction_code {
                    // Another army brings other commanders and bulletins.
                    slot.commanders.clear();
                    slot.bulletins.clear();
                }
                slot.faction_code = faction_code;
            }
            if let Some(ready) = ready {
                slot.ready = ready;
            }
        }
        lobby_changed(shared, inner);
        return;
    };
    inner.send_to(conn_id, ServerMsg::Error { message: refused });
}

/// The lobby is another one now: tell the game and, at once, every player in the room. A start
/// that is being counted down to is called off when it was for another match than this.
fn lobby_changed(shared: &Shared, inner: &mut Inner) {
    if inner.countdown.is_some() {
        let players = inner.attendees();
        let conflict = inner.start_conflict();
        let map = &inner.lobby.map_path;
        let broken = inner.countdown.as_mut().and_then(|countdown| countdown.broken_by(map, players, conflict));
        if let Some(message) = broken {
            call_off_start(shared, inner, message);
        }
    }
    let _ = shared.events.send(HostEvent::LobbyUpdated);
    inner.broadcast_lobby();
}

/// Let `change` work on the seat of this connection. It says whether the lobby changed, or why
/// not, which only this player hears.
fn own_seat(shared: &Shared, conn_id: u64, change: impl FnOnce(&mut Inner, u8) -> Result<bool, String>) {
    let mut inner = shared.lock();
    let done = match inner.seat_of(conn_id) {
        Some(seat) => change(&mut inner, seat),
        None => Err("join the lobby first".to_string()),
    };
    match done {
        Ok(true) => lobby_changed(shared, &mut inner),
        Ok(false) => {}
        Err(message) => inner.send_to(conn_id, ServerMsg::Error { message }),
    }
}

/// Exchange the player in seat `player_id` with an open seat of the other team, or else with a
/// CPU player there. Every place in the slot list keeps its team; the occupants move, with their
/// ids, so connections, tokens and names stay theirs.
fn switch_team(inner: &mut Inner, player_id: u8) -> Result<(), String> {
    if inner.lobby.started {
        return Err("teams are locked once the match starts".into());
    }
    let slots = &inner.lobby.slots;
    let human = |slot: &&LobbySlot| slot.player_id == player_id && matches!(slot.controller, SlotController::Human { .. });
    let (from, team) = slots
        .iter()
        .enumerate()
        .find_map(|(at, slot)| human(&slot).then_some((at, slot.team)))
        .ok_or("no player sits in that seat")?;
    let elsewhere = |open: bool| {
        slots.iter().position(|slot| {
            slot.team != team
                && if open {
                    slot_is_open(slot, &inner.tokens)
                } else {
                    matches!(slot.controller, SlotController::TacticalAi | SlotController::LlmAi { .. })
                }
        })
    };
    let to = elsewhere(true).or_else(|| elsewhere(false)).ok_or("the other team is full")?;
    let other = slots[to].player_id;
    let slots = &mut inner.lobby.slots;
    let (team, new_team) = (slots[from].team, slots[to].team);
    slots.swap(from, to);
    slots[from].team = team;
    slots[to].team = new_team;
    slots[to].ready = false;

    // Both teams' sides as everybody else has them; the newcomers fit in.
    let sides = {
        let rest = slots.iter().enumerate().filter(|(at, slot)| {
            *at != from && *at != to && slot.controller != SlotController::Empty
        });
        let rest: Vec<(u8, &str)> = rest.map(|(_, slot)| (slot.team, slot.faction_code.as_str())).collect();
        [team, new_team].map(|team| team_is_allied(rest.iter().copied(), team, 0))
    };
    for (at, allied) in [(from, sides[0]), (to, sides[1])] {
        let slot = &mut slots[at];
        let army = army_for_side(&slot.faction_code, allied);
        if army != slot.faction_code {
            slot.faction_code = army;
            slot.commanders.clear();
            slot.bulletins.clear();
            slot.ai_persona.clear();
        }
    }
    inner.drop_pick(player_id);
    inner.drop_pick(other);
    // These count sim players, and the order of the seats is another one now.
    if !inner.lobby.rules.team_start_assignments.is_empty() {
        inner.lobby.rules.team_start_pick = true;
        inner.lobby.rules.team_start_assignments.clear();
    }
    Ok(())
}

/// Give seat `player_id` the start `spot_index` of its team's side, or free it when the seat
/// holds it already. One owner each: a teammate's claim stands.
fn claim_start(inner: &mut Inner, player_id: u8, spot_index: usize) -> Result<(), String> {
    let lobby = &mut inner.lobby;
    if lobby.started {
        return Err("start spots are locked once the match starts".into());
    }
    if !lobby.rules.is_team_pick() {
        return Err("this lobby does not use Team Pick starts".into());
    }
    if spot_index >= lobby.starts_per_team() {
        return Err("no such start on your side".into());
    }
    let team_of = |seat: u8| lobby.slots.iter().find(|slot| slot.player_id == seat).map(|slot| slot.team);
    let team = team_of(player_id).ok_or("no player sits in that seat")?;
    let holder = lobby.start_picks.iter().find(|(seat, spot)| *spot == spot_index && team_of(*seat) == Some(team));
    match holder.map(|(seat, _)| *seat) {
        Some(seat) if seat != player_id => return Err("a teammate already claimed that start".into()),
        Some(_) => lobby.start_picks.retain(|(seat, _)| *seat != player_id),
        None => {
            lobby.start_picks.retain(|(seat, _)| *seat != player_id);
            lobby.start_picks.push((player_id, spot_index));
            lobby.start_picks.sort_unstable();
        }
    }
    Ok(())
}

/// Whether the seat's loadout is another one now.
fn set_loadout(inner: &mut Inner, player_id: u8, commanders: &[u32], bulletins: &[u32]) -> Result<bool, String> {
    if inner.lobby.started {
        return Err("loadouts are locked once the match starts".into());
    }
    let slot = inner.lobby.slots.iter_mut().find(|slot| slot.player_id == player_id).ok_or("no such seat")?;
    let new = (clean_picks(commanders), clean_picks(bulletins));
    let changed = (&slot.commanders, &slot.bulletins) != (&new.0, &new.1);
    (slot.commanders, slot.bulletins) = new;
    Ok(changed)
}

fn handle_chat(shared: &Shared, conn_id: u64, text: &str, team_only: bool) {
    let now_ms = shared.now_ms();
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
    hang_up(shared, &mut shared.lock(), conn_id);
}

/// Close a connection. The seat of a running match waits for its player.
fn hang_up(shared: &Shared, inner: &mut Inner, conn_id: u64) {
    let Some(pos) = inner.conns.iter().position(|conn| conn.id == conn_id) else {
        return;
    };
    let conn = inner.conns.remove(pos);
    // The reason for closing, if any, is still on its way.
    conn.outbox.finish(CLOSE_GRACE);
    let Some(player_id) = conn.player_id else {
        return;
    };
    if inner.lobby.started {
        // The army fights on, and its seat waits for the player.
        if let Some(slot) = inner.lobby.slots.iter_mut().find(|slot| slot.player_id == player_id)
            && let SlotController::Human { connected, .. } = &mut slot.controller
        {
            *connected = false;
            slot.ready = false;
        }
    } else {
        inner.free_seat(player_id);
    }
    inner.drop_pick(player_id);
    desync::left(shared, inner, player_id);
    let name = conn.name;
    let _ = shared.events.send(HostEvent::PlayerDisconnected { player_id, name: name.clone() });
    inner.broadcast(ServerMsg::PlayerStatus {
        player_id,
        name,
        connected: false,
    });
    lobby_changed(shared, inner);
}

fn reply_err(shared: &Shared, conn_id: u64, message: impl Into<String>) {
    let message = message.into();
    shared.lock().send_to(conn_id, ServerMsg::Error { message });
}

fn deliver(outbox: &Outbox, msg: ServerMsg) {
    deliver_frame(outbox, &NetMessage::Server(msg));
}

fn deliver_frame(outbox: &Outbox, frame: &NetMessage) {
    if let Ok(payload) = to_payload(frame) {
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

    /// Tell a connection that asked to join why it may not, and close it once that is through.
    /// Left open, its player would sit in front of a lobby that never comes.
    fn refuse(&mut self, conn_id: u64, message: String) {
        if let Some(at) = self.conns.iter().position(|conn| conn.id == conn_id) {
            let conn = self.conns.remove(at);
            deliver(&conn.outbox, ServerMsg::Error { message });
            conn.outbox.finish(CLOSE_GRACE);
        }
    }

    /// Close the connection that holds seat `player_id`, if there is one, saying why. The seat
    /// itself is the caller's business.
    fn let_go(&mut self, player_id: u8, message: &str) {
        if let Some(conn_id) = self.conns.iter().find(|conn| conn.player_id == Some(player_id)).map(|conn| conn.id) {
            self.refuse(conn_id, message.to_string());
        }
    }

    /// The guest in seat `player_id` left the lobby: the seat is open at once, or the match would
    /// start with an army nobody plays. Every other seat keeps its number, team and army.
    fn free_seat(&mut self, player_id: u8) {
        if let Some(token) = self.tokens.remove(&player_id) {
            self.left.insert(token, player_id);
            while self.left.len() > MAX_LEFT {
                self.left.pop_first();
            }
        }
        let Some(slot) = self.lobby.slots.iter_mut().find(|slot| slot.player_id == player_id) else {
            return;
        };
        slot.controller = SlotController::Empty;
        slot.ready = false;
        slot.client_version.clear();
        slot.commanders.clear();
        slot.bulletins.clear();
    }

    /// The seat is played at this machine: `Err` when a guest holds it, or nobody.
    fn check_local(&self, player_id: u8) -> Result<(), String> {
        let slot = self.lobby.slots.iter().find(|slot| slot.player_id == player_id).ok_or("no such seat")?;
        let guest = self.tokens.contains_key(&player_id)
            || matches!(slot.controller, SlotController::Human { connected: false, .. });
        match slot.controller {
            SlotController::Empty => Err("nobody sits in that seat".into()),
            _ if guest => Err("that seat belongs to another player".into()),
            _ => Ok(()),
        }
    }

    fn start_conflict(&self) -> Option<String> {
        self.lobby.build_conflict().or_else(|| self.lobby.army_conflict())
    }

    /// Why the match cannot start, which every client is told too.
    fn may_start(&self) -> Result<(), String> {
        let Some(message) = self.start_conflict() else {
            return Ok(());
        };
        self.broadcast(ServerMsg::Error { message: message.clone() });
        Err(message)
    }

    /// The people in the lobby, at this machine and elsewhere.
    fn attendees(&self) -> Vec<Attendee> {
        let slots = self.lobby.slots.iter();
        slots
            .filter_map(|slot| match &slot.controller {
                SlotController::Human { name, connected: true } => Some(Attendee {
                    seat: slot.player_id,
                    name: fallback_name(name, slot.player_id),
                    team: slot.team,
                }),
                _ => None,
            })
            .collect()
    }

    fn end_countdown(&mut self) {
        self.countdown = None;
        self.lobby.launch_countdown_ms = None;
    }

    fn drop_pick(&mut self, player_id: u8) {
        self.lobby.start_picks.retain(|(seat, _)| *seat != player_id);
    }

    /// Turn the claimed starts into the assignments the sim reads. A claim beats what the
    /// host's rules say about the same player or the same start.
    fn settle_starts(&mut self) {
        let picks = std::mem::take(&mut self.lobby.start_picks);
        if picks.is_empty() || !self.lobby.rules.is_team_pick() {
            return;
        }
        let team_of = |sim: usize| {
            let seat = self.sim_seats.get(sim)?;
            self.lobby.slots.iter().find(|slot| slot.player_id == *seat).map(|slot| slot.team)
        };
        let claimed: Vec<(u8, usize)> = picks
            .iter()
            .filter_map(|(seat, spot)| {
                let sim = self.sim_seats.iter().position(|id| id == seat)?;
                Some((sim as u8, *spot))
            })
            .collect();
        let mut all: Vec<(u8, usize)> = self.lobby.rules.team_start_assignments.clone();
        all.retain(|(sim, spot)| {
            claimed.iter().all(|(other, taken)| {
                other != sim && (taken != spot || team_of(usize::from(*other)) != team_of(usize::from(*sim)))
            })
        });
        all.extend(claimed);
        all.sort_unstable();
        self.lobby.rules.team_start_assignments = all;
    }

    fn send_to(&self, conn_id: u64, msg: ServerMsg) {
        if let Some(conn) = self.conns.iter().find(|conn| conn.id == conn_id) {
            deliver(&conn.outbox, msg);
        }
    }

    /// Send to everyone who has joined. A connection that has not said `Hello` yet gets no
    /// broadcasts: a tick sealed before its catch-up is in the catch-up's history already.
    fn broadcast(&self, msg: ServerMsg) {
        self.broadcast_frame(&NetMessage::Server(msg));
    }

    fn broadcast_frame(&self, frame: &NetMessage) {
        let Ok(payload) = to_payload(frame) else {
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
    /// enemy human factions and loadouts stay secret from the other team; from then on every
    /// world needs them all.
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
            lobby.start_picks.retain(|(seat, _)| own.is_some() && team_of(*seat) == own);
            for slot in &mut lobby.slots {
                if own != Some(slot.team) {
                    slot.commanders.clear();
                    slot.bulletins.clear();
                }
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
            inner.let_go(slot.player_id, reject::SEAT_TAKEN);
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
            commanders: Vec::new(),
            bulletins: Vec::new(),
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
