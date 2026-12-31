//! Which ground each squad goes for, and the errands the AI remembers.
//!
//! The rules of this module and of `ai_gun_posts`, `ai_spending`, `ai_base_barrage`,
//! `ai_healing`, `ai_vehicle_tactics`, `ai_infantry_contact` and `ai_route_memory` were each
//! measured over hundreds of whole matches (`poz2 gameplay-bench`) before they were kept.
//! Against the rules from before, on Langreskaya, level 10 won 196 of 200 matches with them
//! and level 20 won 187. They share the memory in [`AiM85`].
//!
//! * **Ground pays** ([`AiM85::objective`], BUG-527). Over 200 matches the AI held 0.3 of
//!   the two fuel points and 2.9 of the nine plain ones on Langreskaya, some of them beside
//!   its own base and neutral for twenty minutes: every squad that came out of the base went
//!   for a victory point again, because a point was scored by its kind and the metres to it,
//!   and nobody knew where the squads already under way were going. A point is now worth
//!   what it brings a minute (retail incomes) for every second the walk and the capture
//!   take; the AI remembers its squads' errands, sends help where the enemy is stronger, and
//!   leaves alone what it cannot take.

use std::collections::BTreeMap;

use crate::{
    dist_sq, BuildingKind, BuildingTech, ObservedEnemy, ObservedPoint, ObservedSquad,
    PlayerObservation, PointId, PointKind, SIM_TICK_HZ, SimCommand, SquadRole,
};
use crate::ai::TechStep;
use crate::ai_capture_discipline::own;
use crate::ai_gun_screen::{GUARD_A_GUN, JOIN_A_GUN};
use crate::ai_route_memory::{Heading, WayRound};
use crate::ai_tactics::{role_power, supply_lines};
use crate::ai_team_lanes::{FrontAxis, LanePlan};
use crate::ai_vehicle_tactics::{CAR_CLEAR_M, CAR_DEPTH, Company, Drive, GUN_REACH_M, Mend};

pub(crate) const SEC: u64 = SIM_TICK_HZ as u64;

// ---------------------------------------------------------------------------- BUG-527

/// An errand is forgotten after this long: the squad was held up, or something else came
/// between.
const ERRAND_TICKS: u64 = 75 * SEC;
/// A squad this near (m) to a point stands on it.
const ON_GROUND_M: f32 = 16.0;
/// Enemies and friends this near (m) to a point fight for it ...
const GROUND_FIGHT_M: f32 = 42.0;
/// ... if they were seen this recently.
const FOE_FRESH_TICKS: u64 = 12 * SEC;
/// Infantry walks this fast (m/s), and never in a straight line.
pub(crate) const WALK_MPS: f32 = 3.0;
const DETOUR: f32 = 1.2;
/// Every errand costs this much on top (s): getting going, forming up on the flag.
const FUSS_SECS: f32 = 8.0;
/// What a victory point is worth, in fuel a minute, by the lead in victory points held
/// (behind, level, one ahead, two ahead). Held higher, the army starved its tanks for them.
const VICTORY_WORTH: [f32; 4] = [30.0, 20.0, 12.0, 4.0];
/// ... and how much more by the share of the 500 tickets the army is behind.
const VICTORY_BEHIND: f32 = 1.5;
/// Taking a point from the enemy costs him what it brings; one of ours that he is taking
/// is worth a little more again.
const FROM_ENEMY: f32 = 1.4;
const OURS_CONTESTED: f32 = 1.6;
/// A second squad on its way to a victory point is worth as much as the first, a third less;
/// anywhere else one squad is enough.
const SECOND_ON_VICTORY: f32 = 1.0;
const THIRD_ON_VICTORY: f32 = 0.6;
const CROWDED: f32 = 0.08;
/// What a point is worth against an enemy up to this many times as strong as the squads
/// that would be there.
const ODDS_WORTH: [(f32, f32); 4] = [(0.6, 1.0), (1.0, 0.85), (1.6, 0.45), (f32::MAX, 0.15)];
/// With friends this many times as strong as the enemy there already, one more is worth this.
const ENOUGH_FRIENDS: f32 = 2.0;
const ENOUGH_WORTH: f32 = 0.6;
/// Guarding a quiet point is worth this much, and half at [`GUARD_REACH_M`].
const GUARD_VICTORY: f32 = 0.040;
const GUARD_FUEL: f32 = 0.018;
const GUARD_REACH_M: f32 = 60.0;
/// The opening ([`crate::ai_ladder::Rule::GroundFirst`]): for so long (s) income is worth this
/// many times more, falling to its usual worth, because it pays for the rest of the match ...
const OPENING_SECS: f32 = 300.0;
const OPENING_INCOME: f32 = 2.5;
/// ... and a second squad on its way to a quiet victory point is worth this share.
const OPENING_SECOND: f32 = 0.35;
/// A free point that costs a squad no more than this many metres of detour is taken in passing
/// ([`crate::ai_ladder::Rule::OnTheWay`]), when the goal is at least this much further off.
const PASSING_DETOUR_M: f32 = 14.0;
const PASSING_AHEAD_M: f32 = 25.0;
/// With a tank of its own in the field ([`crate::ai_ladder::Rule::ArmourOut`]) an army wants fuel
/// this much less, and the victory points this much more.
const ARMOUR_OUT_FUEL: f32 = 0.8;
const ARMOUR_OUT_VICTORY: f32 = 1.3;
/// Anything worth less is no errand.
const WORTH_NOTHING: f32 = 0.004;

