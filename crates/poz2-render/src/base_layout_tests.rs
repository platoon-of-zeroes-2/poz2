//! The bases of the US Forces and the British as the client draws them on the
//! ranked maps, measured in the drawn geometry itself: nothing stands in anything else,
//! nothing hangs over the ground or drowns in it, and what the simulation knows of a
//! structure can be seen on it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;
use bevy::mesh::VertexAttributeValues;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use poz2_map::ScenarioMap;
use poz2_sim::{ArmyStatsDb, BaseModuleState, BuildingKind, Faction, MatchSetup, SimWorld};
use poz2_vfs::Vfs;

use crate::construction::ConstructionPlugin;
use crate::footing::{Bank, FootingPlugin};
use crate::seated::tests::upload;
use crate::structure_looks::{Dressed, Fit, Look, StructureLooksPlugin, Wear};
use crate::units::{UnitArtKind, UnitRenderLibrary};
use crate::{BaseModuleVisual, BasePerimeterVisual, BuildingVisual, FieldDefenseVisual, FogPov, SharedAssets};

/// All that stands in the two bases.
const BASES: [UnitArtKind; 14] = [
    UnitArtKind::UsfBuilding1,
    UnitArtKind::UsfBuilding2,
    UnitArtKind::UsfBuilding3,
    UnitArtKind::UsfTankDepot,
    UnitArtKind::UsfWeaponRack,
    UnitArtKind::UsfMgNest,
    UnitArtKind::UsfBaseSandbagWall,
    UnitArtKind::BritishHq,
    UnitArtKind::BritishBuilding1,
    UnitArtKind::BritishBuilding2,
    UnitArtKind::BritishWeaponRackBren,
    UnitArtKind::BritishWeaponRackPiat,
    UnitArtKind::BritishMgPit,
    UnitArtKind::British25Pounder,
];

fn retail() -> Option<Vfs> {
    let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
        eprintln!("skipping: Company of Heroes 2 is not installed");
        return None;
    };
    Some(Vfs::mount(&dir, "english").expect("mount"))
}

fn client(vfs: &Vfs) -> App {
    client_with(vfs, &BASES)
}

/// The client's own systems for what stands in a base, with the models of `kinds` and nothing
/// to draw yet.
pub(crate) fn client_with(vfs: &Vfs, kinds: &[UnitArtKind]) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default(), TransformPlugin))
        .add_plugins((StructureLooksPlugin, FootingPlugin, ConstructionPlugin))
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<StandardMaterial>()
        .init_asset::<SkinnedMeshInverseBindposes>()
        .insert_resource(SharedAssets::default())
        .add_systems(
            Update,
            (
                crate::sync_buildings_and_destruction,
                crate::sync_field_defenses,
                crate::sync_base_modules,
                crate::sync_base_perimeters,
            ),
        );
    // As the game's own visibility plugin has it.
    app.world_mut().register_required_components::<Mesh3d, Visibility>();
    let (lib, _) = upload(app.world_mut(), vfs, kinds);
    app.insert_resource(lib);
    app
}

/// Draws `sim`, and nothing of what was drawn before.
pub(crate) fn show(app: &mut App, sim: SimWorld) {
    let world = app.world_mut();
    let old: Vec<Entity> = world
        .query_filtered::<Entity, Or<(
            With<BuildingVisual>,
            With<BaseModuleVisual>,
            With<BasePerimeterVisual>,
            With<FieldDefenseVisual>,
        )>>()
        .iter(world)
        .collect();
    for root in old {
        world.entity_mut(root).despawn();
    }
    app.insert_resource(crate::m21_render_clarity_tests::sim_with(sim, FogPov::ObserverAll));
    app.update();
    app.update();
}

/// A match with a player at every start of `map`, the two armies in turn, the first of them
/// `first`, and everything of their bases bought.
fn full_bases(map: ScenarioMap, first: Faction) -> SimWorld {
    let sides = map.team_starting_positions().map(|s| s.len().max(1));
    let armies = [Faction::UsForces, Faction::British];
    let at = armies.iter().position(|f| *f == first).unwrap();
    let players = (0..2u8)
        .flat_map(|team| (0..sides[team as usize]).map(move |i| (team, armies[(at + i + team as usize) % 2])))
        .collect();
    let setup = MatchSetup { seed: 7, players };
    let mut world = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup);
    raise(&mut world);
    world
}

