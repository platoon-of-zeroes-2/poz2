//! Milestone 45: the zero-cheat AI skill ladder (levels 1 to 20) and the spatial reasoning
//! the higher levels think with.
//!
//! Every level plays with exactly what a human player has: the same starting resources,
//! income, popcap, unit stats and fog of war. [`crate::TacticalAiController`] only ever
//! *reads* a [`PlayerObservation`] and *returns* [`crate::SimCommand`]s, so no level can
//! touch the economy or see through the fog. A level is pure speed and intellect:
//!
//! * **Speed**: how often the AI thinks ([`AiSkill::think_every_ticks`], 3 s at level 1,
//!   1 s at level 10, 0.375 s from level 18) and how many unit orders it can give per think
//!   ([`AiSkill::orders_per_think`]), the AI's APM.
//! * **Intellect**: which tactics it knows ([`AiSkill`] gates), how long it remembers
//!   spotted guns ([`AiSkill::threat_memory_ticks`]), and the maps it reasons over: the
//!   MG / AT danger-arc [`InfluenceMap`], [`cutoff_points`] on the public sector map, the
//!   scouted [`EnemyIntel`] counter book, grenade [`dodge_point`]s and front-armor
//!   [`kite_point`]s.

use poz2_map::portable_math::PortableMath;
use crate::{
    ObservedHazard, ObservedSquad, PlayerObservation, PointKind, SIM_TICK_HZ, SquadRole, TeamId,
    dist_sq,
};

/// An AI difficulty level, `1` (a raw beginner) to `20` (near unbeatable). Default `10`, a
/// solid club player. Levels only change speed and intellect, never resources (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AiLevel(pub u8);

impl AiLevel {
    pub const MIN: u8 = 1;
    pub const MAX: u8 = 20;
    pub const DEFAULT: u8 = 10;

    /// `level` clamped into `1..=20`.
    pub fn new(level: u8) -> Self {
        Self(level.clamp(Self::MIN, Self::MAX))
    }

    /// The clamped level number (a hand-built `AiLevel(0)` reads as 1).
    pub fn get(self) -> u8 {
        self.0.clamp(Self::MIN, Self::MAX)
    }

    pub fn skill(self) -> AiSkill {
        AiSkill::for_level(self)
    }
}

impl Default for AiLevel {
    fn default() -> Self {
        Self(Self::DEFAULT)
    }
}

impl From<u8> for AiLevel {
    fn from(level: u8) -> Self {
        Self::new(level)
    }
}

/// Everything a level changes. All of it is cognition and reaction; there is deliberately
/// no resource, income, popcap, stat or vision field here.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AiSkill {
    pub level: u8,
    /// Ticks between two thinks (8 ticks = 1 s): 24 at level 1, 8 at 10, 3 from 18 on.
    pub think_every_ticks: u64,
    /// Unit (micro) orders the AI can give in one think: 2 at level 1, 8 at 10, 48 at 20.
    /// Production, research and engineer build orders do not count.
    pub orders_per_think: usize,
    /// Seconds before one squad uses the same ability again: 36 at level 1, 20 at 10, 12 at 20.
    pub ability_cooldown_secs: u64,
    /// How long a spotted MG, AT gun or tank stays on the danger map: 8 s at level 1, 25 s
    /// from level 15.
    pub threat_memory_ticks: u64,
    /// Fights from green / yellow cover instead of attack-moving in the open (level 5+).
    pub seeks_cover: bool,
    /// Pulls wounded squads out before they are wiped (level 5+); below that it retreats
    /// only on the last man.
    pub preserves_squads: bool,
    /// Throws AT snares, smokes MGs that pin a friend, flanks pinning MGs (level 5+).
    pub uses_snares: bool,
    pub smoke_flanks: bool,
    /// Sends hurt vehicles home for repairs (level 5+; from level 10 on by the rules of
    /// Milestone 85, BUG-546).
    pub repairs_vehicles: bool,
    /// Reverses hurt vehicles home nose-first instead of turning (level 10+).
    pub reverse_kites: bool,
    /// Plans infantry routes and objectives around remembered MG firing arcs (level 10+).
    pub avoids_mg_arcs: bool,
    /// Garrisons houses overlooking victory and fuel points (level 10+).
    pub garrisons: bool,
    /// Lays mines on approach lanes and sandbags on open points (level 10+).
    pub fieldcraft: bool,
    /// Builds counters to the enemy units it has scouted, and saves for its next tier, its
    /// medics and its weapons (level 10+).
    pub counter_picks: bool,
    /// Steps out of the way of visible incoming grenades, satchels and shells, and off
    /// burning ground (level 10+; 14 before Milestone 85, BUG-543).
    pub dodges_grenades: bool,
    /// Adds AT gun / tank danger cones and sector cutoff targeting to the map (level 15+).
    pub full_influence: bool,
    /// Vehicles with smoke dischargers use them when they are hit hard (level 15+).
    pub strict_front_armor: bool,
    /// Stages infantry and armor together and pushes in one wave where it is twice as
    /// strong as what it has seen there (level 15+).
    pub combined_arms: bool,
    /// Salvages wrecks and recrews abandoned team weapons (level 15+).
    pub salvages: bool,
}

