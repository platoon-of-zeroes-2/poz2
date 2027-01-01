//! Every building's and structure's card against the game's own `ui_position`s (#175).
//!
//! `live_every_building_card_is_where_the_game_puts_it` also writes the comparison, tile by tile,
//! to `building-cards.json` in `POZ2_PARITY_DIR` when that is set. Keep that folder outside the
//! repository: the report holds the game's numbers.

use super::card_cells::{card_building, cell_slot, column_rank, in_upgrade_column, trained_squad, upgrade_stem};
use super::card_cells_tests::{Place, UNITS_WITHOUT_A_CELL, show};
use super::card_table::{CardTable, card_owners};
use super::*;
use crate::gui::bunker_card_tests::{building_selected, bunker, hud_app, laid_out, stand, world};
use poz2_sim::SimWorld;
use std::collections::{BTreeMap, BTreeSet};

const ARMIES: [Faction; 5] = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];

/// The upgrades of the column that a card does not show, and why. Whatever else is missing is a
/// mistake.
const NOT_ON_THE_CARD: [(&str, &str); 6] = [
    ("battle_phase_3_mp", "one phase at a time: it takes the first one's place"),
    ("battle_phase_4_mp", "one phase at a time: it takes the first one's place"),
    ("advanced_assembly_research_repair_mp", "comes with the Advanced Emplacements commander"),
    ("forward_assembly_fhq", "comes with a commander POZ2 does not have the observation post of"),
    ("improved_fortifcation_squad", "comes with the Advanced Emplacements commander"),
    ("bunker_mg_dhsk38_addition_mp", "the DShK nest is built with its gun"),
];

/// A tile POZ2 has in the command grid on another building's card than retail, by decision: the
/// US Forces posts are activated at the headquarters, and the Company Command Post is raised from
/// the Platoon Command Post.
const RESEARCH_ELSEWHERE: [&str; 4] = [
    "lieutenant_dispatched_upgrade_mp",
    "captain_dispatched_upgrade_mp",
    "major_dispatched_upgrade_mp",
    "tech_structure_2_mp",
];

/// The tiles in the upgrade column, first to last.
fn column(app: &mut App) -> Vec<GuiAction> {
    let world = app.world_mut();
    let holder = world.query_filtered::<Entity, With<SpecialUpgradeColumn>>().single(world).unwrap();
    let kids = world.get::<Children>(holder).unwrap();
    let shown = kids.iter().filter(|tile| laid_out(world, *tile));
    shown.filter_map(|tile| world.get::<GuiAction>(tile).copied()).collect()
}

/// One tile of one card, and where the game wants it.
struct Tile {
    army: Faction,
    owner: &'static str,
    stem: String,
    /// Retail's `ui_position`.
    retail: Option<u8>,
    /// Where it is: a grid cell, or the place in the column.
    here: String,
    problem: Option<String>,
}

/// The base buildings and the structures with upgrades of `army`, and what selects them.
fn cards(army: Faction, w: &mut SimWorld) -> Vec<(&'static str, PlayerControlState)> {
    let mut out = Vec::new();
    for kind in [
        BuildingKind::Hq,
        BuildingKind::Barracks,
        BuildingKind::SupportDepot,
        BuildingKind::MotorPool,
        BuildingKind::TankDepot,
    ] {
        let Some(owner) = card_building(army, kind).filter(|o| out.iter().all(|(seen, _)| seen != o)) else { continue };
        out.push((owner, building_selected(stand(w, kind))));
    }
    let mut structure = |owner: &'static str, kind: FieldDefenseKind| {
        let id = bunker(w);
        let d = w.field_defenses.iter_mut().find(|d| d.id == id).unwrap();
        d.kind = kind;
        out.push((owner, PlayerControlState { selected_defense: Some(id), ..Default::default() }));
    };
    match army {
        Faction::Wehrmacht => structure("bunker_mp", FieldDefenseKind::Bunker),
        Faction::Okw => structure("bunker_westgerman_mp", FieldDefenseKind::Bunker),
        Faction::UsForces => {
            structure("fighting_position_mp", FieldDefenseKind::Bunker);
            out.push(("fighting_position_riflemen_mp", riflemens_position(w)));
        }
        Faction::British => {
            structure("brit_3_inch_mortar_emplacement_commander_mp", FieldDefenseKind::MortarPit);
            structure("brit_bofors_40mm_autocannon_mp", FieldDefenseKind::Bofors);
            out.push(("brit_forward_hq_mp", forward_assembly(w)));
        }
        Faction::Soviet => {}
    }
    out
}

