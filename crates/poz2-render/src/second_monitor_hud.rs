//! The score and the player's stock on the second-monitor tactical map.
//!
//! The window wears the same pieces as the battlefield's HUD: the VP ticker with its two
//! framed bars, the three stars and the match clock at the top, the resources with their
//! retail icons and income under it. They are built by the same functions as the main HUD's
//! and read the same numbers, so the two never disagree. The window can be any size, so the
//! bars give way before a number does, and the resources break onto a second line.

use bevy::prelude::*;

use crate::SimResource;
use crate::gui::{UiIconBank, resource_lines, spawn_resource_readouts, vp_bar_fill_percent, vp_bar_max};
use crate::minimap::{PlaneSky, SecondMonitorTacMapImage};
use crate::set_neq;
use crate::ui_chrome::{Chrome, Plate};

/// A live part of the window's HUD.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SecondMonitorHud {
    /// A team's tickets: the player's own, or the enemy's.
    Tickets { own: bool },
    /// The part of a team's bar that is still full.
    Fill { own: bool },
    /// The star of victory point `n`.
    Star(usize),
    Clock,
    Manpower,
    Munitions,
    Fuel,
    Popcap,
    /// What the mouse does on the map, and whether a ping is up.
    Hint,
}

const HINT: &str = "LMB Look, on a unit Select  |  Shift+Drag Box  |  RMB Order  |  Alt+Drag Draw  |  F9 Close";

/// How far a ticket bar gives way in a narrow window.
const SHORTEST_BAR: Val = Val::Px(36.0);

/// The VP ticker and the resource bar, above the map.
pub(crate) fn spawn_second_monitor_hud(root: &mut ChildSpawnerCommands, icons: &UiIconBank) {
    root.spawn(Node {
        width: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        flex_shrink: 0.0,
        row_gap: Val::Px(3.0),
        ..default()
    })
    .with_children(|ticker| {
        ticker
            .spawn(Node {
                width: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(6.0),
                ..default()
            })
            .with_children(|row| {
                crate::spawn_vp_counter(row, crate::VP_COUNT_FRIENDLY, SecondMonitorHud::Tickets { own: true });
                crate::spawn_vp_bar(row, icons, true, SHORTEST_BAR, (), SecondMonitorHud::Fill { own: true });
                crate::spawn_vp_stars(row, icons, SecondMonitorHud::Star);
                crate::spawn_vp_bar(row, icons, false, SHORTEST_BAR, (), SecondMonitorHud::Fill { own: false });
                crate::spawn_vp_counter(row, crate::VP_COUNT_ENEMY, SecondMonitorHud::Tickets { own: false });
            });
        crate::spawn_match_clock(ticker, SecondMonitorHud::Clock);
    });
    root.spawn((
        Node {
            max_width: Val::Percent(96.0),
            min_height: Val::Px(38.0),
            flex_shrink: 0.0,
            flex_wrap: FlexWrap::Wrap,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            column_gap: Val::Px(26.0),
            row_gap: Val::Px(2.0),
            padding: UiRect::axes(Val::Px(20.0), Val::Px(7.0)),
            border: UiRect::all(Val::Px(1.5)),
            ..default()
        },
        BackgroundColor(Color::srgb(0.08, 0.09, 0.11)),
        BorderColor::all(Color::srgb(0.30, 0.31, 0.32)),
        Chrome::Plate(Plate::Card),
    ))
    .with_children(|bar| {
        spawn_resource_readouts(
            bar,
            icons,
            SecondMonitorHud::Manpower,
            SecondMonitorHud::Munitions,
            SecondMonitorHud::Fuel,
            SecondMonitorHud::Popcap,
        );
    });
}

/// What the score and the resources leave of the window. The map takes the largest square in it.
#[derive(Component)]
pub(crate) struct SecondMonitorMapRoom;

