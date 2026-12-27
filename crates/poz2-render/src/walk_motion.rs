//! How a soldier is drawn walking.
//!
//! JD: "I still noticed some movement issues with infantry". The simulation puts every man
//! somewhere eight times a second and the screen draws him sixty times or more; everything
//! he does in between is made here. Filmed frame by frame (`soldier_film_tests`), the old way of
//! doing it had one large fault and several small ones:
//!
//! * The squad's centre glided from tick to tick, but each man's place beside it was read
//!   raw. Eight times a second his place hopped back and forth by a stride, and he darted
//!   after it, swinging his body to and fro. Now each man has his **own way through the
//!   ticks** ([`Footsteps`]): a smooth curve through where the simulation has had him, along
//!   which his speed never jumps.
//! * A man was his place in the list. When one fell, every man after him in the list became
//!   his neighbour and walked to his neighbour's place, and the body lay where the last man
//!   had been. Now men go **by name**: the one who falls falls where he stands
//!   ([`keep_bodies_with_their_men`]) and nobody else stirs.
//! * He changed speed as abruptly as his place did, and stopped dead while his legs ran on.
//!   Now a body ([`Walker`]) follows the way: it gathers pace and brakes like a man, eases
//!   into its place, gives way to its neighbours and to walls without a jerk, and turns with
//!   some weight ([`turn_body`]). His legs run as fast as he moves (`anim::MemberGait`).

use std::collections::HashMap;

use bevy::prelude::*;
use poz2_sim::{SIM_DT, SimWorld, Squad, SquadId};

use crate::{
    INFANTRY_OFFSETS, MEMBER_BODY_RADIUS_M, MEMBER_HOLD_ARRIVE_M, MEMBER_HOLD_RELEASE_M, MEMBER_MAX_TURN_RAD_S,
    MEMBER_PERSONAL_SPACE_M, MEMBER_SNAP_DIST_M, MEMBER_VAULT_LAG_M, MEMBER_VAULT_OBSTACLE_R_M,
    SimPoseInterpolation, SquadMemberVisual, SquadVisual, VisualObstacle, anim,
    air_drops::Jump,
    fallen_soldiers::{Fallen, FallenMan},
    soldier_pose::damp,
    member_gait_moving, wrap_pi,
};

// ---------------------------------------------------------------------------------------
// Each man's own way through the ticks
// ---------------------------------------------------------------------------------------

/// Further than this (m) in one tick a man did not walk: he was put there (a paradrop, a
/// house he left, a replay seek). The fastest retreat covers about a metre.
const MAN_STEP_MAX_M: f32 = 2.6;
/// How near (m) to where he should be by now a man is recognised in a squad whose men have
/// changed.
const SAME_MAN_M: f32 = 1.3;

/// One man and where his feet were two ticks ago, a tick ago and now.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Man {
    name: u32,
    at: [Vec2; 3],
    /// M87: how far over a wall he was at the same three moments ([`next_climb`]).
    climb: [f32; 3],
}

impl Man {
    /// Where he should be this tick if he walks on as he did.
    fn expected(&self) -> Vec2 {
        let step = self.at[1] - self.at[0];
        if step.length() > MAN_STEP_MAX_M { self.at[1] } else { self.at[1] + step }
    }
}

/// M87: how far a man is over a wall this tick, `0` to `1`, from the simulation's word on it
/// (`told`, `SimWorld::model_vault_progress`), how far he was a tick ago, and the step he took
/// (`step`, m) after the one `before`. The simulation says 0 for "at no wall" on either side
/// of it, and falls silent for the whole squad once its middle is over, with the last men
/// still on top. Here he who has begun and walks on finishes his climb over the ground he
/// covers, he who stops has landed (1) if he was over the top, and one who turned back is down
/// at 0 again. He slips back for nothing less.
fn next_climb(was: f32, told: Option<f32>, step: Vec2, before: Vec2) -> f32 {
    let told = told.filter(|p| p.is_finite()).unwrap_or(0.0).clamp(0.0, 1.0);
    if step.length() > MAN_STEP_MAX_M {
        return told;
    }
    let climbing = was > 0.0 && was < 1.0;
    let on = before.length() < 0.02 || step.normalize_or_zero().dot(before.normalize_or_zero()) > 0.7;
    match (climbing, told > 0.0) {
        // Much less than he had: he is at the next wall already.
        (true, true) if told + 0.5 < was => told,
        (true, true) => told.max(was),
        (true, false) if on && step.length() > 0.05 => (was + step.length() / (2.0 * poz2_sim::cover::barrier_vaulting::CLIMB_REACH_M)).min(1.0),
        (true, false) if was >= 0.5 => 1.0,
        (false, true) => told,
        _ => 0.0,
    }
}

/// Every soldier on foot over the last three ticks, by name. A name is given once and never
/// again, so a man keeps it while his index in the squad changes.
#[derive(Debug, Clone, Default)]
pub struct Footsteps {
    squads: HashMap<SquadId, Vec<Man>>,
    tick: Option<u64>,
    names: u32,
}

/// Where the simulation has soldier `slot` of `sq` now.
pub(crate) fn feet(sq: &Squad, slot: usize) -> Vec2 {
    let (ox, oz) = sq
        .slot_offsets
        .get(slot)
        .copied()
        .unwrap_or_else(|| INFANTRY_OFFSETS[slot % INFANTRY_OFFSETS.len()]);
    Vec2::new(sq.x + ox, sq.z + oz)
}

