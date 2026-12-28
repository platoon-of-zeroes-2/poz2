//! The Match Lobby as the room of a `poz2-server` session, custom or automatch.
//!
//! There is one lobby. While a session gathers its players, [`sync_session_view`] puts the
//! session's seats, map and sides into [`LobbyState::lobby`], where every widget of the lobby
//! reads them, and keeps the player's own skirmish setup aside until they leave
//! ([`SessionView::stash`]). What the player clicks goes to the server ([`ask`]); the answer is
//! the next [`SessionLobby`].
//!
//! The local seat alone is not a copy: its army is the player's choice ([`SessionView::army`]),
//! published by [`super::session_room`] and changed by the server only when the player changes
//! teams or the matchmaker settled it.

use poz2_net::{NetMsg, SeatStatus, SessionLobby, SessionPhase, SessionSeat, SpectatorPolicy};

use super::online::OnlineState;
use super::session_room::{can_start, is_ready, recent_notes, countdown_line, teams_open};
use super::widgets::{set_text, text};
use super::*;
use crate::SessionPeerBridge;
use crate::chat_ping::ChatState;
use crate::main_menu::MainMenu;
use crate::player_cards::{PlayerCardView, compact_badge_text, spawn_odds_bar};

/// Ids for the places of a team that has fewer seats than the other; no session seat has them.
const NO_SEAT_ID: u8 = 0xE0;

/// What the lobby showed before the session took it over.
#[derive(Debug, Clone)]
struct Stash {
    lobby: MatchLobbyConfig,
    map: String,
}

/// The session the lobby shows.
#[derive(Debug, Clone)]
pub struct SessionView {
    pub session: SessionLobby,
    /// The local seat; `None` for a spectator.
    pub me: Option<PlayerId>,
    stash: Stash,
    /// The army the player wants to field here.
    army: String,
    /// The army their seat had on the server last.
    seat_army: String,
    /// Armies sent and not confirmed yet, oldest first.
    asked: Vec<String>,
    /// When the host last pressed Start.
    start_pressed_at: Option<Instant>,
    /// Who may watch, as the server has it; `None` while it is not known to be on this build.
    pub(super) watch: Option<SpectatorPolicy>,
    /// The host's own setting ([`LobbyState::watch_policy`]) went to the server.
    watch_offered: bool,
    /// The match browser was asked which build this room's server runs.
    build_asked: bool,
    /// Messages for the server, sent by [`sync_session_view`].
    outbox: Vec<NetMsg>,
    leaving: bool,
}

impl SessionView {
    fn hosting(&self) -> bool {
        self.me.is_some() && self.session.lobby_host == self.me
    }

    /// The host may set the match up: before the draft, the countdown and the match.
    pub(super) fn sets_rules(&self) -> bool {
        self.hosting() && !self.session.is_automatch && teams_open(&self.session)
    }

    /// The map of the match is not settled yet.
    pub(super) fn map_open(&self) -> bool {
        self.session.map.as_deref().is_none_or(str::is_empty)
    }

    /// What the room waits for.
    pub(super) fn status(&self) -> String {
        session_room::room_status(&self.session, self.me)
    }
}

/// Send `msg` to the session's server.
fn ask(state: &mut LobbyState, msg: NetMsg) {
    if let Some(view) = state.session_view.as_mut() {
        view.outbox.push(msg);
    }
}

// ---------------------------------------------------------------------------------------
// The session's seats as the lobby's
// ---------------------------------------------------------------------------------------

/// The catalog path of the session's map.
pub(crate) fn map_path(session: &SessionLobby, catalog: &[MapCatalogEntry]) -> Option<String> {
    let stem = session.map.as_deref().filter(|m| !m.is_empty())?.to_ascii_lowercase();
    let named = |entry: &&MapCatalogEntry| scenario_stem(&entry.scenario_path) == stem;
    let like = |entry: &&MapCatalogEntry| entry.scenario_path.to_ascii_lowercase().contains(&stem);
    catalog.iter().find(named).or_else(|| catalog.iter().find(like)).map(|entry| entry.scenario_path.clone())
}

