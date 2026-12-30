//! The props that never change are drawn together.
//!
//! Every part of every placed prop is an entity of its own: Langres has some 2 800, and each
//! costs its share of culling, sorting and preparing in every frame, in the picture and again
//! in each shadow cascade. Most of them need to be apart: a fence goes under a tank, a tree
//! falls, a house burns down. The rest (stands of trees, bushes, reeds, clotheslines, stones)
//! stand where the map put them until the match ends. These are joined here, the ones of the
//! same material on the same piece of ground into one mesh.
//!
//! They are few, for nearly everything on a map can be destroyed: 173 of 1 479 props on Langres
//! and 588 of 5 750 on Red Ball Express. Joining saves 41 of 2 296 entities on the one and 17 of
//! 8 857 on the other, for one draw call more each: copies of a mesh were one draw call already.
//!
//! A joined prop looks exactly as it did: its corners, normals and tangents are carried into
//! the world the way Bevy's vertex shader does it, and nothing else in its material asks where
//! it stands. [`CHUNK_M`] keeps the pieces small enough that what is out of view is not drawn.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;

use bevy::asset::RenderAssetUsages;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use poz2_sim::SimWorld;

/// Side (m) of the square piece of ground whose props are joined.
const CHUNK_M: f32 = 64.0;
/// A part with more corners than this stays alone: it costs the graphics card far more to draw
/// than to be told of, and its copies share one mesh as long as they are apart.
const MAX_PART_VERTICES: usize = 4096;
/// One joined mesh stops growing here and the next begins (32-byte corners and more: about
/// 8 MB, well inside what one allocation of the graphics card takes).
const MAX_BATCH_VERTICES: usize = 160_000;
/// A capture point clears the map's own props this close to it (m): `main.rs`
/// `retire_map_props_on_capture_points` takes them off by their places, within 1.6 m.
const POINT_CLEARS_M: f32 = 2.0;

/// Props drawn as one.
#[derive(Component)]
pub(crate) struct PropBatch {
    /// How many entities it stands for.
    #[allow(dead_code)] // For the tests.
    pub parts: usize,
}

/// One part of a placed prop as [`super::spawn_map_props`] spawned it.
#[derive(Clone, Copy)]
pub(super) struct PlacedPart {
    pub entity: Entity,
    /// `PlacedEntity::id` of its prop.
    pub prop: u32,
}

/// What joining did to the scene.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BatchReport {
    /// Entities of props, and pairs of mesh and material among them (about a draw call each
    /// with the whole map in view), before.
    pub entities_before: usize,
    pub draws_before: usize,
    pub casters_before: usize,
    pub entities_after: usize,
    pub draws_after: usize,
    pub casters_after: usize,
    /// Joined meshes, and what they hold.
    pub batches: usize,
    pub joined: usize,
    pub vertices: usize,
}

/// The placed props a match may still change: cover that breaks (what vehicles crush and
/// blasts break), solid props with hitpoints or a crush class (wire that soldiers cut among
/// them), houses, bridges, and what stands on a capture point. Everything
/// [`SimWorld::destroyed_props`] can ever name is among them. A stand of trees is not: it is
/// permanent, as in retail.
pub(crate) fn props_that_change(world: &SimWorld) -> HashSet<u32> {
    let map = world.map();
    let on_a_point = |p: &poz2_map::PlacedEntity| {
        world.points.iter().any(|c| (c.x - p.pos[0]).hypot(c.z - p.pos[2]) <= POINT_CLEARS_M)
    };
    let placed = map.placed_entities.iter().filter(|p| {
        poz2_map::standing_solid_prop(&p.ebp_name)
            .is_some_and(|s| s.hp > 0.0 || s.tier != poz2_map::CrushTier::Uncrushable)
            || on_a_point(p)
    });
    placed
        .map(|p| p.id)
        .chain(map.cover.objects.iter().filter(|o| o.destructible).map(|o| o.entity_id))
        .chain(world.world_buildings.iter().map(|b| b.entity_id))
        .chain(world.bridges.iter().map(|b| b.entity_id))
        .chain(world.destroyed_props.iter().copied())
        .collect()
}

