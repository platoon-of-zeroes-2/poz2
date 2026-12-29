use poz2_net::{GameServer, NetClient, NetHost, SeatStatus, ServerMsg};
use poz2_sim::{SimCommand, SimWorld};

use super::*;
use crate::lobby::session_room::tests::{automatch, join};
use crate::observer_hud::tests::four_v_four;

fn person(name: &str, connected: bool) -> SlotController {
    SlotController::Human { name: name.into(), connected }
}

/// Hand the armies of `players` to the AI, or take them back, as the lockstep does.
fn copilot(world: &mut SimWorld, players: &[PlayerId], enabled: bool) {
    for &player in players {
        world.apply_commands(player, &[SimCommand::SetAiTakeover { enabled }]);
    }
    world.step();
}

/// Seats 0 to 3 of a 4v4 are people, the rest computers. Seat 0 is the local player.
fn match_of_people() -> SimResource {
    let mut sim = four_v_four();
    for (i, name) in ["Anna", "Boris", "Clara", "Dmitri"].into_iter().enumerate() {
        sim.slot_controllers[i] = person(name, true);
    }
    sim
}

#[test]
fn the_tag_tells_a_copilot_from_a_lost_connection() {
    let mut sim = match_of_people();
    copilot(&mut sim.world, &[1, 2], true);
    for index in [2, 3] {
        note_connection(&mut sim.slot_controllers, index, false);
    }
    // 0 and 2 are on the local player's side, 1 and 3 on the other: everybody is told.
    let text = |i| PlayerName::of(&sim, i, None).text();
    assert_eq!([text(0), text(1)], ["Anna", "Boris (AI Copilot)"]);
    assert_eq!([text(2), text(3)], ["Clara (Dropped - AI)", "Dmitri (Dropped)"]);
    let color = |i| PlayerName::of(&sim, i, None).pilot.color();
    assert_ne!(color(1), color(2), "and by colour");
    assert_eq!(pilot_of_person(&sim, "boris"), SeatPilot::Copilot);
    assert_eq!(pilot_of_person(&sim, "Nobody"), SeatPilot::Own);
}

/// A session server runs its computers through the same command a Copilot does.
#[test]
fn a_computer_is_never_a_copilot() {
    let mut sim = match_of_people();
    copilot(&mut sim.world, &[4, 5], true);
    for index in [4, 5] {
        let name = PlayerName::of(&sim, index, None);
        assert_eq!((name.pilot, name.text()), (SeatPilot::Own, format!("CPU {}", index + 1)));
    }
}

/// A recording keeps that the AI played, and not whether the person was there.
#[test]
fn a_replay_makes_no_claim_about_the_connection() {
    let mut sim = match_of_people();
    copilot(&mut sim.world, &[0, 1, 2, 3], true);
    // What the live match knew counts for nothing in a recording of another one.
    note_connection(&mut sim.slot_controllers, 0, false);
    let saved = ReplayNames { names: ["Greta", "CPU", "General Winter", "Hanne"].map(str::to_string).to_vec(), computers: vec![2] };
    let text = |i| PlayerName::of(&sim, i, Some(&saved)).text();
    assert_eq!([text(0), text(1), text(2), text(3)], ["Greta (AI)", "CPU 2", "General Winter", "Hanne (AI)"]);

    // Nor does the player list take the seats of this machine for the recording's.
    let rows = crate::gui::player_list_rows(&sim, Some(&saved));
    let (person, computer) = ("Human", "CPU (Tactical AI)");
    assert_eq!(rows[..4].iter().map(|r| r.controller.as_str()).collect::<Vec<_>>(), [person, computer, computer, person]);
    assert_eq!(rows[0].name.text(), "Greta (AI)");

    // The system parameter reads the recording's names in a replay only.
    let mut app = App::new();
    app.insert_resource(sim).insert_resource(saved).insert_resource(ObserverHud::default());
    let first = |app: &mut App, mode| {
        app.world_mut().resource_mut::<ObserverHud>().mode = mode;
        app.world_mut().run_system_cached(|sim: Res<SimResource>, names: NameSource| names.of(&sim, 0).text()).unwrap()
    };
    assert_eq!(first(&mut app, ViewerMode::Replay), "Greta (AI)");
    assert_eq!(first(&mut app, ViewerMode::Player), "Anna (Dropped - AI)");
}

