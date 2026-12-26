//! The main menu: the first screen, and the way to every kind of match.
//!
//! The left column leads to Skirmish, Automatch, Custom Matches, Replays, Mods, the
//! Encyclopedia, Options and Quit. The right column gets friends into one game: host with a
//! room code to copy, or paste a friend's code and join. A match that was left while it still
//! ran is offered on top.
//!
//! The menu is a screen of its own over the lobby ([`crate::lobby`]). Its sheets (Automatch,
//! the match browser, Mods, Replays, Options) are the lobby's and open over it, so each
//! exists once and works from both.

use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::SlotController;

use crate::encyclopedia::BookButton;
use crate::keybinds::KeybindOpenButton;
use crate::lobby::online::{M78Button, M78Text, OnlineState, cancel_match, reveal_online_room, spawn_host_toggle};
use crate::lobby::rejoin::{RejoinState, drive_rejoin, feed_held_events, remember_live_match};
use crate::lobby::session_room::{
    SessionRoom, handle_room_buttons, preview_session_map, publish_session_loadout, spawn_session_room, sync_session_room,
};
use crate::lobby::widgets::{button, row, set_text, text};
use crate::lobby::{
    BRASS, BRASS_DIM, FIELD_BG, GO, GO_EDGE, GUNMETAL_PANEL, LobbyButton, LobbyState, MILITARY_BRASS, MUTED, NetMode,
    OptionsOpenButton, PANEL_BG, PAPER, ROW_BG, STEEL_BG, STEEL_EDGE, button_hover_style, close_lobby_sheets, handle_lobby_ui_and_network,
    set_display, spawn_atmosphere, spawn_paper_header, unix_now,
};
use crate::party_and_ladder::{Sheet, SocialButton};

/// Over the lobby (200), under the match room (204) and every sheet.
const MENU_Z: i32 = 203;
const NAV_W: f32 = 340.0;
const NAV_BUTTON_H: f32 = 58.0;

/// Whether the menu covers the lobby.
#[derive(Resource)]
pub(crate) struct MainMenu {
    pub shown: bool,
}

#[derive(Component)]
pub(crate) struct MainMenuRoot;

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuButton {
    /// The lobby: a match against the CPU, ready to start.
    Skirmish,
    /// The lobby of the room being hosted.
    Lobby,
    Rejoin,
    Dismiss,
    /// In the lobby: back to this menu.
    Home,
    Quit,
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuText {
    Player,
    RejoinTitle,
    RejoinLine,
    RejoinStatus,
    Lobby,
}

/// The menu's own Options and Hotkeys buttons, which it lights up under the cursor.
#[derive(Component)]
pub(crate) struct MenuSheetButton;

/// Blocks that show only while there is something in them.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuPanel {
    Rejoin,
    Search,
    Lobby,
}

pub(crate) struct MainMenuPlugin {
    /// Start on the menu.
    pub open: bool,
}

impl Plugin for MainMenuPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(MainMenu { shown: self.open })
            .insert_resource(RejoinState::load())
            .init_resource::<SessionRoom>()
            .add_systems(Startup, (spawn_main_menu, spawn_session_room))
            .add_systems(
                Update,
                (
                    handle_menu_buttons,
                    handle_room_buttons,
                    crate::lobby::online::list_self_hosted_match,
                    drive_rejoin,
                    publish_session_loadout,
                    preview_session_map,
                    sync_session_room,
                    sync_main_menu,
                )
                    .chain()
                    .after(handle_lobby_ui_and_network)
                    .after(reveal_online_room)
                    .before(crate::open_lobby_server_session),
            )
            .add_systems(
                Update,
                (feed_held_events, remember_live_match)
                    .chain()
                    .after(crate::sync_lobby_launch_and_chat)
                    .before(crate::drive_session_peer),
            );
    }
}

fn column(gap: f32) -> Node {
    Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(gap), ..default() }
}

/// The lobby banner's way back to the menu.
pub(crate) fn spawn_home_button(banner: &mut ChildBuilder<'_>) {
    button(banner, MenuButton::Home, "MAIN MENU", (), Val::Px(130.0), 36.0, 14.0, ROW_BG, BRASS);
}

