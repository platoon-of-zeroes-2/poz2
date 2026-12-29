//! The dock and the drawer over every screen of the menu: what they cover, what they leave
//! alone, and that a panel opened from them leads back.

use bevy::ecs::system::RunSystemOnce;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::ui::UiStack;

use super::*;
use crate::lobby::friends_ui::tests::{LONG, Player, invitation, matchmaker, stage_friends};
use crate::lobby::online::{
    M78Button, M78Layer, handle_online_buttons, poll_online, spawn_online_modals, stage_automatch_demo, stage_browser_demo,
    sync_online_ui,
};
use crate::lobby::online::search_tests::still_connecting;
use crate::lobby::search_bar::{make_room, spawn_search_bar, sync_search_bar};
use crate::party_and_ladder::PartyAndLadderPlugin;
use crate::party_and_ladder::tests::{check_layout, settle};
use crate::ui_chrome_tests::{describe, lobby_app, overlap, rect_of, shown, ui_app, with};

const SCREENS: [(f32, f32); 3] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0)];

/// The panels, the dock and the drawer with the systems the game runs for them.
fn with_drawer(app: &mut App) {
    app.add_plugins((PartyAndLadderPlugin, FriendsPlugin { live: false }, crate::lobby::escape_stack::EscapeStackPlugin));
    app.add_systems(Startup, spawn_search_bar);
    app.add_systems(Update, (sync_search_bar, make_room, crate::lobby::fit_lobby_button_labels).chain().after(sync_drawer));
    let world = app.world_mut();
    world.resource_scope(|world, mut online: Mut<OnlineState>| still_connecting(&mut online, &mut world.resource_mut::<LobbyState>()));
}

fn plain(w: f32, h: f32) -> App {
    let mut app = ui_app(w, h);
    app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true)).init_resource::<OnlineState>();
    with_drawer(&mut app);
    settle(&mut app);
    app
}

/// The War Room and the match browser as the game runs them, under the drawer.
fn over_windows(w: f32, h: f32, online: OnlineState) -> App {
    let mut app = ui_app(w, h);
    app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true)).insert_resource(online);
    app.add_systems(Startup, |mut commands: Commands| {
        let node = Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
        commands.spawn(node).with_children(spawn_online_modals);
    });
    app.add_systems(
        Update,
        (handle_online_buttons, poll_online, sync_online_ui, crate::lobby::war_room::dress_war_room).chain().before(sync_drawer),
    );
    with_drawer(&mut app);
    settle(&mut app);
    app
}

fn war_room(w: f32, h: f32, friends: usize) -> App {
    let mut online = OnlineState::default();
    stage_automatch_demo(&mut online);
    online.queue = None;
    stage_friends(&mut online, friends);
    over_windows(w, h, online)
}

fn online(app: &mut App) -> Mut<'_, OnlineState> {
    app.world_mut().resource_mut::<OnlineState>()
}

fn state(app: &App) -> &OnlineState {
    app.world().resource::<OnlineState>()
}

/// The button of `kind` that is on screen, the last spawned of several.
fn seen<T: Component + PartialEq>(app: &mut App, kind: &T) -> Option<Entity> {
    let all = with::<T>(app);
    all.into_iter().rev().find(|e| app.world().get::<T>(*e) == Some(kind) && rect_of(app.world(), *e).is_some())
}

fn click<T: Component + PartialEq + std::fmt::Debug>(app: &mut App, kind: T) {
    let found = seen(app, &kind).unwrap_or_else(|| panic!("{kind:?} is not on screen"));
    app.world_mut().entity_mut(found).insert(Interaction::Pressed);
    // Not a whole frame: without a cursor over it, Bevy's focus pass lifts the press.
    app.world_mut().run_schedule(Update);
    let done = |app: &App| {
        let social = &state(app).social;
        (social.open, social.drawer_open(), social.drawer_tab, social.typing, social.friends.pending_len(), social.friends.invited.len())
    };
    let once = done(app);
    app.world_mut().run_schedule(Update);
    assert_eq!(done(app), once, "a button that is held is one click");
    app.world_mut().entity_mut(found).insert(Interaction::None);
    settle(app);
}

