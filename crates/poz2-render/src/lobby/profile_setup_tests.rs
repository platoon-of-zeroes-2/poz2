use std::io::{Read, Write};

use super::super::online::link_steam;
use super::super::{NAME_CHARS, UserProfileStore, commit_text_edit, fit_lobby_button_labels, nonce};
use super::*;
use crate::party_and_ladder::tests::{SIZES, check_layout, settle};
use crate::ui_button::{Button, Interaction};
use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, shown, spawn_screen, ui_app, with};

/// As long as a name gets.
const LONG: &str = "Oberstleutnant Wolfgang Longname";

fn state() -> LobbyState {
    LobbyState::new(Vec::new(), "maps/test.sgb", true)
}

fn seat_name(state: &LobbyState) -> String {
    match &state.lobby.slots[local_slot_index(state)].controller {
        SlotController::Human { name, .. } => name.clone(),
        other => panic!("{other:?}"),
    }
}

fn linked(display: &str, steam: &str) -> LinkStatus {
    LinkStatus {
        steam_linked: true,
        display_name: Some(display.into()),
        steam_name: Some(steam.into()),
        coh2_imported_rank: Some(14),
        account_key: None,
    }
}

#[test]
fn the_name_is_kept_in_the_profile_file_and_old_files_still_load() {
    let path = std::env::temp_dir().join(format!("poz2-player-name-{}-{}.json", std::process::id(), nonce()));
    let mut first = state();
    first.use_profile_file(Some(path.clone()));
    assert!(first.wants_profile_setup());
    assert!(!first.set_player_name("  \t "), "a blank name is no name");
    assert_eq!(first.player_name, DEFAULT_PLAYER_NAME);
    assert!(first.set_player_name("  Anna   Schmidt "));
    first.dismiss_profile_setup();
    assert_eq!((first.player_name.as_str(), seat_name(&first).as_str()), ("Anna Schmidt", "Anna Schmidt"));

    let mut again = state();
    again.use_profile_file(Some(path.clone()));
    assert_eq!((again.player_name.as_str(), seat_name(&again).as_str()), ("Anna Schmidt", "Anna Schmidt"));
    assert!(again.profiles.profile_setup_dismissed && !again.wants_profile_setup());

    // A file from before v0.94 has neither field.
    let mut old: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let fields = old.as_object_mut().unwrap();
    assert!(fields.remove("player_name").is_some() && fields.remove("profile_setup_dismissed").is_some());
    std::fs::write(&path, old.to_string()).unwrap();
    let store = UserProfileStore::load_from(&path);
    assert_eq!((store.player_name, store.profile_setup_dismissed), (None, false));
    let _ = std::fs::remove_file(&path);
}

/// The site then calls the player by their Steam name.
#[test]
fn a_player_without_a_name_links_without_one() {
    let mut state = state();
    state.identity = Some(std::sync::Arc::new(poz2_net::PlayerIdentity::generate().unwrap()));
    let open = |state: &LobbyState| {
        let mut opened = String::new();
        link_steam(state, Some("https://poz2.example.org"), |url| {
            opened = url.to_string();
            Ok(())
        });
        opened
    };
    let unnamed = open(&state);
    assert!(!unnamed.contains(DEFAULT_PLAYER_NAME) && !unnamed.contains("name="), "{unnamed}");
    assert!(unnamed.contains("&ts=") && unnamed.contains("&sig="), "it is signed all the same: {unnamed}");
    state.set_player_name("Anna");
    assert!(open(&state).contains("&name=Anna&ts="));
}