/// Which of the men expected at `was` each man now at `now` is: the simulation keeps the
/// survivors in order when one falls and puts a newcomer last, so the order holds and as many
/// as possible are recognised, as near as possible. `None` is a new man.
pub(crate) fn same_men(was: &[Vec2], now: &[Vec2]) -> Vec<Option<usize>> {
    let (n, m) = (was.len(), now.len());
    // `best[i][j]`: men recognised among `was[i..]` and `now[j..]`, and how far off they are.
    let mut best = vec![vec![(0u32, 0.0f32); m + 1]; n + 1];
    let better = |a: (u32, f32), b: (u32, f32)| if b.0 > a.0 || (b.0 == a.0 && b.1 < a.1) { b } else { a };
    let pair = |i: usize, j: usize| Some(was[i].distance(now[j])).filter(|d| *d <= SAME_MAN_M);
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let mut b = better(best[i + 1][j], best[i][j + 1]);
            if let Some(d) = pair(i, j) {
                let rest = best[i + 1][j + 1];
                b = better(b, (rest.0 + 1, rest.1 + d));
            }
            best[i][j] = b;
        }
    }
    if best[0][0].0 == 0 {
        // The whole squad was put somewhere else: they are still the same men.
        return (0..m).map(|j| (j < n).then_some(j)).collect();
    }
    let mut out = vec![None; m];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        let rest = best[i + 1][j + 1];
        if pair(i, j).is_some_and(|d| best[i][j] == (rest.0 + 1, rest.1 + d)) {
            out[j] = Some(i);
            i += 1;
            j += 1;
        } else if best[i][j] == best[i + 1][j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

impl Footsteps {
    /// The simulation is about to step: what is now becomes a tick ago.
    pub fn step(&mut self, world: &SimWorld) {
        self.read(world);
        for man in self.squads.values_mut().flatten() {
            man.at = [man.at[1], man.at[2], man.at[2]];
            man.climb = [man.climb[1], man.climb[2], man.climb[2]];
        }
    }

    /// Where everyone is now. Called every frame after the simulation has stepped.
    pub fn read(&mut self, world: &SimWorld) {
        let on_foot = |sq: &Squad| sq.models > 0 && !sq.role.is_vehicle();
        self.squads.retain(|id, _| world.squads.get(id).is_some_and(on_foot));
        let stepped = self.tick != Some(world.tick);
        self.tick = Some(world.tick);
        for (&id, sq) in &world.squads {
            if !on_foot(sq) {
                continue;
            }
            let n = sq.models as usize;
            let men = self.squads.entry(id).or_default();
            let expected = |m: &Man| if stepped { m.expected() } else { m.at[2] };
            let changed = men.len() != n
                || (stepped && men.iter().enumerate().any(|(i, m)| expected(m).distance(feet(sq, i)) > SAME_MAN_M));
            if changed {
                let was: Vec<Vec2> = men.iter().map(expected).collect();
                let now: Vec<Vec2> = (0..n).map(|i| feet(sq, i)).collect();
                *men = same_men(&was, &now)
                    .into_iter()
                    .zip(&now)
                    .map(|(old, &at)| match old {
                        Some(i) => men[i],
                        None => {
                            self.names += 1;
                            Man { name: self.names, at: [at; 3], climb: [0.0; 3] }
                        }
                    })
                    .collect();
            }
            for (i, man) in men.iter_mut().enumerate() {
                man.at[2] = feet(sq, i);
                if stepped {
                    let [a, b, c] = man.at;
                    man.climb[2] = next_climb(man.climb[1], world.model_vault_progress(id, i), c - b, b - a);
                    // The next wall he climbs from the ground, not down from the last one.
                    let [_, was, is] = man.climb;
                    if is > 0.0 && is < 1.0 && (was >= 1.0 || is + 0.5 < was) {
                        (man.climb[0], man.climb[1]) = (0.0, 0.0);
                    }
                }
            }
        }
    }

    /// A new match, a seek, a rejoin: nobody is anybody we knew.
    pub fn forget(&mut self) {
        self.squads.clear();
        self.tick = None;
    }

    /// The names of `squad`'s men, in the simulation's order.
    pub fn names(&self, squad: SquadId) -> impl ExactSizeIterator<Item = u32> + '_ {
        self.squads.get(&squad).map_or(&[][..], Vec::as_slice).iter().map(|m| m.name)
    }

    /// Where soldier `slot` of `squad` is, `alpha` of the way from the last tick to this one,
    /// and how fast he is going (m/s).
    ///
    /// A straight line from tick to tick changes speed at every tick. This is the uniform
    /// quadratic B-spline through the last three: he passes midway between two ticks'
    /// places, half a tick later than on the straight line, and his speed glides from one
    /// tick's to the next.
    pub fn walk(&self, squad: SquadId, slot: usize, alpha: f32) -> Option<(Vec2, Vec2)> {
        let [mut p0, mut p1, p2] = self.squads.get(&squad)?.get(slot)?.at;
        if p1.distance(p2) > MAN_STEP_MAX_M {
            p1 = p2;
        }
        if p0.distance(p1) > MAN_STEP_MAX_M {
            p0 = p1;
        }
        let a = alpha.clamp(0.0, 1.0);
        let at = p0 * (0.5 * (1.0 - a) * (1.0 - a)) + p1 * (0.5 + a - a * a) + p2 * (0.5 * a * a);
        Some((at, ((p1 - p0) * (1.0 - a) + (p2 - p1) * a) / SIM_DT))
    }

    /// M87: how far soldier `slot` of `squad` is over a wall at this frame's moment, `0..=1`,
    /// 0 on the ground before it and 1 behind it. `None` for a man nobody knows.
    ///
    /// The simulation says it eight times a second, and the vault clip used to be posed by
    /// exactly that: six stills from take-off to landing. This is the same curve through the
    /// ticks his feet go along ([`Self::walk`]), so that his body rises, crosses and lands
    /// with his feet, at any frame rate.
    pub fn climb(&self, squad: SquadId, slot: usize, alpha: f32) -> Option<f32> {
        let [mut p0, p1, mut p2] = self.squads.get(&squad)?.get(slot)?.climb;
        // Landed is on the ground again: from 1 to 0 there is no way back over the wall.
        if p1 >= 1.0 && p2 == 0.0 {
            p2 = 1.0;
        }
        if p0 >= 1.0 && p1 == 0.0 {
            p0 = 0.0;
        }
        let a = alpha.clamp(0.0, 1.0);
        let at = p0 * (0.5 * (1.0 - a) * (1.0 - a)) + p1 * (0.5 + a - a * a) + p2 * (0.5 * a * a);
        Some(at.clamp(0.0, 1.0))
    }
}

