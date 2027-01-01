use std::collections::{HashMap, HashSet};

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::ui::{FocusPolicy, RelativeCursorPosition};
use bevy::window::PrimaryWindow;
use poz2_map::{RgbaImage, ScenarioMap, TerritoryGrid};
use poz2_sim::{BuildingKind, PlacedBuilding, PointId, PointKind, SimCommand, SimWorld, Squad, SquadId, SquadRole};

use crate::accessibility;
use crate::air_aim::{Border, CalledAim, called_aim, dashes};
use crate::audio::GameSfx;
use crate::camera::RtsCamera;
use crate::fog::CAPTURE_RADIUS_M;
use crate::hud_layout::SolidPanel;
use crate::gui::UiIconBank;
use crate::hud_scale::FollowsMinimap;
use crate::recon_planes::{ReconKind, ReconWatch};
use crate::input::PlayerControlState;
use crate::map_glyphs::{CLEAR, DARK, Glyph, GlyphSheet, UnitMark, point_reach};
use crate::second_monitor_window::SecondMap;
use crate::tactical_map_orders::{
    BadgeState, MapPointer, SquadBadge, begin_map_frame, drive_map_pointer, order_legs, squad_badge,
};
use crate::ui_button::{Button, Interaction};
use crate::{FogPov, SimResource, set_neq};

/// The bezel minimap is laid out in these units, whatever the size of its texture
/// ([`GraphicsProfile::minimap_px`](crate::graphics_presets::GraphicsProfile)): 256, 512 or 1024
/// texels. It is shown at 184 pixels on a small monitor and at over 700 on a 4K one.
const MINIMAP_UNITS: usize = 256;
/// `[TAB]` and second-monitor tactical map texture. Shown at 564 px in the overlay and
/// up to ~800 px on a second monitor, so borders, hatching and icons are drawn at 1024.
const TACTICAL_TEX_SIZE: usize = 1024;
/// Inscribed bezel circle, in units. Corners of the steel minimap are punched out; the TAB map keeps the full square.
const MINIMAP_CIRCLE_R: f32 = 123.0;
const MINIMAP_CIRCLE_FEATHER: f32 = 2.0;
/// Room kept between a start / flag position and the bezel circle so its whole icon shows.
/// City 17's south-west base sat 123.1 texels from the centre, just outside the 123 circle.
const MINIMAP_ICON_MARGIN: f32 = 11.0;
/// Combat pings linger 16 sim ticks (~2s at 8 Hz), matching CoH2's minimap contact flash.
const COMBAT_FLASH_TICKS: u64 = 16;
/// ~7 Hz redraw: smooth capture blinking and cutoff pulsing without costing frame rate.
const REDRAW_SECS: f32 = 0.14;

/// While a selection box is dragged over the tactical map it redraws at this pace.
const DRAG_REDRAW_SECS: f32 = 0.033;
/// How far from its middle a click on the tactical map still finds a squad, in texels: about
/// half its plate, 12 screen pixels.
const TACTICAL_PICK_TEXELS: f32 = 22.0;
/// The same on the bezel, in the units its icons are drawn in.
const MINIMAP_PICK_UNITS: f32 = 9.0;

/// Outside the playable rect (letterbox of a non-square map).
const LETTERBOX_RGB: [u8; 3] = [16, 19, 24];
/// Friendly, supply-connected territory (M31): the retail `#508CC8` steel blue as a
/// translucent wash with a solid border of the same colour. The 3D battlefield draws
/// only the borders (`fog.rs`); the shaded sectors live here and on the tactical map.
const FRIENDLY_TINT: [u8; 3] = [0x50, 0x8C, 0xC8];
const FRIENDLY_TINT_ALPHA: f32 = 0.30;
#[cfg(test)]
const FRIENDLY_BORDER: [u8; 3] = FRIENDLY_TINT;
/// Enemy territory: the retail `#FF0000` red wash with a solid red border.
const ENEMY_TINT: [u8; 3] = [0xFF, 0x00, 0x00];
const ENEMY_TINT_ALPHA: f32 = 0.26;
#[cfg(test)]
const ENEMY_BORDER: [u8; 3] = ENEMY_TINT;

/// The wash and border of friendly and enemy ground in the player's palette.
fn friendly_rgb() -> [u8; 3] {
    accessibility::side_rgb(true).unwrap_or(FRIENDLY_TINT)
}

fn enemy_rgb() -> [u8; 3] {
    accessibility::side_rgb(false).unwrap_or(ENEMY_TINT)
}

/// Unowned sectors: a barely-there light lift so they read as territory, and crisp
/// light boundary lines.
const NEUTRAL_TINT: [u8; 3] = [208, 212, 218];
const NEUTRAL_TINT_ALPHA: f32 = 0.06;
const NEUTRAL_BORDER: [u8; 3] = [222, 226, 232];
/// Owned but cut off from the HQ: a faint owner wash under faint amber stripes, and a
/// dashed border that pulses amber to red.
const CUTOFF_TINT_ALPHA: f32 = 0.14;
const CUTOFF_HATCH: [u8; 3] = [255, 168, 28];
/// A hint, not a pattern: units and icons are read on top of it.
const CUTOFF_HATCH_ALPHA: f32 = 0.24;
const CUTOFF_DASH_AMBER: [u8; 3] = [255, 190, 40];
const CUTOFF_DASH_RED: [u8; 3] = [255, 52, 36];
/// Dark halo either side of a sector line so borders read on light and dark terrain.
const BORDER_HALO_RGB: [u8; 3] = [12, 14, 18];
const BORDER_HALO_ALPHA: f32 = 0.50;

/// "Squad under attack!" minimap ping (M31): how long a ping stays after the last hit
/// that fed it, the radius inside which hits on nearby squads merge into one ping, how
/// recent the squad's `last_combat_tick` must be, and the pulse period of its rings.
const SQUAD_ALERT_SECS: f32 = 3.0;
const SQUAD_ALERT_MERGE_M: f32 = 15.0;
const SQUAD_ALERT_COMBAT_TICKS: u64 = 3 * poz2_sim::SIM_TICK_HZ as u64;
const SQUAD_ALERT_PULSE_SECS: f32 = 0.8;
const SQUAD_ALERT_MAX: usize = 16;
const SQUAD_ALERT_RGB: [u8; 3] = [255, 36, 24];
#[derive(Resource)]
pub struct MinimapState {
    pub image_handle: Handle<Image>,
    /// 1024² tactical map texture, shared by the `[TAB]` overlay and the second-monitor window.
    tactical_handle: Handle<Image>,
    minimap: MapCanvas,
    tactical: MapCanvas,
    /// Retail minimap TGA (or a heightfield plate), kept to rebuild the canvases when the
    /// sim's playable size differs from the map the state was built for.
    source: PlateSource,
    /// `source` is drawn from the heightfield, as finely as the bezel shows it.
    from_heights: bool,
    redraw_timer: f32,
    combat_flashes: Vec<CombatFlash>,
    /// Pulsing red "squad under attack" pings over friendly squads taking fire.
    squad_alerts: Vec<SquadAlert>,
    /// Each friendly squad's health, models and suppression at the last look.
    squad_vitals: HashMap<SquadId, SquadVitals>,
    /// Whether the tactical map was on screen at the last redraw. Hidden, it is not drawn.
    tactical_live: bool,
    /// M86: the sim tick whose shots and hits are in the lists above.
    recorded_tick: Option<u64>,
    /// How far (rad, clockwise) the pictures of both maps are turned ([`turn_minimap`]).
    turn: f32,
    /// The squads the last redraw showed: all that a click on the map may aim at.
    shown_squads: HashSet<SquadId>,
    /// A plane from above, white, for [`fly_map_planes`] to colour.
    plane_icon: Handle<Image>,
    /// The symbols of squads, points and buildings on both maps.
    glyphs: GlyphSheet,
    /// [`crate::lobby::GameOptions::minimap_icon_size`] as the maps show it.
    icon_size: f32,
}

impl MinimapState {
    /// The spot of the tactical texture under `(u, v)` of the square it is shown in, outside of
    /// `0..=1` where a turned map leaves a corner of that square open.
    fn tactical_uv(&self, (u, v): (f32, f32)) -> (f32, f32) {
        let fit = turned_fit(self.turn);
        unturned_uv((0.5 + (u - 0.5) / fit, 0.5 + (v - 0.5) / fit), self.turn)
    }

    /// The tactical map under the pointer at texture `(u, v)`.
    fn tactical_pointer(&self, u: f32, v: f32) -> MapPointer<'_> {
        MapPointer {
            // Not pulled in from beside the picture: nothing is ordered off the map (#33).
            at: self.tactical.layout.uv_to_ground(u, v),
            reach: TACTICAL_PICK_TEXELS / self.tactical.layout.scale.max(1e-3),
            squad_reach: TACTICAL_PICK_TEXELS * self.icon_size / self.tactical.layout.scale.max(1e-3),
            snap: PointSnap::on_icons(&self.tactical.layout),
            shown: &self.shown_squads,
            left_looks: false,
            turn: self.turn,
        }
    }

    /// The bezel minimap at `at`, for an armed ability: every other click there moves the camera
    /// or gives a plain order.
    fn minimap_pointer(&self, at: (f32, f32)) -> MapPointer<'_> {
        let reach = MINIMAP_PICK_UNITS * self.minimap.layout.icon_scale() / self.minimap.layout.scale.max(1e-3);
        let squad_reach = reach * self.icon_size;
        let (snap, shown) = (PointSnap::CORNER, &self.shown_squads);
        MapPointer { at, reach, squad_reach, snap, shown, left_looks: true, turn: self.turn }
    }

    /// Where `(x, z)` is seen on the bezel minimap or on the tactical map, from the corner of
    /// the square the map is shown in, in that square's sides.
    #[cfg(test)]
    pub(crate) fn map_uv(&self, tactical: bool, x: f32, z: f32) -> Vec2 {
        let layout = if tactical { &self.tactical.layout } else { &self.minimap.layout };
        let from_middle = Vec2::from(layout.world_to_px(x, z)) / layout.size as f32 - 0.5;
        let fit = if tactical { turned_fit(self.turn) } else { 1.0 };
        Vec2::from(turned(from_middle.into(), self.turn)) * fit + 0.5
    }

    /// The texture of the tactical map.
    pub(crate) fn tactical_image(&self) -> Handle<Image> {
        self.tactical_handle.clone()
    }
}

/// One drawable map texture: its world-to-pixel layout, terrain plate, territory
/// lookup and the last uploaded frame (identical redraws skip the upload).
struct MapCanvas {
    handle: Handle<Image>,
    layout: MapLayout,
    base: Vec<u8>,
    territory: TerritoryLayer,
    /// Terrain plate with the territory wash, halos and solid borders, for the dark and the
    /// bright half of the capture blink. Painted anew only when ownership or supply changes:
    /// somebody captures something most of a match, and a big plate takes longer to paint
    /// than all the rest of a frame.
    plates: [Plate; 2],
    last_frame: Vec<u8>,
    circular: bool,
    /// How far the picture is turned on screen: its icons are drawn upright against it.
    turn: f32,
}

/// A painted plate and the sector styles it was painted for.
#[derive(Default)]
struct Plate {
    key: Vec<u8>,
    rgba: Vec<u8>,
}

/// Where the playable rect of `rect` metres lies on a retail picture of `size` texels, as parts
/// of the picture: `[u, v, width, height]`.
pub(crate) fn playable_on_picture(vfs_base: &str, size: (usize, usize), rect: (f32, f32)) -> Option<[f32; 4]> {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let on = PlateRect::of(vfs_base, size.0, size.1, rect.0, rect.1);
    (w > 0.0 && h > 0.0).then_some([on.x0 / w, on.y0 / h, on.w / w, on.h / h])
}

/// Pixels of the plate source, and where in them the playable rect lies.
#[derive(Clone)]
struct PlateSource {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
    playable: PlateRect,
}

/// The playable rect inside a retail map picture, in source texels.
///
/// `_mm.tga` is a render of exactly the playable rect. The painted `_mm_high.tga` the game
/// shows first is drawn to one scale both ways on a square sheet, so on a map that is not
/// square the rect fills only the middle of it, and Relic's 1024-texel sheets keep a margin of
/// 128 texels all round as well. Stretching the whole sheet over the rect put the painted map
/// frame, the roads and the river up to a third of the map away from the units.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlateRect {
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
}

/// Side of the sheets with a margin, and the part of them the longer playable side fills.
const FRAMED_SHEET: usize = 1024;
const FRAMED_SHEET_FILL: f32 = 0.75;

/// Square painted sheets not drawn to the rule of [`PlateRect::of`], with the metres they span
/// east to west and north to south. Measured by laying every official sheet on its map's
/// `_mm.tga` and on the roads and houses of the map itself; all the others keep the rule to
/// about two metres. Lienne Forest's shows more ground than the playable rect, Road to
/// Ligneuville's less: the shorter side fills it, and 32 m are cut off in the west and east.
const SHEET_SPANS: &[(&str, (f32, f32))] =
    &[("8p_lienne_forest", (512.0, 512.0)), ("2p_road_to_ligneuville", (384.0, 384.0))];

/// Maps whose painted `_mm_high.tga` was exported upside down: south is at its top. Their
/// `_mm.tga`, and the same picture under any other name, are the right way up.
const UPSIDE_DOWN_SHEETS: &[&str] =
    &["2_4_tereklines", "2p_crossing_in_the_woods", "4p_semois_attrition", "6_8_brody", "volga_timber_yard"];

/// The scenario's own name, if it is one of the game's: a mod's map of the same name has a
/// picture of its own.
fn official_stem(vfs_base: &str) -> Option<&str> {
    poz2_map::catalog::is_official_scenario_path(vfs_base).then(|| vfs_base.rsplit('/').next().unwrap_or(vfs_base))
}

impl PlateRect {
    /// All of a picture.
    fn whole(width: usize, height: usize) -> Self {
        Self { x0: 0.0, y0: 0.0, w: width as f32, h: height as f32 }
    }

    /// The playable rect of `pw` × `ph` metres on the `width` × `height` picture of the map at
    /// `vfs_base`.
    fn of(vfs_base: &str, width: usize, height: usize, pw: f32, ph: f32) -> Self {
        let whole = Self::whole(width, height);
        let centred = |w: f32, h: f32| Self { x0: (whole.w - w) * 0.5, y0: (whole.h - h) * 0.5, w, h };
        let official = official_stem(vfs_base);
        if width == height
            && let Some(&(_, (across, down))) = SHEET_SPANS.iter().find(|(name, _)| Some(*name) == official)
        {
            return centred(whole.w * pw / across, whole.h * ph / down);
        }
        let framed = width == FRAMED_SHEET && height == FRAMED_SHEET && official.is_some();
        let (across, down) = (whole.w / pw, whole.h / ph);
        // A picture of the rect's own shape, give or take the rounding of its size to texels.
        if !framed && (across / down - 1.0).abs() < 0.02 {
            return whole;
        }
        let scale = across.min(down) * if framed { FRAMED_SHEET_FILL } else { 1.0 };
        centred(pw * scale, ph * scale)
    }
}

/// World-to-texture mapping. The playable rect keeps its aspect ratio and is centred;
/// world `(0, 0)` is the texture centre and `+z` runs down the texture (screen-up is `-z`).
///
/// The map loads as `z_engine = -z_relic` (`poz2_map::relic_rows_to_engine`), so engine
/// `-Z` is relic `+Z`, retail's "up": the retail `_mm.tga` top row (`v = 0`) is the top
/// of this plate 1:1, and the plate reads like retail's minimap, not its mirror image.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MapLayout {
    size: usize,
    /// The tactical map rather than the bezel's.
    tactical: bool,
    x0: f32,
    y0: f32,
    /// Texels per metre.
    scale: f32,
    pw: f32,
    ph: f32,
}

impl MapLayout {
    fn fit(size: usize, pw: f32, ph: f32) -> Self {
        let pw = pw.max(1.0);
        let ph = ph.max(1.0);
        Self::centered(size, pw, ph, size as f32 / pw.max(ph))
    }

    fn centered(size: usize, pw: f32, ph: f32, scale: f32) -> Self {
        let c = size as f32 * 0.5;
        Self {
            size,
            tactical: false,
            x0: c - pw * scale * 0.5,
            y0: c - ph * scale * 0.5,
            scale,
            pw,
            ph,
        }
    }

    /// Full rect, aspect-correct, letterboxed into the 1024² tactical texture.
    fn tactical(pw: f32, ph: f32) -> Self {
        Self { tactical: true, ..Self::fit(TACTICAL_TEX_SIZE, pw, ph) }
    }

    /// Aspect-correct fit into the bezel texture of `size` texels, shrunk just enough that every start
    /// position and capture point (`markers`, world x/z) sits inside the bezel circle
    /// with room for its icon. Terrain in the far corners may fall under the steel ring;
    /// bases and flags never do.
    fn minimap(size: usize, pw: f32, ph: f32, markers: &[(f32, f32)]) -> Self {
        let fit = Self::fit(size, pw, ph);
        let safe = (MINIMAP_CIRCLE_R - MINIMAP_ICON_MARGIN) * size as f32 / MINIMAP_UNITS as f32;
        let reach = markers
            .iter()
            .filter(|(x, z)| x.abs() <= fit.pw * 0.5 + 1.0 && z.abs() <= fit.ph * 0.5 + 1.0)
            .map(|&(x, z)| (x * x + z * z).sqrt())
            .fold(0.0f32, f32::max)
            * fit.scale;
        if reach <= safe {
            return fit;
        }
        Self::centered(size, fit.pw, fit.ph, fit.scale * safe / reach)
    }

    /// Continuous texture pixel of a world point.
    fn world_to_px(&self, wx: f32, wz: f32) -> (f32, f32) {
        (
            self.x0 + (wx + self.pw * 0.5) * self.scale,
            self.y0 + (wz + self.ph * 0.5) * self.scale,
        )
    }

    /// Inverse of [`MapLayout::world_to_px`]. `px` / `py` are continuous, not rounded indices.
    fn px_to_world(&self, px: f32, py: f32) -> (f32, f32) {
        (
            -self.pw * 0.5 + (px - self.x0) / self.scale,
            -self.ph * 0.5 + (py - self.y0) / self.scale,
        )
    }

    fn in_playable(&self, wx: f32, wz: f32) -> bool {
        wx.abs() <= self.pw * 0.5 && wz.abs() <= self.ph * 0.5
    }

    /// World point under texture UV `(u, v)`, off the map too.
    fn uv_to_ground(&self, u: f32, v: f32) -> (f32, f32) {
        self.px_to_world(u * self.size as f32, v * self.size as f32)
    }

    /// World point under a click at texture UV `(u, v)`, clamped to the playable rect
    /// so a click on the letterbox or the bezel ring aims the camera at the nearest edge.
    fn uv_to_world(&self, u: f32, v: f32) -> (f32, f32) {
        let (wx, wz) = self.uv_to_ground(u, v);
        (
            wx.clamp(-self.pw * 0.5, self.pw * 0.5),
            wz.clamp(-self.ph * 0.5, self.ph * 0.5),
        )
    }

    /// Where the icon at `at` is drawn that is `half` texels from its middle to its side and
    /// `size` times as large as that: pulled in from the edge of the map by what it has grown,
    /// so that no more of it is cut off there.
    fn kept_on(&self, at: (f32, f32), half: f32, size: f32) -> (f32, f32) {
        let over = (half * (size - 1.0)).max(0.0);
        let mid = self.size as f32 * 0.5;
        let pulled = |d: f32, rim: f32| d - d.signum() * (d.abs() + half * size - rim).clamp(0.0, over);
        let (dx, dy) = (at.0 - mid, at.1 - mid);
        if self.tactical {
            return (mid + pulled(dx, mid), mid + pulled(dy, mid));
        }
        let r = dx.hypot(dy).max(1.0e-3);
        let share = pulled(r, MINIMAP_CIRCLE_R * self.size as f32 / MINIMAP_UNITS as f32) / r;
        (mid + dx * share, mid + dy * share)
    }

    /// Icon, line and ring size multiplier. On the bezel they are as large on screen whatever
    /// its texture; 2.5 on the 1024 tactical map, whose icons then read a little larger.
    fn icon_scale(&self) -> f32 {
        let units = self.size as f32 / MINIMAP_UNITS as f32;
        if self.tactical { units * 0.625 } else { units }.max(1.0)
    }
}

/// A friendly squad's health, model count and suppression, compared frame to frame to
/// tell when it starts taking fire. Shared with the audio director's under-fire calls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SquadVitals {
    pub hp: f32,
    pub models: u32,
    pub suppression: f32,
    /// The sim tick hostile fire last hurt or suppressed the squad.
    pub damaged: Option<u64>,
}

impl SquadVitals {
    pub(crate) fn of(sq: &poz2_sim::Squad) -> Self {
        Self {
            hp: sq.total_hp(),
            models: sq.models,
            suppression: sq.suppression,
            damaged: sq.last_damaged_tick,
        }
    }

    /// `sq`, seen as `prev` a moment ago, is under enemy fire at `tick`. The simulation dates
    /// every hostile hit; health compared alone missed the hits a medic healed at once, and
    /// a machine gun that only suppressed left no combat date at all.
    pub(crate) fn under_fire_since(self, prev: SquadVitals, sq: &poz2_sim::Squad, tick: u64, window: u64) -> bool {
        // #45: a squad running home is out of the player's hands: its hits are no news.
        if sq.retreating {
            return false;
        }
        let fresh_hit = self.damaged.is_some_and(|t| prev.damaged.is_none_or(|p| t > p) && tick.saturating_sub(t) <= window);
        fresh_hit || (self.took_fire_since(prev) && in_recent_combat(sq, tick, window))
    }

    /// The squad lost health or a model, or gained suppression, since `prev`.
    pub(crate) fn took_fire_since(self, prev: SquadVitals) -> bool {
        self.models < prev.models
            || self.hp < prev.hp - 0.5
            || self.suppression > prev.suppression + 0.01
    }
}

/// True when `sq` fought within `window` sim ticks of `now`.
pub(crate) fn in_recent_combat(sq: &poz2_sim::Squad, now: u64, window: u64) -> bool {
    sq.last_combat_tick
        .is_some_and(|t| now.saturating_sub(t) <= window)
}

/// One pulsing "under attack" ping on the minimap.
#[derive(Clone, Copy, Debug)]
struct SquadAlert {
    x: f32,
    z: f32,
    /// Seconds (render clock) the ping appeared, and the last hit that kept it alive.
    born: f32,
    last_hit: f32,
}

/// Compare every friendly squad with its last look and ping the minimap where one is
/// taking fire ([`SquadVitals::under_fire_since`]). Pings within [`SQUAD_ALERT_MERGE_M`] of a live one feed
/// it instead of stacking, so a big firefight reads as a few clean rings.
fn record_squad_alerts(
    alerts: &mut Vec<SquadAlert>,
    vitals: &mut HashMap<SquadId, SquadVitals>,
    world: &SimWorld,
    friendly_team: u8,
    now: f32,
) {
    alerts.retain(|a| now - a.last_hit <= SQUAD_ALERT_SECS && now >= a.born);
    vitals.retain(|id, _| {
        world
            .squads
            .get(id)
            .is_some_and(|sq| sq.team == friendly_team && sq.models > 0)
    });
    for sq in world.squads.values() {
        if sq.team != friendly_team || sq.models == 0 {
            continue;
        }
        let cur = SquadVitals::of(sq);
        let Some(prev) = vitals.insert(sq.id, cur) else {
            continue;
        };
        if !cur.under_fire_since(prev, sq, world.tick, SQUAD_ALERT_COMBAT_TICKS) {
            continue;
        }
        let merge = SQUAD_ALERT_MERGE_M * SQUAD_ALERT_MERGE_M;
        if let Some(a) = alerts
            .iter_mut()
            .find(|a| (a.x - sq.x).powi(2) + (a.z - sq.z).powi(2) <= merge)
        {
            a.last_hit = now;
        } else if alerts.len() < SQUAD_ALERT_MAX {
            alerts.push(SquadAlert {
                x: sq.x,
                z: sq.z,
                born: now,
                last_hit: now,
            });
        }
    }
}

