//! Where the tiles of the building, construction and structure cards sit (#95).
//!
//! Retail gives every unit, building and field defense a cell of the 4x3 grid (`ui_position`) and
//! leaves the rest of the grid blank. A tile here takes that cell, so it never moves when
//! something else appears or goes, and its key goes with it. What retail has no cell for (an HQ
//! rebuild, a unit it calls in some other way) fills a cell retail leaves blank.
//!
//! Some cells are shared: retail expects only one of the entries to be open at a time, but
//! commanders can open more. Then the entry the player can use has it, then the one any commander
//! has, then the first by name ([`CellRank`]); the others take a blank cell.
//!
//! The squad card has its own rules ([`fixed_card_plan`]).

use crate::ui_button::Button;
use super::*;
use super::card_table::{self, CardTable, Row};
use std::sync::Arc;

/// Marks the one container of a panel whose tiles [`sync_cell_panels`] places.
#[derive(Component)]
pub struct CellLayer;

/// The retail construction menu that holds the base structures. Every other one holds field
/// defenses.
pub const BASE_STRUCTURES: &str = "advanced";

/// The blueprints of the structure orders that have a cell.
const BRACE: &str = "emplacement_stand_fast_mp";
const HOLD_FIRE: &str = "usf_hold_fire_mp";
const COUNTER_BATTERY: &str = "howitzer_counter_barrage_commander_mp";

fn emplacement_ability_stem(ability: poz2_sim::construction::emplacement_abilities::EmplacementAbility) -> &'static str {
    use poz2_sim::construction::emplacement_abilities::EmplacementAbility as E;
    match ability {
        E::MortarBarrage => "brit_3_inch_mortar_emplacement_barrage_mp",
        E::MortarHeavyBarrage => "brit_3_inch_mortar_emplacement_barrage_heavy_twin_mp",
        E::MortarSmokeBarrage => "brit_3_inch_mortar_emplacement_smoke_barrage_mp",
        E::BoforsSuppressionBarrage => "bofors_suppressive_barrage_ability_mp",
        E::PiercingShot => "brit_17_pounder_piercing_shell_ability_mp",
        E::MortarPhosphorusBarrage => "brit_3_inch_mortar_emplacement_barrage_white_phos_twin_mp",
    }
}

pub(super) fn structure_ability_stems() -> impl Iterator<Item = &'static str> {
    use poz2_sim::construction::emplacement_abilities::EmplacementAbility as E;
    [
        E::MortarBarrage,
        E::MortarHeavyBarrage,
        E::MortarSmokeBarrage,
        E::MortarPhosphorusBarrage,
        E::BoforsSuppressionBarrage,
        E::PiercingShot,
    ]
    .into_iter()
    .map(emplacement_ability_stem)
    .chain([BRACE, HOLD_FIRE, COUNTER_BATTERY])
}

/// The grid slot (`0..12`) of a retail cell (row times ten plus column).
pub fn cell_slot(cell: u32) -> Option<usize> {
    let (row, column) = (cell as usize / 10, cell as usize % 10);
    ((1..=3).contains(&row) && (1..=4).contains(&column)).then(|| (row - 1) * 4 + column - 1)
}

fn cell_of(rows: &[Row], owner: &str, stem: &str) -> Option<usize> {
    CardTable::cell(rows, owner, stem).and_then(|cell| cell_slot(cell.into()))
}

fn cells_of(rows: &[Row], owner: &str) -> Vec<usize> {
    rows.iter().filter(|r| r.0 == owner).filter_map(|r| cell_slot(r.2.into())).collect()
}

/// The grid slot of the button that opens `builder`'s base structures or field defenses.
pub fn menu_button_slot(builder: &str, base_structures: bool) -> Option<usize> {
    card_table::active()
        .menus
        .iter()
        .find(|(squad, menu, _)| squad == builder && (menu == BASE_STRUCTURES) == base_structures)
        .and_then(|(_, _, cell)| cell_slot((*cell).into()))
}

