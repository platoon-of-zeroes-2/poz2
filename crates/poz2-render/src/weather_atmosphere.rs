//! The mood of a map's light and the weather in front of the camera.
//!
//! `main.rs` lights a map from its retail atmosphere and keeps a cloud of flakes or drops
//! round the camera. This adds what the two together leave out: a low clear sun is a touch
//! warmer and glows in the haze, an overcast or winter sky is cooler and closer
//! ([`MapMood`]); and thin sheets of falling snow or rain fill the view to its edges on any
//! screen ([`WeatherSheet`]). Low graphics keep the light and drop the sheets.

use std::f32::consts::TAU;

use bevy::asset::RenderAssetUsages;
use bevy::math::Affine2;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::camera::visibility::NoFrustumCulling;

use crate::battlefield_jump::BattleTime;
use crate::debris_fx::chance;
use crate::graphics_presets::DetailLevel;
use crate::sky_ibl::{MapWeather, SoldierFillLight, WeatherHints, WeatherKind};
use crate::{
    GameOptions, MapAtmosphere, RETAIL_HAZE_MIN_RAMP_M, RetailAtmosphere, RetailHaze, RtsCamera, WeatherParticle,
    WeatherPoolState, weather_motion, weather_particle_kind,
};

pub(crate) struct WeatherAtmospherePlugin;

impl Plugin for WeatherAtmospherePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                set_the_mood.after(crate::apply_map_atmosphere).after(crate::sky_ibl::sync_map_weather),
                thin_weather_particles.after(crate::sync_weather_particles),
            ),
        )
        .add_systems(
            PostUpdate,
            fly_weather_sheets.before(bevy::transform::TransformSystems::Propagate),
        );
    }
}

// ---------------------------------------------------------------------------------------
// The light
// ---------------------------------------------------------------------------------------

/// How a map's sky feels, from its atmosphere and weather. Both run `0..=1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MapMood {
    /// A low, clear, golden sun.
    pub warmth: f32,
    /// Cloud, falling weather, winter. Snow closes the sky in; rain only greys it, so the
    /// ground of a rainy map stays easy to read (issue #119).
    pub overcast: f32,
    /// A sun well over the horizon: broad day, whose light is nearly white.
    pub daylight: f32,
}

/// Share of the sun's colour that broad day washes out. Retail's midday suns are cream to
/// orange, and its tone map takes that back; ours shows it, and every map looked like sunset.
const DAYLIGHT_WHITE: f32 = 0.55;

impl MapMood {
    pub(crate) fn of(atmo: &RetailAtmosphere, weather: &WeatherHints) -> Self {
        let falling = match weather.kind {
            WeatherKind::Clear => 0.0,
            WeatherKind::Snowfall => 0.6 + 0.4 * weather.intensity.clamp(0.0, 1.0),
            WeatherKind::LightRain => 0.3 + 0.2 * weather.intensity.clamp(0.0, 1.0),
            WeatherKind::AshDrift => 0.5,
        };
        let winter = if atmo.is_winter() { 0.4 } else { 0.0 };
        // Retail's clear skies carry a sun of 1.5 and more.
        let dim = ((1.5 - atmo.sun_diffuse_intensity) / 1.5).clamp(0.0, 1.0);
        let overcast = f32::max(falling, winter).max(dim);
        let [r, _, b] = atmo.sun_diffuse_rgb.map(f32::from);
        let golden = ((r - b) / 60.0).clamp(0.0, 1.0);
        let low = ((55.0 - atmo.sun_angle_degrees) / 25.0).clamp(0.0, 1.0);
        let daylight = ((atmo.sun_angle_degrees - 12.0) / 12.0).clamp(0.0, 1.0);
        Self { warmth: golden * low * (1.0 - overcast) * (1.0 - 0.7 * daylight), overcast, daylight }
    }

