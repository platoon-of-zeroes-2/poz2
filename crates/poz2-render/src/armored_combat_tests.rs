//! Tank fights as they are drawn: what a cannon round does to armour, what a cannon's own
//! blast looks like, and how both hold up when two whole teams of tanks open fire.

use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use poz2_art::{MeshPartKind, RgmSubmesh};
use poz2_sim::{ShotEvent, SimWorld, Squad, SquadId, SquadRole, TankWreck};

use crate::armor_strike_fx::{self, ArmorFx, DeflectedSlug, HotFxAssets, HotSpark, MoltenHit};
use crate::battle_fx::ExplosionFxAssets;
use crate::graphics_presets::GraphicsQuality::{self, High, Low, Medium};
use crate::hull_plates::{HullPlates, HullSide};
use crate::ice_surface::SurfaceHeight;
use crate::terrain::SurfaceMaterialKind;
use crate::units::ExplosionFxLayer;
use crate::{
    AtRoundSlug, CombatVfxState, FogPov, GameOptions, MAX_MUZZLE_LIGHTS, MuzzleLightPool, RtsCamera, SharedAssets, SquadVisual,
    battle_fx, cannon_blast_fx, m21_render_clarity_tests, rounds_in_flight, sync_combat_vfx, tank_recoil,
};

const FRAME: f32 = 1.0 / 60.0;
const SHERMAN: &str = "m4a3_75mm_mp";
const IS2: &str = "is_2_122mm_mp";
const FLAK: &str = "sdkfz_222_20mm_mp";

fn shot(from: (f32, f32), to: (f32, f32), stem: &str, penetrated: bool) -> ShotEvent {
    ShotEvent {
        from,
        to,
        team: 0,
        is_cannon: true,
        hit: true,
        penetrated,
        is_sniper: false,
        sniper_kill: false,
        weapon_stem: stem.into(),
    }
}

/// Tanks of two teams facing each other across 30 m, `pairs` of them, 8 m apart.
fn line_up(pairs: usize) -> (SimWorld, Vec<[SquadId; 2]>) {
    let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 3);
    w.squads.clear();
    let model = [0u8, 1].map(|team| {
        let id = w.spawn_squad(team, SquadRole::LightTank).unwrap();
        w.squads.remove(&id).unwrap()
    });
    let ids = (0..pairs)
        .map(|i| {
            [0u8, 1].map(|team| {
                // Copies: a player's population would not hold a whole line of them.
                let id = 1000 + 2 * i as SquadId + SquadId::from(team);
                w.squads.insert(id, Squad { id, ..model[usize::from(team)].clone() });
                let s = w.squads.get_mut(&id).unwrap();
                (s.x, s.z) = (30.0 * f32::from(team), 8.0 * i as f32);
                s.facing_yaw = std::f32::consts::FRAC_PI_2 * if team == 0 { 1.0 } else { -1.0 };
                s.turret_yaw = s.facing_yaw;
                id
            })
        })
        .collect();
    w.tick = 5;
    (w, ids)
}

/// A battlefield with every resource the effects ask for, and the schedule that draws them.
struct Field {
    ecs: World,
    frame: Schedule,
}

impl Field {
    fn new(w: SimWorld, quality: GraphicsQuality) -> Self {
        let mut ecs = World::new();
        let (mut meshes, mut mats) = (Assets::<Mesh>::default(), Assets::<StandardMaterial>::default());
        let fx = battle_fx::m55_lane_b2_fx_tests::plain_fx(&mut meshes, &mut mats);
        ecs.insert_resource(HotFxAssets::build(&mut meshes, &mut mats));
        ecs.insert_resource(fx);
        ecs.insert_resource(meshes);
        ecs.insert_resource(mats);
        ecs.insert_resource(m21_render_clarity_tests::sim_with(w, FogPov::ObserverAll));
        ecs.insert_resource(SharedAssets::default());
        ecs.insert_resource(MuzzleLightPool::default());
        ecs.insert_resource(CombatVfxState::default());
        ecs.insert_resource(GameOptions { graphics_quality: quality, ..default() });
        ecs.insert_resource(Time::<()>::default());
        let mut frame = Schedule::default();
        frame.add_systems(
            (
                armor_strike_fx::land_armor_strikes,
                armor_strike_fx::fly_deflected_slugs,
                armor_strike_fx::fly_hot_sparks,
                armor_strike_fx::hold_molten_hits,
                battle_fx::animate_explosion_fx_sprites,
                crate::animate_volumetric_puffs,
                armor_strike_fx::cap_armor_fx,
            )
                .chain(),
        );
        Self { ecs, frame }
    }

