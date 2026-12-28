//! Squads that are not seen, and guns that shoot together.
//!
//! * **Ambushes** ([`Rule::Ambush`]): a hidden squad lets the enemy walk up to the distance its
//!   weapons are made for, and a hidden sniper does not give himself away while the other
//!   side's sniper was about a moment ago.
//! * **Spotters** ([`Rule::SpotterFlares`]): a hidden squad that watches enemies the mortars can
//!   reach keeps quiet and watches; and flares go up where a tank drove out of sight before the
//!   anti-tank guns.
//! * **Volleys** ([`Rule::GunVolley`]): two anti-tank guns open fire on a tank when both reach
//!   it, not one after the other.

use poz2_map::portable_math::PortableMath;
use crate::ai_capture_discipline::own;
use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::ai_ladder_tactics::{Desk, bearing, dist, press};
use crate::ai_mortar_tricks::tube;
use crate::ai_observed_enemies::SeenEnemy;
use crate::ai_unorthodox::At;
use crate::squad_kits::AbilityArchetype as A;
use crate::{ObservedSquad, PlayerObservation, SquadId, SquadRole, wrap_angle};

/// Hidden squads with short weapons open fire this near (m), others this near.
const SPRING_CLOSE_M: f32 = 13.0;
const SPRING_M: f32 = 22.0;
/// Prey this near (m) may walk whichever way it likes.
const STALK_M: f32 = 30.0;
/// They look out for prey this far (m).
const PREY_M: f32 = 46.0;
/// A friend that fights this near (m) is helped at once.
const FIGHT_M: f32 = 32.0;
/// A sniper keeps quiet this long (s) after the other side's was seen.
const SNIPER_WARY_SECS: u64 = 20;
/// If that one was this near (m): from there he answers a shot.
const SNIPER_DUEL_M: f32 = 62.0;
/// A spotter, or a sniper, keeps quiet while nobody is nearer than this (m).
const SPOTTER_SHY_M: f32 = 24.0;
/// One flare for the guns in so many seconds, and the munitions left over after it.
const GUN_FLARE_SECS: u64 = 35;
const GUN_FLARE_SPARE: f32 = 45.0;
/// A tank this deep in the reach of every gun is shot at by all of them.
const VOLLEY_DEPTH: f32 = 0.8;
/// The second gun is waited for once it is laid this far: the rest takes a second or two.
const VOLLEY_LAID: f32 = 0.35;
/// One this deep in the reach of the first is shot at whatever the second does.
const VOLLEY_LATEST: f32 = 0.42;

