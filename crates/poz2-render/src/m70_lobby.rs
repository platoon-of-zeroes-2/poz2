//! Milestone 70 Lane B, the lobby half (a child of `lobby`):
//!
//! * BUG-298: either team may field any army. Team titles and colours follow the armies
//!   seated there, Swap Sides moves the teams across, and the loading screen is the retail
//!   one: player cards on both sides, the map between them, and the cartridge bar.
//! * BUG-294: hovering a commander in the lobby shows the in-match commander card.

use super::*;
use crate::gui::{CommanderCardHost, CommanderCardParts};
use crate::m70_hud::HudTitle;
use crate::m71_ui_chrome::PortraitCrop;

// ---------------------------------------------------------------------------------------
// Team sides
// ---------------------------------------------------------------------------------------

/// What a team's armies have in common.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TeamSide {
    Allies,
    Axis,
    /// Armies of both alliances, or none at all.
    Mixed,
}

impl TeamSide {
    pub(super) fn of<'a>(codes: impl IntoIterator<Item = &'a str>) -> Self {
        let mut side = None;
        for faction in codes.into_iter().filter_map(Faction::from_code) {
            let next = if faction.is_allies() { Self::Allies } else { Self::Axis };
            if side.is_some_and(|s| s != next) {
                return Self::Mixed;
            }
            side = Some(next);
        }
        side.unwrap_or(Self::Mixed)
    }

    pub(super) fn color(self) -> Color {
        match self {
            Self::Allies => ALLIES,
            Self::Axis => AXIS,
            Self::Mixed => WEATHERED_STEEL,
        }
    }

    /// The army a new seat on this side starts with.
    fn default_code(self, team: u8) -> &'static str {
        match self {
            Self::Allies => Faction::Soviet.code(),
            Self::Axis => Faction::Wehrmacht.code(),
            Self::Mixed => default_faction(team),
        }
    }
}

/// The side `team` fights on: by its seated players, or by its open seats' armies while
/// nobody sits there.
pub(super) fn team_side(lobby: &MatchLobbyConfig, team: u8) -> TeamSide {
    let of_team = || lobby.slots.iter().filter(move |s| s.team == team);
    let seated = || of_team().filter(|s| !matches!(s.controller, SlotController::Empty));
    if seated().next().is_some() {
        TeamSide::of(seated().map(|s| s.faction_code.as_str()))
    } else {
        TeamSide::of(of_team().map(|s| s.faction_code.as_str()))
    }
}

/// `TEAM 1 (AXIS)`, or plain `TEAM 1` for a mixed team.
pub(super) fn team_title(team: u8, side: TeamSide) -> String {
    let n = team + 1;
    match side {
        TeamSide::Allies => format!("TEAM {n} (ALLIES)"),
        TeamSide::Axis => format!("TEAM {n} (AXIS)"),
        TeamSide::Mixed => format!("TEAM {n}"),
    }
}

/// The army a seat added to `team` starts with, so it joins its teammates' side.
pub(super) fn new_seat_faction(lobby: &MatchLobbyConfig, team: u8) -> &'static str {
    team_side(lobby, team).default_code(team)
}

/// Swap Sides: the two teams trade places. Offline every player moves to the mirrored seat
/// with their army and CPU level. A host cannot reseat connected players, so there the
/// armies trade places instead.
pub(super) fn swap_sides(state: &mut LobbyState) {
    let pairs = state.lobby.slots.len() / 2;
    match &state.net {
        NetMode::Client { .. } => {
            state.status_text = "Only the host can swap sides.".into();
            return;
        }
        NetMode::Offline => {
            for pair in 0..pairs {
                let (a, b) = (pair * 2, pair * 2 + 1);
                state.lobby.slots.swap(a, b);
                let team = state.lobby.slots[a].team;
                state.lobby.slots[a].team = state.lobby.slots[b].team;
                state.lobby.slots[b].team = team;
            }
            state.status_text = "The teams swapped sides.".into();
        }
        NetMode::Host(host) => {
            let slots = &state.lobby.slots;
            for pair in 0..pairs {
                let (a, b) = (pair * 2, pair * 2 + 1);
                for (to, from) in [(a, b), (b, a)] {
                    host.update_slot(to, slots[from].faction_code.clone(), slots[to].team, slots[to].controller.clone());
                }
            }
            pull_host_lobby(state);
            state.status_text = "The teams swapped armies.".into();
        }
    }
    // Claimed starts belong to the side of the map the player just left.
    state.team_start_picks.clear();
    reconcile_loadout(state);
}