#[test]
fn a_linked_account_names_the_player_who_has_no_name() {
    let adopt = |mut state: LobbyState, status: LinkStatus| {
        let mut online = OnlineState::default();
        online.link_note = "The link page is open".into();
        link_answer(&mut online, &mut state, status);
        (state.player_name.clone(), link_line(&online, &state).0)
    };
    assert_eq!(adopt(state(), linked("Anna", "anna_94")), ("Anna".into(), "\u{2605} Verified  |  Steam linked  |  CoH2 Rank 14".into()));
    assert_eq!(adopt(state(), linked("Commander", "anna_94")).0, "anna_94");
    assert_eq!(adopt(state(), linked(" ", "commander")).0, DEFAULT_PLAYER_NAME);
    let not_yet = LinkStatus { steam_linked: false, ..linked("Anna", "anna_94") };
    assert_eq!(adopt(state(), not_yet), (DEFAULT_PLAYER_NAME.into(), "The link page is open".into()));
    let mut named = state();
    named.set_player_name("Boris");
    assert_eq!(adopt(named, linked("Anna", "anna_94")).0, "Boris", "a chosen name stays");

    // The open field shows the name, unless the player is already typing one.
    for (typed, want) in [("", "Anna"), ("Bor", "Bor")] {
        let mut state = state();
        state.type_name();
        state.text_buffer = typed.into();
        link_answer(&mut OnlineState::default(), &mut state, linked("Anna", ""));
        assert_eq!(state.text_buffer, want);
    }
}

/// The account's name is not the player's own pick: it follows the account, and a name typed in
/// the Options window ends that for good.
#[test]
fn the_steam_name_is_worn_until_the_player_types_one() {
    let path = std::env::temp_dir().join(format!("poz2-steam-name-{}-{}.json", std::process::id(), nonce()));
    let mut player = state();
    player.use_profile_file(Some(path.clone()));
    let mut online = OnlineState::default();
    link_answer(&mut online, &mut player, linked("", "anna_94"));
    assert_eq!((player.player_name.as_str(), seat_name(&player).as_str()), ("anna_94", "anna_94"));
    assert!(player.profiles.player_name.is_none() && !player.wants_profile_setup());

    let mut again = state();
    again.use_profile_file(Some(path.clone()));
    assert_eq!(again.player_name, "anna_94", "also before the site answers the next time");
    // Opening and closing the field is no choice.
    again.type_name();
    commit_text_edit(&mut again);
    link_answer(&mut online, &mut again, linked("", "anna_95"));
    assert_eq!(again.player_name, "anna_95", "the account was renamed");

    again.type_name();
    again.text_buffer = "Boris".into();
    commit_text_edit(&mut again);
    link_answer(&mut online, &mut again, linked("", "anna_96"));
    assert_eq!(again.player_name, "Boris");
    let mut last = state();
    last.use_profile_file(Some(path.clone()));
    assert_eq!(last.player_name, "Boris");
    let _ = std::fs::remove_file(&path);

    // Not in the middle of a match.
    let mut playing = state();
    playing.open = false;
    link_answer(&mut online, &mut playing, linked("", "anna_94"));
    assert_eq!(playing.player_name, DEFAULT_PLAYER_NAME);
}

/// An account linked on the website shows without anybody pressing *Link Steam* here.
#[test]
fn the_menu_asks_the_site_about_the_account_by_itself() {
    let (origin, asked) = crate::site_ladder::tests::site(|path| match path.starts_with("/api/identity/status?") {
        true => r#"{"linked":true,"verified":true,"steam_linked":true,"steam_name":"anna_94","coh2_imported_rank":14}"#,
        false => "{}",
    });
    let mut app = setup_app(1920.0, 1080.0);
    let mut lobby = app.world_mut().resource_mut::<LobbyState>();
    lobby.identity = Some(std::sync::Arc::new(poz2_net::PlayerIdentity::generate().unwrap()));
    app.world_mut().resource_mut::<OnlineState>().site.origin = Some(origin);
    app.world_mut().resource_mut::<ProfileSetup>().ask_again = None;
    let start = Instant::now();
    while !app.world().resource::<OnlineState>().verified() {
        assert!(start.elapsed() < Duration::from_secs(20), "the site was not asked");
        std::thread::sleep(Duration::from_millis(5));
        app.update();
    }
    assert_eq!(app.world().resource::<LobbyState>().player_name, "anna_94");
    for _ in 0..5 {
        app.update();
    }
    let status = asked.lock().unwrap().iter().filter(|p| p.contains("identity/status")).count();
    assert_eq!(status, 1, "not again at once");
}

