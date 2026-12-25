//! Milestone 44 lane A: shift-queued typed orders, tank wrecks as heavy cover and salvage,
//! per-model cover snapping and garrison window switching, Sherman HE/AP and vehicle smoke,
//! Hold Position, automatic minesweeper disarming, and destructible / repairable bridges.
//!
//! Retail sources (patch 4.0.24336.0, read live from `AttribArchive.sga`; the live tests in
//! `m44_sim_tests.rs` check the numbers below against the installed game):
//!
//! 1. **Queued orders.** [`crate::SimCommand::QueueOrder`] carries a typed [`QueuedOrder`]
//!    and rides the existing shift-queue (`Squad::order_queue`, hashed and snapshotted with
//!    the squad): a plain order clears it, a finished order pops the next one.
//!    [`SimWorld::queued_order_waypoints`] gives the renderer the queued ground points.
//! 2. **Wrecks.** `wrecked_m4a3_sherman` (and every other `wrecked_*` hull):
//!    `obj_cover_ext/cover_type` `tp_heavy`, `is_cover_directional`, `health_ext/hitpoints`
//!    270, `armor` 67, `impass_ext` light/medium/heavy flags ([`RETAIL_WRECKS`]: light hulls
//!    are crushed by everything, tank hulls by medium crushers and up, IS-2 / KV / Churchill
//!    / Elefant / ISU hulls only by heavy crushers). A hull gives directional Heavy cover to
//!    soldiers within [`WRECK_COVER_RIM_M`] of it when the shot crosses the hull, and a
//!    vehicle that cannot crush it is held outside it. Salvage: `pioneer_volks_salvage`
//!    (Sturmpioneers, Volksgrenadiers, Jaegers) takes `delay` 10 s and pays `fuel` 5;
//!    `salvage_from_wreck_action` (Soviet engineers, Sappers, Rear Echelon: `salvage_rate`
//!    1.0; Wehrmacht `german_salvage_ability_mp`: 2.0) pays the hull's `cost_ext` fuel and
//!    munitions over `time_seconds / salvage_rate` (Sherman hull: 20 fuel, 25 munitions,
//!    50 s). Every salvage ability has `range` 5 m. Heavy blasts (100 damage and up, the
//!    hull's armor 67 turns lighter ones) wear the hull down and break it.
//! 3. **Cover snapping and garrison windows.** [`SimWorld::cover_snapped_model_offsets`]
//!    places each soldier of a stationary squad on the cover-line formation slot nearest
//!    them and hugs wreck hulls; a garrisoned HMG or AT gun takes
//!    [`GARRISON_WINDOW_REPOSITION_SECS`] (sim choice, ~2 s) to move to a window on another
//!    wall when its enemy shows up there, holding fire meanwhile.
//! 4. **Vehicles.** `sherman_ammo_switch_he_shell_mp` / `_ap_shell_mp`: `change_weapon`
//!    to `sherman_m3_75mm_he_shell_mp` / `sherman_m3_75mm_mp`, the main gun disabled for
//!    `duration_time` 6 s, `recharge_time` 10 s. AP: penetration 140/120/100, AoE 2 m;
//!    HE: penetration 25, AoE 4 m (distance 0.5 / 1.25 / 2.25, damage 1 / 0.35 / 0.1).
//!    Vehicle smoke uses the squad's own retail kit ability (`panzer_defensive_smoke`
//!    30 munitions / 38 s, `aec_defensive_smoke` 30 / 40 s, `puma_smoke_screen`, `m20_smoke`
//!    ...) when the card has one, else the legacy Panzer Tactician pop. Minesweepers disarm
//!    an enemy mine within [`MINE_DISARM_RANGE_M`] over [`crate::MINE_SWEEP_SECS`] while
//!    standing or walking slowly; the mine is removed without going off.
//! 5. **Bridges.** `bridge_25_01` and kin ([`RETAIL_BRIDGES`]): `health_ext/hitpoints` 1200
//!    (foot, rail and Bailey bridges 500, the short wooden span 800), every hit x0.2
//!    (`received_damage_modifier`), `simbox` half extents for the span. At 0 health the
//!    bridge falls (`wreck_entity` `*_wrecked`): the span's nav cells close, whoever stands
//!    on it dies. The wreck `can_repair` back to full health, which rebuilds it
//!    (`rebuilt_entity`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::m31_garrison::angle_gap;
use crate::protocol::{FieldDefenseKind, QueuedOrder, RETAIL_UNIT_IDENTITIES};
use crate::*;

pub(crate) fn mix_u64(h: &mut u64, v: u64) {
    *h ^= v;
    *h = h.wrapping_mul(0x0000_0100_0000_01b3);
}

// ---------------------------------------------------------------------------------------
// Retail constants
// ---------------------------------------------------------------------------------------

/// Hull half-length of a wreck (m): `wrecked_m4a3_sherman` `simbox/scale` x.
pub const WRECK_HULL_HALF_LEN_M: f32 = 3.30;
/// Hull half-width of a wreck (m): `wrecked_m4a3_sherman` `simbox/scale` z.
pub const WRECK_HULL_HALF_WIDTH_M: f32 = 1.52;
/// Soldiers this close to a wreck's hull take cover behind it (m).
pub const WRECK_COVER_RIM_M: f32 = 2.8;
/// `wrecked_m4a3_sherman` `health_ext/hitpoints` (the default hull).
pub const WRECK_HP: f32 = 270.0;
/// `wrecked_m4a3_sherman` `health_ext/armor`.
pub const WRECK_ARMOR: f32 = 67.0;
/// Blasts below this damage bounce off a hull's armor (sim reading of armor 67).
pub const WRECK_MIN_BLAST_DAMAGE: f32 = 100.0;
/// A vehicle that cannot crush a hull stays this far outside it (m).
pub const WRECK_VEHICLE_PAD_M: f32 = 1.4;
/// Salvage `ability_bag/range` of `engineer_salvage_wreck`, `sapper_salvage_wreck` and
/// `german_salvage_ability_mp`.
pub const SALVAGE_RANGE_M: f32 = 5.0;
/// `pioneer_volks_salvage` `ability_bag/range`.
pub const OKW_SALVAGE_RANGE_M: f32 = 3.5;
/// `pioneer_volks_salvage` `delay`.
pub const OKW_SALVAGE_SECS: f32 = 10.0;
/// `pioneer_volks_salvage` `kicker_resource_action/amount/fuel` from a wreck.
pub const OKW_SALVAGE_FUEL: f32 = 5.0;
/// `salvage_from_wreck_action/salvage_rate` of `engineer_salvage_wreck` and
/// `sapper_salvage_wreck`.
pub const SALVAGE_RATE: f32 = 1.0;
/// `german_salvage_ability_mp` `salvage_rate`.
pub const SALVAGE_RATE_WEHRMACHT: f32 = 2.0;
/// Shortest salvage (s): several hulls carry a placeholder `time_seconds` of 1 or 2; the
/// sim takes the OKW delay as the floor.
pub const SALVAGE_MIN_SECS: f32 = OKW_SALVAGE_SECS;
/// Veterancy experience for a finished salvage (sim choice).
pub const SALVAGE_XP: f32 = 10.0;