/// Expanding red rings for one ping, `age` seconds after it appeared and `left`
/// seconds before it expires. Two rings half a period apart keep it pulsing.
fn draw_squad_alert(c: &mut Canvas, cx: i32, cy: i32, age: f32, left: f32, k: f32) {
    let fade = (left / 0.6).clamp(0.0, 1.0);
    if fade <= 0.0 {
        return;
    }
    let ring_w = 1.3 * k;
    let r_lo = 3.5 * k;
    let r_hi = 13.0 * k;
    let r_max = (r_hi + 2.0 * k).ceil() as i32;
    let phases = [
        (age / SQUAD_ALERT_PULSE_SECS).fract(),
        (age / SQUAD_ALERT_PULSE_SECS + 0.5).fract(),
    ];
    for dy in -r_max..=r_max {
        for dx in -r_max..=r_max {
            let dist = ((dx * dx + dy * dy) as f32).sqrt();
            let mut a = 0.0f32;
            for t in phases {
                let radius = r_lo + (r_hi - r_lo) * t;
                let ring = (1.0 - (dist - radius).abs() / ring_w).clamp(0.0, 1.0);
                a = a.max(ring * (1.0 - t * 0.85));
            }
            if a > 0.0 {
                c.blend(cx + dx, cy + dy, SQUAD_ALERT_RGB, a * 0.95 * fade);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct CombatFlash {
    x: f32,
    z: f32,
    tick: u64,
    /// `0` = small-arms / tracer burst, `1` = explosion.
    kind: u8,
    team: Option<u8>,
}

#[derive(Component)]
pub struct MinimapInteractive;

/// The `[TAB]` overlay's map surface. Clicks on it use the tactical layout.
#[derive(Component)]
pub struct TacticalMapSurface;

#[derive(Component)]
pub struct TacticalMapOverlay;

#[derive(Component)]
pub struct TacticalMapToggleBtn;

#[derive(Component)]
pub struct SecondMonitorTacMapBtn;

#[derive(Component)]
pub struct SecondMonitorTacMapWindow;

#[derive(Component)]
pub struct SecondMonitorTacMapCamera;

#[derive(Component)]
pub struct SecondMonitorTacMapRoot;

#[derive(Component)]
pub struct SecondMonitorTacMapImage;

/// World markers the bezel must keep inside its circle: starts and capture points.
fn map_markers(map: &ScenarioMap) -> Vec<(f32, f32)> {
    map.info.points.iter().map(|p| (p.x, p.y)).collect()
}

/// Draw every row of an `n`-texel wide RGBA picture, `draw(y, row)`. The big ones are shared
/// out among the cores, so that a map loads as fast with a sharp minimap as with a coarse one.
fn each_row(rgba: &mut [u8], n: usize, draw: impl Fn(usize, &mut [u8]) + Sync) {
    let bands = if n < 512 { 1 } else { std::thread::available_parallelism().map_or(1, |c| c.get().min(8)) };
    let rows = n.div_ceil(bands).max(1);
    let paint = |first: usize, band: &mut [u8]| {
        for (i, row) in band.chunks_exact_mut(n * 4).enumerate() {
            draw(first + i, row);
        }
    };
    if bands == 1 {
        return paint(0, rgba);
    }
    // In tests each thread has a palette of its own.
    #[cfg(test)]
    let palette = crate::accessibility::palette();
    #[cfg(test)]
    let paint = |first: usize, band: &mut [u8]| crate::accessibility::with_palette(palette, || paint(first, band));
    std::thread::scope(|threads| {
        for (i, band) in rgba.chunks_mut(rows * n * 4).enumerate() {
            let paint = &paint;
            threads.spawn(move || paint(i * rows, band));
        }
    });
}

/// Heightfield plate of `n` × `n` texels for maps without a retail minimap TGA.
fn heightfield_plate(map: &ScenarioMap, pw: f32, ph: f32, n: usize) -> PlateSource {
    let mut rgba = vec![0u8; n * n * 4];
    each_row(&mut rgba, n, |py, row| {
        for (px, rgba) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let wx = -pw * 0.5 + (px as f32 + 0.5) / n as f32 * pw;
            let wz = -ph * 0.5 + (py as f32 + 0.5) / n as f32 * ph;
            let h = map.heightfield.sample_world(wx, wz);
            let v = ((h + 12.0) * 5.2).clamp(48.0, 215.0) as u8;
            rgba.copy_from_slice(&[(v as f32 * 0.88) as u8, v, (v as f32 * 0.80) as u8, 255]);
        }
    });
    PlateSource {
        width: n,
        height: n,
        rgba,
        playable: PlateRect::whole(n, n),
    }
}

/// The retail plate of the map at `vfs_base`, if there is one to use: north at the top. The
/// picture is the one [`ScenarioMap::load_minimap_rgba`] prefers, the painted sheet.
fn retail_plate(vfs_base: &str, minimap_rgba: Option<&RgbaImage>, pw: f32, ph: f32) -> Option<PlateSource> {
    let img = minimap_rgba?;
    let (width, height) = (img.width as usize, img.height as usize);
    let upside_down = official_stem(vfs_base).is_some_and(|stem| UPSIDE_DOWN_SHEETS.contains(&stem));
    (width > 0 && height > 0 && img.rgba.len() >= width * height * 4).then(|| PlateSource {
        width,
        height,
        rgba: if upside_down {
            img.rgba[..width * height * 4].chunks_exact(width * 4).rev().flatten().copied().collect()
        } else {
            img.rgba.clone()
        },
        playable: PlateRect::of(vfs_base, width, height, pw, ph),
    })
}

/// Bilinear sample of the plate at continuous source texel `(fx, fy)` (texel centres at +0.5).
fn sample_bilinear(src: &PlateSource, fx: f32, fy: f32) -> [f32; 3] {
    let w = src.width;
    let h = src.height;
    let x = (fx - 0.5).clamp(0.0, (w - 1) as f32);
    let y = (fy - 0.5).clamp(0.0, (h - 1) as f32);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let at = |xx: usize, yy: usize, c: usize| src.rgba[(yy * w + xx) * 4 + c] as f32;
    let mut out = [0.0f32; 3];
    for (c, o) in out.iter_mut().enumerate() {
        let top = at(x0, y0, c) * (1.0 - tx) + at(x1, y0, c) * tx;
        let bot = at(x0, y1, c) * (1.0 - tx) + at(x1, y1, c) * tx;
        *o = top * (1.0 - ty) + bot * ty;
    }
    out
}

/// A texel coordinate past the edge of a picture `size` texels long, mirrored back into it.
fn mirrored(at: f32, size: usize) -> f32 {
    let size = size as f32;
    if at < 0.0 {
        -at
    } else if at > size {
        2.0 * size - at
    } else {
        at
    }
}

/// Terrain plate for a layout: the source resampled bilinearly into the playable rect,
/// dark letterbox around it.
fn build_base(layout: &MapLayout, src: &PlateSource) -> Vec<u8> {
    let n = layout.size;
    let mut buf = vec![0u8; n * n * 4];
    each_row(&mut buf, n, |py, row| {
        for (px, texel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (wx, wz) = layout.px_to_world(px as f32 + 0.5, py as f32 + 0.5);
            texel[3] = 255;
            if !layout.in_playable(wx, wz) {
                texel[..3].copy_from_slice(&LETTERBOX_RGB);
                continue;
            }
            let u = (wx + layout.pw * 0.5) / layout.pw;
            let v = (wz + layout.ph * 0.5) / layout.ph;
            let rect = src.playable;
            let rgb = sample_bilinear(
                src,
                mirrored(rect.x0 + u * rect.w, src.width),
                mirrored(rect.y0 + v * rect.h, src.height),
            );
            // Keep the official tactical map crisp and well-lit so roads, buildings and rivers read.
            for c in 0..3 {
                texel[c] = (rgb[c] * 0.98).round().clamp(0.0, 255.0) as u8;
            }
        }
    });
    buf
}

impl MapCanvas {
    fn new(
        layout: MapLayout,
        src: &PlateSource,
        grid: Option<&TerritoryGrid>,
        circular: bool,
    ) -> Self {
        Self {
            handle: Handle::default(),
            layout,
            base: build_base(&layout, src),
            territory: build_territory_layer(grid, &layout),
            plates: Default::default(),
            last_frame: Vec::new(),
            circular,
            turn: 0.0,
        }
    }

    /// The picture before anything is drawn on the terrain.
    fn blank_image(&self) -> Image {
        map_image(self.finished(self.base.clone()), self.layout.size)
    }

    /// A drawn frame as it goes to the graphics card. The bezel's loses its corners and gets
    /// smaller copies of itself: a small monitor shows it at a quarter of its size.
    fn finished(&self, mut frame: Vec<u8>) -> Vec<u8> {
        if self.circular {
            apply_circular_mask(&mut frame, self.layout.size);
            append_mips(&mut frame, self.layout.size);
        }
        frame
    }

    /// Same canvas for a new layout, drawing into the existing texture.
    fn rebuild(&mut self, layout: MapLayout, src: &PlateSource, grid: Option<&TerritoryGrid>) {
        self.layout = layout;
        self.base = build_base(&layout, src);
        self.territory = build_territory_layer(grid, &layout);
        self.plates = Default::default();
        self.last_frame.clear();
    }

    /// Draws one frame: cached territory plate, pulsing cutoff dashes, then icons.
    fn render(&mut self, scene: &Scene, styles: &[SectorStyle; 256], glyphs: &mut GlyphSheet) -> Vec<u8> {
        let n = self.layout.size;
        let any_capturing = self
            .territory
            .present
            .iter()
            .any(|&s| styles[s as usize].capturing());
        let blink = scene.blink_on && any_capturing;
        let key = plate_key(styles, &self.territory.present, scene.friendly_team, blink);
        let plate = &mut self.plates[usize::from(blink)];
        if plate.rgba.is_empty() || plate.key != key {
            plate.rgba.clone_from(&self.base);
            paint_territory_plate(
                &mut plate.rgba,
                n,
                &self.territory,
                styles,
                scene.friendly_team,
                blink,
            );
            plate.key = key;
        }
        let mut buf = plate.rgba.clone();
        let phase = scene.dash_phase * n / MINIMAP_UNITS;
        paint_cutoff_dashes(
            &mut buf,
            n,
            &self.territory,
            styles,
            scene.friendly_team,
            scene.pulse,
            phase,
        );
        let mut canvas = Canvas {
            buf: &mut buf,
            size: n,
        };
        draw_scene(&mut canvas, &self.layout, scene, -self.turn, glyphs);
        buf
    }

    /// Uploads `frame` unless it matches the last one.
    fn upload(&mut self, frame: Vec<u8>, images: &mut Assets<Image>) {
        if frame == self.last_frame {
            return;
        }
        self.last_frame.clone_from(&frame);
        let picture = self.finished(frame);
        if let Some(mut img) = images.get_mut(&self.handle) {
            img.data = Some(picture);
        }
    }
}

/// The maps of `map`, the bezel's `bezel_px` texels wide.
pub fn init_minimap_state(
    map: &ScenarioMap,
    minimap_rgba: Option<&RgbaImage>,
    bezel_px: usize,
    images: &mut Assets<Image>,
) -> MinimapState {
    let pw = map.info.playable_width.max(32.0);
    let ph = map.info.playable_height.max(32.0);
    let retail = retail_plate(&map.vfs_base, minimap_rgba, pw, ph);
    let from_heights = retail.is_none();
    let source = retail.unwrap_or_else(|| heightfield_plate(map, pw, ph, bezel_px));
    let markers = map_markers(map);
    let grid = map.territory.as_ref();
    let (mut minimap, mut tactical) = std::thread::scope(|threads| {
        let tactical = threads.spawn(|| MapCanvas::new(MapLayout::tactical(pw, ph), &source, grid, false));
        let minimap = MapCanvas::new(MapLayout::minimap(bezel_px, pw, ph, &markers), &source, grid, true);
        (minimap, tactical.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    });
    for canvas in [&mut minimap, &mut tactical] {
        canvas.handle = images.add(canvas.blank_image());
    }
    MinimapState {
        image_handle: minimap.handle.clone(),
        tactical_handle: tactical.handle.clone(),
        minimap,
        tactical,
        source,
        from_heights,
        redraw_timer: 0.0,
        combat_flashes: Vec::new(),
        squad_alerts: Vec::new(),
        squad_vitals: HashMap::new(),
        tactical_live: false,
        recorded_tick: None,
        turn: 0.0,
        shown_squads: HashSet::new(),
        plane_icon: images.add(plane_icon()),
        glyphs: GlyphSheet::default(),
        icon_size: 1.0,
    }
}

impl MinimapState {
    pub fn reload_for_map(
        &mut self,
        map: &ScenarioMap,
        minimap_rgba: Option<&RgbaImage>,
        images: &mut Assets<Image>,
    ) {
        let mut fresh = init_minimap_state(map, minimap_rgba, self.minimap.layout.size, images);
        // Keep the texture handles the UI already shows; copy the fresh first frames in.
        for (from, to) in [
            (&fresh.image_handle, &self.image_handle),
            (&fresh.tactical_handle, &self.tactical_handle),
        ] {
            if let Some(src) = images.get(from).cloned()
                && let Some(mut dst) = images.get_mut(to)
            {
                *dst = src;
            }
        }
        fresh.image_handle = self.image_handle.clone();
        fresh.tactical_handle = self.tactical_handle.clone();
        fresh.minimap.handle = self.image_handle.clone();
        fresh.tactical.handle = self.tactical_handle.clone();
        fresh.plane_icon = self.plane_icon.clone();
        fresh.glyphs = std::mem::take(&mut self.glyphs);
        *self = fresh;
    }

    /// The sim runs a different playable size than the map this state was built for
    /// (a map switch the reload has not reached yet): lay both canvases out again.
    fn relayout(&mut self, pw: f32, ph: f32, markers: &[(f32, f32)], grid: Option<&TerritoryGrid>) {
        self.minimap
            .rebuild(MapLayout::minimap(self.minimap.layout.size, pw, ph, markers), &self.source, grid);
        self.tactical
            .rebuild(MapLayout::tactical(pw, ph), &self.source, grid);
    }

    /// Options → Graphics Quality changed: the bezel's texture is `px` texels wide from now on.
    fn resize_bezel(&mut self, px: usize, map: &ScenarioMap, images: &mut Assets<Image>) {
        let MapLayout { pw, ph, .. } = self.minimap.layout;
        if self.from_heights {
            self.source = heightfield_plate(map, pw, ph, px);
        }
        let layout = MapLayout::minimap(px, pw, ph, &map_markers(map));
        self.minimap.rebuild(layout, &self.source, map.territory.as_ref());
        if let Some(mut image) = images.get_mut(&self.image_handle) {
            *image = self.minimap.blank_image();
        }
    }
}

/// The texture of a `size` × `size` map: `bytes` is the picture and any smaller copies
/// ([`append_mips`]).
fn map_image(bytes: Vec<u8>, size: usize) -> Image {
    let side = size as u32;
    let mut image = Image::new_fill(
        Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[0; 4],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    let (mut levels, mut level, mut held) = (1, size, size * size * 4);
    while held < bytes.len() {
        level /= 2;
        held += level * level * 4;
        levels += 1;
    }
    image.texture_descriptor.label = Some("minimap");
    image.texture_descriptor.mip_level_count = levels;
    if levels > 1 {
        // Bevy writes a new picture into the texture it has for the old one when it may, and then
        // only the largest: the smaller copies come along when the texture is made anew.
        image.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING;
    }
    image.data = Some(bytes);
    image
}

/// Put copies of half the size, a quarter and so on behind the picture, down to
/// [`MINIMAP_UNITS`].
fn append_mips(rgba: &mut Vec<u8>, size: usize) {
    let (mut from, mut n) = (0, size);
    while n > MINIMAP_UNITS {
        let half = n / 2;
        let to = rgba.len();
        rgba.resize(to + half * half * 4, 0);
        let (big, small) = rgba.split_at_mut(to);
        for (rows, out) in big[from..].chunks_exact(n * 8).zip(small.chunks_exact_mut(half * 4)) {
            let (upper, lower) = rows.split_at(n * 4);
            for ((up, low), out) in upper.as_chunks::<8>().0.iter().zip(lower.as_chunks::<8>().0).zip(out.as_chunks_mut::<4>().0) {
                for c in 0..4 {
                    let sum = u16::from(up[c]) + u16::from(up[c + 4]) + u16::from(low[c]) + u16::from(low[c + 4]);
                    out[c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        (from, n) = (to, half);
    }
}

pub fn spawn_minimap_and_tacmap(
    commands: &mut Commands,
    mm: &MinimapState,
    bezel_icon: Option<Handle<Image>>,
    frame_overlay: Option<Handle<Image>>,
) {
    // 1. Flush Bottom-Left Authentic CoH2 Circular Steel Minimap Bezel (232x220px)
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(0.0),
                left: Val::Px(0.0),
                width: Val::Px(232.0),
                height: Val::Px(220.0),
                ..default()
            },
            FollowsMinimap::Grows,
            ZIndex(crate::gui::MINIMAP_LAYER),
            // A click that just misses a round button stays on the steel.
            (Interaction::default(), FocusPolicy::Block, SolidPanel),
        ))
        .with_children(|root| {
            // Original CoH2 circular steel bezel backing underneath the live minimap
            // (`MiniMap_Minimap_Background` is an opaque plate in coh2ui.gfx, so drawing it
            // BEFORE `MinimapInteractive` frames the circular map cleanly without covering it!)
            if let Some(bezel) = bezel_icon {
                root.spawn((
                    ImageNode::new(bezel),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Px(232.0),
                        height: Val::Px(220.0),
                        ..default()
                    },
                    FollowsMinimap::Grows,
                    Pickable::IGNORE,
                ));
            } else {
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(14.0),
                        top: Val::Px(14.0),
                        width: Val::Px(198.0),
                        height: Val::Px(194.0),
                        border_radius: BorderRadius::all(Val::Percent(50.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.10, 0.12, 0.96)),
                    FollowsMinimap::Grows,
                ));
            }

            // Interactive live territory/cutoff/unit minimap on top of the circular steel bezel
            root.spawn((
                Button,
                BackgroundColor(Color::NONE),
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(20.0),
                    top: Val::Px(18.0),
                    width: Val::Px(184.0),
                    height: Val::Px(184.0),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                // A disc, as it is drawn: its square's corners are the frame's steel.
                MinimapInteractive,
                FollowsMinimap::Grows,
                RelativeCursorPosition::default(),
            ))
            .with_child((
                ImageNode::new(mm.image_handle.clone()),
                MinimapPicture,
                PlaneSky::Bezel,
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                Pickable::IGNORE,
            ));

            // Retail CoH2 transparent-center riveted steel bezel overlay (`COH2SeasonalStyles_HUD_Summer_MinimapOnly_Frame`)
            if let Some(frame_h) = &frame_overlay {
                root.spawn((
                    ImageNode::new(frame_h.clone()),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(0.0),
                        top: Val::Px(0.0),
                        width: Val::Px(232.0),
                        height: Val::Px(220.0),
                        ..default()
                    },
                    FollowsMinimap::Grows,
                    Pickable::IGNORE,
                ));
            }
            crate::minimap_bezel::spawn_sockets(root, frame_overlay.as_ref());

            // Tactical map [TAB] on the big pad, and the second monitor's [F9] in the corner.
            crate::minimap_bezel::spawn_map_buttons(root);
        });

    // 2. Centered full tactical map (` or Numpad 0): the unmasked 1024² tactical texture.
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(54.0),
                left: Val::Percent(50.0),
                margin: UiRect::left(Val::Px(-300.0)),
                width: Val::Px(600.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(16.0)),
                border: UiRect::all(Val::Px(2.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.06, 0.08, 0.96)),
            BorderColor::all(Color::srgba(0.58, 0.66, 0.74, 0.94)),
            ZIndex(150),
            TacticalMapOverlay,
        ))
        .with_children(|ov| {
            ov.spawn((
                Text::new("TACTICAL MAP"),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..default()
                },
                crate::ui_theme::Face::Strong,
                TextColor(Color::srgb(0.95, 0.88, 0.52)),
                crate::tactical_map_orders::TacticalMapHint,
            ));
            ov.spawn((
                Button,
                Node {
                    width: Val::Px(564.0),
                    height: Val::Px(564.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.05, 0.06, 0.08)),
                MinimapInteractive,
                TacticalMapSurface,
                crate::ui_chrome::NoChrome,
                RelativeCursorPosition::default(),
            ))
            .with_child((
                ImageNode::new(mm.tactical_handle.clone()),
                PlaneSky::Tactical,
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                Pickable::IGNORE,
            ));
        });
}

/// The live picture inside the bezel.
#[derive(Component)]
pub(crate) struct MinimapPicture;

/// Turns the pictures of all maps, the bezel's, the overlay's and the second monitor's, so that
/// what the camera looks at is at their top (Options > Map Rotation), or back so that north
/// is. The bezel's is round. A tactical map is square and keeps inside its frame by shrinking
/// ([`turned_fit`]): the interface cannot cut off a node that is turned.
pub(crate) fn turn_minimap(
    options: Option<Res<crate::lobby::GameOptions>>,
    cam_q: Query<&RtsCamera>,
    mut mm: ResMut<MinimapState>,
    mut pictures: Query<(&mut UiTransform, Has<MinimapPicture>), Or<(With<MinimapPicture>, With<PlaneSky>)>>,
) {
    let turns = options.is_some_and(|o| o.minimap_turns);
    let turn = cam_q.single().ok().filter(|_| turns).map_or(0.0, |cam| cam.yaw);
    if mm.turn != turn {
        mm.turn = turn;
    }
    let rotation = Rot2::radians(turn);
    for (mut tf, bezel) in &mut pictures {
        let scale = Vec2::splat(if bezel { 1.0 } else { turned_fit(turn) });
        if tf.rotation != rotation || tf.scale != scale {
            (tf.rotation, tf.scale) = (rotation, scale);
        }
    }
}

/// The size at which a square that is turned by `turn` fits into the same square unturned.
fn turned_fit(turn: f32) -> f32 {
    let (s, c) = turn.sin_cos();
    1.0 / (s.abs() + c.abs())
}

/// `p` turned by `angle` (rad), clockwise where y runs down.
pub(crate) fn turned(p: (f32, f32), angle: f32) -> (f32, f32) {
    let (s, c) = angle.sin_cos();
    (p.0 * c - p.1 * s, p.0 * s + p.1 * c)
}

/// The spot of a picture turned by `turn` that lies under `(u, v)` of its node.
fn unturned_uv((u, v): (f32, f32), turn: f32) -> (f32, f32) {
    let (x, y) = turned((u - 0.5, v - 0.5), -turn);
    (x + 0.5, y + 0.5)
}

/// A plane in the sky, for the maps. Its `Transform` says where it is and heads.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct PlaneOnMap {
    pub team: u8,
}

/// A plane as a map draws it: over `at`, its nose along `heading` (world x and z).
#[derive(Debug, Clone, Copy, PartialEq)]
struct PlaneMark {
    at: (f32, f32),
    heading: (f32, f32),
    friendly: bool,
}

impl PlaneMark {
    fn of(plane: &PlaneOnMap, tf: &Transform, local_team: u8) -> Self {
        let nose = tf.rotation * Vec3::Z;
        let heading = Vec2::new(nose.x, nose.z).normalize_or(Vec2::NEG_Y);
        Self { at: (tf.translation.x, tf.translation.z), heading: heading.into(), friendly: plane.team == local_team }
    }
}

/// A picture of the ground that planes fly over: the bezel's, or a tactical map's.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaneSky {
    Bezel,
    Tactical,
}

/// One of the planes over a [`PlaneSky`], a child of it.
#[derive(Component)]
pub(crate) struct PlaneIcon;

/// Side of the square a plane's icon fills, in units.
const PLANE_ICON_UNITS: f32 = 16.0;

/// [`PLANE_GLYPH`], flying up, white with a dark edge.
fn plane_icon() -> Image {
    // Drawn twice as large as it is kept, for smooth edges.
    const SIDE: usize = 64;
    const DRAWN: usize = 2 * SIDE;
    let k = DRAWN as f32 / PLANE_ICON_UNITS;
    let strokes = |half: f32| {
        let mut buf = vec![0u8; DRAWN * DRAWN * 4];
        let mid = (DRAWN as f32 * 0.5, DRAWN as f32 * 0.5);
        draw_glyph(&mut Canvas { buf: &mut buf, size: DRAWN }, mid, PLANE_GLYPH, k, 0.0, (half * k) as i32, [255; 3]);
        buf
    };
    let (body, edge) = (strokes(0.6), strokes(1.6));
    let mut bytes = Vec::with_capacity(SIDE * SIDE * 4);
    for i in 0..SIDE * SIDE {
        let (x, y) = (2 * (i % SIDE), 2 * (i / SIDE));
        let share = |buf: &[u8]| {
            let on = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| u32::from(buf[((y + dy) * DRAWN + x + dx) * 4]));
            on.iter().sum::<u32>() / 4
        };
        let (white, cover) = (share(&body), share(&edge));
        let shade = (white * 255 / cover.max(1)).max(12) as u8;
        bytes.extend([shade, shade, shade, cover as u8]);
    }
    map_image(bytes, SIDE)
}

/// #48: moves the planes over the maps with every frame. The pictures under them are redrawn
/// only every [`REDRAW_SECS`], and a plane painted on one went by in jerks.
#[allow(clippy::type_complexity)]
pub(crate) fn fly_map_planes(
    mut commands: Commands,
    sim: Res<SimResource>,
    mm: Option<Res<MinimapState>>,
    planes: Query<(&PlaneOnMap, &Transform), Without<PlaneIcon>>,
    skies: Query<(Entity, &PlaneSky, &ComputedNode, Option<&Children>)>,
    mut icons: Query<(&mut Node, &mut UiTransform, &mut ImageNode, &mut Visibility), With<PlaneIcon>>,
) {
    let Some(mm) = mm else { return };
    let local_team = sim.world.players.get(sim.local_player_id as usize).map_or(0, |p| p.team);
    for (sky, kind, node, children) in &skies {
        let mut hung = children.into_iter().flatten().copied().filter(|&e| icons.contains(e)).collect::<Vec<_>>().into_iter();
        // A closed map has no size, and nobody sees what is on it.
        let up = if node.size().min_element() > 1.0 { planes.iter().collect() } else { Vec::new() };
        let layout = match kind {
            PlaneSky::Bezel => &mm.minimap.layout,
            PlaneSky::Tactical => &mm.tactical.layout,
        };
        let plain = PLANE_ICON_UNITS * layout.icon_scale();
        let share = plain * mm.icon_size / layout.size as f32;
        let (corner, side) = (Val::Percent(50.0 - share * 50.0), Val::Percent(share * 100.0));
        for (plane, tf) in up {
            let mark = PlaneMark::of(plane, tf, local_team);
            let Some(icon) = hung.next() else {
                // It takes its place with the next frame.
                let icon = commands
                    .spawn((
                        ImageNode::new(mm.plane_icon.clone()),
                        PlaneIcon,
                        Node {
                            position_type: PositionType::Absolute,
                            left: corner,
                            top: corner,
                            width: side,
                            height: side,
                            ..default()
                        },
                        Visibility::Hidden,
                        Pickable::IGNORE,
                    ))
                    .id();
                commands.entity(sky).add_child(icon);
                continue;
            };
            let Ok((mut frame, mut at, mut image, mut shown)) = icons.get_mut(icon) else { continue };
            if frame.width != side {
                (frame.left, frame.top, frame.width, frame.height) = (corner, corner, side, side);
            }
            let px = layout.world_to_px(mark.at.0, mark.at.1);
            // From the middle of the picture, in its own sides.
            let off = |px: (f32, f32)| Vec2::from(px) / layout.size as f32 - 0.5;
            let inside = match kind {
                PlaneSky::Bezel => off(px).length() <= MINIMAP_CIRCLE_R / MINIMAP_UNITS as f32,
                PlaneSky::Tactical => off(px).abs().max_element() <= 0.5,
            };
            let drawn = layout.kept_on(px, plain * 0.5, mm.icon_size);
            // A node is moved by parts of its own size.
            let steps = off(drawn) / share * 100.0;
            at.translation = Val2::percent(steps.x, steps.y);
            // The glyph flies up the picture.
            at.rotation = Rot2::radians(mark.heading.0.atan2(-mark.heading.1));
            let [r, g, b] = patrol_rgb(mark.friendly);
            image.color = Color::srgb_u8(r, g, b);
            set_neq!(*shown, if inside { Visibility::Inherited } else { Visibility::Hidden });
        }
        for idle in hung {
            if let Ok((.., mut shown)) = icons.get_mut(idle) {
                set_neq!(*shown, Visibility::Hidden);
            }
        }
    }
}

/// Ground that planes circle over or look down on, as a map draws it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PatrolledGround {
    at: (f32, f32),
    radius: f32,
    friendly: bool,
}

/// The strikes and the reconnaissance in the air now, for the side that called them and for
/// observers. A recon plane that loiters keeps the ground round its target in sight, as far out
/// as its circle and its own eyes reach; one that only passes sees the lane under itself.
fn patrolled_ground(world: &SimWorld, recon: &ReconWatch, viewer: Option<u8>, local_team: u8) -> Vec<PatrolledGround> {
    let strikes = world.active_loiter_strikes().into_iter().map(|s| (s.team, (s.center_x, s.center_z), s.radius));
    let looks = recon.calls().iter().filter(|c| c.kind == ReconKind::Circle).map(|c| (c.team, (c.x, c.z), c.radius));
    let flights = world.active_aircraft.iter().filter_map(|a| {
        let flight = world.recon_flight(a.id)?;
        let sees = flight.reveal_radius_m;
        Some(match flight.orbit.filter(|o| o.left > 0.0) {
            Some(o) => (a.team, (o.x, o.z), o.radius_m + sees),
            None => (a.team, (a.x, a.z), sees),
        })
    });
    strikes
        .chain(looks)
        .chain(flights)
        .filter(|(team, ..)| viewer.is_none_or(|v| v == *team))
        .map(|(team, at, radius)| PatrolledGround { at, radius, friendly: team == local_team })
        .collect()
}

const PATROL_FRIENDLY_RGB: [u8; 3] = [120, 236, 255];
const PATROL_ENEMY_RGB: [u8; 3] = [255, 120, 92];

fn patrol_rgb(friendly: bool) -> [u8; 3] {
    accessibility::side_rgb(friendly).unwrap_or(if friendly { PATROL_FRIENDLY_RGB } else { PATROL_ENEMY_RGB })
}

/// A plane seen from above: body, wings and tail.
const PLANE_GLYPH: &[((f32, f32), (f32, f32))] =
    &[((0.0, -5.5), (0.0, 4.5)), ((-5.5, -0.8), (5.5, -0.8)), ((-2.2, 4.2), (2.2, 4.2))];

/// The strokes of `glyph` round `at`, `k` pixels a unit and turned by `angle`, `half * 2 + 1`
/// pixels wide.
fn draw_glyph(c: &mut Canvas, at: (f32, f32), glyph: &[((f32, f32), (f32, f32))], k: f32, angle: f32, half: i32, rgb: [u8; 3]) {
    let on = |p: (f32, f32)| {
        let (x, y) = turned(p, angle);
        (at.0 + x * k, at.1 + y * k)
    };
    for &(a, b) in glyph {
        stroke_wide(c, on(a), on(b), half, rgb);
    }
}

/// What a redraw shows, shared by the bezel minimap and the tactical map.
struct Scene<'a> {
    world: &'a SimWorld,
    visible_ids: &'a HashSet<u32>,
    viewer: Option<u8>,
    flashes: &'a [CombatFlash],
    /// "Squad under attack" pings and the render clock they are timed on.
    squad_alerts: &'a [SquadAlert],
    now_secs: f32,
    pings: Option<&'a crate::chat_ping::TacticalPingState>,
    /// Milestone 41: typed lockstep pings this viewer may see, and telestrator strokes.
    typed_pings: &'a [TypedPingBeacon],
    telestrator: Option<&'a TelestratorState>,
    selected: &'a HashSet<SquadId>,
    /// The corners in metres, one after the other, of the selection box being dragged over the
    /// tactical map.
    select_box: Option<[(f32, f32); 4]>,
    local_pid: u8,
    local_team: u8,
    /// Team whose territory reads as friendly (steel blue); everyone else's is enemy.
    friendly_team: u8,
    blink_on: bool,
    /// Selection ring pulse, 0..1.
    select_pulse: f32,
    /// Cutoff border pulse, 0 = amber, 1 = red.
    pulse: f32,
    /// Marching offset of the cutoff dashes, in bezel texels.
    dash_phase: usize,
    camera: Option<[(f32, f32); 4]>,
    /// Unseen enemy infantry a Kubelwagen in Detection Mode hears ([`radar_blips`]).
    blips: &'a [(f32, f32)],
    /// Pulse of those blips, 0..1 from one sweep to the next.
    sweep: f32,
    /// How large squads are drawn, and what is about them, against their own size.
    icon_size: f32,
    /// The ground planes circle over; they themselves fly over the picture ([`fly_map_planes`]).
    patrols: &'a [PatrolledGround],
    /// What the local player is aiming an ability at.
    aim: Option<&'a CalledAim>,
}

/// A border in dashes, dark beside the line so that it reads on any ground. `border` is in
/// texels, `k` the size of the icons.
fn draw_border(c: &mut Canvas, border: &Border, k: f32, rgb: [u8; 3], alpha: f32) {
    let mut ink = Vec::new();
    let dashes: Vec<Vec<Vec2>> =
        border.lines().iter().flat_map(|(line, closed)| dashes(line, *closed, 7.0 * k, 4.5 * k, 3.0 * k)).collect();
    for (half, rgb, alpha) in [(1.6 * k, [8, 10, 16], 0.7 * alpha), (0.8 * k, rgb, alpha)] {
        for dash in &dashes {
            blend_stroke(c, dash, half, rgb, alpha, &mut ink);
        }
    }
}

/// The way over an aimed lane: a line with a head on it.
fn draw_way(c: &mut Canvas, from: Vec2, to: Vec2, k: f32, rgb: [u8; 3]) {
    let Some(dir) = (to - from).try_normalize() else { return };
    let back = to - dir * 6.0 * k;
    let head = [back + dir.perp() * 3.5 * k, to, back - dir.perp() * 3.5 * k];
    let mut ink = Vec::new();
    for (half, rgb, alpha) in [(1.4 * k, [8, 10, 16], 0.7), (0.6 * k, rgb, 1.0)] {
        blend_stroke(c, &[from, to], half, rgb, alpha, &mut ink);
        blend_stroke(c, &head, half, rgb, alpha, &mut ink);
    }
}

