//! Tests of [`super::card_cells`]: the generated table against the game files, and every army's
//! cards against that table.

use crate::ui_button::Button;
use super::*;
use super::card_cells::*;
use super::retail_card_cells as table;
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::BTreeSet;

/// The game's attribute files, when the game is installed.
struct Archive(poz2_vfs::Vfs);

/// One generated table: its name, its doc comment, its row type and its rows.
type Generated = (&'static str, &'static str, &'static str, Vec<String>);

impl Archive {
    fn open() -> Option<Self> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Some(Self(poz2_vfs::Vfs::mount(&dir, "english").expect("mount CoH2")))
    }

    /// The blueprint `stem` of `kind` (`ebps`, `sbps`, `upgrade`, `abilities`, `construction_menu`).
    fn blueprint(&self, kind: &str, stem: &str) -> Option<RgdTable> {
        let (dir, file) = (format!("/{kind}/"), format!("/{stem}.rgd"));
        let found = self.0.find(&file).into_iter().map(|e| e.vfs_path.clone());
        let path = found.filter(|p| p.contains(&dir) && p.ends_with(&file) && !p.contains("/pm/")).min()?;
        Some(poz2_rgd::RgdFile::parse(&self.0.read(&path).expect(stem)).expect(stem).root)
    }

    /// `(ui_group, ui_position)` of an upgrade.
    fn upgrade(&self, stem: &str) -> Option<(String, i32)> {
        let root = self.blueprint("upgrade", stem)?;
        let field = |name| root.get_path(&["upgrade_bag", name]);
        Some((field("ui_group")?.as_str()?.to_string(), field("ui_position")?.as_i32()?))
    }

    /// Every table of `retail_card_cells.rs`, from the files.
    fn tables(&self) -> Vec<Generated> {
        let grid = |cell: i32| (1..=3).contains(&(cell / 10)) && (1..=4).contains(&(cell % 10));
        let (mut production, mut researches) = (Vec::new(), Vec::new());
        for building in card_buildings() {
            let root = self.blueprint("ebps", building).expect(building);
            for item in children(root.get_path(&["spawner_ext", "spawn_items"])) {
                let (Some(squad), Some(cell)) = (text(item, "squad"), number(item, "ui_position")) else { continue };
                let row = format!("(\"{building}\", \"{squad}\", ");
                if grid(cell) && !production.iter().any(|r: &String| r.starts_with(&row)) {
                    production.push(format!("{row}{cell})"));
                }
            }
            for value in values(root.get_path(&["upgrade_ext", "standard_upgrades"])) {
                let Some(stem) = value.as_str().map(stem).filter(|s| !s.is_empty()) else { continue };
                match self.upgrade(stem) {
                    Some((group, cell)) if group == "command_panel" => {
                        researches.push(format!("(\"{building}\", \"{stem}\", {cell})"));
                    }
                    _ => {}
                }
            }
        }
        let (mut menus, mut buildings) = (Vec::new(), Vec::new());
        for builder in builders() {
            let root = self.blueprint("sbps", &builder).expect(&builder);
            let groups = children(root.get_path(&["squad_engineer_ext", "construction_groups"]));
            for group in groups {
                let Some(menu) = text(group, "construction_menu") else { continue };
                let button = self.blueprint("construction_menu", menu).expect(menu);
                let cell = button.get_path(&["construction_menu_bag", "ui_position"]).and_then(RgdValue::as_i32).unwrap();
                menus.push(format!("(\"{builder}\", \"{menu}\", {cell})"));
                for item in children(group.get("construction_items")) {
                    let (Some(ebp), Some(cell)) = (text(item, "ebp"), number(item, "ui_position")) else { continue };
                    if menu == BASE_STRUCTURES && grid(cell) {
                        buildings.push(format!("(\"{builder}\", \"{ebp}\", {cell})"));
                    }
                }
            }
        }
        let ability = |stem: &str| {
            let root = self.blueprint("abilities", stem).expect(stem);
            let cell = root.get_path(&["ability_bag", "ui_position"]).and_then(RgdValue::as_i32).unwrap();
            format!("(\"{stem}\", {cell})")
        };
        let abilities = structure_ability_stems().map(ability).collect();
        let row3 = "(&str, &str, u8)";
        vec![
            ("PRODUCTION_CELLS", "`(building, squad, cell)` of `spawner_ext/spawn_items`.", row3, production),
            ("GRID_RESEARCH_CELLS", "`(building, upgrade, cell)` of the building upgrades retail puts in the command grid.\n/// Every other one sits in the upgrade column.", row3, researches),
            ("MENU_CELLS", "`(builder, construction menu, cell of its button)`.", row3, menus),
            ("BASE_STRUCTURE_CELLS", "`(builder, building, cell)` of the base structures menu.", row3, buildings),
            ("STRUCTURE_ABILITY_CELLS", "`(ability, cell)` of the orders a structure gives.", "(&str, u8)", abilities),
        ]
    }

    fn module(&self) -> String {
        let mut out = String::from(
            "//! Retail command-card cells (`ui_position`: row times ten plus column), read from the game's\n\
             //! attribute files.\n\
             //!\n\
             //! Generated. To write it again:\n\
             //! `cargo test -p poz2-render write_the_retail_card_cells -- --ignored`\n\
             //! `live_the_cell_table_is_the_games` compares it with an installed game.\n",
        );
        for (name, doc, row, rows) in self.tables() {
            out += &format!("\n/// {doc}\npub const {name}: &[{row}] = &[\n");
            for r in rows {
                out += &format!("    {r},\n");
            }
            out += "];\n";
        }
        out
    }
}

