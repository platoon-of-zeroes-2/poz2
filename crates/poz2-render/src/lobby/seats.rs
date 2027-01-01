//! The seats of a custom lobby (LAN, room code or skirmish): whose seat is whose, moving to the
//! other team, the loadouts teammates show each other, claimed starts and what keeps the match
//! from starting.
//!
//! A place in the slot list keeps its team (even places are Team 1's, odd ones Team 2's); a
//! player who changes teams takes their `player_id` to another place. So the players are found
//! by id here, never by place.

use super::*;

/// What a host's seat is found by: the `player_id` it had when the port was opened.
pub(super) fn own_seat_id(state: &LobbyState) -> Option<u8> {
    if let Some(view) = &state.session_view {
        return view.me;
    }
    match &state.net {
        NetMode::Client { assigned_player_id, .. } => *assigned_player_id,
        NetMode::Host(_) => state.host_seat,
        NetMode::Offline => None,
    }
}

/// Seat `idx`'s place at the other team: an open one, else a computer's to trade with. Who is
/// alone on a team trades first, so that somebody stays behind to fight.
fn place_across(state: &LobbyState, idx: usize) -> Option<usize> {
    let slots = &state.lobby.slots;
    let team = slots.get(idx)?.team;
    let find = |cpu: bool| {
        slots.iter().position(|s| {
            s.team != team && if cpu { seat_is_ai(&s.controller) } else { matches!(s.controller, SlotController::Empty) }
        })
    };
    let alone = !slots.iter().enumerate().any(|(i, s)| i != idx && s.team == team && slot_active(state, i));
    if alone { find(true).or_else(|| find(false)) } else { find(false).or_else(|| find(true)) }
}

/// *Add Computer Player* stands right under the seats that are taken. The open ones of a server's
/// room come after it, so there it is where it was in the player's own lobby.
pub(crate) fn place_add_cpu(
    mut commands: Commands,
    lobby: Res<LobbyState>,
    columns: Query<(Entity, &Children), With<LobbyRosterColumn>>,
    rows: Query<&LobbySlotRow>,
    buttons: Query<&LobbyButton>,
) {
    if !lobby.open {
        return;
    }
    for (column, parts) in &columns {
        let Some(from) = parts.iter().position(|part| matches!(buttons.get(part), Ok(LobbyButton::AddCpu(_)))) else { continue };
        let others: Vec<Entity> = parts.iter().filter(|part| *part != parts[from]).collect();
        let taken = |part: &Entity| rows.get(*part).is_ok_and(|row| slot_active(&lobby, usize::from(row.0)));
        let first_seat = others.iter().position(|part| rows.contains(*part)).unwrap_or(from);
        let to = others.iter().rposition(taken).map_or(first_seat, |last| last + 1);
        if to != from {
            commands.entity(column).insert_children(to, &[parts[from]]);
        }
    }
}

/// Whether the player at this machine may move seat `idx` to the other team: their own seat,
/// and any player's when hosting.
pub(super) fn may_switch_team(state: &LobbyState, idx: usize) -> bool {
    let Some(seat) = state.lobby.slots.get(idx) else { return false };
    if let Some(view) = &state.session_view {
        return session_view::may_switch_team(view, seat);
    }
    let human = matches!(seat.controller, SlotController::Human { .. });
    let own = is_local_human(state, idx) && (own_seat_id(state).is_some() || matches!(state.net, NetMode::Offline));
    human && !state.lobby.started && (own || matches!(state.net, NetMode::Host(_)))
}

/// What the arrow in the corner of seat `idx`'s card does, for the status line under the pointer.
pub(super) fn switch_label(state: &LobbyState, idx: usize) -> &'static str {
    let to_first = state.lobby.slots.get(idx).is_some_and(|seat| seat.team != 0);
    match (is_local_human(state, idx), to_first) {
        (true, false) => "Switch to Team 2",
        (true, true) => "Switch to Team 1",
        (false, false) => "Move this player to Team 2",
        (false, true) => "Move this player to Team 1",
    }
}

