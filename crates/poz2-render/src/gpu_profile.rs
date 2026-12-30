//! Where the graphics card spends a frame, for `--fps-bench`.
//!
//! Bevy times some of its passes and leaves others out (ambient occlusion, tone mapping, FXAA,
//! the interface), so its numbers do not add up to a frame. Here the battlefield's render
//! schedule is cut into stages by marks that write the card's own clock, from the first pass to
//! the last. Only the benchmark adds this; the game carries none of it.

use std::collections::BTreeMap;

use std::time::Instant;

use bevy::core_pipeline::deferred::node::late_deferred_prepass;
use bevy::core_pipeline::prepass::node::early_prepass;
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::upscaling::upscaling;
use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::{Core3d, Core3dSystems};
use bevy::diagnostic::DiagnosticsStore;
use bevy::ecs::schedule::ScheduleConfigs;
use bevy::ecs::system::ScheduleSystem;
use bevy::pbr::{
    EARLY_SHADOW_PASS, allocate_uniforms, main_transmissive_pass_3d, per_view_shadow_pass,
    shared_shadow_pass,
};
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::diagnostic::{DiagnosticsRecorder, RecordDiagnostics, RenderDiagnosticsPlugin};
use bevy::render::renderer::{PendingCommandBuffers, RenderDevice};
use bevy::ui_render::ui_pass;

/// The whole of the battlefield camera's work.
const FRAME: &str = "gpu_frame";
/// The stages in the order they run; mark `i` begins stage `i`.
const STAGES: [&str; 7] = [
    "gpu_1_shadows",
    "gpu_2_prepass",
    "gpu_3_ssao_opaque",
    "gpu_4_transparent",
    "gpu_5_bloom_tonemap_fxaa",
    "gpu_6_ui",
    "gpu_7_upscale",
];
/// Bevy's own time for ambient occlusion, a part of the third stage: no mark can stand behind it,
/// since Bevy does not give its system away.
const OCCLUSION: &str = "ssao";

/// Ends the stage before it and begins its own. The recorder pairs a beginning with its end by
/// the thread it is on, so a mark has the world to itself: such systems all run on the render
/// thread, where a pass may run on any.
fn mark<const I: usize>(world: &mut World) {
    let Some(recorder) = world.get_resource::<DiagnosticsRecorder>() else { return };
    let mut encoder = world.resource::<RenderDevice>().create_command_encoder(&default());
    if I == 0 {
        recorder.begin_time_span(&mut encoder, FRAME.into());
    } else {
        recorder.end_time_span(&mut encoder);
    }
    match STAGES.get(I) {
        Some(stage) => recorder.begin_time_span(&mut encoder, (*stage).into()),
        None => recorder.end_time_span(&mut encoder),
    }
    world.resource_mut::<PendingCommandBuffers>().push_encoder(encoder, "gpu_mark");
}

/// The marks, each with what runs right before and right after it.
fn marks() -> ScheduleConfigs<ScheduleSystem> {
    (
        mark::<0>.before(allocate_uniforms),
        // A shadow map is drawn before the prepass or beside it; here it goes first, so that
        // each has its own time.
        mark::<1>
            .after(per_view_shadow_pass::<EARLY_SHADOW_PASS>)
            .after(shared_shadow_pass::<EARLY_SHADOW_PASS>)
            .before(early_prepass),
        mark::<2>.after(late_deferred_prepass).in_set(Core3dSystems::Prepass),
        mark::<3>.after(main_opaque_pass_3d).before(main_transmissive_pass_3d).before(main_transparent_pass_3d),
        mark::<4>.after(Core3dSystems::MainPass).before(Core3dSystems::EarlyPostProcess).before(tonemapping),
        mark::<5>.after(Core3dSystems::PostProcess).before(ui_pass),
        mark::<6>.after(ui_pass).before(upscaling),
        mark::<7>.after(upscaling),
    )
        .chain()
}

pub(crate) struct GpuProfilePlugin;

impl Plugin for GpuProfilePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(RenderDiagnosticsPlugin).init_resource::<GpuTimes>().add_systems(Update, add_up);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(Core3d, marks());
        }
    }
}

/// Milliseconds of each stage so far, and over how many frames.
#[derive(Resource, Default)]
pub(crate) struct GpuTimes(BTreeMap<String, (f64, u32, Option<Instant>)>);

impl GpuTimes {
    /// Forget the warm-up.
    pub fn restart(&mut self) {
        for (sum, count, _) in self.0.values_mut() {
            (*sum, *count) = (0.0, 0);
        }
    }

    /// `(name, mean ms a frame)`, the whole frame first.
    pub fn means(&self) -> Vec<(&str, f64)> {
        self.0.iter().filter(|(_, v)| v.1 > 0).map(|(k, v)| (k.as_str(), v.0 / f64::from(v.1))).collect()
    }
}

fn add_up(store: Res<DiagnosticsStore>, mut times: ResMut<GpuTimes>) {
    for d in store.iter() {
        let Some(name) = d.path().as_str().strip_prefix("render/").and_then(|n| n.strip_suffix("/elapsed_gpu")) else {
            continue;
        };
        // Bevy's own per-cascade and per-pass spans nest in the stages: only the stages count, and
        // ambient occlusion.
        let stage = name.rsplit('/').next().unwrap_or(name);
        if stage != FRAME && stage != OCCLUSION && !STAGES.contains(&stage) {
            continue;
        }
        let Some(measured) = d.measurement() else { continue };
        let row = times.0.entry(stage.to_string()).or_default();
        if row.2 != Some(measured.time) {
            row.2 = Some(measured.time);
            row.0 += measured.value;
            row.1 += 1;
        }
    }
}
