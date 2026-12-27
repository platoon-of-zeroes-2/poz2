//! The main menu: the first screen, and the way to every kind of match.
//!
//! The left column leads to Skirmish, Automatch, Custom Matches, Replays, Mods, the
//! Encyclopedia, Options and Quit. The middle says what is new and links to the community
//! ([`whats_new`]). The right column gets friends into one game: host with a
//! room code to copy, or paste a friend's code and join. A match that was left while it still
//! ran is offered on top.
//!
//! The menu is a screen of its own over the lobby ([`crate::lobby`]). Its sheets (Automatch,
//! the match browser, Mods, Replays, Options) are the lobby's and open over it, so each
//! exists once and works from both.

pub(crate) mod steel;
mod whats_new;

use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use poz2_net::SlotController;

use self::steel::{light_steel_buttons, steel_button, steel_panel};
use self::whats_new::{LinkOpener, handle_community_links, paint_community_links, spawn_whats_new};
use crate::encyclopedia::BookButton;
use crate::keybinds::KeybindOpenButton;
use crate::lobby::online::{M78Button, M78Text, OnlineState, cancel_match, reveal_online_room, spawn_room_code};
use crate::lobby::profile_setup::{ProfileSetup, drive_profile_setup, spawn_profile_setup, sync_profile_ui};
use crate::lobby::rejoin::{RejoinState, drive_rejoin, feed_held_events, remember_live_match};
use crate::lobby::session_room::{
    SessionRoom, handle_room_buttons, preview_session_map, publish_session_loadout, spawn_session_room, sync_session_room,
};
use crate::lobby::start_countdown::{handle_countdown_button, spawn_countdown_bar, sync_countdown_bar};
use crate::lobby::widgets::{button, row, set_text, text};
use crate::lobby::{
    BRASS, BRASS_DIM, GO, GO_EDGE, LobbyButton, LobbyState, MILITARY_BRASS, MUTED, NetMode,
    OptionsOpenButton, PAPER, ROW_BG, STEEL_BG, STEEL_EDGE, button_hover_style, close_lobby_sheets, handle_lobby_ui_and_network,
    set_display, spawn_atmosphere, spawn_paper_header, unix_now,
};
use crate::party_and_ladder::{Sheet, SocialButton};

/// Over the lobby (200), under the match room (204) and every sheet.
const MENU_Z: i32 = 203;
const NAV_W: f32 = 340.0;
const NAV_BUTTON_H: f32 = 58.0;
const PANEL_PAD: f32 = 14.0;
const PANEL_GAP: f32 = 10.0;
/// Eight rows of buttons in their panel.
const NAV_ROWS: f32 = 8.0;
const NAV_H: f32 = NAV_ROWS * NAV_BUTTON_H + (NAV_ROWS - 1.0) * PANEL_GAP + 2.0 * (PANEL_PAD + 2.0);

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
            .init_resource::<ProfileSetup>()
            .init_resource::<LinkOpener>()
            .add_systems(Startup, (spawn_main_menu, spawn_session_room, spawn_profile_setup, spawn_countdown_bar))
            .add_systems(
                Update,
                (
                    handle_menu_buttons,
                    handle_room_buttons,
                    handle_countdown_button,
                    crate::lobby::online::list_self_hosted_match,
                    drive_rejoin,
                    publish_session_loadout,
                    preview_session_map,
                    sync_session_room,
                    sync_countdown_bar,
                    sync_main_menu,
                    drive_profile_setup,
                    sync_profile_ui,
                )
                    .chain()
                    .after(handle_lobby_ui_and_network)
                    .after(reveal_online_room)
                    .before(crate::open_lobby_server_session),
            )
            .add_systems(
                Update,
                (handle_community_links, paint_community_links, light_steel_buttons).after(handle_menu_buttons),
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
                max_width: Val::Px(1640.0),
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
                        spawn_whats_new(body);
                        spawn_hub(body);
                    });
            });
        });
}

