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

use poz2_net::{NetMsg, SeatStatus, SessionLobby, SessionPhase, SessionSeat};

use super::widgets::{button, row, set_color, set_text, text};
use super::*;
use crate::SessionPeerBridge;
use crate::chat_ping::ChatState;

/// Over the main menu, under every sheet the room opens.
const ROOM_Z: i32 = 204;
const ROOM_W: f32 = 1240.0;
/// Seats of one team.
const ROOM_ROWS: u8 = 4;
/// Newest chat and server lines shown.
const NOTE_LINES: usize = 3;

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
    shown: bool,
    /// The loadout last sent, for this session and team.
    sent: Option<(u64, u8, PublishedLoadout)>,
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
    if refused || !fits_team(local_faction(state), seat.team) {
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
    state: &'static str,
    army: &'static str,
    /// Retail crest, `None` while the army is hidden or the seat is open.
    crest: Option<&'static str>,
    hidden: bool,
    commanders: String,
    bulletins: String,
}

fn seat_view(session: &SessionLobby, seat: &SessionSeat, me: Option<PlayerId>) -> SeatView {
    if seat.status == SeatStatus::Open {
        return SeatView { name: "Open seat".into(), state: "waiting for a player", ..SeatView::default() };
    }
    let mut name = sanitize_display_name(&seat.name);
    if session.lobby_host == Some(seat.player_id) {
        name.push_str("  [Host]");
    }
    if me == Some(seat.player_id) {
        name.push_str("  (you)");
    }
    let state = match seat.status {
        SeatStatus::Connected if seat.ready => "READY",
        SeatStatus::Connected => "In the room",
        _ => "Connection lost",
    };
    if seat.loadout_hidden() {
        return SeatView {
            name,
            state,
            army: hidden_armies::HIDDEN_LABEL,
            hidden: true,
            commanders: "Commanders: Hidden".into(),
            bulletins: "Intel Bulletins: Hidden".into(),
            ..SeatView::default()
        };
    }
    let ids = |list: &[String]| list.iter().filter_map(|id| id.parse().ok()).collect::<Vec<u32>>();
    SeatView {
        name,
        state,
        army: faction_label(&seat.faction_code),
        crest: Some(faction_crest_symbol(&seat.faction_code, false)),
        hidden: false,
        commanders: format!("Commanders: {}", commander_names(ids(&seat.commanders).into_iter())),
        bulletins: format!("Intel Bulletins: {}", bulletin_names(ids(&seat.bulletins).into_iter())),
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

/// What happens next, told to the player who can make it happen.
fn room_status(session: &SessionLobby, me: Option<PlayerId>) -> String {
    let open = session.seats.iter().filter(|s| s.status == SeatStatus::Open).count();
    let host = session.lobby_host.and_then(|id| session.seat(id)).map(|s| sanitize_display_name(&s.name));
    let hosting = me.is_some() && session.lobby_host == me;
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
    let host = me.is_some() && session.lobby_host == me && session.phase == SessionPhase::Lobby;
    let full = session.seats.iter().all(|s| s.status != SeatStatus::Open);
    let both = (0..2).all(|team| session.occupied().any(|s| s.team == team));
    (host && full && session.team_size != poz2_net::TeamSize::OneVOne, host && both)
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
    EditLoadout,
    StartDraft,
    StartNow,
    DraftBoard,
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
    TeamTitle(u8),
    Name(u8, u8),
    State(u8, u8),
    Army(u8, u8),
    Badge(u8, u8),
    Commanders(u8, u8),
    Bulletins(u8, u8),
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
                spawn_paper_header(panel, "MATCH ROOM");
                text(panel, "", 16.0, BRASS, None, RoomText::Title);
                panel
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(12.0),
                        align_items: AlignItems::FlexStart,
                        ..default()
                    })
                    .with_children(|teams| (0..2).for_each(|team| spawn_team(teams, team)));
                panel.spawn(row(6.0)).with_children(|r| {
                    text(r, "Your army", 13.0, BRASS, Some(76.0), ());
                    for (i, army) in Faction::all().iter().enumerate() {
                        button(r, RoomButton::Army(i as u8), faction_label(army.code()), (), Val::Px(112.0), 34.0, 13.0, ROW_BG, STEEL_EDGE);
                    }
                    button(r, RoomButton::EditLoadout, "Edit Loadout", (), Val::Px(140.0), 34.0, 13.0, ROW_BG, BRASS);
                });
                text(panel, "", 14.0, PAPER, None, RoomText::Status);
                text(panel, "", 13.0, VERSION_RED_EDGE, None, RoomText::Warning);
                text(panel, "", 12.0, MUTED, None, RoomText::Notes);
                panel.spawn(row(8.0)).with_children(|r| {
                    button(r, RoomButton::Leave, "Leave Room", (), Val::Px(150.0), 44.0, 14.0, Color::srgb(0.42, 0.12, 0.10), STEEL_EDGE);
                    button(r, RoomButton::Minimize, "Match Rules", (), Val::Px(150.0), 44.0, 14.0, ROW_BG, STEEL_EDGE);
                    r.spawn(Node { flex_grow: 1.0, ..default() });
                    button(r, RoomButton::DraftBoard, "Draft Board", (), Val::Px(180.0), 44.0, 15.0, GO, GO_EDGE);
                    button(r, RoomButton::StartDraft, "Draft Teams & Map", (), Val::Px(210.0), 44.0, 15.0, ROW_BG, GO_EDGE);
                    button(r, RoomButton::StartNow, "START MATCH", (), Val::Px(210.0), 44.0, 17.0, GO, GO_EDGE);
                });
            });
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
                text(info, "", 16.0, PAPER, None, RoomText::Name(team, seat));
                info.spawn(Node { column_gap: Val::Px(12.0), ..default() }).with_children(|line| {
                    text(line, "", 12.0, BRASS, None, RoomText::Army(team, seat));
                    text(line, "", 12.0, MUTED, None, RoomText::State(team, seat));
                });
                text(info, "", 11.0, PAPER, None, RoomText::Commanders(team, seat));
                text(info, "", 11.0, MUTED, None, RoomText::Bulletins(team, seat));
            });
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
            RoomButton::EditLoadout => open_loadout(&mut lobby, 0),
            RoomButton::StartDraft => {
                let mode = lobby.ranked.mode;
                send(&bridge, NetMsg::StartDraft { mode });
            }
            RoomButton::StartNow => send(&bridge, NetMsg::ForceStart),
            RoomButton::DraftBoard => lobby.ranked.open = true,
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
    chat: Res<ChatState>,
    icons: Option<Res<UiIconBank>>,
    bridge: Res<SessionPeerBridge>,
    mut room: ResMut<SessionRoom>,
    mut online: ResMut<online::OnlineState>,
    mut nodes: ParamSet<(
        Query<&mut Node, With<SessionRoomRoot>>,
        Query<(&RoomCard, &mut Node)>,
        Query<(&RoomButton, &Interaction, &mut Node, &mut BackgroundColor, &mut BorderColor)>,
    )>,
    mut headers: Query<(&RoomTeamHeader, &mut BackgroundColor), Without<RoomButton>>,
    mut crests: Query<(&RoomCrest, &mut ImageNode)>,
    mut texts: Query<(&RoomText, &mut Text, &mut TextColor)>,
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
    for mut node in &mut nodes.p0() {
        set_display(&mut node, shown);
    }
    let army = local_faction(&lobby);
    let my_team = session.and_then(|(_, l)| Some(l.seat(me?)?.team));
    let (draft, start) = session.map_or((false, false), |(_, l)| can_start(l, me));
    let drafting = session.is_some_and(|(_, l)| l.phase == SessionPhase::Drafting);
    for (kind, interaction, mut node, mut bg, mut edge) in &mut nodes.p2() {
        let (fill, border, visible) = match kind {
            RoomButton::Army(i) => {
                let row = Faction::all().get(usize::from(*i)).copied();
                let fits = my_team.zip(row).is_some_and(|(team, row)| fits_team(row, team));
                if row == Some(army) { (GO, GO_EDGE, fits) } else { (ROW_BG, STEEL_EDGE, fits) }
            }
            RoomButton::EditLoadout => (ROW_BG, BRASS, my_team.is_some()),
            RoomButton::StartDraft => (ROW_BG, GO_EDGE, draft),
            RoomButton::StartNow => (GO, GO_EDGE, start),
            RoomButton::DraftBoard => (GO, GO_EDGE, drafting),
            RoomButton::Minimize => (ROW_BG, STEEL_EDGE, true),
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
    for (role, mut label, mut color) in &mut texts {
        let (value, tint) = match *role {
            RoomText::Title => (room_title(session, ping), BRASS),
            RoomText::Status => (room_status(session, me), PAPER),
            RoomText::Warning => (lobby.version_mismatch_banner().unwrap_or_default(), VERSION_RED_EDGE),
            RoomText::Notes => (recent_notes(&chat), MUTED),
            RoomText::TeamTitle(team) => (team_sides::team_title(team, room_side(session, team)), PAPER),
            RoomText::Name(team, row) => (view(team, row).name, PAPER),
            RoomText::State(team, row) => {
                let state = view(team, row).state;
                (state.to_string(), if state == "READY" { ONLINE } else { MUTED })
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
            sender => format!("{sender}: {}", entry.text),
        })
        .collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_chrome_tests::{cut_texts, overlap, rect_of, ui_app, with};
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
        let mut bridge = SessionPeerBridge::default();
        bridge.attach(join(server, name));
        app.insert_resource(bridge);
        app.add_systems(Startup, spawn_session_room);
        app.add_systems(
            Update,
            (pump, publish_session_loadout, handle_room_buttons, sync_session_room, fit_lobby_button_labels).chain(),
        );
        app
    }

    /// The part of `drive_session_peer` the room needs.
    fn pump(mut bridge: ResMut<SessionPeerBridge>) {
        let lobby = bridge.peer.as_ref().and_then(|peer| {
            let mut peer = peer.lock().unwrap();
            peer.poll();
            peer.lobby().cloned()
        });
        if let Some(lobby) = lobby {
            bridge.set_lobby(lobby);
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

    /// A full 4v4 room fits every window: cards apart, nothing cut, buttons on screen.
    #[test]
    fn the_room_fits_every_window() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let server = server(TeamSize::FourVFour);
            let mut app = room_app(&server, "Ann", w, h);
            let _others: Vec<GamePeer> =
                ["Bob", "Cat", "Dan", "Eve", "Fay", "Gus", "Hal"].iter().map(|n| join(&server, n)).collect();
            update_until(&mut app, |app| {
                app.world().resource::<SessionPeerBridge>().lobby.as_ref().is_some_and(|l| l.occupied().count() == 8)
                    && server.lobby().seats[0].commanders.len() == 3
            });
            for _ in 0..6 {
                app.update();
            }
            let screen = Rect::new(0.0, 0.0, w, h);
            let k = 1.0 / app.world().resource::<UiScale>().0;
            let screen = Rect { min: screen.min * k, max: screen.max * k };
            let mut boxes: Vec<Rect> = Vec::new();
            let mut entities = with::<RoomCard>(&mut app);
            entities.extend(with::<RoomButton>(&mut app));
            for rect in entities.into_iter().filter_map(|e| rect_of(app.world(), e)) {
                assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h}: {rect:?} off screen");
                for other in &boxes {
                    assert!(!overlap(rect, *other), "{w}x{h}: {rect:?} over {other:?}");
                }
                boxes.push(rect);
            }
            assert!(boxes.len() >= 8 + 5, "{w}x{h}: {} boxes", boxes.len());
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        }
    }
}
