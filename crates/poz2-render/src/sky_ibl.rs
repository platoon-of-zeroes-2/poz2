//! Milestone 27 Lane B: the per-map retail sky dome, image-based ambient light from the
//! retail environment cubemaps, the soldier fill light and the retail post-processing.
//!
//! Everything here comes from the map's `.sgb` atmosphere block (`M25-blueprint.md`
//! section 2):
//!
//! * **Sky dome**: `art/environment/skies/<sky_mesh_name>/<sky_mesh_name>.rgm`, its texture
//!   from the model's own `atmospheric_sky` material (`clear_sunset_02.rgt`,
//!   `m01_stalingard_rail_station_dif.rgt`, or the `_side_00_dif` / `_top_00_dif` pair of
//!   the box skies), drawn unlit, unfogged and shadowless, centred on the camera and
//!   turned by `sky_mesh_rotation_radians`.
//! * **Image-based ambient**: `data/art/scenarios/textures/environmentmaps/<ambient_map_name>`
//!   `_dif.dds` (irradiance) and `_spc.dds` (8-mip radiance). Retail files are 128²
//!   `A32B32G32R32F` six-face cubemaps; they are uploaded as `Rgba16Float` (filterable on
//!   every wgpu backend, unlike `Rgba32Float`) cube textures with their mip chains, scaled
//!   by `ambient_scale` and turned by `ambient_light_rotation`. The flat `GlobalAmbientLight`
//!   stays as a low floor so the cubemap carries the sky-above / ground-below tint.
//! * **Soldier fill light**: retail's separate infantry key light (`soldier_light_*`),
//!   a soft, warm, non-shadowing directional light at 9-16% of the sun, so uniforms and
//!   hulls stay readable on their unlit side. Bevy cannot keep a directional light to some
//!   meshes, so it falls on the ground and on armour too: it has to stay small, or it fills
//!   every shadow on the map (v0.94: 20-30% of the sun was three quarters of the light in
//!   Langres' shadows, and maps and tanks looked bleached).
//! * **Post**: `ColorGrading` saturation `1 - desaturation`, a subtle bright-pass `Bloom`
//!   whenever the map's `bp_threshold` is set, and the filmic [`TONE_CURVE`].
//! * **Wartime grade** (Milestone 51b): retail ships `desaturation` 0 on nearly every MP
//!   map (Langres Winter 0.07); its grim look comes from a low tone-map exposure
//!   (`exposure` 0.71-0.93, `tm_middle_grey` 0.142-0.18), steel-grey fog gradients
//!   (`#5f666e`, `#71767f`, `#6b6f73`, `#8a9291` at alpha 91-255), dusty sun colours
//!   (`#d6b48d` Minsk / City 17, `#9a8965` Nordwind) and strong SSAO (2.8-5). The grade
//!   follows that: slightly lower exposure (scaled by the retail value), greyer cool
//!   shadows, dusty highlights, a gentle bleach-bypass contrast and a cool white
//!   balance; snow maps a little colder, dark urban maps a little sootier but never
//!   darker. The sky dome is tinted toward steel grey.
//!
//! Retail is left-handed and the map loads mirrored (`z_engine = -z_relic`), so every
//! retail yaw (sky, ambient rotation) turns the other way in engine space. Bevy samples
//! cubemaps with `z` negated (they are left-handed), which is exactly retail's own axis,
//! so the DDS faces upload untouched.

use bevy::post_process::bloom::{Bloom, BloomCompositeMode, BloomPrefilter};
use bevy::camera::Hdr;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::EnvironmentMapLight;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};
use bevy::render::view::{ColorGrading, ColorGradingGlobal, ColorGradingSection};
use poz2_art::rgt::{DdsCubemap, f32_to_f16_bits};
use poz2_vfs::Vfs;

use crate::{
    GameOptions, MapAtmosphere, RETAIL_AMBIENT_PER_SCALE, RETAIL_SUN_LUX_PER_INTENSITY, RtsCamera, VfsResource,
    retail_sun_direction,
};

/// Folder of the retail image-based-lighting cubemaps.
pub const ENV_MAP_DIR: &str = "data/art/scenarios/textures/environmentmaps";
/// Folder of the retail sky domes.
pub const SKY_DIR: &str = "data/art/environment/skies";
/// Environment map used when a map names none (or one that is missing).
pub const FALLBACK_AMBIENT_MAP: &str = "spring_morning_clear";

/// Image-based ambient brightness (cd/m² per unit of cubemap radiance) per unit of retail
/// `ambient_scale`. With the flat floor below, Langres (spring_morning_clear x 1.45) lights
/// flat ground about as brightly as the pre-M27 flat ambient did, but blue from the sky
/// above and dark from the ground below.
///
/// v0.94: up from 80 as the flat floor came down, so that more of the light in the shade has
/// a direction (sky above, ground below) and less of it is the same on every face. v0.98: up
/// from 95, for a cool sky in the shade of a warm sun; uniforms and hulls in it had gone black.
// data-driven-ok: calibrated by us, no retail field
pub const RETAIL_IBL_PER_SCALE: f32 = 235.0;
/// Share of the pre-M27 flat ambient kept as a floor once the cubemaps are lit. It lights
/// every face alike, so each bit of it takes shape out of a hull or a ditch (v0.94: 0.40
/// before; v0.98: up from 0.31 beside the stronger sky, of which it is a smaller part than it
/// was).
// data-driven-ok: calibrated by us, no retail field
pub const FLAT_AMBIENT_SHARE_WITH_IBL: f32 = 0.48;
/// Horizontal radius the sky dome is scaled to: inside the camera's 1 000 m far plane
/// from every RTS camera height, well outside the 486 m fog wall.
pub const SKY_DOME_RADIUS_M: f32 = 820.0;
/// Soldier fill light as a share of the sun: never below 13 %, never above 21 % (v0.94;
/// 20-30 % before).
pub const SOLDIER_FILL_MIN: f32 = 0.13;
pub const SOLDIER_FILL_MAX: f32 = 0.21;
/// Fill share per unit of retail soldier light intensity (Langres 1.55 -> 17 %).
pub const SOLDIER_FILL_PER_INTENSITY: f32 = 0.11;
/// M30 shadow-crush guard. Image-based ambient never drops below this `ambient_scale`:
/// City 17 Spring (0.52) and Minsk Pocket (0.48) crushed shaded brick and timber walls
/// to near black. Maps at or above it (Langres 1.45, the snow maps) are untouched. v0.94:
/// down from 0.78, balanced so dark maps keep contrast without crushing shadows.
pub const IBL_AMBIENT_SCALE_FLOOR: f32 = 0.74;
/// Below this retail `ambient_scale` a map counts as low-ambient and also gets a little
/// more sky-bounce floor and soldier fill ([`SkyIblConfig::low_ambient_lift`]).
pub const LOW_AMBIENT_SCALE: f32 = 0.80;
/// Extra share of the flat ambient kept as sky bounce at full low-ambient lift.
pub const LOW_AMBIENT_FLAT_SHARE_BOOST: f32 = 0.10;
/// Soldier fill minimum at full low-ambient lift (still within [`SOLDIER_FILL_MAX`]).
pub const LOW_AMBIENT_SOLDIER_FILL_MIN: f32 = 0.18;
/// Distance of the fill light's transform from the map centre (direction is all that counts).
const FILL_LIGHT_DISTANCE_M: f32 = 260.0;
/// Colour grading (M43): lift on every map (linear). A lift is a veil of grey over everything
/// dark, so it stays small (v0.98: 0.003 before, when nothing else opened the shade).
pub const GRADE_SHADOW_LIFT: f32 = 0.0015;
/// Extra shadow lift at full low-ambient lift (City 17 Spring, Minsk Pocket; 0.008 before).
pub const GRADE_LOW_AMBIENT_SHADOW_LIFT: f32 = 0.0060;
/// Gamma of the grade (v0.98): opens the shade under [`TONE_CURVE`], whose toe closes it, and
/// leaves the sunlit tones to the exposure...
// data-driven-ok: calibrated by us, no retail field
pub const GRADE_GAMMA: f32 = 1.16;
/// ...and under a covered sky (snow, rain, a dark town), where there is little sun to read by.
// data-driven-ok: calibrated by us, no retail field
pub const GRADE_OVERCAST_GAMMA: f32 = 1.27;
/// Where the grade's mid tones begin and end. Bevy drops its shadow section at a step a little
/// under a lit mid grey, which drew an edge across every soft shadow. Starting the mid tones
/// below black makes one curve of the two.
pub const GRADE_MIDTONES: std::ops::Range<f32> = -0.1..0.7;
/// Highlight gain: under 1 so bright stone and sun glints keep detail and sunlit
/// tones stay dusty, never candy-bright (Milestone 51b: 0.98 -> 0.96)...
pub const GRADE_HIGHLIGHT_GAIN: f32 = 0.96;
/// ...and lower on snow maps so a sunlit snowfield never washes to flat white.
pub const GRADE_SNOW_HIGHLIGHT_GAIN: f32 = 0.93;
/// #91: direct sun on flat ground (lux, weighted by the luminance of its colour) at which dry
/// ground begins to glare, and at which the damping is whole. The camera's exposure is fixed, so
/// a high white sun runs pale earth into the shoulder of the tone curve. A calibration of ours:
/// retail has no field for it.
// data-driven-ok: calibrated by us, no retail field
pub const DRY_GLARE_SUN_LUX: (f32, f32) = (6_500.0, 11_000.0);
/// Exposure (EV) taken off at full glare...
pub const GRADE_GLARE_EXPOSURE_EV: f32 = -0.30;
/// ...and what the highlights lose in gain and take on in gamma: a soft shoulder over pale ground.
pub const GRADE_GLARE_HIGHLIGHT_GAIN: f32 = -0.05;
pub const GRADE_GLARE_HIGHLIGHT_GAMMA: f32 = 0.10;
/// Milestone 51b wartime grade: post-tonemap saturation as a share of the retail value. The
/// gamma takes colour out as it opens the shade; this gives it back to olive, earth and brick
/// (v0.98: 0.92 before).
pub const GRADE_WARTIME_SATURATION: f32 = 1.03;
/// Extra post saturation share on dark urban maps (soot), at full low-ambient lift or ash.
pub const GRADE_URBAN_SOOT_SATURATION: f32 = 0.96;
/// Saturation of the highlights: dusty.
pub const GRADE_HIGHLIGHT_SATURATION: f32 = 0.90;
/// Exposure offset (EV) of the wartime grade before the retail exposure share.
pub const GRADE_WARTIME_EXPOSURE_EV: f32 = -0.15;
/// Share of `log2(retail exposure / reference)` the grade follows, and the reference.
pub const GRADE_RETAIL_EXPOSURE_SHARE: f32 = 0.25;
pub const GRADE_RETAIL_EXPOSURE_REFERENCE: f32 = 0.80;
/// Exposure never drops below this (EV), whatever the map, before the glare of a dry one.
pub const GRADE_MIN_EXPOSURE_EV: f32 = -0.30;
/// Share of the darkening a dark (low-ambient) map is spared, at full lift.
pub const GRADE_LOW_AMBIENT_EXPOSURE_RELIEF: f32 = 0.7;
/// The camera's tone curve. Bevy's own choice (`TonyMcMapface`) is made to be neutral: it
/// lifts the shade and pulls colour out of anything bright, which on ground lit by a hazy
/// sun reads as bleached. The ACES curve has the toe and the shoulder of the film look
/// retail grades to.
pub const TONE_CURVE: Tonemapping = Tonemapping::AcesFitted;
/// Exposure (EV) that puts mid tones under [`TONE_CURVE`] where they were: the fitted ACES
/// curve is darker than Bevy's own for the same light. v0.98: 0.68 before [`GRADE_GAMMA`] and
/// the stronger sky did part of that.
pub const TONE_CURVE_EXPOSURE_EV: f32 = 0.26;
/// White balance (Bevy `temperature`, CIE x offset; negative is cooler): steel grey...
pub const GRADE_WARTIME_TEMPERATURE: f32 = -0.008;
/// ...and colder on snow maps (overcast blue-grey).
pub const GRADE_SNOW_TEMPERATURE: f32 = -0.012;
/// Langres' retail `exposure` (the fallback when a block has none).
pub const RETAIL_EXPOSURE_LANGRES: f32 = 0.753;
/// Linear multiplier on the sky dome's texture: a little darker and cooler, toward the
/// steel-grey fog the map edges dissolve into.
pub const SKY_DOME_WARTIME_TINT: [f32; 3] = [0.88, 0.90, 0.94];
/// Illuminance (lux) of a unit of image-based or flat ambient radiance on flat ground
/// (cosine-weighted hemisphere: pi).
#[allow(dead_code)] // `sun_to_shade_ratio`: calibration checks and M43 Lane B.
pub const SHADE_LUX_PER_NIT: f32 = std::f32::consts::PI;
/// Sun shadow depth bias (world units) under a sun overhead...
///
/// M86: measured on drawn pictures (`light_tests.rs`). It moves the test toward the sun,
/// along the shadow's own ray, so unlike the normal bias it takes nothing off a shadow's
/// length; at these few centimetres it opens no gap at the foot of things either. Twice what
/// it was, so that the normal bias could come down.
pub const SUN_SHADOW_DEPTH_BIAS_HIGH: f32 = 0.032;
/// ...and under a grazing sun, where acne on rolling ground is worst.
pub const SUN_SHADOW_DEPTH_BIAS_LOW: f32 = 0.064;
/// Sun shadow normal bias (shadow-map texels) under a sun overhead: small, so a
/// sandbag's or a soldier's shadow stays attached to its feet (no Peter-Panning)...
pub const SUN_SHADOW_NORMAL_BIAS_HIGH: f32 = 1.0;
/// ...rising under a low sun, where the terrain faces it at a grazing angle. Each texel of
/// it lifts the ground out of the tips of the shadows on it, so it is no more than the
/// ground needs: 0.1 to 0.2 texels over where speckles begin (M86; 1.1 to 2.3 before).
pub const SUN_SHADOW_NORMAL_BIAS_LOW: f32 = 1.9;

