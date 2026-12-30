//! The commander and bulletin cards of the loadout picker: the picture, the full name under it, and
//! a badge on those that are equipped or do nothing. What they do is in the dossier beside them
//! ([`super::loadout_dossier`]).
//!
//! A card is as tall as its text. The cards of one row stretch to the tallest of them.

use crate::ui_button::Button;
use super::*;

/// Every card is this wide, so the rows of the picker line up: seven of them at 1080p.
pub(super) const CARD_W: f32 = 172.0;
/// Height of the picture. Its width follows the sprite.
const PORTRAIT: f32 = 128.0;
const BULLETIN: f32 = 72.0;

/// The badge of a card: `Equipped`, or why it does nothing.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CardBadge(u8);

pub(super) fn card_node() -> Node {
    Node {
        width: Val::Px(CARD_W),
        flex_grow: 0.0,
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        padding: UiRect::axes(Val::Px(6.0), Val::Px(8.0)),
        border: UiRect::all(Val::Px(1.0)),
        row_gap: Val::Px(5.0),
        ..default()
    }
}

pub(super) fn spawn_loadout_card(parent: &mut ChildSpawnerCommands<'_>, index: u8) {
    let picture = if usize::from(index) < COMMANDER_SLOTS { PORTRAIT } else { BULLETIN };
    parent
        .spawn((
            Button,
            LobbyButton::LoadoutCard(index),
            ThemedButton::Card(Side::Neutral),
            Chrome::Slot(Side::Neutral),
            card_node(),
            BackgroundColor(ROW_BG),
            BorderColor::all(STEEL_EDGE),
            FocusPolicy::Block,
        ))
        .with_children(|card| {
            spawn_framed_picture(card, LoadoutArt::Card(index), picture);
            card.spawn((
                Text::new(""),
                TextFont { font_size: FontSize::Px(15.0), ..default() },
                TextLayout::new(Justify::Center, LineBreak::WordBoundary),
                TextColor(PAPER),
                LobbyTextRole::LoadoutCardTitle(index),
                BodyText,
                Face::Strong,
                // It fills the card, so the badges of a row are on one line at the bottom.
                Node { max_width: Val::Percent(100.0), flex_grow: 1.0, flex_shrink: 0.0, ..default() },
                FocusPolicy::Pass,
                Pickable::IGNORE,
            ));
            card.spawn((
                CardBadge(index),
                Node {
                    padding: UiRect::axes(Val::Px(6.0), Val::Px(1.0)),
                    flex_shrink: 0.0,
                    display: Display::None,
                    ..default()
                },
                SteelBox::plain(),
                BackgroundColor(Color::NONE),
                FocusPolicy::Pass,
            ))
            .with_children(|badge| plain_text(badge, "", 13.0, PAPER, LobbyTextRole::LoadoutMark(index)));
        });
}

const SUPPORTED: &str = "Supported";
/// Letters on the gold of a badge.
pub(crate) const BADGE_INK: Color = Color::srgb(0.10, 0.08, 0.04);

/// What the badge of a card says, its colour and the plate under it.
pub(super) fn card_badge(state: &LobbyState, index: u8) -> (String, Color, Color) {
    const LOCKED_PLATE: Color = Color::srgb(0.27, 0.15, 0.13);
    const PLAIN_PLATE: Color = Color::srgb(0.17, 0.20, 0.22);
    const GOOD_PLATE: Color = Color::srgb(0.16, 0.26, 0.17);
    let Some(entry) = card_entry(state, index) else {
        return (String::new(), MUTED, Color::NONE);
    };
    if let Some(slot) = card_slot_number(state, index) {
        return (format!("Equipped - Slot {slot}"), BADGE_INK, GOLD);
    }
    match entry {
        LoadoutEntry::RetailBulletin(_, support) if support.lock_reason().is_some() => {
            ("Unavailable".to_string(), PAPER, LOCKED_PLATE)
        }
        LoadoutEntry::RetailBulletin(_, support) if support.inert_reason().is_some() => {
            ("No effect here".to_string(), MUTED, PLAIN_PLATE)
        }
        LoadoutEntry::Commander(row) if !row.is_playable() => ("Locked".to_string(), PAPER, LOCKED_PLATE),
        _ => (SUPPORTED.to_string(), PAPER, GOOD_PLATE),
    }
}

/// The picker's cards and slots and the tiles on the seats wear the side of their army, and each badge
/// its plate. Nothing is touched that already looks right.
pub(crate) fn dress_loadout_cards(
    state: Res<LobbyState>,
    mut cards: Query<(&LobbyButton, &mut ThemedButton, Option<&mut Chrome>)>,
    mut badges: Query<(&CardBadge, &mut BackgroundColor, &mut Node)>,
) {
    if !state.is_changed() {
        return;
    }
    let own = Side::of(local_faction(&state).code());
    for (button, mut look, chrome) in &mut cards {
        let side = match *button {
            LobbyButton::LoadoutCard(_) | LobbyButton::EquippedSlot(_) => own,
            LobbyButton::LoadoutChip { slot, .. } => Side::of(slot_code(&state, slot)),
            _ => continue,
        };
        let chip = matches!(button, LobbyButton::LoadoutChip { .. });
        look.set_if_neq(if chip { ThemedButton::Kit(side) } else { ThemedButton::Card(side) });
        if let Some(mut chrome) = chrome {
            chrome.set_if_neq(Chrome::Slot(side));
        }
    }
    if !state.loadout_open {
        return;
    }
    for (badge, mut plate, mut node) in &mut badges {
        let (says, _, color) = card_badge(&state, badge.0);
        plate.set_if_neq(BackgroundColor(color));
        // That a card works needs no saying.
        set_display(&mut node, !says.is_empty() && says != SUPPORTED);
    }
}

#[cfg(test)]
#[path = "loadout_cards_tests.rs"]
mod tests;
