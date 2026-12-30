//! Milestone 85: pictures of painted ground.
//!
//! Retail composes its ground out of splats (a picture laid flat) and strips (one laid along
//! a curve): the splats by their number, the strips over them. The map's own are drawn one
//! by one ([`terrain::load_terrain_overlays`]). The yard of a base is up to a hundred of them
//! on top of each other, and the foot of every structure in it has to show the same ground,
//! so here they are painted into one picture ([`picture`]).

use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use poz2_art::stamp::{self, STAMP_YAW, Stamp, StampSplat, StampTrack};
use poz2_map::{CoverGrid, Heightfield, ScenarioInfo, ScenarioMap, TerrainSpline, TerrainSplinePoint};
use poz2_vfs::{ByteCache, Vfs, normalize_vfs_path};

use crate::terrain::{self, TerrainMipKind};

/// A place on the ground and a heading in radians (`0` faces `+Z`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pose {
    pub at: Vec2,
    pub yaw: f32,
}

impl Pose {
    /// Of the entity that a stamp as read belongs to.
    pub const STAMP: Self = Self { at: Vec2::ZERO, yaw: STAMP_YAW };

    /// Where `p`, which lies about `self`, lies about `to`.
    pub fn carry(self, to: Self, p: Vec2) -> Vec2 {
        to.at + Vec2::from(stamp::turned((p - self.at).into(), to.yaw - self.yaw + STAMP_YAW))
    }

    /// `other`, which stands about `self`, as it stands about `to`.
    pub fn carry_pose(self, to: Self, other: Self) -> Self {
        Self { at: self.carry(to, other.at), yaw: other.yaw + to.yaw - self.yaw }
    }
}

/// Something painted on the ground, in metres.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Piece {
    Splat(StampSplat),
    Strip(StampTrack),
    /// A road of the map: its sides are soft the way all roads are drawn here, and so are its
    /// ends when it has no shades of its own.
    Road(StampTrack),
}

impl Piece {
    /// The paint of `stamp`, what lies lowest first.
    pub fn of_stamp(stamp: &Stamp) -> Vec<Self> {
        let mut splats = stamp.splats.clone();
        splats.sort_by_key(|s| s.order);
        let mut strips = stamp.tracks.clone();
        strips.sort_by_key(|s| s.order);
        splats.into_iter().map(Self::Splat).chain(strips.into_iter().map(Self::Strip)).collect()
    }

    /// The map's own decals and roads, in the order they are drawn: one texture after the
    /// other, as they first come up.
    pub fn of_map(vfs: &Vfs, map: &ScenarioMap) -> Vec<Self> {
        fn by_texture<T>(all: impl Iterator<Item = T>, texture: impl Fn(&T) -> &str) -> Vec<T> {
            let mut groups: Vec<(String, Vec<T>)> = Vec::new();
            for one in all {
                let stem = normalize_vfs_path(texture(&one));
                match groups.iter_mut().find(|g| g.0 == stem) {
                    Some(g) => g.1.push(one),
                    None => groups.push((stem, vec![one])),
                }
            }
            groups.into_iter().flat_map(|g| g.1).collect()
        }
        let (w, h) = (map.info.playable_width.max(1.0), map.info.playable_height.max(1.0));
        let decals = map.terrain_decals.iter().filter(|d| terrain::decal_inside_margin(d, w, h));
        let splats = by_texture(decals, |d| &d.texture_stem).into_iter().map(|d| {
            Self::Splat(StampSplat {
                texture: d.texture_stem.clone(),
                x: d.x,
                z: d.z,
                width: d.scale_x,
                depth: d.scale_z,
                turn: d.rotation_rad,
                tint: d.tint,
                order: 0,
            })
        });
        let shaded = map.terrain_splines.iter().zip(terrain::strip_shades(vfs, map));
        let roads = by_texture(shaded, |s| &s.0.texture_stem).into_iter().map(|(s, shades)| {
            Self::Road(StampTrack {
                texture: s.texture_stem.clone(),
                texels_per_m: s.tex_scale,
                points: s.points.iter().map(|p| [p.x, p.z, p.width]).collect(),
                shades,
                order: 0,
            })
        });
        splats.chain(roads).collect()
    }

    pub fn is_splat(&self) -> bool {
        matches!(self, Self::Splat(_))
    }

    /// The piece, which lies about `from`, as it lies about `to`.
    pub fn carried(mut self, from: Pose, to: Pose) -> Self {
        match &mut self {
            Self::Splat(s) => {
                [s.x, s.z] = from.carry(to, Vec2::new(s.x, s.z)).into();
                s.turn -= to.yaw - from.yaw;
            }
            Self::Strip(t) | Self::Road(t) => {
                for p in &mut t.points {
                    [p[0], p[1]] = from.carry(to, Vec2::new(p[0], p[1])).into();
                }
            }
        }
        self
    }

    /// How much of `points` a splat lies under.
    pub fn share_under(&self, points: &[Vec2]) -> f32 {
        let Self::Splat(s) = self else { return 0.0 };
        let (sin, cos) = s.turn.sin_cos();
        let under = |p: &&Vec2| {
            let d = **p - Vec2::new(s.x, s.z);
            (d.x * cos + d.y * sin).abs() <= 0.5 * s.width.abs() && (d.x * sin - d.y * cos).abs() <= 0.5 * s.depth.abs()
        };
        points.iter().filter(under).count() as f32 / points.len().max(1) as f32
    }