impl AiSkill {
    pub fn for_level(level: AiLevel) -> Self {
        let l = level.get();
        let lf = f32::from(l);
        let think = if l <= 10 {
            24.0 - (lf - 1.0) * 16.0 / 9.0
        } else {
            8.0 - (lf - 10.0) * 0.6
        };
        let orders = if l <= 10 {
            2.0 + (lf - 1.0) * 6.0 / 9.0
        } else {
            8.0 + (lf - 10.0) * 4.0
        };
        let cooldown = if l <= 10 {
            36.0 - (lf - 1.0) * 16.0 / 9.0
        } else {
            20.0 - (lf - 10.0) * 0.8
        };
        let memory_secs = (8.0 + (lf - 1.0) * 17.0 / 14.0).min(25.0);
        Self {
            level: l,
            // M85: a think every 2 ticks (level 20 until then) lost 48 to 52 against level 18.
            think_every_ticks: (think.round() as u64).max(3),
            orders_per_think: orders.round() as usize,
            ability_cooldown_secs: cooldown.round() as u64,
            threat_memory_ticks: (memory_secs * SIM_TICK_HZ as f32).round() as u64,
            seeks_cover: l >= 5,
            preserves_squads: l >= 5,
            uses_snares: l >= 5,
            smoke_flanks: l >= 5,
            repairs_vehicles: l >= 5,
            reverse_kites: l >= 10,
            avoids_mg_arcs: l >= 10,
            garrisons: l >= 10,
            fieldcraft: l >= 10,
            counter_picks: l >= 10,
            dodges_grenades: l >= 10,
            full_influence: l >= 15,
            strict_front_armor: l >= 15,
            combined_arms: l >= 15,
            salvages: l >= 15,
        }
    }

    /// Reaction time to a newly visible event, in seconds (one think).
    pub fn reaction_secs(&self) -> f32 {
        self.think_every_ticks as f32 / SIM_TICK_HZ as f32
    }
}

// ---------------------------------------------------------------------------------------
// Threat memory and the danger-arc influence map.

/// What a remembered threat endangers and how its fire is shaped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreatKind {
    /// Heavy machine gun: a suppression cone for infantry.
    MachineGun,
    /// Garrisoned house or bunker: all-round infantry danger.
    Garrison,
    /// AT gun or tank destroyer: a narrow cone for vehicles.
    AntiTank,
    /// Tank or assault gun: all-round danger for vehicles, some for infantry.
    Armor,
}

impl ThreatKind {
    pub fn of(role: SquadRole, garrisoned: bool) -> Option<Self> {
        if garrisoned {
            return Some(Self::Garrison);
        }
        match role {
            SquadRole::MachineGun => Some(Self::MachineGun),
            SquadRole::AtGun | SquadRole::TankDestroyer => Some(Self::AntiTank),
            SquadRole::LightTank | SquadRole::AssaultGun => Some(Self::Armor),
            _ => None,
        }
    }

    /// Reach of the threat's fire (m).
    pub fn range(self) -> f32 {
        match self {
            Self::MachineGun => 46.0,
            Self::Garrison => 36.0,
            Self::AntiTank => 52.0,
            Self::Armor => 42.0,
        }
    }

    /// Half angle of its firing arc (rad); `PI` is all-round.
    pub fn half_arc(self) -> f32 {
        match self {
            // Retail HMG arcs are about 100 degrees wide before the team pivots.
            Self::MachineGun => 0.95,
            Self::AntiTank => 0.6,
            Self::Garrison | Self::Armor => std::f32::consts::PI,
        }
    }

    /// `(infantry danger, vehicle danger)` at the muzzle.
    pub fn weights(self) -> (f32, f32) {
        match self {
            Self::MachineGun => (1.0, 0.0),
            Self::Garrison => (0.8, 0.1),
            Self::AntiTank => (0.15, 1.0),
            Self::Armor => (0.45, 0.8),
        }
    }

    /// Known to a level 10-14 map (MG arcs and garrisons only) or only to the full map.
    pub fn needs_full_map(self) -> bool {
        matches!(self, Self::AntiTank | Self::Armor)
    }
}

