//! Colorblind palettes: which hues mean "you", "ally", "enemy" and the three kinds of cover.
//!
//! The player picks one in the Options window. [`ColorPalette::Default`] changes nothing: the
//! retail colours stay where they are defined, and every helper here answers `None`. The other
//! three replace red/green (or blue/yellow) pairs by hues that stay apart for that kind of
//! colour vision, and add shapes to the cover markers, so colour is never the only cue. They
//! colour by side, so they win over "Show Player Color".
//!
//! The choice is kept in `accessibility.json`, next to `options.json`.

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::gui::{CoverTier, cover_tier_from_level, squad_cover_tier};
use crate::{CaptureRingStyle, SimResource, TacticalDecal};

/// The file the choice is saved in.
const SETTINGS_FILE: &str = "accessibility.json";

/// The palettes of the Options window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorPalette {
    /// The retail colours.
    #[default]
    Default,
    /// No green cones: the most common kind.
    Deuteranopia,
    /// No red cones: reds look dark.
    Protanopia,
    /// No blue cones: blue/green and yellow/pink run together.
    Tritanopia,
}

/// The hues of one palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hues {
    you: [u8; 3],
    ally: [u8; 3],
    enemy: [u8; 3],
    heavy: [u8; 3],
    light: [u8; 3],
    negative: [u8; 3],
}

const PROTANOPIA: Hues = Hues {
    you: [0x2F, 0x86, 0xFF],
    ally: [0xD6, 0xF6, 0xFF],
    enemy: [0xE0, 0x5C, 0x00],
    heavy: [0x3D, 0x8B, 0xFF],
    light: [0xFF, 0xE4, 0x5C],
    negative: [0xD9, 0x4E, 0x00],
};
const DEUTERANOPIA: Hues = Hues {
    you: [0x2F, 0x86, 0xFF],
    ally: [0xD6, 0xF6, 0xFF],
    enemy: [0xC8, 0x50, 0x00],
    heavy: [0x3D, 0x8B, 0xFF],
    light: [0xFF, 0xE4, 0x5C],
    negative: [0xC8, 0x50, 0x0A],
};
const TRITANOPIA: Hues = Hues {
    you: [0x00, 0xA6, 0xA6],
    ally: [0xC9, 0xFF, 0xF2],
    enemy: [0xE3, 0x12, 0x3C],
    heavy: [0x00, 0xB3, 0xA4],
    light: [0xFF, 0xE9, 0xA8],
    negative: [0xE0, 0x14, 0x3C],
};

impl ColorPalette {
    pub const ALL: [Self; 4] = [Self::Default, Self::Deuteranopia, Self::Protanopia, Self::Tritanopia];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Standard",
            Self::Protanopia => "Protanopia",
            Self::Deuteranopia => "Deuteranopia",
            Self::Tritanopia => "Tritanopia",
        }
    }

    /// The palette `steps` further on, round the list.
    pub fn stepped(self, steps: i32) -> Self {
        let n = Self::ALL.len() as i32;
        Self::ALL[(self as i32 + steps).rem_euclid(n) as usize]
    }

    /// `None` for the retail colours.
    fn hues(self) -> Option<&'static Hues> {
        match self {
            Self::Default => None,
            Self::Protanopia => Some(&PROTANOPIA),
            Self::Deuteranopia => Some(&DEUTERANOPIA),
            Self::Tritanopia => Some(&TRITANOPIA),
        }
    }

    /// The colour of a cover marker. Open ground keeps its white.
    fn cover_rgb(self, tier: CoverTier) -> Option<[u8; 3]> {
        let hues = self.hues()?;
        match tier {
            CoverTier::Heavy => Some(hues.heavy),
            CoverTier::Light => Some(hues.light),
            CoverTier::Negative => Some(hues.negative),
            CoverTier::Open => None,
        }
    }
}

// ---------------------------------------------------------------------------------------
// The palette in use
// ---------------------------------------------------------------------------------------

/// The palette every colour call follows, so none of them needs it passed in. Tests run side
/// by side in one process, so there each thread has its own.
mod active {
    use super::ColorPalette;