/// Retail hulls: `(vehicle ebps, wreck ebps, cost fuel, cost munitions, time_seconds,
/// hitpoints, crush class)` from each vehicle's `health_ext/wreck_entity`.
pub const RETAIL_WRECKS: &[(&str, &str, f32, f32, f32, f32, CrushTier)] = &[
    (
        "armored_car_sdkfz_221_mp",
        "wrecked_armored_car_sdkfz_222_mp",
        10.0,
        15.0,
        30.0,
        110.0,
        CrushTier::Light,
    ),
    (
        "armored_car_sdkfz_222_mp",
        "wrecked_armored_car_sdkfz_222_mp",
        10.0,
        15.0,
        30.0,
        110.0,
        CrushTier::Light,
    ),
    (
        "churchill_avre_mp",
        "wrecked_british_churchill_avre",
        40.0,
        50.0,
        50.0,
        270.0,
        CrushTier::Heavy,
    ),
    (
        "churchill_crocodile_mp",
        "wrecked_british_churchill_crocodile",
        40.0,
        50.0,
        50.0,
        270.0,
        CrushTier::Heavy,
    ),
    (
        "dodge_wc51_50cal_mp",
        "wrecked_wc51",
        5.0,
        10.0,
        1.0,
        85.0,
        CrushTier::Light,
    ),
    (
        "dodge_wc51_ambulance_mp",
        "wrecked_wc54_ambulance",
        5.0,
        10.0,
        1.0,
        85.0,
        CrushTier::Light,
    ),
    (
        "dodge_wc51_mp",
        "wrecked_wc51",
        5.0,
        10.0,
        1.0,
        85.0,
        CrushTier::Light,
    ),
    (
        "elefant_sdkfz_184_mp",
        "wrecked_elefant_sdkfz_184",
        40.0,
        45.0,
        70.0,
        337.0,
        CrushTier::Heavy,
    ),
    (
        "halftrack_sdkfz_251_mp",
        "wrecked_halftrack_sdkfz_251_mp",
        10.0,
        15.0,
        40.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "halftrack_sdkfz_251_wurfrahmen_40_mp",
        "wrecked_halftrack_sdkfz_251_walking_stuka",
        20.0,
        25.0,
        50.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "is-2_heavy_tank_mp",
        "wrecked_is-2_heavy_tank",
        40.0,
        50.0,
        70.0,
        500.0,
        CrushTier::Heavy,
    ),
    (
        "isu_152_spg_mp",
        "wrecked_isu_152_spg",
        40.0,
        50.0,
        70.0,
        337.0,
        CrushTier::Heavy,
    ),
    (
        "katyusha_bm-13n_mp",
        "wrecked_katyusha_bm-13n_mp",
        20.0,
        25.0,
        50.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "kubelwagen_type_82_mp",
        "wrecked_kubelwagen",
        5.0,
        10.0,
        1.0,
        110.0,
        CrushTier::Light,
    ),
    (
        "kv-1_commander_mp",
        "wrecked_kv-1_mp",
        30.0,
        35.0,
        70.0,
        337.0,
        CrushTier::Heavy,
    ),
    (
        "kv-2_mp",
        "wrecked_kv-2",
        40.0,
        50.0,
        70.0,
        337.0,
        CrushTier::Heavy,
    ),
    (
        "kv-8_mp",
        "wrecked_kv-8",
        40.0,
        50.0,
        70.0,
        337.0,
        CrushTier::Heavy,
    ),
    (
        "m15a1_aa_halftrack_mp",
        "wrecked_m15a1_aa_halftrack",
        10.0,
        15.0,
        1.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "m20_utility_car_mp",
        "wrecked_m20_utility_car",
        5.0,
        10.0,
        1.0,
        110.0,
        CrushTier::Light,
    ),
    (
        "m21_mortar_halftrack_mp",
        "wrecked_m21_mortar_halftrack",
        10.0,
        15.0,
        1.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "m3_halftrack_assault_mp",
        "wrecked_m3_halftrack",
        10.0,
        15.0,
        1.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "m3_halftrack_mechanized_assault_mp",
        "wrecked_m3_halftrack",
        10.0,
        15.0,
        1.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "m3_halftrack_resupply_mp",
        "wrecked_m3_halftrack",
        10.0,
        15.0,
        1.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "m3a1_scout_car_mp",
        "wrecked_m3a1_scout_car_mp",
        5.0,
        10.0,
        30.0,
        85.0,
        CrushTier::Light,
    ),
    (
        "m4a3_76mm_commander_mp",
        "wrecked_soviet_76mm_sherman",
        20.0,
        25.0,
        45.0,
        270.0,
        CrushTier::Medium,
    ),
    (
        "m4a3_sherman_mp",
        "wrecked_m4a3_sherman",
        20.0,
        25.0,
        50.0,
        270.0,
        CrushTier::Medium,
    ),
    (
        "m5_halftrack_british_mp",
        "wrecked_m5_halftrack_mp",
        10.0,
        15.0,
        30.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "m5_halftrack_mp",
        "wrecked_m5_halftrack_mp",
        10.0,
        15.0,
        30.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "m5_halftrack_usf_mp",
        "wrecked_m5_halftrack_mp",
        10.0,
        15.0,
        30.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "m7b1_priest_mp",
        "wrecked_priest",
        25.0,
        20.0,
        40.0,
        225.0,
        CrushTier::Medium,
    ),
    (
        "m8_greyhound_mp",
        "wrecked_m8_armored_car",
        10.0,
        15.0,
        1.0,
        110.0,
        CrushTier::Light,
    ),
    (
        "mechanized_250_halftrack_mp",
        "wrecked_halftrack_sdkfz_250",
        10.0,
        15.0,
        40.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "mortar_light_halftrack_250_7_mp",
        "wrecked_halftrack_sdkfz_250_mortar",
        10.0,
        15.0,
        40.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "opel_blitz_supply_truck_west_german_mp",
        "wrecked_opel_blitz_truck",
        5.0,
        10.0,
        20.0,
        150.0,
        CrushTier::Light,
    ),
    (
        "ostwind_flak_panzer_west_german_mp",
        "wrecked_ostwind_flak_panzer",
        20.0,
        25.0,
        50.0,
        337.0,
        CrushTier::Medium,
    ),
    (
        "panther_sdkfz_171_commander_mp",
        "wrecked_panther_sdkfz_171",
        30.0,
        35.0,
        50.0,
        500.0,
        CrushTier::Medium,
    ),
    (
        "panther_sdkfz_171_mp",
        "wrecked_panther_sdkfz_171",
        30.0,
        35.0,
        50.0,
        500.0,
        CrushTier::Medium,
    ),
    (
        "panzer_iv_commander_sdkfz_161_mp",
        "wrecked_panzer_iv_sdkfz_161_west_german",
        20.0,
        25.0,
        55.0,
        337.0,
        CrushTier::Medium,
    ),
    (
        "panzer_iv_sdkfz_161_mp",
        "wrecked_panzer_iv_sdkfz_161_west_german",
        20.0,
        25.0,
        55.0,
        337.0,
        CrushTier::Medium,
    ),
    (
        "panzerwerfer_sdkfz_4_1_mp",
        "wrecked_panzerwerfer_sdkfz_4_1",
        20.0,
        25.0,
        50.0,
        62.0,
        CrushTier::Light,
    ),
    (
        "sexton_spg_mp",
        "wrecked_british_sexton",
        20.0,
        25.0,
        50.0,
        225.0,
        CrushTier::Medium,
    ),
    (
        "stug_iii_e_sdkfz_141_1_commander_mp",
        "wrecked_stug_iii_e_sdkfz_141_1",
        10.0,
        15.0,
        40.0,
        225.0,
        CrushTier::Medium,
    ),
    (
        "stug_iii_g_sdkfz_141_1_mp",
        "wrecked_stug_iii_g_sdkfz_141_1_gameplay",
        20.0,
        25.0,
        2.0,
        337.0,
        CrushTier::Medium,
    ),
    (
        "sturmtiger_606_38cm_rw_61_mp",
        "wrecked_sturmtiger",
        40.0,
        45.0,
        60.0,
        500.0,
        CrushTier::Medium,
    ),
    (
        "su_76m_mp",
        "wrecked_su_76m",
        10.0,
        15.0,
        40.0,
        225.0,
        CrushTier::Light,
    ),
    (
        "su_85_mp",
        "wrecked_su_85",
        20.0,
        25.0,
        50.0,
        337.0,
        CrushTier::Medium,
    ),
    (
        "t34_calliope_mp",
        "wrecked_t34_calliope",
        20.0,
        25.0,
        50.0,
        270.0,
        CrushTier::Medium,
    ),
    (
        "t_34_76_mp",
        "wrecked_t_34_76_mp",
        20.0,
        25.0,
        45.0,
        270.0,
        CrushTier::Medium,
    ),
    (
        "t_34_85_mp",
        "wrecked_t_34_85_red_banner_mp",
        30.0,
        35.0,
        45.0,
        337.0,
        CrushTier::Medium,
    ),
    (
        "t_70m_mp",
        "wrecked_t70_mp",
        10.0,
        15.0,
        1.0,
        125.0,
        CrushTier::Light,
    ),
    (
        "tiger_ace_sdkfz_181_mp",
        "wrecked_tiger_sdkfz_181",
        40.0,
        50.0,
        70.0,
        750.0,
        CrushTier::Medium,
    ),
    (
        "tiger_sdkfz_181_mp",
        "wrecked_tiger_sdkfz_181",
        40.0,
        50.0,
        70.0,
        750.0,
        CrushTier::Medium,
    ),
    (
        "universal_carrier_mp",
        "wrecked_british_universal_carrier",
        5.0,
        10.0,
        1.0,
        110.0,
        CrushTier::Light,
    ),
    (
        "west_german_tiger_sdkfz_181_mp",
        "wrecked_tiger_sdkfz_181",
        40.0,
        50.0,
        70.0,
        750.0,
        CrushTier::Medium,
    ),
    (
        "zis_6_supply_truck_mp",
        "wrecked_opel_blitz_truck",
        5.0,
        10.0,
        20.0,
        150.0,
        CrushTier::Light,
    ),
];

/// A wreck's retail salvage and durability numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WreckProfile {
    pub wreck_ebp: &'static str,
    pub fuel: f32,
    pub munitions: f32,
    pub time_secs: f32,
    pub hp: f32,
    pub crush: CrushTier,
}

/// The retail hull of a destroyed vehicle. Vehicles whose `health_ext` names no wreck fall
/// back by crush class: heavies on the IS-2 hull, mediums on the Sherman hull, light
/// vehicles on the Sd.Kfz. 251 hull.
pub fn wreck_profile(retail_squad: &str, display_name: &str) -> WreckProfile {
    let ebps = RETAIL_UNIT_IDENTITIES
        .iter()
        .find(|u| u.sbps == retail_squad)
        .map(|u| u.ebps.to_string())
        .unwrap_or_else(|| retail_squad.replace("_squad_mp", "_mp"));
    let row = RETAIL_WRECKS
        .iter()
        .find(|r| r.0 == ebps)
        .copied()
        .unwrap_or_else(|| {
            let fallback = match retail_vehicle_crush_tier(retail_squad, display_name) {
                CrushTier::Heavy | CrushTier::Uncrushable => "is-2_heavy_tank_mp",
                CrushTier::Medium => "m4a3_sherman_mp",
                CrushTier::Light => "halftrack_sdkfz_251_mp",
            };
            *RETAIL_WRECKS
                .iter()
                .find(|r| r.0 == fallback)
                .expect("fallback hull")
        });
    WreckProfile {
        wreck_ebp: row.1,
        fuel: row.2,
        munitions: row.3,
        time_secs: row.4,
        hp: row.5,
        crush: row.6,
    }
}

/// `sherman_ammo_switch_*_shell_mp` `duration_time`: the main gun is down this long.
pub const SHERMAN_AMMO_SWITCH_SECS: f32 = 6.0;
/// `sherman_ammo_switch_*_shell_mp` `recharge_time`.
pub const SHERMAN_AMMO_RECHARGE_SECS: f32 = 10.0;
/// The M4A3 Sherman squad that carries the switch.
pub const SHERMAN_SQUAD: &str = "m4a3_sherman_squad_mp";
/// `sherman_m3_75mm_he_shell_mp` `weapon_bag/name`.
pub const SHERMAN_HE_NAME: &str = "M3 75mm HE Shells";
/// HE `penetration` near/mid/far.
pub const SHERMAN_HE_PENETRATION: f32 = 25.0;
/// HE `area_effect/area_info/radius`.
pub const SHERMAN_HE_AOE_RADIUS_M: f32 = 4.0;
/// HE `area_effect/distance` near/mid/far.
pub const SHERMAN_HE_AOE_DISTANCE: [f32; 3] = [0.5, 1.25, 2.25];
/// HE `area_effect/damage` near/mid/far.
pub const SHERMAN_HE_AOE_DAMAGE: [f32; 3] = [1.0, 0.35, 0.1];
/// HE `cover_table/tp_garrison_cover/damage_multiplier`.
pub const SHERMAN_HE_GARRISON_DAMAGE_MULT: f32 = 0.35;
/// AP (`sherman_m3_75mm_mp`) `penetration` near/mid/far.
pub const SHERMAN_AP_PENETRATION: [f32; 3] = [140.0, 120.0, 100.0];
/// AP `area_effect/area_info/radius`.
pub const SHERMAN_AP_AOE_RADIUS_M: f32 = 2.0;

