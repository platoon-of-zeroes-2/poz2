//! A small network that leans the army ([`Rule::DecisionModel`]): where to push, where to stay,
//! how much the flanks are worth, and what the next manpower is for.
//!
//! It does not give orders. The named rules do, and the network turns their scales:
//!
//! * **Sectors.** Every capture point gets a factor on what it is worth to a squad
//!   ([`crate::ai_objectives`]): above one it draws them, below one it does not.
//! * **Army.** Five leanings (infantry, anti-tank guns, machine guns, mortars, armour) move the
//!   next unit by one place at most, within the caps of [`CAPS`].
//! * **Posture.** Six scales ([`Posture`]) on what the rules already weigh: victory points,
//!   income, a second squad on one flag, bad odds, when to run, and what is guarded.
//!
//! **What it sees** is the player's own observation: his army, his bank, the flags on the map,
//! and enemies his team sees or saw in the last half minute. Nothing here reads the world.
//!
//! **The same everywhere.** Features are rounded to whole 1/1024 once; from there on it is
//! integers in a fixed order: `i16` weights, `i64` sums, a clamp for the hidden units. The same
//! observation gives the same bits on every machine.
//!
//! **Where the weights come from**: `poz2 ai-evolve` plays matches between two copies of the AI
//! with weights moved at random, one against one up to four against four, keeps the
//! direction the rubric scores higher, and proves every generation against the AI without it.

use std::sync::Arc;

use crate::ai::ai_elite::Unit;
use crate::ai::{count_with_queue, pop_ok};
use crate::ai_ladder::{AiM86, Rule, SEC};
use crate::ai_team_lanes::FrontAxis;
use crate::{ObservedPoint, PlayerObservation, PointKind, SimCommand, SquadRole, dist_sq};

use SquadRole as R;

/// Whole parts of one: weights and features are multiples of 1/1024.
pub const ONE: i32 = 1024;
/// Features of the whole field, and of one capture point.
pub const FIELD: usize = 28;
pub const SECTOR: usize = 20;
/// The first features of the field that the sector network sees as well.
pub const CONTEXT: usize = 10;
pub const HIDDEN: usize = 8;
const SECTOR_IN: usize = SECTOR + CONTEXT;
/// Infantry, anti-tank guns, machine guns, mortars, armour; the flanks; attack; and the six of
/// [`Posture`].
pub const LEANINGS: usize = 13;
const FLANK: usize = 5;
const ATTACK: usize = 6;
const POSTURE: usize = 7;
const SECTOR_WEIGHTS: usize = SECTOR_IN * HIDDEN + HIDDEN + HIDDEN + SECTOR_IN + 1;
const FIELD_WEIGHTS: usize =
    FIELD * HIDDEN + HIDDEN + HIDDEN * LEANINGS + FIELD * LEANINGS + LEANINGS;
/// All weights of the model.
pub const WEIGHTS: usize = SECTOR_WEIGHTS + FIELD_WEIGHTS;

/// The model leads armies of teams up to this size. It learned on those: three sets of weights
/// that won there scored 44 to 47 of the rubric four against four, where 50 is without them.
const TEAM: usize = 2;
/// It thinks this often.
const EVERY_TICKS: u64 = SEC;
/// A sector is worth this many times more or less at most.
const MOST: f32 = 2.5;
/// A leaning from this on changes the next unit.
const LEANS: i32 = ONE * 2 / 5;
/// The unit each leaning asks for, and how many of it the army has at most because of it.
const CAPS: [(SquadRole, usize); 4] = [
    (R::LineInfantry, 5),
    (R::AtGun, 3),
    (R::MachineGun, 3),
    (R::Mortar, 2),
];
const ARMOUR: usize = 4;
/// Rifle squads come before all leanings.
const LINE: usize = 3;
/// Enemies this near (m) to a point count for it.
const NEAR_M: f32 = 50.0;
/// The opening is over after this long (s): until then ground is worth the most.
const OPENING_SECS: f32 = 360.0;
/// The middle of a match (s), and how far from it (s) counts as the middle.
const MIDDLE_SECS: (f32, f32) = (720.0, 480.0);

/// The weights: the sector network, then the field network, each as inputs to hidden units
/// (hidden unit by hidden unit), hidden biases, hidden units to outputs, inputs to outputs,
/// output biases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionWeights(pub Vec<i16>);

impl Default for DecisionWeights {
    /// The weights in the game.
    fn default() -> Self {
        Self(crate::ai_decision_weights::WEIGHTS.to_vec())
    }
}

