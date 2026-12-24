//! CPU conversion of retail CoH2 material maps into metallic-roughness PBR inputs.
//!
//! Retail CoH2 (`coh2_soldier`, `coh2_vehicle`, `coh2_object` shaders) ships two maps per
//! material at runtime:
//!
//! * `_dif` — BC1 sRGB albedo (punch-through alpha doubles as the cutout mask).
//! * `_nrm` — BC3 "DXT5nm" with the tangent-space normal in **A = X** and **G = Y**
//!   (DirectX convention, green points down the texture), and two scalar maps packed into
//!   the spare channels: **R = specular intensity** and **B = gloss**.
//!
//! The `speculartex` / `glosstex` references in the `.rgm` `MTRL` chunks point at
//! `_spc` / `_gls` files that only exist for a minority of assets (village buildings,
//! some AEF skins). Where both exist, `_nrm.R` correlates 1.000 with `_spc` and `_nrm.B`
//! correlates 1.000 with `_gls` (measured on `aef_base_cloth` and
//! `accessories_eastern_rural`), so the packed channels are the authoritative source.
//! Panels with a plain BC1 RGB `_nrm` carry their spec/gloss in a separate `_spc`.

use crate::{RgtPixelFormat, RgtTexture};

/// Detect CoH2 BC3 DXT5nm (`R=spec, G=nrmY, B=gloss, A=nrmX`) versus a standard RGB
/// tangent-space normal map (`B` near 255, `A` = 255).
pub fn is_dxt5nm(rgba: &[u8]) -> bool {
    let n = rgba.len() / 4;
    if n == 0 {
        return false;
    }
    let step = (n / 4096).max(1);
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
    b_sum as f32 / c < 190.0 && a_sum as f32 / c < 230.0
}

/// A retail `_nrm` texture split into a renderer-ready normal map plus its packed scalars.
#[derive(Debug, Clone)]
pub struct UnpackedNormalMap {
    pub width: u32,
    pub height: u32,
    /// Linear RGBA8 tangent-space normal (`xyz * 0.5 + 0.5`, `A = 255`), DirectX green.
    pub normal_rgba: Vec<u8>,
    /// Specular intensity per texel (`_nrm.R`) when the map is packed DXT5nm.
    pub specular: Option<Vec<u8>>,
    /// Gloss per texel (`_nrm.B`) when the map is packed DXT5nm.
    pub gloss: Option<Vec<u8>>,
}

/// Decode a retail `_nrm` texture. DXT5nm maps have Z reconstructed from X/Y and their
/// spec/gloss channels returned separately; plain RGB maps pass through with opaque alpha.
pub fn unpack_normal_map(tex: &RgtTexture) -> UnpackedNormalMap {
    let mut rgba = tex.decode_rgba8();
    let packed = tex.format != RgtPixelFormat::Bc1 && is_dxt5nm(&rgba);
    let (specular, gloss) = if packed {
        let n = rgba.len() / 4;
        let mut spec = Vec::with_capacity(n);
        let mut gls = Vec::with_capacity(n);
        for px in rgba.as_chunks_mut::<4>().0 {
            spec.push(px[0]);
            gls.push(px[2]);
            let mut x = f32::from(px[3]) / 127.5 - 1.0;
            let mut y = f32::from(px[1]) / 127.5 - 1.0;
            // BC3 endpoint quantisation can push (x, y) past the unit circle: renormalise
            // instead of clamping z, or steep texels come out longer than 1.
            let xy2 = x * x + y * y;
            if xy2 > 1.0 {
                let inv = xy2.sqrt().recip();
                x *= inv;
                y *= inv;
            }
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            let enc = |v: f32| ((v * 0.5 + 0.5) * 255.0).round().clamp(0.0, 255.0) as u8;
            px[0] = enc(x);
            px[1] = enc(y);
            px[2] = enc(z);
            px[3] = 255;
        }
        (Some(spec), Some(gls))
    } else {
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        (None, None)
    };
    UnpackedNormalMap {
        width: tex.width,
        height: tex.height,
        normal_rgba: rgba,
        specular,
        gloss,
    }
}

