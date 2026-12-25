//! Milestone 85 AI rules, each measured over hundreds of whole matches (`poz2
//! gameplay-bench`) before it was kept. Against the rules from before, on Langreskaya, level
//! 10 won 196 of 200 matches with them and level 20 won 187.
//!
//! * **Ground pays** ([`AiM85::objective`], BUG-527). Over 200 matches the AI held 0.3 of
//!   the two fuel points and 2.9 of the nine plain ones on Langreskaya, some of them beside
//!   its own base and neutral for twenty minutes: every squad that came out of the base went
//!   for a victory point again, because a point was scored by its kind and the metres to it,
//!   and nobody knew where the squads already under way were going. A point is now worth
//!   what it brings a minute (retail incomes) for every second the walk and the capture
//!   take; the AI remembers its squads' errands, sends help where the enemy is stronger, and
//!   leaves alone what it cannot take.
//! * **Guns stand** ([`AiM85::gun_in_contact`], [`AiM85::on_post`], BUG-534): a machine gun
//!   or anti-tank gun in contact sets up toward the enemy and stays; three of four machine
//!   guns used to die on the march between two posts.
//! * **Home in time** ([`AiM85::breaks_off`], BUG-535): a squad breaks off while enough of
//!   it is left to get home, and comes back at full strength (BUG-539) and mended
//!   ([`AiM85::healing`], BUG-538).
//! * **Fights from cover** ([`contact_order`], BUG-540): a squad that meets an enemy goes
//!   into the nearest cover instead of at him; engineers leave rifle squads to the riflemen
//!   ([`engineers_step_back`], BUG-541), and burn garrisons out beside them
//!   ([`burn_them_out`], BUG-558); nobody chases ([`no_chase`], BUG-542).
//! * **Out of the blast** ([`TacticalAiController::m85_dodge`], [`keep_off_fires`],
//!   BUG-543): from level 10 on, and as the last word of a think.
//! * **Weapons, tiers and tanks are saved for** ([`AiM85::arm`], [`AiM85::side_tech`],
//!   [`own_path`], [`AiM85::light_vehicle`]; BUG-533, 537, 545, 548), cards and shells go
//!   where they hit somebody ([`AiM85::still_target`], [`AiM85::shell_target`]; BUG-536,
//!   547).
//! * **Every order is paid for** ([`Purse`], BUG-553): a purchase finds the bank as the
//!   orders of the same think before it leave it, and a man on his way is not ordered twice.
//! * **Vehicles come home** ([`TacticalAiController::m85_vehicles`], [`way_home`]; BUG-546,
//!   556): they fight beside the infantry, keep off snares and guns, and go back for repairs
//!   in time, round the enemies beside the way. They keep their gear ([`Mend::backs`],
//!   BUG-598), and do something with a turn before the next one ([`AiM85::turns_again`],
//!   BUG-602).
//! * **Nobody dances** ([`crawl_on`], [`settle`]; BUG-550, 551): two rules that disagree
//!   about a squad cannot turn it round for ever; a grenade is thrown at what the squad
//!   reaches from where it stands ([`GrenadeThrow`], BUG-555).
//!
//! Levels 16 and up play the same rules with the units of a named strategy in between
//! (`ai_elite`, BUG-552).
//!
//! Everything is read from the [`PlayerObservation`] in id order: the same observation always
//! gives the same orders, and nothing hidden by the fog is used.

use std::collections::BTreeMap;

use crate::ai::ai_elite::Unit;
use crate::ai::{ABILITY_VEHICLE_SMOKE, TacticalAiController, TechStep};
use crate::ai_m60::{clear_orders, retreats};
use crate::ai_m71::{FrontAxis, LanePlan};
use crate::ai_m80::{fights_on_foot, own};
use crate::ai_tactics::{kite_point, role_power, supply_lines};
use crate::doctrine::DoctrineAbility;
use crate::{
    BuildingKind, BuildingTech, BunkerUpgrade, CoverLevel, Faction, FactionTech, FieldDefenseKind,
    ObservedEnemy, ObservedPoint, ObservedSquad, OrderKind, PlayerId, PlayerObservation, PointId,
    PointKind, SIM_TICK_HZ, SimCommand, SimWorld, SquadId, SquadRole, SquadUpgrade, dist_sq,
    wrap_angle,
};

const SEC: u64 = SIM_TICK_HZ as u64;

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
const WALK_MPS: f32 = 3.0;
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
/// Anything worth less is no errand.
const WORTH_NOTHING: f32 = 0.004;

/// One capture point as this think sees it.
#[derive(Debug, Clone)]
struct Ground {
    id: PointId,
    kind: PointKind,
    at: (f32, f32),
    ours: bool,
    theirs: bool,
    progress: f32,
    /// Enemy strength seen around it lately.
    foe: f32,
    /// Own squads around it or on their way there, with their strength.
    help: Vec<(u32, f32)>,
    /// A teammate's infantry stands on it.
    mate: bool,
    /// Holding it pays: its sector touches the supplied ground.
    linked: bool,
    /// How far it lies toward the enemy's bases: 0 at the own base, 1 at theirs.
    depth: f32,
}

/// What the Milestone 85 rules remember between two thinks.
#[derive(Debug, Clone, Default)]
pub struct AiM85 {
    /// The point each squad was last sent to, and when ([`AiM85::note`]).
    errands: BTreeMap<u32, (PointId, u64)>,
    ground: Vec<Ground>,
    /// What a unit of fuel, a unit of munitions and a victory point are worth now.
    want: Want,
    /// When each gun was last turned to an enemy, and when it was last sent to a post.
    turned: BTreeMap<u32, u64>,
    posted: BTreeMap<u32, u64>,
    /// When each gun was last sent back from enemy infantry ([`AiM85::guns_step_back`]).
    went_back: BTreeMap<u32, u64>,
    /// Where each enemy was seen, and since when he has stood there.
    stands: BTreeMap<u32, Stand>,
    /// Munitions set aside for the next weapon ([`AiM85::arm`]).
    saving: f32,
    /// When a weapon was last ordered, and for whom.
    armed: BTreeMap<u32, u64>,
    /// When medics were last ordered.
    aid_at: Option<u64>,
    /// Squads stepping out of a blast, and until when.
    dodges: BTreeMap<u32, u64>,
    /// Where crawling squads were sent, and until when they keep to it.
    crawls: BTreeMap<u32, ((f32, f32), u64)>,
    /// Which way each squad on foot was last sent, and when it was turned round.
    headings: BTreeMap<u32, Heading>,
    /// Squads sent round a danger on their way.
    rounds: BTreeMap<u32, WayRound>,
    /// Squads that have gone round one.
    passed: BTreeMap<u32, WayRound>,
    /// When a light vehicle was last ordered.
    light_at: Option<u64>,
    /// Spots that were shelled, and when.
    shelled: Vec<(f32, f32, u64)>,
    /// Vehicles going back for repairs.
    mending: BTreeMap<u32, Mend>,
    /// Where each vehicle was sent last.
    driven: BTreeMap<u32, Drive>,
    /// Whom each vehicle goes for, and which squad it follows.
    company: BTreeMap<u32, Company>,
    /// When each squad on foot was last in a fight.
    fought: BTreeMap<u32, u64>,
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
}

/// How much more a victory point is worth to take, and to guard, than on an even score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Clock {
    pub take: f32,
    pub guard: f32,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            take: 1.0,
            guard: 1.0,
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
}

/// An enemy squad on one spot.
#[derive(Debug, Clone, Copy)]
struct Stand {
    at: (f32, f32),
    since: u64,
    seen: u64,
}

#[derive(Debug, Clone, Copy, Default)]
struct Want {
    fuel: f32,
    munitions: f32,
    victory: f32,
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
            .map(|p| {
                let near = |x: f32, z: f32, r2: f32| dist_sq(x, z, p.x, p.z) <= r2;
                let help = obs
                    .own_squads
                    .iter()
                    .filter(|s| s.models > 0 && !s.retreating && !s.ambulance)
                    .filter(|s| match self.errands.get(&s.id) {
                        Some((point, _)) => *point == p.id,
                        None => near(s.x, s.z, if s.in_combat { r2 } else { 22.0 * 22.0 }),
                    })
                    .map(|s| (s.id, strength(s)))
                    .collect();
                Ground {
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
                }
            })
            .collect();
        self.want = self.wants(obs);
    }

    /// What the army lacks: a full bank makes a point worth less, a deficit on the victory
    /// points makes those worth more.
    fn wants(&self, obs: &PlayerObservation) -> Want {
        let held = |own: bool| {
            self.ground
                .iter()
                .filter(|g| g.kind == PointKind::Victory && if own { g.ours } else { g.theirs })
                .count() as f32
        };
        let lead = held(true) - held(false);
        let victory = VICTORY_WORTH[(lead + 1.0).clamp(0.0, 3.0) as usize];
        let behind = (obs.enemy_vp - obs.own_vp) as f32 / 500.0;
        Want {
            fuel: if obs.resources.fuel > 250.0 { 0.6 } else { 1.0 },
            munitions: if obs.resources.munitions > 250.0 {
                0.2
            } else if obs.resources.munitions < 50.0 {
                0.55
            } else {
                0.4
            },
            victory: victory * (1.0 + (behind * VICTORY_BEHIND).clamp(-0.3, 0.9)) * self.clock.take,
        }
    }

    /// What point `g` is worth to `sq` for every second it costs, given the points other
    /// squads were `claimed` for in this very think.
    fn rate(&self, g: &Ground, sq: &ObservedSquad, claimed: &[PointId], extra_m: f32) -> f32 {
        let w = self.want;
        let (fuel, munitions, victory) = match g.kind {
            PointKind::Fuel => (7.0, 0.0, 0.0),
            PointKind::Munition => (0.0, 11.0, 0.0),
            PointKind::Strategic => (3.0, 5.0, 0.0),
            PointKind::Victory => (0.0, 0.0, 1.0),
        };
        let mut worth = fuel * w.fuel + munitions * w.munitions;
        if !g.linked {
            worth *= 0.4;
        }
        worth += victory * w.victory;

        let d = dist_sq(sq.x, sq.z, g.at.0, g.at.1).sqrt();
        let others = g.help.iter().filter(|h| h.0 != sq.id);
        let booked = claimed.iter().filter(|c| **c == g.id).count();
        let (mut count, mut friends) = (booked, booked as f32);
        for h in others {
            count += 1;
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
                guard / (1.0 + (d + extra_m) / GUARD_REACH_M)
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
                1 if g.kind == PointKind::Victory => SECOND_ON_VICTORY,
                2 if g.kind == PointKind::Victory => THIRD_ON_VICTORY,
                _ => CROWDED,
            };
            if g.mate {
                rate *= 0.15;
            }
        } else {
            let odds = g.foe / (friends + strength(sq)).max(0.1);
            rate *= ODDS_WORTH.iter().find(|o| odds <= o.0).map_or(0.0, |o| o.1);
            if friends >= g.foe * ENOUGH_FRIENDS {
                rate *= ENOUGH_WORTH;
            }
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
        obs.points.iter().find(|p| p.id == best.1)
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

// ---------------------------------------------------------------------------- BUG-534

/// What a player reads off the screen about his own guns and the enemies in sight.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct M85Observation {
    pub guns: Vec<GunPose>,
    /// Enemy squads in sight that run home.
    pub fleeing: Vec<SquadId>,
    /// Weapons the player's squads can be given now.
    pub arms: Vec<ArmsOffer>,
    /// Own squads on their way to a weapon rack, and the munitions they will pay there.
    pub fetching: Vec<(SquadId, f32)>,
    /// Where the wounded are mended at home.
    pub aid: AidView,
    /// Burning ground in sight.
    pub fires: Vec<BurningGround>,
    /// Own vehicles an anti-tank gun kills with a few shots.
    pub light_hulls: Vec<SquadId>,
    /// Own vehicles, and how they stand.
    pub hulls: Vec<HullPose>,
    /// Own squads that can shell a spot now.
    pub batteries: Vec<Battery>,
    /// The British 25-pounders at the base, when they can answer a call now.
    pub base_guns: Option<BaseGuns>,
    /// Own squads that can be given one more man now.
    pub refills: Vec<Refill>,
    /// Own squads whose men lie down and crawl (the yellow or red mark over them).
    pub crawling: Vec<SquadId>,
    /// Own squads that can throw their grenade now.
    pub throws: Vec<GrenadeThrow>,
    /// Own squads in the middle of a throw, a grenade's or a Panzerfaust's.
    pub winding: Vec<SquadId>,
    /// Own squads on foot that have a flamethrower or are being given one.
    pub flamers: Vec<SquadId>,
    /// Milestone 86: the armies on the loading screen, the buttons of the own squads, and
    /// what the enemy built.
    #[serde(default)]
    pub m86: crate::ai_ladder::M86Observation,
}

/// A grenade ready to be thrown: how far it reaches from where the squad stands, from how
/// near on (a rifle grenade needs some room), and its price.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GrenadeThrow {
    pub squad: SquadId,
    pub reach: f32,
    pub min: f32,
    pub munitions: f32,
}

/// A mortar, howitzer, rocket launcher or ZiS-3 whose barrage is ready.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Battery {
    pub squad: SquadId,
    pub range: f32,
    pub min: f32,
    pub munitions: f32,
}

/// Who can call the 25-pounders at the base, and how far from himself.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BaseGuns {
    /// `(x, z, range)` of every spotter.
    pub spotters: Vec<(f32, f32, f32)>,
    /// Infantry Sections that can take the flares, and their price.
    pub candidates: Vec<SquadId>,
    pub flares: f32,
    /// A section has them already or is being given them, wherever it is.
    pub carried: bool,
}

/// A hull with fewer hitpoints than this is a light one (a Luchs has 400, a StuG 560).
const LIGHT_HULL_HP: f32 = 450.0;

/// Ground that burns whoever stands on it (a Molotov, an incendiary shell, napalm).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BurningGround {
    pub x: f32,
    pub z: f32,
    pub radius: f32,
    pub secs_left: f32,
}

/// How one of the player's vehicles stands.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HullPose {
    pub squad: SquadId,
    /// Which way its nose points.
    pub nose: f32,
    /// How far behind it (m) it backs up to a place instead of turning round.
    pub backs_up_m: f32,
}

/// How one of the player's crewed weapons stands.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GunPose {
    pub squad: SquadId,
    /// Where it looks, or is turning to (`atan2(dx, dz)`), and half the arc it covers (rad).
    pub facing: f32,
    pub half_arc: f32,
    /// 1 ready to fire, 0 packed up.
    pub setup: f32,
    /// The crew can run home (retail `withdraw_only`: towed guns cannot).
    pub retreats: bool,
}

impl SimWorld {
    /// What the order to throw a grenade gets out of squad `s` this moment: the grenade its
    /// card offers, or the one [`SimWorld::grenade_in_hand`] knows.
    fn m85_throw(&self, player: PlayerId, s: &crate::Squad) -> Option<GrenadeThrow> {
        let order = SimCommand::ThrowGrenade {
            squad_id: s.id,
            x: s.x,
            z: s.z,
        };
        if let SimCommand::ActivateSquadAbility { ability_stem, .. } =
            self.m23_gate_command(player, &order)?
        {
            let card = self.squad_kit(s)?.ability(&ability_stem)?;
            let card = self.effective_ability(s, card);
            return Some(GrenadeThrow {
                squad: s.id,
                reach: card.range_max,
                min: crate::m55::rifle_grenade_min_range(&ability_stem).unwrap_or(0.0),
                munitions: card.cost_mun,
            });
        }
        let hand = self.grenade_in_hand(player, s.id)?;
        self.grenade_ready(player, s.id, &hand)
            .then_some(GrenadeThrow {
                squad: s.id,
                reach: hand.range,
                min: hand.min,
                munitions: hand.munitions,
            })
    }

