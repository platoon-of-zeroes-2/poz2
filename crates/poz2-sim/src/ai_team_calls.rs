//! What the AI makes of its teammates' wishes (#151): Attack, Defend and Capture pings
//! ([`crate::match_play::team_calls`]), and the stance a player asked it to take.
//!
//! A call takes some of the free squads for as long as it lives
//! ([`crate::match_play::team_calls::TEAM_CALL_TICKS`]) or until it is done. They are reserved,
//! so no other errand pulls them away, but whatever keeps a squad alive comes first: one that
//! retreats, dodges or backs off is out of the call until it is fit again.

use super::*;
use crate::match_play::tactical_pings::TacticalPingKind;
use crate::match_play::team_calls::{AiStance, TeamCall, answers_call};
use crate::{ObservedPoint, ObservedSquad, PointId, SquadId};

/// Squads this close to the place (m) have got there.
const ARRIVED_M: f32 = 16.0;
/// A squad that fights at the place may stray this far from it (m).
const LEASH_M: f32 = 30.0;
/// A squad in a fight elsewhere is left to it; within this of the place (m) it joins in.
const SAME_FIGHT_M: f32 = 45.0;
/// Enemies this close to a squad are fought before it walks on (m).
const CONTACT_M: f32 = 36.0;
/// An open point this close to an attacked place is taken with it (m).
const TAKEN_WITH_IT_M: f32 = 28.0;
/// Most squads sent to hold a place.
const HOLDERS: usize = 4;
/// "Support Player": points this close to a player's squads are worth more (m) ...
const BESIDE_M: f32 = 70.0;
/// ... by this factor, and the others less by that one.
const BESIDE_WORTH: f32 = 1.7;
const ELSEWHERE_WORTH: f32 = 0.8;
/// What a push target beside a player's squads gains, on the scale of `plan_push`.
const BESIDE_PUSH: f32 = 45.0;

/// The call this AI is acting on.
#[derive(Debug, Clone, Default)]
pub(crate) struct CallDuty {
    call: Option<TeamCall>,
    /// Who is on it, and whether the order to get there is out.
    squads: Vec<(SquadId, bool)>,
    /// The point a Capture call is about.
    point: Option<PointId>,
    done: bool,
}

impl CallDuty {
    /// Squads on a call now.
    #[cfg(test)]
    pub(crate) fn members(&self) -> Vec<SquadId> {
        self.squads.iter().map(|s| s.0).collect()
    }
}

/// How a stance shifts what the AI weighs already ([`crate::ai_decision_model::Posture`]).
fn shift(stance: AiStance, p: &mut crate::ai_decision_model::Posture) {
    match stance {
        AiStance::Balanced => {}
        AiStance::Aggressive => {
            p.victory *= 1.15;
            p.company *= 1.25;
            p.bold *= 1.5;
            p.careful *= 0.8;
            p.guard *= 0.6;
        }
        AiStance::Defensive => {
            p.bold *= 0.7;
            p.careful *= 1.3;
            p.guard *= 2.0;
        }
        AiStance::SupportPlayer => p.company *= 1.4,
    }
}

/// How much better than the defenders a push must be under `stance`, as a factor.
pub(super) fn push_caution(stance: AiStance) -> f32 {
    match stance {
        AiStance::Aggressive => 0.65,
        AiStance::Defensive => 1.6,
        AiStance::Balanced | AiStance::SupportPlayer => 1.0,
    }
}

/// Whether a squad of a teammate who is a person stands near `(x, z)`.
fn beside_people(obs: &PlayerObservation, x: f32, z: f32) -> bool {
    obs.m71.allies.iter().any(|a| {
        !a.retreating
            && obs.team_orders.people.contains(&a.owner)
            && dist_sq(a.x, a.z, x, z) <= BESIDE_M * BESIDE_M
    })
}

/// What `stance` adds to a push target at `p`.
pub(super) fn push_bonus(obs: &PlayerObservation, p: &ObservedPoint) -> f32 {
    let supports = obs.team_orders.stance == AiStance::SupportPlayer;
    if supports && beside_people(obs, p.x, p.z) { BESIDE_PUSH } else { 0.0 }
}

/// Not ours, or about to be lost.
fn open(obs: &PlayerObservation, p: &ObservedPoint) -> bool {
    p.owner_team != Some(obs.team) || p.capture_progress < 0.999
}

impl TacticalAiController {
    /// The stance a teammate asked for, on top of what the AI makes of the match itself.
    pub(super) fn take_stance(&mut self, obs: &PlayerObservation) {
        let stance = obs.team_orders.stance;
        shift(stance, &mut self.m85.posture);
        if stance == AiStance::SupportPlayer
            && obs.points.iter().any(|p| beside_people(obs, p.x, p.z))
        {
            self.m85.leans.resize(obs.points.len(), 1.0);
            for (lean, p) in self.m85.leans.iter_mut().zip(&obs.points) {
                *lean *= if beside_people(obs, p.x, p.z) { BESIDE_WORTH } else { ELSEWHERE_WORTH };
            }
        }
    }

