//! The commanders on the Team Status panel: a portrait beside every teammate, and on hover the
//! pictures of its five abilities with the Command Points each one needs.
//!
//! The panel lists the local player's own team only ([`team_status_rows`]), so an enemy's pick
//! never gets here.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use poz2_sim::RetailCommander;

use super::{
    CommanderPreviewAbility, HUD_GOLD, M41HudText, MINIMAP_BOX_PX, TEAM_OVERLAY_ROWS, TeamStatusRow, UiIconBank,
    commander_preview_of, team_status_rows,
};
use crate::SimResource;
use crate::hud_scale::{MinimapPlace, hud_canvas};
use crate::input::PlayerControlState;
use crate::lobby::{GOLD, PAPER};
use crate::player_names::NameSource;
use crate::ui_button::Interaction;
use crate::ui_chrome::NoChrome;
use crate::ui_theme::{Face, Skin};

/// Side of the portrait.
const PORTRAIT: f32 = 44.0;
/// Side of an ability's picture on the hover strip.
const ABILITY_ICON: f32 = 40.0;
/// Every retail commander has five.
const ABILITIES: u8 = 5;

/// Top of the column with the TEAM button and the panel under it, and how far up it may go
/// where the window is too low for that: to the foot of the match clock.
pub(super) const COLUMN_TOP: f32 = 286.0;
const COLUMN_HIGHEST: f32 = 52.0;
/// Room left between the column's foot and what stands on the minimap.
const COLUMN_FOOT_GAP: f32 = 6.0;

const WELL_BG: Color = Color::srgb(0.055, 0.060, 0.066);
const WELL_EDGE: Color = Color::srgba(0.62, 0.58, 0.40, 0.95);
const SHADE: Color = Color::srgb(0.17, 0.18, 0.20);

/// The well of overlay row `n` that holds the commander's picture, or the shade of one.
#[derive(Component, Clone, Copy)]
pub struct CommanderWell(pub u8);

/// The picture itself, once a commander is picked.
#[derive(Component, Clone, Copy)]
pub struct CommanderFace(pub u8);

/// The dark figure with a question mark, until one is.
#[derive(Component, Clone, Copy)]
pub struct CommanderShade(pub u8);

/// The abilities of row `n`'s commander, shown beside the panel while the pointer is on its well.
#[derive(Component, Clone, Copy)]
pub struct AbilityStrip(pub u8);

/// Ability `slot` on the strip of row `row`.
#[derive(Component, Clone, Copy)]
pub struct AbilityPicture {
    pub row: u8,
    pub slot: u8,
}

/// The words on the strip.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum StripText {
    Commander(u8),
    Cost { row: u8, slot: u8 },
}

/// `3 CP`.
pub fn cp_label(ability: &CommanderPreviewAbility) -> String {
    format!("{} CP", ability.cp)
}

