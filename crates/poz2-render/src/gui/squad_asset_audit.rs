//! The retail asset audit of all 163 playable multiplayer squads
//! (`poz2_sim::offline_squad_kits`, `retail_squad_kits.json`), and since M73 the ones the
//! sim fields from the live archive only ([`LIVE_ONLY_SQUADS`]).
//!
//! [`RETAIL_SQUAD_ASSETS`] is read from the live 4.0 archives, one row per `sbps`:
//!
//! - `icon`, `portrait`, `symbol`: `squad_ui_ext/race_list/*/info` `icon_name` (card, GUC
//!   and production tile), `portrait_name_summer` (selection portrait) and
//!   `symbol_icon_name` (the overhead unit decorator), every one present in `coh2ui.gfx`.
//!   `race_list` has an entry for each race that may own the squad (`ext_key`): the row is
//!   its own army's, and [`RETAIL_CAPTURED_ART`] has what the others see of it (#35), so a
//!   Maxim shows its Soviet crew and, recrewed by the Wehrmacht, a German one.
//!   Retail shares some art across armies and the tables keep it exactly: the USF and
//!   British 81mm mortars wear the Granatwerfer symbol, the 57mm the 6-pounder symbol, the
//!   M2HB the DShK symbol.
//! - `speech_code`: `squad_ui_ext` `speech_code_3`, the squad's own speech code.
//! - `announcer`: the intelligence officer's "unit ready" line
//!   (`<race>_int_unc_<code>gen` / `xb_gan_unc_<code>gen`). It is `speech_code` whenever
//!   the archive ships that line; otherwise the line whose subtitle (UCS) names this unit
//!   (`pst` "Priest ready for orders" for the Priest, whose speech code is the generic
//!   `arm`), else the army's generic `gen` line. A squad is never announced as another
//!   unit: the Sd.Kfz. 221's speech code `hgd` is the Obersoldaten line, so it says `gen`.
//! - `mesh_class`, `mesh`: the `.rgm` its team-weapon or vehicle entity animates
//!   (`entity_blueprint_ext/animator`); infantry rows have none.
//!
//! The live tests at the bottom check every row against the installed game.

use poz2_sim::Faction;

/// What a squad's [`RetailSquadAssets::mesh`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetailMeshClass {
    /// Soldiers only.
    Infantry,
    /// A crew-served gun, mortar, launcher or emplacement.
    TeamWeapon,
    /// A vehicle hull.
    Vehicle,
}

/// One playable squad's retail UI art, speech and mesh.
#[derive(Clone, Copy, Debug)]
pub struct RetailSquadAssets {
    pub sbps: &'static str,
    pub faction: Faction,
    /// English `screen_name`.
    pub screen_name: &'static str,
    pub icon: &'static str,
    pub portrait: &'static str,
    pub symbol: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    pub speech_code: &'static str,
    pub announcer: &'static str,
    pub mesh_class: RetailMeshClass,
    #[cfg_attr(not(test), allow(dead_code))]
    pub mesh: &'static str,
}

#[allow(clippy::too_many_arguments)]
const fn row(
    sbps: &'static str,
    faction: Faction,
    screen_name: &'static str,
    icon: &'static str,
    portrait: &'static str,
    symbol: &'static str,
    speech_code: &'static str,
    announcer: &'static str,
    mesh_class: RetailMeshClass,
    mesh: &'static str,
) -> RetailSquadAssets {
    RetailSquadAssets {
        sbps,
        faction,
        screen_name,
        icon,
        portrait,
        symbol,
        speech_code,
        announcer,
        mesh_class,
        mesh,
    }
}

use Faction as F;
use RetailMeshClass as M;

/// M73: squads the sim fields that the embedded kit table lacks: the Company Post's
/// specialization tanks (BUG-236), the Platoon Post's officer and medics, the OKW infrared
/// half-track and the two M72 commander call-ins.
#[cfg(test)]
pub(crate) const LIVE_ONLY_SQUADS: [&str; 7] = [
    "pathfinder_squad_recon_mp",
    "centaur_aa_mk2_squad_mp",
    "comet_tank_squad_mp",
    "tommy_squad_assault_mp",
    "air_support_officer_squad_mp",
    "brit_medic_squad_mp",
    "sdkfz_251_20_ir_searchlight_halftrack_squad_mp",
];

