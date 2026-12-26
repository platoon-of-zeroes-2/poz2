//! What a good player does with one mortar.
//!
//! * **One round of smoke, then high explosive** ([`Rule::SmokeCancel`]). Smoke and high
//!   explosive recharge on their own. The first smoke shell blinds the machine gun or the
//!   anti-tank gun; the other three would only cost time. As soon as that shell is in the air
//!   the barrage is dropped for the explosive one, on a crew that cannot see where to run.
//! * **Smoke on a point** ([`Rule::SmokeCap`]). Nobody takes a point somebody else stands on,
//!   and nobody shoots at what he cannot see: a squad inside the smoke holds a point against
//!   an army.
//! * **Two shells in one breath** ([`Rule::DoubleShell`]). The tube aims a shell by itself every
//!   ten seconds and more. A barrage ordered just after one left puts a second beside it before
//!   a crew has packed up.

use crate::ai_capture_discipline::own;
use crate::ai_ladder::{AiM86, Card, Rule, SEC};
use crate::ai_ladder_tactics::{Desk, dist, enemy_near, press, toward};
use crate::ai_objectives::{AiM85, foe_strength, strength};
use crate::ai_unorthodox::{At, Jam, Swap, Tube, homeward, sendable, too_near_for_shells};
use crate::squad_kits::AbilityArchetype as A;
use crate::{
    CoverLevel, ObservedEnemy, ObservedPoint, ObservedSquad, PlayerObservation, PointKind,
    SimCommand, SquadId, SquadRole, dist_sq,
};

/// A gun that is blinded and shelled is left alone for this long (s).
const SWAP_AGAIN_SECS: u64 = 28;
/// The explosives have to be ready this soon (s): until then more smoke comes down.
const SWAP_SOON_SECS: f32 = 8.0;
/// They follow no later than this (s) after the order for the smoke.
const SWAP_WAIT_SECS: u64 = 14;
/// An enemy machine gun is worth it with a squad of ours on foot this near (m), an anti-tank
/// gun with a vehicle this near.
const MG_BITES_M: f32 = 42.0;
const AT_BITES_M: f32 = 62.0;

/// A point is held from the smoke for this long (s): four shells one after the other, and what
/// the last one leaves.
const JAM_SECS: u64 = 40;
/// Squads go there from this far (m), and stand this near (m) to the middle.
const JAM_WALK_M: f32 = 34.0;
const JAM_STAND_M: f32 = 7.0;
/// Fuel is worth the smoke in the first minutes (s).
const JAM_FUEL_SECS: u64 = 720;

/// A barrage waits no longer than this (s) for the shell the tube is about to aim by itself:
/// more costs the barrage more than the shell is worth.
const SHELL_WAIT_SECS: f32 = 1.25;
/// A shell that falls this near (m) a crew was meant for it.
const SHELL_ASTRAY_M: f32 = 12.0;
/// And follows one that left no longer ago than this (s): it flies longer than a crew takes to
/// pack up.
const SHELL_JUST_LEFT_SECS: f32 = 1.6;

/// The player's own mortar `id`.
pub(crate) fn tube(obs: &PlayerObservation, id: SquadId) -> Option<&Tube> {
    obs.m85.m86.tricks.tubes.iter().find(|t| t.squad == id)
}

fn crewed(role: SquadRole) -> bool {
    matches!(
        role,
        SquadRole::MachineGun | SquadRole::AtGun | SquadRole::Mortar
    )
}

impl AiM86 {
    // ------------------------------------------------------------------ smoke, then shells

    /// Whether mortar `c` can follow its smoke with explosives at `at`.
    pub(crate) fn can_swap(obs: &PlayerObservation, c: &Card, at: At) -> bool {
        tube(obs, c.squad).is_some_and(|t| {
            let away = own(obs, c.squad).map_or(f32::MAX, |s| dist((s.x, s.z), at));
            t.ready_in <= SWAP_SOON_SECS
                && t.munitions <= 0.0
                && (t.min.max(12.0)..=t.range).contains(&away)
        })
    }

    /// Smoke is on its way to the gun at `at`: the explosives come after the first shell.
    pub(crate) fn plan_swap(&mut self, obs: &PlayerObservation, c: &Card, at: At) {
        if self.has(Rule::SmokeCancel) && Self::can_swap(obs, c, at) {
            let since = obs.tick;
            let away = false;
            self.tricks.swaps.insert(c.squad, Swap { at, since, away });
        }
    }

