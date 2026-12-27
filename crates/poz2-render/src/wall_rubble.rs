//! A stone or brick wall that is run over or blown up comes down as stones.
//!
//! A crushed wall was simply gone between two frames, with eleven flat boxes thrown from its
//! middle. Now its stones drop and tumble from the whole face of it, a short cloud of dust
//! rolls off, and a low line of broken stone stays where it stood ([`WallRubble`]). The burst
//! is for whoever sees the wall fall; the stones are there for whoever comes by later, after a
//! replay seek too.
use crate::ice_surface::SurfaceHeight;
use super::*;
use crate::debris_fx::{LUMPS, LumpGeometry, chance};
use crate::props::PropMeshBounds;

/// What a wall is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WallStone {
    Stone,
    Brick,
}

/// What wall blueprint `ebp` crumbles into; `None` for whatever is no wall of stone (a wooden
/// fence, sandbags, a gravestone, a whole ruin).
pub(crate) fn wall_stone(ebp: &str) -> Option<WallStone> {
    const OTHER: [&str; 31] = [
        "wood", "wooden", "log", "slat", "plank", "picket", "sandbag", "dirt", "trench", "tank", "hedge", "wire", "metal",
        "grave", "tomb", "cemetery", "debris", "pile", "stack", "pallet", "pillar", "column", "chimney", "ruined_building",
        "building", "house", "bridge", "milestone", "well", "statue", "stairs",
    ];
    let e = ebp.to_ascii_lowercase();
    // Wrought iron between brick posts is still mostly brick.
    let iron_and_brick = e.contains("wroughtiron_brick");
    if prop_crush_kind(&e) != PropCrushKind::Masonry || (!iron_and_brick && OTHER.iter().any(|k| e.contains(k))) {
        return None;
    }
    if !["wall", "stone", "brick"].iter().any(|k| e.contains(k)) {
        return None;
    }
    let brick = ["brick", "plant", "port_facility", "construction"].iter().any(|k| e.contains(k));
    Some(if brick { WallStone::Brick } else { WallStone::Stone })
}

/// One wall as it stood.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Wall {
    pub at: Vec2,
    /// Unit vector along it.
    pub along: Vec2,
    pub half_len: f32,
    pub half_depth: f32,
    /// How high it stood over the ground.
    pub height: f32,
    pub stone: WallStone,
}

/// Map prop `id` as a wall that crumbles, sized by its drawn model.
pub(crate) fn wall_of(world: &SimWorld, bounds: Option<&PropMeshBounds>, id: u32) -> Option<Wall> {
    let placed = world.map().placed_entities.iter().find(|p| p.id == id)?;
    let stone = wall_stone(&placed.ebp_name)?;
    if world.world_buildings.iter().any(|b| b.entity_id == id) {
        return None;
    }
    let ground = |at: Vec2| world.surface_at(at.x, at.y);
    let Some(b) = bounds.and_then(|b| b.by_entity.get(&id)) else {
        let along = Vec2::new(placed.basis_x[0], placed.basis_x[2]).normalize_or(Vec2::X);
        return Some(Wall { at: Vec2::new(placed.pos[0], placed.pos[2]), along, half_len: 1.5, half_depth: 0.2, height: 1.4, stone });
    };
    let half = (b.max - b.min) * 0.5 * b.transform.scale.abs();
    let at = b.transform.transform_point((b.min + b.max) * 0.5).xz();
    let top = b.transform.transform_point(Vec3::new(0.0, b.max.y, 0.0)).y;
    let (axis, half_len, half_depth) = if half.x >= half.z { (Vec3::X, half.x, half.z) } else { (Vec3::Z, half.z, half.x) };
    Some(Wall {
        at,
        along: (b.transform.rotation * axis).xz().normalize_or(Vec2::X),
        half_len: half_len.clamp(0.4, 12.0),
        half_depth: half_depth.clamp(0.1, 0.8),
        height: (top - ground(at)).clamp(0.5, 5.0),
        stone,
    })
}

