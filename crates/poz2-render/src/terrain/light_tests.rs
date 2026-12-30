//! How water, wet ground, mud and snow answer the light, and where the sun's shadows
//! start, measured in pictures the renderer draws (none is ever written to disk).

use bevy::mesh::VertexAttributeValues;

use super::*;
use crate::test_pictures::{Picture, Stage};
use crate::sky_ibl::sun_shadow_bias;

const PX: u32 = 256;

/// Linear colour of the picture's middle, averaged over a square `half` pixels each way.
fn middle(p: &Picture, half: u32) -> Vec3 {
    let (mut sum, mut n) = (Vec3::ZERO, 0.0);
    for y in PX / 2 - half..PX / 2 + half {
        for x in PX / 2 - half..PX / 2 + half {
            sum += Vec3::from(p.at(x, y).map(|c| srgb_unit_to_linear(c as f32 / 255.0)));
            n += 1.0;
        }
    }
    sum / n
}

/// Level ground of `side` metres with one colour on all its corners.
fn sheet(side: f32, y: f32, colour: [f32; 4]) -> Mesh {
    let mesh = Plane3d::default().mesh().size(side, side).subdivisions(4).build().translated_by(Vec3::Y * y);
    let corners = mesh.count_vertices();
    mesh.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, VertexAttributeValues::Float32x4(vec![colour; corners]))
}

fn sun_from(world: &mut World, to_sun: Vec3, illuminance: f32) -> Entity {
    let light = DirectionalLight { illuminance, color: Color::WHITE, ..default() };
    world.spawn((light, Transform::from_translation(to_sun * 100.0).looking_at(Vec3::ZERO, Vec3::Y))).id()
}

// ----- Water ---------------------------------------------------------------------

/// The shader's mesh colour for open water `depth` metres deep.
fn water_colour(depth: f32) -> [f32; 4] {
    [(depth / WATER_DEEP_M).min(1.0), 0.0, water_ford_factor(depth), 1.0]
}

/// Water of `params` over a bed of `bed` grey under an even sky, seen from 45 degrees.
fn water_picture(stage: &mut Stage, params: Coh2WaterGpuParams, colour: [f32; 4], bed: f32) -> Vec3 {
    let world = stage.app.world_mut();
    let water = world.resource_mut::<Assets<Mesh>>().add(sheet(30.0, 0.0, colour));
    let ground = world.resource_mut::<Assets<Mesh>>().add(sheet(30.0, -0.2, [1.0; 4]));
    let wet = world.resource_mut::<Assets<Coh2WaterMaterial>>().add(water_material(params));
    let earth = StandardMaterial { base_color: Color::linear_rgb(bed, bed, bed), reflectance: 0.0, perceptual_roughness: 1.0, ..default() };
    let earth = world.resource_mut::<Assets<StandardMaterial>>().add(earth);
    let water = world.spawn((Mesh3d(water), MeshMaterial3d(wet))).id();
    let ground = world.spawn((Mesh3d(ground), MeshMaterial3d(earth))).id();
    let seen = middle(&stage.shoot(), 60);
    let world = stage.app.world_mut();
    world.despawn(water);
    world.despawn(ground);
    seen
}

fn water_stage() -> Option<Stage> {
    let mut stage = Stage::new(PX, PX, |app| {
        app.add_plugins(Coh2TerrainPlugin);
    })?;
    stage.app.world_mut().insert_resource(GlobalAmbientLight { color: Color::WHITE, brightness: 2_000.0, ..default() });
    stage.look(Transform::from_xyz(0.0, 20.0, 20.0).looking_at(Vec3::ZERO, Vec3::Y), 6.0, 6.0);
    Some(stage)
}

/// A ford mirrors the sky as brightly as a deep channel. Its reflection was thinned out with
/// its body: a quarter of what the channel showed.
#[test]
fn m86_a_ford_mirrors_the_sky_as_brightly_as_a_channel() {
    let Some(mut stage) = water_stage() else { return };
    let stock = Coh2WaterGpuParams::default();
    // Water without a colour of its own over a black bed: all there is to see is the mirror.
    let clear = Coh2WaterGpuParams { shallow: Vec4::W * stock.shallow.w, deep: Vec4::W * stock.deep.w, ..stock };
    let clear = Coh2WaterGpuParams { foam: Vec4::ZERO, ..clear };
    let [ford, channel] = [0.3, 3.0].map(|depth| water_picture(&mut stage, clear, water_colour(depth), 0.0).y);
    println!("sky in a ford {ford:.4}, in a channel {channel:.4}");
    assert!(channel > 0.02, "there is a reflection: {channel}");
    assert!((ford / channel - 1.0).abs() < 0.15, "ford {ford}, channel {channel}");
}

