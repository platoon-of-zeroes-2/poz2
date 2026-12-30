pub mod bcn;
pub mod gfx;
pub mod gfx_font;
pub mod pbr;
pub mod rga;
pub mod rgm;
pub mod rgo;
pub mod rgt;
pub mod stamp;

use std::collections::HashMap;

use poz2_rgd::{RgdFile, RgdValue};
use poz2_vfs::{Vfs, normalize_vfs_path};

pub use gfx::{GfxIconAtlas, GfxScale9Grid, GfxSpriteLayout, GfxSpritePlacement, RgbaIcon};
pub use gfx_font::{GfxFont, find_gfx_font, load_gfx_fonts, parse_gfx_fonts};
pub use rga::{RgaArchive, RgaChannel, RgaClip, normalize_clip_name};
pub use rgm::{
    MeshPartKind, RgmBone, RgmDecalSheet, RgmMaterial, RgmModel, RgmPaletteBone, RgmStrip, RgmSubmesh,
    reflect_submesh_to_engine, rgm_strips, strip_lod_level,
};
pub use rgo::{
    BUILDING_VARIATION, RgoAnimator, RgoCondition, RgoDefaultStrips, RgoMeshSet, RgoRest, parse_rgo_default_strips,
    parse_rgo_mesh_sets, parse_rgo_strips_in_variation,
};
pub use rgt::{RgtPixelFormat, RgtTexture};
pub use stamp::Stamp;

