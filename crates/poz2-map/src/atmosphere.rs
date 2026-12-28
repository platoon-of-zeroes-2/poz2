//! Per-map retail atmosphere (M25 §2).
//!
//! Retail ships no `.atmosphere` file: every scenario embeds its own block in the `.sgb`
//! at `SCEN/GEWD/ATMO` (v2002, "Atmosphere") → `TRNS` (v2000) → `DATA DATA` (v2048,
//! "Atmosphere Data"). WorldBuilder presets (`data/art/scenarios/presets/atmosphere/**.aps`)
//! use the same v2048 layout, but the map's embedded copy wins.
//!
//! The layout is a straight little-endian field run (field names from the
//! `RelicCoH2.exe` string table): colours are 4 bytes `B,G,R,A`, strings are a `u32`
//! length plus bytes, gradients a `u32` count plus `count × {f32 t, colour}`. This is a
//! field-by-field port of the M25 decoder `tools/atmo_parse.py`, which consumes every
//! byte of the block on the nine audited maps.
//!
//! [`crate::ScenarioMap`] keeps the decoded block beside the struct (see
//! [`crate::ScenarioMap::atmosphere`]) so `ScenarioMap { .. }` literals elsewhere keep
//! compiling.

use crate::portable_math::PortableMath;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use poz2_chunky::{ChunkKind, ChunkyFile};
use serde::{Serialize, Serializer};

/// Chunk version of the `DATA DATA` "Atmosphere Data" block this decoder reads.
pub const ATMOSPHERE_DATA_VERSION: u32 = 2048;

/// One retail colour (stored `B,G,R,A` on disk).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AtmoColour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl AtmoColour {
    /// Linear-free `[r, g, b, a]` in `0..=1` (sRGB as stored).
    pub fn to_unit_rgba(self) -> [f32; 4] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
            self.a as f32 / 255.0,
        ]
    }

    /// `#rrggbb/aN`, the notation of the M25 audit dumps.
    pub fn to_audit_string(self) -> String {
        format!("#{:02x}{:02x}{:02x}/a{}", self.r, self.g, self.b, self.a)
    }
}

impl Serialize for AtmoColour {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_audit_string())
    }
}

/// One gradient key: position `t` in `0..=1` and its colour.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct GradientStop(pub f32, pub AtmoColour);

impl GradientStop {
    pub fn t(&self) -> f32 {
        self.0
    }
    pub fn colour(&self) -> AtmoColour {
        self.1
    }
}

/// One extra ambient light (`num_ambient_lights` entries; none on the audited maps).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct AtmoAmbientLight {
    pub orbit: f32,
    pub angle: f32,
    pub colour: AtmoColour,
    pub intensity: f32,
}

