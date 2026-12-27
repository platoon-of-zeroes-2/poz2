//! What a frozen river looks like and how high it is: the clear dark ice with fractures in it
//! ([`crate::terrain::ice_sheet_material`]), the snow the wind left on it, the veins and broken
//! rims of damaged ice, and the height units, vehicles and wrecks stand at on it.
//! Everything here is made in code; no file is read.

use std::f32::consts::TAU;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_resource::{Extent3d, Face, TextureDimension, TextureFormat};
use poz2_sim::{IceCellState, SimWorld};

use crate::props::{MipMode, attach_mip_chain, normal_image_rg8, repeating_sampler};
use crate::terrain::{ICE_CELL_M, ICE_CORE_DEPTH_M, ICE_HOLE_DROP_M, ICE_SURFACE_LIFT_M, IceCellLook, IceSheetLayout};

// ---------------------------------------------------------------------------------------
// Standing on the ice
// ---------------------------------------------------------------------------------------

/// How far beyond the sim's ice the drawn sheet still runs over a shallow shore.
const SHORE_M: [f32; 2] = [ICE_CELL_M, 2.0 * ICE_CELL_M];
/// How far into deep water the sim froze nothing over (cells no one can walk, by a bridge or a
/// wreck) the ice round it is looked for: the sheet is drawn over those all the same.
const BLOCKED_M: [f32; 2] = [4.0 * ICE_CELL_M, 7.0 * ICE_CELL_M];

/// The ice under `(x, z)`, if it still carries anything: solid or cracked, and the thin sheet
/// along its shore. `None` on land, over open water and on every map without ice.
pub(crate) fn ice_surface_y(world: &SimWorld, x: f32, z: f32) -> Option<f32> {
    let ice = world.ice.as_ref()?;
    let carries = |x: f32, z: f32| {
        matches!(ice.state_at_world(x, z), IceCellState::SolidIce | IceCellState::CrackedIce)
    };
    let on_ice = match ice.state_at_world(x, z) {
        IceCellState::SolidIce | IceCellState::CrackedIce => true,
        IceCellState::OpenWater => false,
        IceCellState::Land => {
            let beside = |reaches: &[f32]| {
                reaches.iter().any(|&reach| {
                    (0..8).any(|i| {
                        let (dz, dx) = (i as f32 * TAU / 8.0).sin_cos();
                        carries(x + dx * reach, z + dz * reach)
                    })
                })
            };
            beside(&SHORE_M) || (beside(&BLOCKED_M) && world.map().is_underwater(x, z, ICE_CORE_DEPTH_M))
        }
    };
    let plane = on_ice.then(|| world.map().water_plane_at(x, z)).flatten()?;
    Some(plane + ICE_SURFACE_LIFT_M)
}

/// The height things stand at.
pub(crate) trait SurfaceHeight {
    /// The ground, or the ice over it: a frozen river's bed lies metres under what is seen.
    fn surface_at(&self, x: f32, z: f32) -> f32 {
        self.dug_surface_at(x, z, 0.0)
    }

    /// The same with the ground `dug` higher (deeper below 0) by shell holes. A hole in the
    /// bed does not lower the ice over it.
    fn dug_surface_at(&self, x: f32, z: f32, dug: f32) -> f32;
}

impl SurfaceHeight for SimWorld {
    fn dug_surface_at(&self, x: f32, z: f32, dug: f32) -> f32 {
        let ground = self.height_at(x, z) + if dug.is_finite() { dug } else { 0.0 };
        ice_surface_y(self, x, z).map_or(ground, |ice| ground.max(ice))
    }
}

// ---------------------------------------------------------------------------------------
// The texture
// ---------------------------------------------------------------------------------------

/// Pixels along the side of the ice texture. It covers 8 m, so a pixel is 8 mm: a fracture is
/// a line and not a band.
pub(crate) const ICE_TEXTURE_PX: u32 = 1024;
/// What the snow's tile covers.
pub(crate) const SNOW_TILE_M: f32 = 11.0;

/// The ice sheet's maps, all of one tile that repeats without a seam.
pub(crate) struct IceTexture {
    /// sRGB colour; the sheet's vertex colours tint it by depth.
    pub albedo: Vec<u8>,
    /// Linear, roughness in green and no metal in blue.
    pub roughness: Vec<u8>,
    /// Tangent-space normals.
    pub normal: Vec<u8>,
}

fn hash(x: i32, y: i32, salt: u32) -> f32 {
    let mut n = (x as u32)
        .wrapping_mul(374_761_393)
        .wrapping_add((y as u32).wrapping_mul(668_265_263))
        .wrapping_add(salt.wrapping_mul(2_246_822_519));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    n ^= n >> 16;
    (n & 0xffff) as f32 / 65_535.0
}