    /// The sun's colour: nearly white by day, the map's own when it stands low, and either a few
    /// hundredths cooler under cloud.
    pub(crate) fn sun(self, rgb: [u8; 3]) -> Color {
        let (w, o) = (self.warmth, self.overcast);
        let tint = [1.0 + 0.03 * w - 0.05 * o, 1.0 - 0.01 * o, 1.0 - 0.06 * w + 0.03 * o];
        let own = rgb.map(|c| f32::from(c) / 255.0);
        // To a white as bright as the colour, so the day gets no darker or lighter.
        let white = 0.2126 * own[0] + 0.7152 * own[1] + 0.0722 * own[2];
        let share = DAYLIGHT_WHITE * self.daylight;
        let [r, g, b]: [f32; 3] =
            std::array::from_fn(|i| ((own[i] + (white - own[i]) * share) * tint[i]).min(1.0));
        Color::srgb(r, g, b)
    }

    /// The map's haze, closer and thicker under cloud, glowing towards a low sun. It never
    /// begins nearer than the map's own, so the ground in view stays clear.
    pub(crate) fn haze(self, base: RetailHaze) -> RetailHaze {
        let ramp = (base.end - base.start) * (1.0 - 0.18 * self.overcast);
        RetailHaze {
            opacity: (base.opacity + 0.07 * self.overcast).min(0.7),
            sun_glow: (base.sun_glow * (1.0 + 0.6 * self.warmth - 0.6 * self.overcast)).clamp(0.0, 1.0),
            end: base.start + ramp.max(RETAIL_HAZE_MIN_RAMP_M),
            ..base
        }
    }
}

/// Lay the map's mood over its light, and again whenever the light is set anew.
fn set_the_mood(
    atmo: Res<MapAtmosphere>,
    weather: Option<Res<MapWeather>>,
    mut suns: Query<&mut DirectionalLight, Without<SoldierFillLight>>,
    mut fogs: Query<&mut DistanceFog>,
) {
    let calm = WeatherHints::default();
    let mood = MapMood::of(&atmo.0, weather.as_ref().map_or(&calm, |w| &w.0));
    let colour = mood.sun(atmo.0.sun_diffuse_rgb);
    if let Some(mut sun) = suns.iter_mut().next()
        && sun.color != colour
    {
        sun.color = colour;
    }
    let haze = mood.haze(RetailHaze::from_atmosphere(&atmo.0));
    let mut want = DistanceFog::default();
    haze.apply(&mut want);
    if let Some(mut fog) = fogs.iter_mut().next()
        && (fog.color != want.color || fog.directional_light_color != want.directional_light_color)
    {
        haze.apply(&mut fog);
    }
}

// ---------------------------------------------------------------------------------------
// Flakes and drops
// ---------------------------------------------------------------------------------------

/// How much of the weather the options show.
fn level_of(options: Option<&GameOptions>) -> DetailLevel {
    options.map_or(DetailLevel::High, GameOptions::weather)
}

/// Of the `full` flakes or drops a map has, how many are drawn.
pub(crate) fn drawn_particles(full: usize, level: DetailLevel) -> usize {
    match level {
        DetailLevel::Off => 0,
        DetailLevel::Low => full / 4,
        DetailLevel::Medium => full * 7 / 10,
        DetailLevel::High => full,
    }
}

/// Thin the cloud round the camera to what the options draw; when that goes up,
/// have the whole cloud made again.
fn thin_weather_particles(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    mut pool: ResMut<WeatherPoolState>,
    mut drawn: Local<Option<DetailLevel>>,
    particles: Query<Entity, With<WeatherParticle>>,
) {
    let level = level_of(options.as_deref());
    let before = drawn.replace(level);
    if before.is_some_and(|b| drawn_particles(100, b) < drawn_particles(100, level)) {
        pool.kind = None;
        return;
    }
    for flake in particles.iter().skip(drawn_particles(pool.count, level)) {
        commands.entity(flake).despawn();
    }
}

// ---------------------------------------------------------------------------------------
// Sheets
// ---------------------------------------------------------------------------------------

