//! One press, one window: every pair of windows that can lie over each other, and the ways home.

use super::*;
use crate::observer_hud::tests::press as tap;
use crate::ui_button::Interaction;
use crate::ui_chrome_tests::{lobby_app, rect_of, ui_app, with};

/// Every resource a window lives in, on the bare main menu.
fn with_windows(mut app: App) -> App {
    if !app.world().contains_resource::<LobbyState>() {
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true));
    }
    app.insert_resource(MainMenu { shown: true })
        .insert_resource(KeybindConfig::default())
        .init_resource::<OnlineState>()
        .init_resource::<MenuCard>()
        .init_resource::<ProfileSetup>()
        .init_resource::<OptionsModalState>()
        .init_resource::<Encyclopedia>()
        .init_resource::<PlayerCardRegistry>()
        .init_resource::<ProfileView>()
        .init_resource::<ChatState>()
        .init_resource::<MinimapActionsState>()
        .init_resource::<LoadoutsTab>()
        .init_resource::<SessionPeerBridge>()
        .init_resource::<Left>()
        .add_plugins(EscapeStackPlugin)
        .add_systems(Update, |keys: Res<ButtonInput<KeyCode>>, mut left: ResMut<Left>| {
            left.0 += u32::from(keys.just_pressed(KeyCode::Escape));
        });
    app
}

/// Presses of Escape that were left for the systems behind.
#[derive(Resource, Default)]
struct Left(u32);

fn menu() -> App {
    with_windows(ui_app(1280.0, 720.0))
}

fn escape(app: &mut App) {
    tap(app, &[KeyCode::Escape]);
}

fn res<T: Resource<Mutability = bevy::ecs::component::Mutable>>(app: &mut App) -> Mut<'_, T> {
    app.world_mut().resource_mut::<T>()
}

fn top(app: &mut App) -> Option<EscapeLayer> {
    let mut state = bevy::ecs::system::SystemState::<Windows>::new(app.world_mut());
    state.get_mut(app.world_mut()).unwrap().top()
}

/// Open the window of `layer`.
fn open(app: &mut App, layer: EscapeLayer) {
    use EscapeLayer::*;
    match layer {
        MatchLobby => res::<MainMenu>(app).shown = false,
        MenuCard => *res::<crate::main_menu::MenuCard>(app) = crate::main_menu::MenuCard::News,
        MapPicker => res::<LobbyState>(app).map_modal_open = true,
        GeneralList => res::<LobbyState>(app).archetype_menu_slot = Some(1),
        ProfileSetup => res::<super::ProfileSetup>(app).open = true,
        Mods => res::<LobbyState>(app).mods_modal_open = true,
        Replays => res::<LobbyState>(app).replays_modal_open = true,
        MatchBrowser => res::<OnlineState>(app).browser_open = true,
        WarRoom => res::<OnlineState>(app).automatch_open = true,
        MapVetoes => res::<OnlineState>(app).veto_modal_open = true,
        SocialSheet => res::<OnlineState>(app).social.open = Some(Sheet::Ladder),
        FriendsDrawer => res::<OnlineState>(app).social.open_drawer(crate::lobby::friends_ui::DrawerTab::Friends),
        SocialField => res::<OnlineState>(app).social.typing = Some(crate::party_and_ladder::Field::PlayerName),
        Loadout => res::<LobbyState>(app).loadout_open = true,
        Encyclopedia => res::<super::Encyclopedia>(app).set_open(true),
        LoadoutMenu => res::<LobbyState>(app).loadout_context = Some(0),
        AttackPing => res::<MinimapActionsState>(app).attack_ping_armed = true,
        PlayersTab => res::<LoadoutsTab>(app).open = true,
        MatchRules => res::<LobbyState>(app).rules_open = true,
        ArmyPicker => res::<LobbyState>(app).faction_picker_slot = Some(0),
        DraftBoard => res::<LobbyState>(app).ranked.open = true,
        PlayerCard => {
            let mut cards = res::<PlayerCardRegistry>(app);
            cards.set_card(1, crate::player_cards::PlayerCardView::new("Anna", "soviet", 0));
            cards.inspected_player = Some("Anna".into());
        }
        ChatLine => res::<ChatState>(app).typing = true,
        LeavePrompt => {
            let risk = super::super::leave_prompt::LeaveRisk::Room { rated: true };
            res::<LobbyState>(app).leave_prompt = Some(super::super::leave_prompt::LeavePrompt { risk, via: LeaveVia::Room });
        }
        Hotkeys | Options | AssetPacker | LoadoutDrag => unreachable!("{layer:?} has systems of its own"),
    }
}

