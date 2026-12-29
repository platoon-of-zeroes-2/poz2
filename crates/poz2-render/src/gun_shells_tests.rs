//! #132: what a gun's round looks like on its way, against the installed game's own weapons.

use super::*;
use crate::ordnance_audit::{army_of, indirect_abilities, live_game, range_world};
use crate::ordnance_flight::{RoundBody, RoundPlan};
use crate::rounds_in_flight::{ShellTracer, ShellTracerMats, colour_shell_tracers, shape_shell_tracers};
use crate::{BulletImpact, SharedAssets, TracerRound, weapon_caliber_mm};
use bevy::ecs::system::RunSystemOnce;
use poz2_sim::{SIM_DT, ShotEvent, SimWorld};

/// The heavy guns that fire over open sights, and whether each fires high explosive.
const HEAVY_GUNS: [(&str, bool); 7] = [
    ("brummbar_150mm_mp", true),
    ("brummbar_150mm_bunker_buster_mp", true),
    ("isu152_ml-20s_152mm_howitzer_gun_mp", true),
    ("sherman_m3_105mm_he_shell_mp", true),
    ("isu152_ml-20s_152mm_armor_piercing_mp", false),
    ("jagdtiger_pak_44_128mm_gun_mp", false),
    ("tiger_kwk36_88mm_mp", false),
];

#[test]
fn issue132_a_howitzer_fires_a_shell_and_a_tank_destroyer_a_dart() {
    let Some(live) = live_game() else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    let guns = GunShells::read(&live.vfs);
    for (stem, he) in HEAVY_GUNS {
        let bore = weapon_caliber_mm(stem).expect("a bore");
        let class = guns.class_of(stem, bore);
        assert_eq!(class == ShellClass::Howitzer, he, "{stem}: {class:?}");
    }
    // A gun's rocket is no shell, however it bursts, and small rounds keep their colours.
    let rockets = guns.0.iter().filter(|(stem, _)| stem.contains("rocket"));
    assert!(rockets.clone().count() > 10 && rockets.clone().all(|(_, he)| !he));
    assert_eq!(guns.class_of("t70_m1938_45mm_mp", 45.0), ShellClass::LightGun);
    // A gun nobody knows goes by its bore.
    assert_eq!(GunShells::default().class_of("", 152.0), ShellClass::Howitzer);
}

/// A shot of `stem` as the picture has it: its class, mesh, scale and children.
fn fired(guns: GunShells, stem: &str) -> (Handle<Mesh>, Handle<StandardMaterial>, Vec3, usize, SharedAssets) {
    let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 3);
    w.last_shots = vec![ShotEvent {
        from: (0.0, 0.0),
        to: (40.0, 6.0),
        is_cannon: true,
        weapon_stem: stem.into(),
        ..Default::default()
    }];
    let mut world = World::new();
    world.insert_resource(crate::m21_render_clarity_tests::sim_with(w, crate::FogPov::ObserverAll));
    let mut meshes = Assets::<Mesh>::default();
    let mut materials = Assets::<StandardMaterial>::default();
    let shared = || SharedAssets::default();
    let (blunt, steel) = (meshes.add(crate::munition_meshes::blunt_shell_mesh(0.9)), materials.add(StandardMaterial::default()));
    world.insert_resource(SharedAssets { munition_blunt_shell_mesh: blunt.clone(), mat_artillery_shell: steel.clone(), ..shared() });
    world.insert_resource(meshes);
    world.insert_resource(materials);
    world.insert_resource(guns);
    world.init_resource::<ShellTracerMats>();
    let round = TracerRound {
        from: Vec3::new(4.0, 2.0, 0.6),
        to: Vec3::new(40.0, 1.0, 6.0),
        age: 0.0,
        max_age: 0.2,
        impact: BulletImpact::None,
    };
    let shell = world
        .spawn((round, Mesh3d::default(), MeshMaterial3d::<StandardMaterial>::default(), Transform::from_scale(Vec3::ONE)))
        .id();
    world.run_system_once(colour_shell_tracers).unwrap();
    world.run_system_once(shape_shell_tracers).unwrap();
    assert!(world.get::<ShellTracer>(shell).is_some());
    let kept = SharedAssets { munition_blunt_shell_mesh: blunt, mat_artillery_shell: steel, ..shared() };
    (
        world.get::<Mesh3d>(shell).unwrap().0.clone(),
        world.get::<MeshMaterial3d<StandardMaterial>>(shell).unwrap().0.clone(),
        world.get::<Transform>(shell).unwrap().scale,
        world.get::<Children>(shell).map_or(0, |c| c.len()),
        kept,
    )
}

