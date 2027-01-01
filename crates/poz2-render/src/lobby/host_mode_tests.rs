//! *vs AI | Public | Private* in the lobby, with real hosts, rooms and servers on this machine.

use bevy::input::keyboard::KeyboardInput;
use poz2_net::p2p::P2pNetwork;
use poz2_net::{
    GamePeer, GameServer, MatchmakerConfig, MatchmakerServer, NetClient, PrivateEloStore, ServerRoomCode, SessionConfig, TeamSize,
};

use super::*;
use crate::chat_ping::ChatState;
use crate::lobby::online::{M78Button, apply_online_button, handle_online_buttons, join_p2p, poll_online, request_session};
use crate::lobby::session_room::SessionRoom;
use crate::lobby::session_room::tests::{automatch, join, pump};
use crate::party_and_ladder::tests::SIZES;
use crate::player_cards::{MatchFoundAlert, PlayerCardRegistry};
use crate::ui_button::Interaction;
use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, with};

/// A map this player has.
pub(in crate::lobby) fn installed(path: &str, max_players: u32) -> MapCatalogEntry {
    MapCatalogEntry {
        scenario_path: path.into(),
        display_name: scenario_stem(path),
        max_players,
        is_winter: false,
        lobby_visible: true,
        vp_count: 3,
        fuel_count: 2,
        mun_count: 2,
        minimap_path: None,
    }
}

/// The Match Lobby behind the main menu, with everything that hosts and joins. No question goes
/// further than this machine.
fn app(w: f32, h: f32) -> App {
    let mut app = online_app(w, h);
    app.add_systems(Update, pump.after(poll_online).before(press_host_switch));
    set_up(&mut app);
    app
}

/// The same with the game's own [`crate::drive_session_peer`], for a player called `name`.
pub(in crate::lobby) fn live_app(name: &str) -> App {
    let mut app = online_app(1920.0, 1080.0);
    app.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(crate::m20_replay_tests::flat_world(41)))
        .init_resource::<Time>()
        .init_resource::<crate::SimPoseInterpolation>()
        .init_resource::<crate::CorpseTracker>()
        .init_resource::<SessionRoom>()
        .add_systems(
            Update,
            (session_room::publish_session_loadout, crate::drive_session_peer).chain().after(crate::open_lobby_server_session),
        );
    set_up(&mut app);
    let mut state = app.world_mut().resource_mut::<LobbyState>();
    for seat in &mut state.lobby.slots {
        if let SlotController::Human { name: own, .. } = &mut seat.controller {
            *own = name.into();
        }
    }
    state.player_name = name.into();
    app
}

fn online_app(w: f32, h: f32) -> App {
    let mut app = lobby_app(w, h);
    let mut online = OnlineState::default();
    online.p2p_network = P2pNetwork::Loopback;
    app.init_resource::<ChatState>()
        .init_resource::<SessionPeerBridge>()
        .init_resource::<PlayerCardRegistry>()
        .init_resource::<MatchFoundAlert>()
        .insert_resource(online)
        .insert_resource(MainMenu { shown: true })
        .add_message::<KeyboardInput>()
        .add_systems(
            Update,
            (
                handle_online_buttons,
                poll_online,
                press_host_switch,
                session_view::sync_session_view,
                drive_host_switch,
                show_host_switch,
                crate::open_lobby_server_session,
            )
                .chain()
                .after(handle_lobby_ui_and_network)
                .before(fit_lobby_button_labels),
        );
    app
}

fn set_up(app: &mut App) {
    let mut state = app.world_mut().resource_mut::<LobbyState>();
    state.player_name = "Anna".into();
    state.host_bind_addr = "127.0.0.1:0".into();
    state.catalog = vec![installed("maps/test.sgb", 4)];
    // Nobody listens there.
    state.ranked.server_addr = "127.0.0.1:1".into();
    // A 2v2 against the AI, the player in Team 2 with one of its armies, the sides swapped.
    let seat = state.lobby.slots[0].clone();
    state.lobby.slots = (0..4u8)
        .map(|i| LobbySlot { player_id: i, team: i % 2, faction_code: default_faction(i % 2).into(), ..seat.clone() })
        .collect();
    for (i, controller) in [
        SlotController::TacticalAi,
        SlotController::Human { name: "Anna".into(), connected: true },
        SlotController::Empty,
        SlotController::TacticalAi,
    ]
    .into_iter()
    .enumerate()
    {
        state.lobby.slots[i].controller = controller;
    }
    state.lobby.slots[1].faction_code = Faction::Okw.code().into();
    (state.lobby.map_sides_randomized, state.lobby.swap_map_sides) = (false, true);
    settle(app);
}

pub(in crate::lobby) fn settle(app: &mut App) {
    for _ in 0..6 {
        app.update();
    }
}

pub(in crate::lobby) fn state(app: &App) -> &LobbyState {
    app.world().resource::<LobbyState>()
}

pub(in crate::lobby) fn online(app: &App) -> &OnlineState {
    app.world().resource::<OnlineState>()
}

pub(in crate::lobby) fn mode(app: &App) -> Option<HostMode> {
    current(online(app), state(app))
}

#[track_caller]
pub(in crate::lobby) fn update_until(app: &mut App, mut done: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        let (state, online) = (state(app), online(app));
        assert!(start.elapsed() < Duration::from_secs(30), "timed out: {:?}, {}, {}", online.switch, state.status_text, state.ranked.status);
        app.update();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Not a whole frame: without a cursor over it, Bevy's focus pass lifts the press.
pub(in crate::lobby) fn press(app: &mut App, mode: HostMode) {
    let found = with::<HostModeButton>(app).into_iter().find(|e| app.world().get(*e) == Some(&HostModeButton(mode))).unwrap();
    assert!(rect_of(app.world(), found).is_some(), "{mode:?} is on screen");
    app.world_mut().entity_mut(found).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    app.world_mut().entity_mut(found).insert(Interaction::None);
}

pub(in crate::lobby) fn line(app: &mut App) -> String {
    app.update();
    let found = with::<HostSwitchLine>(app)[0];
    app.world().get::<Text>(found).unwrap().0.clone()
}

/// The modes drawn as the chosen one.
fn lit(app: &mut App) -> Vec<HostMode> {
    app.update();
    let mut query = app.world_mut().query::<(&HostModeButton, &crate::ui_chrome::ChromePaint)>();
    query.iter(app.world()).filter(|(_, paint)| paint.fill == GO).map(|(button, _)| button.0).collect()
}

/// What the player set up: the map, the sides, and who sits where with which army.
pub(in crate::lobby) fn setup(state: &LobbyState) -> impl PartialEq + std::fmt::Debug + use<> {
    let seats: Vec<_> = state.lobby.slots.iter().map(|s| (s.team, s.faction_code.clone(), format!("{:?}", s.controller))).collect();
    (state.lobby.map_path.clone(), state.selected_map_path.clone(), state.lobby.swap_map_sides, state.active_match_rules(), seats)
}

/// Click `button` of the menu or the match browser.
pub(in crate::lobby) fn click(app: &mut App, button: M78Button) {
    app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
        apply_online_button(&mut online, &mut world.resource_mut::<LobbyState>(), button);
    });
}

