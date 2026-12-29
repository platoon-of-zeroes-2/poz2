//! What each retail vehicle does by driving (`crush_ext` of its hull): the class of props it
//! flattens, how hard its weight is on ice, and whether it runs soldiers over.
//!
//! The rows are read from `sbps/races/**/squad_loadout_ext/unit_list` (the first entity with a
//! `crush_ext`) and that entity's `ebps/races/**/crush_ext/{default_crush_mode, ice_damage,
//! crushes_humans}` (`AttribArchive.sga`, 4.0.24336.0). Aircraft (`flight_ext`) have a
//! `crush_ext` too and roll over nothing; they are left out. Regenerate the rows with
//! `VEHICLE_CRUSH_TABLE=1 poz2 ranked-map-audit`;
//! `live_vehicle_crush_table_matches_the_archive` checks them.

use std::collections::BTreeMap;

use poz2_map::CrushTier;
use poz2_rgd::{RgdFile, RgdValue};
use poz2_vfs::Vfs;

/// `crush_ext` of a vehicle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleCrush {
    /// `default_crush_mode`; `None` for `crush_off`, which flattens nothing.
    pub tier: Option<CrushTier>,
    /// `ice_damage`.
    pub ice_damage: f32,
    /// `crushes_humans`.
    pub crushes_humans: bool,
}

/// The row of the squad blueprint `retail_squad`; `None` for one the game does not have.
pub fn retail_vehicle_crush(retail_squad: &str) -> Option<VehicleCrush> {
    RETAIL_VEHICLE_CRUSH
        .binary_search_by(|row| row.0.cmp(retail_squad))
        .ok()
        .map(|i| {
            let (_, tier, ice_damage, crushes_humans) = RETAIL_VEHICLE_CRUSH[i];
            VehicleCrush {
                tier,
                ice_damage,
                crushes_humans,
            }
        })
}

/// Read every row from the installed game.
pub fn read_vehicle_crush(vfs: &Vfs) -> BTreeMap<String, VehicleCrush> {
    let read = |path: &str| {
        vfs.read(path)
            .ok()
            .and_then(|b| RgdFile::parse(&b).ok())
            .map(|f| f.root)
    };
    let stem = |path: &str| {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        name.trim_end_matches(".rgd").to_ascii_lowercase()
    };
    let paths = |folder: &str| -> Vec<&str> {
        vfs.iter()
            .map(|e| e.vfs_path.as_str())
            .filter(|p| p.starts_with(folder) && p.ends_with(".rgd"))
            .collect()
    };
    let hulls: BTreeMap<String, &str> = paths("attrib/ebps/races/")
        .into_iter()
        .map(|p| (stem(p), p))
        .collect();
    let hull_crush = |entity: &str| {
        let root = read(hulls.get(&stem(entity))?)?;
        if root.get("flight_ext").is_some() {
            return None;
        }
        let crush = root.get("crush_ext").and_then(RgdValue::as_table)?.clone();
        let tier = match crush.get("default_crush_mode").and_then(RgdValue::as_str)? {
            "crush_light" => Some(CrushTier::Light),
            "crush_medium" => Some(CrushTier::Medium),
            "crush_heavy" => Some(CrushTier::Heavy),
            _ => None,
        };
        Some(VehicleCrush {
            tier,
            ice_damage: crush.get("ice_damage").and_then(RgdValue::as_f32)?,
            crushes_humans: crush.get("crushes_humans").and_then(RgdValue::as_bool)?,
        })
    };
    let mut rows = BTreeMap::new();
    for path in paths("attrib/sbps/races/") {
        let Some(root) = read(path) else { continue };
        let row = root
            .get_path(&["squad_loadout_ext", "unit_list"])
            .and_then(RgdValue::as_table)
            .and_then(|list| {
                list.entries.iter().find_map(|e| {
                    hull_crush(e.value.as_table()?.get("type").and_then(RgdValue::as_str)?)
                })
            });
        if let Some(row) = row
            && let Some(other) = rows.insert(stem(path), row)
            && other != row
        {
            eprintln!("CONFLICT {}: {other:?} and {row:?}", stem(path));
        }
    }
    rows
}

