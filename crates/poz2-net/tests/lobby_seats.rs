//! Who sits where in a lobby, with several real clients on 127.0.0.1: armies, teams, claimed
//! starts, loadouts and the side of the map, on a LAN/P2P host and on a session server.

use std::thread;
use std::time::{Duration, Instant};

use poz2_net::{
    ArmySides,
    ClientMsg, GamePeer, GameServer, LobbySlot, MapSides, MatchLobbyConfig, NetClient, NetHost, NetMsg, PeerConfig,
    PeerEvent, PrivateEloStore, SeatStatus, ServerMsg, SessionConfig, SessionPhase, SlotController, TeamSize,
    SessionCore, default_ai_level, map_sides_swapped,
};
use poz2_sim::MatchRules;

const WAIT: Duration = Duration::from_secs(10);

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn team_pick() -> MatchRules {
    MatchRules { team_start_pick: true, ..MatchRules::default() }
}

// ---- LAN and P2P host ------------------------------------------------------------------

fn slot(player_id: u8, team: u8, controller: SlotController) -> LobbySlot {
    LobbySlot {
        player_id,
        team,
        faction_code: if team == 0 { "soviet" } else { "german" }.into(),
        controller,
        ready: false,
        ai_level: default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    }
}

/// A 2v2 with the host in seat 1. Seats 1 and 2 are the Allies; guests take 2, 3 and 4 in order.
fn room(seed: u64) -> MatchLobbyConfig {
    MatchLobbyConfig {
        match_id: 94,
        map_path: "data/maps/4p_semois".into(),
        seed,
        slots: vec![
            slot(1, 0, SlotController::Human { name: "Host".into(), connected: true }),
            slot(2, 0, SlotController::Empty),
            slot(3, 1, SlotController::Empty),
            slot(4, 1, SlotController::Empty),
        ],
        started: false,
        rules: team_pick(),
        host_release: None,
        active_mods: Vec::new(),
        mod_set_hash: String::new(),
        stats_hash: String::new(),
        start_picks: Vec::new(),
        map_sides_randomized: false,
        swap_map_sides: false,
        launch_countdown_ms: None,
        tuning_mods: Default::default(),
    }
}

struct Guest {
    client: NetClient,
    seat: u8,
    lobby: MatchLobbyConfig,
    errors: Vec<String>,
}

