//! What lies in the craters of [`SimWorld::dynamic_craters`].
//!
//! The hole of a crater, its rim and its burn are in the ground's own mesh
//! ([`crate::dig_shell_craters_into_terrain`]), and a Light one is no more than that. Drawn on
//! top is only what a height field cannot show: the clods a heavy shell heaps round its pit,
//! the mark of a fire that dug no hole, and the plane that lies in the crater it made. Each of
//! those belongs to one crater and goes with it: a heavier shell's crater has a new id.

use crate::battlefield_jump::BattleTime;
use crate::debris_fx::LumpGeometry;
use crate::ice_surface::SurfaceHeight;
use crate::{
    CombatVfxState, M43VfxAssets, MapScopedEntity, PuffSpec, SharedAssets, SimResource, SimWorld, SmokeTone,
    TerrainCraterDeform, crater_offset_at, crater_only_burns, incendiary_fire_under, spawn_volumetric_puff,
};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use poz2_sim::commanders::anti_aircraft::PLANE_CRASH_SMOKE_SECS;
use poz2_sim::{CoverLevel, DynamicCrater};
use std::collections::{HashMap, HashSet};
use std::f32::consts::TAU;

/// What a crater has on top of the ground it is dug into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CraterLook {
    /// Nothing: the ground shows all of it.
    Ground,
    /// The burn of a fire that dug no hole.
    Burn,
    /// Clods of churned earth all round the rim.
    Clods,
}

/// What lies on the ground of one crater.
#[derive(Component)]
pub(crate) struct ShellCraterVisual {
    pub(crate) crater: DynamicCrater,
    look: CraterLook,
    /// Heights of the ground it was laid on.
    seat: Vec<f32>,
}

/// A fixed number in `0..1` for `(seed, k)`.
fn roll(seed: u32, k: u32) -> f32 {
    let mut v = seed.wrapping_mul(0x9e37_79b1) ^ k.wrapping_add(1).wrapping_mul(0x85eb_ca77);
    v = (v ^ v >> 15).wrapping_mul(0x846c_a68b);
    v = (v ^ v >> 13).wrapping_mul(0x7feb_352d);
    ((v ^ v >> 16) >> 8) as f32 / (1u32 << 24) as f32
}

/// The ground as it is drawn: the craters are in it.
fn drawn_ground(world: &SimWorld, dug: Option<&TerrainCraterDeform>, x: f32, z: f32) -> f32 {
    world.dug_surface_at(x, z, crater_offset_at(dug, x, z))
}

/// Whether what stood on `was` hangs in the air or sticks in the ground on `is`.
fn unseated(was: &[f32], is: &[f32]) -> bool {
    was.len() != is.len() || was.iter().zip(is).any(|(a, b)| (a - b).abs() > 0.01)
}

pub(crate) fn crater_look(world: &SimWorld, dug: Option<&TerrainCraterDeform>, c: &DynamicCrater) -> CraterLook {
    let burnt = dug.and_then(|d| d.only_burnt(c.id));
    if burnt.unwrap_or_else(|| crater_only_burns(world, c.id, c.x, c.z)) {
        CraterLook::Burn
    } else if c.cover == CoverLevel::Heavy {
        CraterLook::Clods
    } else {
        CraterLook::Ground
    }
}

/// One clod on a rim: where, from the crater's middle, and how large (m).
struct Clod {
    at: Vec2,
    size: Vec3,
    turn: Quat,
}

/// The clods round heavy crater `c`: thick on the rim, thinner and smaller outwards.
fn rim_clods(c: &DynamicCrater) -> Vec<Clod> {
    let count = (c.radius * 8.0) as u32;
    let clod = |i: u32| {
        let r = |k: u32| roll(c.id ^ 0x5bd1, i * 8 + k);
        let angle = (i as f32 + 0.9 * r(0)) / count as f32 * TAU;
        let out = r(1) * r(1);
        let away = c.radius * (0.9 + 0.5 * out);
        let size = (0.2 + 0.42 * r(2) * r(2)) * (1.0 - 0.5 * out);
        Clod {
            at: Vec2::from_angle(angle) * away,
            size: size * Vec3::new(1.0 + 0.5 * r(3), 0.6 + 0.3 * r(4), 1.0),
            turn: Quat::from_euler(EulerRot::YXZ, r(5) * TAU, 0.5 * r(6) - 0.25, 0.5 * r(7) - 0.25),
        }
    };
    (0..count).map(clod).collect()
}

/// `clods` in one mesh around a point `mid` high, each a third sunk into the ground under it.
fn clods_mesh(shapes: &[LumpGeometry], clods: &[Clod], seat: &[f32], mid: f32) -> Mesh {
    let mut all = LumpGeometry::default();
    for (i, (clod, ground)) in clods.iter().zip(seat).enumerate() {
        let at = Vec3::new(clod.at.x, ground - mid + clod.size.y * 0.17, clod.at.y);
        let by = Transform { translation: at, rotation: clod.turn, scale: clod.size };
        all.join(&shapes[i % shapes.len()], by);
    }
    all.mesh()
}