/// The decoded v2048 "Atmosphere Data" block. Field names follow the retail exe's
/// string table (and `atmo_parse.py`); `unk_*` fields have no retail name.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Atmosphere {
    /// Chunk version the block was decoded as (2048 on every current MP map).
    pub version: u32,
    pub fog_start: f32,
    pub fog_end: f32,
    pub fog_colour: AtmoColour,
    pub sun_orbit_degrees: f32,
    pub sun_angle_degrees: f32,
    pub sun_diffuse_colour: AtmoColour,
    pub gradient_entry_container: Vec<GradientStop>,
    pub sh_coefficients_count: u32,
    pub sky_mesh_name: String,
    pub sky_mesh_scale: f32,
    pub sky_mesh_rotation_radians: f32,
    pub unk_sky: [f32; 5],
    pub light_mesh_name: String,
    pub unk_178: f32,
    pub exposure: f32,
    pub sun_diffuse_intensity: f32,
    pub unk_190: f32,
    pub wind_direction: f32,
    pub wind_declination: f32,
    pub wind_strength: f32,
    pub tm_middle_grey: f32,
    pub bp_threshold: f32,
    pub bp_offset: f32,
    pub ambient_scale: f32,
    pub spec_power: f32,
    pub spec_factor: f32,
    pub team_emission: f32,
    pub spec_bias: f32,
    pub spec_power_bias: f32,
    pub blur_threshold: f32,
    pub shadow_intensity: f32,
    pub unk_250: f32,
    pub desaturation: f32,
    pub num_ambient_lights: u32,
    pub ambient_lights: Vec<AtmoAmbientLight>,
    pub soldier_light_orbit_degrees: f32,
    pub soldier_light_angle_degrees: f32,
    pub soldier_light_diffuse_colour: AtmoColour,
    pub soldier_light_diffuse_intensity: f32,
    pub fog_towards_sun_start: f32,
    pub fog_towards_sun_end: f32,
    pub fog_away_sun_start: f32,
    pub fog_away_sun_end: f32,
    pub fog_base_height: f32,
    pub fog_ground_factor: f32,
    pub unk_bool_fog: u8,
    pub fog_towards_gradient: Vec<GradientStop>,
    pub fog_away_gradient: Vec<GradientStop>,
    pub fog_sky_blend_height: f32,
    pub fx_multiply_factor: f32,
    pub fx_add_factor: f32,
    pub soldier_light_desaturation: f32,
    pub fx_desaturation: f32,
    pub wind_direction_water: f32,
    pub wind_strength_water: f32,
    pub ambient_light_orbit_relative_to_sunlight_orbit: u8,
    pub sky_orbit_relative_to_sunlight_orbit: u8,
    pub soldier_light_orbit_relative_to_sunlight_orbit: u8,
    pub rain_particle_speed: f32,
    pub rain_particle_width: f32,
    pub rain_particle_length: f32,
    pub rain_particle_density: f32,
    pub rain_particle_texture_name: String,
    pub rain_splash_density: f32,
    pub rain_particle_speed_randomness: f32,
    pub rain_particle_wind_factor: f32,
    pub rain_particle_density_randomness: f32,
    pub rain_particle_u_tiling: f32,
    pub rain_particle_v_tiling: f32,
    pub rain_splash_density_randomness: f32,
    pub rain_splash_particle_max_age: f32,
    pub rain_splash_particle_max_age_randomness: f32,
    pub rain_splash_max_distance_to_camera: f32,
    pub lighting_distance_min: f32,
    pub lighting_distance_max: f32,
    pub lighting_colour: AtmoColour,
    pub lighting_flash_count: f32,
    pub lighting_probability: f32,
    pub lighting_duration: f32,
    pub lighting_intensity: f32,
    pub lighting_intensity_randomness: f32,
    pub lighting_fade_out_time: f32,
    pub lighting_height_min: f32,
    pub lighting_height_max: f32,
    pub lighting_flash_max_angle: f32,
    pub weather_level: f32,
    pub time_of_day: u32,
    pub wetness: f32,
    pub terrain_wetness: f32,
    pub snow_depth: f32,
    pub snow_tiling: f32,
    pub snow_spread: f32,
    pub snow_normal_tiling: f32,
    pub snow_deep_snow_tiling: f32,
    pub snow_sparkle_spread: f32,
    pub snow_diffuse_texture_name: String,
    pub snow_normal_texture_name: String,
    pub snow_deep_snow_texture_name: String,
    pub snow_edge_fade_distance: f32,
    pub snow_edge_noise_spread: f32,
    pub snow_edge_sharpness: f32,
    pub snow_edge_noise_texture_name: String,
    pub ambient_map_name: String,
    pub ssao_strength: f32,
    pub ssao_intensity_offset: f32,
    pub lao_strength: f32,
    pub lao_intensity_offset: f32,
    pub soldier_light_fog_amount: f32,
    pub rain_particle_buoyancy: f32,
    pub sun_cloud_map_name: String,
    pub sun_cloud_scale: f32,
    pub sun_cloud_direction: f32,
    pub sun_cloud_speed: f32,
    pub muck_diffuse_tiling: f32,
    pub muck_normal_tiling: f32,
    pub muck_spec_gloss_tiling: f32,
    pub unk_muck_3: f32,
    pub muck_diffuse_texture_name: String,
    pub muck_normal_texture_name: String,
    pub muck_spec_gloss_texture_name: String,
    pub rain_particle_additive: u8,
    pub rain_particle_unlit: u8,
    pub rain_particle_tint: AtmoColour,
    pub rain_particle_tint_lock_to_sun_colour: u8,
    pub ambient_light_rotation: f32,
    pub albedo_intensity: f32,
    pub specular_intensity: f32,
    pub gloss_intensity: f32,
    pub vehicle_light_orbit_degrees: f32,
    pub vehicle_light_angle_degrees: f32,
    pub vehicle_light_diffuse_colour: AtmoColour,
    pub vehicle_light_diffuse_intensity: f32,
    pub vehicle_light_desaturation: f32,
    pub vehicle_light_orbit_relative_to_sunlight_orbit: u8,
    pub vehicle_light_fog_amount: f32,
    pub ambient_scale_fx: f32,
    pub mud_orientation: f32,
    pub muck_orientation: f32,
    /// Bytes left in the block after `muck_orientation` (empty on every audited map).
    pub trailing: Vec<u8>,
}

impl Atmosphere {
    /// Sky dome stem: `art\environment\skies\clear_sunset_02\clear_sunset_02.rgm`
    /// → `clear_sunset_02`.
    pub fn sky_name(&self) -> &str {
        let file = self.sky_mesh_name.rsplit(['\\', '/']).next().unwrap_or("");
        file.strip_suffix(".rgm").unwrap_or(file)
    }

    /// Snow-covered map (`snow_depth > 0`); the M25 seasonal-HUD rule.
    pub fn is_snowy(&self) -> bool {
        self.snow_depth > 0.0
    }

    /// Last stop of `fog_away_gradient` (the distance-fog colour), when any.
    pub fn fog_away_colour(&self) -> Option<AtmoColour> {
        self.fog_away_gradient.last().map(|g| g.1)
    }

    /// Last stop of `fog_towards_gradient` (the sun-side fog colour), when any.
    pub fn fog_towards_colour(&self) -> Option<AtmoColour> {
        self.fog_towards_gradient.last().map(|g| g.1)
    }

    /// Bloom bright pass on (`bp_threshold > 0`); Minsk and City 17 spring turn it off.
    pub fn bloom_enabled(&self) -> bool {
        self.bp_threshold > 0.0
    }