/// The side of a drafted team, from the lobby seats of its players.
pub(super) fn draft_side(lobby: &MatchLobbyConfig, ids: &[PlayerId]) -> TeamSide {
    let seats = lobby.slots.iter().filter(|s| ids.contains(&s.player_id));
    TeamSide::of(seats.map(|s| s.faction_code.as_str()))
}

/// The armies a finished draft fields: Team 1 fights on its captain's side, Team 2 on the
/// other.
pub(super) fn draft_sides(old: &[LobbySlot], team1: &[PlayerId]) -> [TeamSide; 2] {
    let captain = team1
        .iter()
        .filter_map(|id| old.iter().find(|s| s.player_id == *id))
        .find(|s| matches!(s.controller, SlotController::Human { .. }))
        .map(|s| TeamSide::of([s.faction_code.as_str()]));
    if captain == Some(TeamSide::Axis) {
        [TeamSide::Axis, TeamSide::Allies]
    } else {
        [TeamSide::Allies, TeamSide::Axis]
    }
}

/// `code` when its army fights on `side`, otherwise that side's default army.
pub(super) fn fit_side(code: &str, side: TeamSide, team: u8) -> String {
    if side == TeamSide::Mixed || TeamSide::of([code]) == side {
        code.to_string()
    } else {
        side.default_code(team).to_string()
    }
}

/// Team headers take the colour of the side seated under them.
pub fn sync_team_header_colors(lobby: Res<LobbyState>, mut header_q: Query<(&LobbyTeamHeader, &mut BackgroundColor)>) {
    for (header, mut bg) in &mut header_q {
        bg.set_if_neq(BackgroundColor(team_side(&lobby.lobby, header.0).color().with_alpha(0.88)));
    }
}

// ---------------------------------------------------------------------------------------
// Loading screen
// ---------------------------------------------------------------------------------------

/// Retail cartridge strip: 101 upright rounds.
const BULLET_STRIP: &str = "COH2StylesMisc_Loading_Bullet_Strip_860x56";
const BULLET_STRIP_PX: Vec2 = Vec2::new(860.0, 56.0);
/// Left edge of the first round and of the gap after the last one, pixels.
const BULLET_STRIP_SPAN: (f32, f32) = (5.0, 859.0);
pub(super) const BULLET_ROUNDS: usize = 101;
/// The steel trough the rounds fill, 900 px wide.
const BULLET_TROUGH: &str = "COH2StylesMisc_Loading_Background_900x48";
const BULLET_TROUGH_W: f32 = 900.0;
const TOP_BANNER: &str = "LoadingScreen_Loading_Top_Banner";
const MAP_FRAME: &str = "LoadingScreen_MapFrame";
const SEAT_PLATE: &str = "LoadingScreen_PlayerSlotLocalGrey";
const TIP_FRAME: &str = "LoadingScreen_Tooltip_Frame_896x108";

/// Retail `coh2ui.gfx` symbols of the loading screen, preloaded with the HUD's.
pub(crate) const LOADING_ICONS: [&str; 6] = [BULLET_STRIP, BULLET_TROUGH, TOP_BANNER, MAP_FRAME, SEAT_PLATE, TIP_FRAME];

const TIPS: [&str; 5] = [
    "Scout the approaches before you spend your first fuel.",
    "Heavy cover keeps a squad alive. Look for the green dots before you stop.",
    "A machine gun only covers its arc. Pin it from the front and walk around the side.",
    "Cut a sector off from its headquarters and everything behind it stops paying.",
    "Retreat early. A squad that gets home keeps its veterancy.",
];

/// Who plays the match being loaded. A session or a replay loads a match the lobby's own
/// seats know nothing about.
#[derive(Debug, Clone)]
pub struct LoadingMatch {
    pub lobby: MatchLobbyConfig,
    /// The seat (`player_id`) at this machine, if any.
    pub local: Option<u8>,
}