#[test]
fn the_link_is_asked_for_until_it_stands() {
    let site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", site.local_addr().unwrap());
    let asked = std::thread::spawn(move || {
        let mut paths = Vec::new();
        for body in [r#"{"linked":false}"#, r#"{"steam_linked":true,"steam_name":"anna_94","verified":true}"#] {
            let (mut peer, _) = site.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0; 1];
            while !head.ends_with(b"\r\n\r\n") && peer.read(&mut byte).unwrap() == 1 {
                head.push(byte[0]);
            }
            paths.push(String::from_utf8_lossy(&head).lines().next().unwrap().to_string());
            let len = body.len();
            write!(peer, "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n{body}").unwrap();
        }
        paths
    });
    let mut watch = LinkWatch::new(&origin, "ab12", ASK_FOR);
    let answer = |watch: &mut LinkWatch, now: Instant| {
        let start = Instant::now();
        loop {
            if let (Some(status), more) = watch.poll(now) {
                return (status, more);
            }
            assert!(start.elapsed() < Duration::from_secs(20), "no answer");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let now = Instant::now();
    assert_eq!(answer(&mut watch, now), (LinkStatus::default(), true));
    assert_eq!(watch.poll(now), (None, true));
    assert!(watch.answer.is_none(), "not again at once");
    let (status, more) = answer(&mut watch, now + ASK_EVERY);
    assert!(status.steam_linked && !more);
    assert_eq!(status.name(), Some("anna_94"));
    let paths = asked.join().unwrap();
    assert!(paths.iter().all(|p| p.starts_with("GET /api/identity/status?pubkey=ab12 ")), "{paths:?}");
}

fn setup_app(w: f32, h: f32) -> App {
    let mut app = ui_app(w, h);
    app.insert_resource(state())
        .insert_resource(MainMenu { shown: true })
        .init_resource::<OnlineState>()
        .init_resource::<ProfileSetup>()
        .add_systems(Startup, spawn_profile_setup)
        .add_systems(Update, (drive_profile_setup, sync_profile_ui, fit_lobby_button_labels).chain());
    settle(&mut app);
    app
}

fn click(app: &mut App, kind: ProfileButton) {
    let found = with::<ProfileButton>(app).into_iter().find(|e| app.world().get::<ProfileButton>(*e) == Some(&kind));
    let found = found.expect("the button");
    app.world_mut().entity_mut(found).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    app.world_mut().entity_mut(found).insert(Interaction::None);
    settle(app);
}

fn popup_shown(app: &mut App) -> bool {
    let root = with::<ProfileSetupRoot>(app)[0];
    app.world().get::<Node>(root).unwrap().display == Display::Flex
}

fn label(app: &mut App, kind: ProfileText) -> String {
    let world = app.world_mut();
    world.query::<(&ProfileText, &Text)>().iter(world).find(|(k, _)| **k == kind).unwrap().1.0.clone()
}

#[test]
fn the_first_visit_to_the_menu_asks_for_a_name() {
    let mut app = setup_app(1920.0, 1080.0);
    assert!(popup_shown(&mut app));
    let lobby = app.world().resource::<LobbyState>();
    assert!(lobby.typing_name() && lobby.text_buffer.is_empty(), "the field is ready for typing");
    click(&mut app, ProfileButton::Save);
    assert!(popup_shown(&mut app), "no name, no saving");
    assert!(label(&mut app, ProfileText::Note).contains("Later"));
    app.world_mut().resource_mut::<LobbyState>().text_buffer = "Anna".into();
    settle(&mut app);
    assert_eq!((label(&mut app, ProfileText::Name), label(&mut app, ProfileText::Note)), ("Anna_".into(), "".into()));
    click(&mut app, ProfileButton::Save);
    assert!(!popup_shown(&mut app));
    let lobby = app.world().resource::<LobbyState>();
    assert_eq!((lobby.player_name.as_str(), lobby.text_edit), ("Anna", None));
    assert!(lobby.profiles.profile_setup_dismissed);

    // Enter in the field, then Save.
    let mut app = setup_app(1920.0, 1080.0);
    let mut lobby = app.world_mut().resource_mut::<LobbyState>();
    lobby.text_buffer = "Boris".into();
    commit_text_edit(&mut lobby);
    settle(&mut app);
    assert!(popup_shown(&mut app), "there is still the Steam link to look at");
    click(&mut app, ProfileButton::Save);
    assert!(!popup_shown(&mut app));

    // Later keeps the default name and is not asked again.
    let mut app = setup_app(1920.0, 1080.0);
    click(&mut app, ProfileButton::Later);
    assert!(!popup_shown(&mut app));
    let lobby = app.world().resource::<LobbyState>();
    assert!(lobby.has_default_name() && lobby.profiles.profile_setup_dismissed && lobby.text_edit.is_none());

    // Not over a match, nor for a player with a name.
    let mut app = ui_app(1920.0, 1080.0);
    let mut named = state();
    named.set_player_name("Anna");
    app.insert_resource(named).insert_resource(MainMenu { shown: true });
    app.init_resource::<OnlineState>().init_resource::<ProfileSetup>();
    app.add_systems(Update, drive_profile_setup);
    settle(&mut app);
    assert!(!app.world().resource::<ProfileSetup>().open);
    app.insert_resource(state());
    app.world_mut().resource_mut::<LobbyState>().open = false;
    settle(&mut app);
    assert!(!app.world().resource::<ProfileSetup>().open);
}

#[test]
fn the_popup_fits_every_window() {
    assert_eq!(LONG.len(), NAME_CHARS);
    for (w, h) in SIZES {
        let mut app = setup_app(w, h);
        assert!(popup_shown(&mut app));
        for (name, note) in [("", ""), (LONG, "Could not open the browser (no such program). The page is https://poz2.example.org/link")] {
            app.world_mut().resource_mut::<LobbyState>().text_buffer = name.into();
            app.world_mut().resource_mut::<OnlineState>().link_note = note.into();
            app.world_mut().resource_mut::<ProfileSetup>().note = "Type a name first, or choose Later.";
            check_layout(&mut app, &format!("{w}x{h} profile setup '{name}'"));
        }
    }
}

#[test]
fn the_options_window_edits_the_name_and_shows_the_link() {
    use crate::gui::{OptionsModalRoot, spawn_options_modal};
    for (w, h) in SIZES {
        let mut app = ui_app(w, h);
        let mut lobby = state();
        lobby.set_player_name(LONG);
        app.insert_resource(lobby)
            .insert_resource(MainMenu { shown: true })
            .insert_resource(OptionsModalState { open: true, tab: super::super::OptionsTab::Profile, ..default() })
            .init_resource::<OnlineState>()
            .init_resource::<ProfileSetup>()
            .add_systems(Update, (drive_profile_setup, sync_profile_ui, fit_lobby_button_labels).chain());
        spawn_screen(&mut app, |commands, _| spawn_options_modal(commands, &crate::lobby::GameOptions::default()));
        let root = with::<OptionsModalRoot>(&mut app)[0];
        app.world_mut().get_mut::<Node>(root).unwrap().display = Display::Flex;
        for page in with::<crate::gui::OptionsPage>(&mut app) {
            let on = app.world().get::<crate::gui::OptionsPage>(page).unwrap().0 == super::super::OptionsTab::Profile;
            app.world_mut().get_mut::<Node>(page).unwrap().display = if on { Display::Flex } else { Display::None };
        }
        settle(&mut app);
        assert!(!label(&mut app, ProfileText::Link).is_empty(), "the status shows");
        for status in [LinkStatus::default(), linked("Anna", "anna_94")] {
            app.world_mut().resource_mut::<OnlineState>().link_status = Some(status);
            settle(&mut app);
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
            assert_eq!(flat_boxes(&mut app), Vec::<String>::new(), "{w}x{h}");
            let k = 1.0 / app.world().resource::<UiScale>().0;
            let screen = Rect::new(0.0, 0.0, w * k, h * k);
            let mut boxes: Vec<Rect> = Vec::new();
            for e in with::<Button>(&mut app) {
                let Some(rect) = rect_of(app.world(), e).filter(|_| shown(app.world(), e)) else { continue };
                assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h}: {rect:?} off screen");
                assert!(boxes.iter().all(|b| !overlap(rect, *b)), "{w}x{h}: {rect:?} covered");
                boxes.push(rect);
            }
        }

        click(&mut app, ProfileButton::Name);
        let mut lobby = app.world_mut().resource_mut::<LobbyState>();
        assert!(lobby.typing_name());
        assert_eq!(lobby.text_buffer, LONG, "the old name is there to edit");
        lobby.text_buffer = "Anna".into();
        app.world_mut().resource_mut::<OptionsModalState>().open = false;
        settle(&mut app);
        let lobby = app.world().resource::<LobbyState>();
        assert_eq!((lobby.player_name.as_str(), lobby.text_edit), ("Anna", None), "closing keeps the name");
    }
}