/// Lay the line through `pts` on `c`, `half` texels to each side, every texel once. `ink` is
/// scratch space.
fn blend_stroke(c: &mut Canvas, pts: &[Vec2], half: f32, rgb: [u8; 3], alpha: f32, ink: &mut Vec<f32>) {
    let Some(first) = pts.first() else { return };
    let (lo, hi) = pts.iter().fold((*first, *first), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    let last = c.size as f32 - 1.0;
    let lo = (lo - half - 1.0).floor().clamp(Vec2::ZERO, Vec2::splat(last));
    let hi = (hi + half + 1.0).ceil().clamp(Vec2::ZERO, Vec2::splat(last));
    let (w, h) = ((hi.x - lo.x) as usize + 1, (hi.y - lo.y) as usize + 1);
    ink.clear();
    ink.resize(w * h, 0.0);
    for leg in pts.windows(2) {
        let (a, along) = (leg[0], leg[1] - leg[0]);
        let from = (a.min(leg[1]) - half - 1.0).floor().max(lo);
        let to = (a.max(leg[1]) + half + 1.0).ceil().min(hi);
        for y in from.y as usize..=to.y.max(0.0) as usize {
            for x in from.x as usize..=to.x.max(0.0) as usize {
                let p = Vec2::new(x as f32, y as f32);
                let t = ((p - a).dot(along) / along.length_squared().max(1e-6)).clamp(0.0, 1.0);
                let cover = (half + 0.5 - p.distance(a + along * t)).clamp(0.0, 1.0);
                if let Some(at) = ink.get_mut((y - lo.y as usize) * w + (x - lo.x as usize)) {
                    *at = at.max(cover);
                }
            }
        }
    }
    for (i, cover) in ink.iter().enumerate().filter(|(_, cover)| **cover > 0.0) {
        c.blend((lo.x as usize + i % w) as i32, (lo.y as usize + i / w) as i32, rgb, cover * alpha);
    }
}

/// Seconds between two pulses of a radar blip.
const BLIP_SWEEP_SECS: f32 = 1.1;
/// Radar amber-red: neither the red of an enemy in sight nor the orange of a fire fight.
const BLIP_RGB: [u8; 3] = [255, 84, 40];

/// Where the Vet 1 Kubelwagens of `player` in Detection Mode report enemy infantry that he
/// cannot see. Those in sight have their own dot already. Only he gets the reports, not his
/// allies, as in the simulation.
fn radar_blips(world: &SimWorld, player: poz2_sim::PlayerId, visible_ids: &HashSet<u32>) -> Vec<(f32, f32)> {
    let contacts = world.minimap_contacts(player);
    if contacts.is_empty() {
        return Vec::new();
    }
    let seen: HashSet<(u32, u32)> =
        visible_ids.iter().filter_map(|id| world.squads.get(id)).map(|s| (s.x.to_bits(), s.z.to_bits())).collect();
    contacts.iter().filter(|c| !seen.contains(&(c.x.to_bits(), c.z.to_bits()))).map(|c| (c.x, c.z)).collect()
}

/// A dot with a ring running out from it, once a sweep.
fn draw_radar_blip(c: &mut Canvas, cx: f32, cy: f32, sweep: f32, k: f32) {
    let t = sweep.clamp(0.0, 1.0);
    blend_ring(c, cx, cy, (2.5 + 6.5 * t) * k, 1.3 * k, BLIP_RGB, 0.95 * (1.0 - t));
    // The dot flares as the ring leaves it and never goes out.
    let glow = 0.55 + 0.45 * (1.0 - t);
    let reach = (2.6 * k).ceil() as i32;
    let (ix, iy) = (cx.round() as i32, cy.round() as i32);
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let a = (2.6 * k - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0.0, 1.0);
            if a > 0.0 {
                c.blend(ix + dx, iy + dy, BLIP_RGB, a * glow);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn update_minimap_texture(
    time: Res<Time>,
    sim: Res<SimResource>,
    ctrl: Res<PlayerControlState>,
    pings: Option<Res<crate::chat_ping::TacticalPingState>>,
    overlays: (Option<Res<TypedPingBeacons>>, Option<Res<TelestratorState>>),
    mut recon: Local<ReconWatch>,
    fog: Option<Res<crate::fog::FogShroudState>>,
    cam_q: Query<(&RtsCamera, Option<&Camera>)>,
    second: Option<Res<SecondMap>>,
    options: Option<Res<crate::lobby::GameOptions>>,
    icons: Option<Res<UiIconBank>>,
    mut mm: ResMut<MinimapState>,
    mut images: ResMut<Assets<Image>>,
) {
    // Sample every sim tick: `last_shots` is replaced on each, and this system redraws at 7 Hz.
    // Between two ticks nothing in the world has changed, so the frames there skip the walk.
    if mm.recorded_tick != Some(sim.world.tick) {
        let alert_team = sim
            .world
            .players
            .get(sim.local_player_id as usize)
            .map(|p| p.team)
            .unwrap_or(0);
        let mm = &mut *mm;
        mm.recorded_tick = Some(sim.world.tick);
        recon.update(&sim.world);
        record_combat_flashes(&mut mm.combat_flashes, &sim.world);
        record_squad_alerts(
            &mut mm.squad_alerts,
            &mut mm.squad_vitals,
            &sim.world,
            alert_team,
            time.elapsed_secs(),
        );
    }

    let icon_size = options.as_deref().map_or(1.0, |o| o.minimap_icon_size);
    if mm.icon_size != icon_size {
        mm.icon_size = icon_size;
        mm.redraw_timer = 0.0;
    }

    // The 1024 tactical map is drawn only while it is on screen.
    let tactical_live = ctrl.show_tactical_map || second.is_some_and(|s| s.live);
    if tactical_live && !mm.tactical_live {
        mm.tactical.last_frame.clear();
        mm.redraw_timer = 0.0;
    }
    mm.tactical_live = tactical_live;

    mm.redraw_timer -= time.delta_secs();
    // What is dragged or aimed over a map follows the pointer.
    if ctrl.map_drag.is_some() || ctrl.map_cursor.is_some() && crate::input::click_is_armed(&ctrl) {
        mm.redraw_timer = mm.redraw_timer.min(DRAG_REDRAW_SECS);
    }
    if mm.redraw_timer > 0.0 {
        return;
    }
    mm.redraw_timer = REDRAW_SECS;

    if images.get(&mm.image_handle).is_none() {
        return;
    }

    let pw = sim.world.playable_width.max(32.0);
    let ph = sim.world.playable_height.max(32.0);
    if (mm.tactical.layout.pw - pw).abs() > 0.5 || (mm.tactical.layout.ph - ph).abs() > 0.5 {
        let markers: Vec<(f32, f32)> = sim.world.points.iter().map(|p| (p.x, p.z)).collect();
        mm.relayout(pw, ph, &markers, sim.world.territory_grid());
    }
    let bezel_px = crate::graphics_presets::profile_of(options.as_deref()).minimap_px;
    if mm.minimap.layout.size != bezel_px {
        mm.resize_bezel(bezel_px, sim.world.map(), &mut images);
    }

    let obs_pid = |team: u8| -> u8 {
        if sim
            .world
            .players
            .get(sim.local_player_id as usize)
            .is_some_and(|p| p.team == team)
        {
            return sim.local_player_id;
        }
        sim.world
            .players
            .iter()
            .find(|p| p.team == team)
            .map(|p| p.id)
            .unwrap_or(sim.local_player_id)
    };
    let team_view = |team: u8| -> HashSet<u32> {
        let obs = sim.world.observe(obs_pid(team));
        obs.own_squads
            .iter()
            .map(|s| s.id)
            .chain(
                obs.enemies
                    .iter()
                    .filter(|e| e.ticks_since_seen == 0)
                    .map(|e| e.squad_id),
            )
            .collect()
    };
    let mut visible_ids: HashSet<u32> = match sim.fog_pov {
        FogPov::ObserverAll => sim.world.squads.keys().copied().collect(),
        FogPov::Team0Blue => team_view(0),
        FogPov::Team1Red => team_view(1),
    };
    let viewer = match sim.fog_pov {
        FogPov::ObserverAll => None,
        FogPov::Team0Blue => Some(0u8),
        FogPov::Team1Red => Some(1u8),
    };
    // Enemies in a line-of-sight shadow on the world are hidden here too.
    if let (Some(fog), Some(team)) = (fog.as_deref(), viewer) {
        visible_ids.retain(|id| {
            sim.world
                .squads
                .get(id)
                .is_none_or(|sq| sq.team == team || !fog.in_sight_shadow(sq.x, sq.z))
        });
    }

    let local_pid = sim.local_player_id;
    let local_team = sim
        .world
        .players
        .get(local_pid as usize)
        .map(|p| p.team)
        .unwrap_or(0);
    let elapsed = time.elapsed_secs();
    let flashes = mm.combat_flashes.clone();
    let squad_alerts = mm.squad_alerts.clone();
    let (typed, tele) = overlays;
    let ping_viewer = typed_ping_viewer_team(&sim);
    let typed_pings: Vec<TypedPingBeacon> = typed
        .as_deref()
        .map(|b| b.visible_to(ping_viewer).copied().collect())
        .unwrap_or_default();
    let blips = viewer.map_or_else(Vec::new, |team| radar_blips(&sim.world, obs_pid(team), &visible_ids));
    let patrols = patrolled_ground(&sim.world, &recon, viewer, local_team);
    let aim = called_aim(&sim.world, local_pid, &ctrl);
    let scene = Scene {
        patrols: &patrols,
        aim: aim.as_ref(),
        world: &sim.world,
        visible_ids: &visible_ids,
        viewer,
        flashes: &flashes,
        squad_alerts: &squad_alerts,
        now_secs: elapsed,
        pings: pings.as_deref(),
        typed_pings: &typed_pings,
        telestrator: tele.as_deref(),
        selected: &ctrl.selected,
        select_box: ctrl.map_drag.and_then(|d| d.select_box()),
        local_pid,
        local_team,
        friendly_team: local_team,
        blink_on: ((elapsed * 5.0) as u32).is_multiple_of(2),
        select_pulse: (elapsed * 4.2).sin() * 0.5 + 0.5,
        pulse: (elapsed * 3.6).sin() * 0.5 + 0.5,
        dash_phase: (elapsed * 6.0) as usize,
        camera: cam_q.single().ok().map(|(rts, cam)| {
            let size = cam.and_then(Camera::logical_viewport_size);
            let aspect = size.filter(|s| s.y > 0.0).map_or(16.0 / 9.0, |s| s.x / s.y);
            camera_view_trapezoid(rts, aspect)
        }),
        blips: &blips,
        sweep: (elapsed / BLIP_SWEEP_SECS).fract(),
        icon_size,
    };

    let mm = &mut *mm;
    let mut present = mm.minimap.territory.present.clone();
    present.extend_from_slice(&mm.tactical.territory.present);
    let styles = sector_styles(&sim.world, &present, viewer);

    (mm.minimap.turn, mm.tactical.turn) = (mm.turn, mm.turn);
    mm.glyphs.forget_the_gone(&sim.world);
    if let Some(icons) = icons.as_deref() {
        let shown = visible_ids.iter().filter_map(|id| sim.world.squads.get(id));
        mm.glyphs.learn(&sim.world, shown, icons, &images);
    }
    let frame = mm.minimap.render(&scene, &styles, &mut mm.glyphs);
    mm.minimap.upload(frame, &mut images);
    if tactical_live {
        let frame = mm.tactical.render(&scene, &styles, &mut mm.glyphs);
        mm.tactical.upload(frame, &mut images);
    }
    mm.shown_squads = visible_ids;
}

/// Combat flashes, capture points, crates, buildings, squads, pings and the camera
/// frustum, sized for the canvas (`layout.icon_scale`). Icons, and what is written beside them,
/// are turned by `upright`, so that they stand upright on a picture that is turned.
fn draw_scene(c: &mut Canvas, layout: &MapLayout, scene: &Scene, upright: f32, glyphs: &mut GlyphSheet) {
    let k = layout.icon_scale();
    let s = |v: f32| ((v * k).round() as i32).max(1);
    let line = s(1.0);
    let to_px = |wx: f32, wz: f32| -> (i32, i32) {
        let (x, y) = layout.world_to_px(wx, wz);
        (x.round() as i32, y.round() as i32)
    };
    let world = scene.world;
    let now_tick = world.tick;

    // 1. Combat flashes from recent tracers (`last_shots`) and explosions.
    for flash in scene.flashes {
        if !combat_flash_visible(scene.viewer, flash, world, scene.visible_ids) {
            continue;
        }
        let (cx, cy) = to_px(flash.x, flash.z);
        let age = now_tick.saturating_sub(flash.tick) as f32;
        draw_combat_flash(c, cx, cy, age, flash.kind == 1, k);
    }

    // 1b. The ground planes circle over: a ring, and nothing over what is inside.
    for p in scene.patrols {
        let (cx, cy) = layout.world_to_px(p.at.0, p.at.1);
        let r = p.radius * layout.scale;
        let edge = Border::Ring { at: Vec2::new(cx, cy), radius: r };
        draw_border(c, &edge, k, patrol_rgb(p.friendly), 0.7 + 0.3 * scene.select_pulse);
    }

    // 2. Capture points: an icon in its holder's colour, with a ring while it is being taken.
    for pt in &world.points {
        let pt = &crate::capture_visibility::point_as_seen(world, pt, scene.viewer);
        let (cx, cy) = to_px(pt.x, pt.z);
        // At its true size, but never inside the icon.
        let ring_r = (CAPTURE_RADIUS_M * layout.scale).max((point_reach(pt.kind) + 2.5) * k).round() as i32;
        draw_capture_circle(
            c,
            cx,
            cy,
            ring_r,
            line,
            CaptureLook {
                owner: pt.owner_team,
                cap_team: pt.capturing_team,
                contested: pt.contested,
                progress: pt.capture_progress,
                blink_on: scene.blink_on,
                friendly_team: scene.friendly_team,
                upright,
            },
        );
        let rgb = point_rgb(pt.owner_team.map(|team| team == scene.friendly_team));
        let at = layout.world_to_px(pt.x, pt.z);
        glyphs.get(Glyph::Point(pt.kind), k).stamp(c.buf, c.size, at, upright, rgb);
    }

    // 3. Parachuting / landed supply-drop crates, as far as the viewer sees them.
    for crate_ in crate::air_drops::crates_seen(world, scene.viewer) {
        let (cx, cy) = to_px(crate_.x, crate_.z);
        draw_rect(
            c,
            cx - s(3.0),
            cy - s(3.0),
            cx + s(3.0),
            cy + s(3.0),
            [20, 16, 8],
        );
        draw_rect(
            c,
            cx - s(2.0),
            cy - s(2.0),
            cx + s(2.0),
            cy + s(2.0),
            [255, 214, 48],
        );
    }

    // 4. Buildings: an enemy's once it is scouted.
    for b in world.placed_buildings_for_viewer(scene.viewer) {
        if building_on_map(world, b, layout.tactical) {
            let rgb = crate::player_color_rgb8(b.owner, b.team, scene.local_pid, scene.local_team);
            let at = layout.world_to_px(b.x, b.z);
            glyphs.get(Glyph::Building(b.kind), k).stamp(c.buf, c.size, at, upright, rgb);
        }
    }

    // 5. Fog-filtered squads, the selected ones on top; on the tactical map over the
    // selection's orders and with their health.
    let badges = layout.tactical;
    if badges {
        draw_order_legs(c, layout, scene, upright);
    }
    let mut squads: Vec<&Squad> = world.squads.values().filter(|sq| scene.visible_ids.contains(&sq.id)).collect();
    squads.sort_by_key(|sq| scene.selected.contains(&sq.id));
    // The player's size is for the army: points and buildings keep theirs.
    let size = scene.icon_size;
    let plain_k = if badges { k * TACTICAL_SQUAD_SCALE } else { k };
    let squad_k = plain_k * size;
    for sq in squads {
        let mark = glyphs.mark(world, sq);
        let (half_w, half_h) = mark.half();
        let at = layout.kept_on(layout.world_to_px(sq.x, sq.z), half_w.max(half_h) * plain_k, size);
        let badge = squad_badge(world, sq, sq.owner == scene.local_pid);
        let mut stamp = |glyph, rgb| glyphs.get(glyph, squad_k).stamp(c.buf, c.size, at, upright, rgb);
        if scene.selected.contains(&sq.id) {
            let pulse = if scene.select_pulse > 0.5 { [255, 236, 168] } else { [255, 255, 255] };
            stamp(Glyph::Halo(mark), pulse);
        }
        match badge.state {
            BadgeState::Fighting => stamp(Glyph::Rim(mark), FIGHTING_RGB),
            BadgeState::Retreating if scene.blink_on => stamp(Glyph::Rim(mark), [255, 255, 255]),
            _ => {}
        }
        let rgb = crate::player_color_rgb8(sq.owner, sq.team, scene.local_pid, scene.local_team);
        let glyph = glyphs.banner(world, sq);
        glyphs.get(glyph, squad_k).stamp(c.buf, c.size, at, upright, rgb);
        if badges {
            draw_squad_status(c, at, badge, mark, (squad_k, size), upright);
        }
    }

    // 5a. Enemy infantry a Kubelwagen hears but nobody sees.
    for &(x, z) in scene.blips {
        let (cx, cy) = layout.world_to_px(x, z);
        draw_radar_blip(c, cx, cy, scene.sweep, k * size);
    }

    // 5b. Pulsing red "squad under attack" rings over friendly squads taking fire.
    for a in scene.squad_alerts {
        let left = SQUAD_ALERT_SECS - (scene.now_secs - a.last_hit);
        if left <= 0.0 {
            continue;
        }
        let (cx, cy) = to_px(a.x, a.z);
        draw_squad_alert(c, cx, cy, scene.now_secs - a.born, left, k * size);
    }

    // 5c. What an armed ability is aimed at, by its border.
    if let Some(aim) = scene.aim {
        let px = |p: Vec2| Vec2::from(layout.world_to_px(p.x, p.y));
        let rgb = aim.tone.map_rgb();
        for border in &aim.borders {
            let on_map = match *border {
                Border::Ring { at, radius } => Border::Ring { at: px(at), radius: radius * layout.scale },
                Border::Lane(corners) => Border::Lane(corners.map(px)),
            };
            draw_border(c, &on_map, k, rgb, 1.0);
        }
        if let Some((from, to)) = aim.way {
            draw_way(c, px(from), px(to), k, rgb);
        }
    }

    // 6. Pulsing tactical pings (minimap, [TAB] tactical map and 2nd-monitor tacmap).
    if let Some(ping_state) = scene.pings {
        for ping in &ping_state.pings {
            let (cx, cy) = to_px(ping.x, ping.z);
            let elapsed = (ping.max_secs - ping.remaining_secs).max(0.0);
            let wave = (elapsed * 2.2).fract();
            let r1 = s(4.0 + wave * 14.0);
            let r2 = s(3.0 + ((elapsed * 2.2 + 0.5).fract()) * 14.0);
            let col = if ping.team_only {
                [80u8, 224, 255]
            } else {
                [255u8, 214, 72]
            };
            draw_ring(c, cx, cy, r1, line, col);
            draw_ring(c, cx, cy, r2, line, [255, 228, 96]);
            draw_diamond(c, cx, cy, s(4.0), [255, 240, 120]);
        }
    }

    // 6b. Milestone 41 typed tactical pings (attack, defend, need help, danger).
    for b in scene.typed_pings {
        let (cx, cy) = layout.world_to_px(b.x, b.z);
        draw_typed_ping(c, cx, cy, b, k, upright);
    }

    // 6c. Telestrator strokes, faded over their last 1.5 s.
    if let Some(tele) = scene.telestrator {
        for stroke in &tele.strokes {
            draw_telestrator_stroke(c, layout, stroke);
        }
    }

    if badges && let Some(corners) = scene.select_box {
        let corners = corners.map(|(x, z)| to_px(x, z)).map(|(x, y)| (x as f32, y as f32));
        for (i, from) in corners.into_iter().enumerate() {
            stroke_wide(c, from, corners[(i + 1) % 4], 1, [255, 236, 168]);
        }
    }

    // 7. White camera-view trapezoid: narrow near the camera, wide at the horizon, yaw-aligned.
    if let Some(corners) = scene.camera {
        let mut px_pts = [(0.0f32, 0.0f32); 4];
        for (i, (wx, wz)) in corners.into_iter().enumerate() {
            px_pts[i] = layout.world_to_px(wx, wz);
        }
        draw_trapezoid(c, px_pts, k);
    }
}

/// A line `half * 2 + 1` texels wide.
fn stroke_wide(c: &mut Canvas, a: (f32, f32), b: (f32, f32), half: i32, rgb: [u8; 3]) {
    for dy in -half..=half {
        for dx in -half..=half {
            let by = |p: (f32, f32)| (p.0 + dx as f32, p.1 + dy as f32);
            stroke_line(c, by(a), by(b), Some(rgb));
        }
    }
}

/// The selection's running and Shift-queued orders: a dashed line per leg in the colour of
/// what the squad does there, and each stop's number once there is a chain.
fn draw_order_legs(c: &mut Canvas, layout: &MapLayout, scene: &Scene, upright: f32) {
    let mut stops: Vec<(i32, i32, u32)> = Vec::new();
    for legs in order_legs(scene.world, scene.selected) {
        let chain = legs.len() > 1;
        for leg in legs {
            let from = layout.world_to_px(leg.from.0, leg.from.1);
            let to = layout.world_to_px(leg.to.0, leg.to.1);
            for (a, b) in crate::dashed_segments(Vec2::from(from), Vec2::from(to), 9.0, 6.0) {
                stroke_wide(c, a.into(), b.into(), 1, leg.kind.rgb());
            }
            let (x, y) = (to.0.round() as i32, to.1.round() as i32);
            // Squads chained through the same stops share one marker.
            if stops.contains(&(x, y, leg.number)) {
                continue;
            }
            stops.push((x, y, leg.number));
            draw_disc(c, x, y, 6, [8, 10, 16]);
            draw_disc(c, x, y, 4, leg.kind.rgb());
            if chain {
                for (a, b) in crate::seven_segment_strokes(leg.number) {
                    let px = |p: Vec2| {
                        let (x, y) = turned((15.0 + p.x * 13.0, -13.0 - p.y * 13.0), upright);
                        (to.0 + x, to.1 + y)
                    };
                    stroke_wide(c, px(a), px(b), 2, [8, 10, 16]);
                    stroke_wide(c, px(a), px(b), 0, [240, 255, 255]);
                }
            }
        }
    }
}

/// How much larger a squad is on the tactical map than an icon beside it.
const TACTICAL_SQUAD_SCALE: f32 = 1.45;
/// The rim of a squad in a fire fight.
const FIGHTING_RGB: [u8; 3] = [255, 150, 30];

/// Whether a base building is on the maps. The ring of machine-gun bunkers round every HQ is on
/// neither: they are always there and nobody orders them about. The corner minimap shows a
/// base as its HQ alone, the tactical map also what can be clicked in it.
pub(crate) fn building_on_map(world: &SimWorld, b: &PlacedBuilding, tactical: bool) -> bool {
    match b.kind {
        BuildingKind::BaseBunker => false,
        BuildingKind::Hq => true,
        _ => tactical || !in_own_base(world, b),
    }
}

/// `b` stands in the sector of its owner's HQ.
fn in_own_base(world: &SimWorld, b: &PlacedBuilding) -> bool {
    /// On a map without sectors.
    const BASE_REACH_M: f32 = 50.0;
    let Some(p) = world.players.get(usize::from(b.owner)) else {
        return false;
    };
    let sector = |x: f32, z: f32| {
        world.territory_grid().map(|g| g.sector_at_world(x, z, world.playable_width, world.playable_height))
    };
    match (sector(b.x, b.z), sector(p.hq_x, p.hq_z)) {
        (Some(here), Some(home)) if home != 0 => here == home,
        _ => (b.x - p.hq_x).hypot(b.z - p.hq_z) <= BASE_REACH_M,
    }
}

/// What a squad's symbol leaves open on the tactical map: a health bar under it and a mark for
/// idle, fighting or running home. `k` is the scale of the symbol, `size` the player's part in
/// it, and both stand about the symbol as it does itself, turned by `upright`.
fn draw_squad_status(
    c: &mut Canvas,
    at: (f32, f32),
    badge: SquadBadge,
    mark: UnitMark,
    (k, size): (f32, f32),
    upright: f32,
) {
    let (half_w, half_h) = mark.half();
    let middle = (at.0.round() as i32, at.1.round() as i32);
    // Health: green, amber under half, red under a quarter.
    let (half_bar, thick) = ((13.0 * size).round() as i32, (4.0 * size).round() as i32);
    let (left, top) = (-half_bar, ((half_h + CLEAR) * k).round() as i32 + 1);
    draw_rect_about(c, middle, (left - 1, top - 1), (left + 2 * half_bar + 1, top + thick + 1), upright, DARK);
    let fill = (badge.health * 2.0 * half_bar as f32).round() as i32;
    if fill > 0 {
        let bar = match badge.health {
            h if h > 0.5 => [84, 214, 92],
            h if h > 0.25 => [244, 190, 52],
            _ => [240, 62, 44],
        };
        draw_rect_about(c, middle, (left, top), (left + fill, top + thick), upright, bar);
    }
    // The mark sits at the plate's upper right.
    let (mx, my) = (half_w * k + 5.0 * size, -half_h * k - 5.0 * size);
    let on = |(x, y): (f32, f32)| {
        let (x, y) = turned((mx + x * size, my + y * size), upright);
        (at.0 + x, at.1 + y)
    };
    let mark: (&[((f32, f32), (f32, f32))], [u8; 3]) = match badge.state {
        BadgeState::Busy => return,
        BadgeState::Idle => {
            (&[((-4.0, -4.0), (4.0, -4.0)), ((4.0, -4.0), (-4.0, 4.0)), ((-4.0, 4.0), (4.0, 4.0))], [150, 226, 255])
        }
        BadgeState::Fighting => (&[((-5.0, -5.0), (5.0, 5.0)), ((5.0, -5.0), (-5.0, 5.0))], FIGHTING_RGB),
        BadgeState::Retreating => {
            (&[((-5.0, -2.0), (0.0, 4.0)), ((0.0, 4.0), (5.0, -2.0)), ((0.0, -5.0), (0.0, 4.0))], [255, 255, 255])
        }
    };
    let ink = (size.round() as i32).max(1);
    for (half, rgb) in [(2 * ink, DARK), (ink, mark.1)] {
        for &(a, b) in mark.0 {
            stroke_wide(c, on(a), on(b), half, rgb);
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn handle_minimap_interactions(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut sim: ResMut<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    mut cam_q: Query<&mut RtsCamera>,
    toggle_q: Query<&Interaction, (Changed<Interaction>, With<TacticalMapToggleBtn>)>,
    mut overlay_q: Query<&mut Node, With<TacticalMapOverlay>>,
    mm: Res<MinimapState>,
    mm_q: Query<
        (
            &Interaction,
            &ComputedNode,
            &UiGlobalTransform,
            Option<&RelativeCursorPosition>,
            Has<TacticalMapSurface>,
        ),
        With<MinimapInteractive>,
    >,
    mut sfx: MessageWriter<GameSfx>,
    mut tele: Option<ResMut<TelestratorState>>,
    pause: Option<Res<crate::gui::PauseMenuState>>,
    time: Res<Time>,
) {
    if mouse.just_released(MouseButton::Left)
        && let Some(tele) = tele.as_deref_mut()
    {
        tele.finish();
    }
    set_neq!(ctrl.minimap_off_map, false);
    if !mouse.pressed(MouseButton::Left) && !mouse.just_released(MouseButton::Left) || mouse.just_pressed(MouseButton::Left) {
        set_neq!(ctrl.minimap_stroke, false);
    }
    let frozen = pause.as_deref().is_some_and(|p| p.input_frozen);
    if frozen {
        ctrl.map_cursor = None;
        ctrl.map_drag = None;
    }
    if ctrl.map_pan.is_some() && (frozen || !mouse.any_pressed([MouseButton::Left, MouseButton::Middle])) {
        ctrl.map_pan = None;
    }
    // A drag over either tactical map ends here, wherever the button came up.
    let map_busy = ctrl.map_cursor.is_some() || ctrl.map_drag.is_some();
    if map_busy {
        let cam = cam_q.single_mut().ok().map(Mut::into_inner);
        if let Some(cue) = begin_map_frame(&sim, &mut ctrl, cam, &mouse, &keys, time.elapsed_secs_f64()) {
            sfx.write(cue);
        }
    }
    for inter in &toggle_q {
        if *inter == Interaction::Pressed {
            ctrl.show_tactical_map = !ctrl.show_tactical_map;
        }
    }

    if let Ok(mut node) = overlay_q.single_mut() {
        set_neq!(node.display, if ctrl.show_tactical_map {
            Display::Flex
        } else {
            Display::None
        });
    }

    // BUG-225: a paused match (pause lock on) or the pause menu: no minimap camera jumps
    // or minimap orders.
    if pause.as_deref().is_some_and(|p| p.input_frozen) {
        return;
    }

    let Ok(window) = windows.single() else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };

    let scale = window.scale_factor();
    let physical_cursor = window.physical_cursor_position();

    for (inter, computed, gtf, relative, tactical) in &mm_q {
        if *inter != Interaction::None {
            ctrl.ui_pointer_busy = true;
        }
        let over = *inter == Interaction::Pressed || *inter == Interaction::Hovered;
        if !over {
            continue;
        }
        // An armed ability is aimed here as on the tactical map (#130). The button that sent it
        // must not go on to move the camera, nor a drag that comes in from the battlefield.
        let aims = !tactical && crate::input::aims_on_the_minimap(&mut ctrl, &mouse);
        let pans = mouse.just_pressed(MouseButton::Left) || ctrl.map_pan.is_some();
        let want_pan = !tactical && !aims && pans && mouse.pressed(MouseButton::Left);
        let want_order = !tactical && !aims && mouse.just_pressed(MouseButton::Right);
        let Some((u, v)) = minimap_cursor_uv(
            cursor,
            scale,
            ui_scale.0,
            physical_cursor,
            computed,
            gtf,
            relative,
        ) else {
            continue;
        };
        let on_the_disc = (u - 0.5).hypot(v - 0.5) <= 0.5;
        let (u, v) = if tactical { mm.tactical_uv((u, v)) } else { unturned_uv((u, v), mm.turn) };
        // Same continuous mapping the texture uses, so a click on a drawn VP/HQ
        // is that point and not a neighbor texel.
        let layout = if tactical {
            &mm.tactical.layout
        } else {
            &mm.minimap.layout
        };
        if !tactical {
            let (gx, gz) = layout.uv_to_ground(u, v);
            ctrl.minimap_off_map = on_the_disc && !crate::input::inside_playable(&sim.world, gx, gz);
            if aims {
                if on_the_disc {
                    let ptr = mm.minimap_pointer((gx, gz));
                    drive_map_pointer(&mut sim, &mut ctrl, None, &mouse, &keys, &ptr);
                }
                continue;
            }
            if !want_pan && !want_order {
                continue;
            }
        }
        let (wx, wz) = layout.uv_to_world(u, v);
        // Milestone 41: Alt + left-drag sketches a telestrator arrow instead of panning.
        let color = telestrator_color(sim.local_player_id);
        if let Some(tele) = tele.as_deref_mut()
            && telestrator_drag(tele, &mouse, &keys, color, wx, wz)
        {
            ctrl.ui_pointer_busy = true;
            ctrl.map_drag = None;
            continue;
        }
        if tactical {
            let cam = cam_q.single_mut().ok().map(Mut::into_inner);
            if let Some(cue) =
                drive_map_pointer(&mut sim, &mut ctrl, cam, &mouse, &keys, &mm.tactical_pointer(u, v))
            {
                sfx.write(cue);
            }
            continue;
        }
        if want_pan {
            // A click goes there at once; a drag is followed smoothly by `update_rts_camera`.
            if ctrl.map_pan.is_none()
                && let Ok(mut cam) = cam_q.single_mut()
            {
                aim_camera_at_ground(&mut cam, &sim.world, wx, wz);
            }
            pan_on_map(&mut ctrl, (wx, wz));
        }
        if want_order {
            // The cursor is on this plate. Mark it busy before the order so
            // `handle_player_rts_input` (later in the same chain) does not also
            // turn the click into a world move.
            ctrl.ui_pointer_busy = true;
            let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
            let (gx, gz) = layout.uv_to_ground(u, v);
            if let Some(cue) = issue_minimap_right_click(&mut sim, &mut ctrl, (gx, gz), shift, PointSnap::CORNER) {
                sfx.write(cue);
            }
        }
    }
}

/// The mouse on the second monitor's map ([`crate::second_monitor_window`]). It gives orders like
/// the overlay's ([`crate::tactical_map_orders`]), but a left drag moves the camera there: the
/// window is a look-out beside the battlefield, not a map laid over it.
#[allow(clippy::too_many_arguments)]
pub fn handle_second_monitor_tacmap(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    ui_scale: Res<UiScale>,
    mm: Res<MinimapState>,
    second: Res<SecondMap>,
    mut sim: ResMut<SimResource>,
    mut ctrl: ResMut<PlayerControlState>,
    mut cam_q: Query<&mut RtsCamera>,
    windows: Query<&Window, With<SecondMonitorTacMapWindow>>,
    image: Query<(&ComputedNode, &UiGlobalTransform), With<SecondMonitorTacMapImage>>,
    mut sfx: MessageWriter<GameSfx>,
    mut tele: Option<ResMut<TelestratorState>>,
) {
    let Some(win) = windows.single().ok().filter(|_| second.live) else {
        return;
    };
    if mouse.just_released(MouseButton::Left)
        && let Some(tele) = tele.as_deref_mut()
    {
        tele.finish();
    }
    let Some(cursor) = win.cursor_position() else {
        return;
    };
    // Nothing is under the cursor until the window's first layout.
    let uv = image
        .single()
        .ok()
        .filter(|(computed, _)| computed.size().x > 1.0 && computed.size().y > 1.0)
        .and_then(|(computed, gtf)| {
            // Physical center/size of the image node. Reject hits on the header.
            let physical = win.physical_cursor_position();
            node_cursor_uv(cursor, win.scale_factor(), ui_scale.0, physical, computed, gtf, None)
        })
        .map(|uv| mm.tactical_uv(uv))
        .filter(|(u, v)| (0.0..=1.0).contains(u) && (0.0..=1.0).contains(v));
    let Some((u, v)) = uv else {
        return;
    };
    let (wx, wz) = mm.tactical.layout.uv_to_world(u, v);
    let color = telestrator_color(sim.local_player_id);
    let drawing =
        tele.as_deref_mut().is_some_and(|tele| telestrator_drag(tele, &mouse, &keys, color, wx, wz));
    if drawing {
        // The stroke owns the left button: no camera pan while sketching.
        ctrl.map_drag = None;
        return;
    }
    let cam = cam_q.single_mut().ok().map(Mut::into_inner);
    let ptr = MapPointer { left_looks: true, ..mm.tactical_pointer(u, v) };
    if let Some(cue) = drive_map_pointer(&mut sim, &mut ctrl, cam, &mouse, &keys, &ptr) {
        sfx.write(cue);
    }
}

fn record_combat_flashes(flashes: &mut Vec<CombatFlash>, world: &SimWorld) {
    let now = world.tick;
    flashes.retain(|f| now.saturating_sub(f.tick) <= COMBAT_FLASH_TICKS);
    for shot in &world.last_shots {
        let x = (shot.from.0 + shot.to.0) * 0.5;
        let z = (shot.from.1 + shot.to.1) * 0.5;
        upsert_flash(flashes, now, x, z, 0, Some(shot.team));
    }
    for ex in &world.explosions {
        upsert_flash(flashes, now, ex.x, ex.z, 1, None);
    }
    if flashes.len() > 80 {
        let drop = flashes.len() - 80;
        flashes.drain(0..drop);
    }
}

fn upsert_flash(
    flashes: &mut Vec<CombatFlash>,
    now: u64,
    x: f32,
    z: f32,
    kind: u8,
    team: Option<u8>,
) {
    if let Some(prev) = flashes.iter_mut().find(|f| {
        f.kind == kind
            && (f.x - x).hypot(f.z - z) < 8.0
            && now.saturating_sub(f.tick) <= COMBAT_FLASH_TICKS
    }) {
        prev.x = prev.x * 0.7 + x * 0.3;
        prev.z = prev.z * 0.7 + z * 0.3;
        if now.saturating_sub(prev.tick) >= 8 {
            prev.tick = now;
        }
        if team.is_some() {
            prev.team = team;
        }
    } else if flashes.len() < 80 {
        flashes.push(CombatFlash {
            x,
            z,
            tick: now,
            kind,
            team,
        });
    }
}

fn combat_flash_visible(
    viewer: Option<u8>,
    flash: &CombatFlash,
    world: &SimWorld,
    visible: &HashSet<u32>,
) -> bool {
    let Some(team) = viewer else {
        return true;
    };
    if flash.team == Some(team) {
        return true;
    }
    let reach = if flash.kind == 1 { 26.0 } else { 18.0 };
    let reach2 = reach * reach;
    world.squads.values().any(|sq| {
        visible.contains(&sq.id)
            && (sq.x - flash.x) * (sq.x - flash.x) + (sq.z - flash.z) * (sq.z - flash.z) <= reach2
    })
}

/// Farthest the camera frame reaches, in camera distances: near the horizon a corner of the
/// view would lie kilometres off the map.
const CAMERA_FRAME_REACH: f32 = 4.0;

/// The ground the camera sees, as retail outlines it on the minimap: the four corners of the
/// view (near left, near right, far right, far left) cast onto the ground at the focus.
/// `aspect` is the window's width over its height. M86: this was a rule of thumb that
/// outlined about a third of the ground on screen.
fn camera_view_trapezoid(cam: &RtsCamera, aspect: f32) -> [(f32, f32); 4] {
    let (sin_yaw, cos_yaw) = cam.yaw.sin_cos();
    let (sin_pitch, cos_pitch) = cam.pitch.sin_cos();
    let d = cam.distance.max(1.0);
    let half_v = (crate::camera::CAMERA_VFOV_DEG.to_radians() * 0.5).tan();
    let half_h = half_v * aspect;
    // Distances on the ground along the view, from the point under the eye.
    let height = d * sin_pitch;
    let back = d * cos_pitch;
    let corner = |sx: f32, sy: f32| {
        let along = cos_pitch + sin_pitch * sy * half_v;
        let down = sin_pitch - cos_pitch * sy * half_v;
        // Rays at or above the horizon meet no ground: cut them at the reach.
        let reach = d * CAMERA_FRAME_REACH;
        let t = if down > 1.0e-3 { (height / down).min(reach) } else { reach };
        let forward = (along * t).min(reach) - back;
        let side = sx * half_h * t;
        (
            cam.focus.x - sin_yaw * forward + cos_yaw * side,
            cam.focus.z - cos_yaw * forward - sin_yaw * side,
        )
    };
    [corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]
}

/// An RGBA8 square texture being drawn.
struct Canvas<'a> {
    buf: &'a mut [u8],
    size: usize,
}

impl Canvas<'_> {
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        (x >= 0 && y >= 0 && (x as usize) < self.size && (y as usize) < self.size)
            .then(|| (y as usize * self.size + x as usize) * 4)
    }

    fn put(&mut self, x: i32, y: i32, rgb: [u8; 3]) {
        if let Some(i) = self.index(x, y) {
            self.buf[i..i + 3].copy_from_slice(&rgb);
        }
    }

    fn shade(&mut self, x: i32, y: i32) {
        if let Some(i) = self.index(x, y) {
            for c in 0..3 {
                self.buf[i + c] = (self.buf[i + c] as f32 * 0.38) as u8;
            }
        }
    }

    fn blend(&mut self, x: i32, y: i32, rgb: [u8; 3], alpha: f32) {
        if let Some(i) = self.index(x, y) {
            blend_at(self.buf, i, rgb, alpha);
        }
    }
}

fn blend_at(buf: &mut [u8], i: usize, rgb: [u8; 3], alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    for c in 0..3 {
        let mixed = buf[i + c] as f32 * (1.0 - a) + rgb[c] as f32 * a;
        buf[i + c] = mixed.round().clamp(0.0, 255.0) as u8;
    }
}

fn draw_trapezoid(c: &mut Canvas, pts: [(f32, f32); 4], k: f32) {
    let cx = (pts[0].0 + pts[1].0 + pts[2].0 + pts[3].0) * 0.25;
    let cy = (pts[0].1 + pts[1].1 + pts[2].1 + pts[3].1) * 0.25;
    let width = (2.0 * k).round().max(2.0) as i32;
    let mut shadow = [(0.0f32, 0.0f32); 4];
    for i in 0..4 {
        let dx = cx - pts[i].0;
        let dy = cy - pts[i].1;
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        shadow[i] = (
            pts[i].0 + dx / len * (width as f32 - 0.2),
            pts[i].1 + dy / len * (width as f32 - 0.2),
        );
    }
    for i in 0..4 {
        stroke_line(c, shadow[i], shadow[(i + 1) % 4], None);
    }
    let white = [248u8, 250, 255];
    for i in 0..4 {
        let a = pts[i];
        let b = pts[(i + 1) % 4];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        let ox = -dy / len;
        let oy = dx / len;
        for w in 0..width {
            let o = w as f32;
            stroke_line(
                c,
                (a.0 + ox * o, a.1 + oy * o),
                (b.0 + ox * o, b.1 + oy * o),
                Some(white),
            );
        }
    }
}

fn stroke_line(c: &mut Canvas, a: (f32, f32), b: (f32, f32), rgb: Option<[u8; 3]>) {
    let mut x0 = a.0.round() as i32;
    let mut y0 = a.1.round() as i32;
    let x1 = b.0.round() as i32;
    let y1 = b.1.round() as i32;
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        match rgb {
            Some(col) => c.put(x0, y0, col),
            None => c.shade(x0, y0),
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = err * 2;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

fn draw_combat_flash(c: &mut Canvas, cx: i32, cy: i32, age: f32, explosion: bool, k: f32) {
    let t = (age / COMBAT_FLASH_TICKS as f32).clamp(0.0, 1.0);
    let radius = k * if explosion {
        3.4 + t * 8.5
    } else {
        2.3 + t * 6.4
    };
    let ring_w = 1.2 * k;
    let alpha = (1.0 - t) * if explosion { 0.95 } else { 0.82 };
    let hot = (1.0 - t * 1.35).clamp(0.0, 1.0);
    let r_max = (radius + 1.8 * k).ceil() as i32;
    let core_r = (1.5 + hot * 1.6) * k;
    for dy in -r_max..=r_max {
        for dx in -r_max..=r_max {
            let dist = ((dx * dx + dy * dy) as f32).sqrt();
            let ring = (1.0 - (dist - radius).abs() / ring_w).clamp(0.0, 1.0);
            if ring > 0.0 {
                let col = if hot > 0.55 {
                    [255, 236, 214]
                } else {
                    [255, 146, 32]
                };
                c.blend(cx + dx, cy + dy, col, alpha * ring);
            }
            if hot > 0.0 && dist <= core_r {
                let core = (1.0 - dist / core_r).clamp(0.0, 1.0);
                c.blend(cx + dx, cy + dy, [255, 250, 242], alpha * hot * core);
            }
        }
    }
}

/// Cut the bezel's circle out of an opaque frame.
fn apply_circular_mask(buf: &mut [u8], size: usize) {
    let scale = size as f32 / MINIMAP_UNITS as f32;
    let center = size as f32 * 0.5;
    let radius = MINIMAP_CIRCLE_R * scale;
    let feather = MINIMAP_CIRCLE_FEATHER * scale;
    for (py, row) in buf.chunks_exact_mut(size * 4).enumerate() {
        let dy = py as f32 + 0.5 - center;
        // Half of what a circle covers of this row. Most texels are clearly out or in.
        let half = |r: f32| (r * r - dy * dy).max(0.0).sqrt();
        let out = (center - half(radius) - 0.5).max(0.0) as usize;
        let inside = ((center - half(radius - feather) + 0.5).ceil() as usize).min(size / 2);
        row[..out * 4].fill(0);
        row[(size - out) * 4..].fill(0);
        for px in (out..inside).chain(size - inside..size - out) {
            let dx = px as f32 + 0.5 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            let texel = &mut row[px * 4..px * 4 + 4];
            if dist >= radius {
                texel.fill(0);
            } else if dist > radius - feather {
                texel[3] = (((radius - dist) / feather).clamp(0.0, 1.0) * 255.0) as u8;
            }
        }
    }
}

fn draw_disc(c: &mut Canvas, cx: i32, cy: i32, r: i32, rgb: [u8; 3]) {
    let r2 = r * r;
    for dy in -r..=r {
        for dx in -r..=r {
            if dx * dx + dy * dy <= r2 {
                c.put(cx + dx, cy + dy, rgb);
            }
        }
    }
}

/// Dark edge under the capture circle.
const CAPTURE_EDGE_RGB: [u8; 3] = [8, 8, 10];
const CONTESTED_RGB: [u8; 3] = [255, 214, 40];

/// What the capture circle of one point shows.
#[derive(Clone, Copy, Debug, Default)]
struct CaptureLook {
    owner: Option<u8>,
    cap_team: Option<u8>,
    contested: bool,
    progress: f32,
    blink_on: bool,
    /// Whose side the colours are seen from.
    friendly_team: u8,
    /// Where up is on the picture: there the arc begins.
    upright: f32,
}

/// The colour of a point's icon, its shape says what it yields: `ours` is whether the viewer's
/// side holds it, `None` for a neutral one. Blue is always the viewer's, on either team.
fn point_rgb(ours: Option<bool>) -> [u8; 3] {
    match ours {
        Some(ours) => accessibility::side_rgb(ours).unwrap_or(if ours { [56, 152, 255] } else { [240, 60, 50] }),
        None => [240, 243, 247],
    }
}

fn capture_team_rgb(ours: Option<bool>) -> [u8; 3] {
    match ours {
        Some(ours) => accessibility::side_rgb(ours).unwrap_or(if ours { [70, 170, 255] } else { [255, 80, 70] }),
        None => CONTESTED_RGB,
    }
}

/// The ring round a point that is being taken: a thin dark track, and on it a solid arc in the
/// capturing team's colour for the progress made (yellow and blinking while it is fought over).
/// A point at rest has none: its icon says it all.
fn draw_capture_circle(c: &mut Canvas, cx: i32, cy: i32, r: i32, line: i32, look: CaptureLook) {
    if r <= 1 || (look.cap_team.is_none() && !look.contested) {
        return;
    }
    let ring_out = r as f32 + 0.5;
    let ring_in = (r - line.max(1)) as f32 - 0.5;
    let (edge_out, edge_in) = (ring_out + 1.0, (ring_in - 1.0).max(0.0));
    let ours = |team: Option<u8>| team.map(|team| team == look.friendly_team);
    // M35: the arc is the owner's hold while the point is owned (a decap drains the
    // owner's colour toward neutral); only a neutral point's arc takes the capper's colour.
    let arc_rgb = if look.contested {
        CONTESTED_RGB
    } else {
        capture_team_rgb(ours(look.owner.or(look.cap_team)))
    };
    let sweep = look.progress.clamp(0.0, 1.0) * std::f32::consts::TAU;
    let span = edge_out.ceil() as i32;
    for dy in -span..=span {
        for dx in -span..=span {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if d > edge_out || d < edge_in {
                continue;
            }
            let (x, y) = (cx + dx, cy + dy);
            if d > ring_out || d < ring_in {
                c.blend(x, y, CAPTURE_EDGE_RGB, 0.6);
                continue;
            }
            // Clockwise from the top.
            let mut ang = (dx as f32).atan2(-(dy as f32));
            if look.upright != 0.0 {
                ang = (ang - look.upright).rem_euclid(std::f32::consts::TAU);
            } else if ang < 0.0 {
                ang += std::f32::consts::TAU;
            }
            if ang <= sweep && (look.blink_on || !look.contested) {
                c.put(x, y, arc_rgb);
            } else {
                c.blend(x, y, CAPTURE_EDGE_RGB, 0.6);
                // A fight that starts before any progress shows as well.
                if look.contested {
                    c.blend(x, y, arc_rgb, 0.45);
                }
            }
        }
    }
}

fn draw_ring(c: &mut Canvas, cx: i32, cy: i32, r: i32, thickness: i32, rgb: [u8; 3]) {
    if r <= 0 {
        return;
    }
    let outer = r * r;
    let inner_r = (r - thickness.max(1)).max(0);
    let inner = inner_r * inner_r;
    for dy in -r..=r {
        for dx in -r..=r {
            let d2 = dx * dx + dy * dy;
            if d2 <= outer && d2 > inner {
                c.put(cx + dx, cy + dy, rgb);
            }
        }
    }
}

fn draw_rect(c: &mut Canvas, x0: i32, y0: i32, x1: i32, y1: i32, rgb: [u8; 3]) {
    for y in y0..=y1 {
        for x in x0..=x1 {
            c.put(x, y, rgb);
        }
    }
}

/// A rectangle from `lo` to `hi`, both of them included and counted from the texel `at`, turned
/// about it by `turn` (rad, clockwise).
fn draw_rect_about(c: &mut Canvas, at: (i32, i32), lo: (i32, i32), hi: (i32, i32), turn: f32, rgb: [u8; 3]) {
    if turn == 0.0 {
        return draw_rect(c, at.0 + lo.0, at.1 + lo.1, at.0 + hi.0, at.1 + hi.1, rgb);
    }
    let middle = ((lo.0 + hi.0) as f32 * 0.5, (lo.1 + hi.1) as f32 * 0.5);
    let half = ((hi.0 - lo.0 + 1) as f32 * 0.5, (hi.1 - lo.1 + 1) as f32 * 0.5);
    let (mx, my) = turned(middle, turn);
    let reach = half.0.hypot(half.1).ceil() as i32 + 1;
    let (ox, oy) = (mx.round() as i32, my.round() as i32);
    for y in oy - reach..=oy + reach {
        for x in ox - reach..=ox + reach {
            let (dx, dy) = turned((x as f32 - mx, y as f32 - my), -turn);
            let cover = (half.0 + 0.5 - dx.abs()).clamp(0.0, 1.0) * (half.1 + 0.5 - dy.abs()).clamp(0.0, 1.0);
            if cover > 0.0 {
                c.blend(at.0 + x, at.1 + y, rgb, cover);
            }
        }
    }
}

fn draw_diamond(c: &mut Canvas, cx: i32, cy: i32, r: i32, rgb: [u8; 3]) {
    for dy in -r..=r {
        let span = r - dy.abs();
        for dx in -span..=span {
            c.put(cx + dx, cy + dy, rgb);
        }
    }
}

fn point_in_poly(x: f32, y: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > y) != (yj > y) {
            let x_at = (xj - xi) * (y - yi) / (yj - yi) + xi;
            if x < x_at {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// World-space snap from a minimap click onto a capture point. The plate is small
/// and the VP / fuel / munitions icons sit wider than a 20 m disc, so 26 m is what
/// still lands on the flag the cursor was aimed at.
const MINIMAP_POINT_SNAP_M: f32 = 26.0;
/// The same on the tactical map and the second monitor's.
const TACTICAL_POINT_SNAP_M: f32 = 6.0;
/// Same spacing `input.rs` uses when several squads share one move click.
const MINIMAP_FORMATION_SPACING_M: f32 = 5.0;

/// How near a right click has to come to a capture point to mean it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointSnap {
    /// At least this many metres.
    pub(crate) metres: f32,
    /// Metres that one unit of a drawn icon covers: anywhere on the icon counts too.
    pub(crate) icon_unit: f32,
}

impl PointSnap {
    /// The corner minimap is too small for more than a rough aim.
    const CORNER: Self = Self { metres: MINIMAP_POINT_SNAP_M, icon_unit: 0.0 };

    /// On the tactical maps the ground beside a flag can be hit on purpose.
    fn on_icons(layout: &MapLayout) -> Self {
        Self { metres: TACTICAL_POINT_SNAP_M, icon_unit: layout.icon_scale() / layout.scale.max(1e-3) }
    }

    pub(crate) fn reach(self, kind: PointKind) -> f32 {
        self.metres.max(point_reach(kind) * self.icon_unit)
    }
}

struct MinimapPoint {
    id: PointId,
    x: f32,
    z: f32,
    /// How near a click has to come, in metres.
    snap: f32,
    owner_team: Option<u8>,
}

struct MinimapClickOrders {
    commands: Vec<SimCommand>,
    anchor_x: f32,
    anchor_z: f32,
    captures: bool,
}

fn local_player_team(sim: &SimResource) -> u8 {
    sim.world
        .players
        .get(sim.local_player_id as usize)
        .map(|p| p.team)
        .unwrap_or(0)
}

fn nearest_minimap_point(points: &[MinimapPoint], wx: f32, wz: f32) -> Option<&MinimapPoint> {
    let mut best: Option<(f32, PointId, usize)> = None;
    for (i, pt) in points.iter().enumerate() {
        let dx = pt.x - wx;
        let dz = pt.z - wz;
        let d2 = dx * dx + dz * dz;
        if d2 > pt.snap * pt.snap {
            continue;
        }
        let key = (d2, pt.id);
        if best.map(|(bd, bid, _)| key < (bd, bid)).unwrap_or(true) {
            best = Some((d2, pt.id, i));
        }
    }
    best.map(|(_, _, i)| &points[i])
}

/// Foot squads capture. Vehicles cannot, matching the sim's capture step.
fn can_capture_from_minimap(role: SquadRole) -> bool {
    !role.is_vehicle()
}

fn formation_move(
    squad_id: SquadId,
    anchor_x: f32,
    anchor_z: f32,
    index: usize,
    count: usize,
) -> SimCommand {
    let offset = (index as f32 - (count as f32 - 1.0) * 0.5) * MINIMAP_FORMATION_SPACING_M;
    SimCommand::Move {
        squad_id,
        x: anchor_x + offset,
        z: anchor_z,
        facing: None,
    }
}

/// Right-click on the minimap or tacmap.
///
/// A click within the snap ([`PointSnap`]) of a neutral or enemy point captures with
/// every selected squad that can cap, and moves vehicles onto the flag. An owned
/// point, or open ground, is a formation move with the same 5 m spread as a world click.
/// `shift` wraps each order in [`SimCommand::Queued`], matching a world Shift+click.
fn minimap_right_click_orders(
    squads: &[(SquadId, SquadRole)],
    points: &[MinimapPoint],
    player_team: u8,
    wx: f32,
    wz: f32,
    shift: bool,
) -> MinimapClickOrders {
    let mut squads = squads.to_vec();
    squads.sort_by_key(|s| s.0);
    squads.dedup_by_key(|s| s.0);

    let near = nearest_minimap_point(points, wx, wz);
    let owned_by_us = near.is_some_and(|pt| pt.owner_team == Some(player_team));
    let (anchor_x, anchor_z) = near.map(|pt| (pt.x, pt.z)).unwrap_or((wx, wz));
    let capture_here = near.is_some() && !owned_by_us;

    let mut commands = Vec::with_capacity(squads.len());
    let movers: Vec<SquadId> = if capture_here {
        let point_id = near.expect("capture_here implies a point").id;
        let mut move_ids = Vec::new();
        for &(sid, role) in &squads {
            if can_capture_from_minimap(role) {
                commands.push(SimCommand::Capture {
                    squad_id: sid,
                    point_id,
                });
            } else {
                move_ids.push(sid);
            }
        }
        move_ids
    } else {
        squads.iter().map(|squad| squad.0).collect()
    };
    let count = movers.len();
    for (i, sid) in movers.into_iter().enumerate() {
        commands.push(formation_move(sid, anchor_x, anchor_z, i, count));
    }
    let captures = commands
        .iter()
        .any(|cmd| matches!(cmd, SimCommand::Capture { .. }));
    if shift {
        commands = commands
            .into_iter()
            .map(|cmd| crate::input::queue_shift_order(true, cmd))
            .collect();
    }
    MinimapClickOrders {
        commands,
        anchor_x,
        anchor_z,
        captures,
    }
}

/// BUG-166: pull every move target (plain or Shift-queued) through `clamp`, so no
/// minimap order lands outside the playable map.
fn clamp_move_targets(
    cmds: Vec<SimCommand>,
    clamp: impl Fn(f32, f32) -> (f32, f32) + Copy,
) -> Vec<SimCommand> {
    fn one(cmd: SimCommand, clamp: impl Fn(f32, f32) -> (f32, f32) + Copy) -> SimCommand {
        match cmd {
            SimCommand::Move { squad_id, x, z, facing } => {
                let (x, z) = clamp(x, z);
                SimCommand::Move { squad_id, x, z, facing }
            }
            SimCommand::QueueOrder {
                squad_id,
                order: poz2_sim::protocol::QueuedOrder::Move { x, z, facing },
            } => {
                let (x, z) = clamp(x, z);
                SimCommand::QueueOrder {
                    squad_id,
                    order: poz2_sim::protocol::QueuedOrder::Move { x, z, facing },
                }
            }
            SimCommand::Queued(inner) => SimCommand::Queued(Box::new(one(*inner, clamp))),
            other => other,
        }
    }
    cmds.into_iter().map(|c| one(c, clamp)).collect()
}

/// The rally order a minimap right click at world `(wx, wz)` sends: only a friendly
/// production building is selected (Milestone 35). The point is pulled inside the map.
fn minimap_rally_order(
    world: &SimWorld,
    pid: poz2_sim::PlayerId,
    ctrl: &PlayerControlState,
    wx: f32,
    wz: f32,
) -> Option<SimCommand> {
    let (x, z) = crate::input::clamp_order_target(world, wx, wz);
    crate::input::building_rally_command(
        world,
        pid,
        ctrl.selected_building,
        !ctrl.selected.is_empty(),
        x,
        z,
    )
}

/// A minimap or tactical-map right click: orders for the selected squads, or with only a
/// friendly production building selected (M35, JD: "base structures should allow for a
/// rally point"), that building's rally point. Returns the feedback sound to play; past the edge
/// of the playable map nothing is ordered (#33).
pub(crate) fn issue_minimap_right_click(
    sim: &mut SimResource,
    ctrl: &mut PlayerControlState,
    (wx, wz): (f32, f32),
    shift: bool,
    snap: PointSnap,
) -> Option<GameSfx> {
    if !crate::input::inside_playable(&sim.world, wx, wz) {
        return None;
    }
    if ctrl.selected.is_empty() {
        let cmd = minimap_rally_order(&sim.world, sim.local_player_id, ctrl, wx, wz)?;
        ctrl.human_playing_team0 = true;
        ctrl.order_ping = crate::input::building_rally_target(&cmd).map(|(x, z)| (x, z, 1.0, true));
        sim.issue_player_commands(&[cmd]);
        return Some(GameSfx::MapPing);
    }
    let squads: Vec<(SquadId, SquadRole)> = ctrl
        .selected
        .iter()
        .filter_map(|id| sim.world.squads.get(id).map(|sq| (sq.id, sq.role)))
        .collect();
    if squads.is_empty() {
        return None;
    }
    let points: Vec<MinimapPoint> = sim
        .world
        .points
        .iter()
        .map(|pt| MinimapPoint {
            id: pt.id,
            x: pt.x,
            z: pt.z,
            snap: snap.reach(pt.kind),
            owner_team: pt.owner_team,
        })
        .collect();
    let mut orders =
        minimap_right_click_orders(&squads, &points, local_player_team(sim), wx, wz, shift);
    // BUG-166: the 5 m formation spread of a click at the map edge never sends a squad off
    // the playable map.
    orders.commands = clamp_move_targets(orders.commands, |x, z| {
        crate::input::clamp_order_target(&sim.world, x, z)
    });
    if orders.commands.is_empty() {
        return None;
    }
    ctrl.human_playing_team0 = true;
    ctrl.order_ping = Some((orders.anchor_x, orders.anchor_z, 0.9, orders.captures));
    sim.issue_player_commands(&orders.commands);
    None
}

/// Where the view ray through `focus` meets the ground plane `y = ground_y`.
/// The eye sits along `dir = (sin(yaw) cos(pitch), sin(pitch), cos(yaw) cos(pitch))` from focus.
/// A focus left up in the air misses the clicked ground point by several meters.
#[cfg(test)]
fn screen_center_ground_xz(
    focus_x: f32,
    focus_y: f32,
    focus_z: f32,
    yaw: f32,
    pitch: f32,
    ground_y: f32,
) -> (f32, f32) {
    let dir_y = pitch.sin();
    if dir_y.abs() < 1.0e-4 {
        return (focus_x, focus_z);
    }
    let k = (ground_y - focus_y) / dir_y;
    (
        focus_x + k * yaw.sin() * pitch.cos(),
        focus_z + k * yaw.cos() * pitch.cos(),
    )
}

pub(crate) fn aim_camera_at_ground(cam: &mut RtsCamera, world: &SimWorld, wx: f32, wz: f32) {
    cam.focus.x = wx;
    cam.focus.z = wz;
    cam.focus.y = world.surface_at(wx, wz);
}

/// The camera is dragged on a map: whatever else was moving it, or was being dragged, stops.
pub(crate) fn pan_on_map(ctrl: &mut PlayerControlState, to: (f32, f32)) {
    ctrl.map_pan = Some(to);
    ctrl.camera_glide = None;
    ctrl.drag_start = None;
    ctrl.drag_current = None;
}

/// Cursor position inside a rect whose origin is the top-left. Unclamped.
fn cursor_uv_in_node(cursor: Vec2, center: Vec2, size: Vec2) -> Option<(f32, f32)> {
    if size.x <= 1.0 || size.y <= 1.0 {
        return None;
    }
    let top_left = center - size * 0.5;
    Some((
        (cursor.x - top_left.x) / size.x,
        (cursor.y - top_left.y) / size.y,
    ))
}

/// Cursor UV across the node's content box (inside border and padding), where the minimap
/// texture is actually drawn. `(0, 0)` is the top-left of that box.
///
/// Bevy puts a UI node's `UiGlobalTransform` translation at its center and reports
/// `ComputedNode::size` in physical pixels. Layout scale is `window.scale_factor * UiScale`,
/// so a raised HUD scale is already inside that rect. `Window::cursor_position` is logical
/// (physical / window scale only). Multiplying the cursor by `UiScale` again misses.
/// `RelativeCursorPosition` is already in that physical center/size space.
fn node_cursor_uv(
    logical_cursor: Vec2,
    scale_factor: f32,
    ui_scale: f32,
    physical_cursor: Option<Vec2>,
    computed: &ComputedNode,
    global: &UiGlobalTransform,
    relative: Option<&RelativeCursorPosition>,
) -> Option<(f32, f32)> {
    let size = computed.size();
    if size.x <= 1.0 || size.y <= 1.0 || !ui_scale.is_finite() || ui_scale <= 0.0 {
        return None;
    }
    let (u, v) = if let Some(norm) = relative.and_then(crate::engine_helpers::cursor_share) {
        (norm.x, norm.y)
    } else {
        cursor_uv_in_physical_node(
            logical_cursor,
            scale_factor,
            physical_cursor,
            global.translation,
            size,
        )?
    };
    let inset = computed.content_inset();
    let content_w = (size.x - inset.min_inset.x - inset.max_inset.x).max(1.0);
    let content_h = (size.y - inset.min_inset.y - inset.max_inset.y).max(1.0);
    Some((
        (u * size.x - inset.min_inset.x) / content_w,
        (v * size.y - inset.min_inset.y) / content_h,
    ))
}

/// Cursor UV in a node whose center and size are physical pixels.
/// `physical_cursor`, when absent, is `logical_cursor * window_scale` — not times `UiScale`.
fn cursor_uv_in_physical_node(
    logical_cursor: Vec2,
    window_scale: f32,
    physical_cursor: Option<Vec2>,
    node_center: Vec2,
    node_size: Vec2,
) -> Option<(f32, f32)> {
    if node_size.x <= 1.0 || node_size.y <= 1.0 {
        return None;
    }
    let cursor = physical_cursor.unwrap_or(logical_cursor * window_scale.max(f32::EPSILON));
    cursor_uv_in_node(cursor, node_center, node_size)
}

fn minimap_cursor_uv(
    logical_cursor: Vec2,
    scale_factor: f32,
    ui_scale: f32,
    physical_cursor: Option<Vec2>,
    computed: &ComputedNode,
    global: &UiGlobalTransform,
    relative: Option<&RelativeCursorPosition>,
) -> Option<(f32, f32)> {
    let (u, v) = node_cursor_uv(
        logical_cursor,
        scale_factor,
        ui_scale,
        physical_cursor,
        computed,
        global,
        relative,
    )?;
    Some((u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)))
}

/// Rounded sector shapes for one canvas, built once per map and layout.
#[derive(Default)]
struct TerritoryLayer {
    /// Dominant sector per texel after smoothing: the rounded partition. `0` = no
    /// territory cell or outside the playable rect.
    sectors: Vec<u8>,
    /// Runner-up sector across the nearest border; equal to `sectors` inside a sector.
    far: Vec<u8>,
    /// Texels from the texel centre to the rounded border contour (`INFINITY` inside).
    edge_px: Vec<f32>,
    /// Distinct sector ids on this canvas, ascending.
    present: Vec<u8>,
    /// Texels under a border line or its halo. Each side of a boundary is coloured by
    /// its own sector, so a front line reads two-tone (blue on our side, red on theirs).
    edges: Vec<BorderTexel>,
}

/// One texel of a border line, with its anti-aliased coverage.
#[derive(Clone, Copy, Debug)]
struct BorderTexel {
    i: u32,
    near: u8,
    far: u8,
    /// Share of the texel on the `near` side, `0.5..=1`.
    share: f32,
    /// Coverage of the solid line.
    line: f32,
    /// Coverage of the line plus its one-texel dark halo.
    halo: f32,
}

/// Half-width of the border line in texels: 2 on the tactical map, and on the bezel about the
/// same width on screen whatever its texture.
fn border_band(layout: &MapLayout) -> f32 {
    if layout.tactical { 2.0 } else { (layout.size as f32 / MINIMAP_UNITS as f32 * 0.7).max(1.0) }
}

/// Smooth the 2 m `TRTY` grid onto this canvas ([`crate::fog::smooth_sectors`]) and
/// list the texels its anti-aliased border lines and halos cover.
fn build_territory_layer(grid: Option<&TerritoryGrid>, layout: &MapLayout) -> TerritoryLayer {
    let Some(grid) = grid else {
        return TerritoryLayer::default();
    };
    let n = layout.size;
    let band = border_band(layout);
    // Line, halo and the anti-aliasing ramp must all sit inside the kernel's reach.
    let box_m = crate::fog::sector_box_for(band + 2.0, layout.scale);
    let smooth = crate::fog::smooth_sectors(grid, layout.pw, layout.ph, n, n, box_m, |px, py| {
        let (wx, wz) = layout.px_to_world(px as f32 + 0.5, py as f32 + 0.5);
        layout.in_playable(wx, wz).then_some((wx, wz))
    });
    if smooth.near.len() != n * n {
        return TerritoryLayer::default();
    }
    let present = smooth.present();
    let edge_px: Vec<f32> = smooth.edge_m.iter().map(|e| e * layout.scale).collect();
    let mut edges = Vec::new();
    for (i, &e) in edge_px.iter().enumerate() {
        let (near, far) = (smooth.near[i], smooth.far[i]);
        if near == far {
            continue;
        }
        let halo = crate::fog::line_cover(e, band + 1.0);
        if halo <= 0.0 {
            continue;
        }
        edges.push(BorderTexel {
            i: i as u32,
            near,
            far,
            share: crate::fog::near_share(e),
            line: crate::fog::line_cover(e, band),
            halo,
        });
    }
    TerritoryLayer {
        sectors: smooth.near,
        far: smooth.far,
        edge_px,
        present,
        edges,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SectorStyle {
    owner: Option<u8>,
    /// Connected to its owner's HQ through owned sectors. Meaningless when unowned.
    supplied: bool,
    cap_team: Option<u8>,
    contested: bool,
}

impl SectorStyle {
    fn capturing(&self) -> bool {
        self.contested || self.cap_team.is_some()
    }
}

/// How a sector reads to the local player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SectorTone {
    Neutral,
    Friendly,
    Enemy,
    /// Owned by us but not connected to our HQ.
    FriendlyCutoff,
    /// Owned by them but not connected to their HQ.
    EnemyCutoff,
}

impl SectorTone {
    fn of(style: SectorStyle, friendly_team: u8) -> Self {
        match style.owner {
            None => Self::Neutral,
            Some(t) if t == friendly_team => {
                if style.supplied {
                    Self::Friendly
                } else {
                    Self::FriendlyCutoff
                }
            }
            Some(_) => {
                if style.supplied {
                    Self::Enemy
                } else {
                    Self::EnemyCutoff
                }
            }
        }
    }

    fn is_cutoff(self) -> bool {
        matches!(self, Self::FriendlyCutoff | Self::EnemyCutoff)
    }
}

/// Owner, supply and capture state of every sector on the canvases, from the sim, as
/// `viewer` knows it (M87: a capture under the fog of war does not make its sector blink).
fn sector_styles(world: &SimWorld, present: &[u8], viewer: Option<u8>) -> [SectorStyle; 256] {
    let mut style = [SectorStyle::default(); 256];
    for pt in &world.points {
        let pt = &crate::capture_visibility::point_as_seen(world, pt, viewer);
        let id = pt.sector_id as usize;
        if id == 0 {
            continue;
        }
        if pt.contested {
            style[id].contested = true;
        }
        if pt.capturing_team.is_some() {
            // M35: the sector blinks in the colour of the meter that moves, the owner's
            // while it is decapped, the capper's only once the point is neutral.
            style[id].cap_team = pt.owner_team.or(pt.capturing_team);
        }
    }
    let mut done = [false; 256];
    for &sec in present {
        if sec == 0 || done[sec as usize] {
            continue;
        }
        done[sec as usize] = true;
        let owner = world.sector_owner(sec);
        style[sec as usize].owner = owner;
        style[sec as usize].supplied =
            owner.is_some_and(|team| world.is_sector_supplied(team, sec));
    }
    style
}

/// Everything the cached territory plate depends on.
fn plate_key(
    styles: &[SectorStyle; 256],
    present: &[u8],
    friendly_team: u8,
    blink: bool,
) -> Vec<u8> {
    let mut key = Vec::with_capacity(2 + present.len() * 5);
    key.push(friendly_team);
    key.push(blink as u8);
    key.push(accessibility::palette() as u8);
    for &s in present {
        let st = styles[s as usize];
        key.push(s);
        key.push(st.owner.unwrap_or(255));
        key.push(st.supplied as u8);
        key.push(st.cap_team.unwrap_or(255));
        key.push(st.contested as u8);
    }
    key
}

fn mix_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|c| a[c] * (1.0 - t) + b[c] * t)
}

fn rgb_f(rgb: [u8; 3]) -> [f32; 3] {
    rgb.map(f32::from)
}

/// `base` under one sector's wash: owner tint, cut-off tint with its warning stripes
/// (`hatch` is the anti-aliased stripe coverage), or the capture blink.
fn sector_fill_rgb(
    base: [f32; 3],
    st: SectorStyle,
    friendly_team: u8,
    blink_on: bool,
    hatch: f32,
) -> [f32; 3] {
    if blink_on && st.capturing() {
        let rgb = if st.contested {
            [255, 220, 64]
        } else if st.cap_team == Some(friendly_team) {
            accessibility::side_rgb(true).unwrap_or([70, 170, 255])
        } else {
            accessibility::side_rgb(false).unwrap_or([255, 80, 70])
        };
        return mix_rgb(base, rgb_f(rgb), 0.30);
    }
    match SectorTone::of(st, friendly_team) {
        SectorTone::Neutral => mix_rgb(base, rgb_f(NEUTRAL_TINT), NEUTRAL_TINT_ALPHA),
        SectorTone::Friendly => mix_rgb(base, rgb_f(friendly_rgb()), FRIENDLY_TINT_ALPHA),
        SectorTone::Enemy => mix_rgb(base, rgb_f(enemy_rgb()), ENEMY_TINT_ALPHA),
        tone => {
            let owner_tint = if tone == SectorTone::FriendlyCutoff {
                friendly_rgb()
            } else {
                enemy_rgb()
            };
            let wash = mix_rgb(base, rgb_f(owner_tint), CUTOFF_TINT_ALPHA);
            mix_rgb(wash, rgb_f(CUTOFF_HATCH), CUTOFF_HATCH_ALPHA * hatch)
        }
    }
}

/// Solid border colour of one side of a line. Cut-off borders are left dark here;
/// [`paint_cutoff_dashes`] pulses them per frame.
fn border_rgb(st: SectorStyle, friendly_team: u8) -> [u8; 3] {
    match SectorTone::of(st, friendly_team) {
        SectorTone::Neutral => NEUTRAL_BORDER,
        SectorTone::Friendly => friendly_rgb(),
        SectorTone::Enemy => enemy_rgb(),
        SectorTone::FriendlyCutoff | SectorTone::EnemyCutoff => BORDER_HALO_RGB,
    }
}

/// Territory wash, warning hatch, halos and solid borders on the terrain plate, on the
/// rounded sector shapes: washes cross-fade over one texel at a border, stripes and
/// lines have anti-aliased edges, and a two-tone line splits smoothly on the contour.
fn paint_territory_plate(
    buf: &mut [u8],
    size: usize,
    layer: &TerritoryLayer,
    styles: &[SectorStyle; 256],
    friendly_team: u8,
    blink_on: bool,
) {
    if layer.sectors.len() != size * size || buf.len() < size * size * 4 {
        return;
    }
    let stripe = (size / 128).max(2) as f32;
    each_row(&mut buf[..size * size * 4], size, |y, row| for (x, texel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let i = y * size + x;
        let (near, far) = (layer.sectors[i], layer.far[i]);
        if near == 0 && far == 0 {
            continue;
        }
        let base = [f32::from(texel[0]), f32::from(texel[1]), f32::from(texel[2])];
        let hatch = crate::fog::stripe_cover((x + y) as f32 + 1.0, stripe * 3.0, stripe);
        // Ground outside every sector (id 0) is never washed.
        let fill = |s: u8| {
            if s == 0 {
                base
            } else {
                sector_fill_rgb(base, styles[s as usize], friendly_team, blink_on, hatch)
            }
        };
        let mut rgb = fill(near);
        if far != near {
            rgb = mix_rgb(fill(far), rgb, crate::fog::near_share(layer.edge_px[i]));
        }
        for c in 0..3 {
            texel[c] = rgb[c].round().clamp(0.0, 255.0) as u8;
        }
    });
    for e in &layer.edges {
        let px = e.i as usize * 4;
        blend_at(buf, px, BORDER_HALO_RGB, BORDER_HALO_ALPHA * e.halo);
        if e.line <= 0.0 {
            continue;
        }
        // A side with no territory takes the other side's colour.
        let side = |s: u8, other: u8| {
            let s = if s == 0 { other } else { s };
            rgb_f(border_rgb(styles[s as usize], friendly_team))
        };
        let rgb = mix_rgb(side(e.far, e.near), side(e.near, e.far), e.share);
        let rgb = rgb.map(|v| v.round().clamp(0.0, 255.0) as u8);
        blend_at(buf, px, rgb, e.line);
    }
}

fn cutoff_dash_color(pulse: f32) -> [u8; 3] {
    let t = pulse.clamp(0.0, 1.0);
    let mut out = [0u8; 3];
    for c in 0..3 {
        out[c] =
            (CUTOFF_DASH_AMBER[c] as f32 * (1.0 - t) + CUTOFF_DASH_RED[c] as f32 * t).round() as u8;
    }
    out
}

/// Dashed amber/red border around every cutoff sector. Dashes follow a checkerboard
/// of `dash`-sized cells, so a border in any direction alternates on and off;
/// `phase` marches them along x. Each dash texel is blended by how much of the line
/// covers it and how much of it lies on the cut-off side.
fn paint_cutoff_dashes(
    buf: &mut [u8],
    size: usize,
    layer: &TerritoryLayer,
    styles: &[SectorStyle; 256],
    friendly_team: u8,
    pulse: f32,
    phase: usize,
) {
    if layer.sectors.len() != size * size {
        return;
    }
    let dash = (size / 64).max(4);
    let col = cutoff_dash_color(pulse);
    let cut = |s: u8| s != 0 && SectorTone::of(styles[s as usize], friendly_team).is_cutoff();
    for e in &layer.edges {
        let side = match (cut(e.near), cut(e.far)) {
            (false, false) => continue,
            (true, true) => 1.0,
            (true, false) => e.share,
            (false, true) => 1.0 - e.share,
        };
        let amount = e.line * side;
        if amount <= 0.0 {
            continue;
        }
        let i = e.i as usize;
        let (x, y) = (i % size, i / size);
        if ((x + phase) / dash + y / dash).is_multiple_of(2) {
            blend_at(buf, i * 4, col, amount);
        }
    }
}

// ---------------------------------------------------------------------------------------
// Milestone 41 Lane B: telestrator drawing and typed tactical pings on the map canvases.
// ---------------------------------------------------------------------------------------

/// How long a finished telestrator stroke stays on the maps.
pub const TELESTRATOR_STROKE_SECS: f32 = 8.0;
/// The last part of a stroke's life, over which it fades out.
const TELESTRATOR_FADE_SECS: f32 = 1.5;
/// A drag adds a point once the cursor has moved this far (metres), so a stroke stays light.
const TELESTRATOR_MIN_STEP_M: f32 = 1.5;
const TELESTRATOR_MAX_POINTS: usize = 256;
const TELESTRATOR_MAX_STROKES: usize = 24;
/// Stroke colours, picked by the drawing player's id.
pub const TELESTRATOR_PALETTE: [[u8; 3]; 6] = [
    [255, 214, 64],
    [96, 232, 255],
    [255, 96, 200],
    [140, 255, 110],
    [255, 150, 60],
    [190, 150, 255],
];

/// One sketched arrow: world-space points, a colour and its time left.
#[derive(Debug, Clone, PartialEq)]
pub struct TelestratorStroke {
    pub color: [u8; 3],
    /// World `(x, z)`, in drawing order; the arrowhead sits on the last point.
    pub points: Vec<(f32, f32)>,
    pub remaining_secs: f32,
    /// Still under the cursor: it does not age until the button comes up.
    pub drawing: bool,
}

impl TelestratorStroke {
    /// Opacity: full until the last [`TELESTRATOR_FADE_SECS`], then down to zero.
    pub fn alpha(&self) -> f32 {
        (self.remaining_secs / TELESTRATOR_FADE_SECS).clamp(0.0, 1.0)
    }
}

/// Finished local strokes waiting to go to teammates are capped at this.
pub const TELESTRATOR_OUTBOX_MAX: usize = 8;

/// A finished local stroke for teammates: palette index and world points.
pub type SharedTelestratorStroke = (u8, Vec<(f32, f32)>);

/// Telestrator strokes over the minimap, the `[TAB]` map and the second-monitor map
/// (Alt + left-drag on any of them). Milestone 41b: in a session, every finished local
/// stroke also goes to teammates ([`Self::take_outbox`]) and theirs arrive through
/// [`Self::add_remote`].
#[derive(Resource, Debug, Default, Clone)]
pub struct TelestratorState {
    pub strokes: Vec<TelestratorStroke>,
    /// Finished local strokes not yet sent (newest last, capped).
    pub outbox: Vec<SharedTelestratorStroke>,
}

impl TelestratorState {
    /// Start a stroke at world `(x, z)`, ending any stroke still being drawn.
    pub fn begin(&mut self, color: [u8; 3], x: f32, z: f32) {
        self.finish();
        self.strokes.push(TelestratorStroke {
            color,
            points: vec![(x, z)],
            remaining_secs: TELESTRATOR_STROKE_SECS,
            drawing: true,
        });
        while self.strokes.len() > TELESTRATOR_MAX_STROKES {
            self.strokes.remove(0);
        }
    }

    /// Add `(x, z)` to the stroke being drawn when the cursor moved far enough. Returns
    /// whether a point was added.
    pub fn extend(&mut self, x: f32, z: f32) -> bool {
        let Some(stroke) = self.strokes.iter_mut().rev().find(|s| s.drawing) else {
            return false;
        };
        let far_enough = stroke
            .points
            .last()
            .is_none_or(|&(lx, lz)| (x - lx).hypot(z - lz) >= TELESTRATOR_MIN_STEP_M);
        if !far_enough || stroke.points.len() >= TELESTRATOR_MAX_POINTS {
            return false;
        }
        stroke.points.push((x, z));
        true
    }

    /// Release the stroke being drawn; a click without a drag leaves nothing behind.
    pub fn finish(&mut self) {
        for stroke in &mut self.strokes {
            if stroke.drawing && stroke.points.len() >= 2 {
                self.outbox.push((telestrator_color_index(stroke.color), stroke.points.clone()));
            }
            stroke.drawing = false;
        }
        if self.outbox.len() > TELESTRATOR_OUTBOX_MAX {
            let drop = self.outbox.len() - TELESTRATOR_OUTBOX_MAX;
            self.outbox.drain(..drop);
        }
        self.strokes.retain(|s| s.points.len() >= 2);
    }

    /// Finished local strokes to send to teammates (emptied).
    pub fn take_outbox(&mut self) -> Vec<SharedTelestratorStroke> {
        std::mem::take(&mut self.outbox)
    }

    /// Show a teammate's stroke: palette colour `color_idx`, finished, full time to live.
    /// Points past [`TELESTRATOR_MAX_POINTS`] and non-finite points are dropped.
    pub fn add_remote(&mut self, color_idx: u8, points: &[(f32, f32)]) -> bool {
        let points: Vec<(f32, f32)> = points
            .iter()
            .copied()
            .filter(|(x, z)| x.is_finite() && z.is_finite())
            .take(TELESTRATOR_MAX_POINTS)
            .collect();
        if points.len() < 2 {
            return false;
        }
        self.strokes.push(TelestratorStroke {
            color: TELESTRATOR_PALETTE[usize::from(color_idx) % TELESTRATOR_PALETTE.len()],
            points,
            remaining_secs: TELESTRATOR_STROKE_SECS,
            drawing: false,
        });
        // Keep any stroke still under the local cursor.
        while self.strokes.len() > TELESTRATOR_MAX_STROKES {
            match self.strokes.iter().position(|s| !s.drawing) {
                Some(i) => {
                    self.strokes.remove(i);
                }
                None => break,
            }
        }
        true
    }

    pub fn is_drawing(&self) -> bool {
        self.strokes.iter().any(|s| s.drawing)
    }

    /// Age finished strokes by `dt` seconds and drop the expired ones.
    pub fn tick(&mut self, dt: f32) {
        for stroke in &mut self.strokes {
            if !stroke.drawing {
                stroke.remaining_secs -= dt.max(0.0);
            }
        }
        self.strokes.retain(|s| s.drawing || s.remaining_secs > 0.0);
    }
}

/// The local player's stroke colour.
pub fn telestrator_color(local_pid: u8) -> [u8; 3] {
    TELESTRATOR_PALETTE[local_pid as usize % TELESTRATOR_PALETTE.len()]
}

/// Palette index of a stroke colour (0 for a colour outside the palette).
pub fn telestrator_color_index(color: [u8; 3]) -> u8 {
    TELESTRATOR_PALETTE.iter().position(|c| *c == color).unwrap_or(0) as u8
}

/// Chaikin corner cutting, `iterations` times; the end points stay put, so the
/// arrowhead lands where the drag ended.
fn chaikin_smooth(points: &[(f32, f32)], iterations: usize) -> Vec<(f32, f32)> {
    let mut pts = points.to_vec();
    for _ in 0..iterations {
        if pts.len() < 3 {
            return pts;
        }
        let mut out = Vec::with_capacity(pts.len() * 2);
        out.push(pts[0]);
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            out.push((a.0 * 0.75 + b.0 * 0.25, a.1 * 0.75 + b.1 * 0.25));
            out.push((a.0 * 0.25 + b.0 * 0.75, a.1 * 0.25 + b.1 * 0.75));
        }
        out.push(pts[pts.len() - 1]);
        pts = out;
    }
    pts
}

/// Distance from `p` to segment `a`-`b`.
fn dist_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let len2 = abx * abx + aby * aby;
    let t = if len2 <= f32::EPSILON {
        0.0
    } else {
        (((p.0 - a.0) * abx + (p.1 - a.1) * aby) / len2).clamp(0.0, 1.0)
    };
    (p.0 - (a.0 + abx * t)).hypot(p.1 - (a.1 + aby * t))
}

/// Anti-aliased coverage of a polyline plus an optional filled triangle, over a
/// bounding box, so overlapping segments blend once (no beads at the joints).
struct CoverageMask {
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
    cov: Vec<f32>,
}

impl CoverageMask {
    fn around(pts: &[(f32, f32)], pad: f32, size: usize) -> Option<Self> {
        let (mut lx, mut ly, mut hx, mut hy) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for &(x, y) in pts {
            lx = lx.min(x);
            ly = ly.min(y);
            hx = hx.max(x);
            hy = hy.max(y);
        }
        let x0 = ((lx - pad).floor() as i32).max(0);
        let y0 = ((ly - pad).floor() as i32).max(0);
        let x1 = ((hx + pad).ceil() as i32).min(size as i32 - 1);
        let y1 = ((hy + pad).ceil() as i32).min(size as i32 - 1);
        if x1 < x0 || y1 < y0 {
            return None;
        }
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        Some(Self {
            x0,
            y0,
            w,
            h,
            cov: vec![0.0; (w * h) as usize],
        })
    }

    fn add_segment(&mut self, a: (f32, f32), b: (f32, f32), half_w: f32) {
        let pad = half_w + 1.0;
        let bx0 = ((a.0.min(b.0) - pad).floor() as i32).max(self.x0);
        let by0 = ((a.1.min(b.1) - pad).floor() as i32).max(self.y0);
        let bx1 = ((a.0.max(b.0) + pad).ceil() as i32).min(self.x0 + self.w - 1);
        let by1 = ((a.1.max(b.1) + pad).ceil() as i32).min(self.y0 + self.h - 1);
        for y in by0..=by1 {
            for x in bx0..=bx1 {
                let d = dist_to_segment((x as f32, y as f32), a, b);
                let c = (half_w + 0.5 - d).clamp(0.0, 1.0);
                if c > 0.0 {
                    let i = ((y - self.y0) * self.w + (x - self.x0)) as usize;
                    self.cov[i] = self.cov[i].max(c);
                }
            }
        }
    }

    fn add_triangle(&mut self, tri: [(f32, f32); 3], grow: f32) {
        let lx = tri.iter().map(|p| p.0).fold(f32::MAX, f32::min) - grow - 1.0;
        let hx = tri.iter().map(|p| p.0).fold(f32::MIN, f32::max) + grow + 1.0;
        let ly = tri.iter().map(|p| p.1).fold(f32::MAX, f32::min) - grow - 1.0;
        let hy = tri.iter().map(|p| p.1).fold(f32::MIN, f32::max) + grow + 1.0;
        for y in (ly.floor() as i32).max(self.y0)..=(hy.ceil() as i32).min(self.y0 + self.h - 1) {
            for x in (lx.floor() as i32).max(self.x0)..=(hx.ceil() as i32).min(self.x0 + self.w - 1)
            {
                let p = (x as f32, y as f32);
                let edge = (0..3)
                    .map(|i| dist_to_segment(p, tri[i], tri[(i + 1) % 3]))
                    .fold(f32::MAX, f32::min);
                let c = if point_in_poly(p.0, p.1, &tri) {
                    1.0
                } else {
                    (grow + 0.5 - edge).clamp(0.0, 1.0)
                };
                if c > 0.0 {
                    let i = ((y - self.y0) * self.w + (x - self.x0)) as usize;
                    self.cov[i] = self.cov[i].max(c);
                }
            }
        }
    }

    fn blend_into(&self, c: &mut Canvas, rgb: [u8; 3], alpha: f32) {
        for y in 0..self.h {
            for x in 0..self.w {
                let v = self.cov[(y * self.w + x) as usize];
                if v > 0.0 {
                    c.blend(self.x0 + x, self.y0 + y, rgb, v * alpha);
                }
            }
        }
    }
}

/// Arrowhead triangle at the end of a pixel-space polyline: tip on the last point,
/// pointing along the last few pixels of travel.
fn arrowhead(px: &[(f32, f32)], size: f32) -> Option<[(f32, f32); 3]> {
    let tip = *px.last()?;
    let back = px
        .iter()
        .rev()
        .find(|p| (p.0 - tip.0).hypot(p.1 - tip.1) >= size * 0.6)
        .or_else(|| px.first())?;
    let (dx, dy) = (tip.0 - back.0, tip.1 - back.1);
    let len = dx.hypot(dy);
    if len < 0.5 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let base = (tip.0 - ux * size, tip.1 - uy * size);
    let half = size * 0.55;
    Some([
        tip,
        (base.0 - uy * half, base.1 + ux * half),
        (base.0 + uy * half, base.1 - ux * half),
    ])
}

/// One stroke on a canvas: a dark halo, then the smooth coloured line and arrowhead,
/// both faded by the stroke's alpha.
fn draw_telestrator_stroke(c: &mut Canvas, layout: &MapLayout, stroke: &TelestratorStroke) {
    let alpha = stroke.alpha();
    if alpha <= 0.0 || stroke.points.len() < 2 {
        return;
    }
    let k = layout.icon_scale();
    let px: Vec<(f32, f32)> = chaikin_smooth(&stroke.points, 2)
        .into_iter()
        .map(|(x, z)| layout.world_to_px(x, z))
        .collect();
    let half_w = 1.1 * k;
    let head = arrowhead(&px, 6.5 * k);
    let mut all = px.clone();
    if let Some(tri) = head {
        all.extend_from_slice(&tri);
    }
    let halo_w = half_w + 1.2 * k;
    let Some(mut halo) = CoverageMask::around(&all, halo_w + 2.0, layout.size) else {
        return;
    };
    let Some(mut line) = CoverageMask::around(&all, half_w + 2.0, layout.size) else {
        return;
    };
    for w in px.windows(2) {
        halo.add_segment(w[0], w[1], halo_w);
        line.add_segment(w[0], w[1], half_w);
    }
    if let Some(tri) = head {
        halo.add_triangle(tri, 1.2 * k);
        line.add_triangle(tri, 0.0);
    }
    halo.blend_into(c, [10, 12, 16], 0.55 * alpha);
    line.blend_into(c, stroke.color, alpha);
}

/// How long a typed tactical ping shows on the maps and in the world.
pub const TYPED_PING_SECS: f32 = 6.0;
const TYPED_PING_FADE_SECS: f32 = 1.0;
const TYPED_PING_MAX: usize = 32;

/// One typed ping from the lockstep stream ([`SimWorld::last_tactical_pings`]), aged on
/// the render clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypedPingBeacon {
    /// Render-side id, unique for the session; 3D beacon entities key on it.
    pub id: u64,
    pub tick: u64,
    pub player: u8,
    pub team: u8,
    pub kind: poz2_sim::TacticalPingKind,
    pub x: f32,
    pub z: f32,
    pub age_secs: f32,
}