/// One network: `inputs` to [`HIDDEN`] clamped units and straight to `outputs`.
fn forward(weights: &[i16], input: &[i32], out: &mut [i32]) {
    let (inputs, outputs) = (input.len(), out.len());
    let (to_hidden, rest) = weights.split_at(inputs * HIDDEN);
    let (hidden_bias, rest) = rest.split_at(HIDDEN);
    let (from_hidden, rest) = rest.split_at(HIDDEN * outputs);
    let (straight, bias) = rest.split_at(inputs * outputs);
    let sum = |w: &[i16], x: &[i32]| -> i64 {
        (w.iter().zip(x))
            .map(|(w, x)| i64::from(*w) * i64::from(*x))
            .sum()
    };
    let mut hidden = [0i32; HIDDEN];
    for (k, h) in hidden.iter_mut().enumerate() {
        let row = &to_hidden[k * inputs..(k + 1) * inputs];
        let s = (sum(row, input) >> 10) + i64::from(hidden_bias[k]);
        *h = s.clamp(-i64::from(ONE), i64::from(ONE)) as i32;
    }
    for (k, o) in out.iter_mut().enumerate() {
        let s = sum(&from_hidden[k * HIDDEN..(k + 1) * HIDDEN], &hidden)
            + sum(&straight[k * inputs..(k + 1) * inputs], input);
        *o = ((s >> 10) + i64::from(bias[k])).clamp(-4096, 4096) as i32;
    }
}

/// `x` in whole 1/1024, between -1 and 1.
fn whole(x: f32) -> i32 {
    if x.is_nan() {
        return 0;
    }
    (x.clamp(-1.0, 1.0) * ONE as f32 + 0.5).floor() as i32
}

fn share(n: usize, of: f32) -> f32 {
    n as f32 / of
}

fn on_foot(role: SquadRole) -> bool {
    matches!(role, R::LineInfantry | R::EliteInfantry | R::Pioneer)
}

fn armour(role: SquadRole) -> bool {
    matches!(role, R::LightTank | R::TankDestroyer | R::AssaultGun)
}

fn gun(role: SquadRole) -> bool {
    matches!(role, R::MachineGun | R::AtGun)
}

/// What the model is told about the match ([`FIELD`] numbers).
pub fn field_features(obs: &PlayerObservation) -> [i32; FIELD] {
    let held = |kind: PointKind| {
        let of = obs.points.iter().filter(|p| p.kind == kind);
        let (mut n, mut lead) = (0i32, 0i32);
        for p in of {
            n += 1;
            lead += p
                .owner_team
                .map_or(0, |t| if t == obs.team { 1 } else { -1 });
        }
        lead as f32 / n.max(1) as f32
    };
    let own = |f: &dyn Fn(SquadRole) -> bool| {
        obs.own_squads
            .iter()
            .filter(|s| s.models > 0 && f(s.role))
            .count()
    };
    let foe = |f: &dyn Fn(SquadRole) -> bool| {
        obs.enemies
            .iter()
            .filter(|e| e.models > 0 && f(e.role))
            .count()
    };
    let is = |r: SquadRole| move |q: SquadRole| q == r;
    let light = |r: SquadRole| r.is_vehicle() && !armour(r);
    let hurt = (obs.own_squads.iter())
        .filter(|s| s.retreating || s.suppression >= 0.5 || s.hp_ratio < 0.5)
        .count();
    let r = &obs.resources;
    let secs = obs.tick as f32 / SEC as f32;
    let team = (obs.m85.m86.roster.iter())
        .filter(|s| s.team == obs.team)
        .count();
    [
        obs.tick as f32 / (1800 * SEC) as f32,
        (obs.own_vp - obs.enemy_vp) as f32 / 500.0,
        held(PointKind::Victory),
        held(PointKind::Fuel),
        share(own(&armour), 4.0) - share(foe(&armour), 4.0),
        share(own(&on_foot), 8.0) - share(foe(&on_foot), 8.0),
        r.munitions / 300.0,
        share(hurt, obs.own_squads.len().max(1) as f32),
        (1.0 - secs / OPENING_SECS).max(0.0),
        share(team.saturating_sub(1), 3.0),
        obs.own_vp as f32 / 500.0,
        held(PointKind::Munition),
        held(PointKind::Strategic),
        r.manpower / 1000.0,
        r.fuel / 300.0,
        obs.command_points as f32 / 15.0,
        share(own(&on_foot), 8.0),
        share(own(&is(R::AtGun)), 4.0),
        share(own(&is(R::MachineGun)), 4.0),
        share(own(&is(R::Mortar)), 4.0),
        share(own(&light), 4.0),
        share(foe(&on_foot), 8.0),
        share(foe(&is(R::AtGun)), 4.0),
        share(foe(&is(R::MachineGun)), 4.0),
        share(foe(&armour), 4.0),
        share(obs.m71.allies.len(), 24.0),
        (1.0 - (secs - MIDDLE_SECS.0).abs() / MIDDLE_SECS.1).max(0.0),
        1.0 - obs.enemy_vp as f32 / 500.0,
    ]
    .map(whole)
}

