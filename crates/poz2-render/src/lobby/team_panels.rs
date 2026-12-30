//! The Custom Match team panels (BUG-420).
//!
//! Each roster column used to be a retail frame sprite stretched over a 440 px tall box,
//! its grain smeared into soft streaks. It is now flat chrome-free steel with a sharp
//! 64 px plate grain tiled 1:1 (never stretched), tinted by the side the team fights on:
//! Allies a cool steel-blue, Axis a warm charcoal-crimson. The Stalingrad painting behind
//! the lobby still shows round the panels.
//!
//! Milestone 81: the M75 grain was one random value per pixel row ("rolled steel"), which
//! on a monitor read as scanlines across the whole panel. The grain is now a matte,
//! direction-free speckle over a soft mottle (dark steel-slate, like the back of a field
//! map board), and each column carries a radial vignette ([`LobbyPanelVignette`]) that
//! darkens its corners.

use bevy::prelude::*;
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::ui::widget::NodeImageMode;

use super::hidden_armies::shown_team_side;
use super::team_sides::TeamSide;
use super::{LobbyRosterColumn, LobbyState};
use crate::ui_theme::{UiTheme, riveted};

/// Side of the grain tile, pixels (drawn 1:1).
pub(crate) const TEAM_PANEL_TILE_PX: u32 = 64;

/// The fill under the grain, by side: dark enough that white roster text stays crisp.
pub(crate) fn team_panel_base(side: TeamSide) -> Color {
    match side {
        TeamSide::Allies => Color::srgba(0.055, 0.078, 0.110, 0.95),
        TeamSide::Axis => Color::srgba(0.095, 0.052, 0.050, 0.95),
        TeamSide::Mixed => Color::srgba(0.070, 0.074, 0.080, 0.95),
    }
}

/// The grain's tint, by side: Allies cool steel-blue, Axis warm charcoal-crimson.
pub(crate) fn team_panel_tint(side: TeamSide) -> Color {
    match side {
        TeamSide::Allies => Color::srgba(0.42, 0.56, 0.74, 0.55),
        TeamSide::Axis => Color::srgba(0.66, 0.30, 0.27, 0.55),
        TeamSide::Mixed => Color::srgba(0.50, 0.52, 0.55, 0.50),
    }
}

/// Period (px) of the grain's soft mottle; it divides [`TEAM_PANEL_TILE_PX`], so the
/// tile repeats without a seam.
const TEAM_PANEL_MOTTLE_PX: u32 = 16;

fn grain_hash(a: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ 0x85EB_CA6B;
    h ^= h >> 15;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^ (h >> 13)
}

/// Grey value of the grain tile at `(x, y)`: a fine matte speckle over a soft mottle,
/// darker than mid-grey so the tile only ever darkens. M81: no value depends on the row
/// or the column alone, so the tile has no streak in either direction (the M75 grain
/// drew one streak per pixel row, which read as scanlines).
pub(crate) fn team_panel_grain(x: u32, y: u32) -> u8 {
    let n = TEAM_PANEL_TILE_PX;
    let (x, y) = (x % n, y % n);
    // Speckle: one hash per texel, mixed from both coordinates.
    let speckle = (grain_hash(x.wrapping_mul(0x0001_0193) ^ y.wrapping_mul(0x9E37_79B9).rotate_left(13)) % 13) as f32 - 6.0;
    // Mottle: bilinear value noise on a lattice that wraps at the tile's edge.
    let cells = n / TEAM_PANEL_MOTTLE_PX;
    let lattice = |cx: u32, cy: u32| (grain_hash((cx % cells) * 7919 + (cy % cells) * 104_729 + 17) % 1000) as f32 / 999.0;
    let (fx, fy) = (x as f32 / TEAM_PANEL_MOTTLE_PX as f32, y as f32 / TEAM_PANEL_MOTTLE_PX as f32);
    let (cx, cy) = (fx.floor() as u32, fy.floor() as u32);
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (ease(fx.fract()), ease(fy.fract()));
    let top = lattice(cx, cy) * (1.0 - tx) + lattice(cx + 1, cy) * tx;
    let bottom = lattice(cx, cy + 1) * (1.0 - tx) + lattice(cx + 1, cy + 1) * tx;
    let mottle = (top * (1.0 - ty) + bottom * ty - 0.5) * 6.0;
    (70.0 + speckle + mottle).round().clamp(40.0, 100.0) as u8
}

