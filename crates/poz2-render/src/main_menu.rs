//! The main menu: the first screen, and the way to every kind of match.
//!
//! The left column leads to Automatch, Skirmish, Custom Matches, Replays, Mods, the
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

use self::steel::{light_steel_buttons, ranked_button, steel_button, steel_panel};
use self::whats_new::{LinkOpener, handle_community_links, paint_community_links, spawn_whats_new};
use crate::encyclopedia::BookButton;
use crate::keybinds::KeybindOpenButton;
use crate::lobby::online::{M78Button, M78Text, OnlineState, cancel_match, reveal_online_room, spawn_room_code};
use crate::lobby::profile_setup::{ProfileSetup, drive_profile_setup, spawn_profile_setup, sync_profile_ui};
use crate::lobby::rejoin::{RejoinState, drive_rejoin, feed_held_events, remember_live_match};
use crate::lobby::search_bar::{answer_call, make_room, press_bar_buttons, spawn_search_bar, sync_search_bar};
use crate::lobby::seat_names::sync_seat_names;
use crate::replay_takeover::{press_takeover_buttons, show_replay_details};
use crate::lobby::session_room::{SessionRoom, publish_session_loadout};
use crate::lobby::session_view::{sync_session_panels, sync_session_view};
use crate::lobby::start_countdown::{handle_countdown_button, spawn_countdown_bar, sync_countdown_bar};
use crate::lobby::widgets::{button, row, set_text, text};
use crate::lobby::{
    BRASS, BRASS_DIM, GO, GO_EDGE, LobbyButton, LobbyState, MILITARY_BRASS, MUTED, NetMode,
    OptionsOpenButton, PAPER, ROW_BG, STEEL_BG, STEEL_EDGE, button_hover_style, close_lobby_sheets, handle_lobby_ui_and_network,
    set_display, spawn_atmosphere, spawn_paper_header, unix_now,
};
use crate::party_and_ladder::{Sheet, SocialButton};
use crate::ui_chrome::Rank;

/// Over the lobby (200), under every sheet.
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
            .add_systems(Startup, (spawn_main_menu, spawn_search_bar, spawn_profile_setup, spawn_countdown_bar))
            .add_systems(
                Update,
                (
                    handle_menu_buttons,
                    press_bar_buttons,
                    handle_countdown_button,
                    crate::lobby::online::list_self_hosted_match,
                    drive_rejoin,
                    sync_session_view,
                    answer_call,
                    publish_session_loadout,
                    (sync_session_panels, sync_seat_names).chain(),
                    (press_takeover_buttons, show_replay_details).chain(),
                    sync_countdown_bar,
                    sync_main_menu,
                    sync_search_bar,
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
                (handle_community_links, paint_community_links, light_steel_buttons, make_room.after(sync_search_bar))
                    .after(handle_menu_buttons),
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
            ranked_button(p, M78Button::OpenAutomatch, "AUTOMATCH", full, h, 24.0, Rank::Hero);
            ranked_button(p, MenuButton::Skirmish, "SKIRMISH", full, h, big, Rank::Play);
            ranked_button(p, M78Button::OpenBrowser, "CUSTOM MATCHES", full, h, big, Rank::Play);
            let half = Val::Px((NAV_W - 32.0 - 10.0) / 2.0);
            p.spawn(row(10.0)).with_children(|r| {
                ranked_button(r, SocialButton::Open(Sheet::Party), "PARTY", half, h, 16.0, Rank::Utility);
                ranked_button(r, SocialButton::Open(Sheet::Ladder), "LADDER", half, h, 16.0, Rank::Utility);
            });
            p.spawn(row(10.0)).with_children(|r| {
                ranked_button(r, SocialButton::Open(Sheet::Watch), "WATCH LIVE", half, h, 16.0, Rank::Utility);
                ranked_button(r, LobbyButton::OpenReplays, "REPLAYS", half, h, 16.0, Rank::Utility);
            });
            p.spawn(row(10.0)).with_children(|r| {
                ranked_button(r, LobbyButton::OpenMods, "MODS", half, h, 16.0, Rank::Utility);
                ranked_button(r, BookButton::Open, "ENCYCLOPEDIA", half, h, 16.0, Rank::Utility);
            });
            p.spawn(row(10.0)).with_children(|r| {
                ranked_button(r, (OptionsOpenButton, MenuSheetButton), "OPTIONS", half, h, 16.0, Rank::Utility);
                ranked_button(r, (KeybindOpenButton, MenuSheetButton), "HOTKEYS", half, h, 16.0, Rank::Utility);
            });
            ranked_button(p, MenuButton::Quit, "QUIT", full, h, 18.0, Rank::Quit);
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
            panel(hub, STEEL_EDGE, (), spawn_friends);
        });
}

