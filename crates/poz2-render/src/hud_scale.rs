//! How big the HUD and the minimap are drawn.
//!
//! JD plays on a 4K monitor, where the retail "HUD Scale" slider (85% to 115%) could not make
//! anything noticeably bigger. The HUD now has one automatic size, the same share of the screen
//! at every resolution, and five fixed ones round it ([`HudScale`]); the minimap has its own
//! size on top of that ([`MinimapSize`]). Both are read from `options.json` and applied live.

use bevy::prelude::*;
use serde::{Deserialize, Deserializer, Serialize};

use crate::gui::MINIMAP_BOX_PX;
use crate::hud_layout::{self, HudLayout};
use crate::lobby::{GameOptions, LobbyState};

/// The choice `steps` away from `now` in `all`; `wrap` cycles past either end.
pub(crate) fn step_choice<T: Copy + PartialEq>(all: &[T], now: T, steps: i32, wrap: bool) -> T {
    let n = all.len() as i32;
    let cur = all.iter().position(|c| *c == now).unwrap_or(0) as i32;
    all[if wrap { (cur + steps).rem_euclid(n) } else { (cur + steps).clamp(0, n - 1) } as usize]
}

/// Options → UI Scale. Percentages are of the automatic size, so 125% is a quarter bigger than
/// `Auto` on every monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum HudScale {
    /// The same share of the screen at every resolution, a little smaller on narrow windows.
    #[default]
    Auto,
    #[serde(rename = "75%")]
    P75,
    #[serde(rename = "100%")]
    P100,
    #[serde(rename = "125%")]
    P125,
    #[serde(rename = "150%")]
    P150,
    #[serde(rename = "175%")]
    P175,
}

impl HudScale {
    pub const ALL: [HudScale; 6] =
        [HudScale::Auto, HudScale::P75, HudScale::P100, HudScale::P125, HudScale::P150, HudScale::P175];

    pub fn label(self) -> &'static str {
        match self {
            HudScale::Auto => "Auto",
            HudScale::P75 => "75%",
            HudScale::P100 => "100%",
            HudScale::P125 => "125%",
            HudScale::P150 => "150%",
            HudScale::P175 => "175%",
        }
    }

    /// Size relative to the automatic one.
    pub fn factor(self) -> f32 {
        match self {
            HudScale::Auto | HudScale::P100 => 1.0,
            HudScale::P75 => 0.75,
            HudScale::P125 => 1.25,
            HudScale::P150 => 1.5,
            HudScale::P175 => 1.75,
        }
    }

    /// The choice an `options.json` from before v0.88 meant: 1.0 was the untouched default, any
    /// other multiplier goes to the nearest percentage.
    fn from_multiplier(v: f64) -> Self {
        if !v.is_finite() || (v - 1.0).abs() < 1e-3 {
            return HudScale::Auto;
        }
        let off = |c: &HudScale| (f64::from(c.factor()) - v).abs();
        Self::ALL[1..].iter().copied().min_by(|a, b| off(a).total_cmp(&off(b))).unwrap_or_default()
    }
}

/// Takes the names this version writes, the plain numbers older ones did, and `Auto` for
/// anything else: one odd value must not cost the player the rest of the file.
impl<'de> Deserialize<'de> for HudScale {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        Ok(match (v.as_f64(), v.as_str()) {
            (Some(n), _) => Self::from_multiplier(n),
            (_, Some(s)) => Self::ALL.into_iter().find(|c| c.label().eq_ignore_ascii_case(s)).unwrap_or_default(),
            _ => Self::Auto,
        })
    }
}

/// Options → Minimap Size, on top of the HUD's own scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum MinimapSize {
    /// What v0.96.1 and older called Large.
    Compact,
    #[default]
    ExtraLarge,
}

impl MinimapSize {
    pub const ALL: [MinimapSize; 2] = [MinimapSize::Compact, MinimapSize::ExtraLarge];

