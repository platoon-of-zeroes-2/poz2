//! Milestone 82 lane C AI rules (BUG-469).
//!
//! * **Shelter, then go in** ([`hold_or_push`]). An engineer or submachine gun squad caught
//!   in the road at the far end of rifle range gets behind cover or a sight blocker and
//!   stays there while it is alone or outnumbered; once a friend stands with it, a close-range
//!   squad pushes the riflemen. Every level does this (Milestone 80's rule ran only on levels
//!   that look for cover, and walked a sheltering squad back out after six seconds).
//! * **Points dug in the right way round** ([`fortify`]). The AI's sandbags stood 5 m from a
//!   victory point's centre with the wire tight against them, so the wire lay inside the
//!   capture circle and men holding the wall still had to leave it to cap. Now the wall
//!   stands just inside the circle's edge on the side facing the enemy
//!   ([`CAP_SANDBAG_M`]), so men behind it are on the point, and the wire runs outside
//!   the edge ([`CAP_WIRE_M`]), where an enemy has to cross it to cap. Cutoffs (points
//!   whose loss severs a sector) are dug in first, and also get an anti-personnel mine field
//!   and, for Conscripts, a tripwire flare on the way in.
//!
//! Everything is read from the [`PlayerObservation`] in id order.

use poz2_map::portable_math::PortableMath;
use std::collections::BTreeMap;

use crate::ai::TacticalAiController;
use crate::ai_snares_and_mines::{clear_orders, inner, retreats};
use crate::ai_capture_discipline::{
    fights_on_foot, nearest, on_foot, outnumbered, own, CHARGE_HP, CHARGE_SUPPRESSION,
    COVER_REACH_M, RIFLE_RANGE_MAX_M, RIFLE_RANGE_MIN_M,
};
use crate::{
    CoverLevel, Faction, FieldDefenseKind, ObservedSquad, PlayerObservation, PointKind,
    SIM_TICK_HZ, SimCommand, SquadRole, dist_sq,
};

/// A sandbag wall stands this far (m) from a point's centre toward the enemy: its enemy
/// face (0.9 m out) still inside the capture circle, its men behind it on the point.
pub const CAP_SANDBAG_M: f32 = crate::POINT_CAPTURE_RADIUS_M - 1.4;
/// Its wire runs tight against that face ([`crate::construction::wire_placement::ai_wire_spot`], so no enemy stands
/// between wire and wall), here just beyond the capture circle's edge.
pub const CAP_WIRE_M: f32 =
    CAP_SANDBAG_M + crate::construction::wire_placement::AI_WIRE_OFFSET_M + crate::construction::wire_placement::AI_WIRE_CLEARANCE_M;
/// A cutoff's mine field lies this far (m) out on the enemy's way in ...
pub const CUTOFF_MINE_M: f32 = crate::POINT_CAPTURE_RADIUS_M + 9.0;
/// ... and its tripwire flare this far.
pub const CUTOFF_FLARE_M: f32 = crate::POINT_CAPTURE_RADIUS_M + 14.0;
/// At most this many points are dug in.
pub const FORTIFIED_POINTS: usize = 3;
/// A builder goes this far (m) to a fortification.
const FORTIFY_REACH_M: f32 = 45.0;
/// Munitions kept back from mines and flares.
const MUNITIONS_RESERVE: f32 = 60.0;
/// A sheltering squad waits this long for help.
pub const SHELTER_TICKS: u64 = 45 * SIM_TICK_HZ as u64;
/// A friend this near (m) is help.
pub const HELP_M: f32 = 35.0;
/// A squad sent in keeps going this long before another rule may walk it off (no
/// back-and-forth between going in and breaking off).
pub const PUSH_TICKS: u64 = 10 * SIM_TICK_HZ as u64;

/// What the Milestone 82 rules remember between two thinks.
#[derive(Debug, Clone, Default)]
pub struct AiM82 {
    /// Close-range squads sheltering from riflemen, and since when.
    sheltering: BTreeMap<u32, u64>,
    /// Close-range squads this rule sent in, and when: nobody turns them round half-way.
    pushing: BTreeMap<u32, u64>,
    /// What has been ordered on each fortified point.
    fortified: BTreeMap<u32, Works>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Works {
    wall: bool,
    wire: bool,
    mine: bool,
    flare: bool,
}

impl AiM82 {
    /// Whether squad `id` is sheltering, waiting for help.
    pub fn sheltering(&self, id: u32) -> bool {
        self.sheltering.contains_key(&id)
    }
}

/// Where the works on a point at `(x, z)` go, facing the enemy's way in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointWorks {
    /// Unit vector from the point toward the enemy.
    pub axis: (f32, f32),
    pub sandbags: (f32, f32),
    pub wire: (f32, f32),
    pub mine: (f32, f32),
    pub flare: (f32, f32),
    /// Yaw of the wall and the wire: across the way in.
    pub yaw: f32,
}