    /// A field where the first tank has just fired at the one facing it.
    fn duel(stem: &str, penetrated: bool, quality: GraphicsQuality) -> (Self, [SquadId; 2], Entity) {
        let (mut w, ids) = line_up(1);
        w.last_shots = vec![shot((0.0, 0.0), (30.0, 0.0), stem, penetrated)];
        let mut field = Self::new(w, quality);
        let hull = field.hull(ids[0][1]);
        (field, ids[0], hull)
    }

    fn sim(&mut self) -> &mut SimWorld {
        &mut self.ecs.resource_mut::<crate::SimResource>().into_inner().world
    }

    /// The drawn hull of a squad, where the sim has it.
    fn hull(&mut self, id: SquadId) -> Entity {
        let world = self.sim();
        let s = &world.squads[&id];
        let pose = Transform::from_xyz(s.x, world.surface_at(s.x, s.z), s.z).with_rotation(Quat::from_rotation_y(s.facing_yaw));
        let visual = SquadVisual {
            squad_id: id,
            prev_speed: 0.0,
            pitch_offset: 0.0,
            pitch_vel: 0.0,
            last_cannon_tick: 0,
            rock: tank_recoil::HullRock::default(),
        };
        self.ecs.spawn((visual, pose, Visibility::default())).id()
    }

    /// Draw the whole fight: the guns' own blasts too, and every cap the game holds.
    fn with_the_guns(mut self) -> Self {
        self.frame.add_systems((
            sync_combat_vfx.before(armor_strike_fx::land_armor_strikes),
            crate::graphics_presets::cap_particles.after(armor_strike_fx::cap_armor_fx),
        ));
        self
    }

    fn step(&mut self) {
        self.ecs.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(FRAME));
        self.frame.run(&mut self.ecs);
    }

    /// Run until the round has landed.
    fn land(&mut self) {
        for _ in 0..60 {
            self.step();
            if self.ecs.query::<&ArmorFx>().iter(&self.ecs).next().is_some() {
                return;
            }
        }
    }

    fn count(&mut self, part: ArmorFx) -> usize {
        self.ecs.query::<&ArmorFx>().iter(&self.ecs).filter(|p| **p == part).count()
    }

    fn sprites(&mut self, layer: ExplosionFxLayer) -> usize {
        self.ecs.query::<&battle_fx::ExplosionFxSprite>().iter(&self.ecs).filter(|s| s.layer == layer).count()
    }

    fn sparks(&mut self) -> Vec<(HotSpark, Transform)> {
        self.ecs.query::<(&HotSpark, &Transform)>().iter(&self.ecs).map(|(s, t)| (*s, *t)).collect()
    }

    fn lights(&self) -> usize {
        self.ecs.resource::<MuzzleLightPool>().active()
    }
}

/// Every spark is a thin streak lying along the way it flies, never a dot.
fn assert_streaks(sparks: &[(HotSpark, Transform)]) {
    for (spark, tf) in sparks {
        assert!(tf.forward().dot(spark.vel.normalize()) > 0.999, "along its flight");
        let thickness = tf.scale.x * 2.0 * battle_fx::SPARK_STREAK_HALF_WIDTH;
        assert!(tf.scale.z > 2.5 * thickness, "{} m long, {thickness} m thick", tf.scale.z);
    }
}

// ---- A round that glances off -----------------------------------------------------------