/// The whole rounds of the belt shown at `progress`.
pub(super) fn bullet_rounds(progress: f32) -> usize {
    ((progress.clamp(0.0, 1.0) * BULLET_ROUNDS as f32) + 1e-3) as usize
}

/// Width of the strip shown at `progress`, pixels of the retail sprite. It always ends
/// between two rounds, so no cartridge is ever cut in half.
pub(super) fn bullet_strip_px(progress: f32) -> f32 {
    match bullet_rounds(progress) {
        0 => 0.0,
        BULLET_ROUNDS => BULLET_STRIP_PX.x,
        n => BULLET_STRIP_SPAN.0 + (BULLET_STRIP_SPAN.1 - BULLET_STRIP_SPAN.0) * n as f32 / BULLET_ROUNDS as f32,
    }
}

/// The filled part of the retail cartridge strip.
#[derive(Component)]
pub struct LoadingBulletStrip;

/// A player's card on the loading screen.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadingSeat {
    pub team: u8,
    pub row: u8,
}

/// The live parts of a [`LoadingSeat`].
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadingSeatPart {
    Card,
    Crest,
    Name,
    Army,
    /// Loadout commander `n` of the local player.
    Commander(u8),
}

/// A team's header on the loading screen.
#[derive(Component, Clone, Copy)]
pub struct LoadingTeamHeader(pub u8);

#[derive(Component)]
pub struct LoadingTeamTitle(pub u8);

#[derive(Component)]
pub struct LoadingTip;

fn loading_lobby(state: &LobbyState) -> &MatchLobbyConfig {
    state.loading_match.as_ref().map_or(&state.lobby, |m| &m.lobby)
}

fn loading_local(state: &LobbyState) -> Option<u8> {
    match &state.loading_match {
        Some(m) => m.local,
        None => state.lobby.slots.get(local_slot_index(state)).map(|s| s.player_id),
    }
}

/// The player on card `seat`: row `row` of the players on `team`.
pub(super) fn loading_player(state: &LobbyState, seat: LoadingSeat) -> Option<&LobbySlot> {
    loading_lobby(state)
        .slots
        .iter()
        .filter(|s| s.team == seat.team && !matches!(s.controller, SlotController::Empty))
        .nth(usize::from(seat.row))
}

/// The local player's loadout commander `which`, on their own card only.
pub(super) fn loading_commander(state: &LobbyState, seat: LoadingSeat, which: u8) -> Option<&'static RetailCommander> {
    let slot = loading_player(state, seat)?;
    if Some(slot.player_id) != loading_local(state) {
        return None;
    }
    let row = slot_retail_commander(state, usize::from(which))?;
    (Faction::from_code(&slot.faction_code) == Some(row.faction)).then_some(row)
}

/// A card's name and army lines.
pub(super) fn loading_lines(state: &LobbyState, slot: &LobbySlot) -> (String, String) {
    let army = faction_label(&slot.faction_code);
    let name = match &slot.controller {
        SlotController::Human { name, .. } if !name.is_empty() => sanitize_display_name(name),
        SlotController::Human { .. } => format!("Player {}", slot.player_id),
        SlotController::LlmAi { .. } => "CPU - LLM".to_string(),
        _ => "CPU - Tactical AI".to_string(),
    };
    let line = if slot.controller == SlotController::TacticalAi {
        let level = state.seat_ai_level_shown(slot);
        format!("{army}  |  Level {level} ({})", ai_level_tier(level))
    } else {
        army.to_string()
    };
    (name, line)
}

/// A retail sprite stretched over its parent, or nothing when the install lacks it.
fn spawn_skin(parent: &mut ChildBuilder<'_>, icons: &UiIconBank, symbol: &str) -> bool {
    let Some(image) = icons.get(symbol) else { return false };
    // The seat plate, the tip note and the bullet trough are framed pictures in boxes of
    // another aspect: their frames stay in proportion.
    match symbol {
        SEAT_PLATE => spawn_sliced_image(parent, image, [48.0, 44.0, 48.0, 44.0]),
        TIP_FRAME => spawn_sliced_image(parent, image, [32.0, 28.0, 32.0, 32.0]),
        BULLET_TROUGH => spawn_sliced_image(parent, image, [16.0, 8.0, 16.0, 8.0]),
        _ => spawn_fill_image(parent, image),
    }
    true
}

