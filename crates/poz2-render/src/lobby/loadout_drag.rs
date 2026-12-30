//! Dragging commanders and bulletins into, between and off the slots of the loadout picker, and
//! what a click on a card or a slot does. A press is a click until the pointer has moved a few
//! pixels, so both happen when the button is let go.
//!
//! One [`Grab`] in the lobby's state is all there is to a drag: the ghost and the lit slots are
//! drawn from it, and a drag without its `Grab` never was.

use crate::ui_button::Interaction;
use std::time::Instant;

use bevy::window::PrimaryWindow;

use super::loadout_slots::{DropMark, SlotBar, clear_slot, drag_loadout_rail, entry_name, slot_entry, swap_slots, sync_loadout_rail};
use super::*;

/// How far the pointer moves before a press is a drag.
const START_PX: f32 = 6.0;
/// Height of the picture under the pointer, and how strong it is drawn.
const GHOST: f32 = 72.0;
pub(super) const GHOST_ART: Color = Color::srgba(1.0, 1.0, 1.0, 0.88);
/// Over the window. The menu of slots (220) is never open during a drag.
const GHOST_Z: i32 = 221;

/// What the pointer went down on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    Card(u8),
    Slot(u8),
}

/// The left button is down on a card or a slot.
#[derive(Debug, Clone, Copy)]
pub(super) struct Grab {
    held: Held,
    /// Where the pointer went down and where it is, in UI pixels.
    from: Vec2,
    at: Vec2,
    /// It has moved far enough: this is a drag.
    moving: bool,
    /// The slot under the pointer.
    over: Option<u8>,
    /// The list it was taken from. A card is only a place on it.
    list: (u8, Faction),
}

/// The last click on a card: a second one soon after is a double click.
#[derive(Debug, Clone, Copy)]
pub(super) struct CardClick {
    card: u8,
    at: Instant,
    /// The slot the card was in before it.
    was_in: Option<u8>,
}

/// The picture that follows the pointer.
#[derive(Component)]
pub(crate) struct DragGhost;

/// Runs the picker's slots. The cards themselves are the lobby's buttons.
pub(crate) struct LoadoutPickerPlugin;

impl Plugin for LoadoutPickerPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, drive_loadout_drag.before(handle_lobby_ui_and_network)).add_systems(
            Update,
            (show_loadout_drag, super::seats::tell_bulletin_hints, super::loadout_slots::dress_army_badges, drag_loadout_rail, sync_loadout_rail, loadout_dossier::sync_loadout_dossier).after(handle_lobby_ui_and_network),
        );
    }
}

// ---------------------------------------------------------------------------------------
// Escape
// ---------------------------------------------------------------------------------------

/// Whether a commander or a bulletin hangs on the pointer.
pub(crate) fn drag_open(state: &LobbyState) -> bool {
    carried(state).is_some()
}

/// Escape's step while [`drag_open`]: the item is back where it came from, and letting the button
/// go does nothing. Whether there was anything to put back.
pub(crate) fn cancel_drag(state: &mut LobbyState) -> bool {
    let carrying = drag_open(state);
    if state.loadout_picker.grab.is_some() {
        state.loadout_picker.grab = None;
    }
    carrying
}

// ---------------------------------------------------------------------------------------
// What is carried, and what the slots make of it
// ---------------------------------------------------------------------------------------

/// The item in hand, if this army can equip it at all.
fn item(state: &LobbyState, held: Held) -> Option<LoadoutEntry> {
    match held {
        Held::Card(index) => card_entry(state, index).filter(|entry| entry.is_playable()),
        Held::Slot(which) => slot_entry(state, which),
    }
}

fn carried(state: &LobbyState) -> Option<LoadoutEntry> {
    let grab = state.loadout_picker.grab.filter(|grab| grab.moving)?;
    item(state, grab.held)
}

/// Whether what is carried can be let go on slot `which`.
fn fits(state: &LobbyState, which: u8) -> bool {
    let own = state.loadout_picker.grab.is_some_and(|grab| grab.held == Held::Slot(which));
    let commander = matches!(carried(state), Some(LoadoutEntry::Commander(_)));
    drag_open(state) && !own && commander == (which < 3)
}

/// The picture under the pointer.
pub(super) fn ghost_symbol(state: &LobbyState) -> Option<&'static str> {
    carried(state).map(entry_symbol)
}

