// The ice of a frozen river (`ice_surface.rs`).
//
// The ice tile is laid three times, each at its own size and turned its own way, and which of
// them shows wanders over the river, so no grid of tiles is ever seen. Inside the ice lie
// pressure cracks and clouded pockets of air, a hand under the surface: they shift against it
// as the camera moves. Thin snow is blown over it in long streaks down the wind.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_bindings::{
        base_color_texture, base_color_sampler,
        metallic_roughness_texture, metallic_roughness_sampler,
        normal_map_texture, normal_map_sampler,
    },
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct IceSheetParams {
    // Metres to the tile of each layer; w is how far the wind is turned from +X.
    tiles: vec4<f32>,
    // How far each layer is turned (radians).
    turns: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> ice: IceSheetParams;

// How deep under the surface the cracks and the air lie (m).
const CRACKS_AT: f32 = 0.16;
const AIR_AT: f32 = 0.08;

fn hash2(p: vec2<f32>) -> f32 {
    var q = fract(vec3<f32>(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

fn noise2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let low = mix(hash2(i), hash2(i + vec2<f32>(1.0, 0.0)), u.x);
    let high = mix(hash2(i + vec2<f32>(0.0, 1.0)), hash2(i + vec2<f32>(1.0, 1.0)), u.x);
    return mix(low, high, u.y);
}

fn turned(p: vec2<f32>, by: f32) -> vec2<f32> {
    let c = cos(by);
    let s = sin(by);
    return vec2<f32>(c * p.x + s * p.y, c * p.y - s * p.x);
}

struct Layer {
    albedo: vec3<f32>,
    roughness: f32,
    // How the surface leans, along world X and Z.
    lean: vec2<f32>,
}

fn layer(p: vec2<f32>, tile: f32, turn: f32) -> Layer {
    let uv = turned(p, turn) / tile;
    var out: Layer;
    out.albedo = textureSampleBias(base_color_texture, base_color_sampler, uv, view.mip_bias).rgb;
    out.roughness = textureSampleBias(metallic_roughness_texture, metallic_roughness_sampler, uv, view.mip_bias).g;
    let bump = textureSampleBias(normal_map_texture, normal_map_sampler, uv, view.mip_bias).xy * 2.0 - 1.0;
    out.lean = turned(bump, -turn);
    return out;
}

// How far (m) `p` is from the nearest line of a net of long bent cracks.
fn from_crack(p: vec2<f32>, size: f32, salt: f32) -> f32 {
    let q = p / size + salt;
    let bent = q + (vec2<f32>(noise2(q * 2.1 + 3.0), noise2(q * 2.1 + 19.0)) - 0.5) * 0.7;
    let step = 0.02;
    let here = noise2(bent);
    let slope = vec2<f32>(noise2(bent + vec2<f32>(step, 0.0)) - here, noise2(bent + vec2<f32>(0.0, step)) - here) / step;
    return abs(here - 0.5) / max(length(slope), 0.15) * size;
}

// Clouded pockets of trapped air: small round milky discs, in shoals.
fn air(p: vec2<f32>, size: f32) -> f32 {
    let q = p / size;
    let cell = floor(q);
    var most = 0.0;
    for (var k = 0u; k < 9u; k++) {
        let c = cell + vec2<f32>(f32(k % 3u), f32(k / 3u)) - 1.0;
        let middle = c + 0.2 + 0.6 * vec2<f32>(hash2(c + 7.0), hash2(c + 31.0));
        let radius = 0.10 + 0.30 * hash2(c + 53.0) * hash2(c + 53.0);
        let far = distance(q, middle) / radius;
        most = max(most, (1.0 - smoothstep(0.55, 1.0, far)) * (0.65 + 0.35 * far));
    }
    return most;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    let p = in.world_position.xz;
    @if(VERTEX_COLORS)
    let tint = in.color;
    @else
    let tint = vec4<f32>(1.0);

    // Which layer shows wanders over the river; where two meet they blend over a metre or two.
    var share = vec3<f32>(noise2(p * 0.11 + 5.0), noise2(p * 0.13 + 47.0), noise2(p * 0.12 + 91.0)) + 0.15;
    share = share * share * share;
    share = share * share;
    share = share / (share.x + share.y + share.z);
    let a = layer(p, ice.tiles.x, ice.turns.x);
    let b = layer(p, ice.tiles.y, ice.turns.y);
    let c = layer(p, ice.tiles.z, ice.turns.z);
    var albedo = a.albedo * share.x + b.albedo * share.y + c.albedo * share.z;
    var roughness = a.roughness * share.x + b.roughness * share.y + c.roughness * share.z;
    var lean = a.lean * share.x + b.lean * share.y + c.lean * share.z;

    // Broad reaches of darker and milkier ice.
    let reach = noise2(p * 0.045 + 13.0) * 0.6 + noise2(p * 0.12 + 29.0) * 0.4;
    albedo = albedo * mix(0.80, 1.16, reach);
    // Open water is darker, and has none of what follows.
    let frozen = tint.a;
    var color = albedo * tint.rgb * mix(0.4, 1.0, frozen);

    let to_eye = normalize(view.world_position.xyz - in.world_position.xyz);
    let shift = -to_eye.xz / max(to_eye.y, 0.35);
    let milky = vec3<f32>(0.42, 0.52, 0.57);

    let q = p + shift * AIR_AT;
    let shoal = smoothstep(0.52, 0.74, noise2(q * 0.19 + 61.0));
    let pockets = max(air(q, 0.62), air(q + 3.7, 0.29) * 0.8) * shoal;
    color = mix(color, milky * (0.45 + 0.55 * tint.g), pockets * 0.34 * frozen);

    let r = p + shift * CRACKS_AT;
    let pressed = smoothstep(0.40, 0.62, noise2(r * 0.08 + 77.0));
    let long_crack = 1.0 - smoothstep(0.012, 0.075, from_crack(r, 17.0, 3.0));
    let side_crack = (1.0 - smoothstep(0.006, 0.040, from_crack(r, 5.3, 11.0))) * pressed;
    // A sheet of bruised ice hangs off each crack.
    let bruise = (1.0 - smoothstep(0.0, 0.55, from_crack(r, 17.0, 3.0))) * pressed;
    let crack = max(long_crack * (0.45 + 0.55 * pressed), side_crack * 0.6);
    color = mix(color, milky * 0.7, bruise * 0.12 * frozen);
    color = mix(color, milky * 1.25, crack * 0.38 * frozen);

    // Snow the wind drew out over the ice.
    let wind = turned(p, ice.tiles.w);
    let sway = noise2(wind * vec2<f32>(0.05, 0.12)) * 3.0;
    let streak = noise2(vec2<f32>(wind.x * 0.060, (wind.y + sway) * 0.62)) * 0.62
        + noise2(vec2<f32>(wind.x * 0.31, (wind.y + sway) * 2.6)) * 0.26
        + noise2(p * 7.0) * 0.12;
    let snow = smoothstep(0.60, 0.80, streak) * 0.72 * frozen;
    color = mix(color, vec3<f32>(0.70, 0.75, 0.81), snow);

    roughness = mix(roughness, 0.55, crack * 0.4 * frozen);
    roughness = mix(roughness, 0.92, snow);
    roughness = mix(0.07, roughness, frozen);
    lean = lean * (1.0 - 0.6 * snow) * mix(0.35, 1.0, frozen);

    pbr_input.material.base_color = vec4<f32>(color, 1.0);
    pbr_input.material.perceptual_roughness = clamp(roughness, 0.045, 1.0);
    let up = sqrt(max(1.0 - dot(lean, lean), 0.05));
    pbr_input.N = normalize(vec3<f32>(lean.x, up, lean.y));

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
