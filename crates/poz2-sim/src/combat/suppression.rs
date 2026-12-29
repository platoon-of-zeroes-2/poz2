//! How suppression builds round by round, what is immune to it and how it recovers.
//!
//! * **Suppression recovery.** The live infantry `suppression` block: `recover_rate`
//!   0.008/s, cover multipliers open 0.75 / light 2.5 / heavy 5 / garrison 500, and the
//!   x50 noncombat bonus only 7 s after the last suppressing hit.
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
//! * **Blasts suppress (BUG-081 audit).** Every hand and rifle grenade, bundle and satchel
//!   authors `area_effect.suppression` 0.1 in every band, and the squad mortars `1.0 /
//!   0.75 / 0.5` (GrW 34 81 mm); the sim gave them none.
//! * **Retreat (BUG-446).** Retail `squad_retreat_ext` (Conscripts and Riflemen alike):
//!   `received_accuracy_modifier` x0.4, `received_suppression_squad_modifier` x0.0,
//!   `posture_speed_modifier` +2. No received damage, target size or blast modifier. The sim
//!   had the accuracy but still let suppression pile onto a retreating squad, which slowed
//!   it under fire into a pinned crawl and melted it.
//! * **Suppression beside the target (issue #78).** `weapon_bag/suppression`
//!   `nearby_suppression_radius` and `nearby_suppression_multiplier`: every enemy squad that
//!   close to what a gun fires at takes that share of each round, whoever fires (a machine gun
//!   team, a vehicle's main or secondary mount, a bunker, a flak emplacement, Attack Ground)
//!   and whether or not the gunner sees it ([`SimWorld::nearby_suppression`]).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{
    advance_suppression_status, CoverLevel, SimWorld, Squad, SquadRole, SuppressionStatus,
    SuppressionThresholds,
};
use crate::stats::WeaponStats;

/// Recovery multiplier for a squad in `cover` (re-exported for tests and tools).
pub fn suppression_recover_mult(cover: CoverLevel, garrisoned: bool) -> f32 {
    crate::suppression_cover_recover_mult(cover, garrisoned)
}

/// Retail `area_effect.suppression` of every hand and rifle grenade, bundle and satchel
/// (`stielgranate_grenade_mp`, `mk2_mp`, `guard_troop_rgd_33_sleeved_mp`,
/// `grenadier_kar_98k_rifle_grenade_mp`, `panzer_grenadier_bundled_stielgranate_mp`,
/// `penal_troop_satchel_charge_at_skillshot_mp`): 0.1 near, mid and far. The Molotov and
/// incendiary grenades author 0.
pub const GRENADE_AREA_SUPPRESSION: f32 = 0.1;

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
            * crate::combat::suppression::received_suppression_state_mult(target),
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

// ---- BUG-235: mortars do not suppress ------------------------------------------------------

/// Whether a detonating shell came from a mortar (a squad mortar, a mortar pit, a mortar
/// half-track): retail `m1_81mm_mortar_team_mp`, `grw34_81mm_mortar_mp` and the other
/// mortar weapons author no `suppression/amount`, only `area_effect/suppression`
/// multipliers (1.0 / 0.75 / 0.5) of that zero, so their shells suppress no one (BUG-235).
/// Rocket artillery (`is_mortar` in the sim's sense too) keeps its own authored amount.
pub fn is_mortar_shell(is_mortar: bool, role: crate::SquadRole, name: &str) -> bool {
    if role == crate::SquadRole::Mortar {
        return true;
    }
    is_mortar
        && role != crate::SquadRole::RocketArtillery
        && name.to_ascii_lowercase().contains("mortar")
}

/// BUG-446: retail `squad_retreat_ext` `received_suppression_squad_modifier` (x0.0).
pub const RETREAT_RECEIVED_SUPPRESSION_MULT: f32 = 0.0;

/// Crewed guns that are not AT guns and that retail never suppresses (`squad_ext`
/// `can_be_suppressed` false): the infantry support guns, the heavy howitzers, the
/// 25-pounder, the Land Mattress, the Bofors and the British mortar emplacement. Every HMG
/// and every squad mortar, the HM-120 included, authors `can_be_suppressed` true.
const UNSUPPRESSED_GUN_SQUADS: &[&str] = &[
    "le_ig_18",
    "leig",
    "pack_howitzer",
    "lefh_18",
    "lefh18",
    "ml-20",
    "ml_20",
    "b-4_203",
    "b4_203",
    "25_pdr",
    "25pdr",
    "25_pounder",
    "land_mattress",
    "bofors",
    "brit_3_inch_mortar_team",
];