impl TypedPingBeacon {
    /// Opacity: full until the last second of its life.
    pub fn alpha(&self) -> f32 {
        ((TYPED_PING_SECS - self.age_secs) / TYPED_PING_FADE_SECS).clamp(0.0, 1.0)
    }
}

/// Live typed pings, fed from the sim every frame (and after every lockstep step).
#[derive(Resource, Debug, Default, Clone)]
pub struct TypedPingBeacons {
    pub beacons: Vec<TypedPingBeacon>,
    next_id: u64,
    /// Highest sim tick ingested; a world that goes back in time (replay seek, resync,
    /// a new match) clears the board.
    last_tick: Option<u64>,
}

impl TypedPingBeacons {
    /// Take this tick's pings from `world`. Each ping is kept once however many frames
    /// show it. Returns how many were new.
    pub fn ingest(&mut self, world: &SimWorld) -> usize {
        if self.last_tick.is_some_and(|t| world.tick < t) {
            self.beacons.clear();
        }
        self.last_tick = Some(world.tick);
        let mut added = 0;
        for p in &world.last_tactical_pings {
            let dup = self.beacons.iter().any(|b| {
                b.tick == p.tick
                    && b.player == p.player
                    && b.kind == p.kind
                    && b.x.to_bits() == p.x.to_bits()
                    && b.z.to_bits() == p.z.to_bits()
            });
            if dup {
                continue;
            }
            self.next_id += 1;
            self.beacons.push(TypedPingBeacon {
                id: self.next_id,
                tick: p.tick,
                player: p.player,
                team: p.team,
                kind: p.kind,
                x: p.x,
                z: p.z,
                age_secs: 0.0,
            });
            added += 1;
        }
        while self.beacons.len() > TYPED_PING_MAX {
            self.beacons.remove(0);
        }
        added
    }

