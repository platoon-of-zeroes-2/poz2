//! A tree that a hull drives into goes over with a crash and lies there.
//!
//! The trunk breaks at the root and the whole tree swings down about its foot, the way the
//! hull was driving, slowly at first and then faster until the crown hits the ground. It
//! gives once, lies where it fell for [`LIE_SECS`] and then sinks into the earth.

use crate::ice_surface::SurfaceHeight;
use super::*;

/// Seconds from the push to the crown on the ground.
pub(crate) const FALL_SECS: f32 = 0.75;
/// How far over a tree lies on level ground: its branches keep it off the flat.
pub(crate) const FALL_ANGLE_RAD: f32 = 85.0 * std::f32::consts::PI / 180.0;
/// Seconds it lies on the ground.
pub(crate) const LIE_SECS: f32 = 25.0;
/// Seconds it takes to sink away after that, and how deep.
pub(crate) const SINK_SECS: f32 = 5.0;
const SINK_M: f32 = 3.8;
/// How far it springs back up off its branches when it lands.
const BOUNCE_RAD: f32 = 0.045;
/// Slower than this (m/s) a hull is not driving anywhere: the tree goes over away from it.
const DRIVING_MPS: f32 = 0.4;
/// How far (m) from its foot the ground is felt for the slope it comes to lie on, and how
/// much of a slope it follows.
const SLOPE_REACH_M: f32 = 6.0;
const MAX_SLOPE_RAD: f32 = 0.45;
/// Splinters off the broken trunk, and leaves shaken out of the crown.
const SPLINTERS: u32 = 7;
const LEAVES: u32 = 14;

/// Whether the map prop `ebp` is a standing tree, by the words of its blueprint's name:
/// retail's elms, maples, almonds, orchard trees and `generic_05` to `08` as well as the
/// oaks, pines and birches, but no stump, no trunk already felled and no street sign.
pub(crate) fn is_tree(ebp: &str) -> bool {
    const SPECIES: [&str; 21] = [
        "tree", "trees", "oak", "pine", "birch", "elm", "maple", "poplar", "almond", "orchard", "spruce", "fir",
        "willow", "beech", "linden", "chestnut", "larch", "aspen", "apple", "ash", "grove",
    ];
    let e = ebp.to_ascii_lowercase();
    let stem = e.rsplit(['/', '\\']).next().unwrap_or(&e).trim_end_matches(".rgd");
    let has = |words: &[&str]| stem.split('_').any(|w| words.contains(&w));
    if has(&["stump", "stumps", "felled", "fallen", "log", "logs", "pile", "branch", "bramble", "bush", "hedge"]) {
        return false;
    }
    has(&SPECIES) || matches!(stem, "generic_05" | "generic_06" | "generic_07" | "generic_08")
}

/// A tree on its way down, lying on the ground, or sinking into it.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct FallingTree {
    pub age: f32,
    /// The way the crown goes, on the ground.
    pub push: Vec2,
    /// How it stood.
    pub stood: Quat,
    pub ground_y: f32,
    /// How far over it comes to lie: [`FALL_ANGLE_RAD`], more down a slope and less up one.
    pub rest_rad: f32,
}

impl FallingTree {
    pub(crate) fn new(world: &SimWorld, at: &Transform, push: Vec2) -> Self {
        let foot = at.translation;
        let tip = Vec2::new(foot.x, foot.z) + push * SLOPE_REACH_M;
        let rise = world.surface_at(tip.x, tip.y) - world.surface_at(foot.x, foot.z);
        let slope = rise.atan2(SLOPE_REACH_M).clamp(-MAX_SLOPE_RAD, MAX_SLOPE_RAD);
        Self { age: 0.0, push, stood: at.rotation, ground_y: foot.y, rest_rad: FALL_ANGLE_RAD - slope }
    }

    /// How far over it is `age` seconds after the push.
    pub(crate) fn tilt(&self, age: f32) -> f32 {
        if age < FALL_SECS {
            // A falling trunk: next to nothing at first, fastest when it lands.
            return self.rest_rad * (age.max(0.0) / FALL_SECS).powf(2.4);
        }
        let after = age - FALL_SECS;
        self.rest_rad - BOUNCE_RAD * (-after * 6.0).exp() * (after * 14.0).sin().abs()
    }

    /// How far it has sunk into the earth.
    fn sunk(&self, age: f32) -> f32 {
        let t = ((age - FALL_SECS - LIE_SECS) / SINK_SECS).clamp(0.0, 1.0);
        t * t * SINK_M
    }

    fn gone(&self, age: f32) -> bool {
        age >= FALL_SECS + LIE_SECS + SINK_SECS
    }

