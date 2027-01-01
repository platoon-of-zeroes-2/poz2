//! The main menu: the first screen, and the way to every kind of match.
//!
//! A slim matte rail at the left leads to Automatch, Custom Game, Replays, the Encyclopedia,
//! Mods, Options and Quit; the rest of the screen is a wallpaper ([`crate::menu_themes`]),
//! which the foot of the rail changes. *Custom Game* opens a card beside the rail: a match
//! against the CPU, the list of open ones, hosting with a room code to copy, and joining with
//! a pasted one. The corners hold the loadouts, the player's rank and the friends. A match
//! that was left while it still ran is offered beside the rail.
//!
//! The menu is a screen of its own over the lobby ([`crate::lobby`]). Its sheets (Automatch,
//! the match browser, Mods, Replays, Options) are the lobby's and open over it, so each
//! exists once and works from both.

pub(crate) mod flat;
mod whats_new;

use bevy::app::AppExit;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;
use poz2_net::SlotController;

use self::flat::{FAINT, FlatButton, HAIRLINE, IVORY, Look, MATTE, TEXT, flat_button, flat_card, hairline, left_shade, paint_flat_buttons};
use self::whats_new::{LinkOpener, handle_community_links, spawn_whats_new};
use crate::encyclopedia::BookButton;
use crate::keybinds::KeybindOpenButton;
use crate::lobby::escape_stack::go_home;
use crate::lobby::host_mode::{HostMode, drive_host_switch, press_host_switch, show_host_switch};
use crate::lobby::leave_prompt::{LeaveVia, ask_before_leaving, leave_risk};
use crate::lobby::friends_ui::DOCK_H;
use crate::lobby::online::{M78Button, M78Text, OnlineState, cancel_match, reveal_online_room, spawn_room_code};
use crate::lobby::devices::{drive_devices, sync_devices_ui};
use crate::lobby::profile_setup::{ProfileSetup, drive_profile_setup, spawn_profile_setup, sync_profile_ui};
use crate::lobby::rejoin::{RejoinState, drive_rejoin, feed_held_events, remember_live_match};
use crate::lobby::search_bar::{answer_call, make_room, press_bar_buttons, spawn_search_bar, sync_search_bar};
use crate::lobby::seat_names::sync_seat_names;
use crate::replay_takeover::{press_takeover_buttons, show_replay_details};
use crate::lobby::session_room::{SessionRoom, publish_session_loadout};
use crate::lobby::session_view::{sync_session_panels, sync_session_view};
use crate::lobby::start_countdown::{handle_countdown_button, spawn_countdown_bar, sync_countdown_bar};
use crate::lobby::widgets::{row, set_text, text, thousands};
use crate::lobby::{
    BRASS, GameOptions, LobbyBackdrop, LobbyButton, LobbyState, NetMode, OptionsOpenButton, ROW_BG, STEEL_BG,
    button_hover_style, handle_lobby_ui_and_network, open_loadout, set_display, unix_now,
};
use crate::menu_themes::{MenuThemes, MenuThemesPlugin, is_auto};
use crate::ui_button::Interaction;
use crate::party_and_ladder::{Sheet, SocialButton};

/// Over the lobby (200), under every sheet.
const MENU_Z: i32 = 203;
/// The rail's share of the screen, and the least its lines need.
const RAIL_W: Val = Val::Percent(26.0);
const RAIL_MIN_W: f32 = 330.0;
const NAV_H: f32 = 46.0;

/// Whether the menu covers the lobby.
#[derive(Resource)]
pub(crate) struct MainMenu {
    pub shown: bool,
}

#[derive(Component)]
pub(crate) struct MainMenuRoot;

/// The card open beside the rail.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MenuCard {
    #[default]
    None,
    Custom,
    News,
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuButton {
    /// Open or close a card.
    Card(MenuCard),
    /// The lobby: a match against the CPU, ready to start.
    Skirmish,
    /// The lobby of the room being hosted.
    Lobby,
    /// The commanders and bulletins of the five armies.
    Loadouts,
    Rejoin,
    Dismiss,
    /// The wallpaper this many places on.
    Theme(i8),
    /// Another wallpaper at each launch.
    ThemeAuto,
    /// In the lobby: back to this menu.
    Home,
    Quit,
}

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuText {
    Player,
    Rank,
    ThemeFront,
    ThemeName,
    RejoinTitle,
    RejoinLine,
    RejoinStatus,
    Lobby,
}