/// Whether slot `which` is where the carried item came from.
pub(super) fn lifted_from(state: &LobbyState, which: u8) -> bool {
    state.loadout_picker.grab.is_some_and(|grab| grab.moving && grab.held == Held::Slot(which))
}

/// Let the carried item go. `off_the_bar`: well clear of the slots.
fn drop_item(state: &mut LobbyState, grab: Grab, off_the_bar: bool) {
    let landed = grab.over.filter(|which| fits(state, *which));
    state.loadout_picker.grab = None;
    // Only two clicks with nothing between them are a double click.
    state.loadout_picker.last_click = None;
    match (grab.held, landed) {
        (Held::Card(index), Some(which)) => equip_card(state, index, which % 3),
        (Held::Slot(from), Some(to)) => swap_slots(state, from, to),
        (Held::Slot(from), None) if off_the_bar => clear_slot(state, from),
        _ => {}
    }
}

fn click(state: &mut LobbyState, held: Held) {
    match held {
        Held::Slot(which) => {
            apply_button(state, LobbyButton::EquippedSlot(which));
            state.loadout_picker.note.clear();
            state.loadout_picker.last_click = None;
        }
        Held::Card(index) => click_card(state, index),
    }
}

fn slot_of(state: &LobbyState, index: u8) -> Option<u8> {
    card_slot_number(state, index).map(|slot| slot - 1)
}

/// One click equips a card or takes it off, as it always did. The second click of a double click
/// never takes it off again: the card ends up equipped, in the slot it had if it had one. No
/// commander slot is ever empty, so there the next slot is up for the next card.
fn click_card(state: &mut LobbyState, index: u8) {
    let first = state.loadout_picker.last_click.take();
    let first = first.filter(|click| click.card == index && start_countdown::is_double_click(Some(click.at)));
    let was_in = slot_of(state, index);
    let Some(first) = first else {
        apply_button(state, LobbyButton::LoadoutCard(index));
        state.loadout_picker.note = match (card_entry(state, index).map(entry_name), slot_of(state, index)) {
            (Some(name), Some(slot)) => format!("{name} equipped in Slot {}.", slot + 1),
            (Some(name), None) if was_in.is_some() => format!("{name} unequipped."),
            // Why it cannot be equipped.
            _ => state.status_text.clone(),
        };
        state.loadout_picker.last_click = Some(CardClick { card: index, at: Instant::now(), was_in });
        return;
    };
    match (first.was_in, was_in) {
        (Some(slot), None) => equip_card(state, index, slot),
        (None, Some(slot)) if state.loadout_tab == 0 => state.loadout_focus = (slot + 1) % 3,
        _ => {}
    }
}

// ---------------------------------------------------------------------------------------
// The pointer
// ---------------------------------------------------------------------------------------

/// Whether the picker is on screen. A drag ends the moment it is not.
fn picker_is_open(state: &LobbyState) -> bool {
    state.open && state.loadout_open && !state.loading_visible
}

/// The right button puts back what is being dragged. Otherwise it empties the slot under the
/// pointer, or opens the slot menu of the card there.
fn right_click(state: &mut LobbyState, on: Option<Held>) {
    if cancel_drag(state) {
        return;
    }
    state.loadout_picker.last_click = None;
    match on {
        Some(Held::Card(index)) => open_loadout_context(state, index),
        Some(Held::Slot(which)) => clear_slot(state, which),
        None => state.loadout_context = None,
    }
}

fn held(button: &LobbyButton) -> Option<Held> {
    match *button {
        LobbyButton::LoadoutCard(index) => Some(Held::Card(index)),
        LobbyButton::EquippedSlot(which) => Some(Held::Slot(which)),
        _ => None,
    }
}

fn holds(node: &ComputedNode, at: &UiGlobalTransform, point: Vec2) -> bool {
    let k = node.inverse_scale_factor();
    !node.is_empty() && Rect::from_center_size(at.translation * k, node.size() * k).contains(point)
}