    #[cfg(not(test))]
    static PALETTE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    #[cfg(test)]
    thread_local! {
        static PALETTE: std::cell::Cell<ColorPalette> = const { std::cell::Cell::new(ColorPalette::Default) };
    }

    #[cfg(not(test))]
    pub fn get() -> ColorPalette {
        ColorPalette::ALL[usize::from(PALETTE.load(std::sync::atomic::Ordering::Relaxed)) % ColorPalette::ALL.len()]
    }
    #[cfg(not(test))]
    pub fn set(palette: ColorPalette) {
        PALETTE.store(palette as u8, std::sync::atomic::Ordering::Relaxed);
    }
    #[cfg(test)]
    pub fn get() -> ColorPalette {
        PALETTE.get()
    }
    #[cfg(test)]
    pub fn set(palette: ColorPalette) {
        PALETTE.set(palette);
    }
}

/// The palette in use.
pub fn palette() -> ColorPalette {
    active::get()
}

/// Run `body` with `palette` in use on this thread.
#[cfg(test)]
pub(crate) fn with_palette<T>(palette: ColorPalette, body: impl FnOnce() -> T) -> T {
    let before = active::get();
    active::set(palette);
    let out = body();
    active::set(before);
    out
}

fn color([r, g, b]: [u8; 3]) -> Color {
    Color::srgb_u8(r, g, b)
}

/// A player's colour: you, a teammate or an enemy.
pub fn player_rgb(owner: u8, team: u8, local_pid: u8, local_team: u8) -> Option<[u8; 3]> {
    let hues = palette().hues()?;
    Some(if owner == local_pid {
        hues.you
    } else if team == local_team {
        hues.ally
    } else {
        hues.enemy
    })
}

/// The colour of a whole side (territory, flags, stars): yours or the enemy's.
pub fn side_rgb(friendly: bool) -> Option<[u8; 3]> {
    palette().hues().map(|hues| if friendly { hues.you } else { hues.enemy })
}

pub fn side_color(friendly: bool) -> Option<Color> {
    side_rgb(friendly).map(color)
}

/// The colour of a held victory point's star.
pub fn star_color(owner_team: Option<u8>, local_team: usize) -> Option<Color> {
    side_color(usize::from(owner_team?) == local_team)
}

/// The ring of a capture point that `owner` holds and whose meter shows `meter_team`.
pub(crate) fn capture_ring(owner: Option<u8>, meter_team: Option<u8>, local_team: u8) -> Option<CaptureRingStyle> {
    palette().hues()?;
    let side = |team: Option<u8>| team.and_then(|t| side_color(t == local_team));
    Some(CaptureRingStyle {
        dash: side(owner).map_or(crate::CAPTURE_DASH_NEUTRAL, |c| c.with_alpha(0.88)),
        sweep: side(meter_team).unwrap_or(Color::WHITE),
    })
}

/// The colour of a cover marker; `None` keeps the retail one, as on open ground.
pub(crate) fn cover_rgb(tier: CoverTier) -> Option<[u8; 3]> {
    palette().cover_rgb(tier)
}

pub(crate) fn cover_color(tier: CoverTier) -> Option<Color> {
    cover_rgb(tier).map(color)
}

/// How a health bar reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Good,
    Hurt,
    Critical,
}

impl Health {
    /// `good` and `hurt` are the shares of health above which a bar shows that colour.
    pub fn of(share: f32, good: f32, hurt: f32) -> Self {
        if share > good {
            Self::Good
        } else if share > hurt {
            Self::Hurt
        } else {
            Self::Critical
        }
    }

    /// This state's colour, or `retail` without a colorblind palette. The three steps are
    /// those of the cover markers.
    pub fn color(self, retail: Color) -> Color {
        cover_color(match self {
            Self::Good => CoverTier::Heavy,
            Self::Hurt => CoverTier::Light,
            Self::Critical => CoverTier::Negative,
        })
        .unwrap_or(retail)
    }
}

