//! The ground as the low presets draw it.
//!
//! Ground fills the screen of a strategy game, so on a slow card it is most of the frame: up to
//! four layers of three textures, a dozen noises and all of Bevy's lighting in every pixel. Under
//! Low and Ultra Low the same shader leaves most of that out ([`PLAIN`]): the two strongest
//! layers, and matte light in place of the glossy kind. Roads, decals and tracks, which are
//! blended over it, get the same light, so that they still belong to it.
//!
//! What says so is the camera's shadow filter: the presets that want cheap ground want the
//! cheapest filter as well, and Bevy already keeps a set of pipelines for each. The change shows
//! at once.

use bevy::light::ShadowFilteringMethod;
use bevy::prelude::*;
use bevy::render::render_resource::{BlendState, RenderPipelineDescriptor};
use bevy::shader::ShaderDefVal;

use crate::GameOptions;
use crate::graphics_presets::profile_of;

/// Shader def of what is drawn plainly.
pub(crate) const PLAIN: &str = "POZ2_PLAIN";
/// Shader def of what is blended over the picture by its alpha. Most of a road's or a decal's sheet
/// is clear, and no light needs to be worked out for what nobody sees.
const SHEET: &str = "POZ2_SHEET";
/// What Bevy says to a shader under [`ShadowFilteringMethod::Hardware2x2`].
const CHEAPEST_FILTER: &str = "SHADOW_FILTER_METHOD_HARDWARE_2X2";

/// Draws this plainly on a camera that asks for it.
pub(crate) fn may_be_plain(descriptor: &mut RenderPipelineDescriptor) {
    if let Some(fragment) = &mut descriptor.fragment
        && fragment.shader_defs.contains(&ShaderDefVal::from(CHEAPEST_FILTER))
    {
        fragment.shader_defs.push(PLAIN.into());
    }
}

/// The same for a sheet that is blended over the picture.
pub(crate) fn sheet(descriptor: &mut RenderPipelineDescriptor) {
    may_be_plain(descriptor);
    if let Some(fragment) = &mut descriptor.fragment
        && fragment.targets.iter().flatten().any(|target| target.blend == Some(BlendState::ALPHA_BLENDING))
    {
        fragment.shader_defs.push(SHEET.into());
    }
}

/// Keeps the cameras in step with the options, at once.
pub(crate) fn choose_the_ground(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    cameras: Query<(Entity, Option<&ShadowFilteringMethod>), With<Camera3d>>,
) {
    let want = match profile_of(options.as_deref()).plain_ground {
        true => ShadowFilteringMethod::Hardware2x2,
        false => ShadowFilteringMethod::default(),
    };
    for (camera, filter) in &cameras {
        // A camera without one has Bevy's own choice.
        if filter.copied().unwrap_or_default() != want {
            commands.entity(camera).insert(want);
        }
    }
}