fn children(value: Option<&RgdValue>) -> impl Iterator<Item = &RgdTable> {
    values(value).filter_map(RgdValue::as_table)
}

fn values(value: Option<&RgdValue>) -> impl Iterator<Item = &RgdValue> {
    value.and_then(RgdValue::as_table).into_iter().flat_map(|t| t.entries.iter().map(|e| &e.value))
}

fn stem(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path).trim_end_matches(".rgd")
}

fn text<'a>(t: &'a RgdTable, key: &str) -> Option<&'a str> {
    t.get(key)?.as_str().map(stem).filter(|s| !s.is_empty())
}

fn number(t: &RgdTable, key: &str) -> Option<i32> {
    t.get(key)?.as_i32()
}

/// Every base building with a production card.
fn card_buildings() -> BTreeSet<&'static str> {
    ARMIES
        .into_iter()
        .flat_map(|f| CARD_BUILDINGS.into_iter().filter_map(move |k| poz2_sim::building_marker_ebp(f, k)))
        .collect()
}

/// Every squad with a construction menu.
fn builders() -> BTreeSet<String> {
    poz2_sim::offline_retail_constructions().iter().map(|r| r.builder_sbps.clone()).collect()
}

const ARMIES: [Faction; 5] = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];
const CARD_BUILDINGS: [BuildingKind; 5] = [
    BuildingKind::Hq,
    BuildingKind::Barracks,
    BuildingKind::SupportDepot,
    BuildingKind::MotorPool,
    BuildingKind::TankDepot,
];

fn table_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gui/retail_card_cells.rs")
}

/// Writes `retail_card_cells.rs` from the installed game.
#[test]
#[ignore = "rewrites a source file"]
fn write_the_retail_card_cells() {
    let archive = Archive::open().expect("needs the game");
    std::fs::write(table_path(), archive.module()).expect("write the table");
}

#[test]
fn live_the_cell_table_is_the_games() {
    let Some(archive) = Archive::open() else { return };
    assert_eq!(std::fs::read_to_string(table_path()).unwrap(), archive.module());
}

// ---- The live cards ------------------------------------------------------------------