/// Switch Team: move the player of seat `idx` across.
pub(super) fn switch_team(state: &mut LobbyState, idx: usize) {
    if state.session_view.is_some() {
        return session_view::switch_team(state, idx);
    }
    let Some(seat) = state.lobby.slots.get(idx).cloned() else { return };
    if !may_switch_team(state, idx) {
        state.status_text = "Only your own seat can change teams; the host can move everyone.".into();
        return;
    }
    let (own, to) = (is_local_human(state, idx), 2 - seat.team.min(1));
    let (name, _) = player_name_text(state, idx as u8);
    let moved = match &state.net {
        NetMode::Client { client, .. } => client.send(ClientMsg::SwitchTeam).map_err(|err| format!("{err:#}")),
        NetMode::Host(host) => host.move_seat(seat.player_id),
        NetMode::Offline => switch_offline(state, idx),
    };
    if matches!(state.net, NetMode::Host(_)) {
        pull_host_lobby(state);
    }
    state.faction_picker_slot = None;
    state.status_text = match moved {
        Err(why) => format!("Cannot switch teams: {why}."),
        // The host answers with the new lobby, or with why not.
        Ok(()) if matches!(state.net, NetMode::Client { .. }) => format!("Asking for a seat on Team {to}..."),
        Ok(()) if own => format!("You are on Team {to} now."),
        Ok(()) => format!("{name} moved to Team {to}."),
    };
    reconcile_loadout(state);
}

fn switch_offline(state: &mut LobbyState, from: usize) -> Result<(), String> {
    let to = place_across(state, from).ok_or("the other team is full")?;
    let slots = &mut state.lobby.slots;
    let teams = (slots[from].team, slots[to].team);
    slots.swap(from, to);
    (slots[from].team, slots[to].team) = teams;
    // Whoever changes teams joins the side the others there fight on.
    for at in [from, to] {
        let team = state.lobby.slots[at].team;
        let others = state.lobby.slots.iter().enumerate();
        let others = others.filter(|(i, s)| *i != from && *i != to && s.team == team && slot_active(state, *i));
        let side = team_sides::TeamSide::of(others.map(|(_, s)| s.faction_code.as_str()));
        let code = team_sides::fit_side(&state.lobby.slots[at].faction_code, side, team);
        if code != state.lobby.slots[at].faction_code {
            state.lobby.slots[at].faction_code = code;
            clear_incompatible_archetype(state, at);
        }
    }
    let seated = [from, to].map(|at| state.lobby.slots[at].player_id);
    state.team_start_picks.retain(|(id, _)| !seated.contains(id));
    Ok(())
}

/// What keeps the match from starting whatever the network says: the armies on a team, or a
/// team with nobody in it. The waves of an offline wave defense need no enemy players.
pub(super) fn line_up_problem(state: &LobbyState) -> Option<String> {
    if state.session_view.as_ref().is_some_and(|view| view.session.is_automatch) {
        return None;
    }
    if let Some(why) = state.lobby.army_conflict() {
        return Some(why);
    }
    let waves = matches!(state.net, NetMode::Offline) && state.active_match_rules().coop_survival.is_some();
    if waves || state.session_view.is_some() {
        return None;
    }
    let on = |team: u8| {
        (0..state.lobby.slots.len()).filter(|i| state.lobby.slots[*i].team == team && slot_active(state, *i)).count()
    };
    let (one, two) = (on(0), on(1));
    (one + two > 1 && (one == 0 || two == 0))
        .then(|| format!("Team {} has nobody in it; add a computer or move a player over", if one == 0 { 1 } else { 2 }))
}

// ---------------------------------------------------------------------------------------
// Teammates' loadouts
// ---------------------------------------------------------------------------------------

