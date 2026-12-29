//! A lobby hosted on this machine goes Public with its guests in it.
//!
//! The match opens as the room of a server first, off its match list and with nobody else in it.
//! Only when that room has the map, the rules, the sides, the seats and the AI of this lobby
//! ([`stands`]) does the host lead the guests there, one after the other
//! ([`NetHost::lead_to_server`]), so that each finds the seat of their team free. A guest's game
//! follows by itself ([`follow_host`]) and leaves the old lobby once it sits in the new room. The
//! old lobby closes when nobody is left to wait for, and the room goes on the list.
//!
//! Until the first guest has moved nothing is lost: if the room does not open, does not take the
//! setup, or none of the guests can reach it, the host is back in the lobby they came from.
//!
//! A host is a stranger's machine. What it says leads a player nowhere but into a room on a server,
//! out of the lobby they joined, and never to an address of their own machine.

use poz2_net::NetHost;

use super::*;

/// How long the host waits for one guest to come over.
const FOLLOW_WAIT: Duration = Duration::from_secs(10);

/// The guests on their way into the server's room.
#[derive(Debug, Clone, Default)]
pub(crate) struct Convoy {
    /// The room has been seen with everything this lobby was set up with.
    stands: bool,
    /// The guest who is on the way, and since when.
    going: Option<(u8, Instant)>,
    /// Everybody who was told the way.
    told: Vec<u8>,
    /// The guests are in: when the room was put on the list.
    listed: Option<Instant>,
}

fn host(lobby: &LobbyState) -> Option<&NetHost> {
    match &lobby.net {
        NetMode::Host(host) => Some(host),
        _ => None,
    }
}

/// The seats of the guests in the lobby hosted here.
pub(super) fn guests(lobby: &LobbyState) -> Vec<LobbySlot> {
    host(lobby).map(NetHost::guests).unwrap_or_default()
}

/// The guest's game understands [`poz2_net::ServerMsg::MovedToServer`], and could play there.
fn can_follow(guest: &LobbySlot) -> bool {
    poz2_version::builds_match(&guest.client_version, &poz2_version::wire_version())
}

/// Why the lobby hosted here cannot go to a server with the guests in it.
pub(super) fn nobody_can_follow(lobby: &LobbyState) -> Option<String> {
    let guests = guests(lobby);
    let first = guests.first().filter(|_| !guests.iter().any(can_follow))?;
    let SlotController::Human { name, .. } = &first.controller else { return None };
    Some(format!("{} plays another version and could not come along to a server.", clip_chars(name, 24)))
}

/// The lobby hosted here is as it was, room code and guests and all.
pub(super) fn nothing_changed(online: &mut OnlineState, why: &str) {
    online.switch.stage = None;
    let line = format!("Public did not open, so nothing changed. {}", clip_chars(why, REASON_CHARS));
    online.switch.say(HostMode::Private, line, true);
    online.host_status = why.to_string();
}

/// Leave the server's room for the lobby the guests are in.
pub(super) fn go_back(online: &mut OnlineState, lobby: &mut LobbyState, why: &str) {
    session_view::leave(lobby);
    online.switch.stage = Some(Stage::BackToGuests { why: why.to_string() });
}

/// The server's room is what this lobby was set up to be, and off the match list.
fn stands(lobby: &LobbyState, setup: &Setup) -> bool {
    let Some(session) = lobby.session_view.as_ref().map(|view| &view.session) else { return false };
    let Some(room) = setup_in_room(lobby) else { return false };
    let computers = |setup: &Setup| {
        let mut all: Vec<_> = setup.ai.iter().map(|ai| (ai.team, ai.level, ai.army.clone())).collect();
        all.sort_unstable();
        all
    };
    let mut rules = lobby.active_match_rules();
    // Everybody claims their start themselves.
    rules.team_start_assignments.clear();
    !session.listed
        && (room.size, &room.map, room.team) == (setup.size, &setup.map, setup.team)
        && setup.swapped.is_none_or(|swapped| session.sides_swapped == swapped)
        && computers(&room) == computers(setup)
        && session.rules == rules
}

