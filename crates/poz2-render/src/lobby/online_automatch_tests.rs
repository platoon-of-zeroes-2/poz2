//! Automatch against a real matchmaker: who the player is to it, matches with the AI, and a
//! found match that somebody walks out of.

use std::sync::Arc;

use poz2_net::{GamePeer, PeerConfig, PlayerIdentity, SessionConfig, SlotController};

use super::*;
use crate::SessionPeerBridge;

fn matchmaker() -> MatchmakerServer {
    let cfg = MatchmakerConfig {
        session_host: "127.0.0.1".into(),
        session_template: SessionConfig { tick_hz: 0, ..SessionConfig::default() },
        ..MatchmakerConfig::default()
    };
    MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
}

fn lobby(mm: &MatchmakerServer, name: &str) -> LobbyState {
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    state.player_name = name.into();
    state.ranked.server_addr = format!("127.0.0.1:{}", mm.local_addr().port() - 1);
    state
}

/// A player with a key.
fn player(mm: &MatchmakerServer, name: &str) -> LobbyState {
    LobbyState { identity: Some(Arc::new(PlayerIdentity::generate().unwrap())), ..lobby(mm, name) }
}

#[track_caller]
fn poll_until(online: &mut OnlineState, state: &mut LobbyState, mut done: impl FnMut(&OnlineState, &LobbyState) -> bool) {
    let start = Instant::now();
    loop {
        poll_automatch(online, state);
        if done(online, state) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "timed out: {} {:?}", online.am_status, online.auth);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn verified(online: &OnlineState) -> bool {
    matches!(online.auth.state, AuthState::Verified { .. })
}

/// The seat the matchmaker keeps for this player, taken the way the game takes it.
fn take_seat(state: &mut LobbyState) -> GamePeer {
    let req = state.take_server_session_request().expect("a match was found");
    let mut peer = crate::connect_server_session(&req, "").unwrap();
    let start = Instant::now();
    while peer.lobby().is_none() || peer.player_id().is_none() {
        peer.poll();
        assert!(start.elapsed() < Duration::from_secs(20), "no seat");
        std::thread::sleep(Duration::from_millis(5));
    }
    peer
}

/// The search goes out once the server knows the key, and the match's seat is taken with it.
/// Only a new name is proven again.
#[test]
fn a_search_waits_for_the_proof_and_the_seat_is_held_for_the_key() {
    let mm = matchmaker();
    let (mut online, mut state) = (OnlineState::default(), player(&mm, "Anna"));
    let key = state.pubkey_hex().unwrap();
    find_match(&mut online, &mut state);
    assert!(online.searching() && online.queue.is_none());
    poll_until(&mut online, &mut state, |online, _| {
        assert!(online.queue.is_none() || verified(online), "queued before the proof");
        online.queue.is_some()
    });
    poll_until(&mut online, &mut state, |online, _| online.my_card.is_some());
    let (badge, _) = online.identity_line(&state);
    assert!(badge.contains("Verified") && badge.contains("Steam not linked"), "{badge}");

    // The server's next challenge stays open: the name is proven.
    for _ in 0..10 {
        ensure_matchmaker(&mut online, &mut state);
        poll_automatch(&mut online, &mut state);
        assert!(verified(&online), "{:?}", online.auth);
        std::thread::sleep(Duration::from_millis(5));
    }
    cancel_match(&mut online);
    state.player_name = "Anne".into();
    find_match(&mut online, &mut state);
    assert_eq!(online.auth.state, AuthState::Pending, "a new name is proven");
    poll_until(&mut online, &mut state, |online, _| online.queue.is_some());
    assert!(verified(&online));

    let (mut foe, mut foe_state) = (OnlineState { am_faction: 1, ..OnlineState::default() }, player(&mm, "Boris"));
    assert!(poz2_net::faction_label(foe.faction()) != poz2_net::faction_label(online.faction()));
    find_match(&mut foe, &mut foe_state);
    poll_until(&mut foe, &mut foe_state, |_, state| state.pending_server_session.is_some());
    poll_until(&mut online, &mut state, |_, state| state.pending_server_session.is_some());
    assert_eq!(state.pending_server_session.as_ref().unwrap().pubkey_hex.as_ref(), Some(&key));

    // Without the key the seat is somebody else's.
    let addr = state.pending_server_session.as_ref().unwrap().addr.clone();
    let mut impostor = GamePeer::connect(&addr, PeerConfig { name: "Anne".into(), ..PeerConfig::default() }).unwrap();
    for _ in 0..40 {
        impostor.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(impostor.player_id(), None);
    let peer = take_seat(&mut state);
    let room = peer.lobby().unwrap();
    assert!(room.is_automatch);
    assert_eq!(room.seat(peer.player_id().unwrap()).unwrap().name, "Anne");
}

/// A server that never answers the proof does not keep the player from its queue.
#[test]
fn messages_under_the_players_name_wait_and_others_do_not() {
    let mut auth = PlayerAuth::default();
    let queue = || DirectoryMsg::QueueAutomatch(AutomatchRequest::default());
    assert!(auth.hold(queue()).is_some(), "without a key nothing waits");
    auth.connected(true);
    let named = [
        queue(),
        DirectoryMsg::PartyQueue { vetoes: Vec::new() },
        DirectoryMsg::PartyQueueAi { vetoes: Vec::new(), ai_difficulty: 4 },
        DirectoryMsg::SearchAutomatch(AutomatchSearch::default()),
        DirectoryMsg::PartySearch { vetoes: Vec::new(), extra_modes: vec![TeamSize::FourVFour], also_vs_ai: None },
    ];
    for msg in named {
        assert!(auth.hold(msg).is_none());
    }
    assert!(auth.hold(DirectoryMsg::Ping { seq: 1 }).is_some());
    assert!(auth.release().is_empty(), "the proof is on its way");
    auth.finished(AuthState::Failed("that name belongs to somebody else".into()));
    assert_eq!(auth.release().len(), 5, "a refusal ends the wait as well");

    auth.connected(true);
    let wide = DirectoryMsg::SearchAutomatch(AutomatchSearch {
        extra_modes: vec![TeamSize::TwoVTwo],
        ..AutomatchSearch::default()
    });
    let party = DirectoryMsg::PartySearch { vetoes: Vec::new(), extra_modes: Vec::new(), also_vs_ai: Some(8) };
    for msg in [queue(), wide, party] {
        assert!(auth.hold(msg).is_none());
    }
    auth.drop_search();
    auth.finished(AuthState::Verified { steam_linked: false, global_elo: 0.0 });
    assert!(auth.release().is_empty(), "a cancelled search is not sent");
}

/// A 2v2 against the AI: the queue starts at once with computers in the empty seats, and all of
/// them fight at the level that was asked for.
#[test]
fn a_match_against_the_ai_launches_with_computers_at_the_chosen_level() {
    let mm = matchmaker();
    let (mut online, mut state) = (OnlineState::default(), player(&mm, "Anna"));
    assert_eq!(online.am_ai_level, 10);
    let press = |online: &mut OnlineState, state: &mut LobbyState, b| apply_online_button(online, state, b);
    press(&mut online, &mut state, M78Button::AmMode(1));
    press(&mut online, &mut state, M78Button::AmMode(0));
    press(&mut online, &mut state, M78Button::AmOpponents(true));
    press(&mut online, &mut state, M78Button::AmOpponents(false));
    press(&mut online, &mut state, M78Button::AmAiPreset(3));
    press(&mut online, &mut state, M78Button::AmAiHigher);
    assert_eq!((online.am_mode, online.am_ai_level), (TeamSize::TwoVTwo, 17));
    assert!(!online.can_launch_with_ai(), "nothing to launch before the search");
    press(&mut online, &mut state, M78Button::AmFind);
    poll_until(&mut online, &mut state, |online, _| online.queue.is_some());
    press(&mut online, &mut state, M78Button::AmOpponents(false));
    press(&mut online, &mut state, M78Button::AmAiLower);
    assert_eq!((online.am_vs_ai, online.am_ai_level), (true, 17), "a running search keeps its settings");
    assert!(online.search_line().unwrap().contains("vs. AI"));
    press(&mut online, &mut state, M78Button::AmLaunchNow);
    poll_until(&mut online, &mut state, |_, state| state.pending_server_session.is_some());

    let peer = take_seat(&mut state);
    let (room, me) = (peer.lobby().unwrap(), peer.player_id());
    let launch = crate::session_launch_request(room, me, &state).unwrap();
    assert_eq!(launch.lobby.slots.len(), 4);
    for slot in &launch.lobby.slots {
        if Some(slot.player_id) == me {
            assert!(matches!(slot.controller, SlotController::Human { .. }));
        } else {
            assert!(matches!(slot.controller, SlotController::TacticalAi), "{slot:?}");
            assert_eq!(slot.ai_level, 17);
        }
    }
}

fn online_app(online: OnlineState, state: LobbyState) -> App {
    let mut app = App::new();
    app.insert_resource(online)
        .insert_resource(state)
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<SessionPeerBridge>()
        .init_resource::<PlayerCardRegistry>()
        .init_resource::<MatchFoundAlert>()
        .add_message::<KeyboardInput>()
        .add_systems(Update, poll_online);
    app
}

#[track_caller]
fn update_until(app: &mut App, mut done: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    while !done(app) {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out: {}", app.world().resource::<OnlineState>().am_status);
        app.update();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A found match rings. Its opponent leaves the room: the player is out of it as well, reads
/// that nothing was lost, and searches on.
#[test]
fn a_called_off_match_goes_back_to_the_queue() {
    let mm = matchmaker();
    let mut players = Vec::new();
    for (name, am_faction) in [("Anna", 0), ("Boris", 1)] {
        let (mut online, mut state) = (OnlineState { am_faction, ..OnlineState::default() }, player(&mm, name));
        find_match(&mut online, &mut state);
        poll_until(&mut online, &mut state, |online, state| online.queue.is_some() || state.pending_server_session.is_some());
        players.push((online, state));
    }
    let (mut foe, mut foe_state) = players.pop().unwrap();
    let (online, mut state) = players.pop().unwrap();
    state.open = false;
    let mut app = online_app(online, state);
    update_until(&mut app, |app| app.world().resource::<LobbyState>().pending_server_session.is_some());
    assert!(app.world().resource::<LobbyState>().open, "the room is part of the menu");
    assert!(app.world().resource::<MatchFoundAlert>().is_ringing());

    poll_until(&mut foe, &mut foe_state, |_, state| state.pending_server_session.is_some());
    let mut leaver = take_seat(&mut foe_state);
    let peer = take_seat(&mut app.world_mut().resource_mut::<LobbyState>());
    let mut bridge = SessionPeerBridge::default();
    bridge.attach(peer);
    app.insert_resource(bridge);
    app.update();
    assert!(app.world().resource::<SessionPeerBridge>().is_attached());

    leaver.close();
    drop(leaver);
    update_until(&mut app, |app| app.world().resource::<OnlineState>().am_notice.is_some());
    assert!(!app.world().resource::<SessionPeerBridge>().is_attached(), "the room is left");
    update_until(&mut app, |app| app.world().resource::<OnlineState>().queue.is_some());
    let online = app.world().resource::<OnlineState>();
    let (notice, good) = online.am_notice.clone().unwrap();
    assert_eq!(notice, "Match aborted (Boris left) \u{2014} returned to priority queue, 0 Elo lost");
    assert!(good && online.searching() && online.automatch_open);
    assert!(!notice.to_lowercase().contains("cooldown"));

    // The one who left reads what it cost, and is in no queue.
    poll_until(&mut foe, &mut foe_state, |online, _| online.am_notice.is_some());
    let (notice, good) = foe.am_notice.clone().unwrap();
    assert!(!good && !foe.searching() && notice.contains("Elo"), "{notice}");
}

/// Whoever walks out of the room and goes on to something else gets the bill as a notice; the
/// screen they are on by then stays.
#[test]
fn the_bill_for_a_match_left_does_not_pull_the_player_off_their_screen() {
    let mm = matchmaker();
    let mut players = Vec::new();
    for (name, am_faction) in [("Anna", 0), ("Boris", 1)] {
        let (mut online, mut state) = (OnlineState { am_faction, ..OnlineState::default() }, player(&mm, name));
        find_match(&mut online, &mut state);
        poll_until(&mut online, &mut state, |online, state| online.queue.is_some() || state.pending_server_session.is_some());
        players.push((online, state));
    }
    let (mut foe, mut foe_state) = players.pop().unwrap();
    let (online, state) = players.pop().unwrap();
    let mut app = online_app(online, state);
    update_until(&mut app, |app| app.world().resource::<LobbyState>().pending_server_session.is_some());
    poll_until(&mut foe, &mut foe_state, |_, state| state.pending_server_session.is_some());
    let _foe_seat = take_seat(&mut foe_state);
    let peer = take_seat(&mut app.world_mut().resource_mut::<LobbyState>());
    app.world_mut().resource_mut::<SessionPeerBridge>().attach(peer);
    app.update();
    assert!(app.world().resource::<OnlineState>().joining_found_match(), "in its room");

    app.world_mut().resource_mut::<SessionPeerBridge>().detach();
    app.world_mut().resource_mut::<OnlineState>().browser_open = true;
    app.update();
    assert!(!app.world().resource::<OnlineState>().joining_found_match(), "the match is behind them");
    update_until(&mut app, |app| app.world().resource::<OnlineState>().am_notice.is_some());
    let online = app.world().resource::<OnlineState>();
    assert!(online.browser_open && !online.automatch_open && !online.searching());
    assert!(online.social.friends.said().is_some_and(|line| line.contains("Elo")), "{:?}", online.social.friends.said());
}

/// The room's own line closes a moment before the queue says why. Whoever sat in the room is
/// still taken back to the War Room; whoever walked out of it is not.
#[test]
fn a_room_that_closed_before_the_news_still_leads_back_to_the_war_room() {
    use crate::lobby::session_view::{leave, sync_session_view};
    use crate::main_menu::MainMenu;
    for walks_out in [false, true] {
        let mm = matchmaker();
        let mut players = Vec::new();
        for (name, am_faction) in [("Anna", 0), ("Boris", 1)] {
            let (mut online, mut state) = (OnlineState { am_faction, ..OnlineState::default() }, player(&mm, name));
            find_match(&mut online, &mut state);
            poll_until(&mut online, &mut state, |online, state| online.queue.is_some() || state.pending_server_session.is_some());
            players.push((online, state));
        }
        let (mut foe, mut foe_state) = players.pop().unwrap();
        let (online, state) = players.pop().unwrap();
        let mut app = online_app(online, state);
        app.insert_resource(MainMenu { shown: true })
            .insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(crate::m20_replay_tests::flat_world(41)))
            .init_resource::<Time>()
            .init_resource::<crate::chat_ping::ChatState>()
            .init_resource::<crate::SimPoseInterpolation>()
            .init_resource::<crate::CorpseTracker>()
            .add_systems(
                Update,
                (sync_session_view, crate::open_lobby_server_session, crate::drive_session_peer).chain().after(poll_online),
            );
        poll_until(&mut foe, &mut foe_state, |_, state| state.pending_server_session.is_some());
        let mut boris = take_seat(&mut foe_state);
        update_until(&mut app, |app| app.world().resource::<LobbyState>().session_view.as_ref().is_some_and(|view| view.me.is_some()));

        // The queue's news waits on its line until the room is gone from the screen.
        let line = app.world_mut().resource_mut::<OnlineState>().am_client.take();
        if walks_out {
            leave(&mut app.world_mut().resource_mut::<LobbyState>());
        } else {
            boris.close();
        }
        update_until(&mut app, |app| app.world().resource::<LobbyState>().session_view.is_none());
        app.update();
        app.update();
        let online = app.world().resource::<OnlineState>();
        assert!(!online.joining_found_match() && !online.automatch_open && online.am_notice.is_none());
        assert!(app.world().resource::<MainMenu>().shown);

        app.world_mut().resource_mut::<OnlineState>().am_client = line;
        update_until(&mut app, |app| app.world().resource::<OnlineState>().am_notice.is_some());
        let online = app.world().resource::<OnlineState>();
        assert_eq!(online.automatch_open, !walks_out, "walks out: {walks_out}");
        assert_eq!(online.social.friends.said().is_some(), walks_out, "said where the player is");
        if !walks_out {
            update_until(&mut app, |app| app.world().resource::<OnlineState>().queue.is_some());
        }
    }
}

/// The queue's news reaches a player who is busy elsewhere: it is said in a notice, and no
/// window, room or request of theirs is touched. One who still waits for the match is taken back
/// to the War Room.
#[test]
fn a_called_off_match_reopens_the_war_room_only_for_whoever_waits_in_it() {
    let aborted = |requeue| DirectoryMsg::MatchAborted {
        reason: "Boris left.".into(),
        dodgers: vec!["Boris".into()],
        priority_requeue: requeue,
        room_id: String::new(),
    };
    let cfg = SessionConfig { tick_hz: 0, ..SessionConfig::default() };
    let custom = poz2_net::GameServer::bind("127.0.0.1:0", cfg, poz2_net::PrivateEloStore::in_memory()).unwrap().lobby();
    let seat = custom.seats[0].player_id;
    let found =
        FoundMatch { addr: "127.0.0.1:9".into(), room_id: "00aa".into(), rated: true, seated: false };
    type Place<'a> = Box<dyn Fn(&mut OnlineState, &mut LobbyState) + 'a>;
    let elsewhere: Vec<(&str, Place)> = vec![
        ("custom lobby", Box::new(|_, _| ())),
        ("match browser", Box::new(|online, _| online.browser_open = true)),
        ("ladder", Box::new(|online, _| online.social.open = Some(crate::party_and_ladder::Sheet::Ladder))),
        ("custom room", Box::new(|_, lobby| super::super::session_view::project(lobby, &custom, Some(seat)))),
        ("hosting", Box::new(|_, lobby| {
            lobby.host_bind_addr = "127.0.0.1:0".into();
            super::super::host_match(lobby);
        })),
        ("joining a friend", Box::new(|online, lobby| {
            online.found_session = Some(found.clone());
            // On the same server, whose rooms all have its address.
            request_session(lobby, found.addr.clone(), None, false, Some("00bb".into()));
        })),
        ("in a match", Box::new(|_, lobby| {
            // The lobby keeps the room's view while the match is played.
            let session = poz2_net::SessionLobby { is_automatch: true, ..custom.clone() };
            super::super::session_view::project(lobby, &session, Some(seat));
            lobby.open = false;
        })),
    ];
    for requeue in [false, true] {
        for (place, go) in &elsewhere {
            let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
            state.open = true;
            let mut online = OnlineState::default();
            go(&mut online, &mut state);
            let mut app = online_app(online, state);
            app.update();
            let screen = |app: &App| {
                let (online, state) = (app.world().resource::<OnlineState>(), app.world().resource::<LobbyState>());
                let sheets = (online.automatch_open, online.browser_open, online.social.open);
                let request = state.pending_server_session.clone();
                let hosting = matches!(state.net, super::super::NetMode::Host(_));
                (sheets, state.open, request, hosting, state.session_view.is_some(), state.status_text.clone())
            };
            let before = screen(&app);
            app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
                apply_mm_message(&mut online, &mut world.resource_mut::<LobbyState>(), aborted(requeue));
            });
            assert!(!app.world().resource::<OnlineState>().room_called_off, "{place}: the room is somebody else's");
            app.update();
            assert_eq!(screen(&app), before, "{place}, back in the queue: {requeue}");
            let online = app.world().resource::<OnlineState>();
            assert!(online.social.friends.said().is_some_and(|line| line.contains("Match aborted")), "{place}");
            assert_eq!(online.am_notice.as_ref().map(|(_, good)| *good), Some(requeue), "{place}");
        }
    }

    let waiting: [(&str, Place); 2] = [
        ("on the way", Box::new(|online, lobby| {
            online.found_session = Some(found.clone());
            request_session(lobby, found.addr.clone(), None, false, Some(found.room_id.clone()));
        })),
        ("in the room", Box::new(|_, lobby| {
            let session = poz2_net::SessionLobby { is_automatch: true, ..custom.clone() };
            super::super::session_view::project(lobby, &session, Some(seat));
        })),
    ];
    for (place, go) in &waiting {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.open = true;
        let mut online = OnlineState::default();
        go(&mut online, &mut state);
        apply_mm_message(&mut online, &mut state, aborted(true));
        assert!(online.automatch_open && online.room_called_off && !online.joining_found_match(), "{place}");
        assert!(state.pending_server_session.is_none() && online.social.friends.said().is_none(), "{place}");
    }
}

/// A search begun since goes on when the bill for the last match comes in.
#[test]
fn late_news_of_an_older_match_does_not_end_a_new_search() {
    let (mut online, mut state) = (OnlineState::default(), LobbyState::new(Vec::new(), "maps/test.sgb", true));
    online.am_since = Some(Instant::now());
    let bill = DirectoryMsg::MatchAborted {
        reason: "You left.".into(),
        dodgers: Vec::new(),
        priority_requeue: false,
        room_id: String::new(),
    };
    apply_mm_message(&mut online, &mut state, bill);
    assert!(online.searching() && online.am_notice.is_some());
}

/// The queue's call into room `room_id` of the server at `port`.
fn match_found(port: u16, room_id: &str, rated: bool) -> DirectoryMsg {
    DirectoryMsg::MatchFound {
        room_id: room_id.into(),
        mode: TeamSize::OneVOne,
        map: "2p_test".into(),
        port,
        team: 0,
        roster: [vec![("Anna".into(), "soviet".into())], vec![("Boris".into(), "okw".into())]],
        team_elo: [1000.0; 2],
        rated,
    }
}

/// The player has been matched again when the news of a match before comes in: they stay in the
/// new one, or the news would make a dodger of them.
#[test]
fn news_of_an_older_match_does_not_pull_the_player_out_of_the_new_one() {
    let news = |room_id: &str| DirectoryMsg::MatchAborted {
        reason: "Nobody reached the match's room.".into(),
        dodgers: Vec::new(),
        priority_requeue: false,
        room_id: room_id.into(),
    };
    let cfg = SessionConfig { tick_hz: 0, ..SessionConfig::default() };
    let room = poz2_net::GameServer::bind("127.0.0.1:0", cfg, poz2_net::PrivateEloStore::in_memory()).unwrap().lobby();
    let id = poz2_net::room_id_of(room.session_id);
    for inside in [false, true] {
        let (mut online, mut state) = (OnlineState::default(), LobbyState::new(Vec::new(), "maps/test.sgb", true));
        apply_mm_message(&mut online, &mut state, match_found(9, &id, true));
        if inside {
            state.pending_server_session = None;
            let session = poz2_net::SessionLobby { is_automatch: true, ..room.clone() };
            super::super::session_view::project(&mut state, &session, Some(session.seats[0].player_id));
        }
        apply_mm_message(&mut online, &mut state, news("00aa"));
        assert!(online.joining_found_match() && !online.room_called_off && !online.automatch_open, "inside: {inside}");
        assert_eq!(state.pending_server_session.is_some(), !inside);
        assert!(online.social.friends.said().is_some(), "it is said all the same");
        apply_mm_message(&mut online, &mut state, news(&id));
        assert!(!online.joining_found_match() && online.room_called_off && online.automatch_open, "inside: {inside}");
    }
}

/// Only the server knows what a search for players and the AI has found.
#[test]
fn the_warning_about_elo_follows_the_server() {
    use crate::lobby::leave_prompt::{LeaveRisk, leave_risk};
    let (mut online, mut state) = (OnlineState::default(), LobbyState::new(Vec::new(), "maps/test.sgb", true));
    for rated in [true, false] {
        // A search for players that takes the AI if nobody comes.
        (online.am_also_ai, online.searching_vs_ai) = (true, false);
        apply_mm_message(&mut online, &mut state, match_found(9, "00aa", rated));
        assert_eq!(leave_risk(Some(&state), Some(&online), None), Some(LeaveRisk::Room { rated }));
    }
}

/// The port of the match is shut, or its room does not let the player in. They are back in the
/// War Room at once and read why, also when the server gives the match up a minute later.
#[test]
fn a_match_that_cannot_be_reached_reopens_the_war_room_with_the_reason() {
    use crate::lobby::session_view::sync_session_view;
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum At {
        Menu,
        Browser,
        CustomRoom,
    }
    let shut = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let hub = poz2_net::SessionHub::bind("127.0.0.1:0").unwrap();
    let cfg = SessionConfig { tick_hz: 0, ..SessionConfig::default() };
    let custom = hub.open(cfg, poz2_net::PrivateEloStore::in_memory()).unwrap();
    let open = hub.local_addr().port();
    for (port, why, at) in [
        (shut, "Could not connect to", At::Menu),
        (open, "room closed", At::Menu),
        (open, "room closed", At::Browser),
        (shut, "Could not connect to", At::CustomRoom),
    ] {
        let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        state.open = true;
        let online = OnlineState { matchmaker: "127.0.0.1:9".into(), ..OnlineState::default() };
        let mut app = online_app(online, state);
        app.insert_resource(crate::main_menu::MainMenu { shown: false })
            .insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(crate::m20_replay_tests::flat_world(41)))
            .init_resource::<Time>()
            .init_resource::<crate::chat_ping::ChatState>()
            .init_resource::<crate::SimPoseInterpolation>()
            .init_resource::<crate::CorpseTracker>()
            .add_systems(
                Update,
                (sync_session_view, crate::open_lobby_server_session, crate::drive_session_peer).chain().after(poll_online),
            );
        if at == At::CustomRoom {
            let peer = GamePeer::connect(&custom.local_addr().to_string(), PeerConfig::default()).unwrap();
            app.world_mut().resource_mut::<SessionPeerBridge>().attach(peer);
            update_until(&mut app, |app| app.world().resource::<LobbyState>().session_view.is_some());
        }
        let tell = |app: &mut App, msg| {
            app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
                apply_mm_message(&mut online, &mut world.resource_mut::<LobbyState>(), msg);
            });
        };
        tell(&mut app, match_found(port, "00aa", true));
        let mut online = app.world_mut().resource_mut::<OnlineState>();
        assert!(!online.automatch_open && online.joining_found_match());
        online.browser_open = at == At::Browser;
        update_until(&mut app, |app| app.world().resource::<OnlineState>().am_notice.is_some());
        app.update();
        let online = app.world().resource::<OnlineState>();
        assert!(!online.joining_found_match() && !online.searching());
        assert_eq!(online.automatch_open, at == At::Menu, "a player who is elsewhere is not pulled away: {at:?}");
        assert_eq!(online.social.friends.said().is_some(), at != At::Menu);
        assert_eq!(app.world().resource::<LobbyState>().session_view.is_some(), at == At::CustomRoom);
        let (notice, good) = online.am_notice.clone().unwrap();
        assert!(!good && notice.starts_with("Could not join your match.") && notice.contains(why), "{notice}");

        let given_up = DirectoryMsg::MatchAborted {
            reason: "Nobody reached the match's room. No Elo was lost.".into(),
            dodgers: Vec::new(),
            priority_requeue: false,
            room_id: "00aa".into(),
        };
        tell(&mut app, given_up);
        let online = app.world().resource::<OnlineState>();
        let (both, _) = online.am_notice.clone().unwrap();
        assert!(both.starts_with(&notice) && both.contains("No Elo was lost"), "{both}");
        assert_eq!(online.automatch_open, at == At::Menu);
    }
}

