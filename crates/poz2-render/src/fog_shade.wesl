// The fog of war on whatever stands higher than the fog sheet: see `fog_shade.rs`.
import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;
import bevy_render::view::View;

struct FogShade {
    // Metres the mask and the height grid cover, centred on the origin.
    size: vec2<f32>,
    // Share of the sheet's own opacity.
    share: f32,
    // Metres under the sheet over which the shade comes in.
    rise: f32,
}

@group(0) @binding(0) var<uniform> view: View;
@if(MULTISAMPLED)
@group(0) @binding(1) var depth: texture_depth_multisampled_2d;
@else
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var mask: texture_2d<f32>;
@group(0) @binding(3) var mask_sampler: sampler;
@group(0) @binding(4) var heights: texture_2d<f32>;
@group(0) @binding(5) var<uniform> shade: FogShade;

// What little light an unseen thing throws back: as much as the sheet's slate does (`SHROUD_RGB`
// in `fog.rs`), but all but neutral, so no flag changes its colour.
const DARK: vec3<f32> = vec3<f32>(0.0056, 0.0060, 0.0068);

// The height of the sheet's own two triangles, not a bilinear one: where the two differed a
// bridge deck that ran just over the sheet was shaded twice, in black wedges.
fn sheet_height(at: vec2<f32>) -> f32 {
    let last = vec2<f32>(textureDimensions(heights)) - 1.0;
    let p = clamp(at, vec2<f32>(0.0), vec2<f32>(1.0)) * last;
    let i = vec2<i32>(floor(p));
    let j = min(i + 1, vec2<i32>(last));
    let f = p - floor(p);
    let a = textureLoad(heights, vec2<i32>(i.x, i.y), 0).r;
    let b = textureLoad(heights, vec2<i32>(j.x, i.y), 0).r;
    let c = textureLoad(heights, vec2<i32>(i.x, j.y), 0).r;
    let d = textureLoad(heights, vec2<i32>(j.x, j.y), 0).r;
    if f.x + f.y <= 1.0 {
        return a + (b - a) * f.x + (c - a) * f.y;
    }
    return d + (c - d) * (1.0 - f.x) + (b - d) * (1.0 - f.y);
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let d = textureLoad(depth, vec2<i32>(in.position.xy), 0);
    // The sky, and nothing at all.
    if d <= 0.0 {
        discard;
    }
    let uv = (in.position.xy - view.viewport.xy) / view.viewport.zw;
    let h = view.world_from_clip * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    let world = h.xyz / h.w;
    let at = world.xz / shade.size + 0.5;
    let fog = textureSampleLevel(mask, mask_sampler, clamp(at, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).a;
    // Whatever lies under the sheet has its shade from the sheet; everything over it has it here.
    let over = smoothstep(-shade.rise, 0.0, world.y - sheet_height(at));
    let a = fog * over * shade.share;
    if a <= 0.002 {
        discard;
    }
    return vec4<f32>(DARK * a, a);
}
