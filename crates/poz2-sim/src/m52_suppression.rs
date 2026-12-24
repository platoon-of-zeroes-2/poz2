//! Milestone 52, Lane D: JD's playtest of suppression and grenades (BUG-080, BUG-081).
//!
//! * **Suppression builds round by round (BUG-081).** Every retail weapon authors
//!   `suppression.amount` (times its infantry `target_type_table` multiplier) per round,
//!   and a squad that is already suppressed or pinned takes only
//!   `target_suppressed_multipliers.suppression_multiplier` (0.5; the Maxim 0.65) or
//!   `target_pinned_multipliers.suppression_multiplier` (0.1) of each further round. The
//!   sim used to pour a hand-tuned 0.096/s (then 0.178/s once yellow) into every HMG
//!   target whatever the gun, which pinned a squad in the open in about 4 s; it now
//!   walks each burst round by round with [`burst_suppression`], so the state change
//!   mid-burst halves the rest of it, as retail does. An MG42 at 25 m now yellows a
//!   4-man squad in the open with its first burst and pins it on its third (about 7.5 s).
//! * **Recovery waits for the fight to end (BUG-081).** Retail `noncombat_delay` 7 s and
//!   `noncombat_recover_multiplier` 50 make a squad shake suppression off fast once it is
//!   out of combat. The sim started that clock on the last suppressing round only, so a
//!   squad still trading rifle fire, or still shooting back, got the 50x recovery the
//!   moment the MG reloaded or switched targets, and a pin vanished in about 2 s. The
//!   clock now restarts on any combat ([`noncombat_reference_tick`]).
//! * **Grenades burst on their retail fuse (BUG-080).** The live projectile
//!   `delay_detonate_time` is the ground fuse after landing: Grenadier rifle grenade 0.0
//!   (it bursts on impact, after a flight that grows with range:
//!   [`rifle_grenade_flight_secs`]), Guards RGD-33 1.25 (it shared the RG-42's 0.75),
//!   Paratrooper and Ranger Mk 2 (`aef_mk_2_frag_grenade_short_timer_mp`) 0.75 (they
//!   shared the Mk 2's 1.25) and the heavy Gammon bomb 3.3 (it had 1.25).
//!   [`crate::ActiveGrenade::shows_fuse_countdown`] tells the render which projectiles
//!   carry a countdown at all.
//! * **Blasts suppress (BUG-081 audit).** Every hand and rifle grenade, bundle and satchel
//!   authors `area_effect.suppression` 0.1 in every band, and the squad mortars `1.0 /
//!   0.75 / 0.5` (GrW 34 81 mm); the sim gave them none.
//!
//! Live values read from `AttribArchive.sga`, patch 4.0.24336.0; see `docs/bug-log.md`.

use crate::stats::WeaponStats;
use crate::{Squad, SuppressionStatus, SuppressionThresholds, advance_suppression_status};

/// Retail `area_effect.suppression` of every hand and rifle grenade, bundle and satchel
/// (`stielgranate_grenade_mp`, `mk2_mp`, `guard_troop_rgd_33_sleeved_mp`,
/// `grenadier_kar_98k_rifle_grenade_mp`, `panzer_grenadier_bundled_stielgranate_mp`,
/// `penal_troop_satchel_charge_at_skillshot_mp`): 0.1 near, mid and far. The Molotov and
/// incendiary grenades author 0.
pub const GRENADE_AREA_SUPPRESSION: f32 = 0.1;

/// Retail `projectile_ext/delay_detonate_time` of the heavy Gammon bomb
/// (`british_gammon_bomb_heavy`).
pub const GAMMON_HEAVY_DELAY_SECS: f32 = 3.3;
/// Hand frag flight (s) the sim uses for every thrown grenade over a 15 m throw.
pub const HAND_GRENADE_FLIGHT_SECS: f32 = 0.97;
/// Heavy Gammon bomb release-to-detonation (flight plus its 3.3 s ground fuse).
pub const GAMMON_HEAVY_FUSE_SECS: f32 = HAND_GRENADE_FLIGHT_SECS + GAMMON_HEAVY_DELAY_SECS;
/// Guards RGD-33 (`guard_troop_rgd_33_sleeved_mp`): `ready_aim_time` 0.125 + `fire/wind_up`
/// 0.125 (the RG-42 winds up for 0.25).
pub const RGD33_WINDUP_SECS: f32 = 0.25;

/// Retail Grenadier rifle grenade projectile (`grenadier_rifle_grenade`): `speed` 7,
/// `acceleration` 10, `artillery/speed_distance_multiplier` 0.3.
pub const RIFLE_GRENADE_SPEED: f32 = 7.0;
pub const RIFLE_GRENADE_ACCEL: f32 = 10.0;
pub const RIFLE_GRENADE_SPEED_PER_M: f32 = 0.3;

/// Seconds a Grenadier rifle grenade flies to a point `dist` m away: launched at
/// `speed + speed_distance_multiplier * dist` and accelerating at `acceleration`
/// (`d = v t + a t^2 / 2`), the same model the sim's 1.14 s at 22 m came from. It bursts
/// the moment it lands: the projectile's `delay_detonate_time` is 0.
pub fn rifle_grenade_flight_secs(dist: f32) -> f32 {
    let d = dist.max(0.5);
    let v = RIFLE_GRENADE_SPEED + RIFLE_GRENADE_SPEED_PER_M * d;
    let a = RIFLE_GRENADE_ACCEL;
    ((v * v + 2.0 * a * d).sqrt() - v) / a
}

