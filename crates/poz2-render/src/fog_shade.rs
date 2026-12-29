//! The fog of war on trees, walls, stones, hulls and flags.
//!
//! The fog sheet ([`crate::fog`]) lies half a metre over the ground and darkens what is under
//! it. Whatever stands higher reached through it into full sunlight: a bright wood in the
//! middle of the dark, and at the edge of sight half a sandbag wall lit and half of it black.
//! This pass goes over the finished solid scene once, before anything see-through is drawn,
//! works out from the depth where every pixel lies, and gives what stands over the sheet the
//! shade the sheet has there: as dark as the ground, from the sheet up (issue #85: the top of
//! a sandbag wall, a few centimetres over the sheet, stayed bright), and grey rather than
//! blue, so a red flag stays red.
//!
//! It reads the sheet's own texture, so the two always agree, and does nothing for an observer.

use bevy::core_pipeline::core_3d::graph::{Core3d, Node3d};
use bevy::core_pipeline::fullscreen_vertex_shader::fullscreen_shader_vertex_state;
use bevy::ecs::query::QueryItem;
use bevy::prelude::*;
use bevy::render::extract_component::{
    ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin, UniformComponentPlugin,
};
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::{RenderAssetUsages, RenderAssets};
use bevy::render::render_graph::{NodeRunError, RenderGraphApp, RenderGraphContext, RenderLabel, ViewNode, ViewNodeRunner};
use bevy::render::render_resource::binding_types::{
    sampler, texture_2d, texture_depth_2d, texture_depth_2d_multisampled, uniform_buffer,
};
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderContext, RenderDevice};
use bevy::render::texture::GpuImage;
use bevy::render::view::{ViewDepthTexture, ViewTarget, ViewUniform, ViewUniformOffset, ViewUniforms};
use bevy::render::{Render, RenderApp, RenderSet};

use crate::camera::RtsCamera;
use crate::fog::FogShroudState;

const SHADER: Handle<Shader> = Handle::weak_from_u128(0x6f0c_52b1_9a7e_4d38_b2d4_0e61_77c3_518a);
const WGSL: &str = include_str!("fog_shade.wgsl");

/// Share of the sheet's opacity on what stands over it: the same as the ground's.
const OBJECT_SHARE: f32 = 1.0;
/// Metres under the sheet over which the shade comes in. It is there in full at the sheet, so
/// no height goes without; the overlap is thin enough not to show as a darker line, even across
/// a bridge deck that runs all but level with the sheet.
const RISE_M: f32 = 0.01;

pub(crate) use layout::FogShade;

// `ShaderType` writes checks of its own that rustc takes for dead code.
#[allow(dead_code)]
mod layout {
    use super::{Component, ExtractComponent, ShaderType, Vec2};

    /// On the camera whose picture gets the shade: what the shader needs to know of the map.
    #[derive(Component, ExtractComponent, ShaderType, Clone, Copy, Debug, PartialEq)]
    pub(crate) struct FogShade {
        /// Metres the sheet covers, centred on the origin.
        pub size: Vec2,
        /// Share of the sheet's own opacity.
        pub share: f32,
        /// Metres under the sheet over which the shade comes in.
        pub rise: f32,
    }
}

/// The fog sheet's texture, and its height over a grid of the map ([`height_image`]).
#[derive(Resource, ExtractResource, Clone, Default, PartialEq)]
pub(crate) struct FogShadeSheet {
    pub mask: Handle<Image>,
    pub heights: Handle<Image>,
}

pub(crate) struct FogShadePlugin;

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
struct FogShadeLabel;

