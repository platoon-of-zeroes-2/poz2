//! Milestone 80 track 2: what the AI's Milestone 80 rules ([`crate::ai_capture_discipline`]) are told.
//!
//! The rest of the track lives in its own modules: [`crate::movement::infantry_flow`] (BUG-456, infantry
//! that flows), [`crate::base::base_bunkers`] (BUG-459, guarded bases) and, in `poz2-map`,
//! `clumps` (BUG-460, tree clumps).

use serde::{Deserialize, Serialize};

use crate::{
    OrderKind, POINT_CAPTURE_RADIUS_M, PlayerId, PointId, SimWorld, SquadId, dist_sq,
    point_fully_held_by, squad_capture_eligible, squad_in_capture_circle,
};

/// One of the player's squads on foot that is taking a point right now.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Capturing {
    pub squad: SquadId,
    pub point: PointId,
}

/// The Milestone 80 part of a [`crate::PlayerObservation`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct M80Observation {
    /// The player's seat is a human's and the AI holds it (away, disconnected or by choice).
    #[serde(default)]
    pub ai_takeover: bool,
    /// The player's squads on foot that stand in the circle of a point their team does not
    /// fully hold, and stay there: not the ones that only walk through it.
    #[serde(default)]
    pub capturing: Vec<Capturing>,
}

impl SimWorld {
    pub(crate) fn m80_observation(&self, player_id: PlayerId) -> M80Observation {
        let Some(player) = self.players.get(player_id as usize) else {
            return M80Observation::default();
        };
        let r2 = POINT_CAPTURE_RADIUS_M * POINT_CAPTURE_RADIUS_M;
        let capturing = self
            .squads
            .values()
            .filter(|s| s.owner == player_id && s.models > 0 && !s.role.is_vehicle())
            .filter(|s| squad_capture_eligible(s, &self.squads))
            .filter_map(|s| {
                self.points
                    .iter()
                    .filter(|p| !point_fully_held_by(p, player.team))
                    .find(|p| {
                        let goal = s.waypoints.last().copied().or(s.target_pos);
                        squad_in_capture_circle(s, p.x, p.z)
                            && (s.capturing_point == Some(p.id)
                                || matches!(s.order, OrderKind::AttackSquad(_))
                                || goal.is_none_or(|g| dist_sq(g.0, g.1, p.x, p.z) <= r2))
                    })
                    .map(|p| Capturing {
                        squad: s.id,
                        point: p.id,
                    })
            })
            .collect();
        M80Observation {
            ai_takeover: player.ai_takeover && !self.computer_players.contains(&player_id),
            capturing,
        }
    }
}