#[test]
fn a_deflected_shell_flies_off_glowing_with_a_flash_and_a_fan_of_sparks() {
    let (mut field, ..) = Field::duel(SHERMAN, false, High);
    field.step();
    assert_eq!(field.count(ArmorFx::Spark), 0, "it waits for the round to get there");
    field.land();
    assert!(field.count(ArmorFx::ContactFlash) >= 1);
    assert_eq!(field.count(ArmorFx::Slug), 1);
    assert_eq!((field.count(ArmorFx::CoreFlash), field.count(ArmorFx::Burst), field.count(ArmorFx::Molten)), (0, 0, 0));
    assert_eq!(field.lights(), 1);
    let sparks = field.sparks();
    assert!((24..=40).contains(&sparks.len()), "{}", sparks.len());
    assert_streaks(&sparks);

    let (slug, pose) = {
        let mut q = field.ecs.query::<(&DeflectedSlug, &Transform)>();
        q.iter(&field.ecs).map(|(s, t)| (*s, *t)).next().unwrap()
    };
    assert!(slug.vel.y > 0.0, "up");
    assert!(slug.vel.z.abs() > 0.2 * slug.vel.length(), "and off the line of fire: {}", slug.vel);
    assert!((armor_strike_fx::SLUG_SECS.0..=armor_strike_fx::SLUG_SECS.1).contains(&slug.life));
    // The fan opens round the shell's own way out.
    let out = slug.vel.normalize();
    assert!(sparks.iter().all(|(s, _)| s.vel.normalize().dot(out) > armor_strike_fx::DEFLECTED_FAN.cos() - 0.08));

    // It arcs, leaves smoke and embers behind it, and burns out.
    let mut peak = pose.translation.y;
    let (mut smoke, mut embers) = (0, 0);
    for _ in 0..(slug.life / FRAME) as usize + 3 {
        field.step();
        smoke = smoke.max(field.count(ArmorFx::Smoke));
        embers = embers.max(field.count(ArmorFx::Spark));
        let mut q = field.ecs.query::<(&DeflectedSlug, &Transform)>();
        if let Some((now, tf)) = q.iter(&field.ecs).next() {
            peak = peak.max(tf.translation.y);
            assert!(now.vel.y < slug.vel.y, "it falls back");
        }
    }
    assert!(peak > pose.translation.y + 1.0, "seen over the hulls: {peak}");
    assert!(smoke >= 5 && embers > sparks.len(), "{smoke} puffs, {embers} sparks and embers");
    assert_eq!(field.count(ArmorFx::Slug), 0);
}

#[test]
fn a_shell_always_leaves_the_plate_up_and_to_a_side() {
    for i in 0..400u32 {
        let r = |n| crate::debris_fx::chance(i, n);
        let a = r(0) * std::f32::consts::TAU;
        let flight = Vec3::new(a.sin(), -0.05, a.cos()).normalize();
        let normal = Vec3::new(-a.sin() + r(1) - 0.5, 0.4 * r(2), -a.cos() + r(3) - 0.5).normalize();
        let out = armor_strike_fx::deflection(flight, normal, [r(4), r(5)]);
        assert!((out.length() - 1.0).abs() < 1e-3 && out.y > 0.05, "{out}");
        let aside = out.cross(flight).length();
        assert!(aside > 0.2, "not straight through: {out} from {flight}");
    }
    assert!(armor_strike_fx::deflection(Vec3::ZERO, Vec3::ZERO, [0.5, 0.5]).is_finite());
}

#[test]
fn a_spark_falls_bounces_and_cools_from_white_to_a_dark_ember() {
    let (mut field, ..) = Field::duel(IS2, true, High);
    field.land();
    let steps: Vec<usize> = (0..=20).map(|u| armor_strike_fx::spark_heat_step(u as f32 / 20.0)).collect();
    assert!(steps.windows(2).all(|p| p[0] <= p[1]));
    assert_eq!((steps[0], steps[20]), (0, armor_strike_fx::SPARK_HEAT.len() - 1));
    for pair in armor_strike_fx::SPARK_HEAT.windows(2) {
        assert!(pair[0].iter().sum::<f32>() > pair[1].iter().sum::<f32>(), "each step is cooler");
    }
    let mut shades = std::collections::HashSet::new();
    for _ in 0..90 {
        field.step();
        let sparks = field.sparks();
        assert_streaks(&sparks);
        assert!(sparks.iter().all(|(_, tf)| tf.translation.y >= 0.0), "none sinks into the ground");
        let mut q = field.ecs.query_filtered::<&MeshMaterial3d<StandardMaterial>, With<HotSpark>>();
        shades.extend(q.iter(&field.ecs).map(|m| m.id()));
    }
    assert_eq!(shades.len(), armor_strike_fx::SPARK_HEAT.len());
    assert!(field.sparks().is_empty(), "all gone");
}