/// The room of `server` is the one the lobby shows.
pub(in crate::lobby) fn is_in(app: &App, server: &Listed) -> bool {
    state(app).session_view.as_ref().is_some_and(|view| view.session.session_id == server.room.lobby().session_id)
}

/// A server with one empty listed room, and the address its players write in the box.
pub(in crate::lobby) struct Listed {
    pub room: GameServer,
    pub matchmaker: MatchmakerServer,
    pub addr: String,
}

/// `host` is where the list is asked; the room is always on 127.0.0.1.
pub(in crate::lobby) fn listed(size: TeamSize, host: &str) -> Listed {
    let cfg = SessionConfig { team_size: size, tick_hz: 0, ..SessionConfig::default() };
    let room = GameServer::bind("127.0.0.1:0", cfg, PrivateEloStore::in_memory()).unwrap();
    let matchmaker = MatchmakerServer::bind(&format!("{host}:0"), MatchmakerConfig::default()).unwrap();
    matchmaker.set_custom_sessions(vec![room.watch()]);
    let addr = format!("{host}:{}", matchmaker.local_addr().port() - 1);
    Listed { room, matchmaker, addr }
}

/// Against the AI first, then open to friends, then alone again: one lobby all along.
#[test]
fn a_lobby_against_the_ai_opens_to_friends_and_closes_again() {
    let mut app = app(1920.0, 1080.0);
    let before = setup(state(&app));
    assert_eq!((mode(&app), lit(&mut app)), (Some(HostMode::VsAi), vec![HostMode::VsAi]));

    press(&mut app, HostMode::Private);
    assert!(matches!(state(&app).net, NetMode::Host(_)), "{}", state(&app).status_text);
    update_until(&mut app, |app| online(app).room_code.is_some());
    assert_eq!((mode(&app), lit(&mut app)), (Some(HostMode::Private), vec![HostMode::Private]));
    assert_eq!(setup(state(&app)), before, "everything came along");
    assert!(line(&mut app).contains("room code"));

    let NetMode::Host(host) = &state(&app).net else { unreachable!() };
    let guest = NetClient::connect(&host.local_addr().unwrap().to_string(), "Boris", None).unwrap();
    update_until(&mut app, |app| !others(state(app)).is_empty());
    // A match vs AI is for one; and nobody runs a server here that could take the two of them.
    for (to, said) in [(HostMode::VsAi, "Boris"), (HostMode::Public, "nothing changed")] {
        press(&mut app, to);
        update_until(&mut app, |app| online(app).switch.stage.is_none());
        settle(&mut app);
        assert_eq!(mode(&app), Some(HostMode::Private));
        assert!(others(state(&app)) == ["Boris"] && guest.is_connected(), "Boris is not dropped");
        assert!(online(&app).has_room() && line(&mut app).contains(said), "{}", line(&mut app));
    }

    drop(guest);
    update_until(&mut app, |app| others(state(app)).is_empty());
    press(&mut app, HostMode::VsAi);
    settle(&mut app);
    assert!(matches!(state(&app).net, NetMode::Offline) && online(&app).room_code.is_none() && !online(&app).has_room());
    assert_eq!((mode(&app), lit(&mut app)), (Some(HostMode::VsAi), vec![HostMode::VsAi]));
    assert_eq!(setup(state(&app)), before);
    assert!(!line(&mut app).contains("Boris"), "why it was refused is old news");
}

/// Public takes the empty room of a server and brings what the room can hold. What it cannot
/// waits, and is there again afterwards.
#[test]
fn a_public_room_gets_the_setup_and_the_rest_waits_for_the_way_back() {
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut app = app(1920.0, 1080.0);
    app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
    app.world_mut().resource_mut::<LobbyState>().ranked.spectator = true;
    let before = setup(state(&app));
    // From a private room nobody has come into yet: the way there does not matter.
    press(&mut app, HostMode::Private);
    update_until(&mut app, |app| online(app).room_code.is_some());
    press(&mut app, HostMode::Public);
    assert_eq!(mode(&app), Some(HostMode::Public), "said at once");
    assert!(online(&app).room_code.is_none(), "one room at a time");
    update_until(&mut app, |app| state(app).session_view.is_some() && online(app).switch.stage.is_none());
    assert_eq!((mode(&app), lit(&mut app)), (Some(HostMode::Public), vec![HostMode::Public]));
    update_until(&mut app, |app| {
        let view = state(app).session_view.as_ref().unwrap();
        view.hosting() && view.session.sides_swapped && view.session.seat(view.me.unwrap()).unwrap().team == 1
    });
    let own = local_slot_index(state(&app));
    assert_eq!(state(&app).lobby.slots[own].faction_code, Faction::Okw.code(), "the army of their choice");
    assert_eq!(line(&mut app), "Listed for everyone.");
    // The map, and the computers with their armies and levels, each in its own team.
    update_until(&mut app, |app| {
        let session = &state(app).session_view.as_ref().unwrap().session;
        session.seats.iter().filter(|seat| seat.ai_difficulty.is_some()).count() == 2
    });
    let session = &state(&app).session_view.as_ref().unwrap().session;
    assert_eq!(session.map.as_deref(), Some("test"));
    let armies = |team: u8| {
        let ai = session.seats.iter().filter(move |seat| seat.team == team && seat.ai_difficulty.is_some());
        ai.map(|seat| seat.faction_code.clone()).collect::<Vec<_>>()
    };
    assert_eq!((armies(0), armies(1)), (vec![default_faction(0).to_string()], vec![default_faction(1).to_string()]));
    assert_eq!(session.army_conflict(), None);

    let boris = join(&server.room, "Boris");
    update_until(&mut app, |app| !others(state(app)).is_empty());
    press(&mut app, HostMode::VsAi);
    settle(&mut app);
    assert!(mode(&app) == Some(HostMode::Public) && line(&mut app).contains("Boris"));
    drop(boris);
    update_until(&mut app, |app| others(state(app)).is_empty());

    press(&mut app, HostMode::VsAi);
    update_until(&mut app, |app| state(app).session_view.is_none() && online(app).switch.stage.is_none());
    assert_eq!(mode(&app), Some(HostMode::VsAi));
    assert!(!app.world().resource::<SessionPeerBridge>().is_attached());
    assert!(!app.world().resource::<MainMenu>().shown, "the player stays in the lobby");
    assert_eq!(setup(state(&app)), before, "the map and the AI are back");
}

