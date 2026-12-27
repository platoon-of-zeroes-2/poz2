//! Where the graphics card spends a frame, for `--fps-bench`.
//!
//! Bevy times some of its passes and leaves others out (ambient occlusion, tone mapping, FXAA,
//! the interface), so its numbers do not add up to a frame. Here the battlefield's render
//! graph is cut into stages by marks that write the card's own clock, from the first pass to
//! the last. Only the benchmark adds this; the game carries none of it.

use std::collections::BTreeMap;

use bevy::core_pipeline::core_3d::graph::{Core3d, Node3d};
use bevy::diagnostic::DiagnosticsStore;
use bevy::pbr::graph::NodePbr;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::diagnostic::{RecordDiagnostics, RenderDiagnosticsPlugin};
use bevy::render::render_graph::{
    InternedRenderLabel, Node, NodeRunError, RenderGraph, RenderGraphContext, RenderLabel,
};
use bevy::render::renderer::RenderContext;
use bevy::ui::graph::NodeUi;

/// The whole of the battlefield camera's work.
const FRAME: &str = "gpu_frame";
/// The stages in the order they run; mark `i` begins stage `i`.
const STAGES: [&str; 8] = [
    "gpu_1_prepass",
    "gpu_2_shadows",
    "gpu_3_ssao",
    "gpu_4_opaque",
    "gpu_5_transparent",
    "gpu_6_bloom_tonemap_fxaa",
    "gpu_7_ui",
    "gpu_8_upscale",
];

#[derive(RenderLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct MarkLabel(usize);

/// Ends the stage before it and begins its own.
struct Mark(usize);

impl Node for Mark {
    fn run<'w>(
        &self,
        _graph: &mut RenderGraphContext,
        context: &mut RenderContext<'w>,
        _world: &'w World,
    ) -> Result<(), NodeRunError> {
        let recorder = context.diagnostic_recorder();
        let encoder = context.command_encoder();
        if self.0 == 0 {
            recorder.begin_time_span(encoder, FRAME.into());
        } else {
            recorder.end_time_span(encoder);
        }
        match STAGES.get(self.0) {
            Some(stage) => recorder.begin_time_span(encoder, (*stage).into()),
            None => recorder.end_time_span(encoder),
        }
        Ok(())
    }
}

/// What runs right before and right after each mark.
fn between() -> [(Option<InternedRenderLabel>, Option<InternedRenderLabel>); STAGES.len() + 1] {
    let l = |label: Node3d| Some(label.intern());
    let shadows = Some(NodePbr::ShadowPass.intern());
    let ssao = Some(NodePbr::ScreenSpaceAmbientOcclusion.intern());
    let ui = Some(NodeUi::UiPass.intern());
    [
        (None, l(Node3d::Prepass)),
        (l(Node3d::EndPrepasses), shadows),
        (shadows, ssao),
        (ssao, l(Node3d::StartMainPass)),
        (l(Node3d::MainOpaquePass), l(Node3d::MainTransmissivePass)),
        (l(Node3d::EndMainPass), l(Node3d::Bloom)),
        (l(Node3d::EndMainPassPostProcessing), ui),
        (ui, l(Node3d::Upscaling)),
        (l(Node3d::Upscaling), None),
    ]
}

pub(crate) struct GpuProfilePlugin;

impl Plugin for GpuProfilePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(RenderDiagnosticsPlugin).init_resource::<GpuTimes>().add_systems(Update, add_up);
    }

    fn finish(&self, app: &mut App) {
        // By now every plugin has put its passes in the graph.
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        let mut graph = render.world_mut().resource_mut::<RenderGraph>();
        let Some(core) = graph.get_sub_graph_mut(Core3d) else { return };
        let there = |core: &RenderGraph, label: &Option<InternedRenderLabel>| {
            label.is_none_or(|l| core.get_node_state(l).is_ok())
        };
        if between().iter().any(|(a, b)| !there(core, a) || !there(core, b)) {
            return;
        }
        for (i, (after, before)) in between().into_iter().enumerate() {
            core.add_node(MarkLabel(i), Mark(i));
            if let Some(after) = after {
                core.add_node_edge(after, MarkLabel(i));
            }
            if let Some(before) = before {
                core.add_node_edge(MarkLabel(i), before);
            }
            if i > 0 {
                core.add_node_edge(MarkLabel(i - 1), MarkLabel(i));
            }
        }
    }
}

/// Milliseconds of each stage so far, and over how many frames.
#[derive(Resource, Default)]
pub(crate) struct GpuTimes(BTreeMap<String, (f64, u32, Option<bevy::utils::Instant>)>);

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
        // Bevy's own per-cascade and per-pass spans nest in the stages: only the stages count.
        let stage = name.rsplit('/').next().unwrap_or(name);
        if stage != FRAME && !STAGES.contains(&stage) {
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
