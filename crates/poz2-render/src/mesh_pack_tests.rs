use bevy::mesh::{Indices, PrimitiveTopology, VertexFormat};

use super::*;
use crate::test_pictures::Stage;

/// A ball for the card alone, with everything a model has.
fn ball(radius: f32, repeats: f32) -> Mesh {
    let mut ball = Sphere::new(radius).mesh().uv(24, 16);
    if let Some(VertexAttributeValues::Float32x2(uvs)) = ball.attribute_mut(Mesh::ATTRIBUTE_UV_0) {
        uvs.iter_mut().for_each(|uv| *uv = [uv[0] * repeats - 1.5, uv[1]]);
    }
    ball.generate_tangents().unwrap();
    ball.asset_usage = RenderAssetUsages::RENDER_WORLD;
    ball
}

fn format_of(mesh: &Mesh, attribute: impl Into<bevy::mesh::MeshVertexAttributeId>) -> VertexFormat {
    mesh.attribute(attribute).unwrap().into()
}

#[test]
fn a_corner_takes_half_the_room() {
    let plain = ball(1.0, 2.0);
    let packed = small(plain.clone());
    assert_eq!((plain.get_vertex_size(), packed.get_vertex_size()), (48, 24));
    assert!(matches!(packed.indices(), Some(Indices::U16(_))));

    let count = plain.count_vertices();
    let skinned = plain
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; count]))
        .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0, 0.0, 0.0, 0.0]; count]);
    assert_eq!((skinned.get_vertex_size(), small(skinned).get_vertex_size()), (72, 40));
}

#[test]
fn a_mesh_that_is_still_read_keeps_its_numbers_and_so_does_a_sheet_that_repeats_often() {
    let mut read = ball(1.0, 1.0);
    read.asset_usage = RenderAssetUsages::default();
    assert_eq!(small(read).get_vertex_size(), 48);

    let wall = small(ball(1.0, 40.0));
    assert_eq!(format_of(&wall, Mesh::ATTRIBUTE_UV_0), VertexFormat::Float32x2);
    assert_eq!(format_of(&wall, Mesh::ATTRIBUTE_NORMAL), VertexFormat::Snorm16x2);

    // Nothing to pack is no error.
    small(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD));
}

#[test]
fn corners_no_triangle_has_are_left_out() {
    let whole = ball(1.0, 1.0);
    let mut part = whole.clone();
    let triangles: Vec<u32> = whole.indices().unwrap().iter().skip(300).take(30).map(|i| i as u32).collect();
    part.insert_indices(Indices::U32(triangles.clone()));
    let part = small(part);
    assert!(part.count_vertices() <= 30, "{} corners for ten triangles", part.count_vertices());
    let places = |mesh: &Mesh| mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap().to_vec();
    let (all, kept) = (places(&whole), places(&part));
    let drawn: Vec<_> = part.indices().unwrap().iter().map(|i| kept[i]).collect();
    assert_eq!(drawn, triangles.iter().map(|i| all[*i as usize]).collect::<Vec<_>>());
}

/// A chequered ball with a dent map, lit from the side with shadows on: packed and not, it is the
/// same picture.
#[test]
fn a_packed_model_looks_as_it_did() {
    const PX: u32 = 160;
    let Some(mut stage) = Stage::new(PX * 2, PX, |_| {}) else { return };
    stage.look(Transform::from_xyz(0.0, 0.0, 20.0), 12.0, 6.0);
    let world = stage.app.world_mut();
    world.spawn((
        DirectionalLight { illuminance: 8_000.0, ..default() },
        Transform::from_xyz(3.0, 5.0, 6.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    let chequers = (0..64u32 * 64).flat_map(|i| if (i / 8 + i / 512).is_multiple_of(2) { [220, 60, 40, 255] } else { [40, 90, 200, 255] });
    let dents = (0..64u32 * 64).flat_map(|i| [if i % 16 < 8 { 90 } else { 166 }, 128, 240, 255]);
    let mut images = world.resource_mut::<Assets<Image>>();
    let colours = images.add(crate::props::prop_linear_image(64, 64, chequers.collect(), crate::props::MipMode::Linear));
    let dents = images.add(crate::props::normal_image_rg8(64, 64, dents.collect()));
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color_texture: Some(colours),
        normal_map_texture: Some(dents),
        perceptual_roughness: 0.5,
        ..default()
    });
    for (x, mesh) in [(-3.0, ball(2.4, 2.0)), (3.0, small(ball(2.4, 2.0)))] {
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        world.spawn((Mesh3d(mesh), MeshMaterial3d(material.clone()), Transform::from_xyz(x, 0.0, 0.0)));
    }
    let picture = stage.shoot();
    let (mut off, mut seen) = (0u64, std::collections::HashSet::new());
    for (x, y) in (0..PX).flat_map(|x| (0..PX).map(move |y| (x, y))) {
        let (plain, packed) = (picture.at(x, y), picture.at(x + PX, y));
        off += (0..3).map(|c| u64::from(plain[c].abs_diff(packed[c]))).sum::<u64>();
        seen.insert(plain);
    }
    assert!(seen.len() > 200, "a lit ball has many shades: {}", seen.len());
    // The eye looks along the middle, so one ball is seen a hair more from the left.
    let mean = off as f32 / (PX * PX * 3) as f32;
    assert!(mean < 1.0, "{mean} of 255 apart");
}