/// Host and copy the code, or paste one and join.
fn spawn_friends(p: &mut ChildBuilder<'_>) {
    spawn_paper_header(p, "PLAY WITH FRIENDS");
    p.spawn(Node { justify_content: JustifyContent::SpaceBetween, ..row(8.0) }).with_children(|r| {
        text(r, "INVITE", 16.0, BRASS, None, ());
        steel_button(r, SocialButton::Open(Sheet::Friends), "FRIENDS LIST", Val::Px(150.0), 28.0, 13.0, ROW_BG, BRASS);
    });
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

/// What the menu shows, and when it steps aside: for a joined friend's lobby and once a match
/// starts. ([`sync_session_view`] opens the lobby of a server's match.)
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync_main_menu(
    mut menu: ResMut<MainMenu>,
    lobby: Res<LobbyState>,
    online: Res<OnlineState>,
    rejoin: Res<RejoinState>,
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
    if menu.shown && ((joined && !seen.joined) || (seen.open && !lobby.open)) {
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
        set_display(&mut node, match kind {
            MenuButton::Rejoin => offer.is_some(),
            // A server's match is left with its own button.
            MenuButton::Home => lobby.session_view.is_none(),
            _ => true,
        });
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
    use crate::lobby::search_bar::{BarButton, SEARCH_BAR_H, SearchBar};
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, plate_of, rect_of, shown, ui_app, with};
    use crate::lobby::profile_setup::ProfileSetupRoot;
    use super::steel::{SteelButton, SteelCaption};
    use super::whats_new::{CommunityLink, LinkNote, WhatsNewPanel};
    use crate::ui_chrome::{Chrome, Plate};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    const SCREENS: [(f32, f32); 4] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];
    const WINDOWS: [(f32, f32); 3] = [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)];

    fn menu_app(w: f32, h: f32) -> App {
        with_menu(ui_app(w, h))
    }

    fn with_menu(mut app: App) -> App {
        app.insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
            .insert_resource(MainMenu { shown: true })
            .init_resource::<OnlineState>()
            .init_resource::<RejoinState>()
            .init_resource::<SessionPeerBridge>()
            .insert_resource(LinkOpener(Box::new(|_| Ok(()))))
            .add_event::<AppExit>()
            .add_systems(Startup, (spawn_main_menu, spawn_search_bar))
            .add_systems(
                Update,
                (
                    crate::lobby::online::handle_online_buttons,
                    crate::lobby::online::sync_online_ui,
                    handle_menu_buttons,
                    press_bar_buttons,
                    sync_main_menu,
                    sync_search_bar,
                    make_room,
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

    /// Automatch, at the top of the column.
    fn nav_first(app: &mut App) -> Rect {
        let found = with::<M78Button>(app).into_iter().find(|e| app.world().get(*e) == Some(&M78Button::OpenAutomatch));
        rect_of(app.world(), found.expect("Automatch")).expect("on screen")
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
            online.p2p_status = "The lookup server does not answer, so the short code cannot be read; ask your friend \
                for the long one (POZ2-...)."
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
            assert_eq!(check_layout(&mut app, w, h, "full"), bare + 6, "{w}x{h}: rejoin, dismiss, copy, the search bar's three");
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
            let (first, last) = (nav_first(&mut app), place(&mut app, MenuButton::Quit));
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

    /// One rank, one plate, whatever a painter writes: brass for Automatch alone, a stripe on the
    /// other ways to play, and the same matte steel on everything else. All of them are drawn in
    /// code, sharp at 4K, and none is a retail sprite with rivets.
    #[test]
    fn the_menu_buttons_wear_the_steel_of_their_rank() {
        for (w, h) in SCREENS {
            let mut app = menu_app(w, h);
            // Party is lit in the online painter's colours; the plate does not follow.
            settle(&mut app);
            let mut ranks: Vec<(String, Rank)> = Vec::new();
            for e in with::<SteelButton>(&mut app) {
                let world = app.world();
                let parts = world.get::<Children>(e).unwrap();
                assert_eq!(parts.len(), 1, "a caption and nothing else: no rivets, no seams");
                assert!(world.get::<SteelCaption>(parts[0]).is_some());
                assert_eq!(world.get::<Node>(e).unwrap().border, UiRect::DEFAULT, "the plate has its own edge");
                if let Some(Chrome::Steel(rank)) = world.get::<Chrome>(e) {
                    ranks.push((world.get::<Text>(parts[0]).unwrap().0.clone(), *rank));
                }
            }
            let of = |rank| ranks.iter().filter(|(_, r)| *r == rank).map(|(name, _)| name.as_str()).collect::<Vec<_>>();
            assert_eq!(of(Rank::Hero), ["AUTOMATCH"]);
            assert_eq!(of(Rank::Play), ["SKIRMISH", "CUSTOM MATCHES"]);
            let rest = ["PARTY", "LADDER", "WATCH LIVE", "REPLAYS", "MODS", "ENCYCLOPEDIA", "OPTIONS", "HOTKEYS"];
            assert_eq!(of(Rank::Utility), rest);
            assert_eq!(of(Rank::Quit), ["QUIT"]);
            for e in with::<SteelButton>(&mut app) {
                let plate = plate_of(&app, e);
                assert!(plate.is_none_or(|plate| Plate::FORGED.contains(&plate)), "{plate:?} is a stretched sprite");
            }
        }
    }

    #[test]
    fn the_brass_button_glows_and_quit_reddens_only_under_the_pointer() {
        let mut app = menu_app(1920.0, 1080.0);
        let hero = with::<M78Button>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&M78Button::OpenAutomatch));
        let hero = hero.unwrap();
        let glow = |app: &App| app.world().get::<BoxShadow>(hero).unwrap().color;
        assert_eq!(glow(&app).alpha(), 0.0);
        app.world_mut().entity_mut(hero).insert(Interaction::Hovered);
        app.world_mut().run_schedule(Update);
        assert!(glow(&app).alpha() > 0.2, "warm light round the brass");
        app.world_mut().entity_mut(hero).insert(Interaction::None);
        app.world_mut().run_schedule(Update);
        assert_eq!(glow(&app).alpha(), 0.0);
    }

    #[test]
    fn the_menu_panels_are_dark_sheets_in_riveted_frames() {
        for (w, h) in WINDOWS {
            let mut app = menu_app(w, h);
            let sheets = with::<Chrome>(&mut app);
            let sheets = sheets.into_iter().filter(|e| app.world().get(*e) == Some(&Chrome::Plate(Plate::RivetedFrame)));
            assert!(sheets.count() >= 4, "{w}x{h}: the title, the buttons, the news and the friends");
        }
    }

    /// The bar says what is searched for, and the windows of the menu begin under it.
    #[test]
    fn the_search_bar_lies_on_top_and_pushes_the_menu_down() {
        for (w, h) in SCREENS {
            let mut app = menu_app(w, h);
            let before = nav_first(&mut app);
            let bar = with::<SearchBar>(&mut app)[0];
            assert!(rect_of(app.world(), bar).is_none(), "nothing to tell");
            {
                let mut online = app.world_mut().resource_mut::<OnlineState>();
                online.am_since = Some(Instant::now());
                online.am_both_sides = true;
                online.am_extra_modes = poz2_net::TeamSize::AUTOMATCH.to_vec();
                online.am_also_ai = true;
            }
            settle(&mut app);
            let bar = rect_of(app.world(), bar).expect("the bar shows");
            assert!(bar.min.y < 0.5 && (bar.height() - SEARCH_BAR_H).abs() < 1.0, "{w}x{h}: {bar:?}");
            check_layout(&mut app, w, h, "searching");
            for e in with::<Button>(&mut app) {
                let in_bar = app.world().get::<BarButton>(e).is_some() || app.world().get(e) == Some(&M78Button::AmCancel);
                let Some(rect) = rect_of(app.world(), e) else { continue };
                assert_eq!(overlap(rect, bar), in_bar, "{w}x{h}: {rect:?}");
            }
            click(&mut app, M78Button::AmCancel);
            assert!(!app.world().resource::<OnlineState>().searching());
            settle(&mut app);
            assert_eq!(nav_first(&mut app), before, "{w}x{h}: everything back in its place");
        }
    }

    /// The Encyclopedia, the ladder and the War Room come and go over a running search; the found
    /// match puts all of them away, and only it ends the search.
    #[test]
    fn a_search_goes_on_behind_the_encyclopedia_until_the_match_is_found() {
        use crate::encyclopedia::{Encyclopedia, EncyclopediaPlugin};
        use crate::lobby::online::apply_mm_message;
        use crate::party_and_ladder::Sheet;
        for (w, h) in SCREENS {
            let mut app = ui_app(w, h);
            app.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(crate::m20_replay_tests::flat_world(91)));
            app.add_plugins(EncyclopediaPlugin);
            let mut app = with_menu(app);
            app.add_systems(Update, crate::lobby::search_bar::answer_call);
            app.world_mut().resource_mut::<OnlineState>().am_since = Some(Instant::now());
            settle(&mut app);
            let searching = |app: &App| app.world().resource::<OnlineState>().searching();
            let bar = |app: &mut App| {
                let bar = with::<SearchBar>(app)[0];
                rect_of(app.world(), bar)
            };
            let reading = |app: &App| app.world().resource::<Encyclopedia>().is_open();

            click(&mut app, BarButton::Encyclopedia);
            assert!(reading(&app) && searching(&app), "{w}x{h}");
            let strip = bar(&mut app).expect("the bar stays over the book");
            for e in with::<BookButton>(&mut app) {
                let Some(rect) = rect_of(app.world(), e) else { continue };
                assert!(!overlap(rect, strip), "{w}x{h}: {rect:?} under the bar");
                assert!(rect.max.y <= h / app.world().resource::<UiScale>().0, "{w}x{h}: {rect:?} pushed out");
            }

            click(&mut app, BarButton::Automatch);
            assert!(!reading(&app) && searching(&app) && app.world().resource::<OnlineState>().automatch_open);
            {
                let mut online = app.world_mut().resource_mut::<OnlineState>();
                online.automatch_open = false;
                online.social.open = Some(Sheet::Ladder);
            }
            settle(&mut app);
            assert!(searching(&app) && bar(&mut app).is_some(), "{w}x{h}: the ladder is no reason to stop");
            click(&mut app, BarButton::Encyclopedia);
            assert!(app.world().resource::<OnlineState>().social.open.is_none() && reading(&app));

            let found = poz2_net::DirectoryMsg::MatchFound {
                room_id: "00aa".into(),
                mode: poz2_net::TeamSize::OneVOne,
                map: "2p_coh2_crossing_in_the_woods".into(),
                port: 7777,
                team: 0,
                roster: [vec![("Anna".into(), "hidden".into())], vec![("Boris".into(), "hidden".into())]],
                team_elo: [1000.0; 2],
            };
            app.world_mut().resource_scope(|world, mut online: Mut<OnlineState>| {
                apply_mm_message(&mut online, &mut world.resource_mut::<LobbyState>(), found);
            });
            settle(&mut app);
            assert!(!searching(&app) && !reading(&app), "{w}x{h}: the book closes");
            assert!(!app.world().resource::<OnlineState>().automatch_open);
            let lobby = app.world().resource::<LobbyState>();
            assert!(lobby.open && lobby.pending_server_session.is_some(), "{w}x{h}: on the way into its lobby");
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