/// Every base module stands, bought and whole.
pub(crate) fn raise(world: &mut SimWorld) {
    for player in &mut world.players {
        // The guns of the British posts come with the research.
        (player.unlocked_platoon_post, player.unlocked_company_post) = (true, true);
        player.unlocked_weapon_racks = true;
    }
    for i in 0..world.base_modules.len() {
        let m = &world.base_modules[i];
        let id = world.buildings.iter().map(|b| b.id).max().unwrap_or(0) + 1;
        let post = m.kind.building().map(|kind| {
            let hq = world.buildings.iter().find(|b| b.owner == m.owner && b.kind == BuildingKind::Hq).expect("an HQ");
            let mut post = hq.clone();
            (post.id, post.kind) = (id, kind);
            (post.x, post.z, post.yaw) = (m.x, m.z, m.yaw);
            (post.build_progress, post.rally_point) = (1.0, None);
            post
        });
        let m = &mut world.base_modules[i];
        (m.state, m.progress, m.hp) = (BaseModuleState::Built, 1.0, m.max_hp);
        m.building_id = post.as_ref().map(|b| b.id);
        world.buildings.extend(post);
    }
}

/// Something drawn: which model, whose, and where.
struct Thing {
    art: UnitArtKind,
    owner: u8,
    at: Transform,
    parts: Vec<Handle<Mesh>>,
}

/// Everything that is drawn of the bases.
fn drawn(app: &mut App) -> Vec<Thing> {
    let world = app.world_mut();
    let lib = world.resource::<UnitRenderLibrary>();
    let wall: Vec<AssetId<Mesh>> = lib.parts[&UnitArtKind::UsfBaseSandbagWall].iter().map(|(m, _)| m.id()).collect();
    let mut out = Vec::new();
    let mut roots = world.query::<(Entity, &GlobalTransform, Option<&Dressed>, Option<&BasePerimeterVisual>, &Children)>();
    let mut found = Vec::new();
    for (root, at, dressed, perimeter, children) in roots.iter(world) {
        if dressed.is_none() && perimeter.is_none() {
            continue;
        }
        found.push((root, at.compute_transform(), dressed.map(|d| d.art), children.to_vec()));
    }
    let sim = &world.resource::<crate::SimResource>().world;
    let hqs: Vec<(u8, Vec2)> =
        sim.buildings.iter().filter(|b| b.kind == BuildingKind::Hq).map(|b| (b.owner, Vec2::new(b.x, b.z))).collect();
    for (_, at, art, children) in found {
        let parts: Vec<Handle<Mesh>> =
            children.iter().filter_map(|c| world.get::<Mesh3d>(*c)).map(|m| m.0.clone()).collect();
        let art = art.unwrap_or_else(|| {
            assert!(parts.iter().all(|m| wall.contains(&m.id())), "a wall of the ring");
            UnitArtKind::UsfBaseSandbagWall
        });
        let away = |hq: &(u8, Vec2)| hq.1.distance(Vec2::new(at.translation.x, at.translation.z));
        let owner = hqs.iter().min_by(|a, b| away(a).total_cmp(&away(b))).expect("an HQ").0;
        out.push(Thing { art, owner, at, parts });
    }
    out
}

/// Side of the cells that [`Shape`] counts in, metres.
const CELL_M: f32 = 0.1;

fn cell(v: f32) -> i16 {
    (v / CELL_M).floor() as i16
}

/// What a model fills, in its own frame.
struct Shape {
    /// Points on its surfaces, 5 cm apart, higher than what it heaps up round its foot.
    skin: Vec<Vec3>,
    /// The cells that hold one.
    filled: HashSet<[i16; 3]>,
    /// The lowest point over each cell of the ground, what goes into the ground included.
    lowest: HashMap<[i16; 2], f32>,
    /// The highest level surface no higher than a step over each cell of the ground.
    floor: HashMap<[i16; 2], f32>,
    /// The lowest points along its outline where it meets level ground.
    rim: Vec<Vec3>,
    /// The floors, unless they are dug in deep.
    boards: Vec<Vec3>,
}

/// Up to here a structure may meet its neighbour: banks of earth run into one another.
const BANK_M: f32 = 0.35;

