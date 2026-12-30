// CoH2 multi-layer terrain (embedded by terrain.rs through include_str!).
// Retail `_nrm.rgt` tiles are BC1 standard tangent-space RGB (X in R, Y in G,
// outward axis in B), not DXT5nm. The CPU upload stores 1024² array slices with
// full mip chains (normal mips keep their averaged length in alpha for Toksvig).
// This shader expands them and applies a TBN whose normal is the heightfield
// vertex normal (world +Y on flat ground, tangent +X, bitangent -Z).
//
// The map loads mirrored into engine axes (`z = -z_relic`), so tile UVs are taken
// from retail's own axis (x, -z): ground artwork (cobbles, ruts, lettering) reads
// un-mirrored, exactly as the decals and road ribbons do.
//
// Shell craters (Milestone 26) burn the terrain mesh's vertex colours: alpha carries
// `1 - scorch`. Milestone 31 paints it as a crisp charcoal blast decal in the bowl
// (the radiating streaks come in through the same channel from terrain.rs), churned
// wet mud and raw dirt toward the rim, with world-space grit in colour and roughness.
// The ground's own grass or snow brightness is replaced there, not tinted.
//
// Close-up detail: the dominant layer is sampled a second time at 3.71x its
// tile frequency, rotated 37 degrees so the two grids never line up. Its normal
// adds micro-relief and its luma (against the layer's 1x1 mip average) adds fine
// grain to albedo. Both fade out once a detail tile spans fewer than ~40 pixels,
// so the far field keeps the plain, already-filtered look and never shimmers.
//
// Milestone 43 (living ground):
// - Snow melt: on snow (snow-flagged layers, or bright colourless ground on a winter
//   map) a blast melts the cover back to grey slush at the outer ring and soaked dark
//   soil nearer in; the charcoal core stays.
// - Deep pits: terrain.rs bakes bowl ambient occlusion into the vertex relief of deep
//   digs; the bowl darkens with it, steep walls show horizontal clay and loam strata,
//   and the clods get a grittier specular. The scorched edge is broken up by noise.
// - Wet ground: a wetness mask from the water sheets (R = bank, G = bed under water)
//   darkens and glosses riverbanks and fords; mud layers keep a damp sheen and a wet
//   map (retail `terrain_wetness`) pools water in mud hollows.
//
// Milestone 51b (wartime ground):
// - Wartime grade: green-led albedo (lime pasture) loses ~20-23% chroma and shifts a
//   little toward olive-mud at constant luma; soil, mud, stone and snow are untouched.
// - Macro weathering: two world-space fBm passes (~18 m and ~55 m) vary albedo by up to
//   +-12% and roughness by up to +-0.12: damp, smoother hollows and dry, trampled
//   patches, so a big field never reads as one tiled carpet.
// - Micro grit: a ~0.4 m world-space grain perturbs the normal, albedo and roughness
//   close up and fades out once a grain cell spans only a few pixels.
// - Slope dirt: steep banks show bare, darker earth instead of lawn.
// - Contact grounding: terrain.rs bakes prop contact occlusion (walls, hedges,
//   buildings, trees, road verges) into the vertex shade, and the trampled share into
//   the blue channel's drop below the peak; the ground at the foot of hedges and trees
//   and along roads turns to dark, churned earth. M87: at walls and buildings it keeps
//   its colour, for there the change showed as a grey halo.
//
// Milestone 86 (surface response):
// - The specular map's range is spread: matte texels stay matte, bright ones gloss sooner.
// - Mud holds a damp sheen in its hollows and dries on its crests; snow packs to a crust
//   there and is trodden to slush at the foot of things.
// - Ground at the water's very edge carries a film of water: flatter and far glossier.
//
// The `COH2_WATER` shader def (set by terrain.rs `Coh2WaterExt::specialize`) turns this
// file into the animated water surface instead: wind ripples, Fresnel, shallow-to-deep
// tint and a soft wash at the water's edge, from the depth and shore values the water
// mesh carries. Its reflections lie on top of the water (M86): a ford one can see through
// glints and mirrors the sky as brightly as a deep channel.
//
// The `COH2_SEATED` shader def (seated.rs `SeatedExt::specialize`, Milestone 85) draws the
// foot of a structure: the earth banked up against it and the lowest sandbags. The point
// takes exactly the ground's colour at that spot, with whatever is painted there, and
// changes over to the structure's own surface by the share its mesh carries in `uv_b.x`.
//
// The `POZ2_PLAIN` shader def (`plain_ground.rs`) is the ground of the low presets: its two
// strongest layers, their colour and the bumps of the first, without the detail layer, the
// specular maps and the micro grit, under matte light.
import bevy_pbr::render::{
    pbr_fragment::{pbr_input_from_standard_material, pbr_input_from_vertex_output},
    pbr_functions::alpha_discard,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::{STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT, STANDARD_MATERIAL_FLAGS_UNLIT_BIT},
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::{globals, view},
};
@if(SCREEN_SPACE_AMBIENT_OCCLUSION)
import bevy_pbr::render::mesh_view_bindings::screen_space_ambient_occlusion_texture;
@if(SCREEN_SPACE_AMBIENT_OCCLUSION)
import bevy_pbr::ssao::utils::ssao_multibounce;

// Shared value noise (crater grit, scorched edges, water ripples and foam).
fn crater_hash2(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(0.1031, 0.1030));
    q = q + dot(q, q.yx + vec2<f32>(33.33, 33.33));
    return fract((q.x + q.y) * q.x);
}