    pub(crate) fn m85_observation(&self, player: PlayerId) -> M85Observation {
        let team = self.players.get(player as usize).map_or(0, |p| p.team);
        let army = self
            .players
            .get(player as usize)
            .map_or(Faction::Soviet, |p| p.faction);
        M85Observation {
            m86: self.m86_observation(player),
            batteries: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && s.barrage_cd_secs <= 0.0)
                .filter(|s| !self.is_squad_barraging(s.id))
                .filter_map(|s| {
                    let spec = crate::barrage_spec(army, s)?;
                    Some(Battery {
                        squad: s.id,
                        range: spec.range,
                        min: crate::m68::ai_barrage_min_range(s.role),
                        munitions: spec.cost_mun,
                    })
                })
                .collect(),
            base_guns: self.m85_base_guns(player),
            throws: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && !s.retreating)
                .filter(|s| !s.role.is_vehicle() && !s.role.is_team_weapon())
                .filter_map(|s| self.m85_throw(player, s))
                .collect(),
            crawling: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && s.is_suppressed())
                .map(|s| s.id)
                .collect(),
            flamers: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && s.role.is_infantry())
                .filter(|s| {
                    let fitting = self
                        .m23
                        .squads
                        .get(&s.id)
                        .and_then(|st| st.pending_kit_upgrade.as_ref());
                    crate::squad_fires_flame(s)
                        || s.pending_upgrade == Some(SquadUpgrade::Flamethrower)
                        || fitting.is_some_and(|(stem, ..)| stem.contains("flamethrower"))
                })
                .map(|s| s.id)
                .collect(),
            winding: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0)
                .filter(|s| s.pending_throw.is_some() || s.pending_snare.is_some())
                .map(|s| s.id)
                .collect(),
            refills: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0 && !s.retreating)
                .filter(|s| !s.role.is_vehicle())
                .filter(|s| s.models + u32::from(s.reinforce_queue) < s.max_models)
                .filter(|s| self.can_reinforce_squad_at(s.id))
                .map(|s| Refill {
                    squad: s.id,
                    price: self.reinforce_cost_and_time(army, s.id).0,
                })
                .collect(),
            light_hulls: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.role.is_vehicle())
                .filter(|s| s.max_hp() < LIGHT_HULL_HP)
                .map(|s| s.id)
                .collect(),
            hulls: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.role.is_vehicle())
                .map(|s| HullPose {
                    squad: s.id,
                    nose: s.facing_yaw,
                    backs_up_m: crate::m26::backs_up_m(s),
                })
                .collect(),
            guns: self
                .squads
                .values()
                .filter(|s| s.owner == player && crate::is_crewed_weapon(s.role))
                .map(|s| GunPose {
                    squad: s.id,
                    facing: s.desired_facing.unwrap_or(s.facing_yaw),
                    half_arc: crate::crewed_weapon_half_arc(s),
                    setup: s.setup_progress,
                    retreats: crate::squad_can_manually_retreat(s),
                })
                .collect(),
            fleeing: self
                .squads
                .values()
                .filter(|s| s.team != team && s.retreating && s.models > 0)
                .filter(|s| self.is_squad_visible_to_team(s.id, team))
                .map(|s| s.id)
                .collect(),
            arms: self.m85_arms(player),
            fetching: self
                .squads
                .values()
                .filter(|s| s.owner == player && s.models > 0)
                .filter_map(|s| Some((s.id, self.rack_walk_of(s.id)?)))
                .map(|(id, weapon)| (id, self.squad_upgrade_price(player, weapon).1))
                .collect(),
            aid: self.m85_aid(player),
            fires: self
                .fire_zones
                .iter()
                .filter(|f| self.is_point_visible_to_team(team, f.x, f.z))
                .map(|f| BurningGround {
                    x: f.x,
                    z: f.z,
                    radius: f.radius,
                    secs_left: f.ttl_ticks as f32 / SIM_TICK_HZ as f32,
                })
                .collect(),
        }
    }
}

/// An enemy seen this recently (ticks) is still about where he was.
const IN_SIGHT_TICKS: u64 = SEC;
/// A machine gun answers infantry this near (m), an AT gun vehicles this near.
const MG_CONTACT_M: f32 = 42.0;
const AT_CONTACT_M: f32 = 56.0;
/// A gun is not turned again for this long: setting it up takes most of that.
const TURN_AGAIN_TICKS: u64 = 4 * SEC;
/// A gun sent to a post keeps a post near it (m) for this long.
const POST_TICKS: u64 = 20 * SEC;
const POST_NEAR_M: f32 = 16.0;

fn bearing(from: (f32, f32), to: (f32, f32)) -> f32 {
    (to.0 - from.0).atan2(to.1 - from.1)
}

impl AiM85 {
    /// BUG-534: a standing gun `sq` with an enemy it can shoot at in reach stays where it is:
    /// `Some(None)` when it covers him, `Some(order)` to turn to him, `None` with nobody
    /// there.
    ///
    /// An idle machine gun was sent to its post, stopped a second later because an enemy was
    /// near, was idle again and sent on: it walked a step at a time and never got to fire.
    /// 181 of the 243 machine guns lost in 50 matches died like that.
    pub(crate) fn gun_in_contact(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
    ) -> Option<Option<SimCommand>> {
        let (reach, vehicles) = match sq.role {
            SquadRole::MachineGun => (MG_CONTACT_M, false),
            SquadRole::AtGun => (AT_CONTACT_M, true),
            _ => return None,
        };
        let pose = obs.m85.guns.iter().find(|g| g.squad == sq.id)?;
        let at = (sq.x, sq.z);
        let foes: Vec<(f32, f32, f32)> = obs
            .enemies
            .iter()
            .filter(|e| e.ticks_since_seen <= IN_SIGHT_TICKS && e.models > 0)
            .filter(|e| e.role.is_vehicle() == vehicles)
            .map(|e| {
                let d = dist_sq(e.x, e.z, sq.x, sq.z).sqrt();
                (d, bearing(at, (e.x, e.z)), foe_strength(e))
            })
            .filter(|f| f.0 <= reach)
            .collect();
        let nearest = foes.iter().map(|f| f.0).fold(f32::MAX, f32::min);
        if nearest > reach {
            return None;
        }
        let arc = (pose.half_arc - 0.1).max(0.2);
        let covered = |yaw: f32| {
            foes.iter()
                .filter(move |f| wrap_angle(f.1 - yaw).abs() <= arc)
                .map(|f| f.0)
                .fold(f32::MAX, f32::min)
        };
        let now = covered(pose.facing);
        if now <= nearest * 1.4 + 3.0 {
            return Some(None);
        }
        if self
            .turned
            .get(&sq.id)
            .is_some_and(|t| obs.tick.saturating_sub(*t) < TURN_AGAIN_TICKS)
        {
            return Some(None);
        }
        // The way that covers most of them, the near ones first.
        let worth = |yaw: f32| -> f32 {
            foes.iter()
                .filter(|f| wrap_angle(f.1 - yaw).abs() <= arc)
                .map(|f| f.2 / (f.0 + 8.0))
                .sum()
        };
        let yaw = foes
            .iter()
            .filter(|f| covered(f.1) <= nearest * 1.4 + 3.0)
            .max_by(|a, b| worth(a.1).total_cmp(&worth(b.1)).then(b.1.total_cmp(&a.1)))
            .map(|f| f.1)?;
        self.turned.insert(sq.id, obs.tick);
        Some(Some(SimCommand::Move {
            squad_id: sq.id,
            x: sq.x,
            z: sq.z,
            facing: Some(yaw),
        }))
    }

    /// Whether the order `cmd` would send gun `sq` to the post it stands on already, looking
    /// about the right way, or pull it off a post it just took for another one beside it.
    pub(crate) fn on_post(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        cmd: &SimCommand,
    ) -> bool {
        let SimCommand::Move {
            x,
            z,
            facing: Some(face),
            ..
        } = cmd
        else {
            return false;
        };
        let Some(pose) = obs.m85.guns.iter().find(|g| g.squad == sq.id) else {
            return false;
        };
        let d = dist_sq(*x, *z, sq.x, sq.z).sqrt();
        let looks = wrap_angle(face - pose.facing).abs() <= pose.half_arc * 0.7;
        let fresh = self
            .posted
            .get(&sq.id)
            .is_some_and(|t| obs.tick.saturating_sub(*t) < POST_TICKS);
        if looks && (d <= 6.0 || (fresh && d <= POST_NEAR_M)) {
            return true;
        }
        self.posted.insert(sq.id, obs.tick);
        false
    }

    /// BUG-535: a squad that is losing its fight goes home while it still can.
    ///
    /// Guns were left at one man, others at two or at 32% of their health: of 137 machine gun
    /// crews killed on their way home the average one set out with a quarter of its health and
    /// was dead three seconds later.
    pub(crate) fn breaks_off(&self, obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
        if sq.role.is_vehicle()
            || dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= 30.0 * 30.0
            || !(sq.in_combat || sq.suppression > 0.05)
        {
            return false;
        }
        let crew = sq.role.is_team_weapon();
        if crew && !obs.m85.guns.iter().any(|g| g.squad == sq.id && g.retreats) {
            return false;
        }
        let (mut foe, mut close) = (0.0f32, f32::MAX);
        for e in &obs.enemies {
            let d = dist_sq(e.x, e.z, sq.x, sq.z).sqrt();
            if e.ticks_since_seen <= 2 * SEC && d <= 40.0 {
                foe += foe_strength(e);
                if !e.role.is_vehicle() && !e.role.is_team_weapon() {
                    close = close.min(d);
                }
            }
        }
        if foe <= 0.0 {
            return false;
        }
        let ours: f32 = obs
            .own_squads
            .iter()
            .filter(|s| !s.retreating && dist_sq(s.x, s.z, sq.x, sq.z) <= 24.0 * 24.0)
            .map(strength)
            .sum();
        let odds = foe / ours.max(0.1);
        if crew {
            // Half the crew gone with a fight on, or riflemen on top of the gun.
            let low = sq.hp_ratio < 0.5 || sq.models * 2 <= sq.max_models;
            (low && odds > 0.6) || (close < 10.0 && odds > 1.2)
        } else {
            // Retreats at higher health, or already at bad odds, lost more than they saved.
            sq.hp_ratio < 0.4 && odds > 0.8
        }
    }
}

// ---------------------------------------------------------------- BUG-533 and BUG-536

/// One weapon a squad can be given: what its card offers, or what stands in the racks of its
/// base for it.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ArmsOffer {
    pub squad: SquadId,
    pub upgrade: SquadUpgrade,
    pub munitions: f32,
    /// How far (m) the squad is from the racks; 0 when it only needs the order.
    pub away: f32,
    /// The squad holds one like it already.
    pub second: bool,
}

impl SimWorld {
    fn m85_arms(&self, player: PlayerId) -> Vec<ArmsOffer> {
        let Some(p) = self.players.get(player as usize) else {
            return Vec::new();
        };
        let racks: &[SquadUpgrade] = match p.faction {
            Faction::British if p.unlocked_weapon_racks => {
                &[SquadUpgrade::Bren, SquadUpgrade::Piat]
            }
            Faction::UsForces if p.faction_techs.contains(&FactionTech::UsfWeaponRacks) => {
                &[SquadUpgrade::Bar, SquadUpgrade::Bazooka]
            }
            _ => &[],
        };
        let mut out = Vec::new();
        for sq in self.squads.values() {
            if sq.owner != player || sq.models == 0 || sq.retreating {
                continue;
            }
            let here = self.squad_available_upgrades(sq.id);
            let offer = |upgrade: SquadUpgrade, away: f32| ArmsOffer {
                squad: sq.id,
                upgrade,
                munitions: self.squad_upgrade_price(player, upgrade).1,
                away,
                second: sq.has_upgrade(upgrade),
            };
            out.extend(here.iter().map(|&u| offer(u, 0.0)));
            if sq.role != SquadRole::LineInfantry
                || sq.pending_upgrade.is_some()
                || !sq.has_free_weapon_slot()
            {
                continue;
            }
            let away = dist_sq(sq.x, sq.z, p.hq_x, p.hq_z).sqrt().max(1.0);
            out.extend(
                racks
                    .iter()
                    .filter(|u| !here.contains(u))
                    .map(|&u| offer(u, away)),
            );
        }
        out
    }
}

/// Whether the off-map strike `card` lays nothing but smoke.
pub(crate) fn only_smoke(card: &DoctrineAbility) -> bool {
    if card.is_smoke_plane_run() {
        return true;
    }
    let book = crate::m85_indirect::offline_book();
    book.strikes.get(card.rgd_path).is_some_and(|b| {
        !b.groups.is_empty()
            && b.groups.iter().all(|g| {
                book.shells
                    .get(&g.weapon)
                    .is_some_and(|s| s.cycle.damage <= 0.0 && s.smoke_secs > 0.0)
            })
    })
}

/// A squad is not offered another weapon for this long: the last one is being fitted, or it
/// is on its way to the racks.
const ARM_AGAIN_TICKS: u64 = 20 * SEC;
/// Squads this near (m) to the base go and fetch a weapon.
const RACK_WALK_M: f32 = 45.0;
/// How much later a squad's second weapon of a kind comes than another squad's first.
const SECOND_WEAPON: f32 = 0.15;

impl AiM85 {
    /// Munitions that are not there for anything but the next weapon.
    pub(crate) fn saving(&self) -> f32 {
        self.saving
    }

    /// BUG-533: the next weapon for a squad, an LMG or assault rifles first, an anti-tank
    /// weapon when enemy `armor` was seen and too few squads carry one.
    ///
    /// The old rule wrote a squad down as armed whether the order was carried out or not, and
    /// US and British squads can only be armed at the racks: not one of them ever was. The
    /// munitions went into smoke cards, buffs and grenades instead.
    ///
    /// The second value tells whether the squad has to walk to a rack for it, which no `busy`
    /// one is sent to.
    pub(crate) fn arm(
        &mut self,
        obs: &PlayerObservation,
        armor: usize,
        busy: &dyn Fn(u32) -> bool,
    ) -> Option<(SimCommand, bool)> {
        use SquadUpgrade as U;
        self.saving = 0.0;
        let hunters = obs.m66.anti_tank.len();
        let rank = |o: &ArmsOffer, sq: &ObservedSquad| -> f32 {
            let line = if sq.role == SquadRole::Pioneer {
                0.4
            } else {
                1.0
            };
            match o.upgrade {
                U::Mg42Lmg | U::Stg44 | U::Bar | U::Bren | U::Dp28 => line,
                U::SevenMan | U::QuadFifty => 0.8,
                U::Ptrs | U::Panzerschreck | U::Bazooka | U::Piat => {
                    if armor > hunters {
                        1.3 * line
                    } else {
                        0.0
                    }
                }
                // BUG-558: one an army, once the enemy sits in a house; the squad nearest to
                // it gets it.
                U::Flamethrower if obs.m85.flamers.is_empty() => obs
                    .enemies
                    .iter()
                    .filter(|e| sits_in_house(e))
                    .map(|e| dist_sq(e.x, e.z, sq.x, sq.z).sqrt())
                    .min_by(f32::total_cmp)
                    .map_or(0.0, |d| 1.05 - d / 2000.0),
                U::Flamethrower | U::MineSweeper | U::AmbushCamo => 0.0,
            }
        };
        let best = obs
            .m85
            .arms
            .iter()
            .filter_map(|o| {
                let sq = own(obs, o.squad)?;
                let fresh = self
                    .armed
                    .get(&o.squad)
                    .is_some_and(|t| obs.tick.saturating_sub(*t) < ARM_AGAIN_TICKS);
                if fresh || sq.retreating || o.away > 0.0 && busy(o.squad) {
                    return None;
                }
                let r = rank(o, sq);
                // Every squad gets its first weapon before one gets its second.
                let later = if o.second { SECOND_WEAPON } else { 0.0 };
                (r > 0.0).then_some((r - later - o.away / 1000.0, o, sq))
            })
            .max_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then(b.1.squad.cmp(&a.1.squad))
                    .then(b.1.upgrade.label().cmp(a.1.upgrade.label()))
            });
        let (_, offer, sq) = best?;
        self.saving = offer.munitions;
        if obs.resources.munitions < offer.munitions + 5.0 {
            return None;
        }
        if offer.away > 0.0 {
            // British squads walk to the rack by themselves; US squads are armed when they
            // are home anyway.
            if obs.faction != Some(Faction::British) || offer.away > RACK_WALK_M || sq.in_combat {
                return None;
            }
        }
        self.saving = 0.0;
        self.armed.insert(offer.squad, obs.tick);
        let order = SimCommand::UpgradeSquad {
            squad_id: offer.squad,
            upgrade: offer.upgrade,
        };
        Some((order, offer.away > 0.0))
    }

    /// BUG-533: the research that opens the weapon racks (or puts Molotovs and anti-tank
    /// grenades into Soviet hands) comes right after the first post, not after the tanks.
    pub(crate) fn side_tech(&self, obs: &PlayerObservation, army: Faction) -> Option<SimCommand> {
        use BuildingTech as T;
        // Medics first: a squad comes home thirteen times in twenty minutes, and the men who
        // lived went back to the front with their wounds.
        let wanted: &[T] = match army {
            Faction::Soviet => &[T::SovietFieldInfirmary, T::SovietGrenadePackage],
            Faction::Okw => &[T::OkwBattlegroupMedics],
            Faction::UsForces => &[T::UsfWeaponRacks],
            Faction::British => &[T::BritishWeaponRacks],
            Faction::Wehrmacht => return None,
        };
        let line = obs
            .own_squads
            .iter()
            .filter(|s| {
                s.role == SquadRole::LineInfantry
                    || self.officers
                        && army == Faction::UsForces
                        && s.role == SquadRole::EliteInfantry
            })
            .count();
        let post = army == Faction::Soviet
            || obs.built_structures.contains(&BuildingKind::Barracks)
            // Milestone 86: the Captain's post will do as well as the Lieutenant's.
            || self.officers
                && army == Faction::UsForces
                && obs.built_structures.contains(&BuildingKind::SupportDepot);
        if !post
            || line < 3
            || !obs.building_techs_researching.is_empty()
            || !obs.faction_techs_researching.is_empty()
        {
            return None;
        }
        let tech = *wanted.iter().find(|t| !obs.building_techs.contains(t))?;
        let (mp, _, fuel) = tech.cost();
        let ready = obs.building_techs_available.contains(&tech)
            && obs.resources.manpower >= mp + 40.0
            && obs.resources.fuel >= fuel;
        ready.then_some(SimCommand::ResearchBuildingTech { tech })
    }

    /// Where shells that take some seconds to fall do the most harm: the middle of the
    /// strongest group of enemies that have stood still for a while, with nobody of ours
    /// near. Returns the spot and what stands there ([`foe_strength`]).
    pub(crate) fn still_target(
        &self,
        obs: &PlayerObservation,
        radius: f32,
    ) -> Option<(f32, f32, f32)> {
        let still = |e: &&ObservedEnemy| {
            e.ticks_since_seen <= 2 * SEC
                && self
                    .stands
                    .get(&e.squad_id)
                    .is_some_and(|s| obs.tick.saturating_sub(s.since) >= 3 * SEC)
        };
        let clear = |x: f32, z: f32| {
            let near = (radius + 12.0) * (radius + 12.0);
            !obs.own_squads
                .iter()
                .any(|o| dist_sq(o.x, o.z, x, z) <= near)
                && !obs
                    .m71
                    .allies
                    .iter()
                    .any(|a| dist_sq(a.x, a.z, x, z) <= near)
        };
        obs.enemies
            .iter()
            .filter(still)
            .filter(|e| clear(e.x, e.z))
            .map(|e| {
                let worth: f32 = obs
                    .enemies
                    .iter()
                    .filter(still)
                    .filter(|o| dist_sq(o.x, o.z, e.x, e.z) <= radius * radius)
                    .map(foe_strength)
                    .sum();
                (worth, e)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.squad_id.cmp(&a.1.squad_id)))
            .map(|(worth, e)| (e.x, e.z, worth))
    }
}