    pub fn label(self) -> &'static str {
        match self {
            MinimapSize::Compact => "Compact",
            MinimapSize::ExtraLarge => "Extra Large",
        }
    }

    /// Times the 232x220 box the minimap is spawned at ([`MINIMAP_BOX_PX`]).
    pub fn factor(self) -> f32 {
        match self {
            MinimapSize::Compact => 1.5,
            MinimapSize::ExtraLarge => 2.0,
        }
    }
}

/// Files up to v0.96.1 had four sizes. A chosen `Large`, and the smaller size of the old
/// `Compact`, are today's Compact; `Standard` was the default nobody had touched, and follows
/// the default. So does anything odd, at no cost to the rest of the file.
impl<'de> Deserialize<'de> for MinimapSize {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        Ok(match v.as_str() {
            Some(s) if ["compact", "large"].iter().any(|c| c.eq_ignore_ascii_case(s)) => Self::Compact,
            _ => Self::default(),
        })
    }
}

/// The size of the maps' icons in a file: a number, or the default. Anything odd costs the
/// player this one choice and not the file.
pub(crate) fn icon_size_on_file<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    Ok(serde_json::Value::deserialize(d)?.as_f64().map_or(1.0, |v| v as f32))
}

// ---------------------------------------------------------------------------------------
// The HUD's scale
// ---------------------------------------------------------------------------------------

/// The range of the resolution scale: small windows keep readable text, 8K is still in
/// proportion.
const RESOLUTION_SCALE: (f32, f32) = (0.85, 4.0);
/// Width (UI px) `Auto` leaves the in-match HUD: what the bottom bar and its cards were laid
/// out for.
const ROOMY_WIDTH_PX: f32 = 1670.0;
/// The smallest canvas (UI px) any choice leaves: 175% of a 16:9 screen.
const SMALLEST_CANVAS_PX: Vec2 = Vec2::new(1920.0 / 1.75, 1080.0 / 1.75);
/// How far the choice reaches in the menus, whose screens are laid out for 85% to 115%.
pub const MENU_FACTOR: (f32, f32) = (0.85, 1.15);

/// HUD scale from the window's logical height: 1080p is 1, 4K is 2. A 4K monitor at 200%
/// desktop scaling is already logical 1080p and stays 1, so nothing is scaled twice.
pub fn resolution_scale(logical_height: f32) -> f32 {
    if !logical_height.is_finite() {
        return 1.0;
    }
    (logical_height / 1080.0).clamp(RESOLUTION_SCALE.0, RESOLUTION_SCALE.1)
}

/// `UiScale` for a `window` (logical px) under `choice`, in a match or in the menus.
pub fn ui_scale_for(window: Vec2, choice: HudScale, in_match: bool) -> f32 {
    let full = resolution_scale(window.y);
    if !window.is_finite() || window.min_element() <= 0.0 {
        return full;
    }
    if !in_match {
        return full * choice.factor().clamp(MENU_FACTOR.0, MENU_FACTOR.1);
    }
    if choice == HudScale::Auto {
        return full.min(window.x / ROOMY_WIDTH_PX).max(RESOLUTION_SCALE.0);
    }
    // Nothing on a small window grows until the bar no longer fits it.
    let most = (window / SMALLEST_CANVAS_PX).min_element().max(RESOLUTION_SCALE.0);
    (full * choice.factor()).min(most)
}

/// Keep `UiScale` on the window and the option.
pub(crate) fn sync_responsive_ui_scale(
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    options: Option<Res<GameOptions>>,
    lobby: Option<Res<LobbyState>>,
    mut ui_scale: ResMut<UiScale>,
) {
    let Ok(win) = windows.single() else {
        return;
    };
    let choice = options.as_deref().map_or(HudScale::Auto, |o| o.hud_scale);
    let in_match = lobby.is_none_or(|l| !l.open);
    let target = ui_scale_for(Vec2::new(win.width(), win.height()), choice, in_match);
    if (ui_scale.0 - target).abs() > 0.01 {
        ui_scale.0 = target;
    }
}

// ---------------------------------------------------------------------------------------
// The minimap's size
// ---------------------------------------------------------------------------------------