fn slot_of(seat: &SessionSeat, team: u8) -> LobbySlot {
    let person = |connected| SlotController::Human { name: seat.name.clone(), connected };
    let controller = match (seat.ai_difficulty, seat.status) {
        (Some(_), _) => SlotController::TacticalAi,
        // An automatch keeps the seat for this player.
        (None, SeatStatus::Open) if !seat.name.is_empty() => person(false),
        (None, SeatStatus::Open) => SlotController::Empty,
        (None, status) => person(status == SeatStatus::Connected),
    };
    LobbySlot {
        player_id: seat.player_id,
        team,
        faction_code: seat.faction_code.clone(),
        controller,
        ready: seat.ready,
        ai_level: seat.ai_difficulty.unwrap_or_else(poz2_net::default_ai_level),
        client_version: seat.client_version.clone(),
        ai_persona: String::new(),
        commanders: seat.commander_ids(),
        bulletins: seat.bulletin_ids(),
    }
}

/// Every seat at its place in the lobby: even places are Team 1's, odd ones Team 2's.
fn slots_of(session: &SessionLobby) -> Vec<LobbySlot> {
    let team = |team: u8| session.seats.iter().filter(move |s| s.team.min(1) == team);
    let rows = team(0).count().max(team(1).count()).min(MAX_SLOTS / 2);
    let mut slots = Vec::with_capacity(rows * 2);
    for row in 0..rows {
        for side in 0..2u8 {
            let empty = || LobbySlot {
                player_id: NO_SEAT_ID + slots.len() as u8,
                team: side,
                faction_code: default_faction(side).to_string(),
                controller: SlotController::Empty,
                ready: false,
                ai_level: poz2_net::default_ai_level(),
                client_version: String::new(),
                ai_persona: String::new(),
                commanders: Vec::new(),
                bulletins: Vec::new(),
            };
            let slot = team(side).nth(row).map_or_else(empty, |seat| slot_of(seat, side));
            slots.push(slot);
        }
    }
    slots
}

fn same_alliance(a: &str, b: &str) -> bool {
    Faction::from_code(a).map(Faction::is_allies) == Faction::from_code(b).map(Faction::is_allies)
}

/// Show `session` in the lobby, seen from seat `me`.
pub(super) fn project(state: &mut LobbyState, session: &SessionLobby, me: Option<PlayerId>) {
    if state.session_view.as_ref().is_some_and(|view| view.session.session_id != session.session_id) {
        restore(state);
    }
    let seat_army = me.and_then(|me| session.seat(me)).map(|seat| seat.faction_code.clone());
    match state.session_view.as_mut() {
        Some(view) if view.session == *session && view.me == me => return,
        Some(view) => {
            view.session = session.clone();
            view.me = me;
            let Some(theirs) = seat_army else { return seat_all(state) };
            if view.seat_army != theirs {
                // An answer to what this player asked for, or the server's own doing.
                match view.asked.iter().position(|code| *code == theirs) {
                    Some(at) => drop(view.asked.drain(..=at)),
                    None => {
                        view.army.clone_from(&theirs);
                        view.asked.clear();
                    }
                }
                view.seat_army = theirs;
            }
            if session.is_automatch {
                view.army.clone_from(&view.seat_army);
            }
        }
        None => {
            close_lobby_sheets(state);
            let own = local_faction(state).code().to_string();
            let theirs = seat_army.unwrap_or_else(|| own.clone());
            // The skirmish army comes along when it fights on the side of the seat.
            let army = if !session.is_automatch && same_alliance(&own, &theirs) { own } else { theirs.clone() };
            state.session_view = Some(SessionView {
                session: session.clone(),
                me,
                stash: Stash { lobby: state.lobby.clone(), map: state.selected_map_path.clone() },
                army,
                seat_army: theirs,
                asked: Vec::new(),
                start_pressed_at: None,
                watch: None,
                watch_offered: false,
                build_asked: false,
                outbox: Vec::new(),
                leaving: false,
            });
        }
    }
    seat_all(state);
}

