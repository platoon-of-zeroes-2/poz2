//! Capture points in the base game's own art.
//!
//! * [`PointArt`]: the retail point models (`gameplay/resource_points/*`, the victory
//!   point tower) and their flag cloths, read from the player's install. Retail flies a
//!   plain cloth: blue for your team, dark red for the enemy, canvas while neutral.
//! * [`meter_ring_rgba`]: the capture meter of `_StrategicPointDecorator`. Retail reveals a
//!   half-ring sprite with a turning mask, so the meter is a ring that fills clockwise from
//!   the top, not a bar.
//!
//! Nothing is bundled: without an install the procedural mast and pennant of `main.rs`
//! stand in, and the ring is drawn in code.

use std::collections::HashMap;
use std::f32::consts::TAU;

use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use bevy::render::mesh::{Indices, PrimitiveTopology};
use bevy::render::render_asset::RenderAssetUsages;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use poz2_art::{RgbaIcon, RgmModel, RgmSubmesh};
use poz2_sim::{CapturePoint, PointId, PointKind};
use poz2_vfs::Vfs;

/// Whose cloth a point flies, from the local player's seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FlagSide {
    Neutral,
    Friendly,
    Enemy,
}

impl FlagSide {
    pub(crate) const ALL: [Self; 3] = [Self::Neutral, Self::Friendly, Self::Enemy];

    /// The holder decides, or on a neutral point the team taking it.
    pub(crate) fn of(pt: &CapturePoint, local_team: u8) -> Self {
        match pt.owner_team.or(pt.capturing_team) {
            Some(t) if t == local_team => Self::Friendly,
            Some(_) => Self::Enemy,
            None => Self::Neutral,
        }
    }

    /// Strip names in `flags.rgm` and `victorypoint.rgm` (retail's spelling).
    fn strip(self, victory: bool) -> &'static str {
        match (self, victory) {
            (Self::Neutral, false) => "neutral",
            (Self::Friendly, false) => "flag",
            (Self::Enemy, false) => "enemy_flag",
            (Self::Neutral, true) => "geo_neutrallflag",
            (Self::Friendly, true) => "geo_greenflag",
            (Self::Enemy, true) => "geo_redflag",
        }
    }
}

const FLAGS_RGM: &str = "data/art/gameplay/resource_points/flags/flags.rgm";

pub(crate) const POINT_KINDS: [PointKind; 4] =
    [PointKind::Strategic, PointKind::Fuel, PointKind::Munition, PointKind::Victory];

fn kind_index(kind: PointKind) -> usize {
    POINT_KINDS.iter().position(|k| *k == kind).unwrap_or(0)
}

/// The retail model of a point kind.
pub(crate) fn point_rgm(kind: PointKind) -> &'static str {
    match kind {
        PointKind::Strategic => "data/art/gameplay/resource_points/null/null.rgm",
        PointKind::Fuel => "data/art/gameplay/resource_points/resource_point_fuel/resource_point_fuel.rgm",
        PointKind::Munition => {
            "data/art/gameplay/resource_points/resource_point_munitions/resource_point_munitions.rgm"
        }
        PointKind::Victory => "data/art/gameplay/bonus_points/victorypoint/victorypoint.rgm",
    }
}

/// Parts of the standing point: not its broken masts, the ropes of the half-built state,
/// the cloths (hoisted on their own), nor the 6.5 m ring of wire round the victory point,
/// which soldiers here would walk straight through.
fn standing_strip(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let broken_mast = n.contains("dmg") && n.contains("pole");
    !(broken_mast || n.starts_with("uncaptured") || n.ends_with("flag") || n == "geo_barbedwire")
}

/// Top of a point's mast over the ground (m), where its badge floats.
pub(crate) fn point_top_m(kind: PointKind) -> f32 {
    if kind == PointKind::Victory { 12.65 } else { 10.98 }
}

/// Frames of one wave through a cloth, and how fast they play.
///
/// M82: 64 frames at 60 a second. The wave still takes about a second to run down the
/// cloth (it was 12 frames at 11 a second, 1.09 s), but the cloth now moves on every
/// display frame instead of snapping to a new shape eleven times a second.
pub(crate) const WAVE_FRAMES: usize = 64;
pub(crate) const WAVE_FPS: f32 = 60.0;

/// The frame of its wave a cloth shows `now` seconds in, out of `frames`; `offset`, in
/// turns of the wave, keeps neighbouring flags out of step.
pub(crate) fn wave_frame_index(now: f32, offset: f32, frames: usize) -> usize {
    if frames == 0 {
        return 0;
    }
    let turns = (now.max(0.0) * WAVE_FPS / WAVE_FRAMES as f32 + offset).fract();
    ((turns * frames as f32) as usize).min(frames - 1)
}

/// Height of the cloth's lower edge at the foot of the mast (m).
const HOIST_LOW_M: f32 = 0.85;

/// The cloth's drop below its raised place at `progress`. Retail's victory flag has its own
/// short staff on top of the tower, so only its colour changes.
fn hoist_drop(kind: PointKind, rest: (f32, f32), progress: f32) -> f32 {
    if kind == PointKind::Victory {
        return 0.0;
    }
    let p = if progress.is_finite() { progress.clamp(0.0, 1.0) } else { 0.0 };
    (rest.0 - HOIST_LOW_M).max(0.0) * (1.0 - p)
}

type Parts = Vec<(Handle<Mesh>, Handle<StandardMaterial>)>;

/// A cloth: its waving frames, its texture and where it hangs when raised.
#[derive(Debug, Clone)]
struct Cloth {
    frames: Vec<Handle<Mesh>>,
    material: Handle<StandardMaterial>,
    /// M75 (BUG-421): the cloth's own texture as grey dye (fabric folds and insignia
    /// kept), tinted with the holder's colour under "Show Player Color".
    #[allow(dead_code)]
    dye: Handle<Image>,
    /// M80: the cloth's shared texture atlas `(width, height, rgba)`; [`cloth_banner_rgba`]
    /// reads the cloth's folds out of its own rectangle of it.
    atlas: (u32, u32, Vec<u8>),
    /// M80: where the cloth sits in that atlas, and which way round.
    uv: ClothUv,
    /// M81: the banner-space normal map of this cloth ([`cloth_banner_normal_rgba`]):
    /// its own folds, the wind ripple and the canvas weave. Every dyed banner the cloth
    /// flies shares it. The neutral cloth's own material binds the retail atlas normal
    /// map instead, so its handle is the default one.
    banner_normal: Handle<Image>,
    /// Lower and upper edge over the ground when raised (m).
    rest: (f32, f32),
}

/// The retail point models, loaded once at startup.
#[derive(Debug, Clone)]
pub(crate) struct PointArt {
    /// By [`kind_index`].
    bodies: [Parts; 4],
    /// By side and whether it is the victory point's larger cloth.
    cloths: HashMap<(FlagSide, bool), Cloth>,
}

/// A point's cloth, hoisted and coloured by [`sync_retail_flags`].
#[derive(Component, Debug)]
pub(crate) struct RetailFlag {
    point_id: PointId,
    kind: PointKind,
    drop: Option<f32>,
}

fn mesh_of(sub: &RgmSubmesh, positions: Vec<[f32; 3]>, normals: Vec<[f32; 3]>) -> Mesh {
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, sub.uvs.clone())
        .with_inserted_indices(Indices::U32(sub.indices.clone()))
}

/// Which texture a cloth's tangents follow (M81).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClothTangents {
    /// The banner laid over the cloth ([`cloth_banner_normal_rgba`]): `+x` runs hoist to
    /// fly and `+y` down the cloth, whichever way the cloth is turned in its atlas.
    Banner,
    /// The retail atlas the mesh's own UVs address (`tex_capture_nrm`): MikkTSpace.
    Atlas,
}

/// One frame of a waving cloth as a mesh with tangents, so its normal map shades it.
fn cloth_frame_mesh(sub: &RgmSubmesh, phase: f32, tangents: ClothTangents) -> Mesh {
    let frame = wave_frame(sub, phase);
    let mut mesh = mesh_of(sub, frame.positions, frame.normals);
    mesh.insert_indices(Indices::U32(frame.indices));
    match tangents {
        ClothTangents::Banner => mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, frame.banner_tangents),
        ClothTangents::Atlas => {
            // A cloth too degenerate for MikkTSpace flies without tangents (and without
            // its normal map's detail), as before.
            let _ = mesh.generate_tangents();
        }
    }
    mesh
}

/// Positions back in model space: turret-like parts are stored round their pivot.
fn model_positions(sub: &RgmSubmesh) -> Vec<Vec3> {
    sub.positions.iter().map(|p| Vec3::from(*p) + Vec3::from(sub.pivot)).collect()
}

/// Lower and upper corner of the vertices a submesh draws.
fn drawn_bounds(sub: &RgmSubmesh, at: &[Vec3]) -> (Vec3, Vec3) {
    sub.indices.iter().filter_map(|i| at.get(*i as usize)).fold((Vec3::MAX, Vec3::MIN), |(lo, hi), p| {
        (lo.min(*p), hi.max(*p))
    })
}

/// One frame of a waving cloth.
struct WaveFrame {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    /// Tangents for a texture laid hoist to fly ([`ClothTangents::Banner`]): `xyz` runs
    /// along the bent cloth toward the fly, and `w` makes `w * cross(normal, tangent)`
    /// point down the cloth, the banner texture's `+y`.
    banner_tangents: Vec<[f32; 4]>,
    /// The triangles to draw: one sheet of the cloth ([`single_sheet`]).
    indices: Vec<u32>,
}

/// M81: the triangles of a cloth to draw, and how far (m, along `across`) to move the
/// cloth so they sit where its middle was.
///
/// Retail models a flag as two sheets a few centimetres apart, one facing each way, for
/// a renderer that culls back faces. Drawn two-sided, as every cloth here is, both sheets
/// showed at once, and at a slant the far one stood out past the near one's edge: a held
/// point's flag read as a thick block. One sheet is kept, the one whose faces agree with
/// the waving cloth's normals (so both of its sides are lit the right way round), and it
/// is drawn two-sided. A cloth that is one sheet already is returned whole.
fn single_sheet(sub: &RgmSubmesh, at: &[Vec3], across: Vec3) -> (Vec<u32>, f32) {
    let mut kept = Vec::with_capacity(sub.indices.len());
    // Sum and count of the sheets' places along `across`: (kept, dropped).
    let mut place = [(0.0f32, 0u32); 2];
    for tri in sub.indices.as_chunks::<3>().0 {
        let (Some(a), Some(b), Some(c)) = (at.get(tri[0] as usize), at.get(tri[1] as usize), at.get(tri[2] as usize)) else {
            continue;
        };
        let (a, b, c) = (*a, *b, *c);
        let front = (b - a).cross(c - a).dot(across) >= 0.0;
        if front {
            kept.extend_from_slice(tri);
        }
        let side = &mut place[usize::from(!front)];
        side.0 += (a + b + c).dot(across) / 3.0;
        side.1 += 1;
    }
    let [(front_sum, front), (back_sum, back)] = place;
    if front == 0 || back == 0 {
        return (sub.indices.clone(), 0.0);
    }
    (kept, (back_sum / back as f32 - front_sum / front as f32) * 0.5)
}

/// The cloth `sub` bent by a wave `phase` (0..1) of the way along: still at the staff, widest
/// at the fly. The flat bind pose has a hair of thickness in its third axis.
#[cfg(test)]
fn waved(sub: &RgmSubmesh, phase: f32) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
    let frame = wave_frame(sub, phase);
    (frame.positions, frame.normals)
}

/// [`waved`], with the tangents a banner-space normal map needs.
fn wave_frame(sub: &RgmSubmesh, phase: f32) -> WaveFrame {
    let at = model_positions(sub);
    let (lo, hi) = drawn_bounds(sub, &at);
    // The fly runs along X (victory point) or Z (the others), away from the staff at 0.
    let along_x = hi.x - lo.x > hi.z - lo.z;
    let (fly, across) = if along_x { (Vec3::X, Vec3::Z) } else { (Vec3::Z, Vec3::X) };
    let (near, far) = (lo.dot(fly), hi.dot(fly));
    let (staff, sign) = if near.abs() < far.abs() { (near, 1.0) } else { (far, -1.0) };
    let len = (far - near).max(0.01);
    let k = TAU * 1.15 / len;
    let amp = len * 0.085;
    let mut frame = WaveFrame {
        positions: Vec::with_capacity(at.len()),
        normals: Vec::with_capacity(at.len()),
        banner_tangents: Vec::with_capacity(at.len()),
        indices: Vec::new(),
    };
    let (indices, to_middle) = single_sheet(sub, &at, across);
    frame.indices = indices;
    for p in &at {
        let s = ((p.dot(fly) - staff) * sign).clamp(0.0, len);
        let grow = s / len;
        let turn = k * s - TAU * phase + p.y * 0.5;
        let bend = amp * grow * turn.sin();
        let slope = amp * (turn.sin() / len + grow * k * turn.cos());
        let normal = (across - fly * sign * slope).normalize();
        // Along the bent cloth, hoist to fly: at right angles to the normal.
        let tangent = (fly * sign + across * slope).normalize();
        let handed = if normal.cross(tangent).dot(Vec3::NEG_Y) >= 0.0 { 1.0 } else { -1.0 };
        frame.positions.push((*p + across * (bend + to_middle)).to_array());
        frame.normals.push(normal.to_array());
        frame.banner_tangents.push([tangent.x, tangent.y, tangent.z, handed]);
    }
    frame
}

