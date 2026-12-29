//! Meshes of the rounds in the air (BUG-266): smooth tapered shells, mortar bombs and rockets,
//! and retail `.rgm` shells where they exist.

use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_asset::RenderAssetUsages;
use poz2_vfs::Vfs;

/// Retail on-map howitzer shell (`aef_artillery_203mm_b4`, 118 vertices, textured): the
/// on-map `shell_artillery_onmap` / `aef_shell` / `tiger_upgrade_shell` the retail
/// projectiles name are 20-vertex pyramids, so the M8 Scott, field-gun and tank lob shells
/// borrow this proper round.
pub const RETAIL_GUN_SHELL_RGM: &str =
    "data/art/armies/aef/projectiles/aef_artillery_203mm_b4/aef_artillery_203mm_b4.rgm";
/// Retail off-map heavy shell (`aef_offmap_artillery`, 135 vertices): too coarse to fly in
/// view, so [`artillery_shell_mesh`] is drawn instead (BUG-481, M84b).
#[cfg(test)]
pub const RETAIL_HEAVY_SHELL_RGM: &str =
    "data/art/armies/aef/projectiles/aef_offmap_artillery/aef_offmap_artillery.rgm";
/// Retail finned mortar bomb (`shell_mortar_medium`, 139 vertices).
pub const RETAIL_MORTAR_SHELL_RGM: &str =
    "data/art/armies/common/projectiles/shell_mortar_medium/shell_mortar_medium.rgm";
/// Retail Katyusha rocket (`aef_katyusha_rocket`, 76 vertices).
#[cfg(test)]
pub const RETAIL_ROCKET_RGM: &str = "data/art/armies/aef/projectiles/aef_katyusha_rocket/aef_katyusha_rocket.rgm";

/// Drawn length (m) of each munition. M75 (BUG-416): about the retail round's own size
/// times [`crate::ordnance_models::ORDNANCE_DRAWN_SCALE`]; the M68 rounds were ~2.5x real
/// and read as fat, blurry stand-ins (the 82 mm bomb 0.62 m, the Katyusha rocket 3 m).
pub const DRAWN_GUN_SHELL_LEN_M: f32 = 0.7;
pub const DRAWN_HEAVY_SHELL_LEN_M: f32 = 0.9;
pub const DRAWN_MORTAR_SHELL_LEN_M: f32 = 0.46;
pub const DRAWN_ROCKET_LEN_M: f32 = 2.1;

/// A smooth body of revolution around local Z with its nose on `-Z` (the way a projectile
/// root `look_to`s its flight), from a profile of `(z, radius)` points listed nose first.
/// `segments` facets around the axis, smooth normals, caps where the radius is non-zero.
pub fn lathe_mesh(profile: &[(f32, f32)], segments: u32) -> Mesh {
    let seg = segments.max(6);
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let n = profile.len();
    // Smooth profile normals (in the (r, z) plane).
    let prof_normal = |i: usize| -> Vec2 {
        let a = profile[i.saturating_sub(1)];
        let b = profile[(i + 1).min(n - 1)];
        let t = Vec2::new(b.0 - a.0, b.1 - a.1);
        // Outward normal of the silhouette: rotate the tangent (dz, dr) by -90 deg.
        Vec2::new(-t.y, t.x).normalize_or(Vec2::Y)
    };
    for (i, &(z, r)) in profile.iter().enumerate() {
        let pn = prof_normal(i);
        for s in 0..=seg {
            let a = s as f32 / seg as f32 * std::f32::consts::TAU;
            let (sa, ca) = a.sin_cos();
            positions.push([ca * r, sa * r, z]);
            // `pn.x` is along z, `pn.y` along the radius.
            normals.push(Vec3::new(ca * pn.y, sa * pn.y, pn.x).normalize_or(Vec3::Z).to_array());
            uvs.push([s as f32 / seg as f32, i as f32 / (n - 1).max(1) as f32]);
        }
    }
    let ring = seg + 1;
    for i in 0..n.saturating_sub(1) {
        for s in 0..seg {
            let a = i as u32 * ring + s;
            let b = a + ring;
            indices.extend_from_slice(&[a, a + 1, b, b, a + 1, b + 1]);
        }
    }
    // Flat caps on an open end.
    for (end, nz) in [(0usize, -1.0f32), (n - 1, 1.0)] {
        let (z, r) = profile[end];
        if r <= 1.0e-4 {
            continue;
        }
        let centre = positions.len() as u32;
        positions.push([0.0, 0.0, z]);
        normals.push([0.0, 0.0, nz]);
        uvs.push([0.5, 0.5]);
        let start = positions.len() as u32;
        for s in 0..=seg {
            let a = s as f32 / seg as f32 * std::f32::consts::TAU;
            positions.push([a.cos() * r, a.sin() * r, z]);
            normals.push([0.0, 0.0, nz]);
            uvs.push([0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()]);
        }
        for s in 0..seg {
            if nz < 0.0 {
                indices.extend_from_slice(&[centre, start + s + 1, start + s]);
            } else {
                indices.extend_from_slice(&[centre, start + s, start + s + 1]);
            }
        }
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// An ogive (tangent-arc) nose from the tip at `z0` back to full radius `r` over `len`.
fn ogive(z0: f32, len: f32, r: f32, steps: usize) -> Vec<(f32, f32)> {
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            // Smooth tangent ogive: radius grows as sqrt-like then flattens.
            let rr = r * (1.0 - (1.0 - t).powi(2)).sqrt().min(1.0) * (0.15 + 0.85 * t.powf(0.35)).min(1.0);
            (z0 + len * t, rr.max(if i == 0 { 0.0 } else { r * 0.04 }))
        })
        .collect()
}