/// One capture point as this think sees it.
#[derive(Debug, Clone)]
struct Ground {
    pub(crate) id: PointId,
    pub(crate) kind: PointKind,
    pub(crate) at: (f32, f32),
    pub(crate) ours: bool,
    theirs: bool,
    progress: f32,
    /// Enemy strength seen around it lately.
    pub(crate) foe: f32,
    /// Own squads around it or on their way there, with their strength.
    help: Vec<(u32, f32)>,
    /// Machine guns among them that need somebody before them
    /// ([`crate::ai_ladder::Rule::GunScreen`]): they fight along, but do not make a crowd.
    lone_guns: Vec<u32>,
    /// A teammate's infantry stands on it.
    pub(crate) mate: bool,
    /// Holding it pays: its sector touches the supplied ground.
    linked: bool,
    /// How far it lies toward the enemy's bases: 0 at the own base, 1 at theirs.
    depth: f32,
    /// What the decision model makes of it ([`crate::ai_decision_model`]): a factor.
    lean: f32,
}

/// What the Milestone 85 rules remember between two thinks.
#[derive(Debug, Clone, Default)]
pub struct AiM85 {
    /// The point each squad was last sent to, and when ([`AiM85::note`]).
    pub(crate) errands: BTreeMap<u32, (PointId, u64)>,
    ground: Vec<Ground>,
    /// The decision model's factor for each point of the observation; empty without it.
    pub(crate) leans: Vec<f32>,
    /// ... and its scales on the rules of this module.
    pub(crate) posture: crate::ai_decision_model::Posture,
    /// What a unit of fuel, a unit of munitions and a victory point are worth now.
    pub(crate) want: Want,
    /// When each gun was last turned to an enemy, and when it was last sent to a post.
    pub(crate) turned: BTreeMap<u32, u64>,
    pub(crate) posted: BTreeMap<u32, u64>,
    /// When each gun was last sent back from enemy infantry ([`AiM85::guns_step_back`]).
    pub(crate) went_back: BTreeMap<u32, u64>,
    /// Where each enemy was seen, and since when he has stood there.
    pub(crate) stands: BTreeMap<u32, Stand>,
    /// Munitions set aside for the next weapon ([`AiM85::arm`]).
    pub(crate) saving: f32,
    /// When a weapon was last ordered, and for whom.
    pub(crate) armed: BTreeMap<u32, u64>,
    /// When medics were last ordered.
    pub(crate) aid_at: Option<u64>,
    /// Squads stepping out of a blast, and until when.
    pub(crate) dodges: BTreeMap<u32, u64>,
    /// Where crawling squads were sent, and until when they keep to it.
    pub(crate) crawls: BTreeMap<u32, ((f32, f32), u64)>,
    /// Which way each squad on foot was last sent, and when it was turned round.
    pub(crate) headings: BTreeMap<u32, Heading>,
    /// Squads sent round a danger on their way.
    pub(crate) rounds: BTreeMap<u32, WayRound>,
    /// Squads that have gone round one.
    pub(crate) passed: BTreeMap<u32, WayRound>,
    /// When a light vehicle was last ordered.
    pub(crate) light_at: Option<u64>,
    /// Spots that were shelled, and when.
    pub(crate) shelled: Vec<(f32, f32, u64)>,
    /// Vehicles going back for repairs.
    pub(crate) mending: BTreeMap<u32, Mend>,
    /// Where each vehicle was sent last.
    pub(crate) driven: BTreeMap<u32, Drive>,
    /// Whom each vehicle goes for, and which squad it follows.
    pub(crate) company: BTreeMap<u32, Company>,
    /// When each squad on foot was last in a fight.
    pub(crate) fought: BTreeMap<u32, u64>,
    /// Vehicles that only follow the infantry in this think: a push may take them along.
    pub(crate) escorts: Vec<u32>,
    /// The tech path of a rank 16+ strategy, and its light vehicle.
    pub(crate) path: Option<Vec<TechStep>>,
    pub(crate) light: Option<LightPlan>,
    /// Milestone 86: enemies that ran home and hold no ground, and what the clock says about
    /// victory points.
    pub(crate) gone: Vec<u32>,
    /// Milestone 86: where infantry nobody sees has settled, by the minimap.
    pub(crate) dots: Vec<(f32, f32)>,
    /// Milestone 86: officers count as line squads.
    pub(crate) officers: bool,
    pub(crate) clock: Clock,
    /// Seven-man Conscript squads come before other weapons
    /// ([`crate::ai_ladder::Rule::LateMerge`]).
    pub(crate) late_men: bool,
    /// Machine guns want infantry before them ([`crate::ai_ladder::Rule::GunScreen`]).
    pub(crate) guns_want_company: bool,
    /// The points they were sent to.
    pub(crate) gun_points: Vec<PointId>,
    /// How much of the opening is left, one to nothing; nothing without
    /// [`crate::ai_ladder::Rule::GroundFirst`].
    pub(crate) opening: f32,
    /// Free points are taken in passing ([`crate::ai_ladder::Rule::OnTheWay`]).
    pub(crate) in_passing: bool,
    /// The army has a tank in the field ([`crate::ai_ladder::Rule::ArmourOut`]).
    pub(crate) armour_out: bool,
}

