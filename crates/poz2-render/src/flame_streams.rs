//! The jet of a flamethrower, for as long as it burns.
//!
//! The sim opens a burst with one shot and lands its damage over the seconds that follow. The
//! jet used to be drawn for that one shot, a third of a second of pale cards, and then the
//! target burned under nothing. Here a shot opens a stream that pours out of the nozzle, from
//! wherever the shooter is drawn, until the burst is over: burning fuel on its arc, white-hot
//! where it leaves the nozzle, billowing into fire where it lands, with its light on the ground.

use bevy::prelude::*;
use poz2_sim::combat::soldier_fire_cycles::ShotShooter;
use poz2_sim::{ShotEvent, SimWorld, SquadId};

use crate::graphics_presets::GraphicsQuality;
use crate::ice_surface::SurfaceHeight as _;
use crate::{
    CombatVfxParticle, CombatVfxState, DrawnSoldierSpots, GameOptions, MapScopedEntity, MuzzleLightPool, PuffSpec, SharedAssets,
    SimPoseInterpolation, SimResource, SmokeTone, battle_fx, soldier_shot_muzzle, spawn_volumetric_puff, vehicle_flame_nozzle,
};

/// Glow of the burning fuel, and of its white-hot core: past what the screen shows as full
/// white or orange, so they stand out by day too.
pub(crate) const FLAME_GLOW: [f32; 3] = [6.5, 2.5, 0.45];
pub(crate) const FLAME_CORE_GLOW: [f32; 3] = [11.0, 7.0, 2.6];
/// Gouts of fuel a second on the best graphics.
const GOUTS_PER_SEC: f32 = 64.0;
/// Speed of the fuel (m/s).
const FUEL_SPEED: f32 = 34.0;
/// Fall of the fuel (m/s²): a stream, not a shell.
const FUEL_FALL: f32 = 7.0;
/// Shortest and longest a stream lasts (s).
const STREAM_SECS: std::ops::RangeInclusive<f32> = 0.9..=6.0;
/// How long the ground keeps burning where the jet lands (s).
pub(crate) const FLAME_GROUND_FIRE_SECS: f32 = 3.2;

/// Burning fuel with `glow`. Unlit, so the glow is its colour.
pub(crate) fn flame_material(texture: Option<Handle<Image>>, glow: [f32; 3]) -> StandardMaterial {
    StandardMaterial {
        base_color: Color::linear_rgb(glow[0], glow[1], glow[2]),
        base_color_texture: texture,
        alpha_mode: AlphaMode::Add,
        unlit: true,
        cull_mode: None,
        double_sided: true,
        ..default()
    }
}

/// A flamethrower that is burning.
#[derive(Component, Debug, Clone)]
pub(crate) struct FlameStream {
    squad: SquadId,
    /// The soldier with the flamethrower; `None` for a vehicle's.
    who: Option<ShotShooter>,
    shot: ShotEvent,
    left: f32,
    /// Fractions of a gout, of a ground fire and of a light still owed.
    owed: [f32; 3],
}

/// Size of the stream: a man's, or a vehicle's.
fn stream_size(portable: bool) -> f32 {
    if portable { 0.95 } else { 1.4 }
}

/// Opens (or keeps open) the stream of a flamethrower that just fired `shot`.
pub(crate) fn open_stream(
    commands: &mut Commands,
    streams: &mut Query<&mut FlameStream>,
    world: &SimWorld,
    squad: SquadId,
    who: Option<&ShotShooter>,
    shot: &ShotEvent,
) {
    let Some(sq) = world.squads.get(&squad) else { return };
    let weapon = match who {
        Some(who) => who.slot.and_then(|i| sq.slot_weapons.get(i as usize)).map_or(&sq.weapon, |s| &s.weapon),
        None => &sq.weapon,
    };
    let dist = Vec2::new(shot.to.0 - shot.from.0, shot.to.1 - shot.from.1).length();
    let secs = weapon.burst_secs(dist, false).clamp(*STREAM_SECS.start(), *STREAM_SECS.end());
    let model = |w: Option<&ShotShooter>| w.map(|w| w.model_index);
    if let Some(mut open) = streams.iter_mut().find(|s| s.squad == squad && model(s.who.as_ref()) == model(who)) {
        open.shot = *shot;
        open.left = open.left.max(secs);
        return;
    }
    let who = who.cloned();
    commands.spawn((FlameStream { squad, who, shot: *shot, left: secs, owed: [1.0; 3] }, MapScopedEntity));
}