    /// Act on the newest call of a teammate.
    pub(super) fn answer_team_call(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &[SquadId],
        reserved: &mut Vec<SquadId>,
    ) {
        let newest = obs.team_orders.calls.iter().max_by_key(|c| (c.tick, c.player)).copied();
        if self.call.call != newest {
            self.call = CallDuty { call: newest, ..CallDuty::default() };
            if let Some(call) = newest {
                // The squads of a push are wanted here; the next one starts when this is over.
                self.push = None;
                self.push_ready_at = call.tick + crate::match_play::team_calls::TEAM_CALL_TICKS;
                if call.kind == TacticalPingKind::Capture {
                    self.call.point = (obs.points.iter().filter(|p| open(obs, p)))
                        .min_by(|a, b| {
                            dist_sq(a.x, a.z, call.x, call.z)
                                .total_cmp(&dist_sq(b.x, b.z, call.x, call.z))
                                .then(a.id.cmp(&b.id))
                        })
                        .map(|p| p.id);
                }
            }
        }
        let Some(call) = newest.filter(|_| !self.call.done) else {
            return;
        };
        let point = self.call.point.and_then(|id| obs.points.iter().find(|p| p.id == id));
        if call.kind == TacticalPingKind::Capture && point.is_none_or(|p| !open(obs, p)) {
            self.call.done = true;
            self.call.squads.clear();
            self.push_ready_at = obs.tick;
            return;
        }
        let at = point.map_or((call.x, call.z), |p| (p.x, p.z));
        let busy = |id: SquadId| handled.contains(&id) || reserved.contains(&id);
        let mut squads = std::mem::take(&mut self.call.squads);
        squads.retain(|(id, _)| {
            obs.own_squads
                .iter()
                .any(|s| s.id == *id && s.models > 0 && !s.retreating && s.hp_ratio > 0.3)
                && !busy(*id)
        });
        let away = |s: &ObservedSquad| dist_sq(s.x, s.z, at.0, at.1);
        let mut free: Vec<&ObservedSquad> = (obs.own_squads.iter())
            .filter(|s| answers_call(call.kind, s.role) && s.models > 0 && !s.retreating)
            .filter(|s| s.hp_ratio > 0.55 && !s.garrisoned && !s.ambulance && !busy(s.id))
            .filter(|s| !squads.iter().any(|m| m.0 == s.id))
            .filter(|s| !s.in_combat || away(s) <= SAME_FIGHT_M * SAME_FIGHT_M)
            .collect();
        free.sort_by(|a, b| away(a).total_cmp(&away(b)).then(a.id.cmp(&b.id)));
        let all = free.len() + squads.len();
        let mut room = match call.kind {
            // Two thirds go, as in a push of its own; the rest keeps what is held.
            TacticalPingKind::Attack => (all * 2).div_ceil(3),
            TacticalPingKind::Defend => all.div_ceil(2).min(HOLDERS),
            _ => {
                // Engineers only when nobody else is free.
                if free.iter().any(|s| s.role != SquadRole::Pioneer) {
                    free.retain(|s| s.role != SquadRole::Pioneer);
                }
                let fought_over = enemy_is(obs, at.0, at.1, SAME_FIGHT_M, 80, |_| true)
                    || point.is_some_and(|p| p.kind == PointKind::Victory);
                if fought_over { 2 } else { 1 }
            }
        }
        .saturating_sub(squads.len());
        if call.kind == TacticalPingKind::Defend {
            // One gun of each kind before the riflemen fill up.
            for role in [SquadRole::MachineGun, SquadRole::AtGun] {
                let has = |id: SquadId| obs.own_squads.iter().any(|s| s.id == id && s.role == role);
                if room > 0
                    && !squads.iter().any(|m| has(m.0))
                    && let Some(k) = free.iter().position(|s| s.role == role)
                {
                    squads.push((free.remove(k).id, false));
                    room -= 1;
                }
            }
            free.sort_by_key(|s| s.role.is_team_weapon());
        }
        squads.extend(free.iter().take(room).map(|s| (s.id, false)));

        let foe = self.expected_from(obs, at);
        let mut taken: Vec<(f32, f32)> = Vec::new();
        for (id, sent) in &mut squads {
            let Some(sq) = obs.own_squads.iter().find(|s| s.id == *id) else {
                continue;
            };
            reserved.push(sq.id);
            let order = match call.kind {
                TacticalPingKind::Attack => self.attack_there(obs, sq, *sent, at, &mut taken),
                TacticalPingKind::Defend => self.hold_there(obs, sq, *sent, at, foe, &mut taken),
                _ => (sq.idle || !*sent)
                    .then_some(self.call.point)
                    .flatten()
                    .map(|point_id| SimCommand::Capture { squad_id: sq.id, point_id }),
            };
            *sent = true;
            cmds.extend(order);
        }
        self.call.squads = squads;
    }

