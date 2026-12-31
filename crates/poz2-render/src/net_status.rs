//! What a player sees and hears of their connection.
//!
//! The lobby's ping chip, the join / Ready / match-start chimes, and the checks a LAN guest
//! makes on the host's sealed ticks.

use bevy::prelude::*;
use poz2_net::{MatchLobbyConfig, SessionLobby, SessionPhase, SlotController, TickBundle};
use poz2_sim::SimWorld;

use crate::audio::GameSfx;
use crate::lobby::{LobbyState, NetMode};
use crate::{SessionPeerBridge, SimResource, apply_and_record};

// ---------------------------------------------------------------------------------------
// Ping
// ---------------------------------------------------------------------------------------

/// Below this the line is good (green).
pub const PING_GOOD_MS: u32 = 80;
/// Above this it is bad (red); between the two it is fair (amber).
pub const PING_BAD_MS: u32 = 150;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkHealth {
    Good,
    Fair,
    Bad,
    /// No answer measured yet, or this machine is the host.
    Neutral,
}

impl LinkHealth {
    pub fn of_ping(ms: u32) -> Self {
        match ms {
            0..PING_GOOD_MS => Self::Good,
            PING_GOOD_MS..=PING_BAD_MS => Self::Fair,
            _ => Self::Bad,
        }
    }

    pub fn color(self) -> Color {
        match self {
            Self::Good => Color::srgb(0.45, 0.86, 0.40),
            Self::Fair => Color::srgb(0.98, 0.74, 0.24),
            Self::Bad => Color::srgb(0.97, 0.34, 0.27),
            Self::Neutral => Color::srgb(0.78, 0.80, 0.80),
        }
    }
}

/// How this machine is connected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetLink {
    #[default]
    Offline,
    /// The LAN host, with this many guests on the line.
    Hosting { guests: usize },
    /// A LAN guest or a player on a session server.
    Remote { ping_ms: Option<u32>, connected: bool },
}

impl NetLink {
    /// The chip's text and colour; `None` hides it.
    pub fn chip(self) -> Option<(String, LinkHealth)> {
        Some(match self {
            Self::Offline => return None,
            Self::Hosting { guests } => (format!("HOSTING  {guests} GUEST{}", if guests == 1 { "" } else { "S" }), LinkHealth::Neutral),
            Self::Remote { connected: false, .. } => ("NO CONNECTION".to_string(), LinkHealth::Bad),
            Self::Remote { ping_ms: None, .. } => ("PING  ...".to_string(), LinkHealth::Neutral),
            Self::Remote { ping_ms: Some(ms), .. } => (format!("PING  {} ms", ms.min(9999)), LinkHealth::of_ping(ms)),
        })
    }

    /// The in-match status line's share, next to the frame rate.
    pub fn hud_suffix(self) -> String {
        match self {
            Self::Remote { connected: false, .. } => "  |  NO CONNECTION".to_string(),
            Self::Remote { ping_ms: Some(ms), .. } => format!("  |  {} ms", ms.min(9999)),
            _ => String::new(),
        }
    }

    fn of_net(net: &NetMode) -> Self {
        match net {
            NetMode::Offline => Self::Offline,
            NetMode::Host(host) => {
                let humans = Roster::of_lan(&host.lobby(), false).seats.iter().filter(|s| s.human).count();
                Self::Hosting { guests: humans.saturating_sub(1) }
            }
            NetMode::Client { client, .. } => {
                Self::Remote { ping_ms: client.ping_ms(), connected: client.is_connected() }
            }
        }
    }
}

/// The current link, for the lobby chip and the match HUD.
#[derive(Resource, Debug, Default, PartialEq, Eq)]
pub struct NetStatus {
    pub link: NetLink,
}

// ---------------------------------------------------------------------------------------
// Chimes
// ---------------------------------------------------------------------------------------

/// A lobby event with its own retail sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LobbyChime {
    Joined,
    Left,
    Ready,
    NotReady,
    MatchStart,
}

impl LobbyChime {
    pub const ALL: [Self; 5] = [Self::Joined, Self::Left, Self::Ready, Self::NotReady, Self::MatchStart];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterSeat {
    pub id: u8,
    pub name: String,
    /// A connected person sits here.
    pub human: bool,
    pub ready: bool,
}

/// Who is in the lobby, reduced to what the chimes compare.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Roster {
    /// Tells one lobby from the next: switching lobbies is nobody joining or leaving.
    pub lobby_id: u64,
    pub seats: Vec<RosterSeat>,
    pub started: bool,
}