/// How much more a victory point is worth to take, and to guard, than on an even score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Clock {
    pub take: f32,
    pub guard: f32,
    /// The match is nearly won: the point that ends it sooner is worth going for.
    pub close: bool,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            take: 1.0,
            guard: 1.0,
            close: false,
        }
    }
}

/// A light vehicle an army goes for: the order for it, what trains it, and its price.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LightPlan {
    pub order: SimCommand,
    pub building: BuildingKind,
    pub tech: Option<BuildingTech>,
    pub mp: f32,
    pub fuel: f32,
    /// Rifle squads that come first.
    pub line: usize,
}

/// An enemy squad on one spot.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stand {
    pub(crate) at: (f32, f32),
    pub(crate) since: u64,
    pub(crate) seen: u64,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Want {
    pub(crate) fuel: f32,
    pub(crate) munitions: f32,
    /// A victory point to take ...
    pub(crate) victory: f32,
    /// ... and one of ours to hold on to.
    victory_ours: f32,
}

/// What a squad is worth in a fight right now.
pub(crate) fn strength(sq: &ObservedSquad) -> f32 {
    role_power(sq.role) * sq.hp_ratio.clamp(0.2, 1.0)
}

/// What a seen enemy is worth in a fight: a squad of two men is half a squad.
pub(crate) fn foe_strength(e: &ObservedEnemy) -> f32 {
    let men = if e.role.is_vehicle() {
        1.0
    } else {
        (e.models as f32 / 4.0).clamp(0.25, 1.25)
    };
    role_power(e.role) * men
}

/// Seconds one squad needs on point `g`: retail capture and decapture times.
fn work_secs(g: &Ground) -> f32 {
    let (cap, decap) = match g.kind {
        PointKind::Victory => (20.0, 13.0),
        PointKind::Strategic => (15.0, 10.0),
        PointKind::Fuel | PointKind::Munition => (30.0, 20.0),
    };
    if g.ours {
        cap * (1.0 - g.progress).clamp(0.0, 1.0)
    } else if g.theirs {
        decap * g.progress.clamp(0.0, 1.0) + cap
    } else {
        cap * (1.0 - g.progress).clamp(0.0, 1.0)
    }
}