    /// Pose the tree about its foot.
    fn pose(&self, tf: &mut Transform) {
        // Turning about up x push takes "up" towards the push.
        let axis = Vec3::Y.cross(Vec3::new(self.push.x, 0.0, self.push.y));
        tf.rotation = Quat::from_axis_angle(axis, self.tilt(self.age)) * self.stood;
        tf.translation.y = self.ground_y - self.sunk(self.age);
    }
}

/// The way tree `id` at `(x, z)` goes over: the way the hull that hit it was driving; away
/// from it if it barely moved; away from the blast that took it. A tree nothing accounts
/// for goes over some way of its own.
pub(crate) fn push_dir(world: &SimWorld, id: u32, x: f32, z: f32) -> Vec2 {
    let driven = world.m70.crush_events.iter().rev().find(|e| e.source_id == id && is_prop_crush(e)).filter(|e| {
        // The hull may be gone by now: then the event is all there is to go by.
        world.squads.get(&e.by).is_none_or(|s| s.cur_speed.abs() >= DRIVING_MPS)
    });
    if let Some(e) = driven {
        return Vec2::new(e.yaw.sin(), e.yaw.cos());
    }
    crush_impact_dir(world, x, z)
        .and_then(Vec2::try_normalize)
        .unwrap_or_else(|| Vec2::from_angle(id.wrapping_mul(2654435761) as f32 / u32::MAX as f32 * TAU))
}

fn is_prop_crush(e: &poz2_sim::vehicles::vehicle_crush::CrushEvent) -> bool {
    use poz2_sim::vehicles::vehicle_crush::CrushKind;
    matches!(e.kind, CrushKind::MapProp | CrushKind::SolidProp | CrushKind::Hedgerow)
}

/// Splinters off the trunk where it broke and leaves out of the crown, as the tree starts to go.
pub(crate) fn spawn_snap(commands: &mut Commands, shared: &SharedAssets, foot: Vec3, push: Vec2, id: u32) {
    let h = id.wrapping_mul(2654435761);
    for (k, vel) in debris_fan_velocities(push, SPLINTERS, h, 4.2, 3.4).into_iter().enumerate() {
        let size = 0.35 + (k % 3) as f32 * 0.15;
        commands.spawn((
            Mesh3d(shared.debris_mesh.clone()),
            MeshMaterial3d(shared.mat_debris_wood.clone()),
            Transform::from_translation(foot + Vec3::Y * 0.8).with_scale(Vec3::new(size * 0.45, size * 0.45, size * 2.2)),
            DebrisChunk { vel, spin: Vec3::new(4.2 + k as f32, 3.1, 2.7), ttl: 1.5 + (k % 3) as f32 * 0.2 },
            MapScopedEntity,
        ));
    }
    let ahead = Vec3::new(push.x, 0.0, push.y);
    for k in 0..LEAVES {
        let roll = |n| debris_fx::chance(h, k * 4 + n);
        let a = roll(0) * TAU;
        let out = Vec3::new(a.cos(), 0.0, a.sin());
        commands.spawn((
            Mesh3d(shared.debris_mesh.clone()),
            MeshMaterial3d(shared.mat_leaf.clone()),
            Transform::from_translation(foot + out * (0.4 + roll(1) * 1.6) + ahead * roll(2) * 2.0 + Vec3::Y * (2.0 + roll(3) * 2.5))
                .with_rotation(Quat::from_euler(EulerRot::XYZ, a, a * 2.0, roll(1) * TAU))
                .with_scale(Vec3::new(0.34, 0.05, 0.22)),
            bevy::pbr::NotShadowCaster,
            DebrisChunk {
                vel: out * (0.8 + roll(2) * 1.6) + ahead * 1.4 + Vec3::Y * (1.0 + roll(1) * 2.0),
                spin: Vec3::new(5.0 + roll(0) * 4.0, 3.0, 6.0 * roll(3)),
                ttl: 1.6 + roll(3) * 0.9,
            },
            MapScopedEntity,
        ));
    }
}

/// The dust the crown beats out of the ground, along the trunk.
fn spawn_landing(commands: &mut Commands, shared: &SharedAssets, foot: Vec3, push: Vec2, height_at: impl Fn(f32, f32) -> f32) {
    let across = push.perp();
    for k in 0..6u32 {
        let side = if k % 2 == 0 { 1.0 } else { -1.0 };
        let on = Vec2::new(foot.x, foot.z) + push * (1.5 + k as f32 * 0.8) + across * side * 0.5;
        let drift = across * side * 1.3 + push * 0.4;
        commands.spawn((
            Mesh3d(shared.puff_mesh.clone()),
            MeshMaterial3d(shared.mat_shell_dust.clone()),
            Transform::from_xyz(on.x, height_at(on.x, on.y) + 0.35, on.y).with_scale(Vec3::splat(0.8)),
            bevy::pbr::NotShadowCaster,
            BillboardParticle::new(k as f32 * 1.7, 0.6),
            CombatVfxParticle {
                vel: Vec3::new(drift.x, 0.7 + (k % 3) as f32 * 0.2, drift.y),
                age: 0.0,
                max_age: 1.5,
                start_scale: 0.9,
                end_scale: 3.4,
                gravity: 0.3,
                spin: 0.5,
            },
            MapScopedEntity,
        ));
    }
}

