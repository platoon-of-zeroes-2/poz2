//! What is blended over something else is lit by its own bumps.
//!
//! For ambient occlusion the normals of everything solid are drawn first, and the solid things
//! then read theirs back instead of working them out twice. Nothing blended is in that picture:
//! what it finds there belongs to the ground under it. Bevy 0.20 has it read them all the same,
//! and the furrows of a ploughed field, the ruts of a road and the ripples of a river lie flat.
//!
//! The low presets light the sheets as they light the ground under them (`plain_ground.rs`).

use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::Arc;

use bevy::material::key::ErasedMaterialPipelineKey;
use bevy::material::specialize::UserSpecializeFn;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{Material, MaterialPipeline, MaterialPipelineKey, PreparedMaterial};
use bevy::prelude::*;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::render_resource::{RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::render::{Render, RenderApp, RenderSystems};

pub(crate) struct SheetNormalsPlugin;

impl Plugin for SheetNormalsPlugin {
    fn build(&self, app: &mut App) {
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.insert_resource(OwnNormals::default()).add_systems(
                Render,
                keep_own_normals.after(RenderSystems::PrepareAssets).before(RenderSystems::Specialize),
            );
        }
    }
}

/// How each kind of material here that can be blended is set up.
#[derive(Resource)]
struct OwnNormals(HashMap<TypeId, UserSpecializeFn>);

impl Default for OwnNormals {
    fn default() -> Self {
        fn of<M: Material<Data: Clone>>() -> (TypeId, UserSpecializeFn) {
            (TypeId::of::<M>(), with_own_normals::<M>)
        }
        Self(HashMap::from([
            of::<StandardMaterial>(),
            of::<crate::terrain::Coh2WaterMaterial>(),
            of::<crate::ice_surface::IceSheetMaterial>(),
            of::<crate::seated::SeatedMaterial>(),
            of::<crate::house_walls::HouseWallMaterial>(),
            of::<crate::tank_wrecks::WreckMaterial>(),
        ]))
    }
}

/// Before anything new is set up for the graphics card.
fn keep_own_normals(own: Res<OwnNormals>, mut materials: ResMut<ErasedRenderAssets<PreparedMaterial>>) {
    for (id, material) in materials.iter_mut() {
        // Held by nobody else until it is first drawn.
        if let (Some(set_up), Some(properties)) = (own.0.get(&id.type_id()), Arc::get_mut(&mut material.properties)) {
            properties.user_specialize = Some(*set_up);
        }
    }
}

/// As Bevy does it, but what does not hide what is behind it leaves the normals drawn first alone.
fn with_own_normals<M: Material<Data: Clone>>(
    pipeline: &dyn Any,
    descriptor: &mut RenderPipelineDescriptor,
    mesh: &MeshVertexBufferLayoutRef,
    key: ErasedMaterialPipelineKey,
) -> Result<(), SpecializedMeshPipelineError> {
    let solid = descriptor.depth_stencil.as_ref().is_none_or(|depth| depth.depth_write_enabled != Some(false));
    if !solid && let Some(fragment) = &mut descriptor.fragment {
        fragment.shader_defs.retain(|def| *def != "LOAD_PREPASS_NORMALS".into());
    }
    if !solid && TypeId::of::<M>() == TypeId::of::<StandardMaterial>() {
        crate::plain_ground::sheet(descriptor);
    }
    let pipeline = pipeline.downcast_ref::<MaterialPipeline>().expect("the pipeline of a material");
    let key = MaterialPipelineKey { mesh_key: key.mesh_key.downcast(), bind_group_data: key.material_key.to_key() };
    M::specialize(pipeline, descriptor, mesh, key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_pictures::Stage;
    use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};

    /// Two blended sheets on level ground under a low sun: the one that leans to it is bright, the
    /// one that leans away is dark.
    #[test]
    fn a_blended_sheet_is_lit_by_its_own_bumps() {
        let Some(mut stage) = Stage::new(64, 64, |app| {
            app.add_plugins(SheetNormalsPlugin);
        }) else {
            return;
        };
        let world = stage.app.world_mut();
        let ground = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let sheet = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial { alpha_mode: AlphaMode::Blend, ..default() });
        let level = Plane3d::default().mesh().size(1.0, 1.0).build();
        for (x, lean, material) in [(-0.5, 0.0, &ground), (0.5, 0.0, &ground), (-0.5, -1.0, &sheet), (0.5, 1.0, &sheet)] {
            let normal = Vec3::new(lean, 1.0, 0.0).normalize().to_array();
            let count = level.count_vertices();
            let mesh = level.clone().with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![normal; count]);
            let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
            let above = if lean == 0.0 { 0.0 } else { 0.1 };
            world.spawn((Mesh3d(mesh), MeshMaterial3d(material.clone()), Transform::from_xyz(x, above, 0.0)));
        }
        world.spawn((
            DirectionalLight { illuminance: 3000.0, ..default() },
            Transform::from_xyz(1.0, 1.0, 0.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        let camera = stage.look(Transform::from_xyz(0.0, 5.0, 0.0).looking_at(Vec3::ZERO, Vec3::NEG_Z), 2.0, 2.0);
        stage.app.world_mut().entity_mut(camera).insert((DepthPrepass, NormalPrepass));
        let picture = stage.shoot();
        let (away, toward) = (picture.at(16, 32)[1], picture.at(48, 32)[1]);
        assert!(toward > away + 60, "leaning to the sun {toward}, away from it {away}");
    }
}
