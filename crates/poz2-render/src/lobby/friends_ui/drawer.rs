//! The friends' dock and drawer.
//!
//! The dock is a tab in the bottom right corner of the main menu, the War Room, the match browser
//! and every lobby, never of a running match. It tells how many friends are online and what waits
//! for an answer. A click slides the drawer over the right edge of whatever is on screen, and a
//! second one puts it away; everything to its left stays there and can be clicked.
//!
//! The drawer has three tabs: the friends under the requests that wait, those requests alone, and
//! messages, which no server can carry yet.

use bevy::ui::FocusPolicy;

use super::*;
use crate::asset_packer_ui::AssetPacker;
use crate::encyclopedia::Encyclopedia;
use crate::gui::OptionsModalState;
use crate::keybinds::KeybindConfig;
use crate::lobby::profile_setup::ProfileSetup;
use crate::lobby::search_bar::SearchBar;
use crate::main_menu::flat::{ACCENT, FAINT, FlatButton, HAIRLINE, IVORY, Look, TEXT, flat_button, hairline};

/// With the War Room, the match browser and the panels, over all of them. The windows that take
/// the whole screen (the loadout, the Encyclopedia, the options) lie over it.
pub(crate) const DRAWER_Z: i32 = 209;
const DRAWER_OVER: i32 = DRAWER_Z + 10;
const DOCK_OVER: i32 = DRAWER_OVER + 1;
pub(crate) const DRAWER_W: f32 = 400.0;
/// The strip below the lobby and the match browser is this high in the smallest window.
pub(crate) const DOCK_H: f32 = 24.0;
/// What the widest dock takes of the bottom edge.
pub(crate) const DOCK_ROOM: f32 = 330.0;
const DRAWER_BG: Color = Color::srgba(14.0 / 255.0, 17.0 / 255.0, 20.0 / 255.0, 0.975);
const CARD_BG: Color = Color::srgb(0.10, 0.11, 0.125);

/// The most friends one page has, the requests over them, and those of the tab of their own.
const DRAWER_LINES: usize = 20;
const TOP_CARDS: usize = 2;
const INVITE_CARDS: usize = 10;
const CARD_H: f32 = 82.0;
const LINE_GAP: f32 = 4.0;
/// Height the drawer needs besides the lists: the tabs, a title or two, the notice and the foot.
const FRIENDS_REST: f32 = 236.0;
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

pub(crate) fn spawn_dock(mut commands: Commands) {
    commands
        .spawn((
            SocialDock,
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                height: Val::Px(DOCK_H),
                column_gap: Val::Px(2.0),
                // Rounding to whole pixels moves a button by one: not off the screen.
                padding: UiRect::right(Val::Px(2.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(DRAWER_BG),
            GlobalZIndex(DRAWER_Z),
            ZIndex(DOCK_OVER),
        ))
        .with_children(|dock| {
            let invites = (FriendsButton::DockInvites, DockInvites);
            flat_button(dock, invites, "", Look::Primary, Val::Auto, DOCK_H, 12.0, DockText::Invites);
            let friends = SocialButton::Open(Sheet::Friends);
            flat_button(dock, friends, "FRIENDS", Look::Chip, Val::Auto, DOCK_H, 12.0, DockText::Friends);
        });
}

pub(crate) fn spawn_drawer(mut commands: Commands) {
    commands
        .spawn((
            FriendsDrawer,
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(DOCK_H),
                width: Val::Px(DRAWER_W),
                display: Display::None,
                padding: UiRect::all(Val::Px(13.0)),
                border: UiRect::all(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..column(8.0)
            },
            NoChrome,
            BackgroundColor(DRAWER_BG),
            BorderColor(HAIRLINE),
            FocusPolicy::Block,
            Interaction::default(),
            GlobalZIndex(DRAWER_Z),
            ZIndex(DRAWER_OVER),
        ))
        .with_children(|drawer| {
            drawer.spawn(row(6.0)).with_children(|tabs| {
                for tab in DrawerTab::ALL {
                    let role = FriendText::Tab(tab);
                    flat_button(tabs, FriendsButton::Tab(tab), "", Look::Chip, Val::Percent(32.2), 32.0, 13.0, role);
                }
            });
            let page = || Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_height: Val::Px(0.0), ..column(6.0) };
            drawer.spawn((DrawerPage(DrawerTab::Friends), page())).with_children(spawn_friends);
            drawer.spawn((DrawerPage(DrawerTab::Invites), page())).with_children(spawn_invites);
            drawer.spawn((DrawerPage(DrawerTab::Messages), page())).with_children(|p| {
                text(p, "DIRECT MESSAGES", 13.0, ACCENT, None, ());
                let why = "Direct messages need a server update: the server cannot pass them on between friends yet.";
                text(p, why, 13.0, TEXT, None, ());
            });
            text(drawer, "", 13.0, IVORY, None, FriendText::Note);
            drawer.spawn(row(8.0)).with_children(|foot| {
                flat_button(foot, FriendsButton::More, "More", Look::Chip, Val::Px(90.0), 32.0, 13.0, ());
                foot.spawn(Node { flex_grow: 1.0, ..default() });
                flat_button(foot, SocialButton::Open(Sheet::Party), "Party", Look::Chip, Val::Px(100.0), 32.0, 13.0, ());
                flat_button(foot, FriendsButton::CloseDrawer, "Close", Look::Chip, Val::Px(100.0), 32.0, 13.0, ());
            });
        });
}

fn spawn_friends(page: &mut ChildBuilder<'_>) {
    page.spawn((TopCards, column(LINE_GAP))).with_children(|top| {
        text(top, "", 14.0, ACCENT, None, FriendText::PendingTitle(FriendList::Top));
        for i in 0..TOP_CARDS as u8 {
            pending_card(top, FriendList::Top, i);
        }
        text(top, "", 12.0, FAINT, None, FriendText::PendingRest(FriendList::Top));
        hairline(top);
    });
    text(page, "", 14.0, ACCENT, None, FriendText::Title);
    page.spawn(row(6.0)).with_children(|r| {
        r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() })
            .with_children(|field| add_field(field, FriendList::Drawer, Val::Percent(100.0), 32.0));
        flat_button(r, FriendsButton::Add, "+ Add Friend", Look::Primary, Val::Px(120.0), 32.0, 13.0, ());
    });
    text(page, "", 13.0, FAINT, None, FriendText::Empty);
    page.spawn(column(LINE_GAP)).with_children(|list| {
        for i in 0..DRAWER_LINES as u8 {
            friend_line(list, FriendList::Drawer, i, Val::Percent(100.0));
        }
    });
}

