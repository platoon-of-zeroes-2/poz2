//! Whole-roster retail tables: population, transport holds, fire rules and supply.
//!
//! Generated from the archive and pinned by `roster_invariant_tests`; the live tests fail when a
//! row drifts from it.
//!
//! * **Population and build time (BUG-145).** [`RETAIL_SQUAD_POP_BUILD`]: every playable
//!   squad's population (`squad_population_ext` plus each loadout entity's
//!   `population_ext`) and build time (the loadout's `cost_ext/time_cost/time_seconds`).
//! * **Transport holds (BUG-148).** [`RETAIL_HOLDS`]: `hold_ext` of every playable transport
//!   (`num_slots`, `num_squad_slots`, `acceptable_types`).
//! * **Fire rules (BUG-147, BUG-149, BUG-150).** [`RETAIL_FIRE_RULES`]: the primary weapon
//!   of every squad that has a minimum range, never searches for targets on its own
//!   (`behaviour/enable_auto_target_search false`, or a zero-damage `dummy` / `no_fire`
//!   weapon) or throws an artillery projectile with `firing_angle_type 2` (a howitzer lob).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::stats::WeaponStats;

/// `(squad stem, population, build seconds)` of every playable multiplayer squad.
pub const RETAIL_SQUAD_POP_BUILD: &[(&str, u32, f32)] = &[
    ("aec_armoured_car_squad_mp", 6, 60.0),
    ("aef_halftrack_squad_mp", 5, 30.0),
    ("air_support_officer_squad_mp", 8, 28.0),
    ("armored_car_sdkfz_234_squad_mp", 7, 40.0),
    ("assault_engineer_squad_mp", 7, 25.0),
    ("assault_grenadier_squad_mp", 6, 30.0),
    ("assault_officer_squad_luftwaffe_variant_mp", 7, 44.0),
    ("assault_officer_squad_mp", 7, 30.0),
    ("assault_pioneer_squad_mp", 7, 28.0),
    ("brit_3_inch_mortar_team_mp", 8, 90.0),
    ("brit_6_pounder_at_gun_squad_mp", 7, 28.0),
    ("brit_land_mattress_launcher_squad_mp", 10, 39.0),
    ("brit_medic_squad_mp", 2, 21.0),
    ("british_machine_gun_squad_mp", 7, 32.0),
    ("brummbar_squad_mp", 14, 55.0),
    ("captain_squad_mp", 8, 27.000000476837158),
    ("centaur_aa_mk2_squad_mp", 10, 55.0),
    ("churchill_avre_squad_mp", 18, 60.0),
    ("churchill_crocodile_mp", 20, 60.0),
    ("churchill_default_squad_mp", 18, 60.0),
    ("combat_engineer_squad_mp", 5, 17.0),
    ("comet_tank_squad_mp", 18, 60.0),
    ("commando_squad_mp", 9, 36.25),
    ("commissar_commander_squad_mp", 7, 27.5),
    ("commissar_squad_mp", 3, 8.0),
    ("conscript_squad_mp", 7, 24.0),
    ("cromwell_mk4_75mm_squad_mp", 12, 55.0),
    ("dodge_wc51_50cal_squad_mp", 3, 22.0),
    ("dodge_wc51_ambulance_squad_mp", 2, 30.0),
    ("dodge_wc51_squad_mp", 3, 30.0),
    ("dshk_38_hmg_squad_mp", 8, 28.0),
    ("elefant_tank_destroyer_squad_mp", 22, 60.0),
    ("fallschirmjager_squad_mp", 9, 38.0),
    ("glider_commandos_only_mp", 0, 0.0),
    ("goliath_mp", 0, 20.0),
    ("grenadier_squad_mp", 7, 24.0),
    ("guards_airbourne_mp", 9, 33.0),
    ("guards_troops_assault_mp", 9, 33.0),
    ("guards_troops_mp", 9, 33.0),
    ("hetzer_squad_mp", 10, 60.0),
    ("hm-120_38_mortar_squad_mp", 9, 45.0),
    ("howitzer_105mm_le_fh18_artillery_mp", 13, 264.0),
    ("infiltration_commando_squad_mp", 7, 21.75),
    ("is-2_mp", 21, 70.0),
    ("isu-152_mp", 22, 64.0),
    ("jaeger_light_infantry_recon_squad_mp", 8, 24.0),
    ("jaeger_officer_squad_mp", 8, 30.0),
    ("jagdpanzer_tank_destroyer_squad_mp", 15, 55.0),
    ("jagdtiger_td_squad_mp", 22, 60.0),
    ("katyusha_bm-13n_squad_mp", 12, 50.0),
    ("king_tiger_squad_mp", 23, 90.0),
    ("kubelwagen_squad_mp", 3, 30.0),
    ("kv-1_commander_mp", 16, 60.0),
    ("kv-2_mp", 21, 60.0),
    ("kv-8_mp", 14, 55.0),
    ("le_ig_18_inf_support_gun_squad_mp", 7, 43.0),
    ("lieutenant_squad_mp", 8, 27.000000476837158),
    ("m10_tank_destroyer_squad_british_mp", 10, 45.0),
    ("m10_tank_destroyer_squad_mp", 10, 45.0),
    ("m15a1_aa_halftrack_squad_mp", 6, 60.0),
    ("m1910_maxim_heavy_machine_gun_squad_mp", 7, 28.0),
    ("m1931_203mm_b-4_howitzer_artillery_commander_mp", 13, 270.0),
    ("m1937_152mm_ml_20_artillery_mp", 13, 264.0),
    ("m1937_53-k_45mm_at_gun_squad_mp", 6, 20.0),
    ("m1942_zis-3_76mm_at_gun_squad_mp", 7, 36.0),
    ("m1_57mm_at_gun_squad_mp", 7, 32.0),
    ("m1_75mm_pack_howitzer_squad_mp", 8, 45.0),
    ("m1_81mm_mortar_british_squad_mp", 6, 26.0),
    ("m1_81mm_mortar_squad_mp", 6, 26.0),
    ("m20_utility_car_squad_mp", 4, 45.0),
    ("m21_mortar_halftrack_squad_mp", 6, 40.0),
    ("m26_pershing_mp", 19, 60.0),
    ("m2hb_50cal_hmg_squad_mp", 7, 38.0),
    ("m36_tank_destroyer_squad_mp", 16, 60.0),
    ("m3_halftrack_assault_mp", 5, 35.0),
    ("m3_halftrack_squad__resupply_mp", 5, 35.0),
    ("m3_halftrack_squad_assault_mp", 5, 35.0),
    ("m3a1_scout_car_squad_mp", 3, 30.0),
    ("m4a3_76mm_sherman_bulldozer_squad_mp", 14, 90.0),
    ("m4a3_76mm_sherman_squad_commander_mp", 12, 50.0),
    ("m4a3_sherman_squad_mp", 12, 55.0),
    ("m4a3e8_sherman_easy_8_squad_mp", 14, 50.0),
    ("m5_halftrack_squad_brits_mp", 5, 30.0),
    ("m5_halftrack_squad_mp", 5, 30.0),
    ("m5a1_stuart_squad_mp", 6, 50.0),
    ("m7b1_priest_squad_mp", 15, 50.0),
    ("m8_greyhound_squad_mp", 6, 30.0),
    ("m8a1_hmc_squad_mp", 10, 50.0),
    ("major_squad_mp", 3, 15.0),
    ("mechanized_250_halftrack_mp", 3, 40.0),
    ("mg34_heavy_machine_gun_squad_mp", 7, 25.0),
    ("mg42_heavy_machine_gun_squad_mp", 7, 36.0),
    ("mortar_250_halftrack_squad_mp", 6, 40.0),
    ("mortar_team_81mm_mp", 6, 24.0),
    ("obersoldaten_squad_mp", 9, 36.0),
    ("okw_howitzer_105mm_le_fh18_artillery_mp", 13, 264.0),
    ("opel_blitz_squad_mp", 3, 30.0),
    ("ostruppen_squad_mp", 6, 21.0),
    ("ostwind_squad_mp", 10, 45.0),
    ("ostwind_squad_westgerman_mp", 10, 45.0),
    ("pak40_75mm_at_gun_squad_mp", 7, 36.0),
    ("pak43_88mm_at_gun_squad_mp", 10, 210.0),
    ("panther_ausf_g_squad_mp", 18, 60.0),
    ("panther_commander_squad_mp", 19, 60.0),
    ("panther_squad_mp", 18, 60.0),
    ("panzer_grenadier_squad_mp", 8, 28.0),
    ("panzer_ii_luchs_squad_mp", 6, 60.0),
    ("panzer_iv_ausf_j_battle_group_mp", 14, 55.0),
    ("panzer_iv_ausf_j_ostheer_mp", 14, 55.0),
    ("panzer_iv_command_squad_mp", 12, 45.0),
    ("panzer_iv_squad_mp", 12, 50.0),
    ("panzerfusilier_squad_mp", 7, 24.000000953674316),
    ("panzerwerfer_squad_mp", 12, 45.0),
    ("paratrooper_combat_group_squad_mp", 6, 18.0),
    ("paratrooper_squad_mp", 9, 36.0),
    ("partisans_lmg_mp", 4, 20.0),
    ("partisans_rifle_mp", 4, 20.0),
    ("partisans_smg_mp", 4, 20.0),
    ("partisans_squad_mp", 5, 20.0),
    ("pathfinder_squad_mp", 6, 24.0),
    ("pathfinder_squad_recon_mp", 6, 24.0),
    ("penal_battalion_mp", 8, 32.4),
    ("pioneer_squad_mp", 5, 20.0),
    ("pm-82_41_mortar_squad_mp", 6, 24.0),
    ("puma_east_german_mp", 7, 30.0),
    (
        "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
        7,
        31.0,
    ),
    ("ranger_squad_commander_mp", 10, 30.0),
    ("rear_echelon_squad_mp", 5, 16.0),
    ("riflemen_cavalry_squad_mp", 7, 27.999999523162842),
    ("riflemen_squad_mp", 7, 27.999999523162842),
    ("sapper_squad_mp", 5, 21.0),
    ("sapper_squad_recovery_mp", 6, 26.25),
    ("scout_car_sdkfz221_mp", 4, 40.0),
    ("scoutcar_sdkfz222_mp", 4, 30.0),
    ("sdkfz_251_17_flak_halftrack_squad_mp", 6, 45.0),
    ("sdkfz_251_20_ir_searchlight_halftrack_squad_mp", 3, 30.0),
    ("sdkfz_251_halftrack_squad_mp", 5, 30.0),
    ("sdkfz_251_halftrack_squad_mp_2", 5, 30.0),
    ("sdkfz_251_wurfrahmen_40_halftrack_squad_mp", 12, 60.0),
    ("sexton_spg_squad_mp", 14, 50.0),
    ("sherman_firefly_squad_mp", 15, 60.0),
    ("shock_troops_mp", 9, 33.0),
    ("sniper_british_squad_mp", 9, 36.0),
    ("sniper_squad_mp", 9, 36.0),
    ("sniper_team_mp", 9, 36.0),
    ("soviet_76mm_sherman_mp", 12, 50.0),
    ("stormtrooper_squad_mp", 8, 27.0),
    ("stug_iii_e_commander_squad_mp", 8, 40.0),
    ("stug_iii_squad_mp", 10, 50.0),
    ("sturmtiger_squad_mp", 18, 90.0),
    ("su-76m_mp", 8, 45.0),
    ("su-85_mp", 15, 50.0),
    ("sws_halftrack_squad_mp", 0, 15.0),
    ("t-70m_mp", 6, 40.0),
    ("t34_calliope_squad_mp", 15, 55.0),
    ("t_34_76_squad_mp", 10, 50.0),
    ("t_34_85_squad_mp", 14, 45.0),
    ("terror_officer_squad_mp", 8, 28.0),
    ("tiger_ace_squad_mp", 24, 70.0),
    ("tiger_squad_mp", 21, 70.0),
    ("tommy_squad_assault_mp", 8, 31.0),
    ("tommy_squad_mp", 7, 28.0),
    ("tommy_squad_raid_mp", 8, 27.000000476837158),
    ("tommy_squad_tank_hunter_mp", 7, 35.0),
    ("universal_carrier_squad_mp", 3, 40.0),
    ("urban_assault_panzer_grenadier_squad_mp", 10, 35.0),
    ("valentine_observation_mp", 7, 50.0),
    ("volksgrenadier_squad_mp", 7, 24.000000953674316),
    ("west_german_tiger_squad_mp", 21, 70.0),
    ("zis_6_supply_truck_mp", 0, 20.0),
];