// ---- A round that goes through ----------------------------------------------------------

#[test]
fn a_piercing_shell_bursts_smokes_and_leaves_a_glow_that_rides_the_hull() {
    let (mut field, _, hull) = Field::duel(SHERMAN, true, High);
    let camera = RtsCamera {
        focus: Vec3::new(30.0, 0.0, 0.0),
        distance: 50.0,
        yaw: 0.4,
        pitch: 0.9,
        bounds_half_x: 100.0,
        bounds_half_z: 100.0,
        base_elevation: 0.0,
    };
    field.ecs.spawn((GlobalTransform::from(camera.compute_transform()), camera));
    field.land();
    assert_eq!((field.count(ArmorFx::CoreFlash), field.count(ArmorFx::Molten)), (1, 1));
    assert!(field.count(ArmorFx::Burst) >= 3 && field.count(ArmorFx::Smoke) >= 3);
    assert!(field.sprites(ExplosionFxLayer::Fireball) >= 1 && field.sprites(ExplosionFxLayer::Flash) >= 1);
    assert_eq!((field.count(ArmorFx::Slug), field.count(ArmorFx::ContactFlash)), (0, 0));
    assert_eq!(field.lights(), 1);
    let sparks = field.sparks();
    assert!((20..=36).contains(&sparks.len()), "{}", sparks.len());
    assert_streaks(&sparks);

    // The tank drives off, turning and pitching; the mark stays on the same spot of it.
    let mark = |field: &mut Field| {
        let mut q = field.ecs.query::<(&MoltenHit, &Transform)>();
        q.iter(&field.ecs).map(|(m, t)| (*m, *t)).next()
    };
    let (first, _) = mark(&mut field).unwrap();
    assert_eq!(first.hull, hull);
    assert!((1.0..=1.8).contains(&first.life));
    let mut shades = Vec::new();
    for i in 0..45 {
        let mut pose = field.ecs.get_mut::<Transform>(hull).unwrap();
        pose.translation += Vec3::new(0.15, 0.01, 0.08);
        pose.rotation *= Quat::from_euler(EulerRot::YXZ, 0.03, 0.002 * (i % 3) as f32, 0.0);
        let pose = *pose;
        field.step();
        let (now, tf) = mark(&mut field).unwrap();
        assert_eq!(now.local, first.local);
        let hole = pose.transform_point(now.local);
        assert!(tf.translation.distance(hole) <= armor_strike_fx::MOLTEN_LIFT_M + 1e-3, "it never trails the hull");
        let shade = field.ecs.query_filtered::<&MeshMaterial3d<StandardMaterial>, With<MoltenHit>>().single(&field.ecs).id();
        if shades.last() != Some(&shade) {
            shades.push(shade);
        }
    }
    assert!(shades.len() >= 4, "it cools as it goes: {} shades", shades.len());

    // It hides with a hull in the fog, and goes when the hull goes.
    *field.ecs.get_mut::<Visibility>(hull).unwrap() = Visibility::Hidden;
    field.step();
    let shown = field.ecs.query_filtered::<&Visibility, With<MoltenHit>>().single(&field.ecs);
    assert_eq!(*shown, Visibility::Hidden);
    field.ecs.despawn(hull);
    field.step();
    assert!(mark(&mut field).is_none(), "nothing is left glowing in the air");
}

#[test]
fn the_strike_lies_on_the_side_of_the_hull_that_faces_the_gun() {
    let half = (1.5, 3.2);
    let sides =
        [(Vec2::NEG_Y, HullSide::Front), (Vec2::Y, HullSide::Rear), (Vec2::X, HullSide::Right), (Vec2::NEG_X, HullSide::Left)];
    for (flight, side) in sides {
        assert!(side.faces().dot(Vec3::new(flight.x, 0.0, flight.y)) < -0.99, "it faces the round");
        for i in 0..50u32 {
            let r = |n| crate::debris_fx::chance(i, n);
            let to = Vec2::new(r(0) - 0.5, r(1) - 0.5) * 6.0;
            assert_eq!(armor_strike_fx::struck_side(half, to, flight), side);
            let p = armor_strike_fx::boxed_plate(half, side, [r(2), r(3)]);
            assert!(p.normal.dot(side.faces()) > 0.8 && p.normal.y > 0.0);
            assert!(p.at.x.abs() <= half.0 && p.at.z.abs() <= half.1 && (0.5..=1.6).contains(&p.at.y), "on the hull: {}", p.at);
        }
    }
    assert_eq!(armor_strike_fx::struck_side((0.0, 0.0), Vec2::ZERO, Vec2::ZERO), HullSide::Front);
}

