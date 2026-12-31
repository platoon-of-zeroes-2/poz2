//! Glowing sprites drawn afresh each frame: flamethrower jets and parachute flares.
//!
//! Whoever burns puts its flames, halos and lights on the [`FxCanvas`] every frame, and the
//! canvas draws each texture sheet as one mesh. Nothing on it outlives the frame, so a stream
//! that is cut off, a new map or a jump in a replay leaves neither a flame nor a light behind.
//!
//! Colours are premultiplied: `tint * fade` is light added to the picture, `cover * fade` how much
//! of what lies behind is hidden. Pure light vanishes against snow; fire with some cover does not.

use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::camera::visibility::NoFrustumCulling;

use crate::battlefield_jump::BattleTime;
use crate::graphics_presets::GraphicsQuality;
use crate::units::{FxSheetLayout, detect_fx_sheet_layout, fx_sprite_coverage};
use crate::{GameOptions, RtsCamera, VfsResource, battle_fx};

/// The textures sprites are cut from, in the order they are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sheet {
    /// Glowing crust of burning ground.
    Crust,
    /// A soft round glow, made here: the retail glows are tinted or not quite black at the rim.
    Glow,
    /// The ragged red-orange skin of a jet; it repeats along its length.
    Sheath,
    /// Rolling fire.
    Billow,
    /// Fire blown along +U from its root.
    Lick,
    /// The white-hot heart of a jet; it repeats along its length.
    Core,
    /// Rays round a burning star.
    Rays,
}

impl Sheet {
    pub(crate) const ALL: [Self; 7] =
        [Self::Crust, Self::Glow, Self::Sheath, Self::Billow, Self::Lick, Self::Core, Self::Rays];

    pub(crate) fn retail(self) -> Option<&'static str> {
        Some(match self {
            Self::Glow => return None,
            Self::Crust => "data/art/fx/textures/fire/grnd_fire_circle.rgt",
            Self::Sheath => "data/art/fx/textures/fire_trails/flamestream_00.rgt",
            Self::Billow => "data/art/fx/textures/fire/fireball_hires.rgt",
            Self::Lick => "data/art/fx/textures/fire/fire_beam_anim_detailed.rgt",
            Self::Core => "data/art/fx/textures/fire_trails/flamestream_01.rgt",
            Self::Rays => "data/art/fx/textures/light_effects/spotlights/spotlight_flare_streaks_01_white_bw.rgt",
        })
    }

    /// Whether it is one long picture that repeats along U, not a grid of frames.
    fn repeats(self) -> bool {
        matches!(self, Self::Sheath | Self::Core)
    }

    /// Texels of the sheet ready for the card, its size and its grid.
    pub(crate) fn decode(self, vfs: Option<&poz2_vfs::Vfs>) -> (Vec<u8>, u32, u32, FxSheetLayout, bool) {
        let retail = self.retail().zip(vfs).and_then(|(path, vfs)| {
            let rgt = poz2_art::RgtTexture::parse(&vfs.read(path).ok()?).ok()?;
            if rgt.width == 0 || rgt.height == 0 || !crate::props::texture_is_gpu_safe(&rgt) {
                return None;
            }
            let (w, h, rgba) = (rgt.width, rgt.height, rgt.decode_rgba8());
            let single = self.repeats() || matches!(self, Self::Crust | Self::Rays);
            let layout = if single { FxSheetLayout::SINGLE } else { detect_fx_sheet_layout(&rgba, w, h) };
            Some((premultiplied(&rgba, w, h), w, h, layout, true))
        });
        retail.unwrap_or_else(|| {
            let (w, h) = if self.repeats() { (256, 64) } else { (128, 128) };
            (self.made_up(w, h), w, h, FxSheetLayout::SINGLE, false)
        })
    }

    /// A stand-in for the retail sheet.
    fn made_up(self, w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let (dx, dy) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
                let r = dx.hypot(dy);
                let round = |edge: f32| (1.0 - r / edge).clamp(0.0, 1.0);
                let n = noise(u, v);
                let (a, rgb) = match self {
                    Self::Glow => (round(1.0).powf(2.2), [1.0; 3]),
                    Self::Rays => {
                        let spokes = (dy.atan2(dx) * 7.0).cos().abs().powi(6);
                        (round(1.0).powi(2) * (0.25 + 0.75 * spokes), [1.0; 3])
                    }
                    Self::Crust => {
                        let crack = (1.0 - (n * 2.0 - 1.0).abs() * 3.0).clamp(0.0, 1.0);
                        (round(0.98).min(0.5) * 2.0 * (0.15 + 0.85 * crack), [1.0, 0.45, 0.12])
                    }
                    Self::Billow | Self::Lick => {
                        let a = ((round(1.0) * 1.7 - (1.0 - n) * 0.8).clamp(0.0, 1.0)).powf(0.8);
                        (a, [1.0, 0.35 + 0.5 * n, 0.08 + 0.4 * n * n])
                    }
                    Self::Sheath | Self::Core => {
                        let across = 1.0 - dy.abs();
                        let a = (across * 1.9 - (1.0 - n) * 0.9).clamp(0.0, 1.0);
                        (a, if self == Self::Core { [1.0, 0.85, 0.55] } else { [1.0, 0.42, 0.12] })
                    }
                };
                out.extend(srgb_bytes(rgb[0] * a, rgb[1] * a, rgb[2] * a, a));
            }
        }
        out
    }
}