/// Lays clods and burns round the craters there are, once their hole is in the ground, and
/// takes them away with the crater.
pub(crate) fn sync_crater_visuals(
    mut commands: Commands,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    m43: Option<Res<M43VfxAssets>>,
    dug: Option<Res<TerrainCraterDeform>>,
    mut meshes: Option<ResMut<Assets<Mesh>>>,
    mut shapes: Local<Vec<LumpGeometry>>,
    mut seated_at: Local<u32>,
    drawn: Query<(Entity, &ShellCraterVisual)>,
) {
    let world = &sim.world;
    if world.craters.is_empty() && drawn.is_empty() {
        return;
    }
    let dug = dug.as_deref();
    let ground = |x: f32, z: f32| drawn_ground(world, dug, x, z);
    // The ground only moves when it is written anew.
    let revision = dug.map_or(0, |d| d.revision);
    let moved = std::mem::replace(&mut *seated_at, revision) != revision;
    let craters = world.dynamic_craters();
    let live: HashMap<u32, &DynamicCrater> = craters.iter().map(|c| (c.id, c)).collect();
    let seat = |c: &DynamicCrater, look: CraterLook| -> Vec<f32> {
        match look {
            CraterLook::Ground => Vec::new(),
            CraterLook::Burn => vec![ground(c.x, c.z)],
            CraterLook::Clods => rim_clods(c).iter().map(|k| ground(c.x + k.at.x, c.z + k.at.y)).collect(),
        }
    };
    let mut have = HashSet::new();
    for (entity, v) in &drawn {
        let c = &v.crater;
        let stays = live.get(&c.id).is_some_and(|now| *now == c)
            && !(moved && (crater_look(world, dug, c) != v.look || unseated(&v.seat, &seat(c, v.look))));
        if !stays || !have.insert(c.id) {
            commands.entity(entity).despawn();
        }
    }
    for c in craters.iter().filter(|c| !have.contains(&c.id)) {
        if dug.is_some_and(|d| d.waits_for(c.id)) {
            continue;
        }
        let look = crater_look(world, dug, c);
        let seat = seat(c, look);
        let (mesh, material, transform) = match look {
            CraterLook::Ground => continue,
            CraterLook::Burn => {
                // The size of its fire, and `decal_disc_mesh` is 2.4 m across.
                let fire = incendiary_fire_under(world, c.x, c.z).unwrap_or(c.radius);
                let s = (fire * 2.0 * 0.8 / 2.4).max(0.4);
                let turn = Quat::from_rotation_y(c.id as f32 * 2.399);
                let at = Transform::from_xyz(c.x, seat[0] + 0.05, c.z).with_rotation(turn);
                (shared.decal_disc_mesh.clone(), shared.mat_scorch.clone(), at.with_scale(Vec3::new(s, 1.0, s)))
            }
            CraterLook::Clods => {
                let (Some(m43), Some(meshes)) = (m43.as_deref(), meshes.as_deref_mut()) else { continue };
                if shapes.is_empty() {
                    *shapes = (0..4).map(|k| LumpGeometry::new(211 + 13 * k, false)).collect();
                }
                let mid = world.surface_at(c.x, c.z);
                let mesh = meshes.add(clods_mesh(&shapes, &rim_clods(c), &seat, mid));
                (mesh, m43.mat_mud_clod.clone(), Transform::from_xyz(c.x, mid, c.z))
            }
        };
        commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            transform,
            NotShadowCaster,
            ShellCraterVisual { crater: *c, look, seat },
            MapScopedEntity,
        ));
    }
}

// ---------------------------------------------------------------------------------------
// Shot-down planes
// ---------------------------------------------------------------------------------------

/// How long after the crash (s) thin smoke still rises from a plane in its crater.
const PLANE_WISP_SECS: f32 = 240.0;
/// Seconds between two of its wisps.
const PLANE_WISP_INTERVAL_SECS: f32 = 1.4;
/// Half the length and width (m) of the hull, for its seat in the pit.
const PLANE_SEAT_HALF_LEN_M: f32 = 2.8;
const PLANE_SEAT_HALF_WIDTH_M: f32 = 1.2;

/// A plane that came down.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FallenPlane {
    /// Its [`poz2_sim::PlaneCrashSite`]. The simulation keeps the last few only.
    site: Option<u32>,
    /// The crater it lies in, while that is there.
    crater: Option<u32>,
    x: f32,
    z: f32,
    yaw: f32,
}

/// A shot-down plane's wreck.
#[derive(Component)]
pub(crate) struct PlaneWreckVisual {
    plane: FallenPlane,
    seat: Vec<f32>,
    smoke_timer: f32,
}

/// Every plane on the field: the crash sites, and the craters with a plane whose site the
/// simulation has forgotten.
fn fallen_planes(world: &SimWorld, craters: &[DynamicCrater]) -> Vec<FallenPlane> {
    let pit = |id: u32| craters.iter().any(|c| c.id == id && c.is_aircraft_wreck);
    let sites = world.plane_crashes.iter();
    let mut planes: Vec<FallenPlane> = sites
        .map(|s| FallenPlane { site: Some(s.id), crater: s.crater_id.filter(|&id| pit(id)), x: s.x, z: s.z, yaw: s.yaw })
        .collect();
    for c in craters.iter().filter(|c| c.is_aircraft_wreck) {
        if !planes.iter().any(|p| p.crater == Some(c.id)) {
            planes.push(FallenPlane { site: None, crater: Some(c.id), x: c.x, z: c.z, yaw: roll(c.id, 0) * TAU });
        }
    }
    planes
}

/// Seconds between two smoke puffs from a crash site with `remaining` smoke seconds left
/// (`None` once it stops smoking): thick at first, thinning out.
pub(crate) fn crash_smoke_interval(remaining: f32) -> Option<f32> {
    if remaining <= 0.0 {
        return None;
    }
    let u = (remaining / PLANE_CRASH_SMOKE_SECS).clamp(0.0, 1.0);
    Some(0.75 - 0.5 * u)
}