/// One step of [`Stage::Moving`].
pub(super) fn lead_guests(
    online: &mut OnlineState,
    lobby: &mut LobbyState,
    bridge: &mut SessionPeerBridge,
    setup: Setup,
    since: Instant,
    mut convoy: Convoy,
) {
    let Some(view) = &lobby.session_view else {
        // The server's room is gone. Whoever has not left for it is still here.
        online.switch.stage = None;
        if hosts_here(lobby) {
            nothing_changed(online, &bridge.take_lost());
        }
        return;
    };
    if let Some(at) = convoy.listed {
        if view.session.listed || at.elapsed() >= SETUP_WAIT {
            online.switch.stage = None;
            let line = public_line(online, lobby, &setup);
            online.switch.say(HostMode::Public, line, false);
            if let Some(view) = lobby.session_view.as_mut() {
                view.moving = false;
            }
        }
        return;
    }
    if !convoy.stands {
        convoy.stands = stands(lobby, &setup);
        if !convoy.stands {
            if since.elapsed() >= SETUP_WAIT {
                go_back(online, lobby, "The server did not take the map, the rules and the seats.");
            }
            return;
        }
    }
    let Some(way) = way_into_room(lobby, bridge, online.p2p_network) else {
        return go_back(online, lobby, "Your guests cannot reach that server's address.");
    };
    let here = guests(lobby);
    // A guest hangs up here once they sit there.
    convoy.going.take_if(|(seat, at)| !here.iter().any(|guest| guest.player_id == *seat) || at.elapsed() >= FOLLOW_WAIT);
    if convoy.going.is_none() {
        let next_seat = view.session.seats.iter().find(|seat| seat.is_free()).map(|seat| seat.team.min(1));
        let mut waiting: Vec<&LobbySlot> =
            here.iter().filter(|guest| can_follow(guest) && !convoy.told.contains(&guest.player_id)).collect();
        // The server gives out its first free seat.
        waiting.sort_by_key(|guest| Some(guest.team.min(1)) != next_seat);
        if let Some(guest) = waiting.first() {
            convoy.told.push(guest.player_id);
            if host(lobby).is_some_and(|host| host.lead_to_server(guest.player_id, &way)) {
                convoy.going = Some((guest.player_id, Instant::now()));
            }
        } else if !here.is_empty() && others(lobby).is_empty() {
            return go_back(online, lobby, "None of your guests could reach the server.");
        } else {
            close_old_lobby(online, lobby);
            session_view::set_listed(lobby, true);
            convoy.listed = Some(Instant::now());
        }
    }
    online.switch.stage = Some(Stage::Moving { setup, since, convoy });
}

/// The guests are over. Whoever is still here reads why it goes on without them.
fn close_old_lobby(online: &mut OnlineState, lobby: &mut LobbyState) {
    if let Some(host) = host(lobby) {
        for guest in host.guests() {
            let why = if can_follow(&guest) {
                "the host opened the match on a server, which your game could not reach"
            } else {
                "the host opened the match on a server; your version is another than the host's, so you could not come along"
            };
            host.turn_away(guest.player_id, why);
        }
        // What waits behind the server's room is this player's lobby, without the guests.
        let alone = host.lobby();
        session_view::keep_aside(lobby, alone);
    }
    lobby.net = NetMode::Offline;
    online.stop_hosting();
}

/// The host of the lobby this player is a guest in went on to a server: go after them, unless the
/// player is on the way somewhere else.
pub(super) fn follow_host(online: &mut OnlineState, lobby: &mut LobbyState, bridge: &SessionPeerBridge) {
    let Some(room) = lobby.host_moved_to.take() else { return };
    let elsewhere = lobby.session_view.is_some()
        || lobby.pending_server_session.is_some()
        || lobby.pending_launch.is_some()
        || bridge.is_attached()
        || online.joining_found_match()
        || online.switch.has_the_line();
    if elsewhere || !lobby.open || !matches!(lobby.net, NetMode::Client { .. }) {
        return;
    }
    let Some(seat) = lobby.lobby.slots.get(local_slot_index(lobby)) else { return };
    let (team, army) = (seat.team.min(1), seat.faction_code.clone());
    if room.leads_home() && online.p2p_network != P2pNetwork::Loopback {
        return could_not_follow(online, lobby, "that server can only be reached on the host's own machine.");
    }
    request_session(lobby, room.addr, None, false, Some(poz2_net::room_id_of(room.session_id)));
    online.switch.stage = Some(Stage::Following { room: room.session_id, team, army, since: Instant::now(), asked: false });
}