/// While a server is looked for the lobby is still the host's to change, and the room gets what
/// it is when the room is there.
#[test]
fn what_the_host_changes_while_a_server_is_looked_for_counts() {
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut app = app(1920.0, 1080.0);
    app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
    press(&mut app, HostMode::Public);
    assert!(online(&app).wants_public_host() && state(&app).session_view.is_none());
    let (army, level) = {
        let mut state = app.world_mut().resource_mut::<LobbyState>();
        let at = state.lobby.slots.iter().position(|seat| seat_is_ai(&seat.controller)).unwrap();
        let before = state.seat_ai_level_shown(&state.lobby.slots[at]);
        apply_button(&mut state, LobbyButton::AiLevelDown(at as u8));
        let seat = &state.lobby.slots[at];
        let level = state.seat_ai_level_shown(seat);
        assert_ne!(level, before);
        (seat.faction_code.clone(), level)
    };
    update_until(&mut app, |app| state(app).session_view.is_some() && online(app).switch.stage.is_none());
    update_until(&mut app, |app| {
        let session = &state(app).session_view.as_ref().unwrap().session;
        session.seats.iter().any(|seat| seat.ai_difficulty == Some(level) && seat.faction_code == army)
    });
}

/// A server's room turns private and public again with everybody in it: off the list and back on
/// it, and in between a friend finds it by its code.
#[test]
fn public_and_private_change_hands_with_guests_inside() {
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut app = app(1920.0, 1080.0);
    app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
    // One computer less, so that two friends have a seat.
    app.world_mut().resource_mut::<LobbyState>().lobby.slots[3].controller = SlotController::Empty;
    press(&mut app, HostMode::Public);
    update_until(&mut app, |app| is_in(app, &server) && online(app).switch.stage.is_none());
    let mut boris = join(&server.room, "Boris");
    update_until(&mut app, |app| !others(state(app)).is_empty());
    let rows = || {
        let (_, rows, _) = poz2_net::query_matches(&server.matchmaker.local_addr().to_string(), Duration::from_secs(10)).unwrap();
        rows.len()
    };
    assert_eq!((rows(), online(&app).room_code.clone()), (1, None));

    press(&mut app, HostMode::Private);
    update_until(&mut app, |app| mode(app) == Some(HostMode::Private) && online(app).room_code.is_some());
    assert_eq!((rows(), lit(&mut app)), (0, vec![HostMode::Private]));
    assert_eq!(line(&mut app), "Not listed. Friends join with the room code.");
    let code = online(&app).room_code.clone().unwrap();
    assert!(code.starts_with(poz2_net::SERVER_ROOM_CODE_PREFIX), "{code}");
    // Once more is no other room.
    press(&mut app, HostMode::Private);
    settle(&mut app);
    assert!(is_in(&app, &server) && matches!(state(&app).net, NetMode::Offline));

    let mut friend = self::app(1920.0, 1080.0);
    friend.world_mut().resource_mut::<LobbyState>().player_name = "Clara".into();
    friend.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
        let mut state = world.resource_mut::<LobbyState>();
        state.join_addr = code.to_lowercase();
        join_p2p(&mut online, &mut state, || None);
    });
    update_until(&mut friend, |app| is_in(app, &server));
    settle(&mut friend);
    assert_eq!((mode(&friend), online(&friend).room_code.clone()), (Some(HostMode::Private), None));
    assert!(line(&mut friend).contains("host decides"));
    update_until(&mut app, |app| others(state(app)).len() == 2);

    press(&mut app, HostMode::Public);
    update_until(&mut app, |app| mode(app) == Some(HostMode::Public) && online(app).room_code.is_none());
    assert_eq!(rows(), 1);
    boris.poll();
    assert!(boris.is_connected() && server.room.lobby().occupied().filter(|seat| seat.ai_difficulty.is_none()).count() == 3);

    // Out of a private room its code goes too.
    press(&mut app, HostMode::Private);
    update_until(&mut app, |app| online(app).room_code.is_some());
    session_view::leave(&mut app.world_mut().resource_mut::<LobbyState>());
    update_until(&mut app, |app| state(app).session_view.is_none());
    settle(&mut app);
    assert_eq!((mode(&app), online(&app).room_code.clone()), (Some(HostMode::VsAi), None));
}

/// A server that does not say it runs this build gets none of the new messages, which it would
/// hang up on: its room stays Public, and what it cannot take waits.
#[test]
fn an_older_servers_room_is_public_only() {
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    let mut online = OnlineState::default();
    let setup = Setup { size: TeamSize::TwoVTwo, ai: vec![AiSeat { team: 1, level: 10, army: "german".into() }; 2], ..setup_of(&state) };
    let mut session = GameServer::bind(
        "127.0.0.1:0",
        SessionConfig { team_size: TeamSize::TwoVTwo, tick_hz: 0, ..SessionConfig::default() },
        PrivateEloStore::in_memory(),
    )
    .unwrap()
    .lobby();
    for (seat, name) in session.seats.iter_mut().zip(["Anna", "Boris"]) {
        (seat.name, seat.status) = (name.into(), poz2_net::SeatStatus::Connected);
    }
    session.lobby_host = Some(1);
    for (build, locked_in) in [(String::new(), true), ("0.96.1+0000001".into(), true), (poz2_version::wire_version(), false)] {
        session.server_build = build;
        session_view::project(&mut state, &session, Some(1));
        assert_eq!(locked(&online, &state, HostMode::Private).is_some(), locked_in, "{}", session.server_build);
        assert!(locked(&online, &state, HostMode::VsAi).unwrap().contains("Boris"));
        assert_eq!(public_line(&online, &state, &setup).contains("your map and 2 AI players wait"), locked_in);
    }
    switch_to(&mut online, &mut state, HostMode::Private);
    assert!(online.switch.stage.is_none() && !state.session_view.as_ref().unwrap().leaving, "nobody is dropped");
}

/// A room that does not open says so, and nothing of the setup is lost.
#[test]
fn a_room_that_does_not_open_leaves_the_lobby_as_it_was() {
    // The port is taken.
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut app = app(1920.0, 1080.0);
    let before = setup(state(&app));
    app.world_mut().resource_mut::<LobbyState>().host_bind_addr = taken.local_addr().unwrap().to_string();
    press(&mut app, HostMode::Private);
    settle(&mut app);
    assert_eq!((mode(&app), lit(&mut app)), (Some(HostMode::VsAi), vec![HostMode::VsAi]));
    assert_eq!(setup(state(&app)), before);
    assert!(line(&mut app).starts_with("Private did not open"), "{}", line(&mut app));
    let words = with::<HostSwitchLine>(&mut app)[0];
    assert_eq!(app.world().get::<TextColor>(words).unwrap().0, BAD);

    // Listed, but the room itself cannot be reached there.
    let server = listed(TeamSize::TwoVTwo, "127.0.0.2");
    app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
    press(&mut app, HostMode::Public);
    update_until(&mut app, |app| online(app).switch.stage.is_none());
    assert_eq!((mode(&app), lit(&mut app)), (Some(HostMode::VsAi), vec![HostMode::VsAi]));
    assert_eq!(setup(state(&app)), before);
    assert!(line(&mut app).starts_with("Public did not open"), "{}", line(&mut app));

    // It works the next time, and the bad news is gone.
    app.world_mut().resource_mut::<LobbyState>().host_bind_addr = "127.0.0.1:0".into();
    press(&mut app, HostMode::Private);
    update_until(&mut app, |app| online(app).room_code.is_some());
    assert!(!line(&mut app).contains("did not open"));
}