/// Swing the felled trees down, let them lie, and take them away.
pub(crate) fn animate_falling_trees(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    mut trees: Query<(Entity, &MapPropVisual, &mut FallingTree, &mut Transform)>,
    mut landed: Local<HashSet<u32>>,
) {
    let dt = time.delta_secs().min(0.05);
    landed.clear();
    for (ent, prop, mut tree, mut tf) in &mut trees {
        let before = tree.age;
        tree.age += dt;
        if tree.gone(tree.age) {
            commands.entity(ent).despawn_recursive();
            continue;
        }
        // Nothing moves while it lies there: leave its transform alone.
        let settled = before > FALL_SECS + 1.5 && tree.age < FALL_SECS + LIE_SECS;
        if !settled {
            tree.pose(&mut tf);
        }
        // Trunk and leaves are entities of their own: one landing for the tree.
        if before < FALL_SECS && tree.age >= FALL_SECS && landed.insert(prop.entity_id) {
            spawn_landing(&mut commands, &shared, tf.translation, tree.push, |x, z| sim.world.surface_at(x, z));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battlefield_damage_tests::ecs;
    use bevy::ecs::system::RunSystemOnce;
    use poz2_sim::vehicles::vehicle_crush::{CrushEvent, CrushKind};

    /// Ground that rises `slope` metres a metre towards +X, with felled elm `id` at `(4, 0)`,
    /// and a tank.
    fn felled_tree_world(id: u32, slope: f32) -> (SimWorld, SquadId) {
        let mut map = crate::fog::tests::flat_map();
        map.placed_entities.push(poz2_map::PlacedEntity {
            id,
            ebp_name: "elm_s_05_summer".into(),
            basis_x: [1.0, 0.0, 0.0],
            basis_y: [0.0, 1.0, 0.0],
            basis_z: [0.0, 0.0, 1.0],
            pos: [4.0, 0.0, 0.0],
        });
        let hf = &mut map.heightfield;
        for i in 0..hf.heights.len() {
            hf.heights[i] = (i % hf.width) as f32 * hf.cell_size * slope;
        }
        let mut w = SimWorld::from_map(map, 445);
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        w.destroyed_props.insert(id);
        (w, tank)
    }

    #[test]
    fn retails_trees_are_trees_and_its_street_signs_are_not() {
        for tree in [
            "environment/art_nature/trees_s/elm_s_05_summer",
            "environment/art_nature/trees_l/elm_01_winter",
            "environment/art_nature/trees_s/maple_02",
            "environment/art_nature/trees_s/almond_s_orchard_01",
            "environment/art_nature/trees_s/orchard_s_ardennes_01_summer",
            "environment/art_nature/trees_s/generic_07",
            "environment/art_nature/trees_s/dead_poplar_01",
            "environment/art_nature/trees_s/blasted_tree_trunk_01",
            "pine_s_russia_01_summer",
            "oak_s_ardennes_01_summer",
            "birch_s_01_summer",
        ] {
            assert!(is_tree(tree), "{tree}");
            assert_eq!(prop_crush_kind(tree), PropCrushKind::Tree, "{tree}");
        }
        for other in [
            "environment/art_ambient/objects/xp1_test_objects/street_sign_01/street_sign_01",
            "environment/art_ambient/objects/accoutrements/trunk_01",
            "environment/art_ambient/objects/defenses/trenches/generic_trench",
            "environment/art_nature/trees_s/dead_stump_01",
            "environment/art_nature/trees_l/oak_felled_01",
            "environment/art_nature/bushes/bush_l_01",
            "environment/art_nature/scrub/log_01",
        ] {
            assert!(!is_tree(other), "{other}");
        }
    }

    /// The tree goes over the way the tank drives, stays drawn while it falls and lies
    /// there, and is taken away at the end.
    #[test]
    fn a_tree_a_tank_drives_into_falls_along_its_way_and_lies_there() {
        for yaw in [0.0f32, 1.9, -2.4] {
            let (mut w, tank) = felled_tree_world(77, 0.0);
            // The hull's middle is well off to one side: it is its way that counts.
            {
                let sq = w.squads.get_mut(&tank).unwrap();
                (sq.x, sq.z, sq.facing_yaw, sq.cur_speed) = (3.0, 1.0, yaw, 5.0);
            }
            w.m70.crush_events.push(CrushEvent {
                id: 1,
                tick: w.tick,
                kind: CrushKind::MapProp,
                x: 4.0,
                z: 0.0,
                yaw,
                by: tank,
                source_id: 77,
                tier: poz2_map::CrushTier::Medium,
            });
            let mut ecs = ecs(w, FogPov::ObserverAll);
            ecs.insert_resource(Time::<()>::default());
            let stood = Quat::from_rotation_y(0.7);
            let part = |ecs: &mut World| {
                ecs.spawn((Transform::from_xyz(4.0, 0.0, 0.0).with_rotation(stood), MapPropVisual { entity_id: 77 })).id()
            };
            let (trunk, crown) = (part(&mut ecs), part(&mut ecs));
            ecs.run_system_once(sync_buildings_and_destruction).unwrap();
            assert!(ecs.get::<FallingTree>(trunk).is_some() && ecs.get::<FallingTree>(crown).is_some());
            let chips = ecs.query::<&DebrisChunk>().iter(&ecs).count();
            assert_eq!(chips as u32, SPLINTERS + LEAVES, "one burst for the tree, not one a part");

            let mut frame = Schedule::default();
            frame.add_systems((sync_buildings_and_destruction, animate_falling_trees).chain());
            let push = Vec3::new(yaw.sin(), 0.0, yaw.cos());
            // How far over it is, and that it goes the way of the push.
            let over = |ecs: &World| {
                let up = ecs.get::<Transform>(trunk).expect("drawn").rotation * stood.inverse() * Vec3::Y;
                assert!(up.cross(push).dot(Vec3::Y).abs() < 1e-3, "sideways: {up:?} for {push:?}");
                up.dot(push).atan2(up.y).to_degrees()
            };
            let mut step = |ecs: &mut World| {
                ecs.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(25));
                frame.run(ecs);
            };
            let mut was = 0.0;
            let mut fastest = (0.0, 0);
            for k in 0..30 {
                step(&mut ecs);
                let now = over(&ecs);
                assert!(now > was - 1e-3, "it only goes down: {was} to {now}");
                if now - was > fastest.0 {
                    fastest = (now - was, k);
                }
                if k == 14 {
                    assert!((8.0..30.0).contains(&now), "half way through it has hardly started: {now}");
                }
                was = now;
            }
            assert!(fastest.1 >= 27, "it gains speed all the way down: {fastest:?}");
            assert!((82.0..=88.0).contains(&was), "{was}");
            step(&mut ecs);
            let dust = ecs.query::<&CombatVfxParticle>().iter(&ecs).count();
            assert_eq!(dust, 6, "it lands once");
            for _ in 0..(LIE_SECS / 0.025) as usize - 41 {
                step(&mut ecs);
                let now = over(&ecs);
                assert!((82.0..=88.0).contains(&now), "{now}");
                assert_eq!(ecs.get::<Transform>(trunk).unwrap().translation, Vec3::new(4.0, 0.0, 0.0));
            }
            for _ in 0..((SINK_SECS + 1.5) / 0.025) as usize + 4 {
                step(&mut ecs);
            }
            assert!(ecs.get_entity(trunk).is_err() && ecs.get_entity(crown).is_err(), "taken away");
        }
    }

    #[test]
    fn a_tree_a_standing_hull_or_a_blast_takes_goes_over_away_from_it() {
        let (mut w, tank) = felled_tree_world(77, 0.0);
        {
            let sq = w.squads.get_mut(&tank).unwrap();
            (sq.x, sq.z, sq.facing_yaw, sq.cur_speed) = (0.0, 0.0, 0.0, 0.0);
        }
        assert!((push_dir(&w, 77, 4.0, 0.0) - Vec2::X).length() < 1e-4);
        w.squads.remove(&tank);
        assert!((push_dir(&w, 77, 4.0, 0.0).length() - 1.0).abs() < 1e-4, "always some way");
    }

    #[test]
    fn a_tree_lies_along_the_slope_it_falls_on() {
        // Up a rise of 0.2 it stops sooner, down it goes further.
        let (up, _) = felled_tree_world(77, 0.2);
        let at = Transform::from_xyz(4.0, up.height_at(4.0, 0.0), 0.0);
        let rest = |push| FallingTree::new(&up, &at, push).rest_rad;
        let slope = 0.2f32.atan();
        assert!((rest(Vec2::X) - (FALL_ANGLE_RAD - slope)).abs() < 0.02, "{}", rest(Vec2::X));
        assert!((rest(-Vec2::X) - (FALL_ANGLE_RAD + slope)).abs() < 0.02, "{}", rest(-Vec2::X));
        assert!((rest(Vec2::Y) - FALL_ANGLE_RAD).abs() < 0.02);
    }
}