/// A crewed field gun: a howitzer, infantry gun, rocket battery or emplaced gun whose crew
/// serves it from behind a carriage or in a pit. The sim files them under
/// [`SquadRole::Mortar`] (some army lists under [`SquadRole::MachineGun`]), so the squad
/// blueprint tells them from the mortar and machine gun teams.
pub fn is_field_gun(sq: &Squad) -> bool {
    if sq.role.is_vehicle() || sq.role == SquadRole::AtGun {
        return false;
    }
    let squad = sq.retail_squad.to_ascii_lowercase();
    UNSUPPRESSED_GUN_SQUADS.iter().any(|k| squad.contains(k))
}

/// BUG-447: a squad retail never suppresses: vehicles (`can_be_suppressed` false on every
/// vehicle squad), every AT gun crew and every field gun crew ([`is_field_gun`]).
pub fn immune_to_suppression(sq: &Squad) -> bool {
    sq.role.is_vehicle() || sq.role == SquadRole::AtGun || is_field_gun(sq)
}

/// BUG-446/447: multiplier on suppression `sq` receives from its retreat and its kind.
pub fn received_suppression_state_mult(sq: &Squad) -> f32 {
    if immune_to_suppression(sq) {
        0.0
    } else if sq.retreating {
        RETREAT_RECEIVED_SUPPRESSION_MULT
    } else {
        1.0
    }
}

/// One burst's suppression before anybody's cover or state.
pub(crate) struct SuppressionBurst<'a> {
    pub weapon: &'a WeaponStats,
    /// Per round, after the shooter's veterancy, upgrades and bulletins; cover is not in it.
    pub per_round: f32,
    pub rounds: u32,
    pub team: crate::TeamId,
    /// Where it is fired from: a squad's cover counts against this side.
    pub from: (f32, f32),
}

impl SimWorld {
    /// `share` of burst `b` as `sq` takes it: its cover, its state, round by round.
    pub(crate) fn suppression_share_on(
        &self,
        b: &SuppressionBurst<'_>,
        sq: &Squad,
        share: f32,
    ) -> f32 {
        let (cover, negative) = self.cover_against_shot(sq, b.from.0, b.from.1, b.weapon.point_blank);
        let (_, _, cover_mult) =
            b.weapon
                .received_cover_mods_on(sq.garrisoned_in.is_some(), cover, negative);
        burst_suppression_on(sq, b.weapon, b.per_round * share * cover_mult, b.rounds)
    }

    /// What burst `b`, aimed at `at`, lays on the enemy squads beside its target (`skip`).
    /// Fog of war does not matter (issue #78; retail's `suppression` block has no field for
    /// it), nor does what the target is: a vehicle or a house takes none itself.
    pub(crate) fn nearby_suppression(
        &self,
        b: &SuppressionBurst<'_>,
        at: (f32, f32),
        skip: &[crate::SquadId],
    ) -> Vec<(crate::SquadId, f32)> {
        let radius = b.weapon.nearby_suppression_radius;
        let share = b.weapon.nearby_suppression_mult;
        if b.per_round <= 0.0 || b.rounds == 0 || radius <= 0.0 || share <= 0.0 {
            return Vec::new();
        }
        self.squads
            .values()
            .filter(|s| {
                s.team != b.team
                    && s.models > 0
                    && s.boarded_in.is_none()
                    && !skip.contains(&s.id)
                    && received_suppression_state_mult(s) > 0.0
                    && crate::dist_sq(at.0, at.1, s.x, s.z) <= radius * radius
            })
            .map(|s| (s.id, self.suppression_share_on(b, s, share)))
            .filter(|&(_, amount)| amount > 0.0)
            .collect()
    }

    /// Lay suppression straight onto squads (a gun outside `step_combat`'s damage list).
    pub(crate) fn receive_suppression_hits(&mut self, hits: Vec<(crate::SquadId, f32)>) {
        let tick = self.tick;
        for (id, amount) in hits {
            if let Some(s) = self.squads.get_mut(&id) {
                s.receive_suppression(amount, tick);
            }
        }
    }

    /// BUG-447: suppression set straight onto an immune squad (an ability, a legacy path)
    /// never sticks.
    pub(crate) fn m79_clear_immune_suppression(&mut self) {
        for sq in self.squads.values_mut() {
            if immune_to_suppression(sq)
                && (sq.suppression > 0.0 || sq.suppression_status != SuppressionStatus::Normal)
            {
                sq.suppression = 0.0;
                sq.refresh_suppression_status();
            }
        }
    }
}