/// When a man falls the simulation closes the ranks: every index after his moves down one.
/// The bodies drawn for the survivors move down with them, so each man keeps his body, his
/// spot and his stride. The fallen man's body goes to the end of the list, where bodies wait
/// for replacements; how he was last drawn is written down first ([`Fallen`]).
#[allow(clippy::type_complexity)]
pub(crate) fn keep_bodies_with_their_men(
    interp: Res<SimPoseInterpolation>,
    mut drawn_as: Local<HashMap<SquadId, Vec<u32>>>,
    mut fallen: Option<ResMut<Fallen>>,
    squads: Query<(&SquadVisual, &Transform)>,
    mut bodies: Query<(
        &mut SquadMemberVisual,
        &Transform,
        &Visibility,
        Option<&anim::MemberGait>,
        Option<&mut anim::SoldierSkeletonRoot>,
    )>,
    joints: Query<&Transform, With<anim::SkeletonJoint>>,
) {
    if let Some(f) = fallen.as_deref_mut() {
        f.clear();
    }
    let mut moves: HashMap<SquadId, Vec<usize>> = HashMap::new();
    let mut gone: HashMap<SquadId, (Vec<bool>, Option<Transform>)> = HashMap::new();
    drawn_as.retain(|id, was| {
        let now: Vec<u32> = interp.steps.names(*id).collect();
        if *was != now {
            let left: Vec<bool> = was.iter().map(|w| !now.contains(w)).collect();
            if left.contains(&true) {
                gone.insert(*id, (left, squads.iter().find(|(v, _)| v.squad_id == *id).map(|(_, t)| *t)));
            }
            if let Some(order) = new_ranks(was, &now) {
                moves.insert(*id, order);
            }
            *was = now;
        }
        !was.is_empty()
    });
    for id in interp.steps.squads.keys() {
        drawn_as.entry(*id).or_insert_with(|| interp.steps.names(*id).collect());
    }
    if moves.is_empty() && gone.is_empty() {
        return;
    }
    for (mut body, at, shown, gait, skeleton) in &mut bodies {
        let (squad, slot) = (body.squad_id, body.slot_index);
        if let Some(f) = fallen.as_deref_mut()
            && let Some((left, Some(root))) = gone.get(&squad)
            && left.get(slot) == Some(&true)
            && *shown != Visibility::Hidden
            // A passenger's place is in his seat, not on the ground (`sync_squad_visuals`).
            && root.rotation == Quat::IDENTITY
        {
            f.add(squad, FallenMan {
                slot,
                feet: root.translation + at.translation,
                stance: at.rotation,
                kind: skeleton.as_deref().map(|s| s.art_kind),
                lying: gait.is_some_and(|g| g.lying),
                pose: skeleton.as_deref().map_or_else(Vec::new, |s| {
                    s.joint_entities.iter().map_while(|j| joints.get(*j).ok().copied()).collect()
                }),
                ease: skeleton.as_deref().map(|s| s.ease.clone()).unwrap_or_default(),
                jump: gait.and_then(|g| g.jump).filter(Jump::comes_down_dead),
            });
        }
        if let Some(&to) = moves.get(&squad).and_then(|order| order.get(slot))
            && to != slot
        {
            body.slot_index = to;
            if let Some(mut skeleton) = skeleton {
                skeleton.slot_index = to;
            }
        }
    }
}

/// `order[old index] = new index` for the bodies of men `was`, now `now`: a man who is still
/// there keeps his body, the others' bodies fill the ranks left over, in order. `None` when
/// nobody stayed (the bodies are as good as each other).
fn new_ranks(was: &[u32], now: &[u32]) -> Option<Vec<usize>> {
    let mut order: Vec<Option<usize>> = was.iter().map(|w| now.iter().position(|n| n == w)).collect();
    if order.iter().all(Option::is_none) {
        return None;
    }
    let mut free = (0..was.len().max(now.len())).filter(|i| !order.contains(&Some(*i))).collect::<Vec<_>>().into_iter();
    for o in order.iter_mut().filter(|o| o.is_none()) {
        *o = free.next();
    }
    order.into_iter().collect()
}

// ---------------------------------------------------------------------------------------
// The body that walks it
// ---------------------------------------------------------------------------------------