/// The blueprint whose card `faction`'s building of `kind` shows.
pub fn card_building(faction: Faction, kind: BuildingKind) -> Option<&'static str> {
    poz2_sim::building_marker_ebp(faction, research_card_kind(faction, kind))
}

/// The retail squad a production tile trains.
pub fn trained_squad(world: &poz2_sim::SimWorld, faction: Faction, action: GuiAction) -> Option<String> {
    Some(match action {
        GuiAction::Produce(role) => world.stats.get_for_faction(faction, role).retail_squad.clone(),
        GuiAction::ProduceRetail(squad) => squad.to_string(),
        GuiAction::ProduceVariant(UnitVariant::T70) => "t-70m_mp".to_string(),
        GuiAction::TrainDoctrineTank(ability) => doctrine_tank_sbps(ability).to_string(),
        _ => return None,
    })
}

/// The upgrade a building's research tile buys.
pub(super) fn research_stem(action: GuiAction) -> Option<&'static str> {
    Some(match action {
        GuiAction::ResearchBuildingTech(tech) => tech.retail_blueprint(),
        GuiAction::ResearchFactionTech(tech) => tech.retail_blueprint(),
        GuiAction::ResearchTech(upgrade) => match upgrade {
            TechUpgrade::Molotov | TechUpgrade::AtGrenades => BuildingTech::SovietGrenadePackage,
            TechUpgrade::FieldMedics => BuildingTech::SovietFieldInfirmary,
            TechUpgrade::BritishPlatoonPost => BuildingTech::BritishPlatoonPost,
            TechUpgrade::BritishCompanyPost => BuildingTech::BritishCompanyPost,
            TechUpgrade::BritishWeaponRacks => BuildingTech::BritishWeaponRacks,
        }
        .retail_blueprint(),
        _ => return None,
    })
}

/// The upgrade a tile of a building's or a structure's card buys, `None` for a squad's.
pub(super) fn upgrade_stem(faction: Faction, action: GuiAction) -> Option<&'static str> {
    use poz2_sim::base::forward_assembly::ForwardAssemblyUpgrade as A;
    Some(match action {
        GuiAction::UpgradeBunker(BunkerUpgrade::Mg) if faction == Faction::UsForces => "fighting_position_mg_addition_mp",
        GuiAction::UpgradeBunker(BunkerUpgrade::Mg) => "bunker_mg42_addition_mp",
        GuiAction::UpgradeBunker(BunkerUpgrade::Medic) => "bunker_medic_station_mp",
        GuiAction::UpgradeBunker(BunkerUpgrade::Command) => "bunker_command_mp",
        GuiAction::UpgradeForwardAssembly(A::RetreatPoint) => "fwd_hq_retreat_mp",
        GuiAction::UpgradeForwardAssembly(A::MedicStation) => "advanced_assembly_research_medics_mp",
        GuiAction::UpgradeAssemblyRepair => "advanced_assembly_research_repair_mp",
        GuiAction::UpgradeMortarPit => "mortar_pit_second_mortar",
        // Retail's own spelling.
        GuiAction::FortifyEmplacement => "improved_fortifcation_squad",
        _ => return research_stem(action),
    })
}

/// Where a building's or a structure's tile comes in the upgrade column (#175): by `ui_position`,
/// and those that share one as their building lists them. What retail has no place for is last.
pub(super) fn column_rank(table: &CardTable, faction: Faction, action: GuiAction) -> (u8, usize) {
    upgrade_stem(faction, action).and_then(|stem| table.column_rank(stem)).unwrap_or((u8::MAX, usize::MAX))
}