/// Smooth noise (0..1) that repeats along `u`.
fn noise(u: f32, v: f32) -> f32 {
    let hash = |x: i32, y: i32| {
        let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177);
        ((n ^ (n >> 15)) & 0xffff) as f32 / 65535.0
    };
    let (mut sum, mut amp, mut cells) = (0.0, 0.55, 5);
    for _ in 0..3 {
        let (x, y) = (u * cells as f32, v * cells as f32);
        let (ix, iy) = (x.floor() as i32, y.floor() as i32);
        let ease = |t: f32| t * t * (3.0 - 2.0 * t);
        let (fx, fy) = (ease(x.fract()), ease(y.fract()));
        let at = |i: i32, j: i32| hash((ix + i).rem_euclid(cells), iy + j + 57 * cells);
        let row = |j: i32| at(0, j) + (at(1, j) - at(0, j)) * fx;
        sum += amp * (row(0) + (row(1) - row(0)) * fy);
        amp *= 0.5;
        cells *= 2;
    }
    sum.clamp(0.0, 1.0)
}

fn srgb_bytes(r: f32, g: f32, b: f32, cover: f32) -> [u8; 4] {
    Srgba::from(LinearRgba::new(r, g, b, cover)).to_u8_array()
}

/// A retail sheet with its colours multiplied by how much each texel covers.
pub(crate) fn premultiplied(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let cover = fx_sprite_coverage(rgba, w, h);
    let mut out = Vec::with_capacity(rgba.len());
    for (px, a) in rgba.as_chunks::<4>().0.iter().zip(cover) {
        let c = LinearRgba::from(Srgba::rgb_u8(px[0], px[1], px[2]));
        out.extend(srgb_bytes(c.red * a, c.green * a, c.blue * a, a));
    }
    out
}

/// One sprite that faces the camera.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sprite {
    pub at: Vec3,
    /// Full size (m) along the picture's U and V.
    pub size: Vec2,
    /// The way the picture's +U points; `None` turns it freely, by `roll`.
    pub axis: Option<Vec3>,
    pub roll: f32,
    /// How far through its life (0..1): the frame of an animated sheet.
    pub u: f32,
    /// Which picture of a sheet of variants (0..1).
    pub seed: f32,
    pub tint: [f32; 3],
    pub fade: f32,
    pub cover: f32,
}

impl Default for Sprite {
    fn default() -> Self {
        Self { at: Vec3::ZERO, size: Vec2::ONE, axis: None, roll: 0.0, u: 0.0, seed: 0.0, tint: [1.0; 3], fade: 1.0, cover: 0.0 }
    }
}

/// A point on the spine of a jet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SpinePoint {
    pub at: Vec3,
    pub width: f32,
    /// Where along the repeating picture.
    pub u: f32,
    pub tint: [f32; 3],
    pub fade: f32,
    pub cover: f32,
}

/// A light wanted this frame. `key` tells it from the others from frame to frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FxLight {
    pub key: u64,
    pub at: Vec3,
    pub color: [f32; 3],
    pub lumens: f32,
    pub range: f32,
    /// The match is played by it (an illumination flare), so every quality shows it.
    pub needed: bool,
}

#[derive(Default)]
struct Batch {
    pos: Vec<[f32; 3]>,
    uv: Vec<[f32; 2]>,
    color: Vec<[f32; 4]>,
    /// Each quad's distance from the eye and first vertex.
    quads: Vec<(f32, u32)>,
}

