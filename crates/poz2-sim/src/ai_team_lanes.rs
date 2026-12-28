//! Milestone 71 AI rules: team lanes and mines.
//!
//! * **BUG-303, lanes.** In a team of three or four every AI used to score the same points
//!   with the same numbers, so the whole team ended on one flag: the cutoff and the push
//!   target were the same for all of them, a tank drove at the highest-ranked enemy
//!   anywhere on the map, and a point a teammate held counted as undefended. A
//!   [`LanePlan`] splits the capture points into one lane per player, side by side across
//!   the front (the line between the two teams' bases), and gives each player the lane in
//!   front of its own start position. Points outside the lane cost extra metres, so a
//!   player holds and pushes its own lane first and helps next door when that is done, when
//!   a victory point there is about to fall, or (squads that hurt armour) when heavy armour
//!   rolls in.
//! * **BUG-304, mines.** An engineer out of combat lays what its own retail menu offers on
//!   the roads that are really driven: flanks and the roads behind the team's points, now
//!   and then a forward choke. It drops the job for a full refund the moment an enemy the
//!   team sees has it in view or it takes fire. Once an enemy mine sweeper was seen, mines
//!   come half as often, from a fatter bank, and only behind the team's own points.
//!
//! Everything is read from the [`PlayerObservation`] in id order: the same observation always
//! gives the same orders, and nothing hidden by the fog is used.

use poz2_map::portable_math::PortableMath;
use crate::ai_snares_and_mines::{clear_orders, retreats};
use crate::ai_tactics::role_power;
use crate::ai_observed_team::{MineSide, MineSpot, MineTarget};
use crate::{
    ObservedSquad, OrderKind, PlayerObservation, PointId, PointKind, SIM_TICK_HZ, SimCommand,
    SquadRole, dist_sq,
};

// ---------------------------------------------------------------------------- BUG-303

/// Teams this big split the front into lanes.
pub const LANE_MIN_TEAM: usize = 3;
/// What a point in the next lane costs an idle squad, in metres of extra walking; a lane
/// further costs the same again, up to [`LANE_MAX_M`].
pub const LANE_STEP_M: f32 = 70.0;
pub const LANE_MAX_M: f32 = 160.0;
/// A point a teammate is already taking in peace costs this much more.
pub const ALLY_TAKING_M: f32 = 45.0;
/// Squads this near a point hold it or fight for it (m).
pub const POINT_FIGHT_M: f32 = 42.0;
/// Enough own help at a threatened point next door: this many squads.
pub const RELIEF_SQUADS: usize = 2;
/// Seen enemy fighting value that makes a victory point next door critical.
pub const RELIEF_THREAT: f32 = 2.0;
/// Seen medium tanks together that count as a heavy armour push (one heavy tank does too).
pub const ARMOR_PUSH_TANKS: usize = 2;
/// Vehicles and AT guns still turn on any enemy this near, whoever's lane it is in (m).
pub const LANE_ENGAGE_M: f32 = 75.0;
/// Enemies seen this recently count for relief (10 s).
const RELIEF_FRESH_TICKS: u64 = 10 * SIM_TICK_HZ as u64;

/// The axis from one team's bases to the other's, and where things lie across it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrontAxis {
    /// Middle of the own team's start positions.
    pub origin: (f32, f32),
    /// Unit vector toward the enemy bases.
    pub forward: (f32, f32),
    /// Half the width the capture points span across the axis (m).
    pub half_width: f32,
    /// Middle of that span.
    pub mid: f32,
}