pub(crate) fn spawn_main_menu(mut commands: Commands, menu: Res<MainMenu>) {
    commands
        .spawn((
            MainMenuRoot,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                display: if menu.shown { Display::Flex } else { Display::None },
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(STEEL_BG),
            FocusPolicy::Block,
            GlobalZIndex(MENU_Z),
        ))
        .with_children(|root| {
            spawn_atmosphere(root);
            root.spawn(Node {
                width: Val::Percent(94.0),
                max_width: Val::Px(1280.0),
                height: Val::Percent(92.0),
                ..column(14.0)
            })
            .with_children(|frame| {
                spawn_title(frame);
                frame
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::FlexStart,
                        column_gap: Val::Px(18.0),
                        ..default()
                    })
                    .with_children(|body| {
                        spawn_navigation(body);
                        spawn_hub(body);
                    });
            });
        });
}

fn spawn_title(frame: &mut ChildBuilder<'_>) {
    frame
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(18.0), Val::Px(10.0)),
                border: UiRect::all(Val::Px(2.0)),
                column_gap: Val::Px(12.0),
                justify_content: JustifyContent::SpaceBetween,
                ..row(12.0)
            },
            BackgroundColor(GUNMETAL_PANEL),
            BorderColor(STEEL_EDGE),
        ))
        .with_children(|banner| {
            text(banner, poz2_version::PRODUCT_BANNER, 30.0, MILITARY_BRASS, None, ());
            text(banner, "", 14.0, PAPER, None, MenuText::Player);
        });
}

fn panel(parent: &mut ChildBuilder<'_>, edge: Color, marker: impl Bundle, body: impl FnOnce(&mut ChildBuilder<'_>)) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(14.0)),
                border: UiRect::all(Val::Px(2.0)),
                flex_shrink: 0.0,
                overflow: Overflow::clip(),
                ..column(10.0)
            },
            BackgroundColor(PANEL_BG),
            BorderColor(edge),
            marker,
        ))
        .with_children(body);
}

fn spawn_navigation(body: &mut ChildBuilder<'_>) {
    body.spawn(Node { width: Val::Px(NAV_W), flex_shrink: 0.0, ..column(0.0) }).with_children(|nav| {
        panel(nav, STEEL_EDGE, (), |p| {
            let full = Val::Percent(100.0);
            let (h, big) = (NAV_BUTTON_H, 22.0);
            button(p, MenuButton::Skirmish, "SKIRMISH", (), full, h, big, GO, GO_EDGE);
            button(p, M78Button::OpenAutomatch, "AUTOMATCH", (), full, h, big, BRASS_DIM, GO_EDGE);
            button(p, M78Button::OpenBrowser, "CUSTOM MATCHES", (), full, h, big, ROW_BG, BRASS);
            let half = Val::Px((NAV_W - 32.0 - 10.0) / 2.0);
            p.spawn(row(10.0)).with_children(|r| {
                button(r, SocialButton::Open(Sheet::Party), "PARTY", (), half, h, 18.0, BRASS_DIM, GO_EDGE);
                button(r, SocialButton::Open(Sheet::Ladder), "LADDER", (), half, h, 18.0, ROW_BG, BRASS);
            });
            p.spawn(row(10.0)).with_children(|r| {
                button(r, SocialButton::Open(Sheet::Watch), "WATCH LIVE", (), half, h, 18.0, ROW_BG, BRASS);
                button(r, LobbyButton::OpenReplays, "REPLAYS", (), half, h, 18.0, ROW_BG, BRASS);
            });
            p.spawn(row(10.0)).with_children(|r| {
                button(r, LobbyButton::OpenMods, "MODS", (), half, h, 18.0, ROW_BG, BRASS);
                button(r, BookButton::Open, "ENCYCLOPEDIA", (), half, h, 16.0, ROW_BG, BRASS);
            });
            p.spawn(row(10.0)).with_children(|r| {
                button(r, (OptionsOpenButton, MenuSheetButton), "OPTIONS", (), half, h, 18.0, ROW_BG, BRASS);
                button(r, (KeybindOpenButton, MenuSheetButton), "HOTKEYS", (), half, h, 18.0, ROW_BG, BRASS);
            });
            button(p, MenuButton::Quit, "QUIT", (), full, h, 18.0, ROW_BG, STEEL_EDGE);
        });
    });
}