    /// Age every ping by `dt` seconds and drop the expired ones.
    pub fn tick(&mut self, dt: f32) {
        for b in &mut self.beacons {
            b.age_secs += dt.max(0.0);
        }
        self.beacons.retain(|b| b.age_secs < TYPED_PING_SECS);
    }

    pub fn clear(&mut self) {
        self.beacons.clear();
        self.last_tick = None;
    }

    /// The pings `viewer` may see: its own team's, or all of them for an observer (`None`).
    pub fn visible_to(&self, viewer: Option<u8>) -> impl Iterator<Item = &TypedPingBeacon> + '_ {
        self.beacons
            .iter()
            .filter(move |b| viewer.is_none_or(|team| b.team == team))
    }
}

/// The shape drawn in a typed ping's centre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypedPingGlyph {
    Ring,
    Crosshair,
    Shield,
    DoubleRing,
    Triangle,
    Flag,
}

/// Colours and shape of one ping kind, shared by the maps and the 3D beacons.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypedPingStyle {
    pub rgb: [u8; 3],
    /// Second ring / outline colour.
    pub accent: [u8; 3],
    pub glyph: TypedPingGlyph,
    /// Expanding rings per second.
    pub pulse_hz: f32,
}

/// Retail-style look per kind: cyan/gold default pulse, red attack crosshair, blue
/// defend shield, amber need-help double ring, crimson danger triangle, violet capture flag.
pub fn typed_ping_style(kind: poz2_sim::TacticalPingKind) -> TypedPingStyle {
    use poz2_sim::TacticalPingKind as K;
    match kind {
        K::Default => TypedPingStyle {
            rgb: [80, 224, 255],
            accent: [255, 214, 72],
            glyph: TypedPingGlyph::Ring,
            pulse_hz: 2.2,
        },
        K::Attack => TypedPingStyle {
            rgb: [255, 52, 40],
            accent: [255, 170, 150],
            glyph: TypedPingGlyph::Crosshair,
            pulse_hz: 2.6,
        },
        K::Defend => TypedPingStyle {
            rgb: [64, 140, 255],
            accent: [200, 226, 255],
            glyph: TypedPingGlyph::Shield,
            pulse_hz: 1.8,
        },
        K::NeedHelp => TypedPingStyle {
            rgb: [255, 176, 32],
            accent: [255, 236, 150],
            glyph: TypedPingGlyph::DoubleRing,
            pulse_hz: 3.0,
        },
        K::Danger => TypedPingStyle {
            rgb: [220, 20, 48],
            accent: [255, 220, 90],
            glyph: TypedPingGlyph::Triangle,
            pulse_hz: 3.4,
        },
        K::Capture => TypedPingStyle {
            rgb: [190, 120, 255],
            accent: [236, 214, 255],
            glyph: TypedPingGlyph::Flag,
            pulse_hz: 2.0,
        },
    }
}

/// Team whose typed pings this client shows: the local player's team in a live match,
/// the replay's fog choice (or everyone, as an observer) while watching a replay.
pub(crate) fn typed_ping_viewer_team(sim: &SimResource) -> Option<u8> {
    if crate::replay_playback_active() {
        return crate::pov_team(sim.fog_pov);
    }
    sim.world
        .players
        .get(sim.local_player_id as usize)
        .map(|p| p.team)
        .or_else(|| crate::pov_team(sim.fog_pov))
}

/// Anti-aliased ring of radius `r` and width `w` (pixels).
fn blend_ring(c: &mut Canvas, cx: f32, cy: f32, r: f32, w: f32, rgb: [u8; 3], alpha: f32) {
    if r <= 0.0 || alpha <= 0.0 {
        return;
    }
    let reach = (r + w + 1.0).ceil() as i32;
    let (ix, iy) = (cx.round() as i32, cy.round() as i32);
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let d = ((ix + dx) as f32 - cx).hypot((iy + dy) as f32 - cy);
            let a = (1.0 - (d - r).abs() / w.max(0.5)).clamp(0.0, 1.0);
            if a > 0.0 {
                c.blend(ix + dx, iy + dy, rgb, a * alpha);
            }
        }
    }
}