/// Where a tile of the live card is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Place {
    Grid(usize),
    /// The upgrade column left of the grid.
    Column,
}

/// A tile the live card shows.
#[derive(Debug, Clone)]
pub(super) struct Shown {
    pub action: GuiAction,
    pub place: Place,
    /// The key drawn on it, empty for none.
    pub key: String,
}

/// Every tile of the card and of the upgrade column that `app` shows.
pub(super) fn shown(app: &mut App) -> Vec<Shown> {
    let world = app.world_mut();
    let mut tiles = world.query_filtered::<(Entity, &GuiAction, &Node, &Children, &ChildOf), With<Button>>();
    tiles
        .iter(world)
        .filter(|(e, ..)| bunker_card_tests::laid_out(world, *e))
        .filter_map(|(_, action, node, kids, parent)| {
            let holder = world.entity(parent.parent());
            let place = if holder.contains::<SpecialUpgradeColumn>() || holder.contains::<HqSideUpgradeSlot>() {
                Place::Column
            } else if holder.contains::<CellLayer>() || holder.contains::<FixedCardLayer>() {
                let at = |s: &usize| {
                    let (x, y) = fixed_card_slot_origin(*s);
                    (node.left, node.top) == (Val::Px(x), Val::Px(y))
                };
                Place::Grid((0..12).find(at).unwrap_or_else(|| panic!("{action:?} is off the grid")))
            } else {
                return None;
            };
            let key = kids.iter().find(|k| world.get::<TileHotkeyText>(*k).is_some());
            let key = key.and_then(|k| world.get::<Text>(k)).map(|t| t.0.clone()).unwrap_or_default();
            Some(Shown { action: *action, place, key })
        })
        .collect()
}

/// No two tiles on one place of the grid, and no key on two tiles.
fn clashes(tiles: &[Shown]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, a) in tiles.iter().enumerate() {
        for b in &tiles[i + 1..] {
            if (a.place == b.place && a.place != Place::Column) || (!a.key.is_empty() && a.key == b.key) {
                out.push(format!("{a:?} and {b:?}"));
            }
        }
    }
    out
}

/// A finished base building of every kind `w`'s player 0 can have.
fn full_base(w: &mut poz2_sim::SimWorld) -> Vec<(BuildingKind, u32)> {
    let faction = w.players[0].faction;
    let kinds = CARD_BUILDINGS.into_iter().filter(|k| *k == BuildingKind::Hq || poz2_sim::faction_builds(faction, *k));
    kinds.map(|k| (k, bunker_card_tests::stand(w, k))).collect()
}

/// One commander for each different set of unlocks it brings, and none.
fn commander_picks(faction: Faction) -> Vec<Option<u32>> {
    let mut seen = BTreeSet::new();
    let roster = faction.commander_roster();
    let picks = roster.iter().filter(|c| {
        seen.insert(c.doctrine().iter().map(|row| row.upgrade.to_string()).collect::<BTreeSet<_>>())
    });
    std::iter::once(None).chain(picks.map(|c| Some(c.server_id))).collect()
}

fn pick(w: &mut poz2_sim::SimWorld, commander: Option<u32>) {
    w.players[0].command_points = 20;
    let Some(server_id) = commander else { return };
    w.set_player_retail_commanders(0, [Some(server_id), None, None]);
    w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id }]);
    let rows: Vec<String> =
        w.active_retail_commander(0).unwrap().doctrine().iter().map(|r| r.rgd_path.to_string()).collect();
    w.players[0].doctrine_unlocks.extend(rows);
}

/// Show `ctrl` on the card of `app`.
pub(super) fn show(app: &mut App, ctrl: PlayerControlState) -> Vec<Shown> {
    app.insert_resource(ctrl);
    app.update();
    app.update();
    shown(app)
}