impl Roster {
    pub fn of_lan(lobby: &MatchLobbyConfig, launching: bool) -> Self {
        let seats = lobby.slots.iter().map(|slot| {
            let name = match &slot.controller {
                SlotController::Human { name, connected: true } => Some(name.clone()),
                _ => None,
            };
            RosterSeat {
                id: slot.player_id,
                human: name.is_some(),
                name: name.unwrap_or_default(),
                ready: slot.ready,
            }
        });
        Self { lobby_id: 0, seats: seats.collect(), started: lobby.started || launching }
    }

    pub fn of_session(lobby: &SessionLobby) -> Self {
        let drafted_ready = |id: u8| lobby.draft.as_ref().is_some_and(|d| d.ready.contains(&id));
        let names = crate::player_names::names_apart(&lobby.seats);
        let seats = lobby.seats.iter().zip(names).map(|(seat, name)| RosterSeat {
            id: seat.player_id,
            name,
            human: seat.status == poz2_net::SeatStatus::Connected,
            ready: seat.ready || drafted_ready(seat.player_id),
        });
        Self {
            lobby_id: lobby.session_id,
            seats: seats.collect(),
            started: lobby.phase == SessionPhase::InMatch,
        }
    }

    /// The sound for going from `before` to `self`. One per update; the most important wins.
    pub fn chime_since(&self, before: &Roster) -> Option<LobbyChime> {
        if self.started != before.started {
            return self.started.then_some(LobbyChime::MatchStart);
        }
        // Reconnects during a match are told in the chat; they are no lobby event.
        if self.started || self.lobby_id != before.lobby_id {
            return None;
        }
        // Seats move when sides are swapped or drafted, so people are matched by name. Two may
        // have the same one and no tag to tell them apart: how many of them are ready counts.
        let humans = |r: &Roster| {
            let mut names: Vec<String> = r.seats.iter().filter(|s| s.human).map(|s| s.name.clone()).collect();
            names.sort();
            names
        };
        let (was, now) = (humans(before), humans(self));
        if was != now {
            return Some(if now.len() >= was.len() { LobbyChime::Joined } else { LobbyChime::Left });
        }
        let ready = |r: &Roster, name: &str| r.seats.iter().filter(|s| s.human && s.name == name && s.ready).count();
        if now.iter().any(|n| ready(self, n) > ready(before, n)) {
            return Some(LobbyChime::Ready);
        }
        now.iter().any(|n| ready(self, n) < ready(before, n)).then_some(LobbyChime::NotReady)
    }
}

/// Keep [`NetStatus`] current and send the lobby's chimes. Runs after the lobby polled its
/// socket and before the launch takes the socket away.
pub fn track_net_status(
    lobby: Res<LobbyState>,
    sim: Res<SimResource>,
    bridge: Res<SessionPeerBridge>,
    mut status: ResMut<NetStatus>,
    mut last: Local<Option<Roster>>,
    mut sfx: MessageWriter<GameSfx>,
) {
    let session = bridge.link_status();
    let link = match session {
        Some((ping_ms, _)) => NetLink::Remote { ping_ms, connected: true },
        // The socket lives in the lobby until the launch moves it into the sim.
        None => match NetLink::of_net(&lobby.net) {
            NetLink::Offline if !lobby.open => NetLink::of_net(&sim.active_net),
            link => link,
        },
    };
    status.set_if_neq(NetStatus { link });

    let launching = lobby.pending_launch.is_some();
    let roster = match session {
        Some((_, session_lobby)) => session_lobby.map(Roster::of_session),
        None => match &lobby.net {
            NetMode::Offline => None,
            NetMode::Host(host) => Some(Roster::of_lan(&host.lobby(), launching)),
            // `assigned_player_id` comes with the Welcome: before it the roster is this
            // machine's own offline lobby.
            NetMode::Client { assigned_player_id, .. } => {
                assigned_player_id.is_some().then(|| Roster::of_lan(&lobby.lobby, launching))
            }
        },
    };
    if let (Some(now), Some(before)) = (roster.as_ref(), last.as_ref())
        && let Some(chime) = now.chime_since(before)
    {
        sfx.write(GameSfx::Lobby(chime));
    }
    if *last != roster {
        *last = roster;
    }
}

// ---------------------------------------------------------------------------------------
// The lobby's chip
// ---------------------------------------------------------------------------------------

#[derive(Component)]
pub struct PingChip;

#[derive(Component)]
pub struct PingChipLamp;

#[derive(Component)]
pub struct PingChipText;