/// Profile of a high-explosive gun shell `len` m long (nose on `-Z`): pointed ogive,
/// bourrelet, body, copper driving band, boat-tail base.
pub fn gun_shell_profile(len: f32) -> Vec<(f32, f32)> {
    let r = len * 0.1;
    let z0 = -len * 0.5;
    let mut p = ogive(z0, len * 0.38, r, 10);
    let zb = z0 + len * 0.38;
    p.extend_from_slice(&[
        (zb + len * 0.40, r),
        (zb + len * 0.41, r * 1.09),
        (zb + len * 0.47, r * 1.09),
        (zb + len * 0.48, r),
        (z0 + len * 0.94, r * 0.9),
        (z0 + len, r * 0.78),
    ]);
    p
}

/// Facets around the heavy artillery shell (BUG-481, M84b): round at any zoom.
pub const ARTILLERY_SHELL_SEGMENTS: u32 = 64;
/// The outline of a heavy shell: its length in calibres, how much of that is fuze, how wide the
/// ogive starts and how full it is (1 a plain arc, less is blunter).
#[derive(Clone, Copy)]
struct ShellNose {
    calibres: f32,
    fuze: f32,
    lip: f32,
    round: f32,
}
/// A field howitzer's (a 25-pounder HE shell is 4.4 calibres).
const LONG_NOSE: ShellNose = ShellNose { calibres: 4.4, fuze: 0.12, lip: 0.36, round: 1.0 };
/// #132: an assault gun's high explosive: stubby, round-shouldered, with a short fuze.
const BLUNT_NOSE: ShellNose = ShellNose { calibres: 3.3, fuze: 0.07, lip: 0.5, round: 0.6 };

/// A finish of the heavy artillery shell, as `[r, g, b]` in sRGB.
type ShellFinish = [f32; 3];
const FINISH_BRASS: ShellFinish = [0.83, 0.66, 0.33];
const FINISH_OLIVE_STEEL: ShellFinish = [0.37, 0.39, 0.27];
const FINISH_COPPER: ShellFinish = [0.80, 0.52, 0.29];
const FINISH_BARE_STEEL: ShellFinish = [0.55, 0.55, 0.53];