/// The name typed on the Profile tab is worn at once; the file gets it when the player saves.
#[test]
fn a_name_typed_in_options_is_saved_or_discarded_with_the_rest() {
    use crate::gui::OptionsModalBtn;
    use crate::options_draft::tests::Player;
    use crate::unsaved_prompt::{UnsavedChoice, UnsavedIn};
    let mut p = Player::new("name", 1920.0, 1080.0);
    p.app
        .insert_resource(MainMenu { shown: false })
        .init_resource::<OnlineState>()
        .init_resource::<ProfileSetup>()
        .add_systems(Update, drive_profile_setup.after(crate::gui::handle_options_modal));
    p.app.world_mut().resource_mut::<LobbyState>().set_player_name("Anna");
    assert_eq!(p.saved_name().as_deref(), Some("Anna"));
    let worn = |p: &Player| {
        let lobby = p.app.world().resource::<LobbyState>();
        assert_eq!(lobby.player_name, seat_name(lobby));
        (lobby.player_name.clone(), p.saved_name().unwrap())
    };
    let type_boris = |p: &mut Player| {
        p.open_options();
        p.press(OptionsModalBtn::Tab(OptionsTab::Profile));
        click(&mut p.app, ProfileButton::Name);
        p.app.world_mut().resource_mut::<LobbyState>().text_buffer = "Boris".into();
    };
    // Other things of the profile are written meanwhile.
    type_boris(&mut p);
    click(&mut p.app, ProfileButton::Name);
    p.app.world_mut().resource_mut::<LobbyState>().dismiss_profile_setup();
    assert_eq!(worn(&p), ("Boris".into(), "Anna".into()));
    p.press(OptionsModalBtn::Cancel);
    assert_eq!(p.options_window(), (true, true));
    p.answer(UnsavedIn::Options, UnsavedChoice::Discard);
    assert_eq!((p.options_window(), worn(&p)), ((false, false), ("Anna".into(), "Anna".into())));

    // Still in the field: Cancel asks about it, and Save & Close takes it.
    type_boris(&mut p);
    p.press(OptionsModalBtn::Cancel);
    assert_eq!(p.options_window(), (true, true));
    p.answer(UnsavedIn::Options, UnsavedChoice::KeepEditing);
    p.press(OptionsModalBtn::SaveAndClose);
    assert_eq!((p.options_window(), worn(&p)), ((false, false), ("Boris".into(), "Boris".into())));
}

/// Options, Profile has the name with its tag, for telling friends whom to add.
#[test]
fn the_profile_page_has_the_players_tag() {
    for name in ["Anna", LONG] {
        let mut app = ui_app(1280.0, 720.0);
        let mut lobby = state();
        lobby.identity = Some(std::sync::Arc::new(poz2_net::PlayerIdentity::generate().unwrap()));
        lobby.player_name = name.into();
        let tag = poz2_net::discriminator_from_pubkey(&lobby.pubkey_hex().unwrap()).unwrap();
        app.insert_resource(lobby).init_resource::<OnlineState>();
        app.add_systems(Update, crate::lobby::own_tag::sync_own_tag);
        spawn_screen(&mut app, |commands, _| {
            commands.spawn(Node { width: Val::Px(520.0), ..default() }).with_children(|p| spawn_options_profile(p, |_| {}));
        });
        settle(&mut app);
        let texts: Vec<String> = with::<Text>(&mut app).into_iter().map(|e| app.world().get::<Text>(e).unwrap().0.clone()).collect();
        assert!(texts.contains(&format!("#{tag}")), "{texts:?}");
        assert_eq!(cut_texts(&mut app), Vec::<String>::new());
    }
}