/// The player stays in the lobby they are in, for as long as the host keeps it.
fn could_not_follow(online: &mut OnlineState, lobby: &mut LobbyState, why: &str) {
    online.switch.stage = None;
    let line = format!("Could not follow the host to a server: {}", clip_chars(why, REASON_CHARS));
    lobby.status_text.clone_from(&line);
    online.host_status.clone_from(&line);
    online.switch.say(HostMode::Private, line, true);
}

/// One step of [`Stage::Following`]: into the room, onto the seat of the old team with the army
/// from there, and only then out of the old lobby.
#[allow(clippy::too_many_arguments, reason = "the parts of one stage")]
pub(super) fn go_after_host(
    online: &mut OnlineState,
    lobby: &mut LobbyState,
    bridge: &mut SessionPeerBridge,
    room: u64,
    team: u8,
    army: String,
    since: Instant,
    asked: bool,
) {
    let Some(view) = lobby.session_view.as_mut() else {
        if !matches!(lobby.net, NetMode::Client { .. }) || !lobby.open || lobby.pending_launch.is_some() {
            // The player left, or plays.
            online.switch.stage = None;
            lobby.pending_server_session = None;
            bridge.detach();
        } else if asked {
            // They were in it already.
            could_not_follow(online, lobby, &bridge.take_lost());
        } else if lobby.pending_server_session.is_some() {
        } else if lobby.ranked.status.starts_with("Could not") {
            let why = lobby.ranked.status.clone();
            could_not_follow(online, lobby, &why);
        } else if !bridge.is_attached() {
            could_not_follow(online, lobby, &bridge.take_lost());
        } else if since.elapsed() >= SEAT_WAIT {
            bridge.detach();
            could_not_follow(online, lobby, "the server gave no seat.");
        }
        return;
    };
    if view.session.session_id != room {
        online.switch.stage = None;
        return;
    }
    // Until the seat is right, a lost room leads back to the old lobby.
    view.moving = true;
    let seat = view.me.and_then(|me| view.session.seat(me)).map(|seat| seat.team.min(1));
    let free = view.session.seats.iter().any(|seat| seat.is_free() && seat.team.min(1) == team);
    if !asked {
        if seat.is_some_and(|seat| seat != team) && free {
            let own = local_slot_index(lobby);
            session_view::switch_team(lobby, own);
        }
        let asked = seat.is_some();
        online.switch.stage = Some(Stage::Following { room, team, army, since: Instant::now(), asked });
        return;
    }
    if seat != Some(team) && free && since.elapsed() < SETUP_WAIT {
        return;
    }
    session_view::choose_army(lobby, &army);
    let own = assigned_id(lobby);
    let mut alone = session_view::kept_aside(lobby).unwrap_or_else(|| lobby.lobby.clone());
    (alone.started, alone.launch_countdown_ms) = (false, None);
    for seat in &mut alone.slots {
        if Some(seat.player_id) != own && matches!(seat.controller, SlotController::Human { .. }) {
            (seat.controller, seat.ready) = (SlotController::Empty, false);
            // The other team's armies were the host's secret.
            if Faction::from_code(&seat.faction_code).is_none() {
                seat.faction_code = default_faction(seat.team).to_string();
            }
        }
    }
    session_view::keep_aside(lobby, alone);
    if let Some(view) = lobby.session_view.as_mut() {
        view.moving = false;
    }
    lobby.net = NetMode::Offline;
    online.close_rooms();
    online.switch.stage = None;
    lobby.status_text = "The host opened the match on a server, and you are in it.".into();
}
