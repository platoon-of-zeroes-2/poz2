//! The window of the saved replays: newest first, with what is in the chosen one beside them
//! ([`crate::replay_takeover`]).

use std::path::Path;

use bevy::prelude::*;
use poz2_sim::{Faction, SIM_TICK_HZ};

use super::hints::Hint;
use super::widgets::{button, row, text};
use super::window::{FOOT_BUTTON, LIST_GAP, LIST_WINDOW, TAB_H, grow, list_row, scroll_list, shade, window};
use super::{
    BRASS, ListScroll, LobbyButton, LobbyOverlayLayer, LobbyState, LobbyTextRole, MUTED, PAPER, REPLAY_ROWS, ROW_BG, STEEL_EDGE,
    SavedReplayEntry, unix_now,
};
use crate::ui_theme::{ThemedButton, hairline};

/// The window itself, without the shade behind it.
#[derive(Component)]
pub(crate) struct ReplaysWindow;

pub(super) fn spawn_replays_window(root: &mut ChildSpawnerCommands<'_>, folder: Option<&Path>) {
    root.spawn((LobbyOverlayLayer::ReplaysModal, shade(208))).with_children(|shade| {
        window(shade, LIST_WINDOW, ReplaysWindow, (), |panel| {
            panel.spawn(Node { min_height: Val::Px(TAB_H), ..row(20.0) }).with_children(|head| {
                text(head, "REPLAYS", 30.0, PAPER, None, ());
                text(head, "", 14.0, MUTED, None, LobbyTextRole::ReplaysSummary);
            });
            hairline(panel);
            let body = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_height: Val::Px(0.0), column_gap: Val::Px(28.0), ..default() };
            panel.spawn(body).with_children(|body| {
                scroll_list(body, (ListScroll::Replays, ScrollPosition::default()), LIST_GAP, |list| {
                    for i in 0..REPLAY_ROWS as u8 {
                        list_row(list, LobbyButton::ReplayRow(i), LobbyTextRole::ReplayLine(i), LobbyTextRole::ReplayFacts(i));
                    }
                });
                crate::replay_takeover::spawn_replay_details(body);
            });
            hairline(panel);
            panel.spawn(row(10.0)).with_children(|foot| {
                let mut tool = |kind: LobbyButton, caption: &str, width: f32, hint: Hint| {
                    let kind = (kind, ThemedButton::Tool, hint);
                    button(foot, kind, caption, (), Val::Px(width), FOOT_BUTTON.0, FOOT_BUTTON.1, ROW_BG, STEEL_EDGE);
                };
                tool(LobbyButton::ReplayRename, "RENAME", 72.0, Hint::line("A replay with a name of its own is kept for good."));
                tool(LobbyButton::ReplayDelete, "DELETE", 68.0, Hint::default());
                let folder = folder.map(|folder| folder.display().to_string()).unwrap_or_default();
                tool(LobbyButton::ReplayFolder, "OPEN REPLAYS FOLDER", 162.0, Hint::line(&folder));
                // A new name is typed here.
                text(foot, "", 14.0, BRASS, None, LobbyTextRole::ReplayRenameText);
                grow(foot);
                button(foot, (LobbyButton::CloseReplays, ThemedButton::Tool), "CLOSE", (), Val::Px(62.0), FOOT_BUTTON.0, FOOT_BUTTON.1, ROW_BG, STEEL_EDGE);
            });
        });
    });
}

/// What [`crate::ui_capture`] shows: a dozen matches of the last days, on the maps there are.
pub(crate) fn stage_replays_demo(state: &mut LobbyState) {
    let entry = |i: usize, map: &super::MapCatalogEntry| {
        let per_side = map.max_players as usize / 2;
        let army = |seat: usize| Faction::all()[(seat + i) % Faction::all().len()];
        SavedReplayEntry {
            path: format!("{i}.pz2rec").into(),
            name: "The bridge held".into(),
            is_autosave: i % 4 != 2,
            timestamp_unix: unix_now().saturating_sub(3_600 * (2 + 17 * i as u64)),
            map_name: map.display_name.clone(),
            players: (0..2 * per_side).map(|seat| (u8::from(seat >= per_side), army(seat))).collect(),
            total_ticks: (700 + 311 * i as u64) * u64::from(SIM_TICK_HZ),
            damaged: i == 5,
            map_path: map.scenario_path.clone(),
            build: poz2_version::wire_version(),
            player_names: (0..2 * per_side).map(|seat| if seat == 0 { "Player" } else { "CPU" }.into()).collect(),
            winner: (i % 3 != 1).then_some((i % 2) as u8),
            rules: Default::default(),
            computer_players: (1..2 * per_side as u8).collect(),
            local_player_id: 0,
        }
    };
    let maps = super::filtered_maps(state);
    state.replay_entries = maps.iter().step_by(3).take(12).enumerate().map(|(i, map)| entry(i, map)).collect();
    state.replay_selected = (!state.replay_entries.is_empty()).then_some(0);
    state.replays_modal_open = true;
}