/// Units the game files list with cell 0, or not on this building at all: a blank cell has them.
const UNITS_WITHOUT_A_CELL: [&str; 3] =
    ["king_tiger_squad_mp", "panzer_iv_ausf_j_ostheer_mp", "panzer_iv_command_squad_mp"];

/// #95: on every production card of every army, under every commander, each unit stands on its
/// retail cell or, where two share one, the one it lost to does.
#[test]
fn every_production_tile_stands_on_its_retail_cell() {
    let (mut on_cell, mut without, mut lost) = (0usize, BTreeSet::new(), BTreeSet::new());
    for faction in ARMIES {
        for commander in commander_picks(faction) {
            let mut w = bunker_card_tests::world(faction);
            let homes = full_base(&mut w);
            pick(&mut w, commander);
            let mut app = bunker_card_tests::hud_app(&w, PlayerControlState::default());
            for (kind, id) in homes {
                let tiles = show(&mut app, bunker_card_tests::building_selected(id));
                assert!(clashes(&tiles).is_empty(), "{faction:?} {kind:?} {commander:?}: {:?}", clashes(&tiles));
                let building = card_building(faction, kind).unwrap();
                let cell = |stem: &str| {
                    let row = table::PRODUCTION_CELLS.iter().find(|r| r.0 == building && r.1 == stem);
                    row.map(|r| cell_slot(r.2.into()).unwrap())
                };
                let units: Vec<(String, usize)> = tiles
                    .iter()
                    .filter_map(|t| {
                        let Place::Grid(slot) = t.place else { return None };
                        Some((trained_squad(&w, faction, t.action)?, slot))
                    })
                    .collect();
                for (squad, slot) in &units {
                    match cell(squad) {
                        None => {
                            without.insert(squad.clone());
                        }
                        Some(cell) if cell == *slot => on_cell += 1,
                        Some(want) => {
                            let owner = units.iter().find(|(s, at)| at == &want && cell(s) == Some(want));
                            let owner = owner.unwrap_or_else(|| panic!("{squad} left its cell {want} blank"));
                            lost.insert((squad.clone(), owner.0.clone()));
                        }
                    }
                }
            }
        }
    }
    assert!(on_cell > 500, "{on_cell}");
    assert_eq!(without.iter().map(String::as_str).collect::<Vec<_>>(), UNITS_WITHOUT_A_CELL);
    // Cells are shared in the files, but no commander opens two units of one cell.
    assert!(lost.is_empty(), "{lost:?}");
}

/// Every squad with a construction menu, wearing its own kit, with its tiles in both menus.
fn build_cards(mut each: impl FnMut(&poz2_sim::SimWorld, SquadId, CommandGridMode, Vec<Vec<Shown>>)) {
    for faction in ARMIES {
        for commander in commander_picks(faction) {
            let mut w = bunker_card_tests::world(faction);
            full_base(&mut w);
            let kits: Vec<String> = builders()
                .into_iter()
                .filter(|b| poz2_sim::offline_squad_kits().get(b).is_some_and(|kit| kit.faction == faction.code()))
                .collect();
            let squads: Vec<SquadId> = kits.iter().filter_map(|b| wearing(&mut w, b)).collect();
            assert_eq!(squads.len(), kits.len(), "{faction:?}");
            pick(&mut w, commander);
            let mut app = bunker_card_tests::hud_app(&w, PlayerControlState::default());
            for id in squads {
                for (submenu, mode) in [
                    (BuildSubmenu::Primary, CommandGridMode::PrimaryBuild),
                    (BuildSubmenu::Secondary, CommandGridMode::SecondaryBuild),
                ] {
                    let ctrl = |page| {
                        let mut c =
                            PlayerControlState { build_submenu: submenu, build_menu_page: page, ..Default::default() };
                        c.selected.insert(id);
                        c
                    };
                    let mut pages = vec![show(&mut app, ctrl(0))];
                    let more = pages[0].iter().any(|t| t.action == GuiAction::BuildMenuPage);
                    pages.extend((1..4).take_while(|_| more).map_while(|page| {
                        let tiles = show(&mut app, ctrl(page));
                        (app.world().resource::<PlayerControlState>().build_menu_page == page).then_some(tiles)
                    }));
                    let open = app.world().resource::<PlayerControlState>().build_submenu == submenu;
                    if open && pages[0].iter().any(|t| t.action == GuiAction::CloseBuildSubmenu) {
                        each(&w, id, mode, pages);
                    }
                }
            }
        }
    }
}