fn smooth(from: f32, to: f32, v: f32) -> f32 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Value noise at `(u, v)` of the tile with `cells` lattice cells each way, repeating with it.
fn noise(u: f32, v: f32, cells: [i32; 2], salt: u32) -> f32 {
    let (x, y) = (u * cells[0] as f32, v * cells[1] as f32);
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let at = |dx: i32, dy: i32| hash((x0 + dx).rem_euclid(cells[0]), (y0 + dy).rem_euclid(cells[1]), salt);
    let (tx, ty) = (smooth(0.0, 1.0, x - x.floor()), smooth(0.0, 1.0, y - y.floor()));
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * tx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * tx;
    top + (bottom - top) * ty
}

/// How far (in lattice cells) `(u, v)` is from the nearest seam between two plates of ice.
fn seam(u: f32, v: f32, cells: i32, salt: u32) -> f32 {
    let p = Vec2::new(u, v) * cells as f32;
    let base = p.floor();
    let mut nearest = (f32::MAX, Vec2::ZERO);
    let mut points = [Vec2::ZERO; 25];
    for (k, point) in points.iter_mut().enumerate() {
        let (dx, dy) = (k as i32 % 5 - 2, k as i32 / 5 - 2);
        let (cx, cy) = (base.x as i32 + dx, base.y as i32 + dy);
        let (hx, hy) = (cx.rem_euclid(cells), cy.rem_euclid(cells));
        *point = Vec2::new(cx as f32 + 0.1 + 0.8 * hash(hx, hy, salt), cy as f32 + 0.1 + 0.8 * hash(hx, hy, salt + 1));
        let d = point.distance_squared(p);
        if d < nearest.0 {
            nearest = (d, *point);
        }
    }
    let mut edge = f32::MAX;
    for point in points {
        let across = point - nearest.1;
        if across.length_squared() > 1.0e-6 {
            edge = edge.min(((nearest.1 + point) * 0.5 - p).dot(across.normalize()));
        }
    }
    edge.max(0.0)
}

/// Paint the tile, `side` pixels each way: clear dark ice, clouded in places, with old healed
/// fractures standing in it, strings of bubbles, and a skin of frost where the wind has not
/// polished it. The vertex colours make it slate or teal; the snow lies on its own mesh.
pub(crate) fn paint_ice(side: u32) -> IceTexture {
    let n = side as usize;
    let mut albedo = Vec::with_capacity(n * n * 4);
    let mut roughness = Vec::with_capacity(n * n * 4);
    let mut height = Vec::with_capacity(n * n);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            // Ice breaks in long uneven arcs: bent widely, then finely.
            let bend = |salt: u32| {
                (noise(u, v, [4, 4], salt) - 0.5) * 0.16 + (noise(u, v, [19, 19], salt + 1) - 0.5) * 0.030
            };
            let (wu, wv) = (u + bend(11), v + bend(14));
            let cloud = noise(wu, wv, [3, 4], 1) * 0.6 + noise(u, v, [13, 13], 2) * 0.4;
            let frost = smooth(0.52, 0.80, noise(wu, wv, [4, 7], 5) * 0.55 + noise(u, v, [27, 27], 3) * 0.45);
            let grain = noise(u, v, [170, 170], 4);

            // A few fractures run through, most stop short: none closes into a plate.
            let runs = smooth(0.42, 0.66, noise(u, v, [5, 5], 8));
            let far = seam(wu, wv, 3, 21);
            let long = (1.0 - smooth(0.0, 0.016, far)) * runs;
            // The fracture leans away under the surface: a faint curtain on one side of it.
            let curtain = (1.0 - smooth(0.0, 0.13, far)) * runs * smooth(0.45, 0.55, noise(u, v, [3, 3], 17));
            let hair = (1.0 - smooth(0.0, 0.030, seam(wu + 0.37, wv + 0.11, 9, 31))) * smooth(0.55, 0.78, noise(u, v, [6, 6], 9));
            let crystals = (1.0 - smooth(0.0, 0.10, seam(u, v, 46, 41))) * smooth(0.45, 0.75, noise(u, v, [7, 7], 19));
            let bubbles = smooth(0.84, 0.96, noise(u, v, [90, 90], 10)) * smooth(0.55, 0.75, noise(u, v, [8, 8], 13));

            let mut rgb = mix([0.40, 0.43, 0.45], [0.53, 0.57, 0.59], cloud);
            rgb = mix(rgb, [0.66, 0.71, 0.74], curtain * 0.30 + crystals * 0.16);
            rgb = mix(rgb, [0.80, 0.85, 0.88], hair * 0.42 + bubbles * 0.45);
            rgb = mix(rgb, [0.86, 0.91, 0.94], long * 0.62);
            rgb = mix(rgb, [0.74, 0.79, 0.82], frost * 0.55);
            for c in rgb {
                albedo.push(((c + (grain - 0.5) * 0.03).clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            albedo.push(255);

            // Polished by the wind, dulled by frost.
            let rough = 0.13 + 0.10 * cloud + 0.46 * frost + 0.22 * long + 0.10 * hair + 0.05 * grain;
            roughness.extend_from_slice(&[255, (rough.clamp(0.08, 1.0) * 255.0).round() as u8, 0, 255]);

            // Metres: a slow swell, and the grain of the frost.
            let swell = noise(u, v, [5, 5], 23) * 0.022 + noise(u, v, [12, 12], 24) * 0.007;
            height.push(swell + frost * (0.003 + grain * 0.0035) - long * 0.004 - hair * 0.001);
        }
    }
    IceTexture { albedo, roughness, normal: bumps(&height, n, 8.0) }
}

/// Paint `side` pixels of blown snow that repeat: how thickly it lies in the alpha, ribbed
/// across the wind and ragged at its edges, and its normals.
pub(crate) fn paint_snow(side: u32) -> (Vec<u8>, Vec<u8>) {
    let n = side as usize;
    let mut colour = Vec::with_capacity(n * n * 4);
    let mut height = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            let bend = Vec2::new(noise(u, v, [5, 5], 61) - 0.5, noise(u, v, [5, 5], 62) - 0.5);
            let (wu, wv) = (u + bend.x * 0.12, v + bend.y * 0.12);
            let drift = noise(wu, wv, [2, 5], 63) * 0.5 + noise(wu, wv, [6, 15], 64) * 0.3 + noise(u, v, [38, 60], 65) * 0.2;
            let grain = noise(u, v, [190, 190], 66);
            let ribs = (TAU * (wv * 21.0 + noise(u, v, [4, 4], 67) * 2.0)).sin() * 0.5 + 0.5;
            let lies = smooth(0.30, 0.56, drift + (grain - 0.5) * 0.10);
            let shade = 0.93 + 0.05 * ribs * lies + 0.03 * (grain - 0.5);
            colour.extend([0.90, 0.93, 0.965].map(|c| (c * shade * 255.0_f32).round() as u8));
            colour.push((lies * 255.0).round() as u8);
            height.push(lies * (0.035 + 0.008 * ribs) + grain * 0.002);
        }
    }
    (colour, bumps(&height, n, SNOW_TILE_M))
}