/// Calibrated `(shadow_depth_bias, shadow_normal_bias)` for the shadowing sun at
/// `elevation_deg` above the horizon, sized for the 2048² map and the 42 m first cascade
/// (`main.rs` `sun_shadow_cascades`): the bias follows `1 - sin(elevation)`, so a high sun
/// keeps contact shadows tight and a low sun keeps sloped ground free of acne.
pub fn sun_shadow_bias(elevation_deg: f32) -> (f32, f32) {
    let e = if elevation_deg.is_finite() { elevation_deg.clamp(1.0, 90.0) } else { 32.0 };
    let t = (1.0 - e.to_radians().sin()).clamp(0.0, 1.0);
    let depth = SUN_SHADOW_DEPTH_BIAS_HIGH + (SUN_SHADOW_DEPTH_BIAS_LOW - SUN_SHADOW_DEPTH_BIAS_HIGH) * t;
    let normal = SUN_SHADOW_NORMAL_BIAS_HIGH + (SUN_SHADOW_NORMAL_BIAS_LOW - SUN_SHADOW_NORMAL_BIAS_HIGH) * t;
    (depth, normal)
}

/// Retail infantry key light (`soldier_light_*` of the atmosphere block).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoldierLight {
    pub orbit_degrees: f32,
    pub angle_degrees: f32,
    pub rgb: [u8; 3],
    pub intensity: f32,
}

/// The atmosphere values this module consumes, decoded and clamped.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyIblConfig {
    /// `art/environment/skies/<name>/<name>.rgm` (empty: no dome).
    pub sky_mesh_name: String,
    /// Retail yaw of the dome (already including the sun orbit when relative).
    pub sky_rotation_radians: f32,
    /// `environmentmaps/<name>_dif.dds` / `_spc.dds`.
    pub ambient_map_name: String,
    pub ambient_scale: f32,
    /// Retail yaw of the ambient cubemaps (already including the sun orbit when relative).
    pub ambient_rotation_radians: f32,
    pub sun_diffuse_rgb: [u8; 3],
    pub sun_diffuse_intensity: f32,
    /// Height of the sun over the horizon.
    pub sun_angle_degrees: f32,
    pub soldier_light: SoldierLight,
    pub desaturation: f32,
    /// Retail tone-map `exposure` (0.71-0.93 on the MP maps; Langres 0.753).
    pub retail_exposure: f32,
    /// Retail bright-pass threshold; `0` disables bloom (Minsk, City 17 spring).
    pub bp_threshold: f32,
    /// `> 0` on snow maps: bloom stays even gentler so snowfields never wash out.
    pub snow_depth: f32,
    /// Falling-weather hints (Milestone 43) for the particle systems.
    pub weather: WeatherHints,
}

/// What falls from (or drifts through) a map's sky, for the weather particles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WeatherKind {
    #[default]
    Clear,
    /// Retail snow particles (`snow_*.rgt` rain texture).
    Snowfall,
    /// Retail rain particles (`rain_*.rgt`).
    LightRain,
    /// No retail precipitation, but a burning, ruined map (scorched-earth or
    /// Stalingrad skies): slow embers and ash.
    AshDrift,
}

/// Per-map weather particle hints, decoded from the retail `.atmosphere` block
/// (`rain_particle_*`, `wind_*`, `snow_depth`) and the map's sky and name.
#[derive(Debug, Clone, PartialEq)]
pub struct WeatherHints {
    pub kind: WeatherKind,
    /// 0 (none) .. 1 (heavy), from the retail particle density.
    pub intensity: f32,
    /// Horizontal drift of the particles (engine xz, m/s), along the retail wind bearing
    /// with the same convention as the smoke drift in `main.rs`.
    pub wind: Vec3,
    /// How fast a particle falls (m/s): snow ~1, rain ~6-9, ash a slow 0.3.
    pub fall_speed_mps: f32,
    /// Retail particle texture (`art/scenarios/textures/rain/snow_01`), when named.
    pub particle_texture: String,
    /// Retail `snow_depth` (> 0 on a snow-covered map, falling or not).
    pub ground_snow: f32,
}

impl Default for WeatherHints {
    fn default() -> Self {
        Self {
            kind: WeatherKind::Clear,
            intensity: 0.0,
            wind: Vec3::ZERO,
            fall_speed_mps: 0.0,
            particle_texture: String::new(),
            ground_snow: 0.0,
        }
    }
}

/// Words in a sky, ambient map or scenario name that mark a burning, ruined map.
const ASH_NAME_HINTS: &[&str] = &["scorched", "burn", "fire", "smoke", "ash", "stalingrad", "ruin", "rubble"];
/// Ash and embers are a soft effect: never denser than this.
pub const ASH_DRIFT_INTENSITY: f32 = 0.3;

impl WeatherHints {
    /// Hints from a decoded retail atmosphere. `names` are extra names to look for burnt
    /// ruins in (the scenario path); the sky and ambient map names are always checked.
    pub fn from_atmosphere(a: &poz2_map::Atmosphere, names: &str) -> Self {
        let density = finite_or(a.rain_particle_density, 0.0).max(0.0);
        let speed = finite_or(a.rain_particle_speed, 0.0).max(0.0);
        let tex = a.rain_particle_texture_name.trim().replace('\\', "/").to_ascii_lowercase();
        let tex = tex.strip_prefix("data:").unwrap_or(&tex).trim_end_matches(".rgt").to_string();
        let ground_snow = finite_or(a.snow_depth, 0.0).max(0.0);
        let bearing = finite_or(a.wind_direction, 0.0).to_radians();
        let strength = finite_or(a.wind_strength, 0.0).clamp(0.0, 10.0);
        let wind_factor = if a.rain_particle_wind_factor.is_finite() && a.rain_particle_wind_factor > 0.0 {
            a.rain_particle_wind_factor.clamp(0.25, 3.0)
        } else {
            1.0
        };
        let dir = Vec3::new(bearing.sin(), 0.0, bearing.cos());
        let kind = if density > 0.0 {
            if tex.contains("snow") {
                WeatherKind::Snowfall
            } else if tex.contains("rain") || speed >= 5.0 || ground_snow <= 0.0 {
                WeatherKind::LightRain
            } else {
                WeatherKind::Snowfall
            }
        } else {
            let hay = format!("{} {} {}", a.sky_mesh_name, a.ambient_map_name, names).to_ascii_lowercase();
            if ASH_NAME_HINTS.iter().any(|w| hay.contains(w)) && ground_snow <= 0.0 {
                WeatherKind::AshDrift
            } else {
                WeatherKind::Clear
            }
        };
        // Retail densities run 1 (a few flakes) to 100 (Bocage's drizzle); ease them
        // into 0..1, and thin the "very light" / "light" rain textures further.
        let mut intensity = match kind {
            WeatherKind::Clear => 0.0,
            WeatherKind::AshDrift => ASH_DRIFT_INTENSITY,
            _ => density / (density + 10.0),
        };
        if kind == WeatherKind::LightRain {
            if tex.contains("very_light") {
                intensity *= 0.5;
            } else if tex.contains("light") {
                intensity *= 0.7;
            }
        }
        let (fall_speed_mps, drift) = match kind {
            WeatherKind::Clear => (0.0, 0.0),
            WeatherKind::Snowfall => ((0.8 + 0.25 * speed).clamp(0.8, 2.0), 0.6),
            WeatherKind::LightRain => ((5.0 + 0.12 * speed).clamp(5.0, 9.0), 0.35),
            WeatherKind::AshDrift => (0.3, 0.5),
        };
        Self {
            kind,
            intensity: intensity.clamp(0.0, 1.0),
            wind: dir * (strength * drift * wind_factor).clamp(0.0, 5.0),
            fall_speed_mps,
            particle_texture: if matches!(kind, WeatherKind::Snowfall | WeatherKind::LightRain) {
                tex
            } else {
                String::new()
            },
            ground_snow,
        }
    }

    /// Hints for `map` (its atmosphere plus its scenario path), or clear skies.
    #[allow(dead_code)] // M43 Lane B (main.rs) reads hints through `MapWeather` or this.
    pub fn for_map(map: &poz2_map::ScenarioMap) -> Self {
        map.atmosphere()
            .map(|a| Self::from_atmosphere(a, &map.vfs_base))
            .unwrap_or_default()
    }

    /// Whether anything falls or drifts at all.
    #[allow(dead_code)] // M43 Lane B (main.rs).
    pub fn is_active(&self) -> bool {
        self.kind != WeatherKind::Clear && self.intensity > 0.0
    }
}

impl Default for SkyIblConfig {
    fn default() -> Self {
        Self::langres_default()
    }
}

