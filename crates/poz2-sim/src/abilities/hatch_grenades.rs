//! The grenade a Churchill's crew throws out of its hatch.
//!
//! Retail numbers come from `AttribArchive.sga`: ability `churchill_crew_grenade_targeted`,
//! weapon `churchill_crew_grenades`, projectile `british_churchill_defensive_grenade`. Cost,
//! recharge, range and damage (20 munitions, 22 s, 15 m, 80) come with the ability; the shape
//! of the burst and the fuse are here. It used to burst as any squad's hand grenade: radius 4,
//! 1.25 s on the ground, and three quarters of its damage in the middle band.

use crate::combat::friendly_fire::FriendlyFireBands;
use crate::stats::AoeProfile;

/// Retail `delay_detonate_time` of the projectile: seconds on the ground.
pub const HATCH_GRENADE_DELAY_SECS: f32 = 1.5;
/// Release to burst: the flight of any hand grenade, then the fuse.
pub const HATCH_GRENADE_FUSE_SECS: f32 = 0.97 + HATCH_GRENADE_DELAY_SECS;
/// Retail `area_effect.area_info.radius`.
pub const HATCH_GRENADE_RADIUS: f32 = 4.5;
/// Retail `area_effect`: `distance` 1.25 / 2.5 / 3.75, `damage` 1 / 0.35 / 0.25.
pub const HATCH_GRENADE_BANDS: AoeProfile = AoeProfile {
    near_frac: 1.25 / HATCH_GRENADE_RADIUS,
    mid_frac: 2.5 / HATCH_GRENADE_RADIUS,
    far_frac: 3.75 / HATCH_GRENADE_RADIUS,
    near_mult: 1.0,
    mid_mult: 0.35,
    far_mult: 0.25,
    max_members: -1,
};
/// Retail `area_effect.damage_friendly`: next to nothing past the first metres, which is what
/// lets the crew clear infantry off its own escort.
pub const HATCH_GRENADE_FRIENDLY_FIRE: FriendlyFireBands = FriendlyFireBands {
    near: 0.5,
    mid: 0.075,
    far: 0.025,
};

impl crate::ActiveGrenade {
    /// Whether a Churchill's crew threw this grenade: a hand grenade on its fuse.
    pub fn is_hatch_grenade(&self) -> bool {
        self.payload == crate::GrenadePayload::Blast
            && !self.source_mortar
            && self.source_role.is_vehicle()
            && (self.fuse_total - HATCH_GRENADE_FUSE_SECS).abs() < 0.02
    }
}