impl Shape {
    fn new(meshes: &Assets<Mesh>, lib: &UnitRenderLibrary, parts: &[Handle<Mesh>]) -> Self {
        let mut out = Self {
            skin: Vec::new(),
            filled: HashSet::new(),
            lowest: HashMap::new(),
            floor: HashMap::new(),
            rim: Vec::new(),
            boards: Vec::new(),
        };
        for part in parts {
            let skirt = lib.skirts.get(&part.id());
            for (mesh, is_skirt) in [(Some(part), false), (skirt, true)] {
                let Some(mesh) = mesh.and_then(|m| meshes.get(m)) else { continue };
                let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
                    panic!("a mesh has positions")
                };
                let indices: Vec<usize> = mesh.indices().expect("indexed").iter().collect();
                for t in indices.as_chunks::<3>().0 {
                    out.add([t[0], t[1], t[2]].map(|i| Vec3::from(points[i])), is_skirt);
                }
            }
        }
        let middle = |[x, z]: [i16; 2], y: f32| Vec3::new((f32::from(x) + 0.5) * CELL_M, y, (f32::from(z) + 0.5) * CELL_M);
        for (&[x, z], &low) in &out.lowest {
            let over = |dx: i16, dz: i16| out.lowest.get(&[x + dx, z + dz]).copied().unwrap_or(f32::MAX);
            let open = |dx: i16, dz: i16| (1..=3).all(|k| over(dx * k, dz * k) > 0.6);
            if low < 0.02 && (open(1, 0) || open(-1, 0) || open(0, 1) || open(0, -1)) {
                let beside = (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz)));
                out.rim.push(middle([x, z], beside.map(|(dx, dz)| over(dx, dz)).fold(low, f32::min)));
            }
        }
        out.boards = out.floor.iter().map(|(&at, &y)| middle(at, y)).collect();
        out
    }

    fn add(&mut self, [a, b, c]: [Vec3; 3], is_skirt: bool) {
        let up = (b - a).cross(c - a).normalize_or_zero().y.abs();
        let steps = (a.distance(b).max(b.distance(c)).max(c.distance(a)) / 0.05).ceil().max(1.0) as usize;
        for i in 0..=steps {
            for j in 0..=steps - i {
                let (u, v) = (i as f32 / steps as f32, j as f32 / steps as f32);
                let p = a + (b - a) * u + (c - a) * v;
                let column = [cell(p.x), cell(p.z)];
                let lowest = self.lowest.entry(column).or_insert(f32::MAX);
                *lowest = lowest.min(p.y);
                if !is_skirt && up > 0.97 && (-0.05..0.4).contains(&p.y) {
                    let floor = self.floor.entry(column).or_insert(p.y);
                    *floor = floor.max(p.y);
                }
                if p.y > BANK_M && self.filled.insert([cell(p.x), cell(p.y), cell(p.z)]) {
                    self.skin.push(p);
                }
            }
        }
    }
}

/// Where a thing stands is a turn about the vertical and a stretch of its height.
fn carry(at: &Transform, p: Vec3) -> Vec3 {
    at.transform_point(p)
}

fn back(at: &Transform, p: Vec3) -> Vec3 {
    (at.rotation.inverse() * (p - at.translation)) / at.scale
}

/// The shapes of what is drawn, each worked out once.
#[derive(Default)]
struct Shapes(HashMap<Vec<AssetId<Mesh>>, Arc<Shape>>);

impl Shapes {
    fn of(&mut self, app: &App, thing: &Thing) -> Arc<Shape> {
        let key: Vec<AssetId<Mesh>> = thing.parts.iter().map(Handle::id).collect();
        let world = app.world();
        self.0
            .entry(key)
            .or_insert_with(|| {
                Arc::new(Shape::new(world.resource::<Assets<Mesh>>(), world.resource::<UnitRenderLibrary>(), &thing.parts))
            })
            .clone()
    }
}

/// How many cells of `b` lie in cells of `a`, and where the middle of them is.
fn shared(a: (&Transform, &Shape), b: (&Transform, &Shape)) -> (usize, Vec3) {
    let (mut n, mut sum) = (0, Vec3::ZERO);
    for &p in &b.1.skin {
        let world = carry(b.0, p);
        let q = back(a.0, world);
        if q.y > BANK_M && a.1.filled.contains(&[cell(q.x), cell(q.y), cell(q.z)]) {
            n += 1;
            sum += world;
        }
    }
    (n, sum / n.max(1) as f32)
}

