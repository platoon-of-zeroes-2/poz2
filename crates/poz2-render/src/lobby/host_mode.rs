//! *vs AI | Public | Private*: who can come into the lobby, switched in the lobby itself.
//!
//! *Host Match* opens the Match Lobby at once, as the menu's three options say
//! ([`OnlineState::host_mode`]), and the same three stand in the lobby's title bar. The player
//! can set a match up against the AI first and open it to others afterwards: the map, the rules,
//! the seats, the AI and the armies stay as they are.
//!
//! - **vs AI**: nobody can come in, nothing is hosted.
//! - **Private**: this lobby, hosted on the local network and behind a room code
//!   ([`super::online::host_p2p`]).
//! - **Public**: the room of a `poz2-server` session, listed for everyone
//!   ([`super::session_view`]). The setup is taken there one message at a time ([`Setup`]).
//!
//! A server's room goes from Public to Private and back with everybody in it: it is taken off the
//! match list, and its code ([`poz2_net::ServerRoomCode`]) leads friends to it. A lobby hosted
//! here goes Public with its guests as well: they are led into the server's room once it stands
//! ([`server_move`]). Only a match against the AI is locked while somebody else is in. A room that
//! does not open leaves the player in the lobby they came from.
//!
//! A server on another build understands none of the new messages. Its room is Public only, and
//! the map and the AI wait in the lobby kept aside ([`session_view::SessionView`]).

use std::time::Duration;

use poz2_net::p2p::P2pNetwork;
use poz2_net::{ServerRoomCode, TeamSize};

use server_move::Convoy;

use super::hints::Hint;
use super::online::{OnlineState, host_p2p, request_session};
use super::session_view;
use super::widgets::{set_color, set_text};
use super::*;
use crate::SessionPeerBridge;
use crate::main_menu::MainMenu;
use crate::ui_button::Interaction;
use crate::player_names::{clip_name, name_in};
use crate::postgame::clip_chars;

/// How long the reason for a refused switch stands.
const REFUSAL_FOR: Duration = Duration::from_secs(8);
/// How long a server may take to seat the player, and then to answer what was asked for the room.
const SEAT_WAIT: Duration = Duration::from_secs(20);
const SETUP_WAIT: Duration = Duration::from_secs(3);
/// The most of a reason the title bar has room for.
const REASON_CHARS: usize = 110;
const BAD: Color = Color::srgb(0.97, 0.45, 0.36);

#[path = "server_move.rs"]
pub(super) mod server_move;

/// Who can come into the lobby.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HostMode {
    VsAi,
    Public,
    /// The least that hosting a match for friends needs, and never more than was asked for.
    #[default]
    Private,
}

impl HostMode {
    pub const ALL: [Self; 3] = [Self::VsAi, Self::Private, Self::Public];

    pub fn label(self) -> &'static str {
        match self {
            Self::VsAi => "vs AI",
            Self::Public => "Public",
            Self::Private => "Private",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::VsAi => "Only you and the AI. Nobody can come in.",
            Self::Public => {
                "Listed in Browse Matches for everyone, on a server or on this machine. Your map, your AI players and \
                 your guests come along; the generals of the AI do not."
            }
            Self::Private => {
                "For your friends: with the room code from anywhere, or over the local network. A public room turns \
                 private with everybody in it."
            }
        }
    }
}

/// What of a lobby is taken into a server's room.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Setup {
    size: TeamSize,
    map: String,
    team: u8,
    army: String,
    /// The sides of the map, unless they are left to a coin: the server has one as well.
    swapped: Option<bool>,
    /// The computers.
    ai: Vec<AiSeat>,
    /// One of them has a general, whom a server's room cannot take.
    generals: bool,
    /// Friends are in the lobby hosted here, and come along.
    guests: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AiSeat {
    team: u8,
    level: u8,
    army: String,
}

#[derive(Debug, Clone)]
enum Stage {
    /// The match is hosted, and its room code on the way. `was_hosted`: on the local network
    /// already, before the code was asked for.
    OpeningRoom { was_hosted: bool },
    /// A server is looked for, asked and joined.
    Entering { setup: Setup, since: Instant },
    /// In the server's room: the setup goes to its place there. `asked`: for the seats, whose
    /// numbers have to be known before the computers can take theirs.
    SettingUp { setup: Setup, since: Instant, asked: bool },
    /// The room stands, and the guests of the lobby hosted here are led into it.
    Moving { setup: Setup, since: Instant, convoy: Convoy },
    /// Out of the server's room, back to those guests: it could not take them.
    BackToGuests { why: String },
    /// After the host of the lobby this player is a guest in, into the server's room of that id.
    Following { room: u64, team: u8, army: String, since: Instant, asked: bool },
    /// Out of a server's room, to be this next, with what was set up there if it was this
    /// player's to set up.
    Leaving { to: HostMode, army: String, setup: Option<Setup> },
}

