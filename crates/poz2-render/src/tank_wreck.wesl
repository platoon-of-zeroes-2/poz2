// The armour of a knocked-out vehicle (`tank_wrecks.rs`).
//
// The vehicle's own paint, dulled and dusted, gives way to blistered paint, burnt-off metal
// and soot round the places that burned. Shell holes, blown hatches and the open turret ring
// are laid on the armour along a line in the part's own space, so they lie on whatever plate
// that line meets.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_functions::get_world_from_local,
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
};

const SOOT_ZONES: u32 = 4u;
const SCARS: u32 = 5u;

struct WreckParams {
    // Seed, how badly it burned (0 to 1), share of retail's wreck skin, how dark the paint is.
    look: vec4<f32>,
    // Where it burned: centre and radius (m); radius 0 is none.
    soot: array<vec4<f32>, 4>,
    // A point on the line of each scar, and its radius (m); radius 0 is none.
    scar_at: array<vec4<f32>, 5>,
    // The way the shot flew; w is 0 for a shell hole and 1 for an opening.
    scar_dir: array<vec4<f32>, 5>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> wreck: WreckParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var burnt_skin: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var burnt_skin_sampler: sampler;

fn hash3(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
}

fn noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let near = mix(
        mix(hash3(i), hash3(i + vec3<f32>(1.0, 0.0, 0.0)), u.x),
        mix(hash3(i + vec3<f32>(0.0, 1.0, 0.0)), hash3(i + vec3<f32>(1.0, 1.0, 0.0)), u.x),
        u.y,
    );
    let far = mix(
        mix(hash3(i + vec3<f32>(0.0, 0.0, 1.0)), hash3(i + vec3<f32>(1.0, 0.0, 1.0)), u.x),
        mix(hash3(i + vec3<f32>(0.0, 1.0, 1.0)), hash3(i + vec3<f32>(1.0, 1.0, 1.0)), u.x),
        u.y,
    );
    return mix(near, far, u.z);
}