/// The narrowest canvas (UI px) on which the taskbar has room beside a minimap of 1.
const UNIT_MINIMAP_CANVAS_PX: f32 = 1106.0;
/// The share of the screen's height the minimap takes at most: the callout log, the warnings
/// and the sandbox panel stand above it.
const MOST_MINIMAP_HEIGHT: f32 = 0.42;
/// The minimap gives way to its neighbours down to this factor and no further.
const LEAST_MINIMAP_FACTOR: f32 = 0.8;

/// How big `size` draws the minimap on this `canvas` (UI px): the biggest HUD on a 16:9 screen
/// leaves no room for a large minimap, and there the minimap gives way to its neighbours.
pub(crate) fn minimap_factor(size: MinimapSize, canvas: Vec2) -> f32 {
    if !canvas.is_finite() {
        return size.factor();
    }
    let beside = 1.0 + (canvas.x - UNIT_MINIMAP_CANVAS_PX) / MINIMAP_BOX_PX.0;
    let above = canvas.y * MOST_MINIMAP_HEIGHT / MINIMAP_BOX_PX.1;
    size.factor().min(beside.min(above).max(LEAST_MINIMAP_FACTOR))
}

/// [`minimap_factor`] in `layout`: Compact has its own neighbours beside and above the map.
pub(crate) fn minimap_factor_in(layout: HudLayout, size: MinimapSize, canvas: Vec2) -> f32 {
    if layout == HudLayout::Classic || !canvas.is_finite() {
        return minimap_factor(size, canvas);
    }
    let beside = (canvas.x - hud_layout::console_width(canvas) - hud_layout::ROSTER_MIN_W) / MINIMAP_BOX_PX.0;
    let above = (canvas.y * MOST_MINIMAP_HEIGHT - hud_layout::ABOVE_MINIMAP_LIFT) / MINIMAP_BOX_PX.1;
    size.factor().min(beside.min(above).max(LEAST_MINIMAP_FACTOR))
}

/// How much further (UI px) than over a minimap of 1 everything stands that stands on it.
pub(crate) fn stands_on_lift(layout: HudLayout, k: f32) -> f32 {
    let lift = if layout == HudLayout::Compact { hud_layout::ABOVE_MINIMAP_LIFT } else { 0.0 };
    MINIMAP_BOX_PX.1 * (k - 1.0) + lift
}

/// The minimap's place on the HUD now, for what is placed anew every frame and so cannot be a
/// [`FollowsMinimap`].
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct MinimapPlace<'w, 's> {
    windows: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<Res<'w, UiScale>>,
    options: Option<Res<'w, GameOptions>>,
}

impl MinimapPlace<'_, '_> {
    /// The layout that is on, and how many times its size the minimap is drawn.
    pub fn layout_and_factor(&self) -> (HudLayout, f32) {
        let canvas = hud_canvas(&self.windows, self.ui_scale.as_deref());
        self.options.as_deref().map_or((HudLayout::default(), 1.0), |o| {
            (o.hud_layout, minimap_factor_in(o.hud_layout, o.minimap_size, canvas))
        })
    }

    /// The HUD's canvas, see [`hud_canvas`].
    pub fn canvas(&self) -> Vec2 {
        hud_canvas(&self.windows, self.ui_scale.as_deref())
    }

    /// The right edge of its box (UI px).
    pub fn right(&self) -> f32 {
        MINIMAP_BOX_PX.0 * self.layout_and_factor().1
    }

    /// See [`stands_on_lift`].
    pub fn lift(&self) -> f32 {
        let (layout, k) = self.layout_and_factor();
        stands_on_lift(layout, k)
    }
}

/// The HUD's canvas (UI px): the window at the HUD's scale, boundless without a window.
pub(crate) fn hud_canvas(
    windows: &Query<&Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<&UiScale>,
) -> Vec2 {
    match (windows.single(), ui_scale) {
        (Ok(w), Some(scale)) => Vec2::new(w.width(), w.height()) / scale.0.max(0.01),
        _ => Vec2::INFINITY,
    }
}

/// A HUD node that follows [`MinimapSize`]. It is spawned at its size for a factor of 1,
/// which is remembered when it is first placed.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowsMinimap {
    /// Part of the minimap itself: its place and its size both scale.
    Grows,
    /// Stands above the minimap: its foot moves up and down with the rim.
    StandsOn,
    /// Begins at the minimap's right edge: the taskbar. On an ultrawide canvas it stops
    /// growing and stands in the middle ([`taskbar_insets`]).
    StartsAt,
}