/// A hull with a sloped glacis, upright sides, and a gun and a turret that are not armour.
#[test]
fn a_hulls_armour_is_measured_on_its_plates() {
    let quad = |corners: [[f32; 3]; 4], part_kind| RgmSubmesh {
        name: "hull".into(),
        group_name: String::new(),
        material_name: String::new(),
        part_kind,
        pivot: [0.0; 3],
        positions: corners.to_vec(),
        normals: Vec::new(),
        uvs: Vec::new(),
        uvs1: Vec::new(),
        own_share: Vec::new(),
        indices: vec![0, 1, 2, 0, 2, 3],
        joint_indices: Vec::new(),
        joint_weights: Vec::new(),
        bone_palette: Vec::new(),
    };
    let glacis = quad([[-1.5, 0.4, 3.0], [1.5, 0.4, 3.0], [1.5, 2.0, 1.4], [-1.5, 2.0, 1.4]], MeshPartKind::Body);
    let left = quad([[1.5, 0.2, -3.0], [1.5, 0.2, 3.0], [1.5, 2.0, 3.0], [1.5, 2.0, -3.0]], MeshPartKind::Body);
    let gun = quad([[-1.5, 0.4, 5.0], [1.5, 0.4, 5.0], [1.5, 2.0, 5.0], [-1.5, 2.0, 5.0]], MeshPartKind::Barrel);
    let plates = HullPlates::of(&[glacis, left, gun]).expect("a hull");
    for up in [0.0, 0.5, 1.0] {
        let p = plates.near(HullSide::Front, 0.5, up).unwrap();
        assert!((p.at.y + p.at.z - 3.4).abs() < 1e-4, "on the slope: {}", p.at);
        assert!(p.normal.dot(Vec3::new(0.0, 1.0, 1.0).normalize()) > 0.999);
        let p = plates.near(HullSide::Left, up, up).unwrap();
        assert!((p.at.x - 1.5).abs() < 1e-4 && p.normal.dot(Vec3::X) > 0.999);
    }
    assert_eq!(plates.near(HullSide::Rear, 0.5, 0.5), None, "it was never closed at the back");
    assert_eq!(HullPlates::of(&[]), None);
}

#[test]
fn a_kill_bursts_harder_than_a_hit_and_paints_no_glow_on_the_wreck() {
    let (mut hit, ..) = Field::duel(SHERMAN, true, High);
    hit.land();

    let (w, ids) = line_up(1);
    let mut field = Field::new(w, High);
    field.step();
    let world = field.sim();
    let dead = world.squads.remove(&ids[0][1]).unwrap();
    world.wrecks.push(TankWreck {
        id: 77,
        faction: poz2_sim::Faction::Wehrmacht,
        role: dead.role,
        display_name: String::new(),
        x: dead.x,
        z: dead.z,
        yaw: dead.facing_yaw,
        retail_squad: String::new(),
    });
    world.last_shots = vec![shot((0.0, 0.0), (30.0, 0.0), SHERMAN, true)];
    world.tick += 1;
    field.land();
    assert!(field.count(ArmorFx::Burst) > hit.count(ArmorFx::Burst));
    assert!(field.count(ArmorFx::Smoke) > hit.count(ArmorFx::Smoke));
    assert!(field.sprites(ExplosionFxLayer::Fireball) > hit.sprites(ExplosionFxLayer::Fireball));
    assert_eq!(field.count(ArmorFx::Molten), 0);

    // The same round into the old wreck later is no new kill.
    for _ in 0..240 {
        field.step();
    }
    field.sim().tick += 1;
    for _ in 0..30 {
        field.step();
    }
    // (`sync_combat_vfx`, which retires the first flash, does not run here.)
    assert_eq!((field.count(ArmorFx::CoreFlash), field.count(ArmorFx::Spark)), (1, 0));
}