/// Out of his place by this much (m) or less a man closes the rest of it at
/// [`CLOSE_RATE`] of it a second; from further off he comes in braking at [`EASE_IN_MPS2`].
/// The two meet here without a kink.
const CLOSE_RATE: f32 = 6.0;
const EASE_IN_MPS2: f32 = 5.0;
const CLOSE_FROM_M: f32 = EASE_IN_MPS2 / (CLOSE_RATE * CLOSE_RATE);
/// How hard a man may brake (m/s²). He gathers pace more gently, each at his own rate:
/// [`Errand::gather`].
const BRAKE_MPS2: f32 = 15.0;
/// How firmly two men who stand too close step apart (m/s per metre).
const ELBOW_RATE: f32 = 16.0;
/// Up to this far (m) from his place a man is walking where the simulation walked him,
/// round everything; only further off does he have to mind the walls himself.
const MIND_WALLS_FROM_M: f32 = 0.75;
/// He turns aside for a wall as he nears it: this much of the distance left to it is how
/// fast (1/s) he may still walk at it.
const WALL_NEAR_RATE: f32 = 2.5;
/// How much slower than a walk a crawl is: a pinned squad crawls at 0.26 m/s.
const LYING_SPEEDS: f32 = 3.5;
/// Time (s) a man has stood before he lets his legs come to rest.
const COME_TO_REST_SECS: f32 = 0.12;
/// Longest steps (s) the body is moved and turned in in one go, so that a slow computer draws
/// the same walk as a fast one.
const LONGEST_STEP_SECS: f32 = 0.02;
const LONGEST_TURN_STEP_SECS: f32 = 0.01;

/// What a soldier is about this frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Errand {
    /// Where he should be at the end of the frame, and how fast that place is moving.
    pub place: Vec2,
    pub pace: Vec2,
    /// Fastest he may go (m/s) and hardest he may gather speed (m/s²).
    pub top: f32,
    pub gather: f32,
}

/// A spot a man keeps while his squad stands and fights, however the squad turns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hold {
    pub spot: Vec2,
    /// The squad's centre when he took it, and how far from it the simulation had him.
    pub centre: Vec2,
    pub reach: f32,
}

/// One drawn soldier: where he is, how he is moving and what he is holding on to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Walker {
    pub pos: Vec2,
    pub vel: Vec2,
    /// How fast his body is turning (rad/s).
    pub turn: f32,
    /// How far he strays from his place in the march.
    pub sway: Vec2,
    pub hold: Option<Hold>,
    /// Eased height of his root over the ground.
    pub y_off: f32,
    /// Takes part in personal space (on foot, not riding or garrisoned).
    pub solid: bool,
    /// His gait: running, not idling ([`Walker::stride`]), and for how long (s) he has been
    /// as good as standing.
    pub moving: bool,
    pub still: f32,
}

impl Walker {
    /// A soldier standing still at `pos`.
    pub fn at(pos: Vec2, solid: bool) -> Self {
        Self {
            pos,
            vel: Vec2::ZERO,
            turn: 0.0,
            sway: Vec2::ZERO,
            hold: None,
            y_off: 0.0,
            solid,
            moving: false,
            still: 0.0,
        }
    }

    pub fn speed(&self) -> f32 {
        self.vel.length()
    }

    /// Whether he runs or stands, `secs` later: `member_gait_moving` by his own speed, and
    /// standing only once he has stood a moment. A man who turns about is at a standstill for
    /// a frame or two in the middle of it, and his legs do not come to rest for that. A man
    /// who is `lying` crawls at speeds at which nobody would be walking.
    pub fn stride(&mut self, on_foot: bool, lying: bool, secs: f32) {
        let speed = self.speed() * if lying { LYING_SPEEDS } else { 1.0 };
        let moving = on_foot && member_gait_moving(self.moving, speed);
        self.still = if moving { 0.0 } else { self.still + secs.max(0.0) };
        self.moving = moving || (on_foot && self.moving && self.still < COME_TO_REST_SECS);
    }

    /// Walk `secs` seconds on `errand`, giving way to `near` (his neighbours) and going round
    /// `walls`. `side` (+1/-1) breaks ties.
    pub fn go(&mut self, errand: &Errand, near: &[Vec2], walls: &[VisualObstacle], side: f32, secs: f32) {
        if !errand.place.is_finite() || !errand.pace.is_finite() {
            self.vel = Vec2::ZERO;
            return;
        }
        if !self.pos.is_finite() || !self.vel.is_finite() || self.pos.distance(errand.place) > MEMBER_SNAP_DIST_M {
            // Hopelessly out of place (he left a house, a replay seek): he is simply there.
            self.pos = errand.place;
            self.vel = errand.pace;
            return;
        }
        if secs.is_nan() || secs <= 0.0 {
            return;
        }
        let steps = (secs / LONGEST_STEP_SECS).ceil().max(1.0);
        let dt = secs / steps;
        for left in (0..steps as u32).rev() {
            // His place was this much further back that many steps ago.
            let place = errand.place - errand.pace * (dt * left as f32);
            self.step(place, errand, near, walls, side, dt);
        }
    }

