//! What a frozen river looks like and how high it is: the frosted, wind-swept and cracked
//! texture of the ice sheet ([`crate::terrain::ice_sheet_material`]), the fracture veins and
//! broken rims of damaged ice, and the height units, vehicles and wrecks stand at on it.
//! Everything here is made in code; no file is read.

use std::f32::consts::TAU;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_resource::{Extent3d, Face, TextureDimension, TextureFormat};
use poz2_sim::{IceCellState, SimWorld};

use crate::props::{MipMode, attach_mip_chain, normal_image_rg8, repeating_sampler};
use crate::terrain::{ICE_CELL_M, ICE_HOLE_DROP_M, ICE_SURFACE_LIFT_M, IceCellLook, IceSheetLayout};

// ---------------------------------------------------------------------------------------
// Standing on the ice
// ---------------------------------------------------------------------------------------

/// How far beyond the sim's ice the drawn sheet still runs over a shallow shore.
const SHORE_M: [f32; 2] = [ICE_CELL_M, 2.0 * ICE_CELL_M];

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
        IceCellState::Land => SHORE_M.iter().any(|&reach| {
            (0..8).any(|i| {
                let (dz, dx) = (i as f32 * TAU / 8.0).sin_cos();
                carries(x + dx * reach, z + dz * reach)
            })
        }),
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

/// Pixels along the side of the ice texture. It covers 8 m, so a pixel is 1.6 cm.
pub(crate) const ICE_TEXTURE_PX: u32 = 512;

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