/// What the model is told about capture point `p` ([`SECTOR`] numbers).
pub fn sector_features(
    obs: &PlayerObservation,
    axis: Option<&FrontAxis>,
    p: &ObservedPoint,
) -> [i32; SECTOR] {
    let near = |x: f32, z: f32| dist_sq(x, z, p.x, p.z) <= NEAR_M * NEAR_M;
    let own = |f: &dyn Fn(SquadRole) -> bool| {
        (obs.own_squads.iter())
            .filter(|s| s.models > 0 && !s.retreating && f(s.role) && near(s.x, s.z))
            .count()
    };
    let foe = |f: &dyn Fn(SquadRole) -> bool| {
        (obs.enemies.iter())
            .filter(|e| e.models > 0 && f(e.role) && near(e.x, e.z))
            .count()
    };
    let flag = |b: bool| if b { 1.0 } else { 0.0 };
    let ours = p.owner_team == Some(obs.team);
    let theirs = p.owner_team.is_some() && !ours;
    let foe_at = (obs.m71.seats.iter())
        .filter(|s| s.team != obs.team)
        .map(|s| axis.map_or(0.0, |a| a.along(s.x, s.z)))
        .fold(1.0f32, f32::max);
    let depth = axis.map_or(0.5, |a| a.along(p.x, p.z) / foe_at);
    let side = axis.map_or(0.0, |a| {
        (a.across(p.x, p.z) - a.mid).abs() / a.half_width.max(1.0)
    });
    let (own_foot, foe_foot) = (own(&on_foot), foe(&on_foot));
    let (own_guns, foe_guns) = (own(&gun), foe(&gun));
    let (own_tanks, foe_tanks) = (own(&armour), foe(&armour));
    let mates = (obs.m71.allies.iter())
        .filter(|a| !a.retreating && near(a.x, a.z))
        .count();
    let behind = obs.own_vp < obs.enemy_vp;
    let quiet = foe_foot + foe_guns + foe_tanks == 0;
    [
        flag(p.kind == PointKind::Victory),
        flag(p.kind == PointKind::Fuel),
        flag(p.kind == PointKind::Munition),
        flag(p.kind == PointKind::Strategic),
        flag(ours),
        flag(theirs),
        p.capture_progress,
        depth,
        side,
        share(own_foot, 4.0),
        share(own_guns, 3.0),
        share(own_tanks, 2.0),
        share(foe_foot, 4.0),
        share(foe_guns, 3.0),
        share(foe_tanks, 2.0),
        share(mates, 4.0),
        flag(quiet && theirs),
        flag(!quiet && ours),
        flag(behind && p.kind == PointKind::Victory),
        flag(own_foot + own_guns + own_tanks == 0),
    ]
    .map(whole)
}

/// What the model says.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Advice {
    /// A factor for every point of the observation, in its order.
    pub sectors: Vec<f32>,
    pub leanings: [i32; LEANINGS],
    pub posture: Posture,
}

/// How the army carries itself: factors on scales the rules have, one without an opinion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Posture {
    /// What a victory point is worth ...
    pub victory: f32,
    /// ... and what one is that brings fuel or munitions.
    pub income: f32,
    /// What a second and a third squad on their way to one flag are worth.
    pub company: f32,
    /// Enemies count for this much less when a squad picks its ground.
    pub bold: f32,
    /// Squads break off a lost fight at this many times the health.
    pub careful: f32,
    /// What it is worth to stand by a flag nobody contests.
    pub guard: f32,
}

impl Default for Posture {
    fn default() -> Self {
        Self {
            victory: 1.0,
            income: 1.0,
            company: 1.0,
            bold: 1.0,
            careful: 1.0,
            guard: 1.0,
        }
    }
}

impl Posture {
    fn of(leanings: &[i32; LEANINGS]) -> Self {
        let f = |i: usize| factor(leanings[POSTURE + i]);
        Self {
            victory: f(0),
            income: f(1),
            company: f(2),
            bold: f(3),
            careful: f(4),
            guard: f(5),
        }
    }
}