/// Pairs that really lie over each other. One press takes the upper one and leaves the lower
/// one as it was, and no system behind them sees the key.
#[test]
fn one_press_closes_one_window() {
    use EscapeLayer::*;
    let over: [(&[EscapeLayer], &[EscapeLayer]); 7] = [
        // Straight from the main menu.
        (
            &[MenuCard],
            &[Mods, Replays, MatchBrowser, WarRoom, SocialSheet, FriendsDrawer, Loadout, Encyclopedia, ProfileSetup, PlayerCard],
        ),
        // From the War Room.
        (&[WarRoom], &[MapVetoes, Loadout, Encyclopedia, SocialSheet, FriendsDrawer, SocialField, PlayerCard]),
        // In the lobby.
        (
            &[MatchLobby],
            &[
                MapPicker, GeneralList, Mods, Loadout, MatchRules, ArmyPicker, DraftBoard, PlayerCard, ChatLine,
                Encyclopedia, LeavePrompt,
            ],
        ),
        (&[MatchLobby, Loadout], &[LoadoutMenu, PlayerCard]),
        (&[WarRoom, Loadout], &[LoadoutMenu, Encyclopedia]),
        (&[WarRoom, MapVetoes], &[FriendsDrawer, PlayerCard]),
        (&[WarRoom, SocialSheet, FriendsDrawer], &[SocialField, Loadout, Encyclopedia]),
    ];
    let mut app = menu();
    for (under, uppers) in over {
        for upper in uppers {
            under.iter().for_each(|layer| open(&mut app, *layer));
            let before = top(&mut app);
            assert_eq!(before, under.last().copied());
            open(&mut app, *upper);
            assert_eq!(top(&mut app), Some(*upper), "over {under:?}");
            escape(&mut app);
            assert_eq!(top(&mut app), before, "{upper:?} over {under:?}: one step, and only one");
            // Down to the bare menu for the next pair.
            for _ in under {
                escape(&mut app);
            }
            assert_eq!(top(&mut app), None, "after {under:?}");
            assert_eq!(res::<Left>(&mut app).0, 0, "{upper:?} over {under:?}: every press is used up");
        }
    }
}

/// In the War Room, Edit Loadout and the Encyclopedia close one by one before the room does.
#[test]
fn the_war_room_is_left_last() {
    use EscapeLayer::*;
    let mut app = menu();
    for layer in [WarRoom, Loadout, Encyclopedia] {
        open(&mut app, layer);
    }
    for want in [Some(Loadout), Some(WarRoom), None, None] {
        escape(&mut app);
        assert_eq!(top(&mut app), want);
        assert!(res::<MainMenu>(&mut app).shown && res::<LobbyState>(&mut app).open);
    }
    assert_eq!(app.world().resource::<Messages<AppExit>>().len(), 0, "the menu's last Escape does not quit");
}

/// The maps to veto are put away before the War Room, and nothing leaves them open behind it.
#[test]
fn the_maps_to_veto_close_before_the_war_room() {
    use EscapeLayer::*;
    assert!(WarRoom < MapVetoes && MapVetoes < SocialSheet);
    let mut app = menu();
    let mut state = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    let mut press = |app: &mut App, b| crate::lobby::online::apply_online_button(&mut res::<OnlineState>(app), &mut state, b);
    press(&mut app, M78Button::AmOpenVetoes);
    assert_eq!(top(&mut app), None, "without the War Room there are no maps");
    res::<OnlineState>(&mut app).automatch_open = true;
    assert_eq!(top(&mut app), Some(MapVetoes));
    escape(&mut app);
    assert_eq!(top(&mut app), Some(WarRoom));
    assert!(res::<OnlineState>(&mut app).automatch_open && !res::<OnlineState>(&mut app).veto_modal_open);
    escape(&mut app);
    assert_eq!(top(&mut app), None);
    // However the War Room is left, it opens without them.
    open(&mut app, WarRoom);
    for leave in [M78Button::CloseAutomatch, M78Button::OpenAutomatch] {
        press(&mut app, M78Button::AmOpenVetoes);
        press(&mut app, leave);
        assert!(!res::<OnlineState>(&mut app).veto_modal_open, "{leave:?}");
    }
    press(&mut app, M78Button::AmOpenVetoes);
    go_home_now(&mut app);
    assert!(!res::<OnlineState>(&mut app).veto_modal_open);
}