/// One typed ping on a canvas at pixel `(cx, cy)`: expanding rings in the kind's colour
/// and its glyph, `k` the canvas icon scale. The glyph is turned by `upright`.
fn draw_typed_ping(c: &mut Canvas, cx: f32, cy: f32, b: &TypedPingBeacon, k: f32, upright: f32) {
    let on = |dx: f32, dy: f32| {
        let (x, y) = turned((dx, dy), upright);
        (cx + x, cy + y)
    };
    let style = typed_ping_style(b.kind);
    let alpha = b.alpha();
    if alpha <= 0.0 {
        return;
    }
    let phase = b.age_secs * style.pulse_hz;
    let ring_w = 1.3 * k;
    for off in [0.0f32, 0.5] {
        let t = (phase + off).fract();
        let r = (4.0 + t * 14.0) * k;
        blend_ring(c, cx, cy, r, ring_w, style.rgb, alpha * (1.0 - t * 0.85));
    }
    let (ix, iy) = (cx.round() as i32, cy.round() as i32);
    let s = |v: f32| ((v * k).round() as i32).max(1);
    match style.glyph {
        TypedPingGlyph::Ring => {
            blend_ring(c, cx, cy, 4.6 * k, 2.2 * k, [10, 12, 16], alpha * 0.8);
            let r = 4.6 * k;
            if let Some(mut mask) = CoverageMask::around(&[(cx - r, cy - r), (cx + r, cy + r)], 2.0 * k, c.size) {
                let at = |i: u32| {
                    let (s, co) = (i as f32 * std::f32::consts::TAU / 24.0).sin_cos();
                    (cx + co * r, cy + s * r)
                };
                for i in 0..24 {
                    mask.add_segment(at(i), at(i + 1), 0.8 * k);
                }
                mask.blend_into(c, style.rgb, alpha);
            }
            blend_ring(c, cx, cy, 0.8 * k, 1.6 * k, style.accent, alpha);
        }
        TypedPingGlyph::Crosshair => {
            blend_ring(c, cx, cy, 5.0 * k, 1.1 * k, style.rgb, alpha);
            let (inner, outer) = (2.0 * k, 9.0 * k);
            let mut mask = match CoverageMask::around(
                &[(cx - outer, cy - outer), (cx + outer, cy + outer)],
                2.0,
                c.size,
            ) {
                Some(m) => m,
                None => return,
            };
            for (ux, uy) in [(1.0f32, 0.0f32), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
                mask.add_segment(
                    (cx + ux * inner, cy + uy * inner),
                    (cx + ux * outer, cy + uy * outer),
                    0.8 * k,
                );
            }
            mask.blend_into(c, style.rgb, alpha);
        }
        TypedPingGlyph::Shield => {
            let (w, h) = (5.0 * k, 6.5 * k);
            let shield = [on(-w, -h * 0.7), on(w, -h * 0.7), on(w, h * 0.05), on(0.0, h), on(-w, h * 0.05)];
            let lowest = |of: fn(&(f32, f32)) -> f32| shield.iter().map(of).fold(f32::MAX, f32::min) - 2.0 * k;
            let highest = |of: fn(&(f32, f32)) -> f32| shield.iter().map(of).fold(f32::MIN, f32::max) + 2.0 * k;
            let (lx, ly) = (lowest(|p| p.0), lowest(|p| p.1));
            let (hx, hy) = (highest(|p| p.0), highest(|p| p.1));
            for y in ly.floor() as i32..=hy.ceil() as i32 {
                for x in lx.floor() as i32..=hx.ceil() as i32 {
                    let p = (x as f32, y as f32);
                    let edge = (0..shield.len())
                        .map(|i| dist_to_segment(p, shield[i], shield[(i + 1) % shield.len()]))
                        .fold(f32::MAX, f32::min);
                    if point_in_poly(p.0, p.1, &shield) {
                        let rim = (1.4 * k - edge).clamp(0.0, 1.0);
                        c.blend(x, y, style.rgb, alpha * (1.0 - rim));
                        c.blend(x, y, style.accent, alpha * rim);
                    } else if edge <= 1.2 * k {
                        c.blend(x, y, [10, 12, 16], alpha * 0.8);
                    }
                }
            }
        }
        TypedPingGlyph::Flag => {
            let (top, foot, tip) = (on(-3.0 * k, -7.0 * k), on(-3.0 * k, 6.5 * k), on(5.5 * k, -3.8 * k));
            let fly = on(-3.0 * k, -0.6 * k);
            let reach = 9.0 * k;
            let corners = [(cx - reach, cy - reach), (cx + reach, cy + reach)];
            for (width, rgb) in [(1.9 * k, [10, 12, 16]), (0.9 * k, style.accent)] {
                let Some(mut mask) = CoverageMask::around(&corners, 2.0 * k, c.size) else { return };
                for (a, b) in [(top, foot), (top, tip), (tip, fly)] {
                    mask.add_segment(a, b, width);
                }
                mask.blend_into(c, rgb, alpha);
            }
            let cloth = [top, tip, fly];
            let (lx, hx) = (cx - reach, cx + reach);
            for y in (cy - reach) as i32..=(cy + reach) as i32 {
                for x in lx as i32..=hx as i32 {
                    if point_in_poly(x as f32, y as f32, &cloth) {
                        c.blend(x, y, style.rgb, alpha);
                    }
                }
            }
        }
        TypedPingGlyph::DoubleRing => {
            blend_ring(c, cx, cy, 6.0 * k, 1.3 * k, style.rgb, alpha);
            blend_ring(c, cx, cy, 3.4 * k, 1.1 * k, style.accent, alpha);
            draw_disc(c, ix, iy, s(1.5), style.rgb);
        }
        TypedPingGlyph::Triangle => {
            let r = 7.0 * k;
            let tri = [on(0.0, -r), on(r * 0.87, r * 0.5), on(-r * 0.87, r * 0.5)];
            if let Some(mut halo) = CoverageMask::around(&tri, 3.0 * k, c.size) {
                halo.add_triangle(tri, 1.2 * k);
                halo.blend_into(c, [10, 12, 16], alpha * 0.8);
            }
            if let Some(mut fill) = CoverageMask::around(&tri, 2.0, c.size) {
                fill.add_triangle(tri, 0.0);
                fill.blend_into(c, style.rgb, alpha);
            }
            // The "!" inside.
            let (bar, dot) = ([on(0.0, -r * 0.45), on(0.0, r * 0.05)], [on(0.0, r * 0.25), on(0.0, r * 0.27)]);
            if let Some(mut mark) = CoverageMask::around(&[bar[0], bar[1], dot[1]], 3.0 * k, c.size) {
                mark.add_segment(bar[0], bar[1], 0.7 * k);
                mark.add_segment(dot[0], dot[1], 0.8 * k);
                mark.blend_into(c, style.accent, alpha);
            }
        }
    }
}

/// Feed typed pings from the sim and age them and the telestrator strokes, every frame.
///
/// Milestone 41b: [`TypedPingBeacons`] is the one beacon path for every ping the
/// lockstep carried (3D pillars and gizmos in `main.rs`, the map canvases here). The chat
/// module's instant local beacon ([`crate::chat_ping::TacticalPingState`]) only bridges the
/// tick before the sim echoes the ping, and is retired as soon as a beacon stands on it,
/// so no ping is ever drawn twice.
pub fn update_m41_tactical_overlays(
    time: Res<Time>,
    sim: Res<SimResource>,
    mut beacons: ResMut<TypedPingBeacons>,
    mut tele: ResMut<TelestratorState>,
    chat_pings: Option<ResMut<crate::chat_ping::TacticalPingState>>,
) {
    let dt = time.delta_secs();
    beacons.ingest(&sim.world);
    beacons.tick(dt);
    tele.tick(dt);
    if let Some(mut chat_pings) = chat_pings
        && !chat_pings.pings.is_empty()
        && !beacons.beacons.is_empty()
    {
        let shown: Vec<(f32, f32)> = beacons.beacons.iter().map(|b| (b.x, b.z)).collect();
        chat_pings.retire_mirrored(&shown);
    }
}

/// Alt + left-drag sketching on a map surface: start on press, extend while held.
/// Returns whether the stroke owns the pointer this frame (so the press does not pan).
fn telestrator_drag(
    tele: &mut TelestratorState,
    mouse: &ButtonInput<MouseButton>,
    keys: &ButtonInput<KeyCode>,
    color: [u8; 3],
    wx: f32,
    wz: f32,
) -> bool {
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    if alt && mouse.just_pressed(MouseButton::Left) {
        tele.begin(color, wx, wz);
        return true;
    }
    if tele.is_drawing() && mouse.pressed(MouseButton::Left) {
        tele.extend(wx, wz);
        return true;
    }
    false
}

/// Despawn the second-monitor tactical map's camera and UI root once its OS window is
/// gone (closed with the title-bar button, or by the OS), so nothing renders to a
/// missing window.
pub fn cleanup_closed_second_monitor_tacmap(
    mut commands: Commands,
    sec_win_q: Query<(), With<SecondMonitorTacMapWindow>>,
    sec_cam_q: Query<Entity, With<SecondMonitorTacMapCamera>>,
    sec_root_q: Query<Entity, With<SecondMonitorTacMapRoot>>,
) {
    if !sec_win_q.is_empty() {
        return;
    }
    for c in &sec_cam_q {
        commands.entity(c).despawn();
    }
    for r in &sec_root_q {
        commands.entity(r).despawn();
    }
}

#[cfg(test)]
#[path = "minimap_plate_tests.rs"]
mod plate_tests;

#[cfg(test)]
#[path = "minimap_alignment_tests.rs"]
mod alignment_tests;

#[cfg(test)]
#[path = "minimap_side_tests.rs"]
mod side_tests;

#[cfg(test)]
#[path = "minimap_symbol_tests.rs"]
mod symbol_tests;

#[cfg(test)]
#[path = "minimap_icon_size_tests.rs"]
mod icon_size_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidpi_node_center_is_physical_not_logical() {
        let scale = 2.0;
        let logical_size = Vec2::new(184.0, 184.0);
        let physical_size = logical_size * scale;
        let logical_top_left = Vec2::new(20.0, 18.0);
        let physical_center = logical_top_left * scale + physical_size * 0.5;
        let logical_center = logical_top_left + logical_size * 0.5;

        let (u, v) = cursor_uv_in_node(physical_center, physical_center, physical_size).unwrap();
        assert!((u - 0.5).abs() < 1.0e-4 && (v - 0.5).abs() < 1.0e-4);