/// Red channel of a decoded scalar map (`_spc`, `_gls`, `_ocl`): retail stores them grey.
pub fn scalar_channel(tex: &RgtTexture) -> Vec<u8> {
    tex.decode_rgba8().as_chunks::<4>().0.iter().map(|px| px[0]).collect()
}

/// Convert CoH2 Blinn-Phong spec/gloss (both `0..=255`) to Bevy/glTF
/// `(perceptual_roughness, metallic)`.
///
/// Gloss drives the Phong exponent `n = 2^(1 + 10 g)`; Walter's mapping
/// `alpha = sqrt(2 / (n + 2))` and `perceptual = sqrt(alpha)` give roughness.
/// Very low specular intensity (painted hulls sit at `spec ≈ 8/255`) widens the lobe so
/// hulls stay matte-satin. Only near-white specular reads as bare metal.
pub fn spec_gloss_to_roughness_metallic(spec: u8, gloss: u8) -> (f32, f32) {
    let s = f32::from(spec) / 255.0;
    let g = f32::from(gloss) / 255.0;
    let exponent = (1.0 + 10.0 * g).exp2();
    let alpha = (2.0 / (exponent + 2.0)).sqrt();
    let mut rough = alpha.sqrt();
    if s < 0.08 {
        let dull = (1.0 - s / 0.08).clamp(0.0, 1.0) * 0.3;
        rough += (1.0 - rough) * dull;
    }
    let metallic = smoothstep(0.55, 0.92, s);
    (rough.clamp(0.06, 1.0), metallic)
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Cavity occlusion derived from a DirectX-convention tangent-space normal map.
///
/// Retail CoH2 ships no `_ocl` maps for vehicles, buildings or soldiers (the soldier
/// `_ocl.rgt` files are flat white). Grooves, hatch seams, rivet rings and plank gaps are
/// encoded in the normal map instead: across a valley the normal's X falls while its
/// DirectX Y rises, so `dX/dcol - dY/drow < 0`. That signed divergence, blurred over a few
/// texels, darkens crevices only (ridges stay at 1.0). Values are linear `0..=255`,
/// clamped to `[min_occlusion, 1]`.
pub fn cavity_occlusion(
    normal_rgba: &[u8],
    width: u32,
    height: u32,
    min_occlusion: f32,
) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    if w < 3 || h < 3 || normal_rgba.len() < w * h * 4 {
        return vec![255; w * h];
    }
    let nx = |x: usize, y: usize| f32::from(normal_rgba[(y * w + x) * 4]) / 127.5 - 1.0;
    let ny = |x: usize, y: usize| f32::from(normal_rgba[(y * w + x) * 4 + 1]) / 127.5 - 1.0;
    let mut div = vec![0.0f32; w * h];
    for y in 0..h {
        let yu = if y == 0 { h - 1 } else { y - 1 };
        let yd = if y + 1 == h { 0 } else { y + 1 };
        for x in 0..w {
            let xl = if x == 0 { w - 1 } else { x - 1 };
            let xr = if x + 1 == w { 0 } else { x + 1 };
            let dxdc = 0.5 * (nx(xr, y) - nx(xl, y));
            let dydr = 0.5 * (ny(x, yd) - ny(x, yu));
            div[y * w + x] = dxdc - dydr;
        }
    }
    // Two box passes (radius scales with resolution) give a soft contact-shadow falloff.
    let radius = (w.max(h) / 512).clamp(1, 4);
    let blurred = box_blur(&box_blur(&div, w, h, radius), w, h, radius);
    let floor = min_occlusion.clamp(0.0, 1.0);
    blurred
        .iter()
        .map(|&d| {
            let occ = (1.0 + d * 6.0).clamp(floor, 1.0);
            (occ * 255.0).round() as u8
        })
        .collect()
}

