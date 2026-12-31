//! The strip of portraits on the unit card while several squads are selected (#131): one per
//! squad in the order Tab goes through them, the squad with the focus
//! ([`PlayerControlState::focused_squad`]) framed in gold. A click on a portrait gives its squad
//! the focus and keeps the group; a click on the one that has it selects it alone, and with
//! Shift held a click leaves its squad out.

use crate::ui_button::{Button, Interaction};
use super::*;

/// The portraits the strip has at most. A group with more of them than fit shows those round
/// the focused squad.
const MAX_CELLS: usize = 16;
/// Side of a portrait, and the gap to the next one (UI px).
const CELL_PX: f32 = 24.0;
const CELL_GAP_PX: f32 = 3.0;

const CELL_BG: Color = Color::srgba(0.09, 0.11, 0.14, 0.96);
const FOCUS_BG: Color = Color::srgba(0.34, 0.27, 0.10, 0.98);
const CELL_BORDER: Color = Color::srgba(0.36, 0.40, 0.45, 0.80);
/// The picture of a squad that does not have the focus steps back a little.
const CELL_TINT: Color = Color::srgba(0.72, 0.72, 0.72, 0.90);

/// The row of portraits in the unit card's text column, right under the title: what runs out of
/// room at the foot of the card is never this.
#[derive(Component)]
pub struct SelectionStripRow;

/// Portrait `slot` of the strip, and the squad it stands for now.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionStripCell {
    slot: usize,
    pub squad: Option<SquadId>,
}

/// The picture in portrait `n`.
#[derive(Component)]
pub struct SelectionStripIcon(usize);

/// The health bar along the foot of portrait `n`.
#[derive(Component)]
pub struct SelectionStripHp(usize);

/// The squads the strip shows, with room for `fit` portraits: the group in id order, or the
/// `fit` of them round the focused one. Empty without a group.
fn strip_squads(ctrl: &PlayerControlState, fit: usize) -> Vec<SquadId> {
    let ids = crate::input::sorted_selection(&ctrl.selected);
    if ids.len() < 2 {
        return Vec::new();
    }
    let fit = fit.clamp(1, MAX_CELLS).min(ids.len());
    let at = ctrl.focused_squad().and_then(|focus| ids.iter().position(|id| *id == focus)).unwrap_or(0);
    let from = at.saturating_sub(fit / 2).min(ids.len() - fit);
    ids[from..from + fit].to_vec()
}

fn spawn_selection_strip(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            Node {
                display: Display::None,
                flex_direction: FlexDirection::Row,
                flex_shrink: 0.0,
                column_gap: Val::Px(CELL_GAP_PX),
                margin: UiRect::top(Val::Px(3.0)),
                ..default()
            },
            SelectionStripRow,
        ))
        .with_children(|row| {
            for slot in 0..MAX_CELLS {
                row.spawn((
                    Button,
                    Node {
                        width: Val::Px(CELL_PX),
                        height: Val::Px(CELL_PX),
                        flex_shrink: 0.0,
                        border: UiRect::all(Val::Px(2.0)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(CELL_BG),
                    BorderColor::all(CELL_BORDER),
                    // The border is the frame of the focus: the buttons' own chrome keeps off it.
                    NoChrome,
                    SelectionStripCell { slot, squad: None },
                ))
                .with_children(|cell| {
                    cell.spawn((
                        ImageNode::default(),
                        Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
                        Pickable::IGNORE,
                        SelectionStripIcon(slot),
                    ));
                    cell.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            bottom: Val::Px(0.0),
                            width: Val::Percent(100.0),
                            height: Val::Px(3.0),
                            ..default()
                        },
                        BackgroundColor(SOLDIER_HP_GREEN),
                        Pickable::IGNORE,
                        SelectionStripHp(slot),
                    ));
                });
            }
        })
        .id()
}