/// Joins `parts`, now that the match they stand in is known. Without one (a scene of props
/// alone) they stay as they are.
pub(super) fn join_placed(world: &mut World, parts: &[PlacedPart]) {
    let Some(changing) = world.get_resource::<crate::SimResource>().map(|sim| props_that_change(&sim.world)) else {
        return;
    };
    let report = join_still(world, parts, &changing);
    // Nobody reads their corners after that.
    let mut drawn = world.query_filtered::<&Mesh3d, Or<(With<PropBatch>, With<super::MapPropVisual>)>>();
    let drawn: Vec<AssetId<Mesh>> = drawn.iter(world).map(|mesh| mesh.0.id()).collect();
    crate::mesh_pack::make_all_small(&mut world.resource_mut::<Assets<Mesh>>(), drawn);
    println!(
        "Map props joined: {} parts into {} meshes of {} vertices; entities {} -> {}, draw batches {} -> {}, shadow casters {} -> {}.",
        report.joined,
        report.batches,
        report.vertices,
        report.entities_before,
        report.entities_after,
        report.draws_before,
        report.draws_after,
        report.casters_before,
        report.casters_after,
    );
}

/// What two parts must share to be drawn as one. Ordered, so a map joins the same way each time.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct BatchKey {
    material: AssetId<StandardMaterial>,
    casts_shadow: bool,
    layout: Layout,
    chunk: (i32, i32),
}

/// The attributes of a mesh beyond position, normal and texture coordinates.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Layout {
    colors: bool,
    tangents: bool,
}

/// A mesh this module can join, by its attributes.
struct Source<'a> {
    positions: &'a [[f32; 3]],
    normals: &'a [[f32; 3]],
    uvs: &'a [[f32; 2]],
    colors: Option<&'a [[f32; 4]]>,
    tangents: Option<&'a [[f32; 4]]>,
    indices: &'a [u32],
}

impl<'a> Source<'a> {
    /// `None` for a mesh with anything else in it, or whose attributes do not match up.
    fn of(mesh: &'a Mesh) -> Option<Self> {
        use VertexAttributeValues::{Float32x2, Float32x4};
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return None;
        }
        let positions = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
        let normals = mesh.attribute(Mesh::ATTRIBUTE_NORMAL)?.as_float3()?;
        let Float32x2(uvs) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)? else { return None };
        let four = |attribute| match mesh.attribute(attribute) {
            Some(Float32x4(all)) => Some(all.as_slice()),
            _ => None,
        };
        let (colors, tangents) = (four(Mesh::ATTRIBUTE_COLOR), four(Mesh::ATTRIBUTE_TANGENT));
        let Some(Indices::U32(indices)) = mesh.indices() else { return None };
        let known = 3 + usize::from(colors.is_some()) + usize::from(tangents.is_some());
        let count = positions.len();
        let whole = normals.len() == count
            && uvs.len() == count
            && colors.is_none_or(|c| c.len() == count)
            && tangents.is_none_or(|t| t.len() == count)
            && indices.len().is_multiple_of(3)
            && indices.iter().all(|&i| (i as usize) < count);
        (whole && !indices.is_empty() && mesh.attributes().count() == known)
            .then_some(Self { positions, normals, uvs, colors, tangents, indices })
    }

    fn layout(&self) -> Layout {
        Layout { colors: self.colors.is_some(), tangents: self.tangents.is_some() }
    }
}

