//! The global numbers of a match, read from the installed game's `attrib/tuning/tuning.rgd`.
//!
//! The simulation used to type these. They are now fields of [`crate::ArmyStatsDb::tuning`]:
//!
//! * `combat/point_blank_range`: from this near, cover is worth nothing to a weapon whose
//!   `weapon_bag/behaviour/point_blank` says so;
//! * `combat/attacker_fow_area_reveal_radius`: the ground seen round an emplacement whose shell
//!   drew blood;
//! * `reward/deal_damage_xp_multiplier`, `reward/take_damage_xp_multiplier`,
//!   `reward/resource_multiplier/{manpower,fuel}`: what fighting teaches a squad;
//! * `command_point_system/command_point_cost_table/command_point_NN`: the experience each
//!   command point costs;
//! * `building_info/build_decrease`: how much less each further builder works.
//!
//! Without the game a match keeps [`MatchTuning::default`], the last copy anyone read;
//! `live_the_tuning_file_is_read` holds that copy to the archive.

use poz2_rgd::{RgdTable, RgdValue};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};

/// The file, as the archive names it.
pub const TUNING_PATH: &str = "attrib/tuning/tuning.rgd";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchTuning {
    pub point_blank_range_m: f32,
    pub attacker_reveal_radius_m: f32,
    /// Share of the experience value of the health it removes that a squad earns.
    pub deal_damage_xp: f32,
    /// Share of the experience value of the health it loses that a squad earns.
    pub take_damage_xp: f32,
    /// Experience a unit is worth per manpower of its cost, and per fuel.
    pub xp_per_manpower: f32,
    pub xp_per_fuel: f32,
    pub build_decrease: f32,
    /// Command experience for the first, second, third ... command point. A player past the
    /// last row pays the last row's price.
    pub command_point_costs: Vec<f32>,
}

impl Default for MatchTuning {
    fn default() -> Self {
        Self {
            point_blank_range_m: 10.0,      // data-driven-ok: offline copy, live_the_tuning_file_is_read
            attacker_reveal_radius_m: 5.0,  // data-driven-ok: offline copy, live_the_tuning_file_is_read
            deal_damage_xp: 1.5,            // data-driven-ok: offline copy, live_the_tuning_file_is_read
            take_damage_xp: 0.5,            // data-driven-ok: offline copy, live_the_tuning_file_is_read
            xp_per_manpower: 1.0,           // data-driven-ok: offline copy, live_the_tuning_file_is_read
            xp_per_fuel: 5.0,               // data-driven-ok: offline copy, live_the_tuning_file_is_read
            build_decrease: 0.025,          // data-driven-ok: offline copy, live_the_tuning_file_is_read
            command_point_costs: vec![1032.0], // data-driven-ok: offline copy, live_the_tuning_file_is_read
        }
    }
}

impl MatchTuning {
    /// What the installed game says; a value it does not author keeps the offline copy.
    pub fn load(vfs: &Vfs) -> Self {
        crate::stats::read_rgd(vfs, TUNING_PATH)
            .map_or_else(Self::default, |file| Self::read(&file.root))
    }

    fn read(root: &RgdTable) -> Self {
        let mut t = Self::default();
        let set = |dst: &mut f32, path: &[&str]| {
            if let Some(v) = root.get_path(path).and_then(RgdValue::as_f32) {
                *dst = v;
            }
        };
        set(&mut t.point_blank_range_m, &["combat", "point_blank_range"]);
        set(&mut t.attacker_reveal_radius_m, &["combat", "attacker_fow_area_reveal_radius"]);
        set(&mut t.deal_damage_xp, &["reward", "deal_damage_xp_multiplier"]);
        set(&mut t.take_damage_xp, &["reward", "take_damage_xp_multiplier"]);
        set(&mut t.xp_per_manpower, &["reward", "resource_multiplier", "manpower"]);
        set(&mut t.xp_per_fuel, &["reward", "resource_multiplier", "fuel"]);
        set(&mut t.build_decrease, &["building_info", "build_decrease"]);
        let row = |n: usize| {
            let key = format!("command_point_{n:02}");
            root.get_path(&["command_point_system", "command_point_cost_table", &key])
                .and_then(RgdValue::as_f32)
        };
        let costs: Vec<f32> = (1..).map_while(row).filter(|c| *c > 0.0).collect();
        if !costs.is_empty() {
            t.command_point_costs = costs;
        }
        t
    }

    /// Command experience the next point costs a player who has earned `earned` so far.
    pub fn command_point_cost(&self, earned: u32) -> f32 {
        let costs = &self.command_point_costs;
        costs
            .get(earned as usize)
            .or(costs.last())
            .copied()
            .unwrap_or(f32::INFINITY)
    }

    /// Experience a unit of this cost is worth. Munitions count nothing.
    pub fn xp_value(&self, manpower: f32, fuel: f32) -> f32 {
        manpower * self.xp_per_manpower + fuel * self.xp_per_fuel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_past_the_table_pays_its_last_row() {
        let t = MatchTuning {
            command_point_costs: vec![10.0, 20.0],
            ..MatchTuning::default()
        };
        assert_eq!(t.command_point_cost(0), 10.0);
        assert_eq!(t.command_point_cost(1), 20.0);
        assert_eq!(t.command_point_cost(9), 20.0);
    }

    /// Every number is found under its retail name, and the offline copy is still the game's.
    #[test]
    fn live_the_tuning_file_is_read() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            return;
        };
        let vfs = Vfs::mount(&dir, "english").expect("mount the installed game");
        let live = MatchTuning::load(&vfs);
        let offline = MatchTuning::default();
        for n in 0..live.command_point_costs.len() as u32 {
            assert_eq!(live.command_point_cost(n), offline.command_point_cost(n), "point {n}");
        }
        assert!(live.command_point_costs.len() > 1, "the whole table is read");
        let flat = MatchTuning {
            command_point_costs: offline.command_point_costs.clone(),
            ..live
        };
        assert_eq!(flat, offline);
        assert_eq!(crate::ArmyStatsDb::load_from_vfs(&vfs).tuning.command_point_costs.len(), 32);
    }
}
