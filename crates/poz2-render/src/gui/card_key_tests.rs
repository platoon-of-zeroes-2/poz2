//! The key printed on a command tile is the key that presses it: the squad upgrades beside
//! the card (the Grenadiers' LMG 42) and the sandbags on every army's `[B]` card.
use super::bunker_card_tests::{commander, stand, world};
use super::*;
use bevy::ecs::system::RunSystemOnce;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};

/// The laid-out HUD of player 0 with `ids` selected, taking key presses.
fn card_app(w: poz2_sim::SimWorld, ids: &[SquadId], submenu: BuildSubmenu) -> App {
    let faction = w.players[0].faction;
    let mut ctrl = PlayerControlState { build_submenu: submenu, ..Default::default() };
    ctrl.selected.extend(ids.iter().copied());
    let mut app = crate::ui_chrome_tests::ui_app(1920.0, 1080.0);
    app.insert_resource(crate::qol_tests::sim_resource(w))
        .insert_resource(ctrl)
        .insert_resource(crate::keybinds::KeybindConfig::default())
        .init_resource::<CommanderModalState>()
        .add_event::<GameSfx>()
        .add_systems(
            Update,
            (handle_command_gui_clicks, sync_command_card_context, sync_fixed_command_card, sync_build_menu_pages)
                .chain(),
        );
    crate::ui_chrome_tests::spawn_screen(&mut app, |cmds, icons| {
        spawn_coh2_bottom_and_commander_hud(cmds, icons, faction);
    });
    app
}

fn tap(app: &mut App, key: KeyCode) {
    for state in [ButtonState::Pressed, ButtonState::Released] {
        let window = app
            .world_mut()
            .query_filtered::<Entity, With<bevy::window::PrimaryWindow>>()
            .single(app.world());
        app.world_mut().send_event(KeyboardInput {
            key_code: key,
            logical_key: Key::Dead(None),
            state,
            repeat: false,
            window,
        });
        app.update();
    }
}

/// `(action, printed key)` of every tile on screen that prints one.
fn printed(app: &mut App) -> Vec<(GuiAction, String)> {
    let world = app.world_mut();
    let mut q = world.query::<(&TileHotkeyText, &TileRetailLetter, &Text, &Parent)>();
    q.iter(world)
        .filter(|(_, letter, text, tile)| {
            letter.0.is_some()
                && !text.0.is_empty()
                && world.get::<ComputedNode>(tile.get()).is_some_and(|n| !n.is_empty())
        })
        .map(|(tag, _, text, _)| (tag.0, text.0.clone()))
        .collect()
}

fn key_code(label: &str) -> KeyCode {
    match label {
        "Q" => KeyCode::KeyQ,
        "W" => KeyCode::KeyW,
        "E" => KeyCode::KeyE,
        "R" => KeyCode::KeyR,
        "A" => KeyCode::KeyA,
        "S" => KeyCode::KeyS,
        "D" => KeyCode::KeyD,
        "F" => KeyCode::KeyF,
        "Z" => KeyCode::KeyZ,
        "X" => KeyCode::KeyX,
        "C" => KeyCode::KeyC,
        "V" => KeyCode::KeyV,
        _ => panic!("{label:?} is not a grid key"),
    }
}

fn no_key_twice(tiles: &[(GuiAction, String)]) {
    let mut keys: Vec<&str> = tiles.iter().map(|t| t.1.as_str()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), tiles.len(), "one key on two tiles: {tiles:?}");
}

#[test]
fn e_buys_the_grenadiers_their_lmg_42() {
    let mut w = world(Faction::Wehrmacht);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    // Everything the package asks for: the first battle phase and its munitions.
    w.players[0].faction_techs.insert(FactionTech::BattlePhase1);
    w.step();
    let mut app = card_app(w, &[gren], BuildSubmenu::None);
    let tiles = printed(&mut app);
    no_key_twice(&tiles);
    assert!(tiles.contains(&(GuiAction::PurchaseKitUpgrade(0), "E".to_string())), "{tiles:?}");
    tap(&mut app, KeyCode::KeyE);
    let sim = app.world().resource::<SimResource>();
    let bought = &sim.world.squad_retail_upgrades(gren)[0];
    assert_eq!(bought.spec.stem, "grenadier_mg42_lmg_mp");
    assert!(bought.in_progress || bought.installed, "{bought:?}");
}

#[test]
fn sandbags_go_down_on_the_key_their_tile_prints_in_every_army() {
    for (faction, role) in [
        (Faction::Soviet, SquadRole::LineInfantry),
        (Faction::Okw, SquadRole::LineInfantry),
        (Faction::British, SquadRole::LineInfantry),
        (Faction::Wehrmacht, SquadRole::LineInfantry),
    ] {
        let mut w = world(faction);
        if faction == Faction::Wehrmacht {
            commander(&mut w, "trench");
        }
        stand(&mut w, BuildingKind::Barracks);
        let squad = w.spawn_squad(0, role).unwrap();
        w.step();
        if let Some(active) = w.active_retail_commander(0) {
            let row = active.doctrine().iter().find(|d| d.key() == "trench").unwrap().rgd_path;
            w.players[0].doctrine_unlocks.insert(row.to_string());
        }
        let mut app = card_app(w, &[squad], BuildSubmenu::Secondary);
        let tiles = printed(&mut app);
        no_key_twice(&tiles);
        let sandbags = |action: GuiAction, app: &App| match action {
            GuiAction::BuildDefense(kind) => kind == FieldDefenseKind::Sandbags,
            GuiAction::BuildRetailConstruction(i) => {
                let world = &app.world().resource::<SimResource>().world;
                let card = RetailBuildCard::of(world, 0, app.world().resource::<PlayerControlState>());
                card.entries[i].spec.ebp.contains("sand")
            }
            _ => false,
        };
        let (action, key) = tiles
            .iter()
            .find(|(a, _)| sandbags(*a, &app))
            .unwrap_or_else(|| panic!("{faction:?} has no sandbags: {tiles:?}"))
            .clone();
        // No upgrade beside the open card answers to its keys.
        assert!(tiles.iter().all(|(a, _)| !matches!(a, GuiAction::PurchaseKitUpgrade(_))), "{tiles:?}");
        tap(&mut app, key_code(&key));
        let mode = &app.world().resource::<PlayerControlState>().mode;
        assert_ne!(*mode, PlacementMode::Normal, "{faction:?}: {key} pressed {action:?}");
    }
}

#[test]
fn a_tooltip_names_the_key_on_the_tile_and_not_a_fixed_mnemonic() {
    assert_eq!(title_with_key("Sandbags [E]", "Q"), "Sandbags [Q]");
    assert_eq!(title_with_key("MG42 LMG", "E"), "MG42 LMG [E]");
    let mut w = world(Faction::Soviet);
    let squad = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mut app = card_app(w, &[squad], BuildSubmenu::None);
    let (action, key) = printed(&mut app).into_iter().find(|t| t.0 == GuiAction::Retreat).unwrap();
    app.world_mut().resource_mut::<CommanderModalState>().hovered_action = Some(action);
    let title = app.world_mut().query_filtered::<Entity, With<TooltipTitleText>>().single(app.world());
    app.world_mut().get_mut::<Text>(title).unwrap().0 = "Retreat [T]".into();
    app.world_mut().run_system_once(name_the_tile_key_in_its_tooltip).unwrap();
    assert_eq!(app.world().get::<Text>(title).unwrap().0, format!("Retreat [{key}]"));
}