fn the<T: Component>(app: &mut App) -> Option<Rect> {
    let found = with::<T>(app)[0];
    rect_of(app.world(), found)
}

fn screen_of(app: &mut App) -> Rect {
    let size = app.world_mut().query::<&Window>().single(app.world()).size();
    Rect::from_corners(Vec2::ZERO, size / app.world().resource::<UiScale>().0)
}

/// What a click at `at` reaches: the first box from the top that lets nothing through.
fn hit(app: &App, at: Vec2) -> Entity {
    let world = app.world();
    let stack = &world.resource::<UiStack>().uinodes;
    let takes = |e: &Entity| {
        // Bevy: a box without a policy passes what lies under it, unless it is a button.
        world.get::<FocusPolicy>(*e).is_some_and(|policy| *policy == FocusPolicy::Block)
            && rect_of(world, *e).is_some_and(|rect| rect.contains(at))
    };
    stack.iter().rev().copied().find(takes).expect("something is there")
}

fn typed(app: &mut App, text: &str) {
    for c in text.chars() {
        app.world_mut().send_event(KeyboardInput {
            key_code: KeyCode::KeyA,
            logical_key: Key::Character(c.to_string().into()),
            state: ButtonState::Pressed,
            repeat: false,
            window: Entity::PLACEHOLDER,
        });
    }
    app.update();
    settle(app);
}

fn escape(app: &mut App) {
    crate::observer_hud::tests::press(app, &[KeyCode::Escape]);
    settle(app);
}

fn label(app: &mut App, role: FriendText) -> Option<String> {
    let found = seen(app, &role)?;
    Some(app.world().get::<Text>(found).unwrap().0.clone())
}

fn ask(online: &mut OnlineState, n: usize) {
    for i in 0..n {
        let request = FriendRequestView { from_pubkey_hex: format!("{:064x}", 700 + i), from_name: format!("{i} {LONG}"), created_unix: 1 };
        apply_message(online, DirectoryMsg::FriendRequestReceived(request));
    }
}

/// Every tab, empty and full, with a search running over it or not: all of it in the drawer, none
/// of it cut, nothing over anything.
#[test]
fn the_drawer_fits_every_window() {
    for (w, h) in SCREENS {
        let mut app = plain(w, h);
        let screen = screen_of(&mut app);
        for (friends, waiting, searching) in [(0, 0, false), (3, 1, false), (40, 0, true), (40, 2, true), (40, 14, true), (40, 14, false)] {
            for tab in DrawerTab::ALL {
                let what = format!("{w}x{h}, {friends} friends, {waiting} waiting, searching {searching}, {tab:?}");
                {
                    let mut online = online(&mut app);
                    online.social.friends = FriendsState::default();
                    stage_friends(&mut online, friends);
                    online.social.friends.requests.clear();
                    ask(&mut online, waiting);
                    if waiting > 1 {
                        apply_message(&mut online, invitation(LONG));
                    }
                    online.am_since = searching.then(Instant::now);
                    online.social.open_drawer(tab);
                    let long = format!("{LONG} has been invited. Your own search ends: a party searches together.");
                    online.social.friends.say(long, true);
                }
                check_layout(&mut app, &what);
                let drawer = the::<FriendsDrawer>(&mut app).expect("the drawer");
                let dock = the::<SocialDock>(&mut app).expect("the dock");
                assert!((drawer.max.x - screen.max.x).abs() < 0.5 && (drawer.width() - DRAWER_W).abs() < 0.5, "{what}: {drawer:?}");
                assert!((drawer.min.y - if searching { SEARCH_BAR_H } else { 0.0 }).abs() < 0.5, "{what}: {drawer:?}");
                assert!(!overlap(drawer, dock) && (dock.max.y - screen.max.y).abs() < 0.5, "{what}: {dock:?} under {drawer:?}");
                assert!(dock.width() <= DOCK_ROOM - 8.0, "{what}: {dock:?}");
                for e in with::<FriendLine>(&mut app) {
                    let Some(line) = rect_of(app.world(), e) else { continue };
                    assert!(drawer.contains(line.min) && drawer.contains(line.max), "{what}: {line:?} out of {drawer:?}");
                }
                let lines = |app: &mut App, list: FriendList| {
                    let all = with::<FriendLine>(app);
                    all.into_iter().filter(|e| app.world().get::<FriendLine>(*e).unwrap().0 == list && rect_of(app.world(), *e).is_some()).count()
                };
                let asked = waiting + usize::from(waiting > 1);
                match tab {
                    DrawerTab::Friends => {
                        assert_eq!(lines(&mut app, FriendList::Top), asked.min(TOP_CARDS), "{what}");
                        assert!(lines(&mut app, FriendList::Drawer) >= friends.min(7), "{what}");
                    }
                    DrawerTab::Invites => assert!(lines(&mut app, FriendList::Invites) >= asked.min(6), "{what}"),
                    DrawerTab::Messages => assert_eq!(seen(&mut app, &FriendsButton::Type(FriendList::Drawer)), None, "nothing to type in"),
                }
                let title = [FriendList::Top, FriendList::Invites].map(|list| label(&mut app, FriendText::PendingTitle(list)));
                let want = format!("PENDING REQUESTS ({asked})");
                match tab {
                    DrawerTab::Friends => assert_eq!(title[0], (asked > 0).then_some(want), "{what}"),
                    DrawerTab::Invites => assert_eq!(title[1] == Some(want), asked > 0, "{what}"),
                    DrawerTab::Messages => assert_eq!(title, [None, None]),
                }
            }
        }
    }
}