/// How far off each sheet hangs, as a share of the camera's distance to the ground it looks
/// at: always between the two, whatever the zoom.
const SHEET_DEPTHS: [f32; 3] = [0.38, 0.22, 0.55];
/// A sheet overlaps the view by this much, so a shaken camera never shows its edge.
const SHEET_MARGIN: f32 = 1.15;
/// Side of a sheet's texture (px), and the metres it covers on a sheet 10 m away. Rain has the
/// finer one: a drop's streak is one texel wide, and on the coarse texture that was a thick bar.
const SHEET_PX: usize = 256;
const RAIN_SHEET_PX: usize = 512;
const SHEET_TILE_M: f32 = 5.0;

/// Sheets hung in front of the camera.
pub(crate) fn sheet_count(level: DetailLevel) -> usize {
    match level {
        DetailLevel::Off | DetailLevel::Low => 0,
        DetailLevel::Medium => 1,
        DetailLevel::High => 3,
    }
}

/// How solid a sheet of this weather is; 0 draws none. Snow lying on a clear day only blows
/// about a little.
pub(crate) fn sheet_alpha(hints: &WeatherHints) -> f32 {
    let k = hints.intensity.clamp(0.0, 1.0);
    match weather_particle_kind(hints) {
        WeatherKind::Snowfall if hints.kind == WeatherKind::Clear || k <= 0.0 => 0.16,
        WeatherKind::Snowfall => 0.34 + 0.26 * k,
        WeatherKind::LightRain => 0.12 + 0.08 * k,
        WeatherKind::Clear | WeatherKind::AshDrift => 0.0,
    }
}

/// Width and height (m) of a sheet `depth` m before a camera of this field of view: it fills
/// a 32:9 screen as it does a 16:9 one.
pub(crate) fn sheet_size(depth: f32, fov: f32, aspect: f32) -> Vec2 {
    let height = 2.0 * depth * (fov * 0.5).tan() * SHEET_MARGIN;
    Vec2::new(height * aspect, height)
}

/// Side of the texture of a sheet of rain or snow (px).
fn sheet_side(rain: bool) -> usize {
    if rain { RAIN_SHEET_PX } else { SHEET_PX }
}

/// White specks (snow) or upright streaks (rain) on nothing, [`sheet_side`] square. It repeats
/// without a seam.
pub(crate) fn sheet_pixels(rain: bool) -> Vec<u8> {
    let px = sheet_side(rain);
    let mut alpha = vec![0.0f32; px * px];
    let mut put = |x: i32, y: i32, a: f32| {
        let side = px as i32;
        let at = (y.rem_euclid(side) * side + x.rem_euclid(side)) as usize;
        alpha[at] = alpha[at].max(a);
    };
    for i in 0..if rain { 34 } else { 64 } {
        let r = |k| chance(i + if rain { 500 } else { 0 }, k);
        let (x, y) = ((r(0) * px as f32) as i32, (r(1) * px as f32) as i32);
        let strength = 0.45 + 0.55 * r(2);
        if rain {
            let len = 22 + (r(3) * 34.0) as i32;
            for k in 0..len {
                // Thin at both ends.
                let u = k as f32 / len as f32;
                put(x, y + k, strength * (4.0 * u * (1.0 - u)));
            }
        } else {
            let radius = 0.9 + 1.5 * r(3);
            for dy in -3i32..=3 {
                for dx in -3i32..=3 {
                    let far = ((dx * dx + dy * dy) as f32).sqrt();
                    put(x + dx, y + dy, strength * (1.0 - far / (radius + 0.6)).clamp(0.0, 1.0));
                }
            }
        }
    }
    alpha.into_iter().flat_map(|a| [255, 255, 255, (a * 255.0) as u8]).collect()
}