/// A squad of player 0 with the blueprint `sbps`: as its army raises it, else infantry in its kit.
fn wearing(w: &mut poz2_sim::SimWorld, sbps: &str) -> Option<SquadId> {
    let faction = w.players[0].faction;
    if let Some(unit) = poz2_sim::roster_unit(sbps).filter(|unit| unit.faction == faction) {
        let blueprint = w.stats.roster_blueprint(unit);
        return w.spawn_blueprint(0, blueprint);
    }
    let trained = |role: &SquadRole| w.stats.get_for_faction(faction, *role).retail_squad == sbps;
    let role = PRODUCTION_ROLE_ORDER.into_iter().find(trained).unwrap_or(SquadRole::LineInfantry);
    let id = w.spawn_squad(0, role)?;
    let sq = w.squads.get_mut(&id)?;
    sq.retail_squad = sbps.to_string();
    sq.vet_level = 3;
    Some(id)
}

/// What stands off its retail cell in the construction menus. The first two share their cell
/// with a howitzer. The Riflemen's sandbags have cell 0 in retail, which is none: they fill a
/// blank one.
const CONSTRUCTIONS_OFF_THEIR_CELL: [&str; 4] = [
    "combat_engineer_squad_mp: tanktrap to m1931_203mm_b-4_howitzer_artillery_commander_mp",
    "combat_engineer_squad_mp: tanktrap to m1937_152mm_ml_20_artillery_mp",
    "riflemen_cavalry_squad_mp: BuildDefense(Sandbags) has no cell",
    "riflemen_squad_mp: BuildDefense(Sandbags) has no cell",
];

/// #95: in both construction menus of every builder of every army, under every commander, each
/// entry stands on its retail cell, or the entry that shares the cell does. Base structures and
/// field defenses keep to their own menus.
#[test]
fn every_construction_stands_on_its_retail_cell() {
    let (mut on_cell, mut lost) = (0usize, BTreeSet::new());
    build_cards(|w, id, mode, pages| {
        let faction = w.players[0].faction;
        let builder = w.squads[&id].retail_squad.clone();
        let mut ctrl = PlayerControlState::default();
        ctrl.selected.insert(id);
        let cells = CardCells::of(w, 0, &ctrl, mode);
        for (n, tiles) in pages.iter().enumerate() {
            let what = format!("{builder} {mode:?} page {n}");
            assert!(clashes(tiles).is_empty(), "{what}: {:?}", clashes(tiles));
            for t in tiles {
                let Place::Grid(slot) = t.place else { panic!("{what}: {t:?} is off the grid") };
                match t.action {
                    GuiAction::CloseBuildSubmenu => assert_eq!((slot, t.key.as_str()), (11, "Esc")),
                    GuiAction::BuildMenuPage => assert_eq!(slot, BUILD_MENU_PAGE_SLOT),
                    // Retail has no second headquarters to build.
                    GuiAction::BuildStructure(BuildingKind::Hq) => {}
                    GuiAction::BuildStructure(kind) => {
                        assert_eq!(mode, CommandGridMode::PrimaryBuild, "{what}");
                        let ebp = poz2_sim::building_marker_ebp(faction, kind).unwrap();
                        let row = table::BASE_STRUCTURE_CELLS.iter().find(|r| r.0 == builder && r.1 == ebp);
                        let row = row.unwrap_or_else(|| panic!("{what}: {ebp} is no base structure"));
                        assert_eq!(Some(slot), cell_slot(row.2.into()), "{what}: {ebp}");
                        on_cell += 1;
                    }
                    action => {
                        let wish = cells.wish(action).unwrap_or_else(|| panic!("{what}: {action:?} is on both menus"));
                        let Some(want) = wish.slot else {
                            lost.insert(format!("{builder}: {action:?} has no cell"));
                            continue;
                        };
                        if want == slot {
                            on_cell += 1;
                            continue;
                        }
                        let rival = pages.iter().flatten().find(|r| r.place == Place::Grid(want));
                        let rival = rival.unwrap_or_else(|| panic!("{what}: {:?} left cell {want} blank", wish.rank));
                        let owner = cells.wish(rival.action).map(|w| w.rank.stem).unwrap_or_default();
                        lost.insert(format!("{builder}: {} to {owner}", wish.rank.stem));
                    }
                }
            }
        }
    });
    assert!(on_cell > 900, "{on_cell}");
    assert_eq!(lost.iter().map(String::as_str).collect::<Vec<_>>(), CONSTRUCTIONS_OFF_THEIR_CELL);
}

