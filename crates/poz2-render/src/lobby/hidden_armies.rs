//! Armies stay secret in an online lobby: until the match starts, an enemy player's seat
//! shows a `?` badge and "Hidden" where a teammate's shows the army. The loading screen
//! reveals everyone ([`super::loading_screen`]).
//!
//! Both session (`poz2-server`) lobbies ([`poz2_net::SessionLobby::viewed_from_team`]) and
//! LAN/room-code host lobbies (`NetHost::lobby_for`) scrub enemy human factions on the wire
//! before match start, and this module keeps them hidden in the UI as well.

use super::team_sides::team_side;
use super::*;

/// What a hidden army's label reads.
pub(super) const HIDDEN_LABEL: &str = "Hidden";
/// What a hidden army's badge reads.
pub(super) const HIDDEN_BADGE: &str = "?";

/// Seat `idx` belongs to a player of the other team in an online lobby whose match has not
/// started. CPU seats and open seats are the host's to set up and stay in view.
pub(super) fn army_hidden(state: &LobbyState, idx: usize) -> bool {
    let Some(seat) = state.lobby.slots.get(idx) else { return false };
    if state.session_view.is_some() {
        return session_view::army_withheld(state, idx);
    }
    if matches!(state.net, NetMode::Offline) || state.lobby.started {
        return false;
    }
    let me = match &state.net {
        // Not seated yet: nobody's teammate.
        NetMode::Client { assigned_player_id: None, .. } => None,
        _ => state.lobby.slots.get(local_slot_index(state)),
    };
    matches!(seat.controller, SlotController::Human { .. }) && me.is_none_or(|me| me.team != seat.team)
}

/// The side `team` is seen to fight on: unknown while one of its armies is hidden.
pub(super) fn shown_team_side(state: &LobbyState, team: u8) -> TeamSide {
    let hidden = (0..state.lobby.slots.len()).any(|i| state.lobby.slots[i].team == team && army_hidden(state, i));
    if hidden { TeamSide::Mixed } else { team_side(&state.lobby, team) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosting(size: usize) -> LobbyState {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        resize_slots(&mut state.lobby, size, "Me");
        state.host_bind_addr = "127.0.0.1:0".into();
        host_match(&mut state);
        assert!(matches!(state.net, NetMode::Host(_)), "{}", state.status_text);
        for (i, name) in ["Me", "Foe", "Friend"].into_iter().enumerate().take(size) {
            state.lobby.slots[i].controller = SlotController::Human { name: name.into(), connected: true };
        }
        state.lobby.slots[1].faction_code = "british".into();
        state
    }

    #[test]
    fn an_enemy_players_army_is_hidden_and_a_teammates_is_not() {
        let mut state = hosting(4);
        assert!(!army_hidden(&state, 0) && !army_hidden(&state, 2), "own team in view");
        assert!(army_hidden(&state, 1), "the enemy player's army is secret");
        let text = |state: &LobbyState, role| role_text(state, &[], role).0;
        assert_eq!(text(&state, LobbyTextRole::Faction(1)), HIDDEN_LABEL);
        assert_eq!(text(&state, LobbyTextRole::FactionBadge(1)), HIDDEN_BADGE);
        assert_ne!(text(&state, LobbyTextRole::Faction(2)), HIDDEN_LABEL);
        assert_eq!(text(&state, LobbyTextRole::TeamTitle(1)), "TEAM 2", "the title does not name the side");
        assert_eq!(badge_color(&state, 1), STEEL_EDGE);
        assert_eq!(button_style(&state, &[], LobbyButton::Faction(1)).1, STEEL_EDGE);
        assert_eq!(
            button_style(&state, &[], LobbyButton::Team(1)).0,
            button_style(&state, &[], LobbyButton::Team(2)).0,
            "the button to move them does not name the side"
        );

        // The host cannot peek through the army picker either.
        apply_button(&mut state, LobbyButton::Faction(1));
        assert_eq!(state.faction_picker_slot, None);

        // The match start shows everyone.
        state.lobby.started = true;
        assert!(!army_hidden(&state, 1));
        assert_eq!(text(&state, LobbyTextRole::Faction(1)), "British");
    }

    #[test]
    fn a_skirmish_and_a_cpu_seat_hide_nothing() {
        let mut state = hosting(4);
        state.lobby.slots[1].controller = SlotController::TacticalAi;
        state.lobby.slots[3].controller = SlotController::Empty;
        assert!((0..4).all(|i| !army_hidden(&state, i)), "the host set the CPU up");
        state.net = NetMode::Offline;
        state.lobby.slots[1].controller = SlotController::Human { name: "Foe".into(), connected: true };
        assert!(!army_hidden(&state, 1));
    }
}