/// The drawer lies over the edge of the War Room, a search goes on, and what is left of it is
/// reached by the pointer. The dock and the strip's button put it away again.
#[test]
fn the_war_room_stays_open_under_the_drawer() {
    let friends = SocialButton::Open(Sheet::Friends);
    for (w, h) in SCREENS {
        let mut app = war_room(w, h, 30);
        online(&mut app).am_since = Some(Instant::now());
        settle(&mut app);
        // The dock covers nothing of the room.
        let dock = the::<SocialDock>(&mut app).expect("the dock");
        let boxes: Vec<Entity> = with::<Button>(&mut app).into_iter().chain(with::<Text>(&mut app)).collect();
        for e in boxes {
            let mut up = Some(e);
            while let Some(at) = up.filter(|at| app.world().get::<SocialDock>(*at).is_none()) {
                up = app.world().get::<Parent>(at).map(|p| p.get());
            }
            let Some(rect) = rect_of(app.world(), e).filter(|_| up.is_none()) else { continue };
            assert!(!overlap(rect, dock), "{w}x{h}: {} {rect:?} under the dock {dock:?}", describe(app.world(), e));
        }

        let open = with::<SocialButton>(&mut app).into_iter().find(|e| {
            app.world().get::<SocialButton>(*e) == Some(&friends) && rect_of(app.world(), *e).is_some_and(|r| dock.contains(r.center()))
        });
        let open = open.expect("the dock's button");
        let press = |app: &mut App, e: Entity| {
            app.world_mut().entity_mut(e).insert(Interaction::Pressed);
            app.world_mut().run_schedule(Update);
            app.world_mut().entity_mut(e).insert(Interaction::None);
            settle(app);
        };
        press(&mut app, open);
        assert!(state(&app).automatch_open && state(&app).social.drawer_open() && state(&app).searching(), "{w}x{h}");
        let drawer = the::<FriendsDrawer>(&mut app).expect("the drawer");
        let mut reached = 0;
        for e in with::<M78Button>(&mut app) {
            let Some(rect) = rect_of(app.world(), e) else { continue };
            if rect.max.x < drawer.min.x {
                assert_eq!(hit(&app, rect.center()), e, "{w}x{h}: {:?}", app.world().get::<M78Button>(e));
                reached += 1;
            }
        }
        assert!(reached > 20, "{w}x{h}: {reached} buttons of the War Room");
        for e in [open, seen(&mut app, &FriendsButton::CloseDrawer).unwrap(), seen(&mut app, &FriendsButton::Invite(FriendList::Drawer, 0)).unwrap()] {
            assert_eq!(hit(&app, rect_of(app.world(), e).unwrap().center()), e, "{w}x{h}: {}", describe(app.world(), e));
        }

        // An invitation goes out and a request is answered from here, and the search goes on.
        click(&mut app, FriendsButton::Invite(FriendList::Drawer, 0));
        assert_eq!(state(&app).social.friends.invited.len(), 1);
        let asked = state(&app).social.friends.pending_len();
        click(&mut app, FriendsButton::Accept(FriendList::Top, 0));
        assert_eq!(state(&app).social.friends.pending_len(), asked - 1);
        assert!(state(&app).automatch_open && state(&app).social.drawer_open() && state(&app).searching(), "{w}x{h}");

        press(&mut app, open);
        assert!(!state(&app).social.drawer_open() && state(&app).automatch_open, "{w}x{h}: the second click");
        let all = seen(&mut app, &friends);
        assert!(all.is_some() && the::<FriendsDrawer>(&mut app).is_none());
        for want in [true, false] {
            let strip = with::<SocialButton>(&mut app).into_iter().find(|e| {
                app.world().get::<SocialButton>(*e) == Some(&friends) && rect_of(app.world(), *e).is_some() && *e != open
            });
            press(&mut app, strip.expect("All Friends"));
            assert_eq!(state(&app).social.drawer_open(), want);
        }
    }
}

