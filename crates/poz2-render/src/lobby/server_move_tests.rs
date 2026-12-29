//! A lobby with friends in it goes Public: they come along into the server's room, by themselves.
//! Real hosts, rooms, tunnels and servers, and the game's own systems, on this machine.

use poz2_net::p2p::P2pNetwork;
use poz2_net::{NetClient, ServerMsg, TeamSize};

use super::tests::{Listed, is_in, line, listed, live_app, mode, online, press, settle, state, update_until};
use super::*;
use crate::lobby::online::join_p2p;

/// Until `done`, every game runs a frame in turn.
#[track_caller]
fn all_until(apps: &mut [&mut App], what: &str, mut done: impl FnMut(&[&mut App]) -> bool) {
    let start = Instant::now();
    while !done(apps) {
        let seen: Vec<_> = apps
            .iter()
            .map(|app| (state(app).status_text.clone(), state(app).ranked.status.clone(), online(app).switch.clone()))
            .collect();
        assert!(start.elapsed() < Duration::from_secs(60), "{what}: timed out: {seen:#?}");
        apps.iter_mut().for_each(|app| app.update());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Anna's private 2v2: she is in Team 2 with the OKW, a computer in Team 1, two seats are open.
fn hosted(server_addr: &str) -> App {
    let mut anna = live_app("Anna");
    {
        let mut state = anna.world_mut().resource_mut::<LobbyState>();
        state.ranked.server_addr = server_addr.into();
        state.lobby.slots[3].controller = SlotController::Empty;
        state.profiles.match_rules.allow_unit_transfer = !state.profiles.match_rules.allow_unit_transfer;
    }
    press(&mut anna, HostMode::Private);
    update_until(&mut anna, |app| online(app).room_code.is_some());
    anna.world_mut().resource_mut::<MainMenu>().shown = false;
    anna
}

fn address(host: &App) -> String {
    let NetMode::Host(host) = &state(host).net else { panic!("not hosting") };
    host.local_addr().unwrap().to_string()
}

fn seated(app: &App) -> bool {
    matches!(&state(app).net, NetMode::Client { client, assigned_player_id: Some(_), .. } if client.has_joined())
}

/// `name` in Anna's lobby, by her address.
fn friend(host: &mut App, name: &str) -> App {
    let mut app = live_app(name);
    let mut lobby = app.world_mut().resource_mut::<LobbyState>();
    lobby.join_addr = address(host);
    join_match(&mut lobby, None);
    all_until(&mut [host, &mut app], "a seat", |apps| {
        let brings = state(apps[1]).local_retail_commanders;
        let told = |seat: &LobbySlot| {
            matches!(&seat.controller, SlotController::Human { name: who, .. } if who == name) && seat.commanders == brings
        };
        seated(apps[1]) && state(apps[0]).lobby.slots.iter().any(told)
    });
    app.world_mut().resource_mut::<MainMenu>().shown = false;
    app
}

fn own_seat(app: &App) -> LobbySlot {
    state(app).lobby.slots[local_slot_index(state(app))].clone()
}

fn rows(server: &Listed) -> usize {
    poz2_net::query_matches(&server.matchmaker.local_addr().to_string(), Duration::from_secs(10)).unwrap().1.len()
}

/// The match opens to everyone and nobody is dropped: one friend came over the local network, one
/// by the room code, and both keep team, name, army and loadout.
#[test]
fn a_private_room_with_friends_in_it_goes_public_and_takes_them_along() {
    let server = listed(TeamSize::OneVOne, "127.0.0.1");
    let mut anna = hosted(&server.addr);
    let mut boris = friend(&mut anna, "Boris");
    let mut clara = live_app("Clara");
    let code = online(&anna).room_code.clone().unwrap();
    clara.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
        let mut state = world.resource_mut::<LobbyState>();
        state.join_addr = code;
        join_p2p(&mut online, &mut state, || None);
    });
    all_until(&mut [&mut anna, &mut clara], "a seat by the code", |apps| seated(apps[1]));
    clara.world_mut().resource_mut::<MainMenu>().shown = false;
    // The first free seat is Team 1's.
    assert_eq!((own_seat(&boris).team, own_seat(&clara).team), (0, 1));
    let british = Faction::all().iter().position(|army| *army == Faction::British).unwrap() as u8;
    {
        let mut state = boris.world_mut().resource_mut::<LobbyState>();
        let own = local_slot_index(&state) as u8;
        apply_button(&mut state, LobbyButton::Faction(own));
        apply_button(&mut state, LobbyButton::FactionPick(british));
    }
    all_until(&mut [&mut anna, &mut boris, &mut clara], "Boris's army", |apps| {
        own_seat(apps[1]).faction_code == Faction::British.code()
    });
    let brought = [&boris, &clara].map(|app| {
        let seat = own_seat(app);
        (seat.team, seat.faction_code, state(app).local_retail_commanders.map(|id| id.to_string()).to_vec())
    });
    let rules = state(&anna).active_match_rules();

    press(&mut anna, HostMode::Public);
    assert_eq!(mode(&anna), Some(HostMode::Public), "said at once: {}", line(&mut anna));
    let mut alone = false;
    all_until(&mut [&mut anna, &mut boris, &mut clara], "the move", |apps| {
        // Nobody is ever sent out to the menu, and nobody can find the room before the friends are in.
        assert!(apps.iter().all(|app| !app.world().resource::<MainMenu>().shown));
        alone |= apps[1..].iter().any(|app| matches!(state(app).net, NetMode::Offline) && !is_in(app, &server));
        let there = apps.iter().all(|app| is_in(app, &server) && online(app).switch.stage.is_none());
        there && server.room.lobby().listed
    });
    assert!(!alone, "a friend leaves the old room only once the new one has them");
    settle(&mut anna);
    assert_eq!((mode(&anna), line(&mut anna).starts_with("Listed for everyone.")), (Some(HostMode::Public), true));
    assert!(matches!(state(&anna).net, NetMode::Offline) && !online(&anna).has_room(), "the old room is closed");
    assert_eq!(online(&anna).room_code, None);
    assert_eq!(rows(&server), 1);

    all_until(&mut [&mut anna, &mut boris, &mut clara], "the loadouts", |_| {
        let room = server.room.lobby();
        ["Boris", "Clara"].iter().zip(&brought).all(|(name, (team, army, commanders))| {
            room.seats.iter().any(|seat| {
                (&seat.name.as_str(), seat.team, &seat.faction_code, &seat.commanders) == (name, *team, army, commanders)
            })
        })
    });
    let room = server.room.lobby();
    assert_eq!((room.team_size, room.map.as_deref(), room.sides_swapped), (TeamSize::TwoVTwo, Some("test"), true));
    assert_eq!(room.rules.allow_unit_transfer, rules.allow_unit_transfer);
    let host = room.seat(room.lobby_host.unwrap()).unwrap();
    assert_eq!((host.name.as_str(), host.team, host.faction_code.as_str()), ("Anna", 1, Faction::Okw.code()));
    let ai: Vec<u8> = room.seats.iter().filter(|seat| seat.ai_difficulty.is_some()).map(|seat| seat.team).collect();
    assert_eq!(ai, [0], "the computer sits where it sat");
    assert_eq!(room.army_conflict(), None);

    // And from here to Private and back with everybody in it.
    press(&mut anna, HostMode::Private);
    all_until(&mut [&mut anna, &mut boris, &mut clara], "Private again", |apps| online(apps[0]).room_code.is_some());
    assert_eq!(rows(&server), 0);
    assert!([&anna, &boris, &clara].iter().all(|app| is_in(app, &server)));

    // Out of the room a friend is back in a lobby of their own.
    session_view::leave(&mut boris.world_mut().resource_mut::<LobbyState>());
    update_until(&mut boris, |app| state(app).session_view.is_none());
    settle(&mut boris);
    assert_eq!(mode(&boris), Some(HostMode::VsAi));
    let people = state(&boris).lobby.slots.iter().filter(|seat| matches!(seat.controller, SlotController::Human { .. })).count();
    assert!(people == 1 && matches!(own_seat(&boris).controller, SlotController::Human { name, .. } if name == "Boris"));
}