/// The heavy artillery shell `len` m long, nose first on `-Z`: a brass nose fuze, the long
/// olive-steel ogive and body, a bare-steel bourrelet, the copper driving band and a
/// boat-tailed base. `(z, radius, finish)`; a repeated point is a hard edge between two
/// finishes.
fn artillery_shell_profile(len: f32, nose: ShellNose) -> Vec<(f32, f32, ShellFinish)> {
    let r = len / nose.calibres * 0.5;
    let z = |t: f32| (t - 0.5) * len;
    let mut p = Vec::new();
    // The fuze: a rounded tip and a short cone with a flat lip.
    let fuze = nose.fuze / 0.12;
    for (t, k) in [(0.0, 0.0), (0.004, 0.07), (0.012, 0.115), (0.024, 0.15), (0.09, 0.30), (0.115, 0.34), (0.12, 0.34)] {
        p.push((z(t * fuze), r * k * nose.lip / 0.36, FINISH_BRASS));
    }
    // The ogive: a circular arc from the fuze's lip to the bourrelet, tangent to the body.
    let shoulder = 0.47;
    for i in 0..=16 {
        let u = i as f32 / 16.0;
        let k = nose.lip + (1.0 - nose.lip) * (1.0 - (1.0 - u) * (1.0 - u)).powf(nose.round);
        p.push((z(nose.fuze + (shoulder - nose.fuze) * u), r * k, FINISH_OLIVE_STEEL));
    }
    let mut band = |from: f32, to: f32, k: f32, finish: ShellFinish| {
        p.push((z(from), r * k, finish));
        p.push((z(to), r * k, finish));
    };
    band(0.47, 0.50, 1.02, FINISH_BARE_STEEL);
    band(0.50, 0.80, 0.985, FINISH_OLIVE_STEEL);
    band(0.80, 0.86, 1.06, FINISH_COPPER);
    band(0.86, 0.90, 0.985, FINISH_OLIVE_STEEL);
    p.push((z(0.90), r * 0.985, FINISH_BARE_STEEL));
    p.push((z(0.99), r * 0.86, FINISH_BARE_STEEL));
    p.push((z(1.0), r * 0.82, FINISH_BARE_STEEL));
    p
}

/// BUG-481 (M84b): the heavy artillery shell (25-pounder, 105 mm, off-map howitzers),
/// smooth, with its finishes in the vertex colours ([`artillery_shell_material`]).
pub fn artillery_shell_mesh(len: f32) -> Mesh {
    finished_shell_mesh(&artillery_shell_profile(len, LONG_NOSE))
}

/// #132: the blunt high-explosive shell a tank or an assault gun fires.
pub fn blunt_shell_mesh(len: f32) -> Mesh {
    finished_shell_mesh(&artillery_shell_profile(len, BLUNT_NOSE))
}

fn finished_shell_mesh(profile: &[(f32, f32, ShellFinish)]) -> Mesh {
    let outline: Vec<(f32, f32)> = profile.iter().map(|&(z, r, _)| (z, r)).collect();
    let mut mesh = lathe_mesh(&outline, ARTILLERY_SHELL_SEGMENTS);
    let linear = |c: ShellFinish| Color::srgb(c[0], c[1], c[2]).to_linear().to_f32_array();
    let ring = ARTILLERY_SHELL_SEGMENTS as usize + 1;
    let mut colors: Vec<[f32; 4]> =
        profile.iter().flat_map(|&(_, _, c)| std::iter::repeat_n(linear(c), ring)).collect();
    // What is left is the flat cap on the base.
    colors.resize(mesh.count_vertices(), linear(FINISH_BARE_STEEL));
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh
}

/// The heavy artillery shell's material: polished metal tinted by the mesh's own colours.
pub fn artillery_shell_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        metallic: 0.6,
        perceptual_roughness: 0.3,
        reflectance: 0.55,
        ..default()
    }
}

/// Profile of a finned mortar bomb `len` m long: teardrop body tapering to the tail boom.
pub fn mortar_shell_profile(len: f32) -> Vec<(f32, f32)> {
    let r = len * 0.17;
    let z0 = -len * 0.5;
    let mut p = ogive(z0, len * 0.3, r, 8);
    p.extend_from_slice(&[
        (z0 + len * 0.42, r),
        (z0 + len * 0.62, r * 0.55),
        (z0 + len * 0.66, r * 0.26),
        (z0 + len, r * 0.24),
    ]);
    p
}