/// Mines within this reach of a working sweeper are disarmed (m).
pub const MINE_DISARM_RANGE_M: f32 = 6.0;
/// A sweeper walking faster than this keeps sweeping but does not disarm (m/s).
pub const MINE_DISARM_MAX_SPEED_MPS: f32 = 1.5;
/// Veterancy experience for each disarmed mine (sim choice).
pub const MINE_DISARM_XP: f32 = 4.0;

/// Time a garrisoned HMG or AT gun takes to move to a window on another wall (s).
pub const GARRISON_WINDOW_REPOSITION_SECS: f32 = 2.0;
/// A new window more than this far round (rad, ~50 deg) from the current one means moving.
pub const GARRISON_WINDOW_SWITCH_RAD: f32 = 0.87;

/// Retail bridges: `(ebp stem, simbox half-width, simbox half-length, hitpoints)`.
pub const RETAIL_BRIDGES: &[(&str, f32, f32, f32)] = &[
    ("bailey_bridge_25_01", 1.12, 15.46, 500.0),
    ("best_bridge_l_01", 4.0, 27.6, 500.0),
    ("bridge_15_01", 5.2, 10.09, 1200.0),
    ("bridge_25_01", 5.12, 15.0, 1200.0),
    ("bridge_25_stone_01", 5.18, 15.0, 1200.0),
    ("bridge_35_01", 5.39, 20.0, 1200.0),
    ("bridge_35_stavelot", 4.95, 27.45, 1200.0),
    ("bridge_35_stone_01", 5.5, 20.0, 1200.0),
    ("bridge_m6_pont_tourant", 5.15, 16.5, 1200.0),
    ("bridge_short_span_stone", 5.81, 11.63, 1200.0),
    ("bridge_short_span_wooden_w_iron_banding", 5.17, 10.2, 800.0),
    ("foot_bridge_25_01", 1.46, 15.0, 500.0),
    ("rail_bridge_25_01", 1.46, 15.0, 500.0),
    ("soviet_foot_bridge", 1.1, 6.53, 500.0),
];
/// `received_damage_modifier` every intact retail bridge carries.
pub const BRIDGE_RECEIVED_DAMAGE_MULT: f32 = 0.2;
/// Blasts below this damage do not hurt a bridge (armor 300).
pub const BRIDGE_MIN_BLAST_DAMAGE: f32 = 100.0;
/// An engineer squad repairs a bridge from this close to its bank end (m).
pub const BRIDGE_REPAIR_REACH_M: f32 = 6.0;
/// Bridge repair per soldier per second (sim rate: a 4-man squad rebuilds a 1200 hp span
/// in two minutes, like [`crate::PIONEER_REPAIR_HP_PER_SEC`] x 4 / 4).
pub const BRIDGE_REPAIR_HP_PER_MAN_SEC: f32 = 2.5;

/// The retail bridge `stem` names (`bridge_25_01`, `bridge_25_01_rebuilt`), or `None` for
/// wrecks and props.
pub fn retail_bridge(stem: &str) -> Option<(&'static str, f32, f32, f32)> {
    let s = stem.to_ascii_lowercase();
    let s = s.rsplit(['\\', '/']).next().unwrap_or(&s);
    if s.contains("wreck") {
        return None;
    }
    let s = s.strip_suffix("_rebuilt").unwrap_or(s);
    RETAIL_BRIDGES.iter().find(|b| b.0 == s).copied()
}

/// A footbridge (`foot_bridge_25_01`, `soviet_foot_bridge`): soldiers cross it, vehicles
/// do not (Milestone 62).
pub fn is_foot_bridge(stem: &str) -> bool {
    stem.to_ascii_lowercase().contains("foot_bridge")
}

// ---------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------

/// A bridge on the map ([`SimWorld::bridges`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapBridge {
    pub id: u32,
    /// The scenario entity it came from (0 for scripted bridges).
    pub entity_id: u32,
    pub ebp: String,
    pub x: f32,
    pub z: f32,
    /// The span runs along `(sin yaw, cos yaw)`.
    pub yaw: f32,
    pub half_len: f32,
    pub half_width: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub destroyed: bool,
}

impl MapBridge {
    /// `(along span, across span)` of a world point.
    pub fn local(&self, x: f32, z: f32) -> (f32, f32) {
        hull_local(self.x, self.z, self.yaw, x, z)
    }

    /// Whether `(x, z)` stands on the span.
    pub fn contains(&self, x: f32, z: f32) -> bool {
        let (a, c) = self.local(x, z);
        a.abs() <= self.half_len && c.abs() <= self.half_width
    }

    /// The two bank ends of the span.
    pub fn ends(&self) -> [(f32, f32); 2] {
        let (s, c) = self.yaw.sin_cos();
        [
            (self.x + s * self.half_len, self.z + c * self.half_len),
            (self.x - s * self.half_len, self.z - c * self.half_len),
        ]
    }
}

/// A salvage under way ([`crate::SimCommand::SalvageWreck`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SalvageJob {
    pub wreck_id: u32,
    pub progress_secs: f32,
    pub total_secs: f32,
    pub fuel: f32,
    pub munitions: f32,
    /// Reach to the hull (m); 0 in older snapshots means [`SALVAGE_RANGE_M`].
    #[serde(default)]
    pub range_m: f32,
}

/// The Sherman's loaded shell ([`crate::SimCommand::ToggleShermanAmmo`]).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShermanAmmoState {
    pub he: bool,
    pub switch_remaining_secs: f32,
    pub recharge_remaining_secs: f32,
    /// The AP gun to put back.
    pub ap_weapon: Option<WeaponStats>,
}

/// A mine a sweeper is disarming.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MineDisarm {
    /// Field defense id, or `None` for an S-mine square at `(x, z)`.
    pub defense_id: Option<u32>,
    pub x: f32,
    pub z: f32,
    pub progress_secs: f32,
}

/// Window a garrisoned crew weapon fires from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GarrisonAim {
    pub building_id: u32,
    pub window_yaw: f32,
    pub pending_yaw: Option<f32>,
    pub remaining_secs: f32,
}

/// Milestone 44 bookkeeping.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M44State {
    /// Hull health of damaged wrecks, by wreck id (missing: full).
    #[serde(default)]
    pub wreck_hp: BTreeMap<u32, f32>,
    #[serde(default)]
    pub salvage_jobs: BTreeMap<SquadId, SalvageJob>,
    /// Squads repairing a bridge, by squad id.
    #[serde(default)]
    pub bridge_repairs: BTreeMap<SquadId, u32>,
    #[serde(default)]
    pub sherman_ammo: BTreeMap<SquadId, ShermanAmmoState>,
    #[serde(default)]
    pub hold_position: BTreeSet<SquadId>,
    #[serde(default)]
    pub mine_disarms: BTreeMap<SquadId, MineDisarm>,
    #[serde(default)]
    pub garrison_aim: BTreeMap<SquadId, GarrisonAim>,
    /// Nav cells a collapsed bridge closed, to reopen as they were: `(index, cell, crush,
    /// hedge)`.
    #[serde(default)]
    pub bridge_nav: BTreeMap<u32, Vec<(u32, u8, u8, bool)>>,
    #[serde(default)]
    pub next_bridge_id: u32,
}

// ---------------------------------------------------------------------------------------
// Geometry helpers
// ---------------------------------------------------------------------------------------

/// `(along, across)` of `(px, pz)` in a box at `(cx, cz)` whose long axis runs along
/// `(sin yaw, cos yaw)`.
fn hull_local(cx: f32, cz: f32, yaw: f32, px: f32, pz: f32) -> (f32, f32) {
    let (dx, dz) = (px - cx, pz - cz);
    let (s, c) = yaw.sin_cos();
    (dx * s + dz * c, dx * c - dz * s)
}

fn box_distance(a: f32, c: f32, half_len: f32, half_width: f32) -> f32 {
    let da = (a.abs() - half_len).max(0.0);
    let dc = (c.abs() - half_width).max(0.0);
    (da * da + dc * dc).sqrt()
}

/// Whether the segment `p0 -> p1` (box-local) crosses the box (slab test).
fn segment_hits_box(p0: (f32, f32), p1: (f32, f32), half_len: f32, half_width: f32) -> bool {
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (o, d, h) in [
        (p0.0, p1.0 - p0.0, half_len),
        (p0.1, p1.1 - p0.1, half_width),
    ] {
        if d.abs() < 1e-6 {
            if o.abs() > h {
                return false;
            }
            continue;
        }
        let (mut a, mut b) = ((-h - o) / d, (h - o) / d);
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        t0 = t0.max(a);
        t1 = t1.min(b);
        if t0 > t1 {
            return false;
        }
    }
    true
}

fn is_okw_salvager(sq: &Squad) -> bool {
    let r = sq.retail_squad.as_str();
    matches!(
        r,
        "assault_pioneer_squad_mp"
            | "volksgrenadier_squad_mp"
            | "jaeger_light_infantry_recon_squad_mp"
    ) || (r.is_empty() && sq.origin_faction == Faction::Okw && sq.role == SquadRole::Pioneer)
}

fn is_sherman(sq: &Squad) -> bool {
    if !sq.retail_squad.is_empty() {
        return sq.retail_squad == SHERMAN_SQUAD;
    }
    let n = sq.display_name.to_ascii_lowercase();
    n.contains("sherman") && !n.contains("76") && !n.contains("easy") && !n.contains("firefly")
}

