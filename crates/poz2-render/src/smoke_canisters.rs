//! Smoke canisters (BUG-410): `SimWorld::m75_smoke_throws` fly from the thrower's hand to the
//! target after the wind-up, led by the same sub-tick render lead as other ordnance.

use std::collections::{HashMap, HashSet};

use crate::battlefield_jump::BattleTime;
use crate::ice_surface::SurfaceHeight;
use bevy::prelude::*;
use poz2_sim::abilities::smoke_throws::{SMOKE_THROW_FLIGHT_SECS, SmokeThrow};
use poz2_sim::{Faction, SquadId};

use crate::ordnance_models::{ORDNANCE_DRAWN_SCALE, OrdnanceArt, OrdnanceModel};
use crate::{MapScopedEntity, SimPoseInterpolation, SimResource};

/// Hand height (m) a canister leaves from.
pub const SMOKE_THROW_HAND_M: f32 = 1.4;

/// Where a smoke canister is drawn `lead` seconds after the last tick: `(x, z, lift above
/// the ground, flight progress 0..1)`, or `None` while it is still wound up in the hand.
/// The lead burns the wind-up first, then the flight, as the sim will next tick.
pub fn smoke_throw_pose(t: &SmokeThrow, lead: f32) -> Option<(f32, f32, f32, f32)> {
    let lead = lead.max(0.0);
    let windup_left = t.windup_secs - lead;
    if windup_left > 1.0e-4 {
        return None;
    }
    let flight_left = (t.flight_secs + windup_left.min(0.0)).max(0.0);
    let total = SMOKE_THROW_FLIGHT_SECS.max(t.flight_secs).max(1.0e-3);
    let p = (1.0 - flight_left / total).clamp(0.0, 1.0);
    let (fx, fz) = t.from;
    let (tx, tz) = t.target;
    let dist = ((tx - fx).powi(2) + (tz - fz).powi(2)).sqrt();
    let apex = (dist * 0.22).clamp(1.2, 5.0);
    let lift = SMOKE_THROW_HAND_M * (1.0 - p) + 4.0 * apex * p * (1.0 - p);
    Some((fx + (tx - fx) * p, fz + (tz - fz) * p, lift, p))
}

/// The retail grenade body a smoke canister flies as, by the thrower's army.
pub fn smoke_canister_model(faction: Option<Faction>) -> OrdnanceModel {
    match faction {
        Some(Faction::Soviet) => OrdnanceModel::Rg42,
        Some(Faction::Wehrmacht | Faction::Okw) => OrdnanceModel::Stielgranate,
        Some(Faction::UsForces | Faction::British) | None => OrdnanceModel::Mk2,
    }
}

/// One drawn smoke canister: `(thrower, target x bits, target z bits)`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SmokeThrowVisual(pub SquadId, pub u32, pub u32);

impl SmokeThrowVisual {
    fn of(t: &SmokeThrow) -> Self {
        Self(t.squad_id, t.target.0.to_bits(), t.target.1.to_bits())
    }
}

/// Fallback body when the install has no retail grenade: a small grey canister.
#[derive(Default)]
pub(crate) struct SmokeCanisterFallback(Option<(Handle<Mesh>, Handle<StandardMaterial>)>);

