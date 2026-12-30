//! The custom lobbies of a `poz2-server`, all on the port of one [`SessionHub`].
//!
//! There is always one free lobby for whoever comes next, up to a limit: as soon as somebody
//! takes a seat in it, another opens. A lobby that everybody has left closes at once, as its
//! rules and sides were its last host's; a match does so after the grace window, in which its
//! players may still come back, and is archived first if the server keeps replays.

use std::time::{Duration, Instant};

use crate::elo::PrivateEloStore;
use crate::metrics::CUSTOM;
use crate::server::{GameServer, SessionWatch};
use crate::session::{ServerEvent, SessionConfig};
use crate::session_hub::SessionHub;
use crate::session_proto::{SeatStatus, SessionLobby, SessionPhase, room_id_of};

/// See the [module docs](self).
pub struct CustomRooms {
    hub: SessionHub,
    /// The settings every lobby starts with.
    cfg: SessionConfig,
    max: usize,
    rooms: Vec<Room>,
    /// Why no lobby could be opened, so that it is logged once.
    trouble: Option<String>,
}

struct Room {
    server: GameServer,
    /// Somebody has been here.
    used: bool,
    /// Since when nobody is here any more.
    empty_since: Option<Instant>,
}

impl CustomRooms {
    /// At most `max` rooms at once, one at least. The first is open when this returns. How many of
    /// them one address may have to itself is up to [`SessionHub::limit_rooms_per_address`].
    pub fn new(hub: SessionHub, cfg: SessionConfig, max: usize) -> anyhow::Result<Self> {
        let mut rooms = Self { hub, cfg, max: max.max(1), rooms: Vec::new(), trouble: None };
        rooms.open()?;
        Ok(rooms)
    }

    fn open(&mut self) -> anyhow::Result<()> {
        let elo = match &self.cfg.data_dir {
            Some(dir) => PrivateEloStore::load_in(dir)?,
            None => PrivateEloStore::in_memory(),
        };
        let server = self.hub.open(self.cfg.clone(), elo)?;
        self.rooms.push(Room { server, used: false, empty_since: None });
        Ok(())
    }

    /// Close the rooms that are done with and open the next free one. Call it a few times a
    /// second; it returns what happened, for the server's log.
    #[must_use]
    pub fn tick(&mut self) -> Vec<String> {
        let mut log = Vec::new();
        let grace = Duration::from_millis(self.cfg.grace_ms);
        let cfg = &self.cfg;
        self.rooms.retain_mut(|room| {
            let id = room_id_of(room.server.session_id());
            for event in room.server.poll_events() {
                room.used |= matches!(event, ServerEvent::PlayerJoined { .. } | ServerEvent::SpectatorJoined { .. });
                if let (ServerEvent::MatchFinished { .. }, Some(metrics)) = (&event, &cfg.metrics) {
                    metrics.match_completed(CUSTOM, room.server.lobby().team_size);
                }
                log.push(format!("room {id}: {}", describe(&event)));
            }
            let lobby = room.server.lobby();
            if !room.used || somebody_is_here(&lobby) {
                room.empty_since = None;
                return true;
            }
            let since = *room.empty_since.get_or_insert_with(Instant::now);
            if lobby.phase != SessionPhase::Lobby && since.elapsed() < grace {
                return true;
            }
            // A finished match has been archived by its session.
            let unfinished = lobby.phase == SessionPhase::InMatch && room.server.current_tick() > 0;
            if let Some(dir) = cfg.data_dir.as_deref().filter(|_| cfg.save_replays && unfinished) {
                log.push(match room.server.save_replay(dir) {
                    Ok(path) => format!("room {id}: replay archived: {}", path.display()),
                    Err(err) => format!("room {id}: replay archive failed: {err:#}"),
                });
            }
            log.push(format!("room {id}: everybody has left, so it closes"));
            false
        });
        if self.rooms.len() < self.max && self.rooms.iter().all(|room| room.used) {
            let trouble = self.open().err().map(|err| format!("no new custom lobby: {err:#}"));
            log.extend(trouble.clone().filter(|_| trouble != self.trouble));
            self.trouble = trouble;
        }
        log
    }

    /// Every room, for the matchmaker's list ([`crate::MatchmakerServer::set_custom_sessions`]).
    pub fn watches(&self) -> Vec<SessionWatch> {
        self.rooms.iter().map(|room| room.server.watch()).collect()
    }
}

fn somebody_is_here(lobby: &SessionLobby) -> bool {
    let playing = lobby.occupied().any(|seat| matches!(seat.status, SeatStatus::Connected | SeatStatus::Resyncing));
    playing || !lobby.spectators.is_empty()
}

/// `event` as a line of the server's log.
fn describe(event: &ServerEvent) -> String {
    match event {
        ServerEvent::PlayerJoined { player_id, name } => format!("join: {name} (seat {player_id})"),
        ServerEvent::PlayerLeft { player_id, name } => format!("left: {name} (seat {player_id})"),
        ServerEvent::PlayerReconnected { player_id, name } => format!("reconnect: {name} (seat {player_id})"),
        ServerEvent::SpectatorJoined { name } => format!("spectator: {name}"),
        ServerEvent::AiTakeover { player_id, enabled } => {
            format!("ai {} seat {player_id}", if *enabled { "takes over" } else { "hands back" })
        }
        ServerEvent::DesyncDetected { tick, player_id, expected, got } => {
            format!("desync: seat {player_id} tick {tick} got {got:016x} expected {expected:016x}")
        }
        ServerEvent::Resynced { player_id, tick, reason } => format!("resynced: {player_id:?} at tick {tick} ({reason:?})"),
        ServerEvent::DraftStarted { mode } => format!("draft started: {mode:?}"),
        ServerEvent::MatchStarted { match_id, map } => {
            format!("match {match_id:016x} started on {}", map.as_deref().unwrap_or("?"))
        }
        ServerEvent::Paused { paused, by } => format!("pause={paused} by seat {by}"),
        ServerEvent::MatchFinished { winning_team } => format!("match finished: team {winning_team} won"),
        ServerEvent::EloUpdated(changes) => format!("elo updated for {} players", changes.len()),
        ServerEvent::ReplaySaved(path) => format!("replay archived: {}", path.display()),
        ServerEvent::Rematch { swap_sides } => format!("rematch (swap sides: {swap_sides})"),
        ServerEvent::AutomatchDodged { dodgers, stayers, .. } => {
            format!("automatch called off by [{}]; still there: [{}]", dodgers.join(", "), stayers.join(", "))
        }
        ServerEvent::Log(line) => line.clone(),
    }
}