impl FrontAxis {
    pub fn of(obs: &PlayerObservation) -> Option<Self> {
        let centre = |own: bool| {
            let seats: Vec<_> = obs
                .m71
                .seats
                .iter()
                .filter(|s| (s.team == obs.team) == own)
                .collect();
            let n = seats.len() as f32;
            (n > 0.0).then(|| {
                (
                    seats.iter().map(|s| s.x).sum::<f32>() / n,
                    seats.iter().map(|s| s.z).sum::<f32>() / n,
                )
            })
        };
        let (origin, foe) = (centre(true)?, centre(false)?);
        let (dx, dz) = (foe.0 - origin.0, foe.1 - origin.1);
        let l = dx.phypot(dz);
        if l < 1.0 {
            return None;
        }
        let mut axis = Self {
            origin,
            forward: (dx / l, dz / l),
            half_width: 0.0,
            mid: 0.0,
        };
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for p in &obs.points {
            let a = axis.across(p.x, p.z);
            lo = lo.min(a);
            hi = hi.max(a);
        }
        if lo <= hi {
            axis.half_width = (hi - lo) * 0.5;
            axis.mid = (hi + lo) * 0.5;
        }
        Some(axis)
    }

    /// Metres from the own bases toward the enemy's.
    pub fn along(&self, x: f32, z: f32) -> f32 {
        (x - self.origin.0) * self.forward.0 + (z - self.origin.1) * self.forward.1
    }

    /// Metres to the side of the axis.
    pub fn across(&self, x: f32, z: f32) -> f32 {
        (z - self.origin.1) * self.forward.0 - (x - self.origin.0) * self.forward.1
    }

    /// Whether `(x, z)` lies on a flank: the outer thirds of the front.
    pub fn on_flank(&self, x: f32, z: f32) -> bool {
        self.half_width > 1.0 && (self.across(x, z) - self.mid).abs() > self.half_width / 3.0
    }
}

/// Who takes care of which points in a team of three or four. The default (empty) plan is a
/// smaller team's: no lanes, every point costs what it did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LanePlan {
    /// This player's lane, counted across the front.
    pub lane: usize,
    /// Lanes in all (the team's size); 0 without lanes.
    pub lanes: usize,
    /// Each contested point's lane, in point order.
    of_point: Vec<(PointId, usize)>,
    /// Where one lane ends and the next begins, across the axis (`lanes - 1` values).
    borders: Vec<f32>,
    axis: Option<FrontAxis>,
    /// Points a teammate is already taking in peace.
    taken_care: Vec<PointId>,
    /// Points next door everyone helps with, and those only anti-tank squads help with.
    relief: Vec<PointId>,
    armor_relief: Vec<PointId>,
}

impl LanePlan {
    pub fn new(obs: &PlayerObservation) -> Self {
        let Some(axis) = FrontAxis::of(obs) else {
            return Self::default();
        };
        let mut team: Vec<(f32, u8)> = obs
            .m71
            .seats
            .iter()
            .filter(|s| s.team == obs.team)
            .map(|s| (axis.across(s.x, s.z), s.player))
            .collect();
        let lanes = team.len();
        if lanes < LANE_MIN_TEAM {
            return Self::default();
        }
        team.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let Some(lane) = team.iter().position(|s| s.1 == obs.player_id) else {
            return Self::default();
        };
        // The points outside the bases, side by side across the front, in equal shares.
        let mut pts: Vec<(f32, PointId)> = obs
            .points
            .iter()
            .filter(|p| p.sector_id == 0 || !obs.hq_sectors.iter().any(|h| h.1 == p.sector_id))
            .map(|p| (axis.across(p.x, p.z), p.id))
            .collect();
        if pts.len() < lanes {
            return Self::default();
        }
        pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let n = pts.len();
        let of_point: Vec<(PointId, usize)> = pts
            .iter()
            .enumerate()
            .map(|(i, p)| (p.1, i * lanes / n))
            .collect();
        let borders = (1..lanes)
            .filter_map(|l| {
                let first = of_point.iter().position(|p| p.1 == l)?;
                Some((pts[first - 1].0 + pts[first].0) * 0.5)
            })
            .collect();
        let mut plan = Self {
            lane,
            lanes,
            of_point,
            borders,
            axis: Some(axis),
            ..Self::default()
        };
        plan.read_front(obs);
        plan
    }