/// The Sherman's HE gun built from its AP gun.
pub fn sherman_he_weapon(ap: &WeaponStats) -> WeaponStats {
    let mut w = ap.clone();
    w.name = SHERMAN_HE_NAME.to_string();
    w.weapon_stem = "sherman_m3_75mm_he_shell_mp".to_string();
    w.pen_near = SHERMAN_HE_PENETRATION;
    w.pen_mid = SHERMAN_HE_PENETRATION;
    w.pen_far = SHERMAN_HE_PENETRATION;
    w.aoe_radius = SHERMAN_HE_AOE_RADIUS_M;
    w.aoe.near_frac = SHERMAN_HE_AOE_DISTANCE[0] / SHERMAN_HE_AOE_RADIUS_M;
    w.aoe.mid_frac = SHERMAN_HE_AOE_DISTANCE[1] / SHERMAN_HE_AOE_RADIUS_M;
    w.aoe.far_frac = SHERMAN_HE_AOE_DISTANCE[2] / SHERMAN_HE_AOE_RADIUS_M;
    w.aoe.mid_mult = SHERMAN_HE_AOE_DAMAGE[1] / SHERMAN_HE_AOE_DAMAGE[0];
    w.aoe.far_mult = SHERMAN_HE_AOE_DAMAGE[2] / SHERMAN_HE_AOE_DAMAGE[0];
    w.cover_table.garrison.damage_multiplier = SHERMAN_HE_GARRISON_DAMAGE_MULT;
    w
}

// ---------------------------------------------------------------------------------------
// SimWorld
// ---------------------------------------------------------------------------------------

/// Bridges of the scenario's placed props.
///
/// Milestone 62 (BUG-179): the deck runs along the prop's local **x** axis. Every retail
/// bridge's `simbox/scale/x` is its half length and `scale/z` its half width
/// (`bridge_15_01` 10.09 x 5.2, `bridge_m6_pont_tourant` 16.5 x 5.15), and on the ranked
/// maps the ground the scenario leaves passable under each bridge lies along local x
/// (Trois Ponts, Port of Hamburg, Rostov). The span used to be laid along local z, a
/// quarter turn off. Both half extents follow the placement's scale.
pub(crate) fn gather_map_bridges(placed: &[poz2_map::PlacedEntity]) -> Vec<MapBridge> {
    let mut out = Vec::new();
    for ent in placed {
        let Some((stem, half_width, half_len, hp)) = retail_bridge(&ent.ebp_name) else {
            continue;
        };
        let flat_len = |v: [f32; 3]| (v[0] * v[0] + v[2] * v[2]).sqrt();
        let (along, across) = (flat_len(ent.basis_x), flat_len(ent.basis_z));
        let yaw = ent.basis_x[0].atan2(ent.basis_x[2]);
        out.push(MapBridge {
            id: out.len() as u32 + 1,
            entity_id: ent.id,
            ebp: stem.to_string(),
            x: ent.pos[0],
            z: ent.pos[2],
            yaw: if yaw.is_finite() && along > 0.01 {
                yaw
            } else {
                0.0
            },
            half_len: half_len * if along > 0.01 { along } else { 1.0 },
            half_width: half_width * if across > 0.01 { across } else { 1.0 },
            hp,
            max_hp: hp,
            destroyed: false,
        });
    }
    out
}

impl SimWorld {
    // ------------------------------------------------------------- 1. queued orders

    /// The [`SimCommand`] a [`QueuedOrder`] stands for.
    pub fn queued_order_command(&self, squad_id: SquadId, order: &QueuedOrder) -> SimCommand {
        match *order {
            QueuedOrder::Move { x, z, facing } => SimCommand::Move {
                squad_id,
                x,
                z,
                facing,
            },
            QueuedOrder::AttackMove { x, z } => SimCommand::AttackMove { squad_id, x, z },
            QueuedOrder::ReverseMove { x, z } => SimCommand::ReverseMove { squad_id, x, z },
            QueuedOrder::Capture { point_id } => SimCommand::Capture { squad_id, point_id },
            QueuedOrder::Garrison { building_id } => SimCommand::Garrison {
                squad_id,
                building_id,
            },
            QueuedOrder::BuildFieldDefense { kind, x, z } => {
                // Face away from where the squad is queueing it from.
                let yaw = self
                    .squads
                    .get(&squad_id)
                    .map(|s| {
                        let (dx, dz) = (x - s.x, z - s.z);
                        if dx * dx + dz * dz > 0.01 {
                            dx.atan2(dz)
                        } else {
                            s.facing_yaw
                        }
                    })
                    .unwrap_or(0.0);
                SimCommand::BuildFieldDefense {
                    squad_id,
                    kind,
                    x,
                    z,
                    yaw,
                }
            }
            QueuedOrder::SalvageWreck { wreck_id } => {
                SimCommand::SalvageWreck { squad_id, wreck_id }
            }
            QueuedOrder::RepairBridge { bridge_id } => SimCommand::RepairBridge {
                squad_id,
                bridge_id,
            },
        }
    }

    /// [`SimCommand::QueueOrder`] as the [`SimCommand::Queued`] it rides on.
    pub(crate) fn m44_expand_command(&self, cmd: &SimCommand) -> Option<SimCommand> {
        match cmd {
            SimCommand::QueueOrder { squad_id, order } => Some(SimCommand::Queued(Box::new(
                self.queued_order_command(*squad_id, order),
            ))),
            _ => None,
        }
    }

    /// Ground point of one order, for the queued-order preview.
    fn order_ground_point(&self, cmd: &SimCommand) -> Option<(f32, f32)> {
        match cmd {
            SimCommand::Queued(inner) => self.order_ground_point(inner),
            SimCommand::QueueOrder { squad_id, order } => {
                self.order_ground_point(&self.queued_order_command(*squad_id, order))
            }
            SimCommand::Move { x, z, .. }
            | SimCommand::AttackMove { x, z, .. }
            | SimCommand::ReverseMove { x, z, .. }
            | SimCommand::AttackGround { x, z, .. }
            | SimCommand::BuildFieldDefense { x, z, .. }
            | SimCommand::BuildRetailConstruction { x, z, .. } => Some((*x, *z)),
            SimCommand::Capture { point_id, .. } => self
                .points
                .iter()
                .find(|p| p.id == *point_id)
                .map(|p| (p.x, p.z)),
            SimCommand::Garrison { building_id, .. } => self
                .world_buildings
                .iter()
                .find(|b| b.id == *building_id)
                .map(|b| (b.x, b.z)),
            SimCommand::ConstructBuilding { building_id, .. } => self
                .buildings
                .iter()
                .find(|b| b.id == *building_id)
                .map(|b| (b.x, b.z)),
            SimCommand::SalvageWreck { wreck_id, .. } => self
                .wrecks
                .iter()
                .find(|w| w.id == *wreck_id)
                .map(|w| (w.x, w.z)),
            SimCommand::RepairBridge {
                squad_id,
                bridge_id,
            } => {
                let from = self
                    .squads
                    .get(squad_id)
                    .map(|s| (s.x, s.z))
                    .unwrap_or((0.0, 0.0));
                self.bridges
                    .iter()
                    .find(|b| b.id == *bridge_id)
                    .map(|b| nearer_end(b, from))
            }
            SimCommand::AttackSquad { target_id, .. } => {
                self.squads.get(target_id).map(|t| (t.x, t.z))
            }
            _ => None,
        }
    }