/// The capture point an order leads to, if it leads to one.
fn errand_of(cmd: &SimCommand, points: &[ObservedPoint]) -> Option<PointId> {
    let at = |x: f32, z: f32| {
        points
            .iter()
            .map(|p| (dist_sq(p.x, p.z, x, z), p.id))
            .filter(|d| d.0 <= 11.0 * 11.0)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|d| d.1)
    };
    match cmd {
        SimCommand::Capture { point_id, .. } => Some(*point_id),
        SimCommand::Move { x, z, .. } | SimCommand::AttackMove { x, z, .. } => at(*x, *z),
        SimCommand::Queued(inner) => errand_of(inner, points),
        _ => None,
    }
}

/// What the rest of a think says about where its squads go.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Wishes<'a> {
    /// Points somebody was sent to in this think.
    pub claimed: &'a [PointId],
    /// Points in the arc of a remembered machine gun.
    pub covered: &'a [PointId],
    /// Comes first when it is anywhere near worth it.
    pub priority: Option<PointId>,
    /// Ranks 17 and up: how much the first squads want victory points nobody holds yet.
    pub race: f32,
}

impl AiM85 {
    /// Look over the ground at the start of a think: who holds what, who fights where, and
    /// which squads are already on their way.
    pub(crate) fn survey(&mut self, obs: &PlayerObservation) {
        let tick = obs.tick;
        self.errands.retain(|id, (point, since)| {
            let Some(sq) = own(obs, *id) else {
                return false;
            };
            let there = obs
                .points
                .iter()
                .find(|p| p.id == *point)
                .is_some_and(|p| dist_sq(p.x, p.z, sq.x, sq.z) <= ON_GROUND_M * ON_GROUND_M);
            !sq.retreating && (!sq.idle || there) && tick.saturating_sub(*since) < ERRAND_TICKS
        });
        self.turned.retain(|id, _| own(obs, *id).is_some());
        self.posted.retain(|id, _| own(obs, *id).is_some());
        self.armed.retain(|id, _| own(obs, *id).is_some());
        for e in obs.enemies.iter().filter(|e| e.ticks_since_seen <= SEC) {
            let here = Stand {
                at: (e.x, e.z),
                since: tick,
                seen: tick,
            };
            let s = self.stands.entry(e.squad_id).or_insert(here);
            if dist_sq(s.at.0, s.at.1, e.x, e.z) > 3.0 * 3.0 {
                *s = here;
            }
            s.seen = tick;
        }
        self.stands
            .retain(|_, s| tick.saturating_sub(s.seen) < 20 * SEC);
        let lines = supply_lines(obs, obs.team);
        let axis = FrontAxis::of(obs);
        let foe_base = obs
            .m71
            .seats
            .iter()
            .filter(|s| s.team != obs.team)
            .map(|s| axis.map_or(0.0, |a| a.along(s.x, s.z)))
            .fold(0.0f32, f32::max);
        let r2 = GROUND_FIGHT_M * GROUND_FIGHT_M;
        self.ground = obs
            .points
            .iter()
            .enumerate()
            .map(|(k, p)| {
                let near = |x: f32, z: f32, r2: f32| dist_sq(x, z, p.x, p.z) <= r2;
                let help: Vec<(u32, f32)> = obs
                    .own_squads
                    .iter()
                    .filter(|s| s.models > 0 && !s.retreating && !s.ambulance)
                    .filter(|s| match self.errands.get(&s.id) {
                        Some((point, _)) => *point == p.id,
                        None => near(s.x, s.z, if s.in_combat { r2 } else { 22.0 * 22.0 }),
                    })
                    .map(|s| (s.id, strength(s)))
                    .collect();
                let out = self.guns_want_company
                    && crate::ai_gun_screen::out_front(obs, (p.x, p.z));
                let gun = |id: u32| own(obs, id).is_some_and(|s| s.role == SquadRole::MachineGun);
                Ground {
                    lone_guns: (help.iter().map(|h| h.0).filter(|id| out && gun(*id))).collect(),
                    id: p.id,
                    kind: p.kind,
                    at: (p.x, p.z),
                    ours: p.owner_team == Some(obs.team),
                    theirs: p.owner_team.is_some_and(|t| t != obs.team),
                    progress: p.capture_progress,
                    foe: obs
                        .enemies
                        .iter()
                        .filter(|e| e.ticks_since_seen <= FOE_FRESH_TICKS && near(e.x, e.z, r2))
                        .filter(|e| !self.gone.contains(&e.squad_id))
                        .map(foe_strength)
                        .sum(),
                    help,
                    mate: obs.m71.allies.iter().any(|a| {
                        !a.retreating
                            && !a.role.is_vehicle()
                            && near(a.x, a.z, ON_GROUND_M * ON_GROUND_M)
                    }),
                    linked: lines
                        .as_ref()
                        .is_none_or(|l| p.sector_id == 0 || l.contains(&p.sector_id)),
                    depth: axis.map_or(0.5, |a| {
                        (a.along(p.x, p.z) / foe_base.max(1.0)).clamp(0.0, 1.0)
                    }),
                    lean: self.leans.get(k).copied().unwrap_or(1.0),
                }
            })
            .collect();
        self.want = self.wants(obs);
    }