/// Write the seats, the map and the sides of the view into the lobby.
fn seat_all(state: &mut LobbyState) {
    let Some(view) = &state.session_view else { return };
    let mut slots = slots_of(&view.session);
    if let Some(own) = slots.iter_mut().find(|slot| Some(slot.player_id) == view.me) {
        own.faction_code.clone_from(&view.army);
    }
    let map = map_path(&view.session, &state.catalog).unwrap_or_else(|| view.stash.map.clone());
    let (rules, swapped) = (view.session.rules.clone(), view.session.sides_swapped);
    if state.selected_map_path != map {
        state.selected_map_path.clone_from(&map);
        state.draft_map_path.clone_from(&map);
    }
    let lobby = &mut state.lobby;
    lobby.slots = slots;
    lobby.map_path = map;
    lobby.rules = rules;
    lobby.swap_map_sides = swapped;
    lobby.map_sides_randomized = false;
    lobby.started = false;
    lobby.active_mods.clear();
    lobby.mod_set_hash.clear();
    reconcile_loadout(state);
}

/// Give the lobby back to the player's skirmish setup.
pub(super) fn restore(state: &mut LobbyState) {
    let Some(view) = state.session_view.take() else { return };
    state.lobby = view.stash.lobby;
    state.selected_map_path = view.stash.map;
    state.draft_map_path.clone_from(&state.selected_map_path);
    state.faction_picker_slot = None;
    state.loadout_open = false;
    reconcile_loadout(state);
}

// ---------------------------------------------------------------------------------------
// What the player does
// ---------------------------------------------------------------------------------------

const QUEUED_ARMY: &str = "An automatch is played with the army you queued for.";

/// Why the player cannot pick the army of place `idx` in a session.
pub(super) fn army_is_settled(state: &LobbyState, idx: usize) -> Option<&'static str> {
    let view = state.session_view.as_ref()?;
    if view.session.is_automatch {
        return Some(QUEUED_ARMY);
    }
    (!is_local_human(state, idx)).then_some("Everybody picks their own army here.")
}

/// Field `code`'s army in this session, whatever side the others are on.
pub(super) fn choose_army(state: &mut LobbyState, code: &str) {
    let Some(view) = state.session_view.as_mut() else { return };
    if view.session.is_automatch {
        state.status_text = QUEUED_ARMY.into();
        return;
    }
    view.army = code.to_string();
    seat_all(state);
}

/// The server got the army of the local seat; its answer is no news.
pub(super) fn army_sent(state: &mut LobbyState, code: &str) {
    if let Some(view) = state.session_view.as_mut() {
        view.asked.push(code.to_string());
    }
}

/// The server keeps the seat's own army.
pub(super) fn army_refused(state: &mut LobbyState) {
    if let Some(view) = state.session_view.as_mut() {
        view.army.clone_from(&view.seat_army);
        view.asked.clear();
        seat_all(state);
    }
}

/// Swap Sides: Team 1 starts where Team 2 did. The host's to do; every seat keeps its army.
pub(super) fn swap_map_sides(state: &mut LobbyState) {
    let Some(view) = &state.session_view else { return };
    if !view.sets_rules() {
        state.status_text = "Only the host can swap sides, before the match starts.".into();
        return;
    }
    let sides = team_sides::map_sides(!view.session.sides_swapped);
    set_map_sides(state, sides);
}

pub(super) fn set_map_sides(state: &mut LobbyState, sides: poz2_net::MapSides) {
    ask(state, NetMsg::SetMapSides { sides });
    state.status_text = "Swapping the map sides...".into();
}

/// Let the server keep to [`LobbyState::watch_policy`], where the player here is the one to say
/// so and the server knows the message: an older one would hang up on it.
pub(super) fn offer_watch_policy(state: &mut LobbyState) {
    let policy = state.watch_policy;
    let Some(view) = state.session_view.as_mut().filter(|view| view.sets_rules()) else { return };
    let Some(now) = view.watch else { return };
    view.watch_offered = true;
    if now != policy {
        view.outbox.push(NetMsg::SetSpectatorPolicy(policy));
    }
}

/// Whether the session of `peer` is run by this very build: hosted right here, listed so in the
/// match browser, or telling of a setting only this build has.
fn same_build(peer: &poz2_net::GamePeer, session: &SessionLobby, online: Option<&OnlineState>) -> bool {
    let room = format!("{:016x}", session.session_id);
    peer.hosted().is_some()
        || peer.spectator_policy() != SpectatorPolicy::default()
        || online.is_some_and(|online| {
            online.rows.iter().any(|row| row.listing.room_id == room && row.compatible())
        })
}