/// The earth that is banked up under what is drawn: its height over each cell.
fn banks(app: &mut App) -> HashMap<[i16; 2], f32> {
    let world = app.world_mut();
    let all: Vec<(Vec3, Handle<Mesh>)> =
        world.query_filtered::<(&GlobalTransform, &Mesh3d), With<Bank>>().iter(world).map(|(at, m)| (at.translation(), m.0.clone())).collect();
    let meshes = world.resource::<Assets<Mesh>>();
    let mut out = HashMap::new();
    for (at, mesh) in all {
        let mesh = meshes.get(&mesh).expect("a bank has its mesh");
        let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let indices: Vec<usize> = mesh.indices().expect("indexed").iter().collect();
        for t in indices.as_chunks::<3>().0 {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| at + Vec3::from(points[i]));
            for i in 0..=6 {
                for j in 0..=6 - i {
                    let p = a + (b - a) * (i as f32 / 6.0) + (c - a) * (j as f32 / 6.0);
                    let height = out.entry([cell(p.x), cell(p.z)]).or_insert(p.y);
                    *height = p.y.max(*height);
                }
            }
        }
    }
    out
}

/// How a structure sits on its ground.
struct Seat {
    /// The share of its rim under which one sees through, 3 cm or more.
    hangs: f32,
    /// The widest gap under its rim, metres.
    gap: f32,
    /// The share of its floors that the ground covers, or comes within 1 cm of.
    drowned: f32,
}

fn seat(at: &Transform, shape: &Shape, ground: &dyn Fn(Vec3) -> f32) -> Seat {
    let over = |points: &[Vec3]| -> Vec<f32> {
        points.iter().map(|p| carry(at, *p)).map(|p| p.y - ground(p)).collect()
    };
    let share = |of: &[f32], is: &dyn Fn(f32) -> bool| of.iter().filter(|o| is(**o)).count() as f32 / of.len().max(1) as f32;
    let (rim, boards) = (over(&shape.rim), over(&shape.boards));
    Seat {
        hangs: share(&rim, &|o| o > 0.03),
        gap: rim.iter().copied().fold(0.0, f32::max),
        drowned: share(&boards, &|o| o < 0.01),
    }
}

/// Ranked maps whose bases lie on the most uneven ground, or closest together.
const HARD: [&str; 5] = [
    "langres",
    "6p_general_mud",
    "8p_coh2_city_17_spring_frontline",
    "2p_la_gleize_breakout",
    "4p_moscow_outskirts_fall_frontline",
];