pub(super) fn spawn_commander_well(row_box: &mut ChildSpawnerCommands, row: u8) {
    row_box
        .spawn((
            CommanderWell(row),
            NoChrome,
            Interaction::default(),
            Node {
                width: Val::Px(PORTRAIT),
                height: Val::Px(PORTRAIT),
                flex_shrink: 0.0,
                border: UiRect::all(Val::Px(1.0)),
                overflow: Overflow::clip(),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(WELL_BG),
            BorderColor::all(WELL_EDGE),
        ))
        .with_children(|well| {
            spawn_shade(well, row);
            well.spawn((
                CommanderFace(row),
                ImageNode::default(),
                Node { width: Val::Percent(100.0), height: Val::Percent(100.0), display: Display::None, ..default() },
                Pickable::IGNORE,
            ));
        });
}

/// Head and shoulders with a question mark over them, drawn from plain boxes.
fn spawn_shade(well: &mut ChildSpawnerCommands, row: u8) {
    let part = |left: f32, top: f32, w: f32, h: f32| Node {
        position_type: PositionType::Absolute,
        left: Val::Px(left),
        top: Val::Px(top),
        width: Val::Px(w),
        height: Val::Px(h),
        ..default()
    };
    let inside = PORTRAIT - 2.0;
    well.spawn((
        CommanderShade(row),
        NoChrome,
        Node {
            width: Val::Px(inside),
            height: Val::Px(inside),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(|shade| {
        let (head, chest) = (18.0, 34.0);
        for (node, radius) in [
            (part((inside - head) / 2.0, 6.0, head, head), BorderRadius::MAX),
            (part((inside - chest) / 2.0, 26.0, chest, inside - 26.0), BorderRadius::top(Val::Px(14.0))),
        ] {
            shade.spawn((Node { border_radius: radius, ..node }, BackgroundColor(SHADE), NoChrome, Pickable::IGNORE));
        }
        shade.spawn((
            Text::new("?"),
            TextFont { font_size: FontSize::Px(20.0), ..default() },
            TextColor(HUD_GOLD),
            Pickable::IGNORE,
        ));
    });
}

/// The strip hangs off the right end of its row, `clear` pixels on, past the panel's edge.
pub(super) fn spawn_ability_strip(row_box: &mut ChildSpawnerCommands, row: u8, clear: f32) {
    let line = |text: StripText, size: f32, color: Color| {
        (
            text,
            Text::default(),
            TextFont { font_size: FontSize::Px(size), ..default() },
            TextColor(color),
            TextLayout::no_wrap(),
            Face::Strong,
            Pickable::IGNORE,
        )
    };
    row_box
        .spawn((
            AbilityStrip(row),
            Skin::Tip,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(100.0),
                bottom: Val::Px(0.0),
                margin: UiRect::left(Val::Px(clear)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                padding: UiRect::all(Val::Px(10.0)),
                border: UiRect::all(Val::Px(1.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::NONE),
            BorderColor::all(Color::NONE),
            Pickable::IGNORE,
        ))
        .with_children(|strip| {
            strip.spawn(line(StripText::Commander(row), 15.0, GOLD));
            strip.spawn(Node { column_gap: Val::Px(5.0), ..default() }).with_children(|icons| {
                for slot in 0..ABILITIES {
                    icons
                        .spawn(Node {
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::Center,
                            row_gap: Val::Px(2.0),
                            ..default()
                        })
                        .with_children(|tile| {
                            tile.spawn((
                                AbilityPicture { row, slot },
                                ImageNode::default(),
                                Node { width: Val::Px(ABILITY_ICON), height: Val::Px(ABILITY_ICON), ..default() },
                                Pickable::IGNORE,
                            ));
                            tile.spawn(line(StripText::Cost { row, slot }, 13.0, PAPER));
                        });
                }
            });
        });
}

/// The column of the TEAM button and the panel.
#[derive(Component)]
pub struct TeamColumn;

/// Begin the column higher on a low window, so that the panel ends above the minimap.
pub fn place_team_column(
    place: MinimapPlace,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<Res<UiScale>>,
    mut columns: Query<(&mut Node, &ComputedNode), With<TeamColumn>>,
) {
    let foot = hud_canvas(&windows, ui_scale.as_deref()).y - MINIMAP_BOX_PX.1 - place.lift() - COLUMN_FOOT_GAP;
    for (mut node, laid) in &mut columns {
        let height = laid.size().y * laid.inverse_scale_factor();
        let top = Val::Px((foot - height).clamp(COLUMN_HIGHEST, COLUMN_TOP).round());
        if node.top != top {
            node.top = top;
        }
    }
}

type FaceParts<'a> = (
    &'a mut Node,
    Option<&'a CommanderFace>,
    Option<&'a CommanderShade>,
    Option<&'a AbilityStrip>,
    Option<&'a mut ImageNode>,
);
type AnyFacePart = Or<(With<CommanderFace>, With<CommanderShade>, With<AbilityStrip>)>;

/// The nodes [`paint_team_commanders`] fills.
#[derive(SystemParam)]
pub struct CommanderNodes<'w, 's> {
    wells: Query<'w, 's, (&'static CommanderWell, &'static Interaction)>,
    parts: Query<'w, 's, FaceParts<'static>, (AnyFacePart, Without<AbilityPicture>)>,
    pictures: Query<'w, 's, (&'static AbilityPicture, &'static mut ImageNode)>,
    words: Query<'w, 's, (&'static StripText, &'static mut Text)>,
    tags: Query<'w, 's, (&'static M41HudText, &'static mut TextColor)>,
}

/// Put every teammate's commander on their row, and open the strip of the one pointed at.
pub fn paint_team_commanders(
    sim: Option<Res<SimResource>>,
    ctrl: Option<Res<PlayerControlState>>,
    icons: Option<Res<UiIconBank>>,
    names: NameSource,
    mut nodes: CommanderNodes,
) {
    let (Some(sim), Some(ctrl)) = (sim, ctrl) else {
        return;
    };
    if !ctrl.team_overlay.visible {
        return;
    }
    let rows: Vec<TeamStatusRow> = team_status_rows(&sim.world, sim.local_player_id, |pid| names.of(&sim, pid));
    let commander = |row: u8| -> Option<&'static RetailCommander> { rows.get(usize::from(row))?.commander };
    let picture = |symbol: &str| icons.as_deref().and_then(|bank| bank.get(symbol));
    let hovered = nodes.wells.iter().find(|(_, i)| **i != Interaction::None).map(|(well, _)| well.0);
    for (mut node, face, shade, strip, image) in &mut nodes.parts {
        let shown = if let Some(face) = face {
            let portrait = commander(face.0).and_then(|c| picture(c.portrait_icon));
            let shown = portrait.is_some();
            if let (Some(portrait), Some(mut image)) = (portrait, image)
                && image.image != portrait
            {
                image.image = portrait;
            }
            shown
        } else if let Some(shade) = shade {
            commander(shade.0).is_none_or(|c| picture(c.portrait_icon).is_none())
        } else {
            strip.is_some_and(|s| hovered == Some(s.0) && commander(s.0).is_some())
        };
        let want = if shown { Display::Flex } else { Display::None };
        if node.display != want {
            node.display = want;
        }
    }
    for (role, mut color) in &mut nodes.tags {
        if let M41HudText::RowTag(row) = *role
            && let Some(row) = rows.get(usize::from(row))
        {
            let want = row.name.pilot.color();
            if color.0 != want {
                color.0 = want;
            }
        }
    }
    // One strip at most is open, and only that one is worth filling.
    let Some((row, commander)) = hovered.and_then(|row| Some((row, commander(row)?))) else {
        return;
    };
    debug_assert!(row < TEAM_OVERLAY_ROWS);
    let preview = commander_preview_of(Some(&sim.world.stats), commander);
    for (at, mut image) in &mut nodes.pictures {
        if at.row == row
            && let Some(icon) = preview.abilities.get(usize::from(at.slot)).and_then(|a| picture(&a.icon))
            && image.image != icon
        {
            image.image = icon;
        }
    }
    for (which, mut text) in &mut nodes.words {
        let want = match *which {
            StripText::Commander(r) if r == row => preview.name.clone(),
            StripText::Cost { row: r, slot } if r == row => {
                preview.abilities.get(usize::from(slot)).map(cp_label).unwrap_or_default()
            }
            _ => continue,
        };
        if text.0 != want {
            text.0 = want;
        }
    }
}

#[cfg(test)]
#[path = "team_status_tests.rs"]
mod tests;