#[test]
fn a_long_name_gives_way_and_the_tag_does_not() {
    let long = PlayerName { name: "Oberfeldwebel Longname-Player".into(), pilot: SeatPilot::DroppedAi };
    let text = long.fitted(28);
    assert!(text.ends_with(" (Dropped - AI)") && text.chars().count() <= 28, "{text}");
    assert!(text.starts_with("Oberfeld"), "{text}");
    let plain = PlayerName { pilot: SeatPilot::Own, ..long };
    assert_eq!(plain.text(), "Oberfeldwebel Longname-Player");
    assert!(plain.fitted(20).chars().count() <= 20);
}

/// The card of a computer's unit says how good that computer is; a person's never does.
#[test]
fn a_computers_level_stands_behind_its_name() {
    let mut sim = match_of_people();
    sim.ais = (0..8).map(|p| poz2_sim::TacticalAiController::new_with_level(p, poz2_sim::AiLevel(17))).collect();
    let mut app = App::new();
    app.insert_resource(sim).insert_resource(ObserverHud::default()).init_resource::<ReplayNames>();
    let line = |app: &mut App, player: PlayerId| {
        app.world_mut()
            .run_system_cached_with(|player: In<PlayerId>, sim: Res<SimResource>, names: NameSource| names.owner_line(&sim, *player), player)
            .unwrap()
    };
    assert_eq!(line(&mut app, 4), "CPU 5 (AI level 17)");
    assert_eq!(line(&mut app, 2), "Clara");
    app.world_mut().resource_mut::<ObserverHud>().mode = ViewerMode::Replay;
    assert!(!line(&mut app, 4).contains("level"), "a recording does not say");
}

/// The player list over the minimap has everybody's tag behind their name, in its own colour, for
/// a teammate and for an enemy.
#[test]
fn the_open_player_list_shows_the_tags_of_both_sides() {
    use crate::gui::{MinimapActionsState, spawn_coh2_bottom_and_commander_hud, sync_player_list_overlay};
    use crate::ui_chrome_tests::{cut_texts, rect_of, spawn_screen, ui_app};
    for (w, h) in [(1280.0, 720.0), (3840.0, 2160.0)] {
        for local in [0, 1] {
            let mut sim = match_of_people();
            sim.local_player_id = local;
            copilot(&mut sim.world, &[1, 2], true);
            note_connection(&mut sim.slot_controllers, 2, false);
            let mut app = ui_app(w, h);
            app.insert_resource(sim)
                .insert_resource(MinimapActionsState { player_list_open: true, ..default() })
                .add_systems(Update, sync_player_list_overlay);
            spawn_screen(&mut app, |commands, icons| spawn_coh2_bottom_and_commander_hud(commands, icons, poz2_sim::Faction::Soviet));
            for _ in 0..3 {
                app.update();
            }
            let mut spans = app.world_mut().query::<(&TextSpan, &TextColor, &Parent)>();
            let tagged: Vec<_> = spans.iter(app.world()).filter(|(t, ..)| t.0.starts_with(" (")).collect();
            let mut shown: Vec<_> = tagged
                .into_iter()
                .map(|(tag, color, line)| {
                    let line = line.get();
                    let at = rect_of(app.world(), line).expect("the line shows");
                    let k = app.world().resource::<UiScale>().0;
                    assert!(at.min.x >= 0.0 && at.max.x <= w / k && at.min.y >= 0.0, "{w}x{h}: {at:?}");
                    (app.world().get::<Text>(line).unwrap().0.clone(), tag.0.clone(), color.0)
                })
                .collect();
            shown.sort_by(|a, b| a.0.cmp(&b.0));
            let want = [("Boris", SeatPilot::Copilot), ("Clara", SeatPilot::DroppedAi)]
                .map(|(name, pilot)| (name.to_string(), format!(" {}", pilot.tag()), pilot.color()));
            assert_eq!(shown, want, "{w}x{h}, seen by seat {local}");
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        }
    }
}