impl Wall {
    /// A point `k` (-1 to 1) along the wall and `side` m off its middle line.
    fn spot(&self, k: f32, side: f32) -> Vec2 {
        self.at + self.along * self.half_len * k + self.along.perp() * side
    }
}

/// Where the stones of what is left of `wall` lie, `ground` giving the height of the earth.
pub(crate) fn rubble_stones(wall: &Wall, id: u32, ground: impl Fn(Vec2) -> f32) -> Vec<Transform> {
    let seed = id.wrapping_mul(2_654_435_761);
    let n = ((wall.half_len * 2.0 * 8.0).round() as u32).clamp(8, 72);
    (0..n)
        .map(|i| {
            let r = |k: u32| chance(seed, i * 8 + k);
            let k = ((i as f32 + r(0)) / n as f32 * 2.0 - 1.0) * 0.97;
            // Most lie on the wall's own line, some rolled off to a side.
            let off = r(1) * 2.0 - 1.0;
            let side = off * off.abs() * (wall.half_depth + 0.75);
            let near = 1.0 - (side.abs() / (wall.half_depth + 0.75)).min(1.0);
            let size = (0.13 + 0.30 * r(2) * r(2)) * (0.65 + 0.35 * near);
            let at = wall.spot(k, side);
            // Sunk by a third, the ones on the line lying on others.
            let lift = size * (0.12 + 0.12 * near * near * r(3));
            let turned = Quat::from_euler(EulerRot::YXZ, r(4) * TAU, (r(5) - 0.5) * 0.9, (r(6) - 0.5) * 0.9);
            Transform::from_xyz(at.x, ground(at) + lift, at.y)
                .with_rotation(turned)
                .with_scale(Vec3::new(size * 1.25, size * 0.8, size))
        })
        .collect()
}

/// The stones as one mesh round `origin`.
fn rubble_mesh(stones: &[Transform], origin: Vec3) -> Mesh {
    let kinds: [LumpGeometry; LUMPS] = std::array::from_fn(|k| LumpGeometry::new(907 + k as u32 * 31, true));
    let mut all = LumpGeometry::default();
    for (i, t) in stones.iter().enumerate() {
        all.join(&kinds[i % LUMPS], t.with_translation(t.translation - origin));
    }
    all.mesh()
}

/// The broken stone left of a wall.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) struct WallRubble {
    pub id: u32,
    /// How deep shell holes had cut the ground under it when it was laid.
    dug: [f32; 3],
}

/// Which walls are known to be down.
#[derive(Default)]
pub(crate) struct Fallen {
    last_tick: Option<u64>,
    /// Destroyed props looked at, those that are crumbling walls with their shape.
    down: HashMap<u32, Option<Wall>>,
}

/// Ticks between two frames beyond which the game did not run on but was sought or resynced.
const JUMP_TICKS: u64 = 40;