fn go_home_now(app: &mut App) {
    let mut state = bevy::ecs::system::SystemState::<Windows>::new(app.world_mut());
    state.get_mut(app.world_mut()).unwrap().home();
}

/// The lobby goes back to the main menu, as its button does, and what is hosted stays up.
#[test]
fn escape_in_the_lobby_is_its_main_menu_button() {
    let mut app = menu();
    open(&mut app, EscapeLayer::MatchLobby);
    res::<LobbyState>(&mut app).host_bind_addr = "127.0.0.1:0".into();
    host_match(&mut res::<LobbyState>(&mut app));
    escape(&mut app);
    assert!(res::<MainMenu>(&mut app).shown);
    assert!(matches!(res::<LobbyState>(&mut app).net, NetMode::Host(_)), "the room is still hosted");
}

/// A field gives up its text before its window closes.
#[test]
fn a_field_is_left_before_its_window() {
    let mut app = menu();
    let mut lobby = res::<LobbyState>(&mut app);
    lobby.replays_modal_open = true;
    lobby.text_edit = Some(TextEditTarget::ReplayName);
    lobby.text_buffer = "half a na".into();
    escape(&mut app);
    let lobby = res::<LobbyState>(&mut app);
    assert!(lobby.text_edit.is_none() && lobby.text_buffer.is_empty() && lobby.replays_modal_open);
    escape(&mut app);
    assert!(!res::<LobbyState>(&mut app).replays_modal_open);

    // The first launch's question: out of the name, then Later.
    let mut lobby = res::<LobbyState>(&mut app);
    lobby.text_edit = Some(TextEditTarget::Player);
    res::<ProfileSetup>(&mut app).open = true;
    escape(&mut app);
    assert!(res::<ProfileSetup>(&mut app).open && res::<LobbyState>(&mut app).text_edit.is_none());
    escape(&mut app);
    assert!(!res::<ProfileSetup>(&mut app).open);
}

/// During a match the key belongs to the pause menu, unless something lies over the battle.
#[test]
fn in_a_match_the_pause_menu_gets_what_is_left() {
    let mut app = menu();
    let mut lobby = res::<LobbyState>(&mut app);
    lobby.open = false;
    // Left open when the match began: it cannot be seen, so it takes no key.
    lobby.mods_modal_open = true;
    for layer in [EscapeLayer::AttackPing, EscapeLayer::PlayersTab, EscapeLayer::PlayerCard, EscapeLayer::ChatLine] {
        open(&mut app, layer);
        escape(&mut app);
        assert_eq!((top(&mut app), res::<Left>(&mut app).0), (None, 0), "{layer:?}");
    }
    escape(&mut app);
    assert_eq!(res::<Left>(&mut app).0, 1, "the pause menu's");
    assert!(res::<LobbyState>(&mut app).mods_modal_open);
}

fn put_pointer(app: &mut App, at: Option<Vec2>) {
    let scale = app.world().resource::<UiScale>().0;
    let mut windows = app.world_mut().query_filtered::<&mut Window, With<PrimaryWindow>>();
    windows.single_mut(app.world_mut()).unwrap().set_cursor_position(at.map(|at| at * scale));
}

/// The whole menu over the lobby with its sheets, laid out.
fn laid_out(w: f32, h: f32) -> App {
    let mut app = with_windows(lobby_app(w, h));
    app.init_resource::<crate::lobby::rejoin::RejoinState>()
        .insert_resource(crate::menu_themes::MenuThemes::new(5))
        .insert_resource(GameOptions::default())
        .add_message::<AppExit>()
        .add_systems(Startup, crate::main_menu::spawn_main_menu)
        .add_systems(
            Update,
            (super::super::online::handle_online_buttons, crate::main_menu::handle_menu_buttons, crate::main_menu::sync_main_menu)
                .chain()
                .after(handle_lobby_ui_and_network),
        );
    // The windowless app runs no visibility pass, and what is not visible takes no pointer.
    app.add_systems(PostUpdate, |mut nodes: Query<&mut InheritedVisibility>| {
        nodes.iter_mut().for_each(|mut v| *v = InheritedVisibility::VISIBLE);
    });
    // `lobby_app` has run its Startup already.
    app.world_mut().run_system_cached(crate::main_menu::spawn_main_menu).unwrap();
    settle(&mut app);
    app
}

fn settle(app: &mut App) {
    for _ in 0..6 {
        app.update();
    }
}