/// Paint the tile, `side` pixels each way: bare blue ice with bubbles and pale cracks in it,
/// frost over that, and drifts of snow that lie over everything and stand a little proud.
pub(crate) fn paint_ice(side: u32) -> IceTexture {
    let n = side as usize;
    let mut albedo = Vec::with_capacity(n * n * 4);
    let mut roughness = Vec::with_capacity(n * n * 4);
    let mut height = Vec::with_capacity(n * n);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            // The wind bends the plates' seams and the drifts' edges.
            let bend = Vec2::new(noise(u, v, [6, 6], 11) - 0.5, noise(u, v, [6, 6], 12) - 0.5);
            let (wu, wv) = (u + bend.x * 0.09, v + bend.y * 0.09);
            let frost = noise(u, v, [9, 9], 1) * 0.5 + noise(u, v, [23, 23], 2) * 0.3 + noise(u, v, [61, 61], 3) * 0.2;
            let grain = noise(u, v, [170, 170], 4);
            // Drifts run long across the wind, ribbed by it.
            let drift = noise(wu, wv, [2, 5], 5) * 0.6 + noise(wu, wv, [5, 13], 6) * 0.4;
            let snow = smooth(0.50, 0.68, drift + (frost - 0.5) * 0.25);
            let ribs = (TAU * (wv * 26.0 + noise(u, v, [4, 4], 7) * 2.0)).sin() * 0.5 + 0.5;

            // Long pressure cracks between plates, hairlines inside them.
            let wide = 0.35 + 0.65 * noise(u, v, [7, 7], 8);
            let main = 1.0 - smooth(0.0, 0.030 * wide + 0.008, seam(wu, wv, 4, 21));
            let halo = 1.0 - smooth(0.0, 0.16, seam(wu, wv, 4, 21));
            let present = smooth(0.35, 0.6, noise(u, v, [5, 5], 9));
            let hair = (1.0 - smooth(0.0, 0.045, seam(wu, wv, 11, 31))) * present;
            let bubbles = smooth(0.80, 0.95, noise(u, v, [90, 90], 10)) * smooth(0.5, 0.7, noise(u, v, [8, 8], 13));

            let mut rgb = mix([0.60, 0.74, 0.83], [0.82, 0.90, 0.95], frost);
            rgb = mix(rgb, [0.86, 0.93, 0.97], halo * 0.35 + bubbles * 0.5);
            rgb = mix(rgb, [0.93, 0.97, 1.0], hair * 0.6);
            // A crack is pale along its lips and dark down its middle.
            rgb = mix(rgb, [0.33, 0.47, 0.57], main * 0.8);
            let snow_shade = 0.95 + 0.05 * ribs * (0.5 + 0.5 * grain);
            rgb = mix(rgb, [0.97, 0.985, 1.0].map(|c| c * snow_shade), snow * 0.94);
            for c in rgb {
                albedo.push(((c + (grain - 0.5) * 0.02).clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            albedo.push(255);

            let ice_rough = 0.16 + 0.34 * frost + 0.35 * hair + 0.4 * main;
            let rough = ice_rough + (0.92 - ice_rough) * snow;
            roughness.extend_from_slice(&[255, (rough.clamp(0.08, 1.0) * 255.0).round() as u8, 0, 255]);

            // Metres above the bare ice.
            height.push(snow * (0.030 + 0.006 * ribs) + frost * 0.004 + grain * 0.0012 - main * 0.012 - hair * 0.003);
        }
    }
    let pixel_m = 8.0 / n as f32;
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
    IceTexture { albedo, roughness, normal }
}

/// The tile's three images: colour, roughness and normals.
pub(crate) fn ice_images(images: &mut Assets<Image>) -> [Handle<Image>; 3] {
    let IceTexture { albedo, roughness, normal } = paint_ice(ICE_TEXTURE_PX);
    let tile = |data: Vec<u8>, format: TextureFormat, mode: MipMode| {
        let size = Extent3d { width: ICE_TEXTURE_PX, height: ICE_TEXTURE_PX, depth_or_array_layers: 1 };
        let mut image = Image::new(size, TextureDimension::D2, data, format, RenderAssetUsages::RENDER_WORLD);
        attach_mip_chain(&mut image, mode);
        image.sampler = repeating_sampler();
        image
    };
    let mut bumps = normal_image_rg8(ICE_TEXTURE_PX, ICE_TEXTURE_PX, normal);
    bumps.sampler = repeating_sampler();
    [
        images.add(tile(albedo, TextureFormat::Rgba8UnormSrgb, MipMode::Color)),
        images.add(tile(roughness, TextureFormat::Rgba8Unorm, MipMode::Linear)),
        images.add(bumps),
    ]
}

// ---------------------------------------------------------------------------------------
// Damaged ice
// ---------------------------------------------------------------------------------------

/// Linear colour of a fracture vein: the dark water showing through, blue-grey.
pub(crate) const VEIN: [f32; 4] = [0.035, 0.062, 0.085, 1.0];
/// The bruised ice along a vein.
const VEIN_EDGE: [f32; 4] = [0.20, 0.29, 0.36, 1.0];
/// Fresh broken ice round a hole: its lip, and its thickness going down into the water.
const LIP: [f32; 4] = [0.82, 0.91, 0.96, 1.0];
const WALL_TOP: [f32; 4] = [0.36, 0.56, 0.66, 1.0];
const WALL_FOOT: [f32; 4] = [0.05, 0.13, 0.18, 1.0];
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
        for (spread, lift, color) in [(2.6, 0.0, VEIN_EDGE), (1.0, 0.004, VEIN)] {
            let (a, b) = (side * (width[0] * spread * 0.5), side * (width[1] * spread * 0.5));
            let up = Vec3::Y * lift;
            self.quad([from - a + up, from + a + up, to + b + up, to - b + up], Vec3::Y, [color; 4]);
        }
    }

    /// A vein that wanders from `from` to `to`.
    fn crack(&mut self, from: Vec3, to: Vec3, width: [f32; 2], salt: u32) {
        const PIECES: usize = 4;
        let side = (to - from).cross(Vec3::Y) * 0.16;
        let at = |i: usize| {
            let t = i as f32 / PIECES as f32;
            let stray = if i == 0 || i == PIECES { 0.0 } else { hash(i as i32, salt as i32, 41) * 2.0 - 1.0 };
            (from.lerp(to, t) + side * stray, width[0] + (width[1] - width[0]) * t)
        };
        for i in 0..PIECES {
            let ((a, wa), (b, wb)) = (at(i), at(i + 1));
            self.vein(a, b, [wa, wb]);
        }
    }
}

