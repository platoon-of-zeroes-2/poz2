//! Production cards and the tiles around them. One key a tile on every
//! production card, the Goliath on every OKW headquarters (BUG-350), Advanced Assembly's
//! repair station, information icons that do not pose as keys, and no commander package
//! beside the same squad kit tile.
use super::bunker_card_tests::{badge, building_selected, commander, hud_app, hud_tiles, stand, step_secs, world};
use super::*;
use poz2_sim::base::forward_assembly::ForwardAssemblyUpgrade;
use poz2_sim::{BuildingTech, DoctrineAbility, SimWorld};
use std::collections::{BTreeMap, BTreeSet};

const GOLIATH: &str = "goliath_mp";
const KINDS: [BuildingKind; 5] = [
    BuildingKind::Hq,
    BuildingKind::Barracks,
    BuildingKind::SupportDepot,
    BuildingKind::MotorPool,
    BuildingKind::TankDepot,
];

/// The tiles of `w`'s `kind` card that share a grid key, as `A: [..]` lines.
fn key_clashes(w: &SimWorld, id: u32) -> Vec<String> {
    let mut by_slot: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (action, _, slot) in hud_tiles(w, building_selected(id)) {
        if let Some(slot) = slot {
            by_slot.entry(slot).or_default().push(format!("{action:?}"));
        }
    }
    by_slot
        .into_iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(s, v)| format!("{}: {v:?}", crate::keybinds::GRID_RETAIL_LETTERS[s]))
        .collect()
}

/// Every production card of every army, under every commander that adds units to it and
/// every British specialization: no two tiles answer the same key.
#[test]
fn every_production_card_gives_each_tile_its_own_key() {
    let mut cards = 0usize;
    let mut wrong = Vec::new();
    for faction in Faction::all() {
        // One commander per distinct set of base-building units.
        let mut seen = BTreeSet::new();
        let mut picks: Vec<Option<u32>> = vec![None];
        for c in faction.commander_roster() {
            let units: BTreeSet<&str> = c
                .doctrine()
                .iter()
                .flat_map(|row| poz2_sim::commander_row_units(row))
                .map(|u| u.sbps)
                .collect();
            if !units.is_empty() && seen.insert(units) {
                picks.push(Some(c.server_id));
            }
        }
        let specs: &[Option<BuildingTech>] = if faction == Faction::British {
            &[None, Some(BuildingTech::BritishHammerSpec), Some(BuildingTech::BritishAnvilSpec)]
        } else {
            &[None]
        };
        for pick in picks {
            for spec in specs {
                let mut w = world(faction);
                let homes: Vec<(BuildingKind, u32)> = KINDS
                    .into_iter()
                    .filter(|&k| k == BuildingKind::Hq || poz2_sim::faction_builds(faction, k))
                    .map(|k| (k, stand(&mut w, k)))
                    .collect();
                w.players[0].command_points = 20;
                w.players[0].building_techs.extend(*spec);
                if let Some(id) = pick {
                    w.set_player_retail_commanders(0, [Some(id), None, None]);
                    w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: id }]);
                }
                for (kind, id) in homes {
                    cards += 1;
                    for clash in key_clashes(&w, id) {
                        wrong.push(format!("{faction:?} {kind:?} commander {pick:?} {spec:?} {clash}"));
                    }
                }
            }
        }
    }
    assert!(cards >= 60, "{cards} cards");
    assert!(wrong.is_empty(), "{} shared keys on {cards} cards:\n{}", wrong.len(), wrong.join("\n"));
}

/// The Company Command Post on its retail cells (#95): Centaur first in the top row, Comet
/// (Hammer) and Churchill (Anvil) side by side in the bottom one. They were packed after each
/// other on `E` and `R`.
#[test]
fn centaur_comet_and_churchill_have_their_own_keys() {
    for (spec, tank, letter) in [
        (BuildingTech::BritishHammerSpec, "comet_tank_squad_mp", "Z"),
        (BuildingTech::BritishAnvilSpec, "churchill_default_squad_mp", "X"),
    ] {
        let mut w = world(Faction::British);
        let post = stand(&mut w, BuildingKind::MotorPool);
        w.players[0].building_techs.insert(spec);
        let tiles = hud_tiles(&w, building_selected(post));
        let key = |sbps| tiles.iter().find(|t| t.0 == GuiAction::ProduceRetail(sbps)).and_then(|t| t.2);
        assert_eq!(key("centaur_aa_mk2_squad_mp"), retail_grid_slot("Q"), "{tiles:?}");
        assert_eq!(key(tank), retail_grid_slot(letter), "{tiles:?}");
    }
}