/// Where fuel that leaves `nozzle` for `land` flies: its first velocity and its seconds in the
/// air. [`CombatVfxParticle`] pulls it down with [`FUEL_FALL`].
pub(crate) fn fuel_flight(nozzle: Vec3, land: Vec3) -> (Vec3, f32) {
    let secs = (nozzle.distance(land) / FUEL_SPEED).clamp(0.16, 0.9);
    ((land - nozzle) / secs + Vec3::Y * 0.5 * FUEL_FALL * secs, secs)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn pour_flame_streams(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    interp: Res<SimPoseInterpolation>,
    shared: Res<SharedAssets>,
    drawn: Option<Res<DrawnSoldierSpots>>,
    options: Option<Res<GameOptions>>,
    mut pool: Option<ResMut<MuzzleLightPool>>,
    mut vfx: ResMut<CombatVfxState>,
    mut streams: Query<(Entity, &mut FlameStream)>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let world = &sim.world;
    let quality = battle_fx::quality_of(options.as_deref());
    let share = match quality {
        GraphicsQuality::Low => 0.5,
        GraphicsQuality::Medium => 0.75,
        GraphicsQuality::High => 1.0,
    };
    for (entity, mut stream) in &mut streams {
        stream.left -= dt;
        let shooter = world.squads.get(&stream.squad).filter(|sq| sq.models > 0 && !sq.retreating);
        let Some(sq) = shooter.filter(|_| stream.left > 0.0) else {
            commands.entity(entity).despawn();
            continue;
        };
        // From where the shooter is drawn now, not from where he opened fire.
        let (x, z, ..) = interp.squad_pose(sq);
        let nozzle = match &stream.who {
            Some(who) if who.model_index < sq.models => soldier_shot_muzzle(drawn.as_deref(), world, &stream.shot, who),
            Some(_) => {
                commands.entity(entity).despawn();
                continue;
            }
            None => {
                let here = ShotEvent { from: (sq.x, sq.z), ..stream.shot };
                let Some((nozzle, _)) = vehicle_flame_nozzle(world, &here) else {
                    commands.entity(entity).despawn();
                    continue;
                };
                nozzle + Vec3::new(x - sq.x, 0.0, z - sq.z)
            }
        };
        let size = stream_size(stream.who.is_some());
        let (tx, tz) = stream.shot.to;
        let land = Vec3::new(tx, world.surface_at(tx, tz) + 0.4, tz);
        let [gouts, fires, lights] = &mut stream.owed;
        *gouts += dt * GOUTS_PER_SEC * share;
        *fires += dt * 5.0 * share;
        *lights += dt * 12.0;
        while *gouts >= 1.0 {
            *gouts -= 1.0;
            pour_gout(&mut commands, &shared, &mut vfx, nozzle, land, size);
        }
        while *fires >= 1.0 {
            *fires -= 1.0;
            light_ground(&mut commands, &shared, &mut vfx, land, size);
        }
        if *lights >= 1.0 {
            *lights = 0.0;
            if quality != GraphicsQuality::Low
                && let Some(pool) = pool.as_deref_mut()
            {
                let flicker = 0.75 + 0.5 * vfx.next_f32();
                pool.flash(nozzle.lerp(land, 0.55) + Vec3::Y * 0.8, 420_000.0 * size * flicker, 16.0, 0.16);
            }
        }
    }
}

/// One gout of burning fuel on its way from `nozzle` to `land`.
fn pour_gout(commands: &mut Commands, shared: &SharedAssets, vfx: &mut CombatVfxState, nozzle: Vec3, land: Vec3, size: f32) {
    let mut wide = |m: f32| (vfx.next_f32() - 0.5) * m;
    let stray = Vec3::new(wide(1.5), wide(0.5), wide(1.5)) * size;
    let (turn, spin, core) = (wide(TURN), wide(3.0), wide(1.0) > 0.05);
    let (vel, secs) = fuel_flight(nozzle, land + stray);
    let along = Quat::from_rotation_arc(Vec3::Y, vel.normalize_or(Vec3::Y)) * Quat::from_rotation_y(turn);
    let mut card = |mat: &Handle<StandardMaterial>, life: f32, from: f32, to: f32| {
        commands.spawn((
            Mesh3d(shared.flame_card_mesh.clone()),
            MeshMaterial3d(mat.clone()),
            Transform::from_translation(nozzle).with_rotation(along).with_scale(Vec3::splat(from)),
            bevy::pbr::NotShadowCaster,
            bevy::pbr::NotShadowReceiver,
            CombatVfxParticle {
                vel,
                age: 0.0,
                max_age: life,
                start_scale: from,
                end_scale: to,
                gravity: FUEL_FALL,
                spin,
            },
            MapScopedEntity,
        ));
    };
    card(&shared.mat_flame_jet, secs * 1.1, 0.16 * size, 0.95 * size);
    if core {
        card(&shared.mat_flame_core, secs * 0.6, 0.10 * size, 0.34 * size);
    }
}

const TURN: f32 = std::f32::consts::TAU;

/// Fire and soot where the fuel comes down.
fn light_ground(commands: &mut Commands, shared: &SharedAssets, vfx: &mut CombatVfxState, land: Vec3, size: f32) {
    let a = vfx.next_f32() * TURN;
    let r = (0.3 + 1.3 * vfx.next_f32()) * size;
    let h = (0.9 + 0.6 * vfx.next_f32()) * size;
    commands.spawn((
        Mesh3d(shared.flame_card_mesh.clone()),
        MeshMaterial3d(shared.mat_flame_jet.clone()),
        Transform::from_translation(land + Vec3::new(a.cos() * r, h * 0.45 - 0.3, a.sin() * r))
            .with_rotation(Quat::from_rotation_y(a))
            .with_scale(Vec3::splat(h * 0.6)),
        bevy::pbr::NotShadowCaster,
        CombatVfxParticle {
            vel: Vec3::Y * 0.25,
            age: 0.0,
            max_age: FLAME_GROUND_FIRE_SECS * (0.5 + 0.5 * vfx.next_f32()),
            start_scale: h * 0.65,
            end_scale: h * 0.2,
            gravity: 0.0,
            spin: 0.6,
        },
        MapScopedEntity,
    ));
    if vfx.next_f32() < 0.35 {
        let spec = PuffSpec::new(SmokeTone::DarkSoot, 2.2 + vfx.next_f32(), 0.8, 3.2)
            .vel(Vec3::new(0.3, 1.8 + vfx.next_f32(), 0.2))
            .buoyancy(0.4)
            .drag(0.25)
            .opacity(0.5)
            .turbulence(0.5)
            .spin((vfx.next_f32() - 0.5) * 0.6);
        let seed = vfx.next_f32();
        spawn_volumetric_puff(commands, shared, land + Vec3::Y * 1.2, spec, seed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FogPov;
    use crate::m21_render_clarity_tests::sim_with;
    use std::time::Duration;

    /// Fuel leaves the nozzle, rises over the straight line and comes down where it was aimed.
    #[test]
    fn fuel_flies_a_shallow_arc_to_its_target() {
        for reach in [4.0, 12.0, 25.0] {
            let (from, to) = (Vec3::Y * 1.4, Vec3::new(0.0, 0.2, reach));
            let (vel, secs) = fuel_flight(from, to);
            let at = |t: f32| from + vel * t - Vec3::Y * 0.5 * FUEL_FALL * t * t;
            assert!(at(secs).distance(to) < 1e-3, "{reach} m");
            assert!(at(secs * 0.5).y > from.lerp(to, 0.5).y, "{reach} m: it arcs");
            assert!(at(secs * 0.5).y < from.y + 1.5, "{reach} m: but shallow");
        }
        assert!(stream_size(true) < stream_size(false), "a man's jet is smaller than a tank's");
    }

    /// One shot of a KV-8: the jet pours for the whole burst, a second shot keeps it going
    /// without a second jet beside it, and it stops with the tank.
    #[test]
    fn one_shot_pours_for_the_whole_burst() {
        let mut world = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        let id = world.spawn_squad(0, poz2_sim::SquadRole::LightTank).expect("a tank");
        let sq = world.squads.get_mut(&id).unwrap();
        sq.retail_squad = "kv-8_mp".into();
        sq.weapon.name = poz2_sim::vehicles::kv8_weapons::KV8_FLAME_WEAPON_NAME.into();
        sq.weapon.burst_duration_secs = 3.0;
        let from = (sq.x, sq.z);
        let shot = ShotEvent {
            from,
            to: (from.0, from.1 + 18.0),
            team: 0,
            is_cannon: false,
            hit: true,
            penetrated: false,
            is_sniper: false,
            sniper_kill: false,
            weapon_stem: poz2_sim::combat::weapon_stem::WeaponStem::EMPTY,
            ..Default::default()
        };
        let mut ecs = World::new();
        ecs.insert_resource(sim_with(world, FogPov::ObserverAll));
        ecs.init_resource::<SimPoseInterpolation>();
        ecs.init_resource::<SharedAssets>();
        ecs.init_resource::<CombatVfxState>();
        ecs.init_resource::<Time>();
        let open = move |mut commands: Commands, sim: Res<SimResource>, mut streams: Query<&mut FlameStream>| {
            open_stream(&mut commands, &mut streams, &sim.world, id, None, &shot);
        };
        let open = ecs.register_system(open);
        ecs.run_system(open).unwrap();
        let mut frame = Schedule::default();
        frame.add_systems(pour_flame_streams);
        let mut poured = |ecs: &mut World, frames: usize| {
            let count = |ecs: &mut World| ecs.query::<&CombatVfxParticle>().iter(ecs).count();
            let before = count(ecs);
            for _ in 0..frames {
                ecs.resource_mut::<Time>().advance_by(Duration::from_millis(16));
                frame.run(ecs);
            }
            count(ecs) - before
        };
        for tenth in 0..12 {
            assert!(poured(&mut ecs, 6) >= 5, "no gap in the jet at {tenth}");
        }
        ecs.run_system(open).unwrap();
        assert_eq!(ecs.query::<&FlameStream>().iter(&ecs).count(), 1, "one jet a nozzle");
        poured(&mut ecs, 60 * 4);
        assert_eq!(poured(&mut ecs, 30), 0, "the burst is over");
        ecs.run_system(open).unwrap();
        ecs.resource_mut::<SimResource>().world.squads.remove(&id);
        assert_eq!(poured(&mut ecs, 10), 0, "nor does a dead tank burn on");
    }
}