/// Print the source rows of the table.
pub fn print_vehicle_crush_table(vfs: &Vfs) {
    let rows = read_vehicle_crush(vfs);
    for (stem, row) in &rows {
        let tier = row
            .tier
            .map_or("None".into(), |t| format!("Some(CrushTier::{t:?})"));
        println!(
            "    ({stem:?}, {tier}, {:?}, {}),",
            row.ice_damage, row.crushes_humans
        );
    }
    eprintln!("{} rows", rows.len());
}

/// `(squad stem, class, ice damage, runs soldiers over)`, sorted by stem. Generated.
#[rustfmt::skip]
pub const RETAIL_VEHICLE_CRUSH: &[(&str, Option<CrushTier>, f32, bool)] = &[
    ("aec_armoured_car_squad_mp", Some(CrushTier::Light), 110.0, false),
    ("aef_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("armored_car_sdkfz_234_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("brummbar_squad", Some(CrushTier::Medium), 170.0, true),
    ("brummbar_squad_mp", Some(CrushTier::Heavy), 170.0, true),
    ("centaur_aa_mk2_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("churchill_avre_squad_mp", Some(CrushTier::Heavy), 170.0, true),
    ("churchill_crocodile_mp", Some(CrushTier::Heavy), 170.0, true),
    ("churchill_default_squad_mp", Some(CrushTier::Heavy), 170.0, true),
    ("comet_tank_squad_mp", Some(CrushTier::Heavy), 110.0, true),
    ("command_king_tiger_squad_mp", Some(CrushTier::Heavy), 225.0, true),
    ("cromwell_mk4_75mm_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("dodge_wc51_50cal_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("dodge_wc51_ambulance_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("dodge_wc51_pathfinder_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("dodge_wc51_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("elefant_tank_destroyer_squad", Some(CrushTier::Heavy), 225.0, true),
    ("elefant_tank_destroyer_squad_mp", Some(CrushTier::Heavy), 225.0, true),
    ("goliath_mp", None, 5.0, false),
    ("hetzer_squad_mp", Some(CrushTier::Medium), 170.0, true),
    ("infantry_250_halftrack_mp", Some(CrushTier::Light), 55.0, false),
    ("is-2", Some(CrushTier::Heavy), 225.0, true),
    ("is-2_mp", Some(CrushTier::Heavy), 225.0, true),
    ("is-2_tow", Some(CrushTier::Heavy), 225.0, true),
    ("isu-152", Some(CrushTier::Heavy), 170.0, true),
    ("isu-152_mp", Some(CrushTier::Heavy), 170.0, true),
    ("jagdpanzer_tank_destroyer_squad_mp", Some(CrushTier::Medium), 55.0, true),
    ("jagdtiger_td_squad_mp", Some(CrushTier::Heavy), 225.0, true),
    ("katyusha_bm-13n_squad", Some(CrushTier::Light), 55.0, false),
    ("katyusha_bm-13n_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("king_tiger_squad_mp", Some(CrushTier::Heavy), 225.0, true),
    ("kubelwagen_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("kv-1", Some(CrushTier::Heavy), 170.0, true),
    ("kv-1_commander_mp", Some(CrushTier::Heavy), 170.0, true),
    ("kv-1_mp", Some(CrushTier::Heavy), 170.0, true),
    ("kv-1_sp", Some(CrushTier::Heavy), 170.0, true),
    ("kv-2", Some(CrushTier::Heavy), 170.0, true),
    ("kv-2_mp", Some(CrushTier::Heavy), 170.0, true),
    ("kv-2_tow", Some(CrushTier::Heavy), 170.0, true),
    ("kv-2_tow_battle", Some(CrushTier::Heavy), 170.0, true),
    ("kv-8", Some(CrushTier::Heavy), 170.0, true),
    ("kv-8_mp", Some(CrushTier::Heavy), 170.0, true),
    ("m08_t_34_76_squad_smallpath", Some(CrushTier::Medium), 110.0, true),
    ("m10_tank_destroyer_squad_british_mp", Some(CrushTier::Medium), 110.0, true),
    ("m10_tank_destroyer_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("m15a1_aa_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("m20_utility_car_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("m21_mortar_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("m26_pershing_mp", Some(CrushTier::Heavy), 170.0, true),
    ("m36_tank_destroyer_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("m3_halftrack_assault_mp", Some(CrushTier::Light), 55.0, false),
    ("m3_halftrack_squad__resupply_mp", Some(CrushTier::Light), 55.0, false),
    ("m3_halftrack_squad_assault_mp", Some(CrushTier::Light), 55.0, false),
    ("m3_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("m3a1_scout_car_squad", Some(CrushTier::Light), 55.0, false),
    ("m3a1_scout_car_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("m4a3_76mm_sherman_bulldozer_squad_mp", Some(CrushTier::Heavy), 110.0, true),
    ("m4a3_76mm_sherman_squad_commander_mp", Some(CrushTier::Medium), 110.0, true),
    ("m4a3_76mm_sherman_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("m4a3_sherman_squad_demo_burnout", Some(CrushTier::Medium), 110.0, true),
    ("m4a3_sherman_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("m4a3e8_sherman_easy_8_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("m5_halftrack__assault_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("m5_halftrack_squad", Some(CrushTier::Light), 55.0, false),
    ("m5_halftrack_squad_brits_mp", Some(CrushTier::Light), 55.0, false),
    ("m5_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("m5a1_stuart_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("m7b1_priest_squad_mp", Some(CrushTier::Medium), 55.0, true),
    ("m8_greyhound_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("m8a1_hmc_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("mechanized_250_halftrack_grenadiers_mp", Some(CrushTier::Light), 55.0, false),
    ("mechanized_250_halftrack_mp", Some(CrushTier::Light), 55.0, false),
    ("mechanized_250_halftrack_tow", Some(CrushTier::Light), 55.0, false),
    ("mortar_250_halftrack_squad", Some(CrushTier::Light), 55.0, false),
    ("mortar_250_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("mortar_250_halftrack_squad_westgerman_mp", Some(CrushTier::Light), 55.0, false),
    ("opel_blitz_squad", Some(CrushTier::Light), 55.0, false),
    ("opel_blitz_squad_mp", Some(CrushTier::Light), 0.0, false),
    ("opel_blitz_supply_squad", Some(CrushTier::Light), 0.0, false),
    ("ostwind_squad", Some(CrushTier::Medium), 110.0, true),
    ("ostwind_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("ostwind_squad_westgerman_mp", Some(CrushTier::Medium), 110.0, true),
    ("panther_ausf_g_squad_mp", Some(CrushTier::Heavy), 170.0, true),
    ("panther_commander_squad_mp", Some(CrushTier::Heavy), 170.0, true),
    ("panther_squad", Some(CrushTier::Heavy), 170.0, true),
    ("panther_squad_mp", Some(CrushTier::Heavy), 170.0, true),
    ("panzer_ii_luchs_squad_dummy_mp", Some(CrushTier::Light), 55.0, false),
    ("panzer_ii_luchs_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("panzer_iv_ausf_j_battle_group_mp", Some(CrushTier::Medium), 110.0, true),
    ("panzer_iv_ausf_j_ostheer_mp", Some(CrushTier::Medium), 110.0, true),
    ("panzer_iv_command_squad", Some(CrushTier::Medium), 110.0, true),
    ("panzer_iv_command_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("panzer_iv_squad", Some(CrushTier::Medium), 110.0, true),
    ("panzer_iv_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("panzer_iv_squad_tutorial", Some(CrushTier::Medium), 110.0, true),
    ("panzer_iv_stubby_squad", Some(CrushTier::Medium), 110.0, true),
    ("panzer_iv_stubby_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("panzer_mg_squad", Some(CrushTier::Medium), 110.0, true),
    ("panzerwerfer_squad", Some(CrushTier::Light), 55.0, true),
    ("panzerwerfer_squad_mp", Some(CrushTier::Light), 75.0, true),
    ("pm_m3_halftrack_squad_omcg", Some(CrushTier::Light), 55.0, false),
    ("puma_east_german_mp", Some(CrushTier::Light), 55.0, false),
    ("scout_car_sdkfz221_mp", Some(CrushTier::Light), 55.0, false),
    ("scoutcar_223_squad", Some(CrushTier::Light), 55.0, false),
    ("scoutcar_sdkfz222", Some(CrushTier::Light), 55.0, false),
    ("scoutcar_sdkfz222_mp", Some(CrushTier::Light), 55.0, false),
    ("sdkfz_221_light_at_halftrack", Some(CrushTier::Light), 55.0, false),
    ("sdkfz_251_17_flak_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("sdkfz_251_20_ir_searchlight_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("sdkfz_251_20_ir_searchlight_halftrack_squad_sp", Some(CrushTier::Light), 55.0, false),
    ("sdkfz_251_halftrack_squad", Some(CrushTier::Light), 55.0, false),
    ("sdkfz_251_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("sdkfz_251_halftrack_squad_mp_2", Some(CrushTier::Light), 55.0, false),
    ("sdkfz_251_wurfrahmen_40_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("sexton_spg_squad_mp", Some(CrushTier::Medium), 55.0, true),
    ("sherman_firefly_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("soviet_76mm_sherman_mp", Some(CrushTier::Medium), 110.0, true),
    ("steam_train", Some(CrushTier::Heavy), 150.0, true),
    ("stug_iii_e_commander_squad_mp", Some(CrushTier::Medium), 55.0, true),
    ("stug_iii_e_squad", Some(CrushTier::Medium), 55.0, true),
    ("stug_iii_e_squad_mp", Some(CrushTier::Medium), 55.0, true),
    ("stug_iii_squad", Some(CrushTier::Medium), 55.0, true),
    ("stug_iii_squad_mp", Some(CrushTier::Medium), 55.0, true),
    ("sturmtiger_squad_mp", Some(CrushTier::Heavy), 170.0, true),
    ("su-76m", Some(CrushTier::Medium), 55.0, true),
    ("su-76m_mp", Some(CrushTier::Medium), 55.0, false),
    ("su-76m_tow", Some(CrushTier::Medium), 55.0, false),
    ("su-85", Some(CrushTier::Medium), 110.0, true),
    ("su-85_mp", Some(CrushTier::Medium), 110.0, true),
    ("sws_halftrack_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("sws_halftrack_squad_sp", Some(CrushTier::Light), 55.0, false),
    ("t-70m", Some(CrushTier::Light), 55.0, true),
    ("t-70m_mp", Some(CrushTier::Light), 55.0, false),
    ("t34_calliope_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("t_34_76_squad", Some(CrushTier::Medium), 110.0, true),
    ("t_34_76_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("t_34_85_advanced_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("t_34_85_squad", Some(CrushTier::Medium), 110.0, true),
    ("t_34_85_squad_mp", Some(CrushTier::Medium), 110.0, true),
    ("tiger_ace_squad_mp", Some(CrushTier::Heavy), 225.0, true),
    ("tiger_squad", Some(CrushTier::Heavy), 225.0, true),
    ("tiger_squad_mp", Some(CrushTier::Heavy), 225.0, true),
    ("tiger_squad_sp_a2_m02", Some(CrushTier::Heavy), 150.0, true),
    ("tiger_squad_tow", Some(CrushTier::Heavy), 225.0, true),
    ("universal_carrier_resupply", Some(CrushTier::Light), 55.0, false),
    ("universal_carrier_squad_mp", Some(CrushTier::Light), 55.0, false),
    ("us6_truck_squad", Some(CrushTier::Light), 55.0, false),
    ("valentine_mortar", Some(CrushTier::Medium), 55.0, true),
    ("valentine_observation_mp", Some(CrushTier::Medium), 110.0, false),
    ("west_german_tiger_squad_mp", Some(CrushTier::Heavy), 225.0, true),
    ("zis_6_supply_truck_mp", Some(CrushTier::Light), 0.0, false),
    ("zis_6_transport_truck", Some(CrushTier::Light), 55.0, false),
    ("zis_6_transport_truck_mp", Some(CrushTier::Light), 55.0, false),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_vehicle_crush_table_matches_the_archive() {
        for pair in RETAIL_VEHICLE_CRUSH.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{} before {}", pair[0].0, pair[1].0);
        }
        let Some(vfs) = poz2_vfs::discover_coh2_install(None)
            .ok()
            .and_then(|dir| Vfs::mount(&dir, "english").ok())
        else {
            return;
        };
        let retail = read_vehicle_crush(&vfs);
        assert_eq!(
            retail.keys().map(String::as_str).collect::<Vec<_>>(),
            RETAIL_VEHICLE_CRUSH.iter().map(|r| r.0).collect::<Vec<_>>()
        );
        for (stem, row) in &retail {
            assert_eq!(retail_vehicle_crush(stem), Some(*row), "{stem}");
        }
    }
}