    /// The points it goes by: the middle of a splat, the bends of a strip.
    pub fn points(&self) -> Vec<Vec2> {
        match self {
            Self::Splat(s) => vec![Vec2::new(s.x, s.z)],
            Self::Strip(t) | Self::Road(t) => t.points.iter().map(|p| Vec2::new(p[0], p[1])).collect(),
        }
    }

    /// The ground it reaches.
    pub fn bounds(&self) -> Rect {
        match self {
            Self::Splat(s) => {
                let (sin, cos) = s.turn.sin_cos();
                let half = Vec2::new(
                    (s.width * cos).abs() + (s.depth * sin).abs(),
                    (s.width * sin).abs() + (s.depth * cos).abs(),
                );
                Rect::from_center_size(Vec2::new(s.x, s.z), half)
            }
            // Half its width to either side, and a little for the curve between its bends.
            Self::Strip(t) | Self::Road(t) => t.points.iter().fold(Rect::EMPTY, |all, p| {
                all.union(Rect::from_center_half_size(Vec2::new(p[0], p[1]), Vec2::splat(0.6 * p[2].abs() + 0.5)))
            }),
        }
    }
}

/// Most that the pictures on a [`Shelf`] take. One of 2048 texels with its bumps has 43 MB. What
/// is pushed out is read again when it is needed.
const SHELF_BYTES: usize = 128 << 20;

/// The pictures that paint is made of, the ones last used at hand.
pub(crate) struct Shelf {
    vfs: Option<Arc<Vfs>>,
    tiles: Mutex<ByteCache<String, Tile>>,
}

impl Shelf {
    pub fn new(vfs: Arc<Vfs>) -> Self {
        Self { vfs: Some(vfs), tiles: Mutex::new(ByteCache::new(SHELF_BYTES)) }
    }

    fn tile(&self, texture: &str) -> Option<Arc<Tile>> {
        let stem = normalize_vfs_path(texture);
        if let Some(tile) = self.tiles.lock().ok()?.get(&stem) {
            return Some(tile);
        }
        // Two painters may read the same one at the same time, which does no harm.
        let read = terrain::load_splat_pixels(self.vfs.as_ref()?, &stem);
        let tile = Arc::new(Tile {
            colour: levels(&read.diffuse, read.diffuse_width, read.diffuse_height, TerrainMipKind::AlphaWeightedColor),
            bumps: levels(&read.normal, read.normal_width, read.normal_height, TerrainMipKind::Normal),
            has_edge: read.has_coverage,
        });
        if tile.colour.is_empty() {
            return None;
        }
        self.tiles.lock().ok()?.insert(stem, tile.clone(), tile.bytes());
        Some(tile)
    }
}

/// One picture at every size.
struct Tile {
    colour: Vec<Level>,
    /// Empty: smooth.
    bumps: Vec<Level>,
    /// Its own alpha says where it ends.
    has_edge: bool,
}

impl Tile {
    fn bytes(&self) -> usize {
        self.colour.iter().chain(&self.bumps).map(|level| level.rgba.len()).sum()
    }
}

struct Level {
    size: IVec2,
    rgba: Vec<u8>,
}

fn levels(rgba: &[u8], w: u32, h: u32, kind: TerrainMipKind) -> Vec<Level> {
    if w == 0 || h == 0 || rgba.len() < (w * h * 4) as usize {
        return Vec::new();
    }
    let (all, count) = terrain::build_terrain_mip_chain(rgba, w, h, kind);
    let mut rest = all.as_slice();
    (0..count)
        .map(|i| {
            let size = UVec2::new((w >> i).max(1), (h >> i).max(1));
            let (level, tail) = rest.split_at((size.x * size.y * 4) as usize);
            rest = tail;
            Level { size: size.as_ivec2(), rgba: level.to_vec() }
        })
        .collect()
}

/// Which of `levels`, spread over `metres` of ground, has about `per_m` texels to the metre.
fn level_for(levels: &[Level], metres: Vec2, per_m: f32) -> usize {
    let Some(finest) = levels.first() else { return 0 };
    let own = (finest.size.as_vec2().element_product() / metres.element_product().abs().max(1e-6)).sqrt();
    ((own / per_m).log2().round().max(0.0) as usize).min(levels.len() - 1)
}

impl Level {
    /// The four texels round `uv` and their shares. A strip starts over at its end.
    fn around(&self, uv: Vec2, repeats: bool) -> [(&[u8], f32); 4] {
        let at = uv * self.size.as_vec2() - 0.5;
        let lo = at.floor();
        let f = at - lo;
        let texel = |step: IVec2, share: f32| {
            let mut p = (lo.as_ivec2() + step).clamp(IVec2::ZERO, self.size - 1);
            if repeats {
                p.y = (lo.y as i32 + step.y).rem_euclid(self.size.y);
            }
            let i = (p.y * self.size.x + p.x) as usize * 4;
            (&self.rgba[i..i + 4], share)
        };
        [
            texel(IVec2::ZERO, (1.0 - f.x) * (1.0 - f.y)),
            texel(IVec2::X, f.x * (1.0 - f.y)),
            texel(IVec2::Y, (1.0 - f.x) * f.y),
            texel(IVec2::ONE, f.x * f.y),
        ]
    }
}

/// A [`Tile`] at the size a piece needs it.
struct Brush {
    tile: Arc<Tile>,
    colour: usize,
    bumps: usize,
    repeats: bool,
}

