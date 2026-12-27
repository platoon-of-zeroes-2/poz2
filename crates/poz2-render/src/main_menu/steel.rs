//! The main menu's own steel: heavy dark plates with a cut bevel, as on a tank's hatch.
//!
//! The body of a button and the frame of a panel are the retail plates of [`crate::ui_chrome`]
//! (riveted steel, the red one under the pointer, the bronze one of what matters). The retail
//! button sprite is 190x32 pixels though: on a 4K screen its edges are a blur. So every edge
//! is drawn over it from plain boxes at the window's own resolution: a black rim, a broad lit
//! lip above and to the left, a deep shaded one below and to the right, a groove inside them
//! and a rivet in each corner. They stay sharp from 1280x720 to 3840x2160.
//!
//! A button keeps its [`BackgroundColor`] and [`BorderColor`] for whoever paints its state (the
//! menu, the online panel, the lobby); the chrome turns them into a plate, and
//! [`light_steel_buttons`] lights the caption and pushes the bevel in.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;

use crate::lobby::{LobbyLabelFit, PANEL_BG};
use crate::ui_chrome::{Chrome, NoChrome, Plate};

const CAPTION: Color = Color::srgb(0.95, 0.92, 0.84);
const CAPTION_LIT: Color = Color::srgb(1.0, 0.90, 0.62);
const RIM: Color = Color::srgba(0.0, 0.0, 0.0, 0.92);
const RIM_W: f32 = 2.0;
/// The lit and the shaded lip of a plate that stands out.
const LIT: Color = Color::srgba(1.0, 0.95, 0.84, 0.34);
const SHADED: Color = Color::srgba(0.0, 0.0, 0.0, 0.62);
/// How broad they are: heavy steel is thick.
const LIT_W: f32 = 2.0;
const SHADED_W: f32 = 4.0;
/// Lower than this a button has no room for rivets.
const RIVETS_FROM_H: f32 = 44.0;
const RIVET_W: f32 = 5.0;
/// From the edge of the plate to a rivet.
const RIVET_IN: f32 = 8.0;
/// Between the riveted frame of a panel and the slate in it.
const FRAME_W: f32 = 6.0;

#[derive(Component)]
pub(crate) struct SteelButton;

/// The upper left lip of a button's bevel, or the lower right one.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SteelLip {
    Upper,
    Lower,
}

#[derive(Component)]
pub(crate) struct SteelRivet;

/// The dark sheet in a panel's frame. The plate behind it has a bright seam down its middle.
#[derive(Component)]
pub(crate) struct SteelSlate;

#[derive(Component)]
pub(crate) struct SteelCaption;

const ZERO: Val = Val::Px(0.0);

/// One flat piece of a bevel, `node` from the edges of its box. The pointer goes through it.
fn facet(parent: &mut ChildBuilder<'_>, node: Node, color: Color, marker: impl Bundle) {
    parent.spawn((
        Node { position_type: PositionType::Absolute, ..node },
        NoChrome,
        BackgroundColor(color),
        FocusPolicy::Pass,
        PickingBehavior::IGNORE,
        marker,
    ));
}

/// The cut edge of a heavy plate, over the whole of a box without a border.
fn bevel(parent: &mut ChildBuilder<'_>, height: f32) {
    let (rim, lit, shaded) = (Val::Px(RIM_W), Val::Px(LIT_W), Val::Px(SHADED_W));
    // The plate is rounded: its lower half falls into the dark.
    let across = Node { left: rim, right: rim, ..default() };
    facet(parent, Node { bottom: rim, height: Val::Percent(46.0), ..across.clone() }, Color::srgba(0.0, 0.0, 0.0, 0.20), ());
    facet(parent, Node { top: rim, height: lit, ..across.clone() }, LIT, SteelLip::Upper);
    facet(parent, Node { bottom: rim, height: shaded, ..across }, SHADED, SteelLip::Lower);
    let down = Node { top: rim, bottom: rim, ..default() };
    facet(parent, Node { left: rim, width: lit, ..down.clone() }, LIT, SteelLip::Upper);
    facet(parent, Node { right: rim, width: shaded, ..down }, SHADED, SteelLip::Lower);
    // The black rim it is cut out along.
    for edge in [
        Node { left: ZERO, right: ZERO, top: ZERO, height: rim, ..default() },
        Node { left: ZERO, right: ZERO, bottom: ZERO, height: rim, ..default() },
        Node { left: ZERO, top: ZERO, bottom: ZERO, width: rim, ..default() },
        Node { right: ZERO, top: ZERO, bottom: ZERO, width: rim, ..default() },
    ] {
        facet(parent, edge, RIM, ());
    }
    if height >= RIVETS_FROM_H {
        let (near, far) = (Val::Px(RIVET_IN), Val::Auto);
        for (left, right) in [(near, far), (far, near)] {
            for (top, bottom) in [(near, far), (far, Val::Px(RIVET_IN + 1.0))] {
                rivet(parent, Node { left, right, top, bottom, ..default() });
            }
        }
    }
}