/// Everything drawn of full bases of both armies on real maps: nothing stands in anything
/// else, the guns stand on the floors of their pits, no floor lies under the earth and next
/// to nothing hangs in the air.
#[test]
fn m85_bases_stand_free_and_on_their_ground() {
    let Some(vfs) = retail() else { return };
    let mut app = client(&vfs);
    let mut shapes = Shapes::default();
    // Sites, and those with a gap under the structure: as they stand, and upright at the
    // height of the ground under their middle.
    let (mut sites, mut hang, mut hung) = (0, 0, 0);
    for name in HARD {
        for first in [Faction::UsForces, Faction::British] {
            let map = ScenarioMap::load_from_vfs(&vfs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
            show(&mut app, full_bases(map, first));
            let things = drawn(&mut app);
            let banks = banks(&mut app);
            let sim = &app.world().resource::<crate::SimResource>().world;
            let bare = |p: Vec3| sim.height_at(p.x, p.z);
            let ground = |p: Vec3| banks.get(&[cell(p.x), cell(p.z)]).map_or(bare(p), |y| y.max(bare(p)));
            for player in &sim.players {
                let its = |art: UnitArtKind| things.iter().filter(|t| t.owner == player.id && t.art == art).count();
                let (once, walls): (&[UnitArtKind], usize) = match player.faction {
                    Faction::UsForces => (&BASES[..5], 6),
                    _ => (&BASES[7..12], 0),
                };
                for &art in once {
                    assert_eq!(its(art), 1, "{name}: {art:?} of player {}", player.id);
                }
                assert!(its(UnitArtKind::UsfBaseSandbagWall) >= walls, "{name}: the ring of player {}", player.id);
                let guns = if player.faction == Faction::British { 2 } else { 0 };
                assert_eq!(its(UnitArtKind::British25Pounder), guns, "{name}: the guns of player {}", player.id);
            }
            for (i, a) in things.iter().enumerate() {
                let its = shapes.of(&app, a);
                for b in &things[..i] {
                    if a.at.translation.xz().distance(b.at.translation.xz()) > 26.0 {
                        continue;
                    }
                    let (n, at) = shared((&a.at, &its), (&b.at, &shapes.of(&app, b)));
                    assert!(n <= 30, "{name}: {:?} and {:?} of player {} share {n} cells at {at}", a.art, b.art, a.owner);
                }
                if a.art == UnitArtKind::British25Pounder {
                    // It stands on the floor of the pit it is in.
                    let posts = things.iter().filter(|t| {
                        matches!(t.art, UnitArtKind::BritishBuilding1 | UnitArtKind::BritishBuilding2)
                    });
                    let away = |t: &&Thing| t.at.translation.distance_squared(a.at.translation);
                    let post = posts.min_by(|a, b| away(a).total_cmp(&away(b))).expect("a post");
                    let foot = its.lowest.values().copied().fold(f32::MAX, f32::min);
                    let foot = back(&post.at, carry(&a.at, Vec3::Y * foot)).y;
                    assert!((-0.1..0.12).contains(&foot), "{name}: a gun in {:?} stands at {foot}", post.art);
                    continue;
                }
                let how = seat(&a.at, &its, &ground);
                let covered = how.drowned * its.boards.len() as f32 * CELL_M * CELL_M;
                assert!(
                    how.drowned <= 0.12 || covered < 0.3,
                    "{name}: {covered:.2} m² of the floor of {:?} are covered, {:.2} of it",
                    a.art,
                    how.drowned
                );
                let Vec3 { x, z, .. } = a.at.translation;
                let ahead = a.at.rotation * Vec3::Z;
                let upright = Transform {
                    translation: Vec3::new(x, sim.height_at(x, z), z),
                    rotation: Quat::from_rotation_y(ahead.x.atan2(ahead.z)),
                    ..a.at
                };
                sites += 1;
                assert!(how.gap < 0.2, "{name}: {:?} of player {} hangs {:.2} m over the ground", a.art, a.owner, how.gap);
                hang += usize::from(how.gap > 0.1);
                hung += usize::from(seat(&upright, &its, &bare).gap > 0.2);
            }
        }
    }
    println!("{sites} sites, {hang} with a gap of 10 cm; {hung} with one of 20 cm if they stood upright");
    assert!(hang * 100 < sites && hung * 10 > sites, "{hang} of {sites} structures hang in the air, {hung} would upright");
}

/// A weapon rack is empty, an officer's post closed and a British command post a kit in the
/// yard until they are paid for, what is shot up looks it, and what is repaired is whole again.
#[test]
fn m85_a_base_shows_the_state_it_is_in() {
    use UnitArtKind as K;
    const US: [K; 5] = [K::UsfBuilding1, K::UsfBuilding2, K::UsfBuilding3, K::UsfTankDepot, K::UsfWeaponRack];
    const BRITISH: [K; 3] = [K::BritishHq, K::BritishBuilding1, K::BritishBuilding2];
    const RACKS: [K; 2] = [K::BritishWeaponRackBren, K::BritishWeaponRackPiat];
    let Some(vfs) = retail() else { return };
    let mut app = client(&vfs);
    let setup = MatchSetup { seed: 7, players: vec![(0, Faction::UsForces), (1, Faction::British)] };
    show(&mut app, SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), ArmyStatsDb::defaults(), &setup));

    /// Moves the simulation on by a tick after `change`.
    fn after(app: &mut App, change: impl FnOnce(&mut SimWorld)) {
        let sim = &mut app.world_mut().resource_mut::<crate::SimResource>().world;
        sim.tick += 1;
        change(sim);
        app.update();
        app.update();
    }
    /// Every structure drawn as `art` wears `look`, with the parts that go with it and no
    /// others.
    #[track_caller]
    fn wears(app: &mut App, art: K, look: Look) {
        let world = app.world_mut();
        let roots: Vec<(Look, Vec<Entity>)> = world
            .query::<(&Dressed, &Children)>()
            .iter(world)
            .filter(|(d, _)| d.art == art)
            .map(|(d, c)| (d.look, c.to_vec()))
            .collect();
        assert!(!roots.is_empty(), "{art:?} is not drawn");
        let mut wanted: Vec<_> = world.resource::<UnitRenderLibrary>().parts_in(art, look).iter().map(|(m, _)| m.id()).collect();
        wanted.sort_unstable();
        assert!(!wanted.is_empty());
        for (now, children) in roots {
            assert_eq!(now, look, "{art:?}");
            let mut drawn: Vec<_> = children.iter().filter_map(|c| world.get::<Mesh3d>(*c)).map(|m| m.0.id()).collect();
            drawn.sort_unstable();
            assert_eq!(drawn, wanted, "the parts of {art:?}");
        }
    }
    let look = |wear, fit| Look { wear, fit };
    let whole = look(Wear::Whole, Fit::Stock);

    // At the start.
    wears(&mut app, K::UsfBuilding1, whole);
    wears(&mut app, K::BritishHq, whole);
    for art in US[1..].iter().chain(&RACKS) {
        wears(&mut app, *art, look(Wear::Whole, Fit::Closed));
    }
    for post in &BRITISH[1..] {
        wears(&mut app, *post, look(Wear::Whole, Fit::Unbuilt));
    }
    // Everything is bought.
    after(&mut app, raise);
    for art in US.iter().chain(&BRITISH).chain(&RACKS) {
        wears(&mut app, *art, whole);
    }
    // Shot up, down to the ground and repaired.
    let health = |share: f32| {
        move |sim: &mut SimWorld| {
            for b in &mut sim.buildings {
                b.hp = b.max_hp * share;
            }
            // The racks of the US Forces have no health: nothing brings them down.
            for m in &mut sim.base_modules {
                m.hp = m.max_hp * share;
                let falls = share <= 0.0 && m.max_hp > 0.0;
                m.state = if falls { BaseModuleState::Wrecked } else { BaseModuleState::Built };
            }
        }
    };
    for (share, wear) in [(0.9, Wear::Whole), (0.5, Wear::Worn), (0.2, Wear::Battered), (0.0, Wear::Wrecked), (1.0, Wear::Whole)] {
        after(&mut app, health(share));
        for art in US[..4].iter().chain(&BRITISH) {
            wears(&mut app, *art, look(wear, Fit::Stock));
        }
        wears(&mut app, K::UsfWeaponRack, whole);
        let lib = app.world().resource::<UnitRenderLibrary>();
        let ids = |wear| lib.parts_in(K::UsfBuilding1, look(wear, Fit::Stock)).iter().map(|(m, _)| m.id()).collect::<Vec<_>>();
        assert!(wear == Wear::Whole || ids(wear) != ids(Wear::Whole), "{wear:?} is told from the whole one");
    }
}

