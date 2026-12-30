//! The click of every button in the menus and windows.
//!
//! One system hears them all, so a new button needs no sound of its own. The windows (lobby,
//! War Room, ladder, options, player cards and so on) lie at [`WINDOW_Z`] and above. The buttons
//! of the match HUD are below: an order is answered by the unit that got it. What is a window all
//! the same, though it lies under the menus, says so with [`ClicksLikeAWindow`]. A button that also asks for the click is heard once
//! ([`crate::audio::GameSfx::UiClick`] is played at most every few hundredths of a second).

use bevy::prelude::*;

use crate::audio::GameSfx;
use crate::ui_button::{Button, Interaction};
use crate::player_cards::PlayerNameLink;

/// The lowest [`GlobalZIndex`] of a menu or window.
const WINDOW_Z: i32 = 200;

/// The root of a window or bar below [`WINDOW_Z`] whose buttons click.
#[derive(Component)]
pub(crate) struct ClicksLikeAWindow;

/// Something to press: a button, or a name that opens a player's card.
type Pressable = Or<(With<Button>, With<PlayerNameLink>)>;

pub(crate) fn click_buttons(
    pressed: Query<(Entity, &Interaction), (Changed<Interaction>, Pressable)>,
    parents: Query<&ChildOf>,
    layers: Query<&GlobalZIndex>,
    marked: Query<(), With<ClicksLikeAWindow>>,
    mut sfx: MessageWriter<GameSfx>,
) {
    let on_a_window = |button: Entity| {
        let way_up = || std::iter::once(button).chain(parents.iter_ancestors(button));
        let layer = way_up().find_map(|e| layers.get(e).ok());
        layer.is_some_and(|z| z.0 >= WINDOW_Z) || way_up().any(|e| marked.contains(e))
    };
    if pressed.iter().any(|(button, i)| *i == Interaction::Pressed && on_a_window(button)) {
        sfx.write(GameSfx::UiClick);
    }
}

#[cfg(test)]
mod tests {
    use crate::ui_button::{Button, Interaction};
    use super::*;

    fn clicks(app: &mut App) -> usize {
        app.update();
        app.world_mut().resource_mut::<Messages<GameSfx>>().drain().filter(|e| matches!(e, GameSfx::UiClick)).count()
    }

    #[test]
    fn every_button_of_a_window_clicks_once_a_press() {
        let mut app = App::new();
        app.add_message::<GameSfx>().add_systems(Update, click_buttons);
        let mut under = |z: Option<i32>, what: &mut dyn FnMut(&mut ChildSpawnerCommands) -> Entity| {
            let mut found = Entity::PLACEHOLDER;
            let mut root = app.world_mut().spawn(Node::default());
            if let Some(z) = z {
                root.insert(GlobalZIndex(z));
            }
            let row = root.id();
            app.world_mut().commands().entity(row).with_children(|root| {
                root.spawn(Node::default()).with_children(|row| found = what(row));
            });
            app.world_mut().flush();
            found
        };
        let window = under(Some(236), &mut |row| row.spawn(Button).id());
        let name = under(Some(203), &mut |row| row.spawn((PlayerNameLink("Ann".into()), Interaction::None)).id());
        let hud = under(Some(5), &mut |row| row.spawn(Button).id());
        let bare = under(None, &mut |row| row.spawn(Button).id());
        let panel = under(Some(236), &mut |row| row.spawn(Interaction::None).id());
        let replay = under(Some(46), &mut |row| row.spawn(ClicksLikeAWindow).with_child(Button).id());
        let replay = app.world().get::<Children>(replay).unwrap()[0];
        clicks(&mut app);
        for (what, entity, want) in [("replay", replay, 1), ("window", window, 1), ("name", name, 1), ("hud", hud, 0), ("bare", bare, 0), ("panel", panel, 0)] {
            for (state, want) in [(Interaction::Hovered, 0), (Interaction::Pressed, want), (Interaction::None, 0)] {
                app.world_mut().entity_mut(entity).insert(state);
                assert_eq!(clicks(&mut app), want, "{what} {state:?}");
                assert_eq!(clicks(&mut app), 0, "{what} {state:?}, held");
            }
        }
        // Two at once are one sound.
        app.world_mut().entity_mut(window).insert(Interaction::Pressed);
        app.world_mut().entity_mut(name).insert(Interaction::Pressed);
        assert_eq!(clicks(&mut app), 1);
    }

    /// The windows really are where [`WINDOW_Z`] says.
    #[test]
    fn the_windows_are_above_the_hud() {
        assert!(crate::player_cards::CARD_Z >= WINDOW_Z);
        let mut app = crate::ui_chrome_tests::lobby_app(1920.0, 1080.0);
        app.add_message::<GameSfx>().add_systems(PostUpdate, click_buttons);
        let start = crate::ui_chrome_tests::with::<crate::lobby::LobbyButton>(&mut app)[0];
        app.world_mut().resource_mut::<Messages<GameSfx>>().clear();
        app.world_mut().entity_mut(start).insert(Interaction::Pressed);
        app.world_mut().run_schedule(PostUpdate);
        assert_eq!(app.world().resource::<Messages<GameSfx>>().len(), 1);
    }
}
