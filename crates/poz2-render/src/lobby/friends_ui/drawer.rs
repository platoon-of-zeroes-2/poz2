//! The friends' dock and drawer.
//!
//! The dock is a tab in the bottom right corner of the main menu, the War Room, the match browser
//! and every lobby, never of a running match. It tells how many friends are online and what waits
//! for an answer. A click slides the drawer over the right edge of whatever is on screen, and a
//! second one puts it away; everything to its left stays there and can be clicked.
//!
//! The drawer has three tabs: the friends under the requests that wait, those requests alone, and
//! what the friends write ([`super::messages`]).
//!
//! Both wear the theme of the War Room they lie over ([`ThemeRoot`]), dark in every one.

use bevy::ui::FocusPolicy;

use super::*;
use crate::asset_packer_ui::AssetPacker;
use crate::encyclopedia::Encyclopedia;
use crate::gui::OptionsModalState;
use crate::keybinds::KeybindConfig;
use crate::lobby::own_tag::spawn_own_tag;
use crate::lobby::profile_setup::ProfileSetup;
use crate::lobby::search_bar::SearchBar;
use crate::lobby::LobbyLabelFit;
use crate::ui_button::{Button, Interaction};
use crate::ui_theme::{DarkGround, Face, ThemeRoot, Veil, hairline};

/// With the War Room, the match browser and the panels, over all of them. The windows that take
/// the whole screen (the loadout, the Encyclopedia, the options) lie over it.
pub(crate) const DRAWER_Z: i32 = 209;
const DRAWER_OVER: i32 = DRAWER_Z + 10;
const DOCK_OVER: i32 = DRAWER_OVER + 1;
pub(crate) const DRAWER_W: f32 = 400.0;
/// The strip below the lobby and the match browser is this high in the smallest window.
pub(crate) const DOCK_H: f32 = 24.0;
/// What the widest dock takes of the bottom edge.
pub(crate) const DOCK_ROOM: f32 = 360.0;
const DRAWER_BG: Color = Color::srgba(14.0 / 255.0, 17.0 / 255.0, 20.0 / 255.0, 0.975);

/// The most friends one page has, the requests over them, and those of the tab of their own.
const DRAWER_LINES: usize = 20;
const TOP_CARDS: usize = 2;
const INVITE_CARDS: usize = 10;
const CARD_H: f32 = 84.0;
const LINE_GAP: f32 = 4.0;
/// Height the drawer needs besides the lists: the tabs, a title or two, the notice and the foot.
const FRIENDS_REST: f32 = 278.0;
const INVITES_REST: f32 = 212.0;
/// The header of the requests over the friends, the line under them and the rule.
const TOP_CARDS_REST: f32 = 62.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DrawerTab {
    #[default]
    Friends,
    Invites,
    Messages,
}

impl DrawerTab {
    const ALL: [Self; 3] = [Self::Friends, Self::Invites, Self::Messages];
}

#[derive(Component)]
pub(crate) struct FriendsDrawer;

#[derive(Component)]
pub(crate) struct SocialDock;

/// What a tab shows.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DrawerPage(DrawerTab);

/// The requests over the friends; there while something waits.
#[derive(Component)]
pub(crate) struct TopCards;

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DockText {
    Friends,
    Invites,
}

/// The brass mark of a message nobody has read.
#[derive(Component)]
pub(crate) struct DockNews;

/// The dock's second button, there while something waits for an answer.
#[derive(Component)]
pub(crate) struct DockInvites;

/// How much of the lists the drawer has room for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Room {
    pub friends: usize,
    pub invites: usize,
}

impl Room {
    /// In a drawer `height` high, over which `waiting` requests stand.
    fn of(height: f32, waiting: usize) -> Self {
        let cards = |n: usize| n as f32 * (CARD_H + LINE_GAP);
        let top = if waiting > 0 { TOP_CARDS_REST + cards(waiting.min(TOP_CARDS)) } else { 0.0 };
        let friends = (height - FRIENDS_REST - top).max(0.0) / (LINE_H + LINE_GAP);
        let invites = (height - INVITES_REST).max(0.0) / (CARD_H + LINE_GAP);
        Self { friends: (friends as usize).clamp(1, DRAWER_LINES), invites: (invites as usize).clamp(1, INVITE_CARDS) }
    }
}

