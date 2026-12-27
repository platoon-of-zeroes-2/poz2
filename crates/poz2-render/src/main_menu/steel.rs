//! The main menu's own steel: panels and buttons drawn from plain boxes and hairlines.
//!
//! The retail button sprite is 190x32 pixels. Stretched over a 340 px button on a 4K screen it
//! is a blur, so nothing here is a sprite: every edge is laid out at the window's own
//! resolution and stays one sharp line from 1280x720 to 3840x2160.
//!
//! A button keeps its [`BackgroundColor`] and [`BorderColor`] for whoever paints its state (the
//! menu, the online panel, the lobby); [`light_steel_buttons`] only answers the pointer with
//! the brass bar and the caption.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;

use crate::lobby::{BRASS_DIM, GO_EDGE, LobbyLabelFit, MILITARY_BRASS, PANEL_BG};
use crate::ui_chrome::NoChrome;

const CAPTION: Color = Color::srgb(0.95, 0.92, 0.84);
const CAPTION_LIT: Color = Color::srgb(1.0, 0.90, 0.62);
/// The dark gap that lifts a box off what lies behind it.
const RIM: Color = Color::srgba(0.0, 0.0, 0.0, 0.62);
const BAR_W: f32 = 5.0;

#[derive(Component)]
pub(crate) struct SteelButton;

/// The brass bar down a button's left edge.
#[derive(Component)]
pub(crate) struct SteelBar;

#[derive(Component)]
pub(crate) struct SteelCaption;

/// One flat piece of a bevel, `node` from the edges of its box. The pointer goes through it.
fn facet(parent: &mut ChildBuilder<'_>, node: Node, color: Color, marker: impl Bundle) {
    parent.spawn((
        Node { position_type: PositionType::Absolute, ..node },
        BackgroundColor(color),
        FocusPolicy::Pass,
        PickingBehavior::IGNORE,
        marker,
    ));
}

/// Light from above: a bright upper half with a hairline on it, a dark lower lip.
fn bevel(parent: &mut ChildBuilder<'_>, sheen: Val, lip: f32) {
    let zero = Val::Px(0.0);
    let across = Node { left: zero, right: zero, ..default() };
    facet(parent, Node { top: zero, height: sheen, ..across.clone() }, Color::srgba(1.0, 1.0, 1.0, 0.045), ());
    facet(parent, Node { top: zero, height: Val::Px(1.5), ..across.clone() }, Color::srgba(1.0, 0.97, 0.88, 0.22), ());
    facet(parent, Node { bottom: zero, height: Val::Px(lip), ..across }, Color::srgba(0.0, 0.0, 0.0, 0.40), ());
}

fn rim() -> Outline {
    Outline { width: Val::Px(2.0), offset: Val::Px(0.0), color: RIM }
}

/// A button of `kind`; the caption shrinks to fit ([`crate::lobby::fit_lobby_button_labels`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn steel_button(
    parent: &mut ChildBuilder<'_>,
    kind: impl Bundle,
    label: &str,
    width: Val,
    height: f32,
    size: f32,
    bg: Color,
    edge: Color,
) {
    let node = Node { width, flex_shrink: 0.0, ..default() };
    steel_button_in(parent, kind, label, node, height, size, bg, edge);
}

/// The same in a `node` of the caller's: how it shares its row is theirs to say.
#[allow(clippy::too_many_arguments)]
pub(crate) fn steel_button_in(
    parent: &mut ChildBuilder<'_>,
    kind: impl Bundle,
    label: &str,
    node: Node,
    height: f32,
    size: f32,
    bg: Color,
    edge: Color,
) {
    parent
        .spawn((
            Button,
            SteelButton,
            kind,
            Node {
                height: Val::Px(height),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(2.0)),
                padding: UiRect::horizontal(Val::Px(BAR_W + 3.0)),
                overflow: Overflow::clip(),
                ..node
            },
            NoChrome,
            BackgroundColor(bg),
            BorderColor(edge),
            rim(),
            FocusPolicy::Block,
        ))
        .with_children(|b| {
            bevel(b, Val::Percent(50.0), 3.0);
            let zero = Val::Px(0.0);
            let bar = Node { left: zero, top: zero, bottom: zero, width: Val::Px(BAR_W), ..default() };
            facet(b, bar, BRASS_DIM, SteelBar);
            b.spawn((
                Text::new(label),
                TextFont { font_size: size, ..default() },
                TextColor(CAPTION),
                TextLayout::new_with_linebreak(LineBreak::NoWrap),
                LobbyLabelFit { base: size },
                SteelCaption,
                FocusPolicy::Pass,
                PickingBehavior::IGNORE,
            ));
        });
}

/// A panel of the menu: `node` in a sharp steel frame.
pub(crate) fn steel_panel(
    parent: &mut ChildBuilder<'_>,
    node: Node,
    edge: Color,
    marker: impl Bundle,
    body: impl FnOnce(&mut ChildBuilder<'_>),
) {
    let node = Node { border: UiRect::all(Val::Px(2.0)), ..node };
    parent
        .spawn((node, NoChrome, BackgroundColor(PANEL_BG), BorderColor(edge), rim(), marker))
        .with_children(|p| {
            bevel(p, Val::Px(0.0), 2.0);
            body(p);
        });
}

/// Brass under the pointer.
#[allow(clippy::type_complexity)]
pub(crate) fn light_steel_buttons(
    buttons: Query<(&Interaction, &Children), (With<SteelButton>, Changed<Interaction>)>,
    mut bars: Query<&mut BackgroundColor, With<SteelBar>>,
    mut captions: Query<&mut TextColor, With<SteelCaption>>,
) {
    for (interaction, parts) in &buttons {
        let (bar, caption) = match interaction {
            Interaction::None => (BRASS_DIM, CAPTION),
            Interaction::Hovered => (MILITARY_BRASS, CAPTION_LIT),
            Interaction::Pressed => (GO_EDGE, Color::WHITE),
        };
        for part in parts {
            if let Ok(mut fill) = bars.get_mut(*part) {
                fill.set_if_neq(BackgroundColor(bar));
            }
            if let Ok(mut color) = captions.get_mut(*part) {
                color.0 = caption;
            }
        }
    }
}