/// A panel opened from the War Room or from the drawer lies over both, and leads back to them.
#[test]
fn a_panel_leads_back_to_where_it_was_opened() {
    for (w, h) in SCREENS {
        let mut app = war_room(w, h, 5);
        for sheet in [Sheet::Ladder, Sheet::Watch] {
            let mut lobby = app.world_mut().remove_resource::<LobbyState>().unwrap();
            crate::party_and_ladder::open_sheet(&mut online(&mut app), &mut lobby, sheet);
            app.insert_resource(lobby);
            settle(&mut app);
            let close = seen(&mut app, &SocialButton::Close).expect("a way out");
            assert_eq!(hit(&app, rect_of(app.world(), close).unwrap().center()), close, "{w}x{h}: {sheet:?} is on top");
            click(&mut app, SocialButton::Close);
            assert!(state(&app).automatch_open && state(&app).social.open.is_none(), "{w}x{h}: {sheet:?}");
        }
        online(&mut app).social.open_drawer(DrawerTab::Friends);
        settle(&mut app);
        click(&mut app, SocialButton::Open(Sheet::Party));
        assert!(!state(&app).social.drawer_open(), "it waits under the panel");
        assert_eq!(the::<FriendsDrawer>(&mut app), None);
        let close = seen(&mut app, &SocialButton::Close).expect("a way out");
        assert_eq!(hit(&app, rect_of(app.world(), close).unwrap().center()), close, "{w}x{h}");
        // From the panel to the friends, who lie over it now.
        click(&mut app, SocialButton::Open(Sheet::Friends));
        assert!(state(&app).social.drawer_open() && state(&app).social.open == Some(Sheet::Party));
        let add = seen(&mut app, &FriendsButton::CloseDrawer).unwrap();
        assert_eq!(hit(&app, rect_of(app.world(), add).unwrap().center()), add, "{w}x{h}");
        // Escape takes one of them at a time.
        escape(&mut app);
        assert!(!state(&app).social.drawer_open() && state(&app).social.open == Some(Sheet::Party));
        escape(&mut app);
        assert!(state(&app).social.open.is_none() && state(&app).automatch_open);
        escape(&mut app);
        assert!(!state(&app).automatch_open);

        online(&mut app).automatch_open = true;
        online(&mut app).social.open_drawer(DrawerTab::Invites);
        settle(&mut app);
        click(&mut app, SocialButton::Open(Sheet::Party));
        click(&mut app, SocialButton::Close);
        assert!(state(&app).social.drawer_open() && state(&app).social.drawer_tab == DrawerTab::Invites && state(&app).automatch_open);
    }
}

