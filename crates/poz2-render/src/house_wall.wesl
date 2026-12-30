// The walls, floors and roofs of a destructible building (`house_walls.rs`).
//
// A panel is one slice of its building set's substance texture (brick, plaster, logs), drawn
// by the base material with the first UV set. The second UV set places the panel on the
// set's decal sheet, whose alpha says what shows there: nothing (a window or door opening),
// the substance, or the sheet's own colour (trims, signs, broken plaster, grime).

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct HouseWallParams {
    // How much of the sheet's colour shows: 1 on the outer face of a wall, 0 on the inner.
    painted: f32,
    // Sheet alpha below this is an opening.
    opening_below: f32,
    // Roughness of what the sheet paints.
    roughness: f32,
    // How battered the house is: 0 whole, 1 about to come down.
    wear: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> wall: HouseWallParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var sheet: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var sheet_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var sheet_normals: texture_2d<f32>;

// World directions in which `uv` grows across the surface, as the columns of a matrix with
// the surface normal last. The sheet lies on the wall its own way round, so the tangents
// built for the substance do not fit it.
fn sheet_frame(world_position: vec3<f32>, n: vec3<f32>, uv: vec2<f32>) -> mat3x3<f32> {
    let px = dpdx(world_position);
    let py = dpdy(world_position);
    let ux = dpdx(uv);
    let uy = dpdy(uv);
    // (The screen's y runs down, so this pair is the usual cotangent frame's, turned round.)
    let across_y = cross(n, py);
    let across_x = cross(px, n);
    let t = across_y * ux.x + across_x * uy.x;
    let b = across_y * ux.y + across_x * uy.y;
    let scale = inverseSqrt(max(max(dot(t, t), dot(b, b)), 1e-20));
    return mat3x3<f32>(t * scale, b * scale, n);
}

fn hash(p: vec3<f32>) -> f32 {
    let q = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

// Smooth noise in the world's metres, 0 to 1.
fn noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u = f * f * (3.0 - 2.0 * f);
    let x00 = mix(hash(i), hash(i + vec3<f32>(1.0, 0.0, 0.0)), u.x);
    let x10 = mix(hash(i + vec3<f32>(0.0, 1.0, 0.0)), hash(i + vec3<f32>(1.0, 1.0, 0.0)), u.x);
    let x01 = mix(hash(i + vec3<f32>(0.0, 0.0, 1.0)), hash(i + vec3<f32>(1.0, 0.0, 1.0)), u.x);
    let x11 = mix(hash(i + vec3<f32>(0.0, 1.0, 1.0)), hash(i + vec3<f32>(1.0, 1.0, 1.0)), u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

// A wall that was shot at: chipped, scorched in patches and cracked.
fn battered(color: vec3<f32>, p: vec3<f32>, wear: f32) -> vec3<f32> {
    let broad = noise(p * 0.55) * 0.65 + noise(p * 1.9 + 17.0) * 0.35;
    let fine = noise(p * 4.3 + 5.0);
    var c = color * (1.0 - 0.16 * wear);
    // Plaster off, the rough core of the wall behind it.
    let chipped = smoothstep(0.74 - 0.16 * wear, 0.80 - 0.16 * wear, broad * 0.7 + fine * 0.3);
    c = mix(c, c * vec3<f32>(0.58, 0.50, 0.45), chipped);
    // Soot.
    let sooted = smoothstep(0.66 - 0.24 * wear, 0.92 - 0.24 * wear, noise(p * 0.8 + 41.0) * 0.75 + fine * 0.25);
    c = mix(c, vec3<f32>(0.028, 0.025, 0.022), sooted * (0.35 + 0.4 * wear));
    // Cracks run where two noises meet, and only over some of the wall.
    let bent = p * 1.15 + vec3<f32>(noise(p * 2.7), noise(p * 2.7 + 9.0), noise(p * 2.7 + 23.0)) * 0.9;
    let line = 1.0 - smoothstep(0.006, 0.006 + 0.016 * wear, abs(noise(bent) - 0.5));
    let where_cracked = smoothstep(0.62 - 0.27 * wear, 0.72 - 0.27 * wear, noise(p * 0.45 + 71.0));
    return mix(c, c * 0.18, line * where_cracked);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let paint = textureSampleBias(sheet, sheet_sampler, in.uv_b, view.mip_bias);
    let bump = textureSampleBias(sheet_normals, sheet_sampler, in.uv_b, view.mip_bias).xy * 2.0 - 1.0;
    let frame = sheet_frame(in.world_position.xyz, normalize(pbr_input.world_normal), in.uv_b);
    if (paint.a < wall.opening_below) {
        discard;
    }

    let cover = clamp(paint.a * 2.0 - 1.0, 0.0, 1.0) * wall.painted;
    // Retail's maps are DirectX style: green points the way V grows.
    let up = sqrt(max(1.0 - dot(bump, bump), 0.0));
    let n = normalize(frame * vec3<f32>(bump, max(up, 0.05)));
    pbr_input.N = normalize(mix(pbr_input.N, n, cover));
    let substance = pbr_input.material.base_color;
    var surface = mix(substance.rgb, paint.rgb, cover);
    if (wall.wear > 0.0) {
        surface = battered(surface, in.world_position.xyz, wall.wear);
    }
    pbr_input.material.base_color = vec4<f32>(surface, 1.0);
    pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, wall.roughness, cover);
    pbr_input.material.metallic = mix(pbr_input.material.metallic, 0.0, cover);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