/// Blocks that show only while there is something in them.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuPanel {
    Rejoin,
    Lobby,
    Card(MenuCard),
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
            .init_resource::<MenuCard>()
            .add_plugins(MenuThemesPlugin)
            .add_systems(PostUpdate, paint_flat_buttons.before(bevy::ui::UiSystems::Prepare))
            .add_systems(Startup, (spawn_main_menu, spawn_search_bar, spawn_profile_setup, spawn_countdown_bar))
            .add_systems(
                Update,
                (
                    handle_menu_buttons,
                    press_bar_buttons,
                    handle_countdown_button,
                    crate::lobby::online::list_self_hosted_match,
                    drive_rejoin,
                    (press_host_switch, sync_session_view, drive_host_switch).chain(),
                    answer_call,
                    publish_session_loadout,
                    (sync_session_panels, sync_seat_names).chain(),
                    (press_takeover_buttons, show_replay_details).chain(),
                    sync_countdown_bar,
                    sync_main_menu,
                    (show_host_switch, sync_search_bar).chain(),
                    (drive_profile_setup, sync_profile_ui, drive_devices, sync_devices_ui).chain(),
                )
                    .chain()
                    .after(handle_lobby_ui_and_network)
                    .after(reveal_online_room)
                    .before(crate::open_lobby_server_session),
            )
            .add_systems(
                Update,
                (handle_community_links, make_room.after(sync_search_bar))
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

pub(crate) fn spawn_main_menu(mut commands: Commands, menu: Res<MainMenu>, mut images: ResMut<Assets<Image>>) {
    let full = Val::Percent(100.0);
    let shade = images.add(left_shade());
    commands
        .spawn((
            MainMenuRoot,
            Node {
                position_type: PositionType::Absolute,
                width: full,
                height: full,
                display: if menu.shown { Display::Flex } else { Display::None },
                flex_direction: FlexDirection::Row,
                ..default()
            },
            BackgroundColor(STEEL_BG),
            FocusPolicy::Block,
            GlobalZIndex(MENU_Z),
        ))
        .with_children(|root| {
            let layer = |width| Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width,
                height: full,
                ..default()
            };
            let stretch = NodeImageMode::Stretch;
            root.spawn((LobbyBackdrop, ImageNode { image_mode: stretch.clone(), ..default() }, layer(full), FocusPolicy::Pass));
            root.spawn((ImageNode { image: shade, image_mode: stretch, ..default() }, layer(Val::Percent(62.0)), FocusPolicy::Pass));
            spawn_rail(root);
            root.spawn(Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                height: full,
                padding: UiRect::axes(Val::Px(28.0), Val::Px(22.0)),
                justify_content: JustifyContent::SpaceBetween,
                ..column(14.0)
            })
            .with_children(|open| {
                spawn_corner_chips(open);
                spawn_cards(open);
                // The friends' dock lies in this corner (`crate::lobby::friends_ui`).
                open.spawn(Node { height: Val::Px(DOCK_H), flex_shrink: 0.0, ..default() });
            });
        });
}

fn spawn_rail(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((
        Node {
            width: RAIL_W,
            min_width: Val::Px(RAIL_MIN_W),
            height: Val::Percent(100.0),
            flex_shrink: 0.0,
            padding: UiRect::axes(Val::Px(28.0), Val::Px(30.0)),
            border: UiRect::right(Val::Px(1.0)),
            justify_content: JustifyContent::SpaceBetween,
            ..column(16.0)
        },
        BackgroundColor(MATTE),
        BorderColor::all(HAIRLINE),
    ))
    .with_children(|rail| {
        rail.spawn(column(6.0)).with_children(|title| {
            text(title, "PLATOON OF ZEROES II", 30.0, IVORY, None, ());
            text(title, &format!("v{}", poz2_version::POZ2_VERSION), 13.0, FAINT, None, ());
        });
        rail.spawn(column(2.0)).with_children(spawn_navigation);
        rail.spawn(column(10.0)).with_children(|foot| {
            foot.spawn(row(22.0)).with_children(|r| {
                let news = MenuButton::Card(MenuCard::News);
                flat_button(r, news, "WHAT'S NEW", Look::Link, Val::Auto, 24.0, 12.0, ());
                flat_button(r, KeybindOpenButton, "HOTKEYS", Look::Link, Val::Auto, 24.0, 12.0, ());
            });
            hairline(foot);
            spawn_theme_picker(foot);
        });
    });
}

