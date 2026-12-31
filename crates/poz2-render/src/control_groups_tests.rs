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
    assert!(recall(&w, 0, &mut ctrl, 1, false).is_none() && recall(&w, 0, &mut ctrl, 2, false).is_none());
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

/// Issue #172: Shift adds a building as well, and nothing the group had is lost or in it twice.
#[test]
fn shift_adds_structures_beside_the_squads_without_doubles() {
    let (w, [a, b, _], barracks, pillbox) = army();
    let mut app = game(&[a, b], w);
    app.update();
    for _ in 0..2 {
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Digit1]);
    }
    select_building(&mut ctrl(&mut app), barracks);
    for _ in 0..2 {
        tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Digit1]);
    }
    assert_eq!(ctrl(&mut app).selected_building, Some(barracks), "the selection is what it was");
    (ctrl(&mut app).selected_building, ctrl(&mut app).selected_defense) = (None, Some(pillbox));
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Digit1]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&1)), [a, b]);
    let structures = [GroupedStructure::Building(barracks), GroupedStructure::Defense(pillbox)];
    assert_eq!(ctrl(&mut app).structure_groups[&1], structures);
    // With nothing selected there is nothing to add, and nothing goes.
    ctrl(&mut app).selected_defense = None;
    tap(&mut app, &[KeyCode::ShiftLeft, KeyCode::Digit1]);
    assert_eq!(ctrl(&mut app).structure_groups[&1], structures);

    // One dead of each kind leaves; the living stay.
    let mut sim = app.world_mut().resource_mut::<SimResource>();
    sim.world.squads.remove(&a);
    sim.world.buildings.retain(|one| one.id != barracks);
    app.update();
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&1)), [b]);
    assert_eq!(ctrl(&mut app).structure_groups[&1], structures[1..]);
}

/// The number of a group with squads and structures goes from one part to the next.
#[test]
fn a_mixed_group_is_gone_through_press_by_press() {
    let (w, [a, b, _], barracks, pillbox) = army();
    let mut app = game(&[a, b], w);
    app.update();
    let structures = vec![GroupedStructure::Building(barracks), GroupedStructure::Defense(pillbox)];
    ctrl(&mut app).control_groups.insert(1, [a, b].into());
    ctrl(&mut app).structure_groups.insert(1, structures);
    ctrl(&mut app).selected.clear();
    // Told apart by their time, these are no double taps.
    let press = |app: &mut App| {
        app.world_mut().resource_mut::<KeybindConfig>().forget_taps();
        tap(app, &[KeyCode::Digit1]);
        let ctrl = ctrl(app);
        (sorted(Some(&ctrl.selected)), ctrl.selected_building, ctrl.selected_defense)
    };
    for _ in 0..2 {
        assert_eq!(press(&mut app), (vec![a, b], None, None));
        assert_eq!(press(&mut app), (vec![], Some(barracks), None));
        assert_eq!(press(&mut app), (vec![], None, Some(pillbox)));
    }
}

/// Alt moves the selection to a group: no other group keeps any of it, and what the group had
/// before is no part of it.
#[test]
fn alt_moves_the_selection_out_of_every_other_group() {
    let (w, [a, b, c], barracks, _) = army();
    let mut app = game(&[b], w);
    app.update();
    ctrl(&mut app).control_groups.extend([(1, [a, b].into()), (2, [b].into()), (3, [c].into())]);
    ctrl(&mut app).structure_groups.insert(1, vec![GroupedStructure::Building(barracks)]);
    tap(&mut app, &[KeyCode::AltLeft, KeyCode::Digit3]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&1)), [a]);
    assert!(!ctrl(&mut app).control_groups.contains_key(&2), "an empty group is none");
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&3)), [b]);
    assert_eq!(sorted(Some(&ctrl(&mut app).selected.clone())), [b]);
    // Moving it to where it is changes nothing.
    tap(&mut app, &[KeyCode::AltLeft, KeyCode::Digit3]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&3)), [b]);

    select_building(&mut ctrl(&mut app), barracks);
    tap(&mut app, &[KeyCode::AltLeft, KeyCode::Digit0]);
    assert_eq!(ctrl(&mut app).structure_groups.clone(), [(0, vec![GroupedStructure::Building(barracks)])].into());
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&1)), [a], "the squads beside it stay");

    // Retail's Alt: a group is let go of.
    ctrl(&mut app).selected_building = None;
    for digit in [KeyCode::Digit0, KeyCode::Digit1] {
        tap(&mut app, &[KeyCode::AltLeft, digit]);
    }
    assert!(ctrl(&mut app).structure_groups.is_empty());
    assert_eq!(ctrl(&mut app).control_groups.keys().copied().collect::<Vec<_>>(), [3]);
}