// ---------------------------------------------------------------------------- BUG-547

/// Retail squad upgrade that lets an Infantry Section call the 25-pounders at the base.
const FLARES: &str = "tommy_pyrotechnics_supplies";
/// A spot that was shelled is worth half for this long.
const SHELLED_TICKS: u64 = 12 * SEC;
/// What a dot on the minimap that stands still is worth: some squad, or a gun.
const DOT_WORTH: f32 = 1.0;
/// The 25-pounders are called on this much enemy strength (a machine gun that has settled).
const BASE_BARRAGE_WORTH: f32 = 1.5;

impl SimWorld {
    fn m85_base_guns(&self, player: PlayerId) -> Option<BaseGuns> {
        use crate::BaseArtilleryMode::HighExplosive;
        let p = self.players.get(player as usize)?;
        if p.faction != Faction::British
            || !crate::m56::british_post_standing(
                self,
                player,
                crate::BaseModuleKind::BritishPlatoonPost,
            )
            || self.base_artillery_cooldown(player, HighExplosive) > 0.0
        {
            return None;
        }
        let flares = |s: &crate::Squad| {
            let kit = self.squad_kit(s)?;
            let u = self.effective_upgrade(player, kit.upgrade(FLARES)?);
            let open = !Self::kit_upgrade_hidden(s, kit, &u)
                && self
                    .upgrade_lock(s, kit, &u)
                    .is_none_or(|l| l == crate::UpgradeLockReason::Resources);
            open.then_some(u.cost_mun)
        };
        let offers: Vec<(SquadId, f32)> = self
            .squads
            .values()
            .filter(|s| s.owner == player && s.models > 0 && !s.retreating)
            .filter_map(|s| Some((s.id, flares(s)?)))
            .collect();
        let carried = self.squads.values().any(|s| {
            let fitting = || self.m23.squads.get(&s.id)?.pending_kit_upgrade.as_ref();
            s.owner == player
                && s.models > 0
                && (s.installed_upgrades.iter().any(|u| u == FLARES)
                    || fitting().is_some_and(|p| p.0 == FLARES))
        });
        Some(BaseGuns {
            carried,
            spotters: crate::m56::british_he_spotters(self, player)
                .iter()
                .map(|s| (s.x, s.z, s.range_m))
                .collect(),
            flares: offers.first().map_or(0.0, |o| o.1),
            candidates: offers.into_iter().map(|o| o.0).collect(),
        })
    }
}

impl AiM85 {
    /// BUG-547: what a battery shells. Shells need two to nine seconds to fall, so what counts
    /// is what stands still: machine guns, anti-tank guns, enemy mortars, men in a house or
    /// behind cover, and the more of them close together the better. Nothing within reach of
    /// the blast may be ours or a teammate's.
    ///
    /// The old rule took the nearest gun or house whoever stood beside it, or the thickest
    /// knot of men on the move, looked only at its own squads and not at the teammates', and
    /// let two mortars plough the same spot.
    pub(crate) fn shell_target(
        &self,
        obs: &PlayerObservation,
        reach: &dyn Fn(f32, f32) -> bool,
        spread: f32,
        pinned: Option<(f32, f32)>,
    ) -> Option<(f32, f32, f32)> {
        let tick = obs.tick;
        let worth = |e: &ObservedEnemy| -> f32 {
            let gun = matches!(
                e.role,
                SquadRole::MachineGun | SquadRole::AtGun | SquadRole::Mortar
            );
            let stood = self
                .stands
                .get(&e.squad_id)
                .map_or(0, |s| s.seen.saturating_sub(s.since));
            let settled = stood >= 3 * SEC || e.garrisoned;
            let sure = if settled && e.ticks_since_seen <= if gun { 10 * SEC } else { 2 * SEC } {
                1.0
            } else if e.ticks_since_seen <= SEC {
                0.25
            } else {
                0.0
            };
            let kind = match e.role {
                SquadRole::Mortar => 1.9,
                SquadRole::MachineGun | SquadRole::AtGun => 1.6,
                SquadRole::RocketArtillery => 1.2,
                r if r.is_vehicle() => 0.1,
                _ => (e.models as f32 / 4.0).clamp(0.25, 1.25),
            };
            let pins = pinned.is_some_and(|(x, z)| dist_sq(e.x, e.z, x, z) <= 4.0);
            sure * (kind + if e.garrisoned { 0.4 } else { 0.0 } + if pins { 1.0 } else { 0.0 })
        };
        let near = (spread + 6.0) * (spread + 6.0);
        let clear = |x: f32, z: f32| {
            !obs.own_squads
                .iter()
                .any(|o| dist_sq(o.x, o.z, x, z) <= near)
                && !obs
                    .m71
                    .allies
                    .iter()
                    .any(|a| dist_sq(a.x, a.z, x, z) <= near)
        };
        // Milestone 86: and the dots on the minimap that nobody has a name for.
        let targets: Vec<(f32, f32, f32, SquadId)> = (obs.enemies.iter())
            .map(|e| (e.x, e.z, worth(e), e.squad_id))
            .chain((self.dots.iter()).map(|d| (d.0, d.1, DOT_WORTH, SquadId::MAX)))
            .filter(|t| t.2 > 0.0)
            .collect();
        targets
            .iter()
            .filter(|t| reach(t.0, t.1) && clear(t.0, t.1))
            .map(|t| {
                let sum: f32 = targets
                    .iter()
                    .filter(|o| dist_sq(o.0, o.1, t.0, t.1) <= spread * spread)
                    .map(|o| o.2)
                    .sum();
                let again = self.shelled.iter().any(|(x, z, at)| {
                    tick.saturating_sub(*at) < SHELLED_TICKS
                        && dist_sq(*x, *z, t.0, t.1) <= spread * spread
                });
                (if again { sum * 0.5 } else { sum }, t)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.3.cmp(&a.1.3)))
            .map(|(sum, t)| (t.0, t.1, sum))
    }

    pub(crate) fn note_shelled(&mut self, tick: u64, x: f32, z: f32) {
        self.shelled
            .retain(|(_, _, t)| tick.saturating_sub(*t) < SHELLED_TICKS);
        self.shelled.push((x, z, tick));
    }

    /// BUG-547: the British base artillery. One Infantry Section carries the flares, and the
    /// 25-pounders are called on a machine gun, a house or a group that has settled.
    pub(crate) fn base_barrage(&mut self, obs: &PlayerObservation) -> Option<SimCommand> {
        let guns = obs.m85.base_guns.as_ref()?;
        let spare = obs.resources.munitions - self.saving;
        if guns.spotters.is_empty() {
            let line = obs
                .own_squads
                .iter()
                .filter(|s| s.role == SquadRole::LineInfantry)
                .count();
            if guns.carried || line < 3 || spare < guns.flares + 10.0 {
                return None;
            }
            return obs
                .own_squads
                .iter()
                .filter(|s| guns.candidates.contains(&s.id) && !s.retreating && !s.in_combat)
                .max_by(|a, b| a.hp_ratio.total_cmp(&b.hp_ratio).then(b.id.cmp(&a.id)))
                .map(|s| SimCommand::PurchaseSquadKitUpgrade {
                    squad_id: s.id,
                    upgrade_stem: FLARES.to_string(),
                });
        }
        let (cost, ..) =
            crate::m22::base_artillery_mission(crate::BaseArtilleryMode::HighExplosive);
        if spare < cost + 5.0 {
            return None;
        }
        let reach = |x: f32, z: f32| {
            guns.spotters
                .iter()
                .any(|(sx, sz, r)| dist_sq(*sx, *sz, x, z) <= (r - 1.0) * (r - 1.0))
        };
        let (x, z, sum) = self.shell_target(obs, &reach, 12.0, None)?;
        if sum < BASE_BARRAGE_WORTH {
            return None;
        }
        self.note_shelled(obs.tick, x, z);
        Some(SimCommand::FireBaseArtillery {
            mode: crate::BaseArtilleryMode::HighExplosive,
            x,
            z,
        })
    }
}

// ---------------------------------------------------------------------------- BUG-538

/// What there is in the player's own base to mend wounded squads.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AidView {
    /// Medics work there or will soon: an upgrade under way, a bunker going up, an ambulance.
    pub medics: bool,
    /// A finished bunker (British: Forward Assembly) in the base that can take medics.
    pub station: Option<u32>,
    /// Open ground beside the yard where squads muster, and the way it looks: for a medical
    /// bunker, or for the ambulance to stand on.
    pub site: Option<(f32, f32, f32)>,
    /// An ambulance that stands with its heal area switched off.
    pub asleep: Option<SquadId>,
}

/// A station this near (m) to the HQ mends the squads that muster before it.
const AID_HOME_M: f32 = 30.0;
/// Where it is looked for, metres to the side of the HQ and before it.
const AID_SIDES_M: [f32; 6] = [13.0, -13.0, 15.0, -15.0, 17.5, -17.5];
const AID_FORWARD_M: [f32; 4] = [11.0, 8.0, 14.0, 17.0];

impl SimWorld {
    fn m85_aid(&self, player: PlayerId) -> AidView {
        let mut out = AidView::default();
        let Some(p) = self.players.get(player as usize) else {
            return out;
        };
        let home = |x: f32, z: f32| dist_sq(x, z, p.hq_x, p.hq_z) <= AID_HOME_M * AID_HOME_M;
        match p.faction {
            Faction::Wehrmacht | Faction::British => {
                for d in &self.field_defenses {
                    if d.owner != player || d.destroyed || !home(d.x, d.z) {
                        continue;
                    }
                    if p.faction == Faction::British {
                        if !self.is_forward_assembly(d.id) {
                            continue;
                        }
                        match self.forward_assembly_status(d.id).upgrade {
                            Some(u) => {
                                out.medics |= u == crate::ForwardAssemblyUpgrade::MedicStation;
                            }
                            None if d.build_progress >= 0.999 => out.station = Some(d.id),
                            None => out.medics = true,
                        }
                    } else if d.kind == FieldDefenseKind::Bunker {
                        let medic = BunkerUpgrade::Medic;
                        if self.bunker_upgrade_status(d.id).upgrade == medic
                            || (d.build_progress < 0.999
                                && self.bunker_upgrades_offered(d.id).contains(&medic))
                        {
                            out.medics = true;
                        } else if self.bunker_upgrade_available(player, d.id, medic) {
                            out.station = Some(d.id);
                        }
                    }
                }
                if out.medics || out.station.is_some() {
                    return out;
                }
            }
            Faction::UsForces => {
                for s in self
                    .squads
                    .values()
                    .filter(|s| s.owner == player && s.models > 0 && crate::is_ambulance(s))
                {
                    out.medics = true;
                    let stands =
                        s.target_pos.is_none() && s.waypoints.is_empty() && !s.abandoned_vehicle;
                    if stands && !s.ambulance_heal_active {
                        out.asleep = Some(s.id);
                    }
                }
            }
            Faction::Soviet | Faction::Okw => return out,
        }
        out.site = self.m85_aid_site(player);
        out
    }

    /// Open ground beside the yard before `player`'s HQ, with room to walk round what stands
    /// there.
    fn m85_aid_site(&self, player: PlayerId) -> Option<(f32, f32, f32)> {
        let hq = self
            .buildings
            .iter()
            .find(|b| b.owner == player && b.kind == BuildingKind::Hq)?;
        let (fx, fz) = (hq.yaw.sin(), hq.yaw.cos());
        let discs = self.structure_footprints();
        let radius = crate::building_obstacle_radius(BuildingKind::BaseBunker);
        let infantry = crate::NavAgent::Infantry;
        AID_FORWARD_M
            .iter()
            .flat_map(|fwd| AID_SIDES_M.iter().map(move |side| (*side, *fwd)))
            .map(|(side, fwd)| (hq.x + fz * side + fx * fwd, hq.z - fx * side + fz * fwd))
            .find(|&(x, z)| {
                !crate::motion_blocked(&self.nav, &discs, x, z, radius + 2.5, infantry)
                    && (0..12).all(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 12.0;
                        let (px, pz) = (x + a.sin() * (radius + 1.5), z + a.cos() * (radius + 1.5));
                        !self.nav.is_blocked_world_for(px, pz, infantry)
                    })
                    && !self
                        .field_defenses
                        .iter()
                        .any(|d| !d.destroyed && dist_sq(d.x, d.z, x, z) < 36.0)
            })
            .map(|(x, z)| (x, z, hq.yaw))
    }
}

/// What [`AiM85::healing`] wants of this think.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Aid {
    Order(SimCommand),
    /// Nothing else is bought until the manpower is there.
    Save,
}

/// Manpower that stays in the bank for the squads coming home.
const AID_RESERVE_MP: f32 = 30.0;
/// Medics come after the opening, with three line squads out.
const AID_FROM_TICKS: u64 = 240 * SEC;
/// An aid order is not given again for this long: it is being trained or built.
const AID_AGAIN_TICKS: u64 = 60 * SEC;