#[test]
fn a_miss_a_house_and_a_rifle_strike_no_armour() {
    let strikes = |edit: &dyn Fn(&mut ShotEvent)| {
        let (mut w, _) = line_up(1);
        let mut s = shot((0.0, 0.0), (30.0, 0.0), SHERMAN, false);
        edit(&mut s);
        w.last_shots = vec![s];
        armor_strike_fx::armor_strikes(&w, None, &Default::default()).len()
    };
    assert_eq!(strikes(&|_| {}), 1);
    assert_eq!(strikes(&|s| s.hit = false), 0);
    assert_eq!(strikes(&|s| s.to = (60.0, 40.0)), 0, "into the ground");
    assert_eq!(strikes(&|s| s.is_cannon = false), 0, "small arms");
}

// ---- The gun's own blast ----------------------------------------------------------------

fn blast(muzzle_y: f32, bore_mm: f32, surface: SurfaceMaterialKind, quality: GraphicsQuality) -> World {
    let mut ecs = World::new();
    let mut queue = bevy::ecs::world::CommandQueue::default();
    let blast = cannon_blast_fx::CannonBlast {
        muzzle: Vec3::new(0.0, muzzle_y, 0.0),
        yaw: 0.0,
        ground: 0.0,
        surface,
        bore_mm,
        k: (bore_mm / 76.0).clamp(0.5, 1.6),
        quality,
    };
    cannon_blast_fx::spawn_cannon_blast(
        &mut Commands::new(&mut queue, &ecs),
        &SharedAssets::default(),
        &HotFxAssets::default(),
        &mut CombatVfxState::default(),
        &blast,
    );
    queue.apply(&mut ecs);
    ecs
}

fn parts(ecs: &mut World, part: ArmorFx) -> Vec<Transform> {
    ecs.query::<(&ArmorFx, &Transform)>().iter(ecs).filter(|(p, _)| **p == part).map(|(_, t)| *t).collect()
}

#[test]
fn a_cannon_blasts_ahead_out_of_both_sides_of_the_brake_and_over_the_ground() {
    let mut ecs = blast(1.8, 76.0, SurfaceMaterialKind::Dirt, High);
    let ahead = parts(&mut ecs, ArmorFx::MuzzleCone);
    assert!(!ahead.is_empty() && ahead.iter().all(|t| t.forward().z > 0.99), "down the bore");
    let jets = parts(&mut ecs, ArmorFx::BrakeJet);
    assert_eq!(jets.len(), 2);
    assert!(jets[0].forward().x * jets[1].forward().x < -0.5, "one to each side");
    assert!(jets.iter().all(|j| j.forward().z.abs() < 0.5 && j.scale.z < ahead.iter().map(|t| t.scale.z).fold(0.0, f32::max)));
    assert!(parts(&mut ecs, ArmorFx::BarrelSmoke).len() >= 4);
    let ring = parts(&mut ecs, ArmorFx::GroundRing);
    assert_eq!(ring.len(), 1);
    assert!(ring[0].translation.y < 0.3, "on the ground: {}", ring[0].translation);
    let (mut out, mut puffs) = (Vec3::ZERO, 0);
    for (part, puff) in ecs.query::<(&ArmorFx, &crate::VolumetricPuff)>().iter(&ecs) {
        match part {
            ArmorFx::GroundRing => assert!(puff.spec.end_size > 4.0 * puff.spec.start_size, "it runs outward"),
            ArmorFx::GroundDust => {
                out += puff.vel * Vec3::new(1.0, 0.0, 1.0);
                puffs += 1;
            }
            ArmorFx::BarrelSmoke => assert!(puff.vel.z > 0.0 && puff.spec.buoyancy > 0.0, "forward and up"),
            _ => {}
        }
    }
    assert!(puffs >= 5 && out.length() < 0.5 * puffs as f32 * 3.0, "dust all round the muzzle");
}