/// Every squad of `faction` with a card of its own, on one battlefield.
fn every_squad(w: &mut poz2_sim::SimWorld) -> Vec<(String, SquadId)> {
    let code = w.players[0].faction.code();
    w.players[0].popcap_max = 10_000;
    w.players[0].resources.manpower = 1_000_000.0;
    let kits = poz2_sim::offline_squad_kits();
    let mine = kits.values().filter(|kit| kit.faction == code).map(|kit| kit.sbps.clone());
    mine.filter_map(|sbps| wearing(w, &sbps).map(|id| (sbps, id))).collect()
}

/// #95: under every commander, each ability of every squad stands on its retail cell or yields it
/// to what stands there.
#[test]
fn every_ability_stands_on_its_retail_cell() {
    let (mut on_cell, mut lost) = (0usize, BTreeSet::new());
    for faction in ARMIES {
        for commander in commander_picks(faction) {
            let mut w = bunker_card_tests::world(faction);
            let squads = every_squad(&mut w);
            pick(&mut w, commander);
            for (sbps, id) in &squads {
                let mut ctrl = PlayerControlState::default();
                ctrl.selected.insert(*id);
                let kit = KitCard::of(&w, 0, &ctrl);
                let plan = fixed_card_plan(&w, 0, &ctrl, &kit);
                for (slot, tile) in plan.iter().enumerate() {
                    let Some(GuiAction::ActivateKitAbility(i)) = tile.map(|t| t.action) else { continue };
                    let spec = &kit.abilities[i].view.spec;
                    let want = cell_slot(spec.ui_pos_raw);
                    if want == Some(slot) {
                        on_cell += 1;
                        continue;
                    }
                    let owner = want.map(|want| {
                        plan[want].unwrap_or_else(|| panic!("{sbps}: {} left its cell blank", spec.stem)).action
                    });
                    lost.insert(format!("{sbps}: {} to {owner:?}", spec.stem));
                }
            }
        }
    }
    assert!(on_cell > 1000, "{on_cell}");
    assert_eq!(
        lost.iter().map(String::as_str).collect::<Vec<_>>(),
        ["conscript_squad_mp: soviet_conscript_repair_ability_mp to Some(OpenSecondaryBuild)"],
        "retail has no room for both either: the menu stays put"
    );
}