/// The works on the point at `(x, z)`: the wall inside the capture circle on the enemy's
/// side, wire outside the circle, mine and flare further out on the same line.
pub fn point_works(obs: &PlayerObservation, x: f32, z: f32) -> PointWorks {
    let (ax, az) = crate::ai_construction::ai_sandbag_axis(obs, x, z);
    let at = |d: f32| (x + ax * d, z + az * d);
    PointWorks {
        axis: (ax, az),
        sandbags: at(CAP_SANDBAG_M),
        wire: at(CAP_WIRE_M),
        mine: at(CUTOFF_MINE_M),
        flare: at(CUTOFF_FLARE_M),
        yaw: ax.patan2(-az),
    }
}

/// The points to dig in, in order, and whether each is a cutoff: held cutoffs (most
/// sectors severed first), then victory points, then fuel.
pub fn fortify_targets(obs: &PlayerObservation) -> Vec<(u32, bool)> {
    let mut cutoffs = crate::ai_tactics::cutoff_points_severing(obs, 1);
    cutoffs.retain(|c| c.owner == Some(obs.team));
    cutoffs.sort_by(|a, b| b.severs.cmp(&a.severs).then(a.point_id.cmp(&b.point_id)));
    let mut out: Vec<(u32, bool)> = cutoffs.iter().map(|c| (c.point_id, true)).collect();
    for kind in [PointKind::Victory, PointKind::Fuel] {
        for p in &obs.points {
            if p.kind == kind && p.owner_team == Some(obs.team) && !out.iter().any(|o| o.0 == p.id)
            {
                out.push((p.id, false));
            }
        }
    }
    out.truncate(FORTIFIED_POINTS);
    out
}