        // Old bug: logical cursor against the physical center and size.
        let (bad_u, bad_v) =
            cursor_uv_in_node(logical_center, physical_center, physical_size).unwrap();
        assert!(bad_u < 0.35 && bad_v < 0.35);
    }

    /// M86: the frame on the minimap is the ground on screen: each corner projects back
    /// onto its corner of the window.
    #[test]
    fn m86_the_camera_frame_is_the_ground_on_screen() {
        for (yaw, aspect, distance) in [(0.0, 16.0 / 9.0, 38.94), (1.1, 21.0 / 9.0, 38.94), (-2.4, 1.6, 20.0)] {
            let cam = RtsCamera {
                focus: Vec3::new(30.0, 0.0, -12.0),
                distance,
                yaw,
                pitch: crate::camera::DEFAULT_CAMERA_PITCH,
                bounds_half_x: 400.0,
                bounds_half_z: 400.0,
                base_elevation: 0.0,
            };
            let view = cam.compute_transform().to_matrix().inverse();
            let lens = bevy::camera::CameraProjection::get_clip_from_view(&PerspectiveProjection {
                fov: crate::camera::CAMERA_VFOV_DEG.to_radians(),
                aspect_ratio: aspect,
                ..default()
            });
            let frame = camera_view_trapezoid(&cam, aspect);
            for ((x, z), want) in frame.into_iter().zip([(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]) {
                let ndc = (lens * view).project_point3(Vec3::new(x, 0.0, z));
                assert!(
                    (ndc.x - want.0).abs() < 1.0e-2 && (ndc.y - want.1).abs() < 1.0e-2,
                    "yaw {yaw}: ({x}, {z}) lands on {ndc}, not {want:?}"
                );
            }
            let width = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
            assert!(width(frame[0], frame[1]) < width(frame[2], frame[3]), "wider at the far edge");
        }
        // Looking at the horizon, the frame stays within reach.
        let flat = RtsCamera {
            focus: Vec3::ZERO,
            distance: 40.0,
            yaw: 0.0,
            pitch: 0.2,
            bounds_half_x: 400.0,
            bounds_half_z: 400.0,
            base_elevation: 0.0,
        };
        let far = camera_view_trapezoid(&flat, 1.6)[2];
        assert!(far.0.is_finite() && far.1.abs() <= 40.0 * CAMERA_FRAME_REACH);
    }

    fn sample_points() -> Vec<MinimapPoint> {
        vec![
            MinimapPoint {
                id: 7,
                x: 40.0,
                z: -10.0,
                snap: MINIMAP_POINT_SNAP_M,
                owner_team: None,
            },
            MinimapPoint {
                id: 8,
                x: 120.0,
                z: 80.0,
                snap: MINIMAP_POINT_SNAP_M,
                owner_team: Some(1),
            },
            MinimapPoint {
                id: 9,
                x: -30.0,
                z: 20.0,
                snap: MINIMAP_POINT_SNAP_M,
                owner_team: Some(0),
            },
        ]
    }

    fn capture_ids(cmds: &[SimCommand]) -> Vec<(SquadId, PointId)> {
        cmds.iter()
            .filter_map(|cmd| match cmd {
                SimCommand::Capture { squad_id, point_id } => Some((*squad_id, *point_id)),
                _ => None,
            })
            .collect()
    }

    fn move_targets(cmds: &[SimCommand]) -> Vec<(SquadId, f32, f32)> {
        cmds.iter()
            .filter_map(|cmd| match cmd {
                SimCommand::Move {
                    squad_id,
                    x,
                    z,
                    facing: None,
                } => Some((*squad_id, *x, *z)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn right_click_near_neutral_or_enemy_point_captures_infantry_and_moves_the_rest() {
        let points = sample_points();
        // 15 m east of the neutral flag, inside the 20 m snap.
        let neutral = minimap_right_click_orders(
            &[(5, SquadRole::LineInfantry), (2, SquadRole::Pioneer)],
            &points,
            0,
            55.0,
            -10.0,
            false,
        );
        assert!(neutral.captures);
        assert_eq!(capture_ids(&neutral.commands), vec![(2, 7), (5, 7)]);
        assert!(move_targets(&neutral.commands).is_empty());
        assert!((neutral.anchor_x - 40.0).abs() < 1.0e-3);
        assert!((neutral.anchor_z + 10.0).abs() < 1.0e-3);

        // 19 m south of the enemy flag still snaps to that point, not the nearer-looking plate pixel.
        let enemy = minimap_right_click_orders(
            &[(3, SquadRole::LineInfantry)],
            &points,
            0,
            120.0,
            99.0,
            false,
        );
        assert_eq!(capture_ids(&enemy.commands), vec![(3, 8)]);

        let vehicles = minimap_right_click_orders(
            &[(4, SquadRole::LightTank), (6, SquadRole::ScoutVehicle)],
            &points,
            0,
            40.0,
            -10.0,
            false,
        );
        assert!(!vehicles.captures);
        assert!(capture_ids(&vehicles.commands).is_empty());
        let moved = move_targets(&vehicles.commands);
        assert_eq!(moved.len(), 2);
        assert_eq!(moved[0].0, 4);
        assert_eq!(moved[1].0, 6);
        assert!((moved[0].1 - (40.0 - 2.5)).abs() < 1.0e-3);
        assert!((moved[1].1 - (40.0 + 2.5)).abs() < 1.0e-3);
        assert!((moved[0].2 + 10.0).abs() < 1.0e-3);

        // Mixed selection: infantry cap, the tank drives onto the flag.
        let mixed = minimap_right_click_orders(
            &[(4, SquadRole::LightTank), (1, SquadRole::LineInfantry)],
            &points,
            0,
            40.0,
            -10.0,
            false,
        );
        assert_eq!(capture_ids(&mixed.commands), vec![(1, 7)]);
        let tank = move_targets(&mixed.commands);
        assert_eq!(tank.len(), 1);
        assert!((tank[0].1 - 40.0).abs() < 1.0e-3 && (tank[0].2 + 10.0).abs() < 1.0e-3);
    }

    #[test]
    fn right_click_on_an_owned_point_or_open_ground_is_a_formation_move() {
        let points = sample_points();
        let owned = minimap_right_click_orders(
            &[(1, SquadRole::LineInfantry), (2, SquadRole::Pioneer)],
            &points,
            0,
            -30.0,
            20.0,
            false,
        );
        assert!(!owned.captures);
        assert!(capture_ids(&owned.commands).is_empty());
        let moved = move_targets(&owned.commands);
        assert_eq!(moved.len(), 2);
        assert!((moved[0].1 - (-30.0 - 2.5)).abs() < 1.0e-3);
        assert!((moved[1].1 - (-30.0 + 2.5)).abs() < 1.0e-3);
        assert!((moved[0].2 - 20.0).abs() < 1.0e-3);

        // Well outside the 26 m snap is open ground: move to the click, not the flag.
        let open = minimap_right_click_orders(
            &[(1, SquadRole::LineInfantry), (2, SquadRole::Pioneer)],
            &points,
            0,
            0.0,
            0.0,
            false,
        );
        assert!(!open.captures);
        let moved = move_targets(&open.commands);
        assert!((moved[0].1 - (-2.5)).abs() < 1.0e-3);
        assert!((moved[1].1 - 2.5).abs() < 1.0e-3);
        assert!(moved.iter().all(|(_, _, z)| z.abs() < 1.0e-3));
        assert!((open.anchor_x).abs() < 1.0e-3 && open.anchor_z.abs() < 1.0e-3);
    }

    #[test]
    fn twenty_six_metre_snap_and_shift_queue_capture_and_move() {
        let points = sample_points();
        // 25 m east of the neutral flag. The old 20 m snap missed this.
        let near = minimap_right_click_orders(
            &[(3, SquadRole::LineInfantry)],
            &points,
            0,
            65.0,
            -10.0,
            false,
        );
        assert!(near.captures);
        assert_eq!(capture_ids(&near.commands), vec![(3, 7)]);

        // 27 m is past the snap: move to the click.
        let past = minimap_right_click_orders(
            &[(3, SquadRole::LineInfantry)],
            &points,
            0,
            67.0,
            -10.0,
            false,
        );
        assert!(!past.captures);
        let moved = move_targets(&past.commands);
        assert!((moved[0].1 - 67.0).abs() < 1.0e-3);
        assert!((moved[0].2 + 10.0).abs() < 1.0e-3);

        let queued_cap = minimap_right_click_orders(
            &[(3, SquadRole::LineInfantry), (4, SquadRole::LightTank)],
            &points,
            0,
            40.0,
            -10.0,
            true,
        );
        assert!(queued_cap.captures);
        assert!(
            queued_cap
                .commands
                .iter()
                .all(|cmd| matches!(cmd, SimCommand::Queued(_)))
        );
        assert!(queued_cap.commands.iter().any(|cmd| matches!(
            cmd,
            SimCommand::Queued(inner) if matches!(inner.as_ref(), SimCommand::Capture { squad_id: 3, point_id: 7 })
        )));
        assert!(queued_cap.commands.iter().any(|cmd| matches!(
            cmd,
            SimCommand::Queued(inner) if matches!(inner.as_ref(), SimCommand::Move { squad_id: 4, .. })
        )));

        // Shift+click on open ground queues the move too.
        let queued_move =
            minimap_right_click_orders(&[(1, SquadRole::LineInfantry)], &points, 0, 0.0, 0.0, true);
        assert!(!queued_move.captures);
        assert!(matches!(
            queued_move.commands.as_slice(),
            [SimCommand::Queued(inner)] if matches!(inner.as_ref(), SimCommand::Move { squad_id: 1, .. })
        ));
    }

    #[test]
    fn ui_scale_and_hidpi_keep_minimap_clicks_on_the_world_point() {
        let window_scale = 2.0;
        let ui_scale = 1.75;
        let logical_size = Vec2::new(184.0, 184.0);
        let logical_top_left = Vec2::new(20.0, 18.0);
        // Bevy lays `Val::Px` out at window_scale * UiScale. The cursor does not.
        let combined = window_scale * ui_scale;
        let physical_size = logical_size * combined;
        let physical_center = logical_top_left * combined + physical_size * 0.5;

        let layout = MapLayout::minimap(1024, 480.0, 320.0, &[]);
        let wx = 96.0;
        let wz = -40.0;
        let (px, py) = layout.world_to_px(wx, wz);
        let u = px / layout.size as f32;
        let v = py / layout.size as f32;
        let physical_cursor =
            physical_center - physical_size * 0.5 + physical_size * Vec2::new(u, v);
        let logical_cursor = physical_cursor / window_scale;

        let (got_u, got_v) = cursor_uv_in_physical_node(
            logical_cursor,
            window_scale,
            Some(physical_cursor),
            physical_center,
            physical_size,
        )
        .unwrap();
        let (bx, bz) = layout.uv_to_world(got_u, got_v);
        assert!((bx - wx).abs() < 0.5 && (bz - wz).abs() < 0.5);

        // No physical cursor: logical * window scale still hits. Times UiScale, it misses.
        let (got_u, got_v) = cursor_uv_in_physical_node(
            logical_cursor,
            window_scale,
            None,
            physical_center,
            physical_size,
        )
        .unwrap();
        let (bx, bz) = layout.uv_to_world(got_u, got_v);
        assert!(
            (bx - wx).abs() < 0.5 && (bz - wz).abs() < 0.5,
            "logical cursor * window scale stays accurate at UiScale {ui_scale}"
        );

        let doubled = logical_cursor * window_scale * ui_scale;
        let (bad_u, bad_v) = cursor_uv_in_node(doubled, physical_center, physical_size).unwrap();
        assert!(
            (bad_u - u).abs() > 0.05 || (bad_v - v).abs() > 0.05,
            "multiplying the cursor by UiScale leaves the clicked world point"
        );
        assert!(ui_scale > 1.0 && window_scale > 1.0);
    }

    #[test]
    fn raised_focus_misses_the_ground_point_level_focus_does_not() {
        let pitch = 0.85;
        let (x, z) = screen_center_ground_xz(40.0, 8.0, -20.0, 0.0, pitch, 0.0);
        assert!((x - 40.0).abs() < 1.0e-3);
        assert!(
            (z + 20.0).abs() > 0.5,
            "ground hit z={z} should leave the focus"
        );
        let (lx, lz) = screen_center_ground_xz(40.0, 0.0, -20.0, 0.0, pitch, 0.0);
        assert!((lx - 40.0).abs() < 1.0e-3 && (lz + 20.0).abs() < 1.0e-3);
    }

    // ---- layouts -------------------------------------------------------------------

    fn assert_roundtrip(layout: &MapLayout, wx: f32, wz: f32) {
        let (px, py) = layout.world_to_px(wx, wz);
        let (bx, bz) = layout.px_to_world(px, py);
        assert!(
            (bx - wx).abs() < 0.05 && (bz - wz).abs() < 0.05,
            "({wx}, {wz}) on {}x{} -> pixel ({px}, {py}) -> ({bx}, {bz})",
            layout.pw,
            layout.ph
        );
        // A click on the drawn texel aims at the same world point.
        let (cx, cz) = layout.uv_to_world(px / layout.size as f32, py / layout.size as f32);
        assert!((cx - wx).abs() < 0.05 && (cz - wz).abs() < 0.05);
    }

    #[test]
    fn layouts_roundtrip_centre_corners_and_asymmetric_maps() {
        let cases = [
            (256.0_f32, 256.0_f32),
            (480.0, 320.0),
            (512.0, 384.0),
            (360.0, 510.0),
            (544.0, 608.0),
        ];
        for (pw, ph) in cases {
            let bezel = |px| MapLayout::minimap(px, pw, ph, &[]);
            for layout in [MapLayout::tactical(pw, ph), bezel(256), bezel(512), bezel(1024)] {
                assert_roundtrip(&layout, 0.0, 0.0);
                assert_roundtrip(&layout, -pw * 0.5, -ph * 0.5);
                assert_roundtrip(&layout, pw * 0.5, -ph * 0.5);
                assert_roundtrip(&layout, -pw * 0.5, ph * 0.5);
                assert_roundtrip(&layout, pw * 0.5, ph * 0.5);
                assert_roundtrip(&layout, pw * 0.25, -ph * 0.37);
                assert_roundtrip(&layout, -18.5, 40.25);
                // Aspect ratio is kept: one metre is the same number of texels both ways.
                let (ax, ay) = layout.world_to_px(0.0, 0.0);
                let (bx, _) = layout.world_to_px(10.0, 0.0);
                let (_, by) = layout.world_to_px(0.0, 10.0);
                assert!(((bx - ax) - (by - ay)).abs() < 1.0e-3);
                // World centre is the texture centre.
                assert!((ax - layout.size as f32 * 0.5).abs() < 1.0e-3);
                assert!((ay - layout.size as f32 * 0.5).abs() < 1.0e-3);
            }
        }
    }

    /// A retail `_mm.tga` decodes with its top row first and is drawn without any row
    /// flip: its top row (relic `+Z`) lands on the plate's top edge, world `-Z` (engine),
    /// and its bottom row on `+Z`, like retail.
    #[test]
    fn retail_tga_top_row_is_the_plate_top_and_engine_minus_z() {
        let (w, h) = (8usize, 8usize);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                // Red on the TGA's top rows, blue on its bottom rows.
                let rgb = if y < h / 2 { [220, 0, 0] } else { [0, 0, 220] };
                rgba[i..i + 3].copy_from_slice(&rgb);
                rgba[i + 3] = 255;
            }
        }
        let src = PlateSource {
            width: w,
            height: h,
            rgba,
            playable: PlateRect::whole(w, h),
        };
        let layout = MapLayout::fit(64, 256.0, 256.0);
        let base = build_base(&layout, &src);
        let (tx, ty) = layout.world_to_px(0.0, -120.0);
        let (bx, by) = layout.world_to_px(0.0, 120.0);
        assert!(ty < 8.0 && by > 56.0, "engine -Z is the top of the plate");
        assert!(
            rgb_at(&base, 64, tx as usize, ty as usize)[0] > 150,
            "TGA top row at -Z"
        );
        assert!(
            rgb_at(&base, 64, bx as usize, by as usize)[2] > 150,
            "TGA bottom row at +Z"
        );
    }

    #[test]
    fn top_of_the_plate_is_minus_z_and_letterbox_clicks_clamp_to_the_map() {
        let layout = MapLayout::tactical(544.0, 608.0);
        let (_, top_z) = layout.px_to_world(512.0, 0.0);
        assert!(top_z < 0.0);
        // 544 wide on 608 tall: side bars. A click on the left bar aims at the west edge.
        let (wx, wz) = layout.uv_to_world(0.0, 0.5);
        assert!((wx + 272.0).abs() < 1.0e-3, "{wx}");
        assert!(wz.abs() < 1.0);
    }

    #[test]
    fn bezel_keeps_city_17_corner_bases_inside_the_circle() {
        // City 17 (544 x 608): the south-west start fell 123.1 texels from the centre on
        // the old stretched plate, just outside the 123-texel bezel circle.
        let (pw, ph) = (544.0, 608.0);
        let markers = [
            (-165.0, -227.0),
            (165.0, 227.0),
            (-200.0, 240.0),
            (210.0, -250.0),
            (0.0, 0.0),
        ];
        for (size, (x, z)) in [256, 512, 1024].into_iter().flat_map(|size| markers.map(|at| (size, at))) {
            let layout = MapLayout::minimap(size, pw, ph, &markers);
            let (px, py) = layout.world_to_px(x, z);
            let c = size as f32 * 0.5;
            let r = (px - c).hypot(py - c) * MINIMAP_UNITS as f32 / size as f32;
            assert!(
                r <= MINIMAP_CIRCLE_R - MINIMAP_ICON_MARGIN + 1.0e-3,
                "({x}, {z}) drawn {r} units out"
            );
        }
        // A small central map is not shrunk.
        let small = MapLayout::minimap(512, 256.0, 256.0, &[(-60.0, -60.0), (60.0, 60.0)]);
        assert_eq!(small, MapLayout::fit(512, 256.0, 256.0));
    }

    #[test]
    fn tactical_map_is_1024_and_upscales_the_retail_plate_bilinearly() {
        const { assert!(TACTICAL_TEX_SIZE >= 1024) };
        let layout = MapLayout::tactical(544.0, 608.0);
        assert_eq!(layout.size, TACTICAL_TEX_SIZE);
        // 2x2 source: black left column, white right column.
        let src = PlateSource {
            width: 2,
            height: 2,
            rgba: vec![
                0, 0, 0, 255, 255, 255, 255, 255, //
                0, 0, 0, 255, 255, 255, 255, 255,
            ],
            playable: PlateRect::whole(2, 2),
        };
        let base = build_base(&layout, &src);
        assert_eq!(base.len(), TACTICAL_TEX_SIZE * TACTICAL_TEX_SIZE * 4);
        let image = map_image(base.clone(), layout.size);
        assert_eq!(
            image.texture_descriptor.size.width as usize,
            TACTICAL_TEX_SIZE
        );
        assert_eq!(
            image.texture_descriptor.size.height as usize,
            TACTICAL_TEX_SIZE
        );
        let row = 512;
        // Side bars are letterbox.
        assert_eq!(rgb_at(&base, TACTICAL_TEX_SIZE, 2, row), LETTERBOX_RGB);
        // Across the rect the plate ramps smoothly (bilinear), not in two flat blocks.
        let (x0, _) = layout.world_to_px(-272.0, 0.0);
        let (x1, _) = layout.world_to_px(272.0, 0.0);
        let mut prev = 0u8;
        let mut levels = HashSet::new();
        for x in (x0.ceil() as usize)..(x1.floor() as usize) {
            let v = rgb_at(&base, TACTICAL_TEX_SIZE, x, row)[0];
            assert!(v >= prev, "monotonic ramp at x={x}");
            prev = v;
            levels.insert(v);
        }
        assert!(levels.len() > 100, "{} grey levels", levels.len());
    }

    // ---- territory -----------------------------------------------------------------

    /// Three vertical sectors over a square map: 1 | 2 | 3.
    fn three_sector_layer() -> (MapLayout, TerritoryLayer) {
        let layout = MapLayout::tactical(300.0, 300.0);
        let grid = TerritoryGrid {
            width: 3,
            height: 1,
            sectors: vec![1, 2, 3],
        };
        let layer = build_territory_layer(Some(&grid), &layout);
        (layout, layer)
    }

    fn first_x_of(layer: &TerritoryLayer, size: usize, row: usize, sector: u8) -> usize {
        (0..size)
            .find(|&x| layer.sectors[row * size + x] == sector)
            .expect("sector on the row")
    }

    fn owned(team: u8, supplied: bool) -> SectorStyle {
        SectorStyle {
            owner: Some(team),
            supplied,
            ..SectorStyle::default()
        }
    }

    #[test]
    fn sector_lut_follows_the_territory_grid_on_both_canvases() {
        let grid = TerritoryGrid {
            width: 2,
            height: 1,
            sectors: vec![1, 2],
        };
        for layout in [
            MapLayout::minimap(256, 200.0, 100.0, &[]),
            MapLayout::tactical(200.0, 100.0),
        ] {
            let n = layout.size;
            let layer = build_territory_layer(Some(&grid), &layout);
            assert_eq!(layer.sectors.len(), n * n);
            assert_eq!(layer.present, vec![1, 2]);
            let mid = n / 2;
            assert_eq!(layer.sectors[mid * n + 1], 1);
            assert_eq!(layer.sectors[mid * n + n / 2 - 2], 1);
            assert_eq!(layer.sectors[mid * n + n / 2 + 2], 2);
            assert_eq!(layer.sectors[mid * n + n - 2], 2);
            // 200 x 100 letterboxes top and bottom: no territory there.
            assert_eq!(layer.sectors[n / 2], 0);
            assert_eq!(layer.sectors[(n - 1) * n + n / 2], 0);
        }
    }

    /// Signed texels from the vertical contour at world `x` to texel column `px`'s centre.
    fn texels_from(layout: &MapLayout, wx: f32, px: usize) -> f32 {
        px as f32 + 0.5 - layout.world_to_px(wx, 0.0).0
    }

    fn close(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter()
            .zip(b)
            .all(|(x, y)| (*x as i32 - y as i32).abs() <= 2)
    }

    #[test]
    fn friendly_and_enemy_sectors_get_their_tint_and_solid_borders() {
        let (layout, layer) = three_sector_layer();
        let n = layout.size;
        let mut styles = [SectorStyle::default(); 256];
        styles[1] = owned(0, true);
        styles[2] = owned(1, true);
        let base = vec![100u8; n * n * 4];
        let mut buf = base.clone();
        paint_territory_plate(&mut buf, n, &layer, &styles, 0, false);

        let row = n / 2;
        let x2 = first_x_of(&layer, n, row, 2);
        let x3 = first_x_of(&layer, n, row, 3);
        // Interiors: retail #508CC8 wash for ours, #FF0000 for theirs, a barely-there
        // light lift on neutral ground.
        let ours = blend_rgb([100; 3], FRIENDLY_TINT, FRIENDLY_TINT_ALPHA);
        assert_eq!(rgb_at(&buf, n, x2 / 2, row), ours);
        assert_eq!(
            rgb_at(&buf, n, (x2 + x3) / 2, row),
            blend_rgb([100; 3], ENEMY_TINT, ENEMY_TINT_ALPHA)
        );
        let neutral = blend_rgb([100; 3], NEUTRAL_TINT, NEUTRAL_TINT_ALPHA);
        assert_eq!(rgb_at(&buf, n, (x3 + n) / 2, row), neutral);
        assert!(
            neutral.iter().all(|&v| (100..=110).contains(&v)),
            "subtle: {neutral:?}"
        );
        // The front line is two-tone: solid blue on our side, solid red on theirs. Texels
        // within `band - 0.5` of the contour are solid; past that the line fades out
        // over one texel, and the texel straddling the contour mixes the two.
        let band = border_band(&layout);
        assert!(band >= 2.0, "the 1024 map draws a thick band");
        let (mut blue, mut red, mut rim) = (0, 0, 0);
        for x in x2 - 6..x2 + 6 {
            let d = texels_from(&layout, -50.0, x);
            let p = rgb_at(&buf, n, x, row);
            if (-(band - 0.5)..=-0.5).contains(&d) {
                assert!(close(p, FRIENDLY_BORDER), "x={x} d={d} {p:?}");
                blue += 1;
            } else if (0.5..=band - 0.5).contains(&d) {
                assert!(close(p, ENEMY_BORDER), "x={x} d={d} {p:?}");
                red += 1;
            } else if d.abs() < 0.5 {
                assert!(p[0] > 60 && p[2] > 60, "x={x}: blue and red mix {p:?}");
            } else if d.abs() < band + 0.5 {
                rim += 1;
            }
        }
        assert!(
            blue >= 1 && red >= 1 && rim >= 1,
            "{blue} blue, {red} red, {rim} rim"
        );
        // Enemy | neutral: red on theirs, crisp light line on the neutral side.
        for x in x3 - 4..x3 + 4 {
            let d = texels_from(&layout, 50.0, x);
            let p = rgb_at(&buf, n, x, row);
            if (-(band - 0.5)..=-0.5).contains(&d) {
                assert!(close(p, ENEMY_BORDER), "x={x} {p:?}");
            } else if (0.5..=band - 0.5).contains(&d) {
                assert!(close(p, NEUTRAL_BORDER), "x={x} {p:?}");
            }
        }
        // A dark halo just outside the line: darker than the wash, not a line colour.
        let halo_x = (0..x2)
            .rev()
            .find(|&x| texels_from(&layout, -50.0, x) <= -(band + 0.5))
            .unwrap();
        let h = rgb_at(&buf, n, halo_x, row);
        assert!(
            h.iter().zip(ours).all(|(a, b)| *a < b),
            "halo {h:?} vs wash {ours:?}"
        );
        // Every row of the boundary is drawn the same way, not just one.
        let profile = |y: usize| -> Vec<[u8; 3]> {
            (x2 - 5..x2 + 5).map(|x| rgb_at(&buf, n, x, y)).collect()
        };
        for y in (0..n).step_by(37) {
            assert_eq!(profile(y), profile(row), "y={y}");
        }
    }

    /// A 2 m staircase in the `TRTY` grid draws as a smooth rounded border on the
    /// tactical map: the contour slides about a texel per row instead of jumping a
    /// whole cell every cell, and every row's line has anti-aliased rims.
    #[test]
    fn staircase_sector_borders_are_smooth_on_the_tactical_map() {
        let cells = 64usize;
        let sectors: Vec<u8> = (0..cells * cells)
            .map(|i| if i % cells >= i / cells { 1 } else { 2 })
            .collect();
        let grid = TerritoryGrid {
            width: cells,
            height: cells,
            sectors,
        };
        let layout = MapLayout::tactical(128.0, 128.0);
        let n = layout.size;
        let layer = build_territory_layer(Some(&grid), &layout);
        let contour = |at: &dyn Fn(usize) -> u8| (0..n).find(|&x| at(x) == 1).unwrap();
        let smooth_x: Vec<usize> = (100..900)
            .map(|y| contour(&|x| layer.sectors[y * n + x]))
            .collect();
        let raw_x: Vec<usize> = (100..900)
            .map(|y| {
                contour(&|x| {
                    let (wx, wz) = layout.px_to_world(x as f32 + 0.5, y as f32 + 0.5);
                    grid.sector_at_world(wx, wz, 128.0, 128.0)
                })
            })
            .collect();
        let jump = |xs: &[usize]| {
            xs.windows(2)
                .map(|p| (p[1] as i32 - p[0] as i32).abs())
                .max()
                .unwrap()
        };
        assert!(jump(&raw_x) >= 10, "the raw grid steps a whole 2 m cell");
        assert!(jump(&smooth_x) <= 2, "the rounded border slides smoothly");

        let mut styles = [SectorStyle::default(); 256];
        styles[1] = owned(0, true);
        styles[2] = owned(1, true);
        let mut buf = vec![100u8; n * n * 4];
        paint_territory_plate(&mut buf, n, &layer, &styles, 0, false);
        let solid = [
            FRIENDLY_BORDER,
            ENEMY_BORDER,
            blend_rgb([100; 3], FRIENDLY_TINT, FRIENDLY_TINT_ALPHA),
            blend_rgb([100; 3], ENEMY_TINT, ENEMY_TINT_ALPHA),
        ];
        for (k, y) in (100..900).step_by(53).enumerate() {
            let cx = smooth_x[y - 100];
            let partial = (cx - 8..cx + 8)
                .filter(|&x| !solid.contains(&rgb_at(&buf, n, x, y)))
                .count();
            assert!(partial >= 3, "row {y} ({k}): anti-aliased texels {partial}");
        }
    }

    #[test]
    fn swapping_the_local_team_swaps_friendly_and_enemy_colours() {
        let (layout, layer) = three_sector_layer();
        let n = layout.size;
        let mut styles = [SectorStyle::default(); 256];
        styles[1] = owned(0, true);
        let mut buf = vec![100u8; n * n * 4];
        paint_territory_plate(&mut buf, n, &layer, &styles, 1, false);
        let row = n / 2;
        let x2 = first_x_of(&layer, n, row, 2);
        assert_eq!(
            rgb_at(&buf, n, x2 / 2, row),
            blend_rgb([100; 3], ENEMY_TINT, ENEMY_TINT_ALPHA)
        );
        assert_eq!(rgb_at(&buf, n, x2 - 1, row), ENEMY_BORDER);
    }

    /// Ours and theirs in the four palettes: the washes, the front line and the plate's key.
    #[test]
    fn territory_follows_the_colorblind_palette() {
        use crate::accessibility::{ColorPalette, side_rgb, with_palette};
        let (layout, layer) = three_sector_layer();
        let n = layout.size;
        let mut styles = [SectorStyle::default(); 256];
        styles[1] = owned(0, true);
        styles[2] = owned(1, true);
        let row = n / 2;
        let (x2, x3) = (first_x_of(&layer, n, row, 2), first_x_of(&layer, n, row, 3));
        let mut keys = HashSet::new();
        for palette in ColorPalette::ALL {
            with_palette(palette, || {
                let mut buf = vec![100u8; n * n * 4];
                paint_territory_plate(&mut buf, n, &layer, &styles, 0, false);
                let (ours, theirs) = (side_rgb(true).unwrap_or(FRIENDLY_TINT), side_rgb(false).unwrap_or(ENEMY_TINT));
                assert_eq!(rgb_at(&buf, n, x2 / 2, row), blend_rgb([100; 3], ours, FRIENDLY_TINT_ALPHA), "{palette:?}");
                assert_eq!(rgb_at(&buf, n, (x2 + x3) / 2, row), blend_rgb([100; 3], theirs, ENEMY_TINT_ALPHA), "{palette:?}");
                assert_eq!((border_rgb(styles[1], 0), border_rgb(styles[2], 0)), (ours, theirs), "{palette:?}");
                // Seen from the other side the colours change places.
                assert_eq!((border_rgb(styles[1], 1), border_rgb(styles[2], 1)), (theirs, ours), "{palette:?}");
                assert!(keys.insert(plate_key(&styles, &[1, 2], 0, false)), "{palette:?}: a cached plate is kept");
            });
        }
    }

    #[test]
    fn owned_but_unsupplied_sectors_read_as_cutoff() {
        assert_eq!(SectorTone::of(owned(0, true), 0), SectorTone::Friendly);
        assert_eq!(
            SectorTone::of(owned(0, false), 0),
            SectorTone::FriendlyCutoff
        );
        assert_eq!(SectorTone::of(owned(1, true), 0), SectorTone::Enemy);
        assert_eq!(SectorTone::of(owned(1, false), 0), SectorTone::EnemyCutoff);
        assert_eq!(
            SectorTone::of(SectorStyle::default(), 0),
            SectorTone::Neutral
        );
        assert!(SectorTone::FriendlyCutoff.is_cutoff() && SectorTone::EnemyCutoff.is_cutoff());
        assert!(!SectorTone::Friendly.is_cutoff() && !SectorTone::Neutral.is_cutoff());
        // A supply change repaints the cached plate.
        let mut styles = [SectorStyle::default(); 256];
        styles[1] = owned(0, true);
        let supplied = plate_key(&styles, &[1], 0, false);
        styles[1].supplied = false;
        assert_ne!(supplied, plate_key(&styles, &[1], 0, false));
    }

    #[test]
    fn cutoff_sectors_get_a_warning_hatch_and_a_pulsing_dashed_border() {
        let (layout, layer) = three_sector_layer();
        let n = layout.size;
        let mut styles = [SectorStyle::default(); 256];
        styles[1] = owned(0, true);
        styles[2] = owned(0, false);
        let mut plate = vec![100u8; n * n * 4];
        paint_territory_plate(&mut plate, n, &layer, &styles, 0, false);
        let row = n / 2;
        let x2 = first_x_of(&layer, n, row, 2);
        let x3 = first_x_of(&layer, n, row, 3);

        // Hatch: interior texels split into amber stripes and a faint owner wash, with
        // anti-aliased stripe edges in between.
        let wash_f = mix_rgb([100.0; 3], rgb_f(FRIENDLY_TINT), CUTOFF_TINT_ALPHA);
        let round = |c: [f32; 3]| c.map(|v| v.round() as u8);
        let wash = round(wash_f);
        let stripe = round(mix_rgb(wash_f, rgb_f(CUTOFF_HATCH), CUTOFF_HATCH_ALPHA));
        let (mut seen_wash, mut seen_stripe, mut seen_edge) = (0, 0, 0);
        for x in x2 + 8..x3 - 8 {
            let p = rgb_at(&plate, n, x, row);
            if p == wash {
                seen_wash += 1;
            } else if p == stripe {
                seen_stripe += 1;
            } else {
                for c in 0..3 {
                    let (lo, hi) = (wash[c].min(stripe[c]), wash[c].max(stripe[c]));
                    assert!(
                        (lo..=hi).contains(&p[c]),
                        "cutoff texel {p:?} at x={x} outside wash..stripe"
                    );
                }
                seen_edge += 1;
            }
        }
        assert!(
            seen_stripe > 20 && seen_wash > 40 && seen_edge > 10,
            "{seen_stripe} stripe / {seen_wash} wash / {seen_edge} edge"
        );

        // Dashes: along the vertical boundary, on and off in turn; amber at pulse 0,
        // red at pulse 1. The supplied neighbour keeps its solid blue.
        let band = border_band(&layout);
        let solid_cut = (x2..x2 + 4)
            .find(|&x| (0.5..=band - 0.5).contains(&texels_from(&layout, -50.0, x)))
            .unwrap();
        let solid_ours = (x2 - 4..x2)
            .find(|&x| (-(band - 0.5)..=-0.5).contains(&texels_from(&layout, -50.0, x)))
            .unwrap();
        for (pulse, want) in [(0.0, CUTOFF_DASH_AMBER), (1.0, CUTOFF_DASH_RED)] {
            let mut buf = plate.clone();
            paint_cutoff_dashes(&mut buf, n, &layer, &styles, 0, pulse, 0);
            let mut on = 0;
            let mut off = 0;
            for y in 0..n {
                match rgb_at(&buf, n, solid_cut, y) {
                    c if c == want => on += 1,
                    c if c == BORDER_HALO_RGB => off += 1,
                    c => panic!("cutoff border texel {c:?} at y={y}"),
                }
                assert!(close(rgb_at(&buf, n, solid_ours, y), FRIENDLY_BORDER));
            }
            assert!(on > n / 3 && off > n / 3, "dashed: {on} on, {off} off");
        }
        // Marching: a different phase moves the dashes.
        let mut a = plate.clone();
        let mut b = plate.clone();
        paint_cutoff_dashes(&mut a, n, &layer, &styles, 0, 0.0, 0);
        paint_cutoff_dashes(&mut b, n, &layer, &styles, 0, 0.0, 16);
        assert_ne!(a, b);
    }

    #[test]
    fn capture_blink_washes_the_sector() {
        let (layout, layer) = three_sector_layer();
        let n = layout.size;
        let mut styles = [SectorStyle::default(); 256];
        styles[3].contested = true;
        let mut buf = vec![100u8; n * n * 4];
        paint_territory_plate(&mut buf, n, &layer, &styles, 0, true);
        let row = n / 2;
        let x3 = first_x_of(&layer, n, row, 3);
        assert_eq!(
            rgb_at(&buf, n, (x3 + n) / 2, row),
            blend_rgb([100; 3], [255, 220, 64], 0.30)
        );
    }

    #[test]
    fn bezel_mask_scales_with_the_texture() {
        for n in [256usize, 512, 1024] {
            let mut buf = vec![255u8; n * n * 4];
            apply_circular_mask(&mut buf, n);
            let (c, scale) = (n as f32 * 0.5, n as f32 / 256.0);
            for (i, texel) in buf.as_chunks::<4>().0.iter().enumerate() {
                let dist = ((i % n) as f32 + 0.5 - c).hypot((i / n) as f32 + 0.5 - c);
                let shown = ((MINIMAP_CIRCLE_R * scale - dist) / (MINIMAP_CIRCLE_FEATHER * scale)).clamp(0.0, 1.0) * 255.0;
                assert!((f32::from(texel[3]) - shown).abs() <= 1.0, "{n}: texel {i} shows {} for {shown}", texel[3]);
                assert!(texel[0] == 255 || shown == 0.0, "{n}: texel {i} keeps its colour");
            }
            assert_eq!(&buf[..4], [0; 4], "corner punched out");
        }
    }

    // ---- graphics quality ----------------------------------------------------------

    /// A map with a retail plate of 4 × 4 patches in as many shades, starts in its corners.
    fn plate_map() -> (ScenarioMap, RgbaImage) {
        let mut map = crate::fog::tests::flat_map();
        (map.info.playable_width, map.info.playable_height) = (320.0, 240.0);
        let rgba = (0..64 * 64usize).flat_map(|i| [(i % 64 / 16 * 60) as u8, (i / 64 / 16 * 60) as u8, 90, 255]).collect();
        (map, RgbaImage { width: 64, height: 64, rgba })
    }

    #[test]
    fn the_bezel_is_as_sharp_as_the_graphics_quality_and_every_place_stays_where_it_was() {
        use crate::graphics_presets::GraphicsQuality;
        let (map, plate) = plate_map();
        let mut images = Assets::<Image>::default();
        let sizes = [(GraphicsQuality::UltraLow, 256usize), (GraphicsQuality::Low, 256), (GraphicsQuality::Medium, 512), (GraphicsQuality::High, 1024)];
        let mut states = Vec::new();
        for (quality, px) in sizes {
            let state = init_minimap_state(&map, Some(&plate), quality.profile().minimap_px, &mut images);
            let image = images.get(&state.image_handle).unwrap();
            assert_eq!((image.width() as usize, image.height() as usize), (px, px), "{quality:?}");
            // With its smaller copies: 256 has none, 1024 two.
            assert_eq!(image.texture_descriptor.mip_level_count as usize, (px / 256).ilog2() as usize + 1);
            assert_eq!(crate::engine_helpers::pixels(image).len(), (0..3).map(|l| px >> l).filter(|n| *n >= 256).map(|n| n * n * 4).sum::<usize>());
            assert_eq!(images.get(&state.tactical_handle).unwrap().width() as usize, TACTICAL_TEX_SIZE);
            states.push(state);
        }
        for (x, z) in [(0.0, 0.0), (-160.0, -120.0), (160.0, 120.0), (-37.5, 81.25), (149.0, -3.0)] {
            let coarse = &states[0].minimap.layout;
            let (u, v) = { let at = coarse.world_to_px(x, z); (at.0 / 256.0, at.1 / 256.0) };
            for state in &states {
                let layout = &state.minimap.layout;
                let (px, py) = layout.world_to_px(x, z);
                let n = layout.size as f32;
                assert!((px / n - u).abs() < 1e-5 && (py / n - v).abs() < 1e-5, "({x}, {z}) moved at {n}");
                let (bx, bz) = layout.uv_to_world(u, v);
                assert!((bx - x).abs() < 1e-3 && (bz - z).abs() < 1e-3, "a click there hits ({bx}, {bz}) at {n}");
            }
        }
        // The terrain under a place is the same patch, and icons keep their size on screen.
        for (x, z) in [(-140.0, -100.0), (20.0, 30.0), (130.0, -30.0)] {
            let shade = |state: &MinimapState| {
                let layout = &state.minimap.layout;
                let (px, py) = layout.world_to_px(x, z);
                rgb_at(&state.minimap.base, layout.size, px as usize, py as usize)
            };
            assert!(states.iter().all(|s| close(shade(s), shade(&states[0]))), "({x}, {z})");
        }
        for state in &states {
            assert_eq!(state.minimap.layout.icon_scale(), state.minimap.layout.size as f32 / 256.0);
        }
    }

    #[test]
    fn a_new_graphics_quality_changes_the_minimap_in_the_middle_of_a_match() {
        let (map, plate) = plate_map();
        let mut images = Assets::<Image>::default();
        for plate in [Some(&plate), None] {
            let mut state = init_minimap_state(&map, plate, 256, &mut images);
            let handle = state.image_handle.clone();
            for px in [1024, 512, 256] {
                state.resize_bezel(px, &map, &mut images);
                let fresh = init_minimap_state(&map, plate, px, &mut images);
                assert_eq!(state.minimap.layout, fresh.minimap.layout);
                let shown = |s: &MinimapState| images.get(&s.image_handle).unwrap();
                assert_eq!((shown(&state).width(), &shown(&state).data), (px as u32, &shown(&fresh).data));
                assert_eq!(state.image_handle, handle, "the screen keeps its picture");
            }
            state.reload_for_map(&map, plate, &mut images);
            assert_eq!((state.minimap.layout.size, state.image_handle == handle), (256, true));
        }
    }

    #[test]
    fn the_smaller_copies_are_the_same_picture() {
        let n = 1024usize;
        let mut rgba: Vec<u8> = (0..n * n).flat_map(|i| [(i % n / 4) as u8, (i / n / 4) as u8, 7, 255]).collect();
        append_mips(&mut rgba, n);
        let quarter = &rgba[(n * n + n * n / 4) * 4..];
        assert_eq!(quarter.len(), 256 * 256 * 4);
        for (x, y) in [(0, 0), (255, 255), (17, 201)] {
            assert_eq!(rgb_at(quarter, 256, x, y), [x as u8, y as u8, 7]);
        }
    }

    /// How long the maps take to make at a map load and to draw anew, on the largest retail
    /// map's territory. Only an optimised build says anything:
    /// `cargo test --release -p poz2-render the_minimap_costs -- --ignored --nocapture`.
    #[test]
    #[ignore = "a timing, for a release build"]
    fn the_minimap_costs_little_at_every_quality() {
        use std::time::Instant;
        let (mut map, _) = plate_map();
        (map.info.playable_width, map.info.playable_height) = (608.0, 544.0);
        // Twenty sectors with ragged borders on the 2 m grid.
        let (w, h) = (304usize, 272usize);
        let sector = |x: usize, y: usize| 1 + ((x + y / 7 % 5) * 5 / (w + 5) + (y + x / 9 % 6) * 4 / (h + 6) * 5) as u8;
        map.territory = Some(TerritoryGrid { width: w, height: h, sectors: (0..w * h).map(|i| sector(i % w, i / w)).collect() });
        let plate = RgbaImage { width: 1024, height: 1024, rgba: (0..1024 * 1024 * 4u32).map(|i| (i * 31 % 251) as u8).collect() };
        for px in [256, 512, 1024] {
            for plate in [Some(&plate), None] {
                let mut images = Assets::<Image>::default();
                let start = Instant::now();
                let mut state = init_minimap_state(&map, plate, px, &mut images);
                let load = start.elapsed();
                let canvas = &mut state.minimap;
                let mut styles = [SectorStyle::default(); 256];
                for (i, style) in styles.iter_mut().enumerate() {
                    *style = owned((i % 2) as u8, i % 5 != 0);
                }
                let start = Instant::now();
                let mut painted = canvas.base.clone();
                paint_territory_plate(&mut painted, px, &canvas.territory, &styles, 0, false);
                let paint = start.elapsed();
                let start = Instant::now();
                let mut frame = painted.clone();
                paint_cutoff_dashes(&mut frame, px, &canvas.territory, &styles, 0, 0.5, 3);
                canvas.upload(frame, &mut images);
                let redraw = start.elapsed();
                println!("{px} (retail plate: {}): load {load:.1?}, territory {paint:.1?}, redraw {redraw:.1?}", plate.is_some());
                assert!(load.as_millis() < 100 && paint.as_millis() < 20 && redraw.as_millis() < 10, "{px}");
            }
        }
    }

    fn rgb_at(buf: &[u8], size: usize, x: usize, y: usize) -> [u8; 3] {
        let i = (y * size + x) * 4;
        [buf[i], buf[i + 1], buf[i + 2]]
    }

    fn blend_rgb(base: [u8; 3], tint: [u8; 3], alpha: f32) -> [u8; 3] {
        let mut out = [0u8; 3];
        for c in 0..3 {
            let mixed = base[c] as f32 * (1.0 - alpha) + tint[c] as f32 * alpha;
            out[c] = mixed.round().clamp(0.0, 255.0) as u8;
        }
        out
    }

    /// Over the amber cut-off hatch the ring of a point that is being taken keeps its dark
    /// track and a bright arc, blink or no blink.
    #[test]
    fn capture_circle_stays_crisp_over_a_cut_off_hatch() {
        let size = 64usize;
        let mut buf = vec![0u8; size * size * 4];
        // Fill with the two hatch stripe colours the plate paints in a cut-off sector.
        let wash = blend_rgb([60, 70, 52], FRIENDLY_TINT, CUTOFF_TINT_ALPHA);
        let stripe = blend_rgb(wash, CUTOFF_HATCH, CUTOFF_HATCH_ALPHA);
        for y in 0..size {
            for x in 0..size {
                let rgb = if ((x + y) / 2).is_multiple_of(3) {
                    stripe
                } else {
                    wash
                };
                let i = (y * size + x) * 4;
                buf[i..i + 3].copy_from_slice(&rgb);
                buf[i + 3] = 255;
            }
        }
        let before = buf.clone();
        let (cx, cy, r) = (32i32, 32i32, 14i32);
        {
            let mut c = Canvas {
                buf: &mut buf,
                size,
            };
            draw_capture_circle(
                &mut c,
                cx,
                cy,
                r,
                1,
                CaptureLook {
                    cap_team: Some(0),
                    progress: 0.5,
                    blink_on: false,
                    ..CaptureLook::default()
                },
            );
        }
        let lum = |p: [u8; 3]| p[0] as u32 + p[1] as u32 + p[2] as u32;
        let hatch_min = lum(stripe).min(lum(wash));
        // Walk the ring: half of it is the arc, the rest and the edge just outside are
        // darker than any hatch texel.
        let mut arc = 0;
        let mut dark_edge = 0;
        for step in 0..96 {
            let a = step as f32 / 96.0 * std::f32::consts::TAU;
            let on = |rr: f32| {
                let x = (cx as f32 + a.sin() * rr).round() as usize;
                let y = (cy as f32 - a.cos() * rr).round() as usize;
                rgb_at(&buf, size, x, y)
            };
            if on(r as f32 - 0.4) == capture_team_rgb(Some(true)) {
                arc += 1;
            }
            if lum(on(r as f32 + 1.0)) + 60 < hatch_min {
                dark_edge += 1;
            }
        }
        assert!((40..=56).contains(&arc), "the arc on the ring: {arc}/96");
        assert!(dark_edge >= 80, "dark edge around the ring: {dark_edge}/96");
        // The centre and far texels are untouched.
        assert_eq!(rgb_at(&buf, size, 32, 32), rgb_at(&before, size, 32, 32));
        assert_eq!(rgb_at(&buf, size, 2, 2), rgb_at(&before, size, 2, 2));
    }

    #[test]
    fn capture_progress_arc_uses_the_capturing_team_colour() {
        let size = 48usize;
        let mut buf = vec![0u8; size * size * 4];
        {
            let mut c = Canvas {
                buf: &mut buf,
                size,
            };
            draw_capture_circle(
                &mut c,
                24,
                24,
                12,
                1,
                CaptureLook {
                    owner: None,
                    cap_team: Some(1),
                    progress: 0.5,
                    blink_on: false,
                    ..CaptureLook::default()
                },
            );
        }
        // East (a quarter turn clockwise from north) is inside the half sweep: red.
        assert_eq!(rgb_at(&buf, size, 24 + 12, 24), capture_team_rgb(Some(false)));
        // West (three quarters) is past the sweep: dash or dark gap, never red.
        assert_ne!(rgb_at(&buf, size, 24 - 12, 24), capture_team_rgb(Some(false)));
    }

    /// M35 (JD's playtest): decapping an enemy point drains the arc in the owner's red;
    /// once neutral, the capper's blue arc fills.
    #[test]
    fn m35_decap_arc_keeps_the_owner_colour_until_neutral() {
        let size = 48usize;
        let draw = |owner: Option<u8>, cap: Option<u8>, progress: f32| {
            let mut buf = vec![0u8; size * size * 4];
            {
                let mut c = Canvas {
                    buf: &mut buf,
                    size,
                };
                draw_capture_circle(
                    &mut c,
                    24,
                    24,
                    12,
                    1,
                    CaptureLook {
                        owner,
                        cap_team: cap,
                        progress,
                        blink_on: false,
                        ..CaptureLook::default()
                    },
                );
            }
            buf
        };
        // Red-owned, team 0 decapping, half drained: the arc that is left is red.
        let buf = draw(Some(1), Some(0), 0.5);
        assert_eq!(rgb_at(&buf, size, 24 + 12, 24), capture_team_rgb(Some(false)));
        assert_ne!(rgb_at(&buf, size, 24 + 12, 24), capture_team_rgb(Some(true)));
        // Past the remaining hold: no arc colour at all.
        assert_ne!(rgb_at(&buf, size, 24 - 12, 24), capture_team_rgb(Some(false)));
        // Neutral, team 0 capping: blue fills.
        let buf = draw(None, Some(0), 0.5);
        assert_eq!(rgb_at(&buf, size, 24 + 12, 24), capture_team_rgb(Some(true)));
    }

    /// M35 (JD: "base structures should allow for a rally point"): with only a friendly
    /// production building selected, a minimap right click sets its rally point.
    #[test]
    fn m35_minimap_right_click_sets_the_selected_buildings_rally_point() {
        let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let hq = world
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.hp > 0.0)
            .map(|b| b.id)
            .expect("own HQ");
        let mut ctrl = PlayerControlState::default();
        assert_eq!(minimap_rally_order(&world, 0, &ctrl, 5.0, -6.0), None, "nothing selected");
        ctrl.selected_building = Some(hq);
        let cmd = minimap_rally_order(&world, 0, &ctrl, 5.0, -6.0).expect("rally order");
        assert_eq!(
            cmd,
            SimCommand::SetBuildingRallyPoint {
                building_id: hq,
                x: 5.0,
                z: -6.0
            }
        );
        world.apply_commands(0, &[cmd]);
        let b = world.buildings.iter().find(|b| b.id == hq).unwrap();
        assert_eq!(b.rally_point, Some((5.0, -6.0)));
        // A point off the map is pulled inside it.
        let far = minimap_rally_order(&world, 0, &ctrl, 1.0e4, 0.0).unwrap();
        let (x, _) = crate::input::building_rally_target(&far).unwrap();
        assert!(x < world.playable_width * 0.5);
        // Squads selected: the right click stays a squad order.
        ctrl.selected.insert(1);
        assert_eq!(minimap_rally_order(&world, 0, &ctrl, 5.0, -6.0), None);
    }

    /// An enemy base is on the map once it has been scouted, and stays there in the fog.
    #[test]
    fn the_map_shows_an_enemy_base_only_once_it_is_scouted() {
        let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        world.points.clear();
        world.squads.clear();
        world.step();
        let hq = world.buildings.iter().find(|b| b.owner == 1 && b.kind == BuildingKind::Hq).expect("an enemy HQ");
        let (x, z) = (hq.x, hq.z);
        const SIZE: usize = 256;
        let layout = MapLayout::fit(SIZE, world.playable_width, world.playable_height);
        let nobody = HashSet::new();
        let shown = |world: &SimWorld, viewer: Option<u8>| {
            let scene = Scene {
                world,
                visible_ids: &nobody,
                viewer,
                flashes: &[],
                squad_alerts: &[],
                now_secs: 0.0,
                pings: None,
                typed_pings: &[],
                telestrator: None,
                selected: &nobody,
                select_box: None,
                local_pid: 0,
                local_team: 0,
                friendly_team: 0,
                blink_on: false,
                select_pulse: 0.0,
                pulse: 0.0,
                dash_phase: 0,
                camera: None,
                blips: &[],
                sweep: 0.0,
                patrols: &[],
                aim: None,
                icon_size: 1.0,
            };
            let mut buf = vec![0u8; SIZE * SIZE * 4];
            draw_scene(&mut Canvas { buf: &mut buf, size: SIZE }, &layout, &scene, 0.0, &mut GlyphSheet::default());
            let (px, py) = layout.world_to_px(x, z);
            rgb_at(&buf, SIZE, px.round() as usize, py.round() as usize) != [0, 0, 0]
        };
        assert!(!shown(&world, Some(0)), "never seen");
        assert!(shown(&world, Some(1)) && shown(&world, None), "its owner and an observer see it");
        let scout = world.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let squad = world.squads.get_mut(&scout).unwrap();
        (squad.x, squad.z) = (x - 14.0, z);
        world.step();
        assert!(shown(&world, Some(0)), "in sight");
        world.squads.clear();
        world.step();
        assert!(!world.is_point_visible_to_team(0, x, z));
        assert!(shown(&world, Some(0)), "remembered");
    }

    /// A turned bezel: what the camera looks at is at its top, a click lands on what is drawn
    /// under it, and what planes circle over is on it.
    #[test]
    fn a_turned_minimap_takes_clicks_where_it_shows_things() {
        use std::f32::consts::{FRAC_PI_2, PI};
        for yaw in [0.0f32, 0.7, FRAC_PI_2, -2.2, PI] {
            // The camera at `yaw` looks along (-sin, -cos) in world x and z.
            let ahead = (-yaw.sin() * 0.3, -yaw.cos() * 0.3);
            let shown = turned(ahead, yaw);
            assert!(shown.0.abs() < 1e-5 && (shown.1 + 0.3).abs() < 1e-5, "{yaw}: ahead is up, got {shown:?}");
            let (u, v) = unturned_uv((0.5 + shown.0, 0.5 + shown.1), yaw);
            assert!((u - 0.5 - ahead.0).abs() < 1e-5 && (v - 0.5 - ahead.1).abs() < 1e-5, "{yaw}");
        }
        let mut world = World::new();
        let picture = world.spawn((MinimapPicture, UiTransform::default())).id();
        world.insert_resource(init_minimap_state(&crate::fog::tests::flat_map(), None, 256, &mut Assets::default()));
        world.spawn(RtsCamera {
            focus: Vec3::ZERO,
            distance: 50.0,
            yaw: 1.2,
            pitch: 1.0,
            bounds_half_x: 200.0,
            bounds_half_z: 200.0,
            base_elevation: 0.0,
        });
        let mut turn = |on: bool| {
            world.insert_resource(crate::lobby::GameOptions { minimap_turns: on, ..default() });
            bevy::ecs::system::RunSystemOnce::run_system_once(&mut world, turn_minimap).unwrap();
            (world.resource::<MinimapState>().turn, world.get::<UiTransform>(picture).unwrap().rotation)
        };
        assert_eq!(turn(false), (0.0, Rot2::IDENTITY), "north-up unless asked");
        assert_eq!(turn(true), (1.2, Rot2::radians(1.2)));
        assert_eq!(turn(false).0, 0.0);
    }

    /// The overlay's and the second monitor's picture turn with the bezel's and stay in their
    /// frame, and what is under the pointer is what the turned picture shows there.
    #[test]
    fn the_tactical_maps_turn_with_the_minimap_and_stay_in_their_frame() {
        let mut world = World::new();
        let bezel = world.spawn((MinimapPicture, PlaneSky::Bezel, UiTransform::default())).id();
        let placed = UiTransform::from_translation(Val2::px(300.0, 200.0));
        let maps = [0; 2].map(|_| world.spawn((PlaneSky::Tactical, placed)).id());
        world.insert_resource(init_minimap_state(&crate::fog::tests::flat_map(), None, 256, &mut Assets::default()));
        let cam = RtsCamera {
            focus: Vec3::ZERO,
            distance: 50.0,
            yaw: 0.0,
            pitch: 1.0,
            bounds_half_x: 200.0,
            bounds_half_z: 200.0,
            base_elevation: 0.0,
        };
        let cam = world.spawn(cam).id();
        for (turns, yaw) in [(true, 0.0f32), (true, 0.6), (true, std::f32::consts::FRAC_PI_4), (true, -2.5), (false, 0.6)] {
            world.get_mut::<RtsCamera>(cam).unwrap().yaw = yaw;
            world.insert_resource(crate::lobby::GameOptions { minimap_turns: turns, ..default() });
            bevy::ecs::system::RunSystemOnce::run_system_once(&mut world, turn_minimap).unwrap();
            assert_eq!(world.get::<UiTransform>(bezel).unwrap().scale, Vec2::ONE, "the round one fits as it is");
            let mm = world.resource::<MinimapState>();
            for map in maps {
                let tf = *world.get::<UiTransform>(map).unwrap();
                assert_eq!(tf.translation, placed.translation);
                let shown = |x: f32, y: f32| tf.rotation * (Vec2::new(x, y) * tf.scale);
                let corners = [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)].map(|(x, y)| shown(x, y));
                let out = corners.iter().map(|c| c.abs().max_element()).fold(0.0, f32::max);
                assert!((out - 0.5).abs() < 1e-5, "{yaw}: all of it and no smaller than it must be: {out}");
                for (x, z) in [(0.0, 0.0), (70.0, -20.0), (-110.0, 95.0)] {
                    let px = mm.tactical.layout.world_to_px(x, z);
                    let on_picture = Vec2::from(px) / mm.tactical.layout.size as f32 - 0.5;
                    let seen = shown(on_picture.x, on_picture.y) + 0.5;
                    assert!(seen.distance(mm.map_uv(true, x, z)) < 1e-5, "{yaw}");
                    let (u, v) = mm.tactical_uv(seen.into());
                    let (gx, gz) = mm.tactical.layout.uv_to_ground(u, v);
                    assert!((gx - x).hypot(gz - z) < 0.01, "{yaw}: ({x}, {z}) is shown, ({gx}, {gz}) is clicked");
                }
                // What lies before the camera is above its focus.
                let (mid, ahead) = (mm.map_uv(true, 0.0, 0.0), mm.map_uv(true, -yaw.sin() * 40.0, -yaw.cos() * 40.0));
                let up = ahead - mid;
                assert_eq!(up.x.abs() < 1e-5 && up.y < -0.05, turns, "{yaw}: {up}");
            }
        }
    }

    #[test]
    fn planes_and_what_they_circle_over_are_on_the_map() {
        let plane = PlaneOnMap { team: 1 };
        let east = Transform::from_xyz(12.0, 40.0, -6.0).with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        let mark = PlaneMark::of(&plane, &east, 0);
        assert_eq!((mark.at, mark.friendly), ((12.0, -6.0), false));
        assert!(mark.heading.0 > 0.999, "nose to the east");

        let mut w = crate::m20_replay_tests::flat_world(85);
        w.recon_reveals = vec![poz2_sim::ReconReveal { team: 0, x: 20.0, z: -10.0, radius: 75.0, remaining_secs: 60.0 }];
        let mut recon = ReconWatch::default();
        recon.update(&w);
        let seen = |viewer| patrolled_ground(&w, &recon, viewer, 0);
        assert_eq!(seen(Some(0)), [PatrolledGround { at: (20.0, -10.0), radius: 75.0, friendly: true }]);
        assert_eq!(seen(None).len(), 1, "an observer sees it");
        assert!(seen(Some(1)).is_empty(), "the enemy is not told");
    }

    /// Issue #52: the planes that the simulation flies light no lasting circle, so the maps go by
    /// what each of them sees. A loiter rings its target all the while; a pass takes its lane along.
    #[test]
    fn recon_planes_ring_the_ground_they_see() {
        let mut w = crate::m20_replay_tests::flat_world(85);
        let rings = |w: &SimWorld, viewer| {
            let mut recon = ReconWatch::default();
            recon.update(w);
            patrolled_ground(w, &recon, viewer, 0)
        };
        let loiter = w.launch_recon_flight(0, (20.0, -10.0), 75.0, 60.0, "Recon Loiter".into());
        let f = *w.recon_flight(loiter).unwrap();
        for _ in 0..80 {
            w.step();
            let [ring] = rings(&w, Some(0))[..] else { panic!("one ring") };
            assert_eq!((ring.at, ring.friendly), ((20.0, -10.0), true));
            assert_eq!(ring.radius, f.orbit.unwrap().radius_m + f.reveal_radius_m);
        }
        assert!((rings(&w, None)[0].radius - 75.0).abs() < 0.01, "all that was asked for, told to an observer too");
        assert!(rings(&w, Some(1)).is_empty(), "the enemy is not told");

        let mut w = crate::m20_replay_tests::flat_world(85);
        let sees = poz2_sim::commanders::recon_flights::STUKA_RECON_LANE_M;
        let pass = w.launch_recon_flight(0, (20.0, -10.0), sees, 12.0, "Recon Pass".into());
        let mut nearest = f32::MAX;
        while let Some((x, z)) = w.active_aircraft.iter().find(|a| a.id == pass).map(|a| (a.x, a.z)) {
            assert_eq!(rings(&w, Some(0)), [PatrolledGround { at: (x, z), radius: sees, friendly: true }]);
            nearest = nearest.min((x - 20.0).hypot(z + 10.0));
            w.step();
        }
        assert!(nearest < 10.0, "it came no nearer than {nearest} m");
        assert!(rings(&w, None).is_empty(), "and is gone with its plane");
    }

    /// M35: the sector blinks red while its red owner's point is decapped.
    #[test]
    fn m35_sector_blink_follows_the_owner_while_decapping() {
        let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        world.points.clear();
        world.points.push(poz2_sim::CapturePoint {
            id: 9,
            kind: PointKind::Fuel,
            x: 0.0,
            z: 0.0,
            sector_id: 3,
            owner_team: Some(1),
            capture_progress: 0.4,
            capturing_team: Some(0),
            contested: false,
        });
        let styles = sector_styles(&world, &[], None);
        assert_eq!(styles[3].cap_team, Some(1));
        world.points[0].owner_team = None;
        let styles = sector_styles(&world, &[], None);
        assert_eq!(styles[3].cap_team, Some(0));
        // M87: team 1 cannot see the point, so its map does not blink; team 0's does.
        world.squads.clear();
        assert!(!world.is_point_visible_to_team(1, 0.0, 0.0));
        assert!(!sector_styles(&world, &[], Some(1))[3].capturing());
        assert!(sector_styles(&world, &[], Some(0))[3].capturing());
    }

    /// M31: the minimap and tactical map shade owned sectors in the retail colours
    /// (`#508CC8` ours, `#FF0000` theirs), translucent over the terrain, with crisp
    /// solid borders of the same colour; the 3D battlefield draws only the borders.
    #[test]
    fn minimap_shades_owned_sectors_in_retail_team_colours() {
        assert_eq!(FRIENDLY_TINT, [0x50, 0x8C, 0xC8]);
        assert_eq!(ENEMY_TINT, [0xFF, 0x00, 0x00]);
        assert_eq!(FRIENDLY_BORDER, FRIENDLY_TINT);
        assert_eq!(ENEMY_BORDER, ENEMY_TINT);
        assert!((0.2..0.4).contains(&FRIENDLY_TINT_ALPHA));
        assert!((0.2..0.4).contains(&ENEMY_TINT_ALPHA));
        const { assert!(NEUTRAL_TINT_ALPHA < 0.1, "neutral stays subtle") };
        let (layout, layer) = three_sector_layer();
        let n = layout.size;
        let mut styles = [SectorStyle::default(); 256];
        styles[1] = owned(0, true);
        styles[2] = owned(1, true);
        let mut buf = vec![100u8; n * n * 4];
        paint_territory_plate(&mut buf, n, &layer, &styles, 0, false);
        let row = n / 2;
        let x2 = first_x_of(&layer, n, row, 2);
        let x3 = first_x_of(&layer, n, row, 3);
        let ours = rgb_at(&buf, n, x2 / 2, row);
        let theirs = rgb_at(&buf, n, (x2 + x3) / 2, row);
        // Translucent: the terrain still shows, but the hue is the team's.
        assert!(ours[2] > ours[0] + 20 && ours[2] < 200, "{ours:?}");
        assert!(theirs[0] > theirs[1] + 50 && theirs[0] < 255, "{theirs:?}");
    }

    fn alert_world() -> (SimWorld, SquadId, SquadId, SquadId, SquadId) {
        let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        for p in &mut w.players {
            p.resources.manpower = 9000.0;
            p.popcap_max = 500;
        }
        let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let far = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        for (id, x, z) in [
            (a, 0.0, 0.0),
            (b, 10.0, 0.0),
            (far, 60.0, 0.0),
            (foe, 0.0, 40.0),
        ] {
            let sq = w.squads.get_mut(&id).unwrap();
            sq.x = x;
            sq.z = z;
        }
        (w, a, b, far, foe)
    }

    fn hurt(w: &mut SimWorld, id: SquadId) {
        let tick = w.tick;
        let sq = w.squads.get_mut(&id).unwrap();
        sq.current_model_hp = (sq.current_model_hp - 20.0).max(1.0);
        if let Some(hp) = sq.model_hps.first_mut() {
            *hp = (*hp - 20.0).max(1.0);
        }
        sq.last_combat_tick = Some(tick);
    }

    /// A friendly squad that loses health while in combat pings the minimap; a second
    /// squad hit 10 m away feeds the same ping, one 60 m away gets its own, an enemy
    /// taking damage never pings, and pings expire ~3 s after the last hit.
    #[test]
    fn squad_under_attack_pings_trigger_on_damage_and_merge_nearby_hits() {
        let (mut w, a, b, far, foe) = alert_world();
        let (mut alerts, mut vitals) = (Vec::new(), HashMap::new());
        // The first look only records the squads.
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 0.0);
        assert!(alerts.is_empty());
        let friendly = w.squads.values().filter(|sq| sq.team == 0).count();
        assert!(friendly >= 3);
        assert_eq!(vitals.len(), friendly, "friendly squads only");
        assert!(!vitals.contains_key(&foe));
        // Nothing changed: no ping.
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 0.1);
        assert!(alerts.is_empty());
        hurt(&mut w, a);
        assert!(
            w.squads[&a].total_hp() < vitals[&a].hp,
            "the hit lowered total hp"
        );
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 0.2);
        assert_eq!(alerts.len(), 1);
        // A second friendly squad hit 10 m away: still one ping, kept alive.
        hurt(&mut w, b);
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 1.0);
        assert_eq!(alerts.len(), 1, "hits within 15 m merge");
        assert!((alerts[0].last_hit - 1.0).abs() < 1e-6);
        // A squad 60 m away is a separate flank.
        hurt(&mut w, far);
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 1.1);
        assert_eq!(alerts.len(), 2);
        // Suppression alone (an MG pinning a squad) counts as taking fire.
        let tick = w.tick;
        {
            let sq = w.squads.get_mut(&far).unwrap();
            sq.suppression += 0.2;
            sq.last_combat_tick = Some(tick);
        }
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 2.0);
        assert!(
            alerts
                .iter()
                .any(|al| al.x > 50.0 && (al.last_hit - 2.0).abs() < 1e-6)
        );
        // Enemy damage never pings our minimap.
        hurt(&mut w, foe);
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 2.1);
        assert_eq!(alerts.len(), 2);
        // A model lost to an old fight (no recent combat) does not ping.
        {
            let sq = w.squads.get_mut(&a).unwrap();
            sq.last_combat_tick = None;
            sq.models -= 1;
        }
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 2.2);
        assert!((alerts.iter().find(|al| al.x < 20.0).unwrap().last_hit - 1.0).abs() < 1e-6);
        // ~3 s after their last hit the pings are gone.
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 5.5);
        assert!(alerts.is_empty(), "{alerts:?}");
    }

    /// #45: a squad running home pings nobody; hits it took on the way are not news later.
    #[test]
    fn a_retreating_squad_never_pings() {
        let (mut w, a, ..) = alert_world();
        let (mut alerts, mut vitals) = (Vec::new(), HashMap::new());
        w.squads.get_mut(&a).unwrap().retreating = true;
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 0.0);
        hurt(&mut w, a);
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 0.1);
        assert!(alerts.is_empty());
        w.squads.get_mut(&a).unwrap().retreating = false;
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 0.2);
        assert!(alerts.is_empty(), "an old hit");
        hurt(&mut w, a);
        record_squad_alerts(&mut alerts, &mut vitals, &w, 0, 0.3);
        assert_eq!(alerts.len(), 1);
    }

    /// The ping draws crisp red rings that expand and pulse around the squad.
    #[test]
    fn squad_under_attack_ping_draws_pulsing_red_rings() {
        let n = 64usize;
        let red_count = |age: f32, left: f32| -> (usize, i32) {
            let mut buf = vec![40u8; n * n * 4];
            let mut c = Canvas {
                buf: &mut buf,
                size: n,
            };
            draw_squad_alert(&mut c, 32, 32, age, left, 1.0);
            let mut count = 0;
            let mut far = 0;
            for y in 0..n {
                for x in 0..n {
                    let p = rgb_at(&buf, n, x, y);
                    if p[0] > 120 && p[1] < 80 {
                        count += 1;
                        let d = (x as i32 - 32).abs().max((y as i32 - 32).abs());
                        far = far.max(d);
                    }
                }
            }
            (count, far)
        };
        let (a, ra) = red_count(0.0, 3.0);
        let (b, rb) = red_count(SQUAD_ALERT_PULSE_SECS * 0.4, 3.0);
        assert!(a > 10 && b > 10, "{a} {b}");
        assert_ne!(ra, rb, "the rings expand over time ({ra} vs {rb})");
        assert!(ra <= 16 && rb <= 16, "rings stay compact");
        // An expired ping draws nothing.
        assert_eq!(red_count(1.0, 0.0).0, 0);
    }

    // -----------------------------------------------------------------------------------
    // Milestone 41 Lane B: telestrator, typed pings, second-monitor window cleanup.
    // -----------------------------------------------------------------------------------

    use poz2_sim::TacticalPingKind;

    /// A stroke grows only past the 1.5 m step, a click without a drag leaves nothing,
    /// the stroke under the cursor never ages, and a released one holds full colour,
    /// fades over its last 1.5 s and is gone after 8 s.
    #[test]
    fn m41b_telestrator_strokes_go_out_once_and_teammates_strokes_come_in() {
        let mut t = TelestratorState::default();
        let mine = telestrator_color(2);
        t.begin(mine, 0.0, 0.0);
        t.extend(10.0, 0.0);
        t.extend(20.0, 4.0);
        assert!(t.outbox.is_empty(), "nothing goes out while drawing");
        t.finish();
        t.finish();
        let out = t.take_outbox();
        assert_eq!(out, vec![(2, vec![(0.0, 0.0), (10.0, 0.0), (20.0, 4.0)])]);
        assert!(t.take_outbox().is_empty());
        // A click without a drag sends nothing.
        t.begin(mine, 5.0, 5.0);
        t.finish();
        assert!(t.outbox.is_empty());
        // A teammate's stroke shows in their palette colour and is never re-sent.
        assert!(t.add_remote(4, &[(1.0, 1.0), (2.0, 2.0), (f32::NAN, 0.0)]));
        assert!(!t.add_remote(1, &[(1.0, 1.0)]), "one point is no arrow");
        let remote = t.strokes.last().unwrap();
        assert_eq!(remote.color, TELESTRATOR_PALETTE[4]);
        assert_eq!(remote.points.len(), 2);
        t.finish();
        assert!(t.outbox.is_empty());
        assert_eq!(telestrator_color_index(TELESTRATOR_PALETTE[5]), 5);
        // The outbox is capped while no session drains it.
        for i in 0..20 {
            t.begin(mine, 0.0, i as f32 * 10.0);
            t.extend(5.0, i as f32 * 10.0);
            t.finish();
        }
        assert_eq!(t.outbox.len(), TELESTRATOR_OUTBOX_MAX);
    }

    #[test]
    fn m41_telestrator_stroke_lifecycle_and_expiry() {
        let mut t = TelestratorState::default();
        t.begin([255, 0, 0], 0.0, 0.0);
        assert!(t.is_drawing());
        assert!(!t.extend(0.5, 0.0), "too close to the last point");
        assert!(t.extend(2.0, 0.0));
        assert!(t.extend(4.0, 1.0));
        t.tick(30.0);
        assert_eq!(t.strokes.len(), 1, "a stroke being drawn does not age");
        assert_eq!(t.strokes[0].remaining_secs, TELESTRATOR_STROKE_SECS);
        t.finish();
        assert!(!t.is_drawing());
        assert_eq!(t.strokes[0].points, vec![(0.0, 0.0), (2.0, 0.0), (4.0, 1.0)]);

        t.tick(5.0);
        assert_eq!(t.strokes[0].alpha(), 1.0, "full colour with 3 s left");
        t.tick(2.25);
        let a = t.strokes[0].alpha();
        assert!(a > 0.0 && a < 1.0, "fading in its last 1.5 s: {a}");
        t.tick(0.8);
        assert!(t.strokes.is_empty(), "expired after 8 s");

        // A click without a drag is dropped on release.
        t.begin([0, 255, 0], 10.0, 10.0);
        t.finish();
        assert!(t.strokes.is_empty());

        // Starting a new stroke releases the old one, and the board keeps at most 24.
        for i in 0..30 {
            t.begin(telestrator_color(i as u8), 0.0, i as f32);
            t.extend(5.0, i as f32);
        }
        t.finish();
        assert_eq!(t.strokes.len(), TELESTRATOR_MAX_STROKES);
        assert_eq!(t.strokes.iter().filter(|s| s.drawing).count(), 0);
    }

    /// Chaikin smoothing keeps the stroke's ends and rounds its corner.
    #[test]
    fn m41_telestrator_smoothing_keeps_endpoints() {
        let pts = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)];
        let sm = chaikin_smooth(&pts, 2);
        assert_eq!(sm.first(), Some(&(0.0, 0.0)));
        assert_eq!(sm.last(), Some(&(10.0, 10.0)));
        assert!(sm.len() > pts.len());
        assert!(!sm.contains(&(10.0, 0.0)), "the corner is cut");
    }

    /// A stroke paints its colour along the line with an arrowhead at the end, under a
    /// dark halo, and an expired stroke paints nothing.
    #[test]
    fn m41_telestrator_draws_a_fading_arrow_on_the_canvas() {
        let n = 256usize;
        let layout = MapLayout::fit(n, 256.0, 256.0);
        let color = [250u8, 30, 220];
        let paint = |remaining: f32| -> Vec<u8> {
            let mut buf = vec![60u8; n * n * 4];
            let stroke = TelestratorStroke {
                color,
                points: vec![(-80.0, 0.0), (-20.0, 0.0), (40.0, 0.0)],
                remaining_secs: remaining,
                drawing: false,
            };
            let mut c = Canvas { buf: &mut buf, size: n };
            draw_telestrator_stroke(&mut c, &layout, &stroke);
            buf
        };
        let buf = paint(TELESTRATOR_STROKE_SECS);
        let (mx, my) = layout.world_to_px(-20.0, 0.0);
        assert!(close(rgb_at(&buf, n, mx as usize, my as usize), color), "line colour mid-stroke");
        // The arrowhead is wider than the line just behind the tip.
        let (tx, ty) = layout.world_to_px(40.0, 0.0);
        let coloured_rows = |x: usize| {
            (0..n)
                .filter(|&y| close(rgb_at(&buf, n, x, y), color))
                .count()
        };
        let line_rows = coloured_rows(mx as usize);
        let head_rows = coloured_rows(tx as usize - 5);
        assert!(head_rows > line_rows + 2, "arrowhead {head_rows} vs line {line_rows}");
        // A halo darkens the plate just outside the line.
        let halo = rgb_at(&buf, n, mx as usize, my.round() as usize + 2);
        assert!(halo[0] < 60 && halo[1] < 60, "dark halo: {halo:?}");
        assert!(ty > 0.0);

        let faded = paint(TELESTRATOR_FADE_SECS * 0.5);
        let half = rgb_at(&faded, n, mx as usize, my as usize);
        assert!(!close(half, color) && half != [60, 60, 60], "half faded: {half:?}");
        let gone = paint(0.0);
        assert!(gone.iter().all(|&b| b == 60), "an expired stroke paints nothing");
    }

    fn pinged_world() -> SimWorld {
        let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        w.apply_commands(
            0,
            &[
                SimCommand::TacticalPing { kind: TacticalPingKind::Attack, x: 10.0, z: 5.0 },
                SimCommand::TacticalPing { kind: TacticalPingKind::Danger, x: -20.0, z: 0.0 },
            ],
        );
        w.apply_commands(1, &[SimCommand::TacticalPing { kind: TacticalPingKind::Defend, x: 30.0, z: 0.0 }]);
        w.step();
        w
    }

    /// Typed pings come in once however many frames show them, each team sees only its
    /// own (an observer sees all), they expire after 6 s, and a world that steps back in
    /// time clears the board.
    #[test]
    fn m41_typed_pings_ingest_once_filter_by_team_and_expire() {
        let w = pinged_world();
        let t0 = w.players[0].team;
        let t1 = w.players[1].team;
        assert_ne!(t0, t1);
        let mut b = TypedPingBeacons::default();
        assert_eq!(b.ingest(&w), 3);
        assert_eq!(b.ingest(&w), 0, "same tick, same pings: no duplicates");
        let kinds = |viewer| -> Vec<TacticalPingKind> { b.visible_to(viewer).map(|p| p.kind).collect() };
        assert_eq!(kinds(Some(t0)), [TacticalPingKind::Attack, TacticalPingKind::Danger]);
        assert_eq!(kinds(Some(t1)), [TacticalPingKind::Defend]);
        assert_eq!(kinds(None).len(), 3, "an observer sees every team's pings");
        let ids: HashSet<u64> = b.beacons.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), 3, "unique ids for the 3D beacons");

        b.tick(TYPED_PING_SECS - 0.5);
        assert_eq!(b.beacons.len(), 3);
        assert!(b.beacons[0].alpha() < 1.0 && b.beacons[0].alpha() > 0.0, "fading out");
        b.tick(1.0);
        assert!(b.beacons.is_empty(), "expired");

        let mut b = TypedPingBeacons::default();
        b.ingest(&w);
        let fresh = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        b.ingest(&fresh);
        assert!(b.beacons.is_empty(), "rewound world clears the board");
    }

    /// Each kind has its own colour and glyph, and draws its colour on the map.
    #[test]
    fn m41_typed_ping_kinds_draw_their_own_colours_and_glyphs() {
        let kinds = [
            TacticalPingKind::Default,
            TacticalPingKind::Attack,
            TacticalPingKind::Defend,
            TacticalPingKind::NeedHelp,
            TacticalPingKind::Danger,
            TacticalPingKind::Capture,
        ];
        let styles: Vec<TypedPingStyle> = kinds.iter().map(|&k| typed_ping_style(k)).collect();
        for i in 0..styles.len() {
            for j in i + 1..styles.len() {
                assert_ne!(styles[i].rgb, styles[j].rgb);
                assert_ne!(styles[i].glyph, styles[j].glyph);
            }
        }
        assert!(styles[1].rgb[0] > 200 && styles[1].rgb[2] < 80, "attack is red");
        assert!(styles[2].rgb[2] > 200 && styles[2].rgb[0] < 100, "defend is blue");
        for (kind, style) in kinds.iter().zip(&styles) {
            let n = 96usize;
            let mut buf = vec![40u8; n * n * 4];
            let mut c = Canvas { buf: &mut buf, size: n };
            let beacon = TypedPingBeacon {
                id: 1,
                tick: 1,
                player: 0,
                team: 0,
                kind: *kind,
                x: 0.0,
                z: 0.0,
                age_secs: 0.2,
            };
            draw_typed_ping(&mut c, 48.0, 48.0, &beacon, 2.5, 0.0);
            let hits = (0..n * n)
                .filter(|i| close(rgb_at(&buf, n, i % n, i / n), style.rgb))
                .count();
            assert!(hits > 12, "{kind:?} paints its colour ({hits} px)");
            let mut faded = vec![40u8; n * n * 4];
            let mut c = Canvas { buf: &mut faded, size: n };
            draw_typed_ping(
                &mut c,
                48.0,
                48.0,
                &TypedPingBeacon { age_secs: TYPED_PING_SECS, ..beacon },
                2.5,
                0.0,
            );
            assert!(faded.iter().all(|&b| b == 40), "{kind:?} expired draws nothing");
        }
    }

    /// Closing the second-monitor window with its title-bar button despawns its camera
    /// and UI root; while the window is open they stay.
    #[test]
    fn m41_closing_the_second_monitor_window_cleans_up_its_views() {
        let mut world = World::new();
        let win = world.spawn(SecondMonitorTacMapWindow).id();
        let cam = world.spawn(SecondMonitorTacMapCamera).id();
        let root = world.spawn(SecondMonitorTacMapRoot).id();
        let child = world.spawn_empty().id();
        world.entity_mut(root).add_child(child);
        let mut schedule = Schedule::default();
        schedule.add_systems(cleanup_closed_second_monitor_tacmap);
        schedule.run(&mut world);
        assert!(world.get_entity(cam).is_ok() && world.get_entity(root).is_ok());
        world.despawn(win);
        schedule.run(&mut world);
        assert!(world.get_entity(cam).is_err(), "camera gone");
        assert!(world.get_entity(root).is_err(), "root gone");
        assert!(world.get_entity(child).is_err(), "and its children");
    }

    /// The new map systems build with disjoint queries.
    #[test]
    fn m41_minimap_systems_initialize_without_query_conflicts() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems((
            update_minimap_texture,
            handle_minimap_interactions,
            handle_second_monitor_tacmap,
            cleanup_closed_second_monitor_tacmap,
            update_m41_tactical_overlays,
            fly_map_planes,
        ));
        schedule
            .initialize(&mut world)
            .expect("systems must have disjoint queries");
    }
}

