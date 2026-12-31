//! A tank that is ramming: flames out of both exhausts, earth flung up by the tracks, and a
//! sign over it for its own side.

use bevy::prelude::*;
use poz2_sim::{SquadId, SimWorld};
use std::collections::BTreeMap;

use crate::battlefield_jump::BattleTime;
use crate::graphics_presets::GraphicsQuality;
use crate::{
    CombatVfxParticle, CombatVfxState, FogShroudState, GameOptions, MapScopedEntity, MuzzleLightPool, PuffSpec, SharedAssets,
    SimPoseInterpolation, SimResource, SmokeTone, battle_fx, debris_fx, engine_deck_pos, spawn_volumetric_puff, visible_squad_ids,
};

/// Beats a second of the exhaust flames and of the earth, on the best graphics.
const FLARES_PER_SEC: f32 = 22.0;
const SPRAYS_PER_SEC: f32 = 14.0;
/// Half the distance between the tracks, and from the middle of the hull to where they leave
/// the ground (m).
const TRACK_SIDE_M: f32 = 1.25;
const TRACK_BACK_M: f32 = 2.7;

/// The tanks that are ramming now, with the one each is after.
pub(crate) fn ramming(world: &SimWorld) -> impl Iterator<Item = (SquadId, SquadId)> + '_ {
    world.m23.rams.iter().filter(|(id, _)| world.squads.contains_key(id)).map(|(id, ram)| (*id, ram.target))
}

/// What a ramming tank is still owed: exhaust flames and sprays of earth.
#[derive(Default)]
pub(crate) struct RamClocks(BTreeMap<SquadId, [f32; 2]>);

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_ram_rush(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    interp: Res<SimPoseInterpolation>,
    fog: Option<Res<FogShroudState>>,
    options: Option<Res<GameOptions>>,
    mut pool: Option<ResMut<MuzzleLightPool>>,
    mut vfx: ResMut<CombatVfxState>,
    mut clocks: Local<RamClocks>,
) {
    let world = &sim.world;
    clocks.0.retain(|id, _| world.m23.rams.contains_key(id));
    if world.m23.rams.is_empty() {
        return;
    }
    let dt = time.frame_secs(0.1);
    let quality = battle_fx::quality_of(options.as_deref());
    let share = if quality <= GraphicsQuality::Low { 0.5 } else { 1.0 };
    let visible = visible_squad_ids(&sim, fog.as_deref(), &interp);
    for (id, _) in ramming(world).filter(|(id, _)| visible.contains(id)) {
        let sq = &world.squads[&id];
        let (x, z, yaw, _) = interp.squad_pose(sq);
        let back = -Vec3::new(yaw.sin(), 0.0, yaw.cos());
        let side = Vec3::new(back.z, 0.0, -back.x);
        let deck = engine_deck_pos(world, x, z, yaw, sq.role);
        let [flares, sprays] = clocks.0.entry(id).or_insert([1.0, 1.0]);
        *flares += dt * FLARES_PER_SEC * share;
        *sprays += dt * SPRAYS_PER_SEC * share;
        while *flares >= 1.0 {
            *flares -= 1.0;
            for pipe in [-0.55, 0.55] {
                let at = deck + back * 1.0 + side * pipe - Vec3::Y * 0.45;
                flare(&mut commands, &shared, &mut vfx, at, back);
            }
            if quality > GraphicsQuality::Low
                && let Some(pool) = pool.as_deref_mut()
            {
                pool.flash(deck + back * 1.6, 160_000.0 * (0.7 + 0.6 * vfx.next_f32()), 9.0, 0.09);
            }
        }
        while *sprays >= 1.0 {
            *sprays -= 1.0;
            for track in [-TRACK_SIDE_M, TRACK_SIDE_M] {
                let at = Vec3::new(x, 0.0, z) + back * TRACK_BACK_M + side * track;
                let at = at.with_y(deck.y - 1.2);
                spray(&mut commands, &shared, &mut vfx, at, back);
            }
        }
    }
}