impl AiM85 {
    /// BUG-538: medics for the three armies whose HQ research has none. A squad comes home
    /// some thirteen times in twenty minutes; without medics it went back out with four
    /// fifths of its health.
    pub(crate) fn healing(&mut self, obs: &PlayerObservation, army: Faction) -> Option<Aid> {
        let aid = obs.m85.aid;
        if aid.medics {
            return None;
        }
        if let Some(id) = aid.station {
            return (obs.resources.munitions >= MEDICS_MUN).then_some(Aid::Order(
                SimCommand::UpgradeBunker {
                    defense_id: id,
                    upgrade: BunkerUpgrade::Medic,
                },
            ));
        }
        // BUG-623 (M86): the officers of the US Forces come with their tiers and take the place
        // of the third rifle squad, so in every other match no ambulance ever came, and the
        // hurt squads stood in the yard waiting for it: 13% of all the time, other armies 3%.
        let officers = self.officers && army == Faction::UsForces;
        let line = obs
            .own_squads
            .iter()
            .filter(|s| {
                s.role == SquadRole::LineInfantry || officers && s.role == SquadRole::EliteInfantry
            })
            .count();
        if line < 3
            || obs.tick < AID_FROM_TICKS
            || self
                .aid_at
                .is_some_and(|t| obs.tick.saturating_sub(t) < AID_AGAIN_TICKS)
        {
            return None;
        }
        let (x, z, yaw) = aid.site?;
        let builder = || {
            obs.own_squads
                .iter()
                .filter(|s| {
                    s.role == SquadRole::Pioneer
                        && !s.retreating
                        && !s.garrisoned
                        && !s.in_combat
                        && s.hp_ratio > 0.4
                        && matches!(s.order, crate::OrderKind::None)
                })
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, x, z)
                        .total_cmp(&dist_sq(b.x, b.z, x, z))
                        .then(a.id.cmp(&b.id))
                })
                .map(|s| s.id)
        };
        let (price, fuel, order) = match army {
            Faction::UsForces => (
                250.0,
                10.0,
                SimCommand::ProduceRetail {
                    sbps: AMBULANCE.to_string(),
                },
            ),
            Faction::Wehrmacht => (
                150.0,
                0.0,
                SimCommand::BuildFieldDefense {
                    squad_id: builder()?,
                    kind: FieldDefenseKind::Bunker,
                    x,
                    z,
                    yaw,
                },
            ),
            Faction::British if obs.built_structures.contains(&BuildingKind::Barracks) => (
                FORWARD_ASSEMBLY_MP,
                0.0,
                SimCommand::BuildRetailConstruction {
                    squad_id: builder()?,
                    ebp: FORWARD_ASSEMBLY.to_string(),
                    x,
                    z,
                    yaw,
                },
            ),
            _ => return None,
        };
        if obs.resources.fuel < fuel {
            return None;
        }
        if obs.resources.manpower < price + AID_RESERVE_MP {
            return Some(Aid::Save);
        }
        self.aid_at = Some(obs.tick);
        Some(Aid::Order(order))
    }
}

/// BUG-538: the ambulance stands beside the yard where the squads come home and nowhere
/// else. The rules for idle units took it for an armed half-track and sent it to the
/// front with an attack-move: 51 of 76 were lost.
pub(crate) fn park_ambulances(obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
    for sq in obs.own_squads.iter().filter(|s| s.ambulance) {
        cmds.retain(|c| c.squad_id() != Some(sq.id));
        let Some((x, z, yaw)) = obs.m85.aid.site else {
            continue;
        };
        let home = dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= AMBULANCE_HOME_M * AMBULANCE_HOME_M;
        let astray = !matches!(sq.order, crate::OrderKind::None);
        if !sq.retreating && ((sq.idle && !home) || astray) {
            cmds.push(SimCommand::Move {
                squad_id: sq.id,
                x,
                z,
                facing: Some(yaw),
            });
        } else if obs.m85.aid.asleep == Some(sq.id) {
            // A drive switches the heal area off; nobody ever switched it on again.
            cmds.push(SimCommand::ToggleAmbulanceHeal { squad_id: sq.id });
        }
    }
}

/// The British field headquarters that takes medics, its price, and that of the medics (the
/// same in a Wehrmacht bunker).
const FORWARD_ASSEMBLY: &str = "brit_forward_hq_mp";
const FORWARD_ASSEMBLY_MP: f32 = 200.0;
const MEDICS_MUN: f32 = 60.0;

/// The US Forces WC54, and how near (m) to the HQ it is at home.
const AMBULANCE: &str = "dodge_wc51_ambulance_squad_mp";
const AMBULANCE_HOME_M: f32 = 24.0;

// ---------------------------------------------------------------------------- what to build

/// BUG-537: line squads come before the second squad of engineers, until there is a tank to
/// repair: engineers in the front line lost every fight they got into (BUG-541).
pub(crate) const LINE_BEFORE_ENGINEERS: usize = 5;
/// BUG-537: before enemy armour is seen the first anti-tank gun waits for this second of the
/// match. It came at minute six and stood about until the first vehicle in minute fourteen.
pub(crate) const FIRST_AT_GUN_SECS: u64 = 720;

/// BUG-537: the order in which an army of level 10+ builds its tiers. The Soviet Barracks
/// (tier one) went up in every match and never trained anybody: Conscripts come from the
/// HQ, and tier three needs only one of the two early buildings.
///
/// BUG-609: the Oberkommando West sends its first truck out for the Mechanized headquarters
/// and the Luchs, the second for the Panzer headquarters, and has its medics and infantry guns
/// last. With these first it had its light tank six minutes later and won 38% of 480 matches
/// against the other armies; so it wins 51%.
pub(crate) fn own_path(army: Faction) -> Vec<TechStep> {
    let mut path = crate::ai::tech_path(army);
    let barracks = TechStep::Build(BuildingKind::Barracks);
    match army {
        Faction::Soviet => path.retain(|s| *s != barracks),
        Faction::Okw => path.sort_by_key(|s| *s == barracks),
        _ => {}
    }
    path
}

impl AiM85 {
    pub(crate) fn tech_path(&self, army: Faction) -> Vec<TechStep> {
        self.path.clone().unwrap_or_else(|| own_path(army))
    }
}

// ---------------------------------------------------------------------------- BUG-546

/// A vehicle on its way back for repairs.
#[derive(Debug, Clone, Copy)]
struct Mend {
    /// Its best health since it turned back, and when that last rose.
    best: f32,
    since: u64,
    /// Which way it was sent last, and whether backwards.
    gear: Option<(f32, bool)>,
    /// When an enemy was last near it.
    foe_at: Option<u64>,
    /// Nobody mended it: its health when it went back to the front as it was.
    released: Option<f32>,
}

/// With nobody near for this long, and more than this far (m) from home, a vehicle that backs
/// out turns round. It backs at 78% of its speed, and turning round takes it four to eight
/// seconds: on a shorter way it is home sooner in reverse.
const TURN_ROUND_TICKS: u64 = 8 * SEC;
const TURN_ROUND_M: f32 = 100.0;

impl Mend {
    fn new(best: f32, tick: u64) -> Self {
        Self {
            best,
            since: tick,
            gear: None,
            foe_at: None,
            released: None,
        }
    }

    /// BUG-598: whether it drives `way` backwards, with `left` metres to go. `foe_behind`: the
    /// nearest enemy stands at the other end of it.
    ///
    /// That alone was the rule, and it changed with every enemy who came into sight or went
    /// out of it, every few seconds, while a hull needs up to nine to turn round. A Luchs at
    /// The Steppes and an SU-76M at Red Ball Express, both with less than half their health,
    /// swung to and fro on one spot for 21 s. Now a vehicle leaves the way its hull points,
    /// and keeps the gear until its way turns back on itself or nobody is about any more.
    fn backs(
        &mut self,
        way: f32,
        left: f32,
        nose: Option<f32>,
        foe_behind: bool,
        tick: u64,
    ) -> bool {
        let quiet = self
            .foe_at
            .is_none_or(|t| tick.saturating_sub(t) >= TURN_ROUND_TICKS);
        let turns_round = quiet && left > TURN_ROUND_M;
        let right_angle = std::f32::consts::FRAC_PI_2;
        let held = self
            .gear
            .filter(|(last, _)| wrap_angle(way - last).abs() <= right_angle);
        let backs = match held {
            Some((_, backs)) => backs,
            None => {
                let tail_first =
                    nose.map_or(foe_behind, |n| wrap_angle(n - way).abs() > right_angle);
                tail_first && (foe_behind || quiet)
            }
        } && !turns_round;
        self.gear = Some((way, backs));
        backs
    }
}

/// A vehicle with less health than this goes back for repairs ...
const VEHICLE_HOME_HP: f32 = 0.55;
/// ... and returns with this much, or when nobody mended it for [`UNMENDED_SECS`] and it has
/// [`UNMENDED_HP`] left. Then it comes home again once it has lost [`UNMENDED_LOSS`] more.
const VEHICLE_FIT_HP: f32 = 0.9;
const UNMENDED_SECS: u64 = 40;
const UNMENDED_HP: f32 = 0.4;
const UNMENDED_LOSS: f32 = 0.1;
/// Infantry throws anti-tank grenades and fires its rockets inside this distance (m).
const SNARE_REACH_M: f32 = 16.0;
/// Vehicles fight infantry from this far (m), and stay this far from anti-tank guns.
const VEHICLE_STAND_M: f32 = 27.0;
/// Milestone 86: a Kubelwagen has 192 hit points and riflemen shoot half of them off in five
/// seconds at 15 m. It goes home with less than this share of its health, stands off further,
/// backs out earlier, and fights only with a squad this near (m).
const CAR_HOME_HP: f32 = 0.7;
const CAR_STAND_M: f32 = 31.0;
const CAR_SHY_M: f32 = 24.0;
const CAR_COMPANY_M: f32 = 30.0;
/// It takes points up to this share of the way to the enemy's base with nobody hostile this
/// near (m) lately; with its first rank it scouts, and takes only what lies this near (m).
const CAR_DEPTH: f32 = 0.62;
const CAR_CLEAR_M: f32 = 45.0;
const CAR_BY_THE_WAY_M: f32 = 55.0;
const GUN_REACH_M: f32 = 62.0;
/// A vehicle joins fights of its own infantry this near (m).
const VEHICLE_JOIN_M: f32 = 90.0;
/// Orders to a vehicle stand this long unless they changed much.
const DRIVE_AGAIN_TICKS: u64 = 2 * SEC;

/// Where a vehicle was sent last.
#[derive(Debug, Clone, Copy)]
struct Drive {
    at: u64,
    to: (f32, f32),
    /// It was told to go there backwards.
    back: bool,
    /// When an order last turned its hull by more than [`SWING_RAD`].
    turned: Option<u64>,
}

/// Whom a vehicle goes for, and which squad it follows when there is nobody.
#[derive(Debug, Clone, Copy, Default)]
struct Company {
    foe: Option<SquadId>,
    lead: Option<SquadId>,
}

/// BUG-602: an order that takes the hull further round than this is a turn. The next one waits
/// [`TURN_ROUND_TICKS`], unless the vehicle is there or has to get away from somebody.
const SWING_RAD: f32 = 1.05;
/// Nearer to its spot than this (m) a vehicle is as good as there.
const DRIVEN_UP_M: f32 = 4.0;
/// The enemy a vehicle goes for stays the one for this long after he was last seen, and unless
/// another is nearer by this much (m).
const KEEP_FOE_TICKS: u64 = 6 * SEC;
const KEEP_FOE_M: f32 = 10.0;
/// So does the squad it follows (m, see the key there), and a squad that fought in the last
/// ten seconds is still in a fight.
const KEEP_LEAD_M: f32 = 15.0;
const FIGHT_TICKS: u64 = 10 * SEC;

/// How far (m) a hurt vehicle keeps off an enemy: out of his reach.
fn keep_off(role: SquadRole) -> f32 {
    match role {
        SquadRole::AtGun | SquadRole::TankDestroyer => GUN_REACH_M,
        SquadRole::LightTank | SquadRole::AssaultGun => 56.0,
        SquadRole::LineInfantry | SquadRole::EliteInfantry => 42.0,
        _ => 36.0,
    }
}

/// A hurt vehicle drives this far (m) before it looks round again.
const HOME_STRETCH_M: f32 = 26.0;
/// What a stretch right through an enemy's place costs, in radians of detour.
const EXPOSED_COST: f32 = 3.0;
/// A hurt vehicle in the yard gets this far (m) behind the HQ from an enemy this near (m).
const BEHIND_HQ_M: f32 = 18.0;
const YARD_FOE_M: f32 = 42.0;

/// BUG-556: the next stretch of a hurt vehicle's way home, round everybody it has to keep
/// off (`foes`: where, and how far), and whether the nearest of them stands behind it.
/// `before` is where it was sent last: of two ways round it keeps to the one it took.
///
/// It drove straight for home while nobody was within 45 m and backed off from whoever was.
/// With an enemy beside its way home a tank destroyer shuttled between the two, two seconds
/// each way, until he found it.
fn way_home(
    here: (f32, f32),
    hq: (f32, f32),
    foes: &[(f32, f32, f32)],
    before: Option<(f32, f32)>,
) -> ((f32, f32), bool) {
    let gap = |a: (f32, f32), b: (f32, f32)| dist_sq(a.0, a.1, b.0, b.1).sqrt();
    let home = bearing(here, hq);
    let last = before
        .filter(|b| gap(here, *b) > 4.0)
        .map(|b| bearing(here, b));
    let ahead = |way: f32, d: f32| (here.0 + way.sin() * d, here.1 + way.cos() * d);
    let exposed = |way: f32| -> f32 {
        let near =
            |&(x, z, r): &(f32, f32, f32), d: f32| (1.0 - gap(ahead(way, d), (x, z)) / r).max(0.0);
        foes.iter()
            .map(|f| {
                (1..=3)
                    .map(|k| near(f, HOME_STRETCH_M * k as f32 / 3.0))
                    .sum::<f32>()
            })
            .sum()
    };
    let cost = |way: f32| {
        wrap_angle(way - home).abs()
            + 0.3 * last.map_or(0.0, |l| wrap_angle(way - l).abs())
            + EXPOSED_COST * exposed(way)
    };
    let step = std::f32::consts::TAU / 24.0;
    let way = (0..24)
        .map(|k| wrap_angle(home + k as f32 * step))
        .min_by(|a, b| cost(*a).total_cmp(&cost(*b)))
        .unwrap_or(home);
    // Driven backwards the nose stays toward him ([`Mend::backs`]).
    let nearest = foes
        .iter()
        .min_by(|a, b| gap(here, (a.0, a.1)).total_cmp(&gap(here, (b.0, b.1))));
    let behind = nearest.is_some_and(|f| wrap_angle(bearing(here, (f.0, f.1)) - way).abs() > 2.0);
    let left = (gap(here, hq) - 22.0).max(0.0);
    let straight = wrap_angle(way - home).abs() < 0.01;
    let far = if straight { left } else { HOME_STRETCH_M };
    (ahead(way, far), behind)
}