/// A remembered enemy gun: where it was, which way it was facing (toward the friendly
/// squads it was shooting at), and when it was last seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThreatMark {
    pub squad_id: u32,
    pub kind: ThreatKind,
    pub x: f32,
    pub z: f32,
    /// Firing direction as a sim yaw (`atan2(dx, dz)`).
    pub aim: f32,
    pub seen_tick: u64,
}

impl ThreatMark {
    /// Whether `(x, z)` sits inside this threat's range and arc.
    pub fn covers(&self, x: f32, z: f32) -> bool {
        let r = self.kind.range();
        let d2 = dist_sq(self.x, self.z, x, z);
        if d2 > r * r {
            return false;
        }
        if d2 < 9.0 || self.kind.half_arc() >= std::f32::consts::PI {
            return true;
        }
        angle_diff((x - self.x).patan2(z - self.z), self.aim).abs() <= self.kind.half_arc()
    }
}

/// Signed smallest difference `a - b` of two angles, in `[-PI, PI]`.
pub fn angle_diff(a: f32, b: f32) -> f32 {
    let mut d = (a - b) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d
}

/// Influence grid cell size (m).
pub const INFLUENCE_CELL_M: f32 = 14.0;
/// Danger above this makes a route or a spot "covered by fire".
pub const DANGER_HIGH: f32 = 0.45;

/// A per-AI 2D danger grid painted from remembered threats, strictly from what the
/// observation showed (enemies in sight, and the sim's own short last-seen memory).
#[derive(Debug, Clone, Default)]
pub struct InfluenceMap {
    pub cols: usize,
    pub rows: usize,
    pub half_w: f32,
    pub half_h: f32,
    /// Infantry danger per cell (MG arcs, garrisons, tanks).
    pub infantry: Vec<f32>,
    /// Vehicle danger per cell (AT cones, tanks).
    pub vehicle: Vec<f32>,
    pub threats: Vec<ThreatMark>,
    /// Ticks a threat is remembered after it was last seen.
    pub memory_ticks: u64,
    /// Whether AT / armor cones are tracked (level 15+).
    pub full: bool,
    pub tick: u64,
}

impl InfluenceMap {
    pub fn new(memory_ticks: u64, full: bool) -> Self {
        Self {
            memory_ticks,
            full,
            ..Default::default()
        }
    }

    /// Fold this observation's enemies into the threat memory, forget stale threats, and
    /// repaint the grid.
    pub fn update(&mut self, obs: &PlayerObservation) {
        let (hw, hh) = if obs.map_half_extent.0 > 1.0 && obs.map_half_extent.1 > 1.0 {
            obs.map_half_extent
        } else {
            (256.0, 256.0)
        };
        let cols = ((hw * 2.0 / INFLUENCE_CELL_M).ceil() as usize).clamp(1, 160);
        let rows = ((hh * 2.0 / INFLUENCE_CELL_M).ceil() as usize).clamp(1, 160);
        if cols != self.cols || rows != self.rows {
            self.cols = cols;
            self.rows = rows;
            self.infantry = vec![0.0; cols * rows];
            self.vehicle = vec![0.0; cols * rows];
        }
        self.half_w = hw;
        self.half_h = hh;
        self.tick = obs.tick;

        for e in &obs.enemies {
            let Some(kind) = ThreatKind::of(e.role, e.garrisoned) else {
                // A remembered gun whose squad now shows as something else (dead and the
                // id reused never happens; a garrison left) keeps its old mark until stale.
                continue;
            };
            if kind.needs_full_map() && !self.full {
                continue;
            }
            let seen = obs.tick.saturating_sub(e.ticks_since_seen);
            let aim = aim_toward_friends(obs, e.x, e.z);
            match self.threats.iter_mut().find(|t| t.squad_id == e.squad_id) {
                Some(t) => {
                    if seen >= t.seen_tick {
                        t.x = e.x;
                        t.z = e.z;
                        t.kind = kind;
                        if e.ticks_since_seen == 0 {
                            t.aim = aim;
                        }
                        t.seen_tick = seen;
                    }
                }
                None => self.threats.push(ThreatMark {
                    squad_id: e.squad_id,
                    kind,
                    x: e.x,
                    z: e.z,
                    aim,
                    seen_tick: seen,
                }),
            }
        }
        let memory = self.memory_ticks.max(1);
        let now = obs.tick;
        self.threats
            .retain(|t| now.saturating_sub(t.seen_tick) <= memory);
        self.threats.sort_by_key(|t| t.squad_id);
        self.paint();
    }

