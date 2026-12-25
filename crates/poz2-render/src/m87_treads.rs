//! M87: the marks tracks and tyres press into soft ground.
//!
//! They were flat dark rectangles, one stamped every 1.1 m, with hard ends that stood out where
//! two of them met at an angle and floated or sank wherever the ground was not level. Now each
//! stamp is a strip of ground ([`tread_strip`]): it follows the way the wheel or track went,
//! has its corners on the ground as it is drawn, shell holes included, wears the print of a
//! track or a tyre ([`tread_image`]) that runs on from one stamp into the next, and dies away
//! at both ends. Two strips overlap where they meet, and the ends are shaped so that the two
//! together are as dark as one.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

use crate::TRACK_PEAK_ALPHA;

/// Blend order of the marks: over the roads and the ground stamps, under the water.
pub(crate) const TREAD_DEPTH_BIAS: f32 = 2.8;
/// How far the marks lie over the ground (m), like the decals.
const TREAD_LIFT_M: f32 = 0.045;
/// Length of ground (m) one tread picture covers.
pub(crate) const TREAD_REPEAT_M: f32 = 0.72;
/// Quads along one half of a strip, and across it.
const HALF_STEPS: usize = 5;
const ACROSS: usize = 3;
/// Two stamps farther apart than this (m) are not one mark.
pub(crate) const TREAD_JUMP_M: f32 = 3.5;

/// What runs over the ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TreadKind {
    Track,
    Tyre,
}

impl TreadKind {
    pub(crate) const ALL: [TreadKind; 2] = [TreadKind::Track, TreadKind::Tyre];

    pub(crate) fn index(self) -> usize {
        match self {
            TreadKind::Track => 0,
            TreadKind::Tyre => 1,
        }
    }

    pub(crate) fn of(gear: &crate::units::RunningGear) -> Self {
        if gear.tracked { TreadKind::Track } else { TreadKind::Tyre }
    }

    /// Width of the mark (m), its soft sides included.
    pub(crate) fn width_m(self) -> f32 {
        match self {
            TreadKind::Track => 0.62,
            TreadKind::Tyre => 0.34,
        }
    }
}

/// Where one wheel line was stamped last.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TreadEnd {
    pub at: Vec2,
    /// The way it went there, a unit vector.
    pub dir: Vec2,
    /// Metres rolled, modulo [`TREAD_REPEAT_M`].
    pub rolled: f32,
}

/// The two wheel lines of a hull, `None` where the last stamp left no mark.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct HullTreads(pub [Option<TreadEnd>; 2]);

fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Repeatable noise in `0..1` on a grid `period` cells long that joins up with itself along `v`.
fn grain(u: f32, v: f32, cells_u: f32, period: u32, seed: u32) -> f32 {
    let (x, y) = (u * cells_u, v * period as f32);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(0.0, 1.0, x - x0), smooth(0.0, 1.0, y - y0));
    let at = |i: u32, j: u32| {
        let mut h = (x0 as u32 + i).wrapping_mul(0x9E37_79B1) ^ ((y0 as u32 + j) % period).wrapping_mul(0x85EB_CA77) ^ seed;
        h = (h ^ (h >> 15)).wrapping_mul(0xC2B2_AE3D);
        ((h ^ (h >> 13)) & 0xFFFF) as f32 / 65535.0
    };
    let (a, b) = (at(0, 0) + (at(1, 0) - at(0, 0)) * fx, at(0, 1) + (at(1, 1) - at(0, 1)) * fx);
    a + (b - a) * fy
}