fn column(gap: f32) -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Stretch,
        row_gap: Val::Px(gap),
        ..default()
    }
}

pub(super) fn spawn_loading_overlay(commands: &mut Commands, state: &LobbyState, icons: &UiIconBank) {
    commands
        .spawn((
            MapLoadingOverlay,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: if state.loading_visible { Display::Flex } else { Display::None },
                ..default()
            },
            BackgroundColor(STEEL_BG),
            FocusPolicy::Block,
            ZIndex(240),
            GlobalZIndex(240),
        ))
        .with_children(|root| {
            spawn_atmosphere(root);
            root.spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::axes(Val::Px(28.0), Val::Px(20.0)),
                ..column(14.0)
            })
            .with_children(|page| {
                spawn_title(page, icons);
                page.spawn(Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_height: Val::Px(0.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    column_gap: Val::Px(18.0),
                    ..default()
                })
                .with_children(|body| {
                    spawn_team(body, 0, icons);
                    spawn_map(body, icons);
                    spawn_team(body, 1, icons);
                });
                spawn_footer(page, icons);
            });
        });
}

/// The paper banner with the map's name over its rules.
fn spawn_title(page: &mut ChildBuilder<'_>, icons: &UiIconBank) {
    page.spawn((
        Node {
            width: Val::Px(632.0),
            height: Val::Px(92.0),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..column(3.0)
        },
        BackgroundColor(if icons.get(TOP_BANNER).is_some() { Color::NONE } else { PARCHMENT }),
    ))
    .with_children(|banner| {
        spawn_skin(banner, icons, TOP_BANNER);
        plain_text(banner, "", 25.0, INK, LobbyTextRole::LoadingTitle);
        plain_text(banner, "", 13.0, INK, LobbyTextRole::LoadingRules);
    });
}

fn spawn_team(body: &mut ChildBuilder<'_>, team: u8, icons: &UiIconBank) {
    body.spawn(Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        max_width: Val::Px(624.0),
        // Four cards of a 4v4 shrink to a short window instead of running over the title.
        max_height: Val::Percent(100.0),
        ..column(8.0)
    })
    .with_children(|col| {
        col.spawn((
            LoadingTeamHeader(team),
            Node {
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                // Each title sits on its team's outer edge, like retail's mirrored lists.
                justify_content: if team == 0 { JustifyContent::FlexStart } else { JustifyContent::FlexEnd },
                padding: UiRect::axes(Val::Px(14.0), Val::Px(0.0)),
                ..default()
            },
            Chrome::Plate(Plate::Banner),
            BackgroundColor(TeamSide::Mixed.color()),
            BorderColor(MILITARY_BRASS),
        ))
        .with_children(|bar| {
            bar.spawn((
                LoadingTeamTitle(team),
                Text::new(""),
                TextFont { font_size: 17.0, ..default() },
                TextColor(PAPER),
                HudTitle,
            ));
        });
        for row in 0..4 {
            spawn_seat(col, LoadingSeat { team, row }, icons);
        }
    });
}