/// A joined mesh as it grows.
#[derive(Default)]
struct Joined {
    /// Its corners are measured from here, to keep them exact far from the map's centre.
    origin: Vec3,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    tangents: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Joined {
    /// Adds `part` where `at` stands. The same arithmetic as Bevy's `mesh_functions.wesl`:
    /// normals by the inverse transpose, tangents by the matrix itself, both normalized, and
    /// the tangent's side turned over by a mirroring transform.
    fn add(&mut self, part: &Source, at: &Transform) {
        let first = self.positions.len() as u32;
        let world = at.compute_affine();
        let turn = Mat3::from(world.matrix3);
        let normal_turn = turn.inverse().transpose();
        let side = if turn.determinant() < 0.0 { -1.0 } else { 1.0 };
        let shift = Vec3::from(world.translation) - self.origin;
        self.positions.extend(part.positions.iter().map(|p| (turn * Vec3::from(*p) + shift).to_array()));
        self.normals.extend(part.normals.iter().map(|n| (normal_turn * Vec3::from(*n)).normalize_or_zero().to_array()));
        self.uvs.extend_from_slice(part.uvs);
        self.colors.extend_from_slice(part.colors.unwrap_or_default());
        self.tangents.extend(part.tangents.unwrap_or_default().iter().map(|t| {
            let along = (turn * Vec3::new(t[0], t[1], t[2])).normalize_or_zero();
            along.extend(t[3] * side).to_array()
        }));
        self.indices.extend(part.indices.iter().map(|i| i + first));
    }

    fn mesh(self) -> Mesh {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        if !self.colors.is_empty() {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        }
        if !self.tangents.is_empty() {
            mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, self.tangents);
        }
        mesh.with_inserted_indices(Indices::U32(self.indices))
    }
}

/// A part that may be joined.
struct Still {
    entity: Entity,
    mesh: AssetId<Mesh>,
    at: Transform,
}

/// Which chunk a prop belongs to: the one it stands on.
fn chunk_of(at: Vec3) -> (i32, i32) {
    ((at.x / CHUNK_M).floor() as i32, (at.z / CHUNK_M).floor() as i32)
}

/// A draw call more has to be paid for by this many entities less.
const ENTITIES_PER_DRAW: usize = 8;

/// Whether joining pays for one material. All copies of a mesh are one instanced draw call
/// however many stand about, and a joined mesh is one a chunk: `parts` entities and `freed`
/// draw calls go, `chunks` of both come.
fn worth_joining(parts: usize, freed: usize, chunks: usize) -> bool {
    parts > chunks && parts - chunks >= ENTITIES_PER_DRAW * chunks.saturating_sub(freed)
}