fn spawn_title(frame: &mut ChildBuilder<'_>) {
    let node = Node {
        padding: UiRect::axes(Val::Px(18.0), Val::Px(10.0)),
        justify_content: JustifyContent::SpaceBetween,
        ..row(12.0)
    };
    steel_panel(frame, node, STEEL_EDGE, (), |banner| {
        text(banner, poz2_version::PRODUCT_BANNER, 30.0, MILITARY_BRASS, None, ());
        text(banner, "", 14.0, PAPER, None, MenuText::Player);
    });
}

fn panel(parent: &mut ChildBuilder<'_>, edge: Color, marker: impl Bundle, body: impl FnOnce(&mut ChildBuilder<'_>)) {
    let node = Node {
        width: Val::Percent(100.0),
        padding: UiRect::all(Val::Px(PANEL_PAD)),
        flex_shrink: 0.0,
        overflow: Overflow::clip(),
        ..column(PANEL_GAP)
    };
    steel_panel(parent, node, edge, marker, body);
}

fn spawn_navigation(body: &mut ChildBuilder<'_>) {
    body.spawn(Node { width: Val::Px(NAV_W), flex_shrink: 0.0, ..column(0.0) }).with_children(|nav| {
        panel(nav, STEEL_EDGE, (), |p| {
            let full = Val::Percent(100.0);
            let (h, big) = (NAV_BUTTON_H, 22.0);
            steel_button(p, MenuButton::Skirmish, "SKIRMISH", full, h, big, GO, GO_EDGE);
            steel_button(p, M78Button::OpenAutomatch, "AUTOMATCH", full, h, big, BRASS_DIM, GO_EDGE);
            steel_button(p, M78Button::OpenBrowser, "CUSTOM MATCHES", full, h, big, ROW_BG, BRASS);
            let half = Val::Px((NAV_W - 32.0 - 10.0) / 2.0);
            p.spawn(row(10.0)).with_children(|r| {
                steel_button(r, SocialButton::Open(Sheet::Party), "PARTY", half, h, 18.0, BRASS_DIM, GO_EDGE);
                steel_button(r, SocialButton::Open(Sheet::Ladder), "LADDER", half, h, 18.0, ROW_BG, BRASS);
            });
            p.spawn(row(10.0)).with_children(|r| {
                steel_button(r, SocialButton::Open(Sheet::Watch), "WATCH LIVE", half, h, 18.0, ROW_BG, BRASS);
                steel_button(r, LobbyButton::OpenReplays, "REPLAYS", half, h, 18.0, ROW_BG, BRASS);
            });
            p.spawn(row(10.0)).with_children(|r| {
                steel_button(r, LobbyButton::OpenMods, "MODS", half, h, 18.0, ROW_BG, BRASS);
                steel_button(r, BookButton::Open, "ENCYCLOPEDIA", half, h, 15.0, ROW_BG, BRASS);
            });
            p.spawn(row(10.0)).with_children(|r| {
                steel_button(r, (OptionsOpenButton, MenuSheetButton), "OPTIONS", half, h, 18.0, ROW_BG, BRASS);
                steel_button(r, (KeybindOpenButton, MenuSheetButton), "HOTKEYS", half, h, 18.0, ROW_BG, BRASS);
            });
            steel_button(p, MenuButton::Quit, "QUIT", full, h, 18.0, ROW_BG, STEEL_EDGE);
        });
    });
}

