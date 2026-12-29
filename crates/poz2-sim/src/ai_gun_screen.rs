//! The infantry goes where the machine guns are ([`Rule::GunScreen`]).
//!
//! A machine gun beside a point counted as a squad on it: the riflemen left it to the gun and
//! went elsewhere. The gun stood out front with nobody before it, met whoever came alone, and
//! ran home four or five times a match. Now a gun on contested ground makes no crowd. A point
//! it was sent to is worth more to the infantry as long as none of them is there, and one it
//! already stands on is worth a guard.
//!
//! The other way round was tried and thrown out: guns that hang back until the infantry is
//! there, that stop and set up when nobody walks before them, or that go back when they are
//! left alone. All of it saved guns and lost ground (`examples/ai_discipline.rs`, 1,920
//! matches: 44.7 % won).

use std::collections::BTreeMap;

use crate::ai_capture_discipline::own;
use crate::ai_ladder::{AiM86, Rule};
use crate::ai_ladder_tactics::dist;
use crate::ai_observed_enemies::RetreatPointKind;
use crate::{ObservedPoint, ObservedSquad, PlayerObservation, PointId, SquadId, SquadRole};

type At = (f32, f32);

/// From this share of the way to the enemy's headquarters on a gun needs a screen.
const OUT_FRONT: f32 = 0.33;
/// A quiet point of the team's own is worth so many times the guard with a gun alone on it.
pub(crate) const GUARD_A_GUN: f32 = 4.0;
/// A point a gun was sent to, and nobody else, is worth so many times as much.
pub(crate) const JOIN_A_GUN: f32 = 3.0;

/// The point each machine gun was sent to.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AiScreens {
    posts: BTreeMap<SquadId, PointId>,
}

/// The enemy headquarters nearest to `at`.
pub(crate) fn enemy_hq(obs: &PlayerObservation, at: At) -> Option<At> {
    (obs.m68b.retreat_points.iter())
        .filter(|p| p.kind == RetreatPointKind::Hq)
        .map(|p| (p.x, p.z))
        .min_by(|a, b| dist(at, *a).total_cmp(&dist(at, *b)))
}

/// Whether `at` is ground the enemy gets to as well.
pub(crate) fn out_front(obs: &PlayerObservation, at: At) -> bool {
    let home = dist(at, obs.hq);
    enemy_hq(obs, at).is_some_and(|hq| home / (home + dist(at, hq)).max(1.0) >= OUT_FRONT)
}

impl AiM86 {
    /// The points machine guns look after, for the infantry to go to.
    pub(crate) fn gun_points(&mut self, obs: &PlayerObservation) -> Vec<PointId> {
        self.screens.posts.retain(|id, _| own(obs, *id).is_some());
        self.screens.posts.values().copied().collect()
    }

    /// Machine gun `sq` is sent to `point`.
    pub(crate) fn note_post(&mut self, sq: &ObservedSquad, point: &ObservedPoint) {
        if self.has(Rule::GunScreen)
            && sq.role == SquadRole::MachineGun
            && self.screens.posts.insert(sq.id, point.id) != Some(point.id)
        {
            self.count(Rule::GunScreen);
        }
    }
}
