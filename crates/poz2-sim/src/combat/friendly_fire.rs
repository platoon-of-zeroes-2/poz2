//! How much of a blast friends take.
//!
//! * **BUG-103** retail `area_effect/damage_friendly` bands per explosive
//!   ([`RETAIL_FRIENDLY_FIRE`]); the demolition charge deals its full blast to everyone.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{*, SimWorld};
use crate::combat::ordnance_classes::has_any;

/// Retail `damage_friendly` (weapon `damage_friendly`, near value) by weapon family:
/// mortars and howitzers (`m1_81mm`, `m7b1_priest`): 0.025; tank and AT cannon shells
/// (`t34_76mm`, `brummbar`): 0.5; hand grenades, satchels and demolition charges
/// (`molotov_cocktail_weapon_mp`, `engineer_demoliion_mp`): 0.25; lingering fire
/// (`molotov_cocktail_dotdamage_mp`): 0.2.
pub const FRIENDLY_FIRE_INDIRECT: f32 = 0.025;
pub const FRIENDLY_FIRE_CANNON: f32 = 0.5;
pub const FRIENDLY_FIRE_EXPLOSIVE: f32 = 0.25;
pub const FRIENDLY_FIRE_FLAME: f32 = 0.2;

/// Retail `damage_friendly` share a blast or fire from `source` deals to its own side.
pub(crate) fn friendly_fire_mult(source: &DamageSource) -> f32 {
    if source.is_mortar || matches!(source.role, SquadRole::Mortar | SquadRole::RocketArtillery) {
        FRIENDLY_FIRE_INDIRECT
    } else if source.role.is_vehicle() || source.role == SquadRole::AtGun {
        FRIENDLY_FIRE_CANNON
    } else {
        FRIENDLY_FIRE_EXPLOSIVE
    }
}

// =======================================================================================
// BUG-103: retail friendly-fire bands
// =======================================================================================

/// Retail `area_effect/damage_friendly` near / mid / far: the share of a blast the firer's
/// own side takes at each `area_effect/distance` band (the same bands as the damage).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FriendlyFireBands {
    pub near: f32,
    pub mid: f32,
    pub far: f32,
}

impl FriendlyFireBands {
    pub const fn flat(v: f32) -> Self {
        Self {
            near: v,
            mid: v,
            far: v,
        }
    }

    /// `near` beside the burst, falling off as `profile` does: for a weapon whose own bands
    /// are not at hand.
    pub fn falling_off(near: f32, profile: &crate::stats::AoeProfile) -> Self {
        Self {
            near,
            mid: near * profile.mid_mult,
            far: near * profile.far_mult,
        }
    }

    /// What the blast `profile` deals its own side: the same distances, with these shares in
    /// place of `area_effect/damage`.
    ///
    /// In place of, not on top of: the tank and AT guns author exactly half of their damage at
    /// every band, white phosphorus and the scuttling charges exactly their damage. The sim
    /// multiplied the two, so a rifle grenade that burst beside its own side did a fraction of
    /// the share its file gives them.
    pub fn profile(&self, profile: &crate::stats::AoeProfile) -> crate::stats::AoeProfile {
        let share = |v: f32| if self.near > 0.0 { v / self.near } else { 0.0 };
        crate::stats::AoeProfile {
            near_mult: self.near,
            mid_mult: share(self.mid),
            far_mult: share(self.far),
            ..*profile
        }
    }
}

/// JD's M55 rule: a demolition charge's blast hurts everyone in it at full strength, the
/// planter's own men too. Retail `engineer_demoliion_mp` authors `damage_friendly` 0.25 at
/// every band, but JD's playtest rules the charge is the indiscriminate explosive he
/// remembers from the retail game.
/// It is the damage everybody takes, whatever the distance, not a share in its place.
pub const DEMOLITION_FRIENDLY_FIRE: FriendlyFireBands = FriendlyFireBands::flat(1.0);

/// The squad whose satchel is not the Penal Battalion's
/// ([`GrenadePayload::retail_weapon`]), and its weapon: it hurts its own side less.
pub(crate) const ASSAULT_SATCHEL: (&str, &str) =
    ("urban_assault_panzer_grenadier_squad_mp", "urban_assault_satchel_charge_mp");

