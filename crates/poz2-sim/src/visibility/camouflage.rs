//! Camouflaged units: how near they are detected and what breaks it.
//!
//! * **Camouflage detection (BUG-063).** `sight_ext/detect_camouflage/tp_global` is 10 m
//!   for infantry, snipers, team weapons and tanks, 25 m for scout vehicles, 15 m for the
//!   Bofors and Flak emplacements and 3 m for HQs and base buildings (the sim used 12 m,
//!   18 m for scouts, snipers and minesweepers, and 12 m at the HQ). The Kübelwagen's is 25
//!   m, 45 m in Detection Mode. Each camouflaged unit's own `camouflage_ext`
//!   `detection_radius` (sniper 1, commando 5, Kübelwagen 10, Luchs 15) shows it to any
//!   enemy that close.
//! * **Camouflage revert (BUG-064).** `camouflage_ext` `revert_time` after firing: snipers
//!   6 s, commandos 10 s, recon sniper 3 s, Kübelwagen 5 s, Luchs 15 s (the sim used 4 s and
//!   10 s), ×`revert_multiplier` 2 per new break within `combat_reset_time` 10 s, up to
//!   `revert_max` (20 / 30 / 3 / 10 / 45 s).
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{SIM_TICK_HZ, SimWorld, Squad, SquadId, SquadRole};

// ---- 2. camouflage detection and revert ---------------------------------------------------

/// Retail `sight_ext/detect_camouflage/tp_global` of infantry, snipers, team weapons and
/// tanks alike (m). The sim used 12 m, and 18 m for snipers and minesweepers; retail
/// `detect_specific_camouflage_radius` on minesweepers (+25) is for mines only.
pub const DEFAULT_CAMO_DETECTION_M: f32 = 10.0;
/// ... of the scout vehicles (m): WC51 and WC51 .50 cal, M20, Universal Carrier, M3A1,
/// Sd.Kfz. 221 and 222, Sd.Kfz. 251/20, Kübelwagen and Luchs. The sim used 18 m.
pub const SCOUT_CAMO_DETECTION_M: f32 = 25.0;
/// ... of every army's HQ and base buildings (m). The sim used 12 m.
pub const BASE_CAMO_DETECTION_M: f32 = 3.0;

