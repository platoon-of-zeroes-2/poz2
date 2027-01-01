//! Camouflaged units: how near they are detected and what breaks it.
//!
//! * **Camouflage detection (BUG-063).** `sight_ext/detect_camouflage/tp_global` is 10 m
//!   for infantry, snipers, team weapons and tanks, 25 m for scout vehicles, 15 m for the
//!   Bofors and Flak emplacements and 3 m for HQs and base buildings (the sim used 12 m,
//!   18 m for scouts, snipers and minesweepers, and 12 m at the HQ). The Kübelwagen's is 25
//!   m, 45 m in Detection Mode. Each camouflaged unit's own `camouflage_ext`
//!   `detection_radius` (sniper 1, commando 5, Luchs 15) shows it to any
//!   enemy that close.
//! * **Camouflage revert (BUG-064).** `camouflage_ext` `revert_time` after firing,
//!   ×`revert_multiplier` per new break within `combat_reset_time`, up to `revert_max`, read
//!   off every squad that hides ([`super::squad_camouflage`]).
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
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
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

/// The Goliath's squad: `camouflage_type` `tp_mine`.
pub const GOLIATH: &str = "goliath_mp";
/// `detect_specific_camouflage_radius` a minesweeper adds against `tp_mine` (m). Men without
/// one find the Goliath within its own `detection_radius`, and eyes made for camouflaged
/// soldiers (`tp_global`) no sooner.
pub const SWEEPER_MINE_DETECTION_M: f32 = 25.0;
/// Longest `combat_reset_time`: a break older than this escalates nothing.
const CAMO_BREAK_MEMORY_SECS: f32 = 16.0;

impl SimWorld {
    /// How close `seer` must be to see the camouflaged `target` (m).
    pub fn camo_detection_reach(&self, seer: &Squad, target: &Squad) -> f32 {
        let own = self.camo_profile(target).map_or(0.0, |p| p.detection_radius);
        // Hidden like a mine, not like a soldier: a minesweeper finds it from afar.
        if target.retail_squad == GOLIATH {
            return if seer.has_minesweeper { own.max(SWEEPER_MINE_DETECTION_M) } else { own };
        }
        self.camo_sense_m(seer).max(own)
    }

    /// Ticks the camouflaged squad `id` stays revealed after firing: its retail
    /// `revert_time`, multiplied by `revert_multiplier` for each break within
    /// `combat_reset_time` of the last one, up to `revert_max`. Firing again while already
    /// revealed restarts the current revert without escalating. `None` for squads nothing
    /// hides now ([`SimWorld::hides`]).
    pub(crate) fn m50_camo_break_ticks(&mut self, id: SquadId) -> Option<u32> {
        let sq = self.squads.get(&id)?;
        let p = self.camo_profile(sq).filter(|_| self.hides(sq))?;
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