/// How the structures would sit on their ground if they leaned with it, up to so many
/// degrees.
#[test]
#[ignore = "printer"]
fn m85_print_seats() {
    const LEANS: [f32; 5] = [0.0, 4.0, 8.0, 12.0, 20.0];
    let Some(vfs) = retail() else { return };
    let mut app = client(&vfs);
    let mut shapes = Shapes::default();
    let mut all: HashMap<String, Vec<[(Seat, f32); LEANS.len()]>> = HashMap::new();
    for (name, _) in poz2_map::RETAIL_AUTOMATCH_LINEUP {
        for first in [Faction::UsForces, Faction::British] {
            let map = ScenarioMap::load_from_vfs(&vfs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
            show(&mut app, full_bases(map, first));
            for thing in drawn(&mut app) {
                let shape = shapes.of(&app, &thing);
                let sim = &app.world().resource::<crate::SimResource>().world;
                let ground = |p: Vec3| sim.height_at(p.x, p.z);
                let Some(sole) = app.world().resource::<UnitRenderLibrary>().soles.get(&thing.art) else { continue };
                // As it would stand upright.
                let ahead = thing.at.rotation * Vec3::Z;
                let flat = Transform { rotation: Quat::from_rotation_y(ahead.x.atan2(ahead.z)), ..thing.at };
                let how = LEANS.map(|d| {
                    let at = sole.seat(flat, Vec3::ZERO, d.to_radians(), |x, z| sim.height_at(x, z));
                    (seat(&at, &shape, &ground), (at.rotation * Vec3::Y).angle_between(Vec3::Y).to_degrees())
                });
                all.entry(format!("{:?}", thing.art)).or_default().push(how);
            }
        }
    }
    let mut all: Vec<_> = all.into_iter().collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    for (art, sites) in all {
        println!("{art}: {} sites", sites.len());
        for (i, lean) in LEANS.into_iter().enumerate() {
            let share = |f: &dyn Fn(&Seat) -> bool| sites.iter().filter(|s| f(&s[i].0)).count() as f32 / sites.len() as f32 * 100.0;
            let mut leans: Vec<f32> = sites.iter().map(|s| s[i].1).collect();
            leans.sort_by(f32::total_cmp);
            let of = |q: f32| leans[((leans.len() - 1) as f32 * q) as usize];
            println!(
                "    {lean:4} deg: a tenth of the rim hangs at {:4.1} %, gaps over 10 cm at {:4.1} %, 20 cm at {:4.1} %, 40 cm at {:4.1} %; a tenth drowned at {:4.1} %; leans {:.1} {:.1} {:.1}",
                share(&|s| s.hangs > 0.1), share(&|s| s.gap > 0.1), share(&|s| s.gap > 0.2), share(&|s| s.gap > 0.4),
                share(&|s| s.drowned > 0.1), of(0.5), of(0.9), of(1.0),
            );
        }
    }
}

/// Level faces of every structure close to the height of the ground, by their height.
#[test]
#[ignore = "printer"]
fn m85_print_floors() {
    let Some(vfs) = retail() else { return };
    for (kind, path) in crate::units::PreloadedUnitArt::retail_targets() {
        if !path.contains("/structures/") || !kind.anchors_to_ground() {
            continue;
        }
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<SkinnedMeshInverseBindposes>>();
        let (lib, _) = upload(&mut world, &vfs, &[kind]);
        let meshes = world.resource::<Assets<Mesh>>();
        let mut bins = [0.0f32; 14];
        // The highest level face over each cell, and how much of the ground lies under one
        // that is lower than the ground.
        let mut tops: HashMap<[i16; 2], f32> = HashMap::new();
        for (mesh, _) in &lib.parts[&kind] {
            let mesh = meshes.get(mesh).unwrap();
            let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
            let indices: Vec<usize> = mesh.indices().unwrap().iter().collect();
            for t in indices.as_chunks::<3>().0 {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| Vec3::from(points[i]));
                let n = (b - a).cross(c - a);
                let y = (a.y + b.y + c.y) / 3.0;
                let i = ((y + 0.04) / 0.01).floor();
                if n.normalize_or_zero().y.abs() > 0.97 && (0.0..14.0).contains(&i) {
                    bins[i as usize] += n.length() * 0.5;
                }
                if y < 1.0 {
                    let steps = (a.distance(b).max(b.distance(c)).max(c.distance(a)) / 0.05).ceil().max(1.0) as usize;
                    let up = n.normalize_or_zero().y.abs() > 0.8;
                    for i in 0..=steps {
                        for j in 0..=steps - i {
                            let p = a + (b - a) * (i as f32 / steps as f32) + (c - a) * (j as f32 / steps as f32);
                            let top = tops.entry([cell(p.x), cell(p.z)]).or_insert(-9.0);
                            *top = top.max(if up || p.y > 0.1 { p.y } else { -9.0 });
                        }
                    }
                }
            }
        }
        let say: Vec<String> = bins.iter().enumerate().filter(|(_, m2)| **m2 > 0.05).map(|(i, m2)| format!("{}: {m2:.2}", i as i32 - 4)).collect();
        println!("{kind:?}: level faces (m²) by height (cm): {}", say.join(", "));
        let below = |lo: f32, hi: f32| tops.values().filter(|y| (lo..hi).contains(*y)).count() as f32 * CELL_M * CELL_M;
        println!(
            "    the highest thing over the ground (m²): under -50 cm {:.1}, -50..-20 {:.1}, -20..-10 {:.1}, -10..-5 {:.1}, -5..-2 {:.1}, -2..0 {:.1}, 0..2 {:.1}, 2..5 {:.1}, 5..100 {:.1}",
            below(-8.9, -0.5), below(-0.5, -0.2), below(-0.2, -0.1), below(-0.1, -0.05), below(-0.05, -0.02),
            below(-0.02, 0.0), below(0.0, 0.02), below(0.02, 0.05), below(0.05, 1.0),
        );
        let parts: Vec<Handle<Mesh>> = lib.parts[&kind].iter().map(|(m, _)| m.clone()).collect();
        let shape = Shape::new(meshes, &lib, &parts);
        let at = lib.soles.get(&kind).map(|s| s.seat(Transform::IDENTITY, Vec3::ZERO, crate::footing::may_lean(kind), |_, _| 0.0));
        let at = at.unwrap_or_default();
        let how = seat(&at, &shape, &|_| 0.0);
        println!(
            "    on level ground it stands {:.2} m higher; {:.2} of its rim hangs, by {:.2} m; {:.2} of its floor of {:.1} m² is covered",
            at.translation.y, how.hangs, how.gap, how.drowned, shape.boards.len() as f32 * CELL_M * CELL_M,
        );
    }
}

