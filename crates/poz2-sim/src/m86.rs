//! Milestone 86 lane 4: what a squad is busy with, and what its retail blueprint gives it all
//! the time.
//!
//! * **Working men are easy targets (BUG-623, BUG-624).** Retail hangs a modifier on whoever
//!   builds (`squad_engineer_ext/in_construction_actions`), engineers and line infantry alike:
//!   most squads take received accuracy x2, Combat Engineers, Rangers, Rear Echelon and the
//!   Partisans received damage x2 instead, and a few nothing. Every repair and salvage ability
//!   (`start_self_actions`) says x3 / x3 and `disable_combat`; planting a trap and cutting wire
//!   say x2 / x3. The sim knew only the wire.
//! * **Retreat (BUG-625).** `squad_retreat_ext` is x0.4 for riflemen and machine guns but x0.5
//!   for the crews of guns and light mortars.
//! * **Passives (BUG-626 to BUG-628).** `squad_action_apply_ext` and the entity's
//!   `action_apply_ext`: exposed gun crews, snipers against men who run, Ostruppen out of
//!   cover, men who mend out of combat, tanks that fire on the move.
//! * **Home (BUG-638).** The US ambulance is "Fortified": it takes less damage in a base
//!   sector of its own team.
//! * **Eyes and flags (BUG-633, BUG-634).** Officers and pathfinders see farther than their
//!   men; two scout cars take ground on their own.
//! * **Doors (BUG-629, BUG-630).** A squad leaves a house through one door, a man every
//!   `hold_ext/unload_seconds`, and not through a door shut by barbed wire.
//! * **Attack Ground (BUG-631).** A shell strikes the hedgerow it flies into.
//!
//! `live_the_archive_says_what_m86_says` holds every table here to the installed game.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::m70_crush::GroundBox;
use crate::stats::VetRankModifiers;
use crate::{
    CoverLevel, FieldDefenseKind, SIM_DT, SIM_TICK_HZ, SimWorld, Squad, SquadId, TickerKind,
    WorldBuilding, dist_sq,
};

// ---------------------------------------------------------------------------------------
// The tables
// ---------------------------------------------------------------------------------------

/// Squads whose `in_construction_actions` double received accuracy.
pub const BUILD_ACCURACY_2: &[&str] = &[
    "assault_engineer_squad_5_man_mp",
    "assault_engineer_squad_mp",
    "paratrooper_combat_group_squad_mp",
    "paratrooper_squad_mp",
    "paratrooper_squad_support_mp",
    "riflemen_cavalry_squad_mp",
    "riflemen_squad_mp",
    "riflemen_squad_veteran_mp",
    "commando_squad_mp",
    "commando_squad_piat_mp",
    "infiltration_commando_squad_mp",
    "sapper_squad_demolition_mp",
    "sapper_squad_mp",
    "sapper_squad_recovery_mp",
    "tommy_squad_assault_mp",
    "tommy_squad_mp",
    "tommy_squad_raid_mp",
    "tommy_squad_recon_mp",
    "tommy_squad_tank_hunter_mp",
    "avre_vehicle_crew_squad_mp",
    "assault_grenadier_squad_mp",
    "grenadier_squad_mg42lmg_mp",
    "grenadier_squad_mp",
    "jaeger_officer_squad_mp",
    "panzer_grenadier_squad_mp",
    "hack_invisi_pioneer_squad_mp",
    "pioneer_squad_mp",
    "conscript_squad_mp",
    "guards_airbourne_mp",
    "penal_battalion_mp",
    "assault_pioneer_squad_mp",
    "fallschirmjager_squad_mp",
    "volksgrenadier_squad_mp",
];
/// The flamethrower section carries that modifier twice.
pub const BUILD_ACCURACY_4: &[&str] = &["tommy_squad_flame_mp"];
/// Squads whose `in_construction_actions` double received damage instead.
pub const BUILD_DAMAGE_2: &[&str] = &[
    "ranger_squad_commander_mp",
    "ranger_squad_mp",
    "rear_echelon_squad_mp",
    "combat_engineer_squad_mp",
    "partisans_lmg_mp",
    "partisans_panzerschreck_mp",
    "partisans_ptrs_mp",
    "partisans_rifle_mp",
    "partisans_smg_mp",
    "partisans_squad_mp",
];

/// Received accuracy and received damage of a squad that repairs or salvages.
pub const REPAIR_RECEIVED: (f32, f32) = (3.0, 3.0);
/// Of one that plants a trap, or salvages for the Volksgrenadiers' package.
pub const TRAP_RECEIVED: (f32, f32) = (2.0, 3.0);
/// The veterancy at which a repair ability stops exposing its squad:
/// `soviet_repair_ability_mp` (Combat Engineers, Pioneers, Assault Engineers) and
/// `west_german_repair_ability_mp` (Sturmpioneers) carry `required_not
/// required_squad_veterancy`.
pub const REPAIR_SAFE_VET: &[(&str, u8)] = &[
    ("combat_engineer_squad_mp", 3),
    ("pioneer_squad_mp", 3),
    ("assault_engineer_squad_mp", 3),
    ("assault_engineer_squad_5_man_mp", 3),
    ("assault_pioneer_squad_mp", 5),
];