/// The tangent-space normals of a height map (metres) that covers `size_m` and repeats.
fn bumps(height: &[f32], n: usize, size_m: f32) -> Vec<u8> {
    let pixel_m = size_m / n as f32;
    let mut normal = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let at = |dx: usize, dy: usize| height[(y + dy) % n * n + (x + dx) % n];
            let slope = |a: f32, b: f32| (a - b) / (2.0 * pixel_m);
            let up = Vec3::new(slope(at(n - 1, 0), at(1, 0)), slope(at(0, n - 1), at(0, 1)), 1.0).normalize();
            normal.extend(up.to_array().map(|c| ((c * 0.5 + 0.5) * 255.0).round() as u8));
            normal.push(255);
        }
    }
    normal
}

fn tile_image(images: &mut Assets<Image>, data: Vec<u8>, format: TextureFormat, mode: MipMode) -> Handle<Image> {
    let size = Extent3d { width: ICE_TEXTURE_PX, height: ICE_TEXTURE_PX, depth_or_array_layers: 1 };
    let mut image = Image::new(size, TextureDimension::D2, data, format, RenderAssetUsages::RENDER_WORLD);
    attach_mip_chain(&mut image, mode);
    image.sampler = repeating_sampler();
    images.add(image)
}

fn tile_normals(images: &mut Assets<Image>, normal: Vec<u8>) -> Handle<Image> {
    let mut image = normal_image_rg8(ICE_TEXTURE_PX, ICE_TEXTURE_PX, normal);
    image.sampler = repeating_sampler();
    images.add(image)
}

/// The tile's three images: colour, roughness and normals.
pub(crate) fn ice_images(images: &mut Assets<Image>) -> [Handle<Image>; 3] {
    let IceTexture { albedo, roughness, normal } = paint_ice(ICE_TEXTURE_PX);
    [
        tile_image(images, albedo, TextureFormat::Rgba8UnormSrgb, MipMode::Color),
        tile_image(images, roughness, TextureFormat::Rgba8Unorm, MipMode::Linear),
        tile_normals(images, normal),
    ]
}

/// The snow on the ice (`terrain::build_ice_snow_mesh`): matt, blended by its own thickness and
/// by how much of it the place has.
pub(crate) fn ice_snow_material(images: &mut Assets<Image>) -> StandardMaterial {
    let (colour, normal) = paint_snow(ICE_TEXTURE_PX);
    StandardMaterial {
        base_color_texture: Some(tile_image(images, colour, TextureFormat::Rgba8UnormSrgb, MipMode::Color)),
        normal_map_texture: Some(tile_normals(images, normal)),
        perceptual_roughness: 0.94,
        reflectance: 0.25,
        alpha_mode: AlphaMode::Blend,
        // Before everything else that is blended over the ground: tracks go on top of it.
        depth_bias: -1.0,
        ..default()
    }
}

