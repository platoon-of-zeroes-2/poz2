//! The key printed on a command tile is the key that presses it (#126): the orders of the squad
//! card in every layout, the squad upgrades beside the card (the Grenadiers' LMG 42) and the
//! sandbags on every army's `[B]` card.
use super::bunker_card_tests::{commander, stand, world};
use super::*;
use crate::keybinds::{HotkeyPreset, KeyAction, KeybindConfig, key_to_code, preset_bindings};
use bevy::ecs::system::RunSystemOnce;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};

/// The laid-out HUD of player 0 with `ids` selected, taking key presses.
fn card_app(w: poz2_sim::SimWorld, ids: &[SquadId], submenu: BuildSubmenu) -> App {
    let mut ctrl = PlayerControlState { build_submenu: submenu, ..Default::default() };
    ctrl.selected.extend(ids.iter().copied());
    key_app(w, ctrl, HotkeyPreset::GridDefault)
}

/// The laid-out HUD of player 0 in `preset`, taking key presses. What a press orders waits in
/// `SimResource::pending_net_cmds`, as in a hosted match.
fn key_app(w: poz2_sim::SimWorld, ctrl: PlayerControlState, preset: HotkeyPreset) -> App {
    let faction = w.players[0].faction;
    let mut app = crate::ui_chrome_tests::ui_app(1920.0, 1080.0);
    app.insert_resource(crate::qol_tests::sim_resource(w))
        .insert_resource(ctrl)
        .insert_resource(layout(preset))
        .init_resource::<CommanderModalState>()
        .add_message::<GameSfx>()
        .add_systems(
            Update,
            (
                handle_command_gui_clicks,
                crate::input::handle_player_rts_input,
                sync_command_card_context,
                sync_fixed_command_card,
                card_cells::sync_cell_panels,
                tile_keys::sync_upgrade_column_keys,
                tile_keys::sync_tile_keys,
            )
                .chain(),
        );
    crate::ui_chrome_tests::spawn_screen(&mut app, |cmds, icons| {
        spawn_coh2_bottom_and_commander_hud(cmds, icons, faction);
    });
    app
}

fn layout(preset: HotkeyPreset) -> KeybindConfig {
    KeybindConfig { bindings: preset_bindings(preset), preset, ..Default::default() }
}