#[test]
fn issue132_the_shell_in_the_air_is_steel_with_a_tracer_and_the_dart_burns() {
    let book = || GunShells([("howitzer_150mm".to_string(), true), ("gun_128mm".to_string(), false)].into());
    let (mesh, mat, scale, parts, shared) = fired(book(), "howitzer_150mm");
    assert_eq!((mesh, mat), (shared.munition_blunt_shell_mesh, shared.mat_artillery_shell));
    assert!(scale.x == scale.z && scale.x > 1.3, "larger than a 105 mm shell, and in proportion: {scale}");
    assert_eq!(parts, 1, "the spot of a tracer");
    let (mesh, mat, scale, parts, shared) = fired(book(), "gun_128mm");
    assert!(mesh != shared.munition_blunt_shell_mesh && mat != shared.mat_artillery_shell);
    assert!(scale.z > scale.x && parts == 0, "a dart: {scale}");
}

#[test]
fn issue132_the_shell_is_blunt() {
    use bevy::render::mesh::VertexAttributeValues as V;
    let mesh = crate::munition_meshes::blunt_shell_mesh(1.0);
    let Some(V::Float32x3(pos)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("positions") };
    let widest = |from: f32, to: f32| {
        pos.iter().filter(|p| (from..=to).contains(&(p[2] + 0.5))).map(|p| p[0].hypot(p[1])).fold(0.0, f32::max)
    };
    let body = widest(0.0, 1.0);
    assert!((3.0..=3.6).contains(&(0.5 / body)), "stubby: {} calibres", 0.5 / body);
    assert!(widest(0.0, 0.2) > 0.7 * body, "full a fifth of the way back");
    assert!(widest(0.92, 1.0) <= body, "no fins");
}

/// Every barrage and lob of every squad is drawn as a rocket if, and only if, its retail
/// projectile is one: the Sturmtiger's is, a Brummbaer's is not.
#[test]
fn issue132_only_a_rocket_is_drawn_as_a_rocket() {
    let Some(live) = live_game() else {
        eprintln!("skip: no CoH2 install");
        return;
    };
    let (mut wrong, mut shells, mut rockets) = (Vec::new(), 0, 0);
    for (sbps, folder, a) in indirect_abilities(&live.db) {
        let (Some(army), Some(bp)) = (army_of(&folder), live.db.retail_unit_blueprint(&sbps).cloned()) else { continue };
        let mut w = range_world(&live.db, army);
        let Some(id) = w.spawn_blueprint(0, bp) else { continue };
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z, sq.vet_level) = (-30.0, -20.0, 5);
        sq.retail_squad = sbps.clone();
        sq.order = poz2_sim::OrderKind::None;
        sq.target_pos = None;
        sq.waypoints.clear();
        for _ in 0..16 {
            w.step();
        }
        let range = if a.range_max > 0.0 { a.range_max } else { 60.0 };
        let d = (range * 0.7).min(90.0).max(a.range_min + 4.0);
        let line = a.target_mode == poz2_sim::squad_kits::AbilityTargetMode::DirectionalLine;
        w.activate_squad_ability(0, id, &a.stem, (d - 30.0, -20.0), None, line.then_some((d - 18.0, -20.0)));
        for _ in 0..(25.0 / SIM_DT) as u32 {
            w.step();
            let Some((g, projectile)) = w.grenades.iter().find_map(|g| {
                Some((g, w.indirect_shell(w.shell_weapon(g.id)?)?.projectile.clone()))
            }) else {
                continue;
            };
            let Some(plan) = RoundPlan::in_world(&w, g) else { break };
            let rocket = projectile.contains("rocket");
            *(if rocket { &mut rockets } else { &mut shells }) += 1;
            if rocket != (plan.body == RoundBody::Rocket) {
                wrong.push(format!("{sbps} {}: {projectile} is drawn as {:?}", a.stem, plan.body));
            }
            break;
        }
    }
    println!("{shells} shells and bombs, {rockets} rockets");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(shells > 30 && rockets > 5, "{shells} shells, {rockets} rockets");
}
