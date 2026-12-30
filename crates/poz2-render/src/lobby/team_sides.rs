//! Either team may field any army (BUG-298): team titles and colours follow the armies seated
//! there, and Swap Sides moves the teams across.

use super::*;

/// What a team's armies have in common.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TeamSide {
    Allies,
    Axis,
    /// Armies of both alliances, or none at all.
    Mixed,
}

impl TeamSide {
    pub(super) fn of<'a>(codes: impl IntoIterator<Item = &'a str>) -> Self {
        let mut side = None;
        for faction in codes.into_iter().filter_map(Faction::from_code) {
            let next = if faction.is_allies() { Self::Allies } else { Self::Axis };
            if side.is_some_and(|s| s != next) {
                return Self::Mixed;
            }
            side = Some(next);
        }
        side.unwrap_or(Self::Mixed)
    }

    pub(super) fn color(self) -> Color {
        match self {
            Self::Allies => ALLIES,
            Self::Axis => AXIS,
            Self::Mixed => WEATHERED_STEEL,
        }
    }

    pub(super) fn plate_side(self) -> Side {
        match self {
            Self::Allies => Side::Allies,
            Self::Axis => Side::Axis,
            Self::Mixed => Side::Neutral,
        }
    }

    /// The army a new seat on this side starts with.
    fn default_code(self, team: u8) -> &'static str {
        match self {
            Self::Allies => Faction::Soviet.code(),
            Self::Axis => Faction::Wehrmacht.code(),
            Self::Mixed => default_faction(team),
        }
    }
}

/// The side `team` fights on: by its seated players, or by its open seats' armies while
/// nobody sits there.
pub(super) fn team_side(lobby: &MatchLobbyConfig, team: u8) -> TeamSide {
    let of_team = || lobby.slots.iter().filter(move |s| s.team == team);
    let seated = || of_team().filter(|s| !matches!(s.controller, SlotController::Empty));
    if seated().next().is_some() {
        TeamSide::of(seated().map(|s| s.faction_code.as_str()))
    } else {
        TeamSide::of(of_team().map(|s| s.faction_code.as_str()))
    }
}

/// `TEAM 1 (AXIS)`, or plain `TEAM 1` for a mixed team.
pub(super) fn team_title(team: u8, side: TeamSide) -> String {
    let n = team + 1;
    match side {
        TeamSide::Allies => format!("TEAM {n} (ALLIES)"),
        TeamSide::Axis => format!("TEAM {n} (AXIS)"),
        TeamSide::Mixed => format!("TEAM {n}"),
    }
}

/// The army a seat added to `team` starts with, so it joins its teammates' side.
pub(super) fn new_seat_faction(lobby: &MatchLobbyConfig, team: u8) -> &'static str {
    team_side(lobby, team).default_code(team)
}

/// Swap Sides: the local player fights from the other end of the map. Offline every player moves
/// to the mirrored seat with their army and CPU level, and Team 2's seat is at the other end
/// already: turning the map round as well would bring them back to where they were. A host
/// cannot reseat connected players two at a time, so there the armies trade places and the map
/// is turned round ([`poz2_net::MapSides`]). A session's server does the same to its map; there
/// each player picks their own army.
pub(super) fn swap_sides(state: &mut LobbyState) {
    if state.session_view.is_some() {
        session_view::swap_map_sides(state);
        return;
    }
    match &state.net {
        NetMode::Client { .. } => {
            state.status_text = "Only the host can swap sides.".into();
            return;
        }
        NetMode::Offline => {
            for pair in 0..state.lobby.slots.len() / 2 {
                let (a, b) = (pair * 2, pair * 2 + 1);
                state.lobby.slots.swap(a, b);
                let team = state.lobby.slots[a].team;
                state.lobby.slots[a].team = state.lobby.slots[b].team;
                state.lobby.slots[b].team = team;
            }
            // The start shown is the start played: no coin toss after a choice.
            state.lobby.map_sides_randomized = false;
            state.status_text = "The teams swapped sides.".into();
        }
        NetMode::Host(host) => {
            // Seats move between places: each team's players in order, found by id in the
            // lobby as the host has it this moment.
            let lobby = host.lobby();
            let ids = |team: u8| lobby.slots.iter().filter(move |s| s.team == team).map(|s| s.player_id);
            let place = |id: u8| lobby.slots.iter().position(|s| s.player_id == id);
            for (a, b) in ids(0).zip(ids(1)) {
                let (Some(a), Some(b)) = (place(a), place(b)) else { continue };
                for (to, from) in [(a, b), (b, a)] {
                    let seat = &lobby.slots[to];
                    host.update_slot(to, lobby.slots[from].faction_code.clone(), seat.team, seat.controller.clone());
                }
            }
            host.set_map_sides(map_sides(!lobby.swap_map_sides));
            pull_host_lobby(state);
            state.status_text = "The teams swapped armies and map sides.".into();
        }
    }
    // Claimed starts belong to the side of the map the player just left.
    state.team_start_picks.clear();
    reconcile_loadout(state);
}

/// The setting that puts Team 1 at the map's second side, or at its first.
pub(super) fn map_sides(swapped: bool) -> poz2_net::MapSides {
    if swapped { poz2_net::MapSides::Swapped } else { poz2_net::MapSides::Standard }
}

/// The side of a drafted team, from the lobby seats of its players.
pub(super) fn draft_side(lobby: &MatchLobbyConfig, ids: &[PlayerId]) -> TeamSide {
    let seats = lobby.slots.iter().filter(|s| ids.contains(&s.player_id));
    TeamSide::of(seats.map(|s| s.faction_code.as_str()))
}

/// The armies a finished draft fields: Team 1 fights on its captain's side, Team 2 on the
/// other.
pub(super) fn draft_sides(old: &[LobbySlot], team1: &[PlayerId]) -> [TeamSide; 2] {
    let captain = team1
        .iter()
        .filter_map(|id| old.iter().find(|s| s.player_id == *id))
        .find(|s| matches!(s.controller, SlotController::Human { .. }))
        .map(|s| TeamSide::of([s.faction_code.as_str()]));
    if captain == Some(TeamSide::Axis) {
        [TeamSide::Axis, TeamSide::Allies]
    } else {
        [TeamSide::Allies, TeamSide::Axis]
    }
}

/// `code` when its army fights on `side`, otherwise that side's default army.
pub(super) fn fit_side(code: &str, side: TeamSide, team: u8) -> String {
    if side == TeamSide::Mixed || TeamSide::of([code]) == side {
        code.to_string()
    } else {
        side.default_code(team).to_string()
    }
}

/// The line under a team's name, in a theme without banners.
#[derive(Component, Clone, Copy, Debug)]
pub struct LobbyTeamLine(pub u8);

/// Team headers take the colour of the side seated under them.
pub(crate) fn sync_team_header_colors(
    lobby: Res<LobbyState>,
    mut header_q: Query<(&LobbyTeamHeader, &mut BackgroundColor)>,
    mut lines: Query<(&LobbyTeamLine, &mut Skin)>,
) {
    for (header, mut bg) in &mut header_q {
        bg.set_if_neq(BackgroundColor(hidden_armies::shown_team_side(&lobby, header.0).color().with_alpha(0.88)));
    }
    for (line, mut skin) in &mut lines {
        skin.set_if_neq(Skin::SideLine(hidden_armies::shown_team_side(&lobby, line.0).plate_side()));
    }
}