/// A round head that catches the light on top, in the dark of its hole.
fn rivet(parent: &mut ChildBuilder<'_>, node: Node) {
    parent
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                width: Val::Px(RIVET_W + 2.0),
                height: Val::Px(RIVET_W + 2.0),
                ..node
            },
            NoChrome,
            SteelRivet,
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.75)),
            BorderRadius::MAX,
            FocusPolicy::Pass,
            PickingBehavior::IGNORE,
        ))
        .with_children(|hole| {
            let head = |at: f32, w: f32, light: f32| {
                let px = Val::Px;
                (
                    Node { position_type: PositionType::Absolute, left: px(at), top: px(at), width: px(w), height: px(w), ..default() },
                    NoChrome,
                    BackgroundColor(Color::srgb(light, light * 0.97, light * 0.90)),
                    BorderRadius::MAX,
                    FocusPolicy::Pass,
                    PickingBehavior::IGNORE,
                )
            };
            hole.spawn(head(1.0, RIVET_W, 0.30));
            hole.spawn(head(1.5, RIVET_W * 0.5, 0.62));
        });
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
                padding: UiRect::horizontal(Val::Px(caption_margin(height))),
                overflow: Overflow::clip(),
                ..node
            },
            Chrome::Auto,
            BackgroundColor(bg),
            BorderColor(edge),
            FocusPolicy::Block,
        ))
        .with_children(|b| {
            bevel(b, height);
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

/// Room beside the caption, for the bevel and the rivets.
fn caption_margin(height: f32) -> f32 {
    if height >= RIVETS_FROM_H { RIVET_IN + RIVET_W + 3.0 } else { RIM_W + SHADED_W + 2.0 }
}

/// A panel of the menu: `node` in a riveted steel frame, a dark slate behind what is in it.
pub(crate) fn steel_panel(
    parent: &mut ChildBuilder<'_>,
    node: Node,
    edge: Color,
    marker: impl Bundle,
    body: impl FnOnce(&mut ChildBuilder<'_>),
) {
    let node = Node { border: UiRect::all(Val::Px(2.0)), ..node };
    parent
        .spawn((node, Chrome::Plate(Plate::Panel), BackgroundColor(PANEL_BG), BorderColor(edge), marker))
        .with_children(|p| {
            // From the frame's inner edge on the near sides, from its outer one on the far sides.
            let (near, far) = (Val::Px(FRAME_W), Val::Px(FRAME_W + 2.0));
            let slate = Node { left: near, top: near, right: far, bottom: far, ..default() };
            facet(p, slate, crate::gui::OPTIONS_SLATE, SteelSlate);
            body(p);
        });
}

/// The caption lights up under the pointer, and a pressed plate goes in: its upper lip lies in
/// the shade then and its lower one in the light.
#[allow(clippy::type_complexity)]
pub(crate) fn light_steel_buttons(
    buttons: Query<(&Interaction, &Children), (With<SteelButton>, Changed<Interaction>)>,
    mut lips: Query<(&SteelLip, &mut BackgroundColor)>,
    mut captions: Query<&mut TextColor, With<SteelCaption>>,
) {
    for (interaction, parts) in &buttons {
        let pressed = *interaction == Interaction::Pressed;
        let caption = match interaction {
            Interaction::None => CAPTION,
            Interaction::Hovered => CAPTION_LIT,
            Interaction::Pressed => Color::WHITE,
        };
        for part in parts {
            if let Ok((lip, mut fill)) = lips.get_mut(*part) {
                let lit = (*lip == SteelLip::Upper) != pressed;
                fill.set_if_neq(BackgroundColor(if lit { LIT } else { SHADED }));
            }
            if let Ok(mut color) = captions.get_mut(*part) {
                color.0 = caption;
            }
        }
    }
}
