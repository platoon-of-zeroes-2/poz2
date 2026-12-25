//! Propaganda shells and called-in smoke screens in the air, and the leaflets that come
//! down after them.
//!
//! The sim keeps these shells only as a place and a time ([`loose_shells`]), so nothing drew
//! them: smoke grew out of bare ground, and enemy infantry broke and ran from something
//! nobody could see. Each now falls like every other round from beyond the map. A propaganda
//! shell opens nine metres up in a grey puff (`artillery_propaganda`), and its sheets tumble
//! down and litter the ground for a while.

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_sim::SimWorld;

use crate::battle_fx::{self, ExplosionFxAssets};
use crate::munitions::{Munition, munition_fx_recipe};
use crate::rounds_in_flight::{KitShell, LooseShell, loose_shells};
use crate::{
    CombatVfxState, MapScopedEntity, PuffSpec, SharedAssets, SimPoseInterpolation, SimResource, SmokeTone,
    ordnance_models, pov_team, projectile_seen, spawn_volumetric_puff,
};

/// Sheets one shell scatters.
const LEAFLETS_PER_SHELL: usize = 34;
/// Drawn size (m). A real sheet is 0.21 m long, a speck from the camera's height.
const LEAFLET_SIZE_M: Vec2 = Vec2::new(0.42, 0.30);
/// Seconds a sheet lies on the ground, and takes to go.
const LEAFLET_LITTER_SECS: f32 = 14.0;
const LEAFLET_FADE_SECS: f32 = 1.5;
/// Speed (m/s) a sheet of paper settles at.
const LEAFLET_SINK_MPS: f32 = 1.5;
/// How fast the burst's push dies away (1/s).
const LEAFLET_DRAG: f32 = 2.2;
/// Height (m) a sheet lies at, clear of the ground's own surface.
const LEAFLET_LIE_M: f32 = 0.05;

/// One sheet, flat on `XZ`, seen from both sides.
pub(crate) fn leaflet_mesh() -> Mesh {
    Plane3d::default().mesh().size(LEAFLET_SIZE_M.x, LEAFLET_SIZE_M.y).into()
}

/// A sheet of propaganda on its way down, then on the ground.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct Leaflet {
    vel: Vec3,
    /// 0..1: how it turns and sways.
    seed: f32,
    age: f32,
    /// Seconds on the ground.
    lying: Option<f32>,
}

impl Leaflet {
    /// Fall for `dt` from `pos`. Returns where it is and how it is turned.
    fn flutter(&mut self, pos: Vec3, dt: f32) -> (Vec3, Quat) {
        self.age += dt;
        let (t, s) = (self.age, self.seed);
        // The push of the burst dies away and it settles at its own speed, faster edge-on.
        let settle = Vec3::new(0.35, -LEAFLET_SINK_MPS * (1.0 + 0.3 * (t * 3.1 + s * 9.0).sin()), 0.2);
        self.vel += (settle - self.vel) * (1.0 - (-LEAFLET_DRAG * dt).exp());
        let turn = s * std::f32::consts::TAU;
        let side = Vec3::new(turn.cos(), 0.0, turn.sin());
        let sway = side * (0.9 * (t * 2.7 + s * 11.0).cos());
        let rot = Quat::from_euler(
            EulerRot::YXZ,
            turn + t * (0.8 + s),
            0.9 * (t * 3.1 + s * 9.0).sin(),
            0.7 * (t * 2.3 + s * 5.0).cos(),
        );
        (pos + (self.vel + sway) * dt, rot)
    }

    /// How it lies once it is down: nearly flat, turned any way.
    fn at_rest(&self) -> Quat {
        let turn = self.seed * std::f32::consts::TAU + self.age * (0.8 + self.seed);
        Quat::from_euler(EulerRot::YXZ, turn, 0.06 * (self.seed * 9.0).sin(), 0.05 * (self.seed * 5.0).cos())
    }
}

