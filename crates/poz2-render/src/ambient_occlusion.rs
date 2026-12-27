//! Options → Ambient Occlusion (SSAO): the soft dark where things meet, under a hull, along
//! the foot of a wall, inside a trench, that no sun shadow and no flat light draws.
//!
//! It is Bevy's own effect, and it shades only the light that comes from all round (the sky
//! cubemaps and the flat floor), never the sun. It reads a picture of the scene's depth and
//! normals, drawn first, so everything solid has to be in that picture: whatever is not gets
//! the shade of what lies behind it. That is why the terrain, the house walls and the seated
//! structures take part in the prepass. No camera runs a prepass while the option is off, so
//! it costs nothing then.
//!
//! The effect and multisampling exclude each other in Bevy. The battlefield camera goes over
//! to FXAA with it, and back to 4x MSAA without it.

use bevy::core_pipeline::fxaa::Fxaa;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::pbr::{ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel};
use bevy::prelude::*;
use bevy::render::render_resource::{Source, TextureFormat, TextureUsages};
use bevy::render::renderer::{RenderAdapter, RenderDevice};

use crate::RtsCamera;
use crate::graphics_presets::GraphicsQuality;
use crate::lobby::GameOptions;

/// The multisampling the battlefield is drawn with while the effect is off (Bevy's default).
pub(crate) const PLAIN_MSAA: Msaa = Msaa::Sample4;
/// How deep the effect takes everything it sees to be. Hulls, walls and sandbags are deeper
/// than Bevy's 0.25 m; much more, and a rifle or a branch would shade the ground behind it.
const OBJECT_THICKNESS_M: f32 = 0.6;
/// Storage textures one stage of the effect's shaders writes to.
const STORAGE_TEXTURES: u32 = 5;

/// Two slips in Bevy 0.15's shader, each with what it should say. It marks which parts of the
/// half circle over a pixel are blocked:
///
/// - `n` is a share of that half circle but the horizon is an angle. Left so, whatever stands
///   beside or below a pixel counts as outside it, and the foot of a wall comes out as bright
///   as open ground.
/// - It has only as many parts as samples (four), and the least touch of one blocks all of it,
///   so open ground goes blotchy from rounding in the depth. The method it follows has 32
///   parts, each blocked when at least half of it is.
const SHADER_CORRECTIONS: [(&str, &str); 4] = [
    ("sampling_direction), -front_back_horizon, n)", "sampling_direction), -front_back_horizon * (1.0 / PI), n)"),
    ("u32(ceil((max_horizon - min_horizon) * samples_per_slice))", "u32(round((max_horizon - min_horizon) * samples_per_slice))"),
    ("n, samples_per_slice_side * 2.0, &bitmask)", "n, 32.0, &bitmask)"),
    ("(slice_count * 2.0 * samples_per_slice_side)", "(slice_count * 32.0)"),
];

/// Bevy's shader put right, or nothing when `text` is not that shader as it was in 0.15.
fn corrected(text: &str) -> Option<String> {
    let known = SHADER_CORRECTIONS.iter().all(|(slip, _)| text.contains(slip));
    known.then(|| SHADER_CORRECTIONS.iter().fold(text.to_owned(), |t, (slip, right)| t.replace(slip, right)))
}

/// Corrects the effect's shader, once, before the first camera uses it. Any other version of
/// it is left alone.
pub(crate) fn correct_the_shader(shaders: Option<ResMut<Assets<Shader>>>) {
    let Some(mut shaders) = shaders else {
        return;
    };
    let found = shaders.iter().find_map(|(id, shader)| match &shader.source {
        Source::Wgsl(text) => corrected(text).map(|text| (id, text)),
        _ => None,
    });
    if let Some((id, text)) = found
        && let Some(shader) = shaders.get_mut(id)
    {
        shader.source = Source::Wgsl(text.into());
    }
}

/// Whether the player's options ask for the effect. It belongs to the High preset.
pub(crate) fn ssao_wanted(options: Option<&GameOptions>) -> bool {
    options.is_some_and(|o| o.ssao_enabled && o.graphics_quality == GraphicsQuality::High)
}

/// Whether the graphics card can run it: the same two things Bevy's plugin asks for before it
/// sets itself up. Without them the camera keeps its multisampling.
pub(crate) fn ssao_supported(adapter: Option<&RenderAdapter>, device: Option<&RenderDevice>) -> bool {
    let (Some(adapter), Some(device)) = (adapter, device) else {
        return false;
    };
    adapter
        .get_texture_format_features(TextureFormat::R16Float)
        .allowed_usages
        .contains(TextureUsages::STORAGE_BINDING)
        && device.limits().max_storage_textures_per_shader_stage >= STORAGE_TEXTURES
}