    /// Which points teammates have in hand and which next door need help.
    fn read_front(&mut self, obs: &PlayerObservation) {
        let r2 = POINT_FIGHT_M * POINT_FIGHT_M;
        for p in &obs.points {
            let Some(gap) = self.gap(p.id) else { continue };
            let foes: Vec<&crate::ObservedEnemy> = obs
                .enemies
                .iter()
                .filter(|e| {
                    e.ticks_since_seen <= RELIEF_FRESH_TICKS && dist_sq(e.x, e.z, p.x, p.z) <= r2
                })
                .collect();
            let ours = p.owner_team == Some(obs.team);
            if !ours
                && foes.is_empty()
                && obs.m71.allies.iter().any(|a| {
                    !a.retreating
                        && !a.role.is_vehicle()
                        && dist_sq(a.x, a.z, p.x, p.z) <= 22.0 * 22.0
                })
            {
                self.taken_care.push(p.id);
            }
            if gap != 1 || foes.is_empty() {
                continue;
            }
            let near = obs
                .own_squads
                .iter()
                .filter(|s| !s.retreating && dist_sq(s.x, s.z, p.x, p.z) <= r2);
            if near.count() >= RELIEF_SQUADS {
                continue;
            }
            let threat: f32 = foes.iter().map(|e| role_power(e.role)).sum();
            let holding: f32 = obs
                .m71
                .allies
                .iter()
                .filter(|a| !a.retreating && dist_sq(a.x, a.z, p.x, p.z) <= r2)
                .map(|a| role_power(a.role))
                .sum();
            let falling = p.capture_progress < 0.999;
            if ours
                && p.kind == PointKind::Victory
                && threat >= RELIEF_THREAT
                && (falling || threat > holding)
            {
                self.relief.push(p.id);
            }
            let tanks = foes.iter().filter(|e| is_tank(e.role)).count();
            let heavy = foes
                .iter()
                .any(|e| obs.m71.heavy_armor.contains(&e.squad_id));
            if heavy || tanks >= ARMOR_PUSH_TANKS {
                self.armor_relief.push(p.id);
            }
        }
    }

    pub fn active(&self) -> bool {
        self.lanes > 0
    }

    /// The lane point `id` belongs to.
    pub fn lane_of(&self, id: PointId) -> Option<usize> {
        self.of_point.iter().find(|p| p.0 == id).map(|p| p.1)
    }

    /// The lane `(x, z)` lies in.
    pub fn lane_at(&self, x: f32, z: f32) -> Option<usize> {
        let a = self.axis?.across(x, z);
        self.active()
            .then(|| self.borders.iter().filter(|b| a >= **b).count())
    }

    fn gap(&self, id: PointId) -> Option<usize> {
        self.lane_of(id).map(|l| l.abs_diff(self.lane))
    }

    /// Whether `id` is in this player's own lane (always, without lanes).
    pub fn owns(&self, id: PointId) -> bool {
        !self.active() || self.gap(id) == Some(0)
    }

    /// Extra metres point `id` costs; `anti_tank` squads also answer an armour push.
    pub fn penalty(&self, id: PointId, anti_tank: bool) -> f32 {
        let Some(gap) = self.gap(id) else { return 0.0 };
        if self.relief.contains(&id) || (anti_tank && self.armor_relief.contains(&id)) {
            return 0.0;
        }
        let busy = if self.taken_care.contains(&id) {
            ALLY_TAKING_M
        } else {
            0.0
        };
        (gap as f32 * LANE_STEP_M).min(LANE_MAX_M) + busy
    }

    /// Whether a tank or AT gun at `(sx, sz)` goes for an enemy at `(x, z)`: one near by, in
    /// its own lane, or at a point next door that called for help.
    pub fn engages(&self, obs: &PlayerObservation, sx: f32, sz: f32, x: f32, z: f32) -> bool {
        if !self.active()
            || dist_sq(sx, sz, x, z) <= LANE_ENGAGE_M * LANE_ENGAGE_M
            || self.lane_at(x, z) == Some(self.lane)
        {
            return true;
        }
        let r2 = POINT_FIGHT_M * POINT_FIGHT_M;
        obs.points
            .iter()
            .filter(|p| self.relief.contains(&p.id) || self.armor_relief.contains(&p.id))
            .any(|p| dist_sq(p.x, p.z, x, z) <= r2)
    }
}