/// Joins every part of `parts` whose prop is not in `changing`. The entities it stands for go.
pub(super) fn join_still(world: &mut World, parts: &[PlacedPart], changing: &HashSet<u32>) -> BatchReport {
    type Drawn = (AssetId<Mesh>, Option<AssetId<StandardMaterial>>);
    let mut report = BatchReport::default();
    let mut draws: HashMap<Entity, Drawn> = HashMap::new();
    let mut materials: HashMap<AssetId<StandardMaterial>, MeshMaterial3d<StandardMaterial>> = HashMap::new();
    // By material, shadow and layout first: whether joining pays is asked of all of them.
    let mut groups: BTreeMap<BatchKey, Vec<Still>> = BTreeMap::new();
    let meshes = world.resource::<Assets<Mesh>>();
    for part in parts {
        let Ok(entity) = world.get_entity(part.entity) else { continue };
        let (Some(mesh), Some(at)) = (entity.get::<Mesh3d>(), entity.get::<Transform>()) else { continue };
        let handle = entity.get::<MeshMaterial3d<StandardMaterial>>();
        let material = handle.map(|m| m.id());
        let casts_shadow = !entity.contains::<NotShadowCaster>();
        report.entities_before += 1;
        report.casters_before += usize::from(casts_shadow);
        draws.insert(part.entity, (mesh.id(), material));
        if changing.contains(&part.prop) {
            continue;
        }
        let (Some(material), Some(handle)) = (material, handle) else { continue };
        let Some(source) = crate::engine_helpers::readable_mesh(meshes, mesh.id()).and_then(Source::of) else { continue };
        let stands = at.compute_affine();
        // A squashed prop has no normals to carry over.
        let whole = stands.is_finite() && stands.matrix3.determinant().abs() > 1e-9;
        if source.positions.len() > MAX_PART_VERTICES || !whole {
            continue;
        }
        let key = BatchKey { material, casts_shadow, layout: source.layout(), chunk: chunk_of(at.translation) };
        materials.entry(material).or_insert_with(|| handle.clone());
        groups.entry(key).or_default().push(Still { entity: part.entity, mesh: mesh.id(), at: *at });
    }
    report.draws_before = draws.values().collect::<HashSet<_>>().len();

    // Copies of each mesh and material: a draw call goes only with the last of them.
    let mut copies: HashMap<Drawn, usize> = HashMap::new();
    draws.values().for_each(|d| *copies.entry(*d).or_default() += 1);
    groups.retain(|_, stills| stills.len() > 1);
    let of_all_chunks = |key: &BatchKey| BatchKey { chunk: (0, 0), ..*key };
    let mut by_material: HashMap<BatchKey, (usize, HashMap<AssetId<Mesh>, usize>)> = HashMap::new();
    for (key, stills) in &groups {
        let (chunks, used) = by_material.entry(of_all_chunks(key)).or_default();
        *chunks += 1;
        stills.iter().for_each(|s| *used.entry(s.mesh).or_default() += 1);
    }
    groups.retain(|key, _| {
        let (chunks, used) = &by_material[&of_all_chunks(key)];
        let freed = used.iter().filter(|(mesh, n)| copies[&(**mesh, Some(key.material))] == **n).count();
        worth_joining(used.values().sum(), freed, *chunks)
    });

    let mut joined: Vec<(BatchKey, Joined, usize)> = Vec::new();
    let mut gone: HashSet<Entity> = HashSet::new();
    for (key, stills) in &groups {
        let on_ground = stills.iter().map(|s| s.at.translation.y).sum::<f32>() / stills.len() as f32;
        let middle = |c: i32| (c as f32 + 0.5) * CHUNK_M;
        let origin = Vec3::new(middle(key.chunk.0), on_ground, middle(key.chunk.1));
        let mut batch = Joined { origin, ..default() };
        let mut count = 0;
        for still in stills {
            let Some(source) = meshes.get(still.mesh).and_then(Source::of) else { continue };
            if count > 0 && batch.positions.len() + source.positions.len() > MAX_BATCH_VERTICES {
                joined.push((*key, std::mem::replace(&mut batch, Joined { origin, ..default() }), count));
                count = 0;
            }
            batch.add(&source, &still.at);
            count += 1;
            gone.insert(still.entity);
        }
        if count > 0 {
            joined.push((*key, batch, count));
        }
    }

    report.batches = joined.len();
    report.joined = gone.len();
    for (key, batch, parts) in joined {
        report.vertices += batch.positions.len();
        let origin = batch.origin;
        let mesh = world.resource_mut::<Assets<Mesh>>().add(batch.mesh());
        let mut drawn = world.spawn((
            PropBatch { parts },
            crate::MapScopedEntity,
            Mesh3d(mesh),
            materials[&key.material].clone(),
            Transform::from_translation(origin),
        ));
        if !key.casts_shadow {
            drawn.insert(NotShadowCaster);
        }
        report.casters_after += usize::from(key.casts_shadow);
    }
    report.casters_after += parts
        .iter()
        .filter(|p| draws.contains_key(&p.entity) && !gone.contains(&p.entity))
        .filter(|p| world.get::<NotShadowCaster>(p.entity).is_none())
        .count();
    for entity in gone {
        draws.remove(&entity);
        world.despawn(entity);
    }
    report.entities_after = draws.len() + report.batches;
    report.draws_after = draws.values().collect::<HashSet<_>>().len() + report.batches;
    report
}

#[cfg(test)]
mod tests {
    use bevy::ecs::world::CommandQueue;
    use poz2_sim::{ArmyStatsDb, Faction, MatchSetup};

    use super::*;
    use crate::garrison_render_tests::live_vfs;
    use crate::test_pictures::Stage;
    use crate::props::{self, MapPropVisual, PreloadedMapProps};

    /// A lopsided wedge with a tangent on every corner, so nothing about it is symmetric.
    fn wedge(size: f32) -> Mesh {
        let mesh = Cuboid::new(size, size * 0.7, size * 1.6).mesh().build();
        let mesh = mesh.with_generated_tangents().unwrap();
        mesh.translated_by(Vec3::new(0.3, size * 0.35, -0.2))
    }

