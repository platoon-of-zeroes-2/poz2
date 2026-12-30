//! A guest whose match drifts away from the host's, on a real connection and through the
//! client's own `step_simulation`: everybody is told, nobody plays on, one press repairs it.

use poz2_net::{LobbySlot, MatchLobbyConfig, ServerMsg, SlotController};

use super::*;
use crate::SIM_DT;
use crate::ui_button::Interaction;
use crate::chat_ping::ChatState;

fn until<T>(what: &str, mut poll: impl FnMut() -> Option<T>) -> T {
    let start = std::time::Instant::now();
    loop {
        if let Some(got) = poll() {
            return got;
        }
        assert!(start.elapsed().as_secs() < 20, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
}

fn seat(player_id: u8, team: u8, faction: &str, controller: SlotController) -> LobbySlot {
    LobbySlot {
        player_id,
        team,
        faction_code: faction.into(),
        controller,
        ready: false,
        ai_level: poz2_net::default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    }
}

fn room() -> NetHost {
    let host = SlotController::Human { name: "Host".into(), connected: true };
    let lobby = MatchLobbyConfig {
        match_id: 96,
        map_path: "maps/test.sgb".into(),
        seed: 96,
        slots: vec![seat(1, 0, "soviet", host), seat(2, 1, "german", SlotController::Empty)],
        started: false,
        rules: Default::default(),
        host_release: None,
        active_mods: Vec::new(),
        mod_set_hash: String::new(),
        stats_hash: String::new(),
        start_picks: Vec::new(),
        map_sides_randomized: false,
        swap_map_sides: false,
        launch_countdown_ms: None,
        tuning_mods: Default::default(),
    };
    NetHost::bind("127.0.0.1:0", lobby).unwrap()
}

/// The real clock and window of a match on `net`.
fn game(world: SimWorld, local: u8, net: NetMode) -> App {
    let mut app = App::new();
    let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(world);
    sim.local_player_id = local;
    sim.active_net = net;
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.open = false;
    lobby.lobby.started = true;
    app.insert_resource(sim)
        .insert_resource(lobby)
        .init_resource::<Time>()
        .init_resource::<PlayerControlState>()
        .init_resource::<PauseMenuState>()
        .init_resource::<crate::postgame::PostgameState>()
        .init_resource::<ChatState>()
        .init_resource::<ReplayPlaybackState>()
        .init_resource::<crate::ReplaySnapshotCache>()
        .init_resource::<SimPoseInterpolation>()
        .init_resource::<CorpseTracker>()
        .add_plugins(DesyncRecoveryPlugin)
        .add_systems(Update, crate::step_simulation);
    app
}

fn frame(app: &mut App) {
    app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(60));
    app.update();
}

fn view(app: &App) -> Option<View> {
    app.world().resource::<MatchSync>().view()
}

fn world_of(app: &App) -> &SimWorld {
    &app.world().resource::<SimResource>().world
}

fn press(app: &mut App, action: SyncAction) {
    let mut buttons = app.world_mut().query::<(Entity, &SyncAction)>();
    let button = buttons.iter(app.world()).find(|(_, a)| **a == action).unwrap().0;
    app.world_mut().entity_mut(button).insert(Interaction::Pressed);
    frame(app);
    app.world_mut().entity_mut(button).insert(Interaction::None);
}

/// Host and guest in a running match, the guest's world a manpower richer than the host's.
fn drifted_match() -> (App, App) {
    let host = room();
    let client = NetClient::connect(&host.local_addr().unwrap().to_string(), "Guest", None).unwrap();
    let mine = until("the welcome", || {
        client.poll_messages().into_iter().find_map(|m| match m {
            ServerMsg::Welcome { assigned_player_id, .. } => Some(assigned_player_id),
            _ => None,
        })
    });
    host.start_match().unwrap();
    until("the start", || client.poll_messages().into_iter().find(|m| matches!(m, ServerMsg::MatchStarted { .. })));
    let world = crate::m20_replay_tests::flat_world(96);
    let mut other = world.clone();
    other.players[1].resources.manpower += 1.0;
    assert_ne!(world.state_hash(), other.state_hash());
    let net = NetMode::Client { client, assigned_player_id: Some(mine), rejoin_token: None };
    let (mut host, mut guest) = (game(world, 0, NetMode::Host(host)), game(other, 1, net));
    until("the alert on both", || {
        frame(&mut host);
        frame(&mut guest);
        (view(&host).is_some() && view(&guest).is_some()).then_some(())
    });
    (host, guest)
}

#[test]
fn one_press_brings_a_drifted_guest_back_and_the_match_waits_for_it() {
    let (mut host, mut guest) = drifted_match();
    let (theirs, mine) = (view(&host).unwrap(), view(&guest).unwrap());
    assert_eq!((theirs.title, mine.title), ("OUT OF SYNC - MATCH PAUSED", "OUT OF SYNC - MATCH PAUSED"));
    assert!(theirs.line.contains("Guest is out of step"), "{}", theirs.line);
    assert_eq!(theirs.actions, [SyncAction::DropPlayers]);
    assert_eq!(mine.actions, [SyncAction::Resync, SyncAction::Rejoin, SyncAction::Leave]);

    let stopped = world_of(&host).tick;
    for _ in 0..20 {
        frame(&mut host);
        frame(&mut guest);
    }
    assert_eq!(world_of(&host).tick, stopped, "no tick is sealed meanwhile");

    press(&mut guest, SyncAction::Resync);
    until("the match to go on", || {
        frame(&mut host);
        frame(&mut guest);
        (world_of(&host).tick > stopped + 4 && view(&host).is_none() && view(&guest).is_none()).then_some(())
    });
    host.world_mut().resource_mut::<SimResource>().paused = true;
    until("the last tick", || {
        frame(&mut guest);
        (world_of(&guest).tick == world_of(&host).tick).then_some(())
    });
    assert_eq!(world_of(&guest).state_hash(), world_of(&host).state_hash());
}

#[test]
fn the_host_may_go_on_without_a_guest_who_stalls() {
    let (mut host, mut guest) = drifted_match();
    let stopped = world_of(&host).tick;
    press(&mut host, SyncAction::DropPlayers);
    until("the host to go on", || {
        frame(&mut host);
        (world_of(&host).tick > stopped && view(&host).is_none()).then_some(())
    });
    let lost = until("the guest to hear of it", || {
        frame(&mut guest);
        view(&guest).filter(|v| v.title == "CONNECTION LOST")
    });
    assert_eq!(lost.actions, [SyncAction::Rejoin, SyncAction::Leave]);
    assert!(lost.line.contains("out of step"), "{}", lost.line);

    // Rejoin Match asks for nothing: the old line knows the address and the seat.
    press(&mut guest, SyncAction::Rejoin);
    frame(&mut guest);
    assert!(guest.world().resource::<MatchSync>().holds_the_world());
    until("the new line", || {
        frame(&mut guest);
        matches!(guest.world().resource::<LobbyState>().net, NetMode::Client { .. }).then_some(())
    });
    until("the host's answer", || {
        let lobby = guest.world().resource::<LobbyState>();
        let NetMode::Client { client, .. } = &lobby.net else { return None };
        client.poll_messages().into_iter().find(|m| matches!(m, ServerMsg::RejoinCatchup { .. }))
    });
}

#[test]
fn the_window_names_everybody_and_shows_the_way_back() {
    let names = |n: usize| ["Ann", "Bob", "Cid"][..n].iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(named(&names(1)), "Ann");
    assert_eq!(named(&names(2)), "Ann and Bob");
    assert_eq!(named(&names(3)), "Ann, Bob and Cid");

    let mut sync = MatchSync::default();
    assert_eq!(sync.view(), None);
    let tick = (75.0 / SIM_DT) as u64;
    sync.fell_apart(tick, names(2), false, Part::Session);
    let view = sync.view().unwrap();
    assert!(view.line.contains("Ann and Bob are out of step") && view.actions.is_empty(), "{view:?}");
    sync.fell_apart(tick, names(1), true, Part::Session);
    assert!(sync.view().unwrap().progress.contains("server"));
    sync.resync_asked();
    assert!(sync.view().unwrap().progress.starts_with("Resyncing"));
    sync.world_loaded(tick);
    assert!(sync.view().unwrap().progress.starts_with("Resynced"));
    sync.in_step_again();
    assert!(!sync.is_open());

    sync.line_lost(None, Part::Guest);
    assert!(!sync.holds_the_world());
    sync.way_back = WayBack::Joining;
    assert!(sync.holds_the_world() && sync.view().unwrap().actions == [SyncAction::Leave]);
    sync.way_back = WayBack::Failed { why: "nobody answered".into(), line: false };
    let view = sync.view().unwrap();
    assert!(view.progress.contains("nobody answered") && view.actions.contains(&SyncAction::Rejoin));
}

/// Leave Match in this window costs what Quit Match does, and says so first. A match whose server
/// is gone is left at once.
#[test]
fn a_ranked_match_warns_here_too() {
    use crate::lobby::session_room::tests::{automatch, join};
    let server = automatch(poz2_net::TeamSize::OneVOne, &["Ann", "Bob"]);
    let mut app = game(crate::m20_replay_tests::flat_world(96), 0, NetMode::Offline);
    let mut bridge = crate::SessionPeerBridge::default();
    bridge.attach(join(&server, "Ann"));
    bridge.lobby = Some(server.lobby());
    bridge.world_ready = true;
    app.insert_resource(bridge);
    let leave = |app: &mut App| {
        let mut sync = app.world_mut().resource_mut::<MatchSync>();
        sync.fell_apart(7, vec!["Ann".into()], true, Part::Session);
        sync.asked = Some(SyncAction::Leave);
        app.world_mut().run_system_cached(drive_way_back).unwrap();
        let asks = app.world_mut().resource_mut::<LobbyState>().leave_prompt.take().is_some();
        (asks, app.world().resource::<PauseMenuState>().quit_to_lobby_requested, view(app).is_some())
    };
    assert_eq!(leave(&mut app), (true, false, true), "it asks, and the window stays");
    app.insert_resource(crate::SessionPeerBridge::default());
    assert_eq!(leave(&mut app), (false, true, false));
}