/// Squads whose `squad_retreat_ext` halves received accuracy (x0.4 for everybody else).
pub const RETREAT_HALF: &[&str] = &[
    "brit_6_pounder_at_gun_squad_commando_mp",
    "brit_6_pounder_at_gun_squad_mp",
    "brit_land_mattress_launcher_squad_mp",
    "grw34_81mm_mortar_squad_mp",
    "le_ig_18_inf_support_gun_squad_mp",
    "m1919a4_hmg_squad_mp",
    "m1937_53-k_45mm_at_gun_squad_mp",
    "m1942_zis-3_76mm_at_gun_squad_mp",
    "m1_57mm_at_gun_squad_mp",
    "m1_75mm_pack_howitzer_squad_mp",
    "m2_60mm_mortar_core_squad_mp",
    "m2_60mm_mortar_squad_mp",
    "pak40_75mm_at_gun_squad_mp",
    "pak40_75mm_at_gun_squad_wg_mp",
    "pak43_88mm_at_gun_squad_mp",
    "pak43_88mm_at_gun_squad_westgerman_mp",
    "hack_invisi_pioneer_squad_mp",
    "partisan_squad_granatewerfer_34_81mm_mortar_mp",
    "partisan_squad_kar98k_rifle_mp",
    "partisan_squad_maxim_hmg_mp",
    "partisan_squad_mg42_hmg_mp",
    "partisan_squad_nagant_rifle_mp",
    "partisan_squad_pm-82_41_mortar_mp",
    "tow_partisan_squad_kar98k_rifle_mp",
    "tow_partisan_squad_maxim_hmg_mp",
];
/// Received accuracy of a retreating squad of [`RETREAT_HALF`].
pub const RETREAT_HALF_MULT: f32 = 0.5;

/// The PIAT Commandos of veterancy 3 take a quarter of what is left: `(squad, veterancy,
/// received accuracy)`.
pub const RETREAT_VETERANS: (&str, u8, f32) = ("commando_squad_piat_mp", 3, 0.25);

/// Guns whose crew takes received accuracy x1.1 at all times.
pub const EXPOSED_GUN_CREWS: &[&str] = &[
    "brit_6_pounder_at_gun_squad_commando_mp",
    "brit_6_pounder_at_gun_squad_mp",
    "m1937_53-k_45mm_at_gun_squad_mp",
    "m1942_zis-3_76mm_at_gun_squad_mp",
    "m1_57mm_at_gun_squad_mp",
    "pak40_75mm_at_gun_squad_mp",
    "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
];
pub const EXPOSED_GUN_CREW_MULT: f32 = 1.1;

/// `squad_weapon_accuracy_vs_retreating` x0.6.
pub const SNIPERS_VS_RETREAT: &[&str] = &[
    "sniper_british_squad_mp",
    "sniper_squad_mp",
    "sniper_team_mp",
];
pub const SNIPER_VS_RETREAT_MULT: f32 = 0.6;

/// `(squad, received damage)` of the men and hulls that shrug some of it off
/// (`action_apply_ext` or `modifier_apply_ext` of the entity).
pub const TOUGH: &[(&str, f32)] = &[
    ("ranger_squad_mp", 0.9),
    ("kubelwagen_squad_mp", 0.8),
    ("m26_pershing_mp", 0.85),
];

/// `(squad, received damage)` while it stands in a base sector of its own team ("Improved
/// durability when in the base sector": `required_in_territory` in supply and
/// `required_sector_type` 5).
pub const FORTIFIED_AT_HOME: (&str, f32) = ("dodge_wc51_ambulance_squad_mp", 0.8);

/// `(squad, veterancy)` from which its men mend [`REGEN_OUT_OF_COMBAT`] once they are ten
/// seconds out of combat.
pub const REGEN: &[(&str, u8)] = &[
    ("commando_squad_mp", 1),
    ("infiltration_commando_squad_mp", 1),
    ("guards_troops_assault_mp", 1),
    ("stormtrooper_squad_mp", 1),
    ("paratrooper_combat_group_squad_mp", 2),
    ("paratrooper_squad_mp", 2),
    ("paratrooper_squad_support_mp", 2),
    ("jaeger_officer_squad_mp", 2),
    ("guards_airbourne_mp", 2),
    ("ranger_squad_commander_mp", 3),
    ("obersoldaten_squad_mp", 3),
    ("commando_squad_piat_mp", 3),
    ("fallschirmjager_squad_mp", 4),
    ("volksgrenadier_squad_mp", 5),
];
/// `health_regeneration_modifier` `addition`, in the unit of
/// [`crate::m72_orders::REGEN_PER_SEC`].
pub const REGEN_OUT_OF_COMBAT: f32 = 0.33;
/// The Kübelwagen mends too, a little slower: `(veterancy, rate)`.
pub const KUBELWAGEN_REGEN: (&str, u8, f32) = ("kubelwagen_squad_mp", 3, 0.3);
/// `required_not in_combat_since` (s).
pub const OUT_OF_COMBAT_SECS: f32 = 10.0;

/// Machine-gun crews that walk [`HMG_HASTE_MPS`] faster in supply and out of combat.
pub const HMG_HASTE: &[&str] = &["m1919a4_hmg_squad_mp", "dshk_38_hmg_squad_mp"];
pub const HMG_HASTE_MPS: f32 = 1.0;

