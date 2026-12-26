//! The steel buttons and labels the online screens and the main menu are built from.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;

use super::{BUTTON_TEXT, LobbyLabelFit};

/// A label carrying `role` (`()` for a fixed one). With a `width` it stays on one line and is
/// clipped there; without, it wraps.
pub(crate) fn text(
    parent: &mut ChildBuilder<'_>,
    text: &str,
    size: f32,
    color: Color,
    width: Option<f32>,
    role: impl Bundle,
) {
    let mut node = Node { flex_shrink: 0.0, overflow: Overflow::clip(), ..default() };
    if let Some(w) = width {
        node.width = Val::Px(w);
    }
    parent.spawn((
        Text::new(text),
        TextFont { font_size: size, ..default() },
        TextColor(color),
        TextLayout::new_with_linebreak(if width.is_some() { LineBreak::NoWrap } else { LineBreak::WordBoundary }),
        node,
        FocusPolicy::Pass,
        PickingBehavior::IGNORE,
        role,
    ));
}

/// A riveted button of `kind` whose caption carries `role` and shrinks to fit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn button(
    parent: &mut ChildBuilder<'_>,
    kind: impl Bundle,
    label: &str,
    role: impl Bundle,
    width: Val,
    height: f32,
    size: f32,
    bg: Color,
    edge: Color,
) {
    parent
        .spawn((
            Button,
            kind,
            Node {
                width,
                height: Val::Px(height),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.5)),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(0.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(bg),
            BorderColor(edge),
            FocusPolicy::Block,
        ))
        .with_children(|inner| {
            inner.spawn((
                Text::new(label),
                TextFont { font_size: size, ..default() },
                TextColor(BUTTON_TEXT),
                TextLayout::new_with_linebreak(LineBreak::NoWrap),
                LobbyLabelFit { base: size },
                FocusPolicy::Pass,
                PickingBehavior::IGNORE,
                role,
            ));
        });
}

/// A full-width row of `gap`-spaced children.
pub(crate) fn row(gap: f32) -> Node {
    Node {
        width: Val::Percent(100.0),
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Center,
        column_gap: Val::Px(gap),
        flex_shrink: 0.0,
        ..default()
    }
}

/// Write `want` only when it differs, so an unchanged label is not laid out again.
pub(crate) fn set_text(text: &mut Mut<Text>, want: String) {
    if text.0 != want {
        text.0 = want;
    }
}

pub(crate) fn set_color(color: &mut Mut<TextColor>, want: Color) {
    if color.0 != want {
        color.0 = want;
    }
}