fn is_tank(role: SquadRole) -> bool {
    crate::ai_observed_dangers::is_tank_role(role)
}

// ---------------------------------------------------------------------------- BUG-304

/// Seconds between two mines of one player, and munitions kept back for grenades.
pub const MINE_GAP_SECS: u64 = 75;
pub const MINE_RESERVE_MUN: f32 = 60.0;
/// Both with an enemy sweeper about: twice the gap, and this much more kept back.
pub const MINE_SWEEPER_RESERVE_MUN: f32 = 60.0;
/// A sweeper is remembered this long after it was last seen (s).
pub const SWEEPER_MEMORY_SECS: u64 = 180;
/// A spot where the engineer was seen or shot at is left alone this long (s).
pub const MINE_SPOT_BURNED_SECS: u64 = 120;
/// No mine starts with an enemy seen in the last 10 s this near the spot or the squad (m).
pub const MINE_SAFE_M: f32 = 50.0;
/// Mines of the team stand at least this far apart (m).
pub const MINE_SPACING_M: f32 = 20.0;
/// An engineer walks at most this far to lay one (m).
pub const MINE_WALK_M: f32 = 130.0;
/// A seen engineer falls back this far toward its HQ (m).
pub const MINE_FALL_BACK_M: f32 = 20.0;
/// Side (m) of a cell of the traffic memory, and how many sightings fill it.
const TRAFFIC_CELL_M: f32 = 12.0;
const TRAFFIC_FULL: f32 = 24.0;

/// Mine memory of one AI.
#[derive(Debug, Clone, Default)]
pub(crate) struct AiM71 {
    /// Seen enemies per map cell: `[on foot, vehicles]`.
    traffic: std::collections::BTreeMap<(i16, i16), [u16; 2]>,
    /// Mines ordered so far (every third may go on a forward choke).
    pub(crate) laid: u32,
    pub(crate) last_try: u64,
    /// When an enemy sweeper was last seen.
    pub(crate) sweeper_seen: Option<u64>,
    /// Spots given up because the engineer was seen: `(x, z, tick)`.
    pub(crate) burned: Vec<(f32, f32, u64)>,
    /// Where each squad on foot was sent in the last [`COURSE_SECS`], newest last.
    courses: std::collections::BTreeMap<u32, Vec<(u64, Course)>>,
    /// When each wheeled car was last told to back off (BUG-328).
    backed: std::collections::BTreeMap<u32, u64>,
}

/// BUG-312: for this long (s) a squad on foot is not sent back to a goal it was just called
/// away from.
pub const COURSE_SECS: u64 = 5;
/// Two goals this near (m) are the same one.
const COURSE_SAME_M: f32 = 5.0;
/// A squad this near (m) the edge of a blast about to go off goes wherever it is told.
const COURSE_HAZARD_M: f32 = 6.0;

/// What a squad was sent to do.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Course {
    Walk(f32, f32),
    Point(PointId),
    Enemy(u32),
}

impl Course {
    fn of(cmd: &SimCommand) -> Option<Self> {
        match *cmd {
            SimCommand::Move { x, z, .. } | SimCommand::AttackMove { x, z, .. } => {
                Some(Self::Walk(x, z))
            }
            SimCommand::Capture { point_id, .. } => Some(Self::Point(point_id)),
            SimCommand::AttackSquad { target_id, .. } => Some(Self::Enemy(target_id)),
            _ => None,
        }
    }

    fn same(self, other: Self) -> bool {
        match (self, other) {
            (Self::Walk(ax, az), Self::Walk(bx, bz)) => {
                dist_sq(ax, az, bx, bz) <= COURSE_SAME_M * COURSE_SAME_M
            }
            (a, b) => a == b,
        }
    }
}

fn cell(x: f32, z: f32) -> (i16, i16) {
    (
        (x / TRAFFIC_CELL_M).floor() as i16,
        (z / TRAFFIC_CELL_M).floor() as i16,
    )
}

fn secs(s: u64) -> u64 {
    s * u64::from(SIM_TICK_HZ)
}