fn spawn_navigation(nav: &mut ChildSpawnerCommands<'_>) {
    fn line(nav: &mut ChildSpawnerCommands<'_>, kind: impl Bundle, label: &str) {
        flat_button(nav, kind, label, Look::Nav, Val::Percent(100.0), NAV_H, 21.0, ());
    }
    line(nav, M78Button::OpenAutomatch, "AUTOMATCH");
    line(nav, MenuButton::Card(MenuCard::Custom), "CUSTOM GAME");
    line(nav, LobbyButton::OpenReplays, "REPLAYS");
    line(nav, BookButton::Open, "ENCYCLOPEDIA");
    line(nav, LobbyButton::OpenMods, "MODS");
    line(nav, OptionsOpenButton, "OPTIONS");
    line(nav, MenuButton::Quit, "QUIT");
}

/// `< Frozen Dawn >  Auto`, with the front over the name.
fn spawn_theme_picker(foot: &mut ChildSpawnerCommands<'_>) {
    foot.spawn(row(8.0)).with_children(|r| {
        flat_button(r, MenuButton::Theme(-1), "<", Look::Chip, Val::Px(30.0), 32.0, 15.0, ());
        r.spawn(Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            align_items: AlignItems::Center,
            ..column(1.0)
        })
        .with_children(|name| {
            text(name, "", 10.0, FAINT, None, MenuText::ThemeFront);
            text(name, "", 13.0, TEXT, None, MenuText::ThemeName);
        });
        flat_button(r, MenuButton::Theme(1), ">", Look::Chip, Val::Px(30.0), 32.0, 15.0, ());
        flat_button(r, MenuButton::ThemeAuto, "Auto", Look::Chip, Val::Px(54.0), 32.0, 13.0, ());
    });
}

fn spawn_corner_chips(open: &mut ChildSpawnerCommands<'_>) {
    open.spawn(Node { justify_content: JustifyContent::FlexEnd, ..row(12.0) }).with_children(|r| {
        text(r, "", 14.0, IVORY, None, MenuText::Player);
        flat_button(r, MenuButton::Loadouts, "LOADOUTS", Look::Chip, Val::Auto, 38.0, 14.0, ());
        // The rank leads to the ladder it is a place on.
        flat_button(r, SocialButton::Open(Sheet::Ladder), "", Look::Chip, Val::Auto, 38.0, 14.0, MenuText::Rank);
    });
}

/// What stands beside the rail while there is something to say.
fn spawn_cards(open: &mut ChildSpawnerCommands<'_>) {
    open.spawn(Node {
        width: Val::Percent(100.0),
        max_width: Val::Px(620.0),
        flex_grow: 1.0,
        justify_content: JustifyContent::Center,
        ..column(14.0)
    })
    .with_children(|cards| {
        flat_card(cards, MenuPanel::Rejoin, |p| {
            text(p, "", 18.0, IVORY, None, MenuText::RejoinTitle);
            text(p, "", 14.0, TEXT, None, MenuText::RejoinLine);
            p.spawn(row(10.0)).with_children(|r| {
                flat_button(r, MenuButton::Rejoin, "REJOIN MATCH", Look::Primary, Val::Px(220.0), 42.0, 16.0, ());
                flat_button(r, MenuButton::Dismiss, "Dismiss", Look::Chip, Val::Px(110.0), 42.0, 14.0, ());
            });
            text(p, "", 13.0, FAINT, None, MenuText::RejoinStatus);
        });
        flat_card(cards, MenuPanel::Card(MenuCard::Custom), spawn_custom_game);
        flat_card(cards, MenuPanel::Card(MenuCard::News), spawn_whats_new);
    });
}