    fn step(&mut self, place: Vec2, errand: &Errand, near: &[Vec2], walls: &[VisualObstacle], side: f32, dt: f32) {
        // What he is short of keeping up with his place.
        let off = place - errand.pace * dt - self.pos;
        let want = (errand.pace + closing(off) + elbow_room(self.pos, near, off, side))
            .clamp_length_max(errand.top.max(0.0));
        let walls = Walls::in_the_way(self.pos, place, walls);
        let (want, through) = walls.turn_aside(self.pos, place, want, side);
        let change = want - self.vel;
        // Braking as far as the change is against his way, gathering as far as it is along it.
        let against = (-change.normalize_or_zero().dot(self.vel.normalize_or_zero())).clamp(0.0, 1.0);
        let limit = errand.gather + (BRAKE_MPS2 - errand.gather).max(0.0) * against;
        self.vel += change.clamp_length_max(limit * dt);
        let to = self.pos + self.vel * dt;
        let to = if through { to } else { walls.keep_out(self.pos, to) };
        self.vel = (to - self.pos) / dt;
        self.pos = to;
        if errand.pace == Vec2::ZERO && self.pos.distance(place) < 2.0e-4 && self.vel.length() < 0.02 {
            self.pos = place;
            self.vel = Vec2::ZERO;
        }
    }
}

/// How fast a man `off` from his place walks to it.
fn closing(off: Vec2) -> Vec2 {
    let d = off.length();
    if d <= CLOSE_FROM_M {
        return off * CLOSE_RATE;
    }
    off / d * (2.0 * EASE_IN_MPS2 * (d - 0.5 * CLOSE_FROM_M)).sqrt()
}

/// How a man steps away from neighbours inside his [`MEMBER_PERSONAL_SPACE_M`], so two bodies
/// never melt into one: not at all at its rim and faster the closer they are.
fn elbow_room(pos: Vec2, near: &[Vec2], way: Vec2, side: f32) -> Vec2 {
    let mut out = Vec2::ZERO;
    for &n in near {
        let away = pos - n;
        let d = away.length();
        if d >= MEMBER_PERSONAL_SPACE_M {
            continue;
        }
        let dir = if d > 1.0e-4 {
            away / d
        } else {
            way.try_normalize().map_or(Vec2::X, Vec2::perp) * side
        };
        out += dir * (MEMBER_PERSONAL_SPACE_M - d);
    }
    out * ELBOW_RATE
}

/// The footprints a man out of place has to walk round.
struct Walls {
    /// `(centre, radius plus his body)`.
    discs: Vec<(Vec2, f32)>,
    straggler: bool,
}

impl Walls {
    /// None while he is near his place or already on his way through a footprint (he goes
    /// on through). Not the one his place is in, and for a straggler (M82) not the low ones,
    /// which he vaults.
    fn in_the_way(pos: Vec2, place: Vec2, walls: &[VisualObstacle]) -> Self {
        let lag = pos.distance(place);
        let straggler = lag > MEMBER_VAULT_LAG_M;
        let mut discs = Vec::new();
        if lag > MIND_WALLS_FROM_M {
            for o in walls {
                let (c, rr) = (Vec2::new(o.x, o.z), o.r + MEMBER_BODY_RADIUS_M);
                let d = pos.distance(c);
                if d > rr + 3.0 || place.distance(c) < rr || (straggler && o.r <= MEMBER_VAULT_OBSTACLE_R_M) {
                    continue;
                }
                if d < rr - 1.0e-3 {
                    discs.clear();
                    break;
                }
                discs.push((c, rr));
            }
        }
        Self { discs, straggler }
    }

    /// `want` led round the walls. He nears a wall ever more slowly and spends the pace he
    /// loses on going round it. Where that leads into another wall he is in front of a gap
    /// too narrow for him: he comes up to it and waits, unless he is a straggler (M82), who
    /// pushes on through (`true`).
    fn turn_aside(&self, pos: Vec2, place: Vec2, want: Vec2, side: f32) -> (Vec2, bool) {
        // How fast he walks at a wall and how fast he may.
        let toward = |v: Vec2, (c, rr): (Vec2, f32)| {
            let out = (pos - c).normalize_or(Vec2::X);
            (-v.dot(out), (pos.distance(c) - rr).max(0.0) * WALL_NEAR_RATE, out)
        };
        let mut way = want;
        for &disc in &self.discs {
            let (at_it, may, out) = toward(way, disc);
            if at_it <= may {
                continue;
            }
            let mut round = out.perp();
            let far = round.dot(place - disc.0);
            if far < 0.0 || (far == 0.0 && side < 0.0) {
                round = -round;
            }
            way = round * (way.length_squared() - may * may).max(0.0).sqrt() - out * may;
        }
        let shut = |v: Vec2| self.discs.iter().any(|&d| toward(v, d).0 > toward(v, d).1 + 0.05);
        if !shut(way) {
            return (way, false);
        }
        if self.straggler {
            return (want, true);
        }
        let share = self
            .discs
            .iter()
            .map(|&d| toward(want, d))
            .filter(|(at_it, _, _)| *at_it > 0.0)
            .map(|(at_it, may, _)| may / at_it)
            .fold(1.0f32, f32::min);
        (want * share, false)
    }

    /// Whatever his legs say, a man outside a wall stays outside it.
    fn keep_out(&self, from: Vec2, to: Vec2) -> Vec2 {
        let inside = |p: Vec2| self.discs.iter().any(|&(c, rr)| p.distance(c) < rr - 1.0e-3);
        let mut out = to;
        for &(c, rr) in &self.discs {
            if out.distance(c) < rr {
                out = c + (out - c).try_normalize().unwrap_or_else(|| (from - c).normalize_or(Vec2::X)) * rr;
            }
        }
        if inside(out) { from } else { out }
    }
}