/// No server, one whose rooms are all taken, or one whose room cannot be reached: the lobby, its
/// room code and its guests stay, and the host reads why.
#[test]
fn a_public_room_that_does_not_open_drops_nobody() {
    let unreachable = listed(TeamSize::TwoVTwo, "127.0.0.2");
    let taken = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let _stranger = crate::lobby::session_room::tests::join(&taken.room, "Stranger");
    let mut anna = hosted("127.0.0.1:1");
    let mut boris = friend(&mut anna, "Boris");
    let code = online(&anna).room_code.clone();
    let seats = state(&anna).lobby.slots.clone();
    for addr in ["127.0.0.1:1", taken.addr.as_str(), unreachable.addr.as_str()] {
        anna.world_mut().resource_mut::<LobbyState>().ranked.server_addr = addr.into();
        press(&mut anna, HostMode::Public);
        assert_eq!(mode(&anna), Some(HostMode::Public), "{addr}: {}", line(&mut anna));
        all_until(&mut [&mut anna, &mut boris], "the answer", |apps| online(apps[0]).switch.stage.is_none());
        settle(&mut anna);
        assert_eq!((mode(&anna), online(&anna).room_code.clone()), (Some(HostMode::Private), code.clone()), "{addr}");
        assert!(line(&mut anna).starts_with("Public did not open"), "{addr}: {}", line(&mut anna));
        assert_eq!(state(&anna).lobby.slots, seats, "{addr}");
        (0..20).for_each(|_| boris.update());
        assert!(seated(&boris) && others(state(&anna)) == ["Boris"], "{addr}: {}", state(&boris).status_text);
        assert!(!anna.world().resource::<SessionPeerBridge>().is_attached());
    }
}