/// Retail population and build seconds of `squad` ([`RETAIL_SQUAD_POP_BUILD`]).
pub fn retail_pop_build(squad: &str) -> Option<(u32, f32)> {
    RETAIL_SQUAD_POP_BUILD
        .binary_search_by(|row| row.0.cmp(squad))
        .ok()
        .map(|i| (RETAIL_SQUAD_POP_BUILD[i].1, RETAIL_SQUAD_POP_BUILD[i].2))
}

/// One playable transport's retail `hold_ext`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetailHold {
    pub squad: &'static str,
    /// `num_slots`: soldiers it seats.
    pub model_slots: u8,
    /// `num_squad_slots`: squads it seats.
    pub squad_slots: u8,
    /// `acceptable_types` lists `hold_heavy_machine_gun`.
    pub machine_guns: bool,
    /// `acceptable_types` lists `hold_mortar`.
    pub mortars: bool,
}

/// Every playable vehicle whose `hold_ext` seats at least one squad, sorted by squad stem.
pub const RETAIL_HOLDS: &[RetailHold] = &[
    RetailHold {
        squad: "aef_halftrack_squad_mp",
        model_slots: 14,
        squad_slots: 2,
        machine_guns: true,
        mortars: true,
    },
    RetailHold {
        squad: "dodge_wc51_50cal_squad_mp",
        model_slots: 7,
        squad_slots: 1,
        machine_guns: false,
        mortars: false,
    },
    RetailHold {
        squad: "glider_commandos_only_mp",
        model_slots: 12,
        squad_slots: 4,
        machine_guns: true,
        mortars: true,
    },
    RetailHold {
        squad: "m3_halftrack_assault_mp",
        model_slots: 12,
        squad_slots: 2,
        machine_guns: true,
        mortars: true,
    },
    RetailHold {
        squad: "m3_halftrack_squad__resupply_mp",
        model_slots: 12,
        squad_slots: 2,
        machine_guns: true,
        mortars: true,
    },
    RetailHold {
        squad: "m3_halftrack_squad_assault_mp",
        model_slots: 12,
        squad_slots: 2,
        machine_guns: false,
        mortars: false,
    },
    RetailHold {
        squad: "m3a1_scout_car_squad_mp",
        model_slots: 7,
        squad_slots: 1,
        machine_guns: false,
        mortars: false,
    },
    RetailHold {
        squad: "m5_halftrack_squad_brits_mp",
        model_slots: 14,
        squad_slots: 2,
        machine_guns: true,
        mortars: true,
    },
    RetailHold {
        squad: "m5_halftrack_squad_mp",
        model_slots: 14,
        squad_slots: 2,
        machine_guns: true,
        mortars: true,
    },
    RetailHold {
        squad: "mechanized_250_halftrack_mp",
        model_slots: 12,
        squad_slots: 1,
        machine_guns: false,
        mortars: false,
    },
    RetailHold {
        squad: "opel_blitz_squad_mp",
        model_slots: 12,
        squad_slots: 2,
        machine_guns: true,
        mortars: true,
    },
    RetailHold {
        squad: "sdkfz_251_halftrack_squad_mp",
        model_slots: 12,
        squad_slots: 2,
        machine_guns: true,
        mortars: true,
    },
    RetailHold {
        squad: "sdkfz_251_halftrack_squad_mp_2",
        model_slots: 12,
        squad_slots: 2,
        machine_guns: true,
        mortars: false,
    },
    RetailHold {
        squad: "universal_carrier_squad_mp",
        model_slots: 12,
        squad_slots: 1,
        machine_guns: false,
        mortars: false,
    },
];