/// Whether the player here may send seat `idx` to the other team.
pub(super) fn may_switch_team(view: &SessionView, seat: &LobbySlot) -> bool {
    let own = view.me == Some(seat.player_id);
    let person = matches!(seat.controller, SlotController::Human { connected: true, .. });
    teams_open(&view.session) && person && (own || view.hosting())
}

pub(super) fn switch_team(state: &mut LobbyState, idx: usize) {
    let (Some(view), Some(seat)) = (&state.session_view, state.lobby.slots.get(idx)) else { return };
    if !may_switch_team(view, seat) {
        state.status_text = "Only your own seat can change teams; the host can move everyone.".into();
        return;
    }
    let player_id = (view.me != Some(seat.player_id)).then_some(seat.player_id);
    let to = 2 - seat.team.min(1);
    ask(state, NetMsg::SwitchTeam { player_id });
    state.status_text = format!("Asking for a seat on Team {to}...");
}

/// The big button of the lobby: start, call the start off, or ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MainButton {
    Ready,
    NotReady,
    Start,
    /// The host's, while something keeps the match from starting.
    Blocked,
    Cancel,
    DraftBoard,
    /// Nothing to press: the host starts the match, or this player only watches.
    Wait,
}

pub(super) fn main_button(view: &SessionView) -> MainButton {
    let session = &view.session;
    if view.me.is_none() {
        return MainButton::Wait;
    }
    if session.is_automatch {
        return if is_ready(session, view.me) { MainButton::NotReady } else { MainButton::Ready };
    }
    if session.phase == SessionPhase::Drafting {
        return MainButton::DraftBoard;
    }
    if session.launch_countdown_ms.is_some() {
        return MainButton::Cancel;
    }
    match (view.hosting(), can_start(session, view.me).1) {
        (true, true) => MainButton::Start,
        (true, false) => MainButton::Blocked,
        (false, _) => MainButton::Wait,
    }
}

impl MainButton {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "READY",
            Self::NotReady => "NOT READY",
            Self::Start | Self::Blocked => "START MATCH",
            Self::Cancel => start_countdown::CANCEL_LABEL,
            Self::DraftBoard => "DRAFT BOARD",
            Self::Wait => "Waiting for Host",
        }
    }

    pub fn look(self) -> (Color, Color) {
        match self {
            Self::Ready | Self::Start | Self::DraftBoard => (GO, GO_EDGE),
            Self::NotReady => (ROW_BG, STEEL_EDGE),
            Self::Cancel => (start_countdown::CANCEL_BG, GO_EDGE),
            Self::Blocked | Self::Wait => (DIM, STEEL_EDGE),
        }
    }
}

pub(super) fn press_main_button(state: &mut LobbyState) {
    let Some(view) = &state.session_view else { return };
    match main_button(view) {
        MainButton::Ready => ask(state, NetMsg::SetReady { ready: true }),
        MainButton::NotReady => ask(state, NetMsg::SetReady { ready: false }),
        MainButton::Start => {
            if let Some(view) = state.session_view.as_mut() {
                view.start_pressed_at = Some(Instant::now());
            }
            ask(state, NetMsg::ForceStart);
        }
        // It takes the place of Start, under the second press of a double click.
        MainButton::Cancel if start_countdown::is_double_click(view.start_pressed_at) => {}
        MainButton::Cancel => ask(state, NetMsg::CancelStart),
        MainButton::DraftBoard => state.ranked.open = true,
        MainButton::Blocked | MainButton::Wait => state.status_text = session_room::room_status(&view.session, view.me),
    }
}

/// Whether the host may open the draft of teams and map.
pub(super) fn may_draft(state: &LobbyState) -> bool {
    state.session_view.as_ref().is_some_and(|view| can_start(&view.session, view.me).0)
}

pub(super) fn start_draft(state: &mut LobbyState) {
    if may_draft(state) {
        let mode = state.ranked.mode;
        ask(state, NetMsg::StartDraft { mode });
    }
}

pub(super) fn leave(state: &mut LobbyState) {
    if let Some(view) = state.session_view.as_mut() {
        view.leaving = true;
    }
}

// ---------------------------------------------------------------------------------------
// What the lobby shows of it
// ---------------------------------------------------------------------------------------