#[derive(Debug, thiserror::Error)]
pub enum ArtError {
    #[error("VFS error: {0}")]
    Vfs(#[from] poz2_vfs::VfsError),
    #[error("Chunky error: {0}")]
    Chunky(#[from] poz2_chunky::ChunkyError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid RGT texture: {0}")]
    InvalidRgt(String),
    #[error("invalid RGM model: {0}")]
    InvalidRgm(String),
    #[error("invalid RGA animation: {0}")]
    InvalidRga(String),
}

pub type Result<T> = std::result::Result<T, ArtError>;

// ---------------------------------------------------------------------------
// Handedness: retail art is left-handed (D3D), Bevy is right-handed.
// ---------------------------------------------------------------------------
//
// The map loads with the world reflection `S_z = diag(1, 1, -1)` (`z_engine = -z_relic`,
// `poz2_map::relic_entity_to_engine`). Model space takes the reflection
// `S_x = diag(-1, 1, 1)`, which is `S_z` followed by a fixed half turn about `Y`
// (`S_x = R_y(π) · S_z`). Both un-mirror the art (any single reflection turns a
// left-handed model into its right-handed twin); `S_x` keeps a model's front on local
// `+Z`, so the sim's `(sin yaw, cos yaw)` headings and every
// `Quat::from_rotation_y(yaw)` in the renderer keep pointing models forward.
//
// Every model-space quantity is conjugated by the same `S_x`, applied once at load:
//
// * points and normals: `v' = S v` (negate `x`);
// * triangles: `[a, b, c] -> [a, c, b]`, since a reflection reverses winding, so
//   `Face::Back` culling keeps the outside faces;
// * rotations: `R' = S R S`, quaternion `(x, y, z, w) -> (x, -y, -z, w)`;
// * affine 4x4 matrices: `M' = S M S` (bind, inverse bind, bone transforms).
//
// Conjugation keeps every product consistent: `S (M v) = (S M S)(S v)` and
// `S (M N) S = (S M S)(S N S)`, so a skinned vertex `M_bone · M_inv_bind · v` comes out
// as `S` of the relic result.

/// Model-space reflection signs `S_x = diag(-1, 1, 1)` (see the module notes above).
pub const MODEL_REFLECTION: [f32; 3] = [-1.0, 1.0, 1.0];

/// A relic model-space point, direction or normal in engine model space (`S v`).
pub fn relic_vec3_to_engine(v: [f32; 3]) -> [f32; 3] {
    [
        v[0] * MODEL_REFLECTION[0],
        v[1] * MODEL_REFLECTION[1],
        v[2] * MODEL_REFLECTION[2],
    ]
}

/// A relic unit quaternion `[x, y, z, w]` conjugated into engine model space
/// (`S R S`). For a reflection `S`, `S R(axis, θ) S = R(-S·axis, θ)` (`det S = -1`), so
/// the vector part becomes `-S·(x, y, z)` and `w` is unchanged: `(x, -y, -z, w)`.
pub fn relic_quat_to_engine(q: [f32; 4]) -> [f32; 4] {
    [
        -q[0] * MODEL_REFLECTION[0],
        -q[1] * MODEL_REFLECTION[1],
        -q[2] * MODEL_REFLECTION[2],
        q[3],
    ]
}

/// A relic 4x4 matrix in column-major layout (`glam::Mat4::from_cols_array_2d`,
/// `cols[col][row]`) conjugated into engine model space: `M' = S M S` with
/// `S = diag(-1, 1, 1, 1)`, i.e. `M'[row i][col j] = s_i · M[i][j] · s_j`. Entries with
/// exactly one index on the reflected axis flip sign: row 0 of columns 1-3 (including
/// the translation's `x`) and rows 1-3 of column 0.
pub fn relic_mat4_cols_to_engine(m: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let s = [
        MODEL_REFLECTION[0],
        MODEL_REFLECTION[1],
        MODEL_REFLECTION[2],
        1.0,
    ];
    let mut out = m;
    for (col, column) in out.iter_mut().enumerate() {
        for (row, value) in column.iter_mut().enumerate() {
            *value *= s[row] * s[col];
        }
    }
    out
}

/// A relic triangle list rewound for the reflected model (`[a, b, c] -> [a, c, b]`).
pub fn relic_indices_to_engine(indices: &mut [u32]) {
    for tri in indices.as_chunks_mut::<3>().0 {
        tri.swap(1, 2);
    }
}

/// Fast index resolving CoH2 entity blueprint names (from SGB `EBPT`) to `.rgm` VFS paths.
pub struct BlueprintArtIndex {
    ebp_rgds: HashMap<String, String>,
    rgm_by_stem: HashMap<String, String>,
}

impl BlueprintArtIndex {
    pub fn build(vfs: &Vfs) -> Self {
        let mut ebp_rgds = HashMap::new();
        let mut rgm_by_stem = HashMap::new();

        for entry in vfs.iter() {
            let p = &entry.vfs_path;
            if p.starts_with("attrib/ebps/") && p.ends_with(".rgd") {
                if let Some(stem) = file_stem(p) {
                    ebp_rgds.entry(stem.to_string()).or_insert_with(|| p.clone());
                }
            } else if p.ends_with(".rgm")
                && let Some(stem) = file_stem(p) {
                    rgm_by_stem
                        .entry(stem.to_string())
                        .or_insert_with(|| p.clone());
                }
        }

        Self {
            ebp_rgds,
            rgm_by_stem,
        }
    }

    pub fn resolve_rgm_path(&self, vfs: &Vfs, ebp_name: &str) -> Option<String> {
        let key = ebp_name.to_ascii_lowercase();

        // 1. Resolve via EBP RGD's `entity_blueprint_ext.animator` (exact canonical path)
        if let Some(rgd_path) = self.ebp_rgds.get(&key)
            && let Ok(bytes) = vfs.read(rgd_path)
                && let Ok(rgd) = RgdFile::parse(&bytes)
                    && let Some(anim) = find_animator_in_rgd(&rgd.root) {
                        let norm = normalize_vfs_path(&anim);
                        let candidate = format!("data/art/{norm}.rgm");
                        if vfs.get(&candidate).is_some() {
                            return Some(candidate);
                        }
                    }

        // 2. Direct stem fallback for environment art props
        self.rgm_by_stem.get(&key).cloned()
    }

    /// Resolve a material texture path (e.g. `art\environment\...\oak_01_dif`) to a `.rgt` VFS path.
    pub fn resolve_rgt_path(vfs: &Vfs, tex_ref: &str) -> Option<String> {
        let cleaned = tex_ref
            .trim()
            .trim_start_matches("GENERIC:")
            .trim_start_matches("generic:")
            .trim_start_matches("Data:")
            .trim_start_matches("data:");
        let norm = normalize_vfs_path(cleaned);
        let with_ext = if norm.ends_with(".rgt") {
            norm
        } else {
            format!("{norm}.rgt")
        };
        if let Some(e) = vfs.get(&with_ext) {
            return Some(e.vfs_path.clone());
        }
        let prefixed = format!("data/{with_ext}");
        vfs.get(&prefixed).map(|e| e.vfs_path.clone())
    }
}

fn find_animator_in_rgd(table: &poz2_rgd::RgdTable) -> Option<String> {
    if let Some(val) = table.get("animator").and_then(RgdValue::as_str)
        && !val.is_empty() {
            return Some(val.to_string());
        }
    for entry in &table.entries {
        if let Some(sub) = entry.value.as_table()
            && let Some(found) = find_animator_in_rgd(sub) {
                return Some(found);
            }
    }
    None
}

fn file_stem(path: &str) -> Option<&str> {
    let fname = path.rsplit('/').next()?;
    fname.rsplit_once('.').map(|(stem, _)| stem)
}

#[cfg(test)]
mod handedness_tests {
    use super::*;

    type M4 = [[f32; 4]; 4];

    fn mat_mul(a: M4, b: M4) -> M4 {
        let mut out = [[0.0f32; 4]; 4];
        for (col, out_col) in out.iter_mut().enumerate() {
            for (row, value) in out_col.iter_mut().enumerate() {
                *value = (0..4).map(|k| a[k][row] * b[col][k]).sum();
            }
        }
        out
    }

    fn mat_point(m: M4, v: [f32; 3]) -> [f32; 3] {
        let p = [v[0], v[1], v[2], 1.0];
        let mut out = [0.0f32; 3];
        for (row, value) in out.iter_mut().enumerate() {
            *value = (0..4).map(|k| m[k][row] * p[k]).sum();
        }
        out
    }

    fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
        let [ax, ay, az, aw] = a;
        let [bx, by, bz, bw] = b;
        [
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        ]
    }

    fn quat_rotate(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
        let p = quat_mul(
            quat_mul(q, [v[0], v[1], v[2], 0.0]),
            [-q[0], -q[1], -q[2], q[3]],
        );
        [p[0], p[1], p[2]]
    }

    fn quat_to_mat3_cols(q: [f32; 4]) -> [[f32; 3]; 3] {
        [
            quat_rotate(q, [1.0, 0.0, 0.0]),
            quat_rotate(q, [0.0, 1.0, 0.0]),
            quat_rotate(q, [0.0, 0.0, 1.0]),
        ]
    }

    fn unit_quat(axis: [f32; 3], angle: f32) -> [f32; 4] {
        let len = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        let (s, c) = (angle * 0.5).sin_cos();
        [axis[0] / len * s, axis[1] / len * s, axis[2] / len * s, c]
    }

    fn affine(q: [f32; 4], t: [f32; 3]) -> M4 {
        let r = quat_to_mat3_cols(q);
        [
            [r[0][0], r[0][1], r[0][2], 0.0],
            [r[1][0], r[1][1], r[1][2], 0.0],
            [r[2][0], r[2][1], r[2][2], 0.0],
            [t[0], t[1], t[2], 1.0],
        ]
    }

    fn close3(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn det3(c: [[f32; 3]; 3]) -> f32 {
        let x = cross(c[1], c[2]);
        c[0][0] * x[0] + c[0][1] * x[1] + c[0][2] * x[2]
    }

    const SAMPLES: [[f32; 3]; 4] = [
        [1.0, 0.0, 0.0],
        [0.3, -1.2, 2.5],
        [-4.0, 0.5, 0.25],
        [0.0, 0.0, -3.0],
    ];

    /// `S (M v) == (S M S)(S v)` for affine 4x4 bone matrices, and conjugation keeps
    /// products: `S (A B) S == (S A S)(S B S)`.
    #[test]
    fn mat4_conjugation_commutes_with_points_and_products() {
        let a = affine(unit_quat([0.2, 1.0, -0.4], 0.9), [1.5, -0.25, 3.0]);
        let b = affine(unit_quat([-1.0, 0.3, 0.7], -2.1), [-0.5, 2.0, 0.125]);
        for m in [a, b, mat_mul(a, b)] {
            let m_e = relic_mat4_cols_to_engine(m);
            for v in SAMPLES {
                let lhs = relic_vec3_to_engine(mat_point(m, v));
                let rhs = mat_point(m_e, relic_vec3_to_engine(v));
                assert!(close3(lhs, rhs), "{lhs:?} vs {rhs:?}");
            }
        }
        let ab_e = relic_mat4_cols_to_engine(mat_mul(a, b));
        let a_e_b_e = mat_mul(relic_mat4_cols_to_engine(a), relic_mat4_cols_to_engine(b));
        for (x, y) in ab_e.iter().flatten().zip(a_e_b_e.iter().flatten()) {
            assert!((x - y).abs() < 1e-5);
        }
        // Conjugating twice is the identity.
        assert_eq!(relic_mat4_cols_to_engine(relic_mat4_cols_to_engine(a)), a);
    }

    /// `S (q v) == q' (S v)` with `q' = relic_quat_to_engine(q)`, and `q'` is the same
    /// rotation as the matrix conjugate `S R S` (a proper rotation, `det = +1`).
    #[test]
    fn quat_conjugation_matches_the_mirrored_rotation() {
        for (axis, angle) in [
            ([0.0, 1.0, 0.0], 0.7),
            ([1.0, 0.0, 0.0], -1.3),
            ([0.0, 0.0, 1.0], 2.9),
            ([0.4, -0.8, 0.45], 1.1),
        ] {
            let q = unit_quat(axis, angle);
            let q_e = relic_quat_to_engine(q);
            for v in SAMPLES {
                let lhs = relic_vec3_to_engine(quat_rotate(q, v));
                let rhs = quat_rotate(q_e, relic_vec3_to_engine(v));
                assert!(close3(lhs, rhs), "{axis:?} {angle}: {lhs:?} vs {rhs:?}");
            }
            let from_mat = relic_mat4_cols_to_engine(affine(q, [0.0; 3]));
            let r_e = quat_to_mat3_cols(q_e);
            for (col, column) in r_e.iter().enumerate() {
                assert!(close3(
                    *column,
                    [from_mat[col][0], from_mat[col][1], from_mat[col][2]]
                ));
            }
            assert!((det3(r_e) - 1.0).abs() < 1e-5, "proper rotation");
        }
        // A yaw about Y mirrors to the opposite yaw; front (+Z) stays front.
        let yaw = relic_quat_to_engine(unit_quat([0.0, 1.0, 0.0], 0.5));
        let expect = unit_quat([0.0, 1.0, 0.0], -0.5);
        assert!(yaw.iter().zip(expect).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    /// Rewound triangles of a reflected mesh face out along the reflected normals.
    #[test]
    fn rewound_triangles_keep_outward_normals() {
        // A relic triangle wound so its geometric normal agrees with its vertex
        // normal under relic's convention: n · ((b - a) x (c - a)) has a fixed sign.
        let tri = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.2], [0.1, 1.0, 0.4]];
        let geo = |p: [[f32; 3]; 3]| {
            let u = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
            let v = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
            cross(u, v)
        };
        let n = geo(tri);
        let mut idx = [0u32, 1, 2];
        relic_indices_to_engine(&mut idx);
        assert_eq!(idx, [0, 2, 1]);
        let tri_e = idx.map(|i| relic_vec3_to_engine(tri[i as usize]));
        let n_e = relic_vec3_to_engine(n);
        let g = geo(tri_e);
        let dot = g[0] * n_e[0] + g[1] * n_e[1] + g[2] * n_e[2];
        assert!(
            dot > 0.0,
            "rewound face normal {g:?} points along mirrored normal {n_e:?}"
        );
        // Without the rewind the face would point inward.
        let g_raw = geo(tri.map(relic_vec3_to_engine));
        assert!(g_raw[0] * n_e[0] + g_raw[1] * n_e[1] + g_raw[2] * n_e[2] < 0.0);
    }

    /// Model space mirrors across X: front (+Z) and up (+Y) stay, left and right swap.
    #[test]
    fn model_reflection_keeps_the_front_on_plus_z() {
        assert_eq!(relic_vec3_to_engine([0.0, 0.0, 2.0]), [0.0, 0.0, 2.0]);
        assert_eq!(relic_vec3_to_engine([0.0, 1.5, 0.0]), [0.0, 1.5, 0.0]);
        assert_eq!(relic_vec3_to_engine([0.75, 0.0, 0.0]), [-0.75, 0.0, 0.0]);
    }
}
