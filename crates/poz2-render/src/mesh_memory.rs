//! M85: the graphics memory of meshes that change.
//!
//! Bevy keeps the vertices and the indices of many meshes in a few large buffers. The capture
//! circles change in every frame, the ground and its roads with every shell, so the place a mesh
//! had there must be free again for the next one. Bevy 0.15 forgot those places, and the client
//! freed them itself; Bevy 0.20 does it, and this test watches that it goes on doing so.

use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::mesh::allocator::MeshAllocator;

use crate::test_pictures::Stage;

/// A mesh that changes in every frame stays in the memory it had.
#[test]
fn m85_a_changed_mesh_gives_its_old_memory_back() {
    let size_after = |changes: usize| -> Option<(u64, u32)> {
        let mut stage = Stage::new(64, 64, |_| {})?;
        let strip = |i: usize| Plane3d::default().mesh().subdivisions(100 + i as u32 % 3).build();
        let world = stage.app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(strip(0));
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material)));
        stage.look(Transform::from_xyz(0.0, 5.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z), 1.0, 1.0);
        for i in 0..changes {
            crate::engine_helpers::put(&mut stage.app.world_mut().resource_mut::<Assets<Mesh>>(), &mesh, strip(i));
            stage.app.update();
        }
        let picture = stage.shoot();
        assert_ne!(picture.at(32, 32), [0; 3], "it is still drawn");
        let places = stage.app.sub_app(RenderApp).world().resource::<MeshAllocator>();
        let place = places.mesh_vertex_slice(&mesh.id()).unwrap();
        assert_eq!(place.range.len(), (102 + (changes - 1) % 3) * (102 + (changes - 1) % 3), "the last one");
        Some((place.buffer.size(), place.range.start))
    };
    let Some(few) = size_after(2) else { return };
    let many = size_after(60).unwrap();
    println!("the buffer: {few:?} after 2 changes, {many:?} after 60");
    assert_eq!(few.0, many.0);
}
