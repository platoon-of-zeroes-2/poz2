//! Control groups: what Ctrl, Shift, Alt and the bare number keys do, and the numbers the HUD
//! shows.
//!
//! Ctrl and a number binds what is selected to it, Shift and the number adds it to what the group
//! has, Alt and the number moves it there, out of every other group. The selection stays as it
//! is. With nothing selected Alt and the number empties the group, all that retail's Alt does.
//!
//! The number alone selects the group again. Squads and structures cannot be selected together,
//! and no two structures: of a group that has several of these the first press selects the
//! squads, and each further one the next structure. The second press of a double tap stays on
//! what the first one selected and centres the camera on it.
//!
//! A squad can be in several groups. The big portrait lists them all; the small cards have room
//! for one, the first in the order of the keyboard's row, with `0` behind `9`.

use std::collections::HashSet;

use bevy::prelude::*;
use poz2_sim::{BuildingId, PlayerId, SimWorld, SquadId};

use crate::SimResource;
use crate::gui::selection_strip::SelectionStripCell;
use crate::gui::{BuildingTabButton, GuiAction, RosterEntryUi, SelectedPortraitImg};
use crate::input::{BuildSubmenu, PlacementMode, PlayerControlState, building_selectable, forward_bases, select_building};
use crate::ui_chrome::NoChrome;
use crate::{BuildingKind, set_neq};

/// A structure of the player's that has a group of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupedStructure {
    /// A base building.
    Building(BuildingId),
    /// An emplacement, a bunker, a forward base.
    Defense(u32),
}

impl GroupedStructure {
    /// What the player has selected, if it is a structure of his own.
    fn selected(world: &SimWorld, pid: PlayerId, ctrl: &PlayerControlState) -> Option<Self> {
        let building = ctrl.selected_building.map(Self::Building);
        building.or(ctrl.selected_defense.map(Self::Defense)).filter(|s| s.place(world, pid).is_some())
    }

    /// Where it stands, as long as it does and is `pid`'s.
    fn place(self, world: &SimWorld, pid: PlayerId) -> Option<(f32, f32)> {
        match self {
            Self::Building(id) => {
                let b = world.buildings.iter().find(|b| b.id == id && b.owner == pid && building_selectable(b))?;
                Some((b.x, b.z))
            }
            Self::Defense(id) => {
                let d = world.field_defenses.iter().find(|d| d.id == id && d.owner == pid && !d.destroyed)?;
                Some((d.x, d.z))
            }
        }
    }
}

/// Ctrl and the number of `group`: it is what is selected now, and nothing else. An empty
/// selection leaves it as it was.
pub fn assign(world: &SimWorld, pid: PlayerId, ctrl: &mut PlayerControlState, group: u8) {
    if !ctrl.selected.is_empty() {
        ctrl.structure_groups.remove(&group);
        let squads = ctrl.selected.clone();
        ctrl.control_groups.insert(group, squads);
    } else if let Some(structure) = GroupedStructure::selected(world, pid, ctrl) {
        ctrl.control_groups.remove(&group);
        ctrl.structure_groups.insert(group, vec![structure]);
    }
}

/// Shift and the number: what is selected joins what `group` has. Nothing is in it twice.
pub fn add(world: &SimWorld, pid: PlayerId, ctrl: &mut PlayerControlState, group: u8) {
    if !ctrl.selected.is_empty() {
        ctrl.control_groups.entry(group).or_default().extend(&ctrl.selected);
    } else if let Some(structure) = GroupedStructure::selected(world, pid, ctrl) {
        let structures = ctrl.structure_groups.entry(group).or_default();
        if !structures.contains(&structure) {
            structures.push(structure);
        }
    }
}

