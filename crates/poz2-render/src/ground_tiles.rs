//! M85: the ground is drawn in tiles.
//!
//! The terrain is one mesh with a vertex on every height sample of its map, half a million of
//! them and more. Shells dig into it, and a mesh that changed goes to the graphics card again
//! as a whole: every crater cost some fifty megabytes and a frame that came late. So that mesh
//! stays in memory, for everyone who reads the ground ([`TerrainSurface`]), and what is drawn
//! is cut from it in tiles. A shell redraws the ones it landed on, one to four.

use bevy::asset::{AssetEventSystems, RenderAssetUsages};
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::NoAutoAabb;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;

use crate::TerrainSurface;
use crate::terrain::{self, Coh2TerrainMaterial, GridRect, TerrainMeshGrid};

/// Cells along the side of a tile. An even number: beyond the playable ground two by two cells
/// are drawn as one piece ([`terrain::build_terrain_mesh`]), and no border may cut it.
const TILE_CELLS: usize = 64;

pub(crate) struct GroundTilesPlugin;

impl Plugin for GroundTilesPlugin {
    fn build(&self, app: &mut App) {
        // Late enough for a ground that was made and dug in this frame, and before anything asks
        // what is in view or which meshes changed.
        app.init_resource::<GroundTiles>().add_systems(
            PostUpdate,
            (lay_tiles, redraw_tiles).chain().before(TransformSystems::Propagate).before(AssetEventSystems),
        );
    }
}

/// A piece of the ground as it is drawn, a child of the ground's own entity.
#[derive(Component)]
pub(crate) struct GroundTile {
    pub triangles: usize,
}

/// The tiles of the ground that lies there now.
#[derive(Resource, Default)]
pub(crate) struct GroundTiles {
    /// The mesh they are cut from.
    ground: Option<AssetId<Mesh>>,
    tiles: Vec<(Handle<Mesh>, Tile)>,
    /// Where it changed since they were drawn.
    changed: Vec<GridRect>,
}

impl GroundTiles {
    /// The ground's mesh changed at these vertices: the tiles there are drawn anew this frame.
    pub fn changed_at(&mut self, vertices: impl IntoIterator<Item = GridRect>) {
        self.changed.extend(vertices);
    }
}

/// What a tile shows of the ground.
struct Tile {
    /// The ground's vertices.
    rect: GridRect,
    /// The triangles, by the tile's own vertices.
    indices: Vec<u16>,
}

impl Tile {
    /// Shares the triangles of `ground` out. `None` if it is no mesh of
    /// [`terrain::build_terrain_mesh`].
    fn cut(ground: &Mesh) -> Option<Vec<Self>> {
        let grid = grid_of(ground)?;
        let Some(Indices::U32(indices)) = ground.indices() else { return None };
        let count = |vertices: usize| (vertices - 1).div_ceil(TILE_CELLS);
        let side = |tile: usize, vertices: usize| (tile * TILE_CELLS, ((tile + 1) * TILE_CELLS).min(vertices - 1));
        let (across, along) = (count(grid.verts_x), count(grid.verts_z));
        let mut tiles: Vec<Self> = (0..across * along)
            .map(|i| [side(i % across, grid.verts_x), side(i / across, grid.verts_z)])
            .map(|rect| Self { rect, indices: Vec::new() })
            .collect();
        for corners in indices.as_chunks::<3>().0 {
            let [a, b, c] = corners.map(|v| (v as usize % grid.verts_x, v as usize / grid.verts_x));
            let (ix, iz) = (a.0.min(b.0).min(c.0), a.1.min(b.1).min(c.1));
            let tile = tiles.get_mut(iz / TILE_CELLS * across + ix / TILE_CELLS)?;
            let [(x0, x1), (z0, z1)] = tile.rect;
            for (ix, iz) in [a, b, c] {
                let inside = (x0..=x1).contains(&ix) && (z0..=z1).contains(&iz);
                tile.indices.push(inside.then(|| (iz - z0) * (x1 - x0 + 1) + ix - x0)? as u16);
            }
        }
        // The graphics card takes no empty mesh.
        tiles.retain(|t| !t.indices.is_empty());
        Some(tiles)
    }

