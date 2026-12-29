//! Out of the crater, into the gun ([`Rule::AmbushSteal`]).
//!
//! Commandos, Stormtroopers, Jäger Light Infantry, Partisans and Fallschirmjäger hide wherever
//! there is cover, and a fresh crater is cover. What a good player does with them:
//!
//! 1. **Stalk.** With their fire held they go from crater to crater until a grenade reaches
//!    the enemy, a machine gun or a mortar before all others.
//! 2. **Throw**, unseen.
//! 3. **Burst.** As the grenade lands they open fire, all at once, at the same squad.
//! 4. **Steal.** The crew is dead and nobody else is about: they man its gun.
//!
//! On the way home a veteran squad leaves a cloud of smoke behind.

use std::collections::BTreeMap;

use crate::ai_capture_discipline::own;
use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::ai_ladder_tactics::{Desk, dist, press_stem, toward};
use crate::ai_objectives::foe_strength;
use crate::ai_observed_enemies::SeenEnemy;
use crate::ai_snares_and_mines::retreats;
use crate::{ObservedSquad, PlayerObservation, SimCommand, SquadId, SquadRole};

type At = (f32, f32);

/// Prey is looked for this far off (m).
const PREY_M: f32 = 42.0;
/// More enemies than this ([`foe_strength`]) round it, this near (m), and it is left alone.
const TOO_MANY: f32 = 2.4;
const ROUND_IT_M: f32 = 22.0;
/// A squad with no grenade opens fire this near (m).
const POINT_BLANK_M: f32 = 11.0;
/// The grenade is thrown from this much (m) inside its reach.
const INSIDE_M: f32 = 1.5;
/// It stops in a crater this near (m) to where it would throw from.
const CRATER_M: f32 = 9.0;
/// Hidden or not, the stalk takes no longer than this (s), and the fight no longer than this.
const STALK_SECS: u64 = 16;
const BURST_SECS: u64 = 9;
/// They open fire this long after the order to throw (s): the grenade is about to land.
const FUSE_SECS: f32 = 1.4;
/// The next raid of the same squad (s).
const AGAIN_SECS: u64 = 25;
/// A gun without a crew is taken this near (m) if no enemy is this near (m) to it, by a squad
/// that keeps two men.
const STEAL_M: f32 = 22.0;
const STEAL_CLEAR_M: f32 = 18.0;
const STEAL_MEN: u32 = 5;
/// Smoke is thrown with an enemy this near (m).
const SMOKE_M: f32 = 38.0;

/// Who goes on raids and comes by a commander's card, how many of them, and how many rifle
/// squads come first.
const RAIDERS: [&str; 7] = [
    "stormtrooper_squad_mp",
    "fallschirmjager_squad_mp",
    "jaeger_light_infantry_recon_squad_mp",
    "commando_squad_mp",
    "infiltration_commando_squad_mp",
    "partisans_smg_mp",
    "partisans_lmg_mp",
];
const RAIDING_SQUADS: usize = 2;
const LINE: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Stalk,
    /// The grenade was ordered.
    Thrown,
    Burst,
}

/// One squad on the prowl.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Raid {
    prey: SquadId,
    phase: Phase,
    since: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AiRaids {
    /// Manpower the next squad for raids costs, once its card can be played.
    pub(crate) price: Option<f32>,
    raids: BTreeMap<SquadId, Raid>,
}

/// What a raid goes for first.
fn prize(e: &SeenEnemy) -> f32 {
    match e.role {
        SquadRole::MachineGun | SquadRole::Mortar | SquadRole::AtGun if e.set_up => 2.0,
        SquadRole::MachineGun | SquadRole::Mortar | SquadRole::AtGun | SquadRole::Sniper => 1.6,
        _ => 1.0,
    }
}

fn round_it(obs: &PlayerObservation, at: At) -> f32 {
    (obs.enemies.iter())
        .filter(|e| e.ticks_since_seen <= 5 * SEC && dist((e.x, e.z), at) <= ROUND_IT_M)
        .map(|e| {
            if e.role.is_vehicle() {
                TOO_MANY
            } else {
                foe_strength(e)
            }
        })
        .sum()
}

fn prey<'a>(obs: &'a PlayerObservation, sq: &ObservedSquad) -> Option<&'a SeenEnemy> {
    let here = (sq.x, sq.z);
    (obs.m68b.enemies.iter())
        .filter(|e| e.role.is_infantry() && !e.retreating && e.models > 0)
        .map(|e| (dist(here, (e.x, e.z)), e))
        .filter(|(d, e)| *d <= PREY_M && round_it(obs, (e.x, e.z)) <= TOO_MANY)
        .max_by(|a, b| {
            let worth = |m: &(f32, &SeenEnemy)| prize(m.1) * 30.0 - m.0;
            (worth(a).total_cmp(&worth(b))).then(b.1.squad_id.cmp(&a.1.squad_id))
        })
        .map(|m| m.1)
}