/// Alt and the number: `group` is what is selected now, and no other group has any of it. With
/// nothing selected the group is emptied.
pub fn steal(world: &SimWorld, pid: PlayerId, ctrl: &mut PlayerControlState, group: u8) {
    let structure = GroupedStructure::selected(world, pid, ctrl).filter(|_| ctrl.selected.is_empty());
    if ctrl.selected.is_empty() && structure.is_none() {
        ctrl.control_groups.remove(&group);
        ctrl.structure_groups.remove(&group);
        return;
    }
    let taken = &ctrl.selected;
    ctrl.control_groups.retain(|_, squads| {
        squads.retain(|id| !taken.contains(id));
        !squads.is_empty()
    });
    ctrl.structure_groups.retain(|_, structures| {
        structures.retain(|one| Some(*one) != structure);
        !structures.is_empty()
    });
    assign(world, pid, ctrl, group);
}

/// What one press of a group's number selects.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Squads(HashSet<SquadId>),
    Structure(GroupedStructure),
}

impl Part {
    fn is_selected(&self, ctrl: &PlayerControlState) -> bool {
        match self {
            Self::Squads(squads) => ctrl.selected == *squads,
            Self::Structure(GroupedStructure::Building(id)) => ctrl.selected.is_empty() && ctrl.selected_building == Some(*id),
            Self::Structure(GroupedStructure::Defense(id)) => ctrl.selected.is_empty() && ctrl.selected_defense == Some(*id),
        }
    }
}

/// The number alone: `group` is selected, or of one with several parts the next one, unless the
/// press is the second of a `double` tap. Returns the middle of what is selected, or `None` for
/// an empty group.
pub fn recall(world: &SimWorld, pid: PlayerId, ctrl: &mut PlayerControlState, group: u8, double: bool) -> Option<(f32, f32)> {
    let squads = ctrl.control_groups.get(&group).filter(|squads| !squads.is_empty()).cloned();
    let structures = ctrl.structure_groups.get(&group).into_iter().flatten().copied();
    let structures = structures.filter(|structure| structure.place(world, pid).is_some());
    let parts: Vec<Part> = squads.map(Part::Squads).into_iter().chain(structures.map(Part::Structure)).collect();
    let now = parts.iter().position(|part| part.is_selected(ctrl));
    let next = now.map_or(0, |at| if double { at } else { (at + 1) % parts.len() });
    let part = parts.into_iter().nth(next)?;
    if let Part::Structure(structure) = part {
        let at = structure.place(world, pid)?;
        select_structure(ctrl, structure);
        return Some(at);
    }
    let Part::Squads(squads) = part else { return None };
    let middle = crate::input::squads_centroid(world, &squads);
    clear_structures(ctrl);
    ctrl.selected = squads;
    // The squad picked out of the old group is not picked out of this one.
    ctrl.subselection_focus = None;
    ctrl.human_playing_team0 = true;
    middle
}

/// Select `structure` alone.
pub(crate) fn select_structure(ctrl: &mut PlayerControlState, structure: GroupedStructure) {
    match structure {
        GroupedStructure::Building(id) => select_building(ctrl, id),
        GroupedStructure::Defense(id) => {
            clear_structures(ctrl);
            ctrl.selected.clear();
            ctrl.selected_defense = Some(id);
            ctrl.build_submenu = BuildSubmenu::None;
        }
    }
    // An order armed for the squads that were selected is not one for a building.
    ctrl.mode = PlacementMode::Normal;
    ctrl.subselection_focus = None;
    ctrl.human_playing_team0 = true;
}

/// Let go of every structure and wreck that is selected.
pub(crate) fn clear_structures(ctrl: &mut PlayerControlState) {
    ctrl.selected_building = None;
    ctrl.selected_defense = None;
    ctrl.selected_beacon = None;
    ctrl.selected_abandoned_weapon = None;
    ctrl.selected_wreck = None;
    ctrl.selected_house = None;
}

/// Another match begins. It gives out the same ids again, so a group kept from the last one would
/// be somebody else's: the new headquarters had the number of the old.
pub fn leave_match(ctrl: &mut PlayerControlState) {
    ctrl.selected.clear();
    ctrl.subselection_focus = None;
    ctrl.control_groups.clear();
    ctrl.structure_groups.clear();
    clear_structures(ctrl);
    ctrl.mode = PlacementMode::Normal;
    ctrl.show_tactical_map = false;
}