/// Puts the effect on `camera`, or takes it and everything it brought off again. The parts go
/// together: the effect without its depth and normals, or with multisampling, is an error.
pub(crate) fn set_ambient_occlusion(camera: &mut EntityCommands, on: bool) {
    if on {
        camera.insert((
            ScreenSpaceAmbientOcclusion {
                quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Medium,
                constant_object_thickness: OBJECT_THICKNESS_M,
            },
            DepthPrepass,
            NormalPrepass,
            Msaa::Off,
            Fxaa::default(),
        ));
    } else {
        camera
            .remove::<(ScreenSpaceAmbientOcclusion, DepthPrepass, NormalPrepass, Fxaa)>()
            .insert(PLAIN_MSAA);
    }
}

/// Keeps the battlefield camera in step with the options, at once.
#[allow(clippy::type_complexity)]
pub(crate) fn apply_ambient_occlusion(
    mut commands: Commands,
    options: Option<Res<GameOptions>>,
    adapter: Option<Res<RenderAdapter>>,
    device: Option<Res<RenderDevice>>,
    cameras: Query<(Entity, Has<ScreenSpaceAmbientOcclusion>), (With<RtsCamera>, With<Camera3d>)>,
) {
    let want = ssao_wanted(options.as_deref());
    for (camera, has) in &cameras {
        if has != want && (!want || ssao_supported(adapter.as_deref(), device.as_deref())) {
            set_ambient_occlusion(&mut commands.entity(camera), want);
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::house_walls::HouseWallPlugin;
    use crate::seated::SeatedPlugin;
    use crate::terrain::Coh2TerrainPlugin;
    use crate::test_pictures::Stage;

    fn options(on: bool, graphics_quality: GraphicsQuality) -> GameOptions {
        GameOptions { ssao_enabled: on, graphics_quality, ..default() }
    }

    #[test]
    fn it_belongs_to_the_high_preset_and_to_a_card_that_can_run_it() {
        assert!(ssao_wanted(Some(&options(true, GraphicsQuality::High))));
        for (on, quality) in [(false, GraphicsQuality::High), (true, GraphicsQuality::Medium), (true, GraphicsQuality::Low)] {
            assert!(!ssao_wanted(Some(&options(on, quality))), "{on} {quality:?}");
        }
        assert!(!ssao_wanted(None));
        assert!(!ssao_supported(None, None), "no graphics card, no effect");
        // Without a renderer (a server, a test) asking for it changes nothing.
        let mut world = World::new();
        world.insert_resource(options(true, GraphicsQuality::High));
        let camera = world.spawn((Camera3d::default(), rts_camera())).id();
        world.run_system_once(apply_ambient_occlusion).unwrap();
        assert!(!world.entity(camera).contains::<ScreenSpaceAmbientOcclusion>());
        assert_eq!(world.get::<Msaa>(camera), Some(&PLAIN_MSAA));
    }

    fn rts_camera() -> RtsCamera {
        RtsCamera {
            focus: Vec3::ZERO,
            distance: 8.0,
            yaw: 0.0,
            pitch: 1.0,
            bounds_half_x: 10.0,
            bounds_half_z: 10.0,
            base_elevation: 0.0,
        }
    }

    /// The real thing: Bevy draws a box on the ground under a flat grey sky, with every
    /// material of the battlefield registered. The option is thrown over and back while it
    /// draws. No pipeline fails, the foot of the box goes darker, open ground does not, and
    /// off again the picture is what it was.
    #[test]
    fn it_goes_on_and_off_while_the_scene_is_drawn() {
        const W: u32 = 256;
        const H: u32 = 192;
        let Some(mut stage) = Stage::new(W, H, |app| {
            app.add_plugins((Coh2TerrainPlugin, HouseWallPlugin, SeatedPlugin));
            app.insert_resource(options(false, GraphicsQuality::High))
                .add_systems(Startup, correct_the_shader)
                .add_systems(Update, apply_ambient_occlusion);
        }) else {
            return;
        };
        let world = stage.app.world_mut();
        let able = ssao_supported(world.get_resource::<RenderAdapter>(), world.get_resource::<RenderDevice>());
        world.insert_resource(AmbientLight { color: Color::WHITE, brightness: 600.0 });
        let grey = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
            base_color: Color::srgb(0.6, 0.6, 0.6),
            perceptual_roughness: 1.0,
            reflectance: 0.0,
            ..default()
        });
        let ground = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().size(40.0, 40.0));
        let block = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(2.0, 2.0, 2.0));
        world.spawn((Mesh3d(ground), MeshMaterial3d(grey.clone())));
        world.spawn((Mesh3d(block), MeshMaterial3d(grey), Transform::from_xyz(0.0, 1.0, 0.0)));
        let eye = Transform::from_xyz(0.0, 6.0, 6.0).looking_at(Vec3::new(0.0, 0.0, 1.0), Vec3::Y);
        let camera = stage.look(eye, 1.0, 1.0);
        stage.app.world_mut().entity_mut(camera).insert((
            Projection::Perspective(PerspectiveProjection::default()),
            PLAIN_MSAA,
            rts_camera(),
        ));
        // Brightness over the picture, and of the darkest pixel of its middle column.
        let read = |stage: &mut Stage| {
            let p = stage.shoot();
            let open = p.at(20, H - 20)[1];
            let foot = (H / 2..H - 10).map(|y| p.at(W / 2, y)[1]).min().unwrap();
            (open, foot)
        };
        let (open, foot) = read(&mut stage);
        assert!(open > 40, "the ground is lit: {open}");
        for round in 0..2 {
            stage.app.insert_resource(options(true, GraphicsQuality::High));
            let (open_on, foot_on) = read(&mut stage);
            let camera_on = stage.app.world().entity(camera);
            assert_eq!(camera_on.contains::<ScreenSpaceAmbientOcclusion>(), able);
            if able {
                assert!(camera_on.contains::<Fxaa>() && camera_on.get::<Msaa>() == Some(&Msaa::Off));
                assert!(foot_on < foot - 8, "round {round}: the foot of the box {foot} -> {foot_on}");
                assert!((open_on - open).abs() <= 6, "round {round}: open ground {open} -> {open_on}");
            }
            // Off by the other way each time: the option itself, then a lower preset.
            let off = if round == 0 { options(false, GraphicsQuality::High) } else { options(true, GraphicsQuality::Medium) };
            stage.app.insert_resource(off);
            assert_eq!(read(&mut stage), (open, foot), "round {round}: as it was");
            let camera_off = stage.app.world().entity(camera);
            assert!(!camera_off.contains::<DepthPrepass>() && !camera_off.contains::<NormalPrepass>());
            assert!(!camera_off.contains::<Fxaa>() && camera_off.get::<Msaa>() == Some(&PLAIN_MSAA));
        }
    }

    /// The battlefield's own shaders under the effect: the ground of Langres with a machine
    /// gun nest seated in it. Every one of them builds, the nest gets its shade, and open
    /// ground is not dulled by more than a trace.
    #[test]
    fn it_shades_a_nest_on_retail_ground_and_leaves_open_ground_alone() {
        use crate::seated::{SkirtMeshes, tests as seated};
        const W: u32 = 512;
        const H: u32 = 384;
        let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
        let more = |app: &mut App| {
            app.add_systems(Startup, correct_the_shader);
        };
        let Some((mut stage, map)) = seated::real_ground(&vfs, "langres", W, H, more) else { return };
        let world = stage.app.world_mut();
        if !ssao_supported(world.get_resource::<RenderAdapter>(), world.get_resource::<RenderDevice>()) {
            return;
        }
        let nest = crate::units::UnitArtKind::UsfMgNest;
        let (lib, _) = seated::upload(world, &vfs, &[nest]);
        world.resource_mut::<SkirtMeshes>().0.extend(lib.skirts.clone());
        let (x, z) = map.starting_positions()[0];
        seated::stand(world, &lib.parts[&nest], &map, [x, z], 0.6);
        let foot = Vec3::new(x, map.heightfield.sample_world(x, z), z);
        // Light from all round only, which is what the effect works on.
        let sun = world.query_filtered::<Entity, With<DirectionalLight>>().single(world);
        world.despawn(sun);
        world.resource_mut::<AmbientLight>().brightness = 3_000.0;
        let camera = stage.look(Transform::from_translation(foot + Vec3::new(0.0, 9.0, 9.0)).looking_at(foot, Vec3::Y), 1.0, 1.0);
        stage.app.world_mut().entity_mut(camera).insert(Projection::Perspective(PerspectiveProjection::default()));
        let mut shoot = |on: bool| {
            let world = stage.app.world_mut();
            set_ambient_occlusion(&mut world.commands().entity(camera), on);
            world.flush();
            stage.shoot()
        };
        let (off, on) = (shoot(false), shoot(true));
        // Brightness of a block of pixels, with the effect as a share of without.
        let share = |xs: std::ops::Range<u32>, ys: std::ops::Range<u32>| {
            let sum = |p: &crate::test_pictures::Picture| -> i32 {
                xs.clone().flat_map(|x| ys.clone().map(move |y| (x, y))).map(|(x, y)| p.at(x, y).iter().sum::<i32>()).sum()
            };
            sum(&on) as f32 / sum(&off).max(1) as f32
        };
        let open = share(0..W, H - 60..H);
        let blocks = (0..W / 16).flat_map(|x| (0..H / 16).map(move |y| (x * 16, y * 16)));
        let deepest = blocks.map(|(x, y)| share(x..x + 16, y..y + 16)).fold(f32::MAX, f32::min);
        println!("open ground {open:.3}, deepest shade {deepest:.3}");
        assert!((0.90..=1.02).contains(&open), "open ground: {open}");
        assert!((0.25..0.88).contains(&deepest), "the deepest shade: {deepest}");
    }
}
