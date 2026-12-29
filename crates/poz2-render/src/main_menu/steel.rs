//! The steel buttons of the Options window: brushed gunmetal and brass, picked by their colours.
//!
//! The plates are [`crate::ui_chrome::forged`]'s, drawn in code for a 4K screen: one lit line
//! above, a shaded foot below, no rivets and no seams down the sides. [`light_steel_buttons`]
//! lights the caption.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;

use crate::lobby::LobbyLabelFit;
use crate::ui_chrome::Chrome;

const CAPTION: Color = Color::srgb(0.95, 0.92, 0.84);
const CAPTION_LIT: Color = Color::srgb(1.0, 0.90, 0.62);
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

/// The caption lights up under the pointer.
pub(crate) fn light_steel_buttons(
    buttons: Query<(&Interaction, &Children), (With<SteelButton>, Changed<Interaction>)>,
    mut captions: Query<&mut TextColor, With<SteelCaption>>,
) {
    for (interaction, parts) in &buttons {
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
    }
}