/// Profile of an artillery rocket `len` m long: blunt warhead, long motor tube, nozzle.
pub fn rocket_profile(len: f32) -> Vec<(f32, f32)> {
    let r = len * 0.045;
    let z0 = -len * 0.5;
    let mut p = ogive(z0, len * 0.12, r * 1.35, 8);
    p.extend_from_slice(&[
        (z0 + len * 0.24, r * 1.35),
        (z0 + len * 0.27, r),
        (z0 + len * 0.95, r),
        (z0 + len, r * 0.82),
    ]);
    p
}

/// Facets around a lathe munition: smooth at RTS zoom.
pub const MUNITION_LATHE_SEGMENTS: u32 = 28;

/// A retail projectile `.rgm` as one drawn munition mesh: every submesh merged, centred
/// on its long (Z) axis, scaled to `target_len` m and turned nose to `-Z` (the way a
/// projectile root `look_to`s its flight). The nose is the narrower end. `None` for a
/// model with no geometry.
pub fn munition_mesh_from_rgm(model: &poz2_art::RgmModel, target_len: f32) -> Option<Mesh> {
    let mut pos: Vec<Vec3> = Vec::new();
    let mut nrm: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    for sub in &model.submeshes {
        if sub.indices.len() < 3 || sub.positions.is_empty() {
            continue;
        }
        let base = pos.len() as u32;
        let pivot = Vec3::from_array(sub.pivot);
        for (i, p) in sub.positions.iter().enumerate() {
            pos.push(Vec3::from_array(*p) + pivot);
            nrm.push(sub.normals.get(i).map_or(Vec3::Y, |n| Vec3::from_array(*n)));
            uvs.push(sub.uvs.get(i).copied().unwrap_or_default());
        }
        idx.extend(sub.indices.iter().filter(|&&i| (i as usize) < sub.positions.len()).map(|i| i + base));
    }
    if idx.len() < 3 {
        return None;
    }
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in &pos {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let len = hi.z - lo.z;
    if len < 1.0e-3 {
        return None;
    }
    let centre = (lo + hi) * 0.5;
    let end_radius = |front: bool| {
        pos.iter()
            .filter(|p| if front { p.z >= hi.z - len * 0.08 } else { p.z <= lo.z + len * 0.08 })
            .map(|p| Vec2::new(p.x - centre.x, p.y - centre.y).length())
            .fold(0.0f32, f32::max)
    };
    // Retail noses sit on +Z; flip (180 deg about Y) whenever the +Z end is the narrow one.
    let flip = end_radius(true) <= end_radius(false);
    let k = target_len / len;
    let turn = |v: Vec3| if flip { Vec3::new(-v.x, v.y, -v.z) } else { v };
    let positions: Vec<[f32; 3]> = pos.iter().map(|p| (turn(*p - centre) * k).to_array()).collect();
    let normals: Vec<[f32; 3]> = nrm.iter().map(|n| turn(*n).normalize_or(Vec3::Y).to_array()).collect();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(idx));
    Some(mesh)
}

/// The four drawn munition bodies: retail gun shell and mortar bomb where the install has
/// them, smooth lathe rounds otherwise. `retail` counts the retail ones (for the log).
pub struct MunitionMeshes {
    pub gun_shell: Mesh,
    pub heavy_shell: Mesh,
    pub mortar_shell: Mesh,
    pub rocket: Mesh,
    pub retail: usize,
}