/// Ostruppen: `accuracy_weapon_modifier` x0.5 always, x1.5 on top of it in cover.
pub const OSTRUPPEN: &[&str] = &["ostruppen_squad_mp", "ostruppen_squad_reserves_mp"];
pub const OSTRUPPEN_ACCURACY: f32 = 0.5;
pub const OSTRUPPEN_COVER_ACCURACY: f32 = 1.5;
/// The rifle the cover bonus does not count for.
pub const OSTRUPPEN_KAR98K: &str = "ostruppen_kar_98k_rifle_mp";

/// Royal Engineers with the Sten from veterancy 1: `(cooldown, reload)`, standing still, or for
/// the demolition squad in cover.
pub const SAPPER_STEN_MULTS: (f32, f32) = (0.3, 0.5);
pub const SAPPERS_STANDING: &[&str] = &["sapper_squad_mp", "sapper_squad_recovery_mp"];
pub const SAPPERS_IN_COVER: &[&str] = &["sapper_squad_demolition_mp"];
pub const SAPPER_STEN: &str = "engineer_sten_9mm_smg_mp";

/// Panzergrenadiers from veterancy 1 within this far (m) of a vehicle of their own:
/// `(received accuracy, speed)`.
pub const PANZERGRENADIER_ESCORT_M: f32 = 25.0;
pub const PANZERGRENADIER_ESCORT: (f32, f32) = (0.9, 1.2);
pub const PANZERGRENADIERS: &str = "panzer_grenadier_squad_mp";

/// `(squad, sight (m), veterancy, when)`: squads that see farther than their men
/// (`sight_radius_modifier`).
pub const SIGHT: &[(&str, f32, u8, SightWhen)] = &[
    ("pathfinder_squad_mp", 5.0, 0, SightWhen::Always),
    ("pathfinder_squad_recon_mp", 5.0, 0, SightWhen::Always),
    (
        "jaeger_light_infantry_recon_squad_mp",
        5.0,
        0,
        SightWhen::Always,
    ),
    ("assault_officer_squad_mp", 15.0, 0, SightWhen::Always),
    (
        "assault_officer_squad_luftwaffe_variant_mp",
        15.0,
        0,
        SightWhen::Always,
    ),
    ("terror_officer_squad_mp", 15.0, 0, SightWhen::Always),
    ("volksgrenadier_squad_mp", 7.0, 4, SightWhen::InCover),
    ("panther_ausf_g_squad_mp", 7.0, 5, SightWhen::Halted),
    (
        "panzer_iv_ausf_j_battle_group_mp",
        7.0,
        5,
        SightWhen::Halted,
    ),
    ("panzer_iv_ausf_j_ostheer_mp", 7.0, 5, SightWhen::Halted),
];
/// `delay` of the vehicles' (s).
pub const SIGHT_HALT_SECS: f32 = 5.0;

/// When a squad of [`SIGHT`] sees farther.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SightWhen {
    Always,
    InCover,
    /// Standing still for [`SIGHT_HALT_SECS`].
    Halted,
}

/// `(squad, veterancy)` of the vehicles that capture ground by themselves beside the
/// Kübelwagen: a `capture_rate_multiplier` above 0 with no `capture_enable_squad_modifier`.
pub const CAPTURES_ALONE: &[(&str, u8)] = &[
    ("dodge_wc51_50cal_squad_mp", 0),
    ("m3a1_scout_car_squad_mp", 2),
];

pub(crate) fn captures_alone(sq: &Squad) -> bool {
    CAPTURES_ALONE
        .iter()
        .any(|&(s, vet)| s == sq.retail_squad && sq.vet_level >= vet)
}

