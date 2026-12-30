//! Sends the big texture sets (units, props, ground) to the graphics card one picture at a time.
//!
//! An image that is added to [`Assets<Image>`] waits there for the next frame. A match has some
//! 3 GB of them: all of them lay decoded in system memory at once, and were then copied into
//! staging memory (system memory too) in that one frame. [`DirectTextures`] writes each image to
//! the card as it is made, drops it, and waits for the copies every [`FLUSH_BYTES`]. What is
//! drawn is the same: the texture, its view and its sampler are made as Bevy makes them.

use std::sync::{Arc, Mutex, PoisonError};

use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::image::{ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_asset::{RenderAssets, prepare_assets};
use bevy::render::render_resource::{PollType, TextureFormat, TextureViewDescriptor};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::{Render, RenderApp, RenderSystems};

use crate::engine_helpers::pixels;
use crate::texture_pack::{Finish, takes_blocks};

/// Most that waits in staging memory before it is copied over and freed.
pub(crate) const FLUSH_BYTES: usize = 64 << 20;

/// Finished pictures that may wait for the card while others are still made.
const MADE_AHEAD: usize = 4;

/// Where a loader puts a finished texture.
pub(crate) trait TextureStore {
    fn put(&mut self, image: Image) -> Handle<Image>;

    /// What is to be done to a picture first.
    fn finish(&self) -> Finish {
        Finish::default()
    }
}

impl TextureStore for Assets<Image> {
    fn put(&mut self, image: Image) -> Handle<Image> {
        self.add(image)
    }
}

impl TextureStore for ResMut<'_, Assets<Image>> {
    fn put(&mut self, image: Image) -> Handle<Image> {
        self.add(image)
    }
}

impl TextureStore for Mut<'_, Assets<Image>> {
    fn put(&mut self, image: Image) -> Handle<Image> {
        self.add(image)
    }
}

/// Textures that are on the card and that the renderer does not know of yet.
#[derive(Resource, Clone, Default)]
pub(crate) struct ReadyTextures(Arc<Mutex<Vec<(AssetId<Image>, GpuImage)>>>);

impl ReadyTextures {
    /// Gives the renderer `images`, new ones or in place of others.
    pub fn push(&self, images: impl IntoIterator<Item = (AssetId<Image>, GpuImage)>) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).extend(images);
    }
}

pub(crate) struct TextureUploadPlugin;

impl Plugin for TextureUploadPlugin {
    fn build(&self, app: &mut App) {
        let ready = ReadyTextures::default();
        let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
        render.insert_resource(ready.clone());
        // Before Bevy's own, which also forgets those whose last handle is gone.
        render.add_systems(Render, take_ready.in_set(RenderSystems::PrepareAssets).before(prepare_assets::<GpuImage>));
        app.insert_resource(ready);
    }
}

fn take_ready(ready: Res<ReadyTextures>, mut known: ResMut<RenderAssets<GpuImage>>) {
    for (id, image) in ready.0.lock().unwrap_or_else(PoisonError::into_inner).drain(..) {
        known.insert(id, image);
    }
}

/// What a system needs to fill the card itself.
#[derive(SystemParam)]
pub(crate) struct TextureUpload<'w> {
    device: Option<Res<'w, RenderDevice>>,
    queue: Option<Res<'w, RenderQueue>>,
    ready: Option<Res<'w, ReadyTextures>>,
}

impl TextureUpload<'_> {
    /// Fills the card, and `images` with whatever the card alone cannot hold. Everything goes
    /// to `images` where there is no card (tests).
    /// `kind` is what [`crate::card_ledger`] books them under.
    pub fn to_card<'a>(&'a self, images: &'a mut Assets<Image>, kind: &'static str) -> DirectTextures<'a> {
        let card = match (&self.device, &self.queue, &self.ready) {
            (Some(device), Some(queue), Some(ready)) => Some(Card { device, queue, ready }),
            _ => None,
        };
        DirectTextures { images, card, kind, waiting: 0 }
    }
}

impl TextureUpload<'_> {
    /// The card itself, for who fills it on his own.
    pub fn card(&self) -> Option<(RenderDevice, RenderQueue, ReadyTextures)> {
        Some((self.device.as_deref()?.clone(), self.queue.as_deref()?.clone(), self.ready.as_deref()?.clone()))
    }

    /// What is to be done to a picture that will be put on the card.
    pub fn finish(&self, max_px: Option<u32>) -> Finish {
        Finish { blocks: self.device.as_deref().is_some_and(takes_blocks), max_px }
    }
}

struct Card<'a> {
    device: &'a RenderDevice,
    queue: &'a RenderQueue,
    ready: &'a ReadyTextures,
}

/// See the [module](self).
pub(crate) struct DirectTextures<'a> {
    images: &'a mut Assets<Image>,
    card: Option<Card<'a>>,
    kind: &'static str,
    /// Bytes in staging memory.
    waiting: usize,
}