/// How deep the print of `kind` is at `(u, v)`, `0..=1`: `u` across it, `v` along it, one
/// picture long.
fn tread_depth(kind: TreadKind, u: f32, v: f32) -> f32 {
    let bar = |x: f32, half: f32| {
        let d = (x - x.floor() - 0.5).abs();
        1.0 - smooth(half * 0.72, half * 1.15, d)
    };
    match kind {
        // Four links: a wide shoe with a grouser bar across it on either side of the gap the
        // guide horns leave, the outer ends swept back a little.
        TreadKind::Track => {
            let side = (u - 0.5).abs();
            let shoe = bar(v * 4.0 + side * 0.35, 0.33);
            let grouser = bar(v * 4.0 + side * 0.35 + 0.02, 0.12);
            let horn = 1.0 - smooth(0.035, 0.065, side);
            (0.62 * shoe + 0.38 * grouser) * (1.0 - 0.7 * horn) + 0.25 * horn * bar(v * 4.0 + 0.5, 0.2)
        }
        // Six pairs of slanting blocks, one side half a block on from the other, and a groove.
        TreadKind::Tyre => {
            let side = u - 0.5;
            let shift = if side < 0.0 { 0.0 } else { 0.5 };
            let block = bar(v * 6.0 + side.abs() * 1.6 + shift, 0.32);
            let groove = 1.0 - smooth(0.03, 0.07, side.abs());
            block * (1.0 - 0.8 * groove)
        }
    }
}

const TREAD_W: usize = 128;
const TREAD_H: usize = 256;

/// The print of `kind`, white where the ground is only pressed flat and dark in the ruts, to be
/// multiplied by the colour of the ground. Its alpha dies away to nothing at both sides and
/// breaks up between the lugs. It repeats along `v`.
pub(crate) fn tread_pixels(kind: TreadKind) -> Vec<u8> {
    let mut data = Vec::with_capacity(TREAD_W * TREAD_H * 4);
    for y in 0..TREAD_H {
        for x in 0..TREAD_W {
            let (u, v) = ((x as f32 + 0.5) / TREAD_W as f32, (y as f32 + 0.5) / TREAD_H as f32);
            let coarse = grain(u, v, 6.0, 8, 11);
            let fine = grain(u, v, 40.0, 72, 29);
            let depth = tread_depth(kind, u, v);
            // The edge crumbles: the mark is a little wider here and narrower there.
            let from_side = u.min(1.0 - u) + (coarse - 0.5) * 0.07;
            let edge = smooth(0.03, 0.17, from_side) * smooth(0.0, 0.03, u.min(1.0 - u));
            // Earth squeezed up along both sides catches the light.
            let berm = smooth(0.05, 0.13, from_side) * (1.0 - smooth(0.13, 0.22, from_side));
            let light = (1.0 - 0.52 * depth) * (0.86 + 0.14 * fine) + 0.10 * berm * (1.0 - depth);
            let alpha = edge * (0.50 + 0.50 * depth) * (0.80 + 0.20 * coarse);
            let l = (light.clamp(0.0, 1.0) * 255.0).round() as u8;
            data.extend_from_slice(&[l, l, l, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8]);
        }
    }
    data
}