/// The colour of a health bar over the battlefield: a healthy enemy's is the enemy's colour,
/// and stays it when hurt, so that a wounded friend and a healthy enemy never look alike.
pub fn overhead_health(share: f32, friendly: bool) -> Option<Color> {
    let hues = palette().hues()?;
    Some(match Health::of(share, 0.55, 0.25) {
        Health::Hurt => color(hues.light),
        _ if !friendly => color(hues.enemy),
        Health::Good => color(hues.heavy),
        Health::Critical => color(hues.negative),
    })
}

// ---------------------------------------------------------------------------------------
// Letters in a player's colour
// ---------------------------------------------------------------------------------------

/// The lightest thing the HUD writes a player's name on: its dark glass with snow behind it.
pub(crate) const NAME_GROUND: Color = Color::srgb(0.17, 0.18, 0.20);
/// The least contrast of a text with its ground (WCAG AA).
const READABLE: f32 = 4.5;

fn luminance(color: Color) -> f32 {
    let c = color.to_linear();
    0.2126 * c.red + 0.7152 * c.green + 0.0722 * c.blue
}

/// How far two colours stand apart, from 1 to 21.
pub(crate) fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `color` for letters on `ground`: lighter on a dark one and darker on paper, only as far as it
/// takes to read them, and still the same hue. The army colours are made for uniforms, and a dark
/// blue name on black cannot be read.
pub(crate) fn legible(color: Color, ground: Color) -> Color {
    let c = color.to_srgba();
    let scaled = |k: f32| Color::srgb(c.red * k, c.green * k, c.blue * k);
    let shade = |by: f32| {
        if luminance(ground) >= 0.18 {
            return scaled(1.0 - by);
        }
        // First as bright as the hue goes, and only then paler.
        let bright = scaled(1.0 + (1.0 / c.red.max(c.green).max(c.blue).max(0.05) - 1.0) * (by * 2.0).min(1.0));
        bright.mix(&Color::WHITE, (by * 2.0 - 1.0).max(0.0))
    };
    if contrast(color, ground) >= READABLE {
        return color;
    }
    let read = (1..=40).map(|step| shade(step as f32 / 40.0)).find(|c| contrast(*c, ground) >= READABLE);
    read.unwrap_or_else(|| shade(1.0)).with_alpha(c.alpha)
}

// ---------------------------------------------------------------------------------------
// Cover shapes
// ---------------------------------------------------------------------------------------

/// The outline a cover marker has on the ground with a colorblind palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CueShape {
    DoubleDiamond,
    Triangle,
    Cross,
    Circle,
}

fn cue_shape(tier: CoverTier) -> CueShape {
    match tier {
        CoverTier::Heavy => CueShape::DoubleDiamond,
        CoverTier::Light => CueShape::Triangle,
        CoverTier::Negative => CueShape::Cross,
        CoverTier::Open => CueShape::Circle,
    }
}

/// Outline one soldier's slot of the cover preview, whose cover is `level`: the retail circle,
/// or the tier's shape. Returns the colour, for whatever else marks the slot.
pub(crate) fn draw_cover_cue(gizmos: &mut Gizmos, ground: &dyn Fn(f32, f32) -> f32, (x, z): (f32, f32), level: u8) -> Color {
    let tier = cover_tier_from_level(level);
    let color = cover_color(tier).unwrap_or_else(|| crate::cover_dot_color(level));
    let mut ring = |radius: f32, corners: usize| {
        let corner = |k: usize| {
            let (sin, cos) = (k as f32 / corners as f32 * std::f32::consts::TAU).sin_cos();
            let (x, z) = (x + sin * radius, z + cos * radius);
            Vec3::new(x, ground(x, z) + 0.13, z)
        };
        gizmos.linestrip((0..=corners).map(corner), color);
    };
    let shape = if palette() == ColorPalette::Default { CueShape::Circle } else { cue_shape(tier) };
    // The shapes stand round the dot, a little larger than the plain ring so they read as shapes.
    let r = crate::COVER_DOT_RADIUS_M;
    match shape {
        CueShape::Circle => ring(r, 16),
        CueShape::Triangle => ring(1.5 * r, 3),
        CueShape::DoubleDiamond => {
            ring(1.5 * r, 4);
            ring(r, 4);
        }
        CueShape::Cross => {
            let at = |dx: f32, dz: f32| Vec3::new(x + dx, ground(x + dx, z + dz) + 0.13, z + dz);
            let r = 1.2 * r;
            gizmos.line(at(-r, -r), at(r, r), color);
            gizmos.line(at(-r, r), at(r, -r), color);
        }
    }
    color
}

