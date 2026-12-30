//! Command cards: the Grenadiers' bunker (BUG-276), the three bunker upgrades
//! (BUG-277) and the commander units on the production cards (BUG-278).
use super::*;
use poz2_sim::{ArmyStatsDb, MatchSetup, SIM_TICK_HZ, SimWorld};

pub(crate) fn world(faction: Faction) -> SimWorld {
    let foe = if matches!(faction, Faction::Wehrmacht | Faction::Okw) { Faction::Soviet } else { Faction::Wehrmacht };
    let setup = MatchSetup { seed: 69, players: vec![(0, faction), (1, foe)] };
    let mut w = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), ArmyStatsDb::defaults(), &setup);
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

pub(super) fn step_secs(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// Lock in a retail commander that carries doctrine row `key`.
pub(crate) fn commander(w: &mut SimWorld, key: &str) {
    let faction = w.players[0].faction;
    let id = faction
        .commander_roster()
        .iter()
        .find(|c| c.doctrine().iter().any(|d| d.key() == key))
        .unwrap_or_else(|| panic!("a {faction:?} commander with {key}"))
        .server_id;
    w.set_player_retail_commanders(0, [Some(id), None, None]);
    w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: id }]);
    assert_eq!(w.players[0].active_retail_commander, Some(id));
}

/// A finished building of player 0 of `kind`, unless one stands.
pub(crate) fn stand(w: &mut SimWorld, kind: BuildingKind) -> u32 {
    if let Some(b) = w.buildings.iter().find(|b| b.owner == 0 && b.kind == kind) {
        return b.id;
    }
    let mut b = w.buildings.iter().find(|b| b.owner == 0 && b.kind == BuildingKind::Hq).cloned().unwrap();
    b.id = w.buildings.iter().map(|b| b.id).max().unwrap_or(0) + 100;
    b.kind = kind;
    b.z += 30.0 + w.buildings.len() as f32 * 8.0;
    b.build_progress = 1.0;
    b.production_queue.clear();
    let id = b.id;
    w.buildings.push(b);
    id
}

