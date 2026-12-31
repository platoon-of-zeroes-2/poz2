//! The right side of the Match Lobby, which never moves: the map with its start pins under its
//! name and *Change Map*, the card of the match rules with the way to the whole sheet
//! ([`super::rules_card`]), and Start at the foot with the room code over it. What there is to
//! tell (the status line, the chat) scrolls between them. Under the teams lies the utility bar.

use super::hints::Hint;
use super::*;
use crate::encyclopedia::BookButton;
use crate::ui_button::Button;
use crate::main_menu::MenuButton;

/// Border of the map preview's frame, both sides, and of the pane round it.
const PANE_EXTRA_W: f32 = 2.0 * (MAP_FRAME_PAD + LOBBY_PANEL_PAD + LOBBY_PANEL_BORDER);
/// Height the pane needs besides the map: its title, the card of standard rules, the footer,
/// and what a few lines between them take.
const PANE_EXTRA_H: f32 = 496.0;
const MAP_MIN_PX: f32 = 170.0;
const MAP_MAX_PX: f32 = 400.0;
/// The row over the map, as high with *Change Map* as without.
const TITLE_ROW_H: f32 = 34.0;
const CHANGE_MAP_W: f32 = 134.0;
const UTILITY_H: f32 = 44.0;
/// The one thing to press here.
pub(super) const START_H: f32 = 62.0;
const START_FONT: f32 = 32.0;

/// Edge of the map preview in a sidebar `sidebar_w` wide in a window `logical_h` high. Nothing but
/// the window decides it: neither the changed rules nor a server's chat, which scrolls, makes the
/// map jump.
pub(super) fn map_size(sidebar_w: f32, logical_h: f32) -> f32 {
    (sidebar_w - PANE_EXTRA_W).min(logical_h * 0.94 - PANE_EXTRA_H).clamp(MAP_MIN_PX, MAP_MAX_PX)
}

/// How many changed rules the card can list in such a pane under its map ([`map_size`]).
pub(super) fn rule_lines(sidebar_w: f32, logical_h: f32) -> usize {
    let spare = logical_h * 0.94 - PANE_EXTRA_H - map_size(sidebar_w, logical_h);
    // The messages between the card and the footer give a little.
    ((spare / rules_card::LINE_H) as usize + 1).clamp(rules_card::FEWEST_LINES, rules_card::MOST_LINES)
}

/// The place over Start for what only one kind of match has: a room's code, the way back into a
/// match against the AI, the captains' draft. It is kept while there is none of them, so
/// VS AI, PRIVATE and PUBLIC all have the same pane round it.
#[derive(Component)]
pub(crate) struct ModeSlot;

/// Three lines of a room's code, or one with the draft under it.
const MODE_SLOT_H: f32 = 68.0;

/// The warning over Start; it shows while [`start_blocker`] has one.
#[derive(Component)]
pub struct LobbyStartWarning;

pub(super) fn spawn_match_pane(body: &mut ChildSpawnerCommands<'_>) {
    let frame = SteelBox::plated(Chrome::Plate(Plate::RivetedFrame));
    body.spawn((LobbySidebar, center_column_node(), frame, BackgroundColor(PANEL_BG), BorderColor::all(STEEL_EDGE))).with_children(|col| {
        col.spawn(Node { flex_shrink: 0.0, min_height: Val::Px(TITLE_ROW_H), ..row_node(6.0) }).with_children(|line| {
            line.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() })
                .with_children(|title| {
                    // Steel has a strip of paper for it.
                    title
                        .spawn((OnlyIn::Steel, Node { width: Val::Percent(100.0), ..default() }))
                        .with_children(|strip| spawn_parchment_block(strip, LobbyTextRole::MapTitle, 15.0));
                    title
                        .spawn((OnlyIn::Flat, Node { display: Display::None, ..default() }))
                        .with_children(|name| plain_text(name, "", 26.0, PAPER, LobbyTextRole::MapTitle));
                });
            let change = (LobbyButton::OpenMap, ThemedButton::Tool);
            // Its place is kept where only the host changes the map.
            line.spawn(Node { width: Val::Px(CHANGE_MAP_W), flex_shrink: 0.0, ..default() }).with_children(|place| {
                let full = Val::Percent(100.0);
                spawn_button_at(place, change, "CHANGE MAP", None, full, TITLE_ROW_H, 16.0, ROW_BG, BRASS, JustifyContent::FlexEnd);
            });
        });
        spawn_minimap_with(col, false, MAP_MAX_PX, true);
        rules_card::spawn_rules_card(col);
        // BUG-269: only this part scrolls, so no message ever pushes Start out of the window.
        col.spawn((ListScroll::Sidebar, ScrollPosition::default(), sidebar_scroll_node())).with_children(|col| {
            plain_text(col, "", 14.0, PAPER, LobbyTextRole::Status);
            online::spawn_room_status(col);
            session_view::spawn_session_odds(col);
            session_view::spawn_session_chat(col);
            spawn_panel_scroll_tail(col);
        });
        spawn_stats_badge(col);
        col.spawn((LobbySidebarFooter, sidebar_footer_node())).with_children(spawn_footer);
    });
}

