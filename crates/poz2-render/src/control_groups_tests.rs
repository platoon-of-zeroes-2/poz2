use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use poz2_sim::Faction;

use super::*;
use crate::gui::bunker_card_tests::{bunker, stand};
use crate::keybinds::{KeyAction, KeyChord, KeybindConfig};
use crate::ui_chrome_tests::ui_app;

fn game(select: &[SquadId], world: SimWorld) -> App {
    let mut app = ui_app(1920.0, 1080.0);
    app.insert_resource(crate::qol_tests::sim_resource(world))
        .insert_resource(crate::qol_tests::select(select))
        .init_resource::<KeybindConfig>()
        .add_message::<crate::audio::GameSfx>()
        .add_systems(Update, crate::input::handle_player_rts_input);
    app
}

/// A tap of the last key while the others are held.
fn tap(app: &mut App, codes: &[KeyCode]) {
    let window = app.world_mut().query_filtered::<Entity, With<bevy::window::PrimaryWindow>>().single(app.world()).unwrap();
    for state in [ButtonState::Pressed, ButtonState::Released] {
        for key_code in codes {
            app.world_mut().write_message(KeyboardInput { text: None, key_code: *key_code, logical_key: Key::Dead(None), state, repeat: false, window });
        }
        app.update();
    }
}

fn ctrl(app: &mut App) -> Mut<'_, PlayerControlState> {
    app.world_mut().resource_mut::<PlayerControlState>()
}

fn sorted(squads: Option<&std::collections::HashSet<SquadId>>) -> Vec<SquadId> {
    crate::input::sorted_selection(squads.unwrap_or(&Default::default()))
}

fn army() -> (SimWorld, [SquadId; 3], BuildingId, u32) {
    let mut w = crate::gui::bunker_card_tests::world(Faction::Wehrmacht);
    let squads = [(); 3].map(|()| w.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).unwrap());
    let barracks = stand(&mut w, BuildingKind::Barracks);
    let pillbox = bunker(&mut w);
    w.step();
    (w, squads, barracks, pillbox)
}

/// #143: a building and an emplacement are bound, looked up and let go of like squads.
#[test]
fn a_structure_has_a_group_like_a_squad() {
    let (w, [a, ..], barracks, pillbox) = army();
    let mut app = game(&[a], w);
    app.update();
    tap(&mut app, &[KeyCode::ControlLeft, KeyCode::Digit1]);
    select_building(&mut ctrl(&mut app), barracks);
    tap(&mut app, &[KeyCode::ControlLeft, KeyCode::Digit2]);
    (ctrl(&mut app).selected_building, ctrl(&mut app).selected_defense) = (None, Some(pillbox));
    tap(&mut app, &[KeyCode::ControlLeft, KeyCode::Digit3]);
    assert_eq!(ctrl(&mut app).structure_groups.len(), 2);

    let now = |app: &mut App| {
        let ctrl = ctrl(app);
        (sorted(Some(&ctrl.selected)), ctrl.selected_building, ctrl.selected_defense)
    };
    for _ in 0..2 {
        tap(&mut app, &[KeyCode::Digit1]);
        assert_eq!(now(&mut app), (vec![a], None, None), "nothing of the bunker stays selected");
        tap(&mut app, &[KeyCode::Digit2]);
        assert_eq!(now(&mut app), (vec![], Some(barracks), None));
        tap(&mut app, &[KeyCode::Digit3]);
        assert_eq!(now(&mut app), (vec![], None, Some(pillbox)));
    }
    // A number is one or the other.
    tap(&mut app, &[KeyCode::ControlLeft, KeyCode::Digit1]);
    assert!(!ctrl(&mut app).control_groups.contains_key(&1));
    ctrl(&mut app).selected_defense = None;
    ctrl(&mut app).selected.insert(a);
    tap(&mut app, &[KeyCode::ControlLeft, KeyCode::Digit2]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&2)), [a]);
    assert!(!ctrl(&mut app).structure_groups.contains_key(&2));

    // The destroyed and the dead leave their groups.
    tap(&mut app, &[KeyCode::ControlLeft, KeyCode::Digit4]);
    let mut sim = app.world_mut().resource_mut::<SimResource>();
    sim.world.squads.remove(&a);
    sim.world.field_defenses.iter_mut().filter(|d| d.id == pillbox).for_each(|d| d.destroyed = true);
    app.update();
    assert!(ctrl(&mut app).structure_groups.is_empty());
    assert!(ctrl(&mut app).control_groups.values().all(|squads| squads.is_empty()));
    tap(&mut app, &[KeyCode::Digit4]);
    assert_eq!(now(&mut app), (vec![], None, None));
}