/// The server sends a queue status every second, also one that crosses a Cancel.
#[test]
fn a_cancel_after_an_aborted_match_ends_the_search() {
    let mm = matchmaker();
    let (mut online, mut state) = (OnlineState::default(), lobby(&mm, "Anna"));
    let queued = || {
        DirectoryMsg::Queued(QueueStatus {
            mode: TeamSize::OneVOne,
            faction: "soviet".into(),
            position: 1,
            queued: 1,
            waited_ms: 0,
            search_range: 100.0,
        })
    };
    let aborted =
        || DirectoryMsg::MatchAborted {
            reason: String::new(),
            dodgers: vec!["Boris".into()],
            priority_requeue: true,
            room_id: String::new(),
        };
    apply_mm_message(&mut online, &mut state, aborted());
    apply_mm_message(&mut online, &mut state, queued());
    assert!(online.searching() && online.am_notice.is_some());
    apply_mm_message(&mut online, &mut state, aborted());
    cancel_match(&mut online);
    apply_mm_message(&mut online, &mut state, queued());
    assert!(!online.searching() && online.am_notice.is_none());
}

/// A click opens the card at once with what the row says; a player the server has no card of
/// keeps it, and an answer that comes after the card was closed does not open it again.
#[test]
fn a_ladder_player_opens_with_their_card_or_their_row() {
    let mm = matchmaker();
    let (mut online, mut state) = (OnlineState::default(), lobby(&mm, "Anna"));
    let row = |name: &str| LadderStanding {
        position: 1,
        name: name.into(),
        faction: "german".into(),
        mode: TeamSize::OneVOne,
        elo: 1500.0,
        rank: 12,
        wins: 3,
        losses: 1,
        streak: 2,
    };
    request_ladder(&mut online, &mut state);
    look_up_card(&mut online, &state, &row("Boris"));
    let mut app = online_app(online, state);
    app.update();
    let opened = |app: &App| app.world().resource::<PlayerCardRegistry>().inspected_player.clone();
    assert_eq!(opened(&app).as_deref(), Some("Boris"), "without waiting for the server");
    update_until(&mut app, |app| app.world().resource::<OnlineState>().cards_asked.is_empty());
    app.update();
    let registry = app.world().resource::<PlayerCardRegistry>();
    let card = registry.inspected_card().unwrap();
    assert_eq!((card.name.as_str(), card.faction.as_str()), ("Boris", "german"));
    app.world_mut().resource_mut::<PlayerCardRegistry>().inspected_player = None;
    app.world_mut().resource_mut::<OnlineState>().card_news = Some(PlayerCardView { rank: 13, ..PlayerCardView::new("boris", "", 0) });
    app.update();
    assert_eq!(opened(&app), None);
    app.world_mut().resource_mut::<PlayerCardRegistry>().inspected_player = Some("Boris".into());
    let registry = app.world().resource::<PlayerCardRegistry>();
    let card = registry.inspected_card().unwrap();
    assert_eq!((card.rank, card.faction.as_str()), (13, "german"), "learned in place");
}

