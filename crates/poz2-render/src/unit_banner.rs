//! What a squad's floating banner says about its state.
//!
//! - **Retreat**: a red `!` over the shield and a soft red glow round it, pulsing, until the
//!   squad is home.
//! - **Upgrades**: how far one has come is the owner's team's business. An enemy only sees the
//!   weapon once it is in the squad's hands.
//! - **The symbol** is the squad's own, by its retail squad: a dismounted Vehicle Crew has the
//!   Riflemen's role and is no Riflemen.

use bevy::prelude::*;
use poz2_sim::{Faction, Squad, SquadId, SquadUpgrade};

use crate::{OVERHEAD_SHIELD_PX, OverheadShieldTint, SimResource, gui, pov_team};

const RETREAT_RED: Color = Color::srgb(0.86, 0.09, 0.07);
/// Pulses of the retreat glow a second.
const GLOW_HZ: f32 = 1.1;
/// Each layer of the glow: px past the shield, and its alpha at the height of a pulse. They lie
/// over each other, so the edge fades out instead of ending in a line.
const GLOW_LAYERS: [(f32, f32); 4] = [(2.0, 0.34), (4.0, 0.22), (6.5, 0.14), (9.5, 0.08)];
/// The `!` badge's width and height.
const MARK_PX: f32 = 13.0;

/// The `!` of a retreating squad.
#[derive(Component)]
pub(crate) struct RetreatMark {
    pub squad_id: SquadId,
}

/// One layer of the glow round a retreating squad's shield.
#[derive(Component)]
pub(crate) struct RetreatGlow {
    pub squad_id: SquadId,
    layer: usize,
}

/// Whether `viewer` may read the running orders of `team`: upgrades, reinforcements, timed
/// abilities. Their own side's and their allies' are theirs to know, an observer reads
/// everybody's, and an enemy never does, however well he sees the squad.
pub(crate) fn reads_orders_of(viewer: Option<u8>, team: u8) -> bool {
    viewer.is_none_or(|v| v == team)
}

/// The upgrade `sq` is fitting, if the viewer may know: their own side's, or everybody's for an
/// observer.
pub(crate) fn upgrade_shown(sim: &SimResource, sq: &Squad) -> Option<(SquadUpgrade, f32, f32)> {
    reads_orders_of(pov_team(sim.fog_pov), sq.team).then(|| gui::upgrade_in_progress(&sim.world, sq))?
}

/// The symbol on the shield of `sq`, which fights for `faction`.
pub(crate) fn banner_symbol(sq: &Squad, faction: Faction) -> &'static str {
    match gui::squad_retail_icons(faction, &sq.retail_squad, &sq.display_name) {
        Some((_, _, symbol)) => symbol,
        None => gui::overhead_symbol_name(faction, sq.role, &sq.display_name, sq.weapon.is_mortar),
    }
}

/// How strong the glow is at `secs`, 0.35 to 1: it never goes out while the squad runs.
pub(crate) fn glow_pulse(secs: f32) -> f32 {
    let wave = 0.5 + 0.5 * (secs * GLOW_HZ * std::f32::consts::TAU).sin();
    0.35 + 0.65 * wave
}

/// The `!`, above the shield. Drawn from a disc and a letter, so it is sharp at any UI scale.
pub(crate) fn spawn_retreat_mark(root: &mut ChildSpawnerCommands, id: SquadId) {
    root.spawn((
        RetreatMark { squad_id: id },
        Node {
            width: Val::Px(MARK_PX),
            height: Val::Px(MARK_PX),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            display: Display::None,
            border_radius: BorderRadius::MAX,
            ..default()
        },
        BackgroundColor(RETREAT_RED),
        crate::ui_chrome::NoChrome,
        Pickable::IGNORE,
    ))
    .with_child((
        Text::new("!"),
        TextFont { font_size: FontSize::Px(13.0), ..default() },
        crate::ui_theme::Face::Display,
        TextColor(Color::WHITE),
        Pickable::IGNORE,
    ));
}

/// The glow: copies of the shield behind it, each a little larger and fainter than the last.
/// They come first in the shield's node, so everything else is drawn over them.
pub(crate) fn spawn_retreat_glow(shield: &mut ChildSpawnerCommands, id: SquadId, art: &Handle<Image>) {
    for (layer, (reach, _)) in GLOW_LAYERS.into_iter().enumerate().rev() {
        shield.spawn((
            RetreatGlow { squad_id: id, layer },
            ImageNode { image: art.clone(), color: RETREAT_RED.with_alpha(0.0), ..default() },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(-reach),
                top: Val::Px(-reach),
                width: Val::Px(OVERHEAD_SHIELD_PX.0 + 2.0 * reach),
                height: Val::Px(OVERHEAD_SHIELD_PX.1 + 2.0 * reach),
                display: Display::None,
                ..default()
            },
            Pickable::IGNORE,
        ));
    }
}

/// Show both on retreating squads, faded with the rest of their banner.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_retreat_banners(
    time: Res<Time>,
    sim: Res<SimResource>,
    shields: Query<(&OverheadShieldTint, &ImageNode), Without<RetreatGlow>>,
    mut marks: Query<(&RetreatMark, &mut Node, &mut BackgroundColor, &Children), Without<RetreatGlow>>,
    mut letters: Query<&mut TextColor>,
    mut glows: Query<(&RetreatGlow, &mut Node, &mut ImageNode), Without<RetreatMark>>,
) {
    let running = |id: SquadId| sim.world.squads.get(&id).is_some_and(|sq| sq.retreating && sq.models > 0);
    let shown = |on: bool| if on { Display::Flex } else { Display::None };
    // The shield's own alpha is the banner's fade with the distance.
    let fade = |id: SquadId| shields.iter().find(|(s, _)| s.squad_id == id).map_or(1.0, |(_, img)| img.color.alpha());
    let pulse = glow_pulse(time.elapsed_secs());
    for (mark, mut node, mut disc, children) in &mut marks {
        let on = running(mark.squad_id);
        if node.display != shown(on) {
            node.display = shown(on);
        }
        if !on {
            continue;
        }
        let alpha = fade(mark.squad_id);
        disc.set_if_neq(BackgroundColor(RETREAT_RED.with_alpha(alpha)));
        for child in children {
            if let Ok(mut color) = letters.get_mut(*child) {
                let white = Color::WHITE.with_alpha(alpha);
                if color.0 != white {
                    color.0 = white;
                }
            }
        }
    }
    for (glow, mut node, mut image) in &mut glows {
        let on = running(glow.squad_id);
        if node.display != shown(on) {
            node.display = shown(on);
        }
        if on {
            image.color = RETREAT_RED.with_alpha(GLOW_LAYERS[glow.layer].1 * pulse * fade(glow.squad_id));
        }
    }
}

#[cfg(test)]
#[path = "unit_banner_tests.rs"]
mod tests;
