//! The room of a `poz2-server` session before its match: who sits where, what each teammate
//! brings, and the host's start buttons.
//!
//! - **Confidential loadouts.** The server withholds the other team's army, commanders and
//!   bulletins until the match locks ([`poz2_net::SessionLobby::viewed_from_team`]); those
//!   seats read "Hidden" here. Teammates see each other's picks and can coordinate.
//! - **Publishing.** [`publish_session_loadout`] keeps the seat's loadout on the server in
//!   step with the lobby's, so the loading screen can show it to everyone.
//! - **A borrowed seat.** An online match may need another army than the player's skirmish
//!   setup has; [`field_army`] puts it on the local seat and the seat gets its own army back
//!   once the player is offline again.
//! - **An automatch room.** The server drafted the map and seated both teams, so there is
//!   nothing to start: for thirty seconds the players see who they meet, talk, claim a start
//!   on the map ([`NetMsg::ClaimStartSpot`]) and press Ready.

use poz2_net::{NetMsg, SeatStatus, SessionLobby, SessionPhase, SessionSeat};

use super::widgets::{button, row, set_color, set_text, text};
use super::*;
use crate::SessionPeerBridge;
use crate::chat_ping::{ChatState, entry_label};
use crate::player_cards::{PlayerCardView, PlayerNameLink, compact_badge_text, spawn_odds_bar};

/// Over the main menu, under every sheet the room opens.
const ROOM_Z: i32 = 204;
const ROOM_W: f32 = 1240.0;
/// With the map between the teams.
const AUTOMATCH_ROOM_W: f32 = 1580.0;
const ROOM_MAP_PX: f32 = 300.0;
const CHAT_HINT: &str = "Enter: chat with your team  |  Shift+Enter: everybody";
/// Seats of one team.
const ROOM_ROWS: u8 = 4;
/// Newest chat and server lines shown.
const NOTE_LINES: usize = 4;

// ---------------------------------------------------------------------------------------
// Loadouts
// ---------------------------------------------------------------------------------------

/// Play `code`'s army online: it takes the local seat, with the loadout saved for it.
pub(crate) fn field_army(state: &mut LobbyState, code: &str) {
    if !matches!(state.net, NetMode::Offline) || Faction::from_code(code).is_none() {
        return;
    }
    let idx = local_slot_index(state);
    let Some(seat) = state.lobby.slots.get_mut(idx) else { return };
    if Faction::from_code(&seat.faction_code) == Faction::from_code(code) {
        return;
    }
    let own = std::mem::replace(&mut seat.faction_code, code.to_string());
    state.army_before_online.get_or_insert(own);
    reconcile_loadout(state);
}

/// Give the local seat its skirmish army back.
fn restore_army(state: &mut LobbyState) {
    if !matches!(state.net, NetMode::Offline) {
        return;
    }
    let Some(code) = state.army_before_online.take() else { return };
    let idx = local_slot_index(state);
    if let Some(seat) = state.lobby.slots.get_mut(idx) {
        seat.faction_code = code;
    }
    reconcile_loadout(state);
}

fn names<'a>(rows: impl Iterator<Item = &'a str>) -> String {
    let list: Vec<&str> = rows.collect();
    if list.is_empty() { "none yet".to_string() } else { list.join(", ") }
}

fn commander_names(ids: impl Iterator<Item = u32>) -> String {
    names(ids.filter_map(RetailCommander::by_server_id).map(|row| row.name))
}

fn bulletin_names(ids: impl Iterator<Item = u32>) -> String {
    names(ids.filter_map(RetailBulletin::by_server_id).map(|row| row.name))
}

/// What the active profile brings when it plays `code`, over two lines.
pub(super) fn army_loadout_line(state: &LobbyState, code: &str) -> String {
    let faction = Faction::from_code(code).unwrap_or(Faction::Soviet);
    let loadout = saved_loadout_for(&state.profiles, faction).unwrap_or_else(|| FactionLoadout {
        commanders: faction.default_retail_commanders(),
        bulletins: default_retail_bulletins(faction),
    });
    format!(
        "Commanders: {}\nIntel Bulletins: {}",
        commander_names(loadout.commanders.into_iter()),
        bulletin_names(loadout.bulletins.into_iter().flatten())
    )
}

/// A loadout as a seat publishes it: retail `server_id`s as text.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PublishedLoadout {
    army: String,
    commanders: Vec<String>,
    bulletins: Vec<String>,
}

impl PublishedLoadout {
    fn local(state: &LobbyState) -> Self {
        Self {
            army: local_faction(state).code().to_string(),
            commanders: state.local_retail_commanders.iter().map(u32::to_string).collect(),
            bulletins: state.local_retail_bulletins.iter().flatten().map(u32::to_string).collect(),
        }
    }

    fn same_picks(&self, seat: &SessionSeat) -> bool {
        seat.commanders == self.commanders && seat.bulletins == self.bulletins
    }
}

/// The room's own state.
#[derive(Resource, Default)]
pub(crate) struct SessionRoom {
    /// The player looks at the lobby (its match rules) behind the room.
    minimized: bool,
    /// When the host last pressed Start.
    start_pressed_at: Option<Instant>,
    shown: bool,
    /// The loadout last sent, for this session and team.
    sent: Option<(u64, u8, PublishedLoadout)>,
    /// The map preview shows the session's map instead of the lobby's.
    shows_session_map: bool,
}

impl SessionRoom {
    /// The player wants to see the lobby behind the room.
    pub fn minimized(&self) -> bool {
        self.minimized
    }
}

/// Team 1 of a session fights for the Allies, Team 2 for the Axis.
fn fits_team(army: Faction, team: u8) -> bool {
    army.is_allies() == (team == 0)
}

/// Bring the seat and the lobby's loadout together: take the seat's army when ours does not
/// belong on its team or the server refused it (an automatch seat keeps the queued army),
/// then publish what the seat does not show yet.
fn loadout_to_publish(state: &mut LobbyState, room: &mut SessionRoom, session: &SessionLobby, me: PlayerId) -> Option<NetMsg> {
    if !session.phase.hides_enemy_loadouts() {
        return None;
    }
    let seat = session.seat(me)?;
    let refused = room.sent.as_ref().is_some_and(|(id, team, sent)| {
        (*id, *team) == (session.session_id, seat.team) && sent.same_picks(seat) && sent.army != seat.faction_code
    });
    if refused || session.is_automatch || !fits_team(local_faction(state), seat.team) {
        field_army(state, &seat.faction_code);
    }
    let want = PublishedLoadout::local(state);
    if want.same_picks(seat) && want.army == seat.faction_code {
        return None;
    }
    let key = (session.session_id, seat.team, want.clone());
    if room.sent.as_ref() == Some(&key) {
        return None; // on its way
    }
    room.sent = Some(key);
    Some(NetMsg::SetLoadout {
        faction_code: Some(want.army),
        commanders: Some(want.commanders),
        bulletins: Some(want.bulletins),
    })
}

/// The map preview follows the automatch's map while its room is there.
pub(crate) fn preview_session_map(mut lobby: ResMut<LobbyState>, mut room: ResMut<SessionRoom>, bridge: Res<SessionPeerBridge>) {
    let automatch = bridge.is_attached() && bridge.in_automatch_room();
    let map = lobby.session_start_picks.as_ref().filter(|_| automatch).and_then(|picks| picks.map_path.clone());
    let map = match map {
        Some(map) => map,
        None if room.shows_session_map => lobby.selected_map_path.clone(),
        None => return,
    };
    room.shows_session_map = automatch;
    if lobby.draft_map_path != map {
        lobby.draft_map_path = map;
    }
}