pub(crate) fn tread_image(kind: TreadKind) -> Image {
    let size = Extent3d { width: TREAD_W as u32, height: TREAD_H as u32, depth_or_array_layers: 1 };
    let mut image = Image::new(
        size,
        TextureDimension::D2,
        tread_pixels(kind),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    crate::props::attach_mip_chain(&mut image, crate::props::MipMode::Color);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    image
}

/// The material of a mark `alpha` strong on ground of colour `rgb`. It lies in the shade of
/// what stands beside it, as the ground does.
pub(crate) fn tread_material(print: Handle<Image>, rgb: [f32; 3], alpha: f32) -> StandardMaterial {
    // The print darkens what it is multiplied with; this keeps the colour of the whole.
    let lift = |c: f32| (c * 1.25).min(1.0);
    StandardMaterial {
        base_color: Color::srgba(lift(rgb[0]), lift(rgb[1]), lift(rgb[2]), alpha),
        base_color_texture: Some(print),
        perceptual_roughness: 0.97,
        reflectance: 0.3,
        alpha_mode: AlphaMode::Blend,
        depth_bias: TREAD_DEPTH_BIAS,
        ..default()
    }
}

/// Opacity share of a strip `t` of the way in from its end, `0..=1`. Where one strip dies away
/// (`t`) the next comes up (`1 - t`), and the two blended over each other cover the ground just
/// as one whole strip does.
pub(crate) fn end_fade(t: f32) -> f32 {
    (1.0 - (1.0 - TRACK_PEAK_ALPHA).powf(t.clamp(0.0, 1.0))) / TRACK_PEAK_ALPHA
}

/// One stamp of one wheel line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TreadStrip {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

/// Where the line is `t` of the way from `a` to `b` (a cubic that leaves and arrives in the
/// directions the wheel had there), and which way it runs.
fn along(a: &TreadEnd, b: &TreadEnd, t: f32) -> (Vec2, Vec2) {
    let len = a.at.distance(b.at);
    let (m0, m1) = (a.dir * len, b.dir * len);
    let (t2, t3) = (t * t, t * t * t);
    let at = a.at * (2.0 * t3 - 3.0 * t2 + 1.0)
        + m0 * (t3 - 2.0 * t2 + t)
        + b.at * (3.0 * t2 - 2.0 * t3)
        + m1 * (t3 - t2);
    let way = a.at * (6.0 * t2 - 6.0 * t) + m0 * (3.0 * t2 - 4.0 * t + 1.0) + b.at * (6.0 * t - 6.0 * t2) + m1 * (3.0 * t2 - 2.0 * t);
    (at, way.normalize_or(b.dir))
}

/// The next stamp of a wheel line: `from` its last one, or its first at `at` going `dir`. Where
/// it ends now, and whether it runs on from `from`.
pub(crate) fn roll_on(from: Option<TreadEnd>, at: Vec2, dir: Vec2) -> (TreadEnd, Option<TreadEnd>) {
    // A jump, or a turn on the spot or into reverse, begins a new mark.
    let from = from.filter(|f| {
        let d = at.distance(f.at);
        d > 0.05 && d < TREAD_JUMP_M && f.dir.dot(dir) > 0.3 && (at - f.at).dot(dir) > 0.0
    });
    let rolled = from.map_or(0.0, |f| (f.rolled + at.distance(f.at)) % TREAD_REPEAT_M);
    (TreadEnd { at, dir, rolled }, from)
}

/// The strip of ground one stamp marks: from the last stamp `from` (or as far back, straight)
/// to `end`, and `ahead` metres on under the hull, where the next one takes over. In world
/// coordinates, every corner on `ground`.
pub(crate) fn tread_strip(
    from: Option<TreadEnd>,
    end: TreadEnd,
    width: f32,
    ahead: f32,
    ground: impl Fn(f32, f32) -> f32,
) -> TreadStrip {
    let straight = |s: f32| TreadEnd { at: end.at + end.dir * s, ..end };
    let behind = from.unwrap_or_else(|| straight(-ahead));
    let before = straight(ahead);
    let back = behind.at.distance(end.at);
    let rows = 2 * HALF_STEPS + 1;
    let mut out = TreadStrip {
        positions: Vec::with_capacity(rows * (ACROSS + 1)),
        normals: Vec::with_capacity(rows * (ACROSS + 1)),
        uvs: Vec::with_capacity(rows * (ACROSS + 1)),
        colors: Vec::with_capacity(rows * (ACROSS + 1)),
        indices: Vec::with_capacity((rows - 1) * ACROSS * 6),
    };
    for row in 0..rows {
        let (at, way, rolled, share) = if row <= HALF_STEPS {
            let t = row as f32 / HALF_STEPS as f32;
            let (at, way) = along(&behind, &end, t);
            (at, way, end.rolled - (1.0 - t) * back, t)
        } else {
            let t = (row - HALF_STEPS) as f32 / HALF_STEPS as f32;
            let (at, way) = along(&end, &before, t);
            (at, way, end.rolled + t * ahead, 1.0 - t)
        };
        let right = Vec2::new(way.y, -way.x);
        for col in 0..=ACROSS {
            let u = col as f32 / ACROSS as f32;
            let p = at + right * ((u - 0.5) * width);
            let e = 0.3;
            let slope = Vec2::new(
                ground(p.x + e, p.y) - ground(p.x - e, p.y),
                ground(p.x, p.y + e) - ground(p.x, p.y - e),
            ) / (2.0 * e);
            out.positions.push([p.x, ground(p.x, p.y) + TREAD_LIFT_M, p.y]);
            out.normals.push(Vec3::new(-slope.x, 1.0, -slope.y).normalize_or(Vec3::Y).to_array());
            out.uvs.push([u, rolled / TREAD_REPEAT_M]);
            out.colors.push([1.0, 1.0, 1.0, end_fade(share)]);
        }
    }
    let stride = ACROSS as u32 + 1;
    for row in 0..rows as u32 - 1 {
        for col in 0..ACROSS as u32 {
            let a = row * stride + col;
            let b = a + stride;
            out.indices.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    out
}

impl TreadStrip {
    pub(crate) fn mesh(self) -> Mesh {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hills(x: f32, z: f32) -> f32 {
        (x * 0.7).sin() * 0.8 + (z * 0.5).cos() * 0.6
    }

    #[test]
    fn m87_a_tread_mark_lies_on_the_ground_and_dies_away_at_its_ends() {
        let (first, from) = roll_on(None, Vec2::new(3.0, -2.0), Vec2::Y);
        assert_eq!(from, None);
        let (end, from) = roll_on(Some(first), Vec2::new(3.3, -0.9), Vec2::new(0.4, 0.9).normalize());
        assert_eq!(from, Some(first), "it runs on");
        for strip in [
            tread_strip(None, first, 0.62, 1.1, hills),
            tread_strip(from, end, 0.62, 1.1, hills),
        ] {
            let n = strip.positions.len();
            assert_eq!([strip.normals.len(), strip.uvs.len(), strip.colors.len()], [n; 3]);
            assert!(strip.indices.iter().all(|&i| (i as usize) < n));
            for (p, nrm) in strip.positions.iter().zip(&strip.normals) {
                assert!((p[1] - hills(p[0], p[2]) - TREAD_LIFT_M).abs() < 1.0e-4, "off the ground at {p:?}");
                assert!(nrm[1] > 0.5 && (Vec3::from_array(*nrm).length() - 1.0).abs() < 1.0e-4);
            }
            // Every triangle faces up.
            for t in strip.indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|k| Vec3::from_array(strip.positions[t[k] as usize]));
                assert!((b - a).cross(c - a).y > 0.0, "{t:?} is upside down");
            }
            let alpha: Vec<f32> = strip.colors.iter().map(|c| c[3]).collect();
            let row = ACROSS + 1;
            assert!(alpha[..row].iter().chain(&alpha[n - row..]).all(|a| *a == 0.0), "hard ends: {alpha:?}");
            assert!((alpha[HALF_STEPS * row] - 1.0).abs() < 1.0e-5, "faint in the middle");
            // Across the whole picture, side to side.
            for r in strip.uvs.chunks(row) {
                assert!(r[0][0] == 0.0 && r[ACROSS][0] == 1.0);
            }
        }
    }

    #[test]
    fn m87_the_lugs_run_on_from_one_mark_into_the_next() {
        // A hull in a curve, stamped every 1.1 m or so.
        let mut last = None;
        let mut strips: Vec<TreadStrip> = Vec::new();
        for k in 0..12 {
            let a = k as f32 * 0.09;
            let (end, from) = roll_on(last, Vec2::new(12.0 * a.cos(), 12.0 * a.sin()), Vec2::new(-a.sin(), a.cos()));
            assert_eq!(from.is_some(), k > 0);
            strips.push(tread_strip(from, end, 0.62, 1.08, |_, _| 0.0));
            last = Some(end);
        }
        let row = ACROSS + 1;
        let mid = HALF_STEPS * row;
        for w in strips.windows(2) {
            // The new strip begins where the old one was stamped, facing its way, on the same lug.
            for c in 0..row {
                let (old, new) = (w[0].positions[mid + c], w[1].positions[c]);
                assert!(Vec3::from_array(old).distance(Vec3::from_array(new)) < 1.0e-3, "{old:?} {new:?}");
                let dv = w[0].uvs[mid + c][1] - w[1].uvs[c][1];
                assert!((dv - dv.round()).abs() < 1.0e-3, "the lugs jump by {dv}");
            }
        }
        // Metres of ground to a picture, along the whole strip.
        let s = &strips[4];
        for r in 0..2 * HALF_STEPS {
            let (a, b) = (r * row, (r + 1) * row);
            let mid_of = |k: usize| (Vec3::from_array(s.positions[k]) + Vec3::from_array(s.positions[k + ACROSS])) * 0.5;
            let m = mid_of(a).distance(mid_of(b)) / ((s.uvs[b][1] - s.uvs[a][1]) * TREAD_REPEAT_M);
            assert!((m - 1.0).abs() < 0.05, "stretched {m}");
        }
        // Two fading ends make one whole mark.
        for k in 0..=10 {
            let t = k as f32 / 10.0;
            let (a, b) = (end_fade(t) * TRACK_PEAK_ALPHA, end_fade(1.0 - t) * TRACK_PEAK_ALPHA);
            assert!((1.0 - (1.0 - a) * (1.0 - b) - TRACK_PEAK_ALPHA).abs() < 1.0e-4, "a seam at {t}");
        }
    }

    #[test]
    fn m87_a_jump_a_spin_or_reverse_begins_a_new_mark() {
        let (end, _) = roll_on(None, Vec2::ZERO, Vec2::Y);
        assert!(roll_on(Some(end), Vec2::new(0.0, 1.2), Vec2::Y).1.is_some());
        assert!(roll_on(Some(end), Vec2::new(0.0, 40.0), Vec2::Y).1.is_none(), "set down elsewhere");
        assert!(roll_on(Some(end), Vec2::new(1.2, 0.0), Vec2::X).1.is_none(), "turned on the spot");
        assert!(roll_on(Some(end), Vec2::new(0.0, -1.2), -Vec2::Y).1.is_none(), "backing up");
    }

    #[test]
    fn m87_the_print_has_lugs_and_soft_sides_and_repeats() {
        for kind in TreadKind::ALL {
            let px = tread_pixels(kind);
            assert_eq!(px.len(), TREAD_W * TREAD_H * 4);
            let at = |x: usize, y: usize| (px[(y * TREAD_W + x) * 4], px[(y * TREAD_W + x) * 4 + 3]);
            for y in 0..TREAD_H {
                assert!(at(0, y).1 < 12 && at(TREAD_W - 1, y).1 < 12, "{kind:?}: a hard side at {y}");
                // No step in opacity anywhere across it.
                for x in 1..TREAD_W {
                    assert!(at(x, y).1.abs_diff(at(x - 1, y).1) < 70, "{kind:?}: a cut at {x}, {y}");
                }
            }
            // Down the middle of one half: lugs, dark and light by turns.
            let line: Vec<u8> = (0..TREAD_H).map(|y| at(TREAD_W * 3 / 10, y).0).collect();
            let (lo, hi) = (*line.iter().min().unwrap(), *line.iter().max().unwrap());
            assert!(hi - lo > 60, "{kind:?}: flat, {lo}..{hi}");
            let half = u8::midpoint(lo, hi);
            let ruts = (0..TREAD_H).filter(|&y| line[y] < half && line[(y + TREAD_H - 1) % TREAD_H] >= half).count();
            assert!((4..=12).contains(&ruts), "{kind:?}: {ruts} lugs");
            // The last row runs into the first.
            let step = |a: usize, b: usize| (0..TREAD_W).map(|x| u32::from(at(x, a).0.abs_diff(at(x, b).0))).sum::<u32>();
            assert!(step(TREAD_H - 1, 0) < step(TREAD_H / 2, TREAD_H / 2 + 1) + 40 * TREAD_W as u32 / 4, "{kind:?}: a seam");
        }
    }
}