#[test]
fn a_blast_is_sized_to_its_gun_its_height_and_its_ground() {
    use SurfaceMaterialKind as S;
    let count = |y, bore, surface, quality, part| parts(&mut blast(y, bore, surface, quality), part).len();
    assert_eq!(count(1.8, 45.0, S::Dirt, High, ArmorFx::BrakeJet), 0, "a light tank's 45 mm has no brake");
    assert_eq!(count(1.05, 57.0, S::Dirt, High, ArmorFx::BrakeJet), 2, "an anti-tank gun has");
    assert_eq!(count(6.0, 76.0, S::Dirt, High, ArmorFx::GroundRing), 0, "too high over the ground");
    for part in [ArmorFx::BarrelSmoke, ArmorFx::GroundDust] {
        let [low, medium, high] = [Low, Medium, High].map(|q| count(1.8, 76.0, S::Dirt, q, part));
        assert!(low < medium && medium < high, "{part:?}: {low} {medium} {high}");
    }
    assert_eq!(count(1.8, 76.0, S::Dirt, Low, ArmorFx::GroundRing), 1, "the ring shows on every quality");
    let (snow, dirt) = (cannon_blast_fx::blast_dust(S::Snow), cannon_blast_fx::blast_dust(S::Dirt));
    assert!(snow.0 != dirt.0, "snow is thrown up white");
    assert!(cannon_blast_fx::blast_dust(S::Grass).1 < dirt.1, "turf holds its dust");
}

/// The whole path from the sim's shot: the gun's blast, one round in the air, and the hit
/// left to this module's strike instead of the ground burst.
#[test]
fn a_tanks_shot_at_a_tank_draws_one_blast_and_no_second_impact() {
    let drawn = |to: (f32, f32)| {
        let (mut w, _) = line_up(1);
        w.last_shots = vec![shot((0.0, 0.0), to, SHERMAN, true)];
        let mut field = Field::new(w, High);
        field.ecs.remove_resource::<ExplosionFxAssets>();
        field.ecs.run_system_once(sync_combat_vfx).unwrap();
        assert!(field.count(ArmorFx::MuzzleCone) >= 1 && field.count(ArmorFx::BrakeJet) == 2);
        assert_eq!(field.count(ArmorFx::GroundRing), 1);
        assert_eq!(field.ecs.query::<&crate::TracerRound>().iter(&field.ecs).count(), 1);
        let all = field.ecs.query::<&crate::MapScopedEntity>().iter(&field.ecs).count();
        all - field.ecs.query::<&ArmorFx>().iter(&field.ecs).count()
    };
    let (armour, ground) = (drawn((30.0, 0.0)), drawn((60.0, 40.0)));
    assert_eq!(armour, 1, "only the round itself");
    assert!(ground > armour, "the ground still bursts");
}

// ---- Tracers ----------------------------------------------------------------------------

#[test]
fn a_shell_in_flight_is_a_tapered_dart_with_a_wake_that_burns_past_white() {
    let g = rounds_in_flight::shell_tracer_geometry();
    let (lo, hi) = g.bounds();
    assert!((lo.z + 0.5).abs() < 1e-5 && hi.z > 1.0, "nose first, the wake behind it: {lo} {hi}");
    assert!(hi.x <= 0.036 && hi.y <= 0.036, "slim");
    let tail = g.positions.iter().position(|p| p[2] == hi.z).unwrap();
    assert_eq!(g.colors[tail][3], 0.0, "the wake fades out");

    let mut ecs = World::new();
    ecs.insert_resource(Assets::<Mesh>::default());
    ecs.insert_resource(Assets::<StandardMaterial>::default());
    ecs.init_resource::<rounds_in_flight::ShellTracerMats>();
    let glows = ecs.resource::<Assets<StandardMaterial>>().iter().all(|(_, m)| {
        let c = m.base_color.to_linear();
        m.unlit && c.red > 2.0
    });
    assert!(glows, "an unlit round only glows by its base colour");
    let slug = ecs
        .spawn((Mesh3d(default()), MeshMaterial3d::<StandardMaterial>(default()), AtRoundSlug { impact: None }))
        .id();
    ecs.run_system_once(rounds_in_flight::dress_at_slugs).unwrap();
    assert_ne!(ecs.get::<Mesh3d>(slug).unwrap().0, Handle::default());
}

