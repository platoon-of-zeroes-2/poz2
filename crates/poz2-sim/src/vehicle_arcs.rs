//! How far to either side a vehicle's guns lay: retail `weapon_bag/tracking/normal`
//! `max_left` / `max_right`, read from every weapon file a playable vehicle mounts
//! (`AttribArchive.sga`, patch 4.0.24336.0). A gun with 180° has a turret or a ring mount and
//! is not listed. `live_every_vehicle_gun_keeps_its_retail_arc` checks the tables.
use crate::Squad;
use std::f32::consts::PI;

use crate::vehicles::vehicle_secondary_weapons::{SecondaryMount, VehicleSecondaryWeapon};
use crate::wrap_angle;

/// Weapons that do not turn all the way round: `(weapon blueprint, max_left, max_right,
/// tracking/fire_cone_angle)`, degrees.
pub const RETAIL_GUN_ARCS: &[(&str, f32, f32, f32)] = &[
    ("_halftrack_mg42_vehicle_rear_mp", 35.0, 35.0, 5.0),
    ("aec_coaxial_vehicle_turret_mp", 0.0, 0.0, 10.0),
    ("brummbar_150mm_bunker_buster_mp", 25.0, 25.0, 5.0),
    ("brummbar_150mm_bunker_buster_scatter_mp", 25.0, 25.0, 5.0),
    ("brummbar_150mm_mp", 25.0, 25.0, 5.0),
    ("churchill_flamethrower_mp", 10.0, 25.0, 10.0),
    ("churchill_flamethrower_sweep_mp", 18.0, 25.0, 10.0),
    ("churchill_hull_defense_left_mp", 70.0, 70.0, 10.0),
    ("churchill_hull_defense_right_mp", 70.0, 70.0, 10.0),
    (
        "churchill_mk7_coaxial_vehicle_turret_avre_new_mp",
        0.0,
        0.0,
        10.0,
    ),
    ("churchill_mk7_coaxial_vehicle_turret_mp", 0.0, 0.0, 10.0),
    ("churchill_mk7_vehicle_hull_mp", 20.0, 20.0, 10.0),
    ("churchill_vickers_k_mount_mp", 15.0, 15.0, 5.0),
    ("coaxial_vehicle_hull_mp", 35.0, 35.0, 5.0),
    ("coaxial_vehicle_turret_rear_mp", 35.0, 35.0, 5.0),
    ("comet_auto_crew_grenades_driver", 100.0, 100.0, 5.0),
    ("comet_auto_crew_grenades_gunner", 100.0, 100.0, 5.0),
    ("comet_coaxial_vehicle_turret_mp", 0.0, 0.0, 10.0),
    ("comet_vehicle_hull_gun_mp", 35.0, 35.0, 10.0),
    ("cromwell_coaxial_vehicle_turret_mp", 0.0, 0.0, 10.0),
    ("cromwell_vehicle_hull_mp", 20.0, 20.0, 10.0),
    ("dodge_wc51_m1917_30cal_mp", 60.0, 60.0, 5.0),
    ("dodge_wc51_m2hb_50cal_mp", 60.0, 60.0, 5.0),
    ("elefant_88mm_gun_mp", 15.0, 15.0, 5.0),
    ("generic_mg34_coaxial_mp", 3.0, 3.0, 5.0),
    ("generic_mg34_hull_mp", 35.0, 35.0, 10.0),
    ("grw34_81mm_mortar_halftrack_mp", 15.0, 15.0, 20.0),
    (
        "grw34_81mm_mortar_halftrack_victor_target_mp",
        50.0,
        50.0,
        20.0,
    ),
    ("halftrack_250_mg42_vehicle_lockdown_mp", 35.0, 35.0, 5.0),
    ("halftrack_250_mg42_vehicle_mp", 35.0, 35.0, 5.0),
    ("halftrack_flammenwerfer_mp", 175.0, 5.0, 10.0),
    ("halftrack_flammenwerfer_right_mp", 5.0, 175.0, 10.0),
    ("halftrack_mg42_vehicle_mp", 35.0, 35.0, 5.0),
    ("hetzer_keobe_flamethrower__mp", 10.0, 10.0, 2.0),
    ("hetzer_mg34_pintle_mp", 30.0, 30.0, 5.0),
    ("infantry_vickers_k_machine_gun_mp", 90.0, 90.0, 3.0),
    ("is2_coaxial_vehicle_turret_mp", 0.0, 0.0, 10.0),
    ("isu152_ml-20s_152mm_armor_piercing_mp", 15.0, 15.0, 5.0),
    ("isu152_ml-20s_152mm_howitzer_gun_mp", 15.0, 15.0, 5.0),
    ("jagdpanzer_iv_pak_42_75mm_mp", 15.0, 15.0, 5.0),
    ("jagdtiger_mg34_hull_mp", 35.0, 35.0, 10.0),
    ("jagdtiger_pak_44_128mm_gun_mp", 8.0, 8.0, 5.0),
    (
        "jagdtiger_pak_44_128mm_gun_supporting_fire_mp",
        8.0,
        8.0,
        5.0,
    ),
    ("jagdtiger_pak_44_128mm_piercing_gun_mp", 8.0, 8.0, 5.0),
    ("katyusha_bm_13_16_precision_rocket_mp", 0.0, 0.0, 45.0),
    ("katyusha_bm_13_16_rocket_mp", 0.0, 0.0, 45.0),
    ("katyusha_bm_13_16_rocket_victortarget_mp", 0.0, 0.0, 45.0),
    ("kubelwagen_mg34_pintle_mp", 30.0, 30.0, 5.0),
    ("kv_coaxial_vehicle_hull_mp", 35.0, 35.0, 5.0),
    ("kv_coaxial_vehicle_turret_mp", 0.0, 0.0, 10.0),
    ("m15a1_aa_half_track_50cal_left_mp", 10.0, 10.0, 20.0),
    ("m15a1_aa_half_track_50cal_right_mp", 10.0, 10.0, 20.0),
    ("m15a1_halftrack_37mm_mp", 10.0, 10.0, 20.0),
    ("m1_81mm_mortar_mp", 15.0, 15.0, 20.0),
    ("m3_halftrack_m2hb_50cal_mp", 35.0, 35.0, 5.0),
    (
        "m3a1_scout_car_30cal_browning_m1919__machine_gun_rear_mp",
        35.0,
        35.0,
        5.0,
    ),
    ("m3a1_scout_car_m2hb_hmg_mp", 35.0, 35.0, 5.0),
    ("m5_halftrack_m2hb_hmg_mp", 35.0, 35.0, 60.0),
    ("m5a1_stuart_m1919a4_30_cal_coaxial_mp", 35.0, 35.0, 5.0),
    ("m5a1_stuart_m1919a4_30_cal_hull_mp", 35.0, 35.0, 5.0),
    (
        "m7b1_priest_m2a1_105mm_creeping_barrage_mp",
        20.0,
        20.0,
        2.0,
    ),
    ("m7b1_priest_m2a1_105mm_dummy_mp", 20.0, 20.0, 2.0),
    ("m7b1_priest_m2a1_105mm_mp", 12.0, 12.0, 2.0),
    ("m7b1_priest_m2a1_105mm_victor_target_mp", 12.0, 12.0, 2.0),
    ("m7b1_priest_m2hb_50cal_mounted_mp", 45.0, 45.0, 5.0),
    ("m8_greyhound_m1919a4_30cal_coaxial_mp", 15.0, 15.0, 5.0),
    ("mg34_coaxial_generic_mp", 0.0, 0.0, 10.0),
    ("mg34_coaxial_generic_tigerace_mp", 0.0, 0.0, 10.0),
    ("mg34_coaxial_panzer2_mp", 3.0, 3.0, 5.0),
    ("mg34_hull_mp", 35.0, 35.0, 10.0),
    ("mg42_hull_mounted_sturmtiger_mp", 30.0, 30.0, 5.0),
    ("mg42_turret_mounted_panzerwerfer_mp", 35.0, 35.0, 2.0),
    ("mg42_turret_mounted_stugiv_mp", 35.0, 35.0, 2.0),
    ("ostwind_mg34_hull_mp", 35.0, 35.0, 10.0),
    ("pershing_coaxial_vehicle_turret_mp", 0.0, 0.0, 5.0),
    ("pershing_vehicle_hull_mp", 35.0, 35.0, 5.0),
    ("puma_mg42_mp", 0.0, 0.0, 10.0),
    ("scout_car_mg34_coaxial_generic_mp", 10.0, 10.0, 10.0),
    ("sdkfz_234_mg42_mp", 2.0, 2.0, 2.0),
    ("sdkfz_251_mg42_mp", 35.0, 35.0, 5.0),
    ("sexton_dummy_mp", 20.0, 20.0, 2.0),
    ("sexton_spg_25_pounder_airburst_mp", 12.0, 12.0, 2.0),
    ("sexton_spg_25_pounder_creeping_mp", 12.0, 12.0, 2.0),
    ("sexton_spg_25_pounder_mp", 12.0, 12.0, 2.0),
    ("sexton_spg_25_pounder_supercharge_mp", 12.0, 12.0, 2.0),
    ("sherman_coaxil_turret_mp", 0.0, 0.0, 5.0),
    ("sherman_firefly_coaxial_vehicle_turret_mp", 0.0, 0.0, 10.0),
    ("sherman_firefly_rocket_left_mp", 10.0, 10.0, 5.0),
    ("sherman_firefly_rocket_right_mp", 10.0, 10.0, 5.0),
    ("sherman_hull_gun_mp", 20.0, 20.0, 5.0),
    ("sherman_m4a3_coaxial_vehicle_turret_mp", 0.0, 0.0, 5.0),
    ("sherman_m4a3_vehicle_hull_mp", 20.0, 20.0, 5.0),
    ("stug_75mm_mp", 15.0, 15.0, 5.0),
    ("stug_75mm_short_commander_mp", 8.0, 8.0, 5.0),
    ("stug_75mm_short_commander_smoke_mp", 8.0, 8.0, 5.0),
    ("sturmtiger_rw_61_380mm_rocket_launcher", 25.0, 25.0, 5.0),
    ("su76_76mm_zis-3sh_gun_mp", 5.0, 5.0, 5.0),
    ("su85_d5t_85mm__mp", 15.0, 15.0, 5.0),
    ("t34_76_85_coaxial_vehicle_hull_mp", 35.0, 35.0, 5.0),
    ("t34_76_85_coaxial_vehicle_turret_mp", 0.0, 0.0, 10.0),
    ("t70_coaxial_vehicle_turret_mp", 10.0, 10.0, 10.0),
    ("universal_carrier_bren_lmg_mp", 15.0, 15.0, 5.0),
    (
        "universal_carrier_ronson_flamethrower_system_mp",
        45.0,
        45.0,
        5.0,
    ),
    ("vickers_k_universal_carrier", 45.0, 45.0, 5.0),
    ("vickers_k_universal_carrier_suppression", 90.0, 90.0, 5.0),
    ("walking_stuka_napalm_rockets_mp", 20.0, 20.0, 15.0),
    (
        "walking_stuka_napalm_rockets_no_scatter_mp",
        20.0,
        20.0,
        15.0,
    ),
];

