//! The British mortar pit's card sells its second mortar (BUG-396).
use crate::ui_button::{Button, Interaction};
use super::bunker_card_tests::{badge, hud_tiles, step_secs, world};
use super::*;
use poz2_sim::indirect::mortar_pit::SECOND_TUBE_COST_MP;
use poz2_sim::{FieldDefense, SimWorld};
use std::collections::BTreeSet;

const TILE: GuiAction = GuiAction::UpgradeMortarPit;

fn emplacement(w: &mut SimWorld, kind: FieldDefenseKind, x: f32) -> u32 {
    let id = 9_000 + w.field_defenses.len() as u32;
    w.field_defenses.push(FieldDefense {
        id,
        owner: 0,
        team: w.players[0].team,
        faction: w.players[0].faction,
        kind,
        x,
        z: 0.0,
        yaw: 0.0,
        hp: kind.max_hp(),
        max_hp: kind.max_hp(),
        build_progress: 1.0,
        build_time_secs: 30.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    id
}

fn select(id: u32) -> PlayerControlState {
    PlayerControlState { selected_defense: Some(id), ..Default::default() }
}

/// The tile stands on the pit's card under its own key at 100 manpower; a click buys the
/// mortar, the tile counts up until only the checkmark is left, and it sells no second one.
#[test]
fn the_mortar_pit_card_sells_the_second_mortar() {
    let mut w = world(Faction::British);
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, 0.0);
    let ctrl = || select(pit);
    let tiles = hud_tiles(&w, ctrl());
    assert_eq!(badge(&tiles, TILE), Some("100"), "{tiles:?}");
    assert!(tiles.iter().find(|t| t.0 == TILE).unwrap().2.is_some(), "a key: {tiles:?}");
    let keys: Vec<usize> = tiles.iter().filter_map(|t| t.2).collect();
    assert_eq!(keys.iter().collect::<BTreeSet<_>>().len(), keys.len(), "two tiles on a key: {tiles:?}");

    let (title, body) = build_better_info_tooltip(&w, 0, &ctrl(), TILE).unwrap();
    assert_eq!(title, "3-Inch Mortar");
    for part in ["100 Manpower", "20s", "Adds an additional 3-Inch mortar", "Click to add"] {
        assert!(body.contains(part), "{part}: {body}");
    }
    assert!(tile_can_finish(TILE) && tile_has_progress(TILE));
    assert!(ICON_SYMBOLS.contains(&SECOND_MORTAR_ICON), "the icon is preloaded");

    w.players[0].resources.manpower = SECOND_TUBE_COST_MP - 1.0;
    assert_eq!(gui_action_affordability(&w, 0, &ctrl(), TILE), ActionAffordability::Unaffordable);
    assert!(crate::input::second_mortar_command(&w, 0, Some(pit)).is_none(), "cannot pay");
    w.players[0].resources.manpower = 1000.0;
    assert_eq!(gui_action_affordability(&w, 0, &ctrl(), TILE), ActionAffordability::Ready);
    let cmd = crate::input::second_mortar_command(&w, 0, Some(pit)).expect("affordable");
    w.apply_commands(0, &[cmd]);
    assert_eq!(w.players[0].resources.manpower, 1000.0 - SECOND_TUBE_COST_MP);
    assert!(crate::input::second_mortar_command(&w, 0, Some(pit)).is_none(), "once per pit");

    step_secs(&mut w, 10.0);
    assert_eq!(badge(&hud_tiles(&w, ctrl()), TILE), Some("50%"));
    assert!(m66b_tile_progress(&w, 0, &ctrl(), TILE).is_some());
    let (_, body) = build_better_info_tooltip(&w, 0, &ctrl(), TILE).unwrap();
    assert!(body.contains("Moving in: 10 s"), "{body}");
    step_secs(&mut w, 10.5);
    assert_eq!(badge(&hud_tiles(&w, ctrl()), TILE), Some(""));
    assert!(tile_done(&w, 0, &ctrl(), TILE) && m66b_tile_progress(&w, 0, &ctrl(), TILE).is_none());
    assert_eq!(w.mortar_pit_tubes(pit), 2);
}

/// Pressing the tile on the live card sends the purchase.
#[test]
fn a_click_on_the_second_mortar_tile_buys_it() {
    let mut w = world(Faction::British);
    let pit = emplacement(&mut w, FieldDefenseKind::MortarPit, 0.0);
    let mut app = super::bunker_card_tests::hud_app(&w, select(pit));
    app.add_message::<GameSfx>();
    app.init_resource::<Time>();
    app.init_resource::<ButtonInput<MouseButton>>();
    app.add_systems(Update, handle_command_gui_clicks);
    let world = app.world_mut();
    let mut tiles = world.query_filtered::<(Entity, &GuiAction), With<Button>>();
    let tile = tiles.iter(world).find(|(_, a)| **a == TILE).expect("a clickable tile").0;
    app.world_mut().entity_mut(tile).insert(Interaction::Pressed);
    app.update();
    let sim = &mut app.world_mut().resource_mut::<SimResource>();
    let st = sim.world.mortar_pit_second_tube(pit).unwrap();
    assert!(st.ordered, "{st:?}");
}

/// No other emplacement, unfinished pit or enemy sees the tile; their Brace row keeps its
/// four slots.
#[test]
fn only_a_finished_british_mortar_pit_sells_a_second_mortar() {
    let mut w = world(Faction::British);
    let bofors = emplacement(&mut w, FieldDefenseKind::Bofors, 0.0);
    let gun = emplacement(&mut w, FieldDefenseKind::SeventeenPounder, 40.0);
    let site = emplacement(&mut w, FieldDefenseKind::MortarPit, 80.0);
    w.field_defenses.last_mut().unwrap().build_progress = 0.5;
    for id in [bofors, gun, site] {
        assert_eq!(badge(&hud_tiles(&w, select(id)), TILE), None);
        assert!(build_better_info_tooltip(&w, 0, &select(id), TILE).is_none());
        assert_eq!(gui_action_affordability(&w, 0, &select(id), TILE), ActionAffordability::LockedOrCooldown);
    }
    w.field_defenses.last_mut().unwrap().build_progress = 1.0;
    assert!(crate::input::second_mortar_view(&w, 0, Some(site)).is_some());
    assert!(crate::input::second_mortar_view(&w, 1, Some(site)).is_none(), "the enemy's pit");
}