fn finite_or(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

impl SkyIblConfig {
    /// Langres (`clear_sunset_02`, `spring_morning_clear` x 1.45, soldier light 230° / 32°).
    pub fn langres_default() -> Self {
        Self {
            sky_mesh_name: "clear_sunset_02".into(),
            sky_rotation_radians: 0.0,
            ambient_map_name: FALLBACK_AMBIENT_MAP.into(),
            ambient_scale: 1.45,
            ambient_rotation_radians: 0.0,
            sun_diffuse_rgb: [0xF5, 0xE2, 0xB4],
            sun_diffuse_intensity: 1.8,
            sun_angle_degrees: 32.0,
            soldier_light: SoldierLight {
                orbit_degrees: 230.0,
                angle_degrees: 32.0,
                rgb: [0xF5, 0xE2, 0xB4],
                intensity: 1.55,
            },
            desaturation: 0.0,
            retail_exposure: RETAIL_EXPOSURE_LANGRES,
            bp_threshold: 5.8,
            snow_depth: 0.0,
            weather: WeatherHints::default(),
        }
    }

    /// Values from a decoded retail `SCEN/GEWD/ATMO` block, clamped to the audited range.
    pub fn from_map_atmosphere(a: &poz2_map::Atmosphere) -> Self {
        let base = Self::langres_default();
        let sun_orbit = finite_or(a.sun_orbit_degrees, 340.0);
        let relative = |flag: u8, deg: f32| {
            if flag == 1 {
                (deg + sun_orbit).rem_euclid(360.0)
            } else {
                deg.rem_euclid(360.0)
            }
        };
        // Retail atmospheres name the sky either bare (`clear_sunset_02`) or as the full
        // mesh path (`art/environment/skies/clear_sunset_02/clear_sunset_02.rgm`), and the
        // ambient map sometimes with its `_dif.dds`/`_spc.dds` suffix: keep the stem.
        let name = |s: &str| {
            let s = s.trim().replace('\\', "/").to_ascii_lowercase();
            let leaf = s.rsplit('/').next().unwrap_or("").to_string();
            let leaf = [".rgm", ".dds", ".rgt"]
                .iter()
                .find_map(|ext| leaf.strip_suffix(ext))
                .unwrap_or(&leaf)
                .to_string();
            ["_dif", "_spc"]
                .iter()
                .find_map(|sfx| leaf.strip_suffix(sfx))
                .unwrap_or(&leaf)
                .to_string()
        };
        let rgb = |c: poz2_map::AtmoColour| [c.r, c.g, c.b];
        let dim = |c: [u8; 3]| c.iter().copied().max().unwrap_or(0) < 48;
        let sun_rgb = if dim(rgb(a.sun_diffuse_colour)) {
            base.sun_diffuse_rgb
        } else {
            rgb(a.sun_diffuse_colour)
        };
        let soldier_rgb = if dim(rgb(a.soldier_light_diffuse_colour)) {
            sun_rgb
        } else {
            rgb(a.soldier_light_diffuse_colour)
        };
        let ambient_rotation = finite_or(a.ambient_light_rotation, 0.0)
            + if a.ambient_light_orbit_relative_to_sunlight_orbit == 1 {
                sun_orbit.to_radians()
            } else {
                0.0
            };
        let sky_rotation = finite_or(a.sky_mesh_rotation_radians, 0.0)
            + if a.sky_orbit_relative_to_sunlight_orbit == 1 {
                sun_orbit.to_radians()
            } else {
                0.0
            };
        let ambient_map_name = name(&a.ambient_map_name);
        Self {
            sky_mesh_name: name(&a.sky_mesh_name),
            sky_rotation_radians: sky_rotation,
            ambient_map_name: if ambient_map_name.is_empty() {
                base.ambient_map_name.clone()
            } else {
                ambient_map_name
            },
            ambient_scale: finite_or(a.ambient_scale, base.ambient_scale).clamp(0.3, 2.6),
            ambient_rotation_radians: ambient_rotation,
            sun_diffuse_rgb: sun_rgb,
            sun_diffuse_intensity: finite_or(a.sun_diffuse_intensity, base.sun_diffuse_intensity)
                .clamp(0.6, 3.2),
            sun_angle_degrees: finite_or(a.sun_angle_degrees, base.sun_angle_degrees).clamp(8.0, 85.0),
            soldier_light: SoldierLight {
                orbit_degrees: relative(
                    a.soldier_light_orbit_relative_to_sunlight_orbit,
                    finite_or(a.soldier_light_orbit_degrees, 230.0),
                ),
                angle_degrees: finite_or(a.soldier_light_angle_degrees, 32.0).clamp(8.0, 85.0),
                rgb: soldier_rgb,
                intensity: finite_or(a.soldier_light_diffuse_intensity, 1.0).max(0.0),
            },
            desaturation: finite_or(a.desaturation, 0.0),
            retail_exposure: if a.exposure.is_finite() && a.exposure > 0.05 {
                a.exposure.clamp(0.3, 2.0)
            } else {
                RETAIL_EXPOSURE_LANGRES
            },
            bp_threshold: finite_or(a.bp_threshold, 0.0).max(0.0),
            snow_depth: finite_or(a.snow_depth, 0.0).max(0.0),
            weather: WeatherHints::from_atmosphere(a, ""),
        }
    }

    /// The decoded atmosphere of `map`, or Langres when it has none.
    pub fn for_map(map: &poz2_map::ScenarioMap) -> Self {
        match map.atmosphere() {
            Some(a) => Self {
                weather: WeatherHints::from_atmosphere(a, &map.vfs_base),
                ..Self::from_map_atmosphere(a)
            },
            None => Self::langres_default(),
        }
    }

    /// Engine rotation of the ambient cubemaps (retail yaw mirrored by `z = -z_relic`).
    pub fn ambient_rotation(&self) -> Quat {
        Quat::from_rotation_y(-self.ambient_rotation_radians)
    }

    /// Engine rotation of the sky dome.
    pub fn sky_rotation(&self) -> Quat {
        Quat::from_rotation_y(-self.sky_rotation_radians)
    }

    /// The `ambient_scale` the image-based light uses: the retail value, never below
    /// [`IBL_AMBIENT_SCALE_FLOOR`] so dark, low-ambient maps keep their shaded walls
    /// readable. Brighter maps pass through unchanged.
    pub fn effective_ambient_scale(&self) -> f32 {
        self.ambient_scale.max(IBL_AMBIENT_SCALE_FLOOR)
    }

    /// `0` at or above [`LOW_AMBIENT_SCALE`], easing to `1` at an `ambient_scale` of
    /// 0.5 and below: how much extra sky bounce and soldier fill a dark map gets.
    pub fn low_ambient_lift(&self) -> f32 {
        let t = ((LOW_AMBIENT_SCALE - self.ambient_scale) / (LOW_AMBIENT_SCALE - 0.5)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// `EnvironmentMapLight::intensity`.
    pub fn ibl_intensity(&self) -> f32 {
        RETAIL_IBL_PER_SCALE * self.effective_ambient_scale()
    }

    /// The flat `GlobalAmbientLight` floor kept under the cubemaps: a share of the flat
    /// ambient, raised gently on low-ambient maps as sky bounce into the shade.
    pub fn flat_ambient_with_ibl(&self) -> f32 {
        let share = FLAT_AMBIENT_SHARE_WITH_IBL + LOW_AMBIENT_FLAT_SHARE_BOOST * self.low_ambient_lift();
        RETAIL_AMBIENT_PER_SCALE * self.effective_ambient_scale() * share
    }

    /// Lowest soldier fill share for this map: [`SOLDIER_FILL_MIN`], rising toward
    /// [`LOW_AMBIENT_SOLDIER_FILL_MIN`] on low-ambient maps.
    pub fn soldier_fill_min(&self) -> f32 {
        SOLDIER_FILL_MIN + (LOW_AMBIENT_SOLDIER_FILL_MIN - SOLDIER_FILL_MIN) * self.low_ambient_lift()
    }

    /// Fill light share of the sun: [`SOLDIER_FILL_PER_INTENSITY`] `x` the soldier light's
    /// intensity, kept in 9-16 % (14-16 % on the darkest maps).
    pub fn soldier_fill_ratio(&self) -> f32 {
        let i = self.soldier_light.intensity;
        let min = self.soldier_fill_min();
        if i > 0.0 {
            (SOLDIER_FILL_PER_INTENSITY * i).clamp(min, SOLDIER_FILL_MAX)
        } else {
            min
        }
    }

    /// The soldier fill light: soft, warm, never shadowing.
    pub fn soldier_fill_light(&self) -> (DirectionalLight, Transform) {
        let sun_lux = RETAIL_SUN_LUX_PER_INTENSITY * self.sun_diffuse_intensity;
        let [r, g, b] = self.soldier_light.rgb;
        // Retail's fill is as orange as its sun; by day bounce light is nearly white.
        let warm = Color::srgb_u8(r, g, b).mix(&Color::srgb(0.98, 0.96, 0.92), 0.45);
        let dir = retail_sun_direction(
            self.soldier_light.orbit_degrees,
            self.soldier_light.angle_degrees.max(8.0),
        );
        (
            DirectionalLight {
                color: warm,
                illuminance: sun_lux * self.soldier_fill_ratio(),
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_translation(dir * FILL_LIGHT_DISTANCE_M).looking_at(Vec3::ZERO, Vec3::Y),
        )
    }

    /// This sky with the snow of the retail atmosphere when present (the sky resource is built
    /// from the same block; this only matters for hand-built test resources).
    fn with_snow_of(&self, atmo: Option<&MapAtmosphere>) -> Self {
        let snow_depth = atmo.map_or(self.snow_depth, |a| a.0.snow_depth.max(self.snow_depth));
        Self { snow_depth, ..self.clone() }
    }

    /// `ColorGrading` post saturation.
    pub fn post_saturation(&self) -> f32 {
        (1.0 - self.desaturation).clamp(0.5, 1.15)
    }

    /// Whether this is a dark, sooty urban map: low retail ambient or burning ruins.
    pub fn urban_soot(&self) -> f32 {
        let ash = if self.weather.kind == WeatherKind::AshDrift { 1.0 } else { 0.0 };
        self.low_ambient_lift().max(ash)
    }

    /// Wartime exposure offset (EV): a little under neutral, following a share of the
    /// map's retail exposure, spared on dark low-ambient maps so shade never crushes.
    pub fn wartime_exposure_ev(&self) -> f32 {
        let retail = if self.retail_exposure.is_finite() && self.retail_exposure > 0.05 {
            self.retail_exposure
        } else {
            RETAIL_EXPOSURE_LANGRES
        };
        let ev = GRADE_WARTIME_EXPOSURE_EV
            + GRADE_RETAIL_EXPOSURE_SHARE * (retail / GRADE_RETAIL_EXPOSURE_REFERENCE).log2();
        let ev = ev.clamp(GRADE_MIN_EXPOSURE_EV, 0.0);
        ev * (1.0 - GRADE_LOW_AMBIENT_EXPOSURE_RELIEF * self.low_ambient_lift())
            + GRADE_GLARE_EXPOSURE_EV * self.dry_glare()
    }

    /// Direct sun on flat ground, in lux weighted by the luminance of its colour.
    fn sun_on_ground_lux(&self) -> f32 {
        let [r, g, b] = self.sun_diffuse_rgb;
        let colour = Color::srgb_u8(r, g, b).to_linear();
        crate::RETAIL_SUN_LUX_PER_INTENSITY
            * self.sun_diffuse_intensity
            * colour.luminance()
            * self.sun_angle_degrees.to_radians().sin()
    }

    /// `0..=1`: how far a strong, high sun bleaches the dry ground of this map (#91). None on
    /// snow (it has a grade of its own), in the rain, or on a dark, low-ambient map.
    pub fn dry_glare(&self) -> f32 {
        if self.snow_depth > 0.0 || matches!(self.weather.kind, WeatherKind::LightRain | WeatherKind::Snowfall) {
            return 0.0;
        }
        let (from, full) = DRY_GLARE_SUN_LUX;
        let t = ((self.sun_on_ground_lux() - from) / (full - from)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t) * (1.0 - self.low_ambient_lift())
    }

    /// Post-tonemap saturation of the wartime grade: the retail value, muted.
    pub fn wartime_post_saturation(&self) -> f32 {
        let soot = 1.0 - (1.0 - GRADE_URBAN_SOOT_SATURATION) * self.urban_soot();
        self.post_saturation() * GRADE_WARTIME_SATURATION * soot
    }

    /// `0..=1`: how far the sky of this map is covered: whole on snow and in the rain, else as
    /// dark as the map is.
    pub fn overcast(&self) -> f32 {
        let wet = matches!(self.weather.kind, WeatherKind::LightRain | WeatherKind::Snowfall);
        if self.snow_depth > 0.0 || wet { 1.0 } else { self.low_ambient_lift() }
    }

    /// The camera's colour grading: retail's saturation muted toward the wartime palette of
    /// Milestone 51b, exposed for [`TONE_CURVE`], with one gamma from black to the highlights
    /// that keeps shade readable (more under a covered sky), a hair of lift, a cool white balance
    /// and dusty highlights whose gain stays under 1, so sunlit snow and pale stone keep their
    /// texture.
    pub fn color_grading(&self) -> ColorGrading {
        let snow = self.snow_depth > 0.0;
        let glare = self.dry_glare();
        let tones = ColorGradingSection {
            gamma: GRADE_GAMMA + (GRADE_OVERCAST_GAMMA - GRADE_GAMMA) * self.overcast(),
            lift: GRADE_SHADOW_LIFT + GRADE_LOW_AMBIENT_SHADOW_LIFT * self.low_ambient_lift(),
            ..default()
        };
        ColorGrading {
            global: ColorGradingGlobal {
                exposure: self.wartime_exposure_ev() + TONE_CURVE_EXPOSURE_EV,
                temperature: if snow { GRADE_SNOW_TEMPERATURE } else { GRADE_WARTIME_TEMPERATURE },
                post_saturation: self.wartime_post_saturation(),
                midtones_range: GRADE_MIDTONES,
                ..default()
            },
            shadows: tones,
            midtones: tones,
            highlights: ColorGradingSection {
                gain: if snow { GRADE_SNOW_HIGHLIGHT_GAIN } else { GRADE_HIGHLIGHT_GAIN }
                    + GRADE_GLARE_HIGHLIGHT_GAIN * glare,
                gamma: tones.gamma + GRADE_GLARE_HIGHLIGHT_GAMMA * glare,
                saturation: GRADE_HIGHLIGHT_SATURATION,
                ..tones
            },
        }
    }

    /// Linear tint of the sky dome texture ([`SKY_DOME_WARTIME_TINT`]).
    pub fn sky_dome_tint(&self) -> Color {
        let [r, g, b] = SKY_DOME_WARTIME_TINT;
        Color::linear_rgb(r, g, b)
    }

    /// Sun illuminance on flat ground under a sun `elevation_deg` high, against the
    /// light that reaches ground the sun cannot see (soldier fill + image-based and
    /// flat ambient, as lux). Natural daylight sits around 3:1 to 8:1: below that the
    /// shadows read washed out, above it they crush.
    #[allow(dead_code)] // Calibration checks and M43 Lane B.
    pub fn sun_to_shade_ratio(&self, elevation_deg: f32) -> f32 {
        let sun_lux = crate::RETAIL_SUN_LUX_PER_INTENSITY * self.sun_diffuse_intensity;
        let direct = sun_lux * elevation_deg.clamp(1.0, 90.0).to_radians().sin();
        let fill = sun_lux * self.soldier_fill_ratio() * 0.5;
        let ambient = (self.ibl_intensity() + self.flat_ambient_with_ibl()) * SHADE_LUX_PER_NIT;
        (direct + fill + ambient) / (fill + ambient).max(1.0)
    }

    /// Current falling-weather hints.
    #[allow(dead_code)] // M43 Lane B (main.rs).
    pub fn weather_hints(&self) -> &WeatherHints {
        &self.weather
    }

    /// Retail bright-pass bloom, or `None` when the map turns it off (`bp_threshold == 0`).
    ///
    /// Additive with a hard-ish prefilter so only genuinely bright pixels (muzzle flashes,
    /// fire, sun glints) bloom; ordinary ground never contributes. Snow maps get a higher
    /// threshold and a weaker glow so a sunlit snowfield never washes out.
    pub fn bloom(&self) -> Option<Bloom> {
        if self.bp_threshold <= 0.0 {
            return None;
        }
        let snow = self.snow_depth > 0.0;
        let base = (self.bp_threshold * 0.32).clamp(1.2, 3.2);
        let threshold = if snow { (base * 1.45).min(4.0) } else { base };
        Some(Bloom {
            intensity: if snow { 0.035 } else { 0.06 },
            low_frequency_boost: 0.35,
            low_frequency_boost_curvature: 0.95,
            high_pass_frequency: 1.0,
            prefilter: BloomPrefilter {
                threshold,
                threshold_softness: 0.4,
            },
            composite_mode: BloomCompositeMode::Additive,
            ..Bloom::NATURAL
        })
    }

    pub fn dif_path(&self) -> String {
        format!("{ENV_MAP_DIR}/{}_dif.dds", self.ambient_map_name)
    }

    pub fn spc_path(&self) -> String {
        format!("{ENV_MAP_DIR}/{}_spc.dds", self.ambient_map_name)
    }

    pub fn sky_rgm_path(&self) -> Option<String> {
        (!self.sky_mesh_name.is_empty())
            .then(|| format!("{SKY_DIR}/{0}/{0}.rgm", self.sky_mesh_name))
    }
}

/// The loaded map's sky / IBL / post settings. Inserted next to [`MapAtmosphere`] by
/// `setup_scene` and every map reload; [`apply_sky_ibl`] reacts to it.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct MapSkyIbl(pub SkyIblConfig);

/// The retail sky dome (one entity per sky submesh).
#[derive(Component)]
pub struct SkyDome;

/// The soldier fill light (never the battlefield sun; `apply_map_atmosphere` skips it).
#[derive(Component)]
pub struct SoldierFillLight;

/// The current map's falling-weather hints, kept in step with [`MapSkyIbl`] by
/// [`sync_map_weather`]. `main.rs` reads it to drive snow, rain and drifting embers.
#[derive(Resource, Debug, Clone, PartialEq, Default)]
pub struct MapWeather(pub WeatherHints);

/// Whether the current map's environment cubemaps are lit (the flat ambient floor applies).
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq)]
pub struct SkyIblState {
    pub ibl_active: bool,
    pub flat_ambient: f32,
}

pub struct SkyIblPlugin;

impl Plugin for SkyIblPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MapSkyIbl>()
            .init_resource::<SkyIblState>()
            .init_resource::<MapWeather>()
            .add_systems(
                Update,
                (
                    apply_sky_ibl,
                    follow_picture_sliders,
                    sync_map_weather,
                    calibrate_sun_shadows,
                    hold_flat_ambient_floor,
                    follow_camera_sky_dome,
                )
                    .chain()
                    .after(crate::apply_map_atmosphere),
            );
    }
}