/// A box of `size` cut into `cells` along its sides, bent by `shape` and beaten in by up to
/// `dents` (m), with a flat normal to each face: sheet metal after a crash.
fn crumpled(size: Vec3, cells: [u32; 3], dents: f32, seed: u32, shape: impl Fn(Vec3) -> Vec3) -> Mesh {
    let phase = |k: u32| roll(seed, k) * TAU;
    let bend = |p: Vec3, k: u32| {
        (p.x * 2.3 + p.z * 1.7 + phase(k)).sin() * 0.5 + (p.z * 3.9 - p.y * 3.1 + p.x * 1.3 + phase(k + 1)).sin() * 0.5
    };
    let corner = |at: [u32; 3]| {
        let [x, y, z] = [0, 1, 2].map(|a| at[a] as f32 / cells[a] as f32 - 0.5);
        let p = shape(Vec3::new(x, y, z) * size);
        // Corners jump about on their own as well: the metal has folds, not waves.
        let salt = at[0] + 64 * at[1] + 4096 * at[2];
        let fold = Vec3::from_array([0, 1, 2].map(|k| roll(seed ^ 0xa5a5, salt * 3 + k) - 0.5));
        p + dents * (Vec3::new(0.5 * bend(p, 10), bend(p, 20), 0.5 * bend(p, 30)) + 0.6 * fold)
    };
    let mut out = LumpGeometry::default();
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for far in [false, true] {
            for (i, j) in (0..cells[u]).flat_map(|i| (0..cells[v]).map(move |j| (i, j))) {
                let at = |di: u32, dj: u32| {
                    let mut at = [0; 3];
                    (at[axis], at[u], at[v]) = (if far { cells[axis] } else { 0 }, i + di, j + dj);
                    corner(at)
                };
                let quad = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)];
                for t in [[0, 1, 2], [0, 2, 3]] {
                    let mut t = t.map(|k: usize| quad[k]);
                    if !far {
                        t.swap(1, 2);
                    }
                    let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or(Vec3::Y);
                    for p in t {
                        out.indices.push(out.positions.len() as u32);
                        out.positions.push(p.to_array());
                        out.normals.push(n.to_array());
                        out.uvs.push([p.x + p.y, p.z + p.y]);
                    }
                }
            }
        }
    }
    out.mesh()
}

/// A part of a wreck.
pub(crate) struct PlanePiece {
    mesh: Handle<Mesh>,
    at: Vec3,
    turn: Quat,
    /// It glows still.
    embers: bool,
    /// It was flung clear and lies on the ground there, `at.y` over it.
    flung: bool,
}

/// The parts every wreck is made of: a crumpled hull nose down, a wing bent up at its root and
/// one torn short, the snapped tail and what flew off. +z is forward.
fn plane_pieces(meshes: &mut Assets<Mesh>) -> Vec<PlanePiece> {
    let turn = |x: f32, y: f32, z: f32| Quat::from_euler(EulerRot::XYZ, x, y, z);
    // Round across and thinner towards the tail.
    let hull = |p: Vec3| {
        let (x, y) = (p.x / 0.6, p.y / 0.65);
        let round = x.abs().max(y.abs()) / x.hypot(y).max(1.0e-4);
        let thin = 0.72 + 0.28 * ((p.z + 3.1) / 6.2).clamp(0.0, 1.0);
        Vec3::new(p.x * round * thin, p.y * round * thin, p.z)
    };
    // Narrower towards the tip, which is at -x or +x, and curled up there.
    let wing = |tip: f32, length: f32| {
        move |p: Vec3| {
            let out = (p.x * tip / length + 0.5).clamp(0.0, 1.0);
            Vec3::new(p.x, p.y * (1.0 - 0.5 * out) + 0.55 * out * out, p.z * (1.0 - 0.4 * out))
        }
    };
    let flat = |p: Vec3| p;
    let mut piece = |mesh: Mesh, at: [f32; 3], turn: Quat, embers: bool, flung: bool| PlanePiece {
        mesh: meshes.add(mesh),
        at: Vec3::from_array(at),
        turn,
        embers,
        flung,
    };
    vec![
        piece(crumpled(Vec3::new(1.2, 1.3, 6.2), [6, 6, 12], 0.16, 1, hull), [0.0, 0.6, 0.3], turn(0.2, 0.0, 0.12), false, false),
        piece(crumpled(Vec3::new(1.2, 1.1, 1.2), [4, 4, 4], 0.24, 2, hull), [0.1, 0.25, 3.5], turn(0.5, 0.3, 0.2), true, false),
        piece(crumpled(Vec3::new(4.4, 0.16, 1.7), [9, 1, 4], 0.2, 3, wing(-1.0, 4.4)), [-2.6, 0.7, 0.6], turn(0.05, 0.12, -0.3), false, false),
        piece(crumpled(Vec3::new(2.6, 0.16, 1.6), [6, 1, 4], 0.24, 4, wing(1.0, 2.6)), [1.8, 0.5, 0.9], turn(-0.1, -0.4, 0.3), false, false),
        piece(crumpled(Vec3::new(0.75, 0.75, 2.1), [4, 4, 5], 0.14, 5, hull), [0.35, 1.0, -3.3], turn(-0.3, 0.4, 0.1), false, false),
        piece(crumpled(Vec3::new(0.1, 1.2, 1.0), [1, 4, 4], 0.1, 6, flat), [0.45, 1.8, -3.9], turn(-0.25, 0.4, 0.28), false, false),
        piece(crumpled(Vec3::new(2.0, 0.09, 0.8), [6, 1, 3], 0.12, 7, flat), [0.4, 1.45, -4.0], turn(-0.2, 0.4, 0.2), false, false),
        piece(crumpled(Vec3::new(1.8, 0.1, 1.2), [5, 1, 4], 0.22, 8, flat), [-6.1, 0.14, -2.4], turn(0.12, 0.9, 0.1), false, true),
        piece(crumpled(Vec3::new(0.8, 0.5, 0.7), [3, 3, 3], 0.2, 9, flat), [4.8, 0.15, -3.0], turn(0.2, 0.7, 0.1), true, true),
        piece(crumpled(Vec3::new(1.1, 0.08, 0.7), [4, 1, 3], 0.18, 10, flat), [3.4, 0.12, 5.9], turn(-0.1, 2.1, 0.15), false, true),
    ]
}

