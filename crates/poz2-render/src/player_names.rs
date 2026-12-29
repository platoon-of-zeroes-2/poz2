//! The name everybody sees a player by, and who really plays that army.
//!
//! An army whose player handed it to the AI Copilot and one whose player lost the connection
//! look the same to the simulation: the AI commands both. The difference is on the network, so
//! this module keeps each seat's connection up to date during a match and turns the two together
//! into one tag behind the name. Every list, card and message asks here.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use poz2_net::{MatchLobbyConfig, SlotController};
use poz2_sim::PlayerId;

use crate::chat_ping::{ChatState, mute_key};
use crate::lobby::{LobbyState, NetMode};
use crate::observer_hud::{ObserverHud, ReplayNames, ViewerMode, viewer_seat_name};
use crate::postgame::{PostgameState, clip_chars};
use crate::{SessionPeerBridge, SimResource};

/// Who commands the army of a seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SeatPilot {
    /// Its own player, or the computer the seat was set up with.
    #[default]
    Own,
    /// The player is there and has the AI play for them.
    Copilot,
    /// The player's connection is gone and the AI plays on.
    DroppedAi,
    /// The player's connection is gone and nobody commands the army, at least not yet.
    Dropped,
    /// A replay in which the AI plays for a person. The file does not say whether they were there.
    RecordedAi,
}

impl SeatPilot {
    /// Of player `index`. `replay` is what the watched recording says about its seats.
    pub fn of(sim: &SimResource, index: usize, replay: Option<&ReplayNames>) -> Self {
        let Some(player) = sim.world.players.get(index) else {
            return Self::Own;
        };
        let ai = sim.world.is_ai_takeover(player.id);
        if let Some(saved) = replay {
            return if ai && !saved.is_computer(index) { Self::RecordedAi } else { Self::Own };
        }
        match sim.slot_controllers.get(index) {
            Some(SlotController::Human { connected, .. }) => match (*connected, ai) {
                (true, false) => Self::Own,
                (true, true) => Self::Copilot,
                (false, true) => Self::DroppedAi,
                (false, false) => Self::Dropped,
            },
            // A server hands its computers their armies with the same command.
            _ => Self::Own,
        }
    }

    /// The words behind the name; none for a seat played as it was set up.
    pub fn tag(self) -> &'static str {
        match self {
            Self::Own => "",
            Self::Copilot => "(AI Copilot)",
            Self::DroppedAi => "(Dropped - AI)",
            Self::Dropped => "(Dropped)",
            Self::RecordedAi => "(AI)",
        }
    }

    /// Blue for a player who is there, orange for one who is not.
    pub fn color(self) -> Color {
        match self {
            Self::Own | Self::Copilot | Self::RecordedAi => Color::srgb(0.50, 0.80, 0.96),
            Self::DroppedAi | Self::Dropped => Color::srgb(0.98, 0.60, 0.28),
        }
    }
}

/// A player's name with the tag that belongs behind it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerName {
    pub name: String,
    pub pilot: SeatPilot,
}

impl PlayerName {
    /// Of player `index`: a person by their name, a computer by its general's or its number.
    pub fn of(sim: &SimResource, index: usize, replay: Option<&ReplayNames>) -> Self {
        Self { name: viewer_seat_name(sim, index, replay), pilot: SeatPilot::of(sim, index, replay) }
    }

    /// `Anna`, `Anna (AI Copilot)` or `Anna (Dropped - AI)`.
    pub fn text(&self) -> String {
        self.fitted(usize::MAX)
    }

    /// [`Self::text`] in at most `max` characters. The name gives way, never the tag.
    pub fn fitted(&self, max: usize) -> String {
        match self.pilot.tag() {
            "" => clip_chars(&self.name, max),
            tag => {
                let room = max.saturating_sub(tag.chars().count() + 1).max(1);
                format!("{} {tag}", clip_chars(&self.name, room))
            }
        }
    }
}

/// Who commands the army of the person called `name` in the match that runs.
pub fn pilot_of_person(sim: &SimResource, name: &str) -> SeatPilot {
    let theirs = |c: &SlotController| matches!(c, SlotController::Human { name: n, .. } if mute_key(n) == mute_key(name));
    sim.slot_controllers.iter().position(theirs).map_or(SeatPilot::Own, |index| SeatPilot::of(sim, index, None))
}

/// What a system needs besides the match to name its players: whether a replay runs, and whose.
#[derive(SystemParam)]
pub struct NameSource<'w> {
    hud: Option<Res<'w, ObserverHud>>,
    saved: Option<Res<'w, ReplayNames>>,
}