#[test]
fn the_link_page_opens_with_the_key_and_the_name() {
    let mm = matchmaker();
    let mut state = player(&mm, "Anna & Co");
    let key = state.pubkey_hex().unwrap();
    let mut opened = None;
    let note = link_steam(&state, Some("https://poz2.example.org"), |url| {
        opened = Some(url.to_string());
        Ok(())
    });
    let opened = opened.unwrap();
    let proof = opened.strip_prefix(&format!("https://poz2.example.org/link?pubkey={key}&name=Anna%20%26%20Co&ts=")).unwrap();
    let (ts, sig) = proof.split_once("&sig=").unwrap();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    assert_eq!(poz2_version::verify_link_proof(&key, ts.parse().unwrap(), sig, now), Ok(()), "signed just now: {opened}");
    assert!(note.contains("browser"), "{note}");

    let never = |_: &str| -> std::io::Result<()> { panic!("nothing to open") };
    assert!(link_steam(&state, None, never).contains("No community site"));
    state.identity = None;
    assert!(link_steam(&state, Some("https://poz2.example.org"), never).contains("player key"));
    let failed = link_steam(&player(&mm, "Anna"), Some("https://poz2.example.org"), |_| {
        Err(std::io::Error::other("no display"))
    });
    assert!(failed.contains("no display"), "{failed}");
}