/// The search for a server can be called off, and starting the match against the AI does it.
#[test]
fn the_way_into_a_public_room_can_be_left() {
    let mut app = app(1920.0, 1080.0);
    for start in [false, true] {
        let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
        app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
        press(&mut app, HostMode::Public);
        assert!(online(&app).wants_public_host());
        if start {
            launch_local_or_host(&mut app.world_mut().resource_mut::<LobbyState>());
            assert!(state(&app).pending_launch.is_some(), "{}", state(&app).status_text);
        } else {
            press(&mut app, HostMode::VsAi);
        }
        for _ in 0..40 {
            app.update();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(state(&app).session_view.is_none() && !app.world().resource::<SessionPeerBridge>().is_attached(), "start: {start}");
        assert_eq!(mode(&app), Some(HostMode::VsAi));
    }
}

/// The queue's call comes first: the switch lets go of its own plans and leaves the found match's
/// request alone.
#[test]
fn a_found_match_ends_the_way_into_a_public_room() {
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut app = app(1920.0, 1080.0);
    app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
    press(&mut app, HostMode::Public);
    let found = automatch(TeamSize::OneVOne, &["Anna", "Boris"]);
    let port = found.local_addr().port();
    app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
        online.matchmaker = format!("127.0.0.1:{}", port + 1);
        let call = poz2_net::DirectoryMsg::MatchFound {
            mode: TeamSize::OneVOne,
            map: "2p_somewhere".into(),
            port,
            team: 0,
            roster: [vec![("Anna".into(), "soviet".into())], vec![("Boris".into(), "german".into())]],
            room_id: poz2_net::room_id_of(found.session_id()),
            team_elo: [1200.0; 2],
            rated: true,
        };
        crate::lobby::online::apply_mm_message(&mut online, &mut world.resource_mut::<LobbyState>(), call);
    });
    app.update();
    assert!(online(&app).switch.stage.is_none() && !online(&app).wants_public_host());
    update_until(&mut app, |app| state(app).session_view.is_some());
    settle(&mut app);
    assert!(state(&app).session_view.as_ref().unwrap().session.is_automatch && state(&app).pending_server_session.is_none());
}

/// A click on *Host Match* shows the lobby in the same frame, whatever the options say, and
/// Private is what they say to begin with.
#[test]
fn host_match_shows_the_lobby_at_once() {
    let mut app = app(1920.0, 1080.0);
    assert_eq!(online(&app).host_mode, HostMode::Private);
    for chosen in [HostMode::VsAi, HostMode::Private] {
        app.world_mut().resource_mut::<MainMenu>().shown = true;
        app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
            let mut state = world.resource_mut::<LobbyState>();
            online.browser_open = true;
            apply_online_button(&mut online, &mut state, M78Button::HostAs(chosen));
            apply_online_button(&mut online, &mut state, M78Button::HostMatch);
        });
        app.update();
        assert!(!app.world().resource::<MainMenu>().shown && !online(&app).browser_open, "{chosen:?}");
        assert_eq!((mode(&app), lit(&mut app)), (Some(chosen), vec![chosen]));
    }
}

/// *Host Match* while a friend's room is still being dialled: the newest wish wins, and the
/// friend's room is not joined any more.
#[test]
fn hosting_calls_off_the_room_that_is_being_dialled() {
    let mut friend = app(1920.0, 1080.0);
    press(&mut friend, HostMode::Private);
    update_until(&mut friend, |app| online(app).room_code.is_some());
    let code = online(&friend).room_code.clone().unwrap();
    for chosen in [HostMode::Private, HostMode::Public] {
        let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
        let mut app = app(1920.0, 1080.0);
        app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
        app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
            let mut state = world.resource_mut::<LobbyState>();
            state.join_addr.clone_from(&code);
            join_p2p(&mut online, &mut state, || None);
            assert!(online.p2p_busy(), "{}", online.p2p_status);
        });
        click(&mut app, M78Button::HostAs(chosen));
        click(&mut app, M78Button::HostMatch);
        update_until(&mut app, |app| online(app).switch.stage.is_none() && !online(app).p2p_busy());
        assert_eq!(mode(&app), Some(chosen), "{}", line(&mut app));
        match chosen {
            HostMode::Private => assert!(matches!(state(&app).net, NetMode::Host(_)) && online(&app).room_code.is_some()),
            _ => assert!(matches!(state(&app).net, NetMode::Offline) && is_in(&app, &server)),
        }
        settle(&mut friend);
        assert!(others(state(&friend)).is_empty(), "{chosen:?}: nobody came to the friend");
    }

    // The room did not open, and the player is in the friend's lobby by then: they stay in it.
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let NetMode::Host(host) = &state(&friend).net else { unreachable!() };
    let friends = host.local_addr().unwrap().to_string();
    let mut app = app(1920.0, 1080.0);
    app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
        let mut state = world.resource_mut::<LobbyState>();
        state.host_bind_addr = taken.local_addr().unwrap().to_string();
        switch_to(&mut online, &mut state, HostMode::Private);
        state.join_addr = friends;
        join_match(&mut state, None);
    });
    settle(&mut app);
    assert!(matches!(state(&app).net, NetMode::Client { .. }) && online(&app).switch.stage.is_none(), "{}", line(&mut app));
}

/// Out of a listed room into vs AI, nobody can come in: the lobby hosted for friends before it
/// is closed as well.
#[test]
fn leaving_a_room_for_the_ai_closes_the_private_lobby_behind_it() {
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut app = app(1920.0, 1080.0);
    let before = setup(state(&app));
    for private_first in [true, false] {
        app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
        press(&mut app, HostMode::Private);
        update_until(&mut app, |app| online(app).room_code.is_some());
        let own = online(&app).room_code.clone();
        app.world_mut().resource_mut::<MainMenu>().shown = true;
        click(&mut app, M78Button::OpenBrowser);
        update_until(&mut app, |app| !online(app).is_browsing() && !online(app).rows.is_empty());
        click(&mut app, M78Button::BrowserJoin(0));
        update_until(&mut app, |app| is_in(app, &server) && state(app).session_view.as_ref().unwrap().hosting());

        if private_first {
            // The room the player is in turns private; its code is shown while it is.
            press(&mut app, HostMode::Private);
            update_until(&mut app, |app| mode(app) == Some(HostMode::Private) && online(app).room_code != own);
            assert!(is_in(&app, &server) && online(&app).shares_server_room());
            press(&mut app, HostMode::Public);
            update_until(&mut app, |app| mode(app) == Some(HostMode::Public) && online(app).room_code == own);
        }
        press(&mut app, HostMode::VsAi);
        update_until(&mut app, |app| state(app).session_view.is_none() && online(app).switch.stage.is_none());
        assert_eq!((mode(&app), lit(&mut app)), (Some(HostMode::VsAi), vec![HostMode::VsAi]));
        assert!(matches!(state(&app).net, NetMode::Offline) && online(&app).room_code.is_none() && !online(&app).has_room());
        assert_eq!(setup(state(&app)), before);
        update_until(&mut app, |_| server.room.lobby().occupied().next().is_none());
    }
}