// ---------------------------------------------------------------------------------------
// Damaged ice
// ---------------------------------------------------------------------------------------

/// Linear colour of a fracture vein: the dark water showing through, blue-grey.
pub(crate) const VEIN: [f32; 4] = [0.006, 0.012, 0.016, 1.0];
/// The bruised ice along a vein: a little paler than the clear ice, so the vein reads on it.
const VEIN_EDGE: [f32; 4] = [0.070, 0.105, 0.125, 1.0];
/// Fresh broken ice round a hole: its lip, and its thickness going down into the water.
const LIP: [f32; 4] = [0.46, 0.56, 0.61, 1.0];
const WALL_TOP: [f32; 4] = [0.20, 0.33, 0.38, 1.0];
const WALL_FOOT: [f32; 4] = [0.02, 0.05, 0.065, 1.0];
/// Veins lie this far over the sheet, clear of its own surface.
const VEIN_LIFT_M: f32 = 0.012;
/// How far the ice still reaches into the cell of a hole, least and most.
const LIP_M: [f32; 2] = [0.06, 0.42];
/// Points along one side of a hole.
const LIP_POINTS: usize = 7;

/// The fractures of a sheet: a flat mesh over its cracked cells and round its holes.
#[derive(Default)]
struct Fractures {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Fractures {
    fn quad(&mut self, corners: [Vec3; 4], normal: Vec3, colors: [[f32; 4]; 4]) {
        let first = self.positions.len() as u32;
        self.positions.extend(corners.map(|corner| corner.to_array()));
        self.normals.extend([normal.to_array(); 4]);
        self.colors.extend(colors);
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
    }

    /// One straight piece of a vein: a dark line inside a bruised one, `width` across.
    fn vein(&mut self, from: Vec3, to: Vec3, width: [f32; 2]) {
        let along = (to - from).normalize_or_zero();
        let side = Vec3::new(along.z, 0.0, -along.x);
        for (spread, lift, color) in [(2.2, 0.0, VEIN_EDGE), (1.0, 0.004, VEIN)] {
            let (a, b) = (side * (width[0] * spread * 0.5), side * (width[1] * spread * 0.5));
            let up = Vec3::Y * lift;
            self.quad([from - a + up, from + a + up, to + b + up, to - b + up], Vec3::Y, [color; 4]);
        }
    }