fn cloud(p: vec3<f32>) -> f32 {
    return 0.55 * noise3(p) + 0.3 * noise3(p * 2.13 + 7.7) + 0.15 * noise3(p * 4.41 + 3.1);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color =
        alpha_discard(pbr_input.material.flags, pbr_input.material.alpha_cutoff, pbr_input.material.base_color);

    // Every part of a wreck is only turned and moved, so the transpose undoes it.
    let placed = get_world_from_local(in.instance_index);
    let turn = mat3x3<f32>(placed[0].xyz, placed[1].xyz, placed[2].xyz);
    let p = (in.world_position.xyz - placed[3].xyz) * turn;
    let n = normalize(pbr_input.world_normal) * turn;

    let seed = vec3<f32>(17.3, 5.1, 29.7) * (1.0 + wreck.look.x);
    let broad = cloud(p * 1.3 + seed);
    let fine = cloud(p * 7.0 + seed.zxy);
    let grain = noise3(p * 46.0 + seed);

    // How badly this spot burned, 0 to 1. Fire licks up: soot reaches higher than it does down.
    var burn = smoothstep(0.44, 0.60, broad + (fine - 0.5) * 0.25 + (wreck.look.y - 0.6) * 0.3) * (0.4 + 0.6 * wreck.look.y);
    for (var i = 0u; i < SOOT_ZONES; i++) {
        let zone = wreck.soot[i];
        if (zone.w > 0.0) {
            var off = p - zone.xyz;
            off.y *= select(1.35, 0.75, off.y > 0.0);
            let near = 1.0 - length(off) / zone.w;
            burn = max(burn, near * 1.7 + (broad - 0.5) * 1.1 + (fine - 0.5) * 0.5);
        }
    }
    burn = clamp(burn, 0.0, 1.0);

    let paint = pbr_input.material.base_color.rgb;
    let grey = dot(paint, vec3<f32>(0.3, 0.59, 0.11));
    let weathered = mix(paint, vec3<f32>(1.06, 1.0, 0.92) * grey, 0.3) * wreck.look.w * (0.82 + 0.36 * fine);
    let skin = textureSampleBias(burnt_skin, burnt_skin_sampler, in.uv, view.mip_bias).rgb;
    let blistered = mix(paint * 0.4, skin, wreck.look.z) * (0.75 + 0.5 * grain);
    let rust = vec3<f32>(0.115, 0.052, 0.024) * (0.55 + 0.9 * fine);
    let soot = vec3<f32>(0.0125, 0.0115, 0.0105) * (0.6 + 1.0 * grain);

    var colour = mix(weathered, blistered, smoothstep(0.10, 0.42, burn));
    let burnt_off = smoothstep(0.28, 0.48, burn) * (1.0 - smoothstep(0.62, 0.88, burn));
    colour = mix(colour, rust, burnt_off * smoothstep(0.42, 0.62, fine) * 0.75);
    colour = mix(colour, soot, smoothstep(0.52, 0.95, burn) * 0.92);
    // Pale ash settles where the fire was hottest, on what faces up.
    let ash = smoothstep(0.7, 1.0, burn) * smoothstep(0.6, 0.95, n.y) * smoothstep(0.5, 0.72, fine);
    colour = mix(colour, vec3<f32>(0.13, 0.125, 0.115), ash * 0.35);

    var roughness = mix(max(pbr_input.material.perceptual_roughness, 0.6), 0.97, max(burn, 0.35));
    var metallic = pbr_input.material.metallic * mix(0.35, 0.05, burn);
    // Dust takes the sheen off the paint, soot has none, and nothing comes back out of a hole.
    var sheen = mix(0.6, 0.15, burn);
    var open_air = 1.0;

    for (var i = 0u; i < SCARS; i++) {
        let at = wreck.scar_at[i];
        let dir = wreck.scar_dir[i];
        if (at.w <= 0.0) {
            continue;
        }
        let rel = p - at.xyz;
        let along = dot(rel, dir.xyz);
        let facing = -dot(n, dir.xyz);
        if (along > 0.0 || facing < 0.25) {
            continue;
        }
        let side = rel - dir.xyz * along;
        let out = side / max(length(side), 1e-4);
        let opening = dir.w > 0.5;
        // The torn edge of a shell hole; an opening was cut round.
        let ragged = select(0.55, 0.10, opening) * (cloud(out * 2.6 + seed + f32(i) * 9.0) - 0.5);
        let r = length(side) / at.w + ragged;
        let hole = 1.0 - smoothstep(0.86, 1.0, r);
        let lip = smoothstep(0.86, 1.0, r) * (1.0 - smoothstep(1.12, select(1.75, 1.3, opening), r));
        // Scorch and flaked paint fly out from it in streaks.
        let streak = noise3(out * 5.0 + seed.yzx + f32(i) * 5.0);
        let blast = (1.0 - smoothstep(1.2, 2.4 + 2.6 * streak, r)) * (1.0 - lip) * (1.0 - hole);
        colour = mix(colour, mix(soot * 1.8, rust, 0.35 * fine), blast * 0.8);
        let bare = mix(vec3<f32>(0.30, 0.285, 0.27), rust * 1.6, smoothstep(0.45, 0.7, fine) * 0.7);
        colour = mix(colour, bare, lip * select(0.85, 0.35, opening));
        metallic = mix(metallic, 0.65, lip * 0.8);
        roughness = mix(roughness, 0.48, lip * 0.8);
        pbr_input.N = normalize(pbr_input.N + turn * out * lip * 0.7);
        colour = mix(colour, vec3<f32>(0.002, 0.0018, 0.0016), hole);
        metallic *= 1.0 - hole;
        roughness = mix(roughness, 1.0, hole);
        sheen *= 1.0 - hole;
        open_air *= 1.0 - hole;
    }

    pbr_input.material.base_color = vec4<f32>(colour, pbr_input.material.base_color.a);
    pbr_input.material.perceptual_roughness = clamp(roughness, 0.09, 1.0);
    pbr_input.material.metallic = metallic;
    pbr_input.material.reflectance *= sheen;
    pbr_input.diffuse_occlusion *= open_air;
    pbr_input.specular_occlusion *= open_air;

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
