//! How fast each squad takes a point, read from its own blueprint.
//!
//! Retail `sbps` `squad_capture_strategic_point_ext/capture_rate_multiplier` speeds up taking a
//! point, `revert_rate_multiplier` wearing down one the enemy holds. Infantry Sections, Sappers,
//! Partisans, the British officer, Stormtroopers and the Kübelwagen are faster than the rest.
//! `capture_distance` is not used: what it measures is not known (see the ledger).

use poz2_rgd::{RgdTable, RgdValue};
use serde::{Deserialize, Serialize};

/// Below this a squad does not capture on its own: retail writes 0 for most vehicles and next
/// to nothing for two half-tracks. What rides in them captures at its usual pace.
const CAPTURES_AT_ALL: f32 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CaptureRates {
    pub capture: f32,
    pub revert: f32,
}

impl Default for CaptureRates {
    fn default() -> Self {
        Self {
            capture: 1.0,
            revert: 1.0,
        }
    }
}

impl CaptureRates {
    /// The squad's own rates out of its `sbps` table; `None` when it authors no such block.
    pub fn read(sbps: &RgdTable) -> Option<Self> {
        let block = sbps
            .get_path(&["squad_capture_strategic_point_ext"])?
            .as_table()?;
        let num = |key: &str| block.get(key).and_then(RgdValue::as_f32);
        Some(Self {
            capture: num("capture_rate_multiplier")?,
            revert: num("revert_rate_multiplier")?,
        })
    }

    /// The pace against a point the enemy holds (`reverts`) or one that is free or half ours.
    pub fn of(&self, reverts: bool) -> f32 {
        if self.capture < CAPTURES_AT_ALL {
            1.0
        } else if reverts {
            self.revert
        } else {
            self.capture
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abilities::execution_audit_tests::{range_world, spawn};
    use crate::combat::veterancy_and_ballistics_tests::live;
    use crate::*;

    #[test]
    fn a_vehicle_that_takes_no_ground_leaves_the_pace_to_its_riders() {
        let carrier = CaptureRates {
            capture: 0.0,
            revert: 4.0,
        };
        assert_eq!((carrier.of(false), carrier.of(true)), (1.0, 1.0));
    }
    /// Every squad of the installed game has the rates of its own file, and the fast ones take
    /// a point that much sooner than Riflemen do.
    #[test]
    fn live_every_squad_captures_at_its_files_rate() {
        let Some(l) = live() else { return };
        let mut fast = Vec::new();
        for stem in l.db.squad_kits.keys() {
            let Some(bp) = l.db.retail_unit_blueprint(stem) else { continue };
            let want = CaptureRates::read(&l.rgd(&l.sbps[stem]).root);
            assert_eq!(bp.capture_rates, want, "{stem}");
            if bp.role.is_infantry() && want.is_some_and(|r| r.capture > 1.0) {
                fast.push(stem.clone());
            }
        }
        assert!(fast.iter().any(|s| s == "tommy_squad_mp"), "{fast:?}");
        let secs = |stem: &str| {
            let mut w = range_world(&l.db, Faction::British, 77);
            let (px, pz) = w
                .points
                .iter()
                .find(|p| p.owner_team.is_none())
                .map(|p| (p.x, p.z))
                .expect("a neutral point");
            spawn(&mut w, &l, 0, stem, px, pz, 0.0).unwrap_or_else(|| panic!("{stem}"));
            for tick in 0..120 * SIM_TICK_HZ {
                w.step();
                if w.points.iter().any(|p| (p.x, p.z) == (px, pz) && p.owner_team == Some(0)) {
                    return tick as f32 * SIM_DT;
                }
            }
            panic!("{stem} never took the point: {:?}", w.points.iter().find(|p| (p.x, p.z) == (px, pz)));
        };
        let plain = secs("riflemen_squad_mp");
        for stem in &fast {
            let rate = l.db.retail_unit_blueprint(stem).unwrap().capture_rates.unwrap().capture;
            let took = secs(stem);
            println!("{stem}: {took} s, Riflemen {plain} s");
            assert!((took * rate - plain).abs() < 0.5, "{stem}: {took} s at x{rate}, Riflemen {plain} s");
        }
    }
}