/// The Platoon Command Post: the medics on the first retail cell, the Assault Officer on the
/// third (#95). They once shared `R`, so the keyboard could only ever train one of the two.
#[test]
fn the_medics_and_the_assault_officer_have_their_own_keys() {
    let mut w = world(Faction::British);
    let post = stand(&mut w, BuildingKind::Barracks);
    let tiles = hud_tiles(&w, building_selected(post));
    let key = |sbps| tiles.iter().find(|t| t.0 == GuiAction::ProduceRetail(sbps)).and_then(|t| t.2);
    assert_eq!(key("brit_medic_squad_mp"), retail_grid_slot("Q"), "{tiles:?}");
    assert_eq!(key("air_support_officer_squad_mp"), retail_grid_slot("E"), "{tiles:?}");
    assert!(key_clashes(&w, post).is_empty(), "{:?}", key_clashes(&w, post));
}

/// BUG-350: the Goliath tile stands on all four OKW headquarters once Early Warning unlocks
/// it, prices and counts on each, trains from a truck without the main headquarters, and
/// stays off every card before.
#[test]
fn goliath_trains_from_every_okw_headquarters_card() {
    let tile = GuiAction::ProduceRetail(GOLIATH);
    let mut w = world(Faction::Okw);
    let homes: Vec<u32> = [BuildingKind::Hq, BuildingKind::Barracks, BuildingKind::SupportDepot, BuildingKind::MotorPool]
        .into_iter()
        .map(|k| stand(&mut w, k))
        .collect();
    w.players[0].command_points = 20;
    for &id in &homes {
        assert_eq!(badge(&hud_tiles(&w, building_selected(id)), tile), None, "no commander, no Goliath");
    }
    commander(&mut w, "early_warning_systems");
    for &id in &homes {
        let tiles = hud_tiles(&w, building_selected(id));
        let own = tiles.iter().find(|t| t.0 == tile).unwrap_or_else(|| panic!("Goliath on {id}: {tiles:?}"));
        assert!(own.1.contains("100"), "its price: {own:?}");
        assert!(own.2.is_some(), "a key");
    }
    // With the headquarters' queue full the trucks still take the order.
    let hq = w.buildings.iter().position(|b| b.id == homes[0]).unwrap();
    for _ in 0..PRODUCTION_QUEUE_SLOTS {
        w.apply_commands(0, &[SimCommand::ProduceRetail { sbps: "assault_pioneer_squad_mp".into() }]);
    }
    assert_eq!(w.buildings[hq].production_queue.len(), PRODUCTION_QUEUE_SLOTS);
    let ctrl = building_selected(homes[1]);
    assert_eq!(gui_action_affordability(&w, 0, &ctrl, tile), ActionAffordability::Ready);
    w.apply_commands(0, &[SimCommand::ProduceRetail { sbps: GOLIATH.into() }]);
    let trains = |w: &SimWorld| {
        w.buildings
            .iter()
            .filter(|b| b.production_queue.iter().any(|i| i.retail_sbps.as_deref() == Some(GOLIATH)))
            .map(|b| b.kind)
            .collect::<Vec<_>>()
    };
    assert_eq!(trains(&w).len(), 1);
    assert_ne!(trains(&w)[0], BuildingKind::Hq, "a truck trains it");
    for &id in &homes {
        let tiles = hud_tiles(&w, building_selected(id));
        assert!(badge(&tiles, tile).is_some_and(|b| b.starts_with("1x ")), "{tiles:?}");
    }
    let (_, body) = build_better_info_tooltip(&w, 0, &ctrl, tile).unwrap();
    assert!(body.contains("any truck headquarters"), "{body}");
}

fn forward_assembly(w: &mut SimWorld) -> u32 {
    w.players[0].unlocked_platoon_post = true;
    let sap = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    w.apply_commands(
        0,
        &[SimCommand::BuildRetailConstruction {
            squad_id: sap,
            ebp: "brit_forward_hq_mp".into(),
            x: -60.0,
            z: 10.0,
            yaw: 0.0,
        }],
    );
    let d = w.field_defenses.last_mut().expect("the Forward Assembly is laid out");
    d.build_progress = 1.0;
    d.hp = d.max_hp;
    let id = d.id;
    assert!(w.is_forward_assembly(id));
    id
}