fn box_blur(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut tmp = vec![0.0f32; w * h];
    let norm = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let mut acc: f32 = (0..=2 * r).map(|k| row[(k + w - r) % w]).sum();
        for x in 0..w {
            tmp[y * w + x] = acc * norm;
            acc += row[(x + r + 1) % w] - row[(x + w - r) % w];
        }
    }
    let mut out = vec![0.0f32; w * h];
    for x in 0..w {
        let mut acc: f32 = (0..=2 * r).map(|k| tmp[((k + h - r) % h) * w + x]).sum();
        for y in 0..h {
            out[y * w + x] = acc * norm;
            acc += tmp[((y + r + 1) % h) * w + x] - tmp[((y + h - r) % h) * w + x];
        }
    }
    out
}

/// Linear glTF/Bevy "ORM" texture: `R = occlusion`, `G = perceptual roughness`,
/// `B = metallic`, `A = 255`. Bind the same image to `occlusion_texture` and
/// `metallic_roughness_texture` with the material's scalar roughness and metallic at 1.0.
#[derive(Debug, Clone)]
pub struct OrmMap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Build an ORM map from per-texel spec/gloss (and optional occlusion), all at
/// `width × height`, box-halving until neither side exceeds `max_dim`.
pub fn build_orm(
    width: u32,
    height: u32,
    specular: &[u8],
    gloss: &[u8],
    occlusion: Option<&[u8]>,
    max_dim: u32,
) -> OrmMap {
    let (w, h) = (width as usize, height as usize);
    let n = w * h;
    let mut lut = [[(0u8, 0u8); 256]; 256];
    for (s, row) in lut.iter_mut().enumerate() {
        for (g, cell) in row.iter_mut().enumerate() {
            let (r, m) = spec_gloss_to_roughness_metallic(s as u8, g as u8);
            *cell = (
                (r * 255.0).round().clamp(0.0, 255.0) as u8,
                (m * 255.0).round().clamp(0.0, 255.0) as u8,
            );
        }
    }
    let mut rgba = vec![255u8; n * 4];
    for i in 0..n {
        let s = specular.get(i).copied().unwrap_or(0);
        let g = gloss.get(i).copied().unwrap_or(0);
        let (r, m) = lut[s as usize][g as usize];
        rgba[i * 4] = occlusion.and_then(|o| o.get(i).copied()).unwrap_or(255);
        rgba[i * 4 + 1] = r;
        rgba[i * 4 + 2] = m;
    }
    let (mut cw, mut ch) = (w, h);
    while (cw > max_dim as usize || ch > max_dim as usize) && cw >= 2 && ch >= 2 {
        rgba = halve_rgba(&rgba, cw, ch);
        cw /= 2;
        ch /= 2;
    }
    OrmMap {
        width: cw as u32,
        height: ch as u32,
        rgba,
    }
}

/// Satin fallback when a material has neither packed nor explicit spec/gloss.
const DEFAULT_SPEC: u8 = 20;
const DEFAULT_GLOSS: u8 = 80;

/// Complete ORM for one normal map: cavity AO derived from the normals, plus roughness and
/// metallic from the packed DXT5nm spec/gloss when present, else from `explicit_spec` /
/// `explicit_gloss` (single-channel, already at the normal map's size), else a satin default.
/// The cavity pass runs at the capped ORM resolution, not at the normal map's.
pub fn orm_from_normal_map(
    normal: &UnpackedNormalMap,
    explicit_spec: Option<&[u8]>,
    explicit_gloss: Option<&[u8]>,
    max_dim: u32,
    min_occlusion: f32,
) -> OrmMap {
    let (w, h) = (normal.width, normal.height);
    let n = w as usize * h as usize;
    let mut small = normal.normal_rgba.clone();
    let (mut sw, mut sh) = (w as usize, h as usize);
    while (sw > max_dim as usize || sh > max_dim as usize) && sw >= 2 && sh >= 2 {
        small = halve_rgba(&small, sw, sh);
        sw /= 2;
        sh /= 2;
    }
    let cavity = cavity_occlusion(&small, sw as u32, sh as u32, min_occlusion);
    let pick = |packed: &Option<Vec<u8>>, explicit: Option<&[u8]>, default: u8| -> Vec<u8> {
        match (packed, explicit) {
            (Some(p), _) => p.clone(),
            (None, Some(e)) if e.len() == n => e.to_vec(),
            _ => vec![default; n],
        }
    };
    let spec = pick(&normal.specular, explicit_spec, DEFAULT_SPEC);
    let gloss = pick(&normal.gloss, explicit_gloss, DEFAULT_GLOSS);
    let mut orm = build_orm(w, h, &spec, &gloss, None, max_dim);
    let cav = resample_nearest(&cavity, sw as u32, sh as u32, orm.width, orm.height);
    for (px, ao) in orm.rgba.as_chunks_mut::<4>().0.iter_mut().zip(cav) {
        px[0] = ao;
    }
    orm
}