impl Batch {
    /// Corners in the order (u0 v1), (u1 v1), (u1 v0), (u0 v0).
    fn quad(&mut self, eye: Vec3, corners: [Vec3; 4], uv: [[f32; 2]; 4], color: [[f32; 4]; 4]) {
        let mid = (corners[0] + corners[2]) * 0.5;
        self.quads.push((mid.distance_squared(eye), self.pos.len() as u32));
        self.pos.extend(corners.map(|c| c.to_array()));
        self.uv.extend(uv);
        self.color.extend(color);
    }

    fn clear(&mut self) {
        self.pos.clear();
        self.uv.clear();
        self.color.clear();
        self.quads.clear();
    }
}

/// What glows this frame.
#[derive(Resource, Default)]
pub(crate) struct FxCanvas {
    eye: Vec3,
    layouts: [Option<FxSheetLayout>; Sheet::ALL.len()],
    batches: [Batch; Sheet::ALL.len()],
    lights: Vec<FxLight>,
}

fn vertex_color(tint: [f32; 3], fade: f32, cover: f32) -> [f32; 4] {
    let f = fade.max(0.0);
    [tint[0] * f, tint[1] * f, tint[2] * f, (cover * f).clamp(0.0, 1.0)]
}

impl FxCanvas {
    #[cfg(test)]
    pub(crate) fn quads(&self, sheet: Sheet) -> usize {
        self.batches[sheet as usize].quads.len()
    }

    #[cfg(test)]
    pub(crate) fn lights(&self) -> &[FxLight] {
        &self.lights
    }

    pub(crate) fn wipe(&mut self) {
        self.batches.iter_mut().for_each(Batch::clear);
        self.lights.clear();
    }

    pub(crate) fn sprite(&mut self, sheet: Sheet, s: Sprite) {
        if s.fade <= 0.004 {
            return;
        }
        let to_eye = (self.eye - s.at).normalize_or(Vec3::Y);
        let (right, up) = match s.axis.and_then(Vec3::try_normalize) {
            Some(axis) => {
                let side = to_eye.cross(axis).normalize_or(axis.any_orthonormal_vector());
                (axis, side)
            }
            None => {
                let flat = Vec3::Y.cross(to_eye).normalize_or(Vec3::X);
                let top = to_eye.cross(flat);
                let (sin, cos) = s.roll.sin_cos();
                (flat * cos + top * sin, top * cos - flat * sin)
            }
        };
        let (r, t) = (right * s.size.x * 0.5, up * s.size.y * 0.5);
        let layout = self.layouts[sheet as usize].unwrap_or(FxSheetLayout::SINGLE);
        let frame = if layout.is_flipbook() { layout.flipbook_frame(s.u) } else { layout.variant_frame(s.seed) };
        let (lo, hi) = layout.cell_uv(frame);
        let c = vertex_color(s.tint, s.fade, s.cover);
        let eye = self.eye;
        self.batches[sheet as usize].quad(
            eye,
            [s.at - r - t, s.at + r - t, s.at + r + t, s.at - r + t],
            [[lo.x, hi.y], [hi.x, hi.y], [hi.x, lo.y], [lo.x, lo.y]],
            [c; 4],
        );
    }

    /// A band along `spine` that turns its face to the camera.
    pub(crate) fn ribbon(&mut self, sheet: Sheet, spine: &[SpinePoint]) {
        let eye = self.eye;
        let side = |i: usize| {
            let (a, b) = (spine[i.saturating_sub(1)].at, spine[(i + 1).min(spine.len() - 1)].at);
            (eye - spine[i].at).cross(b - a).normalize_or(Vec3::Y) * spine[i].width * 0.5
        };
        for i in 1..spine.len() {
            let (a, b) = (&spine[i - 1], &spine[i]);
            if a.fade <= 0.004 && b.fade <= 0.004 {
                continue;
            }
            let (sa, sb) = (side(i - 1), side(i));
            let (ca, cb) = (vertex_color(a.tint, a.fade, a.cover), vertex_color(b.tint, b.fade, b.cover));
            self.batches[sheet as usize].quad(
                eye,
                [a.at - sa, b.at - sb, b.at + sb, a.at + sa],
                [[a.u, 1.0], [b.u, 1.0], [b.u, 0.0], [a.u, 0.0]],
                [ca, cb, cb, ca],
            );
        }
    }