fn spawn_footer(col: &mut ChildSpawnerCommands<'_>) {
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
        BorderColor::all(WARNING_EDGE),
    ))
    .with_children(|plate| plain_text(plate, "", 13.0, PAPER, LobbyTextRole::Blocker));
    let slot = Node {
        width: Val::Percent(100.0),
        min_height: Val::Px(MODE_SLOT_H),
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        justify_content: JustifyContent::FlexEnd,
        row_gap: Val::Px(4.0),
        ..default()
    };
    col.spawn((ModeSlot, slot)).with_children(|slot| {
        online::spawn_lobby_room_code(slot);
        for (button, label) in [(LobbyButton::Resume, "Resume Match"), (LobbyButton::StartDraft, "Draft Teams & Map")] {
            spawn_button(slot, button, label, None, Val::Percent(100.0), 36.0, 17.0, ROW_BG, BRASS);
        }
    });
    col.spawn((
        Button,
        LobbyButton::Start,
        ThemedButton::Cta,
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(START_H),
            flex_shrink: 0.0,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(Val::Px(2.0)),
            padding: UiRect::axes(Val::Px(LOBBY_BUTTON_PAD_X), Val::Px(0.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(GO),
        BorderColor::all(GO_EDGE),
        FocusPolicy::Block,
    ))
    .with_children(|btn| {
        btn.spawn((
            Text::new("START MATCH"),
            TextFont { font_size: FontSize::Px(START_FONT), ..default() },
            TextColor(Color::WHITE),
            TextLayout::linebreak(LineBreak::NoWrap),
            LobbyLabelFit { base: START_FONT },
            LobbyTextRole::Start,
            FocusPolicy::Pass,
            Pickable::IGNORE,
        ));
    });
}

/// Amber, for a match that cannot start as it stands.
const WARNING_BG: Color = Color::srgb(0.36, 0.13, 0.04);
const WARNING_EDGE: Color = Color::srgb(1.0, 0.62, 0.16);

/// The way back, Options, Hotkeys, Mods and the Encyclopedia, under the teams.
pub(super) fn spawn_utility_bar(left: &mut ChildSpawnerCommands<'_>) {
    left.spawn((
        LobbyUtilityBar,
        Node { flex_shrink: 0.0, height: Val::Px(UTILITY_H), align_items: AlignItems::Stretch, ..row_node(8.0) },
    ))
    .with_children(|bar| {
        // In a server's room the way out of it stands in the place of the main menu's, as wide.
        utility(bar, MenuButton::Home, "MAIN MENU", (), WAY_OUT_W);
        utility(bar, LobbyButton::LeaveRoom, "LEAVE", (), WAY_OUT_W);
        utility(bar, OptionsOpenButton, "OPTIONS", (), 104.0);
        utility(bar, KeybindOpenButton, "HOTKEYS", (), 104.0);
        utility(bar, LobbyButton::OpenMods, "MODS", LobbyTextRole::ModsButton, 116.0);
        utility(bar, BookButton::Open, "ENCYCLOPEDIA", (), 136.0);
        // The host's, in a server's room.
        let smaller = (LobbyButton::RoomSizeDown, Hint::line("One size smaller. Empty seats go first, then AI players."));
        utility(bar, smaller, "-", (), SMALLER_W);
        let larger = (LobbyButton::RoomSize, Hint::line("One size larger."));
        utility(bar, larger, "SIZE", LobbyTextRole::RoomSize, 110.0);
    });
}

const WAY_OUT_W: f32 = 120.0;
/// The button beside the room's size.
const SMALLER_W: f32 = 40.0;

/// The bar under the teams.
#[derive(Component)]
pub struct LobbyUtilityBar;

/// `width`: what it has where the bar has room for all of them.
fn utility(bar: &mut ChildSpawnerCommands<'_>, kind: impl Bundle, label: &str, role: impl Bundle, width: f32) {
    bar.spawn((
        Button,
        kind,
        Node {
            width: Val::Px(width),
            min_width: Val::Px(0.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(LOBBY_BUTTON_PAD_X)),
            overflow: Overflow::clip(),
            ..default()
        },
        ThemedButton::Tool,
        Chrome::Steel,
        BackgroundColor(ROW_BG),
        BorderColor::all(STEEL_EDGE),
        FocusPolicy::Block,
    ))
    .with_children(|b| {
        b.spawn((
            Text::new(label),
            TextFont { font_size: FontSize::Px(18.0), ..default() },
            TextColor(BUTTON_TEXT),
            TextLayout::linebreak(LineBreak::NoWrap),
            LobbyLabelFit { base: 18.0 },
            FocusPolicy::Pass,
            Pickable::IGNORE,
            role,
        ));
    });
}

// ---------------------------------------------------------------------------------------
// What they say
// ---------------------------------------------------------------------------------------

/// Why Start would refuse, for the warning over it. A guest reads it too: the host is stuck.
pub(super) fn start_blocker(state: &LobbyState) -> Option<String> {
    // Not only the host's trouble: whoever lacks the map cannot come along.
    if let Some(problem) = state.session_view.as_ref().and_then(|view| view.map_problem()) {
        return Some(format!("CANNOT PLAY: {problem}."));
    }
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

/// `MODS (2)`: the mods somebody switched on. A custom map archive is on by itself and changes nothing,
/// so it does not count.
pub(super) fn mods_label(state: &LobbyState) -> String {
    let own = !state.hosted_elsewhere();
    let chosen = state.mod_registry.enabled().filter(|record| own && record.manifest.mod_type != poz2_vfs::ModKind::MapPack);
    let on = chosen.count() + state.lobby.active_mods.len();
    if on == 0 { "MODS".into() } else { format!("MODS ({on})") }
}

#[cfg(test)]
#[path = "match_pane_tests.rs"]
mod tests;