/// Whether retail keeps this tile in the column left of the grid (`ui_group
/// unit_upgrade_panel`): what a squad, a building or a structure is upgraded with. The new
/// command posts are researches too, but sit in the grid.
pub fn in_upgrade_column(action: GuiAction) -> bool {
    match action {
        GuiAction::SquadUpgrade(_)
        | GuiAction::UpgradeSquadCommander(_)
        | GuiAction::PurchaseKitUpgrade(_)
        | GuiAction::UpgradeBunker(_)
        | GuiAction::UpgradeForwardAssembly(_)
        | GuiAction::UpgradeAssemblyRepair
        | GuiAction::UpgradeMortarPit
        | GuiAction::FortifyEmplacement => true,
        _ => research_stem(action).is_some_and(|stem| !card_table::active().in_grid(stem)),
    }
}

/// Who gets a cell two tiles share; the lowest does.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct CellRank {
    /// The player cannot use it yet.
    pub locked: bool,
    /// Only some commanders have it.
    pub commander: bool,
    pub stem: String,
}

/// The cell a tile wants, `None` when retail gives it none.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CellWish {
    pub slot: Option<usize>,
    pub rank: CellRank,
}

impl CellWish {
    fn at(slot: Option<usize>) -> Self {
        Self { slot, rank: CellRank::default() }
    }
}

/// The blank cells a tile without a cell of its own takes, in order: the bottom row first, away
/// from the units.
const BLANK_CELL_ORDER: [usize; 12] = [8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3];

/// Give each wish a slot, `None` when the card is full. `taken` slots are out of bounds;
/// `reserved` ones belong to entries of the menu that do not show now, so a tile without a cell
/// goes there last.
fn place(wishes: &[CellWish], taken: &[usize], reserved: &[usize]) -> Vec<Option<usize>> {
    let mut free = [true; 12];
    for slot in taken {
        free[*slot] = false;
    }
    let mut out = vec![None; wishes.len()];
    let mut by_rank: Vec<usize> = (0..wishes.len()).collect();
    by_rank.sort_by_key(|i| (&wishes[*i].rank, *i));
    for i in by_rank {
        if let Some(slot) = wishes[i].slot.filter(|slot| free[*slot]) {
            free[slot] = false;
            out[i] = Some(slot);
        }
    }
    for slot in out.iter_mut().filter(|slot| slot.is_none()) {
        let mut blank = BLANK_CELL_ORDER.into_iter().filter(|s| free[*s]);
        *slot = blank.clone().find(|s| !reserved.contains(s)).or_else(|| blank.next());
        if let Some(slot) = slot {
            free[*slot] = false;
        }
    }
    out
}

/// Lay a construction menu out: on one page while it fits, with Back on its slot, else on
/// several, with the page tile in every one ([`BUILD_MENU_PAGE_SLOT`]). `page` wraps, so the last
/// page's tile returns to the first.
pub fn build_menu_layout(wishes: &[CellWish], reserved: &[usize], page: usize) -> BuildMenuLayout {
    let item_slots = place(wishes, &[BUILD_MENU_BACK_SLOT], reserved);
    if item_slots.iter().all(Option::is_some) {
        return BuildMenuLayout { page: 0, pages: 1, item_slots };
    }
    let (mut pages, mut left) = (Vec::new(), (0..wishes.len()).collect::<Vec<usize>>());
    while !left.is_empty() {
        let on_page: Vec<CellWish> = left.iter().map(|i| wishes[*i].clone()).collect();
        let slots = place(&on_page, &[BUILD_MENU_PAGE_SLOT, BUILD_MENU_BACK_SLOT], reserved);
        let placed: Vec<(usize, Option<usize>)> = left.iter().copied().zip(slots).collect();
        left = placed.iter().filter(|(_, slot)| slot.is_none()).map(|(i, _)| *i).collect();
        pages.push(placed);
    }
    let page = page % pages.len();
    let mut item_slots = vec![None; wishes.len()];
    for (i, slot) in &pages[page] {
        item_slots[*i] = *slot;
    }
    BuildMenuLayout { page, pages: pages.len(), item_slots }
}