    /// A round of `sheet` laid over the ground, `radius` metres about `at`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn patch(
        &mut self,
        sheet: Sheet,
        at: Vec2,
        radius: f32,
        turn: f32,
        ground: impl Fn(f32, f32) -> f32,
        tint: [f32; 3],
        fade: f32,
        cover: f32,
    ) {
        /// Quads along a side: about the size of the ground's own.
        const N: usize = 6;
        if fade <= 0.004 {
            return;
        }
        let c = vertex_color(tint, fade, cover);
        let (sin, cos) = turn.sin_cos();
        let at = |i: usize, j: usize| {
            let (u, v) = (i as f32 / N as f32, j as f32 / N as f32);
            let (x, z) = ((u * 2.0 - 1.0) * radius, (v * 2.0 - 1.0) * radius);
            let (x, z) = (at.x + x * cos - z * sin, at.y + x * sin + z * cos);
            (Vec3::new(x, ground(x, z) + 0.12, z), [u, v])
        };
        let grid: Vec<_> = (0..=N).flat_map(|j| (0..=N).map(move |i| (i, j))).map(|(i, j)| at(i, j)).collect();
        let eye = self.eye;
        for j in 0..N {
            for i in 0..N {
                let k = j * (N + 1) + i;
                let ring = [k + N + 1, k + N + 2, k + 1, k].map(|k| grid[k]);
                self.batches[sheet as usize].quad(eye, ring.map(|g| g.0), ring.map(|g| g.1), [c; 4]);
            }
        }
    }

    pub(crate) fn light(&mut self, light: FxLight) {
        self.lights.push(light);
    }
}

/// Lights of flames and flares burning at once. Every lit pixel pays for each of them.
pub(crate) fn lights_shown(quality: GraphicsQuality) -> usize {
    match quality {
        GraphicsQuality::UltraLow | GraphicsQuality::Low => 1,
        GraphicsQuality::Medium => 3,
        GraphicsQuality::High => 5,
    }
}

/// The lights to show of `wanted`: those the match is played by first, then the strongest where
/// the camera looks. One that is lit already keeps its place against one barely stronger.
pub(crate) fn pick_lights(wanted: &[FxLight], lit: &[u64], focus: Vec3, quality: GraphicsQuality) -> Vec<FxLight> {
    let weight = |l: &FxLight| {
        let near = l.lumens / (400.0 + l.at.distance_squared(focus));
        near * if l.needed { 1000.0 } else { 1.0 } * if lit.contains(&l.key) { 1.3 } else { 1.0 }
    };
    let mut out: Vec<FxLight> =
        wanted.iter().copied().filter(|l| l.needed || quality > GraphicsQuality::Low).collect();
    out.sort_by(|a, b| weight(b).total_cmp(&weight(a)).then(a.key.cmp(&b.key)));
    out.truncate(lights_shown(quality));
    out
}

#[derive(Component)]
struct CanvasSheet(Sheet);

/// One of the canvas's own lights: whose it is, and how far it has come up (0..1).
#[derive(Component, Default)]
pub(crate) struct CanvasLight {
    key: Option<u64>,
    last: Option<FxLight>,
    level: f32,
}

pub(crate) struct FxCanvasPlugin;

impl Plugin for FxCanvasPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<FxCanvas>()
            .init_resource::<crate::flame_streams::LooseFire>()
            .add_systems(Startup, set_up_canvas)
            .add_systems(First, begin_canvas)
            .add_systems(
                PostUpdate,
                (show_canvas, show_canvas_lights).before(bevy::transform::TransformSystems::Propagate),
            );
    }
}

fn set_up_canvas(
    mut commands: Commands,
    vfs: Option<Res<VfsResource>>,
    mut canvas: ResMut<FxCanvas>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    for (i, sheet) in Sheet::ALL.into_iter().enumerate() {
        let (texels, w, h, layout, _) = sheet.decode(vfs.as_ref().map(|v| v.vfs.as_ref()));
        canvas.layouts[i] = Some(layout);
        let size = Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let mut image =
            Image::new(size, TextureDimension::D2, texels, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::RENDER_WORLD);
        crate::props::attach_mip_chain(&mut image, crate::props::MipMode::Color);
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: if sheet.repeats() { ImageAddressMode::Repeat } else { ImageAddressMode::ClampToEdge },
            address_mode_v: ImageAddressMode::ClampToEdge,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            mipmap_filter: ImageFilterMode::Linear,
            ..default()
        });
        let material = materials.add(StandardMaterial {
            base_color_texture: Some(images.add(image)),
            alpha_mode: AlphaMode::Premultiplied,
            unlit: true,
            // The haze would be added over the empty part of each quad too.
            fog_enabled: false,
            cull_mode: None,
            double_sided: true,
            depth_bias: 1.0 + i as f32,
            ..default()
        });
        // A mesh with nothing in it is no mesh to the renderer.
        let speck = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; 3])
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; 3])
            .with_inserted_indices(Indices::U32(vec![0, 1, 2]));
        commands.spawn((
            Mesh3d(meshes.add(speck)),
            MeshMaterial3d(material),
            Transform::default(),
            Visibility::Hidden,
            NoFrustumCulling,
            NotShadowCaster,
            NotShadowReceiver,
            CanvasSheet(sheet),
        ));
    }
    for _ in 0..lights_shown(GraphicsQuality::High) {
        commands.spawn((
            PointLight { intensity: 0.0, shadow_maps_enabled: false, ..default() },
            Visibility::Hidden,
            CanvasLight::default(),
        ));
    }
}