/// Where Bevy's lighting begins, in `pbr_functions.wesl`.
pub(crate) const LIGHTING: &str = "@if(!PREPASS_FRAGMENT)
fn apply_pbr_lighting(
    in: pbr_types::PbrInput,
) -> vec4<f32> {
";

/// The same, after the light for what is plain: the sun with its shadow, lamps and the sky, and
/// nothing that depends on where one looks from.
pub(crate) const LIGHTING_OR_PLAIN: &str = "@if(!PREPASS_FRAGMENT && POZ2_PLAIN)
fn apply_pbr_lighting(in: pbr_types::PbrInput) -> vec4<f32> {
    let color = in.material.base_color;
    @if(POZ2_SHEET) {
        if (color.a < 0.002) {
            return vec4<f32>(0.0);
        }
    }
    let matte = calculate_diffuse_color(color.rgb, in.material.metallic, 0.0, 0.0);
    let view_z = dot(vec4<f32>(
        view_bindings::view.view_from_world[0].z,
        view_bindings::view.view_from_world[1].z,
        view_bindings::view.view_from_world[2].z,
        view_bindings::view.view_from_world[3].z
    ), in.world_position);
    var light = vec3<f32>(0.0);
    let cluster = clustering::view_fragment_cluster_index(in.frag_coord.xy, view_z, in.is_orthographic);
    let near = clustering::unpack_clusterable_object_index_ranges(cluster);
    for (var i = near.first_point_light_index_offset; i < near.first_spot_light_index_offset; i = i + 1u) {
        let lamp = &view_bindings::clustered_lights.data[clustering::get_clusterable_object_id(i)];
        let way = (*lamp).position_radius.xyz - in.world_position.xyz;
        let square = max(dot(way, way), 1e-4);
        let reach = lighting::getDistanceAttenuation(square, (*lamp).color_inverse_square_range.w);
        light += (*lamp).color_inverse_square_range.rgb * (reach * saturate(dot(in.N, way) * inverseSqrt(square)));
    }
    let shaded = (in.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u;
    for (var i = 0u; i < view_bindings::lights.n_directional_lights; i = i + 1u) {
        let sun = &view_bindings::lights.directional_lights[i];
        let facing = saturate(dot(in.N, (*sun).direction_to_light));
        if (facing > 0.0) {
            var shadow = 1.0;
            if (shaded && ((*sun).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u) {
                shadow = shadows::fetch_directional_shadow(i, in.world_position, in.world_normal, view_z, in.frag_coord.xy);
            }
            light += (*sun).color.rgb * (facing * shadow);
        }
    }
    let up = max(dot(in.N, in.V), 0.0001);
    let sky = lighting::EnvBRDFApprox(matte, lighting::F_AB(1.0, up)) * view_bindings::lights.ambient_color.rgb;
    var around = vec3<f32>(0.0);
    @if(ENVIRONMENT_MAP) {
        // Most of the light of the sky is in a cube map; the even kind above is what it lacks.
        let map = view_bindings::light_probes.view_cubemap_index;
        if (map >= 0) {
            let still = mat4x4<f32>(1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0);
            let way = environment_map::compute_cubemap_sample_dir(
                vec3<f32>(0.0), in.N, still, vec3<f32>(0.0), false, view_bindings::light_probes.view_rotation);
            @if(MULTIPLE_LIGHT_PROBES_IN_ARRAY)
            around = textureSampleLevel(view_bindings::diffuse_environment_maps[map], view_bindings::environment_map_sampler, way, 0.0).rgb;
            @if(!MULTIPLE_LIGHT_PROBES_IN_ARRAY)
            around = textureSampleLevel(view_bindings::diffuse_environment_map, view_bindings::environment_map_sampler, way, 0.0).rgb;
            around *= view_bindings::light_probes.intensity_for_view;
        }
    }
    // 1 / pi: what a matte surface throws back each way.
    let lit = matte * light * 0.31830989 + (sky + matte * around) * in.diffuse_occlusion;
    let glow = in.material.emissive.rgb * color.a * mix(1.0, view_bindings::view.exposure, in.material.emissive.a);
    return vec4<f32>(view_bindings::view.exposure * lit + glow, color.a);
}

@if(!PREPASS_FRAGMENT && !POZ2_PLAIN)
fn apply_pbr_lighting(
    in: pbr_types::PbrInput,
) -> vec4<f32> {
    @if(POZ2_SHEET) {
        if (in.material.base_color.a < 0.002) {
            return vec4<f32>(0.0);
        }
    }
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bevy_slips::correct_the_shaders;
    use crate::sheet_normals::SheetNormalsPlugin;
    use crate::test_pictures::Picture;

    /// Low and Ultra Low ask for the plain ground, on a camera that never had a filter too, and
    /// the change back is at once.
    #[test]
    fn the_low_presets_choose_the_plain_ground() {
        use crate::graphics_presets::GraphicsQuality;
        let mut app = App::new();
        app.add_systems(Update, choose_the_ground);
        let camera = app.world_mut().spawn(Camera3d::default()).id();
        for quality in [GraphicsQuality::Low, GraphicsQuality::High, GraphicsQuality::UltraLow, GraphicsQuality::Medium] {
            app.insert_resource(GameOptions { graphics_quality: quality, ..default() });
            app.update();
            let filter = app.world().get::<ShadowFilteringMethod>(camera).copied().unwrap_or_default();
            let plain = matches!(quality, GraphicsQuality::Low | GraphicsQuality::UltraLow);
            assert_eq!(filter == ShadowFilteringMethod::Hardware2x2, plain, "{quality:?}");
        }
    }

    /// The ground of a retail map with a sheet lying on it, plain and as High draws it: every
    /// part of the picture has about the brightness and the hue it had.
    #[test]
    fn the_plain_ground_has_the_colours_of_the_full_one() {
        const PX: u32 = 256;
        const PART: u32 = 32;
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        for map in ["langres", "langres_winter"] {
            let mut pictures = Vec::new();
            for filter in [ShadowFilteringMethod::Gaussian, ShadowFilteringMethod::Hardware2x2] {
                let more = |app: &mut App| {
                    app.add_plugins(SheetNormalsPlugin).add_systems(Update, correct_the_shaders);
                };
                let Some((mut stage, map_of_it)) = crate::seated::tests::real_ground(&vfs, map, PX, PX, more) else { return };
                let camera = stage.look(Transform::from_xyz(0.0, 150.0, 0.0).looking_at(Vec3::ZERO, Vec3::NEG_Z), 80.0, 80.0);
                let world = stage.app.world_mut();
                world.entity_mut(camera).insert(filter);
                // The sky as the game hangs it: most of its light in the map's own cube.
                let sky = crate::sky_ibl::SkyIblConfig::for_map(&map_of_it);
                let cubes = crate::sky_ibl::load_env_cubemaps(&vfs, &sky).expect("the map has a sky");
                let mut images = world.resource_mut::<Assets<Image>>();
                let [diffuse_map, specular_map] = [cubes.0, cubes.1].map(|cube| images.add(crate::sky_ibl::cubemap_image(&cube)));
                world.entity_mut(camera).insert(EnvironmentMapLight {
                    diffuse_map,
                    specular_map,
                    intensity: 300.0,
                    rotation: sky.ambient_rotation(),
                    ..default()
                });
                world.resource_mut::<GlobalAmbientLight>().brightness = 100.0;
                let mud = Image::new_fill(
                    bevy::render::render_resource::Extent3d::default(),
                    bevy::render::render_resource::TextureDimension::D2,
                    &[120, 90, 60, 230],
                    bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
                    bevy::asset::RenderAssetUsages::RENDER_WORLD,
                );
                let mud = world.resource_mut::<Assets<Image>>().add(mud);
                let mud = world.resource_mut::<Assets<StandardMaterial>>().add(crate::terrain::overlay_material(mud, None, 0.0));
                let sheet = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().size(30.0, 30.0));
                world.spawn((Mesh3d(sheet), MeshMaterial3d(mud), Transform::from_xyz(-25.0, 60.0, -25.0)));
                pictures.push(stage.shoot());
            }
            let mean = |picture: &Picture, part: u32| {
                let (x0, y0) = (part % (PX / PART) * PART, part / (PX / PART) * PART);
                let of = |c: usize| (0..PART * PART).map(|i| picture.at(x0 + i % PART, y0 + i / PART)[c]).sum::<i32>();
                [0, 1, 2].map(|c| of(c) as f32 / (PART * PART) as f32)
            };
            let mut most = 0.0f32;
            for part in 0..(PX / PART).pow(2) {
                let [full, plain] = [0, 1].map(|i| mean(&pictures[i], part));
                let apart = (0..3).map(|c| (full[c] - plain[c]).abs()).fold(0.0, f32::max);
                assert!(full.iter().sum::<f32>() > 20.0, "there is something to see");
                most = most.max(apart);
            }
            assert!(most < 18.0, "{map}: a part of the ground is {most} levels of 255 apart");
        }
    }
}