/// Advanced Assembly: the Repair Station tile (100 MP and 45 munitions) appears with the card, a click buys it, it counts up until only the checkmark is left, and the three upgrades exclude each other.
#[test]
fn advanced_assembly_sells_the_repair_station() {
    let tile = GuiAction::UpgradeAssemblyRepair;
    let medic = GuiAction::UpgradeForwardAssembly(ForwardAssemblyUpgrade::MedicStation);
    let mut w = world(Faction::British);
    let fa = forward_assembly(&mut w);
    let ctrl = || PlayerControlState { selected_defense: Some(fa), ..Default::default() };
    assert_eq!(badge(&hud_tiles(&w, ctrl()), tile), None, "the card opens it");
    assert!(crate::input::assembly_repair_command(&w, 0, Some(fa)).is_none());

    let card = DoctrineAbility::by_key("advanced_assembly").unwrap();
    w.players[0].doctrine_unlocks.insert(card.rgd_path.into());
    let tiles = hud_tiles(&w, ctrl());
    assert_eq!(badge(&tiles, tile), Some("45M"), "{tiles:?}");
    assert!(tiles.iter().find(|t| t.0 == tile).unwrap().2.is_some(), "a key: {tiles:?}");
    assert!(badge(&tiles, medic).is_some(), "beside the other two");
    let (title, body) = build_better_info_tooltip(&w, 0, &ctrl(), tile).unwrap();
    assert_eq!(title, "Repair Station");
    assert!(body.contains("100 Manpower, 45 Munitions") && body.contains("25s"), "{body}");

    w.players[0].resources.munitions = 40.0;
    assert_eq!(gui_action_affordability(&w, 0, &ctrl(), tile), ActionAffordability::Unaffordable);
    assert!(crate::input::assembly_repair_command(&w, 0, Some(fa)).is_none(), "cannot pay");
    w.players[0].resources.munitions = 500.0;
    let before = w.players[0].resources.clone();
    let cmd = crate::input::assembly_repair_command(&w, 0, Some(fa)).expect("open");
    w.apply_commands(0, &[cmd]);
    assert_eq!(before.manpower - w.players[0].resources.manpower, 100.0);
    assert_eq!(before.munitions - w.players[0].resources.munitions, 45.0);
    assert!(crate::input::assembly_repair_command(&w, 0, Some(fa)).is_none(), "once");
    assert!(
        crate::input::forward_assembly_command(&w, 0, Some(fa), ForwardAssemblyUpgrade::MedicStation).is_none(),
        "exclusive"
    );
    assert_eq!(gui_action_affordability(&w, 0, &ctrl(), medic), ActionAffordability::LockedOrCooldown);
    let (_, body) = build_better_info_tooltip(&w, 0, &ctrl(), medic).unwrap();
    assert!(body.contains("took the Repair Station"), "{body}");

    step_secs(&mut w, 12.5);
    assert_eq!(badge(&hud_tiles(&w, ctrl()), tile), Some("50%"));
    assert!(m66b_tile_progress(&w, 0, &ctrl(), tile).is_some());
    step_secs(&mut w, 13.0);
    assert_eq!(badge(&hud_tiles(&w, ctrl()), tile), Some(""));
    assert!(tile_done(&w, 0, &ctrl(), tile));

    // The other way round: medics first lock the repair station.
    let mut w = world(Faction::British);
    w.players[0].doctrine_unlocks.insert(card.rgd_path.into());
    let fa = forward_assembly(&mut w);
    let ctrl = PlayerControlState { selected_defense: Some(fa), ..Default::default() };
    let cmd = crate::input::forward_assembly_command(&w, 0, Some(fa), ForwardAssemblyUpgrade::MedicStation).unwrap();
    w.apply_commands(0, &[cmd]);
    assert!(crate::input::assembly_repair_command(&w, 0, Some(fa)).is_none());
    assert_eq!(gui_action_affordability(&w, 0, &ctrl, tile), ActionAffordability::LockedOrCooldown);
}

/// A squad of player 0 wearing kit `sbps`.
fn wear(w: &mut SimWorld, sbps: &str) -> SquadId {
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = sbps.to_string();
    sq.vet_level = 3;
    id
}

fn selected(ids: &[SquadId]) -> PlayerControlState {
    let mut c = PlayerControlState::default();
    c.selected.extend(ids.iter().copied());
    c
}