/// Click with a real pointer, through whatever lies over the place.
fn click_at(app: &mut App, at: Vec2) {
    put_pointer(app, Some(at));
    app.update();
    for state in [bevy::input::ButtonState::Pressed, bevy::input::ButtonState::Released] {
        app.world_mut().write_message(bevy::input::mouse::MouseButtonInput {
            button: MouseButton::Left,
            state,
            window: Entity::PLACEHOLDER,
        });
        app.update();
    }
    settle(app);
}

fn line_of<T: Component + PartialEq>(app: &mut App, kind: T) -> Vec2 {
    let lines: Vec<Entity> = with::<FlatButton>(app).into_iter().filter(|e| app.world().get::<T>(*e) == Some(&kind)).collect();
    lines.into_iter().find_map(|e| rect_of(app.world(), e)).expect("on the menu").center()
}

/// The line that opened a window closes it again, though the window's shade lies over it. The
/// loadout window covers the whole menu, its own button too.
#[test]
fn a_second_click_on_the_rail_closes_what_the_first_opened() {
    use EscapeLayer::*;
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
        let mut app = laid_out(w, h);
        let lines = [
            (line_of(&mut app, LobbyButton::OpenMods), Mods),
            (line_of(&mut app, LobbyButton::OpenReplays), Replays),
            (line_of(&mut app, MenuButton::Card(crate::main_menu::MenuCard::News)), MenuCard),
            (line_of(&mut app, MenuButton::Card(crate::main_menu::MenuCard::Custom)), MenuCard),
        ];
        for (at, layer) in lines {
            for want in [Some(layer), None, Some(layer), None] {
                click_at(&mut app, at);
                assert_eq!(top(&mut app), want, "{w}x{h}");
            }
        }
        // A click beside the lines leaves the window open.
        let at = lines[0].0;
        click_at(&mut app, at);
        click_at(&mut app, Vec2::new(at.x, 4.0));
        assert_eq!(top(&mut app), Some(Mods), "{w}x{h}");
    }
}

/// Options and Hotkeys ask about changes that are not saved: the first Escape asks, the second
/// goes on with the editing. The packer lies over Options and closes alone. Hotkeys, opened from
/// Options, are the first to go.
#[test]
fn the_settings_windows_ask_and_close_one_at_a_time() {
    use EscapeLayer::*;
    let mut app = menu();
    app.add_plugins(crate::asset_packer_ui::AssetPackerPlugin { remember: false });
    app.update();
    open(&mut app, MatchLobby);
    res::<LobbyState>(&mut app).rules_open = true;
    res::<KeybindConfig>(&mut app).modal_open = true;
    res::<OptionsModalState>(&mut app).open = true;
    res::<super::AssetPacker>(&mut app).open(std::path::Path::new("nowhere"), "english");
    assert_eq!(top(&mut app), Some(AssetPacker));
    for want in [Hotkeys, Options] {
        escape(&mut app);
        assert_eq!(top(&mut app), Some(want));
    }

    // `handle_options_modal` keeps this up to date; it does not run here.
    res::<OptionsModalState>(&mut app).dirty = true;
    for asking in [true, false, true] {
        escape(&mut app);
        let options = res::<OptionsModalState>(&mut app);
        assert_eq!((options.open, options.asking), (true, asking));
    }
    escape(&mut app);
    res::<OptionsModalState>(&mut app).dirty = false;
    for want in [Some(MatchRules), Some(MatchLobby), None] {
        escape(&mut app);
        assert_eq!(top(&mut app), want);
    }
    assert_eq!(res::<Left>(&mut app).0, 0);
}