/// Every way into a match that is not Automatch: alone, off the list, as the host or with a
/// friend's code.
fn spawn_custom_game(p: &mut ChildSpawnerCommands<'_>) {
    text(p, "CUSTOM GAME", 20.0, IVORY, None, ());
    p.spawn(row(8.0)).with_children(|r| {
        flat_button(r, MenuButton::Skirmish, "SKIRMISH VS AI", Look::Primary, Val::Px(200.0), 42.0, 15.0, ());
        flat_button(r, M78Button::OpenBrowser, "BROWSE MATCHES", Look::Chip, Val::Px(190.0), 42.0, 15.0, ());
        flat_button(r, SocialButton::Open(Sheet::Watch), "WATCH LIVE", Look::Chip, Val::Px(140.0), 42.0, 15.0, ());
    });
    hairline(p);
    text(p, "Host a match and send your friends the room code. No port forwarding needed.", 13.0, TEXT, None, ());
    p.spawn(row(8.0)).with_children(|r| {
        flat_button(r, M78Button::HostMatch, "HOST MATCH", Look::Primary, Val::Px(200.0), 38.0, 15.0, ());
        for mode in HostMode::ALL {
            flat_button(r, M78Button::HostAs(mode), mode.label(), Look::Chip, Val::Px(88.0), 38.0, 13.0, ());
        }
    });
    p.spawn(row(8.0)).with_children(|r| {
        spawn_room_code(r, 38.0, 15.0);
        flat_button(r, M78Button::CopyCode, "COPY CODE", Look::Chip, Val::Px(140.0), 38.0, 14.0, ());
    });
    p.spawn((row(12.0), MenuPanel::Lobby)).with_children(|r| {
        flat_button(r, MenuButton::Lobby, "OPEN LOBBY", Look::Primary, Val::Px(200.0), 38.0, 15.0, ());
        r.spawn(share()).with_children(|line| text(line, "", 13.0, TEXT, None, MenuText::Lobby));
    });
    hairline(p);
    p.spawn(row(12.0)).with_children(|r| {
        flat_button(r, M78Button::PasteJoin, "PASTE & JOIN", Look::Primary, Val::Px(200.0), 38.0, 15.0, ());
        r.spawn(share()).with_children(|line| {
            text(line, "Copy the code your friend sent you, then click once.", 13.0, TEXT, None, ());
        });
    });
    text(p, "", 13.0, FAINT, None, M78Text::P2pStatus);
    text(p, "", 13.0, FAINT, None, M78Text::HostStatus);
}

/// What a row has left, for a line of words.
fn share() -> Node {
    Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(0.0) }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_menu_buttons(
    clicks: Query<(&MenuButton, &Interaction), Changed<Interaction>>,
    mut menu: ResMut<MainMenu>,
    mut card: ResMut<MenuCard>,
    mut themes: ResMut<MenuThemes>,
    mut options: ResMut<GameOptions>,
    mut lobby: ResMut<LobbyState>,
    mut online: ResMut<OnlineState>,
    mut rejoin: ResMut<RejoinState>,
    bridge: Option<Res<crate::SessionPeerBridge>>,
    mut exit: MessageWriter<AppExit>,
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
            MenuButton::Card(which) => *card = if *card == *which { MenuCard::None } else { *which },
            MenuButton::Loadouts => open_loadout(&mut lobby, 0),
            MenuButton::Theme(by) => {
                themes.step(&mut options, isize::from(*by));
                options.save();
            }
            MenuButton::ThemeAuto => {
                themes.toggle_auto(&mut options);
                options.save();
            }
            MenuButton::Home => go_home(&mut menu, &mut lobby, &mut online),
            MenuButton::Rejoin => {
                if online.searching() {
                    cancel_match(&mut online);
                }
                rejoin.start(&mut lobby, &mut online, unix_now());
            }
            MenuButton::Dismiss => rejoin.dismiss(&mut lobby, unix_now()),
            MenuButton::Quit => {
                let risk = leave_risk(Some(&lobby), Some(&online), bridge.as_deref());
                if ask_before_leaving(&mut lobby, risk, LeaveVia::Desktop) {
                    exit.write(AppExit::Success);
                }
            }
        }
    }
}

