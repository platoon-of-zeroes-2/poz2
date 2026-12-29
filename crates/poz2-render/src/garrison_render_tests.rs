//! Live-archive checks of garrisoned soldiers against the drawn
//! house meshes (BUG-240a) and of the burning-building fire (BUG-240b).

use bevy::prelude::*;
use poz2_art::RgmModel;
use poz2_map::ScenarioMap;
use poz2_sim::{ArmyStatsDb, Faction, MatchSetup, SimWorld};

use crate::props::{self, PreloadedMapProps, PropBounds, ray_hit};

pub(crate) fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

/// The three maps JD saw soldiers in the yard on.
const M66_MAPS: [(&str, &str); 3] = [
    ("langres", "(2-4)_langres/langres"),
    ("minsk_pocket", "4p_minsk_pocket_frontline"),
    ("redball_express", "8p_redball_express/8p_redball_express"),
];

/// One live map: the sim world with its retail houses and the drawn props.
pub(crate) struct LiveMap {
    pub(crate) world: SimWorld,
    pub(crate) map: ScenarioMap,
    pub(crate) props: PreloadedMapProps,
}

pub(crate) fn load_live_map(vfs: &poz2_vfs::Vfs, db: &ArmyStatsDb, query: &str) -> LiveMap {
    let map = ScenarioMap::load_from_vfs(vfs, query).unwrap_or_else(|e| panic!("{query}: {e:?}"));
    let setup = MatchSetup { seed: 6666, players: vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)] };
    let mut world = SimWorld::from_map_with_setup(map.clone(), db.clone(), &setup);
    world.enrich_world_buildings_from_vfs(vfs);
    let props = PreloadedMapProps::load_for_map(vfs, &map.placed_entities);
    LiveMap { world, map, props }
}

/// World-space triangles of `model` drawn with `bounds`.
pub(crate) fn world_triangles(model: &RgmModel, bounds: &PropBounds) -> Vec<[Vec3; 3]> {
    let m = bounds.transform.compute_matrix();
    let mut out = Vec::new();
    for sub in &model.submeshes {
        for t in sub.indices.as_chunks::<3>().0 {
            let v = |i: u32| m.transform_point3(Vec3::from_array(sub.positions[i as usize]));
            out.push([v(t[0]), v(t[1]), v(t[2])]);
        }
    }
    out
}

