//! Whether everything in view can be drawn yet.
//!
//! What a material looks like on the graphics card is worked out the first time something of it
//! comes into view, beside the game, and until then the thing is left out: only the hole it cuts
//! into what is behind it is there. At the start of a match that is everything at once.

use bevy::prelude::*;
use bevy::render::render_resource::PipelineCache;
use bevy::render::{Render, RenderApp, RenderSystems};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many are being worked out. Written by the renderer after each frame it draws.
#[derive(Resource, Clone, Default)]
pub(crate) struct ShadersWaiting(Arc<AtomicUsize>);

impl ShadersWaiting {
    pub(crate) fn count(&self) -> usize {
        self.0.load(Ordering::Acquire)
    }
}

pub(crate) struct ShadersReadyPlugin;

impl Plugin for ShadersReadyPlugin {
    fn build(&self, app: &mut App) {
        let waiting = ShadersWaiting::default();
        app.insert_resource(waiting.clone());
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.insert_resource(waiting).add_systems(Render, count_the_waiting.in_set(RenderSystems::Cleanup));
        }
    }
}

fn count_the_waiting(cache: Res<PipelineCache>, waiting: Res<ShadersWaiting>) {
    waiting.0.store(cache.waiting_pipelines().count(), Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_pictures::Stage;

    /// A material nobody has seen yet is waited for, and then no longer.
    #[test]
    fn what_comes_into_view_is_waited_for() {
        let Some(mut stage) = Stage::new(64, 64, |app| {
            app.add_plugins(ShadersReadyPlugin);
        }) else {
            return;
        };
        let waiting = stage.app.world().resource::<ShadersWaiting>().clone();
        let world = stage.app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh());
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        world.spawn((Mesh3d(mesh), MeshMaterial3d(material)));
        stage.look(Transform::from_xyz(0.0, 5.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z), 1.0, 1.0);
        let most = (0..20).map(|_| {
            stage.app.update();
            waiting.count()
        });
        assert!(most.max().unwrap() > 0, "the first frames have something to wait for");
        assert_ne!(stage.shoot().at(32, 32), [0; 3]);
        stage.app.update();
        assert_eq!(waiting.count(), 0, "it is drawn");
    }
}