fn spawn_seat(col: &mut ChildBuilder<'_>, seat: LoadingSeat, icons: &UiIconBank) {
    let skinned = icons.get(SEAT_PLATE).is_some();
    let line = |part, size: f32, color| {
        (seat, part, Text::new(""), TextFont { font_size: size, ..default() }, TextColor(color))
    };
    col.spawn((
        seat,
        LoadingSeatPart::Card,
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(126.0),
            min_height: Val::Px(84.0),
            display: Display::None,
            flex_direction: if seat.team == 0 { FlexDirection::Row } else { FlexDirection::RowReverse },
            align_items: AlignItems::Center,
            column_gap: Val::Px(14.0),
            padding: UiRect::axes(Val::Px(34.0), Val::Px(12.0)),
            ..default()
        },
        BackgroundColor(if skinned { Color::NONE } else { PANEL_BG }),
    ))
    .with_children(|card| {
        spawn_skin(card, icons, SEAT_PLATE);
        let picture = |size: f32| {
            (
                ImageNode::new(TRANSPARENT_IMAGE_HANDLE),
                Node { width: Val::Px(size), height: Val::Px(size), flex_shrink: 0.0, ..default() },
            )
        };
        card.spawn((seat, LoadingSeatPart::Crest, picture(72.0)));
        card.spawn(Node {
            flex_grow: 1.0,
            align_items: if seat.team == 0 { AlignItems::FlexStart } else { AlignItems::FlexEnd },
            ..column(4.0)
        })
        .with_children(|info| {
            info.spawn((line(LoadingSeatPart::Name, 18.0, PAPER), HudTitle));
            info.spawn(line(LoadingSeatPart::Army, 13.0, BRASS));
        });
        card.spawn(Node { flex_direction: FlexDirection::Row, column_gap: Val::Px(6.0), ..default() })
            .with_children(|row| {
                for which in 0..3 {
                    row.spawn((seat, LoadingSeatPart::Commander(which), PortraitCrop, picture(52.0)));
                }
            });
    });
}

fn spawn_map(body: &mut ChildBuilder<'_>, icons: &UiIconBank) {
    body.spawn(Node {
        flex_shrink: 0.0,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        ..column(10.0)
    })
    .with_children(|center| {
        // Retail: the 308 px preview sits in the middle of the 356x352 frame.
        center
            .spawn(Node {
                width: Val::Px(356.0),
                height: Val::Px(352.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            })
            .with_children(|frame| {
                spawn_minimap(frame, false, 292.0);
                spawn_skin(frame, icons, MAP_FRAME);
            });
        center
            .spawn((
                Node {
                    width: Val::Px(356.0),
                    justify_content: JustifyContent::Center,
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(PANEL_BG),
                BorderColor(STEEL_EDGE),
            ))
            .with_children(|rules| {
                rules.spawn((
                    Text::new(""),
                    TextFont { font_size: 13.0, ..default() },
                    TextColor(PAPER),
                    TextLayout::new_with_justify(JustifyText::Center),
                    M41LobbyText::RulesSummary,
                ));
            });
    });
}

/// The tip on its paper strip over the cartridge bar.
fn spawn_footer(page: &mut ChildBuilder<'_>, icons: &UiIconBank) {
    page.spawn(Node {
        width: Val::Percent(100.0),
        max_width: Val::Px(BULLET_TROUGH_W),
        flex_shrink: 0.0,
        ..column(10.0)
    })
    .with_children(|footer| {
        footer
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(76.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    padding: UiRect::axes(Val::Px(30.0), Val::Px(8.0)),
                    ..default()
                },
                BackgroundColor(if icons.get(TIP_FRAME).is_some() { Color::NONE } else { PARCHMENT }),
            ))
            .with_children(|tip| {
                spawn_skin(tip, icons, TIP_FRAME);
                tip.spawn((LoadingTip, Text::new(TIPS[0]), TextFont { font_size: 16.0, ..default() }, TextColor(INK)));
            });
        footer
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(BULLET_STRIP_PX.y),
                    align_items: AlignItems::Center,
                    // The strip sits centred in the trough: 20 px of steel each side.
                    padding: UiRect::axes(Val::Percent(20.0 / BULLET_TROUGH_W * 100.0), Val::Px(0.0)),
                    ..default()
                },
                BackgroundColor(if icons.get(BULLET_TROUGH).is_some() { Color::NONE } else { FIELD_BG }),
            ))
            .with_children(|trough| {
                spawn_skin(trough, icons, BULLET_TROUGH);
                match icons.get(BULLET_STRIP) {
                    Some(strip) => {
                        trough.spawn((
                            LoadingBulletStrip,
                            ImageNode {
                                image: strip,
                                rect: Some(Rect::from_corners(Vec2::ZERO, Vec2::new(0.0, BULLET_STRIP_PX.y))),
                                image_mode: NodeImageMode::Stretch,
                                ..default()
                            },
                            Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() },
                        ));
                    }
                    None => spawn_drawn_rounds(trough),
                }
            });
        footer
            .spawn(Node { justify_content: JustifyContent::Center, ..default() })
            .with_children(|line| plain_text(line, "", 13.0, BRASS, LobbyTextRole::LoadingProgress));
    });
}