/// The how manieth AI teammate of seat `local` sits in seat `id`, by seat number. Its stance goes by
/// this, so that it is the same in the player's own lobby and in the room made of it on a server.
pub(super) fn mate_number(slots: &[LobbySlot], local: PlayerId, id: PlayerId) -> Option<u8> {
    let team = slots.iter().find(|seat| seat.player_id == local)?.team;
    let mates = || slots.iter().filter(|seat| seat.team == team && seat.controller == SlotController::TacticalAi);
    mates().any(|seat| seat.player_id == id).then(|| mates().filter(|seat| seat.player_id < id).count() as u8)
}

/// The [`mate_number`] of the AI in place `idx` of the lobby.
fn mate_at(state: &LobbyState, idx: usize) -> Option<u8> {
    let slots = &state.lobby.slots;
    mate_number(slots, slots.get(local_slot_index(state))?.player_id, slots.get(idx)?.player_id)
}

/// Seat `idx` is an AI teammate whose stance this player picks here (#151): in their own lobby, and
/// in a room they host on a server that knows the order. In the match the Team Status panel has it
/// for everybody.
pub(super) fn stance_visible(state: &LobbyState, idx: usize) -> bool {
    let sets_up = match &state.session_view {
        Some(view) => session_view::picks_stances(&view.session, view.me),
        None => !state.hosted_elsewhere(),
    };
    sets_up && mate_at(state, idx).is_some()
}

/// How the AI in seat `idx` is asked to play.
pub(super) fn stance_of(state: &LobbyState, idx: usize) -> AiStance {
    mate_at(state, idx).and_then(|mate| state.profiles.ai_mate_stances.get(&mate)).copied().unwrap_or_default()
}

pub(super) fn step_stance(state: &mut LobbyState, idx: usize) {
    let Some(mate) = mate_at(state, idx).filter(|_| stance_visible(state, idx)) else {
        return;
    };
    let next = stance_of(state, idx).next();
    if next == AiStance::Balanced {
        state.profiles.ai_mate_stances.remove(&mate);
    } else {
        state.profiles.ai_mate_stances.insert(mate, next);
    }
    persist_profiles(state);
    state.status_text = crate::ai_teammates::stance_hint(next).into();
}

/// Seat `idx`'s card shows commanders and bulletins: the player's own, or a teammate's who
/// told the lobby theirs.
pub(super) fn shows_loadout(state: &LobbyState, idx: usize) -> bool {
    let Some(seat) = state.lobby.slots.get(idx) else { return false };
    if is_local_human(state, idx) {
        return true;
    }
    let person = matches!(seat.controller, SlotController::Human { .. });
    let told = !seat.commanders.is_empty() || !seat.bulletins.is_empty();
    person && told && !hidden_armies::army_hidden(state, idx)
}

/// Commander `which` (`0..3`) of a teammate's seat.
pub(super) fn mate_commander(state: &LobbyState, slot: u8, which: u8) -> Option<&'static RetailCommander> {
    let seat = state.lobby.slots.get(usize::from(slot))?;
    seat.commanders.get(usize::from(which)).copied().and_then(RetailCommander::by_server_id)
}

/// Bulletin `which` (`3..6`, as the card's tiles count) of a teammate's seat.
fn mate_bulletin(state: &LobbyState, slot: u8, which: u8) -> Option<&'static RetailBulletin> {
    let seat = state.lobby.slots.get(usize::from(slot))?;
    seat.bulletins.get(usize::from(which.checked_sub(3)?)).copied().and_then(RetailBulletin::by_server_id)
}

pub(super) fn mate_tile_filled(state: &LobbyState, slot: u8, which: u8) -> bool {
    mate_commander(state, slot, which).is_some() || mate_bulletin(state, slot, which).is_some()
}

pub(super) fn mate_tile_text(state: &LobbyState, slot: u8, which: u8) -> (String, Color) {
    let name = mate_commander(state, slot, which)
        .map(|row| (row.name, PAPER))
        .or_else(|| mate_bulletin(state, slot, which).map(|row| (row.name, PAPER)));
    name.map_or_else(|| ("Empty".to_string(), MUTED), |(name, color)| (chip_label(&roster_text(name)), color))
}

