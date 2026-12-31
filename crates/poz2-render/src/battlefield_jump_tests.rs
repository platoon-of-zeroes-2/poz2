use std::collections::BTreeSet;
use std::time::Duration;

use bevy::time::TimeUpdateStrategy;
use poz2_map::PlacedEntity;
use poz2_sim::indirect::craters::heavy_crater_size;
use poz2_sim::{SquadRole, TankWreck, WorldBuilding};

use super::*;
use crate::m21_render_clarity_tests::sim_with;

const FENCE: u32 = 501;
const TREE: u32 = 502;
const WALL: u32 = 503;
const HOUSE: u32 = 504;
const SHOP: u32 = 505;
const PROPS: [u32; 5] = [FENCE, TREE, WALL, HOUSE, SHOP];
const LATER: u64 = 200;

/// What stands and lies on the field, by kind and id. A `Vec`, so that nothing counts once that
/// is there twice.
#[derive(Debug, Default, PartialEq)]
struct Field {
    /// Parts of props that stand upright where they were put.
    props: Vec<u32>,
    walls: Vec<u32>,
    wrecks: Vec<u32>,
    ruins: Vec<u32>,
    bridge_ruins: Vec<u32>,
    clods: Vec<u32>,
    /// How far the ground lies below where it was, where the shell fell (cm).
    hole_cm: i32,
    /// The bridge deck is there to be seen.
    deck: bool,
    /// The shop is drawn worn.
    shop_worn: bool,
}