/// Every information icon of every playable squad: the click does nothing, it takes no key,
/// it is drawn as a readout, its tooltip says so, and every other tile stays a key.
#[test]
fn information_icons_do_not_pose_as_keys() {
    let (mut icons, mut keys) = (BTreeSet::new(), 0usize);
    for kit in poz2_sim::offline_squad_kits().values() {
        if !kit.abilities.iter().any(|a| poz2_sim::abilities::ability_orders::is_info_icon(&a.stem)) {
            continue;
        }
        let faction = Faction::all().into_iter().find(|f| f.code() == kit.faction).unwrap();
        let mut w = world(faction);
        let id = wear(&mut w, &kit.sbps);
        let ctrl = selected(&[id]);
        let card = KitCard::of(&w, 0, &ctrl);
        for (i, t) in card.abilities.iter().enumerate() {
            let stem = &t.view.spec.stem;
            let informs = tile_only_informs(&w, 0, &card, GuiAction::ActivateKitAbility(i));
            assert_eq!(informs, poz2_sim::abilities::ability_orders::is_info_icon(stem), "{stem}");
            if !informs {
                keys += 1;
                continue;
            }
            icons.insert(stem.clone());
            assert_eq!(kit_ability_click(&w, 0, &ctrl, &card, i), KitAbilityClick::Refused, "{stem}");
            assert!(!kit_ability_enabled(&card, i), "{stem}");
            let (_, body) = kit_tile_tooltip(&w.stats, &ctrl, &card, GuiAction::ActivateKitAbility(i)).unwrap();
            assert!(body.contains("nothing to click") && !body.contains("Click to"), "{stem}: {body}");
        }
        // The live HUD repaints the pooled tiles, and back for a squad without icons.
        let mut app = hud_app(&w, selected(&[id]));
        app.add_systems(Update, sync_info_tile_chrome);
        app.update();
        let infos = |app: &mut App| {
            let world = app.world_mut();
            let mut q = world.query::<(&GuiAction, &Chrome)>();
            let mut v: Vec<usize> = q
                .iter(world)
                .filter(|(_, c)| **c == Chrome::Info)
                .filter_map(|(a, _)| if let GuiAction::ActivateKitAbility(i) = a { Some(*i) } else { None })
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        let want: Vec<usize> = (0..card.abilities.len()).filter(|&i| card.abilities[i].is_info()).collect();
        assert_eq!(infos(&mut app), want, "{}", kit.sbps);
        // An icon has no key, not even the letter of the cell it stands on.
        let world = app.world_mut();
        let mut texts = world.query::<(&TileHotkeyText, &tile_keys::TileKey, &Text)>();
        for (tag, key, text) in texts.iter(world) {
            if matches!(tag.0, GuiAction::ActivateKitAbility(i) if want.contains(&i)) {
                assert!(key.0.is_none() && text.0.is_empty(), "{} {:?}: {}", kit.sbps, tag.0, text.0);
            }
        }
        app.world_mut().resource_mut::<PlayerControlState>().selected.clear();
        app.update();
        assert!(infos(&mut app).is_empty(), "{}: the pool goes back to keys", kit.sbps);
    }
    // The other icons are gated off these squads' cards, or passive and never drawn.
    assert!(icons.len() >= 5, "{icons:?}");
    assert!(keys > 20, "{keys}");
}

/// A passive slot of the commander row is a readout too; an ability slot stays a key.
#[test]
fn passive_commander_slots_do_not_pose_as_keys() {
    let (mut passive, mut active) = (0, 0);
    for faction in Faction::all() {
        for c in faction.commander_roster() {
            let mut w = world(faction);
            w.set_player_retail_commanders(0, [Some(c.server_id), None, None]);
            w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id: c.server_id }]);
            for idx in 0..c.doctrine().len() {
                let slot = displayed_commander_slot(&w, 0, idx);
                let view = doctrine_slot_view(&w, 0, slot).unwrap();
                let want = view.terms.is_passive || doctrine_row_t4_unit(view.row).is_some();
                let got = tile_only_informs(&w, 0, &KitCard::default(), GuiAction::CommanderSlot(idx));
                assert_eq!(got, want, "{} slot {idx}", view.row.key());
                if want { passive += 1 } else { active += 1 }
            }
        }
    }
    assert!(passive > 50 && active > 100, "{passive} passive, {active} active");
}

/// A squad card that sells a package keeps the same commander package off the HUD: alone,
/// and in a mixed selection with a squad whose only way to it is the commander tile.
#[test]
fn no_commander_package_stands_beside_the_same_kit_tile() {
    let mut pairs = 0usize;
    for kit in poz2_sim::offline_squad_kits().values() {
        for up in CommanderSquadUpgrade::ALL {
            let stem = up.retail_path().rsplit('/').next().unwrap().trim_end_matches(".rgd");
            let Some(spec) = kit.upgrades.iter().find(|u| u.stem == stem) else { continue };
            pairs += 1;
            let card = KitCard {
                upgrades: vec![poz2_sim::RetailUpgradeView {
                    spec: spec.clone(),
                    installed: false,
                    in_progress: false,
                    progress: 0.0,
                    locked_reason: None,
                }],
                ..Default::default()
            };
            assert!(kit_card_sells(&card, GuiAction::UpgradeSquadCommander(up)), "{} {stem}", kit.sbps);
            assert!(!kit_card_sells(&KitCard::default(), GuiAction::UpgradeSquadCommander(up)));
        }
    }
    assert!(pairs >= 8, "{pairs}");
}