/// `weapon_scatter` of a main gun fired on the move, `(squad, multiplier)`.
pub const MOVING_SCATTER: &[(&str, f32)] = &[
    ("aec_armoured_car_squad_mp", 2.0),
    ("armored_car_sdkfz_234_squad_mp", 2.0),
    ("brummbar_squad_mp", 2.0),
    ("centaur_aa_mk2_squad_mp", 2.0),
    ("churchill_crocodile_mp", 2.0),
    ("churchill_default_squad_mp", 2.0),
    ("comet_tank_squad_mp", 2.0),
    ("command_king_tiger_squad_mp", 2.0),
    ("cromwell_mk4_75mm_squad_mp", 2.0),
    ("elefant_tank_destroyer_squad_mp", 2.0),
    ("is-2_mp", 2.0),
    ("isu-152_mp", 2.0),
    ("jagdpanzer_tank_destroyer_squad_mp", 2.0),
    ("jagdtiger_td_squad_mp", 2.0),
    ("king_tiger_squad_mp", 2.0),
    ("kv-2_mp", 2.0),
    ("m26_pershing_mp", 2.0),
    ("m36_tank_destroyer_squad_mp", 2.0),
    ("m8_greyhound_squad_mp", 2.0),
    ("m8a1_hmc_squad_mp", 2.0),
    ("ostwind_squad_mp", 2.0),
    ("ostwind_squad_westgerman_mp", 2.0),
    ("panther_ausf_g_squad_mp", 2.0),
    ("panther_commander_squad_mp", 2.0),
    ("panther_squad_mp", 2.0),
    ("panzer_ii_luchs_squad_dummy_mp", 2.0),
    ("panzer_ii_luchs_squad_mp", 2.0),
    ("panzer_iv_ausf_j_battle_group_mp", 2.0),
    ("panzer_iv_ausf_j_ostheer_mp", 2.0),
    ("panzer_iv_command_squad_mp", 2.0),
    ("panzer_iv_squad_mp", 2.0),
    ("panzer_iv_stubby_squad_mp", 2.0),
    ("puma_east_german_mp", 2.0),
    ("scoutcar_sdkfz222_mp", 2.0),
    ("sherman_firefly_squad_mp", 2.0),
    ("stug_iii_e_commander_squad_mp", 2.0),
    ("stug_iii_e_squad_mp", 2.0),
    ("stug_iii_squad_mp", 2.0),
    ("su-76m_mp", 2.0),
    ("su-85_mp", 2.0),
    ("t-70m_mp", 2.0),
    ("t_34_76_squad_mp", 2.0),
    ("t_34_85_advanced_squad_mp", 2.0),
    ("t_34_85_squad_mp", 2.0),
    ("tiger_ace_squad_mp", 2.0),
    ("tiger_squad_mp", 2.0),
    ("valentine_observation_mp", 2.0),
    ("west_german_tiger_squad_mp", 2.0),
    ("m10_tank_destroyer_squad_british_mp", 2.0),
    ("m10_tank_destroyer_squad_mp", 2.0),
    ("m4a3_76mm_sherman_bulldozer_squad_mp", 1.5),
    ("m4a3_76mm_sherman_squad_commander_mp", 1.5),
    ("m4a3_sherman_squad_mp", 1.5),
    ("soviet_76mm_sherman_mp", 1.5),
    ("m4a3e8_sherman_easy_8_squad_mp", 1.35),
    ("kv-1_commander_mp", 1.75),
    ("m5a1_stuart_squad_mp", 1.75),
    ("hetzer_squad_mp", 1.7),
];
/// Of those, the ones that lose it at a veterancy.
pub const STEADY_FROM_VET: &[(&str, u8)] = &[
    ("m10_tank_destroyer_squad_british_mp", 2),
    ("m10_tank_destroyer_squad_mp", 2),
];

/// The Quad .50 of the M5 half-tracks suppresses a quarter as much on the move
/// (`weapon_suppression_modifier`).
pub const QUAD_FIFTY: &str = "m5_halftrack_quad_50_cal_m2hb_mp";
pub const QUAD_FIFTY_MOVING_SUPPRESSION: f32 = 0.25;

/// What the suppression of the main gun of `sq` is multiplied by as it moves now.
pub fn moving_suppression(sq: &Squad) -> f32 {
    if sq.cur_speed > 0.2 && sq.weapon.weapon_stem == QUAD_FIFTY {
        QUAD_FIFTY_MOVING_SUPPRESSION
    } else {
        1.0
    }
}

/// `received_damage_modifier` of the British mortar pit, Bofors and 17-pounder.
pub const EMPLACEMENT_RECEIVED_DAMAGE: f32 = 2.0;

/// BUG-637: `(squad, range/max (m))` of the main guns the tables that ship had wrong. With the
/// game installed its own files say the same.
pub const RETAIL_RANGES: &[(&str, f32)] = &[
    ("aec_armoured_car_squad_mp", 40.0),
    ("aef_halftrack_squad_mp", 35.0),
    ("assault_pioneer_squad_mp", 35.0),
    ("brit_3_inch_mortar_team_mp", 90.0),
    ("churchill_crocodile_mp", 32.0),
    ("comet_tank_squad_mp", 45.0),
    ("dodge_wc51_squad_mp", 45.0),
    ("elefant_tank_destroyer_squad_mp", 70.0),
    ("hetzer_squad_mp", 35.0),
    ("hm-120_38_mortar_squad_mp", 80.0),
    ("is-2_mp", 40.0),
    ("isu-152_mp", 70.0),
    ("jaeger_light_infantry_recon_squad_mp", 35.0),
    ("jagdpanzer_tank_destroyer_squad_mp", 60.0),
    ("jagdtiger_td_squad_mp", 70.0),
    ("king_tiger_squad_mp", 45.0),
    ("kubelwagen_squad_mp", 35.0),
    ("kv-2_mp", 40.0),
    ("kv-8_mp", 30.0),
    ("m10_tank_destroyer_squad_british_mp", 50.0),
    ("m10_tank_destroyer_squad_mp", 50.0),
    ("m15a1_aa_halftrack_squad_mp", 40.0),
    ("m1_81mm_mortar_british_squad_mp", 75.0),
    ("m1_81mm_mortar_squad_mp", 75.0),
    ("m20_utility_car_squad_mp", 40.0),
    ("m21_mortar_halftrack_squad_mp", 80.0),
    ("m26_pershing_mp", 45.0),
    ("m3_halftrack_assault_mp", 40.0),
    ("m3_halftrack_squad__resupply_mp", 40.0),
    ("m3_halftrack_squad_assault_mp", 40.0),
    ("m3a1_scout_car_squad_mp", 35.0),
    ("m4a3_76mm_sherman_bulldozer_squad_mp", 35.0),
    ("m8_greyhound_squad_mp", 40.0),
    ("mechanized_250_halftrack_mp", 35.0),
    ("mortar_250_halftrack_squad_mp", 80.0),
    ("pak43_88mm_at_gun_squad_mp", 80.0),
    ("panther_ausf_g_squad_mp", 50.0),
    ("panther_commander_squad_mp", 50.0),
    ("panther_squad_mp", 50.0),
    ("pathfinder_squad_mp", 35.0),
    ("puma_east_german_mp", 50.0),
    ("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp", 55.0),
    ("sapper_squad_mp", 35.0),
    ("sapper_squad_recovery_mp", 35.0),
    ("scout_car_sdkfz221_mp", 35.0),
    ("scoutcar_sdkfz222_mp", 40.0),
    ("sdkfz_251_halftrack_squad_mp", 35.0),
    ("shock_troops_mp", 35.0),
    ("sniper_british_squad_mp", 50.0),
    ("sniper_squad_mp", 50.0),
    ("sniper_team_mp", 50.0),
    ("stug_iii_e_commander_squad_mp", 50.0),
    ("stug_iii_squad_mp", 50.0),
    ("su-76m_mp", 60.0),
    ("tiger_ace_squad_mp", 45.0),
    ("tiger_squad_mp", 45.0),
    ("universal_carrier_squad_mp", 35.0),
    ("urban_assault_panzer_grenadier_squad_mp", 20.0),
    ("usf_medic_squad_mp", 35.0),
    ("vehicle_crew_squad_mp", 35.0),
    ("west_german_tiger_squad_mp", 45.0),
];