/// The fighting position Riflemen dig when their commander lets them.
fn riflemens_position(w: &mut SimWorld) -> PlayerControlState {
    let unlock = "attrib/commander_ability/aef/commander/passive/riflemen_defensive_buildings.rgd";
    w.players[0].doctrine_unlocks.insert(unlock.into());
    w.players[0].command_points = 20;
    w.players[0].resources.manpower = 5000.0;
    let men = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let ebp = "fighting_position_riflemen_mp".into();
    w.apply_commands(0, &[SimCommand::BuildRetailConstruction { squad_id: men, ebp, x: -60.0, z: 10.0, yaw: 0.0 }]);
    let d = w.field_defenses.last_mut().unwrap();
    (d.build_progress, d.hp) = (1.0, d.max_hp);
    PlayerControlState { selected_defense: Some(d.id), ..Default::default() }
}

fn forward_assembly(w: &mut SimWorld) -> PlayerControlState {
    w.players[0].unlocked_platoon_post = true;
    let sappers = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let order =
        SimCommand::BuildRetailConstruction { squad_id: sappers, ebp: "brit_forward_hq_mp".into(), x: -60.0, z: 10.0, yaw: 0.0 };
    w.apply_commands(0, &[order]);
    let d = w.field_defenses.last_mut().unwrap();
    (d.build_progress, d.hp) = (1.0, d.max_hp);
    let id = d.id;
    assert!(w.is_forward_assembly(id));
    PlayerControlState { selected_defense: Some(id), ..Default::default() }
}

/// Every tile of every card the client draws, held against `table`.
fn compare(table: &CardTable) -> Vec<Tile> {
    let mut out = Vec::new();
    for army in ARMIES {
        let mut w = world(army);
        let cards = cards(army, &mut w);
        let mut app = hud_app(&w, PlayerControlState::default());
        for (owner, ctrl) in cards {
            let mut add = |stem: &str, retail: Option<u8>, here: String, problem: Option<String>| {
                out.push(Tile { army, owner, stem: stem.to_string(), retail, here, problem });
            };
            let grid: Vec<(GuiAction, usize)> = show(&mut app, ctrl)
                .iter()
                .filter_map(|t| match t.place {
                    Place::Grid(slot) => Some((t.action, slot)),
                    Place::Column => None,
                })
                .collect();
            let mut units = BTreeSet::new();
            for (action, slot) in grid {
                let here = format!("{}{}", slot / 4 + 1, slot % 4 + 1);
                let (stem, rows) = if let Some(squad) = trained_squad(&w, army, action) {
                    units.insert(squad.clone());
                    (squad, &table.production)
                } else if let Some(stem) = upgrade_stem(army, action) {
                    (stem.to_string(), &table.grid_research)
                } else {
                    continue;
                };
                let retail = CardTable::cell(rows, owner, &stem);
                let on_it = retail.and_then(|cell| cell_slot(cell.into())) == Some(slot);
                let known = RESEARCH_ELSEWHERE.contains(&stem.as_str()) || UNITS_WITHOUT_A_CELL.contains(&stem.as_str());
                add(&stem, retail, here, (!on_it && !known).then(|| "not on its cell".to_string()));
            }
            let tiles = column(&mut app);
            let mut ranks = Vec::new();
            for (i, action) in tiles.iter().enumerate() {
                let stem = upgrade_stem(army, *action).unwrap_or_else(|| panic!("{owner}: {action:?} in the column"));
                let retail = CardTable::cell(&table.column, owner, stem);
                let rank = column_rank(table, army, *action);
                let problem = match retail {
                    None => Some("not in its column".to_string()),
                    Some(_) if ranks.last().is_some_and(|before| *before > rank) => Some("out of order".to_string()),
                    Some(_) => None,
                };
                ranks.push(rank);
                add(stem, retail, format!("column {}", i + 1), problem);
            }
            let shown: BTreeSet<&str> = tiles.iter().filter_map(|a| upgrade_stem(army, *a)).collect();
            for (_, stem, cell) in table.column.iter().filter(|r| r.0 == owner && !shown.contains(r.1.as_str())) {
                let why = NOT_ON_THE_CARD.iter().find(|(s, _)| s == stem);
                let here = why.map_or("nowhere".to_string(), |(_, why)| format!("not shown: {why}"));
                add(stem, Some(*cell), here, why.is_none().then(|| "missing".to_string()));
            }
        }
    }
    out
}

fn report(tiles: &[Tile]) {
    let Some(dir) = std::env::var_os("POZ2_PARITY_DIR") else { return };
    let rows: Vec<serde_json::Value> = tiles
        .iter()
        .map(|t| {
            serde_json::json!({
                "army": t.army.code(), "building": t.owner, "blueprint": t.stem,
                "retail_ui_position": t.retail, "poz2": t.here, "problem": t.problem,
            })
        })
        .collect();
    let path = std::path::Path::new(&dir).join("building-cards.json");
    std::fs::write(path, serde_json::to_string_pretty(&rows).unwrap()).unwrap();
}

fn check(table: &CardTable) -> Vec<Tile> {
    let tiles = compare(table);
    let problems: Vec<String> = tiles
        .iter()
        .filter_map(|t| {
            let problem = t.problem.as_ref()?;
            Some(format!("{:?} {}: {} is {problem} (retail {:?}, here {})", t.army, t.owner, t.stem, t.retail, t.here))
        })
        .collect();
    report(&tiles);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    tiles
}