/// The crater to throw from: the nearest one to the way that lies in reach of `prey`.
fn crater(obs: &PlayerObservation, here: At, prey: At, reach: f32) -> At {
    let straight = toward(prey, here, reach.min(dist(here, prey)));
    (obs.m60.craters.iter())
        .filter(|c| c.level > 0)
        .map(|c| (c.x, c.z))
        .filter(|c| dist(*c, prey) <= reach && dist(*c, prey) > 6.0)
        .map(|c| (dist(c, straight), c))
        .filter(|c| c.0 <= CRATER_M)
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.0.total_cmp(&b.1.0)))
        .map_or(straight, |c| c.1)
}

impl AiM86 {
    /// Whether the card with `squads` calls in men for this ([`Rule::AmbushSteal`]) and the
    /// army has a place for them. Cards waited for a bank that no army has after its line is
    /// trained, so that nobody ever saw Stormtroopers or Commandos.
    pub(crate) fn wants_raiders(&self, obs: &PlayerObservation, squads: &[&str]) -> bool {
        let raiders = |path: &&str| RAIDERS.contains(&crate::doctrine::sbps_stem(path));
        self.has(Rule::AmbushSteal)
            && squads.iter().any(raiders)
            && obs.m85.m86.craft.infiltrators.len() < RAIDING_SQUADS
            && crate::ai::count_with_queue(obs, SquadRole::LineInfantry) >= LINE
    }

    /// Whether squad `id` is on a raid.
    pub(crate) fn raiding(&self, id: SquadId) -> bool {
        self.raids.raids.contains_key(&id)
    }

    pub(crate) fn infiltrate(&mut self, obs: &PlayerObservation, d: &mut Desk) {
        let tick = obs.tick;
        let secs = |t: u64| tick.saturating_sub(t) as f32 / SEC as f32;
        for scout in &obs.m85.m86.craft.infiltrators {
            let id = scout.squad;
            let Some(sq) = own(obs, id) else {
                continue;
            };
            let posture = obs.m85.m86.postures.iter().find(|p| p.squad == id);
            let holds = posture.is_some_and(|p| p.holds_fire);
            let hidden = posture.is_some_and(|p| p.hidden);
            let raid = self.raids.raids.get(&id).copied();
            let gone = |r: &Raid| obs.m68b.enemy(r.prey).is_none_or(|e| e.retreating);
            let over = sq.retreating
                || retreats(d.cmds, id)
                || raid.is_some_and(|r| match r.phase {
                    Phase::Stalk => {
                        gone(&r) || sq.in_combat && !hidden || secs(r.since) > STALK_SECS as f32
                    }
                    Phase::Thrown => false,
                    Phase::Burst => gone(&r) || secs(r.since) > BURST_SECS as f32,
                });
            if over {
                if self.raids.raids.remove(&id).is_some() {
                    self.done.insert((Rule::AmbushSteal, id), tick);
                    if holds {
                        d.cmds.push(SimCommand::ToggleHoldFire { squad_id: id });
                    }
                }
                if !sq.retreating {
                    self.steal(obs, sq, d);
                }
                continue;
            }
            let Some(raid) = raid else {
                let fresh = self.ready(Rule::AmbushSteal, id, tick, AGAIN_SECS)
                    && !self.holds.contains_key(&id);
                let fit = d.free(sq) && sq.hp_ratio >= 0.55 && !sq.garrisoned;
                if hidden
                    && fresh
                    && fit
                    && let Some(e) = prey(obs, sq)
                {
                    let raid = Raid {
                        prey: e.squad_id,
                        phase: Phase::Stalk,
                        since: tick,
                    };
                    self.raids.raids.insert(id, raid);
                    if !holds {
                        d.cmds.push(SimCommand::ToggleHoldFire { squad_id: id });
                    }
                    self.count(Rule::AmbushSteal);
                    self.close_in(obs, sq, e, d);
                }
                continue;
            };
            let Some(e) = obs.m68b.enemy(raid.prey) else {
                // Thrown, and the crew is gone already.
                if let Some(r) = self.raids.raids.get_mut(&id) {
                    r.phase = Phase::Burst;
                }
                if holds {
                    d.cmds.push(SimCommand::ToggleHoldFire { squad_id: id });
                }
                continue;
            };
            let mut next = raid;
            match raid.phase {
                Phase::Stalk => {
                    if self.close_in(obs, sq, e, d) {
                        next.phase = Phase::Thrown;
                        next.since = tick;
                    }
                }
                Phase::Thrown if secs(raid.since) < FUSE_SECS => d.take(id),
                Phase::Thrown | Phase::Burst => {
                    if holds {
                        d.cmds.push(SimCommand::ToggleHoldFire { squad_id: id });
                    }
                    if raid.phase == Phase::Thrown {
                        next.phase = Phase::Burst;
                        next.since = tick;
                        d.order(
                            id,
                            SimCommand::AttackSquad {
                                squad_id: id,
                                target_id: raid.prey,
                            },
                        );
                    } else if !obs.m85.winding.contains(&id) {
                        d.take(id);
                    }
                }
            }
            self.raids.raids.insert(id, next);
        }
        let alive: Vec<SquadId> = obs.own_squads.iter().map(|s| s.id).collect();
        self.raids.raids.retain(|id, _| alive.contains(id));
    }