/// Take the keyboard from every field that is none of [`Field`]'s.
pub(crate) fn leave_other_fields(online: &mut OnlineState, lobby: &mut LobbyState) {
    online.editing_search = false;
    lobby.editing_join_addr = false;
    lobby.ranked.editing_server_addr = false;
    lobby.tax_edit = None;
    if lobby.text_edit.take().is_some() {
        lobby.text_buffer.clear();
    }
}

/// `2 NEW` while there is something the player has not seen, else how many wait.
fn badge(friends: &FriendsState) -> String {
    match (friends.pending_len(), friends.unread()) {
        (0, _) => "INVITES".into(),
        (_, new) if new > 0 => format!("INVITES  {new} NEW"),
        (all, _) => format!("INVITES  {all}"),
    }
}

// ---------------------------------------------------------------------------------------
// Widgets
// ---------------------------------------------------------------------------------------

/// A button of the dock or the drawer: letters over a brass bar when it is chosen, wide enough for
/// them where `width` is `Auto`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn press(
    parent: &mut ChildSpawnerCommands<'_>,
    kind: impl Bundle,
    label: &str,
    look: ThemedButton,
    width: Val,
    height: f32,
    size: f32,
    role: impl Bundle,
) {
    let node = Node {
        width,
        height: Val::Px(height),
        flex_shrink: 0.0,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        padding: UiRect::horizontal(Val::Px(if width == Val::Auto { 12.0 } else { 6.0 })),
        border: UiRect::bottom(Val::Px(2.0)),
        ..default()
    };
    let flat = (BackgroundColor(ROW_BG), BorderColor::all(STEEL_EDGE), FocusPolicy::Block);
    parent.spawn((Button, kind, look, node, flat)).with_children(|b| {
        let mut letters = b.spawn((
            Text::new(label),
            TextFont { font_size: FontSize::Px(size), ..default() },
            TextColor(PAPER),
            TextLayout::linebreak(bevy::text::LineBreak::NoWrap),
            FocusPolicy::Pass,
            Pickable::IGNORE,
            role,
        ));
        if width != Val::Auto {
            letters.insert(LobbyLabelFit { base: size });
        }
    });
}

pub(crate) fn spawn_dock(mut commands: Commands) {
    commands
        .spawn((
            SocialDock,
            (ThemeRoot, DarkGround, NoChrome),
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                height: Val::Px(DOCK_H),
                column_gap: Val::Px(2.0),
                align_items: AlignItems::Center,
                // Rounding to whole pixels moves a button by one: not off the screen.
                padding: UiRect { left: Val::Px(4.0), right: Val::Px(2.0), ..default() },
                display: Display::None,
                ..default()
            },
            BackgroundColor(DRAWER_BG),
            GlobalZIndex(DRAWER_Z),
            ZIndex(DOCK_OVER),
        ))
        .with_children(|dock| {
            let news = Node { width: Val::Px(9.0), height: Val::Px(9.0), flex_shrink: 0.0, margin: UiRect::left(Val::Px(6.0)), display: Display::None, ..default() };
            let invites = (FriendsButton::DockInvites, DockInvites);
            press(dock, invites, "", ThemedButton::Segment, Val::Auto, DOCK_H, 14.0, DockText::Invites);
            dock.spawn((DockNews, Skin::Pip(true), news, BackgroundColor(Color::NONE), BorderColor::all(Color::NONE)));
            let friends = SocialButton::Open(Sheet::Friends);
            press(dock, friends, "FRIENDS", ThemedButton::Segment, Val::Auto, DOCK_H, 14.0, DockText::Friends);
        });
}

/// The drawer and its shade.
#[derive(Component)]
pub(crate) struct SlidesOut;

/// How far the drawer darkens what it cuts off.
const SHADE_W: f32 = 300.0;

