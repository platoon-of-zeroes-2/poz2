//! The sound switch: Ctrl+M mutes and unmutes everything, and a small badge in the corner
//! says so for as long as the game is muted.
//!
//! M alone used to be the switch. A player who brushed it lost all sound with nothing on
//! screen to say why, in that match and in every one after it.

use bevy::prelude::*;

use crate::audio::{AudioDirector, update_game_audio};
use crate::lobby::MODS_HEADER_GOLD;

/// What the badge says: the state, and the way out of it.
const LABEL: &str = "SOUND MUTED  [Ctrl+M]";
/// Over the menus and the match alike, under the dialogs that ask something.
const BADGE_Z: i32 = 222;

pub struct MuteBadgePlugin;

impl Plugin for MuteBadgePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_mute_badge).add_systems(Update, show_mute_badge.after(update_game_audio));
    }
}

/// Ctrl+M and no other modifier: Ctrl+Shift+M reads the mods again.
pub(crate) fn mute_chord(keys: &ButtonInput<KeyCode>) -> bool {
    use KeyCode::*;
    keys.just_pressed(KeyM)
        && keys.any_pressed([ControlLeft, ControlRight])
        && !keys.any_pressed([ShiftLeft, ShiftRight, AltLeft, AltRight, SuperLeft, SuperRight])
}

#[derive(Component)]
struct MuteBadge;

/// Top right, level with the chips at the top left and above the caster's columns.
fn spawn_mute_badge(mut commands: Commands) {
    commands
        .spawn((
            MuteBadge,
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(8.0),
                top: Val::Px(22.0),
                height: Val::Px(22.0),
                padding: UiRect::horizontal(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.0)),
                align_items: AlignItems::Center,
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.05, 0.07, 0.10, 0.80)),
            BorderColor::all(MODS_HEADER_GOLD.with_alpha(0.45)),
            GlobalZIndex(BADGE_Z),
            Pickable::IGNORE,
        ))
        .with_children(|badge| {
            badge.spawn((
                Text::new(LABEL),
                TextFont { font_size: FontSize::Px(13.0), ..default() },
                crate::ui_theme::Face::Strong,
                TextColor(MODS_HEADER_GOLD.with_alpha(0.90)),
                Pickable::IGNORE,
            ));
        });
}

fn show_mute_badge(director: Res<AudioDirector>, mut badges: Query<&mut Node, With<MuteBadge>>) {
    let display = if director.muted { Display::Flex } else { Display::None };
    for mut node in &mut badges {
        if node.display != display {
            node.display = display;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;

    fn pressed(held: &[KeyCode]) -> bool {
        let mut keys = ButtonInput::default();
        for &key in held {
            keys.press(key);
        }
        mute_chord(&keys)
    }

    #[test]
    fn only_ctrl_m_is_the_sound_switch() {
        assert!(pressed(&[ControlLeft, KeyM]) && pressed(&[ControlRight, KeyM]));
        for held in [&[KeyM][..], &[ControlLeft], &[ShiftLeft, KeyM], &[ControlLeft, ShiftLeft, KeyM], &[ControlLeft, AltLeft, KeyM]] {
            assert!(!pressed(held), "{held:?}");
        }
    }

    #[test]
    fn the_badge_shows_exactly_while_the_game_is_muted() {
        let mut app = App::new();
        app.insert_resource(AudioDirector::default())
            .add_systems(Startup, spawn_mute_badge)
            .add_systems(Update, show_mute_badge);
        let shown = |app: &mut App| {
            app.update();
            let world = app.world_mut();
            let node = world.query_filtered::<&Node, With<MuteBadge>>().single(world).unwrap();
            node.display == Display::Flex
        };
        assert!(!shown(&mut app));
        app.world_mut().resource_mut::<AudioDirector>().muted = true;
        assert!(shown(&mut app));
        let world = app.world_mut();
        assert!(world.query::<&Text>().single(world).unwrap().0.contains("Ctrl+M"), "it names the way back");
        app.world_mut().resource_mut::<AudioDirector>().muted = false;
        assert!(!shown(&mut app));
    }
}