/// The second tap stays on what the first one selected and glides there; one tap leaves the
/// camera alone.
#[test]
fn a_double_tap_glides_to_the_group() {
    let (mut w, [a, b, _], barracks, _) = army();
    for (id, x) in [(a, -30.0), (b, -10.0)] {
        let squad = w.squads.get_mut(&id).unwrap();
        (squad.x, squad.z) = (x, 12.0);
    }
    let mut app = game(&[], w);
    app.update();
    ctrl(&mut app).control_groups.insert(4, [a, b].into());
    ctrl(&mut app).structure_groups.insert(4, vec![GroupedStructure::Building(barracks)]);
    tap(&mut app, &[KeyCode::Digit4]);
    assert_eq!(ctrl(&mut app).camera_glide, None);
    tap(&mut app, &[KeyCode::Digit4]);
    assert_eq!(sorted(Some(&ctrl(&mut app).selected.clone())), [a, b]);
    let glide = ctrl(&mut app).camera_glide.expect("a glide to the middle of the squads");
    assert!((glide.x + 20.0).abs() < 1.0 && (glide.z - 12.0).abs() < 1.0, "{glide:?}");
}

/// Tab goes round the buildings that train units, in the order of their tabs, and back with Shift.
#[test]
fn tab_steps_through_the_production_buildings() {
    let (mut w, [a, ..], barracks, _) = army();
    let hq = w.buildings.iter().find(|b| b.owner == 0 && b.kind == BuildingKind::Hq).unwrap().id;
    let third = stand(&mut w, BuildingKind::SupportDepot);
    let site = stand(&mut w, BuildingKind::TankDepot);
    w.buildings.iter_mut().filter(|b| b.id == site).for_each(|b| b.build_progress = 0.4);
    let foreign = w.buildings.iter().filter(|b| b.owner == 1).count();
    assert!(foreign > 0, "the enemy has buildings, and they are not in the ring");
    let mut app = game(&[], w);
    app.update();
    let now = |app: &mut App| ctrl(app).selected_building;
    let tab = |app: &mut App, held: &[KeyCode]| tap(app, &[held, &[KeyCode::Tab]].concat());
    tab(&mut app, &[]);
    assert_eq!(now(&mut app), None, "nothing selected, nothing to step from");
    select_building(&mut ctrl(&mut app), hq);
    for want in [barracks, third, hq, barracks] {
        tab(&mut app, &[]);
        assert_eq!(now(&mut app), Some(want));
    }
    for (held, want) in [(KeyCode::ShiftLeft, hq), (KeyCode::ControlLeft, third), (KeyCode::ShiftRight, barracks)] {
        tab(&mut app, &[held]);
        assert_eq!(now(&mut app), Some(want), "{held:?}");
    }
    // Squads have their own round.
    ctrl(&mut app).selected.insert(a);
    tab(&mut app, &[]);
    assert_eq!(sorted(Some(&ctrl(&mut app).selected.clone())), [a]);
}

