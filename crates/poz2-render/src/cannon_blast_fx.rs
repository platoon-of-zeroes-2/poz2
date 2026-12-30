//! The blast of a tank's or an anti-tank gun's cannon: a short bright cone of flame ahead,
//! a jet out of each side of the muzzle brake, smoke rolling forward and up, and the ring of
//! dust or snow the pressure kicks off the ground under a low muzzle.

use bevy::prelude::*;

use crate::armor_strike_fx::{ArmorFx, HotFxAssets, spawn_flame_tongue};
use crate::graphics_presets::GraphicsQuality;
use crate::terrain::SurfaceMaterialKind;
use crate::{
    CombatVfxState, MapScopedEntity, PuffSpec, SharedAssets, SmokeTone, muzzle_brake_jets, muzzle_flash_bundle,
    spawn_volumetric_puff, spawn_volumetric_puff_with_mesh,
};

/// Smallest bore (mm) with a muzzle brake worth drawing: autocannon and the 45 mm have none.
const BRAKED_BORE_MM: f32 = 50.0;
/// Largest bore (mm) that keeps the small flash of an autocannon.
pub(crate) const SMALL_FLASH_BORE_MM: f32 = 40.0;
/// A muzzle higher than this (m) over the ground raises no dust.
pub(crate) const DUST_UNDER_M: f32 = 3.2;
/// Cannon a tick drawn in full; the rest draw as on low graphics.
pub(crate) const FULL_BLASTS_PER_TICK: usize = 6;

/// One cannon going off.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CannonBlast {
    pub(crate) muzzle: Vec3,
    /// Heading of the barrel, forward `(sin, cos)`.
    pub(crate) yaw: f32,
    pub(crate) ground: f32,
    pub(crate) surface: SurfaceMaterialKind,
    pub(crate) bore_mm: f32,
    /// Size against a 76 mm gun's ([`crate::cannon_smoke_scale_for`]).
    pub(crate) k: f32,
    pub(crate) quality: GraphicsQuality,
}

/// Length (m) and seconds of the flame ahead and of each side jet, for a gun of size `k`.
pub(crate) fn blast_flames(k: f32) -> [(f32, f32); 2] {
    [(2.9 * k, 0.075), (1.55 * k, 0.065)]
}

/// The tone and opacity of what a blast raises off this ground.
pub(crate) fn blast_dust(surface: SurfaceMaterialKind) -> (SmokeTone, f32) {
    match surface {
        SurfaceMaterialKind::Snow => (SmokeTone::CoolGray, 0.85),
        SurfaceMaterialKind::Water => (SmokeTone::CoolGray, 0.5),
        SurfaceMaterialKind::Mud => (SmokeTone::Dirt, 0.5),
        SurfaceMaterialKind::Grass => (SmokeTone::Dust, 0.45),
        SurfaceMaterialKind::Dirt | SurfaceMaterialKind::Stone => (SmokeTone::Dust, 0.75),
    }
}