/// The body of a shell [`sync_loose_shells`] flies.
#[derive(Component)]
pub(crate) struct LooseShellVisual;

pub(crate) struct LooseTrack {
    shell: LooseShell,
    body: KitShell,
}

/// Fly every loose shell, and open the propaganda shells that have arrived.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn sync_loose_shells(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    shared: Res<SharedAssets>,
    mut vfx: ResMut<CombatVfxState>,
    mut tracks: Local<HashMap<(u32, u32), LooseTrack>>,
    mut bodies: Query<(&mut Transform, &mut Visibility), With<LooseShellVisual>>,
    (interp, ordnance, m55fx): (
        Option<Res<SimPoseInterpolation>>,
        Option<Res<ordnance_models::OrdnanceArt>>,
        Option<Res<ExplosionFxAssets>>,
    ),
) {
    let world = &sim.world;
    let shells = loose_shells(world);
    if shells.is_empty() && tracks.is_empty() {
        return;
    }
    let lead = interp.map_or(0.0, |i| i.ordnance_lead);
    let viewer = pov_team(sim.fog_pov);
    let now = time.elapsed_secs();
    for s in &shells {
        let track = tracks.entry(s.key()).or_insert_with(|| {
            let art = (ordnance.as_deref(), m55fx.as_deref());
            let body = KitShell::call_in(&mut commands, world, &shared, art, s);
            commands.entity(body.entity).insert((LooseShellVisual, MapScopedEntity));
            LooseTrack { shell: *s, body }
        });
        track.shell = *s;
        if let Ok((mut tf, mut vis)) = bodies.get_mut(track.body.entity) {
            track.body.fly(&mut commands, world, viewer, &shared, s.secs - lead, now, &mut tf, &mut vis);
        }
    }
    tracks.retain(|key, t| {
        if shells.iter().any(|s| s.key() == *key) {
            return true;
        }
        if let Some(e) = commands.get_entity(t.body.entity) {
            e.despawn_recursive();
        }
        let s = t.shell;
        // Gone while still high up: its match is over, or a replay was rewound.
        let arrived = s.secs < 0.3;
        if arrived && s.munition == Munition::Propaganda && projectile_seen(world, viewer, s.team, s.x, s.z) {
            burst_leaflets(&mut commands, &shared, &mut vfx, m55fx.as_deref(), world, (s.x, s.z));
        }
        false
    });
}

/// A propaganda shell opening over `(x, z)`: the puff of its bursting charge, and its sheets.
fn burst_leaflets(
    commands: &mut Commands,
    shared: &SharedAssets,
    vfx: &mut CombatVfxState,
    fx: Option<&ExplosionFxAssets>,
    world: &SimWorld,
    (x, z): (f32, f32),
) {
    let ground = Vec3::new(x, world.height_at(x, z), z);
    let at = ground + Vec3::Y * Munition::Propaganda.spec().burst_m;
    if let Some(fx) = fx {
        battle_fx::spawn_explosion_fx(commands, fx, shared, vfx, ground, &munition_fx_recipe(Munition::Propaganda, false));
    }
    for _ in 0..7 {
        let out = Vec3::new(vfx.next_f32() - 0.5, vfx.next_f32() * 0.5, vfx.next_f32() - 0.5) * 2.0;
        let spec = PuffSpec::new(SmokeTone::CoolGray, 2.6 + 1.4 * vfx.next_f32(), 0.7, 3.0)
            .vel(out * 1.6)
            .buoyancy(0.1)
            .drag(1.2)
            .fade_in(0.04)
            .opacity(0.7)
            .turbulence(0.3)
            .spin((vfx.next_f32() - 0.5) * 0.8);
        spawn_volumetric_puff(commands, shared, at + out * 0.3, spec, vfx.next_f32());
    }
    for k in 0..LEAFLETS_PER_SHELL {
        let turn = (k as f32 + vfx.next_f32()) / LEAFLETS_PER_SHELL as f32 * std::f32::consts::TAU;
        let out = 2.0 + 9.0 * vfx.next_f32();
        let vel = Vec3::new(turn.cos() * out, 3.5 * vfx.next_f32() - 0.5, turn.sin() * out);
        let mut sheet = Leaflet { vel, seed: vfx.next_f32(), age: 0.0, lying: None };
        let (pos, rot) = sheet.flutter(at + vel * 0.03, 0.0);
        commands.spawn((
            Mesh3d(shared.leaflet_mesh.clone()),
            MeshMaterial3d(shared.mat_leaflet.clone()),
            Transform::from_translation(pos).with_rotation(rot),
            bevy::pbr::NotShadowCaster,
            sheet,
            MapScopedEntity,
        ));
    }
}