/// The heights the hull and each flung piece of `plane` lie at.
fn plane_seat(world: &SimWorld, dug: Option<&TerrainCraterDeform>, plane: &FallenPlane, pieces: &[PlanePiece]) -> Vec<f32> {
    let hull = dug.map_or(0.0, |d| {
        d.crater_footprint_offset(plane.x, plane.z, plane.yaw, PLANE_SEAT_HALF_LEN_M, PLANE_SEAT_HALF_WIDTH_M)
    });
    let turn = Quat::from_rotation_y(plane.yaw);
    let flung = pieces.iter().filter(|p| p.flung).map(|p| {
        let at = turn * p.at;
        drawn_ground(world, dug, plane.x + at.x, plane.z + at.z)
    });
    std::iter::once(world.dug_surface_at(plane.x, plane.z, hull)).chain(flung).collect()
}

/// The wreck of every plane shot down, in the pit it dug, with an oily smoke column at first
/// and thin wisps long after.
pub(crate) fn sync_plane_wrecks(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    shared: Option<Res<SharedAssets>>,
    m43: Res<M43VfxAssets>,
    dug: Option<Res<TerrainCraterDeform>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut pieces: Local<Vec<PlanePiece>>,
    mut vfx: ResMut<CombatVfxState>,
    mut wrecks: Query<(Entity, &mut PlaneWreckVisual, &Transform)>,
) {
    let Some(shared) = shared else {
        return;
    };
    let world = &sim.world;
    if world.craters.is_empty() && world.plane_crashes.is_empty() && wrecks.is_empty() {
        return;
    }
    let dug = dug.as_deref();
    let dt = time.frame_secs(0.1);
    let craters = world.dynamic_craters();
    let mut planes = fallen_planes(world, &craters);
    if pieces.is_empty() && !planes.is_empty() {
        *pieces = plane_pieces(&mut meshes);
    }
    // Craters appear a moment before their hole does.
    let waits = |p: &FallenPlane| p.crater.is_some_and(|id| dug.is_some_and(|d| d.waits_for(id)));
    let mut place = |plane: FallenPlane, seat: Vec<f32>, smoke_timer: f32| {
        let mut flung = seat[1..].iter();
        let root = Transform::from_xyz(plane.x, seat[0] - 0.15, plane.z).with_rotation(Quat::from_rotation_y(plane.yaw));
        let mut wreck = commands.spawn((root, Visibility::Visible, MapScopedEntity));
        wreck.with_children(|parts| {
            for p in pieces.iter() {
                let mut at = Transform::from_translation(p.at).with_rotation(p.turn);
                if p.flung {
                    at.translation.y += flung.next().unwrap_or(&seat[0]) - root.translation.y;
                }
                let material = if p.embers { &m43.mat_wreck_embers } else { &m43.mat_charred };
                parts.spawn((Mesh3d(p.mesh.clone()), MeshMaterial3d(material.clone()), at));
            }
            if plane.crater.is_none() && (seat[0] - world.surface_at(plane.x, plane.z)).abs() < 0.05 {
                // On ice or stone it dug no pit: the ground is only black.
                let at = Transform::from_xyz(0.0, 0.2, 0.0).with_scale(Vec3::new(5.5, 1.0, 5.5));
                parts.spawn((
                    Mesh3d(shared.decal_disc_mesh.clone()),
                    MeshMaterial3d(shared.mat_scorch.clone()),
                    at,
                    NotShadowCaster,
                ));
            }
        });
        wreck.insert(PlaneWreckVisual { plane, seat, smoke_timer });
    };
    let mut gone = Vec::new();
    let mut puffs = Vec::new();
    for (entity, mut v, tf) in &mut wrecks {
        let same = |p: &FallenPlane| match (p.site, v.plane.site) {
            (Some(a), Some(b)) => a == b,
            _ => p.crater.is_some() && p.crater == v.plane.crater,
        };
        let Some(i) = planes.iter().position(same) else {
            gone.push(entity);
            continue;
        };
        // One whose site is forgotten lies on as it did.
        let now = planes.swap_remove(i);
        let now = if now.site.is_none() { FallenPlane { crater: now.crater, ..v.plane } } else { now };
        if now != v.plane && !waits(&now) || unseated(&v.seat, &plane_seat(world, dug, &now, &pieces)) {
            gone.push(entity);
            place(now, plane_seat(world, dug, &now, &pieces), v.smoke_timer);
            continue;
        }
        let site = world.plane_crashes.iter().find(|s| Some(s.id) == now.site);
        let burning = site.map_or(0.0, |s| s.remaining_smoke_secs);
        let dug_at = craters.iter().find(|c| Some(c.id) == now.crater).map(|c| c.created_tick);
        let since = dug_at.map(|t| world.tick.saturating_sub(u64::from(t)) as f32 * poz2_sim::SIM_DT);
        let wisps = since.is_some_and(|s| s < PLANE_WISP_SECS).then_some(PLANE_WISP_INTERVAL_SECS);
        let Some(interval) = crash_smoke_interval(burning).or(wisps) else {
            continue;
        };
        v.smoke_timer -= dt;
        if v.smoke_timer <= 0.0 {
            v.smoke_timer = interval * (0.8 + 0.4 * vfx.next_f32());
            let left = 1.0 - since.unwrap_or(0.0) / PLANE_WISP_SECS;
            puffs.push((tf.translation, burning, left));
        }
    }
    for plane in planes.into_iter().filter(|p| !waits(p)) {
        place(plane, plane_seat(world, dug, &plane, &pieces), 0.0);
    }
    for entity in gone {
        commands.entity(entity).despawn();
    }
    for (at, burning, left) in puffs {
        let jitter = Vec3::new(vfx.next_f32() - 0.5, 0.0, vfx.next_f32() - 0.5) * 2.0;
        let spin = (vfx.next_f32() - 0.5) * 0.6;
        let spec = if burning > 0.0 {
            let strength = (burning / PLANE_CRASH_SMOKE_SECS).clamp(0.25, 1.0);
            PuffSpec::new(SmokeTone::DarkSoot, 5.5 + 2.0 * vfx.next_f32(), 1.6, 6.5 * strength.max(0.6))
                .vel(Vec3::new(0.6 + jitter.x * 0.3, 2.8 + 1.2 * vfx.next_f32(), 0.3 + jitter.z * 0.3))
                .buoyancy(0.5)
                .drag(0.2)
                .opacity(0.55 + 0.45 * strength)
                .turbulence(0.6)
        } else {
            PuffSpec::new(SmokeTone::WarmGray, 4.0 + 2.0 * vfx.next_f32(), 0.4, 2.2)
                .vel(Vec3::new(0.35 + jitter.x * 0.1, 1.1 + 0.5 * vfx.next_f32(), 0.2 + jitter.z * 0.1))
                .buoyancy(0.25)
                .drag(0.3)
                .opacity(0.12 + 0.2 * left.clamp(0.0, 1.0))
                .turbulence(0.8)
                .stretch(1.8)
                .fade_in(0.35)
        };
        spawn_volumetric_puff(&mut commands, &shared, at + Vec3::Y * 1.2 + jitter, spec.spin(spin), vfx.next_f32());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::{CoverTier, cover_tier_from_level, squad_cover_shield, squad_cover_tier};
    use crate::terrain::{self, TerrainOverlayKind, TerrainOverlaySurface};
    use crate::{FogPov, TerrainSurface, dig_shell_craters_into_terrain, formation_slot_cover_level};
    use bevy::mesh::VertexAttributeValues as V;
    use bevy::time::TimeUpdateStrategy;
    use poz2_sim::commanders::anti_aircraft::PLANE_CRASH_PIT_DEPTH_M;
    use poz2_sim::indirect::craters::{MAX_CRATERS, heavy_crater_size, shell_crater_size};
    use poz2_sim::{SIM_TICK_HZ, SquadRole};
    use std::time::Duration;

    /// A match on gentle hills with a height every metre, a quarter of a second to the frame.
    fn playing() -> App {
        let mut map = crate::fog::tests::flat_map();
        let n = 257;
        let hill = |i: usize| 5.0 + ((i % n) as f32 * 0.05).sin() + ((i / n) as f32 * 0.04).cos();
        map.heightfield = poz2_map::Heightfield {
            width: n,
            height: n,
            cell_size: 1.0,
            heights: (0..n * n).map(hill).collect(),
            min_height: 3.0,
            max_height: 7.0,
        };
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(250)))
            .init_asset::<Mesh>()
            .init_resource::<TerrainCraterDeform>()
            .init_resource::<SharedAssets>()
            .init_resource::<M43VfxAssets>()
            .init_resource::<CombatVfxState>()
            .add_systems(Update, (dig_shell_craters_into_terrain, sync_crater_visuals, sync_plane_wrecks).chain());
        let ground = terrain::build_terrain_mesh(&map, true);
        let world = app.world_mut();
        world.insert_resource(crate::m21_render_clarity_tests::sim_with(SimWorld::from_map(map, 5), FogPov::ObserverAll));
        let ground = world.resource_mut::<Assets<Mesh>>().add(ground);
        world.spawn((Mesh3d(ground), TerrainSurface));
        app.update();
        app
    }

    fn sim(app: &mut App) -> &mut SimWorld {
        &mut app.world_mut().resource_mut::<SimResource>().into_inner().world
    }

    fn light(app: &mut App, x: f32, z: f32) -> u32 {
        let (radius, depth) = shell_crater_size(4.0);
        sim(app).add_crater(x, z, radius, depth, false).expect("open ground")
    }

    fn heavy(app: &mut App, x: f32, z: f32) -> u32 {
        let (radius, depth) = heavy_crater_size(12.0);
        sim(app).add_crater(x, z, radius, depth, true).expect("open ground")
    }

    /// Heights, normals and colours of the ground.
    type Ground = (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 4]>);

    fn ground(app: &mut App) -> Ground {
        let world = app.world_mut();
        let id = world.query_filtered::<&Mesh3d, With<TerrainSurface>>().single(world).unwrap().id();
        let mesh = world.resource::<Assets<Mesh>>().get(id).unwrap();
        let (Some(V::Float32x3(p)), Some(V::Float32x3(n)), Some(V::Float32x4(c))) = (
            mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
            mesh.attribute(Mesh::ATTRIBUTE_COLOR),
        ) else {
            panic!("a ground");
        };
        (p.clone(), n.clone(), c.clone())
    }

    /// The largest difference between two grounds in any number of any vertex.
    fn apart(a: &Ground, b: &Ground) -> f32 {
        fn most<const N: usize>(a: &[[f32; N]], b: &[[f32; N]]) -> f32 {
            assert_eq!(a.len(), b.len());
            a.as_flattened().iter().zip(b.as_flattened()).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
        }
        most(&a.0, &b.0).max(most(&a.1, &b.1)).max(most(&a.2, &b.2))
    }

    /// The craters with something on the ground, and what.
    fn drawn(app: &mut App) -> Vec<(u32, CraterLook)> {
        let world = app.world_mut();
        let mut all: Vec<_> = world.query::<&ShellCraterVisual>().iter(world).map(|v| (v.crater.id, v.look)).collect();
        all.sort_by_key(|v| v.0);
        all
    }

    fn drop_at(app: &App, x: f32, z: f32) -> f32 {
        app.world().resource::<TerrainCraterDeform>().crater_ground_offset(x, z)
    }

    /// The colour of a soldier's dot in the preview of a move there.
    fn dot(app: &mut App, x: f32, z: f32) -> CoverTier {
        cover_tier_from_level(formation_slot_cover_level(sim(app), x, z, 0))
    }

    /// The cover of a section that stands at `(x, z)`, and whether its shield shows.
    fn squad_there(app: &mut App, x: f32, z: f32) -> (CoverTier, bool) {
        let w = sim(app);
        let id = w.spawn_squad(0, SquadRole::LineInfantry).expect("a section");
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z) = (x, z);
        for _ in 0..4 {
            w.step();
        }
        let sq = &w.squads[&id];
        let shown = (squad_cover_tier(sq), squad_cover_shield(sq).is_some());
        w.squads.remove(&id);
        shown
    }

    /// How high the crest round a crater of `radius` at `(x, z)` stands on average, and how burnt
    /// the ground is halfway out.
    fn rim_and_burn(app: &mut App, x: f32, z: f32, radius: f32) -> (f32, f32) {
        let ring = |k: usize| Vec2::from_angle(k as f32 / 32.0 * TAU);
        let round = |r: f32| (0..32).map(|k| x_z(ring(k) * r, x, z)).map(|(x, z)| drop_at(app, x, z)).sum::<f32>() / 32.0;
        let rim = [1.0, 1.1, 1.2, 1.3].map(|t| round(radius * t)).into_iter().fold(f32::MIN, f32::max);
        let (positions, _, colors) = ground(app);
        let inside = |p: &[f32; 3]| (0.4..0.7).contains(&((p[0] - x).hypot(p[2] - z) / radius));
        let burns: Vec<f32> = positions.iter().zip(&colors).filter(|(p, _)| inside(p)).map(|(_, c)| 1.0 - c[3]).collect();
        (rim, burns.iter().sum::<f32>() / burns.len() as f32)
    }

    fn x_z(by: Vec2, x: f32, z: f32) -> (f32, f32) {
        (x + by.x, z + by.y)
    }

    #[test]
    fn a_light_crater_is_a_burnt_hollow_and_yellow_cover() {
        let mut app = playing();
        assert_eq!(dot(&mut app, 10.0, 10.0), CoverTier::Open);
        light(&mut app, 10.0, 10.0);
        assert_eq!(dot(&mut app, 10.0, 10.0), CoverTier::Light, "at once, before it is drawn");
        app.update();
        assert!(drop_at(&app, 10.0, 10.0) < -0.3);
        let (rim, burn) = rim_and_burn(&mut app, 10.0, 10.0, 2.6);
        assert!(rim > 0.01 && rim < 0.2, "a low rim: {rim}");
        assert!(burn > 0.4 && burn < 0.8, "scorched earth, not charcoal: {burn}");
        assert_eq!(drawn(&mut app), [], "the ground shows all of it");
        assert_eq!(squad_there(&mut app, 10.0, 10.0), (CoverTier::Light, true));
        assert_eq!(dot(&mut app, 14.0, 10.0), CoverTier::Open);
    }

    #[test]
    fn a_heavy_crater_is_deep_and_charred_inside_a_ring_of_clods_and_green_cover() {
        let mut app = playing();
        light(&mut app, -30.0, 10.0);
        let id = heavy(&mut app, 10.0, 10.0);
        app.update();
        assert_eq!(drawn(&mut app), [(id, CraterLook::Clods)]);
        assert!(drop_at(&app, 10.0, 10.0) < 1.5 * drop_at(&app, -30.0, 10.0));
        let (small, big) = (rim_and_burn(&mut app, -30.0, 10.0, 2.6), rim_and_burn(&mut app, 10.0, 10.0, 4.5));
        assert!(big.0 > 2.0 * small.0, "a prominent rim: {big:?} {small:?}");
        assert!(big.1 > small.1 + 0.25, "a charred core: {big:?} {small:?}");
        assert_eq!(dot(&mut app, 10.0, 10.0), CoverTier::Heavy);
        assert_eq!(squad_there(&mut app, 10.0, 10.0), (CoverTier::Heavy, true));

        // The clods lie on the rim as it is drawn, and stay on it when more shells dig there.
        for _ in 0..2 {
            let world = app.world_mut();
            let v = world.query::<&ShellCraterVisual>().single(world).unwrap();
            let (clods, seat, radius) = (rim_clods(&v.crater), v.seat.clone(), v.crater.radius);
            assert!(clods.len() > 30 && clods.len() == seat.len());
            for (clod, y) in clods.iter().zip(&seat) {
                let r = clod.at.length() / radius;
                assert!((0.89..1.41).contains(&r), "{r}");
                let (x, z) = x_z(clod.at, 10.0, 10.0);
                let drawn = sim(&mut app).height_at(x, z) + drop_at(&app, x, z);
                assert!((y - drawn).abs() < 0.02, "{y} {drawn}");
            }
            let id = light(&mut app, 16.0, 10.0);
            app.update();
            assert_eq!(drawn(&mut app).len(), 1, "{id}");
        }
    }

    #[test]
    fn a_heavy_shell_on_a_light_crater_leaves_the_heavy_one_alone() {
        let (mut app, mut only) = (playing(), playing());
        let old = light(&mut app, 10.0, 10.0);
        app.update();
        app.update();
        let new = heavy(&mut app, 10.2, 10.0);
        assert_ne!(old, new);
        assert_eq!(dot(&mut app, 10.0, 10.0), CoverTier::Heavy);
        app.update();
        assert_eq!(drawn(&mut app), [(new, CraterLook::Clods)]);
        heavy(&mut only, 10.2, 10.0);
        only.update();
        // No hole in the hole: the ground is the one a single heavy shell digs.
        let off = apart(&ground(&mut app), &ground(&mut only));
        assert!(off < 1.0e-3, "{off}");
        let dug: Vec<u32> = app.world().resource::<TerrainCraterDeform>().dug.keys().copied().collect();
        assert_eq!(dug, [new]);
        assert_eq!(squad_there(&mut app, 10.0, 10.0), (CoverTier::Heavy, true));
        // More of the same change nothing.
        let same = heavy(&mut app, 10.4, 10.0);
        app.update();
        assert_eq!((same, drawn(&mut app).len()), (new, 1));
    }

    #[test]
    fn craters_that_go_are_filled_in_and_leave_nothing_behind() {
        let mut app = playing();
        let untouched = ground(&mut app);
        let road = Plane3d::default().mesh().size(16.0, 4.0).subdivisions(24).build();
        let lift = |app: &mut App, [x, _, z]: [f32; 3]| [x, sim(app).height_at(x, z) + 0.05, z];
        let Some(V::Float32x3(flat)) = road.attribute(Mesh::ATTRIBUTE_POSITION).cloned() else { panic!() };
        let laid: Vec<[f32; 3]> = flat.into_iter().map(|p| lift(&mut app, p)).collect();
        let road = app.world_mut().resource_mut::<Assets<Mesh>>().add(road.with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, laid));
        app.world_mut().spawn((Mesh3d(road.clone()), TerrainOverlaySurface { kind: TerrainOverlayKind::RoadRibbon }));
        let lowest = |app: &mut App| {
            let Some(V::Float32x3(p)) = app.world().resource::<Assets<Mesh>>().get(&road).unwrap().attribute(Mesh::ATTRIBUTE_POSITION).cloned()
            else {
                panic!()
            };
            p.iter().map(|p| p[1] - sim(app).height_at(p[0], p[2])).fold(f32::MAX, f32::min)
        };
        heavy(&mut app, 0.0, 0.0);
        app.update();
        light(&mut app, 4.0, 1.0);
        light(&mut app, -40.0, 1.0);
        app.update();
        assert!(lowest(&mut app) < -0.4, "the road drops into the hole");
        assert_eq!(drawn(&mut app).len(), 1);

        // A replay jumps back to before the first shell.
        sim(&mut app).craters.clear();
        app.update();
        app.update();
        assert_eq!(drawn(&mut app), []);
        let off = apart(&ground(&mut app), &untouched);
        assert!(off < 1.0e-4, "{off}");
        assert!(lowest(&mut app) > -0.03, "the road is back up: {}", lowest(&mut app));
        assert_eq!(drop_at(&app, 0.0, 0.0), 0.0);
        let state = app.world().resource::<TerrainCraterDeform>();
        assert!(state.dug.is_empty() && state.log.is_empty() && state.pristine.len() == 0);
    }

    #[test]
    fn filling_one_crater_in_leaves_its_neighbour_as_it_was() {
        let (mut app, mut only) = (playing(), playing());
        light(&mut app, 0.0, 0.0);
        app.update();
        let stays = heavy(&mut app, 5.0, 0.0);
        heavy(&mut only, 5.0, 0.0);
        app.update();
        sim(&mut app).craters.retain(|c| c.id == stays);
        for app in [&mut app, &mut only] {
            app.update();
        }
        assert_eq!(drawn(&mut app), [(stays, CraterLook::Clods)]);
        let off = apart(&ground(&mut app), &ground(&mut only));
        assert!(off < 0.05, "{off}");
    }

    #[test]
    fn past_the_cap_the_oldest_crater_closes() {
        let mut app = playing();
        let first = light(&mut app, -100.0, -100.0);
        app.update();
        assert!(drop_at(&app, -100.0, -100.0) < -0.3);
        // In the way are the two bases.
        for i in 1.. {
            let (x, z) = ((i % 40) as f32 * 5.0 - 100.0, (i / 40) as f32 * 5.0 - 100.0);
            let (radius, depth) = shell_crater_size(3.0);
            sim(&mut app).add_crater(x, z, radius, depth, i % 100 == 0);
            if sim(&mut app).craters.iter().all(|c| c.id != first) {
                break;
            }
            assert!(i < 40 * 41, "{} craters", sim(&mut app).craters.len());
        }
        let craters = sim(&mut app).dynamic_craters();
        assert!(craters.len() == MAX_CRATERS && craters.iter().all(|c| c.id != first));
        app.update();
        assert!(drop_at(&app, -100.0, -100.0).abs() < 1.0e-4);
        let heavy: Vec<_> = craters.iter().filter(|c| c.cover == CoverLevel::Heavy).map(|c| (c.id, CraterLook::Clods)).collect();
        assert!(!heavy.is_empty());
        assert_eq!(drawn(&mut app), heavy);
        assert_eq!(app.world().resource::<TerrainCraterDeform>().dug.len(), MAX_CRATERS);
    }

    fn wrecks(app: &mut App) -> Vec<(Entity, FallenPlane, f32)> {
        let world = app.world_mut();
        world.query::<(Entity, &PlaneWreckVisual, &Transform)>().iter(world).map(|(e, v, t)| (e, v.plane, t.translation.y)).collect()
    }

    fn puffs(app: &mut App) -> Vec<SmokeTone> {
        let world = app.world_mut();
        world.query::<&crate::VolumetricPuff>().iter(world).map(|p| p.spec.tone).collect()
    }

    #[test]
    fn a_shot_down_plane_lies_in_its_crater_and_smokes_on() {
        let mut app = playing();
        let plane = crate::fog::tests::smoke_plane(1, 0.0, 0.0, 0.6);
        let id = plane.id;
        sim(&mut app).active_aircraft.push(plane);
        let site = sim(&mut app).shoot_down_aircraft(id).expect("shot down");
        let craters = sim(&mut app).dynamic_craters();
        let pit = *craters.iter().find(|c| c.is_aircraft_wreck).expect("its crater");
        assert_eq!((Some(pit.id), pit.cover), (site.crater_id, CoverLevel::Heavy));
        assert_eq!(dot(&mut app, pit.x, pit.z), CoverTier::Heavy);
        assert_eq!(squad_there(&mut app, pit.x, pit.z), (CoverTier::Heavy, true));
        for _ in 0..4 {
            app.update();
        }
        let there = wrecks(&mut app);
        let [(entity, plane, y)] = there[..] else { panic!("one wreck: {there:?}") };
        assert_eq!((plane.site, plane.crater, plane.yaw), (Some(site.id), Some(pit.id), site.yaw));
        let above = sim(&mut app).height_at(pit.x, pit.z);
        assert!(y < above - 0.8 * PLANE_CRASH_PIT_DEPTH_M, "down in the pit: {y} under {above}");
        assert_eq!(drawn(&mut app), [(pit.id, CraterLook::Clods)], "with clods round it");
        // Ten parts, and no black disc over the hole.
        let parts = app.world().get::<Children>(entity).unwrap().to_vec();
        assert_eq!(parts.len(), 10);
        assert!(parts.iter().all(|&p| !app.world().entity(p).contains::<NotShadowCaster>()));
        let smoke = puffs(&mut app);
        assert!(!smoke.is_empty() && smoke.iter().all(|t| *t == SmokeTone::DarkSoot), "{smoke:?}");

        // The simulation forgets the site long before the crater: it lies on, in thin smoke.
        sim(&mut app).plane_crashes.clear();
        for _ in 0..40 {
            app.update();
        }
        let still = wrecks(&mut app);
        assert_eq!((still.len(), still[0].0, still[0].1.yaw), (1, entity, site.yaw));
        assert!(puffs(&mut app).contains(&SmokeTone::WarmGray), "wisps");
        sim(&mut app).tick += u64::from(SIM_TICK_HZ) * 600;
        app.update();
        let before = puffs(&mut app).len();
        for _ in 0..40 {
            app.update();
        }
        assert_eq!(puffs(&mut app).len(), before, "cold in the end");

        // It goes with its crater, and nothing of it stays.
        sim(&mut app).craters.clear();
        app.update();
        assert_eq!((wrecks(&mut app).len(), drawn(&mut app).len()), (0, 0));
        assert!(parts.iter().all(|&p| app.world().get_entity(p).is_err()));
    }

    #[test]
    fn a_fire_leaves_a_mark_and_no_hole() {
        let mut app = playing();
        let id = light(&mut app, 10.0, 10.0);
        sim(&mut app).scorch_only_craters.insert(id);
        app.update();
        assert_eq!(drawn(&mut app), [(id, CraterLook::Burn)]);
        assert_eq!(drop_at(&app, 10.0, 10.0), 0.0);
        assert_eq!(dot(&mut app, 10.0, 10.0), CoverTier::Light);
    }

    /// Every face of the crumpled sheets looks outwards.
    #[test]
    fn crumpled_metal_is_closed() {
        let mesh = crumpled(Vec3::new(2.0, 1.0, 3.0), [4, 3, 5], 0.1, 7, |p| p);
        let Some(V::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let volume = |t: &[[f32; 3]; 3]| {
            let [a, b, c] = t.map(Vec3::from_array);
            a.dot(b.cross(c)) / 6.0
        };
        let volume: f32 = p.as_chunks::<3>().0.iter().map(volume).sum();
        assert!((volume - 6.0).abs() < 1.0, "{volume}");
    }
}