/// A match with a fence, a tree of two parts, a stone wall, two houses and a bridge, and the
/// same one later with all of it shot to pieces.
fn moments() -> (SimWorld, SimWorld) {
    let mut map = crate::fog::tests::flat_map();
    // A height every metre, for shells to dig in.
    let n = 257;
    map.heightfield = poz2_map::Heightfield {
        width: n,
        height: n,
        cell_size: 1.0,
        heights: vec![0.0; n * n],
        min_height: 0.0,
        max_height: 0.0,
    };
    for (id, ebp, x) in [
        (FENCE, "wood_fence_01", -30.0),
        (TREE, "elm_s_05_summer", -20.0),
        (WALL, "stone_low_rough", -10.0),
        (HOUSE, "house_01", 10.0),
        (SHOP, "house_02", 30.0),
    ] {
        map.placed_entities.push(PlacedEntity {
            id,
            ebp_name: ebp.into(),
            basis_x: [1.0, 0.0, 0.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [0.0, 0.0, 1.0],
            pos: [x, 0.0, 0.0],
        });
    }
    let mut whole = SimWorld::from_map(map, 165);
    whole.squads.clear();
    whole.world_buildings = [(HOUSE, 10.0), (SHOP, 30.0)]
        .map(|(id, x)| WorldBuilding {
            id,
            entity_id: id,
            x,
            radius: 6.0,
            hp: 1000.0,
            max_hp: 1000.0,
            half_w: 5.0,
            half_d: 5.0,
            ..Default::default()
        })
        .into();
    whole.bridges = vec![poz2_sim::MapBridge {
        id: 7,
        entity_id: 0,
        ebp: String::new(),
        x: 0.0,
        z: 60.0,
        yaw: 0.0,
        half_len: 12.0,
        half_width: 3.0,
        hp: 100.0,
        max_hp: 100.0,
        destroyed: false,
    }];
    let mut broken = whole.clone();
    broken.tick = LATER;
    broken.destroyed_props.extend([FENCE, TREE, WALL, HOUSE]);
    (broken.world_buildings[0].destroyed, broken.world_buildings[0].hp) = (true, 0.0);
    broken.world_buildings[1].hp = 200.0;
    broken.building_rubbles.push(poz2_sim::BuildingRubble {
        id: 3,
        x: 10.0,
        z: 0.0,
        yaw: 0.0,
        radius: 5.0,
        faction: None,
        is_world_building: true,
        defense_id: None,
    });
    broken.wrecks.push(TankWreck {
        id: 4,
        faction: Faction::Wehrmacht,
        role: SquadRole::LightTank,
        display_name: String::new(),
        x: 0.0,
        z: 30.0,
        yaw: 0.4,
        retail_squad: String::new(),
    });
    let (radius, depth) = heavy_crater_size(12.0);
    broken.add_crater(-40.0, 30.0, radius, depth, true).expect("open ground");
    broken.bridges[0].destroyed = true;
    (whole, broken)
}

/// The replay of that match, drawn by the systems that draw a match. A tenth of a second to the
/// frame.
fn watching() -> App {
    let (whole, broken) = moments();
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(100)))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<HouseWallMaterial>()
        .init_resource::<TerrainCraterDeform>()
        .init_resource::<SharedAssets>()
        .init_resource::<UnitRenderLibrary>()
        .init_resource::<RetailSetPieceAssets>()
        .init_resource::<M43VfxAssets>()
        .init_resource::<CombatVfxState>()
        .init_resource::<building_wear::BuildingWear>()
        .init_resource::<wreck_run_out::LastHulls>()
        .init_resource::<battle_fx::CameraShake>()
        .init_resource::<CorpseTracker>()
        .init_resource::<PlayerControlState>()
        .init_resource::<WorldJump>()
        .init_resource::<BattlePace>()
        .init_resource::<RazedProps>()
        .add_systems(PreUpdate, keep_battle_time)
        .add_systems(
            Update,
            (
                (apply_replay_seek, keep_razed_props, sync_buildings_and_destruction).chain(),
                (animate_crushing_props_and_debris, falling_trees::animate_falling_trees),
                (sync_sim_wrecks_and_craters, wall_rubble::crumble_walls).chain(),
                (dig_shell_craters_into_terrain, crater_visuals::sync_crater_visuals).chain(),
                (sync_building_rubble, sync_house_breaches, sync_bridge_visuals).chain(),
                (building_wear::note_wear, building_wear::wear_houses).chain(),
            )
                .chain(),
        )
        .add_systems(PostUpdate, clear_effects_after_jump);
    let ground = terrain::build_terrain_mesh(whole.map(), true);
    let world = app.world_mut();
    let ground = world.resource_mut::<Assets<Mesh>>().add(ground);
    world.spawn((Mesh3d(ground), TerrainSurface));
    let paint = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
    for entity in &whole.map().placed_entities {
        let at = Transform::from_translation(entity.pos.into());
        for _ in 0..if entity.id == TREE { 2 } else { 1 } {
            let prop = MapPropVisual { entity_id: entity.id };
            world.spawn((Mesh3d::default(), MeshMaterial3d(paint.clone()), at, prop));
        }
    }
    let mut lobby = LobbyState::new(Vec::new(), "x.sgb", false);
    lobby.open = false;
    world.insert_resource(lobby);
    world.insert_resource(lobby::ReplayPlaybackState { active: true, total_ticks: 2 * LATER, ..default() });
    world.insert_resource(ReplaySnapshotCache { keyframes: vec![whole.clone(), broken] });
    world.insert_resource(SimResource { paused: false, ..sim_with(whole, FogPov::ObserverAll) });
    // The ground is rewritten a few times a second.
    frames(&mut app, 5);
    app
}

fn frames(app: &mut App, n: usize) {
    for _ in 0..n {
        app.update();
    }
}

fn seek(app: &mut App, tick: u64) {
    app.world_mut().resource_mut::<lobby::ReplayPlaybackState>().seek_request = Some(tick);
    app.update();
}

fn ids<C: Component>(app: &mut App, id: impl Fn(&C) -> u32) -> Vec<u32> {
    let world = app.world_mut();
    let mut ids: Vec<u32> = world.query::<&C>().iter(world).map(id).collect();
    ids.sort_unstable();
    ids
}