/// Milestone 60 Lane C (BUG-166): minimap move orders never land off the map.
#[cfg(test)]
mod m60_lane_c_minimap_tests {
    use super::*;

    #[test]
    fn bug166_minimap_moves_are_pulled_inside_the_map() {
        let clamp = |x: f32, z: f32| (x.clamp(-100.0, 100.0), z.clamp(-100.0, 100.0));
        let cmds = vec![
            SimCommand::Move { squad_id: 1, x: 130.0, z: -5.0, facing: None },
            SimCommand::Queued(Box::new(SimCommand::Move { squad_id: 2, x: -20.0, z: -140.0, facing: Some(1.0) })),
            SimCommand::QueueOrder {
                squad_id: 3,
                order: poz2_sim::protocol::QueuedOrder::Move { x: 300.0, z: 300.0, facing: None },
            },
            SimCommand::Capture { squad_id: 4, point_id: 9 },
        ];
        let out = clamp_move_targets(cmds, clamp);
        assert_eq!(out[0], SimCommand::Move { squad_id: 1, x: 100.0, z: -5.0, facing: None });
        assert_eq!(
            out[1],
            SimCommand::Queued(Box::new(SimCommand::Move { squad_id: 2, x: -20.0, z: -100.0, facing: Some(1.0) }))
        );
        assert_eq!(
            out[2],
            SimCommand::QueueOrder {
                squad_id: 3,
                order: poz2_sim::protocol::QueuedOrder::Move { x: 100.0, z: 100.0, facing: None },
            }
        );
        assert_eq!(out[3], SimCommand::Capture { squad_id: 4, point_id: 9 });
    }
}

#[cfg(test)]
mod radar_blip_tests {
    use super::*;
    use poz2_sim::Faction;

    /// A Vet 1 Kubelwagen in Detection Mode puts unseen enemy infantry within 80 m on its
    /// owner's minimap, and nobody else's; a squad in sight keeps its ordinary dot.
    #[test]
    fn a_detecting_kubelwagen_draws_blips_for_its_owner_only() {
        let mut w = crate::input::milestone22_lane_a_input_tests::flat_world(Faction::Okw, Faction::UsForces);
        w.squads.clear();
        let bp = w.stats.roster_blueprint(poz2_sim::roster_unit("kubelwagen_squad_mp").unwrap());
        let car = w.spawn_blueprint(0, bp).expect("kubelwagen");
        let mut foe = |x: f32| {
            let id = w.spawn_squad(1, poz2_sim::SquadRole::LineInfantry).expect("infantry");
            let s = w.squads.get_mut(&id).unwrap();
            (s.x, s.z) = (x, 0.0);
            id
        };
        let (near, far) = (foe(60.0), foe(95.0));
        {
            let k = w.squads.get_mut(&car).unwrap();
            (k.x, k.z, k.vet_level) = (0.0, 0.0, 1);
        }
        let nobody = HashSet::new();
        assert!(radar_blips(&w, 0, &nobody).is_empty(), "the mode is off");
        w.apply_commands(0, &[SimCommand::ToggleVehicleDetection { squad_id: car }]);
        assert_eq!(radar_blips(&w, 0, &nobody), [(60.0, 0.0)], "80 m, not {far}'s 95");
        assert!(radar_blips(&w, 0, &HashSet::from([near])).is_empty(), "in sight: its own dot");
        assert!(radar_blips(&w, 1, &nobody).is_empty());
        // The ring runs out from the dot over a sweep.
        let lit = |sweep: f32| {
            let mut buf = vec![0u8; 64 * 64 * 4];
            draw_radar_blip(&mut Canvas { buf: &mut buf, size: 64 }, 32.0, 32.0, sweep, 1.0);
            buf
        };
        let (early, late) = (lit(0.1), lit(0.7));
        assert!(early != late && early.iter().any(|v| *v > 100) && late.iter().any(|v| *v > 100));
    }
}