    fn paint(&mut self) {
        self.infantry.iter_mut().for_each(|v| *v = 0.0);
        self.vehicle.iter_mut().for_each(|v| *v = 0.0);
        let memory = self.memory_ticks.max(1) as f32;
        for t in &self.threats {
            let age = self.tick.saturating_sub(t.seen_tick) as f32;
            let fresh = (1.0 - age / memory).clamp(0.15, 1.0);
            let (wi, wv) = t.kind.weights();
            let r = t.kind.range();
            let (c0, r0) = self.cell_of(t.x - r, t.z - r);
            let (c1, r1) = self.cell_of(t.x + r, t.z + r);
            for row in r0..=r1 {
                for col in c0..=c1 {
                    let (cx, cz) = self.cell_centre(col, row);
                    if !t.covers(cx, cz) {
                        continue;
                    }
                    let d = dist_sq(t.x, t.z, cx, cz).sqrt();
                    let falloff = 1.0 - 0.5 * (d / r).min(1.0);
                    let i = row * self.cols + col;
                    self.infantry[i] += wi * fresh * falloff;
                    self.vehicle[i] += wv * fresh * falloff;
                }
            }
        }
    }

    fn cell_of(&self, x: f32, z: f32) -> (usize, usize) {
        let col = ((x + self.half_w) / INFLUENCE_CELL_M).floor();
        let row = ((z + self.half_h) / INFLUENCE_CELL_M).floor();
        (
            (col.max(0.0) as usize).min(self.cols.saturating_sub(1)),
            (row.max(0.0) as usize).min(self.rows.saturating_sub(1)),
        )
    }

    fn cell_centre(&self, col: usize, row: usize) -> (f32, f32) {
        (
            -self.half_w + (col as f32 + 0.5) * INFLUENCE_CELL_M,
            -self.half_h + (row as f32 + 0.5) * INFLUENCE_CELL_M,
        )
    }

    /// Infantry danger at `(x, z)`: the painted cell plus an exact arc test, so a spot just
    /// outside an MG's cone reads as safe even when its cell straddles the edge.
    pub fn infantry_danger(&self, x: f32, z: f32) -> f32 {
        self.point_danger(x, z, false)
    }

    pub fn vehicle_danger(&self, x: f32, z: f32) -> f32 {
        self.point_danger(x, z, true)
    }

    fn point_danger(&self, x: f32, z: f32, vehicle: bool) -> f32 {
        if self.threats.is_empty() || self.cols == 0 {
            return 0.0;
        }
        let (col, row) = self.cell_of(x, z);
        let painted = if vehicle {
            self.vehicle[row * self.cols + col]
        } else {
            self.infantry[row * self.cols + col]
        };
        if painted <= 0.0 {
            return 0.0;
        }
        // Exact: only threats that really cover the spot.
        let memory = self.memory_ticks.max(1) as f32;
        self.threats
            .iter()
            .filter(|t| t.covers(x, z))
            .map(|t| {
                let age = self.tick.saturating_sub(t.seen_tick) as f32;
                let fresh = (1.0 - age / memory).clamp(0.15, 1.0);
                let (wi, wv) = t.kind.weights();
                let d = dist_sq(t.x, t.z, x, z).sqrt();
                (if vehicle { wv } else { wi })
                    * fresh
                    * (1.0 - 0.5 * (d / t.kind.range()).min(1.0))
            })
            .sum()
    }

    /// Peak danger walking the straight line `a -> b` (sampled every 6 m).
    pub fn route_danger(&self, ax: f32, az: f32, bx: f32, bz: f32, vehicle: bool) -> f32 {
        if self.threats.is_empty() {
            return 0.0;
        }
        let len = dist_sq(ax, az, bx, bz).sqrt();
        let steps = ((len / 6.0).ceil() as usize).clamp(1, 40);
        (0..=steps)
            .map(|k| {
                let f = k as f32 / steps as f32;
                self.point_danger(ax + (bx - ax) * f, az + (bz - az) * f, vehicle)
            })
            .fold(0.0, f32::max)
    }