/// What was said about a room goes with it, whether the player leaves it for the menu or goes
/// straight into the next one.
#[test]
fn a_note_does_not_outlive_its_room() {
    for through_the_menu in [true, false] {
        let (own, theirs) = (listed(TeamSize::TwoVTwo, "127.0.0.1"), listed(TeamSize::TwoVTwo, "127.0.0.1"));
        let _boris = join(&theirs.room, "Boris");
        let mut app = app(1920.0, 1080.0);
        app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&own.addr);
        press(&mut app, HostMode::Public);
        update_until(&mut app, |app| is_in(app, &own) && online(app).switch.stage.is_none());
        assert_eq!(line(&mut app), "Listed for everyone.");
        app.world_mut().resource_mut::<OnlineState>().switch.say(HostMode::Public, "Said about this room.".into(), false);
        assert_eq!(line(&mut app), "Said about this room.");
        if through_the_menu {
            session_view::leave(&mut app.world_mut().resource_mut::<LobbyState>());
            update_until(&mut app, |app| state(app).session_view.is_none());
        }
        let addr = theirs.room.local_addr().to_string();
        request_session(&mut app.world_mut().resource_mut::<LobbyState>(), addr, None, false, None);
        update_until(&mut app, |app| is_in(app, &theirs));
        settle(&mut app);
        assert!(line(&mut app).contains("host decides"), "through the menu: {through_the_menu}: {}", line(&mut app));
    }

    // A room code that did not come is old news once the next one is there.
    let mut app = app(1920.0, 1080.0);
    press(&mut app, HostMode::Private);
    update_until(&mut app, |app| online(app).room_code.is_some());
    app.world_mut().resource_mut::<OnlineState>().stop_hosting();
    press(&mut app, HostMode::Private);
    assert!(online(&app).p2p_busy());
    app.world_mut().resource_mut::<OnlineState>().stop_hosting();
    app.update();
    assert!(line(&mut app).starts_with("No room code"), "{}", line(&mut app));
    press(&mut app, HostMode::Private);
    update_until(&mut app, |app| online(app).room_code.is_some());
    settle(&mut app);
    assert_eq!(line(&mut app), "Friends join with the room code.");
}

/// A listed match joined while the search for a public room still runs ends that search: the
/// player is not pulled out of their friend's room when the list comes in.
#[test]
fn joining_a_match_ends_the_search_for_a_public_room() {
    for from_the_list in [true, false] {
        let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
        let _boris = join(&server.room, "Boris");
        let mut app = app(1920.0, 1080.0);
        app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
        click(&mut app, M78Button::BrowserRefresh);
        update_until(&mut app, |app| !online(app).is_browsing() && !online(app).rows.is_empty());

        // It takes the question and never answers, so the list is late.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("127.0.0.1:{}", silent.local_addr().unwrap().port() - 1);
        app.world_mut().resource_mut::<LobbyState>().ranked.server_addr = addr;
        press(&mut app, HostMode::Public);
        assert!(online(&app).wants_public_host() && online(&app).is_browsing());
        if from_the_list {
            click(&mut app, M78Button::BrowserJoin(0));
            assert!(!online(&app).wants_public_host() && online(&app).switch.stage.is_none(), "at once");
        } else {
            let addr = server.room.local_addr().to_string();
            request_session(&mut app.world_mut().resource_mut::<LobbyState>(), addr, None, false, None);
        }
        update_until(&mut app, |app| is_in(app, &server));
        settle(&mut app);
        assert!(online(&app).is_browsing(), "the list is still on its way");
        assert!(!online(&app).wants_public_host() && online(&app).switch.stage.is_none());
        update_until(&mut app, |app| !online(app).is_browsing());
        settle(&mut app);
        assert!(is_in(&app, &server) && state(&app).pending_server_session.is_none(), "still with Boris");
        assert!(line(&mut app).contains("host decides"), "{}", line(&mut app));
    }
}

/// Whoever is in somebody else's lobby reads what it is and changes nothing; the matchmaker's
/// room is nobody's to change.
#[test]
fn only_the_host_switches() {
    let host = poz2_net::NetHost::bind("127.0.0.1:0", {
        let mut lobby = default_lobby("maps/test.sgb", "Boris", 2);
        lobby.slots[1].controller = SlotController::Empty;
        lobby
    })
    .unwrap();
    let mut app = app(1920.0, 1080.0);
    {
        let mut state = app.world_mut().resource_mut::<LobbyState>();
        state.join_addr = host.local_addr().unwrap().to_string();
        join_match(&mut state, None);
    }
    update_until(&mut app, |app| matches!(&state(app).net, NetMode::Client { client, .. } if client.has_joined()));
    settle(&mut app);
    assert_eq!((mode(&app), lit(&mut app)), (Some(HostMode::Private), vec![HostMode::Private]));
    for to in HostMode::ALL {
        press(&mut app, to);
        settle(&mut app);
        assert!(matches!(state(&app).net, NetMode::Client { .. }) && online(&app).switch.stage.is_none());
        assert!(line(&mut app).contains("host decides"), "{}", line(&mut app));
    }

    let mut app = self::app(1920.0, 1080.0);
    let server = GameServer::bind("127.0.0.1:0", SessionConfig { tick_hz: 0, ..SessionConfig::default() }, PrivateEloStore::in_memory()).unwrap();
    let _boris: GamePeer = join(&server, "Boris");
    app.world_mut().resource_mut::<SessionPeerBridge>().attach(join(&server, "Anna"));
    update_until(&mut app, |app| state(app).session_view.as_ref().is_some_and(|view| view.session.lobby_host.is_some()));
    press(&mut app, HostMode::VsAi);
    settle(&mut app);
    assert_eq!((mode(&app), lit(&mut app)), (Some(HostMode::Public), vec![HostMode::Public]));
    assert!(line(&mut app).contains("host decides"));

    let mut app = self::app(1920.0, 1080.0);
    let server = automatch(TeamSize::OneVOne, &["Anna", "Boris"]);
    app.world_mut().resource_mut::<SessionPeerBridge>().attach(join(&server, "Anna"));
    update_until(&mut app, |app| state(app).session_view.is_some());
    settle(&mut app);
    assert_eq!(mode(&app), None);
    assert!(with::<HostModeButton>(&mut app).into_iter().all(|e| rect_of(app.world(), e).is_none()));
}