fn spawn_hub(body: &mut ChildBuilder<'_>) {
    body.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(14.0) })
        .with_children(|hub| {
            panel(hub, GO_EDGE, MenuPanel::Rejoin, |p| {
                text(p, "", 20.0, GO_EDGE, None, MenuText::RejoinTitle);
                text(p, "", 14.0, PAPER, None, MenuText::RejoinLine);
                p.spawn(row(10.0)).with_children(|r| {
                    button(r, MenuButton::Rejoin, "REJOIN MATCH", (), Val::Px(280.0), 52.0, 20.0, GO, GO_EDGE);
                    button(r, MenuButton::Dismiss, "Dismiss", (), Val::Px(120.0), 52.0, 14.0, ROW_BG, STEEL_EDGE);
                });
                text(p, "", 13.0, MUTED, None, MenuText::RejoinStatus);
            });
            panel(hub, GO_EDGE, MenuPanel::Search, |p| {
                p.spawn(row(10.0)).with_children(|r| {
                    r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(4.0) })
                        .with_children(|lines| {
                            text(lines, "", 20.0, GO_EDGE, None, M78Text::AmTimer);
                            text(lines, "", 13.0, MUTED, None, M78Text::AmServer);
                        });
                    button(r, M78Button::AmCancel, "CANCEL SEARCH", (), Val::Px(190.0), 48.0, 16.0, ROW_BG, GO_EDGE);
                });
            });
            panel(hub, STEEL_EDGE, (), spawn_friends);
        });
}

/// Host and copy the code, or paste one and join.
fn spawn_friends(p: &mut ChildBuilder<'_>) {
    spawn_paper_header(p, "PLAY WITH FRIENDS");
    text(p, "INVITE", 16.0, BRASS, None, ());
    text(p, "Host a match and send your friends the room code. No port forwarding needed.", 13.0, PAPER, None, ());
    p.spawn(row(8.0)).with_children(|r| {
        spawn_host_toggle(r);
        button(r, M78Button::HostMatch, "HOST MATCH", (), Val::Px(200.0), 46.0, 18.0, GO, GO_EDGE);
    });
    p.spawn(row(8.0)).with_children(|r| {
        r.spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                height: Val::Px(46.0),
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(FIELD_BG),
            BorderColor(STEEL_EDGE),
        ))
        .with_children(|field| text(field, "", 20.0, MUTED, None, M78Text::RoomCode));
        button(r, M78Button::CopyCode, "COPY CODE", (), Val::Px(200.0), 46.0, 18.0, ROW_BG, BRASS);
    });
    p.spawn((row(8.0), MenuPanel::Lobby)).with_children(|r| {
        button(r, MenuButton::Lobby, "OPEN LOBBY", (), Val::Px(200.0), 46.0, 18.0, GO, GO_EDGE);
        text(r, "", 14.0, PAPER, None, MenuText::Lobby);
    });
    text(p, "JOIN", 16.0, BRASS, None, ());
    text(p, "Copy the code your friend sent you, then click once.", 13.0, PAPER, None, ());
    p.spawn(row(8.0)).with_children(|r| {
        button(r, M78Button::PasteJoin, "PASTE & JOIN", (), Val::Px(280.0), 52.0, 20.0, GO, GO_EDGE);
    });
    text(p, "", 13.0, MUTED, None, M78Text::P2pStatus);
    text(p, "", 13.0, PAPER, None, M78Text::HostStatus);
}