/// Lets walls that fell crumble, and keeps their stones lying about.
#[allow(clippy::too_many_arguments)]
pub(crate) fn crumble_walls(
    mut commands: Commands,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    mut vfx: ResMut<CombatVfxState>,
    mut meshes: ResMut<Assets<Mesh>>,
    bounds: Option<Res<PropMeshBounds>>,
    craters: Option<Res<TerrainCraterDeform>>,
    lying: Query<(Entity, &WallRubble)>,
    mut fallen: Local<Fallen>,
) {
    let world = &sim.world;
    let ran_on = fallen.last_tick.is_some_and(|t| (t..=t + JUMP_TICKS).contains(&world.tick));
    fallen.last_tick = Some(world.tick);
    if !ran_on {
        fallen.down.clear();
    }
    if world.destroyed_props.is_empty() && lying.is_empty() {
        return;
    }
    let dug = |wall: &Wall| [-0.8, 0.0, 0.8].map(|k| wall.spot(k, 0.0)).map(|p| crater_offset_at(craters.as_deref(), p.x, p.y));
    let mut there = HashSet::new();
    for (ent, rubble) in &lying {
        let wall = fallen.down.get(&rubble.id).copied().flatten();
        let moved = wall.is_some_and(|w| dug(&w).iter().zip(rubble.dug).any(|(a, b)| (a - b).abs() > 0.03));
        // Sought back to when it stood, or the ground under it was blown away.
        if moved || !world.destroyed_props.contains(&rubble.id) {
            commands.entity(ent).despawn_recursive();
        } else {
            there.insert(rubble.id);
        }
    }
    for &id in &world.destroyed_props {
        let fresh = !fallen.down.contains_key(&id);
        let Some(wall) = *fallen.down.entry(id).or_insert_with(|| wall_of(world, bounds.as_deref(), id)) else {
            continue;
        };
        if fresh && ran_on && pov_team(sim.fog_pov).is_none_or(|t| world.is_point_revealed_to_team(t, wall.at.x, wall.at.y)) {
            spawn_crumble(&mut commands, &shared, &mut vfx, world, &wall);
        }
        if there.contains(&id) {
            continue;
        }
        let ground = |p: Vec2| world.dug_surface_at(p.x, p.y, crater_offset_at(craters.as_deref(), p.x, p.y));
        let origin = Vec3::new(wall.at.x, ground(wall.at), wall.at.y);
        commands.spawn((
            Mesh3d(meshes.add(rubble_mesh(&rubble_stones(&wall, id, ground), origin))),
            MeshMaterial3d(shared.wall_stone_mat(wall.stone)),
            Transform::from_translation(origin),
            WallRubble { id, dug: dug(&wall) },
            MapScopedEntity,
        ));
    }
}

/// How many stones fly when `wall` falls.
pub(crate) fn crumble_stones(wall: &Wall) -> u32 {
    ((wall.half_len * 2.0 * 6.0 * (wall.height / 1.4).sqrt()) as u32).clamp(12, 44)
}

