//! The main menu's own steel: brushed gunmetal and antique brass, by the rank of a button.
//!
//! The plates are [`crate::ui_chrome::forged`]'s, drawn in code for a 4K screen: one lit line
//! above, a shaded foot below, no rivets and no seams down the sides. [`Rank`] says what a
//! button is made of, whatever colours its painter gives it, so two buttons of one rank never
//! differ. [`light_steel_buttons`] lights the caption and the glow round the brass one.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;

use crate::lobby::{LobbyLabelFit, PANEL_BG};
use crate::ui_chrome::{Chrome, Plate, Rank};

const CAPTION: Color = Color::srgb(0.95, 0.92, 0.84);
const CAPTION_LIT: Color = Color::srgb(1.0, 0.90, 0.62);
const GLOW: Color = Color::srgba(0.98, 0.72, 0.28, 0.42);
/// Beside the caption: the brass stripe on the left, and the same on the right to keep it
/// in the middle.
const CAPTION_MARGIN: f32 = 10.0;

#[derive(Component)]
pub(crate) struct SteelButton;

#[derive(Component)]
pub(crate) struct SteelCaption;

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
    forge(parent, kind, label, node, height, size, (Chrome::Auto, BackgroundColor(bg), BorderColor(edge)));
}

/// A button of the menu's column, made of what its `rank` calls for.
pub(crate) fn ranked_button(
    parent: &mut ChildBuilder<'_>,
    kind: impl Bundle,
    label: &str,
    width: Val,
    height: f32,
    size: f32,
    rank: Rank,
) {
    let node = Node { width, flex_shrink: 0.0, ..default() };
    let look = (Chrome::Steel(rank), BackgroundColor(crate::lobby::ROW_BG), BorderColor(crate::lobby::STEEL_EDGE));
    let glow = |color| BoxShadow {
        color,
        x_offset: Val::Px(0.0),
        y_offset: Val::Px(0.0),
        spread_radius: Val::Px(1.0),
        blur_radius: Val::Px(9.0),
    };
    if rank == Rank::Hero {
        forge(parent, (kind, glow(Color::NONE)), label, node, height, size, look);
    } else {
        forge(parent, kind, label, node, height, size, look);
    }
}

fn forge(
    parent: &mut ChildBuilder<'_>,
    kind: impl Bundle,
    label: &str,
    node: Node,
    height: f32,
    size: f32,
    look: (Chrome, BackgroundColor, BorderColor),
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
                padding: UiRect::horizontal(Val::Px(CAPTION_MARGIN)),
                overflow: Overflow::clip(),
                ..node
            },
            look,
            FocusPolicy::Block,
        ))
        .with_children(|b| {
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

/// A panel of the menu: `node` as one dark brushed sheet in a riveted steel frame.
pub(crate) fn steel_panel(
    parent: &mut ChildBuilder<'_>,
    node: Node,
    edge: Color,
    marker: impl Bundle,
    body: impl FnOnce(&mut ChildBuilder<'_>),
) {
    let node = Node { border: UiRect::all(Val::Px(2.0)), ..node };
    parent
        .spawn((node, Chrome::Plate(Plate::RivetedFrame), BackgroundColor(PANEL_BG), BorderColor(edge), marker))
        .with_children(body);
}

/// The caption lights up under the pointer, and brass glows.
#[allow(clippy::type_complexity)]
pub(crate) fn light_steel_buttons(
    mut buttons: Query<(&Interaction, &Children, Option<&mut BoxShadow>), (With<SteelButton>, Changed<Interaction>)>,
    mut captions: Query<&mut TextColor, With<SteelCaption>>,
) {
    for (interaction, parts, glow) in &mut buttons {
        let caption = match interaction {
            Interaction::None => CAPTION,
            Interaction::Hovered => CAPTION_LIT,
            Interaction::Pressed => Color::WHITE,
        };
        for part in parts {
            if let Ok(mut color) = captions.get_mut(*part) {
                color.0 = caption;
            }
        }
        if let Some(mut glow) = glow {
            glow.color = if *interaction == Interaction::None { Color::NONE } else { GLOW };
        }
    }
}