/// The drawer's field has the keyboard for itself until another one is clicked, and Escape leaves
/// the field before the drawer.
#[test]
fn typing_in_the_drawer_goes_nowhere_else() {
    let mut online_state = OnlineState::default();
    stage_browser_demo(&mut online_state);
    online_state.editing_search = true;
    let mut app = over_windows(1920.0, 1080.0, online_state);
    app.world_mut().resource_mut::<LobbyState>().editing_join_addr = true;
    let address = app.world().resource::<LobbyState>().join_addr.clone();
    click(&mut app, SocialButton::Open(Sheet::Friends));
    assert!(state(&app).browser_open && state(&app).social.drawer_open(), "over the match browser too");
    click(&mut app, FriendsButton::Type(FriendList::Drawer));
    typed(&mut app, "boris");
    assert_eq!(state(&app).social.friends.typed, "boris");
    assert_eq!((state(&app).filter.search.as_str(), state(&app).editing_search), ("", false));
    let lobby = app.world().resource::<LobbyState>();
    assert!(!lobby.text_field_focused() && lobby.join_addr == address);
    assert_eq!(label(&mut app, FriendText::Typed(FriendList::Drawer)).as_deref(), Some("boris_"));
    // The browser's own field takes the keyboard back.
    click(&mut app, M78Button::BrowserSearch);
    typed(&mut app, "mud");
    assert_eq!((state(&app).filter.search.as_str(), state(&app).social.friends.typed.as_str()), ("mud", "boris"));
    assert_eq!(state(&app).social.typing, None);

    click(&mut app, FriendsButton::Type(FriendList::Drawer));
    assert!(!state(&app).editing_search);
    escape(&mut app);
    assert!(state(&app).social.typing.is_none() && state(&app).social.drawer_open());
    escape(&mut app);
    assert!(!state(&app).social.drawer_open() && state(&app).browser_open);
    // In the War Room only the field that was clicked shows what is typed.
    let mut app = war_room(1920.0, 1080.0, 3);
    online(&mut app).social.open_drawer(DrawerTab::Friends);
    settle(&mut app);
    click(&mut app, FriendsButton::Type(FriendList::Drawer));
    typed(&mut app, "x");
    assert_eq!(label(&mut app, FriendText::Typed(FriendList::Drawer)).as_deref(), Some("x_"));
    assert_eq!(label(&mut app, FriendText::Typed(FriendList::Strip)).as_deref(), Some("Player name..."));
}

/// News is what came since the player last looked: at the requests on either tab, not at messages.
#[test]
fn what_was_looked_at_is_no_longer_news() {
    let mut app = plain(1920.0, 1080.0);
    apply_message(&mut online(&mut app), DirectoryMsg::FriendsList { friends: Vec::new(), incoming_requests: Vec::new() });
    let said = |app: &mut App| {
        let found = seen(app, &DockText::Invites)?;
        Some(app.world().get::<Text>(found).unwrap().0.clone())
    };
    assert_eq!(said(&mut app), None, "nothing waits");
    ask(&mut online(&mut app), 1);
    apply_message(&mut online(&mut app), invitation("Anna"));
    settle(&mut app);
    assert_eq!(said(&mut app).as_deref(), Some("INVITES  2 NEW"));
    online(&mut app).social.open_drawer(DrawerTab::Messages);
    settle(&mut app);
    assert_eq!(state(&app).social.friends.unread(), 2);
    click(&mut app, FriendsButton::DockInvites);
    assert_eq!(state(&app).social.drawer_tab, DrawerTab::Invites, "from one tab to the other");
    assert_eq!(said(&mut app).as_deref(), Some("INVITES  2"), "seen, and still waiting");
    click(&mut app, FriendsButton::DockInvites);
    assert!(!state(&app).social.drawer_open());

    ask(&mut online(&mut app), 3);
    settle(&mut app);
    assert_eq!(said(&mut app).as_deref(), Some("INVITES  2 NEW"), "the first of them is known");
    click(&mut app, FriendsButton::DockInvites);
    click(&mut app, FriendsButton::Decline(FriendList::Invites, 0));
    assert!(state(&app).social.friends.questions.iter().all(|q| !matches!(q, Question::Party { .. })), "Anna's is first");
    click(&mut app, FriendsButton::CloseDrawer);
    apply_message(&mut online(&mut app), invitation("Anna"));
    settle(&mut app);
    assert_eq!(said(&mut app).as_deref(), Some("INVITES  1 NEW"), "asked again");
    // The friends' tab shows the first two that wait; the third is still news.
    ask(&mut online(&mut app), 5);
    settle(&mut app);
    let before = state(&app).social.friends.unread();
    click(&mut app, SocialButton::Open(Sheet::Friends));
    assert_eq!(state(&app).social.friends.unread(), before - 1);
}