fn tap(app: &mut App, key: KeyCode) {
    for state in [ButtonState::Pressed, ButtonState::Released] {
        let window = app
            .world_mut()
            .query_filtered::<Entity, With<bevy::window::PrimaryWindow>>()
            .single(app.world()).unwrap();
        app.world_mut().write_message(KeyboardInput {
            text: None,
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
    let mut q = world.query::<(&TileHotkeyText, &TileRetailLetter, &Text, &ChildOf)>();
    q.iter(world)
        .filter(|(_, letter, text, tile)| {
            letter.0.is_some()
                && !text.0.is_empty()
                && world.get::<ComputedNode>(tile.parent()).is_some_and(|n| !n.is_empty())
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

/// The first tile of the upgrade column gets the first free key, in every match: the Soviet
/// headquarters' Field Infirmary, then its Grenade Package.
#[test]
fn the_first_tile_of_the_column_picks_its_key_first() {
    let w = world(Faction::Soviet);
    let hq = w.buildings.iter().find(|b| b.owner == 0 && b.kind == BuildingKind::Hq).unwrap().id;
    let ctrl = PlayerControlState { selected_building: Some(hq), ..Default::default() };
    let mut app = key_app(w, ctrl, HotkeyPreset::GridDefault);
    let world = app.world_mut();
    let mut letters = world.query::<(&TileRetailLetter, &ChildOf)>();
    let mut tiles = Vec::new();
    for (letter, tile) in letters.iter(world) {
        let column = world.get::<ChildOf>(tile.parent()).map(|c| world.entity(c.parent()));
        if let (Some(slot), true) = (letter.0, column.is_some_and(|c| c.contains::<SpecialUpgradeColumn>())) {
            let place = UPGRADE_KEY_SLOTS.iter().position(|s| *s == slot).unwrap();
            tiles.push((place, *world.get::<GuiAction>(tile.parent()).unwrap()));
        }
    }
    tiles.sort_by_key(|(place, _)| *place);
    let order: Vec<GuiAction> = tiles.into_iter().map(|(_, action)| action).collect();
    assert_eq!(order, [TechUpgrade::FieldMedics, TechUpgrade::Molotov].map(GuiAction::ResearchTech));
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
    let title = app.world_mut().query_filtered::<Entity, With<TooltipTitleText>>().single(app.world()).unwrap();
    app.world_mut().get_mut::<Text>(title).unwrap().0 = "Retreat [T]".into();
    app.world_mut().run_system_once(name_the_tile_key_in_its_tooltip).unwrap();
    assert_eq!(app.world().get::<Text>(title).unwrap().0, format!("Retreat [{key}]"));
}

/// What one press did: the orders it sent and what the pointer is armed with.
fn tap_and_see(app: &mut App, key: &str) -> (Vec<SimCommand>, PlacementMode) {
    tap(app, key_to_code(key).unwrap_or_else(|| panic!("{key}")));
    let orders = std::mem::take(&mut app.world_mut().resource_mut::<SimResource>().pending_net_cmds);
    (orders, app.world().resource::<PlayerControlState>().mode)
}

/// Orders wait to be sent instead of changing the world at once.
fn host(app: &mut App) {
    let seats = crate::lobby::LobbyState::new(Vec::new(), "test.sgb", false).lobby.clone();
    let host = poz2_net::NetHost::bind("127.0.0.1:0", seats).expect("a loopback host");
    app.world_mut().resource_mut::<SimResource>().active_net = crate::lobby::NetMode::Host(host);
}

/// The chord of the tile that gives `action`, with the text drawn on it.
fn drawn(app: &mut App, action: GuiAction) -> (crate::keybinds::KeyChord, String) {
    let world = app.world_mut();
    let mut q = world.query::<(&TileHotkeyText, &tile_keys::TileKey, &Text, &ChildOf)>();
    let on_screen = |tile: &ChildOf| world.get::<ComputedNode>(tile.parent()).is_some_and(|n| !n.is_empty());
    let (_, key, text, _) = q
        .iter(world)
        .find(|(tag, key, _, tile)| tag.0 == action && key.0.is_some() && on_screen(tile))
        .unwrap_or_else(|| panic!("{action:?} has no key"));
    (key.0.clone().unwrap(), text.0.clone())
}

/// #126: in every layout, the key drawn on Retreat, Reinforce, Stop and Attack Move gives that
/// order and nothing else, through the two systems that read the keyboard. In Grid Default the
/// `R` on Retreat used to reinforce and the `S` of the second row to stop the squad.
#[test]
fn the_key_on_an_order_tile_gives_that_order_and_nothing_else() {
    for preset in HotkeyPreset::ALL {
        let mut w = world(Faction::Soviet);
        let squad = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let sq = w.squads.get_mut(&squad).unwrap();
        sq.models -= 1;
        sq.model_hps.pop();
        let mut app = key_app(w, selected(squad), preset);
        host(&mut app);
        for action in [GuiAction::Retreat, GuiAction::Reinforce, GuiAction::Stop, GuiAction::AttackMove] {
            let (chord, text) = drawn(&mut app, action);
            assert_eq!(text, chord.label(), "{preset:?} {action:?}");
            let want = match action {
                GuiAction::Retreat => (vec![SimCommand::Retreat { squad_id: squad }], PlacementMode::Normal),
                GuiAction::Reinforce => (vec![SimCommand::Reinforce { squad_id: squad }], PlacementMode::Normal),
                GuiAction::Stop => (vec![SimCommand::Stop { squad_id: squad }], PlacementMode::Normal),
                _ => (vec![], PlacementMode::AttackMove),
            };
            assert_eq!(tap_and_see(&mut app, &chord.key), want, "{preset:?}: {text} on {action:?}");
        }
    }
}

fn selected(squad: SquadId) -> PlayerControlState {
    let mut ctrl = PlayerControlState::default();
    ctrl.selected.insert(squad);
    ctrl
}

/// The places players know: retail's grid in Grid Default, the same grid clear of the camera
/// keys in WASD Camera, and in Classic the letter of the order.
#[test]
fn the_retreat_tile_keeps_the_key_of_its_layout() {
    for (preset, want) in [(HotkeyPreset::GridDefault, "R"), (HotkeyPreset::WasdCamera, "U"), (HotkeyPreset::Classic, "T")] {
        let mut w = world(Faction::Wehrmacht);
        let squad = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let mut app = key_app(w, selected(squad), preset);
        assert_eq!(drawn(&mut app, GuiAction::Retreat).1, want, "{preset:?}");
    }
}

/// #145: a tank's Reverse Move is drawn as `U` and pressed by `U` in every layout. `E`, the key
/// of its place in Grid Default, only turns the camera then. A key the player gives it is drawn
/// and pressed instead; it used to stay on `E` whatever he chose.
#[test]
fn a_tank_reverses_on_u_in_every_layout_or_on_the_key_the_player_chose() {
    for (preset, faction) in HotkeyPreset::ALL.into_iter().zip([Faction::Wehrmacht, Faction::Soviet, Faction::UsForces]) {
        let mut w = world(faction);
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        let mut app = key_app(w, selected(tank), preset);
        host(&mut app);
        assert_eq!(drawn(&mut app, GuiAction::ReverseMove).1, "U", "{preset:?}");
        no_key_twice(&printed(&mut app));
        assert_eq!(tap_and_see(&mut app, "KeyE"), (vec![], PlacementMode::Normal), "{preset:?}");
        assert_eq!(tap_and_see(&mut app, "KeyU"), (vec![], PlacementMode::ReverseMove), "{preset:?}");
        app.world_mut().resource_mut::<PlayerControlState>().mode = PlacementMode::Normal;
        let k = crate::keybinds::KeyChord { key: "KeyK".into(), ctrl: false, shift: false, alt: false };
        app.world_mut().resource_mut::<KeybindConfig>().rebind(KeyAction::ReverseDrive, k);
        app.update();
        assert_eq!(drawn(&mut app, GuiAction::ReverseMove).1, "K", "{preset:?}");
        assert_eq!(tap_and_see(&mut app, "KeyK").1, PlacementMode::ReverseMove, "{preset:?}");
    }
}

/// With infantry selected as well, `U` in WASD Camera is on the Retreat tile. It stays there and
/// Reverse Move shows the key of its own place, so one press never does both.
#[test]
fn a_mixed_selection_never_has_retreat_and_reverse_on_one_key() {
    for (preset, retreat, reverse) in
        [(HotkeyPreset::GridDefault, "R", "U"), (HotkeyPreset::WasdCamera, "U", "Y"), (HotkeyPreset::Classic, "T", "U")]
    {
        let mut w = world(Faction::Wehrmacht);
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        let rifles = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let mut ctrl = selected(tank);
        ctrl.selected.insert(rifles);
        let mut app = key_app(w, ctrl, preset);
        host(&mut app);
        assert_eq!(drawn(&mut app, GuiAction::Retreat).1, retreat, "{preset:?}");
        let (chord, text) = drawn(&mut app, GuiAction::ReverseMove);
        assert_eq!(text, reverse, "{preset:?}");
        assert_eq!(tap_and_see(&mut app, &chord.key), (vec![], PlacementMode::ReverseMove), "{preset:?}");
        app.world_mut().resource_mut::<PlayerControlState>().mode = PlacementMode::Normal;
        let key = drawn(&mut app, GuiAction::Retreat).0.key;
        let want = (vec![SimCommand::Retreat { squad_id: rifles }], PlacementMode::Normal);
        assert_eq!(tap_and_see(&mut app, &key), want, "{preset:?}");
    }
}

/// A key the card shows on no tile gives the order it is bound to, and a key on a tile never
/// gives another order as well: rebinding Stop onto the grid leaves it with its tile's key.
#[test]
fn a_rebound_order_still_does_one_thing() {
    let mut w = world(Faction::Soviet);
    let squad = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mut app = key_app(w, selected(squad), HotkeyPreset::GridDefault);
    host(&mut app);
    let f8 = crate::keybinds::KeyChord { key: "F8".into(), ctrl: false, shift: false, alt: false };
    app.world_mut().resource_mut::<KeybindConfig>().rebind(KeyAction::Stop, f8);
    app.update();
    assert_eq!(tap_and_see(&mut app, "F8").0, [SimCommand::Stop { squad_id: squad }]);
    let retreat = drawn(&mut app, GuiAction::Retreat).0;
    app.world_mut().resource_mut::<KeybindConfig>().rebind(KeyAction::Stop, retreat.clone());
    app.update();
    assert_eq!(tap_and_see(&mut app, &retreat.key).0, [SimCommand::Stop { squad_id: squad }], "it has one owner");
}

/// #126: the tabs over the card show the live key of their action too.
#[test]
fn the_building_tabs_show_their_live_keys() {
    let w = world(Faction::Soviet);
    let mut app = key_app(w, PlayerControlState::default(), HotkeyPreset::GridDefault);
    let labels = |app: &mut App| -> Vec<(KeyAction, String)> {
        let world = app.world_mut();
        world.query::<(&tile_keys::ActionKeyLabel, &Text)>().iter(world).map(|(a, t)| (a.0, t.0.clone())).collect()
    };
    let before = labels(&mut app);
    assert_eq!(before.len(), BASE_TAB_KEYS.len());
    for (action, text) in &before {
        assert_eq!(*text, app.world().resource::<KeybindConfig>().label(*action));
    }
    let chord = crate::keybinds::KeyChord { key: "F9".into(), ctrl: true, shift: false, alt: false };
    app.world_mut().resource_mut::<KeybindConfig>().rebind(BASE_TAB_KEYS[0], chord.clone());
    app.update();
    assert!(labels(&mut app).contains(&(BASE_TAB_KEYS[0], chord.label())));
}

/// #126: a selected fighting position with a squad inside answers to the keys on its tiles too: Retreat and
/// Exit go to the squad, the upgrade in the column to the bunker.
#[test]
fn a_bunkers_tiles_answer_to_their_keys() {
    let mut w = world(Faction::UsForces);
    let (id, squad) = super::bunker_card_tests::held_fighting_position(&mut w);
    let bunker = || PlayerControlState { selected_defense: Some(id), ..Default::default() };
    let mut app = key_app(w.clone(), bunker(), HotkeyPreset::GridDefault);
    host(&mut app);
    for (action, want) in [
        (GuiAction::Stop, vec![SimCommand::Stop { squad_id: squad }]),
        (GuiAction::Retreat, vec![SimCommand::Retreat { squad_id: squad }]),
        (GuiAction::Ungarrison, crate::input::leave_building_commands(&w, 0, &[squad].into_iter().collect())),
        (
            GuiAction::UpgradeBunker(BunkerUpgrade::Mg),
            vec![SimCommand::UpgradeBunker { defense_id: id, upgrade: BunkerUpgrade::Mg }],
        ),
    ] {
        assert!(!want.is_empty(), "{action:?}");
        app.insert_resource(bunker());
        app.update();
        app.update();
        let key = drawn(&mut app, action).0.key;
        assert_eq!(tap_and_see(&mut app, &key).0, want, "{key} on {action:?}");
    }
}

/// #126: an occupied house answers to the keys on its tiles as well, in every layout. In WASD Camera
/// the key of Retreat is a grid key, and it used to train the HQ's unit on that cell instead.
#[test]
fn an_occupied_houses_tiles_answer_to_their_keys() {
    const HOUSE: u32 = 5;
    for (faction, preset) in [
        (Faction::UsForces, HotkeyPreset::GridDefault),
        (Faction::UsForces, HotkeyPreset::Classic),
        (Faction::UsForces, HotkeyPreset::WasdCamera),
        (Faction::Okw, HotkeyPreset::WasdCamera),
        (Faction::British, HotkeyPreset::WasdCamera),
    ] {
        let mut w = world(faction);
        let squad = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        w.world_buildings.push(poz2_sim::WorldBuilding {
            id: HOUSE,
            radius: 6.0,
            hp: 1200.0,
            max_hp: 1200.0,
            num_squad_slots: 2,
            occupants: vec![squad],
            ..Default::default()
        });
        w.squads.get_mut(&squad).unwrap().garrisoned_in = Some(HOUSE);
        let house = || PlayerControlState { selected_house: Some(HOUSE), ..Default::default() };
        let mut app = key_app(w.clone(), house(), preset);
        host(&mut app);
        for (action, want) in [
            (GuiAction::Stop, SimCommand::Stop { squad_id: squad }),
            (GuiAction::Retreat, SimCommand::Retreat { squad_id: squad }),
        ] {
            app.insert_resource(house());
            // The HQ tab was the last thing clicked.
            app.world_mut().resource_mut::<CommanderModalState>().force_base_card = true;
            app.update();
            app.update();
            let key = drawn(&mut app, action).0.key;
            assert_eq!(tap_and_see(&mut app, &key).0, [want], "{faction:?} {preset:?}: {key} on {action:?}");
        }
        // Nobody inside: the base card, as with nothing selected.
        app.world_mut().resource_mut::<SimResource>().world.squads.get_mut(&squad).unwrap().garrisoned_in = None;
        app.world_mut().resource_mut::<SimResource>().world.world_buildings[0].occupants.clear();
        app.insert_resource(house());
        app.update();
        app.update();
        let open: Vec<_> = app
            .world_mut()
            .query::<(&CommandGridPanel, &Node)>()
            .iter(app.world())
            .filter(|(_, node)| node.display != Display::None)
            .map(|(panel, _)| panel.0)
            .collect();
        assert_eq!(open, [CommandGridMode::Base], "{faction:?} {preset:?}");
    }
}

/// #126: in Classic, Unload and Exit both answer to D. With a transport and a squad in a house
/// selected one press gives both orders, and an empty transport's greyed tile does not eat it.
#[test]
fn one_press_unloads_the_transport_and_empties_the_house() {
    for loaded in [true, false] {
        let mut w = world(Faction::Soviet);
        let [car, rider, holed_up] = [SquadRole::ScoutVehicle, SquadRole::LineInfantry, SquadRole::LineInfantry]
            .map(|role| w.spawn_squad(0, role).unwrap());
        if loaded {
            w.squads.get_mut(&car).unwrap().transport_occupant = Some(rider);
            w.squads.get_mut(&rider).unwrap().boarded_in = Some(car);
        }
        w.squads.get_mut(&holed_up).unwrap().garrisoned_in = Some(5);
        let mut ctrl = selected(car);
        ctrl.selected.insert(holed_up);
        let mut app = key_app(w, ctrl, HotkeyPreset::Classic);
        host(&mut app);
        let (unload, exit) = (drawn(&mut app, GuiAction::UnloadTransport), drawn(&mut app, GuiAction::Ungarrison));
        assert_eq!(unload, exit, "the two share a key here");
        let orders = tap_and_see(&mut app, &exit.0.key).0;
        let leave = SimCommand::Ungarrison { squad_id: holed_up };
        assert!(orders.contains(&leave), "loaded {loaded}: {orders:?}");
        let empty_it = SimCommand::UnloadTransport { transport_id: car };
        assert_eq!(orders.contains(&empty_it), loaded, "{orders:?}");
        assert_eq!(orders.len(), 1 + usize::from(loaded), "each once: {orders:?}");
    }
}

/// #126: the card of a crewless weapon names no key: Attack Move is on another one in each layout.
#[test]
fn the_card_of_an_abandoned_weapon_names_no_key() {
    let mut w = world(Faction::Soviet);
    w.dropped_weapons.push(poz2_sim::DroppedWeapon {
        id: 9,
        role: SquadRole::MachineGun,
        faction: Faction::Wehrmacht,
        x: 10.0,
        z: 10.0,
        hp: 60.0,
        max_hp: 120.0,
        yaw: 0.0,
        display_name: "Machine Gun".into(),
        weapon: None,
        retail_squad: String::new(),
    });
    let ctrl = PlayerControlState { selected_abandoned_weapon: Some(9), ..Default::default() };
    let mut app = key_app(w, ctrl, HotkeyPreset::GridDefault);
    app.add_systems(Update, update_resource_and_portrait_hud);
    app.update();
    let texts: Vec<String> = app.world_mut().query::<&Text>().iter(app.world()).map(|t| t.0.clone()).collect();
    let hint = texts.iter().find(|t| t.contains("destroy it")).expect("the card says how to be rid of it");
    assert!(hint.starts_with("Attack-move onto it") && !hint.contains('['), "{hint}");
}

/// #126: no tooltip names a key of its own any more; the drawn key is added when it shows, so a
/// rebound tile cannot say two things.
#[test]
fn no_card_tooltip_brings_a_key_of_its_own() {
    let mut named = Vec::new();
    for faction in Faction::all() {
        let mut w = world(faction);
        stand(&mut w, BuildingKind::Barracks);
        let squads = [SquadRole::Pioneer, SquadRole::LineInfantry, SquadRole::MachineGun, SquadRole::LightTank];
        let ids: Vec<SquadId> = squads.iter().filter_map(|role| w.spawn_squad(0, *role)).collect();
        let mut app = super::bunker_card_tests::hud_app(&w, PlayerControlState::default());
        let world = app.world_mut();
        let actions: Vec<GuiAction> = world
            .query::<(&GuiAction, &Children)>()
            .iter(world)
            .filter(|(_, kids)| kids.iter().any(|kid| world.get::<TileHotkeyText>(kid).is_some()))
            .map(|(action, _)| *action)
            .collect();
        assert!(actions.len() > 40, "{faction:?}");
        for id in ids {
            let ctrl = selected(id);
            for action in &actions {
                let Some((title, _)) = build_better_info_tooltip(&w, 0, &ctrl, *action) else { continue };
                if title.ends_with(']') {
                    named.push(format!("{faction:?} {action:?}: {title}"));
                }
            }
        }
    }
    assert!(named.is_empty(), "{named:#?}");
}

/// A tap of `key` with Shift held.
fn shift_tap(app: &mut App, key: KeyCode) {
    let window = app.world_mut().query_filtered::<Entity, With<bevy::window::PrimaryWindow>>().single(app.world()).unwrap();
    for state in [ButtonState::Pressed, ButtonState::Released] {
        for key_code in [KeyCode::ShiftLeft, key] {
            app.world_mut().write_message(KeyboardInput {
                text: None,
                key_code,
                logical_key: Key::Dead(None),
                state,
                repeat: false,
                window,
            });
        }
        app.update();
    }
}

/// Issue #172: Repair, Hold Fire and Salvage have their letter in Classic, the key of their place
/// in the grid layouts, and there too the key the player gives them, which the tile then shows.
#[test]
fn repair_hold_fire_and_salvage_have_keys() {
    // An order of the card itself or an ability of the squad's kit.
    let tile_of = |app: &mut App, order: KeyAction| {
        let world = &app.world().resource::<SimResource>().world;
        let card = KitCard::of(world, 0, app.world().resource::<PlayerControlState>());
        let tiles = printed(app);
        let found = tiles.iter().find(|(action, _)| tile_keys::tile_order(*action, &card) == Some(order));
        found.unwrap_or_else(|| panic!("{order} is on the card: {tiles:?}")).0
    };
    for (order, role, letter) in [
        (KeyAction::Repair, SquadRole::Pioneer, "E"),
        (KeyAction::HoldFire, SquadRole::LightTank, "H"),
        (KeyAction::Salvage, SquadRole::Pioneer, "O"),
    ] {
        let mut w = world(if order == KeyAction::Salvage { Faction::Okw } else { Faction::Wehrmacht });
        let squad = w.spawn_squad(0, role).unwrap();
        w.step();
        let mut app = key_app(w, selected(squad), HotkeyPreset::Classic);
        host(&mut app);
        for preset in HotkeyPreset::ALL {
            app.insert_resource(layout(preset));
            app.update();
            let tile = tile_of(&mut app, order);
            let (chord, text) = drawn(&mut app, tile);
            if preset == HotkeyPreset::Classic {
                assert_eq!(text, letter, "{order}");
            }
            no_key_twice(&printed(&mut app));
            let done = tap_and_see(&mut app, &chord.key);
            assert_ne!(done, (vec![], PlacementMode::Normal), "{preset:?}: {text} does {order}");
            app.world_mut().resource_mut::<PlayerControlState>().mode = PlacementMode::Normal;

            let i = crate::keybinds::KeyChord { key: "KeyI".into(), ctrl: false, shift: false, alt: false };
            app.world_mut().resource_mut::<KeybindConfig>().rebind(order, i);
            app.update();
            assert_eq!(drawn(&mut app, tile).1, "I", "{preset:?}: {order}");
            assert_eq!(tap_and_see(&mut app, "KeyI"), done, "{preset:?}: {order}");
            app.world_mut().resource_mut::<PlayerControlState>().mode = PlacementMode::Normal;
        }
    }
}

/// Shift and `F1` to `F5` press the five tiles of the commander's bar.
#[test]
fn the_commanders_bar_has_keys() {
    let mut w = world(Faction::Wehrmacht);
    commander(&mut w, "trench");
    w.players[0].command_points = 40;
    w.step();
    let mut app = key_app(w, PlayerControlState::default(), HotkeyPreset::GridDefault);
    host(&mut app);
    let world = app.world_mut();
    world.query_filtered::<&mut Node, With<CommanderAbilitiesRow>>().single_mut(world).unwrap().display = Display::Flex;
    app.update();
    let see = |app: &mut App| {
        let orders = std::mem::take(&mut app.world_mut().resource_mut::<SimResource>().pending_net_cmds);
        let mode = std::mem::replace(&mut app.world_mut().resource_mut::<PlayerControlState>().mode, PlacementMode::Normal);
        app.world_mut().resource_mut::<PlayerControlState>().selected_building = None;
        (orders, mode)
    };
    // Behind the pause menu, where an online match goes on, no key gives an order.
    app.insert_resource(PauseMenuState { open: true, ..Default::default() });
    for key in [KeyCode::F1, KeyCode::F2, KeyCode::F3, KeyCode::F4, KeyCode::F5] {
        shift_tap(&mut app, key);
        assert_eq!(see(&mut app), (vec![], PlacementMode::Normal), "{key:?} behind the menu");
    }
    app.world_mut().resource_mut::<PauseMenuState>().open = false;
    let mut worked = 0;
    for (slot, key) in [KeyCode::F1, KeyCode::F2, KeyCode::F3, KeyCode::F4, KeyCode::F5].into_iter().enumerate() {
        shift_tap(&mut app, key);
        let by_key = see(&mut app);
        let world = app.world_mut();
        let mut tiles = world.query::<(Entity, &GuiAction)>();
        let tile = tiles.iter(world).find(|(_, action)| **action == GuiAction::CommanderSlot(slot)).unwrap().0;
        for state in [crate::ui_button::Interaction::Pressed, crate::ui_button::Interaction::None] {
            world.get_mut::<crate::ui_button::Interaction>(tile).unwrap().set_if_neq(state);
            world.run_schedule(Update);
        }
        assert_eq!(by_key, see(&mut app), "the key is the click, slot {slot}");
        worked += usize::from(by_key != (vec![], PlacementMode::Normal));
    }
    assert!(worked > 0, "this commander has something to give");
}