fn begin_canvas(mut canvas: ResMut<FxCanvas>, cameras: Query<&Transform, With<RtsCamera>>) {
    canvas.wipe();
    if let Ok(camera) = cameras.single() {
        canvas.eye = camera.translation;
    }
}

fn show_canvas(
    mut canvas: ResMut<FxCanvas>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut sheets: Query<(&CanvasSheet, &Mesh3d, &mut Transform, &mut Visibility)>,
) {
    let canvas = canvas.bypass_change_detection();
    for (sheet, mesh, mut place, mut shown) in &mut sheets {
        let batch = &mut canvas.batches[sheet.0 as usize];
        if batch.quads.is_empty() {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        }
        let Some(mut mesh) = meshes.get_mut(&mesh.0) else { continue };
        // Far ones first, and the whole of it sorted among smoke and dust by where it is.
        batch.quads.sort_by(|a, b| b.0.total_cmp(&a.0));
        let n = batch.pos.len() as f32;
        let centre = batch.pos.iter().fold(Vec3::ZERO, |sum, p| sum + Vec3::from_array(*p) / n);
        let indices: Vec<u32> =
            batch.quads.iter().flat_map(|&(_, k)| [k, k + 1, k + 2, k, k + 2, k + 3]).collect();
        let around: Vec<[f32; 3]> = batch.pos.iter().map(|p| (Vec3::from_array(*p) - centre).to_array()).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, around);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, batch.uv.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, batch.color.clone());
        mesh.insert_indices(Indices::U32(indices));
        place.translation = centre;
        shown.set_if_neq(Visibility::Visible);
    }
}

/// Seconds a light takes to come up, and to go out once nobody wants it.
const LIGHT_UP_SECS: f32 = 0.10;
const LIGHT_OUT_SECS: f32 = 0.22;

pub(crate) fn show_canvas_lights(
    time: BattleTime,
    canvas: Res<FxCanvas>,
    options: Option<Res<GameOptions>>,
    cameras: Query<&RtsCamera>,
    mut slots: Query<(&mut CanvasLight, &mut PointLight, &mut Transform, &mut Visibility)>,
) {
    let dt = time.frame_secs(0.1);
    let focus = cameras.single().map_or(canvas.eye, |c| c.focus);
    let lit: Vec<u64> = slots.iter().filter_map(|(s, ..)| s.key).collect();
    let mut wanted = pick_lights(&canvas.lights, &lit, focus, battle_fx::quality_of(options.as_deref()));
    for (mut slot, ..) in &mut slots {
        let mine = slot.key.and_then(|k| wanted.iter().position(|l| l.key == k));
        slot.last = match mine {
            Some(i) => Some(wanted.remove(i)),
            None => {
                slot.key = None;
                slot.last
            }
        };
    }
    for (mut slot, mut light, mut place, mut shown) in &mut slots {
        if slot.key.is_none()
            && slot.level <= 0.0
            && !wanted.is_empty()
        {
            // The first is the one needed most, and there may be no other lamp out yet.
            let new = wanted.remove(0);
            (slot.key, slot.last) = (Some(new.key), Some(new));
        }
        slot.level = match slot.key {
            Some(_) => (slot.level + dt / LIGHT_UP_SECS).min(1.0),
            None => (slot.level - dt / LIGHT_OUT_SECS).max(0.0),
        };
        let Some(want) = slot.last.filter(|_| slot.level > 0.0) else {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        light.color = Color::linear_rgb(want.color[0], want.color[1], want.color[2]);
        light.intensity = want.lumens * slot.level;
        light.range = want.range;
        place.translation = want.at;
        shown.set_if_neq(Visibility::Visible);
    }
}

#[cfg(test)]
#[path = "fx_canvas_tests.rs"]
mod tests;