pub(super) fn mate_tile_icon(state: &LobbyState, slot: u8, which: u8) -> Option<&'static str> {
    mate_commander(state, slot, which)
        .map(commander_portrait_symbol)
        .or_else(|| mate_bulletin(state, slot, which).map(|row| row.icon))
}

/// What the picture of bulletin `which` (`3..6`) on a seat's card says under the pointer.
pub(super) fn bulletin_hint(state: &LobbyState, slot: u8, which: u8) -> Hint {
    if !is_local_human(state, usize::from(slot)) {
        let told = mate_bulletin(state, slot, which);
        return told.map_or_else(Hint::default, |row| Hint::new(roster_text(row.name), roster_text(row.effect)));
    }
    if let Some(entry) = loadout_slots::slot_entry(state, which) {
        return Hint::new(loadout_slots::entry_name(entry), loadout_dossier::entry_summary(entry));
    }
    let own = state.local_bulletins.get(usize::from(which - 3)).copied().flatten();
    own.map_or_else(|| Hint::new("Empty slot", "Click to pick an intel bulletin."), |id| Hint::new(id.title(), id.summary()))
}

pub(crate) fn tell_bulletin_hints(state: Res<LobbyState>, mut tiles: Query<(&LobbyButton, &mut Hint)>) {
    if !state.is_changed() {
        return;
    }
    for (button, mut hint) in &mut tiles {
        if let LobbyButton::LoadoutChip { slot, which: which @ 3.. } = *button {
            hint.set_if_neq(bulletin_hint(&state, slot, which));
        }
    }
}

/// What was last told to the lobby: the seat, its army, its commanders and bulletins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToldLoadout {
    seat: u8,
    army: String,
    commanders: Vec<u32>,
    bulletins: Vec<u32>,
}

/// Tell the lobby the loadout of the player at this machine, once per change.
pub(super) fn tell_loadout(state: &mut LobbyState) {
    let Some(seat) = own_seat_id(state) else {
        state.loadout_told = None;
        return;
    };
    if state.lobby.started || state.pending_launch.is_some() {
        return;
    }
    let Some(slot) = state.lobby.slots.iter().find(|s| s.player_id == seat) else { return };
    let told = ToldLoadout {
        seat,
        army: slot.faction_code.clone(),
        commanders: state.local_retail_commanders.iter().copied().filter(|id| *id != 0).collect(),
        bulletins: state.local_retail_bulletins.iter().copied().flatten().collect(),
    };
    let at_host = matches!(state.net, NetMode::Host(_));
    let known = if at_host {
        (&slot.commanders, &slot.bulletins) == (&told.commanders, &told.bulletins)
    } else {
        state.loadout_told.as_ref() == Some(&told)
    };
    if known {
        return;
    }
    match &state.net {
        NetMode::Host(host) => {
            // Refused twice in a row, it would be refused every frame.
            if state.loadout_told.as_ref() == Some(&told) {
                return;
            }
            let _ = host.set_loadout(seat, &told.commanders, &told.bulletins);
        }
        NetMode::Client { client, .. } => {
            let msg = ClientMsg::SetLoadout { commanders: told.commanders.clone(), bulletins: told.bulletins.clone() };
            if client.send(msg).is_err() {
                return;
            }
        }
        NetMode::Offline => return,
    }
    state.loadout_told = Some(told);
    pull_host_lobby(state);
}

// ---------------------------------------------------------------------------------------
// Claimed starts
// ---------------------------------------------------------------------------------------