    /// A vein that wanders from `from` to `to`.
    fn crack(&mut self, from: Vec3, to: Vec3, width: [f32; 2], salt: u32) {
        const PIECES: usize = 7;
        let side = (to - from).cross(Vec3::Y);
        let r = |i: usize, way: u32| hash(i as i32, salt as i32, 41 + way) * 2.0 - 1.0;
        // One slow bow, and a jag at every piece; it pinches and opens as it goes.
        let bow = r(PIECES + 1, 0) * 0.13;
        let at = |i: usize| {
            let t = i as f32 / PIECES as f32;
            let ends = i == 0 || i == PIECES;
            let stray = if ends { 0.0 } else { bow * (t * (1.0 - t) * 4.0) + r(i, 0) * 0.055 };
            let pinch = if ends { 1.0 } else { 1.0 + r(i, 1) * 0.45 };
            (from.lerp(to, t) + side * stray, (width[0] + (width[1] - width[0]) * t) * pinch)
        };
        for i in 0..PIECES {
            let ((a, wa), (b, wb)) = (at(i), at(i + 1));
            self.vein(a, b, [wa, wb]);
        }
    }
}

/// The veins of every cracked cell and the broken rim of every hole. Cracks meet across the
/// sides of neighbouring cells; a hole has a rim only where ice is left beside it. `worn` is
/// how far gone a cracked cell is ([`crate::terrain::ice_wear`]): first a few thin lines run
/// out from the blow, then they open and splinter, then a ring breaks loose.
pub(crate) fn build_ice_fracture_mesh(
    layout: &IceSheetLayout,
    look: impl Fn(usize) -> IceCellLook,
    worn: impl Fn(usize) -> u8,
) -> Mesh {
    let mut out = Fractures::default();
    let size = layout.cell_m;
    for index in (0..layout.plane.len()).filter(|&i| layout.is_drawn(i)) {
        let state = look(index);
        let Some(surface) = layout.surface_y(index).filter(|_| state != IceCellLook::Solid) else {
            continue;
        };
        let (col, row) = ((index % layout.cols) as i32, (index / layout.cols) as i32);
        let corner = Vec3::new(layout.origin_x + col as f32 * size, surface, layout.origin_z + row as f32 * size);
        // Its sides: the neighbour over each, where the side starts and which way it runs, and
        // the way into the cell.
        let sides = [
            ([col, row - 1], Vec3::ZERO, Vec3::X, Vec3::Z),
            ([col, row + 1], Vec3::Z * size, Vec3::X, Vec3::NEG_Z),
            ([col - 1, row], Vec3::ZERO, Vec3::Z, Vec3::X),
            ([col + 1, row], Vec3::X * size, Vec3::Z, Vec3::NEG_X),
        ];
        // A side is numbered the same from both of its cells, so what crosses it meets.
        let numbered = |k: usize| match k {
            0 => (col, row, 0),
            1 => (col, row + 1, 0),
            2 => (col, row, 1),
            _ => (col + 1, row, 1),
        };
        if state == IceCellLook::Cracked {
            let lift = Vec3::Y * VEIN_LIFT_M;
            let r = |salt| hash(col, row, salt);
            let wear = worn(index);
            let open = [0.55, 0.85, 1.2][usize::from(wear.min(2))];
            let middle = corner + lift + Vec3::new(0.3 + 0.4 * r(51), 0.0, 0.3 + 0.4 * r(52)) * size;
            let mut stops = [Vec3::ZERO; 4];
            for (k, (_, start, along, _)) in sides.into_iter().enumerate() {
                let (sx, sy, way) = numbered(k);
                let t = 0.2 + 0.6 * hash(sx, sy, 60 + way);
                let edge = corner + lift + start + along * (t * size);
                let salt = (hash(col, row, 70 + k as u32) * 1.0e4) as u32;
                // Both cells of a side open alike there, so the line does not step.
                out.crack(middle, edge, [0.070 * open, 0.028], salt);
                stops[k] = middle.lerp(edge, 0.45 + 0.25 * r(80 + k as u32));
            }
            // The ring round the blow that cracked it, and splinters off into the corners.
            for (k, (a, b)) in [(0, 3), (3, 1), (1, 2), (2, 0)].into_iter().enumerate() {
                // Never the whole ring until it is about to go.
                let ring = wear >= 2 || (wear == 1 && r(110 + k as u32) < 0.5);
                if ring {
                    out.crack(stops[a], stops[b], [0.040 * open, 0.024], k as u32 * 17 + (r(90) * 1.0e4) as u32);
                }
                if wear == 0 {
                    continue;
                }
                let outward = ((stops[a] + stops[b]) * 0.5 - middle).normalize_or_zero();
                let tip = (stops[a] + stops[b]) * 0.5 + outward * (0.25 + 0.3 * r(95 + k as u32));
                let inside = corner + lift + Vec3::new(size, 0.0, size);
                out.crack((stops[a] + stops[b]) * 0.5, tip.clamp(corner + lift, inside), [0.035, 0.008], k as u32 + 7);
            }
            continue;
        }
        for (k, ([ncol, nrow], start, along, inward)) in sides.into_iter().enumerate() {
            let inside = ncol >= 0 && nrow >= 0 && ncol < layout.cols as i32 && nrow < layout.rows as i32;
            let beside = inside.then(|| layout.index(ncol as usize, nrow as usize));
            if beside.is_some_and(|i| layout.is_drawn(i) && look(i) == IceCellLook::Hole) {
                continue;
            }
            let rim = |i: usize| {
                let t = i as f32 / (LIP_POINTS - 1) as f32;
                let reach = LIP_M[0] + (LIP_M[1] - LIP_M[0]) * hash(col * 4 + k as i32, row * 16 + i as i32, 100);
                let edge = corner + start + along * (t * size);
                (edge, edge + inward * reach)
            };
            let down = Vec3::NEG_Y * ICE_HOLE_DROP_M;
            for i in 0..LIP_POINTS - 1 {
                let ((edge_a, lip_a), (edge_b, lip_b)) = (rim(i), rim(i + 1));
                out.quad([edge_a, lip_a, lip_b, edge_b], Vec3::Y, [LIP; 4]);
                let foot = [WALL_TOP, WALL_FOOT, WALL_FOOT, WALL_TOP];
                out.quad([lip_a, lip_a + down, lip_b + down, lip_b], inward, foot);
            }
        }
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, out.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, out.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, out.colors)
        .with_inserted_indices(Indices::U32(out.indices))
}

/// Wet broken ice, drawn from both sides: its faces turn every way.
pub(crate) fn ice_fracture_material() -> StandardMaterial {
    StandardMaterial {
        perceptual_roughness: 0.35,
        reflectance: 0.5,
        cull_mode: None::<Face>,
        ..default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::mesh::VertexAttributeValues;
    use poz2_sim::SquadRole;

    /// Pixels of the tile, as (red, green, blue) shares.
    fn colors(tile: &IceTexture) -> Vec<[f32; 3]> {
        tile.albedo.as_chunks::<4>().0.iter().map(|p| [0, 1, 2].map(|k| f32::from(p[k]) / 255.0)).collect()
    }

    #[test]
    fn the_ice_tile_is_clear_ice_with_fine_fractures() {
        let side = 256usize;
        let tile = paint_ice(side as u32);
        for map in [&tile.albedo, &tile.roughness, &tile.normal] {
            assert_eq!(map.len(), side * side * 4);
        }
        let pixels = colors(&tile);
        let share = |is: &dyn Fn(&[f32; 3]) -> bool| pixels.iter().filter(|p| is(p)).count() as f32 / pixels.len() as f32;
        let clear = share(&|p| p[0] < 0.56);
        let fracture = share(&|p| p[0] > 0.70);
        assert!((0.4..0.95).contains(&clear), "clear ice on {clear}");
        assert!((0.001..0.10).contains(&fracture), "fine lines, not bands: {fracture}");
        assert_eq!(share(&|p| p[0] > 0.93), 0.0, "no snow in the ice itself");
        assert!(pixels.iter().all(|p| p[2] >= p[0] - 0.02), "ice is never warm");
        // Frost is matt, polished ice mirrors, and the normals are not flat.
        let rough: Vec<u8> = tile.roughness.iter().skip(1).step_by(4).copied().collect();
        assert!(*rough.iter().max().unwrap() > 140 && *rough.iter().min().unwrap() < 55);
        assert!(tile.roughness.iter().skip(2).step_by(4).all(|&metal| metal == 0));
        let leaning = tile.normal.as_chunks::<4>().0.iter().filter(|p| p[0].abs_diff(128) > 1 || p[1].abs_diff(128) > 1);
        assert!(leaning.count() * 10 > side * side, "bumps");
        assert_eq!(paint_ice(32).albedo, paint_ice(32).albedo, "the same on every machine");
    }

    #[test]
    fn the_ice_tile_repeats_without_a_seam() {
        let side = 128usize;
        let pixels = colors(&paint_ice(side as u32));
        let step = |a: usize, b: usize| (pixels[a][0] - pixels[b][0]).abs();
        let mean = |steps: Vec<f32>| steps.iter().sum::<f32>() / steps.len() as f32;
        let inner = mean((0..side * (side - 1)).map(|i| step(i, i + side)).collect());
        let rows = mean((0..side).map(|x| step(x, (side - 1) * side + x)).collect());
        let columns = mean((0..side).map(|y| step(y * side, y * side + side - 1)).collect());
        assert!(rows < inner * 2.5 && columns < inner * 2.5, "{rows} {columns} against {inner}");
    }

    #[test]
    fn the_snow_lies_in_drifts_with_bare_ice_between() {
        let (colour, normal) = paint_snow(128);
        assert_eq!((colour.len(), normal.len()), (128 * 128 * 4, 128 * 128 * 4));
        let share = |is: &dyn Fn(u8) -> bool| {
            colour.iter().skip(3).step_by(4).filter(|&&a| is(a)).count() as f32 / (128.0 * 128.0)
        };
        let (thick, bare) = (share(&|a| a > 220), share(&|a| a < 20));
        assert!(thick > 0.2 && bare > 0.01 && thick + bare < 0.95, "{thick} thick, {bare} bare");
    }

    fn pond(cells: usize) -> IceSheetLayout {
        IceSheetLayout {
            origin_x: 0.0,
            origin_z: 0.0,
            cell_m: ICE_CELL_M,
            cols: cells,
            rows: cells,
            plane: vec![1.0; cells * cells],
            depth: vec![2.0; cells * cells],
            draw_half_x: 1.0e3,
            draw_half_z: 1.0e3,
        }
    }

    fn vertices(mesh: &Mesh) -> (Vec<[f32; 3]>, Vec<[f32; 4]>) {
        let Some(VertexAttributeValues::Float32x3(at)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) else { panic!() };
        (at.clone(), colors.clone())
    }

    #[test]
    fn cracked_cells_carry_dark_veins_and_solid_ice_none() {
        let layout = pond(3);
        assert_eq!(build_ice_fracture_mesh(&layout, |_| IceCellLook::Solid, |_| 0).count_vertices(), 0);
        let mesh = build_ice_fracture_mesh(&layout, |i| if i == 4 { IceCellLook::Cracked } else { IceCellLook::Solid }, |_| 2);
        let (at, colors) = vertices(&mesh);
        let veins = |wear: u8| build_ice_fracture_mesh(&layout, |_| IceCellLook::Cracked, |_| wear).count_vertices();
        assert!(veins(0) > 0 && veins(0) < veins(1) && veins(1) < veins(2), "it breaks up step by step");
        assert!(colors.contains(&VEIN));
        assert!(VEIN[2] > VEIN[0] && VEIN[2] < 0.15, "dark blue-grey");
        let surface = 1.0 + ICE_SURFACE_LIFT_M;
        for [x, y, z] in at {
            assert!(y > surface && y < surface + 0.03, "on the ice, not in it: {y}");
            assert!((1.8..=4.2).contains(&x) && (1.8..=4.2).contains(&z), "in its own cell: {x} {z}");
        }
    }

    #[test]
    fn a_hole_has_a_rim_against_the_ice_and_none_against_another_hole() {
        let layout = pond(4);
        let rim = |holes: &[usize]| {
            build_ice_fracture_mesh(&layout, |i| if holes.contains(&i) { IceCellLook::Hole } else { IceCellLook::Solid }, |_| 0)
        };
        let one = rim(&[5]);
        let side = one.count_vertices() / 4;
        assert!(side > 0);
        assert_eq!(rim(&[5, 6]).count_vertices(), side * 6, "eight sides less the two between them");
        let (at, _) = vertices(&one);
        let surface = 1.0 + ICE_SURFACE_LIFT_M;
        let (low, high) = at.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p[1]), h.max(p[1])));
        assert!((high - surface).abs() < 1e-5 && (low - (surface - ICE_HOLE_DROP_M)).abs() < 1e-5);
        assert!(at.iter().all(|p| (2.0..=4.0).contains(&p[0]) && (2.0..=4.0).contains(&p[2])));
    }

    /// A tank, a soldier or a wreck on ice stands on it, wherever its bed lies.
    #[test]
    fn everything_stands_on_the_ice_and_not_on_the_river_bed() {
        let mut map = crate::fog::tests::flat_map();
        map.vfs_base = "test/ice_surface_river".into();
        map.set_water_marks(vec![poz2_map::WaterMark { x: 0.0, y: 1.4, z: 0.0 }]);
        let setup = poz2_sim::MatchSetup {
            seed: 5,
            players: vec![(0, poz2_sim::Faction::Soviet), (1, poz2_sim::Faction::Wehrmacht)],
        };
        let mut world = SimWorld::from_map_with_setup(map, poz2_sim::ArmyStatsDb::defaults(), &setup);
        let bed = world.height_at(1.0, 1.0);
        world.set_ice_grid(None);
        assert_eq!(world.surface_at(1.0, 1.0), bed, "no ice, no change");
        let mut ice = world.blank_ice_grid();
        ice.freeze_rect(-12.0, -12.0, 12.0, 12.0);
        world.set_ice_grid(Some(ice));
        let surface = 1.4 + ICE_SURFACE_LIFT_M;
        assert!(surface > bed);
        assert_eq!(world.surface_at(1.0, 1.0), surface);
        assert_eq!(world.dug_surface_at(1.0, 1.0, -1.0), surface, "a shell hole in the bed is under the ice");
        assert_eq!(world.dug_surface_at(60.0, 60.0, -1.0), world.height_at(60.0, 60.0) - 1.0);
        let cell = |w: &SimWorld| {
            let ice = w.ice.as_ref().unwrap();
            let (cx, cz) = ice.cell_at_world(1.0, 1.0).unwrap();
            cz * ice.width + cx
        };
        let i = cell(&world);
        world.ice.as_mut().unwrap().cells[i] = IceCellState::CrackedIce;
        assert_eq!(world.surface_at(1.0, 1.0), surface, "cracked ice still carries");
        world.ice.as_mut().unwrap().cells[i] = IceCellState::OpenWater;
        assert_eq!(world.surface_at(1.0, 1.0), bed, "and open water does not");
        assert_eq!(world.surface_at(60.0, 60.0), world.height_at(60.0, 60.0), "nor does land");
    }

    /// The river's plane in [`frozen_river`].
    const RIVER_Y: f32 = 1.4;

    /// Flat ground under 1.4 m of water, frozen from bank to bank, and one squad of `role` on it.
    fn frozen_river(role: SquadRole) -> crate::soldier_film_tests::Stage {
        let mut map = crate::fog::tests::flat_map();
        map.vfs_base = "test/ice_crossing".into();
        map.heightfield = poz2_map::Heightfield {
            width: 257,
            height: 257,
            cell_size: 1.0,
            heights: vec![0.0; 257 * 257],
            min_height: 0.0,
            max_height: 0.0,
        };
        map.set_water_marks(vec![poz2_map::WaterMark { x: 0.0, y: RIVER_Y, z: 0.0 }]);
        let setup = poz2_sim::MatchSetup {
            seed: 9,
            players: vec![(0, poz2_sim::Faction::Soviet), (1, poz2_sim::Faction::Wehrmacht)],
        };
        let mut world = SimWorld::from_map_with_setup(map, poz2_sim::ArmyStatsDb::defaults(), &setup);
        let mut ice = world.blank_ice_grid();
        ice.freeze_rect(-60.0, -40.0, 60.0, 40.0);
        world.set_ice_grid(Some(ice));
        world.squads.clear();
        let id = world.spawn_squad(0, role).unwrap();
        let squad = world.squads.get_mut(&id).unwrap();
        (squad.x, squad.z) = (0.0, 0.0);
        crate::soldier_film_tests::Stage::new(world, id)
    }

    /// The lowest any man of the squad is drawn at.
    fn lowest_man(stage: &mut crate::soldier_film_tests::Stage) -> f32 {
        let world = &mut stage.world;
        let root = world.query::<(&crate::SquadVisual, &Transform)>().single(world).1.translation.y;
        world
            .query::<(&crate::SquadMemberVisual, &Transform)>()
            .iter(world)
            .map(|(_, at)| root + at.translation.y)
            .fold(f32::MAX, f32::min)
    }

    #[test]
    fn a_retreating_squad_runs_over_the_ice() {
        let mut stage = frozen_river(SquadRole::LineInfantry);
        stage.roll(0.5, 30.0);
        let (squad_id, surface) = (stage.id, RIVER_Y + ICE_SURFACE_LIFT_M);
        let start = stage.sim().world.squads[&squad_id].x;
        stage.order(poz2_sim::SimCommand::Retreat { squad_id });
        for _ in 0..90 {
            stage.frame(1.0 / 30.0);
            let low = lowest_man(&mut stage);
            assert!(low > surface - 1.0e-3, "a man {} m under the ice", surface - low);
        }
        let squad = &stage.sim().world.squads[&squad_id];
        assert!(squad.retreating && (squad.x - start).abs() > 5.0, "it ran: {}", squad.x - start);
        assert!(squad.x.abs() < 58.0, "and is still on the river");
    }

    #[test]
    fn a_gun_without_its_crew_stays_on_the_ice() {
        let mut stage = frozen_river(SquadRole::AtGun);
        stage.roll(0.5, 30.0);
        let id = stage.id;
        {
            let mut sim = stage.sim();
            let gun = &sim.world.squads[&id];
            let lost = poz2_sim::DroppedWeapon {
                id: 1,
                role: gun.role,
                faction: poz2_sim::Faction::Soviet,
                x: gun.x,
                z: gun.z,
                hp: 100.0,
                max_hp: 100.0,
                yaw: 0.0,
                display_name: String::new(),
                weapon: None,
                retail_squad: String::new(),
            };
            sim.world.squads.remove(&id);
            sim.world.dropped_weapons.push(lost);
        }
        let (x, z) = (stage.sim().world.dropped_weapons[0].x, stage.sim().world.dropped_weapons[0].z);
        let world = &mut stage.world;
        let bed = world.resource::<crate::SimResource>().world.height_at(x, z);
        let lies = |world: &mut World, visual: crate::DroppedWeaponVisual| {
            world.spawn((Transform::from_xyz(x, bed, z), visual)).id()
        };
        let gun = lies(world, crate::DroppedWeaponVisual { drop_id: 1 });
        let mut draw = Schedule::default();
        draw.add_systems(crate::air_drops::seat_lost_weapons);
        let surface = RIVER_Y + ICE_SURFACE_LIFT_M;
        let height = |world: &World| world.get::<Transform>(gun).unwrap().translation.y;
        draw.run(world);
        assert!((height(world) - surface).abs() < 1.0e-4, "the gun is {} m under the ice", surface - height(world));
        // A shell that dug up the bed under the ice takes nothing away from under it.
        let grid = crate::terrain::TerrainMeshGrid { x0: -128.0, z0: -128.0, dx: 128.0, dz: 128.0, verts_x: 3, verts_z: 3 };
        world.insert_resource(crate::TerrainCraterDeform {
            crater_grid: Some(grid),
            crater_drop: vec![-1.5; 9],
            ..default()
        });
        draw.run(world);
        assert!((height(world) - surface).abs() < 1.0e-4);
        // Where the ice broke it goes down.
        let mut sim = world.resource_mut::<crate::SimResource>();
        sim.world.ice.as_mut().unwrap().cells.fill(IceCellState::OpenWater);
        draw.run(world);
        assert!(height(world) < bed, "into the hole in the bed");
    }

    /// Cells the sim left unfrozen under a sheet that is drawn (deep water beside something no
    /// one can walk through) carry what is drawn there too.
    #[test]
    fn the_sheet_carries_over_cells_no_one_can_walk() {
        let mut stage = frozen_river(SquadRole::LineInfantry);
        let mut sim = stage.sim();
        let ice = sim.world.ice.as_mut().unwrap();
        for z in -5..5 {
            for x in -5..5 {
                let (cx, cz) = ice.cell_at_world(x as f32 * 2.0 + 1.0, z as f32 * 2.0 + 1.0).unwrap();
                let i = cz * ice.width + cx;
                ice.cells[i] = IceCellState::Land;
            }
        }
        assert_eq!(sim.world.surface_at(0.5, 0.5), RIVER_Y + ICE_SURFACE_LIFT_M);
    }
}