impl AiM71 {
    /// Remember where the enemy walks and drives, and whether he brought a sweeper.
    pub(crate) fn watch(&mut self, obs: &PlayerObservation) {
        for e in obs
            .enemies
            .iter()
            .filter(|e| e.ticks_since_seen == 0 && !e.garrisoned)
        {
            let n = &mut self.traffic.entry(cell(e.x, e.z)).or_default()
                [usize::from(e.role.is_vehicle())];
            *n = n.saturating_add(1);
        }
        if !obs.m71.enemy_sweepers.is_empty() {
            self.sweeper_seen = Some(obs.tick);
        }
        self.burned
            .retain(|b| obs.tick.saturating_sub(b.2) < secs(MINE_SPOT_BURNED_SECS));
    }

    /// Whether an enemy mine sweeper was in the fight lately.
    pub(crate) fn sweepers_about(&self, tick: u64) -> bool {
        self.sweeper_seen
            .is_some_and(|t| tick.saturating_sub(t) < secs(SWEEPER_MEMORY_SECS))
    }

    /// How busy the ground round `(x, z)` is with what `target` mines catch, 0 to 1.
    fn traffic_at(&self, x: f32, z: f32, target: MineTarget) -> f32 {
        let (cx, cz) = cell(x, z);
        let mut n = 0.0;
        for dx in -1..=1 {
            for dz in -1..=1 {
                if let Some(c) = self.traffic.get(&(cx + dx, cz + dz)) {
                    n += match target {
                        MineTarget::Infantry => f32::from(c[0]),
                        MineTarget::Vehicles => f32::from(c[1]) * 3.0,
                        MineTarget::Both => f32::from(c[0]) + f32::from(c[1]) * 3.0,
                    };
                }
            }
        }
        (n / TRAFFIC_FULL).min(1.0)
    }

    fn vehicles_seen(&self) -> bool {
        self.traffic.values().any(|c| c[1] > 0)
    }

    /// BUG-312: a squad that two rules pull two ways (a capture here, an enemy there, every
    /// half second) used to take a step toward each in turn and get nowhere. An order back to
    /// a goal the squad was called away from in the last [`COURSE_SECS`] is dropped, with
    /// what was queued behind it: the squad carries on with its newest one. An idle squad,
    /// one that runs home and one beside a live grenade take every order, and an `urgent`
    /// one always goes.
    ///
    /// BUG-324: a squad that crawls the last metres to its goal, out of any fight, gets there
    /// first. An Infantry Section in the wire 4 m from a victory point on Nordwind was sent
    /// to another point and crawled all the way back out.
    pub(crate) fn hold_course(
        &mut self,
        obs: &PlayerObservation,
        cmds: &mut Vec<SimCommand>,
        urgent: impl Fn(&SimCommand) -> bool,
    ) {
        let now = obs.tick;
        self.courses.retain(|_, c| {
            c.retain(|(t, _)| now.saturating_sub(*t) < secs(COURSE_SECS));
            !c.is_empty()
        });
        self.backed
            .retain(|_, t| now.saturating_sub(*t) < secs(COURSE_SECS));
        let mut dropped: Vec<u32> = Vec::new();
        cmds.retain(|cmd| {
            if let SimCommand::Queued(inner) = cmd {
                return !inner.squad_id().is_some_and(|id| dropped.contains(&id));
            }
            let Some(id) = cmd.squad_id() else {
                return true;
            };
            // BUG-328: a car that backs off from something does so for a while. A Scout Car in
            // a lane on City 17 was sent forward and back every 2.6 s and got nowhere.
            if obs.m71.wheeled.contains(&id) {
                if matches!(cmd, SimCommand::ReverseMove { .. }) {
                    self.backed.insert(id, now);
                } else if matches!(cmd, SimCommand::Move { .. } | SimCommand::AttackMove { .. })
                    && !urgent(cmd)
                    && self
                        .backed
                        .get(&id)
                        .is_some_and(|t| now.saturating_sub(*t) < secs(COURSE_SECS))
                    && obs.own_squads.iter().any(|s| {
                        s.id == id && !s.idle && matches!(s.order, OrderKind::ReverseMove { .. })
                    })
                {
                    dropped.push(id);
                    return false;
                }
            }
            let Some(course) = Course::of(cmd) else {
                return true;
            };
            let Some(s) = obs
                .own_squads
                .iter()
                .find(|s| s.id == id && !s.role.is_vehicle())
            else {
                return true;
            };
            let past = self.courses.entry(id).or_default();
            let hazard = obs.incoming_hazards.iter().any(|h| {
                let r = h.radius + COURSE_HAZARD_M;
                dist_sq(h.x, h.z, s.x, s.z) <= r * r
            });
            if s.idle || s.retreating || hazard {
                past.clear();
            }
            if let Some(last) = past.last_mut().filter(|(_, c)| c.same(course)) {
                // Still going there: it is called away from it now at the earliest.
                last.0 = now;
                return true;
            }
            if urgent(cmd) {
                past.retain(|(_, c)| !c.same(course));
            } else if past.iter().any(|(_, c)| c.same(course))
                || (!s.in_combat && !hazard && obs.m71.crawling_in.contains(&id))
            {
                dropped.push(id);
                return false;
            }
            past.push((now, course));
            true
        });
    }