    /// The first shell of smoke is in the air: now the explosives.
    pub(crate) fn follow_smoke(&mut self, obs: &PlayerObservation, m85: &mut AiM85, d: &mut Desk) {
        let swaps = std::mem::take(&mut self.tricks.swaps);
        for (id, mut swap) in swaps {
            let (Some(t), Some(sq)) = (tube(obs, id), own(obs, id)) else {
                continue;
            };
            if sq.retreating || obs.tick.saturating_sub(swap.since) > SWAP_WAIT_SECS * SEC {
                continue;
            }
            swap.away |= t.barrage == Some(A::BarrageSmoke) && t.fired >= 1;
            let now = swap.away && t.ready() && !d.handled.contains(&id);
            if !now || too_near_for_shells(obs, swap.at) {
                self.tricks.swaps.insert(id, swap);
                continue;
            }
            d.order(
                id,
                SimCommand::Barrage {
                    squad_id: id,
                    x: swap.at.0,
                    z: swap.at.1,
                },
            );
            m85.note_shelled(obs.tick, swap.at.0, swap.at.1);
            self.note(Rule::SmokeCancel, id, obs.tick);
        }
    }

    /// [`Rule::SmokeCancel`]: not only the gun that pins a squad. One that shoots at men on
    /// their way in, and an anti-tank gun with a vehicle before it, are blinded and shelled too.
    pub(crate) fn blind_guns(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let bites = |e: &ObservedEnemy| {
            let at = (e.x, e.z);
            match e.role {
                // Whoever shoots back from behind a wall wants to see it.
                SquadRole::MachineGun => obs.own_squads.iter().any(|s| {
                    s.role.is_infantry()
                        && !s.role.is_team_weapon()
                        && !s.retreating
                        && (s.suppression > 0.15 || s.in_combat && s.cover == CoverLevel::Open)
                        && dist((s.x, s.z), at) <= MG_BITES_M
                }),
                SquadRole::AtGun => obs.own_squads.iter().any(|s| {
                    s.role.is_vehicle() && !s.retreating && dist((s.x, s.z), at) <= AT_BITES_M
                }),
                _ => false,
            }
        };
        let guns: Vec<(SquadId, At)> = obs
            .enemies
            .iter()
            .filter(|e| e.models > 0 && e.ticks_since_seen <= SEC && bites(e))
            .filter(|e| {
                obs.m68b
                    .enemy(e.squad_id)
                    .is_none_or(|s| s.set_up && !s.retreating && s.speed < 0.3)
            })
            .map(|e| (e.squad_id, (e.x, e.z)))
            .collect();
        for (gun, at) in guns {
            let key = 100_000 + gun;
            if !self.ready(Rule::SmokeCancel, key, obs.tick, SWAP_AGAIN_SECS)
                || self.tricks.swaps.values().any(|s| dist(s.at, at) <= 10.0)
                || too_near_for_shells(obs, at)
            {
                continue;
            }
            let card = self
                .launchers(obs, &[A::BarrageSmoke], d)
                .into_iter()
                .find(|c| Self::reaches(obs, c, at) && Self::can_swap(obs, c, at));
            if let Some(c) = card {
                d.munitions -= c.munitions;
                d.order(c.squad, press(&c, at, None, None));
                self.plan_swap(obs, &c, at);
                self.done.insert((Rule::SmokeCancel, key), obs.tick);
            }
        }
    }

    // ------------------------------------------------------------------ smoke on a point

    /// Who holds a point from inside the smoke stays there.
    pub(crate) fn hold_jams(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let jams = std::mem::take(&mut self.tricks.jams);
        for (id, jam) in jams {
            let (Some(p), Some(sq)) = (
                obs.points.iter().find(|p| p.id == id),
                own(obs, jam.squad).filter(|s| !s.retreating && s.hp_ratio > 0.25),
            ) else {
                continue;
            };
            let at = (p.x, p.z);
            let safe = p.owner_team == Some(obs.team) && !enemy_near(obs, at, 25.0, 6);
            if obs.tick >= jam.until || safe || d.handled.contains(&sq.id) {
                continue;
            }
            if dist((sq.x, sq.z), at) > JAM_STAND_M && sq.idle {
                d.order(sq.id, step_in(obs, sq.id, at));
            } else {
                d.take(sq.id);
            }
            self.tricks.jams.insert(id, jam);
        }
    }