    /// What the army lacks: a full bank makes a point worth less, a deficit on the victory
    /// points makes those worth more.
    pub(crate) fn wants(&self, obs: &PlayerObservation) -> Want {
        let held = |own: bool| {
            self.ground
                .iter()
                .filter(|g| g.kind == PointKind::Victory && if own { g.ours } else { g.theirs })
                .count() as f32
        };
        let lead = held(true) - held(false);
        let worth = |lead: f32| VICTORY_WORTH[(lead + 1.0).clamp(0.0, 3.0) as usize];
        let victory = if self.clock.close {
            worth(lead).max(worth(1.0))
        } else {
            worth(lead)
        };
        let behind = (obs.enemy_vp - obs.own_vp) as f32 / 500.0;
        let score = (1.0 + (behind * VICTORY_BEHIND).clamp(-0.3, 0.9))
            * self.clock.take
            * if self.armour_out { ARMOUR_OUT_VICTORY } else { 1.0 };
        Want {
            fuel: (if obs.resources.fuel > 250.0 { 0.6 } else { 1.0 })
                * if self.armour_out { ARMOUR_OUT_FUEL } else { 1.0 },
            munitions: if obs.resources.munitions > 250.0 {
                0.2
            } else if obs.resources.munitions < 50.0 {
                0.55
            } else {
                0.4
            },
            victory: victory * score,
            victory_ours: worth(lead) * score,
        }
    }

    /// What point `g` is worth to `sq` for every second it costs, given the points other
    /// squads were `claimed` for in this very think.
    fn rate(&self, g: &Ground, sq: &ObservedSquad, claimed: &[PointId], extra_m: f32) -> f32 {
        g.lean * self.plain_rate(g, sq, claimed, extra_m)
    }

    fn plain_rate(
        &self,
        g: &Ground,
        sq: &ObservedSquad,
        claimed: &[PointId],
        extra_m: f32,
    ) -> f32 {
        let w = self.want;
        let (fuel, munitions, victory) = match g.kind {
            PointKind::Fuel => (7.0, 0.0, 0.0),
            PointKind::Munition => (0.0, 11.0, 0.0),
            PointKind::Strategic => (3.0, 5.0, 0.0),
            PointKind::Victory => (0.0, 0.0, 1.0),
        };
        let p = self.posture;
        let early = 1.0 + (OPENING_INCOME - 1.0) * self.opening;
        let mut worth = (fuel * w.fuel + munitions * w.munitions) * p.income * early;
        if !g.linked {
            worth *= 0.4;
        }
        worth += victory * p.victory * if g.ours { w.victory_ours } else { w.victory };

        let d = dist_sq(sq.x, sq.z, g.at.0, g.at.1).sqrt();
        let others = g.help.iter().filter(|h| h.0 != sq.id);
        let booked = claimed.iter().filter(|c| **c == g.id).count();
        let (mut count, mut friends) = (booked, booked as f32);
        for h in others {
            count += usize::from(!g.lone_guns.contains(&h.0));
            friends += h.1;
        }
        let secs = (d * DETOUR + extra_m) / WALK_MPS + FUSS_SECS;
        if g.ours && g.progress >= 0.999 && g.foe <= 0.0 {
            // Quiet and ours: one squad keeps an eye on it when there is nothing better.
            let guard = match g.kind {
                PointKind::Victory => GUARD_VICTORY * self.clock.guard,
                PointKind::Fuel => GUARD_FUEL,
                _ => 0.0,
            };
            return if count == 0 && !g.mate {
                let gun = if g.lone_guns.is_empty() { 1.0 } else { GUARD_A_GUN };
                gun * guard * p.guard / (1.0 + (d + extra_m) / GUARD_REACH_M)
            } else {
                0.0
            };
        }
        if g.theirs {
            worth *= FROM_ENEMY;
        } else if g.ours {
            worth *= OURS_CONTESTED;
        }
        let mut rate = worth / (secs + work_secs(g));
        if g.foe <= 0.0 {
            rate *= match count {
                0 => 1.0,
                1 if g.kind == PointKind::Victory && self.opening > 0.0 => {
                    OPENING_SECOND * p.company
                }
                1 if g.kind == PointKind::Victory => SECOND_ON_VICTORY * p.company,
                2 if g.kind == PointKind::Victory => THIRD_ON_VICTORY * p.company,
                _ => CROWDED,
            };
            if g.mate {
                rate *= 0.15;
            }
        } else {
            let odds = g.foe / p.bold / (friends + strength(sq)).max(0.1);
            rate *= ODDS_WORTH.iter().find(|o| odds <= o.0).map_or(0.0, |o| o.1);
            if friends >= g.foe * ENOUGH_FRIENDS {
                rate *= ENOUGH_WORTH;
            }
        }
        if count == 0 && self.gun_points.contains(&g.id) {
            rate *= JOIN_A_GUN;
        }
        if sq.role == SquadRole::Pioneer {
            // Engineers take what lies on the own side.
            if g.depth > 0.55 {
                rate *= 0.5;
            }
            if g.foe > 0.0 {
                rate *= 0.4;
            }
        }
        rate
    }

