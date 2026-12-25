//! A gun with its trails down packs up before it moves, and vehicles drive round it.
//!
//! * **AT guns (BUG-447).** Every AT gun squad (PaK 40, PaK 43, ZiS-3, 45 mm, M1 57 mm,
//!   6-pounder, 17-pounder, Raketenwerfer) authors
//!   `squad_combat_behaviour_ext/suppression/can_be_suppressed` false. A gun with its trails
//!   even partly down lifts them all the way before the carriage moves
//!   ([`begin_team_weapon_pack_up`], [`at_gun_holds_for_pack_up`]).
//! * **Vehicles and team weapons (BUG-451).** A vehicle's route bends round every stationary
//!   friendly team weapon (and, for a vehicle that cannot crush them, every enemy one) with
//!   the same turning detours it takes round buildings; a deployed gun is never shoved aside
//!   by a vehicle's separation.

use crate::{SIM_DT, SimWorld, Squad, SquadId, SquadRole};

/// BUG-451: footprint radius (m) of a stationary team weapon a vehicle routes round.
pub const TEAM_WEAPON_VEHICLE_DISC_M: f32 = 1.6;

/// BUG-451: a team weapon standing still (set up, or idle with nowhere to go).
pub fn team_weapon_is_stationary(sq: &Squad) -> bool {
    sq.role.is_team_weapon()
        && sq.models > 0
        && sq.target_pos.is_none()
        && sq.waypoints.is_empty()
        && sq.garrisoned_in.is_none()
        && sq.boarded_in.is_none()
        && (sq.setup_progress > 0.0 || sq.cur_speed < 0.1)
}

/// BUG-447: start a team weapon's pack-up before it moves. A gun with its trails (or
/// tripod) even partly down lifts them for the retail teardown time scaled by how far down
/// they are; one already packing up keeps its timer. Always leaves `setup_progress` at 0.
pub fn begin_team_weapon_pack_up(sq: &mut Squad) {
    if !sq.role.is_team_weapon() {
        return;
    }
    if sq.packup_timer_secs <= 0.0 && sq.setup_progress > 0.0 {
        let teardown = crate::combat::team_weapon_crews::team_weapon_teardown_secs(sq);
        let share = if sq.setup_progress >= 0.99 {
            1.0
        } else if sq.role == SquadRole::AtGun {
            sq.setup_progress
        } else {
            // A tripod half down is no worse than a moving crew: only towed guns brace.
            0.0
        };
        if share > 0.0 && teardown > 0.0 {
            sq.packup_timer_secs = (teardown * share).max(SIM_DT);
        }
    }
    sq.setup_progress = 0.0;
}

/// BUG-447: an AT gun with somewhere to go but its trails still (partly) down starts lifting
/// them now and holds this tick. `true` while it must not translate.
pub fn at_gun_holds_for_pack_up(sq: &mut Squad) -> bool {
    if sq.role != SquadRole::AtGun {
        return false;
    }
    let wants_to_move = sq.target_pos.is_some() || !sq.waypoints.is_empty();
    if wants_to_move && sq.setup_progress > 0.0 && sq.packup_timer_secs <= 0.0 {
        begin_team_weapon_pack_up(sq);
    }
    sq.packup_timer_secs > 0.0
}

impl SimWorld {
    /// BUG-451: discs `(x, z, r)` of the stationary team weapons a vehicle of `team` routes
    /// round: friendly ones always, enemy ones unless it is a crusher that runs them over.
    pub(crate) fn m79_team_weapon_discs(
        &self,
        team: crate::TeamId,
        crusher: bool,
    ) -> Vec<(f32, f32, f32)> {
        self.squads
            .values()
            .filter(|s| team_weapon_is_stationary(s) && (s.team == team || !crusher))
            .map(|s| (s.x, s.z, TEAM_WEAPON_VEHICLE_DISC_M))
            .collect()
    }

    /// BUG-451: bend every moving vehicle's route round the stationary team weapons in its
    /// way, with the same turning detours it takes round a building.
    pub(crate) fn m79_route_vehicles_around_team_weapons(&mut self) {
        let (pw, ph) = (self.playable_width, self.playable_height);
        let movers: Vec<(SquadId, crate::TeamId, bool)> = self
            .squads
            .values()
            .filter(|s| {
                s.role.is_vehicle()
                    && s.models > 0
                    && s.target_pos.is_some()
                    && s.garrisoned_in.is_none()
                    && s.boarded_in.is_none()
            })
            .map(|s| (s.id, s.team, s.can_crush_infantry()))
            .collect();
        if movers.is_empty() {
            return;
        }
        let solid = self.m85_solid();
        for (id, team, crusher) in movers {
            let discs = self.m79_team_weapon_discs(team, crusher);
            if discs.is_empty() {
                continue;
            }
            if let Some(sq) = self.squads.get_mut(&id) {
                // The goal itself on a gun (a tow, a crew order) is left alone.
                let goal = sq.waypoints.last().copied().or(sq.target_pos);
                let discs: Vec<(f32, f32, f32)> = discs
                    .into_iter()
                    .filter(|&(cx, cz, r)| {
                        goal.is_none_or(|g| crate::dist_sq(g.0, g.1, cx, cz) > (r + 3.0).powi(2))
                    })
                    .collect();
                // Milestone 85 (BUG-594): where there is room. A light tank on Crossing in the
                // Woods was led round two machine guns into the hedge beside them, for 74 s.
                crate::vehicles::vehicle_drive::route_round(sq, &self.nav, &discs, &solid, (pw, ph), false);
            }
        }
    }
}