/// Convert a decoded DDS cubemap into a Bevy cube `Image` (`Rgba16Float`, six array
/// layers, full mip chain, cube view).
pub fn cubemap_image(cube: &DdsCubemap) -> Image {
    let mut data = Vec::with_capacity(cube.rgba.len() * 2);
    for &v in &cube.rgba {
        data.extend_from_slice(&f32_to_f16_bits(v.max(0.0)).to_le_bytes());
    }
    let mut image = Image {
        data: Some(data),
        asset_usage: RenderAssetUsages::RENDER_WORLD,
        ..default()
    };
    image.texture_descriptor.size = Extent3d {
        width: cube.size,
        height: cube.size,
        depth_or_array_layers: 6,
    };
    image.texture_descriptor.dimension = TextureDimension::D2;
    image.texture_descriptor.format = TextureFormat::Rgba16Float;
    image.texture_descriptor.mip_level_count = cube.mip_count.max(1);
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        address_mode_w: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// Read and decode `<ambient_map_name>_dif.dds` and `_spc.dds`, falling back to
/// [`FALLBACK_AMBIENT_MAP`] when the map's own pair is missing or unreadable.
pub fn load_env_cubemaps(vfs: &Vfs, cfg: &SkyIblConfig) -> Option<(DdsCubemap, DdsCubemap)> {
    let load = |dif: &str, spc: &str| -> Option<(DdsCubemap, DdsCubemap)> {
        let d = DdsCubemap::parse(&vfs.read(dif).ok()?).ok()?;
        let s = DdsCubemap::parse(&vfs.read(spc).ok()?).ok()?;
        Some((d, s))
    };
    load(&cfg.dif_path(), &cfg.spc_path()).or_else(|| {
        let fb = SkyIblConfig {
            ambient_map_name: FALLBACK_AMBIENT_MAP.into(),
            ..cfg.clone()
        };
        load(&fb.dif_path(), &fb.spc_path())
    })
}

/// One decoded sky-dome submesh, already scaled to [`SKY_DOME_RADIUS_M`].
pub struct SkyDomePart {
    pub mesh: Mesh,
    /// RGBA8 sRGB texture, `(width, height, pixels)`.
    pub texture: Option<(u32, u32, Vec<u8>)>,
    /// VFS path the texture came from.
    #[allow(dead_code)]
    pub texture_path: Option<String>,
}

/// Candidate `.rgt` paths for a sky material texture reference.
fn sky_texture_candidates(sky: &str, tex_ref: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(r) = tex_ref {
        let norm = r.trim().replace('\\', "/").to_ascii_lowercase();
        let norm = norm.trim_start_matches("data/").trim_end_matches(".rgt").to_string();
        if !norm.is_empty() {
            out.push(format!("data/{norm}.rgt"));
            if !norm.ends_with("_dif") {
                out.push(format!("data/{norm}_dif.rgt"));
            }
        }
    }
    for suffix in ["", "_dif", "_side_00_dif", "_top_00_dif"] {
        out.push(format!("{SKY_DIR}/{sky}/{sky}{suffix}.rgt"));
    }
    out
}

/// Load the sky dome `.rgm` named by `cfg` and its textures. Empty when the map names no
/// sky or the model is missing (custom maps): the clear colour then shows, as before.
pub fn load_sky_dome_parts(vfs: &Vfs, cfg: &SkyIblConfig) -> Vec<SkyDomePart> {
    let Some(path) = cfg.sky_rgm_path() else {
        return Vec::new();
    };
    let Ok(bytes) = vfs.read(&path) else {
        return Vec::new();
    };
    let Ok(model) = poz2_art::RgmModel::parse(&bytes) else {
        return Vec::new();
    };
    let extent = model
        .submeshes
        .iter()
        .flat_map(|s| s.positions.iter())
        .map(|p| p[0].abs().max(p[2].abs()))
        .fold(0.0f32, f32::max);
    if extent < 1.0 {
        return Vec::new();
    }
    let scale = SKY_DOME_RADIUS_M / extent;
    let mut parts = Vec::new();
    for sub in &model.submeshes {
        if sub.positions.len() < 3 || sub.indices.len() < 3 {
            continue;
        }
        let positions: Vec<[f32; 3]> = sub
            .positions
            .iter()
            .map(|p| [p[0] * scale, p[1] * scale, p[2] * scale])
            .collect();
        let normals: Vec<[f32; 3]> = if sub.normals.len() == positions.len() {
            sub.normals.clone()
        } else {
            vec![[0.0, 1.0, 0.0]; positions.len()]
        };
        let uvs: Vec<[f32; 2]> = if sub.uvs.len() == positions.len() {
            sub.uvs.clone()
        } else {
            vec![[0.0, 0.0]; positions.len()]
        };
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_indices(Indices::U32(sub.indices.clone()));
        let material = model
            .materials
            .get(&sub.material_name.to_ascii_lowercase())
            .and_then(|m| m.diffuse_tex.as_deref());
        let mut texture = None;
        let mut texture_path = None;
        for cand in sky_texture_candidates(&cfg.sky_mesh_name, material) {
            let Ok(raw) = vfs.read(&cand) else {
                continue;
            };
            let Ok(rgt) = poz2_art::RgtTexture::parse(&raw) else {
                continue;
            };
            if rgt.width == 0 || rgt.height == 0 {
                continue;
            }
            texture = Some((rgt.width, rgt.height, rgt.decode_rgba8()));
            texture_path = Some(cand);
            break;
        }
        parts.push(SkyDomePart {
            mesh,
            texture,
            texture_path,
        });
    }
    parts
}

fn sky_texture_image(width: u32, height: u32, rgba: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.label = Some("sky");
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        // The dome wraps around in U; V runs horizon to zenith.
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}

/// Mid grey, the level the contrast slider turns the picture round.
const GRADE_PIVOT: f32 = 0.18;

/// `grade` as the player's brightness, contrast and saturation sliders make it. At 100% each
/// it is the map's own grade, bit for bit.
pub fn player_graded(mut grade: ColorGrading, options: &GameOptions) -> ColorGrading {
    let GameOptions { brightness_gamma: bright, color_contrast: contrast, color_saturation, .. } = *options;
    // Gamma opens the shades; the exposure with it keeps highlights from falling behind.
    grade.global.exposure += bright.log2();
    grade.global.post_saturation *= color_saturation;
    for section in [&mut grade.shadows, &mut grade.midtones, &mut grade.highlights] {
        section.gamma *= bright;
        section.contrast *= contrast;
        // Bevy turns contrast round 0.5 of linear light, far above mid grey: more of it would
        // sink every shade to black. The lift moves that point to mid grey.
        section.lift += (0.5 - GRADE_PIVOT) * (contrast - 1.0) * section.gain;
    }
    grade
}

/// The grade the battlefield's camera wears: the map's own under the player's sliders.
pub(crate) fn battlefield_grade(
    sky: &MapSkyIbl,
    atmosphere: Option<&MapAtmosphere>,
    options: Option<&GameOptions>,
) -> ColorGrading {
    let grade = sky.0.with_snow_of(atmosphere).color_grading();
    options.map_or(grade.clone(), |options| player_graded(grade, options))
}

/// Rebuild the grade of the battlefield's camera when the player moves a picture slider.
/// [`apply_sky_ibl`] grades a new map or a new camera itself.
fn follow_picture_sliders(
    options: Option<Res<GameOptions>>,
    cfg: Res<MapSkyIbl>,
    atmo: Option<Res<MapAtmosphere>>,
    mut cameras: Query<&mut ColorGrading, (With<RtsCamera>, With<Camera3d>)>,
    mut shown: Local<Option<[f32; 3]>>,
) {
    let Some(options) = options else { return };
    let want = [options.brightness_gamma, options.color_contrast, options.color_saturation];
    if *shown == Some(want) {
        return;
    }
    // The first look only notes them: the camera was graded with them already.
    if shown.replace(want).is_none() {
        return;
    }
    let grade = battlefield_grade(&cfg, atmo.as_deref(), Some(&options));
    for mut camera in &mut cameras {
        *camera = grade.clone();
    }
}

/// Rebuild the sky dome, cubemap ambient, soldier fill light and post-processing whenever
/// [`MapSkyIbl`] changes (first frame and every map reload).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn apply_sky_ibl(
    mut commands: Commands,
    cfg: Res<MapSkyIbl>,
    (atmo, options): (Option<Res<MapAtmosphere>>, Option<Res<GameOptions>>),
    vfs: Option<Res<VfsResource>>,
    mut state: ResMut<SkyIblState>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    cameras: Query<Entity, (With<RtsCamera>, With<Camera3d>)>,
    domes: Query<Entity, With<SkyDome>>,
    fills: Query<Entity, With<SoldierFillLight>>,
    mut applied_to_camera: Local<bool>,
) {
    let has_camera = !cameras.is_empty();
    if !cfg.is_changed() && (*applied_to_camera || !has_camera) {
        return;
    }
    *applied_to_camera = has_camera;
    let cfg = &cfg.0;
    let cfg = cfg.with_snow_of(atmo.as_deref());

    for e in &domes {
        commands.entity(e).despawn();
    }
    for e in &fills {
        commands.entity(e).despawn();
    }

    let (fill, fill_tf) = cfg.soldier_fill_light();
    commands.spawn((fill, fill_tf, SoldierFillLight));

    let env = vfs.as_ref().and_then(|v| load_env_cubemaps(&v.vfs, &cfg));
    let env_handles = env.map(|(dif, spc)| (images.add(cubemap_image(&dif)), images.add(cubemap_image(&spc))));
    *state = SkyIblState {
        ibl_active: env_handles.is_some(),
        flat_ambient: cfg.flat_ambient_with_ibl(),
    };

    if let Some(vfs) = vfs.as_ref() {
        for part in load_sky_dome_parts(&vfs.vfs, &cfg) {
            let texture = part
                .texture
                .map(|(w, h, rgba)| images.add(sky_texture_image(w, h, rgba)));
            let material = materials.add(StandardMaterial {
                base_color: if texture.is_some() {
                    cfg.sky_dome_tint()
                } else {
                    Color::srgb(0.58, 0.62, 0.67)
                },
                base_color_texture: texture,
                unlit: true,
                cull_mode: None,
                double_sided: true,
                fog_enabled: false,
                ..default()
            });
            commands.spawn((
                Mesh3d(meshes.add(part.mesh)),
                MeshMaterial3d(material),
                Transform::from_rotation(cfg.sky_rotation()),
                NotShadowCaster,
                NotShadowReceiver,
                SkyDome,
            ));
        }
    }

    for cam in &cameras {
        let mut ec = commands.entity(cam);
        ec.insert(Hdr);
        match env_handles.as_ref() {
            Some((dif, spc)) => {
                ec.insert(EnvironmentMapLight {
                    diffuse_map: dif.clone(),
                    specular_map: spc.clone(),
                    intensity: cfg.ibl_intensity(),
                    rotation: cfg.ambient_rotation(),
                    ..default()
                });
            }
            None => {
                ec.remove::<EnvironmentMapLight>();
            }
        }
        let grade = cfg.color_grading();
        ec.insert((options.as_ref().map_or(grade.clone(), |o| player_graded(grade, o)), TONE_CURVE));
        match cfg.bloom() {
            Some(bloom) => {
                ec.insert(bloom);
            }
            None => {
                ec.remove::<Bloom>();
            }
        }
    }
}