/// The title, the line and the three buttons beside each other in the title bar, with the
/// longest that can be said.
#[test]
fn the_switch_fits_the_title_bar_of_every_window() {
    for (w, h) in SIZES {
        let mut app = app(w, h);
        // Its place in a server's room and in a friend's.
        let chip = with::<crate::net_status::PingChip>(&mut app)[0];
        app.world_mut().get_mut::<Node>(chip).unwrap().display = Display::Flex;
        let mut own_machine = OnlineState::default();
        own_machine.list_self_host = true;
        // An older server says the most: what it cannot take, and that its room is another size.
        let mut older = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        let computer = AiSeat { team: 1, level: 10, army: "german".into() };
        let setup = Setup { size: TeamSize::FourVFour, ai: vec![computer; 7], ..setup_of(&older) };
        let room = crate::lobby::rules_card::tests::room(poz2_sim::MatchRules::default());
        session_view::project(&mut older, &room, Some(1));
        let words = [
            String::new(),
            format!("Private did not open, so this is vs AI again. {}", clip_chars(&"The address is in use already. ".repeat(9), REASON_CHARS)),
            public_line(&own_machine, &older, &setup),
        ];
        for line in words {
            let at = format!("{w}x{h}: {line:?}");
            app.world_mut().resource_mut::<OnlineState>().switch.say(HostMode::VsAi, line, true);
            settle(&mut app);
            let words = with::<HostSwitchLine>(&mut app)[0];
            let cell = app.world().get::<ChildOf>(words).unwrap().parent();
            let banner = rect_of(app.world(), app.world().get::<ChildOf>(cell).unwrap().parent()).unwrap();
            let title = with::<Text>(&mut app)
                .into_iter()
                .find(|e| app.world().get::<Text>(*e).unwrap().0 == TITLE && rect_of(app.world(), *e).is_some());
            let mut boxes = vec![rect_of(app.world(), title.expect("the title")).unwrap(), rect_of(app.world(), chip).unwrap()];
            boxes.extend(rect_of(app.world(), words));
            for button in with::<HostModeButton>(&mut app) {
                boxes.push(rect_of(app.world(), button).expect("a button"));
            }

            for (i, part) in boxes.iter().enumerate() {
                assert!(banner.contains(part.min) && banner.contains(part.max), "{at}: {part:?} leaves {banner:?}");
                assert!(boxes[i + 1..].iter().all(|other| !overlap(*part, *other)), "{at}: {part:?}");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{at}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{at}");
        }
    }
}

/// What the host set up in the server's room comes back with them: the map, the size, the
/// computers with army and level, and the team they changed to.
#[test]
fn the_way_back_from_a_public_room_brings_what_was_set_up_there() {
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut app = app(1920.0, 1080.0);
    {
        let mut state = app.world_mut().resource_mut::<LobbyState>();
        state.ranked.server_addr.clone_from(&server.addr);
        state.catalog.push(installed("mp/6p_ridge.sgb", 6));
        // Only one computer comes along, and it has a general.
        state.lobby.slots[3].controller = SlotController::Empty;
        let (id, army) = (state.lobby.slots[0].player_id, Faction::Soviet);
        let general = archetypes_for_faction(&state, army).first().map(|general| general.id.clone());
        state.seat_archetypes.insert(id, general.unwrap_or_else(|| RANDOM_GENERAL_ID.into()));
    }
    press(&mut app, HostMode::Public);
    update_until(&mut app, |app| state(app).session_view.is_some() && online(app).switch.stage.is_none());
    let session = |app: &App| state(app).session_view.as_ref().unwrap().session.clone();
    let ai = |app: &App| session(app).seats.iter().filter(|seat| seat.ai_difficulty.is_some()).count();
    update_until(&mut app, |app| ai(app) == 1 && session(app).sides_swapped);

    apply_button(&mut app.world_mut().resource_mut::<LobbyState>(), LobbyButton::RoomSize);
    update_until(&mut app, |app| session(app).team_size == TeamSize::ThreeVThree);
    session_view::set_map(&mut app.world_mut().resource_mut::<LobbyState>(), "mp/6p_ridge.sgb");
    update_until(&mut app, |app| state(app).selected_map_path == "mp/6p_ridge.sgb");
    for (team, level, army) in [(1u8, 17u8, Faction::Wehrmacht), (0, 3, Faction::British)] {
        let before = ai(&app);
        let mut state = app.world_mut().resource_mut::<LobbyState>();
        let idx = (0..state.lobby.slots.len()).find(|i| state.lobby.slots[*i].team == team && session_view::is_free(&state, *i));
        assert!(session_view::seat_ai(&mut state, idx.unwrap(), level, Some(army.code().into())));
        update_until(&mut app, |app| ai(app) == before + 1);
    }
    let own = local_slot_index(state(&app));
    session_view::switch_team(&mut app.world_mut().resource_mut::<LobbyState>(), own);
    update_until(&mut app, |app| state(app).lobby.slots[local_slot_index(state(app))].team == 0);
    session_view::set_map_sides(&mut app.world_mut().resource_mut::<LobbyState>(), team_sides::map_sides(false));
    update_until(&mut app, |app| !session(app).sides_swapped);
    let seats = |state: &LobbyState| {
        let ai = state.lobby.slots.iter().filter(|seat| seat.controller == SlotController::TacticalAi);
        let mut ai: Vec<_> = ai.map(|seat| (seat.team, seat.faction_code.clone(), state.seat_ai_level_shown(seat))).collect();
        ai.sort();
        ai
    };
    let there = seats(state(&app));
    assert_eq!(there.len(), 3);

    press(&mut app, HostMode::VsAi);
    update_until(&mut app, |app| state(app).session_view.is_none() && online(app).switch.stage.is_none());
    settle(&mut app);
    let state = state(&app);
    assert_eq!((state.selected_map_path.as_str(), state.lobby.map_path.as_str()), ("mp/6p_ridge.sgb", "mp/6p_ridge.sgb"));
    assert_eq!((state.lobby.slots.len(), seats(state)), (6, there), "size, armies and levels");
    let own = &state.lobby.slots[local_slot_index(state)];
    assert!(own.team == 0 && matches!(&own.controller, SlotController::Human { name, .. } if name == "Anna"), "{own:?}");
    assert!(!state.lobby.swap_map_sides && !state.lobby.map_sides_randomized);
    let mut ids: Vec<u8> = state.lobby.slots.iter().map(|seat| seat.player_id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 6, "every seat has a number of its own");
    // The general the seat had before is still there: a server's room knows none.
    let soviet = state.lobby.slots.iter().find(|s| s.controller == SlotController::TacticalAi && s.faction_code == Faction::Soviet.code());
    assert!(state.seat_archetypes.contains_key(&soviet.expect("the first computer").player_id));
}

/// A server's room knows no generals. Whoever brings some is told that they stay behind.
#[test]
fn going_public_says_that_the_generals_stay_behind() {
    for generals in [false, true] {
        let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
        let mut app = app(1920.0, 1080.0);
        let mut state = app.world_mut().resource_mut::<LobbyState>();
        state.ranked.server_addr.clone_from(&server.addr);
        let id = state.lobby.slots[0].player_id;
        if generals {
            state.seat_archetypes.insert(id, RANDOM_GENERAL_ID.into());
        }
        press(&mut app, HostMode::Public);
        update_until(&mut app, |app| self::state(app).session_view.is_some() && online(app).switch.stage.is_none());
        let line = line(&mut app);
        assert!(line.starts_with("Listed for everyone.") && line.contains("general") == generals, "{line}");
    }
}

/// A room that is full or gone turns the player away after the line stood already. The menu says
/// so where they joined, in red for a code, and not "Joining..." for ever.
#[test]
fn a_server_that_turns_the_player_away_is_heard_in_the_menu() {
    for by_code in [true, false] {
        let server = listed(TeamSize::OneVOne, "127.0.0.1");
        let mut app = live_app("Anna");
        app.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
        click(&mut app, M78Button::BrowserRefresh);
        update_until(&mut app, |app| !online(app).is_browsing() && !online(app).rows.is_empty());
        // Two others are faster.
        let _others = ["Boris", "Clara"].map(|name| join(&server.room, name));
        if by_code {
            let room = ServerRoomCode { addr: server.room.local_addr().to_string(), session_id: server.room.lobby().session_id };
            join_by_code(&mut app, &room.encode().unwrap());
        } else {
            click(&mut app, M78Button::BrowserJoin(0));
        }
        update_until(&mut app, |app| app.world().resource::<SessionPeerBridge>().is_attached());
        update_until(&mut app, |app| !app.world().resource::<SessionPeerBridge>().is_attached());
        settle(&mut app);
        assert!(app.world().resource::<MainMenu>().shown);
        let said = [online(&app).host_status.clone(), online(&app).p2p_status.clone()].join("|");
        assert!(said.contains("full") && !said.contains("Joining"), "{by_code}: {said}");
        assert_eq!(online(&app).is_refused(), by_code, "{said}");
    }
}

/// The room a player sits in goes away: the menu they are back in says so.
#[test]
fn a_room_that_closes_under_the_player_says_why_in_the_menu() {
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut app = live_app("Anna");
    let addr = server.room.local_addr().to_string();
    request_session(&mut app.world_mut().resource_mut::<LobbyState>(), addr, None, false, None);
    update_until(&mut app, |app| is_in(app, &server));
    assert!(!app.world().resource::<MainMenu>().shown);
    drop(server);
    update_until(&mut app, |app| state(app).session_view.is_none());
    settle(&mut app);
    assert!(app.world().resource::<MainMenu>().shown);
    assert!(online(&app).host_status.starts_with("Out of the room: "), "{}", online(&app).host_status);
    // Whoever goes by themselves needs no telling.
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let addr = server.room.local_addr().to_string();
    request_session(&mut app.world_mut().resource_mut::<LobbyState>(), addr, None, false, None);
    update_until(&mut app, |app| is_in(app, &server));
    session_view::leave(&mut app.world_mut().resource_mut::<LobbyState>());
    update_until(&mut app, |app| state(app).session_view.is_none());
    settle(&mut app);
    assert_eq!(online(&app).host_status, "");
}

fn join_by_code(app: &mut App, code: &str) {
    app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
        let mut state = world.resource_mut::<LobbyState>();
        state.join_addr = code.into();
        join_p2p(&mut online, &mut state, || None);
        assert!(online.p2p_busy(), "{}", online.p2p_status);
    });
}

