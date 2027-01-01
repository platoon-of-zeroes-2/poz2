//! What the game's attribute files say about the place of every command-card tile (#95, #175).
//!
//! [`CardTable::read`] reads the mounted archives, so a balance mod that moves a unit or an
//! upgrade moves its tile here too. [`CardTable::offline`] is the same table written out by the
//! same reader (`retail_card_cells.rs`): it serves without an installed game, and row by row for
//! a blueprint the archives do not have.
//!
//! Only the interface reads it. It is not part of the match's stats, so it never enters their
//! hash.

use super::card_cells::{BASE_STRUCTURES, structure_ability_stems};
use super::retail_card_cells as offline;
use super::*;
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock, RwLock};

/// `(owner, blueprint, cell)`.
pub type Row = (String, String, u8);

/// The place of every tile, as `ui_position` gives it: row times ten plus column on the grid, a
/// plain number in the upgrade column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardTable {
    /// `(building, squad, cell)` of `spawner_ext/spawn_items`.
    pub production: Vec<Row>,
    /// `(building, upgrade, cell)` of the building upgrades retail puts in the command grid.
    pub grid_research: Vec<Row>,
    /// `(building or structure, upgrade, position)` of those it puts in the column left of the
    /// grid, in the order `upgrade_ext/standard_upgrades` lists them.
    pub column: Vec<Row>,
    /// `(builder, construction menu, cell of its button)`.
    pub menus: Vec<Row>,
    /// `(builder, building, cell)` of the base structures menu.
    pub base_structures: Vec<Row>,
    /// `(builder, field defense, cell)` of the other menus.
    pub field_defenses: Vec<Row>,
    /// `(ability, cell)` of the orders a structure gives.
    pub structure_abilities: Vec<(String, u8)>,
}

/// The table the client goes by.
static ACTIVE: LazyLock<RwLock<Arc<CardTable>>> = LazyLock::new(|| RwLock::new(Arc::new(CardTable::offline())));