// ---------------------------------------------------------------------------------------
// Standing, straying, turning
// ---------------------------------------------------------------------------------------

/// Time (s) a man takes to stray from his place in the march, or back to it.
const SWAY_SECS: f32 = 0.65;
/// Slower than this (m/s) the simulation has him standing.
const AT_REST_MPS: f32 = 0.12;
/// A spot whose distance from the squad's centre changes by more than this (m) is another
/// place, not the same one in a squad that has turned.
const HOLD_REACH_M: f32 = 0.6;
/// How hard a body starts and stops turning (rad/s²), and how eagerly it turns to its facing.
const TURN_GATHER: f32 = 60.0;
const TURN_BRAKE: f32 = 40.0;
const TURN_RATE: f32 = 9.0;

/// His stray off his place, `secs` later, on the way to `to`.
pub(crate) fn sway_toward(sway: Vec2, to: Vec2, secs: f32) -> Vec2 {
    let sway = if sway.is_finite() { sway } else { Vec2::ZERO };
    sway + (to - sway) * (1.0 - (-secs.max(0.0) / SWAY_SECS).exp())
}

/// The spot a man keeps while his squad stands. He takes his `place` once the simulation has
/// him there at rest (`pace`) and he has all but reached it, and he eases into it rather than
/// stopping where he is. He lets go when the squad's `centre` moves on or the simulation puts
/// him somewhere else; a formation that merely turns with the squad's facing never drags him
/// round (Milestone 47: "a squad doesnt need to stay in its formation while in combat").
pub(crate) fn hold_spot(prev: Option<&Walker>, standing: bool, place: Vec2, pace: Vec2, centre: Vec2) -> Option<Hold> {
    let w = prev.filter(|_| standing)?;
    let reach = place.distance(centre);
    if let Some(h) = w.hold
        && h.centre.distance(centre) < MEMBER_HOLD_RELEASE_M
        && (h.reach - reach).abs() < HOLD_REACH_M
    {
        return Some(h);
    }
    (pace.length() < AT_REST_MPS && w.pos.distance(place) <= MEMBER_HOLD_ARRIVE_M)
        .then_some(Hold { spot: place, centre, reach })
}

/// A body at `yaw` turning at `turn` rad/s, `secs` later, on its way to face `to`:
/// `(yaw, turn)`. It starts turning, stops turning and changes its mind with some weight, by
/// the short way round, at [`MEMBER_MAX_TURN_RAD_S`] at most, and does not swing past.
pub(crate) fn turn_body(yaw: f32, turn: f32, to: f32, secs: f32) -> (f32, f32) {
    if !to.is_finite() {
        return (if yaw.is_finite() { yaw } else { 0.0 }, 0.0);
    }
    if !yaw.is_finite() || !turn.is_finite() {
        return (to, 0.0);
    }
    if secs.is_nan() || secs <= 0.0 {
        return (yaw, turn);
    }
    let steps = (secs / LONGEST_TURN_STEP_SECS).ceil().max(1.0);
    let dt = secs / steps;
    let (mut yaw, mut turn) = (yaw, turn);
    for _ in 0..steps as u32 {
        let left = wrap_pi(to - yaw);
        // The fastest from which he can still stop on it.
        let want = (left.abs() * TURN_RATE)
            .min((2.0 * TURN_BRAKE * left.abs()).sqrt())
            .min(MEMBER_MAX_TURN_RAD_S)
            .copysign(left);
        turn += (want - turn).clamp(-TURN_GATHER * dt, TURN_GATHER * dt);
        yaw = wrap_pi(yaw + turn * dt);
    }
    (yaw, turn)
}

// ---------------------------------------------------------------------------------------
// The gun it carries
// ---------------------------------------------------------------------------------------

/// How eagerly (1/s) a gun goes to a new place: it is there after half a second.
const GUN_SETTLES: f32 = 10.0;
/// The hardest (m/s²) a crew heaves the gun it takes up off to its new place: over a long way,
/// the metre to where a towed gun rolls behind its crew, it takes a little longer instead of
/// leaping off.
const GUN_HEAVE: f32 = 45.0;
/// A place beside the squad that changes its speed by more than this (m/s) in one frame is
/// another place: the gun was set down or picked up, or another man is its gunner now.
const GUN_TUG_MPS: f32 = 3.0;

/// A gun this far (m) from where it belongs was not carried there: its crew came out of a house
/// or off a truck.
const GUN_GONE_M: f32 = 8.0;

/// How eagerly (1/s) a gun `far` metres from its place, which falls behind by `rate` m/s, may go
/// there without being heaved harder than [`GUN_HEAVE`].
fn heave(far: f32, rate: f32) -> f32 {
    // The pull of `damp` is `far * y^2 + 2 * rate * y`.
    let y = GUN_HEAVE / (rate + (rate * rate + GUN_HEAVE * far.max(1.0e-3)).sqrt());
    y.min(GUN_SETTLES)
}

/// A crew's weapon as it is drawn. It goes exactly where its gunner goes, and when its place
/// changes it is moved there in one go. It used to ease after its place, fastest in the very
/// first frame, so that a machine gun hopped ten centimetres as it was set down.
///
/// All of it is on the map and not beside the squad's centre, which sets off at full speed: a
/// crew that had taken its gun down first saw it jump ahead with the centre.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GunGlide {
    /// Where it belonged a frame ago, how fast that place was moving (unknown in the frame it
    /// became its place), and whether it was carried.
    was: Option<(Vec3, Option<Vec3>, bool)>,
    /// Where it was drawn.
    drawn: Vec3,
    /// How far it still is from where it belongs, and how fast that changes.
    off: Vec3,
    rate: Vec3,
    /// How eagerly (1/s) it goes there.
    eager: f32,
    /// The way its crew faces, and how fast that turns.
    face: Option<(f32, f32)>,
}