impl TacticalAiController {
    /// BUG-546: the vehicles, from level 10 on.
    ///
    /// Of the vehicles that fell below 55% health one in eight came back mended: they were
    /// told to back off 22 m once in 20 seconds and drove on. 42 of the 54 lost in 50 matches
    /// died alone, most of them with infantry inside 15 m.
    pub(crate) fn m85_vehicles(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
    ) {
        let tick = obs.tick;
        self.m85.escorts.clear();
        self.m85.mending.retain(|id, _| own(obs, *id).is_some());
        self.m85.driven.retain(|id, _| own(obs, *id).is_some());
        self.m85.company.retain(|id, _| own(obs, *id).is_some());
        self.m85
            .fought
            .retain(|_, t| tick.saturating_sub(*t) <= FIGHT_TICKS);
        let fighting = obs.own_squads.iter().filter(|s| s.in_combat);
        self.m85.fought.extend(fighting.map(|s| (s.id, tick)));
        let at = |s: &ObservedSquad| (s.x, s.z);
        let gap = |a: (f32, f32), b: (f32, f32)| dist_sq(a.0, a.1, b.0, b.1).sqrt();
        let (mx, mz) = obs.map_half_extent;
        let within = |(x, z): (f32, f32)| {
            let clip = |v: f32, h: f32| {
                if h > 10.0 {
                    v.clamp(6.0 - h, h - 6.0)
                } else {
                    v
                }
            };
            (clip(x, mx), clip(z, mz))
        };
        for sq in &obs.own_squads {
            if !sq.role.is_vehicle()
                || sq.role.is_team_weapon()
                || sq.role == SquadRole::RocketArtillery
                || sq.ambulance
                || sq.models == 0
                || handled.contains(&sq.id)
            {
                continue;
            }
            let here = at(sq);
            let seen = |e: &&ObservedEnemy| e.models > 0 && e.ticks_since_seen <= 3 * SEC;
            let near = |reach: f32, pick: &dyn Fn(&ObservedEnemy) -> bool| {
                obs.enemies
                    .iter()
                    .filter(seen)
                    .filter(|e| pick(e))
                    .map(|e| (gap(here, (e.x, e.z)), e))
                    .filter(|d| d.0 <= reach)
                    .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.squad_id.cmp(&b.1.squad_id)))
            };
            let light = matches!(sq.role, SquadRole::ScoutVehicle | SquadRole::Halftrack)
                || self.m85.light_hulls(obs, sq.id);
            let hull = obs.m85.hulls.iter().find(|h| h.squad == sq.id);
            // ---- Level 15+: a sudden heavy hit, or the hull nearly gone: smoke, if it has any.
            let was = self
                .vehicle_hp
                .iter()
                .find(|v| v.0 == sq.id)
                .map_or(sq.hp_ratio, |v| v.1);
            if self.skill().strict_front_armor
                && (was - sq.hp_ratio >= 0.12 || (sq.hp_ratio < 0.4 && sq.in_combat))
                && near(56.0, &|_| true).is_some()
                && self.ability_ready(sq.id, ABILITY_VEHICLE_SMOKE, tick)
            {
                cmds.push(SimCommand::PopVehicleSmoke { squad_id: sq.id });
                self.mark_ability(sq.id, ABILITY_VEHICLE_SMOKE, tick);
            }
            // ---- Hurt: home, to the engineers. A Kubelwagen is dead five seconds after it
            // lost its first third (Milestone 86).
            let car = self.m86.nurses_car(obs, sq.id);
            let home_hp = if car { CAR_HOME_HP } else { VEHICLE_HOME_HP };
            if sq.hp_ratio < home_hp {
                self.m85
                    .mending
                    .entry(sq.id)
                    .or_insert(Mend::new(sq.hp_ratio, tick));
            }
            let home = gap(here, obs.hq) <= 34.0;
            let mut mends = false;
            if sq.hp_ratio >= VEHICLE_FIT_HP {
                self.m85.mending.remove(&sq.id);
            } else if let Some(m) = self.m85.mending.get_mut(&sq.id) {
                // Mended a little at the front it has that much more to lose.
                m.released = m.released.map(|was| was.max(sq.hp_ratio));
                let hurt = sq.hp_ratio < home_hp;
                let hurt_again = |was: f32| {
                    sq.hp_ratio < UNMENDED_HP || hurt && sq.hp_ratio <= was - UNMENDED_LOSS
                };
                if m.released.is_some_and(hurt_again) {
                    *m = Mend::new(sq.hp_ratio, tick);
                }
                // What it lost on the way home is mended first.
                m.best = m.best.min(sq.hp_ratio);
                if sq.hp_ratio > m.best + 0.01 {
                    (m.best, m.since) = (sq.hp_ratio, tick);
                } else if !home {
                    m.since = tick;
                }
                let unmended = tick.saturating_sub(m.since) > UNMENDED_SECS * SEC;
                if m.released.is_none() && unmended && sq.hp_ratio >= UNMENDED_HP {
                    m.released = Some(sq.hp_ratio);
                }
                mends = m.released.is_none();
            }
            if mends {
                handled.push(sq.id);
                let foes: Vec<(f32, f32, f32)> = obs
                    .enemies
                    .iter()
                    .filter(seen)
                    .map(|e| (e.x, e.z, keep_off(e.role)))
                    .filter(|f| gap(here, (f.0, f.1)) <= f.2 + HOME_STRETCH_M)
                    .collect();
                if let Some(m) = self.m85.mending.get_mut(&sq.id)
                    && !foes.is_empty()
                {
                    m.foe_at = Some(tick);
                }
                if !self.m85.may_drive(sq.id, tick) {
                    continue;
                }
                let (to, reverse) = if home {
                    // In the yard it waits for the engineers, behind the HQ from somebody who
                    // comes in.
                    let comes_in = foes
                        .iter()
                        .map(|f| (gap(obs.hq, (f.0, f.1)).max(1.0), f))
                        .filter(|(_, f)| gap(here, (f.0, f.1)) <= YARD_FOE_M)
                        .min_by(|a, b| a.0.total_cmp(&b.0));
                    let Some((d, f)) = comes_in else {
                        continue;
                    };
                    let k = BEHIND_HQ_M / d;
                    let spot = (
                        obs.hq.0 + (obs.hq.0 - f.0) * k,
                        obs.hq.1 + (obs.hq.1 - f.1) * k,
                    );
                    if gap(here, spot) <= 8.0 {
                        continue;
                    }
                    (spot, false)
                } else {
                    let before = self.m85.driven.get(&sq.id).map(|d| d.to);
                    let (to, foe_behind) = way_home(here, obs.hq, &foes, before);
                    let nose = hull.map(|h| h.nose);
                    let left = gap(here, obs.hq);
                    let backs = self.m85.mending.get_mut(&sq.id).map_or(foe_behind, |m| {
                        m.backs(bearing(here, to), left, nose, foe_behind, tick)
                    });
                    (to, backs)
                };
                let to = within(to);
                self.m85.sent(sq, hull, to, reverse, tick);
                cmds.push(if reverse {
                    SimCommand::ReverseMove {
                        squad_id: sq.id,
                        x: to.0,
                        z: to.1,
                    }
                } else {
                    SimCommand::Move {
                        squad_id: sq.id,
                        x: to.0,
                        z: to.1,
                        facing: None,
                    }
                });
                continue;
            }
            // ---- Milestone 86: a Kubelwagen takes the ground nobody is on. One that has its
            // rank scouts besides, and keeps out of all the rest.
            let scouts = self.m86.scouts(obs, sq.id);
            let reach = if scouts { CAR_BY_THE_WAY_M } else { f32::MAX };
            if car
                && near(CAR_CLEAR_M, &|e| !obs.m85.fleeing.contains(&e.squad_id)).is_none()
                && let Some(point_id) = self.m85.car_errand(obs, sq, reach)
            {
                handled.push(sq.id);
                let on_way = self
                    .m85
                    .errands
                    .get(&sq.id)
                    .is_some_and(|e| e.0 == point_id);
                let takes = obs.m80.capturing.iter().any(|c| c.squad == sq.id);
                if !takes && (sq.idle || !on_way) {
                    cmds.push(SimCommand::Capture {
                        squad_id: sq.id,
                        point_id,
                    });
                    self.m86.count(crate::ai_ladder::Rule::KubelScout);
                }
                continue;
            }
            if scouts {
                continue;
            }
            // ---- Infantry too close: back out, nose to it.
            let foot = |e: &ObservedEnemy| {
                !e.role.is_vehicle()
                    && !e.role.is_team_weapon()
                    && !e.garrisoned
                    && !obs.m85.fleeing.contains(&e.squad_id)
            };
            if let Some((d, e)) = near(if car { CAR_SHY_M } else { SNARE_REACH_M }, &foot) {
                handled.push(sq.id);
                if self.m85.may_drive(sq.id, tick) {
                    let stand = if car { CAR_STAND_M } else { VEHICLE_STAND_M };
                    let step = (stand + 2.0 - d).clamp(8.0, 18.0);
                    let to = within(kite_point(sq.x, sq.z, e.x, e.z, Some(obs.hq), step, 0.6));
                    self.m85.sent(sq, hull, to, true, tick);
                    cmds.push(SimCommand::ReverseMove {
                        squad_id: sq.id,
                        x: to.0,
                        z: to.1,
                    });
                }
                continue;
            }
            // ---- Light hulls leave the reach of an anti-tank gun.
            let gun = |e: &ObservedEnemy| {
                e.role == SquadRole::AtGun
                    || matches!(
                        e.role,
                        SquadRole::TankDestroyer | SquadRole::LightTank | SquadRole::AssaultGun
                    ) && light
            };
            if light && let Some((d, e)) = near(GUN_REACH_M - 4.0, &gun) {
                handled.push(sq.id);
                if self.m85.may_drive(sq.id, tick) {
                    let step = (GUN_REACH_M - d).clamp(8.0, 24.0);
                    let to = within(kite_point(sq.x, sq.z, e.x, e.z, Some(obs.hq), step, 0.6));
                    self.m85.sent(sq, hull, to, true, tick);
                    cmds.push(SimCommand::ReverseMove {
                        squad_id: sq.id,
                        x: to.0,
                        z: to.1,
                    });
                }
                continue;
            }
            // ---- In a push of level 15+: that has orders for it.
            if self
                .active_push()
                .is_some_and(|p| p.members.contains(&sq.id))
            {
                continue;
            }
            // ---- With the infantry: into its fight, else behind it.
            handled.push(sq.id);
            self.m85.escorts.push(sq.id);
            let line: Vec<&ObservedSquad> = obs
                .own_squads
                .iter()
                .filter(|s| fights_on_foot(s) && s.role != SquadRole::Pioneer)
                .filter(|s| gap(at(s), obs.hq) > 34.0)
                .collect();
            let danger = |x: f32, z: f32| {
                obs.enemies.iter().filter(seen).any(|e| {
                    gun(e)
                        && dist_sq(x, z, e.x, e.z)
                            <= if light {
                                GUN_REACH_M * GUN_REACH_M
                            } else {
                                1600.0
                            }
                })
            };
            // BUG-602: it stays with whom it went for, and with the squad it followed. The
            // nearest enemy in sight and the best squad to follow changed every three seconds.
            let company = self.m85.company.get(&sq.id).copied().unwrap_or_default();
            let target = obs
                .enemies
                .iter()
                .filter(|e| e.models > 0)
                .filter(|e| {
                    let keeps = company.foe == Some(e.squad_id);
                    e.ticks_since_seen <= if keeps { KEEP_FOE_TICKS } else { 2 * SEC }
                })
                .filter(|e| !obs.m85.fleeing.contains(&e.squad_id))
                // The car shoots at whom the squads beside it fight, not on its own account.
                .filter(|_| !car || line.iter().any(|s| gap(at(s), here) <= CAR_COMPANY_M))
                .filter(|e| {
                    let foe = (e.x, e.z);
                    gap(here, foe) <= 36.0
                        || gap(here, foe) <= VEHICLE_JOIN_M
                            && line.iter().any(|s| gap(at(s), foe) <= 40.0)
                })
                .min_by(|a, b| {
                    let key = |e: &ObservedEnemy| {
                        let keeps = company.foe == Some(e.squad_id);
                        gap(here, (e.x, e.z))
                            + if e.role.is_vehicle() && light {
                                60.0
                            } else {
                                0.0
                            }
                            - if keeps { KEEP_FOE_M } else { 0.0 }
                    };
                    key(a).total_cmp(&key(b)).then(a.squad_id.cmp(&b.squad_id))
                });
            let mut lead = company.lead;
            let to = if let Some(e) = target {
                // The side of our own men.
                let friend = line
                    .iter()
                    .filter(|s| gap(at(s), (e.x, e.z)) <= 45.0)
                    .min_by(|a, b| {
                        gap(at(a), here)
                            .total_cmp(&gap(at(b), here))
                            .then(a.id.cmp(&b.id))
                    });
                let from = friend.map_or(here, |s| ((s.x + sq.x) * 0.5, (s.z + sq.z) * 0.5));
                let want = if e.role == SquadRole::AtGun {
                    38.0
                } else if car {
                    CAR_STAND_M
                } else {
                    VEHICLE_STAND_M
                };
                let d = gap(from, (e.x, e.z)).max(0.5);
                let spot = (
                    e.x + (from.0 - e.x) / d * want,
                    e.z + (from.1 - e.z) / d * want,
                );
                let now = gap(here, (e.x, e.z));
                if now <= want + 5.0 && now >= want - 7.0 {
                    None
                } else {
                    Some((spot, Some((e.x, e.z))))
                }
            } else {
                let first = line.iter().min_by(|a, b| {
                    // The squad furthest forward that has company.
                    let key = |s: &ObservedSquad| {
                        let keeps = company.lead == Some(s.id);
                        gap(at(s), here)
                            - 0.5 * gap(at(s), obs.hq)
                            - if self.m85.fought.contains_key(&s.id) {
                                40.0
                            } else {
                                0.0
                            }
                            - if keeps { KEEP_LEAD_M } else { 0.0 }
                    };
                    key(a).total_cmp(&key(b)).then(a.id.cmp(&b.id))
                });
                lead = first.map(|s| s.id);
                first.and_then(|s| {
                    let d = gap(at(s), obs.hq).max(0.5);
                    let back = 14.0f32.min(d);
                    let spot = (
                        s.x + (obs.hq.0 - s.x) / d * back,
                        s.z + (obs.hq.1 - s.z) / d * back,
                    );
                    (gap(here, spot) > 12.0).then_some((spot, None))
                })
            };
            let foe = target.map(|e| e.squad_id);
            self.m85.company.insert(sq.id, Company { foe, lead });
            let Some((spot, face)) = to else { continue };
            let spot = within(spot);
            if danger(spot.0, spot.1) && light {
                continue;
            }
            let fresh = self.m85.driven.get(&sq.id).is_some_and(|d| {
                tick.saturating_sub(d.at) < 6 * SEC && gap(d.to, spot) < 8.0 && !sq.idle
            });
            if fresh
                || !self.m85.may_drive(sq.id, tick)
                || self.m85.turns_again(sq, hull, spot, tick)
            {
                continue;
            }
            self.m85.sent(sq, hull, spot, false, tick);
            cmds.push(SimCommand::Move {
                squad_id: sq.id,
                x: spot.0,
                z: spot.1,
                facing: face.map(|f| bearing(spot, f)),
            });
        }
    }
}

impl HullPose {
    /// Which way the nose points on the way from `here` to `to`, told to go backwards or not.
    fn on_way(&self, here: (f32, f32), to: (f32, f32), back: bool) -> f32 {
        let way = bearing(here, to);
        let tail_first = wrap_angle(way + std::f32::consts::PI);
        let behind = wrap_angle(tail_first - self.nose).abs()
            < crate::m26::AUTO_REVERSE_REAR_HALF_ARC_RAD
            && dist_sq(here.0, here.1, to.0, to.1) <= self.backs_up_m * self.backs_up_m;
        if back || behind { tail_first } else { way }
    }
}

impl AiM85 {
    fn may_drive(&self, id: SquadId, tick: u64) -> bool {
        self.driven
            .get(&id)
            .is_none_or(|d| tick.saturating_sub(d.at) >= DRIVE_AGAIN_TICKS)
    }

    /// How far round the hull of `sq` has to go for `to` from the way it is on, if it is on
    /// one.
    fn off_its_way(
        &self,
        sq: &ObservedSquad,
        hull: &HullPose,
        to: (f32, f32),
        back: bool,
    ) -> Option<f32> {
        let here = (sq.x, sq.z);
        let last = self.driven.get(&sq.id)?;
        let left = dist_sq(here.0, here.1, last.to.0, last.to.1);
        let under_way = !sq.idle && left > DRIVEN_UP_M * DRIVEN_UP_M;
        under_way.then(|| {
            wrap_angle(hull.on_way(here, to, back) - hull.on_way(here, last.to, last.back)).abs()
        })
    }

    /// BUG-602: whether `to` would turn the hull of `sq` round again before it has done
    /// anything with the last turn.
    ///
    /// In 60 matches a vehicle was given 2,384 such orders, up to twelve in a row, each some
    /// three seconds after the one before it: one second in seven on the way it turned on the
    /// spot, the enemy before it as often as not.
    fn turns_again(
        &self,
        sq: &ObservedSquad,
        hull: Option<&HullPose>,
        to: (f32, f32),
        tick: u64,
    ) -> bool {
        let turned = self.driven.get(&sq.id).and_then(|d| d.turned);
        turned.is_some_and(|t| tick.saturating_sub(t) < TURN_ROUND_TICKS)
            && hull
                .and_then(|h| self.off_its_way(sq, h, to, false))
                .is_some_and(|off| off > SWING_RAD)
    }

    /// Vehicle `sq` is sent `to`, backwards if `back`.
    fn sent(
        &mut self,
        sq: &ObservedSquad,
        hull: Option<&HullPose>,
        to: (f32, f32),
        back: bool,
        tick: u64,
    ) {
        let turns = hull.is_some_and(|h| {
            wrap_angle(h.on_way((sq.x, sq.z), to, back) - h.nose).abs() > SWING_RAD
                && self
                    .off_its_way(sq, h, to, back)
                    .is_none_or(|off| off > SWING_RAD)
        });
        let before = self.driven.get(&sq.id).and_then(|d| d.turned);
        self.driven.insert(
            sq.id,
            Drive {
                at: tick,
                to,
                back,
                turned: if turns { Some(tick) } else { before },
            },
        );
    }

    /// Whether vehicle `id` is one an anti-tank gun kills with two or three shots.
    fn light_hulls(&self, obs: &PlayerObservation, id: SquadId) -> bool {
        obs.m85.light_hulls.contains(&id)
    }
}

// ---------------------------------------------------------------------------- BUG-545

/// A lost light vehicle is not replaced for this long: the next tier comes first.
const LIGHT_AGAIN_TICKS: u64 = 360 * SEC;

/// The next step to an army's first light vehicle.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Light {
    Order(SimCommand),
    /// The fuel is still short: nothing else is bought with it.
    SaveFuel,
    /// The fuel is there: the manpower is kept too.
    SaveAll,
}

/// A light vehicle that costs this much fuel is worth having beside a scout car.
const CAR_FUEL: f32 = 45.0;