/// 2×2 box downsample of a linear RGBA8 image.
pub fn halve_rgba(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = vec![0u8; nw * nh * 4];
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                let mut acc = 0u32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let sx = (x * 2 + dx).min(w - 1);
                    let sy = (y * 2 + dy).min(h - 1);
                    acc += u32::from(src[(sy * w + sx) * 4 + c]);
                }
                out[(y * nw + x) * 4 + c] = ((acc + 2) / 4) as u8;
            }
        }
    }
    out
}

/// Nearest-neighbour resample of a single-channel map to `(tw, th)`.
pub fn resample_nearest(src: &[u8], sw: u32, sh: u32, tw: u32, th: u32) -> Vec<u8> {
    if sw == tw && sh == th {
        return src.to_vec();
    }
    let (sw, sh, tw, th) = (sw as usize, sh as usize, tw as usize, th as usize);
    let mut out = Vec::with_capacity(tw * th);
    for y in 0..th {
        let sy = (y * sh / th.max(1)).min(sh.saturating_sub(1));
        for x in 0..tw {
            let sx = (x * sw / tw.max(1)).min(sw.saturating_sub(1));
            out.push(src.get(sy * sw + sx).copied().unwrap_or(0));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn painted_hull_is_matte_and_bright_steel_is_metal() {
        // T-34 hull: spec 8/255, gloss median 66/255.
        let (hull_r, hull_m) = spec_gloss_to_roughness_metallic(8, 66);
        assert!((0.55..0.8).contains(&hull_r), "hull roughness {hull_r}");
        assert!(hull_m < 0.01);
        // Polished, near-white specular with high gloss: smooth metal.
        let (steel_r, steel_m) = spec_gloss_to_roughness_metallic(240, 200);
        assert!(steel_r < 0.35, "steel roughness {steel_r}");
        assert!(steel_m > 0.9);
        // Conscript wool: spec 16, gloss 24 → very rough dielectric.
        let (cloth_r, cloth_m) = spec_gloss_to_roughness_metallic(16, 24);
        assert!(cloth_r > 0.75, "cloth roughness {cloth_r}");
        assert_eq!(cloth_m, 0.0);
        // Roughness must fall monotonically with gloss.
        let mut prev = 2.0;
        for g in (0..=255).step_by(15) {
            let (r, _) = spec_gloss_to_roughness_metallic(60, g as u8);
            assert!(r <= prev + 1e-6);
            prev = r;
        }
    }

    #[test]
    fn dxt5nm_unpack_reconstructs_z_and_returns_spec_and_gloss() {
        // Packed DXT5nm texel (already RGBA after parse): spec 40, Y 128, gloss 90, X 128.
        let tex = RgtTexture {
            width: 4,
            height: 4,
            format: RgtPixelFormat::Rgba8,
            data: [40u8, 128, 90, 128].repeat(16),
        };
        let un = unpack_normal_map(&tex);
        assert_eq!(un.specular.as_deref().unwrap()[0], 40);
        assert_eq!(un.gloss.as_deref().unwrap()[0], 90);
        let px = &un.normal_rgba[0..4];
        assert_eq!(px[0], 128, "X comes from alpha");
        assert_eq!(px[1], 128, "Y stays in green");
        assert!(px[2] >= 254, "flat normal reconstructs +Z, got {}", px[2]);
        assert_eq!(px[3], 255);
    }

    #[test]
    fn plain_rgb_normal_passes_through_without_scalars() {
        let tex = RgtTexture {
            width: 4,
            height: 4,
            format: RgtPixelFormat::Rgba8,
            data: [128u8, 128, 255, 255].repeat(16),
        };
        let un = unpack_normal_map(&tex);
        assert!(un.specular.is_none() && un.gloss.is_none());
        assert_eq!(&un.normal_rgba[0..4], &[128, 128, 255, 255]);
    }

    #[test]
    fn cavity_darkens_grooves_and_leaves_flat_and_ridges_lit() {
        // 32×32 map: a vertical groove at x=16 (normals tilt toward the groove centre).
        let (w, h) = (32usize, 32usize);
        let mut groove = vec![0u8; w * h * 4];
        let mut ridge = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let d = x as i32 - 16;
                let tilt = if d.abs() <= 2 {
                    -(d as f32) * 0.25
                } else {
                    0.0
                };
                let enc = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
                let z = (1.0 - tilt * tilt).sqrt();
                let i = (y * w + x) * 4;
                // Valley: left wall faces +X, right wall faces -X.
                groove[i..i + 4].copy_from_slice(&[enc(tilt), enc(0.0), enc(z), 255]);
                ridge[i..i + 4].copy_from_slice(&[enc(-tilt), enc(0.0), enc(z), 255]);
            }
        }
        let g = cavity_occlusion(&groove, w as u32, h as u32, 0.5);
        let r = cavity_occlusion(&ridge, w as u32, h as u32, 0.5);
        let centre = 8 * w + 16;
        let flat = 8 * w + 4;
        assert!(g[centre] < 230, "groove should darken, got {}", g[centre]);
        assert_eq!(g[flat], 255, "flat area stays unoccluded");
        assert_eq!(r[centre], 255, "ridges never darken");
    }

    #[test]
    fn orm_caps_resolution_and_packs_channels() {
        let (w, h) = (8u32, 4u32);
        let spec = vec![8u8; 32];
        let gloss = vec![66u8; 32];
        let occ = vec![200u8; 32];
        let orm = build_orm(w, h, &spec, &gloss, Some(&occ), 4);
        assert_eq!((orm.width, orm.height), (4, 2));
        let (r, m) = spec_gloss_to_roughness_metallic(8, 66);
        assert_eq!(orm.rgba[0], 200);
        assert!((i32::from(orm.rgba[1]) - (r * 255.0).round() as i32).abs() <= 1);
        assert!((i32::from(orm.rgba[2]) - (m * 255.0).round() as i32).abs() <= 1);
        assert_eq!(orm.rgba[3], 255);
    }

    #[test]
    fn orm_from_normal_map_prefers_packed_then_explicit_then_default() {
        let flat = |spec: Option<Vec<u8>>, gloss: Option<Vec<u8>>| UnpackedNormalMap {
            width: 4,
            height: 4,
            normal_rgba: [128u8, 128, 255, 255].repeat(16),
            specular: spec,
            gloss,
        };
        let packed = orm_from_normal_map(
            &flat(Some(vec![250; 16]), Some(vec![230; 16])),
            None,
            None,
            64,
            0.3,
        );
        let explicit = orm_from_normal_map(
            &flat(None, None),
            Some(&[250; 16]),
            Some(&[230; 16]),
            64,
            0.3,
        );
        let default = orm_from_normal_map(&flat(None, None), None, None, 64, 0.3);
        assert_eq!(packed.rgba, explicit.rgba);
        assert!(packed.rgba[2] > 200, "bright glossy spec is metal");
        assert!(default.rgba[2] < 10, "satin default is dielectric");
        assert!(default.rgba[1] > packed.rgba[1], "default is rougher");
        assert!(
            default.rgba.as_chunks::<4>().0.iter().all(|p| p[0] >= 250),
            "flat normals have no cavity"
        );
    }
}