impl Brush {
    /// One picture of `tile` covers `metres`.
    fn new(tile: Arc<Tile>, metres: Vec2, per_m: f32, repeats: bool) -> Self {
        let (colour, bumps) = (level_for(&tile.colour, metres, per_m), level_for(&tile.bumps, metres, per_m));
        Self { tile, colour, bumps, repeats }
    }

    /// Linear colour and cover at `uv`, and how the surface leans along `u` and `v`.
    fn at(&self, uv: Vec2) -> (Vec4, Vec2) {
        let lut = terrain::terrain_srgb_lut();
        let mut colour = Vec4::ZERO;
        for (t, share) in self.tile.colour[self.colour].around(uv, self.repeats) {
            let [r, g, b] = [t[0], t[1], t[2]].map(|c| lut[usize::from(c)]);
            colour += share * Vec4::new(r, g, b, f32::from(t[3]) / 255.0);
        }
        let mut lean = Vec2::ZERO;
        if let Some(bumps) = self.tile.bumps.get(self.bumps) {
            for (t, share) in bumps.around(uv, self.repeats) {
                lean += share * (Vec2::new(f32::from(t[0]), f32::from(t[1])) / 127.5 - 1.0);
            }
        }
        (colour, lean)
    }
}

/// What lies on a point of the ground.
#[derive(Clone, Copy, Default)]
struct Texel {
    /// Linear colour and the lean of its bumps toward `+X` and `+Z`, both times `weight`.
    colour: Vec3,
    lean: Vec2,
    weight: f32,
    /// How much of the ground it hides.
    cover: f32,
}

impl Texel {
    /// Lays paint of `colour` (its cover in `w`) over what is there. All but clear paint
    /// still lends a trace of its colour: the rims of the picture are smoothed with it.
    fn lay(&mut self, colour: Vec4, lean: Vec2) {
        let cover = colour.w.clamp(0.0, 1.0);
        let share = cover.max(1e-3);
        self.colour = self.colour.lerp(colour.truncate(), share);
        self.lean = self.lean.lerp(lean, share);
        self.weight += (1.0 - self.weight) * share;
        self.cover += (1.0 - self.cover) * cover;
    }
}

/// A picture of a piece of ground, its first row the one with the smallest z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Canvas {
    pub corner: Vec2,
    pub per_m: f32,
    pub texels: UVec2,
}

impl Canvas {
    /// No side of a picture is longer.
    const MAX_SIDE: f32 = 4096.0;

    pub fn over(ground: Rect, per_m: f32) -> Self {
        let per_m = per_m.min(Self::MAX_SIDE / ground.size().max_element().max(1.0));
        // In whole blocks of four by four, as the card packs them ([`crate::texture_pack`]).
        let blocks = (ground.size() * per_m / 4.0).ceil();
        let texels = (blocks * 4.0).clamp(Vec2::splat(4.0), Vec2::splat(Self::MAX_SIDE));
        Self { corner: ground.min, per_m, texels: texels.as_uvec2() }
    }

    /// In metres.
    pub fn size(&self) -> Vec2 {
        self.texels.as_vec2() / self.per_m
    }
}

/// Rows of a picture being painted.
struct Band<'a> {
    canvas: Canvas,
    /// The first of the rows.
    top: u32,
    texels: &'a mut [Texel],
    /// The last strip that was laid on each texel: where two of its triangles meet, only one
    /// of them paints.
    strips: &'a mut [u32],
}

impl Band<'_> {
    fn rows(&self) -> u32 {
        (self.texels.len() / self.canvas.texels.x as usize) as u32
    }

    /// The middle of the first texel of `row`.
    fn start(&self, row: u32) -> Vec2 {
        self.canvas.corner + Vec2::new(0.5, (self.top + row) as f32 + 0.5) / self.canvas.per_m
    }

    /// Which rows reach the ground from `lo` to `hi` (z).
    fn rows_over(&self, lo: f32, hi: f32) -> std::ops::Range<u32> {
        let row = |z: f32| (z - self.canvas.corner.y) * self.canvas.per_m - 0.5 - self.top as f32;
        let last = self.rows() as f32;
        row(lo).ceil().clamp(0.0, last) as u32..(row(hi).floor() + 1.0).clamp(0.0, last) as u32
    }

    /// The steps from `0` on along a row that keep every one of `(from, step)` within
    /// `lo..=hi`.
    fn steps(&self, lines: &[(f32, f32)], lo: f32, hi: f32) -> std::ops::Range<u32> {
        let mut span = (0.0, self.canvas.texels.x as f32 - 1.0);
        for &(from, step) in lines {
            if step.abs() < 1e-9 {
                if !(lo..=hi).contains(&from) {
                    return 0..0;
                }
                continue;
            }
            let (a, b) = ((lo - from) / step, (hi - from) / step);
            span = (a.min(b).max(span.0), a.max(b).min(span.1));
        }
        if span.0 > span.1 {
            return 0..0;
        }
        span.0.ceil() as u32..span.1.floor() as u32 + 1
    }
}

/// A piece made ready for the painter.
enum Ready {
    Splat {
        brush: Brush,
        at: Vec2,
        /// What `u` and `v` gain per metre.
        u: Vec2,
        v: Vec2,
        tint: Vec4,
        bounds: Rect,
    },
    Strip {
        brush: Brush,
        triangles: Vec<Triangle>,
        shades: StampTrack,
        /// `v` at the end of the strip.
        ends_at: f32,
    },
}

struct Triangle {
    corners: [Vec2; 3],
    uv: [Vec2; 3],
    cover: [f32; 3],
    /// Where `u` and `v` grow to.
    right: Vec2,
    along: Vec2,
}