/// `2 of 4 seats have a player`, for the host of a LAN or room-code match. Whoever joined one
/// and came back to the menu still has their seat in it.
fn hosted_line(lobby: &LobbyState) -> Option<String> {
    match &lobby.net {
        NetMode::Host(_) => {}
        NetMode::Client { client, .. } if client.has_joined() => {
            return Some("You still have your seat in the lobby you joined.".into());
        }
        _ => return None,
    }
    let slots = &lobby.lobby.slots;
    let humans = slots.iter().filter(|s| matches!(s.controller, SlotController::Human { .. })).count();
    Some(format!("{humans} of {} seats have a player. Pick the map and start there.", slots.len()))
}

/// `LV 15 LIEUTENANT  ·  1,642 ELO`: one of the twenty ranks, and the rating behind it.
fn rank_chip(online: &OnlineState) -> String {
    let (_, elo, rank) = online.headline_standing();
    let Some(rank) = rank.filter(|rank| *rank > 0) else { return "UNRANKED".into() };
    let rank = rank.min(poz2_net::MAX_RANK_LEVEL);
    let title = format!("LV {rank} {}", poz2_net::rank_title(rank).to_uppercase());
    match elo {
        Some(elo) => format!("{title}  \u{b7}  {} ELO", thousands(elo)),
        None => title,
    }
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
    (card, themes, options): (Res<MenuCard>, Res<MenuThemes>, Res<GameOptions>),
    lobby: Res<LobbyState>,
    online: Res<OnlineState>,
    rejoin: Res<RejoinState>,
    mut seen: Local<Seen>,
    mut roots: Query<&mut Node, (With<MainMenuRoot>, Without<MenuPanel>)>,
    mut panels: Query<(&MenuPanel, &mut Node)>,
    mut buttons: Query<(&MenuButton, &mut Node, &mut FlatButton), (Without<MainMenuRoot>, Without<MenuPanel>)>,
    mut home: Query<
        (&Interaction, &mut Node, &mut BackgroundColor, &mut BorderColor),
        (With<MenuButton>, Without<FlatButton>, Without<MainMenuRoot>, Without<MenuPanel>),
    >,
    mut hosts: Query<(&M78Button, &mut FlatButton), Without<MenuButton>>,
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
    // The lobby's way back here. A server's match is left with its own button.
    for (interaction, mut node, mut bg, mut edge) in &mut home {
        let (fill, border) = button_hover_style(ROW_BG, BRASS, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
        set_display(&mut node, lobby.session_view.is_none());
    }
    if !shown {
        return;
    }
    let offer = rejoin.offer(&lobby, unix_now());
    for (kind, mut node, mut flat) in &mut buttons {
        let lit = match kind {
            MenuButton::Card(which) => *which == *card,
            MenuButton::ThemeAuto => is_auto(&options),
            MenuButton::Loadouts => lobby.loadout_open,
            MenuButton::Rejoin => {
                set_display(&mut node, offer.is_some());
                rejoin.busy()
            }
            _ => false,
        };
        if flat.lit != lit {
            flat.lit = lit;
        }
    }
    for (kind, mut flat) in &mut hosts {
        let lit = matches!(kind, M78Button::HostAs(mode) if online.host_mode == *mode);
        if flat.lit != lit {
            flat.lit = lit;
        }
    }
    let hosted = hosted_line(&lobby);
    for (panel, mut node) in &mut panels {
        let on = match panel {
            MenuPanel::Rejoin => offer.is_some() || !rejoin.status.is_empty(),
            MenuPanel::Lobby => hosted.is_some(),
            MenuPanel::Card(which) => *which == *card,
        };
        set_display(&mut node, on);
    }
    let theme = themes.shown(&options);
    for (role, mut label) in &mut texts {
        let line = match role {
            MenuText::Player => {
                let mark = if online.verified() { " \u{2605}" } else { "" };
                format!("{}{mark}", lobby.player_name.trim())
            }
            MenuText::Rank => rank_chip(&online),
            MenuText::ThemeFront => theme.front.label().to_string(),
            MenuText::ThemeName => theme.name().to_string(),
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
    use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, rect_of, shown, ui_app, with};
    use crate::lobby::profile_setup::ProfileSetupRoot;
    use super::flat::{ACCENT, FlatLabel, Mark};
    use super::whats_new::{CommunityLink, LinkNote};
    use crate::ui_button::{Button, Interaction};
    use crate::ui_chrome::{Chrome, NoChrome};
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
            .init_resource::<MenuCard>()
            .insert_resource(MenuThemes::new(5))
            .insert_resource(GameOptions::default())
            .init_resource::<OnlineState>()
            .init_resource::<RejoinState>()
            .init_resource::<SessionPeerBridge>()
            .insert_resource(LinkOpener(Box::new(|_| Ok(()))))
            .add_message::<AppExit>()
            .add_systems(Startup, (spawn_main_menu, spawn_search_bar, crate::lobby::friends_ui::spawn_dock))
            .add_systems(
                Update,
                (
                    crate::lobby::online::handle_online_buttons,
                    crate::lobby::online::sync_online_ui,
                    handle_menu_buttons,
                    press_bar_buttons,
                    sync_main_menu,
                    crate::lobby::friends_ui::sync_drawer,
                    sync_search_bar,
                    make_room,
                    handle_community_links,
                    crate::lobby::fit_lobby_button_labels,
                )
                    .chain(),
            )
            .add_systems(PostUpdate, paint_flat_buttons.before(bevy::ui::UiSystems::Prepare));
        settle(&mut app);
        app
    }

    fn open_card(app: &mut App, card: MenuCard) {
        *app.world_mut().resource_mut::<MenuCard>() = card;
        settle(app);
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
            let caption = app.world().get::<ChildOf>(*e).is_some_and(|p| app.world().get::<Button>(p.parent()).is_some());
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
            assert_eq!(bare, 7 + 2 + 3 + 2 + 1, "{w}x{h}: the rail, its links, the wallpaper, two chips and the friends");
            open_card(&mut app, MenuCard::News);
            assert_eq!(check_layout(&mut app, w, h, "news"), bare + CommunityLink::ALL.len());
            open_card(&mut app, MenuCard::Custom);
            let custom = check_layout(&mut app, w, h, "custom game");
            assert_eq!(custom, bare + 8, "{w}x{h}: skirmish, the list, watching, hosting with its three options and joining");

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
                let shows = matches!(app.world().get(e), Some(MenuPanel::Rejoin | MenuPanel::Card(MenuCard::Custom)));
                assert_eq!(rect_of(app.world(), e).is_some(), shows, "{w}x{h}");
            }
            assert_eq!(check_layout(&mut app, w, h, "full"), custom + 6, "{w}x{h}: rejoin, dismiss, copy, the search bar's three");
        }
    }

    #[test]
    fn every_destination_is_one_click_away() {
        let mut app = menu_app(1920.0, 1080.0);
        click(&mut app, MenuButton::Card(MenuCard::Custom));
        assert_eq!(*app.world().resource::<MenuCard>(), MenuCard::Custom);
        for want in [LobbyButton::OpenReplays, LobbyButton::OpenMods] {
            let found = with::<LobbyButton>(&mut app)
                .into_iter()
                .any(|e| app.world().get::<LobbyButton>(e) == Some(&want) && rect_of(app.world(), e).is_some());
            assert!(found, "{want:?}");
        }
        let books = with::<BookButton>(&mut app);
        assert!(books.len() == 1 && app.world().get::<BookButton>(books[0]) == Some(&BookButton::Open));
        assert!(rect_of(app.world(), books[0]).is_some(), "the encyclopedia");
        for mode in [HostMode::VsAi, HostMode::Public, HostMode::Private] {
            click(&mut app, M78Button::HostAs(mode));
            assert_eq!(app.world().resource::<OnlineState>().host_mode, mode);
            let lit: Vec<HostMode> = with::<FlatButton>(&mut app)
                .into_iter()
                .filter(|e| app.world().get::<FlatButton>(*e).unwrap().lit)
                .filter_map(|e| match app.world().get(e) {
                    Some(M78Button::HostAs(mode)) => Some(*mode),
                    _ => None,
                })
                .collect();
            assert_eq!(lit, [mode], "the one that was chosen is lit");
        }
        for sheet in [with::<OptionsOpenButton>(&mut app), with::<KeybindOpenButton>(&mut app)] {
            assert!(sheet.iter().any(|e| rect_of(app.world(), *e).is_some()));
        }
        for sheet in [Sheet::Friends, Sheet::Ladder, Sheet::Watch] {
            let ways = with::<SocialButton>(&mut app);
            assert!(ways.iter().any(|e| app.world().get(*e) == Some(&SocialButton::Open(sheet))), "{sheet:?}");
        }
        click(&mut app, MenuButton::Loadouts);
        assert!(app.world().resource::<LobbyState>().loadout_open, "the commanders and bulletins");
        app.world_mut().resource_mut::<LobbyState>().loadout_open = false;
        click(&mut app, MenuButton::Skirmish);
        assert!(!menu_shown(&mut app), "Skirmish uncovers the lobby");
        app.world_mut().resource_mut::<MainMenu>().shown = true;
        settle(&mut app);
        // Read at once: a slow machine drops the event within the frames `click` waits.
        let quit = with::<MenuButton>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&MenuButton::Quit)).unwrap();
        app.world_mut().entity_mut(quit).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        assert_eq!(app.world().resource::<Messages<AppExit>>().len(), 1);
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

    /// The rail is a quarter of the screen at the left; the chips and the friends hold the other
    /// corners, and whatever opens stands clear of all of them.
    #[test]
    fn the_rail_stands_at_the_left_and_leaves_the_picture_free() {
        for (w, h) in WINDOWS {
            let mut app = menu_app(w, h);
            let screen = Vec2::new(w, h) / app.world().resource::<UiScale>().0;
            let place = |app: &mut App, kind: MenuButton| {
                let e = with::<MenuButton>(app).into_iter().find(|e| app.world().get(*e) == Some(&kind)).unwrap();
                rect_of(app.world(), e).unwrap()
            };
            let (first, quit) = (nav_first(&mut app), place(&mut app, MenuButton::Quit));
            let rail = first.max.x + 28.0;
            assert!((0.25..0.30).contains(&(rail / screen.x)), "{w}x{h}: {rail} of {}", screen.x);
            assert!(first.max.y < quit.min.y && (first.min.x - quit.min.x).abs() < 0.5);
            let theme = place(&mut app, MenuButton::Theme(-1));
            assert!(theme.min.y > quit.max.y && theme.max.y > screen.y - 70.0 && theme.max.x < rail, "{w}x{h}: {theme:?}");
            let loadouts = place(&mut app, MenuButton::Loadouts);
            assert!(loadouts.max.y < 70.0 && loadouts.min.x > screen.x * 0.5, "{w}x{h}: {loadouts:?}");
            let friends = with::<SocialButton>(&mut app)
                .into_iter()
                .find(|e| app.world().get(*e) == Some(&SocialButton::Open(Sheet::Friends)))
                .and_then(|e| rect_of(app.world(), e))
                .expect("the friends");
            assert!(friends.max.x > screen.x - 40.0 && friends.max.y > screen.y - 40.0, "{w}x{h}: {friends:?}");
            for card in [MenuCard::Custom, MenuCard::News] {
                open_card(&mut app, card);
                let panel = with::<MenuPanel>(&mut app)
                    .into_iter()
                    .find(|e| app.world().get(*e) == Some(&MenuPanel::Card(card)))
                    .and_then(|e| rect_of(app.world(), e))
                    .expect("the card");
                assert!(panel.min.x > rail && panel.min.y > loadouts.max.y && panel.max.y < friends.min.y, "{w}x{h}: {panel:?}");
                assert!(panel.width() < screen.x * 0.6, "{w}x{h}: the picture is not covered");
            }
        }
    }

    /// The arrows pin a wallpaper, *Auto* lets go of it, and the rail tells its name and front.
    #[test]
    fn the_foot_of_the_rail_changes_the_wallpaper() {
        let mut app = menu_app(1920.0, 1080.0);
        let said = |app: &mut App, role: MenuText| {
            let e = with::<MenuText>(app).into_iter().find(|e| app.world().get(*e) == Some(&role)).unwrap();
            app.world().get::<Text>(e).unwrap().0.clone()
        };
        let options = |app: &App| app.world().resource::<GameOptions>().clone();
        let auto = |app: &mut App| {
            let e = with::<MenuButton>(app).into_iter().find(|e| app.world().get(*e) == Some(&MenuButton::ThemeAuto));
            app.world().get::<FlatButton>(e.unwrap()).unwrap().lit
        };
        let first = said(&mut app, MenuText::ThemeName);
        assert!(!first.is_empty() && said(&mut app, MenuText::ThemeFront).ends_with("FRONT") && auto(&mut app));
        click(&mut app, MenuButton::Theme(1));
        assert_ne!(said(&mut app, MenuText::ThemeName), first);
        assert!(!is_auto(&options(&app)) && !auto(&mut app));
        click(&mut app, MenuButton::Theme(-1));
        assert_eq!(said(&mut app, MenuText::ThemeName), first);
        click(&mut app, MenuButton::ThemeAuto);
        assert!(is_auto(&options(&app)) && auto(&mut app));
        assert_eq!(said(&mut app, MenuText::ThemeName), first, "the picture stays");
    }

    #[test]
    fn the_rank_chip_tells_the_rank_and_the_rating() {
        let mut online = OnlineState::default();
        assert_eq!(rank_chip(&online), "UNRANKED");
        let rank = poz2_net::rank_from_elo(1642.0);
        online.standings = vec![poz2_net::LadderStanding {
            position: 3,
            name: "Anna".into(),
            faction: "soviet".into(),
            mode: poz2_net::TeamSize::FourVFour,
            elo: 1642.0,
            rank,
            wins: 3,
            losses: 1,
            streak: 2,
        }];
        let chip = rank_chip(&online);
        assert!(chip.starts_with(&format!("LV {rank} ")) && chip.ends_with("1,642 ELO"), "{chip}");
        assert!(chip.contains(&poz2_net::rank_title(rank).to_uppercase()), "{chip}");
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
            open_card(&mut app, MenuCard::News);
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

    /// Flat letters: no plate under any button, and the thin mark only beside the line the
    /// pointer is on or whose card is open.
    #[test]
    fn the_menu_is_flat_and_marks_the_line_under_the_pointer() {
        let mut app = menu_app(1920.0, 1080.0);
        open_card(&mut app, MenuCard::Custom);
        let mut lines = Vec::new();
        for e in with::<FlatButton>(&mut app) {
            let world = app.world();
            assert!(world.get::<NoChrome>(e).is_some() && world.get::<Chrome>(e).is_none(), "no plate");
            if world.get::<FlatButton>(e).unwrap().look == Look::Nav {
                let label = world.get::<Children>(e).unwrap().iter().find(|c| world.get::<FlatLabel>(*c).is_some());
                lines.push((world.get::<Text>(label.unwrap()).unwrap().0.clone(), e));
            }
        }
        lines.sort_by(|a, b| {
            let top = |e| rect_of(app.world(), e).unwrap().min.y;
            top(a.1).total_cmp(&top(b.1))
        });
        let names: Vec<&str> = lines.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["AUTOMATCH", "CUSTOM GAME", "REPLAYS", "ENCYCLOPEDIA", "MODS", "OPTIONS", "QUIT"]);
        let marked = |app: &App| -> Vec<usize> {
            let mark = |e: Entity| {
                let world = app.world();
                let mark = world.get::<Children>(e).unwrap().iter().find(|c| world.get::<Mark>(*c).is_some()).unwrap();
                world.get::<BackgroundColor>(mark).unwrap().0 == ACCENT
            };
            (0..lines.len()).filter(|i| mark(lines[*i].1)).collect()
        };
        assert_eq!(marked(&app), [1], "its card is open");
        app.world_mut().entity_mut(lines[3].1).insert(Interaction::Hovered);
        app.world_mut().run_schedule(PostUpdate);
        assert_eq!(marked(&app), [1, 3]);
        app.world_mut().entity_mut(lines[3].1).insert(Interaction::None);
        open_card(&mut app, MenuCard::None);
        assert!(marked(&app).is_empty());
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
                rated: true,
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