/// What a texture of `kind` is booked under: colours, normals and the rest apart for the kinds that
/// have all three.
fn booked_as(kind: &'static str, format: TextureFormat) -> &'static str {
    use TextureFormat as F;
    let part = match format {
        F::Rgba8UnormSrgb | F::Bc1RgbaUnormSrgb | F::Bc3RgbaUnormSrgb => 0,
        F::Rg8Unorm | F::Bc5RgUnorm => 1,
        _ => 2,
    };
    match kind {
        "units" => ["unit colours", "unit normals", "unit occlusion, roughness, metal"][part],
        "props" => ["prop colours", "prop normals", "prop occlusion, roughness, metal"][part],
        _ => kind,
    }
}

/// Whether nothing but the renderer ever looks at `image`.
pub(crate) fn is_for_the_card_alone(image: &Image) -> bool {
    image.asset_usage == RenderAssetUsages::RENDER_WORLD
        // The default sampler is the renderer's to know.
        && matches!(image.sampler, ImageSampler::Descriptor(_))
}

/// `image` as the renderer keeps it, made as `GpuImage::prepare_asset` makes it.
pub(crate) fn on_card(
    device: &RenderDevice,
    queue: &RenderQueue,
    image: &Image,
    sampler: &ImageSamplerDescriptor,
) -> GpuImage {
    let texture = device.create_texture_with_data(queue, &image.texture_descriptor, image.data_order, pixels(image));
    let view = image.texture_view_descriptor.as_ref();
    GpuImage {
        texture_view: texture.create_view(view.unwrap_or(&TextureViewDescriptor::default())),
        sampler: device.create_sampler(&sampler.as_wgpu()),
        texture_descriptor: image.texture_descriptor.clone(),
        texture_view_descriptor: image.texture_view_descriptor.clone(),
        had_data: true,
        texture,
    }
}

impl TextureStore for DirectTextures<'_> {
    fn finish(&self) -> Finish {
        Finish { blocks: self.card.as_ref().is_some_and(|card| takes_blocks(card.device)), max_px: None }
    }

    fn put(&mut self, mut image: Image) -> Handle<Image> {
        image.texture_descriptor.label.get_or_insert(booked_as(self.kind, image.texture_descriptor.format));
        let (Some(card), true, ImageSampler::Descriptor(sampler)) =
            (&self.card, is_for_the_card_alone(&image), &image.sampler)
        else {
            return self.images.add(image);
        };
        let made = on_card(card.device, card.queue, &image, sampler);
        // Bevy tells the renderer when the last of these handles is dropped, as with any other.
        let handle = self.images.reserve_handle();
        card.ready.push([(handle.id(), made)]);
        self.waiting += pixels(&image).len();
        drop(image);
        if self.waiting >= FLUSH_BYTES {
            self.flush();
        }
        handle
    }
}

impl DirectTextures<'_> {
    /// Copies what waits, and frees the staging memory it waited in.
    fn flush(&mut self) {
        if let Some(card) = self.card.as_ref().filter(|_| self.waiting > 0) {
            card.queue.submit([]);
            if let Err(e) = card.device.poll(PollType::wait_indefinitely()) {
                warn!("the card did not take the textures in time: {e}");
            }
        }
        self.waiting = 0;
    }
}

impl Drop for DirectTextures<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

/// Makes something of every one of `jobs` on all cores and hands it to `take` on this thread, in
/// the order it is finished. A job is dropped once it is done, and only [`MADE_AHEAD`] results
/// wait for `take`, so that memory never holds them all.
pub(crate) fn make_each<J: Send, O: Send>(jobs: Vec<J>, make: impl Fn(J) -> Option<O> + Sync, take: impl FnMut(O)) {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 12);
    make_each_with(workers, jobs, make, take);
}