/// The dead and the destroyed leave their groups.
pub fn prune(world: &SimWorld, pid: PlayerId, ctrl: &mut PlayerControlState) {
    for squads in ctrl.control_groups.values_mut() {
        squads.retain(|id| world.squads.contains_key(id));
    }
    ctrl.structure_groups.retain(|_, structures| {
        structures.retain(|structure| structure.place(world, pid).is_some());
        !structures.is_empty()
    });
}

/// Where a number stands on the keyboard: `0` counts as ten.
fn key_order(number: u8) -> u8 {
    (number + 9) % 10
}

/// The numbers of the squad's groups, as the keyboard has them.
fn squad_numbers(ctrl: &PlayerControlState, squad: SquadId) -> Vec<u8> {
    let mut numbers: Vec<u8> =
        ctrl.control_groups.iter().filter(|(_, squads)| squads.contains(&squad)).map(|(number, _)| *number).collect();
    numbers.sort_unstable_by_key(|number| key_order(*number));
    numbers
}

/// The same of the structures that `wanted` picks.
fn structure_numbers(ctrl: &PlayerControlState, wanted: impl Fn(GroupedStructure) -> bool) -> Vec<u8> {
    let mut numbers: Vec<u8> =
        ctrl.structure_groups.iter().filter(|(_, structures)| structures.iter().any(|one| wanted(*one))).map(|(number, _)| *number).collect();
    numbers.sort_unstable_by_key(|number| key_order(*number));
    numbers
}

/// Where a squad stands in its row of the roster: control group 1 on the left, then 2 to 9 and
/// 0, then the squads in no group, each in the order they were built.
pub fn roster_place(ctrl: &PlayerControlState, squad: SquadId) -> (u8, SquadId) {
    (squad_numbers(ctrl, squad).first().map_or(10, |number| key_order(*number)), squad)
}

// ---------------------------------------------------------------------------------------
// The numbers on the HUD
// ---------------------------------------------------------------------------------------

/// A number of a control group, and what it is the group of.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupBadge {
    /// On the squad's card in the roster.
    Squad(SquadId),
    /// On a portrait of the selection strip, for whichever squad that shows.
    Strip,
    /// On the big portrait: every number of the squad or structure it shows.
    Portrait,
    /// On the tab of a building over the command card.
    Tab(GuiAction),
}

const INK: Color = Color::srgb(0.08, 0.07, 0.04);
const PLATE: Color = Color::srgb(0.98, 0.82, 0.38);
const EDGE: Color = Color::srgb(0.05, 0.05, 0.04);