/// Give `bp` the reach of [`RETAIL_RANGES`].
pub(crate) fn apply_retail_range(bp: &mut crate::UnitBlueprintStats) {
    let Some(&(_, far)) = RETAIL_RANGES.iter().find(|r| r.0 == bp.retail_squad) else {
        return;
    };
    let w = &mut bp.weapon;
    w.range_far = far;
    w.range_mid = w.range_mid.min(far);
    w.range_near = w.range_near.min(far);
    w.range_far_band = w.range_far_band.min(far);
}

/// What damage to a field defense of `kind` is multiplied by.
pub fn defense_received_damage(kind: FieldDefenseKind) -> f32 {
    match kind {
        FieldDefenseKind::MortarPit
        | FieldDefenseKind::Bofors
        | FieldDefenseKind::SeventeenPounder => EMPLACEMENT_RECEIVED_DAMAGE,
        _ => 1.0,
    }
}

fn of(table: &[(&str, f32)], stem: &str) -> f32 {
    table.iter().find(|(s, _)| *s == stem).map_or(1.0, |t| t.1)
}

/// `(received accuracy, received damage)` of a squad `stem` while it builds.
pub fn build_received(stem: &str) -> (f32, f32) {
    if BUILD_ACCURACY_2.contains(&stem) {
        (2.0, 1.0)
    } else if BUILD_DAMAGE_2.contains(&stem) {
        (1.0, 2.0)
    } else if BUILD_ACCURACY_4.contains(&stem) {
        (4.0, 1.0)
    } else {
        (1.0, 1.0)
    }
}

/// The same while it repairs at veterancy `vet`.
pub fn repair_received(stem: &str, vet: u8) -> (f32, f32) {
    match REPAIR_SAFE_VET.iter().find(|(s, _)| *s == stem) {
        Some(&(_, safe)) if vet >= safe => (1.0, 1.0),
        _ => REPAIR_RECEIVED,
    }
}

/// Received accuracy of a retreating `sq`.
pub fn retreat_received_accuracy(sq: &Squad) -> f32 {
    if RETREAT_HALF.contains(&sq.retail_squad.as_str()) {
        RETREAT_HALF_MULT
    } else if sq.retail_squad == RETREAT_VETERANS.0 && sq.vet_level >= RETREAT_VETERANS.1 {
        crate::RETREAT_RECEIVED_ACCURACY_MULT * RETREAT_VETERANS.2
    } else {
        crate::RETREAT_RECEIVED_ACCURACY_MULT
    }
}

/// Accuracy of `attacker` against `target` for what the target does.
pub fn accuracy_against(attacker: &Squad, target: &Squad) -> f32 {
    if target.retreating && SNIPERS_VS_RETREAT.contains(&attacker.retail_squad.as_str()) {
        SNIPER_VS_RETREAT_MULT
    } else {
        1.0
    }
}

/// How much wider the main gun of `sq` scatters while it drives.
pub fn moving_scatter(sq: &Squad) -> f32 {
    let stem = sq.retail_squad.as_str();
    let steady = STEADY_FROM_VET
        .iter()
        .any(|&(s, vet)| s == stem && sq.vet_level >= vet);
    if steady {
        1.0
    } else {
        of(MOVING_SCATTER, stem)
    }
}

/// `at`, moved away from the aim point `aim` by `mult`: a scatter cone that much wider.
pub(crate) fn widen(aim: (f32, f32), at: (f32, f32), mult: f32) -> (f32, f32) {
    (aim.0 + (at.0 - aim.0) * mult, aim.1 + (at.1 - aim.1) * mult)
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

/// What a squad has its hands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Work {
    Build,
    Repair,
    Salvage,
    Trap,
}