/// Without the game: the built-in table is what the cards go by.
#[test]
fn every_building_card_follows_the_table() {
    let tiles = check(&CardTable::offline());
    let owners: BTreeSet<&str> = tiles.iter().map(|t| t.owner).collect();
    // The Soviet DShK nest has nothing left to sell.
    let mut all: BTreeSet<&str> = card_owners().collect();
    all.remove("dshk_38_commander_machine_gun_nest_mp");
    assert_eq!(owners, all, "every card was looked at");
    assert!(tiles.len() > 90, "{}", tiles.len());
}

#[test]
fn live_every_building_card_is_where_the_game_puts_it() {
    let Some(vfs) = installed() else { return };
    check(&CardTable::read(&vfs));
}

fn installed() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    Some(poz2_vfs::Vfs::mount(&dir, "english").expect("mount CoH2"))
}

/// The order of the cards that had it wrong, by name.
#[test]
fn the_upgrade_columns_are_in_retails_order() {
    let tiles = compare(&CardTable::offline());
    let mut columns: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for t in tiles.iter().filter(|t| t.here.starts_with("column")) {
        columns.entry(t.owner).or_default().push(&t.stem);
    }
    assert_eq!(columns["hq_mp"], ["hq_healing_aura_mp", "hq_grenade_package_mp"]);
    assert_eq!(columns["german_hq_mp"], ["battle_phase_2_mp"]);
    assert_eq!(columns["rifle_command_mp"], ["rifle_command_grenade_mp", "weapon_rack_upgrade_mp"]);
    assert_eq!(
        columns["heavy_armor_support_mp"],
        ["battle_group_mechanized_mp", "medic_healing_mp", "retreat_point_unlock_upgrade"]
    );
    assert_eq!(
        columns["british_hq_truck_mp"],
        ["weapon_rack_unlock_mp", "tommy_mills_bomb_mp", "tommy_increased_squad_size_mp"]
    );
}

/// A table that says otherwise moves the tiles: into another order, and into the grid.
#[test]
fn the_tiles_go_where_the_table_says() {
    let [medics, grenades] = [TechUpgrade::FieldMedics, TechUpgrade::Molotov].map(GuiAction::ResearchTech);
    let mut table = CardTable::offline();
    let rank = |table: &CardTable, action| column_rank(table, Faction::Soviet, action);
    assert!(rank(&table, medics) < rank(&table, grenades) && in_upgrade_column(grenades));
    table.column.iter_mut().find(|r| r.1 == "hq_grenade_package_mp").unwrap().2 = 0;
    assert!(rank(&table, grenades) < rank(&table, medics));
    assert!(!table.in_grid("hq_grenade_package_mp"));
    table.grid_research.push(("hq_mp".into(), "hq_grenade_package_mp".into(), 21));
    assert!(table.in_grid("hq_grenade_package_mp"));
}

/// A balance mod with other files for the two Soviet headquarters upgrades: each has the other's
/// position, and the table and the squads' kits are read from the mod's files.
#[test]
fn live_a_mod_that_moves_an_upgrade_moves_its_tile() {
    let Some(mut vfs) = installed() else { return };
    let plain = CardTable::read(&vfs);
    let dir = std::env::temp_dir().join(format!("poz2-card-table-{}", std::process::id()));
    let folder = dir.join("attrib/upgrade/soviet/research");
    std::fs::create_dir_all(&folder).unwrap();
    let paths = ["hq_healing_aura_mp", "hq_grenade_package_mp"].map(|s| format!("{s}.rgd"));
    for (from, to) in [(0, 1), (1, 0)] {
        let bytes = vfs.read(&format!("attrib/upgrade/soviet/research/{}", paths[from])).unwrap();
        std::fs::write(folder.join(&paths[to]), bytes).unwrap();
    }
    assert!(!vfs.is_overlaid());
    assert_eq!(vfs.mount_loose_dir(&dir), 2);
    assert!(vfs.is_overlaid());
    let modded = CardTable::read(&vfs);
    std::fs::remove_dir_all(&dir).unwrap();
    let at = |t: &CardTable, stem| CardTable::cell(&t.column, "hq_mp", stem);
    for (a, b) in [("hq_healing_aura_mp", "hq_grenade_package_mp"), ("hq_grenade_package_mp", "hq_healing_aura_mp")] {
        assert!(at(&plain, a).is_some());
        assert_eq!(at(&modded, a), at(&plain, b), "{a}");
    }
    let [medics, grenades] = [TechUpgrade::FieldMedics, TechUpgrade::Molotov].map(GuiAction::ResearchTech);
    let rank = |action| column_rank(&modded, Faction::Soviet, action);
    assert!(rank(grenades) < rank(medics));
    assert_eq!(modded.production, plain.production);
}