fn on_the_field(app: &mut App) -> Field {
    let world = app.world_mut();
    let upright = |(p, at): (&MapPropVisual, &Transform)| {
        (at.rotation == Quat::IDENTITY && at.translation.y == 0.0).then_some(p.entity_id)
    };
    let mut props: Vec<u32> = world.query::<(&MapPropVisual, &Transform)>().iter(world).filter_map(upright).collect();
    props.sort_unstable();
    let deck = world.query::<(&BridgeDeckVisual, &Visibility)>().iter(world).all(|(_, seen)| *seen != Visibility::Hidden);
    let paints: Vec<_> = world
        .query::<(&MapPropVisual, &MeshMaterial3d<StandardMaterial>)>()
        .iter(world)
        .filter(|(p, _)| p.entity_id == SHOP)
        .map(|(_, m)| m.0.clone())
        .collect();
    let paints = paints.iter().map(|m| world.resource::<Assets<StandardMaterial>>().get(m).unwrap().base_color);
    let shop_worn = paints.into_iter().any(|c| c != Color::WHITE);
    let hole = world.resource::<TerrainCraterDeform>().crater_ground_offset(-40.0, 30.0);
    Field {
        props,
        deck,
        shop_worn,
        hole_cm: (hole * 100.0) as i32,
        walls: ids::<wall_rubble::WallRubble>(app, |w| w.id),
        wrecks: ids::<SimTankWreckVisual>(app, |w| w.wreck_id),
        ruins: ids::<BuildingRubbleVisual>(app, |r| r.rubble_id),
        bridge_ruins: ids::<BridgeRuinVisual>(app, |r| r.bridge_id).into_iter().collect::<BTreeSet<_>>().into_iter().collect(),
        clods: ids::<crater_visuals::ShellCraterVisual>(app, |c| c.crater.id),
    }
}

/// How much is in the air, tipping over or burning out.
fn passing(app: &mut App) -> usize {
    let world = app.world_mut();
    world.query_filtered::<Entity, PassingEffects>().iter(world).count()
}

fn whole_field() -> Field {
    Field { props: vec![FENCE, TREE, TREE, WALL, HOUSE, SHOP], deck: true, ..default() }
}

fn broken_field(app: &App) -> Field {
    let crater = app.world().resource::<ReplaySnapshotCache>().keyframes[1].craters[0].id;
    Field {
        props: vec![SHOP],
        walls: vec![WALL],
        wrecks: vec![4],
        ruins: vec![3],
        bridge_ruins: vec![7],
        clods: vec![crater],
        hole_cm: 0,
        deck: false,
        shop_worn: true,
    }
}

/// The field of `app`, and the depth of the hole taken out of it.
fn field_and_hole(app: &mut App) -> (Field, i32) {
    let mut field = on_the_field(app);
    let hole = std::mem::take(&mut field.hole_cm);
    (field, hole)
}

#[test]
fn a_seek_shows_the_battlefield_of_its_moment_both_ways() {
    let mut app = watching();
    assert_eq!(field_and_hole(&mut app), (whole_field(), 0));
    let broken = broken_field(&app);
    // Again and again: nothing is put down twice, nothing stays.
    for turn in 0..3 {
        seek(&mut app, LATER);
        assert_eq!(app.world().resource::<SimResource>().world.tick, LATER);
        assert_eq!(passing(&mut app), 0, "turn {turn}: it all fell long ago");
        frames(&mut app, 4);
        let (field, hole) = field_and_hole(&mut app);
        assert_eq!(field, broken, "turn {turn}, forward");
        assert!(hole < -50, "turn {turn}: a hole of {hole} cm");

        seek(&mut app, 1);
        assert_eq!(passing(&mut app), 0, "turn {turn}, back");
        frames(&mut app, 4);
        assert_eq!(field_and_hole(&mut app), (whole_field(), 0), "turn {turn}, back");
    }
}

