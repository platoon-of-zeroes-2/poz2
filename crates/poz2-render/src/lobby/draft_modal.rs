//! The captains' draft: who plays with whom and on which map, and the server it is played on.

use bevy::prelude::*;

use super::online::VETO_BG;
use super::widgets::{row, text};
use super::window::{column, grow, shade};
use super::{
    BRASS, BRASS_DIM, DEFAULT_SERVER_ADDR, DRAFT_MAP_ROWS, DRAFT_TEAM_ROWS, FIELD_BG, GO, GO_EDGE, LobbyState,
    M41LobbyButton, M41LobbyText, MUTED, PAPER, ROW_BG, STEEL_EDGE, spawn_m41_button,
};
use crate::ui_theme::{Face, Skin, ThemedButton, hairline, sheet};

/// Over everything of the lobby (its test allows this one layer over a seat's card).
const DRAFT_Z: i32 = 240;
const DRAFT_SIZE: Vec2 = Vec2::new(1200.0, 640.0);
const TEAM_W: f32 = 236.0;
const LINE_H: f32 = 32.0;

/// The draft over the whole lobby, hidden until it is opened.
#[derive(Component)]
pub struct M41DraftModal;

/// A row that shows only while its team or player has something to show would leave the window
/// jumping about; these keep their room instead.
fn seats_node() -> Node {
    Node { min_height: Val::Px(f32::from(DRAFT_TEAM_ROWS) * (LINE_H + 2.0)), ..column(2.0) }
}

fn heading(parent: &mut ChildSpawnerCommands<'_>, words: &str) {
    text(parent, words, 15.0, BRASS, None, Face::Display);
}

pub(super) fn spawn_m41_draft_modal(root: &mut ChildSpawnerCommands<'_>) {
    root.spawn((M41DraftModal, shade(DRAFT_Z))).with_children(|over| {
        let node = Node {
            width: Val::Px(DRAFT_SIZE.x),
            height: Val::Px(DRAFT_SIZE.y),
            max_width: Val::Percent(97.0),
            max_height: Val::Percent(96.0),
            flex_shrink: 0.0,
            padding: UiRect::axes(Val::Px(28.0), Val::Px(18.0)),
            ..column(10.0)
        };
        sheet(over, Skin::Window, node, (), |window| {
            window.spawn(Node { height: Val::Px(44.0), ..row(10.0) }).with_children(spawn_head);
            hairline(window);
            let body = Node { flex_grow: 1.0, min_height: Val::Px(0.0), ..column(10.0) };
            window.spawn(body).with_children(|body| {
                text(body, "", 15.0, PAPER, None, M41LobbyText::DraftStatus);
                body.spawn(Node { align_items: AlignItems::FlexStart, ..row(28.0) }).with_children(|cols| {
                    for team in 0..2 {
                        cols.spawn(Node { width: Val::Px(TEAM_W), flex_shrink: 0.0, ..column(8.0) })
                            .with_children(|col| spawn_team(col, team));
                    }
                    cols.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..column(8.0) })
                        .with_children(spawn_maps);
                });
                body.spawn(Node { flex_wrap: FlexWrap::Wrap, row_gap: Val::Px(4.0), ..row(6.0) }).with_children(|picks| {
                    for i in 0..DRAFT_TEAM_ROWS * 2 - 2 {
                        let words = Some(M41LobbyText::DraftUnpicked(i));
                        spawn_m41_button(picks, M41LobbyButton::DraftUnpicked(i), words, "", Val::Px(178.0), LINE_H, 16.0);
                    }
                });
                grow(body);
                body.spawn(row(8.0)).with_children(spawn_server);
            });
            hairline(window);
            window.spawn(Node { height: Val::Px(44.0), ..row(10.0) }).with_children(|foot| {
                grow(foot);
                let mut act = |button, role, label, look, width, height, size| {
                    spawn_m41_button(foot, (button, look), role, label, Val::Px(width), height, size);
                };
                act(M41LobbyButton::CloseDraft, None, "CLOSE", ThemedButton::Tool, 90.0, 36.0, 17.0);
                act(M41LobbyButton::DraftRoll, Some(M41LobbyText::DraftRoll), "Roll", ThemedButton::Chip, 180.0, 44.0, 22.0);
                act(M41LobbyButton::DraftReady, Some(M41LobbyText::DraftReady), "Ready", ThemedButton::Cta, 180.0, 44.0, 22.0);
            });
        });
    });
}