/// #126: no key is on two tiles, on the card of any squad of any army, in any layout, and none
/// is a key that moves the camera. Two layouts have a key on every order; Classic has one on
/// those with a letter of their own.
#[test]
fn no_squad_card_shows_one_key_twice_in_any_layout() {
    use crate::keybinds::{HotkeyPreset, KeyAction, KeybindConfig, preset_bindings};
    let mut keys = 0usize;
    for faction in ARMIES {
        let mut w = bunker_card_tests::world(faction);
        let squads = every_squad(&mut w);
        pick(&mut w, commander_picks(faction)[1]);
        let mut app = bunker_card_tests::hud_app(&w, PlayerControlState::default());
        for preset in HotkeyPreset::ALL {
            app.insert_resource(KeybindConfig { bindings: preset_bindings(preset), preset, ..Default::default() });
            let config = app.world().resource::<KeybindConfig>().clone();
            let pans: Vec<String> =
                KeyAction::ALL.into_iter().filter(|a| a.is_camera_pan()).map(|a| config.label(a)).collect();
            for (sbps, id) in &squads {
                let mut ctrl = PlayerControlState::default();
                ctrl.selected.insert(*id);
                let tiles = show(&mut app, ctrl);
                assert!(clashes(&tiles).is_empty(), "{preset:?} {sbps}: {:?}", clashes(&tiles));
                assert!(tiles.iter().all(|t| !pans.contains(&t.key)), "{preset:?} {sbps}: {tiles:?}");
                keys += tiles.iter().filter(|t| !t.key.is_empty()).count();
                let orders = [GuiAction::AttackMove, GuiAction::Stop, GuiAction::Retreat, GuiAction::Reinforce];
                for t in tiles.iter().filter(|t| orders.contains(&t.action)) {
                    assert!(!t.key.is_empty(), "{preset:?} {sbps}: {t:?} has no key");
                }
                for t in tiles.iter().filter(|t| t.action == GuiAction::ReverseMove) {
                    // In WASD Camera a crew's gun has Retreat there, as every infantry card does.
                    let retreats = tiles.iter().any(|t| t.action == GuiAction::Retreat && t.key == "U");
                    assert!(t.key == "U" || retreats && !t.key.is_empty(), "{preset:?} {sbps}: {t:?}");
                }
            }
        }
    }
    assert!(keys > 2000, "{keys}");
}

/// The abilities of `kit` that need an upgrade the squad itself can carry, with that upgrade.
fn waiting_abilities(kit: &poz2_sim::RetailSquadKit) -> Vec<(String, String)> {
    let buttons = kit.abilities.iter().filter(|a| !a.is_passive);
    buttons
        .flat_map(|a| a.gates.iter().filter_map(|g| Some((a.stem.clone(), g.strip_prefix("squad:")?.to_string()))))
        .filter(|(_, upgrade)| kit.upgrade(upgrade).is_some())
        .collect()
}

/// #94: the Wire Cutters come with the minesweeper, so the engineers that have them (all but the
/// British, whose Sappers have none) show them only once they carry one; the same goes for every
/// ability that waits for an upgrade of the squad's own. What waits for research or a commander
/// shows as it did, greyed.
#[test]
fn an_ability_that_comes_with_a_squad_upgrade_shows_once_the_squad_has_it() {
    let (mut waiting, mut shown, mut greyed) = (0usize, BTreeSet::new(), 0usize);
    for faction in ARMIES {
        let mut base = bunker_card_tests::world(faction);
        full_base(&mut base);
        for kit in poz2_sim::offline_squad_kits().values().filter(|kit| kit.faction == faction.code()) {
            let (mut w, sbps) = (base.clone(), &kit.sbps);
            let id = wearing(&mut w, sbps).unwrap();
            let has = |w: &poz2_sim::SimWorld, stem: &str| {
                kit_card_abilities(w, id).iter().any(|t| t.variants.iter().any(|v| v == stem))
            };
            for tile in kit_card_abilities(&w, id) {
                greyed += usize::from(matches!(
                    tile.view.locked_reason,
                    Some(poz2_sim::AbilityLockReason::Tech | poz2_sim::AbilityLockReason::Commander)
                ));
            }
            for (ability, upgrade) in waiting_abilities(kit) {
                let fitted = |w: &poz2_sim::SimWorld| {
                    w.squad_kit_state(id).is_some_and(|s| s.installed_kit_upgrades.contains(&upgrade))
                };
                if fitted(&w) {
                    continue;
                }
                assert!(!has(&w, &ability), "{sbps} shows {ability} without {upgrade}");
                waiting += 1;
                let mut w = w.clone();
                w.apply_commands(
                    0,
                    &[SimCommand::PurchaseSquadKitUpgrade { squad_id: id, upgrade_stem: upgrade.clone() }],
                );
                bunker_card_tests::step_secs(&mut w, 60.0);
                if fitted(&w) && has(&w, &ability) {
                    shown.insert(ability);
                }
            }
        }
    }
    assert!(waiting > 30 && greyed > 10, "{waiting} wait for an upgrade, {greyed} for research or a commander");
    for engineers in [
        "soviet_barbed_wire_cutting_ability_mp",
        "pioneer_barbed_wire_cutting_ability_mp",
        "aef_barbed_wire_cutting_ability_mp",
        "assault_pioneer_barbed_wire_cutting_ability_mp",
    ] {
        assert!(shown.contains(engineers), "{engineers} never comes: {shown:?}");
    }
    assert!(shown.len() > 12, "{shown:?}");
}