impl Ready {
    fn new(piece: &Piece, shelf: &Shelf, per_m: f32) -> Option<Self> {
        match piece {
            Piece::Splat(s) => {
                let size = Vec2::new(s.width.abs(), s.depth.abs());
                if !(size.is_finite() && size.min_element() >= 0.05 && s.turn.is_finite()) {
                    return None;
                }
                let brush = Brush::new(shelf.tile(&s.texture)?, size, per_m, false);
                let (sin, cos) = s.turn.sin_cos();
                let [b, g, r, a] = s.tint.map(|c| f32::from(c) / 255.0);
                Some(Self::Splat {
                    brush,
                    at: Vec2::new(s.x, s.z),
                    u: Vec2::new(cos, sin) / size.x,
                    // The picture's top is its far edge, see `terrain::build_decal_geometry`.
                    v: Vec2::new(sin, -cos) / size.y,
                    tint: Vec4::new(r, g, b, a),
                    bounds: piece.bounds(),
                })
            }
            Piece::Strip(t) | Piece::Road(t) => {
                let tile = shelf.tile(&t.texture)?;
                let height = tile.colour.first().map_or(0, |l| l.size.y) as u32;
                let line = TerrainSpline {
                    texture_stem: t.texture.clone(),
                    tex_scale: t.texels_per_m,
                    points: t.points.iter().map(|p| TerrainSplinePoint { x: p[0], z: p[1], width: p[2], y_offset: 0.0 }).collect(),
                };
                let geom = terrain::build_ribbon_geometry_for_strip(&level_ground(), &line, height)?;
                let is_road = matches!(piece, Piece::Road(_));
                let cover = |i: usize| match (is_road, tile.has_edge) {
                    (true, _) if t.shades.is_empty() => geom.alpha.get(i).copied().unwrap_or(1.0),
                    (false, true) => 1.0,
                    // The sides of a road, without the ends: its shades say how those fade.
                    _ => terrain::ribbon_side_cover(geom.uvs[i][0]),
                };
                let triangle = |t: &[u32; 3]| {
                    let i = [t[0], t[1], t[2]].map(|i| i as usize);
                    let corners = i.map(|i| Vec2::new(geom.positions[i][0], geom.positions[i][2]));
                    let uv = i.map(|i| Vec2::from(geom.uvs[i]));
                    let (e, f) = (corners[1] - corners[0], corners[2] - corners[0]);
                    let (du, dv) = (uv[1] - uv[0], uv[2] - uv[0]);
                    let turn = du.perp_dot(dv);
                    Triangle {
                        corners,
                        uv,
                        cover: i.map(cover),
                        right: ((e * dv.y - f * du.y) * turn).normalize_or_zero(),
                        along: ((f * du.x - e * dv.x) * turn).normalize_or_zero(),
                    }
                };
                let triangles: Vec<Triangle> = geom.indices.as_chunks::<3>().0.iter().map(triangle).collect();
                let width = t.points.iter().map(|p| p[2].abs()).fold(0.0, f32::max);
                let repeat = terrain::ribbon_repeat_metres(t.texels_per_m, height);
                let ends_at = geom.uvs.iter().map(|uv| uv[1]).fold(1e-6, f32::max);
                Some(Self::Strip {
                    brush: Brush::new(tile, Vec2::new(width, repeat), per_m, true),
                    triangles,
                    shades: StampTrack { points: Vec::new(), ..t.clone() },
                    ends_at,
                })
            }
        }
    }

    /// Paints it on `band`; `number` is its own among the pieces.
    fn lay(&self, band: &mut Band, number: u32) {
        let step = band.canvas.per_m.recip();
        let width = band.canvas.texels.x as usize;
        match self {
            Self::Splat { brush, at, u, v, tint, bounds } => {
                for row in band.rows_over(bounds.min.y, bounds.max.y) {
                    let from = band.start(row) - *at;
                    let uv = Vec2::new(from.dot(*u), from.dot(*v)) + 0.5;
                    let per_step = Vec2::new(u.x, v.x) * step;
                    for i in band.steps(&[(uv.x, per_step.x), (uv.y, per_step.y)], 0.0, 1.0) {
                        let uv = uv + per_step * i as f32;
                        let (mut colour, lean) = brush.at(uv);
                        colour *= *tint;
                        if !brush.tile.has_edge {
                            colour.w *= terrain::radial_edge_fade(uv.into());
                        }
                        let lean = lean.x * u.normalize_or_zero() + lean.y * v.normalize_or_zero();
                        band.texels[row as usize * width + i as usize].lay(colour, lean);
                    }
                }
            }
            Self::Strip { brush, triangles, shades, ends_at } => {
                for t in triangles {
                    let [a, b, c] = t.corners;
                    let area = (b - a).perp_dot(c - a);
                    if area.abs() < 1e-9 {
                        continue;
                    }
                    let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
                    for row in band.rows_over(lo.y, hi.y) {
                        let from = band.start(row) - a;
                        // The share of `b` and `c` at the start of the row, and per step.
                        let to_b = (from.perp_dot(c - a) / area, (c - a).y / area * step);
                        let to_c = ((b - a).perp_dot(from) / area, -(b - a).y / area * step);
                        let to_a = (1.0 - to_b.0 - to_c.0, -to_b.1 - to_c.1);
                        for i in band.steps(&[to_a, to_b, to_c], -1e-4, 2.0) {
                            let texel = row as usize * width + i as usize;
                            if band.strips[texel] == number {
                                continue;
                            }
                            band.strips[texel] = number;
                            let [wa, wb, wc] = [to_a, to_b, to_c].map(|(from, step)| from + step * i as f32);
                            let uv = t.uv[0] * wa + t.uv[1] * wb + t.uv[2] * wc;
                            let (mut colour, lean) = brush.at(uv);
                            colour *= Vec4::from(shades.shade_at(uv.y / ends_at));
                            colour.w *= t.cover[0] * wa + t.cover[1] * wb + t.cover[2] * wc;
                            band.texels[texel].lay(colour, lean.x * t.right + lean.y * t.along);
                        }
                    }
                }
            }
        }
    }
}

