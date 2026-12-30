// The GPU path is additive. `main.rs` is intentionally not wired to it yet, so
// this binary crate would fail `-D warnings` on the unused public API.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
    MaterialPlugin,
};
use bevy::prelude::*;
use bevy::mesh::{Indices, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::asset::RenderAssetUsages;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, RenderPipelineDescriptor, ShaderType,
    SpecializedMeshPipelineError, TextureDimension, TextureFormat, TextureViewDescriptor,
    TextureViewDimension,
};
use bevy::shader::ShaderRef;
use poz2_art::{RgtPixelFormat, RgtTexture};
use poz2_map::{PaintedIce, RgbaImage, ScenarioMap, TerrainDecal, TerrainPaintLayer, TerrainSpline};
use poz2_vfs::{Vfs, normalize_vfs_path};

use crate::texture_pack::Sheet;
use crate::texture_upload::{TextureStore, make_each};

mod scenario_paint;
use scenario_paint::{ScenarioPaint, StripKey, strip_colour};

/// Coarse biome read from a TIPA layer name. Used when a map's `.rgt` tile is missing
/// or unusable, and to keep snow fields from being crushed by relief shading.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Biome {
    Grass,
    Autumn,
    Dirt,
    Mud,
    Road,
    Urban,
    Snow,
    SnowRoad,
    Sand,
    Rock,
    Water,
}

struct LoadedTile {
    layer_idx: usize,
    w: usize,
    h: usize,
    rgba: Vec<u8>,
    tile_meters_u: f32,
    tile_meters_v: f32,
    biome: Biome,
    /// Flat stand-in if a sample falls outside the decoded buffer.
    fallback: [f32; 3],
}

/// Bake all SGB `TIPA/LAYR` terrain paint layers and their real `.rgt` tile textures into
/// a crisp `size x size` (e.g. 2048x2048) high-res albedo texture over the playable area.
///
/// Missing or oddly pathed tiles (winter, urban, autumn, DLC) become a tiled biome pattern
/// instead of a flat pink or black square. Heightfield cavities and slopes are multiplied
/// in lightly so craters, ditches, and road cuts read, while snow-like pixels stay bright.
pub fn bake_terrain_splat_rgba(
    map: &ScenarioMap,
    vfs: &Vfs,
    minimap: Option<&RgbaImage>,
    size: usize,
) -> Option<RgbaImage> {
    if map.terrain_layers.is_empty() || size == 0 {
        return None;
    }

    let tile_index = build_tile_index(vfs);
    let mut tiles = Vec::with_capacity(map.terrain_layers.len());
    for (idx, layer) in map.terrain_layers.iter().enumerate() {
        let biome = biome_of(&layer.name);
        let (w, h, rgba) = load_tile_rgba(vfs, &tile_index, &layer.name, biome, idx as u32);
        tiles.push(LoadedTile {
            layer_idx: idx,
            w,
            h,
            rgba,
            tile_meters_u: (11.0 / layer.scale_u).clamp(3.0, 48.0),
            tile_meters_v: (11.0 / layer.scale_v).clamp(3.0, 48.0),
            biome,
            fallback: biome_rgb(biome),
        });
    }

    if tiles.is_empty() {
        return None;
    }

    let pw = map.info.playable_width.max(32.0);
    let ph = map.info.playable_height.max(32.0);
    let full_w = (map.heightfield.width.saturating_sub(1)) as f32 * map.heightfield.cell_size;
    let full_h = (map.heightfield.height.saturating_sub(1)) as f32 * map.heightfield.cell_size;
    let relief_step = map.heightfield.cell_size.max(0.5) * 2.0;

    let mut out = vec![0u8; size * size * 4];

    for py in 0..size {
        let vz = (py as f32 + 0.5) / size as f32;
        let wz = -ph * 0.5 + vz * ph;
        let mask_v = normalized_axis(wz, full_h);

        for px in 0..size {
            let ux = (px as f32 + 0.5) / size as f32;
            let wx = -pw * 0.5 + ux * pw;
            let mask_u = normalized_axis(wx, full_w);

            // Partition-of-unity splat blend: TIPA overlay weights sum with layer 0 to 1.0,
            // so base grass does not bleed through two-overlay transitions (dirt+mud, rock+dirt).
            let mut overlay_sum = 0.0f32;
            let mut weights = [0.0f32; MAX_TERRAIN_LAYERS];
            let count = tiles.len().min(MAX_TERRAIN_LAYERS);
            for ti in 1..count {
                let layer = &map.terrain_layers[tiles[ti].layer_idx];
                let w = crisp_weight(layer.sample_mask(mask_u, mask_v));
                weights[ti] = w;
                overlay_sum += w;
            }
            weights[0] = (1.0 - overlay_sum).max(0.0);
            let total_w = (weights[0] + overlay_sum).max(1e-4);

            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut top_biome = tiles[0].biome;
            let mut top_w = -1.0f32;

            for ti in 0..count {
                let weight = weights[ti];
                if weight <= 0.004 {
                    continue;
                }
                let tile = &tiles[ti];
                let (tr, tg, tb) = sample_tile(tile, wx, wz);
                r += tr * weight;
                g += tg * weight;
                b += tb * weight;
                if weight >= top_w {
                    top_biome = tile.biome;
                    top_w = weight;
                }
            }
            if top_w < 0.0 {
                r = tiles[0].fallback[0];
                g = tiles[0].fallback[1];
                b = tiles[0].fallback[2];
                top_w = 1.0;
            } else {
                r /= total_w;
                g /= total_w;
                b /= total_w;
                top_w /= total_w;
            }

            let snowish = snow_like(top_biome, top_w, r, g, b);

            // Minimap contributes low-frequency brightness only, so tile chroma
            // (cobble, mud, grass, snow) stays intact.
            if let Some(mm) = minimap
                && mm.width > 0 && mm.height > 0 {
                    let mx = ((ux * mm.width as f32) as usize).min(mm.width as usize - 1);
                    let my = ((vz * mm.height as f32) as usize).min(mm.height as usize - 1);
                    let mi = (my * mm.width as usize + mx) * 4;
                    if mi + 2 < mm.rgba.len() {
                        let mr = mm.rgba[mi] as f32;
                        let mg = mm.rgba[mi + 1] as f32;
                        let mb = mm.rgba[mi + 2] as f32;
                        let tile_l = luma(r, g, b);
                        let map_l = luma(mr, mg, mb);
                        let mix = if snowish { 0.03 } else { 0.065 };
                        if tile_l > 1.0 {
                            let target = tile_l * (1.0 - mix) + map_l * mix;
                            let scale = (target / tile_l).clamp(0.84, 1.16);
                            r *= scale;
                            g *= scale;
                            b *= scale;
                        }
                    }
                }

            let nse = value_noise(wx, wz);
            let macro_mul = if snowish {
                0.988 + 0.024 * nse
            } else {
                0.965 + 0.07 * nse
            };
            r *= macro_mul;
            g *= macro_mul;
            b *= macro_mul;

            let (cavity, slope_n) = sample_relief(map, wx, wz, relief_step);
            if !snowish && slope_n > 0.4 {
                let t = ((slope_n - 0.4) / 0.6).clamp(0.0, 1.0) * 0.16;
                r = r * (1.0 - t) + 96.0 * t;
                g = g * (1.0 - t) + 90.0 * t;
                b = b * (1.0 - t) + 82.0 * t;
            }

            let contrast = if snowish { 1.03 } else { 1.14 };
            r = lift_contrast(r, contrast);
            g = lift_contrast(g, contrast);
            b = lift_contrast(b, contrast);

            let mut relief = 1.0 - cavity * 0.10 - slope_n * 0.14;
            relief = relief.clamp(0.72, 1.06);
            if snowish {
                relief = 1.0 + (relief - 1.0) * 0.35;
                relief = relief.clamp(0.92, 1.03);
            }
            r *= relief;
            g *= relief;
            b *= relief;

            // Gritty CoH2 WWII Eastern Front color grading: desaturate bright lime greens & darken
            // earth tones so mud, craters, olive grass, and stone cobbles look grounded and realistic.
            let gray = luma(r, g, b);
            let sat = if snowish { 0.86 } else { 0.72 };
            let grade_mul = if snowish { 0.86 } else { 0.74 };
            r = (gray + (r - gray) * sat) * grade_mul * 1.02;
            g = (gray + (g - gray) * sat) * grade_mul * 0.96;
            b = (gray + (b - gray) * sat) * grade_mul * 0.92;

            let dst = (py * size + px) * 4;
            out[dst] = r.clamp(0.0, 255.0) as u8;
            out[dst + 1] = g.clamp(0.0, 255.0) as u8;
            out[dst + 2] = b.clamp(0.0, 255.0) as u8;
            out[dst + 3] = 255;
        }
    }

    Some(RgbaImage {
        width: size as u32,
        height: size as u32,
        rgba: out,
    })
}

/// Build a 3D Bevy terrain mesh from the scenario's `.sgb` heightfield.
///
/// One vertex sits on every `HFLD` sample (1 m on retail maps) across the whole
/// heightfield, not only the playable rectangle. Retail authored props, walls
/// and roads against those exact samples (median `|entity.y - HFLD|` is 0.000 m
/// on Langres, Vilshanka, Faymonville, Minsk Pocket, Kholodnaya Ferma and Hill
/// 331), so a coarser or offset grid cuts trenches and floats fences. The ring
/// outside the playable area carries the surrounding hills that frame the map;
/// it is shaded a little darker, as retail does.
///
/// Vertex colors carry concavity and slope shade so ditches and craters read.
/// Flat ground stays near white so the splat is not washed out.
pub fn build_terrain_mesh(map: &ScenarioMap, has_texture: bool) -> Mesh {
    let pw = map.info.playable_width.max(32.0);
    let ph = map.info.playable_height.max(32.0);
    let hf = &map.heightfield;
    let cell = if hf.cell_size.is_finite() && hf.cell_size > 0.0 {
        hf.cell_size
    } else {
        1.0
    };
    let (grid_w, grid_h) = (hf.width.max(2), hf.height.max(2));
    let stride = terrain_mesh_stride(grid_w, grid_h);
    let xs = terrain_grid_indices(grid_w, stride);
    let zs = terrain_grid_indices(grid_h, stride);
    let verts_x = xs.len();
    let verts_z = zs.len();
    let total_verts = verts_x * verts_z;
    let half_w = (grid_w - 1) as f32 * cell * 0.5;
    let half_h = (grid_h - 1) as f32 * cell * 0.5;

    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(total_verts);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(total_verts);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(total_verts);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(total_verts);

    let min_h = hf.min_height;
    let span_h = (hf.max_height - min_h).max(0.1);
    let winter = map_looks_winter(map);
    let biome = dominant_biome(map);
    let heights_ok = hf.heights.len() >= hf.width * hf.height && hf.width >= 2 && hf.height >= 2;
    // Milestone 51b: hedges, trees and road verges sit in dark, trampled earth instead of on
    // clean lawn; walls and buildings shade the ground at their foot (M87).
    let contact = prop_contact_occlusion(map);

    for &gz in &zs {
        let wz = -half_h + gz as f32 * cell;
        for &gx in &xs {
            let wx = -half_w + gx as f32 * cell;

            // Gameplay height is the raw heightfield sample, read straight off
            // the grid so every vertex equals the authored `HFLD` value.
            let y = if heights_ok {
                hf.heights[gz * hf.width + gx]
            } else {
                hf.sample_world(wx, wz)
            };
            positions.push([wx, y, wz]);
            // UVs span the playable rect (0..1 inside it) for the baked
            // splat fallback; the skirt clamps to its edge texels.
            uvs.push([(wx + pw * 0.5) / pw, (wz + ph * 0.5) / ph]);

            let (n, relief) = terrain_visual_relief(map, wx, wz);
            normals.push([n.x, n.y, n.z]);
            let mut shade = relief;
            if winter {
                // Snow still needs form, without crushing the bright field to grey.
                shade = 1.0 + (shade - 1.0) * 0.72;
                shade = shade.clamp(0.78, 1.04);
            }

            let (contact_ao, trample) = contact.sample(wx, wz);
            let s = shade * contact_ao * out_of_bounds_shade(wx, wz, pw, ph);

            if has_texture {
                colors.push(encode_contact_shade(s, trample));
            } else {
                let t = ((y - min_h) / span_h).clamp(0.0, 1.0);
                let [br, bg, bb] = fallback_vertex_rgb(biome, t);
                let grain = ((hash2(gx as u32, gz as u32) & 63) as f32 / 63.0 - 0.5) * 0.035;
                colors.push([
                    (br + grain).clamp(0.0, 1.0) * s,
                    (bg + grain).clamp(0.0, 1.0) * s,
                    (bb + grain).clamp(0.0, 1.0) * s,
                    1.0,
                ]);
            }
        }
    }

    // Cells inside the playable rect (plus a margin the camera can see) keep one quad
    // per HFLD cell. The out-of-bounds skirt is drawn at half resolution: same
    // vertices, a quarter of the triangles per 2x2 block, stitched without cracks.
    let fine_half_w = pw * 0.5 + TERRAIN_FINE_MARGIN_M;
    let fine_half_h = ph * 0.5 + TERRAIN_FINE_MARGIN_M;
    let cell_is_fine = |ix: usize, iz: usize| -> bool {
        let x0 = positions[iz * verts_x + ix][0];
        let x1 = positions[iz * verts_x + ix + 1][0];
        let z0 = positions[iz * verts_x + ix][2];
        let z1 = positions[(iz + 1) * verts_x + ix][2];
        x1 > -fine_half_w && x0 < fine_half_w && z1 > -fine_half_h && z0 < fine_half_h
    };
    let indices = terrain_indices(verts_x, verts_z, stride == 1, cell_is_fine);

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// Metres beyond the playable edge that keep full-resolution terrain triangles.
const TERRAIN_FINE_MARGIN_M: f32 = 12.0;

/// Triangle list for the terrain grid.
///
/// Fine cells are two triangles split along the c-b diagonal (retail's split in
/// engine rows, as `Heightfield::sample_world`), so props sit on them. When `coarsen` is set, every
/// 2x2 block of cells that are all outside `cell_is_fine` becomes a fan around its
/// centre sample: one triangle per side, or two (through the edge midpoint) on a side
/// that borders fine cells. That keeps the surface watertight (no T-junctions) while
/// the off-map skirt costs 4 triangles per 2x2 block instead of 8.
fn terrain_indices(
    verts_x: usize,
    verts_z: usize,
    coarsen: bool,
    cell_is_fine: impl Fn(usize, usize) -> bool,
) -> Vec<u32> {
    let segs_x = verts_x.saturating_sub(1);
    let segs_z = verts_z.saturating_sub(1);
    let (blocks_x, blocks_z) = (segs_x / 2, segs_z / 2);
    let mut coarse = vec![false; blocks_x * blocks_z];
    if coarsen {
        for bz in 0..blocks_z {
            for bx in 0..blocks_x {
                let (cx, cz) = (bx * 2, bz * 2);
                coarse[bz * blocks_x + bx] = !(cell_is_fine(cx, cz)
                    || cell_is_fine(cx + 1, cz)
                    || cell_is_fine(cx, cz + 1)
                    || cell_is_fine(cx + 1, cz + 1));
            }
        }
    }
    let is_coarse = |bx: isize, bz: isize| -> bool {
        bx >= 0
            && bz >= 0
            && (bx as usize) < blocks_x
            && (bz as usize) < blocks_z
            && coarse[bz as usize * blocks_x + bx as usize]
    };
    let in_grid = |bx: isize, bz: isize| -> bool {
        bx >= 0 && bz >= 0 && (bx as usize) < blocks_x && (bz as usize) < blocks_z
    };
    let cell_in_coarse =
        |ix: usize, iz: usize| -> bool { is_coarse((ix / 2) as isize, (iz / 2) as isize) };
    let vid = |ix: usize, iz: usize| -> u32 { (iz * verts_x + ix) as u32 };

    let mut indices: Vec<u32> = Vec::with_capacity(segs_x * segs_z * 6);
    for iz in 0..segs_z {
        for ix in 0..segs_x {
            if cell_in_coarse(ix, iz) {
                continue;
            }
            let a = vid(ix, iz);
            let b = a + 1;
            let c = vid(ix, iz + 1);
            let d = c + 1;
            // Counter-clockwise facing +Y, split along the c-b diagonal like
            // `Heightfield::sample_world`: retail's relic (x0,z0)-(x1,z1) split, which
            // is engine (x0,z1)-(x1,z0) once the HFLD rows are reversed (z = -z_relic),
            // so props sit on it.
            indices.extend_from_slice(&[a, c, b, c, d, b]);
        }
    }
    // Counter-clockwise (facing +Y) triangle from grid coordinates.
    let mut push = |p: (usize, usize), q: (usize, usize), r: (usize, usize)| {
        let (ux, uz) = (q.0 as isize - p.0 as isize, q.1 as isize - p.1 as isize);
        let (vx, vz) = (r.0 as isize - p.0 as isize, r.1 as isize - p.1 as isize);
        let up = uz * vx - ux * vz;
        if up > 0 {
            indices.extend_from_slice(&[vid(p.0, p.1), vid(q.0, q.1), vid(r.0, r.1)]);
        } else {
            indices.extend_from_slice(&[vid(p.0, p.1), vid(r.0, r.1), vid(q.0, q.1)]);
        }
    };
    for bz in 0..blocks_z {
        for bx in 0..blocks_x {
            if !coarse[bz * blocks_x + bx] {
                continue;
            }
            let (x0, z0) = (bx * 2, bz * 2);
            let centre = (x0 + 1, z0 + 1);
            // (corner, corner, midpoint, neighbour block offset)
            let sides = [
                ((x0, z0), (x0 + 2, z0), (x0 + 1, z0), (0isize, -1isize)),
                ((x0 + 2, z0), (x0 + 2, z0 + 2), (x0 + 2, z0 + 1), (1, 0)),
                ((x0 + 2, z0 + 2), (x0, z0 + 2), (x0 + 1, z0 + 2), (0, 1)),
                ((x0, z0 + 2), (x0, z0), (x0, z0 + 1), (-1, 0)),
            ];
            for (p0, p1, mid, (dx, dz)) in sides {
                let (nx, nz) = (bx as isize + dx, bz as isize + dz);
                let outer_edge = match (dx, dz) {
                    (0, -1) => z0 == 0,
                    (1, 0) => x0 + 2 == segs_x,
                    (0, 1) => z0 + 2 == segs_z,
                    _ => x0 == 0,
                };
                let shared_coarse = in_grid(nx, nz) && is_coarse(nx, nz);
                if shared_coarse || outer_edge {
                    push(centre, p0, p1);
                } else {
                    push(centre, p0, mid);
                    push(centre, mid, p1);
                }
            }
        }
    }
    indices
}

/// Upper bound on terrain vertices. Retail heightfields run 545² (Langres)
/// to 801² (Hill 331), all under this, so they keep one vertex per sample.
const MAX_TERRAIN_MESH_VERTS: usize = 1_100_000;
/// Darkening of the ring outside the playable rectangle.
const OUT_OF_BOUNDS_SHADE: f32 = 0.72;
/// Meters over which the playable edge fades into the out-of-bounds shade.
const OUT_OF_BOUNDS_FADE: f32 = 6.0;

fn terrain_mesh_stride(grid_w: usize, grid_h: usize) -> usize {
    let mut stride = 1usize;
    while ((grid_w - 1) / stride + 1) * ((grid_h - 1) / stride + 1) > MAX_TERRAIN_MESH_VERTS {
        stride += 1;
    }
    stride
}

/// Grid indices `0, stride, 2*stride, ..`, always ending on the last sample.
fn terrain_grid_indices(count: usize, stride: usize) -> Vec<usize> {
    let last = count.saturating_sub(1);
    let mut out: Vec<usize> = (0..=last).step_by(stride.max(1)).collect();
    if out.last() != Some(&last) {
        out.push(last);
    }
    out
}

/// M82: the drawn terrain's height over every heightfield sample, row-major, on a map so
/// large that the mesh skips samples ([`terrain_mesh_stride`] over 1); `None` when the
/// mesh has a vertex on every sample, as on every ranked map.
///
/// Between its kept vertices the mesh is flat triangles (the c-b split of
/// [`build_terrain_mesh`]), which can stand over the true ground or under it. What is
/// draped on the ground a few centimetres up (the territory lines) must clear both.
pub(crate) fn drawn_ground_heights(map: &ScenarioMap) -> Option<Vec<f32>> {
    let hf = &map.heightfield;
    let (w, h) = (hf.width, hf.height);
    if w < 2 || h < 2 || hf.heights.len() < w * h {
        return None;
    }
    let stride = terrain_mesh_stride(w, h);
    if stride <= 1 {
        return None;
    }
    let xs = terrain_grid_indices(w, stride);
    let zs = terrain_grid_indices(h, stride);
    // The kept vertices either side of sample `g`, and how far along it is between them.
    let bracket = |kept: &[usize], g: usize| -> (usize, usize, f32) {
        let i = (g / stride).min(kept.len() - 2);
        let (lo, hi) = (kept[i], kept[i + 1]);
        (lo, hi, (g - lo) as f32 / (hi - lo).max(1) as f32)
    };
    let mut out = Vec::with_capacity(w * h);
    for gz in 0..h {
        let (z0, z1, tz) = bracket(&zs, gz);
        for gx in 0..w {
            let (x0, x1, tx) = bracket(&xs, gx);
            let at = |x: usize, z: usize| hf.heights[z * w + x];
            let (a, b, c, d) = (at(x0, z0), at(x1, z0), at(x0, z1), at(x1, z1));
            out.push(if tx + tz <= 1.0 {
                a + (b - a) * tx + (c - a) * tz
            } else {
                d + (c - d) * (1.0 - tx) + (b - d) * (1.0 - tz)
            });
        }
    }
    Some(out)
}

/// 1.0 inside the playable rect, easing to [`OUT_OF_BOUNDS_SHADE`] beyond it.
/// Impassable cells inside the map are not darkened: retail paints cliffs and
/// building footprints with their real tiles.
fn out_of_bounds_shade(wx: f32, wz: f32, pw: f32, ph: f32) -> f32 {
    let dx = (wx.abs() - pw * 0.5).max(0.0);
    let dz = (wz.abs() - ph * 0.5).max(0.0);
    let d = dx.max(dz);
    if d <= 0.0 {
        return 1.0;
    }
    let t = (d / OUT_OF_BOUNDS_FADE).clamp(0.0, 1.0);
    let t = t * t * (3.0 - 2.0 * t);
    1.0 + (OUT_OF_BOUNDS_SHADE - 1.0) * t
}

pub fn rgba_to_bevy_image(img: RgbaImage) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: img.width,
            height: img.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        img.rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    image
}

fn normalized_axis(world: f32, full_extent: f32) -> f32 {
    if full_extent > 1.0 {
        ((world + full_extent * 0.5) / full_extent).clamp(0.0, 1.0)
    } else {
        0.5
    }
}

fn crisp_weight(weight: f32) -> f32 {
    let x = weight.clamp(0.0, 1.0);
    if x < 0.004 {
        return 0.0;
    }
    // Pull overlay masks toward solid or empty so roads, cobbles, and trench
    // edges stay sharp instead of dissolving into the layer underneath.
    ((x - 0.5) * 1.4 + 0.5).clamp(0.0, 1.0)
}

fn luma(r: f32, g: f32, b: f32) -> f32 {
    r * 0.299 + g * 0.587 + b * 0.114
}

fn lift_contrast(channel: f32, amount: f32) -> f32 {
    let n = (channel / 255.0).clamp(0.0, 1.0);
    (((n - 0.5) * amount + 0.5).clamp(0.0, 1.0)) * 255.0
}

fn snow_like(biome: Biome, weight: f32, r: f32, g: f32, b: f32) -> bool {
    let named = matches!(biome, Biome::Snow | Biome::SnowRoad) && weight > 0.45;
    named || is_snow_color(r, g, b)
}

fn is_snow_color(r: f32, g: f32, b: f32) -> bool {
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    max_c > 176.0 && (max_c - min_c) < 26.0 && b + 6.0 >= r && g + 10.0 >= r
}

fn sample_relief(map: &ScenarioMap, wx: f32, wz: f32, step: f32) -> (f32, f32) {
    let y = map.heightfield.sample_world(wx, wz);
    let hl = map.heightfield.sample_world(wx - step, wz);
    let hr = map.heightfield.sample_world(wx + step, wz);
    let hd = map.heightfield.sample_world(wx, wz - step);
    let hu = map.heightfield.sample_world(wx, wz + step);
    let avg = (hl + hr + hd + hu) * 0.25;
    let cavity = (avg - y).clamp(-2.2, 2.2);
    let dhx = (hr - hl) / (2.0 * step.max(0.25));
    let dhz = (hu - hd) / (2.0 * step.max(0.25));
    let slope_n = ((dhx * dhx + dhz * dhz).sqrt() / 0.9).clamp(0.0, 1.0);
    (cavity, slope_n)
}

fn sample_tile(tile: &LoadedTile, wx: f32, wz: f32) -> (f32, f32, f32) {
    let w = tile.w;
    let h = tile.h;
    if w == 0 || h == 0 || tile.rgba.len() < w * h * 4 {
        return (tile.fallback[0], tile.fallback[1], tile.fallback[2]);
    }
    let fx = (wx / tile.tile_meters_u).rem_euclid(1.0) * w as f32;
    let fy = (wz / tile.tile_meters_v).rem_euclid(1.0) * h as f32;
    let x0 = (fx.floor() as usize) % w;
    let y0 = (fy.floor() as usize) % h;
    let x1 = (x0 + 1) % w;
    let y1 = (y0 + 1) % h;
    let sx = fx.fract();
    let sy = fy.fract();
    let i00 = (y0 * w + x0) * 4;
    let i10 = (y0 * w + x1) * 4;
    let i01 = (y1 * w + x0) * 4;
    let i11 = (y1 * w + x1) * 4;
    if i11 + 2 >= tile.rgba.len() {
        return (tile.fallback[0], tile.fallback[1], tile.fallback[2]);
    }
    let bilerp = |c: usize| -> f32 {
        let top = tile.rgba[i00 + c] as f32 * (1.0 - sx) + tile.rgba[i10 + c] as f32 * sx;
        let bot = tile.rgba[i01 + c] as f32 * (1.0 - sx) + tile.rgba[i11 + c] as f32 * sx;
        top * (1.0 - sy) + bot * sy
    };
    (bilerp(0), bilerp(1), bilerp(2))
}

fn build_tile_index(vfs: &Vfs) -> std::collections::HashMap<String, String> {
    let mut index = std::collections::HashMap::new();
    for entry in vfs.iter() {
        let p = &entry.vfs_path;
        if !p.ends_with(".rgt")
            || (!p.contains("scenarios/textures/tiles/")
                && !p.contains("scenarios/textures/terrain/")
                && !p.contains("environment/textures/"))
        {
            continue;
        }
        if p.ends_with("_nrm.rgt") || p.ends_with("_spc.rgt") || p.ends_with("_alp.rgt") {
            continue;
        }
        let file = p.rsplit('/').next().unwrap_or(p);
        let no_ext = file.trim_end_matches(".rgt");
        let stem = strip_tex_suffix(no_ext);
        let prefer_dif = p.ends_with("_dif.rgt");
        for key in [no_ext.to_string(), stem.to_string()] {
            if prefer_dif || !index.contains_key(&key) {
                index.insert(key, p.clone());
            }
        }
    }
    index
}

fn load_tile_rgba(
    vfs: &Vfs,
    tile_index: &std::collections::HashMap<String, String>,
    layer_name: &str,
    biome: Biome,
    seed: u32,
) -> (usize, usize, Vec<u8>) {
    let mut candidates = tile_path_candidates(layer_name);
    let cleaned = clean_layer_name(layer_name);
    let no_ext = cleaned.trim_end_matches(".rgt");
    let stem = strip_tex_suffix(no_ext);
    let file = stem.rsplit('/').next().unwrap_or(stem);
    if let Some(found) = tile_index.get(file).or_else(|| tile_index.get(no_ext)) {
        candidates.insert(0, found.clone());
    }
    for path in candidates {
        if vfs.get(&path).is_none() {
            continue;
        }
        let Ok(bytes) = vfs.read(&path) else {
            continue;
        };
        let Ok(rgt) = RgtTexture::parse(&bytes) else {
            continue;
        };
        let rgba = rgt.decode_rgba8();
        let w = rgt.width as usize;
        let h = rgt.height as usize;
        if w == 0 || h == 0 || rgba.len() < w * h * 4 {
            continue;
        }
        if tile_looks_broken(&rgba) {
            continue;
        }
        return (w, h, rgba);
    }
    procedural_tile(biome, seed ^ name_seed(layer_name))
}

fn tile_path_candidates(layer_name: &str) -> Vec<String> {
    let cleaned = clean_layer_name(layer_name);
    let no_ext = cleaned.trim_end_matches(".rgt");
    let stem = strip_tex_suffix(no_ext);
    let file = stem.rsplit('/').next().unwrap_or(stem);

    let mut out = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && !out.iter().any(|e| e == &s) {
            out.push(s);
        }
    };

    push(cleaned.clone());
    if !cleaned.ends_with(".rgt") {
        push(format!("{cleaned}.rgt"));
        push(format!("{cleaned}_dif.rgt"));
        push(format!("{stem}.rgt"));
        push(format!("{stem}_dif.rgt"));
    }

    const ROOTS: &[&str] = &[
        "data/art/scenarios/textures/tiles",
        "data/art/scenarios/textures/terrain",
        "data/art/scenarios/textures",
        "data/art/scenarios/textures/tiles/summer",
        "data/art/scenarios/textures/tiles/autumn",
        "data/art/scenarios/textures/tiles/winter",
        "data/art/scenarios/textures/tiles/snow",
        "data/art/scenarios/textures/tiles/urban",
        "data/art/scenarios/textures/tiles/city",
        "data/art/scenarios/textures/tiles/eastern",
        "data/art/scenarios/textures/eastern_front/tiles",
        "data/art/scenarios/textures/winter",
        "data/art/environment/textures/tiles",
        "data/art/environment/textures",
        "art/scenarios/textures/tiles",
    ];
    for root in ROOTS {
        push(format!("{root}/{file}_dif.rgt"));
        push(format!("{root}/{file}.rgt"));
        if stem != file {
            push(format!("{root}/{stem}_dif.rgt"));
            push(format!("{root}/{stem}.rgt"));
        }
    }
    out
}

fn clean_layer_name(name: &str) -> String {
    let n = normalize_vfs_path(name);
    let n = n
        .trim_start_matches('~')
        .trim_start_matches("generic:")
        .trim_start_matches("data:")
        .trim_start_matches("art:");
    n.trim_start_matches('/').to_string()
}

fn strip_tex_suffix(stem: &str) -> &str {
    for suf in [
        "_diffuse", "_albedo", "_diff", "_dif", "_nrm", "_normal", "_spec",
    ] {
        if let Some(rest) = stem.strip_suffix(suf) {
            return rest;
        }
    }
    stem
}

fn tile_looks_broken(rgba: &[u8]) -> bool {
    if rgba.len() < 16 {
        return true;
    }
    let pixels = rgba.len() / 4;
    let step = (pixels / 48).max(1);
    let mut n = 0usize;
    let mut black = 0usize;
    let mut magenta = 0usize;
    let mut i = 0usize;
    while i < pixels && n < 48 {
        let o = i * 4;
        let r = rgba[o];
        let g = rgba[o + 1];
        let b = rgba[o + 2];
        if r < 8 && g < 8 && b < 8 {
            black += 1;
        }
        if r > 220 && g < 40 && b > 220 {
            magenta += 1;
        }
        n += 1;
        i += step;
    }
    n > 0 && (black * 4 > n * 3 || magenta * 2 > n)
}

fn procedural_tile(biome: Biome, seed: u32) -> (usize, usize, Vec<u8>) {
    const N: usize = 64;
    let mut rgba = vec![0u8; N * N * 4];
    for y in 0..N {
        for x in 0..N {
            let h = hash2(
                x as u32 ^ seed,
                (y as u32).wrapping_mul(3) ^ seed.rotate_left(7),
            );
            let n = (h & 255) as f32 / 255.0;
            let n2 = ((h >> 8) & 255) as f32 / 255.0;
            let (r, g, b) = procedural_pixel(biome, x, y, n, n2);
            let o = (y * N + x) * 4;
            rgba[o] = r.clamp(0.0, 255.0) as u8;
            rgba[o + 1] = g.clamp(0.0, 255.0) as u8;
            rgba[o + 2] = b.clamp(0.0, 255.0) as u8;
            rgba[o + 3] = 255;
        }
    }
    (N, N, rgba)
}

fn procedural_pixel(biome: Biome, x: usize, y: usize, n: f32, n2: f32) -> (f32, f32, f32) {
    match biome {
        Biome::Snow => {
            let v = 214.0 + n * 28.0;
            (v, v + 2.0, v + 8.0)
        }
        Biome::SnowRoad => {
            let rut = (x % 32) < 3 || (x % 32) > 28;
            let v = if rut {
                168.0 + n * 12.0
            } else {
                206.0 + n * 18.0
            };
            (v, v + 1.0, v + 6.0)
        }
        Biome::Urban | Biome::Road => {
            let cell_x = if biome == Biome::Urban { 16 } else { 20 };
            let cell_y = if biome == Biome::Urban { 12 } else { 8 };
            let cx = x % cell_x;
            let cy = y % cell_y;
            let mortar = cx < 2 || cy < 2 || (biome == Biome::Road && y.is_multiple_of(9));
            let base = if biome == Biome::Urban { 118.0 } else { 108.0 };
            let v = if mortar { base - 30.0 } else { base + n * 22.0 };
            (v + 2.0, v - 1.0, v - 6.0)
        }
        Biome::Mud => {
            let v = 68.0 + n * 28.0;
            (v + 12.0, v, v * 0.58)
        }
        Biome::Dirt => {
            let streak = if (y + (n2 * 3.0) as usize).is_multiple_of(7) {
                -14.0
            } else {
                0.0
            };
            let v = 114.0 + n * 26.0 + streak;
            (v + 10.0, v - 4.0, v * 0.52)
        }
        Biome::Autumn => {
            let v = 128.0 + n * 52.0;
            (v, v * (0.52 + n2 * 0.22), 38.0 + n * 22.0)
        }
        Biome::Sand => {
            let v = 176.0 + n * 30.0;
            (v, v * 0.86, v * 0.55)
        }
        Biome::Rock => {
            let v = 108.0 + n * 32.0;
            (v, v - 2.0, v - 8.0)
        }
        Biome::Water => (48.0 + n * 16.0, 86.0 + n * 20.0, 108.0 + n * 18.0),
        Biome::Grass => {
            let patch = if n2 > 0.72 { 16.0 } else { 0.0 };
            (68.0 + n * 22.0, 102.0 + n * 34.0 + patch, 46.0 + n * 16.0)
        }
    }
}

fn biome_rgb(biome: Biome) -> [f32; 3] {
    match biome {
        Biome::Grass => [86.0, 112.0, 58.0],
        Biome::Autumn => [150.0, 108.0, 52.0],
        Biome::Dirt => [124.0, 96.0, 62.0],
        Biome::Mud => [90.0, 70.0, 46.0],
        Biome::Road => [112.0, 104.0, 92.0],
        Biome::Urban => [120.0, 116.0, 110.0],
        Biome::Snow => [222.0, 226.0, 232.0],
        Biome::SnowRoad => [200.0, 204.0, 210.0],
        Biome::Sand => [190.0, 168.0, 112.0],
        Biome::Rock => [124.0, 120.0, 112.0],
        Biome::Water => [62.0, 98.0, 118.0],
    }
}

fn fallback_vertex_rgb(biome: Biome, t: f32) -> [f32; 3] {
    match biome {
        Biome::Snow | Biome::SnowRoad => [0.78 + 0.14 * t, 0.82 + 0.12 * t, 0.86 + 0.10 * t],
        Biome::Autumn => [0.45 + 0.20 * t, 0.32 + 0.12 * t, 0.16 + 0.06 * t],
        Biome::Urban | Biome::Road | Biome::Rock => {
            [0.36 + 0.16 * t, 0.34 + 0.14 * t, 0.31 + 0.12 * t]
        }
        Biome::Dirt | Biome::Mud => [0.36 + 0.16 * t, 0.26 + 0.10 * t, 0.16 + 0.05 * t],
        Biome::Sand => [0.62 + 0.16 * t, 0.54 + 0.12 * t, 0.36 + 0.08 * t],
        Biome::Water => [0.20 + 0.08 * t, 0.34 + 0.10 * t, 0.42 + 0.10 * t],
        Biome::Grass => [0.24 + 0.28 * t, 0.36 + 0.22 * t, 0.18 + 0.12 * t],
    }
}

fn biome_of(name: &str) -> Biome {
    let n = name.to_ascii_lowercase();
    let snow = contains_any(&n, &["snow", "ice", "frost", "winter", "blizzard"]);
    let urban = contains_any(
        &n,
        &[
            "cobble", "asphalt", "concrete", "pavement", "sidewalk", "urban", "city", "rubble",
            "street", "paving",
        ],
    );
    let road = contains_any(&n, &["road", "track", "path", "highway", "cart"]);
    if snow && (urban || road) {
        Biome::SnowRoad
    } else if snow {
        Biome::Snow
    } else if urban {
        Biome::Urban
    } else if road {
        Biome::Road
    } else if contains_any(&n, &["mud", "trench", "bog", "swamp"]) {
        Biome::Mud
    } else if contains_any(&n, &["dirt", "soil", "earth"]) {
        Biome::Dirt
    } else if contains_any(&n, &["autumn", "fall", "leaves"]) {
        Biome::Autumn
    } else if contains_any(&n, &["sand", "beach", "desert"]) {
        Biome::Sand
    } else if contains_any(&n, &["rock", "stone", "cliff", "gravel", "pebble"]) {
        Biome::Rock
    } else if contains_any(&n, &["water", "river", "pond", "creek"]) {
        Biome::Water
    } else {
        Biome::Grass
    }
}

fn map_looks_winter(map: &ScenarioMap) -> bool {
    let layers = &map.terrain_layers;
    if layers.is_empty() {
        return false;
    }
    let snowy = layers
        .iter()
        .filter(|layer| matches!(biome_of(&layer.name), Biome::Snow | Biome::SnowRoad))
        .count();
    snowy * 2 >= layers.len() || matches!(biome_of(&layers[0].name), Biome::Snow | Biome::SnowRoad)
}

fn dominant_biome(map: &ScenarioMap) -> Biome {
    map.terrain_layers
        .first()
        .map(|layer| biome_of(&layer.name))
        .unwrap_or(Biome::Grass)
}

fn contains_any(hay: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| hay.contains(needle))
}

fn hash2(x: u32, y: u32) -> u32 {
    let mut n = x
        .wrapping_mul(374761393)
        .wrapping_add(y.wrapping_mul(668265263));
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    n ^ (n >> 16)
}

fn value_noise(wx: f32, wz: f32) -> f32 {
    let x = wx * 0.18;
    let z = wz * 0.18;
    let x0 = x.floor() as i32;
    let z0 = z.floor() as i32;
    let tx = x - x0 as f32;
    let tz = z - z0 as f32;
    let corner = |ix: i32, iz: i32| -> f32 {
        let h = hash2(ix as u32, iz as u32);
        (h & 255) as f32 / 255.0
    };
    let a = corner(x0, z0);
    let b = corner(x0 + 1, z0);
    let c = corner(x0, z0 + 1);
    let d = corner(x0 + 1, z0 + 1);
    let u = tx * tx * (3.0 - 2.0 * tx);
    let v = tz * tz * (3.0 - 2.0 * tz);
    let ab = a + (b - a) * u;
    let cd = c + (d - c) * u;
    ab + (cd - ab) * v
}

fn name_seed(name: &str) -> u32 {
    let mut h = 2166136261u32;
    for b in name.bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16777619);
    }
    h
}

/// Tile repeat used by the CPU baker and the GPU shader. Not stored in the SGB.
const TILE_BASE_METERS: f32 = 11.0;
pub(crate) const MAX_TERRAIN_LAYERS: usize = 16;
/// Side of every terrain array slice (dif, nrm, spc). Retail tiles are 512² (a few
/// 256²); they are upscaled once on load with a wrap-aware Catmull-Rom filter so the
/// GPU samples a sharper base and keeps one extra mip of detail before anisotropic
/// filtering takes over. Native 1024² sources pass through untouched.
const TILE_TEXELS: u32 = 1024;
/// Bit 0: layer has a real `_nrm`. Bit 1: real `_spc`. Bit 2: real `_gls`.
const LAYER_FLAG_NRM: u32 = 1;
const LAYER_FLAG_SPC: u32 = 2;
const LAYER_FLAG_GLS: u32 = 4;
/// Bits 3-6: the layer's [`SurfaceMaterialKind`] (the shader melts snow and wets mud).
const LAYER_FLAG_SNOW: u32 = 8;
const LAYER_FLAG_MUD: u32 = 16;
const LAYER_FLAG_STONE: u32 = 32;
const LAYER_FLAG_WATER: u32 = 64;
/// M82: a paint layer lighter than this at a pixel is not sampled by the terrain shader
/// (`LAYER_MIN_WEIGHT`); the blend is normalized over the layers that are.
pub const TERRAIN_LAYER_MIN_WEIGHT: f32 = 0.004;
/// Linear Rec.709 luma above which a low-chroma ground colour reads as snow
/// (shader `snow_tint`, CPU [`snow_tint`]).
pub const SNOW_LUMA_MIN: f32 = 0.4;
/// Highest chroma (`(max - min) / max`) a ground colour may have and still be snow.
pub const SNOW_CHROMA_MAX: f32 = 0.16;
/// Crater scorch at which the snow over it is fully melted to slush. The burn itself
/// fades in by ~0.2, so on snow the melt ring reaches past the scorched dirt.
pub const SNOW_MELT_SCORCH: f32 = 0.1;
/// GGX perceptual roughness of fresh blast slush (wet, so glossier than dry ground).
pub const SNOW_MELT_ROUGHNESS: f32 = 0.5;
/// Clay / loam strata per vertical metre on a crater's steep walls.
pub const CRATER_STRATA_PER_M: f32 = 2.6;
/// Share of the albedo soaked ground loses at full wetness (riverbanks, fords).
pub const WET_GROUND_DARKEN: f32 = 0.45;
/// Perceptual roughness soaked ground tends to at full wetness.
pub const WET_GROUND_ROUGHNESS: f32 = 0.4;
/// M86: bank wetness (0..1) from which the ground carries a film of standing water.
pub const WET_FILM_START: f32 = 0.72;
/// M86: perceptual roughness under that film, the glossiest the ground ever gets...
pub const WET_FILM_ROUGHNESS: f32 = 0.26;
/// ...and the share of its bumps the film levels.
pub const WET_FILM_FLATTEN: f32 = 0.55;
/// M86: perceptual roughness mud tends to in its damp hollows, how far it goes there, and
/// the share of its brightness it loses. Its dry crests stay matte.
pub const MUD_SHEEN_ROUGHNESS: f32 = 0.55;
pub const MUD_SHEEN_MIX: f32 = 0.6;
pub const MUD_SHEEN_DARKEN: f32 = 0.14;
/// M86: perceptual roughness of wind-packed snow in the same hollows, and how far it goes.
pub const SNOW_CRUST_ROUGHNESS: f32 = 0.56;
pub const SNOW_CRUST_MIX: f32 = 0.6;
/// M86: perceptual roughness of snow trodden to slush at the foot of things.
pub const SNOW_TRODDEN_ROUGHNESS: f32 = 0.6;
/// Lift of roads and decals over the ground. Retail paints both into the ground itself, and
/// its maps seat bridge aprons, rail sleepers and slabs only 5 to 6 cm over it: a road lifted
/// that far came up through the deck of every flush bridge (#118). Where the ground is too
/// uneven for it, [`raise_sunken_overlay`] lifts them on.
const RIBBON_LIFT: f32 = 0.02;
pub(crate) const DECAL_LIFT: f32 = 0.015;
const RIBBON_MAX_SEGMENT: f32 = 3.0;
/// M80: most a road ribbon's centreline turns between two samples. `RCST` control points
/// sit 10-20 m apart and turn up to 112 degrees (Crossing in the Woods); drawn as straight
/// chords the road kinked at each one and its strip sheared across the miter.
const RIBBON_MAX_TURN_DEG: f32 = 6.0;
/// M80: most samples one control-point span is cut into.
const RIBBON_MAX_SPAN_STEPS: usize = 96;
/// M80: curve evaluations per [`RIBBON_MAX_SEGMENT`] of a span when choosing its samples.
const RIBBON_FINE_PER_STEP: usize = 12;
/// M80: most curve evaluations spent on one control-point span.
const RIBBON_MAX_FINE_SAMPLES: usize = 1536;
/// M80: World Builder's default `SDTA` texel density (texels per metre along the spline).
const RIBBON_DEFAULT_TEXELS_PER_M: f32 = 32.0;
/// M80: strip height assumed when a road's texture is not in the archive (most retail
/// road strips are 256x512).
const RIBBON_DEFAULT_TEX_HEIGHT_PX: u32 = 512;
/// M58: most a road ribbon or decal triangle may stray from the terrain under it (plus
/// its lift, measured along the ground's normal: the gap a camera sees), at any point,
/// before [`drape_refine_surface`] bisects it. The live audit of every ranked map found
/// ribbons and decals floating up to 15 m (Nordwind) where their 3 m (ribbons) or
/// quarter-of-the-decal (decals) chords spanned a ditch or a crest.
const OVERLAY_DRAPE_TOLERANCE_M: f32 = 0.07;
/// Most such a triangle may lie under its own lift: what is left of that is made good by
/// raising it, and has to stay under a flush deck.
const OVERLAY_SINK_TOLERANCE_M: f32 = 0.035;
/// Least height of a ribbon or decal over the ground under its triangles, and the most it is
/// lifted on for it.
const OVERLAY_CLEAR_M: f32 = 0.005;
const OVERLAY_RAISE_MOST_M: f32 = 0.03;
/// M58: shortest edge [`drape_refine_surface`] still bisects.
const OVERLAY_DRAPE_MIN_EDGE_M: f32 = 0.05;
/// M58: bisection passes [`drape_refine_surface`] runs at most.
const OVERLAY_DRAPE_PASSES: usize = 20;
/// Cross-section of a road ribbon. `u` runs across the width and the matching
/// vertex alpha feathers the geometric edge even when the texture is opaque.
const RIBBON_CROSS_U: [f32; 4] = [0.0, 0.18, 0.82, 1.0];
const RIBBON_CROSS_ALPHA: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
const RIBBON_WIDTH_MIN: f32 = 0.4;
const RIBBON_WIDTH_MAX: f32 = 24.0;
const RIBBON_CAP_METERS: f32 = 2.0;
const RIBBON_MITER_MAX: f32 = 2.25;
const DECAL_PLAYABLE_MARGIN: f32 = 20.0;
/// Roughness of road ribbons and ground decals without a specular map of their own.
pub(crate) const OVERLAY_ROUGHNESS: f32 = 0.90;
/// Fresnel reflectance of road ribbons and ground decals (see `spawn_overlay_batch`).
pub(crate) const OVERLAY_REFLECTANCE: f32 = 0.40;

pub const COH2_TERRAIN_SHADER_HANDLE: Handle<Shader> =
    crate::handle_from_u128(0xC0E2_7E44_A11A_4E11_B017_0000_0001);

/// Multi-layer CoH2 PBR terrain fragment shader.
///
/// Key retail invariants verified against live CoH2 `.rgt` archives:
/// - Terrain `_nrm.rgt` tiles are BC1 tangent-space RGB with DirectX `-Y` (`+R = +U`, `+G = +V`, `+B = +Z`).
///   Because `apply_tangent_normal` sets `bitangent = cross(+X, +Y) = +Z = +V`, DirectX `-Y` aligns natively.
/// - Each layer's tangent-space normal `(nx, ny)` is rotated by `layer.rotation_rad` into world XZ
///   before blending so bump lighting matches rotated ground tiles.
/// - `TIPA/LAYR` masks form a partition of unity across layers (`sum(w_i) == 1.0`), so base layer 0
///   gets `max(0.0, 1.0 - sum_overlays)` and does not bleed through two-overlay transitions.
/// - `textureSampleGrad` uses uniform-flow `dpdx`/`dpdy` screen-space derivatives of world XZ so
///   the 1024² mipmapped 2D arrays sample with full hardware trilinear + 16× anisotropic filtering.
/// - `_spc` is CoH2 Blinn-Phong specular intensity (Langres grass/dirt median 0.19–0.31). It drives
///   F0 through `reflectance` and keeps GGX roughness matte (`0.88–0.92` dry ground, `>= 0.68` on the
///   brightest wet streaks); only layers with a real `_gls` map go glossier (slush, ice).
/// - `_nrm` is used at authored strength. The normal mip chain stores each level's averaged length in
///   alpha, and the shader widens roughness by it (Toksvig), so distant grit does not sparkle.
/// - Albedo is blended in linear space and never contrast-pivoted around 0.5 (that crushed dark ground).
const COH2_TERRAIN_WESL: &str = include_str!("coh2_terrain.wesl");

/// Registers the embedded terrain shader and the extended PBR materials (terrain and,
/// since Milestone 43, the animated water that `spawn_terrain_overlays` puts on rivers).
/// Add this after `DefaultPlugins`.
pub struct Coh2TerrainPlugin;

impl Plugin for Coh2TerrainPlugin {
    fn build(&self, app: &mut App) {
        let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
        crate::engine_helpers::add_shader(
            &mut shaders,
            &COH2_TERRAIN_SHADER_HANDLE,
            COH2_TERRAIN_WESL,
            "coh2_terrain.wesl",
        );
        // M82: neither material is drawn into the sun's shadow maps. The
        // terrain was: its one mesh (0.6 to 1.3 million triangles, never culled, since its
        // bounds are the whole map) went through all three cascades every frame, for
        // shadows that gentle RTS ground barely casts on itself. Its relief shading is
        // baked into the vertex colours ([`terrain_visual_relief`]) and it still receives
        // every shadow that props, buildings and units cast on it.
        app.add_plugins(MaterialPlugin::<Coh2TerrainMaterial>::default());
        app.add_plugins(MaterialPlugin::<Coh2WaterMaterial>::default());
    }
}

pub type Coh2TerrainMaterial = ExtendedMaterial<StandardMaterial, Coh2TerrainExt>;

#[derive(Clone, Copy, Debug, ShaderType)]
pub struct Coh2TerrainGpuParams {
    pub layer_count: u32,
    pub world_w: f32,
    pub world_h: f32,
    pub pad: f32,
    /// `x = scale_u / 11`, `y = cos(rotation)`, `z = sin(rotation)`, `w = flag bits`.
    pub layer_params: [Vec4; MAX_TERRAIN_LAYERS],
    /// Packed `scale_v / 11` for layers `0..16` (4 layers per `Vec4`).
    pub layer_scale_v: [Vec4; 4],
    /// Wetness mask placement: `xy` = world `(x, z)` of its corner, `zw` = 1 / its size
    /// in metres (zero: no water on the map).
    pub wet_rect: Vec4,
    /// `x` = 1 on a winter map, `y` = retail `terrain_wetness` (0..1), `zw` reserved.
    pub surface: Vec4,
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct Coh2TerrainExt {
    #[uniform(100)]
    pub params: Coh2TerrainGpuParams,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub dif: Handle<Image>,
    #[texture(103, dimension = "2d_array")]
    #[sampler(104)]
    pub nrm: Handle<Image>,
    #[texture(105, dimension = "2d_array")]
    #[sampler(106)]
    pub spc: Handle<Image>,
    #[texture(107, dimension = "2d_array")]
    #[sampler(108)]
    pub weights: Handle<Image>,
    /// Bank (R) and bed (G) wetness around the map's water (see [`water_wetness_mask`]).
    #[texture(109)]
    #[sampler(110)]
    pub wetness: Handle<Image>,
}

impl MaterialExtension for Coh2TerrainExt {
    /// For the one camera setting that asks for it. Ambient occlusion reads the scene's depth and
    /// normals; ground missing from them would be shaded as if it were the sky behind it. No
    /// camera runs a prepass while that option is off.
    fn enable_prepass() -> bool {
        true
    }

    /// See [`Coh2TerrainPlugin`].
    fn enable_shadows() -> bool {
        false
    }

    fn fragment_shader() -> ShaderRef {
        COH2_TERRAIN_SHADER_HANDLE.into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        crate::plain_ground::may_be_plain(descriptor);
        Ok(())
    }
}

/// Animated PBR water (Milestone 43): the same WGSL file as the terrain, compiled with
/// the `COH2_WATER` shader def. The base [`StandardMaterial`] carries the blend mode
/// and depth bias; the shader writes colour, roughness and the rippled normal.
pub type Coh2WaterMaterial = ExtendedMaterial<StandardMaterial, Coh2WaterExt>;

/// Shader def that switches `coh2_terrain.wesl` to its water fragment.
pub const COH2_WATER_SHADER_DEF: &str = "COH2_WATER";

#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
pub struct Coh2WaterGpuParams {
    /// Linear rgb + alpha of shallow (ford) water.
    pub shallow: Vec4,
    /// Linear rgb + alpha of deep (channel) water.
    pub deep: Vec4,
    /// Linear rgb of the shoreline foam; strength in `w`.
    pub foam: Vec4,
    /// `xy` wind direction over the water (engine xz), `z` strength 0..1, `w` ripple scale.
    pub wind: Vec4,
}

impl Default for Coh2WaterGpuParams {
    fn default() -> Self {
        Self {
            shallow: Vec4::from_array(WATER_SHALLOW_RGBA),
            deep: Vec4::from_array(WATER_DEEP_RGBA),
            foam: Vec4::new(0.62, 0.64, 0.62, 0.55),
            wind: Vec4::new(0.0, 1.0, 0.35, 1.0),
        }
    }
}

impl Coh2WaterGpuParams {
    /// Water tuned to a map's retail atmosphere: the water wind (`wind_direction_water`,
    /// `wind_strength_water`, falling back to the map wind), a greyer, colder tint on
    /// winter maps, and elsewhere (M80) the colour of the ground the water lies on
    /// ([`water_bed_linear_rgb`]) under the map's haze.
    pub fn for_map(map: &ScenarioMap) -> Self {
        let mut p = Self::default();
        if let Some(a) = map.atmosphere() {
            let pick = |water: f32, air: f32| {
                if water.is_finite() && water != 0.0 { water } else { air }
            };
            let dir = pick(a.wind_direction_water, a.wind_direction);
            let strength = pick(a.wind_strength_water, a.wind_strength);
            if dir.is_finite() {
                // Same bearing convention as the smoke drift in main.rs.
                let r = dir.to_radians();
                p.wind.x = r.sin();
                p.wind.y = r.cos();
            }
            if strength.is_finite() {
                p.wind.z = (strength / 4.0).clamp(0.05, 1.0);
            }
        }
        if map_is_winter(map) {
            p.shallow = Vec4::new(0.070, 0.080, 0.085, p.shallow.w);
            p.deep = Vec4::new(0.012, 0.024, 0.032, p.deep.w);
            p.foam = Vec4::new(0.70, 0.73, 0.75, 0.45);
        } else if let Some(bed) = water_bed_linear_rgb(map) {
            // M80: the water takes the colour of the ground it lies on.
            let haze = map
                .atmosphere()
                .map(|a| a.fog_colour.to_unit_rgba())
                .map(|c| Vec3::new(srgb_unit_to_linear(c[0]), srgb_unit_to_linear(c[1]), srgb_unit_to_linear(c[2])))
                .filter(|c| c.is_finite() && c.max_element() > 1e-3)
                .unwrap_or(bed);
            p.deep = water_body_rgb(bed, haze, WATER_DEEP_HAZE_SHARE, WATER_DEEP_RGBA).extend(p.deep.w);
            p.shallow =
                water_body_rgb(bed, haze, WATER_SHALLOW_HAZE_SHARE, WATER_SHALLOW_RGBA).extend(p.shallow.w);
        }
        p
    }
}

/// M80: share of the map's fog colour (the sky it reflects, hazed) in deep water.
const WATER_DEEP_HAZE_SHARE: f32 = 0.18;
/// M80: share of the map's fog colour in a shallow ford (mostly the bed shows through).
const WATER_SHALLOW_HAZE_SHARE: f32 = 0.06;
/// M80: share of plain silt stirred into the bed colour, so a pond on grass is murky
/// olive rather than lawn green.
const WATER_SILT_SHARE: f32 = 0.35;
/// M80: the bed is sampled on a grid this far apart (m), this many steps each way
/// from every water mark.
const WATER_BED_SAMPLE_STEP_M: f32 = 4.0;
const WATER_BED_SAMPLE_STEPS: i32 = 3;

fn srgb_unit_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_luma(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// M80: linear colour of the ground a map's water lies on: the paint layers under and
/// around its water marks, each by its biome colour, with some silt stirred in.
///
/// Deep water was one fixed dark slate blue on every map. Retail water has no colour of
/// its own to speak of: a channel shows the silt it carries and the bed under it, so the
/// river through the mud and grass of Crossing in the Woods is a murky brown-green, not
/// a blue lake. `None` on a map with no water marks or no paint layers (and for snow,
/// which [`Coh2WaterGpuParams::for_map`] handles as winter).
pub(crate) fn water_bed_linear_rgb(map: &ScenarioMap) -> Option<Vec3> {
    let count = map.terrain_layers.len().min(MAX_TERRAIN_LAYERS);
    let marks = map.water_marks();
    if count == 0 || marks.is_empty() {
        return None;
    }
    let (world_w, world_h) = heightfield_extents(map);
    if !(world_w > 0.0 && world_h > 0.0) {
        return None;
    }
    // A layer named for the water itself is its bed: silt.
    let bed_rgb = |name: &str| -> Option<Vec3> {
        let biome = match biome_of(name) {
            Biome::Snow | Biome::SnowRoad => return None,
            Biome::Water => Biome::Mud,
            other => other,
        };
        let [r, g, b] = biome_rgb(biome);
        Some(Vec3::new(
            srgb_unit_to_linear(r / 255.0),
            srgb_unit_to_linear(g / 255.0),
            srgb_unit_to_linear(b / 255.0),
        ))
    };
    let (mut sum, mut total) = (Vec3::ZERO, 0.0f32);
    for mark in marks.iter().filter(|m| m.x.is_finite() && m.z.is_finite()) {
        for dz in -WATER_BED_SAMPLE_STEPS..=WATER_BED_SAMPLE_STEPS {
            for dx in -WATER_BED_SAMPLE_STEPS..=WATER_BED_SAMPLE_STEPS {
                let u = (mark.x + dx as f32 * WATER_BED_SAMPLE_STEP_M) / world_w + 0.5;
                let v = (mark.z + dz as f32 * WATER_BED_SAMPLE_STEP_M) / world_h + 0.5;
                if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
                    continue;
                }
                let mut overlay = 0.0f32;
                for layer in map.terrain_layers.iter().take(count).skip(1) {
                    let w = layer.sample_mask(u, v).clamp(0.0, 1.0);
                    overlay += w;
                    if let Some(rgb) = bed_rgb(&layer.name) {
                        sum += rgb * w;
                        total += w;
                    }
                }
                let base = (1.0 - overlay).max(0.0);
                if let Some(rgb) = bed_rgb(&map.terrain_layers[0].name) {
                    sum += rgb * base;
                    total += base;
                }
            }
        }
    }
    if total < 1e-3 {
        return None;
    }
    let [r, g, b] = biome_rgb(Biome::Mud);
    let silt = Vec3::new(
        srgb_unit_to_linear(r / 255.0),
        srgb_unit_to_linear(g / 255.0),
        srgb_unit_to_linear(b / 255.0),
    );
    Some((sum / total).lerp(silt, WATER_SILT_SHARE))
}

/// M80: a water body colour: the hue of `bed` with `haze_share` of the map's haze, at the
/// brightness of the stock colour `like` (so fords stay see-through sand-bright and
/// channels stay dark whatever the map).
fn water_body_rgb(bed: Vec3, haze: Vec3, haze_share: f32, like: [f32; 4]) -> Vec3 {
    let unit = |c: Vec3| c / linear_luma(c).max(1e-4);
    let hue = unit(bed).lerp(unit(haze), haze_share.clamp(0.0, 1.0));
    let luma = linear_luma(Vec3::new(like[0], like[1], like[2]));
    // No channel runs away on a strongly coloured bed.
    (unit(hue) * luma).clamp(Vec3::splat(luma * 0.25), Vec3::splat(luma * 2.5))
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct Coh2WaterExt {
    #[uniform(100)]
    pub params: Coh2WaterGpuParams,
}

impl MaterialExtension for Coh2WaterExt {
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn fragment_shader() -> ShaderRef {
        COH2_TERRAIN_SHADER_HANDLE.into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = descriptor.fragment.as_mut() {
            fragment.shader_defs.push(COH2_WATER_SHADER_DEF.into());
        }
        Ok(())
    }
}

/// The water material for one sheet: blended, never culled from below the bank, and
/// biased toward the camera so it never z-fights the flooded terrain and always draws
/// after the roads and decals on its bed ([`WATER_DEPTH_BIAS`]).
pub fn water_material(params: Coh2WaterGpuParams) -> Coh2WaterMaterial {
    Coh2WaterMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.05,
            metallic: 0.0,
            reflectance: 0.5,
            alpha_mode: AlphaMode::Blend,
            depth_bias: WATER_DEPTH_BIAS,
            cull_mode: Some(bevy::render::render_resource::Face::Back),
            ..default()
        },
        extension: Coh2WaterExt { params },
    }
}

/// CPU-side arrays for one map. Safe to build before the Bevy app exists.
pub struct PreloadedTerrainPbr {
    pub layer_count: u32,
    pub world_w: f32,
    pub world_h: f32,
    pub layer_params: [Vec4; MAX_TERRAIN_LAYERS],
    pub layer_scale_v: [Vec4; 4],
    pub diffuse_rgba: Vec<u8>,
    pub normal_rgba: Vec<u8>,
    pub specular_rgba: Vec<u8>,
    pub weight_rgba: Vec<u8>,
    pub weight_width: u32,
    pub weight_height: u32,
    /// Surface kind of each loaded layer (name, then tile colour). Hand a copy to
    /// [`SurfaceClassifier::with_layer_kinds`] before this moves into the material.
    pub layer_surfaces: Vec<SurfaceMaterialKind>,
    /// RGBA8 bank (R) / bed (G) wetness mask ([`water_wetness_mask`]); 1x1 black when dry.
    pub wetness_rgba: Vec<u8>,
    pub wetness_width: u32,
    pub wetness_height: u32,
    /// Shader `wet_rect` (see [`Coh2TerrainGpuParams::wet_rect`]).
    pub wet_rect: Vec4,
    /// Shader `surface` (see [`Coh2TerrainGpuParams::surface`]).
    pub surface: Vec4,
}

/// Decode up to 16 `TIPA` layers into 512² diffuse, normal, and spec arrays
/// plus a 4-slice RGBA weight array. Layer 0 is derived as `1 - sum(overlays)`.
pub fn build_terrain_pbr_data(map: &ScenarioMap, vfs: &Vfs) -> Option<PreloadedTerrainPbr> {
    if map.terrain_layers.is_empty() {
        return None;
    }
    let count = map.terrain_layers.len().min(MAX_TERRAIN_LAYERS);
    let (world_w, world_h) = heightfield_extents(map);
    let mut layer_params = [Vec4::ZERO; MAX_TERRAIN_LAYERS];
    let mut layer_scale_v = [Vec4::splat(1.0 / TILE_BASE_METERS); 4];
    let texels = TILE_TEXELS as usize;
    let slice_bytes = texels * texels * 4;
    let mut diffuse_rgba = vec![0u8; slice_bytes * count];
    let mut normal_rgba = vec![0u8; slice_bytes * count];
    let mut specular_rgba = vec![0u8; slice_bytes * count];
    let mut layer_surfaces = Vec::with_capacity(count);

    // Decoding and upscaling a 1024² tile set is the slow part of a map load; each
    // layer is independent, so they load side by side.
    let tile_sets: Vec<TileSet> = std::thread::scope(|scope| {
        let handles: Vec<_> = map
            .terrain_layers
            .iter()
            .take(count)
            .map(|layer| scope.spawn(move || load_tile_set(vfs, &layer.name)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("terrain tile loader panicked"))
            .collect()
    });
    for ((index, layer), maps) in map
        .terrain_layers
        .iter()
        .take(count)
        .enumerate()
        .zip(tile_sets)
    {
        let (cos, sin) = (layer.rotation_rad.cos(), layer.rotation_rad.sin());
        let scale_u = if layer.scale_u.is_finite() && layer.scale_u > 0.0 {
            layer.scale_u
        } else {
            1.0
        };
        let scale_v = if layer.scale_v.is_finite() && layer.scale_v > 0.0 {
            layer.scale_v
        } else {
            scale_u
        };
        layer_params[index] = Vec4::new(scale_u / TILE_BASE_METERS, cos, sin, maps.flags as f32);
        layer_surfaces.push(maps.surface);
        let sv = scale_v / TILE_BASE_METERS;
        match index % 4 {
            0 => layer_scale_v[index / 4].x = sv,
            1 => layer_scale_v[index / 4].y = sv,
            2 => layer_scale_v[index / 4].z = sv,
            _ => layer_scale_v[index / 4].w = sv,
        }
        diffuse_rgba[index * slice_bytes..(index + 1) * slice_bytes].copy_from_slice(&maps.diffuse);
        normal_rgba[index * slice_bytes..(index + 1) * slice_bytes].copy_from_slice(&maps.normal);
        specular_rgba[index * slice_bytes..(index + 1) * slice_bytes]
            .copy_from_slice(&maps.specular);
    }

    let (weight_width, weight_height, weight_rgba) =
        pack_overlay_weights(&map.terrain_layers[..count]);
    let wetness = water_wetness_mask(map);
    let wetness_rgba = if wetness.rgba.is_empty() { vec![0, 0, 0, 255] } else { wetness.rgba };
    Some(PreloadedTerrainPbr {
        layer_count: count as u32,
        world_w,
        world_h,
        layer_params,
        layer_scale_v,
        diffuse_rgba,
        normal_rgba,
        specular_rgba,
        weight_rgba,
        weight_width,
        weight_height,
        layer_surfaces,
        wetness_rgba,
        wetness_width: wetness.width.max(1),
        wetness_height: wetness.height.max(1),
        wet_rect: wetness.rect,
        surface: terrain_surface_params(map),
    })
}

/// Shader `surface` vector of a map: winter flag and retail `terrain_wetness`.
pub fn terrain_surface_params(map: &ScenarioMap) -> Vec4 {
    let winter = if map_is_winter(map) { 1.0 } else { 0.0 };
    let wetness = map
        .atmosphere()
        .map(|a| if a.terrain_wetness.is_finite() { a.terrain_wetness.clamp(0.0, 1.0) } else { 0.0 })
        .unwrap_or(0.0);
    Vec4::new(winter, wetness, 0.0, 0.0)
}

pub fn create_terrain_pbr_material(
    data: PreloadedTerrainPbr,
    images: &mut dyn TextureStore,
) -> Coh2TerrainMaterial {
    let layers = (data.layer_count as usize).clamp(1, MAX_TERRAIN_LAYERS);
    let finish = images.finish();
    let mut tiles = |rgba: Vec<u8>, format: TextureFormat, mips: TerrainMipKind, sheet: Sheet| {
        let image = array_image(TILE_TEXELS, TILE_TEXELS, layers as u32, rgba, format, true, Some(mips));
        images.put(finish.finish(image, sheet))
    };
    let dif = tiles(data.diffuse_rgba, TextureFormat::Rgba8UnormSrgb, TerrainMipKind::Color, Sheet::Opaque(None));
    let nrm = tiles(data.normal_rgba, TextureFormat::Rgba8Unorm, TerrainMipKind::Normal, Sheet::Data);
    let spc = tiles(data.specular_rgba, TextureFormat::Rgba8Unorm, TerrainMipKind::Linear, Sheet::Data);
    // Weights are read as they were painted: neither cut nor packed.
    let (width, height) = (data.weight_width.max(1), data.weight_height.max(1));
    let slices = data.weight_rgba.len() / (width * height * 4) as usize;
    let weights =
        images.put(array_image(width, height, slices as u32, data.weight_rgba, TextureFormat::Rgba8Unorm, false, None));
    let mut wet_image = Image::new(
        Extent3d {
            width: data.wetness_width.max(1),
            height: data.wetness_height.max(1),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data.wetness_rgba,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    wet_image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    let wetness = images.put(wet_image);
    Coh2TerrainMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.92,
            metallic: 0.0,
            ..default()
        },
        extension: Coh2TerrainExt {
            params: Coh2TerrainGpuParams {
                layer_count: data.layer_count,
                world_w: data.world_w,
                world_h: data.world_h,
                pad: 0.0,
                layer_params: data.layer_params,
                layer_scale_v: data.layer_scale_v,
                wet_rect: data.wet_rect,
                surface: data.surface,
            },
            dif,
            nrm,
            spc,
            weights,
            wetness,
        },
    }
}

struct TileSet {
    diffuse: Vec<u8>,
    normal: Vec<u8>,
    specular: Vec<u8>,
    flags: u32,
    surface: SurfaceMaterialKind,
}

fn load_tile_set(vfs: &Vfs, layer_name: &str) -> TileSet {
    let siblings = terrain_material_siblings(vfs, layer_name, TILE_ROOTS);
    let diffuse_src = first_decoded(vfs, &tile_paths(layer_name, "_dif", &siblings, TILE_ROOTS))
        .or_else(|| first_decoded(vfs, &tile_paths(layer_name, "", &siblings, TILE_ROOTS)));
    let normal_src = first_decoded(vfs, &tile_paths(layer_name, "_nrm", &siblings, TILE_ROOTS));
    let spec_src = first_decoded(vfs, &tile_paths(layer_name, "_spc", &siblings, TILE_ROOTS));
    let gloss_src = first_decoded(vfs, &tile_paths(layer_name, "_gls", &siblings, TILE_ROOTS));

    let mut flags = 0u32;
    let diffuse = match diffuse_src {
        Some(tex) => resize_rgba(&tex.rgba, tex.w, tex.h, TILE_TEXELS, TILE_TEXELS, true),
        None => {
            let biome = biome_of(layer_name);
            let (w, h, rgba) = procedural_tile(biome, name_seed(layer_name));
            resize_rgba(&rgba, w, h, TILE_TEXELS, TILE_TEXELS, true)
        }
    };
    let normal = match normal_src {
        Some(tex) => {
            flags |= LAYER_FLAG_NRM;
            let unpacked = unpack_terrain_normal(tex.format, &tex.rgba);
            let resized = resize_rgba(&unpacked, tex.w, tex.h, TILE_TEXELS, TILE_TEXELS, true);
            renormalize_normals(&resized)
        }
        None => flat_normal_tile(),
    };
    let specular = match spec_src {
        Some(tex) => {
            flags |= LAYER_FLAG_SPC;
            let mut resized =
                resize_rgba_linear(&tex.rgba, tex.w, tex.h, TILE_TEXELS, TILE_TEXELS, true);
            if let Some(gls) = gloss_src {
                let gloss =
                    resize_rgba_linear(&gls.rgba, gls.w, gls.h, TILE_TEXELS, TILE_TEXELS, true);
                if gloss
                    .as_chunks::<4>().0.iter()
                    .any(|px| px[0] > 4 || px[1] > 4 || px[2] > 4)
                {
                    flags |= LAYER_FLAG_GLS;
                    write_gloss_alpha(&mut resized, &gloss);
                } else {
                    fill_alpha(&mut resized, 255);
                }
            } else {
                fill_alpha(&mut resized, 255);
            }
            resized
        }
        None => matte_spec_tile(),
    };
    let surface = tile_surface_kind(layer_name, &diffuse);
    flags |= surface.layer_flag();
    TileSet {
        diffuse,
        normal,
        specular,
        flags,
        surface,
    }
}

const TILE_ROOTS: &[&str] = &[
    "data/art/scenarios/textures/tiles",
    "data/art/scenarios/textures/terrain",
    "data/art/scenarios/textures",
];

const SPLAT_ROOTS: &[&str] = &[
    "data/art/scenarios/textures/splines",
    "data/art/scenarios/textures/splats",
    // M73: retail keeps `nm_tracks\\crab_scrape`'s mask and normal map in `nm_tracks` and its
    // diffuse (brown dirt, not a pink placeholder) only here.
    "data/art/scenarios/textures/splats/zpink",
];

struct DecodedRgt {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
    format: RgtPixelFormat,
}

fn terrain_material_siblings(
    vfs: &Vfs,
    layer_name: &str,
    roots: &[&str],
) -> HashMap<String, String> {
    let stem = layer_stem(layer_name);
    let mut map = HashMap::new();
    for root in roots {
        let path = format!("{root}/{stem}.terrainmaterial");
        let Ok(bytes) = vfs.read(&path) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        for (key, value) in parse_material_table(&text) {
            map.entry(key).or_insert(value);
        }
        if !map.is_empty() {
            break;
        }
    }
    map
}

fn parse_material_table(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim().trim_end_matches(',');
        let Some((key, rest)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = rest.trim().trim_matches('"').trim_matches('\'').trim();
        if key.is_empty() || value.is_empty() || key == "material" {
            continue;
        }
        out.push((key, value.replace('\\', "/")));
    }
    out
}

fn tile_paths(
    layer_name: &str,
    suffix: &str,
    siblings: &HashMap<String, String>,
    roots: &[&str],
) -> Vec<String> {
    let stem = layer_stem(layer_name);
    let file = stem.rsplit('/').next().unwrap_or(stem.as_str());
    let key = match suffix {
        "_dif" => "dif",
        "_nrm" => "nrm",
        "_spc" => "spc",
        "_gls" => "gls",
        "_alp" => "alp",
        "_msk" => "msk",
        _ => "",
    };
    let mut out = Vec::new();
    let mut push = |path: String| {
        if !path.is_empty() && !out.iter().any(|existing| existing == &path) {
            out.push(path);
        }
    };
    if let Some(named) = siblings.get(key) {
        let named = named.trim_end_matches(".rgt");
        for root in roots {
            push(format!("{root}/{named}.rgt"));
            if let Some(parent) = stem.rsplit_once('/').map(|(parent, _)| parent) {
                push(format!("{root}/{parent}/{named}.rgt"));
            }
            push(format!("{root}/{file}/{named}.rgt"));
        }
        push(format!("data/art/scenarios/textures/tiles/{named}.rgt"));
        push(format!("data/art/scenarios/textures/splats/{named}.rgt"));
    }
    for root in roots {
        if suffix.is_empty() {
            push(format!("{root}/{stem}.rgt"));
            push(format!("{root}/{file}.rgt"));
        } else {
            push(format!("{root}/{stem}{suffix}.rgt"));
            push(format!("{root}/{file}{suffix}.rgt"));
        }
    }
    out
}

fn first_decoded(vfs: &Vfs, paths: &[String]) -> Option<DecodedRgt> {
    for path in paths {
        let Ok(bytes) = vfs.read(path) else {
            continue;
        };
        let Ok(rgt) = RgtTexture::parse(&bytes) else {
            continue;
        };
        let rgba = rgt.decode_rgba8();
        let w = rgt.width as usize;
        let h = rgt.height as usize;
        if w == 0 || h == 0 || rgba.len() < w * h * 4 {
            continue;
        }
        return Some(DecodedRgt {
            w,
            h,
            rgba,
            format: rgt.format,
        });
    }
    None
}

fn layer_stem(name: &str) -> String {
    let cleaned = clean_layer_name(name);
    let no_ext = cleaned.trim_end_matches(".rgt");
    strip_tex_suffix(no_ext).to_string()
}

/// Layer 0 is implicit. Layers 1..15 occupy RGBA of four slices.
fn weight_slot(layer_index: usize) -> Option<(usize, usize)> {
    if layer_index == 0 || layer_index >= MAX_TERRAIN_LAYERS {
        return None;
    }
    let slot = layer_index - 1;
    Some((slot / 4, slot % 4))
}

fn pack_overlay_weights(layers: &[TerrainPaintLayer]) -> (u32, u32, Vec<u8>) {
    let source = layers
        .iter()
        .find(|layer| layer.mask_width > 1 && layer.mask_height > 1 && !layer.mask.is_empty());
    let (width, height) = source
        .map(|layer| (layer.mask_width, layer.mask_height))
        .unwrap_or((1, 1));
    // As many slices as the shader reads, four layers in each.
    let slices = weight_slot(layers.len().saturating_sub(1)).map_or(1, |(slice, _)| slice + 1);
    let mut data = vec![0u8; width * height * 4 * slices];
    for (index, layer) in layers.iter().enumerate() {
        let Some((slice, channel)) = weight_slot(index) else {
            continue;
        };
        let native = layer.mask_width == width
            && layer.mask_height == height
            && layer.mask.len() == width * height;
        for y in 0..height {
            for x in 0..width {
                let byte = if native {
                    layer.mask[y * width + x]
                } else if layer.mask.is_empty() {
                    0
                } else {
                    let u = if width <= 1 {
                        0.5
                    } else {
                        x as f32 / (width - 1) as f32
                    };
                    let v = if height <= 1 {
                        0.5
                    } else {
                        y as f32 / (height - 1) as f32
                    };
                    (layer.sample_mask(u, v) * 255.0).round().clamp(0.0, 255.0) as u8
                };
                let dst = (slice * height * width + y * width + x) * 4 + channel;
                data[dst] = byte;
            }
        }
    }
    (width as u32, height as u32, data)
}

fn flat_normal_tile() -> Vec<u8> {
    let texels = (TILE_TEXELS as usize) * (TILE_TEXELS as usize);
    let mut rgba = Vec::with_capacity(texels * 4);
    for _ in 0..texels {
        rgba.extend_from_slice(&[128, 128, 255, 255]);
    }
    rgba
}

fn matte_spec_tile() -> Vec<u8> {
    let texels = (TILE_TEXELS as usize) * (TILE_TEXELS as usize);
    let mut rgba = Vec::with_capacity(texels * 4);
    for _ in 0..texels {
        rgba.extend_from_slice(&[18, 18, 18, 255]);
    }
    rgba
}

fn fill_alpha(rgba: &mut [u8], alpha: u8) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[3] = alpha;
    }
}

fn write_gloss_alpha(spec: &mut [u8], gloss: &[u8]) {
    for (pixel, gloss_px) in spec.as_chunks_mut::<4>().0.iter_mut().zip(gloss.as_chunks::<4>().0) {
        let luma =
            (0.299 * gloss_px[0] as f32 + 0.587 * gloss_px[1] as f32 + 0.114 * gloss_px[2] as f32)
                .round()
                .clamp(0.0, 255.0) as u8;
        pixel[3] = luma;
    }
}

fn unpack_terrain_normal(format: RgtPixelFormat, rgba: &[u8]) -> Vec<u8> {
    if format != RgtPixelFormat::Bc1 && terrain_normal_is_dxt5nm(rgba) {
        let mut out = Vec::with_capacity(rgba.len());
        for px in rgba.as_chunks::<4>().0 {
            let x = (f32::from(px[3]) / 255.0) * 2.0 - 1.0;
            let y = (f32::from(px[1]) / 255.0) * 2.0 - 1.0;
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            out.push(px[3]);
            out.push(px[1]);
            out.push(((z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8);
            out.push(255);
        }
        return out;
    }
    rgba.to_vec()
}

fn terrain_normal_is_dxt5nm(rgba: &[u8]) -> bool {
    let n = rgba.len() / 4;
    if n == 0 {
        return false;
    }
    let step = (n / 2048).max(1);
    let mut count = 0u64;
    let mut b_sum = 0u64;
    let mut a_sum = 0u64;
    let mut i = 0usize;
    while i < n {
        let p = i * 4;
        b_sum += u64::from(rgba[p + 2]);
        a_sum += u64::from(rgba[p + 3]);
        count += 1;
        i += step;
    }
    let c = count.max(1) as f32;
    (b_sum as f32 / c) < 190.0 && (a_sum as f32 / c) < 230.0
}

fn renormalize_normals(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for pixel in rgba.as_chunks::<4>().0 {
        let x = pixel[0] as f32 / 255.0 * 2.0 - 1.0;
        let y = pixel[1] as f32 / 255.0 * 2.0 - 1.0;
        let z = pixel[2] as f32 / 255.0 * 2.0 - 1.0;
        let len = (x * x + y * y + z * z).sqrt();
        let (x, y, z) = if len > 1e-4 {
            (x / len, y / len, z / len)
        } else {
            (0.0, 0.0, 1.0)
        };
        out.push(((x * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8);
        out.push(((y * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8);
        out.push(((z * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8);
        out.push(255);
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TerrainMipKind {
    /// sRGB diffuse colour filtered in linear light.
    Color,
    /// sRGB diffuse colour weighted by alpha so transparent road/decal edges never darken mips.
    AlphaWeightedColor,
    /// Linear tangent-space normal map, renormalized after each 2×2 box downsample.
    Normal,
    /// Linear scalar/mask data (`_spc`, `metallic_roughness`).
    Linear,
}

pub(crate) fn terrain_srgb_lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| {
        let mut lut = [0.0f32; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            let c = i as f32 / 255.0;
            *slot = if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            };
        }
        lut
    })
}

pub(crate) fn terrain_linear_to_srgb_u8(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Build a full 2D mip chain from mip 0 down to 1×1. Returns `(concatenated_mips, mip_count)`.
pub(crate) fn build_terrain_mip_chain(level0: &[u8], w: u32, h: u32, kind: TerrainMipKind) -> (Vec<u8>, u32) {
    let (w0, h0) = (w as usize, h as usize);
    let base_bytes = w0.saturating_mul(h0).saturating_mul(4);
    if w0 == 0 || h0 == 0 || level0.len() < base_bytes {
        return (level0.to_vec(), 1);
    }
    let lut = terrain_srgb_lut();
    let mut out = Vec::with_capacity(base_bytes + base_bytes / 2);
    out.extend_from_slice(&level0[..base_bytes]);
    let mut prev = level0[..base_bytes].to_vec();
    let (mut pw, mut ph) = (w0, h0);
    let mut levels = 1u32;
    while pw > 1 || ph > 1 {
        let nw = (pw / 2).max(1);
        let nh = (ph / 2).max(1);
        let mut next = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                let mut acc = [0.0f32; 3];
                let mut a_sum = 0.0f32;
                let mut w_sum = 0.0f32;
                for (dx, dy) in [(0usize, 0usize), (1, 0), (0, 1), (1, 1)] {
                    let sx = (x * 2 + dx).min(pw - 1);
                    let sy = (y * 2 + dy).min(ph - 1);
                    let i = (sy * pw + sx) * 4;
                    let a = prev[i + 3] as f32 / 255.0;
                    let weight = if kind == TerrainMipKind::AlphaWeightedColor {
                        a.max(1.0e-3)
                    } else {
                        1.0
                    };
                    match kind {
                        TerrainMipKind::Color | TerrainMipKind::AlphaWeightedColor => {
                            for c in 0..3 {
                                acc[c] += lut[prev[i + c] as usize] * weight;
                            }
                        }
                        TerrainMipKind::Normal => {
                            // Alpha carries the parent's averaged length, so
                            // each level weights its unit direction by it.
                            // Renormalize first: 8-bit vectors run up to ~0.4%
                            // long, which would hide the averaging loss.
                            let v = [
                                prev[i] as f32 / 255.0 * 2.0 - 1.0,
                                prev[i + 1] as f32 / 255.0 * 2.0 - 1.0,
                                prev[i + 2] as f32 / 255.0 * 2.0 - 1.0,
                            ];
                            let vl = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-4);
                            for c in 0..3 {
                                acc[c] += v[c] / vl * a;
                            }
                        }
                        TerrainMipKind::Linear => {
                            for c in 0..3 {
                                acc[c] += prev[i + c] as f32 / 255.0;
                            }
                        }
                    }
                    w_sum += weight;
                    a_sum += a;
                }
                let o = (y * nw + x) * 4;
                match kind {
                    TerrainMipKind::Color | TerrainMipKind::AlphaWeightedColor => {
                        let inv = 1.0 / w_sum.max(1.0e-6);
                        for c in 0..3 {
                            next[o + c] = terrain_linear_to_srgb_u8(acc[c] * inv);
                        }
                        next[o + 3] = ((a_sum * 0.25) * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                    TerrainMipKind::Normal => {
                        let len = (acc[0] * acc[0] + acc[1] * acc[1] + acc[2] * acc[2]).sqrt();
                        let (nx, ny, nz) = if len > 1e-4 {
                            (acc[0] / len, acc[1] / len, acc[2] / len)
                        } else {
                            (0.0, 0.0, 1.0)
                        };
                        next[o] = ((nx * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                        next[o + 1] = ((ny * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                        next[o + 2] = ((nz * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
                        // Averaged length (Toksvig): 1.0 where the four agree,
                        // shorter where the bump cancels out at a distance.
                        next[o + 3] = ((len * 0.25) * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                    TerrainMipKind::Linear => {
                        for c in 0..3 {
                            next[o + c] = ((acc[c] * 0.25) * 255.0).round().clamp(0.0, 255.0) as u8;
                        }
                        next[o + 3] = ((a_sum * 0.25) * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
        }
        out.extend_from_slice(&next);
        prev = next;
        pw = nw;
        ph = nh;
        levels += 1;
    }
    (out, levels)
}

/// Resize a colour or normal tile: Catmull-Rom when upscaling (keeps grain and
/// edges), bilinear when shrinking, a plain copy at native size.
fn resize_rgba(src: &[u8], sw: usize, sh: usize, dw: u32, dh: u32, wrap: bool) -> Vec<u8> {
    let (dwu, dhu) = (dw as usize, dh as usize);
    if sw > 0
        && sh > 0
        && src.len() >= sw * sh * 4
        && dwu >= sw
        && dhu >= sh
        && (dwu, dhu) != (sw, sh)
    {
        return upscale_catmull_rom(src, sw, sh, dwu, dhu, wrap);
    }
    resize_rgba_linear(src, sw, sh, dw, dh, wrap)
}

/// Bilinear resize. Specular and gloss tiles use it even when upscaling: they are
/// smooth scalar fields, and bicubic overshoot there turns into false wet glints.
fn resize_rgba_linear(src: &[u8], sw: usize, sh: usize, dw: u32, dh: u32, wrap: bool) -> Vec<u8> {
    let dw = dw as usize;
    let dh = dh as usize;
    if sw == 0 || sh == 0 || src.len() < sw * sh * 4 {
        return vec![0u8; dw * dh * 4];
    }
    if sw == dw && sh == dh {
        return src[..sw * sh * 4].to_vec();
    }
    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        let fy = (y as f32 + 0.5) / dh as f32 * sh as f32 - 0.5;
        for x in 0..dw {
            let fx = (x as f32 + 0.5) / dw as f32 * sw as f32 - 0.5;
            let pixel = bilinear_rgba(src, sw, sh, fx, fy, wrap);
            let dst = (y * dw + x) * 4;
            out[dst..dst + 4].copy_from_slice(&pixel);
        }
    }
    out
}

/// Catmull-Rom weights for the four taps around a sample at fraction `t`.
fn catmull_rom_weights(t: f32) -> [f32; 4] {
    let t2 = t * t;
    let t3 = t2 * t;
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

/// Per destination index along one axis: the four source indices and their weights.
fn catmull_rom_axis(src: usize, dst: usize, wrap: bool) -> Vec<([usize; 4], [f32; 4])> {
    (0..dst)
        .map(|d| {
            let f = (d as f32 + 0.5) / dst as f32 * src as f32 - 0.5;
            let base = f.floor();
            let w = catmull_rom_weights(f - base);
            let mut idx = [0usize; 4];
            for (k, slot) in idx.iter_mut().enumerate() {
                let i = base as i64 + k as i64 - 1;
                *slot = if wrap {
                    i.rem_euclid(src as i64) as usize
                } else {
                    i.clamp(0, src as i64 - 1) as usize
                };
            }
            (idx, w)
        })
        .collect()
}

/// Separable Catmull-Rom (bicubic) upscale: keeps edges and fine grain that a
/// bilinear upscale smears, without the ringing of a sharper kernel. `wrap` makes a
/// tiling texture stay seamless across its edges.
fn upscale_catmull_rom(
    src: &[u8],
    sw: usize,
    sh: usize,
    dw: usize,
    dh: usize,
    wrap: bool,
) -> Vec<u8> {
    let ax = catmull_rom_axis(sw, dw, wrap);
    let ay = catmull_rom_axis(sh, dh, wrap);
    // Horizontal pass into f32 rows, then vertical into bytes.
    let mut rows = vec![0f32; dw * sh * 4];
    for y in 0..sh {
        let srow = &src[y * sw * 4..(y + 1) * sw * 4];
        let drow = &mut rows[y * dw * 4..(y + 1) * dw * 4];
        for (x, (idx, w)) in ax.iter().enumerate() {
            for c in 0..4 {
                drow[x * 4 + c] = w[0] * srow[idx[0] * 4 + c] as f32
                    + w[1] * srow[idx[1] * 4 + c] as f32
                    + w[2] * srow[idx[2] * 4 + c] as f32
                    + w[3] * srow[idx[3] * 4 + c] as f32;
            }
        }
    }
    let mut out = vec![0u8; dw * dh * 4];
    for (y, (idx, w)) in ay.iter().enumerate() {
        let r = [
            &rows[idx[0] * dw * 4..(idx[0] + 1) * dw * 4],
            &rows[idx[1] * dw * 4..(idx[1] + 1) * dw * 4],
            &rows[idx[2] * dw * 4..(idx[2] + 1) * dw * 4],
            &rows[idx[3] * dw * 4..(idx[3] + 1) * dw * 4],
        ];
        let orow = &mut out[y * dw * 4..(y + 1) * dw * 4];
        for (i, o) in orow.iter_mut().enumerate() {
            let v = w[0] * r[0][i] + w[1] * r[1][i] + w[2] * r[2][i] + w[3] * r[3][i];
            *o = v.round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn bilinear_rgba(src: &[u8], sw: usize, sh: usize, fx: f32, fy: f32, wrap: bool) -> [u8; 4] {
    let (x0, x1, tx) = bilinear_axis(fx, sw, wrap);
    let (y0, y1, ty) = bilinear_axis(fy, sh, wrap);
    let mut out = [0u8; 4];
    for c in 0..4 {
        let p00 = src[(y0 * sw + x0) * 4 + c] as f32;
        let p10 = src[(y0 * sw + x1) * 4 + c] as f32;
        let p01 = src[(y1 * sw + x0) * 4 + c] as f32;
        let p11 = src[(y1 * sw + x1) * 4 + c] as f32;
        let top = p00 + (p10 - p00) * tx;
        let bot = p01 + (p11 - p01) * tx;
        out[c] = (top + (bot - top) * ty).round().clamp(0.0, 255.0) as u8;
    }
    out
}

fn bilinear_axis(f: f32, size: usize, wrap: bool) -> (usize, usize, f32) {
    if size <= 1 {
        return (0, 0, 0.0);
    }
    let max = (size - 1) as f32;
    let coord = if wrap {
        f.rem_euclid(size as f32)
    } else {
        f.clamp(0.0, max)
    };
    let x0 = (coord.floor() as usize) % size;
    let x1 = if wrap {
        (x0 + 1) % size
    } else {
        (x0 + 1).min(size - 1)
    };
    (x0, x1, coord.fract())
}

fn array_image(
    width: u32,
    height: u32,
    layers: u32,
    mut data: Vec<u8>,
    format: TextureFormat,
    repeat: bool,
    mip_kind: Option<TerrainMipKind>,
) -> Image {
    let layers = layers.max(1);
    let slice_bytes = (width as usize) * (height as usize) * 4;
    let expected = slice_bytes * (layers as usize);
    if data.len() < expected {
        data.resize(expected, 0);
    } else if data.len() > expected {
        data.truncate(expected);
    }
    let (mipped_data, mip_levels) = if let Some(kind) = mip_kind {
        // wgpu::util::TextureDataOrder::LayerMajor lays out each array slice's mip chain
        // sequentially: [L0M0..L0Mk, L1M0..L1Mk, ...].
        // Each slice's chain is independent: build them side by side, then join in order.
        let chains: Vec<(Vec<u8>, u32)> = std::thread::scope(|scope| {
            let handles: Vec<_> = data
                .chunks_exact(slice_bytes)
                .take(layers as usize)
                .map(|slice| {
                    scope.spawn(move || build_terrain_mip_chain(slice, width, height, kind))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("terrain mip builder panicked"))
                .collect()
        });
        let mut combined = Vec::with_capacity(expected + expected / 2);
        let mut levels = 1u32;
        for (chain, l) in chains {
            combined.extend_from_slice(&chain);
            levels = l;
        }
        (Some(combined), levels)
    } else {
        (None, 1)
    };
    let address = if repeat {
        ImageAddressMode::Repeat
    } else {
        ImageAddressMode::ClampToEdge
    };
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: layers,
        },
        TextureDimension::D2,
        data,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    if let Some(mipped) = mipped_data
        && mip_levels > 1 {
            image.data = Some(mipped);
            image.texture_descriptor.mip_level_count = mip_levels;
        }
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: address,
        address_mode_v: address,
        address_mode_w: address,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    image
}

fn heightfield_extents(map: &ScenarioMap) -> (f32, f32) {
    let world_w = (map.heightfield.width.saturating_sub(1)) as f32 * map.heightfield.cell_size;
    let world_h = (map.heightfield.height.saturating_sub(1)) as f32 * map.heightfield.cell_size;
    (world_w.max(1.0), world_h.max(1.0))
}

/// Shading-only slope gain the terrain shader applies to the heightfield normal
/// (`macro_geo` in `coh2_terrain.wesl`). Overlays use the same gain so a road on a
/// shaded bank is exactly as dark as the bank under it.
pub(crate) const TERRAIN_MACRO_RELIEF_GAIN: f32 = 1.65;

/// The normal and relief shade a road ribbon or ground decal needs to light exactly like
/// the terrain under it.
///
/// The terrain shader multiplies its albedo by the relief shade (concavity AO, 0.50..1.05)
/// and lights a 1.65x slope-gained normal. Ribbons and decals are plain
/// `StandardMaterial`s: with the bare geometric normal and no relief shade they came out
/// brighter than the ground wherever it dips or faces away from the sun, which on Langres
/// drew pale, washed-out streaks along the grass verges and foot paths by the village
/// (M27 Lane B fix).
fn overlay_surface_shading(map: &ScenarioMap, x: f32, z: f32) -> ([f32; 3], f32) {
    let (n, relief) = terrain_visual_relief(map, x, z);
    let g = Vec3::new(
        n.x * TERRAIN_MACRO_RELIEF_GAIN,
        n.y,
        n.z * TERRAIN_MACRO_RELIEF_GAIN,
    )
    .normalize_or(Vec3::Y);
    ([g.x, g.y, g.z], relief)
}

/// Slope gain on the shading normal. It is 1.0: the normal is the true
/// heightfield normal. Retail `HFLD` heights are authored meters at 1:1 scale
/// (placed props sit on the raw samples, median error 0.000 m on six maps), so
/// any gain lights an 8° berm like a 25° bank while the silhouettes, props and
/// units still show 8°, and the ground reads as the wrong verticality. The old
/// gain of 3.4 did exactly that.
const RELIEF_SLOPE_GAIN: f32 = 1.0;
/// Neighbourhood for the heightfield Laplacian. A 1 m sample only sees a
/// couple of centimetres of concavity; road-width ditches show up around 8 m.
const RELIEF_AO_RADIUS: f32 = 8.0;
/// How hard a concave Laplacian darkens the vertex. Convex crests stay at 1.
const RELIEF_AO_STRENGTH: f32 = 0.45;

/// Crisp 1-cell finite-difference normal plus concavity shade in `0.50..=1`.
///
/// The normal is the geometric heightfield normal ([`RELIEF_SLOPE_GAIN`] is
/// 1.0), so lighting agrees with the mesh silhouette. `ny` stays positive.
/// The shade is concavity ambient occlusion plus a small convex crest lift.
/// The terrain shader multiplies it into the splat albedo and exaggerates
/// only the shading normal.
fn terrain_visual_relief(map: &ScenarioMap, x: f32, z: f32) -> (Vec3, f32) {
    let step = map.heightfield.cell_size.max(0.5);
    let y = map.heightfield.sample_world(x, z);
    let hl = map.heightfield.sample_world(x - step, z);
    let hr = map.heightfield.sample_world(x + step, z);
    let hd = map.heightfield.sample_world(x, z - step);
    let hu = map.heightfield.sample_world(x, z + step);
    let mut n = Vec3::new(
        (hl - hr) / (2.0 * step) * RELIEF_SLOPE_GAIN,
        1.0,
        (hd - hu) / (2.0 * step) * RELIEF_SLOPE_GAIN,
    );
    if n.is_finite() && n.length() > 1e-5 {
        n = n.normalize();
    } else {
        n = Vec3::Y;
    }
    if n.y < 0.0 {
        n = -n;
    }

    let r = RELIEF_AO_RADIUS.max(step * 4.0);
    let around = (map.heightfield.sample_world(x - r, z)
        + map.heightfield.sample_world(x + r, z)
        + map.heightfield.sample_world(x, z - r)
        + map.heightfield.sample_world(x, z + r))
        * 0.25;
    let concave = (around - y).max(0.0);
    let convex = (y - around).max(0.0);
    let ao = (1.0 - concave * RELIEF_AO_STRENGTH).clamp(0.55, 1.0);
    // No isotropic slope darkening: that shaded both faces of a hill the same
    // and fought the sunlight. Crests gain a few percent so the ridge line
    // reads against the matte tile. The dark side is the geometric normal.
    let crest = (convex * 0.03).min(0.045);
    let shade = (ao + crest).clamp(0.50, 1.045);
    (n, shade)
}

// ---------------------------------------------------------------------------
// Milestone 51b: wartime ground (CPU mirrors of `coh2_terrain.wesl`, and the baked
// prop contact occlusion).
// ---------------------------------------------------------------------------

/// Share of a lime pasture green's distance from grey the shader removes (`coh2_terrain.wesl`).
pub const WARTIME_GREEN_DESAT: f32 = 0.28;
/// Olive-mud warmth on green-led ground: red gain and blue gain at constant luma.
pub const WARTIME_OLIVE_R: f32 = 1.05;
pub const WARTIME_OLIVE_B: f32 = 0.95;
/// Macro weathering wavelengths (metres) and amplitudes.
pub const MACRO_NEAR_M: f32 = 18.0;
pub const MACRO_FAR_M: f32 = 55.0;
pub const MACRO_ALBEDO_AMP: f32 = 0.12;
pub const MACRO_ROUGH_AMP: f32 = 0.12;
/// Share of the driest patches that turns to worn, dusty earth.
pub const MACRO_WORN_MIX: f32 = 0.22;
/// Micro grit cell (metres) and strengths.
pub const MICRO_GRAIN_M: f32 = 0.4;
pub const MICRO_NORMAL_STRENGTH: f32 = 0.10;
pub const MICRO_ALBEDO_AMP: f32 = 0.05;
pub const MICRO_ROUGH_AMP: f32 = 0.05;
/// Slope dirt: `1 - normal.y` where bare earth starts and where it is full, and its mix.
pub const SLOPE_DIRT_START: f32 = 0.06;
pub const SLOPE_DIRT_FULL: f32 = 0.25;
pub const SLOPE_DIRT_MIX: f32 = 0.35;
/// The trampled share rides in the terrain vertex colour as blue below the peak by
/// this much at full trample (red and green carry the shade).
pub const TRAMPLE_CHANNEL_SPAN: f32 = 0.5;
/// How far fully trampled ground turns to churned earth in the shader.
pub const TRAMPLE_MIX: f32 = 0.55;
/// Prop contact occlusion never darkens the ground below this on its own.
pub const CONTACT_AO_FLOOR: f32 = 0.66;
/// Resolution of the baked contact-occlusion field (metres per cell).
pub const CONTACT_AO_CELL_M: f32 = 1.0;

fn m51_luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn m51_smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `green_cast` of the shader: 0 for olive, brown, grey and snow, 1 for lime green.
pub fn green_cast(c: [f32; 3]) -> f32 {
    let hi = c[0].max(c[1]).max(c[2]);
    let lead = (c[1] - c[0].max(c[2])) / hi.max(1e-3);
    m51_smoothstep(0.02, 0.12, lead)
}

/// `wartime_ground_grade` of the shader: lime pasture to muted olive at constant luma.
pub fn wartime_ground_grade(c: [f32; 3]) -> [f32; 3] {
    let g = green_cast(c);
    if g <= 0.0 {
        return c;
    }
    let l = m51_luma(c);
    let d = c.map(|x| x + (l - x) * WARTIME_GREEN_DESAT * g);
    let warm = [d[0] * WARTIME_OLIVE_R, d[1], d[2] * WARTIME_OLIVE_B];
    let k = m51_luma(d) / m51_luma(warm).max(1e-6);
    [
        d[0] + (warm[0] * k - d[0]) * g,
        d[1] + (warm[1] * k - d[1]) * g,
        d[2] + (warm[2] * k - d[2]) * g,
    ]
}

fn m51_fract(x: f32) -> f32 {
    x - x.floor()
}

/// `crater_hash2` / `crater_value_noise` of the shader.
fn m51_value_noise(px: f32, pz: f32) -> f32 {
    let hash = |x: f32, z: f32| {
        let (mut qx, mut qz) = (m51_fract(x * 0.1031), m51_fract(z * 0.1030));
        let d = qx * (qz + 33.33) + qz * (qx + 33.33);
        qx += d;
        qz += d;
        m51_fract((qx + qz) * qx)
    };
    let (ix, iz) = (px.floor(), pz.floor());
    let (fx, fz) = (px - ix, pz - iz);
    let (ux, uz) = (fx * fx * (3.0 - 2.0 * fx), fz * fz * (3.0 - 2.0 * fz));
    let a = hash(ix, iz);
    let b = hash(ix + 1.0, iz);
    let c = hash(ix, iz + 1.0);
    let d = hash(ix + 1.0, iz + 1.0);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uz
}

fn m51_macro_fbm(x: f32, z: f32) -> f32 {
    m51_value_noise(x, z) * 0.5
        + m51_value_noise(x * 2.03 + 5.2, z * 2.03 + 1.3) * 0.3
        + m51_value_noise(x * 4.11 - 3.7, z * 4.11 + 9.1) * 0.2
}

/// `macro_weathering` of the shader at retail tile coordinates `(x, -z)`: signed
/// -1..1, below 0 a damp hollow, above 0 dry, worn earth.
pub fn macro_weathering(x: f32, z_relic: f32) -> f32 {
    let near = m51_macro_fbm(x / MACRO_NEAR_M, z_relic / MACRO_NEAR_M) - 0.5;
    let far = m51_macro_fbm(x / MACRO_FAR_M + 13.1, z_relic / MACRO_FAR_M + 7.7) - 0.5;
    ((near * 0.55 + far * 0.45) * 3.2).clamp(-1.0, 1.0)
}

/// `(albedo factor, roughness offset)` the macro weathering applies at a point
/// (`snow` 0..1 damps it as the shader does).
pub fn macro_weathering_terms(x: f32, z_relic: f32, snow: f32) -> (f32, f32) {
    let w = macro_weathering(x, z_relic) * (1.0 - 0.6 * snow.clamp(0.0, 1.0));
    (1.0 + MACRO_ALBEDO_AMP * w, MACRO_ROUGH_AMP * w)
}

/// Terrain vertex colour carrying `shade` (relief x contact occlusion) in red and green
/// and the trampled share as blue's drop below them (`coh2_terrain.wesl` decodes it).
pub fn encode_contact_shade(shade: f32, trample: f32) -> [f32; 4] {
    let t = trample.clamp(0.0, 1.0);
    [shade, shade, shade * (1.0 - TRAMPLE_CHANNEL_SPAN * t), 1.0]
}

/// The shader's decode of [`encode_contact_shade`]: `(relief, trample)`.
pub fn decode_contact_shade(color: [f32; 4]) -> (f32, f32) {
    let peak = color[0].max(color[1]).max(color[2]);
    let trample = ((1.0 - color[2] / peak.max(1e-3)) / TRAMPLE_CHANNEL_SPAN).clamp(0.0, 1.0);
    (peak, trample)
}

/// How a kind of prop grounds itself: occlusion at its footprint edge, how far the
/// occlusion reaches past it, and how trampled the ground there is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContactProfile {
    pub strength: f32,
    pub reach_m: f32,
    pub trample: f32,
}

/// Stone walls, cottages, sandbags, wrecks (heavy cover).
///
/// M87: what people build only shades the ground right at its foot. It used to turn the ground
/// to churned earth as well, up to 2 to 3 m out (`trample` 0.85 and 0.9): that takes the green
/// out of grass and leaves its brightness, so on Rails and Metal every stone wall and cabin
/// stood in a blurred grey band, hazy and dark where its shadow fell and pale beside it, that
/// no map maker painted. The worn ground beside a house is in the map's own splats and decals.
pub const CONTACT_HEAVY: ContactProfile = ContactProfile { strength: 0.13, reach_m: 1.3, trample: 0.0 };
/// Fences, low hedges and other light cover.
pub const CONTACT_LIGHT: ContactProfile = ContactProfile { strength: 0.09, reach_m: 1.2, trample: 0.0 };
/// Bocage hedgerows: dense, rooted, deep shade along both sides.
pub const CONTACT_HEDGEROW: ContactProfile = ContactProfile { strength: 0.28, reach_m: 2.2, trample: 0.7 };
/// Buildings and ruins. Their footprint is only guessed as a disc, which sticks out past the
/// walls of a cabin, so it must stay too faint to show as one.
pub const CONTACT_BUILDING: ContactProfile = ContactProfile { strength: 0.06, reach_m: 2.4, trample: 0.0 };
/// Trees: canopy and root shade around the trunk.
pub const CONTACT_TREE: ContactProfile = ContactProfile { strength: 0.15, reach_m: 2.8, trample: 0.35 };
/// Rocks and boulders.
pub const CONTACT_ROCK: ContactProfile = ContactProfile { strength: 0.16, reach_m: 1.4, trample: 0.4 };
/// Road verges: a churned band just outside the ribbon.
pub const CONTACT_VERGE: ContactProfile = ContactProfile { strength: 0.10, reach_m: 1.6, trample: 0.55 };

/// A placed entity the cover grid does not already describe, by its blueprint path:
/// `(profile, footprint radius in metres)`.
pub fn contact_profile_for_entity(ebp_name: &str) -> Option<(ContactProfile, f32)> {
    let n = ebp_name.to_ascii_lowercase().replace('\\', "/");
    let has = |k: &[&str]| k.iter().any(|w| n.contains(w));
    if has(&["marker", "starting_position", "victory_point", "territory_point", "entry_point", "_fx", "/fx/", "light_", "sound", "decal", "bridge"]) {
        return None;
    }
    if has(&["/buildings/", "building", "house", "church", "barn", "cottage", "ruin", "factory", "warehouse", "station", "apartment", "chapel", "mill", "bunker"]) {
        return Some((CONTACT_BUILDING, 4.5));
    }
    if has(&["/trees", "tree", "pine", "birch", "oak", "spruce", "poplar", "fir_"]) {
        return Some((CONTACT_TREE, 0.8));
    }
    if has(&["rock", "boulder", "cliff", "stone_pile"]) {
        return Some((CONTACT_ROCK, 1.2));
    }
    None
}

/// Whether a terrain spline stem is a road or track whose verges get trampled.
pub fn spline_is_road(texture_stem: &str) -> bool {
    let n = texture_stem.to_ascii_lowercase();
    ["road", "track", "cobble", "asphalt", "path", "street", "dirt_lane"].iter().any(|k| n.contains(k))
}

/// Baked prop contact occlusion over the heightfield: per cell `(shade, trample)`.
#[derive(Debug, Clone)]
pub struct ContactAoField {
    pub origin_x: f32,
    pub origin_z: f32,
    pub cell_m: f32,
    pub width: usize,
    pub height: usize,
    pub ao: Vec<f32>,
    pub trample: Vec<f32>,
}

impl ContactAoField {
    fn empty() -> Self {
        Self { origin_x: 0.0, origin_z: 0.0, cell_m: CONTACT_AO_CELL_M, width: 0, height: 0, ao: Vec::new(), trample: Vec::new() }
    }

    /// Bilinear `(shade, trample)` at world `(x, z)`; `(1, 0)` off the field.
    pub fn sample(&self, x: f32, z: f32) -> (f32, f32) {
        if self.width < 2 || self.height < 2 || !x.is_finite() || !z.is_finite() {
            return (1.0, 0.0);
        }
        let fx = (x - self.origin_x) / self.cell_m;
        let fz = (z - self.origin_z) / self.cell_m;
        if fx < 0.0 || fz < 0.0 || fx > (self.width - 1) as f32 || fz > (self.height - 1) as f32 {
            return (1.0, 0.0);
        }
        let (x0, z0) = ((fx.floor() as usize).min(self.width - 2), (fz.floor() as usize).min(self.height - 2));
        let (tx, tz) = (fx - x0 as f32, fz - z0 as f32);
        let at = |v: &Vec<f32>, ix: usize, iz: usize| v[iz * self.width + ix];
        let lerp2 = |v: &Vec<f32>| {
            let a = at(v, x0, z0) + (at(v, x0 + 1, z0) - at(v, x0, z0)) * tx;
            let b = at(v, x0, z0 + 1) + (at(v, x0 + 1, z0 + 1) - at(v, x0, z0 + 1)) * tx;
            a + (b - a) * tz
        };
        (lerp2(&self.ao), lerp2(&self.trample))
    }

    /// Stamp one footprint: `dist(x, z)` is the signed distance (metres) to the prop's
    /// outline, `bound` its world-space half extent for the cell loop.
    fn stamp(&mut self, cx: f32, cz: f32, bound: f32, profile: ContactProfile, dist: impl Fn(f32, f32) -> f32) {
        if self.width == 0 || !cx.is_finite() || !cz.is_finite() {
            return;
        }
        let reach = profile.reach_m.max(0.1);
        let r = bound + reach;
        let lo_x = (((cx - r - self.origin_x) / self.cell_m).floor().max(0.0)) as usize;
        let lo_z = (((cz - r - self.origin_z) / self.cell_m).floor().max(0.0)) as usize;
        let hi_x = (((cx + r - self.origin_x) / self.cell_m).ceil()).min((self.width - 1) as f32);
        let hi_z = (((cz + r - self.origin_z) / self.cell_m).ceil()).min((self.height - 1) as f32);
        if hi_x < 0.0 || hi_z < 0.0 {
            return;
        }
        for iz in lo_z..=hi_z as usize {
            for ix in lo_x..=hi_x as usize {
                let wx = self.origin_x + ix as f32 * self.cell_m;
                let wz = self.origin_z + iz as f32 * self.cell_m;
                let d = dist(wx, wz);
                if d >= reach {
                    continue;
                }
                // Full at the outline, holding near it, then a smooth tail out to `reach`.
                let k = 1.0 - m51_smoothstep(0.0, reach, d.max(0.0));
                let i = iz * self.width + ix;
                // The strongest occluder wins (no compounding), so hedgerow pieces laid
                // end to end and road segments leave no dark beads at their joints.
                self.ao[i] = self.ao[i].min(1.0 - profile.strength * k).max(CONTACT_AO_FLOOR);
                self.trample[i] = self.trample[i].max(profile.trample * k);
            }
        }
    }
}

/// Signed distance from `(px, pz)` to an oriented rectangle.
fn oriented_box_distance(px: f32, pz: f32, cx: f32, cz: f32, t: [f32; 2], half_len: f32, half_depth: f32) -> f32 {
    let (dx, dz) = (px - cx, pz - cz);
    let u = (dx * t[0] + dz * t[1]).abs() - half_len.max(0.05);
    let v = (dx * -t[1] + dz * t[0]).abs() - half_depth.max(0.05);
    let outside = (u.max(0.0).powi(2) + v.max(0.0).powi(2)).sqrt();
    outside + u.max(v).min(0.0)
}

/// Distance from `(px, pz)` to the segment `a..b`.
fn segment_distance(px: f32, pz: f32, a: [f32; 2], b: [f32; 2]) -> f32 {
    let (vx, vz) = (b[0] - a[0], b[1] - a[1]);
    let len2 = vx * vx + vz * vz;
    let t = if len2 > 1e-8 { (((px - a[0]) * vx + (pz - a[1]) * vz) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (qx, qz) = (a[0] + vx * t - px, a[1] + vz * t - pz);
    (qx * qx + qz * qz).sqrt()
}

/// Bake ground contact occlusion for every wall, hedge, fence and cottage of the cover
/// grid, every building, tree and rock among the placed entities, and the verges of
/// road splines. The terrain mesh multiplies the shade into its vertex relief and
/// carries the trampled share to the shader ([`encode_contact_shade`]).
pub fn prop_contact_occlusion(map: &ScenarioMap) -> ContactAoField {
    let hf = &map.heightfield;
    let cell = if hf.cell_size.is_finite() && hf.cell_size > 0.0 { hf.cell_size } else { 1.0 };
    let half_w = (hf.width.max(2) - 1) as f32 * cell * 0.5;
    let half_h = (hf.height.max(2) - 1) as f32 * cell * 0.5;
    let has_props = !map.cover.objects.is_empty()
        || !map.placed_entities.is_empty()
        || map.terrain_splines.iter().any(|s| spline_is_road(&s.texture_stem));
    if !has_props || !half_w.is_finite() || !half_h.is_finite() {
        return ContactAoField::empty();
    }
    let step = CONTACT_AO_CELL_M;
    let width = ((2.0 * half_w / step).ceil() as usize + 1).clamp(2, 4097);
    let height = ((2.0 * half_h / step).ceil() as usize + 1).clamp(2, 4097);
    let mut field = ContactAoField {
        origin_x: -half_w,
        origin_z: -half_h,
        cell_m: step,
        width,
        height,
        ao: vec![1.0; width * height],
        trample: vec![0.0; width * height],
    };
    let mut covered: HashSet<u32> = HashSet::new();
    for o in &map.cover.objects {
        covered.insert(o.entity_id);
        let profile = if o.blocks_infantry {
            CONTACT_HEDGEROW
        } else if o.level >= 2 {
            CONTACT_HEAVY
        } else {
            CONTACT_LIGHT
        };
        let t = [o.tangent_x, o.tangent_z];
        let (hl, hd) = (o.half_len.clamp(0.05, 40.0), o.half_depth.clamp(0.05, 20.0));
        field.stamp(o.x, o.z, hl.max(hd), profile, |x, z| oriented_box_distance(x, z, o.x, o.z, t, hl, hd));
    }
    for e in &map.placed_entities {
        if covered.contains(&e.id) {
            continue;
        }
        let Some((profile, radius)) = contact_profile_for_entity(&e.ebp_name) else {
            continue;
        };
        let (cx, cz) = (e.pos[0], e.pos[2]);
        field.stamp(cx, cz, radius, profile, |x, z| ((x - cx).powi(2) + (z - cz).powi(2)).sqrt() - radius);
    }
    for spline in map.terrain_splines.iter().filter(|s| spline_is_road(&s.texture_stem)) {
        // M80: the verge follows the ribbon's drawn curve, not the chords between its
        // control points (they cut up to 3 m inside a bend).
        let centreline = subdivide_spline(&spline.points, RIBBON_MAX_SEGMENT * 2.0);
        for pair in centreline.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let hw = ribbon_half_width(0.5 * (a.width + b.width));
            let (pa, pb) = ([a.x, a.z], [b.x, b.z]);
            let (cx, cz) = (0.5 * (a.x + b.x), 0.5 * (a.z + b.z));
            let half_span = 0.5 * ((b.x - a.x).powi(2) + (b.z - a.z).powi(2)).sqrt();
            // The verge starts at the ribbon edge; the road surface itself stays clean.
            field.stamp(cx, cz, half_span + hw, CONTACT_VERGE, |x, z| {
                let d = segment_distance(x, z, pa, pb) - hw;
                if d < 0.0 { CONTACT_VERGE.reach_m } else { d }
            });
        }
    }
    field
}


/// One batched road ribbon or ground decal, ready to upload.
pub struct OverlayBatch {
    pub texture_stem: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
    pub diffuse_rgba: Vec<u8>,
    pub diffuse_width: u32,
    pub diffuse_height: u32,
    pub normal_rgba: Vec<u8>,
    pub normal_width: u32,
    pub normal_height: u32,
    /// Bevy PBR metallic-roughness RGBA8 texture (G = perceptual roughness, B = metallic = 0).
    metallic_roughness_rgba: Vec<u8>,
    metallic_roughness_width: u32,
    metallic_roughness_height: u32,
    /// False when every diffuse texel is opaque and no coverage mask survived.
    diffuse_has_coverage: bool,
}

/// One translucent water sheet, already clipped to the playable rect. Corners are
/// shared between the cells of a basin, so depth and shoreline blend smoothly.
struct WaterSheet {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    /// `r` = depth / [`WATER_DEEP_M`] (also places the edge wash, [`water_foam_strength`]),
    /// `g` = shoreline (1 on the bank edge, fading over [`WATER_SHORE_FADE_M`]; calms the
    /// chop), `b` = walkable ford (1 up to [`WATER_FORD_MAX_M`]),
    /// `a` = edge (M81, [`water_edge_alpha`]): 0.5 at the waterline and at an open edge,
    /// 1 where the sheet has its full opacity, under 0.5 over ground above the plane.
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

pub struct PreloadedTerrainOverlays {
    pub ribbons: Vec<OverlayBatch>,
    pub decals: Vec<OverlayBatch>,
    /// Reflective sheets at each `H2OE` mark whose basin actually dips below
    /// that mark. Empty when the scenario has no water.
    water: Vec<WaterSheet>,
    /// Wind and tint of the animated water on this map.
    water_params: Coh2WaterGpuParams,
}

/// Flood step. Fine enough that a stream bank stops the sheet within a cell.
const WATER_CELL_M: f32 = 2.0;
/// A cell is wet when the heightfield is at or below the mark plus this, and it
/// touches a heightfield vertex the mark's water reaches ([`MarkVertexReach`]). The
/// slack only widens the sheet up the bank; it never decides which basin connects.
const WATER_SURFACE_SLACK_M: f32 = 0.12;
/// A mark standing on the bank still seeds the basin beside it, up to this far away.
const WATER_SEED_SEARCH_M: f32 = 6.0;
/// Lift off the bed so the sheet does not z-fight the shoreline triangles.
const WATER_LIFT_M: f32 = 0.035;
/// Water this deep (m) or more takes the full deep-channel tint.
pub const WATER_DEEP_M: f32 = 1.6;
/// Water up to this deep (m) is a walkable ford: clearer, sandier, calmer.
pub const WATER_FORD_MAX_M: f32 = 0.7;
/// The shore's damping of the chop fades out this far (m) from the bank into the water.
pub const WATER_SHORE_FADE_M: f32 = 4.0;
/// M82: the soft wash at the water's edge is strongest where the water is this deep (m)...
pub const WATER_FOAM_PEAK_M: f32 = 0.06;
/// ...and gone where it is this deep.
pub const WATER_FOAM_REACH_M: f32 = 0.24;
/// Share of the map's foam strength (`Coh2WaterGpuParams::foam.w`) the wash may reach.
pub const WATER_FOAM_STRENGTH: f32 = 0.4;
/// M86: light lost per metre of water on its way up from the bed (red, green, blue): red
/// goes first, so a bank turns olive as it drops away.
pub const WATER_ABSORB_PER_M: [f32; 3] = [0.9, 0.3, 0.2];
/// M86: what water mirrors seen from straight above. Real water has 0.02; a camera that
/// always looks down would never see the sky in that.
pub const WATER_F0: f32 = 0.06;
/// M86: perceptual roughness of the open surface under the ripples one can see.
pub const WATER_ROUGHNESS: f32 = 0.07;
/// Soaked ground reaches this far (m) up the bank from the waterline.
pub const WATER_BANK_REACH_M: f32 = 6.0;
/// The bank dries out over this much height (m) above the water plane.
pub const WATER_BANK_RISE_M: f32 = 1.4;
/// Linear rgb + alpha of a shallow ford (sandy, muddy, see-through).
pub const WATER_SHALLOW_RGBA: [f32; 4] = [0.105, 0.092, 0.060, 0.32];
/// Linear rgb + alpha of a deep, impassable channel (dark slate blue).
pub const WATER_DEEP_RGBA: [f32; 4] = [0.010, 0.026, 0.038, 0.88];
/// Shallower than this (m) a blast throws mud, not a water splash.
pub const WATER_SPLASH_MIN_DEPTH_M: f32 = 0.08;
/// M81: each flood cell is drawn as this many quads a side, so the sheet has a vertex on
/// every heightfield vertex of a ranked map (1 m) and its depth follows the bed.
const WATER_MESH_SUB: usize = 2;
/// Spacing (m) of the water sheet's vertices.
pub const WATER_MESH_STEP_M: f32 = WATER_CELL_M / WATER_MESH_SUB as f32;
/// M81: the sheet is fully clear at the waterline and takes its full opacity where the
/// water is this deep (m): the bank shows through the last hand of water, so the shore
/// is a soft wet edge and not the outline of the sheet's triangles.
pub const WATER_EDGE_SOFT_DEPTH_M: f32 = 0.25;
/// M81: where a sheet stops over ground that is still under the plane (the flood's own
/// limit, not a bank), it fades out over this distance (m) instead of ending in a line.
pub const WATER_OPEN_EDGE_FADE_M: f32 = 2.0;
/// Depth (m) at a sheet's edge past which that edge is open water and not a bank.
const WATER_OPEN_EDGE_MIN_DEPTH_M: f32 = 0.03;
/// M81: blend-sort bias of the water sheets. Bevy draws blended meshes back to front by
/// distance plus this bias, and every overlay and sheet sits at the origin, so the bias
/// alone orders them: water after the road ribbons and decals, which therefore lie under
/// it and take its tint. At the ribbons' own 2.0 the order was a coin toss, and a pebble
/// road through a ford drew over the water.
pub const WATER_DEPTH_BIAS: f32 = 3.0;
/// Blend-sort bias of the road ribbons (under the water, over the decals).
pub const ROAD_RIBBON_DEPTH_BIAS: f32 = 2.0;
/// Blend-sort bias of the terrain decals.
pub const DECAL_DEPTH_BIAS: f32 = 1.0;
/// M85: each road and decal batch lies this much over the one before it. All of them stand at
/// the origin, so with one bias between them the renderer laid them in any order, and in
/// another one the next frame.
const OVERLAY_BIAS_STEP: f32 = 0.001;
/// Blend-sort bias of the splats of a structure's ground stamp: over the map's own decals and
/// under its roads, where retail composes them.
pub(crate) const STAMP_SPLATS_DEPTH_BIAS: f32 = DECAL_DEPTH_BIAS + 0.4;
/// Blend-sort bias of a ground stamp's paths and duckboards: over the map's roads, under the
/// water.
pub(crate) const STAMP_STRIPS_DEPTH_BIAS: f32 = ROAD_RIBBON_DEPTH_BIAS + 0.4;

/// `base` for the `i`-th sheet that shares it, up to 0.3 over it.
fn overlay_bias(base: f32, i: usize) -> f32 {
    base + OVERLAY_BIAS_STEP * (i % 300) as f32
}
/// M81: a submerged road or decal vertex stays this far (m) under the water sheet.
pub const SUBMERGED_OVERLAY_CLEAR_M: f32 = 0.02;
/// Least lift (m) of a submerged road or decal vertex off the bed.
const SUBMERGED_OVERLAY_MIN_LIFT_M: f32 = 0.012;
/// Share of its opacity a road keeps on the bed of water [`WATER_FORD_MAX_M`] deep or
/// deeper: it fades into the river instead of running on as a bright strip.
pub const SUBMERGED_OVERLAY_DEEP_ALPHA: f32 = 0.40;
/// Share of its brightness a soaked road or decal keeps (wet stone is darker).
pub const SUBMERGED_OVERLAY_WET_SHADE: f32 = 0.72;

/// The flooded cells of a map's water basins on the [`WATER_CELL_M`] grid over the
/// playable rect.
#[derive(Clone, Debug, Default)]
pub struct WaterCells {
    nx: usize,
    nz: usize,
    half_x: f32,
    half_z: f32,
    /// Plane height (the basin's mark) of each flooded cell; `NaN` when dry.
    plane: Vec<f32>,
    /// M82: plane height of each cell the drawn sheets cover: the flooded cells plus the
    /// islands their basins enclose ([`water_sheet_cells`]); `NaN` elsewhere.
    sheet: Vec<f32>,
    /// Per basin: its mark height and its cells.
    pub(crate) basins: Vec<(f32, Vec<(usize, usize)>)>,
}

impl WaterCells {
    /// No basin floods anything.
    pub fn is_dry(&self) -> bool {
        self.basins.is_empty()
    }

    fn index(&self, ix: usize, iz: usize) -> usize {
        iz * self.nx + ix
    }

    fn cell_at(&self, x: f32, z: f32) -> Option<(usize, usize)> {
        if self.nx == 0 || self.nz == 0 {
            return None;
        }
        let ix = ((x + self.half_x) / WATER_CELL_M).floor();
        let iz = ((z + self.half_z) / WATER_CELL_M).floor();
        if !(ix >= 0.0 && iz >= 0.0 && ix < self.nx as f32 && iz < self.nz as f32) {
            return None;
        }
        Some((ix as usize, iz as usize))
    }

    /// The water plane over `(x, z)`, when that spot is flooded.
    pub fn plane_at(&self, x: f32, z: f32) -> Option<f32> {
        let (ix, iz) = self.cell_at(x, z)?;
        let y = self.plane[self.index(ix, iz)];
        y.is_finite().then_some(y)
    }

    /// M82: height of the drawn water sheet over `(x, z)` (its plane plus the sheet's
    /// lift), when that spot is flooded. The fog and territory sheets ride over it.
    ///
    /// A sheet's last vertices lie on its cells' borders, so a spot on a border is under
    /// the sheet when any cell sharing it is.
    pub fn surface_at(&self, x: f32, z: f32) -> Option<f32> {
        const BORDER_M: f32 = 0.01;
        let mut top: Option<f32> = None;
        for (dx, dz) in [(-BORDER_M, -BORDER_M), (BORDER_M, -BORDER_M), (-BORDER_M, BORDER_M), (BORDER_M, BORDER_M)] {
            let Some((ix, iz)) = self.cell_at(x + dx, z + dz) else { continue };
            let plane = self.sheet.get(self.index(ix, iz)).copied().unwrap_or(f32::NAN);
            if plane.is_finite() {
                top = Some(top.map_or(plane, |t| t.max(plane)));
            }
        }
        top.map(|plane| plane + WATER_LIFT_M)
    }

    /// Water depth (m) at `(x, z)`: the plane over it minus the ground. `None` when dry.
    pub fn depth_at(&self, map: &ScenarioMap, x: f32, z: f32) -> Option<f32> {
        let y = self.plane_at(x, z)?;
        let h = map.heightfield.sample_world(x, z);
        h.is_finite().then(|| (y - h).max(0.0))
    }
}

/// The heightfield vertices one `H2OE` mark's water reaches: a 4-connected flood over
/// the retail vertex grid (1 m on every ranked map) from the wet vertex nearest the
/// mark, through vertices strictly under the plane. Retail floods this grid, so a
/// bank only a few centimetres over the plane holds the water back.
///
/// BUG-250: Whiteball Express's pond (plane 10.70 m, bed 9.85 m at the mark) is held
/// by a 10.725 m rim at (-230, -63); behind it the four west bases lie flat at 10.00 m.
/// The 2 m cell flood alone, with its 0.12 m bank slack, poured over that rim and
/// sheeted water across 6900 cells of base ground.
struct MarkVertexReach {
    width: usize,
    height: usize,
    cell_size: f32,
    half_w: f32,
    half_h: f32,
    reached: Vec<bool>,
}

impl MarkVertexReach {
    fn flood(map: &ScenarioMap, mark: &poz2_map::WaterMark) -> Option<Self> {
        let hf = &map.heightfield;
        let (w, h, cs) = (hf.width, hf.height, hf.cell_size);
        if w < 2 || h < 2 || !(cs.is_finite() && cs > 0.0) || hf.heights.len() < w * h {
            return None;
        }
        let half_w = (w - 1) as f32 * cs * 0.5;
        let half_h = (h - 1) as f32 * cs * 0.5;
        let under = |i: usize| hf.heights[i].is_finite() && hf.heights[i] < mark.y;
        // Seed: the wet vertex nearest the mark, within the search radius.
        let gx = (mark.x + half_w) / cs;
        let gz = (mark.z + half_h) / cs;
        let r = (WATER_SEED_SEARCH_M / cs).ceil() as i64;
        let (cx, cz) = (gx.round() as i64, gz.round() as i64);
        let mut seed: Option<(f32, usize)> = None;
        for z in (cz - r)..=(cz + r) {
            for x in (cx - r)..=(cx + r) {
                if x < 0 || z < 0 || x >= w as i64 || z >= h as i64 {
                    continue;
                }
                let i = z as usize * w + x as usize;
                let d2 = (x as f32 - gx).powi(2) + (z as f32 - gz).powi(2);
                if d2 * cs * cs <= WATER_SEED_SEARCH_M * WATER_SEED_SEARCH_M
                    && under(i)
                    && seed.is_none_or(|(bd, _)| d2 < bd)
                {
                    seed = Some((d2, i));
                }
            }
        }
        let (_, start) = seed?;
        let mut reached = vec![false; w * h];
        reached[start] = true;
        let mut queue = VecDeque::from([start]);
        while let Some(i) = queue.pop_front() {
            let (x, z) = (i % w, i / w);
            let mut visit = |j: usize| {
                if !reached[j] && under(j) {
                    reached[j] = true;
                    queue.push_back(j);
                }
            };
            if x > 0 {
                visit(i - 1);
            }
            if x + 1 < w {
                visit(i + 1);
            }
            if z > 0 {
                visit(i - w);
            }
            if z + 1 < h {
                visit(i + w);
            }
        }
        Some(Self { width: w, height: h, cell_size: cs, half_w, half_h, reached })
    }

    /// Any reached vertex lies in the square `[x0, x1] x [z0, z1]`; when the grid is
    /// coarser than the square, the vertex nearest its centre decides.
    fn touches(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> bool {
        let to_grid = |v: f32, half: f32| (v + half) / self.cell_size;
        let (gx0, gx1) = (to_grid(x0, self.half_w).ceil(), to_grid(x1, self.half_w).floor());
        let (gz0, gz1) = (to_grid(z0, self.half_h).ceil(), to_grid(z1, self.half_h).floor());
        let max_x = (self.width - 1) as f32;
        let max_z = (self.height - 1) as f32;
        if gx0 <= gx1 && gz0 <= gz1 {
            if gx1 < 0.0 || gz1 < 0.0 || gx0 > max_x || gz0 > max_z {
                return false;
            }
            let (ax, bx) = (gx0.max(0.0) as usize, gx1.min(max_x) as usize);
            let (az, bz) = (gz0.max(0.0) as usize, gz1.min(max_z) as usize);
            return (az..=bz).any(|z| (ax..=bx).any(|x| self.reached[z * self.width + x]));
        }
        let cx = to_grid((x0 + x1) * 0.5, self.half_w).round();
        let cz = to_grid((z0 + z1) * 0.5, self.half_h).round();
        if !(cx >= 0.0 && cz >= 0.0 && cx <= max_x && cz <= max_z) {
            return false;
        }
        self.reached[cz as usize * self.width + cx as usize]
    }
}

/// Flood every `H2OE` basin of `map`. Each mark floods only its own nearest-mark
/// region, only where the ground is below that mark, and only cells touching the
/// heightfield vertices its water reaches ([`MarkVertexReach`]), so Faymonville's
/// 20 m pond cannot pour into the 15 m stream across a saddle and Whiteball
/// Express's pond cannot spill over its rim onto the west bases.
pub fn flood_water_cells(map: &ScenarioMap) -> WaterCells {
    let marks = map.water_marks();
    flood_water_cells_from_marks(map, &marks)
}

/// [`flood_water_cells`] for given water marks.
fn flood_water_cells_from_marks(map: &ScenarioMap, marks: &[poz2_map::WaterMark]) -> WaterCells {
    if marks.is_empty() {
        return WaterCells::default();
    }
    let pw = map.info.playable_width;
    let ph = map.info.playable_height;
    if !(pw.is_finite() && ph.is_finite()) || pw < 4.0 || ph < 4.0 {
        return WaterCells::default();
    }
    let half_x = pw * 0.5;
    let half_z = ph * 0.5;
    let nx = (pw / WATER_CELL_M).floor() as usize;
    let nz = (ph / WATER_CELL_M).floor() as usize;
    if nx < 2 || nz < 2 {
        return WaterCells::default();
    }

    let center = |ix: usize, iz: usize| -> (f32, f32) {
        (
            -half_x + (ix as f32 + 0.5) * WATER_CELL_M,
            -half_z + (iz as f32 + 0.5) * WATER_CELL_M,
        )
    };
    let owner = |x: f32, z: f32| -> usize {
        let mut best = 0usize;
        let mut best_d = f32::MAX;
        for (i, mark) in marks.iter().enumerate() {
            let d = (mark.x - x) * (mark.x - x) + (mark.z - z) * (mark.z - z);
            if d < best_d {
                best_d = d;
                best = i;
            }
        }
        best
    };
    let reach: Vec<Option<MarkVertexReach>> =
        marks.iter().map(|mark| MarkVertexReach::flood(map, mark)).collect();
    let wet = |mark_i: usize, ix: usize, iz: usize| -> bool {
        let (x, z) = center(ix, iz);
        if owner(x, z) != mark_i {
            return false;
        }
        let h = map.heightfield.sample_world(x, z);
        let half = WATER_CELL_M * 0.5;
        h.is_finite()
            && h <= marks[mark_i].y + WATER_SURFACE_SLACK_M
            && reach[mark_i]
                .as_ref()
                .is_some_and(|r| r.touches(x - half, z - half, x + half, z + half))
    };

    let mut out = WaterCells {
        nx,
        nz,
        half_x,
        half_z,
        plane: vec![f32::NAN; nx * nz],
        sheet: Vec::new(),
        basins: Vec::new(),
    };
    // `reach` already says which water connects, over the whole heightfield: a basin whose
    // mark lies just outside the playable square (Redball Express's pier) or that joins its
    // mark only out there (Nordwind's harbour) still floods what the player sees of it.
    for (mi, mark) in marks.iter().enumerate() {
        if !mark.x.is_finite() || !mark.y.is_finite() || !mark.z.is_finite() {
            continue;
        }
        let cells: Vec<(usize, usize)> =
            (0..nz).flat_map(|iz| (0..nx).map(move |ix| (ix, iz))).filter(|&(ix, iz)| wet(mi, ix, iz)).collect();
        if cells.is_empty() {
            continue;
        }
        for &(ix, iz) in &cells {
            out.plane[iz * nx + ix] = mark.y;
        }
        out.basins.push((mark.y, cells));
    }
    let mut sheet = out.plane.clone();
    for (plane, cells) in &out.basins {
        for (ix, iz) in water_sheet_cells(map, &out, *plane, cells) {
            sheet[iz * nx + ix] = *plane;
        }
    }
    out.sheet = sheet;
    out
}

/// Per-basin water sheets (see [`flood_water_cells`]).
fn build_water_sheets(map: &ScenarioMap) -> Vec<WaterSheet> {
    build_water_sheets_from(map, &flood_water_cells(map))
}

/// [`build_water_sheets`] over cells flooded already.
fn build_water_sheets_from(map: &ScenarioMap, cells: &WaterCells) -> Vec<WaterSheet> {
    cells
        .basins
        .iter()
        .filter_map(|(plane, basin)| water_sheet_from_cells(map, cells, *plane, basin))
        .collect()
}

/// M81: the share (0..1) of its opacity the water keeps for a sheet's `edge` value (the
/// mesh colour's alpha): none up to 0.5 (the waterline, or an open edge of the sheet),
/// all of it at 1, eased between. The CPU mirror of the water shader's edge fade.
pub fn water_edge_alpha(edge: f32) -> f32 {
    smoother_step(0.5, 1.0, edge)
}

/// M82: CPU mirror of the water shader's edge wash: how much of the foam colour is mixed
/// into water `depth_m` deep, for a map foam strength `foam_strength`
/// (`Coh2WaterGpuParams::foam.w`) and a lace noise value `lace` in `0..=1`.
///
/// It depends on the depth of the bed alone, rises from nothing at the waterline to a
/// faint peak at [`WATER_FOAM_PEAK_M`] and is gone by [`WATER_FOAM_REACH_M`]. Before M82
/// the foam was a 0.55-strength white band that also followed the outline of the sheet's
/// 2 m flood cells (its `shore` value), so every bank and the whole of a shallow ford
/// wore a thick, stair-stepped white border.
pub fn water_foam_strength(depth_m: f32, foam_strength: f32, lace: f32) -> f32 {
    let wash = smoother_step(0.0, WATER_FOAM_PEAK_M, depth_m)
        * (1.0 - smoother_step(WATER_FOAM_PEAK_M, WATER_FOAM_REACH_M, depth_m));
    foam_strength * WATER_FOAM_STRENGTH * wash * (0.5 + 0.5 * lace.clamp(0.0, 1.0))
}

/// M82: opacity the edge wash shows on screen for water `depth_m` deep: its strength
/// ([`water_foam_strength`]) times the sheet's own fade toward the waterline
/// ([`water_edge_alpha`]), which the shader applies last.
pub fn water_foam_alpha(depth_m: f32, foam_strength: f32, lace: f32) -> f32 {
    water_foam_strength(depth_m, foam_strength, lace) * water_edge_alpha(water_edge_value(depth_m, f32::MAX))
}

/// M82: the cells of one basin's sheet: its flooded cells plus the islands it encloses.
///
/// A flood cell is dry when the ground at its centre stands over the plane, so a sandbar
/// or a rock in mid-river left a square hole in the sheet. The sheet's edge round that
/// hole was then an "open edge" over ground still under water and faded out over
/// [`WATER_OPEN_EDGE_FADE_M`]: a clear, straight-sided patch several metres across in
/// the middle of the river. With the hole filled, the sheet is one unbroken surface and
/// the water runs up to the island's true waterline, where its depth alone thins it out
/// ([`water_edge_value`]); the part of the sheet inside the island lies under the ground
/// and is never seen.
///
/// Only true islands are filled: a group of enclosed dry cells is left open when another
/// basin floods one of them, or when the ground at one of their centres is under the
/// plane, since the flood held that ground back on purpose (a rim the water does not
/// cross, BUG-250, or another mark's water).
fn water_sheet_cells(
    map: &ScenarioMap,
    grid: &WaterCells,
    plane: f32,
    cells: &[(usize, usize)],
) -> Vec<(usize, usize)> {
    let mut filled = cells.to_vec();
    if cells.is_empty() {
        return filled;
    }
    let own: HashSet<(usize, usize)> = cells.iter().copied().collect();
    let (mut x0, mut z0, mut x1, mut z1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for &(ix, iz) in cells {
        x0 = x0.min(ix);
        z0 = z0.min(iz);
        x1 = x1.max(ix);
        z1 = z1.max(iz);
    }
    // The basin's box with a one-cell margin, which is outside by definition: whatever
    // dry cell the outside cannot reach through a shared side is enclosed.
    let (w, h) = (x1 - x0 + 3, z1 - z0 + 3);
    let is_own = |bx: usize, bz: usize| -> bool {
        bx >= 1 && bz >= 1 && own.contains(&(x0 + bx - 1, z0 + bz - 1))
    };
    let neighbours = |bx: usize, bz: usize| -> [Option<(usize, usize)>; 4] {
        [
            (bx > 0).then(|| (bx - 1, bz)),
            (bx + 1 < w).then(|| (bx + 1, bz)),
            (bz > 0).then(|| (bx, bz - 1)),
            (bz + 1 < h).then(|| (bx, bz + 1)),
        ]
    };
    let mut seen = vec![false; w * h];
    let mut queue = VecDeque::from([(0usize, 0usize)]);
    seen[0] = true;
    while let Some((bx, bz)) = queue.pop_front() {
        for (nx, nz) in neighbours(bx, bz).into_iter().flatten() {
            if !seen[nz * w + nx] && !is_own(nx, nz) {
                seen[nz * w + nx] = true;
                queue.push_back((nx, nz));
            }
        }
    }
    let is_island = |ix: usize, iz: usize| -> bool {
        if ix >= grid.nx || iz >= grid.nz || grid.plane[grid.index(ix, iz)].is_finite() {
            return false;
        }
        let x = -grid.half_x + (ix as f32 + 0.5) * WATER_CELL_M;
        let z = -grid.half_z + (iz as f32 + 0.5) * WATER_CELL_M;
        let ground = map.heightfield.sample_world(x, z);
        ground.is_finite() && ground > plane
    };
    for sz in 1..h - 1 {
        for sx in 1..w - 1 {
            if seen[sz * w + sx] || is_own(sx, sz) {
                continue;
            }
            // One enclosed group of dry cells: filled as a whole or not at all.
            let mut group = vec![(sx, sz)];
            let mut island = true;
            seen[sz * w + sx] = true;
            let mut next = 0;
            while next < group.len() {
                let (bx, bz) = group[next];
                next += 1;
                island &= is_island(x0 + bx - 1, z0 + bz - 1);
                for (nx, nz) in neighbours(bx, bz).into_iter().flatten() {
                    if !seen[nz * w + nx] && !is_own(nx, nz) {
                        seen[nz * w + nx] = true;
                        group.push((nx, nz));
                    }
                }
            }
            if island {
                filled.extend(group.into_iter().map(|(bx, bz)| (x0 + bx - 1, z0 + bz - 1)));
            }
        }
    }
    filled
}

/// The sheet's `edge` value for water `signed_depth_m` deep (negative: ground above the
/// plane) that is `open_edge_m` from an open edge of its sheet.
fn water_edge_value(signed_depth_m: f32, open_edge_m: f32) -> f32 {
    let by_depth = 0.5 + 0.5 * (signed_depth_m / WATER_EDGE_SOFT_DEPTH_M).clamp(-1.0, 1.0);
    let by_edge = 0.5 + 0.5 * (open_edge_m / WATER_OPEN_EDGE_FADE_M).clamp(0.0, 1.0);
    by_depth.min(by_edge)
}

/// Distance of every lattice vertex from the nearest of `seeds`, walking the sheet's own
/// vertices: 10 a straight step and 14 a diagonal one (so 10 is one
/// [`WATER_MESH_STEP_M`]). `u32::MAX` where no seed reaches within `limit`.
fn water_lattice_distance(
    verts: &[(usize, usize)],
    vertex_id: &HashMap<(usize, usize), u32>,
    seeds: impl IntoIterator<Item = usize>,
    limit: u32,
) -> Vec<u32> {
    use std::cmp::Reverse;
    let mut dist = vec![u32::MAX; verts.len()];
    let mut heap = std::collections::BinaryHeap::new();
    for i in seeds {
        dist[i] = 0;
        heap.push(Reverse((0u32, i)));
    }
    while let Some(Reverse((d, i))) = heap.pop() {
        if d > dist[i] || d >= limit {
            continue;
        }
        let (vx, vz) = verts[i];
        for (dx, dz, cost) in [
            (-1i64, 0i64, 10u32),
            (1, 0, 10),
            (0, -1, 10),
            (0, 1, 10),
            (-1, -1, 14),
            (1, -1, 14),
            (-1, 1, 14),
            (1, 1, 14),
        ] {
            let (nx, nz) = (vx as i64 + dx, vz as i64 + dz);
            if nx < 0 || nz < 0 {
                continue;
            }
            let Some(&j) = vertex_id.get(&(nx as usize, nz as usize)) else { continue };
            let (j, next) = (j as usize, d + cost);
            if next < dist[j] {
                dist[j] = next;
                heap.push(Reverse((next, j)));
            }
        }
    }
    dist
}

/// Ford factor of a water depth: 1 up to [`WATER_FORD_MAX_M`] * 0.7, 0 past 1.3x it.
pub fn water_ford_factor(depth_m: f32) -> f32 {
    1.0 - smoother_step(WATER_FORD_MAX_M * 0.7, WATER_FORD_MAX_M * 1.3, depth_m.max(0.0))
}

/// CPU mirror of the water shader's cover (M86): what a sheet of opacity `body` hides of its
/// bed when `ndv` is the cosine between its normal and the eye. Grazing water is a mirror.
#[cfg(test)]
pub fn water_cover(body: f32, ndv: f32) -> f32 {
    let fresnel = WATER_F0 + (1.0 - WATER_F0) * (1.0 - ndv.clamp(0.0, 1.0)).powi(5);
    1.0 - (1.0 - body.clamp(0.0, 1.0)) * (1.0 - fresnel)
}

/// CPU mirror of the water shader's body colour (before ripples, Fresnel and foam)
/// for a water depth in metres: sandy, see-through fords to opaque dark slate channels.
pub fn water_surface_tint(depth_m: f32, params: &Coh2WaterGpuParams) -> [f32; 4] {
    let d01 = (depth_m.max(0.0) / WATER_DEEP_M).clamp(0.0, 1.0);
    let d = d01 * d01 * (3.0 - 2.0 * d01);
    let ford = water_ford_factor(depth_m);
    let through = Vec3::from_array(WATER_ABSORB_PER_M.map(|k| (-k * d01 * WATER_DEEP_M).exp()));
    let c = (params.shallow.truncate() * through).extend(params.shallow.w).lerp(params.deep, d);
    let lift = 1.0 + 0.12 * ford;
    let alpha = c.w * (1.0 - 0.15 * ford);
    [c.x * lift, c.y * lift, c.z * lift, alpha]
}

/// One basin's sheet: a lattice of shared vertices at the plane, [`WATER_MESH_STEP_M`]
/// apart, coloured with depth, shoreline, ford and edge factors for the water shader.
///
/// M81: the sheet used to be one quad per 2 m flood cell with a fixed diagonal, its
/// shoreline value a count of cells from the edge, and it kept 15% of its opacity (and
/// its foam) right up to its last triangle. Where shallow water met the bank that drew
/// the sheet's own outline: pale facets with hard, straight edges. Now the opacity falls
/// to nothing at the waterline by the real depth under each vertex ([`water_edge_value`]),
/// the shoreline distance is measured in metres over the lattice, and each quad is split
/// along the diagonal its values change least across. M82: dry cells a basin encloses are
/// part of its sheet too, so a river is one unbroken surface round its sandbars.
fn water_sheet_from_cells(
    map: &ScenarioMap,
    grid: &WaterCells,
    plane: f32,
    cells: &[(usize, usize)],
) -> Option<WaterSheet> {
    if cells.is_empty() {
        return None;
    }
    // M82: no holes inside a basin (see `water_sheet_cells`).
    let filled = water_sheet_cells(map, grid, plane, cells);
    let cells: &[(usize, usize)] = &filled;
    let sub = WATER_MESH_SUB;
    let vertex_xz = |vx: usize, vz: usize| -> (f32, f32) {
        (
            -grid.half_x + vx as f32 * WATER_MESH_STEP_M,
            -grid.half_z + vz as f32 * WATER_MESH_STEP_M,
        )
    };
    let own: HashSet<(usize, usize)> = cells.iter().copied().collect();
    let mut vertex_id: HashMap<(usize, usize), u32> = HashMap::new();
    let mut verts: Vec<(usize, usize)> = Vec::new();
    let mut quads: Vec<[u32; 4]> = Vec::with_capacity(cells.len() * sub * sub);
    for &(ix, iz) in cells {
        for sz in 0..sub {
            for sx in 0..sub {
                let mut id = |vx: usize, vz: usize| -> u32 {
                    *vertex_id.entry((vx, vz)).or_insert_with(|| {
                        verts.push((vx, vz));
                        (verts.len() - 1) as u32
                    })
                };
                let (vx, vz) = (ix * sub + sx, iz * sub + sz);
                quads.push([id(vx, vz), id(vx + 1, vz), id(vx, vz + 1), id(vx + 1, vz + 1)]);
            }
        }
    }
    // The flood cells a lattice vertex touches: one inside a cell, two on a cell's edge,
    // four on a cell's corner. `(edge, bank)`: it touches a cell outside this basin, and
    // that cell is on the map (a bank or other ground, not the playable rect's border).
    let cell_span = |v: usize| -> (i64, i64) {
        let c = (v / sub) as i64;
        if v.is_multiple_of(sub) { (c - 1, c) } else { (c, c) }
    };
    let touches = |vx: usize, vz: usize| -> (bool, bool) {
        let ((x0, x1), (z0, z1)) = (cell_span(vx), cell_span(vz));
        let (mut edge, mut bank) = (false, false);
        for cz in z0..=z1 {
            for cx in x0..=x1 {
                let on_map = cx >= 0 && cz >= 0 && (cx as usize) < grid.nx && (cz as usize) < grid.nz;
                if !(on_map && own.contains(&(cx as usize, cz as usize))) {
                    edge = true;
                    bank |= on_map;
                }
            }
        }
        (edge, bank)
    };
    let signed_depth: Vec<f32> = verts
        .iter()
        .map(|&(vx, vz)| {
            let (x, z) = vertex_xz(vx, vz);
            let ground = map.heightfield.sample_world(x, z);
            if ground.is_finite() { plane - ground } else { 0.0 }
        })
        .collect();
    let edges: Vec<(bool, bool)> = verts.iter().map(|&(vx, vz)| touches(vx, vz)).collect();
    // Shoreline: metres from the sheet's edge, for the calmer chop near the bank.
    let shore_limit = (WATER_SHORE_FADE_M / WATER_MESH_STEP_M * 10.0).ceil() as u32 + 14;
    let shore_dist = water_lattice_distance(
        &verts,
        &vertex_id,
        (0..verts.len()).filter(|&i| edges[i].0),
        shore_limit,
    );
    // Open edges: the sheet stops, but the ground there is still under the plane.
    let open_limit = (WATER_OPEN_EDGE_FADE_M / WATER_MESH_STEP_M * 10.0).ceil() as u32 + 14;
    let open_dist = water_lattice_distance(
        &verts,
        &vertex_id,
        (0..verts.len()).filter(|&i| edges[i].1 && signed_depth[i] > WATER_OPEN_EDGE_MIN_DEPTH_M),
        open_limit,
    );
    let metres = |cost: u32| if cost == u32::MAX { f32::MAX } else { cost as f32 * 0.1 * WATER_MESH_STEP_M };
    let y = plane + WATER_LIFT_M;
    let mut positions = Vec::with_capacity(verts.len());
    let mut uvs = Vec::with_capacity(verts.len());
    let mut colors = Vec::with_capacity(verts.len());
    for (i, &(vx, vz)) in verts.iter().enumerate() {
        let (x, z) = vertex_xz(vx, vz);
        positions.push([x, y, z]);
        uvs.push([x / 8.0, z / 8.0]);
        let depth = signed_depth[i].max(0.0);
        let shore = (1.0 - metres(shore_dist[i]) / WATER_SHORE_FADE_M).clamp(0.0, 1.0);
        colors.push([
            (depth / WATER_DEEP_M).clamp(0.0, 1.0),
            shore,
            water_ford_factor(depth),
            water_edge_value(signed_depth[i], metres(open_dist[i])),
        ]);
    }
    // Split each quad along the diagonal its edge and shoreline values change least
    // across, so a fade running diagonally over the lattice has no sawtooth.
    let weigh = |i: u32| -> f32 {
        let c: &[f32; 4] = &colors[i as usize];
        c[3] * 2.0 + c[1]
    };
    let mut indices = Vec::with_capacity(quads.len() * 6);
    for [a, b, c, d] in quads {
        if (weigh(a) - weigh(d)).abs() <= (weigh(b) - weigh(c)).abs() {
            indices.extend([a, c, d, a, d, b]);
        } else {
            indices.extend([a, c, b, b, c, d]);
        }
    }
    Some(WaterSheet {
        normals: vec![[0.0, 1.0, 0.0]; positions.len()],
        positions,
        uvs,
        colors,
        indices,
    })
}

fn water_sheet_mesh(sheet: WaterSheet) -> Mesh {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    );
    let n = sheet.positions.len();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, sheet.positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, sheet.normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, sheet.uvs);
    let colors = if sheet.colors.len() == n { sheet.colors } else { vec![[1.0, 0.0, 0.0, 1.0]; n] };
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(sheet.indices));
    mesh
}

/// Bank and bed wetness of a map's water, for the terrain shader.
pub struct WaterWetnessMask {
    /// RGBA8, row-major over `+z`: R = bank wetness, G = water depth / [`WATER_DEEP_M`]
    /// under a sheet, B = 0, A = 255. Empty when the map has no water.
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Shader `wet_rect`: `xy` = world corner, `zw` = 1 / size (zero when empty).
    pub rect: Vec4,
}

impl WaterWetnessMask {
    /// `(bank, bed)` at a world point, nearest texel (CPU check of what the GPU reads).
    pub fn sample(&self, x: f32, z: f32) -> (f32, f32) {
        if self.rgba.is_empty() || self.rect.z <= 0.0 || self.rect.w <= 0.0 {
            return (0.0, 0.0);
        }
        let u = (x - self.rect.x) * self.rect.z;
        let v = (z - self.rect.y) * self.rect.w;
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return (0.0, 0.0);
        }
        let ix = ((u * self.width as f32) as usize).min(self.width as usize - 1);
        let iz = ((v * self.height as f32) as usize).min(self.height as usize - 1);
        let o = (iz * self.width as usize + ix) * 4;
        (self.rgba[o] as f32 / 255.0, self.rgba[o + 1] as f32 / 255.0)
    }
}

/// The terrain shader's wetness mask: one texel per [`WATER_CELL_M`] flood cell over
/// the playable rect. Flooded cells are fully wet with their depth in G; dry cells
/// within [`WATER_BANK_REACH_M`] of the water are soaked by distance, drying out as
/// the bank rises [`WATER_BANK_RISE_M`] above the plane.
pub fn water_wetness_mask(map: &ScenarioMap) -> WaterWetnessMask {
    water_wetness_mask_from(map, &flood_water_cells(map))
}

fn water_wetness_mask_from(map: &ScenarioMap, cells: &WaterCells) -> WaterWetnessMask {
    if cells.is_dry() {
        return WaterWetnessMask {
            rgba: Vec::new(),
            width: 0,
            height: 0,
            rect: Vec4::ZERO,
        };
    }
    let (nx, nz) = (cells.nx, cells.nz);
    let reach = (WATER_BANK_REACH_M / WATER_CELL_M).ceil() as u32;
    // Breadth-first (8-neighbour) distance in cells from the water, carrying the
    // plane of the water each dry cell is nearest to.
    let mut dist = vec![u32::MAX; nx * nz];
    let mut plane = cells.plane.clone();
    let mut queue = VecDeque::new();
    for (i, d) in dist.iter_mut().enumerate() {
        if cells.plane[i].is_finite() {
            *d = 0;
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        if dist[i] >= reach {
            continue;
        }
        let (ix, iz) = (i % nx, i / nx);
        for dz in -1i64..=1 {
            for dx in -1i64..=1 {
                let (jx, jz) = (ix as i64 + dx, iz as i64 + dz);
                if (dx == 0 && dz == 0) || jx < 0 || jz < 0 || jx as usize >= nx || jz as usize >= nz {
                    continue;
                }
                let j = jz as usize * nx + jx as usize;
                if dist[j] == u32::MAX {
                    dist[j] = dist[i] + 1;
                    plane[j] = plane[i];
                    queue.push_back(j);
                }
            }
        }
    }
    let mut rgba = vec![0u8; nx * nz * 4];
    for iz in 0..nz {
        for ix in 0..nx {
            let i = iz * nx + ix;
            let x = -cells.half_x + (ix as f32 + 0.5) * WATER_CELL_M;
            let z = -cells.half_z + (iz as f32 + 0.5) * WATER_CELL_M;
            let ground = map.heightfield.sample_world(x, z);
            let (bank, bed) = if dist[i] == 0 {
                let depth = if ground.is_finite() { (cells.plane[i] - ground).max(0.0) } else { 0.0 };
                (1.0, (depth / WATER_DEEP_M).clamp(0.0, 1.0))
            } else if dist[i] != u32::MAX && ground.is_finite() && plane[i].is_finite() {
                let along = 1.0 - (dist[i] as f32 - 0.5).max(0.0) * WATER_CELL_M / (WATER_BANK_REACH_M + WATER_CELL_M);
                let rise = 1.0 - smoother_step(0.15, WATER_BANK_RISE_M, ground - plane[i]);
                ((along.clamp(0.0, 1.0) * rise).clamp(0.0, 1.0), 0.0)
            } else {
                (0.0, 0.0)
            };
            rgba[i * 4] = (bank * 255.0).round() as u8;
            rgba[i * 4 + 1] = (bed * 255.0).round() as u8;
            rgba[i * 4 + 3] = 255;
        }
    }
    let (w, h) = (nx as f32 * WATER_CELL_M, nz as f32 * WATER_CELL_M);
    WaterWetnessMask {
        rgba,
        width: nx as u32,
        height: nz as u32,
        rect: Vec4::new(-cells.half_x, -cells.half_z, 1.0 / w, 1.0 / h),
    }
}

// ---------------------------------------------------------------------------
// Milestone 43: surface classification for surface-matched blast effects.
// ---------------------------------------------------------------------------

/// What the ground at a point is made of, for picking a blast plume or footstep:
/// white snow clouds, brown mud clods, dry dirt, grass and turf, grey masonry dust,
/// or a water splash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceMaterialKind {
    Snow,
    Mud,
    Dirt,
    Grass,
    Stone,
    Water,
}

impl SurfaceMaterialKind {
    fn from_biome(biome: Biome) -> Self {
        match biome {
            Biome::Snow | Biome::SnowRoad => Self::Snow,
            Biome::Mud => Self::Mud,
            Biome::Dirt | Biome::Sand | Biome::Road => Self::Dirt,
            Biome::Urban | Biome::Rock => Self::Stone,
            Biome::Water => Self::Water,
            Biome::Grass | Biome::Autumn => Self::Grass,
        }
    }

    /// The shader layer-flag bit for this kind (0 for the plain grass/dirt kinds).
    fn layer_flag(self) -> u32 {
        match self {
            Self::Snow => LAYER_FLAG_SNOW,
            Self::Mud => LAYER_FLAG_MUD,
            Self::Stone => LAYER_FLAG_STONE,
            Self::Water => LAYER_FLAG_WATER,
            Self::Dirt | Self::Grass => 0,
        }
    }

    /// Short lower-case name (`"snow"`, `"mud"`, ...), for logs and effect lookups.
    pub fn label(self) -> &'static str {
        match self {
            Self::Snow => "snow",
            Self::Mud => "mud",
            Self::Dirt => "dirt",
            Self::Grass => "grass",
            Self::Stone => "stone",
            Self::Water => "water",
        }
    }
}

/// Surface kind of a `TIPA` layer from its name alone. Mud words win over road words
/// (`mud_tracks` throws mud clods, not dust); snow wins over both.
pub fn layer_surface_kind(layer_name: &str) -> SurfaceMaterialKind {
    let biome = biome_of(layer_name);
    let n = layer_name.to_ascii_lowercase();
    if !matches!(biome, Biome::Snow | Biome::SnowRoad) && contains_any(&n, &["mud", "bog", "swamp", "muck", "slush"]) {
        return SurfaceMaterialKind::Mud;
    }
    SurfaceMaterialKind::from_biome(biome)
}

/// CPU mirror of the shader's `snow_tint` on a linear colour: how much it reads as snow.
pub fn snow_tint(linear_rgb: [f32; 3]) -> f32 {
    let [r, g, b] = linear_rgb;
    let hi = r.max(g).max(b);
    let lo = r.min(g).min(b);
    let chroma = (hi - lo) / hi.max(1e-3);
    let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    smoother_step(SNOW_LUMA_MIN - 0.08, SNOW_LUMA_MIN + 0.08, l)
        * (1.0 - smoother_step(SNOW_CHROMA_MAX, SNOW_CHROMA_MAX * 2.0, chroma))
}

/// A layer's kind from its name, corrected by its decoded tile: a white, colourless
/// tile under a neutral name (`grass_02` on a winter map) is snow.
fn tile_surface_kind(layer_name: &str, diffuse_srgb_rgba: &[u8]) -> SurfaceMaterialKind {
    let named = layer_surface_kind(layer_name);
    if matches!(named, SurfaceMaterialKind::Snow | SurfaceMaterialKind::Water) {
        return named;
    }
    let lut = terrain_srgb_lut();
    let (mut sum, mut n) = ([0.0f32; 3], 0usize);
    for px in diffuse_srgb_rgba.as_chunks::<4>().0.iter().step_by(61) {
        for c in 0..3 {
            sum[c] += lut[px[c] as usize];
        }
        n += 1;
    }
    if n > 0 && snow_tint([sum[0] / n as f32, sum[1] / n as f32, sum[2] / n as f32]) > 0.5 {
        SurfaceMaterialKind::Snow
    } else {
        named
    }
}

/// Classifies the ground of one map. Build it once per map (it floods the water
/// basins) and query it per blast. `main.rs` can keep it in a resource.
#[derive(Clone, Debug)]
pub struct SurfaceClassifier {
    layer_kinds: Vec<SurfaceMaterialKind>,
    pub(crate) water: WaterCells,
    world_w: f32,
    world_h: f32,
    winter: bool,
}

impl SurfaceClassifier {
    /// Layer kinds from the layer names.
    pub fn new(map: &ScenarioMap) -> Self {
        let kinds = map.terrain_layers.iter().map(|l| layer_surface_kind(&l.name)).collect();
        Self::with_layer_kinds(map, kinds)
    }

    /// Layer kinds as loaded with their tiles ([`PreloadedTerrainPbr::layer_surfaces`]).
    pub fn with_layer_kinds(map: &ScenarioMap, layer_kinds: Vec<SurfaceMaterialKind>) -> Self {
        let (world_w, world_h) = heightfield_extents(map);
        Self {
            layer_kinds,
            water: flood_water_cells(map),
            world_w: world_w.max(1e-3),
            world_h: world_h.max(1e-3),
            winter: map_is_winter(map),
        }
    }

    /// Water depth (m) at `(x, z)`, `None` on dry ground.
    pub fn water_depth_at(&self, map: &ScenarioMap, x: f32, z: f32) -> Option<f32> {
        self.water.depth_at(map, x, z)
    }

    /// Blend weight of every surface kind at `(x, z)` (they sum to 1 where the map
    /// has layers), from the same partition of unity the terrain shader blends.
    pub fn kind_weights(&self, map: &ScenarioMap, x: f32, z: f32) -> [(SurfaceMaterialKind, f32); 6] {
        use SurfaceMaterialKind::*;
        let mut out = [(Snow, 0.0), (Mud, 0.0), (Dirt, 0.0), (Grass, 0.0), (Stone, 0.0), (Water, 0.0)];
        let slot = |k: SurfaceMaterialKind| match k {
            Snow => 0,
            Mud => 1,
            Dirt => 2,
            Grass => 3,
            Stone => 4,
            Water => 5,
        };
        let count = map.terrain_layers.len().min(MAX_TERRAIN_LAYERS);
        if count == 0 {
            let k = if self.winter { Snow } else { Grass };
            out[slot(k)].1 = 1.0;
            return out;
        }
        let u = x / self.world_w + 0.5;
        let v = z / self.world_h + 0.5;
        let mut overlay_sum = 0.0;
        for (i, layer) in map.terrain_layers.iter().enumerate().take(count).skip(1) {
            let w = layer.sample_mask(u, v);
            overlay_sum += w;
            let kind = self.layer_kinds.get(i).copied().unwrap_or_else(|| layer_surface_kind(&layer.name));
            out[slot(kind)].1 += w;
        }
        let base = self
            .layer_kinds
            .first()
            .copied()
            .unwrap_or_else(|| layer_surface_kind(&map.terrain_layers[0].name));
        out[slot(base)].1 += (1.0 - overlay_sum).max(0.0);
        let total: f32 = out.iter().map(|o| o.1).sum();
        if total > 1e-6 {
            for o in &mut out {
                o.1 /= total;
            }
        }
        out
    }

    /// The dominant surface at `(x, z)`: water when the point is flooded at least
    /// [`WATER_SPLASH_MIN_DEPTH_M`] deep, mud on the soaked edge of a shallower one,
    /// otherwise the terrain kind with the most blend weight.
    pub fn material_at(&self, map: &ScenarioMap, x: f32, z: f32) -> SurfaceMaterialKind {
        if let Some(depth) = self.water_depth_at(map, x, z) {
            if depth >= WATER_SPLASH_MIN_DEPTH_M {
                return SurfaceMaterialKind::Water;
            }
            if !self.winter {
                return SurfaceMaterialKind::Mud;
            }
        }
        let weights = self.kind_weights(map, x, z);
        weights
            .iter()
            .copied()
            .fold((SurfaceMaterialKind::Grass, -1.0f32), |best, (k, w)| if w > best.1 { (k, w) } else { best })
            .0
    }
}

/// The dominant surface at `(x, z)` on `map` (see [`SurfaceClassifier::material_at`]).
/// Floods the water basins on every call: keep a [`SurfaceClassifier`] for repeated
/// queries.
pub fn surface_material_at(map: &ScenarioMap, x: f32, z: f32) -> SurfaceMaterialKind {
    SurfaceClassifier::new(map).material_at(map, x, z)
}

#[derive(Clone)]
pub(crate) struct SplatPixels {
    pub(crate) diffuse: Vec<u8>,
    pub(crate) diffuse_width: u32,
    pub(crate) diffuse_height: u32,
    pub(crate) normal: Vec<u8>,
    pub(crate) normal_width: u32,
    pub(crate) normal_height: u32,
    metallic_roughness: Vec<u8>,
    metallic_roughness_width: u32,
    metallic_roughness_height: u32,
    pub(crate) has_coverage: bool,
}

/// Opacity of a road at `u` across it: soft to both sides.
pub(crate) fn ribbon_side_cover(u: f32) -> f32 {
    (u.min(1.0 - u) / RIBBON_CROSS_U[1]).clamp(0.0, 1.0)
}

/// Resolve `RCST` ribbons and `RCSP` decals. Roads lift [`RIBBON_LIFT`] and decals
/// [`DECAL_LIFT`]. Ribbons are sampled every 3 m or 6 degrees of turn along a smooth curve
/// through their control points, so they follow the hills and never kink.
pub fn load_terrain_overlays(map: &ScenarioMap, vfs: &Vfs) -> PreloadedTerrainOverlays {
    // M81: flooded once, for the sheets and for seating roads and decals under them.
    let water_cells = flood_water_cells(map);
    let mut cache: HashMap<String, SplatPixels> = HashMap::new();
    let mut ribbon_order: Vec<String> = Vec::new();
    let mut ribbon_batches: HashMap<String, OverlayBatch> = HashMap::new();
    let paint = ScenarioPaint::of(vfs, map);
    let ramps = paint.ramps(&map.terrain_splines);
    for (spline, ramp) in map.terrain_splines.iter().zip(&ramps) {
        let stem = normalize_vfs_path(&spline.texture_stem);
        if stem.is_empty() {
            continue;
        }
        // M80: the strip repeats every `texture height / SDTA density` metres, so the
        // ribbon needs its texture's height before it lays its UVs.
        if !cache.contains_key(&stem) {
            let loaded = load_splat_pixels(vfs, &stem);
            cache.insert(stem.clone(), loaded);
        }
        let tex_height = cache.get(&stem).map_or(0, |p| p.diffuse_height);
        let Some(mut geom) = build_painted_ribbon(map, spline, tex_height, ramp) else {
            continue;
        };
        submerge_overlay_geometry(map, &water_cells, &mut geom);
        let batch = ribbon_batches.entry(stem.clone()).or_insert_with(|| {
            ribbon_order.push(stem.clone());
            let pixels = cached_splat(&mut cache, vfs, &stem);
            OverlayBatch {
                texture_stem: stem.clone(),
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                colors: Vec::new(),
                indices: Vec::new(),
                diffuse_rgba: pixels.diffuse,
                diffuse_width: pixels.diffuse_width,
                diffuse_height: pixels.diffuse_height,
                normal_rgba: pixels.normal,
                normal_width: pixels.normal_width,
                normal_height: pixels.normal_height,
                metallic_roughness_rgba: pixels.metallic_roughness,
                metallic_roughness_width: pixels.metallic_roughness_width,
                metallic_roughness_height: pixels.metallic_roughness_height,
                diffuse_has_coverage: pixels.has_coverage,
            }
        });
        let first = batch.colors.len();
        append_geometry(batch, &geom, [1.0, 1.0, 1.0, 1.0]);
        tint_ribbon(&mut batch.colors[first..], &geom.uvs, ramp);
    }

    let (playable_w, playable_h) = (
        map.info.playable_width.max(1.0),
        map.info.playable_height.max(1.0),
    );
    let mut decal_order: Vec<String> = Vec::new();
    let mut decal_batches: HashMap<String, OverlayBatch> = HashMap::new();
    for decal in &map.terrain_decals {
        if !decal_inside_margin(decal, playable_w, playable_h) {
            continue;
        }
        let Some(mut geom) = build_decal_geometry(map, decal) else {
            continue;
        };
        submerge_overlay_geometry(map, &water_cells, &mut geom);
        let stem = normalize_vfs_path(&decal.texture_stem);
        if stem.is_empty() {
            continue;
        }
        let batch = decal_batches.entry(stem.clone()).or_insert_with(|| {
            decal_order.push(stem.clone());
            let pixels = cached_splat(&mut cache, vfs, &stem);
            OverlayBatch {
                texture_stem: stem.clone(),
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                colors: Vec::new(),
                indices: Vec::new(),
                diffuse_rgba: pixels.diffuse,
                diffuse_width: pixels.diffuse_width,
                diffuse_height: pixels.diffuse_height,
                normal_rgba: pixels.normal,
                normal_width: pixels.normal_width,
                normal_height: pixels.normal_height,
                metallic_roughness_rgba: pixels.metallic_roughness,
                metallic_roughness_width: pixels.metallic_roughness_width,
                metallic_roughness_height: pixels.metallic_roughness_height,
                diffuse_has_coverage: pixels.has_coverage,
            }
        });
        // Retail `SPLT` tint is little-endian `D3DCOLOR` (`0xAARRGGBB` = `[B, G, R, A]` in memory):
        // verified empirically against Langres mud/dirt decals (`[140, 180, 210]` = `Color.Tan`
        // `#D2B48C`, `[224, 255, 255]` = `Color.LightYellow` `#FFFFE0`, `[225, 228, 255]` = `MistyRose`).
        let tint = [
            decal.tint[2] as f32 / 255.0,
            decal.tint[1] as f32 / 255.0,
            decal.tint[0] as f32 / 255.0,
            decal.tint[3] as f32 / 255.0,
        ];
        if batch.diffuse_has_coverage {
            append_geometry(batch, &geom, tint);
        } else {
            let mut faded = geom;
            faded.alpha = faded.uvs.iter().copied().map(radial_edge_fade).collect();
            append_geometry(batch, &faded, tint);
        }
    }

    let mut water = build_water_sheets_from(map, &water_cells);
    if let Some(ice) = winter_ice_layout(map, scenario_uses_ice(vfs, map), map.painted_ice().as_deref()) {
        keep_water_under_ice(&mut water, &ice);
    }

    PreloadedTerrainOverlays {
        ribbons: ribbon_order
            .into_iter()
            .filter_map(|stem| ribbon_batches.remove(&stem))
            .collect(),
        decals: decal_order
            .into_iter()
            .filter_map(|stem| decal_batches.remove(&stem))
            .collect(),
        water,
        water_params: Coh2WaterGpuParams::for_map(map),
    }
}

/// Spawn one entity per batch. The caller attaches map-scope markers to each id. Road
/// ribbons and decals carry [`TerrainOverlaySurface`] so craters can re-seat them
/// ([`conform_terrain_overlays_to_craters`]).
pub fn spawn_terrain_overlays(
    commands: &mut Commands,
    overlays: PreloadedTerrainOverlays,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut dyn TextureStore,
) -> Vec<Entity> {
    let mut spawned = Vec::new();
    let PreloadedTerrainOverlays { mut ribbons, mut decals, .. } = overlays;
    let mut roads = overlay_images(&mut ribbons, true, images).into_iter();
    let mut splats = overlay_images(&mut decals, false, images).into_iter();
    for (i, (batch, sheets)) in ribbons.into_iter().zip(&mut roads).enumerate() {
        let bias = overlay_bias(ROAD_RIBBON_DEPTH_BIAS, i);
        let e = spawn_overlay_batch(commands, batch, sheets, bias, meshes, materials);
        commands.entity(e).insert(TerrainOverlaySurface { kind: TerrainOverlayKind::RoadRibbon });
        spawned.push(e);
    }
    for (i, (batch, sheets)) in decals.into_iter().zip(&mut splats).enumerate() {
        let bias = overlay_bias(DECAL_DEPTH_BIAS, i);
        let e = spawn_overlay_batch(commands, batch, sheets, bias, meshes, materials);
        commands.entity(e).insert(TerrainOverlaySurface { kind: TerrainOverlayKind::Decal });
        spawned.push(e);
    }
    let water_params = overlays.water_params;
    for sheet in overlays.water {
        if sheet.positions.len() < 3 {
            continue;
        }
        // Plain translucent fallback; swapped for the animated water material below
        // whenever `Coh2TerrainPlugin` registered it (the caller only hands us
        // `StandardMaterial` assets, so the swap runs as a queued world command).
        let material = materials.add(StandardMaterial {
            base_color: Color::srgba(0.15, 0.28, 0.30, 0.55),
            perceptual_roughness: 0.08,
            metallic: 0.0,
            reflectance: 0.5,
            alpha_mode: AlphaMode::Blend,
            depth_bias: WATER_DEPTH_BIAS,
            cull_mode: Some(bevy::render::render_resource::Face::Back),
            ..default()
        });
        let entity = commands
            .spawn((
                Mesh3d(meshes.add(water_sheet_mesh(sheet))),
                MeshMaterial3d(material),
                Transform::IDENTITY,
                // Flat sheets on the ground: they receive shadows, casting one is waste.
                bevy::light::NotShadowCaster,
                crate::ground_sheets::LiesOnGround,
            ))
            .id();
        commands.queue(move |world: &mut World| {
            let Some(mut water_mats) = world.get_resource_mut::<Assets<Coh2WaterMaterial>>() else {
                return;
            };
            let handle = water_mats.add(water_material(water_params));
            if let Ok(mut e) = world.get_entity_mut(entity) {
                e.remove::<MeshMaterial3d<StandardMaterial>>();
                e.insert(MeshMaterial3d(handle));
            }
        });
        spawned.push(entity);
    }
    spawned
}

/// What lies on the ground, lit as the dry earth under it: `colour` blended over the terrain by
/// its alpha, with the bumps of `normals`.
pub(crate) fn overlay_material(colour: Handle<Image>, normals: Option<Handle<Image>>, depth_bias: f32) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(colour),
        normal_map_texture: normals,
        // Retail CoH2 terrain/splat `_nrm.rgt` maps are DirectX `-Y` (green = +V/down),
        // verified geometrically on `dirt_pile_01` and `bia_crater_2`.
        flip_normal_map_y: true,
        perceptual_roughness: OVERLAY_ROUGHNESS,
        metallic: 0.0,
        // The terrain shader's dry-ground F0 (`reflectance_from_spc` 0.30..0.60, mostly
        // ~0.40): Bevy's default 0.5 made every road glint paler than the field around it.
        reflectance: OVERLAY_REFLECTANCE,
        // Bevy stores a cutoff only on `AlphaMode::Mask`. Mask would
        // clip the feather into a hard edge, so the ribbons stay blended
        // and `depth_bias` keeps them off the terrain.
        alpha_mode: AlphaMode::Blend,
        depth_bias,
        cull_mode: Some(bevy::render::render_resource::Face::Back),
        ..default()
    }
}

/// The textures of one batch: colour, bumps, roughness.
type OverlayImages = [Option<Handle<Image>>; 3];

/// Makes the textures of `batches` side by side and takes their texels out of them. `repeat`: along
/// a road.
fn overlay_images(batches: &mut [OverlayBatch], repeat: bool, images: &mut dyn TextureStore) -> Vec<OverlayImages> {
    use std::mem::take;
    let mut jobs = Vec::new();
    for (i, b) in batches.iter_mut().enumerate() {
        let mut sheet = |part: usize, (w, h): (u32, u32), rgba: Vec<u8>, format, mips, sheet: Sheet<'static>| {
            if part == 0 || (w > 0 && rgba.len() >= 4) {
                jobs.push((i, part, w, h, rgba, format, mips, sheet));
            }
        };
        let (srgb, linear) = (TextureFormat::Rgba8UnormSrgb, TextureFormat::Rgba8Unorm);
        let (colour, bumps) = (take(&mut b.diffuse_rgba), take(&mut b.normal_rgba));
        sheet(0, (b.diffuse_width, b.diffuse_height), colour, srgb, TerrainMipKind::AlphaWeightedColor, Sheet::Alpha(None));
        // Retail's bumps for the ground are not of one length: the third channel says what the
        // other two cannot.
        sheet(1, (b.normal_width, b.normal_height), bumps, linear, TerrainMipKind::Normal, Sheet::Data);
        let size = (b.metallic_roughness_width, b.metallic_roughness_height);
        // Never a `Pair`: Bevy looks for the roughness of a two-channel sheet in the first one, and
        // here it is in the second. Read from the first, a road is a mirror.
        sheet(2, size, take(&mut b.metallic_roughness_rgba), linear, TerrainMipKind::Linear, Sheet::Data);
    }
    let finish = images.finish();
    let mut made: Vec<OverlayImages> = batches.iter().map(|_| OverlayImages::default()).collect();
    make_each(
        jobs,
        |(i, part, w, h, rgba, format, mips, sheet)| {
            Some((i, part, finish.finish(flat_image(w, h, rgba, format, repeat, mips), sheet)))
        },
        |(i, part, image)| made[i][part] = Some(images.put(image)),
    );
    made
}

fn spawn_overlay_batch(
    commands: &mut Commands,
    batch: OverlayBatch,
    [diffuse, normals, metallic_roughness_texture]: OverlayImages,
    depth_bias: f32,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) -> Entity {
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, batch.positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, batch.normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, batch.uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, batch.colors);
    mesh.insert_indices(Indices::U32(batch.indices));
    if normals.is_some() {
        let _ = mesh.generate_tangents();
    }
    let material = materials.add(StandardMaterial {
        perceptual_roughness: if metallic_roughness_texture.is_some() { 1.0 } else { OVERLAY_ROUGHNESS },
        metallic_roughness_texture,
        ..overlay_material(diffuse.unwrap_or_default(), normals, depth_bias)
    });
    commands
        .spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(material),
            Transform::IDENTITY,
            // Roads and decals lie on the terrain: they receive shadows but never cast one.
            bevy::light::NotShadowCaster,
            crate::ground_sheets::LiesOnGround,
        ))
        .id()
}

pub(crate) fn flat_image(
    width: u32,
    height: u32,
    data: Vec<u8>,
    format: TextureFormat,
    repeat: bool,
    mip_kind: TerrainMipKind,
) -> Image {
    let w = width.max(1);
    let h = height.max(1);
    let (mipped, mip_levels) = build_terrain_mip_chain(&data, w, h, mip_kind);
    // Road splines repeat along V (arc length) while clamping U (cross-section width)
    // so transparent left/right edges never wrap across the road!
    let address_v = if repeat {
        ImageAddressMode::Repeat
    } else {
        ImageAddressMode::ClampToEdge
    };
    let mut image = Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    if mip_levels > 1 {
        image.data = Some(mipped);
        image.texture_descriptor.mip_level_count = mip_levels;
    }
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::ClampToEdge,
        address_mode_v: address_v,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: 16,
        ..default()
    });
    image
}

pub(crate) struct SurfaceGeom {
    pub(crate) positions: Vec<[f32; 3]>,
    pub(crate) normals: Vec<[f32; 3]>,
    pub(crate) uvs: Vec<[f32; 2]>,
    pub(crate) indices: Vec<u32>,
    /// Per-vertex opacity, multiplied by the batch tint alpha. Empty means 1.
    pub(crate) alpha: Vec<f32>,
    /// Per-vertex terrain relief shade (concavity AO and crest lift, the same value the
    /// terrain mesh carries in its vertex colour), multiplied into the tint RGB. Empty
    /// means 1.
    pub(crate) shade: Vec<f32>,
}

/// M81: `(opacity, brightness)` shares a road or decal keeps where the water over it is
/// `depth_m` deep (negative: that far above the plane). It darkens as it gets wet, from
/// just above the waterline, and fades toward [`SUBMERGED_OVERLAY_DEEP_ALPHA`] as the
/// water deepens to [`WATER_FORD_MAX_M`], so a road wades into a ford and dissolves in a
/// channel instead of running across the river as a bright dry strip.
pub fn submerged_overlay_look(depth_m: f32) -> (f32, f32) {
    let alpha = 1.0 - (1.0 - SUBMERGED_OVERLAY_DEEP_ALPHA) * smoother_step(0.10, WATER_FORD_MAX_M, depth_m);
    let shade = 1.0 - (1.0 - SUBMERGED_OVERLAY_WET_SHADE) * smoother_step(-0.12, 0.10, depth_m);
    (alpha, shade)
}

/// M81: seat the part of a road ribbon or decal that lies in flooded ground on the river
/// bed, under the water. Every vertex over a flooded cell is kept at least
/// [`SUBMERGED_OVERLAY_CLEAR_M`] below the water sheet (never under the bed), and takes
/// the wet, fading look of [`submerged_overlay_look`]. Vertices on dry ground are left
/// exactly as they were. With [`WATER_DEPTH_BIAS`] drawing the water after the overlays,
/// the road is then seen through the water, not on it. Returns the vertices changed.
pub(crate) fn submerge_overlay_geometry(map: &ScenarioMap, cells: &WaterCells, geom: &mut SurfaceGeom) -> usize {
    if cells.is_dry() {
        return 0;
    }
    let n = geom.positions.len();
    let mut changed = 0;
    for i in 0..n {
        let [x, y, z] = geom.positions[i];
        let Some(plane) = cells.plane_at(x, z) else { continue };
        let ground = map.heightfield.sample_world(x, z);
        if !ground.is_finite() {
            continue;
        }
        let depth = plane - ground;
        let (alpha, shade) = submerged_overlay_look(depth);
        let mut touched = false;
        if depth > 0.0 {
            let ceiling = plane + WATER_LIFT_M - SUBMERGED_OVERLAY_CLEAR_M;
            let seated = y.min(ceiling).max(ground + SUBMERGED_OVERLAY_MIN_LIFT_M).min(y);
            if seated != y {
                geom.positions[i][1] = seated;
                touched = true;
            }
        }
        if alpha < 1.0 {
            if geom.alpha.len() != n {
                geom.alpha = vec![1.0; n];
            }
            geom.alpha[i] *= alpha;
            touched = true;
        }
        if shade < 1.0 {
            if geom.shade.len() != n {
                geom.shade = vec![1.0; n];
            }
            geom.shade[i] *= shade;
            touched = true;
        }
        changed += usize::from(touched);
    }
    changed
}

fn append_geometry(batch: &mut OverlayBatch, geom: &SurfaceGeom, color: [f32; 4]) {
    let base = batch.positions.len() as u32;
    batch.positions.extend_from_slice(&geom.positions);
    batch.normals.extend_from_slice(&geom.normals);
    batch.uvs.extend_from_slice(&geom.uvs);
    let n = geom.positions.len();
    batch.colors.extend((0..n).map(|i| {
        let alpha = if geom.alpha.len() == n { geom.alpha[i] } else { 1.0 };
        let shade = if geom.shade.len() == n { geom.shade[i] } else { 1.0 };
        [
            color[0] * shade,
            color[1] * shade,
            color[2] * shade,
            color[3] * alpha,
        ]
    }));
    batch
        .indices
        .extend(geom.indices.iter().map(|index| index + base));
}

fn cached_splat(cache: &mut HashMap<String, SplatPixels>, vfs: &Vfs, stem: &str) -> SplatPixels {
    if let Some(hit) = cache.get(stem) {
        return hit.clone();
    }
    let loaded = load_splat_pixels(vfs, stem);
    cache.insert(stem.to_string(), loaded.clone());
    loaded
}

/// CPU mirror of the WGSL `roughness_from_spc` (no `_gls`): retail `_spc` is
/// Blinn-Phong specular intensity, so dry ground stays matte (`0.88-0.92`).
fn matte_roughness_from_spc_luma(luma: f32) -> f32 {
    let s = luma.clamp(0.0, 1.0);
    (0.97 - s * (0.20 + 0.18 * s)).clamp(0.68, 0.97)
}

/// CPU mirror of the WGSL `reflectance_from_spc`.
fn reflectance_from_spc_luma(luma: f32) -> f32 {
    (0.30 + luma.clamp(0.0, 1.0) * 0.55).clamp(0.30, 0.60)
}

/// CPU mirror of the WGSL `toksvig_roughness`.
fn toksvig_roughness(rough: f32, normal_len: f32) -> f32 {
    let len = normal_len.clamp(0.05, 1.0);
    let variance = (1.0 - len) / len;
    let alpha = rough * rough;
    (alpha * alpha + variance)
        .sqrt()
        .sqrt()
        .min(0.97)
        .max(rough)
}

fn spc_to_metallic_roughness_rgba(spc_rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(spc_rgba.len());
    for px in spc_rgba.as_chunks::<4>().0 {
        let luma = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) / 255.0;
        let rough = matte_roughness_from_spc_luma(luma);
        let g = (rough * 255.0).round().clamp(0.0, 255.0) as u8;
        // Bevy StandardMaterial reads perceptual roughness from G and metallic from B.
        out.extend_from_slice(&[0, g, 0, 255]);
    }
    out
}

pub(crate) fn load_splat_pixels(vfs: &Vfs, stem: &str) -> SplatPixels {
    let siblings = terrain_material_siblings(vfs, stem, SPLAT_ROOTS);
    let diffuse = first_decoded(vfs, &tile_paths(stem, "_dif", &siblings, SPLAT_ROOTS))
        .or_else(|| first_decoded(vfs, &tile_paths(stem, "", &siblings, SPLAT_ROOTS)));
    let normal = first_decoded(vfs, &tile_paths(stem, "_nrm", &siblings, SPLAT_ROOTS));
    let spec = first_decoded(vfs, &tile_paths(stem, "_spc", &siblings, SPLAT_ROOTS));
    let alpha = first_decoded(vfs, &tile_paths(stem, "_alp", &siblings, SPLAT_ROOTS))
        .or_else(|| first_decoded(vfs, &tile_paths(stem, "_msk", &siblings, SPLAT_ROOTS)));
    match diffuse {
        Some(mut tex) => {
            if let Some(alp) = alpha {
                apply_coverage_alpha(&mut tex, &alp);
            }
            bleed_transparent_rgb(&mut tex.rgba, tex.w, tex.h);
            let has_coverage = texture_has_coverage(&tex.rgba);
            let normal = normal.map(|tex| {
                let unpacked = unpack_terrain_normal(tex.format, &tex.rgba);
                let rgba = renormalize_normals(&unpacked);
                (tex.w as u32, tex.h as u32, rgba)
            });
            let mr = spec.map(|tex| {
                let rgba = spc_to_metallic_roughness_rgba(&tex.rgba);
                (tex.w as u32, tex.h as u32, rgba)
            });
            SplatPixels {
                diffuse_width: tex.w as u32,
                diffuse_height: tex.h as u32,
                diffuse: tex.rgba,
                normal_width: normal.as_ref().map(|n| n.0).unwrap_or(0),
                normal_height: normal.as_ref().map(|n| n.1).unwrap_or(0),
                normal: normal.map(|n| n.2).unwrap_or_default(),
                metallic_roughness_width: mr.as_ref().map(|m| m.0).unwrap_or(0),
                metallic_roughness_height: mr.as_ref().map(|m| m.1).unwrap_or(0),
                metallic_roughness: mr.map(|m| m.2).unwrap_or_default(),
                has_coverage,
            }
        }
        None => SplatPixels {
            // Keep unresolved splat textures invisible instead of painting pale white strips.
            diffuse: vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            diffuse_width: 2,
            diffuse_height: 2,
            normal: Vec::new(),
            normal_width: 0,
            normal_height: 0,
            metallic_roughness: Vec::new(),
            metallic_roughness_width: 0,
            metallic_roughness_height: 0,
            has_coverage: true,
        },
    }
}

/// Whether terrain paint layer `layer_name` draws its own retail tile.
#[cfg(test)]
pub(crate) fn tile_has_art(vfs: &Vfs, layer_name: &str) -> bool {
    has_diffuse(vfs, layer_name, TILE_ROOTS)
}

/// Whether the road or decal texture `stem` is in the archive (else it draws nothing).
#[cfg(test)]
pub(crate) fn splat_has_art(vfs: &Vfs, stem: &str) -> bool {
    has_diffuse(vfs, stem, SPLAT_ROOTS)
}

#[cfg(test)]
fn has_diffuse(vfs: &Vfs, name: &str, roots: &[&str]) -> bool {
    let siblings = terrain_material_siblings(vfs, name, roots);
    ["_dif", ""].iter().any(|s| first_decoded(vfs, &tile_paths(name, s, &siblings, roots)).is_some())
}

fn texture_has_coverage(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] < 250)
}

fn mask_byte(cover: &[u8]) -> u8 {
    if cover[3] < 250 {
        cover[3]
    } else {
        (0.299 * cover[0] as f32 + 0.587 * cover[1] as f32 + 0.114 * cover[2] as f32)
            .round()
            .clamp(0.0, 255.0) as u8
    }
}

/// Retail `_dif` BC3 files usually already store the sibling `_alp` mask.
/// Multiplying those two copies would square the falloff and eat the road.
/// An opaque diffuse takes the mask as its alpha. A diffuse that already has
/// a different punch multiplies by the mask.
fn apply_coverage_alpha(diffuse: &mut DecodedRgt, alpha: &DecodedRgt) {
    let coverage = if alpha.w == diffuse.w && alpha.h == diffuse.h {
        alpha.rgba.clone()
    } else {
        // Masks stay bilinear: bicubic ringing would draw halos around road edges.
        resize_rgba_linear(
            &alpha.rgba,
            alpha.w,
            alpha.h,
            diffuse.w as u32,
            diffuse.h as u32,
            false,
        )
    };
    let same = diffuse.rgba.len() == coverage.len()
        && diffuse
            .rgba
            .as_chunks::<4>().0.iter()
            .zip(coverage.as_chunks::<4>().0)
            .all(|(pixel, cover)| pixel[3].abs_diff(mask_byte(cover)) <= 2);
    if same {
        return;
    }
    let opaque = !texture_has_coverage(&diffuse.rgba);
    for (pixel, cover) in diffuse
        .rgba
        .as_chunks_mut::<4>().0.iter_mut()
        .zip(coverage.as_chunks::<4>().0)
    {
        let src = mask_byte(cover);
        pixel[3] = if opaque {
            src
        } else {
            ((pixel[3] as u16 * src as u16) / 255) as u8
        };
    }
}

/// Low-alpha texels on some splines are black. A few dilations copy the
/// nearest opaque color in so linear filtering does not outline the road.
fn bleed_transparent_rgb(rgba: &mut [u8], w: usize, h: usize) {
    if w < 2 || h < 2 || rgba.len() < w * h * 4 {
        return;
    }
    for _ in 0..6 {
        let snapshot = rgba.to_vec();
        let mut changed = false;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                if snapshot[i + 3] >= 48 {
                    continue;
                }
                let mut best_a = snapshot[i + 3];
                let mut best = [snapshot[i], snapshot[i + 1], snapshot[i + 2]];
                for (dy, dx) in [(-1i32, 0), (1, 0), (0, -1), (0, 1)] {
                    let ny = y as i32 + dy;
                    let nx = x as i32 + dx;
                    if ny < 0 || nx < 0 || ny >= h as i32 || nx >= w as i32 {
                        continue;
                    }
                    let j = (ny as usize * w + nx as usize) * 4;
                    if snapshot[j + 3] > best_a {
                        best_a = snapshot[j + 3];
                        best = [snapshot[j], snapshot[j + 1], snapshot[j + 2]];
                    }
                }
                if best_a > snapshot[i + 3] {
                    rgba[i] = best[0];
                    rgba[i + 1] = best[1];
                    rgba[i + 2] = best[2];
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

pub(crate) fn decal_inside_margin(decal: &TerrainDecal, playable_w: f32, playable_h: f32) -> bool {
    decal.x.is_finite()
        && decal.z.is_finite()
        && decal.x.abs() <= playable_w * 0.5 + DECAL_PLAYABLE_MARGIN
        && decal.z.abs() <= playable_h * 0.5 + DECAL_PLAYABLE_MARGIN
}

fn decal_segments(scale_x: f32, scale_z: f32) -> usize {
    if scale_x.max(scale_z) > 8.0 { 4 } else { 2 }
}

pub(crate) fn build_decal_geometry(map: &ScenarioMap, decal: &TerrainDecal) -> Option<SurfaceGeom> {
    let scale_x = decal.scale_x.abs();
    let scale_z = decal.scale_z.abs();
    if scale_x < 0.05 || scale_z < 0.05 || !scale_x.is_finite() || !scale_z.is_finite() {
        return None;
    }
    let segs = decal_segments(scale_x, scale_z);
    let rotation = if decal.rotation_rad.is_finite() {
        decal.rotation_rad
    } else {
        0.0
    };
    let (sin, cos) = rotation.sin_cos();
    let verts = segs + 1;
    let mut positions = Vec::with_capacity(verts * verts);
    let mut normals = Vec::with_capacity(verts * verts);
    let mut uvs = Vec::with_capacity(verts * verts);
    let mut shade = Vec::with_capacity(verts * verts);
    for iz in 0..verts {
        let vz = iz as f32 / segs as f32;
        let lz = (vz - 0.5) * scale_z;
        for ix in 0..verts {
            let ux = ix as f32 / segs as f32;
            let lx = (ux - 0.5) * scale_x;
            let wx = decal.x + lx * cos - lz * sin;
            let wz = decal.z + lx * sin + lz * cos;
            let y = map.heightfield.sample_world(wx, wz) + DECAL_LIFT;
            positions.push([wx, y, wz]);
            let (n, relief) = overlay_surface_shading(map, wx, wz);
            normals.push(n);
            shade.push(relief);
            // The map loads mirrored into engine axes (`z = -z_relic`, rotation negated),
            // which mirrors the splat's local Z; reading `v` from the far edge un-mirrors
            // the artwork so craters, cobbles and lettering read as in retail.
            uvs.push([ux, 1.0 - vz]);
        }
    }
    let mut indices = Vec::with_capacity(segs * segs * 6);
    for iz in 0..segs {
        for ix in 0..segs {
            let a = (iz * verts + ix) as u32;
            let b = a + 1;
            let c = ((iz + 1) * verts + ix) as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    let mut geom = SurfaceGeom {
        positions,
        normals,
        uvs,
        indices,
        alpha: Vec::new(),
        shade,
    };
    drape_refine_surface(map, &mut geom, DECAL_LIFT);
    Some(geom)
}

pub(crate) fn radial_edge_fade(uv: [f32; 2]) -> f32 {
    let dx = (uv[0] - 0.5) * 2.0;
    let dz = (uv[1] - 0.5) * 2.0;
    let radius = (dx * dx + dz * dz).sqrt();
    1.0 - smoother_step(0.45, 1.0, radius)
}

fn smoother_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    if edge1 <= edge0 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// BUG-136: height of a road-ribbon vertex at `(x, z)`: draped on the terrain, just above
/// it. The RCST point's `y_offset` is not a lift: General Mud's
/// `road_asphalt\road_muddy_spline_01_cover` carries 2.19 m on every point (City 17's
/// roads -0.77 m, Semois's rubble up to 21 m), and adding it floated the alpha-blended mud
/// sheet 2.2 m over the road, so soldiers walking the road were seen through a
/// translucent mud film and looked camouflaged. Retail drapes the strip on the ground.
pub(crate) fn ribbon_vertex_height(map: &ScenarioMap, x: f32, z: f32) -> f32 {
    map.heightfield.sample_world(x, z) + RIBBON_LIFT
}

/// M80: metres of road one repeat of its strip covers.
///
/// `SDTA`'s float is the strip's texel density along the spline, in texels per metre: over
/// every retail scenario it equals `texture width / ribbon width` (pebbly_spline_01 is
/// 256 px wide and 5.2 m roads carry 49.25; dirt_mound_spline is 128 px and 5 m mounds
/// carry 25.6), which is World Builder keeping the texels square; 32 is its default. One
/// repeat is therefore `texture height / density` metres: 10 m for a 256x512 strip at 51.2.
/// Read as "metres per repeat" it stretched Crossing in the Woods's pebble roads 3x to 8x
/// along their length, into white streaks.
pub(crate) fn ribbon_repeat_metres(tex_scale: f32, tex_height_px: u32) -> f32 {
    let density = if tex_scale.is_finite() && tex_scale > 0.25 {
        tex_scale
    } else {
        RIBBON_DEFAULT_TEXELS_PER_M
    };
    // A strip that did not load is a 2x2 placeholder: lay it like a common road strip.
    let height = if tex_height_px >= 8 { tex_height_px } else { RIBBON_DEFAULT_TEX_HEIGHT_PX };
    (height as f32 / density).clamp(0.5, 512.0)
}

/// [`build_ribbon_geometry_for_strip`] for a strip of the common 512 px height.
pub(crate) fn build_ribbon_geometry(map: &ScenarioMap, spline: &TerrainSpline) -> Option<SurfaceGeom> {
    build_ribbon_geometry_for_strip(map, spline, RIBBON_DEFAULT_TEX_HEIGHT_PX)
}

/// The draped ribbon of `spline`, whose strip texture is `tex_height_px` tall.
pub(crate) fn build_ribbon_geometry_for_strip(
    map: &ScenarioMap,
    spline: &TerrainSpline,
    tex_height_px: u32,
) -> Option<SurfaceGeom> {
    build_painted_ribbon(map, spline, tex_height_px, &[])
}

/// The same with the strip's own colour ramp: its stops say how the road comes and goes along
/// its length, and it gets a row of vertices at each of them. Only a strip without a ramp is
/// given faded ends. The ramp's colour is laid on by [`tint_ribbon`].
fn build_painted_ribbon(
    map: &ScenarioMap,
    spline: &TerrainSpline,
    tex_height_px: u32,
    ramp: &[StripKey],
) -> Option<SurfaceGeom> {
    let mut samples = subdivide_spline(&spline.points, RIBBON_MAX_SEGMENT);
    if samples.len() < 2 {
        return None;
    }
    add_ramp_stops(&mut samples, ramp);
    let repeat_m = ribbon_repeat_metres(spline.tex_scale, tex_height_px);
    let cols = RIBBON_CROSS_U.len();
    let mut distance_at = vec![0.0f32; samples.len()];
    for index in 1..samples.len() {
        let dx = samples[index].x - samples[index - 1].x;
        let dz = samples[index].z - samples[index - 1].z;
        distance_at[index] = distance_at[index - 1] + (dx * dx + dz * dz).sqrt();
    }
    let total = distance_at[samples.len() - 1];
    if total < 1e-3 {
        return None;
    }
    let cap = RIBBON_CAP_METERS.min(total * 0.28).max(0.35);
    let mut offsets = Vec::with_capacity(samples.len());
    let mut prev_right: Option<[f32; 2]> = None;
    for index in 0..samples.len() {
        let (offset, right) = ribbon_miter(&samples, index, prev_right);
        prev_right = Some(right);
        offsets.push(offset);
    }

    let mut positions = Vec::with_capacity(samples.len() * cols);
    let mut normals = Vec::with_capacity(samples.len() * cols);
    let mut uvs = Vec::with_capacity(samples.len() * cols);
    let mut alpha = Vec::with_capacity(samples.len() * cols);
    let mut shade = Vec::with_capacity(samples.len() * cols);
    for (index, point) in samples.iter().enumerate() {
        let along = distance_at[index] / repeat_m;
        let cap_alpha = if ramp.is_empty() {
            smoother_step(0.0, cap, distance_at[index]) * smoother_step(0.0, cap, total - distance_at[index])
        } else {
            strip_colour(ramp, distance_at[index] / total)[3]
        };
        let offset = offsets[index];
        for col in 0..cols {
            let side = RIBBON_CROSS_U[col] * 2.0 - 1.0;
            let x = point.x + offset[0] * side;
            let z = point.z + offset[1] * side;
            let y = ribbon_vertex_height(map, x, z);
            positions.push([x, y, z]);
            let (n, relief) = overlay_surface_shading(map, x, z);
            normals.push(n);
            shade.push(relief);
            // Retail road strips (grassy_road_01 is 256×512) fade on the left
            // and right of U. V is the long axis and repeats along the spline.
            // The spline loads mirrored into engine axes (`z = -z_relic`), which swaps
            // the ribbon's left and right; `1 - u` keeps the strip's artwork on
            // retail's side (wheel ruts, verges).
            uvs.push([1.0 - RIBBON_CROSS_U[col], along]);
            alpha.push(RIBBON_CROSS_ALPHA[col] * cap_alpha);
        }
    }
    let mut indices = Vec::with_capacity((samples.len() - 1) * (cols - 1) * 6);
    for index in 0..samples.len() - 1 {
        for col in 0..cols - 1 {
            let a = (index * cols + col) as u32;
            let b = a + 1;
            let c = a + cols as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, c, b, d, c]);
        }
    }
    let mut geom = SurfaceGeom {
        positions,
        normals,
        uvs,
        indices,
        alpha,
        shade,
    };
    drape_refine_surface(map, &mut geom, RIBBON_LIFT);
    Some(geom)
}

/// Barycentric points where [`drape_refine_surface`] compares a triangle with the
/// terrain: corners, edge midpoints and interior points.
const DRAPE_PROBES: [(f32, f32); 10] = [
    (1.0, 0.0),
    (0.0, 1.0),
    (0.0, 0.0),
    (0.5, 0.5),
    (0.5, 0.0),
    (0.0, 0.5),
    (1.0 / 3.0, 1.0 / 3.0),
    (0.25, 0.25),
    (0.6, 0.2),
    (0.2, 0.6),
];

/// Gap (m) between a point `y` over `(x, z)` and `map`'s terrain, measured along the
/// ground's normal (positive: above). On a steep bank a vertical metre is a hand's width
/// off the slope; this is the gap the camera sees.
pub(crate) fn overlay_gap_along_normal(map: &ScenarioMap, x: f32, z: f32, y: f32) -> f32 {
    const E: f32 = 0.05;
    let h = |x: f32, z: f32| map.heightfield.sample_world(x, z);
    let gx = (h(x + E, z) - h(x - E, z)) / (2.0 * E);
    let gz = (h(x, z + E) - h(x, z - E)) / (2.0 * E);
    (y - h(x, z)) / (1.0 + gx * gx + gz * gz).sqrt()
}

/// Most a triangle `a b c` strays from `lift` over `map`'s terrain at the
/// [`DRAPE_PROBES`], along the ground's normal (positive: floats, negative: sinks), as shares
/// of what it may; probes within that are not weighed, so only a result past 1 is exact.
fn drape_deviation(map: &ScenarioMap, a: [f32; 3], b: [f32; 3], c: [f32; 3], lift: f32) -> f32 {
    let mut worst = 0.0f32;
    for (u, v) in DRAPE_PROBES {
        let w = 1.0 - u - v;
        let p = [0, 1, 2].map(|k| a[k] * u + b[k] * v + c[k] * w);
        // The gap along the normal is never more than the vertical one: only a point
        // already off by more than the tolerance pays for the slope.
        let vertical = p[1] - lift - map.heightfield.sample_world(p[0], p[2]);
        let may = if vertical < 0.0 { OVERLAY_SINK_TOLERANCE_M } else { OVERLAY_DRAPE_TOLERANCE_M };
        if vertical.abs() <= may * worst.abs().max(1.0) {
            continue;
        }
        let d = overlay_gap_along_normal(map, p[0], p[2], p[1] - lift) / may;
        if d.abs() > worst.abs() {
            worst = d;
        }
    }
    worst
}

/// The colour ramps of the map's strips in their order, as [`poz2_art::stamp::StampTrack`] has them.
pub(crate) fn strip_shades(vfs: &Vfs, map: &ScenarioMap) -> Vec<Vec<(f32, [u8; 4])>> {
    let ramps = ScenarioPaint::of(vfs, map).ramps(&map.terrain_splines);
    ramps.into_iter().map(|ramp| ramp.into_iter().map(StripKey::as_shade).collect()).collect()
}

/// Put a sample on the centreline at every stop of the ramp, so it is drawn as it is written.
fn add_ramp_stops(samples: &mut Vec<poz2_map::TerrainSplinePoint>, ramp: &[StripKey]) {
    /// A stop this close to a sample needs none of its own.
    const NEAR_M: f32 = 0.05;
    let step = |a: &poz2_map::TerrainSplinePoint, b: &poz2_map::TerrainSplinePoint| (b.x - a.x).hypot(b.z - a.z);
    let total: f32 = samples.windows(2).map(|w| step(&w[0], &w[1])).sum();
    let mut stops = ramp.iter().map(|key| key.at * total).peekable();
    let mut out = Vec::with_capacity(samples.len() + ramp.len());
    let mut walked = 0.0;
    for pair in samples.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let length = step(a, b);
        out.push(a.clone());
        let mut last = 0.0;
        while let Some(stop) = stops.next_if(|&stop| stop < walked + length) {
            let along = stop - walked;
            if along - last < NEAR_M || length - along < NEAR_M {
                continue;
            }
            let t = along / length;
            out.push(poz2_map::TerrainSplinePoint {
                x: a.x + (b.x - a.x) * t,
                z: a.z + (b.z - a.z) * t,
                width: a.width + (b.width - a.width) * t,
                y_offset: a.y_offset + (b.y_offset - a.y_offset) * t,
            });
            last = along;
        }
        walked += length;
    }
    out.extend(samples.last().cloned());
    *samples = out;
}

/// Multiply the ramp's colour into a ribbon's vertices; `v` of their UVs is how far along each
/// one lies. The opacity is in the geometry already.
fn tint_ribbon(colors: &mut [[f32; 4]], uvs: &[[f32; 2]], ramp: &[StripKey]) {
    let end = uvs.iter().map(|uv| uv[1]).fold(0.0, f32::max);
    if ramp.is_empty() || end <= 0.0 {
        return;
    }
    for (color, uv) in colors.iter_mut().zip(uvs) {
        let tint = strip_colour(ramp, uv[1] / end);
        (0..3).for_each(|k| color[k] *= tint[k]);
    }
}

/// M58 (BUG-136 class): drape a ribbon or decal on the terrain everywhere, not only at
/// its vertices. A triangle whose surface strays more than [`OVERLAY_DRAPE_TOLERANCE_M`]
/// up or [`OVERLAY_SINK_TOLERANCE_M`] down from the ground (`lift` over it) has its longest edge bisected, the new vertex seated
/// on the ground with interpolated UV, opacity and the terrain's own normal and relief;
/// every triangle sharing a split edge is split with it, so the mesh stays watertight.
/// Planar ground (a ramp, a flat field) adds nothing. Returns the vertices added.
pub(crate) fn drape_refine_surface(map: &ScenarioMap, geom: &mut SurfaceGeom, lift: f32) -> usize {
    let start = geom.positions.len();
    let min2 = OVERLAY_DRAPE_MIN_EDGE_M * OVERLAY_DRAPE_MIN_EDGE_M;
    let len2 = |p: [f32; 3], q: [f32; 3]| (p[0] - q[0]).powi(2) + (p[2] - q[2]).powi(2);
    let key = |a: u32, b: u32| if a < b { (a, b) } else { (b, a) };
    for _ in 0..OVERLAY_DRAPE_PASSES {
        let mut split: HashMap<(u32, u32), u32> = HashMap::new();
        for tri in geom.indices.as_chunks::<3>().0 {
            let [a, b, c] = [tri[0], tri[1], tri[2]];
            let (pa, pb, pc) = (geom.positions[a as usize], geom.positions[b as usize], geom.positions[c as usize]);
            let edges = [(a, b, len2(pa, pb)), (b, c, len2(pb, pc)), (c, a, len2(pc, pa))];
            let (ea, eb, l) = edges.into_iter().fold((a, b, -1.0f32), |m, e| if e.2 > m.2 { e } else { m });
            if l <= min2 {
                continue;
            }
            if drape_deviation(map, pa, pb, pc, lift).abs() > 1.0 {
                split.insert(key(ea, eb), u32::MAX);
            }
        }
        if split.is_empty() {
            break;
        }
        let mut keys: Vec<(u32, u32)> = split.keys().copied().collect();
        keys.sort_unstable();
        for k in keys {
            let (i, j) = (k.0 as usize, k.1 as usize);
            let (p, q) = (geom.positions[i], geom.positions[j]);
            let (x, z) = ((p[0] + q[0]) * 0.5, (p[2] + q[2]) * 0.5);
            let (n, relief) = overlay_surface_shading(map, x, z);
            let m = geom.positions.len() as u32;
            geom.positions.push([x, map.heightfield.sample_world(x, z) + lift, z]);
            geom.normals.push(n);
            let (u, v) = (geom.uvs[i], geom.uvs[j]);
            geom.uvs.push([(u[0] + v[0]) * 0.5, (u[1] + v[1]) * 0.5]);
            if !geom.alpha.is_empty() {
                geom.alpha.push((geom.alpha[i] + geom.alpha[j]) * 0.5);
            }
            if !geom.shade.is_empty() {
                geom.shade.push(relief);
            }
            split.insert(k, m);
        }
        let mid = |a: u32, b: u32| split.get(&key(a, b)).copied();
        let mut out: Vec<u32> = Vec::with_capacity(geom.indices.len() * 2);
        for tri in geom.indices.as_chunks::<3>().0 {
            let v = [tri[0], tri[1], tri[2]];
            let m = [mid(v[0], v[1]), mid(v[1], v[2]), mid(v[2], v[0])];
            match m.iter().filter(|x| x.is_some()).count() {
                0 => out.extend_from_slice(&v),
                1 => {
                    let r = m.iter().position(|x| x.is_some()).unwrap_or(0);
                    let (v0, v1, v2) = (v[r], v[(r + 1) % 3], v[(r + 2) % 3]);
                    let m01 = m[r].unwrap_or(v0);
                    out.extend_from_slice(&[v0, m01, v2, m01, v1, v2]);
                }
                2 => {
                    let r = (m.iter().position(|x| x.is_none()).unwrap_or(2) + 1) % 3;
                    let (v0, v1, v2) = (v[r], v[(r + 1) % 3], v[(r + 2) % 3]);
                    let (m01, m12) = (m[r].unwrap_or(v0), m[(r + 1) % 3].unwrap_or(v1));
                    out.extend_from_slice(&[m01, v1, m12, v0, m01, m12, v0, m12, v2]);
                }
                _ => {
                    let (m01, m12, m20) = (m[0].unwrap_or(v[0]), m[1].unwrap_or(v[1]), m[2].unwrap_or(v[2]));
                    out.extend_from_slice(&[v[0], m01, m20, m01, v[1], m12, m20, m12, v[2], m01, m12, m20]);
                }
            }
        }
        geom.indices = out;
    }
    raise_sunken_overlay(map, geom);
    geom.positions.len() - start
}

/// Lift the corners of every ribbon or decal triangle the ground comes up through until it is
/// [`OVERLAY_CLEAR_M`] over it, the corner nearest the bump the most. On even ground none is and the overlay keeps its own
/// small lift, under whatever stands flush there.
fn raise_sunken_overlay(map: &ScenarioMap, geom: &mut SurfaceGeom) {
    /// Between two looks at the ground, well under a cell of it: a crest that slips through
    /// shows as a patch of grass in the road.
    const STEP_M: f32 = 0.4;
    let mut raise = vec![0.0f32; geom.positions.len()];
    for tri in geom.indices.as_chunks::<3>().0 {
        let [a, b, c] = tri.map(|i| geom.positions[i as usize]);
        let longest = [(a, b), (b, c), (c, a)].iter().fold(0.0f32, |m, (p, q)| m.max((p[0] - q[0]).hypot(p[2] - q[2])));
        let steps = ((longest / STEP_M).ceil() as usize).clamp(3, 32);
        for (i, j) in (0..=steps).flat_map(|i| (0..=steps - i).map(move |j| (i, j))) {
            let (u, v) = (i as f32 / steps as f32, j as f32 / steps as f32);
            let share = [u, v, 1.0 - u - v];
            let p = [0, 1, 2].map(|k| a[k] * share[0] + b[k] * share[1] + c[k] * share[2]);
            let up: f32 = tri.iter().zip(share).map(|(&i, w)| raise[i as usize] * w).sum();
            let short = map.heightfield.sample_world(p[0], p[2]) + OVERLAY_CLEAR_M - p[1] - up;
            if short > 0.0 {
                let even = share.iter().map(|w| w * w).sum::<f32>();
                for (&i, w) in tri.iter().zip(share) {
                    raise[i as usize] = (raise[i as usize] + short * w / even).min(OVERLAY_RAISE_MOST_M);
                }
            }
        }
    }
    for (p, up) in geom.positions.iter_mut().zip(raise) {
        p[1] += up;
    }
}

fn ribbon_half_width(width: f32) -> f32 {
    if !width.is_finite() {
        return 2.0;
    }
    (width.abs() * 0.5).clamp(RIBBON_WIDTH_MIN * 0.5, RIBBON_WIDTH_MAX * 0.5)
}

fn ribbon_perp(dx: f32, dz: f32) -> Option<[f32; 2]> {
    let len = (dx * dx + dz * dz).sqrt();
    if len < 1e-4 {
        None
    } else {
        Some([-dz / len, dx / len])
    }
}

fn align_right(right: [f32; 2], prev: Option<[f32; 2]>) -> [f32; 2] {
    if let Some(prev) = prev
        && right[0] * prev[0] + right[1] * prev[1] < 0.0 {
            return [-right[0], -right[1]];
        }
    right
}

/// Right-hand offset from the centerline to the ribbon's right edge.
/// The miter is clamped so a tight bend cannot spike, and the side is kept
/// continuous so the ribbon does not twist inside out.
fn ribbon_miter(
    samples: &[poz2_map::TerrainSplinePoint],
    index: usize,
    prev_right: Option<[f32; 2]>,
) -> ([f32; 2], [f32; 2]) {
    let point = &samples[index];
    let half = ribbon_half_width(point.width);
    let incoming = if index == 0 {
        None
    } else {
        ribbon_perp(
            point.x - samples[index - 1].x,
            point.z - samples[index - 1].z,
        )
        .map(|right| align_right(right, prev_right))
    };
    let outgoing = if index + 1 >= samples.len() {
        None
    } else {
        ribbon_perp(
            samples[index + 1].x - point.x,
            samples[index + 1].z - point.z,
        )
        .map(|right| align_right(right, incoming.or(prev_right)))
    };
    let (dir, scale) = match (incoming, outgoing) {
        (Some(a), Some(b)) => {
            let mx = a[0] + b[0];
            let mz = a[1] + b[1];
            let len = (mx * mx + mz * mz).sqrt();
            if len < 1e-4 {
                (a, 1.0)
            } else {
                let dir = [mx / len, mz / len];
                let dot = (dir[0] * b[0] + dir[1] * b[1]).max(1.0 / RIBBON_MITER_MAX);
                (dir, (1.0 / dot).min(RIBBON_MITER_MAX))
            }
        }
        (Some(a), None) => (a, 1.0),
        (None, Some(b)) => (b, 1.0),
        (None, None) => (prev_right.unwrap_or([0.0, 1.0]), 1.0),
    };
    ([dir[0] * half * scale, dir[1] * half * scale], dir)
}

/// The point at `t` (0 at `p1`, 1 at `p2`) of the centripetal Catmull-Rom span through
/// `p0 p1 p2 p3`. Centripetal spacing never loops or overshoots at uneven control points.
fn catmull_rom_centripetal(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
    let knot = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt().sqrt().max(1e-3);
    let t0 = 0.0;
    let t1 = t0 + knot(p0, p1);
    let t2 = t1 + knot(p1, p2);
    let t3 = t2 + knot(p2, p3);
    let u = t1 + (t2 - t1) * t;
    let mix = |a: [f32; 2], b: [f32; 2], ta: f32, tb: f32| {
        let w = (u - ta) / (tb - ta);
        [a[0] + (b[0] - a[0]) * w, a[1] + (b[1] - a[1]) * w]
    };
    let a1 = mix(p0, p1, t0, t1);
    let a2 = mix(p1, p2, t1, t2);
    let a3 = mix(p2, p3, t2, t3);
    let b1 = mix(a1, a2, t0, t2);
    let b2 = mix(a2, a3, t1, t3);
    mix(b1, b2, t1, t2)
}

/// M80: the centreline of a road ribbon: a smooth curve through the `RCST` control points,
/// sampled at most `max_len` metres and [`RIBBON_MAX_TURN_DEG`] apart.
///
/// The control points are the knots of a curve, not the corners of a polyline: retail lays
/// 4-10 of them over a 30-190 m road, turning up to 112 degrees at one (Crossing in the
/// Woods). Joined by straight chords the road kinked at every point and its strip sheared
/// across the miter. A two-point spline stays a straight line.
fn subdivide_spline(
    points: &[poz2_map::TerrainSplinePoint],
    max_len: f32,
) -> Vec<poz2_map::TerrainSplinePoint> {
    // Finite, distinct control points.
    let mut ctrl: Vec<&poz2_map::TerrainSplinePoint> = Vec::with_capacity(points.len());
    for p in points {
        if !p.x.is_finite() || !p.z.is_finite() {
            if ctrl.is_empty() {
                return Vec::new();
            }
            continue;
        }
        if let Some(last) = ctrl.last()
            && (p.x - last.x).hypot(p.z - last.z) < 1e-4
        {
            continue;
        }
        ctrl.push(p);
    }
    let mut out = Vec::new();
    let Some(first) = ctrl.first() else {
        return out;
    };
    out.push((*first).clone());
    let xz = |p: &poz2_map::TerrainSplinePoint| [p.x, p.z];
    let max_len = max_len.max(0.25);
    // Heading of the last step laid, carried across the knots.
    let mut prev_heading: Option<f32> = None;
    for i in 0..ctrl.len().saturating_sub(1) {
        let (a, b) = (ctrl[i], ctrl[i + 1]);
        let (p1, p2) = (xz(a), xz(b));
        // Past either end the curve continues straight (the neighbour mirrored).
        let p0 = if i > 0 { xz(ctrl[i - 1]) } else { [2.0 * p1[0] - p2[0], 2.0 * p1[1] - p2[1]] };
        let p3 = if i + 2 < ctrl.len() { xz(ctrl[i + 2]) } else { [2.0 * p2[0] - p1[0], 2.0 * p2[1] - p1[1]] };
        let chord = (p2[0] - p1[0]).hypot(p2[1] - p1[1]);
        let lerp_point = |t: f32, [x, z]: [f32; 2]| poz2_map::TerrainSplinePoint {
            x,
            z,
            width: a.width + (b.width - a.width) * t,
            y_offset: a.y_offset + (b.y_offset - a.y_offset) * t,
        };
        if ctrl.len() == 2 {
            let steps = (chord / max_len).ceil().max(1.0) as usize;
            for step in 1..=steps {
                let t = step as f32 / steps as f32;
                out.push(lerp_point(t, [p1[0] + (p2[0] - p1[0]) * t, p1[1] + (p2[1] - p1[1]) * t]));
            }
            continue;
        }
        // Walk the curve finely and keep a sample whenever the next one would make the
        // step longer than `max_len` or turn it more than the limit away from the step
        // before. A curve bends hardest right at a knot, so evenly spaced samples left
        // a visible corner there; these crowd into the bend and thin out on the straights.
        let fine = ((chord * 1.12 / max_len).ceil() as usize * RIBBON_FINE_PER_STEP).clamp(32, RIBBON_MAX_FINE_SAMPLES);
        let at = |k: usize| -> (f32, [f32; 2]) {
            let t = k as f32 / fine as f32;
            (t, if k == fine { p2 } else { catmull_rom_centripetal(p0, p1, p2, p3, t) })
        };
        let heading = |from: [f32; 2], to: [f32; 2]| (to[1] - from[1]).atan2(to[0] - from[0]);
        let turn_deg = |h0: f32, h1: f32| {
            let d = h1 - h0;
            d.sin().atan2(d.cos()).abs().to_degrees()
        };
        let mut kept_in_span = 0usize;
        for k in 1..=fine {
            let last = out.last().map_or(p1, |p| [p.x, p.z]);
            let (t, here) = at(k);
            let keep = k == fine || {
                let (_, next) = at(k + 1);
                let too_long = (next[0] - last[0]).hypot(next[1] - last[1]) > max_len;
                let too_bent = prev_heading
                    .is_some_and(|h| turn_deg(h, heading(last, next)) > RIBBON_MAX_TURN_DEG);
                // The step just taken and the curve ahead of it must not fold either.
                let bends_ahead = turn_deg(heading(last, here), heading(here, next)) > RIBBON_MAX_TURN_DEG;
                too_long || too_bent || bends_ahead
            };
            if !keep || (here[0] - last[0]).hypot(here[1] - last[1]) < 1e-4 {
                continue;
            }
            // A span is never cut into more pieces than this; the knot itself always lands.
            if kept_in_span >= RIBBON_MAX_SPAN_STEPS && k != fine {
                continue;
            }
            prev_heading = Some(heading(last, here));
            out.push(lerp_point(t, here));
            kept_in_span += 1;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// M20: frozen water basins on winter maps.
//
// Retail winter scenarios keep their lakes and rivers as `H2OE/MARK` water planes
// over a sunken lakebed. On a winter map the render lays one ice sheet at each
// basin's plane: frosted white where the water is shallow or snow has drifted,
// clearer pale blue over deep water. The sheet is built per 2 m cell (the nav
// grid's size), so a later ice simulation can crack or open any cell by
// rebuilding the mesh with `build_ice_sheet_mesh(layout, |cell| look)`.
// ---------------------------------------------------------------------------

/// Edge of one ice cell, equal to the sim's 2 m nav cell.
pub const ICE_CELL_M: f32 = 2.0;
/// The sheet floats this far over the water plane so it never z-fights the lakebed.
pub const ICE_SURFACE_LIFT_M: f32 = 0.04;
/// Water shallower than this at every corner is treated as dry shore.
const ICE_MIN_DEPTH_M: f32 = 0.03;
/// Ice past the playable edge is drawn this far out; beyond it the camera never looks.
const ICE_DRAW_MARGIN_M: f32 = 48.0;
/// Open water in a broken cell sits this far under the ice surface.
pub const ICE_HOLE_DROP_M: f32 = 0.14;

/// How one cell of the sheet is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IceCellLook {
    /// Unbroken ice.
    Solid,
    /// Fractured: darker, wetter blue-grey with pale crack seams.
    Cracked,
    /// Broken through: dark open water a little under the surface.
    Hole,
}

/// The frozen cells of one map, on a grid over the whole heightfield.
#[derive(Debug, Clone)]
pub struct IceSheetLayout {
    /// World X of column 0's west edge.
    pub origin_x: f32,
    /// World Z of row 0's north edge.
    pub origin_z: f32,
    pub cell_m: f32,
    pub cols: usize,
    pub rows: usize,
    /// Water plane of each frozen cell, eased where two meet ([`ease_plane_steps`]); `NaN` on
    /// dry ground.
    pub plane: Vec<f32>,
    /// Water depth under the plane at the cell centre (0 where only a corner is wet).
    pub depth: Vec<f32>,
    /// Corners of the grid where the sheet ends over lower ground, and the plane that brings it
    /// down into that ground ([`run_into_banks`]).
    pub rim: HashMap<(usize, usize), f32>,
    /// Frozen cells under snow instead of ice ([`narrow_shallows`]).
    pub drifts: HashSet<usize>,
    /// Cells whose centre lies farther than this from the map centre on X are frozen
    /// but not drawn: the camera stops at the playable edge, so only a margin shows.
    pub draw_half_x: f32,
    /// As `draw_half_x`, on Z.
    pub draw_half_z: f32,
}

impl IceSheetLayout {
    pub fn index(&self, col: usize, row: usize) -> usize {
        row * self.cols + col
    }

    pub fn is_frozen(&self, index: usize) -> bool {
        self.plane.get(index).is_some_and(|p| p.is_finite())
    }

    pub fn frozen_count(&self) -> usize {
        self.plane.iter().filter(|p| p.is_finite()).count()
    }

    /// The cell under a world position, frozen or not.
    pub fn cell_at(&self, wx: f32, wz: f32) -> Option<usize> {
        let fx = (wx - self.origin_x) / self.cell_m;
        let fz = (wz - self.origin_z) / self.cell_m;
        if !(fx >= 0.0 && fz >= 0.0) {
            return None;
        }
        let (col, row) = (fx as usize, fz as usize);
        (col < self.cols && row < self.rows).then(|| self.index(col, row))
    }

    pub fn cell_center(&self, index: usize) -> (f32, f32) {
        let (col, row) = (index % self.cols, index / self.cols);
        (
            self.origin_x + (col as f32 + 0.5) * self.cell_m,
            self.origin_z + (row as f32 + 0.5) * self.cell_m,
        )
    }

    /// The cell shows ice and is close enough to the playable area to draw.
    pub fn is_drawn(&self, index: usize) -> bool {
        self.is_ice(index) && self.is_near(index)
    }

    /// The cell is frozen and not just a snowed-up groove.
    fn is_ice(&self, index: usize) -> bool {
        self.is_frozen(index) && !self.drifts.contains(&index)
    }

    fn is_near(&self, index: usize) -> bool {
        let (x, z) = self.cell_center(index);
        x.abs() <= self.draw_half_x && z.abs() <= self.draw_half_z
    }

    /// Ice surface height at a place on the sheet or on its very edge: one unbroken surface,
    /// hung from the corners of the cells.
    pub fn surface_at(&self, wx: f32, wz: f32) -> Option<f32> {
        let (fx, fz) = ((wx - self.origin_x) / self.cell_m, (wz - self.origin_z) / self.cell_m);
        if !(fx > -1.0 && fz > -1.0 && fx < (self.cols + 1) as f32 && fz < (self.rows + 1) as f32) {
            return None;
        }
        let (col, row) = ((fx.max(0.0) as usize).min(self.cols), (fz.max(0.0) as usize).min(self.rows));
        let (tx, tz) = ((fx - col as f32).clamp(0.0, 1.0), (fz - row as f32).clamp(0.0, 1.0));
        let corners = [(0, 0, (1.0 - tx) * (1.0 - tz)), (1, 0, tx * (1.0 - tz)), (0, 1, (1.0 - tx) * tz), (1, 1, tx * tz)];
        let hung = corners
            .into_iter()
            .filter(|&(_, _, weight)| weight > 1.0e-3)
            .filter_map(|(dc, dr, weight)| Some((corner_plane(self, col + dc, row + dr)?, weight)));
        Some(mean_height(hung)? + ICE_SURFACE_LIFT_M)
    }

    /// Stand what was built at the height of the sheet (y 0) on it.
    pub(crate) fn seat(&self, positions: &mut [[f32; 3]]) {
        for [x, y, z] in positions {
            *y += self.surface_at(*x, *z).unwrap_or(ICE_SURFACE_LIFT_M);
        }
    }
}

/// The scenario's `.options` sidecar sets `uses_ice = true` (retail frozen lakes).
pub fn scenario_uses_ice(vfs: &Vfs, map: &ScenarioMap) -> bool {
    if map.vfs_base.is_empty() {
        return false;
    }
    vfs.read(&format!("{}.options", map.vfs_base))
        .ok()
        .is_some_and(|bytes| options_text_uses_ice(&String::from_utf8_lossy(&bytes)))
}

/// `uses_ice = true` anywhere in a Lua `.options` table.
fn options_text_uses_ice(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.split("--").next().unwrap_or("");
        let Some(rest) = line.trim().strip_prefix("uses_ice") else {
            return false;
        };
        rest.trim_start()
            .strip_prefix('=')
            .is_some_and(|v| v.trim().trim_end_matches([',', ';']).trim() == "true")
    })
}

/// Winter maps: mostly snow terrain layers, or a scenario name that says so.
pub fn map_is_winter(map: &ScenarioMap) -> bool {
    if map_looks_winter(map) {
        return true;
    }
    let name = format!(
        "{} {}",
        map.info.scenario_name.to_ascii_lowercase(),
        map.vfs_base.to_ascii_lowercase()
    );
    contains_any(&name, &["winter", "snow", "frozen", "blizzard"])
}

/// Plane height of the water mark nearest to `(wx, wz)`.
pub fn nearest_water_plane(marks: &[poz2_map::WaterMark], wx: f32, wz: f32) -> Option<f32> {
    marks
        .iter()
        .filter(|m| m.x.is_finite() && m.y.is_finite() && m.z.is_finite())
        .min_by(|a, b| {
            let da = (a.x - wx).powi(2) + (a.z - wz).powi(2);
            let db = (b.x - wx).powi(2) + (b.z - wz).powi(2);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|m| m.y)
}

/// The frozen basins of a winter map (`uses_ice`, snow layers or a winter name).
/// `None` on other maps and on maps without water. What is returned is also the ice things
/// stand on ([`drawn_ice_y`]).
pub fn ice_sheet_layout(map: &ScenarioMap, uses_ice: bool) -> Option<IceSheetLayout> {
    let layout = winter_ice_layout(map, uses_ice, map.painted_ice().as_deref())?;
    show_ice(map, &layout);
    Some(layout)
}

/// From now on, things on `map` stand on this ice.
fn show_ice(map: &ScenarioMap, layout: &IceSheetLayout) {
    if let Ok(mut drawn) = DRAWN_ICE.write() {
        drawn.retain(|(base, _)| *base != map.vfs_base);
        // The match being left is still drawn while the next one loads.
        drawn.truncate(1);
        drawn.insert(0, (map.vfs_base.clone(), layout.clone()));
    }
}

fn winter_ice_layout(map: &ScenarioMap, uses_ice: bool, painted: Option<&PaintedIce>) -> Option<IceSheetLayout> {
    if !(uses_ice || map_is_winter(map)) {
        return None;
    }
    ice_sheet_layout_from_marks(map, &map.water_marks(), painted)
}

/// The sheets of the last maps loaded, newest first, by `vfs_base`.
static DRAWN_ICE: std::sync::RwLock<Vec<(String, IceSheetLayout)>> = std::sync::RwLock::new(Vec::new());

/// The top of the ice sheet drawn over `(x, z)` of a loaded map.
pub(crate) fn drawn_ice_y(map: &ScenarioMap, x: f32, z: f32) -> Option<f32> {
    let drawn = DRAWN_ICE.read().ok()?;
    let (_, layout) = drawn.iter().find(|(base, _)| *base == map.vfs_base)?;
    layout.cell_at(x, z).filter(|&i| layout.is_frozen(i)).and_then(|_| layout.surface_at(x, z))
}

/// [`winter_ice_layout`] without the winter check, for given water marks and painted ice.
pub(crate) fn ice_sheet_layout_from_marks(
    map: &ScenarioMap,
    marks: &[poz2_map::WaterMark],
    painted: Option<&PaintedIce>,
) -> Option<IceSheetLayout> {
    if marks.is_empty() {
        return None;
    }
    // The whole heightfield, not just the playable box: retail marks and lakes often
    // sit in the scenery border (Bialystok's mark is 108 m past the playable edge).
    let (hf_w, hf_h) = heightfield_extents(map);
    let width = if hf_w > 0.0 {
        hf_w
    } else {
        map.info.playable_width
    };
    let height = if hf_h > 0.0 {
        hf_h
    } else {
        map.info.playable_height
    };
    if !(width > 0.0 && height > 0.0) {
        return None;
    }
    let cols = (width / ICE_CELL_M).ceil() as usize;
    let rows = (height / ICE_CELL_M).ceil() as usize;
    let origin_x = -width * 0.5;
    let origin_z = -height * 0.5;
    let mut plane = vec![f32::NAN; cols * rows];
    let mut depth = vec![0.0; cols * rows];
    let hf = &map.heightfield;
    for row in 0..rows {
        for col in 0..cols {
            let x0 = origin_x + col as f32 * ICE_CELL_M;
            let z0 = origin_z + row as f32 * ICE_CELL_M;
            let (cx, cz) = (x0 + ICE_CELL_M * 0.5, z0 + ICE_CELL_M * 0.5);
            let Some(water) = nearest_water_plane(marks, cx, cz) else {
                continue;
            };
            // Wet if the centre or any corner lies under the plane: shore cells
            // then show the bank rising through the ice edge.
            let samples = [
                (cx, cz),
                (x0, z0),
                (x0 + ICE_CELL_M, z0),
                (x0, z0 + ICE_CELL_M),
                (x0 + ICE_CELL_M, z0 + ICE_CELL_M),
            ];
            let wet = samples
                .iter()
                .any(|&(x, z)| water - hf.sample_world(x, z) > ICE_MIN_DEPTH_M);
            if wet {
                let i = row * cols + col;
                plane[i] = water;
                depth[i] = (water - hf.sample_world(cx, cz)).max(0.0);
            }
        }
    }
    let water = flood_water_cells_from_marks(map, marks);
    let icy: Vec<bool> = (0..plane.len())
        .map(|i| {
            let at = |k: usize, origin: f32| origin + (k as f32 + 0.5) * ICE_CELL_M;
            let (x, z) = (at(i % cols, origin_x), at(i / cols, origin_z));
            painted.is_some_and(|p| p.at(x, z)) || water.plane_at(x, z).is_some()
        })
        .collect();
    keep_frozen_basins(&mut plane, &mut depth, cols, rows, origin_x, origin_z, marks, &icy);
    ease_plane_steps(&mut plane, &mut depth, cols, rows);
    let mut layout = IceSheetLayout {
        origin_x,
        origin_z,
        cell_m: ICE_CELL_M,
        cols,
        rows,
        plane,
        depth,
        rim: HashMap::new(),
        drifts: HashSet::new(),
        draw_half_x: map.info.playable_width.max(1.0) * 0.5 + ICE_DRAW_MARGIN_M,
        draw_half_z: map.info.playable_height.max(1.0) * 0.5 + ICE_DRAW_MARGIN_M,
    };
    layout.drifts = narrow_shallows(&layout);
    run_into_banks(map, &mut layout);
    (layout.frozen_count() > 0).then_some(layout)
}

/// Water at least this deep is a basin's core; the flood fill only spreads through it.
/// Retail lakes are mostly over 1 m deep, while some community maps lay flat streets
/// a hand's width under the plane (City 17 Winter: 76k cells at 0.1-0.3 m).
pub(crate) const ICE_CORE_DEPTH_M: f32 = 0.35;
/// Shallow wet cells this many cells from the core still freeze, as the shoreline.
const ICE_SHORE_RING_CELLS: usize = 2;

/// Ice lies in the basins the water marks sit in, and on `icy` ground, where the map paints ice
/// or water would be drawn. A road or an embankment cuts a river into pieces, and most of them
/// hold no mark (half of both Rzhev maps' rivers were left without ice). Any other low ground is
/// dry even when it dips under the nearest plane. The fill starts at each mark's nearest core
/// cell and at the icy core cells, spreads through 4-connected core cells, then keeps the icy
/// shallows and a shallow shore ring around what it reached.
#[allow(clippy::too_many_arguments)]
fn keep_frozen_basins(
    plane: &mut [f32],
    depth: &mut [f32],
    cols: usize,
    rows: usize,
    origin_x: f32,
    origin_z: f32,
    marks: &[poz2_map::WaterMark],
    icy: &[bool],
) {
    /// A mark on the bank still seeds the basin beside it, up to 12 m away.
    const SEED_SEARCH_CELLS: i64 = 6;
    let core = |i: usize| plane[i].is_finite() && depth[i] >= ICE_CORE_DEPTH_M;
    let mut reached = vec![false; plane.len()];
    let mut queue: VecDeque<usize> = VecDeque::new();
    for mark in marks {
        let col = ((mark.x - origin_x) / ICE_CELL_M).floor() as i64;
        let row = ((mark.z - origin_z) / ICE_CELL_M).floor() as i64;
        let mut best: Option<(i64, usize)> = None;
        for dr in -SEED_SEARCH_CELLS..=SEED_SEARCH_CELLS {
            for dc in -SEED_SEARCH_CELLS..=SEED_SEARCH_CELLS {
                let (c, r) = (col + dc, row + dr);
                if c < 0 || r < 0 || c >= cols as i64 || r >= rows as i64 {
                    continue;
                }
                let i = r as usize * cols + c as usize;
                let d2 = dc * dc + dr * dr;
                if core(i) && best.is_none_or(|(bd, _)| d2 < bd) {
                    best = Some((d2, i));
                }
            }
        }
        if let Some((_, i)) = best
            && !reached[i]
        {
            reached[i] = true;
            queue.push_back(i);
        }
    }
    for i in (0..plane.len()).filter(|&i| icy[i] && core(i)) {
        if !reached[i] {
            reached[i] = true;
            queue.push_back(i);
        }
    }
    while let Some(i) = queue.pop_front() {
        let (col, row) = (i % cols, i / cols);
        let mut visit = |n: usize| {
            if !reached[n] && core(n) {
                reached[n] = true;
                queue.push_back(n);
            }
        };
        if col > 0 {
            visit(i - 1);
        }
        if col + 1 < cols {
            visit(i + 1);
        }
        if row > 0 {
            visit(i - cols);
        }
        if row + 1 < rows {
            visit(i + cols);
        }
    }
    for (i, keep) in reached.iter_mut().enumerate() {
        *keep |= icy[i] && plane[i].is_finite();
    }
    // Shore ring: shallow wet cells next to what is frozen, one 8-neighbour step a pass.
    for _ in 0..ICE_SHORE_RING_CELLS {
        let mut grown = reached.clone();
        for (i, keep) in grown.iter_mut().enumerate() {
            if *keep || !plane[i].is_finite() {
                continue;
            }
            let (col, row) = ((i % cols) as i64, (i / cols) as i64);
            *keep = (-1i64..=1).any(|dr| {
                (-1i64..=1).any(|dc| {
                    let (c, r) = (col + dc, row + dr);
                    c >= 0
                        && r >= 0
                        && c < cols as i64
                        && r < rows as i64
                        && reached[r as usize * cols + c as usize]
                })
            });
        }
        reached = grown;
    }
    for (i, keep) in reached.into_iter().enumerate() {
        if !keep {
            plane[i] = f32::NAN;
            depth[i] = 0.0;
        }
    }
}

/// Linear RGBA of solid ice, over the ice tile (`ice_surface`): the cold dark of the river
/// under it where that is deep, paler and milkier toward the bank, where it is frozen to the
/// bed. The river is murkier in some reaches than in others.
pub fn ice_tint(depth_m: f32, wx: f32, wz: f32) -> [f32; 4] {
    let murk = value_noise(wx * 0.34 + wz * 0.12, wz * 0.44 - wx * 0.08);
    let frost = value_noise(wx * 0.9, wz * 0.9);
    let deep = smooth01((depth_m + (murk - 0.5) * 0.5 - 0.10) / 1.5);
    // Slate blue where it is a little deep, dark teal over the channel.
    let shallow = [0.62, 0.73, 0.79];
    let slate = [0.27, 0.39, 0.47];
    let channel = [0.105, 0.195, 0.225];
    let mut rgb = [0.0; 3];
    for (k, out) in rgb.iter_mut().enumerate() {
        *out = if deep < 0.5 {
            shallow[k] + (slate[k] - shallow[k]) * deep * 2.0
        } else {
            slate[k] + (channel[k] - slate[k]) * (deep * 2.0 - 1.0)
        };
    }
    let wobble = 0.86 + murk * 0.16 + frost * 0.12;
    [rgb[0] * wobble, rgb[1] * wobble, rgb[2] * wobble, 1.0]
}

/// How much of the ice at a place lies under blown snow, of 1: banked up along the shore, and
/// in long streaks out over the river, as the wind left it.
pub fn ice_snow_cover(depth_m: f32, wx: f32, wz: f32) -> f32 {
    let drift = value_noise(wx * 0.21 + wz * 0.13, wz * 0.30 - wx * 0.06);
    let bank = 1.0 - smooth01((depth_m - 0.05) / (0.45 + drift * 0.9));
    let streak = smooth01((drift - 0.60) / 0.28);
    (bank * 0.96).max(streak * 0.62)
}

/// Tint of a cell drawn with a non-solid look: cracked ice is wet and darker than the ice
/// round it.
pub fn ice_look_tint(look: IceCellLook, depth_m: f32, wx: f32, wz: f32) -> [f32; 4] {
    match look {
        IceCellLook::Solid => ice_tint(depth_m, wx, wz),
        IceCellLook::Cracked => {
            let [r, g, b, a] = ice_tint(depth_m, wx, wz);
            let wet = 0.50 + 0.12 * value_noise(wx * 1.3, wz * 1.3);
            [r * wet, g * wet, b * (wet + 0.03), a]
        }
        // No alpha: the shader keeps frost, cracks and snow off open water.
        IceCellLook::Hole => [0.05, 0.10, 0.13, 0.0],
    }
}

/// Water depth at a corner of the grid: the mean of the cells that meet there, dry ones
/// counting as none, so the ice pales evenly toward the bank and shows no cells.
fn ice_corner_depth(layout: &IceSheetLayout, col: usize, row: usize) -> f32 {
    cells_at_corner(layout, col, row).map(|i| if layout.is_frozen(i) { layout.depth[i] } else { 0.0 }).sum::<f32>() / 4.0
}

/// Frozen cells of a groove too shallow and too narrow for a river: where a road fords one, the
/// map lowers the ground a hand's width, cell by cell, and flat ice in it shows as a staircase
/// of white squares across the road. Snow has drifted into it instead ([`build_ice_snow_mesh`]).
fn narrow_shallows(layout: &IceSheetLayout) -> HashSet<usize> {
    /// Ice this many cells wide both ways is a pond, however shallow.
    const POND_CELLS: usize = 5;
    /// The shallows this near deeper water belong to it.
    const REACH_CELLS: usize = 3;
    let (cols, rows) = (layout.cols, layout.rows);
    let mut keep = vec![false; layout.plane.len()];
    let around = |i: usize, by: usize| {
        let (col, row) = (i % cols, i / cols);
        (row.saturating_sub(by)..=(row + by).min(rows - 1))
            .flat_map(move |r| (col.saturating_sub(by)..=(col + by).min(cols - 1)).map(move |c| r * cols + c))
    };
    for i in (0..layout.plane.len()).filter(|&i| layout.is_frozen(i)) {
        if layout.depth[i] >= ICE_CORE_DEPTH_M {
            around(i, REACH_CELLS).for_each(|n| keep[n] = true);
        } else if !keep[i] && around(i, POND_CELLS / 2).filter(|&n| layout.is_frozen(n)).count() == POND_CELLS * POND_CELLS {
            around(i, POND_CELLS / 2).for_each(|n| keep[n] = true);
        }
    }
    (0..layout.plane.len()).filter(|&i| layout.is_frozen(i) && !keep[i]).collect()
}

/// Bring the edge of the sheet down into its bank. Where the bank is all but level with the water
/// the ice stopped a hand's width over it, in a staircase of square cells; it now goes under
/// along the line where the two cross.
fn run_into_banks(map: &ScenarioMap, layout: &mut IceSheetLayout) {
    /// How far under the ground the edge ends (m): out of sight, the snow on it too.
    const UNDER_M: f32 = 0.02;
    let mut rim = HashMap::new();
    for row in 0..=layout.rows {
        for col in 0..=layout.cols {
            if cells_at_corner(layout, col, row).all(|i| layout.is_ice(i)) {
                continue;
            }
            let Some(plane) = corner_plane(layout, col, row) else { continue };
            let (x, z) = (layout.origin_x + col as f32 * layout.cell_m, layout.origin_z + row as f32 * layout.cell_m);
            let under = map.heightfield.sample_world(x, z) - UNDER_M - ICE_SURFACE_LIFT_M;
            if under < plane {
                rim.insert((col, row), under);
            }
        }
    }
    layout.rim = rim;
}

/// The plane at a corner of the grid: the mean of the frozen cells that meet there, or what
/// [`run_into_banks`] made of it.
fn corner_plane(layout: &IceSheetLayout, col: usize, row: usize) -> Option<f32> {
    if let Some(&plane) = layout.rim.get(&(col, row)) {
        return Some(plane);
    }
    water_plane_at_corner(layout, col, row)
}

fn water_plane_at_corner(layout: &IceSheetLayout, col: usize, row: usize) -> Option<f32> {
    mean_height(cells_at_corner(layout, col, row).map(|i| layout.plane[i]).filter(|p| p.is_finite()).map(|p| (p, 1.0)))
}

/// The weighted mean of `(height, weight)`; of equal heights, exactly that height.
fn mean_height(heights: impl Iterator<Item = (f32, f32)>) -> Option<f32> {
    let mut first = None;
    let (mut over, mut total) = (0.0, 0.0);
    for (y, weight) in heights {
        over += (y - *first.get_or_insert(y)) * weight;
        total += weight;
    }
    Some(first? + over / total)
}

/// Every mark has its own water level, and where the ice of two meets the sheet was torn along
/// a staircase of cells up to two metres high. Like a river over a sill, the higher ice comes
/// down to the lower over some metres; the banks of the lower stay as they are.
fn ease_plane_steps(plane: &mut [f32], depth: &mut [f32], cols: usize, rows: usize) {
    /// Metres down for each metre along: too little to see as a slope.
    const FALL: f32 = 0.06;
    let mut queue: VecDeque<usize> = (0..plane.len()).filter(|&i| plane[i].is_finite()).collect();
    while let Some(i) = queue.pop_front() {
        let (col, row) = (i % cols, i / cols);
        for r in row.saturating_sub(1)..=(row + 1).min(rows - 1) {
            for c in col.saturating_sub(1)..=(col + 1).min(cols - 1) {
                let n = r * cols + c;
                let across = if r != row && c != col { std::f32::consts::SQRT_2 } else { 1.0 };
                let most = plane[i] + FALL * ICE_CELL_M * across;
                if n != i && plane[n] > most + 1.0e-3 {
                    depth[n] = (depth[n] - (plane[n] - most)).max(0.0);
                    plane[n] = most;
                    queue.push_back(n);
                }
            }
        }
    }
}

/// The open water still lies under the ice, a finger below it: where the ice comes down to a
/// lower reach ([`ease_plane_steps`]), the water comes down with it. Under a drift it is out of
/// sight, below the bed.
fn keep_water_under_ice(water: &mut [WaterSheet], ice: &IceSheetLayout) {
    for sheet in water {
        for [x, y, z] in &mut sheet.positions {
            if let Some(surface) = ice.surface_at(*x, *z) {
                let half = ice.cell_m * 0.5;
                let drifted = [(-half, -half), (half, -half), (-half, half), (half, half)]
                    .into_iter()
                    .any(|(dx, dz)| ice.cell_at(*x + dx, *z + dz).is_some_and(|i| ice.drifts.contains(&i)));
                let under = if drifted { ICE_CORE_DEPTH_M } else { 0.0 };
                *y = y.min(surface - ICE_SURFACE_LIFT_M - under);
            }
        }
    }
}

/// The cells that meet at a corner of the grid.
fn cells_at_corner(layout: &IceSheetLayout, col: usize, row: usize) -> impl Iterator<Item = usize> + '_ {
    [(1, 1), (0, 1), (1, 0), (0, 0)].into_iter().filter_map(move |(dc, dr)| {
        let (c, r) = (col.checked_sub(dc)?, row.checked_sub(dr)?);
        (c < layout.cols && r < layout.rows).then(|| layout.index(c, r))
    })
}

/// The snow that lies on the sheet: its unbroken cells once more, a finger over the ice, with
/// how much snow there is in the vertex alpha. Bare cells are left out, and holes have none.
/// The drifts of [`narrow_shallows`] thin out to nothing at their edges.
pub fn build_ice_snow_mesh(layout: &IceSheetLayout, look: impl Fn(usize) -> IceCellLook) -> Mesh {
    /// Clear of the ice, and under the veins of a crack.
    const SNOW_LIFT_M: f32 = 0.008;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut colors: Vec<[f32; 4]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut shared: HashMap<(usize, usize), u32> = HashMap::new();
    let holes = crate::ice_surface::IceHoles::new(layout, |i| look(i) == IceCellLook::Hole);
    for index in (0..layout.plane.len()).filter(|&i| layout.is_drawn(i)) {
        let y = SNOW_LIFT_M;
        let (col, row) = (index % layout.cols, index / layout.cols);
        let corners = [(0usize, 0usize), (1, 0), (1, 1), (0, 1)].map(|(dc, dr)| {
            let (cc, cr) = (col + dc, row + dr);
            let x = layout.origin_x + cc as f32 * layout.cell_m;
            let z = layout.origin_z + cr as f32 * layout.cell_m;
            // It slides off ice that moves.
            let broken = cells_at_corner(layout, cc, cr).filter(|&i| layout.is_drawn(i) && look(i) != IceCellLook::Solid);
            let left = 1.0 - broken.count() as f32 * 0.22;
            (cc, cr, x, z, ice_snow_cover(ice_corner_depth(layout, cc, cr), x, z) * left)
        });
        if corners.iter().all(|c| c.4 < 0.01) {
            continue;
        }
        if holes.touches(index) {
            // Along the edge of a hole it lies on what is left of the ice.
            let cover = corners.map(|c| c.4);
            for piece in holes.carve(index).ice {
                let first = positions.len() as u32;
                for p in &piece {
                    let share = (*p - Vec2::new(corners[0].2, corners[0].3)) / layout.cell_m;
                    positions.push([p.x, y, p.y]);
                    uvs.push([p.x / crate::ice_surface::SNOW_TILE_M, p.y / crate::ice_surface::SNOW_TILE_M]);
                    colors.push([1.0, 1.0, 1.0, between_corners(cover, share)]);
                }
                indices.extend((1..piece.len() as u32 - 1).flat_map(|k| [first, first + k + 1, first + k]));
            }
            continue;
        }
        let [a, b, c, d] = corners.map(|(cc, cr, x, z, cover)| {
            *shared.entry((cc, cr)).or_insert_with(|| {
                positions.push([x, y, z]);
                // Off the ice's own tile, so the two do not repeat together.
                uvs.push([x / crate::ice_surface::SNOW_TILE_M, z / crate::ice_surface::SNOW_TILE_M]);
                colors.push([1.0, 1.0, 1.0, cover]);
                (positions.len() - 1) as u32
            })
        });
        indices.extend_from_slice(&[a, c, b, a, d, c]);
    }
    layout.seat(&mut positions);
    let mut drifted: HashMap<(usize, usize), u32> = HashMap::new();
    let mut drifts: Vec<usize> = layout.drifts.iter().copied().filter(|&i| layout.is_near(i)).collect();
    drifts.sort_unstable();
    for index in drifts {
        let (col, row) = (index % layout.cols, index / layout.cols);
        let [a, b, c, d] = [(0usize, 0usize), (1, 0), (1, 1), (0, 1)].map(|(dc, dr)| {
            let (cc, cr) = (col + dc, row + dr);
            *drifted.entry((cc, cr)).or_insert_with(|| {
                let x = layout.origin_x + cc as f32 * layout.cell_m;
                let z = layout.origin_z + cr as f32 * layout.cell_m;
                // Not the sheet's own height: that goes under the bank here.
                let y = water_plane_at_corner(layout, cc, cr).unwrap_or(0.0) + ICE_SURFACE_LIFT_M + SNOW_LIFT_M;
                let inside = cells_at_corner(layout, cc, cr).all(|i| layout.is_frozen(i));
                positions.push([x, y, z]);
                uvs.push([x / crate::ice_surface::SNOW_TILE_M, z / crate::ice_surface::SNOW_TILE_M]);
                colors.push([1.0, 1.0, 1.0, if inside { 0.9 } else { 0.0 }]);
                (positions.len() - 1) as u32
            })
        });
        indices.extend_from_slice(&[a, c, b, a, d, c]);
    }
    let n = positions.len();
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; n])
        .with_inserted_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[1.0f32, 0.0, 0.0, -1.0]; n])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(Indices::U32(indices))
}

/// What the corners of a cell (in the order (0, 0), (1, 0), (1, 1), (0, 1)) come to at `share`
/// of the way across it.
fn between_corners(corners: [f32; 4], share: Vec2) -> f32 {
    let [a, b, c, d] = corners;
    a.lerp(b, share.x).lerp(d.lerp(c, share.x), share.y)
}

fn smooth01(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One quad per drawn frozen cell. Solid cells share corner vertices and take
/// their tint from world position, so neighbours meet without seams and a large
/// lake costs about one vertex per cell; `look` picks cracked or broken cells,
/// which get their own corners.
pub fn build_ice_sheet_mesh(layout: &IceSheetLayout, look: impl Fn(usize) -> IceCellLook) -> Mesh {
    let drawn = (0..layout.plane.len())
        .filter(|&i| layout.is_drawn(i))
        .count();
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(drawn * 2);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(drawn * 2);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(drawn * 2);
    let mut indices: Vec<u32> = Vec::with_capacity(drawn * 6);
    // Shared solid corners, keyed by grid corner. Heights are over the sheet until it is seated.
    let mut shared: HashMap<(usize, usize), u32> = HashMap::with_capacity(drawn * 2);
    let holes = crate::ice_surface::IceHoles::new(layout, |i| look(i) == IceCellLook::Hole);
    for index in 0..layout.plane.len() {
        if !layout.is_drawn(index) {
            continue;
        }
        let cell_look = look(index);
        let (col, row) = (index % layout.cols, index / layout.cols);
        // Beside a hole and in it, the ice is cut along the hole's rounded edge, over water
        // that lies a little lower.
        let carved = holes.touches(index).then(|| holes.carve(index)).filter(|c| !c.rim.is_empty() || c.ice.is_empty());
        if let Some(carved) = carved {
            let corner = Vec2::new(layout.origin_x + col as f32 * layout.cell_m, layout.origin_z + row as f32 * layout.cell_m);
            let ends = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y].map(|share| corner + share * layout.cell_m);
            let water = ice_look_tint(IceCellLook::Hole, 0.0, corner.x, corner.y);
            let tints = [(0usize, 0usize), (1, 0), (1, 1), (0, 1)].map(|(dc, dr)| {
                let (cc, cr) = (col + dc, row + dr);
                let at = ends[0] + Vec2::new(dc as f32, dr as f32) * layout.cell_m;
                let sound = cells_at_corner(layout, cc, cr).any(|i| layout.is_drawn(i) && look(i) == IceCellLook::Solid);
                let as_look = if cell_look == IceCellLook::Cracked && !sound { IceCellLook::Cracked } else { IceCellLook::Solid };
                ice_look_tint(as_look, ice_corner_depth(layout, cc, cr), at.x, at.y)
            });
            let mut piece = |points: &[Vec2], y: f32, tint: &dyn Fn(Vec2) -> [f32; 4]| {
                let first = positions.len() as u32;
                for p in points {
                    positions.push([p.x, y, p.y]);
                    uvs.push([p.x / 8.0, p.y / 8.0]);
                    colors.push(tint(*p));
                }
                indices.extend((1..points.len() as u32 - 1).flat_map(|k| [first, first + k + 1, first + k]));
            };
            piece(&ends, -ICE_HOLE_DROP_M, &|_| water);
            for ice in &carved.ice {
                piece(ice, 0.0, &|p| {
                    let share = (p - corner) / layout.cell_m;
                    std::array::from_fn(|k| between_corners(tints.map(|t| t[k]), share))
                });
            }
            continue;
        }
        let mut corner_ids = [0u32; 4];
        for (k, (dc, dr)) in [(0usize, 0usize), (1, 0), (1, 1), (0, 1)]
            .into_iter()
            .enumerate()
        {
            let (cc, cr) = (col + dc, row + dr);
            let x = layout.origin_x + cc as f32 * layout.cell_m;
            let z = layout.origin_z + cr as f32 * layout.cell_m;
            let mut push = |colors: &mut Vec<[f32; 4]>| {
                positions.push([x, 0.0, z]);
                // The frost and crack texture repeats every 8 m.
                uvs.push([x / 8.0, z / 8.0]);
                let depth = ice_corner_depth(layout, cc, cr);
                let [r, g, b, a] = ice_look_tint(cell_look, depth, x, z);
                // A cracked cell darkens from its middle out: a corner it shares with sound
                // ice is as dry as that, so no square shows round it.
                let sound = cells_at_corner(layout, cc, cr).any(|i| layout.is_drawn(i) && look(i) == IceCellLook::Solid);
                colors.push(if cell_look == IceCellLook::Cracked && sound {
                    ice_tint(depth, x, z)
                } else {
                    [r, g, b, a]
                });
                (positions.len() - 1) as u32
            };
            corner_ids[k] = if cell_look == IceCellLook::Solid {
                *shared
                    .entry((cc, cr))
                    .or_insert_with(|| push(&mut colors))
            } else {
                push(&mut colors)
            };
        }
        let [a, b, c, d] = corner_ids;
        // Counter-clockwise seen from above (+Y).
        indices.extend_from_slice(&[a, c, b, a, d, c]);
    }
    layout.seat(&mut positions);
    let normals = vec![[0.0f32, 1.0, 0.0]; positions.len()];
    // The texture runs along +X and +Z, so its bumps lean that way.
    let tangents = vec![[1.0f32, 0.0, 0.0, -1.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_TANGENT, tangents)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

/// Frozen surface: clear dark ice that mirrors the sky at a low angle, matt where it is
/// frosted, with fractures inside it (`ice_surface`). Vertex colours carry the depth.
pub fn ice_sheet_material(images: &mut Assets<Image>) -> StandardMaterial {
    let [colour, roughness, bumps] = crate::ice_surface::ice_images(images);
    StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(colour),
        perceptual_roughness: 1.0,
        metallic_roughness_texture: Some(roughness),
        normal_map_texture: Some(bumps),
        metallic: 0.0,
        reflectance: 0.5,
        // A trace of light through the ice, so its shaded side is water and not a hole.
        emissive: LinearRgba::rgb(0.0015, 0.0030, 0.0036),
        ..default()
    }
}

/// Marks the frozen-basin sheet. Keeps the layout so the ice sync can rebuild the
/// mesh with cracked or broken cells.
#[derive(Component, Debug, Clone)]
pub struct IceSheetVisual {
    pub layout: IceSheetLayout,
    /// [`ice_state_signature`] of the sim ice the mesh shows now.
    pub ice_signature: u64,
    /// The veins and broken rims drawn over it, rebuilt with it.
    pub fractures: Handle<Mesh>,
    /// The snow lying on it, rebuilt with it.
    pub snow: Handle<Mesh>,
}

/// [`ice_state_signature`] of ice with no cracked or broken cell: the freshly spawned sheet.
pub const ICE_ALL_SOLID_SIGNATURE: u64 = 0xcbf2_9ce4_8422_2325;

/// How a sim ice cell draws. Land under a drawn cell (the sim froze nothing there) stays
/// solid so the sheet has no gaps.
pub fn ice_look_for_state(state: poz2_sim::IceCellState) -> IceCellLook {
    match state {
        poz2_sim::IceCellState::Land | poz2_sim::IceCellState::SolidIce => IceCellLook::Solid,
        poz2_sim::IceCellState::CrackedIce => IceCellLook::Cracked,
        poz2_sim::IceCellState::OpenWater => IceCellLook::Hole,
    }
}

/// The look of every layout cell. Drawn cells ask `state_at` at their world centre, so
/// the sheet's grid and the sim's `IceGrid` need not share cell sizes or indices.
pub fn ice_sheet_looks(
    layout: &IceSheetLayout,
    state_at: impl Fn(f32, f32) -> poz2_sim::IceCellState,
) -> Vec<IceCellLook> {
    (0..layout.plane.len())
        .map(|i| {
            if layout.is_drawn(i) {
                let (wx, wz) = layout.cell_center(i);
                ice_look_for_state(state_at(wx, wz))
            } else {
                IceCellLook::Solid
            }
        })
        .collect()
}

/// Stages of [`ice_wear`].
pub const ICE_WEAR_STAGES: u8 = 3;

/// How far a cracked cell is broken up, 0 (just cracked) to [`ICE_WEAR_STAGES`]` - 1` (about
/// to give way).
pub fn ice_wear(hp: f32) -> u8 {
    let left = hp / (poz2_sim::ICE_CELL_HP * poz2_sim::ICE_CRACK_FRACTION);
    (((1.0 - left).clamp(0.0, 1.0) * f32::from(ICE_WEAR_STAGES)) as u8).min(ICE_WEAR_STAGES - 1)
}

/// Fingerprint of the sim ice: FNV-1a over every cracked or broken cell and its state.
/// It changes whenever a cell cracks, wears on, breaks or refreezes, and equals
/// [`ICE_ALL_SOLID_SIGNATURE`] while all ice is intact.
pub fn ice_state_signature(grid: &poz2_sim::IceGrid) -> u64 {
    let mut h = ICE_ALL_SOLID_SIGNATURE;
    let mut mix = |v: u64| {
        for byte in v.to_le_bytes() {
            h ^= u64::from(byte);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for (i, state) in grid.cells.iter().enumerate() {
        let tag = match state {
            poz2_sim::IceCellState::Land | poz2_sim::IceCellState::SolidIce => continue,
            poz2_sim::IceCellState::CrackedIce => 1 + u64::from(ice_wear(grid.hp[i])),
            poz2_sim::IceCellState::OpenWater => 7u64,
        };
        mix(((i as u64) << 3) | tag);
    }
    h
}

/// The sheet's mesh for the sim ice `state_at` describes.
pub fn rebuild_ice_sheet_mesh(
    layout: &IceSheetLayout,
    state_at: impl Fn(f32, f32) -> poz2_sim::IceCellState,
) -> Mesh {
    let looks = ice_sheet_looks(layout, state_at);
    build_ice_sheet_mesh(layout, |i| {
        looks.get(i).copied().unwrap_or(IceCellLook::Solid)
    })
}

/// Spawn the ice sheet of a winter map's frozen basins.
pub fn spawn_ice_sheet(
    commands: &mut Commands,
    layout: &IceSheetLayout,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Entity {
    let layout = layout.clone();
    let mesh = meshes.add(build_ice_sheet_mesh(&layout, |_| IceCellLook::Solid));
    let material = materials.add(ice_sheet_material(images));
    let fractures =
        meshes.add(crate::ice_surface::build_ice_fracture_mesh(&layout, |_| IceCellLook::Solid, |_| 0));
    let snow = meshes.add(build_ice_snow_mesh(&layout, |_| IceCellLook::Solid));
    let snow_material = materials.add(crate::ice_surface::ice_snow_material(images));
    let fracture_material = materials.add(crate::ice_surface::ice_fracture_material());
    println!(
        "Winter map: froze {} water cells ({:.0} m2) into an ice sheet.",
        layout.frozen_count(),
        layout.frozen_count() as f32 * layout.cell_m * layout.cell_m
    );
    commands
        .spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform::IDENTITY,
            bevy::light::NotShadowCaster,
            IceSheetVisual {
                layout,
                ice_signature: ICE_ALL_SOLID_SIGNATURE,
                fractures: fractures.clone(),
                snow: snow.clone(),
            },
        ))
        .with_child((
            Mesh3d(snow),
            MeshMaterial3d(snow_material),
            bevy::light::NotShadowCaster,
            bevy::camera::visibility::NoFrustumCulling,
        ))
        .with_child((
            Mesh3d(fractures),
            MeshMaterial3d(fracture_material),
            bevy::light::NotShadowCaster,
            // Its mesh grows as the ice breaks; the box it is culled by would not.
            bevy::camera::visibility::NoFrustumCulling,
        ))
        .id()
}

/// The ground the fog sheet must clear: terrain, or the ice over a frozen basin.
pub fn frozen_surface_height(
    map: &ScenarioMap,
    ice: Option<&IceSheetLayout>,
    wx: f32,
    wz: f32,
) -> f32 {
    let ground = map.heightfield.sample_world(wx, wz);
    ice.and_then(|layout| layout.cell_at(wx, wz).filter(|&i| layout.is_frozen(i)).and_then(|_| layout.surface_at(wx, wz)))
        .map_or(ground, |ice_y| ice_y.max(ground))
}

// ---------------------------------------------------------------------------
// Milestone 26: permanent shell craters dug into the live terrain mesh.
// ---------------------------------------------------------------------------

// The hole is the simulation's: how deep, how high the churned lip on its rim, how far a stack
// of them goes down or piles up before it levels off, and the level ground under a capture point.
pub use poz2_sim::indirect::craters::{
    CRATER_FLOOR_DEPTH_SCALE as CRATER_DEPTH_SCALE, CRATER_FLOOR_LIP_FRACTION as CRATER_LIP_FRACTION,
    CRATER_FLOOR_MAX_DEPTH_M as CRATER_STACK_MAX_M, CRATER_FLOOR_MAX_RAISE_M as CRATER_RAISE_MAX_M, FlatGround,
    legacy_crater_depth,
};
use poz2_sim::indirect::craters::{
    CRATER_FLOOR_LIP_WIDTH as CRATER_LIP_WIDTH, CRATER_FLOOR_RAISE_KNEE_M as CRATER_RAISE_KNEE_M,
    CRATER_FLOOR_STACK_KNEE_M as CRATER_STACK_KNEE_M, crater_ground_share,
};
/// Where the lip peaks, as a fraction of the crater radius (on the rim itself, where
/// the bowl has climbed back to the ground, so the lip stands clear of it).
pub const CRATER_LIP_AT: f32 = 1.0;
/// The symmetric blown-dirt halo reaches this far past the rim, as a fraction of the radius.
const CRATER_SCORCH_REACH: f32 = 1.3;
/// The longest radiating scorch streak, as a fraction of the radius.
const CRATER_STREAK_REACH: f32 = 1.75;
/// How many scorch streaks radiate from a blast.
const CRATER_STREAKS: u32 = 7;
/// How much a fully scorched vertex darkens its colour (`rgb *= 1 - this * scorch`).
/// The terrain shader divides the same amount back out of its relief term.
pub const CRATER_SCORCH_DARKEN: f32 = 0.55;
/// A dug vertex may stand at most this many grid steps (in height per step) proud
/// of or sunk below its four neighbours' average: no single-vertex spikes or pits.
const CRATER_SPIKE_SLOPE: f32 = 0.75;
/// Milestone 43 deep pits: ground dug more than this (m) below its untouched height
/// starts to darken with bowl ambient occlusion...
pub const CRATER_PIT_AO_START_M: f32 = 0.25;
/// ...reaching its full strength at the floor of a deep stack.
pub const CRATER_PIT_AO_FULL_M: f32 = CRATER_STACK_MAX_M;
/// Share of light a fully deep pit floor loses (baked into the vertex relief shade,
/// which the terrain shader keeps: it divides out only the burn).
pub const CRATER_PIT_AO: f32 = 0.38;

/// Bowl occlusion factor (`rgb *= this`) of ground dug `depth_m` below its untouched
/// height: 1 down to [`CRATER_PIT_AO_START_M`], easing to `1 - CRATER_PIT_AO`.
pub fn crater_pit_occlusion(depth_m: f32) -> f32 {
    1.0 - CRATER_PIT_AO * smoother_step(CRATER_PIT_AO_START_M, CRATER_PIT_AO_FULL_M, depth_m)
}

/// The regular vertex grid of a mesh from [`build_terrain_mesh`]: row-major, `x`
/// fastest, evenly spaced but for a possibly shorter last column and row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainMeshGrid {
    pub x0: f32,
    pub z0: f32,
    pub dx: f32,
    pub dz: f32,
    pub verts_x: usize,
    pub verts_z: usize,
}

impl TerrainMeshGrid {
    /// Read the grid back from the vertex positions (one pass over the first row).
    pub fn from_positions(positions: &[[f32; 3]]) -> Option<Self> {
        if positions.len() < 4 {
            return None;
        }
        let z0 = positions[0][2];
        let verts_x = positions.iter().take_while(|p| (p[2] - z0).abs() < 1e-4).count();
        if verts_x < 2 || !positions.len().is_multiple_of(verts_x) {
            return None;
        }
        let verts_z = positions.len() / verts_x;
        if verts_z < 2 {
            return None;
        }
        let dx = positions[1][0] - positions[0][0];
        let dz = positions[verts_x][2] - z0;
        (dx > 1e-4 && dz > 1e-4).then_some(Self {
            x0: positions[0][0],
            z0,
            dx,
            dz,
            verts_x,
            verts_z,
        })
    }

    /// Inclusive vertex index span covering `[c - r, c + r]` along one axis.
    fn span(origin: f32, step: f32, count: usize, c: f32, r: f32) -> Option<(usize, usize)> {
        let lo = ((c - r - origin) / step).floor();
        let hi = ((c + r - origin) / step).ceil();
        if !lo.is_finite() || !hi.is_finite() || hi < 0.0 || lo > (count - 1) as f32 {
            return None;
        }
        Some((lo.max(0.0) as usize, (hi as usize).min(count - 1)))
    }
}

/// Vertices of a terrain mesh: the first and the last along `x`, and along `z`.
pub type GridRect = [(usize, usize); 2];

impl TerrainMeshGrid {
    /// The vertices crater `c` may dig or burn; `None` if it is off the grid or no crater.
    fn under(&self, c: &CraterDig) -> Option<GridRect> {
        if !(c.x.is_finite() && c.z.is_finite() && c.radius > 0.05) {
            return None;
        }
        let reach = c.radius * CRATER_STREAK_REACH.max(CRATER_LIP_AT + 3.0 * CRATER_LIP_WIDTH);
        Some([
            Self::span(self.x0, self.dx, self.verts_x, c.x, reach + self.dx)?,
            Self::span(self.z0, self.dz, self.verts_z, c.z, reach + self.dz)?,
        ])
    }

    /// The vertices [`dig_terrain_craters_over`] may have changed when it dug `craters`: those
    /// under them and the next ones round these, whose normals lean toward the hole.
    pub fn changed_by(&self, craters: &[CraterDig]) -> Vec<GridRect> {
        let wider = |(from, to): (usize, usize), count: usize| (from.saturating_sub(1), (to + 1).min(count - 1));
        let under = craters.iter().filter_map(|c| self.under(c));
        under.map(|[x, z]| [wider(x, self.verts_x), wider(z, self.verts_z)]).collect()
    }

    fn vertices(&self, [(x0, x1), (z0, z1)]: GridRect) -> impl Iterator<Item = usize> + use<> {
        let across = self.verts_x;
        (z0..=z1).flat_map(move |iz| iz * across + x0..=iz * across + x1)
    }

    /// How steep ground of the heights `h` is at vertex `i`, along `x` and along `z`.
    fn slope_at(&self, h: &dyn Fn(usize) -> f32, i: usize) -> (f32, f32) {
        let vx = self.verts_x;
        let (ix, iz) = (i % vx, i / vx);
        let (l, r) = (ix.saturating_sub(1), (ix + 1).min(vx - 1));
        let (d, u) = (iz.saturating_sub(1), (iz + 1).min(self.verts_z - 1));
        let gx = if r > l { (h(iz * vx + r) - h(iz * vx + l)) / ((r - l) as f32 * self.dx) } else { 0.0 };
        let gz = if u > d { (h(u * vx + ix) - h(d * vx + ix)) / ((u - d) as f32 * self.dz) } else { 0.0 };
        (gx, gz)
    }
}

/// One crater to dig: `depth` is how much deeper to dig than already dug (a merged
/// crater only deepens), `scorch` how strongly to burn the ground (`0..=1`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CraterDig {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub depth: f32,
    pub scorch: f32,
    /// Heavy (green) cover: a tall churned rim round a wide charred floor, to be told from a
    /// light one at a glance.
    pub heavy: bool,
}

/// The bowl part of a crater `r` metres from its centre: `-depth * (1 - (r/R)^2)^1.5`.
pub fn crater_bowl(r: f32, radius: f32, depth: f32) -> f32 {
    if radius <= 1e-3 || depth == 0.0 {
        return 0.0;
    }
    let t = r / radius;
    if t < 1.0 { -depth * (1.0 - t * t).powf(1.5) } else { 0.0 }
}

/// The churned-dirt lip of a crater `r` metres from its centre: a ridge
/// `+CRATER_LIP_FRACTION * depth` high on the rim.
pub fn crater_lip(r: f32, radius: f32, depth: f32) -> f32 {
    if radius <= 1e-3 || depth == 0.0 {
        return 0.0;
    }
    let u = (r / radius - CRATER_LIP_AT) / CRATER_LIP_WIDTH;
    if u.abs() < 3.0 {
        CRATER_LIP_FRACTION * depth * (-u * u).exp()
    } else {
        0.0
    }
}

/// Vertical displacement `r` metres from a crater's centre: a bowl
/// `-depth * (1 - (r/R)^2)^1.5` with a churned-dirt lip `+0.22 * depth` on the rim.
/// `depth` is the dug depth (the sim depth times [`CRATER_DEPTH_SCALE`]).
pub fn crater_displacement(r: f32, radius: f32, depth: f32) -> f32 {
    crater_bowl(r, radius, depth) + crater_lip(r, radius, depth)
}

/// How much taller the rim of a heavy crater is than its depth alone would make it.
pub const HEAVY_CRATER_RIM: f32 = 1.35;

/// Burn of the ground `r` metres from the centre of a heavy crater: charred black over most of
/// its floor, churned dark earth up to the rim, and blown dirt around like [`crater_scorch`].
pub fn heavy_crater_scorch(r: f32, radius: f32) -> f32 {
    if radius <= 1e-3 {
        return 0.0;
    }
    let t = r / radius;
    if t < 1.0 {
        (1.35 - 0.85 * t * t).clamp(0.0, 1.0)
    } else {
        // It goes on where the floor's burn ends, half burnt.
        crater_scorch(r, radius) * (0.5 / 0.3)
    }
}

/// Burn of the ground `r` metres from a crater's centre: charcoal ash (1) in the
/// middle, raw brown dirt (~0.3) at the rim, nothing past [`CRATER_SCORCH_REACH`].
pub fn crater_scorch(r: f32, radius: f32) -> f32 {
    if radius <= 1e-3 {
        return 0.0;
    }
    let t = r / radius;
    if t < 1.0 {
        (1.05 - 0.75 * t.powf(1.5)).clamp(0.0, 1.0)
    } else if t < CRATER_SCORCH_REACH {
        let f = (CRATER_SCORCH_REACH - t) / (CRATER_SCORCH_REACH - 1.0);
        0.30 * f * f
    } else {
        0.0
    }
}

/// A repeatable pseudo-random number in `0..1` from an integer.
fn crater_hash(mut v: u32) -> f32 {
    v ^= v >> 16;
    v = v.wrapping_mul(0x7feb_352d);
    v ^= v >> 15;
    v = v.wrapping_mul(0x846c_a68b);
    v ^= v >> 16;
    (v >> 8) as f32 / (1u32 << 24) as f32
}

/// The streak pattern of a crater, fixed by where it is (a crater dug twice keeps
/// its streaks).
pub fn crater_seed(x: f32, z: f32) -> u32 {
    let qx = (x * 8.0).round() as i32 as u32;
    let qz = (z * 8.0).round() as i32 as u32;
    qx.wrapping_mul(0x9e37_79b1) ^ qz.wrapping_mul(0x85eb_ca77).rotate_left(13)
}

/// Radiating blast scorch at `(dx, dz)` from a crater's centre: [`CRATER_STREAKS`]
/// dark tapering rays from the rim out to [`CRATER_STREAK_REACH`], each with its own
/// angle, length and width from `seed`. `0..=1`, added over [`crater_scorch`].
pub fn crater_streak_scorch(dx: f32, dz: f32, radius: f32, seed: u32) -> f32 {
    if radius <= 1e-3 {
        return 0.0;
    }
    let r = (dx * dx + dz * dz).sqrt();
    let t = r / radius;
    if !(0.9..CRATER_STREAK_REACH).contains(&t) {
        return 0.0;
    }
    let angle = dz.atan2(dx);
    let spin = crater_hash(seed) * std::f32::consts::TAU;
    let mut best = 0.0f32;
    for k in 0..CRATER_STREAKS {
        let h = |salt: u32| crater_hash(seed ^ (k + 1).wrapping_mul(0x27d4_eb2d) ^ salt);
        let at = spin + (k as f32 + 0.7 * (h(1) - 0.5)) * std::f32::consts::TAU / CRATER_STREAKS as f32;
        let len = 1.3 + (CRATER_STREAK_REACH - 1.3) * h(2);
        if t >= len {
            continue;
        }
        // Angular distance as arc length, so a ray keeps its width and tapers to a point.
        let mut da = (angle - at).rem_euclid(std::f32::consts::TAU);
        if da > std::f32::consts::PI {
            da -= std::f32::consts::TAU;
        }
        let along = ((t - 0.9) / (len - 0.9)).clamp(0.0, 1.0);
        let half_w = radius * (0.10 + 0.08 * h(3)) * (1.0 - 0.75 * along);
        let across = (da * r) / half_w.max(1e-3);
        let fade = 1.0 - along * along;
        best = best.max((0.55 + 0.25 * h(4)) * fade * (-across * across).exp());
    }
    best
}

/// Smooth union of two bowl depths (both `<= 0`): the deeper wins, with a soft
/// crease where two holes meet instead of a sharp ridge. Its softness scales with
/// the shallower one, so it fades out continuously at either crater's edge.
fn crater_bowl_union(a: f32, b: f32) -> f32 {
    if a >= 0.0 {
        return b;
    }
    if b >= 0.0 {
        return a;
    }
    let k = 0.5 * a.abs().min(b.abs());
    let h = (k - (a - b).abs()).max(0.0) / k.max(1e-6);
    a.min(b) - h * h * k * 0.25
}

/// Linear up to `knee`, then easing into `cap` (never reached).
fn crater_soft_cap(x: f32, knee: f32, cap: f32) -> f32 {
    if x <= knee { x } else { knee + (cap - knee) * ((x - knee) / (cap - knee)).tanh() }
}

/// Inverse of [`crater_soft_cap`].
fn crater_soft_uncap(y: f32, knee: f32, cap: f32) -> f32 {
    if y <= knee {
        y
    } else {
        knee + (cap - knee) * ((y - knee) / (cap - knee)).clamp(0.0, 0.999).atanh()
    }
}

/// How far (m, positive down) a vertex already dug `e` below its untouched height
/// ends up after digging `add` more (negative `add` piles dirt up). Deep stacks of
/// craters and tall dirt piles both level off softly instead of spiking.
fn crater_stack(e: f32, add: f32) -> f32 {
    let un = |e: f32| {
        if e >= 0.0 {
            crater_soft_uncap(e, CRATER_STACK_KNEE_M, CRATER_STACK_MAX_M)
        } else {
            -crater_soft_uncap(-e, CRATER_RAISE_KNEE_M, CRATER_RAISE_MAX_M)
        }
    };
    let raw = un(e) + add;
    if raw >= 0.0 {
        crater_soft_cap(raw, CRATER_STACK_KNEE_M, CRATER_STACK_MAX_M)
    } else {
        -crater_soft_cap(-raw, CRATER_RAISE_KNEE_M, CRATER_RAISE_MAX_M)
    }
}

/// The untouched vertex heights of a terrain mesh, kept before its first crater so
/// later digs can level off deep stacks (see [`dig_terrain_craters_over`]).
pub fn terrain_base_heights(mesh: &Mesh) -> Option<Vec<f32>> {
    use bevy::mesh::VertexAttributeValues;
    match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(p)) => Some(p.iter().map(|p| p[1]).collect()),
        _ => None,
    }
}

/// [`dig_terrain_craters_over`] without the untouched heights: digs simply add up.
pub fn dig_terrain_craters(mesh: &mut Mesh, craters: &[CraterDig]) -> usize {
    dig_terrain_craters_over(mesh, craters, None)
}

/// Dig `craters` into a terrain mesh built by [`build_terrain_mesh`]: vertices inside
/// each radius drop into a bowl [`CRATER_DEPTH_SCALE`] times the sim depth with a
/// raised churned lip, and the vertex colours burn: rgb darkens and alpha drops to
/// `1 - scorch` (the terrain shader paints ash, mud and blast streaks from it).
///
/// Overlapping craters of one batch merge smoothly (the deeper bowl wins, the higher
/// lip wins). With `base` (the mesh's untouched heights, from
/// [`terrain_base_heights`]) the total dig levels off below [`CRATER_STACK_MAX_M`] however many
/// shells stack up. A vertex left standing proud of (or sunk below) its neighbours
/// is pulled back toward them, so nothing spikes, and the normals of every vertex
/// that moved and its ring are recomputed from the actual dug grid. Burns only ever
/// darken; nothing heals. Returns how many vertices moved.
pub fn dig_terrain_craters_over(mesh: &mut Mesh, craters: &[CraterDig], base: Option<&[f32]>) -> usize {
    dig_terrain_craters_around(mesh, craters, base, &[])
}

/// [`dig_terrain_craters_over`] but for the ground `flat`, which stays level under a capture
/// point's pedestal (it burns like the rest).
pub fn dig_terrain_craters_around(mesh: &mut Mesh, craters: &[CraterDig], base: Option<&[f32]>, flat: &[FlatGround]) -> usize {
    use bevy::mesh::VertexAttributeValues;
    let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return 0;
    };
    let Some(grid) = TerrainMeshGrid::from_positions(positions) else {
        return 0;
    };
    let n = positions.len();
    let base = base.filter(|b| b.len() == n);
    // M85: taken out of the mesh and put back, not copied: a retail map has up to a million
    // vertices, and a shell changes a hundred.
    let Some(VertexAttributeValues::Float32x3(mut positions)) = mesh.remove_attribute(Mesh::ATTRIBUTE_POSITION) else {
        return 0;
    };
    let mut normals = match mesh.remove_attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(VertexAttributeValues::Float32x3(nr)) if nr.len() == n => nr,
        _ => vec![[0.0, 1.0, 0.0]; n],
    };
    let mut colors = match mesh.remove_attribute(Mesh::ATTRIBUTE_COLOR) {
        Some(VertexAttributeValues::Float32x4(c)) if c.len() == n => c,
        _ => vec![[1.0; 4]; n],
    };
    let mut ground = DugGround { grid, flat, positions: &mut positions, normals: &mut normals, colors: &mut colors };
    let moved = ground.dig(craters, base, None);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    moved
}

/// The vertices of a terrain mesh, taken out of it to be dug.
struct DugGround<'a> {
    grid: TerrainMeshGrid,
    /// What craters leave level.
    flat: &'a [FlatGround],
    positions: &'a mut Vec<[f32; 3]>,
    normals: &'a mut Vec<[f32; 3]>,
    colors: &'a mut Vec<[f32; 4]>,
}

impl DugGround<'_> {
    /// [`dig_terrain_craters_over`], or with `only` in those vertices alone and without their
    /// normals.
    fn dig(&mut self, craters: &[CraterDig], base: Option<&[f32]>, only: Option<&HashSet<usize>>) -> usize {
        let Self { grid, flat, positions, normals, colors } = self;
        // Vertex -> (bowl, lip) of this batch, merged across overlapping craters.
        let mut digs: HashMap<usize, (f32, f32)> = HashMap::new();
        for c in craters {
            let Some([(ix0, ix1), (iz0, iz1)]) = grid.under(c) else {
                continue;
            };
            let depth = c.depth.max(0.0) * CRATER_DEPTH_SCALE;
            let reach = c.radius * CRATER_STREAK_REACH.max(CRATER_LIP_AT + 3.0 * CRATER_LIP_WIDTH);
            let seed = crater_seed(c.x, c.z);
            let scorch = c.scorch.clamp(0.0, 1.0);
            // BUG-107: the rim hugs the ground it lands on. Its height is cut by the slope of
            // the untouched ground under the crater and roughened round the ring, so a rim on
            // a hillside or a road lies flush instead of standing out as a floating donut.
            let slope = match base {
                Some(b) => crater_ground_slope(grid, &|i| b[i], c.x, c.z, c.radius),
                None => crater_ground_slope(grid, &|i| positions[i][1], c.x, c.z, c.radius),
            };
            let rim_scale = crater_rim_slope_scale(slope) * if c.heavy { HEAVY_CRATER_RIM } else { 1.0 };
            for iz in iz0..=iz1 {
                for ix in ix0..=ix1 {
                    let i = iz * grid.verts_x + ix;
                    if only.is_some_and(|only| !only.contains(&i)) {
                        continue;
                    }
                    let [px, _, pz] = positions[i];
                    let (ddx, ddz) = (px - c.x, pz - c.z);
                    let r = (ddx * ddx + ddz * ddz).sqrt();
                    if r > reach {
                        continue;
                    }
                    let b = crater_bowl(r, c.radius, depth);
                    let l = crater_lip(r, c.radius, depth) * rim_scale * crater_rim_noise(ddx, ddz, seed);
                    if b != 0.0 || l != 0.0 {
                        let e = digs.entry(i).or_insert((0.0, 0.0));
                        e.0 = crater_bowl_union(e.0, b);
                        e.1 = e.1.max(l);
                    }
                    let floor = if c.heavy { heavy_crater_scorch(r, c.radius) } else { crater_scorch(r, c.radius) };
                    let burn = floor.max(crater_streak_scorch(ddx, ddz, c.radius, seed)) * scorch;
                    let had = (1.0 - colors[i][3]).clamp(0.0, 1.0);
                    if burn > had + 1e-4 {
                        let k = (1.0 - CRATER_SCORCH_DARKEN * burn) / (1.0 - CRATER_SCORCH_DARKEN * had);
                        for v in colors[i].iter_mut().take(3) {
                            *v *= k;
                        }
                        colors[i][3] = 1.0 - burn;
                    }
                }
            }
        }
        // What moves, and how high it stood.
        let mut before: HashMap<usize, f32> = HashMap::with_capacity(digs.len());
        for (&i, &(b, l)) in &digs {
            let [x, was, z] = positions[i];
            let disp = (b + l) * crater_ground_share(flat, x, z);
            if disp == 0.0 {
                continue;
            }
            positions[i][1] = match base {
                Some(base) => base[i] - crater_stack(base[i] - was, -disp),
                None => was + disp,
            };
            before.insert(i, was);
        }
        let moved_ids: Vec<usize> = before.keys().copied().collect();
        let moved = moved_ids.len();
        if moved > 0 {
            let vx = grid.verts_x;
            let neighbours = |i: usize| -> Option<[usize; 4]> {
                let (ix, iz) = (i % vx, i / vx);
                (ix > 0 && iz > 0 && ix + 1 < vx && iz + 1 < grid.verts_z).then(|| [i - 1, i + 1, i - vx, i + vx])
            };
            // Spike limiter: two Jacobi passes pull outliers back toward their neighbours.
            let max_dev = CRATER_SPIKE_SLOPE * grid.dx.min(grid.dz);
            for _ in 0..2 {
                let snap: Vec<(usize, f32)> = moved_ids
                    .iter()
                    .filter_map(|&i| {
                        let nb = neighbours(i)?;
                        let avg = nb.iter().map(|&j| positions[j][1]).sum::<f32>() * 0.25;
                        let dev = positions[i][1] - avg;
                        (dev.abs() > max_dev).then(|| (i, avg + dev.signum() * max_dev))
                    })
                    .collect();
                if snap.is_empty() {
                    break;
                }
                for (i, y) in snap {
                    positions[i][1] = y;
                }
            }
            // Deep pits: bake bowl occlusion into the relief shade by how far each vertex
            // now sits below its untouched height. The ratio against its depth before this
            // batch keeps repeat digs from compounding. Needs `base`: without it the old
            // depth is unknown, so plain digs stay as they were.
            if let Some(base) = base {
                for &i in &moved_ids {
                    let k = crater_pit_occlusion(base[i] - positions[i][1])
                        / crater_pit_occlusion(base[i] - before[&i]);
                    if k < 1.0 - 1e-4 || k > 1.0 + 1e-4 {
                        for v in colors[i].iter_mut().take(3) {
                            *v *= k;
                        }
                    }
                }
            }
            if only.is_some() {
                return moved;
            }
            // Normals from the dug grid: the surface's own slope plus exactly what the dig
            // changed, so the hole shades crisply and the ring blends into untouched ground.
            let mut ring: HashSet<usize> = HashSet::with_capacity(moved * 2);
            for &i in &moved_ids {
                let (ix, iz) = (i % vx, i / vx);
                for (ox, oz) in [(0i64, 0i64), (-1, 0), (1, 0), (0, -1), (0, 1)] {
                    let (jx, jz) = (ix as i64 + ox, iz as i64 + oz);
                    if jx >= 0 && jz >= 0 && (jx as usize) < vx && (jz as usize) < grid.verts_z {
                        ring.insert(jz as usize * vx + jx as usize);
                    }
                }
            }
            for i in ring {
                let was = grid.slope_at(&|j| before.get(&j).copied().unwrap_or(positions[j][1]), i);
                let now = grid.slope_at(&|j| positions[j][1], i);
                normals[i] = leaned(normals[i], (now.0 - was.0, now.1 - was.1));
            }
        }
        moved
    }
}

/// `normal` on ground that got steeper by `(gx, gz)`.
fn leaned(normal: [f32; 3], (gx, gz): (f32, f32)) -> [f32; 3] {
    if gx == 0.0 && gz == 0.0 {
        return normal;
    }
    let [nx, ny, nz] = normal;
    let ny = ny.max(0.05);
    let (sx, sz) = (-nx / ny + gx, -nz / ny + gz);
    Vec3::new(-sx, 1.0, -sz).normalize_or(Vec3::Y).to_array()
}

/// The ground's own normals and colours where craters were dug since: with the untouched
/// heights all that it takes to fill one in again.
#[derive(Default)]
pub struct PristineGround {
    kept: HashMap<usize, ([f32; 3], [f32; 4])>,
}

impl PristineGround {
    /// Remember what `craters` are about to change in `mesh`.
    pub fn keep(&mut self, mesh: &Mesh, craters: &[CraterDig]) {
        use bevy::mesh::VertexAttributeValues as V;
        let (Some(V::Float32x3(positions)), Some(V::Float32x3(normals)), Some(V::Float32x4(colors))) = (
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
            mesh.attribute(Mesh::ATTRIBUTE_COLOR),
        ) else {
            return;
        };
        let Some(grid) = TerrainMeshGrid::from_positions(positions) else { return };
        for i in grid.changed_by(craters).into_iter().flat_map(|rect| grid.vertices(rect)) {
            if let (Some(n), Some(c)) = (normals.get(i), colors.get(i)) {
                self.kept.entry(i).or_insert((*n, *c));
            }
        }
    }

    pub fn clear(&mut self) {
        self.kept.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.kept.len()
    }
}

/// Fill the craters `gone` in again: the ground under them is as if only those `left` had ever
/// been dug, batch after batch as they were. `base` are the untouched heights and `pristine`
/// what the digs before kept; `flat` is what [`dig_terrain_craters_around`] left level.
pub fn refill_terrain_craters(
    mesh: &mut Mesh,
    gone: &[CraterDig],
    left: &[Vec<CraterDig>],
    base: &[f32],
    pristine: &mut PristineGround,
    flat: &[FlatGround],
) {
    use bevy::mesh::VertexAttributeValues as V;
    let (Some(V::Float32x3(positions)), Some(V::Float32x3(normals)), Some(V::Float32x4(colors))) = (
        mesh.attribute(Mesh::ATTRIBUTE_POSITION),
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
        mesh.attribute(Mesh::ATTRIBUTE_COLOR),
    ) else {
        return;
    };
    let n = positions.len();
    let Some(grid) = TerrainMeshGrid::from_positions(positions).filter(|_| [base.len(), normals.len(), colors.len()] == [n; 3]) else {
        return;
    };
    let (Some(V::Float32x3(mut positions)), Some(V::Float32x3(mut normals)), Some(V::Float32x4(mut colors))) = (
        mesh.remove_attribute(Mesh::ATTRIBUTE_POSITION),
        mesh.remove_attribute(Mesh::ATTRIBUTE_NORMAL),
        mesh.remove_attribute(Mesh::ATTRIBUTE_COLOR),
    ) else {
        return;
    };
    let holes = grid.changed_by(gone);
    let here: HashSet<usize> = holes.iter().flat_map(|rect| grid.vertices(*rect)).collect();
    for &i in &here {
        positions[i][1] = base[i];
        if let Some((normal, color)) = pristine.kept.get(&i) {
            (normals[i], colors[i]) = (*normal, *color);
        }
    }
    let meets = |c: &CraterDig| {
        let [x, z] = grid.changed_by(std::slice::from_ref(c)).first().copied()?;
        holes.iter().any(|[hx, hz]| x.0 <= hx.1 && hx.0 <= x.1 && z.0 <= hz.1 && hz.0 <= z.1).then_some([x, z])
    };
    let mut dug: HashSet<usize> = HashSet::new();
    let mut ground = DugGround { grid, flat, positions: &mut positions, normals: &mut normals, colors: &mut colors };
    for batch in left {
        let near: Vec<CraterDig> = batch.iter().filter(|c| meets(c).is_some()).copied().collect();
        dug.extend(near.iter().filter_map(meets).flat_map(|rect| grid.vertices(rect)).filter(|i| here.contains(i)));
        ground.dig(&near, Some(base), Some(&here));
    }
    for &i in &here {
        let (was, now) = (grid.slope_at(&|j| base[j], i), grid.slope_at(&|j| positions[j][1], i));
        normals[i] = leaned(normals[i], (now.0 - was.0, now.1 - was.1));
        if !dug.contains(&i) {
            pristine.kept.remove(&i);
        }
    }
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
}

// ---------------------------------------------------------------------------------------
// BUG-107: crater rims that hug the slope, and roads and decals that sink into craters.
// JD: a Demo Charge crater on a road sank the ground, but the road ribbon stayed flat
// over it like a bridge (feet and selection rings buried under it) and the rim stood
// out as a floating brown donut on hills and roads.
// ---------------------------------------------------------------------------------------

/// Ground slope (rise over run) at which a crater rim is cut to half its flat-ground
/// height. Ejecta on a hillside slides away: the rim of a crater on a 15% slope stands
/// half as tall, on a 40% slope about an eighth.
pub const CRATER_RIM_SLOPE_KNEE: f32 = 0.15;
/// Share of the rim height the organic noise may add or take away (`±`).
pub const CRATER_RIM_NOISE: f32 = 0.12;
/// Height a road ribbon re-seated into a crater keeps over the dug ground (m).
pub const ROAD_CRATER_LIFT_M: f32 = 0.035;
/// Height a ground decal re-seated into a crater keeps over the dug ground (m).
pub const DECAL_CRATER_LIFT_M: f32 = 0.03;
/// Longest overlay edge left near a crater, as a share of the terrain cell.
const OVERLAY_CRATER_EDGE_CELLS: f32 = 0.5;
/// Refinement passes per conform: each bisects the longest edge of every triangle near
/// a crater, so a 24 m road quad comes down to half a metre in a dozen passes.
const OVERLAY_REFINE_PASSES: usize = 16;

/// How tall a crater rim stands on ground sloping `slope` (rise over run), as a share of
/// its flat-ground height: 1 on the flat, easing to 0 on steep ground, so a rim on a
/// hillside lies flush with the slope instead of standing out as a ring.
pub fn crater_rim_slope_scale(slope: f32) -> f32 {
    if !slope.is_finite() {
        return 1.0;
    }
    let s = slope.abs() / CRATER_RIM_SLOPE_KNEE;
    1.0 / (1.0 + s * s)
}

/// Organic irregularity of a crater rim at `(dx, dz)` from its centre: a smooth multiple
/// of the rim height in `1 ± CRATER_RIM_NOISE`, three low harmonics around the ring with
/// phases fixed by `seed`, so no two craters share a rim and none is a perfect donut.
pub fn crater_rim_noise(dx: f32, dz: f32, seed: u32) -> f32 {
    if dx == 0.0 && dz == 0.0 {
        return 1.0;
    }
    let a = dz.atan2(dx);
    let p = |k: u32| crater_hash(seed ^ k.wrapping_mul(0x9e37_79b9)) * std::f32::consts::TAU;
    let n = 0.5 * (2.0 * a + p(1)).sin() + 0.3 * (3.0 * a + p(2)).sin() + 0.2 * (5.0 * a + p(3)).sin();
    1.0 + CRATER_RIM_NOISE * n
}

/// The rim of a crater shaped to its ground: [`crater_lip`] cut by
/// [`crater_rim_slope_scale`] of the local `slope` and roughened by [`crater_rim_noise`].
pub fn crater_rim_on_slope(dx: f32, dz: f32, radius: f32, depth: f32, slope: f32, seed: u32) -> f32 {
    let r = (dx * dx + dz * dz).sqrt();
    crater_lip(r, radius, depth) * crater_rim_slope_scale(slope) * crater_rim_noise(dx, dz, seed)
}

/// Mean ground slope (rise over run) across a crater of `radius` at `(x, z)`, from the
/// heights `h` of `grid`'s vertices: central differences a radius either side.
fn crater_ground_slope(grid: &TerrainMeshGrid, h: &dyn Fn(usize) -> f32, x: f32, z: f32, radius: f32) -> f32 {
    let at = |px: f32, pz: f32| grid.surface_height(h, px, pz);
    let r = radius.max(grid.dx.max(grid.dz));
    match (at(x - r, z), at(x + r, z), at(x, z - r), at(x, z + r)) {
        (Some(w), Some(e), Some(s), Some(n)) => {
            let (gx, gz) = ((e - w) / (2.0 * r), (n - s) / (2.0 * r));
            (gx * gx + gz * gz).sqrt()
        }
        _ => 0.0,
    }
}

impl TerrainMeshGrid {
    /// Height of the drawn terrain surface at `(x, z)`: the exact triangle the point lies
    /// on (fine cells split along the c-b diagonal, as [`build_terrain_mesh`] draws them),
    /// with vertex heights from `h`. `None` off the grid.
    pub fn surface_height(&self, h: &dyn Fn(usize) -> f32, x: f32, z: f32) -> Option<f32> {
        if !(x.is_finite() && z.is_finite()) || self.verts_x < 2 || self.verts_z < 2 {
            return None;
        }
        let fx = (x - self.x0) / self.dx;
        let fz = (z - self.z0) / self.dz;
        let (max_x, max_z) = ((self.verts_x - 1) as f32, (self.verts_z - 1) as f32);
        if fx < -1e-4 || fz < -1e-4 || fx > max_x + 1e-4 || fz > max_z + 1e-4 {
            return None;
        }
        let ix = (fx.floor().max(0.0) as usize).min(self.verts_x - 2);
        let iz = (fz.floor().max(0.0) as usize).min(self.verts_z - 2);
        let (tx, tz) = ((fx - ix as f32).clamp(0.0, 1.0), (fz - iz as f32).clamp(0.0, 1.0));
        let a = iz * self.verts_x + ix;
        let (ha, hb, hc, hd) = (h(a), h(a + 1), h(a + self.verts_x), h(a + self.verts_x + 1));
        Some(if tx + tz <= 1.0 {
            ha + (hb - ha) * tx + (hc - ha) * tz
        } else {
            hd + (hc - hd) * (1.0 - tx) + (hb - hd) * (1.0 - tz)
        })
    }
}

/// A copy of the terrain surface around some craters: the live (dug) vertex heights and
/// the untouched ones, on a sub-grid of the terrain mesh. Small, so overlay meshes can be
/// rewritten while the terrain mesh stays borrowed elsewhere.
#[derive(Clone, Debug)]
pub struct TerrainSurfacePatch {
    /// The patch's own grid (same spacing as the terrain mesh).
    pub grid: TerrainMeshGrid,
    heights: Vec<f32>,
    base: Option<Vec<f32>>,
}

impl TerrainSurfacePatch {
    /// Copy the rect `(min_x, min_z)..(max_x, max_z)` (plus one cell) of a terrain mesh
    /// from [`build_terrain_mesh`]. `base_heights` are its untouched heights
    /// ([`terrain_base_heights`], kept before the first crater); without them every
    /// overlay vertex near a crater is re-seated, with them only where the ground moved.
    pub fn from_mesh(terrain: &Mesh, base_heights: Option<&[f32]>, min_x: f32, min_z: f32, max_x: f32, max_z: f32) -> Option<Self> {
        use bevy::mesh::VertexAttributeValues;
        let Some(VertexAttributeValues::Float32x3(positions)) = terrain.attribute(Mesh::ATTRIBUTE_POSITION) else {
            return None;
        };
        let grid = TerrainMeshGrid::from_positions(positions)?;
        let base_heights = base_heights.filter(|b| b.len() == positions.len());
        let (ix0, ix1) = TerrainMeshGrid::span(grid.x0, grid.dx, grid.verts_x, (min_x + max_x) * 0.5, (max_x - min_x) * 0.5 + grid.dx)?;
        let (iz0, iz1) = TerrainMeshGrid::span(grid.z0, grid.dz, grid.verts_z, (min_z + max_z) * 0.5, (max_z - min_z) * 0.5 + grid.dz)?;
        if ix1 <= ix0 || iz1 <= iz0 {
            return None;
        }
        let (vx, vz) = (ix1 - ix0 + 1, iz1 - iz0 + 1);
        let mut heights = Vec::with_capacity(vx * vz);
        let mut base = base_heights.map(|_| Vec::with_capacity(vx * vz));
        for iz in iz0..=iz1 {
            for ix in ix0..=ix1 {
                let i = iz * grid.verts_x + ix;
                heights.push(positions[i][1]);
                if let (Some(out), Some(b)) = (base.as_mut(), base_heights) {
                    out.push(b[i]);
                }
            }
        }
        Some(Self {
            grid: TerrainMeshGrid {
                x0: grid.x0 + ix0 as f32 * grid.dx,
                z0: grid.z0 + iz0 as f32 * grid.dz,
                dx: grid.dx,
                dz: grid.dz,
                verts_x: vx,
                verts_z: vz,
            },
            heights,
            base,
        })
    }

    /// Height of the dug terrain surface at `(x, z)`, exactly as drawn.
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        self.grid.surface_height(&|i| self.heights[i], x, z)
    }

    /// Height of the untouched terrain at `(x, z)` (the dug height without base heights).
    pub fn base_height_at(&self, x: f32, z: f32) -> Option<f32> {
        match &self.base {
            Some(b) => self.grid.surface_height(&|i| b[i], x, z),
            None => self.height_at(x, z),
        }
    }

    /// Whether the patch knows the untouched heights.
    pub fn has_base(&self) -> bool {
        self.base.is_some()
    }

    /// Up-facing normal of the dug surface at `(x, z)`.
    pub fn normal_at(&self, x: f32, z: f32) -> Option<Vec3> {
        let e = (self.grid.dx.min(self.grid.dz) * 0.5).max(0.05);
        let h = |px: f32, pz: f32| self.height_at(px, pz).or_else(|| self.height_at(x, z));
        let (w, east, s, n) = (h(x - e, z)?, h(x + e, z)?, h(x, z - e)?, h(x, z + e)?);
        Some(Vec3::new(-(east - w) / (2.0 * e), 1.0, -(n - s) / (2.0 * e)).normalize_or(Vec3::Y))
    }
}

/// What a terrain overlay entity draws: a road ribbon or a ground decal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TerrainOverlayKind {
    RoadRibbon,
    Decal,
}

impl TerrainOverlayKind {
    /// Height a vertex of this overlay keeps over a crater's dug ground.
    pub fn crater_lift(self) -> f32 {
        match self {
            TerrainOverlayKind::RoadRibbon => ROAD_CRATER_LIFT_M,
            TerrainOverlayKind::Decal => DECAL_CRATER_LIFT_M,
        }
    }
}

/// Marker on every road-ribbon and ground-decal entity [`spawn_terrain_overlays`] spawns,
/// so the crater digger can find their meshes and re-seat them
/// ([`conform_terrain_overlays_to_craters`]).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainOverlaySurface {
    pub kind: TerrainOverlayKind,
}

/// How far from a crater's centre its dig can move the ground (the lip's tail).
pub fn crater_overlay_reach(radius: f32) -> f32 {
    radius * (CRATER_LIP_AT + 3.0 * CRATER_LIP_WIDTH)
}

/// Overlay vertex buffers being refined.
struct OverlayBuffers {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    tangents: Option<Vec<[f32; 4]>>,
    indices: Vec<u32>,
}

impl OverlayBuffers {
    /// Takes them out of `mesh`, until [`Self::put`]: a road texture's mesh is large, and
    /// nobody else looks at it meanwhile.
    fn take(mesh: &mut Mesh) -> Option<Self> {
        use bevy::mesh::VertexAttributeValues as V;
        let Some(V::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            return None;
        };
        let n = positions.len();
        let positions = match mesh.remove_attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(V::Float32x3(v)) => v,
            _ => return None,
        };
        let normals = match mesh.remove_attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(V::Float32x3(v)) if v.len() == n => v,
            _ => vec![[0.0, 1.0, 0.0]; n],
        };
        let uvs = match mesh.remove_attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(V::Float32x2(v)) if v.len() == n => v,
            _ => vec![[0.0, 0.0]; n],
        };
        let colors = match mesh.remove_attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(V::Float32x4(v)) if v.len() == n => v,
            _ => vec![[1.0; 4]; n],
        };
        let tangents = match mesh.remove_attribute(Mesh::ATTRIBUTE_TANGENT) {
            Some(V::Float32x4(v)) if v.len() == n => Some(v),
            _ => None,
        };
        let indices: Vec<u32> = match mesh.remove_indices() {
            Some(Indices::U32(i)) => i,
            Some(Indices::U16(i)) => i.into_iter().map(u32::from).collect(),
            None => (0..n as u32).collect(),
        };
        Some(Self { positions, normals, uvs, colors, tangents, indices })
    }

    fn put(self, mesh: &mut Mesh) {
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        if let Some(t) = self.tangents {
            mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, t);
        }
        mesh.insert_indices(Indices::U32(self.indices));
    }

    /// A new vertex halfway along `a`-`b`.
    fn midpoint(&mut self, a: usize, b: usize) -> u32 {
        let lerp3 = |p: [f32; 3], q: [f32; 3]| [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5, (p[2] + q[2]) * 0.5];
        let lerp4 = |p: [f32; 4], q: [f32; 4]| [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5, (p[2] + q[2]) * 0.5, (p[3] + q[3]) * 0.5];
        self.positions.push(lerp3(self.positions[a], self.positions[b]));
        let n = Vec3::from_array(lerp3(self.normals[a], self.normals[b])).normalize_or(Vec3::Y);
        self.normals.push(n.to_array());
        let (ua, ub) = (self.uvs[a], self.uvs[b]);
        self.uvs.push([(ua[0] + ub[0]) * 0.5, (ua[1] + ub[1]) * 0.5]);
        self.colors.push(lerp4(self.colors[a], self.colors[b]));
        if let Some(t) = self.tangents.as_mut() {
            let m = lerp4(t[a], t[b]);
            let v = Vec3::new(m[0], m[1], m[2]).normalize_or(Vec3::X);
            t.push([v.x, v.y, v.z, if t[a][3] < 0.0 { -1.0 } else { 1.0 }]);
        }
        (self.positions.len() - 1) as u32
    }
}

/// Distance on the ground plane from `(px, pz)` to the triangle `a b c` (0 inside it).
fn point_triangle_distance_xz(px: f32, pz: f32, a: [f32; 3], b: [f32; 3], c: [f32; 3]) -> f32 {
    let cross = |o: [f32; 3], p: [f32; 3]| (p[0] - o[0]) * (pz - o[2]) - (p[2] - o[2]) * (px - o[0]);
    let (d1, d2, d3) = (cross(a, b), cross(b, c), cross(c, a));
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    if !(neg && pos) {
        return 0.0;
    }
    [(a, b), (b, c), (c, a)]
        .iter()
        .map(|(p, q)| segment_distance(px, pz, [p[0], p[2]], [q[0], q[2]]))
        .fold(f32::MAX, f32::min)
}

/// Bisect the overlay's triangles near `zones` (`(x, z, reach)`) until no edge of one is
/// longer than `max_edge`. Every split edge is split in all triangles that share it, so
/// the mesh stays watertight (no T-junction cracks).
fn refine_overlay_near(buf: &mut OverlayBuffers, zones: &[(f32, f32, f32)], max_edge: f32) {
    let max2 = max_edge * max_edge;
    let len2 = |p: [f32; 3], q: [f32; 3]| (p[0] - q[0]).powi(2) + (p[2] - q[2]).powi(2);
    let key = |a: u32, b: u32| if a < b { (a, b) } else { (b, a) };
    // M85: one mesh holds a road texture's strips of the whole map. Only triangles by the zones
    // are split, and those that share an edge with one: none but these are looked at, each with
    // its place in the order all are drawn in.
    let all = std::mem::take(&mut buf.indices);
    let all = all.as_chunks::<3>().0;
    let sides = sides_of(&buf.positions, zones);
    let mut close = vec![false; buf.positions.len()];
    for t in all.iter().filter(|t| !beside(&sides, t.map(|v| v as usize))) {
        for &v in t {
            close[v as usize] = true;
        }
    }
    let is_close = |t: &[u32; 3]| t.iter().any(|&v| close[v as usize]);
    let mut work: Vec<(usize, [u32; 3])> = all.iter().copied().enumerate().filter(|(_, t)| is_close(t)).collect();
    for _ in 0..OVERLAY_REFINE_PASSES {
        let mut split: HashMap<(u32, u32), u32> = HashMap::new();
        for &(_, [a, b, c]) in &work {
            let (pa, pb, pc) = (buf.positions[a as usize], buf.positions[b as usize], buf.positions[c as usize]);
            let reaches = |&(zx, zz, reach): &(f32, f32, f32)| {
                let beside = |z: f32, a: f32, b: f32, c: f32| a.min(b).min(c) > z + reach || a.max(b).max(c) < z - reach;
                !beside(zx, pa[0], pb[0], pc[0]) && !beside(zz, pa[2], pb[2], pc[2])
            };
            if !zones.iter().any(reaches) {
                continue;
            }
            let edges = [(a, b, len2(pa, pb)), (b, c, len2(pb, pc)), (c, a, len2(pc, pa))];
            let (ea, eb, l) = edges.into_iter().fold((a, b, -1.0f32), |m, e| if e.2 > m.2 { e } else { m });
            if l <= max2 {
                continue;
            }
            let near = zones.iter().any(|&(zx, zz, reach)| point_triangle_distance_xz(zx, zz, pa, pb, pc) <= reach);
            if near {
                split.insert(key(ea, eb), u32::MAX);
            }
        }
        if split.is_empty() {
            break;
        }
        let mut keys: Vec<(u32, u32)> = split.keys().copied().collect();
        keys.sort_unstable();
        let mut ends = vec![false; buf.positions.len()];
        for k in keys {
            let m = buf.midpoint(k.0 as usize, k.1 as usize);
            split.insert(k, m);
            (ends[k.0 as usize], ends[k.1 as usize]) = (true, true);
        }
        let mid = |a: u32, b: u32| {
            let may = ends[a as usize] && ends[b as usize];
            if may { split.get(&key(a, b)).copied() } else { None }
        };
        let mut out: Vec<(usize, [u32; 3])> = Vec::with_capacity(work.len() * 2);
        for &(at, v) in &work {
            let m = [mid(v[0], v[1]), mid(v[1], v[2]), mid(v[2], v[0])];
            match m.iter().filter(|x| x.is_some()).count() {
                0 => out.push((at, v)),
                1 => {
                    // Rotate so the split edge is v0-v1.
                    let r = m.iter().position(|x| x.is_some()).unwrap_or(0);
                    let (v0, v1, v2) = (v[r], v[(r + 1) % 3], v[(r + 2) % 3]);
                    let m01 = m[r].unwrap_or(v0);
                    out.extend([[v0, m01, v2], [m01, v1, v2]].map(|t| (at, t)));
                }
                2 => {
                    // Rotate so the edge left whole is v2-v0.
                    let r = (m.iter().position(|x| x.is_none()).unwrap_or(2) + 1) % 3;
                    let (v0, v1, v2) = (v[r], v[(r + 1) % 3], v[(r + 2) % 3]);
                    let (m01, m12) = (m[r].unwrap_or(v0), m[(r + 1) % 3].unwrap_or(v1));
                    out.extend([[m01, v1, m12], [v0, m01, m12], [v0, m12, v2]].map(|t| (at, t)));
                }
                _ => {
                    let (m01, m12, m20) = (m[0].unwrap_or(v[0]), m[1].unwrap_or(v[1]), m[2].unwrap_or(v[2]));
                    out.extend([[v[0], m01, m20], [m01, v[1], m12], [m20, m12, v[2]], [m01, m12, m20]].map(|t| (at, t)));
                }
            }
        }
        work = out;
    }
    let mut work = work.into_iter().peekable();
    buf.indices.reserve(3 * (all.len() + work.len()));
    for (i, t) in all.iter().enumerate() {
        if !is_close(t) {
            buf.indices.extend(t);
        }
        while let Some((_, t)) = work.next_if(|(at, _)| *at == i) {
            buf.indices.extend(t);
        }
    }
}

/// Re-seat a road-ribbon or decal mesh (world-space vertices, identity transform, as
/// [`spawn_terrain_overlays`] spawns them) onto ground the `craters` have dug: the
/// triangles near each crater are first bisected down to half a terrain cell (watertight),
/// then every vertex within [`crater_overlay_reach`] whose ground moved drops (or, on the
/// rim, rises) onto the dug surface `surface` exactly as drawn, plus `kind`'s small lift
/// ([`ROAD_CRATER_LIFT_M`], [`DECAL_CRATER_LIFT_M`]), and takes the dug ground's normal.
/// Vertices farther out are never touched. Idempotent: running it again for the same
/// craters changes nothing. Returns how many vertices were re-seated.
///
/// `refilled` craters were filled in again: what had dropped into them comes back up.
pub fn re_conform_roads_and_decals_to_crater(
    overlay: &mut Mesh,
    kind: TerrainOverlayKind,
    surface: &TerrainSurfacePatch,
    craters: &[CraterDig],
    refilled: bool,
) -> usize {
    let zones = crater_zones(craters);
    if !reaches_in(overlay, &zones) {
        return 0;
    }
    let Some(mut buf) = OverlayBuffers::take(overlay) else {
        return 0;
    };
    let cell = surface.grid.dx.min(surface.grid.dz);
    let max_edge = (cell * OVERLAY_CRATER_EDGE_CELLS).clamp(0.25, 1.0);
    refine_overlay_near(&mut buf, &zones, max_edge);
    let lift = kind.crater_lift();
    let mut seated = 0;
    for i in 0..buf.positions.len() {
        let [x, y, z] = buf.positions[i];
        if !zones.iter().any(|&(zx, zz, reach)| (x - zx).powi(2) + (z - zz).powi(2) <= reach * reach) {
            continue;
        }
        let Some(ground) = surface.height_at(x, z) else {
            continue;
        };
        if surface.has_base() {
            let moved = surface.base_height_at(x, z).is_some_and(|b| (ground - b).abs() > 1.0e-4);
            // On filled ground only what a crater had taken along is out of place.
            let left_behind = refilled && !(ground..=ground + lift + OVERLAY_OUT_OF_PLACE_M).contains(&y);
            if !moved && !left_behind {
                continue;
            }
        }
        let want = ground + lift;
        if (want - y).abs() <= 1.0e-5 {
            continue;
        }
        buf.positions[i][1] = want;
        if let Some(n) = surface.normal_at(x, z) {
            buf.normals[i] = n.to_array();
            if let Some(t) = buf.tangents.as_mut() {
                let tv = Vec3::new(t[i][0], t[i][1], t[i][2]);
                let ortho = (tv - n * n.dot(tv)).normalize_or(Vec3::X);
                t[i] = [ortho.x, ortho.y, ortho.z, t[i][3]];
            }
        }
        seated += 1;
    }
    buf.put(overlay);
    seated
}

/// A road or decal this much (m) higher than it is laid on dug ground hangs in the air.
const OVERLAY_OUT_OF_PLACE_M: f32 = 0.08;

/// Where `craters` may move a road or a decal: centre and reach.
fn crater_zones(craters: &[CraterDig]) -> Vec<(f32, f32, f32)> {
    let live = craters.iter().filter(|c| c.x.is_finite() && c.z.is_finite() && c.radius > 0.05);
    live.map(|c| (c.x, c.z, crater_overlay_reach(c.radius))).collect()
}

/// The sides of the box around all `zones` that each of `positions` lies beyond, a bit for each.
fn sides_of(positions: &[[f32; 3]], zones: &[(f32, f32, f32)]) -> Vec<u8> {
    let (mut min, mut max) = (Vec2::MAX, Vec2::MIN);
    for &(x, z, reach) in zones {
        min = min.min(Vec2::new(x, z) - reach);
        max = max.max(Vec2::new(x, z) + reach);
    }
    let beyond = |&[x, _, z]: &[f32; 3]| [x < min.x, x > max.x, z < min.y, z > max.y];
    positions.iter().map(|p| beyond(p).into_iter().fold(0, |sides, side| sides << 1 | u8::from(side))).collect()
}

/// Whether the triangle of these corners lies beyond one of the sides as a whole.
fn beside(sides: &[u8], corners: [usize; 3]) -> bool {
    corners.iter().fold(u8::MAX, |shared, &v| shared & sides[v]) != 0
}

/// Whether a triangle of `overlay` reaches into one of `zones`.
fn reaches_in(overlay: &Mesh, zones: &[(f32, f32, f32)]) -> bool {
    use bevy::mesh::VertexAttributeValues;
    let Some(VertexAttributeValues::Float32x3(positions)) = overlay.attribute(Mesh::ATTRIBUTE_POSITION) else {
        return false;
    };
    let sides = sides_of(positions, zones);
    let reaches = |corners: [usize; 3]| {
        let [a, b, c] = corners.map(|v| positions[v]);
        !beside(&sides, corners) && zones.iter().any(|&(x, z, reach)| point_triangle_distance_xz(x, z, a, b, c) <= reach)
    };
    match overlay.indices() {
        Some(Indices::U32(all)) => all.as_chunks::<3>().0.iter().any(|t| reaches(t.map(|v| v as usize))),
        Some(Indices::U16(all)) => all.as_chunks::<3>().0.iter().any(|t| reaches(t.map(usize::from))),
        None => (0..positions.len() / 3).any(|t| reaches([3 * t, 3 * t + 1, 3 * t + 2])),
    }
}

/// Whether `craters` may move a road or a decal with these bounds.
pub fn craters_reach(craters: &[CraterDig], bounds: &bevy::camera::primitives::Aabb) -> bool {
    let (at, half) = (bounds.center, bounds.half_extents);
    let mut zones = crater_zones(craters).into_iter();
    zones.any(|(x, z, reach)| (at.x - x).abs() <= half.x + reach && (at.z - z).abs() <= half.z + reach)
}

/// Re-seat every road ribbon and decal of `overlays` (each overlay entity's mesh and its
/// [`TerrainOverlaySurface::kind`]) onto the terrain mesh `terrain` after `craters` were
/// dug into it ([`dig_terrain_craters_over`] with the same batch). `base_heights` are the
/// terrain's untouched heights (`terrain_base_heights`, the same ones the dig used).
/// Call it right after each dig. Returns the overlay meshes it changed; their entities'
/// `bevy::camera::primitives::Aabb` should be removed so Bevy recomputes the bounds of a
/// road that sank below its old box. `refilled` as in [`re_conform_roads_and_decals_to_crater`].
pub fn conform_terrain_overlays_to_craters(
    meshes: &mut Assets<Mesh>,
    terrain: AssetId<Mesh>,
    base_heights: Option<&[f32]>,
    overlays: &[(AssetId<Mesh>, TerrainOverlayKind)],
    craters: &[CraterDig],
    refilled: bool,
) -> Vec<AssetId<Mesh>> {
    let mut changed = Vec::new();
    let live: Vec<&CraterDig> = craters.iter().filter(|c| c.x.is_finite() && c.z.is_finite() && c.radius > 0.05).collect();
    if live.is_empty() || overlays.is_empty() {
        return changed;
    }
    let (mut min_x, mut min_z, mut max_x, mut max_z) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for c in &live {
        let reach = crater_overlay_reach(c.radius) + 1.0;
        min_x = min_x.min(c.x - reach);
        min_z = min_z.min(c.z - reach);
        max_x = max_x.max(c.x + reach);
        max_z = max_z.max(c.z + reach);
    }
    let Some(patch) = meshes
        .get(terrain)
        .and_then(|m| TerrainSurfacePatch::from_mesh(m, base_heights, min_x, min_z, max_x, max_z))
    else {
        return changed;
    };
    let zones = crater_zones(craters);
    for &(id, kind) in overlays {
        // M85: a look first. A mesh that is taken to be changed goes to the graphics card again,
        // and every road and decal of the map went there with every shell.
        if !crate::engine_helpers::readable_mesh(meshes, id).is_some_and(|m| reaches_in(m, &zones)) {
            continue;
        }
        let Some(mut mesh) = meshes.get_mut(id) else {
            continue;
        };
        if re_conform_roads_and_decals_to_crater(&mut mesh, kind, &patch, craters, refilled) > 0 {
            changed.push(id);
        }
    }
    changed
}

#[cfg(test)]
mod crater_tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;
    use poz2_map::{CoverGrid, Heightfield, ScenarioInfo};

    fn flat_map(n: usize) -> ScenarioMap {
        ScenarioMap {
            vfs_base: String::new(),
            info: ScenarioInfo {
                scenario_name: "flat".into(),
                max_players: 2,
                playable_width: (n - 1) as f32,
                playable_height: (n - 1) as f32,
                points: Vec::new(),
            },
            heightfield: Heightfield {
                width: n,
                height: n,
                cell_size: 1.0,
                heights: vec![2.0; n * n],
                min_height: 2.0,
                max_height: 2.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 1,
                height: 1,
                cells: vec![0],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    fn attr3(mesh: &Mesh, a: bevy::mesh::MeshVertexAttribute) -> Vec<[f32; 3]> {
        match mesh.attribute(a) {
            Some(VertexAttributeValues::Float32x3(v)) => v.clone(),
            _ => panic!("attribute"),
        }
    }

    fn colors(mesh: &Mesh) -> Vec<[f32; 4]> {
        match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(v)) => v.clone(),
            _ => panic!("colors"),
        }
    }

    fn vertex_at(pos: &[[f32; 3]], x: f32, z: f32) -> usize {
        pos.iter()
            .enumerate()
            .min_by(|a, b| {
                let da = (a.1[0] - x).powi(2) + (a.1[2] - z).powi(2);
                let db = (b.1[0] - x).powi(2) + (b.1[2] - z).powi(2);
                da.total_cmp(&db)
            })
            .unwrap()
            .0
    }

    #[test]
    fn grid_reads_back_from_a_built_terrain_mesh() {
        let mesh = build_terrain_mesh(&flat_map(41), true);
        let grid = TerrainMeshGrid::from_positions(&attr3(&mesh, Mesh::ATTRIBUTE_POSITION)).unwrap();
        assert_eq!((grid.verts_x, grid.verts_z), (41, 41));
        assert!((grid.dx - 1.0).abs() < 1e-5 && (grid.dz - 1.0).abs() < 1e-5);
        assert!((grid.x0 + 20.0).abs() < 1e-5 && (grid.z0 + 20.0).abs() < 1e-5);
    }

    #[test]
    fn crater_profile_is_a_bowl_with_a_raised_lip() {
        assert!((crater_displacement(0.0, 3.0, 0.5) + 0.5).abs() < 1e-3, "full depth at the centre");
        let lip = crater_displacement(0.95 * 3.0, 3.0, 0.5);
        assert!(lip > 0.0, "the rim is churned up, got {lip}");
        assert!(crater_displacement(3.0 * 1.6, 3.0, 0.5).abs() < 1e-6, "flat ground past the lip");
        assert!(crater_scorch(0.0, 3.0) > 0.95 && crater_scorch(2.9, 3.0) < 0.45);
        assert_eq!(crater_scorch(10.0, 3.0), 0.0);
    }

    #[test]
    fn digging_a_crater_drops_vertices_tilts_normals_and_burns_colours() {
        let mut mesh = build_terrain_mesh(&flat_map(41), true);
        let before_pos = attr3(&mesh, Mesh::ATTRIBUTE_POSITION);
        let before_col = colors(&mesh);
        let moved = dig_terrain_craters(
            &mut mesh,
            &[CraterDig {
                x: 3.0,
                z: -2.0,
                radius: 3.5,
                depth: 0.55,
                scorch: 1.0,
                heavy: false,
            }],
        );
        assert!(moved > 20, "a 3.5 m crater moves dozens of 1 m vertices, moved {moved}");
        let pos = attr3(&mesh, Mesh::ATTRIBUTE_POSITION);
        let nrm = attr3(&mesh, Mesh::ATTRIBUTE_NORMAL);
        let col = colors(&mesh);
        let centre = vertex_at(&pos, 3.0, -2.0);
        assert!(
            (pos[centre][1] - (before_pos[centre][1] - 0.55 * CRATER_DEPTH_SCALE)).abs() < 0.02,
            "centre sinks by the scaled depth"
        );
        // Halfway up the east wall the normal leans back toward the centre (-x).
        let wall = vertex_at(&pos, 5.0, -2.0);
        assert!(pos[wall][1] < before_pos[wall][1] - 0.1);
        assert!(nrm[wall][0] < -0.05, "the wall faces the hole, normal {:?}", nrm[wall]);
        // Burned: darker rgb and a scorch amount in alpha; ash in the middle, dirt at the rim.
        assert!(col[centre][0] < before_col[centre][0] * 0.7);
        assert!(col[centre][3] < 0.1, "centre is fully scorched");
        let rim = vertex_at(&pos, 6.0, -2.0);
        assert!(col[rim][3] > col[centre][3] + 0.3 && col[rim][3] < 1.0);
        // Far ground untouched.
        let far = vertex_at(&pos, -15.0, 15.0);
        assert_eq!(pos[far], before_pos[far]);
        assert_eq!(col[far], before_col[far]);
        // A second dig with no added depth burns nothing further and moves nothing.
        let again = dig_terrain_craters(
            &mut mesh,
            &[CraterDig {
                x: 3.0,
                z: -2.0,
                radius: 3.5,
                depth: 0.0,
                scorch: 1.0,
                heavy: false,
            }],
        );
        assert_eq!(again, 0);
        assert_eq!(colors(&mesh)[centre], col[centre], "burns never stack or heal");
    }

    #[test]
    fn m31_craters_dig_deeper_bowls_with_a_raised_rim_and_darker_scorch() {
        let mut mesh = build_terrain_mesh(&flat_map(41), true);
        let before_pos = attr3(&mesh, Mesh::ATTRIBUTE_POSITION);
        let before_col = colors(&mesh);
        let base = terrain_base_heights(&mesh).unwrap();
        let (radius, depth) = (4.0, 0.6);
        dig_terrain_craters_over(
            &mut mesh,
            &[CraterDig { x: 0.0, z: 0.0, radius, depth, scorch: 1.0, heavy: false }],
            Some(&base),
        );
        let pos = attr3(&mesh, Mesh::ATTRIBUTE_POSITION);
        let nrm = attr3(&mesh, Mesh::ATTRIBUTE_NORMAL);
        let col = colors(&mesh);
        // As deep as the sim's own crater at the centre.
        let centre = vertex_at(&pos, 0.0, 0.0);
        let sunk = before_pos[centre][1] - pos[centre][1];
        assert!((sunk - depth).abs() < 0.02, "centre sinks the depth, sank {sunk}");
        // A clear raised lip of 0.22 x the dug depth on the rim, above the untouched ground.
        let rim = vertex_at(&pos, radius, 0.0);
        let lip = pos[rim][1] - before_pos[rim][1];
        let want = CRATER_LIP_FRACTION * depth * CRATER_DEPTH_SCALE;
        assert!((lip - want).abs() < 0.03, "the rim stands {want} m proud, stood {lip}");
        // Inside the rim the wall faces the hole; outside it the lip faces away.
        let wall = vertex_at(&pos, 2.0, 0.0);
        assert!(nrm[wall][0] < -0.1, "inner wall leans to the centre, normal {:?}", nrm[wall]);
        let outer = vertex_at(&pos, 5.0, 0.0);
        assert!(nrm[outer][0] > 0.02, "outer lip slope faces out, normal {:?}", nrm[outer]);
        // Darker scorch than Milestone 26's: rgb drops by more than half at the centre.
        assert!(col[centre][0] < before_col[centre][0] * (1.0 - 0.5), "centre burns to ash");
        assert!((CRATER_SCORCH_DARKEN - 0.55).abs() < 1e-6);
        // Radiating streaks: past the symmetric halo some directions are scorched and
        // some are not.
        let ring: Vec<f32> = (0..72)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 72.0;
                crater_streak_scorch(a.cos() * radius * 1.4, a.sin() * radius * 1.4, radius, 77)
            })
            .collect();
        let (hi, lo) = ring.iter().fold((0.0f32, 1.0f32), |(h, l), &v| (h.max(v), l.min(v)));
        assert!(hi > 0.3 && lo < 0.05, "streaks radiate: max {hi}, min {lo}");
        assert_eq!(crater_scorch(radius * 1.4, radius), 0.0, "the halo alone stops by 1.3 R");
        assert_eq!(crater_streak_scorch(radius * 2.0, 0.0, radius, 77), 0.0);
        // Normals stay unit length and upright.
        for n in &nrm {
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((l - 1.0).abs() < 1e-3 && n[1] > 0.3);
        }
    }

    #[test]
    fn m31_terrain_shader_paints_ash_and_undoes_the_same_scorch_darkening() {
        let shader = include_str!("coh2_terrain.wesl");
        assert!(
            shader.contains(&format!("1.0 - {CRATER_SCORCH_DARKEN} * scorch")),
            "the shader's relief term must divide out CRATER_SCORCH_DARKEN"
        );
        assert!(shader.contains("fn crater_grit(") && shader.contains("let char_core = smoothstep("));
    }

    #[test]
    fn m31_stacked_and_tiny_craters_never_spike_the_terrain() {
        let mut mesh = build_terrain_mesh(&flat_map(41), true);
        let base = terrain_base_heights(&mesh).unwrap();
        // Forty heavy shells in one spot, a batch at a time, level off below the cap.
        for _ in 0..40 {
            dig_terrain_craters_over(
                &mut mesh,
                &[CraterDig { x: 0.0, z: 0.0, radius: 3.0, depth: 0.7, scorch: 1.0, heavy: false }],
                Some(&base),
            );
        }
        let pos = attr3(&mesh, Mesh::ATTRIBUTE_POSITION);
        let deepest = pos.iter().zip(&base).map(|(p, b)| b - p[1]).fold(0.0f32, f32::max);
        let highest = pos.iter().zip(&base).map(|(p, b)| p[1] - b).fold(0.0f32, f32::max);
        assert!(deepest < CRATER_STACK_MAX_M && deepest > CRATER_STACK_KNEE_M, "deepest {deepest}");
        assert!(highest < CRATER_RAISE_MAX_M, "piled dirt {highest}");
        // Overlapping craters in one batch merge: no deeper than the deeper of the two
        // by more than a soft crease.
        let mut mesh = build_terrain_mesh(&flat_map(41), true);
        let base = terrain_base_heights(&mesh).unwrap();
        dig_terrain_craters_over(
            &mut mesh,
            &[
                CraterDig { x: -1.0, z: 0.0, radius: 3.0, depth: 0.5, scorch: 1.0, heavy: false },
                CraterDig { x: 1.0, z: 0.0, radius: 3.0, depth: 0.5, scorch: 1.0, heavy: false },
            ],
            Some(&base),
        );
        let pos = attr3(&mesh, Mesh::ATTRIBUTE_POSITION);
        let deepest = pos.iter().zip(&base).map(|(p, b)| b - p[1]).fold(0.0f32, f32::max);
        assert!(deepest < 0.5 * CRATER_DEPTH_SCALE * 1.15, "merged bowls stay one bowl deep, {deepest}");
        // A crater narrower than the grid cannot punch a single-vertex pit.
        let mut mesh = build_terrain_mesh(&flat_map(41), true);
        dig_terrain_craters(&mut mesh, &[CraterDig { x: 0.0, z: 0.0, radius: 0.9, depth: 1.0, scorch: 1.0, heavy: false }]);
        let pos = attr3(&mesh, Mesh::ATTRIBUTE_POSITION);
        let c = vertex_at(&pos, 0.0, 0.0);
        let nb = [vertex_at(&pos, 1.0, 0.0), vertex_at(&pos, -1.0, 0.0), vertex_at(&pos, 0.0, 1.0), vertex_at(&pos, 0.0, -1.0)];
        let avg = nb.iter().map(|&j| pos[j][1]).sum::<f32>() / 4.0;
        assert!(avg - pos[c][1] <= CRATER_SPIKE_SLOPE + 1e-3, "pit {} below its ring", avg - pos[c][1]);
    }

    /// #136: the pedestal of a capture point keeps its ground while the bowl goes on beside it,
    /// and a crater filled in again and dug anew leaves it alone too.
    #[test]
    fn a_bomb_beside_a_point_leaves_the_mesh_level_under_its_pedestal() {
        let flat = [FlatGround { x: 0.0, z: 0.0, radius: 2.0 }];
        let bomb = CraterDig { x: 2.5, z: 0.0, radius: 5.0, depth: 0.51, scorch: 1.0, heavy: true };
        let mut mesh = build_terrain_mesh(&flat_map(41), true);
        let base = terrain_base_heights(&mesh).unwrap();
        let level = |mesh: &Mesh| {
            let pos = attr3(mesh, Mesh::ATTRIBUTE_POSITION);
            for (p, b) in pos.iter().zip(&base) {
                if p[0].hypot(p[2]) <= 2.0 {
                    assert_eq!(p[1], *b, "at {}, {}", p[0], p[2]);
                }
            }
            assert!(pos[vertex_at(&pos, 4.0, 0.0)][1] < base[0] - 0.3, "still a bowl beside it");
        };
        let mut pristine = PristineGround::default();
        pristine.keep(&mesh, &[bomb]);
        dig_terrain_craters_around(&mut mesh, &[bomb], Some(&base), &flat);
        level(&mesh);
        assert!(colors(&mesh)[vertex_at(&attr3(&mesh, Mesh::ATTRIBUTE_POSITION), 0.0, 0.0)][3] < 0.9, "burnt all the same");
        let small = CraterDig { x: 3.0, radius: 3.0, depth: 0.2, heavy: false, ..bomb };
        dig_terrain_craters_around(&mut mesh, &[small], Some(&base), &flat);
        refill_terrain_craters(&mut mesh, &[small], &[vec![bomb]], &base, &mut pristine, &flat);
        level(&mesh);
    }

    /// A straight road ribbon along x over `-len/2..len/2` at `z = 0`, `width` wide, laid
    /// like [`build_ribbon_geometry`] lays one: 3 m segments, four vertices across, at the
    /// flat test ground plus [`RIBBON_LIFT`].
    fn straight_road(len: f32, width: f32, ground: f32) -> Mesh {
        let segs = (len / RIBBON_MAX_SEGMENT).round() as usize;
        let cols = RIBBON_CROSS_U.len();
        let (mut pos, mut nrm, mut uv, mut col, mut idx) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for k in 0..=segs {
            let x = -len * 0.5 + len * k as f32 / segs as f32;
            for (j, &u) in RIBBON_CROSS_U.iter().enumerate() {
                pos.push([x, ground + RIBBON_LIFT, (u - 0.5) * width]);
                nrm.push([0.0, 1.0, 0.0]);
                uv.push([u, x / 4.0]);
                col.push([1.0, 1.0, 1.0, RIBBON_CROSS_ALPHA[j]]);
            }
        }
        for k in 0..segs {
            for j in 0..cols - 1 {
                let a = (k * cols + j) as u32;
                let (b, c, d) = (a + 1, a + cols as u32, a + cols as u32 + 1);
                idx.extend_from_slice(&[a, b, c, b, d, c]);
            }
        }
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::MAIN_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nrm);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, col);
        mesh.insert_indices(Indices::U32(idx));
        mesh
    }

    fn tri_indices(mesh: &Mesh) -> Vec<u32> {
        match mesh.indices() {
            Some(Indices::U32(i)) => i.clone(),
            _ => panic!("u32 indices"),
        }
    }

    /// Height of the overlay mesh's surface at `(x, z)`: the triangle containing it.
    fn overlay_height(pos: &[[f32; 3]], idx: &[u32], x: f32, z: f32) -> Option<f32> {
        for t in idx.as_chunks::<3>().0 {
            let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
            let det = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
            if det.abs() < 1e-9 {
                continue;
            }
            let l1 = ((b[2] - c[2]) * (x - c[0]) + (c[0] - b[0]) * (z - c[2])) / det;
            let l2 = ((c[2] - a[2]) * (x - c[0]) + (a[0] - c[0]) * (z - c[2])) / det;
            let l3 = 1.0 - l1 - l2;
            if l1 >= -1e-5 && l2 >= -1e-5 && l3 >= -1e-5 {
                return Some(l1 * a[1] + l2 * b[1] + l3 * c[1]);
            }
        }
        None
    }

    /// Dig a Demo Charge sized crater at `(cx, 0)` into a 41 m flat map and re-seat a road
    /// across it. Returns the road before and after, the dug terrain and the patch.
    fn demo_crater_on_road(cx: f32) -> (Mesh, Mesh, Mesh, TerrainSurfacePatch, CraterDig) {
        let mut terrain = build_terrain_mesh(&flat_map(41), true);
        let base = terrain_base_heights(&terrain).unwrap();
        let crater = CraterDig { x: cx, z: 0.0, radius: 3.5, depth: 0.8, scorch: 1.0, heavy: false };
        dig_terrain_craters_over(&mut terrain, &[crater], Some(&base));
        let before = straight_road(30.0, 6.0, 2.0);
        let mut road = before.clone();
        let patch = TerrainSurfacePatch::from_mesh(&terrain, Some(&base), -20.0, -20.0, 20.0, 20.0).expect("patch");
        let seated = re_conform_roads_and_decals_to_crater(&mut road, TerrainOverlayKind::RoadRibbon, &patch, &[crater], false);
        assert!(seated > 20, "the road over the crater is re-seated, {seated} vertices");
        (before, road, terrain, patch, crater)
    }

    /// BUG-107 (a): a road vertex right over a crater drops onto the dug floor plus a
    /// tiny lift instead of bridging the hole at its old height, and across the whole
    /// crater the road follows the drawn ground with no gap and no burying.
    #[test]
    fn m55_a_road_over_a_crater_sinks_onto_the_crater_floor() {
        let (before, road, _terrain, patch, crater) = demo_crater_on_road(0.0);
        let pos = attr3(&road, Mesh::ATTRIBUTE_POSITION);
        let idx = tri_indices(&road);
        let floor = patch.height_at(0.0, 0.0).unwrap();
        let dug = crater_stack(0.0, 0.8 * CRATER_DEPTH_SCALE);
        assert!(floor < 2.0 - dug + 0.05, "the crater is dug, floor {floor}");
        let centre = vertex_at(&pos, 0.0, 0.0);
        let (cx, cz) = (pos[centre][0], pos[centre][2]);
        assert!(cx.abs() < 0.5 && cz.abs() < 0.5, "refinement put a vertex near the centre: {cx}, {cz}");
        let want = patch.height_at(cx, cz).unwrap() + ROAD_CRATER_LIFT_M;
        assert!((pos[centre][1] - want).abs() < 1e-4, "centre vertex at {} wants {want}", pos[centre][1]);
        assert!(pos[centre][1] < 2.0 + RIBBON_LIFT - 0.5, "no flat bridge over the hole");
        assert!((0.025..=0.04).contains(&ROAD_CRATER_LIFT_M) && (0.025..=0.04).contains(&DECAL_CRATER_LIFT_M));
        // Across the crater (rim included), the road surface sits on the drawn ground.
        let reach = crater_overlay_reach(crater.radius);
        let mut probes = 0;
        for k in 0..=60 {
            for j in 0..=12 {
                let (x, z) = (-reach + 2.0 * reach * k as f32 / 60.0, -2.4 + 4.8 * j as f32 / 12.0);
                let (Some(road_y), Some(ground)) = (overlay_height(&pos, &idx, x, z), patch.height_at(x, z)) else {
                    continue;
                };
                let gap = road_y - ground;
                assert!(gap > -0.01, "road buried {gap} m at ({x}, {z})");
                assert!(gap < 0.09, "road floats {gap} m over the crater at ({x}, {z})");
                probes += 1;
            }
        }
        assert!(probes > 500, "{probes}");
        // The old flat road would have hovered well over the floor.
        let old = overlay_height(&attr3(&before, Mesh::ATTRIBUTE_POSITION), &tri_indices(&before), 0.0, 0.0).unwrap();
        assert!(old - floor > 0.7, "before the fix the road bridged {} m", old - floor);
    }

    /// BUG-107 (b): road vertices far outside the crater are never touched, the mesh stays
    /// watertight (every refined edge split on both sides: no T-junction cracks) and a
    /// second pass for the same crater changes nothing.
    #[test]
    fn m55_road_vertices_far_from_a_crater_stay_put_and_the_road_stays_watertight() {
        let (before, mut road, _terrain, patch, crater) = demo_crater_on_road(4.0);
        let old = attr3(&before, Mesh::ATTRIBUTE_POSITION);
        let pos = attr3(&road, Mesh::ATTRIBUTE_POSITION);
        let reach = crater_overlay_reach(crater.radius);
        let mut far = 0;
        for (i, p) in old.iter().enumerate() {
            if ((p[0] - crater.x).powi(2) + (p[2] - crater.z).powi(2)).sqrt() > reach {
                assert_eq!(pos[i], *p, "far vertex {i} moved");
                far += 1;
            }
        }
        assert!(far >= 30, "{far} far vertices checked");
        // Refinement only appends: the original vertices keep their slots.
        assert!(pos.len() > old.len());
        // Watertight: the open boundary is as long as before (an inner crack would add to it).
        let boundary = |m: &Mesh| -> f32 {
            let p = attr3(m, Mesh::ATTRIBUTE_POSITION);
            let mut uses: HashMap<(u32, u32), u32> = HashMap::new();
            for t in tri_indices(m).as_chunks::<3>().0 {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *uses.entry(if a < b { (a, b) } else { (b, a) }).or_default() += 1;
                }
            }
            uses.iter()
                .filter(|(_, n)| **n == 1)
                .map(|(&(a, b), _)| {
                    let (p, q) = (p[a as usize], p[b as usize]);
                    ((p[0] - q[0]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
                })
                .sum()
        };
        assert!((boundary(&road) - boundary(&before)).abs() < 1e-3, "no cracks: {} vs {}", boundary(&road), boundary(&before));
        // Every triangle still faces up (no flipped winding from the splits).
        let idx = tri_indices(&road);
        for t in idx.as_chunks::<3>().0 {
            let (a, b, c) = (pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]);
            let up = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
            let orig = {
                let t0 = &tri_indices(&before)[0..3];
                let (a, b, c) = (old[t0[0] as usize], old[t0[1] as usize], old[t0[2] as usize]);
                (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2])
            };
            assert!(up * orig > 0.0, "triangle winding flipped");
        }
        // Idempotent.
        let again = re_conform_roads_and_decals_to_crater(&mut road, TerrainOverlayKind::RoadRibbon, &patch, &[crater], false);
        assert_eq!(again, 0);
        assert_eq!(attr3(&road, Mesh::ATTRIBUTE_POSITION), pos);
    }

    /// The overlay finder: [`spawn_terrain_overlays`] marks ribbons and decals, and the
    /// Assets-level helper re-seats only the meshes near the crater.
    #[test]
    fn m55_conform_helper_rewrites_only_overlays_near_the_crater() {
        let mut meshes = Assets::<Mesh>::default();
        let mut terrain = build_terrain_mesh(&flat_map(41), true);
        let base = terrain_base_heights(&terrain).unwrap();
        let crater = CraterDig { x: 0.0, z: 0.0, radius: 3.0, depth: 0.6, scorch: 1.0, heavy: false };
        dig_terrain_craters_over(&mut terrain, &[crater], Some(&base));
        let t = meshes.add(terrain).id();
        let near = meshes.add(straight_road(20.0, 5.0, 2.0)).id();
        let mut far_road = straight_road(6.0, 3.0, 2.0);
        far_road.translate_by(Vec3::new(0.0, 0.0, 15.0));
        let far = meshes.add(far_road).id();
        let changed = conform_terrain_overlays_to_craters(
            &mut meshes,
            t,
            Some(&base),
            &[(near, TerrainOverlayKind::RoadRibbon), (far, TerrainOverlayKind::Decal)],
            &[crater],
            false,
        );
        assert_eq!(changed, vec![near]);
        assert_eq!(TerrainOverlayKind::Decal.crater_lift(), DECAL_CRATER_LIFT_M);
    }

    /// M85: all strips of one road texture are one mesh. A shell on one of them changes that
    /// strip as it would alone, and of the others not a corner, nor the order they are drawn in.
    #[test]
    fn m85_a_shell_on_one_road_leaves_the_others_of_its_mesh_alone() {
        let mut terrain = build_terrain_mesh(&flat_map(161), true);
        let base = terrain_base_heights(&terrain).unwrap();
        let craters = [
            CraterDig { x: 1.0, z: 0.5, radius: 3.5, depth: 0.8, scorch: 1.0, heavy: false },
            CraterDig { x: 6.0, z: -1.0, radius: 2.0, depth: 0.5, scorch: 1.0, heavy: false },
        ];
        dig_terrain_craters_over(&mut terrain, &craters, Some(&base));
        let patch = TerrainSurfacePatch::from_mesh(&terrain, Some(&base), -12.0, -12.0, 12.0, 12.0).expect("patch");
        let conform = |road: &mut Mesh| {
            re_conform_roads_and_decals_to_crater(road, TerrainOverlayKind::RoadRibbon, &patch, &craters, false)
        };
        let road = |x: f32, z: f32| straight_road(30.0, 6.0, 2.0).translated_by(Vec3::new(x, 0.0, z));
        let mut alone = road(0.0, 0.0);
        let seated = conform(&mut alone);
        assert!(seated > 20);
        let mut all = road(0.0, 60.0);
        all.merge(&road(0.0, 0.0)).unwrap();
        all.merge(&road(-40.0, -60.0)).unwrap();
        let before = all.clone();
        assert_eq!(conform(&mut all), seated);
        // Triangles by where their corners are, in their order.
        let triangles = |m: &Mesh| -> Vec<[[u32; 3]; 3]> {
            let p = attr3(m, Mesh::ATTRIBUTE_POSITION);
            tri_indices(m).as_chunks::<3>().0.iter().map(|t| t.map(|v| p[v as usize].map(f32::to_bits))).collect()
        };
        let own = triangles(&road(0.0, 0.0)).len();
        let (now, was, hit) = (triangles(&all), triangles(&before), triangles(&alone));
        assert_eq!(now[..own], was[..own], "the road before it");
        assert_eq!(now[own..own + hit.len()], hit[..], "the road itself");
        assert_eq!(now[own + hit.len()..], was[2 * own..], "the road after it");
        // Between the roads nothing is touched at all.
        let beside = [CraterDig { x: 0.0, z: 30.0, radius: 3.0, depth: 0.6, scorch: 1.0, heavy: false }];
        assert!(!reaches_in(&all, &crater_zones(&beside)));
        let mut meshes = Assets::<Mesh>::default();
        let (t, all) = (meshes.add(terrain).id(), meshes.add(all).id());
        let overlays = [(all, TerrainOverlayKind::RoadRibbon)];
        assert!(conform_terrain_overlays_to_craters(&mut meshes, t, Some(&base), &overlays, &beside, false).is_empty());

        // A sheet so large that all its corners are far away is hit as well.
        let mut sheet = Plane3d::default().mesh().size(80.0, 80.0).build().translated_by(Vec3::Y * 2.0);
        assert_eq!(sheet.count_vertices(), 4);
        assert!(conform(&mut sheet) > 500);
        let p = attr3(&sheet, Mesh::ATTRIBUTE_POSITION);
        let near = |p: &&[f32; 3]| (p[0] - 1.0).hypot(p[2] - 0.5) < 1.5;
        assert!(p.iter().filter(near).count() > 10);
        for [x, y, z] in p.iter().filter(near) {
            assert!((y - patch.height_at(*x, *z).unwrap() - ROAD_CRATER_LIFT_M).abs() < 1e-3, "at {x}, {z}");
        }
    }

    /// Prints how large the ground and its roads are, and how long a shell takes to dig.
    #[test]
    #[ignore]
    fn m85_print_what_a_shell_costs() {
        use std::time::Instant;
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let maps = std::env::var("POZ2_M85_MAP").map(|m| vec![m]).unwrap_or_else(|_| {
            ["railsandmetal", "langres", "8p_coh2_city_17_spring_frontline", "4_6_rostov", "6p_general_mud"].map(String::from).into()
        });
        for name in maps {
            let map = ScenarioMap::load_from_vfs(&vfs, &name).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut terrain = build_terrain_mesh(&map, true);
            let base = terrain_base_heights(&terrain).unwrap();
            let overlays = load_terrain_overlays(&map, &vfs);
            let mut world = World::new();
            let (mut meshes, mut materials, mut images) =
                (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
            let mut commands = world.commands();
            spawn_terrain_overlays(&mut commands, overlays, &mut meshes, &mut materials, &mut images);
            world.flush();
            let laid: Vec<(AssetId<Mesh>, TerrainOverlayKind)> =
                world.query::<(&Mesh3d, &TerrainOverlaySurface)>().iter(&world).map(|(m, o)| (m.id(), o.kind)).collect();
            let size = |m: &Mesh| (m.count_vertices(), m.indices().map_or(0, |i| i.len() / 3));
            let mut sizes: Vec<_> = laid.iter().map(|(id, kind)| (size(meshes.get(*id).unwrap()), *kind, *id)).collect();
            sizes.sort_by_key(|s| std::cmp::Reverse(s.0));
            println!("{name}: ground {:?}, {} roads and decals, {:?} in all", size(&terrain), sizes.len(), sizes.iter().map(|s| s.0.0).sum::<usize>());
            let mut longest = 0.0f32;
            for (_, _, id) in &sizes {
                let mesh = meshes.get(*id).unwrap();
                let (p, order) = (attr3(mesh, Mesh::ATTRIBUTE_POSITION), mesh.indices().unwrap().iter().collect::<Vec<_>>());
                for t in order.as_chunks::<3>().0 {
                    let [a, b, c] = t.map(|v| Vec3::from(p[v]).xz());
                    longest = longest.max(a.distance(b)).max(b.distance(c)).max(c.distance(a));
                }
            }
            println!("  the longest edge is {longest:.1} m");
            for (size, kind, id) in sizes.iter().take(4) {
                let mesh = meshes.get(*id).unwrap();
                let p = attr3(mesh, Mesh::ATTRIBUTE_POSITION);
                let [x, _, z] = p[p.len() / 2];
                let crater = [CraterDig { x, z, radius: 4.0, depth: 0.8, scorch: 1.0, heavy: false }];
                let began = Instant::now();
                dig_terrain_craters_over(&mut terrain, &crater, Some(&base));
                let dug = began.elapsed();
                let ground = meshes.add(terrain.clone()).id();
                let began = Instant::now();
                let changed = conform_terrain_overlays_to_craters(&mut meshes, ground, Some(&base), &laid, &crater, false);
                println!(
                    "  {kind:?} {size:?}: dug in {:.2} ms, {} of the meshes on it re-seated in {:.2} ms",
                    dug.as_secs_f64() * 1e3,
                    changed.len(),
                    began.elapsed().as_secs_f64() * 1e3
                );
            }
        }
    }

    /// A `n`-vertex square map rising `grade` metres per metre along +x.
    fn hillside_map(n: usize, grade: f32) -> ScenarioMap {
        let mut map = flat_map(n);
        let half = (n - 1) as f32 * 0.5;
        for gz in 0..n {
            for gx in 0..n {
                map.heightfield.heights[gz * n + gx] = 10.0 + grade * (gx as f32 - half);
            }
        }
        map.heightfield.min_height = 10.0 - grade * half;
        map.heightfield.max_height = 10.0 + grade * half;
        map
    }

    /// BUG-107 (c): a crater rim on a hillside stays flush with the slope instead of
    /// floating above it as a ring, while the same crater on the flat keeps a clear,
    /// irregular (not perfectly round) rim.
    #[test]
    fn m55_a_crater_rim_on_a_hillside_stays_flush_with_the_slope() {
        let (radius, depth) = (4.0, 0.6);
        let dig = |map: &ScenarioMap| {
            let mut mesh = build_terrain_mesh(map, true);
            let before = attr3(&mesh, Mesh::ATTRIBUTE_POSITION);
            let base = terrain_base_heights(&mesh).unwrap();
            dig_terrain_craters_over(&mut mesh, &[CraterDig { x: 0.0, z: 0.0, radius, depth, scorch: 1.0, heavy: false }], Some(&base));
            (before, attr3(&mesh, Mesh::ATTRIBUTE_POSITION))
        };
        // Highest the dig raised any vertex outside the bowl, over its untouched height.
        let rim_raise = |before: &[[f32; 3]], after: &[[f32; 3]]| {
            before
                .iter()
                .zip(after)
                .filter(|(p, _)| (p[0] * p[0] + p[2] * p[2]).sqrt() >= radius * 0.9)
                .map(|(p, q)| q[1] - p[1])
                .fold(0.0f32, f32::max)
        };
        let (flat_before, flat_after) = dig(&flat_map(41));
        let flat_rim = rim_raise(&flat_before, &flat_after);
        assert!(flat_rim > depth * 0.15, "a clear rim on flat ground, {flat_rim}");
        let (hill_before, hill_after) = dig(&hillside_map(41, 0.4));
        let hill_rim = rim_raise(&hill_before, &hill_after);
        assert!(hill_rim < 0.04, "the rim lies flush on a 40% slope, stood {hill_rim} m proud");
        assert!(hill_rim < flat_rim * 0.25);
        // Nothing past the rim sits off the hillside plane, and the bowl still digs in.
        for (p, q) in hill_before.iter().zip(&hill_after) {
            let r = (p[0] * p[0] + p[2] * p[2]).sqrt();
            assert!(q[1] - p[1] < 0.04, "vertex at r {r} floats {} m", q[1] - p[1]);
        }
        let c = vertex_at(&hill_after, 0.0, 0.0);
        assert!(hill_before[c][1] - hill_after[c][1] > depth * CRATER_DEPTH_SCALE * 0.9, "bowl dug on the slope");
        // Gentle slopes keep most of the rim; the scale is smooth and bounded.
        assert!((crater_rim_slope_scale(0.0) - 1.0).abs() < 1e-6);
        assert!((crater_rim_slope_scale(CRATER_RIM_SLOPE_KNEE) - 0.5).abs() < 1e-6);
        assert!(crater_rim_slope_scale(0.4) < 0.15 && crater_rim_slope_scale(f32::NAN) == 1.0);
        // Organic rim: its height varies round the ring, within the noise band.
        let ring: Vec<f32> = (0..72)
            .map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 72.0;
                crater_rim_on_slope(a.cos() * radius, a.sin() * radius, radius, depth, 0.0, crater_seed(0.0, 0.0))
            })
            .collect();
        let (lo, hi) = ring.iter().fold((f32::MAX, f32::MIN), |(l, h), &v| (l.min(v), h.max(v)));
        let flat = crater_lip(radius, radius, depth);
        assert!(hi - lo > flat * 0.08, "irregular rim {lo}..{hi}");
        assert!(lo >= flat * (1.0 - CRATER_RIM_NOISE) - 1e-5 && hi <= flat * (1.0 + CRATER_RIM_NOISE) + 1e-5);
    }

    /// The exact surface sampler matches the drawn triangles at every vertex and between.
    #[test]
    fn m55_surface_height_follows_the_drawn_triangles() {
        let mut mesh = build_terrain_mesh(&hillside_map(21, 0.3), true);
        dig_terrain_craters(&mut mesh, &[CraterDig { x: 1.0, z: 2.0, radius: 3.0, depth: 0.5, scorch: 1.0, heavy: false }]);
        let pos = attr3(&mesh, Mesh::ATTRIBUTE_POSITION);
        let grid = TerrainMeshGrid::from_positions(&pos).unwrap();
        for p in pos.iter().step_by(7) {
            let h = grid.surface_height(&|i| pos[i][1], p[0], p[2]).unwrap();
            assert!((h - p[1]).abs() < 1e-4);
        }
        // Mid-cell points lie on the cell's c-b split triangles.
        let idx = tri_indices(&mesh);
        for (x, z) in [(0.3, 0.2), (1.7, 2.6), (-2.25, 1.5), (3.9, -0.1)] {
            let want = overlay_height(&pos, &idx, x, z).unwrap();
            let got = grid.surface_height(&|i| pos[i][1], x, z).unwrap();
            assert!((want - got).abs() < 1e-4, "({x}, {z}): triangles {want}, sampler {got}");
        }
        assert!(grid.surface_height(&|i| pos[i][1], 500.0, 0.0).is_none());
    }
}

/// M86: what water, wet ground and shadows look like, measured in drawn pictures.
#[cfg(test)]
mod light_tests;

/// Rivers, ice and roads of the installed maps.
#[cfg(test)]
mod ground_audit_tests;

#[cfg(test)]
pub(crate) mod m43_tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;
    use bevy::render::render_resource::{ShaderModuleDescriptor, ShaderSource};
    use bevy::render::renderer::RenderDevice;
    use poz2_map::{CoverGrid, Heightfield, ScenarioInfo, WaterMark};

    // ----- WGSL: a parse + validate pass over every shader variant ---------------

    /// The bevy_pbr items `coh2_terrain.wesl` imports, with Bevy's signatures
    /// (`forward_io::VertexOutput`, `pbr_types::PbrInput`, `pbr_functions::*`,
    /// `mesh_view_bindings::{view, globals}`), so naga can type-check our own code.
    const BEVY_STUBS: &str = r#"
struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @if(COH2_SEATED)
    @location(3) uv_b: vec2<f32>,
    @if(VERTEX_COLORS)
    @location(5) color: vec4<f32>,
}
struct FragmentOutput {
    @location(0) color: vec4<f32>,
}
struct StandardMaterial {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    perceptual_roughness: f32,
    metallic: f32,
    reflectance: vec3<f32>,
    flags: u32,
    alpha_cutoff: f32,
}
struct PbrInput {
    material: StandardMaterial,
    diffuse_occlusion: vec3<f32>,
    specular_occlusion: f32,
    frag_coord: vec4<f32>,
    world_position: vec4<f32>,
    world_normal: vec3<f32>,
    N: vec3<f32>,
    V: vec3<f32>,
    flags: u32,
}
const STANDARD_MATERIAL_FLAGS_UNLIT_BIT: u32 = 32u;
const STANDARD_MATERIAL_FLAGS_FOG_ENABLED_BIT: u32 = 64u;
struct Globals {
    time: f32,
    delta_time: f32,
    frame_count: u32,
}
struct View {
    clip_from_world: mat4x4<f32>,
    world_position: vec3<f32>,
}
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(11) var<uniform> globals: Globals;
fn pbr_input_from_standard_material(in: VertexOutput, is_front: bool) -> PbrInput {
    var p: PbrInput;
    p.world_position = in.world_position;
    p.world_normal = in.world_normal;
    p.N = in.world_normal;
    return p;
}
fn pbr_input_from_vertex_output(in: VertexOutput, is_front: bool, double_sided: bool) -> PbrInput {
    return pbr_input_from_standard_material(in, is_front);
}
fn alpha_discard(material_flags: u32, alpha_cutoff: f32, output_color: vec4<f32>) -> vec4<f32> {
    return output_color;
}
fn apply_pbr_lighting(in: PbrInput) -> vec4<f32> {
    return in.material.base_color;
}
fn main_pass_post_lighting_processing(pbr_input: PbrInput, input_color: vec4<f32>) -> vec4<f32> {
    return input_color;
}
"#;

    /// `src` as plain WGSL with the declarations and statements `defs` leave in it. Its import
    /// statements are dropped (the stubs stand in for the imports).
    pub(crate) fn preprocess(src: &str, defs: &[&str]) -> String {
        translate(src, defs, false)
    }

    /// [`preprocess`], and nothing in it that the entry point does not reach: what Bevy hands
    /// to the graphics card.
    pub(crate) fn compose(src: &str, defs: &[&str]) -> String {
        translate(src, defs, true)
    }

    fn translate(src: &str, defs: &[&str], strip: bool) -> String {
        let group = bevy::pbr::MATERIAL_BIND_GROUP_INDEX.to_string();
        let src = src.replace("constants::MATERIAL_BIND_GROUP", &group);
        let mut text: wesl::syntax::TranslationUnit = src.parse().unwrap_or_else(|e| panic!("{e}"));
        text.imports.clear();
        let path: wesl::syntax::ModulePath = "package::shader".parse().unwrap();
        let mut resolver = wesl::resolver::VirtualResolver::new();
        resolver.add_module(path.clone(), text.to_string().into());
        let mut options = wesl::CompileOptions { imports: false, visibility: false, strip, ..Default::default() };
        options.features.flags.extend(defs.iter().map(|def| (def.to_string(), true.into())));
        match wesl::compile(&path, &options, &resolver) {
            Ok(shader) => shader.to_string(),
            Err(e) => panic!("{defs:?}: {e}"),
        }
    }

    const VARIANTS: [&[&str]; 8] = [
        &["VERTEX_COLORS"],
        &[],
        // M85: the foot of a structure (`seated.rs`).
        &["COH2_SEATED"],
        &["COH2_WATER", "VERTEX_COLORS"],
        &["COH2_WATER"],
        // The ground of the low presets (`plain_ground.rs`).
        &["POZ2_PLAIN", "VERTEX_COLORS"],
        &["POZ2_PLAIN"],
        &["POZ2_PLAIN", "COH2_SEATED"],
    ];

    fn variant_source(defs: &[&str]) -> String {
        compose(&format!("{COH2_TERRAIN_WESL}\n{BEVY_STUBS}"), defs)
    }

    /// Held while a graphics instance is made or taken down: the Vulkan loader crashes when
    /// two tests do that at the same time.
    pub(crate) static GPU_INSTANCES: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A real wgpu device through Bevy's own renderer setup (Vulkan on the desktop), or
    /// `None` on a machine without a usable adapter. All tests share it.
    pub(crate) fn gpu() -> Option<RenderDevice> {
        static DEVICE: std::sync::OnceLock<Option<RenderDevice>> = std::sync::OnceLock::new();
        let device = DEVICE.get_or_init(|| {
            let _alone = GPU_INSTANCES.lock().unwrap_or_else(|e| e.into_inner());
            std::panic::catch_unwind(|| {
                let settings = bevy::render::settings::WgpuSettings::default();
                let backends = settings.backends.expect("a graphics API");
                bevy::tasks::block_on(bevy::render::renderer::initialize_renderer(backends, None, &settings))
                .0
            })
            .ok()
        });
        device.clone()
    }

    /// Every variant of `coh2_terrain.wesl` (terrain with and without vertex colours,
    /// water with and without) compiles on the GPU: wgpu runs naga's WGSL parser and
    /// validator, then the backend translation, and its default error handler panics
    /// on any error. (Composed with Bevy's own modules it is drawn by the picture tests.)
    #[test]
    fn m43_terrain_and_water_wgsl_compile_on_the_gpu() {
        // Text checks that hold everywhere.
        for defs in VARIANTS {
            let src = variant_source(defs);
            assert_eq!(src.matches("@fragment").count(), 1, "{defs:?}");
            let bound: Vec<u32> = src
                .lines()
                .filter_map(|l| l.trim().strip_prefix("@group(3) @binding("))
                .map(|rest| rest[..rest.find(')').unwrap()].parse().unwrap())
                .collect();
            if defs.contains(&"COH2_WATER") {
                assert_eq!(bound, vec![100], "water binds only its uniform");
                assert!(src.contains("globals.time") && src.contains("view.world_position"));
            } else if defs.contains(&"POZ2_PLAIN") {
                let last = if defs.contains(&"COH2_SEATED") { 114 } else { 110 };
                let all: Vec<u32> = (100..=last).filter(|b| ![105, 106].contains(b)).collect();
                assert_eq!(bound, all, "{defs:?}: no specular maps");
                assert!(!src.contains("globals.time"));
            } else if defs.contains(&"COH2_SEATED") {
                assert_eq!(bound, (100..=114).collect::<Vec<_>>(), "the terrain's bindings and the skirt's own");
                assert!(!src.contains("globals.time"));
            } else {
                assert_eq!(bound, (100..=110).collect::<Vec<_>>(), "terrain bindings");
                assert!(!src.contains("globals.time"));
            }
        }
        assert!(COH2_TERRAIN_WESL.contains(&format!("@if({COH2_WATER_SHADER_DEF})")));
        let Some(device) = gpu() else {
            eprintln!("skipping GPU shader compile: no wgpu adapter");
            return;
        };
        for defs in VARIANTS {
            let src = variant_source(defs);
            let compiled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                device.create_and_validate_shader_module(ShaderModuleDescriptor {
                    label: Some("coh2_terrain (m43 test)"),
                    source: ShaderSource::Wgsl(src.clone().into()),
                })
            }));
            assert!(compiled.is_ok(), "{defs:?}: coh2_terrain.wesl failed to compile (see the wgpu error above)");
        }
        // The check has teeth: a type error is caught.
        let broken = variant_source(&["VERTEX_COLORS"]).replace("let wet = clamp(max(bank, puddle), 0.0, 1.0)", "let wet = clamp(max(bank, puddle), 0.0, 1u)");
        assert!(broken.contains("1u)"));
        let bad = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            device.create_and_validate_shader_module(ShaderModuleDescriptor {
                label: Some("coh2_terrain broken (m43 test)"),
                source: ShaderSource::Wgsl(broken.into()),
            })
        }));
        assert!(bad.is_err(), "a mistyped shader must not compile");
    }

    /// Milestone 54: every variant of `coh2_terrain.wesl` goes through naga's WGSL
    /// front end and validator with only the default (core WebGPU) capabilities, then
    /// through the HLSL back end wgpu's DirectX 12 path uses (shader model 5.1 for FXC,
    /// and 6.0 for DXC) and the SPIR-V back end Vulkan uses. Runs on any machine, no GPU.
    #[test]
    fn m54_terrain_wgsl_translates_to_hlsl_for_dx12_and_spirv_for_vulkan() {
        use naga::back::{hlsl, spv};
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        for defs in VARIANTS {
            let src = variant_source(defs);
            let module = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{defs:?}: WGSL parse failed:\n{}", e.emit_to_string(&src)));
            let info = Validator::new(ValidationFlags::all(), Capabilities::default())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{defs:?}: naga validation failed: {e:?}"));
            assert_eq!(module.entry_points.len(), 1, "{defs:?}: one fragment entry point");
            let entry = &module.entry_points[0];
            assert_eq!(entry.stage, naga::ShaderStage::Fragment);
            for model in [hlsl::ShaderModel::V5_1, hlsl::ShaderModel::V6_0] {
                let options = hlsl::Options { shader_model: model, ..Default::default() };
                let mut out = String::new();
                let reflection = hlsl::Writer::new(&mut out, &options, &hlsl::PipelineOptions::default())
                    .write(&module, &info, None)
                    .unwrap_or_else(|e| panic!("{defs:?}: HLSL {model:?} translation failed: {e}"));
                assert_eq!(reflection.entry_point_names.len(), 1);
                let ep_name = reflection.entry_point_names[0].as_ref().unwrap_or_else(|e| panic!("{defs:?}: HLSL entry point: {e}"));
                assert!(out.contains(ep_name.as_str()), "{defs:?}: HLSL lacks its entry point {ep_name}");
                assert!(out.contains("SV_Target0"), "{defs:?}: HLSL fragment output");
            }
            let words = spv::write_vec(&module, &info, &spv::Options::default(), None)
                .unwrap_or_else(|e| panic!("{defs:?}: SPIR-V translation failed: {e}"));
            assert_eq!(words[0], 0x0723_0203, "{defs:?}: SPIR-V magic number");
        }
    }

    /// Value of `const NAME: f32 = x;` (or `u32 = xu;`) in the shader.
    fn wgsl_const(name: &str) -> f64 {
        let src = preprocess(&format!("{COH2_TERRAIN_WESL}\n{BEVY_STUBS}"), &[]);
        let at = src
            .find(&format!("const {name}: "))
            .unwrap_or_else(|| panic!("shader lacks const {name}"));
        let rest = &src[at..];
        let value = rest[rest.find('=').unwrap() + 1..rest.find(';').unwrap()].trim();
        value.trim_end_matches('u').parse().unwrap_or_else(|_| panic!("{name} = {value}"))
    }

    /// Field names of a WGSL struct, in order.
    fn wgsl_struct_fields(src: &str, name: &str) -> Vec<String> {
        let at = src.find(&format!("struct {name} {{")).unwrap_or_else(|| panic!("struct {name}"));
        let body = &src[at..at + src[at..].find('}').unwrap()];
        body.lines()
            .skip(1)
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with("//"))
            .map(|l| l[..l.find(':').unwrap()].to_string())
            .collect()
    }

    #[test]
    fn m43_shader_constants_and_uniform_layout_match_terrain_rs() {
        for (name, rust) in [
            ("CRATER_SCORCH_DARKEN", CRATER_SCORCH_DARKEN),
            ("SNOW_LUMA_MIN", SNOW_LUMA_MIN),
            ("SNOW_CHROMA_MAX", SNOW_CHROMA_MAX),
            ("SNOW_MELT_SCORCH", SNOW_MELT_SCORCH),
            ("SNOW_MELT_ROUGHNESS", SNOW_MELT_ROUGHNESS),
            ("CRATER_STRATA_PER_M", CRATER_STRATA_PER_M),
            ("WET_GROUND_DARKEN", WET_GROUND_DARKEN),
            ("WET_GROUND_ROUGHNESS", WET_GROUND_ROUGHNESS),
            ("WET_FILM_START", WET_FILM_START),
            ("WET_FILM_ROUGHNESS", WET_FILM_ROUGHNESS),
            ("WET_FILM_FLATTEN", WET_FILM_FLATTEN),
            ("MUD_SHEEN_ROUGHNESS", MUD_SHEEN_ROUGHNESS),
            ("MUD_SHEEN_MIX", MUD_SHEEN_MIX),
            ("MUD_SHEEN_DARKEN", MUD_SHEEN_DARKEN),
            ("SNOW_CRUST_ROUGHNESS", SNOW_CRUST_ROUGHNESS),
            ("SNOW_CRUST_MIX", SNOW_CRUST_MIX),
            ("SNOW_TRODDEN_ROUGHNESS", SNOW_TRODDEN_ROUGHNESS),
        ] {
            assert!((wgsl_const(name) - rust as f64).abs() < 1e-6, "{name}: shader {} vs rust {rust}", wgsl_const(name));
        }
        for (name, rust) in [
            ("LAYER_FLAG_GLS", LAYER_FLAG_GLS),
            ("LAYER_FLAG_SNOW", LAYER_FLAG_SNOW),
            ("LAYER_FLAG_MUD", LAYER_FLAG_MUD),
        ] {
            assert_eq!(wgsl_const(name) as u32, rust, "{name}");
        }
        // Surface flags sit above the texture flags and never collide.
        let all = [LAYER_FLAG_NRM, LAYER_FLAG_SPC, LAYER_FLAG_GLS, LAYER_FLAG_SNOW, LAYER_FLAG_MUD, LAYER_FLAG_STONE, LAYER_FLAG_WATER];
        assert_eq!(all.iter().fold(0, |a, b| a | b), all.iter().sum::<u32>());
        // Uniform layouts: same fields in the same order, and the std140 sizes the
        // WGSL structs have (16 + 16x16 + 4x16 + 16 + 16 and 4x16 bytes).
        let terrain = preprocess(&format!("{COH2_TERRAIN_WESL}\n{BEVY_STUBS}"), &[]);
        assert_eq!(
            wgsl_struct_fields(&terrain, "Coh2TerrainGpuParams"),
            ["layer_count", "world_w", "world_h", "pad", "layer_params", "layer_scale_v", "wet_rect", "surface"]
        );
        assert!(terrain.contains("layer_params: array<vec4<f32>, 16>,") && terrain.contains("layer_scale_v: array<vec4<f32>, 4>,"));
        assert_eq!(Coh2TerrainGpuParams::min_size().get(), 16 + 16 * 16 + 4 * 16 + 16 + 16);
        let water = preprocess(&format!("{COH2_TERRAIN_WESL}\n{BEVY_STUBS}"), &["COH2_WATER"]);
        assert_eq!(wgsl_struct_fields(&water, "Coh2WaterGpuParams"), ["shallow", "deep", "foam", "wind"]);
        assert_eq!(Coh2WaterGpuParams::min_size().get(), 4 * 16);
        // The melt ring outruns the burn's own fade-in, so snow melts past the dirt.
        assert!(SNOW_MELT_SCORCH < 0.2);
        // CPU snow mirror: fresh snow yes, pale warm stone and grass no.
        assert!(snow_tint([0.70, 0.72, 0.76]) > 0.99);
        assert!(snow_tint([0.40, 0.33, 0.25]) < 0.05, "warm pale stone is not snow");
        assert!(snow_tint([0.05, 0.09, 0.03]) == 0.0);
    }

    // ----- Surface classification -----------------------------------------------

    fn layer(name: &str, n: usize, paint: impl Fn(f32, f32) -> bool) -> TerrainPaintLayer {
        let mut mask = vec![0u8; n * n];
        for row in 0..n {
            for col in 0..n {
                let (x, z) = (col as f32 - (n - 1) as f32 * 0.5, row as f32 - (n - 1) as f32 * 0.5);
                if paint(x, z) {
                    mask[row * n + col] = 255;
                }
            }
        }
        TerrainPaintLayer {
            name: name.into(),
            scale_u: 1.0,
            scale_v: 1.0,
            rotation_rad: 0.0,
            mask_width: n,
            mask_height: n,
            mask,
        }
    }

    /// 40 m square: dry ground at 6 m, a river channel along `|z| < 3` west of `x = -4`
    /// (3 m deep past `x = -12`, a 0.3 m ford from -12 to -6, a just-flooded sill at
    /// -5), water plane 5 m. Paint: grass base, mud, snow and cobble strips in the east,
    /// a dirt path in the south-east.
    pub(super) fn surface_map(name: &str) -> ScenarioMap {
        let n = 41usize;
        let mut heights = Vec::with_capacity(n * n);
        for row in 0..n {
            for col in 0..n {
                let (x, z) = (col as f32 - 20.0, row as f32 - 20.0);
                let h = if z.abs() < 3.0 && x <= -4.0 {
                    if x <= -12.0 {
                        2.0
                    } else if x <= -6.0 {
                        4.7
                    } else {
                        5.08
                    }
                } else {
                    6.0
                };
                heights.push(h);
            }
        }
        let east = |x: f32, z: f32, lo: f32, hi: f32| z > -8.0 && x >= lo && x < hi;
        let map = ScenarioMap {
            vfs_base: name.into(),
            info: ScenarioInfo {
                scenario_name: name.into(),
                max_players: 2,
                playable_width: 40.0,
                playable_height: 40.0,
                points: Vec::new(),
            },
            heightfield: Heightfield {
                width: n,
                height: n,
                cell_size: 1.0,
                heights,
                min_height: 2.0,
                max_height: 6.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 1,
                height: 1,
                cells: vec![0],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: vec![
                layer("grass_meadow_01", n, |_, _| true),
                layer("mud_tracks_02", n, move |x, z| east(x, z, 0.0, 6.0)),
                layer("snow_drift_01", n, move |x, z| east(x, z, 6.0, 12.0)),
                layer("cobblestone_street", n, move |x, z| east(x, z, 12.0, 20.0)),
                layer("dirt_path_03", n, |x, z| x > 0.0 && z < -10.0),
            ],
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        };
        map.set_water_marks(vec![WaterMark { x: -15.0, y: 5.0, z: 0.0 }]);
        map
    }

    #[test]
    fn m43_surface_material_at_tells_snow_mud_dirt_grass_stone_and_water_apart() {
        use SurfaceMaterialKind::*;
        let map = surface_map("m43-surface-classes");
        let c = SurfaceClassifier::new(&map);
        for (x, z, want) in [
            (-2.0, 12.0, Grass),
            (3.0, 2.0, Mud),
            (9.0, 2.0, Snow),
            (16.0, 5.0, Stone),
            (10.0, -15.0, Dirt),
            (-16.0, 0.0, Water),
            (-9.0, 0.0, Water),
            // Flooded but too shallow to splash: soaked mud.
            (-5.0, 0.0, Mud),
            // Dry bank right next to the channel stays grass.
            (-16.0, 5.0, Grass),
        ] {
            assert_eq!(c.material_at(&map, x, z), want, "({x}, {z})");
            assert_eq!(surface_material_at(&map, x, z), want, "one-shot ({x}, {z})");
        }
        let deep = c.water_depth_at(&map, -16.0, 0.0).unwrap();
        let ford = c.water_depth_at(&map, -9.0, 0.0).unwrap();
        assert!((deep - 3.0).abs() < 0.05 && (ford - 0.3).abs() < 0.05, "{deep} {ford}");
        assert!(c.water_depth_at(&map, 10.0, 10.0).is_none());
        // Weights are a partition of unity, like the shader's.
        let w = c.kind_weights(&map, 3.0, 2.0);
        assert!((w.iter().map(|k| k.1).sum::<f32>() - 1.0).abs() < 1e-4);
        // Kinds from names and from tiles.
        assert_eq!(layer_surface_kind("winter_snow_road"), Snow);
        assert_eq!(layer_surface_kind("asphalt_cracked"), Stone);
        assert_eq!(layer_surface_kind("swamp_bog"), Mud);
        assert_eq!(layer_surface_kind("river_bed"), Water);
        assert_eq!(layer_surface_kind("autumn_leaves"), Grass);
        let white: Vec<u8> = [232u8, 236, 242, 255].repeat(4096);
        let green: Vec<u8> = [70u8, 96, 44, 255].repeat(4096);
        assert_eq!(tile_surface_kind("grass_02", &white), Snow, "a white tile under a neutral name");
        assert_eq!(tile_surface_kind("grass_02", &green), Grass);
        assert_eq!(tile_surface_kind("mud_01", &green), Mud);
        // Loaded kinds feed the classifier (and the shader flags).
        let c2 = SurfaceClassifier::with_layer_kinds(&map, vec![Snow, Mud, Snow, Stone, Dirt]);
        assert_eq!(c2.material_at(&map, -2.0, 12.0), Snow);
        assert_eq!(Snow.layer_flag(), LAYER_FLAG_SNOW);
        assert_eq!(Grass.layer_flag() | Dirt.layer_flag(), 0);
        assert_eq!(Stone.label(), "stone");
    }

    // ----- Water ----------------------------------------------------------------

    #[test]
    fn m43_water_sheet_carries_depth_shore_and_ford_with_shallow_and_deep_tints() {
        let map = surface_map("m43-water-sheet");
        let sheets = build_water_sheets(&map);
        assert_eq!(sheets.len(), 1);
        let sheet = &sheets[0];
        let n = sheet.positions.len();
        assert_eq!(sheet.colors.len(), n);
        assert_eq!(sheet.uvs.len(), n);
        assert_eq!(sheet.indices.len() % 3, 0);
        assert!(sheet.indices.iter().all(|&i| (i as usize) < n));
        let cells = sheet.indices.len() / 6;
        assert!(n < cells * 4, "corners are shared ({n} verts for {cells} cells)");
        let at = |x: f32, z: f32| {
            let i = sheet
                .positions
                .iter()
                .position(|p| (p[0] - x).abs() < 1e-3 && (p[2] - z).abs() < 1e-3)
                .unwrap_or_else(|| panic!("no corner at ({x}, {z})"));
            sheet.colors[i]
        };
        let deep = at(-16.0, 0.0);
        let ford = at(-10.0, 0.0);
        assert_eq!(deep[0], 1.0, "3 m is fully deep");
        assert!(deep[2] < 0.01, "a 3 m channel is no ford");
        assert!((ford[0] - 0.3 / WATER_DEEP_M).abs() < 0.03, "{ford:?}");
        assert!(ford[2] > 0.99, "0.3 m is a walkable ford");
        for (p, c) in sheet.positions.iter().zip(&sheet.colors) {
            assert!(c.iter().all(|v| (0.0..=1.0).contains(v)), "{c:?}");
            assert!((p[1] - (5.0 + WATER_LIFT_M)).abs() < 1e-4);
            // The channel's banks are at |z| = 2..4 (2 m cells): edge corners are shore.
            if p[2].abs() > 3.9 {
                assert_eq!(c[1], 1.0, "bank corner {p:?}");
            }
        }
        assert!(sheet.colors.iter().any(|c| c[1] < 1.0), "the middle of the channel is open water");
        let mesh = water_sheet_mesh(WaterSheet {
            positions: sheet.positions.clone(),
            normals: sheet.normals.clone(),
            uvs: sheet.uvs.clone(),
            colors: sheet.colors.clone(),
            indices: sheet.indices.clone(),
        });
        assert_eq!(mesh.asset_usage, RenderAssetUsages::RENDER_WORLD);
        assert!(matches!(mesh.attribute(Mesh::ATTRIBUTE_COLOR), Some(VertexAttributeValues::Float32x4(v)) if v.len() == n));

        // Body colour: a see-through sandy ford against an opaque dark slate channel.
        let p = Coh2WaterGpuParams::default();
        let shallow = water_surface_tint(0.3, &p);
        let deep = water_surface_tint(3.0, &p);
        assert!(shallow[3] < 0.4 && deep[3] > 0.8, "{shallow:?} {deep:?}");
        assert!(shallow[0] > shallow[2], "fords read sandy / muddy");
        assert!(deep[2] > deep[0], "channels read blue-slate");
        assert!(shallow[0] + shallow[1] + shallow[2] > deep[0] + deep[1] + deep[2]);
        assert!(water_ford_factor(0.0) == 1.0 && water_ford_factor(2.0) == 0.0);

        // The terrain's wetness mask: bed under the water, a soaked bank fading uphill.
        let mask = water_wetness_mask(&map);
        assert_eq!((mask.width, mask.height), (20, 20));
        assert_eq!(mask.rgba.len(), 20 * 20 * 4);
        let (bank, bed) = mask.sample(-15.0, 0.0);
        assert_eq!(bank, 1.0);
        assert!(bed > 0.99);
        let (bank_dry, bed_dry) = mask.sample(-15.0, 5.0);
        assert!(bank_dry > 0.1 && bank_dry < 0.9 && bed_dry == 0.0, "bank {bank_dry}");
        assert_eq!(mask.sample(15.0, 15.0), (0.0, 0.0), "far from the river stays dry");
        assert_eq!(mask.sample(-30.0, 0.0), (0.0, 0.0), "outside the mask");
        // A map with no water gets no mask, and the shader rect is zero.
        let dry = surface_map("m43-water-dry");
        dry.set_water_marks(Vec::new());
        let none = water_wetness_mask(&dry);
        assert!(none.rgba.is_empty() && none.rect == Vec4::ZERO);
        // Water wind follows the map; a winter map gets colder water.
        assert!(Coh2WaterGpuParams::for_map(&map).wind.is_finite());
        let mut cold = surface_map("m43-water-winter");
        cold.info.scenario_name = "frozen river winter".into();
        let wp = Coh2WaterGpuParams::for_map(&cold);
        assert!(wp.shallow.x < p.shallow.x && wp.deep.z < p.deep.z + 0.01);
    }

    /// 40 m square with a shallow V-shaped stream along `x`: the bed is 0.6 m under the 5 m
    /// water plane on `z = 0` and rises 0.1 m a metre, so the waterline is at `|z| = 6` and
    /// the banks climb on gently from there.
    pub(super) fn gentle_bank_map(name: &str) -> ScenarioMap {
        let mut map = surface_map(name);
        let n = map.heightfield.width;
        map.heightfield.heights = (0..n * n).map(|i| 4.4 + 0.1 * ((i / n) as f32 - 20.0).abs()).collect();
        map.heightfield.min_height = 4.4;
        map.heightfield.max_height = 6.4;
        map.set_water_marks(vec![WaterMark { x: 0.0, y: 5.0, z: 0.0 }]);
        map
    }

    /// M81: the water sheet thins out to nothing at the waterline, over the real depth
    /// under each of its vertices, instead of keeping its opacity (and its foam) up to its
    /// own last triangle: no hard polygon edge where shallow water meets the bank.
    #[test]
    fn m81_water_shoreline_fades_smoothly_to_nothing_at_the_bank() {
        let map = gentle_bank_map("m81-water-shore");
        let sheets = build_water_sheets(&map);
        assert_eq!(sheets.len(), 1);
        let sheet = &sheets[0];
        let colour_at = |x: f32, z: f32| {
            let i = sheet
                .positions
                .iter()
                .position(|p| (p[0] - x).abs() < 1e-3 && (p[2] - z).abs() < 1e-3)
                .unwrap_or_else(|| panic!("no water vertex at ({x}, {z})"));
            sheet.colors[i]
        };
        // A vertex every metre (the heightfield's own grid), not every 2 m flood cell.
        assert_eq!(WATER_MESH_STEP_M, 1.0);
        let reach = sheet.positions.iter().map(|p| p[2].abs()).fold(0.0f32, f32::max);
        assert_eq!(reach, 6.0, "the sheet ends on the waterline");
        // Across the bank: clear on the waterline, full two metres in, eased between.
        let across: Vec<f32> = (0..=6).rev().map(|z| water_edge_alpha(colour_at(0.0, z as f32)[3])).collect();
        assert_eq!(across[0], 0.0, "clear on the waterline: {across:?}");
        assert_eq!(*across.last().unwrap(), 1.0, "full opacity mid-stream: {across:?}");
        assert!(across.windows(2).all(|w| w[1] >= w[0]), "never dips on the way in: {across:?}");
        assert!(across.windows(2).all(|w| w[1] - w[0] < 0.6), "no step, a ramp: {across:?}");
        assert!(across.iter().filter(|a| **a > 0.02 && **a < 0.98).count() >= 2, "a ramp of several vertices: {across:?}");
        // The whole edge along the bank is clear, on both sides: nothing to outline.
        for (p, c) in sheet.positions.iter().zip(&sheet.colors) {
            let alpha = water_edge_alpha(c[3]);
            if (p[2].abs() - 6.0).abs() < 1e-3 {
                assert_eq!(alpha, 0.0, "bank vertex {p:?}");
                assert_eq!(c[1], 1.0, "and it is still the shoreline (foam, calm water)");
            }
            let want = water_edge_alpha(water_edge_value(0.6 - 0.1 * p[2].abs(), f32::MAX));
            assert!((alpha - want).abs() < 1e-4, "{p:?}: {alpha} against {want}");
            // The shoreline value is metres from the edge, eased over the fade distance.
            if p[0].abs() < 12.0 {
                let shore = (1.0 - (6.0 - p[2].abs()) / WATER_SHORE_FADE_M).clamp(0.0, 1.0);
                assert!((c[1] - shore).abs() < 1e-4, "{p:?}: shore {} against {shore}", c[1]);
            }
        }
        // The playable rect's border is no bank: the stream runs off the map at full depth.
        assert_eq!(water_edge_alpha(colour_at(-20.0, 0.0)[3]), 1.0);
        // The edge value itself: by depth, and by the distance from an open edge.
        assert_eq!(water_edge_alpha(water_edge_value(0.0, f32::MAX)), 0.0, "the waterline");
        assert_eq!(water_edge_alpha(water_edge_value(-0.4, f32::MAX)), 0.0, "ground above the plane");
        assert_eq!(water_edge_alpha(water_edge_value(WATER_EDGE_SOFT_DEPTH_M, f32::MAX)), 1.0);
        assert_eq!(water_edge_alpha(water_edge_value(2.0, 0.0)), 0.0, "an open edge of the sheet");
        assert!((water_edge_alpha(water_edge_value(2.0, WATER_OPEN_EDGE_FADE_M * 0.5)) - 0.5).abs() < 1e-4);
        assert_eq!(water_edge_alpha(water_edge_value(2.0, WATER_OPEN_EDGE_FADE_M)), 1.0);
        // Every triangle faces up, and each quad is split along the diagonal the fade
        // changes least across (a diagonal fade has no sawtooth).
        let weigh = |i: u32| sheet.colors[i as usize][3] * 2.0 + sheet.colors[i as usize][1];
        for tri in sheet.indices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|k| Vec3::from(sheet.positions[tri[k] as usize]));
            assert!((b - a).cross(c - a).y > 0.0, "triangle {tri:?} faces down");
        }
        for quad in sheet.indices.as_chunks::<6>().0 {
            let mut corners: Vec<u32> = quad.to_vec();
            corners.sort_unstable();
            corners.dedup();
            assert_eq!(corners.len(), 4);
            // The shared edge of the two triangles is the diagonal.
            let shared: Vec<u32> = quad[..3].iter().copied().filter(|i| quad[3..].contains(i)).collect();
            let other: Vec<u32> = corners.iter().copied().filter(|i| !shared.contains(i)).collect();
            assert_eq!((shared.len(), other.len()), (2, 2));
            assert!(
                (weigh(shared[0]) - weigh(shared[1])).abs() <= (weigh(other[0]) - weigh(other[1])).abs() + 1e-5,
                "quad {quad:?} is split across its fade"
            );
        }
        // The steep-walled channel of the M43 map: its walls are above the plane at the
        // sheet's edge, so that edge is clear too.
        let steep = surface_map("m81-water-steep");
        for sheet in build_water_sheets(&steep) {
            for (p, c) in sheet.positions.iter().zip(&sheet.colors) {
                if p[2].abs() > 2.9 {
                    assert_eq!(water_edge_alpha(c[3]), 0.0, "wall vertex {p:?}");
                }
            }
            assert!(sheet.colors.iter().any(|c| water_edge_alpha(c[3]) == 1.0), "the channel itself is water");
        }
        // The shader applies the same fade, and its foam goes with the water.
        assert!(COH2_TERRAIN_WESL.contains("let edge_fade = smoothstep(0.5, 1.0, edge);"));
        assert!(COH2_TERRAIN_WESL.contains("out.color = vec4<f32>(out.color.rgb / cover, cover * edge_fade);"));
        assert!(!COH2_TERRAIN_WESL.contains("smoothstep(0.90, 1.0, shore) * 0.85"), "the old 15% edge is gone");
    }

    /// M81: a road through a ford lies on the river bed under the water. Its submerged
    /// vertices sit below the water sheet (and on the bed, not under it), it darkens as it
    /// gets wet and fades toward deep water, its dry part is untouched, and the water is
    /// drawn after it, so the road is seen through the water and not on top of it.
    #[test]
    fn m81_submerged_road_sits_under_the_water_and_draws_before_it() {
        let map = gentle_bank_map("m81-ford-road");
        let cells = flood_water_cells(&map);
        let plane = 5.0;
        let sheet_y = plane + WATER_LIFT_M;
        // A pebble road straight across the stream.
        let pt = |z: f32| poz2_map::TerrainSplinePoint { x: 0.0, z, width: 4.0, y_offset: 0.0 };
        let spline = TerrainSpline {
            texture_stem: "road\\pebbly_spline_01".into(),
            tex_scale: 49.25,
            points: vec![pt(-14.0), pt(-5.0), pt(5.0), pt(14.0)],
        };
        let dry = build_ribbon_geometry(&map, &spline).expect("ribbon");
        let mut road = build_ribbon_geometry(&map, &spline).expect("ribbon");
        let n = road.positions.len();
        let changed = submerge_overlay_geometry(&map, &cells, &mut road);
        assert!(changed > 0 && changed < n, "{changed} of {n} vertices are in the water");
        assert_eq!((road.alpha.len(), road.shade.len()), (n, n));
        let (mut under, mut on_bank) = (0, 0);
        for i in 0..n {
            let [x, y, z] = road.positions[i];
            let ground = map.heightfield.sample_world(x, z);
            let depth = plane - ground;
            let was = dry.positions[i];
            assert_eq!((was[0], was[2]), (x, z), "a vertex only ever moves down");
            let alpha_share = road.alpha[i] / dry.alpha[i].max(1e-6);
            let shade_share = road.shade[i] / dry.shade[i].max(1e-6);
            if cells.plane_at(x, z).is_none() {
                assert_eq!(road.positions[i], was, "dry vertex {was:?}");
                assert_eq!((road.alpha[i], road.shade[i]), (dry.alpha[i], dry.shade[i]));
                on_bank += 1;
                continue;
            }
            assert!(y <= was[1] + 1e-6);
            if depth > 0.0 {
                under += 1;
                assert!(y < sheet_y - SUBMERGED_OVERLAY_CLEAR_M + 1e-4, "{x},{z}: road {y} at the sheet {sheet_y}");
                assert!(y > ground, "{x},{z}: road {y} under the bed {ground}");
                assert!(shade_share < 1.0, "a wet road is darker");
            }
            if depth > 0.5 && dry.alpha[i] > 0.05 {
                assert!(alpha_share < 0.55, "{x},{z}: {alpha_share} of its opacity {depth} m down");
                assert!((shade_share - SUBMERGED_OVERLAY_WET_SHADE).abs() < 1e-3, "{shade_share}");
            }
        }
        assert!(under >= 8 && on_bank >= 8, "{under} under water, {on_bank} on the bank");
        // The film at the waterline: a vertex whose usual lift would poke through the
        // sheet is held just under it, and still off the bed.
        let film = |z: f32| {
            let ground = map.heightfield.sample_world(0.0, z);
            let mut geom = SurfaceGeom {
                positions: vec![[0.0, ground + RIBBON_LIFT, z]],
                normals: vec![[0.0, 1.0, 0.0]],
                uvs: vec![[0.0, 0.0]],
                indices: Vec::new(),
                alpha: Vec::new(),
                shade: Vec::new(),
            };
            submerge_overlay_geometry(&map, &cells, &mut geom);
            (geom.positions[0][1], ground)
        };
        let at = (500..620)
            .map(|cm| cm as f32 * 0.01)
            .find(|&z| {
                let room = sheet_y - SUBMERGED_OVERLAY_CLEAR_M - map.heightfield.sample_world(0.0, z);
                room > SUBMERGED_OVERLAY_MIN_LIFT_M && room < RIBBON_LIFT - 0.001
            })
            .expect("the bank comes up through the sheet");
        let (y, ground) = film(at);
        assert!(ground + RIBBON_LIFT > sheet_y - SUBMERGED_OVERLAY_CLEAR_M, "the usual lift would reach the sheet");
        assert!((y - (sheet_y - SUBMERGED_OVERLAY_CLEAR_M)).abs() < 1e-5 && y > ground, "{y} over {ground}");
        // The look by depth: untouched well above the plane, soaked at it, faded below.
        assert_eq!(submerged_overlay_look(-0.5), (1.0, 1.0));
        let (alpha, shade) = submerged_overlay_look(0.1);
        assert!(alpha == 1.0 && (shade - SUBMERGED_OVERLAY_WET_SHADE).abs() < 1e-6);
        let (alpha, _) = submerged_overlay_look(WATER_FORD_MAX_M + 1.0);
        assert!((alpha - SUBMERGED_OVERLAY_DEEP_ALPHA).abs() < 1e-6);
        // A dry map changes nothing.
        let dry_map = surface_map("m81-ford-dry");
        dry_map.set_water_marks(Vec::new());
        let mut untouched = build_ribbon_geometry(&dry_map, &spline).expect("ribbon");
        assert_eq!(submerge_overlay_geometry(&dry_map, &flood_water_cells(&dry_map), &mut untouched), 0);
        // Draw order: decals, then roads, then the water over both.
        let water = water_material(Coh2WaterGpuParams::default());
        assert_eq!(water.base.depth_bias, WATER_DEPTH_BIAS);
        assert!(matches!(water.base.alpha_mode, AlphaMode::Blend));
        assert!(WATER_DEPTH_BIAS > ROAD_RIBBON_DEPTH_BIAS && ROAD_RIBBON_DEPTH_BIAS > DECAL_DEPTH_BIAS);
    }

    /// M80: deep water is the muddy colour of the map's own river bed, not one fixed slate
    /// blue; its brightness and opacity stay those of the stock colours.
    #[test]
    fn m80_deep_water_takes_the_muddy_colour_of_the_maps_bed() {
        let stock = Coh2WaterGpuParams::default();
        assert!(stock.deep.z > stock.deep.x, "the stock channel colour is slate blue");
        let luma = |c: Vec4| linear_luma(c.truncate());

        // The river of the test map runs through grass: murky olive, green over blue.
        let grass = surface_map("m80-water-grass");
        let on_grass = Coh2WaterGpuParams::for_map(&grass);
        assert!(on_grass.deep.x > on_grass.deep.z && on_grass.deep.y > on_grass.deep.z, "{:?}", on_grass.deep);
        // A bog: brown, red over green over blue.
        let mut bog = surface_map("m80-water-bog");
        bog.terrain_layers[0].name = "mud_bog_01".into();
        let on_mud = Coh2WaterGpuParams::for_map(&bog);
        assert!(on_mud.deep.x > on_mud.deep.y && on_mud.deep.y > on_mud.deep.z, "{:?}", on_mud.deep);
        assert!(on_mud.shallow.x > on_mud.shallow.z, "{:?}", on_mud.shallow);
        assert!(
            on_mud.deep.x / on_mud.deep.y > on_grass.deep.x / on_grass.deep.y + 0.1,
            "the bog is browner than the meadow stream: {:?} / {:?}",
            on_mud.deep,
            on_grass.deep
        );
        for p in [on_grass, on_mud] {
            // As dark and as opaque as before; fords as bright and as clear.
            assert!((luma(p.deep) / luma(stock.deep) - 1.0).abs() < 0.12, "{:?}", p.deep);
            assert!((luma(p.shallow) / luma(stock.shallow) - 1.0).abs() < 0.12, "{:?}", p.shallow);
            assert_eq!((p.deep.w, p.shallow.w), (stock.deep.w, stock.shallow.w));
            let deep = water_surface_tint(3.0, &p);
            assert!(deep[0] > deep[2] && deep[3] > 0.8, "a deep channel draws muddy and opaque: {deep:?}");
        }
        // The bed colour is read where the water is: grass round the mark, not the
        // cobbles and mud across the map.
        let bed = water_bed_linear_rgb(&grass).expect("bed");
        assert!(bed.y > bed.x && bed.x > bed.z, "{bed:?}");

        // No water, or no paint layers: the stock colours.
        let dry = surface_map("m80-water-dry");
        dry.set_water_marks(Vec::new());
        assert_eq!(water_bed_linear_rgb(&dry), None);
        assert_eq!(Coh2WaterGpuParams::for_map(&dry).deep, stock.deep);
        let mut bare = surface_map("m80-water-bare");
        bare.terrain_layers.clear();
        assert_eq!(Coh2WaterGpuParams::for_map(&bare).deep, stock.deep);
        // Winter keeps its cold grey water.
        let mut cold = surface_map("m80-water-winter");
        cold.info.scenario_name = "frozen river winter".into();
        let wp = Coh2WaterGpuParams::for_map(&cold);
        assert!(wp.deep.z > wp.deep.x, "{:?}", wp.deep);
    }

    // ----- Deep pits ------------------------------------------------------------

    fn rgb_at(mesh: &Mesh, i: usize) -> [f32; 4] {
        match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(c)) => c[i],
            _ => panic!("colours"),
        }
    }

    fn height_at(mesh: &Mesh, i: usize) -> f32 {
        match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(p)) => p[i][1],
            _ => panic!("positions"),
        }
    }

    #[test]
    fn m43_deep_craters_bake_bowl_occlusion_and_shallow_ones_do_not() {
        let mut map = surface_map("m43-pit");
        map.heightfield.heights.iter_mut().for_each(|h| *h = 2.0);
        let fresh = build_terrain_mesh(&map, true);
        let base = terrain_base_heights(&fresh).unwrap();
        let grid = TerrainMeshGrid::from_positions(match fresh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(p)) => p,
            _ => panic!(),
        })
        .unwrap();
        let centre = ((0.0 - grid.z0) / grid.dz).round() as usize * grid.verts_x + ((0.0 - grid.x0) / grid.dx).round() as usize;
        let dig = |depth: f32, with_base: bool| {
            let mut m = fresh.clone();
            let c = CraterDig { x: 0.0, z: 0.0, radius: 5.0, depth, scorch: 1.0, heavy: false };
            dig_terrain_craters_over(&mut m, &[c], with_base.then_some(base.as_slice()));
            m
        };
        // A field-gun hole (0.24 m): no occlusion, the burn alone.
        let (plain, shaded) = (dig(0.24, false), dig(0.24, true));
        assert_eq!(rgb_at(&plain, centre), rgb_at(&shaded, centre));
        // A pit as deep as a stack goes: the floor darkens by the pit occlusion of its depth.
        let (plain, shaded) = (dig(1.3, false), dig(1.3, true));
        let dug = base[centre] - height_at(&shaded, centre);
        assert!(dug > CRATER_PIT_AO_START_M + 0.4 && dug < CRATER_STACK_MAX_M, "dug {dug}");
        let ratio = rgb_at(&shaded, centre)[0] / rgb_at(&plain, centre)[0];
        assert!((ratio - crater_pit_occlusion(dug)).abs() < 1e-4, "{ratio} vs {}", crater_pit_occlusion(dug));
        assert!(ratio < 0.9);
        assert_eq!(rgb_at(&shaded, centre)[3], rgb_at(&plain, centre)[3], "the burn is untouched");
        // The shader recovers a pit-deep relief from it (the burn divided out).
        let c = rgb_at(&shaded, centre);
        let scorch = 1.0 - c[3];
        let relief = c[0].max(c[1]).max(c[2]) / (1.0 - CRATER_SCORCH_DARKEN * scorch);
        assert!(relief < 0.92, "relief {relief} reads as a pit");
        // Digging the same hole again (no deeper) does not darken it twice.
        let mut again = shaded.clone();
        dig_terrain_craters_over(
            &mut again,
            &[CraterDig { x: 0.0, z: 0.0, radius: 5.0, depth: 0.0, scorch: 1.0, heavy: false }],
            Some(&base),
        );
        assert!((rgb_at(&again, centre)[0] - rgb_at(&shaded, centre)[0]).abs() < 1e-5);
        // The occlusion curve: none above the start depth, capped at the full depth.
        assert_eq!(crater_pit_occlusion(CRATER_PIT_AO_START_M), 1.0);
        assert!((crater_pit_occlusion(5.0) - (1.0 - CRATER_PIT_AO)).abs() < 1e-6);
    }
}

#[cfg(test)]
mod m20_ice_tests {
    use super::*;
    use poz2_map::{CoverGrid, Heightfield, ScenarioInfo, WaterMark};

    /// 64 m flat map at y=0 with a 1.5 m deep, 16 m square basin at the centre.
    pub(super) fn basin_map(layer: &str) -> ScenarioMap {
        let n = 33;
        let cell = 2.0;
        let mut heights = vec![0.0f32; n * n];
        for row in 0..n {
            for col in 0..n {
                let x = col as f32 * cell - 32.0;
                let z = row as f32 * cell - 32.0;
                if x.abs() <= 8.0 && z.abs() <= 8.0 {
                    heights[row * n + col] = -1.5;
                }
            }
        }
        ScenarioMap {
            vfs_base: String::new(),
            info: ScenarioInfo {
                scenario_name: "ice test".into(),
                max_players: 2,
                playable_width: 64.0,
                playable_height: 64.0,
                points: Vec::new(),
            },
            heightfield: Heightfield {
                width: n,
                height: n,
                cell_size: cell,
                heights,
                min_height: -1.5,
                max_height: 0.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 1,
                height: 1,
                cells: vec![0],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: vec![TerrainPaintLayer {
                name: layer.into(),
                scale_u: 1.0,
                scale_v: 1.0,
                rotation_rad: 0.0,
                mask_width: 0,
                mask_height: 0,
                mask: Vec::new(),
            }],
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    fn plane(y: f32) -> Vec<WaterMark> {
        vec![WaterMark { x: 0.0, y, z: 0.0 }]
    }

    #[test]
    fn winter_basin_freezes_only_the_cells_under_the_water_plane() {
        let map = basin_map("snow_01");
        assert!(map_is_winter(&map));
        assert!(
            winter_ice_layout(&map, false, None).is_none(),
            "an empty vfs_base has no registered water marks"
        );
        let layout = ice_sheet_layout_from_marks(&map, &plane(-0.3), None).expect("basin freezes");
        let (centre, shore_dry) = (
            layout.cell_at(0.0, 0.0).expect("centre cell"),
            layout.cell_at(20.0, 20.0).expect("dry cell"),
        );
        assert!(layout.is_frozen(centre));
        assert!(!layout.is_frozen(shore_dry));
        assert!((layout.surface_at(0.0, 0.0).unwrap() - (-0.3 + ICE_SURFACE_LIFT_M)).abs() < 1e-5);
        assert!(
            layout.depth[centre] > 1.0,
            "deep middle, depth {}",
            layout.depth[centre]
        );
        // The basin is 16 m wide plus a shore ring of partly wet cells: 8-10 cells a side.
        let n = layout.frozen_count();
        assert!((64..=100).contains(&n), "frozen cells {n}");
        // Above the lakebed nothing is wet.
        assert!(ice_sheet_layout_from_marks(&map, &plane(-1.6), None).is_none());
        assert!(ice_sheet_layout_from_marks(&map, &[], None).is_none());
    }

    #[test]
    fn summer_maps_never_get_an_ice_sheet() {
        let map = basin_map("grass_01");
        assert!(!map_is_winter(&map));
        assert!(winter_ice_layout(&map, false, None).is_none());
    }

    #[test]
    fn options_uses_ice_flag_parses_lua_assignments() {
        assert!(options_text_uses_ice("Options = {\n\tuses_ice = true,\n}"));
        assert!(options_text_uses_ice("  uses_ice=true"));
        assert!(!options_text_uses_ice("uses_ice = false,"));
        assert!(!options_text_uses_ice("-- uses_ice = true"));
        assert!(!options_text_uses_ice("uses_ice_sheet = true"));
    }

    #[test]
    fn low_ground_away_from_every_mark_stays_dry() {
        // Two equal basins; only one has a water mark.
        let mut map = basin_map("snow");
        let n = map.heightfield.width;
        for row in 0..n {
            for col in 0..n {
                let x = col as f32 * 2.0 - 32.0;
                let z = row as f32 * 2.0 - 32.0;
                if x > 18.0 && x < 28.0 && z > 18.0 && z < 28.0 {
                    map.heightfield.heights[row * n + col] = -1.5;
                }
            }
        }
        let layout = ice_sheet_layout_from_marks(&map, &plane(-0.3), None).unwrap();
        assert!(layout.is_frozen(layout.cell_at(0.0, 0.0).unwrap()));
        assert!(
            !layout.is_frozen(layout.cell_at(23.0, 23.0).unwrap()),
            "unmarked hollow froze"
        );
        // A 0.2 m film of flat ground under the plane, behind a bank, is a street and no lake.
        let mut film = basin_map("snow");
        for (i, h) in film.heightfield.heights.iter_mut().enumerate() {
            let (x, z) = ((i % n) as f32 * 2.0 - 32.0, (i / n) as f32 * 2.0 - 32.0);
            if x.abs().max(z.abs()) > 14.0 {
                *h = -0.5;
            }
        }
        let filmed = ice_sheet_layout_from_marks(&film, &plane(-0.3), None).unwrap();
        assert!(
            filmed.is_frozen(filmed.cell_at(9.0, 0.0).unwrap()),
            "shore ring"
        );
        assert!(
            !filmed.is_frozen(filmed.cell_at(24.0, 0.0).unwrap()),
            "film froze"
        );
        // A mark on the bank, 6 m outside the basin edge, still seeds it.
        let bank = vec![WaterMark {
            x: 13.0,
            y: -0.3,
            z: 0.0,
        }];
        let seeded = ice_sheet_layout_from_marks(&map, &bank, None).expect("bank mark seeds");
        assert!(seeded.is_frozen(seeded.cell_at(0.0, 0.0).unwrap()));
    }

    #[test]
    fn ice_is_dark_over_the_channel_and_snowed_up_along_the_bank() {
        let samples = 256;
        let mean = |at: &dyn Fn(f32, f32) -> [f32; 4]| {
            let mut sum = [0.0f32; 3];
            for i in 0..samples {
                let c = at(i as f32 * 3.7, i as f32 * -2.3);
                assert_eq!(c[3], 1.0);
                // Cold everywhere: slate and teal, never grey-brown.
                assert!(c[2] > c[0] && c[1] > c[0], "{c:?}");
                for k in 0..3 {
                    sum[k] += c[k] / samples as f32;
                }
            }
            sum
        };
        let [bank, slope, channel] = [0.05, 0.8, 2.5].map(|depth| mean(&|x, z| ice_tint(depth, x, z)));
        assert!(bank[1] > slope[1] * 1.3 && slope[1] > channel[1] * 1.5, "{bank:?} {slope:?} {channel:?}");
        assert!(channel[1] < 0.25, "deep water shows dark through the ice: {channel:?}");
        assert!(channel[2] > channel[0] * 1.6, "and cold");
        // The reaches differ: no flat sheet of one colour.
        let deep: Vec<f32> = (0..samples).map(|i| ice_tint(1.0, i as f32 * 3.7, i as f32 * -2.3)[1]).collect();
        let (low, high) = deep.iter().fold((f32::MAX, 0.0f32), |(l, h), &v| (l.min(v), h.max(v)));
        assert!(high > low * 1.5, "{low}..{high}");
        // Snow lies along the bank, and in streaks on less than half of the river.
        let cover = |depth: f32| -> Vec<f32> {
            (0..samples).map(|i| ice_snow_cover(depth, i as f32 * 3.7, i as f32 * -2.3)).collect()
        };
        assert!(cover(0.0).iter().all(|&c| c > 0.9 && c <= 1.0));
        let river = cover(2.5);
        let streaked = river.iter().filter(|&&c| c > 0.1).count();
        assert!(streaked > samples / 50 && streaked < samples / 2, "{streaked} of {samples}");
        // Cracked ice is wetter than the ice it was, open water darker than any.
        for i in 0..samples {
            let (x, z) = (i as f32 * 3.7, i as f32 * -2.3);
            assert!(ice_look_tint(IceCellLook::Cracked, 1.0, x, z)[1] < ice_tint(1.0, x, z)[1]);
        }
        let hole = ice_look_tint(IceCellLook::Hole, 1.0, 0.0, 0.0);
        assert!(hole[0] + hole[1] + hole[2] < 0.4);
    }

    #[test]
    fn snow_lies_on_whole_ice_and_not_over_a_hole() {
        let map = basin_map("winter_snow");
        let layout = ice_sheet_layout_from_marks(&map, &plane(-0.3), None).unwrap();
        let quads = |look: IceCellLook| {
            let mesh = build_ice_snow_mesh(&layout, |_| look);
            mesh.indices().map_or(0, |i| i.len() / 6)
        };
        assert!(quads(IceCellLook::Solid) > 0 && quads(IceCellLook::Solid) <= layout.frozen_count());
        // Every cell broken: only the corners the round holes leave on the bank carry any.
        let broken = build_ice_snow_mesh(&layout, |_| IceCellLook::Hole);
        let holes = crate::ice_surface::IceHoles::new(&layout, |_| true);
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(at)) = broken.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("positions");
        };
        assert!(at.iter().all(|p| holes.openness(Vec2::new(p[0], p[2])) < 0.65), "none over the water");
        assert!(!at.iter().any(|p| p[0].abs() < 3.0 && p[2].abs() < 3.0), "nor in the middle of it");
        let most = |look: IceCellLook| {
            let mesh = build_ice_snow_mesh(&layout, |_| look);
            let Some(bevy::mesh::VertexAttributeValues::Float32x4(c)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR) else {
                panic!("colours");
            };
            c.iter().map(|c| c[3]).fold(0.0, f32::max)
        };
        assert!(most(IceCellLook::Solid) <= 1.0);
        assert!(most(IceCellLook::Cracked) < most(IceCellLook::Solid), "it slides off cracked ice");
    }

    #[test]
    fn a_cracked_cell_wears_on_until_it_breaks() {
        let worn = poz2_sim::ICE_CELL_HP * poz2_sim::ICE_CRACK_FRACTION;
        assert_eq!([worn, worn * 0.5, worn * 0.01, 0.0].map(ice_wear), [0, 1, 2, 2]);
        let mut grid = poz2_sim::IceGrid::new(4, 4, 8.0, 8.0);
        grid.freeze_rect(-4.0, -4.0, 4.0, 4.0);
        grid.cells[5] = poz2_sim::IceCellState::CrackedIce;
        let signs = [0.9, 0.5, 0.1].map(|left| {
            grid.hp[5] = worn * left;
            ice_state_signature(&grid)
        });
        assert!(signs[0] != signs[1] && signs[1] != signs[2], "each stage is drawn");
    }

    #[test]
    fn ice_mesh_has_one_upward_quad_per_frozen_cell_and_holes_sit_lower() {
        let map = basin_map("winter_snow");
        let layout = ice_sheet_layout_from_marks(&map, &plane(-0.3), None).unwrap();
        let centre = layout.cell_at(0.0, 0.0).unwrap();
        let mesh = build_ice_sheet_mesh(&layout, |i| {
            if i == centre {
                IceCellLook::Hole
            } else {
                IceCellLook::Solid
            }
        });
        assert_eq!(mesh.asset_usage, RenderAssetUsages::RENDER_WORLD);
        let frozen = layout.frozen_count();
        // Solid cells weld their corners: far fewer than four vertices per cell. Only the
        // cells round the hole are cut fine.
        let whole = build_ice_sheet_mesh(&layout, |_| IceCellLook::Solid);
        let verts = whole.count_vertices();
        assert!(
            verts < frozen * 2 && verts > frozen,
            "verts {verts} for {frozen} cells"
        );
        assert_eq!(whole.indices().unwrap().len(), frozen * 6);
        assert!(mesh.count_vertices() < verts + 9 * 8 * 8 * 5);
        let Some(Indices::U32(idx)) = mesh.indices() else {
            panic!("u32 indices");
        };
        assert!(idx.len() > frozen * 6);
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions");
        };
        // Triangles face up.
        for tri in idx.chunks(3) {
            let [a, b, c] = [
                pos[tri[0] as usize],
                pos[tri[1] as usize],
                pos[tri[2] as usize],
            ];
            let ab = Vec3::from(b) - Vec3::from(a);
            let ac = Vec3::from(c) - Vec3::from(a);
            assert!(ab.cross(ac).y > -1.0e-6);
        }
        let surface = -0.3 + ICE_SURFACE_LIFT_M;
        let lowest = pos.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
        assert!((lowest - (surface - ICE_HOLE_DROP_M)).abs() < 1e-5);
        assert!(mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_none());
    }

    #[test]
    fn ice_mesh_rebuilds_as_sim_cells_crack_break_and_refreeze() {
        use poz2_sim::{IceCellState, IceGrid};
        let map = basin_map("winter_snow");
        let layout = ice_sheet_layout_from_marks(&map, &plane(-0.3), None).unwrap();
        // The sim grid uses its own cell size (4 m) so lookups must go by world position.
        let mut grid = IceGrid::new(16, 16, 64.0, 64.0);
        grid.freeze_rect(-12.0, -12.0, 12.0, 12.0);
        let surface = -0.3 + ICE_SURFACE_LIFT_M;
        let lowest = |mesh: &Mesh| {
            let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                panic!("positions");
            };
            pos.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min)
        };
        let centre = layout.cell_at(0.5, 0.5).unwrap();

        // Intact: the signature of a fresh sheet, every cell solid, nothing sunk.
        assert_eq!(ice_state_signature(&grid), ICE_ALL_SOLID_SIGNATURE);
        let intact = rebuild_ice_sheet_mesh(&layout, |x, z| grid.state_at_world(x, z));
        assert!((lowest(&intact) - surface).abs() < 1e-5);
        let solid_verts = intact.count_vertices();
        assert_eq!(
            solid_verts,
            build_ice_sheet_mesh(&layout, |_| IceCellLook::Solid).count_vertices()
        );

        // SolidIce -> CrackedIce: new signature, the cell under it draws cracked with its own corners.
        let (cx, cz) = grid.cell_at_world(0.5, 0.5).unwrap();
        grid.cells[cz * grid.width + cx] = IceCellState::CrackedIce;
        let cracked_sig = ice_state_signature(&grid);
        assert_ne!(cracked_sig, ICE_ALL_SOLID_SIGNATURE);
        let looks = ice_sheet_looks(&layout, |x, z| grid.state_at_world(x, z));
        assert_eq!(looks[centre], IceCellLook::Cracked);
        let cracked = rebuild_ice_sheet_mesh(&layout, |x, z| grid.state_at_world(x, z));
        assert!(cracked.count_vertices() > solid_verts);
        assert!(
            (lowest(&cracked) - surface).abs() < 1e-5,
            "cracked ice stays at the surface"
        );

        // CrackedIce -> OpenWater: another signature, the hole sinks under the surface.
        grid.cells[cz * grid.width + cx] = IceCellState::OpenWater;
        let open_sig = ice_state_signature(&grid);
        assert_ne!(open_sig, cracked_sig);
        assert_ne!(open_sig, ICE_ALL_SOLID_SIGNATURE);
        let looks = ice_sheet_looks(&layout, |x, z| grid.state_at_world(x, z));
        assert_eq!(looks[centre], IceCellLook::Hole);
        let broken = rebuild_ice_sheet_mesh(&layout, |x, z| grid.state_at_world(x, z));
        assert!((lowest(&broken) - (surface - ICE_HOLE_DROP_M)).abs() < 1e-5);

        // Refrozen: back to the intact signature and mesh.
        grid.cells[cz * grid.width + cx] = IceCellState::SolidIce;
        assert_eq!(ice_state_signature(&grid), ICE_ALL_SOLID_SIGNATURE);
        let refrozen = rebuild_ice_sheet_mesh(&layout, |x, z| grid.state_at_world(x, z));
        assert_eq!(refrozen.count_vertices(), solid_verts);
        assert_eq!(ice_look_for_state(IceCellState::Land), IceCellLook::Solid);
    }

    #[test]
    fn ice_far_past_the_playable_edge_is_frozen_but_not_drawn() {
        let map = basin_map("snow");
        let mut layout = ice_sheet_layout_from_marks(&map, &plane(-0.3), None).unwrap();
        let all = build_ice_sheet_mesh(&layout, |_| IceCellLook::Solid);
        layout.draw_half_x = 2.5;
        layout.draw_half_z = 2.5;
        let centre = layout.cell_at(0.0, 0.0).unwrap();
        let edge = layout.cell_at(7.0, 7.0).unwrap();
        assert!(layout.is_drawn(centre) && layout.is_frozen(edge) && !layout.is_drawn(edge));
        let cropped = build_ice_sheet_mesh(&layout, |_| IceCellLook::Solid);
        // Cell centres sit on odd metres: 2.5 m keeps the 2x2 cells at +-1 m, 9 welded corners.
        assert_eq!(cropped.count_vertices(), 9);
        assert!(all.count_vertices() > cropped.count_vertices());
    }

    #[test]
    fn fog_clears_the_ice_surface_over_a_basin() {
        let map = basin_map("snow");
        let layout = ice_sheet_layout_from_marks(&map, &plane(-0.3), None).unwrap();
        let ice = Some(&layout);
        assert!(
            (frozen_surface_height(&map, ice, 0.0, 0.0) - (-0.3 + ICE_SURFACE_LIFT_M)).abs() < 1e-5
        );
        assert_eq!(frozen_surface_height(&map, ice, 24.0, 24.0), 0.0);
        assert_eq!(frozen_surface_height(&map, None, 0.0, 0.0), -1.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_map::{CoverGrid, Heightfield, ScenarioInfo, TerrainSplinePoint};

    fn ramp_map() -> ScenarioMap {
        let width = 33usize;
        let height = 3usize;
        let mut heights = Vec::with_capacity(width * height);
        for _z in 0..height {
            for x in 0..width {
                heights.push(x as f32);
            }
        }
        ScenarioMap {
            vfs_base: String::new(),
            info: ScenarioInfo {
                scenario_name: "ramp".into(),
                max_players: 2,
                playable_width: 32.0,
                playable_height: 16.0,
                points: Vec::new(),
            },
            heightfield: Heightfield {
                width,
                height,
                cell_size: 1.0,
                heights,
                min_height: 0.0,
                max_height: 32.0,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 1,
                height: 1,
                cells: vec![0],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    /// `n`² heightfield at 1 m cells with a `playable` metre square in the middle.
    fn bumpy_map(n: usize, playable: f32) -> ScenarioMap {
        let mut map = ramp_map();
        let heights: Vec<f32> = (0..n * n)
            .map(|i| ((i % n) as f32 * 0.37).sin() * 3.0 + ((i / n) as f32 * 0.21).cos() * 2.0)
            .collect();
        map.heightfield = Heightfield {
            width: n,
            height: n,
            cell_size: 1.0,
            heights,
            min_height: -5.0,
            max_height: 5.0,
        };
        map.info.playable_width = playable;
        map.info.playable_height = playable;
        map
    }

    fn mesh_indices(mesh: &Mesh) -> Vec<u32> {
        match mesh.indices() {
            Some(Indices::U32(v)) => v.clone(),
            other => panic!("indices: {other:?}"),
        }
    }

    #[test]
    fn off_map_skirt_is_coarse_watertight_and_the_playable_area_stays_one_to_one() {
        use bevy::mesh::VertexAttributeValues;
        let n = 161usize;
        let map = bumpy_map(n, 16.0);
        let mesh = build_terrain_mesh(&map, true);
        let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(v)) => v.clone(),
            other => panic!("positions: {other:?}"),
        };
        assert_eq!(
            positions.len(),
            n * n,
            "vertex buffer keeps every HFLD sample"
        );
        let idx = mesh_indices(&mesh);
        let tris = idx.len() / 3;
        let full = (n - 1) * (n - 1) * 2;
        assert!(tris < full * 6 / 10, "{tris} of {full} triangles");

        // Every triangle faces up.
        for t in idx.as_chunks::<3>().0 {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(positions[i as usize]));
            assert!((b - a).cross(c - a).y > 0.0, "triangle {t:?} faces down");
        }
        // Watertight: each edge is shared by two triangles, except on the grid border.
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for t in idx.as_chunks::<3>().0 {
            for (p, q) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *edges.entry((p.min(q), p.max(q))).or_default() += 1;
            }
        }
        let on_border = |i: u32| {
            let (x, z) = (i as usize % n, i as usize / n);
            x == 0 || z == 0 || x == n - 1 || z == n - 1
        };
        for ((p, q), count) in &edges {
            if on_border(*p) && on_border(*q) {
                assert_eq!(*count, 1, "border edge {p}-{q}");
            } else {
                assert_eq!(*count, 2, "edge {p}-{q} is a crack or a T-junction");
            }
        }
        // Playable cells keep the retail split (the c-b diagonal in engine rows).
        let tri_set: std::collections::HashSet<[u32; 3]> =
            idx.as_chunks::<3>().0.iter().map(|t| [t[0], t[1], t[2]]).collect();
        let mid = (n / 2) as u32;
        let a = mid * n as u32 + mid;
        let (b, c, d) = (a + 1, a + n as u32, a + n as u32 + 1);
        assert!(tri_set.contains(&[a, c, b]) && tri_set.contains(&[c, d, b]));
    }

    /// BUG-136: a muddy road cover with General Mud's 2.19 m `y_offset` drapes on the
    /// terrain (every vertex `RIBBON_LIFT` over the ground), so the alpha-blended mud never
    /// hangs over the soldiers walking it.
    #[test]
    fn bug136_mud_road_ribbon_drapes_on_the_terrain_despite_its_y_offset() {
        let map = ramp_map();
        let pt = |x: f32| TerrainSplinePoint { x, z: 0.0, width: 6.0, y_offset: 2.19 };
        let spline = TerrainSpline {
            texture_stem: "road_asphalt\\road_muddy_spline_01_cover".into(),
            tex_scale: 16.0,
            points: vec![pt(-12.0), pt(0.0), pt(12.0)],
        };
        let ribbon = build_ribbon_geometry(&map, &spline).expect("ribbon");
        assert!(!ribbon.positions.is_empty());
        for p in &ribbon.positions {
            let ground = map.heightfield.sample_world(p[0], p[2]);
            let lift = p[1] - ground;
            assert!((lift - RIBBON_LIFT).abs() < 1e-3, "mud sheet {lift:.2} m over the road at {p:?}");
            // Well under a crouching soldier's knee: nothing translucent between him and the camera.
            assert!(lift < 0.1);
        }
    }

    /// BUG-136 live: every vertex of General Mud's muddy road covers sits on the terrain.
    #[test]
    fn bug136_live_general_mud_muddy_roads_sit_on_the_ground() {
        let Some(vfs) = poz2_vfs::discover_coh2_install(None).ok().and_then(|d| Vfs::mount(&d, "english").ok()) else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let map = ScenarioMap::load_from_vfs(&vfs, "general_mud").expect("general_mud loads");
        let muddy: Vec<&TerrainSpline> = map
            .terrain_splines
            .iter()
            .filter(|s| s.texture_stem.to_ascii_lowercase().contains("muddy"))
            .collect();
        assert!(!muddy.is_empty(), "General Mud has muddy road splines");
        assert!(
            muddy.iter().any(|s| s.points.iter().any(|p| p.y_offset > 2.0)),
            "the retail muddy cover carries its 2.19 m y_offset (the BUG-136 cause)"
        );
        let mut checked = 0;
        for spline in muddy {
            let Some(ribbon) = build_ribbon_geometry(&map, spline) else { continue };
            for p in &ribbon.positions {
                let lift = p[1] - map.heightfield.sample_world(p[0], p[2]);
                assert!(lift < 0.1, "muddy road vertex {lift:.2} m above the ground");
                checked += 1;
            }
        }
        assert!(checked > 100, "{checked} vertices");
    }

    fn facing_up(geom: &SurfaceGeom) -> bool {
        let i0 = geom.indices[0] as usize;
        let i1 = geom.indices[1] as usize;
        let i2 = geom.indices[2] as usize;
        let a = Vec3::from(geom.positions[i0]);
        let b = Vec3::from(geom.positions[i1]);
        let c = Vec3::from(geom.positions[i2]);
        (b - a).cross(c - a).y > 0.0
    }

    #[test]
    fn weight_slots_pack_overlays_not_the_base() {
        assert_eq!(weight_slot(0), None);
        assert_eq!(weight_slot(1), Some((0, 0)));
        assert_eq!(weight_slot(4), Some((0, 3)));
        assert_eq!(weight_slot(5), Some((1, 0)));
        assert_eq!(weight_slot(15), Some((3, 2)));
        assert_eq!(weight_slot(16), None);

        let mut layers = Vec::new();
        for index in 0..6 {
            let mut mask = vec![0u8; 4];
            mask[0] = 10 + index as u8;
            mask[3] = 200;
            layers.push(TerrainPaintLayer {
                name: format!("layer{index}"),
                scale_u: 1.0,
                scale_v: 1.0,
                rotation_rad: 0.0,
                mask_width: 2,
                mask_height: 2,
                mask,
            });
        }
        let (w, h, packed) = pack_overlay_weights(&layers);
        assert_eq!((w, h), (2, 2));
        assert!(!packed[..4].contains(&10), "base layer is not stored");
        assert_eq!(packed[0], 11, "layer 1 sits in slice 0 red");
        assert_eq!(packed[3], 14, "layer 4 sits in slice 0 alpha");
        let slice1 = 2 * 2 * 4;
        assert_eq!(packed[slice1], 15, "layer 5 sits in slice 1 red");
        assert_eq!(packed[slice1 + 3 * 4], 200);
    }

    /// M80 (screenshot 1, the streaked road): `SDTA`'s float is texels per metre, so a
    /// strip repeats every `texture height / density` metres and its texels stay square.
    #[test]
    fn m80_road_strip_repeats_by_its_texel_density() {
        assert!((ribbon_repeat_metres(32.0, 512) - 16.0).abs() < 1e-4);
        assert!((ribbon_repeat_metres(25.6, 256) - 10.0).abs() < 1e-4);
        // Crossing in the Woods: pebbly_spline_01 (256x512) at 49.25 texels per metre.
        let pebbles = ribbon_repeat_metres(49.25, 512);
        assert!((pebbles - 10.396).abs() < 0.01, "{pebbles}");
        // Read as metres per repeat this was 49.25 m: the pebbles drawn 4.7x too long.
        assert!(49.25 / pebbles > 4.5);
        // No density, or a strip that did not load: the World Builder default.
        for (scale, height) in [(0.0, 512), (f32::NAN, 512), (-3.0, 512), (32.0, 2)] {
            assert!((ribbon_repeat_metres(scale, height) - 16.0).abs() < 1e-4, "{scale} {height}");
        }

        let map = ramp_map();
        let road = TerrainSpline {
            texture_stem: "pebbly_spline_01".into(),
            tex_scale: 49.25,
            points: vec![
                TerrainSplinePoint { x: -12.0, z: 0.0, width: 5.2, y_offset: 0.0 },
                TerrainSplinePoint { x: 12.0, z: 0.0, width: 5.2, y_offset: 0.0 },
            ],
        };
        let ribbon = build_ribbon_geometry_for_strip(&map, &road, 512).expect("ribbon");
        let end_v = ribbon.uvs[ribbon.uvs.len() - 1][1];
        assert!((end_v - 24.0 / pebbles).abs() < 0.02, "24 m of road is {end_v} repeats");
        // Square texels: the 256 px across 5.2 m and the 512 px along one repeat agree.
        let (across, along) = (256.0 / 5.2, 512.0 / (24.0 / end_v));
        assert!((across / along - 1.0).abs() < 0.03, "{across} px/m across, {along} px/m along");
        // U still runs across the ribbon and V along it.
        assert!((ribbon.uvs[0][0] - ribbon.uvs[3][0]).abs() > 0.99);
        assert!((ribbon.uvs[0][1] - ribbon.uvs[3][1]).abs() < 1e-4);
    }

    /// M80 (screenshot 1, the kinked bend): the control points are knots of a smooth curve.
    #[test]
    fn m80_road_bends_are_smooth_curves_through_their_control_points() {
        let pt = |x: f32, z: f32| TerrainSplinePoint { x, z, width: 5.0, y_offset: 0.0 };
        // Like the retail roads: knots 15-40 m apart, one turning more than 100 degrees.
        let knots = vec![pt(0.0, 0.0), pt(30.0, 0.0), pt(38.0, 22.0), pt(10.0, 24.0), pt(-15.0, 44.0)];
        let line = subdivide_spline(&knots, 3.0);
        for k in &knots {
            assert!(
                line.iter().any(|p| (p.x - k.x).hypot(p.z - k.z) < 1e-3),
                "the curve passes through ({}, {})",
                k.x,
                k.z
            );
        }
        let heading = |a: &TerrainSplinePoint, b: &TerrainSplinePoint| (b.z - a.z).atan2(b.x - a.x);
        let turn_at = |pts: &[TerrainSplinePoint]| {
            pts.windows(3)
                .map(|w| {
                    let d = heading(&w[1], &w[2]) - heading(&w[0], &w[1]);
                    d.sin().atan2(d.cos()).abs().to_degrees()
                })
                .fold(0.0f32, f32::max)
        };
        // Joined by straight chords the road turned over 100 degrees at one knot.
        assert!(turn_at(&knots) > 100.0, "{}", turn_at(&knots));
        let worst = turn_at(&line);
        assert!(worst <= RIBBON_MAX_TURN_DEG * 1.6, "sharpest step turns {worst} degrees");
        let longest = line.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].z - w[0].z)).fold(0.0f32, f32::max);
        assert!(longest <= 3.4, "longest step {longest} m");
        assert!(line.iter().all(|p| (p.width - 5.0).abs() < 1e-4));

        // A two-point road stays a straight line.
        let straight = subdivide_spline(&knots[..2], 3.0);
        assert_eq!(straight.len(), 11);
        assert!(straight.iter().all(|p| p.z.abs() < 1e-5));

        // The laid ribbon keeps its width round the bend: no row shears across a miter.
        let map = ramp_map();
        let bend = TerrainSpline {
            texture_stem: "bend".into(),
            tex_scale: 32.0,
            points: vec![pt(-10.0, -8.0), pt(6.0, -8.0), pt(8.0, 8.0)],
        };
        let ribbon = build_ribbon_geometry(&map, &bend).expect("bend");
        let mut widths = (f32::MAX, f32::MIN);
        for row in ribbon.positions.as_chunks::<4>().0 {
            let w = (row[3][0] - row[0][0]).hypot(row[3][2] - row[0][2]);
            widths = (widths.0.min(w), widths.1.max(w));
        }
        assert!(widths.0 > 4.8 && widths.1 < 5.2, "ribbon width round the bend: {widths:?}");
        assert!(facing_up(&ribbon));
    }

    #[test]
    fn ribbon_subdivides_and_decal_batches_follow_the_heightfield() {
        let mut map = ramp_map();
        let spline = TerrainSpline {
            texture_stem: "nm_road_dirt\\grassy_road_01".into(),
            tex_scale: 32.0,
            points: vec![
                TerrainSplinePoint {
                    x: -12.0,
                    z: 0.0,
                    width: 4.0,
                    y_offset: 0.0,
                },
                TerrainSplinePoint {
                    x: 12.0,
                    z: 0.0,
                    width: 4.0,
                    y_offset: 0.5,
                },
            ],
        };
        let ribbon = build_ribbon_geometry(&map, &spline).expect("ribbon");
        assert_eq!(ribbon.positions.len(), 36, "24 m split every 3 m, 4 across");
        assert_eq!(ribbon.indices.len(), 144);
        assert_eq!(ribbon.alpha.len(), ribbon.positions.len());
        assert!(facing_up(&ribbon));
        let start_y = ribbon.positions[0][1];
        let mid_y = ribbon.positions[16][1];
        let end_y = ribbon.positions[32][1];
        assert!((start_y - (4.0 + RIBBON_LIFT)).abs() < 0.15, "{start_y}");
        assert!(mid_y > start_y + 8.0, "middle follows the ramp, {mid_y}");
        // BUG-136: the 0.5 m `y_offset` does not lift the ribbon off the terrain.
        assert!((end_y - (28.0 + RIBBON_LIFT)).abs() < 0.2, "{end_y}");
        let across = (ribbon.positions[3][2] - ribbon.positions[0][2]).abs();
        assert!(
            (across - 4.0).abs() < 0.05,
            "width is the full ribbon, {across}"
        );
        // `u` runs mirrored across the ribbon (the spline is mirrored into engine axes).
        assert!(
            (ribbon.uvs[0][0] - 1.0).abs() < 1e-4,
            "u starts at the strip's far edge"
        );
        assert!(
            (ribbon.uvs[3][0] - 0.0).abs() < 1e-4,
            "u ends at the strip's near edge"
        );
        assert!(ribbon.uvs[0][1].abs() < 1e-4, "v starts at the cap");
        let end_v = ribbon.uvs[ribbon.uvs.len() - 1][1];
        // M80: 32 texels per metre on a 512 px strip repeats every 16 m.
        assert!((end_v - 24.0 / 16.0).abs() < 0.02, "{end_v}");
        assert!(
            ribbon.alpha[..4].iter().all(|alpha| *alpha < 0.01),
            "start cap fades out"
        );
        assert!(
            ribbon.alpha[ribbon.alpha.len() - 4..]
                .iter()
                .all(|alpha| *alpha < 0.01),
            "end cap fades out"
        );
        assert!(
            ribbon.alpha[4] < 0.01 && ribbon.alpha[7] < 0.01,
            "outer edge stays clear"
        );
        assert!(
            ribbon.alpha[5] > 0.9 && ribbon.alpha[6] > 0.9,
            "inner columns are opaque past the cap"
        );

        let bend = TerrainSpline {
            texture_stem: "bend".into(),
            tex_scale: 16.0,
            points: vec![
                TerrainSplinePoint {
                    x: 0.0,
                    z: 0.0,
                    width: 4.0,
                    y_offset: 0.0,
                },
                TerrainSplinePoint {
                    x: 12.0,
                    z: 0.0,
                    width: 4.0,
                    y_offset: 0.0,
                },
                TerrainSplinePoint {
                    x: 12.0,
                    z: 12.0,
                    width: 4.0,
                    y_offset: 0.0,
                },
            ],
        };
        let bent = build_ribbon_geometry(&map, &bend).expect("bend");
        let mut nearest = f32::MAX;
        for position in &bent.positions {
            let dx = position[0] - 12.0;
            let dz = position[2];
            nearest = nearest.min((dx * dx + dz * dz).sqrt());
        }
        assert!(nearest < 5.0, "corner still reaches the joint, {nearest}");
        for position in &bent.positions {
            let dx = position[0] - 12.0;
            let dz = position[2];
            let distance = (dx * dx + dz * dz).sqrt();
            if position[0] > 8.0 && position[2] < 4.0 {
                assert!(distance < 6.5, "miter spike {distance}");
            }
        }
        let collapsed = TerrainSpline {
            texture_stem: "collapsed".into(),
            tex_scale: 8.0,
            points: vec![
                TerrainSplinePoint {
                    x: 1.0,
                    z: 1.0,
                    width: 4.0,
                    y_offset: 0.0,
                },
                TerrainSplinePoint {
                    x: 1.0,
                    z: 1.0,
                    width: 4.0,
                    y_offset: 0.0,
                },
            ],
        };
        assert!(build_ribbon_geometry(&map, &collapsed).is_none());
        let absurd = TerrainSpline {
            texture_stem: "absurd".into(),
            tex_scale: 16.0,
            points: vec![
                TerrainSplinePoint {
                    x: -6.0,
                    z: 0.0,
                    width: 500.0,
                    y_offset: 0.0,
                },
                TerrainSplinePoint {
                    x: 6.0,
                    z: 0.0,
                    width: 500.0,
                    y_offset: 0.0,
                },
            ],
        };
        let clamped = build_ribbon_geometry(&map, &absurd).expect("clamped");
        let clamped_across = (clamped.positions[3][2] - clamped.positions[0][2]).abs();
        assert!(
            (clamped_across - RIBBON_WIDTH_MAX).abs() < 0.05,
            "{clamped_across}"
        );
        assert!(radial_edge_fade([0.5, 0.5]) > 0.99);
        assert!(radial_edge_fade([0.0, 0.5]) < 0.01);
        assert!(radial_edge_fade([0.0, 0.0]) < 0.01);
        let mut opaque = DecodedRgt {
            w: 1,
            h: 1,
            rgba: vec![180, 160, 120, 255],
            format: poz2_art::RgtPixelFormat::Bc1,
        };
        let mask = DecodedRgt {
            w: 1,
            h: 1,
            rgba: vec![40, 40, 40, 255],
            format: poz2_art::RgtPixelFormat::Bc1,
        };
        apply_coverage_alpha(&mut opaque, &mask);
        assert_eq!(opaque.rgba[3], 40, "opaque diffuse takes the alp luma");
        let mut punched = DecodedRgt {
            w: 1,
            h: 1,
            rgba: vec![10, 20, 30, 100],
            format: poz2_art::RgtPixelFormat::Bc3,
        };
        let same = DecodedRgt {
            w: 1,
            h: 1,
            rgba: vec![100, 100, 100, 100],
            format: poz2_art::RgtPixelFormat::Bc3,
        };
        apply_coverage_alpha(&mut punched, &same);
        assert_eq!(punched.rgba[3], 100, "matching alp is not squared");

        map.terrain_decals = vec![
            TerrainDecal {
                texture_stem: "mud\\mud_track_01".into(),
                x: 1.0,
                z: 0.0,
                scale_x: 10.0,
                scale_z: 10.0,
                rotation_rad: 0.0,
                tint: [239, 192, 128, 255],
            },
            TerrainDecal {
                texture_stem: "mud\\mud_track_01".into(),
                x: -2.0,
                z: 0.2,
                scale_x: 4.0,
                scale_z: 4.0,
                rotation_rad: 0.0,
                tint: [255, 255, 255, 128],
            },
            TerrainDecal {
                texture_stem: "nm_flora\\leaves_thin".into(),
                x: 0.0,
                z: 0.0,
                scale_x: 2.0,
                scale_z: 2.0,
                rotation_rad: 0.0,
                tint: [255, 255, 255, 255],
            },
            TerrainDecal {
                texture_stem: "mud\\mud_track_01".into(),
                x: 80.0,
                z: 0.0,
                scale_x: 4.0,
                scale_z: 4.0,
                rotation_rad: 0.0,
                tint: [255, 255, 255, 255],
            },
        ];
        let large = build_decal_geometry(&map, &map.terrain_decals[0]).unwrap();
        let small = build_decal_geometry(&map, &map.terrain_decals[2]).unwrap();
        assert_eq!(large.positions.len(), 25, "4x4 quads");
        assert_eq!(small.positions.len(), 9, "2x2 quads");
        assert!(facing_up(&large));
        assert!(large.positions.iter().any(|p| (p[0] - 6.0).abs() < 0.05));
        assert!(
            (large.positions[0][1] - DECAL_LIFT).abs() > 0.5
                || large.positions.iter().any(|p| p[1] > DECAL_LIFT + 1.0)
        );

        let dir = poz2_vfs::discover_coh2_install(None).expect("local CoH2 install");
        let vfs = Vfs::mount(&dir, "english").expect("mount");
        map.terrain_splines = vec![
            spline,
            TerrainSpline {
                texture_stem: "nm_road_dirt\\grassy_road_01".into(),
                tex_scale: 32.0,
                points: vec![
                    TerrainSplinePoint {
                        x: -6.0,
                        z: 2.0,
                        width: 2.0,
                        y_offset: 0.0,
                    },
                    TerrainSplinePoint {
                        x: 6.0,
                        z: 2.0,
                        width: 2.0,
                        y_offset: 0.0,
                    },
                ],
            },
        ];
        let overlays = load_terrain_overlays(&map, &vfs);
        assert_eq!(overlays.ribbons.len(), 1, "same stem batches together");
        assert_eq!(overlays.ribbons[0].positions.len(), 36 + 20);
        assert!(overlays.ribbons[0].diffuse_width >= 64);
        assert!(
            overlays.ribbons[0].normal_width >= 64,
            "road normal resolved"
        );
        assert_eq!(overlays.decals.len(), 2);
        let mud = overlays
            .decals
            .iter()
            .find(|batch| batch.texture_stem.contains("mud_track"))
            .expect("mud batch");
        assert_eq!(
            mud.positions.len(),
            25 + 9,
            "outside decal dropped, two mud decals kept"
        );
        // SPLT tint `[239, 192, 128, 255]` is BGRA (`B=239, G=192, R=128, A=255`).
        assert!((mud.colors[0][0] - 128.0 / 255.0).abs() < 0.01);
        assert!((mud.colors[0][1] - 192.0 / 255.0).abs() < 0.01);
        assert!((mud.colors[0][2] - 239.0 / 255.0).abs() < 0.01);
        assert!((mud.colors[0][3] - 1.0).abs() < 0.01);
        assert!((mud.colors[25][3] - 128.0 / 255.0).abs() < 0.01);
    }

    #[test]
    fn retail_tiles_build_rgb_normals_and_rotated_layers() {
        let dir = poz2_vfs::discover_coh2_install(None).expect("local CoH2 install");
        let vfs = Vfs::mount(&dir, "english").expect("mount");
        let mut map = ramp_map();
        map.terrain_layers = vec![
            TerrainPaintLayer {
                name: "grass\\grass_mixed_06".into(),
                scale_u: 0.8,
                scale_v: 0.8,
                rotation_rad: 0.593,
                mask_width: 2,
                mask_height: 2,
                mask: vec![255, 255, 255, 255],
            },
            TerrainPaintLayer {
                name: "dirt\\dirt_rocky_01".into(),
                scale_u: 1.5,
                scale_v: 1.5,
                rotation_rad: 0.611,
                mask_width: 2,
                mask_height: 2,
                mask: vec![255, 0, 0, 128],
            },
        ];
        let data = build_terrain_pbr_data(&map, &vfs).expect("pbr");
        assert_eq!(data.layer_count, 2);
        assert!((data.world_w - 32.0).abs() < 0.01);
        assert!((data.layer_params[0].x - 0.8 / 11.0).abs() < 1e-5);
        assert!((data.layer_params[0].y - 0.593_f32.cos()).abs() < 1e-5);
        assert!((data.layer_params[0].z - 0.593_f32.sin()).abs() < 1e-5);
        assert_eq!(
            data.layer_params[0].w as u32,
            LAYER_FLAG_NRM | LAYER_FLAG_SPC
        );
        assert!((data.layer_params[1].x - 1.5 / 11.0).abs() < 1e-5);
        assert!((data.layer_scale_v[0].x - 0.8 / 11.0).abs() < 1e-5);
        assert!((data.layer_scale_v[0].y - 1.5 / 11.0).abs() < 1e-5);
        assert_eq!(data.weight_rgba[0], 255);
        assert_eq!(data.weight_rgba[3 * 4], 128);

        let slice = (TILE_TEXELS as usize) * (TILE_TEXELS as usize);
        assert_eq!(data.diffuse_rgba.len(), slice * 4 * 2);
        let nrm = &data.normal_rgba[..slice * 4];
        let mut sum_r = 0u64;
        let mut sum_b = 0u64;
        let mut varying = 0u32;
        for pixel in nrm.as_chunks::<4>().0 {
            sum_r += pixel[0] as u64;
            sum_b += pixel[2] as u64;
            if pixel[0] != 128 || pixel[1] != 128 {
                varying += 1;
            }
        }
        let mean_r = sum_r / slice as u64;
        let mean_b = sum_b / slice as u64;
        assert!(mean_b > 200, "Z lives in B, mean {mean_b}");
        assert!(
            (90..170).contains(&mean_r),
            "X lives in R, not alpha, mean {mean_r}"
        );
        assert!(varying > 1000, "normal has relief, {varying}");
        let spc_mean = data.specular_rgba[..slice * 4]
            .as_chunks::<4>().0.iter()
            .map(|pixel| pixel[0] as u64)
            .sum::<u64>()
            / slice as u64;
        assert!(
            (30..140).contains(&spc_mean),
            "spec is a wet mask, mean {spc_mean}"
        );
    }

    #[test]
    fn langres_retail_terrain_texture_normal_and_overlay_parity() {
        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres")
            .expect("load langres");

        // 1. Every Langres terrain layer resolves real _dif, _nrm, and _spc textures (zero fallbacks).
        assert_eq!(
            map.terrain_layers.len(),
            9,
            "Langres has 9 TIPA terrain layers"
        );
        for (i, layer) in map.terrain_layers.iter().enumerate() {
            let siblings = terrain_material_siblings(&vfs, &layer.name, TILE_ROOTS);
            let dif_paths = tile_paths(&layer.name, "_dif", &siblings, TILE_ROOTS);
            assert!(
                dif_paths.iter().all(|p| !p.ends_with(".terrainmaterial")),
                "tile_paths must never include .terrainmaterial text files"
            );
            assert!(
                first_decoded(&vfs, &dif_paths).is_some(),
                "Langres layer[{i}] '{}' missing diffuse texture",
                layer.name
            );
            let nrm = first_decoded(
                &vfs,
                &tile_paths(&layer.name, "_nrm", &siblings, TILE_ROOTS),
            )
            .unwrap_or_else(|| {
                panic!("Langres layer[{i}] '{}' missing normal texture", layer.name)
            });
            let unpacked = unpack_terrain_normal(nrm.format, &nrm.rgba);
            let n = (unpacked.len() / 4).max(1) as f64;
            let z_mean: f64 = unpacked
                .as_chunks::<4>().0.iter()
                .map(|px| (px[2] as f64 / 255.0) * 2.0 - 1.0)
                .sum::<f64>()
                / n;
            assert!(
                z_mean > 0.25,
                "Langres layer[{i}] '{}' normal average Z too low: {z_mean:.3}",
                layer.name
            );
            assert!(
                first_decoded(
                    &vfs,
                    &tile_paths(&layer.name, "_spc", &siblings, TILE_ROOTS)
                )
                .is_some(),
                "Langres layer[{i}] '{}' missing specular texture",
                layer.name
            );
        }

        // 2. GPU terrain material uploads sRGB diffuse + linear normal/spec/weights with full mip chains.
        let pbr = build_terrain_pbr_data(&map, &vfs).expect("Langres PBR terrain data");
        assert_eq!(pbr.layer_count, 9);
        for (i, params) in pbr.layer_params.iter().enumerate().take(9) {
            let flags = params.w as u32;
            assert!(
                flags & LAYER_FLAG_NRM != 0 && flags & LAYER_FLAG_SPC != 0,
                "Langres layer[{i}] missing NRM/SPC flag bits: {flags:#x}"
            );
        }
        let mut images = Assets::<Image>::default();
        let mat = create_terrain_pbr_material(pbr, &mut images);
        let dif_img = images.get(&mat.extension.dif).expect("dif array");
        let nrm_img = images.get(&mat.extension.nrm).expect("nrm array");
        let spc_img = images.get(&mat.extension.spc).expect("spc array");
        let wgt_img = images.get(&mat.extension.weights).expect("weights array");
        assert_eq!(
            dif_img.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(nrm_img.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(spc_img.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(wgt_img.texture_descriptor.format, TextureFormat::Rgba8Unorm);
        assert_eq!(
            dif_img.texture_descriptor.mip_level_count, 11,
            "1024 -> 1 is 11 mips"
        );
        assert_eq!(
            nrm_img.texture_descriptor.mip_level_count, 11,
            "1024 -> 1 is 11 mips"
        );
        assert_eq!(
            spc_img.texture_descriptor.mip_level_count, 11,
            "1024 -> 1 is 11 mips"
        );
        assert!(COH2_TERRAIN_WESL.contains("textureSampleGrad"));
        assert!(COH2_TERRAIN_WESL.contains("unpack_rotated_ts_normal"));
        assert!(COH2_TERRAIN_WESL.contains("let base_w = max(0.0, 1.0 - overlay_sum);"));

        // 3. DirectX `-Y` orientation verified geometrically on convex dirt pile & concave crater.
        let mound_bytes = vfs
            .read("data/art/scenarios/textures/splats/dirt/dirt_pile_01_nrm.rgt")
            .expect("dirt_pile_01_nrm");
        let mound = RgtTexture::parse(&mound_bytes).expect("parse mound nrm");
        let mound_rgba = mound.decode_rgba8();
        let (mw, mh) = (mound.width as usize, mound.height as usize);
        let mean_g = |y0: usize, y1: usize| -> f64 {
            let (mut s, mut c) = (0.0f64, 0u64);
            for y in y0..y1 {
                for x in mw / 4..3 * mw / 4 {
                    s += mound_rgba[(y * mw + x) * 4 + 1] as f64 - 128.0;
                    c += 1;
                }
            }
            s / c as f64
        };
        assert!(
            mean_g(mh / 6, mh / 2) < -2.0 && mean_g(mh / 2, 5 * mh / 6) > 0.5,
            "convex dirt_pile_01 top has G<128 and bottom has G>128 (DirectX -Y)"
        );

        // 4. Every Langres road spline batch and ground decal batch resolves real diffuse, normal, and roughness.
        let overlays = load_terrain_overlays(&map, &vfs);
        assert!(!overlays.ribbons.is_empty());
        assert!(!overlays.decals.is_empty());
        for batch in overlays.ribbons.iter().chain(overlays.decals.iter()) {
            assert!(
                batch.diffuse_width >= 32 && batch.diffuse_height >= 32,
                "overlay '{}' fell back to blank diffuse",
                batch.texture_stem
            );
            assert!(
                batch.normal_width >= 32 && batch.normal_height >= 32,
                "overlay '{}' missing normal map",
                batch.texture_stem
            );
            assert!(
                batch.metallic_roughness_width >= 32,
                "overlay '{}' missing roughness map from _spc",
                batch.texture_stem
            );
            let n = (batch.normal_rgba.len() / 4).max(1) as f64;
            let z_mean: f64 = batch
                .normal_rgba
                .as_chunks::<4>().0.iter()
                .map(|px| (px[2] as f64 / 255.0) * 2.0 - 1.0)
                .sum::<f64>()
                / n;
            assert!(
                z_mean > 0.25,
                "overlay '{}' normal average Z too low: {z_mean:.3}",
                batch.texture_stem
            );
        }
        // Verify BGRA D3DCOLOR tint unpack on Langres mud tracks: raw [140, 180, 210] => warm Tan (R > B).
        let mud = overlays
            .decals
            .iter()
            .find(|b| b.texture_stem.contains("mud/mud_track_01"))
            .expect("Langres mud_track_01 batch");
        assert!(
            mud.colors.iter().any(|c| c[0] > 0.80 && c[2] < 0.60),
            "Langres mud_track_01 BGRA Tan tint must unpack to warm R>B, not blue"
        );
    }

    #[test]
    fn langres_terrain_vertex_relief_has_slope_and_concavity() {
        use bevy::mesh::VertexAttributeValues;

        // The custom shader used to throw vertex shade away. These strings are
        // the wiring that puts concavity on the splat; tile normals stay at
        // their authored strength (no horizontal gain).
        assert!(COH2_TERRAIN_WESL.contains("VERTEX_COLORS"));
        assert!(COH2_TERRAIN_WESL.contains("albedo = albedo * relief"));
        assert!(COH2_TERRAIN_WESL.contains("geo.x * 1.65"));
        assert!(!COH2_TERRAIN_WESL.contains("* 2.15"));

        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return;
        }
        let vfs = Vfs::mount(dir, "english").expect("mount CoH2 VFS");
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres")
            .expect("load langres");
        let mesh = build_terrain_mesh(&map, true);
        let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(v)) => v.as_slice(),
            other => panic!("positions: {other:?}"),
        };
        let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(v)) => v.as_slice(),
            other => panic!("normals: {other:?}"),
        };
        let colors = match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(v)) => v.as_slice(),
            other => panic!("colors: {other:?}"),
        };
        assert_eq!(positions.len(), normals.len());
        assert_eq!(positions.len(), colors.len());
        assert!(positions.len() > 1000, "terrain mesh collapsed");

        let mut ny_min = f32::MAX;
        let mut ny_max = f32::MIN;
        let mut col_min = f32::MAX;
        let mut col_max = f32::MIN;
        let mut best_concave = 0.0_f32;
        let mut concave_shade = 1.0_f32;
        let mut flat_shade = 0.0_f32;
        for (i, p) in positions.iter().enumerate() {
            let y = map.heightfield.sample_world(p[0], p[2]);
            assert!(
                (p[1] - y).abs() < 1e-3,
                "vertex {i} moved off the heightfield: mesh {} vs sample {y}",
                p[1]
            );
            let n = normals[i];
            assert!(
                n[0].is_finite() && n[1].is_finite() && n[2].is_finite(),
                "NaN normal at {i}"
            );
            assert!(n[1] > 0.05, "flipped or sheer normal {n:?} at {i}");
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-3, "normal length {len} at {i}");
            ny_min = ny_min.min(n[1]);
            ny_max = ny_max.max(n[1]);
            let c = colors[i];
            assert!(c[0].is_finite() && c[1].is_finite() && c[2].is_finite());
            col_min = col_min.min(c[0]);
            col_max = col_max.max(c[0]);
            if i % 48 == 0 {
                let (rn, shade) = terrain_visual_relief(&map, p[0], p[2]);
                assert!(
                    (rn.x - n[0]).abs() < 1e-4
                        && (rn.y - n[1]).abs() < 1e-4
                        && (rn.z - n[2]).abs() < 1e-4,
                    "mesh normal drifted from terrain_visual_relief"
                );
                assert!(shade.is_finite());
                let r = 8.0;
                let around = (map.heightfield.sample_world(p[0] - r, p[2])
                    + map.heightfield.sample_world(p[0] + r, p[2])
                    + map.heightfield.sample_world(p[0], p[2] - r)
                    + map.heightfield.sample_world(p[0], p[2] + r))
                    * 0.25;
                let concave = around - y;
                if concave > best_concave {
                    best_concave = concave;
                    concave_shade = shade;
                }
                if rn.y > 0.99 && concave < 0.02 {
                    flat_shade = flat_shade.max(shade);
                }
            }
        }
        assert!(
            ny_max - ny_min > 0.12,
            "Langres normals still read flat: ny {ny_min:.3}..{ny_max:.3}"
        );
        assert!(
            ny_min < 0.97 && ny_max > 0.985,
            "expected flats near +Y and real banks below, ny {ny_min:.3}..{ny_max:.3}"
        );
        assert!(
            col_max - col_min > 0.08 && col_min < 0.90 && col_max > 0.97,
            "vertex shade has no relief: {col_min:.3}..{col_max:.3}"
        );
        assert!(
            best_concave > 0.12,
            "Langres sample found no ditch or crater, max concavity {best_concave:.3} m"
        );
        assert!(
            concave_shade < flat_shade - 0.02,
            "concave shade {concave_shade:.3} is not darker than flat {flat_shade:.3}"
        );
    }

    pub(super) fn installed_vfs() -> Option<Vfs> {
        let dir =
            std::path::Path::new("/mnt/games/SteamLibrary/steamapps/common/Company of Heroes 2");
        if !dir.join("RelicCoH2.module").is_file() {
            return None;
        }
        Some(Vfs::mount(dir, "english").expect("mount CoH2 VFS"))
    }

    /// Height of the rendered surface at `(x, z)`: the triangle of the mesh
    /// quad that contains it, with the `[a, c, b, c, d, b]` winding used by
    /// `build_terrain_mesh` (diagonal from `c` to `b`).
    fn mesh_surface_height(
        positions: &[[f32; 3]],
        verts_x: usize,
        verts_z: usize,
        x: f32,
        z: f32,
    ) -> f32 {
        let x0 = positions[0][0];
        let z0 = positions[0][2];
        let dx = positions[1][0] - x0;
        let dz = positions[verts_x][2] - z0;
        let fx = ((x - x0) / dx).clamp(0.0, (verts_x - 1) as f32 - 1e-4);
        let fz = ((z - z0) / dz).clamp(0.0, (verts_z - 1) as f32 - 1e-4);
        let (ix, iz) = (fx.floor() as usize, fz.floor() as usize);
        let (tx, tz) = (fx - ix as f32, fz - iz as f32);
        let a = positions[iz * verts_x + ix][1];
        let b = positions[iz * verts_x + ix + 1][1];
        let c = positions[(iz + 1) * verts_x + ix][1];
        let d = positions[(iz + 1) * verts_x + ix + 1][1];
        if tx + tz <= 1.0 {
            a + (b - a) * tx + (c - a) * tz
        } else {
            d + (c - d) * (1.0 - tx) + (b - d) * (1.0 - tz)
        }
    }

    fn percentile(v: &mut [f32], q: f32) -> f32 {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[((v.len() - 1) as f32 * q).round() as usize]
    }

    /// Placed `.sgb` props, walls and houses store their authored world `y`.
    /// The rendered terrain surface must pass through them: one vertex per
    /// `HFLD` sample over the whole heightfield, true (ungained) normals.
    #[test]
    fn langres_mesh_follows_hfld_and_authored_prop_heights() {
        use bevy::mesh::VertexAttributeValues;
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres")
            .expect("load langres");
        let hf = &map.heightfield;
        assert_eq!((hf.width, hf.height), (545, 545));
        assert_eq!(map.info.playable_width, 352.0);

        let mesh = build_terrain_mesh(&map, true);
        let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(v)) => v.clone(),
            other => panic!("positions: {other:?}"),
        };
        let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(v)) => v.clone(),
            other => panic!("normals: {other:?}"),
        };
        // Full 544 m heightfield, not just the 352 m playable rect.
        assert_eq!(positions.len(), 545 * 545, "one vertex per HFLD sample");
        assert!((positions[0][0] + 272.0).abs() < 1e-3 && (positions[0][2] + 272.0).abs() < 1e-3);
        let last = positions[positions.len() - 1];
        assert!((last[0] - 272.0).abs() < 1e-3 && (last[2] - 272.0).abs() < 1e-3);
        for (i, p) in positions.iter().enumerate() {
            assert_eq!(p[1], hf.heights[i], "vertex {i} is not the raw HFLD sample");
        }
        // Normals are the geometric heightfield normal (no visual slope gain).
        for i in (0..positions.len()).step_by(97) {
            let (x, z) = (positions[i][0], positions[i][2]);
            let hl = hf.sample_world(x - 1.0, z);
            let hr = hf.sample_world(x + 1.0, z);
            let hd = hf.sample_world(x, z - 1.0);
            let hu = hf.sample_world(x, z + 1.0);
            let geo = Vec3::new((hl - hr) * 0.5, 1.0, (hd - hu) * 0.5).normalize();
            let n = Vec3::from(normals[i]);
            assert!(
                n.dot(geo) > 0.9999,
                "normal {n:?} departs from geometry {geo:?} at {i}"
            );
        }

        let mut errs = prop_surface_errors(&map, &positions, 545, 545);
        assert!(errs.len() > 1400, "Langres has ~1,513 placed entities");
        let within_mm = errs.iter().filter(|e| **e < 0.001).count() as f32 / errs.len() as f32;
        let median = percentile(&mut errs, 0.5);
        let p90 = percentile(&mut errs, 0.9);
        println!(
            "Langres |entity.y - rendered surface| median {median:.5} p90 {p90:.5}, {:.1}% within 1 mm",
            within_mm * 100.0
        );
        // The rest sit on roofs, rubble or bridges by design.
        assert!(
            within_mm > 0.93,
            "only {:.1}% of props on the surface",
            within_mm * 100.0
        );
        assert!(median < 0.0005, "median prop error {median:.5} m");
        assert!(p90 < 0.002, "p90 prop error {p90:.5} m");
    }

    /// `|entity.y - rendered surface|` for every placed entity.
    fn prop_surface_errors(
        map: &ScenarioMap,
        positions: &[[f32; 3]],
        verts_x: usize,
        verts_z: usize,
    ) -> Vec<f32> {
        map.placed_entities
            .iter()
            .map(|e| {
                let surface = mesh_surface_height(positions, verts_x, verts_z, e.pos[0], e.pos[2]);
                (e.pos[1] - surface).abs()
            })
            .collect()
    }

    /// The same parity on hilly maps, including non-square heightfields and a
    /// 512 m map the old 256-segment mesh sampled every 2 m.
    #[test]
    fn hilly_maps_mesh_follows_authored_prop_heights() {
        use bevy::mesh::VertexAttributeValues;
        let Some(vfs) = installed_vfs() else {
            return;
        };
        for query in [
            "6p_hill_331/6p_hill_331",
            "2p_minsk_pocket_frontline/2p_minsk_pocket_frontline",
            "2p_faymonville_approach/2p_faymonville_approach",
            "vilshanka/vilshanka",
        ] {
            let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, query).expect("load map");
            let hf = &map.heightfield;
            let mesh = build_terrain_mesh(&map, true);
            let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
                Some(VertexAttributeValues::Float32x3(v)) => v.clone(),
                other => panic!("positions: {other:?}"),
            };
            assert_eq!(
                positions.len(),
                hf.width * hf.height,
                "{query}: one vertex per sample"
            );
            let mut errs = prop_surface_errors(&map, &positions, hf.width, hf.height);
            let within_mm = errs.iter().filter(|e| **e < 0.001).count() as f32 / errs.len() as f32;
            let median = percentile(&mut errs, 0.5);
            let p75 = percentile(&mut errs, 0.75);
            println!(
                "{query}: |entity.y - surface| median {median:.5} p75 {p75:.5}, {:.1}% of {} within 1 mm",
                within_mm * 100.0,
                errs.len()
            );
            assert!(median < 0.0005, "{query}: median {median:.5}");
            assert!(p75 < 0.001, "{query}: p75 {p75:.5}");
            assert!(
                within_mm > 0.80,
                "{query}: {:.1}% within 1 mm",
                within_mm * 100.0
            );
        }
    }

    /// Splat weights cover the full heightfield in `(x, z)` order: Langres
    /// road and field splines land on the dirt and hay layers painted under
    /// them, sampled exactly as the shader does (`world / world_w + 0.5`).
    #[test]
    fn langres_splat_weights_line_up_with_roads_and_fields() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres")
            .expect("load langres");
        let pbr = build_terrain_pbr_data(&map, &vfs).expect("pbr");
        assert_eq!(
            (pbr.world_w, pbr.world_h),
            (544.0, 544.0),
            "weights span HFLD, not 352 m"
        );
        let (w, h) = (pbr.weight_width as usize, pbr.weight_height as usize);
        let weight = |layer: usize, x: f32, z: f32| -> f32 {
            let (slice, channel) = weight_slot(layer).unwrap();
            let u = (x / pbr.world_w + 0.5).clamp(0.0, 1.0);
            let v = (z / pbr.world_h + 0.5).clamp(0.0, 1.0);
            let px = ((u * (w - 1) as f32).round() as usize).min(w - 1);
            let py = ((v * (h - 1) as f32).round() as usize).min(h - 1);
            pbr.weight_rgba[(slice * h * w + py * w + px) * 4 + channel] as f32 / 255.0
        };
        let mean_on = |layer: usize, stem: &str| -> f32 {
            let pts: Vec<_> = map
                .terrain_splines
                .iter()
                .filter(|s| s.texture_stem == stem)
                .flat_map(|s| s.points.iter())
                .collect();
            assert!(!pts.is_empty(), "no {stem} spline");
            pts.iter().map(|p| weight(layer, p.x, p.z)).sum::<f32>() / pts.len() as f32
        };
        let mut baseline = [0.0f32; 9];
        let mut n = 0.0;
        for zi in 0..60 {
            for xi in 0..60 {
                let x = -170.0 + xi as f32 * 340.0 / 59.0;
                let z = -170.0 + zi as f32 * 340.0 / 59.0;
                for (layer, b) in baseline.iter_mut().enumerate().skip(1) {
                    *b += weight(layer, x, z);
                }
                n += 1.0;
            }
        }
        for b in &mut baseline {
            *b /= n;
        }
        // Layer 3 trampled_hay_field_01 under the harvest field splines.
        let hay = mean_on(3, "field\\farm_harvest");
        assert!(
            hay > baseline[3] * 6.0,
            "hay {hay:.3} vs baseline {:.3}",
            baseline[3]
        );
        // Layer 1 holland_dirt under the sandy road.
        let dirt = mean_on(1, "nm_road_dirt\\road_sandy_spline_03");
        assert!(
            dirt > baseline[1] * 3.0,
            "road dirt {dirt:.3} vs baseline {:.3}",
            baseline[1]
        );
        // Layer 5 grass_patches_on_dirt_03 under the muck tracks.
        let muck = mean_on(5, "nm_tracks\\muck_tracks_spline");
        assert!(
            muck > baseline[5] * 3.0,
            "muck {muck:.3} vs baseline {:.3}",
            baseline[5]
        );
        // A Z-flipped lookup loses the road (the orientation is not symmetric).
        let flipped: f32 = {
            let pts: Vec<_> = map
                .terrain_splines
                .iter()
                .filter(|s| s.texture_stem == "nm_road_dirt\\road_sandy_spline_03")
                .flat_map(|s| s.points.iter())
                .collect();
            pts.iter().map(|p| weight(1, p.x, -p.z)).sum::<f32>() / pts.len() as f32
        };
        assert!(
            dirt > flipped * 2.5,
            "road dirt {dirt:.3} vs Z-flipped {flipped:.3}"
        );
    }

    /// The shader lives in coh2_terrain.wesl and adds close-up micro-relief and grain
    /// from a rotated 3.71x sample of the dominant layer, faded out with distance, plus
    /// cavity specular occlusion. The matte guarantees above still hold.
    #[test]
    fn terrain_shader_adds_faded_close_up_detail() {
        let w = COH2_TERRAIN_WESL;
        assert!(
            w.starts_with("// CoH2 multi-layer terrain"),
            "file, not a stale copy"
        );
        assert!(w.contains("const DETAIL_SCALE: f32 = 3.71;"));
        let (c, s) = (37f32.to_radians().cos(), 37f32.to_radians().sin());
        assert!(w.contains(&format!("const DETAIL_COS: f32 = {c:.5};")));
        assert!(w.contains(&format!("const DETAIL_SIN: f32 = {s:.5};")));
        assert!(w.contains("1.0 - smoothstep(1.0 / 160.0, 1.0 / 40.0, fp)"));
        assert!(w.contains("textureSampleGrad(nrm_array, nrm_sampler, d_uv, li, d_dx, d_dy)"));
        assert!(
            w.contains("textureNumLevels(dif_array) - 1u"),
            "average from the 1x1 mip"
        );
        assert!(w.contains("clamp(luma(d_dif) / max(luma(avg), 1e-3), 0.7, 1.35)"));
        assert!(
            w.contains("reflectance * mix(0.55, 1.0,"),
            "cavity specular occlusion"
        );
        // Detail goes in before the final normal and roughness, after the weighted blend.
        let detail = w.find("let d_uv").unwrap();
        assert!(detail > w.find("albedo = sum.albedo / total_w").unwrap());
        assert!(detail < w.find("albedo = albedo * relief").unwrap());
        assert!(detail < w.find("pbr_input.N = apply_tangent_normal").unwrap());
        // CPU mirror of detail_fade: full detail while a detail tile spans >= 160 px,
        // none once it spans <= 40 px.
        let fade = |fp: f32| {
            let t = ((fp - 1.0 / 160.0) / (1.0 / 40.0 - 1.0 / 160.0)).clamp(0.0, 1.0);
            1.0 - t * t * (3.0 - 2.0 * t)
        };
        assert_eq!(fade(1.0 / 400.0), 1.0);
        assert_eq!(fade(1.0 / 20.0), 0.0);
        assert!((0.0..1.0).contains(&fade(1.0 / 80.0)));
    }

    /// Load-time cost of the 1024² arrays on Langres (decode, upscale, three mip
    /// chains). Run with `cargo test --release -- --ignored terrain_pbr_load_time
    /// --nocapture`.
    #[test]
    #[ignore = "timing; run in release"]
    fn terrain_pbr_load_time() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres")
            .expect("load langres");
        let t0 = std::time::Instant::now();
        let pbr = build_terrain_pbr_data(&map, &vfs).expect("pbr");
        let t1 = std::time::Instant::now();
        let layers = pbr.layer_count;
        let mut images = Assets::<Image>::default();
        let _material = create_terrain_pbr_material(pbr, &mut images);
        let t2 = std::time::Instant::now();
        let gpu_bytes: usize = images.iter().map(|(_, img)| crate::engine_helpers::pixels(img).len()).sum();
        println!(
            "langres {layers} layers: tiles {:.0} ms, arrays+mips {:.0} ms, {:.0} MiB upload",
            (t1 - t0).as_secs_f64() * 1e3,
            (t2 - t1).as_secs_f64() * 1e3,
            gpu_bytes as f64 / (1024.0 * 1024.0)
        );
    }

    /// Every terrain array slice is 1024², so a Langres-size layer count goes to the
    /// GPU as three 1024² arrays with 11 mips and anisotropic 16 sampling.
    #[test]
    fn terrain_arrays_are_1024_with_full_mips_and_aniso_16() {
        assert_eq!(TILE_TEXELS, 1024);
        let layers = 3u32;
        let slice = (TILE_TEXELS * TILE_TEXELS * 4) as usize;
        let data: Vec<u8> = (0..slice * layers as usize)
            .map(|i| (i * 31 % 251) as u8)
            .collect();
        let img = array_image(
            TILE_TEXELS,
            TILE_TEXELS,
            layers,
            data,
            TextureFormat::Rgba8Unorm,
            true,
            Some(TerrainMipKind::Linear),
        );
        assert!(crate::texture_upload::is_for_the_card_alone(&img), "no copy stays in memory");
        assert_eq!(img.texture_descriptor.size.width, 1024);
        assert_eq!(img.texture_descriptor.size.height, 1024);
        assert_eq!(img.texture_descriptor.size.depth_or_array_layers, layers);
        assert_eq!(img.texture_descriptor.mip_level_count, 11, "1024 -> 1");
        let per_slice: usize = (0..11).map(|m| (1024usize >> m).pow(2) * 4).sum();
        assert_eq!(
            crate::engine_helpers::pixels(&img).len(),
            per_slice * layers as usize,
            "LayerMajor chains"
        );
        let ImageSampler::Descriptor(desc) = &img.sampler else {
            panic!("explicit sampler");
        };
        assert_eq!(desc.anisotropy_clamp, 16);
        assert!(matches!(desc.mipmap_filter, ImageFilterMode::Linear));
        // The parallel build keeps slices in order: slice 1's mip0 follows slice 0's chain.
        let mut expected = [0u8; 16];
        for (k, b) in expected.iter_mut().enumerate() {
            *b = ((slice + k) * 31 % 251) as u8;
        }
        assert_eq!(&crate::engine_helpers::pixels(&img)[per_slice..per_slice + 16], &expected[..]);
    }

    /// A native 1024² tile is copied bit for bit; smaller ones are upscaled.
    #[test]
    fn native_size_tiles_pass_through_untouched() {
        let n = TILE_TEXELS as usize;
        let src: Vec<u8> = (0..n * n * 4).map(|i| (i * 7 % 253) as u8).collect();
        assert_eq!(resize_rgba(&src, n, n, TILE_TEXELS, TILE_TEXELS, true), src);
        let small = vec![90u8; 512 * 512 * 4];
        let up = resize_rgba(&small, 512, 512, TILE_TEXELS, TILE_TEXELS, true);
        assert_eq!(up.len(), n * n * 4);
        assert!(
            up.iter().all(|&v| v == 90),
            "flat stays flat (weights sum to 1)"
        );
    }

    /// Catmull-Rom keeps a sharp step sharper than bilinear does, stays seamless
    /// across the wrap edge, and leaves the source texels' values in place.
    #[test]
    fn bicubic_upscale_is_sharper_than_bilinear_and_tiles() {
        let (sw, dw) = (16usize, 64u32);
        // Vertical step: left half dark, right half bright.
        let mut src = vec![0u8; sw * sw * 4];
        for y in 0..sw {
            for x in 0..sw {
                let v = if x < sw / 2 { 40 } else { 200 };
                src[(y * sw + x) * 4..(y * sw + x) * 4 + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let cubic = resize_rgba(&src, sw, sw, dw, dw, true);
        let row = |img: &[u8], x: usize| img[(5 * dw as usize + x) * 4] as f32;
        // Steepest gradient across the step at x = 32 in the 64-wide image.
        let slope = |f: &dyn Fn(usize) -> f32| {
            (28..36)
                .map(|x| (f(x + 1) - f(x)).abs())
                .fold(0.0f32, f32::max)
        };
        let mut bilinear = vec![0u8; (dw * dw * 4) as usize];
        for y in 0..dw as usize {
            let fy = (y as f32 + 0.5) / dw as f32 * sw as f32 - 0.5;
            for x in 0..dw as usize {
                let fx = (x as f32 + 0.5) / dw as f32 * sw as f32 - 0.5;
                let p = bilinear_rgba(&src, sw, sw, fx, fy, true);
                bilinear[(y * dw as usize + x) * 4..(y * dw as usize + x) * 4 + 4]
                    .copy_from_slice(&p);
            }
        }
        let s_cubic = slope(&|x| row(&cubic, x));
        let s_lin = slope(&|x| row(&bilinear, x));
        assert!(
            s_cubic > s_lin * 1.15,
            "cubic {s_cubic} vs bilinear {s_lin}"
        );
        // Overshoot is bounded (Catmull-Rom rings a little, never wildly).
        let (lo, hi) = cubic
            .as_chunks::<4>().0.iter()
            .fold((255u8, 0u8), |(lo, hi), p| (lo.min(p[0]), hi.max(p[0])));
        assert!(lo >= 25 && hi <= 215, "overshoot {lo}..{hi}");
        // Wrap: the far-right column blends toward the dark left edge, just as the
        // far-left column blends toward the bright right edge.
        let left = row(&cubic, 0);
        let right = row(&cubic, dw as usize - 1);
        assert!(
            left > 40.0 && right < 200.0,
            "seamless wrap {left} / {right}"
        );
        assert!(
            ((left - 40.0) - (200.0 - right)).abs() < 2.0,
            "symmetric wrap"
        );
    }

    /// Retail Langres `_spc` maps are Blinn-Phong specular intensity. The
    /// terrain must come out matte (no wet-plastic sparkle), finite, and the
    /// WGSL must match these CPU mirrors.
    #[test]
    fn langres_terrain_shading_stays_matte() {
        assert!(COH2_TERRAIN_WESL.contains("let s = spc_luma(spc);"));
        assert!(COH2_TERRAIN_WESL.contains("clamp(0.97 - s * (0.20 + 0.18 * s), 0.68, 0.97)"));
        assert!(COH2_TERRAIN_WESL.contains("clamp(0.30 + spc_luma(spc) * 0.55, 0.30, 0.60)"));
        assert!(COH2_TERRAIN_WESL.contains("toksvig_roughness(rough, normal_len)"));
        assert!(COH2_TERRAIN_WESL.contains("pbr_input.material.reflectance = vec3<f32>(reflectance)"));
        assert!(
            !COH2_TERRAIN_WESL.contains("mix(1.0, 0.78, slope)"),
            "no slope gloss"
        );
        assert!(
            !COH2_TERRAIN_WESL.contains("* 1.08 +"),
            "no linear-space contrast pivot"
        );

        // Toksvig: a full-length normal keeps roughness; a short one widens it.
        assert_eq!(toksvig_roughness(0.9, 1.0), 0.9);
        assert!(toksvig_roughness(0.7, 0.6) > 0.85);
        assert!(toksvig_roughness(0.7, 0.9) > 0.7);

        let Some(vfs) = installed_vfs() else {
            return;
        };
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres")
            .expect("load langres");
        let pbr = build_terrain_pbr_data(&map, &vfs).expect("pbr");
        let slice = (TILE_TEXELS * TILE_TEXELS * 4) as usize;
        for layer in 0..pbr.layer_count as usize {
            let flags = pbr.layer_params[layer].w as u32;
            assert_eq!(flags & LAYER_FLAG_GLS, 0, "Langres has no _gls maps");
            let spc = &pbr.specular_rgba[layer * slice..(layer + 1) * slice];
            let mut rough: Vec<f32> = Vec::with_capacity(spc.len() / 4);
            let mut f0_max = 0.0f32;
            for px in spc.as_chunks::<4>().0 {
                let l = luma(px[0] as f32, px[1] as f32, px[2] as f32) / 255.0;
                let r = matte_roughness_from_spc_luma(l);
                let refl = reflectance_from_spc_luma(l);
                assert!(r.is_finite() && refl.is_finite());
                rough.push(r);
                f0_max = f0_max.max(0.16 * refl * refl);
            }
            let p5 = percentile(&mut rough, 0.05);
            let p50 = percentile(&mut rough, 0.5);
            assert!(p5 >= 0.80, "layer {layer} p5 roughness {p5:.3} is glossy");
            assert!(
                (0.86..=0.96).contains(&p50),
                "layer {layer} median roughness {p50:.3}"
            );
            assert!(
                rough[0] >= 0.68,
                "layer {layer} min roughness {:.3}",
                rough[0]
            );
            assert!(
                f0_max <= 0.0577,
                "layer {layer} F0 {f0_max:.4} above wet soil"
            );
        }

        // Normal mips keep their averaged length (Toksvig) instead of
        // renormalizing, so the shader sees bump variance at a distance.
        // Layer 2 is dirt_rocky_01 (median tilt 18 degrees).
        let nrm0 = &pbr.normal_rgba[2 * slice..3 * slice];
        assert!(
            nrm0.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
            "mip 0 is unit length"
        );
        let (chain, levels) =
            build_terrain_mip_chain(nrm0, TILE_TEXELS, TILE_TEXELS, TerrainMipKind::Normal);
        assert_eq!(levels, 11);
        let mut offset = slice;
        let mut size = TILE_TEXELS as usize / 2;
        let mut prev_mean = 255.0f32;
        for _ in 1..levels {
            let bytes = size * size * 4;
            let level = &chain[offset..offset + bytes];
            let mean_a =
                level.as_chunks::<4>().0.iter().map(|px| px[3] as f32).sum::<f32>() / (size * size) as f32;
            assert!(
                mean_a <= prev_mean + 0.5,
                "normal length grew down the chain"
            );
            prev_mean = mean_a;
            offset += bytes;
            size = (size / 2).max(1);
        }
        println!(
            "dirt_rocky_01 1x1 normal mip length {:.3}",
            prev_mean / 255.0
        );
        assert!(
            prev_mean < 245.0,
            "rocky normals average out at a distance, alpha {prev_mean}"
        );
    }

    #[test]
    fn mesh_skirt_shade_and_stride() {
        assert_eq!(out_of_bounds_shade(0.0, 0.0, 352.0, 352.0), 1.0);
        assert_eq!(out_of_bounds_shade(176.0, -176.0, 352.0, 352.0), 1.0);
        assert!((out_of_bounds_shade(250.0, 0.0, 352.0, 352.0) - OUT_OF_BOUNDS_SHADE).abs() < 1e-6);
        let mid = out_of_bounds_shade(179.0, 0.0, 352.0, 352.0);
        assert!(mid < 1.0 && mid > OUT_OF_BOUNDS_SHADE);
        assert_eq!(terrain_mesh_stride(545, 545), 1);
        assert_eq!(terrain_mesh_stride(801, 801), 1);
        let s = terrain_mesh_stride(2049, 2049);
        assert!(s >= 2);
        let idx = terrain_grid_indices(2049, s);
        assert_eq!(*idx.last().unwrap(), 2048);
        assert!(idx.len() * idx.len() <= MAX_TERRAIN_MESH_VERTS + 2 * idx.len());

        // The synthetic ramp gets one vertex per sample over the full grid.
        let map = ramp_map();
        let mesh = build_terrain_mesh(&map, true);
        assert_eq!(mesh.count_vertices(), 33 * 3);
    }

    fn grid_map(
        vfs_base: &str,
        width: usize,
        height: usize,
        playable_w: f32,
        playable_h: f32,
        heights: Vec<f32>,
    ) -> ScenarioMap {
        let min_height = heights.iter().copied().fold(f32::INFINITY, f32::min);
        let max_height = heights.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        ScenarioMap {
            vfs_base: vfs_base.into(),
            info: ScenarioInfo {
                scenario_name: vfs_base.into(),
                max_players: 2,
                playable_width: playable_w,
                playable_height: playable_h,
                points: Vec::new(),
            },
            heightfield: Heightfield {
                width,
                height,
                cell_size: 1.0,
                heights,
                min_height,
                max_height,
            },
            impass: None,
            territory: None,
            cover: CoverGrid {
                width: 1,
                height: 1,
                cells: vec![0],
                objects: Vec::new(),
            },
            placed_entities: Vec::new(),
            terrain_layers: Vec::new(),
            terrain_decals: Vec::new(),
            terrain_splines: Vec::new(),
        }
    }

    #[test]
    fn slope_normals_follow_the_heightfield_gradient() {
        use bevy::mesh::VertexAttributeValues;
        let map = ramp_map();
        let (n, _) = terrain_visual_relief(&map, 0.0, 0.0);
        let expect = Vec3::new(-1.0, 1.0, 0.0).normalize();
        assert!(
            n.dot(expect) > 0.999,
            "45° ramp normal {n:?} left the heightfield gradient {expect:?}"
        );
        assert!(
            n.y < 0.8 && n.y > 0.6,
            "sloped cell still reads flat, ny {}",
            n.y
        );
        assert!(n.x < -0.5, "normal should face down the ramp, {n:?}");

        let mesh = build_terrain_mesh(&map, true);
        let positions = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(v)) => v.as_slice(),
            other => panic!("positions: {other:?}"),
        };
        let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(v)) => v.as_slice(),
            other => panic!("normals: {other:?}"),
        };
        let mid = positions
            .iter()
            .position(|p| p[0].abs() < 0.6 && p[2].abs() < 0.6)
            .expect("vertex near the origin");
        let geo = Vec3::new(
            (map.heightfield
                .sample_world(positions[mid][0] - 1.0, positions[mid][2])
                - map
                    .heightfield
                    .sample_world(positions[mid][0] + 1.0, positions[mid][2]))
                * 0.5,
            1.0,
            0.0,
        )
        .normalize();
        let got = Vec3::from(normals[mid]);
        assert!(
            got.dot(geo) > 0.999,
            "stored normal {got:?} gained away from geometry {geo:?}"
        );
        assert!(got.y < 0.95, "mesh normal on the ramp is flat");
    }

    #[test]
    fn water_sheet_covers_the_dipped_basin_and_not_the_bank() {
        use bevy::mesh::VertexAttributeValues;
        use poz2_map::WaterMark;

        let width = 33usize;
        let height = 17usize;
        let mut heights = Vec::with_capacity(width * height);
        for z in 0..height {
            for x in 0..width {
                let wx = -16.0 + x as f32;
                let wz = -8.0 + z as f32;
                let h = if wx < -4.0 && wz.abs() < 6.0 {
                    4.0
                } else if wx > 4.0 && wz.abs() < 6.0 {
                    8.0
                } else {
                    14.0
                };
                heights.push(h);
            }
        }
        let map = grid_map("pond-two-basins", width, height, 32.0, 16.0, heights);
        map.set_water_marks(vec![
            WaterMark {
                x: -10.0,
                y: 5.0,
                z: 0.0,
            },
            WaterMark {
                x: 10.0,
                y: 9.5,
                z: 0.0,
            },
        ]);
        let sheets = build_water_sheets(&map);
        assert_eq!(sheets.len(), 2, "each basin gets its own plane");
        let mut dipped = false;
        let mut other = false;
        let mut on_bank = false;
        for sheet in &sheets {
            let y = sheet.positions[0][1];
            for p in &sheet.positions {
                assert!((p[1] - y).abs() < 1e-4, "sheet is a plane");
                assert!(
                    p[0].abs() <= 16.0 && p[2].abs() <= 8.0,
                    "outside the playable rect {p:?}"
                );
                if p[0] < -6.0 {
                    dipped = true;
                    assert!((y - 5.035).abs() < 0.02, "left pond height {y}");
                }
                if p[0] > 6.0 {
                    other = true;
                    assert!((y - 9.535).abs() < 0.02, "right pond height {y}");
                }
                if p[0].abs() < 1.0 {
                    on_bank = true;
                }
            }
            let mesh = water_sheet_mesh(WaterSheet {
                positions: sheet.positions.clone(),
                normals: sheet.normals.clone(),
                uvs: sheet.uvs.clone(),
                colors: sheet.colors.clone(),
                indices: sheet.indices.clone(),
            });
            let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
                Some(VertexAttributeValues::Float32x3(v)) => v.as_slice(),
                other => panic!("normals: {other:?}"),
            };
            assert!(
                normals
                    .iter()
                    .all(|n| (n[1] - 1.0).abs() < 1e-4 && n[0].abs() < 1e-4)
            );
        }
        assert!(dipped, "left dip has no water");
        assert!(other, "right dip has no water");
        assert!(!on_bank, "the ridge between the ponds was flooded");

        let dry_heights = vec![10.0; width * height];
        let dry = grid_map("pond-above-water", width, height, 32.0, 16.0, dry_heights);
        dry.set_water_marks(vec![WaterMark {
            x: 0.0,
            y: 9.0,
            z: 0.0,
        }]);
        assert!(
            build_water_sheets(&dry).is_empty(),
            "a mark above every cell must not spawn a sheet"
        );
    }

    #[test]
    fn installed_maps_spawn_water_only_where_h2oe_marks_dip() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let crossing = poz2_map::ScenarioMap::load_from_vfs(
            &vfs,
            "2p_crossing_in_the_woods/2p_crossing_in_the_woods.sgb",
        )
        .expect("crossing");
        let sheets = build_water_sheets(&crossing);
        assert!(!sheets.is_empty(), "Crossing's river has no water sheet");
        let mark = crossing.water_marks()[0];
        assert!(
            sheets
                .iter()
                .all(|sheet| (sheet.positions[0][1] - (mark.y + WATER_LIFT_M)).abs() < 1e-3),
            "Crossing sheet left the 19.7 m plane"
        );
        assert!(
            sheets.iter().any(|sheet| {
                sheet.positions.iter().any(|p| {
                    let dx = p[0] - mark.x;
                    let dz = p[2] - mark.z;
                    dx * dx + dz * dz < 36.0
                })
            }),
            "Crossing sheet does not cover the H2OE mark"
        );

        let fay = poz2_map::ScenarioMap::load_from_vfs(
            &vfs,
            "2p_faymonville_approach/2p_faymonville_approach.sgb",
        )
        .expect("faymonville");
        let sheets = build_water_sheets(&fay);
        let mut heights: Vec<f32> = sheets.iter().map(|sheet| sheet.positions[0][1]).collect();
        heights.sort_by(|a, b| a.partial_cmp(b).unwrap());
        assert!(
            heights.iter().any(|y| (*y - 15.035).abs() < 0.05),
            "Faymonville is missing the 15 m stream, sheets {heights:?}"
        );
        assert!(
            heights.iter().any(|y| (*y - 20.207).abs() < 0.05),
            "Faymonville is missing the 20 m pond, sheets {heights:?}"
        );

        for query in ["(2-4)_langres/langres.sgb", "6p_hill_331/6p_hill_331.sgb"] {
            let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, query).expect(query);
            assert!(
                build_water_sheets(&map).is_empty(),
                "{query} has no H2OE marks and must stay dry"
            );
        }
    }

    /// Wet 2 m water cells within `radius` metres of `(x, z)`.
    fn wet_cells_near(cells: &WaterCells, x: f32, z: f32, radius: f32) -> usize {
        let steps = (radius / WATER_CELL_M) as i32;
        let mut wet = 0;
        for dz in -steps..=steps {
            for dx in -steps..=steps {
                let (ox, oz) = (dx as f32 * WATER_CELL_M, dz as f32 * WATER_CELL_M);
                if ox * ox + oz * oz <= radius * radius && cells.plane_at(x + ox, z + oz).is_some() {
                    wet += 1;
                }
            }
        }
        wet
    }

    /// BUG-250 live: Whiteball Express's pond (one `H2OE` mark, plane 10.70 m) is
    /// held by a 10.725 m rim; the four west bases behind it lie flat at 10.00 m and
    /// must stay dry, on every ranked map, while real rivers and lakes keep their water.
    #[test]
    fn bug250_live_base_areas_stay_dry_and_real_water_keeps_its_sheet() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        // An HQ and its ring of base buildings. Whiteball's pond ends 26 m from the
        // nearest base, at the rim; before the fix 4 of 8 bases stood in water.
        const BASE_RADIUS_M: f32 = 20.0;
        let whiteball = poz2_map::ScenarioMap::load_from_vfs(
            &vfs,
            "8p_whiteball_express/8p_whiteball_express.sgb",
        )
        .expect("whiteball");
        let marks = whiteball.water_marks();
        assert_eq!(marks.len(), 1, "Whiteball carries one H2OE mark");
        let mark = marks[0];
        assert!((mark.y - 10.70).abs() < 0.01, "plane {}", mark.y);
        let starts = whiteball.starting_positions();
        assert_eq!(starts.len(), 8);
        let low_bases = starts
            .iter()
            .filter(|&&(x, z)| whiteball.heightfield.sample_world(x, z) < mark.y)
            .count();
        assert!(low_bases >= 4, "the west bases sit under the plane ({low_bases})");
        let cells = flood_water_cells(&whiteball);
        assert!(!cells.is_dry(), "the pond at the mark keeps its water");
        assert!(
            cells.plane_at(mark.x, mark.z).is_some()
                || wet_cells_near(&cells, mark.x, mark.z, 6.0) > 0,
            "the pond covers its H2OE mark"
        );
        let pond: usize = cells.basins.iter().map(|(_, b)| b.len()).sum();
        assert!(pond < 1000, "the pond spilled over its rim: {pond} cells");
        for (_, basin) in &cells.basins {
            for &(ix, iz) in basin {
                let x = -cells.half_x + (ix as f32 + 0.5) * WATER_CELL_M;
                let z = -cells.half_z + (iz as f32 + 0.5) * WATER_CELL_M;
                let d2 = (x - mark.x).powi(2) + (z - mark.z).powi(2);
                assert!(d2 < 70.0 * 70.0, "pond water at ({x:.0}, {z:.0}), past its rim");
            }
        }
        for &(x, z) in &starts {
            assert_eq!(
                wet_cells_near(&cells, x, z, BASE_RADIUS_M),
                0,
                "Whiteball base at ({x:.0}, {z:.0}) is flooded"
            );
        }
        for sheet in build_water_sheets(&whiteball) {
            for p in &sheet.positions {
                for &(x, z) in &starts {
                    let d2 = (p[0] - x).powi(2) + (p[2] - z).powi(2);
                    assert!(d2 > BASE_RADIUS_M * BASE_RADIUS_M, "water sheet in the base at ({x:.0}, {z:.0})");
                }
            }
        }
        // Nor are the bases soaked: the terrain shader's bank/bed mask is zero there.
        let mask = water_wetness_mask(&whiteball);
        assert!(!mask.rgba.is_empty(), "the pond keeps its wet bank");
        for &(x, z) in &starts {
            let u = ((x - mask.rect.x) * mask.rect.z * mask.width as f32) as usize;
            let v = ((z - mask.rect.y) * mask.rect.w * mask.height as f32) as usize;
            let i = (v.min(mask.height as usize - 1) * mask.width as usize + u.min(mask.width as usize - 1)) * 4;
            assert_eq!(
                (mask.rgba[i], mask.rgba[i + 1]),
                (0, 0),
                "Whiteball base at ({x:.0}, {z:.0}) is soaked"
            );
        }

        // Real water stays, and no ranked base anywhere is under a sheet.
        for (query, min_cells) in [
            ("2p_crossing_in_the_woods/2p_crossing_in_the_woods.sgb", 300),
            ("2p_faymonville_approach/2p_faymonville_approach.sgb", 1000),
            ("6p_port_of_hamburg/6p_port_of_hamburg.sgb", 3000),
            ("8p_redball_express/8p_redball_express.sgb", 200),
            ("2p_minsk_pocket_frontline/2p_minsk_pocket_frontline.sgb", 0),
            ("(2-4)_langres/langres.sgb", 0),
        ] {
            let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, query).expect(query);
            let cells = flood_water_cells(&map);
            let total: usize = cells.basins.iter().map(|(_, b)| b.len()).sum();
            assert!(total >= min_cells, "{query}: {total} wet cells, want {min_cells}+");
            if min_cells > 0 {
                assert!(!build_water_sheets(&map).is_empty(), "{query} lost its water sheet");
            }
            for (x, z) in map.starting_positions() {
                assert_eq!(
                    wet_cells_near(&cells, x, z, BASE_RADIUS_M),
                    0,
                    "{query}: base at ({x:.0}, {z:.0}) is flooded"
                );
            }
        }
    }

    /// On a card that takes blocks the bumps of a road keep their third channel, which is not what
    /// the other two would give, and its roughness stays in the second one, where Bevy looks for it
    /// only in a sheet of more than two.
    #[test]
    fn the_bumps_and_the_roughness_of_a_road_keep_all_their_channels() {
        struct Card(Assets<Image>);
        impl TextureStore for Card {
            fn put(&mut self, image: Image) -> Handle<Image> {
                self.0.put(image)
            }
            fn finish(&self) -> crate::texture_pack::Finish {
                crate::texture_pack::Finish { blocks: true, max_px: None }
            }
        }
        let texels = |t: [u8; 4]| t.repeat(8 * 8);
        let mut roads = [OverlayBatch {
            texture_stem: String::new(),
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            colors: Vec::new(),
            indices: Vec::new(),
            diffuse_rgba: texels([90, 80, 60, 200]),
            diffuse_width: 8,
            diffuse_height: 8,
            normal_rgba: texels([150, 110, 160, 255]),
            normal_width: 8,
            normal_height: 8,
            metallic_roughness_rgba: texels([0, 220, 0, 255]),
            metallic_roughness_width: 8,
            metallic_roughness_height: 8,
            diffuse_has_coverage: true,
        }];
        let mut card = Card(Assets::default());
        let made = overlay_images(&mut roads, true, &mut card).remove(0);
        let formats = made.map(|image| card.0.get(&image.expect("all three")).unwrap().texture_descriptor.format);
        use TextureFormat as F;
        assert_eq!(formats, [F::Bc3RgbaUnormSrgb, F::Bc7RgbaUnorm, F::Bc7RgbaUnorm]);
    }

    /// M27 Lane B (Langres verge streaks): road ribbons and ground decals light exactly
    /// like the terrain under them: the shader's 1.65x macro slope gain and the relief AO
    /// shade, which the old plain-geometric overlays lacked (they came out paler than the
    /// grass wherever it dips or faces away from the sun).
    #[test]
    fn overlays_take_the_terrain_relief_shade_and_macro_normal() {
        let shader = include_str!("coh2_terrain.wesl");
        assert!(
            shader.contains(&format!("geo.x * {TERRAIN_MACRO_RELIEF_GAIN}"))
                && shader.contains(&format!("geo.z * {TERRAIN_MACRO_RELIEF_GAIN}")),
            "overlay gain must match the terrain shader's macro_geo"
        );
        let mut map = bumpy_map(48, 40.0);
        // A spline running across the bumps.
        map.terrain_splines.push(TerrainSpline {
            texture_stem: "nm_road_dirt\\grassy_road_01".into(),
            tex_scale: 32.0,
            points: (0..6)
                .map(|i| TerrainSplinePoint {
                    x: -15.0 + i as f32 * 6.0,
                    z: (i as f32 * 0.9).sin() * 4.0,
                    width: 5.0,
                    y_offset: 0.0,
                })
                .collect(),
        });
        let ribbon = build_ribbon_geometry(&map, &map.terrain_splines[0]).expect("ribbon");
        assert_eq!(ribbon.shade.len(), ribbon.positions.len());
        let mut darker = 0;
        for ((p, n), shade) in ribbon.positions.iter().zip(&ribbon.normals).zip(&ribbon.shade) {
            let (geo, relief) = terrain_visual_relief(&map, p[0], p[2]);
            assert!((shade - relief).abs() < 1e-6, "shade {shade} vs terrain {relief}");
            assert!((0.5..=1.05).contains(shade));
            let want = Vec3::new(geo.x * 1.65, geo.y, geo.z * 1.65).normalize();
            assert!(Vec3::from_array(*n).distance(want) < 1e-4, "{n:?} vs {want:?}");
            if *shade < 0.999 {
                darker += 1;
            }
        }
        assert!(darker > 0, "a bumpy ribbon has shaded (concave) vertices");
        // The relief shade goes into the vertex colour the overlay material multiplies.
        let mut batch = OverlayBatch {
            texture_stem: String::new(),
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            colors: Vec::new(),
            indices: Vec::new(),
            diffuse_rgba: Vec::new(),
            diffuse_width: 0,
            diffuse_height: 0,
            normal_rgba: Vec::new(),
            normal_width: 0,
            normal_height: 0,
            metallic_roughness_rgba: Vec::new(),
            metallic_roughness_width: 0,
            metallic_roughness_height: 0,
            diffuse_has_coverage: true,
        };
        append_geometry(&mut batch, &ribbon, [1.0, 1.0, 1.0, 1.0]);
        for (c, (shade, alpha)) in batch.colors.iter().zip(ribbon.shade.iter().zip(&ribbon.alpha)) {
            assert!((c[0] - shade).abs() < 1e-6 && (c[2] - shade).abs() < 1e-6);
            assert!((c[3] - alpha).abs() < 1e-6, "alpha is untouched by the shade");
        }
        // Decals too.
        let decal = TerrainDecal {
            texture_stem: "dirt\\mud".into(),
            x: 2.0,
            z: -3.0,
            scale_x: 8.0,
            scale_z: 6.0,
            rotation_rad: 0.4,
            tint: [255; 4],
        };
        let geom = build_decal_geometry(&map, &decal).expect("decal");
        assert_eq!(geom.shade.len(), geom.positions.len());
        for (p, shade) in geom.positions.iter().zip(&geom.shade) {
            let (_, relief) = terrain_visual_relief(&map, p[0], p[2]);
            assert!((shade - relief).abs() < 1e-6);
        }
    }

}

#[cfg(test)]
mod m51_tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;
    use poz2_map::{CoverGrid, CoverObject, Heightfield, PlacedEntity, ScenarioInfo, TerrainSplinePoint};

    fn shader_const(name: &str) -> f32 {
        let at = COH2_TERRAIN_WESL
            .find(&format!("const {name}: f32 = "))
            .unwrap_or_else(|| panic!("shader lacks const {name}"));
        let rest = &COH2_TERRAIN_WESL[at..];
        rest[rest.find('=').unwrap() + 1..rest.find(';').unwrap()].trim().parse().unwrap()
    }

    fn chroma(c: [f32; 3]) -> f32 {
        let hi = c[0].max(c[1]).max(c[2]);
        (hi - c[0].min(c[1]).min(c[2])) / hi.max(1e-4)
    }

    fn flat(n: usize) -> ScenarioMap {
        ScenarioMap {
            vfs_base: String::new(),
            info: ScenarioInfo {
                scenario_name: "flat".into(),
                max_players: 2,
                playable_width: (n - 1) as f32,
                playable_height: (n - 1) as f32,
                points: Vec::new(),
            },
            heightfield: Heightfield {
                width: n,
                height: n,
                cell_size: 1.0,
                heights: vec![2.0; n * n],
                min_height: 2.0,
                max_height: 2.0,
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

    fn entity(id: u32, ebp: &str, x: f32, z: f32) -> PlacedEntity {
        PlacedEntity {
            id,
            ebp_name: ebp.into(),
            basis_x: [1.0, 0.0, 0.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [0.0, 0.0, 1.0],
            pos: [x, 2.0, z],
        }
    }

    /// A 61 m flat field with a stone wall along x at z = -15, a cottage-sized building
    /// at (15, 10), a pine at (-15, 10) and a road along z = 20.
    fn propped() -> ScenarioMap {
        let mut map = flat(61);
        map.cover.objects.push(CoverObject {
            entity_id: 1,
            x: 0.0,
            z: -15.0,
            tangent_x: 1.0,
            tangent_z: 0.0,
            normal_x: 0.0,
            normal_z: 1.0,
            half_len: 6.0,
            half_depth: 0.4,
            level: 2,
            ..Default::default()
        });
        map.placed_entities.push(entity(1, "environment/art_ambient/walls/stone_wall_01", 0.0, -15.0));
        map.placed_entities.push(entity(2, "environment/art_ambient/buildings/eastern_rural/log_wooden_2x2x1_cottage_01", 15.0, 10.0));
        map.placed_entities.push(entity(3, "environment/single_player/trees/pine_tall_01", -15.0, 10.0));
        map.placed_entities.push(entity(4, "starting_position", 0.0, 0.0));
        let pt = |x: f32| TerrainSplinePoint { x, z: 20.0, width: 4.0, y_offset: 0.0 };
        map.terrain_splines.push(TerrainSpline {
            texture_stem: "art\\splats\\nm_road_dirt\\road_dust_01".into(),
            tex_scale: 32.0,
            points: vec![pt(-25.0), pt(-5.0), pt(25.0)],
        });
        map
    }

    fn vertex_colors(mesh: &Mesh) -> Vec<[f32; 4]> {
        match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(v)) => v.clone(),
            other => panic!("terrain colours {other:?}"),
        }
    }

    fn color_at(map: &ScenarioMap, colors: &[[f32; 4]], x: f32, z: f32) -> [f32; 4] {
        let n = map.heightfield.width;
        let half = (n - 1) as f32 * 0.5;
        let ix = (x + half).round() as usize;
        let iz = (z + half).round() as usize;
        colors[iz * n + ix]
    }

    #[test]
    fn m51_shader_constants_match_their_rust_mirrors() {
        for (name, rust) in [
            ("WARTIME_GREEN_DESAT", WARTIME_GREEN_DESAT),
            ("WARTIME_OLIVE_R", WARTIME_OLIVE_R),
            ("WARTIME_OLIVE_B", WARTIME_OLIVE_B),
            ("MACRO_NEAR_M", MACRO_NEAR_M),
            ("MACRO_FAR_M", MACRO_FAR_M),
            ("MACRO_ALBEDO_AMP", MACRO_ALBEDO_AMP),
            ("MACRO_ROUGH_AMP", MACRO_ROUGH_AMP),
            ("MACRO_WORN_MIX", MACRO_WORN_MIX),
            ("MICRO_GRAIN_M", MICRO_GRAIN_M),
            ("MICRO_NORMAL_STRENGTH", MICRO_NORMAL_STRENGTH),
            ("MICRO_ALBEDO_AMP", MICRO_ALBEDO_AMP),
            ("MICRO_ROUGH_AMP", MICRO_ROUGH_AMP),
            ("SLOPE_DIRT_START", SLOPE_DIRT_START),
            ("SLOPE_DIRT_FULL", SLOPE_DIRT_FULL),
            ("SLOPE_DIRT_MIX", SLOPE_DIRT_MIX),
            ("TRAMPLE_CHANNEL_SPAN", TRAMPLE_CHANNEL_SPAN),
            ("TRAMPLE_MIX", TRAMPLE_MIX),
        ] {
            assert_eq!(shader_const(name), rust, "{name}");
        }
        // Every pass is wired into the terrain fragment, not just declared.
        for call in [
            "albedo = wartime_ground_grade(albedo);",
            "let weather = macro_weathering(wpos)",
            "micro_height(mp)",
            "let slope_dirt = smoothstep(SLOPE_DIRT_START",
            "trample = clamp((1.0 - in.color.b / max(peak, 1e-3)) / TRAMPLE_CHANNEL_SPAN",
        ] {
            assert!(COH2_TERRAIN_WESL.contains(call), "{call}");
        }
    }

    #[test]
    fn m51_wartime_grade_mutes_pasture_green_and_keeps_soil_and_snow() {
        // Bright lime and pasture greens (linear albedo) settle 19-26% toward grey,
        // keep their brightness and lean olive (more red against green).
        for green in [[0.05, 0.09, 0.02], [0.10, 0.16, 0.04], [0.20, 0.35, 0.05], [0.12, 0.14, 0.07]] {
            let out = wartime_ground_grade(green);
            let cut = 1.0 - chroma(out) / chroma(green);
            assert!((0.18..=0.26).contains(&cut), "{green:?}: chroma cut {cut}");
            assert!((m51_luma(out) / m51_luma(green) - 1.0).abs() < 0.01, "{green:?}: luma");
            assert!(out[0] / out[1] > green[0] / green[1], "{green:?}: toward olive");
            assert!(out.iter().all(|c| c.is_finite() && *c >= 0.0));
        }
        // Olive, brown soil, dark mud, grey stone and snow are not touched.
        for keep in [
            [0.06, 0.06, 0.03],
            [0.08, 0.05, 0.03],
            [0.03, 0.022, 0.015],
            [0.18, 0.17, 0.16],
            [0.60, 0.62, 0.66],
        ] {
            assert_eq!(wartime_ground_grade(keep), keep, "{keep:?}");
        }
        // Dark soil still reads against the field beside it (contrast kept).
        let field = wartime_ground_grade([0.10, 0.16, 0.04]);
        let soil = wartime_ground_grade([0.03, 0.022, 0.015]);
        assert!(m51_luma(field) / m51_luma(soil) > 4.0);
    }

    #[test]
    fn m51_macro_weathering_varies_the_field_within_readable_bounds() {
        let (mut sum, mut sum2, mut n) = (0.0f64, 0.0f64, 0usize);
        let (mut lo, mut hi, mut step_diff) = (f32::MAX, f32::MIN, 0.0f64);
        for iz in 0..160 {
            for ix in 0..160 {
                let (x, z) = (ix as f32 * 1.7 - 130.0, iz as f32 * 1.7 - 130.0);
                let (a, r) = macro_weathering_terms(x, z, 0.0);
                assert!((1.0 - MACRO_ALBEDO_AMP..=1.0 + MACRO_ALBEDO_AMP).contains(&a), "albedo {a}");
                assert!(r.abs() <= MACRO_ROUGH_AMP + 1e-6, "rough {r}");
                let (a1, _) = macro_weathering_terms(x + 1.0, z, 0.0);
                step_diff += (a1 - a).abs() as f64;
                lo = lo.min(a);
                hi = hi.max(a);
                sum += a as f64;
                sum2 += (a as f64).powi(2);
                n += 1;
            }
        }
        let mean = sum / n as f64;
        let sd = (sum2 / n as f64 - mean * mean).sqrt();
        // Centred on the authored albedo, visibly varied, reaching about +-10% in places.
        assert!((mean - 1.0).abs() < 0.02, "mean {mean}");
        assert!(sd > 0.02 && sd < 0.07, "sd {sd}");
        assert!(lo < 0.93 && hi > 1.07, "range {lo}..{hi}");
        // Low frequency: one metre apart the ground barely changes.
        assert!(step_diff / (n as f64) < 0.01, "per-metre change {}", step_diff / n as f64);
        // Snow keeps a calmer sheet.
        for (x, z) in [(3.0, 7.0), (40.0, -12.0), (-90.0, 55.0)] {
            let (a, _) = macro_weathering_terms(x, z, 0.0);
            let (s, _) = macro_weathering_terms(x, z, 1.0);
            assert!((s - 1.0).abs() <= (a - 1.0).abs() * 0.41 + 1e-6);
        }
    }

    #[test]
    fn m51_contact_shade_round_trips_and_survives_crater_burns() {
        for (shade, trample) in [(1.0, 0.0), (0.8, 0.5), (0.55, 1.0), (1.04, 0.2)] {
            let (r, t) = decode_contact_shade(encode_contact_shade(shade, trample));
            assert!((r - shade).abs() < 1e-6 && (t - trample).abs() < 1e-5, "{shade} {trample}");
        }
        // The crater dig scales every channel alike, so the trampled share survives it.
        let map = propped();
        let mut mesh = build_terrain_mesh(&map, true);
        let before = color_at(&map, &vertex_colors(&mesh), 0.0, 22.0);
        dig_terrain_craters(&mut mesh, &[CraterDig { x: 0.0, z: 23.0, radius: 3.0, depth: 0.4, scorch: 1.0, heavy: false }]);
        let after = color_at(&map, &vertex_colors(&mesh), 0.0, 22.0);
        let (t0, t1) = (decode_contact_shade(before).1, decode_contact_shade(after).1);
        assert!(t0 > 0.3 && (t0 - t1).abs() < 1e-4, "trample {t0} -> {t1}");
    }

    #[test]
    fn m51_props_sit_in_dark_trampled_earth_without_crushing_it() {
        let map = propped();
        let colors = vertex_colors(&build_terrain_mesh(&map, true));
        let bare = vertex_colors(&build_terrain_mesh(&flat(61), true));
        let shade = |x: f32, z: f32| decode_contact_shade(color_at(&map, &colors, x, z));
        let open = shade(0.0, 5.0);
        assert_eq!(color_at(&map, &colors, 0.0, 5.0), color_at(&map, &bare, 0.0, 5.0), "open ground untouched");
        assert_eq!(open.1, 0.0);
        // Foot of the wall (0.6 m off its face): shaded, M87: in the ground's own colour.
        let wall = shade(0.0, -14.0);
        assert!(wall.0 < open.0 * 0.96 && wall.1 == 0.0, "wall foot {wall:?}");
        // Tree and road verge ground themselves.
        assert!(shade(-15.0, 9.0).0 < open.0 * 0.95, "tree {:?}", shade(-15.0, 9.0));
        let verge = shade(0.0, 22.0);
        assert!(verge.0 < open.0 * 0.95 && verge.1 > 0.3, "verge {verge:?}");
        assert!(shade(0.0, 23.0).0 > verge.0, "verge fades outward");
        // The road surface itself stays clean; a starting marker grounds nothing.
        assert_eq!(shade(0.0, 20.0), open, "road surface");
        assert_eq!(shade(0.0, 0.0), open, "marker");
        // Readable bounds: never below the floor, never brighter than the bare ground.
        for (c, b) in colors.iter().zip(&bare) {
            let (s, t) = decode_contact_shade(*c);
            assert!(s >= b[0] * CONTACT_AO_FLOOR - 1e-5 && s <= b[0] + 1e-6, "{c:?}");
            assert!((0.0..=1.0).contains(&t));
        }
        // Without props the mesh is exactly the old one.
        let field = prop_contact_occlusion(&flat(61));
        assert_eq!(field.width, 0);
        assert_eq!(field.sample(0.0, 0.0), (1.0, 0.0));
    }

    /// JD: "a blurry pale-grey / dark-hazy halo band along the base of stone walls and
    /// buildings". Nothing that people build may stain the ground around it.
    #[test]
    fn m87_no_band_of_grey_hugs_walls_and_buildings() {
        for p in [CONTACT_HEAVY, CONTACT_LIGHT, CONTACT_BUILDING] {
            assert_eq!(p.trample, 0.0, "{p:?} changes the colour of the ground");
            assert!(p.strength <= 0.15, "{p:?}");
        }
        let map = propped();
        let colors = vertex_colors(&build_terrain_mesh(&map, true));
        let shade = |x: f32, z: f32| decode_contact_shade(color_at(&map, &colors, x, z));
        let open = shade(0.0, 5.0);
        // The wall stands along z = -15, its face at -14.6; the building's guessed disc round (15, 10) ends at z = 5.5.
        for (x, z, most) in [(0.0, -15.0, 0.14), (0.0, -14.0, 0.12), (0.0, -13.0, 0.01), (0.0, -12.0, 0.0), (15.0, 10.0, 0.07), (15.0, 4.0, 0.03), (15.0, 3.0, 0.0)] {
            let (s, t) = shade(x, z);
            assert_eq!(t, 0.0, "the ground at {x}, {z} is stained");
            let darker = 1.0 - s / open.0;
            assert!((-1.0e-5..=most + 1.0e-4).contains(&darker), "{darker:.3} darker at {x}, {z}");
        }
    }

    #[test]
    fn m51_entity_profiles_cover_the_props_that_need_grounding() {
        assert_eq!(contact_profile_for_entity("environment\\art_ambient\\buildings\\eastern_rural\\farm_house_01").unwrap().0, CONTACT_BUILDING);
        assert_eq!(contact_profile_for_entity("environment/single_player/trees/pine_tall_01").unwrap().0, CONTACT_TREE);
        assert_eq!(contact_profile_for_entity("environment/art_ambient/rocks/boulder_02").unwrap().0, CONTACT_ROCK);
        for none in ["starting_position", "victory_point", "MAP_ENTRY_POINT", "environment\\art_ambient\\bridges\\foot_bridge_25_01", "fx/smoke_01"] {
            assert!(contact_profile_for_entity(none).is_none(), "{none}");
        }
        assert!(spline_is_road("art\\splats\\road_cobble\\cobble_01"));
        assert!(!spline_is_road("art\\splats\\nm_mud\\mud_patch_02"));
        // Every profile darkens gently: at most a third of the light at the outline.
        for p in [CONTACT_HEAVY, CONTACT_LIGHT, CONTACT_HEDGEROW, CONTACT_BUILDING, CONTACT_TREE, CONTACT_ROCK, CONTACT_VERGE] {
            assert!((0.05..=1.0 - CONTACT_AO_FLOOR).contains(&p.strength) && p.reach_m <= 3.5 && p.trample <= 1.0, "{p:?}");
        }
    }

    /// Langres as retail ships it: its walls, hedges, houses and trees ground into the
    /// field over a modest share of the map, never below the floor.
    #[test]
    fn m51_langres_contact_occlusion_is_modest_and_bounded() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let Ok(vfs) = Vfs::mount(&dir, "english") else {
            eprintln!("skipping: VFS mount failed");
            return;
        };
        let map = ScenarioMap::load_from_vfs(&vfs, "(2-4)_langres/langres.sgb").expect("langres");
        let started = std::time::Instant::now();
        let field = prop_contact_occlusion(&map);
        let took = started.elapsed();
        assert!(field.width > 100 && field.height > 100);
        let darkened = field.ao.iter().filter(|&&a| a < 0.97).count() as f32 / field.ao.len() as f32;
        let min = field.ao.iter().copied().fold(1.0f32, f32::min);
        assert!((0.005..=0.35).contains(&darkened), "darkened share {darkened}");
        assert!(min >= CONTACT_AO_FLOOR - 1e-6, "min {min}");
        assert!(field.trample.iter().all(|t| (0.0..=1.0).contains(t)));
        assert!(took.as_secs_f32() < 3.0, "bake took {took:?}");
        eprintln!("langres contact AO: {darkened:.3} of cells darkened, min {min:.2}, {took:?}");
    }
}

/// Milestone 82: an unbroken river sheet, a faint feathered shoreline, and a terrain that
/// is drawn once a frame.
#[cfg(test)]
mod m82_tests {
    use super::m43_tests::{gentle_bank_map, surface_map};
    use super::tests::installed_vfs;
    use super::*;
    use poz2_map::WaterMark;

    /// A 40 m square whose ground is `height(x, z)` on the 1 m grid, with one water mark.
    fn m82_water_map(name: &str, mark: WaterMark, height: impl Fn(f32, f32) -> f32) -> ScenarioMap {
        let mut map = surface_map(name);
        let n = map.heightfield.width;
        map.heightfield.heights =
            (0..n * n).map(|i| height((i % n) as f32 - 20.0, (i / n) as f32 - 20.0)).collect();
        let (lo, hi) = map.heightfield.heights.iter().fold((f32::MAX, f32::MIN), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
        map.heightfield.min_height = lo;
        map.heightfield.max_height = hi;
        map.set_water_marks(vec![mark]);
        map
    }

    /// Edges of a sheet that belong to one triangle only: its outline, and the rim of
    /// every hole in it. Each as its two end points.
    fn m82_open_edges(sheet: &WaterSheet) -> Vec<([f32; 3], [f32; 3])> {
        let mut uses: HashMap<(u32, u32), u32> = HashMap::new();
        for tri in sheet.indices.as_chunks::<3>().0 {
            for k in 0..3 {
                let (a, b) = (tri[k], tri[(k + 1) % 3]);
                *uses.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        uses.into_iter()
            .filter(|(_, n)| *n == 1)
            .map(|((a, b), _)| (sheet.positions[a as usize], sheet.positions[b as usize]))
            .collect()
    }

    /// M82 (the player's river screenshot): a river is one unbroken sheet. A sandbar or a
    /// rock standing out of the water used to leave a square hole in it, with the water
    /// fading out two metres short of the island on every side.
    #[test]
    fn m82_river_sheet_has_no_holes_round_its_islands() {
        // A pool a metre deep (plane 5 m) inside `|x|, |z| <= 14`, with an island
        // standing 0.6 m out of it over `|x|, |z| <= 2`.
        let pool = |x: f32, z: f32| {
            let r = x.abs().max(z.abs());
            if r <= 2.0 {
                5.6
            } else if r <= 14.0 {
                4.0
            } else {
                6.0
            }
        };
        let map = m82_water_map("m82-island", WaterMark { x: 8.0, y: 5.0, z: 0.0 }, pool);
        let cells = flood_water_cells(&map);
        assert_eq!(cells.basins.len(), 1);
        let (plane, basin) = &cells.basins[0];
        // The flood itself is unchanged: the island is dry ground to walk on.
        assert_eq!(cells.plane_at(1.0, 1.0), None);
        assert_eq!(cells.depth_at(&map, 1.0, 1.0), None);
        assert!(cells.plane_at(8.0, 0.0).is_some());
        // The sheet covers it all the same: the island's four cells are part of it.
        let filled = water_sheet_cells(&map, &cells, *plane, basin);
        assert_eq!(filled.len(), basin.len() + 4, "the 4 m island is two cells by two");
        assert_eq!(cells.surface_at(1.0, 1.0), Some(5.0 + WATER_LIFT_M));
        assert_eq!(cells.surface_at(8.0, 0.0), Some(5.0 + WATER_LIFT_M));
        assert_eq!(cells.surface_at(18.0, 18.0), None, "dry ground outside the pool");

        let sheets = build_water_sheets(&map);
        assert_eq!(sheets.len(), 1);
        let sheet = &sheets[0];
        let colour_at = |x: f32, z: f32| {
            let i = sheet
                .positions
                .iter()
                .position(|p| (p[0] - x).abs() < 1e-3 && (p[2] - z).abs() < 1e-3)
                .unwrap_or_else(|| panic!("no water vertex at ({x}, {z})"));
            sheet.colors[i]
        };
        // No hole: the only edges with one triangle are the sheet's outer outline.
        let reach = sheet.positions.iter().map(|p| p[0].abs().max(p[2].abs())).fold(0.0f32, f32::max);
        let open = m82_open_edges(sheet);
        assert!(!open.is_empty());
        for (a, b) in &open {
            let outer = |p: &[f32; 3]| (p[0].abs().max(p[2].abs()) - reach).abs() < 1e-3;
            assert!(outer(a) && outer(b), "an open edge inside the sheet: {a:?} to {b:?}");
        }
        // Its triangles cover the whole square, once.
        let area: f32 = sheet
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|tri| {
                let [a, b, c] = tri.map(|i| Vec3::from(sheet.positions[i as usize]));
                (b - a).cross(c - a).y.abs() * 0.5
            })
            .sum();
        assert!((area - (2.0 * reach).powi(2)).abs() < 1e-2, "area {area} of a {reach} m square");
        // The water keeps its full opacity right up to the island (it used to fade out
        // two metres short of the hole), and thins out on the island's own waterline.
        for (x, z) in [(3.0, 0.0), (-3.0, 0.0), (0.0, 3.0), (3.0, 3.0), (4.0, -1.0), (8.0, 8.0)] {
            assert_eq!(water_edge_alpha(colour_at(x, z)[3]), 1.0, "a metre of water at ({x}, {z})");
        }
        for (x, z) in [(2.0, 0.0), (0.0, 0.0), (-2.0, 2.0), (1.0, -1.0)] {
            assert_eq!(water_edge_alpha(colour_at(x, z)[3]), 0.0, "the island at ({x}, {z}) shows no water");
        }
        // The sheet is flat on its plane everywhere, the island included.
        assert!(sheet.positions.iter().all(|p| (p[1] - (5.0 + WATER_LIFT_M)).abs() < 1e-4));

        // Not an island: a walled yard lower than the water around it. A moat rings a
        // rim that the water does not cross (BUG-250), and the yard inside stays dry.
        let moat = |x: f32, z: f32| {
            let r = x.abs().max(z.abs());
            if r < 5.0 {
                3.0
            } else if r < 8.0 || r > 14.0 {
                6.0
            } else {
                4.0
            }
        };
        let map = m82_water_map("m82-moat", WaterMark { x: 11.0, y: 5.0, z: 0.0 }, moat);
        let cells = flood_water_cells(&map);
        let (plane, basin) = &cells.basins[0];
        assert!(cells.plane_at(11.0, 0.0).is_some() && cells.plane_at(-11.0, 3.0).is_some(), "the moat is flooded");
        assert_eq!(water_sheet_cells(&map, &cells, *plane, basin).len(), basin.len(), "nothing is filled in");
        assert_eq!(cells.surface_at(0.0, 0.0), None, "the sunken yard stays dry");
        let sheet = &build_water_sheets(&map)[0];
        assert!(!sheet.positions.iter().any(|p| p[0].abs() < 4.0 && p[2].abs() < 4.0), "no sheet over the yard");
    }

    /// M82: the same on the player's map, when the game is installed. Every hole left in
    /// Crossing in the Woods' river sheet holds ground the flood kept dry on purpose.
    #[test]
    fn m82_crossing_river_sheet_is_continuous() {
        let Some(vfs) = installed_vfs() else {
            return;
        };
        let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, "2p_crossing_in_the_woods/2p_crossing_in_the_woods.sgb")
            .expect("crossing");
        let cells = flood_water_cells(&map);
        assert!(!cells.is_dry());
        let (mut flooded, mut islands) = (0usize, 0usize);
        for (plane, basin) in &cells.basins {
            let filled = water_sheet_cells(&map, &cells, *plane, basin);
            flooded += basin.len();
            islands += filled.len() - basin.len();
            // Filling is complete: a second pass over the filled sheet finds nothing.
            let mut grid = cells.clone();
            for &(ix, iz) in &filled {
                let i = grid.index(ix, iz);
                grid.plane[i] = *plane;
            }
            assert_eq!(water_sheet_cells(&map, &grid, *plane, &filled).len(), filled.len());
            // And every cell of it is under the sheet the fog rides over.
            for &(ix, iz) in &filled {
                let x = -cells.half_x + (ix as f32 + 0.5) * WATER_CELL_M;
                let z = -cells.half_z + (iz as f32 + 0.5) * WATER_CELL_M;
                assert_eq!(cells.surface_at(x, z), Some(*plane + WATER_LIFT_M));
            }
        }
        let sheets = build_water_sheets(&map);
        let quads: usize = sheets.iter().map(|s| s.indices.len() / 6).sum();
        assert_eq!(quads, (flooded + islands) * WATER_MESH_SUB * WATER_MESH_SUB, "one quad a square metre");
        eprintln!("crossing river: {flooded} flooded cells, {islands} island cells filled in, {quads} quads");
    }

    /// M82 (the player's river screenshot): the water's edge is a faint, feathered wash,
    /// not a thick white band. It follows the depth of the bed, not the outline of the
    /// sheet's flood cells, and is weakest exactly where the old band was strongest.
    #[test]
    fn m82_shoreline_wash_is_faint_and_feathered() {
        let params = Coh2WaterGpuParams::default();
        let old_peak = params.foam.w;
        // Nothing on the waterline, nothing past its reach, a faint peak between.
        assert_eq!(water_foam_strength(0.0, old_peak, 1.0), 0.0);
        assert_eq!(water_foam_strength(-0.3, old_peak, 1.0), 0.0, "ground over the plane");
        assert_eq!(water_foam_strength(WATER_FOAM_REACH_M, old_peak, 1.0), 0.0);
        assert_eq!(water_foam_strength(1.2, old_peak, 1.0), 0.0, "deep water");
        let peak = water_foam_strength(WATER_FOAM_PEAK_M, old_peak, 1.0);
        assert!((peak - old_peak * WATER_FOAM_STRENGTH).abs() < 1e-6);
        assert!(peak <= old_peak * 0.5 && peak < 0.25, "{peak} against the old {old_peak}");
        assert!(WATER_FOAM_REACH_M <= WATER_EDGE_SOFT_DEPTH_M, "gone before the water is opaque");
        // Feathered: it rises to its one peak and falls away, with no step anywhere.
        let samples: Vec<f32> = (0..=400).map(|i| water_foam_strength(i as f32 * 0.001, old_peak, 1.0)).collect();
        let top = samples.iter().copied().fold(0.0f32, f32::max);
        assert!((top - peak).abs() < 1e-4);
        let at = samples.iter().position(|s| *s == top).unwrap();
        assert!(samples[..=at].windows(2).all(|w| w[1] >= w[0]), "rises to the peak");
        assert!(samples[at..].windows(2).all(|w| w[1] <= w[0]), "falls from it");
        assert!(samples.windows(2).all(|w| (w[1] - w[0]).abs() < 0.012), "no step a millimetre of depth apart");
        // What reaches the screen is fainter still: the sheet itself is nearly clear
        // where the wash is. The old band was `foam.a` strong on the very edge.
        let shown: Vec<f32> = (0..=400).map(|i| water_foam_alpha(i as f32 * 0.001, old_peak, 1.0)).collect();
        let shown_top = shown.iter().copied().fold(0.0f32, f32::max);
        assert!(shown_top > 0.02 && shown_top < 0.12, "on screen {shown_top}");
        assert_eq!(shown[0], 0.0);
        assert!(shown.windows(2).all(|w| (w[1] - w[0]).abs() < 0.006));
        // The lace noise only ever thins it.
        assert!(water_foam_strength(0.1, old_peak, 0.0) < water_foam_strength(0.1, old_peak, 1.0));
        assert!(water_foam_strength(0.1, old_peak, 0.0) > 0.0);

        // On a sheet: along a gentle bank the wash is the same for every vertex over the
        // same depth, whatever its distance from the sheet's stair-stepped outline.
        let map = gentle_bank_map("m82-wash");
        let sheet = &build_water_sheets(&map)[0];
        let mut by_depth: HashMap<i32, (f32, f32)> = HashMap::new();
        for (p, c) in sheet.positions.iter().zip(&sheet.colors) {
            let depth = c[0] * WATER_DEEP_M;
            assert!((depth - (0.6 - 0.1 * p[2].abs()).max(0.0)).abs() < 1e-4, "{p:?}: depth {depth}");
            let wash = water_foam_alpha(depth, old_peak, 1.0);
            assert!(wash < 0.12, "{p:?}: {wash}");
            if (p[2].abs() - 6.0).abs() < 1e-3 {
                assert_eq!(wash, 0.0, "the bank vertex {p:?} is clear");
            }
            let seen = by_depth.entry((depth * 1000.0).round() as i32).or_insert((wash, wash));
            *seen = (seen.0.min(wash), seen.1.max(wash));
        }
        assert!(by_depth.len() >= 6);
        assert!(by_depth.values().all(|(lo, hi)| hi - lo < 1e-5));

        // The shader is the same curve with the same numbers, and the old band is gone.
        for (name, value) in [
            ("WATER_DEEP_M", WATER_DEEP_M),
            ("WATER_FOAM_PEAK_M", WATER_FOAM_PEAK_M),
            ("WATER_FOAM_REACH_M", WATER_FOAM_REACH_M),
            ("WATER_FOAM_STRENGTH", WATER_FOAM_STRENGTH),
            ("WATER_ABSORB_R", WATER_ABSORB_PER_M[0]),
            ("WATER_ABSORB_G", WATER_ABSORB_PER_M[1]),
            ("WATER_ABSORB_B", WATER_ABSORB_PER_M[2]),
            ("WATER_F0", WATER_F0),
            ("WATER_ROUGHNESS", WATER_ROUGHNESS),
        ] {
            assert!(COH2_TERRAIN_WESL.contains(&format!("const {name}: f32 = {value:?};")), "{name} = {value:?}");
        }
        assert!(COH2_TERRAIN_WESL.contains("let depth_m = depth01 * WATER_DEEP_M;"));
        assert!(COH2_TERRAIN_WESL.contains(
            "let wash = smoothstep(0.0, WATER_FOAM_PEAK_M, depth_m) * (1.0 - smoothstep(WATER_FOAM_PEAK_M, WATER_FOAM_REACH_M, depth_m));"
        ));
        assert!(COH2_TERRAIN_WESL.contains("let foam = water.foam.a * WATER_FOAM_STRENGTH * wash * mix(0.5, 1.0, lace);"));
        let water_main = &COH2_TERRAIN_WESL[COH2_TERRAIN_WESL.find("let depth_m = depth01").unwrap()..];
        let foam_code = &water_main[..water_main.find("cover * edge_fade);").unwrap()];
        assert!(!foam_code.contains("shore"), "the wash no longer follows the sheet's outline");
        assert!(!COH2_TERRAIN_WESL.contains("near_bank") && !COH2_TERRAIN_WESL.contains("foam * 0.9"));
    }

    /// M82 (frame rate): the terrain and the water are drawn once a frame, in the main
    /// pass (and the terrain's depth once more for ambient occlusion, when that is on). The terrain's one mesh, up to 1.1 million vertices that are never culled,
    /// was also drawn into each of the sun's three shadow cascades. And the terrain
    /// shader reads each pixel's paint weights once, and skips layers too faint to see.
    #[test]
    fn m82_terrain_is_drawn_once_a_frame_and_skips_faint_layers() {
        assert!(!Coh2TerrainExt::enable_shadows(), "no terrain in the shadow maps");
        assert!(Coh2TerrainExt::enable_prepass(), "ambient occlusion has to know where the ground is");
        assert!(COH2_TERRAIN_WESL.contains(&format!("const LAYER_MIN_WEIGHT: f32 = {TERRAIN_LAYER_MIN_WEIGHT:?};")));
        assert!(COH2_TERRAIN_WESL.contains("LAYER_MIN_WEIGHT) {"), "faint layers are skipped");
        assert!(!COH2_TERRAIN_WESL.contains("fn layer_weight("), "one weight fetch a slice, not one a layer");
        assert!(COH2_TERRAIN_WESL.contains("let total_w = max(sum.used_w, 1e-4);"), "the blend is renormalised");
        // A skipped layer could move a pixel by about one 8-bit step at the very most
        // (a white layer over black ground).
        assert!(TERRAIN_LAYER_MIN_WEIGHT * 255.0 <= 1.05 && TERRAIN_LAYER_MIN_WEIGHT > 0.0);
    }

    /// M82: on a map so large that the terrain mesh skips heightfield samples, the height
    /// of the drawn ground over each sample is that of the mesh's flat triangles.
    #[test]
    fn m82_drawn_ground_follows_a_thinned_terrain_mesh() {
        // Every ranked map: a vertex on every sample, nothing to correct.
        assert!(drawn_ground_heights(&surface_map("m82-small")).is_none());
        let n = 1201usize;
        assert_eq!(terrain_mesh_stride(n, n), 2);
        let mut map = surface_map("m82-huge");
        map.heightfield.width = n;
        map.heightfield.height = n;
        // A bump on every odd sample, which the mesh (even samples only) never sees.
        map.heightfield.heights = (0..n * n).map(|i| if (i % n) % 2 == 1 || (i / n) % 2 == 1 { 3.0 } else { 1.0 }).collect();
        let drawn = drawn_ground_heights(&map).expect("a thinned mesh");
        assert_eq!(drawn.len(), n * n);
        assert!(drawn.iter().all(|h| (*h - 1.0).abs() < 1e-6), "the mesh is flat at 1 m");
        // A ramp along x is reproduced exactly, kept vertex or not.
        map.heightfield.heights = (0..n * n).map(|i| (i % n) as f32 * 0.25).collect();
        let drawn = drawn_ground_heights(&map).unwrap();
        for (gx, gz) in [(0usize, 0usize), (1, 1), (7, 4), (600, 601), (n - 1, n - 1), (n - 2, 3)] {
            assert!((drawn[gz * n + gx] - gx as f32 * 0.25).abs() < 1e-4, "({gx}, {gz})");
        }
    }
}