/// Which of the six pieces of a squad's cover arc are drawn: all of them, but a dashed line
/// for light cover with a colorblind palette.
pub(crate) fn cover_arc_pieces(tier: CoverTier) -> impl Iterator<Item = i32> {
    let dashed = tier == CoverTier::Light && palette() != ColorPalette::Default;
    (0..6).step_by(if dashed { 2 } else { 1 })
}

/// The mark on a squad card's cover shield with a colorblind palette.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct CoverMark {
    squad_id: poz2_sim::SquadId,
}

/// The letters and corner radius (px) of a tier's mark: a square, a round and a cut one.
fn cover_mark(tier: CoverTier) -> Option<(&'static str, f32)> {
    match tier {
        CoverTier::Heavy => Some(("H", 0.0)),
        CoverTier::Light => Some(("L", 9.0)),
        CoverTier::Negative => Some(("X", 3.0)),
        CoverTier::Open => None,
    }
}

/// Lay the (hidden) mark over the cover shield `parent`.
pub(crate) fn spawn_cover_mark(parent: &mut ChildSpawnerCommands, squad_id: poz2_sim::SquadId) {
    parent
        .spawn((
            CoverMark { squad_id },
            crate::ui_chrome::NoChrome,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(-1.0),
                top: Val::Px(-1.0),
                width: Val::Px(17.0),
                height: Val::Px(17.0),
                border: UiRect::all(Val::Px(1.5)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                display: Display::None,
                border_radius: BorderRadius::ZERO,
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.04, 0.05, 0.92)),
            BorderColor::all(Color::WHITE),
            Pickable::IGNORE,
        ))
        .with_child((
            Text::new(""),
            TextFont { font_size: FontSize::Px(10.0), ..default() },
            TextColor(Color::WHITE),
            Pickable::IGNORE,
        ));
}

