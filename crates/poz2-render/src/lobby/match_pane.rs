//! The right side of the Match Lobby, which never moves: the map with its start pins under its
//! name and *Change Map*, the match rules in one line beside the way to the whole sheet
//! ([`super::match_rules_sheet`]), and Start at the foot. What there is to tell (a room code, the
//! status line, the chat) scrolls between them. Under the teams lies the utility bar.

use super::match_rules_sheet::SUMMARY_PARTS;
use super::*;
use crate::ui_chrome::Rank;

/// Border of the map preview's frame, both sides, and of the pane round it.
const PANE_EXTRA_W: f32 = 2.0 * (MAP_FRAME_PAD + LOBBY_PANEL_PAD + LOBBY_PANEL_BORDER);
/// Height the pane needs besides the map: its title, the rules, the footer, and what a few lines
/// between them take.
const PANE_EXTRA_H: f32 = 450.0;
const MAP_MIN_PX: f32 = 170.0;
const MAP_MAX_PX: f32 = 400.0;
const UTILITY_H: f32 = 44.0;

/// Edge of the map preview in a sidebar `sidebar_w` wide in a window `logical_h` high: as big as
/// the pane has room for, beside the chat of a server's lobby.
pub(super) fn map_size(sidebar_w: f32, logical_h: f32, chat: bool) -> f32 {
    let taken = PANE_EXTRA_H + if chat { session_view::CHAT_BLOCK_H } else { 0.0 };
    (sidebar_w - PANE_EXTRA_W).min(logical_h * 0.94 - taken).clamp(MAP_MIN_PX, MAP_MAX_PX)
}

/// The warning over Start; it shows while [`start_blocker`] has one.
#[derive(Component)]
pub struct LobbyStartWarning;

pub(super) fn spawn_match_pane(body: &mut ChildBuilder<'_>) {
    let frame = Chrome::Plate(Plate::RivetedFrame);
    body.spawn((LobbySidebar, center_column_node(), frame, BackgroundColor(PANEL_BG), BorderColor(STEEL_EDGE))).with_children(|col| {
        col.spawn(Node { flex_shrink: 0.0, ..row_node(6.0) }).with_children(|line| {
            line.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() })
                .with_children(|title| spawn_parchment_block(title, LobbyTextRole::MapTitle, 15.0));
            spawn_button(line, LobbyButton::OpenMap, "CHANGE MAP", None, Val::Px(122.0), 34.0, 13.0, ROW_BG, BRASS);
        });
        spawn_minimap_with(col, false, MAP_MAX_PX, true);
        col.spawn(Node { flex_shrink: 0.0, ..row_node(8.0) }).with_children(|line| {
            line.spawn(Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                ..default()
            })
            .with_children(|parts| {
                for n in 0..SUMMARY_PARTS as u8 {
                    parts.spawn((
                        Text::new(""),
                        TextFont { font_size: 11.5, ..default() },
                        TextColor(PAPER),
                        TextLayout::new_with_no_wrap(),
                        LobbyTextRole::RulesPart(n),
                        FocusPolicy::Pass,
                    ));
                }
            });
            spawn_button(line, LobbyButton::OpenRules, "MATCH RULES\u{2026}", None, Val::Px(122.0), 32.0, 12.0, ROW_BG, BRASS);
        });
        // BUG-269: only this part scrolls, so no message ever pushes Start out of the window.
        col.spawn((ListScroll::Sidebar, ScrollPosition::default(), sidebar_scroll_node())).with_children(|col| {
            online::spawn_lobby_room_code(col);
            plain_text(col, "", 13.0, PAPER, LobbyTextRole::Status);
            session_view::spawn_session_chat(col);
            spawn_panel_scroll_tail(col);
        });
        spawn_stats_badge(col);
        col.spawn((LobbySidebarFooter, sidebar_footer_node())).with_children(spawn_footer);
    });
}