/// All 163 playable squads and [`LIVE_ONLY_SQUADS`], by army then `sbps`.
pub static RETAIL_SQUAD_ASSETS: [RetailSquadAssets; 170] = [
    row("combat_engineer_squad_mp", F::Soviet, "Combat Engineer Squad", "Icons_units_unit_soviet_engineer", "Icons_portraits_unit_soviet_combat_engineer_s_portrait", "Icons_symbols_unit_soviet_engineer_symbol", "eng", "eng", M::Infantry, ""),
    row("commissar_commander_squad_mp", F::Soviet, "Commissar Command Squad", "Icons_units_unit_soviet_officer", "Icons_portraits_unit_soviet_soviet_officer_s_portrait", "Icons_symbols_unit_soviet_officer_symbol", "com", "com", M::Infantry, ""),
    row("commissar_squad_mp", F::Soviet, "Commissar Squad", "Icons_units_unit_soviet_officer", "Icons_portraits_unit_soviet_soviet_officer_s_portrait", "Icons_symbols_unit_soviet_officer_symbol", "com", "com", M::Infantry, ""),
    row("conscript_squad_mp", F::Soviet, "Conscript Infantry Squad", "Icons_units_unit_soviet_conscript_03", "Icons_portraits_unit_soviet_conscript_s_portrait", "Icons_symbols_unit_soviet_conscript_03_symbol", "cn2", "cns", M::Infantry, ""),
    row("dshk_38_hmg_squad_mp", F::Soviet, "DShK 38 Heavy Machine Gun", "Icons_commander_dshk_icon", "Icons_portraits_unit_soviet_maxim_hmg_s_portrait", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol", "hmg", "max", M::TeamWeapon, "data/art/armies/soviet/weapons/hmg_dshk38/hmg_dshk38.rgm"),
    row("guards_airbourne_mp", F::Soviet, "Guards Airbourne", "Icons_commander_airborne_guards_icon_new", "Icons_portraits_unit_soviet_airbourne_s", "Icons_symbols_guardspara_elite_symbol", "grd", "grd", M::Infantry, ""),
    row("guards_troops_assault_mp", F::Soviet, "Assault Guards Infantry Squad", "Icons_units_unit_soviet_assault_infantry", "Icons_portraits_icons_portraits_unit_soviet_assault_guard_s", "Icons_symbols_assault_guards_symbol", "grd", "grd", M::Infantry, ""),
    row("guards_troops_mp", F::Soviet, "Guards Rifle Infantry", "Icons_units_unit_soviet_guards", "Icons_portraits_unit_soviet_guard_troops_s_portrait", "Icons_symbols_unit_soviet_guards_symbol", "grd", "grd", M::Infantry, ""),
    row("hm-120_38_mortar_squad_mp", F::Soviet, "HM-38 120mm Mortar Squad", "Icons_units_unit_soviet_mortar", "Icons_portraits_unit_soviet_mortar_crew_s_portrait", "Icons_symbols_unit_german_m1938_120mm_mortar_symbol", "mtr", "mtr", M::TeamWeapon, "data/art/armies/soviet/weapons/mortar_120mm_m1938/mortar_120mm_m1938.rgm"),
    row("is-2_mp", F::Soviet, "IS-2 Heavy Tank", "Icons_vehicles_vehicle_soviet_is2", "Icons_portraits_vehicle_soviet_is2_heavy_tank_s_portrait", "Icons_symbols_vehicle_soviet_is2_symbol", "is2", "is2", M::Vehicle, "data/art/armies/soviet/vehicles/is2m_heavy_tank/is2m_heavy_tank.rgm"),
    row("isu-152_mp", F::Soviet, "ISU-152 Heavy Assault Gun", "Icons_vehicles_vehicle_soviet_isu152", "Icons_portraits_vehicle_soviet_isu_152_s_portrait", "Icons_symbols_vehicle_soviet_isu152_symbol", "isu", "isu", M::Vehicle, "data/art/armies/soviet/vehicles/isu152/isu152.rgm"),
    row("katyusha_bm-13n_squad_mp", F::Soviet, "BM-13 Katyusha Rocket Truck", "Icons_vehicles_vehicle_soviet_katyush_rocket_truck", "Icons_portraits_vehicle_soviet_katyush_rocket_truck_s_portrait", "Icons_symbols_vehicle_soviet_katyush_rocket_truck_symbol", "kat", "kat", M::Vehicle, "data/art/armies/soviet/vehicles/us6_truck/us6_truck.rgm"),
    row("kv-1_commander_mp", F::Soviet, "KV-1 Heavy Tank", "Icons_vehicles_vehicle_soviet_kv1_heavy_tank", "Icons_portraits_vehicle_soviet_kv1_heavy_tank_s_portrait", "Icons_symbols_vehicle_soviet_kv1_heavy_tank_symbol", "kv1", "kv1", M::Vehicle, "data/art/armies/soviet/vehicles/kv1_heavy_tank/kv1_heavy_tank.rgm"),
    row("kv-2_mp", F::Soviet, "KV-2 Heavy Assault Tank", "Icons_vehicles_vehicle_soviet_kv2_heavy_tank", "Icons_portraits_vehicle_soviet_kv2_heavy_tank_s_portrait", "Icons_symbols_vehicle_soviet_kv2_heavy_tank_symbol", "kv2", "gen", M::Vehicle, "data/art/armies/soviet/vehicles/kv2_heavy_tank/kv2_heavy_tank.rgm"),
    row("kv-8_mp", F::Soviet, "KV-8 Heavy Flamethrower Tank", "Icons_vehicles_vehicle_soviet_kv8", "Icons_portraits_vehicle_soviet_kv8_flamethrower_tank_s_portrait", "Icons_symbols_vehicle_soviet_kv8_symbol", "kv8", "gen", M::Vehicle, "data/art/armies/soviet/vehicles/kv1_heavy_tank/kv1_heavy_tank.rgm"),
    row("m1910_maxim_heavy_machine_gun_squad_mp", F::Soviet, "M1910 Maxim Heavy Machine Gun", "Icons_units_unit_soviet_mg", "Icons_portraits_unit_soviet_maxim_hmg_s_portrait", "Icons_symbols_unit_soviet_mg_symbol", "max", "max", M::TeamWeapon, "data/art/armies/soviet/weapons/hmg_maxim/hmg_maxim.rgm"),
    row("m1931_203mm_b-4_howitzer_artillery_commander_mp", F::Soviet, "B-4 203mm Howitzer", "Icons_vehicles_vehicle_soviet_b4_artillery_gun", "Icons_portraits_vehicle_soviet_m1931_203mm_artillery_s_portrait", "Icons_symbols_vehicle_soviet_b4_artillery_gun_symbol", "art", "gen", M::TeamWeapon, "data/art/armies/soviet/weapons/artillery_203mm_b4/artillery_203mm_b4.rgm"),
    row("m1937_152mm_ml_20_artillery_mp", F::Soviet, "ML-20 152mm Gun-Howitzer", "Icons_vehicles_vehicle_soviet_ml20_artillery_gun", "Icons_portraits_vehicle_soviet_ml20_152mm_artillery_s_portrait", "Icons_symbols_vehicle_soviet_ml20_artillery_gun_symbol", "art", "gen", M::TeamWeapon, "data/art/armies/soviet/weapons/artillery_152mm_ml20/artillery_152mm_ml20.rgm"),
    row("m1937_53-k_45mm_at_gun_squad_mp", F::Soviet, "M-42 45mm Anti-tank Gun", "Icons_vehicles_vehicle_soviet_m1942_at_gun", "Icons_portraits_vehicle_soviet_m1937_45mm_at_gun_s_portrait", "Icons_symbols_vehicle_soviet_m1942_at_gun_symbol", "ant", "ant", M::TeamWeapon, "data/art/armies/soviet/weapons/antitank_45mm_m1942/antitank_45mm_m1942.rgm"),
    row("m1942_zis-3_76mm_at_gun_squad_mp", F::Soviet, "ZiS-3 76mm Divisional Field Gun", "Icons_vehicles_vehicle_soviet_m1942_76mm_at_gun", "Icons_portraits_vehicle_soviet_m1942_76mm_at_gun_s_portrait", "Icons_symbols_vehicle_soviet_m1942_76mm_at_gun_symbol", "ant", "ant", M::TeamWeapon, "data/art/armies/soviet/weapons/artillery_76mm_zis3/artillery_76mm_zis3.rgm"),
    row("m3a1_scout_car_squad_mp", F::Soviet, "M3A1 Light Scout Car", "Icons_vehicles_vehicle_soviet_m3a1_armored_personnel_carrier", "Icons_portraits_vehicle_soviet_m3a1_scout_car_s_portrait", "Icons_symbols_vehicle_soviet_m3a1_armored_personnel_carrier_symbol", "arc", "arc", M::Vehicle, "data/art/armies/soviet/vehicles/m3a1_scout_car/m3a1_scout_car.rgm"),
    row("m5_halftrack_squad_mp", F::Soviet, "M5 Half-track Transport", "Icons_vehicles_vehicle_soviet_m5_halftrack", "Icons_portraits_vehicle_soviet_m5_halftrack_s_portrait", "Icons_symbols_vehicle_soviet_m5_halftrack_symbol", "hft", "hft", M::Vehicle, "data/art/armies/soviet/vehicles/halftrack/halftrack.rgm"),
    row("partisans_lmg_mp", F::Soviet, "Partisan Troops - LMG", "Icons_units_unit_soviet_partisan_anti_infantry", "Icons_portraits_unit_soviet_partisan_s_portrait", "Icons_symbols_unit_soviet_partisan_anti_infantry_symbol", "par", "gen", M::Infantry, ""),
    row("partisans_rifle_mp", F::Soviet, "Partisan Troops - Rifles", "Icons_units_unit_soviet_partisan_anti_infantry", "Icons_portraits_unit_soviet_partisan_s_portrait", "Icons_symbols_unit_soviet_partisan_anti_infantry_symbol", "par", "gen", M::Infantry, ""),
    row("partisans_smg_mp", F::Soviet, "Partisan Troops", "Icons_units_unit_soviet_partisan_anti_infantry", "Icons_portraits_unit_soviet_partisan_s_portrait", "Icons_symbols_unit_soviet_partisan_anti_infantry_symbol", "par", "gen", M::Infantry, ""),
    row("partisans_squad_mp", F::Soviet, "Partisan Troops", "Icons_units_unit_soviet_partisan_anti_infantry", "Icons_portraits_unit_soviet_partisan_s_portrait", "Icons_symbols_unit_soviet_partisan_anti_infantry_symbol", "par", "gen", M::Infantry, ""),
    row("penal_battalion_mp", F::Soviet, "Penal Battalion", "Icons_units_unit_soviet_penal_battalion", "Icons_portraits_unit_soviet_penal_battalion_s_portrait", "Icons_symbols_unit_soviet_penal_battalion_symbol", "pen", "pen", M::Infantry, ""),
    row("pm-82_41_mortar_squad_mp", F::Soviet, "PM-41 82mm Mortar Squad", "Icons_units_unit_soviet_mortar", "Icons_portraits_unit_soviet_mortar_crew_s_portrait", "Icons_symbols_unit_soviet_mortar_symbol", "mtr", "mtr", M::TeamWeapon, "data/art/armies/soviet/weapons/mortar_82mm_pm41/mortar_82mm_pm41.rgm"),
    row("shock_troops_mp", F::Soviet, "Shock Troops", "Icons_units_unit_soviet_shock", "Icons_portraits_unit_soviet_shock_troop_s_portrait", "Icons_symbols_unit_soviet_shock_symbol", "shk", "shk", M::Infantry, ""),
    row("sniper_team_mp", F::Soviet, "Scout Sniper", "Icons_units_unit_soviet_sniper", "Icons_portraits_unit_soviet_sniper_s_portrait", "Icons_symbols_unit_soviet_sniper_symbol", "sni", "sni", M::Infantry, ""),
    row("soviet_76mm_sherman_mp", F::Soviet, "M4C Sherman", "Icons_vehicles_vehicle_aef_m4a3_sherman_76mm", "Icons_portraits_vehicle_aef_m4a3_sherman_76mm_s_portrait", "Icons_symbols_vehicle_aef_m4a3_sherman_76mm_symbol", "she", "gen", M::Vehicle, "data/art/armies/aef/vehicles/m4a3_sherman_76mm/m4a3_sherman_76mm.rgm"),
    row("su-76m_mp", F::Soviet, "SU-76M Assault Gun", "Icons_vehicles_vehicle_soviet_su76m_assault_gun", "Icons_portraits_vehicle_soviet_su76_artillery_tank_s_portrait", "Icons_symbols_vehicle_soviet_su76m_assault_gun_symbol", "s76", "s76", M::Vehicle, "data/art/armies/soviet/vehicles/su-76m/su-76m.rgm"),
    row("su-85_mp", F::Soviet, "SU-85 Medium Tank Destroyer", "Icons_vehicles_vehicle_soviet_su85_tank_destroyer", "Icons_portraits_vehicle_soviet_su85_tank_destroyer_s_portrait", "Icons_symbols_vehicle_soviet_su85_tank_destroyer_symbol", "s85", "s85", M::Vehicle, "data/art/armies/soviet/vehicles/su85/su85.rgm"),
    row("t-70m_mp", F::Soviet, "T-70 Light Tank", "Icons_vehicles_vehicle_soviet_t70m_light_tank", "Icons_portraits_vehicle_soviet_t70m_light_tank_s_portrait", "Icons_symbols_vehicle_soviet_t70m_light_tank_symbol", "t70", "t70", M::Vehicle, "data/art/armies/soviet/vehicles/t70m_light_tank/t70m_light_tank.rgm"),
    row("t_34_76_squad_mp", F::Soviet, "T-34/76 Medium Tank", "Icons_vehicles_vehicle_soviet_t34_76_heavy_tank", "Icons_portraits_vehicle_soviet_t34_76_s_portrait", "Icons_symbols_vehicle_soviet_t34_76_heavy_tank_symbol", "t34", "t34", M::Vehicle, "data/art/armies/soviet/vehicles/t34_76/t34_76.rgm"),
    row("t_34_85_squad_mp", F::Soviet, "T-34/85 Medium Tank", "Icons_vehicles_vehicle_soviet_t34_85", "Icons_portraits_vehicle_soviet_t34_85_s_portrait", "Icons_symbols_vehicle_soviet_t34_85_symbol", "t34", "t34", M::Vehicle, "data/art/armies/soviet/vehicles/t34_85/t34_85.rgm"),
    row("zis_6_supply_truck_mp", F::Soviet, "ZIS-6 Supply Truck", "Icons_vehicles_vehicle_soviet_su6_truck", "Icons_portraits_vehicle_soviet_us6_truck_s_portrait", "Icons_symbols_vehicle_soviet_su6_truck_symbol", "gvh", "gen", M::Vehicle, "data/art/armies/soviet/vehicles/us6_truck/us6_truck.rgm"),
    row("assault_grenadier_squad_mp", F::Wehrmacht, "Assault Grenadiers", "Icons_units_unit_german_assault_grenadier", "Icons_portraits_unit_german_assault_grenadier_s_portrait", "Icons_symbols_unit_german_assault_grenadier_symbol", "gre", "gre", M::Infantry, ""),
    row("assault_officer_squad_luftwaffe_variant_mp", F::Wehrmacht, "Luftwaffe Field Officer", "Icons_units_unit_german_luftwaffe_new", "Icons_portraits_unit_german_luftwaffe_s", "Icons_symbols_symbol_german_luftwaffe", "ofc", "ofc", M::Infantry, ""),
    row("assault_officer_squad_mp", F::Wehrmacht, "Artillery Field Officer", "Icons_units_unit_german_officer", "Icons_portraits_unit_german_officer_s_portrait", "Icons_symbols_unit_german_officer_symbol", "ofc", "ofc", M::Infantry, ""),
    row("brummbar_squad_mp", F::Wehrmacht, "Sturmpanzer IV \"Brummbär\"", "Icons_vehicles_vehicle_german_sturmpanzer", "Icons_portraits_vehicle_german_brummbar_s_portrait", "Icons_symbols_vehicle_german_sturmpanzer_symbol", "brm", "brm", M::Vehicle, "data/art/armies/german/vehicles/brummbar/brummbar.rgm"),
    row("elefant_tank_destroyer_squad_mp", F::Wehrmacht, "Elefant Heavy Tank Destroyer", "Icons_vehicles_vehicle_german_elefant_tank_destroyer", "Icons_portraits_vehicle_german_elephant_tank_destroyer_s_portrait", "Icons_symbols_vehicle_german_elefant_tank_destroyer_symbol", "ele", "ele", M::Vehicle, "data/art/armies/german/vehicles/elefant/elefant.rgm"),
    row("grenadier_squad_mp", F::Wehrmacht, "Grenadiers", "Icons_units_unit_german_grenadier", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_german_grenadier_symbol", "gre", "gre", M::Infantry, ""),
    row("howitzer_105mm_le_fh18_artillery_mp", F::Wehrmacht, "10.5cm leFH 18 Artillery", "Icons_vehicles_vehicle_german_howitzer", "Icons_portraits_vehicle_german_howitzer_105mm_s_portrait", "Icons_symbols_vehicle_german_howitzer_symbol", "art", "art", M::TeamWeapon, "data/art/armies/german/weapons/artillery_105mm_lefh18/artillery_105mm_lefh18.rgm"),
    row("jaeger_officer_squad_mp", F::Wehrmacht, "Jaeger Command Squad", "Icons_units_unit_jaegar_ost", "Icons_portraits_unit_german_jaegar_light_s", "Icons_symbols_unit_german_jaeger_light_infantry_symbol", "hpg", "hpg", M::Infantry, ""),
    row("mechanized_250_halftrack_mp", F::Wehrmacht, "SdKfz 250 Half-track", "Icons_vehicles_vehicle_german_250_halftrack", "Icons_portraits_vehicle_german_251_halftrack_mortar_s_portrait", "Icons_symbols_vehicle_german_250_halftrack_symbol", "hft", "hft", M::Vehicle, "data/art/armies/german/vehicles/sdkfz_250/sdkfz_250.rgm"),
    row("mg42_heavy_machine_gun_squad_mp", F::Wehrmacht, "MG42 Heavy Machine Gun Team", "Icons_units_unit_german_m1910_hmg", "Icons_portraits_unit_german_mg42_crew_s_portrait", "Icons_symbols_unit_german_m1910_hmg_symbol", "m42", "m42", M::TeamWeapon, "data/art/armies/german/weapons/mg42_heavy_tripod/mg42_heavy_tripod.rgm"),
    row("mortar_250_halftrack_squad_mp", F::Wehrmacht, "SdKfz 250/7 Mortar Half-track", "Icons_vehicles_vehicle_german_251_mortar_halftrack", "Icons_portraits_vehicle_german_251_halftrack_mortar_s_portrait", "Icons_symbols_vehicle_german_251_mortar_halftrack_symbol", "250", "hft", M::Vehicle, "data/art/armies/german/vehicles/sdkfz_250/sdkfz_250.rgm"),
    row("mortar_team_81mm_mp", F::Wehrmacht, "GrW 34 Mortar Team", "Icons_units_unit_german_granatwerfer_34_mortar", "Icons_portraits_unit_german_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol", "mtr", "mtr", M::TeamWeapon, "data/art/armies/german/weapons/granatwerfer_34/granatwerfer_34.rgm"),
    row("ostruppen_squad_mp", F::Wehrmacht, "Osttruppen Squad", "Icons_units_unit_german_ostruppen", "Icons_portraits_unit_german_ostruppen_s_portrait", "Icons_symbols_unit_german_ostruppen_symbol", "otr", "gen", M::Infantry, ""),
    row("ostwind_squad_mp", F::Wehrmacht, "Flakpanzer IV Ostwind", "Icons_vehicles_vehicle_german_ostwind_flak_panzer", "Icons_portraits_vehicle_german_ostwind_s_portrait", "Icons_symbols_vehicle_german_ostwind_flak_panzer_symbol", "ost", "ost", M::Vehicle, "data/art/armies/german/vehicles/ostwind_flak_panzer/ostwind_flak_panzer.rgm"),
    row("pak40_75mm_at_gun_squad_mp", F::Wehrmacht, "Pak 40 7.5cm Anti-tank Gun", "Icons_vehicles_vehicle_german_pak_40_75mm_at_gun", "Icons_portraits_vehicle_german_pak_40_s_portrait", "Icons_symbols_vehicle_german_pak_40_75mm_at_gun_symbol", "p40", "ant", M::TeamWeapon, "data/art/armies/german/weapons/antitank_75mm_pak40/antitank_75mm_pak40.rgm"),
    row("pak43_88mm_at_gun_squad_mp", F::Wehrmacht, "Pak 43 88mm Anti-tank gun", "Icons_vehicles_vehicle_german_pak_43_at_gun", "Icons_portraits_vehicle_german_pak_43_s_portrait", "Icons_symbols_vehicle_german_pak_43_at_gun_symbol", "p43", "ant", M::TeamWeapon, "data/art/armies/german/weapons/antitank_88mm_pak43/antitank_88mm_pak43.rgm"),
    row("panther_squad_mp", F::Wehrmacht, "Panther PzKpfw V Medium Tank", "Icons_vehicles_vehicle_german_panther", "Icons_portraits_vehicle_german_panther_s_portrait", "Icons_symbols_vehicle_german_panther_symbol", "pnt", "pnt", M::Vehicle, "data/art/armies/west_german/vehicles/panther_ausf_g/panther_ausf_g.rgm"),
    row("panzer_grenadier_squad_mp", F::Wehrmacht, "Panzergrenadiers", "Icons_units_unit_german_panzer_grenadier", "Icons_portraits_unit_german_panzer_grenadiers_s_portrait", "Icons_symbols_unit_german_panzer_grenadier_symbol", "hpg", "hpg", M::Infantry, ""),
    row("panzer_iv_ausf_j_ostheer_mp", F::Wehrmacht, "Panzer IV Ausf. J Medium Tank", "Icons_abilities_panzer_iv_j_icon", "Icons_portraits_panzer_iv_j_portrait", "Icons_symbols_vehicle_west_german_panzer_iv_j", "pn4", "pn4", M::Vehicle, "data/art/armies/west_german/vehicles/panzer_iv_sdkfz_ausf_i/panzer_iv_sdkfz_ausf_i.rgm"),
    row("panzer_iv_command_squad_mp", F::Wehrmacht, "Panzer IV Command Tank", "Icons_vehicles_vehicle_german_panzer_iv_command_tank", "Icons_portraits_vehicle_german_panzer_iv_command_s_portrait", "Icons_symbols_vehicle_german_panzer_iv_command_tank_symbol", "pn4", "pn4", M::Vehicle, "data/art/armies/west_german/vehicles/panzer_iv_sdkfz_ausf_i/panzer_iv_sdkfz_ausf_i.rgm"),
    row("panzer_iv_squad_mp", F::Wehrmacht, "Panzer IV Medium Tank", "Icons_vehicles_vehicle_german_panzer_iv", "Icons_portraits_vehicle_german_panzer_iv_s_portrait", "Icons_symbols_vehicle_german_panzer_iv_symbol", "pn4", "pn4", M::Vehicle, "data/art/armies/west_german/vehicles/panzer_iv_sdkfz_ausf_i/panzer_iv_sdkfz_ausf_i.rgm"),
    row("panzerwerfer_squad_mp", F::Wehrmacht, "Panzerwerfer 42 Multiple Rocket Launcher", "Icons_vehicles_vehicle_german_panzerwerfer", "Icons_portraits_vehicle_german_panzerwerfer_s_portrait", "Icons_symbols_vehicle_german_panzerwerfer_symbol", "pzw", "pzw", M::Vehicle, "data/art/armies/german/vehicles/panzerwerfer/panzerwerfer.rgm"),
    row("pioneer_squad_mp", F::Wehrmacht, "Pioneer Squad", "Icons_units_unit_german_pioneer", "Icons_portraits_unit_german_pioneer_s_portrait", "Icons_symbols_unit_german_pioneer_symbol", "pio", "pio", M::Infantry, ""),
    row("puma_east_german_mp", F::Wehrmacht, "Sdkfz 234 'Puma' Armored Car", "Icons_vehicles_vehicle_german_puma_east", "Icons_portraits_vehicles_german_puma_s_portrait", "Icons_symbols_vehicle_west_german_234_puma_armored_car_symbol", "arc", "gen", M::Vehicle, "data/art/armies/west_german/vehicles/puma_sdkfz_234/puma_sdkfz_234.rgm"),
    row("scoutcar_sdkfz222_mp", F::Wehrmacht, "SdKfz 222 Scout Car", "Icons_vehicles_vehicle_german_222_armored_car", "Icons_portraits_vehicle_german_222_scout_car_s_portrait", "Icons_symbols_vehicle_german_222_armored_car_symbol", "222", "222", M::Vehicle, "data/art/armies/german/vehicles/sdkfz_222/sdkfz_222.rgm"),
    row("sdkfz_251_halftrack_squad_mp", F::Wehrmacht, "SdKfz 251 Half-track", "Icons_vehicles_vehicle_german_251_halftrack", "Icons_portraits_vehicle_german_251_halftrack_s_portrait", "Icons_symbols_vehicle_german_251_halftrack_symbol", "hft", "hft", M::Vehicle, "data/art/armies/german/vehicles/halftrack/halftrack.rgm"),
    row("sniper_squad_mp", F::Wehrmacht, "Sniper", "Icons_units_unit_german_sniper", "Icons_portraits_unit_german_sniper_s_portrait", "Icons_symbols_unit_german_sniper_symbol", "snx", "snx", M::Infantry, ""),
    row("stormtrooper_squad_mp", F::Wehrmacht, "Stormtroopers", "Icons_units_unit_german_stormtroopers", "Icons_portraits_unit_german_stormtroopers_s_portrait", "Icons_symbols_unit_german_stormtroopers_symbol", "sto", "gen", M::Infantry, ""),
    row("stug_iii_e_commander_squad_mp", F::Wehrmacht, "StuG III Ausf. E Assault Gun", "Icons_vehicles_vehicle_german_stug_iii_e", "Icons_portraits_vehicle_german_stug_iii_e_s_portrait", "Icons_symbols_vehicle_german_stug_iii_e_symbol", "stu", "stu", M::Vehicle, "data/art/armies/german/vehicles/stug_iii/stug_iii.rgm"),
    row("stug_iii_squad_mp", F::Wehrmacht, "StuG III Ausf. G Assault Gun", "Icons_vehicles_vehicle_german_stug_iii_g", "Icons_portraits_vehicle_german_stug_iii_g_s_portrait", "Icons_symbols_vehicle_german_stug_iii_g_symbol", "stu", "stu", M::Vehicle, "data/art/armies/german/vehicles/stug_iii/stug_iii.rgm"),
    row("tiger_ace_squad_mp", F::Wehrmacht, "Tiger Ace PzKpfw VI", "Icons_commander_tiger_ace_call_in", "Icons_portraits_vehicle_german_tiger_ace_s_portrait", "Icons_symbols_vehicle_german_tiger_ace_symbol", "tgr", "tgr", M::Vehicle, "data/art/armies/german/vehicles/tiger/tiger.rgm"),
    row("tiger_squad_mp", F::Wehrmacht, "Tiger PzKpfw VI", "Icons_vehicles_vehicle_german_tiger", "Icons_portraits_vehicle_german_tiger_s_portrait", "Icons_symbols_vehicle_german_tiger_symbol", "tgr", "tgr", M::Vehicle, "data/art/armies/german/vehicles/tiger/tiger.rgm"),
    row("urban_assault_panzer_grenadier_squad_mp", F::Wehrmacht, "Urban Assault Panzergrenadiers", "Icons_units_unit_german_urban_assault_panzer_grenadier", "Icons_portraits_unit_german_panzer_grenadiers_s_portrait", "Icons_symbols_unit_german_urban_assault_panzer_grenadier_symbol", "hpg", "hpg", M::Infantry, ""),
    row("aef_halftrack_squad_mp", F::UsForces, "M5 Half-track Transport", "Icons_vehicles_vehicle_soviet_m5_halftrack", "Icons_portraits_vehicle_aef_m5_s_portrait", "Icons_symbols_vehicle_soviet_m5_halftrack_symbol", "hft", "hft", M::Vehicle, "data/art/armies/soviet/vehicles/halftrack/halftrack.rgm"),
    row("assault_engineer_squad_mp", F::UsForces, "Assault Engineer Squad", "Icons_units_unit_aef_assault_engineers", "Icons_portraits_unit_aef_assault_engineer_s_portrait", "Icons_symbols_unit_aef_assault_engineers_symbol", "eng", "eng", M::Infantry, ""),
    row("captain_squad_mp", F::UsForces, "Captain", "Icons_units_unit_aef_officer_captain", "Icons_portraits_unit_aef_captain_s_portrait", "Icons_symbols_unit_aef_officer_captain_symbol", "cpt", "cpt", M::Infantry, ""),
    row("dodge_wc51_50cal_squad_mp", F::UsForces, "WC51 Military Truck", "Icons_vehicles_vehicle_aef_wc51_50cal", "Icons_portraits_vehicle_aef_wc51_50cal_s_portrait", "Icons_symbols_vehicle_aef_wc51_50cal_symbol", "dod", "dod", M::Vehicle, "data/art/armies/aef/vehicles/dodge_wc51/dodge_wc51.rgm"),
    row("dodge_wc51_ambulance_squad_mp", F::UsForces, "WC54 ¾ Ton Ambulance", "Icons_vehicles_vehicle_aef_wc51_ambulance", "Icons_portraits_vehicle_aef_wc51_ambulance_s_portrait", "Icons_symbols_vehicle_aef_wc51_ambulance_symbol", "amb", "amb", M::Vehicle, "data/art/armies/aef/vehicles/dodge_wc54_ambulance/dodge_wc54_ambulance.rgm"),
    row("dodge_wc51_squad_mp", F::UsForces, "WC51 Military Truck w/ .50 cal HMG", "Icons_vehicles_vehicle_aef_wc51_50cal", "Icons_portraits_vehicle_aef_wc51_50cal_s_portrait", "Icons_symbols_vehicle_aef_wc51_50cal_symbol", "dod", "dod", M::Vehicle, "data/art/armies/aef/vehicles/dodge_wc51/dodge_wc51.rgm"),
    row("lieutenant_squad_mp", F::UsForces, "Lieutenant", "Icons_units_unit_aef_officer_lieutenant", "Icons_portraits_unit_aef_lieutenant_s_portrait", "Icons_symbols_unit_aef_officer_lieutenant_symbol", "ltn", "ltn", M::Infantry, ""),
    row("m10_tank_destroyer_squad_mp", F::UsForces, "M10 'Wolverine' Tank Destroyer", "Icons_vehicles_vehicle_aef_m10_tank_destroyer", "Icons_portraits_vehicle_aef_m10_tank_destroyer_s_portrait", "Icons_symbols_vehicle_aef_m10_tank_destroyer_symbol", "m10", "m10", M::Vehicle, "data/art/armies/aef/vehicles/m10_tank_destroyer/m10_tank_destroyer.rgm"),
    row("m15a1_aa_halftrack_squad_mp", F::UsForces, "M15A1 AA Half-track", "Icons_vehicles_vehicle_aef_halftrack_m15a1_aa", "Icons_portraits_vehicle_aef_halftrack_m15a1_aa_s_portrait", "Icons_symbols_vehicle_aef_halftrack_m15a1_aa_symbol", "hft", "hft", M::Vehicle, "data/art/armies/aef/vehicles/m15a1_aa_halftrack/m15a1_aa_halftrack.rgm"),
    row("m1_57mm_at_gun_squad_mp", F::UsForces, "M1 57mm Anti-Tank Gun", "Icons_vehicles_vehicle_aef_57mm_at_gun", "Icons_portraits_vehicle_aef_m1_57mm_at_gun_s_portrait", "Icons_symbols_vehicle_british_6_pounder_at_gun_symbol", "ant", "ant", M::TeamWeapon, "data/art/armies/aef/weapons/m1_57mm_antitank_gun/m1_57mm_antitank_gun.rgm"),
    row("m1_75mm_pack_howitzer_squad_mp", F::UsForces, "M1 75mm Pack Howitzer", "Icons_vehicles_vehicle_aef_pack_howitzer", "Icons_portraits_unmanned_aef_m1_75mm_pack_howitzer_s_portrait", "Icons_symbols_vehicle_aef_pack_howitzer_symbol", "phw", "phw", M::TeamWeapon, "data/art/armies/aef/weapons/m1_75mm_pack_howitzer/m1_75mm_pack_howitzer.rgm"),
    row("m1_81mm_mortar_squad_mp", F::UsForces, "M1 81mm Mortar Team", "Icons_units_unit_aef_mortar_crew", "Icons_portraits_unit_aef_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol", "mtr", "mrt", M::TeamWeapon, "data/art/armies/aef/weapons/m1_81mm_mortar/m1_81mm_mortar.rgm"),
    row("m20_utility_car_squad_mp", F::UsForces, "M20 Utility Car", "Icons_vehicles_vehicle_aef_m20_utility_car", "Icons_portraits_vehicle_aef_m20_utility_car_s_portrait", "Icons_symbols_vehicle_aef_m20_utility_car_symbol", "m20", "m20", M::Vehicle, "data/art/armies/aef/vehicles/m20_utility_car/m20_utility_car.rgm"),
    row("m21_mortar_halftrack_squad_mp", F::UsForces, "M21 Mortar Half-track", "Icons_vehicles_vehicle_aef_halftrack_m21_mortar", "Icons_portraits_vehicle_aef_halftrack_m21_mortar_s_portrait", "Icons_symbols_vehicle_aef_halftrack_m21_mortar_symbol", "hft", "mht", M::Vehicle, "data/art/armies/aef/vehicles/m21_mortar_halftrack/m21_mortar_halftrack.rgm"),
    row("m26_pershing_mp", F::UsForces, "M26 Pershing Heavy Tank", "Icons_vehicles_vehicle_aef_m26_pershing", "Icons_portraits_vehicle_aef_m26_pershing_s_portrait", "Icons_symbols_vehicle_aef_m26_pershing_symbol", "m26", "gen", M::Vehicle, "data/art/armies/aef/vehicles/m26_pershing/m26_pershing.rgm"),
    row("m2hb_50cal_hmg_squad_mp", F::UsForces, "M2HB .50 cal Machine Gun Team", "Icons_units_unit_aef_hmg_m2hb", "Icons_portraits_unit_aef_mg_crew_s_portrait", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol", "hmg", "hmg", M::TeamWeapon, "data/art/armies/aef/weapons/m2hb_50cal_machine_gun/m2hb_50cal_machine_gun.rgm"),
    row("m36_tank_destroyer_squad_mp", F::UsForces, "M36 'Jackson' Tank Destroyer", "Icons_vehicles_vehicle_aef_m36_jackson", "Icons_portraits_vehicle_aef_m36_jackson_s_portrait", "Icons_symbols_vehicle_aef_m36_jackson_symbol", "m36", "m36", M::Vehicle, "data/art/armies/aef/vehicles/m36_tank_destroyer/m36_tank_destroyer.rgm"),
    row("m3_halftrack_assault_mp", F::UsForces, "M3 Half-track", "Icons_vehicles_vehicle_aef_halftrack_m3", "Icons_portraits_vehicle_aef_halftrack_m3_s_portrait", "Icons_symbols_vehicle_aef_halftrack_m3_symbol", "hft", "hft", M::Vehicle, "data/art/armies/aef/vehicles/m3_halftrack/m3_halftrack.rgm"),
    row("m3_halftrack_squad_assault_mp", F::UsForces, "M3 Half-track", "Icons_vehicles_vehicle_aef_halftrack_m3", "Icons_portraits_vehicle_aef_halftrack_m3_s_portrait", "Icons_symbols_vehicle_aef_halftrack_m3_symbol", "hft", "hft", M::Vehicle, "data/art/armies/aef/vehicles/m3_halftrack/m3_halftrack.rgm"),
    row("m4a3_76mm_sherman_bulldozer_squad_mp", F::UsForces, "105mm Bulldozer Sherman", "Icons_vehicles_vehicle_aef_m4a3_sherman_bulldozer", "Icons_portraits_vehicle_aef_m4a3_sherman_bulldozer_s_portrait", "Icons_symbols_vehicle_aef_m4a3_sherman_bulldozer_symbol", "bdz", "bdz", M::Vehicle, "data/art/armies/aef/vehicles/sherman_m4a3/sherman_m4a3.rgm"),
    row("m4a3_76mm_sherman_squad_commander_mp", F::UsForces, "M4A3(76) Sherman Medium Tank", "Icons_vehicles_vehicle_aef_m4a3_sherman_76mm", "Icons_portraits_vehicle_aef_m4a3_sherman_76mm_s_portrait", "Icons_symbols_vehicle_aef_m4a3_sherman_76mm_symbol", "she", "she", M::Vehicle, "data/art/armies/aef/vehicles/m4a3_sherman_76mm/m4a3_sherman_76mm.rgm"),
    row("m4a3_sherman_squad_mp", F::UsForces, "M4A3 Sherman Medium Tank", "Icons_vehicles_vehicle_aef_m4a3_sherman", "Icons_portraits_vehicle_aef_m4a3_sherman_s_portrait", "Icons_symbols_vehicle_aef_m4a3_sherman_symbol", "she", "she", M::Vehicle, "data/art/armies/aef/vehicles/sherman_m4a3/sherman_m4a3.rgm"),
    row("m4a3e8_sherman_easy_8_squad_mp", F::UsForces, "M4A3E8 Sherman 'Easy Eight'", "Icons_vehicles_vehicle_aef_m4a3e8_sherman", "Icons_portraits_vehicle_aef_m4a3e8_sherman_s_portrait", "Icons_symbols_vehicle_aef_m4a3e8_sherman_symbol", "she", "she", M::Vehicle, "data/art/armies/aef/vehicles/m4a3e8_sherman_easy_8/m4a3e8_sherman_easy_8.rgm"),
    row("m5a1_stuart_squad_mp", F::UsForces, "M5A1 Stuart", "Icons_vehicles_vehicle_aef_m5a1_stuart", "Icons_portraits_vehicle_aef_m5a1_stuart_s_portrait", "Icons_symbols_vehicle_aef_m5a1_stuart_symbol", "st5", "stu", M::Vehicle, "data/art/armies/aef/vehicles/m5a1_stuart/m5a1_stuart.rgm"),
    row("m7b1_priest_squad_mp", F::UsForces, "M7B1 'Priest' Howitzer Motor Carriage", "Icons_vehicles_vehicle_aef_m7b1_priest", "Icons_portraits_vehicle_aef_m7b1_s_portrait", "Icons_symbols_vehicle_aef_m7b1_priest_symbol", "arm", "pst", M::Vehicle, "data/art/armies/aef/vehicles/m7b1_priest/m7b1_priest.rgm"),
    row("m8_greyhound_squad_mp", F::UsForces, "M8 Greyhound", "Icons_vehicles_vehicle_aef_m8_greyhound", "Icons_portraits_vehicle_aef_m8_greyhound_s_portrait", "Icons_symbols_vehicle_aef_m8_greyhound_symbol", "arm", "gry", M::Vehicle, "data/art/armies/aef/vehicles/m8_greyhound/m8_greyhound.rgm"),
    row("m8a1_hmc_squad_mp", F::UsForces, "M8A1 Howitzer Motor Carriage", "Icons_vehicles_vehicle_aef_m8a1_hmc", "Icons_portraits_vehicle_aef_m8a1_hmc_s_portrait", "Icons_symbols_vehicle_aef_m8a1_hmc_symbol", "arm", "hmc", M::Vehicle, "data/art/armies/aef/vehicles/m8a1_hmc/m8a1_hmc.rgm"),
    row("major_squad_mp", F::UsForces, "Major", "Icons_units_unit_aef_officer_major", "Icons_portraits_unit_aef_major_s_portrait", "Icons_symbols_unit_aef_officer_major_symbol", "maj", "maj", M::Infantry, ""),
    row("paratrooper_combat_group_squad_mp", F::UsForces, "Paratroopers", "Icons_units_unit_aef_paratroopers", "Icons_portraits_unit_aef_paratrooper_s_portrait", "Icons_symbols_unit_aef_paratroopers_symbol", "par", "gen", M::Infantry, ""),
    row("paratrooper_squad_mp", F::UsForces, "Paratroopers", "Icons_units_unit_aef_paratroopers", "Icons_portraits_unit_aef_paratrooper_s_portrait", "Icons_symbols_unit_aef_paratroopers_symbol", "par", "gen", M::Infantry, ""),
    row("pathfinder_squad_mp", F::UsForces, "Pathfinders", "Icons_units_unit_aef_pathfinders", "Icons_portraits_unit_aef_pathfinder_s_portrait", "Icons_symbols_unit_aef_pathfinders_symbol", "pth", "pth", M::Infantry, ""),
    row("pathfinder_squad_recon_mp", F::UsForces, "I&R Pathfinders", "Icons_units_unit_aef_pathfinders", "Icons_portraits_unit_aef_pathfinder_s_portrait", "Icons_symbols_unit_aef_pathfinders_i_and_r_symbol", "pth", "pth", M::Infantry, ""),
    row("ranger_squad_commander_mp", F::UsForces, "Rangers", "Icons_units_unit_aef_ranger", "Icons_portraits_unit_aef_ranger_s_portrait", "Icons_symbols_unit_aef_rangers_symbol", "rng", "gen", M::Infantry, ""),
    row("rear_echelon_squad_mp", F::UsForces, "Rear Echelon Troops", "Icons_units_unit_aef_rear_echelon_troops", "Icons_portraits_unit_aef_rear_echelon_s_portrait", "Icons_symbols_unit_aef_rear_echelon_troops_symbol", "ech", "ret", M::Infantry, ""),
    row("riflemen_cavalry_squad_mp", F::UsForces, "Cavalry Riflemen", "Icons_units_unit_aef_assault_riflemen", "Icons_portraits_unit_aef_assault_rifleman_s_portrait", "Icons_symbols_cr_symbol", "rfs", "rfs", M::Infantry, ""),
    row("riflemen_squad_mp", F::UsForces, "Riflemen", "Icons_units_unit_aef_riflemen", "Icons_portraits_unit_aef_rifleman_s_portrait", "Icons_symbols_unit_aef_riflemen_symbol", "rfs", "rfs", M::Infantry, ""),
    row("t34_calliope_squad_mp", F::UsForces, "M4 Sherman Calliope", "Icons_vehicles_vehicle_aef_calliope", "Icons_portraits_vehicle_aef_calliope_s_portrait", "Icons_symbols_vehicle_aef_calliope_symbol", "she", "she", M::Vehicle, "data/art/armies/aef/vehicles/m4a1_sherman_calliope/m4a1_sherman_calliope.rgm"),
    row("armored_car_sdkfz_234_squad_mp", F::Okw, "SdKfz 234 'Puma' Heavy Armored Car", "Icons_vehicles_vehicle_west_german_234_puma_armored_car", "Icons_portraits_vehicle_west_german_234_puma_armored_car_s_portrait", "Icons_symbols_vehicle_west_german_234_puma_armored_car_symbol", "pum", "pum", M::Vehicle, "data/art/armies/west_german/vehicles/puma_sdkfz_234/puma_sdkfz_234.rgm"),
    row("assault_pioneer_squad_mp", F::Okw, "Sturmpioneer Squad", "Icons_units_unit_west_german_sturmpioneers", "Icons_portraits_unit_west_german_assault_pioneer_s_portrait", "Icons_symbols_unit_west_german_sturmpioneers_symbol", "pio", "pio", M::Infantry, ""),
    row("fallschirmjager_squad_mp", F::Okw, "Fallschirmjäger", "Icons_units_unit_west_german_fallschirmjager", "Icons_portraits_unit_west_german_fallschirmjager_s_portrait", "Icons_symbols_unit_west_german_fallschirmjager_symbol", "inf", "fal", M::Infantry, ""),
    row("goliath_mp", F::Okw, "Goliath", "Icons_vehicles_vehicle_german_goliath", "Icons_portraits_vehicle_german_goliath_s_portrait", "Icons_symbols_vehicle_german_goliath_symbol", "gol", "gen", M::Vehicle, "data/art/armies/german/vehicles/goliath/goliath.rgm"),
    row("hetzer_squad_mp", F::Okw, "Flammpanzer 38 'Hetzer'", "Icons_vehicles_vehicle_west_german_hetzer", "Icons_portraits_vehicle_west_german_hetzer_s_portrait", "Icons_symbols_vehicle_west_german_hetzer_symbol", "mar", "gen", M::Vehicle, "data/art/armies/west_german/vehicles/hetzer/hetzer.rgm"),
    row("jaeger_light_infantry_recon_squad_mp", F::Okw, "Jaeger Light Infantry Recon Squad", "Icons_units_unit_west_german_jaegar", "Icons_portraits_unit_german_jaegar_light_s", "Icons_symbols_unit_west_german_jaeger_light_infantry_symbol", "jgr", "gen", M::Infantry, ""),
    row("jagdpanzer_tank_destroyer_squad_mp", F::Okw, "Jagdpanzer IV/70 (V)", "Icons_vehicles_vehicle_west_german_jagdpanzer", "Icons_portraits_vehicle_west_german_jagdpanzer_s_portrait", "Icons_symbols_vehicle_west_german_jagdpanzer_symbol", "arm", "jpz", M::Vehicle, "data/art/armies/west_german/vehicles/jagdpanzer_iv_sdkfz_162/jagdpanzer_iv_sdkfz_162.rgm"),
    row("jagdtiger_td_squad_mp", F::Okw, "\"Jagdtiger\" Panzerjäger Tiger Ausf. B", "Icons_vehicles_vehicle_west_german_jagdtiger", "Icons_portraits_vehicle_west_german_jagdtiger_s_portrait", "Icons_symbols_vehicle_west_german_jagdtiger_symbol", "arm", "jtg", M::Vehicle, "data/art/armies/west_german/vehicles/jagdtiger/jagdtiger.rgm"),
    row("king_tiger_squad_mp", F::Okw, "Tiger B 'Königstiger'", "Icons_vehicles_vehicle_west_german_king_tiger", "Icons_portraits_vehicle_west_german_king_tiger_s_portrait", "Icons_symbols_vehicle_west_german_king_tiger_symbol", "arm", "ktg", M::Vehicle, "data/art/armies/west_german/vehicles/king_tiger_sdkfz_182/king_tiger_sdkfz_182.rgm"),
    row("kubelwagen_squad_mp", F::Okw, "Kübelwagen", "Icons_vehicles_vehicle_west_german_kubelwagen", "Icons_portraits_vehicle_west_german_kubelwagon_s_portrait", "Icons_symbols_vehicle_west_german_kubelwagen_symbol", "arc", "kub", M::Vehicle, "data/art/armies/west_german/vehicles/kubelwagen/kubelwagen.rgm"),
    row("le_ig_18_inf_support_gun_squad_mp", F::Okw, "7.5cm le.IG 18 Infantry Support Gun", "Icons_vehicles_vehicle_west_german_ig18_infantry_support_gun", "Icons_portraits_vehicle_west_german_ig18_infantry_support_gun_s_portrait", "Icons_symbols_vehicle_west_german_ig18_infantry_support_gun_symbol", "art", "i18", M::TeamWeapon, "data/art/armies/west_german/weapons/le_ig_18_inf_support_gun/le_ig_18_inf_support_gun.rgm"),
    row("mg34_heavy_machine_gun_squad_mp", F::Okw, "MG34 Heavy Machine Gun Team", "Icons_units_unit_west_german_hmg_crew", "Icons_portraits_unit_west_german_hmg_crew_s", "Icons_symbols_unit_german_m1910_hmg_symbol", "hmg", "m34", M::TeamWeapon, "data/art/armies/west_german/weapons/mg34_heavy_tripod/mg34_heavy_tripod.rgm"),
    row("obersoldaten_squad_mp", F::Okw, "Obersoldaten", "Icons_units_unit_west_german_waffen_honor_guard", "Icons_portraits_unit_west_german_honor_guard_s_portrait", "Icons_symbols_unit_west_german_waffen_honor_guard_symbol", "hgd", "hgd", M::Infantry, ""),
    row("okw_howitzer_105mm_le_fh18_artillery_mp", F::Okw, "10.5cm leFH 18 Artillery", "Icons_vehicles_vehicle_german_howitzer", "Icons_portraits_vehicle_german_howitzer_105mm_s_portrait", "Icons_symbols_vehicle_german_howitzer_symbol", "art", "gen", M::TeamWeapon, "data/art/armies/german/weapons/artillery_105mm_lefh18/artillery_105mm_lefh18.rgm"),
    row("opel_blitz_squad_mp", F::Okw, "Opel Blitz Cargo Truck", "Icons_vehicles_opel_blitz_okw", "Icons_portraits_vehicle_west_german_opel_s_portrait", "Icons_symbols_west_german_opel_blitz", "veh", "gen", M::Vehicle, "data/art/armies/german/vehicles/opel_blitz/opel_blitz.rgm"),
    row("ostwind_squad_westgerman_mp", F::Okw, "Flakpanzer IV Ostwind", "Icons_vehicles_vehicle_west_german_ostwind_flak_panzer", "Icons_portraits_vehicle_west_german_ostwind_s_portrait", "Icons_symbols_vehicle_german_ostwind_flak_panzer_symbol", "ost", "gen", M::Vehicle, "data/art/armies/german/vehicles/ostwind_flak_panzer/ostwind_flak_panzer.rgm"),
    row("panther_ausf_g_squad_mp", F::Okw, "Panther PzKpfw V 'Medium' Tank", "Icons_vehicles_vehicle_west_german_panther", "Icons_portraits_vehicle_west_german_panther_s_portrait", "Icons_symbols_vehicle_west_german_panther_symbol", "pnt", "pnt", M::Vehicle, "data/art/armies/west_german/vehicles/panther_ausf_g/panther_ausf_g.rgm"),
    row("panther_commander_squad_mp", F::Okw, "Panther PzKpfw V Command Tank", "Icons_vehicles_vehicle_west_german_panther_command_tank", "Icons_portraits_vehicle_west_german_command_panther_s_portrait", "Icons_symbols_vehicle_west_german_panther_command_tank_symbol", "pnt", "pnt", M::Vehicle, "data/art/armies/west_german/vehicles/panther_ausf_g/panther_ausf_g.rgm"),
    row("panzer_ii_luchs_squad_mp", F::Okw, "Panzer II Ausf. L 'Luchs' Light Tank", "Icons_vehicles_vehicle_west_german_panzer_ii_luchs", "Icons_portraits_vehicle_west_german_panzer_ii_luchs_s_portrait", "Icons_symbols_vehicle_west_german_panzer_ii_luchs_symbol", "llt", "llt", M::Vehicle, "data/art/armies/west_german/vehicles/panzer_ii_luchs_sdkfz_123/panzer_ii_luchs_sdkfz_123.rgm"),
    row("panzer_iv_ausf_j_battle_group_mp", F::Okw, "Panzer IV Ausf. J Medium Tank", "Icons_vehicles_vehicle_west_german_panzer_iv", "Icons_portraits_vehicle_west_german_panzer_iv_s_portrait", "Icons_symbols_vehicle_west_german_panzer_iv_j", "pn4", "pn4", M::Vehicle, "data/art/armies/west_german/vehicles/panzer_iv_sdkfz_ausf_i/panzer_iv_sdkfz_ausf_i.rgm"),
    row("panzerfusilier_squad_mp", F::Okw, "Panzerfüsilier", "Icons_units_unit_west_german_panzerfusilier", "Icons_portraits_unit_west_german_panzerfusilier_s_portrait", "Icons_symbols_unit_west_german_panzerfusilier_symbol", "inf", "pfu", M::Infantry, ""),
    row("raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp", F::Okw, "Raketenwerfer 43 Anti-Tank Rocket Launcher", "Icons_vehicles_vehicle_west_german_raketenwerfer_43_at_gun", "Icons_portraits_vehicle_west_german_raketenwerfer_43_at_gun_s_portrait", "Icons_symbols_vehicle_west_german_raketenwerfer_43_at_gun_symbol", "pup", "pup", M::TeamWeapon, "data/art/armies/west_german/weapons/raketenwerfer/raketenwerfer.rgm"),
    row("scout_car_sdkfz221_mp", F::Okw, "Sd.Kfz. 221 Scout Car", "Icons_vehicles_vehicle_west_german_scout_car_221", "Icons_portraits_vehicle_german_221_scout_car_s_portrait", "Icons_symbols_scout_221_symbol", "hgd", "gen", M::Vehicle, "data/art/armies/german/vehicles/sdkfz_222/sdkfz_222.rgm"),
    row("sdkfz_251_17_flak_halftrack_squad_mp", F::Okw, "SdKfz 251/17 Flak Half-track", "Icons_vehicles_vehicle_west_german_halftrack_251_flak", "Icons_portraits_vehicle_west_german_halftrack_251_flak_s_portrait", "Icons_symbols_vehicle_west_german_halftrack_251_flak_symbol", "hft", "flk", M::Vehicle, "data/art/armies/west_german/vehicles/halftrack_sdkfz_251_flak/halftrack_sdkfz_251_flak.rgm"),
    row("sdkfz_251_20_ir_searchlight_halftrack_squad_mp", F::Okw, "SdKfz 251/20 Half-track w/ Infrared Searchlight", "Icons_vehicles_vehicle_west_german_halftrack_251_infrared", "Icons_portraits_vehicle_west_german_halftrack_251_infrared_s_portrait", "Icons_symbols_vehicle_west_german_halftrack_251_infrared_symbol", "uhu", "uhu", M::Vehicle, "data/art/armies/west_german/vehicles/halftrack_sdkfz_251_infrared/halftrack_sdkfz_251_infrared.rgm"),
    row("sdkfz_251_halftrack_squad_mp_2", F::Okw, "", "Icons_vehicles_vehicle_german_251_halftrack", "Icons_portraits_vehicle_german_251_halftrack_s_portrait", "Icons_symbols_vehicle_german_251_halftrack_symbol", "hft", "hft", M::Vehicle, "data/art/armies/german/vehicles/halftrack/halftrack.rgm"),
    row("sdkfz_251_wurfrahmen_40_halftrack_squad_mp", F::Okw, "SdKfz 251 \"Stuka zu Fuß\" Half-track", "Icons_vehicles_vehicle_west_german_halftrack_251_walking_stuka", "Icons_portraits_vehicle_west_german_halftrack_251_walking_stuka_s_portrait", "Icons_symbols_vehicle_west_german_halftrack_251_walking_stuka_symbol", "wsk", "wsk", M::Vehicle, "data/art/armies/west_german/vehicles/halftrack_sdkfz_251/halftrack_sdkfz_251.rgm"),
    row("sturmtiger_squad_mp", F::Okw, "Sturmtiger", "Icons_vehicles_vehicle_west_german_sturmtiger", "Icons_portraits_vehicle_west_german_sturmtiger_s_portrait", "Icons_symbols_vehicle_west_german_sturmtiger_symbol", "stg", "stg", M::Vehicle, "data/art/armies/west_german/vehicles/sturmtiger/sturmtiger.rgm"),
    row("sws_halftrack_squad_mp", F::Okw, "sWS Supply Half-track", "Icons_vehicles_vehicle_west_german_halftrack_sws", "Icons_portraits_vehicle_west_german_halftrack_sws_s_portrait", "Icons_symbols_vehicle_west_german_halftrack_sws_symbol", "sws", "sws", M::Vehicle, "data/art/armies/west_german/vehicles/sws_halftrack/sws_halftrack.rgm"),
    row("terror_officer_squad_mp", F::Okw, "Sturm Offizier", "Icons_units_unit_west_german_terror_officer", "Icons_portraits_unit_west_german_brigadefuhrer_s_portrait", "Icons_symbols_unit_west_german_terror_officer_symbol", "inf", "ofc", M::Infantry, ""),
    row("volksgrenadier_squad_mp", F::Okw, "Volksgrenadiers", "Icons_units_unit_west_german_volksgrenadiers", "Icons_portraits_unit_west_german_volksgrenadier_s_portrait", "Icons_symbols_unit_west_german_volksgrenadiers_symbol", "inf", "vlk", M::Infantry, ""),
    row("west_german_tiger_squad_mp", F::Okw, "Tiger PzKpfw VI", "Icons_vehicles_vehicle_german_tiger", "Icons_portraits_okw_tiger_portrait", "Icons_symbols_tiger_okw", "tgr", "tgr", M::Vehicle, "data/art/armies/german/vehicles/tiger/tiger.rgm"),
    row("aec_armoured_car_squad_mp", F::British, "AEC Mk. III 75mm Armored Car", "Icons_vehicles_vehicle_british_mkiii_armored_car", "Icons_portraits_vehicle_british_mkiii_armored_car_s_portrait", "Icons_symbols_vehicle_british_mkiii_armored_car_symbol", "aec", "aec", M::Vehicle, "data/art/armies/british/vehicles/aec_armoured_car/aec_armoured_car.rgm"),
    row("air_support_officer_squad_mp", F::British, "Assault Officer", "Icons_units_unit_british_officer", "Icons_portraits_unit_british_officer_s_portrait", "Icons_symbols_unit_british_officer_symbol", "ofc", "ofc", M::Infantry, ""),
    row("brit_3_inch_mortar_team_mp", F::British, "3-Inch Mortar Emplacement", "Icons_buildings_building_british_3_inch_mortar_emplacement", "Icons_portraits_building_british_3_inch_mortar_emplacement_s_portrait_", "Icons_symbols_building_unit_british_mortar_emplacement_1", "mep", "gen", M::TeamWeapon, "data/art/armies/british/structures/pit_mortar/pit_mortar.rgm"),
    row("brit_6_pounder_at_gun_squad_mp", F::British, "Ordnance QF 6-Pounder Anti-Tank Gun", "Icons_vehicles_vehicle_british_6_pounder_at_gun", "Icons_portraits_vehicle_british_6_pounder_at_gun_s_portrait", "Icons_symbols_vehicle_british_6_pounder_at_gun_symbol", "b06", "b06", M::TeamWeapon, "data/art/armies/aef/weapons/m1_57mm_antitank_gun/m1_57mm_antitank_gun.rgm"),
    row("brit_land_mattress_launcher_squad_mp", F::British, "'Land Mattress' Multiple Rocket Launcher", "Icons_vehicles_vehicle_british_land_mattress", "Icons_portraits_vehicle_british_land_mattress_s_portrait", "Icons_symbols_vehicle_british_land_mattress_symbol", "lmt", "lmt", M::TeamWeapon, "data/art/armies/british/weapons/3in_projector/3in_projector.rgm"),
    row("brit_medic_squad_mp", F::British, "British Medic Squad", "Icons_units_unit_british_medic", "Icons_portraits_unit_british_medic_s_portrait", "Icons_symbols_unit_aef_medic_symbol", "med", "gen", M::Infantry, ""),
    row("british_machine_gun_squad_mp", F::British, "Vickers Heavy Machine Gun Team", "Icons_units_unit_british_vickers_hmg", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_british_hmg_symbol", "hmg", "hmg", M::TeamWeapon, "data/art/armies/british/weapons/vickers_hmg/vickers_hmg.rgm"),
    row("centaur_aa_mk2_squad_mp", F::British, "Centaur AA Mk. II Cruiser Tank", "Icons_vehicles_vehicle_british_centaur_aa", "Icons_portraits_vehicle_british_centaur_aa_s_portrait", "Icons_symbols_vehicle_british_centaur_aa_symbol", "cur", "cur", M::Vehicle, "data/art/armies/british/vehicles/centaur_aa/centaur_aa.rgm"),
    row("churchill_avre_squad_mp", F::British, "Churchill AVRE", "Icons_vehicles_vehicle_british_churchill_avre", "Icons_portraits_vehicle_british_churchill_avre_s_portrait", "Icons_symbols_vehicle_british_churchill_avre_symbol", "cav", "cav", M::Vehicle, "data/art/armies/british/vehicles/churchill/churchill.rgm"),
    row("churchill_crocodile_mp", F::British, "Churchill Crocodile", "Icons_vehicles_vehicle_british_churchill_crocodile", "Icons_portraits_vehicle_british_churchill_crocodile_s_portrait", "Icons_symbols_vehicle_british_churchill_crocodile_symbol", "ccr", "ccr", M::Vehicle, "data/art/armies/british/vehicles/churchill/churchill.rgm"),
    row("churchill_default_squad_mp", F::British, "Churchill Mk. VII Infantry Tank", "Icons_vehicles_vehicle_british_churchill", "Icons_portraits_vehicle_british_churchill_s_portrait", "Icons_symbols_vehicle_british_churchill_symbol", "chu", "cmk", M::Vehicle, "data/art/armies/british/vehicles/churchill/churchill.rgm"),
    row("commando_squad_mp", F::British, "Commandos", "Icons_units_unit_british_commando", "Icons_portraits_unit_british_commando_s_portrait", "Icons_symbols_unit_british_commandos_symbol", "com", "com", M::Infantry, ""),
    row("comet_tank_squad_mp", F::British, "Comet Tank", "Icons_vehicles_vehicle_british_comet", "Icons_portraits_vehicle_british_comet_s_portrait", "Icons_symbols_vehicle_british_comet_symbol", "cmt", "cmt", M::Vehicle, "data/art/armies/british/vehicles/comet/comet.rgm"),
    row("cromwell_mk4_75mm_squad_mp", F::British, "Cromwell Mk. IV Cruiser Tank", "Icons_vehicles_vehicle_british_cromwell", "Icons_portraits_vehicle_british_cromwell_s_portrait", "Icons_symbols_vehicle_british_cromwell_symbol", "cmw", "cmw", M::Vehicle, "data/art/armies/british/vehicles/cromwell/cromwell.rgm"),
    row("glider_commandos_only_mp", F::British, "AS.58 Horsa Glider", "Icons_vehicles_vehicle_british_airspeed_horsa_glider", "Icons_portraits_vehicle_british_airspeed_horsa_glider_s_portrait", "Icons_symbols_vehicle_british_airspeed_horsa_glider_symbol", "stk", "gen", M::Vehicle, "data/art/armies/british/vehicles/horsa_glider/horsa_glider.rgm"),
    row("infiltration_commando_squad_mp", F::British, "Infiltration Commandos", "Icons_units_unit_british_commando", "Icons_portraits_unit_british_commando_s_portrait", "Icons_symbols_unit_british_commandos_symbol", "com", "com", M::Infantry, ""),
    row("m10_tank_destroyer_squad_british_mp", F::British, "M10 'Achilles' Tank Destroyer", "Icons_vehicles_vehicle_aef_m10_tank_destroyer", "Icons_portraits_m10_achillies_brit", "Icons_symbols_vehicle_aef_m10_tank_destroyer_symbol", "m10", "gen", M::Vehicle, "data/art/armies/aef/vehicles/m10_tank_destroyer/m10_tank_destroyer.rgm"),
    row("m1_81mm_mortar_british_squad_mp", F::British, "M1 81mm Mortar Team", "Icons_commander_brit_mortar", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol", "mtr", "gen", M::TeamWeapon, "data/art/armies/aef/weapons/m1_81mm_mortar/m1_81mm_mortar.rgm"),
    row("m3_halftrack_squad__resupply_mp", F::British, "M3 Half-track", "Icons_vehicles_vehicle_aef_halftrack_m3", "Icons_portraits_vehicle_aef_halftrack_m3_s_portrait", "Icons_symbols_vehicle_aef_halftrack_m3_symbol", "hft", "gen", M::Vehicle, "data/art/armies/aef/vehicles/m3_halftrack/m3_halftrack.rgm"),
    row("m5_halftrack_squad_brits_mp", F::British, "M5 Half-track Transport", "Icons_vehicles_vehicle_soviet_m5_halftrack", "Icons_portraits_m5_half_track_brit", "Icons_symbols_vehicle_soviet_m5_halftrack_symbol", "hft", "gen", M::Vehicle, "data/art/armies/soviet/vehicles/halftrack/halftrack.rgm"),
    row("sapper_squad_mp", F::British, "Royal Engineers", "Icons_units_unit_british_engineer", "Icons_portraits_unit_british_engineer_s_portrait", "Icons_symbols_unit_british_sappers_symbol", "eng", "eng", M::Infantry, ""),
    row("sapper_squad_recovery_mp", F::British, "Royal Engineer Recovery Squad", "Icons_units_unit_british_engineer_recovery", "Icons_portraits_unit_british_engineer_s_portrait", "Icons_symbols_unit_british_engineer_rec", "eng", "eng", M::Infantry, ""),
    row("sexton_spg_squad_mp", F::British, "Sexton Self-Propelled Artillery", "Icons_vehicles_vehicle_british_sexton", "Icons_portraits_vehicle_british_sexton_s_portrait", "Icons_symbols_vehicle_british_sexton_symbol", "sex", "gen", M::Vehicle, "data/art/armies/british/vehicles/sexton/sexton.rgm"),
    row("sherman_firefly_squad_mp", F::British, "Sherman Firefly", "Icons_vehicles_vehicle_british_sherman_firefly", "Icons_portraits_vehicle_british_sherman_firefly_s_portrait", "Icons_symbols_vehicle_british_sherman_firefly_symbol", "she", "sfi", M::Vehicle, "data/art/armies/british/vehicles/sherman_firefly/sherman_firefly.rgm"),
    row("sniper_british_squad_mp", F::British, ".55 cal Armor-Piercing Sniper", "Icons_units_unit_british_sniper", "Icons_portraits_unit_british_sniper_s_portrait", "Icons_symbols_unit_british_sniper_symbol", "sni", "sni", M::Infantry, ""),
    row("tommy_squad_assault_mp", F::British, "Assault Infantry Section", "Icons_units_brit_smg_section_8", "Icons_portraits_unit_british_assault_section_s", "Icons_symbols_bayonet_final", "tom", "tom", M::Infantry, ""),
    row("tommy_squad_mp", F::British, "Infantry Section", "Icons_units_unit_british_tommy_with_tommy", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_british_tommy_with_tommy_symbol", "tom", "tom", M::Infantry, ""),
    row("tommy_squad_raid_mp", F::British, "Raid Section", "Icons_units_unit_british_raid_section", "Icons_portraits_unit_british_raid_section_s", "Icons_symbols_unit_british_tommy_recon_symbol", "tom", "tom", M::Infantry, ""),
    row("tommy_squad_tank_hunter_mp", F::British, "Tank Hunter Infantry Section", "Icons_units_brit_at_section_5", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_infantry_section_symbol_at_black", "tom", "tom", M::Infantry, ""),
    row("universal_carrier_squad_mp", F::British, "Universal Carrier", "Icons_vehicles_vehicle_british_bren_carrier", "Icons_portraits_vehicle_british_bren_carrier_s_portrait", "Icons_symbols_vehicle_british_bren_carrier_symbol", "buc", "buc", M::Vehicle, "data/art/armies/british/vehicles/bren_carrier/bren_carrier.rgm"),
    row("valentine_observation_mp", F::British, "Command Valentine Mk. XI Tank", "Icons_vehicles_vehicle_british_valentine", "Icons_portraits_vehicle_british_valentine_s_portrait", "Icons_symbols_vehicle_british_valentine_symbol", "vlt", "gen", M::Vehicle, "data/art/armies/british/vehicles/valentine_command/valentine_command.rgm"),
];

/// The bare `sbps` stem of a squad's recorded blueprint (a path or `.rgd` name works).
fn stem_of(retail_squad: &str) -> &str {
    retail_squad
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(retail_squad)
        .trim_end_matches(".rgd")
}

/// The row of a squad's recorded retail `sbps`.
pub fn retail_squad_assets(retail_squad: &str) -> Option<&'static RetailSquadAssets> {
    let stem = stem_of(retail_squad);
    if stem.is_empty() {
        return None;
    }
    RETAIL_SQUAD_ASSETS
        .iter()
        .find(|row| row.sbps.eq_ignore_ascii_case(stem))
}

/// The row whose English screen name is exactly `display_name` (ignoring case), when
/// it is the only such squad in `faction`. A shared name (`Riflemen`) stays unresolved.
pub fn retail_squad_named(faction: Faction, display_name: &str) -> Option<&'static RetailSquadAssets> {
    let name = display_name.trim();
    if name.is_empty() {
        return None;
    }
    let mut found = RETAIL_SQUAD_ASSETS
        .iter()
        .filter(|row| row.faction == faction && row.screen_name.eq_ignore_ascii_case(name));
    let first = found.next()?;
    let same_art = |row: &RetailSquadAssets| {
        row.icon == first.icon && row.portrait == first.portrait && row.symbol == first.symbol
    };
    found.all(same_art).then_some(first)
}

/// The art of a squad in the hands of an army that is not its own.
#[derive(Clone, Copy, Debug)]
pub struct CapturedArt {
    pub sbps: &'static str,
    pub owner: Faction,
    pub icon: &'static str,
    pub portrait: &'static str,
    pub symbol: &'static str,
}

const fn captured(
    sbps: &'static str,
    owner: Faction,
    icon: &'static str,
    portrait: &'static str,
    symbol: &'static str,
) -> CapturedArt {
    CapturedArt { sbps, owner, icon, portrait, symbol }
}

/// What `squad_ui_ext/race_list` shows of a squad another army owns (a recrewed gun, a captured
/// vehicle), where it is not as its own army's row. A field that retail leaves empty there has
/// the row's. Printed by `print_captured_art` and checked against the installed game.
pub static RETAIL_CAPTURED_ART: &[CapturedArt] = &[
    captured("dshk_38_hmg_squad_mp", F::Wehrmacht, "Icons_commander_dshk_icon", "Icons_portraits_unit_german_mg42_crew_s_portrait", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol"),
    captured("dshk_38_hmg_squad_mp", F::UsForces, "Icons_commander_dshk_icon", "Icons_portraits_unit_aef_mg_crew_s_portrait", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol"),
    captured("dshk_38_hmg_squad_mp", F::Okw, "Icons_commander_dshk_icon", "Icons_portraits_unit_west_german_hmg_crew_s", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol"),
    captured("dshk_38_hmg_squad_mp", F::British, "Icons_commander_dshk_icon", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol"),
    captured("hm-120_38_mortar_squad_mp", F::Wehrmacht, "Icons_units_unit_german_granatwerfer_34_mortar", "Icons_portraits_unit_german_mortar_crew_s_portrait", "Icons_symbols_unit_german_m1938_120mm_mortar_symbol"),
    captured("hm-120_38_mortar_squad_mp", F::UsForces, "Icons_units_unit_soviet_mortar", "Icons_portraits_unit_aef_mortar_crew_s_portrait", "Icons_symbols_unit_german_m1938_120mm_mortar_symbol"),
    captured("hm-120_38_mortar_squad_mp", F::Okw, "Icons_units_unit_german_granatwerfer_34_mortar", "Icons_portraits_unit_german_mortar_crew_s_portrait", "Icons_symbols_unit_german_m1938_120mm_mortar_symbol"),
    captured("hm-120_38_mortar_squad_mp", F::British, "Icons_units_unit_soviet_mortar", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_german_m1938_120mm_mortar_symbol"),
    captured("kv-8_mp", F::UsForces, "Icons_vehicles_vehicle_soviet_kv8_flame", "Icons_portraits_vehicle_soviet_kv8_flamethrower_tank_s_portrait", "Icons_symbols_vehicle_soviet_kv8_symbol"),
    captured("m1910_maxim_heavy_machine_gun_squad_mp", F::Wehrmacht, "Icons_units_unit_soviet_mg", "Icons_portraits_unit_german_mg42_crew_s_portrait", "Icons_symbols_unit_soviet_mg_symbol"),
    captured("m1910_maxim_heavy_machine_gun_squad_mp", F::UsForces, "Icons_units_unit_soviet_mg", "Icons_portraits_unit_aef_mg_crew_s_portrait", "Icons_symbols_unit_soviet_mg_symbol"),
    captured("m1910_maxim_heavy_machine_gun_squad_mp", F::Okw, "Icons_units_unit_soviet_mg", "Icons_portraits_unit_west_german_hmg_crew_s", "Icons_symbols_unit_soviet_mg_symbol"),
    captured("m1910_maxim_heavy_machine_gun_squad_mp", F::British, "Icons_units_unit_soviet_mg", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_soviet_mg_symbol"),
    captured("m1937_53-k_45mm_at_gun_squad_mp", F::Wehrmacht, "Icons_vehicles_vehicle_german_pak_40_75mm_at_gun", "Icons_portraits_vehicle_soviet_m1937_45mm_at_gun_s_portrait", "Icons_symbols_vehicle_german_pak_40_75mm_at_gun_symbol"),
    captured("m1937_53-k_45mm_at_gun_squad_mp", F::Okw, "Icons_vehicles_vehicle_german_pak_40_75mm_at_gun", "Icons_portraits_vehicle_soviet_m1937_45mm_at_gun_s_portrait", "Icons_symbols_vehicle_german_pak_40_75mm_at_gun_symbol"),
    captured("pm-82_41_mortar_squad_mp", F::Wehrmacht, "Icons_units_unit_german_granatwerfer_34_mortar", "Icons_portraits_unit_german_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("pm-82_41_mortar_squad_mp", F::UsForces, "Icons_units_unit_soviet_mortar", "Icons_portraits_unit_aef_mortar_crew_s_portrait", "Icons_symbols_unit_soviet_mortar_symbol"),
    captured("pm-82_41_mortar_squad_mp", F::Okw, "Icons_units_unit_german_granatwerfer_34_mortar", "Icons_portraits_unit_german_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("pm-82_41_mortar_squad_mp", F::British, "Icons_units_unit_soviet_mortar", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_soviet_mortar_symbol"),
    captured("zis_6_supply_truck_mp", F::Wehrmacht, "Icons_vehicles_vehicle_soviet_su6_truck", "Icons_portraits_vehicle_soviet_us6_truck_s_portrait", "Icons_symbols_vehicle_german_opel_blitz_symbol"),
    captured("zis_6_supply_truck_mp", F::UsForces, "Icons_vehicles_vehicle_soviet_su6_truck", "Icons_portraits_vehicle_soviet_us6_truck_s_portrait", "Icons_symbols_vehicle_german_opel_blitz_symbol"),
    captured("zis_6_supply_truck_mp", F::Okw, "Icons_vehicles_vehicle_soviet_su6_truck", "Icons_portraits_vehicle_soviet_us6_truck_s_portrait", "Icons_symbols_vehicle_german_opel_blitz_symbol"),
    captured("zis_6_supply_truck_mp", F::British, "Icons_vehicles_vehicle_soviet_su6_truck", "Icons_portraits_vehicle_soviet_us6_truck_s_portrait", "Icons_symbols_vehicle_german_opel_blitz_symbol"),
    captured("mg42_heavy_machine_gun_squad_mp", F::Soviet, "Icons_units_unit_german_m1910_hmg", "Icons_portraits_unit_soviet_maxim_hmg_s_portrait", "Icons_symbols_unit_german_m1910_hmg_symbol"),
    captured("mg42_heavy_machine_gun_squad_mp", F::UsForces, "Icons_units_unit_german_m1910_hmg", "Icons_portraits_unit_aef_mg_crew_s_portrait", "Icons_symbols_unit_german_m1910_hmg_symbol"),
    captured("mg42_heavy_machine_gun_squad_mp", F::Okw, "Icons_units_unit_german_m1910_hmg", "Icons_portraits_unit_west_german_hmg_crew_s", "Icons_symbols_unit_german_m1910_hmg_symbol"),
    captured("mg42_heavy_machine_gun_squad_mp", F::British, "Icons_units_unit_german_m1910_hmg", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_german_m1910_hmg_symbol"),
    captured("mortar_team_81mm_mp", F::Soviet, "Icons_units_unit_soviet_mortar", "Icons_portraits_unit_soviet_mortar_crew_s_portrait", "Icons_symbols_unit_soviet_mortar_symbol"),
    captured("mortar_team_81mm_mp", F::UsForces, "Icons_units_unit_soviet_mortar", "Icons_portraits_unit_aef_mortar_crew_s_portrait", "Icons_symbols_unit_soviet_mortar_symbol"),
    captured("mortar_team_81mm_mp", F::British, "Icons_units_unit_soviet_mortar", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_soviet_mortar_symbol"),
    captured("panzer_iv_ausf_j_ostheer_mp", F::UsForces, "Icons_symbols_vehicle_west_german_panzer_iv_j", "Icons_portraits_panzer_iv_j_portrait", "Icons_symbols_vehicle_german_panzer_iv_symbol"),
    captured("panzer_iv_ausf_j_ostheer_mp", F::British, "Icons_vehicles_vehicle_west_german_panzer_iv", "Icons_portraits_panzer_iv_j_portrait", "Icons_symbols_vehicle_west_german_panzer_iv_j"),
    captured("puma_east_german_mp", F::Soviet, "Icons_vehicles_vehicle_german_puma_east", "Icons_portraits_vehicle_west_german_234_puma_armored_car_s_portrait", "Icons_symbols_vehicle_west_german_234_puma_armored_car_symbol"),
    captured("puma_east_german_mp", F::UsForces, "Icons_vehicles_vehicle_west_german_234_puma_armored_car", "Icons_portraits_vehicle_west_german_234_puma_armored_car_s_portrait", "Icons_symbols_vehicle_west_german_234_puma_armored_car_symbol"),
    captured("puma_east_german_mp", F::Okw, "Icons_vehicles_vehicle_west_german_234_puma_armored_car", "Icons_portraits_vehicle_west_german_234_puma_armored_car_s_portrait", "Icons_symbols_vehicle_west_german_234_puma_armored_car_symbol"),
    captured("puma_east_german_mp", F::British, "Icons_vehicles_vehicle_west_german_234_puma_armored_car", "Icons_portraits_vehicle_west_german_234_puma_armored_car_s_portrait", "Icons_symbols_vehicle_west_german_234_puma_armored_car_symbol"),
    captured("tiger_ace_squad_mp", F::Soviet, "Icons_vehicles_vehicle_german_tiger_ace", "Icons_portraits_vehicle_german_tiger_ace_s_portrait", "Icons_symbols_vehicle_german_tiger_ace_symbol"),
    captured("tiger_ace_squad_mp", F::UsForces, "Icons_vehicles_vehicle_german_tiger_ace", "Icons_portraits_vehicle_german_tiger_ace_s_portrait", "Icons_symbols_vehicle_german_tiger_ace_symbol"),
    captured("tiger_ace_squad_mp", F::Okw, "Icons_vehicles_vehicle_german_tiger_ace", "Icons_portraits_vehicle_german_tiger_ace_s_portrait", "Icons_symbols_vehicle_german_tiger_ace_symbol"),
    captured("tiger_ace_squad_mp", F::British, "Icons_vehicles_vehicle_german_tiger_ace", "Icons_portraits_vehicle_german_tiger_ace_s_portrait", "Icons_symbols_vehicle_german_tiger_ace_symbol"),
    captured("m1_81mm_mortar_squad_mp", F::Soviet, "Icons_units_unit_german_granatwerfer_34_mortar", "Icons_portraits_unit_soviet_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("m1_81mm_mortar_squad_mp", F::Wehrmacht, "Icons_units_unit_german_granatwerfer_34_mortar", "Icons_portraits_unit_german_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("m1_81mm_mortar_squad_mp", F::Okw, "Icons_units_unit_german_granatwerfer_34_mortar", "Icons_portraits_unit_german_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("m1_81mm_mortar_squad_mp", F::British, "Icons_units_unit_aef_mortar_crew", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("m2hb_50cal_hmg_squad_mp", F::Soviet, "Icons_units_unit_aef_hmg_m2hb", "Icons_portraits_unit_soviet_maxim_hmg_s_portrait", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol"),
    captured("m2hb_50cal_hmg_squad_mp", F::Wehrmacht, "Icons_units_unit_aef_hmg_m2hb", "Icons_portraits_unit_german_mg42_crew_s_portrait", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol"),
    captured("m2hb_50cal_hmg_squad_mp", F::Okw, "Icons_units_unit_aef_hmg_m2hb", "Icons_portraits_unit_west_german_volksgrenadier_s_portrait", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol"),
    captured("m2hb_50cal_hmg_squad_mp", F::British, "Icons_units_unit_aef_mg_crew", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_vehicle_soviet_dshk_38_50_cal_hmg_symbol"),
    captured("m4a3_76mm_sherman_squad_commander_mp", F::Soviet, "Icons_vehicles_vehicle_aef_m4a3_sherman", "Icons_portraits_vehicle_soviet_t34_76_s_portrait", "Icons_symbols_vehicle_aef_m4a3_sherman_symbol"),
    captured("m4a3_76mm_sherman_squad_commander_mp", F::Wehrmacht, "Icons_vehicles_vehicle_aef_m4a3_sherman", "Icons_portraits_vehicle_soviet_t34_76_s_portrait", "Icons_symbols_vehicle_aef_m4a3_sherman_symbol"),
    captured("m4a3_76mm_sherman_squad_commander_mp", F::Okw, "Icons_vehicles_vehicle_aef_m4a3_sherman", "Icons_portraits_vehicle_soviet_t34_76_s_portrait", "Icons_symbols_vehicle_aef_m4a3_sherman_symbol"),
    captured("m4a3_76mm_sherman_squad_commander_mp", F::British, "Icons_vehicles_vehicle_aef_m4a3_sherman", "Icons_portraits_vehicle_soviet_t34_76_s_portrait", "Icons_symbols_vehicle_aef_m4a3_sherman_symbol"),
    captured("assault_pioneer_squad_mp", F::Soviet, "Icons_units_unit_west_german_sturmpioneers", "Icons_portraits_unit_german_pioneer_s_portrait", "Icons_symbols_unit_west_german_sturmpioneers_symbol"),
    captured("assault_pioneer_squad_mp", F::Wehrmacht, "Icons_units_unit_west_german_sturmpioneers", "Icons_portraits_unit_german_pioneer_s_portrait", "Icons_symbols_unit_west_german_sturmpioneers_symbol"),
    captured("assault_pioneer_squad_mp", F::UsForces, "Icons_units_unit_west_german_sturmpioneers", "Icons_portraits_unit_german_pioneer_s_portrait", "Icons_symbols_unit_west_german_sturmpioneers_symbol"),
    captured("mg34_heavy_machine_gun_squad_mp", F::Soviet, "Icons_units_unit_west_german_mg34_hmg", "Icons_portraits_unit_soviet_maxim_hmg_s_portrait", "Icons_symbols_unit_german_m1910_hmg_symbol"),
    captured("mg34_heavy_machine_gun_squad_mp", F::Wehrmacht, "Icons_units_unit_west_german_mg34_hmg", "Icons_portraits_unit_german_mg42_crew_s_portrait", "Icons_symbols_unit_german_m1910_hmg_symbol"),
    captured("mg34_heavy_machine_gun_squad_mp", F::UsForces, "Icons_units_unit_west_german_mg34_hmg", "Icons_portraits_unit_aef_mg_crew_s_portrait", "Icons_symbols_unit_german_m1910_hmg_symbol"),
    captured("mg34_heavy_machine_gun_squad_mp", F::British, "Icons_units_unit_west_german_mg34_hmg", "Icons_portraits_unit_british_tommy_s_portrait", "Icons_symbols_unit_german_m1910_hmg_symbol"),
    captured("obersoldaten_squad_mp", F::Soviet, "Icons_units_unit_west_german_waffen_honor_guard", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_west_german_waffen_honor_guard_symbol"),
    captured("obersoldaten_squad_mp", F::Wehrmacht, "Icons_units_unit_west_german_waffen_honor_guard", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_west_german_waffen_honor_guard_symbol"),
    captured("obersoldaten_squad_mp", F::UsForces, "Icons_units_unit_west_german_waffen_honor_guard", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_west_german_waffen_honor_guard_symbol"),
    captured("opel_blitz_squad_mp", F::Soviet, "Icons_vehicles_vehicle_german_opel_blitz", "Icons_portraits_vehicle_german_opal_blitz_s_portrait", "Icons_symbols_west_german_opel_blitz"),
    captured("opel_blitz_squad_mp", F::Wehrmacht, "Icons_vehicles_opel_blitz_okw", "Icons_portraits_vehicle_german_opal_blitz_s_portrait", "Icons_symbols_west_german_opel_blitz"),
    captured("opel_blitz_squad_mp", F::British, "Icons_vehicles_opel_blitz_okw", "Icons_portraits_vehicle_german_opal_blitz_s_portrait", "Icons_symbols_west_german_opel_blitz"),
    captured("ostwind_squad_westgerman_mp", F::Soviet, "Icons_vehicles_vehicle_german_ostwind_flak_panzer", "Icons_portraits_vehicle_german_ostwind_s_portrait", "Icons_symbols_vehicle_german_ostwind_flak_panzer_symbol"),
    captured("ostwind_squad_westgerman_mp", F::Wehrmacht, "Icons_vehicles_vehicle_german_ostwind_flak_panzer", "Icons_portraits_vehicle_german_ostwind_s_portrait", "Icons_symbols_vehicle_german_ostwind_flak_panzer_symbol"),
    captured("ostwind_squad_westgerman_mp", F::UsForces, "Icons_vehicles_vehicle_german_ostwind_flak_panzer", "Icons_portraits_vehicle_german_ostwind_s_portrait", "Icons_symbols_vehicle_german_ostwind_flak_panzer_symbol"),
    captured("ostwind_squad_westgerman_mp", F::British, "Icons_vehicles_vehicle_german_ostwind_flak_panzer", "Icons_portraits_vehicle_german_ostwind_s_portrait", "Icons_symbols_vehicle_german_ostwind_flak_panzer_symbol"),
    captured("panzer_ii_luchs_squad_mp", F::Soviet, "Icons_portraits_vehicle_west_german_panzer_ii_luchs_s_portrait", "Icons_portraits_vehicle_west_german_panzer_ii_luchs_s_portrait", "Icons_symbols_vehicle_west_german_panzer_ii_luchs_symbol"),
    captured("panzer_ii_luchs_squad_mp", F::Wehrmacht, "Icons_portraits_vehicle_west_german_panzer_ii_luchs_s_portrait", "Icons_portraits_vehicle_west_german_panzer_ii_luchs_s_portrait", "Icons_symbols_vehicle_west_german_panzer_ii_luchs_symbol"),
    captured("panzer_ii_luchs_squad_mp", F::UsForces, "Icons_portraits_vehicle_west_german_panzer_ii_luchs_s_portrait", "Icons_portraits_vehicle_west_german_panzer_ii_luchs_s_portrait", "Icons_symbols_vehicle_west_german_panzer_ii_luchs_symbol"),
    captured("panzerfusilier_squad_mp", F::Soviet, "Icons_units_unit_west_german_panzerfusilier", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_west_german_panzerfusilier_symbol"),
    captured("panzerfusilier_squad_mp", F::Wehrmacht, "Icons_units_unit_west_german_panzerfusilier", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_west_german_panzerfusilier_symbol"),
    captured("panzerfusilier_squad_mp", F::UsForces, "Icons_units_unit_west_german_panzerfusilier", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_west_german_panzerfusilier_symbol"),
    captured("scout_car_sdkfz221_mp", F::Soviet, "Icons_vehicles_vehicle_german_222_armored_car", "Icons_portraits_vehicle_german_221_scout_car_s_portrait", "Icons_symbols_vehicle_german_222_armored_car_symbol"),
    captured("scout_car_sdkfz221_mp", F::Wehrmacht, "Icons_vehicles_vehicle_german_222_armored_car", "Icons_portraits_vehicle_german_221_scout_car_s_portrait", "Icons_symbols_vehicle_german_222_armored_car_symbol"),
    captured("scout_car_sdkfz221_mp", F::UsForces, "Icons_vehicles_vehicle_german_222_armored_car", "Icons_portraits_vehicle_german_221_scout_car_s_portrait", "Icons_symbols_vehicle_german_222_armored_car_symbol"),
    captured("scout_car_sdkfz221_mp", F::British, "Icons_vehicles_vehicle_german_222_armored_car", "Icons_portraits_vehicle_german_221_scout_car_s_portrait", "Icons_symbols_vehicle_german_222_armored_car_symbol"),
    captured("terror_officer_squad_mp", F::Soviet, "Icons_units_unit_west_german_terror_officer", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_west_german_terror_officer_symbol"),
    captured("terror_officer_squad_mp", F::Wehrmacht, "Icons_units_unit_west_german_terror_officer", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_west_german_terror_officer_symbol"),
    captured("terror_officer_squad_mp", F::UsForces, "Icons_units_unit_west_german_terror_officer", "Icons_portraits_unit_german_grenadiers_s_portrait", "Icons_symbols_unit_west_german_terror_officer_symbol"),
    captured("volksgrenadier_squad_mp", F::Soviet, "Icons_units_unit_west_german_volksgrenadiers", "Icons_portraits_unit_german_ostruppen_s_portrait", "Icons_symbols_unit_west_german_volksgrenadiers_symbol"),
    captured("volksgrenadier_squad_mp", F::Wehrmacht, "Icons_units_unit_west_german_volksgrenadiers", "Icons_portraits_unit_german_ostruppen_s_portrait", "Icons_symbols_unit_west_german_volksgrenadiers_symbol"),
    captured("volksgrenadier_squad_mp", F::UsForces, "Icons_units_unit_west_german_volksgrenadiers", "Icons_portraits_unit_german_ostruppen_s_portrait", "Icons_symbols_unit_west_german_volksgrenadiers_symbol"),
    captured("west_german_tiger_squad_mp", F::Soviet, "Icons_vehicles_vehicle_german_tiger", "Icons_portraits_okw_tiger_portrait", "Icons_symbols_vehicle_german_tiger_symbol"),
    captured("west_german_tiger_squad_mp", F::UsForces, "Icons_vehicles_vehicle_german_tiger", "Icons_portraits_okw_tiger_portrait", "Icons_symbols_vehicle_german_tiger_symbol"),
    captured("west_german_tiger_squad_mp", F::British, "Icons_vehicles_vehicle_german_tiger", "Icons_portraits_vehicle_german_tiger_s_portrait", "Icons_symbols_vehicle_german_tiger_symbol"),
    captured("british_machine_gun_squad_mp", F::Soviet, "Icons_units_unit_soviet_mg", "Icons_portraits_unit_soviet_maxim_hmg_s_portrait", "Icons_symbols_unit_british_hmg_symbol"),
    captured("british_machine_gun_squad_mp", F::Wehrmacht, "Icons_units_unit_german_m1910_hmg", "Icons_portraits_unit_german_mg42_crew_s_portrait", "Icons_symbols_unit_british_hmg_symbol"),
    captured("british_machine_gun_squad_mp", F::UsForces, "Icons_units_unit_aef_mg_crew", "Icons_portraits_unit_aef_mg_crew_s_portrait", "Icons_symbols_unit_british_hmg_symbol"),
    captured("british_machine_gun_squad_mp", F::Okw, "Icons_units_unit_west_german_mg34_hmg", "Icons_portraits_unit_west_german_hmg_crew_s", "Icons_symbols_unit_british_hmg_symbol"),
    captured("m1_81mm_mortar_british_squad_mp", F::Soviet, "Icons_units_unit_aef_mortar_crew", "Icons_portraits_unit_aef_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("m1_81mm_mortar_british_squad_mp", F::Wehrmacht, "Icons_units_unit_aef_mortar_crew", "Icons_portraits_unit_aef_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("m1_81mm_mortar_british_squad_mp", F::UsForces, "Icons_units_unit_aef_mortar_crew", "Icons_portraits_unit_aef_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("m1_81mm_mortar_british_squad_mp", F::Okw, "Icons_units_unit_aef_mortar_crew", "Icons_portraits_unit_aef_mortar_crew_s_portrait", "Icons_symbols_unit_german_granatwerfer_34_mortar_symbol"),
    captured("m5_halftrack_squad_brits_mp", F::Okw, "Icons_vehicles_vehicle_soviet_m5_halftrack", "Icons_portraits_vehicle_soviet_m5_halftrack_s_portrait", "Icons_symbols_vehicle_soviet_m5_halftrack_symbol"),
];

/// `(card icon, portrait, overhead symbol)` of a squad in the hands of `owner`.
pub fn retail_squad_art(
    owner: Faction,
    retail_squad: &str,
    display_name: &str,
) -> Option<(&'static str, &'static str, &'static str)> {
    let row = retail_squad_for(owner, retail_squad, display_name)?;
    let captured = RETAIL_CAPTURED_ART.iter().find(|c| c.owner == owner && c.sbps == row.sbps);
    Some(captured.map_or((row.icon, row.portrait, row.symbol), |c| (c.icon, c.portrait, c.symbol)))
}

/// The row for a fielded squad: its recorded `sbps`, else its unique screen name.
pub fn retail_squad_for(
    faction: Faction,
    retail_squad: &str,
    display_name: &str,
) -> Option<&'static RetailSquadAssets> {
    retail_squad_assets(retail_squad).or_else(|| retail_squad_named(faction, display_name))
}

/// Every card icon, portrait and overhead symbol of the 163 squads, sorted and unique,
/// for the `coh2ui.gfx` preload.
pub fn retail_squad_icon_symbols() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = RETAIL_SQUAD_ASSETS
        .iter()
        .flat_map(|row| [row.icon, row.portrait, row.symbol])
        .chain(RETAIL_CAPTURED_ART.iter().flat_map(|c| [c.icon, c.portrait, c.symbol]))
        .filter(|s| !s.is_empty())
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The "unit ready" announcer code of an `faction` squad, from its recorded `sbps` or
/// unique screen name. A squad of another army (a recrewed gun) is not answered here.
pub fn retail_announcer_code(
    faction: Faction,
    retail_squad: &str,
    display_name: &str,
) -> Option<&'static str> {
    retail_squad_for(faction, retail_squad, display_name)
        .filter(|row| row.faction == faction)
        .map(|row| row.announcer)
}

/// Every announcer code an army's squads use, `gen` included.
pub fn retail_announcer_codes(faction: Faction) -> impl Iterator<Item = &'static str> {
    RETAIL_SQUAD_ASSETS
        .iter()
        .filter(move |row| row.faction == faction)
        .map(|row| row.announcer)
}

/// The retail mesh class of a squad's recorded `sbps` (`None` when unknown).
pub fn retail_mesh_class(retail_squad: &str) -> Option<RetailMeshClass> {
    retail_squad_assets(retail_squad).map(|row| row.mesh_class)
}

/// Every sim role, for tests that must hold whatever role a squad was given.
#[cfg(test)]
pub(crate) const ALL_SQUAD_ROLES: [poz2_sim::SquadRole; 13] = [
    poz2_sim::SquadRole::Pioneer,
    poz2_sim::SquadRole::LineInfantry,
    poz2_sim::SquadRole::EliteInfantry,
    poz2_sim::SquadRole::Sniper,
    poz2_sim::SquadRole::ScoutVehicle,
    poz2_sim::SquadRole::MachineGun,
    poz2_sim::SquadRole::AtGun,
    poz2_sim::SquadRole::Mortar,
    poz2_sim::SquadRole::Halftrack,
    poz2_sim::SquadRole::AssaultGun,
    poz2_sim::SquadRole::LightTank,
    poz2_sim::SquadRole::TankDestroyer,
    poz2_sim::SquadRole::RocketArtillery,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{
        VehicleVoiceBank, speech_bank_for_squad, squad_voice_routes, unit_ready_code,
    };
    use crate::gui::{
        overhead_symbol_name, portrait_symbol_for_squad, roster_icon_for_squad,
        roster_icon_symbol, squad_retail_icons,
    };
    use crate::units::{PreloadedUnitArt, UnitArtKind, is_hidden_state_strip, is_wreck_material, parse_deployed_rgm};
    use poz2_rgd::{RgdFile, RgdTable, RgdValue};
    use poz2_sim::SquadRole;
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    fn live_vfs() -> Option<poz2_vfs::Vfs> {
        let dir = poz2_vfs::discover_coh2_install(None).ok()?;
        poz2_vfs::Vfs::mount(&dir, "english").ok()
    }

    fn fac_code(f: Faction) -> &'static str {
        f.code()
    }

    // -------------------------------------------------------------------------------
    // Offline: the table and every HUD, voice and mesh resolver that reads it
    // -------------------------------------------------------------------------------

    #[test]
    fn table_covers_every_playable_squad_once() {
        let kits = poz2_sim::offline_squad_kits();
        assert_eq!(kits.len(), 163);
        assert_eq!(RETAIL_SQUAD_ASSETS.len(), kits.len() + LIVE_ONLY_SQUADS.len());
        for stem in LIVE_ONLY_SQUADS {
            assert!(retail_squad_assets(stem).is_some() && !kits.values().any(|k| k.sbps == stem), "{stem}");
        }
        let stems: BTreeSet<&str> = RETAIL_SQUAD_ASSETS.iter().map(|r| r.sbps).collect();
        assert_eq!(stems.len(), RETAIL_SQUAD_ASSETS.len(), "duplicate sbps rows");
        for kit in kits.values() {
            let row = retail_squad_assets(&kit.sbps)
                .unwrap_or_else(|| panic!("{} has no M28 row", kit.sbps));
            assert_eq!(fac_code(row.faction), kit.faction, "{}", kit.sbps);
        }
        let mut by_army: BTreeMap<&str, usize> = BTreeMap::new();
        for row in &RETAIL_SQUAD_ASSETS {
            *by_army.entry(fac_code(row.faction)).or_default() += 1;
            assert!(!row.icon.is_empty() && !row.portrait.is_empty() && !row.symbol.is_empty(), "{}", row.sbps);
            assert!(!row.announcer.is_empty(), "{}", row.sbps);
            assert_eq!(row.mesh.is_empty(), row.mesh_class == RetailMeshClass::Infantry, "{}", row.sbps);
        }
        assert_eq!(by_army.len(), 5, "{by_army:?}");
        // A path or `.rgd` name resolves to the same row as the bare stem.
        assert_eq!(
            retail_squad_assets("sbps/races/soviet/soldiers/shock_troops_mp.rgd").map(|r| r.sbps),
            Some("shock_troops_mp")
        );
        assert!(retail_squad_assets("").is_none());
    }

    #[test]
    fn hud_card_portrait_and_overhead_art_come_from_the_sbps_first() {
        let mut checks = 0usize;
        for row in &RETAIL_SQUAD_ASSETS {
            for f in [row.faction, Faction::Soviet, Faction::British] {
                let want = retail_squad_art(f, row.sbps, "").unwrap();
                if f == row.faction {
                    assert_eq!(want, (row.icon, row.portrait, row.symbol), "{}", row.sbps);
                }
                assert_eq!(squad_retail_icons(f, row.sbps, ""), Some(want), "{}", row.sbps);
                assert_eq!(squad_retail_icons(f, row.sbps, "Riflemen"), Some(want), "{}", row.sbps);
                for role in ALL_SQUAD_ROLES {
                    for mortar in [false, true] {
                        assert_eq!(
                            roster_icon_for_squad(f, row.sbps, role, "", mortar),
                            want.0,
                            "{} {role:?}",
                            row.sbps
                        );
                        checks += 1;
                    }
                }
            }
        }
        assert_eq!(checks, RETAIL_SQUAD_ASSETS.len() * 3 * 13 * 2);
    }

    /// `main.rs` spawns the overhead decorator from the display name alone: a name only
    /// one squad of the army carries now resolves to that squad's retail art.
    #[test]
    fn name_only_resolvers_use_the_unique_retail_screen_name() {
        let mut unique = 0usize;
        for row in &RETAIL_SQUAD_ASSETS {
            let Some(named) = retail_squad_named(row.faction, row.screen_name) else {
                continue;
            };
            unique += 1;
            for role in ALL_SQUAD_ROLES {
                for mortar in [false, true] {
                    let name = row.screen_name;
                    assert_eq!(overhead_symbol_name(row.faction, role, name, mortar), named.symbol, "{name}");
                    assert_eq!(portrait_symbol_for_squad(row.faction, role, name, mortar), named.portrait, "{name}");
                    assert_eq!(roster_icon_symbol(row.faction, role, name, mortar), named.icon, "{name}");
                }
            }
        }
        assert!(unique >= 140, "only {unique} unique retail screen names");
        // Shared names stay with the role art unless the art is identical.
        assert!(retail_squad_named(Faction::Soviet, "").is_none());
    }

    /// The regressions this milestone fixed, by name.
    #[test]
    fn m28_insignia_portrait_and_card_fixes() {
        let art = |stem: &str| {
            let r = retail_squad_assets(stem).unwrap();
            squad_retail_icons(r.faction, stem, "").unwrap()
        };
        assert_eq!(art("guards_troops_mp").2, "Icons_symbols_unit_soviet_guards_symbol");
        assert_eq!(art("shock_troops_mp").2, "Icons_symbols_unit_soviet_shock_symbol");
        assert_eq!(art("commissar_squad_mp").2, "Icons_symbols_unit_soviet_officer_symbol");
        assert_eq!(art("kv-2_mp").2, "Icons_symbols_vehicle_soviet_kv2_heavy_tank_symbol");
        assert_eq!(art("kv-8_mp").2, "Icons_symbols_vehicle_soviet_kv8_symbol");
        assert_eq!(art("kv-1_commander_mp").2, "Icons_symbols_vehicle_soviet_kv1_heavy_tank_symbol");
        assert_eq!(art("zis_6_supply_truck_mp").2, "Icons_symbols_vehicle_soviet_su6_truck_symbol");
        assert_eq!(art("m1937_152mm_ml_20_artillery_mp").2, "Icons_symbols_vehicle_soviet_ml20_artillery_gun_symbol");
        assert_eq!(art("ostruppen_squad_mp").2, "Icons_symbols_unit_german_ostruppen_symbol");
        assert_eq!(art("elefant_tank_destroyer_squad_mp").2, "Icons_symbols_vehicle_german_elefant_tank_destroyer_symbol");
        assert_eq!(art("stug_iii_e_commander_squad_mp").2, "Icons_symbols_vehicle_german_stug_iii_e_symbol");
        assert_eq!(art("panzer_iv_command_squad_mp").2, "Icons_symbols_vehicle_german_panzer_iv_command_tank_symbol");
        assert_eq!(art("m7b1_priest_squad_mp").2, "Icons_symbols_vehicle_aef_m7b1_priest_symbol");
        assert_eq!(art("m10_tank_destroyer_squad_mp").2, "Icons_symbols_vehicle_aef_m10_tank_destroyer_symbol");
        assert_eq!(art("ranger_squad_commander_mp").2, "Icons_symbols_unit_aef_rangers_symbol");
        assert_eq!(art("riflemen_cavalry_squad_mp").2, "Icons_symbols_cr_symbol");
        assert_eq!(art("assault_engineer_squad_mp").2, "Icons_symbols_unit_aef_assault_engineers_symbol");
        assert_eq!(art("dodge_wc51_50cal_squad_mp").2, "Icons_symbols_vehicle_aef_wc51_50cal_symbol");
        assert_eq!(art("hetzer_squad_mp").2, "Icons_symbols_vehicle_west_german_hetzer_symbol");
        assert_eq!(art("jaeger_light_infantry_recon_squad_mp").2, "Icons_symbols_unit_west_german_jaeger_light_infantry_symbol");
        assert_eq!(art("sws_halftrack_squad_mp").2, "Icons_symbols_vehicle_west_german_halftrack_sws_symbol");
        assert_eq!(art("sexton_spg_squad_mp").2, "Icons_symbols_vehicle_british_sexton_symbol");
        assert_eq!(art("glider_commandos_only_mp").2, "Icons_symbols_vehicle_british_airspeed_horsa_glider_symbol");
        assert_eq!(art("m10_tank_destroyer_squad_british_mp").1, "Icons_portraits_m10_achillies_brit");
        assert_eq!(art("m1910_maxim_heavy_machine_gun_squad_mp").1, "Icons_portraits_unit_soviet_maxim_hmg_s_portrait");
    }

    /// #35: a team weapon shows the crew of the army that has it, whichever that is.
    #[test]
    fn every_team_weapon_shows_its_owners_crew() {
        let preloaded = retail_squad_icon_symbols();
        for row in RETAIL_SQUAD_ASSETS.iter().filter(|r| r.mesh_class == RetailMeshClass::TeamWeapon) {
            for owner in Faction::all() {
                let (icon, portrait, symbol) = squad_retail_icons(owner, row.sbps, row.screen_name).unwrap();
                for name in [icon, portrait, symbol] {
                    assert!(preloaded.binary_search(&name).is_ok(), "{} of {owner:?}: {name}", row.sbps);
                }
            }
        }
        let maxim = |owner| squad_retail_icons(owner, "m1910_maxim_heavy_machine_gun_squad_mp", "").unwrap().1;
        for (owner, crew) in [
            (Faction::Soviet, "Icons_portraits_unit_soviet_maxim_hmg_s_portrait"),
            (Faction::Wehrmacht, "Icons_portraits_unit_german_mg42_crew_s_portrait"),
            (Faction::Okw, "Icons_portraits_unit_west_german_hmg_crew_s"),
            (Faction::UsForces, "Icons_portraits_unit_aef_mg_crew_s_portrait"),
            (Faction::British, "Icons_portraits_unit_british_tommy_s_portrait"),
        ] {
            assert_eq!(maxim(owner), crew);
        }
        for c in RETAIL_CAPTURED_ART {
            assert_ne!(retail_squad_assets(c.sbps).expect("a row").faction, c.owner, "{}", c.sbps);
        }
    }

    #[test]
    fn live_captured_art_matches_the_archives() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let ours: Vec<_> = RETAIL_CAPTURED_ART
            .iter()
            .map(|c| (c.sbps, c.owner, [c.icon, c.portrait, c.symbol].map(str::to_string)))
            .collect();
        assert_eq!(ours, live_captured_art(&vfs), "print_captured_art prints the rows anew");
    }

    #[test]
    fn every_retail_squad_icon_portrait_and_symbol_is_preloaded() {
        let pre = retail_squad_icon_symbols();
        for row in &RETAIL_SQUAD_ASSETS {
            for name in [row.icon, row.portrait, row.symbol] {
                assert!(pre.binary_search(&name).is_ok(), "{name} not preloaded");
            }
        }
        assert!(pre.len() > 300, "{} names", pre.len());
    }

    fn sim_resource(world: poz2_sim::SimWorld) -> crate::SimResource {
        crate::SimResource {
            world,
            ais: Vec::new(),
            ai1_model_bridge: None,
            paused: false,
            speed_mult: 1.0,
            accumulator: 0.0,
            fog_pov: crate::FogPov::Team0Blue,
            show_gizmos: false,
            use_splat_ground: false,
            active_net: crate::lobby::NetMode::Offline,
            local_player_id: 0,
            slot_controllers: Vec::new(),
            pending_net_cmds: Vec::new(),
        }
    }

    /// The overhead decorator `main.rs` spawned with a role-guessed symbol wears the
    /// squad's retail insignia after one update; one drawn with no symbol gets it.
    #[test]
    fn overhead_decorator_wears_the_squads_retail_symbol() {
        use bevy::prelude::*;
        let mut world = crate::gui::m9_w3_lane_b_hud_tests::world_with_faction(Faction::Soviet);
        let guards = world.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
        let priest = world.spawn_squad(0, SquadRole::RocketArtillery).unwrap();
        for (id, stem) in [(guards, "guards_troops_mp"), (priest, "m7b1_priest_squad_mp")] {
            let sq = world.squads.get_mut(&id).unwrap();
            sq.retail_squad = stem.to_string();
            sq.display_name = "Unrelated".to_string();
        }
        let penal = crate::handle_from_u128::<Image>(28_001);
        let guards_sym = crate::handle_from_u128::<Image>(28_002);
        let priest_sym = crate::handle_from_u128::<Image>(28_003);
        let mut handles = HashMap::new();
        handles.insert("Icons_symbols_unit_soviet_penal_battalion_symbol".to_string(), penal.clone());
        handles.insert("Icons_symbols_unit_soviet_guards_symbol".to_string(), guards_sym.clone());
        handles.insert("Icons_symbols_vehicle_aef_m7b1_priest_symbol".to_string(), priest_sym.clone());

        let mut app = App::new();
        app.insert_resource(sim_resource(world));
        app.insert_resource(crate::gui::UiIconBank { handles });
        app.add_systems(Update, crate::gui::sync_m28_overhead_symbols);
        let shield_node = || Node {
            width: Val::Px(32.0),
            height: Val::Px(42.0),
            ..default()
        };
        // Guards: main.rs drew the Penal symbol.
        let g_root = app.world_mut().spawn((Node::default(), crate::OverheadHealthBarUi { squad_id: guards })).id();
        let g_shield = app.world_mut().spawn(shield_node()).id();
        let g_tint = app.world_mut().spawn((ImageNode::default(), crate::OverheadShieldTint { squad_id: guards })).id();
        let g_sym = app
            .world_mut()
            .spawn((ImageNode::new(penal.clone()), Node { width: Val::Px(20.0), height: Val::Px(20.0), ..default() }))
            .id();
        app.world_mut().entity_mut(g_shield).add_children(&[g_tint, g_sym]);
        let tint_before = app.world().get::<ImageNode>(g_tint).unwrap().image.clone();
        app.world_mut().entity_mut(g_root).add_child(g_shield);
        // Priest: main.rs found no symbol at all.
        let p_root = app.world_mut().spawn((Node::default(), crate::OverheadHealthBarUi { squad_id: priest })).id();
        let p_shield = app.world_mut().spawn(shield_node()).id();
        app.world_mut().entity_mut(p_root).add_child(p_shield);

        app.update();
        assert_eq!(app.world().get::<ImageNode>(g_sym).unwrap().image, guards_sym);
        assert_eq!(app.world().get::<ImageNode>(g_tint).unwrap().image, tint_before, "shield tint untouched");
        let p_kids: Vec<Entity> = app.world().get::<Children>(p_shield).map(|c| c.to_vec()).unwrap_or_default();
        assert_eq!(p_kids.len(), 1);
        assert_eq!(app.world().get::<ImageNode>(p_kids[0]).unwrap().image, priest_sym);
        for root in [g_root, p_root] {
            assert!(app.world().get::<crate::gui::M28OverheadSymbolChecked>(root).is_some());
        }
        // Checked once: a later frame leaves the decorator alone, until the squad changes hands.
        app.world_mut().get_mut::<ImageNode>(g_sym).unwrap().image = penal.clone();
        app.update();
        assert_eq!(app.world().get::<ImageNode>(g_sym).unwrap().image, penal);
        app.world_mut().resource_mut::<crate::SimResource>().world.squads.get_mut(&guards).unwrap().owner = 1;
        app.update();
        assert_eq!(app.world().get::<ImageNode>(g_sym).unwrap().image, guards_sym);
    }

    #[test]
    fn select_and_order_voices_never_leave_the_squads_army() {
        let mut checks = 0usize;
        for row in &RETAIL_SQUAD_ASSETS {
            for role in ALL_SQUAD_ROLES {
                for mortar in [false, true] {
                    for (stem, name) in [(row.sbps, row.screen_name), ("", row.screen_name), (row.sbps, "")] {
                        for route in squad_voice_routes(row.faction, role, stem, name, mortar).into_iter().flatten() {
                            assert_eq!(route.faction(), row.faction, "{} {role:?} -> {route:?}", row.sbps);
                            checks += 1;
                        }
                    }
                }
            }
        }
        assert!(checks >= RETAIL_SQUAD_ASSETS.len() * 13 * 2 * 3, "{checks}");
        // The old leak: western light vehicles spoke with the Soviet scout-car crew.
        for (f, stem) in [
            (Faction::UsForces, "m20_utility_car_squad_mp"),
            (Faction::Okw, "kubelwagen_squad_mp"),
            (Faction::British, "universal_carrier_squad_mp"),
            (Faction::Wehrmacht, "scoutcar_sdkfz222_mp"),
        ] {
            for route in squad_voice_routes(f, SquadRole::ScoutVehicle, stem, "", false).into_iter().flatten() {
                assert_ne!(route.faction(), Faction::Soviet, "{stem}");
            }
        }
        for bank in VehicleVoiceBank::ALL {
            let (sel, mov) = bank.clip_prefixes();
            assert_eq!(&sel[..2], &mov[..2], "{bank:?}");
        }
    }

    #[test]
    fn dedicated_retail_crews_speak_for_their_vehicles() {
        use VehicleVoiceBank as B;
        let bank = |stem: &str| {
            let r = retail_squad_assets(stem).unwrap();
            speech_bank_for_squad(r.faction, SquadRole::LightTank, stem, "")
        };
        assert_eq!(bank("churchill_default_squad_mp"), Some(B::UkChurchill));
        assert_eq!(bank("churchill_crocodile_mp"), Some(B::UkChurchill));
        assert_eq!(bank("cromwell_mk4_75mm_squad_mp"), Some(B::UkCromwell));
        assert_eq!(bank("sherman_firefly_squad_mp"), Some(B::UkSherman));
        assert_eq!(bank("aec_armoured_car_squad_mp"), Some(B::UkAec));
        assert_eq!(bank("universal_carrier_squad_mp"), Some(B::UkCarrier));
        assert_eq!(bank("m10_tank_destroyer_squad_british_mp"), Some(B::UkTankCrew));
        assert_eq!(bank("dodge_wc51_squad_mp"), Some(B::UsfWc51));
        assert_eq!(bank("m8_greyhound_squad_mp"), Some(B::UsfGreyhound));
        assert_eq!(bank("kubelwagen_squad_mp"), Some(B::OkwKubelwagen));
        assert_eq!(bank("armored_car_sdkfz_234_squad_mp"), Some(B::OkwPuma));
        assert_eq!(bank("sdkfz_251_halftrack_squad_mp_2"), Some(B::OkwSdkfz251));
        assert_eq!(bank("panzerwerfer_squad_mp"), Some(B::WehPanzerwerfer));
        for row in RETAIL_SQUAD_ASSETS.iter().filter(|r| r.mesh_class == RetailMeshClass::Vehicle) {
            for role in ALL_SQUAD_ROLES.into_iter().filter(|r| r.is_vehicle()) {
                if let Some(b) = speech_bank_for_squad(row.faction, role, row.sbps, row.screen_name) {
                    assert_eq!(b.faction(), row.faction, "{} {role:?} -> {b:?}", row.sbps);
                }
            }
        }
    }

    #[test]
    fn unit_ready_announcer_is_the_audited_line_for_every_squad() {
        let mut checks = 0usize;
        for row in &RETAIL_SQUAD_ASSETS {
            for role in ALL_SQUAD_ROLES {
                for mortar in [false, true] {
                    assert_eq!(unit_ready_code(row.faction, role, row.sbps, "", mortar), row.announcer, "{} {role:?}", row.sbps);
                    assert_eq!(unit_ready_code(row.faction, role, row.sbps, "Unrelated", mortar), row.announcer, "{}", row.sbps);
                    if retail_squad_named(row.faction, row.screen_name).is_some_and(|n| n.announcer == row.announcer) {
                        assert_eq!(unit_ready_code(row.faction, role, "", row.screen_name, mortar), row.announcer, "{}", row.screen_name);
                    }
                    checks += 1;
                }
            }
            assert!(crate::audio::unit_ready_codes(row.faction).contains(&row.announcer), "{} {} not loaded", row.sbps, row.announcer);
        }
        assert_eq!(checks, RETAIL_SQUAD_ASSETS.len() * 13 * 2);
    }

    /// A squad is never announced with a line another (different) unit of its army owns.
    #[test]
    fn no_squad_is_announced_as_another_unit() {
        // Lines whose subtitles name a class, not one unit: `sb_int_unc_maxgen` says
        // "Heavy Machine gun team prepared for combat" / "MG squad awaiting orders", so
        // the DShK (whose own `hmg` code has no Soviet line) shares it with the Maxim.
        // Every army's `hft` line ("Half-track has arrived", "Halftrack ready for action")
        // names the vehicle class, so the 250s, the M15A1 and the OKW 251 share it.
        let class_lines: &[(Faction, &str)] = &[
            (Faction::Soviet, "max"),
            (Faction::Soviet, "hft"),
            (Faction::Wehrmacht, "hft"),
            (Faction::UsForces, "hft"),
            (Faction::Okw, "hft"),
            (Faction::British, "hft"),
        ];
        for row in &RETAIL_SQUAD_ASSETS {
            if row.announcer == "gen"
                || row.announcer == row.speech_code
                || class_lines.contains(&(row.faction, row.announcer))
            {
                continue;
            }
            for other in RETAIL_SQUAD_ASSETS.iter().filter(|o| o.faction == row.faction && o.sbps != row.sbps) {
                if other.speech_code == row.announcer {
                    assert!(
                        other.mesh == row.mesh && other.mesh_class == row.mesh_class,
                        "{} says `{}`, the line of {}",
                        row.sbps,
                        row.announcer,
                        other.sbps
                    );
                }
            }
        }
        let code = |stem: &str| {
            let r = retail_squad_assets(stem).unwrap();
            unit_ready_code(r.faction, SquadRole::LightTank, stem, r.screen_name, false)
        };
        // Wrong-vehicle and wrong-unit lines before Milestone 28.
        assert_eq!(code("ostwind_squad_mp"), "ost", "was the Panzer IV line");
        assert_eq!(code("ostwind_squad_westgerman_mp"), "gen", "was the 251 flak line");
        assert_eq!(code("ostruppen_squad_mp"), "gen", "was the Ostwind line");
        assert_eq!(code("panzer_grenadier_squad_mp"), "hpg", "was the Grenadier line");
        assert_eq!(code("urban_assault_panzer_grenadier_squad_mp"), "hpg");
        assert_eq!(code("okw_howitzer_105mm_le_fh18_artillery_mp"), "gen", "was the mortar line");
        assert_eq!(code("m1931_203mm_b-4_howitzer_artillery_commander_mp"), "gen", "was the mortar line");
        assert_eq!(code("m1937_152mm_ml_20_artillery_mp"), "gen", "was the mortar line");
        assert_eq!(code("mortar_250_halftrack_squad_mp"), "hft", "was the mortar team line");
        assert_eq!(code("scout_car_sdkfz221_mp"), "gen");
        assert_eq!(code("glider_commandos_only_mp"), "gen", "was the commando line");
        // Their own retail lines, missing before.
        assert_eq!(code("obersoldaten_squad_mp"), "hgd");
        assert_eq!(code("churchill_default_squad_mp"), "cmk");
        assert_eq!(code("churchill_avre_squad_mp"), "cav");
        assert_eq!(code("brit_6_pounder_at_gun_squad_mp"), "b06");
        assert_eq!(code("m15a1_aa_halftrack_squad_mp"), "hft");
        assert_eq!(code("mechanized_250_halftrack_mp"), "hft");
        assert_eq!(code("sdkfz_251_halftrack_squad_mp_2"), "hft");
        assert_eq!(code("sdkfz_251_wurfrahmen_40_halftrack_squad_mp"), "wsk");
        // Every tank the brief names keeps its own (or its family's) line.
        for (stem, want) in [
            ("tiger_ace_squad_mp", "tgr"),
            ("panther_squad_mp", "pnt"),
            ("jagdpanzer_tank_destroyer_squad_mp", "jpz"),
            ("stug_iii_squad_mp", "stu"),
            ("brummbar_squad_mp", "brm"),
            ("m4a3_sherman_squad_mp", "she"),
            ("m4a3e8_sherman_easy_8_squad_mp", "she"),
            ("m36_tank_destroyer_squad_mp", "m36"),
            ("m10_tank_destroyer_squad_mp", "m10"),
            ("m5a1_stuart_squad_mp", "stu"),
            ("m7b1_priest_squad_mp", "pst"),
            ("t34_calliope_squad_mp", "she"),
            ("cromwell_mk4_75mm_squad_mp", "cmw"),
            ("sherman_firefly_squad_mp", "sfi"),
            ("churchill_crocodile_mp", "ccr"),
            ("aec_armoured_car_squad_mp", "aec"),
            ("su-85_mp", "s85"),
            ("su-76m_mp", "s76"),
            ("kv-1_commander_mp", "kv1"),
            ("kv-8_mp", "gen"),
            ("kv-2_mp", "gen"),
            ("is-2_mp", "is2"),
            ("isu-152_mp", "isu"),
            ("t_34_85_squad_mp", "t34"),
            ("t-70m_mp", "t70"),
            ("katyusha_bm-13n_squad_mp", "kat"),
        ] {
            assert_eq!(code(stem), want, "{stem}");
        }
    }

    fn retail_paths() -> HashMap<UnitArtKind, &'static str> {
        PreloadedUnitArt::retail_targets().into_iter().collect()
    }

    /// Every vehicle hull and crewed gun of the 163 squads routes to its retail `.rgm`,
    /// whatever role the sim gave the squad.
    #[test]
    fn team_weapons_and_vehicles_route_to_their_retail_mesh() {
        let paths = retail_paths();
        let path = |k: UnitArtKind| paths.get(&k).copied().unwrap_or("<none>");
        let mut wrong = Vec::new();
        let mut routed = 0usize;
        for row in &RETAIL_SQUAD_ASSETS {
            let code = fac_code(row.faction);
            match row.mesh_class {
                RetailMeshClass::Infantry => continue,
                RetailMeshClass::Vehicle => {
                    for role in ALL_SQUAD_ROLES.into_iter().filter(|r| r.is_vehicle()) {
                        let kind = UnitArtKind::for_retail_squad(code, role, row.sbps, row.screen_name);
                        routed += 1;
                        if path(kind) != row.mesh {
                            wrong.push(format!("{} {role:?} -> {kind:?} {}, retail {}", row.sbps, path(kind), row.mesh));
                        }
                    }
                }
                RetailMeshClass::TeamWeapon => {
                    for role in ALL_SQUAD_ROLES {
                        let got = if role.is_vehicle() {
                            Some(UnitArtKind::for_retail_squad(code, role, row.sbps, row.screen_name))
                        } else {
                            UnitArtKind::crew_weapon_for_retail_squad(code, role, row.sbps, role == SquadRole::Mortar)
                        };
                        routed += 1;
                        let got_path = got.map_or("<none>", path);
                        if got_path != row.mesh {
                            wrong.push(format!("{} {role:?} -> {got:?} {got_path}, retail {}", row.sbps, row.mesh));
                        }
                    }
                }
            }
        }
        assert!(routed > 600, "{routed}");
        assert!(wrong.is_empty(), "{} wrong meshes:\n{}", wrong.len(), wrong.join("\n"));
    }

    #[test]
    fn hidden_state_strips_are_recognised_by_name() {
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mortar = names(&["GEO_81mm_barrel", "GEO_81mm_base", "GEO_81mm_Carried01"]);
        assert!(is_hidden_state_strip("GEO_81mm_Carried01", &mortar));
        assert!(!is_hidden_state_strip("GEO_81mm_barrel", &mortar));
        let only_carried = names(&["GEO_Carried_Box"]);
        assert!(!is_hidden_state_strip("GEO_Carried_Box", &only_carried), "a lone carried prop stays");
        let tank = names(&["Hull", "CRS_Orphan_01", "orphans_wheel_01", "DST_leg_01_orphan", "WRK_Orphan_02"]);
        for n in ["CRS_Orphan_01", "orphans_wheel_01", "DST_leg_01_orphan", "WRK_Orphan_02"] {
            assert!(is_hidden_state_strip(n, &tank), "{n}");
        }
        assert!(!is_hidden_state_strip("Hull", &tank));
        let gun = names(&["GEO_Chassis", "GEO_bullet"]);
        assert!(is_hidden_state_strip("GEO_bullet", &gun));
        let ptrs = names(&["rifle_ptrs41", "rifle_ptrs41_folded"]);
        assert!(is_hidden_state_strip("rifle_ptrs41_folded", &ptrs));
        assert!(!is_hidden_state_strip("rifle_ptrs41", &ptrs));
        let ml20 = names(&["healthy_base", "LOD_healthy_base", "LOD_healthy_leg_left"]);
        assert!(is_hidden_state_strip("LOD_healthy_base", &ml20));
        assert!(is_hidden_state_strip("LOD_healthy_leg_left", &ml20));
        let lod_only = names(&["LOD_healthy_base"]);
        assert!(!is_hidden_state_strip("LOD_healthy_base", &lod_only), "a model of LOD_ tags keeps them");
        assert!(is_wreck_material("sherman_wreck") && is_wreck_material("m5a1_stuart_wreak"));
        assert!(is_wreck_material("MAT_Tiger_Wrecked") && !is_wreck_material("tiger"));
    }

    // -------------------------------------------------------------------------------
    // Live archives: the zero-drift gate
    // -------------------------------------------------------------------------------

    /// Every `info` under `race_list`, with the race its entry is for (`ext_key`; empty: any).
    fn race_infos<'a>(t: &'a RgdTable, out: &mut Vec<(String, &'a RgdTable)>) {
        if let Some(info) = t.get("info").and_then(RgdValue::as_table) {
            out.push((text(t, "ext_key").to_ascii_lowercase(), info));
            return;
        }
        for e in &t.entries {
            if let RgdValue::Table(c) | RgdValue::List(c) = &e.value {
                race_infos(c, out);
            }
        }
    }

    /// What `squad_ui_ext` shows of the squad in `rgd` when `owner` has it.
    fn info_for(rgd: &RgdFile, owner: Faction) -> Option<&RgdTable> {
        let mut infos = Vec::new();
        race_infos(rgd.root.get("squad_ui_ext").and_then(RgdValue::as_table)?, &mut infos);
        let of = |key: &str| infos.iter().find(|(race, _)| race == key).map(|(_, info)| *info);
        of(owner.code()).or_else(|| of(""))
    }

    /// `(icon, portrait, symbol)` of an `info`.
    fn art_of(info: &RgdTable) -> [String; 3] {
        let portrait = ["portrait_name_summer", "portrait_name", "portrait_name_winter"]
            .map(|k| text(info, k))
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        [text(info, "icon_name"), portrait, text(info, "symbol_icon_name")]
    }

    /// The `sbps` records of the installed game, by stem.
    fn live_sbps(vfs: &poz2_vfs::Vfs) -> HashMap<String, RgdFile> {
        vfs.iter()
            .filter(|e| e.vfs_path.starts_with("attrib/") && e.vfs_path.contains("/sbps/") && e.vfs_path.ends_with(".rgd"))
            .filter_map(|e| {
                let stem = e.vfs_path.rsplit('/').next()?.trim_end_matches(".rgd").to_string();
                retail_squad_assets(&stem)?;
                Some((stem, RgdFile::parse(&vfs.read(&e.vfs_path).ok()?).ok()?))
            })
            .collect()
    }

    /// What [`RETAIL_CAPTURED_ART`] has to hold: the art of every squad under every other army,
    /// where retail draws it unlike its own army's. A field retail leaves empty keeps its own.
    fn live_captured_art(vfs: &poz2_vfs::Vfs) -> Vec<(&'static str, Faction, [String; 3])> {
        let records = live_sbps(vfs);
        let mut out = Vec::new();
        for row in &RETAIL_SQUAD_ASSETS {
            let rgd = records.get(row.sbps).unwrap_or_else(|| panic!("{} not in the archives", row.sbps));
            let own = [row.icon, row.portrait, row.symbol];
            for owner in Faction::all() {
                let Some(info) = info_for(rgd, owner).filter(|_| owner != row.faction) else { continue };
                let mut art = art_of(info);
                for (field, own) in art.iter_mut().zip(own) {
                    if field.is_empty() {
                        *field = own.to_string();
                    }
                }
                if art != own {
                    out.push((row.sbps, owner, art));
                }
            }
        }
        out
    }

    #[test]
    #[ignore = "prints the rows of RETAIL_CAPTURED_ART"]
    fn print_captured_art() {
        let vfs = live_vfs().expect("the game");
        for (sbps, owner, [icon, portrait, symbol]) in live_captured_art(&vfs) {
            println!("    captured(\"{sbps}\", F::{owner:?}, \"{icon}\", \"{portrait}\", \"{symbol}\"),");
        }
    }

    fn text(t: &RgdTable, k: &str) -> String {
        t.get(k).and_then(RgdValue::as_str).unwrap_or("").to_string()
    }

    /// Every row matches `squad_ui_ext` in the installed `AttribArchive.sga`, and every
    /// icon, portrait and symbol decodes from the installed `coh2ui.gfx`.
    #[test]
    fn live_squad_ui_ext_and_coh2ui_gfx_match_every_row() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let records = live_sbps(&vfs);
        let mut mismatched = Vec::new();
        for row in &RETAIL_SQUAD_ASSETS {
            let rgd = records.get(row.sbps).unwrap_or_else(|| panic!("{} not in AttribArchive", row.sbps));
            let info = info_for(rgd, row.faction).unwrap_or_else(|| panic!("{} has no squad_ui_ext", row.sbps));
            let [icon, portrait, symbol] = art_of(info);
            let speech = info
                .get("speech_code_3")
                .and_then(RgdValue::as_table)
                .map(|c| text(c, "code_1").to_ascii_lowercase())
                .unwrap_or_default();
            for (what, live, ours) in [
                ("icon_name", icon, row.icon),
                ("portrait", portrait, row.portrait),
                ("symbol_icon_name", symbol, row.symbol),
                ("speech_code_3", speech, row.speech_code),
            ] {
                if live != ours {
                    mismatched.push(format!("{} {what}: retail {live}, ours {ours}", row.sbps));
                }
            }
        }
        assert!(mismatched.is_empty(), "{} drifted:\n{}", mismatched.len(), mismatched.join("\n"));

        let atlas = poz2_art::GfxIconAtlas::parse_from_vfs(&vfs).expect("coh2ui.gfx");
        let names = retail_squad_icon_symbols();
        let missing: Vec<&&str> = names.iter().filter(|n| !atlas.has_icon(n)).collect();
        assert!(missing.is_empty(), "{} missing from coh2ui.gfx: {missing:?}", missing.len());
        let decoded = atlas.load_icons(&vfs, &names);
        let undecoded: Vec<&&str> = names.iter().filter(|n| !decoded.contains_key(**n)).collect();
        assert!(undecoded.is_empty(), "{} did not decode: {undecoded:?}", undecoded.len());
        // And the HUD preload carries every one of them.
        let pre = crate::gui::PreloadedUiIcons::load_with_kits(&vfs, &[]);
        for n in &names {
            assert!(pre.icons.contains_key(*n), "{n} not in the HUD preload");
        }
    }

    fn unc_prefix(f: Faction) -> &'static str {
        match f {
            Faction::Soviet => "sb_int_unc_",
            Faction::Wehrmacht => "xb_gan_unc_",
            Faction::UsForces => "ab_int_unc_",
            Faction::Okw => "wb_int_unc_",
            Faction::British => "cb_int_unc_",
        }
    }

    /// Every announcer line exists in the installed sound archives, every squad whose own
    /// `speech_code_3` line exists says it (or a documented line of its own unit), and
    /// every Milestone 28 crew bank has select barks.
    #[test]
    fn live_announcer_lines_and_crew_banks_exist() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let files: Vec<String> = vfs
            .iter()
            .filter(|e| e.vfs_path.contains("/speech/") && e.vfs_path.ends_with(".smf"))
            .map(|e| e.vfs_path.rsplit('/').next().unwrap_or("").to_string())
            .collect();
        let has_line = |f: Faction, code: &str| {
            let p = format!("{}{code}gen_", unc_prefix(f));
            files.iter().any(|n| n.starts_with(&p))
        };
        // Lines that name the unit better than its speech code's (checked by subtitle).
        let documented: &[&str] = &[
            "m21_mortar_halftrack_squad_mp",
            "sdkfz_251_17_flak_halftrack_squad_mp",
            "sherman_firefly_squad_mp",
            "scout_car_sdkfz221_mp",
            // Not by subtitle: its code is the one any machine gun has, and this army has a line
            // under the gun's own name.
            "mg34_heavy_machine_gun_squad_mp",
        ];
        for row in &RETAIL_SQUAD_ASSETS {
            assert!(row.announcer == "gen" || has_line(row.faction, row.announcer), "{}: no `{}` line", row.sbps, row.announcer);
            assert!(has_line(row.faction, "gen"), "{:?} has no generic line", row.faction);
            if has_line(row.faction, row.speech_code) && row.announcer != row.speech_code {
                assert!(documented.contains(&row.sbps), "{} skips its own `{}` line", row.sbps, row.speech_code);
            }
        }
        use VehicleVoiceBank as B;
        for bank in [
            B::UsfWc51,
            B::UsfGreyhound,
            B::OkwSdkfz251,
            B::OkwKubelwagen,
            B::OkwPuma,
            B::WehPanzerwerfer,
            B::UkChurchill,
            B::UkCromwell,
            B::UkSherman,
            B::UkTankCrew,
            B::UkAec,
            B::UkCarrier,
        ] {
            let (sel, mov) = bank.clip_prefixes();
            assert!(files.iter().any(|n| n.starts_with(sel)), "{bank:?}: no {sel}");
            assert!(files.iter().any(|n| n.starts_with(mov)), "{bank:?}: no {mov}");
        }
    }

    fn tris(m: &poz2_art::RgmModel) -> usize {
        m.submeshes.iter().map(|s| s.indices.len() / 3).sum()
    }

    /// Every team weapon and vehicle mesh of the 163 squads loads with no carried,
    /// packed, folded, wreck, debris or duplicate-LOD part, with sane geometry.
    #[test]
    fn live_meshes_draw_no_hidden_state_part_and_stand_upright() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let meshes: BTreeSet<&str> = RETAIL_SQUAD_ASSETS.iter().map(|r| r.mesh).filter(|m| !m.is_empty()).collect();
        assert_eq!(meshes.len(), 87, "distinct team-weapon and vehicle meshes");
        let leak = |n: &str| {
            let l = n.to_ascii_lowercase();
            l.contains("carried")
                || l.starts_with("crs_")
                || l.starts_with("wrk_")
                || l.starts_with("dst_")
                || l.contains("orphan")
                || l.ends_with("_folded")
                || l.starts_with("wreck_")
                || l.starts_with("dead_")
                || l.starts_with("husk_")
                || l.starts_with("packed_")
                || l == "geo_bullet"
        };
        let mut problems = Vec::new();
        let mut trimmed = BTreeSet::new();
        for &path in &meshes {
            let bytes = vfs.read(path).unwrap_or_else(|_| panic!("{path} missing"));
            let names = std::cell::RefCell::new(Vec::<String>::new());
            let _ = poz2_art::RgmModel::parse_with_strip_filter(&bytes, |n| {
                names.borrow_mut().push(n.to_string());
                false
            });
            let names = names.into_inner();
            for n in names.iter().filter(|n| !is_hidden_state_strip(n, &names)) {
                if leak(n) && names.iter().any(|o| !leak(o)) {
                    problems.push(format!("{path}: draws `{n}`"));
                }
            }
            let every = poz2_art::RgmModel::parse(&bytes).unwrap();
            let model = parse_deployed_rgm(path, &bytes).unwrap();
            if tris(&model) < tris(&every) {
                trimmed.insert(path.rsplit('/').next().unwrap().to_string());
            }
            if model.submeshes.is_empty() || tris(&model) == 0 {
                problems.push(format!("{path}: nothing left to draw"));
                continue;
            }
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for sub in &model.submeshes {
                if is_wreck_material(&sub.material_name) {
                    problems.push(format!("{path}: wreck material {}", sub.material_name));
                }
                if sub.positions.is_empty() || sub.indices.iter().any(|&i| i as usize >= sub.positions.len()) {
                    problems.push(format!("{path}: bad indices in {}", sub.name));
                }
                if sub.normals.iter().flatten().any(|v| !v.is_finite()) {
                    problems.push(format!("{path}: non-finite normal in {}", sub.name));
                }
                for &i in &sub.indices {
                    let p = sub.positions[i as usize];
                    for a in 0..3 {
                        if !p[a].is_finite() {
                            problems.push(format!("{path}: non-finite vertex"));
                        }
                        lo[a] = lo[a].min(p[a]);
                        hi[a] = hi[a].max(p[a]);
                    }
                }
            }
            let height = hi[1] - lo[1];
            let span = (hi[0] - lo[0]).max(hi[2] - lo[2]);
            // The Horsa is 37 m across its ailerons and 8.9 m to the rudder tip; the
            // 3-inch mortar pit's wire stakes go 1.2 m into its dug-out ground.
            let glider = path.contains("horsa_glider");
            let dug_in = path.contains("/structures/");
            if lo[1] > 0.6 || lo[1] < if dug_in { -1.6 } else { -0.6 } {
                problems.push(format!("{path}: lowest point at y {:.2}", lo[1]));
            }
            if !(0.25..=if glider { 9.5 } else { 7.0 }).contains(&height) {
                problems.push(format!("{path}: height {height:.2}"));
            }
            if span > if glider { 40.0 } else { 14.0 } || span < 0.4 {
                problems.push(format!("{path}: span {span:.2}"));
            }
        }
        assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.join("\n"));
        // The meshes that drew hidden parts before Milestone 28 are trimmed now.
        for want in [
            "sherman_m4a3.rgm",
            "m4a3e8_sherman_easy_8.rgm",
            "m5a1_stuart.rgm",
            "m8a1_hmc.rgm",
            "churchill.rgm",
            "jagdtiger.rgm",
            "tiger.rgm",
            "m1_57mm_antitank_gun.rgm",
            "m2hb_50cal_machine_gun.rgm",
            "m1_81mm_mortar.rgm",
            "vickers_hmg.rgm",
            "artillery_152mm_ml20.rgm",
            "mg42_heavy_tripod.rgm",
            "mg34_heavy_tripod.rgm",
            "le_ig_18_inf_support_gun.rgm",
            "raketenwerfer.rgm",
        ] {
            assert!(trimmed.contains(want), "{want} not trimmed; trimmed: {trimmed:?}");
        }
    }

    /// The unit library loads a model for every mesh kind the 163 squads route to.
    #[test]
    fn live_unit_library_loads_every_routed_mesh() {
        let Some(vfs) = live_vfs() else {
            eprintln!("skipping: CoH2 install not found");
            return;
        };
        let paths = retail_paths();
        let mut kinds: BTreeMap<String, (UnitArtKind, &'static str)> = BTreeMap::new();
        for row in RETAIL_SQUAD_ASSETS.iter().filter(|r| r.mesh_class != RetailMeshClass::Infantry) {
            let code = fac_code(row.faction);
            let kind = match row.mesh_class {
                RetailMeshClass::Vehicle => UnitArtKind::for_retail_squad(code, SquadRole::LightTank, row.sbps, row.screen_name),
                _ => UnitArtKind::crew_weapon_for_retail_squad(code, SquadRole::AtGun, row.sbps, false).unwrap(),
            };
            kinds.insert(format!("{kind:?}"), (kind, paths[&kind]));
        }
        let art = PreloadedUnitArt::load_targets(&vfs, kinds.values().copied());
        let missing: Vec<&String> = kinds.iter().filter(|(_, (k, _))| !art.models.contains_key(k)).map(|(n, _)| n).collect();
        assert!(missing.is_empty(), "no model for {missing:?}");
        assert!(art.models.contains_key(&UnitArtKind::BritishHorsaGlider));
        assert!(art.models.contains_key(&UnitArtKind::BritishMortarPit));
    }
}