/// Keep the session seat's loadout in step with the lobby's, and hand the seat back its
/// skirmish army once nothing online needs it.
pub(crate) fn publish_session_loadout(
    mut lobby: ResMut<LobbyState>,
    mut room: ResMut<SessionRoom>,
    online: Res<online::OnlineState>,
    bridge: Res<SessionPeerBridge>,
) {
    let Some(peer) = bridge.peer.as_ref() else {
        room.sent = None;
        let idle = lobby.open
            && !online.automatch_open
            && !online.searching()
            && lobby.pending_server_session.is_none()
            && lobby.pending_launch.is_none();
        if idle && lobby.army_before_online.is_some() {
            restore_army(&mut lobby);
        }
        return;
    };
    let mut peer = peer.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(me) = peer.player_id() else { return };
    let Some(session) = peer.lobby().filter(|l| l.phase.hides_enemy_loadouts()).cloned() else { return };
    if let Some(msg) = loadout_to_publish(&mut lobby, &mut room, &session, me) {
        let _ = peer.send(msg);
    }
}

// ---------------------------------------------------------------------------------------
// What the room shows
// ---------------------------------------------------------------------------------------

/// One seat as the local player may see it.
#[derive(Debug, Clone, PartialEq, Default)]
struct SeatView {
    name: String,
    /// Rank, party and country, for a player the server knows.
    rank: String,
    /// The name to open the player's card by; empty without a player.
    link: String,
    state: String,
    army: &'static str,
    /// Retail crest, `None` while the army is hidden or the seat is open.
    crest: Option<&'static str>,
    hidden: bool,
    commanders: String,
    bulletins: String,
}

fn seat_view(session: &SessionLobby, seat: &SessionSeat, me: Option<PlayerId>) -> SeatView {
    if seat.status == SeatStatus::Open && !seat.name.is_empty() {
        // An automatch keeps the seat for this player.
        return SeatView { name: sanitize_display_name(&seat.name), state: "joining...".into(), ..SeatView::default() };
    }
    if seat.status == SeatStatus::Open {
        return SeatView { name: "Open seat".into(), state: "waiting for a player".into(), ..SeatView::default() };
    }
    let mut name = sanitize_display_name(&seat.name);
    // Nobody hosts an automatch.
    if session.lobby_host == Some(seat.player_id) && !session.is_automatch {
        name.push_str("  [Host]");
    }
    if me == Some(seat.player_id) {
        name.push_str("  (you)");
    }
    let state = match (seat.ai_difficulty, seat.status) {
        (Some(level), _) => format!("AI level {level}"),
        (None, SeatStatus::Connected) if seat.ready => READY.into(),
        (None, SeatStatus::Connected) => "In the room".into(),
        _ => "Connection lost".into(),
    };
    let person = seat.ai_difficulty.is_none();
    let rank = seat.card.as_ref().map(|_| compact_badge_text(&PlayerCardView::from_net(seat))).unwrap_or_default();
    let link = if person { seat.name.clone() } else { String::new() };
    // What a computer brings is nobody's pick.
    let picks = |text: String| if person { text } else { String::new() };
    if seat.loadout_hidden() {
        return SeatView {
            name,
            rank,
            link,
            state,
            army: hidden_armies::HIDDEN_LABEL,
            hidden: true,
            commanders: picks("Commanders: Hidden".into()),
            bulletins: picks("Intel Bulletins: Hidden".into()),
            ..SeatView::default()
        };
    }
    let ids = |list: &[String]| list.iter().filter_map(|id| id.parse().ok()).collect::<Vec<u32>>();
    SeatView {
        name,
        rank,
        link,
        state,
        army: faction_label(&seat.faction_code),
        crest: Some(faction_crest_symbol(&seat.faction_code, false)),
        hidden: false,
        commanders: picks(format!("Commanders: {}", commander_names(ids(&seat.commanders).into_iter()))),
        bulletins: picks(format!("Intel Bulletins: {}", bulletin_names(ids(&seat.bulletins).into_iter()))),
    }
}

fn room_seat(session: &SessionLobby, team: u8, row: u8) -> Option<&SessionSeat> {
    session.seats.iter().filter(|s| s.team == team).nth(usize::from(row))
}

/// The side a team is seen to fight on.
fn room_side(session: &SessionLobby, team: u8) -> TeamSide {
    let seats = || session.seats.iter().filter(|s| s.team == team);
    if seats().any(SessionSeat::loadout_hidden) {
        return TeamSide::Mixed;
    }
    TeamSide::of(seats().map(|s| s.faction_code.as_str()))
}

fn room_title(session: &SessionLobby, ping: Option<u32>) -> String {
    let map = session.map.as_deref().filter(|m| !m.is_empty()).map_or("map to be drafted".to_string(), map_stem_title);
    let filled = session.occupied().count();
    let mut line = format!("{}  |  {map}  |  {filled}/{} players", session.team_size.label(), session.seats.len());
    if let Some(ms) = ping {
        line.push_str(&format!("  |  {ms} ms"));
    }
    line
}

/// The state of a seat whose player waits for the others.
const READY: &str = "READY";

fn is_ready(session: &SessionLobby, me: Option<PlayerId>) -> bool {
    me.and_then(|me| session.seat(me)).is_some_and(|seat| seat.ready)
}

/// The banner over an automatch room.
fn countdown_line(session: &SessionLobby, me: Option<PlayerId>) -> String {
    let Some(left_ms) = session.automatch_countdown_ms else {
        return "WAITING FOR EVERYBODY TO JOIN".into();
    };
    let secs = left_ms.div_ceil(1000);
    let todo = match (is_ready(session, me), session.rules.team_start_pick) {
        (true, _) => "YOU ARE READY",
        (false, true) => "PICK YOUR SPAWN & CLICK READY",
        (false, false) => "CLICK READY",
    };
    format!("MATCH STARTS IN {:02}:{:02} \u{2014} {todo}", secs / 60, secs % 60)
}

/// What happens next in an automatch room, and what leaving it does.
fn automatch_status(session: &SessionLobby) -> String {
    let people = || session.seats.iter().filter(|s| s.ai_difficulty.is_none());
    let (ready, all) = (people().filter(|s| s.ready).count(), people().count());
    let vs_ai = session.seats.iter().any(|s| s.ai_difficulty.is_some());
    let cost = if vs_ai { "" } else { " and costs you Elo" };
    format!("{ready} of {all} ready. Leaving the room calls the match off for everybody{cost}.")
}

/// What happens next, told to the player who can make it happen.
fn room_status(session: &SessionLobby, me: Option<PlayerId>) -> String {
    let open = session.seats.iter().filter(|s| s.status == SeatStatus::Open).count();
    let host = session.lobby_host.and_then(|id| session.seat(id)).map(|s| sanitize_display_name(&s.name));
    let hosting = me.is_some() && session.lobby_host == me;
    if session.is_automatch {
        return automatch_status(session);
    }
    if session.launch_countdown_ms.is_some() {
        return "The match is about to start. Any player can cancel.".into();
    }
    if session.phase == SessionPhase::Drafting {
        return "The draft is running: ready up on the draft board.".into();
    }
    match (hosting, open) {
        (true, 0) => "Every seat is taken: draft teams and the map, or start now.".into(),
        (true, n) => format!("Waiting for {n} more player(s). You can start once both teams have one."),
        (false, _) => format!("{} starts the match.", host.unwrap_or_else(|| "The host".into())),
    }
}