/// Down a bank the water gets darker and loses its red step by step (the first of it is
/// brighter than the bed: it mirrors the sky), and at the waterline there is nothing of it:
/// the bed is seen as if it lay dry.
#[test]
fn m86_water_darkens_and_cools_with_its_depth_and_ends_without_a_seam() {
    let Some(mut stage) = water_stage() else { return };
    let params = Coh2WaterGpuParams { foam: Vec4::ZERO, ..default() };
    let bed = 0.35;
    let seen: Vec<Vec3> =
        [0.1, 0.4, 0.8, 1.6].map(|depth| water_picture(&mut stage, params, water_colour(depth), bed)).to_vec();
    let at_the_edge = water_picture(&mut stage, params, [0.0, 1.0, 1.0, 0.5], bed);
    let dry = water_picture(&mut stage, params, [0.0, 1.0, 1.0, 0.0], bed);
    println!("dry {dry:?}, edge {at_the_edge:?}, down the bank {seen:?}");
    assert!((at_the_edge - dry).abs().max_element() < 0.004, "a seam at the waterline: {at_the_edge} on {dry}");
    assert!(seen[0].y < dry.y * 1.35, "the shallows do not glare: {} on {dry}", seen[0]);
    let steps = seen;
    for pair in steps.windows(2) {
        assert!(pair[1].y < pair[0].y * 0.97, "deeper is darker: {steps:?}");
        assert!(pair[1].x / pair[1].z < pair[0].x / pair[0].z + 0.02, "deeper is never redder: {steps:?}");
    }
    let last = steps[steps.len() - 1];
    assert!(last.y < dry.y * 0.7 && last.x < last.z * 0.95, "a channel is dark and cool: {last} in {dry}");
}

#[test]
fn m86_water_cover_grows_with_its_body_and_turns_to_a_mirror_at_the_horizon() {
    assert!(water_cover(0.0, 1.0) <= WATER_F0 + 1e-6, "clear water from above hides almost nothing");
    assert!(water_cover(0.0, 0.05) > 0.7 && water_cover(0.9, 0.05) > 0.95, "grazing water is a mirror");
    for i in 0..20 {
        let (a, b) = (i as f32 / 20.0, (i + 1) as f32 / 20.0);
        assert!(water_cover(b, 0.7) > water_cover(a, 0.7) && water_cover(0.3, a) > water_cover(0.3, b));
    }
    // Over the RTS camera's angles a ford stays something one sees through.
    let ford = water_surface_tint(0.3, &Coh2WaterGpuParams::default());
    assert!(water_cover(ford[3], 0.75) < 0.45, "{}", water_cover(ford[3], 0.75));
    let [r, g, b] = WATER_ABSORB_PER_M;
    assert!(r > g && g > b, "red is lost first");
}

// ----- Ground --------------------------------------------------------------------

/// A field of one paint layer: even grey, level, `spc` in its specular map, with one
/// wetness everywhere.
fn field(flags: u32, grey: u8, spc: u8, bank: u8, winter: f32) -> PreloadedTerrainPbr {
    let texels = (TILE_TEXELS * TILE_TEXELS) as usize;
    let fill = |texel: [u8; 4]| texel.repeat(texels);
    let mut layer_params = [Vec4::ZERO; MAX_TERRAIN_LAYERS];
    layer_params[0] = Vec4::new(1.0 / TILE_BASE_METERS, 1.0, 0.0, flags as f32);
    PreloadedTerrainPbr {
        layer_count: 1,
        world_w: 80.0,
        world_h: 80.0,
        layer_params,
        layer_scale_v: [Vec4::splat(1.0 / TILE_BASE_METERS); 4],
        diffuse_rgba: fill([grey, grey, grey, 255]),
        normal_rgba: fill([128, 128, 255, 255]),
        specular_rgba: fill([spc, spc, spc, 255]),
        weight_rgba: vec![0; 4 * 4],
        weight_width: 1,
        weight_height: 1,
        layer_surfaces: Vec::new(),
        wetness_rgba: vec![bank, 0, 0, 255],
        wetness_width: 1,
        wetness_height: 1,
        wet_rect: Vec4::new(-40.0, -40.0, 1.0 / 80.0, 1.0 / 80.0),
        surface: Vec4::new(winter, 0.0, 0.0, 0.0),
    }
}