/// A room code is looked up while the player does something else. What it leads to comes too late
/// once they are in a room or in a match, and pulls them out of neither.
#[test]
fn a_room_code_that_resolves_late_leaves_the_player_where_they_are() {
    let friends = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let room = ServerRoomCode { addr: friends.room.local_addr().to_string(), session_id: friends.room.lobby().session_id };
    for playing in [false, true] {
        let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
        let mut app = app(1920.0, 1080.0);
        if !playing {
            let addr = server.room.local_addr().to_string();
            request_session(&mut app.world_mut().resource_mut::<LobbyState>(), addr, None, false, None);
            update_until(&mut app, |app| is_in(app, &server));
        }
        join_by_code(&mut app, &room.encode().unwrap());
        if playing {
            launch_local_or_host(&mut app.world_mut().resource_mut::<LobbyState>());
            assert!(state(&app).pending_launch.is_some() && !state(&app).open, "{}", state(&app).status_text);
        }
        update_until(&mut app, |app| !online(app).p2p_busy());
        assert!(state(&app).pending_server_session.is_none(), "{playing}");
        settle(&mut app);
        assert!(friends.room.lobby().occupied().next().is_none(), "{playing}: nobody came");
        assert!(playing || is_in(&app, &server));
        assert!(!online(&app).p2p_status.contains("Reaching"), "{}", online(&app).p2p_status);
    }
}

/// Where everything stands that a lobby has in every mode, by name.
fn places(app: &mut App) -> Vec<(String, Rect)> {
    use crate::lobby::match_pane::{LobbyUtilityBar, ModeSlot};
    use crate::lobby::rules_card::RulesCard;
    use crate::main_menu::MenuButton;
    let mut found: Vec<(String, Entity)> = Vec::new();
    for e in with::<HostModeButton>(app) {
        found.push((format!("{:?}", app.world().get::<HostModeButton>(e).unwrap()), e));
    }
    for e in with::<LobbyButton>(app) {
        let kind = *app.world().get::<LobbyButton>(e).unwrap();
        let name = match kind {
            // The two ways out share a place, and only a room has a size of its own.
            LobbyButton::LeaveRoom => "the way out".to_string(),
            LobbyButton::RoomSize | LobbyButton::RoomSizeDown | LobbyButton::Resume | LobbyButton::StartDraft => continue,
            // A server knows nothing of the generals.
            LobbyButton::Archetype(_) => continue,
            _ => format!("{kind:?}"),
        };
        found.push((name, e));
    }
    for e in with::<MenuButton>(app).into_iter().filter(|e| app.world().get(*e) == Some(&MenuButton::Home)).collect::<Vec<_>>() {
        found.push(("the way out".into(), e));
    }
    for e in with::<LobbyTextRole>(app) {
        let role = *app.world().get::<LobbyTextRole>(e).unwrap();
        if matches!(role, LobbyTextRole::PlayerName(_) | LobbyTextRole::MapTitle | LobbyTextRole::Status) {
            found.push((format!("{role:?}"), e));
        }
    }
    for e in with::<LobbySlotRow>(app) {
        found.push((format!("the card of seat {}", app.world().get::<LobbySlotRow>(e).unwrap().0), e));
    }
    for e in with::<SeatCrest>(app) {
        found.push((format!("the crest of seat {}", app.world().get::<SeatCrest>(e).unwrap().0), e));
    }
    fn all<T: Component>(app: &mut App, name: &str) -> Vec<(String, Entity)> {
        with::<T>(app).into_iter().enumerate().map(|(i, e)| (format!("{name} {i}"), e)).collect()
    }
    found.extend(all::<LobbyRosterArea>(app, "the rosters"));
    found.extend(all::<LobbyRosterColumn>(app, "a roster"));
    found.extend(all::<LobbyUtilityBar>(app, "the bar"));
    found.extend(all::<LobbySidebar>(app, "the pane"));
    found.extend(all::<LobbyMapFrame>(app, "a map"));
    found.extend(all::<RulesCard>(app, "the rules"));
    found.extend(all::<ModeSlot>(app, "the place over Start"));
    found.extend(all::<LobbySidebarFooter>(app, "the footer"));
    let mut places: Vec<(String, Rect)> = found.into_iter().filter_map(|(name, e)| Some((name, rect_of(app.world(), e)?))).collect();
    // How far a text reaches is its own affair, not where it begins.
    for (name, rect) in &mut places {
        if name == "Status" {
            rect.max = rect.min;
        }
        // Nor how many rules the card has to list; what is under it scrolls.
        if name.starts_with("the rules") {
            rect.max.y = rect.min.y;
        }
    }
    places.sort_by(|a, b| a.0.cmp(&b.0));
    places
}