/// The widest the taskbar gets (UI px): what a 16:9 screen gives it. On a 21:9 or 32:9 one
/// it stretched from corner to corner, and the resources stood a head-turn away from the
/// unit they are spent on.
pub(crate) const TASKBAR_MAX_W: f32 = 1440.0;

/// Left and right insets (UI px) of the taskbar on a canvas this wide, given the room the
/// minimap takes on the left and the command card on the right: all there is up to
/// [`TASKBAR_MAX_W`], then centred on the screen, or as near it as the corners allow.
pub(crate) fn taskbar_insets(canvas_width: f32, left: f32, right: f32) -> (f32, f32) {
    let room = canvas_width - left - right;
    if !room.is_finite() || room <= TASKBAR_MAX_W {
        return (left, right);
    }
    let x = ((canvas_width - TASKBAR_MAX_W) * 0.5).clamp(left, left + room - TASKBAR_MAX_W);
    (x, canvas_width - x - TASKBAR_MAX_W)
}

/// A [`FollowsMinimap`] node as it was spawned.
#[derive(Component, Debug, Clone)]
pub(crate) struct StandardNode(Node);

fn times(v: Val, k: f32) -> Val {
    if let Val::Px(p) = v { Val::Px(p * k) } else { v }
}

fn plus(v: Val, d: f32) -> Val {
    if let Val::Px(p) = v { Val::Px(p + d) } else { v }
}

impl FollowsMinimap {
    /// Moves `node` to where it belongs when the minimap is `k` times its spawned size, `at`
    /// being the node at 1. Only the fields that follow are touched. Compact raises the map
    /// over its row of buttons, and what stands on the map over the base's row as well.
    fn place(self, node: &mut Node, at: &Node, k: f32, canvas_width: f32, layout: HudLayout) {
        let foot = if layout == HudLayout::Compact { hud_layout::CONTROLS_H } else { 0.0 };
        match self {
            FollowsMinimap::Grows => {
                (node.left, node.right) = (times(at.left, k), times(at.right, k));
                (node.top, node.bottom) = (times(at.top, k), plus(times(at.bottom, k), foot));
                (node.width, node.height) = (times(at.width, k), times(at.height, k));
            }
            FollowsMinimap::StandsOn => node.bottom = plus(at.bottom, stands_on_lift(layout, k)),
            FollowsMinimap::StartsAt => {
                (node.left, node.right) = (plus(at.left, MINIMAP_BOX_PX.0 * (k - 1.0)), at.right);
                if let (Val::Px(left), Val::Px(right)) = (node.left, node.right) {
                    let (left, right) = taskbar_insets(canvas_width, left, right);
                    (node.left, node.right) = (Val::Px(left), Val::Px(right));
                }
            }
        }
    }
}