fn spawn_hub(body: &mut ChildBuilder<'_>) {
    // A little wider than the news: at 1280x720 its status lines need the room.
    body.spawn(Node { flex_grow: 1.2, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(12.0) })
        .with_children(|hub| {
            panel(hub, GO_EDGE, MenuPanel::Rejoin, |p| {
                text(p, "", 20.0, GO_EDGE, None, MenuText::RejoinTitle);
                text(p, "", 14.0, PAPER, None, MenuText::RejoinLine);
                p.spawn(row(10.0)).with_children(|r| {
                    steel_button(r, MenuButton::Rejoin, "REJOIN MATCH", Val::Px(280.0), 52.0, 20.0, GO, GO_EDGE);
                    steel_button(r, MenuButton::Dismiss, "Dismiss", Val::Px(120.0), 52.0, 14.0, ROW_BG, STEEL_EDGE);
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
                    steel_button(r, M78Button::AmCancel, "CANCEL SEARCH", Val::Px(190.0), 48.0, 16.0, ROW_BG, GO_EDGE);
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
        for (kind, label) in [(M78Button::HostPublic, "Host Public"), (M78Button::HostPrivate, "Host Private")] {
            steel_button(r, kind, label, Val::Px(110.0), 36.0, 13.0, ROW_BG, STEEL_EDGE);
        }
        steel_button(r, M78Button::HostMatch, "HOST MATCH", Val::Px(200.0), 46.0, 18.0, GO, GO_EDGE);
    });
    p.spawn(row(8.0)).with_children(|r| {
        spawn_room_code(r, 46.0, 16.0);
        steel_button(r, M78Button::CopyCode, "COPY CODE", Val::Px(200.0), 46.0, 18.0, ROW_BG, BRASS);
    });
    p.spawn((row(8.0), MenuPanel::Lobby)).with_children(|r| {
        steel_button(r, MenuButton::Lobby, "OPEN LOBBY", Val::Px(200.0), 46.0, 18.0, GO, GO_EDGE);
        text(r, "", 14.0, PAPER, None, MenuText::Lobby);
    });
    text(p, "JOIN", 16.0, BRASS, None, ());
    p.spawn(row(12.0)).with_children(|r| {
        steel_button(r, M78Button::PasteJoin, "PASTE & JOIN", Val::Px(280.0), 52.0, 20.0, GO, GO_EDGE);
        r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(0.0) })
            .with_children(|line| text(line, "Copy the code your friend sent you, then click once.", 13.0, PAPER, None, ()));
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
    // A connection alone is no seat: until the host lets the player in, how the join goes is told
    // here.
    let joined = matches!(&lobby.net, NetMode::Client { client, .. } if client.has_joined());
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
            MenuText::Player => {
                let mark = if online.verified() { " \u{2605}" } else { "" };
                format!("{}{mark}", lobby.player_name.trim())
            }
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
    use crate::lobby::profile_setup::ProfileSetupRoot;
    use super::steel::{SteelButton, SteelCaption, SteelLip, SteelRivet, SteelSlate};
    use super::whats_new::{CommunityLink, LinkNote, WhatsNewPanel};
    use crate::ui_chrome::{Chrome, Plate};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    const WINDOWS: [(f32, f32); 3] = [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)];

    fn menu_app(w: f32, h: f32) -> App {
        with_menu(ui_app(w, h))
    }

    fn with_menu(mut app: App) -> App {
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .insert_resource(MainMenu { shown: true })
            .init_resource::<OnlineState>()
            .init_resource::<RejoinState>()
            .init_resource::<SessionRoom>()
            .init_resource::<SessionPeerBridge>()
            .insert_resource(LinkOpener(Box::new(|_| Ok(()))))
            .add_event::<AppExit>()
            .add_systems(Startup, spawn_main_menu)
            .add_systems(
                Update,
                (
                    crate::lobby::online::handle_online_buttons,
                    crate::lobby::online::sync_online_ui,
                    handle_menu_buttons,
                    sync_main_menu,
                    handle_community_links,
                    paint_community_links,
                    light_steel_buttons,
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
            assert!(bare >= 12 + CommunityLink::ALL.len(), "{w}x{h}: {bare} buttons");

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

    /// The two columns, the title and the corner buttons all keep clear of the news panel, and
    /// every line of it is inside.
    #[test]
    fn the_news_panel_stands_between_the_columns() {
        for (w, h) in WINDOWS {
            let mut app = ui_app(w, h);
            app.add_systems(Startup, |mut commands: Commands| {
                for place in 0..3 {
                    crate::asset_packer_ui::spawn_menu_corner_button(&mut commands, place, Name::new("corner"), "CORNER");
                }
            });
            let mut app = with_menu(app);
            for e in with::<crate::asset_packer_ui::MenuCornerButton>(&mut app) {
                app.world_mut().get_mut::<Node>(e).unwrap().display = Display::Flex;
            }
            settle(&mut app);
            check_layout(&mut app, w, h, "with the corner buttons");

            let panel = with::<WhatsNewPanel>(&mut app)[0];
            let news = rect_of(app.world(), panel).expect("the panel shows");
            assert!(news.width() >= 440.0 && news.height() >= NAV_H - 1.0, "{w}x{h}: {news:?}");
            let place = |app: &mut App, kind: MenuButton| {
                let e = with::<MenuButton>(app).into_iter().find(|e| app.world().get(*e) == Some(&kind)).unwrap();
                rect_of(app.world(), e).unwrap()
            };
            let (first, last) = (place(&mut app, MenuButton::Skirmish), place(&mut app, MenuButton::Quit));
            assert!(first.max.x < news.min.x, "{w}x{h}: beside the navigation");
            assert!(news.min.y <= first.min.y && last.max.y <= news.max.y, "{w}x{h}: as tall as the navigation");

            let mut inside = 0;
            for e in with::<Button>(&mut app).into_iter().chain(with::<Text>(&mut app)) {
                let Some(rect) = rect_of(app.world(), e) else { continue };
                let mut up = Some(e);
                while up.is_some_and(|u| u != panel) {
                    up = up.and_then(|u| app.world().get::<Parent>(u)).map(Parent::get);
                }
                if up.is_some() {
                    inside += 1;
                    assert!(news.contains(rect.min) && news.contains(rect.max), "{w}x{h}: {rect:?} sticks out");
                } else {
                    assert!(!overlap(news, rect), "{w}x{h}: {rect:?} on the news panel");
                }
            }
            // Title, release, five highlights of two lines, the heading, the note, five links.
            assert_eq!(inside, 2 + 10 + 2 + 2 * CommunityLink::ALL.len(), "{w}x{h}");
        }
    }

    #[test]
    fn a_click_on_a_link_opens_its_page() {
        let opened = Arc::new(Mutex::new(Vec::<String>::new()));
        for (w, h) in WINDOWS {
            let mut app = menu_app(w, h);
            let log = opened.clone();
            app.insert_resource(LinkOpener(Box::new(move |url| {
                log.lock().unwrap().push(url.to_string());
                Ok(())
            })));
            for link in CommunityLink::ALL {
                click(&mut app, link);
                assert_eq!(std::mem::take(&mut *opened.lock().unwrap()), [link.url()], "{w}x{h}: once");
                let note = with::<LinkNote>(&mut app)[0];
                assert!(app.world().get::<Text>(note).unwrap().0.contains(&link.url()));
                check_layout(&mut app, w, h, "after a link");
            }
            // Without a browser the address is there to type.
            app.insert_resource(LinkOpener(Box::new(|_| Err(std::io::Error::other("no browser")))));
            click(&mut app, CommunityLink::ReleaseNotes);
            let note = with::<LinkNote>(&mut app)[0];
            let line = app.world().get::<Text>(note).unwrap().0.clone();
            assert!(line.starts_with("Could not") && line.contains(&CommunityLink::ReleaseNotes.url()), "{line}");
            check_layout(&mut app, w, h, "no browser");
        }
    }

    /// Every button is a retail plate, dark and heavy, whose edges are drawn at the window's
    /// own resolution: a rim, a bevel as broad as the screen asks and rivets.
    #[test]
    fn the_menu_buttons_are_bevelled_steel_with_sharp_edges() {
        for (w, h) in WINDOWS {
            let mut app = menu_app(w, h);
            let buttons = with::<Button>(&mut app);
            for &e in &buttons {
                let world = app.world();
                assert!(world.get::<SteelButton>(e).is_some());
                assert_eq!(world.get::<Chrome>(e), Some(&Chrome::Auto), "the plate of its state");
                let Some(plate) = rect_of(world, e) else { continue };
                let parts = world.get::<Children>(e).unwrap();
                let lips = |lip| parts.iter().filter(move |p| world.get::<SteelLip>(**p) == Some(&lip));
                assert_eq!((lips(SteelLip::Upper).count(), lips(SteelLip::Lower).count()), (2, 2));
                for part in parts.iter().filter(|p| world.get::<SteelCaption>(**p).is_none()) {
                    assert!(world.get::<ImageNode>(*part).is_none(), "no sprite on an edge");
                    assert_eq!(world.get::<FocusPolicy>(*part), Some(&FocusPolicy::Pass));
                    if let Some(rect) = rect_of(world, *part) {
                        // A pixel of the window, however few of the layout's that is.
                        let plate = plate.inflate(1.3);
                        assert!(plate.contains(rect.min) && plate.contains(rect.max), "{w}x{h}: {plate:?} {rect:?}");
                    }
                }
                let caption = parts.iter().find(|p| world.get::<SteelCaption>(**p).is_some()).unwrap();
                let caption = rect_of(world, *caption).expect("its caption");
                for rivet in parts.iter().filter(|p| world.get::<SteelRivet>(**p).is_some()) {
                    let rivet = rect_of(world, *rivet).expect("a rivet");
                    assert!(!overlap(rivet, caption), "{w}x{h}: a rivet in the caption: {rivet:?} {caption:?}");
                }
            }
            let skirmish = buttons.into_iter().find(|e| app.world().get(*e) == Some(&MenuButton::Skirmish)).unwrap();
            let lip = |app: &App, which| {
                let parts = app.world().get::<Children>(skirmish).unwrap();
                let lip = parts.iter().find(|e| app.world().get::<SteelLip>(**e) == Some(&which)).unwrap();
                app.world().get::<BackgroundColor>(*lip).unwrap().0
            };
            let (lit, shaded) = (lip(&app, SteelLip::Upper), lip(&app, SteelLip::Lower));
            assert!(lit.to_srgba().red > 0.9 && shaded.to_srgba().red < 0.1, "light from above");
            for (interaction, upper) in [(Interaction::Pressed, shaded), (Interaction::None, lit)] {
                app.world_mut().entity_mut(skirmish).insert(interaction);
                app.world_mut().run_schedule(Update);
                assert_eq!(lip(&app, SteelLip::Upper), upper, "{interaction:?}");
            }
        }
    }

    /// The frames of the panels are the riveted retail plate, whose bright middle seam lies
    /// under a dark slate and never behind text.
    #[test]
    fn the_menu_panels_have_a_riveted_frame_round_a_dark_slate() {
        for (w, h) in WINDOWS {
            let mut app = menu_app(w, h);
            let slates = with::<SteelSlate>(&mut app);
            assert!(slates.len() >= 4, "the title, the buttons, the news and the friends");
            for slate in slates {
                let world = app.world();
                let frame = world.get::<Parent>(slate).unwrap().get();
                let (Some(sheet), Some(outer)) = (rect_of(world, slate), rect_of(world, frame)) else { continue };
                assert_eq!(world.get::<Chrome>(frame), Some(&Chrome::Plate(Plate::Panel)));
                assert_eq!(world.get::<Children>(frame).unwrap()[0], slate, "everything else lies on it");
                for gap in [sheet.min - outer.min, outer.max - sheet.max] {
                    assert!((gap - Vec2::splat(8.0)).abs().max_element() < 2.5, "{w}x{h}: {gap}");
                }
                let fill = world.get::<BackgroundColor>(slate).unwrap().0.to_srgba();
                assert!(fill.red.max(fill.green).max(fill.blue) < 0.1 && fill.alpha > 0.95, "{fill:?}");
            }
        }
    }

    /// The first-launch window covers the whole menu, the news panel included.
    #[test]
    fn the_profile_window_stacks_over_the_menu() {
        for (w, h) in WINDOWS {
            let mut app = ui_app(w, h);
            app.init_resource::<ProfileSetup>()
                .add_systems(Startup, spawn_profile_setup)
                .add_systems(Update, sync_profile_ui);
            let mut app = with_menu(app);
            app.world_mut().resource_mut::<ProfileSetup>().open = true;
            settle(&mut app);
            let k = 1.0 / app.world().resource::<UiScale>().0;
            let modal = with::<ProfileSetupRoot>(&mut app)[0];
            let scrim = rect_of(app.world(), modal).expect("the window shows");
            assert!(scrim.width() >= w * k - 1.0 && scrim.height() >= h * k - 1.0, "{w}x{h}: {scrim:?}");
            assert_eq!(app.world().get::<FocusPolicy>(modal), Some(&FocusPolicy::Block), "no click falls through");
            let menu = with::<MainMenuRoot>(&mut app)[0];
            let level = |e| app.world().get::<GlobalZIndex>(e).unwrap().0;
            assert!(level(modal) > level(menu), "{w}x{h}");
        }
    }
}
