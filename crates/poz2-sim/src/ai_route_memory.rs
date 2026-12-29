//! Squads that turn round and round, and those walking the long way.

use poz2_map::portable_math::PortableMath;
use crate::{dist_sq, ObservedSquad, OrderKind, PlayerObservation, SimCommand};
use crate::ai_capture_discipline::own;
use crate::ai_objectives::{AiM85, SEC};
use crate::ai_snares_and_mines::retreats;

// ---------------------------------------------------------------------------- BUG-551

/// An order more than this (rad) off the way the squad was last sent turns it round.
const TURN_RAD: f32 = 1.9;
/// Nobody is turned round a third time within this long (ticks).
const TURNS_TICKS: u64 = 8 * SEC;
/// A walk shorter than this (m) goes no particular way.
const HEADING_MIN_M: f32 = 2.0;

/// Which way a squad was last sent.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Heading {
    /// The direction, one metre long.
    pub(crate) way: (f32, f32),
    /// When the last two orders that turned it round were given, the later one last.
    pub(crate) turns: [Option<u64>; 2],
    /// Where to, when that was a place in cover.
    pub(crate) cover: Option<(f32, f32)>,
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
    let d = dx.phypot(dz);
    if d >= HEADING_MIN_M {
        Some((dx / d, dz / d))
    } else {
        None
    }
}

pub(crate) fn turns_round(was: (f32, f32), now: (f32, f32)) -> bool {
    was.0 * now.0 + was.1 * now.1 < TURN_RAD.pcos()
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
pub(crate) struct WayRound {
    pub(crate) goal: (f32, f32),
    pub(crate) via: (f32, f32),
    /// When it was last ordered, or, of one that is done, when that was.
    pub(crate) at: u64,
    /// How near (m) `via` the squad has come, and when.
    pub(crate) nearest: (f32, u64),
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
    let to = |c: &SimCommand| crate::ai_snares_and_mines::walk_target(obs, c);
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
    pub(crate) fn note_headings(&mut self, obs: &PlayerObservation, cmds: &[SimCommand]) {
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