/// Without the install's art: the same belt from plain brass rectangles.
fn spawn_drawn_rounds(trough: &mut ChildBuilder<'_>) {
    for index in 0..BULLET_ROUNDS as u8 {
        trough.spawn((
            BrassCartridge { index },
            Node {
                flex_grow: 1.0,
                height: Val::Px(34.0),
                margin: UiRect::right(Val::Px(2.0)),
                border: UiRect::top(Val::Px(9.0)),
                ..default()
            },
            BorderRadius::top(Val::Px(3.0)),
            BackgroundColor(CARTRIDGE_OFF),
            BorderColor(Color::srgb(0.45, 0.32, 0.14)),
        ));
    }
}

/// Players, sides and the cartridge bar of the visible loading screen.
#[allow(clippy::type_complexity)]
pub fn sync_loading_screen(
    lobby: Res<LobbyState>,
    icons: Option<Res<UiIconBank>>,
    mut strip_q: Query<(&mut Node, &mut ImageNode), (With<LoadingBulletStrip>, Without<LoadingSeat>)>,
    mut header_q: Query<(&LoadingTeamHeader, &mut BackgroundColor)>,
    mut text_q: ParamSet<(
        Query<(&LoadingTeamTitle, &mut Text)>,
        Query<(&LoadingSeat, &LoadingSeatPart, &mut Text)>,
        Query<&mut Text, With<LoadingTip>>,
    )>,
    mut seat_q: Query<(&LoadingSeat, &LoadingSeatPart, &mut Node, Option<&mut ImageNode>), Without<Text>>,
) {
    if !lobby.loading_visible {
        return;
    }
    let state = &*lobby;
    let progress = state.loading_progress.as_ref().map_or(0.0, |(_, p)| *p);
    let px = bullet_strip_px(progress);
    for (mut node, mut image) in &mut strip_q {
        let width = Val::Percent(px / BULLET_STRIP_PX.x * 100.0);
        if node.width != width {
            node.width = width;
            image.rect = Some(Rect::from_corners(Vec2::ZERO, Vec2::new(px, BULLET_STRIP_PX.y)));
        }
    }
    let side = |team| team_side(loading_lobby(state), team);
    for (header, mut bg) in &mut header_q {
        bg.set_if_neq(BackgroundColor(side(header.0).color().with_alpha(0.88)));
    }
    let set = |text: &mut Mut<Text>, want: String| {
        if text.0 != want {
            text.0 = want;
        }
    };
    for (title, mut text) in &mut text_q.p0() {
        set(&mut text, team_title(title.0, side(title.0)));
    }
    for (seat, part, mut text) in &mut text_q.p1() {
        let (name, army) = loading_player(state, *seat).map(|s| loading_lines(state, s)).unwrap_or_default();
        set(&mut text, if *part == LoadingSeatPart::Name { name } else { army });
    }
    for mut text in &mut text_q.p2() {
        let tip = TIPS[(loading_lobby(state).match_id % TIPS.len() as u64) as usize];
        set(&mut text, tip.to_string());
    }
    for (seat, part, mut node, image) in &mut seat_q {
        let player = loading_player(state, *seat);
        let symbol = match part {
            LoadingSeatPart::Card => {
                set_display(&mut node, player.is_some());
                continue;
            }
            LoadingSeatPart::Crest => player.map(|s| {
                let ai = !matches!(s.controller, SlotController::Human { .. });
                faction_crest_symbol(&s.faction_code, ai)
            }),
            LoadingSeatPart::Commander(which) => {
                let row = loading_commander(state, *seat, *which);
                set_display(&mut node, row.is_some());
                row.map(commander_portrait_symbol)
            }
            LoadingSeatPart::Name | LoadingSeatPart::Army => continue,
        };
        if let (Some(mut image), Some(icons)) = (image, icons.as_deref()) {
            apply_icon_symbol(&mut image, icons, symbol);
        }
    }
}