fn spawn_head(head: &mut ChildSpawnerCommands<'_>) {
    text(head, "TEAM & MAP DRAFT", 30.0, PAPER, None, ());
    head.spawn(Node { width: Val::Px(10.0), ..default() });
    text(head, "Ranked rotation", 15.0, MUTED, None, ());
    grow(head);
    for (button, role, width) in [
        (M41LobbyButton::DraftMode, M41LobbyText::DraftMode, 210.0),
        (M41LobbyButton::DraftSize, M41LobbyText::DraftSize, 116.0),
        (M41LobbyButton::DraftSpectator, M41LobbyText::DraftSpectator, 136.0),
    ] {
        spawn_m41_button(head, (button, ThemedButton::Pick), Some(role), "", Val::Px(width), 34.0, 17.0);
    }
}

/// The team's name over a line, and its players: a click on two of them swaps them.
fn spawn_team(col: &mut ChildSpawnerCommands<'_>, team: u8) {
    text(col, "", 18.0, PAPER, None, (M41LobbyText::DraftTeamHeader(team), Face::Display));
    hairline(col);
    col.spawn(seats_node()).with_children(|seats| {
        for row in 0..DRAFT_TEAM_ROWS {
            let seat = (M41LobbyButton::DraftSeat { team, row }, ThemedButton::Line);
            let words = Some(M41LobbyText::DraftSeat { team, row });
            spawn_m41_button(seats, seat, words, "", Val::Percent(100.0), LINE_H, 16.0);
        }
    });
}

fn spawn_maps(col: &mut ChildSpawnerCommands<'_>) {
    col.spawn(row(12.0)).with_children(|r| {
        heading(r, "MAP POOL");
        text(r, "Click a map to veto it", 14.0, MUTED, None, ());
    });
    let node = Node { flex_wrap: FlexWrap::Wrap, column_gap: Val::Percent(1.5), row_gap: Val::Px(3.0), ..default() };
    col.spawn(node).with_children(|grid| {
        for i in 0..DRAFT_MAP_ROWS {
            let map = (M41LobbyButton::DraftMap(i), ThemedButton::Line);
            spawn_m41_button(grid, map, Some(M41LobbyText::DraftMap(i)), "", Val::Percent(49.0), 30.0, 15.0);
        }
    });
}

fn spawn_server(r: &mut ChildSpawnerCommands<'_>) {
    text(r, "DEDICATED SERVER", 15.0, BRASS, Some(150.0), Face::Display);
    spawn_server_buttons(r);
}

/// The address of a dedicated server, the way to it, and the way to run one here.
pub(super) fn spawn_server_buttons(r: &mut ChildSpawnerCommands<'_>) {
    let addr = Some(M41LobbyText::ServerAddr);
    spawn_m41_button(r, M41LobbyButton::ServerAddr, addr, DEFAULT_SERVER_ADDR, Val::Px(280.0), 34.0, 16.0);
    let tool = |button| (button, ThemedButton::Tool);
    spawn_m41_button(r, tool(M41LobbyButton::ServerConnect), None, "CONNECT", Val::Px(110.0), 34.0, 16.0);
    spawn_m41_button(r, tool(M41LobbyButton::ServerSelfHost), None, "SELF-HOST SERVER", Val::Px(170.0), 34.0, 16.0);
}

/// Fill and edge of a button of the draft or of a server, or `None` for any other: those the
/// lobby paints itself.
pub(super) fn draft_paint(lobby: &LobbyState, button: M41LobbyButton) -> Option<(Color, Color)> {
    let draft = lobby.ranked.draft.as_ref();
    let choice = |on: bool| if on { (BRASS_DIM, GO_EDGE) } else { (ROW_BG, STEEL_EDGE) };
    Some(match button {
        // Lit until something is rolled. After that, READY is what to press.
        M41LobbyButton::DraftRoll if draft.is_none_or(|d| d.is_complete()) => (GO, GO_EDGE),
        M41LobbyButton::DraftRoll => choice(false),
        M41LobbyButton::DraftReady => {
            let ready = draft.zip(lobby.draft_local_id()).is_some_and(|(d, id)| d.ready.contains(&id));
            if ready { choice(true) } else { (GO, GO_EDGE) }
        }
        M41LobbyButton::DraftMap(i) if lobby.draft_map_vetoed(i) => (VETO_BG, STEEL_EDGE),
        M41LobbyButton::ServerAddr => (FIELD_BG, if lobby.m41_button_on(button) { BRASS } else { STEEL_EDGE }),
        M41LobbyButton::DraftMap(_)
        | M41LobbyButton::DraftSeat { .. }
        | M41LobbyButton::DraftUnpicked(_)
        | M41LobbyButton::DraftMode
        | M41LobbyButton::DraftSize
        | M41LobbyButton::DraftSpectator
        | M41LobbyButton::CloseDraft
        | M41LobbyButton::OpenDraft
        | M41LobbyButton::ServerConnect
        | M41LobbyButton::ServerSelfHost => choice(lobby.m41_button_on(button)),
        _ => return None,
    })
}