/// What the corner tells elsewhere is told in the drawer while it is out, and in the corner again
/// once a window covers the drawer.
#[test]
fn the_notice_and_the_drawer_do_not_say_it_twice() {
    let mut app = plain(1280.0, 720.0);
    apply_message(&mut online(&mut app), invitation("Anna"));
    settle(&mut app);
    assert!(the::<FriendToast>(&mut app).is_some());
    online(&mut app).social.open_drawer(DrawerTab::Friends);
    settle(&mut app);
    assert!(the::<FriendToast>(&mut app).is_none());
    assert_eq!(label(&mut app, FriendText::Doing(FriendList::Top, 0)).as_deref(), Some("asks you into their party (2/4)"));
    online(&mut app).social.friends.say("Boris is offline.", false);
    settle(&mut app);
    assert_eq!(label(&mut app, FriendText::Note).as_deref(), Some("Boris is offline."));
    app.world_mut().resource_mut::<LobbyState>().loadout_open = true;
    settle(&mut app);
    assert!(the::<FriendToast>(&mut app).is_some());
}

/// On every screen of the menu, and in the lobby clear of all that is there; gone once a match
/// loads or runs and while the first launch asks for a name.
#[test]
fn the_dock_is_in_the_corner_of_every_lobby() {
    for (w, h) in SCREENS {
        let mut app = lobby_app(w, h);
        app.init_resource::<OnlineState>().init_resource::<ProfileSetup>();
        with_drawer(&mut app);
        // The lobby's app has started already.
        app.world_mut().run_system_once(spawn_toast).unwrap();
        app.world_mut().run_system_once(spawn_drawer).unwrap();
        app.world_mut().run_system_once(spawn_dock).unwrap();
        app.world_mut().run_system_once(spawn_search_bar).unwrap();
        settle(&mut app);
        stage_friends(&mut online(&mut app), 12);
        settle(&mut app);
        let dock = the::<SocialDock>(&mut app).expect("the dock");
        assert!(dock.max.distance(screen_of(&mut app).max) < 1.0, "{w}x{h}: {dock:?}");
        for e in with::<Button>(&mut app).into_iter().chain(with::<Text>(&mut app)) {
            let ours = app.world().get::<FriendsButton>(e).is_some()
                || app.world().get::<SocialButton>(e).is_some()
                || app.world().get::<DockText>(e).is_some();
            let Some(rect) = rect_of(app.world(), e).filter(|_| !ours) else { continue };
            assert!(!overlap(rect, dock), "{w}x{h}: {} {rect:?} under the dock {dock:?}", describe(app.world(), e));
        }
        online(&mut app).social.open_drawer(DrawerTab::Friends);
        settle(&mut app);
        assert!(app.world().resource::<LobbyState>().open && the::<FriendsDrawer>(&mut app).is_some());

        type Change = fn(&mut World, bool);
        let gone: [(&str, Change); 3] = [
            ("a match runs", |world, on| world.resource_mut::<LobbyState>().open = !on),
            ("a match loads", |world, on| world.resource_mut::<LobbyState>().loading_visible = on),
            ("the first launch", |world, on| world.resource_mut::<ProfileSetup>().open = on),
        ];
        for (what, change) in gone {
            online(&mut app).social.open_drawer(DrawerTab::Friends);
            change(app.world_mut(), true);
            app.world_mut().run_schedule(Update);
            assert!(!state(&app).social.drawer_open(), "{w}x{h}: {what}");
            let dock = with::<SocialDock>(&mut app)[0];
            assert_eq!(app.world().get::<Node>(dock).unwrap().display, Display::None, "{w}x{h}: {what}");
            change(app.world_mut(), false);
            app.world_mut().run_schedule(Update);
            assert_eq!(app.world().get::<Node>(dock).unwrap().display, Display::Flex, "{w}x{h}: {what}");
        }
    }
}

