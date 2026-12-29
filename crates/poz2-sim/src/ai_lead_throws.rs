//! Grenades for where the enemy is going ([`Rule::LeadThrow`]).
//!
//! A grenade takes two seconds from the order to the bang, and a squad runs ten metres in
//! them. One thrown at men on the move went off behind them. They run for cover: that is where
//! it is thrown, if they get there about when it goes off, and else at the spot they will have
//! come to.

use poz2_map::portable_math::PortableMath;

use crate::ai::TacticalAiController;
use crate::ai_ladder::Rule;
use crate::ai_ladder_tactics::{dist, friend_near};
use crate::ai_observed_match::GrenadeThrow;
use crate::{ObservedSquad, PlayerObservation};

/// Slower than this (m/s) they stand and are thrown at where they are.
const RUNS_MPS: f32 = 1.5;
/// Cover they run for lies no further ahead than this (m).
const AHEAD_M: f32 = 14.0;
/// They are there at most this long (s) after the bang, and at most this long before it.
const LATE_SECS: f32 = 0.5;
const EARLY_SECS: f32 = 2.5;
/// Seconds from the order to the bang, for a grenade whose card does not say.
const FUSE_SECS: f32 = 2.4;
/// No friend is this near (m) to the spot.
const FRIEND_M: f32 = 6.5;
/// In the open only this near (m).
const OPEN_M: f32 = 20.0;

impl TacticalAiController {
    /// Where squad `sq` throws its grenade to meet men on the move.
    pub(crate) fn lead_throw(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        throw: &GrenadeThrow,
    ) -> Option<(f32, f32)> {
        if !self.m86.has(Rule::LeadThrow) {
            return None;
        }
        let here = (sq.x, sq.z);
        let fuse = (obs.m68b.kit(sq.id))
            .and_then(|k| k.grenade)
            .map_or(FUSE_SECS, |g| g.1);
        let fits = |at: (f32, f32)| {
            (throw.min..=throw.reach).contains(&dist(here, at)) && !friend_near(obs, at, FRIEND_M)
        };
        let mut best: Option<(bool, f32, (f32, f32))> = None;
        for e in (obs.m68b.enemies.iter()).filter(|e| {
            e.role.is_infantry() && !e.retreating && e.models >= 2 && e.speed >= RUNS_MPS
        }) {
            let from = (e.x, e.z);
            if dist(here, from) > throw.reach + AHEAD_M {
                continue;
            }
            let on = |d: f32| (from.0 + e.heading.psin() * d, from.1 + e.heading.pcos() * d);
            let cover = (2..=AHEAD_M as usize)
                .map(|d| d as f32)
                .filter(|d| {
                    let secs = d / e.speed;
                    secs <= fuse + LATE_SECS && secs >= fuse - EARLY_SECS
                })
                .find(|d| self.cover_cell(on(*d).0, on(*d).1) >= 1);
            let at = on(cover.unwrap_or(e.speed * fuse));
            let away = dist(here, at);
            if !fits(at) || cover.is_none() && away > OPEN_M {
                continue;
            }
            let rank = (cover.is_some(), -away, at);
            if best.is_none_or(|b| (rank.0, rank.1) > (b.0, b.1)) {
                best = Some(rank);
            }
        }
        best.map(|b| b.2)
    }
}