/// A guest on another build could not read the way there. They are told so in words they can
/// read; alone with one of them the host cannot go Public at all.
#[test]
fn a_guest_on_another_build_is_told_why_they_stay_behind() {
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut anna = hosted(&server.addr);
    let old = NetClient::connect_as(&address(&anna), "Oldrich", None, "0.96.1+0000001".into()).unwrap();
    update_until(&mut anna, |app| others(state(app)) == ["Oldrich"]);
    press(&mut anna, HostMode::Public);
    settle(&mut anna);
    assert_eq!(mode(&anna), Some(HostMode::Private));
    assert!(line(&mut anna).contains("Oldrich") && line(&mut anna).contains("version"), "{}", line(&mut anna));
    assert!(old.is_connected());

    let mut boris = friend(&mut anna, "Boris");
    let mine = |app: &App| (own_seat(app).team, own_seat(app).faction_code, state(app).local_retail_commanders);
    let before = mine(&boris);
    assert_eq!(before.0, 1);
    press(&mut anna, HostMode::Public);
    all_until(&mut [&mut anna, &mut boris], "the move", |apps| {
        apps.iter().all(|app| is_in(app, &server) && online(app).switch.stage.is_none())
    });
    // The first seat the server gave him was one of Team 1's.
    assert_eq!(mine(&boris), before);
    all_until(&mut [&mut anna, &mut boris], "his loadout", |_| {
        let ids = before.2.map(|id| id.to_string());
        server.room.lobby().seats.iter().any(|s| (s.name.as_str(), s.team, &s.faction_code) == ("Boris", 1, &before.1) && s.commanders == ids)
    });
    update_until(&mut anna, |_| !old.is_connected());
    let said = old.close_reason().expect("a reason").1;
    assert!(said.contains("server") && said.contains("version"), "{said}");
    let said: Vec<ServerMsg> = old.poll_messages();
    assert!(!said.iter().any(|msg| matches!(msg, ServerMsg::MatchStarted { .. })));
}

/// A guest whose game cannot reach the server stays in the lobby and reads why. With nobody else to
/// take along the room does not open; a friend who can get there goes, and then the lobby closes
/// with a word.
#[test]
fn a_guest_who_cannot_reach_the_server_is_told_and_not_left_hanging() {
    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    let mut anna = hosted(&server.addr);
    let mut boris = friend(&mut anna, "Boris");
    // The server is on Anna's machine, and Boris is not.
    boris.world_mut().resource_mut::<OnlineState>().p2p_network = P2pNetwork::Internet;
    press(&mut anna, HostMode::Public);
    all_until(&mut [&mut anna, &mut boris], "the way back", |apps| online(apps[0]).switch.stage.is_none());
    assert!(line(&mut anna).contains("None of your guests"), "{}", line(&mut anna));
    assert_eq!((mode(&anna), others(state(&anna))), (Some(HostMode::Private), vec!["Boris".to_string()]));
    assert!(online(&anna).room_code.is_some() && seated(&boris));
    assert!(line(&mut boris).starts_with("Could not follow the host to a server"), "{}", line(&mut boris));

    let server = listed(TeamSize::TwoVTwo, "127.0.0.1");
    anna.world_mut().resource_mut::<LobbyState>().ranked.server_addr.clone_from(&server.addr);
    let mut clara = friend(&mut anna, "Clara");
    press(&mut anna, HostMode::Public);
    all_until(&mut [&mut anna, &mut boris, &mut clara], "the move", |apps| {
        [&apps[0], &apps[2]].iter().all(|app| is_in(app, &server) && online(app).switch.stage.is_none())
    });
    assert_eq!(mode(&anna), Some(HostMode::Public));
    update_until(&mut boris, |app| !seated(app) || state(app).status_text.starts_with("Connection lost"));
    let said = state(&boris).status_text.clone();
    assert!(said.contains("server") && said.contains("could not reach"), "{said}");
}