/// A finished bunker of player 0.
pub(crate) fn bunker(w: &mut SimWorld) -> u32 {
    let id = 8900 + w.field_defenses.len() as u32;
    let (team, faction) = (w.players[0].team, w.players[0].faction);
    let (x, z) = (w.players[0].hq_x + 20.0, 20.0);
    w.field_defenses.push(poz2_sim::FieldDefense {
        id,
        owner: 0,
        team,
        faction,
        kind: FieldDefenseKind::Bunker,
        x,
        z,
        yaw: 0.0,
        hp: 480.0,
        max_hp: 480.0,
        build_progress: 1.0,
        build_time_secs: 60.0,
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

/// A US fighting position of player 0 and the squad of theirs that holds it.
pub(super) fn held_fighting_position(w: &mut SimWorld) -> (u32, SquadId) {
    let (x, z) = (w.players[0].hq_x + 20.0, 20.0);
    let builder = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let ebp = "fighting_position_mp".to_string();
    w.apply_commands(0, &[SimCommand::BuildRetailConstruction { squad_id: builder, ebp, x, z, yaw: 0.0 }]);
    let position = w.field_defenses.last_mut().expect("the position is laid out");
    position.build_progress = 1.0;
    let id = position.id;
    let squad = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let sq = w.squads.get_mut(&squad).unwrap();
    (sq.x, sq.z) = (x, z);
    w.apply_commands(0, &[SimCommand::GarrisonFightingPosition { squad_id: squad, defense_id: id }]);
    step_secs(w, 2.0);
    assert!(w.in_fighting_position(squad));
    (id, squad)
}

pub(super) fn laid_out(world: &World, mut e: Entity) -> bool {
    loop {
        // A tile the open card has no place for shrinks to nothing (`put_tile_on_slot`).
        if world.get::<Node>(e).is_some_and(|n| n.display == Display::None || n.width == Val::Px(0.0)) {
            return false;
        }
        match world.get::<ChildOf>(e) {
            Some(p) => e = p.parent(),
            None => return true,
        }
    }
}

/// The bottom HUD over a copy of `w`, synced once for `ctrl`.
pub(crate) fn hud_app(w: &SimWorld, ctrl: PlayerControlState) -> App {
    hud_app_with(w, ctrl, UiIconBank::default)
}

/// [`hud_app`] with the pictures of `icons` on its tiles.
pub(super) fn hud_app_with(w: &SimWorld, ctrl: PlayerControlState, icons: fn() -> UiIconBank) -> App {
    let faction = w.players[0].faction;
    let mut app = App::new();
    app.insert_resource(SimResource {
        world: w.clone(),
        ais: Vec::new(),
        ai1_model_bridge: None,
        paused: false,
        speed_mult: 1.0,
        accumulator: 0.0,
        fog_pov: crate::FogPov::Team0Blue,
        show_gizmos: false,
        use_splat_ground: false,
        active_net: crate::lobby::NetMode::Offline,
        local_player_id: 0,
        slot_controllers: Vec::new(),
        pending_net_cmds: Vec::new(),
    });
    app.insert_resource(ctrl);
    app.insert_resource(icons());
    app.init_resource::<CommanderModalState>();
    app.init_resource::<crate::keybinds::KeybindConfig>();
    app.world_mut().commands().queue(move |world: &mut World| {
        let icons = icons();
        let mut cmds = world.commands();
        spawn_coh2_bottom_and_commander_hud(&mut cmds, &icons, faction);
    });
    app.update();
    app.add_systems(
        Update,
        (
            sync_command_card_context,
            sync_fixed_command_card,
            card_cells::sync_cell_panels,
            tile_keys::sync_upgrade_column_keys,
            tile_keys::sync_tile_keys,
        )
            .chain(),
    );
    app.update();
    app
}

/// `(action, badge, grid slot of its key)` of every tile the live HUD lays out for `ctrl`.
pub(super) fn hud_tiles(w: &SimWorld, ctrl: PlayerControlState) -> Vec<(GuiAction, String, Option<usize>)> {
    let mut app = hud_app(w, ctrl);
    let world = app.world_mut();
    let mut badges = world.query::<(Entity, &TileCostText, &Text)>();
    let found: Vec<(Entity, GuiAction, String)> =
        badges.iter(world).map(|(e, tag, t)| (e, tag.0, t.0.clone())).collect();
    let mut keys = world.query::<(Entity, &TileHotkeyText, &TileRetailLetter)>();
    let letters: Vec<(Entity, GuiAction, Option<usize>)> =
        keys.iter(world).map(|(e, tag, l)| (e, tag.0, l.0)).collect();
    found
        .into_iter()
        .filter(|(e, _, _)| laid_out(world, *e))
        .map(|(_, action, text)| {
            let slot = letters.iter().find(|(e, a, _)| *a == action && laid_out(world, *e)).and_then(|l| l.2);
            (action, text, slot)
        })
        .collect()
}

pub(super) fn badge(tiles: &[(GuiAction, String, Option<usize>)], action: GuiAction) -> Option<&str> {
    tiles.iter().find(|t| t.0 == action).map(|t| t.1.as_str())
}

pub(super) fn building_selected(id: u32) -> PlayerControlState {
    PlayerControlState { selected_building: Some(id), ..Default::default() }
}

// ---- BUG-276 -------------------------------------------------------------------------

/// Grenadiers open `[B]`, see the Bunker at 150 manpower, and its order builds one.
#[test]
fn grenadiers_see_and_build_the_bunker() {
    let mut w = world(Faction::Wehrmacht);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert_eq!(w.squads[&gren].retail_squad, "grenadier_squad_mp");
    let ctrl = || {
        let mut c = PlayerControlState { build_submenu: BuildSubmenu::Secondary, ..Default::default() };
        c.selected.insert(gren);
        c
    };
    let tile = GuiAction::BuildDefense(FieldDefenseKind::Bunker);
    let mut closed = ctrl();
    closed.build_submenu = BuildSubmenu::None;
    assert!(badge(&hud_tiles(&w, closed), GuiAction::OpenSecondaryBuild).is_some(), "[B] opens");
    let tiles = hud_tiles(&w, ctrl());
    assert_eq!(badge(&tiles, tile), Some("150"), "{tiles:?}");
    assert_eq!(gui_action_affordability(&w, 0, &ctrl(), tile), ActionAffordability::Ready);
    w.players[0].resources.manpower = 100.0;
    assert_eq!(gui_action_affordability(&w, 0, &ctrl(), tile), ActionAffordability::Unaffordable);
    w.players[0].resources.manpower = 1000.0;

    // The placement click picks the Grenadiers and the sim builds it.
    let builder = crate::input::defense_builder_for(&w, &ctrl().focus_order(), FieldDefenseKind::Bunker);
    assert_eq!(builder, Some(gren));
    let (x, z) = (w.players[0].hq_x + 30.0, 10.0);
    let sq = w.squads.get_mut(&gren).unwrap();
    (sq.x, sq.z) = (x, z - 8.0);
    let mp = w.players[0].resources.manpower;
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense { squad_id: gren, kind: FieldDefenseKind::Bunker, x, z, yaw: 0.0 }],
    );
    assert!((mp - w.players[0].resources.manpower - 150.0).abs() < 0.01);
    step_secs(&mut w, 30.0);
    let d = w.field_defenses.iter().find(|d| d.owner == 0 && d.kind == FieldDefenseKind::Bunker).expect("a bunker");
    assert!(d.build_progress >= 1.0, "built: {}", d.build_progress);
    assert_eq!(w.bunker_upgrades_offered(d.id).len(), 3, "and it takes all three upgrades");
}

// ---- BUG-277 -------------------------------------------------------------------------

/// A Wehrmacht bunker shows its three upgrades at 60 munitions, the progress of the one
/// bought, then only its checkmark. A machine gun locks the other two; a Medic Station and a Command Post
/// lock only the machine gun, and the second of them can still be bought (issue #96).
#[test]
fn bunker_card_shows_all_three_upgrades_through_every_state() {
    const ALL: [BunkerUpgrade; 3] = [BunkerUpgrade::Mg, BunkerUpgrade::Medic, BunkerUpgrade::Command];
    for bought in ALL {
        let mut w = world(Faction::Wehrmacht);
        let id = bunker(&mut w);
        let ctrl = || PlayerControlState { selected_defense: Some(id), ..Default::default() };
        let tiles = hud_tiles(&w, ctrl());
        let mut seen = Vec::new();
        for up in ALL {
            let tile = GuiAction::UpgradeBunker(up);
            assert_eq!(badge(&tiles, tile), Some("60M"), "{up:?}: {tiles:?}");
            assert_eq!(gui_action_affordability(&w, 0, &ctrl(), tile), ActionAffordability::Ready, "{up:?}");
            let (title, body) = build_better_info_tooltip(&w, 0, &ctrl(), tile).expect("tooltip");
            assert!(body.contains("60") && body.contains("20"), "{title}: {body}");
            match up {
                BunkerUpgrade::Medic => assert!(body.to_lowercase().contains("heal"), "{body}"),
                BunkerUpgrade::Command => assert!(body.to_lowercase().contains("reinforce"), "{body}"),
                _ => assert!(title.contains("MG") || body.contains("MG"), "{title}: {body}"),
            }
            seen.push(title);
        }
        seen.dedup();
        assert_eq!(seen.len(), 3, "three separate names");

        let mun = w.players[0].resources.munitions;
        w.apply_commands(0, &[SimCommand::UpgradeBunker { defense_id: id, upgrade: bought }]);
        assert!((mun - w.players[0].resources.munitions - 60.0).abs() < 0.01);
        step_secs(&mut w, 10.0);
        let others: Vec<BunkerUpgrade> = ALL.into_iter().filter(|u| *u != bought).collect();
        let tiles = hud_tiles(&w, ctrl());
        assert_eq!(badge(&tiles, GuiAction::UpgradeBunker(bought)), Some("50%"), "{bought:?} under way");
        step_secs(&mut w, 10.5);
        let tiles = hud_tiles(&w, ctrl());
        assert_eq!(badge(&tiles, GuiAction::UpgradeBunker(bought)), Some(""), "{bought:?}");
        for up in others {
            let tile = GuiAction::UpgradeBunker(up);
            let barred = up == BunkerUpgrade::Mg || bought == BunkerUpgrade::Mg;
            let (want_badge, want) = if barred {
                ("Locked", ActionAffordability::LockedOrCooldown)
            } else {
                ("60M", ActionAffordability::Ready)
            };
            assert_eq!(badge(&tiles, tile), Some(want_badge), "{up:?} after {bought:?}");
            assert_eq!(gui_action_affordability(&w, 0, &ctrl(), tile), want, "{up:?} after {bought:?}");
            let (_, body) = build_better_info_tooltip(&w, 0, &ctrl(), tile).expect("tooltip");
            assert_eq!(body.contains("Unavailable"), barred, "{up:?} after {bought:?}: {body}");
            if !barred {
                w.apply_commands(0, &[SimCommand::UpgradeBunker { defense_id: id, upgrade: up }]);
                step_secs(&mut w, 20.5);
                let tiles = hud_tiles(&w, ctrl());
                assert_eq!(badge(&tiles, GuiAction::UpgradeBunker(up)), Some(""), "both stand");
                assert_eq!(badge(&tiles, GuiAction::UpgradeBunker(bought)), Some(""), "both stand");
            }
        }
        let d = w.field_defenses.iter().find(|d| d.id == id).unwrap();
        let (_, state, _, _) = field_defense_info_lines_in(&w, d);
        assert!(state.contains(bunker_upgrade_name(Faction::Wehrmacht, bought)), "{state}");
    }
}

/// A US fighting position and an OKW bunker take the machine gun alone.
#[test]
fn other_armies_bunkers_show_only_their_machine_gun() {
    for faction in [Faction::UsForces, Faction::Okw] {
        let mut w = world(faction);
        let id = bunker(&mut w);
        let tiles = hud_tiles(&w, PlayerControlState { selected_defense: Some(id), ..Default::default() });
        let shown: Vec<GuiAction> =
            tiles.iter().map(|t| t.0).filter(|a| matches!(a, GuiAction::UpgradeBunker(_))).collect();
        assert_eq!(shown, [GuiAction::UpgradeBunker(BunkerUpgrade::Mg)], "{faction:?}");
    }
}

/// #96: what a bunker is fitted with is bought in the column beside the grid, as a squad's
/// weapons are, for every army that has bunkers; the grid is left to the bunker's own orders and
/// to those of the squad inside. A fitted upgrade keeps its place, so the Medic Station and the
/// Command Post stand there side by side.
#[test]
fn bunker_upgrades_sit_in_the_column_and_the_garrisons_orders_in_the_grid() {
    use super::card_cells_tests::{Place, show};
    let offered = [
        (Faction::Wehrmacht, vec![BunkerUpgrade::Mg, BunkerUpgrade::Medic, BunkerUpgrade::Command]),
        (Faction::UsForces, vec![BunkerUpgrade::Mg]),
        (Faction::Okw, vec![BunkerUpgrade::Mg]),
    ];
    for (faction, upgrades) in offered {
        let mut w = world(faction);
        let id = bunker(&mut w);
        let ctrl = || PlayerControlState { selected_defense: Some(id), ..Default::default() };
        let mut app = hud_app(&w, ctrl());
        let want: Vec<(GuiAction, Place)> =
            upgrades.iter().map(|up| (GuiAction::UpgradeBunker(*up), Place::Column)).collect();
        let tiles = show(&mut app, ctrl());
        assert_eq!(tiles.iter().map(|t| (t.action, t.place)).collect::<Vec<_>>(), want, "{faction:?} empty");
        assert!(tiles.iter().all(|t| !t.key.is_empty()), "each has a key: {tiles:?}");
    }

    // A squad inside: its orders are on the grid, on the places its own card has them.
    let mut w = world(Faction::UsForces);
    let (id, _) = held_fighting_position(&mut w);
    let mut app = hud_app(&w, PlayerControlState::default());
    let tiles = show(&mut app, PlayerControlState { selected_defense: Some(id), ..Default::default() });
    let place = |action| tiles.iter().find(|t| t.action == action).map(|t| t.place);
    assert_eq!(place(GuiAction::Stop), Some(Place::Grid(1)), "{tiles:?}");
    assert_eq!(place(GuiAction::Retreat), Some(Place::Grid(3)), "{tiles:?}");
    assert!(matches!(place(GuiAction::Ungarrison), Some(Place::Grid(_))), "{tiles:?}");
    assert_eq!(place(GuiAction::UpgradeBunker(BunkerUpgrade::Mg)), Some(Place::Column), "{tiles:?}");

    let mut w = world(Faction::Wehrmacht);
    let id = bunker(&mut w);
    for upgrade in [BunkerUpgrade::Medic, BunkerUpgrade::Command] {
        w.apply_commands(0, &[SimCommand::UpgradeBunker { defense_id: id, upgrade }]);
        step_secs(&mut w, 20.5);
    }
    let ctrl = || PlayerControlState { selected_defense: Some(id), ..Default::default() };
    let mut app = hud_app(&w, PlayerControlState::default());
    let column: Vec<GuiAction> = show(&mut app, ctrl()).iter().map(|t| t.action).collect();
    for fitted in [BunkerUpgrade::Medic, BunkerUpgrade::Command] {
        assert!(column.contains(&GuiAction::UpgradeBunker(fitted)), "{column:?}");
        assert!(tile_done(&w, 0, &ctrl(), GuiAction::UpgradeBunker(fitted)));
    }
}

// ---- BUG-278 -------------------------------------------------------------------------

/// The Command Panzer IV: no tile without its commander, a greyed `Tier 3` tile on the HQ
/// card once picked, its price once the building stands, `MAX 1` while one is queued.
#[test]
fn command_panzer_iv_tile_follows_its_unlock() {
    const TANK: GuiAction = GuiAction::ProduceRetail("panzer_iv_command_squad_mp");
    let mut w = world(Faction::Wehrmacht);
    let hq = stand(&mut w, BuildingKind::Hq);
    assert_eq!(badge(&hud_tiles(&w, building_selected(hq)), TANK), None, "no commander, no tile");
    commander(&mut w, "armor_commander");
    let ctrl = building_selected(hq);
    assert_eq!(badge(&hud_tiles(&w, building_selected(hq)), TANK), Some("Tier 3"));
    assert_eq!(gui_action_affordability(&w, 0, &ctrl, TANK), ActionAffordability::LockedOrCooldown);
    let (_, body) = build_better_info_tooltip(&w, 0, &ctrl, TANK).unwrap();
    assert!(body.contains("Unterstutzungspanzer Korps") && body.contains("Schwere Panzer Korps"), "{body}");

    let tier3 = stand(&mut w, BuildingKind::MotorPool);
    assert_eq!(badge(&hud_tiles(&w, building_selected(hq)), TANK), Some("360/100"));
    assert_eq!(badge(&hud_tiles(&w, building_selected(tier3)), TANK), None, "retail lists it on the HQ");
    assert_eq!(gui_action_affordability(&w, 0, &ctrl, TANK), ActionAffordability::Ready);
    let (title, body) = build_better_info_tooltip(&w, 0, &ctrl, TANK).unwrap();
    assert!(title.contains("Panzer IV Command Tank"), "{title}");
    assert!(body.contains("360/100 / 12 Pop / 45s"), "{body}");
    assert!(building_roster_line(&w, 0, Faction::Wehrmacht, BuildingKind::Hq).contains("Panzer IV Command Tank"));

    w.apply_commands(0, &[SimCommand::ProduceRetail { sbps: "panzer_iv_command_squad_mp".into() }]);
    assert_eq!(badge(&hud_tiles(&w, building_selected(hq)), TANK), Some("MAX 1"));
}

/// Every commander unit of every army: hidden without its commander, on its own building's
/// card with it, with a key no other tile of that card uses; its commander-bar slot says
/// where it trains and never aims a call-in.
#[test]
fn commander_units_show_on_their_own_building_only_once_unlocked() {
    for build in poz2_sim::COMMANDER_BUILDS {
        let u = &build.unit;
        let tile = GuiAction::ProduceRetail(u.sbps);
        let mut w = world(u.faction);
        let home = stand(&mut w, u.building);
        w.players[0].command_points = 20;
        assert_eq!(badge(&hud_tiles(&w, building_selected(home)), tile), None, "{} hidden", u.sbps);
        commander(&mut w, build.unlocks[0]);
        let tiles = hud_tiles(&w, building_selected(home));
        let own = tiles.iter().find(|t| t.0 == tile).unwrap_or_else(|| panic!("{} on its card", u.sbps));
        let slot = own.2.unwrap_or_else(|| panic!("{} has a key", u.sbps));
        let clash: Vec<_> = tiles.iter().filter(|t| t.0 != tile && t.2 == Some(slot)).collect();
        assert!(clash.is_empty(), "{} shares its key with {clash:?}", u.sbps);

        let i = w.active_retail_commander(0).unwrap().doctrine().iter().position(|d| d.key() == build.unlocks[0]).unwrap();
        let view = doctrine_slot_view(&w, 0, i).unwrap();
        assert_eq!(commander_slot_click(&view, i, (0.0, 0.0)), CommanderSlotClick::DepotUnlock, "{}", u.sbps);
        assert_eq!(doctrine_slot_t4_unlocked(&w, 0, &view), Some(true), "{}", u.sbps);
        let line = doctrine_row_train_line(view.row);
        assert!(line.contains(poz2_sim::building_display_name(u.faction, u.building)), "{line}");
        // Short of its command points the tile goes away again.
        if view.row.cp > 0 {
            w.players[0].command_points = 0;
            w.players[0].doctrine_unlocks.clear();
            assert_eq!(badge(&hud_tiles(&w, building_selected(home)), tile), None, "{} at 0 CP", u.sbps);
        }
    }
}

/// The new tiles' art is preloaded and drawable from the live atlas.
#[test]
fn m69_icons_are_preloaded_and_in_the_live_atlas() {
    let mut names: Vec<&str> = M69_HUD_ICONS.to_vec();
    names.extend(poz2_sim::COMMANDER_BUILDS.iter().map(|b| retail_card_icon(&b.unit)));
    let preloaded = preload_icon_symbols();
    for name in &names {
        assert!(preloaded.contains(name), "{name} is not preloaded");
    }
    let Ok(dir) = poz2_vfs::steam::discover_coh2_install(None) else { return };
    let Ok(vfs) = Vfs::mount(&dir, "english") else { return };
    let atlas = GfxIconAtlas::parse_from_vfs(&vfs).expect("coh2ui.gfx parses");
    let missing: Vec<&str> = names.into_iter().filter(|n| !atlas.has_icon(n)).collect();
    assert!(missing.is_empty(), "missing from coh2ui.gfx: {missing:?}");
}