/// BUG-266: build [`MunitionMeshes`] from the mounted install (or lathes without one).
pub fn build_munition_meshes(vfs: Option<&Vfs>) -> MunitionMeshes {
    let mut retail = 0;
    let mut pick = |path: &str, len: f32, lathe: fn(f32) -> Vec<(f32, f32)>| {
        let from_retail = vfs
            .and_then(|v| v.read(path).ok())
            .and_then(|b| poz2_art::RgmModel::parse(&b).ok())
            .and_then(|m| munition_mesh_from_rgm(&m, len));
        match from_retail {
            Some(m) => {
                retail += 1;
                m
            }
            None => lathe_mesh(&lathe(len), MUNITION_LATHE_SEGMENTS),
        }
    };
    let gun_shell = pick(RETAIL_GUN_SHELL_RGM, DRAWN_GUN_SHELL_LEN_M, gun_shell_profile);
    let mortar_shell = pick(RETAIL_MORTAR_SHELL_RGM, DRAWN_MORTAR_SHELL_LEN_M, mortar_shell_profile);
    // BUG-481 (M84b): retail's 135-vertex heavy shell read as a low-poly lump in flight.
    let heavy_shell = artillery_shell_mesh(DRAWN_HEAVY_SHELL_LEN_M);
    // The Katyusha / Panzerwerfer body stays a clean lathe rocket: retail rockets are
    // 76-310 vertex placeholders under their exhaust sprites.
    let rocket = lathe_mesh(&rocket_profile(DRAWN_ROCKET_LEN_M), MUNITION_LATHE_SEGMENTS);
    MunitionMeshes { gun_shell, heavy_shell, mortar_shell, rocket, retail }
}

/// Bright machined steel for a flying munition: it catches the light against the ground.
pub fn munition_steel_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb(0.42, 0.42, 0.38),
        metallic: 0.88,
        perceptual_roughness: 0.32,
        reflectance: 0.55,
        ..default()
    }
}