    /// Give up every mine whose engineer was seen or shot at, for the full refund. Runs
    /// before the think's other rules, so a squad that has to run home still does.
    pub(crate) fn abort_seen(
        &mut self,
        obs: &PlayerObservation,
        runs_home: impl Fn(&ObservedSquad) -> bool,
        cmds: &mut Vec<SimCommand>,
        handled: &mut Vec<u32>,
    ) {
        for site in obs.defense_sites.iter().filter(|d| d.kind.is_mine()) {
            let workers: Vec<&ObservedSquad> = obs
                .own_squads
                .iter()
                .filter(|s| s.order == OrderKind::ConstructDefense(site.id))
                .collect();
            let foe_at = |r: f32, age: u64| {
                obs.enemies.iter().any(|e| {
                    e.ticks_since_seen <= age && dist_sq(e.x, e.z, site.x, site.z) <= r * r
                })
            };
            let seen = |s: &ObservedSquad| {
                s.in_combat
                    || s.suppression > 0.05
                    || s.retreating
                    || obs.m71.spotted.contains(&s.id)
                    || obs
                        .m68b
                        .recon
                        .iter()
                        .any(|r| dist_sq(r.x, r.z, s.x, s.z) <= r.radius * r.radius)
            };
            // Nobody on it and the enemy on the spot: nobody goes back to finish it either.
            let lost = if workers.is_empty() {
                foe_at(MINE_SAFE_M, 40)
            } else {
                workers.iter().any(|s| seen(s))
            };
            if !lost && !foe_at(20.0, 8) {
                continue;
            }
            cmds.push(SimCommand::CancelFieldDefense {
                defense_id: site.id,
            });
            self.burned.push((site.x, site.z, obs.tick));
            for s in workers {
                if s.retreating || handled.contains(&s.id) || retreats(cmds, s.id) || runs_home(s) {
                    continue;
                }
                clear_orders(cmds, s.id);
                let d = dist_sq(s.x, s.z, obs.hq.0, obs.hq.1).sqrt();
                if d > MINE_FALL_BACK_M {
                    let t = MINE_FALL_BACK_M / d;
                    cmds.push(SimCommand::Move {
                        squad_id: s.id,
                        x: s.x + (obs.hq.0 - s.x) * t,
                        z: s.z + (obs.hq.1 - s.z) * t,
                        facing: None,
                    });
                }
                handled.push(s.id);
            }
        }
    }