/// The state modifiers on one squad, worked out once a tick ([`SimWorld::step_m86`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StateMods {
    /// The work it did last, and when.
    pub work: Option<Work>,
    pub work_tick: u64,
    /// Received accuracy and received damage of that work.
    pub work_accuracy: f32,
    pub work_damage: f32,
    /// Passives.
    pub received_accuracy: f32,
    pub received_damage: f32,
    pub accuracy: f32,
    pub cooldown: f32,
    pub reload: f32,
    pub speed_add: f32,
    pub speed_mult: f32,
    /// Added to the sight radius (m).
    pub sight_add: f32,
    /// Seconds it has stood still.
    pub still_secs: f32,
}

impl Default for StateMods {
    fn default() -> Self {
        Self {
            work: None,
            work_tick: 0,
            work_accuracy: 1.0,
            work_damage: 1.0,
            received_accuracy: 1.0,
            received_damage: 1.0,
            accuracy: 1.0,
            cooldown: 1.0,
            reload: 1.0,
            speed_add: 0.0,
            speed_mult: 1.0,
            sight_add: 0.0,
            still_secs: 0.0,
        }
    }
}

impl StateMods {
    /// Fold them into the squad's veterancy and upgrades.
    pub(crate) fn fold_into(&self, v: &mut VetRankModifiers) {
        v.received_accuracy_mult *= self.work_accuracy * self.received_accuracy;
        v.received_damage_mult *= self.work_damage * self.received_damage;
        v.accuracy_mult *= self.accuracy;
        v.cooldown_mult *= self.cooldown;
        v.reload_mult *= self.reload;
    }

    /// Its work keeps the squad from firing (retail `disable_combat` of every repair, salvage
    /// and trap ability).
    pub fn hands_full(&self) -> bool {
        matches!(self.work, Some(Work::Repair | Work::Salvage | Work::Trap))
    }
}

/// Where the `i`th man out of a door stands, seen from the first: a ring shoulder to shoulder.
pub(crate) fn door_spot(i: usize) -> (f32, f32) {
    if i == 0 {
        return (0.0, 0.0);
    }
    let ring = 1 + (i - 1) / 6;
    let turn = (i - 1) as f32 * std::f32::consts::TAU / 6.0;
    let r = ring as f32 * DOOR_SPACING_M;
    (turn.sin() * r, turn.cos() * r)
}

/// A squad on its way out of a house: its men stand in the doorway until the last is out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Doorway {
    pub secs: f32,
    /// How many came out.
    pub(crate) models: u32,
    /// Where each man stands, seen from the squad's middle.
    pub(crate) men: Vec<(f32, f32)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct M86State {
    #[serde(default)]
    pub(crate) doorways: BTreeMap<SquadId, Doorway>,
}

impl SimWorld {
    /// Squad `sid` does a tick of `work` now.
    pub(crate) fn m86_note_work(&mut self, sid: SquadId, work: Work) {
        let tick = self.tick;
        if let Some(sq) = self.squads.get_mut(&sid) {
            sq.m86.work = Some(work);
            sq.m86.work_tick = tick;
        }
    }

    /// Whether `sq` stands in the base of its owner or of an ally.
    fn in_team_base(&self, sq: &Squad) -> bool {
        self.players
            .iter()
            .any(|p| p.team == sq.team && self.point_in_player_base(p.id, sq.x, sq.z))
    }