/// The seat behind place `idx` of the lobby.
fn seat_at(state: &LobbyState, idx: usize) -> Option<&SessionSeat> {
    let view = state.session_view.as_ref()?;
    view.session.seat(state.lobby.slots.get(idx)?.player_id)
}

/// The server keeps the army of place `idx` to itself until the match starts.
pub(super) fn army_withheld(state: &LobbyState, idx: usize) -> bool {
    seat_at(state, idx).is_some_and(SessionSeat::loadout_hidden)
}

/// An open seat of a room, whose card says that somebody may still come.
pub(super) fn open_seat(state: &LobbyState, idx: usize) -> bool {
    seat_at(state, idx).is_some_and(|seat| seat.status == SeatStatus::Open)
}

/// Host and own seat, after the name.
pub(super) fn name_suffix(state: &LobbyState, idx: usize) -> &'static str {
    let (Some(view), Some(seat)) = (&state.session_view, seat_at(state, idx)) else { return "" };
    // Nobody hosts an automatch.
    let host = view.session.lobby_host == Some(seat.player_id) && !view.session.is_automatch;
    match (host, view.me == Some(seat.player_id)) {
        (true, true) => "  [Host] (you)",
        (true, false) => "  [Host]",
        (false, true) => "  (you)",
        (false, false) => "",
    }
}

/// The line under a player's name: rank, party and country, and whether they are ready.
pub(super) fn seat_line(state: &LobbyState, idx: usize) -> (String, Color) {
    let Some(seat) = seat_at(state, idx) else { return (String::new(), MUTED) };
    let (word, tint) = match (seat.ai_difficulty, seat.status) {
        (Some(level), _) => (format!("AI level {level}"), MUTED),
        (None, SeatStatus::Open) if seat.name.is_empty() => ("waiting for a player".to_string(), MUTED),
        (None, SeatStatus::Open) => ("joining...".to_string(), MUTED),
        (None, SeatStatus::Connected) if seat.ready => ("READY".to_string(), ONLINE),
        (None, SeatStatus::Connected) => ("in the lobby".to_string(), MUTED),
        _ => ("connection lost".to_string(), VERSION_RED_EDGE),
    };
    let rank = seat.card.as_ref().map(|_| compact_badge_text(&PlayerCardView::from_net(seat))).filter(|r| !r.is_empty());
    (rank.map_or(word.clone(), |rank| format!("{rank}  \u{b7}  {word}")), tint)
}

/// Blocks of the lobby that belong to a session.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionPart {
    /// The seconds an automatch leaves its players, over both teams.
    Countdown,
    /// Who is favoured; it shows itself once the ratings are known.
    Odds,
    Chat,
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionLine {
    Countdown,
    Notes,
}

pub(super) const CHAT_HINT: &str = "Enter: chat with your team  |  Shift+Enter: everybody";
const CHAT_H: f32 = 66.0;
/// The chat with its hint, and the line it is set apart by.
pub(super) const CHAT_BLOCK_H: f32 = CHAT_H + 26.0;

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), flex_shrink: 0.0, ..default() }
}