/// The 64 px grain tile, sampled nearest so it stays sharp at any UI scale.
pub(crate) fn team_panel_tile_image() -> Image {
    let n = TEAM_PANEL_TILE_PX;
    let mut rgba = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let v = team_panel_grain(x, y);
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let mut image = Image::new(
        Extent3d { width: n, height: n, depth_or_array_layers: 1 },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::nearest();
    image
}

/// The tiled, unstretched image mode of the panels.
pub(crate) fn team_panel_image_mode() -> NodeImageMode {
    NodeImageMode::Tiled { tile_x: true, tile_y: true, stretch_value: 1.0 }
}

/// M81: the soft radial shade laid over a roster column, under its rows: clear in the
/// middle, darker toward the corners, so the panel reads as a lit board and not a flat
/// fill. Spawned by the lobby as the column's last child; [`sync_team_panel_look`] gives
/// it its image and keeps it over the visible part of a scrolled column.
#[derive(Component)]
pub struct LobbyPanelVignette;

/// Side of the vignette image, pixels. A smooth gradient, so stretching it is safe.
pub(crate) const PANEL_VIGNETTE_PX: u32 = 96;
/// Darkest alpha of the vignette, in a corner (0..255).
pub(crate) const PANEL_VIGNETTE_MAX_ALPHA: f32 = 150.0;

/// Alpha (0..255) of the vignette at `(x, y)`: 0 in the middle third, easing to
/// [`PANEL_VIGNETTE_MAX_ALPHA`] in the corners. Dithered by half a step, so the 8-bit
/// ramp never shows as bands (or as lines) when it is stretched over a tall column.
pub(crate) fn panel_vignette_alpha(x: u32, y: u32) -> u8 {
    let n = PANEL_VIGNETTE_PX as f32;
    let (dx, dy) = ((x as f32 + 0.5) / n * 2.0 - 1.0, (y as f32 + 0.5) / n * 2.0 - 1.0);
    // Distance from the centre, 1 at the middle of an edge and 1.41 in a corner.
    let r = (dx * dx + dy * dy).sqrt();
    let t = ((r - 0.35) / (1.41 - 0.35)).clamp(0.0, 1.0);
    let ease = t * t * (3.0 - 2.0 * t);
    let dither = (grain_hash(x * 131 + y * 7919 + 5) % 1000) as f32 / 999.0 - 0.5;
    (ease * PANEL_VIGNETTE_MAX_ALPHA + dither).round().clamp(0.0, 255.0) as u8
}

/// The vignette: black with [`panel_vignette_alpha`], sampled linearly.
pub(crate) fn panel_vignette_image() -> Image {
    let n = PANEL_VIGNETTE_PX;
    let mut rgba = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            rgba.extend_from_slice(&[0, 0, 0, panel_vignette_alpha(x, y)]);
        }
    }
    let mut image = Image::new(
        Extent3d { width: n, height: n, depth_or_array_layers: 1 },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::linear();
    image
}

/// The vignette's node: stretched over its column's whole padding box, behind the rows,
/// and never in the pointer's way.
pub(crate) fn panel_vignette_node() -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(0.0),
        top: Val::Px(0.0),
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        ..default()
    }
}