/// The retail hold of the transport squad `squad`, if it seats anyone.
pub fn retail_hold(squad: &str) -> Option<&'static RetailHold> {
    RETAIL_HOLDS
        .binary_search_by(|row| row.squad.cmp(squad))
        .ok()
        .map(|i| &RETAIL_HOLDS[i])
}

/// How one squad's retail primary weapon fires on its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailFireRule {
    pub squad: &'static str,
    /// The primary weapon's stem.
    pub weapon: &'static str,
    /// `weapon_bag/range/min` (m): nothing closer is a target.
    pub min_range: f32,
    /// False when the weapon never picks a target itself: retail
    /// `behaviour/enable_auto_target_search false` (emplaced howitzers, the AVRE's petard
    /// turret) or a zero-damage `dummy` / `no_fire` weapon (rocket launchers, Priest,
    /// Sexton). Such a piece fires only its barrage abilities.
    pub auto_target: bool,
    /// The artillery projectile a `firing_angle_type 2` gun lobs (`""` for none).
    pub lob_projectile: &'static str,
    /// That projectile's `(speed, fall, speed per metre of range)`.
    pub lob_arc: (f32, f32, f32),
}

/// Every playable squad whose primary weapon has a rule, sorted by squad stem.
pub const RETAIL_FIRE_RULES: &[RetailFireRule] = &[
    RetailFireRule {
        squad: "brit_3_inch_mortar_team_mp",
        weapon: "brit_3_inch_mortar_site_weapon_mp",
        min_range: 25.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "brit_land_mattress_launcher_squad_mp",
        weapon: "land_mattress_dummy_mp",
        min_range: 35.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "brummbar_squad_mp",
        weapon: "brummbar_150mm_mp",
        min_range: 0.0,
        auto_target: true,
        lob_projectile: "brummbar_150mm_he_shell_mp",
        lob_arc: (29.0, 20.0, 0.2),
    },
    RetailFireRule {
        squad: "churchill_avre_squad_mp",
        weapon: "churchill_turret_avre_dummy_mp",
        min_range: 0.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "hm-120_38_mortar_squad_mp",
        weapon: "hm_38_120mm_mortar_mp",
        min_range: 25.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "howitzer_105mm_le_fh18_artillery_mp",
        weapon: "howitzer_105mm_disabled_gun_mp",
        min_range: 35.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "isu-152_mp",
        weapon: "isu152_ml-20s_152mm_armor_piercing_mp",
        min_range: 5.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "katyusha_bm-13n_squad_mp",
        weapon: "katyusha_bm_13_16_rocket_no_fire_mp",
        min_range: 50.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "le_ig_18_inf_support_gun_squad_mp",
        weapon: "le_ig_18_howitzer_75mm_mp",
        min_range: 40.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "m1931_203mm_b-4_howitzer_artillery_commander_mp",
        weapon: "203mm_b-4_commander_mp",
        min_range: 35.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "m1937_152mm_ml_20_artillery_mp",
        weapon: "152mm_m-30_disabled_mp",
        min_range: 35.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "m1_75mm_pack_howitzer_squad_mp",
        weapon: "pack_howitzer_75mm_auto_attack_mp",
        min_range: 40.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "m1_81mm_mortar_british_squad_mp",
        weapon: "m1_81mm_mortar_team_mp",
        min_range: 25.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "m1_81mm_mortar_squad_mp",
        weapon: "m1_81mm_mortar_team_mp",
        min_range: 25.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "m21_mortar_halftrack_squad_mp",
        weapon: "m1_81mm_mortar_mp",
        min_range: 40.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "m4a3_76mm_sherman_bulldozer_squad_mp",
        weapon: "sherman_m3_105mm_he_shell_mp",
        min_range: 0.0,
        auto_target: true,
        lob_projectile: "aef_105mm_sherman_tank_shell_mp",
        lob_arc: (29.0, 40.0, 0.2),
    },
    RetailFireRule {
        squad: "m7b1_priest_squad_mp",
        weapon: "m7b1_priest_m2a1_105mm_dummy_mp",
        min_range: 35.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "m8a1_hmc_squad_mp",
        weapon: "m8a1_hmc_m3_75mm_direct_mp",
        min_range: 10.0,
        auto_target: true,
        lob_projectile: "m8a1_hmc_he_75mm_shell_mp",
        lob_arc: (29.0, 40.0, 0.2),
    },
    RetailFireRule {
        squad: "mortar_250_halftrack_squad_mp",
        weapon: "grw34_81mm_mortar_halftrack_mp",
        min_range: 40.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "mortar_team_81mm_mp",
        weapon: "grw34_81mm_mortar_mp",
        min_range: 25.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "okw_howitzer_105mm_le_fh18_artillery_mp",
        weapon: "howitzer_105mm_disabled_gun_mp",
        min_range: 35.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "pak43_88mm_at_gun_squad_mp",
        weapon: "pak43_88mm_atg_mp",
        min_range: 5.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "panzerwerfer_squad_mp",
        weapon: "panzerwerfer_rockets_nofire_mp",
        min_range: 35.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "pm-82_41_mortar_squad_mp",
        weapon: "pm41_82mm_mortar_mp",
        min_range: 25.0,
        auto_target: true,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
        weapon: "walking_stuka_rockets_nofire_mp",
        min_range: 20.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "sexton_spg_squad_mp",
        weapon: "sexton_dummy_mp",
        min_range: 35.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "stug_iii_e_commander_squad_mp",
        weapon: "stug_75mm_short_commander_mp",
        min_range: 0.0,
        auto_target: true,
        lob_projectile: "kwk37_stug_75mm_arced_mp",
        lob_arc: (45.0, 5.0, 0.05),
    },
    RetailFireRule {
        squad: "sturmtiger_squad_mp",
        weapon: "mg42_hull_mounted_sturmtiger_mp",
        min_range: 0.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
    RetailFireRule {
        squad: "t34_calliope_squad_mp",
        weapon: "t34_calliope_rocket_no_fire_mp",
        min_range: 50.0,
        auto_target: false,
        lob_projectile: "",
        lob_arc: (0.0, 0.0, 0.0),
    },
];

/// The retail fire rule of a squad's primary weapon: by the weapon's own stem when the
/// blueprint was read live, else by the squad stem (offline tables carry no weapon stems).
pub fn fire_rule(retail_squad: &str, weapon: &WeaponStats) -> Option<&'static RetailFireRule> {
    if !weapon.weapon_stem.is_empty() {
        return RETAIL_FIRE_RULES
            .iter()
            .find(|r| r.weapon == weapon.weapon_stem);
    }
    RETAIL_FIRE_RULES
        .binary_search_by(|r| r.squad.cmp(retail_squad))
        .ok()
        .map(|i| &RETAIL_FIRE_RULES[i])
}

