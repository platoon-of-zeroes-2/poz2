//! Hovering a commander in the lobby shows the in-match commander card (BUG-294).

use super::*;
use crate::ui_button::Interaction;
use crate::gui::{CommanderCardHost, CommanderCardParts};

/// Above every lobby sheet, under the loading screen.
pub(super) const LOBBY_COMMANDER_CARD_Z: i32 = 236;
const CARD_EDGE_GAP: f32 = 24.0;

/// The lobby's commander card.
#[derive(Component)]
pub struct LobbyCommanderCard;

pub(super) fn spawn_lobby_commander_card(commands: &mut Commands) {
    commands
        .spawn((
            crate::gui::commander_card_node(),
            BackgroundColor(crate::gui::COMMANDER_CARD_BG),
            BorderColor::all(crate::gui::COMMANDER_CARD_EDGE),
            ZIndex(LOBBY_COMMANDER_CARD_Z),
            GlobalZIndex(LOBBY_COMMANDER_CARD_Z),
            FocusPolicy::Pass,
            Pickable::IGNORE,
            LobbyCommanderCard,
            Chrome::Plate(Plate::Tooltip),
        ))
        .with_children(|card| crate::gui::spawn_commander_card_body(card, CommanderCardHost::Lobby));
}

/// The commander a lobby control shows, with the card's line under the name.
pub(super) fn commander_of_button(state: &LobbyState, button: LobbyButton) -> Option<(&'static RetailCommander, String)> {
    let (row, what) = match button {
        LobbyButton::LoadoutChip { slot, which } if which < 3 && !is_local_human(state, usize::from(slot)) => {
            let row = seats::mate_commander(state, slot, which)?;
            (row, format!("{}'s commander", player_name_text(state, slot).0))
        }
        LobbyButton::LoadoutChip { which, .. } | LobbyButton::EquippedSlot(which) if which < 3 => {
            let row = slot_retail_commander(state, usize::from(which))?;
            (row, format!("Slot {} of your loadout. Click to change it", which + 1))
        }
        LobbyButton::LoadoutCard(index) => {
            let Some(LoadoutEntry::Commander(row)) = card_entry(state, index) else { return None };
            let what = match card_slot_number(state, index) {
                Some(slot) => format!("Equipped in slot {slot}. Click to remove it"),
                None if row.is_playable() => "Click to equip".to_string(),
                None => format!("Locked: {} of 5 abilities work in this build", row.available_slots()),
            };
            (row, what)
        }
        _ => return None,
    };
    Some((row, format!("{}  |  {what}", row.faction.display_name())))
}

/// Show the commander card for the chip, loadout slot, picker card or War Room card under the
/// pointer, in the half of the window the pointer is not in.
#[allow(clippy::too_many_arguments)]
pub fn sync_lobby_commander_card(
    lobby: Res<LobbyState>,
    sim: Option<Res<crate::SimResource>>,
    icons: Option<Res<UiIconBank>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    hover_q: Query<(&Interaction, &LobbyButton)>,
    online: Option<Res<online::OnlineState>>,
    war_q: Query<(&Interaction, &war_room::WarCard)>,
    dossiers: Query<(), With<loadout_dossier::LoadoutDossier>>,
    mut card_q: Query<&mut Node, With<LobbyCommanderCard>>,
    mut parts: CommanderCardParts,
    mut shown: Local<Option<(u32, String)>>,
) {
    let Ok(mut card) = card_q.single_mut() else { return };
    let hovered = (lobby.open && lobby.loadout_context.is_none() && !loadout_drag::drag_open(&lobby))
        .then(|| {
            hover_q
                .iter()
                .filter(|(i, _)| matches!(**i, Interaction::Hovered | Interaction::Pressed))
                // The picker has a dossier for its own.
                .filter(|(_, button)| {
                    dossiers.is_empty() || !matches!(button, LobbyButton::LoadoutCard(_) | LobbyButton::EquippedSlot(_))
                })
                .find_map(|(_, button)| commander_of_button(&lobby, *button))
        })
        .flatten()
        .or_else(|| {
            let online = online.as_deref().filter(|online| online.automatch_open && lobby.open)?;
            let (_, on) = war_q.iter().find(|(i, _)| **i != Interaction::None)?;
            let row = war_room::commander_on(&lobby, online, *on)?;
            Some((row, format!("{}  |  Slot {} of your loadout", row.faction.display_name(), on.0 + 1)))
        });
    set_display(&mut card, hovered.is_some());
    let Some((row, subtitle)) = hovered else {
        *shown = None;
        return;
    };
    let low = windows
        .single()
        .ok()
        .and_then(|w| w.cursor_position().map(|c| c.y > w.height() * 0.5))
        .unwrap_or(true);
    let (top, bottom) = if low { (Val::Px(CARD_EDGE_GAP), Val::Auto) } else { (Val::Auto, Val::Px(CARD_EDGE_GAP)) };
    if (card.top, card.bottom) != (top, bottom) {
        (card.top, card.bottom) = (top, bottom);
    }
    let key = (row.server_id, subtitle);
    if shown.as_ref() == Some(&key) {
        return;
    }
    let preview = crate::gui::commander_preview_of(sim.as_deref().map(|s| &s.world.stats), row);
    let none = UiIconBank::default();
    parts.fill(CommanderCardHost::Lobby, &preview, &key.1, icons.as_deref().unwrap_or(&none));
    *shown = Some(key);
}