    /// Milestone 86: the point a Kubelwagen drives to and takes by itself. It is the fastest
    /// thing on the field early on and takes ground faster than a squad; it goes where nobody
    /// is, friend or foe, not deep into the enemy's half, and at most `reach` metres.
    pub(crate) fn car_errand(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        reach: f32,
    ) -> Option<PointId> {
        let gap = |g: &Ground| dist_sq(sq.x, sq.z, g.at.0, g.at.1).sqrt();
        let going = self.errands.get(&sq.id).map(|e| e.0);
        self.ground
            .iter()
            .filter(|g| !(g.ours && g.progress >= 0.999) && gap(g) <= reach)
            .filter(|g| g.foe <= 0.0 && !g.mate && g.depth <= CAR_DEPTH)
            .filter(|g| g.help.iter().all(|h| h.0 == sq.id))
            .filter(|g| {
                !obs.enemies.iter().any(|e| {
                    let near = |r: f32| dist_sq(e.x, e.z, g.at.0, g.at.1) <= r * r;
                    e.models > 0
                        && (e.ticks_since_seen <= 15 * SEC && near(CAR_CLEAR_M)
                            || e.role.is_team_weapon()
                                && e.ticks_since_seen <= 60 * SEC
                                && near(GUN_REACH_M))
                })
            })
            .map(|g| {
                // Twice as fast as a squad: half the way counts.
                let rate = self.rate(g, sq, &[], -0.5 * DETOUR * gap(g));
                (rate * if going == Some(g.id) { 1.5 } else { 1.0 }, g.id)
            })
            .filter(|r| r.0 > WORTH_NOTHING)
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))
            .map(|r| r.1)
    }

    /// BUG-527: the point squad `sq` goes for.
    pub(crate) fn objective<'a>(
        &self,
        obs: &'a PlayerObservation,
        sq: &ObservedSquad,
        wishes: Wishes,
        lanes: &LanePlan,
    ) -> Option<&'a ObservedPoint> {
        let Wishes {
            claimed,
            covered,
            priority,
            race,
        } = wishes;
        let anti_tank = obs.m66.anti_tank.contains(&sq.id);
        let best = self
            .ground
            .iter()
            .map(|g| {
                let extra = lanes.penalty(g.id, anti_tank);
                let mut rate = self.rate(g, sq, claimed, extra);
                if covered.contains(&g.id) {
                    rate *= 0.6;
                }
                if priority == Some(g.id) {
                    rate *= 2.0;
                }
                if race > 0.0 && g.kind == PointKind::Victory && !g.ours && !g.theirs {
                    // Rank 17+: the first squads race for the victory points nobody holds,
                    // unless somebody clearly nearer is on the way.
                    let d2 = dist_sq(sq.x, sq.z, g.at.0, g.at.1).min(45.0 * 45.0);
                    let ahead = obs.own_squads.iter().any(|o| {
                        o.id != sq.id
                            && !o.retreating
                            && !o.role.is_vehicle()
                            && dist_sq(o.x, o.z, g.at.0, g.at.1) < d2
                    });
                    if !ahead {
                        rate *= 1.0 + race / 80.0;
                    }
                }
                (rate, g.id)
            })
            .filter(|r| r.0 > WORTH_NOTHING)
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)))?;
        let id = self.in_passing(sq, best.1, claimed).unwrap_or(best.1);
        obs.points.iter().find(|p| p.id == id)
    }

    /// [`crate::ai_ladder::Rule::OnTheWay`]: the free point beside the way of `sq` to `goal`,
    /// the first it comes to. A goal somebody fights for does not wait.
    fn in_passing(
        &self,
        sq: &ObservedSquad,
        goal: PointId,
        claimed: &[PointId],
    ) -> Option<PointId> {
        if !self.in_passing || sq.role.is_vehicle() {
            return None;
        }
        let goal = self.ground.iter().find(|g| g.id == goal)?;
        if goal.foe > 0.0 {
            return None;
        }
        let gap = |a: (f32, f32), b: (f32, f32)| dist_sq(a.0, a.1, b.0, b.1).sqrt();
        let here = (sq.x, sq.z);
        let way = gap(here, goal.at);
        (self.ground.iter())
            .filter(|g| g.id != goal.id && !g.ours && g.foe <= 0.0 && !g.mate)
            .filter(|g| !claimed.contains(&g.id) && g.help.iter().all(|h| h.0 == sq.id))
            .map(|g| (gap(here, g.at), gap(g.at, goal.at), g.id))
            .filter(|(to, on, _)| to + on - way <= PASSING_DETOUR_M && way - to >= PASSING_AHEAD_M)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)))
            .map(|p| p.2)
    }

    /// The share of the opening that is left at `tick`.
    pub(crate) fn opening_left(tick: u64) -> f32 {
        (1.0 - tick as f32 / SEC as f32 / OPENING_SECS).max(0.0)
    }

    /// BUG-552: whether a squad on its way had better go somewhere else by now, for ground
    /// worth more than `factor` times where it is going: the enemy is there in strength, or
    /// a friend took the point.
    pub(crate) fn second_thoughts(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        covered: &[PointId],
        lanes: &LanePlan,
        factor: f32,
    ) -> bool {
        let Some(&(point, since)) = self.errands.get(&sq.id) else {
            return false;
        };
        if obs.tick.saturating_sub(since) < 3 * SEC {
            return false;
        }
        let anti_tank = obs.m66.anti_tank.contains(&sq.id);
        let rate = |g: &Ground| {
            let r = self.rate(g, sq, &[], lanes.penalty(g.id, anti_tank));
            if covered.contains(&g.id) { r * 0.6 } else { r }
        };
        let Some(goal) = self.ground.iter().find(|g| g.id == point) else {
            return false;
        };
        if dist_sq(sq.x, sq.z, goal.at.0, goal.at.1) <= 18.0 * 18.0 {
            return false;
        }
        let now = rate(goal);
        let best = self
            .ground
            .iter()
            .filter(|g| g.id != point)
            .map(rate)
            .fold(0.0f32, f32::max);
        best > WORTH_NOTHING && best > now * factor
    }

    /// Remember where this think sent whom.
    pub(crate) fn note(&mut self, obs: &PlayerObservation, cmds: &[SimCommand]) {
        self.note_headings(obs, cmds);
        for sq in &obs.own_squads {
            let last = cmds.iter().rfind(|c| c.squad_id() == Some(sq.id));
            let Some(last) = last else { continue };
            match errand_of(last, &obs.points) {
                Some(point) => {
                    self.errands.insert(sq.id, (point, obs.tick));
                }
                // Reinforcing, throwing a grenade and the like change no errand.
                None => {
                    if matches!(
                        last,
                        SimCommand::Move { .. }
                            | SimCommand::AttackMove { .. }
                            | SimCommand::ReverseMove { .. }
                            | SimCommand::Retreat { .. }
                            | SimCommand::Garrison { .. }
                            | SimCommand::AttackSquad { .. }
                            | SimCommand::Queued(_)
                    ) {
                        self.errands.remove(&sq.id);
                    }
                }
            }
        }
    }
}