/// Nothing that is there in all three modes moves or changes its size with them: not while a room
/// opens, not when its code comes, nor with a long line of news.
fn the_lobby_stands_still((w, h): (f32, f32)) {
    use crate::ui_theme::{UiThemeId, UiThemePlugin};
    const NEWS: &str = "The connection to the server was lost for a moment and is back. Whoever dropped out finds the room \
                        again under the same code, with their seat, their army and the loadout they had picked for it.";
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut app = app(w, h);
    app.add_plugins(UiThemePlugin);
    app.add_systems(
        Update,
        (
            (sync_rules_card, sync_lobby_sidebar_width).chain(),
            sync_start_warning,
            place_add_cpu,
            session_view::sync_session_panels,
            crate::net_status::sync_ping_chip,
            // As the menu shows its own way out.
            |state: Res<LobbyState>, mut ways: Query<(&crate::main_menu::MenuButton, &mut Node)>| {
                for (_, mut node) in ways.iter_mut().filter(|(way, _)| **way == crate::main_menu::MenuButton::Home) {
                    set_display(&mut node, state.session_view.is_none());
                }
            },
        )
            .after(show_host_switch)
            .before(fit_lobby_button_labels),
    );
    app.init_resource::<crate::net_status::NetStatus>().init_resource::<GameOptions>();
    {
        let mut state = app.world_mut().resource_mut::<LobbyState>();
        state.ranked.server_addr.clone_from(&server.addr);
        // One seat of each team a computer's: the room has the same seats.
        state.lobby.map_sides_randomized = false;
        state.lobby.swap_map_sides = false;
        state.match_behind = true;
    }
    let id_of = |app: &App| app.world().resource::<GameOptions>().ui_theme;
    let mut seen: Vec<(UiThemeId, Vec<(String, Rect)>)> = Vec::new();
    let check = |app: &mut App, what: &str, seen: &mut Vec<(UiThemeId, Vec<(String, Rect)>)>| {
        for id in UiThemeId::ALL {
            app.world_mut().resource_mut::<GameOptions>().ui_theme = id;
            for news in ["", NEWS] {
                app.world_mut().resource_mut::<LobbyState>().status_text = news.into();
                settle(app);
                let now = places(app);
                assert_eq!(id_of(app), id);
                assert!(now.len() > 30, "{what}: {}", now.len());
                let Some((_, before)) = seen.iter().find(|(of, _)| *of == id) else {
                    seen.push((id, now));
                    continue;
                };
                for (name, place) in before {
                    let there = now.iter().filter(|(other, _)| other == name).map(|(_, rect)| *rect).collect::<Vec<_>>();
                    assert!(there.contains(place), "{w}x{h}, {id:?}, {what}: {name} was at {place:?}, now {there:?}");
                }
                assert_eq!(cut_texts(app), Vec::<String>::new(), "{w}x{h}, {id:?}, {what}");
                assert_eq!(flat_boxes(app), Vec::<String>::new(), "{w}x{h}, {id:?}, {what}");
            }
        }
    };
    let link = |app: &mut App, link| app.world_mut().resource_mut::<crate::net_status::NetStatus>().link = link;
    // An AI teammate keeps the stance picked for it too (#151).
    let mate = (0..4).find(|at| seats::stance_visible(state(&app), *at)).expect("an AI teammate");
    seats::step_stance(&mut app.world_mut().resource_mut::<LobbyState>(), mate);
    check(&mut app, "vs AI", &mut seen);

    press(&mut app, HostMode::Private);
    link(&mut app, crate::net_status::NetLink::Hosting { guests: 0 });
    update_until(&mut app, |app| online(app).room_code.is_some());
    let code = online(&app).room_code.clone();
    check(&mut app, "private, with its code", &mut seen);
    let mut whole = OnlineState::default();
    crate::lobby::online::stage_room_demo(&mut whole);
    app.world_mut().resource_mut::<OnlineState>().room_code = whole.room_code;
    check(&mut app, "private, with a code of three lines", &mut seen);
    app.world_mut().resource_mut::<OnlineState>().room_code = code;

    press(&mut app, HostMode::Public);
    update_until(&mut app, |app| state(app).session_view.is_some() && online(app).switch.stage.is_none());
    update_until(&mut app, |app| {
        let session = &state(app).session_view.as_ref().unwrap().session;
        session.seats.iter().filter(|seat| seat.ai_difficulty.is_some()).count() == 2
    });
    link(&mut app, crate::net_status::NetLink::Remote { ping_ms: Some(42), connected: true });
    check(&mut app, "public", &mut seen);
    let mate = (0..4).find(|at| seats::stance_visible(state(&app), *at)).expect("the host still picks");
    assert_eq!(seats::stance_of(state(&app), mate), poz2_sim::AiStance::Aggressive);
    let view = state(&app).session_view.as_ref().unwrap();
    assert!(session_view::picks_stances(&view.session, view.me));
    let guest = view.session.seats.iter().map(|seat| seat.player_id).find(|id| Some(*id) != view.me);
    assert!(!session_view::picks_stances(&view.session, guest), "nobody but the host");
}

#[test]
fn the_lobby_stands_still_at_1280x720() {
    the_lobby_stands_still(SIZES[0]);
}

#[test]
fn the_lobby_stands_still_at_1920x1080() {
    the_lobby_stands_still(SIZES[1]);
}

#[test]
fn the_lobby_stands_still_at_2560x1440() {
    the_lobby_stands_still(SIZES[2]);
}