/// OPTIONS on the rail closes Options again, and with changes in it asks first. The question is
/// answered in its own card, not by a third click on the rail.
#[test]
fn the_rail_does_not_close_options_over_unsaved_changes() {
    let mut app = laid_out(1920.0, 1080.0);
    app.init_resource::<PlayerControlState>()
        .init_resource::<crate::accessibility::AccessibilitySettings>()
        .add_message::<crate::audio::GameSfx>()
        .add_systems(Update, crate::gui::handle_options_modal.after(handle_lobby_ui_and_network));
    crate::ui_chrome_tests::spawn_screen(&mut app, |commands, _| {
        crate::gui::spawn_options_modal(commands, &GameOptions::default());
    });
    settle(&mut app);
    let line = with::<OptionsOpenButton>(&mut app).into_iter().find(|e| app.world().get::<FlatButton>(*e).is_some()).unwrap();
    let at = rect_of(app.world(), line).unwrap().center();
    let now = |app: &mut App| {
        let options = res::<OptionsModalState>(app);
        (options.open, options.asking)
    };
    click_at(&mut app, at);
    assert_eq!(now(&mut app), (true, false));
    click_at(&mut app, at);
    assert_eq!(now(&mut app), (false, false), "nothing was changed");
    click_at(&mut app, at);
    let was = res::<GameOptions>(&mut app).xp_kickers;
    let toggle = crate::gui::OptionsModalBtn::Toggle(OptionsRow::XpKickers);
    let button = with::<crate::gui::OptionsModalBtn>(&mut app)
        .into_iter()
        .find(|e| app.world().get::<crate::gui::OptionsModalBtn>(*e) == Some(&toggle))
        .unwrap();
    app.world_mut().entity_mut(button).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    app.world_mut().entity_mut(button).insert(Interaction::None);
    app.update();
    assert_ne!(res::<GameOptions>(&mut app).xp_kickers, was);
    for _ in 0..2 {
        click_at(&mut app, at);
        assert_eq!(now(&mut app), (true, true), "the question stands until it is answered");
    }
    escape(&mut app);
    assert_eq!(now(&mut app), (true, false));
}

/// Each of the match browser's fields is left before the browser, and one it closes over lets go
/// of the keyboard.
#[test]
fn the_browsers_fields_are_left_before_it() {
    let mut app = menu();
    let typing = |app: &mut App| {
        let search = res::<OnlineState>(app).editing_search;
        let lobby = res::<LobbyState>(app);
        [search, lobby.editing_join_addr, lobby.ranked.editing_server_addr]
    };
    for field in 0..3 {
        open(&mut app, EscapeLayer::MatchBrowser);
        match field {
            0 => res::<OnlineState>(&mut app).editing_search = true,
            1 => res::<LobbyState>(&mut app).editing_join_addr = true,
            _ => res::<LobbyState>(&mut app).ranked.editing_server_addr = true,
        }
        escape(&mut app);
        assert_eq!((top(&mut app), typing(&mut app)), (Some(EscapeLayer::MatchBrowser), [false; 3]), "field {field}");
        escape(&mut app);
        assert_eq!(top(&mut app), None, "field {field}");
    }
    let mut online = OnlineState::default();
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    online.browser_open = true;
    (online.editing_search, lobby.editing_join_addr, lobby.ranked.editing_server_addr) = (true, true, true);
    super::super::online::leave_hidden_fields(&mut online, &mut lobby);
    assert!(online.editing_search && lobby.text_field_focused(), "they are on screen");
    online.browser_open = false;
    super::super::online::leave_hidden_fields(&mut online, &mut lobby);
    assert!(!online.editing_search && !lobby.text_field_focused());
}

/// The rank leads to the ladder, over Watch Live too: that click is not Watch Live's own.
#[test]
fn another_sheets_button_does_not_close_the_one_that_is_open() {
    let on = |sheet: Sheet, open: Sheet| {
        let button = SocialButton::Open(sheet);
        window_of(None, None, None, Some(&button), Some(open), (false, false, false))
    };
    assert_eq!(on(Sheet::Ladder, Sheet::Ladder), Some(EscapeLayer::SocialSheet));
    assert_eq!(on(Sheet::Ladder, Sheet::Watch), None);
}

/// HOTKEYS closes the window it opened, and asks when keys were changed.
#[test]
fn a_second_click_on_hotkeys_closes_them() {
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
        let mut app = laid_out(w, h);
        app.init_resource::<PlayerControlState>()
            .add_systems(Update, crate::keybinds::handle_keybind_modal.after(handle_lobby_ui_and_network));
        crate::ui_chrome_tests::spawn_screen(&mut app, |commands, _| {
            crate::keybinds::spawn_keybind_modal(commands, &KeybindConfig::default());
        });
        settle(&mut app);
        let lines = with::<KeybindOpenButton>(&mut app);
        let line = lines.into_iter().find(|e| app.world().get::<FlatButton>(*e).is_some()).unwrap();
        let at = rect_of(app.world(), line).unwrap().center();
        for want in [true, false, true] {
            click_at(&mut app, at);
            assert_eq!(res::<KeybindConfig>(&mut app).modal_open, want, "{w}x{h}");
        }
        res::<KeybindConfig>(&mut app).apply_preset(crate::keybinds::HotkeyPreset::WasdCamera);
        for _ in 0..2 {
            click_at(&mut app, at);
            let keys = res::<KeybindConfig>(&mut app);
            assert!(keys.modal_open && keys.asking, "{w}x{h}: the question stands until it is answered");
        }
    }
}
