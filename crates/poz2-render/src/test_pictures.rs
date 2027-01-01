//! Test pictures: Bevy's own renderer draws a scene into an image without a window, and the
//! test reads the pixels back. Nothing here writes a picture to disk.

use std::sync::{Arc, Mutex, MutexGuard};

use bevy::asset::RenderAssetUsages;
use bevy::camera::{RenderTarget, ScalingMode};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::render_resource::{
    CachedPipelineState, Extent3d, PipelineCache, TextureDimension, TextureFormat, TextureUsages,
};

/// A scene, and the image a camera of the test draws it into. There is one at a time: the
/// next waits until this one is gone.
pub(crate) struct Stage {
    pub app: App,
    target: Handle<Image>,
    size: UVec2,
    /// The latest picture that came back, and how many did.
    seen: Arc<Mutex<(Vec<u8>, usize)>>,
    /// Frames drawn. Each asks for one picture, and they come back in order.
    frames: usize,
    /// Last: the scene and its graphics instance go first.
    _alone: MutexGuard<'static, ()>,
}

/// What came back: sRGB pixels, the top row first.
pub(crate) struct Picture {
    size: UVec2,
    rgba: Vec<u8>,
}

impl Picture {
    /// As an image, for a sheet of pictures somebody asked for outside of the repository.
    pub fn image(&self) -> Image {
        Image::new(
            Extent3d { width: self.size.x, height: self.size.y, depth_or_array_layers: 1 },
            TextureDimension::D2,
            self.rgba.clone(),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        )
    }

    pub fn at(&self, x: u32, y: u32) -> [i32; 3] {
        assert!(x < self.size.x && y < self.size.y, "{x},{y} is outside of the picture");
        let i = ((y * self.size.x + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]].map(i32::from)
    }
}

impl Stage {
    /// An empty scene with the plugins `more` adds, drawn `width` × `height` pixels large.
    /// The width is a multiple of 64 (rows are read back in blocks of 256 bytes). `None` on
    /// a machine without a graphics card.
    pub fn new(width: u32, height: u32, more: impl FnOnce(&mut App)) -> Option<Self> {
        assert!(width.is_multiple_of(64));
        if crate::terrain::m43_tests::gpu().is_none() {
            eprintln!("skipping: no wgpu adapter");
            return None;
        }
        let alone = crate::terrain::m43_tests::GPU_INSTANCES.lock().unwrap_or_else(|e| e.into_inner());
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .build()
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::audio::AudioPlugin>()
                .disable::<bevy::log::LogPlugin>()
                .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    close_when_requested: false,
                    ..default()
                })
                .set(RenderPlugin { synchronous_pipeline_compilation: true, ..default() }),
        );
        more(&mut app);
        app.add_plugins(crate::on_first_use::OnFirstUsePlugin);
        app.finish();
        app.cleanup();
        let world = app.world_mut();
        // The camera asks the main world for the size of its target in every frame. Without an
        // answer the renderer goes on drawing what the camera saw first.
        let mut target = Image::new_fill(
            Extent3d { width, height, depth_or_array_layers: 1 },
            TextureDimension::D2,
            &[0, 0, 0, 255],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        target.texture_descriptor.usage =
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::RENDER_ATTACHMENT;
        let target = world.resource_mut::<Assets<Image>>().add(target);
        let seen = Arc::new(Mutex::new((Vec::new(), 0)));
        let latest = seen.clone();
        world.spawn(Readback::texture(target.clone())).observe(move |done: On<ReadbackComplete>| {
            let mut latest = latest.lock().unwrap();
            latest.0.clone_from(&done.event().data);
            latest.1 += 1;
        });
        Some(Self { app, target, size: UVec2::new(width, height), seen, frames: 0, _alone: alone })
    }

    /// Adds a camera without perspective that sees `width` × `height` metres of the scene
    /// from `at` (its transform), over black.
    pub fn look(&mut self, at: Transform, width: f32, height: f32) -> Entity {
        self.app
            .world_mut()
            .spawn((
                Camera3d::default(),
                Camera {
                    clear_color: ClearColorConfig::Custom(Color::BLACK),
                    ..default()
                },
                RenderTarget::Image(self.target.clone().into()),
                Projection::Orthographic(OrthographicProjection {
                    scaling_mode: ScalingMode::Fixed { width, height },
                    ..OrthographicProjection::default_3d()
                }),
                Tonemapping::Linear,
                // The same colour is the same number everywhere in the picture.
                DebandDither::Disabled,
                Msaa::Off,
                at,
            ))
            .id()
    }

    /// Draws frames until `done`.
    pub fn run(&mut self, mut done: impl FnMut(&mut App) -> bool) {
        let began = std::time::Instant::now();
        while !done(&mut self.app) {
            assert!(began.elapsed().as_secs() < 120, "the scene is never ready");
            self.app.update();
            self.frames += 1;
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Draws the scene as it stands now. Panics when a shader or pipeline does not build.
    pub fn shoot(&mut self) -> Picture {
        // A material may wait a frame or two for its textures and what hangs on it for that.
        const SETTLES_AFTER: usize = 8;
        let wanted = self.frames + SETTLES_AFTER;
        let asked = std::time::Instant::now();
        while self.seen.lock().unwrap().1 < wanted {
            let came = self.seen.lock().unwrap().1;
            assert!(asked.elapsed().as_secs() < 60, "{came} of {wanted} pictures came back in {} frames", self.frames);
            self.app.update();
            self.frames += 1;
            if self.frames > wanted {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }
        let cache = self.app.sub_app(bevy::render::RenderApp).world().resource::<PipelineCache>();
        for p in cache.pipelines() {
            if let CachedPipelineState::Err(e) = &p.state {
                panic!("a pipeline failed: {e}");
            }
        }
        let rgba = self.seen.lock().unwrap().0.clone();
        assert_eq!(rgba.len(), (self.size.x * self.size.y * 4) as usize, "a whole picture");
        Picture { size: self.size, rgba }
    }
}