impl Stage {
    /// The guests of the lobby hosted here wait for how this ends.
    fn takes_guests(&self) -> bool {
        match self {
            Self::Entering { setup, .. } | Self::SettingUp { setup, .. } => setup.guests,
            Self::Moving { .. } | Self::BackToGuests { .. } => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
struct Note {
    line: String,
    bad: bool,
    /// What the lobby was when this was said; it is old news in any other.
    about: HostMode,
    until: Option<Instant>,
}

/// The lobby on its way from one mode to another, and what there is to say about it.
#[derive(Debug, Clone, Default)]
pub struct HostSwitch {
    stage: Option<Stage>,
    note: Option<Note>,
    /// The server's room the lobby showed last: what was said about it goes with it.
    room: Option<u64>,
    /// The Match Lobby takes the screen.
    show_lobby: bool,
}

impl HostSwitch {
    pub(super) fn under_way(&self) -> bool {
        self.stage.is_some()
    }

    fn say(&mut self, about: HostMode, line: String, bad: bool) {
        self.note = Some(Note { line, bad, about, until: None });
    }

    fn refuse(&mut self, about: HostMode, line: String) {
        self.note = Some(Note { line, bad: true, about, until: Some(Instant::now() + REFUSAL_FOR) });
    }

    /// The player joins a room of their own choice: none is looked for or set up any more.
    pub(super) fn joined_elsewhere(&mut self) {
        self.stage.take_if(|stage| matches!(stage, Stage::Entering { .. } | Stage::SettingUp { .. }));
    }

    /// The connection to a server is this switch's: it says itself what became of it.
    pub(super) fn has_the_line(&self) -> bool {
        self.stage.as_ref().is_some_and(|stage| !matches!(stage, Stage::OpeningRoom { .. } | Stage::Leaving { .. }))
    }
}

// ---------------------------------------------------------------------------------------
// What the lobby is
// ---------------------------------------------------------------------------------------

/// What the lobby is, or is becoming. `None` in a room of the matchmaker, which nobody hosts.
pub(crate) fn current(online: &OnlineState, lobby: &LobbyState) -> Option<HostMode> {
    if let Some(view) = &lobby.session_view {
        // Off the list only until the guests are in.
        let opening = matches!(&online.switch.stage, Some(Stage::SettingUp { setup, .. } | Stage::Moving { setup, .. }) if setup.guests);
        let mode = if view.session.listed || opening { HostMode::Public } else { HostMode::Private };
        return (!view.session.is_automatch).then_some(mode);
    }
    if online.joining_found_match() {
        return None;
    }
    Some(match (&lobby.net, &online.switch.stage) {
        (NetMode::Offline | NetMode::Host(_), Some(Stage::Entering { .. })) => HostMode::Public,
        (NetMode::Offline, _) => HostMode::VsAi,
        _ => HostMode::Private,
    })
}

/// The people in the room beside the player here, spectators too.
fn others(lobby: &LobbyState) -> Vec<String> {
    if let Some(view) = &lobby.session_view {
        let seated = view.session.occupied().filter(|seat| seat.ai_difficulty.is_none() && Some(seat.player_id) != view.me);
        return seated.filter_map(|seat| name_in(&view.session, seat.player_id)).chain(view.session.spectators.iter().cloned()).collect();
    }
    if matches!(lobby.net, NetMode::Offline) {
        return Vec::new();
    }
    let own = local_slot_index(lobby);
    let seats = lobby.lobby.slots.iter().enumerate().filter(|(i, _)| *i != own);
    seats
        .filter_map(|(_, seat)| match &seat.controller {
            SlotController::Human { name, connected: true } => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// The lobby is this player's: nobody else hosts it.
fn is_host(lobby: &LobbyState) -> bool {
    match &lobby.session_view {
        Some(view) => view.hosting(),
        None => !matches!(lobby.net, NetMode::Client { .. }),
    }
}

/// The lobby is the room of a server that shows it in its list or not, as this player says.
fn lists_at_will(lobby: &LobbyState) -> bool {
    let wire = poz2_version::wire_version();
    lobby.session_view.as_ref().is_some_and(|view| view.sets_rules() && view.session.same_build(&wire))
}

/// The code of the server's room this player hosts, once it is on no list. A server on this very
/// machine has no address to give away.
fn room_code_of(lobby: &LobbyState, bridge: &SessionPeerBridge, network: P2pNetwork) -> Option<ServerRoomCode> {
    let off_the_list = lobby.session_view.as_ref().is_some_and(|view| !view.session.listed && !view.moving);
    off_the_list.then(|| way_into_room(lobby, bridge, network))?
}

/// What leads others into the server's room this player hosts.
fn way_into_room(lobby: &LobbyState, bridge: &SessionPeerBridge, network: P2pNetwork) -> Option<ServerRoomCode> {
    let view = lobby.session_view.as_ref().filter(|view| view.hosting() && !view.session.is_automatch)?;
    let peer = bridge.peer.as_ref()?.lock().unwrap_or_else(|poison| poison.into_inner());
    let code = ServerRoomCode { addr: peer.host_addr().to_string(), session_id: view.session.session_id };
    let reachable = !code.leads_home() || network == P2pNetwork::Loopback;
    (peer.hosted().is_none() && reachable).then_some(code)
}

/// Why the lobby cannot become `to` now.
fn locked(online: &OnlineState, lobby: &LobbyState, to: HostMode) -> Option<String> {
    if !is_host(lobby) {
        return Some("Only the host decides who can come in.".into());
    }
    if current(online, lobby) == Some(to) {
        return None;
    }
    let starting = lobby.session_view.as_ref().is_some_and(|view| !session_room::teams_open(&view.session));
    if starting || lobby.pending_launch.is_some() || start_countdown::lan_countdown(lobby).is_some() {
        return Some("The match is about to start.".into());
    }
    match &online.switch.stage {
        // Asked to come in already: the answer takes a moment.
        Some(Stage::Entering { .. }) if !online.wants_public_host() => return Some("Still joining the server...".into()),
        Some(Stage::Leaving { .. } | Stage::BackToGuests { .. }) => return Some("One moment...".into()),
        Some(stage @ (Stage::SettingUp { .. } | Stage::Moving { .. })) if stage.takes_guests() => {
            return Some("One moment: your guests are being taken along.".into());
        }
        _ => {}
    }
    if to != HostMode::VsAi && lists_at_will(lobby) {
        return None;
    }
    match to {
        HostMode::Public if hosts_here(lobby) => return server_move::nobody_can_follow(lobby),
        // The search for a server is called off, and nothing has changed yet.
        HostMode::Private if hosts_here(lobby) => return None,
        _ => {}
    }
    let others = others(lobby);
    let first = others.first()?;
    let who = match others.len() {
        1 => format!("{} is", clip_name(first, 24)),
        n => format!("{} and {} more are", clip_name(first, 24), n - 1),
    };
    Some(match to {
        HostMode::VsAi => format!("{who} in the room. A match vs AI is for you alone."),
        _ => format!("{who} in the room and would be dropped: {} is another room. Switch while you are alone.", to.label()),
    })
}

/// The lobby is hosted on this machine, and shown.
fn hosts_here(lobby: &LobbyState) -> bool {
    lobby.session_view.is_none() && matches!(lobby.net, NetMode::Host(_))
}

// ---------------------------------------------------------------------------------------
// Switching
// ---------------------------------------------------------------------------------------

/// *Host Match*: the Match Lobby at once, on its way to be what the menu's options say.
pub(super) fn host_match_as_chosen(online: &mut OnlineState, lobby: &mut LobbyState) {
    if !is_host(lobby) || current(online, lobby).is_none() {
        let line = "You are in somebody else's match; leave it before hosting your own.";
        online.p2p_status = line.into();
        online.host_status = line.into();
        return;
    }
    online.browser_open = false;
    online.switch.show_lobby = true;
    switch_to(online, lobby, online.host_mode);
}

/// Make the lobby `to`, if it may be.
pub(super) fn switch_to(online: &mut OnlineState, lobby: &mut LobbyState, to: HostMode) {
    let Some(now) = current(online, lobby) else { return };
    if let Some(why) = locked(online, lobby, to) {
        online.switch.refuse(now, why);
        return;
    }
    if now == to {
        // The room was closed, or did not open: once more.
        let on_a_server = lobby.session_view.is_some();
        if to == HostMode::Private && !on_a_server && !online.has_room() && !online.p2p_busy() {
            online.switch.note = None;
            open_private(online, lobby);
        }
        return;
    }
    online.switch.note = None;
    if to != HostMode::VsAi && lists_at_will(lobby) {
        // A setup still on its way goes on.
        return session_view::set_listed(lobby, to == HostMode::Public);
    }
    let changed = lobby.session_view.as_ref().is_some_and(|view| view.set_up_here && view.takes_setup());
    let setup = (changed && online.switch.stage.is_none()).then(|| setup_in_room(lobby)).flatten();
    if let Some(view) = lobby.session_view.as_mut() {
        (view.leaving, view.to_own_lobby) = (true, true);
        online.switch.stage = Some(Stage::Leaving { to, army: view.army().to_string(), setup });
        return;
    }
    if hosts_here(lobby) && to == HostMode::Public && !server_move::guests(lobby).is_empty() {
        return open_as(online, lobby, to);
    }
    if hosts_here(lobby) && to == HostMode::Private {
        online.switch.stage = None;
        online.stop_looking_for_a_host();
        online.host_status.clear();
        return;
    }
    close_to_others(online, lobby);
    open_as(online, lobby, to);
}

/// The lobby as `to` for the tour, with its rooms and its server on this machine alone.
pub(crate) fn stage_host_mode_demo(online: &mut OnlineState, lobby: &mut LobbyState, to: HostMode) {
    online.p2p_network = P2pNetwork::Loopback;
    lobby.host_bind_addr = "127.0.0.1:0".into();
    if to == HostMode::Public {
        let cfg = poz2_net::SessionConfig { team_size: setup_of(lobby).size, ..default() };
        let room = poz2_net::GameServer::bind("127.0.0.1:0", cfg, poz2_net::PrivateEloStore::in_memory());
        let list = poz2_net::MatchmakerServer::bind("127.0.0.1:0", default());
        if let (Ok(room), Ok(list)) = (room, list) {
            list.set_custom_sessions(vec![room.watch()]);
            lobby.ranked.server_addr = format!("127.0.0.1:{}", list.local_addr().port() - 1);
            // Up until the tour ends.
            std::mem::forget((room, list));
        }
    }
    switch_to(online, lobby, to);
}

/// From a lobby nobody else can come into.
fn open_as(online: &mut OnlineState, lobby: &mut LobbyState, to: HostMode) {
    match to {
        HostMode::VsAi => {}
        HostMode::Private => open_private(online, lobby),
        HostMode::Public => {
            online.stop_dialing_room();
            let setup = setup_of(lobby);
            lobby.ranked.size = setup.size;
            online.want_public_host(lobby);
            online.switch.stage = Some(Stage::Entering { setup, since: Instant::now() });
        }
    }
}

fn open_private(online: &mut OnlineState, lobby: &mut LobbyState) {
    let was_hosted = matches!(lobby.net, NetMode::Host(_));
    // Hosting is the newer wish.
    online.stop_dialing_room();
    host_p2p(online, lobby);
    online.switch.stage = Some(Stage::OpeningRoom { was_hosted });
}

/// Stop hosting. The lobby stays as it was set up, and the seats of people are free again.
fn close_to_others(online: &mut OnlineState, lobby: &mut LobbyState) {
    online.switch.stage = None;
    online.stop_hosting();
    let own = local_slot_index(lobby);
    lobby.net = NetMode::Offline;
    lobby.lobby.started = false;
    for (i, seat) in lobby.lobby.slots.iter_mut().enumerate() {
        if i != own && matches!(seat.controller, SlotController::Human { .. }) {
            (seat.controller, seat.ready) = (SlotController::Empty, false);
        }
    }
}

fn setup_of(lobby: &LobbyState) -> Setup {
    let seats = &lobby.lobby.slots;
    let own = seats.get(local_slot_index(lobby));
    Setup {
        size: TeamSize::AUTOMATCH.into_iter().find(|size| size.seats() >= seats.len()).unwrap_or(TeamSize::FourVFour),
        map: lobby.selected_map_path.clone(),
        team: own.map_or(0, |seat| seat.team.min(1)),
        army: local_faction(lobby).code().to_string(),
        swapped: (!lobby.lobby.map_sides_randomized).then_some(lobby.lobby.swap_map_sides),
        ai: seats
            .iter()
            .filter(|seat| seat_is_ai(&seat.controller))
            .map(|seat| AiSeat {
                team: seat.team.min(1),
                level: lobby.seat_ai_level_shown(seat),
                army: seat.faction_code.clone(),
            })
            .collect(),
        generals: seats.iter().any(|seat| seat_is_ai(&seat.controller) && lobby.seat_archetypes.contains_key(&seat.player_id)),
        guests: !server_move::guests(lobby).is_empty(),
    }
}

/// What the host set up in the server's room they are in, to go on with it elsewhere. A map this
/// player does not have stays behind.
fn setup_in_room(lobby: &LobbyState) -> Option<Setup> {
    let view = lobby.session_view.as_ref()?;
    let session = &view.session;
    let computers = session.seats.iter().filter_map(|seat| {
        Some(AiSeat { team: seat.team.min(1), level: seat.ai_difficulty?, army: seat.faction_code.clone() })
    });
    Some(Setup {
        size: session.team_size,
        map: session_view::map_path(session, &lobby.catalog).unwrap_or_default(),
        team: view.me.and_then(|me| session.seat(me))?.team.min(1),
        army: view.army().to_string(),
        swapped: (!session.sides_randomized).then_some(session.sides_swapped),
        ai: computers.collect(),
        generals: false,
        guests: false,
    })
}

/// Set the player's own lobby up as `room` was. What is alike already stays untouched, so a
/// computer that was there before keeps its seat and its general.
fn bring_back(lobby: &mut LobbyState, room: &Setup) {
    let size = setup_of(lobby).size;
    if catalog_entry(lobby, &room.map).is_some() {
        lobby.lobby.map_path.clone_from(&room.map);
        lobby.draft_map_path.clone_from(&room.map);
        lobby.selected_map_path.clone_from(&room.map);
    }
    if size != room.size {
        resize_teams(lobby, room.size);
    }
    let own = local_slot_index(lobby);
    if lobby.lobby.slots.get(own).is_some_and(|seat| seat.team.min(1) != room.team) {
        let places = |empty: bool| {
            let seats = lobby.lobby.slots.iter().enumerate().filter(|(_, seat)| seat.team.min(1) == room.team);
            seats.map(|(idx, seat)| (idx, seat.controller == SlotController::Empty)).find(|(_, is)| *is == empty)
        };
        // A place keeps its team; an empty seat changes hands before a computer's does.
        if let Some((to, _)) = places(true).or_else(|| places(false)) {
            let slots = &mut lobby.lobby.slots;
            let teams = (slots[own].team, slots[to].team);
            slots.swap(own, to);
            (slots[own].team, slots[to].team) = teams;
        }
    }
    if let Some(swapped) = room.swapped {
        (lobby.lobby.map_sides_randomized, lobby.lobby.swap_map_sides) = (false, swapped);
    }
    let own = local_slot_index(lobby);
    let mut coming = room.ai.clone();
    let (mut open, mut kept) = (Vec::new(), Vec::new());
    for (idx, seat) in lobby.lobby.slots.iter().enumerate().filter(|(idx, _)| *idx != own) {
        let same = |ai: &AiSeat| {
            (ai.team, ai.level, &ai.army) == (seat.team.min(1), lobby.seat_ai_level_shown(seat), &seat.faction_code)
        };
        match coming.iter().position(same).filter(|_| seat_is_ai(&seat.controller)) {
            Some(at) => kept.push((seat.player_id, coming.remove(at).level)),
            None => open.push(idx),
        }
    }
    // A seat without a level of its own takes the one that is set last.
    for (id, level) in kept {
        lobby.profiles.set_seat_ai_level(id, level);
    }
    // One computer in place of another before one on an empty seat.
    open.sort_by_key(|idx| !seat_is_ai(&lobby.lobby.slots[*idx].controller));
    for idx in open {
        let seat = &mut lobby.lobby.slots[idx];
        let Some(at) = coming.iter().position(|ai| ai.team == seat.team.min(1)) else {
            seat.controller = SlotController::Empty;
            continue;
        };
        let ai = coming.remove(at);
        (seat.controller, seat.faction_code, seat.ready) = (SlotController::TacticalAi, ai.army, false);
        lobby.profiles.set_seat_ai_level(seat.player_id, ai.level);
        clear_incompatible_archetype(lobby, idx);
    }
    persist_profiles(lobby);
    reconcile_loadout(lobby);
}

/// Give the teams of the player's own lobby as many seats as `size` has. Empty seats go first, then
/// computers; the player stays.
fn resize_teams(lobby: &mut LobbyState, size: TeamSize) {
    let own = lobby.lobby.slots.get(local_slot_index(lobby)).map(|seat| seat.player_id);
    let mut fresh = lobby.lobby.clone();
    resize_slots(&mut fresh, MAX_SLOTS, &lobby.player_name);
    let mut added = fresh.slots.split_off(lobby.lobby.slots.len());
    let mut teams = [0u8, 1].map(|team| {
        let mut seats: Vec<LobbySlot> = lobby.lobby.slots.iter().filter(|seat| seat.team.min(1) == team).cloned().collect();
        while seats.len() > size.per_team() {
            let others = || seats.iter().enumerate().rev().filter(|(_, seat)| Some(seat.player_id) != own);
            let empty = others().find(|(_, seat)| seat.controller == SlotController::Empty);
            let Some((at, _)) = empty.or_else(|| others().next()) else { break };
            seats.remove(at);
        }
        while seats.len() < size.per_team()
            && let Some(at) = added.iter().position(|seat| seat.team == team)
        {
            seats.push(LobbySlot { controller: SlotController::Empty, ..added.remove(at) });
        }
        seats.into_iter()
    });
    // Even places are Team 1's, odd ones Team 2's.
    lobby.lobby.slots.clear();
    for _ in 0..size.per_team() {
        for team in &mut teams {
            lobby.lobby.slots.extend(team.next());
        }
    }
}

/// Give the computers of `setup` the open seats of their teams.
fn seat_computers(lobby: &mut LobbyState, setup: &Setup) {
    for team in 0..2u8 {
        let open = |idx: &usize| lobby.lobby.slots[*idx].team == team && session_view::is_free(lobby, *idx);
        let places: Vec<usize> = (0..lobby.lobby.slots.len()).filter(open).collect();
        for (idx, ai) in places.into_iter().zip(setup.ai.iter().filter(|ai| ai.team == team)) {
            session_view::seat_ai(lobby, idx, ai.level, Some(ai.army.clone()));
        }
    }
}

/// The room did not open: back to the lobby against the AI, which is as it was. A match the
/// local network had before, or has found by now, stays.
fn failed(online: &mut OnlineState, lobby: &mut LobbyState, wanted: HostMode, was_hosted: bool, why: &str) {
    if wanted == HostMode::Public && hosts_here(lobby) {
        return server_move::nothing_changed(online, why);
    }
    if !was_hosted && others(lobby).is_empty() {
        close_to_others(online, lobby);
        let line = format!("{} did not open, so this is vs AI again. {}", wanted.label(), clip_chars(why, REASON_CHARS));
        online.switch.say(HostMode::VsAi, line, true);
    } else {
        online.switch.stage = None;
        let line = format!("No room code: only your own network can join. {}", clip_chars(why, REASON_CHARS));
        online.switch.say(HostMode::Private, line, true);
    }
    // For the menu, where the player may be by now.
    match wanted {
        HostMode::Public => online.host_status = why.to_string(),
        _ => online.p2p_status = why.to_string(),
    }
}

/// One step of whatever the switch is in the middle of.
pub(crate) fn drive_host_switch(
    mut lobby: ResMut<LobbyState>,
    mut online: ResMut<OnlineState>,
    mut bridge: ResMut<SessionPeerBridge>,
    mut menu: ResMut<MainMenu>,
) {
    if online.switch.show_lobby {
        online.switch.show_lobby = false;
        menu.shown = false;
    }
    let room = lobby.session_view.as_ref().map(|view| view.session.session_id);
    if online.switch.room != room {
        online.switch.room = room;
        online.switch.note.take_if(|note| note.about != HostMode::VsAi);
    }
    let code = room_code_of(&lobby, &bridge, online.p2p_network);
    if code.is_some() || online.shares_server_room() {
        online.share_server_room(code.as_ref());
    }
    let (lobby, online) = (&mut *lobby, &mut *online);
    server_move::follow_host(online, lobby, &bridge);
    let Some(stage) = online.switch.stage.clone() else { return };
    // The queue found a match meanwhile, whose room is nobody's to set up.
    if current(online, lobby).is_none() {
        online.switch.stage = None;
        online.stop_looking_for_a_host();
        return;
    }
    let attached = bridge.is_attached();
    match stage {
        Stage::OpeningRoom { .. } if online.has_room() => online.switch.stage = None,
        Stage::OpeningRoom { .. } if online.p2p_busy() => {}
        // In somebody else's lobby by now, which is not this switch's to close.
        Stage::OpeningRoom { .. } if matches!(lobby.net, NetMode::Client { .. }) => online.switch.stage = None,
        Stage::OpeningRoom { was_hosted } => {
            let why = online.p2p_status.clone();
            failed(online, lobby, HostMode::Private, was_hosted, &why);
        }
        // The player went into the match against the AI instead, or into somebody else's room.
        Stage::Entering { ref setup, .. }
            if lobby.pending_launch.is_some()
                || !lobby.open
                || !(matches!(lobby.net, NetMode::Offline) || setup.guests && matches!(lobby.net, NetMode::Host(_))) =>
        {
            online.switch.stage = None;
            online.stop_looking_for_a_host();
            lobby.pending_server_session = None;
            bridge.detach();
        }
        Stage::Entering { mut setup, since } => {
            if lobby.session_view.is_none() {
                // The host may go on changing the lobby until the room is there.
                setup = Setup { guests: setup.guests, ..setup_of(lobby) };
                online.switch.stage = Some(Stage::Entering { setup: setup.clone(), since });
            }
            if lobby.session_view.is_some() && online.wants_public_host() {
                // No room was asked for yet, so this is one the player joined by another way.
                online.switch.stage = None;
                online.stop_looking_for_a_host();
            } else if let Some(view) = lobby.session_view.as_mut() {
                view.moving = setup.guests;
                online.switch.stage = Some(Stage::SettingUp { setup, since: Instant::now(), asked: false });
            } else if online.wants_public_host() || lobby.pending_server_session.is_some() {
                online.switch.stage = Some(Stage::Entering { setup, since: Instant::now() });
            } else if lobby.ranked.status.starts_with("Could not") {
                let why = lobby.ranked.status.clone();
                failed(online, lobby, HostMode::Public, false, &why);
            } else if !attached || since.elapsed() >= SEAT_WAIT {
                bridge.detach();
                let why = if attached { "The server gave no seat.".into() } else { bridge.take_lost() };
                failed(online, lobby, HostMode::Public, false, &why);
            }
        }
        Stage::SettingUp { setup, since, asked } => {
            let Some(view) = &lobby.session_view else {
                online.switch.stage = None;
                if setup.guests {
                    server_move::nothing_changed(online, &bridge.take_lost());
                }
                return;
            };
            let late = since.elapsed() >= SETUP_WAIT;
            let settled = view.me.is_some() && view.session.lobby_host.is_some();
            if !settled && !late {
                return;
            }
            if !view.hosting() && setup.guests {
                return server_move::go_back(online, lobby, "Somebody was in that room first.");
            }
            if !view.hosting() {
                online.switch.stage = None;
                let line = "Somebody was in that room first, so they host it. Your own lobby waits under vs AI.";
                online.switch.say(HostMode::Public, line.into(), true);
                return;
            }
            let (swapped, takes_setup) = (view.session.sides_swapped, view.takes_setup());
            let size_fits = view.session.team_size == setup.size || !takes_setup;
            let Some(team) = view.me.and_then(|me| view.session.seat(me)).map(|seat| seat.team.min(1)) else { return };
            if !asked {
                if setup.guests {
                    // Nobody else takes the seats the guests are to have.
                    session_view::set_listed(lobby, false);
                }
                if takes_setup {
                    session_view::bring_map(lobby, setup.size, &setup.map);
                }
                if team != setup.team {
                    let own = local_slot_index(lobby);
                    session_view::switch_team(lobby, own);
                }
                online.switch.stage = Some(Stage::SettingUp { setup, since, asked: true });
                return;
            }
            if (team != setup.team || !size_fits) && !late {
                return;
            }
            session_view::choose_army(lobby, &setup.army);
            if let Some(want) = setup.swapped.filter(|want| *want != swapped) {
                session_view::set_map_sides(lobby, team_sides::map_sides(want));
            }
            if takes_setup {
                seat_computers(lobby, &setup);
            }
            if let Some(view) = lobby.session_view.as_mut() {
                // All of it is what the player's own lobby holds as well.
                view.set_up_here = false;
            }
            if setup.guests {
                online.switch.stage = Some(Stage::Moving { setup, since: Instant::now(), convoy: Convoy::default() });
                return;
            }
            online.switch.stage = None;
            let line = public_line(online, lobby, &setup);
            online.switch.say(HostMode::Public, line, false);
        }
        Stage::Moving { setup, since, convoy } => {
            server_move::lead_guests(online, lobby, &mut bridge, setup, since, convoy);
        }
        Stage::Following { room, team, army, since, asked } => {
            server_move::go_after_host(online, lobby, &mut bridge, room, team, army, since, asked);
        }
        Stage::Leaving { .. } | Stage::BackToGuests { .. } if lobby.session_view.is_some() => {}
        Stage::BackToGuests { why } => server_move::nothing_changed(online, &why),
        Stage::Leaving { to, army, setup } => {
            online.switch.stage = None;
            // A lobby hosted before the room was joined still stands behind it.
            match to {
                HostMode::Private => online.stop_hosting(),
                HostMode::VsAi | HostMode::Public => close_to_others(online, lobby),
            }
            if let Some(setup) = &setup {
                bring_back(lobby, setup);
            }
            let own = local_slot_index(lobby);
            // Back on the seat of the player's own lobby, whose side it stays on.
            let same_side = Faction::from_code(&army).is_some_and(|army| army.is_allies() == local_faction(lobby).is_allies());
            if (same_side || setup.is_some())
                && let Some(seat) = lobby.lobby.slots.get_mut(own)
            {
                seat.faction_code = army;
                reconcile_loadout(lobby);
            }
            open_as(online, lobby, to);
        }
    }
}

/// Where the public room is, and what of the lobby waits outside it.
fn public_line(online: &OnlineState, lobby: &LobbyState, setup: &Setup) -> String {
    let mut line = String::from(if online.list_self_host {
        "Listed for everyone, hosted here on ports 7777 and 7778."
    } else {
        "Listed for everyone."
    });
    let Some(view) = &lobby.session_view else { return line };
    if view.session.team_size != setup.size {
        line += &format!(" The free room is a {}.", view.session.team_size.label());
    }
    if lists_at_will(lobby) {
        if setup.generals {
            line += " The generals of your AI players stay behind under vs AI.";
        }
        return line;
    }
    line += " This server runs another version, so your map";
    line += &match setup.ai.len() {
        0 => " waits".to_string(),
        1 => " and AI player wait".to_string(),
        n => format!(" and {n} AI players wait"),
    };
    line + " under vs AI."
}

// ---------------------------------------------------------------------------------------
// The switch in the lobby
// ---------------------------------------------------------------------------------------

/// One of the three in the lobby's title bar.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HostModeButton(pub HostMode);

#[derive(Component)]
pub(crate) struct HostSwitchRow;

/// Beside the switch: what the lobby is, or why it is not something else.
#[derive(Component)]
pub(crate) struct HostSwitchLine;

/// In the title bar, over the card of the match rules: a line of words, and the three modes.
pub(super) fn spawn_host_switch(banner: &mut ChildSpawnerCommands<'_>) {
    let share = Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        min_width: Val::Px(0.0),
        height: Val::Percent(100.0),
        justify_content: JustifyContent::FlexEnd,
        align_items: AlignItems::Center,
        overflow: Overflow::clip(),
        ..default()
    };
    banner.spawn(share).with_children(|cell| {
        cell.spawn((
            HostSwitchLine,
            Text::new(""),
            TextFont { font_size: FontSize::Px(14.0), ..default() },
            TextColor(MUTED),
            TextLayout::justify(Justify::Right),
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
    });
    let modes = Node { column_gap: Val::Px(4.0), flex_shrink: 0.0, align_items: AlignItems::Center, ..default() };
    banner.spawn((HostSwitchRow, modes)).with_children(|row| {
        for mode in HostMode::ALL {
            let kind = (HostModeButton(mode), Hint::line(mode.hint()));
            war_room::segment(row, (kind, Chrome::Auto), &mode.label().to_uppercase(), Val::Px(92.0), 38.0, 20.0);
        }
    });
}

pub(crate) fn press_host_switch(
    clicks: Query<(&HostModeButton, &Interaction), Changed<Interaction>>,
    mut online: ResMut<OnlineState>,
    mut lobby: ResMut<LobbyState>,
) {
    for (button, interaction) in &clicks {
        if *interaction == Interaction::Pressed && lobby.open {
            switch_to(&mut online, &mut lobby, button.0);
        }
    }
}

/// What there is to say beside the switch.
fn switch_line(online: &OnlineState, lobby: &LobbyState, now: HostMode) -> (String, bool) {
    let note = online.switch.note.as_ref().filter(|note| note.about == now && note.until.is_none_or(|t| Instant::now() < t));
    if let Some(note) = note {
        return (note.line.clone(), note.bad);
    }
    let line = match (&online.switch.stage, now) {
        (Some(Stage::Following { .. }), _) => "Your host opened the match on a server. Following...",
        _ if !is_host(lobby) => "The host decides who can come in.",
        (Some(stage @ (Stage::SettingUp { .. } | Stage::Moving { .. })), _) if stage.takes_guests() => {
            "Taking your guests along to the server..."
        }
        (Some(Stage::Entering { .. }), _) => "Looking for a server to host on...",
        (Some(Stage::OpeningRoom { .. }), _) => "Opening a room and its code...",
        (_, HostMode::VsAi) => "Only you and the AI. Open the lobby to others here.",
        (_, HostMode::Public) => "Listed for everyone.",
        (_, HostMode::Private) if online.shares_server_room() => "Not listed. Friends join with the room code.",
        (_, HostMode::Private) if lobby.session_view.is_some() => {
            "Not listed. Friends join at your address; for a room code, open Private from vs AI."
        }
        (_, HostMode::Private) if online.has_room() => "Friends join with the room code.",
        (_, HostMode::Private) => "Only your own network can join. Press Private for a room code.",
    };
    (line.into(), false)
}

pub(crate) fn show_host_switch(
    online: Res<OnlineState>,
    lobby: Res<LobbyState>,
    mut rows: Query<&mut Node, With<HostSwitchRow>>,
    mut buttons: Query<(&HostModeButton, &Interaction, &mut BackgroundColor, &mut BorderColor)>,
    mut lines: Query<(&mut Text, &mut TextColor), With<HostSwitchLine>>,
) {
    if !lobby.open {
        return;
    }
    let now = current(&online, &lobby);
    for mut node in &mut rows {
        set_display(&mut node, now.is_some());
    }
    for (button, interaction, mut bg, mut edge) in &mut buttons {
        let lit = now == Some(button.0);
        let (fill, border) = match lit {
            true => (GO, GO_EDGE),
            // Not to be pressed; the line says why once somebody tries.
            false if locked(&online, &lobby, button.0).is_some() => (DIM, STEEL_EDGE),
            false => button_hover_style(ROW_BG, STEEL_EDGE, *interaction),
        };
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
    let (line, bad) = now.map(|now| switch_line(&online, &lobby, now)).unwrap_or_default();
    for (mut label, mut tint) in &mut lines {
        set_text(&mut label, line.clone());
        set_color(&mut tint, if bad { BAD } else { MUTED });
    }
}

#[cfg(test)]
#[path = "host_mode_tests.rs"]
pub(super) mod tests;

#[cfg(test)]
#[path = "server_move_tests.rs"]
mod move_tests;