/// How a picture is going to be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Finish {
    /// Laid over the ground ([`terrain::overlay_material`]): the colour as it is, its cover
    /// apart, and the bumps with `u` toward `+X` and `v` toward `+Z`.
    Sheet,
    /// Mixed into another surface ([`crate::seated::PaintPatch`]): the colour times its cover.
    Mixed,
}

/// `pieces` painted on `canvas`, the first of them undermost: the picture and, for a sheet, its
/// bumps.
pub(crate) fn picture(canvas: Canvas, pieces: &[Piece], shelf: &Shelf, finish: Finish) -> (Image, Option<Image>) {
    const BAND: u32 = 64;
    let ready: Vec<Ready> = pieces.iter().filter_map(|p| Ready::new(p, shelf, canvas.per_m)).collect();
    let UVec2 { x: width, y: height } = canvas.texels;
    let whole = (width * height * 4) as usize;
    let mut colours = Vec::with_capacity(whole);
    let mut bumps = Vec::with_capacity(if finish == Finish::Sheet { whole } else { 0 });
    let mut texels = vec![Texel::default(); (width * BAND) as usize];
    let mut strips = vec![0u32; texels.len()];
    for top in (0..height).step_by(BAND as usize) {
        let there = (width * BAND.min(height - top)) as usize;
        let (texels, strips) = (&mut texels[..there], &mut strips[..there]);
        texels.fill(Texel::default());
        strips.fill(0);
        let mut band = Band { canvas, top, texels, strips };
        for (i, piece) in ready.iter().enumerate() {
            piece.lay(&mut band, i as u32 + 1);
        }
        for t in band.texels.iter() {
            let share = t.weight.max(1e-6).recip();
            let shown = if finish == Finish::Mixed { share * t.cover } else { share };
            colours.extend((t.colour * shown).to_array().map(terrain::terrain_linear_to_srgb_u8));
            colours.push((t.cover * 255.0).round() as u8);
            if finish == Finish::Sheet {
                let lean = (t.lean * share).clamp_length_max(1.0);
                let up = (1.0 - lean.length_squared()).max(0.0).sqrt();
                bumps.extend([lean.x, lean.y, up, 1.0].map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8));
            }
        }
    }
    let kind = if finish == Finish::Mixed { TerrainMipKind::Color } else { TerrainMipKind::AlphaWeightedColor };
    let colours = terrain::flat_image(width, height, colours, TextureFormat::Rgba8UnormSrgb, false, kind);
    let bumps = (finish == Finish::Sheet).then(|| {
        let mut image = terrain::flat_image(width, height, bumps, TextureFormat::Rgba8Unorm, false, TerrainMipKind::Normal);
        // The renderer knows how far up a bump points from the other two: half the memory.
        image.data = Some(crate::engine_helpers::pixels(&image).as_chunks::<4>().0.iter().flat_map(|t| [t[0], t[1]]).collect());
        image.texture_descriptor.format = TextureFormat::Rg8Unorm;
        image
    });
    (colours, bumps)
}

