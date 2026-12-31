//! The window the lobby's long lists come in: mods, maps and replays.
//!
//! Its size is its own and never that of what is in it. A list that gets longer scrolls, a
//! shorter one leaves air, and nothing the player is about to press moves away.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;

use super::war_room::whole;
use super::{LOADOUT_SCROLL_GAP, MUTED, PAPER, ROW_BG, STEEL_EDGE};
use crate::ui_button::Button;
use crate::ui_scroll::ScrollThumb;
use crate::ui_theme::{Face, Skin, ThemeRoot, ThemedButton, sheet};

/// The window of a long list. A small screen has no room for all of it, see [`window`].
pub(crate) const LIST_WINDOW: Vec2 = Vec2::new(1400.0, 900.0);
/// One line of a list.
pub(crate) const LIST_ROW_H: f32 = 34.0;
/// The tabs and filters beside a title, and so the least height of its line.
pub(crate) const TAB_H: f32 = 40.0;
/// The height of a button at the foot of a window, and the size of its letters.
pub(crate) const FOOT_BUTTON: (f32, f32) = (36.0, 17.0);

/// What lies over the whole screen behind a window, hidden until it is asked for.
pub(crate) fn shade(z: i32) -> impl Bundle {
    (
        ThemeRoot,
        Skin::Shade,
        Node { display: Display::None, justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..whole() },
        BackgroundColor(Color::NONE),
        ZIndex(z),
        GlobalZIndex(z),
        FocusPolicy::Block,
    )
}

/// A window of `size`, whatever `body` puts in it. `mark` goes on the window, `inner` on the
/// column its lines stand in.
pub(crate) fn window(
    shade: &mut ChildSpawnerCommands<'_>,
    size: Vec2,
    mark: impl Bundle,
    inner: impl Bundle,
    body: impl FnOnce(&mut ChildSpawnerCommands<'_>),
) {
    let node = Node {
        width: Val::Px(size.x),
        max_width: Val::Percent(94.0),
        height: Val::Px(size.y),
        max_height: Val::Percent(92.0),
        flex_shrink: 0.0,
        // Where there is a metal frame it shows only round the slate.
        padding: UiRect::all(Val::Px(crate::gui::OPTIONS_FRAME_PX)),
        ..column(0.0)
    };
    sheet(shade, Skin::Window, node, mark, |frame| {
        let node = Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_height: Val::Px(0.0),
            padding: UiRect::axes(Val::Px(18.0), Val::Px(10.0)),
            ..column(10.0)
        };
        frame.spawn((inner, Skin::Slate, node, BackgroundColor(Color::NONE))).with_children(body);
    });
}

pub(crate) fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), ..default() }
}

/// What is left of a row or column goes here.
pub(crate) fn grow(parent: &mut ChildSpawnerCommands<'_>) {
    parent.spawn(Node { flex_grow: 1.0, ..default() });
}

/// A list that has the room its parent leaves, and scrolls in it.
pub(crate) fn scroll_list(parent: &mut ChildSpawnerCommands<'_>, list: impl Bundle, gap: f32, rows: impl FnOnce(&mut ChildSpawnerCommands<'_>)) {
    let room = || Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), min_height: Val::Px(0.0), ..default() };
    parent.spawn(room()).with_children(|area| {
        let node = Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), overflow: Overflow::scroll_y(), ..room() };
        area.spawn((list, node)).with_children(rows);
        let node = Node { position_type: PositionType::Absolute, right: Val::Px(-9.0), width: Val::Px(3.0), display: Display::None, ..default() };
        area.spawn((ScrollThumb, Skin::Hairline, node, BackgroundColor(Color::NONE), Pickable::IGNORE));
    });
}

/// One line of a list: what it is called, and a few quiet facts at its end.
pub(crate) fn list_row(list: &mut ChildSpawnerCommands<'_>, kind: impl Bundle, name: impl Bundle, facts: impl Bundle) {
    let node = Node {
        width: Val::Percent(100.0),
        height: Val::Px(LIST_ROW_H),
        flex_shrink: 0.0,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::SpaceBetween,
        column_gap: Val::Px(16.0),
        padding: UiRect::horizontal(Val::Px(14.0)),
        border: UiRect::left(Val::Px(3.0)),
        overflow: Overflow::clip(),
        ..default()
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    list.spawn((Button, kind, ThemedButton::Row, node, flat)).with_children(|row| {
        line(row, Face::Strong, 19.0, PAPER, name);
        line(row, Face::Body, 14.0, MUTED, facts);
    });
}

/// A text on one line that lets the pointer through.
pub(crate) fn line(parent: &mut ChildSpawnerCommands<'_>, face: Face, size: f32, color: Color, role: impl Bundle) {
    parent.spawn((
        Text::new(""),
        TextFont { font_size: FontSize::Px(size), ..default() },
        TextColor(color),
        TextLayout::linebreak(LineBreak::NoWrap),
        Node { flex_shrink: 0.0, ..default() },
        face,
        FocusPolicy::Pass,
        Pickable::IGNORE,
        role,
    ));
}

/// The gap between two lines of a list, which the wheel's reckoning knows as well.
pub(crate) const LIST_GAP: f32 = LOADOUT_SCROLL_GAP;

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
