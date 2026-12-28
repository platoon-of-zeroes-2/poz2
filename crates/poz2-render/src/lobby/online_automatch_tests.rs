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
    let launch = crate::session_launch_request(room, me, &state);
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
        .add_event::<KeyboardInput>()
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
        || DirectoryMsg::MatchAborted { reason: String::new(), dodgers: vec!["Boris".into()], priority_requeue: true };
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
                crate::party_and_ladder::sync_sheets,
                crate::lobby::friends_ui::sync_friends,
                crate::lobby::fit_lobby_button_labels,
            )
                .chain(),
        );
        settle(&mut app);
        for (vs_ai, notice) in [(false, false), (true, false), (true, true)] {
            let mut online = app.world_mut().resource_mut::<OnlineState>();
            (online.am_vs_ai, online.searching_vs_ai) = (vs_ai, vs_ai);
            online.am_notice = notice.then(|| {
                let who = "Oberstleutnant Wolfgang Longname, Oberstleutnant Wolfgang Longname";
                (format!("Match aborted ({who} left) \u{2014} returned to priority queue, 0 Elo lost"), true)
            });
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
        let frame = app.world().get::<Parent>(slate).unwrap().get();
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
            let mut up = app.world().get::<Parent>(text).map(|p| p.get());
            while let Some(e) = up.filter(|e| !world_has(&app, *e)) {
                let plate = app.world().get::<ChromePaint>(e).and_then(|p| p.plate);
                assert!(!matches!(plate, Some(Plate::Window | Plate::Panel)), "{w}x{h}: {plate:?} behind the text");
                up = app.world().get::<Parent>(e).map(|p| p.get());
            }
            written += usize::from(up.is_some());
        }
        assert!(written > 20, "{written}");
    }
}