/// The panel in its fullest states, at every window size.
#[test]
fn the_automatch_panel_fits_every_window() {
    use crate::party_and_ladder::tests::{SIZES, check_layout, settle};
    use crate::ui_chrome_tests::ui_app;
    let mm = matchmaker();
    for (w, h) in SIZES {
        let mut app = ui_app(w, h);
        let mut online = OnlineState::default();
        stage_automatch_demo(&mut online);
        online.am_mode = TeamSize::FourVFour;
        online.auth.finished(AuthState::Verified { steam_linked: true, global_elo: 1480.0 });
        online.my_card =
            Some(PlayerCard { verified: true, steam_linked: true, global_elo: 1480.0, coh2_imported_rank: Some(12), ..PlayerCard::default() });
        app.insert_resource(player(&mm, "Oberstleutnant Wolfgang Longname")).insert_resource(online);
        app.add_systems(Startup, |mut commands: Commands| {
            let node = Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
            commands.spawn(node).with_children(spawn_online_modals);
        });
        app.add_systems(
            Update,
            (
                sync_online_ui,
                crate::lobby::war_room::dress_war_room,
                crate::lobby::war_room::size_left_rail,
                crate::party_and_ladder::sync_sheets,
                crate::lobby::friends_ui::sync_friends,
                crate::lobby::fit_lobby_button_labels,
            )
                .chain(),
        );
        settle(&mut app);
        let who = "Oberstleutnant Wolfgang Longname, Oberstleutnant Wolfgang Longname";
        let called_off = format!("Match aborted ({who} left) \u{2014} returned to priority queue, 0 Elo lost");
        let addr = "a-long-server-name.example.org:7477";
        let unreachable = format!(
            "Could not join your match. Could not connect to {addr}: connection timed out\n\
             Nobody reached the match's room: the server's port may be shut. No Elo was lost."
        );
        for (vs_ai, notice) in [(false, None), (true, None), (true, Some(&called_off)), (true, Some(&unreachable))] {
            let mut online = app.world_mut().resource_mut::<OnlineState>();
            (online.am_vs_ai, online.searching_vs_ai) = (vs_ai, vs_ai);
            online.am_notice = notice.map(|line| (line.clone(), true));
            let notice = notice.is_some();
            online.link_note =
                if notice { "No community site is set up: update.json beside the game names it.".into() } else { String::new() };
            check_layout(&mut app, &format!("{w}x{h} automatch, AI {vs_ai}, notice {notice}"));
        }
    }
}