/// The chip at the right end of the lobby's title bar, hidden until there is a connection.
pub fn spawn_ping_chip(parent: &mut ChildSpawnerCommands<'_>) {
    parent
        .spawn((
            PingChip,
            Node {
                display: Display::None,
                height: Val::Px(32.0),
                min_width: Val::Px(136.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::horizontal(Val::Px(12.0)),
                margin: UiRect::right(Val::Px(6.0)),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            BackgroundColor(Color::srgb(0.05, 0.055, 0.06)),
            BorderColor::all(Color::srgb(0.30, 0.31, 0.32)),
        ))
        .with_children(|chip| {
            chip.spawn((
                PingChipLamp,
                Node { width: Val::Px(9.0), height: Val::Px(9.0), flex_shrink: 0.0, border_radius: BorderRadius::MAX, ..default() },
                BackgroundColor(LinkHealth::Neutral.color()),
            ));
            chip.spawn((
                PingChipText,
                Text::new(""),
                TextFont { font_size: FontSize::Px(15.0), ..default() },
                TextColor(LinkHealth::Neutral.color()),
                TextLayout::no_wrap(),
            ));
        });
}

pub fn sync_ping_chip(
    status: Res<NetStatus>,
    mut chips: Query<&mut Node, With<PingChip>>,
    mut lamps: Query<&mut BackgroundColor, With<PingChipLamp>>,
    mut texts: Query<(&mut Text, &mut TextColor), With<PingChipText>>,
) {
    let chip = status.link.chip();
    let display = if chip.is_some() { Display::Flex } else { Display::None };
    for mut node in &mut chips {
        if node.display != display {
            node.display = display;
        }
    }
    let Some((line, health)) = chip else { return };
    for mut lamp in &mut lamps {
        lamp.set_if_neq(BackgroundColor(health.color()));
    }
    for (mut text, mut color) in &mut texts {
        if text.0 != line {
            text.0.clone_from(&line);
        }
        if color.0 != health.color() {
            color.0 = health.color();
        }
    }
}

// ---------------------------------------------------------------------------------------
// The host's ticks on a LAN guest
// ---------------------------------------------------------------------------------------

/// How a guest's world compared with the host's before the orders of a tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickCheck {
    /// The two were the same, or the tick brought no hash to compare.
    pub in_step: bool,
    /// What this world hashed to, if the tick brought a hash: the host wants to know.
    pub own_hash: Option<u64>,
}

/// Apply one sealed LAN tick and step. `before_step` sees the world with the tick's orders
/// applied. Returns how this world compared with the host's, whose hash was taken before the
/// tick's orders.
pub fn apply_lan_bundle(world: &mut SimWorld, bundle: &TickBundle, before_step: impl FnOnce(&SimWorld)) -> TickCheck {
    let own_hash = bundle.host_state_hash.map(|_| world.state_hash());
    let check = TickCheck { in_step: own_hash == bundle.host_state_hash, own_hash };
    for (pid, cmds) in &bundle.player_commands {
        apply_and_record(world, *pid, cmds);
    }
    before_step(world);
    world.step();
    check
}

/// Says each thing that went wrong with a LAN guest's match once.
#[derive(Debug, Default)]
pub struct LanClientHealth {
    last_tick: u64,
    out_of_sync: bool,
    line_lost: bool,
}

impl LanClientHealth {
    /// The chat line for tick `tick`, if its hash is the first that did not match.
    pub fn note_bundle(&mut self, tick: u64, in_step: bool) -> Option<String> {
        // An earlier tick than the last one belongs to another match.
        if tick < self.last_tick {
            *self = Self::default();
        }
        self.last_tick = tick;
        if in_step || self.out_of_sync {
            return None;
        }
        self.out_of_sync = true;
        Some(format!("OUT OF SYNC with the host at tick {tick}. Press Resync Now to repair it."))
    }

    /// The host's world is loaded: the next difference is a new one.
    pub fn resynced(&mut self, tick: u64) {
        self.last_tick = tick;
        self.out_of_sync = false;
    }

    /// The chat line when the connection to the host breaks during a match.
    pub fn note_connection(&mut self, connected: bool, match_over: bool) -> Option<String> {
        if connected {
            self.line_lost = false;
            return None;
        }
        if self.line_lost || match_over {
            return None;
        }
        self.line_lost = true;
        Some("Connection to the host lost. Press Rejoin Match to return to this match.".to_string())
    }
}

#[cfg(test)]
#[path = "net_status_tests.rs"]
pub(crate) mod tests;