/// What the open card needs to know to place its tiles.
pub struct CardCells<'a> {
    table: Arc<CardTable>,
    world: &'a poz2_sim::SimWorld,
    pid: poz2_sim::PlayerId,
    faction: Faction,
    ctrl: &'a PlayerControlState,
    mode: CommandGridMode,
    /// The focused building's blueprint.
    building: &'static str,
    /// The squad whose base structures menu is open.
    base_builder: String,
    /// The field defense menu of every selected squad, the focused one's first.
    field_rows: Vec<poz2_sim::RetailConstructionView>,
    retail_build: RetailBuildCard,
}

impl<'a> CardCells<'a> {
    pub fn of(
        world: &'a poz2_sim::SimWorld,
        pid: poz2_sim::PlayerId,
        ctrl: &'a PlayerControlState,
        mode: CommandGridMode,
    ) -> Self {
        let faction = world.players.get(pid as usize).map_or(Faction::Soviet, |p| p.faction);
        let selected = ctrl.selected_building.and_then(|id| world.buildings.iter().find(|b| b.id == id));
        let building = card_building(faction, active_production_building(selected.map(|b| b.kind)));
        let mut squads: Vec<SquadId> = ctrl.selected.iter().copied().collect();
        squads.sort_unstable();
        let builder = squads.iter().find(|id| opens_production_buildings(world, **id));
        let base_builder = builder.and_then(|id| world.squads.get(id)).map(|s| s.retail_squad.clone());
        let base_builder = base_builder
            .filter(|squad| menu_button_slot(squad, true).is_some())
            .unwrap_or_else(|| poz2_sim::retail_builder_sbps(faction).to_string());
        let focus = retail_build_focus_squad(world, pid, ctrl);
        squads.sort_by_key(|id| (Some(*id) != focus, *id));
        Self {
            table: card_table::active(),
            world,
            pid,
            faction,
            ctrl,
            mode,
            building: building.unwrap_or_default(),
            base_builder,
            field_rows: match mode {
                CommandGridMode::SecondaryBuild => {
                    squads.iter().flat_map(|id| world.squad_retail_constructions(*id)).collect()
                }
                _ => Vec::new(),
            },
            retail_build: match mode {
                CommandGridMode::SecondaryBuild => RetailBuildCard::of(world, pid, ctrl),
                _ => RetailBuildCard::default(),
            },
        }
    }