    /// Per tick, after the work and before the shooting: the state modifiers of every squad.
    pub(crate) fn step_m86(&mut self) {
        let tick = self.tick;
        let calm = (OUT_OF_COMBAT_SECS * SIM_TICK_HZ as f32) as u64;
        let mut mods: Vec<(SquadId, StateMods, f32)> = Vec::with_capacity(self.squads.len());
        for sq in self.squads.values().filter(|s| s.models > 0) {
            let stem = sq.retail_squad.as_str();
            let mut m = StateMods {
                work: sq.m86.work.filter(|_| sq.m86.work_tick == tick),
                work_tick: sq.m86.work_tick,
                ..StateMods::default()
            };
            (m.work_accuracy, m.work_damage) = match m.work {
                Some(Work::Build) => build_received(stem),
                Some(Work::Repair) => repair_received(stem, sq.vet_level),
                Some(Work::Salvage) => REPAIR_RECEIVED,
                Some(Work::Trap) => TRAP_RECEIVED,
                None => (1.0, 1.0),
            };
            // Who cuts wire is as exposed to rifles as to a blast (its accuracy is a buff of
            // its own).
            if self.m70.wire_cuts.get(&sq.id).is_some_and(|j| j.cutting) {
                m.work_damage = crate::m70_crush::WIRE_CUT_RECEIVED_DAMAGE;
            }
            let in_cover = sq.cover != CoverLevel::Open || sq.garrisoned_in.is_some();
            let still = sq.cur_speed <= 0.2 && sq.target_pos.is_none();
            if still {
                m.still_secs = (sq.m86.still_secs + SIM_DT).min(SIGHT_HALT_SECS);
            }
            m.sight_add = SIGHT
                .iter()
                .filter(|&&(s, _, vet, when)| {
                    s == stem
                        && sq.vet_level >= vet
                        && match when {
                            SightWhen::Always => true,
                            SightWhen::InCover => in_cover,
                            SightWhen::Halted => m.still_secs > SIGHT_HALT_SECS - 1e-3,
                        }
                })
                .map(|t| t.1)
                .sum();
            let quiet = sq
                .last_combat_tick
                .is_none_or(|t| tick.saturating_sub(t) >= calm);
            if EXPOSED_GUN_CREWS.contains(&stem) {
                m.received_accuracy *= EXPOSED_GUN_CREW_MULT;
            }
            m.received_damage = of(TOUGH, stem);
            if stem == FORTIFIED_AT_HOME.0 && self.in_team_base(sq) {
                m.received_damage *= FORTIFIED_AT_HOME.1;
            }
            if OSTRUPPEN.contains(&stem) {
                m.accuracy = OSTRUPPEN_ACCURACY;
                if in_cover && sq.weapon.weapon_stem != OSTRUPPEN_KAR98K {
                    m.accuracy *= OSTRUPPEN_COVER_ACCURACY;
                }
            }
            if sq.vet_level >= 1
                && sq.weapon.weapon_stem == SAPPER_STEN
                && ((still && SAPPERS_STANDING.contains(&stem))
                    || (in_cover && SAPPERS_IN_COVER.contains(&stem)))
            {
                (m.cooldown, m.reload) = SAPPER_STEN_MULTS;
            }
            if stem == PANZERGRENADIERS && sq.vet_level >= 1 && !sq.retreating {
                let r2 = PANZERGRENADIER_ESCORT_M * PANZERGRENADIER_ESCORT_M;
                let escorted = self.squads.values().any(|v| {
                    v.owner == sq.owner
                        && v.role.is_vehicle()
                        && v.models > 0
                        && !v.abandoned_vehicle
                        && dist_sq(v.x, v.z, sq.x, sq.z) <= r2
                });
                if escorted {
                    m.received_accuracy *= PANZERGRENADIER_ESCORT.0;
                    m.speed_mult = PANZERGRENADIER_ESCORT.1;
                }
            }
            if HMG_HASTE.contains(&stem) && quiet && !sq.retreating && self.squad_in_supply(sq) {
                m.speed_add = HMG_HASTE_MPS;
            }
            let mends = if !quiet || sq.retreating {
                0.0
            } else if stem == KUBELWAGEN_REGEN.0 && sq.vet_level >= KUBELWAGEN_REGEN.1 {
                KUBELWAGEN_REGEN.2
            } else if REGEN
                .iter()
                .any(|&(s, vet)| s == stem && sq.vet_level >= vet)
            {
                REGEN_OUT_OF_COMBAT
            } else {
                0.0
            };
            mods.push((sq.id, m, mends));
        }
        for (id, m, mends) in mods {
            let Some(sq) = self.squads.get_mut(&id) else {
                continue;
            };
            sq.m86 = m;
            if mends > 0.0 && sq.model_hps.iter().any(|&hp| hp < sq.hp_per_model) {
                let full = sq.hp_per_model;
                let gain = mends * crate::m72_orders::REGEN_PER_SEC * SIM_DT;
                for hp in &mut sq.model_hps {
                    if *hp < full {
                        *hp = (*hp + gain).min(full);
                    }
                }
                sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
            }
        }
    }