/// Ask the lobby for start `spot` of the own team's side; for the start held already, ask to
/// give it back. The host decides, and every teammate's map shows what it decided.
pub(super) fn claim_online_start(state: &mut LobbyState, me: u8, spot: usize, giving_back: bool) {
    let n = spot + 1;
    let asked = match &state.net {
        NetMode::Client { client, .. } => client
            .send(ClientMsg::ClaimStartSpot { spot_index: spot })
            .map_err(|err| format!("{err:#}"))
            .map(|()| format!("{} Start {n}...", if giving_back { "Giving back" } else { "Claiming" })),
        NetMode::Host(host) => host.claim_start_spot(me, spot).map(|()| {
            if giving_back { format!("Start {n} is open again.") } else { format!("You start at Start {n}.") }
        }),
        NetMode::Offline => return,
    };
    pull_host_lobby(state);
    state.status_text = asked.unwrap_or_else(|why| format!("Start {n}: {why}."));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn lobby_of(size: usize) -> LobbyState {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        resize_slots(&mut state.lobby, size, "Ann");
        state.lobby.slots[0].controller = SlotController::Human { name: "Ann".into(), connected: true };
        state.player_name = "Ann".into();
        state.host_bind_addr = "127.0.0.1:0".into();
        state
    }

    /// A 2v2 hosted here: the host and a computer against a computer, with two open seats.
    fn hosted() -> (LobbyState, String) {
        let mut host = lobby_of(4);
        for (idx, controller) in [(1, SlotController::Empty), (2, SlotController::Empty), (3, SlotController::TacticalAi)] {
            host.lobby.slots[idx].controller = controller;
        }
        host_match(&mut host);
        let NetMode::Host(net) = &host.net else { panic!("{}", host.status_text) };
        let addr = net.local_addr().unwrap().to_string();
        (host, addr)
    }

    fn joined(host: &mut LobbyState, addr: &str, name: &str) -> LobbyState {
        let mut guest = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        guest.join_addr = addr.into();
        guest.player_name = name.into();
        join_match(&mut guest, None);
        both(host, &mut guest, "a seat", |_, g| own_seat_id(g).is_some());
        guest
    }

    #[track_caller]
    fn both(a: &mut LobbyState, b: &mut LobbyState, what: &str, done: impl Fn(&LobbyState, &LobbyState) -> bool) {
        let start = Instant::now();
        while !done(a, b) {
            assert!(start.elapsed() < Duration::from_secs(5), "no {what}: {} / {}", a.status_text, b.status_text);
            poll_network(a);
            poll_network(b);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn team_of(state: &LobbyState, name: &str) -> Option<u8> {
        let named = |s: &&LobbySlot| matches!(&s.controller, SlotController::Human { name: n, .. } if n == name);
        state.lobby.slots.iter().find(named).map(|s| s.team)
    }

    fn own_place(state: &LobbyState) -> usize {
        local_slot_index(state)
    }

    #[test]
    fn offline_the_player_trades_places_and_takes_an_army_of_the_new_side() {
        let mut state = lobby_of(4);
        for slot in &mut state.lobby.slots[1..4] {
            slot.controller = SlotController::TacticalAi;
        }
        assert_eq!(team_of(&state, "Ann"), Some(0));
        let was = own_place(&state);
        assert_eq!(switch_label(&state, was), "Switch to Team 2");
        assert!(!may_switch_team(&state, 1), "a computer has no such button");
        apply_button(&mut state, LobbyButton::Team(was as u8));
        assert_eq!(team_of(&state, "Ann"), Some(1), "{}", state.status_text);
        let seat = &state.lobby.slots[own_place(&state)];
        assert!(!Faction::from_code(&seat.faction_code).unwrap().is_allies(), "{seat:?}");
        assert_eq!(state.lobby.army_conflict(), None);
        assert_eq!(line_up_problem(&state), None);
        let back = own_place(&state);
        apply_button(&mut state, LobbyButton::Team(back as u8));
        assert_eq!(team_of(&state, "Ann"), Some(0));
        assert_eq!(state.lobby.army_conflict(), None);
    }

    /// Guests change teams and armies on their own, the host moves anybody, and the seats are
    /// found again wherever they went.
    #[test]
    fn a_guest_switches_teams_and_the_host_moves_people() {
        let (mut host, addr) = hosted();
        let mut guest = joined(&mut host, &addr, "Bob");
        let from = team_of(&guest, "Bob").unwrap();
        let place = own_place(&guest);
        assert!(may_switch_team(&guest, place));
        let hosts = guest.lobby.slots.iter().position(|s| s.team == 0 && !is_local_human(&guest, 0)).unwrap();
        assert!(!may_switch_team(&guest, hosts), "only their own seat");
        apply_button(&mut guest, LobbyButton::Team(place as u8));
        both(&mut host, &mut guest, "switch", |h, g| {
            team_of(h, "Bob") == Some(1 - from) && team_of(g, "Bob") == Some(1 - from)
        });
        assert_eq!(team_of(&guest, "Bob"), Some(guest.lobby.slots[own_place(&guest)].team));

        // Their own army is theirs to pick.
        let place = own_place(&guest);
        let allied = Faction::from_code(&guest.lobby.slots[place].faction_code).unwrap().is_allies();
        let want = if allied { "british" } else { "west_german" };
        let option = Faction::all().iter().position(|f| f.code() == want).unwrap();
        apply_button(&mut guest, LobbyButton::Faction(place as u8));
        apply_button(&mut guest, LobbyButton::FactionPick(option as u8));
        both(&mut host, &mut guest, "army", |h, g| {
            [h, g].iter().all(|s| s.lobby.slots.iter().any(|seat| seat.faction_code == want))
        });

        // The host sends Bob back, then changes teams too and still knows its own seat.
        let bobs = host.lobby.slots.iter().position(|s| Some(s.player_id) == own_seat_id(&guest)).unwrap();
        assert_eq!(switch_label(&host, bobs), format!("Move this player to Team {}", 1 + from));
        apply_button(&mut host, LobbyButton::Team(bobs as u8));
        assert_eq!(team_of(&host, "Bob"), Some(from), "{}", host.status_text);
        let own = own_place(&host);
        apply_button(&mut host, LobbyButton::Team(own as u8));
        assert_eq!(team_of(&host, "Ann"), Some(1), "{}", host.status_text);
        assert!(is_local_human(&host, own_place(&host)));
        assert_eq!(host.lobby.slots[own_place(&host)].team, 1);

        // Swap Sides after all that still trades the armies of whole teams.
        assert_eq!(host.lobby.army_conflict(), None);
        let side = |s: &LobbyState, team: u8| {
            let mut seats = s.lobby.slots.iter().filter(|s| s.team == team);
            Faction::from_code(&seats.next().unwrap().faction_code).unwrap().is_allies()
        };
        let before = side(&host, 0);
        team_sides::swap_sides(&mut host);
        assert_eq!((side(&host, 0), side(&host, 1)), (!before, before));
        assert_eq!(host.lobby.army_conflict(), None);
    }

    #[test]
    fn both_teams_on_one_side_cannot_start() {
        let (mut host, _) = hosted();
        assert_eq!(line_up_problem(&host), None);
        let NetMode::Host(net) = &host.net else { unreachable!() };
        let seat = host.lobby.slots[3].clone();
        net.update_slot(3, "british".into(), seat.team, seat.controller);
        pull_host_lobby(&mut host);
        if host.lobby.slots[3].faction_code == "british" {
            assert!(line_up_problem(&host).unwrap().contains("both teams have Allied armies"));
            assert!(match_pane::start_blocker(&host).unwrap().starts_with("CANNOT START: "));
        }
        // Whatever the host lobby lets through, the start does not.
        host.lobby.slots[3].faction_code = "british".into();
        assert!(line_up_problem(&host).is_some());
        // Nobody on the other team is no match either.
        let NetMode::Host(net) = &host.net else { unreachable!() };
        net.update_slot(3, "german".into(), 1, SlotController::Empty);
        net.update_slot(2, "soviet".into(), 0, SlotController::TacticalAi);
        pull_host_lobby(&mut host);
        launch_local_or_host(&mut host);
        assert!(host.pending_launch.is_none());
        assert!(host.status_text.contains("Team 2 has nobody in it"), "{}", host.status_text);
    }

    /// Claims go through the host: teammates see each other's pins, nobody takes a taken
    /// start, and a click on the own one gives it back.
    #[test]
    fn claimed_starts_are_shared_and_exclusive() {
        let (mut host, addr) = hosted();
        let rules = poz2_sim::MatchRules::default().with_team_pick();
        assert!(host.set_match_rules(rules));
        let mut guest = joined(&mut host, &addr, "Bob");
        if team_of(&guest, "Bob") != Some(0) {
            let place = own_place(&guest);
            apply_button(&mut guest, LobbyButton::Team(place as u8));
            both(&mut host, &mut guest, "switch", |h, g| [h, g].iter().all(|s| team_of(s, "Bob") == Some(0)));
        }
        both(&mut host, &mut guest, "team pick", |_, g| g.team_pick_active());
        guest.claim_start_spot(1);
        both(&mut host, &mut guest, "claim", |h, g| {
            h.start_pin(1) == StartPin::Taken && g.start_pin(1) == StartPin::Mine
        });
        host.claim_start_spot(1);
        assert_eq!(host.start_pin(1), StartPin::Taken, "not stolen");
        assert!(host.status_text.contains("Bob's"), "{}", host.status_text);
        host.claim_start_spot(0);
        both(&mut host, &mut guest, "the host's pin", |h, g| {
            h.start_pin(0) == StartPin::Mine && g.start_pin(0) == StartPin::Taken
        });
        guest.claim_start_spot(1);
        both(&mut host, &mut guest, "return", |h, g| {
            h.start_pin(1) == StartPin::Open && g.start_pin(1) == StartPin::Open
        });
    }

    /// Teammates read each other's commanders and bulletins on the seat cards, enemies do not.
    #[test]
    fn teammates_see_each_others_loadouts() {
        let (mut host, addr) = hosted();
        let mut guest = joined(&mut host, &addr, "Bob");
        if team_of(&guest, "Bob") == Some(0) {
            let place = own_place(&guest);
            apply_button(&mut guest, LobbyButton::Team(place as u8));
            both(&mut host, &mut guest, "switch", |h, g| [h, g].iter().all(|s| team_of(s, "Bob") == Some(1)));
        }
        let seat_of = |state: &LobbyState, id: Option<u8>| state.lobby.slots.iter().position(|s| Some(s.player_id) == id).unwrap();
        let (ann, bob) = (own_seat_id(&host), own_seat_id(&guest));
        both(&mut host, &mut guest, "told loadouts", |h, _| {
            let NetMode::Host(net) = &h.net else { return false };
            net.lobby().slots.iter().filter(|s| s.commanders.len() == 3).count() == 2
        });
        assert!(!shows_loadout(&guest, seat_of(&guest, ann)), "the enemy's stay secret");

        let place = own_place(&guest);
        apply_button(&mut guest, LobbyButton::Team(place as u8));
        both(&mut host, &mut guest, "the loadouts", |h, g| {
            shows_loadout(h, seat_of(h, bob)) && shows_loadout(g, seat_of(g, ann))
                && mate_commander(h, seat_of(h, bob) as u8, 0).map(|c| c.server_id)
                    == g.local_retail_commanders.first().copied()
        });
        let row = RetailCommander::by_server_id(host.local_retail_commanders[1]).unwrap();
        let anns = seat_of(&guest, ann) as u8;
        assert!(mate_commander(&guest, anns, 1).is_some_and(|told| told.server_id == row.server_id));
        let told = host.local_retail_bulletins[0].and_then(RetailBulletin::by_server_id).unwrap();
        assert_eq!(bulletin_hint(&guest, anns, 3), Hint::new(roster_text(told.name), roster_text(told.effect)));
        assert!(mate_tile_filled(&guest, anns, 1) && mate_tile_icon(&guest, anns, 1).is_some());
        assert!(!mate_tile_filled(&guest, anns, 9));
    }

    /// Every machine of a LAN match puts the teams at the same ends of the map: the way the
    /// host's lobby showed.
    #[test]
    fn everybody_launches_with_the_sides_the_lobby_showed() {
        for swapped in [false, true] {
            let (mut host, addr) = hosted();
            let NetMode::Host(net) = &host.net else { unreachable!() };
            assert!(net.lobby().map_sides_randomized, "a hosted lobby flips a coin");
            net.set_map_sides(if swapped { poz2_net::MapSides::Swapped } else { poz2_net::MapSides::Standard });
            let mut guest = joined(&mut host, &addr, "Bob");
            both(&mut host, &mut guest, "sides", |h, g| [h, g].iter().all(|s| s.lobby.swap_map_sides == swapped));
            let ends = (host.local_start_side(), guest.local_start_side());
            let teams = (team_of(&host, "Ann").unwrap(), team_of(&guest, "Bob").unwrap());
            let end = |team: u8| team ^ u8::from(swapped);
            assert_eq!(ends, (end(teams.0), end(teams.1)));
            let NetMode::Host(net) = &host.net else { unreachable!() };
            net.set_start_countdown_ms(0);
            launch_local_or_host(&mut host);
            assert!(host.pending_launch.is_some(), "{}", host.status_text);
            both(&mut host, &mut guest, "match", |_, g| g.pending_launch.is_some());
            for state in [&host, &guest] {
                assert_eq!(state.pending_launch.as_ref().unwrap().lobby.swap_map_sides, swapped);
            }
        }
    }

    /// #151: an AI teammate has its stance on its card, an enemy has none, and the match gets what
    /// was picked for the right army.
    #[test]
    fn an_ai_teammates_stance_is_picked_on_its_card() {
        let mut state = lobby_of(3);
        let own = own_place(&state);
        let team = state.lobby.slots[own].team;
        for seat in state.lobby.slots.iter_mut().filter(|seat| seat.controller == SlotController::Empty) {
            seat.controller = SlotController::TacticalAi;
        }
        let shown: Vec<usize> = (0..8).filter(|at| button_style(&state, &[], LobbyButton::AiStance(*at as u8)).2).collect();
        let mates: Vec<usize> = (0..state.lobby.slots.len()).filter(|&at| at != own && state.lobby.slots[at].team == team).collect();
        assert_eq!(shown, mates);
        assert!(!mates.is_empty());
        let (mate, foe) = (mates[0], (0..6).find(|&at| state.lobby.slots[at].team != team).unwrap());
        let text = |state: &LobbyState| role_text(state, &[], LobbyTextRole::AiStance(mate as u8)).0;
        assert_eq!(text(&state), "Stance: Balanced");
        for label in ["Aggressive", "Defensive", "Support Player", "Balanced", "Aggressive"] {
            apply_button(&mut state, LobbyButton::AiStance(mate as u8));
            assert_eq!(text(&state), format!("Stance: {label}"));
            assert!(state.status_text.starts_with(label), "{}", state.status_text);
        }
        apply_button(&mut state, LobbyButton::AiStance(foe as u8));
        let (local, lobby) = (state.lobby.slots[own].player_id, state.lobby.clone());
        let picked = state.ai_stances_for(&lobby, local);
        let pid = lobby.slots[..mate].iter().filter(|seat| seat.controller != SlotController::Empty).count() as u8;
        assert_eq!(picked.into_iter().collect::<Vec<_>>(), [(pid, AiStance::Aggressive)]);
    }

    /// A seat left in a room-code match is taken up through the room, not dialled as an address.
    #[test]
    fn a_saved_room_code_goes_back_through_the_room() {
        let mut state = lobby_of(2);
        let code = poz2_net::RoomCode { endpoint_id: [7; 32], relay_url: None, addrs: Vec::new() }.encode();
        state.saved_rejoin = Some(SavedRejoinInfo {
            addr: code.clone(),
            player_name: "Ann".into(),
            rejoin_token: "t".into(),
            map_path: "maps/test.sgb".into(),
        });
        rejoin_last(&mut state);
        assert!(matches!(state.net, NetMode::Offline), "{}", state.status_text);
        assert_eq!(state.pending_room_rejoin.as_ref().map(|s| s.addr.as_str()), Some(code.as_str()));
        assert_eq!(state.join_addr, code);
    }
}
