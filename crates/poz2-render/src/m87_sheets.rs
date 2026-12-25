//! M87: what lies flat on the ground is drawn before everything that stands or floats over it.
//!
//! Blended meshes are drawn back to front by the distance of their *origin*. Roads, decals,
//! ground stamps, water, territory lines and tread marks are whole-map sheets with their origin
//! in the middle of the map, so wherever the camera looked at ground beyond it, smoke, dust and
//! fire counted as farther away than the road under them: the road was painted over the smoke.
//! Every sheet marked [`LiesOnGround`] now sorts ahead of all of them, and among themselves the
//! sheets keep the order their depth biases give.

use bevy::core_pipeline::core_3d::Transparent3d;
use bevy::prelude::*;
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::sync_world::MainEntity;
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSet};
use std::collections::HashSet;

/// A blended sheet on the ground, its mesh in world coordinates and its transform the identity.
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct LiesOnGround;

/// How much farther away (m) than it is a ground sheet counts when the frame is sorted: more
/// than any map is wide, and few enough digits that a bias step of 0.001 m survives in an `f32`.
const GROUND_SHEET_BEHIND_M: f32 = 4096.0;

/// Sort distance of a blended mesh whose own is `distance` (view-space z: farther is less).
fn sort_distance(distance: f32, on_ground: bool) -> f32 {
    if on_ground { distance - GROUND_SHEET_BEHIND_M } else { distance }
}

#[derive(Resource, Default)]
struct GroundSheets(HashSet<MainEntity>);

pub(crate) struct GroundSheetsPlugin;

impl Plugin for GroundSheetsPlugin {
    fn build(&self, app: &mut App) {
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.init_resource::<GroundSheets>().add_systems(ExtractSchedule, take_sheets).add_systems(
            Render,
            put_sheets_first.after(RenderSet::Queue).before(RenderSet::PhaseSort),
        );
    }
}

fn take_sheets(mut taken: ResMut<GroundSheets>, sheets: Extract<Query<Entity, With<LiesOnGround>>>) {
    taken.0.clear();
    taken.0.extend(sheets.iter().map(MainEntity::from));
}

fn put_sheets_first(sheets: Res<GroundSheets>, mut phases: ResMut<ViewSortedRenderPhases<Transparent3d>>) {
    for phase in phases.values_mut() {
        for item in &mut phase.items {
            item.distance = sort_distance(item.distance, sheets.0.contains(&item.entity.1));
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
        let smoke = sort_distance(-60.0, false);
        for middle in [-700.0f32, -60.0, 0.0, 500.0] {
            let sheet = |bias: f32| sort_distance(middle + bias, true);
            let order = [
                sheet(DECAL_DEPTH_BIAS),
                sheet(ROAD_RIBBON_DEPTH_BIAS),
                sheet(ROAD_RIBBON_DEPTH_BIAS + 0.001),
                sheet(crate::m87_treads::TREAD_DEPTH_BIAS),
                sheet(WATER_DEPTH_BIAS),
                smoke,
            ];
            assert!(order.windows(2).all(|w| w[0] < w[1]), "middle of the map at {middle}: {order:?}");
        }
    }
}