/// Enabled for the lobby host only, and only when the server would accept it.
fn can_start(session: &SessionLobby, me: Option<PlayerId>) -> (bool, bool) {
    let host = me.is_some() && session.lobby_host == me && teams_open(session) && session.launch_countdown_ms.is_none();
    let full = session.seats.iter().all(|s| s.status != SeatStatus::Open);
    let both = (0..2).all(|team| session.occupied().any(|s| s.team == team));
    let legal = session.army_conflict().is_none();
    (host && full && session.team_size != poz2_net::TeamSize::OneVOne, host && both && legal)
}

/// Whether players still change teams: before the draft and the match, and not in an automatch.
fn teams_open(session: &SessionLobby) -> bool {
    session.phase == SessionPhase::Lobby && !session.is_automatch
}

/// The player the lobby host may move to the other team from this seat.
fn movable(session: &SessionLobby, me: Option<PlayerId>, team: u8, row: u8) -> Option<PlayerId> {
    let seat = room_seat(session, team, row)?;
    let host = me.is_some() && session.lobby_host == me && teams_open(session);
    (host && me != Some(seat.player_id) && seat.ai_difficulty.is_none() && seat.status == SeatStatus::Connected)
        .then_some(seat.player_id)
}

/// Why this room cannot start: different builds, or armies that may not fight each other.
fn room_warning(lobby: &LobbyState, session: &SessionLobby) -> String {
    let armies = || session.army_conflict().filter(|_| !session.is_automatch);
    lobby.version_mismatch_banner().or_else(|| armies().map(|why| format!("CANNOT START: {why}."))).unwrap_or_default()
}

// ---------------------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------------------

#[derive(Component)]
pub(crate) struct SessionRoomRoot;

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoomButton {
    /// Index into [`Faction::all`].
    Army(u8),
    /// The local player goes to the other team.
    SwitchTeam,
    /// The host sends the player in seat `(team, row)` to the other team.
    Move(u8, u8),
    EditLoadout,
    StartDraft,
    StartNow,
    /// Any player, while the start is counted down to.
    CancelStart,
    DraftBoard,
    /// Ready for the automatch, or not after all.
    Ready,
    /// Look at the lobby behind the room, and come back.
    Minimize,
    Open,
    Leave,
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoomText {
    Title,
    Status,
    Warning,
    Notes,
    Countdown,
    ReadyLabel,
    TeamTitle(u8),
    Name(u8, u8),
    Rank(u8, u8),
    State(u8, u8),
    Army(u8, u8),
    Badge(u8, u8),
    Commanders(u8, u8),
    Bulletins(u8, u8),
}

/// Parts that look different in an automatch room.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RoomPart {
    Panel,
    Header,
    Countdown,
    Map,
    /// Which army to play: an automatch has settled that.
    Armies,
    /// The chat under the teams; an automatch has it under the map.
    Chat,
}

#[derive(Component, Clone, Copy)]
pub(crate) struct RoomCard(u8, u8);

#[derive(Component, Clone, Copy)]
pub(crate) struct RoomCrest(u8, u8);

#[derive(Component, Clone, Copy)]
pub(crate) struct RoomTeamHeader(u8);

/// The lobby banner's way back to a room the player put aside; hidden without one.
pub(super) fn spawn_room_opener(banner: &mut ChildBuilder<'_>) {
    banner
        .spawn(Node { flex_shrink: 0.0, ..default() })
        .with_children(|r| button(r, RoomButton::Open, "MATCH ROOM", (), Val::Px(140.0), 36.0, 14.0, GO, GO_EDGE));
}

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), ..default() }
}

pub(crate) fn spawn_session_room(mut commands: Commands) {
    commands
        .spawn((
            SessionRoomRoot,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: Display::None,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(STEEL_BG),
            FocusPolicy::Block,
            GlobalZIndex(ROOM_Z),
        ))
        .with_children(|root| {
            spawn_atmosphere(root);
            root.spawn((
                RoomPart::Panel,
                Node {
                    width: Val::Px(ROOM_W),
                    max_width: Val::Percent(96.0),
                    max_height: Val::Percent(96.0),
                    padding: UiRect::all(Val::Px(14.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    overflow: Overflow::clip(),
                    ..column(8.0)
                },
                BackgroundColor(PANEL_BG),
                BorderColor(STEEL_EDGE),
            ))
            .with_children(|panel| {
                panel
                    .spawn((RoomPart::Header, Node { width: Val::Percent(100.0), flex_shrink: 0.0, ..default() }))
                    .with_children(|top| spawn_paper_header(top, "MATCH ROOM"));
                text(panel, "", 16.0, BRASS, None, RoomText::Title);
                panel
                    .spawn((
                        RoomPart::Countdown,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(44.0),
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
                    .with_children(|bar| text(bar, "", 20.0, PAPER, None, RoomText::Countdown));
                spawn_odds_bar(panel, Val::Percent(100.0));
                panel
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(12.0),
                        align_items: AlignItems::FlexStart,
                        ..default()
                    })
                    .with_children(|teams| {
                        spawn_team(teams, 0);
                        spawn_room_map(teams);
                        spawn_team(teams, 1);
                    });
                panel.spawn((RoomPart::Armies, row(6.0))).with_children(|r| {
                    text(r, "Your army", 13.0, BRASS, Some(76.0), ());
                    for (i, army) in Faction::all().iter().enumerate() {
                        button(r, RoomButton::Army(i as u8), faction_label(army.code()), (), Val::Px(112.0), 34.0, 13.0, ROW_BG, STEEL_EDGE);
                    }
                    r.spawn(Node { flex_grow: 1.0, ..default() });
                    button(r, RoomButton::SwitchTeam, "Switch Team", (), Val::Px(150.0), 34.0, 14.0, ROW_BG, BRASS);
                });
                text(panel, "", 14.0, PAPER, None, RoomText::Status);
                text(panel, "", 13.0, VERSION_RED_EDGE, None, RoomText::Warning);
                panel.spawn((RoomPart::Chat, Node { flex_shrink: 0.0, ..column(4.0) })).with_children(|chat| {
                    text(chat, "", 12.0, MUTED, None, RoomText::Notes);
                    text(chat, CHAT_HINT, 11.0, MUTED, None, ());
                });
                panel.spawn(row(8.0)).with_children(|r| {
                    button(r, RoomButton::Leave, "Leave Room", (), Val::Px(150.0), 44.0, 14.0, Color::srgb(0.42, 0.12, 0.10), STEEL_EDGE);
                    button(r, RoomButton::Minimize, "Match Rules", (), Val::Px(150.0), 44.0, 14.0, ROW_BG, STEEL_EDGE);
                    button(r, RoomButton::EditLoadout, "Edit Loadout", (), Val::Px(150.0), 44.0, 14.0, ROW_BG, BRASS);
                    r.spawn(Node { flex_grow: 1.0, ..default() });
                    button(r, RoomButton::DraftBoard, "Draft Board", (), Val::Px(180.0), 44.0, 15.0, GO, GO_EDGE);
                    button(r, RoomButton::StartDraft, "Draft Teams & Map", (), Val::Px(210.0), 44.0, 15.0, ROW_BG, GO_EDGE);
                    button(r, RoomButton::StartNow, "START MATCH", (), Val::Px(210.0), 44.0, 17.0, GO, GO_EDGE);
                    let cancel = (start_countdown::CANCEL_LABEL, start_countdown::CANCEL_BG);
                    button(r, RoomButton::CancelStart, cancel.0, (), Val::Px(210.0), 44.0, 17.0, cancel.1, GO_EDGE);
                    button(r, RoomButton::Ready, "", RoomText::ReadyLabel, Val::Px(210.0), 44.0, 17.0, GO, GO_EDGE);
                });
            });
        });
}

/// The automatch's map between the teams, with the starts of the player's side to click.
fn spawn_room_map(teams: &mut ChildBuilder<'_>) {
    let node = Node { width: Val::Px(ROOM_MAP_PX + 2.0 * MAP_FRAME_PAD), flex_shrink: 0.0, display: Display::None, ..column(6.0) };
    teams.spawn((RoomPart::Map, node)).with_children(|col| {
        spawn_minimap_with(col, true, ROOM_MAP_PX, true);
        // Fixed heights: a column of wrapping lines takes room for its narrowest wrap. The log
        // is cut at the top, so the newest line stays in sight.
        let lines = |height: f32, end: JustifyContent| Node {
            height: Val::Px(height),
            flex_shrink: 0.0,
            overflow: Overflow::clip(),
            justify_content: end,
            ..column(0.0)
        };
        col.spawn(lines(32.0, JustifyContent::FlexStart)).with_children(|hint| {
            let how = "Click a numbered start to claim it. Click your own again to give it back.";
            text(hint, how, 12.0, MUTED, None, ());
        });
        col.spawn(lines(66.0, JustifyContent::FlexEnd))
            .with_children(|log| text(log, "", 12.0, PAPER, None, RoomText::Notes));
        text(col, CHAT_HINT, 11.0, MUTED, Some(ROOM_MAP_PX), ());
    });
}

fn spawn_team(teams: &mut ChildBuilder<'_>, team: u8) {
    teams
        .spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(6.0) })
        .with_children(|col| {
            col.spawn((
                RoomTeamHeader(team),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(32.0),
                    flex_shrink: 0.0,
                    align_items: AlignItems::Center,
                    padding: UiRect::horizontal(Val::Px(12.0)),
                    ..default()
                },
                Chrome::Plate(Plate::Banner),
                BackgroundColor(TeamSide::Mixed.color()),
                BorderColor(MILITARY_BRASS),
            ))
            .with_children(|bar| text(bar, "", 16.0, PAPER, None, RoomText::TeamTitle(team)));
            (0..ROOM_ROWS).for_each(|seat| spawn_card(col, team, seat));
        });
}