/// #95: two entries on one cell: what the player can use has it, then what needs no commander,
/// then the first by name. The other takes a blank cell the menu never uses, and what has no cell
/// never takes the place of what has one.
#[test]
fn a_shared_cell_goes_to_the_entry_the_player_can_use() {
    let wish = |cell: u32, locked: bool, commander: bool, stem: &str| CellWish {
        slot: cell_slot(cell),
        rank: CellRank { locked, commander, stem: stem.into() },
    };
    let slots = |wishes: &[CellWish]| build_menu_layout(wishes, &[0, 5, 8], 0).item_slots;
    let (first, blank) = (cell_slot(22), cell_slot(32));
    let (a, b) = (wish(22, true, false, "a"), wish(22, false, true, "b"));
    assert_eq!(slots(&[a.clone(), b.clone()]), [blank, first], "a is locked");
    assert_eq!(slots(&[b.clone(), a]), [first, blank], "in any order");
    assert_eq!(slots(&[b.clone(), wish(22, false, false, "z")]), [blank, first], "b needs a commander");
    assert_eq!(slots(&[wish(22, false, true, "c"), b]), [blank, first], "by name");
    let homeless = CellWish::default();
    assert_eq!(slots(&[homeless, wish(32, false, false, "x")]), [cell_slot(33), blank]);
}

/// #95: the supply caches are in retail's base structures menu, not with the field defenses.
#[test]
fn engineers_find_the_supply_caches_with_the_base_structures() {
    for faction in [Faction::Soviet, Faction::Wehrmacht] {
        let mut w = bunker_card_tests::world(faction);
        let id = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
        let mut app = bunker_card_tests::hud_app(&w, PlayerControlState::default());
        let mut caches = |submenu| {
            let mut ctrl = PlayerControlState { build_submenu: submenu, ..Default::default() };
            ctrl.selected.insert(id);
            let mut tiles = show(&mut app, ctrl);
            tiles.retain(|t| matches!(t.action, GuiAction::BuildDefense(kind) if kind.is_resource_cache()));
            tiles.sort_by_key(|t| t.place);
            tiles.iter().map(|t| (t.action, t.place)).collect::<Vec<_>>()
        };
        assert_eq!(
            caches(BuildSubmenu::Primary),
            [
                (GuiAction::BuildDefense(FieldDefenseKind::MunitionsCache), Place::Grid(4)),
                (GuiAction::BuildDefense(FieldDefenseKind::FuelCache), Place::Grid(5)),
            ],
            "{faction:?}"
        );
        assert_eq!(caches(BuildSubmenu::Secondary), [], "{faction:?}");
    }
}