    /// The middle of a chunk, where the test props stand.
    const MIDDLE: Vec3 = Vec3::new(CHUNK_M * 0.5, 0.0, CHUNK_M * 0.5);

    /// Turned, leaning, squeezed and (every third) mirrored: how retail places its props.
    fn poses(count: usize) -> Vec<Transform> {
        (0..count)
            .map(|i| {
                let n = i as f32;
                let mirror = if i % 3 == 2 { -1.0 } else { 1.0 };
                Transform::from_translation(MIDDLE + Vec3::new((n * 5.3) % 23.0 - 11.0, 0.03 * n, (n * 3.7) % 19.0 - 9.0))
                    .with_rotation(Quat::from_euler(EulerRot::YXZ, n * 0.9, 0.12, -0.2))
                    .with_scale(Vec3::new(mirror * (0.8 + 0.1 * (n % 4.0)), 1.3, 0.9))
            })
            .collect()
    }

    /// `count` props of two shapes and two materials; the parts, in order.
    fn scatter(world: &mut World, count: usize) -> Vec<PlacedPart> {
        let shapes = [wedge(1.6), wedge(2.3)].map(|m| world.resource_mut::<Assets<Mesh>>().add(m));
        let paints = [Color::srgb(0.7, 0.3, 0.2), Color::srgb(0.2, 0.5, 0.7)].map(|c| {
            let paint = StandardMaterial { base_color: c, perceptual_roughness: 0.4, ..default() };
            world.resource_mut::<Assets<StandardMaterial>>().add(paint)
        });
        let place = |(i, at): (usize, Transform)| {
            let paint = MeshMaterial3d(paints[i / 2 % 2].clone());
            let mut part = world.spawn((Mesh3d(shapes[i % 2].clone()), paint, at, MapPropVisual { entity_id: i as u32 }));
            if i % 5 == 4 {
                part.insert(NotShadowCaster);
            }
            PlacedPart { entity: part.id(), prop: i as u32 }
        };
        poses(count).into_iter().enumerate().map(place).collect()
    }

    type Corner = [f32; 12];

    /// Every corner of every triangle as the vertex shader hands it on: place, normal, tangent
    /// and texture coordinates, with the triangles' own order.
    fn drawn_corners(world: &mut World) -> Vec<Corner> {
        let mut out = Vec::new();
        let mut all = world.query::<(&Mesh3d, &Transform)>();
        let meshes = world.resource::<Assets<Mesh>>();
        for (mesh, at) in all.iter(world) {
            let part = Source::of(meshes.get(&mesh.0).unwrap()).unwrap();
            let turn = Mat3::from(at.compute_affine().matrix3);
            let normals = turn.inverse().transpose();
            for &i in part.indices {
                let i = i as usize;
                let place = at.compute_affine().transform_point3(part.positions[i].into());
                let normal = (normals * Vec3::from(part.normals[i])).normalize();
                let t = Vec4::from(part.tangents.unwrap()[i]);
                let tangent = (turn * t.truncate()).normalize();
                let side = t.w * turn.determinant().signum();
                let uv = part.uvs[i];
                out.push([
                    place.x, place.y, place.z, normal.x, normal.y, normal.z, tangent.x, tangent.y, tangent.z, side, uv[0], uv[1],
                ]);
            }
        }
        out
    }

    fn scene() -> World {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world
    }

    #[test]
    fn m86_joined_props_keep_every_corner_normal_and_tangent() {
        let mut world = scene();
        let parts = scatter(&mut world, 100);
        let before = drawn_corners(&mut world);
        let report = join_still(&mut world, &parts, &HashSet::new());
        let after = drawn_corners(&mut world);
        assert_eq!((report.entities_before, report.casters_before), (100, 80));
        // One mesh each of two materials, with a shadow and without.
        assert_eq!((report.joined, report.entities_after, report.casters_after), (100, 4, 2), "{report:?}");
        assert_eq!(report.entities_after, world.query::<&Mesh3d>().iter(&world).count());
        assert_eq!(before.len(), after.len(), "no triangle is lost or drawn twice");
        // Triangles come out in another order; each is found again, corner for corner.
        let mut left: Vec<&[Corner; 3]> = after.as_chunks::<3>().0.iter().collect();
        for triangle in before.as_chunks::<3>().0 {
            let same = |other: &[Corner; 3]| {
                triangle.as_flattened().iter().zip(other.as_flattened()).all(|(a, b)| (a - b).abs() < 2e-4)
            };
            let found = left.iter().position(|t| same(t)).unwrap_or_else(|| panic!("{triangle:?} is gone"));
            left.swap_remove(found);
        }
    }