/// Keeps the strip, made on first use, in step with the group.
#[allow(clippy::type_complexity)]
pub fn sync_selection_strip(
    mut commands: Commands,
    sim: Res<SimResource>,
    ctrl: Res<PlayerControlState>,
    bank: Option<Res<UiIconBank>>,
    title: Query<&ChildOf, With<SelectedUnitTitleText>>,
    parents: Query<&ChildOf>,
    columns: Query<&ComputedNode>,
    mut rows: Query<(&ChildOf, &mut Node), (With<SelectionStripRow>, Without<SelectionStripCell>, Without<SelectionStripHp>)>,
    mut cells: Query<
        (&mut SelectionStripCell, &mut Node, &mut BackgroundColor, &mut BorderColor),
        (Without<SelectionStripRow>, Without<SelectionStripHp>),
    >,
    mut pictures: Query<(&SelectionStripIcon, &mut ImageNode)>,
    mut bars: Query<
        (&SelectionStripHp, &mut Node, &mut BackgroundColor),
        (Without<SelectionStripRow>, Without<SelectionStripCell>),
    >,
) {
    let Ok((column, mut row)) = rows.single_mut() else {
        // The title shares its line with the army's name, and that line stands in the column.
        if let Some(column) = title.single().ok().and_then(|line| parents.get(line.parent()).ok()) {
            let strip = spawn_selection_strip(&mut commands);
            commands.entity(column.parent()).insert_children(1, &[strip]);
        }
        return;
    };
    // The column takes the width the card has for it, whatever stands in it.
    let width = columns.get(column.parent()).map_or(0.0, |n| n.size().x * n.inverse_scale_factor());
    let shown = strip_squads(&ctrl, ((width + CELL_GAP_PX) / (CELL_PX + CELL_GAP_PX)) as usize);
    set_neq!(row.display, if shown.is_empty() { Display::None } else { Display::Flex });
    let focus = ctrl.focused_squad();
    for (mut cell, mut node, mut bg, mut border) in &mut cells {
        let squad = shown.get(cell.slot).copied();
        if cell.squad != squad {
            cell.squad = squad;
        }
        set_neq!(node.display, if squad.is_some() { Display::Flex } else { Display::None });
        let focused = squad.is_some() && squad == focus;
        set_neq!(bg.0, if focused { FOCUS_BG } else { CELL_BG });
        border.set_if_neq(BorderColor::all(if focused { HUD_GOLD_BRIGHT } else { CELL_BORDER }));
    }
    let world = &sim.world;
    let squad_in = |slot: usize| shown.get(slot).and_then(|id| world.squads.get(id));
    for (icon, mut picture) in &mut pictures {
        let Some(sq) = squad_in(icon.0) else { continue };
        let faction = world.players.get(sq.owner as usize).map_or(Faction::Soviet, |p| p.faction);
        let symbol = roster_icon_for_squad(faction, &sq.retail_squad, sq.role, &sq.display_name, sq.weapon.is_mortar);
        let image = bank.as_deref().and_then(|bank| bank.get(symbol)).unwrap_or_default();
        if picture.image != image {
            picture.image = image;
        }
        set_neq!(picture.color, if focus == Some(sq.id) { Color::WHITE } else { CELL_TINT });
    }
    for (bar, mut node, mut bg) in &mut bars {
        let Some(sq) = squad_in(bar.0) else { continue };
        let left = squad_hp_fraction(sq);
        set_neq!(node.width, Val::Percent(left * 100.0));
        set_neq!(bg.0, soldier_hp_color(left));
    }
}

/// A press on a portrait of the strip. The strip owns the pointer while it is hovered, so the
/// press never also starts a drag box or drops the group on the battlefield.
pub fn handle_selection_strip_clicks(
    mut ctrl: ResMut<PlayerControlState>,
    mut sfx: MessageWriter<GameSfx>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    cells: Query<(&Interaction, &SelectionStripCell, &Node)>,
    pressed: Query<(&Interaction, &SelectionStripCell), Changed<Interaction>>,
) {
    let hovered = cells.iter().any(|(i, _, node)| *i != Interaction::None && node.display != Display::None);
    crate::input::claim_ui_pointer(&mut ctrl, hovered);
    // One press, one step: the button held down does not go on to select the squad alone.
    let press = pressed.iter().find(|(i, _)| **i == Interaction::Pressed).and_then(|(_, cell)| cell.squad);
    let Some(id) = press.filter(|id| ctrl.selected.contains(id)) else {
        return;
    };
    if keys.is_some_and(|keys| crate::input::shift_held(&keys)) {
        crate::input::toggle_squad(&mut ctrl, id);
    } else if ctrl.focused_squad() == Some(id) {
        crate::input::select_only_squad(&mut ctrl, id);
    } else {
        ctrl.focus_on(id);
    }
    sfx.write(GameSfx::UiClick);
}

#[cfg(test)]
#[path = "selection_strip_tests.rs"]
mod tests;