/// Squads whose first loadout entity detects camouflage farther than
/// [`DEFAULT_CAMO_DETECTION_M`], by `sbps` stem (live `sight_ext`).
pub const RETAIL_CAMO_DETECTION_BY_SBPS: &[(&str, f32)] = &[
    ("dodge_wc51_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("dodge_wc51_50cal_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("m20_utility_car_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("universal_carrier_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("universal_carrier_resupply", SCOUT_CAMO_DETECTION_M),
    ("m3a1_scout_car_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("scout_car_sdkfz221_mp", SCOUT_CAMO_DETECTION_M),
    ("scoutcar_sdkfz222_mp", SCOUT_CAMO_DETECTION_M),
    (
        "sdkfz_251_20_ir_searchlight_halftrack_squad_mp",
        SCOUT_CAMO_DETECTION_M,
    ),
    ("kubelwagen_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("panzer_ii_luchs_squad_mp", SCOUT_CAMO_DETECTION_M),
    ("panzer_ii_luchs_squad_dummy_mp", SCOUT_CAMO_DETECTION_M),
    ("brit_bofors_40mm_autocannon_squad_mp", 15.0),
    ("brit_bofors_40mm_autocannon_squad_commander_mp", 15.0),
    ("flak_emplacement", 15.0),
    ("flak_emplacement_base", 15.0),
];

/// Range at which `seer` sees camouflaged enemies (m): its retail `tp_global` radius, or
/// the Kübelwagen Detection Mode reach when that is on. A hand-built scout vehicle with no
/// retail squad counts as a scout.
pub fn squad_camo_detection_radius(seer: &Squad) -> f32 {
    let base = RETAIL_CAMO_DETECTION_BY_SBPS
        .iter()
        .find(|(s, _)| *s == seer.retail_squad)
        .map(|&(_, r)| r)
        .unwrap_or(
            if seer.retail_squad.is_empty() && seer.role == SquadRole::ScoutVehicle {
                SCOUT_CAMO_DETECTION_M
            } else {
                DEFAULT_CAMO_DETECTION_M
            },
        );
    // Milestone 63 (BUG-214): a rank's retail `detect_global_camouflage_radius` addition
    // (M20 Utility Car Vet 3: +10 m).
    let (mult, add) = if seer.vet_level > 0 || seer.upgrade_mods.is_some() {
        let m = seer.vet_mods();
        (m.detect_camo_mult, m.detect_camo_add)
    } else {
        (1.0, 0.0)
    };
    seer.camo_detection_radius().map_or(base, |r| r.max(base)) * mult + add
}

/// Retail `camouflage_ext` of a camouflaged unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CamoProfile {
    /// `revert_time`: seconds before a unit whose camouflage broke may hide again.
    pub revert_secs: f32,
    /// `revert_multiplier`: each new break within `combat_reset_time` multiplies it...
    pub revert_multiplier: f32,
    /// ...up to `revert_max` (s).
    pub revert_max_secs: f32,
    /// `combat_reset_time` (s).
    pub combat_reset_secs: f32,
    /// `detection_radius`: enemies this close see through the camouflage whatever their
    /// own detection radius (m).
    pub detection_radius: f32,
}

const fn camo(
    revert_secs: f32,
    revert_max_secs: f32,
    combat_reset_secs: f32,
    detection_radius: f32,
) -> CamoProfile {
    CamoProfile {
        revert_secs,
        revert_multiplier: 2.0,
        revert_max_secs,
        combat_reset_secs,
        detection_radius,
    }
}

/// Soviet, Wehrmacht and British snipers (`sniper_mp`, `sniper_soldier_mp`,
/// `sniper_british_mp`). The sim held every sniper and commando out of camouflage 4 s.
pub const SNIPER_CAMO: CamoProfile = camo(6.0, 20.0, 10.0, 1.0);
/// Commandos (`commando_mp`).
pub const COMMANDO_CAMO: CamoProfile = camo(10.0, 20.0, 10.0, 5.0);
/// PIAT Commandos (`commando_piat_mp`).
pub const COMMANDO_PIAT_CAMO: CamoProfile = camo(10.0, 30.0, 10.0, 5.0);
/// Recon sniper (`proxy_sniper_recon_mp`, `sniper_recon_mp`).
pub const RECON_SNIPER_CAMO: CamoProfile = camo(3.0, 3.0, 16.0, 1.0);
/// Kübelwagen (`kubelwagen_type_82_mp`). The sim used 10 s from the Luchs gun's
/// `on_fire_actions`; the Kübelwagen MG34 has none.
pub const KUBELWAGEN_CAMO: CamoProfile = camo(5.0, 10.0, 10.0, 10.0);
/// Luchs (`panzer_ii_luchs_sdkfz_123_mp`); its 2 cm gun's `on_fire_actions` also switch
/// camouflage off 10 s, inside the 15 s revert.
pub const LUCHS_CAMO: CamoProfile = camo(15.0, 45.0, 10.0, 15.0);
/// Pathfinders (`pathfinder_recon_mp`, `pathfinder_ir_mp` `camouflage_ext`, BUG-262):
/// revert 3 s, x2 per break up to 30 s, combat reset 16 s, detection radius 1 m.
pub const PATHFINDER_CAMO: CamoProfile = camo(3.0, 30.0, 16.0, 1.0);
/// Jäger Light Infantry (`jaeger_light_infantry_recon`) and Fallschirmjäger
/// (`fallschirmjager_mp`).
pub const JAEGER_CAMO: CamoProfile = camo(1.5, 25.0, 5.0, 4.0);
/// Stormtroopers (`stormtroopers_mp`) and partisans (`partisan_troops_squad_mp`).
pub const STORMTROOPER_CAMO: CamoProfile = camo(10.0, 20.0, 10.0, 4.0);
/// Partisans with submachine guns or a Panzerschreck (`partisan_troops_smg`, `_antitank`).
pub const PARTISAN_CAMO: CamoProfile = camo(6.0, 20.0, 10.0, 1.0);
/// Goliath (`goliath_mp`), `camouflage_type` `tp_mine`.
pub const GOLIATH_CAMO: CamoProfile = camo(1.5, 10.0, 10.0, 10.0);
/// Longest `combat_reset_time` above: a break older than this escalates nothing.
const CAMO_BREAK_MEMORY_SECS: f32 = 16.0;

/// Camouflage profile by `sbps` stem.
pub const RETAIL_CAMO_BY_SBPS: &[(&str, CamoProfile)] = &[
    ("sniper_squad_mp", SNIPER_CAMO),
    ("sniper_team_mp", SNIPER_CAMO),
    ("sniper_british_squad_mp", SNIPER_CAMO),
    ("jaeger_light_infantry_recon_squad_mp", JAEGER_CAMO),
    ("fallschirmjager_squad_mp", JAEGER_CAMO),
    ("stormtrooper_squad_mp", STORMTROOPER_CAMO),
    ("partisans_squad_mp", STORMTROOPER_CAMO),
    ("partisans_smg_mp", PARTISAN_CAMO),
    ("partisans_panzerschreck_mp", PARTISAN_CAMO),
    (crate::visibility::cover_camouflage::GOLIATH, GOLIATH_CAMO),
    ("commando_squad_mp", COMMANDO_CAMO),
    ("infiltration_commando_squad_mp", COMMANDO_CAMO),
    ("commando_squad_piat_mp", COMMANDO_PIAT_CAMO),
    ("proxy_sniper_squad_mp", RECON_SNIPER_CAMO),
    ("kubelwagen_squad_mp", KUBELWAGEN_CAMO),
    ("panzer_ii_luchs_squad_mp", LUCHS_CAMO),
    ("panzer_ii_luchs_squad_dummy_mp", LUCHS_CAMO),
    (
        "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
        crate::okw_scouting::RAK_CAMO,
    ),
];

/// The camouflage the sim models for `sq` (snipers, commandos, Kübelwagen, Luchs).
pub fn squad_camo_profile(sq: &Squad) -> Option<CamoProfile> {
    if let Some(&(_, p)) = RETAIL_CAMO_BY_SBPS
        .iter()
        .find(|(s, _)| *s == sq.retail_squad)
    {
        return Some(p);
    }
    // BUG-262: Pathfinders ride the USF sniper role but carry their own camouflage.
    if crate::retail_mechanics::is_pathfinder(sq) && sq.role.is_infantry() {
        return Some(PATHFINDER_CAMO);
    }
    if sq.role == SquadRole::Sniper {
        Some(SNIPER_CAMO)
    } else if crate::is_commando_squad(sq) {
        Some(COMMANDO_CAMO)
    } else if sq.role.is_vehicle() && sq.is_kubelwagen() {
        Some(KUBELWAGEN_CAMO)
    } else if sq.role.is_vehicle() && sq.is_luchs() {
        Some(LUCHS_CAMO)
    } else {
        None
    }
}

/// How close `seer` must be to see the camouflaged `target` (m).
pub fn camo_detection_reach(seer: &Squad, target: &Squad) -> f32 {
    let own = squad_camo_profile(target).map_or(0.0, |p| p.detection_radius);
    // Hidden like a mine, not like a soldier: a minesweeper finds it from afar.
    if target.retail_squad == crate::visibility::cover_camouflage::GOLIATH {
        use crate::visibility::cover_camouflage::SWEEPER_MINE_DETECTION_M;
        return if seer.has_minesweeper { own.max(SWEEPER_MINE_DETECTION_M) } else { own };
    }
    squad_camo_detection_radius(seer).max(own)
}

impl SimWorld {
    /// Ticks the camouflaged squad `id` stays revealed after firing: its retail
    /// `revert_time`, multiplied by `revert_multiplier` for each break within
    /// `combat_reset_time` of the last one, up to `revert_max`. Firing again while already
    /// revealed restarts the current revert without escalating. `None` for squads with no
    /// modelled camouflage.
    pub(crate) fn m50_camo_break_ticks(&mut self, id: SquadId) -> Option<u32> {
        let sq = self.squads.get(&id)?;
        let p = squad_camo_profile(sq)?;
        let hidden = sq.stealthed;
        let tick = self.tick;
        let reset = (p.combat_reset_secs * SIM_TICK_HZ as f32).round() as u64;
        let secs = match self.m50.camo_breaks.get(&id) {
            Some(&(t, s)) if tick.saturating_sub(t) <= reset => {
                if hidden {
                    (s * p.revert_multiplier).min(p.revert_max_secs)
                } else {
                    s
                }
            }
            _ => p.revert_secs,
        };
        self.m50.camo_breaks.insert(id, (tick, secs));
        Some((secs * SIM_TICK_HZ as f32).round() as u32)
    }

    pub(crate) fn m50_step_camo_breaks(&mut self) {
        if self.m50.camo_breaks.is_empty() {
            return;
        }
        let tick = self.tick;
        let memory = (CAMO_BREAK_MEMORY_SECS * SIM_TICK_HZ as f32).round() as u64;
        let squads = &self.squads;
        self.m50
            .camo_breaks
            .retain(|id, (t, _)| squads.contains_key(id) && tick.saturating_sub(*t) <= memory);
    }
}

// ---------------------------------------------------------------------------------------
// BUG-262: Pathfinder camouflage
// ---------------------------------------------------------------------------------------

/// Retail `pathfinder_in_cover_stationary_camouflage_mp`: no combat for this long (s).
pub const PATHFINDER_CAMO_OUT_OF_COMBAT_SECS: f32 = 4.0;

/// Whether `sq` is a Pathfinder squad on foot (the retail always-on cover camouflage).
pub fn pathfinder_camo_applies(sq: &Squad) -> bool {
    sq.role.is_infantry() && crate::retail_mechanics::is_pathfinder(sq)
}

/// Retail `pathfinder_in_cover_stationary_camouflage_mp` (and `_improved_mp`): camouflaged
/// while in light or heavy cover (`tp_light`, `tp_heavy`; a garrisoned building is not
/// among them), standing still and out of combat for 4 s. Enemies within the seer's
/// camouflage detection radius (10 m, `tp_global`) still see them.
pub fn pathfinder_camouflaged_now(sq: &Squad, tick: u64) -> bool {
    let stationary = sq.cur_speed < 0.25 && sq.target_pos.is_none();
    let in_cover = sq.garrisoned_in.is_none()
        && matches!(
            sq.cover,
            crate::CoverLevel::Light | crate::CoverLevel::Heavy
        );
    let quiet = (PATHFINDER_CAMO_OUT_OF_COMBAT_SECS * crate::SIM_TICK_HZ as f32) as u64;
    let out_of_combat = sq
        .last_combat_tick
        .is_none_or(|t| tick.saturating_sub(t) >= quiet);
    stationary && in_cover && out_of_combat
}
