//! Leaving a match somebody was matched for asks first; every other way out does not.

use poz2_net::{SeatStatus, SessionLobby, SessionPhase, SessionSeat, TeamSize};

use super::*;
use crate::main_menu::MainMenu;
use crate::observer_hud::tests::press as tap;
use crate::ui_button::Interaction;
use crate::ui_chrome_tests::{cut_texts, flat_boxes, lobby_app, overlap, rect_of, with};

/// Ann in seat 0 against Bob, or against a computer.
fn session(automatch: bool, vs_ai: bool) -> SessionLobby {
    let seat = |player_id: u8, name: &str, army: &str| SessionSeat {
        player_id,
        name: name.into(),
        team: player_id,
        start_position: player_id,
        faction_code: army.into(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
        status: SeatStatus::Connected,
        ai_takeover: false,
        ready: false,
        client_version: String::new(),
        card: None,
        ai_difficulty: (vs_ai && player_id == 1).then_some(9),
        closed: false,
    };
    SessionLobby {
        session_id: 9,
        team_size: TeamSize::OneVOne,
        phase: SessionPhase::Lobby,
        map: None,
        seats: vec![seat(0, "Ann", "soviet"), seat(1, "Bob", "german")],
        lobby_host: None,
        spectators: Vec::new(),
        draft: None,
        sides_swapped: false,
        sides_randomized: false,
        match_id: 1,
        seed: 1,
        paused: false,
        tick_hz: 8,
        hash_interval: 8,
        rules: poz2_sim::MatchRules::default(),
        automatch_countdown_ms: None,
        launch_countdown_ms: None,
        is_automatch: automatch,
        server_build: String::new(),
        listed: true,
    }
}

fn prompt_app(w: f32, h: f32) -> App {
    let mut app = lobby_app(w, h);
    app.insert_resource(MainMenu { shown: false })
        .init_resource::<OnlineState>()
        .init_resource::<SessionPeerBridge>()
        .init_resource::<PauseMenuState>()
        .add_plugins((super::super::escape_stack::EscapeStackPlugin, LeavePromptPlugin));
    app.world_mut().run_system_cached(spawn_leave_prompt).unwrap();
    settle(&mut app);
    app
}

fn settle(app: &mut App) {
    for _ in 0..5 {
        app.update();
    }
}

fn enter_room(app: &mut App, session: &SessionLobby) {
    session_view::project(&mut app.world_mut().resource_mut::<LobbyState>(), session, Some(0));
    settle(app);
}

fn prompt(app: &App) -> Option<LeavePrompt> {
    app.world().resource::<LobbyState>().leave_prompt
}

fn leaving(app: &App) -> bool {
    app.world().resource::<LobbyState>().session_view.as_ref().is_some_and(|view| view.leaving)
}

fn press<T: Component + PartialEq>(app: &mut App, kind: T) {
    let found = with::<T>(app).into_iter().find(|e| app.world().get::<T>(*e) == Some(&kind)).expect("spawned");
    assert!(rect_of(app.world(), found).is_some(), "on screen");
    app.world_mut().entity_mut(found).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    app.world_mut().entity_mut(found).insert(Interaction::None);
    settle(app);
}

fn words(app: &mut App) -> String {
    let lines = with::<LeaveText>(app).into_iter().filter(|e| rect_of(app.world(), *e).is_some());
    lines.map(|e| app.world().get::<Text>(e).unwrap().0.clone()).collect::<Vec<_>>().join("\n")
}

/// Escape and *Leave* ask alike; staying costs nothing, and only the answer leaves.
#[test]
fn a_found_match_is_left_only_after_a_warning() {
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
        let mut app = prompt_app(w, h);
        enter_room(&mut app, &session(true, false));
        for by_key in [true, false] {
            if by_key {
                tap(&mut app, &[KeyCode::Escape]);
                settle(&mut app);
            } else {
                press(&mut app, LobbyButton::LeaveRoom);
            }
            assert_eq!(prompt(&app).map(|p| p.risk), Some(LeaveRisk::Room { rated: true }), "{w}x{h}");
            assert!(!leaving(&app) && !app.world().resource::<MainMenu>().shown);
            let said = words(&mut app);
            assert!(said.contains(&format!("{DODGE_ELO_PENALTY:.0} Elo")), "{said}");
            // The dialog is whole, and nothing of it lies over the rest of it.
            let buttons: Vec<Rect> = with::<LeaveButton>(&mut app).into_iter().filter_map(|e| rect_of(app.world(), e)).collect();
            assert!(buttons.len() == 2 && !overlap(buttons[0], buttons[1]), "{w}x{h}: {buttons:?}");
            for e in with::<LeaveText>(&mut app) {
                let line = rect_of(app.world(), e).unwrap();
                let caption = app.world().get(e) == Some(&LeaveText::Confirm);
                assert!(caption || buttons.iter().all(|b| !overlap(*b, line)), "{w}x{h}: {line:?}");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{w}x{h}");
            // Another Escape means no.
            if by_key {
                tap(&mut app, &[KeyCode::Escape]);
                settle(&mut app);
            } else {
                press(&mut app, LeaveButton::Stay);
            }
            assert!(prompt(&app).is_none() && !leaving(&app), "{w}x{h}");
            assert!(with::<LeavePromptRoot>(&mut app).into_iter().all(|e| rect_of(app.world(), e).is_none()));
        }
        press(&mut app, LobbyButton::LeaveRoom);
        press(&mut app, LeaveButton::Leave);
        assert!(prompt(&app).is_none() && leaving(&app), "{w}x{h}");
    }
}

/// Against computers nothing is rated, but the match is still called off; a custom room is
/// left at once.
#[test]
fn only_what_is_at_stake_is_named() {
    let mut app = prompt_app(1920.0, 1080.0);
    enter_room(&mut app, &session(true, true));
    press(&mut app, LobbyButton::LeaveRoom);
    assert_eq!(prompt(&app).map(|p| p.risk), Some(LeaveRisk::Room { rated: false }));
    assert!(words(&mut app).contains("costs no Elo"));

    let mut app = prompt_app(1920.0, 1080.0);
    enter_room(&mut app, &session(false, false));
    tap(&mut app, &[KeyCode::Escape]);
    settle(&mut app);
    assert!(prompt(&app).is_none() && leaving(&app));
}

/// The question goes away when the room it was about does.
#[test]
fn a_question_nobody_needs_to_answer_disappears() {
    let mut app = prompt_app(1920.0, 1080.0);
    enter_room(&mut app, &session(true, false));
    press(&mut app, LobbyButton::LeaveRoom);
    assert!(prompt(&app).is_some());
    session_view::restore(&mut app.world_mut().resource_mut::<LobbyState>());
    settle(&mut app);
    assert!(prompt(&app).is_none());
}

/// The lobby keeps the room's view while the match is played. When the server hangs up during it,
/// there is no room to leave any more.
#[test]
fn a_room_that_became_a_match_is_no_room() {
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    session_view::project(&mut lobby, &session(true, false), Some(0));
    assert_eq!(leave_risk(Some(&lobby), None, None), Some(LeaveRisk::Room { rated: true }));
    lobby.open = false;
    assert_eq!(leave_risk(Some(&lobby), None, None), None);
}