/// How bright the ground is where the sun stands behind it, as a mirror would show it, and
/// where it stands behind the camera.
fn ground_in_the_sun(stage: &mut Stage, field: PreloadedTerrainPbr) -> [(f32, f32); 2] {
    let world = stage.app.world_mut();
    let mesh = world.resource_mut::<Assets<Mesh>>().add(sheet(80.0, 0.0, [1.0; 4]));
    let material = create_terrain_pbr_material(field, &mut world.resource_mut::<Assets<Image>>());
    let material = world.resource_mut::<Assets<Coh2TerrainMaterial>>().add(material);
    let ground = world.spawn((Mesh3d(mesh), MeshMaterial3d(material))).id();
    let seen = [-1.0, 1.0].map(|z| {
        let sun = sun_from(stage.app.world_mut(), Vec3::new(0.0, 1.0, z).normalize(), 2_000.0);
        let picture = stage.shoot();
        stage.app.world_mut().despawn(sun);
        // The mean, and how far apart the bright and the dark tenth of the field are.
        let mut all: Vec<f32> = (0..PX)
            .flat_map(|y| (0..PX).map(move |x| (x, y)))
            .map(|(x, y)| srgb_unit_to_linear(picture.at(x, y)[1] as f32 / 255.0))
            .collect();
        all.sort_by(f32::total_cmp);
        let tenth = |i: usize| all[all.len() * i / 10];
        (all.iter().sum::<f32>() / all.len() as f32, tenth(9) / tenth(1).max(1e-4))
    });
    stage.app.world_mut().despawn(ground);
    seen
}

/// Wet, muddy and packed ground catches the sun where dry earth stays matte, and is no
/// brighter for it from the other side.
#[test]
fn m86_wet_banks_mud_and_snow_catch_the_sun_and_dry_earth_does_not() {
    let Some(mut stage) = Stage::new(PX, PX, |app| {
        app.add_plugins(Coh2TerrainPlugin);
    }) else {
        return;
    };
    stage.app.world_mut().insert_resource(GlobalAmbientLight { color: Color::WHITE, brightness: 60.0, ..default() });
    stage.look(Transform::from_xyz(0.0, 60.0, 60.0).looking_at(Vec3::ZERO, Vec3::Y), 50.0, 34.0);
    let mut look = |name: &str, f: PreloadedTerrainPbr| {
        let [toward, away] = ground_in_the_sun(&mut stage, f);
        println!("{name}: toward the sun {toward:.3?}, away from it {away:.3?}");
        (toward, away)
    };
    let dry = look("dry earth", field(0, 90, 60, 0, 0.0));
    let bank = look("wet bank", field(0, 90, 60, 255, 0.0));
    let mud = look("mud", field(LAYER_FLAG_MUD, 90, 60, 0, 0.0));
    let snow = look("snow", field(LAYER_FLAG_SNOW, 200, 60, 0, 1.0));
    let shine = |g: ((f32, f32), (f32, f32))| g.0.0 / g.1.0;
    assert!(shine(dry) < 1.35, "dry earth is matte: {}", shine(dry));
    assert!(shine(bank) > 3.0 * shine(dry), "a film of water mirrors: {}", shine(bank));
    assert!(bank.1.0 < 0.8 * dry.1.0, "and is darker from the other side");
    assert!(shine(mud) > 1.1 * shine(dry), "mud has a sheen: {}", shine(mud));
    // The sheen lies in the hollows: toward the sun the field is less even than away from it.
    assert!(mud.0.1 > dry.0.1 * 1.05, "mud {} dry {}", mud.0.1, dry.0.1);
    assert!(shine(snow) > 1.0 && shine(snow) < 1.6, "snow glances, it does not glare: {}", shine(snow));
}

/// The specular map's own range: the matte half stays where it was, streaks stand out.
#[test]
fn m86_bright_specular_texels_gloss_and_matte_ones_stay_matte() {
    let was = |s: f32| (0.97 - s * 0.30).clamp(0.68, 0.97);
    for s in [0.0, 0.1, 0.2, 0.3, 0.4] {
        assert!((matte_roughness_from_spc_luma(s) - was(s)).abs() < 0.015 && matte_roughness_from_spc_luma(s) >= was(s));
    }
    for s in [0.65, 0.75, 0.9] {
        assert!(matte_roughness_from_spc_luma(s) < was(s) - 0.005, "{s}");
    }
    assert!(COH2_TERRAIN_WESL.contains("var rough = clamp(0.97 - s * (0.20 + 0.18 * s), 0.68, 0.97);"));
}

// ----- Shadows -------------------------------------------------------------------

