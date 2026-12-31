//! No two soldiers stand in one another (issue #93).
//!
//! Squads are kept apart by their middles, and squads on the move not at all. Two of them sent
//! to one wall, or shoved together by a tank, could end up with their men on the same spots.
//! After everything else has moved the men of a tick, [`SimWorld::step_men_apart`] looks at
//! every man on foot: two that are nearer than [`MAN_FLOOR_M`] part, on ground they can stand on.

use crate::garrison::house_footprints::HouseBox;
use crate::pathing::NavAgent;
use crate::vehicles::tank_hulls::SOLDIER_HULL_CLEARANCE_M;
use crate::{SIM_DT, SimWorld, Squad, SquadId, soldier_motion_blocked_for};
use poz2_map::portable_math::PortableMath;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_6};

/// The least distance (m) between the middles of two men on foot: half the width of a
/// soldier's box, retail `entity_blueprint_ext/simbox/scale/x`, so that the middle of neither
/// is in the box of the other (`live_the_floor_between_two_men_is_half_a_soldiers_box`). How
/// far retail itself keeps them apart is in no file of the game.
pub const MAN_FLOOR_M: f32 = 0.5;
/// A man of a squad that stands is moved this far in a tick (m) at most: two that stand on one
/// spot are apart after one.
const STANDING_CAP_M: f32 = 0.26;
/// How often the pairs are gone through in a tick: parting two may bring one to a third.
const PASSES: usize = 3;
/// A man who walks steps aside by this share of his own step at most (14 degrees).
const SIDESTEP: f32 = 0.25;
/// Cosine of the angle (37 degrees) within which two men go the same way.
const SAME_WAY: f32 = 0.8;
/// Two wedges on one route march this far (m) one behind the other.
const WEDGE_GAP_M: f32 = 1.2;
/// A wedge drops back or closes up by this much (m) a tick at most, a quarter of a stride.
pub(crate) const WEDGE_EASE_M: f32 = 0.1;
/// Two squads are level with each other within this (m) along their way.
const LEVEL_M: f32 = 0.1;
/// A man whose step of the tick is longer than this (m) walks.
const WALKING_M: f32 = 0.08;
/// Two men this near (m) to one another have no direction between them to part along.
const SAME_SPOT_M: f32 = 1e-3;

/// How firmly a man holds his ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Hold {
    Walks,
    Stands,
    Fixed,
}

/// A man on foot.
#[derive(Debug, Clone, Copy)]
struct Man {
    squad: SquadId,
    index: usize,
    /// Where he stood when the step began, and where he stands now.
    from: (f32, f32),
    at: (f32, f32),
    /// His own step of this tick (m).
    step: (f32, f32),
    /// Who makes way for whom: a man who walks for one who stands, and both for one who
    /// serves a gun that is down or lies pinned.
    hold: Hold,
    /// Farthest he is moved (m).
    cap: f32,
}

impl Man {
    /// Where he is after a push `by`, no farther from where he stood than he may be moved.
    fn pushed(&self, by: (f32, f32)) -> (f32, f32) {
        let off = (self.at.0 + by.0 - self.from.0, self.at.1 + by.1 - self.from.1);
        let k = (self.cap / off.0.phypot(off.1).max(1e-6)).min(1.0);
        (self.from.0 + off.0 * k, self.from.1 + off.1 * k)
    }
}

fn turned((x, z): (f32, f32), by: f32) -> (f32, f32) {
    let (s, c) = by.psin_cos();
    (x * c + z * s, z * c - x * s)
}

/// The unit direction in which `a` parts from `b`.
fn away(a: &Man, b: &Man) -> (f32, f32) {
    let (dx, dz) = (a.at.0 - b.at.0, a.at.1 - b.at.1);
    let d = dx.phypot(dz);
    if d < SAME_SPOT_M {
        // On one spot: along a bearing of his own.
        let bearing = (a.squad as f32 * 8.0 + a.index as f32) * 2.399_963;
        return (bearing.psin(), bearing.pcos());
    }
    (dx / d, dz / d)
}