/// The same arcs by squad, for a vehicle whose weapon carries no blueprint name (the offline
/// tables, saved games): `(needle in the squad or display name, half arc in degrees)`.
/// The first match counts.
const ARCS_BY_VEHICLE: &[(&str, f32)] = &[
    ("stug_iii_e_commander", 8.0),
    ("stug", 15.0),
    ("su_85", 15.0),
    ("su85", 15.0),
    ("su_76", 5.0),
    ("su76", 5.0),
    ("isu_152", 15.0),
    ("isu152", 15.0),
    ("jagdtiger", 8.0),
    ("sturmtiger", 25.0),
    ("brummbar", 25.0),
    ("sturmpanzer", 25.0),
    ("elefant", 15.0),
    ("jagdpanzer", 15.0),
    ("hetzer", 10.0),
    // The gun entity's own laying weapon (`..._dummy_mp`) turns 20°, the round 12°.
    ("priest", 20.0),
    ("m7b1", 20.0),
    ("sexton", 20.0),
    ("universal_carrier", 15.0),
    ("bren_carrier", 15.0),
    ("kubelwagen", 30.0),
    ("m3a1", 35.0),
    ("m3_halftrack", 35.0),
    ("m5_halftrack", 35.0),
    ("aef_halftrack", 35.0),
    ("mechanized_250", 35.0),
    ("sdkfz_251_halftrack", 35.0),
    ("mortar_250", 15.0),
    ("m21_mortar", 15.0),
    ("dodge_wc51_squad", 60.0),
];