    #[test]
    fn m86_what_may_change_and_what_casts_no_shadow_stay_apart() {
        let mut world = scene();
        let parts = scatter(&mut world, 200);
        let changing: HashSet<u32> = (0..200).filter(|i| i % 4 == 0).collect();
        let report = join_still(&mut world, &parts, &changing);
        let there: HashSet<u32> =
            parts.iter().filter(|p| world.get::<MapPropVisual>(p.entity).is_some()).map(|p| p.prop).collect();
        assert_eq!(there, changing, "those that may change stay, the others are joined");
        // The shadow pass draws exactly the parts it drew: every fifth casts none.
        let mut batches = world.query::<(&PropBatch, Has<NotShadowCaster>)>();
        let shadowless: usize = batches.iter(&world).filter(|b| b.1).map(|b| b.0.parts).sum();
        let casting: usize = batches.iter(&world).filter(|b| !b.1).map(|b| b.0.parts).sum();
        let joined = |none: bool| (0..200).filter(|i| !there.contains(i) && (i % 5 == 4) == none).count();
        assert_eq!((shadowless, casting), (joined(true), joined(false)));
        // A map reload takes the joined ones off with the rest of the map.
        let scoped = world.query_filtered::<(), (With<PropBatch>, With<crate::MapScopedEntity>)>().iter(&world).count();
        assert_eq!(scoped, report.batches);
    }

