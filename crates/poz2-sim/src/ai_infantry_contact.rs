//! Infantry in contact: when to close, step back, go to ground, crawl on or dodge.
//!
//! * **Fights from cover** ([`contact_order`], BUG-540): a squad that meets an enemy goes
//!   into the nearest cover instead of at him; engineers leave rifle squads to the riflemen
//!   ([`engineers_step_back`], BUG-541), and burn garrisons out beside them
//!   ([`burn_them_out`], BUG-558); nobody chases ([`no_chase`], BUG-542).
//! * **Out of the blast** ([`TacticalAiController::m85_dodge`], [`keep_off_fires`],
//!   BUG-543): from level 10 on, and as the last word of a think.
//! * **Nobody dances** ([`crawl_on`], [`settle`]; BUG-550, 551): two rules that disagree
//!   about a squad cannot turn it round for ever; a grenade is thrown at what the squad
//!   reaches from where it stands ([`GrenadeThrow`], BUG-555).

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use crate::{
    dist_sq, CoverLevel, Faction, ObservedEnemy, ObservedSquad, OrderKind, PlayerObservation,
    SIM_TICK_HZ, SimCommand, SquadId, SquadRole,
};
use crate::ai::TacticalAiController;
use crate::ai_capture_discipline::{fights_on_foot, own};
use crate::ai_objectives::{foe_strength, strength, AiM85, SEC, WALK_MPS};
use crate::ai_snares_and_mines::{clear_orders, retreats};
use crate::ai_tactics::role_power;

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
            facing: Some((e.x - x).patan2(e.z - z)),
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
pub(crate) const WALK_ON_TICKS: u64 = 15 * SEC;
/// Near the own base (m) everybody fights.
pub(crate) const HOME_GROUND_M: f32 = 34.0;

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
pub(crate) fn foes_on_foot(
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
pub(crate) fn help_against(obs: &PlayerObservation, sq: &ObservedSquad, e: &ObservedEnemy) -> f32 {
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
pub(crate) fn back_from(obs: &PlayerObservation, sq: &ObservedSquad, e: &ObservedEnemy, d: f32) -> (f32, f32) {
    let (ax, az) = ((sq.x - e.x) / d.max(0.5), (sq.z - e.z) / d.max(0.5));
    let (hx, hz) = (obs.hq.0 - sq.x, obs.hq.1 - sq.z);
    let h = hx.phypot(hz).max(1.0);
    let (vx, vz) = (ax + 0.8 * hx / h, az + 0.8 * hz / h);
    let v = vx.phypot(vz).max(0.1);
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

// ---------------------------------------------------------------------------- BUG-558

/// Engineers with a flamethrower go for houses this near (m).
const BURN_REACH_M: f32 = 75.0;
/// Friends this near (m) to the house shoot at it too, enemies this near fight for it.
const BURN_HELP_M: f32 = 40.0;
const BURN_FOES_M: f32 = 30.0;

/// Whether `e` is seen in a house where a flamethrower does something about it. (Not a machine
/// gun: it cuts the engineers down first. Of an enemy out of sight nobody knows whether he
/// still sits there.)
pub(crate) fn sits_in_house(e: &ObservedEnemy) -> bool {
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
pub(crate) fn crawls(obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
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
                let (x, z) = (sq.x + a.psin() * step, sq.z + a.pcos() * step);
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
        crate::ai_danger_avoidance::drop_orders_into(obs, cmds, sq.id, |x, z| {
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