/// Mirror the map's weather hints into [`MapWeather`] whenever [`MapSkyIbl`] changes.
pub fn sync_map_weather(cfg: Res<MapSkyIbl>, mut weather: ResMut<MapWeather>) {
    if cfg.is_changed() && weather.0 != cfg.0.weather {
        weather.0 = cfg.0.weather.clone();
    }
}

/// Keep the shadowing sun's bias calibrated to its elevation ([`sun_shadow_bias`]).
/// Runs after `apply_map_atmosphere` moves the sun; the soldier fill casts no shadow.
#[allow(clippy::type_complexity)]
pub fn calibrate_sun_shadows(
    mut suns: Query<(&mut DirectionalLight, &Transform), (Changed<Transform>, Without<SoldierFillLight>)>,
) {
    for (mut light, tf) in &mut suns {
        if !light.shadow_maps_enabled {
            continue;
        }
        // The light shines along its forward axis; the sun sits the other way.
        let to_sun = -tf.forward().as_vec3();
        let elevation = to_sun.y.clamp(-1.0, 1.0).asin().to_degrees();
        let (depth, normal) = sun_shadow_bias(elevation);
        if (light.shadow_depth_bias - depth).abs() > 1e-5 || (light.shadow_normal_bias - normal).abs() > 1e-4 {
            light.shadow_depth_bias = depth;
            light.shadow_normal_bias = normal;
        }
    }
}

/// Keep the flat ambient at its low floor while the cubemaps light the scene.
/// `apply_map_atmosphere` resets it to the full flat value on every atmosphere change.
pub fn hold_flat_ambient_floor(state: Res<SkyIblState>, mut ambient: ResMut<GlobalAmbientLight>) {
    if !state.ibl_active {
        return;
    }
    if (ambient.brightness - state.flat_ambient).abs() > 1.0e-3 {
        ambient.brightness = state.flat_ambient;
    }
}