/// BUG-240a: on Langres, Minsk Pocket and Red Ball Express every garrisoned soldier
/// stands inside his house's real walls (measured from the drawn `.rgm`, not its eaves),
/// inside the sim footprint, at a standing man's chest height above the window's floor,
/// and only his weapon reaches out past the wall face. Every slot of a walled house is
/// enclosed by the mesh: walls on both sides along the wall and behind him.
#[test]
fn m66_garrisoned_soldiers_stand_inside_the_real_house_meshes() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skip m66 garrison audit: CoH2 install missing");
        return;
    };
    let db = ArmyStatsDb::load_from_vfs(&vfs);
    for (name, query) in M66_MAPS {
        let live = load_live_map(&vfs, &db, query);
        let (mut houses, mut slots, mut enclosed, mut walled_slots) = (0, 0, 0, 0);
        let mut fails = Vec::new();
        for b in live.world.world_buildings.iter().filter(|b| !b.destroyed && b.num_squad_slots > 0) {
            let inst = live
                .map
                .placed_entities
                .iter()
                .find(|p| p.id == b.entity_id)
                .unwrap_or_else(|| panic!("{name}: house {} has a placed prop", b.id));
            let model = live
                .props
                .models
                .get(&inst.ebp_name)
                .unwrap_or_else(|| panic!("{name}: {} is drawn", inst.ebp_name));
            houses += 1;
            let (lo, hi) = props::model_aabb(model);
            let full = props::placed_prop_bounds(inst, lo, hi).expect("finite placement");
            let (wlo, whi) = props::house_wall_bounds(model, lo, hi);
            let walled = (wlo, whi) != (lo, hi);
            let bounds = PropBounds {
                min: wlo,
                max: whi,
                walled,
                shell: Some(props::HouseShell::new(std::sync::Arc::new(props::model_triangles(model)))),
                ..full
            };
            let (x0, x1, z0, z1, _) = bounds.metric_box();
            let tris = world_triangles(model, &bounds);
            let ground = bounds.transform.translation.y;
            let reach = (x1 - x0).hypot(z1 - z0);
            for w in b.window_slots() {
                slots += 1;
                let wall = crate::garrison_wall_window(b, w, Some(&bounds));
                let label = format!("{name} house {} {} window {}", b.id, inst.ebp_name, w.slot);
                for lean in [0.0, 1.0] {
                    let root = crate::garrison_figure_pose(&wall, ground, lean, 0.0, 0.0).translation;
                    let (lx, lz) = bounds.world_to_metric(root.x, root.z);
                    assert!(
                        lx > x0 && lx < x1 && lz > z0 && lz < z1,
                        "{label}: soldier (lean {lean}) at ({lx:.2},{lz:.2}) outside the walls {x0:.2}..{x1:.2} x {z0:.2}..{z1:.2}"
                    );
                    // A frame without walls keeps its men on the sim's own platform.
                    if !walled {
                        assert!(b.footprint_contains(root.x, root.z, 0.25), "{label}: soldier off the platform");
                    }
                }
                let chest = crate::garrison_window_chest(&wall, ground);
                let above = chest.y - ground;
                assert!((above - wall.y_offset - crate::units::GARRISON_SOLDIER_CHEST_M).abs() < 1.0e-4, "{label}");
                if wall.y_offset < -0.05 {
                    // A dug-in slot stands on its own floor (the check above).
                    assert!(w.authored, "{label}: a guessed window below the ground");
                } else if wall.y_offset < 0.4 {
                    assert!((1.25..=1.75).contains(&above), "{label}: ground-floor chest {above:.2} m");
                } else if wall.y_offset < 1.2 {
                    // A raised floor (a warehouse's loading deck): still a man's chest above it.
                    assert!((1.6..=2.5).contains(&above), "{label}: raised-floor chest {above:.2} m");
                } else if (2.5..3.4).contains(&wall.y_offset) {
                    assert!((3.8..=4.8).contains(&above), "{label}: upper-floor chest {above:.2} m");
                }
                if !walled {
                    continue;
                }
                // Only the weapon pokes out: the muzzle is past the wall in front of him, the
                // wall of his own floor and wing (BUG-300), not the house's outer box.
                let muzzle = crate::garrison_figure_muzzle(&wall, ground, 0.0);
                let (nx, nz) = wall.normal();
                let barrel = (muzzle - chest).dot(Vec3::new(nx, 0.0, nz));
                let face = ray_hit(&tris, chest, Vec3::new(nx, 0.0, nz), 1.2);
                assert!(face.is_none_or(|d| barrel > d), "{label}: the barrel stays inside: {barrel:.2} of {face:?}");
                walled_slots += 1;
                let (nx, nz) = wall.normal();
                let n = Vec3::new(nx, 0.0, nz);
                let t = Vec3::new(-nz, 0.0, nx);
                let behind = ray_hit(&tris, chest, -n, reach).is_some();
                let sides = ray_hit(&tris, chest, t, reach).is_some() && ray_hit(&tris, chest, -t, reach).is_some();
                // The archive's own slots also stand beside open doorways, stairwells and
                // missing walls (a wooden bunker's entrance): one wall at his back or side.
                let shut_in = if w.authored {
                    behind || ray_hit(&tris, chest, t, reach).is_some() || ray_hit(&tris, chest, -t, reach).is_some()
                } else {
                    behind && sides
                };
                // In front: the wall within a pace, or the window opening he looks out of.
                let ahead = ray_hit(&tris, chest, n, 6.0);
                let front = ahead.is_none_or(|d| d <= 0.8);
                if shut_in && front {
                    enclosed += 1;
                } else {
                    fails.push(format!("{label}: behind {behind} sides {sides} front {front} {ahead:?}"));
                }
            }
        }
        eprintln!("{name}: {houses} houses, {slots} window slots, {enclosed}/{walled_slots} enclosed by the mesh");
        for f in &fails {
            eprintln!("  {f}");
        }
        assert!(houses >= 5, "{name}: garrisonable houses found");
        assert!(
            enclosed as f32 >= 0.95 * walled_slots as f32,
            "{name}: {} of {walled_slots} slots are not enclosed by the house mesh",
            fails.len()
        );
    }
}