pub(crate) fn spawn_drawer(mut commands: Commands) {
    let shade = Node {
        position_type: PositionType::Absolute,
        right: Val::Px(DRAWER_W),
        top: Val::Px(0.0),
        bottom: Val::Px(0.0),
        width: Val::Px(SHADE_W),
        display: Display::None,
        ..default()
    };
    // Its ground goes on under the dock.
    let foot = Node { right: Val::Px(0.0), top: Val::Auto, width: Val::Px(DRAWER_W), height: Val::Px(DOCK_H), ..shade.clone() };
    let under = || (GlobalZIndex(DRAWER_Z), ZIndex(DRAWER_OVER - 1), FocusPolicy::Pass, Pickable::IGNORE);
    let flat = (BackgroundColor(Color::NONE), BorderColor::all(Color::NONE));
    commands.spawn((SlidesOut, ThemeRoot, DarkGround, NoChrome, Skin::Room, foot, flat, under()));
    commands
        .spawn((SlidesOut, ThemeRoot, DarkGround, NoChrome, shade, under()))
        .with_children(|shade| Veil::Right.spawn(shade, Val::Percent(100.0)));
    commands
        .spawn((
            (FriendsDrawer, SlidesOut),
            (ThemeRoot, DarkGround, Skin::Room),
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(DOCK_H),
                width: Val::Px(DRAWER_W),
                display: Display::None,
                padding: UiRect::axes(Val::Px(16.0), Val::Px(12.0)),
                overflow: Overflow::clip(),
                ..column(10.0)
            },
            BackgroundColor(DRAWER_BG),
            BorderColor::all(Color::NONE),
            FocusPolicy::Block,
            Interaction::default(),
            GlobalZIndex(DRAWER_Z),
            ZIndex(DRAWER_OVER),
        ))
        .with_children(|drawer| {
            drawer.spawn(row(4.0)).with_children(|tabs| {
                for tab in DrawerTab::ALL {
                    let role = FriendText::Tab(tab);
                    press(tabs, FriendsButton::Tab(tab), "", ThemedButton::Segment, Val::Percent(32.6), 36.0, 18.0, role);
                }
            });
            let page = || Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_height: Val::Px(0.0), ..column(6.0) };
            drawer.spawn((DrawerPage(DrawerTab::Friends), page())).with_children(spawn_friends);
            drawer.spawn((DrawerPage(DrawerTab::Invites), page())).with_children(spawn_invites);
            drawer.spawn((DrawerPage(DrawerTab::Messages), page())).with_children(messages::spawn_messages);
            text(drawer, "", 14.0, PAPER, None, (FriendText::Note, Face::Body));
            drawer.spawn(row(8.0)).with_children(|foot| {
                press(foot, FriendsButton::More, "MORE", ThemedButton::Link, Val::Auto, 28.0, 17.0, ());
                foot.spawn(Node { flex_grow: 1.0, ..default() });
                press(foot, SocialButton::Open(Sheet::Party), "PARTY", ThemedButton::Link, Val::Auto, 28.0, 17.0, ());
                press(foot, FriendsButton::CloseDrawer, "CLOSE", ThemedButton::Link, Val::Auto, 28.0, 17.0, ());
            });
        });
}

fn spawn_friends(page: &mut ChildSpawnerCommands<'_>) {
    spawn_own_tag(page, 17.0);
    hairline(page);
    page.spawn((TopCards, column(LINE_GAP))).with_children(|top| {
        text(top, "", 16.0, BRASS, None, FriendText::PendingTitle(FriendList::Top));
        for i in 0..TOP_CARDS as u8 {
            pending_card(top, FriendList::Top, i);
        }
        text(top, "", 12.0, MUTED, None, FriendText::PendingRest(FriendList::Top));
        hairline(top);
    });
    text(page, "", 16.0, BRASS, None, FriendText::Title);
    page.spawn(row(6.0)).with_children(|r| {
        r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() })
            .with_children(|field| add_field(field, FriendList::Drawer, Val::Percent(100.0), 32.0));
        press(r, FriendsButton::Add, "ADD FRIEND", ThemedButton::Chip, Val::Px(106.0), 32.0, 17.0, ());
    });
    text(page, "", 13.0, MUTED, None, FriendText::Empty);
    namesakes::spawn_namesakes(page);
    page.spawn(column(LINE_GAP)).with_children(|list| {
        for i in 0..DRAWER_LINES as u8 {
            friend_line(list, FriendList::Drawer, i, Val::Percent(100.0));
        }
    });
}