/// Keep the sky dome centred on the camera so its horizon never comes closer.
pub fn follow_camera_sky_dome(
    cameras: Query<&GlobalTransform, (With<RtsCamera>, With<Camera3d>)>,
    mut domes: Query<&mut Transform, With<SkyDome>>,
) {
    let Some(cam) = cameras.iter().next() else {
        return;
    };
    let p = cam.translation();
    for mut tf in &mut domes {
        let want = Vec3::new(p.x, 0.0, p.z);
        if tf.translation.distance_squared(want) > 1.0e-4 {
            tf.translation = want;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live_vfs() -> Option<Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        Vfs::mount(&dir, "english").ok()
    }

    #[test]
    fn env_cubemaps_upload_as_filterable_six_layer_cubes() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for name in ["spring_morning_clear", "winter_evening_frozen"] {
            let cfg = SkyIblConfig {
                ambient_map_name: name.into(),
                ..SkyIblConfig::langres_default()
            };
            assert_eq!(
                cfg.dif_path(),
                format!("data/art/scenarios/textures/environmentmaps/{name}_dif.dds")
            );
            let (dif, spc) = load_env_cubemaps(&vfs, &cfg).expect(name);
            for (cube, mips) in [(&dif, 1u32), (&spc, 8)] {
                let img = cubemap_image(cube);
                let d = &img.texture_descriptor;
                assert_eq!(d.size.width, 128);
                assert_eq!(d.size.height, 128);
                assert_eq!(d.size.depth_or_array_layers, 6, "{name}: six faces");
                assert_eq!(d.mip_level_count, mips, "{name} mips");
                assert_eq!(d.format, TextureFormat::Rgba16Float);
                assert_eq!(
                    img.texture_view_descriptor.as_ref().and_then(|v| v.dimension),
                    Some(TextureViewDimension::Cube)
                );
                // Layer-major face data with every mip: 8 bytes per texel.
                let texels: usize = (0..mips).map(|m| ((128usize >> m).max(1)).pow(2)).sum();
                assert_eq!(crate::engine_helpers::pixels(&img).len(), texels * 6 * 8, "{name} payload");
                assert!(crate::engine_helpers::pixels(&img).iter().any(|&b| b != 0), "{name}: non-zero radiance");
            }
        }
    }

    #[test]
    fn retail_sky_domes_load_for_langres_and_langres_winter() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for (sky, tex) in [
            (
                "clear_sunset_02",
                "data/art/environment/skies/clear_sunset_02/clear_sunset_02.rgt",
            ),
            (
                "m01_stalingard_rail_station",
                "data/art/environment/skies/m01_stalingard_rail_station/m01_stalingard_rail_station_dif.rgt",
            ),
            (
                "cold_clear_day_00",
                "data/art/environment/skies/cold_clear_day_00/cold_clear_day_side_00_dif.rgt",
            ),
        ] {
            let cfg = SkyIblConfig {
                sky_mesh_name: sky.into(),
                ..SkyIblConfig::langres_default()
            };
            let parts = load_sky_dome_parts(&vfs, &cfg);
            assert!(!parts.is_empty(), "{sky}: dome mesh");
            assert!(
                parts.iter().any(|p| p.texture_path.as_deref() == Some(tex)),
                "{sky}: texture {tex}, got {:?}",
                parts.iter().map(|p| p.texture_path.clone()).collect::<Vec<_>>()
            );
            for p in &parts {
                let (w, h, rgba) = p.texture.as_ref().expect("dome texture");
                assert_eq!(rgba.len(), (*w * *h * 4) as usize);
                let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) =
                    p.mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                else {
                    panic!("{sky}: positions");
                };
                let r = pos.iter().map(|q| q[0].abs().max(q[2].abs())).fold(0.0f32, f32::max);
                assert!(r <= SKY_DOME_RADIUS_M + 0.5, "{sky}: radius {r}");
                assert!(pos.iter().any(|q| q[1] > 50.0), "{sky}: dome rises overhead");
            }
        }
        // A custom map's unknown sky falls back to nothing (the clear colour shows).
        let none = SkyIblConfig {
            sky_mesh_name: "no_such_sky".into(),
            ..SkyIblConfig::langres_default()
        };
        assert!(load_sky_dome_parts(&vfs, &none).is_empty());
    }

    /// v0.94 (bleached maps), measured in a drawn picture: under the new curve a mid grey is
    /// as bright as it was, everything darker is deeper without closing up, and sunlit snow
    /// stays short of white. v0.98: under a covered sky, with little sun to read by, the grade
    /// opens the shade: mid tones come out a little brighter and the darks nearly where they were.
    #[test]
    fn the_tone_curve_deepens_the_shade_and_holds_the_mid_tones_and_the_snow() {
        // Nearly black, a shaded hull, shaded earth, shaded grass, mid grey, sunlit snow.
        const LEVELS: [f32; 8] = [0.01, 0.02, 0.05, 0.1, 0.18, 0.7, 0.85, 1.0];
        let Some(mut stage) = crate::test_pictures::Stage::new(256, 32, |_| {}) else {
            return;
        };
        for (i, l) in LEVELS.into_iter().enumerate() {
            let world = stage.app.world_mut();
            let card = world.resource_mut::<Assets<Mesh>>().add(Rectangle::new(1.0, 1.0));
            let grey = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: LinearRgba::rgb(l, l, l).into(),
                unlit: true,
                ..default()
            });
            world.spawn((Mesh3d(card), MeshMaterial3d(grey), Transform::from_xyz(i as f32 - 3.5, 0.0, 0.0)));
        }
        let camera = stage.look(Transform::from_xyz(0.0, 0.0, 5.0), 8.0, 1.0);
        // As the battlefield's camera: without HDR Bevy leaves the sections of the grade out.
        stage.app.world_mut().entity_mut(camera).insert(Hdr);
        let mut drawn = |curve: Tonemapping, grade: ColorGrading| {
            stage.app.world_mut().entity_mut(camera).insert((curve, grade));
            let picture = stage.shoot();
            [0, 1, 2, 3, 4, 5, 6, 7].map(|i| picture.at(i * 32 + 16, 16)[1])
        };
        let summer = SkyIblConfig::langres_default();
        let winter = SkyIblConfig { snow_depth: 0.4, ..summer.clone() };
        // The grade of v0.93, as it was.
        let section = |lift, contrast, gain, saturation| ColorGradingSection { lift, contrast, gain, saturation, ..default() };
        let before = ColorGrading {
            global: ColorGradingGlobal {
                exposure: summer.wartime_exposure_ev(),
                temperature: -0.006,
                post_saturation: 0.92,
                ..default()
            },
            shadows: section(0.004, 1.0, 1.0, 0.80),
            midtones: section(0.0, 1.06, 1.0, 0.94),
            highlights: section(0.0, 1.0, 0.96, 0.90),
        };
        let old = drawn(Tonemapping::TonyMcMapface, before);
        // How much brighter a mid grey may be, and by how much the darks have to be deeper.
        for (name, map, brighter, deeper) in [("summer", &summer, 8, 5), ("winter", &winter, 18, 2)] {
            let new = drawn(TONE_CURVE, map.color_grading());
            eprintln!("{name}: {old:?} -> {new:?}");
            assert!((new[4] - old[4]).abs() <= brighter, "{name}: mid grey {} -> {}", old[4], new[4]);
            for i in 0..3 {
                assert!(new[i] < old[i] - deeper, "{name}: level {i} {} -> {}", old[i], new[i]);
            }
            assert!(new[1] >= 12 && new[2] - new[1] >= 12, "{name}: the darks stay apart: {new:?}");
            assert!((185..=235).contains(&new[5]), "{name}: snow {}", new[5]);
            assert!(new[6] - new[5] >= 5 && new[7] - new[6] >= 3 && new[7] < 245, "{name}: snow keeps its shape: {new:?}");
        }
    }

    #[test]
    fn langres_maps_name_their_retail_sky_and_ambient() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for (map_path, sky, ambient) in [
            ("langres.sgb", "clear_sunset_02", "spring_morning_clear"),
            (
                "2-4_langres_winter.sgb",
                "m01_stalingard_rail_station",
                "winter_evening_frozen",
            ),
        ] {
            let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, &format!("/{map_path}"))
                .unwrap_or_else(|e| panic!("{map_path}: {e}"));
            let cfg = SkyIblConfig::for_map(&map);
            assert_eq!(cfg.sky_mesh_name, sky, "{map_path}");
            assert_eq!(cfg.ambient_map_name, ambient, "{map_path}");
            assert!(load_env_cubemaps(&vfs, &cfg).is_some(), "{map_path}: env maps");
            assert!(!load_sky_dome_parts(&vfs, &cfg).is_empty(), "{map_path}: sky dome");
            let ratio = cfg.soldier_fill_ratio();
            assert!((SOLDIER_FILL_MIN..=SOLDIER_FILL_MAX).contains(&ratio), "{map_path}: {ratio}");
        }
    }

    #[test]
    fn soldier_fill_and_post_stay_in_their_calibrated_ranges() {
        let l = SkyIblConfig::langres_default();
        let (fill, tf) = l.soldier_fill_light();
        assert!(!fill.shadow_maps_enabled, "fill never casts shadows");
        let sun = RETAIL_SUN_LUX_PER_INTENSITY * l.sun_diffuse_intensity;
        let share = fill.illuminance / sun;
        assert!((0.13..=0.21).contains(&share), "fill share {share}");
        // The light shines from its retail orbit toward the map centre.
        let toward = retail_sun_direction(230.0, 32.0);
        assert!(tf.forward().dot(-toward) > 0.99);
        assert_eq!(l.post_saturation(), 1.0);
        let gray = SkyIblConfig { desaturation: 0.9, ..l.clone() };
        assert_eq!(gray.post_saturation(), 0.5);
        let vivid = SkyIblConfig { desaturation: -0.5, ..l.clone() };
        assert_eq!(vivid.post_saturation(), 1.15);
        // Bloom: subtle, additive, off when the map turns the bright pass off, and gentler
        // and higher on snow.
        let summer = l.bloom().expect("langres bloom");
        assert!(summer.intensity <= 0.08);
        assert!(summer.prefilter.threshold >= 1.2);
        let snow = SkyIblConfig { snow_depth: 0.4, ..l.clone() }.bloom().unwrap();
        assert!(snow.intensity < summer.intensity);
        assert!(snow.prefilter.threshold > summer.prefilter.threshold);
        assert!(SkyIblConfig { bp_threshold: 0.0, ..l.clone() }.bloom().is_none());
        // IBL carries most of the ambient; the flat floor stays well under the old value.
        assert!(l.flat_ambient_with_ibl() < RETAIL_AMBIENT_PER_SCALE * l.ambient_scale * 0.5);
        assert!(l.ibl_intensity() > 0.0);
    }

    /// M30: City 17 Spring (`ambient_scale` 0.52) and Minsk Pocket (0.48) no longer crush
    /// shaded walls to black, while Langres and the bright snow maps keep their exposure.
    #[test]
    fn low_ambient_maps_get_a_floor_and_bright_maps_stay_untouched() {
        let langres = SkyIblConfig::langres_default();
        let city17 = SkyIblConfig { ambient_scale: 0.52, ..langres.clone() };
        let minsk = SkyIblConfig { ambient_scale: 0.48, ..langres.clone() };
        for dark in [&city17, &minsk] {
            // The image-based light never falls under the floor's level...
            assert!(
                (dark.ibl_intensity() - RETAIL_IBL_PER_SCALE * IBL_AMBIENT_SCALE_FLOOR).abs() < 1e-3,
                "{}",
                dark.ibl_intensity()
            );
            assert!(dark.ibl_intensity() > RETAIL_IBL_PER_SCALE * dark.ambient_scale * 1.25);
            // ...the flat sky bounce gets its lift on top...
            let plain = RETAIL_AMBIENT_PER_SCALE * IBL_AMBIENT_SCALE_FLOOR * FLAT_AMBIENT_SHARE_WITH_IBL;
            assert!(dark.flat_ambient_with_ibl() > plain * 1.15, "{}", dark.flat_ambient_with_ibl());
            // ...and the soldier fill a stronger minimum, still a soft fill.
            let weak = SkyIblConfig {
                soldier_light: SoldierLight { intensity: 0.5, ..dark.soldier_light },
                ..dark.clone()
            };
            let r = weak.soldier_fill_ratio();
            assert!((0.16..=SOLDIER_FILL_MAX).contains(&r), "{r}");
            // The total shade light (IBL + flat) on the dark map is about half of Langres',
            // where retail's own numbers make it a third.
            let shade = |c: &SkyIblConfig| c.ibl_intensity() + c.flat_ambient_with_ibl();
            assert!(shade(dark) > 0.45 * shade(&langres), "{} vs {}", shade(dark), shade(&langres));
        }
        // Langres and every map at or above the floor pass through bit for bit.
        for scale in [0.8f32, 1.0, 1.45, 2.2] {
            let c = SkyIblConfig { ambient_scale: scale, ..langres.clone() };
            assert_eq!(c.low_ambient_lift(), 0.0, "{scale}");
            assert!((c.ibl_intensity() - RETAIL_IBL_PER_SCALE * scale).abs() < 1e-4);
            assert!(
                (c.flat_ambient_with_ibl()
                    - RETAIL_AMBIENT_PER_SCALE * scale * FLAT_AMBIENT_SHARE_WITH_IBL)
                    .abs()
                    < 1e-4
            );
            assert_eq!(c.soldier_fill_min(), SOLDIER_FILL_MIN);
        }
        // The floor only ever raises light: never dims a bright map.
        let mut last = 0.0;
        for k in 0..=40 {
            let c = SkyIblConfig { ambient_scale: 0.3 + k as f32 * 0.06, ..langres.clone() };
            assert!(c.ibl_intensity() >= RETAIL_IBL_PER_SCALE * c.ambient_scale - 1e-4);
            assert!(c.ibl_intensity() + 1e-4 >= last, "monotonic at {}", c.ambient_scale);
            last = c.ibl_intensity();
        }
    }

    /// The bright snow maps keep their retail exposure under the low-ambient floor.
    #[test]
    fn snow_maps_keep_their_retail_ambient() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for map_path in ["2-4_langres_winter.sgb", "8p_nordwind.sgb"] {
            let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, &format!("/{map_path}"))
                .unwrap_or_else(|e| panic!("{map_path}: {e}"));
            let cfg = SkyIblConfig::for_map(&map);
            eprintln!("{map_path}: ambient_scale {}", cfg.ambient_scale);
            assert!(cfg.snow_depth > 0.0, "{map_path}");
            // Langres Winter 1.31 and Nordwind 1.39: well above the floor, so their
            // exposure is exactly retail's, with no low-ambient lift.
            assert!(cfg.ambient_scale > LOW_AMBIENT_SCALE, "{map_path}");
            assert_eq!(cfg.low_ambient_lift(), 0.0, "{map_path}");
            assert!((cfg.ibl_intensity() - RETAIL_IBL_PER_SCALE * cfg.ambient_scale).abs() < 1e-3);
            assert!(
                (cfg.flat_ambient_with_ibl()
                    - RETAIL_AMBIENT_PER_SCALE * cfg.ambient_scale * FLAT_AMBIENT_SHARE_WITH_IBL)
                    .abs()
                    < 1e-3
            );
        }
    }

    // ---------------------------------------------------------------------------
    // Milestone 43: weather hints, shadow bias and grading calibration.
    // ---------------------------------------------------------------------------

    fn atmo_with(f: impl FnOnce(&mut poz2_map::Atmosphere)) -> poz2_map::Atmosphere {
        let mut a = poz2_map::Atmosphere {
            sky_mesh_name: "clear_sunset_02".into(),
            ambient_map_name: "spring_morning_clear".into(),
            ambient_scale: 1.45,
            sun_diffuse_intensity: 1.8,
            wind_direction: 90.0,
            wind_strength: 2.0,
            ..Default::default()
        };
        f(&mut a);
        a
    }

    #[test]
    fn weather_hints_follow_the_retail_precipitation_block() {
        // Langres: no particles -> clear, nothing drifts.
        let clear = WeatherHints::from_atmosphere(&atmo_with(|_| {}), "");
        assert_eq!(clear.kind, WeatherKind::Clear);
        assert_eq!(clear.intensity, 0.0);
        assert!(!clear.is_active());
        // Langres Winter: 15 snow particles on snow_01 -> steady snowfall.
        let snow = WeatherHints::from_atmosphere(
            &atmo_with(|a| {
                a.rain_particle_density = 15.0;
                a.rain_particle_speed = 1.0;
                a.rain_particle_texture_name = "data:art\\scenarios\\Textures\\Rain\\snow_01.rgt".into();
                a.snow_depth = 0.4;
            }),
            "",
        );
        assert_eq!(snow.kind, WeatherKind::Snowfall);
        assert!((0.5..0.7).contains(&snow.intensity), "{}", snow.intensity);
        assert_eq!(snow.particle_texture, "art/scenarios/textures/rain/snow_01");
        assert!((0.8..=2.0).contains(&snow.fall_speed_mps));
        assert!(snow.ground_snow > 0.0 && snow.is_active());
        // Wind along the retail bearing (90 deg: engine +x, as the smoke drift).
        assert!(snow.wind.x > 0.5 && snow.wind.z.abs() < 1e-4 && snow.wind.y == 0.0, "{:?}", snow.wind);
        // Caen: a rain texture -> light rain, falling fast; "very light" textures thin it.
        let rain = WeatherHints::from_atmosphere(
            &atmo_with(|a| {
                a.rain_particle_density = 4.0;
                a.rain_particle_speed = 30.0;
                a.rain_particle_texture_name = "data:art\\scenarios\\Textures\\Rain\\rain_noisy_med_00.rgt".into();
            }),
            "",
        );
        assert_eq!(rain.kind, WeatherKind::LightRain);
        assert!(rain.fall_speed_mps >= 5.0 && rain.fall_speed_mps <= 9.0);
        let drizzle = WeatherHints::from_atmosphere(
            &atmo_with(|a| {
                a.rain_particle_density = 4.0;
                a.rain_particle_speed = 30.0;
                a.rain_particle_texture_name = "rain_noisy_very_light_00".into();
            }),
            "",
        );
        assert!((drizzle.intensity - rain.intensity * 0.5).abs() < 1e-5);
        // Heidelberg: particles with no texture but a fast fall -> rain, not snow.
        let unnamed = WeatherHints::from_atmosphere(
            &atmo_with(|a| {
                a.rain_particle_density = 15.0;
                a.rain_particle_speed = 7.0;
            }),
            "",
        );
        assert_eq!(unnamed.kind, WeatherKind::LightRain);
        // City 17 Spring: no particles under a scorched-earth sky -> drifting ash.
        let ash = WeatherHints::from_atmosphere(
            &atmo_with(|a| a.sky_mesh_name = "art\\environment\\skies\\m02_scorched_earth\\m02_scorched_earth.rgm".into()),
            "",
        );
        assert_eq!(ash.kind, WeatherKind::AshDrift);
        assert_eq!(ash.intensity, ASH_DRIFT_INTENSITY);
        assert!(ash.particle_texture.is_empty());
        // A snow-covered map with no particles stays clear (Nordwind): retail shows none.
        let nordwind = WeatherHints::from_atmosphere(&atmo_with(|a| a.snow_depth = 0.34), "8p_stalingrad");
        assert_eq!(nordwind.kind, WeatherKind::Clear);
        assert_eq!(nordwind.ground_snow, 0.34);
        // Garbage in, finite out.
        let nan = WeatherHints::from_atmosphere(
            &atmo_with(|a| {
                a.rain_particle_density = f32::NAN;
                a.wind_direction = f32::INFINITY;
                a.wind_strength = f32::NAN;
            }),
            "",
        );
        assert_eq!(nan.kind, WeatherKind::Clear);
        assert!(nan.wind.is_finite() && nan.intensity.is_finite());
        // The sky config carries the hints.
        let cfg = SkyIblConfig::from_map_atmosphere(&atmo_with(|a| {
            a.rain_particle_density = 15.0;
            a.rain_particle_texture_name = "snow_01".into();
        }));
        assert_eq!(cfg.weather_hints().kind, WeatherKind::Snowfall);
        assert_eq!(SkyIblConfig::langres_default().weather, WeatherHints::default());
    }

    #[test]
    fn retail_maps_get_their_own_weather() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for (query, want) in [
            ("(2-4)_langres/langres.sgb", WeatherKind::Clear),
            ("2-4_langres_winter.sgb", WeatherKind::Snowfall),
            ("2p_bocage/bocage.sgb", WeatherKind::LightRain),
            ("2p_caen/2p_caen.sgb", WeatherKind::LightRain),
            ("8p_nordwind.sgb", WeatherKind::Clear),
            ("2p_minsk_pocket_frontline.sgb", WeatherKind::Clear),
            ("8p_coh2_city_17_spring_frontline.sgb", WeatherKind::AshDrift),
            ("8p_coh2_city_17_winter_battlefield.sgb", WeatherKind::Snowfall),
        ] {
            let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, query).unwrap_or_else(|e| panic!("{query}: {e}"));
            let hints = WeatherHints::for_map(&map);
            assert_eq!(hints.kind, want, "{query}: {hints:?}");
            assert_eq!(SkyIblConfig::for_map(&map).weather, hints, "{query}");
            assert!(hints.wind.is_finite() && hints.wind.length() <= 5.0, "{query}");
            assert!((0.0..=1.0).contains(&hints.intensity), "{query}");
            if want != WeatherKind::Clear {
                assert!(hints.is_active() && hints.fall_speed_mps > 0.0, "{query}");
            }
        }
    }

    #[test]
    fn sun_shadow_bias_tightens_under_a_high_sun_and_grows_under_a_low_one() {
        let (d_hi, n_hi) = sun_shadow_bias(90.0);
        let (d_lo, n_lo) = sun_shadow_bias(1.0);
        assert!((d_hi - SUN_SHADOW_DEPTH_BIAS_HIGH).abs() < 1e-6 && (n_hi - SUN_SHADOW_NORMAL_BIAS_HIGH).abs() < 1e-6);
        assert!(d_lo > d_hi && n_lo > n_hi);
        assert!(d_lo <= SUN_SHADOW_DEPTH_BIAS_LOW && n_lo <= SUN_SHADOW_NORMAL_BIAS_LOW);
        let mut last = (0.0, 0.0);
        for e in (1..=90).rev() {
            let b = sun_shadow_bias(e as f32);
            assert!(b.0 >= last.0 - 1e-6 && b.1 >= last.1 - 1e-6, "monotonic at {e}");
            last = b;
        }
        // Langres' 32 deg sun: tighter contact shadows than Bevy's stock normal bias,
        // more depth bias than stock against acne on the rolling fields.
        let (d32, n32) = sun_shadow_bias(32.0);
        assert!(n32 < DirectionalLight::DEFAULT_SHADOW_NORMAL_BIAS, "{n32}");
        assert!(d32 > DirectionalLight::DEFAULT_SHADOW_DEPTH_BIAS, "{d32}");
        // Bad input falls back to the retail default elevation.
        assert_eq!(sun_shadow_bias(f32::NAN), sun_shadow_bias(32.0));
    }

    #[test]
    fn calibrate_sun_shadows_sets_the_shadowing_sun_and_skips_the_fill() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let dir = crate::retail_sun_direction(340.0, 32.0);
        let sun = world
            .spawn((
                DirectionalLight { shadow_maps_enabled: true, ..default() },
                Transform::from_translation(dir * 280.0).looking_at(Vec3::ZERO, Vec3::Y),
            ))
            .id();
        let fill = world
            .spawn((
                DirectionalLight { shadow_maps_enabled: true, ..default() },
                Transform::from_translation(dir * 280.0).looking_at(Vec3::ZERO, Vec3::Y),
                SoldierFillLight,
            ))
            .id();
        world.run_system_once(calibrate_sun_shadows).expect("system runs");
        let want = sun_shadow_bias(32.0);
        let l = world.get::<DirectionalLight>(sun).unwrap();
        assert!((l.shadow_depth_bias - want.0).abs() < 1e-4, "{}", l.shadow_depth_bias);
        assert!((l.shadow_normal_bias - want.1).abs() < 1e-3, "{}", l.shadow_normal_bias);
        let f = world.get::<DirectionalLight>(fill).unwrap();
        assert_eq!(f.shadow_normal_bias, DirectionalLight::DEFAULT_SHADOW_NORMAL_BIAS);

        // The weather resource follows the sky config.
        world.insert_resource(MapSkyIbl(SkyIblConfig {
            weather: WeatherHints { kind: WeatherKind::Snowfall, intensity: 0.6, ..default() },
            ..SkyIblConfig::langres_default()
        }));
        world.init_resource::<MapWeather>();
        world.run_system_once(sync_map_weather).expect("system runs");
        assert_eq!(world.resource::<MapWeather>().0.kind, WeatherKind::Snowfall);
    }

    /// Temperate (Langres), deep winter (Langres Winter, Nordwind) and dark urban
    /// (City 17 Spring, Minsk Pocket) all keep a natural sun-to-shade contrast, finite
    /// lighting and a gentle grade.
    #[test]
    fn lighting_stays_balanced_across_temperate_winter_and_urban_maps() {
        let langres = SkyIblConfig::langres_default();
        let winter = SkyIblConfig {
            ambient_scale: 1.31,
            sun_diffuse_intensity: 0.7,
            snow_depth: 0.4,
            bp_threshold: 5.0,
            ..langres.clone()
        };
        let nordwind = SkyIblConfig {
            ambient_scale: 1.39,
            sun_diffuse_intensity: 1.7,
            snow_depth: 0.34,
            ..langres.clone()
        };
        let city17 = SkyIblConfig {
            ambient_scale: 0.52,
            sun_diffuse_intensity: 2.2,
            bp_threshold: 0.0,
            ..langres.clone()
        };
        let minsk = SkyIblConfig {
            ambient_scale: 0.48,
            sun_diffuse_intensity: 2.0,
            bp_threshold: 0.0,
            ..langres.clone()
        };
        for (name, cfg, elevation) in [
            ("langres", &langres, 32.0),
            ("langres winter", &winter, 25.0),
            ("nordwind", &nordwind, 20.0),
            ("city 17", &city17, 40.0),
            ("minsk", &minsk, 35.0),
        ] {
            let ratio = cfg.sun_to_shade_ratio(elevation);
            assert!(ratio.is_finite() && (1.6..=8.0).contains(&ratio), "{name}: sun:shade {ratio}");
            assert!(cfg.ibl_intensity().is_finite() && cfg.ibl_intensity() > 0.0, "{name}");
            assert!(cfg.flat_ambient_with_ibl().is_finite(), "{name}");
            let g = cfg.color_grading();
            assert_eq!(g.global.post_saturation, cfg.wartime_post_saturation(), "{name}");
            // Shadows lifted a hair (never crushed), never washed out.
            assert!((0.0..=0.015).contains(&g.shadows.lift), "{name}: lift {}", g.shadows.lift);
            assert!((1.0..=1.08).contains(&g.midtones.contrast), "{name}");
            assert!((0.9..=1.0).contains(&g.highlights.gain), "{name}");
            for sec in [&g.shadows, &g.midtones, &g.highlights] {
                assert!(sec.saturation.is_finite() && sec.gamma.is_finite() && sec.gain.is_finite());
            }
        }
        // Snow maps hold their highlights back further; the dark urban maps lift shade more.
        assert!(winter.color_grading().highlights.gain < langres.color_grading().highlights.gain);
        assert!(city17.color_grading().shadows.lift > langres.color_grading().shadows.lift);
        // A higher sun only ever adds contrast.
        assert!(langres.sun_to_shade_ratio(60.0) > langres.sun_to_shade_ratio(20.0));
    }

    #[test]
    fn retail_yaws_turn_the_other_way_in_mirrored_engine_space() {
        let cfg = SkyIblConfig {
            ambient_rotation_radians: 0.5,
            sky_rotation_radians: 1.0,
            ..SkyIblConfig::langres_default()
        };
        let (axis, angle) = cfg.ambient_rotation().to_axis_angle();
        assert!((axis.y * angle + 0.5).abs() < 1e-4);
        let (axis, angle) = cfg.sky_rotation().to_axis_angle();
        assert!((axis.y * angle + 1.0).abs() < 1e-4);
    }


    // ----- Milestone 51b: wartime grade -------------------------------------------

    /// Bevy's sectional grade (`tonemapping.wesl` `sectional_color_grading`,
    /// including its shadow/highlight blend at the lower midtone edge) followed by the
    /// post saturation; white balance, the tone curve itself and the exposure that makes up
    /// for it are left out.
    fn grade_pixel(g: &ColorGrading, rgb: [f32; 3]) -> [f32; 3] {
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let level = (rgb[0] + rgb[1] + rgb[2]) / 3.0;
        let (lo, hi) = (g.global.midtones_range.start, g.global.midtones_range.end);
        let m = 0.1;
        let mut w = [0.0f32; 3];
        if level < lo - m {
            w[0] = 1.0;
        } else if level < lo + m {
            w[1] = (level - lo) * (0.5 / m) + 0.5;
            w[2] = 1.0 - w[1];
        } else if level < hi - m {
            w[1] = 1.0;
        } else if level < hi + m {
            w[2] = (level - hi) * (0.5 / m) + 0.5;
            w[1] = 1.0 - w[2];
        } else {
            w[2] = 1.0;
        }
        let secs = [&g.shadows, &g.midtones, &g.highlights];
        let mix = |f: fn(&ColorGradingSection) -> f32| (0..3).map(|i| w[i] * f(secs[i])).sum::<f32>();
        let (sat, con, gam, gain, lift) =
            (mix(|s| s.saturation), mix(|s| s.contrast), mix(|s| s.gamma), mix(|s| s.gain), mix(|s| s.lift));
        let l = luma(rgb);
        let ev = 2f32.powf(g.global.exposure - TONE_CURVE_EXPOSURE_EV);
        let c = rgb.map(|x| {
            let x = l + sat * (x - l);
            let x = 0.5 + (x - 0.5) * con;
            (x * gain + lift).max(0.0).powf(1.0 / gam) * ev
        });
        let l = luma(c);
        c.map(|x| (l + g.global.post_saturation * (x - l)).max(0.0))
    }

    fn chroma(c: [f32; 3]) -> f32 {
        let hi = c[0].max(c[1]).max(c[2]);
        let lo = c[0].min(c[1]).min(c[2]);
        (hi - lo) / hi.max(1e-4)
    }

    fn lum(c: [f32; 3]) -> f32 {
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    /// Langres, Minsk Pocket, City 17 (spring) and Nordwind as their retail blocks decode
    /// (audited 2026-12-09 from the live `.sgb` files).
    fn audited_maps() -> Vec<(&'static str, SkyIblConfig)> {
        let langres = SkyIblConfig::langres_default();
        vec![
            ("langres", langres.clone()),
            (
                "minsk",
                SkyIblConfig {
                    ambient_scale: 0.48,
                    sun_diffuse_intensity: 2.0,
                    sun_diffuse_rgb: [0xd6, 0xb4, 0x8d],
                    retail_exposure: 0.7098,
                    bp_threshold: 0.0,
                    ..langres.clone()
                },
            ),
            (
                "city 17",
                SkyIblConfig {
                    ambient_scale: 0.52,
                    sun_diffuse_intensity: 2.2,
                    sun_diffuse_rgb: [0xd6, 0xb4, 0x8d],
                    retail_exposure: 0.8941,
                    bp_threshold: 0.0,
                    weather: WeatherHints { kind: WeatherKind::AshDrift, intensity: ASH_DRIFT_INTENSITY, ..default() },
                    ..langres.clone()
                },
            ),
            (
                "nordwind",
                SkyIblConfig {
                    ambient_scale: 1.39,
                    sun_diffuse_intensity: 1.7,
                    sun_diffuse_rgb: [0x9a, 0x89, 0x65],
                    retail_exposure: 0.7725,
                    snow_depth: 0.34,
                    ..langres.clone()
                },
            ),
        ]
    }

    #[test]
    fn m51_wartime_grade_lands_in_the_muted_steel_grey_band() {
        for (name, cfg) in audited_maps() {
            let g = cfg.color_grading();
            // v0.98: the gamma mutes the colours, so the saturation only holds them where they
            // were (0.75-0.90 when it did the muting). What is seen is measured on grass below.
            let overall = g.global.post_saturation * g.midtones.saturation;
            assert!((0.95..=1.05).contains(&overall), "{name}: overall saturation {overall}");
            // Slightly darker, never crushed: -0.30..0 EV.
            let ev = g.global.exposure - TONE_CURVE_EXPOSURE_EV;
            assert!((GRADE_MIN_EXPOSURE_EV..=1e-6).contains(&ev), "{name}: ev {ev}");
            // Cool white balance, a hair (|x| <= 0.015 of CIE x).
            assert!((-0.015..0.0).contains(&g.global.temperature), "{name}");
            // One curve from black to the highlights, and those dusty.
            assert!(g.shadows == g.midtones && g.highlights.saturation < 1.0, "{name}");

            // A vivid sunlit pasture green comes out no more vivid, and never grey.
            let grass = [0.20, 0.42, 0.08];
            let out = grade_pixel(&g, grass);
            let r = chroma(out) / chroma(grass);
            assert!((0.70..=1.0).contains(&r), "{name}: grass chroma ratio {r}");
            // Shade turns slate grey (less colour) but is lifted, never crushed to black.
            let shade = [0.020, 0.026, 0.040];
            let out = grade_pixel(&g, shade);
            assert!(chroma(out) < chroma(shade), "{name}: shade keeps its colour");
            assert!(lum(out) >= lum(shade) * 0.85 && lum(out) > 0.02, "{name}: shade {out:?}");
            // Sunlit tones never clip or glow: no channel rises above the input's brightest.
            for hi in [[0.95, 0.88, 0.70], [0.85, 0.86, 0.90], [1.4, 1.3, 1.1]] {
                let out = grade_pixel(&g, hi);
                assert!(out.iter().all(|&c| c <= hi[0].max(hi[1]).max(hi[2]) * 1.001), "{name}: {hi:?} -> {out:?}");
            }
        }
        // Snow maps are colder than temperate ones; dark urban maps sootier but brighter
        // than their raw exposure share would make them.
        let maps = audited_maps();
        let get = |n: &str| maps.iter().find(|(m, _)| *m == n).unwrap().1.clone();
        assert!(get("nordwind").color_grading().global.temperature < get("langres").color_grading().global.temperature);
        assert!(get("city 17").wartime_post_saturation() < get("langres").wartime_post_saturation());
        assert!(get("minsk").color_grading().global.exposure > get("langres").color_grading().global.exposure);
        // The sky dome leans steel grey: darker and cooler, never black.
        let tint = SkyIblConfig::langres_default().sky_dome_tint().to_linear();
        assert!(tint.blue > tint.red && (0.8..1.0).contains(&tint.red) && tint.blue < 1.0);
    }

    /// v0.98: the shade is opened further where there is little sun, and in one curve: no step
    /// from black to the mid tones, where Bevy's own ranges drop the shadow section.
    #[test]
    fn a_covered_sky_opens_the_shade_in_one_curve() {
        let summer = SkyIblConfig::langres_default();
        let rain = WeatherHints { kind: WeatherKind::LightRain, ..WeatherHints::default() };
        assert_eq!(summer.overcast(), 0.0);
        for (what, covered) in [
            ("snow", SkyIblConfig { snow_depth: 0.4, ..summer.clone() }),
            ("rain", SkyIblConfig { weather: rain, ..summer.clone() }),
            ("a dark town", SkyIblConfig { ambient_scale: 0.48, ..summer.clone() }),
        ] {
            assert!(covered.overcast() > 0.9, "{what}");
            let shade = [0.02; 3];
            let (open, plain) = (grade_pixel(&covered.color_grading(), shade), grade_pixel(&summer.color_grading(), shade));
            assert!(lum(open) > 1.15 * lum(plain), "{what}: {open:?} beside {plain:?}");
        }
        for map in [summer.clone(), SkyIblConfig { snow_depth: 0.4, ..summer }] {
            let g = map.color_grading();
            let levels: Vec<f32> = (0..=60).map(|i| lum(grade_pixel(&g, [i as f32 * 0.01; 3]))).collect();
            // It rises all the way, and ever more gently.
            assert!(levels.windows(2).all(|w| w[1] > w[0]), "{levels:?}");
            assert!(levels.windows(3).skip(1).all(|w| w[2] - w[1] <= (w[1] - w[0]) * 1.02), "{levels:?}");
        }
    }

    #[test]
    fn m51_units_stay_readable_against_wartime_ground() {
        // Uniform and hull albedo under sun, against the ground each map shows.
        let units = [
            ("soviet red", [0.34, 0.07, 0.05]),
            ("field grey", [0.20, 0.22, 0.21]),
            ("us olive", [0.19, 0.17, 0.08]),
            ("okw tan", [0.42, 0.33, 0.20]),
        ];
        let grounds = [
            ("olive field", [0.13, 0.15, 0.07]),
            ("rubble", [0.18, 0.17, 0.16]),
            ("snow", [0.62, 0.64, 0.68]),
            ("mud", [0.07, 0.05, 0.035]),
        ];
        for (name, cfg) in audited_maps() {
            let g = cfg.color_grading();
            // The Milestone 43 grade this one replaces (same lift), as the reference.
            let m43 = ColorGrading {
                global: ColorGradingGlobal { post_saturation: cfg.post_saturation(), ..default() },
                shadows: ColorGradingSection { lift: g.shadows.lift, ..default() },
                midtones: ColorGradingSection { contrast: 1.04, ..default() },
                highlights: ColorGradingSection {
                    gain: if cfg.snow_depth > 0.0 { GRADE_SNOW_HIGHLIGHT_GAIN } else { 0.98 },
                    ..default()
                },
            };
            for (unit, u) in units {
                let gu = grade_pixel(&g, u);
                // Team colour survives: at least 60% of its chroma.
                assert!(chroma(gu) >= 0.6 * chroma(u), "{name} {unit}: {gu:?}");
                for (ground, gr) in grounds {
                    let gg = grade_pixel(&g, gr);
                    // Luminance contrast (Michelson) between unit and ground, before the tone
                    // curve steepens it again: that of the Milestone 43 grade less its own extra
                    // contrast and what the gamma that opens the shade takes from any pair of
                    // tones (v0.98; within 8% of it before), and never below 65% of the raw
                    // scene.
                    let mich = |a: [f32; 3], b: [f32; 3]| (lum(a) - lum(b)).abs() / (lum(a) + lum(b));
                    let raw = mich(u, gr);
                    if raw < 0.08 {
                        // No brightness difference to keep (olive on rubble): colour
                        // carries those, checked above.
                        continue;
                    }
                    let old = mich(grade_pixel(&m43, u), grade_pixel(&m43, gr));
                    let after = mich(gu, gg);
                    assert!(
                        after >= old * 0.97 / (m43.midtones.contrast * g.midtones.gamma) && after >= raw * 0.65,
                        "{name} {unit} on {ground}: raw {raw:.3}, m43 {old:.3}, wartime {after:.3}"
                    );
                }
            }
        }
    }

    /// At 100% each the player's sliders leave every map's grade exactly as it is.
    #[test]
    fn untouched_picture_sliders_change_nothing() {
        for (name, cfg) in audited_maps() {
            let own = cfg.color_grading();
            let shown = player_graded(own.clone(), &GameOptions::default());
            assert_eq!(format!("{own:?}"), format!("{shown:?}"), "{name}");
        }
    }

    #[test]
    fn each_picture_slider_moves_its_own_side_of_the_picture() {
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let chroma = |c: [f32; 3]| (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])) / luma(c);
        let grade = SkyIblConfig::langres_default().color_grading();
        let shown = |o: GameOptions, rgb: [f32; 3]| grade_pixel(&player_graded(grade.clone(), &o), rgb);
        let bright = |v| GameOptions { brightness_gamma: v, ..default() };
        let contrast = |v| GameOptions { color_contrast: v, ..default() };
        let vivid = |v| GameOptions { color_saturation: v, ..default() };
        let olive = [0.19, 0.17, 0.08];
        for grey in [0.05, 0.18, 0.5, 0.9] {
            let at = |v| luma(shown(bright(v), [grey; 3]));
            assert!(at(0.8) < at(0.9) && at(0.9) < at(1.0) && at(1.0) < at(1.1) && at(1.1) < at(1.2), "{grey}");
        }
        // Contrast parts dark from light and leaves mid grey where it was.
        let spread = |v| luma(shown(contrast(v), [0.5; 3])) - luma(shown(contrast(v), [0.06; 3]));
        assert!(spread(0.8) < spread(1.0) && spread(1.0) < spread(1.2));
        let mid = |v| luma(shown(contrast(v), [GRADE_PIVOT; 3]));
        assert!((mid(1.2) - mid(1.0)).abs() < 0.02 && (mid(0.8) - mid(1.0)).abs() < 0.02, "{} {}", mid(0.8), mid(1.2));
        assert!(luma(shown(contrast(1.2), [0.06; 3])) > 0.0, "shade is darker, not black");
        // Saturation changes the colour and not how bright it is.
        assert!(chroma(shown(vivid(0.7), olive)) < chroma(shown(vivid(1.0), olive)));
        assert!(chroma(shown(vivid(1.3), olive)) > chroma(shown(vivid(1.0), olive)));
        assert!((luma(shown(vivid(1.3), olive)) - luma(shown(vivid(1.0), olive))).abs() < 1e-3);
    }

    /// A slider moved in a match reaches the battlefield's camera the next frame, and back at
    /// 100% the camera wears the map's own grade again.
    #[test]
    fn picture_sliders_reach_a_running_battlefield() {
        let sky = SkyIblConfig::langres_default();
        let own = format!("{:?}", sky.color_grading());
        let mut app = App::new();
        app.insert_resource(MapSkyIbl(sky.clone()))
            .init_resource::<GameOptions>()
            .add_systems(Update, follow_picture_sliders);
        let camera = app
            .world_mut()
            .spawn((Camera3d::default(), sky.color_grading(), RtsCamera {
                focus: Vec3::ZERO,
                distance: 40.0,
                yaw: 0.0,
                pitch: 1.0,
                bounds_half_x: 100.0,
                bounds_half_z: 100.0,
                base_elevation: 0.0,
            }))
            .id();
        app.update();
        let shown = |app: &App| format!("{:?}", app.world().get::<ColorGrading>(camera).unwrap());
        assert_eq!(shown(&app), own);
        for row in [crate::lobby::OptionsRow::Brightness, crate::lobby::OptionsRow::Contrast, crate::lobby::OptionsRow::Saturation] {
            app.world_mut().resource_mut::<GameOptions>().nudge(row, 1);
            app.update();
            let want = player_graded(sky.color_grading(), app.world().resource::<GameOptions>());
            assert_eq!(shown(&app), format!("{want:?}"), "{row:?}");
            assert_ne!(shown(&app), own, "{row:?}");
            app.world_mut().resource_mut::<GameOptions>().nudge(row, -1);
            app.update();
            assert_eq!(shown(&app), own, "{row:?} back at 100%");
        }
    }

    /// Retail `.atmosphere` blocks (the `SCEN/GEWD/ATMO` copy each MP map embeds): no
    /// map leans on `desaturation`; the mood is exposure, steel-grey fog and dusty suns.
    #[test]
    fn m51_retail_atmospheres_set_the_wartime_mood() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for (query, grey_fog) in [
            ("(2-4)_langres/langres.sgb", false),
            ("2-4_langres_winter.sgb", true),
            ("2p_minsk_pocket_frontline.sgb", true),
            ("8p_coh2_city_17_spring_frontline.sgb", true),
            ("8p_coh2_city_17_winter_battlefield.sgb", true),
            ("8p_nordwind.sgb", true),
            ("8p_redball_express.sgb", false),
        ] {
            let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, query).unwrap_or_else(|e| panic!("{query}: {e}"));
            let a = map.atmosphere().unwrap_or_else(|| panic!("{query}: no atmosphere"));
            assert!((0.0..=0.1).contains(&a.desaturation), "{query}: desaturation {}", a.desaturation);
            assert!((0.65..=1.0).contains(&a.exposure), "{query}: exposure {}", a.exposure);
            assert!((0.14..=0.19).contains(&a.tm_middle_grey), "{query}: middle grey {}", a.tm_middle_grey);
            let cfg = SkyIblConfig::for_map(&map);
            assert!((cfg.retail_exposure - a.exposure).abs() < 1e-6, "{query}");
            let g = cfg.color_grading();
            let ev = g.global.exposure - TONE_CURVE_EXPOSURE_EV;
            assert!((GRADE_MIN_EXPOSURE_EV - 1e-6..=1e-6).contains(&ev), "{query}: {ev}");
            // v0.98: what the gamma takes out of the colours is given back, and no more.
            assert!(g.global.post_saturation < 1.05 && g.global.post_saturation > 0.75, "{query}");
            if grey_fog {
                // The far fog settles on a steel grey: channels within 0x30 of each other.
                let last = a.fog_away_gradient.last().unwrap_or_else(|| panic!("{query}: away gradient")).1;
                let (hi, lo) = (last.r.max(last.g).max(last.b), last.r.min(last.g).min(last.b));
                assert!(hi - lo <= 0x30, "{query}: away fog {}", last.to_audit_string());
            }
        }
    }

    /// #91: a high white sun on dry ground softens the highlights and keeps them in order; snow,
    /// rain and dark maps keep the grade they have.
    #[test]
    fn a_high_white_sun_on_dry_ground_softens_the_highlights() {
        let langres = SkyIblConfig::langres_default();
        let steppe = SkyIblConfig {
            sun_diffuse_rgb: [255, 236, 200],
            sun_diffuse_intensity: 2.6,
            sun_angle_degrees: 55.0,
            ..langres.clone()
        };
        assert_eq!(langres.dry_glare(), 0.0);
        assert!(steppe.dry_glare() > 0.9, "{}", steppe.dry_glare());
        let (plain, soft) = (langres.color_grading(), steppe.color_grading());
        let [earth, chalk] = [[1.1, 1.0, 0.8], [1.5, 1.4, 1.2]];
        assert!(lum(grade_pixel(&soft, earth)) < 0.9 * lum(grade_pixel(&plain, earth)));
        assert!(lum(grade_pixel(&soft, earth)) < lum(grade_pixel(&soft, chalk)), "chalk is still the brighter");
        // Gentle: under half a stop, and never blacker shade than the grade's own lift.
        assert!(lum(grade_pixel(&soft, earth)) > 0.7 * lum(grade_pixel(&plain, earth)));
        assert_eq!(soft.shadows, plain.shadows);

        let rain = WeatherHints { kind: WeatherKind::LightRain, ..WeatherHints::default() };
        for (what, moody) in [
            ("snow", SkyIblConfig { snow_depth: 0.4, ..steppe.clone() }),
            ("a dark town", SkyIblConfig { ambient_scale: 0.48, ..steppe.clone() }),
            ("rain", SkyIblConfig { weather: rain, ..steppe.clone() }),
        ] {
            assert_eq!(moody.dry_glare(), 0.0, "{what}");
        }
    }

    /// #91: of the retail maps only those with a bleaching sun are damped.
    #[test]
    fn live_dry_glare_picks_out_the_maps_with_a_bleaching_sun() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        for (query, band) in [
            ("4p_road_to_kharkov/4p_road_to_kharkov.sgb", 0.9..=1.0),
            ("8p_redball_express.sgb", 0.3..=0.9),
            ("(2-4)_langres/langres.sgb", 0.0..=0.05),
            ("2p_minsk_pocket_frontline.sgb", 0.0..=0.05),
            ("8p_coh2_city_17_spring_frontline.sgb", 0.0..=0.05),
            ("8p_nordwind.sgb", 0.0..=0.0),
        ] {
            let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, query).unwrap_or_else(|e| panic!("{query}: {e}"));
            let glare = SkyIblConfig::for_map(&map).dry_glare();
            assert!(band.contains(&glare), "{query}: {glare}");
        }
    }
}