/// BUG-240a: a garrisoned squad's on-foot bodies are hidden and wait at the house centre;
/// a squad on foot keeps them.
#[test]
fn m66_garrisoned_bodies_are_hidden_inside_the_house() {
    let mut w = SimWorld::from_map_with_setup(
        crate::fog::tests::flat_map(),
        ArmyStatsDb::defaults(),
        &MatchSetup { seed: 1, players: vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)] },
    );
    let id = w.spawn_squad(0, poz2_sim::SquadRole::LineInfantry).expect("squad");
    let centre = Vec2::new(12.0, -4.0);
    {
        let sq = w.squads.get_mut(&id).unwrap();
        assert!(crate::garrison_body_shown(true, sq));
        assert!(!crate::garrison_body_shown(false, sq), "dead soldiers never show");
        assert_eq!(crate::garrisoned_body_spot(sq, centre), None);
        sq.garrisoned_in = Some(3);
    }
    let sq = &w.squads[&id];
    assert!(!crate::garrison_body_shown(true, sq), "the window figures draw a garrison");
    assert_eq!(crate::garrisoned_body_spot(sq, centre), Some(centre), "no formation spread into the yard");
}

/// BUG-240a: a slot beyond the sim footprint (an open watchtower whose drawn box is its
/// whole frame) is pulled onto the platform; one inside is left alone.
#[test]
fn m66_window_slots_stay_inside_the_sim_footprint() {
    let b = poz2_sim::WorldBuilding {
        id: 1,
        x: 10.0,
        z: 20.0,
        half_w: 1.25,
        half_d: 1.35,
        footprint_yaw: 0.4,
        radius: 2.0,
        ..Default::default()
    };
    let inside = (10.3, 20.2);
    assert_eq!(crate::clamp_into_footprint(&b, inside.0, inside.1, 0.2), inside);
    let (x, z) = crate::clamp_into_footprint(&b, 13.5, 20.0, 0.2);
    assert!(b.footprint_contains(x, z, 0.0) && !b.footprint_contains(x, z, -0.25), "({x}, {z})");
}

use crate::battle_fx::{
    BuildingFireFxAssets, BuildingFireSheet, BuildingFireSprite, building_fire_recipe, decode_building_fire_sheet,
    spawn_building_fire_beat, step_building_fire_sprite,
};

/// BUG-240b: every building-fire layer draws a retail `fx/textures` sheet: the
/// `fireball_hires` fire core, the `flame_anim` tongues and the `smoke_anim_dark` column
/// are flipbooks played over each sprite's life, the embers retail ember variants.
#[test]
fn m66_building_fire_uses_the_retail_flipbook_sheets() {
    let Some(vfs) = live_vfs() else {
        eprintln!("skip m66 fire sheets: CoH2 install missing");
        return;
    };
    for sheet in BuildingFireSheet::ALL {
        let dec = decode_building_fire_sheet(Some(&vfs), sheet);
        let src = dec.source.unwrap_or_else(|| panic!("{sheet:?} draws a retail sheet"));
        assert_eq!(src, sheet.retail_candidates()[0], "{sheet:?}: the preferred retail sheet loads");
        eprintln!("{sheet:?}: {src} {:?}", dec.layout);
        match sheet {
            BuildingFireSheet::Embers => assert!(dec.layout.frames() >= 2, "ember variants"),
            _ => assert!(dec.layout.is_flipbook(), "{sheet:?} is an animated flipbook: {:?}", dec.layout),
        }
    }
    assert_eq!(
        BuildingFireSheet::Fireball.retail_candidates()[0],
        "data/art/fx/textures/fire/fireball_hires.rgt"
    );
    assert!(!BuildingFireSheet::Smoke.additive() && BuildingFireSheet::Flame.additive());
}

/// BUG-240b: the fire scales with the building: a shed burns small, a house bigger and a
/// warehouse biggest, in flame height, fireballs, embers and smoke column.
#[test]
fn m66_building_fire_scales_with_the_building() {
    let shed = building_fire_recipe(5.0, 1.0);
    let house = building_fire_recipe(10.0, 1.0);
    let warehouse = building_fire_recipe(16.0, 1.0);
    for (small, big) in [(shed, house), (house, warehouse)] {
        assert!(big.scale > small.scale);
        assert!(big.flame_m > small.flame_m);
        assert!(big.fireball_m > small.fireball_m);
        assert!(big.embers > small.embers);
        assert!(big.smoke_start_m > small.smoke_start_m && big.smoke_end_m > small.smoke_end_m);
    }
    assert!((house.scale - 1.0).abs() < 1e-6, "a 10 m house is the reference");
    assert!(warehouse.fireballs >= house.fireballs && house.fireballs >= 1);
    // A young fire is smaller than a raging one.
    let young = building_fire_recipe(10.0, 0.3);
    assert!(young.flame_m < house.flame_m && young.fireballs == 0 && young.embers < house.embers);
    // The smoke column dwarfs the fire and towers over the roof.
    assert!(house.smoke_end_m > 2.0 * house.fireball_m);
    assert!(house.smoke_rise_mps * house.smoke_life > 15.0);
}

