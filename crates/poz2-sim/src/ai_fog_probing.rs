//! A look before the leap ([`Rule::ProbeFlares`]).
//!
//! The men are on their way to a point the enemy holds and nobody can see. A veteran mortar
//! that has a flare puts one over the point as they come near: whoever waits there behind a
//! machine gun is seen in time to be shelled, smoked or walked round.

use crate::ai_ladder::{AiM86, Rule};
use crate::ai_ladder_tactics::{Desk, dist, enemy_near, press, toward};
use crate::ai_objectives::AiM85;
use crate::ai_snares_and_mines::inner;
use crate::squad_kits::AbilityArchetype as A;
use crate::{ObservedPoint, PlayerObservation, PointKind, SimCommand};

/// The men are this near (m) to the point, and not nearer than this.
const COMING_M: f32 = 100.0;
const THERE_M: f32 = 22.0;
/// Nobody was seen this near (m) to it for this long (s).
const DARK_M: f32 = 26.0;
const DARK_SECS: u64 = 8;
/// One flare in so many seconds, and one over the same point in so many.
const FLARE_SECS: u64 = 30;
const SAME_POINT_SECS: u64 = 60;
/// Munitions left over after it: a grenade.
const SPARE_MUN: f32 = 15.0;
/// This far (m) beyond the flag, on the enemy's side, where his guns stand.
const BEYOND_M: f32 = 9.0;

/// Whether `p` is worth the look.
fn worth_a_look(obs: &PlayerObservation, p: &ObservedPoint) -> bool {
    let contested = p.owner_team != Some(obs.team) || p.capture_progress < 0.999;
    contested
        && matches!(
            p.kind,
            PointKind::Victory | PointKind::Fuel | PointKind::Munition
        )
}

impl AiM86 {
    pub(crate) fn probe(&mut self, obs: &PlayerObservation, m85: &AiM85, d: &mut Desk) {
        if !self.ready(Rule::ProbeFlares, 0, obs.tick, FLARE_SECS) {
            return;
        }
        let cards = self.at_hand(obs, &[A::BarrageFlare], d);
        if cards.is_empty() {
            return;
        }
        let bound_for = |id: u32, p: &ObservedPoint| {
            m85.errands.get(&id).is_some_and(|e| e.0 == p.id)
                || (d.cmds.iter().map(inner)).any(|c| {
                    matches!(c, SimCommand::Capture { squad_id, point_id } if *squad_id == id && *point_id == p.id)
                })
        };
        let foe = crate::ai_gun_screen::enemy_hq(obs, obs.hq);
        let mut best: Option<(usize, bool, u32, (f32, f32))> = None;
        for p in obs.points.iter().filter(|p| worth_a_look(obs, p)) {
            let at = (p.x, p.z);
            if enemy_near(obs, at, DARK_M, DARK_SECS)
                || !self.ready(Rule::ProbeFlares, p.id + 1, obs.tick, SAME_POINT_SECS)
            {
                continue;
            }
            let men: Vec<f32> = (obs.own_squads.iter())
                .filter(|s| s.role.is_infantry() && !s.retreating && bound_for(s.id, p))
                .map(|s| dist((s.x, s.z), at))
                .filter(|away| *away <= COMING_M)
                .collect();
            if men.is_empty() || men.iter().any(|away| *away < THERE_M) {
                continue;
            }
            let look = foe.map_or(at, |f| toward(at, f, BEYOND_M));
            let rank = (men.len(), p.kind == PointKind::Victory, p.id, look);
            if best.is_none_or(|b| (rank.0, rank.1, b.2) > (b.0, b.1, rank.2)) {
                best = Some(rank);
            }
        }
        let Some((_, _, point, at)) = best else {
            return;
        };
        let card = (cards.into_iter())
            .find(|c| Self::reaches(obs, c, at) && c.munitions + SPARE_MUN <= d.munitions);
        if let Some(c) = card {
            d.munitions -= c.munitions;
            d.order(c.squad, press(&c, at, None, None));
            self.done.insert((Rule::ProbeFlares, point + 1), obs.tick);
            self.note(Rule::ProbeFlares, 0, obs.tick);
        }
    }
}