// ---------------------------------------------------------------------------------------
// BUG-294: the commander card in the lobby
// ---------------------------------------------------------------------------------------

/// Above every lobby sheet, under the loading screen.
pub(super) const LOBBY_COMMANDER_CARD_Z: i32 = 236;
const CARD_EDGE_GAP: f32 = 24.0;

/// The lobby's commander card.
#[derive(Component)]
pub struct LobbyCommanderCard;

pub(super) fn spawn_lobby_commander_card(commands: &mut Commands) {
    commands
        .spawn((
            crate::gui::commander_card_node(),
            BackgroundColor(crate::gui::COMMANDER_CARD_BG),
            BorderColor(crate::gui::COMMANDER_CARD_EDGE),
            ZIndex(LOBBY_COMMANDER_CARD_Z),
            GlobalZIndex(LOBBY_COMMANDER_CARD_Z),
            FocusPolicy::Pass,
            PickingBehavior::IGNORE,
            LobbyCommanderCard,
            Chrome::Plate(Plate::Tooltip),
        ))
        .with_children(|card| crate::gui::spawn_commander_card_body(card, CommanderCardHost::Lobby));
}

/// The commander a lobby control shows, with the card's line under the name.
pub(super) fn commander_of_button(state: &LobbyState, button: LobbyButton) -> Option<(&'static RetailCommander, String)> {
    let (row, what) = match button {
        LobbyButton::LoadoutChip { which, .. } | LobbyButton::EquippedSlot(which) if which < 3 => {
            let row = slot_retail_commander(state, usize::from(which))?;
            (row, format!("Slot {} of your loadout. Click to change it", which + 1))
        }
        LobbyButton::LoadoutCard(index) => {
            let Some(LoadoutEntry::Commander(row)) = card_entry(state, index) else { return None };
            let what = match card_slot_number(state, index) {
                Some(slot) => format!("Equipped in slot {slot}. Click to remove it"),
                None if row.is_playable() => "Click to equip".to_string(),
                None => format!("Locked: {} of 5 abilities work in this build", row.available_slots()),
            };
            (row, what)
        }
        _ => return None,
    };
    Some((row, format!("{}  |  {what}", row.faction.display_name())))
}

/// Show the commander card for the chip, loadout slot or picker card under the pointer,
/// in the half of the window the pointer is not in.
pub fn sync_lobby_commander_card(
    lobby: Res<LobbyState>,
    sim: Option<Res<crate::SimResource>>,
    icons: Option<Res<UiIconBank>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    hover_q: Query<(&Interaction, &LobbyButton)>,
    mut card_q: Query<&mut Node, With<LobbyCommanderCard>>,
    mut parts: CommanderCardParts,
    mut shown: Local<Option<(u32, String)>>,
) {
    let Ok(mut card) = card_q.get_single_mut() else { return };
    let hovered = (lobby.open && lobby.loadout_context.is_none())
        .then(|| {
            hover_q
                .iter()
                .filter(|(i, _)| matches!(**i, Interaction::Hovered | Interaction::Pressed))
                .find_map(|(_, button)| commander_of_button(&lobby, *button))
        })
        .flatten();
    set_display(&mut card, hovered.is_some());
    let Some((row, subtitle)) = hovered else {
        *shown = None;
        return;
    };
    let low = windows
        .get_single()
        .ok()
        .and_then(|w| w.cursor_position().map(|c| c.y > w.height() * 0.5))
        .unwrap_or(true);
    let (top, bottom) = if low { (Val::Px(CARD_EDGE_GAP), Val::Auto) } else { (Val::Auto, Val::Px(CARD_EDGE_GAP)) };
    if (card.top, card.bottom) != (top, bottom) {
        (card.top, card.bottom) = (top, bottom);
    }
    let key = (row.server_id, subtitle);
    if shown.as_ref() == Some(&key) {
        return;
    }
    let preview = crate::gui::commander_preview_of(sim.as_deref().map(|s| &s.world.stats), row);
    let none = UiIconBank::default();
    parts.fill(CommanderCardHost::Lobby, &preview, &key.1, icons.as_deref().unwrap_or(&none));
    *shown = Some(key);
}