fn spawn_invites(page: &mut ChildSpawnerCommands<'_>) {
    text(page, "", 16.0, BRASS, None, FriendText::PendingTitle(FriendList::Invites));
    let about = "Friends who ask you into their party, and players who want to be your friend.";
    text(page, about, 12.0, MUTED, None, ());
    page.spawn(column(LINE_GAP)).with_children(|list| {
        for i in 0..INVITE_CARDS as u8 {
            pending_card(list, FriendList::Invites, i);
        }
    });
    text(page, "", 12.0, MUTED, None, FriendText::PendingRest(FriendList::Invites));
}

/// Somebody who waits for an answer, with the two answers as wide as the drawer allows.
fn pending_card(parent: &mut ChildSpawnerCommands<'_>, list: FriendList, i: u8) {
    let node = Node {
        width: Val::Percent(100.0),
        height: Val::Px(CARD_H),
        flex_shrink: 0.0,
        justify_content: JustifyContent::SpaceBetween,
        padding: UiRect::vertical(Val::Px(7.0)),
        display: Display::None,
        ..column(0.0)
    };
    parent.spawn((FriendLine(list, i), node, NoChrome)).with_children(|card| {
        card.spawn(column(0.0)).with_children(|who| {
            one_line(who, 17.0, PAPER, (Face::Strong, FriendText::Name(list, i), PlayerNameLink::default(), Interaction::default()));
            one_line(who, 12.0, MUTED, FriendText::Doing(list, i));
        });
        card.spawn(row(8.0)).with_children(|r| {
            for (kind, label, look) in [
                (FriendsButton::Accept(list, i), "ACCEPT", ThemedButton::Chip),
                (FriendsButton::Decline(list, i), "DECLINE", ThemedButton::Link),
            ] {
                press(r, kind, label, look, Val::Percent(48.8), 30.0, 17.0, ());
            }
        });
    });
}

// ---------------------------------------------------------------------------------------
// Systems
// ---------------------------------------------------------------------------------------

/// The windows that lie over the drawer when they are open.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Covers<'w> {
    book: Option<Res<'w, Encyclopedia>>,
    options: Option<Res<'w, OptionsModalState>>,
    keys: Option<Res<'w, KeybindConfig>>,
    packer: Option<Res<'w, AssetPacker>>,
}

impl Covers<'_> {
    pub(super) fn any(&self, lobby: &LobbyState) -> bool {
        self.have_keys(lobby) || self.book.as_deref().is_some_and(Encyclopedia::is_open)
    }

    /// Whether one of them keeps the keyboard from the fields under it. The floating Encyclopedia
    /// does not.
    pub(crate) fn have_keys(&self, lobby: &LobbyState) -> bool {
        over_drawer(lobby)
            || self.book.as_deref().is_some_and(|book| book.is_open() && !book.floats())
            || self.options.as_deref().is_some_and(|options| options.open)
            || self.keys.as_deref().is_some_and(|keys| keys.modal_open)
            || self.packer.as_deref().is_some_and(AssetPacker::is_open)
    }
}

/// Those of the lobby.
fn over_drawer(lobby: &LobbyState) -> bool {
    lobby.loadout_open || lobby.faction_picker_slot.is_some() || lobby.rules_open || lobby.ranked.open
}

/// Whether the dock has a place on screen: over the menus, and not while a match loads or runs, or
/// the first launch asks for a name.
fn dock_shows(lobby: &LobbyState, setup: Option<&ProfileSetup>) -> bool {
    lobby.open && !lobby.loading_visible && !setup.is_some_and(|setup| setup.open)
}