/// M80: where a cloth sits in its texture.
///
/// `flags.rgm` and `victorypoint.rgm` do not map a cloth to the whole texture: each one
/// takes a small rectangle of a shared atlas (`tex_capture_dif` 512 px: the blue cloth is
/// `u 0.25..0.42, v 0.63..0.73`, the red `u 0..0.17, v 0.58..0.69`), and each is turned its
/// own way (the blue cloth runs hoist to fly along `u`, the victory point's along `v`, the
/// neutral canvas a quarter turn round). M79 painted the dyed field and the emblem over the
/// whole texture, with the emblem at `(0.5, 0.5)`: outside every cloth's rectangle, so the
/// flag flew a dark blank sheet with a strip of hem along two edges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ClothUv {
    /// `[u_min, u_max, v_min, v_max]` of the vertices the cloth draws.
    pub rect: [f32; 4],
    /// `[s, t]` of an atlas `(u, v)`, each `a * u + b * v + c`: `s` runs 0 at the hoist
    /// (the staff) to 1 at the fly end, `t` 0 at the lower edge to 1 at the upper.
    pub st_of_uv: [[f32; 3]; 2],
    /// The inverse: atlas `[u, v]` of a cloth `(s, t)`.
    pub uv_of_st: [[f32; 3]; 2],
    /// The cloth's length (hoist to fly) over its height.
    pub aspect: f32,
}

/// Least-squares `a * x + b * y + c` through `(x, y, value)` samples.
fn fit_plane(samples: &[(f32, f32, f32)]) -> Option<[f32; 3]> {
    let mut m = [[0.0f64; 4]; 3];
    for &(x, y, v) in samples {
        let row = [x as f64, y as f64, 1.0];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += row[i] * row[j];
            }
            m[i][3] += row[i] * v as f64;
        }
    }
    // Gauss-Jordan with partial pivoting.
    for col in 0..3 {
        let pivot = (col..3).max_by(|a, b| m[*a][col].abs().total_cmp(&m[*b][col].abs()))?;
        m.swap(col, pivot);
        if m[col][col].abs() < 1e-12 {
            return None;
        }
        for row in 0..3 {
            if row != col {
                let k = m[row][col] / m[col][col];
                let pivot_row = m[col];
                for (cell, pivot_cell) in m[row].iter_mut().zip(pivot_row).skip(col) {
                    *cell -= k * pivot_cell;
                }
            }
        }
    }
    Some([0, 1, 2].map(|i| (m[i][3] / m[i][i]) as f32))
}

impl ClothUv {
    /// A cloth that fills its whole texture, hoist at `u = 0` and upper edge at `v = 0`.
    #[cfg(test)]
    pub(crate) fn whole(aspect: f32) -> Self {
        Self {
            rect: [0.0, 1.0, 0.0, 1.0],
            st_of_uv: [[1.0, 0.0, 0.0], [0.0, -1.0, 1.0]],
            uv_of_st: [[1.0, 0.0, 0.0], [0.0, -1.0, 1.0]],
            aspect,
        }
    }

    /// The placement of the cloth `sub` draws: its UV rectangle, and the fit of its
    /// hoist-to-fly and bottom-to-top axes to its UVs. `None` for a degenerate cloth.
    pub(crate) fn of(sub: &RgmSubmesh) -> Option<Self> {
        let at = model_positions(sub);
        let (lo, hi) = drawn_bounds(sub, &at);
        // The same hoist and fly as `waved`: the staff is the end nearer the model's axis.
        let fly = if hi.x - lo.x > hi.z - lo.z { Vec3::X } else { Vec3::Z };
        let (near, far) = (lo.dot(fly), hi.dot(fly));
        let (staff, sign) = if near.abs() < far.abs() { (near, 1.0) } else { (far, -1.0) };
        let (len, height) = (far - near, hi.y - lo.y);
        if !(len > 1e-3 && height > 1e-3) {
            return None;
        }
        let mut used: Vec<usize> = sub.indices.iter().map(|i| *i as usize).collect();
        used.sort_unstable();
        used.dedup();
        let mut rect = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];
        let mut rows = Vec::with_capacity(used.len());
        for i in used {
            let (Some(p), Some(uv)) = (at.get(i), sub.uvs.get(i)) else { continue };
            rect = [rect[0].min(uv[0]), rect[1].max(uv[0]), rect[2].min(uv[1]), rect[3].max(uv[1])];
            rows.push((uv[0], uv[1], (p.dot(fly) - staff) * sign / len, (p.y - lo.y) / height));
        }
        let fit = |pick: &dyn Fn(&(f32, f32, f32, f32)) -> (f32, f32, f32)| {
            fit_plane(&rows.iter().map(pick).collect::<Vec<_>>())
        };
        let st_of_uv = [fit(&|r| (r.0, r.1, r.2))?, fit(&|r| (r.0, r.1, r.3))?];
        let uv_of_st = [fit(&|r| (r.2, r.3, r.0))?, fit(&|r| (r.2, r.3, r.1))?];
        Some(Self { rect, st_of_uv, uv_of_st, aspect: len / height })
    }

    /// Cloth `(s, t)` of an atlas `(u, v)`.
    #[cfg(test)]
    pub(crate) fn st(&self, u: f32, v: f32) -> (f32, f32) {
        let [a, b] = self.st_of_uv;
        (a[0] * u + a[1] * v + a[2], b[0] * u + b[1] * v + b[2])
    }

    /// Atlas `(u, v)` of a cloth `(s, t)`.
    pub(crate) fn uv(&self, s: f32, t: f32) -> (f32, f32) {
        let [a, b] = self.uv_of_st;
        (a[0] * s + a[1] * t + a[2], b[0] * s + b[1] * t + b[2])
    }

    /// The material's UV transform from an atlas `(u, v)` to a banner's texture coordinates
    /// ([`cloth_banner_rgba`]: hoist on the left, upper edge on top): the cloth's mesh keeps
    /// its atlas UVs and the banner texture is sampled through this.
    pub(crate) fn banner_transform(&self) -> bevy::math::Affine2 {
        let [a, b] = self.st_of_uv;
        bevy::math::Affine2::from_cols(
            Vec2::new(a[0], -b[0]),
            Vec2::new(a[1], -b[1]),
            Vec2::new(a[2], 1.0 - b[2]),
        )
    }
}

/// Width and height (px) of a dyed banner texture.
pub(crate) const BANNER_PX: (u32, u32) = (512, 256);

impl PointArt {
    /// `None` unless every point model and cloth decodes.
    pub(crate) fn load(
        vfs: &Vfs,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Option<Self> {
        let mut loader = Loader { vfs, images, materials, made: HashMap::new() };
        let mut bodies: [Parts; 4] = Default::default();
        for kind in POINT_KINDS {
            let model = loader.model(point_rgm(kind), standing_strip)?;
            let mut parts = Parts::new();
            for sub in model.submeshes.iter().filter(|s| !s.indices.is_empty()) {
                let at = model_positions(sub).iter().map(Vec3::to_array).collect();
                let mesh = meshes.add(mesh_of(sub, at, sub.normals.clone()));
                parts.push((mesh, loader.material(&model, sub, false)?));
            }
            bodies[kind_index(kind)] = (!parts.is_empty()).then_some(parts)?;
        }
        let mut cloths = HashMap::new();
        for side in FlagSide::ALL {
            for victory in [false, true] {
                let rgm = if victory { point_rgm(PointKind::Victory) } else { FLAGS_RGM };
                let model = loader.model(rgm, |n| n.eq_ignore_ascii_case(side.strip(victory)))?;
                let sub = model.submeshes.iter().find(|s| !s.indices.is_empty())?;
                // M81: the neutral cloth keeps the retail atlas (and its normal map);
                // a held point's cloth flies a dyed banner with a banner-space one.
                let tangents = if side == FlagSide::Neutral { ClothTangents::Atlas } else { ClothTangents::Banner };
                let frames = (0..WAVE_FRAMES)
                    .map(|i| meshes.add(cloth_frame_mesh(sub, i as f32 / WAVE_FRAMES as f32, tangents)))
                    .collect();
                let (lo, hi) = drawn_bounds(sub, &model_positions(sub));
                // `flags.rgm` is modelled at the foot of the mast; raised, it meets the tip.
                let lift = if victory { 0.0 } else { point_top_m(PointKind::Strategic) - 0.15 - hi.y };
                let rest = (lo.y + lift, hi.y + lift);
                let material = loader.material(&model, sub, true)?;
                let (dye, atlas) = loader.dye_texture(&model, sub)?;
                let uv = ClothUv::of(sub)?;
                let banner_normal = if side == FlagSide::Neutral {
                    Handle::default()
                } else {
                    let (w, h, ref rgba) = atlas;
                    loader.images.add(banner_normal_image(cloth_banner_normal_rgba(rgba, w, h, &uv)))
                };
                cloths.insert((side, victory), Cloth { frames, material, dye, atlas, uv, banner_normal, rest });
            }
        }
        Some(Self { bodies, cloths })
    }

    /// Spawn the model and cloth of every point.
    pub(crate) fn spawn(&self, commands: &mut Commands, world: &poz2_sim::SimWorld) {
        for pt in &world.points {
            let base = Vec3::new(pt.x, world.surface_at(pt.x, pt.z), pt.z);
            let turn = Quat::from_rotation_y(point_yaw(pt));
            for (mesh, material) in &self.bodies[kind_index(pt.kind)] {
                commands.spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_translation(base).with_rotation(turn),
                    crate::MapScopedEntity,
                ));
            }
            let cloth = &self.cloths[&(FlagSide::Neutral, pt.kind == PointKind::Victory)];
            commands.spawn((
                Mesh3d(cloth.frames[0].clone()),
                MeshMaterial3d(cloth.material.clone()),
                Transform::from_translation(base).with_rotation(turn),
                RetailFlag { point_id: pt.id, kind: pt.kind, drop: None },
                crate::MapScopedEntity,
            ));
        }
    }

    /// M75: the grey dye texture of `side`'s cloth.
    #[cfg(test)]
    pub(crate) fn dye(&self, side: FlagSide, victory: bool) -> Handle<Image> {
        self.cloths[&(side, victory)].dye.clone()
    }

    /// M80: where `side`'s cloth sits in its atlas.
    #[cfg(test)]
    pub(crate) fn cloth_uv(&self, side: FlagSide, victory: bool) -> ClothUv {
        self.cloths[&(side, victory)].uv
    }

    /// M80: the atlas `(width, height, rgba)` of `side`'s cloth.
    #[cfg(test)]
    pub(crate) fn cloth_atlas(&self, side: FlagSide, victory: bool) -> &(u32, u32, Vec<u8>) {
        &self.cloths[&(side, victory)].atlas
    }

    /// M81: `side`'s cloth material when nobody has dyed it (the retail atlas).
    #[cfg(test)]
    pub(crate) fn cloth_material(&self, side: FlagSide, victory: bool) -> Handle<StandardMaterial> {
        self.cloths[&(side, victory)].material.clone()
    }

    /// M81: one waving frame of `side`'s cloth, and its banner-space normal map.
    #[cfg(test)]
    pub(crate) fn cloth_frame(&self, side: FlagSide, victory: bool) -> (Handle<Mesh>, Handle<Image>) {
        let cloth = &self.cloths[&(side, victory)];
        (cloth.frames[0].clone(), cloth.banner_normal.clone())
    }

    /// The raised cloth's lower and upper edge (m).
    #[cfg(test)]
    pub(crate) fn rest(&self, victory: bool) -> (f32, f32) {
        self.cloths[&(FlagSide::Neutral, victory)].rest
    }
}

/// Every point stands a little differently, as placed ones do.
fn point_yaw(pt: &CapturePoint) -> f32 {
    pt.id as f32 * 0.7
}

/// Reads models, and each texture once.
struct Loader<'a> {
    vfs: &'a Vfs,
    images: &'a mut Assets<Image>,
    materials: &'a mut Assets<StandardMaterial>,
    made: HashMap<(String, bool), Handle<StandardMaterial>>,
}

