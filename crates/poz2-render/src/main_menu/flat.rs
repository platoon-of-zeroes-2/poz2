//! The main menu's own look: flat text on matte dark glass over a wallpaper.
//!
//! No plates, no bevels, no glow. What can be pressed is told by a hairline or by nothing at
//! all, and answers the pointer with warm ivory letters; a line of the navigation also gets a
//! thin brass mark at its left. [`paint_flat_buttons`] has the last word on these colours:
//! some of the buttons are painted by the lobby's systems too, in the steel they wear there.

use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;

use crate::lobby::LobbyLabelFit;
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome::NoChrome;

/// The sheet everything lies on.
pub(super) const MATTE: Color = Color::srgba(14.0 / 255.0, 17.0 / 255.0, 20.0 / 255.0, 0.84);
const MATTE_LIT: Color = Color::srgba(34.0 / 255.0, 37.0 / 255.0, 40.0 / 255.0, 0.92);
pub(crate) const HAIRLINE: Color = Color::srgba(0.93, 0.90, 0.82, 0.16);
/// `#c9a65b`.
pub(crate) const ACCENT: Color = Color::srgb(201.0 / 255.0, 166.0 / 255.0, 91.0 / 255.0);
pub(crate) const IVORY: Color = Color::srgb(0.97, 0.94, 0.86);
pub(crate) const TEXT: Color = Color::srgb(0.76, 0.75, 0.71);
pub(crate) const FAINT: Color = Color::srgb(0.56, 0.56, 0.54);

/// How a flat button is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// A line of the navigation: letters, and the mark while it is lit.
    Nav,
    /// Letters in a hairline.
    Chip,
    /// The one thing to press on its card: a brass hairline.
    Primary,
    /// Small letters.
    Link,
}

#[derive(Component)]
pub(crate) struct FlatButton {
    pub look: Look,
    /// Lit without the pointer: what it stands for is chosen or open.
    pub lit: bool,
}

/// The letters of a [`FlatButton`].
#[derive(Component)]
pub(super) struct FlatLabel;

/// The mark at the left of a [`Look::Nav`].
#[derive(Component)]
pub(super) struct Mark;

/// A flat button as wide as `width`; one of a set width shrinks its letters to fit.
pub(crate) fn flat_button(
    parent: &mut ChildSpawnerCommands<'_>,
    kind: impl Bundle,
    label: &str,
    look: Look,
    width: Val,
    height: f32,
    size: f32,
    role: impl Bundle,
) {
    let nav = look == Look::Nav;
    let node = Node {
        width,
        height: Val::Px(height),
        flex_shrink: 0.0,
        justify_content: if nav { JustifyContent::FlexStart } else { JustifyContent::Center },
        align_items: AlignItems::Center,
        padding: UiRect::horizontal(Val::Px(match look {
            Look::Nav => 20.0,
            Look::Link => 0.0,
            _ if width == Val::Auto => 16.0,
            _ => 8.0,
        })),
        border: UiRect::all(Val::Px(if matches!(look, Look::Chip | Look::Primary) { 1.0 } else { 0.0 })),
        ..default()
    };
    let flat = (NoChrome, BackgroundColor(Color::NONE), BorderColor::all(Color::NONE), FocusPolicy::Block);
    parent.spawn((Button, FlatButton { look, lit: false }, kind, node, flat)).with_children(|b| {
        if nav {
            b.spawn((
                Mark,
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Percent(20.0),
                    width: Val::Px(2.0),
                    height: Val::Percent(60.0),
                    ..default()
                },
                BackgroundColor(Color::NONE),
                FocusPolicy::Pass,
                Pickable::IGNORE,
            ));
        }
        let mut letters = b.spawn((
            Text::new(label),
            TextFont { font_size: FontSize::Px(size), ..default() },
            TextColor(TEXT),
            TextLayout::linebreak(LineBreak::NoWrap),
            FlatLabel,
            FocusPolicy::Pass,
            Pickable::IGNORE,
            role,
        ));
        if width != Val::Auto {
            letters.insert(LobbyLabelFit { base: size });
        }
    });
}

/// A matte card with a hairline round it.
pub(super) fn flat_card(parent: &mut ChildSpawnerCommands<'_>, marker: impl Bundle, body: impl FnOnce(&mut ChildSpawnerCommands<'_>)) {
    let node = Node {
        width: Val::Percent(100.0),
        padding: UiRect::all(Val::Px(18.0)),
        border: UiRect::all(Val::Px(1.0)),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(10.0),
        flex_shrink: 0.0,
        ..default()
    };
    parent.spawn((node, NoChrome, BackgroundColor(MATTE), BorderColor::all(HAIRLINE), marker)).with_children(body);
}

pub(crate) fn hairline(parent: &mut ChildSpawnerCommands<'_>) {
    parent.spawn((
        Node { width: Val::Percent(100.0), height: Val::Px(1.0), flex_shrink: 0.0, ..default() },
        BackgroundColor(HAIRLINE),
    ));
}

/// Black that fades out to the right: the wallpaper stays readable under the rail's edge.
pub(super) fn left_shade() -> Image {
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    const STEPS: u32 = 128;
    let pixels = (0..STEPS).flat_map(|x| {
        let left = 1.0 - x as f32 / (STEPS - 1) as f32;
        [6, 8, 10, (left * left * 190.0) as u8]
    });
    Image::new(
        Extent3d { width: STEPS, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        pixels.collect(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

pub(super) fn paint_flat_buttons(
    mut buttons: Query<(&FlatButton, &Interaction, &Children, &mut BackgroundColor, &mut BorderColor), Without<Mark>>,
    mut labels: Query<&mut TextColor, With<FlatLabel>>,
    mut marks: Query<&mut BackgroundColor, With<Mark>>,
) {
    for (button, interaction, parts, mut fill, mut edge) in &mut buttons {
        let over = *interaction != Interaction::None;
        let lit = over || button.lit;
        let (body, line) = match button.look {
            Look::Nav | Look::Link => (Color::NONE, Color::NONE),
            Look::Chip => (if over { MATTE_LIT } else { MATTE }, if lit { ACCENT } else { HAIRLINE }),
            Look::Primary => (if over { MATTE_LIT } else { MATTE }, ACCENT),
        };
        fill.set_if_neq(BackgroundColor(body));
        edge.set_if_neq(BorderColor::all(line));
        let letters = match button.look {
            _ if *interaction == Interaction::Pressed => ACCENT,
            _ if lit => IVORY,
            Look::Primary => IVORY,
            Look::Link => FAINT,
            _ => TEXT,
        };
        for part in parts {
            if let Ok(mut color) = labels.get_mut(*part) {
                crate::lobby::widgets::set_color(&mut color, letters);
            }
            if let Ok(mut mark) = marks.get_mut(*part) {
                mark.set_if_neq(BackgroundColor(if lit { ACCENT } else { Color::NONE }));
            }
        }
    }
}