fn spawn_card(col: &mut ChildBuilder<'_>, team: u8, seat: u8) {
    col.spawn((
        RoomCard(team, seat),
        Node {
            width: Val::Percent(100.0),
            min_height: Val::Px(92.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(12.0),
            padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
            border: UiRect::all(Val::Px(1.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        Chrome::Plate(Plate::Seat),
        BackgroundColor(ROW_BG),
        BorderColor(STEEL_EDGE),
    ))
    .with_children(|card| {
        card.spawn(Node {
            width: Val::Px(56.0),
            height: Val::Px(56.0),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        })
        .with_children(|frame| {
            frame.spawn((
                RoomCrest(team, seat),
                ImageNode::new(TRANSPARENT_IMAGE_HANDLE),
                fill_image_node(),
                PickingBehavior::IGNORE,
            ));
            text(frame, "", 34.0, MUTED, None, RoomText::Badge(team, seat));
        });
        card.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(2.0) })
            .with_children(|info| {
                info.spawn(Node { column_gap: Val::Px(10.0), align_items: AlignItems::Center, ..default() }).with_children(|line| {
                    let link = (RoomText::Name(team, seat), PlayerNameLink::default(), Interaction::default());
                    text(line, "", 16.0, PAPER, None, link);
                    text(line, "", 13.0, GO_EDGE, None, RoomText::Rank(team, seat));
                });
                info.spawn(Node { column_gap: Val::Px(12.0), ..default() }).with_children(|line| {
                    text(line, "", 12.0, BRASS, None, RoomText::Army(team, seat));
                    text(line, "", 12.0, MUTED, None, RoomText::State(team, seat));
                });
                text(info, "", 11.0, PAPER, None, RoomText::Commanders(team, seat));
                text(info, "", 11.0, MUTED, None, RoomText::Bulletins(team, seat));
            });
        button(card, RoomButton::Move(team, seat), "Move", (), Val::Px(58.0), 28.0, 12.0, ROW_BG, BRASS);
    });
}

pub(crate) fn handle_room_buttons(
    clicks: Query<(&RoomButton, &Interaction), Changed<Interaction>>,
    mut lobby: ResMut<LobbyState>,
    mut room: ResMut<SessionRoom>,
    mut bridge: ResMut<SessionPeerBridge>,
) {
    for (button, interaction) in &clicks {
        if *interaction != Interaction::Pressed || !lobby.open || !bridge.is_attached() {
            continue;
        }
        let send = |bridge: &SessionPeerBridge, msg: NetMsg| {
            if let Some(peer) = &bridge.peer {
                let _ = peer.lock().unwrap_or_else(|poison| poison.into_inner()).send(msg);
            }
        };
        match button {
            RoomButton::Army(i) => {
                if let Some(army) = Faction::all().get(usize::from(*i)) {
                    field_army(&mut lobby, army.code());
                }
            }
            RoomButton::SwitchTeam => send(&bridge, NetMsg::SwitchTeam { player_id: None }),
            RoomButton::Move(team, row) => {
                let me = bridge.peer.as_ref().and_then(|p| p.lock().unwrap_or_else(|poison| poison.into_inner()).player_id());
                if let Some(id) = bridge.lobby.as_ref().and_then(|session| movable(session, me, *team, *row)) {
                    send(&bridge, NetMsg::SwitchTeam { player_id: Some(id) });
                }
            }
            RoomButton::EditLoadout => open_loadout(&mut lobby, 0),
            RoomButton::StartDraft => {
                let mode = lobby.ranked.mode;
                send(&bridge, NetMsg::StartDraft { mode });
            }
            RoomButton::StartNow => {
                room.start_pressed_at = Some(Instant::now());
                send(&bridge, NetMsg::ForceStart);
            }
            // It takes the place of Start, under the second press of a double click.
            RoomButton::CancelStart if start_countdown::is_double_click(room.start_pressed_at) => {}
            RoomButton::CancelStart => send(&bridge, NetMsg::CancelStart),
            RoomButton::DraftBoard => lobby.ranked.open = true,
            RoomButton::Ready => {
                let me = bridge.peer.as_ref().and_then(|p| p.lock().unwrap_or_else(|poison| poison.into_inner()).player_id());
                let ready = bridge.lobby.as_ref().is_some_and(|session| is_ready(session, me));
                send(&bridge, NetMsg::SetReady { ready: !ready });
            }
            RoomButton::Minimize => room.minimized = true,
            RoomButton::Open => room.minimized = false,
            RoomButton::Leave => {
                bridge.detach();
                lobby.status_text = "Left the room.".into();
            }
        }
    }
}

/// Show the room while a session gathers its players, and everything in it.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync_session_room(
    lobby: Res<LobbyState>,
    mut chat: ResMut<ChatState>,
    icons: Option<Res<UiIconBank>>,
    bridge: Res<SessionPeerBridge>,
    mut room: ResMut<SessionRoom>,
    mut online: ResMut<online::OnlineState>,
    mut nodes: ParamSet<(
        Query<&mut Node, With<SessionRoomRoot>>,
        Query<(&RoomCard, &mut Node)>,
        Query<(&RoomButton, &Interaction, &mut Node, &mut BackgroundColor, &mut BorderColor)>,
        Query<(&RoomPart, &mut Node)>,
    )>,
    mut headers: Query<(&RoomTeamHeader, &mut BackgroundColor), Without<RoomButton>>,
    mut crests: Query<(&RoomCrest, &mut ImageNode)>,
    mut texts: Query<(&RoomText, &mut Text, &mut TextColor, Option<&Interaction>, Option<&mut PlayerNameLink>)>,
) {
    let me = bridge.peer.as_ref().and_then(|p| p.lock().unwrap_or_else(|poison| poison.into_inner()).player_id());
    let link = bridge.link_status().filter(|_| lobby.open && !bridge.world_ready && !bridge.awaiting_launch);
    let session = link.and_then(|(ping, session)| Some((ping, session.filter(|l| l.phase.hides_enemy_loadouts())?)));
    if session.is_none() {
        room.minimized = false;
    }
    let shown = session.is_some() && !room.minimized;
    if shown && !room.shown {
        online.browser_open = false;
        online.automatch_open = false;
    }
    if room.shown != shown {
        room.shown = shown;
    }
    if chat.allow_in_lobby != shown {
        chat.allow_in_lobby = shown;
    }
    for mut node in &mut nodes.p0() {
        set_display(&mut node, shown);
    }
    let automatch = session.is_some_and(|(_, l)| l.is_automatch);
    for (part, mut node) in &mut nodes.p3() {
        match part {
            RoomPart::Panel => {
                let width = Val::Px(if automatch { AUTOMATCH_ROOM_W } else { ROOM_W });
                if node.width != width {
                    node.width = width;
                }
            }
            RoomPart::Countdown | RoomPart::Map => set_display(&mut node, automatch),
            RoomPart::Header | RoomPart::Armies | RoomPart::Chat => set_display(&mut node, !automatch),
        }
    }
    let ready = session.is_some_and(|(_, l)| is_ready(l, me));
    let army = local_faction(&lobby);
    let my_team = session.and_then(|(_, l)| Some(l.seat(me?)?.team));
    let (draft, start) = session.map_or((false, false), |(_, l)| can_start(l, me));
    let counting = session.is_some_and(|(_, l)| l.launch_countdown_ms.is_some());
    let drafting = session.is_some_and(|(_, l)| l.phase == SessionPhase::Drafting);
    for (kind, interaction, mut node, mut bg, mut edge) in &mut nodes.p2() {
        let (fill, border, visible) = match kind {
            RoomButton::Army(i) => {
                let row = Faction::all().get(usize::from(*i)).copied();
                let fits = !automatch && my_team.zip(row).is_some_and(|(team, row)| fits_team(row, team));
                if row == Some(army) { (GO, GO_EDGE, fits) } else { (ROW_BG, STEEL_EDGE, fits) }
            }
            RoomButton::SwitchTeam => {
                (ROW_BG, BRASS, my_team.is_some() && session.is_some_and(|(_, l)| teams_open(l)))
            }
            RoomButton::Move(team, row) => {
                (ROW_BG, BRASS, session.is_some_and(|(_, l)| movable(l, me, *team, *row).is_some()))
            }
            RoomButton::EditLoadout => (ROW_BG, BRASS, my_team.is_some()),
            RoomButton::StartDraft => (ROW_BG, GO_EDGE, draft),
            RoomButton::StartNow => (GO, GO_EDGE, start),
            RoomButton::CancelStart => (start_countdown::CANCEL_BG, GO_EDGE, counting && my_team.is_some()),
            RoomButton::DraftBoard => (GO, GO_EDGE, drafting),
            RoomButton::Ready if ready => (ROW_BG, STEEL_EDGE, automatch),
            RoomButton::Ready => (GO, GO_EDGE, automatch && my_team.is_some()),
            RoomButton::Minimize => (ROW_BG, STEEL_EDGE, !automatch),
            RoomButton::Open => (GO, GO_EDGE, session.is_some()),
            RoomButton::Leave => (Color::srgb(0.42, 0.12, 0.10), STEEL_EDGE, true),
        };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
        set_display(&mut node, visible);
    }
    let Some((ping, session)) = session.filter(|_| shown) else { return };
    let view = |team, row| room_seat(session, team, row).map(|seat| seat_view(session, seat, me)).unwrap_or_default();
    for (card, mut node) in &mut nodes.p1() {
        set_display(&mut node, room_seat(session, card.0, card.1).is_some());
    }
    for (header, mut bg) in &mut headers {
        bg.set_if_neq(BackgroundColor(room_side(session, header.0).color().with_alpha(0.88)));
    }
    if let Some(icons) = icons.as_deref() {
        for (crest, mut image) in &mut crests {
            apply_icon_symbol(&mut image, icons, view(crest.0, crest.1).crest);
        }
    }
    for (role, mut label, mut color, interaction, link) in &mut texts {
        let (value, tint) = match *role {
            RoomText::Title => (room_title(session, ping), BRASS),
            RoomText::Status => (room_status(session, me), PAPER),
            RoomText::Warning => (room_warning(&lobby, session), VERSION_RED_EDGE),
            RoomText::Notes => (recent_notes(&chat), MUTED),
            RoomText::Countdown => (countdown_line(session, me), PAPER),
            RoomText::ReadyLabel => (if ready { "NOT READY" } else { READY }.to_string(), BUTTON_TEXT),
            RoomText::TeamTitle(team) => (team_sides::team_title(team, room_side(session, team)), PAPER),
            RoomText::Name(team, row) => {
                let seat = view(team, row);
                let hot = !seat.link.is_empty() && interaction.is_some_and(|i| *i != Interaction::None);
                if let Some(mut link) = link {
                    link.set_if_neq(PlayerNameLink(seat.link));
                }
                (seat.name, if hot { GO_EDGE } else { PAPER })
            }
            RoomText::Rank(team, row) => (view(team, row).rank, GO_EDGE),
            RoomText::State(team, row) => {
                let state = view(team, row).state;
                let tint = if state == READY { ONLINE } else { MUTED };
                (state, tint)
            }
            RoomText::Army(team, row) => {
                let seat = view(team, row);
                (seat.army.to_string(), if seat.hidden { MUTED } else { BRASS })
            }
            RoomText::Badge(team, row) => {
                (if view(team, row).hidden { hidden_armies::HIDDEN_BADGE } else { "" }.to_string(), MUTED)
            }
            RoomText::Commanders(team, row) => (view(team, row).commanders, PAPER),
            RoomText::Bulletins(team, row) => (view(team, row).bulletins, MUTED),
        };
        set_text(&mut label, value);
        set_color(&mut color, tint);
    }
}

/// The newest chat and server lines: why a start was refused, who said what.
fn recent_notes(chat: &ChatState) -> String {
    let from = chat.messages.len().saturating_sub(NOTE_LINES);
    let lines: Vec<String> = chat.messages[from..]
        .iter()
        .map(|entry| match entry.sender.as_str() {
            "" | "SYSTEM" => entry.text.clone(),
            _ => entry_label(entry).0,
        })
        .collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_chrome_tests::{cut_texts, overlap, rect_of, ui_app, with};
    use crate::player_cards::PlayerCardRegistry;
    use poz2_net::{GamePeer, GameServer, PeerConfig, PrivateEloStore, SessionConfig, TeamSize};
    use std::time::{Duration, Instant};

    fn server(size: TeamSize) -> GameServer {
        let cfg = SessionConfig { team_size: size, tick_hz: 0, ..SessionConfig::default() };
        GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap()
    }

    fn join(server: &GameServer, name: &str) -> GamePeer {
        let cfg = PeerConfig { name: name.into(), ..PeerConfig::default() };
        let mut peer = GamePeer::connect(&server.local_addr().to_string(), cfg).unwrap();
        wait(|| {
            peer.poll();
            peer.player_id().is_some()
        });
        peer
    }

    #[track_caller]
    fn wait(mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The lobby app with the room's systems, connected to `server` as `name`.
    fn room_app(server: &GameServer, name: &str, w: f32, h: f32) -> App {
        let mut app = ui_app(w, h);
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true));
        app.init_resource::<ChatState>().init_resource::<SessionRoom>().init_resource::<online::OnlineState>();
        app.add_event::<crate::audio::GameSfx>();
        let mut bridge = SessionPeerBridge::default();
        bridge.attach(join(server, name));
        app.insert_resource(bridge);
        app.add_systems(Startup, (spawn_session_room, start_countdown::spawn_countdown_bar));
        app.add_systems(
            Update,
            (
                pump,
                handle_m41_lobby_panels,
                publish_session_loadout,
                preview_session_map,
                handle_room_buttons,
                start_countdown::handle_countdown_button,
                sync_session_room,
                start_countdown::sync_countdown_bar,
                show_odds,
                crate::player_cards::sync_odds_bars,
                fit_lobby_button_labels,
            )
                .chain(),
        );
        app.init_resource::<PlayerCardRegistry>();
        app
    }

    /// The part of `drive_session_peer` the room needs.
    fn pump(mut bridge: ResMut<SessionPeerBridge>, mut state: ResMut<LobbyState>, mut chat: ResMut<ChatState>) {
        let claim = state.take_start_claim();
        let news = bridge.peer.as_ref().map(|peer| {
            let mut peer = peer.lock().unwrap();
            if let Some(spot_index) = claim {
                peer.send(NetMsg::ClaimStartSpot { spot_index }).unwrap();
            }
            let events = peer.poll();
            for event in &events {
                if let poz2_net::PeerEvent::Net(NetMsg::Error { message }) = event {
                    chat.push_incoming("SYSTEM".into(), format!("Session host: {message}"), false);
                }
            }
            let mut picks = events.into_iter().filter_map(|event| match event {
                poz2_net::PeerEvent::Net(NetMsg::TeamStartPicks { picks, .. }) => Some(picks),
                _ => None,
            });
            (picks.next_back(), peer.lobby().cloned(), peer.player_id())
        });
        let Some((picks, lobby, me)) = news else { return };
        if let Some(picks) = picks {
            bridge.team_start_picks = picks;
        }
        if let Some(lobby) = lobby {
            bridge.set_lobby(lobby);
        }
        state.session_start_picks = bridge.session_start_picks(me, &state.catalog);
    }

    fn show_odds(bridge: Res<SessionPeerBridge>, mut cards: ResMut<PlayerCardRegistry>) {
        if let Some(session) = &bridge.lobby {
            cards.show_session(session);
        }
    }

    #[track_caller]
    fn update_until(app: &mut App, mut done: impl FnMut(&App) -> bool) {
        let start = Instant::now();
        while !done(app) {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            app.update();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    const LONG: &str = "Oberstleutnant Wolfgang Longname";

    /// A room of a matchmaker's match; each player has a rating.
    fn automatch(size: TeamSize, names: &[&str]) -> GameServer {
        let seat = |(i, name): (usize, &&str)| poz2_net::ReservedSeat {
            name: (*name).into(),
            team: (i % 2) as u8,
            faction_code: ["soviet", "german"][i % 2].into(),
            card: Some(poz2_net::PlayerCard {
                name: (*name).into(),
                verified: true,
                country_code: Some("US".into()),
                party_tag: Some(1),
                mode_elo: 1500.0 + 10.0 * i as f64,
                rank: 14,
                ..Default::default()
            }),
            ..Default::default()
        };
        let plan = poz2_net::AutomatchPlan {
            map: "8p_a_map_with_quite_a_long_name".into(),
            seats: names.iter().enumerate().map(seat).collect(),
            vs_ai: names.len() < size.seats(),
            ai_difficulty: 16,
            ..Default::default()
        };
        let cfg = SessionConfig {
            team_size: size,
            tick_hz: 0,
            rules: poz2_sim::MatchRules::default().with_team_pick(),
            automatch: Some(plan),
            ..SessionConfig::default()
        };
        GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap()
    }

    fn room_button(app: &mut App, want: RoomButton) -> Entity {
        let all = with::<RoomButton>(app);
        all.into_iter().find(|e| app.world().get::<RoomButton>(*e) == Some(&want)).unwrap()
    }

    /// Not a whole frame: without a cursor over it, Bevy's focus pass lifts the press.
    fn press(app: &mut App, entity: Entity) {
        app.world_mut().entity_mut(entity).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        app.world_mut().entity_mut(entity).insert(Interaction::None);
    }

    fn text_of(app: &mut App, want: RoomText) -> String {
        let all = with::<RoomText>(app);
        let found = all.into_iter().find(|e| app.world().get::<RoomText>(*e) == Some(&want)).unwrap();
        app.world().get::<Text>(found).unwrap().0.clone()
    }

    fn spot(app: &mut App, k: u8) -> Entity {
        let all = with::<M41LobbyButton>(app);
        all.into_iter().find(|e| app.world().get::<M41LobbyButton>(*e) == Some(&M41LobbyButton::StartSpot(k))).unwrap()
    }

    /// Countdown, start pins, ready and team chat of an automatch, against a real session.
    #[test]
    fn an_automatch_room_counts_down_and_takes_a_start_and_a_ready() {
        let server = automatch(TeamSize::TwoVTwo, &["Ann", "Bob"]);
        let mut app = room_app(&server, "Ann", 1920.0, 1080.0);
        let team = |app: &App| app.world().resource::<LobbyState>().session_start_picks.is_some();
        update_until(&mut app, team);
        assert!(app.world().resource::<ChatState>().allow_in_lobby, "Enter talks to the team here");
        let _bob = join(&server, "Bob");
        update_until(&mut app, |app| {
            let bridge = app.world().resource::<SessionPeerBridge>();
            bridge.lobby.as_ref().is_some_and(|l| l.automatch_countdown_ms.is_some() && l.occupied().count() == 4)
        });
        app.update();
        let line = text_of(&mut app, RoomText::Countdown);
        assert!(line.starts_with("MATCH STARTS IN 00:"), "{line}");
        assert!(line.ends_with("PICK YOUR SPAWN & CLICK READY"), "{line}");
        assert_eq!(text_of(&mut app, RoomText::Rank(0, 0)), "[P1] R14 \u{2605} [US]");
        assert_eq!(text_of(&mut app, RoomText::State(0, 1)), "AI level 16");
        assert!(text_of(&mut app, RoomText::Status).contains("0 of 2 ready"));

        // A click on a pin claims the start; another gives it back.
        app.world_mut().resource_mut::<LobbyState>().start_spots = Some(StartSpotLayout {
            map_path: "maps/test.sgb".into(),
            sides: [vec![(-10.0, -10.0), (10.0, -10.0)], vec![(-10.0, 10.0), (10.0, 10.0)]],
            width: 40.0,
            height: 40.0,
        });
        app.update();
        let pin = |app: &App| app.world().resource::<LobbyState>().start_pin(1);
        let second = spot(&mut app, 1);
        assert_eq!(app.world().get::<Node>(second).unwrap().display, Display::Flex);
        assert_eq!(pin(&app), StartPin::Open);
        press(&mut app, second);
        update_until(&mut app, |app| pin(app) == StartPin::Mine);
        press(&mut app, second);
        update_until(&mut app, |app| pin(app) == StartPin::Open);

        let ready = room_button(&mut app, RoomButton::Ready);
        for want in [true, false, true] {
            press(&mut app, ready);
            update_until(&mut app, |_| server.lobby().seats[0].ready == want);
            for _ in 0..200 {
                app.update();
                if text_of(&mut app, RoomText::Countdown).ends_with("YOU ARE READY") == want {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(text_of(&mut app, RoomText::Countdown).ends_with("YOU ARE READY"), want);
        }

        let leave = room_button(&mut app, RoomButton::Leave);
        press(&mut app, leave);
        app.update();
        assert!(!app.world().resource::<ChatState>().allow_in_lobby, "the menu has its Enter back");
        assert!(!app.world().resource::<SessionPeerBridge>().is_attached());
    }

    fn all_text(app: &mut App) -> String {
        let texts = with::<RoomText>(app);
        texts.iter().map(|e| app.world().get::<Text>(*e).unwrap().0.clone()).collect::<Vec<_>>().join("\n")
    }

    /// Two real clients on a real server: each publishes its loadout, neither can read the
    /// other's, and the match start gives both up.
    #[test]
    fn a_seat_publishes_its_loadout_and_the_enemy_stays_hidden_until_the_start() {
        let server = server(TeamSize::OneVOne);
        let mut app = room_app(&server, "Ann", 1920.0, 1080.0);
        let mut foe = join(&server, "Bob");
        let commanders: Vec<String> = Faction::Okw.default_retail_commanders().iter().map(u32::to_string).collect();
        foe.send(NetMsg::SetLoadout {
            faction_code: Some("west_german".into()),
            commanders: Some(commanders.clone()),
            bulletins: Some(vec!["7".into()]),
        })
        .unwrap();
        let mine: Vec<String> =
            app.world().resource::<LobbyState>().local_retail_commanders.iter().map(u32::to_string).collect();
        update_until(&mut app, |_| {
            let full = server.lobby();
            full.seats[0].commanders == mine && full.seats[1].commanders == commanders
        });
        wait(|| {
            foe.poll();
            foe.lobby().unwrap().occupied().count() == 2
        });
        assert!(foe.lobby().unwrap().seats[0].loadout_hidden(), "Bob cannot read Ann's picks");
        for _ in 0..5 {
            app.update();
        }
        let shown = all_text(&mut app);
        assert!(shown.contains("Bob") && shown.contains("Commanders: Hidden"), "{shown}");
        assert!(!shown.contains("OKW"), "{shown}");
        let own = RetailCommander::by_server_id(mine[0].parse().unwrap()).unwrap().name;
        assert!(shown.contains(own), "the player sees their own picks: {shown}");

        // Ann is the host: Start Match is lit, and the start unmasks the lobby.
        let start = with::<RoomButton>(&mut app)
            .into_iter()
            .find(|e| app.world().get::<RoomButton>(*e) == Some(&RoomButton::StartNow))
            .unwrap();
        assert_eq!(app.world().get::<Node>(start).unwrap().display, Display::Flex);
        app.world_mut().entity_mut(start).insert(Interaction::Pressed);
        // Not a whole frame: without a cursor over it, Bevy's focus pass lifts the press.
        app.world_mut().run_schedule(Update);
        update_until(&mut app, |app| {
            let lobby = app.world().resource::<SessionPeerBridge>().lobby.as_ref().unwrap();
            lobby.phase == SessionPhase::InMatch && lobby.seats[1].commanders == commanders
        });
    }

    /// The host's Start counts down in everybody's room, everybody has the button that calls it
    /// off, and everybody reads who pressed it.
    #[test]
    fn any_player_of_a_room_can_cancel_the_countdown() {
        use start_countdown::{CancelStartButton, CountdownLine};
        let server = server(TeamSize::TwoVTwo);
        let mut host = room_app(&server, "Ann", 1920.0, 1080.0);
        let mut guest = room_app(&server, "Bob", 1280.0, 720.0);
        let seconds = |app: &App| app.world().resource::<SessionPeerBridge>().lobby.as_ref().and_then(|l| l.launch_countdown_ms);
        let both = |host: &mut App, guest: &mut App, done: &dyn Fn(&App) -> bool| {
            update_until(host, |app| done(app));
            update_until(guest, |app| done(app));
            (0..4).for_each(|_| [&mut *host, &mut *guest].into_iter().for_each(App::update));
        };
        both(&mut host, &mut guest, &|app| {
            app.world().resource::<SessionPeerBridge>().lobby.as_ref().is_some_and(|l| l.occupied().count() == 2)
        });
        let visible = |app: &mut App, want: RoomButton| {
            let button = room_button(app, want);
            rect_of(app.world(), button).is_some()
        };
        let bar = |app: &mut App| {
            let (line, button) = (with::<CountdownLine>(app)[0], with::<CancelStartButton>(app)[0]);
            let shown = rect_of(app.world(), line).map(|_| app.world().get::<Text>(line).unwrap().0.clone());
            (shown, rect_of(app.world(), button).is_some())
        };
        assert!(visible(&mut host, RoomButton::StartNow) && !visible(&mut host, RoomButton::CancelStart));
        assert_eq!(bar(&mut host), (None, false));

        for from_the_bar in [false, true] {
            let start = room_button(&mut host, RoomButton::StartNow);
            press(&mut host, start);
            both(&mut host, &mut guest, &|app| seconds(app).is_some());
            for app in [&mut host, &mut guest] {
                let (line, button) = bar(app);
                assert!(line.is_some_and(|line| line.starts_with("STARTING IN ")) && button);
                assert!(visible(app, RoomButton::CancelStart) && !visible(app, RoomButton::StartNow));
                assert!(text_of(app, RoomText::Status).contains("Any player can cancel"));
                assert_eq!(cut_texts(app), Vec::<String>::new());
            }
            let cancel = if from_the_bar {
                with::<CancelStartButton>(&mut guest)[0]
            } else {
                room_button(&mut guest, RoomButton::CancelStart)
            };
            press(&mut guest, cancel);
            both(&mut host, &mut guest, &|app| seconds(app).is_none());
            for app in [&mut host, &mut guest] {
                assert_eq!(bar(app), (Some("Start cancelled by Bob".into()), false));
                assert!(!visible(app, RoomButton::CancelStart));
            }
            assert!(visible(&mut host, RoomButton::StartNow), "ready to start again");
            assert_eq!(server.lobby().phase, SessionPhase::Lobby);
        }
    }

    /// The seat's army follows its team, and the skirmish setup comes back afterwards.
    #[test]
    fn the_seat_borrows_an_army_that_fits_its_team_and_returns_it() {
        let server = server(TeamSize::OneVOne);
        let _ann = join(&server, "Ann");
        let mut app = room_app(&server, "Bob", 1920.0, 1080.0);
        let army = |app: &App| local_faction(app.world().resource::<LobbyState>());
        assert_eq!(army(&app), Faction::Soviet);
        update_until(&mut app, |app| army(app) == Faction::Wehrmacht);
        update_until(&mut app, |_| server.lobby().seats[1].commanders.len() == 3);
        field_army(&mut app.world_mut().resource_mut::<LobbyState>(), "west_german");
        update_until(&mut app, |_| server.lobby().seats[1].faction_code == "west_german");
        app.world_mut().resource_mut::<SessionPeerBridge>().detach();
        app.update();
        assert_eq!(army(&app), Faction::Soviet);
        assert!(app.world().resource::<LobbyState>().army_before_online.is_none());
    }

    /// Everybody changes teams on their own, the host moves the others, and an army goes to
    /// the side its new team fights on.
    #[test]
    fn players_switch_teams_and_the_host_moves_the_others() {
        let server = server(TeamSize::TwoVTwo);
        let mut app = room_app(&server, "Ann", 1920.0, 1080.0);
        let _bob = join(&server, "Bob");
        let team = |name: &str| server.lobby().seats.iter().find(|s| s.name == name).map(|s| s.team);
        let shown = |app: &App, name: &str, team: u8| {
            let session = app.world().resource::<SessionPeerBridge>().lobby.as_ref();
            session.is_some_and(|l| l.seats.iter().any(|s| s.name == name && s.team == team))
        };
        update_until(&mut app, |app| shown(app, "Bob", 1));
        app.update();
        let (bobs, own) = (room_button(&mut app, RoomButton::Move(1, 0)), room_button(&mut app, RoomButton::Move(0, 0)));
        let display = |app: &App, e: Entity| app.world().get::<Node>(e).unwrap().display;
        assert_eq!((display(&app, bobs), display(&app, own)), (Display::Flex, Display::None));
        press(&mut app, bobs);
        update_until(&mut app, |app| shown(app, "Bob", 0));
        assert_eq!((team("Ann"), team("Bob")), (Some(0), Some(0)));

        let switch = room_button(&mut app, RoomButton::SwitchTeam);
        press(&mut app, switch);
        update_until(&mut app, |app| shown(app, "Ann", 1));
        update_until(&mut app, |app| !local_faction(app.world().resource::<LobbyState>()).is_allies());
        assert_eq!(server.lobby().army_conflict(), None);
    }

    /// Two teams on one side: the room says so and the start button stays away.
    #[test]
    fn an_illegal_line_up_is_named_and_cannot_start() {
        let server = server(TeamSize::OneVOne);
        let ann = join(&server, "Ann");
        let _bob = join(&server, "Bob");
        let mut session = server.lobby();
        let state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        assert!(can_start(&session, ann.player_id()).1);
        assert_eq!(room_warning(&state, &session), "");
        session.seats[1].faction_code = "british".into();
        assert!(!can_start(&session, ann.player_id()).1);
        let line = room_warning(&state, &session);
        assert!(line.starts_with("CANNOT START: both teams have Allied armies"), "{line}");
    }

    /// A server that keeps the seat's army (automatch) is believed, not asked forever.
    #[test]
    fn a_refused_army_is_dropped_for_the_seats_own() {
        let server = server(TeamSize::OneVOne);
        let peer = join(&server, "Ann");
        let mut session = peer.lobby().unwrap().clone();
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let mut room = SessionRoom::default();
        field_army(&mut state, "british");
        let sent = loadout_to_publish(&mut state, &mut room, &session, 1);
        let Some(NetMsg::SetLoadout { faction_code, commanders, bulletins }) = sent else { panic!("{sent:?}") };
        assert_eq!(faction_code.as_deref(), Some("british"));
        assert_eq!(loadout_to_publish(&mut state, &mut room, &session, 1), None, "sent once");
        session.seats[0].commanders = commanders.unwrap();
        session.seats[0].bulletins = bulletins.unwrap();
        let next = loadout_to_publish(&mut state, &mut room, &session, 1);
        assert!(matches!(next, Some(NetMsg::SetLoadout { faction_code: Some(ref f), .. }) if f == "soviet"), "{next:?}");
    }

    #[test]
    fn the_room_fits_every_window() {
        let names = ["Ann", "Bob", "Cat", "Dan", "Eve", "Fay", "Gus", "Hal"];
        check_room(names.map(String::from), |_| server(TeamSize::FourVFour));
    }

    /// The same with the map between the teams, a countdown, badges and the longest names.
    #[test]
    fn the_automatch_room_fits_every_window() {
        let names = std::array::from_fn(|i| format!("{} {i}", &LONG[..30]));
        check_room(names, |names| automatch(TeamSize::FourVFour, &names.each_ref().map(String::as_str)));
    }

    /// A full 4v4 room fits every window: cards apart, nothing cut, buttons on screen.
    fn check_room(names: [String; 8], open: impl Fn(&[String; 8]) -> GameServer) {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let server = open(&names);
            let mut app = room_app(&server, &names[0], w, h);
            let mut others: Vec<GamePeer> = names[1..].iter().map(|n| join(&server, n)).collect();
            // The wordiest loadout there is.
            let longest = |mut rows: Vec<(usize, u32)>| -> Option<Vec<String>> {
                rows.sort_unstable_by(|a, b| b.cmp(a));
                Some(rows.into_iter().take(3).map(|(_, id)| id.to_string()).collect())
            };
            for peer in &mut others {
                let commanders = poz2_sim::protocol::RETAIL_COMMANDERS.iter().map(|c| (c.name.len(), c.server_id)).collect();
                let bulletins = poz2_sim::protocol::RETAIL_BULLETINS.iter().map(|b| (b.name.len(), b.server_id)).collect();
                let (commanders, bulletins) = (longest(commanders), longest(bulletins));
                peer.send(NetMsg::SetLoadout { faction_code: None, commanders, bulletins }).unwrap();
            }
            let mut chat = app.world_mut().resource_mut::<ChatState>();
            (0..6).for_each(|i| chat.push_incoming(LONG.into(), format!("line {i}"), true));
            update_until(&mut app, |app| {
                app.world().resource::<SessionPeerBridge>().lobby.as_ref().is_some_and(|l| l.occupied().count() == 8)
                    && server.lobby().seats.iter().all(|seat| seat.commanders.len() == 3)
            });
            for _ in 0..6 {
                app.update();
            }
            let screen = Rect::new(0.0, 0.0, w, h);
            let k = 1.0 / app.world().resource::<UiScale>().0;
            let screen = Rect { min: screen.min * k, max: screen.max * k };
            let mut boxes: Vec<Rect> = Vec::new();
            let mut entities = with::<RoomCard>(&mut app);
            // The Move buttons lie on the cards.
            let on_card = |app: &App, e: &Entity| matches!(app.world().get(*e), Some(RoomButton::Move(..)));
            entities.extend(with::<RoomButton>(&mut app).into_iter().filter(|e| !on_card(&app, e)));
            for rect in entities.into_iter().filter_map(|e| rect_of(app.world(), e)) {
                assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h}: {rect:?} off screen");
                for other in &boxes {
                    assert!(!overlap(rect, *other), "{w}x{h}: {rect:?} over {other:?}");
                }
                boxes.push(rect);
            }
            assert!(boxes.len() >= 8 + 3, "{w}x{h}: {} boxes", boxes.len());
            for text in with::<Text>(&mut app).into_iter().filter(|e| crate::ui_chrome_tests::shown(app.world(), *e)) {
                let Some(rect) = rect_of(app.world(), text) else { continue };
                let line = &app.world().get::<Text>(text).unwrap().0;
                assert!(rect.min.y >= screen.min.y && rect.max.y <= screen.max.y, "{w}x{h}: '{line}' off screen");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        }
    }
}