/// How far weapon `stem` lays to the left and right (degrees), and its fire cone; `None` for
/// one that turns all the way round.
pub fn retail_gun_arc_deg(stem: &str) -> Option<(f32, f32, f32)> {
    RETAIL_GUN_ARCS
        .iter()
        .find(|(s, ..)| s.eq_ignore_ascii_case(stem))
        .map(|&(_, left, right, cone)| (left, right, cone))
}

/// `m15a1_aa_half_track_dummy_mp`: how far the M15A1's gun mount turns (degrees).
const M15A1_MOUNT_ARC_DEG: f32 = 135.0;

/// Half arc (degrees) about the hull's nose a vehicle's main gun lays in; `None` for a turret
/// or ring mount.
pub fn main_gun_half_arc_deg(sq: &Squad) -> Option<f32> {
    let stem = sq.weapon.weapon_stem.as_str();
    // The M15A1's 37 mm lays 10° in a mount (`m15a1_aa_half_track_dummy_mp`) that itself
    // turns 135°; the Flammpanzerwagen has a flame projector on either side (-175..5 and
    // -5..175).
    if stem.starts_with("m15a1") || sq.retail_squad.starts_with("m15a1") {
        return Some(M15A1_MOUNT_ARC_DEG);
    }
    // The Quad .50 mount turns all the way round (`tracking/normal` 180° either side); the
    // M5 it sits on keeps the 35° of the pintle M2HB it replaced.
    if stem.contains("flammenwerfer")
        || sq.has_quad_fifty
        || stem == crate::combat::situational_modifiers::QUAD_FIFTY
    {
        return None;
    }
    if let Some((left, right, _)) = retail_gun_arc_deg(stem) {
        return Some(left.max(right));
    }
    let key = format!("{} {}", sq.retail_squad, sq.display_name)
        .to_ascii_lowercase()
        .replace(['-', ' ', '.'], "_");
    ARCS_BY_VEHICLE
        .iter()
        .find(|(needle, _)| key.contains(needle))
        .map(|&(_, deg)| deg)
}