/// BUG-469: one fortification job this think on the first point not yet dug in: the wall
/// (in the open only), its wire, and on a cutoff a mine field and a tripwire flare. Builders
/// come from `squads` that `free` accepts and that may dig there in safety.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fortify<'a>(
    st: &mut AiM82,
    obs: &'a PlayerObservation,
    faction: Faction,
    squads: &[&'a ObservedSquad],
    open: impl Fn(f32, f32) -> bool,
    free: impl Fn(&ObservedSquad) -> bool,
    reserved: &mut Vec<u32>,
    cmds: &mut Vec<SimCommand>,
) {
    st.fortified.retain(|id, _| {
        obs.points
            .iter()
            .any(|p| p.id == *id && p.owner_team == Some(obs.team))
    });
    let munitions = obs.resources.munitions;
    for (point_id, cutoff) in fortify_targets(obs) {
        let Some(pt) = obs.points.iter().find(|p| p.id == point_id) else {
            continue;
        };
        let works = point_works(obs, pt.x, pt.z);
        let done = st.fortified.get(&point_id).copied().unwrap_or_default();
        let builder = |at: (f32, f32), can: &dyn Fn(SquadRole) -> bool, reserved: &[u32]| {
            squads
                .iter()
                .copied()
                .filter(|s| free(s) && !reserved.contains(&s.id) && can(s.role))
                .filter(|s| dist_sq(s.x, s.z, at.0, at.1) <= FORTIFY_REACH_M * FORTIFY_REACH_M)
                .filter(|s| crate::ai_construction::ai_safe_to_dig(obs, s, at.0, at.1))
                .min_by(|a, b| {
                    dist_sq(a.x, a.z, at.0, at.1)
                        .total_cmp(&dist_sq(b.x, b.z, at.0, at.1))
                        .then(a.id.cmp(&b.id))
                })
                .map(|s| s.id)
        };
        let build = |squad_id, kind, (x, z): (f32, f32)| SimCommand::BuildFieldDefense {
            squad_id,
            kind,
            x,
            z,
            yaw: works.yaw,
        };
        let mut next = done;
        let mut jobs: Vec<SimCommand> = Vec::new();
        let mut taken: Vec<u32> = reserved.clone();
        let wire = FieldDefenseKind::BarbedWire;
        let can_wire = |r: SquadRole| FieldDefenseKind::can_build(faction, r, None, wire);
        if !done.wall && !open(works.sandbags.0, works.sandbags.1) {
            // Cover on the line already: nothing to dig.
            next.wall = true;
        }
        if !next.wall {
            // Line infantry dig the wall (US Forces riflemen have none); else builders.
            let can = |r: SquadRole| {
                (r == SquadRole::LineInfantry && faction != Faction::UsForces)
                    || (r == SquadRole::Pioneer
                        && FieldDefenseKind::can_build(
                            faction,
                            r,
                            None,
                            FieldDefenseKind::Sandbags,
                        ))
            };
            if let Some(digger) = builder(works.sandbags, &can, &taken) {
                taken.push(digger);
                let bags = build(digger, FieldDefenseKind::Sandbags, works.sandbags);
                next.wall = true;
                // The wire is ordered first (BUG-268), by a builder of its own when one is
                // at hand, else by the digger before he digs.
                let digger_role = squads.iter().find(|s| s.id == digger).map(|s| s.role);
                if done.wire {
                    jobs.push(bags);
                } else if let Some(w) = builder(works.wire, &can_wire, &taken) {
                    taken.push(w);
                    jobs.push(build(w, wire, works.wire));
                    jobs.push(bags);
                    next.wire = true;
                } else if digger_role.is_some_and(can_wire) {
                    jobs.push(build(digger, wire, works.wire));
                    jobs.push(SimCommand::Queued(Box::new(bags)));
                    next.wire = true;
                } else {
                    jobs.push(bags);
                }
            }
        } else if !done.wire
            && let Some(w) = builder(works.wire, &can_wire, &taken)
        {
            taken.push(w);
            jobs.push(build(w, wire, works.wire));
            next.wire = true;
        }
        if jobs.is_empty() && cutoff && !done.mine {
            let kind = [FieldDefenseKind::SMineField, FieldDefenseKind::LandMine]
                .into_iter()
                .find(|&k| FieldDefenseKind::can_build(faction, SquadRole::Pioneer, None, k));
            match kind {
                Some(kind) if munitions >= kind.cost().1 + MUNITIONS_RESERVE => {
                    let can = |r: SquadRole| FieldDefenseKind::can_build(faction, r, None, kind);
                    if let Some(id) = builder(works.mine, &can, &taken) {
                        jobs.push(build(id, kind, works.mine));
                        next.mine = true;
                    }
                }
                Some(_) => {}
                None => next.mine = true,
            }
        }
        if jobs.is_empty() && cutoff && !done.flare {
            if faction != Faction::Soviet {
                next.flare = true;
            } else if munitions >= crate::TRIPWIRE_FLARE_COST_MUN + MUNITIONS_RESERVE {
                let can = |r: SquadRole| r == SquadRole::LineInfantry;
                if let Some(id) = builder(works.flare, &can, &taken) {
                    jobs.push(SimCommand::PlantTripwireFlare {
                        squad_id: id,
                        x: works.flare.0,
                        z: works.flare.1,
                    });
                    next.flare = true;
                }
            }
        }
        if next != done {
            st.fortified.insert(point_id, next);
        }
        if !jobs.is_empty() {
            for cmd in jobs {
                reserved.extend(inner(&cmd).squad_id());
                cmds.push(cmd);
            }
            return;
        }
    }
}

/// Whether `sq` has a friend at hand: another of ours or an ally within [`HELP_M`].
fn helped(obs: &PlayerObservation, sq: &ObservedSquad) -> bool {
    let near = |x: f32, z: f32| dist_sq(x, z, sq.x, sq.z) <= HELP_M * HELP_M;
    obs.own_squads.iter().any(|s| {
        s.id != sq.id && s.models > 0 && !s.retreating && !s.role.is_vehicle() && near(s.x, s.z)
    }) || obs.m71.allies.iter().any(|a| near(a.x, a.z))
}