/// Seen as it happens everything bursts and tips over; wound back in the middle of that, it
/// stands again as if nothing had been.
#[test]
fn what_is_falling_when_the_replay_is_wound_back_stands_again() {
    let mut app = watching();
    let mut broken = app.world().resource::<ReplaySnapshotCache>().keyframes[1].clone();
    broken.tick = app.world().resource::<SimResource>().world.tick + 1;
    app.world_mut().resource_mut::<SimResource>().world = broken;
    frames(&mut app, 3);
    let world = app.world_mut();
    assert_eq!(world.query::<&CrushingProp>().iter(world).count(), 1, "the fence tips over");
    assert_eq!(world.query::<&falling_trees::FallingTree>().iter(world).count(), 2, "trunk and crown");
    assert!(world.query::<&DebrisChunk>().iter(world).count() > 20);

    seek(&mut app, 0);
    assert_eq!(passing(&mut app), 0);
    frames(&mut app, 4);
    assert_eq!(field_and_hole(&mut app), (whole_field(), 0));
    for prop in PROPS {
        assert!(!app.world().resource::<RazedProps>().0.contains_key(&prop), "{prop}");
    }
}

/// A live match keeps no copies of what falls.
#[test]
fn only_a_replay_keeps_what_fell() {
    let mut app = watching();
    seek(&mut app, LATER);
    assert_eq!(app.world().resource::<RazedProps>().0.len(), 4);
    app.world_mut().resource_mut::<lobby::ReplayPlaybackState>().active = false;
    app.update();
    assert!(app.world().resource::<RazedProps>().0.is_empty());
}

fn clock(replay: Option<lobby::ReplayPlaybackState>, paused: bool, frame_ms: u64) -> (f32, f32) {
    let mut world = World::new();
    let mut time = Time::<()>::default();
    time.advance_by(Duration::from_millis(frame_ms));
    world.insert_resource(time);
    world.init_resource::<BattlePace>();
    world.insert_resource(SimResource { paused, ..sim_with(crate::m20_replay_tests::flat_world(1), FogPov::ObserverAll) });
    if let Some(replay) = replay {
        world.insert_resource(replay);
    }
    let mut tick = Schedule::default();
    tick.add_systems((keep_battle_time, |time: BattleTime, mut out: ResMut<Out>| out.0 = (time.frame_secs(0.1), time.elapsed_secs())).chain());
    #[derive(Resource, Default)]
    struct Out((f32, f32));
    world.init_resource::<Out>();
    tick.run(&mut world);
    world.resource::<Out>().0
}

#[test]
fn the_battle_runs_at_the_speed_of_the_replay_and_stops_with_it() {
    let at = |speed: f32| {
        let mut replay = lobby::ReplayPlaybackState { active: true, total_ticks: 100, ..default() };
        replay.set_speed_multiplier(speed);
        assert_eq!(replay.speed_multiplier(), speed);
        replay
    };
    let near = |(a, b): (f32, f32), secs: f32| assert!((a - secs).abs() < 1.0e-5 && (b - secs).abs() < 1.0e-5, "{a} {b} {secs}");
    for speed in [0.5, 1.0, 2.0, 4.0, 8.0] {
        near(clock(Some(at(speed)), false, 16), 0.016 * speed);
        assert_eq!(clock(Some(lobby::ReplayPlaybackState { paused: true, ..at(speed) }), false, 16), (0.0, 0.0), "paused");
        assert_eq!(clock(Some(at(speed)), true, 16).0, 0.0, "under the menu");
    }
    // Slow frames at 8x do not shake the springs apart.
    assert_eq!(clock(Some(at(8.0)), false, 100).0, LONGEST_STEP_SECS);
    // A live match: the wall clock.
    near(clock(None, false, 16), 0.016);
    near(clock(Some(lobby::ReplayPlaybackState { active: false, ..at(8.0) }), true, 16), 0.016);
}