/// The veins of every cracked cell and the broken rim of every hole. Cracks meet across the
/// sides of neighbouring cells; a hole has a rim only where ice is left beside it.
pub(crate) fn build_ice_fracture_mesh(layout: &IceSheetLayout, look: impl Fn(usize) -> IceCellLook) -> Mesh {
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
            let middle = corner + lift + Vec3::new(0.3 + 0.4 * r(51), 0.0, 0.3 + 0.4 * r(52)) * size;
            let mut stops = [Vec3::ZERO; 4];
            for (k, (_, start, along, _)) in sides.into_iter().enumerate() {
                let (sx, sy, way) = numbered(k);
                let t = 0.2 + 0.6 * hash(sx, sy, 60 + way);
                let edge = corner + lift + start + along * (t * size);
                let salt = (hash(col, row, 70 + k as u32) * 1.0e4) as u32;
                out.crack(middle, edge, [0.075, 0.045], salt);
                stops[k] = middle.lerp(edge, 0.45 + 0.25 * r(80 + k as u32));
            }
            // The ring round the blow that cracked it, and splinters off into the corners.
            for (k, (a, b)) in [(0, 3), (3, 1), (1, 2), (2, 0)].into_iter().enumerate() {
                out.crack(stops[a], stops[b], [0.040, 0.030], k as u32 * 17 + (r(90) * 1.0e4) as u32);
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

    /// Pixels of the tile, as (red, green, blue) shares.
    fn colors(tile: &IceTexture) -> Vec<[f32; 3]> {
        tile.albedo.as_chunks::<4>().0.iter().map(|p| [0, 1, 2].map(|k| f32::from(p[k]) / 255.0)).collect()
    }

    #[test]
    fn the_ice_tile_has_snow_bare_ice_and_cracks() {
        let side = 128usize;
        let tile = paint_ice(side as u32);
        for map in [&tile.albedo, &tile.roughness, &tile.normal] {
            assert_eq!(map.len(), side * side * 4);
        }
        let pixels = colors(&tile);
        let share = |is: &dyn Fn(&[f32; 3]) -> bool| pixels.iter().filter(|p| is(p)).count() as f32 / pixels.len() as f32;
        let snow = share(&|p| p[0] > 0.9);
        let bare = share(&|p| p[0] < 0.82 && p[2] > p[0] + 0.06);
        let crack = share(&|p| p[0] < 0.55);
        assert!((0.15..0.75).contains(&snow), "snow on {snow}");
        assert!((0.12..0.8).contains(&bare), "blue ice on {bare}");
        assert!((0.002..0.12).contains(&crack), "cracks on {crack}");
        assert!(pixels.iter().all(|p| p[2] >= p[0] - 0.02), "ice is never warm");
        // Snow is matt, bare ice shines, and the normals are not flat.
        let rough: Vec<u8> = tile.roughness.iter().skip(1).step_by(4).copied().collect();
        assert!(*rough.iter().max().unwrap() > 220 && *rough.iter().min().unwrap() < 100);
        assert!(tile.roughness.iter().skip(2).step_by(4).all(|&metal| metal == 0));
        let leaning = tile.normal.as_chunks::<4>().0.iter().filter(|p| p[0].abs_diff(128) > 6 || p[1].abs_diff(128) > 6);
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
        assert_eq!(build_ice_fracture_mesh(&layout, |_| IceCellLook::Solid).count_vertices(), 0);
        let mesh = build_ice_fracture_mesh(&layout, |i| if i == 4 { IceCellLook::Cracked } else { IceCellLook::Solid });
        let (at, colors) = vertices(&mesh);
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
            build_ice_fracture_mesh(&layout, |i| if holes.contains(&i) { IceCellLook::Hole } else { IceCellLook::Solid })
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
}