// ---- who is on the line -----------------------------------------------------------------

/// A match of `sim` with the two systems that watch it, run once.
fn watched(sim: SimResource) -> App {
    let mut app = App::new();
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.open = false;
    app.insert_resource(sim)
        .insert_resource(lobby)
        .init_resource::<ChatState>()
        .init_resource::<PostgameState>()
        .init_resource::<SessionPeerBridge>()
        .add_systems(Update, (track_connections, announce_pilots).chain());
    app.update();
    app
}

fn sim_of(app: &mut App) -> Mut<'_, SimResource> {
    app.world_mut().resource_mut::<SimResource>()
}

/// The match notes since the last call.
fn notes(app: &mut App) -> Vec<String> {
    app.update();
    let mut chat = app.world_mut().resource_mut::<ChatState>();
    let lines = std::mem::take(&mut chat.messages);
    lines.into_iter().inspect(|m| assert_eq!(m.sender, "SYSTEM")).map(|m| m.text).collect()
}

/// Every change of hands is told once, to friend and foe, by the name with its tag.
#[test]
fn the_chat_says_when_an_army_changes_hands() {
    let mut sim = match_of_people();
    copilot(&mut sim.world, &[3], true);
    let mut app = watched(sim);
    assert_eq!(notes(&mut app), Vec::<String>::new(), "what a match begins with is no news");

    copilot(&mut sim_of(&mut app).world, &[0, 1], true);
    assert_eq!(notes(&mut app), ["Boris (AI Copilot): the AI commands this army."], "not the player's own");
    assert_eq!(notes(&mut app), Vec::<String>::new(), "once");

    note_connection(&mut sim_of(&mut app).slot_controllers, 2, false);
    assert_eq!(notes(&mut app), ["Clara (Dropped): connection lost."]);
    copilot(&mut sim_of(&mut app).world, &[2], true);
    let news = notes(&mut app);
    assert_eq!(news.len(), 1);
    assert!(news[0].starts_with("Clara (Dropped - AI): "), "{news:?}");
    note_connection(&mut sim_of(&mut app).slot_controllers, 2, true);
    copilot(&mut sim_of(&mut app).world, &[1, 2], false);
    assert_eq!(notes(&mut app), ["Boris: back in command of this army.", "Clara: back in the match."]);

    // The next match tells of the player it began without, once, and not of Dmitri's Copilot.
    sim_of(&mut app).world.seed += 1;
    note_connection(&mut sim_of(&mut app).slot_controllers, 1, false);
    assert_eq!(notes(&mut app), ["Boris (Dropped): connection lost."]);
    assert_eq!(notes(&mut app), Vec::<String>::new());

    // A replay starts silent.
    app.insert_resource(ObserverHud { mode: ViewerMode::Replay, ..default() }).init_resource::<ReplayNames>();
    copilot(&mut sim_of(&mut app).world, &[1, 2], true);
    assert_eq!(notes(&mut app), Vec::<String>::new());
}

