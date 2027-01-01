//! What a control says when the pointer rests on it: a small sheet beside the control, for any
//! button or card of the menus that carries a [`Hint`].

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::window::PrimaryWindow;

use super::widgets::text;
use super::{BRASS, PANEL_BG, PAPER};
use crate::player_cards::CARD_Z;
use crate::ui_chrome::{Chrome, Plate};
use crate::ui_button::Interaction;
use crate::ui_theme::{DarkGround, Skin, ThemeRoot};

/// Over the sheets and the Options window, under a player's card.
const HINT_Z: i32 = CARD_Z - 1;
const HINT_W: f32 = 340.0;
/// Room between the control, the sheet and the window's edge.
const GAP: f32 = 8.0;

/// A heading, and what there is to know. Nothing shows while both are empty.
#[derive(Component, Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Hint {
    pub title: String,
    pub body: String,
}

impl Hint {
    pub(crate) fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self { title: title.into(), body: body.into() }
    }

    /// `body` alone.
    pub(crate) fn line(body: &str) -> Self {
        Self::new("", body)
    }

    fn is_empty(&self) -> bool {
        self.title.is_empty() && self.body.is_empty()
    }
}

/// Room under a control (px) that its sheet leaves free: what belongs to the control stands there.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct HintClearance(pub f32);

/// The sheet, while one is up.
#[derive(Component)]
pub(crate) struct HintSheet;

/// Where the sheet goes: under a control in the upper half of the window, over one in the lower.
fn place(control: Rect, screen: Vec2) -> Node {
    let left = (control.center().x - HINT_W * 0.5).min(screen.x - HINT_W - GAP).max(GAP);
    let below = control.center().y < screen.y * 0.5;
    let (top, bottom) = if below {
        (Val::Px(control.max.y + GAP), Val::Auto)
    } else {
        (Val::Auto, Val::Px(screen.y - control.min.y + GAP))
    };
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(left),
        top,
        bottom,
        width: Val::Px(HINT_W),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(4.0),
        padding: UiRect::axes(Val::Px(14.0), Val::Px(11.0)),
        border: UiRect::all(Val::Px(1.0)),
        ..default()
    }
}

#[allow(clippy::type_complexity)]
pub(crate) fn show_hints(
    mut commands: Commands,
    scale: Option<Res<UiScale>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    controls: Query<(Entity, &Hint, &Interaction, &ComputedNode, &UiGlobalTransform, Option<&HintClearance>)>,
    sheets: Query<Entity, With<HintSheet>>,
    mut shown: Local<Option<(Entity, Hint)>>,
) {
    // The focus pass takes the hover from whatever is hidden.
    let on = controls.iter().find(|(_, hint, interaction, node, ..)| {
        **interaction != Interaction::None && !hint.is_empty() && !node.is_empty()
    });
    let want = on.map(|(e, hint, ..)| (e, hint.clone()));
    if *shown == want {
        return;
    }
    sheets.iter().for_each(|e| commands.entity(e).despawn());
    *shown = want;
    let (Some((_, hint, _, node, at, clearance)), Ok(window)) = (on, windows.single()) else { return };
    let k = node.inverse_scale_factor();
    let mut control = Rect::from_center_size(at.translation * k, node.size() * k);
    control.max.y += clearance.map_or(0.0, |room| room.0);
    let screen = window.size() / scale.map_or(1.0, |s| s.0).max(0.01);
    commands
        .spawn((
            HintSheet,
            place(control, screen),
            (ThemeRoot, DarkGround, Skin::Tip, Chrome::Plate(Plate::Tooltip)),
            BackgroundColor(PANEL_BG),
            BorderColor::all(BRASS),
            GlobalZIndex(HINT_Z),
            Pickable::IGNORE,
        ))
        .with_children(|p| {
            if !hint.title.is_empty() {
                text(p, &hint.title, 15.0, BRASS, None, ());
            }
            if !hint.body.is_empty() {
                // A path comes without a space to break at.
                let layout = TextLayout::linebreak(LineBreak::WordOrCharacter);
                p.spawn((Text::new(&hint.body), TextFont { font_size: FontSize::Px(13.0), ..default() }, TextColor(PAPER), layout));
            }
        });
}