    /// One mine, when an engineer of `free` has nothing better to do, the bank allows it and
    /// a good spot is quiet. `cap`: mines of this player standing at once.
    pub(crate) fn lay(
        &mut self,
        obs: &PlayerObservation,
        lanes: &LanePlan,
        cap: usize,
        free: impl Fn(&ObservedSquad) -> bool,
    ) -> Option<SimCommand> {
        let sweepers = self.sweepers_about(obs.tick);
        let gap = secs(MINE_GAP_SECS) * if sweepers { 2 } else { 1 };
        if obs.m71.own_mines as usize >= cap
            || (self.laid > 0 && obs.tick.saturating_sub(self.last_try) < gap)
            || obs.defense_sites.iter().any(|d| d.kind.is_mine())
        {
            return None;
        }
        let reserve = MINE_RESERVE_MUN
            + if sweepers {
                MINE_SWEEPER_RESERVE_MUN
            } else {
                0.0
            };
        let axis = FrontAxis::of(obs);
        let armor = self.vehicles_seen();
        let quiet = |x: f32, z: f32| {
            !obs.enemies.iter().any(|e| {
                e.ticks_since_seen <= secs(10)
                    && dist_sq(e.x, e.z, x, z) <= MINE_SAFE_M * MINE_SAFE_M
            })
        };
        // Every third mine may go on a forward choke in the middle.
        let choke_turn = self.laid % 3 == 2;
        let spot_value = |m: &MineSpot| -> Option<f32> {
            let pt = obs
                .points
                .iter()
                .find(|p| p.id == m.point_id && p.owner_team == Some(obs.team))?;
            let base = match m.side {
                MineSide::Backline => 0.9,
                // With a sweeper in the fight mines only go behind the team's own points.
                MineSide::Forward if sweepers => return None,
                MineSide::Forward if axis.is_some_and(|a| a.on_flank(pt.x, pt.z)) => 1.0,
                MineSide::Forward if choke_turn => 1.1,
                MineSide::Forward => return None,
            };
            let clear = quiet(m.x, m.z)
                && !obs
                    .m71
                    .team_mines
                    .iter()
                    .any(|t| dist_sq(t.0, t.1, m.x, m.z) < MINE_SPACING_M * MINE_SPACING_M)
                && !self
                    .burned
                    .iter()
                    .any(|b| dist_sq(b.0, b.1, m.x, m.z) < MINE_SPACING_M * MINE_SPACING_M)
                && !obs
                    .m60
                    .known_mines
                    .iter()
                    .any(|k| dist_sq(k.x, k.z, m.x, m.z) < 8.0 * 8.0);
            let worth = if matches!(pt.kind, PointKind::Victory | PointKind::Fuel) {
                0.3
            } else {
                0.0
            };
            clear.then(|| base + worth - lanes.penalty(m.point_id, false) * 0.01)
        };
        let spots: Vec<(&MineSpot, f32)> = obs
            .m71
            .mine_spots
            .iter()
            .filter_map(|m| spot_value(m).map(|v| (m, v)))
            .collect();
        let mut best: Option<(f32, SimCommand)> = None;
        for o in &obs.m71.mine_options {
            if obs.resources.munitions < o.cost_mun + reserve {
                continue;
            }
            let Some(s) = obs
                .own_squads
                .iter()
                .find(|s| s.id == o.squad_id && free(s))
            else {
                continue;
            };
            if s.suppression > 0.05 || s.hp_ratio < 0.6 || !quiet(s.x, s.z) {
                continue;
            }
            let kind = match o.target {
                MineTarget::Both => 0.3,
                MineTarget::Vehicles if armor => 0.4,
                MineTarget::Infantry if !armor => 0.2,
                _ => 0.0,
            };
            for &(m, value) in &spots {
                let d = dist_sq(s.x, s.z, m.x, m.z).sqrt();
                if d > MINE_WALK_M {
                    continue;
                }
                let score = value + kind + self.traffic_at(m.x, m.z, o.target) - d * 0.008;
                if best.as_ref().is_none_or(|b| score > b.0) {
                    let cmd = SimCommand::BuildRetailConstruction {
                        squad_id: s.id,
                        ebp: o.ebp.clone(),
                        x: m.x,
                        z: m.z,
                        yaw: m.yaw + std::f32::consts::FRAC_PI_2,
                    };
                    best = Some((score, cmd));
                }
            }
        }
        let (_, cmd) = best?;
        self.laid += 1;
        self.last_try = obs.tick;
        Some(cmd)
    }
}
