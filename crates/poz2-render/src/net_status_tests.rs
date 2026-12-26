//! Ping colours, chimes and the LAN guest's side of the lockstep.

use super::*;
use poz2_net::{LobbySlot, NetClient, NetHost, ServerMsg};
use poz2_sim::{SimCommand, SquadRole};
use crate::SimPoseInterpolation;

fn seat(id: u8, name: &str, ready: bool) -> RosterSeat {
    RosterSeat { id, name: name.into(), human: !name.is_empty(), ready }
}

fn roster(seats: &[RosterSeat]) -> Roster {
    Roster { lobby_id: 7, seats: seats.to_vec(), started: false }
}

#[test]
fn m72_ping_colours_follow_the_thresholds() {
    for (ms, want) in [(0, LinkHealth::Good), (79, LinkHealth::Good), (80, LinkHealth::Fair), (150, LinkHealth::Fair), (151, LinkHealth::Bad), (5000, LinkHealth::Bad)] {
        assert_eq!(LinkHealth::of_ping(ms), want, "{ms} ms");
        let (line, health) = NetLink::Remote { ping_ms: Some(ms), connected: true }.chip().unwrap();
        assert_eq!((line, health), (format!("PING  {ms} ms"), want));
    }
    let colors = [LinkHealth::Good, LinkHealth::Fair, LinkHealth::Bad].map(|h| h.color().to_srgba());
    assert!(colors[0].green > colors[0].red && colors[2].red > colors[2].green);
    assert!(colors[1].red > 0.8 && colors[1].green > 0.6, "amber");
    assert_eq!(NetLink::Offline.chip(), None);
    assert_eq!(NetLink::Remote { ping_ms: None, connected: true }.chip().unwrap().1, LinkHealth::Neutral);
    assert_eq!(NetLink::Remote { ping_ms: Some(20), connected: false }.chip().unwrap(), ("NO CONNECTION".into(), LinkHealth::Bad));
    assert_eq!(NetLink::Hosting { guests: 1 }.chip().unwrap().0, "HOSTING  1 GUEST");
    assert_eq!(NetLink::Remote { ping_ms: Some(42), connected: true }.hud_suffix(), "  |  42 ms");
    assert_eq!(NetLink::Offline.hud_suffix(), "");
}

#[test]
fn m72_each_lobby_event_has_one_chime() {
    let alone = roster(&[seat(1, "Ann", false), seat(2, "", false)]);
    let both = roster(&[seat(1, "Ann", false), seat(2, "Bob", false)]);
    let ready = roster(&[seat(1, "Ann", false), seat(2, "Bob", true)]);
    let swapped = roster(&[seat(1, "Bob", true), seat(2, "Ann", false)]);
    let started = Roster { started: true, ..ready.clone() };
    assert_eq!(both.chime_since(&alone), Some(LobbyChime::Joined));
    assert_eq!(alone.chime_since(&both), Some(LobbyChime::Left));
    assert_eq!(ready.chime_since(&both), Some(LobbyChime::Ready));
    assert_eq!(both.chime_since(&ready), Some(LobbyChime::NotReady));
    assert_eq!(started.chime_since(&ready), Some(LobbyChime::MatchStart));
    assert_eq!(swapped.chime_since(&ready), None, "changing seats is nobody joining");
    assert_eq!(ready.chime_since(&ready), None);
    assert_eq!(ready.chime_since(&started), None, "a match that ends starts nothing");
    let other = Roster { lobby_id: 8, ..both.clone() };
    assert_eq!(other.chime_since(&alone), None, "another lobby");
}

/// Every chime names a clip of the live install, and the bank decodes it.
#[test]
fn m72_every_chime_has_a_retail_clip() {
    let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
    for chime in LobbyChime::ALL {
        let clip = crate::audio::lobby_chime_clip(chime);
        let raw = vfs.read(&format!("data/sound/wav/{clip}")).unwrap_or_else(|e| panic!("{clip}: {e}"));
        assert!(raw.len() > 10_000, "{clip}");
    }
}

#[test]
fn m72_lan_warnings_are_said_once_per_match() {
    let mut health = LanClientHealth::default();
    assert_eq!(health.note_bundle(0, true), None);
    assert!(health.note_bundle(32, false).unwrap().contains("tick 32"));
    assert_eq!(health.note_bundle(64, false), None);
    assert_eq!(health.note_connection(true, false), None);
    assert!(health.note_connection(false, false).unwrap().contains("Rejoin"));
    assert_eq!(health.note_connection(false, false), None);
    // The next match starts at tick 0 again.
    assert_eq!(health.note_bundle(0, true), None);
    assert!(health.note_bundle(32, false).is_some());
    assert_eq!(LanClientHealth::default().note_connection(false, true), None, "the host left after the match");
}

