// The depth and normals of a destructible building's walls, for ambient occlusion. A window
// is a hole here as it is in `house_wall.wgsl`, or the room behind it would be shaded as if
// it were the wall.

#import bevy_pbr::{
    mesh_view_bindings::view,
    prepass_io,
}

struct HouseWallParams {
    painted: f32,
    opening_below: f32,
    roughness: f32,
    reserved: f32,
}

@group(2) @binding(100) var<uniform> wall: HouseWallParams;
@group(2) @binding(101) var sheet: texture_2d<f32>;
@group(2) @binding(102) var sheet_sampler: sampler;

fn cut_openings(in: prepass_io::VertexOutput) {
#ifdef VERTEX_UVS_B
    if (textureSampleBias(sheet, sheet_sampler, in.uv_b, view.mip_bias).a < wall.opening_below) {
        discard;
    }
#endif
}

#ifdef PREPASS_FRAGMENT
@fragment
fn fragment(in: prepass_io::VertexOutput, @builtin(front_facing) is_front: bool) -> prepass_io::FragmentOutput {
    cut_openings(in);
    var out: prepass_io::FragmentOutput;
#ifdef DEPTH_CLAMP_ORTHO
    out.frag_depth = in.clip_position_unclamped.z;
#endif
#ifdef NORMAL_PREPASS
    let n = normalize(in.world_normal) * select(-1.0, 1.0, is_front);
    out.normal = vec4<f32>(n * 0.5 + vec3<f32>(0.5), 1.0);
#endif
    return out;
}
#else
@fragment
fn fragment(in: prepass_io::VertexOutput) {
    cut_openings(in);
}
#endif