pub(crate) fn handle_menu_buttons(
    clicks: Query<(&MenuButton, &Interaction), Changed<Interaction>>,
    mut menu: ResMut<MainMenu>,
    mut lobby: ResMut<LobbyState>,
    mut online: ResMut<OnlineState>,
    mut rejoin: ResMut<RejoinState>,
    mut exit: EventWriter<AppExit>,
) {
    if !lobby.open {
        return;
    }
    for (button, interaction) in &clicks {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match button {
            MenuButton::Skirmish | MenuButton::Lobby => menu.shown = false,
            MenuButton::Home => {
                close_lobby_sheets(&mut lobby);
                menu.shown = true;
            }
            MenuButton::Rejoin => {
                if online.searching() {
                    cancel_match(&mut online);
                }
                rejoin.start(&mut lobby, &mut online, unix_now());
            }
            MenuButton::Dismiss => rejoin.dismiss(&mut lobby, unix_now()),
            MenuButton::Quit => {
                exit.send(AppExit::Success);
            }
        }
    }
}

/// `2 of 4 seats have a player`, for the host of a LAN or room-code match.
fn hosted_line(lobby: &LobbyState) -> Option<String> {
    if !matches!(lobby.net, NetMode::Host(_)) {
        return None;
    }
    let slots = &lobby.lobby.slots;
    let humans = slots.iter().filter(|s| matches!(s.controller, SlotController::Human { .. })).count();
    Some(format!("{humans} of {} seats have a player. Pick the map and start there.", slots.len()))
}

/// Where the lobby stood last frame, to notice the player going somewhere.
#[derive(Default)]
pub(crate) struct Seen {
    joined: bool,
    open: bool,
}