    /// [`Rule::SmokeCap`]: a point the enemy is taking with more than we have there is
    /// smoked, and one squad goes in.
    pub(crate) fn smoke_points(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let contested: Vec<&ObservedPoint> = obs
            .points
            .iter()
            .filter(|p| match p.kind {
                PointKind::Victory => true,
                PointKind::Fuel => obs.tick <= JAM_FUEL_SECS * SEC,
                _ => false,
            })
            .filter(|p| p.owner_team.is_none_or(|t| t == obs.team))
            .filter(|p| p.owner_team.is_none() || p.capture_progress < 0.97)
            .filter(|p| !self.tricks.jams.contains_key(&p.id))
            .collect();
        for p in contested {
            let at = (p.x, p.z);
            let on_it = obs.enemies.iter().any(|e| {
                on_foot(e) && e.ticks_since_seen <= 2 * SEC && dist((e.x, e.z), at) <= 11.0
            });
            if !on_it || !self.ready(Rule::SmokeCap, p.id, obs.tick, 45) {
                continue;
            }
            let theirs: f32 = obs
                .enemies
                .iter()
                .filter(|e| e.ticks_since_seen <= 4 * SEC && dist((e.x, e.z), at) <= 45.0)
                .map(foe_strength)
                .sum();
            let ours: f32 = obs
                .own_squads
                .iter()
                .filter(|s| !s.retreating && dist((s.x, s.z), at) <= 45.0)
                .map(strength)
                .sum();
            // Whoever is stronger there throws them out instead.
            if ours > theirs * 1.15 {
                continue;
            }
            let man = obs
                .own_squads
                .iter()
                .filter(|s| sendable(s) && d.free(s) && dist((s.x, s.z), at) <= JAM_WALK_M)
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, at.0, at.1)
                        .total_cmp(&dist_sq(b.x, b.z, at.0, at.1))
                        .then(a.id.cmp(&b.id))
                });
            let card = self
                .launchers(obs, &[A::BarrageSmoke], d)
                .into_iter()
                .find(|c| Self::reaches(obs, c, at));
            if let (Some(s), Some(c)) = (man, card) {
                d.munitions -= c.munitions;
                d.order(c.squad, press(&c, at, None, None));
                d.order(s.id, step_in(obs, s.id, at));
                let jam = Jam {
                    squad: s.id,
                    until: obs.tick + JAM_SECS * SEC,
                };
                self.tricks.jams.insert(p.id, jam);
                self.note(Rule::SmokeCap, p.id, obs.tick);
            }
        }
    }

    // ------------------------------------------------------------------ two shells at once

    /// [`Rule::DoubleShell`]: the crew the shell in the air flies at, if a barrage on it lands
    /// with that shell.
    pub(crate) fn follows_own_shell(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
    ) -> Option<At> {
        let t = tube(obs, sq.id).filter(|t| t.ready() && t.munitions <= 0.0)?;
        let (_, to) = t.shell.filter(|s| s.0 <= SHELL_JUST_LEFT_SECS)?;
        crews(obs)
            .filter(|at| dist(*at, to) <= SHELL_ASTRAY_M && !too_near_for_shells(obs, *at))
            .min_by(|a, b| dist(*a, to).total_cmp(&dist(*b, to)))
    }

    /// Whether mortar `sq` keeps its barrage on the crew at `at` back for a moment, because
    /// the shell it aims at them by itself is about to leave.
    pub(crate) fn waits_for_own_shell(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        at: At,
    ) -> bool {
        sq.in_combat
            && crews(obs).any(|c| dist(c, at) <= 3.0)
            && tube(obs, sq.id).is_some_and(|t| t.reload > 0.0 && t.reload <= SHELL_WAIT_SECS)
    }
}

/// Team weapons in sight that stand still.
fn crews(obs: &PlayerObservation) -> impl Iterator<Item = At> {
    obs.enemies
        .iter()
        .filter(|e| crewed(e.role) && e.models > 0 && e.ticks_since_seen == 0)
        .filter(|e| {
            obs.m68b
                .enemy(e.squad_id)
                .is_none_or(|s| s.speed < 0.3 && !s.retreating)
        })
        .map(|e| (e.x, e.z))
}

/// Into the circle of the point at `at`, on the near side.
fn step_in(obs: &PlayerObservation, id: SquadId, at: At) -> SimCommand {
    let (x, z) = toward(homeward(obs, at, 4.0), at, 0.5);
    SimCommand::Move {
        squad_id: id,
        x,
        z,
        facing: None,
    }
}

fn on_foot(e: &ObservedEnemy) -> bool {
    e.models > 0 && !e.role.is_vehicle()
}