/// The light vehicle an army goes for unless its strategy has another one.
fn own_light(army: Faction) -> Option<LightPlan> {
    use BuildingKind as B;
    let (sbps, building, tech, mp, fuel) = match army {
        Faction::Wehrmacht => ("scoutcar_sdkfz222_mp", B::SupportDepot, None, 200.0, 30.0),
        Faction::Okw => (
            "panzer_ii_luchs_squad_mp",
            B::SupportDepot,
            None,
            265.0,
            60.0,
        ),
        Faction::UsForces => (
            "m5a1_stuart_squad_mp",
            B::Barracks,
            Some(BuildingTech::UsfMechanizedPlatoon),
            270.0,
            70.0,
        ),
        Faction::Soviet | Faction::British => return None,
    };
    Some(LightPlan {
        order: SimCommand::ProduceRetail {
            sbps: sbps.to_string(),
        },
        building,
        tech,
        mp,
        fuel,
    })
}

impl AiM85 {
    /// BUG-545: a light vehicle once its building stands and before the next tier.
    ///
    /// No army fielded a vehicle before minute 14, and the US Forces and the Oberkommando
    /// West hardly ever did: every litre went into the next command post.
    pub(crate) fn light_vehicle(
        &mut self,
        obs: &PlayerObservation,
        army: Faction,
    ) -> Option<Light> {
        let LightPlan {
            order,
            building,
            tech,
            mp,
            fuel,
        } = self.light.clone().or_else(|| own_light(army))?;
        if !obs.built_structures.contains(&building)
            || self
                .light_at
                .is_some_and(|t| obs.tick.saturating_sub(t) < LIGHT_AGAIN_TICKS)
        {
            return None;
        }
        let wheels = obs
            .own_squads
            .iter()
            .filter(|s| {
                let car = s.role == SquadRole::ScoutVehicle && fuel >= CAR_FUEL;
                s.role.is_vehicle() && !s.ambulance && !car && s.role != SquadRole::RocketArtillery
            })
            .count();
        let line = obs
            .own_squads
            .iter()
            .filter(|s| s.role == SquadRole::LineInfantry)
            .count();
        if wheels > 0 || line < 3 {
            return None;
        }
        let r = &obs.resources;
        if let Some(tech) = tech
            && !obs.building_techs.contains(&tech)
        {
            if obs.building_techs_researching.contains(&tech) {
                return Some(Light::SaveFuel);
            }
            let (tmp, _, tfuel) = tech.cost();
            return Some(if r.fuel < tfuel {
                Light::SaveFuel
            } else if r.manpower < tmp + 20.0 {
                Light::SaveAll
            } else {
                Light::Order(SimCommand::ResearchBuildingTech { tech })
            });
        }
        if r.fuel < fuel {
            return Some(Light::SaveFuel);
        }
        if r.manpower < mp + 20.0 {
            return Some(Light::SaveAll);
        }
        self.light_at = Some(obs.tick);
        Some(Light::Order(order))
    }
}

// ---------------------------------------------------------------------------- BUG-553

/// An own squad short of men, beside a building that sends it one.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Refill {
    pub squad: SquadId,
    /// Manpower the next man costs.
    pub price: f32,
}

/// BUG-553: the bank as the next purchase of a think finds it.
///
/// Every rule that buys something looked at the whole bank, whatever the rules before it had
/// spent in the same think. One light vehicle in seven was refused for want of the price of a
/// soldier ordered a moment before, and was not ordered again for six minutes. A Wehrmacht
/// army whose last engineers had died founded a Motor Pool nobody could build, was refused
/// new engineers for want of that money, took the Motor Pool back, and began again: every
/// second, until the match was over.
pub(crate) struct Purse {
    left: PlayerObservation,
    army: Faction,
    billed: usize,
}

impl Purse {
    pub(crate) fn new(obs: &PlayerObservation, army: Faction) -> Self {
        Self {
            left: obs.clone(),
            army,
            billed: 0,
        }
    }

    /// What the player sees, with the bank as this think's orders so far, `cmds`, leave it.
    pub(crate) fn after(&mut self, cmds: &[SimCommand]) -> &PlayerObservation {
        for cmd in cmds.get(self.billed..).unwrap_or_default() {
            let (mp, mun, fuel) = price(&self.left, self.army, cmd);
            let bank = &mut self.left.resources;
            bank.manpower -= mp;
            bank.munitions -= mun;
            bank.fuel -= fuel;
        }
        self.billed = cmds.len();
        &self.left
    }

    /// Take off what the rules of Milestone 86 spent: they keep the account themselves, for
    /// their orders replace some that were billed, and these are not billed again.
    pub(crate) fn settle(&mut self, manpower: f32, munitions: f32, cmds: &[SimCommand]) {
        self.left.resources.manpower -= manpower;
        self.left.resources.munitions -= munitions;
        self.billed = cmds.len();
    }

    /// Set `manpower` aside: nothing else is bought with it in this think.
    pub(crate) fn keep(&mut self, manpower: f32) {
        self.left.resources.manpower -= manpower;
    }
}

/// `(manpower, munitions, fuel)` an order costs, as far as the AI buys with it before or
/// among its purchases.
fn price(obs: &PlayerObservation, army: Faction, cmd: &SimCommand) -> (f32, f32, f32) {
    use SimCommand as C;
    let munitions = |n: f32| (0.0, n, 0.0);
    match cmd {
        C::Reinforce { squad_id } => {
            let man = obs.m85.refills.iter().find(|r| r.squad == *squad_id);
            (man.map_or(0.0, |r| r.price), 0.0, 0.0)
        }
        C::Produce { role } => crate::ai::unit_cost(obs, *role),
        C::ProduceVariant { variant } => Unit::Variant(*variant).cost(obs),
        C::ProduceRetail { sbps } => {
            crate::roster_unit(sbps).map_or((0.0, 0.0, 0.0), |u| (u.manpower, u.munitions, u.fuel))
        }
        C::BuildStructure { kind, .. } => {
            let (mp, fuel) = crate::building_cost_for_faction(army, *kind);
            (mp, 0.0, fuel)
        }
        C::BuildFieldDefense { kind, .. } => kind.cost(),
        C::BuildRetailConstruction { ebp, .. } if ebp == FORWARD_ASSEMBLY => {
            (FORWARD_ASSEMBLY_MP, 0.0, 0.0)
        }
        C::ResearchBuildingTech { tech } => tech.cost(),
        C::ResearchFactionTech { tech } => tech.cost(),
        C::ResearchUpgrade { upgrade } => upgrade.cost_for_faction(army),
        C::UpgradeSquadCommander { upgrade, .. } => upgrade.cost(),
        C::UpgradeSquad { squad_id, upgrade } => {
            let mut offers = obs.m85.arms.iter();
            munitions(
                offers
                    .find(|o| o.squad == *squad_id && o.upgrade == *upgrade)
                    .map_or(0.0, |o| o.munitions),
            )
        }
        C::UpgradeBunker { .. } => munitions(MEDICS_MUN),
        C::ThrowGrenade { squad_id, .. } => munitions(
            (obs.m85.throws.iter())
                .find(|t| t.squad == *squad_id)
                .map_or(30.0, |t| t.munitions),
        ),
        C::PopVehicleSmoke { .. } => munitions(30.0),
        C::ThrowAtGrenade { .. } => munitions(crate::ai::AI_SNARE_MUN),
        C::ThrowSmoke { .. } | C::ActivateOorah { .. } => munitions(15.0),
        _ => (0.0, 0.0, 0.0),
    }
}

// ------------------------------------------------------------------- BUG-540 to BUG-542

/// How near (m) an enemy squad is when a marching squad stops for it. Seeing the fight coming
/// is worth most of what separates the upper levels: 34 m against 30 m won 60% of 200
/// matches (38 m no more), so the levels above 10 get there step by step.
pub(crate) fn contact_distance(level: u8) -> f32 {
    let above = f32::from(level.clamp(10, 20) - 10) / 10.0;
    30.0 + 4.0 * above * above
}

/// A squad that meets enemies gets behind cover this near (m).
const CONTACT_COVER_M: f32 = 12.0;
/// Riflemen fight between these distances (m).
const CONTACT_NEAR_M: f32 = 9.0;
const CONTACT_FAR_M: f32 = 34.0;

/// BUG-540: what squad `sq`, met by enemy `e` `d` metres away on its way somewhere, does:
/// stay in the cover it stands in, or get behind the nearest. The second value tells whether
/// it has to walk there.
///
/// It was sent at the enemy with an attack-move, which stops at the first shot, wherever that
/// is: 45% of what infantry lost in a fight it lost in the open, where it loses twice as much
/// a second as in cover.
pub(crate) fn contact_order(
    ai: &TacticalAiController,
    sq: &ObservedSquad,
    e: &ObservedEnemy,
    d: f32,
    taken: &mut Vec<(f32, f32)>,
) -> (SimCommand, bool) {
    if sq.cover != CoverLevel::Open && d <= CONTACT_FAR_M {
        return (SimCommand::Stop { squad_id: sq.id }, false);
    }
    let sweet = Some((CONTACT_NEAR_M, CONTACT_FAR_M));
    let foe = Some((e.x, e.z));
    if let Some((x, z, _)) = ai.best_cover(sq.x, sq.z, CONTACT_COVER_M, foe, sweet, taken)
        && (CONTACT_NEAR_M..=CONTACT_FAR_M + 2.0).contains(&dist_sq(x, z, e.x, e.z).sqrt())
    {
        taken.push((x, z));
        if dist_sq(x, z, sq.x, sq.z) <= 4.0 {
            // Beside it already: the men find their places from here.
            return (SimCommand::Stop { squad_id: sq.id }, false);
        }
        let go = SimCommand::Move {
            squad_id: sq.id,
            x,
            z,
            facing: Some((e.x - x).atan2(e.z - z)),
        };
        return (go, true);
    }
    let on = SimCommand::AttackMove {
        squad_id: sq.id,
        x: e.x,
        z: e.z,
    };
    (on, false)
}

/// Riflemen this near (m) make engineers leave ...
const ENGINEERS_FLEE_M: f32 = 34.0;
/// ... unless friends this near (m), or with the enemy in their own rifles' reach (m), have
/// this share of their strength.
const HELP_M: f32 = 24.0;
const SAME_FIGHT_M: f32 = 36.0;
const ENGINEERS_ODDS: f32 = 0.35;
/// With less health than this they go home at once.
const ENGINEERS_HOME_HP: f32 = 0.6;
/// They walk this far (m), and all of it, for up to this long: sent on an errand halfway, they
/// met the same riflemen again after three metres and turned round once more.
const STEP_BACK_M: f32 = 22.0;
const WALK_ON_TICKS: u64 = 15 * SEC;
/// Near the own base (m) everybody fights.
const HOME_GROUND_M: f32 = 34.0;

/// BUG-541: engineers caught by a rifle squad with nobody to help them walk away, toward the
/// base, and go home when they are hurt. Returns who does.
///
/// An engineer squad loses to every rifle squad at every distance (none of 480 duels won, the
/// riflemen keep 69 to 96% of their health), and took a fifth of all the damage the infantry
/// took. Sturmpioneers are another matter.
pub(crate) fn engineers_step_back(
    walking: &mut BTreeMap<u32, u64>,
    obs: &PlayerObservation,
    holders: &[u32],
    cmds: &mut Vec<SimCommand>,
) -> Vec<u32> {
    let mut gone = Vec::new();
    if obs.faction == Some(Faction::Okw) {
        return gone;
    }
    for sq in &obs.own_squads {
        if sq.role != SquadRole::Pioneer
            || !fights_on_foot(sq)
            || retreats(cmds, sq.id)
            || dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= HOME_GROUND_M * HOME_GROUND_M
        {
            continue;
        }
        let walks = |ticks: u64| {
            let set_out = walking.get(&sq.id);
            !sq.idle && set_out.is_some_and(|t| obs.tick.saturating_sub(*t) < ticks)
        };
        let leaving = walks(WALK_ON_TICKS);
        if walks(5 * SEC) {
            clear_orders(cmds, sq.id);
            gone.push(sq.id);
            continue;
        }
        // Those it does not beat.
        let foes = |x: f32, z: f32, reach: f32| {
            foes_on_foot(obs, (x, z), reach, |e| e.role != SquadRole::Pioneer)
        };
        let help = |e: &ObservedEnemy| help_against(obs, sq, e);
        let (foe, near) = foes(sq.x, sq.z, ENGINEERS_FLEE_M);
        let Some((d, e)) = near else {
            if leaving {
                clear_orders(cmds, sq.id);
                gone.push(sq.id);
                continue;
            }
            // The close-quarters rule of Milestone 60 sends a flamethrower at infantry up to
            // 38 m away: not at somebody it would turn back from after four steps.
            cmds.retain(|c| match c {
                SimCommand::AttackSquad {
                    squad_id,
                    target_id,
                } if *squad_id == sq.id => obs
                    .enemies
                    .iter()
                    .find(|e| e.squad_id == *target_id)
                    .is_none_or(|e| {
                        let (foe, _) = foes(e.x, e.z, HELP_M);
                        help(e) >= foe * ENGINEERS_ODDS
                    }),
                _ => true,
            });
            continue;
        };
        if help(e) >= foe * ENGINEERS_ODDS {
            continue;
        }
        // Nearly done with a flag and in cover on it: finish.
        if holders.contains(&sq.id) && sq.cover != CoverLevel::Open && sq.hp_ratio > 0.7 {
            continue;
        }
        clear_orders(cmds, sq.id);
        gone.push(sq.id);
        if sq.hp_ratio < ENGINEERS_HOME_HP {
            cmds.push(SimCommand::Retreat { squad_id: sq.id });
            continue;
        }
        let (x, z) = back_from(obs, sq, e, d);
        cmds.push(SimCommand::Move {
            squad_id: sq.id,
            x,
            z,
            facing: None,
        });
        walking.insert(sq.id, obs.tick);
    }
    gone
}

/// The enemies on foot `counts` holds for within `reach` of a place, seen just now and not on
/// their way home: how strong they are, and the nearest of them. Crews of mortars and
/// anti-tank guns do not count.
fn foes_on_foot(
    obs: &PlayerObservation,
    (x, z): (f32, f32),
    reach: f32,
    counts: impl Fn(&ObservedEnemy) -> bool,
) -> (f32, Option<(f32, &ObservedEnemy)>) {
    let mut foe = 0.0;
    let mut near: Option<(f32, &ObservedEnemy)> = None;
    for e in obs.enemies.iter().filter(|e| {
        e.models > 0
            && e.ticks_since_seen <= 2 * SEC
            && !e.role.is_vehicle()
            && !matches!(e.role, SquadRole::Mortar | SquadRole::AtGun)
            && !obs.m85.fleeing.contains(&e.squad_id)
            && counts(e)
    }) {
        let d = dist_sq(e.x, e.z, x, z).sqrt();
        if d > reach {
            continue;
        }
        foe += foe_strength(e);
        if near.is_none_or(|n| d < n.0) {
            near = Some((d, e));
        }
    }
    (foe, near)
}

/// How strong those are who fight `e` with squad `sq`, engineers aside. (Only those beside the
/// squad counted: engineers walked in on a rifle squad ahead of the friend who covered them,
/// found themselves alone ten metres before it, walked back to him, and in again.)
fn help_against(obs: &PlayerObservation, sq: &ObservedSquad, e: &ObservedEnemy) -> f32 {
    let there = |x: f32, z: f32| {
        dist_sq(x, z, sq.x, sq.z) <= HELP_M * HELP_M
            || dist_sq(x, z, e.x, e.z) <= SAME_FIGHT_M * SAME_FIGHT_M
    };
    let own = obs.own_squads.iter();
    let own = own.filter(|s| s.id != sq.id && s.role != SquadRole::Pioneer);
    let own = own.filter(|s| !s.retreating && there(s.x, s.z));
    let allies = obs.m71.allies.iter();
    let allies = allies.filter(|a| !a.retreating && there(a.x, a.z));
    own.map(strength).sum::<f32>() + allies.map(|a| role_power(a.role)).sum::<f32>()
}

/// Where squad `sq` steps back to from `e`, `d` metres off: away from him, bent toward the base.
fn back_from(obs: &PlayerObservation, sq: &ObservedSquad, e: &ObservedEnemy, d: f32) -> (f32, f32) {
    let (ax, az) = ((sq.x - e.x) / d.max(0.5), (sq.z - e.z) / d.max(0.5));
    let (hx, hz) = (obs.hq.0 - sq.x, obs.hq.1 - sq.z);
    let h = hx.hypot(hz).max(1.0);
    let (vx, vz) = (ax + 0.8 * hx / h, az + 0.8 * hz / h);
    let v = vx.hypot(vz).max(0.1);
    let (x, z) = (sq.x + vx / v * STEP_BACK_M, sq.z + vz / v * STEP_BACK_M);
    let (mx, mz) = obs.map_half_extent;
    let within = |v: f32, h: f32| {
        if h > 10.0 {
            v.clamp(5.0 - h, h - 5.0)
        } else {
            v
        }
    };
    (within(x, mx), within(z, mz))
}