    /// A waypoint that walks around fire on the way from `(fx, fz)` to `(tx, tz)`, or `None`
    /// when the direct route is already safe (or nothing is safer).
    pub fn safe_waypoint(
        &self,
        fx: f32,
        fz: f32,
        tx: f32,
        tz: f32,
        vehicle: bool,
    ) -> Option<(f32, f32)> {
        let direct = self.route_danger(fx, fz, tx, tz, vehicle);
        if direct < DANGER_HIGH * 0.5 {
            return None;
        }
        let dist = dist_sq(fx, fz, tx, tz).sqrt();
        let mut best: Option<(f32, f32, f32)> = None;
        for ring in [20.0f32, 30.0] {
            for k in 0..16 {
                let a = k as f32 * std::f32::consts::TAU / 16.0;
                let (wx, wz) = (tx + a.psin() * ring, tz + a.pcos() * ring);
                if !self.inside(wx, wz) {
                    continue;
                }
                let d1 = self.route_danger(fx, fz, wx, wz, vehicle);
                let d2 = self.route_danger(wx, wz, tx, tz, vehicle);
                let walk = dist_sq(fx, fz, wx, wz).sqrt() + ring;
                let cost = d1 * 100.0 + d2 * 60.0 + walk * 0.12;
                if best.is_none_or(|b| cost < b.0) {
                    best = Some((cost, wx, wz));
                }
            }
        }
        let direct_cost = direct * 160.0 + dist * 0.12;
        best.filter(|b| b.0 < direct_cost * 0.75)
            .map(|b| (b.1, b.2))
    }

    /// A spot `dist` metres from threat `t` and outside its arc, on the side of the
    /// squad at `(sx, sz)`, reached by the safest route. For flanking an MG.
    pub fn flank_spot(&self, t: &ThreatMark, sx: f32, sz: f32, dist: f32) -> (f32, f32) {
        let mut best: Option<(f32, f32, f32)> = None;
        for k in 0..24 {
            let a = k as f32 * std::f32::consts::TAU / 24.0;
            let off = angle_diff(a, t.aim).abs();
            if off <= t.kind.half_arc() + 0.3 {
                continue;
            }
            let (x, z) = (t.x + a.psin() * dist, t.z + a.pcos() * dist);
            if !self.inside(x, z) {
                continue;
            }
            let walk = dist_sq(sx, sz, x, z).sqrt();
            let cost = self.route_danger(sx, sz, x, z, false) * 120.0 + walk * 0.25;
            if best.is_none_or(|b| cost < b.0) {
                best = Some((cost, x, z));
            }
        }
        best.map_or_else(
            || {
                let a = t.aim + std::f32::consts::PI;
                (t.x + a.psin() * dist, t.z + a.pcos() * dist)
            },
            |b| (b.1, b.2),
        )
    }

    /// The remembered threat of `kind` nearest `(x, z)` within `radius`.
    pub fn nearest_threat(
        &self,
        x: f32,
        z: f32,
        radius: f32,
        kind: &[ThreatKind],
    ) -> Option<&ThreatMark> {
        self.threats
            .iter()
            .filter(|t| kind.contains(&t.kind) && dist_sq(t.x, t.z, x, z) <= radius * radius)
            .min_by(|a, b| {
                dist_sq(a.x, a.z, x, z)
                    .total_cmp(&dist_sq(b.x, b.z, x, z))
                    .then(a.squad_id.cmp(&b.squad_id))
            })
    }

    fn inside(&self, x: f32, z: f32) -> bool {
        x.abs() <= self.half_w - 4.0 && z.abs() <= self.half_h - 4.0
    }
}

/// Which way a gun at `(x, z)` is most likely facing: toward the nearest friendly squad,
/// else toward the observer's HQ (it was set up against the way we come).
fn aim_toward_friends(obs: &PlayerObservation, x: f32, z: f32) -> f32 {
    let target = obs
        .own_squads
        .iter()
        .filter(|s| !s.retreating)
        .min_by(|a, b| {
            dist_sq(a.x, a.z, x, z)
                .total_cmp(&dist_sq(b.x, b.z, x, z))
                .then(a.id.cmp(&b.id))
        })
        .filter(|s| dist_sq(s.x, s.z, x, z) <= 70.0 * 70.0)
        .map_or(obs.hq, |s| (s.x, s.z));
    (target.0 - x).patan2(target.1 - z)
}

// ---------------------------------------------------------------------------------------
// Strategic cutoffs on the public sector map.

/// A point whose ownership decides whether two or more sectors stay supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cutoff {
    pub point_id: u32,
    /// Team holding it now.
    pub owner: Option<TeamId>,
    /// Sectors of `owner` that would lose supply if it flipped.
    pub severs: usize,
}

/// Every owned point whose loss would cut two or more of its owner's sectors off from their
/// HQ, by the sim's own supply rule (an HQ sector, then sectors owned by the team, linked
/// through the public sector adjacency). Empty without a territory map.
pub fn cutoff_points(obs: &PlayerObservation) -> Vec<Cutoff> {
    cutoff_points_severing(obs, 2)
}

/// The public sector map as the sim's supply rule reads it.
struct SectorMap<'a> {
    obs: &'a PlayerObservation,
    owners: Vec<(u8, Option<TeamId>)>,
}