/// With the game's own cascades, at the retail zoom and at the farthest: the shadow of a
/// thing on the ground begins at its foot and keeps most of its length, and ground in the
/// sun has no shadow of its own, level or sloping, under every height of sun.
#[test]
fn m86_shadows_begin_at_the_foot_of_things_and_never_speckle_the_ground() {
    const SIZE: UVec2 = UVec2::new(1920, 1088);
    const CRATE_M: f32 = 0.5;
    let Some(mut stage) = Stage::new(SIZE.x, SIZE.y, |app| {
        app.insert_resource(bevy::light::DirectionalLightShadowMap { size: 2048 });
    }) else {
        return;
    };
    let world = stage.app.world_mut();
    world.insert_resource(GlobalAmbientLight { color: Color::WHITE, brightness: 60.0, ..default() });
    let ground = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().size(400.0, 400.0).build());
    let cube = world.resource_mut::<Assets<Mesh>>().add(Cuboid::from_length(CRATE_M));
    let grey = StandardMaterial { base_color: Color::srgb(0.6, 0.6, 0.6), reflectance: 0.0, perceptual_roughness: 1.0, ..default() };
    let grey = world.resource_mut::<Assets<StandardMaterial>>().add(grey);
    let floor = world.spawn((Mesh3d(ground), MeshMaterial3d(grey.clone()), Transform::IDENTITY)).id();
    let thing = world.spawn((Mesh3d(cube), MeshMaterial3d(grey), Transform::from_xyz(0.0, CRATE_M * 0.5, 0.0))).id();
    let camera = stage.look(Transform::IDENTITY, 1.0, 1.0);
    let lens = Projection::Perspective(PerspectiveProjection { fov: 45f32.to_radians(), ..default() });
    stage.app.world_mut().entity_mut(camera).insert(lens);

    for (away, keeps) in [(crate::retail_max_camera_distance(), 0.7), (92.0, 0.0)] {
        let eye = away * Vec3::new(0.0, crate::RTS_CAMERA_PITCH.sin(), crate::RTS_CAMERA_PITCH.cos());
        *stage.app.world_mut().get_mut::<Transform>(camera).unwrap() =
            Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y);
        // Langres' sun stands at 32 degrees, most others at 40 to 52.
        for elevation in [15.0f32, 22.0, 32.0, 42.0, 52.0, 70.0] {
            let (sin, cos) = elevation.to_radians().sin_cos();
            // From the right: the shadow falls to the left, in plain view.
            let sun = sun_from(stage.app.world_mut(), Vec3::new(cos, sin, 0.0), 6_000.0);
            stage.app.world_mut().entity_mut(sun).insert(crate::sun_shadow_cascades());
            let mut shoot = |shadows: bool, lean: f32, there: Visibility| {
                let world = stage.app.world_mut();
                let mut light = world.get_mut::<DirectionalLight>(sun).unwrap();
                light.shadow_maps_enabled = shadows;
                (light.shadow_depth_bias, light.shadow_normal_bias) = sun_shadow_bias(elevation);
                world.entity_mut(thing).insert(there);
                *world.get_mut::<Transform>(floor).unwrap() =
                    Transform::from_rotation(Quat::from_rotation_z(lean.to_radians()));
                stage.shoot()
            };
            // The bare ground is as bright with shadows on as with none at all.
            for lean in [0.0f32, 10.0, -10.0] {
                let [clean, bare] = [false, true].map(|shadows| shoot(shadows, lean, Visibility::Hidden));
                let speckles = (SIZE.y / 8..SIZE.y * 7 / 8)
                    .flat_map(|y| (SIZE.x / 8..SIZE.x * 7 / 8).map(move |x| (x, y)))
                    .filter(|&(x, y)| clean.at(x, y)[1] - bare.at(x, y)[1] > 4)
                    .count();
                assert_eq!(speckles, 0, "sun at {elevation}, seen from {away} m, ground leaning {lean}: it shades itself");
            }
            let [clean, picture] = [false, true].map(|shadows| shoot(shadows, 0.0, Visibility::Visible));
            let world = stage.app.world();
            let (lens, from) = (world.get::<Camera>(camera).unwrap(), world.get::<GlobalTransform>(camera).unwrap());
            let shaded = |d: f32| {
                let at = lens.world_to_viewport(from, Vec3::new(-CRATE_M * 0.5 - d, 0.0, 0.0)).unwrap();
                let (x, y) = (at.x as u32, at.y as u32);
                picture.at(x, y)[1] < clean.at(x, y)[1] * 3 / 4
            };
            let reach = CRATE_M * cos / sin;
            let dark: Vec<f32> = (1..120).map(|i| i as f32 * 0.02).filter(|d| shaded(*d)).collect();
            let (first, last) = (dark.first().copied().unwrap_or(9.0), dark.last().copied().unwrap_or(0.0));
            println!("sun at {elevation}, from {away} m: a shadow from {first:.2} to {last:.2} m of {reach:.2}");
            if keeps > 0.0 {
                assert!(first <= 0.06, "sun at {elevation}: the shadow stands {first} m off");
                assert!(last > reach * keeps && last < reach + 0.1, "sun at {elevation}: {last} m long, not {reach}");
            }
            stage.app.world_mut().despawn(sun);
        }
    }
}
