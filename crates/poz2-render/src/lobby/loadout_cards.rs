//! The commander and bulletin cards of the loadout picker: a dossier in the colour of its army,
//! with the picture, the full name, a status badge and the whole description, wrapped.
//!
//! A card is as tall as its text. The cards of one row stretch to the tallest of them.

use super::*;

/// Every card is this wide, so the rows of the picker line up.
pub(super) const CARD_W: f32 = 300.0;
/// Room for the picture and its frame; more text makes the card taller.
pub(super) const CARD_MIN_H: f32 = 104.0;
/// Height of the picture. Its width follows the sprite: portraits are 3:4, bulletin icons square.
const PORTRAIT: f32 = 72.0;

/// The badge of a card: `Equipped`, `Supported`, or why it does nothing.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CardBadge(u8);

pub(super) fn card_node() -> Node {
    Node {
        width: Val::Px(CARD_W),
        min_height: Val::Px(CARD_MIN_H),
        flex_grow: 0.0,
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::FlexStart,
        padding: UiRect { left: Val::Px(10.0), right: Val::Px(10.0), top: Val::Px(11.0), bottom: Val::Px(9.0) },
        column_gap: Val::Px(10.0),
        ..default()
    }
}

pub(super) fn spawn_loadout_card(parent: &mut ChildBuilder<'_>, index: u8) {
    parent
        .spawn((
            Button,
            LobbyButton::LoadoutCard(index),
            Chrome::Slot(Side::Neutral),
            card_node(),
            BackgroundColor(ROW_BG),
            BorderColor(STEEL_EDGE),
            FocusPolicy::Block,
        ))
        .with_children(|card| {
            spawn_framed_picture(card, LoadoutArt::Card(index), PORTRAIT);
            card.spawn((
                Node {
                    flex_grow: 1.0,
                    flex_shrink: 1.0,
                    flex_basis: Val::Px(0.0),
                    min_width: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::FlexStart,
                    row_gap: Val::Px(4.0),
                    ..default()
                },
                FocusPolicy::Pass,
            ))
            .with_children(|lines| {
                caption(lines, 14.0, PAPER, LobbyTextRole::LoadoutCardTitle(index));
                lines
                    .spawn((
                        CardBadge(index),
                        Node { padding: UiRect::axes(Val::Px(6.0), Val::Px(1.0)), flex_shrink: 0.0, ..default() },
                        BackgroundColor(Color::NONE),
                        NoChrome,
                        FocusPolicy::Pass,
                    ))
                    .with_children(|badge| plain_text(badge, "", 11.0, PAPER, LobbyTextRole::LoadoutMark(index)));
                caption(lines, 12.0, MUTED, LobbyTextRole::LoadoutCardSummary(index));
            });
        });
}

/// Text that wraps inside the card and is never cut.
fn caption(parent: &mut ChildBuilder<'_>, size: f32, color: Color, role: LobbyTextRole) {
    parent.spawn((
        Text::new(""),
        TextFont { font_size: size, ..default() },
        TextLayout::new(JustifyText::Left, LineBreak::WordBoundary),
        TextColor(color),
        role,
        BodyText,
        Node { width: Val::Percent(100.0), flex_shrink: 0.0, ..default() },
        FocusPolicy::Pass,
        PickingBehavior::IGNORE,
    ));
}

/// What the badge of a card says, its colour and the plate under it.
pub(super) fn card_badge(state: &LobbyState, index: u8) -> (String, Color, Color) {
    const DARK: Color = Color::srgb(0.10, 0.08, 0.04);
    const LOCKED_PLATE: Color = Color::srgb(0.27, 0.15, 0.13);
    const PLAIN_PLATE: Color = Color::srgb(0.17, 0.20, 0.22);
    const GOOD_PLATE: Color = Color::srgb(0.16, 0.26, 0.17);
    let Some(entry) = card_entry(state, index) else {
        return (String::new(), MUTED, Color::NONE);
    };
    if let Some(slot) = card_slot_number(state, index) {
        return (format!("Equipped - Slot {slot}"), DARK, GOLD);
    }
    match entry {
        LoadoutEntry::RetailBulletin(_, support) if support.lock_reason().is_some() => {
            ("Unavailable".to_string(), PAPER, LOCKED_PLATE)
        }
        LoadoutEntry::RetailBulletin(_, support) if support.inert_reason().is_some() => {
            ("No effect here".to_string(), PAPER, PLAIN_PLATE)
        }
        LoadoutEntry::Commander(row) if !row.is_playable() => ("Locked".to_string(), PAPER, LOCKED_PLATE),
        _ => ("Supported".to_string(), PAPER, GOOD_PLATE),
    }
}

/// The picker's cards and slots and the tiles on the seats wear the side of their army, and each badge
/// its plate. Nothing is touched that already looks right.
pub(crate) fn dress_loadout_cards(
    state: Res<LobbyState>,
    mut cards: Query<(&LobbyButton, &mut Chrome)>,
    mut badges: Query<(&CardBadge, &mut BackgroundColor)>,
) {
    if !state.is_changed() {
        return;
    }
    let own = Side::of(local_faction(&state).code());
    for (button, mut chrome) in &mut cards {
        let side = match *button {
            LobbyButton::LoadoutCard(_) | LobbyButton::EquippedSlot(_) => own,
            LobbyButton::LoadoutChip { slot, .. } => Side::of(slot_code(&state, slot)),
            _ => continue,
        };
        chrome.set_if_neq(Chrome::Slot(side));
    }
    if !state.loadout_open {
        return;
    }
    for (badge, mut plate) in &mut badges {
        plate.set_if_neq(BackgroundColor(card_badge(&state, badge.0).2));
    }
}

#[cfg(test)]
#[path = "loadout_cards_tests.rs"]
mod tests;