impl<'a> SectorMap<'a> {
    fn new(obs: &'a PlayerObservation) -> Option<Self> {
        if obs.sector_links.is_empty() || obs.hq_sectors.is_empty() {
            return None;
        }
        let mut sectors: Vec<u8> = obs
            .points
            .iter()
            .map(|p| p.sector_id)
            .filter(|&s| s != 0)
            .collect();
        sectors.extend(obs.hq_sectors.iter().map(|h| h.1));
        sectors.sort_unstable();
        sectors.dedup();
        let mut map = Self {
            obs,
            owners: Vec::new(),
        };
        map.owners = sectors.iter().map(|&s| (s, map.base_owner(s))).collect();
        Some(map)
    }

    fn hq_team(&self, sector: u8) -> Option<TeamId> {
        self.obs
            .hq_sectors
            .iter()
            .find(|h| h.1 == sector)
            .map(|h| h.0)
    }

    /// Sector owner as the sim reads it: HQ sector, else its first non-VP point, else any.
    fn base_owner(&self, sector: u8) -> Option<TeamId> {
        if let Some(t) = self.hq_team(sector) {
            return Some(t);
        }
        let pts = &self.obs.points;
        pts.iter()
            .find(|p| p.sector_id == sector && p.kind != PointKind::Victory)
            .or_else(|| pts.iter().find(|p| p.sector_id == sector))
            .and_then(|p| p.owner_team)
    }

    fn owner(&self, sector: u8) -> Option<TeamId> {
        self.owners
            .iter()
            .find(|o| o.0 == sector)
            .and_then(|o| o.1)
    }

    /// Sectors `team` keeps in supply, with sector `flip.0` owned by `flip.1` instead.
    fn supplied(&self, team: TeamId, flip: Option<(u8, Option<TeamId>)>) -> Vec<u8> {
        let owner = |s: u8| match flip {
            Some((fs, to)) if fs == s => to,
            _ => self.owner(s),
        };
        let mut seen: Vec<u8> = self
            .obs
            .hq_sectors
            .iter()
            .filter(|h| h.0 == team)
            .map(|h| h.1)
            .collect();
        seen.sort_unstable();
        seen.dedup();
        let mut queue = seen.clone();
        while let Some(s) = queue.pop() {
            for &(a, b) in &self.obs.sector_links {
                let nb = if a == s {
                    b
                } else if b == s {
                    a
                } else {
                    continue;
                };
                if !seen.contains(&nb) && owner(nb) == Some(team) {
                    seen.push(nb);
                    queue.push(nb);
                }
            }
        }
        seen
    }
}

/// [`cutoff_points`] for every owned point whose loss severs at least `min_severs` other
/// sectors of its owner.
pub fn cutoff_points_severing(obs: &PlayerObservation, min_severs: usize) -> Vec<Cutoff> {
    let Some(map) = SectorMap::new(obs) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for pt in &obs.points {
        let s = pt.sector_id;
        if s == 0 || map.hq_team(s).is_some() {
            continue;
        }
        let Some(owner) = map.owner(s) else {
            continue;
        };
        let before = map.supplied(owner, None);
        if !before.contains(&s) {
            continue;
        }
        let after = map.supplied(owner, Some((s, Some(1 - owner.min(1)))));
        // Sectors that held points and fell out of supply (the flipped one itself excluded).
        let severs = before
            .iter()
            .filter(|&&b| b != s && !after.contains(&b) && map.hq_team(b).is_none())
            .count();
        if severs >= min_severs.max(1) {
            out.push(Cutoff {
                point_id: pt.id,
                owner: Some(owner),
                severs,
            });
        }
    }
    out
}

/// Milestone 85: the sectors whose points pay `team` once it holds them: the ones in supply
/// and their neighbours. `None` without a territory map.
pub(crate) fn supply_lines(obs: &PlayerObservation, team: TeamId) -> Option<Vec<u8>> {
    let map = SectorMap::new(obs)?;
    let mut out = map.supplied(team, None);
    let inside = out.clone();
    for &(a, b) in &obs.sector_links {
        for (from, to) in [(a, b), (b, a)] {
            if inside.contains(&from) && !out.contains(&to) {
                out.push(to);
            }
        }
    }
    Some(out)
}