/// Retail `damage_friendly` of the explosives the sim names, matched on the blast's source
/// name (`(keys, weapon stem, bands)`; first match wins). `air_strikes_and_vaulting_tests` reads every
/// weapon stem live.
pub const RETAIL_FRIENDLY_FIRE: &[(&[&str], &str, FriendlyFireBands)] = &[
    (&["teller"], "teller_mine_mp", FriendlyFireBands::flat(1.0)),
    (
        &["riegel"],
        "axis_riegel_43_mine_mp",
        FriendlyFireBands::flat(1.0),
    ),
    (
        &["s-mine", "smine", "schu"],
        "axis_mine_anti_personnel_mp",
        FriendlyFireBands::flat(1.0),
    ),
    (
        &["m6 ", "m6_", "m20"],
        "m20_m6_mine_mp",
        FriendlyFireBands::flat(1.0),
    ),
    (
        &[" mine", "mine ", "_mine", "mine_"],
        "axis_mine_mp",
        FriendlyFireBands::flat(1.0),
    ),
    (
        &["heavy gammon"],
        "tommy_gammon_bomb_heavy",
        FriendlyFireBands {
            near: 0.5,
            mid: 0.5,
            far: 0.25,
        },
    ),
    (
        &["gammon"],
        "tommy_gammon_bomb_medium",
        FriendlyFireBands::flat(0.25),
    ),
    (
        &["satchel"],
        "penal_troop_satchel_charge_mp",
        FriendlyFireBands::flat(0.25),
    ),
    (
        &[
            "lee-enfield rifle grenade",
            "lee enfield",
            "no. 68",
            "no.68",
        ],
        "lee_enfield_rifle_grenade_mp",
        FriendlyFireBands {
            near: 1.0,
            mid: 0.625,
            far: 0.15,
        },
    ),
    (
        &["rifle grenade"],
        "grenadier_kar_98k_rifle_grenade_mp",
        FriendlyFireBands::flat(0.25),
    ),
    (
        &["bundle"],
        "panzer_grenadier_bundled_stielgranate_mp",
        FriendlyFireBands::flat(0.25),
    ),
    (
        &["molotov"],
        "molotov_cocktail_weapon_mp",
        FriendlyFireBands::flat(0.25),
    ),
    (&["grenade"], "mk2_mp", FriendlyFireBands::flat(0.25)),
    (
        &["isu-152", "isu152"],
        "isu152_ml-20s_152mm_howitzer_gun_mp",
        FriendlyFireBands {
            near: 0.5,
            mid: 0.075,
            far: 0.025,
        },
    ),
    (
        &["katyusha", "kaytusha", "bm-13"],
        "katyusha_bm_13_16_rocket_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["walking stuka", "wurfrahmen"],
        "walking_stuka_rockets_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["panzerwerfer", "nebel"],
        "panzerwerfer_rockets_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["calliope"],
        "t34_calliope_rocket_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["mattress"],
        "land_mattress_60lb_rocket_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["b-4", "203"],
        "203mm_b-4_barrage_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["ml-20", "ml_20", "m-30", "152"],
        "152mm_m-30_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["lefh", "le_fh", "105mm howitzer", "lefh 18"],
        "howitzer_105mm_gun_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["priest"],
        "m7b1_priest_m2a1_105mm_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["sexton", "25-pounder", "25 pounder"],
        "sexton_spg_25_pounder_mp",
        FriendlyFireBands::flat(0.025),
    ),
    (
        &["mortar"],
        "grw34_81mm_mortar_mp",
        FriendlyFireBands::flat(0.025),
    ),
];

/// The retail bands the blast pipeline applies by name, where the sim's role rule
/// ([`crate::construction::construction_orders`]: indirect 0.025, cannon 0.5, other explosives 0.25) is wrong: the
/// demolition charge (JD's full 1.0), mines (1.0), the heavy Gammon bomb (0.5 / 0.5 / 0.25)
/// and the Lee-Enfield rifle grenade (1.0 / 0.625 / 0.15).
pub fn banded_friendly_fire_override(source_name: &str) -> Option<FriendlyFireBands> {
    let n = source_name.to_ascii_lowercase();
    if has_any(&n, &["demolition", "demoliion"]) {
        return Some(DEMOLITION_FRIENDLY_FIRE);
    }
    if has_any(
        &n,
        &[
            " mine",
            "mine ",
            "_mine",
            "mine_",
            "teller",
            "riegel",
            "heavy gammon",
            "lee-enfield",
            "lee enfield",
        ],
    ) {
        return retail_friendly_fire_for(&n);
    }
    None
}

/// The retail friendly-fire bands of a blast named `source_name`, if the sim knows them.
pub fn retail_friendly_fire_for(source_name: &str) -> Option<FriendlyFireBands> {
    let n = source_name.to_ascii_lowercase();
    if has_any(&n, &["demolition", "demoliion"]) {
        return Some(DEMOLITION_FRIENDLY_FIRE);
    }
    RETAIL_FRIENDLY_FIRE
        .iter()
        .find(|(keys, _, _)| has_any(&n, keys))
        .map(|&(_, _, b)| b)
}

impl From<[f32; 3]> for FriendlyFireBands {
    fn from([near, mid, far]: [f32; 3]) -> Self {
        Self { near, mid, far }
    }
}

impl SimWorld {
    /// What a grenade or charge `payload` thrown by `source` deals its own side by its file.
    /// `None` where a rule by name goes first or no file was read.
    pub(crate) fn thrown_friendly_fire(
        &self,
        payload: GrenadePayload,
        source: &DamageSource,
    ) -> Option<FriendlyFireBands> {
        if banded_friendly_fire_override(&source.name).is_some() {
            return None;
        }
        if source.is_mortar {
            let gun = self.squads.get(&source.squad_id?)?;
            return gun.weapon.aoe_friendly.map(Into::into);
        }
        Some(self.stats.thrown_weapons.get(payload.retail_weapon()?)?.friendly.into())
    }

    // -----------------------------------------------------------------------------------
    // BUG-103
    // -----------------------------------------------------------------------------------

    /// Friendly-fire bands of grenade `grenade_id` (an air strike's round), taken off the
    /// table as it goes off.
    pub(crate) fn m55_take_grenade_ff(&mut self, grenade_id: u32) -> Option<FriendlyFireBands> {
        self.m55.grenade_ff.remove(&grenade_id)
    }
}

/// Retail `tommy_gammon_bomb_heavy` `damage_friendly` by distance band (BUG-080): half
/// damage to the thrower's own side near and mid, a quarter at the edge.
pub const HEAVY_GAMMON_FRIENDLY_FIRE: crate::combat::friendly_fire::FriendlyFireBands =
    crate::combat::friendly_fire::FriendlyFireBands {
        near: 0.5,
        mid: 0.5,
        far: 0.25,
    };