/// Follow the mouse from the press on a card or slot to where it is let go. A drag ends without
/// a trace when the window, its tab or its army goes, when the game is no longer in front, and on
/// the right button. The right button on a slot clears it.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn drive_loadout_drag(
    mut state: ResMut<LobbyState>,
    mouse: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    scale: Option<Res<UiScale>>,
    pressed: Query<(&LobbyButton, &Interaction), Changed<Interaction>>,
    slots: Query<(&LobbyButton, &Interaction, &ComputedNode, &UiGlobalTransform)>,
    bars: Query<(&ComputedNode, &UiGlobalTransform), With<SlotBar>>,
) {
    let list = (state.loadout_tab, local_faction(&state));
    let window = windows.single().ok();
    let gone = |grab: Grab| grab.list != list || window.is_none_or(|window| !window.focused);
    if state.loadout_picker.grab.is_some_and(|grab| gone(grab) || !picker_is_open(&state)) {
        cancel_drag(&mut state);
    }
    if !picker_is_open(&state) {
        return;
    }
    if mouse.just_pressed(MouseButton::Right) {
        let on = slots.iter().find(|(button, interaction, ..)| **interaction != Interaction::None && held(button).is_some());
        let on = on.and_then(|(button, ..)| held(button));
        right_click(&mut state, on);
        return;
    }
    let pointer = window.and_then(Window::cursor_position).map(|at| at / scale.map_or(1.0, |scale| scale.0).max(0.01));
    if mouse.just_pressed(MouseButton::Left) {
        let down = pressed.iter().filter(|(_, interaction)| **interaction == Interaction::Pressed);
        let at = pointer.unwrap_or_default();
        state.loadout_picker.grab = down
            .filter_map(|(button, _)| held(button))
            .last()
            .map(|held| Grab { held, from: at, at, moving: false, over: None, list });
    }
    let Some(mut grab) = state.loadout_picker.grab else { return };
    if let Some(at) = pointer {
        grab.at = at;
        // A locked card and an empty slot have nothing to carry: that press stays a click.
        grab.moving |= at.distance(grab.from) >= START_PX && item(&state, grab.held).is_some();
    }
    grab.over = pointer.filter(|_| grab.moving).and_then(|at| {
        slots.iter().find_map(|(button, _, node, place)| match button {
            LobbyButton::EquippedSlot(which) if holds(node, place, at) => Some(*which),
            _ => None,
        })
    });
    state.loadout_picker.grab = Some(grab);
    if mouse.just_released(MouseButton::Left) {
        if grab.moving {
            let on_the_bar = pointer.is_some_and(|at| bars.iter().any(|(node, place)| holds(node, place, at)));
            drop_item(&mut state, grab, !on_the_bar);
        } else {
            cancel_drag(&mut state);
            click(&mut state, grab.held);
        }
    } else if !mouse.pressed(MouseButton::Left) {
        // The release went to another window.
        cancel_drag(&mut state);
    }
}

pub(super) fn spawn_ghost(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        DragGhost,
        Node { position_type: PositionType::Absolute, display: Display::None, ..default() },
        GlobalZIndex(GHOST_Z),
        FocusPolicy::Pass,
        Pickable::IGNORE,
    ))
    .with_children(|ghost| spawn_framed_picture(ghost, LoadoutArt::Ghost, GHOST));
}

/// Draw the drag: the picture at the pointer, and the slots that would take it.
#[allow(clippy::type_complexity)]
pub(crate) fn show_loadout_drag(
    state: Res<LobbyState>,
    mut ghosts: Query<(&mut Node, &ComputedNode), (With<DragGhost>, Without<DropMark>)>,
    mut marks: Query<(&DropMark, &mut Node, &mut BackgroundColor), Without<DragGhost>>,
) {
    let grab = state.loadout_picker.grab.filter(|_| drag_open(&state));
    for (mut node, computed) in &mut ghosts {
        set_display(&mut node, grab.is_some());
        if let Some(grab) = grab {
            let corner = grab.at - computed.size() * computed.inverse_scale_factor() * 0.5;
            (node.left, node.top) = (Val::Px(corner.x), Val::Px(corner.y));
        }
    }
    for (mark, mut node, mut fill) in &mut marks {
        set_display(&mut node, fits(&state, mark.0));
        let over = grab.is_some_and(|grab| grab.over == Some(mark.0));
        fill.set_if_neq(BackgroundColor(GO_EDGE.with_alpha(if over { 0.34 } else { 0.10 })));
    }
}

#[cfg(test)]
#[path = "loadout_drag_tests.rs"]
pub(crate) mod tests;