pub(crate) fn spawn_second_monitor_map(root: &mut ChildSpawnerCommands, map: Handle<Image>) {
    root.spawn((
        Node {
            width: Val::Percent(96.0),
            flex_basis: Val::Px(0.0),
            flex_grow: 1.0,
            min_height: Val::Px(0.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        },
        SecondMonitorMapRoom,
    ))
    .with_children(|room| {
        room.spawn((
            ImageNode::new(map),
            // Out of the flow, so that the map never asks for more room than there is.
            Node { position_type: PositionType::Absolute, border: UiRect::all(Val::Px(2.0)), ..default() },
            BorderColor::all(Color::srgba(0.55, 0.64, 0.72, 0.90)),
            SecondMonitorTacMapImage,
            PlaneSky::Tactical,
        ));
    });
}

/// Keeps the map square and as large as the window lets it be.
pub(crate) fn fit_second_monitor_map(
    rooms: Query<(&ComputedNode, &Children), With<SecondMonitorMapRoom>>,
    mut maps: Query<&mut Node, With<SecondMonitorTacMapImage>>,
) {
    for (room, children) in &rooms {
        // In whole pixels of the screen, or it is rounded to one more in one of its directions.
        let side = Val::Px(room.size().min_element().floor() * room.inverse_scale_factor());
        for child in children {
            if let Ok(mut map) = maps.get_mut(*child)
                && (map.width, map.height) != (side, side)
            {
                (map.width, map.height) = (side, side);
            }
        }
    }
}

/// The line under the map.
pub(crate) fn spawn_second_monitor_hint(root: &mut ChildSpawnerCommands) {
    root.spawn((
        Text::new(HINT),
        TextFont { font_size: FontSize::Px(14.0), ..default() },
        TextColor(Color::srgb(0.78, 0.76, 0.66)),
        TextLayout::justify(Justify::Center),
        Node { flex_shrink: 0.0, max_width: Val::Percent(96.0), ..default() },
        SecondMonitorHud::Hint,
    ));
}

/// Keeps the window's numbers, bars and stars on the match.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_second_monitor_hud(
    time: Res<Time>,
    sim: Option<Res<SimResource>>,
    mut parts: Query<(
        &SecondMonitorHud,
        &mut Node,
        Option<&mut Text>,
        Option<&mut TextColor>,
        Option<&mut ImageNode>,
    )>,
) {
    let Some(sim) = sim else { return };
    if parts.is_empty() || sim.world.players.is_empty() {
        return;
    }
    let world = &sim.world;
    let team = world.players.get(usize::from(sim.local_player_id)).map_or(0, |p| usize::from(p.team)).min(1);
    let of = |own: bool| world.team_vp[if own { team } else { 1 - team }];
    let full = vp_bar_max(world);
    let stars = crate::vp_star_tints(&sim, team, time.elapsed_secs());
    let [manpower, munitions, fuel, popcap] = resource_lines(world, sim.local_player_id);
    for (part, mut node, text, color, image) in &mut parts {
        let line = match *part {
            SecondMonitorHud::Fill { own } => {
                set_neq!(node.width, Val::Percent(vp_bar_fill_percent(of(own), full)));
                continue;
            }
            SecondMonitorHud::Star(n) => {
                if let Some(&tint) = stars.get(n) {
                    if let Some(mut image) = image {
                        set_neq!(image.color, tint);
                    }
                    if let Some(mut color) = color {
                        set_neq!(color.0, tint);
                    }
                }
                continue;
            }
            SecondMonitorHud::Tickets { own } => of(own).to_string(),
            SecondMonitorHud::Clock => crate::match_clock_line(&sim),
            SecondMonitorHud::Manpower => manpower.clone(),
            SecondMonitorHud::Munitions => munitions.clone(),
            SecondMonitorHud::Fuel => fuel.clone(),
            SecondMonitorHud::Popcap => popcap.clone(),
            SecondMonitorHud::Hint if world.last_tactical_pings.is_empty() => HINT.to_string(),
            SecondMonitorHud::Hint => format!("PING!  |  {HINT}"),
        };
        if let Some(mut text) = text {
            set_neq!(text.0, line);
        }
    }
}

#[cfg(test)]
#[path = "second_monitor_hud_tests.rs"]
mod tests;
