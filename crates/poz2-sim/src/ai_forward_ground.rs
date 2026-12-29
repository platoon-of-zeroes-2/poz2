//! Ground near the front: where the men fall back to, and the wire in their way.
//!
//! * [`Rule::ForwardRetreat`]: the retreat point of a Battlegroup headquarters or a Forward
//!   Assembly is switched off while the enemy stands before its door or shells it, and on again
//!   when he is gone. Men who ran there used to run into him.
//! * [`Rule::WireCut`]: barbed wire lets no infantry through. Engineers with cutters and
//!   nothing else to do open the wire round the points that are fought for.

use crate::ai_capture_discipline::own;
use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::ai_ladder_tactics::{Desk, dist, enemy_near};
use crate::ai_objectives::{foe_strength, strength};
use crate::{PlayerObservation, PointKind, SimCommand};

/// Enemies this near (m) to the point, seen this lately (s), are before its door.
const DOOR_M: f32 = 42.0;
const DOOR_SECS: u64 = 8;
/// It is left on while the men there are this many times as strong.
const HELD: f32 = 1.3;
/// It stays as it is for this long (s) at least.
const SETTLE_SECS: u64 = 12;
/// Wire this near (m) to a point is in the way.
const IN_THE_WAY_M: f32 = 20.0;
/// No wire is cut with an enemy this near (m).
const QUIET_M: f32 = 35.0;

impl AiM86 {
    pub(crate) fn forward_retreat(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let Some(point) = &obs.m85.m86.craft.forward else {
            return;
        };
        if !self.ready(Rule::ForwardRetreat, 0, obs.tick, SETTLE_SECS) {
            return;
        }
        let unsafe_at = |at: &(f32, f32)| {
            let foe: f32 = (obs.enemies.iter())
                .filter(|e| {
                    e.ticks_since_seen <= DOOR_SECS * SEC && dist((e.x, e.z), *at) <= DOOR_M
                })
                .map(|e| {
                    if e.role.is_vehicle() {
                        1.5
                    } else {
                        foe_strength(e)
                    }
                })
                .sum();
            let ours: f32 = (obs.own_squads.iter())
                .filter(|s| !s.retreating && dist((s.x, s.z), *at) <= DOOR_M)
                .map(strength)
                .sum();
            foe > 0.0 && ours < foe * HELD
                || obs.m66.artillery.iter().any(|z| z.covers(at.0, at.1, 6.0))
        };
        let on = !point.at.iter().any(unsafe_at);
        if on != point.on {
            d.cmds.push(SimCommand::SetForwardRetreat { enabled: on });
            self.note(Rule::ForwardRetreat, 0, obs.tick);
        }
    }

    pub(crate) fn cut_wire(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        if !self.ready(Rule::WireCut, 0, obs.tick, 20) {
            return;
        }
        let fought_for = |at: (f32, f32)| {
            (obs.points.iter())
                .filter(|p| matches!(p.kind, PointKind::Victory | PointKind::Fuel))
                .any(|p| dist((p.x, p.z), at) <= IN_THE_WAY_M)
        };
        let next = (obs.m85.m86.craft.wire.iter())
            .filter(|w| fought_for((w.x, w.z)))
            .filter(|w| self.ready(Rule::WireCut, w.prop_id.wrapping_add(1), obs.tick, 60))
            .filter_map(|w| own(obs, w.squad).map(|s| (s, w)))
            .filter(|(s, _)| d.free(s) && s.idle && !s.in_combat)
            .filter(|(s, _)| !enemy_near(obs, (s.x, s.z), QUIET_M, 6))
            .map(|(s, w)| (dist((s.x, s.z), (w.x, w.z)), s.id, w.prop_id))
            .min_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        if let Some((_, squad_id, prop_id)) = next {
            d.order(squad_id, SimCommand::CutMapWire { squad_id, prop_id });
            (self.done).insert((Rule::WireCut, prop_id.wrapping_add(1)), obs.tick);
            self.note(Rule::WireCut, 0, obs.tick);
        }
    }
}