/// Resize the minimap, its rim and what stands round it when the option changes, and new
/// pieces of the HUD as they are spawned.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_minimap_size(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    ui_scale: Option<Res<UiScale>>,
    mut shown: Local<Option<(f32, Vec2, HudLayout)>>,
    mut nodes: Query<(Entity, &FollowsMinimap, &mut Node, Option<&StandardNode>)>,
) {
    let canvas = hud_canvas(&windows, ui_scale.as_deref());
    let layout = options.as_deref().map_or(HudLayout::default(), |o| o.hud_layout);
    let k = options.as_deref().map_or(1.0, |o| minimap_factor_in(layout, o.minimap_size, canvas));
    let changed = *shown != Some((k, canvas, layout));
    *shown = Some((k, canvas, layout));
    for (entity, follows, mut node, standard) in &mut nodes {
        match standard {
            Some(at) if changed => follows.place(&mut node, &at.0, k, canvas.x, layout),
            Some(_) => {}
            None => {
                let at = node.clone();
                follows.place(&mut node, &at, k, canvas.x, layout);
                commands.entity(entity).insert(StandardNode(at));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(w: f32, h: f32, choice: HudScale) -> Vec2 {
        Vec2::new(w, h) / ui_scale_for(Vec2::new(w, h), choice, true)
    }

    #[test]
    fn auto_gives_the_hud_the_same_share_of_every_16_9_screen() {
        for (w, h) in [(1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0), (7680.0, 4320.0)] {
            let c = canvas(w, h, HudScale::Auto);
            assert!((c - Vec2::new(1920.0, 1080.0)).length() < 0.5, "{w}x{h}: {c}");
        }
        assert_eq!(ui_scale_for(Vec2::new(3840.0, 2160.0), HudScale::Auto, true), 2.0);
        // A 5:4 window has the height but not the width.
        let old = ui_scale_for(Vec2::new(2560.0, 2048.0), HudScale::Auto, true);
        assert!(old < resolution_scale(2048.0) && (2560.0 / old - ROOMY_WIDTH_PX).abs() < 1.0, "{old}");
        assert_eq!(ui_scale_for(Vec2::new(640.0, 480.0), HudScale::Auto, true), 0.85);
        assert_eq!(ui_scale_for(Vec2::new(f32::NAN, 1080.0), HudScale::Auto, true), 1.0);
    }

    #[test]
    fn every_percentage_is_really_that_much_bigger_or_smaller_at_4k_and_1080p() {
        for (w, h) in [(1920.0, 1080.0), (3840.0, 2160.0)] {
            let window = Vec2::new(w, h);
            let auto = ui_scale_for(window, HudScale::Auto, true);
            for (choice, want) in HudScale::ALL.into_iter().zip([1.0, 0.75, 1.0, 1.25, 1.5, 1.75]) {
                let got = ui_scale_for(window, choice, true) / auto;
                assert!((got - want).abs() < 1e-3, "{w}x{h} {}: {got}", choice.label());
            }
        }
        // The menus stay inside what their screens are laid out for.
        let menu = |c| ui_scale_for(Vec2::new(3840.0, 2160.0), c, false) / 2.0;
        assert!((menu(HudScale::P175) - 1.15).abs() < 1e-6 && (menu(HudScale::P75) - 0.85).abs() < 1e-6);
        assert_eq!(menu(HudScale::Auto), 1.0);
    }

    #[test]
    fn no_choice_leaves_a_small_window_without_room() {
        for (w, h) in [(1366.0, 768.0), (1280.0, 720.0), (1440.0, 900.0), (1920.0, 1200.0)] {
            for choice in HudScale::ALL {
                let c = canvas(w, h, choice);
                assert!(c.x + 0.5 >= SMALLEST_CANVAS_PX.x, "{w}x{h} {}: {c}", choice.label());
                assert!(c.y + 0.5 >= SMALLEST_CANVAS_PX.y, "{w}x{h} {}: {c}", choice.label());
            }
        }
    }

    #[test]
    fn a_large_minimap_gives_way_to_the_taskbar_only_on_the_biggest_hud() {
        let at = |size, choice| minimap_factor(size, canvas(3840.0, 2160.0, choice));
        for choice in &HudScale::ALL[..4] {
            assert_eq!(at(MinimapSize::Compact, *choice), 1.5, "{}", choice.label());
        }
        for size in MinimapSize::ALL {
            let biggest = at(size, HudScale::P175);
            assert!((0.9..1.0).contains(&biggest), "{biggest}");
        }
        // And however small the window, there is still a map to read.
        assert_eq!(minimap_factor(MinimapSize::ExtraLarge, Vec2::new(900.0, 400.0)), LEAST_MINIMAP_FACTOR);
    }

    #[test]
    fn compact_is_never_cut_down_and_extra_large_is_a_real_step_up() {
        assert_eq!(MinimapSize::default(), MinimapSize::ExtraLarge);
        for (w, h) in SCREENS {
            let canvas = canvas(w, h, HudScale::Auto);
            let k = MinimapSize::ALL.map(|size| minimap_factor(size, canvas));
            assert_eq!(k[0], 1.5, "{w}x{h}: nothing gives way at the automatic HUD size");
            assert!(k[1] > 1.6, "{w}x{h}: {k:?}");
        }
        // On a 4K monitor the extra large one is all of its size.
        assert_eq!(minimap_factor(MinimapSize::ExtraLarge, canvas(3840.0, 2160.0, HudScale::Auto)), 2.0);
        // Whatever the HUD Scale, there is room above it.
        for (w, h) in SCREENS {
            for choice in HudScale::ALL {
                let canvas = canvas(w, h, choice);
                let tall = MINIMAP_BOX_PX.1 * minimap_factor(MinimapSize::ExtraLarge, canvas);
                assert!(tall <= canvas.y * MOST_MINIMAP_HEIGHT + 0.01, "{w}x{h} {}: {tall}", choice.label());
            }
        }
        for size in MinimapSize::ALL {
            let json = serde_json::to_string(&size).unwrap();
            assert_eq!(serde_json::from_str::<MinimapSize>(&json).unwrap(), size);
        }
    }

    #[test]
    fn older_options_files_keep_their_meaning() {
        let read = |s: &str| serde_json::from_str::<HudScale>(s).unwrap();
        for (json, want) in [
            ("1.0", HudScale::Auto),
            ("0.85", HudScale::P75),
            ("1.1", HudScale::P100),
            ("1.15", HudScale::P125),
            ("9.0", HudScale::P175),
            ("\"150%\"", HudScale::P150),
            ("\"auto\"", HudScale::Auto),
            ("\"huge\"", HudScale::Auto),
            ("null", HudScale::Auto),
        ] {
            assert_eq!(read(json), want, "{json}");
        }
        for c in HudScale::ALL {
            assert_eq!(read(&serde_json::to_string(&c).unwrap()), c);
        }
    }

    #[test]
    fn the_minimap_and_its_neighbours_follow_the_size_live_and_come_back() {
        let mut app = App::new();
        app.insert_resource(GameOptions::default()).add_systems(Update, sync_minimap_size);
        let px = |l: f32, b: f32, w: f32, h: f32| Node {
            left: Val::Px(l),
            bottom: Val::Px(b),
            width: Val::Px(w),
            height: Val::Px(h),
            ..default()
        };
        let map = app.world_mut().spawn((px(20.0, 18.0, 184.0, 184.0), FollowsMinimap::Grows)).id();
        let feed = app.world_mut().spawn((px(4.0, 232.0, 248.0, 0.0), FollowsMinimap::StandsOn)).id();
        let bar = app.world_mut().spawn((px(226.0, 0.0, 0.0, 130.0), FollowsMinimap::StartsAt)).id();
        let of = |app: &App, e: Entity| {
            let n = app.world().get::<Node>(e).unwrap();
            [n.left, n.bottom, n.width].map(|v| if let Val::Px(p) = v { p } else { f32::NAN })
        };
        app.update();
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        let default = [map, feed, bar].map(|e| of(&app, e));
        assert!(near(default[0], [40.0, 36.0, 368.0]), "{default:?}");
        app.world_mut().resource_mut::<GameOptions>().minimap_size = MinimapSize::Compact;
        app.update();
        assert!(near(of(&app, map), [30.0, 27.0, 276.0]), "{:?}", of(&app, map));
        assert!(near(of(&app, feed), [4.0, 232.0 + 110.0, 248.0]), "{:?}", of(&app, feed));
        assert!(near(of(&app, bar), [226.0 + 116.0, 0.0, 0.0]), "{:?}", of(&app, bar));
        // A piece spawned in the meantime comes up at that size.
        let late = app.world_mut().spawn((px(0.0, 0.0, 232.0, 220.0), FollowsMinimap::Grows)).id();
        app.update();
        assert!(near(of(&app, late), [0.0, 0.0, 348.0]));
        app.world_mut().resource_mut::<GameOptions>().minimap_size = MinimapSize::ExtraLarge;
        app.update();
        assert_eq!([map, feed, bar].map(|e| of(&app, e)), default, "nothing drifts");
    }

    /// Every resolution the HUD is laid out for, the ultrawides included.
    const SCREENS: [(f32, f32); 7] = [
        (1280.0, 720.0),
        (1920.0, 1080.0),
        (2560.0, 1440.0),
        (2560.0, 1080.0),
        (3440.0, 1440.0),
        (5120.0, 1440.0),
        (3840.0, 2160.0),
    ];
    /// The taskbar's insets as `gui.rs` spawns it: the minimap and the command card.
    const CORNERS: (f32, f32) = (226.0, crate::gui::FIXED_CARD_W);

    #[test]
    fn the_hud_is_sized_by_the_screens_height_however_wide_it_is() {
        for (w, h) in SCREENS {
            let scale = ui_scale_for(Vec2::new(w, h), HudScale::Auto, true);
            // 720p is narrower than the HUD likes, and gets the smallest scale.
            let want = if h == 720.0 { RESOLUTION_SCALE.0.max(w / ROOMY_WIDTH_PX) } else { h / 1080.0 };
            assert!((scale - want).abs() < 1e-3, "{w}x{h}: {scale}, not {want}");
        }
        for choice in HudScale::ALL {
            let at = |w| ui_scale_for(Vec2::new(w, 1440.0), choice, true);
            assert_eq!((at(3440.0), at(5120.0)), (at(2560.0), at(2560.0)), "{}", choice.label());
        }
    }

    #[test]
    fn the_taskbar_stays_centred_and_clear_of_the_corners_on_every_screen() {
        for (w, h) in SCREENS {
            for choice in HudScale::ALL {
                let screen = canvas(w, h, choice);
                let canvas = screen.x;
                for size in MinimapSize::ALL {
                    let left = CORNERS.0 + MINIMAP_BOX_PX.0 * (minimap_factor(size, screen) - 1.0);
                    let (l, r) = taskbar_insets(canvas, left, CORNERS.1);
                    let (what, bar) = (format!("{w}x{h} {} {size:?}", choice.label()), canvas - l - r);
                    assert!(l >= left - 0.01 && r >= CORNERS.1 - 0.01, "{what}: over a corner, {l} {r}");
                    assert!(bar <= TASKBAR_MAX_W + 0.01 && bar > 500.0, "{what}: {bar} wide");
                    let off_centre = (l - r).abs();
                    if bar >= TASKBAR_MAX_W - 0.01 && canvas > 2100.0 {
                        assert!(off_centre < 0.01, "{what}: {off_centre} off centre");
                    }
                }
            }
        }
        // A 16:9 screen is as it was: the bar fills what the corners leave.
        assert_eq!(taskbar_insets(1920.0, CORNERS.0, CORNERS.1), CORNERS);
        let (l, r) = taskbar_insets(3840.0, CORNERS.0, CORNERS.1);
        assert_eq!((l, r), (1200.0, 1200.0));
        assert_eq!(taskbar_insets(f32::INFINITY, CORNERS.0, CORNERS.1), CORNERS);
    }

    #[test]
    fn a_window_dragged_to_ultrawide_and_back_takes_the_taskbar_along() {
        let mut app = App::new();
        app.insert_resource(GameOptions::default())
            .insert_resource(UiScale(1.0))
            .add_systems(Update, sync_minimap_size);
        let mut window = Window::default();
        window.resolution.set(1920.0, 1080.0);
        let window = app.world_mut().spawn((window, bevy::window::PrimaryWindow)).id();
        let node = Node { left: Val::Px(CORNERS.0), right: Val::Px(CORNERS.1), ..default() };
        let bar = app.world_mut().spawn((node, FollowsMinimap::StartsAt)).id();
        let mut insets = |w: f32| {
            app.world_mut().get_mut::<Window>(window).unwrap().resolution.set(w, 1080.0);
            app.update();
            app.update();
            let n = app.world().get::<Node>(bar).unwrap();
            (n.left, n.right)
        };
        let left = CORNERS.0 + MINIMAP_BOX_PX.0 * (MinimapSize::default().factor() - 1.0);
        let normal = (Val::Px(left), Val::Px(CORNERS.1));
        assert_eq!(insets(1920.0), normal);
        assert_eq!(insets(3840.0), (Val::Px(1200.0), Val::Px(1200.0)));
        assert_eq!(insets(1920.0), normal);
    }
}