/// Minimum range of mortars the tables do not name (m).
pub const UNLISTED_MORTAR_MIN_RANGE_M: f32 = 14.0;

/// Nothing closer than this is a target for the squad's primary weapon (m).
pub fn primary_min_range(rule: Option<&RetailFireRule>, weapon: &WeaponStats) -> f32 {
    match rule {
        Some(r) => r.min_range,
        None if weapon.is_mortar => UNLISTED_MORTAR_MIN_RANGE_M,
        None => 0.0,
    }
}

/// Whether the squad's primary weapon never picks a target on its own. Rocket launchers
/// with no rule (an offline row the tables do not name) keep holding fire too.
pub fn primary_holds_auto_fire(role: crate::SquadRole, rule: Option<&RetailFireRule>) -> bool {
    match rule {
        Some(r) => !r.auto_target,
        None => role == crate::SquadRole::RocketArtillery,
    }
}

impl RetailFireRule {
    /// The lobbed shell's arc, if this weapon lobs one.
    pub fn lob(&self) -> Option<crate::indirect::shell_flight::ArtilleryArc> {
        (!self.lob_projectile.is_empty()).then_some(crate::indirect::shell_flight::ArtilleryArc {
            speed: self.lob_arc.0,
            gravity: self.lob_arc.1,
            speed_per_m: self.lob_arc.2,
            speed_increment: 0.5,
            // `firing_angle_type` 2: the flat solution of a direct-fire howitzer.
            high_angle: false,
        })
    }
}