/// Where a lathe rocket's exhaust flame sits (local, behind the tail on `+Z`).
pub fn rocket_tail_local() -> Vec3 {
    Vec3::Z * (DRAWN_ROCKET_LEN_M * 0.5 + 0.12)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_font::tests::retail_vfs;

    #[test]
    fn bug266_without_an_install_every_munition_is_a_smooth_lathe_round() {
        let built = build_munition_meshes(None);
        assert_eq!(built.retail, 0);
        for m in [&built.gun_shell, &built.heavy_shell, &built.mortar_shell, &built.rocket] {
            assert!(m.indices().unwrap().len() / 3 >= 300);
        }
        assert!(rocket_tail_local().z > DRAWN_ROCKET_LEN_M * 0.5);
    }

    #[test]
    fn bug266_lathe_munitions_are_smooth_tapered_rounds() {
        for (profile, len) in [
            (gun_shell_profile(DRAWN_GUN_SHELL_LEN_M), DRAWN_GUN_SHELL_LEN_M),
            (mortar_shell_profile(DRAWN_MORTAR_SHELL_LEN_M), DRAWN_MORTAR_SHELL_LEN_M),
            (rocket_profile(DRAWN_ROCKET_LEN_M), DRAWN_ROCKET_LEN_M),
        ] {
            // Nose (radius ~0) on -Z, full length, monotone along Z.
            assert!(profile[0].1 < 1e-3 && profile[0].0 < 0.0);
            let span = profile.last().unwrap().0 - profile[0].0;
            assert!((span - len).abs() < 1e-3, "{span} vs {len}");
            assert!(profile.windows(2).all(|w| w[1].0 >= w[0].0));
            // A real taper: the nose third is narrower than the body.
            let rmax = profile.iter().map(|p| p.1).fold(0.0, f32::max);
            assert!(profile[2].1 < rmax * 0.9);
            let mesh = lathe_mesh(&profile, MUNITION_LATHE_SEGMENTS);
            let tris = mesh.indices().unwrap().len() / 3;
            assert!(tris >= 300, "smooth, not a 20-vertex pyramid: {tris} tris");
            let pos = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().len();
            assert!(pos > 100);
            let nrm = mesh.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap().len();
            assert_eq!(pos, nrm);
        }
    }

    /// BUG-481: the heavy artillery shell is a round, high-poly 25-pounder: 4.4 calibres
    /// long, brass fuze on the nose, olive steel body, copper driving band as its widest
    /// part, every vertex coloured and every normal pointing outward.
    #[test]
    fn bug481_heavy_shell_is_a_smooth_brass_and_olive_round() {
        use bevy::render::mesh::VertexAttributeValues as V;
        let len = DRAWN_HEAVY_SHELL_LEN_M;
        let mesh = build_munition_meshes(None).heavy_shell;
        let tris = mesh.indices().unwrap().len() / 3;
        assert!((3_000..=6_000).contains(&tris), "{tris} triangles");
        let (Some(V::Float32x3(pos)), Some(V::Float32x3(nrm)), Some(V::Float32x4(col))) = (
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
            mesh.attribute(Mesh::ATTRIBUTE_COLOR),
        ) else {
            panic!("positions, normals and colours");
        };
        assert!(pos.len() == nrm.len() && pos.len() == col.len());
        let radius = |v: &[f32; 3]| v[0].hypot(v[1]);
        let widest = pos.iter().map(radius).fold(0.0, f32::max);
        let calibres = len / (2.0 * widest);
        assert!((3.9..=4.6).contains(&calibres), "{calibres} calibres long");
        let near = |c: &[f32; 4], f: ShellFinish| {
            let want = Color::srgb(f[0], f[1], f[2]).to_linear().to_f32_array();
            c.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-4)
        };
        for ((p, n), c) in pos.iter().zip(nrm).zip(col) {
            assert!((Vec3::from_array(*n).length() - 1.0).abs() < 1e-3);
            let out = n[0] * p[0] + n[1] * p[1];
            assert!(out >= -1e-5, "normal {n:?} at {p:?} points outward");
            if p[2] < -len * 0.45 {
                assert!(near(c, FINISH_BRASS), "brass nose");
            }
            if radius(p) > widest * 0.99 {
                assert!(near(c, FINISH_COPPER), "the driving band is the widest part");
            }
        }
        assert!(col.iter().filter(|c| near(c, FINISH_OLIVE_STEEL)).count() * 2 > col.len(), "olive steel body");
        let mat = artillery_shell_material();
        assert!(mat.metallic > 0.5 && mat.perceptual_roughness < 0.4 && mat.base_color == Color::WHITE);
    }

    /// BUG-266 live: the retail on-map shell models are 20-vertex pyramids (why the M8's
    /// round looked like an octahedron); the howitzer, heavy, mortar and rocket meshes the
    /// render uses instead are real rounds.
    #[test]
    fn bug266_live_retail_munition_meshes() {
        let Some(vfs) = retail_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let verts = |p: &str| -> usize {
            poz2_art::RgmModel::parse(&vfs.read(p).expect(p)).expect(p).submeshes.iter().map(|s| s.positions.len()).sum()
        };
        assert!(verts("data/art/armies/common/projectiles/shell_artillery_onmap/shell_artillery_onmap.rgm") <= 24);
        for (p, min) in [(RETAIL_GUN_SHELL_RGM, 100), (RETAIL_HEAVY_SHELL_RGM, 120), (RETAIL_MORTAR_SHELL_RGM, 120), (RETAIL_ROCKET_RGM, 70)] {
            assert!(verts(p) >= min, "{p}");
        }
        // Built for the game: gun shell and mortar bomb retail, the heavy shell our own
        // (BUG-481), each its drawn length, nose on -Z.
        let built = build_munition_meshes(Some(&vfs));
        assert_eq!(built.retail, 2);
        for (mesh, len) in [
            (&built.gun_shell, DRAWN_GUN_SHELL_LEN_M),
            (&built.heavy_shell, DRAWN_HEAVY_SHELL_LEN_M),
            (&built.mortar_shell, DRAWN_MORTAR_SHELL_LEN_M),
        ] {
            let Some(bevy::render::mesh::VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
                panic!("positions");
            };
            let (zmin, zmax) = p.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v[2]), b.max(v[2])));
            assert!(((zmax - zmin) - len).abs() < 1e-3, "length {} vs {len}", zmax - zmin);
            let r_at = |front: bool| {
                p.iter()
                    .filter(|v| if front { v[2] <= zmin + len * 0.08 } else { v[2] >= zmax - len * 0.08 })
                    .map(|v| (v[0] * v[0] + v[1] * v[1]).sqrt())
                    .fold(0.0f32, f32::max)
            };
            assert!(r_at(true) < r_at(false), "nose (narrow end) on -Z");
        }
    }
}