impl Loader<'_> {
    fn model(&self, path: &str, keep: impl Fn(&str) -> bool) -> Option<RgmModel> {
        RgmModel::parse_with_strip_filter(&self.vfs.read(path).ok()?, keep).ok()
    }

    /// The diffuse texture of `sub`'s material: its path and decoded `(width, height, rgba)`.
    fn diffuse(&self, model: &RgmModel, sub: &RgmSubmesh) -> Option<(String, u32, u32, Vec<u8>)> {
        let mat = model
            .materials
            .get(&sub.material_name)
            .or_else(|| model.materials.get(&sub.material_name.to_ascii_lowercase()))?;
        let path = format!("data/{}.rgt", mat.diffuse_tex.as_ref()?.replace('\\', "/").to_ascii_lowercase());
        let rgt = poz2_art::RgtTexture::parse(&self.vfs.read(&path).ok()?).ok()?;
        let rgba = rgt.decode_rgba8();
        Some((path, rgt.width, rgt.height, rgba))
    }

    /// M81: the tangent-space normal map of `sub`'s material (`tex_capture_nrm` for the
    /// cloths), unpacked from retail's DXT5nm. `None` when the model names none or it
    /// does not decode.
    fn normal(&mut self, model: &RgmModel, sub: &RgmSubmesh) -> Option<Handle<Image>> {
        let mat = model
            .materials
            .get(&sub.material_name)
            .or_else(|| model.materials.get(&sub.material_name.to_ascii_lowercase()))?;
        let path = format!("data/{}.rgt", mat.normal_tex.as_ref()?.replace('\\', "/").to_ascii_lowercase());
        let rgt = poz2_art::RgtTexture::parse(&self.vfs.read(&path).ok()?).ok()?;
        if rgt.width == 0 || rgt.height == 0 {
            return None;
        }
        let un = poz2_art::pbr::unpack_normal_map(&rgt);
        Some(self.images.add(crate::props::normal_image_rg8(un.width, un.height, un.normal_rgba)))
    }

    /// A mipmapped, linearly filtered, repeating sRGB image of `rgba`.
    fn image(width: u32, height: u32, rgba: Vec<u8>) -> Image {
        let mut image = Image::new(
            Extent3d { width, height, depth_or_array_layers: 1 },
            TextureDimension::D2,
            rgba,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        crate::props::attach_mip_chain(&mut image, crate::props::MipMode::Color);
        let repeat = bevy::image::ImageAddressMode::Repeat;
        image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
            address_mode_u: repeat,
            address_mode_v: repeat,
            anisotropy_clamp: 16,
            ..bevy::image::ImageSamplerDescriptor::linear()
        });
        image
    }

    /// M75 (BUG-421): `sub`'s cloth texture as grey dye ([`cloth_dye_rgba`]), and (M80) the
    /// atlas itself, which [`cloth_banner_rgba`] reads the cloth's own rectangle from.
    fn dye_texture(&mut self, model: &RgmModel, sub: &RgmSubmesh) -> Option<(Handle<Image>, (u32, u32, Vec<u8>))> {
        let (_, width, height, rgba) = self.diffuse(model, sub)?;
        let dyed = cloth_dye_rgba(&rgba);
        let handle = self.images.add(Self::image(width, height, dyed));
        Some((handle, (width, height, rgba)))
    }

    /// M80: a banner texture: mipmapped and clamped, so its hem never wraps onto the hoist.
    fn banner_image(width: u32, height: u32, rgba: Vec<u8>) -> Image {
        let mut image = Self::image(width, height, rgba);
        let clamp = bevy::image::ImageAddressMode::ClampToEdge;
        image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
            address_mode_u: clamp,
            address_mode_v: clamp,
            anisotropy_clamp: 16,
            ..bevy::image::ImageSamplerDescriptor::linear()
        });
        image
    }

    fn material(&mut self, model: &RgmModel, sub: &RgmSubmesh, cloth: bool) -> Option<Handle<StandardMaterial>> {
        let (path, width, height, mut rgba) = self.diffuse(model, sub)?;
        if let Some(made) = self.made.get(&(path.clone(), cloth)) {
            return Some(made.clone());
        }
        // These models are solid; their diffuse alpha carries something else.
        rgba.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        let image = Self::image(width, height, rgba);
        // M81: a cloth binds retail's own normal map (its meshes carry MikkTSpace
        // tangents for it) and is as matte as canvas.
        let normal_map_texture = if cloth { self.normal(model, sub) } else { None };
        let made = self.materials.add(StandardMaterial {
            base_color_texture: Some(self.images.add(image)),
            flip_normal_map_y: normal_map_texture.is_some(),
            normal_map_texture,
            perceptual_roughness: if cloth { CLOTH_ROUGHNESS } else { 0.88 },
            metallic: 0.0,
            reflectance: if cloth { CLOTH_REFLECTANCE } else { 0.25 },
            cull_mode: if cloth { None } else { Some(bevy::render::render_resource::Face::Back) },
            double_sided: cloth,
            ..default()
        });
        self.made.insert((path, cloth), made.clone());
        Some(made)
    }
}

/// Mean brightness the dye is scaled to (0..1): the holder's colour shows near its own
/// value on the open cloth, folds darker and the insignia lighter.
pub(crate) const CLOTH_DYE_MEAN: f32 = 0.78;

/// M75 (BUG-421): a cloth texture as grey dye. Each texel keeps its brightness relative to
/// the whole cloth (fabric weave, folds, shading, the insignia's light-on-dark print), and
/// the cloth's mean is scaled to [`CLOTH_DYE_MEAN`]; alpha is opaque. Multiplied by the
/// holder's colour this is a dyed retail flag, not the flat purple, blue or red sheet
/// "Show Player Color" used to fly. A bright insignia clips at white, so the scale is
/// refined until the clipped dye, not the unclipped one, has that mean.
pub(crate) fn cloth_dye_rgba(rgba: &[u8]) -> Vec<u8> {
    let luma = |p: &[u8; 4]| (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0;
    let lumas: Vec<f32> = rgba.as_chunks::<4>().0.iter().map(luma).collect();
    let n = lumas.len().max(1) as f32;
    let clipped_mean = |k: f32| lumas.iter().map(|l| (l * k).min(1.0)).sum::<f32>() / n;
    let mut k = CLOTH_DYE_MEAN / clipped_mean(1.0).max(1e-3);
    for _ in 0..8 {
        k = (k * CLOTH_DYE_MEAN / clipped_mean(k).max(1e-3)).min(64.0);
    }
    rgba.as_chunks::<4>().0.iter()
        .flat_map(|p| {
            let v = ((luma(p) * k).clamp(0.0, 1.0) * 255.0).round() as u8;
            [v, v, v, 255]
        })
        .collect()
}

/// Mean brightness (0..1) of the dyed field: the holder's colour flies near its own value,
/// folds a little darker.
pub(crate) const BANNER_FIELD_MEAN: f32 = 0.94;
/// Radius of the emblem as a share of the cloth's height.
pub(crate) const BANNER_EMBLEM_RADIUS: f32 = 0.36;

/// Brightness (0..1) of `atlas` at `(u, v)`, bilinear, clamped at its edges.
fn atlas_luma(atlas: &[u8], width: u32, height: u32, u: f32, v: f32) -> f32 {
    let (w, h) = (width.max(1) as i64, height.max(1) as i64);
    let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let texel = |ix: i64, iy: i64| {
        let i = ((iy.clamp(0, h - 1) * w + ix.clamp(0, w - 1)) * 4) as usize;
        atlas.get(i..i + 3).map_or(0.0, |p| {
            (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0
        })
    };
    let (ix, iy) = (x0 as i64, y0 as i64);
    texel(ix, iy) * (1.0 - fx) * (1.0 - fy)
        + texel(ix + 1, iy) * fx * (1.0 - fy)
        + texel(ix, iy + 1) * (1.0 - fx) * fy
        + texel(ix + 1, iy + 1) * fx * fy
}

/// M81: roughness of every flag cloth: canvas is matte, with no sheen to read as plastic.
pub(crate) const CLOTH_ROUGHNESS: f32 = 0.92;
/// M81: specular reflectance of flag cloth (cotton, well under Bevy's 0.5 default).
pub(crate) const CLOTH_REFLECTANCE: f32 = 0.18;
/// M81: banner texels to one woven thread. Four makes 128 threads along the cloth: coarse
/// canvas, still a visible grain when the flag is a hundred pixels wide.
pub(crate) const CLOTH_THREAD_PX: u32 = 4;
/// Height (banner texels) of the retail folds, the wind ripple and one thread in the
/// cloth's relief.
const CLOTH_FOLD_HEIGHT: f32 = 9.0;
const CLOTH_RIPPLE_HEIGHT: f32 = 2.4;
const CLOTH_WEAVE_HEIGHT: f32 = 1.2;

/// A repeatable 0..1 value for a lattice point.
fn cloth_hash(x: u32, y: u32, salt: u32) -> f32 {
    let mut h = x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA6B).rotate_left(15) ^ salt.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h & 0xFFFF) as f32 / 65535.0
}

/// Smooth 0..1 noise over banner texels, one lattice value every `period` texels.
fn cloth_value_noise(x: f32, y: f32, period: f32, salt: u32) -> f32 {
    let (fx, fy) = (x / period, y / period);
    let (cx, cy) = (fx.floor(), fy.floor());
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (tx, ty) = (ease(fx - cx), ease(fy - cy));
    let at = |dx: u32, dy: u32| cloth_hash(cx as u32 + dx, cy as u32 + dy, salt);
    let top = at(0, 0) * (1.0 - tx) + at(1, 0) * tx;
    let bottom = at(0, 1) * (1.0 - tx) + at(1, 1) * tx;
    top * (1.0 - ty) + bottom * ty
}

/// M81: height (0..1) of plain-woven canvas at banner texel `(x, y)`: warp and weft
/// threads [`CLOTH_THREAD_PX`] texels wide passing over and under each other, each a
/// rounded yarn (high along its middle, falling to the gap beside it) that crowns where
/// it crosses over, and no two yarns quite the same thickness (hand-spun slubs).
pub(crate) fn canvas_weave_height(x: u32, y: u32) -> f32 {
    let t = CLOTH_THREAD_PX;
    let (cx, cy) = (x / t, y / t);
    let centred = |v: u32| ((v % t) as f32 + 0.5) / t as f32 - 0.5;
    let (fx, fy) = (centred(x), centred(y));
    // A plain weave: the warp (running down the cloth) is on top in every other cell.
    let warp_over = (cx + cy) % 2 == 0;
    let (across, along, yarn, salt) = if warp_over { (fx, fy, cx, 11) } else { (fy, fx, cy, 23) };
    let round = (1.0 - 4.0 * across * across).max(0.0).sqrt();
    let crown = 0.5 + 0.5 * (along * std::f32::consts::PI).cos();
    let slub = 0.78 + 0.22 * cloth_hash(yarn, salt, 5);
    (round * (0.45 + 0.55 * crown) * slub).clamp(0.0, 1.0)
}

/// The diagonal wind ripple across a cloth, -1..1 at cloth `(s, t)`: two crossing sets of
/// creases running down and across, shallow at the hoist and full at the fly.
fn cloth_wind_ripple(s: f32, t: f32, aspect: f32) -> f32 {
    let along = s * aspect;
    let broad = (along * 9.5 + t * 4.2).sin();
    let fine = (along * 21.0 - t * 6.5 + 1.3).sin();
    (0.7 * broad + 0.3 * fine) * (0.35 + 0.65 * s)
}

/// M81: the surface of a cloth over its banner, one value a texel ([`BANNER_PX`], row by
/// row from the upper edge): the shape both the banner's colours and its normal map are
/// made from, so the shading painted into the one lines up with the relief in the other.
pub(crate) struct BannerRelief {
    /// Retail's painted fold shading relative to the cloth's own mean (1 = the mean):
    /// read from the cloth's rectangle of the atlas, with its contrast deepened.
    pub fold: Vec<f32>,
    /// Height (texels) of the folds and the wind ripple: the cloth's large shape.
    pub drape: Vec<f32>,
    /// [`Self::drape`] plus the woven threads: the whole relief.
    pub height: Vec<f32>,
}

impl BannerRelief {
    /// The relief of the cloth placed at `uv` in `atlas` (`width` x `height` RGBA).
    pub(crate) fn of(atlas: &[u8], width: u32, height: u32, uv: &ClothUv) -> Self {
        let (bw, bh) = BANNER_PX;
        // The cloth's folds, a hair inside its edge so no neighbour of the atlas bleeds in.
        let fold_at = |s: f32, t: f32| {
            let (u, v) = uv.uv(s.clamp(0.02, 0.98), t.clamp(0.03, 0.97));
            atlas_luma(atlas, width, height, u, v)
        };
        let mut fold = Vec::with_capacity((bw * bh) as usize);
        for y in 0..bh {
            for x in 0..bw {
                fold.push(fold_at((x as f32 + 0.5) / bw as f32, 1.0 - (y as f32 + 0.5) / bh as f32));
            }
        }
        let mean = (fold.iter().sum::<f32>() / fold.len().max(1) as f32).max(1e-3);
        let aspect = uv.aspect.clamp(0.5, 3.0);
        let mut drape = Vec::with_capacity(fold.len());
        let mut relief = Vec::with_capacity(fold.len());
        for (idx, value) in fold.iter_mut().enumerate() {
            let (x, y) = (idx as u32 % bw, idx as u32 / bw);
            let s = (x as f32 + 0.5) / bw as f32;
            let t = 1.0 - (y as f32 + 0.5) / bh as f32;
            // Deeper than retail painted them (M80 flattened them into a 0.70..1.22 band
            // and the cloth read as one smooth sheet): troughs sink, crests catch light.
            *value = (*value / mean).powf(1.4).clamp(0.60, 1.32);
            let shape = (*value - 1.0) * CLOTH_FOLD_HEIGHT + cloth_wind_ripple(s, t, aspect) * CLOTH_RIPPLE_HEIGHT;
            drape.push(shape);
            relief.push(shape + canvas_weave_height(x, y) * CLOTH_WEAVE_HEIGHT);
        }
        Self { fold, drape, height: relief }
    }