#[allow(clippy::type_complexity)]
fn sync_cover_marks(
    settings: Res<AccessibilitySettings>,
    sim: Res<SimResource>,
    mut marks: Query<(&CoverMark, &mut Node, &mut BorderColor, &Children)>,
    mut letters: Query<(&mut Text, &mut TextColor)>,
) {
    for (mark, mut node, mut edge, children) in &mut marks {
        let shown = sim
            .world
            .squads
            .get(&mark.squad_id)
            .filter(|sq| !sq.role.is_vehicle())
            .map(squad_cover_tier)
            .and_then(|tier| Some((cover_mark(tier)?, color(settings.palette.cover_rgb(tier)?))));
        let display = if shown.is_some() { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
        let Some(((letter, corner), tint)) = shown else { continue };
        edge.set_if_neq(BorderColor::all(tint));
        let radius = BorderRadius::all(Val::Px(corner));
        if node.border_radius != radius {
            node.border_radius = radius;
        }
        for &child in children {
            let Ok((mut text, mut text_color)) = letters.get_mut(child) else { continue };
            if text.0 != letter {
                text.0 = letter.to_string();
            }
            if text_color.0 != tint {
                text_color.0 = tint;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// The setting
// ---------------------------------------------------------------------------------------

/// The player's choice, and where it is saved.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct AccessibilitySettings {
    palette: ColorPalette,
    path: Option<PathBuf>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    palette: ColorPalette,
}

impl AccessibilitySettings {
    /// The saved choice. A missing or damaged file is the default palette, and is only
    /// written over once the player picks one.
    pub(crate) fn load(path: Option<PathBuf>) -> Self {
        let read = |p: &Path| serde_json::from_slice::<Saved>(&std::fs::read(p).ok()?).ok();
        let palette = path.as_deref().and_then(read).map_or(ColorPalette::Default, |saved| saved.palette);
        Self { palette, path }
    }

    pub fn palette(&self) -> ColorPalette {
        self.palette
    }

    /// Use `palette` from now on. Only [`Self::save`] writes it down.
    pub fn choose(&mut self, palette: ColorPalette) {
        self.palette = palette;
    }

    pub(crate) fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Renamed into place, so a crash mid-write leaves the old choice.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&Saved { version: 1, palette: self.palette })?)?;
        std::fs::rename(&tmp, path)
    }
}

/// The name of the chosen palette in the Options window.
#[derive(Component)]
pub struct PaletteValueText;

fn publish_palette(settings: Res<AccessibilitySettings>) {
    if settings.is_changed() {
        active::set(settings.palette);
    }
}

/// `color` as the cover disc of some palette, in the palette `to`.
fn recolored_disc(color: Color, to: ColorPalette) -> Option<Color> {
    let was = color.to_srgba();
    let same = |rgb: [u8; 3]| {
        let c = Color::srgb_u8(rgb[0], rgb[1], rgb[2]).to_srgba();
        (c.red - was.red).abs() + (c.green - was.green).abs() + (c.blue - was.blue).abs() < 1e-3
    };
    let retail = [
        (CoverTier::Heavy, crate::COVER_DOT_HEAVY),
        (CoverTier::Light, crate::COVER_DOT_LIGHT),
        (CoverTier::Negative, crate::COVER_DOT_NEGATIVE),
    ];
    let (tier, plain) = retail.into_iter().find(|&(tier, plain)| {
        same(plain) || ColorPalette::ALL.iter().filter_map(|p| p.cover_rgb(tier)).any(same)
    })?;
    let [r, g, b] = to.cover_rgb(tier).unwrap_or(plain);
    Some(Color::srgb_u8(r, g, b).with_alpha(was.alpha))
}

/// The cover discs on the ground are spawned in the retail colours and keep their materials
/// for the whole match: paint them when they appear and when the palette changes.
fn repaint_cover_discs(
    settings: Res<AccessibilitySettings>,
    added: Query<(), Added<TacticalDecal>>,
    discs: Query<&MeshMaterial3d<StandardMaterial>, With<TacticalDecal>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(mut materials) = materials.filter(|_| settings.is_changed() || !added.is_empty()) else { return };
    for disc in &discs {
        let Some(want) = materials.get(&disc.0).and_then(|m| recolored_disc(m.base_color, settings.palette)) else {
            continue;
        };
        if let Some(mut material) = materials.get_mut(&disc.0) {
            material.base_color = want;
        }
    }
}

pub struct AccessibilityPlugin;

impl Plugin for AccessibilityPlugin {
    fn build(&self, app: &mut App) {
        let path = crate::lobby::default_options_path().map(|options| options.with_file_name(SETTINGS_FILE));
        let settings = AccessibilitySettings::load(path);
        active::set(settings.palette);
        app.insert_resource(settings).add_systems(
            Update,
            (publish_palette, repaint_cover_discs, sync_cover_marks.run_if(resource_exists::<SimResource>)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_color_rgb8;
    use bevy::color::Laba;

    type Rgb = [f32; 3];

    fn linear(rgb: [u8; 3]) -> Rgb {
        let c = Color::srgb_u8(rgb[0], rgb[1], rgb[2]).to_linear();
        [c.red, c.green, c.blue]
    }

    /// How `rgb` looks to the eyes `palette` is for (Machado et al. 2009, full severity).
    fn seen(palette: ColorPalette, rgb: [u8; 3]) -> Rgb {
        let m: [Rgb; 3] = match palette {
            ColorPalette::Default => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            ColorPalette::Protanopia => {
                [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]]
            }
            ColorPalette::Deuteranopia => {
                [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]]
            }
            ColorPalette::Tritanopia => {
                [[1.255528, -0.076749, -0.178779], [-0.078411, 0.930809, 0.147602], [0.004733, 0.691367, 0.303900]]
            }
        };
        let l = linear(rgb);
        m.map(|row| (row[0] * l[0] + row[1] * l[1] + row[2] * l[2]).clamp(0.0, 1.0))
    }

    /// WCAG 2 contrast ratio.
    fn contrast(a: Rgb, b: Rgb) -> f32 {
        let y = |c: Rgb| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2] + 0.05;
        y(a).max(y(b)) / y(a).min(y(b))
    }

    /// CIELAB distance; about 2 is just noticeable.
    fn distance(a: Rgb, b: Rgb) -> f32 {
        let lab = |c: Rgb| {
            let c = Laba::from(Color::linear_rgb(c[0], c[1], c[2]));
            [c.lightness * 100.0, c.a * 100.0, c.b * 100.0]
        };
        let (a, b) = (lab(a), lab(b));
        a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum::<f32>().sqrt()
    }

    const TIERS: [CoverTier; 3] = [CoverTier::Heavy, CoverTier::Light, CoverTier::Negative];
    /// The dark steel behind the HUD's markers.
    const PANEL: [u8; 3] = [0x0E, 0x11, 0x15];

    #[test]
    fn enemies_and_allies_are_apart_in_every_palette() {
        for p in ColorPalette::ALL {
            with_palette(p, || {
                let (you, ally, enemy) =
                    (player_color_rgb8(0, 0, 0, 0), player_color_rgb8(2, 0, 0, 0), player_color_rgb8(1, 1, 0, 0));
                let [you, ally, enemy] = [you, ally, enemy].map(|c| seen(p, c));
                assert!(contrast(ally, enemy) >= 3.0, "{p:?}: {}", contrast(ally, enemy));
                for (a, b, what) in [(ally, enemy, "ally/enemy"), (you, enemy, "you/enemy"), (you, ally, "you/ally")] {
                    assert!(distance(a, b) >= 30.0, "{p:?} {what}: {}", distance(a, b));
                }
                for c in [you, ally, enemy] {
                    assert!(contrast(c, seen(p, PANEL)) >= 3.0, "{p:?}");
                }
            });
        }
    }

    #[test]
    fn the_three_covers_are_apart_in_every_palette() {
        for p in ColorPalette::ALL {
            with_palette(p, || {
                let [heavy, light, negative] = TIERS.map(|t| seen(p, cover_rgb(t).unwrap_or(crate::cover_dot_rgb(t))));
                for (a, b) in [(heavy, light), (light, negative), (heavy, negative)] {
                    assert!(distance(a, b) >= 35.0, "{p:?}: {}", distance(a, b));
                }
                for c in [heavy, light, negative] {
                    assert!(contrast(c, seen(p, PANEL)) >= 3.0, "{p:?}");
                }
                if p != ColorPalette::Default {
                    assert!(contrast(light, negative) >= 3.0, "{p:?}: {}", contrast(light, negative));
                    assert!(contrast(light, heavy) >= 1.9, "{p:?}: {}", contrast(light, heavy));
                }
            });
        }
    }

    /// The retail pairs the palettes exist for do run together for those eyes; otherwise the
    /// two tests above would prove nothing.
    #[test]
    fn the_simulated_eyes_do_confuse_retail_red_and_green() {
        let (green, red) = (crate::COVER_DOT_HEAVY, crate::COVER_DOT_NEGATIVE);
        let plain = distance(linear(green), linear(red));
        for p in [ColorPalette::Protanopia, ColorPalette::Deuteranopia] {
            assert!(distance(seen(p, green), seen(p, red)) < plain * 0.5, "{p:?}");
        }
    }

    #[test]
    fn covers_also_differ_in_shape() {
        let shapes: std::collections::HashSet<_> =
            [TIERS[0], TIERS[1], TIERS[2], CoverTier::Open].map(|t| format!("{:?}", cue_shape(t))).into();
        assert_eq!(shapes.len(), 4);
        let marks: Vec<_> = TIERS.iter().filter_map(|t| cover_mark(*t)).collect();
        assert_eq!(marks.len(), 3);
        for (i, a) in marks.iter().enumerate() {
            assert!(marks[..i].iter().all(|b| a.0 != b.0 && a.1 != b.1), "{a:?}");
        }
        assert_eq!(cover_arc_pieces(CoverTier::Light).count(), 6, "the retail arc is whole");
        with_palette(ColorPalette::Tritanopia, || {
            assert_eq!(cover_arc_pieces(CoverTier::Light).count(), 3);
            assert_eq!(cover_arc_pieces(CoverTier::Heavy).count(), 6);
        });
    }

    #[test]
    fn the_default_palette_leaves_every_retail_colour_alone() {
        assert_eq!(palette(), ColorPalette::Default);
        assert_eq!(player_rgb(0, 0, 0, 0), None);
        assert_eq!(side_rgb(false), None);
        assert_eq!(star_color(Some(1), 0), None);
        assert!(capture_ring(Some(0), Some(0), 0).is_none());
        assert_eq!(overhead_health(1.0, false), None);
        assert_eq!(Health::Good.color(Color::BLACK), Color::BLACK);
        assert!(TIERS.iter().all(|t| cover_rgb(*t).is_none()));
    }

    #[test]
    fn stars_rings_flags_and_bars_follow_the_palette() {
        with_palette(ColorPalette::Deuteranopia, || {
            let (mine, theirs) = (side_color(true).unwrap(), side_color(false).unwrap());
            assert_eq!(crate::vp_star_color(Some(1), 1), mine);
            assert_eq!(crate::vp_star_color(Some(0), 1), theirs);
            assert_ne!(crate::vp_star_color(None, 1), mine);
            let ring = crate::capture_ring_style(Some(0), Some(1), 1);
            assert_eq!((ring.dash, ring.sweep), (theirs.with_alpha(0.88), theirs));
            assert_eq!(crate::structure_bar_fill(1.0, 1.0, false).1, theirs);
            assert_ne!(crate::structure_bar_fill(1.0, 1.0, true).1, theirs);
            assert_eq!(crate::structure_bar_fill(0.4, 1.0, true).1, Color::srgb(0.95, 0.82, 0.22), "building");
            // Colours are by side, whichever player it is.
            assert_eq!(player_color_rgb8(1, 1, 0, 0), player_color_rgb8(3, 1, 0, 0));
        });
    }

    #[test]
    fn cover_discs_are_repainted_both_ways() {
        let retail = Color::srgb_u8(0x38, 0xd8, 0x58).with_alpha(0.62);
        let blue = recolored_disc(retail, ColorPalette::Protanopia).unwrap();
        assert_eq!(blue, color(PROTANOPIA.heavy).with_alpha(0.62));
        let teal = recolored_disc(blue, ColorPalette::Tritanopia).unwrap();
        assert_eq!(teal, color(TRITANOPIA.heavy).with_alpha(0.62));
        assert_eq!(recolored_disc(teal, ColorPalette::Default), Some(retail));
        assert_eq!(recolored_disc(Color::srgb(0.1, 0.2, 0.9), ColorPalette::Protanopia), None, "not a cover disc");
    }

    #[test]
    fn the_choice_is_saved_and_a_damaged_file_is_the_default() {
        let dir = std::env::temp_dir().join(format!("poz2-palette-{}", std::process::id()));
        let path = dir.join("deeper").join(SETTINGS_FILE);
        let mut settings = AccessibilitySettings::load(Some(path.clone()));
        assert_eq!(settings.palette(), ColorPalette::Default);
        assert!(!path.exists(), "looking does not write");
        settings.choose(ColorPalette::Tritanopia);
        assert!(!path.exists(), "trying one does not write");
        settings.save().unwrap();
        assert_eq!(AccessibilitySettings::load(Some(path.clone())).palette(), ColorPalette::Tritanopia);
        assert!(!path.with_extension("json.tmp").exists());
        std::fs::write(&path, b"{\"version\":1,\"palette\":\"plaid\"}").unwrap();
        assert_eq!(AccessibilitySettings::load(Some(path)).palette(), ColorPalette::Default);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stepping_goes_round_all_four() {
        let mut p = ColorPalette::Default;
        for want in [ColorPalette::Deuteranopia, ColorPalette::Protanopia, ColorPalette::Tritanopia, ColorPalette::Default] {
            p = p.stepped(1);
            assert_eq!(p, want);
        }
        assert_eq!(p.stepped(-1), ColorPalette::Tritanopia);
    }
}