/// The match browser fills the middle of the screen; the dock lies clear of it. A window that
/// opens while the drawer is out is seen whole.
#[test]
fn a_window_that_opens_puts_the_drawer_away() {
    for (w, h) in SCREENS {
        let mut online_state = OnlineState::default();
        stage_browser_demo(&mut online_state);
        ask(&mut online_state, 2);
        let mut app = over_windows(w, h, online_state);
        let layer = with::<M78Layer>(&mut app).into_iter().find(|e| shown(app.world(), *e) && rect_of(app.world(), *e).is_some());
        let window = app.world().get::<Children>(layer.expect("the browser")).unwrap()[0];
        let (window, dock) = (rect_of(app.world(), window).unwrap(), the::<SocialDock>(&mut app).unwrap());
        assert!(!overlap(window, dock), "{w}x{h}: {dock:?} on {window:?}");
        online(&mut app).browser_open = false;
        settle(&mut app);
        online(&mut app).social.open_drawer(DrawerTab::Friends);
        settle(&mut app);
        online(&mut app).browser_open = true;
        settle(&mut app);
        assert!(!state(&app).social.drawer_open());
    }
}

/// Over a real matchmaker: Anna invites from her drawer, Boris accepts in his while his War Room is
/// open, and both stay where they are.
#[test]
fn an_invitation_is_sent_and_taken_in_the_drawer() {
    let mm = matchmaker();
    let (mut anna, mut boris) = (Player::new(&mm, "Anna"), Player::new(&mm, "Boris"));
    anna.online.social.friends.typed = "Boris".into();
    anna.press(FriendsButton::Add);
    boris.until("request", |online| online.social.friends.pending_len() == 1);
    assert_eq!(boris.online.social.friends.unread(), 1);
    boris.press(FriendsButton::Accept(FriendList::Top, 0));
    for player in [&mut anna, &mut boris] {
        player.until("friend", |online| online.social.friends.online_count() == 1);
        player.online.automatch_open = true;
        player.online.veto_tab = poz2_net::TeamSize::ThreeVThree;
        player.online.social.open_drawer(DrawerTab::Friends);
    }
    anna.press(FriendsButton::Invite(FriendList::Drawer, 0));
    boris.until("invitation", |online| online.social.friends.pending_len() == 1);
    assert_eq!(boris.online.social.friends.line(FriendList::Invites, 0).unwrap().name(), "Anna");
    boris.press(FriendsButton::Accept(FriendList::Invites, 0));
    assert_eq!(boris.online.veto_tab, poz2_net::TeamSize::ThreeVThree, "the War Room is not opened anew");
    for player in [&mut anna, &mut boris] {
        player.until("full party", |online| online.social.party.as_ref().is_some_and(|p| p.members.len() == 2));
        assert!(player.online.automatch_open && player.online.social.drawer_open());
    }
}