/// BUG-469: an engineer or submachine gun squad that riflemen have at the far end of their
/// range shelters behind cover or a sight blocker and waits there; with help at hand (and
/// not outnumbered) a close-range squad goes in instead.
pub(crate) fn hold_or_push(
    st: &mut AiM82,
    ai: &TacticalAiController,
    obs: &PlayerObservation,
    holders: &[u32],
    cmds: &mut Vec<SimCommand>,
) {
    st.sheltering.retain(|id, since| {
        own(obs, *id).is_some() && obs.tick.saturating_sub(*since) < SHELTER_TICKS
    });
    st.pushing.retain(|id, since| {
        own(obs, *id).is_some() && obs.tick.saturating_sub(*since) < PUSH_TICKS
    });
    let mut taken: Vec<(f32, f32)> = Vec::new();
    for sq in &obs.own_squads {
        let close_range = obs.m60.close_range.iter().any(|c| c.0 == sq.id);
        if !(close_range || sq.role == SquadRole::Pioneer)
            || !fights_on_foot(sq)
            || holders.contains(&sq.id)
            || retreats(cmds, sq.id)
        {
            continue;
        }
        if st.pushing.contains_key(&sq.id) {
            if matches!(sq.order, crate::OrderKind::AttackSquad(_)) {
                // Going in: a walk off this think (a break-off) is taken back.
                cmds.retain(|c| {
                    !(inner(c).squad_id() == Some(sq.id)
                        && matches!(inner(c), SimCommand::Move { .. }))
                });
                continue;
            }
            st.pushing.remove(&sq.id);
        }
        let Some((d, e)) = nearest(obs, (sq.x, sq.z), RIFLE_RANGE_MAX_M, |e| {
            on_foot(e) && !obs.m60.close_range_enemies.contains(&e.squad_id)
        }) else {
            st.sheltering.remove(&sq.id);
            continue;
        };
        if d <= RIFLE_RANGE_MIN_M {
            // Inside the riflemen's worst range: the fight is on.
            st.sheltering.remove(&sq.id);
            continue;
        }
        let push = close_range
            && e.role != SquadRole::MachineGun
            && sq.hp_ratio >= CHARGE_HP
            && sq.suppression < CHARGE_SUPPRESSION
            && helped(obs, sq)
            && !outnumbered(obs, sq);
        let attack = SimCommand::AttackSquad {
            squad_id: sq.id,
            target_id: e.squad_id,
        };
        let mine = |c: &SimCommand| inner(c).squad_id() == Some(sq.id);
        if sq.cover != CoverLevel::Open {
            if !st.sheltering.contains_key(&sq.id) {
                continue;
            }
            if push {
                clear_orders(cmds, sq.id);
                cmds.push(attack);
                st.sheltering.remove(&sq.id);
                st.pushing.insert(sq.id, obs.tick);
            } else {
                // Alone: nobody walks it back out into the road.
                cmds.retain(|c| {
                    !(mine(c)
                        && matches!(
                            inner(c),
                            SimCommand::AttackSquad { .. }
                                | SimCommand::AttackMove { .. }
                                | SimCommand::Capture { .. }
                        ))
                });
            }
            continue;
        }
        if !(sq.idle || sq.in_combat) {
            continue;
        }
        // What the think already ordered closes in or leaves the open.
        let answered = cmds
            .iter()
            .filter(|c| mine(c))
            .find_map(|c| match inner(c) {
                SimCommand::AttackSquad { .. } if close_range => Some(false),
                SimCommand::Move { x, z, .. } if dist_sq(*x, *z, sq.x, sq.z) > 9.0 => Some(true),
                SimCommand::Garrison { .. } => Some(false),
                _ => None,
            });
        if let Some(moved) = answered {
            if moved {
                st.sheltering.entry(sq.id).or_insert(obs.tick);
            }
            continue;
        }
        if push {
            clear_orders(cmds, sq.id);
            cmds.push(attack);
            st.pushing.insert(sq.id, obs.tick);
            continue;
        }
        let shelter = ai
            .best_cover(sq.x, sq.z, COVER_REACH_M, Some((e.x, e.z)), None, &taken)
            .map(|(x, z, _)| (x, z))
            .or_else(|| ai.m80_behind_sight_blocker(sq, (e.x, e.z), COVER_REACH_M));
        let Some((x, z)) = shelter.filter(|&(x, z)| dist_sq(x, z, sq.x, sq.z) >= 4.0) else {
            continue;
        };
        taken.push((x, z));
        clear_orders(cmds, sq.id);
        cmds.push(SimCommand::Move {
            squad_id: sq.id,
            x,
            z,
            facing: Some((e.x - x).patan2(e.z - z)),
        });
        st.sheltering.insert(sq.id, obs.tick);
    }
}