impl Guest {
    fn join(host: &NetHost, name: &str) -> Self {
        let client = NetClient::connect(&host.local_addr().unwrap().to_string(), name, None).unwrap();
        let start = Instant::now();
        loop {
            for msg in client.poll_messages() {
                if let ServerMsg::Welcome { assigned_player_id, lobby, .. } = msg {
                    return Self { client, seat: assigned_player_id, lobby, errors: Vec::new() };
                }
            }
            assert!(start.elapsed() < WAIT, "{name} was not let in");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn pump(&mut self) {
        for msg in self.client.poll_messages() {
            match msg {
                ServerMsg::LobbyUpdated { lobby } | ServerMsg::MatchStarted { lobby } => self.lobby = lobby,
                ServerMsg::Error { message } => self.errors.push(message),
                _ => {}
            }
        }
    }

    fn sees(&mut self, what: &str, pred: impl Fn(&MatchLobbyConfig) -> bool) {
        until(what, || {
            self.pump();
            pred(&self.lobby)
        });
    }

    /// Send something the host refuses, and return what it says.
    fn refused(&mut self, msg: ClientMsg) -> String {
        self.pump();
        self.errors.clear();
        self.client.send(msg).unwrap();
        until("a refusal", || {
            self.pump();
            !self.errors.is_empty()
        });
        self.errors.remove(0)
    }

    fn army(&self, player_id: u8, code: &str) -> ClientMsg {
        ClientMsg::UpdateSlot { player_id, faction_code: Some(code.into()), team: None, ready: None }
    }
}

fn seat(lobby: &MatchLobbyConfig, player_id: u8) -> &LobbySlot {
    lobby.slots.iter().find(|slot| slot.player_id == player_id).expect("seat")
}

fn start_spot(index: usize) -> ClientMsg {
    ClientMsg::ClaimStartSpot { spot_index: index }
}

#[test]
fn every_lan_guest_chooses_their_own_army_and_nobody_elses() {
    let host = NetHost::bind("127.0.0.1:0", room(1)).unwrap();
    let mut guests = ["ann", "bob", "cid"].map(|name| Guest::join(&host, name));
    assert_eq!(guests.each_ref().map(|g| g.seat), [2, 3, 4]);
    for (guest, code) in guests.iter().zip(["aef", "west_german", "west_german"]) {
        guest.client.send(guest.army(guest.seat, code)).unwrap();
    }
    until("all armies", || {
        let lobby = host.lobby();
        [(2, "aef"), (3, "west_german"), (4, "west_german")].iter().all(|(id, code)| seat(&lobby, *id).faction_code == *code)
    });
    let theft = guests[0].army(1, "british");
    assert!(guests[0].refused(theft).contains("not your player"));
    // The team mate sees it, the enemy does not before the start.
    let [ann, bob, cid] = &mut guests;
    cid.sees("bob's army", |lobby| seat(lobby, 3).faction_code == "west_german");
    ann.pump();
    assert_eq!(seat(&ann.lobby, 3).faction_code, "");
    host.start_match().unwrap();
    ann.sees("every army", |lobby| lobby.started && seat(lobby, 3).faction_code == "west_german");
    let late = bob.army(3, "german");
    assert!(bob.refused(late).contains("already started"));
}

#[test]
fn a_lan_match_is_allies_against_axis_or_does_not_start() {
    let host = NetHost::bind("127.0.0.1:0", room(1)).unwrap();
    let mut ann = Guest::join(&host, "ann");
    let mut bob = Guest::join(&host, "bob");
    ann.client.send(ann.army(2, "german")).unwrap();
    until("ann's army", || seat(&host.lobby(), 2).faction_code == "german");
    let why = host.start_match().unwrap_err();
    assert!(why.contains("Team 1 has both"), "{why}");
    until("everybody is told", || {
        ann.pump();
        bob.pump();
        ann.errors.contains(&why) && bob.errors.contains(&why)
    });
    assert!(!host.lobby().started);

    ann.client.send(ann.army(2, "british")).unwrap();
    bob.client.send(bob.army(3, "aef")).unwrap();
    until("both armies", || seat(&host.lobby(), 2).faction_code == "british" && seat(&host.lobby(), 3).faction_code == "aef");
    assert!(host.start_match().unwrap_err().contains("both teams"));
    bob.client.send(bob.army(3, "german")).unwrap();
    until("bob's army", || seat(&host.lobby(), 3).faction_code == "german");
    host.start_match().unwrap();
}

#[test]
fn a_lan_guest_switches_teams_and_the_host_moves_anybody() {
    let host = NetHost::bind("127.0.0.1:0", room(1)).unwrap();
    let mut ann = Guest::join(&host, "ann");
    let mut bob = Guest::join(&host, "bob");
    ann.client.send(start_spot(1)).unwrap();
    ann.sees("ann's claim", |lobby| lobby.start_picks == [(2, 1)]);

    ann.client.send(ClientMsg::SwitchTeam).unwrap();
    for guest in [&mut ann, &mut bob] {
        guest.sees("ann on the other team", |lobby| seat(lobby, 2).team == 1);
        assert!(guest.lobby.start_picks.is_empty());
        assert_eq!(seat(&guest.lobby, 2).faction_code, "german", "an army of the new side");
        assert!(matches!(&seat(&guest.lobby, 2).controller, SlotController::Human { name, connected: true } if name == "ann"));
        assert_eq!(guest.lobby.slots.iter().filter(|slot| slot.team == 0).count(), 2, "the teams keep their size");
    }
    assert!(!ann.lobby.slots.iter().any(|slot| slot.team == 1 && slot.controller == SlotController::Empty));
    // Ann's connection still speaks for her seat.
    ann.client.send(ann.army(2, "west_german")).unwrap();
    until("ann's army", || seat(&host.lobby(), 2).faction_code == "west_german");

    // The host moves a guest, and themselves.
    host.move_seat(3).unwrap();
    bob.sees("bob moved", |lobby| seat(lobby, 3).team == 0 && seat(lobby, 3).faction_code == "soviet");
    host.move_seat(1).unwrap();
    bob.sees("the host moved", |lobby| seat(lobby, 1).team == 1);

    // Teams 1 (host, ann) is full of people now; with a third guest beside bob nobody can move.
    let cid = Guest::join(&host, "cid");
    assert_eq!(seat(&cid.lobby, cid.seat).team, 0);
    assert!(bob.refused(ClientMsg::SwitchTeam).contains("full"));
    assert!(host.move_seat(3).unwrap_err().contains("full"));
    assert!(host.move_seat(9).is_err());
    host.start_match().unwrap();
    assert!(bob.refused(ClientMsg::SwitchTeam).contains("locked"));
    assert!(host.move_seat(3).is_err());
}

#[test]
fn switching_trades_places_with_the_computer_and_survives_a_rejoin() {
    let mut lobby = room(1);
    lobby.slots[2].controller = SlotController::TacticalAi;
    lobby.slots[3].controller = SlotController::TacticalAi;
    let host = NetHost::bind("127.0.0.1:0", lobby).unwrap();
    let mut ann = Guest::join(&host, "ann");
    ann.client.send(ClientMsg::SwitchTeam).unwrap();
    ann.sees("the trade", |lobby| seat(lobby, 2).team == 1);
    let ais: Vec<_> = ann.lobby.slots.iter().filter(|s| s.controller == SlotController::TacticalAi).collect();
    assert_eq!(ais.len(), 2);
    let moved = ais.iter().find(|slot| slot.team == 0).expect("one computer player came over");
    assert_eq!(moved.faction_code, "soviet");
    host.start_match().unwrap();
    // Orders of every seat still reach the right army.
    let sims = host.lobby().sim_seats();
    ann.client.send_commands(2, vec![poz2_sim::SimCommand::Retreat { squad_id: 7 }]).unwrap();
    let mut tick = 0;
    until("ann's order", || {
        let bundle = host.seal_and_broadcast_tick(tick, None);
        tick += 1;
        let from = bundle.player_commands.iter().find(|(_, orders)| !orders.is_empty());
        from.is_some_and(|(sim, _)| sims[usize::from(*sim)] == 2)
    });
}

#[test]
fn a_claimed_lan_start_is_seen_at_once_and_cannot_be_stolen() {
    let host = NetHost::bind("127.0.0.1:0", room(1)).unwrap();
    let mut ann = Guest::join(&host, "ann");
    let mut bob = Guest::join(&host, "bob");
    let mut cid = Guest::join(&host, "cid");

    bob.client.send(start_spot(1)).unwrap();
    for guest in [&mut bob, &mut cid] {
        guest.sees("bob's claim", |lobby| lobby.start_picks == [(3, 1)]);
    }
    assert!(cid.refused(start_spot(1)).contains("already claimed"));
    assert_eq!(host.lobby().start_picks, [(3, 1)]);
    assert!(cid.refused(start_spot(2)).contains("no such start"));

    // The other team has starts of its own, and neither team sees the other's.
    ann.client.send(start_spot(1)).unwrap();
    ann.sees("ann's claim", |lobby| lobby.start_picks == [(2, 1)]);
    assert!(host.claim_start_spot(1, 1).unwrap_err().contains("already claimed"));
    host.claim_start_spot(1, 0).unwrap();
    ann.sees("the host's claim", |lobby| lobby.start_picks == [(1, 0), (2, 1)]);
    assert!(host.claim_start_spot(3, 0).is_err(), "a guest's seat is not the host's to claim for");
    assert_eq!(host.lobby_for(1).start_picks, [(1, 0), (2, 1)]);

    // Claiming it again gives it up, and then the team mate can have it.
    bob.client.send(start_spot(1)).unwrap();
    cid.sees("bob's start is free", |lobby| lobby.start_picks.is_empty());
    cid.client.send(start_spot(1)).unwrap();
    bob.sees("cid's claim", |lobby| lobby.start_picks == [(4, 1)]);
    // Taking another one gives up the first.
    cid.client.send(start_spot(0)).unwrap();
    bob.sees("cid's other claim", |lobby| lobby.start_picks == [(4, 0)]);
    bob.client.send(start_spot(1)).unwrap();
    cid.sees("both claims", |lobby| lobby.start_picks == [(3, 1), (4, 0)]);

    // Whoever leaves frees theirs.
    drop(cid);
    bob.sees("cid's start is free", |lobby| lobby.start_picks == [(3, 1)]);

    host.start_match().unwrap();
    for guest in [&mut ann, &mut bob] {
        guest.sees("the start", |lobby| lobby.started);
        assert!(guest.lobby.start_picks.is_empty());
        let sims = guest.lobby.sim_seats();
        let of = |id: u8| sims.iter().position(|seat| *seat == id).unwrap() as u8;
        let mut want = vec![(of(1), 0), (of(2), 1), (of(3), 1)];
        want.sort_unstable();
        assert_eq!(guest.lobby.rules.team_start_assignments, want);
    }
    assert!(ann.refused(start_spot(0)).contains("locked"));
}

#[test]
fn a_lan_loadout_is_shown_to_the_own_team_until_the_start() {
    let host = NetHost::bind("127.0.0.1:0", room(1)).unwrap();
    let mut ann = Guest::join(&host, "ann");
    let bob = Guest::join(&host, "bob");
    let mut cid = Guest::join(&host, "cid");
    bob.client.send(ClientMsg::SetLoadout { commanders: vec![11, 0, 12, 12, 13, 14], bulletins: vec![21] }).unwrap();
    cid.sees("bob's loadout", |lobby| seat(lobby, 3).commanders == [11, 12, 13] && seat(lobby, 3).bulletins == [21]);
    host.set_loadout(1, &[31], &[41, 42]).unwrap();
    ann.sees("the host's loadout", |lobby| seat(lobby, 1).commanders == [31] && seat(lobby, 1).bulletins == [41, 42]);
    assert!(seat(&ann.lobby, 3).commanders.is_empty() && seat(&ann.lobby, 3).bulletins.is_empty());
    assert!(host.set_loadout(3, &[1], &[]).is_err());
    host.start_match().unwrap();
    ann.sees("every loadout", |lobby| lobby.started && seat(lobby, 3).commanders == [11, 12, 13]);
    let late = ClientMsg::SetLoadout { commanders: vec![1], bulletins: Vec::new() };
    assert!(ann.refused(late).contains("locked"));
}

#[test]
fn the_lobby_seed_decides_the_sides_of_a_lan_map_for_everybody() {
    let mut seen = [false; 2];
    for seed in 0..12 {
        let mut lobby = room(seed);
        lobby.map_sides_randomized = true;
        let host = NetHost::bind("127.0.0.1:0", lobby).unwrap();
        let guest = Guest::join(&host, "ann");
        assert_eq!(guest.lobby.swap_map_sides, map_sides_swapped(seed));
        assert_eq!(guest.lobby.swap_map_sides, host.lobby().swap_map_sides);
        seen[usize::from(guest.lobby.swap_map_sides)] = true;
    }
    assert_eq!(seen, [true, true], "both ways come up");

    let host = NetHost::bind("127.0.0.1:0", room(1)).unwrap();
    let mut ann = Guest::join(&host, "ann");
    ann.client.send(start_spot(0)).unwrap();
    ann.sees("ann's claim", |lobby| !lobby.start_picks.is_empty());
    host.set_map_sides(MapSides::Swapped);
    ann.sees("the new side", |lobby| lobby.swap_map_sides && lobby.start_picks.is_empty());
    host.start_match().unwrap();
    ann.sees("the start", |lobby| lobby.started && lobby.swap_map_sides);
    host.set_map_sides(MapSides::Standard);
    assert!(host.lobby().swap_map_sides, "locked once it runs");
}

// ---- session server --------------------------------------------------------------------

struct Player {
    peer: GamePeer,
    picks: Vec<(u8, usize)>,
    /// Which teams' picks this player was ever sent.
    pick_teams: Vec<u8>,
    errors: Vec<String>,
}

impl Player {
    fn id(&self) -> u8 {
        self.peer.player_id().unwrap()
    }

    fn pump(&mut self) {
        for event in self.peer.poll() {
            match event {
                PeerEvent::Net(NetMsg::TeamStartPicks { team, picks }) => {
                    self.picks = picks;
                    self.pick_teams.push(team);
                }
                PeerEvent::Net(NetMsg::Error { message }) => self.errors.push(message),
                _ => {}
            }
        }
    }

    fn refused(&mut self, msg: NetMsg) -> String {
        self.pump();
        self.errors.clear();
        self.peer.send(msg).unwrap();
        until("a refusal", || {
            self.pump();
            !self.errors.is_empty()
        });
        self.errors.remove(0)
    }

    fn army(&mut self, code: &str) {
        let loadout = NetMsg::SetLoadout { faction_code: Some(code.into()), commanders: None, bulletins: None };
        self.peer.send(loadout).unwrap();
    }
}

fn all_see(players: &mut [Player], what: &str, pred: impl Fn(&Player) -> bool) {
    until(what, || {
        players.iter_mut().for_each(Player::pump);
        players.iter().all(&pred)
    });
}

fn team_of(player: &Player, seat: u8) -> Option<u8> {
    player.peer.lobby()?.seat(seat).map(|seat| seat.team)
}

/// `count` players in a 2v2 lobby with Team Pick starts. The first one is the lobby host.
fn session(count: usize, sides: MapSides) -> (GameServer, Vec<Player>) {
    let cfg = SessionConfig {
        team_size: TeamSize::TwoVTwo,
        tick_hz: 0,
        rules: team_pick(),
        map_sides: sides,
        start_countdown_ms: 0,
        ..SessionConfig::default()
    };
    let server = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
    let addr = server.local_addr().to_string();
    let mut players = Vec::new();
    for n in 0..count {
        let cfg = PeerConfig { name: format!("p{n}"), ..PeerConfig::default() };
        let peer = GamePeer::connect(&addr, cfg).unwrap();
        players.push(Player { peer, picks: Vec::new(), pick_teams: Vec::new(), errors: Vec::new() });
        all_see(&mut players, "a seat", |p| p.peer.player_id().is_some());
    }
    all_see(&mut players, "everybody", |p| {
        p.peer.lobby().is_some_and(|lobby| lobby.seats.iter().filter(|s| s.status == SeatStatus::Connected).count() == count)
    });
    (server, players)
}

#[test]
fn every_session_player_chooses_their_army_and_only_legal_line_ups_start() {
    let (server, mut players) = session(4, MapSides::Standard);
    for player in &mut players {
        let allied = team_of(player, player.id()) == Some(0);
        player.army(if allied { "british" } else { "west_german" });
    }
    until("all armies", || {
        server.lobby().seats.iter().all(|s| s.faction_code == if s.team == 0 { "british" } else { "west_german" })
    });
    players[1].army("aef");
    let other = players[1].id();
    let bad = if server.lobby().seat(other).unwrap().team == 0 { "german" } else { "aef" };
    players[1].army(bad);
    until("the wrong army", || server.lobby().seat(other).unwrap().faction_code == bad);
    let why = players[0].refused(NetMsg::ForceStart);
    assert!(why.contains("Allied and Axis"), "{why}");
    assert_eq!(server.phase(), SessionPhase::Lobby);
    let good = if bad == "german" { "soviet" } else { "german" };
    players[1].army(good);
    until("the right army", || server.lobby().seat(other).unwrap().faction_code == good);
    players[0].peer.send(NetMsg::ForceStart).unwrap();
    all_see(&mut players, "the start", |p| p.peer.lobby().is_some_and(|l| l.phase == SessionPhase::InMatch));
}

#[test]
fn a_session_player_switches_teams_and_only_the_lobby_host_moves_others() {
    let (_server, mut players) = session(3, MapSides::Standard);
    let ids: Vec<u8> = players.iter().map(Player::id).collect();
    let teams: Vec<u8> = ids.iter().map(|id| team_of(&players[0], *id).unwrap()).collect();
    // The lonely one's team has the open seat, so somebody of the pair can go there.
    let lonely = teams.iter().position(|t| teams.iter().filter(|o| *o == t).count() == 1).unwrap();
    let mover = (0..3).find(|i| *i != lonely && *i != 0).unwrap();
    let (id, to) = (ids[mover], teams[lonely]);

    players[mover].peer.send(NetMsg::ClaimStartSpot { spot_index: 0 }).unwrap();
    until("the claim", || {
        players[mover].pump();
        players[mover].picks == [(id, 0)]
    });
    assert!(players[mover].refused(NetMsg::SwitchTeam { player_id: Some(ids[0]) }).contains("only the lobby host"));
    players[mover].peer.send(NetMsg::SwitchTeam { player_id: None }).unwrap();
    all_see(&mut players, "the switch", |p| team_of(p, id) == Some(to));
    until("the start is free", || {
        players[mover].pump();
        players[mover].picks.is_empty()
    });
    let army = players[mover].peer.lobby().unwrap().seat(id).unwrap().faction_code.clone();
    assert_eq!(army, if to == 0 { "soviet" } else { "german" });
    assert_eq!(players[0].peer.lobby().unwrap().seats.iter().filter(|s| s.team == to).count(), 2);

    // Back again, moved by the host.
    players[0].peer.send(NetMsg::SwitchTeam { player_id: Some(id) }).unwrap();
    all_see(&mut players, "the way back", |p| team_of(p, id) == Some(teams[mover]));
}

#[test]
fn a_claimed_session_start_is_seen_at_once_and_cannot_be_stolen() {
    let (server, mut players) = session(4, MapSides::Standard);
    let ids: Vec<u8> = players.iter().map(Player::id).collect();
    let team = |i: usize| server.lobby().seat(ids[i]).unwrap().team;
    let mate = (1..4).find(|&i| team(i) == team(0)).unwrap();
    let enemy = (1..4).find(|&i| team(i) != team(0)).unwrap();
    let both_see = |players: &mut [Player], what: &str, want: &[(u8, usize)]| {
        until(what, || {
            players.iter_mut().for_each(Player::pump);
            players[0].picks == want && players[mate].picks == want
        });
    };

    players[0].peer.send(NetMsg::ClaimStartSpot { spot_index: 1 }).unwrap();
    both_see(&mut players, "the claim", &[(ids[0], 1)]);
    assert!(players[mate].refused(NetMsg::ClaimStartSpot { spot_index: 1 }).contains("already claimed"));
    players[enemy].peer.send(NetMsg::ClaimStartSpot { spot_index: 1 }).unwrap();
    until("the enemy's own claim", || {
        players[enemy].pump();
        players[enemy].picks == [(ids[enemy], 1)]
    });
    players[0].peer.send(NetMsg::ClaimStartSpot { spot_index: 1 }).unwrap();
    both_see(&mut players, "it is free again", &[]);
    players[mate].peer.send(NetMsg::ClaimStartSpot { spot_index: 1 }).unwrap();
    both_see(&mut players, "the mate has it", &[(ids[mate], 1)]);

    let own: Vec<u8> = (0..4).map(team).collect();
    for (player, team) in players.iter().zip(&own) {
        assert!(player.pick_teams.iter().all(|t| t == team), "picks went to the wrong team");
    }
    // Whoever leaves frees theirs.
    let gone = players.remove(mate);
    drop(gone);
    until("the start is free", || {
        players[0].pump();
        players[0].picks.is_empty()
    });
}

#[test]
fn a_session_flips_one_coin_for_the_map_sides_and_the_host_may_choose() {
    let mut seen = [false; 2];
    for _ in 0..24 {
        let cfg = SessionConfig { map_sides: MapSides::Random, tick_hz: 0, start_countdown_ms: 0, ..SessionConfig::default() };
        let server = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
        let lobby = server.lobby();
        assert_eq!(lobby.sides_swapped, map_sides_swapped(lobby.session_id));
        seen[usize::from(lobby.sides_swapped)] = true;
    }
    assert_eq!(seen, [true, true], "both ways come up");

    let (server, mut players) = session(4, MapSides::Standard);
    let before = server.lobby();
    assert!(players[1].refused(NetMsg::SetMapSides { sides: MapSides::Swapped }).contains("only the lobby host"));
    players[0].peer.send(NetMsg::SetMapSides { sides: MapSides::Swapped }).unwrap();
    all_see(&mut players, "the new sides", |p| p.peer.lobby().is_some_and(|l| l.sides_swapped));
    for seat in &server.lobby().seats {
        assert_eq!(seat.start_position / 2, 1 - before.seat(seat.player_id).unwrap().start_position / 2);
    }
    players[0].peer.send(NetMsg::ForceStart).unwrap();
    all_see(&mut players, "the start", |p| {
        p.peer.lobby().is_some_and(|l| l.phase == SessionPhase::InMatch && l.sides_swapped)
    });
}

#[test]
fn a_session_loadout_is_shown_to_the_own_team_until_the_start() {
    let (server, mut players) = session(4, MapSides::Standard);
    let id = players[0].id();
    let team = server.lobby().seat(id).unwrap().team;
    let texts = |ids: &[u32]| Some(ids.iter().map(ToString::to_string).collect());
    let loadout = NetMsg::SetLoadout { faction_code: None, commanders: texts(&[11, 12, 13]), bulletins: texts(&[21, 22]) };
    players[0].peer.send(loadout).unwrap();
    let ids = |p: &Player| {
        let lobby = p.peer.lobby()?;
        lobby.seat(id).map(|seat| (seat.commander_ids(), seat.bulletin_ids()))
    };
    let full = Some((vec![11, 12, 13], vec![21, 22]));
    let none = Some((Vec::new(), Vec::new()));
    all_see(&mut players, "the loadout", |p| {
        ids(p) == if team_of(p, p.id()) == Some(team) { full.clone() } else { none.clone() }
    });
    players[0].peer.send(NetMsg::ForceStart).unwrap();
    all_see(&mut players, "the start", |p| ids(p) == full);
}

// ---- a player who leaves before the start ----------------------------------------------

/// Three players in a 2v2: the first two Allies in Team 1, the third the Axis in Team 2.
fn two_allies_and_an_enemy() -> (GameServer, Vec<Player>) {
    let (server, mut players) = session(3, MapSides::Standard);
    let ids: Vec<u8> = players.iter().map(Player::id).collect();
    for (who, team) in [(2, 1), (1, 0)] {
        if server.lobby().seat(ids[who]).unwrap().team != team {
            players[who].peer.send(NetMsg::SwitchTeam { player_id: Some(ids[who]) }).unwrap();
            until("the other team", || server.lobby().seat(ids[who]).unwrap().team == team);
        }
    }
    for (player, code) in players.iter_mut().zip(["soviet", "british", "german"]) {
        player.army(code);
    }
    until("the armies", || {
        let lobby = server.lobby();
        let army = |id: u8| lobby.seat(id).unwrap().faction_code.clone();
        ids.iter().map(|id| army(*id)).eq(["soviet", "british", "german"])
    });
    (server, players)
}

/// The first player leaves; everybody else learns that the seat is open.
fn first_leaves(server: &GameServer, players: &mut Vec<Player>) {
    let first = players[0].id();
    players.remove(0).peer.close();
    all_see(players, "the empty seat", |p| {
        let seat = p.peer.lobby().and_then(|l| l.seat(first).cloned()).unwrap();
        seat.status == SeatStatus::Open && seat.name.is_empty()
    });
    assert_eq!(server.lobby().lobby_host, Some(players[0].id()));
}

/// Player 1 (Soviet) leaves the lobby, Player 2 (British) launches: nobody plays for Player 1,
/// and Player 2 keeps the seat number, the team and the British.
#[test]
fn who_leaves_a_session_lobby_is_not_in_the_match_and_the_others_keep_their_armies() {
    let (server, mut players) = two_allies_and_an_enemy();
    let (second, third) = (players[1].id(), players[2].id());
    first_leaves(&server, &mut players);
    players[0].peer.send(NetMsg::ForceStart).unwrap();
    all_see(&mut players, "the start", |p| p.peer.lobby().is_some_and(|l| l.phase == SessionPhase::InMatch));

    // The games put an army on the map for every seat they are told of.
    let told: Vec<_> = players.iter().map(|p| p.peer.lobby().unwrap().clone()).chain([server.lobby()]).collect();
    for lobby in told {
        let armies: Vec<_> = lobby.seats.iter().map(|s| (s.player_id, s.team, s.faction_code.as_str())).collect();
        assert_eq!(armies, [(second, 0, "british"), (third, 1, "german")]);
    }
    assert_eq!((players[0].id(), players[1].id()), (second, third));
}

/// The starts of Team Pick go by the armies that play, not by the seats that stayed open.
#[test]
fn a_session_start_pick_follows_its_player_past_an_open_seat() {
    let (server, mut players) = two_allies_and_an_enemy();
    let second = players[1].id();
    players[1].peer.send(NetMsg::ClaimStartSpot { spot_index: 1 }).unwrap();
    until("the pick", || {
        players[1].pump();
        players[1].picks == [(second, 1)]
    });
    first_leaves(&server, &mut players);
    players[0].peer.send(NetMsg::ForceStart).unwrap();
    until("the start", || server.phase() == SessionPhase::InMatch);
    assert_eq!(server.lobby().rules.team_start_assignments, [(0, 1)]);
}

#[test]
fn a_lan_guest_who_leaves_before_the_start_leaves_no_army_behind() {
    let mut lobby = room(1);
    // A room with nobody at its own machine: guests take seats 1 and 2.
    lobby.slots[0].controller = SlotController::Empty;
    let host = NetHost::bind("127.0.0.1:0", lobby).unwrap();
    let ann = Guest::join(&host, "ann");
    let mut bob = Guest::join(&host, "bob");
    assert_eq!((ann.seat, bob.seat), (1, 2));
    ann.client.send(ann.army(1, "soviet")).unwrap();
    bob.client.send(bob.army(2, "british")).unwrap();
    bob.sees("both armies", |lobby| {
        seat(lobby, 1).faction_code == "soviet" && seat(lobby, 2).faction_code == "british"
    });
    drop(ann);
    bob.sees("the empty seat", |lobby| seat(lobby, 1).controller == SlotController::Empty);
    host.start_match().unwrap();
    bob.sees("the start", |lobby| lobby.started);
    assert_eq!(bob.lobby.sim_seats(), [2]);
    let own = seat(&bob.lobby, 2);
    assert_eq!((own.team, own.faction_code.as_str()), (0, "british"));
    assert_eq!(own.controller, SlotController::Human { name: "bob".into(), connected: true });
}

/// Whoever comes back to a lobby they left joins it anew, in the old seat while it is open.
#[test]
fn a_lan_guest_comes_back_to_the_lobby_they_left() {
    let host = NetHost::bind("127.0.0.1:0", room(1)).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let _ann = Guest::join(&host, "ann");
    let welcome = |client: &NetClient| {
        let mut got = None;
        until("a welcome", || {
            for msg in client.poll_messages() {
                if let ServerMsg::Welcome { assigned_player_id, rejoin_token, .. } = msg {
                    got = Some((assigned_player_id, rejoin_token));
                }
            }
            got.is_some()
        });
        got.unwrap()
    };
    let bob = NetClient::connect(&addr, "bob", None).unwrap();
    let (old, token) = welcome(&bob);
    assert_eq!(old, 3);
    drop(bob);
    until("the empty seat", || seat(&host.lobby(), 3).controller == SlotController::Empty);
    let bob = NetClient::connect(&addr, "bob", Some(token.clone())).unwrap();
    let (again, fresh) = welcome(&bob);
    assert_eq!(again, 3);
    assert_ne!(fresh, token);
    drop(bob);
    until("the empty seat", || seat(&host.lobby(), 3).controller == SlotController::Empty);
    // Somebody else took it meanwhile: the next one it is.
    let cat = Guest::join(&host, "cat");
    assert_eq!(cat.seat, 3);
    let bob = NetClient::connect(&addr, "bob", Some(fresh)).unwrap();
    assert_eq!(welcome(&bob).0, 4);
}

/// Issue #63: a coin says which team is the Allies, so the first to join is not always one. An
/// army somebody picks counts for more, and the others fit in.
#[test]
fn issue63_the_first_player_of_a_lobby_is_not_always_an_ally() {
    let mut seen = [false; 2];
    for round in 0..64 {
        let cfg = SessionConfig { army_sides: ArmySides::Random, tick_hz: 0, ..SessionConfig::default() };
        let mut core = SessionCore::new(cfg, PrivateEloStore::in_memory());
        let allies = ArmySides::Random.allies_team(core.session_id());
        let join = |core: &mut SessionCore, conn: u64| {
            core.on_connect(conn, 0);
            let hello = format!(r#"{{"Hello":{{"name":"p{conn}"}}}}"#);
            core.on_message(conn, serde_json::from_str(&hello).unwrap(), 0);
        };
        let sides = |core: &SessionCore| -> Vec<(u8, bool)> {
            let seats = core.lobby().seats;
            let there = seats.iter().filter(|s| s.status == SeatStatus::Connected);
            there.map(|s| (s.team, ["soviet", "aef", "british"].contains(&s.faction_code.as_str()))).collect()
        };
        join(&mut core, 1);
        join(&mut core, 2);
        assert_eq!(sides(&core), [(0, allies == 0), (1, allies == 1)], "round {round}");
        assert!(core.rules().is_team_pick(), "a new lobby has Team Pick starts");
        seen[usize::from(allies)] = true;

        // Both leave, the first comes back and wants the other side: the second makes way.
        core.on_disconnect(1, 0);
        core.on_disconnect(2, 0);
        join(&mut core, 3);
        let first = core.lobby().seats.into_iter().find(|s| s.status == SeatStatus::Connected).unwrap();
        let wants = if first.faction_code == "soviet" { "german" } else { "british" };
        let pick = NetMsg::SetLoadout { faction_code: Some(wants.into()), commanders: None, bulletins: None };
        core.on_message(3, pick, 0);
        join(&mut core, 4);
        let now = sides(&core);
        assert_eq!(now.len(), 2);
        assert_ne!(now[0].1, now[1].1, "round {round}: Allies against Axis");
        assert_eq!(now.iter().find(|s| s.0 == first.team).unwrap().1, wants == "british");
    }
    assert_eq!(seen, [true; 2], "both ways in 64 lobbies");
}