fn make_each_with<J: Send, O: Send>(
    workers: usize,
    jobs: Vec<J>,
    make: impl Fn(J) -> Option<O> + Sync,
    mut take: impl FnMut(O),
) {
    let jobs = Mutex::new(jobs.into_iter());
    let (send, made) = std::sync::mpsc::sync_channel(MADE_AHEAD);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let (send, jobs, make) = (send.clone(), &jobs, &make);
            scope.spawn(move || {
                loop {
                    let next = jobs.lock().unwrap_or_else(PoisonError::into_inner).next();
                    let Some(job) = next else { break };
                    if make(job).is_some_and(|out| send.send(out).is_err()) {
                        break;
                    }
                }
            });
        }
        drop(send);
        made.into_iter().for_each(&mut take);
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use bevy::ecs::system::SystemState;
    use bevy::render::render_resource::{Extent3d, TextureDimension};

    use super::*;
    use crate::test_pictures::Stage;

    /// A card-only picture of 4 × 4 texels, no two of them the same.
    fn chequers() -> Image {
        let texels = (0..16u8).flat_map(|i| [i * 16, 255 - i * 16, (i % 4) * 80, 255]).collect();
        let size = Extent3d { width: 4, height: 4, depth_or_array_layers: 1 };
        let mut image = Image::new(
            size,
            TextureDimension::D2,
            texels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::nearest());
        image
    }

    fn put(world: &mut World, image: Image) -> Handle<Image> {
        let mut state = SystemState::<(ResMut<Assets<Image>>, TextureUpload)>::new(world);
        let (mut images, upload) = state.get_mut(world).unwrap();
        upload.to_card(&mut images, "test").put(image)
    }

    #[test]
    fn without_a_card_the_images_have_it() {
        let mut world = World::new();
        world.init_resource::<Assets<Image>>();
        let handle = put(&mut world, chequers());
        assert!(world.resource::<Assets<Image>>().get(&handle).is_some());
    }

    /// The same picture side by side, one straight to the card and one Bevy's way. It leaves
    /// nothing in system memory, looks the same, and goes when its last handle does.
    #[test]
    fn a_texture_put_on_the_card_is_drawn_like_any_other_and_goes_with_its_handle() {
        const PX: u32 = 128;
        let Some(mut stage) = Stage::new(PX, PX / 2, |app| {
            app.add_plugins(TextureUploadPlugin);
        }) else {
            return;
        };
        stage.look(Transform::from_xyz(0.0, 0.0, 5.0), 2.0, 1.0);
        let world = stage.app.world_mut();
        let direct = put(world, chequers());
        assert!(world.resource::<Assets<Image>>().get(&direct).is_none(), "nothing stays in memory");
        let usual = world.resource_mut::<Assets<Image>>().add(chequers());
        let quad = world.resource_mut::<Assets<Mesh>>().add(Rectangle::new(1.0, 1.0));
        let mut shown = Vec::new();
        for (x, texture) in [(-0.5, direct.clone()), (0.5, usual)] {
            let material = StandardMaterial { base_color_texture: Some(texture), unlit: true, ..default() };
            let material = world.resource_mut::<Assets<StandardMaterial>>().add(material);
            shown.push(world.spawn((Mesh3d(quad.clone()), MeshMaterial3d(material), Transform::from_xyz(x, 0.0, 0.0))).id());
        }
        let picture = stage.shoot();
        for (x, y) in (0..PX / 2).flat_map(|x| (0..PX / 2).map(move |y| (x, y))) {
            let (ours, theirs) = (picture.at(x, y), picture.at(x + PX / 2, y));
            // The camera dithers by one step.
            assert!((0..3).all(|c| (ours[c] - theirs[c]).abs() <= 1), "{ours:?} is not {theirs:?} at {x},{y}");
        }
        let texels: std::collections::HashSet<_> =
            (0..16).map(|i| picture.at(PX / 16 + i % 4 * PX / 8, PX / 16 + i / 4 * PX / 8)).collect();
        assert_eq!(texels.len(), 16, "every texel is there");

        let on_the_card = |stage: &Stage, id: AssetId<Image>| {
            stage.app.sub_app(RenderApp).world().resource::<RenderAssets<GpuImage>>().get(id).is_some()
        };
        let id = direct.id();
        assert!(on_the_card(&stage, id));
        drop(direct);
        stage.app.world_mut().despawn(shown[0]);
        for _ in 0..4 {
            stage.app.update();
        }
        assert!(!on_the_card(&stage, id), "the card has let go of it");
    }

    /// What somebody still wants to read, or what needs the renderer's own sampler, is added
    /// the usual way.
    #[test]
    fn only_what_nobody_else_reads_goes_straight_to_the_card() {
        let mut read = chequers();
        assert!(is_for_the_card_alone(&read));
        read.asset_usage = RenderAssetUsages::default();
        assert!(!is_for_the_card_alone(&read));
        let mut plain = chequers();
        plain.sampler = ImageSampler::Default;
        assert!(!is_for_the_card_alone(&plain));
    }

    #[test]
    fn every_job_is_done_and_few_results_wait() {
        const WORKERS: usize = 3;
        static ALIVE: AtomicUsize = AtomicUsize::new(0);
        struct Made(usize);
        impl Drop for Made {
            fn drop(&mut self) {
                ALIVE.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let (mut done, mut most) = (Vec::new(), 0);
        let make = |job: usize| {
            ALIVE.fetch_add(1, Ordering::SeqCst);
            Some(Made(job)).filter(|m| m.0 % 10 != 0)
        };
        make_each_with(WORKERS, (0..500).collect(), make, |made| {
            if made.0 % 50 == 1 {
                // The workers have time to run ahead as far as they may.
                std::thread::sleep(std::time::Duration::from_millis(3));
            }
            most = most.max(ALIVE.load(Ordering::SeqCst));
            done.push(made.0);
        });
        done.sort_unstable();
        assert_eq!(done, (0..500).filter(|j| j % 10 != 0).collect::<Vec<_>>());
        assert_eq!(ALIVE.load(Ordering::SeqCst), 0);
        assert!(most <= WORKERS + MADE_AHEAD + 1, "{most} at once");
    }
}
