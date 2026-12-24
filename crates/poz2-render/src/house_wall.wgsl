// The walls, floors and roofs of a destructible building (`house_walls.rs`).
//
// A panel is one slice of its building set's substance texture (brick, plaster, logs), drawn
// by the base material with the first UV set. The second UV set places the panel on the
// set's decal sheet, whose alpha says what shows there: nothing (a window or door opening),
// the substance, or the sheet's own colour (trims, signs, broken plaster, grime).

#import bevy_pbr::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
}

struct HouseWallParams {
    // How much of the sheet's colour shows: 1 on the outer face of a wall, 0 on the inner.
    painted: f32,
    // Sheet alpha below this is an opening.
    opening_below: f32,
    // Roughness of what the sheet paints.
    roughness: f32,
    reserved: f32,
}

@group(2) @binding(100) var<uniform> wall: HouseWallParams;
@group(2) @binding(101) var sheet: texture_2d<f32>;
@group(2) @binding(102) var sheet_sampler: sampler;
@group(2) @binding(103) var sheet_normals: texture_2d<f32>;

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
    pbr_input.material.base_color = vec4<f32>(mix(substance.rgb, paint.rgb, cover), 1.0);
    pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, wall.roughness, cover);
    pbr_input.material.metallic = mix(pbr_input.material.metallic, 0.0, cover);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
