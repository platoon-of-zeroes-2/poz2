//! Tank wrecks as heavy cover, salvage and scrap.
//!
//! *  **Wrecks.** `wrecked_m4a3_sherman` (and every other `wrecked_*` hull):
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
//! - BUG-123: map vehicle wrecks are listed for the renderer
//!   ([`crate::SimWorld::map_vehicle_props`]) and give retail-sized heavy cover.
//! * **Wrecks and mortars (BUG-475).** An indirect-fire shell (mortars, howitzers, rocket
//!   artillery, off-map shells) deals [`WRECK_INDIRECT_DAMAGE_MULT`] of its blast to a
//!   hull: a Sherman hull (270 hit points, armour 67) takes dozens of mortar shells, not two.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use poz2_map::portable_math::PortableMath;
use serde::{Deserialize, Serialize};
use crate::{*, SimWorld};
use crate::protocol::RETAIL_UNIT_IDENTITIES;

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
/// `pioneer_volks_salvage` `modify_resources/fuel`: the same 5 from every hull, light or
/// heavy, burnt out or not, and from a team weapon nobody crews.
pub const OKW_SALVAGE_FUEL: f32 = 5.0;
/// `pioneer_volks_through_salvage`: munitions besides, again whatever is taken apart.
pub const THOROUGH_SALVAGE_MUNITIONS: f32 = 15.0;
/// `salvage_from_wreck_action/salvage_rate` of `engineer_salvage_wreck` and
/// `sapper_salvage_wreck`.
pub const SALVAGE_RATE: f32 = 1.0;
/// `german_salvage_ability_mp` `salvage_rate`.
pub const SALVAGE_RATE_WEHRMACHT: f32 = 2.0;
/// Shortest salvage (s): several hulls carry a placeholder `time_seconds` of 1 or 2; the
/// sim takes the OKW delay as the floor.
pub const SALVAGE_MIN_SECS: f32 = OKW_SALVAGE_SECS;
/// `cost_ext/time_cost/time_seconds` of the team weapons, before the salvage rate.
pub const WEAPON_SALVAGE_SECS: f32 = 18.0;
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

// ---------------------------------------------------------------------------------------
// Geometry helpers
// ---------------------------------------------------------------------------------------

/// `(along, across)` of `(px, pz)` in a box at `(cx, cz)` whose long axis runs along
/// `(sin yaw, cos yaw)`.
pub(crate) fn hull_local(cx: f32, cz: f32, yaw: f32, px: f32, pz: f32) -> (f32, f32) {
    let (dx, dz) = (px - cx, pz - cz);
    let (s, c) = yaw.psin_cos();
    (dx * s + dz * c, dx * c - dz * s)
}

pub(crate) fn box_distance(a: f32, c: f32, half_len: f32, half_width: f32) -> f32 {
    let da = (a.abs() - half_len).max(0.0);
    let dc = (c.abs() - half_width).max(0.0);
    (da * da + dc * dc).sqrt()
}