/// A lean as a factor: `ONE` doubles, `-ONE` halves, [`MOST`] is the end of it either way.
fn factor(lean: i32) -> f32 {
    let x = lean as f32 / ONE as f32;
    let f = if x >= 0.0 { 1.0 + x } else { 1.0 / (1.0 - x) };
    f.clamp(1.0 / MOST, MOST)
}

/// What each hidden unit looks for: `(features with their weights, bias)`. A unit is a clamped
/// sum, so "a and b" is `a + b - 1`.
type Unit8 = (&'static [(usize, f32)], f32);
/// Sector features come first, then those of the field from [`SECTOR`] on.
const SECTOR_UNITS: [Unit8; HIDDEN] = [
    // Own ground with nobody on it.
    (&[(4, 1.0), (19, 1.0)], -1.0),
    // Deep in the enemy's half.
    (&[(5, 1.0), (7, 2.0)], -2.0),
    // A victory point while the enemy holds more of them.
    (&[(0, 1.0), (SECTOR + 2, -1.0)], -1.0),
    // Fuel early on.
    (&[(1, 1.0), (SECTOR, -2.0)], 0.0),
    // More enemies than friends about it.
    (
        &[
            (12, 1.0),
            (13, 1.0),
            (14, 1.0),
            (9, -1.0),
            (10, -1.0),
            (11, -1.0),
        ],
        0.0,
    ),
    // The enemy's flank, and nobody seen there.
    (&[(16, 1.0), (8, 1.0)], -1.0),
    // A victory point late in the match.
    (&[(0, 1.0), (SECTOR, 1.0)], -1.0),
    // Behind on tickets, and it is not ours.
    (&[(SECTOR + 1, -2.0), (4, -1.0)], 0.0),
];
const FIELD_UNITS: [Unit8; HIDDEN] = [
    // More enemy armour than guns against it.
    (&[(24, 1.0), (17, -1.0)], 0.0),
    // More enemy machine guns than mortars.
    (&[(23, 1.0), (19, -1.0)], 0.0),
    // More enemy infantry than own.
    (&[(21, 1.0), (16, -1.0)], 0.0),
    // Late, and no armour of its own.
    (&[(0, 1.0), (4, -1.0)], -0.5),
    // Manpower, munitions and fuel that nobody uses.
    (&[(13, 2.0)], -1.0),
    (&[(6, 2.0)], -1.0),
    (&[(14, 2.0)], -1.0),
    // Behind on tickets.
    (&[(1, -3.0)], 0.0),
];

fn to_weight(x: f32) -> i16 {
    (x * ONE as f32).round() as i16
}

impl DecisionWeights {
    /// No opinion on anything.
    pub fn zero() -> Self {
        Self(vec![0; WEIGHTS])
    }

    /// Hidden units that look for something, and still no opinion: where the tuner begins.
    pub fn untaught() -> Self {
        let mut w = Self::zero();
        let mut wire = |at: usize, inputs: usize, units: &[Unit8; HIDDEN]| {
            for (k, (terms, bias)) in units.iter().enumerate() {
                for (i, x) in *terms {
                    w.0[at + k * inputs + i] = to_weight(*x);
                }
                w.0[at + inputs * HIDDEN + k] = to_weight(*bias);
            }
        };
        wire(0, SECTOR_IN, &SECTOR_UNITS);
        wire(SECTOR_WEIGHTS, FIELD, &FIELD_UNITS);
        w
    }

    /// The weights the tuner moves, with their names: those that lead to an output.
    pub fn open_weights() -> Vec<(usize, String)> {
        let mut out = Vec::new();
        let from_hidden = SECTOR_IN * HIDDEN + HIDDEN;
        out.extend((0..HIDDEN).map(|k| (from_hidden + k, format!("sector unit {k}"))));
        let straight = from_hidden + HIDDEN;
        out.extend((0..SECTOR).map(|i| (straight + i, format!("sector input {i}"))));
        let from_hidden = SECTOR_WEIGHTS + FIELD * HIDDEN + HIDDEN;
        let straight = from_hidden + HIDDEN * LEANINGS;
        let bias = SECTOR_WEIGHTS + FIELD_WEIGHTS - LEANINGS;
        // The clock, the lead in tickets, the opening, the size of the team.
        const WHEN: [(usize, &str); 5] =
            [(0, "late"), (1, "ahead"), (8, "opening"), (9, "team"), (26, "middle")];
        for l in 0..LEANINGS {
            out.extend(
                (WHEN.iter()).map(|(i, name)| (straight + l * FIELD + i, format!("leaning {l} {name}"))),
            );
            out.extend((0..HIDDEN).map(|k| {
                (
                    from_hidden + l * HIDDEN + k,
                    format!("leaning {l} unit {k}"),
                )
            }));
            out.push((bias + l, format!("leaning {l} bias")));
        }
        out
    }

    pub fn advise(&self, obs: &PlayerObservation) -> Advice {
        let (sector, field) = self.0.split_at(SECTOR_WEIGHTS);
        let whole_field = field_features(obs);
        let mut leanings = [0i32; LEANINGS];
        forward(field, &whole_field, &mut leanings);
        let axis = FrontAxis::of(obs);
        let sectors = (obs.points.iter())
            .map(|p| {
                let own = sector_features(obs, axis.as_ref(), p);
                let mut input = [0i32; SECTOR_IN];
                input[..SECTOR].copy_from_slice(&own);
                input[SECTOR..].copy_from_slice(&whole_field[..CONTEXT]);
                let mut out = [0i32];
                forward(sector, &input, &mut out);
                // Attack is for ground that is not safely the army's own.
                let attack = if own[4] == ONE && own[17] == 0 {
                    0
                } else {
                    ONE
                };
                let lean = out[0]
                    + ((leanings[FLANK] * own[8]) >> 10)
                    + ((leanings[ATTACK] * attack) >> 10);
                factor(lean)
            })
            .collect();
        Advice {
            sectors,
            posture: Posture::of(&leanings),
            leanings,
        }
    }
}

/// What an AI remembers of the model.
#[derive(Debug, Clone, Default)]
pub struct AiBrain {
    /// Weights in place of those of the game, for the tuner.
    pub weights: Option<Arc<DecisionWeights>>,
    pub advice: Advice,
    at: Option<u64>,
}

impl AiM86 {
    /// Ask the model, once a second. Without it every factor is one.
    pub(crate) fn think_it_over(&mut self, obs: &PlayerObservation) {
        if !self.has(Rule::DecisionModel) {
            return;
        }
        let team = (obs.m85.m86.roster.iter())
            .filter(|s| s.team == obs.team)
            .count();
        if team > TEAM {
            return;
        }
        if self
            .brain
            .at
            .is_some_and(|t| obs.tick.saturating_sub(t) < EVERY_TICKS)
            && self.brain.advice.sectors.len() == obs.points.len()
        {
            return;
        }
        let weights = (self.brain.weights)
            .get_or_insert_with(|| Arc::new(DecisionWeights::default()))
            .clone();
        self.brain.advice = weights.advise(obs);
        self.brain.at = Some(obs.tick);
        self.count(Rule::DecisionModel);
    }

    /// The unit the model would rather have than `pick`. Armour that is ordered stays ordered.
    pub(crate) fn lean(
        &self,
        obs: &PlayerObservation,
        pick: Option<SimCommand>,
        wanted: Option<SquadRole>,
        goal_fuel: f32,
    ) -> Option<SimCommand> {
        if !self.has(Rule::DecisionModel) || wanted.is_some_and(armour) {
            return pick;
        }
        let lean = &self.brain.advice.leanings;
        let count = |role: SquadRole| count_with_queue(obs, role);
        if count(R::LineInfantry) < LINE {
            return pick;
        }
        let r = &obs.resources;
        // Armour before all: with the fuel for it in the bank the manpower waits for it.
        let core = wanted.is_some_and(|w| count(w) == 0);
        if lean[ARMOUR] >= LEANS && !core && goal_fuel > 0.0 && r.fuel >= goal_fuel {
            return None;
        }
        let best = (CAPS.iter().zip(lean))
            .filter(|(c, l)| **l >= LEANS && count(c.0) < c.1)
            .map(|(c, l)| (*l, Unit::Role(c.0)))
            .filter(|(_, unit)| {
                let (mp, mun, fuel) = unit.cost(obs);
                unit.unlocked(obs)
                    && pop_ok(obs, unit.role())
                    && r.manpower >= mp + 20.0
                    && r.munitions >= mun
                    && r.fuel >= fuel
            })
            .max_by_key(|b| b.0);
        if let Some((_, unit)) = best.filter(|b| Some(b.1.role()) != wanted && !core) {
            return Some(unit.command());
        }
        // One more of what it does not want is not bought.
        let against = CAPS.iter().zip(lean).any(|(c, l)| {
            Some(c.0) == wanted
                && *l <= -LEANS
                && count(c.0) >= if c.0 == R::LineInfantry { 4 } else { 1 }
        });
        if against { None } else { pick }
    }
}