impl AiM86 {
    /// The enemy the hidden squad `sq` lets come nearer, or watches for the mortars, and which
    /// of the two rules it is.
    pub(crate) fn lets_prey_come(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
    ) -> Option<(SquadId, Rule)> {
        let view = &obs.m85.m86;
        let hidden = view.postures.iter().any(|p| p.squad == sq.id && p.hidden);
        let held = self.holds.contains_key(&sq.id);
        if !hidden
            || sq.retreating
            || sq.garrisoned
            || sq.role.is_team_weapon()
            || !sq.role.is_infantry()
            || sq.in_combat && !held
            || !held && !self.ready(Rule::Ambush, sq.id, obs.tick, 12)
        {
            return None;
        }
        let here = (sq.x, sq.z);
        let mut foes: Vec<(f32, &SeenEnemy)> = obs
            .m68b
            .enemies
            .iter()
            .filter(|e| e.role.is_infantry() && !e.retreating)
            .map(|e| (dist(here, (e.x, e.z)), e))
            .filter(|m| m.0 <= PREY_M)
            .collect();
        foes.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.squad_id.cmp(&b.1.squad_id)));
        let (near, first) = *foes.first()?;
        let fight = obs
            .own_squads
            .iter()
            .any(|o| o.id != sq.id && o.in_combat && dist((o.x, o.z), here) <= FIGHT_M);
        if self.has(Rule::SpotterFlares)
            && near > SPOTTER_SHY_M
            && self.spots_for(obs, sq.role, &foes)
        {
            return Some((first.squad_id, Rule::SpotterFlares));
        }
        if !self.has(Rule::Ambush) || fight {
            return None;
        }
        if sq.role == SquadRole::Sniper {
            let wary = self.tricks.sniper_seen.is_some_and(|(t, at)| {
                obs.tick.saturating_sub(t) < SNIPER_WARY_SECS * SEC
                    && dist(at, here) <= SNIPER_DUEL_M
            });
            let shown = foes.iter().any(|f| f.1.role == SquadRole::Sniper);
            return (wary && !shown && near > SPOTTER_SHY_M)
                .then_some((first.squad_id, Rule::Ambush));
        }
        let close = obs.m60.close_range.iter().any(|c| c.0 == sq.id);
        let spring = if close { SPRING_CLOSE_M } else { SPRING_M };
        // Short weapons do nothing from afar: they wait for whoever walks about near them.
        let coming = first.speed > 0.8 && {
            let to_us = bearing((first.x, first.z), here);
            close && near <= STALK_M || wrap_angle(first.heading - to_us).abs() <= 1.05
        };
        (near > spring && coming).then_some((first.squad_id, Rule::Ambush))
    }

    /// Whether a mortar shells one of `foes`, or is about to. A sniper is worth more than the
    /// view he gives: he keeps quiet only while shells fall.
    fn spots_for(
        &self,
        obs: &PlayerObservation,
        role: SquadRole,
        foes: &[(f32, &SeenEnemy)],
    ) -> bool {
        let guns = obs.own_squads.iter().filter(|s| !s.retreating);
        let near = |at: At, r: f32| foes.iter().any(|f| dist(at, (f.1.x, f.1.z)) <= r);
        guns.filter_map(|s| tube(obs, s.id).map(|t| (s, t)))
            .any(|(s, t)| {
                let reaches = |f: &(f32, &SeenEnemy)| {
                    (t.min.max(12.0)..=t.range).contains(&dist((s.x, s.z), (f.1.x, f.1.z)))
                };
                let shells = |b| !matches!(b, A::BarrageSmoke | A::BarrageFlare);
                t.barrage.is_some_and(shells) && near(t.at, 14.0)
                    || t.shell.is_some_and(|sh| near(sh.1, 14.0))
                    || t.ready() && role != SquadRole::Sniper && foes.iter().any(reaches)
            })
    }

    /// [`Rule::SpotterFlares`]: a flare over the tank that drove out of sight before a gun that
    /// is laid that way.
    pub(crate) fn flare_for_guns(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        if !self.ready(Rule::SpotterFlares, 0, obs.tick, GUN_FLARE_SECS) {
            return;
        }
        let covered = |at: At| {
            obs.m85.guns.iter().any(|g| {
                let Some(s) = own(obs, g.squad).filter(|s| s.role == SquadRole::AtGun) else {
                    return false;
                };
                let reach = obs.m68b.kit(s.id).map_or(60.0, |k| k.range);
                g.setup >= 0.95
                    && !s.retreating
                    && dist((s.x, s.z), at) <= reach
                    && wrap_angle(bearing((s.x, s.z), at) - g.facing).abs() <= g.half_arc
            })
        };
        let gone = self.tracks.iter().find_map(|(id, t)| {
            let ago = obs.tick.saturating_sub(t.seen);
            let secs = ago as f32 / SEC as f32;
            let run = t.speed * (secs + 2.0).min(4.0);
            let at = (
                t.at.0 + t.heading.psin() * run,
                t.at.1 + t.heading.pcos() * run,
            );
            let lost = (SEC..8 * SEC).contains(&ago) && obs.m68b.enemy(*id).is_none();
            (lost && t.hp < 0.95 && covered(at)).then_some(at)
        });
        let Some(at) = gone else {
            return;
        };
        let card = self
            .launchers(obs, &[A::BarrageFlare], d)
            .into_iter()
            .find(|c| Self::reaches(obs, c, at) && c.munitions + GUN_FLARE_SPARE <= d.munitions);
        if let Some(c) = card {
            d.munitions -= c.munitions;
            d.order(c.squad, press(&c, at, None, None));
            self.note(Rule::SpotterFlares, 0, obs.tick);
        }
    }

    /// [`Rule::GunVolley`]: whether the gun `sq` waits for a second one that looks at `tank` too
    /// and does not reach it yet although it is `coming`, or that is still being laid on it.
    pub(crate) fn waits_for_volley(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        tank: &SeenEnemy,
        coming: bool,
    ) -> bool {
        if !self.has(Rule::GunVolley) {
            return false;
        }
        let at = (tank.x, tank.z);
        let reach = |id: SquadId| obs.m68b.kit(id).map_or(60.0, |k| k.range).max(40.0);
        if dist((sq.x, sq.z), at) <= reach(sq.id) * VOLLEY_LATEST {
            return false;
        }
        obs.m85.guns.iter().any(|g| {
            let Some(o) = own(obs, g.squad) else {
                return false;
            };
            let away = dist((o.x, o.z), at);
            o.id != sq.id
                && o.role == SquadRole::AtGun
                && !o.retreating
                && !o.in_combat
                && wrap_angle(bearing((o.x, o.z), at) - g.facing).abs() <= g.half_arc
                && if g.setup >= 0.95 {
                    coming && away > reach(o.id) * VOLLEY_DEPTH && away <= reach(o.id) + 14.0
                } else {
                    g.setup >= VOLLEY_LAID && away <= reach(o.id)
                }
        })
    }
}