/// The way `man` goes to part from another along `dir`. One who walks steps aside, to his
/// right if the other is straight ahead or behind: he is never held up or turned back.
fn way_out(man: &Man, dir: (f32, f32)) -> (f32, f32) {
    if man.hold != Hold::Walks {
        return dir;
    }
    let pace = man.step.0.phypot(man.step.1);
    let right = (man.step.1 / pace, -man.step.0 / pace);
    let side = right.0 * dir.0 + right.1 * dir.1;
    if side >= -0.05 { right } else { (-right.0, -right.1) }
}

/// Two who walk and are past each other in a moment: men of one squad on their way to their
/// places in it, and men whose ways cross. Those who go the same way would stay in each other.
fn pass_by(a: &Man, b: &Man) -> bool {
    let along = a.step.0 * b.step.0 + a.step.1 * b.step.1;
    let paces = a.step.0.phypot(a.step.1) * b.step.0.phypot(b.step.1);
    a.hold == Hold::Walks
        && b.hold == Hold::Walks
        && (a.squad == b.squad || along < SAME_WAY * paces)
}

impl SimWorld {
    /// The men whom [`Self::step_men_apart`] keeps apart, by squad and index.
    fn men_on_foot(&self) -> Vec<Man> {
        let placed_by_others = |s: &Squad| {
            s.garrisoned_in.is_some()
                || s.boarded_in.is_some()
                || crate::is_dodging(s)
                || crate::worksite::works_at_rim(s.order)
                || self.squad_walking_on(s.id)
                || self.is_vaulting(s.id)
                || self.m60.vault_pass.contains_key(&s.id)
                || self.m21.carried().contains_key(&s.id)
                || self.m86.doorways.contains_key(&s.id)
                || self.pending_garrison.contains_key(&s.id)
        };
        let mut men = Vec::new();
        for s in self.squads.values().filter(|s| !s.role.is_vehicle() && !placed_by_others(s)) {
            let stride = s.speed.max(1.0) * SIM_DT * crate::movement::infantry_gait::GATHER_STRIDES;
            let fixed = s.is_pinned() || crate::combat::team_weapon_pack_up::gun_is_down(s);
            let marching = s.target_pos.is_some() || !s.waypoints.is_empty() || s.retreating;
            for (index, o) in s.slot_offsets.iter().take(s.models as usize).enumerate() {
                let at = (s.x + o.0, s.z + o.1);
                let step = s.gait.steps.get(index).copied().unwrap_or_default();
                // One held off his place by a neighbour steps back to it every tick: he stands.
                // Taken for a walker he went into the other man again and again.
                // The same goes for one who waits there while his squad does its last steps; on
                // the march there are no places.
                let in_place = s
                    .gait
                    .places
                    .get(index)
                    .is_some_and(|g| (g.0 - o.0).phypot(g.1 - o.1) < MAN_FLOOR_M);
                let hold = if fixed {
                    Hold::Fixed
                } else if !in_place && step.0.phypot(step.1) > WALKING_M {
                    Hold::Walks
                } else {
                    Hold::Stands
                };
                men.push(Man {
                    squad: s.id,
                    index,
                    from: at,
                    at,
                    step,
                    hold,
                    cap: match hold {
                        Hold::Walks => (step.0.phypot(step.1) * SIDESTEP).min(stride),
                        _ if marching => stride,
                        _ => STANDING_CAP_M,
                    },
                });
            }
        }
        men
    }