/// What meets what, and how the structures sit on their ground, on every ranked map.
/// `POZ2_M85_MAP` narrows it down.
#[test]
#[ignore = "printer"]
fn m85_print_bases() {
    let Some(vfs) = retail() else { return };
    let only = std::env::var("POZ2_M85_MAP").unwrap_or_default();
    let mut app = client(&vfs);
    let mut shapes = Shapes::default();
    let mut met: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    let mut seated: HashMap<String, Vec<(Seat, String)>> = HashMap::new();
    for (name, _) in poz2_map::RETAIL_AUTOMATCH_LINEUP {
        if !name.contains(&only) {
            continue;
        }
        for first in [Faction::UsForces, Faction::British] {
            let map = ScenarioMap::load_from_vfs(&vfs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
            show(&mut app, full_bases(map, first));
            let things = drawn(&mut app);
            for (i, a) in things.iter().enumerate() {
                let its = shapes.of(&app, a);
                for b in &things[..i] {
                    if a.at.translation.xz().distance(b.at.translation.xz()) > 26.0 {
                        continue;
                    }
                    let theirs = shapes.of(&app, b);
                    let (n, middle) = shared((&a.at, &its), (&b.at, &theirs));
                    if n > 0 {
                        let mut names = [format!("{:?}", a.art), format!("{:?}", b.art)];
                        names.sort();
                        let here = back(&a.at, middle);
                        met.entry(names.join(" x "))
                            .or_default()
                            .push((n, format!("{name} {} at {here:.1} of {:?}", a.owner, a.art)));
                    }
                }
                let sim = &app.world().resource::<crate::SimResource>().world;
                let ground = |p: Vec3| sim.height_at(p.x, p.z);
                let how = seat(&a.at, &its, &ground);
                seated.entry(format!("{:?}", a.art)).or_default().push((how, format!("{name} {}", a.owner)));
            }
        }
    }
    let mut met: Vec<_> = met.into_iter().collect();
    met.sort_by_key(|(_, all)| std::cmp::Reverse(all.iter().map(|a| a.0).max()));
    for (names, mut all) in met {
        all.sort_by_key(|a| std::cmp::Reverse(a.0));
        println!("{names}: {} times", all.len());
        for (n, place) in all.iter().take(4) {
            println!("    {n} cells: {place}");
        }
    }
    let mut seated: Vec<_> = seated.into_iter().collect();
    seated.sort_by(|a, b| a.0.cmp(&b.0));
    for (art, mut all) in seated {
        let n = all.len();
        let share = |f: &dyn Fn(&Seat) -> bool| all.iter().filter(|a| f(&a.0)).count() as f32 / n as f32 * 100.0;
        println!(
            "{art}: {n} times; a tenth of its rim hangs at {:.0} %, by more than 10 cm at {:.0} %, 20 cm at {:.0} %; a tenth of its floor is under ground at {:.0} %, a third at {:.0} %",
            share(&|s| s.hangs > 0.1),
            share(&|s| s.gap > 0.1),
            share(&|s| s.gap > 0.2),
            share(&|s| s.drowned > 0.1),
            share(&|s| s.drowned > 0.33),
        );
        all.sort_by(|a, b| b.0.hangs.total_cmp(&a.0.hangs));
        for (s, place) in all.iter().take(3) {
            println!("    hangs {:.2} up to {:.2} m: {place}", s.hangs, s.gap);
        }
        all.sort_by(|a, b| b.0.drowned.total_cmp(&a.0.drowned));
        for (s, place) in all.iter().take(3) {
            println!("    drowned {:.2}: {place}", s.drowned);
        }
    }
}