/// Who drops while this machine still reads the match is announced once it is there, and the match
/// that is left behind is news no more.
#[test]
fn a_player_lost_during_the_loading_screen_is_announced() {
    let mut old = match_of_people();
    note_connection(&mut old.slot_controllers, 3, false);
    let mut app = watched(old);
    notes(&mut app);
    // Through the lobby into the loading screen of the next match, the old one still behind it.
    app.world_mut().resource_mut::<LobbyState>().open = true;
    assert_eq!(notes(&mut app), Vec::<String>::new());
    let mut lobby = app.world_mut().resource_mut::<LobbyState>();
    (lobby.open, lobby.loading_held) = (false, Some(crate::match_loading::LoadStep::Ground));
    assert_eq!(notes(&mut app), Vec::<String>::new());

    // It goes live without Clara and Boris; the AI has Clara's army, and Dmitri's as his Copilot.
    let mut new = match_of_people();
    new.world.seed += 1;
    copilot(&mut new.world, &[2, 3], true);
    for index in [1, 2] {
        note_connection(&mut new.slot_controllers, index, false);
    }
    app.insert_resource(new);
    app.world_mut().resource_mut::<LobbyState>().loading_held = None;
    let news = notes(&mut app);
    assert_eq!(news.len(), 2, "{news:?}");
    assert!(news[0].starts_with("Boris (Dropped): connection lost"), "{news:?}");
    assert!(news[1].starts_with("Clara (Dropped - AI): connection lost"), "{news:?}");
    note_connection(&mut sim_of(&mut app).slot_controllers, 1, true);
    assert_eq!(notes(&mut app), ["Boris: back in the match."]);
}

/// A spectator sits in nobody's seat: the first player's army is news to them like any other.
#[test]
fn a_spectator_hears_of_the_first_seat_too() {
    let mut app = watched(match_of_people());
    app.insert_resource(ObserverHud { mode: ViewerMode::Spectator, ..default() });
    assert_eq!(notes(&mut app), Vec::<String>::new());
    note_connection(&mut sim_of(&mut app).slot_controllers, 0, false);
    assert_eq!(notes(&mut app), ["Anna (Dropped): connection lost."]);
    note_connection(&mut sim_of(&mut app).slot_controllers, 0, true);
    copilot(&mut sim_of(&mut app).world, &[0], true);
    assert_eq!(notes(&mut app), ["Anna (AI Copilot): the AI commands this army."]);
}

/// On a session server: its seats, in the order of the sim's players.
#[test]
fn a_session_servers_seats_say_who_is_there() {
    let server: GameServer = automatch(poz2_net::TeamSize::OneVOne, &["Ann", "Bob"]);
    let mut sim = crate::gui::m31_lane_c_hud_tests::sim_resource(crate::m20_replay_tests::flat_world(88));
    sim.slot_controllers = vec![person("Ann", true), person("Bob", true)];
    let mut app = watched(sim);
    let mut lobby = server.lobby();
    let mut bridge = SessionPeerBridge::default();
    bridge.attach(join(&server, "Ann"));
    bridge.world_ready = true;
    let bob = lobby.seats.iter().position(|s| s.name == "Bob").unwrap();
    let mut seen = |app: &mut App, status: SeatStatus, ai: bool| {
        lobby.seats.iter_mut().for_each(|s| s.status = SeatStatus::Connected);
        lobby.seats[bob].status = status;
        app.world_mut().resource_mut::<SessionPeerBridge>().set_lobby(lobby.clone());
        copilot(&mut sim_of(app).world, &[1], ai);
        app.update();
        let sim = app.world().resource::<SimResource>();
        assert_eq!(SeatPilot::of(sim, 0, None), SeatPilot::Own);
        SeatPilot::of(sim, 1, None)
    };
    app.insert_resource(bridge);
    assert_eq!(seen(&mut app, SeatStatus::Connected, false), SeatPilot::Own);
    assert_eq!(seen(&mut app, SeatStatus::Connected, true), SeatPilot::Copilot, "his own AFK takeover");
    assert_eq!(seen(&mut app, SeatStatus::Disconnected, false), SeatPilot::Dropped, "the grace time runs");
    assert_eq!(seen(&mut app, SeatStatus::AiTakeover, true), SeatPilot::DroppedAi);
    assert_eq!(seen(&mut app, SeatStatus::Resyncing, false), SeatPilot::Own, "he is back and loads");

    // After the decision everybody leaves, which is no drop, unless the match goes on.
    sim_of(&mut app).world.winner_team = Some(0);
    assert_eq!(seen(&mut app, SeatStatus::Disconnected, false), SeatPilot::Own);
    app.world_mut().resource_mut::<PostgameState>().dismissed_banner = true;
    assert_eq!(seen(&mut app, SeatStatus::Disconnected, false), SeatPilot::Dropped);
}

