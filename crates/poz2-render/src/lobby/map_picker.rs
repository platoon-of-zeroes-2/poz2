//! The window a map is chosen in: every map that passes the filters, and what the chosen one
//! looks like. A click on a line is the choice; there is nothing to confirm.

use bevy::prelude::*;

use super::war_room::segment_as;
use super::widgets::{button, row, text};
use super::window::{FOOT_BUTTON, LIST_GAP, TAB_H, LIST_WINDOW, column, grow, list_row, scroll_list, shade, window};
use super::{
    BRASS, ListScroll, LobbyButton, LobbyMapModalPanel, LobbyOverlayLayer, LobbyTextRole, MAP_BROWSER_LOWER_FILTERS, MAP_FRAME_PAD, MAP_PICKER_HINT, MUTED,
    PAGE_SIZE, PAPER, ROW_BG, STEEL_EDGE, spawn_minimap,
};
use crate::ui_theme::{Face, ThemedButton, hairline};

/// The aerial picture, without the room for its frame.
const PICTURE: f32 = 420.0;
const PANE_W: f32 = PICTURE + 2.0 * MAP_FRAME_PAD;

pub(super) fn spawn_map_picker(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((LobbyOverlayLayer::MapModal, shade(205))).with_children(|shade| {
        // A click on the shade round the window closes it as well ([`super::close_map_picker_on_outside_click`]).
        window(shade, LIST_WINDOW, LobbyMapModalPanel, (), |panel| {
            spawn_head(panel);
            hairline(panel);
            let body = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_height: Val::Px(0.0), column_gap: Val::Px(28.0), ..default() };
            panel.spawn(body).with_children(|body| {
                scroll_list(body, (ListScroll::Maps, ScrollPosition::default()), LIST_GAP, |list| {
                    for i in 0..PAGE_SIZE as u8 {
                        list_row(list, LobbyButton::Map(i), LobbyTextRole::MapLine(i), LobbyTextRole::MapFacts(i));
                    }
                });
                body.spawn(Node { width: Val::Px(PANE_W), flex_shrink: 0.0, ..column(8.0) }).with_children(spawn_chosen);
            });
            hairline(panel);
            panel.spawn(row(10.0)).with_children(|foot| {
                text(foot, "", 14.0, MUTED, None, LobbyTextRole::MapCount);
                grow(foot);
                button(foot, (LobbyButton::MapCancel, ThemedButton::Chip), "DONE", (), Val::Px(104.0), FOOT_BUTTON.0, FOOT_BUTTON.1, ROW_BG, BRASS);
            });
        });
    });
}

/// The title, and what the list is kept to: a size, a climate, and where a map is from.
fn spawn_head(panel: &mut ChildSpawnerCommands<'_>) {
    panel.spawn(row(4.0)).with_children(|head| {
        text(head, "SELECT MAP", 30.0, PAPER, None, ());
        head.spawn(Node { width: Val::Px(16.0), ..default() });
        for players in [0, 2, 4, 6, 8] {
            segment_as(head, LobbyButton::Players(players), "", LobbyTextRole::FilterPlayers(players), Val::Px(54.0), TAB_H, 20.0);
        }
        head.spawn(Node { width: Val::Px(18.0), ..default() });
        for (kind, role) in MAP_BROWSER_LOWER_FILTERS {
            let width = match kind {
                LobbyButton::Climate(0) => 108.0,
                LobbyButton::Climate(_) => 80.0,
                // These two are switches, each for itself, and say how many maps they stand for.
                _ => 146.0,
            };
            segment_as(head, *kind, "", *role, Val::Px(width), TAB_H, 20.0);
        }
    });
}

fn spawn_chosen(pane: &mut ChildSpawnerCommands<'_>) {
    spawn_minimap(pane, true, PICTURE);
    text(pane, "", 24.0, PAPER, None, LobbyTextRole::MapInfoName);
    text(pane, "", 15.0, MUTED, None, (LobbyTextRole::MapInfoFacts, Face::Body));
    text(pane, MAP_PICKER_HINT, 13.0, MUTED, None, ());
    grow(pane);
    // Only a catalog longer than a page of the list has these.
    pane.spawn(Node { justify_content: JustifyContent::Center, ..row(10.0) }).with_children(|pager| {
        button(pager, (LobbyButton::Prev, ThemedButton::Tool), "PREVIOUS", (), Val::Px(96.0), 32.0, 16.0, ROW_BG, STEEL_EDGE);
        text(pager, "", 14.0, PAPER, None, LobbyTextRole::Page);
        button(pager, (LobbyButton::Next, ThemedButton::Tool), "NEXT", (), Val::Px(96.0), 32.0, 16.0, ROW_BG, STEEL_EDGE);
    });
}