// ---------------------------------------------------------------------------- BUG-608

/// Enemy infantry this near (m) makes a mortar or an anti-tank gun leave ...
const GUN_FLEE_M: f32 = 38.0;
/// ... unless friends have this share of their strength.
const GUN_ODDS: f32 = 0.5;
/// With a vehicle this near (m) to shoot at, an anti-tank gun leaves only when they are this
/// near (m).
const GUN_DUEL_M: f32 = 45.0;
const GUN_PRESSED_M: f32 = 18.0;
/// It stays that long where it has gone back to.
const GUN_STAYS_TICKS: u64 = 20 * SEC;
/// A towed gun with less health than this walks home for new men.
const GUN_HOME_HP: f32 = 0.5;
/// The same two for artillery that cannot run ([`crate::ai_ladder::Rule::GunDepth`]).
const DEEP_GUN_FLEE_M: f32 = 52.0;
const DEEP_GUN_HOME_HP: f32 = 0.65;
/// This near (m) to the headquarters.
const GUN_HOME_M: f32 = 16.0;

impl AiM85 {
    /// BUG-608: a mortar or an anti-tank gun that enemy infantry comes up to goes back when
    /// nobody is there to hold them off, and a towed one with half its crew gone goes home.
    ///
    /// The crew of a towed gun cannot run home. Of 37 infantry guns of the Oberkommando West
    /// 33 were lost in 40 matches: they stood where they were and were shot from thirty metres
    /// for twelve seconds. Half the British anti-tank guns walked on to their post, into the
    /// riflemen who had driven its defenders off meanwhile.
    /// Milestone 86 (`deep`, [`crate::ai_ladder::Rule::GunDepth`]): an infantry gun or a pack
    /// howitzer leaves while the riflemen still have to come nearer to shoot.
    pub(crate) fn guns_step_back(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        deep: bool,
    ) {
        self.went_back.retain(|id, _| own(obs, *id).is_some());
        for sq in &obs.own_squads {
            let Some(gun) = obs.m85.guns.iter().find(|g| g.squad == sq.id) else {
                continue;
            };
            if !matches!(sq.role, SquadRole::Mortar | SquadRole::AtGun)
                || sq.models == 0
                || sq.retreating
                || sq.garrisoned
                || retreats(cmds, sq.id)
                || dist_sq(sq.x, sq.z, obs.hq.0, obs.hq.1) <= HOME_GROUND_M * HOME_GROUND_M
            {
                continue;
            }
            let since = self
                .went_back
                .get(&sq.id)
                .map(|t| obs.tick.saturating_sub(*t));
            if !sq.idle && since.is_some_and(|t| t < 5 * SEC) {
                clear_orders(cmds, sq.id);
                continue;
            }
            let duel = sq.role == SquadRole::AtGun
                && obs.enemies.iter().any(|e| {
                    e.models > 0
                        && e.role.is_vehicle()
                        && e.ticks_since_seen <= 2 * SEC
                        && dist_sq(e.x, e.z, sq.x, sq.z) <= GUN_DUEL_M * GUN_DUEL_M
                });
            let deep = deep && !gun.retreats && sq.role == SquadRole::Mortar;
            if !gun.retreats
                && !duel
                && (sq.hp_ratio < if deep { DEEP_GUN_HOME_HP } else { GUN_HOME_HP }
                    || sq.models * 2 <= sq.max_models)
            {
                let (dx, dz) = (sq.x - obs.hq.0, sq.z - obs.hq.1);
                let k = GUN_HOME_M / dx.hypot(dz);
                clear_orders(cmds, sq.id);
                cmds.push(SimCommand::Move {
                    squad_id: sq.id,
                    x: obs.hq.0 + dx * k,
                    z: obs.hq.1 + dz * k,
                    facing: Some(dx.atan2(dz)),
                });
                self.went_back.insert(sq.id, obs.tick);
                continue;
            }
            let reach = if duel {
                GUN_PRESSED_M
            } else if deep {
                DEEP_GUN_FLEE_M
            } else {
                GUN_FLEE_M
            };
            let (foe, near) = foes_on_foot(obs, (sq.x, sq.z), reach, |_| true);
            let near = near.filter(|(_, e)| help_against(obs, sq, e) < foe * GUN_ODDS);
            if let Some((d, e)) = near {
                let (x, z) = back_from(obs, sq, e, d);
                clear_orders(cmds, sq.id);
                cmds.push(SimCommand::Move {
                    squad_id: sq.id,
                    x,
                    z,
                    facing: Some((e.x - x).atan2(e.z - z)),
                });
                self.went_back.insert(sq.id, obs.tick);
            } else if since.is_some_and(|t| t < GUN_STAYS_TICKS) {
                // Not back at them the moment they are out of sight.
                cmds.retain(|c| {
                    c.squad_id() != Some(sq.id)
                        || !matches!(c, SimCommand::Move { .. } | SimCommand::AttackMove { .. })
                });
            }
        }
    }
}

// ---------------------------------------------------------------------------- BUG-558

/// Engineers with a flamethrower go for houses this near (m).
const BURN_REACH_M: f32 = 75.0;
/// Friends this near (m) to the house shoot at it too, enemies this near fight for it.
const BURN_HELP_M: f32 = 40.0;
const BURN_FOES_M: f32 = 30.0;

/// Whether `e` is seen in a house where a flamethrower does something about it. (Not a machine
/// gun: it cuts the engineers down first. Of an enemy out of sight nobody knows whether he
/// still sits there.)
fn sits_in_house(e: &ObservedEnemy) -> bool {
    e.garrisoned
        && e.models > 0
        && !e.role.is_vehicle()
        && e.role != SquadRole::MachineGun
        && e.ticks_since_seen == 0
}

/// BUG-558: engineers with a flamethrower burn a garrison out while rifle squads shoot at
/// it. In duels a flamethrower with two rifle squads beside it cleared a house with riflemen
/// in it 24 times of 24, in 47 s and with 60% of its side's health left; with one squad it
/// did so once in 24 and lost nearly everybody, and alone or in pairs never.
pub(crate) fn burn_them_out(obs: &PlayerObservation, holders: &[u32], cmds: &mut Vec<SimCommand>) {
    for &id in &obs.m85.flamers {
        let Some(sq) = own(obs, id) else { continue };
        if !fights_on_foot(sq) || holders.contains(&id) || retreats(cmds, id) {
            continue;
        }
        let near = |x: f32, z: f32, e: &ObservedEnemy, r: f32| dist_sq(x, z, e.x, e.z) <= r * r;
        let help = |e: &ObservedEnemy| {
            obs.own_squads
                .iter()
                .filter(|s| s.role != SquadRole::Pioneer && !s.retreating)
                .filter(|s| near(s.x, s.z, e, BURN_HELP_M))
                .map(strength)
                .sum::<f32>()
                + obs
                    .m71
                    .allies
                    .iter()
                    .filter(|a| !a.retreating && near(a.x, a.z, e, BURN_HELP_M))
                    .map(|a| role_power(a.role))
                    .sum::<f32>()
        };
        let foes = |e: &ObservedEnemy| {
            obs.enemies
                .iter()
                .filter(|f| f.models > 0 && f.ticks_since_seen <= 5 * SEC)
                .filter(|f| near(f.x, f.z, e, BURN_FOES_M))
                .map(foe_strength)
                .sum::<f32>()
        };
        let at_it = |e: &ObservedEnemy| sq.order == OrderKind::AttackSquad(e.squad_id);
        let house = obs
            .enemies
            .iter()
            .filter(|e| sits_in_house(e) && near(sq.x, sq.z, e, BURN_REACH_M))
            .filter(|e| {
                // Half as much is enough to stay at it.
                if at_it(e) {
                    sq.hp_ratio >= 0.45 && help(e) >= 0.75 * foes(e)
                } else {
                    sq.hp_ratio >= 0.7 && !crawls(obs, sq) && help(e) >= 1.5 * foes(e)
                }
            })
            .min_by(|a, b| {
                dist_sq(a.x, a.z, sq.x, sq.z)
                    .total_cmp(&dist_sq(b.x, b.z, sq.x, sq.z))
                    .then(a.squad_id.cmp(&b.squad_id))
            });
        if let Some(e) = house {
            clear_orders(cmds, id);
            if !at_it(e) {
                cmds.push(SimCommand::AttackSquad {
                    squad_id: id,
                    target_id: e.squad_id,
                });
            }
        }
    }
}

/// Riflemen follow nobody beyond this distance (m): their fire is worth little there.
const CHASE_M: f32 = 32.0;

/// BUG-542: a squad ordered at one enemy lets him go when he runs home, and riflemen let him
/// go when he is out of their range: they left their cover for him and stood in the open.
pub(crate) fn no_chase(obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
    let lost = |sq: &ObservedSquad, target: SquadId| -> bool {
        let Some(e) = obs.enemies.iter().find(|e| e.squad_id == target) else {
            return true;
        };
        if e.role.is_vehicle() {
            return false;
        }
        let d2 = dist_sq(e.x, e.z, sq.x, sq.z);
        let close = obs.m60.close_range.iter().any(|c| c.0 == sq.id);
        obs.m85.fleeing.contains(&target) && d2 > 12.0 * 12.0 || !close && d2 > CHASE_M * CHASE_M
    };
    for sq in &obs.own_squads {
        if !fights_on_foot(sq) {
            continue;
        }
        cmds.retain(|c| {
            !matches!(c, SimCommand::AttackSquad { squad_id, target_id }
                if *squad_id == sq.id && lost(sq, *target_id))
        });
        if let OrderKind::AttackSquad(target) = sq.order
            && lost(sq, target)
            && !cmds.iter().any(|c| c.squad_id() == Some(sq.id))
        {
            cmds.push(SimCommand::Stop { squad_id: sq.id });
        }
    }
}

// ---------------------------------------------------------------------------- BUG-543

/// The men of a squad stand this far (m) round its middle.
const SPREAD_M: f32 = 2.0;
/// In less time (s) nobody gets anywhere.
const TOO_LATE_SECS: f32 = 0.35;
/// Men this suppressed crawl, at this pace (m/s).
const CRAWL_SUPPRESSION: f32 = 0.2;
const CRAWL_MPS: f32 = WALK_MPS * crate::SUPPRESSED_SPEED_MULT;
/// A crawling squad keeps to the way it was sent for this long, and until it is there when
/// that takes no longer than this.
const CRAWL_ON_TICKS: u64 = 4 * SEC;
/// A squad caught by fire on its way into cover this near (m) goes on there.
const COVER_AHEAD_M: f32 = 9.5;
const CRAWL_THERE_TICKS: u64 = 9 * SEC;

/// Whether the men of `sq` crawl: they lie down at 0.20 and get up again at 0.15 (retail
/// `suppressed_activate_threshold` and `suppressed_recover_threshold`).
fn crawls(obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
    sq.suppression >= CRAWL_SUPPRESSION || obs.m85.crawling.contains(&sq.id)
}

/// How long (ticks) a squad that crawls keeps to a way of `d` metres.
fn crawl_ticks(d: f32) -> u64 {
    let there = (d / CRAWL_MPS * SIM_TICK_HZ as f32) as u64 + SEC;
    if there <= CRAWL_THERE_TICKS {
        there.max(CRAWL_ON_TICKS)
    } else {
        CRAWL_ON_TICKS
    }
}

/// Whether gun `id` is set up: it is not packed again in time, except before a satchel.
pub(crate) fn set_up(obs: &PlayerObservation, id: SquadId) -> bool {
    let guns = &obs.m85.guns;
    guns.iter().any(|g| g.squad == id && g.setup > 0.5)
}

/// Whether `(x, z)` lies in a fire, or so near to one that a squad there would burn.
pub(crate) fn in_a_fire(obs: &PlayerObservation, (x, z): (f32, f32)) -> bool {
    let fires = &obs.m85.fires;
    fires
        .iter()
        .any(|f| dist_sq(x, z, f.x, f.z) <= (f.radius + SPREAD_M).powi(2))
}

impl TacticalAiController {
    /// Whether nothing solid (a house, a wall, a hedgerow) stands between `a` and `b`.
    fn m85_open_way(&self, a: (f32, f32), b: (f32, f32)) -> bool {
        let Some((grid, _, _)) = self.cover_cache.as_ref() else {
            return true;
        };
        grid.objects
            .iter()
            .filter(|o| !o.destructible || o.blocks_infantry)
            .filter(|o| dist_sq(o.x, o.z, a.0, a.1) <= 30.0 * 30.0)
            .all(|o| {
                // Clip the walk against the box, in the box's own axes.
                let local = |p: (f32, f32)| {
                    let (dx, dz) = (p.0 - o.x, p.1 - o.z);
                    (
                        dx * o.tangent_x + dz * o.tangent_z,
                        dx * o.normal_x + dz * o.normal_z,
                    )
                };
                let (p, q) = (local(a), local(b));
                let (hx, hz) = (o.half_len + 0.4, o.half_depth + 0.4);
                let (mut t0, mut t1) = (0.0f32, 1.0f32);
                for (p, d, h) in [(p.0, q.0 - p.0, hx), (p.1, q.1 - p.1, hz)] {
                    if d.abs() < 1e-4 {
                        if p.abs() > h {
                            return true;
                        }
                        continue;
                    }
                    let (u, v) = ((-h - p) / d, (h - p) / d);
                    t0 = t0.max(u.min(v));
                    t1 = t1.min(u.max(v));
                }
                t0 > t1
            })
    }

    /// The shortest walk that takes the whole of `sq` out of every blast, over open ground
    /// and rather not toward the enemy.
    pub(crate) fn m85_way_out(
        &self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
    ) -> Option<(f32, f32)> {
        let clear = |x: f32, z: f32| {
            let out = |(hx, hz, r): (f32, f32, f32)| dist_sq(x, z, hx, hz) > (r + SPREAD_M).powi(2);
            obs.incoming_hazards
                .iter()
                .all(|h| out((h.x, h.z, h.radius)))
                && obs.m85.fires.iter().all(|f| out((f.x, f.z, f.radius)))
        };
        let foe = obs
            .enemies
            .iter()
            .filter(|e| e.ticks_since_seen <= 2 * SEC && e.models > 0)
            .map(|e| (dist_sq(e.x, e.z, sq.x, sq.z), e))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.squad_id.cmp(&b.1.squad_id)))
            .map(|f| (f.1.x, f.1.z));
        let (mx, mz) = obs.map_half_extent;
        let mut best: Option<(f32, (f32, f32))> = None;
        for k in 0..12 {
            let a = k as f32 * std::f32::consts::TAU / 12.0;
            for step in [3.0f32, 4.0, 5.0, 6.0, 7.0, 8.0, 10.0, 12.0] {
                let (x, z) = (sq.x + a.sin() * step, sq.z + a.cos() * step);
                if mx > 10.0 && (x.abs() > mx - 4.0 || z.abs() > mz - 4.0) {
                    break;
                }
                if !clear(x, z) {
                    continue;
                }
                let closer = foe.map_or(0.0, |f| {
                    dist_sq(sq.x, sq.z, f.0, f.1).sqrt() - dist_sq(x, z, f.0, f.1).sqrt()
                });
                let cost = step + 0.6 * closer.max(0.0);
                if best.is_none_or(|b| cost < b.0 - 1e-3) && self.m85_open_way((sq.x, sq.z), (x, z))
                {
                    best = Some((cost, (x, z)));
                }
                break;
            }
        }
        best.map(|b| b.1)
    }

    /// BUG-543: squads on foot step out of a grenade or satchel they see coming, from level
    /// 10 on, once: the walk stands until it has gone off.
    ///
    /// `fires_only`: the upper levels step out of a blast by a rule of their own
    /// ([`Self::elite_dodge`]), and off burning ground by this one.
    pub(crate) fn m85_dodge(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
        fires_only: bool,
    ) {
        let tick = obs.tick;
        self.m85
            .dodges
            .retain(|id, until| tick < *until && own(obs, *id).is_some());
        if obs.incoming_hazards.is_empty() && obs.m85.fires.is_empty() {
            return;
        }
        for sq in &obs.own_squads {
            if sq.role.is_vehicle() || sq.garrisoned || sq.retreating || sq.models == 0 {
                continue;
            }
            if fires_only && handled.contains(&sq.id) {
                continue;
            }
            // BUG-550: one that walks out of a strike keeps to that way. Every shell of a
            // mortar turned it aside, back into the zone it was leaving.
            if self.m66.evading(sq.id) {
                self.m85.dodges.remove(&sq.id);
                continue;
            }
            if self.m85.dodges.contains_key(&sq.id) {
                handled.push(sq.id);
                continue;
            }
            let set_up = set_up(obs, sq.id);
            let blast = obs
                .incoming_hazards
                .iter()
                .filter(|_| !fires_only)
                .filter(|h| h.secs_left >= TOO_LATE_SECS && (h.satchel || !set_up))
                .filter(|h| dist_sq(sq.x, sq.z, h.x, h.z) <= (h.radius + SPREAD_M - 0.5).powi(2))
                .map(|h| h.secs_left)
                .fold(0.0f32, f32::max);
            // Nobody stays on burning ground either.
            let burns = obs.m85.fires.iter().any(|f| {
                f.secs_left > 1.0
                    && dist_sq(sq.x, sq.z, f.x, f.z) <= (f.radius + SPREAD_M - 1.0).powi(2)
            });
            if blast <= 0.0 && !burns || sq.suppression >= 0.7 {
                continue;
            }
            let Some((x, z)) = self.m85_way_out(obs, sq) else {
                continue;
            };
            // Men under a machine gun crawl. Those who cannot get clear in time stay down
            // where they are (BUG-550).
            let crawls = crawls(obs, sq);
            let pace = if crawls { CRAWL_MPS } else { WALK_MPS };
            let walk = dist_sq(x, z, sq.x, sq.z).sqrt() / pace;
            if crawls && !burns && walk > blast + 0.5 {
                continue;
            }
            cmds.push(SimCommand::Move {
                squad_id: sq.id,
                x,
                z,
                facing: None,
            });
            handled.push(sq.id);
            let secs = if burns { blast.max(walk + 0.5) } else { blast } + 0.25;
            self.m85
                .dodges
                .insert(sq.id, tick + (secs * SIM_TICK_HZ as f32).ceil() as u64);
        }
    }
}

