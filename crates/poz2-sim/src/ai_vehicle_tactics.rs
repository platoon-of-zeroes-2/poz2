//! How the AI drives its tanks and light vehicles, and when it brings them home.
//!
//! * **Vehicles come home** ([`TacticalAiController::m85_vehicles`], [`way_home`]; BUG-546,
//!   556): they fight beside the infantry, keep off snares and guns, and go back for repairs
//!   in time, round the enemies beside the way. They keep their gear ([`Mend::backs`],
//!   BUG-598), and do something with a turn before the next one ([`AiM85::turns_again`],
//!   BUG-602).

use crate::ai::ai_elite::Unit;
use poz2_map::portable_math::PortableMath;
use crate::{
    dist_sq, wrap_angle, BuildingKind, BuildingTech, Faction, ObservedEnemy, ObservedSquad,
    PlayerObservation, SimCommand, SquadId, SquadRole,
};
use crate::ai::{ABILITY_VEHICLE_SMOKE, TacticalAiController};
use crate::ai_capture_discipline::{fights_on_foot, own};
use crate::ai_gun_posts::bearing;
use crate::ai_objectives::{AiM85, LightPlan, SEC};
use crate::ai_observed_match::HullPose;
use crate::ai_tactics::kite_point;

// ---------------------------------------------------------------------------- BUG-546

/// A vehicle on its way back for repairs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mend {
    /// Its best health since it turned back, and when that last rose.
    pub(crate) best: f32,
    pub(crate) since: u64,
    /// Which way it was sent last, and whether backwards.
    gear: Option<(f32, bool)>,
    /// When an enemy was last near it.
    pub(crate) foe_at: Option<u64>,
    /// Nobody mended it: its health when it went back to the front as it was.
    released: Option<f32>,
}

/// With nobody near for this long, and more than this far (m) from home, a vehicle that backs
/// out turns round. It backs at 78% of its speed, and turning round takes it four to eight
/// seconds: on a shorter way it is home sooner in reverse.
const TURN_ROUND_TICKS: u64 = 8 * SEC;
const TURN_ROUND_M: f32 = 100.0;