    /// Issue #93: no two men on foot end a tick in one another, whoever put them there.
    ///
    /// Only the men move: their squad's middle, and the places they walk to, stay. Where there
    /// is no free ground beside them they stay together rather than in a wall.
    pub(crate) fn step_men_apart(&mut self) {
        let mut men = self.men_on_foot();
        // Pairs that touch, or may once their neighbours have been moved.
        let near = MAN_FLOOR_M + STANDING_CAP_M;
        let mut by_x: Vec<usize> = (0..men.len()).collect();
        by_x.sort_by(|&a, &b| men[a].at.0.total_cmp(&men[b].at.0).then(a.cmp(&b)));
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for (n, &a) in by_x.iter().enumerate() {
            for &b in &by_x[n + 1..] {
                if men[b].at.0 - men[a].at.0 >= near {
                    break;
                }
                if (men[b].at.1 - men[a].at.1).abs() < near {
                    pairs.push((a.min(b), a.max(b)));
                }
            }
        }
        let gap = |a: &Man, b: &Man| (a.at.0 - b.at.0).phypot(a.at.1 - b.at.1);
        // A millimetre short of it is no reason to stir.
        let touch = |a: &Man, b: &Man| gap(a, b) < MAN_FLOOR_M - SAME_SPOT_M && !pass_by(a, b);
        if !pairs.iter().any(|&(a, b)| touch(&men[a], &men[b])) {
            return;
        }
        pairs.sort_unstable();

        let discs = self.structure_footprints();
        let houses: Vec<HouseBox> = self
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed && b.radius > 0.0)
            .map(HouseBox::of)
            .collect();
        let bounds = self.map.playable_bounds();
        let open = |from: (f32, f32), to: (f32, f32)| {
            let hull = |h: &crate::vehicles::tank_hulls::Hull| h.clips(to.0, to.1, SOLDIER_HULL_CLEARANCE_M);
            !crate::movement::infantry_gait::off_the_map(&bounds, to.0, to.1)
                && !soldier_motion_blocked_for(&self.nav, &discs, to.0, to.1, NavAgent::Infantry)
                && !self.nav.foot_step_crosses_for(from, to, false)
                && !houses.iter().any(|h| h.holds(to))
                && !self.m84_wreck_hulls_near(to.0, to.1, 1.0).iter().any(hull)
                && !self.m85_parked_hulls_near(to.0, to.1, 1.0).iter().any(hull)
        };
        // Moves a man `by` along `dir`, or to one side of it; whether he found ground there.
        let give_way = |man: &mut Man, dir: (f32, f32), by: f32| {
            let dir = way_out(man, dir);
            let to = [0.0, FRAC_PI_2, -FRAC_PI_2].into_iter().find_map(|turn| {
                let d = turned(dir, turn);
                let to = man.pushed((d.0 * by, d.1 * by));
                open(man.from, to).then_some(to)
            });
            if let Some(to) = to {
                man.at = to;
            }
            to.is_some()
        };
        for _ in 0..PASSES {
            for &(a, b) in &pairs {
                if !touch(&men[a], &men[b]) {
                    continue;
                }
                let dir = away(&men[a], &men[b]);
                let back = (-dir.0, -dir.1);
                let short = MAN_FLOOR_M - gap(&men[a], &men[b]);
                let (for_a, for_b) = match men[a].hold.cmp(&men[b].hold) {
                    Ordering::Greater => (0.0, short),
                    Ordering::Less => (short, 0.0),
                    Ordering::Equal => (0.5 * short, 0.5 * short),
                };
                let a_went = for_a > 0.0 && give_way(&mut men[a], dir, for_a);
                let b_went = for_b > 0.0 && give_way(&mut men[b], back, for_b);
                // One with his back to a wall leaves it to the other.
                let left = MAN_FLOOR_M - gap(&men[a], &men[b]);
                if left > SAME_SPOT_M && a_went != b_went {
                    if a_went {
                        give_way(&mut men[a], dir, left);
                    } else {
                        give_way(&mut men[b], back, left);
                    }
                }
            }
        }
        for man in men.iter().filter(|m| m.at != m.from) {
            let Some(sq) = self.squads.get_mut(&man.squad) else {
                continue;
            };
            let by = (man.at.0 - man.from.0, man.at.1 - man.from.1);
            if let Some(o) = sq.slot_offsets.get_mut(man.index) {
                *o = (o.0 + by.0, o.1 + by.1);
            }
            // It is part of his step: a man held off his place by his neighbour stands still.
            if let Some(step) = sq.gait.steps.get_mut(man.index) {
                *step = (step.0 + by.0, step.1 + by.1);
            }
        }
    }

    /// Issue #93: how far (m, world frame) the wedge of each marching squad stays behind its
    /// middle. Squads sent the same way by the same route have their middles in one another:
    /// the men of the second walk a pace behind those of the first, not in them. They drop
    /// back and close up again step by step ([`WEDGE_EASE_M`]).
    pub(crate) fn wedges_apart(&self) -> BTreeMap<SquadId, (f32, f32)> {
        let marching: Vec<(&Squad, f32)> = self
            .squads
            .values()
            .filter(|s| {
                s.role.is_infantry()
                    && !s.role.is_team_weapon()
                    && s.models > 0
                    && s.target_pos.is_some()
                    && s.garrisoned_in.is_none()
                    && s.boarded_in.is_none()
            })
            .filter_map(|s| Some((s, s.gait.yaw?)))
            .collect();
        let mut out = BTreeMap::new();
        for &(s, yaw) in &marching {
            let (fx, fz) = (yaw.psin(), yaw.pcos());
            let behind: f32 = marching
                .iter()
                .filter(|(o, way)| {
                    o.id != s.id
                        && o.team == s.team
                        && crate::wrap_angle(way - yaw).abs() < FRAC_PI_6
                })
                .filter_map(|(o, _)| {
                    let (dx, dz) = (o.x - s.x, o.z - s.z);
                    let (ahead, aside) = (dx * fx + dz * fz, dx * fz - dz * fx);
                    // Level with each other: the squad with the lower id leads.
                    let leads = ahead > LEVEL_M || (ahead > -LEVEL_M && o.id < s.id);
                    let short = WEDGE_GAP_M - ahead.max(0.0);
                    (leads && aside.abs() < WEDGE_GAP_M && short > 0.0).then_some(short)
                })
                .sum();
            if behind > 0.0 {
                out.insert(s.id, (-fx * behind, -fz * behind));
            }
        }
        out
    }

    /// Issue #93: the seats `goals` just solved for squad `id`, those on another squad's
    /// moved beside it: of two squads at one wall the later takes what the first has left.
    pub(crate) fn seats_beside_other_squads(
        &self,
        id: SquadId,
        goals: &[(f32, f32)],
    ) -> Vec<(f32, f32)> {
        let mut out = goals.to_vec();
        let Some(&(x, z)) = goals.first() else {
            return out;
        };
        let others: Vec<(f32, f32)> = self
            .m79
            .seats
            .iter()
            .filter(|(other, a)| {
                **other != id
                    && (a.x - x).phypot(a.z - z) < NEIGHBOURS_M
                    && self.squads.get(other).is_some_and(|s| {
                        s.garrisoned_in.is_none()
                            && s.boarded_in.is_none()
                            && !s.retreating
                            && (s.x - a.x).phypot(s.z - a.z) < STILL_THERE_M
                    })
            })
            .flat_map(|(_, a)| a.goals.iter().copied())
            .collect();
        let room = crate::movement::infantry_gait::ELBOW_ROOM_M;
        let taken = |p: (f32, f32), own: &[(f32, f32)], i: usize| {
            let on = |q: &(f32, f32)| (q.0 - p.0).phypot(q.1 - p.1) < room;
            others.iter().any(on) || own.iter().enumerate().any(|(k, q)| k != i && on(q))
        };
        if !others.iter().any(|q| out.iter().any(|p| (q.0 - p.0).phypot(q.1 - p.1) < room)) {
            return out;
        }
        let discs = self.structure_footprints();
        let cover = |p: (f32, f32)| {
            self.map
                .cover
                .cover_at_world(p.0, p.1, self.playable_width, self.playable_height)
        };
        for i in 0..out.len() {
            let seat = out[i];
            if !others.iter().any(|q| (q.0 - seat.0).phypot(q.1 - seat.1) < room) {
                continue;
            }
            let free = |p: (f32, f32)| {
                !taken(p, &out, i)
                    && !soldier_motion_blocked_for(&self.nav, &discs, p.0, p.1, NavAgent::Infantry)
                    && !self.nav.foot_wall_crossed_pad(seat, p, false, 0.05)
            };
            let round = || {
                (1..=SEAT_RINGS).flat_map(move |ring| {
                    (0..16).map(move |n| {
                        let a = n as f32 * std::f32::consts::FRAC_PI_8;
                        let r = ring as f32 * 0.5 * room * 1.05;
                        (seat.0 + a.psin() * r, seat.1 + a.pcos() * r)
                    })
                })
            };
            // Behind the same cover if there is room, beside it if not.
            let to = round()
                .find(|&p| cover(p) >= cover(seat) && free(p))
                .or_else(|| round().find(|&p| free(p)));
            if let Some(p) = to {
                out[i] = p;
            }
        }
        out
    }
}

/// Squads whose middles are farther apart than this (m) have no seats in common.
const NEIGHBOURS_M: f32 = 20.0;
/// A squad this far (m) from where its seats were solved has left them.
const STILL_THERE_M: f32 = 3.0;
/// How many rings of half an elbow's room are searched round a taken seat.
const SEAT_RINGS: i32 = 10;