/// Only what is the player's own.
#[test]
fn a_strangers_building_is_no_group() {
    let (mut w, _, barracks, _) = army();
    w.buildings.iter_mut().filter(|b| b.id == barracks).for_each(|b| b.owner = 1);
    let mut ctrl = PlayerControlState { selected_building: Some(barracks), ..Default::default() };
    assign(&w, 0, &mut ctrl, 1);
    assert!(ctrl.structure_groups.is_empty());
}

/// Shift adds to a group, unless the player gave that chord to something else.
#[test]
fn shift_adds_the_selection_to_a_group() {
    let (w, [a, b, c], ..) = army();
    let mut app = game(&[a], w);
    app.update();
    tap(&mut app, &[KeyCode::ControlLeft, KeyCode::Digit5]);
    ctrl(&mut app).selected = [b].into();
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Digit5]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&5)), [a, b]);
    assert_eq!(sorted(Some(&ctrl(&mut app).selected.clone())), [b], "the selection is what it was");
    // Into an empty one as well.
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Digit6]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&6)), [b]);

    let chord = KeyChord { key: "Digit5".into(), ctrl: false, shift: true, alt: false };
    app.world_mut().resource_mut::<KeybindConfig>().rebind(KeyAction::ToggleTacticalMap, chord);
    ctrl(&mut app).selected = [c].into();
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Digit5]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&5)), [a, b]);
}

/// The next match counts its squads and buildings from one again: a group of the last one is not a
/// group of whoever has its numbers there.
#[test]
fn a_new_match_begins_without_groups() {
    let (w, [a, ..], barracks, _) = army();
    let mut ctrl = PlayerControlState { selected: [a].into(), show_tactical_map: true, ..Default::default() };
    assign(&w, 0, &mut ctrl, 1);
    select_building(&mut ctrl, barracks);
    assign(&w, 0, &mut ctrl, 2);
    leave_match(&mut ctrl);
    assert!(ctrl.selected_building.is_none() && !ctrl.show_tactical_map);
    prune(&w, 0, &mut ctrl);
    assert!(ctrl.control_groups.is_empty() && ctrl.structure_groups.is_empty());
    assert!(recall(&w, 0, &mut ctrl, 1).is_none() && recall(&w, 0, &mut ctrl, 2).is_none());
}

/// The HUD is built anew in the very frame a card came to it: its badge is dropped with it.
#[test]
fn a_card_that_is_gone_before_its_badge_is_hung_is_no_crash() {
    let mut world = World::new();
    let card = world.spawn(Node::default()).id();
    let mut commands = world.commands();
    commands.entity(card).despawn();
    hang(&mut commands, card, GroupBadge::Squad(1), (0.0, 0.0), 12.0);
    world.flush();
    assert_eq!(world.query::<&GroupBadge>().iter(&world).count(), 0);
}

/// The first number is the one furthest left on the keyboard: `0` comes last.
#[test]
fn numbers_stand_as_on_the_keyboard() {
    let mut ctrl = PlayerControlState::default();
    for number in [0, 9, 2] {
        ctrl.control_groups.insert(number, [1].into());
    }
    assert_eq!(squad_numbers(&ctrl, 1), [2, 9, 0]);
    assert!(squad_numbers(&ctrl, 7).is_empty());
    assert!(roster_place(&ctrl, 1) < roster_place(&ctrl, 0));
}