/// Whether the segment `p0 -> p1` (box-local) crosses the box (slab test).
pub(crate) fn segment_hits_box(
    p0: (f32, f32),
    p1: (f32, f32),
    half_len: f32,
    half_width: f32,
) -> bool {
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

/// A destroyed vehicle's hull as the player reads it ([`SimWorld::wreck_card`]).
#[derive(Debug, Clone, PartialEq)]
pub struct WreckCard {
    /// The [`TankWreck::id`].
    pub id: u32,
    /// The army that fielded the vehicle.
    pub faction: Faction,
    pub role: SquadRole,
    /// Name of the vehicle it was, never empty for a hull with a model.
    pub name: String,
    /// Retail squad stem of the vehicle, for its icon; empty in very old saves.
    pub retail_squad: String,
    /// Health left before a heavy blast breaks the hull.
    pub hp: f32,
    /// Health of a whole hull: more than zero.
    pub max_hp: f32,
}

impl SimWorld {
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

    /// What a click on wreck `wreck_id` shows; `None` once the hull is gone. The renderer
    /// draws it from here, so a hull no blast has touched yet reads full health too.
    pub fn wreck_card(&self, wreck_id: u32) -> Option<WreckCard> {
        let w = self.wrecks.iter().find(|w| w.id == wreck_id)?;
        let (hp, max_hp) = self.wreck_hp(wreck_id)?;
        let name = if w.display_name.trim().is_empty() {
            w.retail_squad.trim_end_matches("_mp").replace('_', " ")
        } else {
            w.display_name.clone()
        };
        Some(WreckCard {
            id: w.id,
            faction: w.faction,
            role: w.role,
            name,
            retail_squad: w.retail_squad.clone(),
            hp,
            max_hp,
        })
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

    /// Whether `squad_id` can take apart team weapons nobody crews as well as wrecks: the
    /// abilities whose target is any `salvageable_object`, not only a `wrecked_vehicle`
    /// (OKW `pioneer_volks_salvage`, British `sapper_salvage_wreck`).
    pub fn can_salvage_weapons(&self, squad_id: SquadId) -> bool {
        self.can_salvage_wrecks(squad_id)
            && self
                .squads
                .get(&squad_id)
                .is_some_and(|s| is_okw_salvager(s) || s.origin_faction == Faction::British)
    }

    /// What `squad_id` may salvage nearest to `(x, z)`, within `reach` metres: a wreck, or a
    /// team weapon without a crew. The id is what [`crate::SimCommand::SalvageWreck`] takes
    /// (wrecks and dropped weapons number from one counter), with the spot it lies on.
    pub fn salvage_near(&self, squad_id: SquadId, x: f32, z: f32, reach: f32) -> Option<(u32, f32, f32)> {
        if !self.can_salvage_wrecks(squad_id) {
            return None;
        }
        let guns = self.can_salvage_weapons(squad_id).then_some(&self.dropped_weapons);
        self.wrecks
            .iter()
            .map(|w| (w.id, w.x, w.z))
            .chain(guns.into_iter().flatten().map(|d| (d.id, d.x, d.z)))
            .map(|t| (dist_sq(t.1, t.2, x, z), t))
            .filter(|t| t.0 <= reach * reach)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|t| t.1)
    }

    /// Where the wreck or uncrewed weapon `id` lies, and how far `(x, z)` is from its edge.
    pub fn salvage_site(&self, id: u32, x: f32, z: f32) -> Option<(f32, f32, f32)> {
        if let Some(w) = self.wrecks.iter().find(|w| w.id == id) {
            let (a, c) = hull_local(w.x, w.z, w.yaw, x, z);
            let (half_len, half_width) = crate::vehicles::tank_hulls::wreck_hull_half_extents(w);
            return Some((w.x, w.z, box_distance(a, c, half_len, half_width)));
        }
        let d = self.dropped_weapons.iter().find(|d| d.id == id)?;
        Some((d.x, d.z, dist_sq(d.x, d.z, x, z).sqrt()))
    }

    pub(crate) fn order_salvage_wreck(&mut self, player_id: PlayerId, squad_id: SquadId, wreck_id: u32) {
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
        let Some((wx, wz, _)) = self.salvage_site(wreck_id, sq.x, sq.z) else {
            return;
        };
        let wreck = self.wrecks.iter().find(|w| w.id == wreck_id);
        if wreck.is_none() && !self.can_salvage_weapons(squad_id) {
            return;
        }
        // A gun, mortar or machine gun costs neither fuel nor munitions (`cost_ext`), so the
        // Sappers, paid the thing's price, only deny it to the enemy.
        let profile = wreck.map(|w| wreck_profile(&w.retail_squad, &w.display_name));
        let (cost_fuel, cost_mun, take_secs) =
            profile.map_or((0.0, 0.0, WEAPON_SALVAGE_SECS), |p| (p.fuel, p.munitions, p.time_secs));
        let faction = self.players.get(player_id as usize).map(|p| p.faction);
        let (total_secs, fuel, munitions, range_m) = if is_okw_salvager(sq) {
            // "Thorough Salvage" finds munitions too: `pioneer_volks_through_salvage` (M72).
            let thorough = self
                .player_retail_upgrades(player_id)
                .contains("through_salvage");
            (
                OKW_SALVAGE_SECS,
                OKW_SALVAGE_FUEL,
                if thorough { THOROUGH_SALVAGE_MUNITIONS } else { 0.0 },
                OKW_SALVAGE_RANGE_M,
            )
        } else {
            let rate = if faction == Some(Faction::Wehrmacht) {
                SALVAGE_RATE_WEHRMACHT
            } else {
                SALVAGE_RATE
            };
            (
                (take_secs / rate).max(SALVAGE_MIN_SECS),
                cost_fuel,
                cost_mun,
                SALVAGE_RANGE_M,
            )
        };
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
            let (hl, hw) = crate::vehicles::tank_hulls::wreck_hull_half_extents(w);
            let reach = hl.phypot(hw) + WRECK_COVER_RIM_M;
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
            let (hl, hw) = crate::vehicles::tank_hulls::wreck_hull_half_extents(w);
            box_distance(a, c, hl, hw) <= WRECK_COVER_RIM_M
        })
    }

    /// Crush class of a live vehicle against props and hulls: its retail class. A tank the game
    /// does not have is at least medium when it crushes infantry.
    pub fn vehicle_crush_class(sq: &Squad) -> CrushTier {
        let tier = retail_vehicle_crush_tier(&sq.retail_squad, &sq.display_name);
        let guessed = crate::vehicles::vehicle_crush_table::retail_vehicle_crush(&sq.retail_squad).is_none();
        if guessed && sq.can_crush_infantry() && tier < CrushTier::Medium {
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
    /// [`crate::vehicles::vehicle_wrecks::WRECK_INDIRECT_DAMAGE_MULT`] of the rest (BUG-475, M84).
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
        let damage = crate::vehicles::vehicle_wrecks::wreck_blast_damage(damage, indirect);
        let mut broken = Vec::new();
        for w in &self.wrecks {
            let (a, c) = hull_local(w.x, w.z, w.yaw, x, z);
            let (hl, hw) = crate::vehicles::tank_hulls::wreck_hull_half_extents(w);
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

    pub(crate) fn remove_wreck(&mut self, id: u32, label: &str) {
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

    pub(crate) fn step_salvage(&mut self) {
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
            // Gone: broken up, crushed, or somebody crewed the gun again.
            let Some((wx, wz, gap)) = self.salvage_site(job.wreck_id, sq.x, sq.z) else {
                self.m44.salvage_jobs.remove(&sid);
                continue;
            };
            let in_reach = gap
                <= if job.range_m > 0.0 {
                    job.range_m
                } else {
                    SALVAGE_RANGE_M
                };
            if !in_reach {
                // Still walking there; a squad that stopped short walks again.
                if sq.target_pos.is_none() && sq.waypoints.is_empty() {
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
                    crate::combat::situational_modifiers::Work::Trap
                } else {
                    crate::combat::situational_modifiers::Work::Salvage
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
            self.dropped_weapons.retain(|d| d.id != wid);
        }
    }
}

impl SimWorld {
    // ---- BUG-123 -----------------------------------------------------------------------

    /// Every vehicle wreck and parked vehicle the map places that still stands
    /// (General Mud: seven Panzer IV and two Sherman wrecks, seven Soviet trucks), with its
    /// retail model, footprint and hit points.
    pub fn map_vehicle_props(&self) -> Vec<poz2_map::MapVehicleProp> {
        self.map
            .map_vehicle_props()
            .into_iter()
            .filter(|p| !self.destroyed_props.contains(&p.entity_id))
            .collect()
    }
}

// ---------------------------------------------------------------------------------------
// BUG-475: wrecks shrug off indirect fire
// ---------------------------------------------------------------------------------------

/// Share of an indirect-fire blast a wreck's hull takes (sim reading of retail's armour 67
/// against mortar and artillery HE, whose penetration is a fraction of it).
pub const WRECK_INDIRECT_DAMAGE_MULT: f32 = 0.1;

/// BUG-475: the damage a hull takes from a blast of `damage`, `indirect` for mortars and
/// artillery.
pub fn wreck_blast_damage(damage: f32, indirect: bool) -> f32 {
    if indirect {
        damage * WRECK_INDIRECT_DAMAGE_MULT
    } else {
        damage
    }
}
