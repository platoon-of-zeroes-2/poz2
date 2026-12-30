//! The bar along the top while an automatch search runs, over the main menu and every sheet.
//!
//! A search belongs to no window: the War Room can be closed, the Encyclopedia read, the ladder
//! and the options looked at, and the bar says how long the search has run, what for, and holds
//! the ways to the Encyclopedia, which opens as a window over what is there, back to the War Room
//! and out of the search. While it shows, every full-screen window begins under it
//! ([`make_room`]).
//!
//! When the match is found, whatever the player was reading closes ([`answer_call`]) and the
//! Match Lobby takes the screen ([`super::session_view`]).

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui::FocusPolicy;

use super::online::{M78Button, OnlineState, STOP_BG, apply_online_button};
use super::hints::Hint;
use super::war_room::BOOK_HINT;
use super::widgets::{button, set_text, text};
use super::{
    BRASS, BUTTON_TEXT, GO_EDGE, GUNMETAL_DEEP, LobbyState, MILITARY_BRASS, ROW_BG, STEEL_EDGE, button_hover_style,
    close_lobby_sheets, set_display,
};
use crate::SessionPeerBridge;
use crate::encyclopedia::Encyclopedia;
use crate::gui::OptionsModalState;
use crate::keybinds::KeybindConfig;
use crate::player_cards::PlayerCardRegistry;
use crate::player_loadouts_tab::LoadoutsTab;
use crate::ui_button::Interaction;
use crate::ui_chrome::NoChrome;

/// Over the Options window (236), under the bar that counts a start down (238).
const BAR_Z: i32 = 237;
pub(crate) const SEARCH_BAR_H: f32 = 44.0;
/// The windows that make room for the bar: the lobby's own up to the Options window's.
const SHEETS_Z: std::ops::RangeInclusive<i32> = 200..=236;

#[derive(Component)]
pub(crate) struct SearchBar;

#[derive(Component)]
pub(crate) struct SearchLine;

/// The light that beats while the queue is alive.
#[derive(Component)]
pub(crate) struct SearchPulse;

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BarButton {
    Encyclopedia,
    Automatch,
}

/// The padding a window had before the bar pushed it down.
#[derive(Component)]
pub(crate) struct SearchInset(Val);

pub(crate) fn spawn_search_bar(mut commands: Commands) {
    commands
        .spawn((
            SearchBar,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Px(SEARCH_BAR_H),
                padding: UiRect::horizontal(Val::Px(18.0)),
                border: UiRect::bottom(Val::Px(2.0)),
                align_items: AlignItems::Center,
                column_gap: Val::Px(12.0),
                display: Display::None,
                overflow: Overflow::clip(),
                ..default()
            },
            NoChrome,
            BackgroundColor(GUNMETAL_DEEP),
            BorderColor::all(MILITARY_BRASS),
            FocusPolicy::Block,
            GlobalZIndex(BAR_Z),
        ))
        .with_children(|bar| {
            bar.spawn((
                SearchPulse,
                Node { width: Val::Px(12.0), height: Val::Px(12.0), flex_shrink: 0.0, border_radius: BorderRadius::MAX, ..default() },
                NoChrome,
                BackgroundColor(GO_EDGE),
                Pickable::IGNORE,
            ));
            bar.spawn(Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                overflow: Overflow::clip(),
                ..default()
            })
            .with_children(|line| text(line, "", 17.0, BUTTON_TEXT, None, SearchLine));
            let (h, size) = (32.0, 14.0);
            let book = (BarButton::Encyclopedia, Hint::line(BOOK_HINT));
            button(bar, book, "Encyclopedia", (), Val::Px(140.0), h, size, ROW_BG, BRASS);
            button(bar, BarButton::Automatch, "Automatch", (), Val::Px(120.0), h, size, ROW_BG, BRASS);
            button(bar, M78Button::AmCancel, "Cancel", (), Val::Px(100.0), h, size, STOP_BG, GO_EDGE);
        });
}

/// What the bar says; `None` while nothing is searched for or joined.
fn bar_line(lobby: &LobbyState, online: &OnlineState, bridge: Option<&SessionPeerBridge>) -> Option<String> {
    if !lobby.open || lobby.loading_visible || lobby.session_view.is_some() {
        return None;
    }
    if online.searching() {
        return online.search_line();
    }
    let joining = online.joining_found_match()
        && (lobby.pending_server_session.is_some() || bridge.is_some_and(SessionPeerBridge::in_automatch_room));
    joining.then(|| "MATCH FOUND \u{b7} joining the match lobby...".to_string())
}

type BarNode<'w, 's> = Query<'w, 's, &'static mut Node, (With<SearchBar>, Without<BarButton>)>;