/// What the menu shows, and when it steps aside: for a joined friend's lobby, for the lobby
/// behind a match room, and once a match starts.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync_main_menu(
    mut menu: ResMut<MainMenu>,
    lobby: Res<LobbyState>,
    online: Res<OnlineState>,
    rejoin: Res<RejoinState>,
    room: Res<SessionRoom>,
    mut seen: Local<Seen>,
    mut roots: Query<&mut Node, (With<MainMenuRoot>, Without<MenuPanel>)>,
    mut panels: Query<(&MenuPanel, &mut Node)>,
    mut buttons: Query<
        (&MenuButton, &Interaction, &mut Node, &mut BackgroundColor, &mut BorderColor),
        (Without<MainMenuRoot>, Without<MenuPanel>),
    >,
    mut sheet_buttons: Query<
        (&Interaction, &mut BackgroundColor, &mut BorderColor),
        (With<MenuSheetButton>, Without<MenuButton>),
    >,
    mut texts: Query<(&MenuText, &mut Text)>,
) {
    let joined = matches!(lobby.net, NetMode::Client { .. });
    if menu.shown && ((joined && !seen.joined) || room.minimized() || (seen.open && !lobby.open)) {
        menu.shown = false;
    }
    *seen = Seen { joined, open: lobby.open };
    let shown = menu.shown && lobby.open;
    for mut node in &mut roots {
        set_display(&mut node, shown);
    }
    let offer = rejoin.offer(&lobby, unix_now());
    for (kind, interaction, mut node, mut bg, mut edge) in &mut buttons {
        let (fill, border) = match kind {
            MenuButton::Skirmish | MenuButton::Lobby => (GO, GO_EDGE),
            MenuButton::Rejoin => (if rejoin.busy() { BRASS_DIM } else { GO }, GO_EDGE),
            MenuButton::Home => (ROW_BG, BRASS),
            MenuButton::Dismiss | MenuButton::Quit => (ROW_BG, STEEL_EDGE),
        };
        let (fill, border) = button_hover_style(fill, border, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
        set_display(&mut node, *kind != MenuButton::Rejoin || offer.is_some());
    }
    if !shown {
        return;
    }
    for (interaction, mut bg, mut edge) in &mut sheet_buttons {
        let (fill, border) = button_hover_style(ROW_BG, BRASS, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor(border));
    }
    let hosted = hosted_line(&lobby);
    for (panel, mut node) in &mut panels {
        let on = match panel {
            MenuPanel::Rejoin => offer.is_some() || !rejoin.status.is_empty(),
            MenuPanel::Search => online.searching(),
            MenuPanel::Lobby => hosted.is_some(),
        };
        set_display(&mut node, on);
    }
    for (role, mut label) in &mut texts {
        let line = match role {
            MenuText::Player => format!("Commander {}", lobby.player_name.trim()),
            MenuText::RejoinTitle if offer.is_some() => "YOUR MATCH IS STILL RUNNING".to_string(),
            MenuText::RejoinTitle => "YOUR LAST MATCH".to_string(),
            MenuText::RejoinLine => offer.as_ref().map(|o| o.line.clone()).unwrap_or_default(),
            MenuText::RejoinStatus => rejoin.status.clone(),
            MenuText::Lobby => hosted.clone().unwrap_or_default(),
        };
        set_text(&mut label, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SessionPeerBridge;
    use crate::lobby::rejoin::tests_support::offered;
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, shown, ui_app, with};
    use std::time::Instant;

    fn menu_app(w: f32, h: f32) -> App {
        let mut app = ui_app(w, h);
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .insert_resource(MainMenu { shown: true })
            .init_resource::<OnlineState>()
            .init_resource::<RejoinState>()
            .init_resource::<SessionRoom>()
            .init_resource::<SessionPeerBridge>()
            .add_event::<AppExit>()
            .add_systems(Startup, spawn_main_menu)
            .add_systems(
                Update,
                (
                    crate::lobby::online::handle_online_buttons,
                    crate::lobby::online::sync_online_ui,
                    handle_menu_buttons,
                    sync_main_menu,
                    crate::lobby::fit_lobby_button_labels,
                )
                    .chain(),
            );
        settle(&mut app);
        app
    }

    fn settle(app: &mut App) {
        for _ in 0..6 {
            app.update();
        }
    }

    fn click<T: Component + PartialEq>(app: &mut App, kind: T) {
        let found = with::<T>(app).into_iter().find(|e| app.world().get::<T>(*e) == Some(&kind)).expect("the button");
        assert!(rect_of(app.world(), found).is_some(), "the button is on screen");
        app.world_mut().entity_mut(found).insert(Interaction::Pressed);
        // Not a whole frame: without a cursor over it, Bevy's focus pass lifts the press.
        app.world_mut().run_schedule(Update);
        app.world_mut().entity_mut(found).insert(Interaction::None);
        settle(app);
    }

    fn menu_shown(app: &mut App) -> bool {
        let root = with::<MainMenuRoot>(app)[0];
        app.world().get::<Node>(root).unwrap().display == Display::Flex
    }

    fn check_layout(app: &mut App, w: f32, h: f32, what: &str) -> usize {
        let k = 1.0 / app.world().resource::<UiScale>().0;
        let screen = Rect::new(0.0, 0.0, w * k, h * k);
        let mut boxes: Vec<Rect> = Vec::new();
        for e in with::<Button>(app) {
            let Some(rect) = rect_of(app.world(), e) else { continue };
            assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h} {what}: {rect:?} off screen");
            for other in &boxes {
                assert!(!overlap(rect, *other), "{w}x{h} {what}: {rect:?} over {other:?}");
            }
            boxes.push(rect);
        }
        // Labels stay on screen and clear of each other and of buttons they do not caption.
        let labels: Vec<(Entity, Rect)> = with::<Text>(app)
            .into_iter()
            .filter(|e| shown(app.world(), *e) && !app.world().get::<Text>(*e).unwrap().0.is_empty())
            .filter_map(|e| Some((e, rect_of(app.world(), e)?)))
            .collect();
        for (i, (e, rect)) in labels.iter().enumerate() {
            let line = &app.world().get::<Text>(*e).unwrap().0;
            assert!(screen.contains(rect.min) && screen.contains(rect.max), "{w}x{h} {what}: '{line}' off screen");
            for (_, other) in &labels[i + 1..] {
                assert!(!overlap(*rect, *other), "{w}x{h} {what}: '{line}' overlaps {other:?}");
            }
            let caption = app.world().get::<Parent>(*e).is_some_and(|p| app.world().get::<Button>(p.get()).is_some());
            assert!(caption || boxes.iter().all(|b| !overlap(*rect, *b)), "{w}x{h} {what}: '{line}' on a button");
        }
        assert_eq!(cut_texts(app), Vec::<String>::new(), "{w}x{h} {what}");
        assert_eq!(flat_boxes(app), Vec::<String>::new(), "{w}x{h} {what}");
        boxes.len()
    }

    /// Bare, and with every optional block and the longest lines at once.
    #[test]
    fn the_menu_fits_every_window() {
        for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)] {
            let mut app = menu_app(w, h);
            let bare = check_layout(&mut app, w, h, "bare");
            assert!(bare >= 12, "{w}x{h}: {bare} buttons");

            app.insert_resource(offered("4v4", "8p_general_mud"));
            app.world_mut().resource_mut::<LobbyState>().player_name = "Oberstleutnant Longname".into();
            let mut online = app.world_mut().resource_mut::<OnlineState>();
            online.room_code = Some(format!("POZ2-{}", "K7QX".repeat(24)));
            online.p2p_status = "Copy the host's room code (POZ2-...) or paste it into the address field (Ctrl+V), \
                then Join Room Code."
                .into();
            online.host_status = "Hosting on this machine (ports 7777 and 7778). Players find it at your address; \
                from outside your network use a private room code."
                .into();
            online.am_since = Some(Instant::now());
            online.matchmaker = "community-matchmaker.example.org:7780".into();
            settle(&mut app);
            for e in with::<MenuPanel>(&mut app) {
                if app.world().get::<MenuPanel>(e) != Some(&MenuPanel::Lobby) {
                    assert!(rect_of(app.world(), e).is_some(), "{w}x{h}: every block shows");
                }
            }
            assert_eq!(check_layout(&mut app, w, h, "full"), bare + 4, "{w}x{h}: rejoin, dismiss, cancel, copy");
        }
    }

    #[test]
    fn every_destination_is_one_click_away() {
        let mut app = menu_app(1920.0, 1080.0);
        for want in [LobbyButton::OpenReplays, LobbyButton::OpenMods] {
            let found = with::<LobbyButton>(&mut app)
                .into_iter()
                .any(|e| app.world().get::<LobbyButton>(e) == Some(&want) && rect_of(app.world(), e).is_some());
            assert!(found, "{want:?}");
        }
        let books = with::<BookButton>(&mut app);
        assert!(books.len() == 1 && app.world().get::<BookButton>(books[0]) == Some(&BookButton::Open));
        assert!(rect_of(app.world(), books[0]).is_some(), "the encyclopedia");
        click(&mut app, M78Button::HostPublic);
        assert!(app.world().resource::<OnlineState>().host_public);
        click(&mut app, M78Button::HostPrivate);
        assert!(!app.world().resource::<OnlineState>().host_public);
        for sheet in [with::<OptionsOpenButton>(&mut app), with::<KeybindOpenButton>(&mut app)] {
            assert!(sheet.iter().any(|e| rect_of(app.world(), *e).is_some()));
        }
        click(&mut app, MenuButton::Skirmish);
        assert!(!menu_shown(&mut app), "Skirmish uncovers the lobby");
        app.world_mut().resource_mut::<MainMenu>().shown = true;
        settle(&mut app);
        click(&mut app, MenuButton::Quit);
        assert_eq!(app.world().resource::<Events<AppExit>>().len(), 1);
    }

    /// The banner disappears with its match, and the menu steps aside when a match starts.
    #[test]
    fn dismiss_and_match_start_clear_the_menu() {
        let mut app = menu_app(1920.0, 1080.0);
        app.insert_resource(offered("1v1", "4p_semois"));
        settle(&mut app);
        click(&mut app, MenuButton::Dismiss);
        let banner = with::<MenuPanel>(&mut app)
            .into_iter()
            .find(|e| app.world().get::<MenuPanel>(*e) == Some(&MenuPanel::Rejoin))
            .unwrap();
        assert!(rect_of(app.world(), banner).is_none());

        app.world_mut().resource_mut::<LobbyState>().open = false;
        settle(&mut app);
        assert!(!menu_shown(&mut app));
        app.world_mut().resource_mut::<LobbyState>().open = true;
        settle(&mut app);
        assert!(!menu_shown(&mut app), "the lobby opened in a match is the lobby");
    }
}