fn wait_for<T>(what: &str, mut poll: impl FnMut() -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(got) = poll() {
            return got;
        }
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn human(name: &str) -> SlotController {
    SlotController::Human { name: name.into(), connected: true }
}

fn slot(player_id: u8, team: u8, faction: &str, controller: SlotController) -> LobbySlot {
    LobbySlot {
        player_id,
        team,
        faction_code: faction.into(),
        controller,
        ready: false,
        ai_level: poz2_net::default_ai_level(),
        client_version: String::new(),
    }
}

/// The real `step_simulation` with everything it reads, around `net`.
fn match_app(world: SimWorld, local: u8, net: NetMode) -> App {
    let mut app = App::new();
    let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(world);
    sim.local_player_id = local;
    sim.active_net = net;
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.open = false;
    app.insert_resource(sim).insert_resource(lobby);
    app.init_resource::<Time>()
        .init_resource::<crate::input::PlayerControlState>()
        .init_resource::<crate::postgame::PostgameState>()
        .init_resource::<crate::chat_ping::ChatState>()
        .init_resource::<crate::lobby::ReplayPlaybackState>()
        .init_resource::<crate::ReplaySnapshotCache>()
        .init_resource::<SimPoseInterpolation>();
    app.add_systems(Update, crate::step_simulation);
    app
}

/// The LAN bug: a guest in lobby seat 3 (sim player 1) gives an order with the client's own
/// systems, the host takes it, and both worlds run it.
#[test]
fn m72_a_lan_guests_orders_reach_the_host_and_both_worlds() {
    let lobby = MatchLobbyConfig {
        match_id: 72,
        map_path: "maps/test.sgb".into(),
        seed: 72,
        slots: vec![
            slot(1, 0, "soviet", human("Host")),
            slot(2, 1, "german", SlotController::Empty),
            slot(3, 1, "german", SlotController::Empty),
        ],
        started: false,
        rules: Default::default(),
        host_release: None, active_mods: Vec::new(), mod_set_hash: String::new(),
    };
    let host = NetHost::bind("127.0.0.1:0", lobby).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    // Seat 2 is taken first, then closed, so the guest's seat and sim number differ by two.
    host.update_slot(1, "german".into(), 1, SlotController::TacticalAi);
    let client = NetClient::connect(&addr, "Guest", None).unwrap();
    let seat = wait_for("the welcome", || {
        client.poll_messages().into_iter().find_map(|m| match m {
            ServerMsg::Welcome { assigned_player_id, .. } => Some(assigned_player_id),
            _ => None,
        })
    });
    assert_eq!(seat, 3);
    host.update_slot(1, "german".into(), 1, SlotController::Empty);
    host.start_match().unwrap();
    wait_for("the start", || client.poll_messages().into_iter().find(|m| matches!(m, ServerMsg::MatchStarted { .. })));

    let mut world = crate::m20_replay_tests::flat_world(72);
    let squad = world.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let guest_net = NetMode::Client { client, assigned_player_id: Some(seat), rejoin_token: None };
    let mut guest = match_app(world.clone(), 1, guest_net);
    let mut host_app = match_app(world, 0, NetMode::Host(host));

    let (x, z) = (12.0, -9.0);
    guest.world_mut().resource_mut::<SimResource>().issue_local_commands(&[SimCommand::Move { squad_id: squad, x, z, facing: None }]);
    guest.update();
    let ordered = |app: &App| {
        let squad = &app.world().resource::<SimResource>().world.squads[&squad];
        squad.target_pos.is_some() || !squad.waypoints.is_empty()
    };
    assert!(!ordered(&guest), "a guest's order waits for the host's tick");
    // M85: a tick waits for its moment on a guest, so time must pass there.
    let frame = |guest: &mut App| {
        guest.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(20));
        guest.update();
    };
    wait_for("the order on both peers", || {
        host_app.world_mut().resource_mut::<SimResource>().accumulator = crate::SIM_DT;
        host_app.update();
        frame(&mut guest);
        (ordered(&host_app) && ordered(&guest)).then_some(())
    });
    let tick = host_app.world().resource::<SimResource>().world.tick;
    wait_for("the last tick", || {
        frame(&mut guest);
        (guest.world().resource::<SimResource>().world.tick == tick).then_some(())
    });
    let hash = |app: &App| app.world().resource::<SimResource>().world.state_hash();
    assert_eq!(hash(&host_app), hash(&guest));
}

/// A wrong world on a guest is reported in the chat at the host's next hashed tick.
#[test]
fn m72_a_guest_is_told_when_its_world_differs() {
    let mut world = crate::m20_replay_tests::flat_world(72);
    let hash = world.state_hash();
    let tick = |host_state_hash| TickBundle { tick: 0, player_commands: Vec::new(), host_state_hash };
    assert!(apply_lan_bundle(&mut world.clone(), &tick(Some(hash)), |_| {}));
    assert!(apply_lan_bundle(&mut world.clone(), &tick(None), |_| {}));
    let mut seen = None;
    assert!(!apply_lan_bundle(&mut world, &tick(Some(hash ^ 1)), |w| seen = Some(w.tick)));
    assert_eq!((seen, world.tick), (Some(0), 1), "the pose snapshot is taken before the step");
}