impl NameSource<'_> {
    pub fn replay(&self) -> Option<&ReplayNames> {
        let watching = self.hud.as_deref().is_some_and(|hud| hud.mode == ViewerMode::Replay);
        self.saved.as_deref().filter(|_| watching)
    }

    /// Whether the person at this screen has a seat in the match, and does not just watch it.
    fn plays(&self) -> bool {
        self.hud.as_deref().is_none_or(|hud| hud.mode == ViewerMode::Player)
    }

    pub fn of(&self, sim: &SimResource, player: PlayerId) -> PlayerName {
        PlayerName::of(sim, usize::from(player), self.replay())
    }

    /// Whose a unit is, for its card: the player's name, and how good a computer is.
    /// A recording does not keep that.
    pub fn owner_line(&self, sim: &SimResource, player: PlayerId) -> String {
        let index = usize::from(player);
        let name = self.of(sim, player).text();
        let computer = matches!(sim.slot_controllers.get(index), Some(SlotController::TacticalAi));
        match sim.ais.get(index).filter(|_| computer && self.replay().is_none()) {
            Some(ai) => format!("{name} (AI level {})", ai.level().get()),
            None => name,
        }
    }
}

// ---------------------------------------------------------------------------------------
// Who is still connected
// ---------------------------------------------------------------------------------------

/// Take over from a LAN match's lobby who is on the line. Its occupied seats are the players of
/// the match, in order; a lobby that no longer matches says nothing about them.
pub fn note_lan_lobby(controllers: &mut [SlotController], lobby: &MatchLobbyConfig) {
    let seats: Vec<&SlotController> =
        lobby.slots.iter().map(|s| &s.controller).filter(|c| **c != SlotController::Empty).collect();
    if seats.len() != controllers.len() {
        return;
    }
    for (index, seat) in seats.iter().enumerate() {
        if let SlotController::Human { connected, .. } = seat {
            note_connection(controllers, index, *connected);
        }
    }
}

fn note_connection(controllers: &mut [SlotController], index: usize, now: bool) {
    if let Some(SlotController::Human { connected, .. }) = controllers.get_mut(index) {
        *connected = now;
    }
}

/// Keep the match's seats up to date with who is connected: the host of a LAN match reads its own
/// lobby, a player on a session server that server's. A LAN guest hears it from the host, in
/// `step_simulation`.
pub fn track_connections(
    mut sim: ResMut<SimResource>,
    bridge: Option<Res<SessionPeerBridge>>,
    postgame: Option<Res<PostgameState>>,
) {
    // Once it is decided everybody goes their own way, and has dropped out of nothing.
    if sim.world.winner_team.is_some() && !postgame.is_some_and(|p| p.dismissed_banner) {
        return;
    }
    let mut seats = sim.slot_controllers.clone();
    if let Some(bridge) = bridge.filter(|b| b.is_attached()) {
        for (index, there) in bridge.seats_on_the_line() {
            note_connection(&mut seats, usize::from(index), there);
        }
    } else if let NetMode::Host(host) = &sim.active_net {
        note_lan_lobby(&mut seats, &host.lobby());
    }
    if seats != sim.slot_controllers {
        sim.slot_controllers = seats;
    }
}

// ---------------------------------------------------------------------------------------
// Telling everybody
// ---------------------------------------------------------------------------------------

/// The match note for a seat that went from one pilot to another.
pub fn pilot_note(name: &PlayerName, before: SeatPilot) -> Option<String> {
    use SeatPilot::*;
    let news = match (before, name.pilot) {
        (a, b) if a == b => return None,
        (_, Copilot) => "the AI commands this army.",
        (_, DroppedAi) => "connection lost, the AI commands this army until they return.",
        (_, Dropped) => "connection lost.",
        (DroppedAi | Dropped, _) => "back in the match.",
        (_, Own | RecordedAi) => "back in command of this army.",
    };
    Some(format!("{}: {news}", name.text()))
}

/// Say in the chat when another player's army changes hands. The player's own buttons answer
/// for their own army, and a replay is not news. A spectator has no army and hears of all.
pub fn announce_pilots(
    sim: Res<SimResource>,
    names: NameSource,
    lobby: Option<Res<LobbyState>>,
    mut chat: ResMut<ChatState>,
    mut last: Local<(u64, Vec<SeatPilot>)>,
) {
    // While the next match is read the old one is still here, and no longer news.
    if names.replay().is_some() || lobby.is_some_and(|l| l.hides_the_battlefield()) {
        last.1.clear();
        return;
    }
    let now: Vec<PlayerName> =
        (0..sim.world.players.len()).map(|i| PlayerName::of(&sim, i, None)).collect();
    // A new match begins with whatever it begins with, but nobody has yet been told of a player
    // who was lost while it was read.
    let known = last.0 == sim.world.seed && last.1.len() == now.len();
    let own = names.plays().then_some(usize::from(sim.local_player_id));
    for (index, name) in now.iter().enumerate() {
        let lost = matches!(name.pilot, SeatPilot::Dropped | SeatPilot::DroppedAi);
        let before = if known { last.1[index] } else { SeatPilot::Own };
        if Some(index) != own
            && (known || lost)
            && let Some(note) = pilot_note(name, before)
        {
            chat.push_incoming("SYSTEM".to_string(), note, false);
        }
    }
    if !known || last.1.iter().ne(now.iter().map(|n| &n.pilot)) {
        *last = (sim.world.seed, now.iter().map(|n| n.pilot).collect());
    }
}

#[cfg(test)]
#[path = "player_names_tests.rs"]
mod tests;
