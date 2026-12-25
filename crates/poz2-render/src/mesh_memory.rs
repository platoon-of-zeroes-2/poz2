//! M85: gives back the graphics memory of meshes that changed.
//!
//! Bevy 0.15 keeps the vertices and the indices of many meshes in a few large buffers. A mesh
//! that changed gets a new place there, and the old one is forgotten without being freed: the
//! buffers fill up and grow with every change. The capture circles change in every frame, the
//! ground and its roads with every shell.

use bevy::prelude::*;
use bevy::render::mesh::RenderMesh;
use bevy::render::mesh::allocator::{MeshAllocator, allocate_and_free_meshes};
use bevy::render::render_asset::ExtractedAssets;
use bevy::render::{Render, RenderApp, RenderSet};

pub(crate) struct MeshMemoryPlugin;

impl Plugin for MeshMemoryPlugin {
    fn build(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.add_systems(Render, free_old_places.in_set(RenderSet::PrepareAssets).before(allocate_and_free_meshes));
    }
}

/// Meshes that are there already and come again give up their place first.
fn free_old_places(world: &mut World) {
    let (Some(come), Some(places)) =
        (world.get_resource::<ExtractedAssets<RenderMesh>>(), world.get_resource::<MeshAllocator>())
    else {
        return;
    };
    let again = come.extracted.iter().map(|(id, _)| *id).filter(|id| places.mesh_vertex_slice(id).is_some());
    let gone = ExtractedAssets::<RenderMesh> { removed: again.collect(), ..default() };
    if gone.removed.is_empty() {
        return;
    }
    // Bevy frees the places of meshes that are gone, and for one run of its system these are.
    let come = std::mem::replace(&mut *world.resource_mut::<ExtractedAssets<RenderMesh>>(), gone);
    if let Err(e) = world.run_system_cached(allocate_and_free_meshes) {
        error!("the old places of changed meshes stay taken: {e}");
    }
    *world.resource_mut::<ExtractedAssets<RenderMesh>>() = come;
}

#[cfg(test)]
mod tests {
    use bevy::render::RenderApp;

    use super::*;
    use crate::test_pictures::Stage;

    /// A mesh that changes in every frame stays in the memory it had. Bevy alone takes more and
    /// more for it.
    #[test]
    fn m85_a_changed_mesh_gives_its_old_memory_back() {
        let size_after = |changes: usize, plugin: bool| -> Option<(u64, u32)> {
            let mut stage = Stage::new(64, 64, |app| {
                if plugin {
                    app.add_plugins(MeshMemoryPlugin);
                }
            })?;
            let strip = |i: usize| Plane3d::default().mesh().subdivisions(100 + i as u32 % 3).build();
            let world = stage.app.world_mut();
            let mesh = world.resource_mut::<Assets<Mesh>>().add(strip(0));
            let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
            world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material)));
            stage.look(Transform::from_xyz(0.0, 5.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z), 1.0, 1.0);
            for i in 0..changes {
                stage.app.world_mut().resource_mut::<Assets<Mesh>>().insert(&mesh, strip(i));
                stage.app.update();
            }
            let picture = stage.shoot();
            assert_ne!(picture.at(32, 32), [0; 3], "it is still drawn");
            let places = stage.app.sub_app(RenderApp).world().resource::<MeshAllocator>();
            let place = places.mesh_vertex_slice(&mesh.id()).unwrap();
            assert_eq!(place.range.len(), (102 + (changes - 1) % 3) * (102 + (changes - 1) % 3), "the last one");
            Some((place.buffer.size(), place.range.start))
        };
        let Some(few) = size_after(2, true) else { return };
        let many = size_after(60, true).unwrap();
        println!("the buffer: {few:?} after 2 changes, {many:?} after 60");
        assert_eq!(few.0, many.0);
        let alone = size_after(60, false).unwrap();
        println!("Bevy alone: {alone:?} after 60");
        assert!(alone.0 > 8 * many.0, "Bevy frees it by itself now, this module can go: {alone:?}");
    }
}