fn spawn_footer(col: &mut ChildBuilder<'_>) {
    col.spawn((
        LobbyStartWarning,
        Node {
            width: Val::Percent(100.0),
            flex_shrink: 0.0,
            padding: UiRect::axes(Val::Px(12.0), Val::Px(8.0)),
            border: UiRect::all(Val::Px(2.0)),
            display: Display::None,
            ..default()
        },
        crate::ui_chrome::NoChrome,
        BackgroundColor(WARNING_BG),
        BorderColor(WARNING_EDGE),
    ))
    .with_children(|plate| plain_text(plate, "", 13.0, PAPER, LobbyTextRole::Blocker));
    for (button, label) in [(LobbyButton::Resume, "Resume Match"), (LobbyButton::StartDraft, "Draft Teams & Map")] {
        spawn_button(col, button, label, None, Val::Percent(100.0), 36.0, 13.0, ROW_BG, BRASS);
    }
    col.spawn((
        Button,
        LobbyButton::Start,
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(54.0),
            flex_shrink: 0.0,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(2.0)),
            padding: UiRect::axes(Val::Px(LOBBY_BUTTON_PAD_X), Val::Px(0.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(GO),
        BorderColor(GO_EDGE),
        FocusPolicy::Block,
    ))
    .with_children(|btn| spawn_centered_caption(btn, "START MATCH", 20.0, Color::WHITE, Some(LobbyTextRole::Start)));
}

/// Amber, for a match that cannot start as it stands.
const WARNING_BG: Color = Color::srgb(0.36, 0.13, 0.04);
const WARNING_EDGE: Color = Color::srgb(1.0, 0.62, 0.16);

/// Options, Hotkeys, Mods and Swap Sides, under the teams.
pub(super) fn spawn_utility_bar(left: &mut ChildBuilder<'_>) {
    left.spawn((
        LobbyUtilityBar,
        Node { flex_shrink: 0.0, height: Val::Px(UTILITY_H), align_items: AlignItems::Stretch, ..row_node(8.0) },
    ))
    .with_children(|bar| {
        utility(bar, OptionsOpenButton, "OPTIONS", ());
        utility(bar, KeybindOpenButton, "HOTKEYS", ());
        utility(bar, LobbyButton::OpenMods, "MODS", LobbyTextRole::ModsButton);
        utility(bar, LobbyButton::SwapSides, "SWAP SIDES", ());
    });
}

/// The bar under the teams.
#[derive(Component)]
pub struct LobbyUtilityBar;

fn utility(bar: &mut ChildBuilder<'_>, kind: impl Bundle, label: &str, role: impl Bundle) {
    bar.spawn((
        Button,
        kind,
        Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            max_width: Val::Px(210.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(LOBBY_BUTTON_PAD_X)),
            overflow: Overflow::clip(),
            ..default()
        },
        Chrome::Steel(Rank::Utility),
        BackgroundColor(ROW_BG),
        BorderColor(STEEL_EDGE),
        FocusPolicy::Block,
    ))
    .with_children(|b| {
        b.spawn((
            Text::new(label),
            TextFont { font_size: 15.0, ..default() },
            TextColor(BUTTON_TEXT),
            TextLayout::new_with_linebreak(LineBreak::NoWrap),
            LobbyLabelFit { base: 15.0 },
            FocusPolicy::Pass,
            PickingBehavior::IGNORE,
            role,
        ));
    });
}

// ---------------------------------------------------------------------------------------
// What they say
// ---------------------------------------------------------------------------------------

/// Why Start would refuse, for the warning over it. A guest reads it too: the host is stuck.
pub(super) fn start_blocker(state: &LobbyState) -> Option<String> {
    let why = seats::line_up_problem(state)
        .or_else(|| state.build_check().is_mismatch().then(|| "the players run different versions of the game".to_string()))
        .or_else(|| state.stats_drift())?;
    Some(format!("CANNOT START: {why}."))
}

pub fn sync_start_warning(lobby: Res<LobbyState>, mut warnings: Query<&mut Node, With<LobbyStartWarning>>) {
    if !lobby.open {
        return;
    }
    for mut node in &mut warnings {
        set_display(&mut node, start_blocker(&lobby).is_some());
    }
}

/// The offline match behind the menu can be gone back to.
pub(super) fn may_resume(state: &LobbyState) -> bool {
    state.match_behind && matches!(state.net, NetMode::Offline) && state.session_view.is_none()
}

/// The mods of a match somebody else hosts: theirs to pick, everybody's to read.
pub(super) fn hosts_mods(state: &LobbyState) -> String {
    if state.session_view.is_some() {
        return "A server's matches are played without mods.".into();
    }
    let set = state.lobby.mod_set();
    if set.is_vanilla() {
        "The host picks the mods. This match has none.".into()
    } else {
        format!("The host picks the mods. This match has {}.", set.describe())
    }
}

/// `MODS (2)`.
pub(super) fn mods_label(state: &LobbyState) -> String {
    let own = if state.hosted_elsewhere() { 0 } else { state.enabled_mod_ids().len() };
    let on = own + state.lobby.active_mods.len();
    if on == 0 { "MODS".into() } else { format!("MODS ({on})") }
}

#[cfg(test)]
#[path = "match_pane_tests.rs"]
mod tests;
