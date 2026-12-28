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
use crate::player_cards::{PlayerCardRegistry, PlayerCardView, PlayerNameLink};

/// Beside the name of a seat.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeatRank {
    /// Before the name of a verified player.
    Star(u8),
    /// `#1 · Lv 15`.
    Rank(u8),
}

/// A player's name, and their rank beside it where there is room, else under it.
pub(super) fn spawn_seat_name(info: &mut ChildBuilder<'_>, slot: u8) {
    let line = Node {
        flex_wrap: FlexWrap::Wrap,
        align_items: AlignItems::Baseline,
        column_gap: Val::Px(7.0),
        ..default()
    };
    info.spawn(line).with_children(|line| {
        text(line, "\u{2605}", 14.0, GO_EDGE, None, SeatRank::Star(slot));
        line.spawn((
            Text::new(""),
            TextFont { font_size: 16.0, ..default() },
            TextColor(PAPER),
            LobbyTextRole::PlayerName(slot),
            PlayerNameLink::default(),
            Interaction::default(),
        ));
        text(line, "", 13.0, GOLD, None, SeatRank::Rank(slot));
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
    if let Some(card) = cards.card_named(name).filter(|card| card.is_known()) {
        return Some(card.clone());
    }
    if me {
        // By the key of this installation, which is proof enough.
        let own = online.my_card.as_ref().map(PlayerCardView::from_card);
        let mut card = own.unwrap_or_else(|| PlayerCardView::new(name, "", 0)).with_career(online.site.career.as_ref());
        card.verified |= online.verified();
        return Some(card);
    }
    if is_default_name(name) {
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
        let (SeatRank::Star(slot) | SeatRank::Rank(slot)) = *part;
        let idx = usize::from(slot);
        let card = person(&lobby, idx)
            .and_then(|name| card_of(name, is_local_human(&lobby, idx), &lobby, online, &cards));
        if let SeatRank::Star(_) = part {
            set_display(&mut node, card.is_some_and(|card| card.verified));
            continue;
        }
        let line = card.as_ref().map(rank_line).unwrap_or_default();
        set_display(&mut node, !line.is_empty());
        set_text(&mut label, line);
    }
}

#[cfg(test)]
#[path = "seat_names_tests.rs"]
mod tests;
