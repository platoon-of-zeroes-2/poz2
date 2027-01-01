use std::path::Path;

use poz2_net::{MatchmakerConfig, MatchmakerServer, PlayerIdentity};

use super::super::online::{apply_mm_message, poll_automatch};
use super::super::profile_setup::{drive_profile_setup, sync_profile_ui};
use super::super::{Faction, FactionLoadout, UserProfileStore, commit_text_edit, nonce};
use super::*;
use crate::gui::{OptionsModalRoot, OptionsPage, spawn_options_modal};
use crate::lobby::GameOptions;
use crate::lobby::quiet_windows_tests::fits_in_every_theme;
use crate::main_menu::MainMenu;
use crate::party_and_ladder::tests::settle;
use crate::ui_chrome_tests::{rect_of, spawn_screen, ui_app, with};

/// As long as a name gets.
const LONG: &str = "Oberstleutnant Wolfgang Longname";

fn temp_dir(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("poz2-devices-{what}-{}-{}", std::process::id(), nonce()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A computer with the game: its files, its lobby and its connections.
struct Computer {
    dir: PathBuf,
    lobby: LobbyState,
    online: OnlineState,
}

impl Drop for Computer {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Computer {
    fn new(server: &MatchmakerServer, name: Option<&str>) -> Self {
        let dir = temp_dir("pc");
        let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
        lobby.use_profile_file(Some(dir.join("profiles.json")));
        lobby.identity = Some(Arc::new(PlayerIdentity::load_or_create(&dir).unwrap()));
        lobby.ranked.server_addr = format!("127.0.0.1:{}", server.local_addr().port() - 1);
        if let Some(name) = name {
            assert!(lobby.set_player_name(name));
        }
        let mut online = OnlineState::default();
        online.devices.key_dir = Some(dir.clone());
        Self { dir, lobby, online }
    }

    fn frame(&mut self) {
        poll_automatch(&mut self.online, &mut self.lobby);
        poll(&mut self.online, Instant::now());
    }

    fn until(&mut self, what: &str, mut done: impl FnMut(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(start.elapsed() < Duration::from_secs(20), "{what}: {:?}", self.online.devices.note);
            self.frame();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn code(&mut self) -> DeviceCode {
        give(&mut self.online, &mut self.lobby);
        self.until("a code", |pc| pc.online.devices.shown_code().is_some());
        self.online.devices.shown_code().unwrap().clone()
    }

    /// Type a code in and press Enter; what the page says about it, and whether that is good.
    fn enter(&mut self, typed: &str) -> (String, bool) {
        self.lobby.type_device_code();
        push_code_text(&mut self.lobby.text_buffer, typed);
        commit_text_edit(&mut self.lobby);
        let typed = self.lobby.code_entered.take().unwrap();
        take(&mut self.online, &mut self.lobby, &typed);
        self.until("an end", |pc| pc.online.devices.busy().is_none());
        self.said(Side::Take)
    }

    fn said(&self, side: Side) -> (String, bool) {
        let (of, line, good) = self.online.devices.note.clone().expect("a word about it");
        assert_eq!(of, side, "{line}");
        (line, good)
    }

    fn key(&self) -> String {
        self.lobby.pubkey_hex().unwrap()
    }

    fn key_on_disk(&self, file: &str) -> Option<String> {
        Some(PlayerIdentity::load(&self.dir.join(file)).unwrap()?.pubkey_hex())
    }
}

fn server_in(data_dir: Option<&Path>) -> MatchmakerServer {
    let cfg = MatchmakerConfig { data_dir: data_dir.map(Path::to_path_buf), ..MatchmakerConfig::default() };
    MatchmakerServer::bind("127.0.0.1:0", cfg).unwrap()
}

fn preset(name: &str, army: Faction) -> LoadoutProfile {
    LoadoutProfile { name: name.into(), loadouts: [(army, FactionLoadout { commanders: [1, 2, 3], bulletins: [None; 3] })].into() }
}

/// The whole way, through a real server and files.
#[test]
fn a_code_makes_the_laptop_the_same_player() {
    let server = server_in(None);
    let mut pc = Computer::new(&server, Some("Anna"));
    pc.lobby.profiles.profiles = vec![preset("Rush", Faction::Soviet), preset("Tanks", Faction::Okw)];
    pc.lobby.profiles.active_profile = "Tanks".into();
    let maps = poz2_net::ranked_map_pool(TeamSize::TwoVTwo)[..2].to_vec();
    pc.online.am_vetoes.insert(TeamSize::TwoVTwo, maps.clone());

    // The laptop has been played on: it has a key, a name and loadouts.
    let mut laptop = Computer::new(&server, Some("Travel Anna"));
    laptop.lobby.profiles.profiles = vec![preset("Rush", Faction::British), preset("Mine", Faction::British)];
    let before = laptop.key();
    laptop.online.link_note = "about the other player".into();

    let code = pc.code();
    assert!(give_line(&pc.online, Instant::now()).0.starts_with("Good for "));
    let (line, good) = laptop.enter(&code.shown().to_lowercase());
    assert!(good && line.contains("plays as Anna now") && line.contains("player_identity.key.bak"), "{line}");

    assert_eq!(laptop.key(), pc.key());
    assert_eq!(laptop.key_on_disk("player_identity.key"), Some(pc.key()));
    assert_eq!(laptop.key_on_disk("player_identity.key.bak"), Some(before), "nothing is lost");
    assert_eq!(super::super::own_tag::own_tag(&laptop.lobby), super::super::own_tag::own_tag(&pc.lobby));
    assert_eq!(laptop.online.vetoes_of(TeamSize::TwoVTwo), maps);
    assert!(laptop.online.link_note.is_empty());
    // On disk too, with its own loadouts beside those that came.
    let saved = UserProfileStore::load_from(&laptop.dir.join("profiles.json"));
    assert_eq!((saved.player_name.as_deref(), saved.active_profile.as_str()), (Some("Anna"), "Tanks"));
    let names: Vec<&str> = saved.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Rush", "Tanks", "Rush (old)", "Mine"]);
    assert!(saved.profiles[0].loadouts.contains_key(&Faction::Soviet));

    // The server knows the laptop as that player, and the PC hears of it.
    laptop.until("signed in again", |pc| pc.online.auth_verified());
    assert_eq!(laptop.online.devices.linked.as_deref(), Some(&[][..]));
    pc.until("news of it", |pc| pc.online.devices.busy().is_none());
    assert!(pc.said(Side::Give).1);

    // The code is used up.
    let mut thief = Computer::new(&server, Some("Mallory"));
    let (own, (line, good)) = (thief.key(), thief.enter(&code.shown()));
    assert!(!good && line.contains("used already"), "{line}");
    assert_eq!((thief.key(), thief.key_on_disk("player_identity.key")), (own.clone(), Some(own)));
    assert_eq!(thief.key_on_disk("player_identity.key.bak"), None);
    // The same player's own code on their own computer does no harm.
    let code = pc.code();
    assert!(laptop.enter(&code.shown()).0.contains("already"));
}

/// A new laptop has no name, which a server refuses; a code needs none.
#[test]
fn a_computer_without_a_name_gets_one_with_the_code() {
    let server = server_in(None);
    let (mut pc, mut laptop) = (Computer::new(&server, None), Computer::new(&server, None));
    give(&mut pc.online, &mut pc.lobby);
    assert!(pc.online.devices.busy().is_none() && pc.said(Side::Give).0.contains("name of your own"));
    // Worn from Steam, not typed: so it is on the laptop.
    pc.lobby.profiles.steam_name = Some("anna_94".into());
    pc.lobby.use_saved_name();
    let code = pc.code();
    // The options are open there, and Cancel does not bring the old name back.
    laptop.lobby.hold_profile();
    assert!(laptop.enter(&code.shown()).1);
    laptop.lobby.drop_profile_edits();
    assert_eq!(laptop.lobby.player_name, "anna_94");
    assert!(laptop.lobby.profiles.player_name.is_none() && laptop.lobby.profiles.profile_setup_dismissed);
}

#[test]
fn a_code_ends_by_itself_by_hand_and_with_a_new_one() {
    let server = server_in(None);
    let (mut pc, mut laptop) = (Computer::new(&server, Some("Anna")), Computer::new(&server, None));
    let first = pc.code();
    take_back(&mut pc.online);
    assert!(pc.online.devices.busy().is_none());
    // Messages of one connection keep their order, and the next code comes after the withdrawal.
    let second = pc.code();
    assert_ne!(first, second);
    assert!(!laptop.enter(&first.shown()).1);

    let good_for = |pc: &Computer, now| give_line(&pc.online, now).0;
    let Step::Shown { until, .. } = pc.online.devices.step else { panic!("no code") };
    assert!(until <= Instant::now() + DEVICE_CODE_TTL);
    assert!(good_for(&pc, until - Duration::from_secs(61)).contains(" 1:01"));
    poll(&mut pc.online, until - Duration::from_millis(1));
    assert!(pc.online.devices.shown_code().is_some());
    poll(&mut pc.online, until);
    assert!(pc.online.devices.busy().is_none() && pc.said(Side::Give).0.contains("run out"));
}

#[test]
fn what_cannot_work_says_why_and_changes_nothing() {
    let server = server_in(None);
    let mut pc = Computer::new(&server, Some("Anna"));
    let key = pc.key();
    for typed in ["", "ABC", "ABCD-EFGH-JK10"] {
        take(&mut pc.online, &mut pc.lobby, typed);
        assert!(pc.online.devices.busy().is_none() && pc.said(Side::Take).0.contains("no device code"), "{typed}");
    }
    let code = "H7KM-2WQP-9XRT";
    assert!(pc.enter(code).0.contains("No such code"));
    // Not out of a match, a search or a party.
    pc.online.am_since = Some(Instant::now());
    take(&mut pc.online, &mut pc.lobby, code);
    assert!(pc.online.devices.busy().is_none() && pc.said(Side::Take).0.contains("first"));
    pc.online.stop_search();

    // A server of before the device codes: it says nothing of them, and is asked for none.
    pc.online.devices.can_pair = false;
    for side in [Side::Give, Side::Take] {
        match side {
            Side::Give => give(&mut pc.online, &mut pc.lobby),
            Side::Take => take(&mut pc.online, &mut pc.lobby, code),
        }
        pc.until("a refusal", |pc| pc.online.devices.busy().is_none());
        assert!(pc.said(side).0.contains("does not know device codes"));
    }

    // No server at all.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    pc.lobby.ranked.server_addr = format!("127.0.0.1:{}", port - 1);
    pc.online.am_client = None;
    assert!(pc.enter(code).0.contains("No server answered"));
    // One that never says anything.
    let now = Instant::now();
    let keys = DeviceCode::parse(code).unwrap().keys().unwrap();
    pc.online.devices.step = Step::Asked(keys, now);
    poll(&mut pc.online, now + ANSWER_WITHIN);
    assert!(pc.online.devices.busy().is_none() && pc.said(Side::Take).0 == NO_ANSWER);
    assert_eq!((pc.key(), pc.key_on_disk("player_identity.key")), (key.clone(), Some(key)));
}

/// What a server sends unasked moves nothing.
#[test]
fn answers_to_other_questions_are_left_alone() {
    let server = server_in(None);
    let mut pc = Computer::new(&server, Some("Anna"));
    let code = pc.code();
    let (key, other) = (pc.key(), "ab".repeat(32));
    for msg in [
        DirectoryMsg::DevicePairingTaken { lookup_hex: other.clone() },
        DirectoryMsg::DevicePairingBundle { lookup_hex: other.clone(), sealed_hex: "00".repeat(64) },
        DirectoryMsg::DevicePairingOffered { lookup_hex: other, expires_in_secs: 9 },
        DirectoryMsg::DevicePairingRefused { reason: DevicePairingRefusal::TooMany },
    ] {
        apply_mm_message(&mut pc.online, &mut pc.lobby, msg);
        assert_eq!((pc.online.devices.shown_code(), pc.key()), (Some(&code), key.clone()));
    }
    // A server that makes something up for the code that was asked for.
    let keys = DeviceCode::parse("H7KM-2WQP-9XRT").unwrap().keys().unwrap();
    let lookup_hex = keys.lookup_hex().to_string();
    pc.online.devices.step = Step::Asked(keys, Instant::now());
    apply_mm_message(&mut pc.online, &mut pc.lobby, DirectoryMsg::DevicePairingBundle { lookup_hex, sealed_hex: "00".repeat(64) });
    assert!(!pc.said(Side::Take).1 && pc.online.devices.busy().is_none() && pc.key() == key);
}

fn account_msg(key: &str, devices: Vec<DeviceView>) -> DirectoryMsg {
    DirectoryMsg::Account { account_key: key.into(), devices }
}

fn device(label: &str, last_seen_unix: u64, this_one: bool) -> DeviceView {
    DeviceView { label: label.into(), added_unix: 1, last_seen_unix, this_one }
}

/// A computer that Steam added to an account has the account's tag, online or not.
#[test]
fn an_added_computer_goes_by_the_accounts_tag_and_name() {
    let server = server_in(None);
    let mut laptop = Computer::new(&server, Some("Travel Anna"));
    let account = PlayerIdentity::generate().unwrap().pubkey_hex();
    let tag = |lobby: &LobbyState| super::super::own_tag::own_tag(lobby).unwrap().1;
    let own_tag = tag(&laptop.lobby);
    assert_eq!(laptop.lobby.player_key(), Some(laptop.key()));
    let devices = vec![device("Windows PC", 5, false), device("Linux PC", 9, true)];
    apply_mm_message(&mut laptop.online, &mut laptop.lobby, account_msg(&account, devices));
    assert_eq!((laptop.lobby.player_key(), laptop.key() == account), (Some(account.clone()), false));
    assert_eq!(Some(tag(&laptop.lobby)), poz2_net::discriminator_from_pubkey(&account));
    assert!(crate::player_names::is_own_name(&poz2_net::format_tag("Travel Anna", &account), &laptop.lobby));

    // The site has the account's name, which is taken over once.
    assert!(laptop.lobby.take_account_name("Anna"));
    assert_eq!(laptop.lobby.player_name, "Anna");
    laptop.lobby.set_player_name("Annie");
    assert!(!laptop.lobby.take_account_name("Anna"));

    // After a start without a connection.
    let mut again = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    again.use_profile_file(Some(laptop.dir.join("profiles.json")));
    again.identity = laptop.lobby.identity.clone();
    assert_eq!((again.player_key(), again.player_name.as_str()), (Some(account.clone()), "Annie"));
    // For this key only.
    again.identity = Some(Arc::new(PlayerIdentity::generate().unwrap()));
    assert_eq!(again.player_key(), again.pubkey_hex());

    // Nonsense changes nothing; being removed does.
    apply_mm_message(&mut laptop.online, &mut laptop.lobby, account_msg("xyz", Vec::new()));
    assert_eq!(laptop.lobby.player_key(), Some(account));
    let own = laptop.key();
    apply_mm_message(&mut laptop.online, &mut laptop.lobby, account_msg(&own, Vec::new()));
    assert_eq!((tag(&laptop.lobby), laptop.lobby.profiles.account.is_none()), (own_tag, true));
}

#[test]
fn a_profile_file_from_before_shared_accounts_reads_and_stays_as_it_is() {
    let mut old = serde_json::to_value(UserProfileStore::default()).unwrap();
    assert!(old.as_object_mut().unwrap().remove("account").is_none(), "nothing new without an account");
    assert_eq!(serde_json::from_value::<UserProfileStore>(old).unwrap(), UserProfileStore::default());
}

#[test]
fn settings_that_do_not_fit_stay_behind() {
    let many: Vec<LoadoutProfile> = (0..2_000).map(|i| preset(&format!("Preset {i}"), Faction::Soviet)).collect();
    let carried = Carried { active_profile: "Preset 7".into(), loadouts: many, ..Carried::default() };
    let back: Carried = serde_json::from_value(carried.written()).unwrap();
    assert_eq!(back.loadouts, [preset("Preset 7", Faction::Soviet)], "the one in use fits");
    // What another version wrote reads as far as it goes.
    assert_eq!(serde_json::from_value::<Carried>(serde_json::json!({ "later": 1 })).unwrap(), Carried::default());
    assert_eq!(serde_json::from_value::<Carried>(serde_json::Value::Null).unwrap_or_default(), Carried::default());
}

#[test]
fn a_code_is_typed_in_groups_and_computers_are_told_apart() {
    let mut field = String::new();
    push_code_text(&mut field, " h7km-2w");
    assert_eq!(in_groups(&field), "H7KM-2W");
    push_code_text(&mut field, "qp 9xrt and more");
    assert_eq!(in_groups(&field), "H7KM-2WQP-9XRT");

    const DAY: u64 = 86_400;
    let now = 100 * DAY;
    let said: Vec<String> = [0, now, now - DAY, now - 9 * DAY, now + DAY].map(|at| last_online(at, now)).into();
    assert_eq!(said, ["not online yet", "online today", "last online yesterday", "last online 9 days ago", "online today"]);

    let server = server_in(None);
    let mut pc = Computer::new(&server, Some("Anna"));
    let lines = |pc: &Computer| device_lines(&pc.online, &pc.lobby, now).into_iter().map(|(line, _)| line).collect::<Vec<_>>();
    assert!(lines(&pc)[0].contains("once a server answers"));
    pc.online.devices.linked = Some(Vec::new());
    assert!(lines(&pc)[0].starts_with("Only this computer"));
    let mut many: Vec<DeviceView> = (0..9).map(|i| device(&format!("PC {i}"), now, false)).collect();
    many.push(device("\u{202e}", now, true));
    pc.online.devices.linked = Some(many);
    assert_eq!(lines(&pc), ["Computer  |  this computer", "PC 0  |  online today", "PC 1  |  online today", "and 7 more"]);
}

fn page(w: f32, h: f32) -> App {
    let mut app = ui_app(w, h);
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    lobby.identity = Some(Arc::new(PlayerIdentity::generate().unwrap()));
    lobby.set_player_name(LONG);
    app.insert_resource(GameOptions::default())
        .add_plugins(crate::ui_theme::UiThemePlugin)
        .insert_resource(lobby)
        .insert_resource(MainMenu { shown: true })
        .insert_resource(OptionsModalState { open: true, tab: OptionsTab::Profile, ..default() })
        .init_resource::<OnlineState>()
        .init_resource::<super::super::profile_setup::ProfileSetup>()
        .add_systems(
            Update,
            (
                drive_profile_setup,
                sync_profile_ui,
                drive_devices,
                sync_devices_ui,
                super::super::own_tag::sync_own_tag,
                super::super::fit_lobby_button_labels,
            )
                .chain(),
        );
    spawn_screen(&mut app, |commands, _| spawn_options_modal(commands, &GameOptions::default()));
    let root = with::<OptionsModalRoot>(&mut app)[0];
    app.world_mut().get_mut::<Node>(root).unwrap().display = Display::Flex;
    for page in with::<OptionsPage>(&mut app) {
        let on = app.world().get::<OptionsPage>(page).unwrap().0 == OptionsTab::Profile;
        app.world_mut().get_mut::<Node>(page).unwrap().display = if on { Display::Flex } else { Display::None };
    }
    settle(&mut app);
    app
}

fn find(app: &mut App, kind: DeviceButton) -> Entity {
    with::<DeviceButton>(app).into_iter().find(|e| app.world().get(*e) == Some(&kind)).unwrap()
}

fn click(app: &mut App, kind: DeviceButton) {
    let button = find(app, kind);
    app.world_mut().entity_mut(button).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    app.world_mut().entity_mut(button).insert(Interaction::None);
    settle(app);
}

fn says(app: &mut App, kind: DeviceText) -> String {
    let world = app.world_mut();
    world.query::<(&DeviceText, &Text)>().iter(world).find(|(k, _)| **k == kind).unwrap().1.0.clone()
}

/// Every state of the page in the three themes and every window.
#[test]
fn the_page_fits_every_window_in_every_theme() {
    let code = || DeviceCode::parse("WWWW-MMMM-WWWW").unwrap();
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0)] {
        let mut app = page(w, h);
        let root = with::<OptionsModalRoot>(&mut app)[0];
        let mut check = |what: &str, online: &dyn Fn(&mut OnlineState), lobby: &dyn Fn(&mut LobbyState)| {
            online(&mut app.world_mut().resource_mut::<OnlineState>());
            lobby(&mut app.world_mut().resource_mut::<LobbyState>());
            settle(&mut app);
            fits_in_every_theme(&mut app, root, &format!("{w}x{h}, {what}"));
            // The page does not run into the window's foot.
            let page = with::<OptionsPage>(&mut app).into_iter().find_map(|e| rect_of(app.world(), e)).unwrap();
            for e in with::<DeviceText>(&mut app).into_iter().chain(with::<DeviceButton>(&mut app)) {
                let Some(rect) = rect_of(app.world(), e) else { continue };
                assert!(rect.max.y <= page.min.y + crate::gui::OPTIONS_PAGE_H_PX + 0.5, "{w}x{h}, {what}: {rect:?} below the page");
            }
        };
        check("alone", &|o| o.devices.linked = Some(Vec::new()), &|_| {});
        let linked = crate::lobby::profile_setup::LinkStatus {
            steam_linked: true,
            steam_name: Some(LONG.into()),
            coh2_imported_rank: Some(20),
            ..default()
        };
        check(
            "ten computers and a code",
            &|o| {
                o.link_status = Some(linked.clone());
                o.devices.linked = Some((0..10).map(|i| device("A computer with a long name", 86_400, i == 4)).collect());
                let until = Instant::now() + DEVICE_CODE_TTL;
                o.devices.step = Step::Shown { code: code(), lookup_hex: String::new(), until };
            },
            &|_| {},
        );
        check("typing a code", &|o| o.devices.step = Step::Idle, &|l| {
            l.type_device_code();
            l.text_buffer = "WWWWMMMMWWWW".into();
        });
        check(
            "fetching",
            &|o| o.devices.step = Step::Asked(code().keys().unwrap(), Instant::now() + Duration::from_secs(600)),
            &|l| super::super::escape_stack::cancel_text_edit(l),
        );
        for side in [Side::Give, Side::Take] {
            let why = "No server answered at a-server-with-a-long-name.example.org:47011. Codes need one.";
            check("a refusal", &|o| o.devices.end(side, why, false), &|_| {});
        }
        let done = format!("This computer plays as {LONG} now. The player it was before is kept in player_identity.key.bak12.");
        check("done", &|o| o.devices.end(Side::Take, done.as_str(), true), &|_| {});
    }
}

#[test]
fn the_buttons_lead_through_both_ways() {
    let server = server_in(None);
    let mut app = page(1920.0, 1080.0);
    let addr = format!("127.0.0.1:{}", server.local_addr().port() - 1);
    app.world_mut().resource_mut::<LobbyState>().ranked.server_addr = addr;
    app.add_systems(Update, (|mut online: ResMut<OnlineState>, mut lobby: ResMut<LobbyState>| poll_automatch(&mut online, &mut lobby)).before(drive_devices));
    let there = |app: &mut App, kind| {
        let button = find(app, kind);
        app.world().get::<Node>(button).unwrap().display != Display::None
    };
    for hidden in [DeviceButton::Copy, DeviceButton::Cancel, DeviceButton::Link] {
        assert!(!there(&mut app, hidden), "{hidden:?}");
    }
    assert_eq!(says(&mut app, DeviceText::Code), "GENERATE DEVICE CODE");
    click(&mut app, DeviceButton::Generate);
    let start = Instant::now();
    while app.world().resource::<OnlineState>().devices.shown_code().is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "no code: {}", says(&mut app, DeviceText::Give));
        std::thread::sleep(Duration::from_millis(5));
        app.update();
    }
    settle(&mut app);
    let code = says(&mut app, DeviceText::Code);
    assert!(DeviceCode::parse(&code).is_some() && code.len() == 14, "{code}");
    assert!(there(&mut app, DeviceButton::Copy) && there(&mut app, DeviceButton::Cancel));
    // Pressing it again makes no other one.
    click(&mut app, DeviceButton::Generate);
    assert_eq!(says(&mut app, DeviceText::Code), code);
    click(&mut app, DeviceButton::Copy);
    assert_eq!(says(&mut app, DeviceText::Copy), "FAILED", "there is no clipboard here");
    click(&mut app, DeviceButton::Enter);
    assert!(!app.world().resource::<LobbyState>().typing_device_code(), "one thing at a time");
    click(&mut app, DeviceButton::Cancel);
    assert!(!there(&mut app, DeviceButton::Copy) && says(&mut app, DeviceText::Code) == "GENERATE DEVICE CODE");

    click(&mut app, DeviceButton::Enter);
    assert!(there(&mut app, DeviceButton::Link));
    app.world_mut().resource_mut::<LobbyState>().text_buffer = "H7KM2W".into();
    settle(&mut app);
    assert_eq!(says(&mut app, DeviceText::Field), "H7KM-2W_");
    click(&mut app, DeviceButton::Link);
    assert!(says(&mut app, DeviceText::Take).contains("no device code"));
    // Leaving the tab drops what was typed.
    click(&mut app, DeviceButton::Enter);
    app.world_mut().resource_mut::<OptionsModalState>().tab = OptionsTab::Audio;
    settle(&mut app);
    let lobby = app.world().resource::<LobbyState>();
    assert!(!lobby.typing_device_code() && lobby.text_buffer.is_empty() && lobby.code_entered.is_none());
}