    /// The cells the entries of this menu can take, shown now or not.
    pub fn reserved(&self) -> Vec<usize> {
        match self.mode {
            CommandGridMode::Base => {
                let mut cells = cells_of(&self.table.production, self.building);
                cells.extend(cells_of(&self.table.grid_research, self.building));
                cells
            }
            CommandGridMode::PrimaryBuild => cells_of(&self.table.base_structures, &self.base_builder),
            CommandGridMode::SecondaryBuild => {
                self.field_rows.iter().filter_map(|v| self.construction_wish(v).slot).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The cell `action` wants on this card. `None` when its tile belongs on the other
    /// construction menu.
    pub fn wish(&self, action: GuiAction) -> Option<CellWish> {
        let ability = |stem: &str| {
            CellWish::at(self.table.ability(stem).and_then(|cell| cell_slot(cell.into())))
        };
        Some(match action {
            GuiAction::BuildStructure(kind) => {
                let ebp = poz2_sim::building_marker_ebp(self.faction, kind)?;
                CellWish::at(cell_of(&self.table.base_structures, &self.base_builder, ebp))
            }
            GuiAction::BuildDefense(kind) => {
                // Engineers with a base structures menu find the supply caches there.
                let ebp = poz2_sim::defense_marker_ebp(self.faction, kind);
                let base = kind
                    .is_resource_cache()
                    .then(|| cell_of(&self.table.base_structures, &self.base_builder, ebp))
                    .flatten()
                    .filter(|_| self.ctrl.selected.iter().any(|id| opens_production_buildings(self.world, *id)));
                match (self.mode, base) {
                    (CommandGridMode::PrimaryBuild, Some(slot)) => CellWish::at(Some(slot)),
                    (CommandGridMode::PrimaryBuild, None) | (_, Some(_)) => return None,
                    (_, None) => self
                        .field_rows
                        .iter()
                        .filter(|v| retail_construction_field_kind(&v.spec.ebp) == Some(kind))
                        .map(|v| self.construction_wish(v))
                        .min_by(|a, b| a.rank.cmp(&b.rank))
                        .unwrap_or_default(),
                }
            }
            GuiAction::BuildRetailConstruction(i) => {
                self.retail_build.entries.get(i).map(|v| self.construction_wish(v)).unwrap_or_default()
            }
            GuiAction::EmplacementAbility(i) => {
                let view = crate::input::emplacement_ability_view(self.world, self.pid, self.ctrl.selected_defense, i);
                let mut wish = view.map(|(_, v)| ability(emplacement_ability_stem(v.ability))).unwrap_or_default();
                // Every emplacement can brace, so Brace keeps the cell the two share.
                wish.rank.commander = true;
                wish
            }
            GuiAction::BraceEmplacement => ability(BRACE),
            GuiAction::ToggleEmplacementHoldFire => ability(HOLD_FIRE),
            GuiAction::FireBaseArtillery(BaseArtilleryMode::CounterBattery) => ability(COUNTER_BATTERY),
            // The squad inside a structure keeps the places its own card gives these.
            GuiAction::Stop => CellWish::at(Some(poz2_sim::abilities::command_card::SLOT_STOP)),
            GuiAction::Retreat => CellWish::at(Some(poz2_sim::abilities::command_card::SLOT_RETREAT)),
            _ => {
                if let Some(squad) = trained_squad(self.world, self.faction, action) {
                    let commander = matches!(action, GuiAction::TrainDoctrineTank(_))
                        || poz2_sim::commander_build(&squad).is_some();
                    let slot = cell_of(&self.table.production, self.building, &squad);
                    CellWish { slot, rank: CellRank { locked: false, commander, stem: squad } }
                } else if let Some(stem) = research_stem(action) {
                    let research = &self.table.grid_research;
                    // POZ2 offers the Company Command Post on the card of the post before it, and
                    // the US Forces posts at their headquarters: there they keep the cell too.
                    let elsewhere = || cell_slot(research.iter().find(|r| r.1 == stem)?.2.into());
                    let slot = cell_of(research, self.building, stem).or_else(elsewhere);
                    // A unit keeps its cell from the research that sends for it.
                    CellWish { slot, rank: CellRank { locked: true, commander: false, stem: stem.to_string() } }
                } else {
                    CellWish::default()
                }
            }
        })
    }

    fn construction_wish(&self, view: &poz2_sim::RetailConstructionView) -> CellWish {
        let listed = CardTable::cell(&self.table.field_defenses, &view.builder_sbps, &view.spec.ebp);
        CellWish {
            slot: cell_slot(listed.map_or(view.spec.ui_pos_raw, u32::from)),
            rank: CellRank {
                locked: !view.unlocked,
                commander: !view.spec.req_upgrades.is_empty(),
                stem: view.spec.ebp.clone(),
            },
        }
    }
}

/// Place the tiles of the open building, construction or structure card, after
/// [`sync_command_card_context`] decided which of them show. A tile off the page, or one that
/// belongs on the other construction menu, shrinks to nothing: no click, no key.
#[allow(clippy::type_complexity)]
pub fn sync_cell_panels(
    sim: Res<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    panels: Query<(&CommandGridPanel, &Node, &Children), (Without<GuiAction>, Without<CellLayer>)>,
    layers: Query<&Children, With<CellLayer>>,
    mut tiles: Query<(&GuiAction, &mut Node, &Children), (With<Button>, Without<CommandGridPanel>, Without<CellLayer>)>,
    mut letters: Query<&mut TileRetailLetter>,
    mut badges: Query<(&TileCostText, &mut Text), Without<TileHotkeyText>>,
) {
    let open = panels.iter().find(|(_, node, kids)| {
        node.display != Display::None && kids.iter().any(|kid| layers.contains(kid))
    });
    let mode = open.map(|(panel, ..)| panel.0);
    if mode != Some(CommandGridMode::SecondaryBuild) && ctrl.build_menu_page != 0 {
        ctrl.build_menu_page = 0;
    }
    let (Some(mode), Some((_, _, kids))) = (mode, open) else {
        return;
    };
    let cells = CardCells::of(&sim.world, sim.local_player_id, &ctrl, mode);
    let (mut items, mut wishes, mut hidden) = (Vec::new(), Vec::new(), Vec::new());
    let (mut page_tile, mut back_tile) = (None, None);
    for tile in kids.iter().filter_map(|kid| layers.get(kid).ok()).flatten() {
        let Ok((action, node, _)) = tiles.get(*tile) else {
            continue;
        };
        match *action {
            GuiAction::BuildMenuPage => page_tile = Some(*tile),
            GuiAction::CloseBuildSubmenu => back_tile = Some(*tile),
            action => match cells.wish(action).filter(|_| node.display != Display::None) {
                Some(wish) => {
                    items.push(*tile);
                    wishes.push(wish);
                }
                None => hidden.push(*tile),
            },
        }
    }
    let reserved = cells.reserved();
    let layout = if back_tile.is_some() {
        build_menu_layout(&wishes, &reserved, ctrl.build_menu_page)
    } else {
        BuildMenuLayout { page: 0, pages: 1, item_slots: place(&wishes, &[], &reserved) }
    };
    if mode == CommandGridMode::SecondaryBuild && ctrl.build_menu_page != layout.page {
        ctrl.build_menu_page = layout.page;
    }

    let mut assign: Vec<(Entity, Option<usize>)> = items.into_iter().zip(layout.item_slots.iter().copied()).collect();
    assign.extend(hidden.into_iter().map(|tile| (tile, None)));
    assign.extend(back_tile.map(|tile| (tile, Some(BUILD_MENU_BACK_SLOT))));
    assign.extend(page_tile.map(|tile| (tile, layout.paged().then_some(BUILD_MENU_PAGE_SLOT))));
    for (tile, slot) in assign {
        let Ok((action, mut node, kids)) = tiles.get_mut(tile) else {
            continue;
        };
        if *action == GuiAction::BuildMenuPage {
            set_neq!(node.display, if slot.is_some() { Display::Flex } else { Display::None });
            for kid in kids.iter() {
                if let Ok((_, mut text)) = badges.get_mut(kid) {
                    set_neq!(text.0, layout.page_label().to_string());
                }
            }
        }
        put_tile_on_slot(&mut node, slot);
        for kid in kids.iter() {
            if let Ok(mut letter) = letters.get_mut(kid)
                && letter.0 != slot
            {
                letter.0 = slot;
            }
        }
    }
}

/// Put a tile on grid slot `slot`, or shrink it to nothing without one: whether it shows at all
/// (`display`) is [`sync_command_card_context`]'s business.
pub fn put_tile_on_slot(node: &mut Mut<Node>, slot: Option<usize>) {
    let (x, y) = slot.map_or((0.0, 0.0), fixed_card_slot_origin);
    let size = Val::Px(if slot.is_some() { FIXED_CARD_TILE_PX } else { 0.0 });
    let overflow = if slot.is_some() { Overflow::visible() } else { Overflow::clip() };
    let want = (PositionType::Absolute, Val::Px(x), Val::Px(y), size, size, overflow);
    if (node.position_type, node.left, node.top, node.width, node.height, node.overflow) != want {
        (node.position_type, node.left, node.top, node.width, node.height, node.overflow) = want;
    }
}