/// The dock and the drawer's frame: whether they show, which tab, what has been seen.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn sync_drawer(
    mut online: ResMut<OnlineState>,
    lobby: Res<LobbyState>,
    setup: Option<Res<ProfileSetup>>,
    (windows, scale): (Query<&Window>, Option<Res<UiScale>>),
    bars: Query<&Node, With<SearchBar>>,
    covers: Covers,
    mut docks: Query<&mut Node, (With<SocialDock>, Without<SearchBar>)>,
    mut drawers: Query<&mut Node, (With<SlidesOut>, Without<SocialDock>, Without<SearchBar>)>,
    mut parts: Query<
        (&mut Node, Option<&DrawerPage>, Has<TopCards>, Has<DockInvites>),
        (
            Or<(With<DrawerPage>, With<TopCards>, With<DockInvites>)>,
            Without<SlidesOut>,
            Without<SocialDock>,
            Without<SearchBar>,
        ),
    >,
    mut news: Query<
        &mut Node,
        (With<DockNews>, Without<DrawerPage>, Without<TopCards>, Without<DockInvites>, Without<SlidesOut>, Without<SocialDock>, Without<SearchBar>),
    >,
    mut labels: Query<(&DockText, &mut Text)>,
    mut a_window: Local<bool>,
) {
    let here = dock_shows(&lobby, setup.as_deref());
    if !here && online.social.drawer_open() {
        online.social.close_drawer();
    }
    // A window that opens beside the drawer is looked at whole.
    let window = lobby.map_modal_open || lobby.mods_modal_open || lobby.replays_modal_open || online.browser_open;
    if window && !*a_window && online.social.drawer_open() {
        online.social.close_drawer();
    }
    *a_window = window;

    let shown = online.social.drawer_open();
    let tab = online.social.drawer_tab;
    let top = if bars.iter().any(|bar| bar.display != Display::None) { SEARCH_BAR_H } else { 0.0 };
    let screen = windows.iter().next().map_or(1080.0, Window::height) / scale.map_or(1.0, |s| s.0).max(0.01);
    let room = Room::of(screen - top - DOCK_H, online.social.friends.pending_len());
    if online.social.friends.room != room {
        online.social.friends.room = room;
    }
    if shown && !covers.any(&lobby) {
        let seen = match tab {
            DrawerTab::Friends => TOP_CARDS,
            DrawerTab::Invites => room.invites,
            DrawerTab::Messages => 0,
        };
        if online.social.friends.has_news(seen) {
            online.social.friends.look(seen);
        }
    }

    let friends = &online.social.friends;
    let waiting = friends.pending_len() > 0;
    for mut node in &mut docks {
        set_display(&mut node, here);
    }
    for mut node in &mut drawers {
        set_display(&mut node, shown);
        if node.top != Val::Auto && node.top != Val::Px(top) {
            node.top = Val::Px(top);
        }
    }
    for (mut node, page, _, _) in &mut parts {
        set_display(&mut node, page.map_or(waiting, |page| page.0 == tab));
    }
    let unread = friends.mail.unread();
    for mut node in &mut news {
        set_display(&mut node, unread > 0);
    }
    for (role, mut label) in &mut labels {
        set_text(&mut label, match role {
            DockText::Friends => match unread {
                0 => format!("FRIENDS ({} ONLINE)", friends.online_count()),
                new => format!("FRIENDS ({} ONLINE \u{b7} {new} NEW)", friends.online_count()),
            },
            DockText::Invites => badge(friends),
        });
    }
}

/// A click on a tab, in the drawer or on the dock. The dock's closes the drawer on that tab.
pub(super) fn press_tab(online: &mut OnlineState, lobby: &mut LobbyState, tab: DrawerTab, on_dock: bool) {
    let social = &mut online.social;
    match (social.drawer_open(), on_dock && social.drawer_tab == tab) {
        (true, true) => social.close_drawer(),
        (true, false) => social.drawer_tab = tab,
        (false, _) => {
            crate::party_and_ladder::open_sheet(online, lobby, Sheet::Friends);
            online.social.drawer_tab = tab;
        }
    }
}

pub(super) fn tab_label(friends: &FriendsState, tab: DrawerTab) -> String {
    match tab {
        DrawerTab::Friends => "FRIENDS".into(),
        DrawerTab::Invites => badge(friends),
        DrawerTab::Messages => match friends.mail.unread() {
            0 => "MESSAGES".into(),
            new => format!("MESSAGES  {new}"),
        },
    }
}

/// Where a list of requests starts, and how many of them it shows.
pub(super) fn cards_shown(friends: &FriendsState, list: FriendList) -> usize {
    match list {
        FriendList::Top => TOP_CARDS,
        FriendList::Invites => friends.room.invites,
        _ => 0,
    }
}

#[cfg(test)]
#[path = "drawer_tests.rs"]
mod tests;