/// Share of a round's suppression a squad in `status` still takes from `weapon`
/// (retail `target_suppressed_multipliers` / `target_pinned_multipliers`
/// `suppression_multiplier`).
pub fn state_suppression_mult(weapon: &WeaponStats, status: SuppressionStatus) -> f32 {
    match status {
        SuppressionStatus::Normal => 1.0,
        SuppressionStatus::Suppressed => weapon.target_suppressed_supp_mult,
        SuppressionStatus::Pinned => weapon.target_pinned_supp_mult,
    }
}

/// Suppression one burst of `rounds` lays on a squad at `level` / `status`, before its own
/// received-suppression modifier (`received_mult`, applied again by the receiver).
///
/// `per_round` is the round's suppression after cover, veterancy and bulletins. Each round
/// is scaled by the squad's state at that moment: 1 while normal, `suppressed_mult` once
/// yellow, `pinned_mult` once red, so a burst that suppresses a squad halfway through lays
/// only half as much for the rest of it.
#[allow(clippy::too_many_arguments)]
pub fn burst_suppression(
    level: f32,
    status: SuppressionStatus,
    thresholds: SuppressionThresholds,
    per_round: f32,
    rounds: u32,
    received_mult: f32,
    suppressed_mult: f32,
    pinned_mult: f32,
) -> f32 {
    if per_round <= 0.0 || rounds == 0 {
        return 0.0;
    }
    let recv = received_mult.max(0.0);
    let mut level = level.clamp(0.0, 1.0);
    let mut status = status;
    let mut total = 0.0f32;
    for _ in 0..rounds {
        let mult = match status {
            SuppressionStatus::Normal => 1.0,
            SuppressionStatus::Suppressed => suppressed_mult,
            SuppressionStatus::Pinned => pinned_mult,
        };
        let add = per_round * mult.max(0.0);
        total += add;
        level = (level + add * recv).min(1.0);
        status = advance_suppression_status(status, level, thresholds);
    }
    total
}

/// [`burst_suppression`] against `target` from `weapon`.
pub fn burst_suppression_on(
    target: &Squad,
    weapon: &WeaponStats,
    per_round: f32,
    rounds: u32,
) -> f32 {
    burst_suppression(
        target.suppression,
        target.suppression_status,
        target.suppression_thresholds,
        per_round,
        rounds,
        target.bulletin_mods.received_suppression
            * target.received_suppression_mult()
            * crate::m79::received_suppression_state_mult(target),
        weapon.target_suppressed_supp_mult,
        weapon.target_pinned_supp_mult,
    )
}

/// Suppression a blast lays `reach` m from its centre: the retail `[near, mid, far]`
/// bands at the blast profile's band distances, linear between them, `far` out to the
/// radius and nothing beyond.
pub fn blast_suppression_at(
    bands: [f32; 3],
    profile: &crate::stats::AoeProfile,
    reach: f32,
    radius: f32,
) -> f32 {
    let r = radius.max(0.01);
    if reach > r || bands[0] <= 0.0 {
        return 0.0;
    }
    let shaped = crate::stats::AoeProfile {
        mid_mult: bands[1] / bands[0],
        far_mult: bands[2] / bands[0],
        // The bands are suppression amounts already: the damage share at the centre is not theirs.
        near_mult: 1.0,
        ..*profile
    };
    bands[0] * shaped.falloff(reach, r)
}

/// Tick the retail noncombat recovery clock runs from: the squad's last suppressing hit,
/// or the last time it fired or was hurt, whichever is later. Retail grants the 50x
/// `noncombat_recover_multiplier` only once the squad has been out of combat for
/// `noncombat_delay`; a squad still trading fire is in combat.
pub fn noncombat_reference_tick(sq: &Squad) -> Option<u64> {
    [
        sq.last_suppression_hit_tick,
        sq.last_combat_tick,
        sq.last_damaged_tick,
    ]
    .into_iter()
    .flatten()
    .max()
}

/// The weapon whose `area_effect.suppression` bands and cover table a detonating
/// `payload` lays: a squad mortar's own weapon when it authors bands, or the retail
/// grenade profile ([`GRENADE_AREA_SUPPRESSION`] throughout, `tp_heavy` 0.1, `tp_light` 0.5,
/// garrison 0) for a squad's hand or rifle grenade, bundle or satchel. `None` for
/// Molotovs, incendiaries, off-map shells and blasts without a squad.
pub fn blast_suppression_weapon(
    payload: crate::GrenadePayload,
    is_mortar: bool,
    squad_weapon: Option<&WeaponStats>,
) -> Option<Box<WeaponStats>> {
    use crate::GrenadePayload as P;
    let weapon = squad_weapon?;
    if is_mortar {
        return (weapon.aoe_suppression[0] > 0.0).then(|| Box::new(weapon.clone()));
    }
    if !matches!(
        payload,
        P::Blast | P::BundleGrenade | P::RifleGrenade | P::SatchelCharge
    ) {
        return None;
    }
    let mut w = WeaponStats {
        aoe_suppression: [GRENADE_AREA_SUPPRESSION; 3],
        ..WeaponStats::default()
    };
    w.cover_table.heavy.suppression_multiplier = 0.1;
    w.cover_table.light.suppression_multiplier = 0.5;
    w.cover_table.garrison.suppression_multiplier = 0.0;
    Some(Box::new(w))
}