/// Hangs a hidden badge on `parent`, `right` and `top` from its corner and `height` high, unless
/// `parent` was despawned in the meantime: the HUD is built anew when the army or its layout
/// changes.
fn hang(commands: &mut Commands, parent: Entity, badge: GroupBadge, (right, top): (f32, f32), height: f32) {
    commands.queue(move |world: &mut World| {
        let Ok(mut parent) = world.get_entity_mut(parent) else { return };
        parent.with_children(|on| {
            on.spawn((
                badge,
                Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px(right),
                    top: Val::Px(top),
                    height: Val::Px(height),
                    min_width: Val::Px(height),
                    padding: UiRect::horizontal(Val::Px(1.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    display: Display::None,
                    ..default()
                },
                BackgroundColor(PLATE),
                BorderColor::all(EDGE),
                // Over the wash of a selected card and the red of one under attack.
                ZIndex(5),
                NoChrome,
                Pickable::IGNORE,
            ))
            .with_child((
                Text::new(""),
                TextFont { font_size: FontSize::Px((height - 1.0).max(12.0)), ..default() },
                TextLayout::no_wrap(),
                TextColor(INK),
                Pickable::IGNORE,
            ));
        });
    });
}

/// The numbers of everything the HUD shows, kept true to the groups every frame.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_group_badges(
    mut commands: Commands,
    sim: Res<SimResource>,
    ctrl: Res<PlayerControlState>,
    cards: Query<(Entity, &RosterEntryUi), Added<RosterEntryUi>>,
    cells: Query<Entity, Added<SelectionStripCell>>,
    portraits: Query<Entity, Added<SelectedPortraitImg>>,
    tabs: Query<(Entity, &GuiAction), Added<BuildingTabButton>>,
    strip: Query<&SelectionStripCell>,
    mut badges: Query<(&GroupBadge, &ChildOf, &Children, &mut Node)>,
    mut texts: Query<&mut Text>,
) {
    for (card, entry) in &cards {
        // Between the helper tag and the status pill, on the edge no vet star or bar reaches.
        hang(&mut commands, card, GroupBadge::Squad(entry.squad_id), (-1.0, 42.0), 12.0);
    }
    for cell in &cells {
        hang(&mut commands, cell, GroupBadge::Strip, (0.0, 0.0), 11.0);
    }
    for portrait in &portraits {
        hang(&mut commands, portrait, GroupBadge::Portrait, (3.0, 5.0), 18.0);
    }
    for (tab, action) in &tabs {
        hang(&mut commands, tab, GroupBadge::Tab(*action), (4.0, 4.0), 12.0);
    }
    let (world, pid) = (&sim.world, sim.local_player_id);
    for (badge, parent, children, mut node) in &mut badges {
        let mut numbers = match *badge {
            GroupBadge::Squad(squad) => squad_numbers(&ctrl, squad),
            GroupBadge::Strip => {
                let squad = strip.get(parent.parent()).ok().and_then(|cell| cell.squad);
                squad.map_or_else(Vec::new, |squad| squad_numbers(&ctrl, squad))
            }
            GroupBadge::Portrait => portrait_numbers(world, pid, &ctrl),
            GroupBadge::Tab(action) => tab_numbers(world, pid, &ctrl, action),
        };
        if *badge != GroupBadge::Portrait {
            numbers.truncate(1);
        }
        set_neq!(node.display, if numbers.is_empty() { Display::None } else { Display::Flex });
        // The last number stays on a badge that is hidden: nobody sees it.
        if numbers.is_empty() {
            continue;
        }
        let label = numbers.iter().map(u8::to_string).collect::<Vec<_>>().join(" ");
        if let Some(mut text) = children.first().and_then(|line| texts.get_mut(*line).ok())
            && text.0 != label
        {
            text.0 = label;
        }
    }
}

/// The groups of what the unit card is about.
fn portrait_numbers(world: &SimWorld, pid: PlayerId, ctrl: &PlayerControlState) -> Vec<u8> {
    if let Some(squad) = ctrl.focus_order().into_iter().find(|id| world.squads.contains_key(id)) {
        return squad_numbers(ctrl, squad);
    }
    let shown = GroupedStructure::selected(world, pid, ctrl);
    structure_numbers(ctrl, |structure| Some(structure) == shown)
}

/// The groups of the buildings behind a tab over the command card.
fn tab_numbers(world: &SimWorld, pid: PlayerId, ctrl: &PlayerControlState, tab: GuiAction) -> Vec<u8> {
    let of_kind = |id: BuildingId, kind: BuildingKind| world.buildings.iter().any(|b| b.id == id && b.kind == kind);
    structure_numbers(ctrl, |structure| match (structure, tab) {
        (GroupedStructure::Building(id), GuiAction::SelectBaseTab) => of_kind(id, BuildingKind::Hq),
        (GroupedStructure::Building(id), GuiAction::BuildStructure(kind)) => of_kind(id, kind),
        (GroupedStructure::Defense(id), GuiAction::SelectForwardBase) => forward_bases(world, pid).any(|base| base == id),
        _ => false,
    })
}

#[cfg(test)]
#[path = "control_groups_tests.rs"]
mod tests;