/// The stones of a falling wall, let go all along and up its face and pushed the way it was
/// hit, and the dust that comes off it.
fn spawn_crumble(commands: &mut Commands, shared: &SharedAssets, vfx: &mut CombatVfxState, world: &SimWorld, wall: &Wall) {
    let push = crush_impact_dir(world, wall.at.x, wall.at.y).unwrap_or(wall.along.perp());
    // Whatever hit it, a wall falls over its face, not along its length.
    let face = wall.along.perp() * if push.dot(wall.along.perp()) < 0.0 { -1.0 } else { 1.0 };
    let push = (push + face * 0.8).normalize_or(face);
    let foot = |p: Vec2| world.surface_at(p.x, p.y);
    let mat = shared.wall_stone_mat(wall.stone);
    let n = crumble_stones(wall);
    for i in 0..n {
        let mut r = || vfx.next_f32();
        let from = wall.spot((i as f32 + r()) / n as f32 * 2.0 - 1.0, (r() * 2.0 - 1.0) * wall.half_depth);
        let up = r();
        let size = 0.10 + 0.30 * r() * r();
        // The top is flung, the foot only slides; big stones go less far.
        let speed = (0.6 + 3.6 * up * r()) * (1.15 - size);
        let out = push * speed + wall.along * (r() - 0.5) * 1.6;
        commands.spawn((
            Mesh3d(shared.stone_meshes[i as usize % LUMPS].clone()),
            MeshMaterial3d(mat.clone()),
            Transform::from_xyz(from.x, foot(from) + 0.12 + up * wall.height, from.y)
                .with_rotation(Quat::from_euler(EulerRot::XYZ, r() * TAU, r() * TAU, 0.0))
                .with_scale(Vec3::new(size * 1.2, size * 0.85, size)),
            DebrisChunk {
                vel: Vec3::new(out.x, 0.4 + 2.4 * r() * up, out.y),
                spin: Vec3::new(2.0 + 5.0 * r(), 2.0 * r(), 2.0 + 4.0 * r()),
                ttl: 1.5 + 1.1 * r(),
            },
            MapScopedEntity,
        ));
    }
    let puffs = ((wall.half_len * 2.0) as usize + 3).clamp(4, 9);
    for i in 0..puffs {
        let mut r = || vfx.next_f32();
        let at = wall.spot((i as f32 + r()) / puffs as f32 * 2.0 - 1.0, 0.0);
        let out = push * (0.5 + 1.1 * r()) + wall.along * (r() - 0.5);
        let spec = PuffSpec::new(SmokeTone::Dust, 1.3 + 0.9 * r(), 0.7, 2.2 + 0.9 * r())
            .vel(Vec3::new(out.x, 0.5 + 0.8 * r(), out.y))
            .buoyancy(0.1)
            .drag(1.0)
            .fade_in(0.08)
            .opacity(0.75)
            .turbulence(0.25)
            .spin((r() - 0.5) * 0.6);
        let seed = r();
        let up = (0.2 + 0.6 * r()) * wall.height.min(2.0);
        spawn_volumetric_puff(commands, shared, Vec3::new(at.x, foot(at) + up, at.y), spec, seed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m21_render_clarity_tests::sim_with;
    use bevy::ecs::system::RunSystemOnce;
    use poz2_map::PlacedEntity;

    /// No stone of what is left stands higher than this (m): men and hulls go over it.
    const RUBBLE_TOP_M: f32 = 0.35;
    const WALL: u32 = 501;
    const FENCE: u32 = 502;

    /// Our side at the origin, a stone wall across `x` and a wooden fence beside it.
    fn walled(pov: FogPov, x: f32) -> World {
        let mut map = crate::fog::tests::flat_map();
        for (id, ebp, z) in [(WALL, "stone_low_rough", 0.0), (FENCE, "wood_fence_01", 6.0)] {
            map.placed_entities.push(PlacedEntity {
                id,
                ebp_name: ebp.into(),
                basis_x: [0.0, 0.0, 1.0],
                basis_y: [0.0, 1.0, 0.0],
                basis_z: [-1.0, 0.0, 0.0],
                pos: [x, 0.0, z],
            });
        }
        let setup = poz2_sim::MatchSetup { seed: 87, players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)] };
        let sim = SimWorld::from_map_with_setup(map, poz2_sim::ArmyStatsDb::defaults(), &setup);
        let mut ecs = World::new();
        ecs.insert_resource(sim_with(sim, pov));
        ecs.insert_resource(SharedAssets::default());
        ecs.insert_resource(CombatVfxState::default());
        ecs.insert_resource(Assets::<Mesh>::default());
        ecs.insert_resource(Time::<()>::default());
        ecs.insert_resource(UnitRenderLibrary::default());
        ecs
    }

    fn count<C: Component>(ecs: &mut World) -> usize {
        ecs.query::<&C>().iter(ecs).count()
    }

    fn step(ecs: &mut World, broken: &[u32]) {
        let world = &mut ecs.resource_mut::<SimResource>().world;
        world.tick += 1;
        world.destroyed_props.extend(broken);
    }

    #[test]
    fn m87_only_walls_of_stone_crumble() {
        for ebp in ["stone_low_rough", "ruinedwall_05", "castle_wall_02", "wall_01", "fence_wall_01", "medieval_wall_m_01"] {
            assert_eq!(wall_stone(ebp), Some(WallStone::Stone), "{ebp}");
        }
        for ebp in ["low_brick_wall_01", "wroughtiron_brick_m_01", "construction_wall_m_01"] {
            assert_eq!(wall_stone(ebp), Some(WallStone::Brick), "{ebp}");
        }
        for ebp in [
            "wood_fence_01", "sandbag_wall_01", "log_wall_01", "brick_stack_l_01", "gravestone_01", "barbed_wire_01", "dirtwall_01",
            "oak_l_01", "bush_row_04", "ruined_building_02", "stone_pillar_01", "tanktrap_wall",
        ] {
            assert_eq!(wall_stone(ebp), None, "{ebp}");
        }
    }

    /// A wall lies along the longer side of its model, however it was turned and scaled.
    #[test]
    fn m87_a_wall_is_as_long_and_as_high_as_it_was_drawn() {
        let ecs = walled(FogPov::ObserverAll, 6.0);
        let world = &ecs.resource::<SimResource>().world;
        let yaw = 0.7f32;
        let mut bounds = PropMeshBounds::default();
        bounds.by_entity.insert(WALL, props::PropBounds {
            transform: Transform::from_xyz(6.0, 0.0, 2.0).with_rotation(Quat::from_rotation_y(yaw)).with_scale(Vec3::splat(1.5)),
            min: Vec3::new(-2.0, -0.5, -0.2),
            max: Vec3::new(2.0, 1.4, 0.2),
            walled: false,
            shell: None,
        });
        let wall = wall_of(world, Some(&bounds), WALL).unwrap();
        assert!((wall.half_len - 3.0).abs() < 1.0e-4 && (wall.half_depth - 0.3).abs() < 1.0e-4 && (wall.height - 2.1).abs() < 1.0e-4);
        assert!(wall.at.distance(Vec2::new(6.0, 2.0)) < 1.0e-4);
        assert!((wall.along.dot((Quat::from_rotation_y(yaw) * Vec3::X).xz()).abs() - 1.0).abs() < 1.0e-4, "{wall:?}");
        assert!(wall_of(world, Some(&bounds), FENCE).is_none());
    }

    #[test]
    fn m87_what_is_left_is_a_low_line_of_stones_on_the_ground() {
        let wall = Wall {
            at: Vec2::new(10.0, -4.0),
            along: Vec2::new(0.6, 0.8),
            half_len: 2.1,
            half_depth: 0.4,
            height: 1.4,
            stone: WallStone::Stone,
        };
        let ground = |p: Vec2| 3.0 + p.x * 0.2 - p.y * 0.1;
        let stones = rubble_stones(&wall, 9, ground);
        assert!((20..=72).contains(&stones.len()), "{}", stones.len());
        assert_eq!(stones, rubble_stones(&wall, 9, ground), "the same on every machine and after a seek");
        assert_ne!(stones, rubble_stones(&wall, 10, ground));
        for t in &stones {
            let off = t.translation.xz() - wall.at;
            assert!(off.dot(wall.along).abs() <= wall.half_len && off.dot(wall.along.perp()).abs() < 1.3, "{off}");
            let (over, long) = (t.translation.y - ground(t.translation.xz()), t.scale.max_element());
            assert!(over + long * 0.5 < RUBBLE_TOP_M && over < long * 0.2, "in the air or in the way: {over} {long}");
        }
        // No gap a man could lie in.
        let mut ks: Vec<f32> = stones.iter().map(|t| (t.translation.xz() - wall.at).dot(wall.along)).collect();
        ks.sort_by(f32::total_cmp);
        assert!(ks.windows(2).all(|w| w[1] - w[0] < 0.5));
    }

    #[test]
    fn m87_a_wall_that_falls_bursts_once_and_leaves_its_stones() {
        let mut ecs = walled(FogPov::ObserverAll, 6.0);
        let mut frame = Schedule::default();
        frame.add_systems(crumble_walls);
        let wall = ecs.spawn((Transform::from_xyz(6.0, 0.0, 0.0), props::MapPropVisual { entity_id: WALL })).id();
        frame.run(&mut ecs);
        assert_eq!((count::<DebrisChunk>(&mut ecs), count::<WallRubble>(&mut ecs)), (0, 0));
        step(&mut ecs, &[WALL, FENCE]);
        frame.run(&mut ecs);
        let chunks = count::<DebrisChunk>(&mut ecs);
        assert!((12..=44).contains(&chunks), "{chunks} stones");
        assert!(count::<VolumetricPuff>(&mut ecs) >= 4, "dust");
        assert_eq!(count::<WallRubble>(&mut ecs), 1, "of the wall, not of the wooden fence");
        // The stones come off the whole face of it, not out of one spot.
        let from: Vec<Vec3> = ecs.query_filtered::<&Transform, With<DebrisChunk>>().iter(&ecs).map(|t| t.translation).collect();
        let span = |f: fn(&Vec3) -> f32| {
            from.iter().map(f).fold(f32::MIN, f32::max) - from.iter().map(f).fold(f32::MAX, f32::min)
        };
        assert!(span(|p| p.z) > 2.0 && span(|p| p.y) > 0.8, "{} {}", span(|p| p.z), span(|p| p.y));
        // The drawn wall goes at once, without tipping over or throwing boxes as well.
        ecs.run_system_once(sync_buildings_and_destruction).unwrap();
        assert!(ecs.get_entity(wall).is_err());
        assert_eq!((count::<CrushingProp>(&mut ecs), count::<DebrisChunk>(&mut ecs)), (0, chunks));
        for _ in 0..3 {
            step(&mut ecs, &[]);
            frame.run(&mut ecs);
            frame.run(&mut ecs);
        }
        assert_eq!((count::<DebrisChunk>(&mut ecs), count::<WallRubble>(&mut ecs)), (chunks, 1), "once");
        // Sought back to when it stood.
        let world = &mut ecs.resource_mut::<SimResource>().world;
        (world.tick, _) = (0, world.destroyed_props.clear());
        frame.run(&mut ecs);
        assert_eq!(count::<WallRubble>(&mut ecs), 0);
        // And over the moment it fell: its stones lie there, nothing bursts.
        let world = &mut ecs.resource_mut::<SimResource>().world;
        world.tick = 5000;
        world.destroyed_props.insert(WALL);
        frame.run(&mut ecs);
        assert_eq!((count::<DebrisChunk>(&mut ecs), count::<WallRubble>(&mut ecs)), (chunks, 1));
    }

    #[test]
    fn m87_a_wall_that_falls_in_the_fog_falls_unseen() {
        let mut ecs = walled(FogPov::Team0Blue, 60.0);
        assert!(!ecs.resource::<SimResource>().world.is_point_revealed_to_team(0, 60.0, 0.0));
        let mut frame = Schedule::default();
        frame.add_systems(crumble_walls);
        frame.run(&mut ecs);
        step(&mut ecs, &[WALL]);
        frame.run(&mut ecs);
        assert_eq!((count::<DebrisChunk>(&mut ecs), count::<WallRubble>(&mut ecs)), (0, 1));
    }

    #[test]
    fn m87_a_shell_hole_under_the_stones_lets_them_down() {
        let mut ecs = walled(FogPov::ObserverAll, 6.0);
        let mut frame = Schedule::default();
        frame.add_systems(crumble_walls);
        frame.run(&mut ecs);
        step(&mut ecs, &[WALL]);
        frame.run(&mut ecs);
        let y = |ecs: &mut World| ecs.query_filtered::<&Transform, With<WallRubble>>().single(ecs).translation.y;
        let before = y(&mut ecs);
        // A bowl 1 m deep about the wall.
        let grid = crate::terrain::TerrainMeshGrid { x0: -4.0, z0: -10.0, dx: 1.0, dz: 1.0, verts_x: 21, verts_z: 21 };
        let hole = |i: usize| (Vec2::new((i % 21) as f32 - 10.0, (i / 21) as f32 - 10.0).length() - 3.0).clamp(-1.0, 0.0);
        ecs.insert_resource(TerrainCraterDeform {
            crater_grid: Some(grid),
            crater_drop: (0..21 * 21).map(hole).collect(),
            ..default()
        });
        frame.run(&mut ecs);
        frame.run(&mut ecs);
        assert_eq!(count::<WallRubble>(&mut ecs), 1);
        assert!(y(&mut ecs) < before - 0.2, "{} -> {}", before, y(&mut ecs));
    }
}