    /// Slope `(d/dx, d/dy)` of `field` at texel `(x, y)`, in texels a texel.
    fn slope(field: &[f32], x: u32, y: u32) -> (f32, f32) {
        let (bw, bh) = BANNER_PX;
        let at = |x: u32, y: u32| field[(y.min(bh - 1) * bw + x.min(bw - 1)) as usize];
        (
            (at(x + 1, y) - at(x.saturating_sub(1), y)) * 0.5,
            (at(x, y + 1) - at(x, y.saturating_sub(1))) * 0.5,
        )
    }
}

/// Dashes of the hem's stitching: texels of thread, then texels of gap.
const STITCH_ON_PX: u32 = 5;
const STITCH_PERIOD_PX: u32 = 8;
/// The off-white cotton thread the hems are sewn with.
const STITCH_THREAD_RGB: [f32; 3] = [0.80, 0.76, 0.62];
/// Sun-bleached, frayed cloth at a worn edge leans to this dusty grey.
const WORN_CLOTH_RGB: [f32; 3] = [0.56, 0.54, 0.50];

/// M80: the banner a held point flies, [`BANNER_PX`] texels, hoist on the left and upper
/// edge on top: the retail cloth's own folds (read from the cloth's rectangle `uv` of its
/// `atlas`, and nowhere else in it) dyed `rgb`, a hem, a darker hoist band, and the
/// holding army's `emblem` in the middle of the cloth.
///
/// M81: it reads as cloth, not as a smooth blue block. The field is plain-woven canvas
/// ([`canvas_weave_height`]: every thread lit along its crown and dark in the gap beside
/// it, slubbed yarn by yarn), the folds and the diagonal wind ripple are lit from the
/// upper hoist corner by their real slope ([`BannerRelief`]), the dye is uneven and
/// faded in patches, the edges are frayed and bleached, and the hems are sewn down with
/// a line of off-white stitches. [`cloth_banner_normal_rgba`] is the same relief as a
/// normal map, so the sun rakes the same folds and threads this paints.
///
/// The cloth's mesh keeps its atlas UVs; the material samples this banner through
/// [`ClothUv::banner_transform`], so the emblem lands in the middle of the cloth whichever
/// corner of the atlas the cloth uses and whichever way it is turned, and the atlas itself
/// is never repainted. The fold shading is relative to the cloth's own rectangle: against
/// the whole atlas the dark red enemy cloth dyed to a third of its colour.
pub(crate) fn cloth_banner_rgba(
    atlas: &[u8],
    width: u32,
    height: u32,
    uv: &ClothUv,
    rgb: [u8; 3],
    emblem: crate::FlagEmblem,
) -> Vec<u8> {
    let (bw, bh) = BANNER_PX;
    let field = rgb.map(|c| c as f32 / 255.0);
    let relief = BannerRelief::of(atlas, width, height, uv);
    let aspect = uv.aspect.clamp(0.5, 3.0);
    // Light from the upper hoist corner, a little in front of the cloth.
    let light = Vec3::new(-0.42, -0.50, 0.76).normalize();
    let near = |v: f32, line: f32, half_px: f32, span: u32| ((v - line) * span as f32).abs() <= half_px;
    let mut out = Vec::with_capacity(relief.fold.len() * 4);
    for (idx, fold) in relief.fold.iter().enumerate() {
        let (x, y) = (idx as u32 % bw, idx as u32 / bw);
        let s = (x as f32 + 0.5) / bw as f32;
        let t = 1.0 - (y as f32 + 0.5) / bh as f32;
        // Folds and ripple: retail's painted shading, and the slope's own light and shade.
        let (dx, dy) = BannerRelief::slope(&relief.drape, x, y);
        let lit = (Vec3::new(-dx, -dy, 1.0).normalize().dot(light) / light.z).clamp(0.62, 1.30);
        let drape = (0.45 + 0.55 * fold) * lit;
        // Canvas: a thread is bright on its crown and dark in the gap beside it.
        let thread = canvas_weave_height(x, y);
        // (0.74..1.06: deep enough to read as canvas, and the crowns stay under full value.)
        let weave = 0.74 + 0.32 * thread;
        // Uneven dye and weather: broad faded patches, and grime toward the lower edge.
        let patch = cloth_value_noise(x as f32, y as f32, 46.0, 3);
        let weather = (1.0 - 0.07 * patch) * (1.0 - 0.05 * (1.0 - smooth(0.0, 0.30, t)));
        let hem = if !(0.035..=0.965).contains(&t) || s > 0.975 { 0.84 } else { 1.0 };
        let hoist = if s < 0.06 { 0.74 } else { 1.0 };
        let ex = (s - 0.5) * aspect / BANNER_EMBLEM_RADIUS;
        let ey = (t - 0.5) / BANNER_EMBLEM_RADIUS;
        let mut color = match emblem.texel(ex, ey) {
            // Printed on the cloth: the weave and folds show through the ink.
            Some(ink) => ink.map(|c| c * (0.90 + 0.10 * drape.clamp(0.6, 1.2)) * (0.94 + 0.08 * thread)),
            None => field.map(|c| c * BANNER_FIELD_MEAN * drape * weave * weather * hem * hoist),
        };
        // Worn edges: the free edges (top, bottom, fly) fray and bleach, raggedly.
        let edge = (t.min(1.0 - t) / 0.075).min((1.0 - s) / (0.075 / aspect)).clamp(0.0, 1.0);
        let fray = (1.0 - edge) * (0.35 + 0.65 * cloth_value_noise(x as f32, y as f32, 9.0, 7));
        let worn = 0.42 * fray;
        for (c, grey) in color.iter_mut().zip(WORN_CLOTH_RGB) {
            *c += (grey * drape.min(1.0) * weave - *c) * worn;
        }
        // Stitching: one line of dashes inside each hem and along the hoist sleeve.
        let dash = |along_px: u32| along_px % STITCH_PERIOD_PX < STITCH_ON_PX;
        let stitched = (dash(x) && (near(t, 0.055, 0.9, bh) || near(t, 0.945, 0.9, bh)))
            || (dash(y) && (near(s, 0.956, 0.9, bw) || near(s, 0.068, 0.9, bw)));
        if stitched {
            for (c, thread_c) in color.iter_mut().zip(STITCH_THREAD_RGB) {
                *c += (thread_c * drape.min(1.05) - *c) * 0.72;
            }
        }
        out.extend_from_slice(&[
            (color[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (color[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (color[2].clamp(0.0, 1.0) * 255.0).round() as u8,
            255,
        ]);
    }
    out
}

/// `0` up to `lo`, `1` from `hi`, eased between.
fn smooth(lo: f32, hi: f32, v: f32) -> f32 {
    let t = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// M81: the tangent-space normal map of the cloth placed at `uv`, [`BANNER_PX`] texels of
/// RGBA (`xyz * 0.5 + 0.5`, alpha 255), laid like [`cloth_banner_rgba`]: hoist on the
/// left, upper edge on top. Its relief is [`BannerRelief::height`]: the retail folds, the
/// diagonal wind ripple and every woven thread. `x` is the slope toward the fly and `y`
/// the slope down the cloth, the two directions a [`ClothTangents::Banner`] mesh's
/// tangent and bitangent point, so the map needs no flip.
pub(crate) fn cloth_banner_normal_rgba(atlas: &[u8], width: u32, height: u32, uv: &ClothUv) -> Vec<u8> {
    let (bw, bh) = BANNER_PX;
    let relief = BannerRelief::of(atlas, width, height, uv);
    let mut out = Vec::with_capacity((bw * bh * 4) as usize);
    for y in 0..bh {
        for x in 0..bw {
            let (dx, dy) = BannerRelief::slope(&relief.height, x, y);
            let n = Vec3::new(-dx, -dy, 1.0).normalize();
            out.extend_from_slice(&[
                ((n.x * 0.5 + 0.5) * 255.0).round() as u8,
                ((n.y * 0.5 + 0.5) * 255.0).round() as u8,
                ((n.z * 0.5 + 0.5) * 255.0).round() as u8,
                255,
            ]);
        }
    }
    out
}

/// A banner normal map as a mipmapped two-channel image, clamped like the banner itself.
pub(crate) fn banner_normal_image(rgba: Vec<u8>) -> Image {
    let mut image = crate::props::normal_image_rg8(BANNER_PX.0, BANNER_PX.1, rgba);
    let clamp = bevy::image::ImageAddressMode::ClampToEdge;
    image.sampler = bevy::image::ImageSampler::Descriptor(bevy::image::ImageSamplerDescriptor {
        address_mode_u: clamp,
        address_mode_v: clamp,
        anisotropy_clamp: 16,
        ..bevy::image::ImageSamplerDescriptor::linear()
    });
    image
}

/// A dyed banner. M85: painting one takes longer than a frame may, so it is done in the
/// background.
pub(crate) enum Banner {
    Painting(Task<Image>),
    Flies(Handle<StandardMaterial>),
}

/// Colour, wave and hoist of every retail cloth. With "Show Player Color" the cloth takes
/// the holder's own colour instead of blue or red, dyed into the retail cloth's
/// own folds with woven grain and the holding army's emblem, on a banner laid over the
/// cloth's own rectangle of the atlas (M75 BUG-421 / M79 / M80). Until a new banner is
/// painted the side's plain cloth flies, for a frame or two.
#[allow(clippy::type_complexity)]
pub(crate) fn sync_retail_flags(
    time: Res<Time>,
    sim: Res<crate::SimResource>,
    shared: Res<crate::SharedAssets>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut dyed: Local<HashMap<([u8; 3], crate::FlagEmblem, FlagSide, bool), Banner>>,
    mut flags: Query<(
        &mut RetailFlag,
        &mut Mesh3d,
        &mut MeshMaterial3d<StandardMaterial>,
        &mut Transform,
    )>,
) {
    let Some(art) = &shared.point_art else { return };
    let (now, dt) = (time.elapsed_secs(), time.delta_secs().clamp(0.0, 0.1));
    let local_pid = sim.local_player_id;
    let local_team = sim.world.players.get(local_pid as usize).map_or(0, |p| p.team);
    let unique = crate::UNIQUE_PLAYER_COLORS.load(std::sync::atomic::Ordering::Relaxed);
    for (mut flag, mut mesh, mut material, mut at) in &mut flags {
        let Some(pt) = sim.world.points.iter().find(|p| p.id == flag.point_id) else { continue };
        let pt = &sim.point_as_seen(pt);
        let side = FlagSide::of(pt, local_team);
        let cloth = &art.cloths[&(side, flag.kind == PointKind::Victory)];
        // Each point starts its wave 0.19 of a turn after the one before it.
        let frame = wave_frame_index(now, pt.id as f32 * 0.19, cloth.frames.len());
        if mesh.0 != cloth.frames[frame] {
            mesh.0 = cloth.frames[frame].clone();
        }
        let mut want = cloth.material.clone();
        if side != FlagSide::Neutral {
            let look = crate::capture_flag_look(&sim.world, pt, local_pid, local_team, unique);
            let key = (look.rgb, look.emblem, side, flag.kind == PointKind::Victory);
            let banner = dyed.entry(key).or_insert_with(|| {
                let ((w, h, atlas), uv) = (cloth.atlas.clone(), cloth.uv);
                Banner::Painting(AsyncComputeTaskPool::get().spawn(async move {
                    let pixels = cloth_banner_rgba(&atlas, w, h, &uv, look.rgb, look.emblem);
                    Loader::banner_image(BANNER_PX.0, BANNER_PX.1, pixels)
                }))
            });
            if let Banner::Painting(task) = banner
                && let Some(image) = block_on(poll_once(task))
            {
                let normal = (cloth.banner_normal != Handle::default()).then(|| cloth.banner_normal.clone());
                *banner = Banner::Flies(materials.add(banner_material(images.add(image), normal, &cloth.uv)));
            }
            if let Banner::Flies(material) = banner {
                want = material.clone();
            }
        }
        if material.0 != want {
            material.0 = want;
        }
        let target = hoist_drop(flag.kind, cloth.rest, pt.capture_progress);
        let drop = crate::ease_flag_hoist(flag.drop.unwrap_or(target), target, dt);
        flag.drop = Some(drop);
        // `flags.rgm` sits at the foot of the mast, the victory cloth already on its staff.
        let raised = if flag.kind == PointKind::Victory {
            0.0
        } else {
            cloth.rest.1 - FOOT_CLOTH_TOP_M
        };
        let y = sim.world.surface_at(pt.x, pt.z) + raised - drop;
        if at.translation.y != y {
            at.translation.y = y;
        }
    }
}

/// M80: the material of a dyed banner `tex` on the cloth placed at `uv`: matte and
/// two-sided like the plain cloths, its texture read through the cloth's own rectangle
/// of the atlas ([`ClothUv::banner_transform`]). M81: `normal` is the cloth's
/// banner-space normal map ([`cloth_banner_normal_rgba`]), read through the same
/// transform; the cloth's meshes carry the tangents for it ([`ClothTangents::Banner`]).
pub(crate) fn banner_material(tex: Handle<Image>, normal: Option<Handle<Image>>, uv: &ClothUv) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(tex),
        normal_map_texture: normal,
        uv_transform: uv.banner_transform(),
        perceptual_roughness: CLOTH_ROUGHNESS,
        metallic: 0.0,
        reflectance: CLOTH_REFLECTANCE,
        cull_mode: None,
        double_sided: true,
        ..default()
    }
}

/// The holder's colour dyed into a retail cloth: the cloth's grey dye texture times the
/// colour, matte like the plain cloths.
#[allow(dead_code)]
pub(crate) fn dyed_cloth_material(rgb: [u8; 3], dye: Handle<Image>) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::srgb_u8(rgb[0], rgb[1], rgb[2]),
        base_color_texture: Some(dye),
        perceptual_roughness: CLOTH_ROUGHNESS,
        metallic: 0.0,
        reflectance: CLOTH_REFLECTANCE,
        cull_mode: None,
        double_sided: true,
        ..default()
    }
}

/// Upper edge of the `flags.rgm` cloth in its own model (m).
const FOOT_CLOTH_TOP_M: f32 = 1.36;

// =======================================================================================
// The capture meter's ring
// =======================================================================================

/// Steps of the capture ring, `0` empty to [`METER_STEPS`] full.
pub(crate) const METER_STEPS: usize = 60;
/// Edge of the ring images: the retail decorator's own 72 px box, doubled.
const METER_PX: u32 = 144;
/// Centre and radii of the ring in the 72 px box: the half-ring sprite at (7, 0) turns
/// round (37, 30), its channel 17 to 26 px out.
const METER_CENTER: (f32, f32) = (37.0, 30.0);
const METER_RADII: (f32, f32) = (17.0, 26.0);

/// The centre cap's box (44 px at (15, 10)) and its middle, where the point's icon sits.
pub(crate) const METER_CAP_BOX: [f32; 4] = [15.0, 10.0, 44.0, 44.0];
pub(crate) const METER_BOX: f32 = 72.0;

/// The ring at `step` of [`METER_STEPS`], white for tinting: lit clockwise from the top up
/// to the step, with a bright leading edge. `half` is retail's `Capture_Meter_Bar_30x60`
/// (its left half); without it a plain bevelled ring is drawn.
pub(crate) fn meter_ring_rgba(step: usize, half: Option<&RgbaIcon>) -> Vec<u8> {
    let reach = step.min(METER_STEPS) as f32 / METER_STEPS as f32 * TAU;
    let half = half.filter(|h| (h.width, h.height) == (30, 60) && h.rgba.len() == 30 * 60 * 4);
    let scale = METER_BOX / METER_PX as f32;
    let mut out = Vec::with_capacity((METER_PX * METER_PX * 4) as usize);
    for i in 0..METER_PX * METER_PX {
        let (x, y) = ((i % METER_PX) as f32 + 0.5, (i / METER_PX) as f32 + 0.5);
        let (dx, dy) = (x * scale - METER_CENTER.0, y * scale - METER_CENTER.1);
        let r = dx.hypot(dy);
        // Clockwise from twelve o'clock.
        let angle = dx.atan2(-dy).rem_euclid(TAU);
        let (light, alpha) = match half {
            Some(h) => half_ring_texel(h, dx, dy),
            None => {
                let (a, b) = METER_RADII;
                let mid = 1.0 - ((r - (a + b) * 0.5) / ((b - a) * 0.5)).abs();
                (0.72 + 0.28 * mid.clamp(0.0, 1.0), (mid * 4.0).clamp(0.0, 1.0))
            }
        };
        // One pixel of feather at the leading edge, in radians at this radius.
        let feather = scale / r.max(1.0);
        let lit = if reach >= TAU - 1e-4 {
            1.0
        } else {
            ((reach - angle) / feather + 0.5).clamp(0.0, 1.0)
        };
        let edge = if reach < TAU - 1e-4 && step > 0 {
            1.0 - ((reach - angle) * r / 1.6).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let v = (light + (1.0 - light) * edge).clamp(0.0, 1.0);
        let v = (v * 255.0) as u8;
        out.extend([v, v, v, (alpha * lit * 255.0) as u8]);
    }
    out
}

/// Lightness (0..1) and alpha of the mirrored half-ring sprite at `(dx, dy)` from its pivot.
fn half_ring_texel(h: &RgbaIcon, dx: f32, dy: f32) -> (f32, f32) {
    // The left half's pivot is its right edge, half way down.
    let (u, v) = (30.0 - dx.abs() - 0.5, 30.0 + dy - 0.5);
    let texel = |x: i32, y: i32| -> (f32, f32) {
        if !(0..60).contains(&y) || x < 0 {
            return (0.0, 0.0);
        }
        let i = ((y * 30 + x.min(29)) * 4) as usize;
        let p = &h.rgba[i..i + 4];
        (f32::from(p[0].max(p[1])) / 255.0, f32::from(p[3]) / 255.0)
    };
    let (x0, y0) = (u.floor(), v.floor());
    let (fx, fy) = (u - x0, v - y0);
    let (mut light, mut alpha) = (0.0, 0.0);
    for (ox, oy, w) in
        [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)]
    {
        let (l, a) = texel(x0 as i32 + ox, y0 as i32 + oy);
        light += l * a * w;
        alpha += a * w;
    }
    // The gold sprite runs 0.8 to 1.0; spread its bevel a little.
    let light = if alpha > 0.001 { light / alpha } else { 0.0 };
    (light.clamp(0.0, 1.0), alpha)
}

/// Icon-bank name of the ring image at `step`.
pub(crate) fn meter_ring_key(step: usize) -> String {
    format!("POZ2_Capture_Ring_{step}")
}

/// Every ring image, by [`meter_ring_key`].
pub(crate) fn meter_rings(half: Option<&RgbaIcon>) -> Vec<(String, RgbaIcon)> {
    (0..=METER_STEPS)
        .map(|step| {
            let rgba = meter_ring_rgba(step, half);
            (meter_ring_key(step), RgbaIcon { width: METER_PX, height: METER_PX, rgba })
        })
        .collect()
}

/// The step nearest `progress`; a started capture always shows a sliver and an unfinished
/// one never closes the ring.
pub(crate) fn meter_step(progress: f32) -> usize {
    let p = if progress.is_finite() { progress.clamp(0.0, 1.0) } else { 0.0 };
    if p <= 0.0 {
        0
    } else if p >= 1.0 {
        METER_STEPS
    } else {
        ((p * METER_STEPS as f32).round() as usize).clamp(1, METER_STEPS - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(owner: Option<u8>, capturing: Option<u8>) -> CapturePoint {
        CapturePoint {
            id: 3,
            kind: PointKind::Strategic,
            x: 0.0,
            z: 0.0,
            sector_id: 0,
            owner_team: owner,
            capture_progress: 0.5,
            capturing_team: capturing,
            contested: false,
        }
    }

    /// Own points fly blue and enemy ones red from either seat; a decapped point keeps its
    /// holder's cloth until it is neutral.
    #[test]
    fn m71_flag_side_follows_the_local_seat() {
        for seat in [0, 1] {
            assert_eq!(FlagSide::of(&point(Some(seat), Some(1 - seat)), seat), FlagSide::Friendly);
            assert_eq!(FlagSide::of(&point(Some(1 - seat), Some(seat)), seat), FlagSide::Enemy);
            assert_eq!(FlagSide::of(&point(None, Some(seat)), seat), FlagSide::Friendly);
            assert_eq!(FlagSide::of(&point(None, None), seat), FlagSide::Neutral);
        }
    }

    /// The ring fills clockwise from the top, with and without the retail sprite.
    #[test]
    fn m71_capture_ring_fills_clockwise_from_the_top() {
        let half = crate::british_model_tests::live_vfs().and_then(|vfs| {
            let pre = crate::gui::PreloadedUiIcons::load_with_kits(&vfs, &[]);
            pre.icons.get(crate::gui::CAPTURE_METER_BAR_ICON).cloned()
        });
        for half in [None, half.as_ref()] {
            // Opacity at `deg` clockwise from the top, in the middle of the channel.
            let alpha = |step: usize, deg: f32| {
                let rgba = meter_ring_rgba(step, half);
                let (sin, cos) = deg.to_radians().sin_cos();
                let r = (METER_RADII.0 + METER_RADII.1) * 0.5;
                let k = METER_PX as f32 / METER_BOX;
                let x = ((METER_CENTER.0 + sin * r) * k) as u32;
                let y = ((METER_CENTER.1 - cos * r) * k) as u32;
                rgba[((y * METER_PX + x) * 4 + 3) as usize]
            };
            for deg in [20.0, 70.0, 110.0, 160.0, 200.0, 250.0, 290.0, 340.0] {
                assert_eq!(alpha(0, deg), 0, "empty at {deg}");
                assert!(alpha(METER_STEPS, deg) > 240, "full at {deg}");
                assert_eq!(alpha(METER_STEPS / 2, deg) > 240, deg < 180.0, "half at {deg}");
                assert_eq!(alpha(METER_STEPS / 4, deg) > 240, deg < 90.0, "quarter at {deg}");
            }
        }
        assert_eq!((meter_step(0.0), meter_step(1.0), meter_step(f32::NAN)), (0, METER_STEPS, 0));
        assert_eq!((meter_step(0.001), meter_step(0.999)), (1, METER_STEPS - 1));
    }

    /// M80 (screenshot 4): every retail cloth sits in a small rectangle of a shared atlas,
    /// each turned its own way; the banner's emblem lands in the middle of the cloth, upright,
    /// hoist to fly, and the dyed field is the holder's colour at near full brightness.
    #[test]
    fn m80_flag_banner_is_laid_over_the_cloths_own_atlas_rectangle() {
        // A synthetic cloth: a quad in the YZ plane, staff at z = 0, fly at z = -2, mapped
        // to the atlas rectangle u 0.25..0.42 (hoist to fly), v 0.63..0.73 (v up).
        let quad = |uvs: [[f32; 2]; 4]| RgmSubmesh {
            name: "flag".into(),
            group_name: String::new(),
            material_name: "m".into(),
            part_kind: poz2_art::MeshPartKind::Body,
            pivot: [0.0; 3],
            positions: vec![[0.0, 0.2, 0.0], [0.0, 0.2, -2.0], [0.0, 1.4, -2.0], [0.0, 1.4, 0.0]],
            normals: vec![[1.0, 0.0, 0.0]; 4],
            uvs: uvs.to_vec(),
            uvs1: Vec::new(),
            own_share: Vec::new(),
            indices: vec![0, 1, 2, 0, 2, 3],
            joint_indices: Vec::new(),
            joint_weights: Vec::new(),
            bone_palette: Vec::new(),
        };
        let blue = ClothUv::of(&quad([[0.25, 0.63], [0.42, 0.63], [0.42, 0.73], [0.25, 0.73]])).expect("cloth");
        assert!((blue.rect[0] - 0.25).abs() < 1e-5 && (blue.rect[1] - 0.42).abs() < 1e-5);
        assert!((blue.rect[2] - 0.63).abs() < 1e-5 && (blue.rect[3] - 0.73).abs() < 1e-5);
        assert!((blue.aspect - 2.0 / 1.2).abs() < 1e-3, "{}", blue.aspect);
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        assert!(near(blue.st(0.25, 0.63), (0.0, 0.0)), "hoist, lower edge: {:?}", blue.st(0.25, 0.63));
        assert!(near(blue.st(0.42, 0.73), (1.0, 1.0)), "fly, upper edge");
        assert!(near(blue.uv(0.5, 0.5), (0.335, 0.68)), "the cloth's centre is the rectangle's");
        // The same cloth a quarter turn round in the atlas (retail's neutral canvas).
        let turned = ClothUv::of(&quad([[0.50, 0.29], [0.50, 0.48], [0.40, 0.48], [0.40, 0.29]])).expect("cloth");
        assert!(near(turned.st(0.50, 0.29), (0.0, 0.0)) && near(turned.st(0.40, 0.48), (1.0, 1.0)));
        for cloth in [blue, turned] {
            // The banner is sampled through the material's transform of the mesh's atlas UVs.
            let m = cloth.banner_transform();
            let through = |u: f32, v: f32| {
                let p = m.transform_point2(Vec2::new(u, v));
                (p.x, p.y)
            };
            let (cu, cv) = cloth.uv(0.5, 0.5);
            assert!(near(through(cu, cv), (0.5, 0.5)), "cloth centre -> banner centre");
            let (hu, hv) = cloth.uv(0.0, 1.0);
            assert!(near(through(hu, hv), (0.0, 0.0)), "hoist top -> banner top left");
            let (fu, fv) = cloth.uv(1.0, 0.0);
            assert!(near(through(fu, fv), (1.0, 1.0)), "fly bottom -> banner bottom right");
            // Every corner of the cloth's rectangle stays on the banner.
            for (u, v) in [(0, 2), (0, 3), (1, 2), (1, 3)].map(|(a, b)| (cloth.rect[a], cloth.rect[b])) {
                let (x, y) = through(u, v);
                assert!((-1e-3..=1.001).contains(&x) && (-1e-3..=1.001).contains(&y), "({u}, {v}) -> ({x}, {y})");
            }
        }

        // A dark red atlas with one bright, unrelated patch far from the cloth.
        let (w, h) = (64u32, 64u32);
        let mut atlas = Vec::new();
        for i in 0..w * h {
            let (x, y) = (i % w, i / w);
            atlas.extend(if x >= 48 && y < 16 { [250, 250, 250, 255] } else { [96, 25, 23, 255] });
        }
        let red = [255, 0, 0];
        let (bw, bh) = BANNER_PX;
        let px = |img: &[u8], s: f32, t: f32| {
            let (x, y) = ((s * bw as f32) as u32, ((1.0 - t) * bh as f32) as u32);
            let i = ((y.min(bh - 1) * bw + x.min(bw - 1)) * 4) as usize;
            [img[i], img[i + 1], img[i + 2]]
        };
        let plain = cloth_banner_rgba(&atlas, w, h, &blue, red, crate::FlagEmblem::None);
        assert_eq!(plain.len(), (bw * bh * 4) as usize);
        // Bright: the open field is the holder's red at near full value, not a third of it.
        // (M81: the cloth is woven, so a patch of it is weighed, not one thread.)
        let field = patch_mean(&plain, 0.3, 0.5);
        assert!(field[0] > 195.0 && field[1] < 10.0 && field[2] < 10.0, "field {field:?}");
        let mean = plain.as_chunks::<4>().0.iter().map(|p| p[0] as f32).sum::<f32>() / (bw * bh) as f32;
        assert!(mean > 195.0, "mean red {mean}");
        // The hoist band and the hem are darker than the field.
        assert!(patch_mean(&plain, 0.025, 0.5)[0] < field[0] - 20.0 && patch_mean(&plain, 0.5, 0.985)[0] < field[0] - 10.0);
        // The emblem sits in the middle of the cloth and nowhere near its edges.
        let star = cloth_banner_rgba(&atlas, w, h, &blue, red, crate::FlagEmblem::UsStar);
        let centre = px(&star, 0.5, 0.5);
        assert!(centre[0] > 200 && centre[1] > 200 && centre[2] > 180, "white star at the centre: {centre:?}");
        for (s, t) in [(0.1, 0.5), (0.9, 0.5), (0.5, 0.06), (0.5, 0.94)] {
            assert_eq!(px(&star, s, t), px(&plain, s, t), "no emblem at ({s}, {t})");
        }
        // Round, not stretched: the disc reaches as far along the cloth as up it, in metres.
        let disc = |s: f32, t: f32| px(&star, s, t) != px(&plain, s, t);
        let r = BANNER_EMBLEM_RADIUS;
        assert!(disc(0.5 + r * 0.9 / blue.aspect, 0.5) && !disc(0.5 + r * 1.1 / blue.aspect, 0.5));
        assert!(disc(0.5, 0.5 + r * 0.9) && !disc(0.5, 0.5 + r * 1.1));
        // Upright: the five-pointed star has its point up (ink above the centre on the axis,
        // none straight below at the same reach).
        let white = |s: f32, t: f32| px(&star, s, t)[1] > 200;
        assert!(white(0.5, 0.5 + r * 0.8) && !white(0.5, 0.5 - r * 0.8), "star points up");
    }

    /// Mean colour (0..255) of the 12 x 12 texel patch of a banner centred on cloth `(s, t)`.
    fn patch_mean(banner: &[u8], s: f32, t: f32) -> [f32; 3] {
        let (bw, bh) = BANNER_PX;
        let (cx, cy) = ((s * bw as f32) as i64, ((1.0 - t) * bh as f32) as i64);
        let mut sum = [0.0f32; 3];
        let mut n = 0.0;
        for y in (cy - 6).max(0)..(cy + 6).min(bh as i64) {
            for x in (cx - 6).max(0)..(cx + 6).min(bw as i64) {
                let i = ((y as u32 * bw + x as u32) * 4) as usize;
                for k in 0..3 {
                    sum[k] += banner[i + k] as f32;
                }
                n += 1.0;
            }
        }
        sum.map(|c| c / n)
    }

    /// A flat cloth in the YZ plane: staff at `z = 0`, fly at `z = -2`, 1.2 m tall.
    fn cloth_quad(uvs: [[f32; 2]; 4]) -> RgmSubmesh {
        RgmSubmesh {
            name: "flag".into(),
            group_name: String::new(),
            material_name: "m".into(),
            part_kind: poz2_art::MeshPartKind::Body,
            pivot: [0.0; 3],
            positions: vec![[0.0, 0.2, 0.0], [0.0, 0.2, -2.0], [0.0, 1.4, -2.0], [0.0, 1.4, 0.0]],
            normals: vec![[1.0, 0.0, 0.0]; 4],
            uvs: uvs.to_vec(),
            uvs1: Vec::new(),
            own_share: Vec::new(),
            indices: vec![0, 1, 2, 0, 2, 3],
            joint_indices: Vec::new(),
            joint_weights: Vec::new(),
            bone_palette: Vec::new(),
        }
    }

    /// M81: a held point's flag is cloth, not a smooth dyed block: its colour carries a
    /// woven canvas grain that still shows when the texture is minified, lit folds, worn
    /// edges and stitched hems; a normal map of the same folds and threads is bound to
    /// its material, with tangents on the mesh to read it; and it is matte (0.92).
    #[test]
    fn m81_flag_cloth_is_woven_canvas_with_a_normal_map() {
        let whole = ClothUv::whole(1.6);
        let (w, h) = (64u32, 32u32);
        // A plain cloth with one soft bright fold standing a third of the way along.
        let mut atlas = Vec::new();
        for i in 0..w * h {
            let x = (i % w) as f32;
            let crest = (-((x - 21.0) / 5.0).powi(2)).exp();
            let v = (120.0 + 70.0 * crest) as u8;
            atlas.extend([v, v, v, 255]);
        }
        let flat = vec![150u8; (w * h * 4) as usize];
        let (bw, bh) = BANNER_PX;
        let red = [255, 0, 0];

        // --- The weave itself: rounded threads, over and under, no two alike.
        let t = CLOTH_THREAD_PX;
        let cell = |cx: u32, cy: u32| -> Vec<Vec<f32>> {
            (0..t).map(|y| (0..t).map(|x| canvas_weave_height(cx * t + x, cy * t + y)).collect()).collect()
        };
        let warp = cell(0, 0);
        let weft = cell(1, 0);
        // The warp thread runs down the cloth: round across `x`, crowned along `y`.
        assert!(warp[1][1] > warp[1][0] + 0.15 && warp[1][2] > warp[1][3] + 0.15, "round across: {warp:?}");
        assert!(warp[1][1] > warp[0][1] && warp[2][1] > warp[3][1], "crowned along: {warp:?}");
        // Its neighbour is a weft thread: the same shape a quarter turn round.
        assert!(weft[1][1] > weft[0][1] + 0.15 && weft[2][1] > weft[3][1] + 0.15, "round across: {weft:?}");
        let heights: Vec<f32> = (0..64).flat_map(|y| (0..64).map(move |x| canvas_weave_height(x, y))).collect();
        assert!(heights.iter().all(|v| (0.0..=1.0).contains(v)));
        let crowns: std::collections::HashSet<u32> =
            (0..16).map(|c| (canvas_weave_height(c * t * 2 + 1, 1) * 1000.0) as u32).collect();
        assert!(crowns.len() >= 8, "slubbed: yarns differ in thickness ({} kinds)", crowns.len());

        // --- The colour: fabric grain variance, at full size and minified.
        let banner = cloth_banner_rgba(&flat, w, h, &whole, red, crate::FlagEmblem::None);
        let reds = |x0: u32, y0: u32, n: u32| -> Vec<f32> {
            (0..n).flat_map(|y| (0..n).map(move |x| (x, y))).map(|(x, y)| banner[(((y0 + y) * bw + x0 + x) * 4) as usize] as f32).collect()
        };
        let spread = |v: &[f32]| {
            let mean = v.iter().sum::<f32>() / v.len() as f32;
            ((v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt() / mean, mean)
        };
        // An open patch of the field, clear of the emblem's place, the hems and the hoist.
        let (x0, y0, n) = (64u32, 96u32, 64u32);
        let texels = reds(x0, y0, n);
        let (grain, mean) = spread(&texels);
        assert!(grain > 0.035, "thread-level grain {grain} (a flat sheet has none)");
        assert!(mean > 190.0, "still the holder's colour at near full value: {mean}");
        let (lo, hi) = texels.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        assert!(hi - lo > 40.0, "threads from gap to crown: {lo}..{hi}");
        // Neighbouring texels differ (a weave), they are not one smooth gradient.
        let rough = texels.chunks_exact(n as usize).flat_map(|row| row.windows(2).map(|p| (p[0] - p[1]).abs())).sum::<f32>()
            / (n * (n - 1)) as f32;
        assert!(rough > 6.0, "texel to texel {rough}");
        // Minified four times (the flag a hundred pixels wide): slubs, dye patches and the
        // wind ripple still vary the cloth; M80's two-texel checker averaged to nothing.
        let blocks: Vec<f32> = (0..n / 4)
            .flat_map(|by| (0..n / 4).map(move |bx| (bx, by)))
            .map(|(bx, by)| reds(x0 + bx * 4, y0 + by * 4, 4).iter().sum::<f32>() / 16.0)
            .collect();
        let (coarse, _) = spread(&blocks);
        assert!(coarse > 0.012, "grain left after a 4x minify: {coarse}");

        // --- Folds: the crest of the painted fold is lit, the trough beside it is not.
        let folded = cloth_banner_rgba(&atlas, w, h, &whole, red, crate::FlagEmblem::None);
        let crest_s = 21.5 / w as f32;
        let (crest, trough) = (patch_mean(&folded, crest_s, 0.5)[0], patch_mean(&folded, crest_s + 0.16, 0.5)[0]);
        assert!(crest > trough + 35.0, "fold crest {crest} against trough {trough}");

        // --- Worn edges and stitched hems.
        let grey_share = |p: [f32; 3]| p[1] / p[0].max(1.0);
        let (edge, middle) = (patch_mean(&banner, 0.4, 0.995), patch_mean(&banner, 0.4, 0.7));
        assert!(grey_share(edge) > grey_share(middle) + 0.03, "a frayed, bleached edge: {edge:?} against {middle:?}");
        assert!(middle[1] < 4.0, "the open field keeps its dye: {middle:?}");
        let row = |tt: f32| -> Vec<u8> {
            let y = ((1.0 - tt) * bh as f32) as u32;
            (bw / 8..bw * 7 / 8).map(|x| banner[((y * bw + x) * 4 + 1) as usize]).collect()
        };
        let sewn = |r: &[u8]| r.iter().filter(|g| **g > 90).count() as f32 / r.len() as f32;
        let (hem_top, hem_bottom, open) = (sewn(&row(0.945)), sewn(&row(0.055)), sewn(&row(0.6)));
        assert!((0.45..0.80).contains(&hem_top) && (0.45..0.80).contains(&hem_bottom), "dashes: {hem_top} {hem_bottom}");
        assert_eq!(open, 0.0, "no thread across the field");
        // The stitches are dashes: runs of thread and of cloth, each a few texels long.
        let top = row(0.945);
        let runs = top.windows(2).filter(|p| (p[0] > 90) != (p[1] > 90)).count();
        assert!(runs as u32 >= (bw * 3 / 4) / STITCH_PERIOD_PX, "{runs} ends of stitches");

        // --- The normal map: the same relief, as slopes.
        let normal = cloth_banner_normal_rgba(&atlas, w, h, &whole);
        assert_eq!(normal.len(), (bw * bh * 4) as usize);
        let n_at = |x: u32, y: u32| {
            let i = ((y * bw + x) * 4) as usize;
            Vec3::new(normal[i] as f32, normal[i + 1] as f32, normal[i + 2] as f32) / 127.5 - Vec3::ONE
        };
        let mut sum = Vec3::ZERO;
        let mut tilted = 0;
        for y in 0..bh {
            for x in 0..bw {
                let v = n_at(x, y);
                assert!(v.z > 0.35 && (v.length() - 1.0).abs() < 0.03, "({x}, {y}): {v:?}");
                sum += v;
                tilted += usize::from(v.x.abs() > 0.06 || v.y.abs() > 0.06);
            }
        }
        let mean = sum / (bw * bh) as f32;
        assert!(mean.x.abs() < 0.05 && mean.y.abs() < 0.05 && mean.z > 0.85, "faces out on average: {mean:?}");
        assert!(tilted as f32 > 0.5 * (bw * bh) as f32, "not a flat map: {tilted} tilted texels");
        // A thread: its two flanks lean apart. Cell (0, 0) is a warp thread, round across x.
        let flank = |x: u32| (0..t).map(|y| n_at(40 * t + x, 30 * t + y).x).sum::<f32>() / t as f32;
        assert!(flank(0) < -0.05 && flank(t - 1) > 0.05, "thread flanks {} {}", flank(0), flank(t - 1));
        // The fold: the cloth leans away from the crest on both sides (weave averaged out).
        let lean = |s: f32| {
            let (cx, cy) = ((s * bw as f32) as u32, bh / 2);
            let mut v = 0.0;
            for y in cy - 8..cy + 8 {
                for x in cx - 8..cx + 8 {
                    v += n_at(x, y).x;
                }
            }
            v / 256.0
        };
        let (before, after) = (lean(crest_s - 0.06), lean(crest_s + 0.06));
        assert!(before < -0.02 && after > 0.02, "fold slopes {before} {after}");
        // It is the relief the colours were lit from.
        let relief = BannerRelief::of(&atlas, w, h, &whole);
        assert_eq!((relief.fold.len(), relief.drape.len(), relief.height.len()), ((bw * bh) as usize, (bw * bh) as usize, (bw * bh) as usize));
        assert!(relief.fold.iter().all(|f| (0.60..=1.32).contains(f)));
        let deepest = relief.fold.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        // The painted crest stands above M80's 1.22 cap, and well clear of the cloth round it.
        assert!(deepest.1 > 1.25 && deepest.1 - deepest.0 > 0.35, "fold depth kept: {deepest:?}");

        // --- The image and the material.
        let image = banner_normal_image(normal);
        assert_eq!(image.texture_descriptor.format, TextureFormat::Rg8Unorm);
        assert_eq!((image.texture_descriptor.size.width, image.texture_descriptor.size.height), BANNER_PX);
        assert!(image.texture_descriptor.mip_level_count > 4, "mipmapped");
        let material = banner_material(Handle::default(), Some(Handle::weak_from_u128(81)), &whole);
        assert!(material.normal_map_texture.is_some(), "the cloth's normal map is bound");
        assert!(!material.flip_normal_map_y, "the map is made for the mesh's own tangents");
        assert_eq!(material.perceptual_roughness, 0.92);
        assert_eq!(CLOTH_ROUGHNESS, 0.92);
        assert!(material.double_sided && material.cull_mode.is_none() && material.metallic == 0.0);
        assert_eq!(material.uv_transform, whole.banner_transform(), "read through the cloth's own rectangle");
        assert_eq!(dyed_cloth_material([1, 2, 3], Handle::default()).perceptual_roughness, CLOTH_ROUGHNESS);

        // --- The mesh: tangents that follow the banner, on every waving frame.
        for uvs in [
            [[0.25, 0.63], [0.42, 0.63], [0.42, 0.73], [0.25, 0.73]],
            // The same cloth a quarter turn round in its atlas.
            [[0.50, 0.29], [0.50, 0.48], [0.40, 0.48], [0.40, 0.29]],
        ] {
            let sub = cloth_quad(uvs);
            for phase in [0.0, 0.3, 0.75] {
                let frame = wave_frame(&sub, phase);
                assert_eq!(frame.banner_tangents.len(), frame.positions.len());
                for (tangent, normal) in frame.banner_tangents.iter().zip(&frame.normals) {
                    let (t3, n3) = (Vec3::new(tangent[0], tangent[1], tangent[2]), Vec3::from(*normal));
                    assert!((t3.length() - 1.0).abs() < 1e-3 && t3.dot(n3).abs() < 1e-3, "{tangent:?} on {normal:?}");
                    // Hoist to fly: the staff is at z = 0 and the fly at z = -2.
                    assert!(t3.z < -0.5, "the tangent runs to the fly: {t3:?}");
                    // And the bitangent runs down the cloth, the banner's +y.
                    assert!((tangent[3] * n3.cross(t3)).dot(Vec3::NEG_Y) > 0.9, "{tangent:?}");
                }
            }
            for kind in [ClothTangents::Banner, ClothTangents::Atlas] {
                let mesh = cloth_frame_mesh(&sub, 0.3, kind);
                assert!(mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some(), "{kind:?} tangents");
                assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some() && mesh.indices().is_some());
            }
        }
    }

    /// M81: a flag is one sheet of cloth, not a slab. Retail's cloth is two sheets a few
    /// centimetres apart, one facing each way; drawn two-sided both showed, the far one
    /// past the near one's edge. One is kept, moved to the middle of the two.
    #[test]
    fn m81_flag_cloth_is_one_sheet_not_a_thick_block() {
        let uvs = [[0.25, 0.63], [0.42, 0.63], [0.42, 0.73], [0.25, 0.73]];
        // The retail shape: the front sheet at x = +0.03, the back sheet at x = -0.01
        // with its triangles wound the other way.
        let mut slab = cloth_quad(uvs);
        for p in &mut slab.positions {
            p[0] = 0.03;
        }
        let back: Vec<[f32; 3]> = slab.positions.iter().map(|p| [-0.01, p[1], p[2]]).collect();
        slab.positions.extend(back);
        slab.normals.extend([[-1.0, 0.0, 0.0]; 4]);
        slab.uvs.extend(uvs);
        slab.indices.extend([4, 6, 5, 4, 7, 6]);
        let at = model_positions(&slab);
        let (kept, to_middle) = single_sheet(&slab, &at, Vec3::X);
        assert_eq!(kept, vec![0, 1, 2, 0, 2, 3], "the sheet facing the cloth's normals is kept");
        assert!((to_middle + 0.02).abs() < 1e-5, "moved half the 4 cm gap: {to_middle}");

        for phase in [0.0, 0.4] {
            let frame = wave_frame(&slab, phase);
            assert_eq!(frame.indices, kept);
            // Every drawn triangle faces the way its normals do, and the sheet is in the
            // middle of where the two were (x = 0.01), bent only by the wave.
            for tri in frame.indices.as_chunks::<3>().0 {
                let [a, b, c] = tri.map(|i| Vec3::from(frame.positions[i as usize]));
                let n = Vec3::from(frame.normals[tri[0] as usize]);
                assert!((b - a).cross(c - a).dot(n) > 0.0, "triangle {tri:?} faces against its normal");
            }
            // At the staff (z = 0) the wave is still: the sheet stands at the middle.
            assert!((frame.positions[0][0] - 0.01).abs() < 1e-4, "{:?}", frame.positions[0]);
            let mesh = cloth_frame_mesh(&slab, phase, ClothTangents::Banner);
            assert_eq!(mesh.indices().unwrap().len(), 6, "one sheet is drawn");
        }
        // A cloth that is one sheet already is drawn whole, where it is.
        let sheet = cloth_quad(uvs);
        let (all, shift) = single_sheet(&sheet, &model_positions(&sheet), Vec3::X);
        assert_eq!((all, shift), (sheet.indices.clone(), 0.0));
        // And one that faces the other way throughout is not thrown away.
        let mut turned = cloth_quad(uvs);
        turned.indices = vec![0, 2, 1, 0, 3, 2];
        let (all, shift) = single_sheet(&turned, &model_positions(&turned), Vec3::X);
        assert_eq!((all, shift), (turned.indices.clone(), 0.0));

        // Live: the install's cloths are such slabs, and each is drawn as one sheet.
        let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
        let model = RgmModel::parse_with_strip_filter(&vfs.read(FLAGS_RGM).unwrap(), |n| n == "flag").unwrap();
        let sub = model.submeshes.iter().find(|s| !s.indices.is_empty()).unwrap();
        let at = model_positions(sub);
        let (kept, to_middle) = single_sheet(sub, &at, Vec3::X);
        assert_eq!(kept.len() * 2, sub.indices.len(), "half of retail's {} triangles", sub.indices.len() / 3);
        assert!((0.01..0.04).contains(&to_middle.abs()), "retail's sheets are {} m apart", to_middle.abs() * 2.0);
        let thin = |indices: &[u32]| {
            let (lo, hi) = indices.iter().fold((f32::MAX, f32::MIN), |(lo, hi), i| (lo.min(at[*i as usize].x), hi.max(at[*i as usize].x)));
            hi - lo
        };
        assert!(thin(&sub.indices) > 0.03 && thin(&kept) < 0.005, "slab {} m, sheet {} m", thin(&sub.indices), thin(&kept));
        let (mut meshes, mut materials, mut images) =
            (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let art = PointArt::load(&vfs, &mut meshes, &mut materials, &mut images).expect("retail point art");
        for victory in [false, true] {
            for side in FlagSide::ALL {
                let mesh = meshes.get(&art.cloth_frame(side, victory).0).expect("cloth frame");
                assert_eq!(mesh.indices().unwrap().len(), 36 * 3, "{side:?} {victory}: one 36-triangle sheet");
            }
        }
    }

    /// M81 live: every cloth of the install is matte and normal-mapped. The neutral canvas
    /// binds retail's own `tex_capture_nrm`; a held point's cloth carries a banner normal
    /// map of its own folds, and tangents on every frame.
    #[test]
    fn m81_retail_flag_cloths_are_normal_mapped() {
        let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
        let (mut meshes, mut materials, mut images) =
            (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let art = PointArt::load(&vfs, &mut meshes, &mut materials, &mut images).expect("retail point art");
        for victory in [false, true] {
            for side in FlagSide::ALL {
                let plain = materials.get(&art.cloth_material(side, victory)).expect("cloth material");
                assert_eq!(plain.perceptual_roughness, CLOTH_ROUGHNESS, "{side:?} {victory}");
                let (frame, banner_normal) = art.cloth_frame(side, victory);
                let mesh = meshes.get(&frame).expect("cloth frame");
                assert!(mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some(), "{side:?} {victory}: tangents");
                if side == FlagSide::Neutral {
                    let nrm = plain.normal_map_texture.as_ref().expect("retail tex_capture_nrm on the canvas");
                    assert!(plain.flip_normal_map_y, "retail normal maps are DirectX");
                    let image = images.get(nrm).expect("normal image");
                    assert_eq!(image.texture_descriptor.format, TextureFormat::Rg8Unorm);
                } else {
                    let image = images.get(&banner_normal).expect("banner normal map");
                    assert_eq!((image.texture_descriptor.size.width, image.texture_descriptor.size.height), BANNER_PX);
                    // Real relief: the live cloth's folds and threads tilt the map.
                    let n = (BANNER_PX.0 * BANNER_PX.1) as usize;
                    let tilted = image.data[..n * 2].as_chunks::<2>().0.iter().filter(|p| p[0].abs_diff(128) > 8 || p[1].abs_diff(128) > 8).count();
                    assert!(tilted as f32 > 0.4 * n as f32, "{side:?} {victory}: {tilted} tilted texels");
                    let (w, h, atlas) = art.cloth_atlas(side, victory);
                    let banner = cloth_banner_rgba(atlas, *w, *h, &art.cloth_uv(side, victory), [40, 90, 200], crate::FlagEmblem::UsStar);
                    let blue: Vec<f32> = (0..48u32)
                        .flat_map(|y| (0..48u32).map(move |x| (x, y)))
                        .map(|(x, y)| banner[(((104 + y) * BANNER_PX.0 + 40 + x) * 4 + 2) as usize] as f32)
                        .collect();
                    let mean = blue.iter().sum::<f32>() / blue.len() as f32;
                    let sd = (blue.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / blue.len() as f32).sqrt();
                    assert!(sd / mean > 0.035, "{side:?} {victory}: fabric grain {}", sd / mean);
                }
            }
        }
    }

    /// M80: the install's six cloths: each rectangle is a small part of its atlas, its own
    /// colour (blue, red, canvas), and a banner dyed for it is bright and carries the emblem.
    #[test]
    fn m80_retail_cloths_map_to_their_own_atlas_rectangles() {
        let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
        let (mut meshes, mut materials, mut images) =
            (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let art = PointArt::load(&vfs, &mut meshes, &mut materials, &mut images).expect("retail point art");
        for victory in [false, true] {
            for side in FlagSide::ALL {
                let uv = art.cloth_uv(side, victory);
                let (w, h, atlas) = art.cloth_atlas(side, victory);
                let [u0, u1, v0, v1] = uv.rect;
                assert!(u0 >= -1e-3 && u1 <= 1.001 && v0 >= -1e-3 && v1 <= 1.001, "{side:?} {victory}: {uv:?}");
                let share = (u1 - u0) * (v1 - v0);
                assert!((0.005..0.06).contains(&share), "{side:?} {victory}: the cloth is {share} of its atlas");
                assert!((1.2..1.8).contains(&uv.aspect), "{side:?} {victory}: aspect {}", uv.aspect);
                // The fit is exact to a texel: retail cloths are flat rectangles of the atlas.
                for (s, t) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.5)] {
                    let (u, v) = uv.uv(s, t);
                    let (s2, t2) = uv.st(u, v);
                    assert!((s - s2).abs() < 0.02 && (t - t2).abs() < 0.02, "{side:?} {victory}: ({s}, {t}) -> ({s2}, {t2})");
                    assert!(u > u0 - 0.01 && u < u1 + 0.01 && v > v0 - 0.01 && v < v1 + 0.01, "({s}, {t}) left the rectangle");
                }
                // The middle of the rectangle is the cloth's own colour.
                let (cu, cv) = uv.uv(0.5, 0.5);
                let i = (((cv * *h as f32) as u32).min(h - 1) * w + ((cu * *w as f32) as u32).min(w - 1)) as usize * 4;
                let p = [atlas[i] as i32, atlas[i + 1] as i32, atlas[i + 2] as i32];
                match side {
                    FlagSide::Friendly => assert!(p[2] > p[0] + 40, "{victory}: blue cloth, got {p:?}"),
                    FlagSide::Enemy => assert!(p[0] > p[2] + 40, "{victory}: red cloth, got {p:?}"),
                    FlagSide::Neutral => assert!((p[0] - p[2]).abs() < 40, "{victory}: canvas, got {p:?}"),
                }
                let banner = cloth_banner_rgba(atlas, *w, *h, &uv, [255, 0, 0], crate::FlagEmblem::Balkenkreuz);
                let n = (BANNER_PX.0 * BANNER_PX.1) as usize;
                let centre = &banner[(n / 2 + BANNER_PX.0 as usize / 2) * 4..][..3];
                assert!(centre.iter().all(|c| *c < 40), "{side:?} {victory}: black cross at the centre, got {centre:?}");
                let field = patch_mean(&banner, 0.125, 0.5);
                assert!(field[0] > 150.0 && field[1] < 12.0, "{side:?} {victory}: bright red field, got {field:?}");
            }
        }
    }

    /// The install's point models: a mast about 11 m tall, the cloth raised to its tip, and
    /// no broken mast or loose wire among the parts.
    #[test]
    fn m71_retail_point_models_load_from_the_live_install() {
        assert!(standing_strip("pole_healthy") && standing_strip("Phys_dmg_02") && standing_strip("GEO_victoryPoint"));
        for gone in ["dmg_pole", "Phys_dmg_pole_01", "uncaptured_ropes", "GEO_redFlag", "enemy_flag", "GEO_barbedWire"] {
            assert!(!standing_strip(gone), "{gone}");
        }
        let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
        for kind in POINT_KINDS {
            let model = RgmModel::parse_with_strip_filter(&vfs.read(point_rgm(kind)).unwrap(), standing_strip).unwrap();
            let top = model
                .submeshes
                .iter()
                .map(|s| drawn_bounds(s, &model_positions(s)).1.y)
                .fold(f32::MIN, f32::max);
            assert!((top - point_top_m(kind)).abs() < 0.05, "{kind:?}: {top}");
        }
        let (mut meshes, mut materials, mut images) =
            (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let art = PointArt::load(&vfs, &mut meshes, &mut materials, &mut images).expect("retail point art");
        let (lo, hi) = art.rest(false);
        assert!((1.0..1.4).contains(&(hi - lo)) && hi < 10.98 && hi > 10.5, "{lo}..{hi}");
        assert_eq!(hoist_drop(PointKind::Fuel, (lo, hi), 1.0), 0.0);
        assert!((lo - hoist_drop(PointKind::Fuel, (lo, hi), 0.0) - HOIST_LOW_M).abs() < 1e-4);
        assert_eq!(hoist_drop(PointKind::Victory, art.rest(true), 0.0), 0.0);
        // Neutral, blue and red are three cloths.
        let of = |side| art.cloths[&(side, false)].frames[0].id();
        assert!(of(FlagSide::Friendly) != of(FlagSide::Enemy) && of(FlagSide::Enemy) != of(FlagSide::Neutral));
        // The wave leaves the staff edge alone.
        let model = RgmModel::parse_with_strip_filter(&vfs.read(FLAGS_RGM).unwrap(), |n| n == "flag").unwrap();
        let sub = model.submeshes.iter().find(|s| !s.indices.is_empty()).unwrap();
        let still = model_positions(sub);
        let (moved, normals) = waved(sub, 0.3);
        let (lo, hi) = drawn_bounds(sub, &still);
        let mut most = 0.0f32;
        for i in sub.indices.iter().map(|i| *i as usize) {
            let off = (Vec3::from(moved[i]) - still[i]).length();
            if (still[i].z - hi.z).abs() < 0.02 && lo.z < -1.0 {
                // (M81: by no more than the step that centres the one sheet kept of two.)
                assert!(off < 0.03, "staff edge moved {off}");
            }
            most = most.max(off);
            assert!((Vec3::from(normals[i]).length() - 1.0).abs() < 1e-3);
        }
        assert!((0.05..0.25).contains(&most), "wave {most}");
    }

    /// M85: a point that is taken flies the side's plain cloth until its banner is painted,
    /// and nobody waits for that; two points of the same holder share the banner.
    #[test]
    fn m85_a_banner_is_painted_in_the_background() {
        let Some(vfs) = crate::british_model_tests::live_vfs() else { return };
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Mesh>()
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .add_systems(Update, sync_retail_flags);
        let (mut meshes, mut materials, mut images) =
            (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default(), Assets::<Image>::default());
        let art = PointArt::load(&vfs, &mut meshes, &mut materials, &mut images).expect("retail point art");
        let mut sim = crate::m20_replay_tests::flat_world(5);
        let kind = PointKind::Strategic;
        sim.points.clear();
        for (i, team) in [None, Some(0), Some(0), Some(1)].into_iter().enumerate() {
            sim.points.push(CapturePoint { id: i as PointId, x: i as f32 * 20.0, kind, ..point(team, None) });
        }
        let plain = |side| art.cloth_material(side, false);
        let cloths = [FlagSide::Neutral, FlagSide::Friendly, FlagSide::Friendly, FlagSide::Enemy].map(plain);
        let world = app.world_mut();
        art.spawn(&mut world.commands(), &sim);
        world.flush();
        (*world.resource_mut::<Assets<Mesh>>(), *world.resource_mut::<Assets<Image>>()) = (meshes, images);
        *world.resource_mut::<Assets<StandardMaterial>>() = materials;
        world.insert_resource(crate::m21_render_clarity_tests::sim_with(sim, crate::FogPov::ObserverAll));
        world.insert_resource(crate::SharedAssets { point_art: Some(art), ..default() });
        let worn = |app: &mut App| -> Vec<Handle<StandardMaterial>> {
            let world = app.world_mut();
            let mut flags: Vec<_> = world.query::<(&RetailFlag, &MeshMaterial3d<StandardMaterial>)>().iter(world).collect();
            flags.sort_by_key(|(flag, _)| flag.point_id);
            flags.into_iter().map(|(_, m)| m.0.clone()).collect()
        };
        app.update();
        assert_eq!(worn(&mut app), cloths, "at first, each side's plain cloth");
        let began = std::time::Instant::now();
        while worn(&mut app)[1] == cloths[1] || worn(&mut app)[3] == cloths[3] {
            assert!(began.elapsed().as_secs() < 60, "no banner is painted");
            std::thread::sleep(std::time::Duration::from_millis(2));
            app.update();
        }
        let now = worn(&mut app);
        assert!(now[0] == cloths[0] && now[1] == now[2] && now[1] != now[3], "{now:?}");
        let (materials, images) = (app.world().resource::<Assets<StandardMaterial>>(), app.world().resource::<Assets<Image>>());
        for banner in [&now[1], &now[3]] {
            let painted = materials.get(banner).unwrap().base_color_texture.as_ref().and_then(|t| images.get(t)).unwrap();
            assert_eq!((painted.width(), painted.height()), BANNER_PX);
        }
    }

    /// M82: a flag waves on every display frame. It had 12 shapes played at 11 a second,
    /// so the cloth snapped to a new shape every 91 ms (five or six 60 Hz frames) and
    /// jumped up to a third of its swing each time.
    #[test]
    fn m82_flag_wave_is_smooth_at_sixty_frames_a_second() {
        assert!(WAVE_FRAMES >= 36, "{WAVE_FRAMES} frames");
        assert!(WAVE_FPS >= 36.0, "{WAVE_FPS} frames a second");
        // One wave still takes about a second, as before (12 frames at 11 a second).
        let period = WAVE_FRAMES as f32 / WAVE_FPS;
        assert!((0.9..=1.25).contains(&period), "one wave takes {period} s");

        // Played at 60 Hz the cloth shows a new shape on every frame, in order, wrapping
        // from the last to the first, and never skips more than one.
        let shown: Vec<usize> = (0..240).map(|f| wave_frame_index(f as f32 / 60.0, 0.0, WAVE_FRAMES)).collect();
        assert_eq!(shown[0], 0);
        let mut changed = 0;
        for w in shown.windows(2) {
            let step = (w[1] + WAVE_FRAMES - w[0]) % WAVE_FRAMES;
            assert!(step <= 2, "a jump of {step} frames from {} to {}", w[0], w[1]);
            changed += usize::from(step > 0);
        }
        assert!(changed >= 230, "a new shape on {changed} of 239 frames");
        let seen: std::collections::HashSet<usize> = shown.iter().copied().collect();
        assert_eq!(seen.len(), WAVE_FRAMES, "every shape is played");
        // At 30 Hz it still never skips more than three.
        for f in 0..120 {
            let (a, b) = (wave_frame_index(f as f32 / 30.0, 0.0, WAVE_FRAMES), wave_frame_index((f + 1) as f32 / 30.0, 0.0, WAVE_FRAMES));
            assert!((b + WAVE_FRAMES - a) % WAVE_FRAMES <= 3);
        }
        // Neighbouring points are out of step, and the index is always in range.
        assert_ne!(wave_frame_index(1.0, 0.19, WAVE_FRAMES), wave_frame_index(1.0, 0.38, WAVE_FRAMES));
        for (now, offset, frames) in [(0.0, 0.0, 0), (-3.0, 0.0, 12), (9000.123, 7.41, 64), (0.999, 0.999, 1)] {
            let i = wave_frame_index(now, offset, frames);
            assert!(i < frames.max(1), "{i} of {frames}");
        }

        // The cloth itself: from one shape to the next no vertex moves more than a
        // ninth of the wave's swing, under a quarter of the old jump, and the last shape
        // leads back into the first.
        let sub = cloth_quad([[0.25, 0.63], [0.42, 0.63], [0.42, 0.73], [0.25, 0.73]]);
        let shape = |i: usize| wave_frame(&sub, (i % WAVE_FRAMES) as f32 / WAVE_FRAMES as f32).positions;
        let gap = |a: &[[f32; 3]], b: &[[f32; 3]]| {
            a.iter().zip(b).map(|(p, q)| (Vec3::from(*p) - Vec3::from(*q)).length()).fold(0.0f32, f32::max)
        };
        let shapes: Vec<Vec<[f32; 3]>> = (0..WAVE_FRAMES).map(shape).collect();
        let swing = shapes.iter().map(|s| gap(s, &shapes[0])).fold(0.0f32, f32::max);
        assert!(swing > 1e-3, "the cloth waves: {swing}");
        let old = |i: usize| wave_frame(&sub, (i % 12) as f32 / 12.0).positions;
        let old_step = (0..12).map(|i| gap(&old(i), &old(i + 1))).fold(0.0f32, f32::max);
        for i in 0..WAVE_FRAMES {
            let step = gap(&shapes[i], &shapes[(i + 1) % WAVE_FRAMES]);
            assert!(step <= swing * 0.11, "shape {i} to the next moves {step} of a {swing} swing");
            assert!(step < old_step * 0.25, "{step} against the old {old_step}");
        }
    }

    /// M79: dyed retail capture flags stamp the holding army's emblem and woven grain
    /// instead of a flat solid team-color rectangle.
    #[test]
    fn m79_dyed_capture_flag_stamps_emblem_and_weave() {
        let flat = vec![200u8; 64 * 32 * 4];
        let purple = [130, 50, 170];
        let whole = crate::capture_points::ClothUv::whole(1.5);
        let plain = crate::capture_points::cloth_banner_rgba(&flat, 64, 32, &whole, purple, crate::FlagEmblem::None);
        let iron = crate::capture_points::cloth_banner_rgba(&flat, 64, 32, &whole, purple, crate::FlagEmblem::IronCross);
        assert_ne!(plain, iron, "emblem must stamp onto dyed flag cloth");
        let unique_lumas: std::collections::HashSet<u8> = plain.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        assert!(unique_lumas.len() > 4, "woven grain + folds must vary across the cloth");
    }
}