fn spawn_invites(page: &mut ChildBuilder<'_>) {
    text(page, "", 14.0, ACCENT, None, FriendText::PendingTitle(FriendList::Invites));
    let about = "Friends who ask you into their party, and players who want to be your friend.";
    text(page, about, 12.0, FAINT, None, ());
    page.spawn(column(LINE_GAP)).with_children(|list| {
        for i in 0..INVITE_CARDS as u8 {
            pending_card(list, FriendList::Invites, i);
        }
    });
    text(page, "", 12.0, FAINT, None, FriendText::PendingRest(FriendList::Invites));
}

/// Somebody who waits for an answer, with the two answers as wide as the drawer allows.
fn pending_card(parent: &mut ChildBuilder<'_>, list: FriendList, i: u8) {
    let node = Node {
        width: Val::Percent(100.0),
        height: Val::Px(CARD_H),
        flex_shrink: 0.0,
        justify_content: JustifyContent::SpaceBetween,
        padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
        border: UiRect::all(Val::Px(1.0)),
        display: Display::None,
        ..column(0.0)
    };
    parent.spawn((FriendLine(list, i), node, NoChrome, BackgroundColor(CARD_BG), BorderColor(HAIRLINE))).with_children(|card| {
        card.spawn(column(0.0)).with_children(|who| {
            one_line(who, 15.0, IVORY, (FriendText::Name(list, i), PlayerNameLink::default(), Interaction::default()));
            one_line(who, 12.0, TEXT, FriendText::Doing(list, i));
        });
        card.spawn(row(8.0)).with_children(|r| {
            for (kind, label, look) in [
                (FriendsButton::Accept(list, i), "Accept", Look::Primary),
                (FriendsButton::Decline(list, i), "Decline", Look::Chip),
            ] {
                flat_button(r, kind, label, look, Val::Percent(48.8), 30.0, 14.0, ());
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
    mut drawers: Query<&mut Node, (With<FriendsDrawer>, Without<SocialDock>, Without<SearchBar>)>,
    mut parts: Query<
        (&mut Node, Option<&DrawerPage>, Has<TopCards>, Has<DockInvites>),
        (
            Or<(With<DrawerPage>, With<TopCards>, With<DockInvites>)>,
            Without<FriendsDrawer>,
            Without<SocialDock>,
            Without<SearchBar>,
        ),
    >,
    mut chips: Query<(&mut FlatButton, Option<&SocialButton>, Has<DockInvites>)>,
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
        if node.top != Val::Px(top) {
            node.top = Val::Px(top);
        }
    }
    for (mut node, page, _, _) in &mut parts {
        set_display(&mut node, page.map_or(waiting, |page| page.0 == tab));
    }
    for (mut chip, opens, invites) in &mut chips {
        let lit = match opens {
            Some(SocialButton::Open(Sheet::Friends)) => shown,
            _ if invites => friends.unread() > 0,
            _ => continue,
        };
        if chip.lit != lit {
            chip.lit = lit;
        }
    }
    for (role, mut label) in &mut labels {
        set_text(&mut label, match role {
            DockText::Friends => format!("FRIENDS ({} ONLINE)", friends.online_count()),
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
        DrawerTab::Messages => "MESSAGES".into(),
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