/// One lick of flame out of an exhaust pipe, and its soot.
fn flare(commands: &mut Commands, shared: &SharedAssets, vfx: &mut CombatVfxState, at: Vec3, back: Vec3) {
    let vel = back * (3.5 + 2.5 * vfx.next_f32()) + Vec3::Y * (0.8 + 0.8 * vfx.next_f32());
    let turned = Quat::from_rotation_arc(Vec3::Y, vel.normalize_or(Vec3::Y)) * Quat::from_rotation_y(vfx.next_f32() * 6.0);
    commands.spawn((
        Mesh3d(shared.flame_card_mesh.clone()),
        MeshMaterial3d(shared.mat_flame_jet.clone()),
        Transform::from_translation(at).with_rotation(turned).with_scale(Vec3::splat(0.35)),
        bevy::light::NotShadowCaster,
        CombatVfxParticle {
            vel,
            age: 0.0,
            max_age: 0.16 + 0.1 * vfx.next_f32(),
            start_scale: 0.5,
            end_scale: 0.15,
            gravity: 0.0,
            spin: 0.0,
        },
        MapScopedEntity,
    ));
    if vfx.next_f32() < 0.4 {
        let spec = PuffSpec::new(SmokeTone::DarkSoot, 1.1, 0.3, 1.8).vel(vel * 0.5).buoyancy(0.8).drag(1.2).opacity(0.6);
        let seed = vfx.next_f32();
        spawn_volumetric_puff(commands, shared, at + back * 0.3, spec, seed);
    }
}

/// Earth thrown up and back by one track.
fn spray(commands: &mut Commands, shared: &SharedAssets, vfx: &mut CombatVfxState, at: Vec3, back: Vec3) {
    for _ in 0..3 {
        let shape = (vfx.next_f32() * debris_fx::LUMPS as f32) as usize % debris_fx::LUMPS;
        let size = debris_fx::clod_size_m(vfx.next_f32()) * 1.3;
        let aside = Vec3::new(vfx.next_f32() - 0.5, 0.0, vfx.next_f32() - 0.5) * 2.4;
        commands.spawn((
            Mesh3d(shared.clod_meshes[shape].clone()),
            MeshMaterial3d(shared.mat_dirt_clod.clone()),
            Transform::from_translation(at).with_scale(Vec3::splat(size)),
            bevy::light::NotShadowCaster,
            CombatVfxParticle {
                vel: back * (4.0 + 4.0 * vfx.next_f32()) + aside + Vec3::Y * (3.0 + 3.5 * vfx.next_f32()),
                age: 0.0,
                max_age: 0.6 + 0.4 * vfx.next_f32(),
                start_scale: size,
                end_scale: size * 0.8,
                gravity: 15.0,
                spin: (vfx.next_f32() - 0.5) * 14.0,
            },
            MapScopedEntity,
        ));
    }
    let spec = PuffSpec::new(SmokeTone::Dirt, 1.0 + 0.5 * vfx.next_f32(), 0.6, 2.8)
        .vel(back * 2.6 + Vec3::Y * 1.6)
        .buoyancy(-1.2)
        .drag(1.0)
        .opacity(0.7);
    let seed = vfx.next_f32();
    spawn_volumetric_puff(commands, shared, at + Vec3::Y * 0.3, spec, seed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FogPov;
    use poz2_sim::abilities::squad_kit_actions::KitRam;

    /// Flames and earth fly while the tank rams, and stop with the ram.
    #[test]
    fn a_ram_flares_and_throws_earth_until_it_is_over() {
        let mut w = SimWorld::from_map(crate::fog::tests::flat_map(), 7);
        w.squads.clear();
        let id = w.spawn_squad(0, poz2_sim::SquadRole::LightTank).unwrap();
        w.m23.rams.insert(id, KitRam { target: 77, secs_left: 8.0, stem: "t-34_ramming_ability_mp".into() });
        assert_eq!(ramming(&w).collect::<Vec<_>>(), [(id, 77)]);
        let mut ecs = World::new();
        ecs.insert_resource(crate::m21_render_clarity_tests::sim_with(w, FogPov::ObserverAll));
        ecs.init_resource::<SharedAssets>();
        ecs.init_resource::<SimPoseInterpolation>();
        ecs.init_resource::<CombatVfxState>();
        ecs.init_resource::<Time>();
        let mut frame = Schedule::default();
        frame.add_systems(emit_ram_rush);
        let mut run = |ecs: &mut World| {
            for _ in 0..30 {
                ecs.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(16));
                frame.run(ecs);
            }
            ecs.query::<&CombatVfxParticle>().iter(ecs).count()
        };
        let rushing = run(&mut ecs);
        assert!(rushing > 30, "{rushing}");
        ecs.resource_mut::<SimResource>().world.m23.rams.clear();
        assert_eq!(run(&mut ecs), rushing, "it hit, or the time ran out");
    }
}