/// Whoever searches alone is told that the party they open ends it.
#[test]
fn inviting_out_of_a_search_says_that_it_ends() {
    let mut lobby = LobbyState::new(Vec::new(), "maps/test.sgb", true);
    let mut online = OnlineState::default();
    stage_friends(&mut online, 1);
    apply_button(&mut online, &mut lobby, FriendsButton::Invite(FriendList::Drawer, 0));
    let said = |online: &OnlineState| online.social.friends.note.as_ref().unwrap().0.clone();
    assert!(said(&online).ends_with("has been invited."));
    online.am_since = Some(Instant::now());
    online.social.friends.invited.clear();
    apply_button(&mut online, &mut lobby, FriendsButton::Invite(FriendList::Drawer, 0));
    assert!(said(&online).contains("Your own search ends"));
}

/// Under Options the drawer shows nothing: what comes in is news, and its field has no keys. The
/// floating Encyclopedia leaves them to it.
#[test]
fn a_window_over_the_drawer_covers_its_news_and_its_field() {
    let mut app = plain(1920.0, 1080.0);
    app.insert_resource(OptionsModalState { open: true, ..default() }).init_resource::<Encyclopedia>();
    online(&mut app).social.open_drawer(DrawerTab::Invites);
    online(&mut app).social.typing = Some(Field::FriendName);
    ask(&mut online(&mut app), 2);
    settle(&mut app);
    assert_eq!((state(&app).social.friends.unread(), state(&app).social.typing), (2, None));

    app.insert_resource(OptionsModalState::default());
    app.world_mut().resource_mut::<Encyclopedia>().open(true);
    online(&mut app).social.typing = Some(Field::FriendName);
    typed(&mut app, "bo");
    assert_eq!((state(&app).social.friends.unread(), state(&app).social.friends.typed.as_str()), (2, "bo"));
    app.world_mut().resource_mut::<Encyclopedia>().set_open(false);
    settle(&mut app);
    assert_eq!(state(&app).social.friends.unread(), 0, "now they are seen");
}

/// Somebody else's invitation slides under the pointer just before the click: nobody is answered
/// who was not read.
#[test]
fn a_click_answers_whom_the_player_saw() {
    let mut app = plain(1920.0, 1080.0);
    online(&mut app).social.open_drawer(DrawerTab::Invites);
    ask(&mut online(&mut app), 1);
    settle(&mut app);
    let waiting = |app: &App| state(app).social.friends.pending_len();
    // Not drawn yet, and drawn only just now.
    apply_message(&mut online(&mut app), invitation("Anna"));
    click(&mut app, FriendsButton::Decline(FriendList::Invites, 0));
    assert_eq!(waiting(&app), 2);
    click(&mut app, FriendsButton::Decline(FriendList::Invites, 0));
    assert_eq!(waiting(&app), 2);
    std::thread::sleep(READ_WITHIN);
    click(&mut app, FriendsButton::Decline(FriendList::Invites, 0));
    assert_eq!(waiting(&app), 1);
    assert!(state(&app).social.friends.questions.iter().all(|q| !matches!(q, Question::Party { .. })), "Anna was read");
}

/// The requests a lost connection takes away are the ones it brings back, not new ones.
#[test]
fn a_reconnect_makes_no_news() {
    let request = FriendRequestView { from_pubkey_hex: format!("{:064x}", 700), from_name: "Anna".into(), created_unix: 1 };
    let list = || DirectoryMsg::FriendsList { friends: Vec::new(), incoming_requests: vec![request.clone()] };
    let mut app = plain(1920.0, 1080.0);
    apply_message(&mut online(&mut app), list());
    online(&mut app).social.open_drawer(DrawerTab::Invites);
    settle(&mut app);
    assert_eq!(state(&app).social.friends.unread(), 0);
    online(&mut app).social.close_drawer();
    online(&mut app).social.friends.forget();
    settle(&mut app);
    apply_message(&mut online(&mut app), list());
    settle(&mut app);
    assert_eq!((state(&app).social.friends.pending_len(), state(&app).social.friends.unread()), (1, 0));
}
