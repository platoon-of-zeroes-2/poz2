//! Pathfinder radio beacons: the cap per player, camouflage and scuttling.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use serde::{Deserialize, Serialize};
use crate::{SIM_DT, SimWorld};

// ---------------------------------------------------------------------------------------
// BUG-259 / BUG-264: Pathfinder radio beacons
// ---------------------------------------------------------------------------------------

/// Retail `abilities/aef/.../pathfinder_plant_beacon` `requirements/required_not` on
/// `required_structure airborne_beacon_mp`, `count 3`: an army holds at most three beacons
/// (building or working) at once.
pub const MAX_BEACONS_PER_PLAYER: usize = 3;
/// The refusal a fourth beacon order shows.
pub const BEACON_LIMIT_MESSAGE: &str = "Beacon limit reached (3/3)";
/// Seconds between a scuttle order and the beacon's removal; a cancel inside the window
/// keeps it. Retail `airborne_beacon_mp` carries `ui_can_scuttle` and a 5 s
/// `combat_reset`; the scuttle countdown runs that long.
pub const BEACON_SCUTTLE_SECS: f32 = 5.0;

/// Milestone 68 saved state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M68State {
    /// Beacon id -> seconds left until a scuttle order removes it.
    #[serde(default)]
    pub beacon_scuttles: std::collections::BTreeMap<u32, f32>,
    /// The last beacon order refused at the cap: (player, tick).
    #[serde(default)]
    pub last_beacon_refusal: Option<(crate::PlayerId, u64)>,
}

impl SimWorld {
    /// Beacons `player_id` holds, building or working.
    pub fn beacon_count(&self, player_id: crate::PlayerId) -> usize {
        self.radio_beacons
            .iter()
            .filter(|b| b.owner == player_id && b.hp > 0.0)
            .count()
    }

    /// Whether `player_id` is at [`MAX_BEACONS_PER_PLAYER`].
    pub fn beacon_limit_reached(&self, player_id: crate::PlayerId) -> bool {
        self.beacon_count(player_id) >= MAX_BEACONS_PER_PLAYER
    }

    /// Refuse a beacon order at the cap: a ticker over the squad and the saved refusal.
    /// Returns true when it refused.
    pub(crate) fn refuse_beacon_at_cap(
        &mut self,
        player_id: crate::PlayerId,
        squad_id: crate::SquadId,
    ) -> bool {
        if !self.beacon_limit_reached(player_id) {
            return false;
        }
        let pos = self.squads.get(&squad_id).map(|s| (s.x, s.z));
        if let Some((x, z)) = pos {
            self.push_ticker(x, z, BEACON_LIMIT_MESSAGE, crate::TickerKind::Critical);
        }
        self.m68.last_beacon_refusal = Some((player_id, self.tick));
        true
    }

    /// Start the scuttle countdown of `player_id`'s beacon `beacon_id`.
    pub(crate) fn scuttle_beacon(&mut self, player_id: crate::PlayerId, beacon_id: u32) {
        let owned = self
            .radio_beacons
            .iter()
            .any(|b| b.id == beacon_id && b.owner == player_id && b.hp > 0.0);
        if owned {
            self.m68
                .beacon_scuttles
                .entry(beacon_id)
                .or_insert(BEACON_SCUTTLE_SECS);
        }
    }

    /// Cancel a running scuttle countdown of `player_id`'s beacon `beacon_id`.
    pub(crate) fn cancel_scuttle_beacon(&mut self, player_id: crate::PlayerId, beacon_id: u32) {
        let owned = self
            .radio_beacons
            .iter()
            .any(|b| b.id == beacon_id && b.owner == player_id);
        if owned {
            self.m68.beacon_scuttles.remove(&beacon_id);
        }
    }

    /// Seconds left on beacon `beacon_id`'s scuttle countdown, if one runs.
    pub fn beacon_scuttle_remaining(&self, beacon_id: u32) -> Option<f32> {
        self.m68.beacon_scuttles.get(&beacon_id).copied()
    }

    /// Run the scuttle countdowns; a finished one removes its beacon and frees the slot.
    pub(crate) fn step_beacon_scuttles(&mut self) {
        if self.m68.beacon_scuttles.is_empty() {
            return;
        }
        let live: std::collections::BTreeSet<u32> = self
            .radio_beacons
            .iter()
            .filter(|b| b.hp > 0.0)
            .map(|b| b.id)
            .collect();
        self.m68.beacon_scuttles.retain(|id, _| live.contains(id));
        let mut done = Vec::new();
        for (&id, left) in self.m68.beacon_scuttles.iter_mut() {
            *left -= SIM_DT;
            if *left <= 1e-4 {
                done.push(id);
            }
        }
        for id in done {
            self.m68.beacon_scuttles.remove(&id);
            if let Some(pos) = self.radio_beacons.iter().position(|b| b.id == id) {
                let b = self.radio_beacons.remove(pos);
                self.push_ticker(
                    b.x,
                    b.z,
                    "RADIO BEACON SCUTTLED",
                    crate::TickerKind::Critical,
                );
            }
        }
    }

    /// Whether an enemy of beacon `b`'s team uncovers it: a soldier within the retail
    /// detection radius (15 m) or a working mine sweeper within its sweep radius (the
    /// beacon's camouflage is `tp_mine`).
    pub(crate) fn beacon_revealed_by_enemy(
        &self,
        b: &crate::retail_mechanics::RadioBeacon,
    ) -> bool {
        let r2 = crate::retail_mechanics::RADIO_BEACON_DETECTION_RADIUS_M.powi(2);
        let sweep =
            crate::MINE_SWEEP_RADIUS.max(crate::retail_mechanics::RADIO_BEACON_DETECTION_RADIUS_M);
        self.squads.values().any(|s| {
            s.team != b.team && s.models > 0 && s.boarded_in.is_none() && {
                let d2 = crate::dist_sq(s.x, s.z, b.x, b.z);
                d2 <= r2 || (s.has_minesweeper && d2 <= sweep * sweep)
            }
        })
    }

    /// BUG-264: whether beacon `beacon_id` is camouflaged (hidden from enemies) now. Retail
    /// `airborne_beacon_mp` `camouflage_ext` (`tp_mine`, detection radius 15 m): hidden until
    /// an enemy or a mine sweeper comes that close.
    pub fn is_beacon_camouflaged(&self, beacon_id: u32) -> bool {
        self.radio_beacons
            .iter()
            .find(|b| b.id == beacon_id)
            .is_some_and(|b| b.hp > 0.0 && !b.revealed && !self.beacon_revealed_by_enemy(b))
    }

    /// Whether beacon `beacon_id` shows for `team`: always for its own team, for enemies
    /// only while it is uncovered ([`Self::is_beacon_camouflaged`]).
    pub fn is_beacon_visible_to_team(&self, beacon_id: u32, team: crate::TeamId) -> bool {
        self.radio_beacons
            .iter()
            .find(|b| b.id == beacon_id)
            .is_some_and(|b| {
                b.hp > 0.0 && (b.team == team || !self.is_beacon_camouflaged(beacon_id))
            })
    }
}