    /// Ground points of `squad_id`'s shift-queued orders, in the order they will run (the
    /// current order's destination not included: draw from the squad through its
    /// `target_pos` and then these). Orders with no place (upgrades, toggles) are skipped.
    pub fn queued_order_waypoints(&self, squad_id: SquadId) -> Vec<(f32, f32)> {
        self.squads
            .get(&squad_id)
            .map(|s| {
                s.order_queue
                    .iter()
                    .filter_map(|c| self.order_ground_point(c))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether a Milestone 44 job (salvage, bridge repair) still occupies the squad, so the
    /// shift-queue waits for it.
    pub fn m44_squad_busy(&self, squad_id: SquadId) -> bool {
        self.m44.salvage_jobs.contains_key(&squad_id)
            || self.m44.bridge_repairs.contains_key(&squad_id)
            || self.m70.wire_cuts.contains_key(&squad_id)
    }

    /// A plain order ends whatever Milestone 44 job the squad had.
    pub(crate) fn m44_cancel_jobs(&mut self, squad_id: SquadId) {
        self.m44.salvage_jobs.remove(&squad_id);
        self.m44.bridge_repairs.remove(&squad_id);
        self.end_wire_cut(squad_id);
    }

    /// Apply a Milestone 44 command. Returns `false` for commands it does not handle.
    pub(crate) fn m44_apply_command(&mut self, player_id: PlayerId, cmd: &SimCommand) -> bool {
        match *cmd {
            SimCommand::SalvageWreck { squad_id, wreck_id } => {
                self.order_salvage_wreck(player_id, squad_id, wreck_id)
            }
            SimCommand::RepairBridge {
                squad_id,
                bridge_id,
            } => self.order_repair_bridge(player_id, squad_id, bridge_id),
            SimCommand::ToggleShermanAmmo { squad_id } => {
                self.toggle_sherman_ammo(player_id, squad_id);
            }
            SimCommand::ToggleHoldPosition { squad_id } => {
                self.toggle_hold_position(player_id, squad_id)
            }
            SimCommand::QueueOrder {
                squad_id,
                ref order,
            } => {
                // Only reached when the command skipped `apply_commands` (a queue pop).
                let inner = self.queued_order_command(squad_id, order);
                self.apply_command_now(player_id, &inner);
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn m44_walk_to(&mut self, squad_id: SquadId, x: f32, z: f32) {
        let Some((sx, sz, agent)) = self
            .squads
            .get(&squad_id)
            .map(|s| (s.x, s.z, s.nav_agent()))
        else {
            return;
        };
        let path = self.nav.find_path_for(sx, sz, x, z, agent);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.order = OrderKind::None;
            sq.capturing_point = None;
            sq.waypoints = if path.is_empty() { vec![(x, z)] } else { path };
            sq.target_pos = sq.waypoints.first().copied();
        }
    }

    pub(crate) fn m44_stop_walking(&mut self, squad_id: SquadId) {
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.waypoints.clear();
            sq.target_pos = None;
            sq.cur_speed = 0.0;
        }
    }

    // ------------------------------------------------------------- 2. wrecks

    /// Whether `squad_id` can salvage wrecks.
    pub fn can_salvage_wrecks(&self, squad_id: SquadId) -> bool {
        self.squads.get(&squad_id).is_some_and(|s| {
            s.models > 0
                && !s.role.is_vehicle()
                && (s.role == SquadRole::Pioneer || is_okw_salvager(s))
        })
    }

    /// Health of wreck `wreck_id`: `(hp, max_hp)`.
    pub fn wreck_hp(&self, wreck_id: u32) -> Option<(f32, f32)> {
        let w = self.wrecks.iter().find(|w| w.id == wreck_id)?;
        let max = wreck_profile(&w.retail_squad, &w.display_name).hp;
        Some((
            self.m44.wreck_hp.get(&wreck_id).copied().unwrap_or(max),
            max,
        ))
    }

    /// Salvage progress of `squad_id`: `(wreck id, 0..1)`.
    pub fn salvage_progress(&self, squad_id: SquadId) -> Option<(u32, f32)> {
        self.m44.salvage_jobs.get(&squad_id).map(|j| {
            (
                j.wreck_id,
                (j.progress_secs / j.total_secs.max(1e-3)).clamp(0.0, 1.0),
            )
        })
    }

    fn order_salvage_wreck(&mut self, player_id: PlayerId, squad_id: SquadId, wreck_id: u32) {
        if !self.can_salvage_wrecks(squad_id) {
            return;
        }
        let Some(sq) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && !s.retreating)
        else {
            return;
        };
        let Some(w) = self.wrecks.iter().find(|w| w.id == wreck_id) else {
            return;
        };
        let profile = wreck_profile(&w.retail_squad, &w.display_name);
        let faction = self.players.get(player_id as usize).map(|p| p.faction);
        let (total_secs, fuel, munitions, range_m) = if is_okw_salvager(sq) {
            // "Thorough Salvage" finds munitions too: `pioneer_volks_through_salvage` (M72).
            let thorough = self
                .player_retail_upgrades(player_id)
                .contains("through_salvage");
            (
                OKW_SALVAGE_SECS,
                OKW_SALVAGE_FUEL,
                if thorough { 15.0 } else { 0.0 },
                OKW_SALVAGE_RANGE_M,
            )
        } else {
            let rate = if faction == Some(Faction::Wehrmacht) {
                SALVAGE_RATE_WEHRMACHT
            } else {
                SALVAGE_RATE
            };
            (
                (profile.time_secs / rate).max(SALVAGE_MIN_SECS),
                profile.fuel,
                profile.munitions,
                SALVAGE_RANGE_M,
            )
        };
        let (wx, wz) = (w.x, w.z);
        self.release_garrison_toward(player_id, squad_id, (wx, wz));
        self.m44.salvage_jobs.insert(
            squad_id,
            SalvageJob {
                wreck_id,
                progress_secs: 0.0,
                total_secs,
                fuel,
                munitions,
                range_m,
            },
        );
        self.m44_walk_to(squad_id, wx, wz);
    }

    /// Directional wreck cover for a soldier at `(px, pz)` shot from `(ax, az)`: `None` when
    /// no hull is within [`WRECK_COVER_RIM_M`], else whether a hull stands in the way.
    pub(crate) fn m44_wreck_shelter(&self, px: f32, pz: f32, ax: f32, az: f32) -> Option<bool> {
        let mut near = false;
        for w in &self.wrecks {
            // BUG-473 (M84): each hull its own retail size.
            let (hl, hw) = crate::m84::wreck_hull_half_extents(w);
            let reach = hl.hypot(hw) + WRECK_COVER_RIM_M;
            if dist_sq(px, pz, w.x, w.z) > reach * reach {
                continue;
            }
            let p = hull_local(w.x, w.z, w.yaw, px, pz);
            if box_distance(p.0, p.1, hl, hw) > WRECK_COVER_RIM_M {
                continue;
            }
            near = true;
            let a = hull_local(w.x, w.z, w.yaw, ax, az);
            if segment_hits_box(p, a, hl, hw) {
                return Some(true);
            }
        }
        near.then_some(false)
    }

    /// Whether `(x, z)` lies within [`WRECK_COVER_RIM_M`] of a wreck hull (Heavy cover in
    /// [`SimWorld::cover_at`]).
    pub fn near_wreck_cover(&self, x: f32, z: f32) -> bool {
        self.wrecks.iter().any(|w| {
            let (a, c) = hull_local(w.x, w.z, w.yaw, x, z);
            let (hl, hw) = crate::m84::wreck_hull_half_extents(w);
            box_distance(a, c, hl, hw) <= WRECK_COVER_RIM_M
        })
    }

    /// Crush class of a live vehicle against props and hulls: its retail class, and at least
    /// medium for a tank that crushes infantry.
    pub fn vehicle_crush_class(sq: &Squad) -> CrushTier {
        let tier = retail_vehicle_crush_tier(&sq.retail_squad, &sq.display_name);
        if sq.can_crush_infantry() && tier < CrushTier::Medium {
            CrushTier::Medium
        } else {
            tier
        }
    }

    /// Whether live vehicle `tank` crushes wreck `w` (the hull's `impass_ext` class).
    pub(crate) fn vehicle_crushes_wreck(&self, tank: SquadId, w: &TankWreck) -> bool {
        let Some(sq) = self.squads.get(&tank) else {
            return false;
        };
        wreck_profile(&w.retail_squad, &w.display_name)
            .crush
            .crushed_by(Self::vehicle_crush_class(sq))
    }

    /// Damage hulls in a blast. Blasts below [`WRECK_MIN_BLAST_DAMAGE`] bounce off; an
    /// `indirect` shell (mortar, artillery) lands only
    /// [`crate::m84::WRECK_INDIRECT_DAMAGE_MULT`] of the rest (BUG-475, M84).
    pub(crate) fn damage_wrecks_near(
        &mut self,
        x: f32,
        z: f32,
        radius: f32,
        damage: f32,
        indirect: bool,
    ) {
        if damage < WRECK_MIN_BLAST_DAMAGE {
            return;
        }
        let damage = crate::m84::wreck_blast_damage(damage, indirect);
        let mut broken = Vec::new();
        for w in &self.wrecks {
            let (a, c) = hull_local(w.x, w.z, w.yaw, x, z);
            let (hl, hw) = crate::m84::wreck_hull_half_extents(w);
            if box_distance(a, c, hl, hw) > radius {
                continue;
            }
            let max = wreck_profile(&w.retail_squad, &w.display_name).hp;
            let hp = self.m44.wreck_hp.entry(w.id).or_insert(max);
            *hp -= damage;
            if *hp <= 0.0 {
                broken.push(w.id);
            }
        }
        for id in broken {
            self.remove_wreck(id, "WRECK DESTROYED!");
        }
    }

    fn remove_wreck(&mut self, id: u32, label: &str) {
        let Some(i) = self.wrecks.iter().position(|w| w.id == id) else {
            return;
        };
        let w = self.wrecks.remove(i);
        self.m44.wreck_hp.remove(&id);
        self.explosions.push(ExplosionEvent {
            x: w.x,
            z: w.z,
            radius: 3.5,
            remaining_secs: 0.45,
        });
        self.push_ticker(w.x, w.z, label, TickerKind::Penetration);
        self.last_crushed_wrecks.push(w);
    }

    fn step_salvage(&mut self) {
        let jobs: Vec<(SquadId, SalvageJob)> = self
            .m44
            .salvage_jobs
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (sid, job) in jobs {
            let Some(sq) = self
                .squads
                .get(&sid)
                .filter(|s| s.models > 0 && !s.retreating)
            else {
                self.m44.salvage_jobs.remove(&sid);
                continue;
            };
            let Some(w) = self.wrecks.iter().find(|w| w.id == job.wreck_id) else {
                self.m44.salvage_jobs.remove(&sid);
                continue;
            };
            let (a, c) = hull_local(w.x, w.z, w.yaw, sq.x, sq.z);
            let (half_len, half_width) = crate::m84::wreck_hull_half_extents(w);
            let in_reach = box_distance(a, c, half_len, half_width)
                <= if job.range_m > 0.0 {
                    job.range_m
                } else {
                    SALVAGE_RANGE_M
                };
            if !in_reach {
                // Still walking there; a squad that stopped short walks again.
                if sq.target_pos.is_none() && sq.waypoints.is_empty() {
                    let (wx, wz) = (w.x, w.z);
                    self.m44_walk_to(sid, wx, wz);
                }
                continue;
            }
            let (owner, sx, sz) = (sq.owner, sq.x, sq.z);
            if sq.target_pos.is_some() || !sq.waypoints.is_empty() {
                self.m44_stop_walking(sid);
            }
            // `pioneer_volks_salvage` exposes its squad less than the engineers' abilities.
            let okw = self.squads[&sid].origin_faction == Faction::Okw;
            self.m86_note_work(
                sid,
                if okw {
                    crate::m86::Work::Trap
                } else {
                    crate::m86::Work::Salvage
                },
            );
            let done = {
                let j = self.m44.salvage_jobs.get_mut(&sid).expect("job");
                j.progress_secs += SIM_DT;
                j.progress_secs >= j.total_secs - 1e-4
            };
            if !done {
                continue;
            }
            self.m44.salvage_jobs.remove(&sid);
            if let Some(p) = self.players.get_mut(owner as usize) {
                p.resources.fuel += job.fuel;
                p.resources.munitions += job.munitions;
                self.match_stats
                    .note_gathered(owner, 0.0, job.munitions, job.fuel);
            }
            self.award_squad_vet_xp(sid, SALVAGE_XP);
            let label = format!("SALVAGED +{:.0} FUEL +{:.0} MUN", job.fuel, job.munitions);
            self.push_ticker(sx, sz, label, TickerKind::Xp);
            let wid = job.wreck_id;
            if let Some(i) = self.wrecks.iter().position(|w| w.id == wid) {
                let w = self.wrecks.remove(i);
                self.m44.wreck_hp.remove(&wid);
                self.last_crushed_wrecks.push(w);
            }
        }
    }

    // ------------------------------------------------------------- 3. cover snapping

    /// Per-soldier `(offset x, offset z, facing yaw)` of a stationary infantry squad in
    /// cover: each soldier on the cover-line slot the formation solver gives around the
    /// squad's position, and soldiers beside a wreck pressed against its hull looking over
    /// it. Offsets are from the squad's `(x, z)`. Empty for vehicles, moving or garrisoned
    /// squads, and squads in the open (draw `slot_offsets` then).
    pub fn cover_snapped_model_offsets(&self, squad_id: SquadId) -> Vec<(f32, f32, f32)> {
        let Some(sq) = self.squads.get(&squad_id) else {
            return Vec::new();
        };
        if sq.role.is_vehicle()
            || sq.models == 0
            || sq.garrisoned_in.is_some()
            || sq.cur_speed > 0.2
            || sq.target_pos.is_some()
            || !sq.waypoints.is_empty()
        {
            return Vec::new();
        }
        let in_cover = sq.cover != CoverLevel::Open || self.near_wreck_cover(sq.x, sq.z);
        if !in_cover {
            return Vec::new();
        }
        let yaw = sq.cover_facing.unwrap_or(sq.facing_yaw);
        let slots = self.preview_formation(
            sq.x,
            sq.z,
            yaw,
            sq.cover_facing.is_some(),
            sq.max_models as usize,
        );
        let n = sq.models as usize;
        let hulls = self.m84_hulls_near(sq.x, sq.z, 12.0);
        // Each soldier takes the free slot nearest where it stands now.
        let current: Vec<(f32, f32)> = (0..n)
            .map(|i| {
                sq.slot_offsets
                    .get(i)
                    .map(|&(ox, oz)| (sq.x + ox, sq.z + oz))
                    .unwrap_or((sq.x, sq.z))
            })
            .collect();
        let mut taken = vec![false; slots.len()];
        let mut out: Vec<(f32, f32, f32)> = Vec::with_capacity(n);
        for &(cx, cz) in &current {
            let pick = (0..slots.len()).filter(|&k| !taken[k]).min_by(|&a, &b| {
                dist_sq(slots[a].x, slots[a].z, cx, cz)
                    .total_cmp(&dist_sq(slots[b].x, slots[b].z, cx, cz))
            });
            let (mut px, mut pz, mut face) = match pick {
                Some(k) => {
                    taken[k] = true;
                    (slots[k].x, slots[k].z, slots[k].cover_facing.unwrap_or(yaw))
                }
                None => (cx, cz, yaw),
            };
            // Beside a hull: hug its side and look over it.
            if let Some(w) = self
                .wrecks
                .iter()
                .filter(|w| {
                    let (a, c) = hull_local(w.x, w.z, w.yaw, px, pz);
                    let (hl, hw) = crate::m84::wreck_hull_half_extents(w);
                    box_distance(a, c, hl, hw) <= WRECK_COVER_RIM_M
                })
                .min_by(|a, b| dist_sq(a.x, a.z, px, pz).total_cmp(&dist_sq(b.x, b.z, px, pz)))
            {
                // BUG-473 (M84): hug this hull's own retail side, not a Sherman's.
                let (hl, hw) = crate::m84::wreck_hull_half_extents(w);
                let (a, c) = hull_local(w.x, w.z, w.yaw, px, pz);
                let side = if c >= 0.0 { 1.0 } else { -1.0 };
                let a = a.clamp(-hl, hl);
                let c = side
                    * (hw + COVER_HUG_GAP_M.max(crate::m84::SOLDIER_HULL_CLEARANCE_M + 0.05));
                let (s, co) = w.yaw.sin_cos();
                px = w.x + a * s + c * co;
                pz = w.z + a * co - c * s;
                // Look across the hull, away from this side.
                face = (-side * co).atan2(side * s);
            }
            // BUG-473 (M84): nobody stands inside a hull, a map wreck's included.
            // BUG-640 (M87): nor in a man who has his place already.
            let stand = |p: (f32, f32)| {
                let apart = crate::m87::MEN_APART_M.powi(2);
                out.iter()
                    .all(|o| dist_sq(sq.x + o.0, sq.z + o.1, p.0, p.1) >= apart)
            };
            let (cx, cz) = crate::m84::clear_of_where(&self.nav, &hulls, (px, pz), stand);
            out.push((cx - sq.x, cz - sq.z, face));
        }
        out
    }

    /// The window a garrisoned HMG or AT gun fires from: `(window yaw, still moving to a
    /// new window)`.
    pub fn garrison_weapon_window(&self, squad_id: SquadId) -> Option<(f32, bool)> {
        self.m44
            .garrison_aim
            .get(&squad_id)
            .map(|a| (a.window_yaw, a.pending_yaw.is_some()))
    }

    fn step_garrison_windows(&mut self) {
        self.m44.garrison_aim.retain(|id, a| {
            self.squads
                .get(id)
                .is_some_and(|s| s.models > 0 && s.garrisoned_in == Some(a.building_id))
        });
        let guns: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| {
                s.models > 0
                    && s.garrisoned_in.is_some()
                    && matches!(s.role, SquadRole::MachineGun | SquadRole::AtGun)
            })
            .map(|s| s.id)
            .collect();
        for id in guns {
            let Some(sq) = self.squads.get(&id) else {
                continue;
            };
            let Some(bid) = sq.garrisoned_in else {
                continue;
            };
            let Some(b) = self
                .world_buildings
                .iter()
                .find(|b| b.id == bid && !b.destroyed)
            else {
                continue;
            };
            let range = sq.weapon.range_far.max(35.0) + GARRISON_SIGHT_BONUS_M;
            let enemy = sq
                .focus_target
                .and_then(|t| self.squads.get(&t))
                .filter(|e| e.models > 0 && e.team != sq.team)
                // Milestone 55 (BUG-100): never swing onto a target lost in the fog.
                .filter(|e| self.is_squad_visible_to_team(e.id, sq.team))
                .map(|e| (e.x, e.z))
                .or_else(|| {
                    self.squads
                        .values()
                        .filter(|e| {
                            e.team != sq.team && e.models > 0 && e.garrisoned_in != Some(bid)
                        })
                        .filter(|e| dist_sq(e.x, e.z, b.x, b.z) <= range * range)
                        .filter(|e| self.is_squad_visible_to_team(e.id, sq.team))
                        .min_by(|a, c| {
                            dist_sq(a.x, a.z, b.x, b.z).total_cmp(&dist_sq(c.x, c.z, b.x, b.z))
                        })
                        .map(|e| (e.x, e.z))
                });
            // Milestone 47: a direct-face order holds the gun on the windows looking that way
            // (an explicit attack order still swings it onto its target).
            let faced = if sq.focus_target.is_none() {
                self.m47_faced_window_yaw(id, bid)
            } else {
                None
            };
            let desired = faced.or_else(|| {
                enemy.and_then(|(ex, ez)| b.windows_facing(ex, ez).first().map(|w| w.yaw))
            });
            let entry = self.m44.garrison_aim.get(&id).cloned();
            let mut aim = match (entry, desired) {
                (Some(a), _) => a,
                (None, Some(yaw)) => GarrisonAim {
                    building_id: bid,
                    window_yaw: yaw,
                    pending_yaw: None,
                    remaining_secs: 0.0,
                },
                (None, None) => continue,
            };
            if let Some(want) = desired {
                let gap = angle_gap(want, aim.window_yaw);
                let pending_gap = aim.pending_yaw.map(|p| angle_gap(want, p));
                if gap > GARRISON_WINDOW_SWITCH_RAD
                    && pending_gap.is_none_or(|g| g > GARRISON_WINDOW_SWITCH_RAD)
                {
                    aim.pending_yaw = Some(want);
                    aim.remaining_secs = GARRISON_WINDOW_REPOSITION_SECS;
                }
            }
            if let Some(p) = aim.pending_yaw {
                aim.remaining_secs -= SIM_DT;
                if aim.remaining_secs <= 0.0 {
                    aim.window_yaw = p;
                    aim.pending_yaw = None;
                    aim.remaining_secs = 0.0;
                }
            }
            if let Some(sq) = self.squads.get_mut(&id) {
                if aim.pending_yaw.is_some() {
                    // Carrying the gun across the room: no shots until it is set up again.
                    sq.shot_cooldown = sq.shot_cooldown.max(aim.remaining_secs);
                } else {
                    sq.facing_yaw = aim.window_yaw;
                    sq.turret_yaw = aim.window_yaw;
                }
            }
            self.m44.garrison_aim.insert(id, aim);
        }
    }

    // ------------------------------------------------------------- 4. vehicles

    /// The Sherman's shell state: `(HE loaded, switch seconds left, recharge seconds left)`.
    pub fn sherman_ammo(&self, squad_id: SquadId) -> Option<(bool, f32, f32)> {
        let sq = self.squads.get(&squad_id).filter(|s| is_sherman(s))?;
        let st = self.m44.sherman_ammo.get(&sq.id);
        Some(
            st.map(|s| (s.he, s.switch_remaining_secs, s.recharge_remaining_secs))
                .unwrap_or((false, 0.0, 0.0)),
        )
    }

    /// Whether `squad_id` carries the Sherman HE/AP switch.
    pub fn has_sherman_ammo_switch(&self, squad_id: SquadId) -> bool {
        self.squads
            .get(&squad_id)
            .is_some_and(|s| s.models > 0 && is_sherman(s))
    }

    /// The kit card's two shell buttons on a 75 mm Sherman (Milestone 72): load the other
    /// rounds through [`Self::toggle_sherman_ammo`]. `None` for any other tank.
    pub(crate) fn m72_switch_sherman_shells(
        &mut self,
        player_id: PlayerId,
        squad_id: SquadId,
        he: bool,
    ) -> Option<bool> {
        if !self.squads.get(&squad_id).is_some_and(is_sherman) {
            return None;
        }
        let loaded_he = self.m44.sherman_ammo.get(&squad_id).is_some_and(|s| s.he);
        Some(loaded_he != he && self.toggle_sherman_ammo(player_id, squad_id))
    }

    fn toggle_sherman_ammo(&mut self, player_id: PlayerId, squad_id: SquadId) -> bool {
        let Some(sq) = self.squads.get(&squad_id).filter(|s| {
            s.owner == player_id && s.models > 0 && is_sherman(s) && !s.abandoned_vehicle
        }) else {
            return false;
        };
        let mut st = self
            .m44
            .sherman_ammo
            .get(&squad_id)
            .cloned()
            .unwrap_or_default();
        if st.recharge_remaining_secs > 0.0 || st.switch_remaining_secs > 0.0 {
            return false;
        }
        let (x, z) = (sq.x, sq.z);
        let weapon = if st.he {
            st.he = false;
            st.ap_weapon.take().unwrap_or_else(|| sq.weapon.clone())
        } else {
            st.he = true;
            st.ap_weapon = Some(sq.weapon.clone());
            sherman_he_weapon(&sq.weapon)
        };
        st.switch_remaining_secs = SHERMAN_AMMO_SWITCH_SECS;
        st.recharge_remaining_secs = SHERMAN_AMMO_RECHARGE_SECS;
        let he = st.he;
        self.m44.sherman_ammo.insert(squad_id, st);
        if let Some(sq) = self.squads.get_mut(&squad_id) {
            sq.weapon = weapon;
            sq.mag_remaining = sq.weapon.mag_size.max(1);
            sq.shot_cooldown = sq.shot_cooldown.max(SHERMAN_AMMO_SWITCH_SECS);
        }
        self.push_ticker(
            x,
            z,
            if he {
                "HE SHELLS LOADING"
            } else {
                "AP SHELLS LOADING"
            },
            TickerKind::Bounce,
        );
        true
    }

    fn step_sherman_ammo(&mut self) {
        self.m44
            .sherman_ammo
            .retain(|id, _| self.squads.contains_key(id));
        for (id, st) in self.m44.sherman_ammo.iter_mut() {
            st.recharge_remaining_secs = (st.recharge_remaining_secs - SIM_DT).max(0.0);
            if st.switch_remaining_secs > 0.0 {
                st.switch_remaining_secs = (st.switch_remaining_secs - SIM_DT).max(0.0);
                if let Some(sq) = self.squads.get_mut(id) {
                    sq.shot_cooldown = sq.shot_cooldown.max(st.switch_remaining_secs);
                }
            }
        }
    }

    /// [`SimCommand::PopVehicleSmoke`]: the legacy Panzer Tactician pop when it applies,
    /// else the vehicle's own retail smoke ability from its command card.
    pub(crate) fn m44_pop_vehicle_smoke(&mut self, player_id: PlayerId, squad_id: SquadId) {
        if self.has_commander_smoke(player_id, squad_id) {
            self.pop_vehicle_smoke(player_id, squad_id);
            return;
        }
        let Some(sq) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && s.models > 0)
        else {
            return;
        };
        let stem = self.squad_kit(sq).and_then(|kit| {
            kit.abilities_of(crate::squad_kits::AbilityArchetype::VehicleSmoke)
                .find(|a| self.ability_lock(sq, a).is_none())
                .map(|a| a.stem.clone())
        });
        let Some(ability_stem) = stem else {
            return;
        };
        let (x, z) = (sq.x, sq.z);
        self.m23_apply_command(
            player_id,
            &SimCommand::ActivateSquadAbility {
                squad_id,
                ability_stem,
                target_x: x,
                target_z: z,
                target_squad: None,
                end_x: None,
                end_z: None,
            },
        );
    }

    /// Whether `squad_id` holds position ([`SimCommand::ToggleHoldPosition`]).
    pub fn is_holding_position(&self, squad_id: SquadId) -> bool {
        self.m44.hold_position.contains(&squad_id)
    }

    fn toggle_hold_position(&mut self, player_id: PlayerId, squad_id: SquadId) {
        let Some(sq) = self
            .squads
            .get(&squad_id)
            .filter(|s| s.owner == player_id && s.models > 0)
        else {
            return;
        };
        let (x, z) = (sq.x, sq.z);
        let on = !self.m44.hold_position.remove(&squad_id);
        if on {
            self.m44.hold_position.insert(squad_id);
            if let Some(sq) = self.squads.get_mut(&squad_id) {
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.capturing_point = None;
                if matches!(
                    sq.order,
                    OrderKind::AttackSquad(_) | OrderKind::AttackMove { .. }
                ) {
                    sq.order = OrderKind::None;
                }
            }
        }
        self.push_ticker(
            x,
            z,
            if on {
                "HOLDING POSITION"
            } else {
                "FREE TO MOVE"
            },
            TickerKind::Bounce,
        );
    }

    /// Before movement: a squad holding position does not chase a target out of range.
    pub(crate) fn step_m44_before_movement(&mut self) {
        self.m44
            .hold_position
            .retain(|id| self.squads.get(id).is_some_and(|s| s.models > 0));
        let held: Vec<SquadId> = self.m44.hold_position.iter().copied().collect();
        for id in held {
            let Some(sq) = self.squads.get(&id) else {
                continue;
            };
            let OrderKind::AttackSquad(t) = sq.order else {
                continue;
            };
            let range = sq.weapon.range_far.max(1.0);
            let out_of_range = self
                .squads
                .get(&t)
                .is_none_or(|e| e.models == 0 || dist_sq(e.x, e.z, sq.x, sq.z) > range * range);
            if out_of_range && let Some(sq) = self.squads.get_mut(&id) {
                sq.order = OrderKind::None;
                sq.waypoints.clear();
                sq.target_pos = None;
                sq.cur_speed = 0.0;
            }
        }
    }

    /// Minesweepers ([`crate::Squad::has_minesweeper`]) disarm the nearest enemy mine within
    /// [`MINE_DISARM_RANGE_M`] (wire within [`crate::WIRE_CUT_RADIUS`]) over
    /// [`crate::MINE_SWEEP_SECS`] while standing or walking slowly. The mine is removed
    /// without going off and the squad earns [`MINE_DISARM_XP`].
    pub(crate) fn m44_step_minesweepers(&mut self) {
        let sweepers: Vec<(SquadId, TeamId, f32, f32, f32)> = self
            .squads
            .values()
            .filter(|s| {
                s.has_minesweeper && s.models > 0 && !s.retreating && s.garrisoned_in.is_none()
            })
            .map(|s| (s.id, s.team, s.x, s.z, s.cur_speed))
            .collect();
        let live: BTreeSet<SquadId> = sweepers.iter().map(|s| s.0).collect();
        self.m44.mine_disarms.retain(|id, _| live.contains(id));
        for (sid, team, sx, sz, speed) in sweepers {
            if let Some(s) = self.squads.get_mut(&sid) {
                s.sweep_timer_secs = (s.sweep_timer_secs - SIM_DT).max(0.0);
            }
            if speed > MINE_DISARM_MAX_SPEED_MPS {
                self.m44.mine_disarms.remove(&sid);
                continue;
            }
            // Keep the mine already being disarmed while it is still there and in reach.
            let keep = self
                .m44
                .mine_disarms
                .get(&sid)
                .is_some_and(|d| match d.defense_id {
                    Some(id) => self.field_defenses.iter().any(|f| {
                        f.id == id
                            && !f.destroyed
                            && dist_sq(f.x, f.z, sx, sz)
                                <= MINE_DISARM_RANGE_M * MINE_DISARM_RANGE_M
                    }),
                    None => dist_sq(d.x, d.z, sx, sz) <= MINE_DISARM_RANGE_M * MINE_DISARM_RANGE_M,
                });
            if !keep {
                let next = self
                    .field_defenses
                    .iter()
                    .filter(|d| !d.destroyed && d.team != team)
                    .filter(|d| match d.kind {
                        FieldDefenseKind::LandMine | FieldDefenseKind::TellerMine => {
                            dist_sq(d.x, d.z, sx, sz) <= MINE_DISARM_RANGE_M * MINE_DISARM_RANGE_M
                        }
                        FieldDefenseKind::BarbedWire => {
                            dist_sq(d.x, d.z, sx, sz) <= WIRE_CUT_RADIUS * WIRE_CUT_RADIUS
                        }
                        _ => false,
                    })
                    .min_by(|a, b| dist_sq(a.x, a.z, sx, sz).total_cmp(&dist_sq(b.x, b.z, sx, sz)))
                    .map(|d| MineDisarm {
                        defense_id: Some(d.id),
                        x: d.x,
                        z: d.z,
                        progress_secs: 0.0,
                    })
                    .or_else(|| {
                        self.smine_square_near(team, sx, sz, MINE_DISARM_RANGE_M)
                            .map(|(x, z)| MineDisarm {
                                defense_id: None,
                                x,
                                z,
                                progress_secs: 0.0,
                            })
                    });
                match next {
                    Some(d) => {
                        self.m44.mine_disarms.insert(sid, d);
                    }
                    None => {
                        self.m44.mine_disarms.remove(&sid);
                        continue;
                    }
                }
            }
            let done = {
                let d = self.m44.mine_disarms.get_mut(&sid).expect("disarm");
                d.progress_secs += SIM_DT;
                d.progress_secs >= MINE_SWEEP_SECS - 1e-4
            };
            if !done {
                continue;
            }
            let d = self.m44.mine_disarms.remove(&sid).expect("disarm");
            let cleared = match d.defense_id {
                Some(id) => self
                    .field_defenses
                    .iter_mut()
                    .find(|f| f.id == id && !f.destroyed)
                    .map(|f| {
                        f.destroyed = true;
                        f.hp = 0.0;
                        (f.kind, f.x, f.z)
                    }),
                None => self
                    .sweep_smine_square(team, d.x, d.z, 1.0)
                    .map(|(x, z)| (FieldDefenseKind::SMineField, x, z)),
            };
            let Some((kind, x, z)) = cleared else {
                continue;
            };
            if let Some(s) = self.squads.get_mut(&sid) {
                s.sweep_timer_secs = MINE_SWEEP_SECS;
            }
            let label = if kind == FieldDefenseKind::BarbedWire {
                "WIRE CUT"
            } else {
                self.award_squad_vet_xp(sid, MINE_DISARM_XP);
                "MINE CLEARED"
            };
            self.push_ticker(x, z, label, TickerKind::Xp);
        }
    }

    /// Centre of an enemy S-mine square within `radius` of `(x, z)` that still holds mines.
    fn smine_square_near(&self, team: TeamId, x: f32, z: f32, radius: f32) -> Option<(f32, f32)> {
        let mut best: Option<(f32, (f32, f32))> = None;
        for d in &self.field_defenses {
            if d.destroyed || d.team == team || d.kind != FieldDefenseKind::SMineField {
                continue;
            }
            for (i, &mines) in d.square_mines.iter().enumerate() {
                if mines == 0 {
                    continue;
                }
                let (cx, cz) = crate::m22::smine_square_center(d.x, d.z, d.yaw, i as u8);
                let d2 = dist_sq(cx, cz, x, z);
                if d2 <= radius * radius && best.is_none_or(|b| d2 < b.0) {
                    best = Some((d2, (cx, cz)));
                }
            }
        }
        best.map(|b| b.1)
    }

    // ------------------------------------------------------------- 5. bridges

    /// Add a bridge (scripted maps and tests); scenario bridges are read at load.
    pub fn add_bridge(
        &mut self,
        x: f32,
        z: f32,
        yaw: f32,
        half_len: f32,
        half_width: f32,
        hp: f32,
    ) -> u32 {
        let id = self
            .bridges
            .iter()
            .map(|b| b.id)
            .max()
            .unwrap_or(0)
            .max(self.m44.next_bridge_id)
            + 1;
        self.m44.next_bridge_id = id;
        self.bridges.push(MapBridge {
            id,
            entity_id: 0,
            ebp: String::new(),
            x,
            z,
            yaw,
            half_len,
            half_width,
            hp,
            max_hp: hp,
            destroyed: false,
        });
        id
    }

    /// Damage bridges whose span lies within `radius` of `(x, z)`; each takes
    /// `damage` x [`BRIDGE_RECEIVED_DAMAGE_MULT`]. A bridge at 0 health collapses.
    pub fn damage_bridges_near(&mut self, x: f32, z: f32, radius: f32, damage: f32) {
        let mut fallen = Vec::new();
        for b in &mut self.bridges {
            if b.destroyed {
                continue;
            }
            let (a, c) = b.local(x, z);
            if box_distance(a, c, b.half_len, b.half_width) > radius {
                continue;
            }
            b.hp -= damage * BRIDGE_RECEIVED_DAMAGE_MULT;
            if b.hp <= 0.0 {
                fallen.push(b.id);
            }
        }
        for id in fallen {
            self.collapse_bridge(id);
        }
    }

    /// Bring bridge `bridge_id` down: its span closes and whoever stands on it dies.
    pub fn collapse_bridge(&mut self, bridge_id: u32) {
        let Some(b) = self
            .bridges
            .iter_mut()
            .find(|b| b.id == bridge_id && !b.destroyed)
        else {
            return;
        };
        b.hp = 0.0;
        b.destroyed = true;
        let b = b.clone();
        let saved = self
            .nav
            .close_box_saving(b.x, b.z, b.yaw, b.half_len, b.half_width);
        self.m44.bridge_nav.insert(bridge_id, saved);
        let dead: Vec<SquadId> = self
            .squads
            .values()
            .filter(|s| {
                s.models > 0
                    && s.garrisoned_in.is_none()
                    && s.boarded_in.is_none()
                    && b.contains(s.x, s.z)
            })
            .map(|s| s.id)
            .collect();
        for id in &dead {
            if let Some(s) = self.squads.get_mut(id) {
                s.models = 0;
            }
        }
        if !dead.is_empty() {
            self.cleanup_dead_squads(dead);
        }
        // Hulls (old and new) on the span go into the river.
        let gone: Vec<u32> = self
            .wrecks
            .iter()
            .filter(|w| b.contains(w.x, w.z))
            .map(|w| w.id)
            .collect();
        for id in gone {
            self.remove_wreck(id, "WRECK LOST");
        }
        for k in [-0.6f32, 0.0, 0.6] {
            let (s, c) = b.yaw.sin_cos();
            self.explosions.push(ExplosionEvent {
                x: b.x + s * b.half_len * k,
                z: b.z + c * b.half_len * k,
                radius: 6.0,
                remaining_secs: 0.9,
            });
        }
        self.push_ticker(b.x, b.z, "BRIDGE DESTROYED!", TickerKind::Critical);
    }

    fn order_repair_bridge(&mut self, player_id: PlayerId, squad_id: SquadId, bridge_id: u32) {
        let Some(sq) = self.squads.get(&squad_id).filter(|s| {
            s.owner == player_id && s.models > 0 && !s.retreating && s.role == SquadRole::Pioneer
        }) else {
            return;
        };
        let Some(b) = self
            .bridges
            .iter()
            .find(|b| b.id == bridge_id && b.hp < b.max_hp)
        else {
            return;
        };
        let (ex, ez) = nearer_end(b, (sq.x, sq.z));
        self.release_garrison_toward(player_id, squad_id, (ex, ez));
        self.m44.bridge_repairs.insert(squad_id, bridge_id);
        self.m44_walk_to(squad_id, ex, ez);
    }

    fn step_bridge_repairs(&mut self) {
        let jobs: Vec<(SquadId, u32)> = self
            .m44
            .bridge_repairs
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect();
        for (sid, bid) in jobs {
            let Some(sq) = self
                .squads
                .get(&sid)
                .filter(|s| s.models > 0 && !s.retreating)
            else {
                self.m44.bridge_repairs.remove(&sid);
                continue;
            };
            let Some(b) = self.bridges.iter().find(|b| b.id == bid) else {
                self.m44.bridge_repairs.remove(&sid);
                continue;
            };
            if b.hp >= b.max_hp {
                self.m44.bridge_repairs.remove(&sid);
                continue;
            }
            let (ex, ez) = nearer_end(b, (sq.x, sq.z));
            if dist_sq(ex, ez, sq.x, sq.z) > BRIDGE_REPAIR_REACH_M * BRIDGE_REPAIR_REACH_M {
                if sq.target_pos.is_none() && sq.waypoints.is_empty() {
                    self.m44_walk_to(sid, ex, ez);
                }
                continue;
            }
            let models = sq.models as f32;
            if sq.target_pos.is_some() || !sq.waypoints.is_empty() {
                self.m44_stop_walking(sid);
            }
            self.m86_note_work(sid, crate::m86::Work::Repair);
            let rebuilt = {
                let b = self
                    .bridges
                    .iter_mut()
                    .find(|b| b.id == bid)
                    .expect("bridge");
                b.hp = (b.hp + BRIDGE_REPAIR_HP_PER_MAN_SEC * models * SIM_DT).min(b.max_hp);
                if b.hp >= b.max_hp {
                    let was_down = b.destroyed;
                    b.destroyed = false;
                    Some((was_down, b.x, b.z))
                } else {
                    None
                }
            };
            if let Some((was_down, x, z)) = rebuilt {
                self.m44.bridge_repairs.remove(&sid);
                if was_down {
                    if let Some(saved) = self.m44.bridge_nav.remove(&bid) {
                        self.nav.restore_cells(&saved);
                    }
                    self.push_ticker(x, z, "BRIDGE REBUILT!", TickerKind::Xp);
                } else {
                    self.push_ticker(x, z, "BRIDGE REPAIRED", TickerKind::Xp);
                }
                self.award_squad_vet_xp(sid, SALVAGE_XP);
            }
        }
    }

    /// Bridge `bridge_id`'s health: `(hp, max_hp, collapsed)`.
    pub fn bridge_state(&self, bridge_id: u32) -> Option<(f32, f32, bool)> {
        self.bridges
            .iter()
            .find(|b| b.id == bridge_id)
            .map(|b| (b.hp, b.max_hp, b.destroyed))
    }

    // ------------------------------------------------------------- hooks

    /// A blast also wears down wrecks and bridges.
    pub(crate) fn m44_blast(&mut self, x: f32, z: f32, radius: f32, damage: f32, indirect: bool) {
        self.damage_wrecks_near(x, z, radius, damage, indirect);
        if damage >= BRIDGE_MIN_BLAST_DAMAGE {
            self.damage_bridges_near(x, z, radius, damage);
        }
    }

    /// Milestone 44 per-tick work after movement.
    pub(crate) fn step_m44(&mut self) {
        let live: BTreeSet<u32> = self.wrecks.iter().map(|w| w.id).collect();
        self.m44.wreck_hp.retain(|id, _| live.contains(id));
        self.hold_vehicles_off_bars();
        self.step_salvage();
        self.step_bridge_repairs();
        self.step_sherman_ammo();
        self.step_garrison_windows();
    }

    pub(crate) fn hash_m44(&self, h: &mut u64) {
        let m = &self.m44;
        for (id, hp) in &m.wreck_hp {
            mix_u64(h, u64::from(*id) ^ (u64::from(hp.to_bits()) << 32));
        }
        for (sid, j) in &m.salvage_jobs {
            mix_u64(h, u64::from(*sid) ^ (u64::from(j.wreck_id) << 32));
            mix_u64(h, u64::from(j.progress_secs.to_bits()));
        }
        for (sid, bid) in &m.bridge_repairs {
            mix_u64(h, u64::from(*sid) ^ (u64::from(*bid) << 32));
        }
        for (sid, s) in &m.sherman_ammo {
            mix_u64(h, u64::from(*sid) ^ (u64::from(s.he) << 40));
            mix_u64(
                h,
                u64::from(s.switch_remaining_secs.to_bits())
                    ^ (u64::from(s.recharge_remaining_secs.to_bits()) << 32),
            );
        }
        for sid in &m.hold_position {
            mix_u64(h, 0x4400_0000 ^ u64::from(*sid));
        }
        for (sid, d) in &m.mine_disarms {
            mix_u64(
                h,
                u64::from(*sid) ^ (u64::from(d.defense_id.unwrap_or(u32::MAX)) << 32),
            );
            mix_u64(h, u64::from(d.progress_secs.to_bits()));
        }
        for (sid, a) in &m.garrison_aim {
            mix_u64(
                h,
                u64::from(*sid) ^ (u64::from(a.window_yaw.to_bits()) << 32),
            );
            mix_u64(h, u64::from(a.remaining_secs.to_bits()));
        }
        for b in &self.bridges {
            mix_u64(h, u64::from(b.id) ^ (u64::from(b.destroyed) << 40));
            mix_u64(h, u64::from(b.hp.to_bits()));
        }
    }
}

/// The bank end of `b` nearer `from`.
fn nearer_end(b: &MapBridge, from: (f32, f32)) -> (f32, f32) {
    let [e0, e1] = b.ends();
    if dist_sq(e0.0, e0.1, from.0, from.1) <= dist_sq(e1.0, e1.1, from.0, from.1) {
        e0
    } else {
        e1
    }
}