// ---- Quality and a whole battle ---------------------------------------------------------

#[test]
fn a_bigger_shell_and_a_higher_quality_strike_more_sparks() {
    use armor_strike_fx::strike_spark_count as n;
    assert_eq!((n(High, 20.0, false), n(High, 122.0, false)), (24, 40));
    assert_eq!((n(High, 20.0, true), n(High, 122.0, true)), (20, 36));
    for through in [false, true] {
        assert!(n(High, 76.0, through) > n(High, 20.0, through) && n(High, 76.0, through) < n(High, 122.0, through));
        for bore in [20.0, 76.0, 122.0] {
            assert!(n(Low, bore, through) >= 5 && n(Low, bore, through) * 2 < n(Medium, bore, through) + 2);
            assert!(n(Medium, bore, through) < n(High, bore, through));
        }
    }
    // What is drawn follows it: the 20 mm's glance is small, and low graphics light nothing.
    let mut drawn = Vec::new();
    for (stem, quality) in [(FLAK, High), (IS2, High), (IS2, Low)] {
        let (mut field, ..) = Field::duel(stem, false, quality);
        field.land();
        let longest = field.sparks().iter().map(|(_, t)| t.scale.z).fold(0.0, f32::max);
        drawn.push((field.count(ArmorFx::Spark), longest, field.lights()));
    }
    assert!(drawn[0].0 < drawn[1].0 && drawn[0].1 < 0.7 * drawn[1].1, "{drawn:?}");
    assert!(drawn[2].0 * 3 < drawn[1].0 && drawn[2].2 == 0, "{drawn:?}");
}

/// Sixteen tanks, every one of them hit twice a second for six seconds, half of the hits
/// going through: far more than a late 4v4 fires.
#[test]
fn a_tank_battle_never_puts_more_in_the_air_than_its_quality_allows() {
    for quality in [Low, Medium, High] {
        let (w, ids) = line_up(8);
        let limits = armor_strike_fx::armor_fx_limits(quality);
        let mut field = Field::new(w, quality).with_the_guns();
        for id in ids.iter().flatten() {
            field.hull(*id);
        }
        let (mut most_sparks, mut most) = (0, 0);
        for frame in 0..360u32 {
            let world = field.sim();
            if frame % 8 == 0 {
                world.tick += 1;
                world.last_shots.clear();
                if (frame / 8) % 4 == 0 {
                    for i in 0..8u32 {
                        let z = 8.0 * i as f32;
                        let there = shot((0.0, z), (30.0, z), IS2, (i + frame / 32) % 2 == 0);
                        let back = ShotEvent { from: there.to, to: there.from, team: 1, ..there };
                        world.last_shots.extend([there, back]);
                    }
                }
            }
            field.step();
            let sparks = field.count(ArmorFx::Spark);
            assert!(sparks <= limits.sparks, "{quality:?}: {sparks} sparks");
            assert!(field.count(ArmorFx::Slug) <= limits.slugs && field.count(ArmorFx::Molten) <= limits.marks);
            assert!(field.lights() <= if quality == Low { 0 } else { MAX_MUZZLE_LIGHTS });
            let puffs = field.ecs.query_filtered::<&ArmorFx, With<crate::VolumetricPuff>>().iter(&field.ecs).count();
            assert!(puffs <= limits.puffs, "{quality:?}: {puffs} puffs");
            most_sparks = most_sparks.max(sparks);
            most = most.max(field.ecs.query::<&ArmorFx>().iter(&field.ecs).count());
        }
        assert!(most_sparks * 2 > limits.sparks, "{quality:?}: the battle does fill the air ({most_sparks})");
        // What is not capped by number lives a few frames: up to ten flash cards a shot.
        let ceiling = limits.sparks + limits.slugs + limits.marks + limits.puffs + 16 * 10;
        assert!(most <= ceiling, "{quality:?}: {most} pieces at once");
        // The guns fall silent and it all burns out.
        field.sim().last_shots.clear();
        for _ in 0..300 {
            field.step();
        }
        let left = [ArmorFx::Spark, ArmorFx::Slug, ArmorFx::Molten, ArmorFx::Smoke].map(|p| field.count(p));
        assert_eq!(left, [0; 4], "{quality:?}");
    }
}