    /// Nearer to `e`, from crater to crater; `true` once the grenade is on its way, or the
    /// squad is so near that it needs none.
    fn close_in(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        e: &SeenEnemy,
        d: &mut Desk,
    ) -> bool {
        let (here, there) = ((sq.x, sq.z), (e.x, e.z));
        let away = dist(here, there);
        let throw =
            (obs.m85.throws.iter()).find(|t| t.squad == sq.id && t.munitions <= d.munitions);
        if let Some(t) = throw
            && away <= t.reach - INSIDE_M
            && away >= t.min
        {
            d.munitions -= t.munitions;
            d.order(
                sq.id,
                SimCommand::ThrowGrenade {
                    squad_id: sq.id,
                    x: e.x,
                    z: e.z,
                },
            );
            return true;
        }
        if away <= POINT_BLANK_M {
            return true;
        }
        let reach = throw.map_or(POINT_BLANK_M - 1.0, |t| t.reach - INSIDE_M - 0.5);
        let (x, z) = crater(obs, here, there, reach);
        if sq.idle || self.ready(Rule::AmbushSteal, 500_000 + sq.id, obs.tick, 3) {
            d.order(
                sq.id,
                SimCommand::Move {
                    squad_id: sq.id,
                    x,
                    z,
                    facing: None,
                },
            );
            self.done
                .insert((Rule::AmbushSteal, 500_000 + sq.id), obs.tick);
        } else {
            d.take(sq.id);
        }
        false
    }

    /// Man the gun whose crew has just died.
    fn steal(&mut self, obs: &PlayerObservation, sq: &ObservedSquad, d: &mut Desk) {
        if sq.models < STEAL_MEN || !d.free(sq) || sq.suppression > 0.3 {
            return;
        }
        let here = (sq.x, sq.z);
        let clear = |at: At| {
            !(obs.enemies.iter())
                .any(|e| e.ticks_since_seen <= 4 * SEC && dist((e.x, e.z), at) <= STEAL_CLEAR_M)
        };
        let gun = (obs.abandoned_weapons.iter())
            .filter(|w| w.age_ticks >= crate::combat::weapon_pickups::PICKUP_REACTION_TICKS)
            .map(|w| (dist(here, (w.x, w.z)), w))
            .filter(|(away, w)| *away <= STEAL_M && clear((w.x, w.z)))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
        if let Some((_, w)) = gun
            && self.ready(Rule::AmbushSteal, 600_000 + w.id, obs.tick, 10)
        {
            d.order(
                sq.id,
                SimCommand::RecrewWeapon {
                    squad_id: sq.id,
                    drop_id: w.id,
                },
            );
            self.done
                .insert((Rule::AmbushSteal, 600_000 + w.id), obs.tick);
        }
    }

    /// A veteran squad that is about to run home throws its smoke first. `true` while it does.
    pub(crate) fn smokes_its_way_out(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        cmds: &mut Vec<SimCommand>,
    ) -> bool {
        if !self.has(Rule::AmbushSteal) {
            return false;
        }
        const JUST_NOW: u32 = 700_000;
        if !self.ready(Rule::AmbushSteal, JUST_NOW + sq.id, obs.tick, 20) {
            return !self.ready(Rule::AmbushSteal, JUST_NOW + sq.id, obs.tick, 2)
                && obs.m85.winding.contains(&sq.id);
        }
        let here = (sq.x, sq.z);
        let smoke = (obs.m85.m86.craft.infiltrators.iter())
            .find(|i| i.squad == sq.id && i.vet >= 1)
            .and_then(|i| i.smoke.as_deref());
        let foe = (obs.m68b.enemies.iter())
            .map(|e| (dist(here, (e.x, e.z)), e.squad_id, (e.x, e.z)))
            .filter(|e| e.0 <= SMOKE_M)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let (Some(stem), Some((away, _, at))) = (smoke, foe) else {
            return false;
        };
        if sq.suppression >= 0.7 || sq.models <= 1 {
            return false;
        }
        cmds.push(press_stem(
            sq.id,
            stem,
            toward(here, at, (away * 0.4).min(8.0)),
        ));
        self.done
            .insert((Rule::AmbushSteal, JUST_NOW + sq.id), obs.tick);
        true
    }
}