    /// Its piece of what `ground` has for each vertex.
    fn rows<'a, T>(&self, all: &'a [T], grid: &TerrainMeshGrid) -> impl Iterator<Item = &'a T> {
        let ([(x0, x1), (z0, z1)], width) = (self.rect, grid.verts_x);
        (z0..=z1).flat_map(move |iz| &all[iz * width + x0..=iz * width + x1])
    }

    /// The tile as `ground` looks now, packed for the card.
    fn mesh(&self, ground: &Mesh) -> Option<Mesh> {
        self.piece(ground).map(crate::mesh_pack::small)
    }

    /// The tile with all its vertices have in `ground`, to the bit.
    fn piece(&self, ground: &Mesh) -> Option<Mesh> {
        use VertexAttributeValues::{Float32x2, Float32x3, Float32x4};
        let grid = grid_of(ground)?;
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        for (attribute, all) in ground.attributes() {
            let own = match all {
                Float32x2(all) => Float32x2(self.rows(all, &grid).copied().collect()),
                Float32x3(all) => Float32x3(self.rows(all, &grid).copied().collect()),
                Float32x4(all) => Float32x4(self.rows(all, &grid).copied().collect()),
                _ => return None,
            };
            mesh.insert_attribute(*attribute, own);
        }
        mesh.insert_indices(Indices::U16(self.indices.clone()));
        Some(mesh)
    }

    /// The box it stays in, whatever shells do to the ground.
    fn bounds(&self, ground: &Mesh) -> Option<Aabb> {
        let grid = grid_of(ground)?;
        let places = || self.rows(positions(ground).unwrap_or_default(), &grid).copied().map(Vec3::from);
        Some(Aabb::from_min_max(
            places().reduce(Vec3::min)? - Vec3::Y * terrain::CRATER_STACK_MAX_M,
            places().reduce(Vec3::max)? + Vec3::Y * terrain::CRATER_RAISE_MAX_M,
        ))
    }
}

fn positions(mesh: &Mesh) -> Option<&[[f32; 3]]> {
    mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()
}

fn grid_of(ground: &Mesh) -> Option<TerrainMeshGrid> {
    TerrainMeshGrid::from_positions(positions(ground)?)
}

/// A new map came up: cuts its ground into tiles.
#[allow(clippy::type_complexity)]
fn lay_tiles(
    mut commands: Commands,
    grounds: Query<
        (Entity, &Mesh3d, Option<&MeshMaterial3d<Coh2TerrainMaterial>>, Option<&MeshMaterial3d<StandardMaterial>>),
        Added<TerrainSurface>,
    >,
    mut meshes: ResMut<Assets<Mesh>>,
    mut tiles: ResMut<GroundTiles>,
) {
    let Some((ground, whole, painted, plain)) = grounds.iter().last() else { return };
    // The tiles before went with the ground they lay on.
    *tiles = GroundTiles::default();
    let cut = |ground: &Mesh| -> Option<Vec<_>> {
        let tiles = Tile::cut(ground)?.into_iter();
        tiles.map(|t| Some((t.mesh(ground)?, t.bounds(ground)?, t))).collect()
    };
    // Any other mesh is drawn as it is.
    let Some(pieces) = meshes.get(&whole.0).and_then(cut) else { return };
    for (mesh, bounds, tile) in pieces {
        let mesh = meshes.add(mesh);
        let mut drawn = commands.spawn((
            GroundTile { triangles: tile.indices.len() / 3 },
            Mesh3d(mesh.clone()),
            bounds,
            // Bevy would measure the tile anew, without the room for craters.
            NoAutoAabb,
            NotShadowCaster,
        ));
        if let Some(material) = painted {
            drawn.insert(material.clone());
        }
        if let Some(material) = plain {
            drawn.insert(material.clone());
        }
        drawn.insert(ChildOf(ground));
        tiles.tiles.push((mesh, tile));
    }
    tiles.ground = Some(whole.0.id());
    if let Some(mut whole) = meshes.get_mut(&whole.0) {
        // Everyone goes on reading it, and nothing draws it any more.
        whole.asset_usage = RenderAssetUsages::MAIN_WORLD;
    }
}