/// Fly every smoke canister the sim has in the air; despawn the ones that landed.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_smoke_throw_visuals(
    mut commands: Commands,
    time: BattleTime,
    sim: Res<SimResource>,
    interp: Option<Res<SimPoseInterpolation>>,
    ordnance: Option<Res<OrdnanceArt>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut fallback: Local<SmokeCanisterFallback>,
    mut drawn: Query<(Entity, &SmokeThrowVisual, &mut Transform, &mut Visibility)>,
) {
    let lead = interp.as_deref().map_or(0.0, |i| i.ordnance_lead);
    let world = &sim.world;
    let viewer = crate::pov_team(sim.fog_pov);
    let spin = time.elapsed_secs() * 9.0;
    let poses: HashMap<SmokeThrowVisual, (&SmokeThrow, Option<(f32, f32, f32, f32)>)> = world
        .m75_smoke_throws()
        .iter()
        .map(|t| (SmokeThrowVisual::of(t), (t, smoke_throw_pose(t, lead))))
        .collect();
    let team_of = |t: &SmokeThrow| world.squads.get(&t.squad_id).map_or(u8::MAX, |s| s.team);
    let place = |t: &SmokeThrow, pose: Option<(f32, f32, f32, f32)>, tf: &mut Transform| -> bool {
        let Some((x, z, lift, p)) = pose else {
            return false;
        };
        let y = world.surface_at(x, z) + lift;
        tf.translation = Vec3::new(x, y, z);
        let dir = Vec3::new(t.target.0 - t.from.0, 0.0, t.target.1 - t.from.1).normalize_or(Vec3::Z);
        tf.rotation = Quat::from_rotation_arc(Vec3::NEG_Z, dir) * Quat::from_rotation_x(spin + p * 6.0);
        crate::projectile_seen(world, viewer, team_of(t), x, z)
    };
    let mut seen = HashSet::new();
    for (ent, key, mut tf, mut vis) in &mut drawn {
        let Some((t, pose)) = poses.get(key) else {
            commands.entity(ent).despawn();
            continue;
        };
        seen.insert(*key);
        let shown = place(t, *pose, &mut tf);
        vis.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
    }
    for (key, (t, pose)) in &poses {
        if seen.contains(key) {
            continue;
        }
        let faction = world
            .squads
            .get(&t.squad_id)
            .and_then(|s| world.players.get(s.owner as usize))
            .map(|p| p.faction);
        let part = ordnance.as_deref().and_then(|o| o.part(smoke_canister_model(faction)));
        let (mesh, material) = match part {
            Some(part) => (part.mesh.clone(), part.material.clone()),
            None => fallback
                .0
                .get_or_insert_with(|| {
                    (
                        meshes.add(Capsule3d::new(0.045, 0.12)),
                        materials.add(StandardMaterial {
                            base_color: Color::srgb(0.42, 0.44, 0.40),
                            perceptual_roughness: 0.7,
                            ..default()
                        }),
                    )
                })
                .clone(),
        };
        let mut tf = Transform::IDENTITY;
        let shown = place(t, *pose, &mut tf);
        if part.is_none() {
            tf.scale = Vec3::splat(ORDNANCE_DRAWN_SCALE);
        }
        commands.spawn((
            Mesh3d(mesh),
            MeshMaterial3d(material),
            tf,
            if shown { Visibility::Inherited } else { Visibility::Hidden },
            *key,
            MapScopedEntity,
            bevy::light::NotShadowCaster,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BUG-410: a canister stays in the hand through its wind-up, then flies from the hand
    /// to the target, led by the render time since the last tick.
    #[test]
    fn m75b_smoke_canister_flies_from_the_hand_to_the_target() {
        let t = SmokeThrow {
            squad_id: 1,
            from: (0.0, 0.0),
            target: (20.0, 0.0),
            windup_secs: 0.5,
            flight_secs: SMOKE_THROW_FLIGHT_SECS,
            radius: 6.0,
            duration_secs: 20.0,
        };
        assert!(smoke_throw_pose(&t, 0.0).is_none(), "in the hand");
        assert!(smoke_throw_pose(&t, 0.4).is_none());
        let (x, _, lift, p) = smoke_throw_pose(&t, 0.5).expect("just thrown");
        assert!(x.abs() < 1e-3 && (lift - SMOKE_THROW_HAND_M).abs() < 1e-3 && p.abs() < 1e-3);
        let mut flying = t;
        flying.windup_secs = 0.0;
        let mut last = -1.0;
        for step in 0..=6 {
            flying.flight_secs = SMOKE_THROW_FLIGHT_SECS - step as f32 * 0.125;
            let (x, z, lift, p) = smoke_throw_pose(&flying, 0.0).expect("in flight");
            assert!(x > last && z.abs() < 1e-4, "{step}: moves on toward the target");
            assert!(lift >= 0.0);
            last = x;
            if step == 3 {
                assert!(lift > SMOKE_THROW_HAND_M, "arcs above the hand mid-flight: {lift}");
                assert!((p - 0.5).abs() < 1e-3);
            }
        }
        // The sub-tick lead moves it on smoothly between two ticks.
        flying.flight_secs = 0.5;
        let (a, ..) = smoke_throw_pose(&flying, 0.0).unwrap();
        let (b, ..) = smoke_throw_pose(&flying, 0.06).unwrap();
        let (c, ..) = smoke_throw_pose(&SmokeThrow { flight_secs: 0.375, ..flying }, 0.0).unwrap();
        assert!(a < b && b < c, "{a} < {b} < {c}");
        assert_eq!(smoke_canister_model(Some(Faction::Wehrmacht)), OrdnanceModel::Stielgranate);
        assert_eq!(smoke_canister_model(Some(Faction::British)), OrdnanceModel::Mk2);
    }
}
