//! Where the map lets units arrive.
//!
//! * arrival sites: `map_entry_point` entities in `MPScenarios.sga` `.sgb` files. Measured
//!   on the four test maps (see `match_rules_and_snapshot_tests`): Minsk Pocket and Red Ball Express put
//!   theirs on the playable border (0.0 to 2.0 m inside it); City 17 puts all eleven 23 to
//!   35 m inside the border, 17 to 30 m closer to each HQ than the nearest border point;
//!   Langres's eastern pair stands 40 m inside, 32 m closer to that HQ. Retail spawns
//!   `spawn_at_map_entry_point` call-ins on these markers, so the sim uses the nearest
//!   marker of the player's side whenever it is closer to the HQ than the border.
//!
//! Retail numbers come from `AttribArchive.sga`, patch 4.0.24336.0.

use crate::{dist_sq, PlayerId, SimWorld, TeamId};

// ---------------------------------------------------------------------------------------
// 5. Retail map_entry_point arrival sites
// ---------------------------------------------------------------------------------------

impl SimWorld {
    /// The scenario's authored `map_entry_point`s on `team`'s side: markers whose nearest
    /// starting position belongs to that team.
    pub fn team_map_entry_points(&self, team: TeamId) -> Vec<poz2_map::AuthoredEntryPoint> {
        let starts = self.map.starting_positions();
        let groups = self.map.team_starting_positions();
        let Some(group) = groups.get(team as usize) else {
            return Vec::new();
        };
        self.map
            .authored_entry_points()
            .into_iter()
            .filter(|e| {
                starts.get(e.nearest_start_idx).is_some_and(|&(sx, sz)| {
                    group
                        .iter()
                        .any(|&(gx, gz)| (gx - sx).abs() < 0.5 && (gz - sz).abs() < 0.5)
                })
            })
            .collect()
    }

    /// The nearest authored `map_entry_point` of `player_id`'s side that is on the playable
    /// map, clear, and connected to the HQ by ground, with its distance to the HQ.
    pub(crate) fn nearest_authored_entry_point(
        &self,
        player_id: PlayerId,
    ) -> Option<((f32, f32), f32)> {
        let p = self.players.get(player_id as usize)?;
        let markers = self.team_map_entry_points(p.team);
        if markers.is_empty() {
            return None;
        }
        let (hx, hz) = (p.hq_x, p.hq_z);
        let reach = self.arrival_reach(player_id);
        let discs = self.vehicle_footprints();
        markers
            .into_iter()
            .filter(|e| e.passable && e.edge_dist >= 0.0)
            .filter(|e| {
                reach.iter().all(|r| r.contains(e.x, e.z))
                    && !self.nav.is_blocked_world(e.x, e.z)
                    && !self.point_on_rubble(e.x, e.z)
                    && !discs.iter().any(|&(dx, dz, r)| {
                        let rr = r + crate::movement_rules::OFFMAP_ENTRY_CLEARANCE_M;
                        dist_sq(e.x, e.z, dx, dz) < rr * rr
                    })
            })
            .map(|e| ((e.x, e.z), dist_sq(e.x, e.z, hx, hz).sqrt()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Whether `(x, z)` is an authored `map_entry_point` (within 0.5 m).
    pub(crate) fn is_authored_entry_point(&self, x: f32, z: f32) -> bool {
        self.map.placed_entities.iter().any(|e| {
            e.ebp_name
                .eq_ignore_ascii_case(poz2_map::MAP_ENTRY_POINT_MARKER)
                && dist_sq(e.pos[0], e.pos[2], x, z) < 0.25
        })
    }
}