    /// Unit vector pointing from the ground towards the sun, in retail (relic) map axes
    /// (negate `z` for engine axes, `z_engine = -z_relic`):
    /// azimuth = `sun_orbit_degrees` measured from +X towards +Z, elevation =
    /// `sun_angle_degrees`. (Orbit zero and sign still need a retail screenshot check.)
    pub fn sun_direction(&self) -> [f32; 3] {
        let az = self.sun_orbit_degrees.to_radians();
        let el = self.sun_angle_degrees.to_radians();
        [el.pcos() * az.pcos(), el.psin(), el.pcos() * az.psin()]
    }

    /// Decode a raw v2048 "Atmosphere Data" payload (the `DATA DATA` chunk body, or a
    /// WorldBuilder `.aps` preset's equivalent block).
    pub fn decode(data: &[u8]) -> Option<Self> {
        Self::decode_version(data, ATMOSPHERE_DATA_VERSION)
    }

    /// Decode a block of chunk version `version`. Older scenarios (campaign, Theater of
    /// War, a few AI-battle maps) carry v2040–v2047 blocks: the same layout cut short.
    /// v2040 ends after the muck textures, v2042 after the rain tint, v2046/v2047 after
    /// `ambient_scale_fx`; the missing tail fields stay at their defaults.
    pub fn decode_version(data: &[u8], version: u32) -> Option<Self> {
        let mut r = Reader { d: data, p: 0 };
        let mut a = Atmosphere {
            version,
            fog_start: r.f()?,
            fog_end: r.f()?,
            fog_colour: r.c()?,
            sun_orbit_degrees: r.f()?,
            sun_angle_degrees: r.f()?,
            sun_diffuse_colour: r.c()?,
            gradient_entry_container: r.grad()?,
            sh_coefficients_count: r.u()?,
            sky_mesh_name: r.s()?,
            sky_mesh_scale: r.f()?,
            sky_mesh_rotation_radians: r.f()?,
            ..Default::default()
        };
        for v in &mut a.unk_sky {
            *v = r.f()?;
        }
        a.light_mesh_name = r.s()?;
        a.unk_178 = r.f()?;
        for v in [
            &mut a.exposure,
            &mut a.sun_diffuse_intensity,
            &mut a.unk_190,
            &mut a.wind_direction,
            &mut a.wind_declination,
            &mut a.wind_strength,
            &mut a.tm_middle_grey,
            &mut a.bp_threshold,
            &mut a.bp_offset,
            &mut a.ambient_scale,
            &mut a.spec_power,
            &mut a.spec_factor,
            &mut a.team_emission,
            &mut a.spec_bias,
            &mut a.spec_power_bias,
            &mut a.blur_threshold,
            &mut a.shadow_intensity,
            &mut a.unk_250,
            &mut a.desaturation,
        ] {
            *v = r.f()?;
        }
        a.num_ambient_lights = r.u()?;
        // Guard against a corrupt count: each light is 16 bytes.
        if (a.num_ambient_lights as usize).saturating_mul(16) > r.remaining() {
            return None;
        }
        for _ in 0..a.num_ambient_lights {
            a.ambient_lights.push(AtmoAmbientLight {
                orbit: r.f()?,
                angle: r.f()?,
                colour: r.c()?,
                intensity: r.f()?,
            });
        }
        a.soldier_light_orbit_degrees = r.f()?;
        a.soldier_light_angle_degrees = r.f()?;
        a.soldier_light_diffuse_colour = r.c()?;
        a.soldier_light_diffuse_intensity = r.f()?;
        for v in [
            &mut a.fog_towards_sun_start,
            &mut a.fog_towards_sun_end,
            &mut a.fog_away_sun_start,
            &mut a.fog_away_sun_end,
            &mut a.fog_base_height,
            &mut a.fog_ground_factor,
        ] {
            *v = r.f()?;
        }
        a.unk_bool_fog = r.b()?;
        a.fog_towards_gradient = r.grad()?;
        a.fog_away_gradient = r.grad()?;
        for v in [
            &mut a.fog_sky_blend_height,
            &mut a.fx_multiply_factor,
            &mut a.fx_add_factor,
            &mut a.soldier_light_desaturation,
            &mut a.fx_desaturation,
            &mut a.wind_direction_water,
            &mut a.wind_strength_water,
        ] {
            *v = r.f()?;
        }
        a.ambient_light_orbit_relative_to_sunlight_orbit = r.b()?;
        a.sky_orbit_relative_to_sunlight_orbit = r.b()?;
        a.soldier_light_orbit_relative_to_sunlight_orbit = r.b()?;
        for v in [
            &mut a.rain_particle_speed,
            &mut a.rain_particle_width,
            &mut a.rain_particle_length,
            &mut a.rain_particle_density,
        ] {
            *v = r.f()?;
        }
        a.rain_particle_texture_name = r.s()?;
        for v in [
            &mut a.rain_splash_density,
            &mut a.rain_particle_speed_randomness,
            &mut a.rain_particle_wind_factor,
            &mut a.rain_particle_density_randomness,
            &mut a.rain_particle_u_tiling,
            &mut a.rain_particle_v_tiling,
            &mut a.rain_splash_density_randomness,
            &mut a.rain_splash_particle_max_age,
            &mut a.rain_splash_particle_max_age_randomness,
            &mut a.rain_splash_max_distance_to_camera,
            &mut a.lighting_distance_min,
            &mut a.lighting_distance_max,
        ] {
            *v = r.f()?;
        }
        a.lighting_colour = r.c()?;
        for v in [
            &mut a.lighting_flash_count,
            &mut a.lighting_probability,
            &mut a.lighting_duration,
            &mut a.lighting_intensity,
            &mut a.lighting_intensity_randomness,
            &mut a.lighting_fade_out_time,
            &mut a.lighting_height_min,
            &mut a.lighting_height_max,
            &mut a.lighting_flash_max_angle,
            &mut a.weather_level,
        ] {
            *v = r.f()?;
        }
        a.time_of_day = r.u()?;
        for v in [
            &mut a.wetness,
            &mut a.terrain_wetness,
            &mut a.snow_depth,
            &mut a.snow_tiling,
            &mut a.snow_spread,
            &mut a.snow_normal_tiling,
            &mut a.snow_deep_snow_tiling,
            &mut a.snow_sparkle_spread,
        ] {
            *v = r.f()?;
        }
        a.snow_diffuse_texture_name = r.s()?;
        a.snow_normal_texture_name = r.s()?;
        a.snow_deep_snow_texture_name = r.s()?;
        a.snow_edge_fade_distance = r.f()?;
        a.snow_edge_noise_spread = r.f()?;
        a.snow_edge_sharpness = r.f()?;
        a.snow_edge_noise_texture_name = r.s()?;
        a.ambient_map_name = r.s()?;
        for v in [
            &mut a.ssao_strength,
            &mut a.ssao_intensity_offset,
            &mut a.lao_strength,
            &mut a.lao_intensity_offset,
            &mut a.soldier_light_fog_amount,
            &mut a.rain_particle_buoyancy,
        ] {
            *v = r.f()?;
        }
        a.sun_cloud_map_name = r.s()?;
        a.sun_cloud_scale = r.f()?;
        a.sun_cloud_direction = r.f()?;
        a.sun_cloud_speed = r.f()?;
        a.muck_diffuse_tiling = r.f()?;
        a.muck_normal_tiling = r.f()?;
        a.muck_spec_gloss_tiling = r.f()?;
        a.unk_muck_3 = r.f()?;
        a.muck_diffuse_texture_name = r.s()?;
        a.muck_normal_texture_name = r.s()?;
        a.muck_spec_gloss_texture_name = r.s()?;
        if version < 2042 {
            return Some(a.finish(data, r.p));
        }
        a.rain_particle_additive = r.b()?;
        a.rain_particle_unlit = r.b()?;
        a.rain_particle_tint = r.c()?;
        a.rain_particle_tint_lock_to_sun_colour = r.b()?;
        if version < 2046 {
            return Some(a.finish(data, r.p));
        }
        for v in [
            &mut a.ambient_light_rotation,
            &mut a.albedo_intensity,
            &mut a.specular_intensity,
            &mut a.gloss_intensity,
            &mut a.vehicle_light_orbit_degrees,
            &mut a.vehicle_light_angle_degrees,
        ] {
            *v = r.f()?;
        }
        a.vehicle_light_diffuse_colour = r.c()?;
        a.vehicle_light_diffuse_intensity = r.f()?;
        a.vehicle_light_desaturation = r.f()?;
        a.vehicle_light_orbit_relative_to_sunlight_orbit = r.b()?;
        a.vehicle_light_fog_amount = r.f()?;
        a.ambient_scale_fx = r.f()?;
        if version < 2048 {
            return Some(a.finish(data, r.p));
        }
        a.mud_orientation = r.f()?;
        a.muck_orientation = r.f()?;
        Some(a.finish(data, r.p))
    }

