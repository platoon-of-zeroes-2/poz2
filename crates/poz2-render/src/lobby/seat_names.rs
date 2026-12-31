//! The people on the seat cards: a click on a name opens their player card, and beside the name
//! stands what the ladder makes of them.
//!
//! A server's room says so itself ([`PlayerCardRegistry`]). In a match between friends, on the
//! local network or against the AI nobody does, and the community site is asked by name. A name
//! is no proof of who somebody is: such a seat gets a rank, and never the star of a verified
//! player.

use poz2_net::position_label;

use super::online::OnlineState;
use super::profile_setup::is_default_name;
use super::widgets::{set_color, set_text, text};
use super::*;
use crate::ui_button::Interaction;
use crate::player_cards::{PlayerCardRegistry, PlayerCardView, PlayerNameLink};
use crate::player_names::is_own_name;

/// Around the name of a seat.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeatRank {
    /// Before the name of a verified player.
    Star(u8),
    /// `#1 · Lv 15`.
    Rank(u8),
    /// Between the rank and what the seat is doing, while both are there.
    Dot(u8),
}

/// Height of the line under a name.
const SEAT_LINE_H: f32 = 16.0;

/// A player's name, and under it their rank and what the seat is doing. Each line is as wide as
/// the card allows: a line sized by its own text comes out too low where the text has to wrap,
/// and the next one is drawn over it.
pub(super) fn spawn_seat_name(info: &mut ChildSpawnerCommands<'_>, slot: u8) {
    let line = || Node {
        width: Val::Percent(100.0),
        align_items: AlignItems::Baseline,
        column_gap: Val::Px(7.0),
        ..default()
    };
    info.spawn(line()).with_children(|line| {
        text(line, "\u{2605}", 14.0, GO_EDGE, None, SeatRank::Star(slot));
        line.spawn((
            Text::new(""),
            TextFont { font_size: FontSize::Px(20.0), ..default() },
            TextColor(PAPER),
            LobbyTextRole::PlayerName(slot),
            PlayerNameLink::default(),
            Interaction::default(),
        ));
    });
    // As high without a word in it: a room says something of every seat, a match of one's own
    // of none, and the name stands where it stood.
    info.spawn(Node { min_height: Val::Px(SEAT_LINE_H), ..line() }).with_children(|line| {
        text(line, "", 13.0, GOLD, None, SeatRank::Rank(slot));
        text(line, "\u{b7}", 13.0, MUTED, None, SeatRank::Dot(slot));
        plain_text(line, "", 11.0, MUTED, LobbyTextRole::SeatLine(slot));
        plain_text(line, "", 11.0, MUTED, LobbyTextRole::SeatOwner(slot));
    });
}

/// The person on seat `idx`, who may have no name yet.
fn person(state: &LobbyState, idx: usize) -> Option<&str> {
    match &state.lobby.slots.get(idx)?.controller {
        SlotController::Human { name, .. } => Some(name.trim()).filter(|name| !name.is_empty()),
        _ => None,
    }
}

/// `#1 · Lv 15`, without what is not known.
fn rank_line(card: &PlayerCardView) -> String {
    let place = card.position.or(card.best_position).map(position_label);
    let level = (card.rank > 0).then(|| format!("Lv {}", card.rank.min(poz2_net::MAX_RANK_LEVEL)));
    let parts: Vec<String> = [place, level].into_iter().flatten().collect();
    parts.join(" \u{b7} ")
}

/// What is known about the person called `name`, asking the site when that is nothing yet.
fn card_of(name: &str, me: bool, state: &LobbyState, online: &mut OnlineState, cards: &PlayerCardRegistry) -> Option<PlayerCardView> {
    let card = cards.card_named(name);
    if let Some(card) = card.filter(|card| card.is_known()) {
        return Some(card.clone());
    }
    let name = &card.map_or_else(|| name.to_string(), PlayerCardView::full_name);
    if me {
        // By the key of this installation, which is proof enough.
        let own = online.my_card.as_ref().map(PlayerCardView::from_card);
        let mut card = own.unwrap_or_else(|| PlayerCardView::new(name, "", 0)).with_career(online.site.career.as_ref());
        card.verified |= online.verified();
        return Some(card);
    }
    // What the site has under the name of the player here is their own record.
    if is_default_name(name) || is_own_name(name, state) {
        return None;
    }
    if online.site.career_of(name, state).is_none() {
        // Not written to for a question that is out already: the panels sync on a change.
        online.site.want(name, state);
        return None;
    }
    let card = PlayerCardView::new(name, "", 0).with_career(online.site.career_of(name, state));
    Some(PlayerCardView { verified: false, ..card })
}

pub(crate) fn sync_seat_names(
    lobby: Res<LobbyState>,
    online: Option<ResMut<OnlineState>>,
    cards: Option<Res<PlayerCardRegistry>>,
    mut links: Query<(&LobbyTextRole, &Interaction, &mut PlayerNameLink, &mut TextColor)>,
    mut ranks: Query<(&SeatRank, &mut Text, &mut Node)>,
    mut asked: Local<bool>,
) {
    if !lobby.open {
        return;
    }
    for (role, over, mut link, mut tint) in &mut links {
        let LobbyTextRole::PlayerName(slot) = role else { continue };
        let name = person(&lobby, usize::from(*slot)).unwrap_or_default();
        if link.0 != name {
            link.0 = name.to_string();
        }
        let lit = !name.is_empty() && *over != Interaction::None;
        set_color(&mut tint, if lit { GOLD } else { PAPER });
    }
    let (Some(mut online), Some(cards)) = (online, cards) else { return };
    let online = online.bypass_change_detection();
    if !std::mem::replace(&mut asked, true) && online.site.career.is_none() {
        online.site.ask_own(&lobby);
    }
    for (part, mut label, mut node) in &mut ranks {
        let (SeatRank::Star(slot) | SeatRank::Rank(slot) | SeatRank::Dot(slot)) = *part;
        let idx = usize::from(slot);
        let card = person(&lobby, idx)
            .and_then(|name| card_of(name, is_local_human(&lobby, idx), &lobby, online, &cards));
        if let SeatRank::Star(_) = part {
            set_display(&mut node, card.is_some_and(|card| card.verified));
            continue;
        }
        let line = card.as_ref().map(rank_line).unwrap_or_default();
        if let SeatRank::Dot(_) = part {
            set_display(&mut node, !line.is_empty() && !seat_line(&lobby, idx).0.is_empty());
            continue;
        }
        set_display(&mut node, !line.is_empty());
        set_text(&mut label, line);
    }
}

#[cfg(test)]
#[path = "seat_names_tests.rs"]
mod tests;