/// In a LAN match the host sees who drops from its own lobby and every guest from the lobby the
/// host sends round, whatever closed seats lie between the players.
#[test]
fn a_dropped_lan_guest_is_seen_by_the_host_and_the_other_guests() {
    let slot = |player_id: u8, controller: SlotController| poz2_net::LobbySlot {
        player_id,
        team: (player_id - 1) % 2,
        faction_code: if player_id % 2 == 1 { "soviet" } else { "german" }.into(),
        controller,
        ready: false,
        ai_level: poz2_net::default_ai_level(),
        client_version: String::new(),
        ai_persona: String::new(),
        commanders: Vec::new(),
        bulletins: Vec::new(),
    };
    let mut setup = LobbyState::new(Vec::new(), "maps/test.sgb", true).lobby;
    setup.slots = vec![slot(1, person("Host", true)), slot(2, SlotController::Empty), slot(3, SlotController::Empty)];
    let host = NetHost::bind("127.0.0.1:0", setup).unwrap();
    let addr = host.local_addr().unwrap().to_string();
    let wait = |what: &str, done: &mut dyn FnMut() -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < end, "timed out: {what}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let taken = |host: &NetHost| host.lobby().slots.iter().filter(|s| matches!(s.controller, SlotController::Human { .. })).count();
    let first = NetClient::connect(&addr, "Ilse", None).unwrap();
    wait("the first guest", &mut || taken(&host) == 2);
    let second = NetClient::connect(&addr, "Jonas", None).unwrap();
    wait("the second guest", &mut || taken(&host) == 3);
    host.start_match().unwrap();
    wait("the start", &mut || first.poll_messages().iter().any(|m| matches!(m, ServerMsg::MatchStarted { .. })));

    let seats = || vec![person("Host", true), person("Ilse", true), person("Jonas", true)];
    let mut sim = four_v_four();
    (sim.slot_controllers, sim.active_net) = (seats(), NetMode::Host(host));
    let mut app = watched(sim);
    drop(second);
    wait("the host to notice", &mut || {
        app.update();
        app.world().resource::<SimResource>().slot_controllers == [person("Host", true), person("Ilse", true), person("Jonas", false)]
    });
    let mut guests = seats();
    wait("the other guest to hear of it", &mut || {
        for message in first.poll_messages() {
            if let ServerMsg::LobbyUpdated { lobby } = message {
                note_lan_lobby(&mut guests, &lobby);
            }
        }
        guests[2] == person("Jonas", false)
    });
    assert_eq!(guests[..2], seats()[..2]);
}

/// A closed seat between two players shifts nobody, and a lobby of another match says nothing.
#[test]
fn a_lan_lobby_speaks_for_the_players_in_their_order() {
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true).lobby;
    let one = lobby.slots[0].clone();
    lobby.slots = [person("Anna", true), SlotController::Empty, SlotController::TacticalAi, person("Boris", false)]
        .into_iter()
        .map(|controller| poz2_net::LobbySlot { controller, ..one.clone() })
        .collect();
    let mut seats = vec![person("Anna", true), SlotController::TacticalAi, person("Boris", true)];
    note_lan_lobby(&mut seats, &lobby);
    assert_eq!(seats, [person("Anna", true), SlotController::TacticalAi, person("Boris", false)]);
    let mut other = vec![person("Anna", true), person("Boris", true)];
    note_lan_lobby(&mut other, &lobby);
    assert_eq!(other, [person("Anna", true), person("Boris", true)]);
}