#[allow(clippy::type_complexity)]
pub(crate) fn sync_search_bar(
    lobby: Res<LobbyState>,
    online: Res<OnlineState>,
    bridge: Option<Res<SessionPeerBridge>>,
    time: Res<Time>,
    mut bars: BarNode,
    mut lines: Query<&mut Text, With<SearchLine>>,
    mut pulses: Query<&mut BackgroundColor, (With<SearchPulse>, Without<BarButton>)>,
    mut buttons: Query<(&BarButton, &Interaction, &mut Node, &mut BackgroundColor, &mut BorderColor)>,
) {
    let line = bar_line(&lobby, &online, bridge.as_deref());
    for mut node in &mut bars {
        set_display(&mut node, line.is_some());
    }
    let Some(line) = line else { return };
    for mut label in &mut lines {
        set_text(&mut label, line.clone());
    }
    // One slow beat a second and a half, in steps: a new colour redraws the bar.
    let beat = (time.elapsed_secs() * std::f32::consts::TAU / 1.5).sin() * 0.5 + 0.5;
    for mut light in &mut pulses {
        light.set_if_neq(BackgroundColor(GO_EDGE.with_alpha(0.35 + 0.65 * (beat * 8.0).round() / 8.0)));
    }
    for (kind, interaction, mut node, mut bg, mut edge) in &mut buttons {
        let in_war_room = online.automatch_open && online.social.open.is_none();
        let shown = online.searching() && !(*kind == BarButton::Automatch && in_war_room);
        set_display(&mut node, shown);
        let (fill, border) = button_hover_style(ROW_BG, if shown { BRASS } else { STEEL_EDGE }, *interaction);
        bg.set_if_neq(BackgroundColor(fill));
        edge.set_if_neq(BorderColor::all(border));
    }
}

/// Push every full-screen window down by the bar while it shows, and back up afterwards.
#[allow(clippy::type_complexity)]
pub(crate) fn make_room(
    mut commands: Commands,
    bars: Query<&Node, With<SearchBar>>,
    mut sheets: Query<(Entity, &GlobalZIndex, &mut Node, Option<&SearchInset>), Without<SearchBar>>,
) {
    let shown = bars.iter().any(|bar| bar.display != Display::None);
    for (entity, z, mut node, inset) in &mut sheets {
        match (shown, inset) {
            (true, None) => {
                let full = Val::Percent(100.0);
                let covers = node.position_type == PositionType::Absolute && node.width == full && node.height == full;
                if SHEETS_Z.contains(&z.0) && covers {
                    let before = node.padding.top;
                    let own = if let Val::Px(px) = before { px } else { 0.0 };
                    commands.entity(entity).insert(SearchInset(before));
                    node.padding.top = Val::Px(own + SEARCH_BAR_H);
                }
            }
            (false, Some(inset)) => {
                node.padding.top = inset.0;
                commands.entity(entity).remove::<SearchInset>();
            }
            _ => {}
        }
    }
}

/// The windows that can lie over the menu, whichever module they are from.
#[derive(SystemParam)]
pub(crate) struct OpenSheets<'w> {
    book: Option<ResMut<'w, Encyclopedia>>,
    options: Option<ResMut<'w, OptionsModalState>>,
    keys: Option<ResMut<'w, KeybindConfig>>,
    loadouts: Option<ResMut<'w, LoadoutsTab>>,
    cards: Option<ResMut<'w, PlayerCardRegistry>>,
}

impl OpenSheets<'_> {
    pub(super) fn close(&mut self, lobby: &mut LobbyState, online: &mut OnlineState) {
        if let Some(book) = self.book.as_deref_mut().filter(|book| book.is_open()) {
            book.set_open(false);
        }
        if let Some(options) = self.options.as_deref_mut().filter(|options| options.open) {
            options.open = false;
            // The sheets below drop what is being typed; the window keeps it.
            lobby.finish_name();
        }
        if let Some(keys) = self.keys.as_deref_mut().filter(|keys| keys.modal_open) {
            keys.modal_open = false;
            keys.listening_for = None;
        }
        if let Some(loadouts) = self.loadouts.as_deref_mut().filter(|loadouts| loadouts.open) {
            loadouts.open = false;
        }
        if let Some(cards) = self.cards.as_deref_mut().filter(|cards| cards.inspected_player.is_some()) {
            cards.inspected_player = None;
        }
        online.browser_open = false;
        online.automatch_open = false;
        online.veto_modal_open = false;
        online.social.open = None;
        close_lobby_sheets(lobby);
    }
}

pub(crate) fn press_bar_buttons(
    clicks: Query<(&BarButton, &Interaction), Changed<Interaction>>,
    mut sheets: OpenSheets,
    mut lobby: ResMut<LobbyState>,
    mut online: ResMut<OnlineState>,
) {
    for (kind, interaction) in &clicks {
        if *interaction != Interaction::Pressed {
            continue;
        }
        let war_room = online.automatch_open;
        sheets.close(&mut lobby, &mut online);
        match kind {
            BarButton::Encyclopedia => {
                // The War Room stays where it is, under the book.
                online.automatch_open = war_room;
                if let Some(book) = sheets.book.as_deref_mut() {
                    book.open(true);
                }
            }
            BarButton::Automatch => apply_online_button(&mut online, &mut lobby, M78Button::OpenAutomatch),
        }
    }
}

/// The queue found a match, or a server's room took the player in: put away whatever lies over
/// the lobby.
pub(crate) fn answer_call(
    mut sheets: OpenSheets,
    mut lobby: ResMut<LobbyState>,
    mut online: ResMut<OnlineState>,
    mut in_room: Local<bool>,
) {
    let entered = lobby.session_view.is_some() && !*in_room;
    if *in_room != lobby.session_view.is_some() {
        *in_room = !*in_room;
    }
    let called = online.called_to_match && std::mem::take(&mut online.called_to_match);
    if called || entered {
        sheets.close(&mut lobby, &mut online);
        online.social.close_drawer();
    }
}