/// M75 (BUG-402): points `team` does not hold whose capture would put at least one of its
/// own cut-off sectors (owned, but out of supply) back in supply, with how many.
pub fn reconnect_points(obs: &PlayerObservation, team: TeamId) -> Vec<(u32, usize)> {
    let Some(map) = SectorMap::new(obs) else {
        return Vec::new();
    };
    let before = map.supplied(team, None);
    let cut: Vec<u8> = map
        .owners
        .iter()
        .filter(|o| o.1 == Some(team) && !before.contains(&o.0))
        .map(|o| o.0)
        .collect();
    if cut.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for pt in &obs.points {
        let s = pt.sector_id;
        if s == 0 || map.hq_team(s).is_some() || map.owner(s) == Some(team) {
            continue;
        }
        let after = map.supplied(team, Some((s, Some(team))));
        let back = cut.iter().filter(|c| after.contains(c)).count();
        if back > 0 {
            out.push((pt.id, back));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------
// Micro: grenade dodges and front-armor kiting.

/// Where an infantry squad at `(sx, sz)` should sprint to get out of `hz`'s blast:
/// perpendicular to the throw, on the side it already leans to, clear of the radius with a
/// margin. `None` when the squad is already outside the blast or it goes off too soon to
/// matter.
pub fn dodge_point(sx: f32, sz: f32, hz: &ObservedHazard) -> Option<(f32, f32)> {
    dodge_to_side(sx, sz, hz, None)
}

/// [`dodge_point`] with the side forced: `Some(1.0)` or `Some(-1.0)` along the throw's
/// left-hand perpendicular, `None` for the side the squad already leans to.
fn dodge_to_side(sx: f32, sz: f32, hz: &ObservedHazard, side: Option<f32>) -> Option<(f32, f32)> {
    let margin = 3.0;
    let d = dist_sq(sx, sz, hz.x, hz.z).sqrt();
    if d > hz.radius + 1.0 || hz.secs_left < 0.1 {
        return None;
    }
    let (tx, tz) = (hz.x - hz.from_x, hz.z - hz.from_z);
    let tl = (tx * tx + tz * tz).sqrt();
    let (ux, uz) = if tl > 0.1 {
        (tx / tl, tz / tl)
    } else {
        (1.0, 0.0)
    };
    // Perpendicular to the throw line.
    let (px, pz) = (-uz, ux);
    let lateral = (sx - hz.x) * px + (sz - hz.z) * pz;
    let side = side.unwrap_or(if lateral >= 0.0 { 1.0 } else { -1.0 });
    // Signed distance to cover so the squad ends `radius + margin` out on `side`.
    let need = (side * (hz.radius + margin) - lateral).abs().max(2.5);
    Some((sx + px * side * need, sz + pz * side * need))
}

/// The most urgent visible hazard covering `(x, z)` and where to dodge it, avoiding spots
/// another hazard also covers.
pub fn best_dodge(x: f32, z: f32, hazards: &[ObservedHazard]) -> Option<(f32, f32)> {
    let hz = hazards
        .iter()
        .filter(|h| dist_sq(x, z, h.x, h.z) <= (h.radius + 1.0).powi(2) && h.secs_left >= 0.1)
        .min_by(|a, b| a.secs_left.total_cmp(&b.secs_left))?;
    let safe = |p: &(f32, f32)| {
        !hazards
            .iter()
            .any(|h| dist_sq(p.0, p.1, h.x, h.z) <= (h.radius + 1.0).powi(2))
    };
    let first = dodge_to_side(x, z, hz, None)?;
    if safe(&first) {
        return Some(first);
    }
    // The other side of the throw line.
    let (tx, tz) = (hz.x - hz.from_x, hz.z - hz.from_z);
    let (px, pz) = (-tz, tx);
    let lean = if (x - hz.x) * px + (z - hz.z) * pz >= 0.0 {
        1.0
    } else {
        -1.0
    };
    dodge_to_side(x, z, hz, Some(-lean))
        .filter(safe)
        .or(Some(first))
}

/// A reverse point `dist` metres from `(tx, tz)` that keeps the threat at `(ex, ez)` dead
/// ahead: straight away from it, bent at most `max_bend` radians toward `help` (an engineer
/// or the HQ). Driving there in reverse keeps the front armor on the threat all the way.
pub fn kite_point(
    tx: f32,
    tz: f32,
    ex: f32,
    ez: f32,
    help: Option<(f32, f32)>,
    dist: f32,
    max_bend: f32,
) -> (f32, f32) {
    let (ax, az) = (tx - ex, tz - ez);
    let al = (ax * ax + az * az).sqrt().max(0.1);
    let away = (ax / al).patan2(az / al);
    let dir = match help {
        Some((hx, hz)) if dist_sq(hx, hz, tx, tz) > 4.0 => {
            let to_help = (hx - tx).patan2(hz - tz);
            let bend = angle_diff(to_help, away).clamp(-max_bend, max_bend);
            away + bend
        }
        _ => away,
    };
    (tx + dir.psin() * dist, tz + dir.pcos() * dist)
}

/// Whether reversing from `(tx, tz)` to `(px, pz)` keeps the threat at `(ex, ez)` within
/// `cone` radians of straight ahead (the front armor faces it).
pub fn keeps_front_to(tx: f32, tz: f32, px: f32, pz: f32, ex: f32, ez: f32, cone: f32) -> bool {
    // Reversing toward p means the nose points from p back through the tank.
    let nose = (tx - px).patan2(tz - pz);
    let to_threat = (ex - tx).patan2(ez - tz);
    angle_diff(nose, to_threat).abs() <= cone
}

// ---------------------------------------------------------------------------------------
// Scouted enemy composition and the counter book.

/// Every enemy squad this AI has seen, by role, with when it was last seen. Only fresh
/// sightings (`ticks_since_seen == 0`) are written, so this is scouting, nothing more.
#[derive(Debug, Clone, Default)]
pub struct EnemyIntel {
    pub seen: Vec<(u32, SquadRole, u64)>,
}

/// What the scouted enemy army calls for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CounterNeeds {
    pub snipers: usize,
    pub light_vehicles: usize,
    pub tanks: usize,
    pub heavy_armor: usize,
    pub machine_guns: usize,
}

impl CounterNeeds {
    pub fn armor(&self) -> usize {
        self.tanks + self.heavy_armor
    }
}

impl EnemyIntel {
    pub fn update(&mut self, obs: &PlayerObservation) {
        for e in obs.enemies.iter().filter(|e| e.ticks_since_seen == 0) {
            match self.seen.iter_mut().find(|s| s.0 == e.squad_id) {
                Some(s) => {
                    s.1 = e.role;
                    s.2 = obs.tick;
                }
                None => self.seen.push((e.squad_id, e.role, obs.tick)),
            }
        }
        // Forget anything unseen for four minutes (most likely dead).
        let keep = u64::from(SIM_TICK_HZ) * 240;
        self.seen.retain(|s| obs.tick.saturating_sub(s.2) <= keep);
        self.seen.sort_by_key(|s| s.0);
    }

    pub fn needs(&self) -> CounterNeeds {
        let n = |pred: &dyn Fn(SquadRole) -> bool| self.seen.iter().filter(|s| pred(s.1)).count();
        CounterNeeds {
            snipers: n(&|r| r == SquadRole::Sniper),
            light_vehicles: n(&|r| matches!(r, SquadRole::ScoutVehicle | SquadRole::Halftrack)),
            tanks: n(&|r| r == SquadRole::LightTank),
            heavy_armor: n(&|r| matches!(r, SquadRole::TankDestroyer | SquadRole::AssaultGun)),
            machine_guns: n(&|r| r == SquadRole::MachineGun),
        }
    }
}

// ---------------------------------------------------------------------------------------
// Combined-arms push bookkeeping.

/// Phase of a combined-arms push.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushPhase {
    /// Members gather behind cover short of the target.
    Staging,
    /// Smoke, then everyone moves in together.
    Assault,
}

/// One synchronized push: infantry, AT and armor gather at a staging spot, then go in
/// together on a victory or fuel point.
#[derive(Debug, Clone, PartialEq)]
pub struct PushPlan {
    pub point_id: u32,
    pub target: (f32, f32),
    pub stage: (f32, f32),
    pub members: Vec<u32>,
    pub phase: PushPhase,
    pub started: u64,
    pub assault_started: u64,
}

/// Combat squads a push may take: line and elite infantry, tanks and tank destroyers.
pub fn push_eligible(sq: &ObservedSquad) -> bool {
    !sq.retreating
        && !sq.garrisoned
        && sq.hp_ratio > 0.55
        && matches!(
            sq.role,
            SquadRole::LineInfantry
                | SquadRole::EliteInfantry
                | SquadRole::LightTank
                | SquadRole::TankDestroyer
                | SquadRole::AssaultGun
        )
}

/// Rough fighting value of a role, for comparing a push group with what defends a point.
pub fn role_power(role: SquadRole) -> f32 {
    match role {
        SquadRole::LightTank | SquadRole::AssaultGun => 3.0,
        SquadRole::TankDestroyer => 2.2,
        SquadRole::EliteInfantry | SquadRole::MachineGun => 1.5,
        SquadRole::AtGun | SquadRole::Halftrack | SquadRole::ScoutVehicle => 1.2,
        SquadRole::LineInfantry
        | SquadRole::Sniper
        | SquadRole::Mortar
        | SquadRole::RocketArtillery => 1.0,
        SquadRole::Pioneer => 0.6,
    }
}