/// Draws the tiles anew where the ground changed.
fn redraw_tiles(mut tiles: ResMut<GroundTiles>, mut meshes: ResMut<Assets<Mesh>>) {
    if tiles.changed.is_empty() {
        return;
    }
    let changed = std::mem::take(&mut tiles.changed);
    let Some(ground) = tiles.ground.and_then(|g| meshes.get(g)) else { return };
    let meet = |a: &GridRect, b: &GridRect| a.iter().zip(b).all(|(a, b)| a.0 <= b.1 && b.0 <= a.1);
    let there = tiles.tiles.iter().filter(|(_, t)| changed.iter().any(|c| meet(c, &t.rect)));
    let anew: Vec<_> = there.filter_map(|(mesh, tile)| Some((mesh.clone(), tile.mesh(ground)?))).collect();
    for (mesh, now) in anew {
        crate::engine_helpers::put(&mut meshes, &mesh, now);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use poz2_map::{Heightfield, ScenarioMap};
    use poz2_sim::{ShellCrater, SimWorld};

    use super::*;
    use crate::engine_helpers::readable_mesh;
    use crate::terrain::{CraterDig, TerrainOverlayKind, TerrainOverlaySurface};
    use crate::{FogPov, SimResource, TerrainCraterDeform, dig_shell_craters_into_terrain};

    /// Hills of `width` × `height` samples, a metre apart, `edge` metres of them beyond the
    /// playable rect.
    fn hills(width: usize, height: usize, edge: f32) -> ScenarioMap {
        let mut map = crate::fog::tests::flat_map();
        let hill = |i: usize| 6.0 + ((i % width) as f32 * 0.07).sin() * 4.0 + ((i / width) as f32 * 0.05).cos() * 3.0;
        map.heightfield = Heightfield {
            width,
            height,
            cell_size: 1.0,
            heights: (0..width * height).map(hill).collect(),
            min_height: -1.0,
            max_height: 13.0,
        };
        map.info.playable_width = (width - 1) as f32 - 2.0 * edge;
        map.info.playable_height = (height - 1) as f32 - 2.0 * edge;
        map
    }

    /// The triangles of some meshes with all their corners have, in no order: how many, and a
    /// number that changes when any of them does.
    fn triangles<'a>(meshes: impl IntoIterator<Item = &'a Mesh>) -> (usize, u64) {
        let (mut count, mut sum) = (0, 0u64);
        for mesh in meshes {
            let mut corners = vec![DefaultHasher::new(); mesh.count_vertices()];
            for (attribute, values) in mesh.attributes() {
                let size = values.get_bytes().len() / corners.len();
                for (corner, bytes) in corners.iter_mut().zip(values.get_bytes().chunks(size)) {
                    attribute.name.hash(corner);
                    bytes.hash(corner);
                }
            }
            let corners: Vec<u64> = corners.iter().map(Hasher::finish).collect();
            let order: Vec<usize> = mesh.indices().unwrap().iter().collect();
            for triangle in order.as_chunks::<3>().0 {
                let mut around = DefaultHasher::new();
                triangle.map(|v| corners[v]).hash(&mut around);
                sum = sum.wrapping_add(around.finish());
                count += 1;
            }
        }
        (count, sum)
    }

    fn cut(ground: &Mesh) -> Vec<Mesh> {
        Tile::cut(ground).expect("a ground").iter().map(|t| t.piece(ground).unwrap()).collect()
    }

    /// Each triangle of the ground is in one tile, with everything its corners have, on hills
    /// with the coarse ground around them and on maps of the game.
    #[test]
    fn m85_the_tiles_are_the_whole_ground() {
        let ground = terrain::build_terrain_mesh(&hills(181, 150, 30.0), true);
        let tiles = cut(&ground);
        assert_eq!(tiles.len(), 9, "3 × 3 of 64 cells");
        assert_eq!(triangles(&tiles), triangles([&ground]));
        let (count, sum) = triangles([&ground]);
        assert!(count < 2 * 180 * 149 && triangles(&tiles[1..]) != (count, sum), "it has coarse parts, and all count");

        // No ground: a mesh that someone drew.
        assert!(Tile::cut(&Cuboid::default().mesh().build()).is_none());
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        for name in ["railsandmetal", "langres", "2p_la_gleize_breakout"] {
            let map = ScenarioMap::load_from_vfs(&vfs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
            let ground = terrain::build_terrain_mesh(&map, true);
            let tiles = cut(&ground);
            assert_eq!(triangles(&tiles), triangles([&ground]), "{name}");
            let largest = tiles.iter().map(Mesh::count_vertices).max().unwrap();
            println!("{name}: {} vertices, {} tiles, the largest of {largest}", ground.count_vertices(), tiles.len());
            assert!(largest <= 65 * 65, "{name}: {largest}");
        }
    }

    /// The systems in a match on `map`, a quarter of a second to the frame.
    fn playing(map: ScenarioMap) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(250)))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_resource::<TerrainCraterDeform>()
            .add_plugins(GroundTilesPlugin)
            .add_systems(Update, dig_shell_craters_into_terrain);
        let ground = terrain::build_terrain_mesh(&map, true);
        let world = app.world_mut();
        world.insert_resource(crate::m21_render_clarity_tests::sim_with(SimWorld::from_map(map, 5), FogPov::ObserverAll));
        let mesh = world.resource_mut::<Assets<Mesh>>().add(ground);
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let ground = world.spawn((Mesh3d(mesh), MeshMaterial3d(material), TerrainSurface)).id();
        app.update();
        (app, ground)
    }

    fn shell(app: &mut App, x: f32, z: f32, radius: f32) {
        let craters = &mut app.world_mut().resource_mut::<SimResource>().world.craters;
        craters.push(ShellCrater { id: craters.len() as u32 + 1, x, z, radius, heavy_cover: false, depth: radius * 0.3 });
    }

    /// The meshes that changed in the last frame.
    fn redrawn(app: &mut App) -> HashSet<AssetId<Mesh>> {
        let mut events = app.world_mut().resource_mut::<Messages<AssetEvent<Mesh>>>();
        let changed = |e| match e {
            AssetEvent::Modified { id } => Some(id),
            _ => None,
        };
        events.drain().filter_map(changed).collect()
    }

    /// The tiles are what is drawn: the ground as it is, inside of the boxes they are culled by.
    fn check(app: &mut App, ground: Entity) -> usize {
        let world = app.world_mut();
        let tiles: Vec<(AssetId<Mesh>, Aabb, usize)> = world
            .query::<(&Mesh3d, &Aabb, &GroundTile, &ChildOf, &NotShadowCaster, &MeshMaterial3d<StandardMaterial>)>()
            .iter(world)
            .map(|(mesh, bounds, tile, parent, ..)| {
                assert_eq!(parent.parent(), ground);
                (mesh.id(), *bounds, tile.triangles)
            })
            .collect();
        let meshes = world.resource::<Assets<Mesh>>();
        let whole = meshes.get(&world.get::<Mesh3d>(ground).unwrap().0).unwrap();
        assert_eq!(whole.asset_usage, RenderAssetUsages::MAIN_WORLD, "it is not drawn itself");
        let drawn = || tiles.iter().map(|t| meshes.get(t.0).unwrap());
        // Packing leaves the places alone, and rounds the rest.
        let places = |mesh: &Mesh| {
            let mut bare = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::MAIN_WORLD);
            bare.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions(mesh).unwrap().to_vec());
            bare.insert_indices(mesh.indices().unwrap().clone());
            bare
        };
        let shown: Vec<Mesh> = drawn().map(places).collect();
        assert_eq!(triangles(&shown), triangles([&places(whole)]));
        assert_eq!(tiles.iter().map(|t| t.2).sum::<usize>(), triangles([whole]).0);
        for (mesh, (_, bounds, _)) in drawn().zip(&tiles) {
            assert_eq!(mesh.asset_usage, RenderAssetUsages::RENDER_WORLD);
            for p in positions(mesh).unwrap() {
                let out = (Vec3::from(*p) - Vec3::from(bounds.center)).abs() - Vec3::from(bounds.half_extents);
                assert!(out.max_element() < 1e-3, "{p:?} is outside of {bounds:?}");
            }
        }
        tiles.len()
    }

    /// A shell redraws the tiles it landed on and no other, and only the road it hit.
    #[test]
    fn m85_a_shell_redraws_only_where_it_lands() {
        // Samples from -128 to 128 along both sides: tiles meet at -64, 0 and 64.
        let (mut app, ground) = playing(hills(257, 257, 20.0));
        assert_eq!(check(&mut app, ground), 16);
        let road = |app: &mut App, x: f32, z: f32| {
            let strip = Plane3d::default().mesh().size(30.0, 4.0).subdivisions(20).build().translated_by(Vec3::new(x, 9.0, z));
            let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(strip);
            let bounds = Aabb::from_min_max(Vec3::new(x - 15.0, 8.0, z - 2.0), Vec3::new(x + 15.0, 10.0, z + 2.0));
            app.world_mut().spawn((Mesh3d(mesh.clone()), TerrainOverlaySurface { kind: TerrainOverlayKind::RoadRibbon }, bounds));
            mesh.id()
        };
        let (hit, spared) = (road(&mut app, 30.0, 30.0), road(&mut app, -90.0, 100.0));
        app.update();
        redrawn(&mut app);
        let whole = app.world().get::<Mesh3d>(ground).unwrap().id();
        for (x, z, tiles, roads) in [(30.0, 30.0, 1, 1), (0.0, -30.0, 2, 0), (64.0, 64.0, 4, 0), (-127.0, 126.0, 1, 0)] {
            shell(&mut app, x, z, 3.0);
            app.update();
            let mut redrawn = redrawn(&mut app);
            assert!(redrawn.remove(&whole), "the ground at {x}, {z} is dug");
            assert_eq!(redrawn.contains(&hit), roads == 1, "at {x}, {z}");
            assert!(!redrawn.contains(&spared));
            assert_eq!(redrawn.len(), tiles + roads, "at {x}, {z}");
            check(&mut app, ground);
            app.update();
            assert!(self::redrawn(&mut app).is_empty(), "and that was all");
        }
        // A barrage on one spot stays in the boxes.
        for i in 0..60 {
            shell(&mut app, 10.0 + (i % 7) as f32 * 0.8, 12.0 + (i % 5) as f32 * 0.9, 2.0 + (i % 4) as f32);
        }
        app.update();
        check(&mut app, ground);
        let drop = app.world().resource::<TerrainCraterDeform>().crater_ground_offset(12.0, 14.0);
        assert!(drop < -0.8, "it is a deep hole: {drop}");

        // The next map's ground takes the tiles of this one with it.
        app.world_mut().entity_mut(ground).despawn();
        let next = terrain::build_terrain_mesh(&hills(100, 80, 0.0), true);
        let world = app.world_mut();
        world.resource_mut::<SimResource>().world.craters.clear();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(next);
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let next = world.spawn((Mesh3d(mesh), MeshMaterial3d(material), TerrainSurface)).id();
        app.update();
        assert_eq!(check(&mut app, next), 4);
    }

    /// On a graphics card: a retail map's ground in tiles is the picture it was in one piece,
    /// with a shell's hole across the corner of four tiles too.
    #[test]
    fn m85_the_ground_in_tiles_looks_the_same() {
        const PX: u32 = 512;
        let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
        let mut pictures = Vec::new();
        for tiled in [false, true] {
            let more = |app: &mut App| {
                if tiled {
                    app.add_plugins(GroundTilesPlugin);
                }
            };
            let Some((mut stage, map)) = crate::seated::tests::real_ground(&vfs, "langres", PX, PX, more) else { return };
            let world = stage.app.world_mut();
            let ground = world.query_filtered::<&Mesh3d, With<TerrainSurface>>().single(world).unwrap().0.clone();
            let grid = grid_of(world.resource::<Assets<Mesh>>().get(&ground).unwrap()).unwrap();
            // The corner of tiles nearest to the middle of the map.
            let corner = |from: f32, step: f32| from + (-from / step / TILE_CELLS as f32).round() * TILE_CELLS as f32 * step;
            let (x, z) = (corner(grid.x0, grid.dx), corner(grid.z0, grid.dz));
            let above = Transform::from_xyz(x, 200.0, z).looking_at(Vec3::new(x, 0.0, z), Vec3::NEG_Z);
            stage.look(above, 100.0, 100.0);
            let whole = stage.shoot();
            let world = stage.app.world_mut();
            let craters = [CraterDig { x: x + 1.0, z: z - 1.0, radius: 5.0, depth: 0.9, scorch: 1.0, heavy: false }];
            let mut meshes = world.resource_mut::<Assets<Mesh>>();
            assert!(terrain::dig_terrain_craters(&mut meshes.get_mut(&ground).unwrap(), &craters) > 20);
            if tiled {
                world.resource_mut::<GroundTiles>().changed_at(grid.changed_by(&craters));
            }
            let dug = stage.shoot();
            if tiled {
                let world = stage.app.world_mut();
                assert!(world.query::<&GroundTile>().iter(world).count() > 20);
                let left = world.resource::<Assets<Mesh>>();
                assert!(left.contains(&ground) && left.iter().all(|(id, m)| m.asset_usage != RenderAssetUsages::RENDER_WORLD || readable_mesh(left, id).is_none()));
            }
            pictures.push((whole, dug, map));
        }
        let [(whole, dug, _), (tiles, dug_tiles, _)] = &pictures[..] else { unreachable!() };
        let apart = |a: &crate::test_pictures::Picture, b: &crate::test_pictures::Picture| {
            let at = (0..PX * PX).map(|i| (i % PX, i / PX));
            let off = at.map(|(x, y)| (0..3).map(|c| (a.at(x, y)[c] - b.at(x, y)[c]).abs()).max().unwrap());
            off.fold((0, 0), |(most, changed), off| (most.max(off), changed + u32::from(off > 8)))
        };
        println!("in tiles {:?}, dug {:?}, by the shell {:?}", apart(whole, tiles), apart(dug, dug_tiles), apart(whole, dug));
        assert!(apart(whole, tiles).0 <= 2, "{:?}", apart(whole, tiles));
        assert!(apart(dug, dug_tiles).0 <= 2, "{:?}", apart(dug, dug_tiles));
        assert!(apart(tiles, dug_tiles).1 > 500, "the hole is seen: {:?}", apart(tiles, dug_tiles));
    }
}