/// BUG-550: a squad that crawls under fire keeps to the way it was sent. The rule that
/// brings suppressed squads out of a machine gun's sight looked for a spot again every
/// think, found another each time, and the men crawled to and fro in front of the gun; and
/// the contact rule called them back out of it as soon as another enemy was the nearest.
/// `free` are the squads whose orders save their lives.
pub(crate) fn crawl_on(
    m85: &mut AiM85,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    free: impl Fn(u32) -> bool,
) {
    let way = |c: &SimCommand| match c {
        SimCommand::Move { x, z, .. } | SimCommand::AttackMove { x, z, .. } => Some((*x, *z)),
        _ => None,
    };
    m85.crawls.retain(|id, _| own(obs, *id).is_some());
    for sq in &obs.own_squads {
        if sq.role.is_vehicle() || sq.role.is_team_weapon() || sq.models == 0 {
            continue;
        }
        let ordered = cmds
            .iter()
            .find(|c| c.squad_id() == Some(sq.id) && way(c).is_some())
            .and_then(way);
        let crawls = crawls(obs, sq) && !sq.retreating && !retreats(cmds, sq.id);
        if !crawls || free(sq.id) {
            m85.crawls.remove(&sq.id);
            continue;
        }
        let Some(to) = ordered else {
            continue;
        };
        // Caught on its way into cover, it goes on when that is not far: the next rule had
        // other cover for it, back the way it came.
        if !m85.crawls.contains_key(&sq.id)
            && !sq.idle
            && let Some(goal) = m85.headings.get(&sq.id).and_then(|h| h.cover)
        {
            let d = dist_sq(goal.0, goal.1, sq.x, sq.z).sqrt();
            if (1.5..=COVER_AHEAD_M).contains(&d) {
                m85.crawls.insert(sq.id, (goal, obs.tick + crawl_ticks(d)));
            }
        }
        match m85.crawls.get(&sq.id) {
            Some(&(goal, until))
                if obs.tick < until
                    && dist_sq(goal.0, goal.1, to.0, to.1) > 2.0 * 2.0
                    && dist_sq(goal.0, goal.1, sq.x, sq.z) > 1.5 * 1.5 =>
            {
                cmds.retain(|c| {
                    c.squad_id() != Some(sq.id)
                        || !(way(c).is_some() || matches!(c, SimCommand::Queued(_)))
                });
            }
            Some(&(goal, _)) if dist_sq(goal.0, goal.1, to.0, to.1) <= 2.0 * 2.0 => {}
            _ => {
                let way = dist_sq(to.0, to.1, sq.x, sq.z).sqrt();
                m85.crawls.insert(sq.id, (to, obs.tick + crawl_ticks(way)));
            }
        }
    }
}

// ---------------------------------------------------------------------------- BUG-551

/// An order more than this (rad) off the way the squad was last sent turns it round.
const TURN_RAD: f32 = 1.9;
/// Nobody is turned round a third time within this long (ticks).
const TURNS_TICKS: u64 = 8 * SEC;
/// A walk shorter than this (m) goes no particular way.
const HEADING_MIN_M: f32 = 2.0;

/// Which way a squad was last sent.
#[derive(Debug, Clone, Copy)]
struct Heading {
    /// The direction, one metre long.
    way: (f32, f32),
    /// When the last two orders that turned it round were given, the later one last.
    turns: [Option<u64>; 2],
    /// Where to, when that was a place in cover.
    cover: Option<(f32, f32)>,
}

/// The way `cmd` sends squad `sq`, one metre long.
fn way_of(obs: &PlayerObservation, sq: &ObservedSquad, cmd: &SimCommand) -> Option<(f32, f32)> {
    let (x, z) = match cmd {
        SimCommand::Move { x, z, .. } | SimCommand::AttackMove { x, z, .. } => (*x, *z),
        SimCommand::Capture { point_id, .. } => {
            let p = obs.points.iter().find(|p| p.id == *point_id)?;
            (p.x, p.z)
        }
        SimCommand::AttackSquad { target_id, .. } => {
            let e = obs.enemies.iter().find(|e| e.squad_id == *target_id)?;
            (e.x, e.z)
        }
        _ => return None,
    };
    let (dx, dz) = (x - sq.x, z - sq.z);
    let d = dx.hypot(dz);
    (d >= HEADING_MIN_M).then(|| (dx / d, dz / d))
}

fn turns_round(was: (f32, f32), now: (f32, f32)) -> bool {
    was.0 * now.0 + was.1 * now.1 < TURN_RAD.cos()
}

/// BUG-551: nobody walks to and fro between two rules. Each new pair of them that disagreed
/// about a squad (go at him with the flamethrower, get away from the riflemen; into cover,
/// at the enemy; after the scout car, out of the mortar's way) had it take a few steps each
/// way in turn, and nothing says the next pair is the last. An order that would turn a squad
/// round for the third time in eight seconds is dropped, with what was queued behind it: the
/// squad carries on. `free` are the squads whose orders save their lives.
pub(crate) fn settle(
    m85: &AiM85,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    free: impl Fn(u32) -> bool,
) {
    for sq in &obs.own_squads {
        let Some(h) = m85.headings.get(&sq.id) else {
            continue;
        };
        let twice = h
            .turns
            .iter()
            .all(|t| t.is_some_and(|t| obs.tick.saturating_sub(t) < TURNS_TICKS));
        if !twice || sq.retreating || free(sq.id) || retreats(cmds, sq.id) {
            continue;
        }
        let back = cmds
            .iter()
            .filter(|c| c.squad_id() == Some(sq.id))
            .filter_map(|c| way_of(obs, sq, c))
            .any(|way| turns_round(h.way, way));
        if back {
            cmds.retain(|c| {
                c.squad_id() != Some(sq.id)
                    || !(way_of(obs, sq, c).is_some() || matches!(c, SimCommand::Queued(_)))
            });
        }
    }
}

// ---------------------------------------------------------------------------- BUG-622

/// A squad sent round a danger is not sent straight at its goal for this long (ticks), nor
/// one that has gone round sent back.
const ROUND_TICKS: u64 = 15 * SEC;
/// This near (m) the place it was sent by, a squad has gone round.
pub(crate) const ROUND_DONE_M: f32 = 6.0;
/// And when it has come no metre nearer to it for this long (ticks): nobody gets nearer to a
/// place in a pond.
const ROUND_NO_NEARER_TICKS: u64 = 6 * SEC;
/// Two places this near (m) each other lead round the same side; two spots in cover this near
/// each other belong to the same flag.
const ROUND_SAME_M: f32 = 10.0;

/// A way round: first to `via`, from there to `goal`.
#[derive(Debug, Clone, Copy)]
struct WayRound {
    goal: (f32, f32),
    via: (f32, f32),
    /// When it was last ordered, or, of one that is done, when that was.
    at: u64,
    /// How near (m) `via` the squad has come, and when.
    nearest: (f32, u64),
}

/// BUG-622: a way round a machine gun or a mine, once taken, is walked. The rules that send a
/// squad round measure the danger from where it stands: a few steps on, the straight way
/// looked good again, a few steps back it did not, and the men turned round every few seconds
/// in front of the same fence. The straight way to the same goal is an order for a squad that
/// has gone round, or has been under way for fifteen seconds; and who has gone round is not
/// sent back to where it was ([`AiM85::gone_round`]). `free` are the squads whose orders save
/// their lives.
pub(crate) fn keep_the_way_round(
    m85: &mut AiM85,
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    free: impl Fn(u32) -> bool,
) {
    let near = |a: (f32, f32), b: (f32, f32), m: f32| dist_sq(a.0, a.1, b.0, b.1) <= m * m;
    let to = |c: &SimCommand| crate::ai_m60::walk_target(obs, c);
    let tick = obs.tick;
    let AiM85 { rounds, passed, .. } = m85;
    // Whoever stands about, runs home or fights somebody is no longer on that way.
    rounds.retain(|id, r| {
        let on_it =
            |s: &&ObservedSquad| !s.idle && !s.retreating && matches!(s.order, OrderKind::None);
        let Some(s) = own(obs, *id).filter(on_it) else {
            return false;
        };
        let d = dist_sq(r.via.0, r.via.1, s.x, s.z).sqrt();
        if d + 1.0 < r.nearest.0 {
            r.nearest = (d, tick);
        }
        if d <= ROUND_DONE_M || tick.saturating_sub(r.nearest.1) >= ROUND_NO_NEARER_TICKS {
            passed.insert(*id, WayRound { at: tick, ..*r });
            return false;
        }
        tick.saturating_sub(r.at) < ROUND_TICKS
    });
    passed.retain(|id, r| {
        tick.saturating_sub(r.at) < ROUND_TICKS && own(obs, *id).is_some_and(|s| !s.retreating)
    });
    for sq in &obs.own_squads {
        // What is done on the way (an Oorah, a grenade, a refill) changes nothing about it.
        let orders = cmds.iter().filter(|c| {
            let sends = c.replaces_squad_order() || matches!(c, SimCommand::Queued(_));
            c.squad_id() == Some(sq.id) && sends
        });
        let orders: Vec<&SimCommand> = orders.collect();
        let Some(first) = orders.first() else {
            continue;
        };
        let ways: Vec<(f32, f32)> = orders
            .iter()
            .filter_map(|c| match c {
                SimCommand::Queued(then) => to(then),
                _ => to(c),
            })
            .collect();
        // Any other order than a walk ends the way round.
        let goal = to(first).and(ways.last().copied());
        // An attack-move to a flag and the flag behind it are one way, straight there. With a
        // mine on the way round a gun there are two places it leads by.
        let via = goal.and_then(|goal| ways.iter().rev().find(|&&w| !near(w, goal, 2.0)));
        if let (Some(goal), Some(&via)) = (goal, via) {
            let far = dist_sq(via.0, via.1, sq.x, sq.z).sqrt();
            let same = rounds.get(&sq.id).filter(|r| near(r.via, via, 2.0));
            let nearest = same.map_or((far, tick), |r| r.nearest);
            let round = WayRound {
                goal,
                via,
                at: tick,
                nearest,
            };
            rounds.insert(sq.id, round);
            continue;
        }
        let round = rounds.get(&sq.id);
        let keeps = goal.is_some_and(|goal| round.is_some_and(|r| near(r.goal, goal, 2.0)));
        if keeps && !free(sq.id) && !retreats(cmds, sq.id) {
            let sent = |c: &SimCommand| to(c).is_some() || matches!(c, SimCommand::Queued(_));
            cmds.retain(|c| c.squad_id() != Some(sq.id) || !sent(c));
        } else {
            rounds.remove(&sq.id);
        }
    }
}

impl AiM85 {
    /// Whether squad `id` has just come by `via`, or a place beside it, on its way to `goal`,
    /// or a place beside that.
    pub(crate) fn gone_round(&self, id: u32, via: (f32, f32), goal: (f32, f32)) -> bool {
        let near =
            |a: (f32, f32), b: (f32, f32)| dist_sq(a.0, a.1, b.0, b.1) <= ROUND_SAME_M.powi(2);
        self.passed
            .get(&id)
            .is_some_and(|r| near(r.goal, goal) && near(r.via, via))
    }

    /// Remember which way this think's orders send everybody on foot.
    fn note_headings(&mut self, obs: &PlayerObservation, cmds: &[SimCommand]) {
        self.headings
            .retain(|id, _| own(obs, *id).is_some_and(|s| !s.retreating));
        for sq in &obs.own_squads {
            if sq.role.is_vehicle() || sq.models == 0 {
                continue;
            }
            let Some(way) = cmds
                .iter()
                .filter(|c| c.squad_id() == Some(sq.id))
                .find_map(|c| way_of(obs, sq, c))
            else {
                continue;
            };
            // Only places in cover say which way to look there.
            let cover = cmds.iter().find_map(|c| match *c {
                SimCommand::Move {
                    squad_id,
                    x,
                    z,
                    facing: Some(_),
                } if squad_id == sq.id => Some((x, z)),
                _ => None,
            });
            let h = self.headings.entry(sq.id).or_insert(Heading {
                way,
                turns: [None; 2],
                cover,
            });
            if turns_round(h.way, way) {
                h.turns = [h.turns[1], Some(obs.tick)];
            }
            h.way = way;
            h.cover = cover;
        }
    }
}

/// BUG-557: whoever is in the middle of a throw finishes it. An order to go somewhere calls it
/// off (BUG-244), and the next think, a moment later, had one for the squad: two of three
/// Panzerfausts and anti-tank grenades and one hand grenade in six never left the hand. Only
/// the way home and the steps out of a blast (`free`) come first.
pub(crate) fn let_them_throw(
    obs: &PlayerObservation,
    cmds: &mut Vec<SimCommand>,
    free: impl Fn(u32) -> bool,
) {
    for &id in &obs.m85.winding {
        if !free(id) && !retreats(cmds, id) {
            clear_orders(cmds, id);
        }
    }
}

/// BUG-543: nobody is sent into burning ground.
pub(crate) fn keep_off_fires(obs: &PlayerObservation, cmds: &mut Vec<SimCommand>) {
    if obs.m85.fires.is_empty() {
        return;
    }
    for sq in &obs.own_squads {
        if sq.role.is_vehicle() || sq.retreating {
            continue;
        }
        crate::ai_m66::drop_orders_into(obs, cmds, sq.id, |x, z| {
            obs.m85.fires.iter().any(|f| {
                f.secs_left > 1.5 && dist_sq(x, z, f.x, f.z) <= (f.radius + SPREAD_M - 0.5).powi(2)
            })
        });
    }
}

/// BUG-543: nothing turns a squad round that steps out of a blast. `steps` are the walks
/// ordered in this think; the squads in `dodging` without one are on their way already.
///
/// The rule that stops a marching squad for enemies in sight (Milestone 80) took every step
/// out of a grenade for such a march and sent the squad back at the man who threw it.
pub(crate) fn keep_dodging(dodging: &[u32], steps: &[SimCommand], cmds: &mut Vec<SimCommand>) {
    for id in dodging {
        if retreats(cmds, *id) {
            continue;
        }
        // BUG-620: what was bought for it stays bought.
        cmds.retain(|c| {
            c.squad_id() != Some(*id)
                || matches!(
                    c,
                    SimCommand::Reinforce { .. } | SimCommand::UpgradeSquad { .. }
                )
        });
        cmds.extend(steps.iter().filter(|c| c.squad_id() == Some(*id)).cloned());
    }
}

#[cfg(test)]
#[path = "ai_m85_tests.rs"]
mod ai_m85_tests;