    /// Where enemies are expected to come from at `at`: the nearest one seen of late, else the
    /// nearest enemy start position.
    fn expected_from(&self, obs: &PlayerObservation, at: (f32, f32)) -> (f32, f32) {
        let near = |a: &(f32, f32), b: &(f32, f32)| {
            dist_sq(a.0, a.1, at.0, at.1).total_cmp(&dist_sq(b.0, b.1, at.0, at.1))
        };
        let seen = (obs.enemies.iter())
            .filter(|e| e.ticks_since_seen <= 160 && e.models > 0)
            .map(|e| (e.x, e.z))
            .filter(|e| dist_sq(e.0, e.1, at.0, at.1) <= 80.0 * 80.0)
            .min_by(near);
        let start = || {
            (obs.m71.seats.iter().filter(|s| s.team != obs.team))
                .map(|s| (s.x, s.z))
                .min_by(near)
        };
        seen.or_else(start).unwrap_or((-obs.hq.0, -obs.hq.1))
    }

    /// The fight of a squad that has enemies before it, if it stays near `at`.
    fn fight_near(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        at: (f32, f32),
        taken: &mut Vec<(f32, f32)>,
    ) -> Option<Option<SimCommand>> {
        let bias = if sq.role.is_vehicle() { TargetBias::Armor } else { TargetBias::Infantry };
        let e = focus_enemy(obs, sq.x, sq.z, bias, 24)
            .filter(|e| dist_sq(e.x, e.z, sq.x, sq.z) <= CONTACT_M * CONTACT_M)?;
        let order = if sq.role.is_vehicle() {
            self.command_tank(sq, obs, taken)
        } else {
            self.fight_in_cover(sq, e.x, e.z, taken)
        };
        let leash = (LEASH_M * LEASH_M).max(dist_sq(sq.x, sq.z, at.0, at.1));
        Some(order.filter(|c| match *c {
            SimCommand::Move { x, z, .. } | SimCommand::AttackMove { x, z, .. } => {
                dist_sq(x, z, at.0, at.1) <= leash
            }
            _ => true,
        }))
    }

    fn attack_there(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        sent: bool,
        at: (f32, f32),
        taken: &mut Vec<(f32, f32)>,
    ) -> Option<SimCommand> {
        if sent && !sq.idle {
            return None;
        }
        if sq.idle
            && let Some(fight) = self.fight_near(obs, sq, at, taken)
        {
            return fight;
        }
        let there = |x: f32, z: f32, r: f32| dist_sq(x, z, at.0, at.1) <= r * r;
        if !there(sq.x, sq.z, TAKEN_WITH_IT_M) {
            let (x, z) = crate::fan_out_slot(at.0, at.1, sq.id, 9.0);
            return Some(SimCommand::AttackMove { squad_id: sq.id, x, z });
        }
        if sq.role.is_vehicle() {
            return None;
        }
        // The ground is won: so is the flag on it.
        (obs.points.iter())
            .find(|p| open(obs, p) && there(p.x, p.z, TAKEN_WITH_IT_M))
            .map(|p| SimCommand::Capture { squad_id: sq.id, point_id: p.id })
    }

    fn hold_there(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        sent: bool,
        at: (f32, f32),
        foe: (f32, f32),
        taken: &mut Vec<(f32, f32)>,
    ) -> Option<SimCommand> {
        if sent && !sq.idle {
            return None;
        }
        let gun = sq.role.is_team_weapon();
        let away = dist_sq(sq.x, sq.z, at.0, at.1).sqrt();
        if sq.idle && away <= LEASH_M {
            if gun {
                if let Some(turn) = self.m85.gun_in_contact(obs, sq) {
                    return turn;
                }
            } else if let Some(fight) = self.fight_near(obs, sq, at, taken) {
                return fight;
            }
        }
        if sent && away <= ARRIVED_M {
            return None;
        }
        // Guns a little behind the place, riflemen in the cover round it.
        let (cx, cz) = if gun {
            let back = toward(at.0, at.1, foe.0, foe.1, 6.0);
            (2.0 * at.0 - back.0, 2.0 * at.1 - back.1)
        } else {
            at
        };
        let slot = crate::fan_out_slot(cx, cz, sq.id, 7.0);
        let (x, z) = if gun {
            slot
        } else {
            self.best_cover(slot.0, slot.1, 9.0, Some(foe), None, taken)
                .map_or(slot, |(x, z, _)| (x, z))
        };
        taken.push((x, z));
        Some(SimCommand::Move {
            squad_id: sq.id,
            x,
            z,
            facing: Some((foe.0 - x).patan2(foe.1 - z)),
        })
    }
}