impl crate::SimWorld {
    /// BUG-151: whether `sq` cannot buy upgrade `stem` where it stands: the upgrade needs
    /// supplied territory ([`RETAIL_SUPPLY_UPGRADES`]) and the squad's sector is cut off or
    /// not its team's. A map without territory counts as supplied everywhere. The command
    /// card shows such a button locked (`UpgradeLockReason::Tech`); this tells why.
    pub fn upgrade_out_of_supply(&self, sq: &crate::Squad, stem: &str) -> bool {
        upgrade_needs_supply(stem) && !self.squad_in_supply(sq)
    }
}

/// The British commander passive whose upgrade `counter_battery` unlocks the base howitzers'
/// Counter Battery mission (`howitzer_counter_barrage_commander_mp`: `required_player_upgrade
/// counter_battery`). None of the 67 multiplayer commanders lists it (BUG-109).
pub const BRITISH_COUNTER_BATTERY_PASSIVE: &str =
    "attrib/commander_ability/british/commander/passive/counter_battery.rgd";

/// Squad and vehicle upgrades whose retail `upgrade_bag/requirements` hold
/// `required_in_territory in_supply` (BUG-151): the squad must stand in friendly territory
/// connected to its headquarters to buy them. Sorted by stem.
pub const RETAIL_SUPPLY_UPGRADES: &[&str] = &[
    "aef_tank_commander_mp",
    "ambush_camou_package",
    "assault_engineer_flamethrower",
    "assault_grenadier_veteran_squad_leader_mp",
    "british_tank_commander",
    "brummbar_top_gunner_mp",
    "captain_bazooka_upgrade_mp",
    "conscript_assault_package_ingame",
    "conscript_ptrs_package",
    "engineer_flamethrower_mp",
    "engineer_minesweeper_mp",
    "firefly_tulip_rocket",
    "grenadier_mg42_lmg_mp",
    "grenadier_veteran_squad_leader_mp",
    "guard_dp-28_lmg_package_1_mp",
    "guard_dp-28_lmg_package_mp",
    "guard_ptrs_package_1_mp",
    "guard_ptrs_package_2_mp",
    "is2_top_gunner_mp",
    "isu152_top_gunner_mp",
    "lieutenant_bar_mp",
    "light_infantry_package",
    "light_infantry_panzergren_package",
    "light_infantry_stormtrooper_package",
    "m20_side_skirts_mp",
    "m5_halftrack_72k_aa_gun_package_british_mp",
    "m5_halftrack_72k_aa_gun_package_mp",
    "m8_top_gunner_mp",
    "mobilize_reserves_conscript",
    "ostruppen_mg42_lmg_mp",
    "panther_top_gunner_mp",
    "panzer_grenadier_panzershreck_atw_item_1_schrek_mp",
    "panzer_grenadier_panzershreck_atw_item_mp",
    "panzer_grenadier_support_package_mp",
    "panzer_top_gunner_mp",
    "panzerbusche_39_mp",
    "penal_ptrs_package_1_mp",
    "penal_ptrs_package_2_mp",
    "pioneer_breakthrough_package_mp",
    "pioneer_flamethrower_mp",
    "pioneer_minesweeper_mp",
    "pioneer_veteran_squad_leader_mp",
    "re_minesweeper_upgrade_mp",
    "rear_echelon_grenade_launcher_commander_mp",
    "riflemen_flamethrower",
    "sapper_flamethrower",
    "sappers_heavy_squad_mp",
    "sappers_heavy_squad_recovery_mp",
    "sappers_minesweeper_upgrade_mp",
    "sappers_recovery_minesweeper_upgrade_mp",
    "sdkfz_251_halftrack_flammpanzerwagen_upgrade_mp",
    "sherman_dozer_blade_mp",
    "sherman_soviet_top_gunner",
    "sherman_top_gunner_mp",
    "stug_top_gunner_mp",
    "tiger_top_gunner_mp",
    "tommy_assault_package_upgrade_mp",
    "tommy_boys_at_piats",
    "tommy_medical_supplies",
    "tommy_pyrotechnics_supplies",
    "universal_carrier_vickers_k_package_upgrade_mp",
    "universal_carrier_wasp_package_upgrade_mp",
    "urban_assault_armor_upgrade",
    "urban_assault_panzer_grenadiers_flamethrower_mp",
    "usf_m5_halftrack_72k_aa_gun_package_mp",
    "vehicles_optics",
    "vickers_k_lmg_mp",
    "vickers_k_lmg_officer_1_mp",
    "vickers_k_lmg_rebuy_1_mp",
    "wc51_top_gunner_mp",
];

/// Whether upgrade `stem` can only be bought in supplied territory.
pub fn upgrade_needs_supply(stem: &str) -> bool {
    RETAIL_SUPPLY_UPGRADES.binary_search(&stem).is_ok()
}