pub(crate) fn spawn_cannon_blast(
    commands: &mut Commands,
    shared: &SharedAssets,
    hot: &HotFxAssets,
    vfx: &mut CombatVfxState,
    blast: &CannonBlast,
) {
    let CannonBlast { muzzle, yaw, ground, k, .. } = *blast;
    let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    let [(cone, cone_secs), (jet, jet_secs)] = blast_flames(k);
    let (smoke, billows) = match blast.quality {
        GraphicsQuality::UltraLow => (1, 0),
        GraphicsQuality::Low => (2, 0),
        GraphicsQuality::Medium => (3, 4),
        GraphicsQuality::High => (4, 6),
    };

    // Ahead: the white star at the bore and the longer orange flame it stands in.
    commands.spawn((
        muzzle_flash_bundle(shared, muzzle, fwd, crate::MUZZLE_FLASH_CANNON_M * k, vfx.next_f32()),
        ArmorFx::MuzzleCone,
        MapScopedEntity,
    ));
    spawn_flame_tongue(commands, hot, muzzle, fwd, cone, cone_secs, vfx.next_f32(), ArmorFx::MuzzleCone);

    if blast.bore_mm >= BRAKED_BORE_MM {
        for side in muzzle_brake_jets(yaw) {
            let dir = Vec3::new(side.x, 0.06, side.y).normalize();
            spawn_flame_tongue(commands, hot, muzzle, dir, jet, jet_secs, vfx.next_f32(), ArmorFx::BrakeJet);
            let gas = PuffSpec::new(SmokeTone::WarmGray, 0.8 + 0.3 * k, 0.25 * k, 1.35 * k)
                .vel(dir * 6.5 * k)
                .drag(4.0)
                .buoyancy(0.2)
                .fade_in(0.03)
                .opacity(0.5)
                .turbulence(0.2);
            let gas = spawn_volumetric_puff(commands, shared, muzzle + dir * 0.4 * k, gas, vfx.next_f32());
            commands.entity(gas).insert(ArmorFx::BarrelSmoke);
        }
    }

    // Smoke: the first puff is thrown farthest, the last hangs at the muzzle and rises.
    for i in 0..smoke {
        let back = i as f32 / smoke as f32;
        let sway = Vec3::new(vfx.next_f32() - 0.5, 0.0, vfx.next_f32() - 0.5) * 0.7;
        let puff = PuffSpec::new(SmokeTone::WarmGray, 1.3 + 0.5 * k + 0.7 * back, 0.38 * k, (1.7 + 0.7 * back) * k)
            .vel(fwd * (9.0 - 7.0 * back) * k + Vec3::Y * (0.4 + 0.5 * back) + sway)
            .drag(2.6)
            .buoyancy(0.35)
            .fade_in(0.05)
            .opacity(0.72 - 0.25 * back)
            .turbulence(0.3)
            .spin((vfx.next_f32() - 0.5) * 0.9);
        let puff = spawn_volumetric_puff(commands, shared, muzzle + fwd * 0.3 * k, puff, vfx.next_f32());
        commands.entity(puff).insert(ArmorFx::BarrelSmoke);
    }

    let height = muzzle.y - ground;
    if height > DUST_UNDER_M {
        return;
    }
    // The lower the muzzle, the harder the ground is hit.
    let press = 1.0 - 0.45 * (height / DUST_UNDER_M).clamp(0.0, 1.0);
    let (tone, opacity) = blast_dust(blast.surface);
    let under = Vec3::new(muzzle.x, ground, muzzle.z);
    let ring = PuffSpec::new(tone, 0.45 + 0.1 * k, 0.9 * k, 7.0 * k * press)
        .fade_in(0.02)
        .drag(0.0)
        .turbulence(0.0)
        .spin(0.0)
        .opacity(opacity * press)
        .flat();
    let ring = spawn_volumetric_puff_with_mesh(commands, shared, shared.shockwave_mesh.clone(), under + Vec3::Y * 0.15, ring, 0.2);
    commands.entity(ring).insert(ArmorFx::GroundRing);
    for i in 0..billows {
        let a = yaw + (i as f32 + 0.5 + 0.5 * vfx.next_f32()) / billows as f32 * std::f32::consts::TAU;
        let out = Vec3::new(a.sin(), 0.0, a.cos());
        let dust = PuffSpec::new(tone, 0.9 + 0.6 * vfx.next_f32(), 0.5 * k, 1.9 * k)
            .vel(out * 4.6 * k * press + Vec3::Y * 0.5)
            .buoyancy(0.1)
            .drag(2.0)
            .fade_in(0.05)
            .opacity(opacity * 0.7 * press);
        let dust = spawn_volumetric_puff(commands, shared, under + out * 0.6 * k + Vec3::Y * 0.25, dust, vfx.next_f32());
        commands.entity(dust).insert(ArmorFx::GroundDust);
    }
}