fn sheet_image(rain: bool) -> Image {
    let mut image = Image::new(
        Extent3d { width: sheet_side(rain) as u32, height: sheet_side(rain) as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        sheet_pixels(rain),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = crate::props::repeating_sampler();
    if rain {
        // Zoomed out, a streak is finer than a pixel and would flicker as it slides.
        crate::props::attach_mip_chain(&mut image, crate::props::MipMode::Color);
    }
    image
}

/// A pane of falling snow or rain that hangs before the camera, its texture sliding by.
#[derive(Component)]
struct WeatherSheet {
    /// Share of the way to the ground.
    depth: f32,
    /// How far (in textures) it has slid.
    slid: Vec2,
}

/// The sheets that hang there, and where the camera was.
#[derive(Default)]
struct SheetState {
    hung: Option<(WeatherKind, usize)>,
    camera: Option<(Vec3, f32)>,
}

/// Hang the sheets the weather and the graphics quality call for, and slide each with the
/// fall, the wind and the camera, so the snow stays in the air and not on the glass.
fn fly_weather_sheets(
    mut commands: Commands,
    time: BattleTime,
    options: Option<Res<GameOptions>>,
    weather: Option<Res<MapWeather>>,
    cameras: Query<(&RtsCamera, &Transform, &Projection), Without<WeatherSheet>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut state: Local<SheetState>,
    mut sheets: Query<(Entity, &mut WeatherSheet, &mut Transform, &MeshMaterial3d<StandardMaterial>)>,
) {
    let calm = WeatherHints::default();
    let hints = weather.as_ref().map_or(&calm, |w| &w.0);
    let kind = weather_particle_kind(hints);
    let alpha = sheet_alpha(hints);
    let count = if alpha > 0.0 { sheet_count(level_of(options.as_deref())) } else { 0 };
    let rain = kind == WeatherKind::LightRain;
    if state.hung != Some((kind, count)) {
        state.hung = Some((kind, count));
        for (sheet, ..) in &sheets {
            commands.entity(sheet).despawn();
        }
        if count > 0 {
            let (quad, image) = (meshes.add(Rectangle::new(1.0, 1.0)), images.add(sheet_image(rain)));
            for (i, &depth) in SHEET_DEPTHS.iter().take(count).enumerate() {
                let material = materials.add(StandardMaterial {
                    base_color: if rain { Color::srgba(0.80, 0.84, 0.88, alpha) } else { Color::srgba(0.93, 0.95, 1.0, alpha) },
                    base_color_texture: Some(image.clone()),
                    alpha_mode: AlphaMode::Blend,
                    unlit: true,
                    fog_enabled: false,
                    ..default()
                });
                commands.spawn((
                    Mesh3d(quad.clone()),
                    MeshMaterial3d(material),
                    Transform::from_scale(Vec3::ZERO),
                    NotShadowCaster,
                    NotShadowReceiver,
                    NoFrustumCulling,
                    WeatherSheet { depth, slid: Vec2::splat(i as f32 * 0.37) },
                ));
            }
        }
        return;
    }
    if count == 0 {
        return;
    }
    let Ok((camera, eye, projection)) = cameras.single() else {
        return;
    };
    let Projection::Perspective(lens) = projection else {
        return;
    };
    let dt = time.frame_secs(0.1);
    let (fall, wind) = weather_motion(hints);
    let (was, was_yaw) = state.camera.replace((eye.translation, camera.yaw)).unwrap_or((eye.translation, camera.yaw));
    let moved = eye.translation - was;
    // A jump across the map is not a flight through the snow.
    let moved = if moved.length() > 30.0 { Vec3::ZERO } else { moved };
    let turned = (camera.yaw - was_yaw + TAU * 0.5).rem_euclid(TAU) - TAU * 0.5;
    let (right, up) = (eye.right().as_vec3(), eye.up().as_vec3());
    let drift = (wind - Vec3::Y * fall) * dt - moved;
    // Rain leans with the wind; its streaks slide along themselves.
    let lean = if rain { (wind.dot(right) / fall.max(1.0)).atan().clamp(-0.35, 0.35) } else { 0.0 };
    for (_, mut sheet, mut place, material) in &mut sheets {
        let depth = sheet.depth * camera.distance;
        let size = sheet_size(depth, lens.fov, lens.aspect_ratio);
        *place = Transform {
            translation: eye.translation + eye.forward() * depth,
            rotation: eye.rotation,
            scale: size.extend(1.0),
        };
        // Nearer flakes are bigger on screen and go by faster, as they do.
        let tile = SHEET_TILE_M * (depth / 10.0).max(0.2).sqrt();
        let slide = Vec2::new(drift.dot(right) + turned * depth, drift.dot(up)) / tile;
        // What moves right in the picture has its texture moved left; `v` runs down.
        let slide = Vec2::new(-slide.x, slide.y);
        sheet.slid = (sheet.slid + Vec2::from_angle(lean).rotate(slide)).fract_gl();
        if let Some(mut material) = materials.get_mut(&material.0) {
            material.uv_transform = Affine2::from_scale_angle_translation(Vec2::ONE, lean, sheet.slid)
                * Affine2::from_scale(size / tile);
            material.base_color.set_alpha(alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graphics_presets::GraphicsQuality;

    fn weather(kind: WeatherKind, intensity: f32) -> WeatherHints {
        WeatherHints { kind, intensity, ..default() }
    }

    #[test]
    fn a_low_golden_sun_is_warmer_and_a_winter_sky_cooler_but_only_just() {
        let clear = MapMood::of(&RetailAtmosphere::LANGRES, &WeatherHints::default());
        assert!(clear.daylight == 1.0 && clear.warmth < 0.3 && clear.overcast < 0.05, "{clear:?}");
        let evening = MapMood::of(
            &RetailAtmosphere { sun_angle_degrees: 11.0, ..RetailAtmosphere::LANGRES },
            &WeatherHints::default(),
        );
        assert!(evening.warmth > 0.5 && evening.daylight == 0.0, "{evening:?}");
        let winter = RetailAtmosphere { snow_depth: 0.3, sun_diffuse_intensity: 0.9, ..RetailAtmosphere::LANGRES };
        let snow = MapMood::of(&winter, &weather(WeatherKind::Snowfall, 0.8));
        assert!(snow.overcast > 0.8 && snow.warmth < 0.2, "{snow:?}");

        let rgb = [0xE0, 0xD8, 0xC0];
        let channels = |c: Color| c.to_srgba().to_f32_array_no_alpha();
        let (own, warm, cool) = (rgb.map(|c| f32::from(c) / 255.0), channels(evening.sun(rgb)), channels(snow.sun(rgb)));
        assert!(warm[0] / warm[2] > own[0] / own[2] && cool[0] / cool[2] < own[0] / own[2]);
        for i in 0..3 {
            assert!((warm[i] - own[i]).abs() < 0.07 && (cool[i] - own[i]).abs() < 0.1);
        }
        // Midday on a map with an orange sun: less than half of the orange is left, and the
        // sun is as bright as before.
        let orange = RetailAtmosphere::LANGRES.sun_diffuse_rgb;
        let day = channels(clear.sun(orange));
        let own = orange.map(|c| f32::from(c) / 255.0);
        assert!(day[0] - day[2] < 0.55 * (own[0] - own[2]), "{day:?} of {own:?}");
        assert!((day[1] - own[1]).abs() < 0.03, "{day:?} of {own:?}");
    }

    #[test]
    fn overcast_haze_is_thicker_and_nearer_yet_leaves_the_view_clear() {
        let base = RetailHaze::from_atmosphere(&RetailAtmosphere {
            fog_away_sun_end: 900.0,
            ..RetailAtmosphere::LANGRES
        });
        let (sunny, grey) = (MapMood { warmth: 1.0, overcast: 0.0, daylight: 0.0 }.haze(base), MapMood { warmth: 0.0, overcast: 1.0, daylight: 0.0 }.haze(base));
        assert!(grey.opacity > sunny.opacity && grey.end < sunny.end);
        assert!(sunny.sun_glow > base.sun_glow && base.sun_glow > grey.sun_glow);
        assert_eq!((grey.start, sunny.start), (base.start, base.start));
        assert!(grey.end - grey.start >= RETAIL_HAZE_MIN_RAMP_M);
        assert_eq!(MapMood { warmth: 0.0, overcast: 0.0, daylight: 0.0 }.haze(base), base);
    }

    #[test]
    fn the_mood_follows_the_map_and_does_not_creep() {
        let mut world = World::new();
        world.insert_resource(MapAtmosphere::default());
        world.insert_resource(MapWeather::default());
        let sun = world.spawn(DirectionalLight::default()).id();
        let cam = world.spawn(DistanceFog::default()).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(set_the_mood);
        let look = |world: &World| (world.get::<DirectionalLight>(sun).unwrap().color, world.get::<DistanceFog>(cam).unwrap().color);
        schedule.run(&mut world);
        let first = look(&world);
        for _ in 0..5 {
            schedule.run(&mut world);
        }
        assert_eq!(look(&world), first);
        world.resource_mut::<MapWeather>().0 = weather(WeatherKind::LightRain, 1.0);
        schedule.run(&mut world);
        assert_ne!(look(&world), first);
        world.resource_mut::<MapWeather>().0 = WeatherHints::default();
        schedule.run(&mut world);
        assert_eq!(look(&world), first);
    }

    #[test]
    fn low_graphics_thin_the_flakes_and_hang_no_sheets() {
        assert_eq!(DetailLevel::ALL.map(|l| drawn_particles(180, l)), [0, 45, 126, 180]);
        assert_eq!(DetailLevel::ALL.map(sheet_count), [0, 0, 1, 3]);
        let of = |options: GameOptions| level_of(Some(&options));
        assert_eq!(GraphicsQuality::ALL.map(|graphics_quality| of(GameOptions { graphics_quality, ..default() })), DetailLevel::ALL);
        // Set by hand, it is what it was set to under any preset.
        let snow = GameOptions { graphics_quality: GraphicsQuality::UltraLow, weather_level: Some(DetailLevel::High), ..default() };
        assert_eq!(of(snow), DetailLevel::High);
        assert_eq!(sheet_alpha(&WeatherHints::default()), 0.0);
        let snow = sheet_alpha(&weather(WeatherKind::Snowfall, 1.0));
        let blown = sheet_alpha(&WeatherHints { ground_snow: 0.3, ..default() });
        assert!(blown > 0.0 && blown < snow && snow < 0.7);
        assert!(sheet_alpha(&weather(WeatherKind::LightRain, 1.0)) < snow);
    }

    /// Issue #119: rain is seen, not looked through. Its streaks are half as wide as they were,
    /// fewer and fainter, and it hangs less haze than snow, whose looks stay what they were.
    #[test]
    fn rain_is_thin_and_faint_and_snow_is_as_it_was() {
        let rain = |k| weather(WeatherKind::LightRain, k);
        // Light laid over the picture by one sheet: how much of it is covered, and how strongly.
        let veil = |wet: bool, alpha: f32| {
            let px = sheet_pixels(wet);
            px.chunks(4).map(|p| f32::from(p[3])).sum::<f32>() / (px.len() / 4) as f32 / 255.0 * alpha
        };
        // Before: 46 streaks on 256 texels at 0.14 to 0.28.
        const WAS: f32 = 0.0028;
        for k in [0.3, 0.6, 1.0] {
            let now = veil(true, sheet_alpha(&rain(k)));
            assert!(now > 0.0 && now < 0.4 * WAS, "rain {k}: {now}");
        }
        assert!(SHEET_TILE_M / sheet_side(true) as f32 <= 0.01, "a streak is no wider than a centimetre 10 m off");
        let mood = |w: &WeatherHints| MapMood::of(&RetailAtmosphere::LANGRES, w);
        let base = RetailHaze::from_atmosphere(&RetailAtmosphere::LANGRES);
        let (wet, white) = (mood(&rain(1.0)), mood(&weather(WeatherKind::Snowfall, 1.0)));
        assert!(wet.overcast > 0.0 && wet.overcast <= 0.5 * white.overcast, "{wet:?} {white:?}");
        assert!(wet.haze(base).opacity - base.opacity < 0.04);

        assert_eq!(white.overcast, 1.0);
        assert!((sheet_alpha(&weather(WeatherKind::Snowfall, 0.5)) - 0.47).abs() < 1e-6);
        let snow = sheet_pixels(false);
        assert_eq!(snow.len(), 256 * 256 * 4);
    }

    #[test]
    fn a_sheet_fills_an_ultrawide_view() {
        let fov = 45f32.to_radians();
        for aspect in [16.0 / 9.0, 21.0 / 9.0, 32.0 / 9.0] {
            let size = sheet_size(10.0, fov, aspect);
            let view = 20.0 * (fov * 0.5).tan();
            assert!(size.y > view && size.x > view * aspect);
        }
        assert!(SHEET_DEPTHS.iter().all(|d| (0.1..0.65).contains(d)), "between the eye and the ground");
    }

    #[test]
    fn the_sheet_textures_are_mostly_air() {
        for rain in [false, true] {
            let px = sheet_pixels(rain);
            assert_eq!(px.len(), sheet_side(rain).pow(2) * 4);
            let covered = px.chunks(4).filter(|p| p[3] > 0).count() as f32 / sheet_side(rain).pow(2) as f32;
            assert!((0.003..0.06).contains(&covered), "rain {rain}: {covered}");
        }
    }

    #[test]
    fn sheets_hang_before_the_camera_and_go_with_the_weather() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .insert_resource(GameOptions::default())
            .insert_resource(MapWeather(weather(WeatherKind::Snowfall, 1.0)))
            .add_systems(Update, fly_weather_sheets);
        let camera = RtsCamera {
            focus: Vec3::ZERO,
            distance: 40.0,
            yaw: 0.3,
            pitch: 0.7,
            bounds_half_x: 100.0,
            bounds_half_z: 100.0,
            base_elevation: 0.0,
        };
        let eye = camera.compute_transform();
        app.world_mut().spawn((camera, eye, Projection::Perspective(default())));
        let sheets = |app: &mut App| {
            app.update();
            app.update();
            let w = app.world_mut();
            w.query::<(&WeatherSheet, &Transform)>().iter(w).map(|(_, t)| *t).collect::<Vec<_>>()
        };
        let hung = sheets(&mut app);
        assert_eq!(hung.len(), 3);
        for t in hung {
            let ahead = (t.translation - eye.translation).dot(eye.forward().as_vec3());
            assert!(ahead > 3.0 && ahead < 40.0 && t.scale.x > ahead * 0.5, "{t:?}");
        }
        app.world_mut().resource_mut::<GameOptions>().graphics_quality = GraphicsQuality::Low;
        assert!(sheets(&mut app).is_empty());
        app.world_mut().resource_mut::<GameOptions>().graphics_quality = GraphicsQuality::Medium;
        assert_eq!(sheets(&mut app).len(), 1);
        app.world_mut().resource_mut::<MapWeather>().0 = WeatherHints::default();
        assert!(sheets(&mut app).is_empty(), "the next map is clear");
    }

    #[test]
    fn flakes_are_thinned_and_come_back() {
        let mut world = World::new();
        world.insert_resource(GameOptions { graphics_quality: GraphicsQuality::Low, ..default() });
        world.insert_resource(WeatherPoolState { kind: Some(WeatherKind::Snowfall), count: 100 });
        for _ in 0..100 {
            world.spawn(WeatherParticle { phase: 0.0 });
        }
        let mut schedule = Schedule::default();
        schedule.add_systems(thin_weather_particles);
        schedule.run(&mut world);
        assert_eq!(world.query::<&WeatherParticle>().iter(&world).count(), 25);
        assert!(world.resource::<WeatherPoolState>().kind.is_some());
        world.resource_mut::<GameOptions>().graphics_quality = GraphicsQuality::High;
        schedule.run(&mut world);
        assert_eq!(world.resource::<WeatherPoolState>().kind, None, "the cloud is made again");
    }
}