impl Mend {
    pub(crate) fn new(best: f32, tick: u64) -> Self {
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
    pub(crate) fn backs(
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
pub(crate) const VEHICLE_STAND_M: f32 = 27.0;
/// Milestone 86: a Kubelwagen has 192 hit points and riflemen shoot half of them off in five
/// seconds at 15 m. It goes home with less than this share of its health, stands off further,
/// backs out earlier, and fights only with a squad this near (m).
const CAR_HOME_HP: f32 = 0.7;
const CAR_STAND_M: f32 = 34.0;
const CAR_SHY_M: f32 = 27.0;
const CAR_COMPANY_M: f32 = 30.0;
/// It takes points up to this share of the way to the enemy's base with nobody hostile this
/// near (m) lately; with its first rank it scouts, and takes only what lies this near (m).
pub(crate) const CAR_DEPTH: f32 = 0.62;
pub(crate) const CAR_CLEAR_M: f32 = 45.0;
const CAR_BY_THE_WAY_M: f32 = 55.0;
pub(crate) const GUN_REACH_M: f32 = 62.0;
/// A vehicle joins fights of its own infantry this near (m).
const VEHICLE_JOIN_M: f32 = 90.0;
/// Orders to a vehicle stand this long unless they changed much.
const DRIVE_AGAIN_TICKS: u64 = 2 * SEC;

/// Where a vehicle was sent last.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Drive {
    pub(crate) at: u64,
    pub(crate) to: (f32, f32),
    /// It was told to go there backwards.
    pub(crate) back: bool,
    /// When an order last turned its hull by more than [`SWING_RAD`].
    pub(crate) turned: Option<u64>,
}

/// Whom a vehicle goes for, and which squad it follows when there is nobody.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Company {
    pub(crate) foe: Option<SquadId>,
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
pub(crate) fn way_home(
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
    let ahead = |way: f32, d: f32| (here.0 + way.psin() * d, here.1 + way.pcos() * d);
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
        let within = |p: (f32, f32)| obs.kept_on_map(p, 6.0);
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
            let leaves = self.m86.has(crate::ai_ladder::Rule::SmokeOut)
                && sq.hp_ratio < VEHICLE_HOME_HP
                && self
                    .m85
                    .mending
                    .get(&sq.id)
                    .is_none_or(|m| m.released.is_none());
            if self.skill().strict_front_armor
                && (was - sq.hp_ratio >= 0.12 || (sq.hp_ratio < 0.4 && sq.in_combat) || leaves)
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
            let waits = !home
                && self.m85.mending.contains_key(&sq.id)
                && self.withdraws(obs, sq) == crate::ai_armor::Withdraws::Waits;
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
                } else if !home && !waits {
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
                if waits {
                    if !sq.idle {
                        self.m85.sent(sq, hull, here, false, tick);
                        cmds.push(SimCommand::Stop { squad_id: sq.id });
                        self.m86.count(crate::ai_ladder::Rule::ForwardRepair);
                    }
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
            // ---- What the late-game and the armor rules have for it (v0.88.0).
            let post = self.late_post(obs, sq);
            if let Some(post) = post.or_else(|| self.armor_post(obs, sq)) {
                handled.push(sq.id);
                self.drive_to_post(obs, sq, hull, post, cmds);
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
                // A gun that hits half as often on the move is fired from a halt as soon as it
                // has a good shot, not only at the end of the way.
                let halts = now >= want - 7.0
                    && !danger(here.0, here.1)
                    && self.halts_to_fire(obs, sq.id, e.squad_id, e.role);
                if halts && !sq.idle && self.m85.may_drive(sq.id, tick) {
                    self.m85.sent(sq, hull, here, false, tick);
                    cmds.push(SimCommand::Stop { squad_id: sq.id });
                }
                if halts || now <= want + 5.0 && now >= want - 7.0 {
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
            let spot = within(self.abreast(obs, sq, spot, face));
            if danger(spot.0, spot.1) && light {
                continue;
            }
            // It stands beside the others already.
            if gap(here, spot) <= DRIVEN_UP_M {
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

    /// Send vehicle `sq` to `post`, unless it is on its way there or has just been sent.
    pub(crate) fn drive_to_post(
        &mut self,
        obs: &PlayerObservation,
        sq: &ObservedSquad,
        hull: Option<&HullPose>,
        post: crate::ai_armor::Post,
        cmds: &mut Vec<SimCommand>,
    ) {
        use crate::ai_armor::Post;
        let tick = obs.tick;
        let (to, back, face) =
            match post {
                Post::Stand => {
                    // A gun on the move shoots half as well.
                    if !sq.idle && self.m85.may_drive(sq.id, tick) {
                        let here = (sq.x, sq.z);
                        self.m85.sent(sq, hull, here, false, tick);
                        cmds.push(SimCommand::Stop { squad_id: sq.id });
                    }
                    return;
                }
                Post::Hold => return,
                Post::DigIn => {
                    let digger = obs.m85.m86.late.diggers.iter().find(|d| d.squad == sq.id);
                    cmds.extend(digger.map(|d| {
                        crate::ai_ladder_tactics::press_stem(sq.id, &d.stem, (sq.x, sq.z))
                    }));
                    return;
                }
                Post::Shell((x, z)) => {
                    cmds.push(SimCommand::Barrage {
                        squad_id: sq.id,
                        x,
                        z,
                    });
                    return;
                }
                Post::Drive { to, back, face } => (to, back, face),
            };
        // Into a firing position: one of its own.
        let to = match face {
            Some(foe) if !back => self.abreast(obs, sq, to, Some(foe)),
            _ => to,
        };
        let to = obs.kept_on_map(to, 6.0);
        let fresh = self.m85.driven.get(&sq.id).is_some_and(|d| {
            tick.saturating_sub(d.at) < 6 * SEC
                && d.back == back
                && dist_sq(d.to.0, d.to.1, to.0, to.1) < 64.0
                && !sq.idle
        });
        if fresh
            || !self.m85.may_drive(sq.id, tick)
            || !back && self.m85.turns_again(sq, hull, to, tick)
        {
            return;
        }
        self.m85.sent(sq, hull, to, back, tick);
        cmds.push(if back {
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
                facing: face.map(|f| bearing(to, f)),
            }
        });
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
    pub(crate) fn sent(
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

    /// Whether vehicle `id` is out of the fight until somebody mends it.
    pub(crate) fn mends(&self, id: SquadId) -> bool {
        self.mending.get(&id).is_some_and(|m| m.released.is_none())
    }

    /// Whether vehicle `id` is one an anti-tank gun kills with two or three shots.
    pub(crate) fn light_hulls(&self, obs: &PlayerObservation, id: SquadId) -> bool {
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
        line: LINE_BEFORE_LIGHT,
    })
}

/// Squads an army has before its light vehicle ...
pub(crate) const LINE_BEFORE_LIGHT: usize = 3;
/// ... and the British and the Soviets, whose sections and guns leave them with two for long.
const EARLY_LINE: usize = 2;

/// [`crate::ai_ladder::Rule::EarlyArmour`]: the AEC of the British and the T-70 of the Soviets,
/// before the next tier and whatever the strategy is. Both hunt infantry; they had fuel for one
/// in minute six and the first vehicle in minute twelve. The British won 17 of 48 matches one
/// against one with it instead of 2.
pub(crate) fn early_light(obs: &PlayerObservation, army: Faction) -> Option<LightPlan> {
    let (unit, building, tech) = match army {
        Faction::British => (
            Unit::Role(SquadRole::AssaultGun),
            BuildingKind::Barracks,
            Some(BuildingTech::BritishAecRequisition),
        ),
        Faction::Soviet => (Unit::Variant(crate::UnitVariant::T70), BuildingKind::MotorPool, None),
        _ => return None,
    };
    let (mp, _, fuel) = unit.cost(obs);
    Some(LightPlan {
        order: unit.command(),
        building,
        tech,
        mp,
        fuel,
        line: EARLY_LINE,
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
            line: enough,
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
        if wheels > 0 || line < enough {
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