/// BUG-240b: one beat spawns retail-sheet sprites of every layer sized to the building,
/// and a flame plays through its flipbook frames as it burns out.
#[test]
fn m66_a_fire_beat_spawns_layered_sprites_sized_to_the_building() {
    use bevy::ecs::world::CommandQueue;

    let mut meshes = Assets::<Mesh>::default();
    let mut materials = Assets::<StandardMaterial>::default();
    let mut images = Assets::<Image>::default();
    let vfs = live_vfs();
    let fx = BuildingFireFxAssets::build(vfs.as_ref(), &mut meshes, &mut materials, &mut images);
    let vents = [
        crate::HouseVent { pos: Vec3::new(4.0, 1.8, 0.0), out: Vec3::X, kind: crate::VentKind::Window },
        crate::HouseVent { pos: Vec3::new(0.0, 1.8, 6.0), out: Vec3::Z, kind: crate::VentKind::Window },
    ];
    let beat = |footprint: f32| -> Vec<BuildingFireSprite> {
        let mut world = World::new();
        let mut queue = CommandQueue::default();
        let recipe = building_fire_recipe(footprint, 1.0);
        let mut n = 0u32;
        let mut rand = || {
            n += 1;
            (n as f32 * 0.618_034).fract()
        };
        let spawned = {
            let mut commands = Commands::new(&mut queue, &world);
            spawn_building_fire_beat(
                &mut commands,
                &fx,
                &recipe,
                &vents,
                Vec3::new(0.0, 5.0, 0.0),
                Vec2::splat(footprint * 0.5),
                Vec3::new(0.4, 0.0, 0.1),
                true,
                &mut rand,
            )
        };
        queue.apply(&mut world);
        let sprites: Vec<BuildingFireSprite> = world.query::<&BuildingFireSprite>().iter(&world).cloned().collect();
        assert_eq!(sprites.len(), spawned);
        sprites
    };
    let house = beat(10.0);
    let big = beat(18.0);
    for sheet in BuildingFireSheet::ALL {
        assert!(house.iter().any(|s| s.sheet == sheet), "a beat draws {sheet:?}");
    }
    let max_size = |v: &[BuildingFireSprite], sheet| {
        v.iter().filter(|s| s.sheet == sheet).map(|s| s.start_size.max_element()).fold(0.0f32, f32::max)
    };
    for sheet in [BuildingFireSheet::Fireball, BuildingFireSheet::Smoke] {
        assert!(max_size(&big, sheet) > max_size(&house, sheet), "{sheet:?} grows with the building");
    }
    let embers = |v: &[BuildingFireSprite]| v.iter().filter(|s| s.sheet == BuildingFireSheet::Embers).count();
    assert!(embers(&big) > embers(&house));
    // Smoke rises and thickens; embers rise; a flame burns out on its last frames.
    let mut smoke = house.iter().find(|s| s.sheet == BuildingFireSheet::Smoke).unwrap().clone();
    let mut p = Vec3::ZERO;
    let (_, s0, _) = step_building_fire_sprite(&mut smoke, &mut p, 0.1);
    let (_, s1, _) = step_building_fire_sprite(&mut smoke, &mut p, 2.0);
    assert!(p.y > 3.0 && s1.x > s0.x, "the column climbs and spreads: {p} {s0} {s1}");
    let layout = crate::units::FxSheetLayout::grid(4, 8);
    let mut flame = house.iter().find(|s| s.sheet == BuildingFireSheet::Flame).unwrap().clone();
    let mut p = Vec3::ZERO;
    let mut frames = Vec::new();
    while step_building_fire_sprite(&mut flame, &mut p, 0.05).0 {
        frames.push(layout.flipbook_frame(flame.age / flame.life));
    }
    assert!(frames.windows(2).all(|w| w[1] >= w[0]) && *frames.last().unwrap() >= 28, "plays to the end: {frames:?}");
}