/// The table of the mounted archives, or the offline one before any was read.
pub fn active() -> Arc<CardTable> {
    ACTIVE.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Go by `table` from now on.
pub fn set_active(table: CardTable) {
    let mut active = ACTIVE.write().unwrap_or_else(|e| e.into_inner());
    if **active != table {
        *active = Arc::new(table);
    }
}

fn rows(table: &[(&str, &str, u8)]) -> Vec<Row> {
    table.iter().map(|(owner, stem, cell)| (owner.to_string(), stem.to_string(), *cell)).collect()
}

/// The rows of `owner`.
fn of<'a>(table: &'a [Row], owner: &'a str) -> impl Iterator<Item = &'a Row> {
    table.iter().filter(move |r| r.0 == owner)
}

impl CardTable {
    /// The table without the game.
    pub fn offline() -> Self {
        let field = |r: &poz2_sim::construction::retail_constructions::RetailConstructionRow| {
            let cell = u8::try_from(r.spec.ui_pos_raw).ok()?;
            let listed = |t: &(&str, &str, u8)| t.0 == r.builder_sbps && t.1 == r.spec.ebp;
            let base = offline::BASE_STRUCTURE_CELLS.iter().any(listed);
            (is_grid_cell(cell.into()) && !base).then(|| (r.builder_sbps.clone(), r.spec.ebp.clone(), cell))
        };
        Self {
            production: rows(offline::PRODUCTION_CELLS),
            grid_research: rows(offline::GRID_RESEARCH_CELLS),
            column: rows(offline::UPGRADE_COLUMN_POSITIONS),
            menus: rows(offline::MENU_CELLS),
            base_structures: rows(offline::BASE_STRUCTURE_CELLS),
            field_defenses: poz2_sim::offline_retail_constructions().iter().filter_map(field).collect(),
            structure_abilities: offline::STRUCTURE_ABILITY_CELLS.iter().map(|(s, c)| (s.to_string(), *c)).collect(),
        }
    }

    /// The table of the mounted archives, mods included. What they do not have keeps its offline
    /// row.
    pub fn read(vfs: &poz2_vfs::Vfs) -> Self {
        let own = Self::offline();
        let files = Files::of(vfs);
        let mut out = Self {
            production: Vec::new(),
            grid_research: Vec::new(),
            column: Vec::new(),
            menus: Vec::new(),
            base_structures: Vec::new(),
            field_defenses: Vec::new(),
            structure_abilities: Vec::new(),
        };
        for building in card_owners() {
            let Some(root) = files.blueprint("ebps", building) else {
                for (all, kept) in [
                    (&own.production, &mut out.production),
                    (&own.grid_research, &mut out.grid_research),
                    (&own.column, &mut out.column),
                ] {
                    kept.extend(of(all, building).cloned());
                }
                continue;
            };
            for item in children(root.get_path(&["spawner_ext", "spawn_items"])) {
                let (Some(squad), Some(cell)) = (text(item, "squad"), number(item, "ui_position")) else { continue };
                if is_grid_cell(cell) && !of(&out.production, building).any(|r| r.1 == squad) {
                    out.production.push((building.into(), squad.into(), cell as u8));
                }
            }
            for value in values(root.get_path(&["upgrade_ext", "standard_upgrades"])) {
                let Some(upgrade) = value.as_str().map(stem).filter(|s| !s.is_empty()) else { continue };
                match files.upgrade(upgrade) {
                    Some((group, cell)) => {
                        let Ok(cell) = u8::try_from(cell) else { continue };
                        let table = match group.as_str() {
                            "command_panel" => &mut out.grid_research,
                            "unit_upgrade_panel" => &mut out.column,
                            _ => continue,
                        };
                        table.push((building.into(), upgrade.into(), cell));
                    }
                    None => {
                        out.grid_research.extend(of(&own.grid_research, building).filter(|r| r.1 == upgrade).cloned());
                        out.column.extend(of(&own.column, building).filter(|r| r.1 == upgrade).cloned());
                    }
                }
            }
        }
        for builder in builders() {
            let Some(root) = files.blueprint("sbps", &builder) else {
                for (all, kept) in [
                    (&own.menus, &mut out.menus),
                    (&own.base_structures, &mut out.base_structures),
                    (&own.field_defenses, &mut out.field_defenses),
                ] {
                    kept.extend(of(all, &builder).cloned());
                }
                continue;
            };
            for group in children(root.get_path(&["squad_engineer_ext", "construction_groups"])) {
                let Some(menu) = text(group, "construction_menu") else { continue };
                let button = files.blueprint("construction_menu", menu);
                let cell = button.as_ref().and_then(|b| b.get_path(&["construction_menu_bag", "ui_position"])?.as_i32());
                match cell.and_then(|cell| u8::try_from(cell).ok()) {
                    Some(cell) => out.menus.push((builder.clone(), menu.into(), cell)),
                    None => out.menus.extend(of(&own.menus, &builder).filter(|r| r.1 == menu).cloned()),
                }
                let entries = if menu == BASE_STRUCTURES { &mut out.base_structures } else { &mut out.field_defenses };
                for item in children(group.get("construction_items")) {
                    let (Some(ebp), Some(cell)) = (text(item, "ebp"), number(item, "ui_position")) else { continue };
                    if is_grid_cell(cell) {
                        entries.push((builder.clone(), ebp.into(), cell as u8));
                    }
                }
            }
        }
        for ability in structure_ability_stems() {
            let root = files.blueprint("abilities", ability);
            let cell = root.as_ref().and_then(|r| r.get_path(&["ability_bag", "ui_position"])?.as_i32());
            let cell = cell.and_then(|cell| u8::try_from(cell).ok()).or_else(|| own.ability(ability));
            out.structure_abilities.extend(cell.map(|cell| (ability.to_string(), cell)));
        }
        out
    }

    /// The cell of `stem` on `owner`'s part of `table`.
    pub fn cell(table: &[Row], owner: &str, stem: &str) -> Option<u8> {
        of(table, owner).find(|r| r.1 == stem).map(|r| r.2)
    }

    pub fn ability(&self, stem: &str) -> Option<u8> {
        self.structure_abilities.iter().find(|r| r.0 == stem).map(|r| r.1)
    }

    /// Whether retail puts the building upgrade `stem` in the command grid. Every other one sits
    /// in the upgrade column.
    pub fn in_grid(&self, stem: &str) -> bool {
        self.grid_research.iter().any(|r| r.1 == stem)
    }

    /// Where `stem` comes in the upgrade column: its position, then its place in its building's
    /// list, which settles the ones that share a position.
    pub fn column_rank(&self, stem: &str) -> Option<(u8, usize)> {
        self.column.iter().position(|r| r.1 == stem).map(|i| (self.column[i].2, i))
    }
}

/// Whether `ui_position` is a cell of the 4x3 grid.
fn is_grid_cell(cell: i32) -> bool {
    (1..=3).contains(&(cell / 10)) && (1..=4).contains(&(cell % 10))
}

const ARMIES: [Faction; 5] = [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];
const CARD_BUILDINGS: [BuildingKind; 5] = [
    BuildingKind::Hq,
    BuildingKind::Barracks,
    BuildingKind::SupportDepot,
    BuildingKind::MotorPool,
    BuildingKind::TankDepot,
];

/// The structures outside the base that sell upgrades: bunkers, fighting positions, the forward
/// assembly and the emplacements.
pub(super) const STRUCTURES_WITH_UPGRADES: [&str; 8] = [
    "bunker_mp",
    "bunker_westgerman_mp",
    "fighting_position_mp",
    "fighting_position_riflemen_mp",
    "dshk_38_commander_machine_gun_nest_mp",
    "brit_forward_hq_mp",
    "brit_3_inch_mortar_emplacement_commander_mp",
    "brit_bofors_40mm_autocannon_mp",
];

/// Everything with a production card or an upgrade column of its own.
pub(super) fn card_owners() -> impl Iterator<Item = &'static str> {
    let buildings: BTreeSet<&str> = ARMIES
        .into_iter()
        .flat_map(|f| CARD_BUILDINGS.into_iter().filter_map(move |k| poz2_sim::building_marker_ebp(f, k)))
        .collect();
    buildings.into_iter().chain(STRUCTURES_WITH_UPGRADES)
}