/// The bright middle seam of a steel plate shows through text as a white stripe: the frame stays,
/// everything is written on a dark slate in it.
#[test]
fn no_steel_plate_lies_behind_the_custom_matches() {
    use crate::party_and_ladder::tests::{SIZES, check_layout};
    use crate::ui_chrome::{Chrome, ChromePaint, NoChrome, Plate};
    use crate::ui_chrome_tests::{rect_of, ui_app, with};
    let mm = matchmaker();
    for (w, h) in SIZES {
        let mut app = ui_app(w, h);
        let mut online = OnlineState::default();
        stage_browser_demo(&mut online);
        app.insert_resource(player(&mm, "Anna")).insert_resource(online);
        app.add_systems(Startup, |mut commands: Commands| {
            let node = Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
            commands.spawn(node).with_children(spawn_online_modals);
        });
        app.add_systems(Update, (sync_online_ui, crate::lobby::fit_lobby_button_labels).chain());
        check_layout(&mut app, &format!("{w}x{h} Custom Matches"));
        let world_has = |app: &App, e| app.world().get::<OnlineSlate>(e).is_some();
        let slate = with::<OnlineSlate>(&mut app)
            .into_iter()
            .find(|e| rect_of(app.world(), *e).is_some_and(|r| r.width() > 0.0))
            .expect("the open window has its slate");
        let frame = app.world().get::<ChildOf>(slate).unwrap().parent();
        assert_eq!(app.world().get::<Chrome>(frame), Some(&Chrome::Plate(Plate::Window)), "the riveted frame");
        let rect = |e| rect_of(app.world(), e).expect("on screen");
        let (outer, sheet) = (rect(frame), rect(slate));
        for gap in [sheet.min - outer.min, outer.max - sheet.max] {
            assert!(gap.min_element() >= ONLINE_FRAME_PX - 0.5, "{w}x{h}: the frame shows on every side: {gap}");
        }
        assert!(app.world().get::<NoChrome>(slate).is_some() && app.world().get::<ImageNode>(slate).is_none());
        let fill = app.world().get::<BackgroundColor>(slate).unwrap().0.to_srgba();
        assert!(fill.red.max(fill.green).max(fill.blue) < 0.1 && fill.alpha > 0.95, "{fill:?}");
        let mut written = 0;
        for text in with::<Text>(&mut app) {
            if rect_of(app.world(), text).is_none() {
                continue;
            }
            let mut up = app.world().get::<ChildOf>(text).map(|p| p.parent());
            while let Some(e) = up.filter(|e| !world_has(&app, *e)) {
                let plate = app.world().get::<ChromePaint>(e).and_then(|p| p.plate);
                assert!(!matches!(plate, Some(Plate::Window | Plate::Panel)), "{w}x{h}: {plate:?} behind the text");
                up = app.world().get::<ChildOf>(e).map(|p| p.parent());
            }
            written += usize::from(up.is_some());
        }
        assert!(written > 20, "{written}");
    }
}

/// A room code still being looked up when the queue finds a match is not wanted any more: what it
/// leads to would take the player out of the match, and the match would count them as its dodger.
#[test]
fn a_found_match_calls_off_the_room_code_being_looked_up() {
    let (mut online, mut state) = (OnlineState::default(), LobbyState::new(Vec::new(), "maps/test.sgb", true));
    online.p2p_network = P2pNetwork::Loopback;
    state.join_addr = ServerRoomCode { addr: "127.0.0.1:1".into(), session_id: 7 }.encode().unwrap();
    join_p2p(&mut online, &mut state, || None);
    assert!(online.p2p_busy());
    apply_mm_message(&mut online, &mut state, match_found(9, "00aa", true));
    assert!(!online.p2p_busy() && online.p2p_status.is_empty(), "{}", online.p2p_status);
    std::thread::sleep(Duration::from_millis(100));
    poll_p2p(&mut online, &mut state);
    assert_eq!(state.pending_server_session.unwrap().room_id.as_deref(), Some("00aa"));
}