/// Space, or the key the player gives it, takes the camera to what happened last.
#[test]
fn the_event_key_jumps_to_the_last_event() {
    let (mut w, ..) = army();
    let event = |id, team, x| poz2_sim::SimEvent {
        id,
        tick: 1,
        team,
        kind: poz2_sim::SimEventKind::PointCaptured,
        label: String::new(),
        x,
        z: 9.0,
    };
    w.events = vec![event(1, 0, -40.0), event(2, 0, 25.0), event(3, 1, 70.0)];
    let mut app = game(&[], w);
    app.world_mut().spawn((Camera3d::default(), crate::camera::RtsCamera {
        focus: Vec3::ZERO,
        distance: 40.0,
        yaw: 0.0,
        pitch: 0.9,
        bounds_half_x: 128.0,
        bounds_half_z: 128.0,
        base_elevation: 0.0,
    }));
    app.update();
    let focus = |app: &mut App| {
        let world = app.world_mut();
        world.query::<&crate::camera::RtsCamera>().single(world).unwrap().focus
    };
    tap(&mut app, &[KeyCode::Space]);
    let at = focus(&mut app);
    assert!((at.x - 25.0).abs() < 0.5 && (at.z - 9.0).abs() < 0.5, "the player's own last event: {at}");

    let i = KeyChord { key: "KeyI".into(), ctrl: false, shift: false, alt: false };
    app.world_mut().resource_mut::<KeybindConfig>().rebind(KeyAction::JumpToEvent, i);
    let mut sim = app.world_mut().resource_mut::<SimResource>();
    sim.world.events.push(event(4, 0, -15.0));
    tap(&mut app, &[KeyCode::Space]);
    assert_eq!(focus(&mut app), at);
    tap(&mut app, &[KeyCode::KeyI]);
    assert!((focus(&mut app).x + 15.0).abs() < 0.5);
}

/// Delete takes the unit queued last out of the queue, and does nothing to a building without one.
#[test]
fn delete_cancels_what_was_queued_last() {
    let (mut w, _, _, _) = army();
    let hq = w.buildings.iter().find(|b| b.owner == 0 && b.kind == BuildingKind::Hq).unwrap().id;
    let train = poz2_sim::SimCommand::Produce { role: poz2_sim::SquadRole::Pioneer };
    w.apply_commands(0, &[train.clone(), train]);
    let queue = |w: &SimWorld| w.buildings.iter().find(|b| b.id == hq).unwrap().production_queue.len();
    assert_eq!(queue(&w), 2);
    let mut app = game(&[], w);
    select_building(&mut ctrl(&mut app), hq);
    for left in [1, 0, 0] {
        tap(&mut app, &[KeyCode::Delete]);
        let world = &app.world().resource::<SimResource>().world;
        assert_eq!(queue(world), left);
        assert_eq!(ctrl(&mut app).selected_building, Some(hq), "the building stays, and stays selected");
    }
}

/// The stance key gives the selected squads the next stance, as the chip on the card does.
#[test]
fn the_stance_key_steps_the_attack_stance() {
    let (w, [a, b, c], ..) = army();
    let stance = |app: &App, id| app.world().resource::<SimResource>().world.effective_attack_stance(id);
    let mut app = game(&[a, b], w);
    app.update();
    let first = stance(&app, a);
    tap(&mut app, &[KeyCode::KeyK]);
    let next = crate::attack_stance::next_attack_stance(first);
    assert_ne!(first, next);
    assert_eq!([a, b, c].map(|id| stance(&app, id)), [next, next, first]);
}

/// With Distinct Tactical Pings on, `Alt+1` to `Alt+4` choose the kind of ping and leave the
/// groups alone; the numbers after them still move squads.
#[test]
fn alt_and_a_number_that_picks_a_ping_moves_nobody() {
    let (w, [a, b, _], ..) = army();
    let mut app = game(&[], w);
    app.insert_resource(crate::GameOptions { distinct_tactical_pings: true, ..Default::default() });
    app.update();
    ctrl(&mut app).control_groups.insert(1, [a].into());
    tap(&mut app, &[KeyCode::AltLeft, KeyCode::Digit1]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&1)), [a], "nothing selected, and still not emptied");
    ctrl(&mut app).selected = [b].into();
    tap(&mut app, &[KeyCode::AltLeft, KeyCode::Digit1]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&1)), [a]);
    tap(&mut app, &[KeyCode::AltLeft, KeyCode::Digit5]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&5)), [b]);
    app.world_mut().resource_mut::<crate::GameOptions>().distinct_tactical_pings = false;
    tap(&mut app, &[KeyCode::AltLeft, KeyCode::Digit1]);
    assert_eq!(sorted(ctrl(&mut app).control_groups.get(&1)), [b]);
}