    pub(crate) fn hash_m86(&self, h: &mut u64) {
        for (id, d) in &self.m86.doorways {
            for v in [u64::from(*id) ^ 0x8601 << 40, u64::from(d.secs.to_bits())] {
                *h ^= v;
                *h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Doors
// ---------------------------------------------------------------------------------------

/// Seconds between two men who leave a house: `hold_ext/unload_seconds` of 344 of the 375
/// garrisonable blueprints (the rest say 0.5).
pub const DOOR_UNLOAD_SECS: f32 = 0.375;
/// Metres between two men in a doorway.
pub const DOOR_SPACING_M: f32 = 0.5;
/// A man needs this much room (m) beside a wire to get out of a door.
const WIRE_CLEARANCE_M: f32 = 0.35;

impl SimWorld {
    /// Every standing barbed wire: the map's own and what either side has finished.
    fn m86_wires(&self) -> Vec<GroundBox> {
        let built = self
            .field_defenses
            .iter()
            .filter(|d| {
                d.kind == FieldDefenseKind::BarbedWire && !d.destroyed && d.build_progress >= 0.999
            })
            .map(|d| self.built_defense_box(d));
        self.map_wires()
            .into_iter()
            .map(|w| w.shape)
            .chain(built)
            .collect()
    }

    /// BUG-630: the doors of `b` (as [`WorldBuilding::door_positions`]) nobody comes out of,
    /// because barbed wire lies across the step.
    pub fn wired_doors(&self, b: &WorldBuilding) -> Vec<bool> {
        let reach = b.half_w.hypot(b.half_d).max(b.radius) + 6.0;
        let wires: Vec<GroundBox> = self
            .m86_wires()
            .into_iter()
            .filter(|w| w.distance(b.x, b.z) <= reach)
            .collect();
        b.door_positions()
            .into_iter()
            .zip(b.door_approach_points())
            .map(|(door, step)| {
                // The way over the step: from the door to a pace beyond where a man stands
                // before it.
                let (dx, dz) = (step.0 - door.0, step.1 - door.1);
                (0..=6).any(|k| {
                    let t = k as f32 * 0.25;
                    let at = (door.0 + dx * t, door.1 + dz * t);
                    wires
                        .iter()
                        .any(|w| w.distance(at.0, at.1) < WIRE_CLEARANCE_M)
                })
            })
            .collect()
    }

    /// BUG-630: whether whoever is in house `bid` is shut in: every door it could leave by is
    /// wired.
    pub fn house_wired_shut(&self, bid: u32) -> bool {
        let Some(b) = self
            .world_buildings
            .iter()
            .find(|b| b.id == bid && !b.destroyed)
        else {
            return false;
        };
        let wired = self.wired_doors(b);
        if !wired.contains(&true) {
            return false;
        }
        wired.iter().all(|&w| w)
            || self
                .garrison_doorsteps(b, &self.structure_footprints())
                .iter()
                .all(Option::is_none)
    }

    /// BUG-630: tell whoever ordered the squad out of `bid` why it stays.
    pub(crate) fn m86_shut_in(&mut self, bid: u32) {
        if let Some((x, z)) = self
            .world_buildings
            .iter()
            .find(|b| b.id == bid)
            .map(|b| (b.x, b.z))
        {
            self.push_ticker(x, z, "DOORS WIRED SHUT!", TickerKind::Bounce);
        }
    }

    /// BUG-630: whether squad `sid` is in a house it cannot leave (asked after an order to
    /// leave it).
    pub(crate) fn is_shut_in(&self, sid: SquadId) -> bool {
        self.squads
            .get(&sid)
            .is_some_and(|s| s.garrisoned_in.is_some())
    }

    /// BUG-630: the step before the unwired door of `b` nearest `to`.
    pub(crate) fn m86_spawn_door(&self, b: &WorldBuilding, to: (f32, f32)) -> Option<(f32, f32)> {
        self.garrison_doorsteps(b, &self.structure_footprints())
            .into_iter()
            .flatten()
            .min_by(|p, q| dist_sq(p.0, p.1, to.0, to.1).total_cmp(&dist_sq(q.0, q.1, to.0, to.1)))
    }

    /// BUG-631: where a direct-fire shell of `gun` aimed at the ground at `(x, z)` bursts when
    /// a standing hedgerow is in its way: on the first one it meets (`is_shot_blocking`, and
    /// `hit_object_ext` lets no shell through). `None`: nothing in the way, or a gun that
    /// lobs its shells over or (the PaK 43) shoots through.
    pub fn hedgerow_burst(&self, gun: &Squad, x: f32, z: f32) -> Option<(f32, f32)> {
        if gun.weapon.is_mortar
            || matches!(
                gun.role,
                crate::SquadRole::Mortar | crate::SquadRole::RocketArtillery
            )
            || crate::m68::ignores_shot_blocking(gun)
        {
            return None;
        }
        self.first_hedgerow_crossed(gun.x, gun.z, x, z)
    }

    /// BUG-629: squad `sid` stands in the doorway until its last man is out.
    pub(crate) fn m86_hold_doorway(&mut self, sid: SquadId) {
        let Some(sq) = self.squads.get(&sid).filter(|s| s.models > 1) else {
            return;
        };
        let hold = Doorway {
            secs: DOOR_UNLOAD_SECS * (sq.models - 1) as f32,
            models: sq.models,
            men: sq.slot_offsets.clone(),
        };
        self.m86.doorways.insert(sid, hold);
    }

    /// BUG-629: the same for `men` commandos who come out of a house nobody saw them enter.
    pub(crate) fn m86_hold_spawn_door(&mut self, sid: SquadId, men: u32) {
        let hold = Doorway {
            secs: DOOR_UNLOAD_SECS * (men - 1) as f32,
            models: 1,
            men: (0..men as usize).map(door_spot).collect(),
        };
        self.m86.doorways.insert(sid, hold);
    }

    /// Whether squad `sid` is still coming out of a house.
    pub fn is_leaving_house(&self, sid: SquadId) -> bool {
        self.m86.doorways.contains_key(&sid)
    }

    /// Per tick after the movement: the men in a doorway stay in it, and the clock runs.
    pub(crate) fn m86_step_doorways(&mut self) {
        if self.m86.doorways.is_empty() {
            return;
        }
        let mut doorways = std::mem::take(&mut self.m86.doorways);
        doorways.retain(|id, d| {
            let Some(sq) = self
                .squads
                .get_mut(id)
                .filter(|s| s.models > 0 && s.garrisoned_in.is_none() && s.boarded_in.is_none())
            else {
                return false;
            };
            d.secs -= SIM_DT;
            if sq.models > d.models {
                // Commandos come out of nowhere, one after the other: their places are laid out.
                d.models = sq.models;
            } else if sq.models < d.models {
                // The fallen man's place goes to the back: the others keep theirs.
                (d.models, d.men) = (sq.models, sq.slot_offsets.clone());
            }
            for (o, at) in sq.slot_offsets.iter_mut().zip(&d.men) {
                *o = *at;
            }
            d.secs > 1e-4
        });
        self.m86.doorways = doorways;
    }
}