/// Keep each roster column's fill and grain on its team's current side, and its vignette
/// (M81) drawn and over the part of the column in view.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_team_panel_look(
    mut commands: Commands,
    theme: Option<Res<UiTheme>>,
    lobby: Option<Res<LobbyState>>,
    mut images: ResMut<Assets<Image>>,
    mut tile: Local<Option<Handle<Image>>>,
    mut shade: Local<Option<Handle<Image>>>,
    mut columns: Query<
        (Entity, &LobbyRosterColumn, &mut BackgroundColor, Option<&mut ImageNode>, Option<&ScrollPosition>),
        Without<LobbyPanelVignette>,
    >,
    mut vignettes: Query<(Entity, &Parent, &mut Node, Option<&mut ImageNode>), With<LobbyPanelVignette>>,
) {
    let Some(lobby) = lobby else { return };
    if columns.is_empty() {
        return;
    }
    let steel = riveted(theme.as_deref());
    let tile = tile.get_or_insert_with(|| images.add(team_panel_tile_image())).clone();
    for (entity, column, mut bg, image, _) in &mut columns {
        let side = shown_team_side(&lobby, column.0);
        // A flat theme has no panel: the seats stand on the painting.
        let (base, tint) = if steel { (team_panel_base(side), team_panel_tint(side)) } else { (Color::NONE, Color::NONE) };
        bg.set_if_neq(BackgroundColor(base));
        match image {
            Some(mut image) => {
                if image.color != tint {
                    image.color = tint;
                }
            }
            None => {
                commands.entity(entity).insert(ImageNode {
                    image: tile.clone(),
                    color: tint,
                    image_mode: team_panel_image_mode(),
                    ..default()
                });
            }
        }
    }
    for (entity, parent, mut node, image) in &mut vignettes {
        let tint = if steel { Color::WHITE } else { Color::NONE };
        match image {
            Some(mut image) => {
                if image.color != tint {
                    image.color = tint;
                }
            }
            None => {
                let shade = shade.get_or_insert_with(|| images.add(panel_vignette_image())).clone();
                commands.entity(entity).insert(ImageNode { image: shade, color: tint, ..default() });
            }
        }
        // A scrolled column moves its children; the shade stays over the visible box.
        let scrolled = columns.get(parent.get()).ok().and_then(|c| c.4).map_or(0.0, |s| s.offset_y);
        let top = Val::Px(scrolled.max(0.0));
        if node.top != top {
            node.top = top;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(c: Color) -> [f32; 3] {
        let s = c.to_srgba();
        [s.red, s.green, s.blue]
    }

    /// BUG-420: Allies panels read cool steel-blue, Axis warm charcoal-crimson, both dark
    /// enough under white roster text, and the two sides never look alike.
    #[test]
    fn bug420_team_panels_are_tinted_by_side() {
        let [ar, _, ab] = rgb(team_panel_tint(TeamSide::Allies));
        let [xr, _, xb] = rgb(team_panel_tint(TeamSide::Axis));
        assert!(ab > ar, "Allies grain is cool");
        assert!(xr > xb, "Axis grain is warm");
        let [ar, _, ab] = rgb(team_panel_base(TeamSide::Allies));
        let [xr, _, xb] = rgb(team_panel_base(TeamSide::Axis));
        assert!(ab > ar && xr > xb, "the fills lean the same ways");
        for side in [TeamSide::Allies, TeamSide::Axis, TeamSide::Mixed] {
            let base = team_panel_base(side).to_srgba();
            assert!(base.alpha >= 0.9, "{side:?}: opaque enough to hide the painting under text");
            assert!(base.red.max(base.green).max(base.blue) < 0.15, "{side:?}: dark under white text");
        }
        assert_ne!(team_panel_base(TeamSide::Allies), team_panel_base(TeamSide::Axis));
    }

    /// BUG-420: the grain is a sharp 64 px tile drawn 1:1 and repeated, never one sprite
    /// stretched over the column; it only darkens, and its grain wraps without a seam.
    #[test]
    fn bug420_team_panel_grain_tiles_sharp_and_unstretched() {
        let image = team_panel_tile_image();
        let size = image.texture_descriptor.size;
        assert_eq!((size.width, size.height), (TEAM_PANEL_TILE_PX, TEAM_PANEL_TILE_PX));
        assert!(matches!(
            &image.sampler,
            bevy::image::ImageSampler::Descriptor(d) if matches!(d.mag_filter, bevy::image::ImageFilterMode::Nearest)
        ));
        assert!(matches!(
            team_panel_image_mode(),
            NodeImageMode::Tiled { tile_x: true, tile_y: true, stretch_value } if stretch_value == 1.0
        ));
        let n = TEAM_PANEL_TILE_PX;
        let values: Vec<u8> = (0..n).flat_map(|y| (0..n).map(move |x| team_panel_grain(x, y))).collect();
        assert!(values.iter().all(|v| (40..=100).contains(v)), "darker than mid-grey");
        let (lo, hi) = (values.iter().min().unwrap(), values.iter().max().unwrap());
        assert!(hi - lo >= 12, "a visible grain, not a flat fill: {lo}..{hi}");
        // The mottle wraps at the tile's edge, so neighbouring tiles join: the two edge
        // texels of a row differ by no more than two neighbours inside the tile do.
        for y in 0..n {
            let edge = |x| i32::from(team_panel_grain(x, y));
            assert!((edge(0) - edge(n - 1)).abs() <= 16, "row {y} seam");
            assert_eq!(team_panel_grain(n, y), team_panel_grain(0, y), "the tile repeats");
        }
    }

    /// M81: the panel grain has no scanlines. The M75 grain gave every pixel row its own
    /// brightness, so the row averages spread as wide as the grain itself; now a row (or a
    /// column) averages out to the tile's mean, and no line stands out from its neighbours.
    #[test]
    fn m81_team_panel_grain_has_no_horizontal_or_vertical_streaks() {
        let n = TEAM_PANEL_TILE_PX;
        let at = |x: u32, y: u32| f32::from(team_panel_grain(x, y));
        let mean = (0..n).flat_map(|y| (0..n).map(move |x| (x, y))).map(|(x, y)| at(x, y)).sum::<f32>() / (n * n) as f32;
        let texel_sd = ((0..n).flat_map(|y| (0..n).map(move |x| (x, y))).map(|(x, y)| (at(x, y) - mean).powi(2)).sum::<f32>()
            / (n * n) as f32)
            .sqrt();
        assert!(texel_sd > 2.5, "a visible matte grain: {texel_sd}");
        let rows: Vec<f32> = (0..n).map(|y| (0..n).map(|x| at(x, y)).sum::<f32>() / n as f32).collect();
        let cols: Vec<f32> = (0..n).map(|x| (0..n).map(|y| at(x, y)).sum::<f32>() / n as f32).collect();
        for (name, lines) in [("row", &rows), ("column", &cols)] {
            let sd = (lines.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n as f32).sqrt();
            assert!(sd < texel_sd * 0.4, "{name} averages spread {sd} against a grain of {texel_sd}");
            // No single line jumps from the one beside it (a scanline is exactly that).
            for i in 0..n as usize {
                let step = (lines[i] - lines[(i + 1) % n as usize]).abs();
                assert!(step < 3.0, "{name} {i} steps {step} from the next");
            }
        }
        // The M75 streak formula, for contrast: its rows spread about as wide as its grain.
        let old = |x: u32, y: u32| {
            let streak = (grain_hash(y) % 23) as f32 - 11.0;
            let speckle = (grain_hash(x * 131 + y * 7919) % 15) as f32 - 7.0;
            (70.0 + streak + speckle).clamp(40.0, 100.0)
        };
        let old_rows: Vec<f32> = (0..n).map(|y| (0..n).map(|x| old(x, y)).sum::<f32>() / n as f32).collect();
        let old_mean = old_rows.iter().sum::<f32>() / n as f32;
        let old_sd = (old_rows.iter().map(|v| (v - old_mean).powi(2)).sum::<f32>() / n as f32).sqrt();
        let new_sd = (rows.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n as f32).sqrt();
        assert!(old_sd > 4.0 * new_sd, "old rows {old_sd}, new rows {new_sd}");
    }

    /// M81: the vignette is a radial shade: clear in the middle, darkest in the corners,
    /// the same along both axes, and smooth (no banding step, so no line when stretched).
    #[test]
    fn m81_panel_vignette_is_radial_smooth_and_clear_in_the_middle() {
        let n = PANEL_VIGNETTE_PX;
        let a = |x: u32, y: u32| i32::from(panel_vignette_alpha(x, y));
        assert!(a(n / 2, n / 2) <= 1, "clear centre: {}", a(n / 2, n / 2));
        let corner = a(0, 0);
        assert!((120..=160).contains(&corner), "corner {corner}");
        assert!(a(0, n / 2) < corner - 40 && a(n / 2, 0) < corner - 40, "edges are lighter than corners");
        assert!((a(0, n / 2) - a(n / 2, 0)).abs() <= 2, "the same along both axes");
        for y in 0..n {
            for x in 0..n - 1 {
                // The steepest part of the ramp climbs 4.4 a texel, and the dither adds 1.
                assert!((a(x, y) - a(x + 1, y)).abs() <= 7, "step at {x},{y}");
                assert!((a(y, x) - a(y, x + 1)).abs() <= 7, "step at {y},{x}");
            }
        }
        let image = panel_vignette_image();
        assert!(matches!(
            &image.sampler,
            bevy::image::ImageSampler::Descriptor(d) if matches!(d.mag_filter, bevy::image::ImageFilterMode::Linear)
        ));
        let node = panel_vignette_node();
        assert_eq!(node.position_type, PositionType::Absolute);
        assert_eq!((node.width, node.height), (Val::Percent(100.0), Val::Percent(100.0)));
    }

    /// BUG-420: SELECT ARMY fits all five armies on one row at their full card width.
    #[test]
    fn bug420_army_picker_holds_five_cards_on_one_row() {
        use super::super::{FACTION_CARD_W, FACTION_PICKER_MIN_W};
        assert!(FACTION_PICKER_MIN_W >= 5.0 * FACTION_CARD_W + 4.0 * 8.0);
        assert!(FACTION_PICKER_MIN_W <= 1280.0 * 0.98, "fits a 1280 px window");
    }
}