impl GunGlide {
    /// The way the crew faces on its way round to `yaw`, `secs` later: as its bodies turn.
    pub fn face(&mut self, yaw: f32, secs: f32) -> f32 {
        let (yaw, turn) = self.face.map_or((yaw, 0.0), |(is, turn)| turn_body(is, turn, yaw, secs));
        self.face = Some((yaw, turn));
        yaw
    }

    /// Where on the map the gun is drawn, `secs` after the last frame, when it belongs at `to`.
    pub fn at(&mut self, to: Vec3, carried: bool, secs: f32) -> Vec3 {
        let Some((was, went, held)) = self.was.filter(|_| self.drawn.distance(to) < GUN_GONE_M) else {
            *self = Self { was: Some((to, Some(Vec3::ZERO), carried)), drawn: to, face: self.face, ..Self::default() };
            return to;
        };
        if secs.is_nan() || secs <= 0.0 {
            return self.drawn;
        }
        let goes = (to - was) / secs;
        let tug = match went {
            Some(went) => goes.distance(went) > GUN_TUG_MPS,
            None => goes.length() > 2.0 * GUN_TUG_MPS,
        };
        let mut goes = Some(goes);
        if held != carried || tug {
            self.off = self.drawn - to;
            self.rate += went.unwrap_or_default();
            let far = if carried && !held { self.off.length() } else { 0.0 };
            self.eager = heave(far, 0.0);
            goes = None;
        } else if let (None, Some(goes)) = (went, goes) {
            // How fast its new place moves shows only now; the gun goes on as it went.
            self.rate -= goes;
            if carried {
                self.eager = self.eager.min(heave(self.off.length(), self.rate.length()));
            }
        }
        self.was = Some((to, goes, carried));
        (self.off, self.rate) = damp(self.off, self.rate, self.eager, secs);
        self.drawn = to + self.off;
        self.drawn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m85_the_survivors_of_a_squad_are_recognised() {
        let was: Vec<Vec2> = (0..5).map(|i| Vec2::new(i as f32 * 1.5, 0.0)).collect();
        // A tick later, not quite where they were expected, and some of them gone.
        let without = |gone: &[usize]| -> Vec<Vec2> {
            (0..was.len()).filter(|i| !gone.contains(i)).map(|i| was[i] + Vec2::splat(0.3)).collect()
        };
        assert_eq!(same_men(&was, &without(&[])), [0, 1, 2, 3, 4].map(Some));
        assert_eq!(same_men(&was, &without(&[1])), [0, 2, 3, 4].map(Some));
        assert_eq!(same_men(&was, &without(&[0, 4])), [1, 2, 3].map(Some));
        // The newcomer is the last one, even on the fallen man's very place.
        let mut reinforced = without(&[1]);
        reinforced.push(was[1]);
        assert_eq!(same_men(&was, &reinforced), [Some(0), Some(2), Some(3), Some(4), None]);
        // Put somewhere else altogether they are still the same men; nobody was, all are new.
        let far: Vec<Vec2> = was.iter().map(|p| *p + Vec2::splat(90.0)).collect();
        assert_eq!(same_men(&was, &far), [0, 1, 2, 3, 4].map(Some));
        assert_eq!(same_men(&[], &was), [None; 5]);
        assert!(same_men(&was, &[]).is_empty());
    }

    #[test]
    fn m85_each_man_keeps_his_body_and_the_newcomer_gets_the_fallen_mans() {
        for (was, now, order) in [
            // The second of three falls: the third moves up, the body waits at the end.
            (&[7, 8, 9][..], &[7, 9][..], Some(vec![0, 2, 1])),
            (&[7, 8, 9], &[7, 9, 10], Some(vec![0, 2, 1])),
            (&[7, 8], &[8, 9, 10], Some(vec![1, 0])),
            (&[7, 8, 9], &[7, 8, 9], Some(vec![0, 1, 2])),
            (&[7, 8], &[9, 10], None),
            (&[7, 8], &[], None),
        ] {
            assert_eq!(new_ranks(was, now), order, "{was:?} to {now:?}");
        }
    }

    /// M87: the simulation says 0 on both sides of a wall; here a man lands and stays landed.
    #[test]
    fn m87_a_man_over_the_top_has_landed_and_one_who_turns_back_has_not() {
        let still = |told: &[Option<f32>]| told.iter().fold(0.0, |was, &t| next_climb(was, t, Vec2::ZERO, Vec2::X * 0.4));
        assert_eq!(still(&[None, Some(0.0), Some(0.2), Some(0.45)]), 0.45);
        assert_eq!(still(&[Some(0.4), Some(0.9), Some(0.0)]), 1.0);
        assert_eq!(still(&[Some(0.4), Some(0.9), None]), 1.0);
        assert_eq!(still(&[Some(0.4), Some(0.9), None, None]), 0.0, "the wall is behind him");
        assert_eq!(still(&[Some(0.3), None]), 0.0, "he never got up");
        assert_eq!(still(&[Some(0.6), Some(0.55)]), 0.6, "no slipping back");
        assert_eq!(still(&[Some(0.9), Some(0.1)]), 0.1, "the next wall");
        assert_eq!(still(&[Some(0.4), Some(f32::NAN)]), 0.0);
        // The squad's middle is over and the simulation is silent: he walks on and finishes.
        let ahead = Vec2::X * 0.44;
        let p = next_climb(0.3, None, ahead, ahead);
        assert!((p - 0.5).abs() < 1.0e-5, "{p}");
        assert!((next_climb(p, None, ahead, ahead) - 0.7).abs() < 1.0e-5);
        assert_eq!(next_climb(0.9, None, ahead, ahead), 1.0);
        assert_eq!(next_climb(0.3, None, -ahead, ahead), 0.0, "he turned back");
        assert_eq!(next_climb(0.3, None, ahead * 20.0, ahead), 0.0, "he was put somewhere else");
    }

    /// M87: at 60 frames a second a man goes over a wall in 60 poses a second: always on,
    /// never by a jump, from the ground on this side to the ground on that one.
    #[test]
    fn m87_a_vault_is_as_smooth_as_the_screen() {
        use poz2_sim::{BunkerUpgrade, Faction, FieldDefense, FieldDefenseKind, SIM_DT, SimCommand, SquadRole};
        let mut w = crate::m20_replay_tests::flat_world(87);
        w.field_defenses.push(FieldDefense {
            id: 501,
            owner: 0,
            team: 0,
            // The longest wall there is: every man of the squad goes over it, not round it.
            faction: Faction::UsForces,
            kind: FieldDefenseKind::Sandbags,
            x: 0.0,
            z: 0.0,
            yaw: 0.0,
            hp: FieldDefenseKind::Sandbags.max_hp(),
            max_hp: FieldDefenseKind::Sandbags.max_hp(),
            build_progress: 1.0,
            build_time_secs: 0.0,
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.x, sq.z) = (0.5, -6.0);
        (sq.target_pos, sq.cur_speed) = (None, 0.0);
        sq.waypoints.clear();
        w.apply_commands(0, &[SimCommand::VaultBarrier { squad_ids: vec![id], x: 0.0, z: 0.0 }]);

        let fps = 60.0;
        let mut steps = Footsteps::default();
        steps.read(&w);
        let men = w.squads[&id].models as usize;
        // Every frame's progress of each man, and every tick's as the simulation tells it.
        let (mut drawn, mut told) = (vec![Vec::new(); men], vec![Vec::new(); men]);
        let (mut clock, mut tick) = (0.0f32, 0u32);
        while tick < (15.0 / SIM_DT) as u32 {
            clock += 1.0 / fps;
            while clock >= SIM_DT {
                clock -= SIM_DT;
                tick += 1;
                steps.step(&w);
                w.step();
                steps.read(&w);
                for (m, told) in told.iter_mut().enumerate() {
                    told.push(w.model_vault_progress(id, m).unwrap_or(0.0));
                }
            }
            for (m, drawn) in drawn.iter_mut().enumerate() {
                drawn.push(steps.climb(id, m, clock / SIM_DT).unwrap());
            }
        }
        for (m, (drawn, told)) in drawn.iter().zip(&told).enumerate() {
            let stills = told.iter().filter(|p| **p > 0.0 && **p < 1.0).count();
            assert!(stills >= 2, "man {m} vaulted: {stills} ticks");
            let from = drawn.iter().position(|p| *p > 0.0).unwrap();
            let over = from + drawn[from..].iter().position(|p| *p >= 1.0 || *p == 0.0).expect("he lands") - 1;
            assert!(drawn[over] > 0.98, "man {m} is dropped halfway over: {}", drawn[over]);
            assert!(over - from > stills * 5, "man {m}: {} poses for {stills} ticks", over - from);
            let way = &drawn[from..=over];
            assert!(way.is_sorted(), "man {m} goes back: {way:?}");
            // The most he may do in a frame: his fastest tick, shared out over its frames.
            let fastest = told.windows(2).map(|t| t[1] - t[0]).fold(0.0, f32::max).max(0.15);
            let jump = way.windows(2).map(|p| p[1] - p[0]).fold(0.0, f32::max);
            assert!(jump <= fastest * 1.5 / (SIM_DT * fps), "man {m} jumps by {jump}, a tick is {fastest}");
            // No two frames alike once he is on his way.
            let mid = way.iter().filter(|p| (0.05..0.95).contains(*p)).copied().collect::<Vec<_>>();
            assert!(mid.windows(2).all(|p| p[1] > p[0]), "man {m} hangs in the air: {mid:?}");
        }
    }

    /// M87: the ordered vault's clock runs between two ticks as well.
    #[test]
    fn m87_the_vault_clock_runs_between_ticks() {
        use crate::anim::{frame_vault_timer, vault_clip_u};
        let (dt, mut last) = (poz2_sim::SIM_DT, 0.0);
        let mut timer = poz2_sim::VAULT_COVER_SECS - dt;
        while timer > dt {
            for k in 0..8 {
                let u = vault_clip_u(frame_vault_timer(timer, k as f32 / 8.0));
                assert!(u >= last && u - last < 1.01 * dt / 8.0 / poz2_sim::VAULT_COVER_SECS + 1.0e-5, "{last} to {u}");
                last = u;
            }
            timer -= dt;
        }
        assert!(last > 0.6);
        assert_eq!(frame_vault_timer(0.0, 0.3), 0.0, "nobody vaults");
    }
}