/// Flutter the sheets down, let them lie, and clear them away.
pub(crate) fn flutter_leaflets(
    mut commands: Commands,
    time: Res<Time>,
    sim: Res<SimResource>,
    mut sheets: Query<(Entity, &mut Leaflet, &mut Transform)>,
) {
    let dt = if sim.paused { 0.0 } else { time.delta_secs().clamp(0.0, 0.06) };
    if dt <= 0.0 {
        return;
    }
    for (ent, mut sheet, mut tf) in &mut sheets {
        if let Some(lying) = &mut sheet.lying {
            *lying += dt;
            let going = (*lying - LEAFLET_LITTER_SECS) / LEAFLET_FADE_SECS;
            if going >= 1.0 {
                commands.entity(ent).despawn();
            } else if going > 0.0 {
                tf.scale = Vec3::splat(1.0 - going);
            }
            continue;
        }
        let (pos, rot) = sheet.flutter(tf.translation, dt);
        let ground = sim.world.height_at(pos.x, pos.z) + LEAFLET_LIE_M;
        if pos.y <= ground {
            tf.translation = pos.with_y(ground);
            tf.rotation = sheet.at_rest();
            sheet.lying = Some(0.0);
        } else {
            tf.translation = pos;
            tf.rotation = rot;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet drifts down smoothly in a few seconds and lands near where its shell opened.
    #[test]
    fn a_leaflet_flutters_down_without_a_jump() {
        for k in 0..40 {
            let seed = k as f32 / 40.0;
            let out = 2.0 + 9.0 * seed;
            let mut sheet =
                Leaflet { vel: Vec3::new(out, 3.0 * seed, 0.0), seed, age: 0.0, lying: None };
            let (mut pos, mut secs) = (Vec3::new(0.0, 9.0, 0.0), 0.0f32);
            let dt = 1.0 / 60.0;
            while pos.y > LEAFLET_LIE_M {
                let (next, _) = sheet.flutter(pos, dt);
                let step = next.distance(pos);
                assert!(step < 0.25, "seed {seed}: {step} m in one frame");
                pos = next;
                secs += dt;
                assert!(secs < 12.0, "seed {seed} never lands");
            }
            assert!((3.0..10.0).contains(&secs), "seed {seed}: down in {secs} s");
            assert!(pos.with_y(0.0).length() < 14.0, "seed {seed}: blown to {pos}");
            // Nearly flat on the ground: its upper face still looks up.
            assert!((sheet.at_rest() * Vec3::Y).y > 0.98);
        }
    }

    /// The same fall whatever the frame rate, near enough.
    #[test]
    fn leaflets_fall_alike_at_any_frame_rate() {
        let fall = |fps: f32| {
            let mut sheet = Leaflet { vel: Vec3::new(5.0, 1.0, 2.0), seed: 0.3, age: 0.0, lying: None };
            let mut pos = Vec3::new(0.0, 9.0, 0.0);
            for _ in 0..(3.0 * fps) as u32 {
                pos = sheet.flutter(pos, 1.0 / fps).0;
            }
            pos
        };
        assert!(fall(30.0).distance(fall(144.0)) < 0.35, "{} against {}", fall(30.0), fall(144.0));
    }
}
