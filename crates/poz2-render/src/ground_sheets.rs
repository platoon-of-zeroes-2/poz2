//! What lies flat on the ground is drawn before everything that stands or floats over it.
//!
//! Blended meshes are drawn back to front by the distance of one point each. Roads, decals,
//! ground stamps, water, territory lines and tread marks are whole-map sheets with their point
//! somewhere on the map, so wherever the camera looked at ground beyond it, smoke, dust and
//! fire counted as farther away than the road under them: the road was painted over the smoke.
//! Every sheet marked [`LiesOnGround`] now sorts ahead of all of them, and among themselves the
//! sheets keep the order their depth biases give.
//!
//! The point is the entity's own place, asked anew every frame. Bevy takes the middle of the
//! mesh as it was when the mesh came into view: a puff of smoke that drifts would be sorted by
//! where it began, and sheets of the whole map by where their paint happens to lie, so that a
//! capture ring near the camera was painted over the fog of war it should lie under.

use bevy::core_pipeline::core_3d::{Transparent3d, TransparentSortingInfo3d};
use bevy::pbr::{MeshInputUniform, MeshUniform, RenderMeshInstances, get_mesh_instance_world_from_local};
use bevy::prelude::*;
use bevy::render::batching::gpu_preprocessing::BatchedInstanceBuffers;
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::sync_world::MainEntity;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use std::collections::HashSet;

/// A blended sheet on the ground, its mesh in world coordinates and its transform the identity.
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct LiesOnGround;

/// How much farther away (m) than it is a ground sheet counts when the frame is sorted: more
/// than any map is wide, and few enough digits that a bias step of 0.001 m survives in an `f32`.
const GROUND_SHEET_BEHIND_M: f32 = 4096.0;

/// The depth bias a mesh of bias `bias` is sorted with. It may be asked of its own answer: Bevy
/// keeps what it is told about a mesh for as long as the mesh is in view.
fn sorted_bias(bias: f32, on_ground: bool) -> f32 {
    let moved = bias < -0.5 * GROUND_SHEET_BEHIND_M;
    if on_ground && !moved { bias - GROUND_SHEET_BEHIND_M } else { bias }
}

/// The sheets on the ground.
#[derive(Resource, Default)]
struct GroundSheets(HashSet<MainEntity>);

pub(crate) struct GroundSheetsPlugin;

impl Plugin for GroundSheetsPlugin {
    fn build(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.init_resource::<GroundSheets>().add_systems(ExtractSchedule, take_sheets).add_systems(
            Render,
            sort_by_place.after(RenderSystems::Queue).before(RenderSystems::PhaseSort),
        );
    }
}

fn take_sheets(mut taken: ResMut<GroundSheets>, sheets: Extract<Query<Entity, With<LiesOnGround>>>) {
    taken.0.clear();
    taken.0.extend(sheets.iter().map(MainEntity::from));
}

/// The world place of everything blended, asked of what the mesh is about to be drawn with.
fn sort_by_place(
    sheets: Res<GroundSheets>,
    meshes: Res<RenderMeshInstances>,
    buffers: Option<Res<BatchedInstanceBuffers<MeshUniform, MeshInputUniform>>>,
    mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>,
) {
    for item in phases.values_mut().flat_map(|phase| phase.items.values_mut()) {
        let TransparentSortingInfo3d::Sorted { mesh_center, depth_bias } = &mut item.sorting_info else { continue };
        let drawn = item.entity.1;
        if sheets.0.contains(&drawn) {
            *depth_bias = sorted_bias(*depth_bias, true);
        }
        if let Some(mesh) = meshes.render_mesh_queue_data(drawn) {
            *mesh_center = get_mesh_instance_world_from_local(drawn, mesh.current_uniform_index, &meshes, buffers.as_deref()).translation;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::{DECAL_DEPTH_BIAS, ROAD_RIBBON_DEPTH_BIAS, WATER_DEPTH_BIAS};

    #[test]
    fn m87_smoke_is_drawn_over_the_road_wherever_the_camera_looks() {
        // Smoke 60 m before the camera, the middle of the map (the origin of every sheet) far
        // ahead, under it, or far behind it.
        // Farther is less.
        let smoke = -60.0 + sorted_bias(0.0, false);
        for middle in [-700.0f32, -60.0, 0.0, 500.0] {
            let sheet = |bias: f32| middle + sorted_bias(bias, true);
            let order = [
                sheet(DECAL_DEPTH_BIAS),
                sheet(ROAD_RIBBON_DEPTH_BIAS),
                sheet(ROAD_RIBBON_DEPTH_BIAS + 0.001),
                sheet(crate::tread_marks::TREAD_DEPTH_BIAS),
                sheet(WATER_DEPTH_BIAS),
                smoke,
            ];
            assert!(order.windows(2).all(|w| w[0] < w[1]), "middle of the map at {middle}: {order:?}");
        }
        for bias in [-1.0, DECAL_DEPTH_BIAS, crate::fallen_soldiers::BLOOD_DEPTH_BIAS] {
            let once = sorted_bias(bias, true);
            assert_eq!(sorted_bias(once, true), once, "the same in every frame it is in view");
        }
    }
}