    #[test]
    fn m86_props_far_apart_are_not_joined_and_copies_of_one_mesh_stay_instanced() {
        let mut world = scene();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(wedge(1.0));
        let paint = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let parts: Vec<PlacedPart> = (0..20)
            .map(|i| {
                let at = Transform::from_xyz((i / 2) as f32 * CHUNK_M + 1.0, 0.0, 3.0);
                let entity = world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(paint.clone()), at)).id();
                PlacedPart { entity, prop: i }
            })
            .collect();
        // Two copies on each of ten chunks: one draw call now, ten if they were joined.
        let report = join_still(&mut world, &parts, &HashSet::new());
        assert_eq!((report.joined, report.entities_after, report.draws_after), (0, 20, 1), "{report:?}");
        // Fewer draw calls always pay; more of them only for many entities less.
        assert!(worth_joining(2, 2, 1) && worth_joining(90, 1, 10));
        assert!(!worth_joining(80, 1, 10) && !worth_joining(10, 10, 10));
    }

    /// The renderer's own answer: the same scene under the sun, its shadows on the ground, drawn
    /// apart and joined.
    #[test]
    fn m86_joined_props_draw_the_same_picture_and_the_same_shadows() {
        let shoot = |join: bool| {
            let mut stage = Stage::new(256, 256, |_| {})?;
            let world = stage.app.world_mut();
            let ground = world.resource_mut::<Assets<Mesh>>().add(Plane3d::default().mesh().size(60.0, 60.0).build());
            let earth = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::from_color(Color::srgb(0.5, 0.5, 0.45)));
            world.spawn((Mesh3d(ground), MeshMaterial3d(earth), Transform::from_translation(MIDDLE)));
            world.spawn((
                DirectionalLight { shadow_maps_enabled: true, illuminance: 6_000.0, ..default() },
                Transform::from_xyz(8.0, 9.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
            ));
            let parts = scatter(world, 100);
            if join {
                assert_eq!(join_still(world, &parts, &HashSet::new()).joined, 100);
            }
            stage.look(Transform::from_translation(MIDDLE + Vec3::new(0.0, 30.0, 22.0)).looking_at(MIDDLE, Vec3::Y), 30.0, 30.0);
            Some(stage.shoot())
        };
        let (Some(apart), Some(joined)) = (shoot(false), shoot(true)) else { return };
        let (mut off, mut seen) = (0, HashSet::new());
        for y in 0..256 {
            for x in 0..256 {
                let (a, b) = (apart.at(x, y), joined.at(x, y));
                seen.insert(a);
                off += usize::from(a.iter().zip(b).any(|(a, b)| (a - b).abs() > 3));
            }
        }
        assert!(seen.len() > 50, "there is a scene to compare: {} colours", seen.len());
        // An edge may fall on the other side of a pixel's centre here and there.
        assert!(off <= 40, "{off} of 65536 pixels differ");
    }

    /// The installed game: how much there is left to draw, and that nothing a match may
    /// change was joined.
    #[test]
    fn m86_what_joining_saves_on_langres_and_red_ball_express() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install missing");
            return;
        };
        let db = ArmyStatsDb::load_from_vfs(&vfs);
        for query in ["(2-4)_langres/langres", "8p_redball_express/8p_redball_express"] {
            let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, query).unwrap();
            let setup = MatchSetup { seed: 86, players: vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)] };
            let sim = SimWorld::from_map_with_setup(map.clone(), db.clone(), &setup);
            let changing = props_that_change(&sim);
            // The biggest charge there is, on everything at once: what it takes is on the list.
            let mut cover = map.cover.clone();
            let (wide, deep) = (sim.playable_width, sim.playable_height);
            let blown = cover.breach_objects_near(0.0, 0.0, 1.0e5, wide, deep);
            assert!(blown.len() > 500 && blown.iter().all(|id| changing.contains(id)), "{query}: {} go", blown.len());
            let mut pre = PreloadedMapProps::load_for_scene(&vfs, &map);
            let mut world = scene();
            world.init_resource::<Assets<Image>>();
            world.init_resource::<Assets<crate::house_walls::HouseWallMaterial>>();
            let mut queue = CommandQueue::default();
            let (mut meshes, mut materials) = (Assets::default(), Assets::default());
            props::spawn_map_props(
                &mut Commands::new(&mut queue, &world),
                &mut pre.textures,
                &mut pre.models,
                &map.placed_entities,
                &mut meshes,
                &mut materials,
                &mut Assets::default(),
                &mut Assets::<Image>::default(),
                props::PropLook::full(false),
            );
            world.insert_resource(meshes);
            world.insert_resource(materials);
            // No match is there, so nothing is joined yet.
            queue.apply(&mut world);
            let parts: Vec<PlacedPart> = world
                .query::<(Entity, &MapPropVisual)>()
                .iter(&world)
                .map(|(entity, prop)| PlacedPart { entity, prop: prop.entity_id })
                .collect();
            let names: HashMap<u32, &str> = map.placed_entities.iter().map(|p| (p.id, p.ebp_name.as_str())).collect();
            let still: HashSet<u32> = parts.iter().map(|p| p.prop).filter(|p| !changing.contains(p)).collect();
            let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
            for id in &still {
                *kinds.entry(names[id]).or_default() += 1;
            }
            let began = std::time::Instant::now();
            let report = join_still(&mut world, &parts, &changing);
            println!("{query}: {report:?} in {:.0?}", began.elapsed());
            println!("  {} props may change, {} never do: {kinds:?}", changing.len(), still.len());
            let left: HashSet<u32> = world.query::<&MapPropVisual>().iter(&world).map(|p| p.entity_id).collect();
            let drawn: HashSet<u32> = parts.iter().map(|p| p.prop).collect();
            assert!(changing.intersection(&drawn).all(|id| left.contains(id)), "a prop the match may change was joined");
            let (fewer, more) = (report.entities_before - report.entities_after, report.draws_after.saturating_sub(report.draws_before));
            assert!(fewer > 0 && fewer >= ENTITIES_PER_DRAW * more, "{report:?}");
        }
    }
}