/// Two by two points of flat ground, for a strip to be laid out on.
fn level_ground() -> ScenarioMap {
    ScenarioMap {
        vfs_base: String::new(),
        info: ScenarioInfo {
            scenario_name: String::new(),
            max_players: 0,
            playable_width: 1.0,
            playable_height: 1.0,
            points: Vec::new(),
        },
        heightfield: Heightfield {
            width: 2,
            height: 2,
            cell_size: 1.0,
            heights: vec![0.0; 4],
            min_height: 0.0,
            max_height: 0.0,
        },
        impass: None,
        territory: None,
        cover: CoverGrid { width: 1, height: 1, cells: vec![0], objects: Vec::new() },
        placed_entities: Vec::new(),
        terrain_layers: Vec::new(),
        terrain_decals: Vec::new(),
        terrain_splines: Vec::new(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
    use poz2_map::TerrainDecal;

    use super::*;

    /// A shelf that holds only pictures of the test: a name, a size, its texels, and the
    /// lean of its bumps, the same all over.
    pub(crate) struct Own(pub &'static str, pub u32, pub u32, pub fn(u32, u32) -> [u8; 4], pub Option<Vec2>);

    pub(crate) fn shelf(own: &[Own]) -> Shelf {
        let tile = |t: &Own| {
            let texels: Vec<u8> = (0..t.2).flat_map(|y| (0..t.1).flat_map(move |x| t.3(x, y))).collect();
            let bumps = t.4.map(|lean| {
                let n = lean.extend((1.0 - lean.length_squared()).sqrt()).to_array();
                let n = n.map(|v| ((v * 0.5 + 0.5) * 255.0).round() as u8);
                [n[0], n[1], n[2], 255].repeat((t.1 * t.2) as usize)
            });
            Tile {
                has_edge: texels.as_chunks::<4>().0.iter().any(|t| t[3] < 250),
                colour: levels(&texels, t.1, t.2, TerrainMipKind::AlphaWeightedColor),
                bumps: levels(&bumps.unwrap_or_default(), t.1, t.2, TerrainMipKind::Normal),
            }
        };
        let mut tiles = ByteCache::new(usize::MAX);
        for t in own {
            let tile = tile(t);
            let bytes = tile.bytes();
            tiles.insert(normalize_vfs_path(t.0), Arc::new(tile), bytes);
        }
        Shelf { vfs: None, tiles: Mutex::new(tiles) }
    }

    /// A map with more paint than fits: the shelf stays under its cap, and what it let go of
    /// is only read again.
    #[test]
    fn a_full_shelf_lets_go_of_what_was_not_used_for_longest() {
        let own = [Own("a", 8, 8, |_, _| [1; 4], None), Own("b", 8, 8, |_, _| [2; 4], None), Own("c", 8, 8, |_, _| [3; 4], None)];
        let all = shelf(&own);
        let one = all.tile("a").expect("it is there").bytes();
        assert_eq!(one, 4 * (64 + 16 + 4 + 1), "every size counts");
        let few = Shelf { vfs: None, tiles: Mutex::new(ByteCache::new(2 * one)) };
        for name in ["a", "b", "c"] {
            few.tiles.lock().unwrap().insert(name.into(), all.tile(name).unwrap(), one);
        }
        assert!(few.tile("a").is_none() && few.tile("b").is_some() && few.tile("c").is_some());
        assert!(few.tiles.lock().unwrap().held() <= 2 * one);
    }

    fn splat(texture: &str, at: [f32; 2], size: [f32; 2], turn: f32, order: u32) -> StampSplat {
        StampSplat { texture: texture.into(), x: at[0], z: at[1], width: size[0], depth: size[1], turn, tint: [255; 4], order }
    }

    fn strip(texture: &str, points: &[[f32; 3]], order: u32) -> StampTrack {
        StampTrack { texture: texture.into(), texels_per_m: 32.0, points: points.to_vec(), shades: Vec::new(), order }
    }

    /// The texel of the largest size of `image` at `p`.
    pub(crate) fn texel(canvas: &Canvas, image: &Image, p: Vec2) -> Vec<i32> {
        let at = ((p - canvas.corner) * canvas.per_m).floor().as_uvec2();
        assert!(at.cmplt(canvas.texels).all(), "{p} is off the picture");
        let size = image.texture_descriptor.format.block_copy_size(None).unwrap() as usize;
        let i = (at.y * canvas.texels.x + at.x) as usize * size;
        crate::engine_helpers::pixels(image)[i..i + size].iter().map(|v| i32::from(*v)).collect()
    }

    fn near(a: &[i32], b: &[i32], off: i32) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() <= off)
    }

    #[test]
    fn m85_higher_numbers_lie_on_top_and_strips_over_splats() {
        let shelf = shelf(&[
            Own("red", 8, 8, |_, _| [255, 0, 0, 255], None),
            Own("green", 8, 8, |_, _| [0, 255, 0, 255], None),
            // Half see-through.
            Own("veil", 8, 8, |_, _| [0, 0, 255, 128], None),
        ]);
        let mut stamp = Stamp {
            splats: vec![splat("green", [1.0, 0.0], [4.0, 4.0], 0.0, 6), splat("red", [0.0, 0.0], [8.0, 8.0], 0.0, 2)],
            tracks: vec![strip("veil", &[[-3.0, 0.0, 1.0], [3.0, 0.0, 1.0]], 1)],
            objects: Vec::new(),
        };
        let canvas = Canvas::over(Rect::from_center_size(Vec2::ZERO, Vec2::splat(10.0)), 10.0);
        let look = |stamp: &Stamp, p: [f32; 2]| {
            let (image, bumps) = picture(canvas, &Piece::of_stamp(stamp), &shelf, Finish::Sheet);
            assert_eq!(bumps.unwrap().texture_descriptor.format, TextureFormat::Rg8Unorm);
            texel(&canvas, &image, p.into())
        };
        // An opaque picture has no edge of its own: it fades to its rim, so only its middle is solid.
        assert!(near(&look(&stamp, [1.0, 0.8]), &[0, 255, 0, 255], 3), "{:?}", look(&stamp, [1.0, 0.8]));
        let under_strip = look(&stamp, [1.0, 0.0]);
        assert!(under_strip[1] > 180 && under_strip[2] > 180 && under_strip[0] < 8, "{under_strip:?}");
        assert_eq!(look(&stamp, [4.9, 4.9]), [0; 4], "bare ground");
        (stamp.splats[0].order, stamp.splats[1].order) = (2, 6);
        assert!(near(&look(&stamp, [1.0, 0.8]), &[255, 0, 0, 255], 3), "{:?}", look(&stamp, [1.0, 0.8]));
    }

    /// A splat in the picture lies as the same decal of a map is drawn: the same corner of its
    /// texture on the same spot, and its bumps leaning the same way.
    #[test]
    fn m85_a_painted_splat_lies_like_a_drawn_decal() {
        let lean = Vec2::new(0.55, 0.2);
        let shelf = shelf(&[Own(
            "four",
            32,
            32,
            |x, y| match (x < 16, y < 16) {
                (true, true) => [255, 0, 0, 255],
                (false, true) => [0, 255, 0, 255],
                (true, false) => [0, 0, 255, 255],
                (false, false) => [255, 255, 0, 255],
            },
            Some(lean),
        )]);
        let canvas = Canvas::over(Rect::from_center_size(Vec2::ZERO, Vec2::splat(16.0)), 16.0);
        for turn in [0.0, 0.7, 2.4, -1.9] {
            let decal = TerrainDecal {
                texture_stem: "four".into(),
                x: 1.0,
                z: -2.0,
                scale_x: 6.0,
                scale_z: 4.0,
                rotation_rad: turn,
                tint: [255; 4],
            };
            let geom = terrain::build_decal_geometry(&level_ground(), &decal).unwrap();
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, geom.positions.clone());
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; geom.positions.len()]);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, geom.uvs.clone());
            mesh.insert_indices(Indices::U32(geom.indices.clone()));
            mesh.generate_tangents().unwrap();
            let Some(VertexAttributeValues::Float32x4(tangents)) = mesh.attribute(Mesh::ATTRIBUTE_TANGENT) else { panic!() };
            // As the renderer reads a bump map whose green points down the picture.
            let t = Vec4::from(tangents[0]);
            let drawn = lean.x * t.truncate() - lean.y * t.w * Vec3::Y.cross(t.truncate());

            let pieces = [Piece::Splat(splat("four", [1.0, -2.0], [6.0, 4.0], turn, 0))];
            let (colours, bumps) = picture(canvas, &pieces, &shelf, Finish::Sheet);
            let bumps = bumps.unwrap();
            for t in geom.indices.as_chunks::<3>().0 {
                let mean = |v: &dyn Fn(usize) -> Vec2| t.iter().map(|i| v(*i as usize)).sum::<Vec2>() / 3.0;
                let at = mean(&|i| Vec2::new(geom.positions[i][0], geom.positions[i][2]));
                let uv = mean(&|i| Vec2::from(geom.uvs[i]));
                let want = match (uv.x < 0.5, uv.y < 0.5) {
                    (true, true) => [255, 0, 0],
                    (false, true) => [0, 255, 0],
                    (true, false) => [0, 0, 255],
                    (false, false) => [255, 255, 0],
                };
                let got = texel(&canvas, &colours, at);
                assert!(near(&got[..3], &want, 3), "turned {turn}, at {at}: {got:?}, drawn {want:?}");
                let bump = texel(&canvas, &bumps, at);
                let bump = Vec2::new(bump[0] as f32, bump[1] as f32) / 127.5 - 1.0;
                assert!((bump - Vec2::new(drawn.x, drawn.z)).length() < 0.02, "turned {turn}: leans {bump}, drawn {drawn}");
            }
        }
    }

    /// Two triangles of a strip meet along their whole diagonal. Neither paints over the other
    /// there, and none of it is left out.
    #[test]
    fn m85_a_strip_has_no_seams() {
        let shelf = shelf(&[Own("veil", 16, 64, |_, _| [200, 200, 200, 128], None)]);
        let bend = [[-6.0, -4.0, 3.0], [-1.0, -3.5, 3.0], [3.0, 1.0, 3.0], [2.5, 6.0, 3.0]];
        let canvas = Canvas::over(Rect::from_center_size(Vec2::ZERO, Vec2::splat(18.0)), 20.0);
        let (image, _) = picture(canvas, &[Piece::Strip(strip("veil", &bend, 0))], &shelf, Finish::Sheet);
        let covers: Vec<u8> = crate::engine_helpers::pixels(&image).as_chunks::<4>().0.iter().take(canvas.texels.element_product() as usize).map(|t| t[3]).collect();
        let painted = covers.iter().filter(|c| **c > 0).count() as f32 / canvas.per_m.powi(2);
        assert!((38.0..52.0).contains(&painted), "a strip 3 m wide and some 14 m long covers {painted} m²");
        assert!(covers.iter().all(|c| *c == 0 || (127..=129).contains(c)), "it is as thin everywhere");
        // Along every row of the picture it is one unbroken piece.
        let wide = canvas.texels.x as usize;
        for (row, line) in covers.chunks_exact(wide).enumerate() {
            let breaks = line.windows(2).filter(|w| w[0] > 0 && w[1] == 0).count();
            assert!(breaks <= 2, "row {row} breaks {breaks} times");
        }
    }

    /// A road of the map has the same soft sides and ends in the picture as on the ground.
    #[test]
    fn m85_a_painted_road_fades_like_a_drawn_one() {
        let shelf = shelf(&[Own("road", 64, 512, |_, _| [90, 80, 70, 255], None)]);
        let points = [[-9.0, 0.0, 4.0], [0.0, 1.0, 4.0], [9.0, 0.0, 4.0]];
        let line = TerrainSpline {
            texture_stem: "road".into(),
            tex_scale: 32.0,
            points: points.iter().map(|p| TerrainSplinePoint { x: p[0], z: p[1], width: p[2], y_offset: 0.0 }).collect(),
        };
        let drawn = terrain::build_ribbon_geometry_for_strip(&level_ground(), &line, 512).unwrap();
        let canvas = Canvas::over(Rect::from_center_size(Vec2::ZERO, Vec2::splat(24.0)), 20.0);
        let (image, _) = picture(canvas, &[Piece::Road(strip("road", &points, 0))], &shelf, Finish::Sheet);
        let mut soft = 0;
        for t in drawn.indices.as_chunks::<3>().0 {
            let corners = [t[0], t[1], t[2]].map(|i| i as usize);
            let at = corners.map(|i| Vec2::new(drawn.positions[i][0], drawn.positions[i][2])).iter().sum::<Vec2>() / 3.0;
            let want = corners.map(|i| drawn.alpha[i]).iter().sum::<f32>() / 3.0 * 255.0;
            let got = texel(&canvas, &image, at)[3];
            assert!((got as f32 - want).abs() < 14.0, "at {at}: covers {got}, drawn {want}");
            soft += usize::from(want < 230.0);
        }
        assert!(soft >= 8, "{soft} of its triangles are at its sides or ends");
        // One with shades of its own comes and goes by them alone.
        let mut shaded = strip("road", &points, 0);
        shaded.shades = vec![(0.0, [255; 4]), (0.5, [255, 255, 255, 128]), (1.0, [255, 255, 255, 0])];
        let (image, _) = picture(canvas, &[Piece::Road(shaded)], &shelf, Finish::Sheet);
        let cover = |x: f32, z: f32| texel(&canvas, &image, Vec2::new(x, z))[3];
        assert!(cover(-8.7, 0.0) > 240 && (120..137).contains(&cover(0.0, 1.0)) && cover(8.8, 0.0) < 12);
        // A duckboard with an edge of its own keeps its sides, and fades by its shades alone.
        let mut boards = strip("boards", &points, 0);
        boards.shades = vec![(0.0, [255, 255, 255, 0]), (0.5, [255; 4]), (1.0, [255, 255, 255, 0])];
        let edged = tests::shelf(&[Own("boards", 64, 64, |x, _| [90, 80, 70, if x < 4 { 0 } else { 255 }], None)]);
        let (image, _) = picture(canvas, &[Piece::Strip(boards)], &edged, Finish::Sheet);
        let cover = |x: f32, z: f32| texel(&canvas, &image, Vec2::new(x, z))[3];
        assert!(cover(0.0, 1.0) > 245 && (110..145).contains(&cover(-4.5, 0.7)) && cover(-8.8, 0.0) < 12);
        assert!(cover(0.0, -0.9) > 240, "solid to its side: {}", cover(0.0, -0.9));
    }

    /// The feet of structures mix the picture into their own surface, so there its colour is
    /// already times its cover.
    #[test]
    fn m85_a_patch_is_the_sheet_times_its_cover() {
        let shelf = shelf(&[
            Own("earth", 16, 16, |x, y| [140, 110, (60 + x * 4) as u8, (y * 17) as u8], None),
            Own("ash", 16, 16, |x, _| [40, 40, 40, (x * 15) as u8], None),
        ]);
        let pieces = [
            Piece::Splat(splat("earth", [0.0, 0.0], [6.0, 6.0], 0.4, 0)),
            Piece::Splat(splat("ash", [1.0, 1.0], [5.0, 3.0], -0.9, 2)),
        ];
        let canvas = Canvas::over(Rect::from_center_size(Vec2::ZERO, Vec2::splat(9.0)), 12.0);
        let (sheet, bumps) = picture(canvas, &pieces, &shelf, Finish::Sheet);
        let (patch, none) = picture(canvas, &pieces, &shelf, Finish::Mixed);
        assert!(bumps.is_some() && none.is_none());
        let lut = terrain::terrain_srgb_lut();
        let mut shown = 0;
        for y in 0..canvas.texels.y {
            for x in 0..canvas.texels.x {
                let at = canvas.corner + (UVec2::new(x, y).as_vec2() + 0.5) / canvas.per_m;
                let (s, p) = (texel(&canvas, &sheet, at), texel(&canvas, &patch, at));
                assert_eq!(s[3], p[3]);
                shown += usize::from(s[3] > 0);
                for c in 0..3 {
                    let want = lut[s[c] as usize] * s[3] as f32 / 255.0;
                    assert!((lut[p[c] as usize] - want).abs() < 0.012, "at {at}: {p:?} for {s:?}");
                }
            }
        }
        assert!(shown > 3_000, "{shown} texels are painted");
    }

    #[test]
    fn m85_a_piece_goes_where_its_structure_goes() {
        let (from, to) = (Pose { at: Vec2::new(4.0, -2.0), yaw: 0.3 }, Pose { at: Vec2::new(-7.0, 5.0), yaw: 2.1 });
        // Two metres ahead of the one, and turned its way: two metres ahead of the other.
        let ahead = |p: Pose| p.at + 2.0 * Vec2::new(p.yaw.sin(), p.yaw.cos());
        assert!(from.carry(to, ahead(from)).distance(ahead(to)) < 1e-5);
        let other = Pose { at: ahead(from), yaw: 0.3 };
        let carried = from.carry_pose(to, other);
        assert!(carried.at.distance(ahead(to)) < 1e-5 && (carried.yaw - 2.1).abs() < 1e-6);
        // The corners of a splat go with it.
        let corner = |s: &StampSplat| {
            let (sin, cos) = s.turn.sin_cos();
            Vec2::new(s.x, s.z) + 0.5 * s.width * Vec2::new(cos, sin) + 0.5 * s.depth * Vec2::new(-sin, cos)
        };
        let one = splat("earth", [6.0, 1.0], [5.0, 3.0], 0.8, 0);
        let Piece::Splat(moved) = Piece::Splat(one.clone()).carried(from, to) else { panic!() };
        assert!(from.carry(to, corner(&one)).distance(corner(&moved)) < 1e-4);
        let bounds = Piece::Splat(one.clone()).bounds();
        assert!(bounds.contains(corner(&one)) && bounds.size().max_element() < 6.0, "{bounds:?}");
    }
}