fn crater_value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (vec2<f32>(3.0, 3.0) - 2.0 * f);
    let a = crater_hash2(i);
    let b = crater_hash2(i + vec2<f32>(1.0, 0.0));
    let c = crater_hash2(i + vec2<f32>(0.0, 1.0));
    let d = crater_hash2(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// ---------------------------------------------------------------------------
// Animated water (terrain.rs `Coh2WaterMaterial`).
// ---------------------------------------------------------------------------

struct Coh2WaterGpuParams {
    // Linear rgb and alpha of shallow (ford) and deep (channel) water.
    shallow: vec4<f32>,
    deep: vec4<f32>,
    // Linear rgb of the shoreline foam, strength in alpha.
    foam: vec4<f32>,
    // xy: wind direction over the water (engine xz), z: strength 0..1, w: ripple scale.
    wind: vec4<f32>,
}

@if(COH2_WATER)
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> water: Coh2WaterGpuParams;

const WATER_TAU: f32 = 6.2831853;
// terrain.rs WATER_DEEP_M and WATER_FOAM_* (unit tests keep the two in step).
const WATER_DEEP_M: f32 = 1.6;
const WATER_FOAM_PEAK_M: f32 = 0.06;
const WATER_FOAM_REACH_M: f32 = 0.24;
const WATER_FOAM_STRENGTH: f32 = 0.4;
// terrain.rs WATER_ABSORB_PER_M, WATER_F0 and WATER_ROUGHNESS (Milestone 86).
const WATER_ABSORB_R: f32 = 0.9;
const WATER_ABSORB_G: f32 = 0.3;
const WATER_ABSORB_B: f32 = 0.2;
const WATER_F0: f32 = 0.06;
const WATER_ROUGHNESS: f32 = 0.07;
// Globals.time wraps to 0 every hour. Every wave turns a whole number of times per
// hour and the noise scrolls on a period that divides an hour, so nothing jumps.
const WATER_HOUR_S: f32 = 3600.0;
const WATER_FLOW_PERIOD_S: f32 = 6.0;

fn hour_locked(turns_per_s: f32) -> f32 {
    return round(turns_per_s * WATER_HOUR_S) * WATER_TAU / WATER_HOUR_S;
}

// Slope (dh/dx, dh/dz) of one directional sine wave of wavenumber k (rad/m).
fn wave_slope(p: vec2<f32>, dir: vec2<f32>, k: f32, amp: f32, omega: f32, t: f32) -> vec2<f32> {
    let phase = dot(p, dir) * k - omega * t;
    return dir * (amp * k * cos(phase));
}

fn noise_grad(q: vec2<f32>) -> vec2<f32> {
    let e = 0.2;
    let c = crater_value_noise(q);
    return vec2<f32>(crater_value_noise(q + vec2<f32>(e, 0.0)) - c, crater_value_noise(q + vec2<f32>(0.0, e)) - c) / e;
}

@if(COH2_WATER)
@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    // Mesh colour: r = depth / WATER_DEEP_M, g = shoreline (1 on the bank edge),
    // b = walkable ford (1 when shallow enough to wade), a = edge (M81): 0.5 at the
    // waterline and at an open edge of the sheet, 1 where the water has its full
    // opacity (terrain.rs `water_edge_value`).
    var depth01 = 1.0;
    var shore = 0.0;
    var ford = 0.0;
    var edge = 1.0;
    @if(VERTEX_COLORS) {
        depth01 = clamp(in.color.r, 0.0, 1.0);
        shore = clamp(in.color.g, 0.0, 1.0);
        ford = clamp(in.color.b, 0.0, 1.0);
        edge = clamp(in.color.a, 0.0, 1.0);
    }
    // M81: the share of its opacity the water keeps here (terrain.rs `water_edge_alpha`):
    // none at the waterline, all of it a hand of water deeper, eased between, so the
    // sheet thins out over the wet bank instead of ending on its own triangles.
    let edge_fade = smoothstep(0.5, 1.0, edge);
    let t = globals.time;
    let p = in.world_position.xz;
    var wind = water.wind.xy;
    if (dot(wind, wind) < 1e-6) {
        wind = vec2<f32>(0.0, 1.0);
    }
    wind = normalize(wind);
    let side = vec2<f32>(-wind.y, wind.x);
    let strength = clamp(water.wind.z, 0.0, 1.0);
    let scale = max(water.wind.w, 0.1);
    // Shallow water and the bank damp the chop.
    let calm = mix(0.45, 1.0, depth01) * (1.0 - 0.6 * shore);
    let amp = (0.010 + 0.030 * strength) * calm / scale;

    // Four wind-led swell directions, then fine ripples from two noise layers that
    // scroll downwind and cross-fade (flow-map style) so they never stretch or jump.
    var slope = vec2<f32>(0.0, 0.0);
    slope = slope + wave_slope(p, wind, 1.9 * scale, amp, hour_locked(0.21), t);
    slope = slope + wave_slope(p, normalize(wind + side * 0.6), 3.1 * scale, amp * 0.6, hour_locked(0.29), t);
    slope = slope + wave_slope(p, normalize(wind - side * 0.8), 4.7 * scale, amp * 0.45, hour_locked(0.37), t);
    slope = slope + wave_slope(p, normalize(side - wind * 0.3), 7.3 * scale, amp * 0.25, hour_locked(0.53), t);
    let ph0 = fract(t / WATER_FLOW_PERIOD_S);
    let ph1 = fract(t / WATER_FLOW_PERIOD_S + 0.5);
    let blend = abs(ph0 - 0.5) * 2.0;
    let drift = (0.6 + 1.4 * strength) * WATER_FLOW_PERIOD_S * 0.25;
    let kn = 2.3 * scale;
    let q0 = (p - wind * ph0 * drift) * kn;
    let q1 = (p - wind * ph1 * drift) * kn + vec2<f32>(0.37, 0.71) * 17.0;
    let fine = mix(noise_grad(q0), noise_grad(q1), blend) * kn;
    slope = slope + fine * (0.004 + 0.010 * strength) * calm / scale;
    let n = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));

    // Shallow fords show a sandy, muddy bed; deep channels go dark slate.
    // M86: the light that comes back up from the bed loses its red first, so a bank goes
    // from sand through olive into the channel's own colour as it drops away.
    let depth_m = depth01 * WATER_DEEP_M;
    let d = smoothstep(0.0, 1.0, depth01);
    let through = exp(-vec3<f32>(WATER_ABSORB_R, WATER_ABSORB_G, WATER_ABSORB_B) * depth_m);
    var col = mix(vec4<f32>(water.shallow.rgb * through, water.shallow.a), water.deep, d);
    col = vec4<f32>(col.rgb * mix(1.0, 1.12, ford), col.a * mix(1.0, 0.85, ford));
    // Fresnel: at grazing angles the surface reflects the sky and hides the bed.
    let v = normalize(view.world_position - in.world_position.xyz);
    let ndv = clamp(dot(n, v), 0.0, 1.0);
    let fres = WATER_F0 + (1.0 - WATER_F0) * pow(1.0 - ndv, 5.0);

    // M82: the water's edge is a soft wash, not a band of foam. A faint, broken lightening
    // sits where the water is a few centimetres deep and is gone by WATER_FOAM_REACH_M.
    // It follows the depth of the bed under the sheet alone (terrain.rs
    // `water_foam_strength`): the old band also followed the outline of the sheet's 2 m
    // flood cells, which drew a thick white staircase round every bank and all over a
    // shallow ford.
    let lace = mix(
        crater_value_noise((p - wind * ph0 * drift) * 1.6),
        crater_value_noise((p - wind * ph1 * drift) * 1.6 + vec2<f32>(3.1, 7.7)),
        blend,
    );
    let wash = smoothstep(0.0, WATER_FOAM_PEAK_M, depth_m) * (1.0 - smoothstep(WATER_FOAM_PEAK_M, WATER_FOAM_REACH_M, depth_m));
    let foam = water.foam.a * WATER_FOAM_STRENGTH * wash * mix(0.5, 1.0, lace);
    col = vec4<f32>(mix(col.rgb, water.foam.rgb, foam), max(col.a, foam));
    // M86: what the sheet hides of the bed: its own body, and what it mirrors instead.
    let body = clamp(col.a, 0.0, 1.0);
    let cover = clamp(1.0 - (1.0 - body) * (1.0 - fres), 1e-3, 1.0);

    // Ripples finer than a pixel would sparkle at random; they widen the glint instead.
    let unseen = length(fwidth(n.xz));
    let water_rough = min(sqrt(WATER_ROUGHNESS * WATER_ROUGHNESS + 0.25 * unseen * unseen), 0.4);

    // Lit as a body weighted by its own share, under reflections at full strength.
    pbr_input.material.base_color = vec4<f32>(col.rgb * body, cover);
    pbr_input.material.perceptual_roughness = mix(water_rough, 0.55, foam);
    pbr_input.material.reflectance = vec3<f32>(sqrt(WATER_F0 / 0.16));
    pbr_input.material.metallic = 0.0;
    pbr_input.N = n;
    // The sheet is no part of the prepass: the occlusion here is the river bed's.
    pbr_input.diffuse_occlusion = vec3<f32>(1.0, 1.0, 1.0);
    pbr_input.specular_occlusion = 1.0;
    pbr_input.material.base_color =
        alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, pbr_input.material.base_color);

    var out: FragmentOutput;
    if ((pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u) {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
    // The blend multiplies by alpha again, so it is divided out here: what is left on
    // screen is the body by its share plus the whole reflection. The sheet meets the wet
    // bank without a seam: clear at the waterline.
    out.color = vec4<f32>(out.color.rgb / cover, cover * edge_fade);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}

// ---------------------------------------------------------------------------
// Terrain (terrain.rs `Coh2TerrainMaterial`).
// ---------------------------------------------------------------------------

struct Coh2TerrainGpuParams {
    layer_count: u32,
    world_w: f32,
    world_h: f32,
    pad: f32,
    layer_params: array<vec4<f32>, 16>,
    layer_scale_v: array<vec4<f32>, 4>,
    // xy: world xz of the wetness mask's corner, zw: 1 / its size in metres
    // (zero when the map has no water).
    wet_rect: vec4<f32>,
    // x: 1 on a winter map (bright colourless ground counts as snow), y: retail
    // `terrain_wetness` 0..1, zw: reserved.
    surface: vec4<f32>,
}

@if(!COH2_WATER)
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> terrain: Coh2TerrainGpuParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var dif_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var dif_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var nrm_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var nrm_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var spc_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var spc_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var weight_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var weight_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(109) var wet_mask: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(110) var wet_sampler: sampler;

// seated.rs `SeatedGpuParams`: world xz of each map's corner and 1 / its size in metres
// (a size of zero: nothing is painted here).
struct SeatedGpuParams {
    relief_rect: vec4<f32>,
    paint_rect: vec4<f32>,
}
@if(COH2_SEATED)
@group(constants::MATERIAL_BIND_GROUP) @binding(111) var<uniform> seated: SeatedGpuParams;
// The terrain mesh's own vertex shade, a texel a vertex: relief / SEATED_RELIEF_SPAN in
// red, the trampled share in green.
@if(COH2_SEATED)
@group(constants::MATERIAL_BIND_GROUP) @binding(112) var relief_map: texture_2d<f32>;
// What lies on the ground (stamps, roads, decals), colour premultiplied by its cover.
@if(COH2_SEATED)
@group(constants::MATERIAL_BIND_GROUP) @binding(113) var paint_map: texture_2d<f32>;
@if(COH2_SEATED)
@group(constants::MATERIAL_BIND_GROUP) @binding(114) var paint_sampler: sampler;
// seated.rs RELIEF_SPAN; terrain.rs OVERLAY_ROUGHNESS and OVERLAY_REFLECTANCE.
const SEATED_RELIEF_SPAN: f32 = 1.25;
const SEATED_PAINT_ROUGHNESS: f32 = 0.9;
const SEATED_PAINT_REFLECTANCE: f32 = 0.4;

// Layer flag bits (terrain.rs LAYER_FLAG_*): 1 nrm, 2 spc, 4 gls, then the layer's
// surface kind.
const LAYER_FLAG_GLS: u32 = 4u;
const LAYER_FLAG_SNOW: u32 = 8u;
const LAYER_FLAG_MUD: u32 = 16u;
// terrain.rs CRATER_SCORCH_DARKEN.
const CRATER_SCORCH_DARKEN: f32 = 0.55;
// terrain.rs SNOW_* / CRATER_* / WET_* (unit tests keep the two in step).
const SNOW_LUMA_MIN: f32 = 0.4;
const SNOW_CHROMA_MAX: f32 = 0.16;
const SNOW_MELT_SCORCH: f32 = 0.1;
const SNOW_MELT_ROUGHNESS: f32 = 0.5;
const CRATER_STRATA_PER_M: f32 = 2.6;
const WET_GROUND_DARKEN: f32 = 0.45;
const WET_GROUND_ROUGHNESS: f32 = 0.4;
// terrain.rs WET_FILM_* / MUD_SHEEN_* / SNOW_CRUST_* / SNOW_TRODDEN_* (Milestone 86).
const WET_FILM_START: f32 = 0.72;
const WET_FILM_ROUGHNESS: f32 = 0.26;
const WET_FILM_FLATTEN: f32 = 0.55;
const MUD_SHEEN_ROUGHNESS: f32 = 0.55;
const MUD_SHEEN_MIX: f32 = 0.6;
const MUD_SHEEN_DARKEN: f32 = 0.14;
const SNOW_CRUST_ROUGHNESS: f32 = 0.56;
const SNOW_CRUST_MIX: f32 = 0.6;
const SNOW_TRODDEN_ROUGHNESS: f32 = 0.6;
// terrain.rs WARTIME_* / MACRO_* / MICRO_* / SLOPE_DIRT_* / TRAMPLE_* (Milestone 51b).
const WARTIME_GREEN_DESAT: f32 = 0.28;
const WARTIME_OLIVE_R: f32 = 1.05;
const WARTIME_OLIVE_B: f32 = 0.95;
const MACRO_NEAR_M: f32 = 18.0;
const MACRO_FAR_M: f32 = 55.0;
const MACRO_ALBEDO_AMP: f32 = 0.12;
const MACRO_ROUGH_AMP: f32 = 0.12;
const MACRO_WORN_MIX: f32 = 0.22;
const MICRO_GRAIN_M: f32 = 0.4;
const MICRO_NORMAL_STRENGTH: f32 = 0.10;
const MICRO_ALBEDO_AMP: f32 = 0.05;
const MICRO_ROUGH_AMP: f32 = 0.05;
const SLOPE_DIRT_START: f32 = 0.06;
const SLOPE_DIRT_FULL: f32 = 0.25;
const SLOPE_DIRT_MIX: f32 = 0.35;
const TRAMPLE_CHANNEL_SPAN: f32 = 0.5;
const TRAMPLE_MIX: f32 = 0.55;
// terrain.rs TERRAIN_LAYER_MIN_WEIGHT (Milestone 82): lighter layers are not sampled.
const LAYER_MIN_WEIGHT: f32 = 0.004;

// How much a linear ground colour reads as snow: bright and nearly colourless.
fn snow_tint(c: vec3<f32>) -> f32 {
    let hi = max(c.r, max(c.g, c.b));
    let lo = min(c.r, min(c.g, c.b));
    let chroma = (hi - lo) / max(hi, 1e-3);
    return smoothstep(SNOW_LUMA_MIN - 0.08, SNOW_LUMA_MIN + 0.08, luma(c))
        * (1.0 - smoothstep(SNOW_CHROMA_MAX, SNOW_CHROMA_MAX * 2.0, chroma));
}

fn layer_scale_v_at(layer: u32) -> f32 {
    let v = terrain.layer_scale_v[layer / 4u];
    let c = layer % 4u;
    if (c == 0u) {
        return v.x;
    } else if (c == 1u) {
        return v.y;
    } else if (c == 2u) {
        return v.z;
    }
    return v.w;
}

// Returns the rotated tangent-space normal, NOT renormalized: its length
// (texture filtering times the mip chain's stored length in alpha) is the
// Toksvig term that widens roughness where the bump averages out.
fn unpack_rotated_ts_normal(texel: vec4<f32>, cos_r: f32, sin_r: f32) -> vec3<f32> {
    var n = texel.rgb * 2.0 - vec3<f32>(1.0);
    let len = length(n);
    if (len > 1e-4) {
        n = n * (clamp(texel.a, 0.0, 1.0) * min(len, 1.0) / len);
    } else {
        n = vec3<f32>(0.0, 0.0, 1.0);
    }
    // u = (wx * cos - wz * sin) * su  => +U direction in world XZ is (cos, -sin)
    // v = (wx * sin + wz * cos) * sv  => +V direction in world XZ is (sin,  cos)
    let rot_x = n.x * cos_r + n.y * sin_r;
    let rot_z = -n.x * sin_r + n.y * cos_r;
    // (rot_x, rot_z) are along retail's (x, z_relic); apply_tangent_normal maps the
    // second onto world -Z.
    // Retail `_nrm` tiles already tilt 13-18 degrees at the median; they are
    // used at their authored strength (no horizontal gain).
    return vec3<f32>(rot_x, rot_z, n.z);
}

// Rotate a tangent-space normal's xy from a rotated uv frame into its parent frame
// (the same mapping unpack_rotated_ts_normal applies to a layer).
fn rotate_ts(n: vec3<f32>, cos_r: f32, sin_r: f32) -> vec3<f32> {
    return vec3<f32>(n.x * cos_r + n.y * sin_r, -n.x * sin_r + n.y * cos_r, n.z);
}

// Crater grit: two octaves of value noise over world xz (~0.37 m and ~0.15 m cells).
fn crater_grit(p: vec2<f32>) -> f32 {
    return crater_value_noise(p * 2.7) * 0.65 + crater_value_noise(p * 6.9 + vec2<f32>(17.0, 5.0)) * 0.35;
}

// ---- Milestone 51b: wartime ground (terrain.rs mirrors these for its tests) ----

// 0 for olive, brown, grey and snow; 1 once green clearly leads red and blue (lime).
fn green_cast(c: vec3<f32>) -> f32 {
    let hi = max(c.r, max(c.g, c.b));
    let lead = (c.g - max(c.r, c.b)) / max(hi, 1e-3);
    return smoothstep(0.02, 0.12, lead);
}

// Cheerful pasture green -> muted wartime olive, at constant luma.
fn wartime_ground_grade(c: vec3<f32>) -> vec3<f32> {
    let g = green_cast(c);
    if (g <= 0.0) {
        return c;
    }
    let l = luma(c);
    let d = mix(c, vec3<f32>(l, l, l), WARTIME_GREEN_DESAT * g);
    let warm = d * vec3<f32>(WARTIME_OLIVE_R, 1.0, WARTIME_OLIVE_B);
    let olive = warm * (luma(d) / max(luma(warm), 1e-6));
    return mix(d, olive, g);
}

fn macro_fbm(p: vec2<f32>) -> f32 {
    return crater_value_noise(p) * 0.5
        + crater_value_noise(p * 2.03 + vec2<f32>(5.2, 1.3)) * 0.3
        + crater_value_noise(p * 4.11 + vec2<f32>(-3.7, 9.1)) * 0.2;
}

// Signed -1..1 weathering over world xz: below 0 a damp hollow, above 0 dry, worn earth.
fn macro_weathering(p: vec2<f32>) -> f32 {
    let near = macro_fbm(p / MACRO_NEAR_M) - 0.5;
    let far = macro_fbm(p / MACRO_FAR_M + vec2<f32>(13.1, 7.7)) - 0.5;
    return clamp((near * 0.55 + far * 0.45) * 3.2, -1.0, 1.0);
}

// The same patches with their first octave alone.
fn plain_weathering(p: vec2<f32>) -> f32 {
    let near = crater_value_noise(p / MACRO_NEAR_M) - 0.5;
    let far = crater_value_noise(p / MACRO_FAR_M + vec2<f32>(13.1, 7.7)) - 0.5;
    return clamp((near * 0.55 + far * 0.45) * 2.2, -1.0, 1.0);
}

// 0..1 micro relief (two octaves; p in grain cells).
fn micro_height(p: vec2<f32>) -> f32 {
    return crater_value_noise(p) * 0.6 + crater_value_noise(p * 2.37 + vec2<f32>(11.0, 3.0)) * 0.4;
}

// Dusty, trampled earth with the ground's own brightness.
fn worn_earth(c: vec3<f32>) -> vec3<f32> {
    let l = luma(c);
    return vec3<f32>(l, l, l) * vec3<f32>(1.10, 0.98, 0.80);
}

// Detail-layer frequency and rotation (cos/sin of 37 degrees).
const DETAIL_SCALE: f32 = 3.71;
const DETAIL_COS: f32 = 0.79864;
const DETAIL_SIN: f32 = 0.60181;

// 1 while a detail tile spans many pixels, 0 once it is small enough to tile
// visibly or alias. `fp` is detail tiles per pixel.
fn detail_fade(fp: f32) -> f32 {
    return 1.0 - smoothstep(1.0 / 160.0, 1.0 / 40.0, fp);
}

fn spc_luma(spc: vec4<f32>) -> f32 {
    return clamp(dot(spc.rgb, vec3<f32>(0.299, 0.587, 0.114)), 0.0, 1.0);
}

fn roughness_from_spc(spc: vec4<f32>, flags: u32) -> f32 {
    // Retail terrain `_spc` is Blinn-Phong specular INTENSITY, not gloss (Langres
    // grass/dirt median 0.19-0.31). Dry dirt, mud and grass stay matte (0.88-0.92);
    // only bright wet streaks drop toward 0.70.
    // M86: a curve, not a line: the matte half stays put and the streaks stand out of it.
    let s = spc_luma(spc);
    var rough = clamp(0.97 - s * (0.20 + 0.18 * s), 0.68, 0.97);
    // Retail terrain `_gls` encodes matte=1.0 (dry dirt=255) and wet=0.45 (slush=117).
    // Guard against all-zero placeholder gloss maps.
    if ((flags & LAYER_FLAG_GLS) != 0u && spc.a > 0.02) {
        rough = clamp(rough * mix(0.55, 1.0, spc.a), 0.42, 0.97);
    }
    return rough;
}

fn reflectance_from_spc(spc: vec4<f32>) -> f32 {
    // Specular intensity drives F0 (0.16 * r^2): dry soil ~0.03, wet streaks ~0.06.
    return clamp(0.30 + spc_luma(spc) * 0.55, 0.30, 0.60);
}

// Toksvig: a filtered tangent normal shorter than 1 means the bumps under this
// pixel point many ways; widen GGX alpha so distant grit stops sparkling.
fn toksvig_roughness(rough: f32, normal_len: f32) -> f32 {
    let len = clamp(normal_len, 0.05, 1.0);
    let variance = (1.0 - len) / len;
    let alpha = rough * rough;
    let widened = sqrt(alpha * alpha + variance);
    return clamp(sqrt(widened), rough, 0.97);
}

fn tile_uv_vec(pos: vec2<f32>, params: vec4<f32>, scale_v: f32) -> vec2<f32> {
    let rotated = vec2<f32>(
        pos.x * params.y - pos.y * params.z,
        pos.x * params.z + pos.y * params.y,
    );
    return vec2<f32>(rotated.x * params.x, rotated.y * scale_v);
}

fn apply_tangent_normal(geo: vec3<f32>, tangent_normal: vec3<f32>) -> vec3<f32> {
    var tangent = vec3<f32>(1.0, 0.0, 0.0);
    tangent = tangent - geo * dot(geo, tangent);
    if (dot(tangent, tangent) < 1e-8) {
        tangent = vec3<f32>(0.0, 0.0, 1.0);
    }
    tangent = normalize(tangent);
    // Tile V runs along retail z = world -Z (see the header): cross(+Y, +X) = -Z.
    let bitangent = normalize(cross(geo, tangent));
    return normalize(tangent * tangent_normal.x + bitangent * tangent_normal.y + geo * tangent_normal.z);
}

// What the layers of the full ground add up to.
struct LayerSum {
    albedo: vec3<f32>,
    tangent: vec3<f32>,
    rough: f32,
    refl: f32,
    snow: f32,
    mud: f32,
    // Weight of the layers that were sampled; the blend is normalized by it, so a
    // skipped trace of a layer neither darkens nor tints the ground.
    used_w: f32,
    best_w: f32,
    best_i: u32,
}

// M82: a layer under LAYER_MIN_WEIGHT is invisible in the blend but cost three anisotropic
// fetches (albedo, normal, specular); the caller skips it outright.
@if(!COH2_WATER && !POZ2_PLAIN)
fn add_layer(sum: ptr<function, LayerSum>, i: u32, weight: f32, wpos: vec2<f32>, dpos_dx: vec2<f32>, dpos_dy: vec2<f32>) {
    let params = terrain.layer_params[i];
    let sv = layer_scale_v_at(i);
    let uv = tile_uv_vec(wpos, params, sv);
    let duv_dx = tile_uv_vec(dpos_dx, params, sv);
    let duv_dy = tile_uv_vec(dpos_dy, params, sv);
    let flags = u32(params.w + 0.5);
    let layer_index = i32(i);
    let dif = textureSampleGrad(dif_array, dif_sampler, uv, layer_index, duv_dx, duv_dy).rgb;
    let nrm = unpack_rotated_ts_normal(
        textureSampleGrad(nrm_array, nrm_sampler, uv, layer_index, duv_dx, duv_dy),
        params.y,
        params.z,
    );
    let spc = textureSampleGrad(spc_array, spc_sampler, uv, layer_index, duv_dx, duv_dy);
    (*sum).used_w = (*sum).used_w + weight;
    (*sum).albedo = (*sum).albedo + dif * weight;
    (*sum).tangent = (*sum).tangent + nrm * weight;
    (*sum).rough = (*sum).rough + roughness_from_spc(spc, flags) * weight;
    (*sum).refl = (*sum).refl + reflectance_from_spc(spc) * weight;
    if ((flags & LAYER_FLAG_SNOW) != 0u) {
        (*sum).snow = (*sum).snow + weight;
    }
    if ((flags & LAYER_FLAG_MUD) != 0u) {
        (*sum).mud = (*sum).mud + weight;
    }
    // Of two as strong, the one with the lower number; the lowest comes last.
    if (weight > (*sum).best_w || (i == 0u && weight == (*sum).best_w)) {
        (*sum).best_w = weight;
        (*sum).best_i = i;
    }
}

// `best` holds the weight and number of the strongest layer so far, then of the second.
fn keep_strongest(best: vec4<f32>, weight: f32, layer: u32) -> vec4<f32> {
    if (weight > best.x) {
        return vec4<f32>(weight, f32(layer), best.xy);
    }
    if (weight > best.z) {
        return vec4<f32>(best.xy, weight, f32(layer));
    }
    return best;
}

@if(!COH2_WATER)
@fragment
fn fragment(
    in: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    @if(POZ2_PLAIN && !COH2_SEATED)
    var pbr_input = pbr_input_from_vertex_output(in, is_front, false);
    @if(POZ2_PLAIN && !COH2_SEATED) {
        pbr_input.material.flags = STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT;
    }
    @if(!POZ2_PLAIN || COH2_SEATED)
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    @if(COH2_SEATED)
    let own = pbr_input;
    @if(COH2_SEATED)
    let own_share = clamp(in.uv_b.x, 0.0, 1.0);

    let world_w = max(terrain.world_w, 1e-3);
    let world_h = max(terrain.world_h, 1e-3);
    let mask_uv = vec2<f32>(
        in.world_position.x / world_w + 0.5,
        in.world_position.z / world_h + 0.5,
    );
    let layer_count = min(terrain.layer_count, 16u);
    // Tile coordinates on retail's un-mirrored axis (x, z_relic = -z).
    let wpos = vec2<f32>(in.world_position.x, -in.world_position.z);
    // Uniform-flow derivatives so textureSampleGrad works with full anisotropic mipmapping
    // inside per-layer weight branches.
    let dpos_dx = dpdx(wpos);
    let dpos_dy = dpdy(wpos);

    var albedo = vec3<f32>(0.35, 0.32, 0.22);
    var tangent_n = vec3<f32>(0.0, 0.0, 1.0);
    var rough = 0.92;
    var reflectance = 0.40;
    var normal_len = 1.0;
    var snow_layers = 0.0;
    var mud_layers = 0.0;
@if(POZ2_PLAIN) {
    var best = vec4<f32>(0.0);
    var overlays = 0.0;
    for (var s: u32 = 0u; s < (layer_count + 2u) / 4u; s = s + 1u) {
        let packed = textureSampleLevel(weight_array, weight_sampler, mask_uv, i32(s), 0.0);
        best = keep_strongest(best, packed.x, s * 4u + 1u);
        best = keep_strongest(best, packed.y, s * 4u + 2u);
        best = keep_strongest(best, packed.z, s * 4u + 3u);
        best = keep_strongest(best, packed.w, s * 4u + 4u);
        overlays = overlays + dot(packed, vec4<f32>(1.0));
    }
    best = keep_strongest(best, max(0.0, 1.0 - overlays), 0u);
    if (layer_count > 0u && best.x > 0.0) {
        let texels = f32(textureDimensions(dif_array).x);
        var share = 1.0;
        for (var k: u32 = 0u; k < 2u; k = k + 1u) {
            let i = min(u32(best.y + 0.5), layer_count - 1u);
            let params = terrain.layer_params[i];
            let sv = layer_scale_v_at(i);
            let uv = tile_uv_vec(wpos, params, sv);
            // The level of the mip chain, once for all: a gradient for each fetch costs a slow
            // card more than the fetch.
            let along = tile_uv_vec(dpos_dx, params, sv);
            let across = tile_uv_vec(dpos_dy, params, sv);
            let level = 0.5 * log2(max(max(dot(along, along), dot(across, across)) * texels * texels * 0.6, 1.0));
            let flags = u32(params.w + 0.5);
            let color = textureSampleLevel(dif_array, dif_sampler, uv, i32(i), level).rgb;
            let snow_here = f32((flags & LAYER_FLAG_SNOW) != 0u);
            let mud_here = f32((flags & LAYER_FLAG_MUD) != 0u);
            if (k == 0u) {
                albedo = color;
                snow_layers = snow_here;
                mud_layers = mud_here;
                let bumps = unpack_rotated_ts_normal(
                    textureSampleLevel(nrm_array, nrm_sampler, uv, i32(i), level),
                    params.y,
                    params.z,
                );
                tangent_n = normalize(bumps + vec3<f32>(0.0, 0.0, 1e-3));
                share = best.z / max(best.x + best.z, 1e-4);
                if (share < 0.06) {
                    break;
                }
                best = best.zwxy;
            } else {
                albedo = mix(albedo, color, share);
                snow_layers = mix(snow_layers, snow_here, share);
                mud_layers = mix(mud_layers, mud_here, share);
            }
        }
    }
}
@if(!POZ2_PLAIN) {
    // M82: the overlay weights are packed four layers to a slice, so each slice is
    // fetched once (at most four fetches a pixel; it was one per layer, up to fifteen).
    // The layers are taken as their weights come: an array of them, read by a number that is
    // only known on the card, goes through its memory for every pixel.
    var sum: LayerSum;
    sum.best_w = -1.0;
    var overlay_sum = 0.0;
    let weight_slices = (layer_count + 2u) / 4u;
    for (var s: u32 = 0u; s < weight_slices; s = s + 1u) {
        let packed = textureSampleLevel(weight_array, weight_sampler, mask_uv, i32(s), 0.0);
        let first = s * 4u + 1u;
        let real = vec4<f32>(vec4<u32>(first, first + 1u, first + 2u, first + 3u) < vec4<u32>(layer_count));
        let w = packed * real;
        overlay_sum = overlay_sum + dot(w, vec4<f32>(1.0));
        if (w.x > LAYER_MIN_WEIGHT) { add_layer(&sum, first, w.x, wpos, dpos_dx, dpos_dy); }
        if (w.y > LAYER_MIN_WEIGHT) { add_layer(&sum, first + 1u, w.y, wpos, dpos_dx, dpos_dy); }
        if (w.z > LAYER_MIN_WEIGHT) { add_layer(&sum, first + 2u, w.z, wpos, dpos_dx, dpos_dy); }
        if (w.w > LAYER_MIN_WEIGHT) { add_layer(&sum, first + 3u, w.w, wpos, dpos_dx, dpos_dy); }
    }
    let base_w = max(0.0, 1.0 - overlay_sum);
    if (layer_count > 0u && base_w > LAYER_MIN_WEIGHT) {
        add_layer(&sum, 0u, base_w, wpos, dpos_dx, dpos_dy);
    }

    if (layer_count > 0u) {
        let total_w = max(sum.used_w, 1e-4);
        snow_layers = sum.snow / total_w;
        mud_layers = sum.mud / total_w;
        albedo = sum.albedo / total_w;
        let blended = sum.tangent / total_w;
        let t_len = length(blended);
        if (t_len > 1e-4) {
            tangent_n = blended / t_len;
            normal_len = t_len;
        }
        rough = sum.rough / total_w;
        reflectance = sum.refl / total_w;

        // Close-up detail from the dominant layer (see the header).
        let best_i = sum.best_i;
        let params = terrain.layer_params[best_i];
        let sv = layer_scale_v_at(best_i);
        let rot = mat2x2<f32>(DETAIL_COS, DETAIL_SIN, -DETAIL_SIN, DETAIL_COS);
        let d_uv = rot * tile_uv_vec(wpos, params, sv) * DETAIL_SCALE;
        let d_dx = rot * tile_uv_vec(dpos_dx, params, sv) * DETAIL_SCALE;
        let d_dy = rot * tile_uv_vec(dpos_dy, params, sv) * DETAIL_SCALE;
        let fade = detail_fade(max(length(d_dx), length(d_dy)));
        if (fade > 0.0) {
            let li = i32(best_i);
            let d_dif = textureSampleGrad(dif_array, dif_sampler, d_uv, li, d_dx, d_dy).rgb;
            let top = f32(textureNumLevels(dif_array) - 1u);
            let avg = textureSampleLevel(dif_array, dif_sampler, vec2<f32>(0.5), li, top).rgb;
            let grain = clamp(luma(d_dif) / max(luma(avg), 1e-3), 0.7, 1.35);
            albedo = albedo * mix(1.0, grain, 0.30 * fade);
            let d_tex = textureSampleGrad(nrm_array, nrm_sampler, d_uv, li, d_dx, d_dy);
            let d_n = rotate_ts(
                vec3<f32>(d_tex.rg * 2.0 - vec2<f32>(1.0), 1.0),
                DETAIL_COS,
                DETAIL_SIN,
            );
            let d_layer = rotate_ts(d_n, params.y, params.z);
            tangent_n = normalize(tangent_n + vec3<f32>(d_layer.xy * (0.40 * fade), 0.0));
        }
    }
}

    // Wartime palette: lime pasture greens settle to muted olive (soil, snow untouched).
    albedo = wartime_ground_grade(albedo);

    // Snow cover: snow-flagged layers, or (winter maps only) bright colourless ground.
    let snow = clamp(max(snow_layers, snow_tint(albedo) * terrain.surface.x), 0.0, 1.0);

    // Macro weathering: damp, darker, smoother hollows and dry, worn, rougher patches
    // at ~18 m and ~55 m, damped on snow so a snowfield stays one clean sheet.
    @if(POZ2_PLAIN)
    let weather = plain_weathering(wpos) * (1.0 - 0.6 * snow);
    @if(!POZ2_PLAIN)
    let weather = macro_weathering(wpos) * (1.0 - 0.6 * snow);
    // M86: 1 in the damp hollows of that pattern, 0 on its dry crests.
    let hollow = 1.0 - smoothstep(-0.5, 0.35, weather / (1.0 - 0.6 * snow));
    albedo = albedo * (1.0 + MACRO_ALBEDO_AMP * weather);
    rough = rough + MACRO_ROUGH_AMP * weather;
    albedo = mix(albedo, worn_earth(albedo), MACRO_WORN_MIX * smoothstep(0.25, 0.85, weather) * (1.0 - snow));

    // M86: mud stays wet where water gathers, darker and with a sheen, beside matte dry
    // crests; wind packs snow there into a crust that catches the sun.
    let sheen = mud_layers * hollow * (1.0 - snow);
    albedo = albedo * (1.0 - MUD_SHEEN_DARKEN * sheen);
    rough = mix(rough, MUD_SHEEN_ROUGHNESS, MUD_SHEEN_MIX * sheen);
    reflectance = mix(reflectance, 0.48, 0.5 * sheen);
    let crust = snow * hollow;
    rough = mix(rough, SNOW_CRUST_ROUGHNESS, SNOW_CRUST_MIX * crust);
    reflectance = mix(reflectance, 0.46, 0.5 * crust);

@if(!POZ2_PLAIN) {
    // Micro grit at ~0.4 m: tactile close up, gone before it can shimmer.
    let grain_fp = max(length(dpos_dx), length(dpos_dy)) / MICRO_GRAIN_M;
    let grain_fade = 1.0 - smoothstep(0.12, 0.45, grain_fp);
    if (grain_fade > 0.0) {
        let mp = wpos / MICRO_GRAIN_M;
        let h = micro_height(mp);
        let e = 0.25;
        let gx = (micro_height(mp + vec2<f32>(e, 0.0)) - h) / e;
        let gy = (micro_height(mp + vec2<f32>(0.0, e)) - h) / e;
        tangent_n = normalize(tangent_n + vec3<f32>(-gx, -gy, 0.0) * (MICRO_NORMAL_STRENGTH * grain_fade));
        let signed_h = (h - 0.5) * 2.0 * grain_fade;
        albedo = albedo * (1.0 + MICRO_ALBEDO_AMP * signed_h);
        rough = rough + MICRO_ROUGH_AMP * signed_h;
    }
}

    let geo = normalize(pbr_input.world_normal);
    // Shading-only macro relief. Stored vertex normals stay the true
    // heightfield gradient (an 8° berm is still 8° in the silhouette).
    // Scaling xz by 1.65 turns that berm into about 13° in the light, so a
    // high sun separates the two faces of a hill, a ditch, and a riverbank.
    // Tile normals are applied after this and are not gained.
    // A bank of earth is lit by its real shape.
    @if(COH2_SEATED)
    let macro_geo = geo;
    @else
    let macro_geo = normalize(vec3<f32>(geo.x * 1.65, geo.y, geo.z * 1.65));
    // Vertex color is the heightfield concavity shade plus a small crest lift.
    // The standard material would have multiplied it in; this shader replaces
    // base_color, so apply it here or trenches stay as bright as the hilltops.
    var relief = 1.0;
    var scorch = 0.0;
    var trample = 0.0;
    @if(COH2_SEATED) {
        let relief_uv = (in.world_position.xz - seated.relief_rect.xy) * seated.relief_rect.zw;
        let ground_shade = textureSampleLevel(relief_map, paint_sampler, relief_uv, 0.0);
        relief = clamp(ground_shade.r * SEATED_RELIEF_SPAN, 0.45, 1.05);
        trample = ground_shade.g;
    }
    @elif(VERTEX_COLORS) {
        // The crater burn also darkens rgb; take relief from the brightest channel and
        // undo the burn's share so a crater floor is not counted as a deep trench too.
        scorch = clamp(1.0 - in.color.a, 0.0, 1.0);
        let peak = max(in.color.r, max(in.color.g, in.color.b));
        // The dig's burn (terrain.rs CRATER_SCORCH_DARKEN) is divided back out; a deep
        // pit's baked bowl occlusion stays in relief on purpose.
        relief = clamp(peak / max(1.0 - 0.55 * scorch, 0.2), 0.45, 1.05);
        // Prop contact grounding (terrain.rs `encode_contact_shade`): blue sits below the
        // peak by TRAMPLE_CHANNEL_SPAN x the trampled share.
        trample = clamp((1.0 - in.color.b / max(peak, 1e-3)) / TRAMPLE_CHANNEL_SPAN, 0.0, 1.0);
    }
    // Slope dirt: steep banks shed their grass and snow and show bare, darker earth. The
    // foot of a structure keeps the colour of the ground it stands on, however steep it is.
    @if(COH2_SEATED)
    let slope_dirt = 0.0;
    @else
    let slope_dirt = smoothstep(SLOPE_DIRT_START, SLOPE_DIRT_FULL, 1.0 - geo.y) * (1.0 - 0.5 * snow);
    albedo = mix(albedo, worn_earth(albedo) * 0.82, SLOPE_DIRT_MIX * slope_dirt);
    // Trampled ground at the foot of hedges and trees and along roads: churned dark
    // earth (grey slush on snow), a little damper.
    if (trample > 0.001) {
        let l = luma(albedo);
        let churned = mix(worn_earth(albedo) * vec3<f32>(1.04, 0.98, 0.92) * 0.78, vec3<f32>(l, l, l) * vec3<f32>(0.70, 0.71, 0.74), snow);
        albedo = mix(albedo, churned, TRAMPLE_MIX * trample);
        rough = mix(rough - 0.06 * trample, SNOW_TRODDEN_ROUGHNESS, 0.7 * trample * snow);
    }
    // Albedo is linear here (sRGB texture). No contrast pivot: one around 0.5
    // in linear space crushed typical ground (linear ~0.06) to a third and
    // clipped the darkest grass to black, leaving specular to dominate.
    albedo = albedo * relief;
    if (scorch > 0.001) {
        // Raw dirt at the rim, churned wet mud where the halo and streaks thicken, and
        // a crisp charcoal blast decal in the bowl: the vertex-interpolated scorch is
        // sharpened around 0.62 (jittered by grit) so the decal has a hard edge.
        let g = crater_grit(in.world_position.xz);
        let dirt = vec3<f32>(0.095, 0.062, 0.036);
        let mud = vec3<f32>(0.052, 0.036, 0.023);
        let ash = vec3<f32>(0.011, 0.010, 0.009);
        let char_core = smoothstep(0.55, 0.70, scorch + (g - 0.5) * 0.14);
        let soil = mix(dirt, mud, smoothstep(0.12, 0.50, scorch));
        // Only a hint of the ground's own grain survives, so grass and snow stop glowing.
        let grain = clamp(luma(albedo) / 0.08, 0.85, 1.15);
        var burnt = mix(soil, ash, char_core) * (0.72 + 0.56 * g) * grain;
        // Deep pits: the dig bakes bowl occlusion into relief, so a low relief under a
        // strong burn is a deep hole. Its steep walls are cut subsoil, banded clay and
        // loam strata at fixed heights (jittered by grit).
        let pit = clamp((0.92 - relief) / 0.42, 0.0, 1.0) * smoothstep(0.30, 0.70, scorch);
        let wall = smoothstep(0.12, 0.40, 1.0 - geo.y) * smoothstep(0.20, 0.55, scorch);
        let strata_t = fract(in.world_position.y * CRATER_STRATA_PER_M + (g - 0.5) * 0.45);
        let clay_band = smoothstep(0.30, 0.42, strata_t) * (1.0 - smoothstep(0.70, 0.82, strata_t));
        let strata = mix(vec3<f32>(0.050, 0.035, 0.024), vec3<f32>(0.120, 0.068, 0.036), clay_band) * (0.80 + 0.40 * g);
        burnt = mix(burnt, strata, wall * (1.0 - 0.7 * char_core));
        // Bowl ambient occlusion: the burn replaces the ground colour, so carry the
        // relief shade (concavity plus the pit's baked occlusion) over to it.
        burnt = burnt * mix(1.0, relief, 0.9);
        // Crisp but broken perimeter: the edge of the burn follows the scorch falloff,
        // eaten in and out by a coarse noise instead of a smooth circle.
        let edge_n = crater_value_noise(in.world_position.xz * 0.9 + vec2<f32>(3.7, 11.3));
        let cover = clamp(smoothstep(0.015, 0.20, scorch * (0.70 + 0.60 * edge_n)), 0.0, 1.0);
        // Wet mud is a little smoother than dry ash; grit roughens both, and the clods
        // of a deep pit alternate between matte and faintly glinting.
        let grit_contrast = mix(0.08, 0.22, max(pit, wall));
        var crater_rough = clamp(mix(0.84, 0.97, char_core) + (g - 0.5) * grit_contrast, 0.62, 0.99);
        var crater_refl = mix(0.30, 0.30 + 0.16 * g, max(pit, wall));
        var crater_col = burnt;
        var crater_mix = cover;
        if (snow > 0.01) {
            // Snow melts back from the blast: grey slush on the outer ring, soaked dark
            // soil nearer in, the charcoal core unchanged. Melt outruns the burn.
            let melt = smoothstep(0.0, SNOW_MELT_SCORCH, scorch * (0.75 + 0.5 * edge_n)) * snow;
            let slush = vec3<f32>(0.20, 0.205, 0.215) * (0.80 + 0.40 * g);
            let soaked = vec3<f32>(0.030, 0.023, 0.017) * (0.80 + 0.40 * g) * mix(1.0, relief, 0.9);
            let melted = mix(slush, soaked, smoothstep(0.05, 0.30, scorch));
            crater_col = mix(crater_col, mix(melted, crater_col, char_core), snow);
            crater_rough = mix(crater_rough, mix(SNOW_MELT_ROUGHNESS, crater_rough, char_core), snow);
            crater_refl = mix(crater_refl, mix(0.50, crater_refl, char_core), snow);
            crater_mix = max(cover, melt);
        }
        albedo = mix(albedo, crater_col, crater_mix);
        rough = mix(rough, crater_rough, crater_mix);
        reflectance = mix(reflectance, crater_refl, crater_mix);
    }
    // Wet ground: riverbanks and fords (mask R) darken and gloss toward the waterline,
    // the bed under the water sheet (mask G) darker still. Mud layers keep a damp
    // sheen, and a wet map pools water in mud hollows. Snow barely darkens.
    var bank = 0.0;
    var bed = 0.0;
    let wet_uv = (in.world_position.xz - terrain.wet_rect.xy) * terrain.wet_rect.zw;
    if (terrain.wet_rect.z > 0.0 && all(wet_uv >= vec2<f32>(0.0, 0.0)) && all(wet_uv <= vec2<f32>(1.0, 1.0))) {
        let w = textureSampleLevel(wet_mask, wet_sampler, wet_uv, 0.0);
        bank = w.r;
        bed = w.g;
    }
    let puddle = clamp(terrain.surface.y, 0.0, 1.0) * mud_layers * (1.0 - smoothstep(0.80, 0.97, relief));
    let wet = clamp(max(bank, puddle), 0.0, 1.0) * (1.0 - 0.6 * snow);
    albedo = albedo * (1.0 - WET_GROUND_DARKEN * wet) * (1.0 - 0.35 * bed);
    rough = mix(rough, WET_GROUND_ROUGHNESS, wet * 0.85) - 0.05 * mud_layers;
    reflectance = mix(reflectance, 0.50, wet * 0.7);
    // M86: the last couple of metres before the water stand under a film of it, which
    // fills the grain and mirrors the light.
    let film = smoothstep(WET_FILM_START, 1.0, bank) * (1.0 - 0.6 * snow);
    rough = mix(rough, WET_FILM_ROUGHNESS, 0.8 * film);
    tangent_n = normalize(vec3<f32>(tangent_n.xy * (1.0 - WET_FILM_FLATTEN * film), tangent_n.z));
    normal_len = mix(normal_len, 1.0, WET_FILM_FLATTEN * film);
    // Matte ground everywhere but wet; cavities a touch rougher. No slope gloss.
    rough = clamp(rough + (1.0 - relief) * 0.05, WET_FILM_ROUGHNESS, 0.97);
    rough = toksvig_roughness(rough, normal_len);
    // Specular occlusion: creases and trench floors see less of the sky they
    // would reflect, so they lose some F0 instead of glinting like the crests.
    reflectance = reflectance * mix(0.55, 1.0, clamp((relief - 0.45) / 0.55, 0.0, 1.0));
    pbr_input.N = apply_tangent_normal(macro_geo, tangent_n);
    var cover = 1.0;
    var metallic = 0.0;
    @if(COH2_SEATED) {
        // The yard's worn earth, its tracks and the map's own roads lie over the ground, as
        // their sheets do on the terrain beside it.
        let paint_uv = (in.world_position.xz - seated.paint_rect.xy) * seated.paint_rect.zw;
        if (seated.paint_rect.z > 0.0 && all(paint_uv >= vec2<f32>(0.0, 0.0)) && all(paint_uv <= vec2<f32>(1.0, 1.0))) {
            let duv_dx = vec2<f32>(dpos_dx.x, -dpos_dx.y) * seated.paint_rect.zw;
            let duv_dy = vec2<f32>(dpos_dy.x, -dpos_dy.y) * seated.paint_rect.zw;
            let paint = textureSampleGrad(paint_map, paint_sampler, paint_uv, duv_dx, duv_dy);
            albedo = albedo * (1.0 - paint.a) + paint.rgb * relief;
            rough = mix(rough, SEATED_PAINT_ROUGHNESS, paint.a);
            reflectance = mix(reflectance, SEATED_PAINT_REFLECTANCE, paint.a);
        }
        // Then the structure's own surface over the ground's.
        albedo = mix(albedo, own.material.base_color.rgb, own_share);
        rough = mix(rough, own.material.perceptual_roughness, own_share);
        reflectance = mix(reflectance, own.material.reflectance.x, own_share);
        metallic = own.material.metallic * own_share;
        cover = mix(1.0, own.material.base_color.a, own_share);
        pbr_input.N = normalize(mix(pbr_input.N, own.N, own_share));
        pbr_input.diffuse_occlusion = mix(vec3<f32>(1.0, 1.0, 1.0), own.diffuse_occlusion, own_share);
        // Nothing but the screen's own occlusion is in it, which is the ground's as well.
        @if(SCREEN_SPACE_AMBIENT_OCCLUSION)
        pbr_input.specular_occlusion = own.specular_occlusion;
        @else
        pbr_input.specular_occlusion = mix(1.0, own.specular_occlusion, own_share);
    }
    @if(SCREEN_SPACE_AMBIENT_OCCLUSION) {
        // The standard material worked out how much light comes back out of a crease from its own
        // white base colour. Dark earth gives back far less than that.
        let open = textureLoad(screen_space_ambient_occlusion_texture, vec2<i32>(in.position.xy - view.viewport.xy), 0i).r;
        pbr_input.diffuse_occlusion = min(pbr_input.diffuse_occlusion, ssao_multibounce(open, albedo));
    }
    pbr_input.material.base_color = vec4<f32>(albedo, cover);
    pbr_input.material.perceptual_roughness = rough;
    pbr_input.material.reflectance = vec3<f32>(reflectance);
    pbr_input.material.metallic = metallic;
    pbr_input.material.base_color =
        alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, pbr_input.material.base_color);

    var out: FragmentOutput;
    if ((pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u) {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