/// A gun that lays no further than this is fixed to its mount (a coaxial machine gun): it
/// fires at whatever its weapon's `fire_cone_angle` takes in.
const FIXED_GUN_MAX_DEG: f32 = 10.0;

impl VehicleSecondaryWeapon {
    /// How far to the left and right (rad) of [`SecondaryMount::arc_center`] this gun fires:
    /// its retail traverse, or the weapon's fire cone when it is fixed to its mount.
    pub fn arc_rad(&self) -> (f32, f32) {
        match retail_gun_arc_deg(&self.weapon_stem) {
            Some((left, right, cone)) => {
                let reach = |deg: f32| {
                    if deg <= FIXED_GUN_MAX_DEG {
                        deg.max(cone).to_radians()
                    } else {
                        deg.to_radians()
                    }
                };
                (reach(left), reach(right))
            }
            // Named in the archive and not in the table: it turns all the way round (the
            // Crocodile's 75 mm turret, crew grenades, cupola machine guns).
            None if !self.weapon_stem.is_empty() => (PI, PI),
            None => (self.mount.half_arc_rad(), self.mount.half_arc_rad()),
        }
    }

    /// The yaw the arc is centred on. A gun on a car's or half-track's body (the M3A1's and
    /// Sd.Kfz. 251's rear machine gun, the 251's flame projectors, the Panzerwerfer's MG)
    /// goes by the hull, not by where the main gun points.
    fn arc_center(&self, hull_yaw: f32, turret_yaw: f32) -> f32 {
        match self.mount {
            SecondaryMount::RearTurret if !self.weapon_stem.contains("turret") => hull_yaw + PI,
            SecondaryMount::Pintle => hull_yaw,
            mount => mount.arc_center(hull_yaw, turret_yaw),
        }
    }

    /// Whether a target at world yaw `yaw` lies inside the arc.
    pub fn in_arc(&self, hull_yaw: f32, turret_yaw: f32, yaw: f32) -> bool {
        self.takes_in(self.arc_center(hull_yaw, turret_yaw), yaw)
    }

    /// The same for a gun that hangs on another one (retail `parent_hardpoint`) laid at world
    /// yaw `parent_yaw`. A rear gun faces back from it.
    pub(crate) fn in_arc_on(&self, parent_yaw: f32, yaw: f32) -> bool {
        let back = if self.mount == SecondaryMount::RearTurret { PI } else { 0.0 };
        self.takes_in(parent_yaw + back, yaw)
    }

    fn takes_in(&self, center: f32, yaw: f32) -> bool {
        let (left, right) = self.arc_rad();
        let off = wrap_angle(yaw - center);
        off >= -left - 1e-4 && off <= right + 1e-4
    }
}