/// Between the title and the teams.
pub(super) fn spawn_session_banner(frame: &mut ChildBuilder<'_>) {
    frame
        .spawn((
            SessionPart::Countdown,
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(42.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            Chrome::Plate(Plate::Banner),
            BackgroundColor(GO),
            BorderColor(GO_EDGE),
        ))
        .with_children(|bar| text(bar, "", 20.0, PAPER, None, SessionLine::Countdown));
    frame
        .spawn((SessionPart::Odds, Node { width: Val::Percent(100.0), display: Display::None, ..column(0.0) }))
        .with_children(|odds| spawn_odds_bar(odds, Val::Percent(100.0)));
}

/// The newest lines of the chat, under the map.
pub(super) fn spawn_session_chat(col: &mut ChildBuilder<'_>) {
    col.spawn((SessionPart::Chat, Node { width: Val::Percent(100.0), display: Display::None, ..column(3.0) }))
        .with_children(|chat| {
            // Cut at the top, so the newest line stays in sight.
            let log = Node {
                height: Val::Px(CHAT_H),
                overflow: Overflow::clip(),
                justify_content: JustifyContent::FlexEnd,
                ..column(0.0)
            };
            chat.spawn(log).with_children(|log| text(log, "", 12.0, PAPER, None, SessionLine::Notes));
            text(chat, CHAT_HINT, 11.0, MUTED, None, ());
        });
}

pub(crate) fn sync_session_panels(
    lobby: Res<LobbyState>,
    chat: Res<ChatState>,
    mut parts: Query<(&SessionPart, &mut Node)>,
    mut lines: Query<(&SessionLine, &mut Text)>,
) {
    if !lobby.open {
        return;
    }
    let view = lobby.session_view.as_ref();
    for (part, mut node) in &mut parts {
        let automatch = view.is_some_and(|v| v.session.is_automatch);
        set_display(&mut node, if *part == SessionPart::Countdown { automatch } else { view.is_some() });
    }
    let Some(view) = view else { return };
    for (line, mut label) in &mut lines {
        let want = match line {
            SessionLine::Countdown => countdown_line(&view.session, view.me),
            SessionLine::Notes => recent_notes(&chat),
        };
        set_text(&mut label, want);
    }
}

/// Bring the lobby and the session together: show what the server sent, send what the player
/// asked for, and go back to the menu when the room is gone.
pub(crate) fn sync_session_view(
    mut lobby: ResMut<LobbyState>,
    mut bridge: ResMut<SessionPeerBridge>,
    mut menu: ResMut<MainMenu>,
    mut chat: ResMut<ChatState>,
    mut online: Option<ResMut<OnlineState>>,
) {
    if lobby.session_view.as_ref().is_some_and(|view| view.leaving) {
        bridge.detach();
        lobby.status_text = "Left the match.".into();
    }
    if !bridge.is_attached() {
        // A match that has begun without its server goes on with what it was launched with.
        if lobby.session_view.is_some() && lobby.open && lobby.pending_launch.is_none() {
            restore(&mut lobby);
            menu.shown = true;
        }
    } else if !bridge.world_ready && !bridge.awaiting_launch && lobby.pending_launch.is_none() {
        let session = bridge.lobby.as_ref().filter(|session| session.phase.hides_enemy_loadouts());
        let (me, watch) = bridge.peer.as_ref().map_or((None, None), |peer| {
            let peer = peer.lock().unwrap_or_else(|poison| poison.into_inner());
            let known = session.is_some_and(|session| same_build(&peer, session, online.as_deref()));
            (peer.player_id(), known.then(|| peer.spectator_policy()))
        });
        if let Some(session) = session {
            let fresh = lobby.session_view.is_none();
            project(&mut lobby, session, me);
            if fresh {
                menu.shown = false;
            }
            if let Some(view) = lobby.session_view.as_mut() {
                // Once known the build stays known: the browser's list comes and goes.
                view.watch = watch.or(view.watch);
                // In somebody else's room their setting stands, also when they leave the room
                // to this player.
                let guest = view.me.is_some() && view.session.lobby_host.is_some_and(|host| view.me != Some(host));
                view.watch_offered |= guest;
            }
            // A server joined by its address has not said which build it runs. Its list does.
            let ask = lobby.session_view.as_ref().is_some_and(|v| v.sets_rules() && v.watch.is_none() && !v.build_asked);
            if let Some(online) = online.as_mut().filter(|online| ask && !online.is_browsing()) {
                online::refresh_browser(online, &lobby);
                if let Some(view) = lobby.session_view.as_mut() {
                    view.build_asked = true;
                }
            }
            if lobby.session_view.as_ref().is_some_and(|view| !view.watch_offered) {
                offer_watch_policy(&mut lobby);
            }
        }
        let outbox = lobby.session_view.as_mut().map(|view| std::mem::take(&mut view.outbox)).unwrap_or_default();
        if let Some(peer) = bridge.peer.as_ref().filter(|_| !outbox.is_empty()) {
            let mut peer = peer.lock().unwrap_or_else(|poison| poison.into_inner());
            for msg in outbox {
                let _ = peer.send(msg);
            }
        }
    }
    let talk = lobby.session_view.is_some() && lobby.open;
    if chat.allow_in_lobby != talk {
        chat.allow_in_lobby = talk;
    }
}