/// Every squad with a construction menu.
pub(super) fn builders() -> BTreeSet<String> {
    poz2_sim::offline_retail_constructions().iter().map(|r| r.builder_sbps.clone()).collect()
}

/// The blueprints of the mounted archives, by kind and name.
pub(crate) struct Files<'a> {
    pub vfs: &'a poz2_vfs::Vfs,
    paths: HashMap<(&'a str, &'a str), &'a str>,
}

impl<'a> Files<'a> {
    pub(crate) fn of(vfs: &'a poz2_vfs::Vfs) -> Self {
        let mut paths = HashMap::new();
        for path in vfs.iter().map(|e| e.vfs_path.as_str()) {
            let Some((kind, file)) = path.strip_prefix("attrib/").and_then(|p| p.split_once('/')) else { continue };
            let Some(name) = file.strip_suffix(".rgd").filter(|_| !path.contains("/pm/")) else { continue };
            let place = paths.entry((kind, stem(name))).or_insert(path);
            *place = path.min(place);
        }
        Self { vfs, paths }
    }

    /// The same, and the blueprints that only the `pm` folders have.
    pub(crate) fn with_pm(vfs: &'a poz2_vfs::Vfs) -> Self {
        let mut files = Self::of(vfs);
        let mut paths = HashMap::new();
        for path in vfs.iter().map(|e| e.vfs_path.as_str()).filter(|path| path.contains("/pm/")) {
            let Some((kind, file)) = path.strip_prefix("attrib/").and_then(|p| p.split_once('/')) else { continue };
            let Some(name) = file.strip_suffix(".rgd") else { continue };
            let place = paths.entry((kind, stem(name))).or_insert(path);
            *place = path.min(place);
        }
        for (key, path) in paths {
            files.paths.entry(key).or_insert(path);
        }
        files
    }

    /// The stems of every blueprint of `kind`, sorted.
    pub(crate) fn stems(&self, kind: &str) -> Vec<&'a str> {
        let mut stems: Vec<&str> = self.paths.keys().filter(|(k, _)| *k == kind).map(|(_, stem)| *stem).collect();
        stems.sort_unstable();
        stems
    }

    /// Where blueprint `stem` of `kind` is.
    #[cfg(test)]
    pub(crate) fn path(&self, kind: &str, stem: &str) -> Option<&'a str> {
        self.paths.get(&(kind, stem)).copied()
    }

    pub(crate) fn blueprint(&self, kind: &str, stem: &str) -> Option<RgdTable> {
        let raw = self.vfs.read(self.paths.get(&(kind, stem))?).ok()?;
        Some(poz2_rgd::RgdFile::parse(&raw).ok()?.root)
    }

    /// `(ui_group, ui_position)` of an upgrade.
    fn upgrade(&self, stem: &str) -> Option<(String, i32)> {
        let root = self.blueprint("upgrade", stem)?;
        let field = |name| root.get_path(&["upgrade_bag", name]);
        Some((field("ui_group")?.as_str()?.to_string(), field("ui_position")?.as_i32()?))
    }
}

pub(crate) fn children(value: Option<&RgdValue>) -> impl Iterator<Item = &RgdTable> {
    values(value).filter_map(RgdValue::as_table)
}

pub(crate) fn values(value: Option<&RgdValue>) -> impl Iterator<Item = &RgdValue> {
    value.and_then(RgdValue::as_table).into_iter().flat_map(|t| t.entries.iter().map(|e| &e.value))
}

pub(crate) fn stem(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path).trim_end_matches(".rgd")
}

pub(crate) fn text<'a>(t: &'a RgdTable, key: &str) -> Option<&'a str> {
    t.get(key)?.as_str().map(stem).filter(|s| !s.is_empty())
}

fn number(t: &RgdTable, key: &str) -> Option<i32> {
    t.get(key)?.as_i32()
}