impl Plugin for FogShadePlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        if let Some(mut shaders) = app.world_mut().get_resource_mut::<Assets<Shader>>() {
            shaders.insert(SHADER.id(), Shader::from_wgsl(WGSL, "fog_shade.wgsl"));
        }
        app.init_resource::<FogShadeSheet>().add_plugins((
            ExtractComponentPlugin::<FogShade>::default(),
            UniformComponentPlugin::<FogShade>::default(),
            ExtractResourcePlugin::<FogShadeSheet>::default(),
        ));
        app.add_systems(PostUpdate, follow_the_sheet);
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render
            .init_resource::<SpecializedRenderPipelines<FogShadePipeline>>()
            .add_systems(Render, prepare_pipelines.in_set(RenderSet::Prepare))
            .add_render_graph_node::<ViewNodeRunner<FogShadeNode>>(Core3d, FogShadeLabel)
            .add_render_graph_edges(Core3d, (Node3d::MainOpaquePass, FogShadeLabel, Node3d::MainTransmissivePass));
    }

    fn finish(&self, app: &mut App) {
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.init_resource::<FogShadePipeline>();
        }
    }
}

/// `heights`, a square grid over the whole map, as a picture the shader can look up.
pub(crate) fn height_image(heights: &[f32], width: usize) -> Image {
    let height = heights.len() / width.max(1);
    Image::new(
        Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        heights.iter().flat_map(|h| h.to_le_bytes()).collect(),
        TextureFormat::R32Float,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Points the battlefield camera at the fog sheet of the map that is up.
fn follow_the_sheet(
    fog: Option<Res<FogShroudState>>,
    mut sheet: ResMut<FogShadeSheet>,
    mut commands: Commands,
    mut cameras: Query<(Entity, Option<&FogShade>, &mut Camera3d), With<RtsCamera>>,
) {
    let Some(fog) = fog else { return };
    let now = FogShadeSheet { mask: fog.image_handle.clone(), heights: fog.sheet_heights.clone() };
    if *sheet != now {
        *sheet = now;
    }
    let want = FogShade { size: fog.playable_size(), share: OBJECT_SHARE, rise: RISE_M };
    for (camera, has, mut lens) in &mut cameras {
        if has == Some(&want) {
            continue;
        }
        reads_depth(&mut lens);
        commands.entity(camera).insert(want);
    }
}

/// Lets a camera's depth be read once the solid scene is drawn.
fn reads_depth(lens: &mut Camera3d) {
    let usages = TextureUsages::from(lens.depth_texture_usages) | TextureUsages::TEXTURE_BINDING;
    lens.depth_texture_usages = usages.into();
}

#[derive(Resource)]
struct FogShadePipeline {
    /// For one sample a pixel, and for several.
    layouts: [BindGroupLayout; 2],
}

impl FromWorld for FogShadePipeline {
    fn from_world(world: &mut World) -> Self {
        let device = world.resource::<RenderDevice>();
        let layout = |several: bool| {
            let depth = if several { texture_depth_2d_multisampled() } else { texture_depth_2d() };
            device.create_bind_group_layout(
                "fog_shade_layout",
                &BindGroupLayoutEntries::sequential(
                    ShaderStages::FRAGMENT,
                    (
                        uniform_buffer::<ViewUniform>(true),
                        depth,
                        texture_2d(TextureSampleType::Float { filterable: true }),
                        sampler(SamplerBindingType::Filtering),
                        texture_2d(TextureSampleType::Float { filterable: false }),
                        uniform_buffer::<FogShade>(true),
                    ),
                ),
            )
        };
        Self { layouts: [layout(false), layout(true)] }
    }
}

impl SpecializedRenderPipeline for FogShadePipeline {
    /// Samples a pixel, and the format drawn into.
    type Key = (u32, TextureFormat);

    fn specialize(&self, (samples, format): Self::Key) -> RenderPipelineDescriptor {
        let several = samples > 1;
        RenderPipelineDescriptor {
            label: Some("fog_shade_pipeline".into()),
            layout: vec![self.layouts[usize::from(several)].clone()],
            push_constant_ranges: Vec::new(),
            vertex: fullscreen_shader_vertex_state(),
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState { count: samples, ..default() },
            fragment: Some(FragmentState {
                shader: SHADER,
                shader_defs: if several { vec!["MULTISAMPLED".into()] } else { Vec::new() },
                entry_point: "fragment".into(),
                targets: vec![Some(ColorTargetState {
                    format,
                    blend: Some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: ColorWrites::COLOR,
                })],
            }),
            zero_initialize_workgroup_memory: false,
        }
    }
}

#[derive(Component)]
struct ViewFogShade {
    pipeline: CachedRenderPipelineId,
    several: bool,
}

fn prepare_pipelines(
    mut commands: Commands,
    cache: Res<PipelineCache>,
    pipeline: Res<FogShadePipeline>,
    mut pipelines: ResMut<SpecializedRenderPipelines<FogShadePipeline>>,
    views: Query<(Entity, &ViewTarget, &Msaa), With<FogShade>>,
) {
    for (view, target, msaa) in &views {
        let key = (msaa.samples(), target.main_texture_format());
        let pipeline = pipelines.specialize(&cache, &pipeline, key);
        commands.entity(view).insert(ViewFogShade { pipeline, several: msaa.samples() > 1 });
    }
}

#[derive(Default)]
struct FogShadeNode;

impl ViewNode for FogShadeNode {
    type ViewQuery = (
        &'static ViewTarget,
        &'static ViewDepthTexture,
        &'static ViewUniformOffset,
        &'static DynamicUniformIndex<FogShade>,
        &'static ViewFogShade,
    );

    fn run(
        &self,
        _graph: &mut RenderGraphContext,
        context: &mut RenderContext,
        (target, depth, view_offset, shade_offset, ready): QueryItem<Self::ViewQuery>,
        world: &World,
    ) -> Result<(), NodeRunError> {
        let sheet = world.resource::<FogShadeSheet>();
        let images = world.resource::<RenderAssets<GpuImage>>();
        let (Some(pipeline), Some(mask), Some(heights), Some(view), Some(shade)) = (
            world.resource::<PipelineCache>().get_render_pipeline(ready.pipeline),
            images.get(&sheet.mask),
            images.get(&sheet.heights),
            world.resource::<ViewUniforms>().uniforms.binding(),
            world.resource::<ComponentUniforms<FogShade>>().uniforms().binding(),
        ) else {
            return Ok(());
        };
        // Made anew every frame: the mask is another texture after each upload.
        let bindings = context.render_device().create_bind_group(
            "fog_shade_bindings",
            &world.resource::<FogShadePipeline>().layouts[usize::from(ready.several)],
            &BindGroupEntries::sequential((view, depth.view(), &mask.texture_view, &mask.sampler, &heights.texture_view, shade)),
        );
        let mut pass = context.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("fog_shade_pass"),
            color_attachments: &[Some(target.get_color_attachment())],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_render_pipeline(pipeline);
        pass.set_bind_group(0, &bindings, &[view_offset.offset, shade_offset.index()]);
        pass.draw(0..3, 0..1);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_pictures::Stage;

    /// Posts of two metres, a wall whose top is just over the sheet and a slab under it, half
    /// of the map dark: the post and the wall in the dark lose the same share of their light
    /// (issue #85) and keep their colour, a post in sight loses none, and what the sheet covers
    /// is left to the sheet. With and without multisampling.
    #[test]
    fn what_stands_over_the_sheet_goes_dark_with_the_ground_round_it() {
        const W: u32 = 256;
        const H: u32 = 128;
        let Some(mut stage) = Stage::new(W, H, |app| {
            app.add_plugins(FogShadePlugin);
        }) else {
            return;
        };
        let world = stage.app.world_mut();
        let mut images = world.resource_mut::<Assets<Image>>();
        // The left half unseen, the right half clear.
        let texels = (0..16 * 16).flat_map(|i| [3, 6, 11, if i % 16 < 8 { 224 } else { 0 }]).collect();
        let size = Extent3d { width: 16, height: 16, depth_or_array_layers: 1 };
        let mask = Image::new(size, TextureDimension::D2, texels, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
        let sheet = FogShadeSheet { mask: images.add(mask), heights: images.add(height_image(&[0.5; 9], 3)) };
        world.insert_resource(sheet);
        let red = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
            base_color: Color::srgb(0.9, 0.2, 0.2),
            unlit: true,
            ..default()
        });
        let post = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(3.0, 2.0, 3.0));
        let slab = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(3.0, 0.2, 3.0));
        // The wall's top is at 0.52 m, two centimetres over the sheet.
        let spots =
            [(&post, -12.0, -4.0, 1.0), (&post, 12.0, -4.0, 1.0), (&slab, -12.0, 4.0, 0.1), (&slab, -4.0, 4.0, 0.42)];
        for (mesh, x, z, y) in spots {
            world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(red.clone()), Transform::from_xyz(x, y, z)));
        }
        let camera = stage.look(Transform::from_xyz(0.0, 30.0, 0.0).looking_at(Vec3::ZERO, Vec3::NEG_Z), 32.0, 16.0);
        for msaa in [Msaa::Off, Msaa::Sample4] {
            let mut lens = Camera3d::default();
            reads_depth(&mut lens);
            stage.app.world_mut().entity_mut(camera).insert((
                msaa,
                lens,
                FogShade { size: Vec2::splat(32.0), share: OBJECT_SHARE, rise: RISE_M },
            ));
            let p = stage.shoot();
            let (dark, lit, under, wall) = (p.at(32, 32), p.at(224, 32), p.at(32, 96), p.at(96, 96));
            assert!(lit[0] > 220, "{msaa:?}: in sight nothing changes: {lit:?}");
            assert!(under[0].abs_diff(lit[0]) <= 1, "{msaa:?}: the sheet's own business: {under:?}");
            assert!((60..=110).contains(&dark[0]), "{msaa:?}: dark, not black: {dark:?}");
            assert!(wall[0].abs_diff(dark[0]) <= 2, "{msaa:?}: just over the sheet is as dark: {wall:?} {dark:?}");
            assert!(dark[0] > 2 * dark[2], "{msaa:?}: and still red: {dark:?}");
        }
    }

    /// Issue #118: a bridge deck just under a twisted cell of the sheet has its shade from the
    /// sheet alone. The pass took the cell for a smooth saddle, two metres lower in the middle
    /// than the sheet's own fold, and shaded the deck a second time in a black wedge.
    #[test]
    fn a_deck_under_a_fold_of_the_sheet_is_not_shaded_twice() {
        let Some(mut stage) = Stage::new(256, 128, |app| {
            app.add_plugins(FogShadePlugin);
        }) else {
            return;
        };
        let world = stage.app.world_mut();
        let mut images = world.resource_mut::<Assets<Image>>();
        let size = Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
        let mask = Image::new(size, TextureDimension::D2, vec![3, 6, 11, 224], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
        // One cell, folded along the edge its two triangles share: 4 m high all along it.
        let sheet = FogShadeSheet { mask: images.add(mask), heights: images.add(height_image(&[0.0, 4.0, 4.0, 0.0], 2)) };
        world.insert_resource(sheet);
        let grey = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
            base_color: Color::srgb(0.8, 0.8, 0.8),
            unlit: true,
            ..default()
        });
        let deck = world.resource_mut::<Assets<Mesh>>().add(Cuboid::new(32.0, 0.2, 32.0));
        world.spawn((Mesh3d(deck), MeshMaterial3d(grey), Transform::from_xyz(0.0, 2.9, 0.0)));
        let camera = stage.look(Transform::from_xyz(0.0, 30.0, 0.0).looking_at(Vec3::ZERO, Vec3::NEG_Z), 32.0, 16.0);
        let mut lens = Camera3d::default();
        reads_depth(&mut lens);
        stage.app.world_mut().entity_mut(camera).insert((
            Msaa::Off,
            lens,
            FogShade { size: Vec2::splat(32.0), share: OBJECT_SHARE, rise: RISE_M },
        ));
        let p = stage.shoot();
        // Along the fold, which runs from (+x, -z) to (-x, +z), the deck is a metre under it.
        for (x, y) in [(128, 64), (160, 32), (96, 96)] {
            assert!(p.at(x, y)[0] > 190, "under the fold at {x} {y}: {:?}", p.at(x, y));
        }
        // Towards the other two corners the sheet comes down through the deck.
        for (x, y) in [(8, 8), (248, 120)] {
            assert!(p.at(x, y)[0] < 130, "over the sheet at {x} {y}: {:?}", p.at(x, y));
        }
    }
}