    fn finish(mut self, data: &[u8], pos: usize) -> Self {
        self.trailing = data.get(pos..).unwrap_or_default().to_vec();
        self
    }
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn remaining(&self) -> usize {
        self.d.len().saturating_sub(self.p)
    }
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.p.checked_add(n)?;
        let out = self.d.get(self.p..end)?;
        self.p = end;
        Some(out)
    }
    fn u(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f(&mut self) -> Option<f32> {
        self.u().map(f32::from_bits)
    }
    fn b(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn c(&mut self) -> Option<AtmoColour> {
        let b = self.take(4)?;
        Some(AtmoColour {
            b: b[0],
            g: b[1],
            r: b[2],
            a: b[3],
        })
    }
    fn s(&mut self) -> Option<String> {
        let n = self.u()? as usize;
        let bytes = self.take(n)?;
        // latin-1: every byte is its own code point.
        Some(bytes.iter().map(|&c| c as char).collect())
    }
    fn grad(&mut self) -> Option<Vec<GradientStop>> {
        let n = self.u()? as usize;
        if n.saturating_mul(8) > self.remaining() {
            return None;
        }
        (0..n)
            .map(|_| Some(GradientStop(self.f()?, self.c()?)))
            .collect()
    }
}

/// Decode the atmosphere embedded in a parsed scenario: `SCEN/GEWD/ATMO/TRNS` → the
/// v2048 `DATA DATA` child.
pub fn parse_atmosphere(chunky: &ChunkyFile<'_>) -> Option<Atmosphere> {
    let trns = chunky.find_path(&["SCEN", "GEWD", "ATMO", "TRNS"])?;
    let data = trns
        .children
        .iter()
        .find(|c| c.kind == ChunkKind::Data && c.id_str() == "DATA")?;
    Atmosphere::decode_version(data.data, data.version)
}

/// Decode the atmosphere straight from `.sgb` bytes; `None` when the file does not
/// parse or carries no atmosphere block.
pub fn parse_atmosphere_from_sgb(sgb_bytes: &[u8]) -> Option<Atmosphere> {
    let chunky = ChunkyFile::parse(sgb_bytes).ok()?;
    parse_atmosphere(&chunky)
}

/// Decoded blocks by `vfs_base`. Each distinct block is interned once (`&'static`), so a
/// reload of the same map reuses the existing entry instead of allocating again.
fn atmosphere_table() -> &'static Mutex<HashMap<String, &'static Atmosphere>> {
    static TABLE: OnceLock<Mutex<HashMap<String, &'static Atmosphere>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) fn register_atmosphere(vfs_base: &str, atmo: Option<Atmosphere>) {
    if vfs_base.is_empty() {
        return;
    }
    let mut guard = atmosphere_table().lock().unwrap_or_else(|e| e.into_inner());
    match atmo {
        Some(a) => {
            if guard.get(vfs_base).is_some_and(|old| **old == a) {
                return;
            }
            let interned: &'static Atmosphere = Box::leak(Box::new(a));
            guard.insert(vfs_base.to_string(), interned);
        }
        None => {
            guard.remove(vfs_base);
        }
    }
}

pub(crate) fn lookup_atmosphere(vfs_base: &str) -> Option<&'static Atmosphere> {
    if vfs_base.is_empty() {
        return None;
    }
    let guard = atmosphere_table().lock().unwrap_or_else(|e| e.into_inner());
    guard.get(vfs_base).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_block_decodes_to_the_minimum_length_and_no_further() {
        let big = vec![0u8; 4096];
        let a = Atmosphere::decode(&big).expect("zeros decode");
        let min_len = big.len() - a.trailing.len();
        // Every string and gradient empty: only the fixed-size fields remain.
        assert!(
            min_len > 400 && min_len < 700,
            "minimum block is {min_len} bytes"
        );
        let exact = Atmosphere::decode(&big[..min_len]).expect("exact length decodes");
        assert!(exact.trailing.is_empty());
        assert!(
            Atmosphere::decode(&big[..min_len - 1]).is_none(),
            "one byte short fails"
        );
        assert!(Atmosphere::decode(&[]).is_none());
    }

    #[test]
    fn older_block_versions_end_earlier() {
        let big = vec![0u8; 4096];
        let len = |v: u32| big.len() - Atmosphere::decode_version(&big, v).unwrap().trailing.len();
        let v2048 = len(2048);
        assert_eq!(len(2047), v2048 - 8, "v2047 has no mud/muck orientation");
        assert_eq!(len(2046), v2048 - 8);
        // v2042 also lacks ambient_light_rotation .. ambient_scale_fx: 10 floats, a
        // colour and a byte.
        assert_eq!(len(2042), v2048 - 8 - (10 * 4 + 4 + 1));
        // v2040 also lacks the rain additive/unlit/tint/lock group.
        assert_eq!(len(2040), len(2042) - 7);
        let exact = Atmosphere::decode_version(&big[..len(2047)], 2047).unwrap();
        assert!(exact.trailing.is_empty() && exact.version == 2047);
    }

    #[test]
    fn colours_are_bgra_and_gradients_and_strings_read_in_order() {
        let mut d = Vec::new();
        d.extend(10.0f32.to_le_bytes()); // fog_start
        d.extend(20.0f32.to_le_bytes()); // fog_end
        d.extend([0x11, 0x22, 0x33, 0x44]); // fog_colour B,G,R,A
        d.extend(340.0f32.to_le_bytes()); // sun orbit
        d.extend(32.0f32.to_le_bytes()); // sun angle
        d.extend([0xb4, 0xe2, 0xf5, 0xff]); // sun colour
        d.extend(2u32.to_le_bytes()); // gradient: 2 stops
        d.extend(0.0f32.to_le_bytes());
        d.extend([1, 2, 3, 4]);
        d.extend(1.0f32.to_le_bytes());
        d.extend([5, 6, 7, 8]);
        d.extend(0u32.to_le_bytes()); // sh coefficients
        let sky = b"art\\environment\\skies\\clear_sunset_02\\clear_sunset_02.rgm";
        d.extend((sky.len() as u32).to_le_bytes());
        d.extend(sky);
        d.resize(d.len() + 2048, 0);
        let a = Atmosphere::decode(&d).unwrap();
        assert_eq!((a.fog_start, a.fog_end), (10.0, 20.0));
        assert_eq!(
            a.fog_colour,
            AtmoColour {
                r: 0x33,
                g: 0x22,
                b: 0x11,
                a: 0x44
            }
        );
        assert_eq!(a.sun_diffuse_colour.to_audit_string(), "#f5e2b4/a255");
        assert_eq!(a.gradient_entry_container.len(), 2);
        assert_eq!(a.gradient_entry_container[1].t(), 1.0);
        assert_eq!(
            a.gradient_entry_container[1].colour().to_audit_string(),
            "#070605/a8"
        );
        assert_eq!(a.sky_name(), "clear_sunset_02");
        let up = a.sun_direction();
        assert!((up[0] * up[0] + up[1] * up[1] + up[2] * up[2] - 1.0).abs() < 1e-5);
        assert!(up[1] > 0.5, "32° elevation points up: {up:?}");
    }

    #[test]
    fn corrupt_counts_do_not_allocate_or_panic() {
        let mut d = vec![0u8; 24];
        d.extend(u32::MAX.to_le_bytes()); // gradient count
        d.resize(600, 0);
        assert!(Atmosphere::decode(&d).is_none());
    }

    #[test]
    fn side_table_interns_per_vfs_base() {
        let base = "test/atmosphere/side_table";
        register_atmosphere(
            base,
            Some(Atmosphere {
                exposure: 0.5,
                ..Default::default()
            }),
        );
        let first = lookup_atmosphere(base).unwrap() as *const Atmosphere;
        register_atmosphere(
            base,
            Some(Atmosphere {
                exposure: 0.5,
                ..Default::default()
            }),
        );
        assert_eq!(
            lookup_atmosphere(base).unwrap() as *const Atmosphere,
            first,
            "same block reuses its entry"
        );
        register_atmosphere(base, None);
        assert!(lookup_atmosphere(base).is_none());
        register_atmosphere("", Some(Atmosphere::default()));
        assert!(lookup_atmosphere("").is_none());
    }

    // ---- live retail maps ---------------------------------------------------------

    fn mount() -> Option<poz2_vfs::Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        poz2_vfs::Vfs::mount(&dir, "english").ok()
    }

    /// Fields indexed by [`LIVE_FLOAT_FIELDS`].
    fn live_floats(a: &Atmosphere) -> [f32; 19] {
        [
            a.sun_orbit_degrees,
            a.sun_angle_degrees,
            a.sun_diffuse_intensity,
            a.exposure,
            a.tm_middle_grey,
            a.bp_threshold,
            a.ambient_scale,
            a.desaturation,
            a.fog_away_sun_start,
            a.fog_away_sun_end,
            a.fog_towards_sun_start,
            a.fog_towards_sun_end,
            a.fog_base_height,
            a.fog_ground_factor,
            a.snow_depth,
            a.rain_particle_density,
            a.sky_mesh_rotation_radians,
            a.lao_intensity_offset,
            a.vehicle_light_desaturation,
        ]
    }

    const LIVE_FLOAT_FIELDS: [&str; 19] = [
        "sun_orbit_degrees",
        "sun_angle_degrees",
        "sun_diffuse_intensity",
        "exposure",
        "tm_middle_grey",
        "bp_threshold",
        "ambient_scale",
        "desaturation",
        "fog_away_sun_start",
        "fog_away_sun_end",
        "fog_towards_sun_start",
        "fog_towards_sun_end",
        "fog_base_height",
        "fog_ground_factor",
        "snow_depth",
        "rain_particle_density",
        "sky_mesh_rotation_radians",
        "lao_intensity_offset",
        "vehicle_light_desaturation",
    ];

    /// From the M25 audit dump `atmosphere-9-maps.json` (values rounded to 4 places):
    /// (sgb file, sky, ambient map, sun colour, fog-away end colour, time of day,
    /// block size, [`LIVE_FLOAT_FIELDS`]).
    // The floats are the archive's own values (a sun yaw of 1.5708 is retail data, not
    // a stand-in for `FRAC_PI_2`).
    #[allow(clippy::type_complexity, clippy::approx_constant)]
    const AUDIT: [(&str, &str, &str, &str, &str, u32, usize, [f32; 19]); 9] = [
        (
            "2-4_langres_winter.sgb",
            "m01_stalingard_rail_station",
            "winter_evening_frozen",
            "#f7dbc8/a255",
            "#7e929c/a221",
            3,
            1207,
            [
                69.0, 43.0, 0.7, 1.0, 0.142, 5.8, 1.31, 0.07, 79.0, 345.0, 45.0, 80.0, 11.0, 0.0,
                0.4, 15.0, 1.2915, 0.42, 0.0,
            ],
        ),
        (
            "2p_faymonville_approach.sgb",
            "clear_sunset_02",
            "m06_sun_overcast",
            "#fce2bc/a255",
            "#a1b5bb/a197",
            2,
            1104,
            [
                87.0, 30.0, 1.6, 1.0, 0.142, 5.8, 1.45, 0.0, 153.0, 647.0, 69.0, 284.0, 44.0, 2.0,
                0.0, 0.0, 1.5708, 0.34, 0.0,
            ],
        ),
        (
            "2p_minsk_pocket_frontline.sgb",
            "hill_112_01",
            "winter_morning_clear_golden",
            "#d6b48d/a255",
            "#5f666e/a91",
            2,
            709,
            [
                46.0, 40.0, 2.0, 0.7098, 0.18, 0.0, 0.48, 0.0, 55.0, 273.0, 57.0, 190.0, 0.0, 0.0,
                0.0, 0.0, 5.4978, 0.34, 0.0,
            ],
        ),
        (
            "4p_minsk_pocket_frontline.sgb",
            "hill_112_01",
            "winter_morning_clear_golden",
            "#d6b48d/a255",
            "#5f666e/a91",
            2,
            709,
            [
                46.0, 40.0, 2.0, 0.7098, 0.18, 0.0, 0.48, 0.0, 55.0, 273.0, 57.0, 190.0, 0.0, 0.0,
                0.0, 0.0, 5.4978, 0.34, 0.0,
            ],
        ),
        (
            "8p_coh2_city_17_spring_frontline.sgb",
            "m02_scorched_earth",
            "spring_afternoon_clear",
            "#d6b48d/a255",
            "#71767f/a161",
            2,
            726,
            [
                62.0, 42.0, 2.2, 0.8941, 0.18, 0.0, 0.52, 0.0, 55.0, 273.0, 16.0, 170.0, 0.0, 0.0,
                0.0, 0.0, 0.8203, 0.29, 0.0,
            ],
        ),
        (
            "8p_coh2_city_17_winter_battlefield.sgb",
            "winter_day_cloudy",
            "winter_evening_stormy",
            "#fae18d/a255",
            "#6c7384/a255",
            3,
            1144,
            [
                84.0, 30.0, 1.0, 0.8392, 0.142, 5.8, 1.91, 0.0, 0.0, 167.0, 8.0, 352.0, 1.0, 1.0,
                0.34, 4.0, 0.7505, 0.25, 0.0,
            ],
        ),
        (
            "8p_nordwind.sgb",
            "foggy_sunset_01",
            "winter_evening_stormy",
            "#9a8965/a255",
            "#8a9291/a230",
            0,
            1156,
            [
                23.0, 41.0, 1.7, 0.7725, 0.142, 5.8, 1.39, 0.0, 15.0, 243.0, 306.0, 336.0, 29.0,
                7.0, 0.34, 0.0, 0.6632, 0.45, 0.0,
            ],
        ),
        (
            "8p_redball_express.sgb",
            "cold_clear_day_00",
            "winter_day_cloudy",
            "#fde0b9/a255",
            "#bfd6e9/a91",
            2,
            855,
            [
                21.0, 39.0, 2.7, 0.9333, 0.142, 5.8, 1.04, 0.0, 44.0, 261.0, 15.0, 271.0, 8.0, 5.0,
                0.0, 0.0, 5.8818, 0.29, 0.0,
            ],
        ),
        (
            "langres.sgb",
            "clear_sunset_02",
            "spring_morning_clear",
            "#f5e2b4/a255",
            "#83a7d1/a57",
            2,
            865,
            [
                340.0, 32.0, 1.8, 0.7529, 0.142, 5.8, 1.45, 0.0, 132.0, 486.0, 50.0, 288.0, 30.0,
                2.0, 0.0, 0.0, 5.8818, 0.34, 0.0,
            ],
        ),
    ];

    /// The audit JSON was dumped before the decoder learned the
    /// `vehicle_light_orbit_relative_to_sunlight_orbit` byte, so its last four floats are
    /// read one byte early and one byte is left over. Re-reading our tail that way must
    /// give the dump's numbers back exactly: proof the byte is real and the block ends
    /// where we stop.
    const AUDIT_OLD_TAIL: [(&str, [f64; 4], u8); 9] = [
        (
            "2-4_langres_winter.sgb",
            [126443585536.0, -0.0, 0.0, 0.0],
            0x00,
        ),
        (
            "2p_faymonville_approach.sgb",
            [126443585536.0, -0.0, 0.0, 0.0],
            0x43,
        ),
        (
            "2p_minsk_pocket_frontline.sgb",
            [126443585536.0, -4.932670734879478e32, 0.0, 0.0],
            0x00,
        ),
        (
            "4p_minsk_pocket_frontline.sgb",
            [126443585536.0, -4.932670734879478e32, 0.0, 0.0],
            0x00,
        ),
        (
            "8p_coh2_city_17_spring_frontline.sgb",
            [126443585536.0, 0.0, 0.0, 0.0],
            0x00,
        ),
        (
            "8p_coh2_city_17_winter_battlefield.sgb",
            [5404237089472512.0, -0.0, 0.0, 0.0],
            0x00,
        ),
        (
            "8p_nordwind.sgb",
            [5404237089472512.0, -0.0, 0.0, 0.0],
            0x00,
        ),
        (
            "8p_redball_express.sgb",
            [3693674496.0, -0.0, 0.0, 0.0],
            0x00,
        ),
        ("langres.sgb", [2.0, 9.284503970254297e24, 0.0, 0.0], 0x00),
    ];

    fn round4(v: f64) -> f64 {
        (v * 1e4).round() / 1e4
    }

    fn close(got: f64, want: f64) -> bool {
        let g = round4(got);
        (g - want).abs() <= 1.5e-4 + want.abs() * 2e-6
    }

    #[test]
    fn nine_retail_maps_match_the_m25_audit() {
        let Some(vfs) = mount() else {
            return;
        };
        for (file, sky, ambient, sun, fog_away, tod, size, floats) in AUDIT {
            let map = crate::ScenarioMap::load_from_vfs(&vfs, &format!("/{file}"))
                .unwrap_or_else(|e| panic!("{file}: {e}"));
            let a = map
                .atmosphere()
                .unwrap_or_else(|| panic!("{file}: no atmosphere"));
            assert_eq!(a.sky_name(), sky, "{file} sky");
            assert_eq!(a.ambient_map_name, ambient, "{file} ambient map");
            assert_eq!(
                a.sun_diffuse_colour.to_audit_string(),
                sun,
                "{file} sun colour"
            );
            assert_eq!(
                a.fog_away_colour().unwrap().to_audit_string(),
                fog_away,
                "{file} fog colour"
            );
            assert_eq!(a.time_of_day, tod, "{file} time of day");
            assert!(
                a.trailing.is_empty(),
                "{file}: {} bytes left over",
                a.trailing.len()
            );
            for ((name, got), want) in LIVE_FLOAT_FIELDS.iter().zip(live_floats(a)).zip(floats) {
                assert!(
                    close(got as f64, want as f64),
                    "{file} {name}: {got} vs {want}"
                );
            }
            assert_eq!(a.shadow_intensity, 1.0, "{file} shadow intensity");
            assert_eq!(
                a.bloom_enabled(),
                !file.contains("minsk") && !file.contains("spring"),
                "{file} bloom"
            );
            assert_eq!(a.is_snowy(), floats[14] > 0.0, "{file} snow");

            // The raw block: same size as the audit, every byte consumed.
            let sgb = vfs
                .iter()
                .find(|e| e.vfs_path.ends_with(&format!("/{file}")))
                .map(|e| vfs.read_entry(e).unwrap())
                .unwrap();
            let chunky = ChunkyFile::parse(&sgb).unwrap();
            let trns = chunky.find_path(&["SCEN", "GEWD", "ATMO", "TRNS"]).unwrap();
            let raw = trns.children.iter().find(|c| c.id_str() == "DATA").unwrap();
            assert_eq!(raw.version, ATMOSPHERE_DATA_VERSION);
            assert_eq!(raw.data.len(), size, "{file} block size");
            assert_eq!(parse_atmosphere_from_sgb(&sgb).as_ref(), Some(a));
            println!(
                "{file}: {sky}, sun {}°/{}°, fog {}-{} m",
                a.sun_orbit_degrees, a.sun_angle_degrees, a.fog_away_sun_start, a.fog_away_sun_end
            );
        }
    }

    #[test]
    fn audit_tail_reread_one_byte_early_matches_the_old_dump() {
        let Some(vfs) = mount() else {
            return;
        };
        for (file, old, rest) in AUDIT_OLD_TAIL {
            let map = crate::ScenarioMap::load_from_vfs(&vfs, &format!("/{file}")).unwrap();
            let a = map.atmosphere().unwrap();
            let mut tail = vec![a.vehicle_light_orbit_relative_to_sunlight_orbit];
            for v in [
                a.vehicle_light_fog_amount,
                a.ambient_scale_fx,
                a.mud_orientation,
                a.muck_orientation,
            ] {
                tail.extend(v.to_le_bytes());
            }
            for (i, want) in old.iter().enumerate() {
                let b = &tail[i * 4..i * 4 + 4];
                let got = f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64;
                assert!(
                    close(got, *want),
                    "{file} old tail float {i}: {got} vs {want}"
                );
            }
            assert_eq!(tail[16], rest, "{file} old leftover byte");
            assert!(
                a.ambient_scale_fx.is_finite() && a.ambient_scale_fx.abs() < 100.0,
                "{file}: {}",
                a.ambient_scale_fx
            );
        }
    }

    #[test]
    fn every_retail_sgb_decodes_to_the_last_byte() {
        let Some(vfs) = mount() else {
            return;
        };
        let mut decoded = 0;
        let mut versions = std::collections::BTreeMap::new();
        let mut failed = Vec::new();
        for e in vfs.iter().filter(|e| e.vfs_path.ends_with(".sgb")) {
            let Ok(bytes) = vfs.read_entry(e) else {
                continue;
            };
            let Ok(chunky) = ChunkyFile::parse(&bytes) else {
                continue;
            };
            if chunky
                .find_path(&["SCEN", "GEWD", "ATMO", "TRNS"])
                .is_none()
            {
                continue;
            }
            match parse_atmosphere(&chunky) {
                Some(a) if a.trailing.is_empty() => {
                    decoded += 1;
                    *versions.entry(a.version).or_insert(0) += 1;
                    assert!(
                        !a.sky_mesh_name.is_empty() || a.version < 2048,
                        "{}",
                        e.vfs_path
                    );
                }
                Some(a) => failed.push(format!("{} (+{} bytes)", e.vfs_path, a.trailing.len())),
                None => failed.push(e.vfs_path.clone()),
            }
        }
        println!("{decoded} scenario atmospheres decoded byte-exact, by version {versions:?}");
        assert!(
            versions.get(&2048).copied().unwrap_or(0) >= 100,
            "{versions:?}"
        );
        assert!(decoded >= 9, "only {decoded} scenarios carry an atmosphere");
        assert!(failed.is_empty(), "{} failed: {failed:?}", failed.len());
    }
}
