//! Milestone 86: `poz2 ai-rubric`, what a change to the AI is worth in numbers.
//!
//! Winning or losing says little about one rule: 200 matches tell 55% from 48% and no more.
//! The rubric plays every pairing twice with the two AIs changing seats, so that army, seat
//! and seed cancel out, and scores each match on nine shares ([`Scored::score`]) that all
//! read 50 when the two are equal: the win, the victory-point lead, victory points and fuel
//! points held, the value destroyed against the value lost, squads wiped, vehicles brought
//! home, manpower bled, and resources left lying. It prints the mean with its standard
//! error, the figures behind it, the curves over the match, and how often each rule and each
//! kind of tactical order was used.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use poz2_map::ScenarioMap;
use poz2_sim::ai_decision_model::DecisionWeights;
use poz2_sim::ai_ladder::{RULES, RuleSet};
use poz2_sim::match_play::match_metrics::{ai_with_terrain, BattleCounts, BattleProbe};
use poz2_sim::{
    ArmyStatsDb, Faction, MatchSetup, PlayerController, SIM_TICK_HZ, SimCommand, SimWorld,
    SquadRole, TacticalAiController, role_cost,
};
use poz2_vfs::Vfs;

use crate::ai_bench::{ARMIES, DRAW_VP, army, in_parallel, open, short, workers};

const ALLIES: [Faction; 3] = [Faction::Soviet, Faction::UsForces, Faction::British];
const AXIS: [Faction; 2] = [Faction::Wehrmacht, Faction::Okw];
/// Every Allied army against every Axis army.
pub(crate) const RETAIL_PAIRS: [(Faction, Faction); 6] = [
    (Faction::Soviet, Faction::Wehrmacht),
    (Faction::UsForces, Faction::Okw),
    (Faction::British, Faction::Wehrmacht),
    (Faction::Soviet, Faction::Okw),
    (Faction::UsForces, Faction::Wehrmacht),
    (Faction::British, Faction::Okw),
];

/// One of the two AIs compared.
#[derive(Debug, Clone)]
pub struct Player {
    pub name: String,
    pub level: u8,
    pub rules: RuleSet,
    pub commander: Option<u32>,
    pub strategy: Option<&'static str>,
    pub wishes: Vec<(SquadRole, usize, usize)>,
    /// Weights of the decision model in place of those of the game.
    pub weights: Option<Arc<DecisionWeights>>,
}

impl Player {
    /// `default,+rule,-rule,L12,cmd=<id>,strat=<key>,want=<role>:<after>:<many>,weights=<file>`
    /// (`none`: no Milestone 86 rule; `want=mortar:2:1`: a mortar after two line squads;
    /// `weights=` also switches the decision model on).
    pub fn parse(spec: &str, level: u8) -> Result<Self> {
        let words: Vec<&str> = spec.split(',').map(str::trim).collect();
        let mut level = level.clamp(1, 20);
        for w in &words {
            if let Some(l) = w.strip_prefix('L') {
                level = l.parse::<u8>().context(w.to_string())?.clamp(1, 20);
            }
        }
        let mut out = Self {
            name: spec.to_string(),
            level,
            rules: RuleSet::for_level(level),
            commander: None,
            strategy: None,
            wishes: Vec::new(),
            weights: None,
        };
        let rule = |key: &str| RuleSet::find(key).with_context(|| format!("no rule {key}"));
        for w in words {
            if w == "none" {
                out.rules = RuleSet::default();
            } else if let Some(key) = w.strip_prefix('+') {
                out.rules = out.rules.with(rule(key)?);
            } else if let Some(key) = w.strip_prefix('-') {
                out.rules = out.rules.without(rule(key)?);
            } else if let Some(id) = w.strip_prefix("cmd=") {
                let id = id.parse().context(w.to_string())?;
                poz2_sim::RetailCommander::by_server_id(id)
                    .with_context(|| format!("no commander {id}"))?;
                out.commander = Some(id);
            } else if let Some(key) = w.strip_prefix("strat=") {
                out.strategy = Some(strategy_key(key)?);
            } else if let Some(unit) = w.strip_prefix("want=") {
                out.wishes.push(wish(unit)?);
            } else if let Some(path) = w.strip_prefix("weights=") {
                out.use_weights(Arc::new(read_weights(path)?))?;
            } else if !w.is_empty() && w != "default" && !w.starts_with('L') {
                bail!("what is {w:?}? (default, none, +rule, -rule, L12, cmd=, strat=, want=, weights=)");
            }
        }
        Ok(out)
    }

    /// Play with these weights of the decision model.
    pub(crate) fn use_weights(&mut self, w: Arc<DecisionWeights>) -> Result<()> {
        self.rules = self.rules.with(RuleSet::find("decision-model").context("no model")?);
        self.weights = Some(w);
        Ok(())
    }

    fn plays_like(&self, o: &Self) -> bool {
        self.level == o.level
            && self.rules == o.rules
            && self.commander == o.commander
            && self.strategy == o.strategy
            && self.wishes == o.wishes
            && self.weights == o.weights
    }
}

/// Weights of the decision model: `game`, `untaught`, or a file of whole numbers.
pub fn read_weights(path: &str) -> Result<DecisionWeights> {
    let w = match path {
        "game" => DecisionWeights::default(),
        "untaught" => DecisionWeights::untaught(),
        _ => DecisionWeights(
            std::fs::read_to_string(path)
                .with_context(|| path.to_string())?
                .split_whitespace()
                .map(|n| n.parse().with_context(|| format!("{path}: {n:?} is no weight")))
                .collect::<Result<_>>()?,
        ),
    };
    anyhow::ensure!(
        w.0.len() == poz2_sim::ai_decision_model::WEIGHTS,
        "{path} has {} weights, not {}",
        w.0.len(),
        poz2_sim::ai_decision_model::WEIGHTS
    );
    Ok(w)
}

/// `mortar:2:1`: the role, after how many line squads, how many.
fn wish(unit: &str) -> Result<(SquadRole, usize, usize)> {
    let mut words = unit.split(':');
    let role = match words.next().unwrap_or_default() {
        "mortar" => SquadRole::Mortar,
        "mg" => SquadRole::MachineGun,
        "at" => SquadRole::AtGun,
        "sniper" => SquadRole::Sniper,
        "scout" => SquadRole::ScoutVehicle,
        "halftrack" => SquadRole::Halftrack,
        "elite" => SquadRole::EliteInfantry,
        "engineers" => SquadRole::Pioneer,
        other => {
            bail!("no unit {other:?} (mortar, mg, at, sniper, scout, halftrack, elite, engineers)")
        }
    };
    let mut number = |or: usize| {
        words
            .next()
            .map_or(Ok(or), |w| w.parse().context(w.to_string()))
    };
    Ok((role, number(3)?, number(1)?))
}

fn strategy_key(key: &str) -> Result<&'static str> {
    ARMIES
        .iter()
        .flat_map(|f| poz2_sim::ai_ladder::strategies_for(*f))
        .map(|s| s.key)
        .find(|k| *k == key)
        .with_context(|| format!("no strategy {key}"))
}

pub fn print_rules() {
    for r in &RULES {
        let levels = if r.is_off() {
            "off".to_string()
        } else {
            format!("L{:>2}-{:<2}", r.from, r.to)
        };
        println!("{:<18} {levels:<6} {}", r.key, r.about);
    }
}

#[derive(Debug, Clone)]
pub struct RubricOpts {
    pub sides: [Player; 2],
    pub seed: u64,
    pub seeds: u64,
    pub ticks: u64,
    pub maps: Vec<String>,
    pub side: usize,
    pub jobs: usize,
    pub only: Option<String>,
    pub all_pairs: bool,
    pub survey: bool,
    /// Print how every army and its enemies grow.
    pub growth: bool,
    pub verbose: bool,
    /// Only matches in which A plays this army.
    pub a_army: Option<Faction>,
    /// Write every match and the sums of both sides to this file.
    pub json: Option<PathBuf>,
}

impl RubricOpts {
    /// The length of a match that nobody wins.
    pub(crate) fn minutes(&self) -> f64 {
        self.ticks as f64 / f64::from(SIM_TICK_HZ) / 60.0
    }
}

/// Kinds of tactical orders counted ([`tactic`]).
const TACTICS: [&str; 16] = [
    "grenade",
    "snare",
    "smoke",
    "barrage",
    "ability",
    "off-map",
    "hold fire",
    "ground fire",
    "camo",
    "mines+wire",
    "emplace",
    "arms",
    "garrison",
    "salvage",
    "reverse",
    "retreat",
];

fn tactic(cmd: &SimCommand) -> Option<usize> {
    use SimCommand as C;
    Some(match cmd {
        C::ThrowGrenade { .. } => 0,
        C::ThrowAtGrenade { .. } | C::TargetWeakPoint { .. } => 1,
        C::ThrowSmoke { .. } | C::PopVehicleSmoke { .. } => 2,
        C::Barrage { .. } | C::CreepingBarrage { .. } | C::FireBaseArtillery { .. } => 3,
        C::ActivateSquadAbility { ability_stem, .. } if ability_stem.contains("smoke") => 2,
        C::ActivateSquadAbility { ability_stem, .. } if ability_stem.contains("barrage") => 3,
        C::ActivateSquadAbility { .. } | C::ActivateOorah { .. } => 4,
        C::UseRetailCommanderAbility { .. }
        | C::CallOffMapDirectional { .. }
        | C::UseCommanderAbility { .. }
        | C::UseDirectionalCommanderAbility { .. } => 5,
        C::ToggleHoldFire { .. } | C::ToggleHoldPosition { .. } => 6,
        C::AttackGround { .. }
        | C::AttackFieldDefense { .. }
        | C::AttackAbandonedWeapon { .. }
        | C::AttackBuilding { .. } => 7,
        C::ToggleVehicleCamo { .. } => 8,
        C::BuildFieldDefense { kind, .. } => match kind {
            poz2_sim::FieldDefenseKind::LandMine
            | poz2_sim::FieldDefenseKind::TellerMine
            | poz2_sim::FieldDefenseKind::SMineField
            | poz2_sim::FieldDefenseKind::BarbedWire
            | poz2_sim::FieldDefenseKind::TankTrap
            | poz2_sim::FieldDefenseKind::Sandbags => 9,
            _ => 10,
        },
        C::BuildRetailConstruction { .. } => 10,
        C::UpgradeSquad { .. }
        | C::UpgradeSquadCommander { .. }
        | C::PurchaseSquadKitUpgrade { .. } => 11,
        C::Garrison { .. } => 12,
        C::RecrewWeapon { .. } | C::RecrewVehicle { .. } | C::SalvageWreck { .. } => 13,
        C::ReverseMove { .. } => 14,
        C::Retreat { .. } => 15,
        C::Queued(inner) => return tactic(inner),
        _ => return None,
    })
}

/// Minutes at which the curves are read.
const MARKS: [u64; 4] = [5, 10, 15, 20];

/// What one side did in one match.
#[derive(Debug, Clone, Default)]
struct SideLog {
    battle: BattleCounts,
    extra: Extra,
    /// Manpower (fuel times three) of the squads lost.
    lost_value: f64,
    vp: i32,
    tactics: [u32; TACTICS.len()],
    acted: Vec<u32>,
    /// Tickets, fuel earned a player and value lost at each of [`MARKS`].
    curve: [[f64; 3]; MARKS.len()],
    /// Seat-ticks with more than 400 manpower in the bank.
    idle_bank: u64,
    /// [`GROWTH`] at each of [`GROWTH_MARKS`].
    growth: [[f64; GROWTH.len()]; GROWTH_MARKS.len()],
}

/// Figures of the playtests that [`BattleCounts`] has no place for.
#[derive(Debug, Clone, Default)]
struct Extra {
    /// Thinks, and the wall time they took: in all, and the longest (µs).
    thinks: u64,
    think_us: f64,
    think_max_us: f64,
    /// The same for building the observation.
    observe_us: f64,
    /// Points held in the first [`EARLY_MINUTES`], in minutes: victory, fuel, munitions, plain.
    early_held: [f64; 4],
    /// Retreats begun, and squads that died on the way home.
    retreats: u32,
    died_running: u32,
    /// A seat that saw an armed enemy vehicle: how long until a gun or tank against it stood
    /// in the field (0: it was there already), summed, seats that had an answer, seats without.
    at_secs: f64,
    at_answered: u32,
    at_never: u32,
    /// Vehicles by name: built, lost, men killed, vehicles killed, damage to infantry and to
    /// vehicles.
    armour: BTreeMap<String, [f64; 6]>,
}

/// The opening, for [`Extra::early_held`].
const EARLY_MINUTES: u64 = 5;

impl Extra {
    fn add(&mut self, o: &Self) {
        self.thinks += o.thinks;
        self.think_us += o.think_us;
        self.think_max_us = self.think_max_us.max(o.think_max_us);
        self.observe_us += o.observe_us;
        for (a, b) in self.early_held.iter_mut().zip(o.early_held) {
            *a += b;
        }
        self.retreats += o.retreats;
        self.died_running += o.died_running;
        self.at_secs += o.at_secs;
        self.at_answered += o.at_answered;
        self.at_never += o.at_never;
        for (name, row) in &o.armour {
            let sum = self.armour.entry(name.clone()).or_default();
            for (a, b) in sum.iter_mut().zip(row) {
                *a += b;
            }
        }
    }
}

/// An enemy that an anti-tank gun is the answer to.
fn armed_vehicle(role: SquadRole) -> bool {
    use SquadRole as R;
    matches!(role, R::LightTank | R::TankDestroyer | R::AssaultGun)
}

/// How an army grows (`--growth`): at which minutes, and what is counted a player.
const GROWTH_MARKS: [u64; 8] = [2, 4, 6, 8, 10, 12, 16, 20];
const GROWTH: [&str; 11] = [
    "points",
    "VPs",
    "line",
    "elite",
    "weapons",
    "engin.",
    "vehicles",
    "men",
    "at home",
    "MP earned",
    "value lost",
];

/// [`GROWTH`] of `team` now.
fn growth(world: &SimWorld, battle: &BattleProbe, team: usize, lost: f64) -> [f64; GROWTH.len()] {
    use SquadRole as R;
    let mut g = [0.0; GROWTH.len()];
    for p in &world.points {
        if p.owner_team.is_some_and(|t| usize::from(t) == team) {
            g[0] += 1.0;
            g[1] += f64::from(u8::from(p.kind == poz2_sim::PointKind::Victory));
        }
    }
    for s in world.squads.values() {
        if s.models == 0 || usize::from(s.team.min(1)) != team {
            continue;
        }
        let i = match s.role {
            R::LineInfantry => 2,
            R::EliteInfantry | R::Sniper => 3,
            R::MachineGun | R::AtGun | R::Mortar => 4,
            R::Pioneer => 5,
            _ => 6,
        };
        g[i] += 1.0;
        if !s.role.is_vehicle() {
            g[7] += f64::from(s.models);
            let p = &world.players[s.owner as usize];
            let home = (s.x - p.hq_x).hypot(s.z - p.hq_z) < 45.0;
            g[8] += f64::from(u8::from(s.retreating || home));
        }
    }
    for (p, b) in world.players.iter().zip(&battle.players) {
        if usize::from(p.team.min(1)) == team {
            g[9] += b.earned[0];
        }
    }
    g[10] = lost;
    g
}

pub(crate) struct Played {
    /// Map, armies and seed: the same for the match with the seats changed.
    pair: (usize, (Faction, Faction), u64),
    armies: (Faction, Faction),
    /// Seat of side A.
    a_team: usize,
    won: Option<usize>,
    pub(crate) minutes: f64,
    /// The match ended by itself: tickets or bases gone, not the time.
    pub(crate) decided: bool,
    logs: [SideLog; 2],
    survey: BTreeMap<String, u64>,
    line: String,
    hash: String,
}

/// The share of `mine` in the two, a half when there is nothing.
fn share(mine: f64, other: f64) -> f64 {
    if mine + other <= 1e-6 {
        0.5
    } else {
        mine / (mine + other)
    }
}

/// The nine shares of the rubric and their weights.
const SHARES: [(&str, f64); 9] = [
    ("win", 25.0),
    ("tickets", 15.0),
    ("VP held", 10.0),
    ("fuel held", 10.0),
    ("value trade", 15.0),
    ("wipes", 10.0),
    ("veh. survival", 5.0),
    ("MP bleed", 5.0),
    ("low float", 5.0),
];

/// Munitions kept for a call-in or a barrage are a plan, not waste: what is above this lies idle.
const MUNITIONS_KEPT: f64 = 300.0;

/// What lies idle in the bank on average, in manpower, from the sums of manpower, munitions and
/// fuel over `ticks`.
fn unspent(sums: [f64; 3], ticks: u64) -> f64 {
    let mean = sums.map(|s| s / ticks.max(1) as f64);
    mean[0] + (mean[1] - MUNITIONS_KEPT).max(0.0) + 3.0 * mean[2]
}

impl Played {
    /// Side A's share in each of [`SHARES`].
    fn shares(&self) -> [f64; SHARES.len()] {
        let (a, b) = (&self.logs[self.a_team], &self.logs[1 - self.a_team]);
        let bleed = |l: &SideLog| l.battle.spent[1][0] + l.lost_value;
        let survival = |l: &SideLog| f64::from(l.battle.vehicle_survival_pct()) / 100.0;
        let bank = |l: &SideLog| unspent(l.battle.float_sum, l.battle.float_ticks);
        [
            match self.won {
                Some(t) if t == self.a_team => 1.0,
                Some(_) => 0.0,
                None => 0.5,
            },
            (0.5 + f64::from(a.vp - b.vp) / 1000.0).clamp(0.0, 1.0),
            share(a.battle.held[0] as f64, b.battle.held[0] as f64),
            share(a.battle.held[1] as f64, b.battle.held[1] as f64),
            share(b.lost_value, a.lost_value),
            share(
                f64::from(a.battle.wiped_enemy),
                f64::from(b.battle.wiped_enemy),
            ),
            0.5 + (survival(a) - survival(b)) / 2.0,
            share(bleed(b), bleed(a)),
            share(bank(b), bank(a)),
        ]
    }

    /// Whether side A won; `None` for a draw.
    pub(crate) fn a_won(&self) -> Option<bool> {
        self.won.map(|t| t == self.a_team)
    }

    pub(crate) fn score(&self) -> f64 {
        self.shares()
            .iter()
            .zip(SHARES)
            .map(|(s, (_, w))| s * w)
            .sum()
    }
}

pub(crate) struct Job {
    pub map: usize,
    pub armies: (Faction, Faction),
    pub seed: u64,
    pub a_team: usize,
}

fn value(role: SquadRole) -> f64 {
    let (mp, _, fuel) = role_cost(role);
    f64::from(mp + 3.0 * fuel)
}

pub(crate) fn play(vfs: &Vfs, map: &ScenarioMap, stats: &ArmyStatsDb, job: &Job, opts: &RubricOpts) -> Played {
    let players: Vec<(u8, Faction)> = (0..opts.side * 2)
        .map(|i| {
            if i % 2 == 0 {
                (0, job.armies.0)
            } else {
                (1, job.armies.1)
            }
        })
        .collect();
    let setup = MatchSetup {
        seed: job.seed,
        players,
    };
    let mut world = open(vfs, map, stats, &setup);
    let team_of = |w: &SimWorld, p: usize| usize::from(w.players[p].team.min(1));
    let mut ais: Vec<TacticalAiController> = (0..world.players.len())
        .map(|p| {
            let who = &opts.sides[usize::from(team_of(&world, p) != job.a_team)];
            let id = world.players[p].id;
            let army = world.players[p].faction;
            let mut ai =
                ai_with_terrain(TacticalAiController::new_with_level(id, who.level), &world);
            ai.m86.rules = who.rules;
            ai.m86.commander = who.commander.filter(|c| {
                poz2_sim::RetailCommander::by_server_id(*c).is_some_and(|r| r.faction == army)
            });
            ai.m86.wishes.clone_from(&who.wishes);
            if who.weights.is_some() {
                ai.m86.brain.weights.clone_from(&who.weights);
            }
            ai.m86.strategy = who.strategy.filter(|k| {
                poz2_sim::ai_ladder::strategies_for(army)
                    .iter()
                    .any(|s| s.key == *k)
            });
            ai
        })
        .collect();
    let mut battle = BattleProbe::new(&world);
    let mut logs: [SideLog; 2] = Default::default();
    let mut survey: BTreeMap<String, u64> = BTreeMap::new();
    let mut alive: BTreeMap<u32, (usize, f64)> = BTreeMap::new();
    // Of each seat: when it first saw an armed vehicle, and whether that was answered.
    let mut armor_seen: Vec<Option<u64>> = vec![None; world.players.len()];
    let mut armor_answered = vec![false; world.players.len()];
    let mut running: BTreeMap<u32, usize> = BTreeMap::new();
    for _ in 0..opts.ticks {
        if world.winner_team.is_some() {
            break;
        }
        let mut orders = Vec::new();
        for (pid, ai) in ais.iter_mut().enumerate() {
            if ai.thinks_at(world.tick) {
                let begin = Instant::now();
                let obs = world.observe(pid as u8);
                let observed = begin.elapsed();
                if armor_seen[pid].is_none()
                    && obs.enemies.iter().any(|e| e.ticks_since_seen == 0 && armed_vehicle(e.role))
                {
                    armor_seen[pid] = Some(world.tick);
                }
                if opts.survey {
                    for c in &obs.m85.m86.hand {
                        let key = format!("{:?} {} {:?}", c.kind, c.stem, c.aim);
                        *survey.entry(key).or_default() += 1;
                    }
                }
                let begin = Instant::now();
                let cmds = ai.decide(&obs);
                let us = begin.elapsed().as_secs_f64() * 1e6;
                let extra = &mut logs[team_of(&world, pid)].extra;
                extra.thinks += 1;
                extra.think_us += us;
                extra.think_max_us = extra.think_max_us.max(us);
                extra.observe_us += observed.as_secs_f64() * 1e6;
                orders.push((pid, cmds));
            }
        }
        for (pid, cmds) in &orders {
            let bank = |w: &SimWorld| {
                let r = &w.players[*pid].resources;
                [r.manpower, r.munitions, r.fuel]
            };
            for cmd in cmds {
                if let Some(t) = tactic(cmd) {
                    logs[team_of(&world, *pid)].tactics[t] += 1;
                }
                let before = bank(&world);
                world.apply_commands(*pid as u8, std::slice::from_ref(cmd));
                battle.note_order(*pid as u8, cmd, before, bank(&world));
            }
        }
        world.step();
        battle.on_tick(&world);
        // An OKW supply truck is a building on wheels: it is gone when it has set up.
        for s in world
            .squads
            .values()
            .filter(|s| s.models > 0 && !s.retail_squad.contains("sws_halftrack"))
        {
            alive
                .entry(s.id)
                .or_insert_with(|| (usize::from(s.team.min(1)), value(s.role)));
        }
        alive.retain(|id, (team, worth)| {
            let lives = world.squads.get(id).is_some_and(|s| s.models > 0);
            // Merged into a gun crew is not killed either.
            if !lives && !world.last_recrewed_donor_ids.contains(id) {
                logs[*team].lost_value += *worth;
            }
            lives
        });
        for (pid, seen) in armor_seen.iter().enumerate() {
            let Some(since) = seen.filter(|_| !armor_answered[pid]) else {
                continue;
            };
            let answer = world.squads.values().any(|s| {
                usize::from(s.owner) == pid
                    && s.models > 0
                    && matches!(s.role, SquadRole::AtGun | SquadRole::TankDestroyer)
            });
            if answer {
                armor_answered[pid] = true;
                let extra = &mut logs[team_of(&world, pid)].extra;
                extra.at_secs += (world.tick - since) as f64 / f64::from(SIM_TICK_HZ);
                extra.at_answered += 1;
            }
        }
        running.retain(|id, team| {
            let lives = world.squads.get(id).filter(|s| s.models > 0);
            if lives.is_none() && !world.last_recrewed_donor_ids.contains(id) {
                logs[*team].extra.died_running += 1;
            }
            lives.is_some_and(|s| s.retreating)
        });
        for s in world.squads.values().filter(|s| s.retreating && s.models > 0) {
            let team = usize::from(s.team.min(1));
            if running.insert(s.id, team).is_none() {
                logs[team].extra.retreats += 1;
            }
        }
        if world.tick <= EARLY_MINUTES * 60 * u64::from(SIM_TICK_HZ) {
            for p in &world.points {
                if let Some(t) = p.owner_team {
                    let kind = match p.kind {
                        poz2_sim::PointKind::Victory => 0,
                        poz2_sim::PointKind::Fuel => 1,
                        poz2_sim::PointKind::Munition => 2,
                        poz2_sim::PointKind::Strategic => 3,
                    };
                    logs[usize::from(t.min(1))].extra.early_held[kind] +=
                        1.0 / (60.0 * f64::from(SIM_TICK_HZ));
                }
            }
        }
        for p in &world.players {
            if p.resources.manpower > 400.0 {
                logs[usize::from(p.team.min(1))].idle_bank += 1;
            }
        }
        if let Some(i) = GROWTH_MARKS
            .iter()
            .position(|m| world.tick == m * 60 * u64::from(SIM_TICK_HZ))
        {
            for (t, log) in logs.iter_mut().enumerate() {
                log.growth[i] = growth(&world, &battle, t, log.lost_value);
            }
        }
        if let Some(i) = MARKS
            .iter()
            .position(|m| world.tick == m * 60 * u64::from(SIM_TICK_HZ))
        {
            for (t, log) in logs.iter_mut().enumerate() {
                let fuel: f64 = world
                    .players
                    .iter()
                    .zip(&battle.players)
                    .filter(|(p, _)| usize::from(p.team.min(1)) == t)
                    .map(|(_, b)| b.earned[2])
                    .sum();
                log.curve[i] = [
                    f64::from(world.team_vp[t]),
                    fuel / opts.side as f64,
                    log.lost_value,
                ];
            }
        }
    }
    for (pid, seen) in armor_seen.iter().enumerate() {
        if seen.is_some() && !armor_answered[pid] {
            logs[team_of(&world, pid)].extra.at_never += 1;
        }
    }
    for (pid, stats) in world.match_stats.players.iter().enumerate() {
        let armour = &mut logs[team_of(&world, pid)].extra.armour;
        for (name, u) in stats.unit_stats.iter().filter(|(_, u)| u.is_vehicle) {
            let row = [
                f64::from(u.produced),
                f64::from(u.lost),
                f64::from(u.kills),
                f64::from(u.vehicle_kills),
                f64::from(u.infantry_damage),
                f64::from(u.vehicle_damage),
            ];
            for (a, b) in armour.entry(name.clone()).or_default().iter_mut().zip(row) {
                *a += b;
            }
        }
    }
    let mut a_seats = Vec::new();
    for (p, b) in battle.players.iter().enumerate() {
        let t = team_of(&world, p);
        logs[t].battle.add(b);
        let log = &mut logs[t];
        log.acted.resize(RULES.len(), 0);
        for (sum, n) in log.acted.iter_mut().zip(&ais[p].m86.acted) {
            *sum += n;
        }
        if t == job.a_team {
            a_seats.push(p);
        }
    }
    for (t, log) in logs.iter_mut().enumerate() {
        log.vp = world.team_vp[t];
    }
    let lead = world.team_vp[0] - world.team_vp[1];
    let won = world
        .winner_team
        .map(usize::from)
        .or_else(|| (lead.abs() >= DRAW_VP).then_some(usize::from(lead < 0)));
    let choice = |p: usize| {
        let commander = world.players[p]
            .active_retail_commander
            .and_then(poz2_sim::RetailCommander::by_server_id)
            .map_or("-", |c| c.name);
        format!("{commander} / {}", ais[p].strategy().map_or("-", |s| s.key))
    };
    Played {
        pair: (job.map, job.armies, job.seed),
        armies: job.armies,
        a_team: job.a_team,
        won,
        decided: world.winner_team.is_some(),
        minutes: world.tick as f64 / f64::from(SIM_TICK_HZ) / 60.0,
        line: format!(
            "{} v {} seed {:<6} A={} VP {:>4}/{:<4} A plays {} {:#018x}",
            short(job.armies.0),
            short(job.armies.1),
            job.seed,
            job.a_team,
            world.team_vp[0],
            world.team_vp[1],
            a_seats
                .iter()
                .map(|p| choice(*p))
                .collect::<Vec<_>>()
                .join("; "),
            world.state_hash()
        ),
        hash: format!("{:#018x}", world.state_hash()),
        logs,
        survey,
    }
}

fn pairings(opts: &RubricOpts) -> Vec<(Faction, Faction)> {
    let mut out = Vec::new();
    for a in ARMIES {
        for b in ARMIES {
            let retail = ALLIES.contains(&a) && AXIS.contains(&b)
                || ALLIES.contains(&b) && AXIS.contains(&a);
            let tag = format!("{}:{}", short(a), short(b)).to_lowercase();
            let wanted = opts
                .only
                .as_deref()
                .is_none_or(|q| tag.contains(&q.to_lowercase()));
            if (retail || opts.all_pairs) && wanted {
                out.push((a, b));
            }
        }
    }
    out
}

/// Every pairing and seed twice, A in either seat, neighbours in the list.
fn play_all(vfs: &Vfs, opts: &RubricOpts) -> Result<Vec<Played>> {
    let stats = ArmyStatsDb::load_from_vfs(vfs);
    let maps: Vec<ScenarioMap> = opts
        .maps
        .iter()
        .map(|q| ScenarioMap::load_from_vfs(vfs, q).with_context(|| q.clone()))
        .collect::<Result<_>>()?;
    let mut jobs = Vec::new();
    for map in 0..maps.len() {
        for sd in 0..opts.seeds.max(1) {
            for (i, armies) in pairings(opts).into_iter().enumerate() {
                for a_team in [0, 1] {
                    let plays = [armies.0, armies.1][a_team];
                    if opts.a_army.is_some_and(|f| f != plays) {
                        continue;
                    }
                    // One AI against itself plays the same match in either seat.
                    if a_team == 1 && opts.sides[0].plays_like(&opts.sides[1]) {
                        continue;
                    }
                    jobs.push(Job {
                        map,
                        armies,
                        seed: opts.seed + sd * 1000 + i as u64,
                        a_team,
                    });
                }
            }
        }
    }
    anyhow::ensure!(!jobs.is_empty(), "no pairing matches {:?}", opts.only);
    Ok(in_parallel(jobs.len(), workers(opts.jobs), |k| {
        play(vfs, &maps[jobs[k].map], &stats, &jobs[k], opts)
    }))
}

/// The mean length of the matches a side won, and how many there were.
fn minutes_to_win(minutes: impl Iterator<Item = f64>) -> String {
    let all: Vec<f64> = minutes.collect();
    if all.is_empty() {
        return "none won".into();
    }
    let mean = all.iter().sum::<f64>() / all.len() as f64;
    format!("{mean:.1} ({} won)", all.len())
}

/// Mean of a figure, and its standard error over the pairs of matches with the seats changed
/// (`None` with a single pair). With `--as` most matches have no such partner and stand alone.
fn paired(played: &[Played], f: impl Fn(&Played) -> f64) -> (f64, Option<f64>) {
    let groups: Vec<Vec<f64>> = played
        .chunk_by(|a, b| a.pair == b.pair)
        .map(|g| g.iter().map(&f).collect())
        .collect();
    spread(&groups)
}

/// Mean over all values, and its standard error when the groups are independent.
fn spread(groups: &[Vec<f64>]) -> (f64, Option<f64>) {
    let n = groups.len() as f64;
    let all = groups.iter().map(Vec::len).sum::<usize>() as f64;
    let mean = groups.iter().flatten().sum::<f64>() / all;
    if groups.len() < 2 {
        return (mean, None);
    }
    let off = |g: &Vec<f64>| g.iter().map(|x| x - mean).sum::<f64>();
    let var = groups.iter().map(|g| off(g).powi(2)).sum::<f64>() * n / (n - 1.0);
    (mean, Some(var.sqrt() / all))
}

pub fn run(vfs: &Vfs, opts: &RubricOpts) -> Result<()> {
    let start = Instant::now();
    let played = play_all(vfs, opts)?;
    let [a, b] = &opts.sides;
    println!(
        "AI rubric: A = L{} [{}] against B = L{} [{}]: {} matches, {}v{} on {}, seed {} +{}, {:.0} s",
        a.level,
        a.name,
        b.level,
        b.name,
        played.len(),
        opts.side,
        opts.side,
        opts.maps.join(", "),
        opts.seed,
        opts.seeds,
        start.elapsed().as_secs_f32()
    );
    if opts.verbose {
        for p in &played {
            println!("  {:>5.1} {} {:.1} min", p.score(), p.line, p.minutes);
        }
    }
    let (score, err) = paired(&played, Played::score);
    match err {
        Some(e) if e > 1e-6 => {
            let sigma = (score - 50.0) / e;
            println!("\nSCORE of A {score:.2} +-{e:.2} ({sigma:+.1} sigma; 50 = equal)");
        }
        Some(_) => println!("\nSCORE of A {score:.2} +-0.00 (50 = equal)"),
        None => println!("\nSCORE of A {score:.2} (one pair: no error known; 50 = equal)"),
    }
    for (i, (name, weight)) in SHARES.iter().enumerate() {
        let (m, e) = paired(&played, |p| 100.0 * p.shares()[i]);
        let e = e.map_or(String::new(), |e| format!("+-{e:.1}"));
        print!("  {name} {m:.1}{e} (x{weight:.0})");
        if i % 3 == 2 {
            println!();
        }
    }
    let won = |by_a: bool| {
        minutes_to_win(played.iter().filter_map(|p| {
            p.won
                .filter(|t| (*t == p.a_team) == by_a)
                .map(|_| p.minutes)
        }))
    };
    println!("  minutes to a win: A {}, B {}", won(true), won(false));

    let side = |of_a: bool| {
        let mut sum = SideLog::default();
        sum.acted.resize(RULES.len(), 0);
        for p in &played {
            let l = &p.logs[if of_a { p.a_team } else { 1 - p.a_team }];
            sum.battle.add(&l.battle);
            sum.extra.add(&l.extra);
            sum.lost_value += l.lost_value;
            sum.idle_bank += l.idle_bank;
            sum.vp += l.vp;
            for (s, n) in sum.tactics.iter_mut().zip(&l.tactics) {
                *s += n;
            }
            for (s, n) in sum.acted.iter_mut().zip(&l.acted) {
                *s += n;
            }
        }
        sum
    };
    let sums = [side(true), side(false)];
    let seats = f64::from(sums[0].battle.seats.max(1));
    println!("\na player and match                    A         B");
    let row = |name: &str, f: &dyn Fn(&SideLog) -> f64| {
        println!("{name:<30} {:>9.1} {:>9.1}", f(&sums[0]), f(&sums[1]));
    };
    row("manpower bled (refill + lost)", &|l| {
        (l.battle.spent[1][0] + l.lost_value) / seats
    });
    row("  of it reinforcement", &|l| l.battle.spent[1][0] / seats);
    row("squads lost (inf + team)", &|l| {
        f64::from(l.battle.lost[0] + l.battle.lost[1]) / seats
    });
    row("enemy squads wiped", &|l| {
        f64::from(l.battle.wiped_enemy) / seats
    });
    row("vehicles fielded", &|l| {
        f64::from(l.battle.built[2]) / seats
    });
    row("vehicle survival %", &|l| {
        f64::from(l.battle.vehicle_survival_pct())
    });
    row("damage dealt / taken", &|l| {
        l.battle.damage_dealt / l.battle.damage_taken.max(1.0)
    });
    row("VP held (of the points)", &|l| {
        l.battle.held[0] as f64 / l.battle.ticks.max(1) as f64
    });
    row("fuel points held", &|l| {
        l.battle.held[1] as f64 / l.battle.ticks.max(1) as f64
    });
    row("mean manpower float", &|l| {
        l.battle.float_sum[0] / l.battle.float_ticks.max(1) as f64
    });
    row("mean munitions float", &|l| {
        l.battle.float_sum[1] / l.battle.float_ticks.max(1) as f64
    });
    row("mean fuel float", &|l| {
        l.battle.float_sum[2] / l.battle.float_ticks.max(1) as f64
    });
    row("% of the time over 400 MP", &|l| {
        100.0 * l.idle_bank as f64 / l.battle.float_ticks.max(1) as f64
    });
    row("retreats", &|l| f64::from(l.extra.retreats) / seats);
    row("  of them died on the way %", &|l| {
        100.0 * f64::from(l.extra.died_running) / f64::from(l.extra.retreats.max(1))
    });
    row("secs to answer the first armor", &|l| {
        l.extra.at_secs / f64::from(l.extra.at_answered.max(1))
    });
    row("  never answered %", &|l| {
        100.0 * f64::from(l.extra.at_never)
            / f64::from((l.extra.at_never + l.extra.at_answered).max(1))
    });
    row("points held in the first 5 min", &|l| {
        l.extra.early_held.iter().sum::<f64>() / played.len() as f64 / EARLY_MINUTES as f64
    });
    row("microseconds a think", &|l| {
        l.extra.think_us / l.extra.thinks.max(1) as f64
    });
    row("  the longest", &|l| l.extra.think_max_us);
    let decided = played.iter().filter(|p| p.decided).count();
    println!(
        "matches that ended before the time: {decided} of {}, {:.1} min a match",
        played.len(),
        played.iter().map(|p| p.minutes).sum::<f64>() / played.len() as f64
    );
    if let Some(path) = &opts.json {
        write_json(path, opts, &played, (score, err))?;
    }
    println!("\nover the matches that got so far (A | B)");
    println!("            matches     tickets        fuel earned    value lost");
    for (i, m) in MARKS.iter().enumerate() {
        let there: Vec<&Played> = played.iter().filter(|p| reached(p, *m)).collect();
        if there.is_empty() {
            continue;
        }
        let n = there.len();
        let c = |s: usize, k: usize| {
            let seat = |p: &Played| if s == 0 { p.a_team } else { 1 - p.a_team };
            let sum: f64 = there.iter().map(|p| p.logs[seat(p)].curve[i][k]).sum();
            sum / n as f64
        };
        println!(
            "{m:>4} min    {n:>7} {:>6.0} |{:>4.0}   {:>6.0} |{:>4.0}   {:>6.0} |{:>5.0}",
            c(0, 0),
            c(1, 0),
            c(0, 1),
            c(1, 1),
            c(0, 2),
            c(1, 2)
        );
    }
    println!("\nvehicles: built and lost (A | B), and what each one built did (A | B)");
    let names: std::collections::BTreeSet<&String> =
        sums.iter().flat_map(|s| s.extra.armour.keys()).collect();
    for name in names {
        let row = |s: usize| sums[s].extra.armour.get(name).copied().unwrap_or_default();
        let (a, b) = (row(0), row(1));
        if a[0] + b[0] < 4.0 {
            continue;
        }
        let each = |r: [f64; 6], i: usize| r[i] / r[0].max(1.0);
        println!(
            "  {name:<34} built {:>4} |{:>4}  lost {:>3} |{:>3}  men killed {:>4.1} |{:>4.1}  damage to infantry {:>4.0} |{:>4.0}  to vehicles {:>4.0} |{:>4.0}",
            a[0], b[0], a[1], b[1], each(a, 2), each(b, 2), each(a, 4), each(b, 4), each(a, 5), each(b, 5),
        );
    }
    println!("\ntactical orders a player and match (A | B)");
    for (i, name) in TACTICS.iter().enumerate() {
        let c = |s: usize| f64::from(sums[s].tactics[i]) / seats;
        print!("  {name:<11}{:>5.1} |{:>5.1}", c(0), c(1));
        if i % 4 == 3 {
            println!();
        }
    }
    if sums.iter().any(|s| s.acted.iter().any(|n| *n > 0)) {
        println!("rules that acted, times a player and match (A | B)");
        for (i, r) in RULES.iter().enumerate() {
            let c = |s: usize| f64::from(sums[s].acted[i]) / seats;
            if c(0) + c(1) > 0.0 {
                println!("  {:<18}{:>7.2} |{:>7.2}", r.key, c(0), c(1));
            }
        }
    }

    println!("\narmy   as A: won-drawn-lost  win%  score  VP lead | as B: win% (Allies v Axis)");
    for f in ARMIES {
        let mut rec = [[0u32; 3]; 2];
        let (mut points, mut lead) = (0.0, 0i64);
        for p in &played {
            for (team, of) in [(0, p.armies.0), (1, p.armies.1)] {
                if of != f || p.armies.0 == p.armies.1 {
                    continue;
                }
                let r = match p.won {
                    Some(t) if t == team => 0,
                    None => 1,
                    Some(_) => 2,
                };
                rec[usize::from(team != p.a_team)][r] += 1;
                if team == p.a_team {
                    points += p.score();
                    lead += i64::from(p.logs[team].vp - p.logs[1 - team].vp);
                }
            }
        }
        let pct = |r: [u32; 3]| {
            100.0 * (f64::from(r[0]) + 0.5 * f64::from(r[1]))
                / f64::from((r[0] + r[1] + r[2]).max(1))
        };
        let as_a = f64::from((rec[0][0] + rec[0][1] + rec[0][2]).max(1));
        println!(
            "{:<6} {:>20} {:>6.1} {:>6.1} {:>+7.0}  | {:>6.1}",
            short(f),
            format!("{}-{}-{}", rec[0][0], rec[0][1], rec[0][2]),
            pct(rec[0]),
            points / as_a,
            lead as f64 / as_a,
            pct(rec[1])
        );
    }
    if opts.growth {
        print_growth(&played, opts.side as f64);
    }
    if opts.survey {
        let mut all: BTreeMap<&str, u64> = BTreeMap::new();
        for (k, n) in played.iter().flat_map(|p| &p.survey) {
            *all.entry(k).or_default() += n;
        }
        println!("\nbuttons that could be pressed (thinks x squads)");
        let mut rows: Vec<_> = all.into_iter().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1));
        for (k, n) in rows {
            println!("{n:>9} {k}");
        }
    }
    Ok(())
}

/// The figures of a report, for both sides, and one line a match.
fn write_json(
    path: &std::path::Path,
    opts: &RubricOpts,
    played: &[Played],
    (score, err): (f64, Option<f64>),
) -> Result<()> {
    use serde_json::json;
    let n = played.len().max(1) as f64;
    let side = |of_a: bool| {
        let mut sum = SideLog::default();
        for p in played {
            let l = &p.logs[if of_a { p.a_team } else { 1 - p.a_team }];
            sum.battle.add(&l.battle);
            sum.extra.add(&l.extra);
            sum.lost_value += l.lost_value;
        }
        let (b, x) = (&sum.battle, &sum.extra);
        let seats = f64::from(b.seats.max(1));
        let floats = b.float_sum.map(|s| s / b.float_ticks.max(1) as f64);
        let held = b.held.map(|h| h as f64 / b.ticks.max(1) as f64);
        json!({
            "float_mp_mun_fuel": floats,
            "held_vp_fuel_mun_plain": held,
            "early_held_vp_fuel_mun_plain": x.early_held.map(|h| h / n / EARLY_MINUTES as f64),
            "squads_lost_a_seat": f64::from(b.lost[0] + b.lost[1]) / seats,
            "enemy_squads_wiped_a_seat": f64::from(b.wiped_enemy) / seats,
            "value_lost_a_seat": sum.lost_value / seats,
            "reinforce_mp_a_seat": b.spent[1][0] / seats,
            "vehicles_built_a_seat": f64::from(b.built[2]) / seats,
            "vehicle_survival_pct": b.vehicle_survival_pct(),
            "damage_ratio": b.damage_dealt / b.damage_taken.max(1.0),
            "retreats_a_seat": f64::from(x.retreats) / seats,
            "died_retreating_pct": 100.0 * f64::from(x.died_running) / f64::from(x.retreats.max(1)),
            "at_answer_secs": x.at_secs / f64::from(x.at_answered.max(1)),
            "at_never_pct": 100.0 * f64::from(x.at_never) / f64::from((x.at_never + x.at_answered).max(1)),
            "ai_ms_a_think": x.think_us / x.thinks.max(1) as f64 / 1000.0,
            "ai_ms_a_think_longest": x.think_max_us / 1000.0,
            "observe_ms_a_think": x.observe_us / x.thinks.max(1) as f64 / 1000.0,
            "ai_ms_a_tick_and_player": x.think_us / b.ticks.max(1) as f64 / 1000.0,
        })
    };
    let count = |f: &dyn Fn(&Played) -> bool| played.iter().filter(|p| f(p)).count();
    let won = count(&|p| p.won == Some(p.a_team));
    let drawn = count(&|p| p.won.is_none());
    let lead = |p: &Played| f64::from(p.logs[p.a_team].vp - p.logs[1 - p.a_team].vp);
    let (margin, margin_err) = paired(played, lead);
    let shares: BTreeMap<&str, f64> = SHARES
        .iter()
        .enumerate()
        .map(|(i, (name, _))| (*name, paired(played, |p| 100.0 * p.shares()[i]).0))
        .collect();
    let report = json!({
        "a": opts.sides[0].name, "b": opts.sides[1].name,
        "level": [opts.sides[0].level, opts.sides[1].level],
        "side": opts.side, "maps": opts.maps, "seed": opts.seed, "seeds": opts.seeds,
        "ticks": opts.ticks, "matches": played.len(),
        "a_won_drawn_lost": [won, drawn, played.len() - won - drawn],
        "a_win_pct": 100.0 * (won as f64 + 0.5 * drawn as f64) / n,
        "vp_margin": margin, "vp_margin_error": margin_err,
        "score": score, "score_error": err, "shares": shares,
        "decided_pct": 100.0 * count(&|p| p.decided) as f64 / n,
        "minutes": played.iter().map(|p| p.minutes).sum::<f64>() / n,
        "side_a": side(true), "side_b": side(false),
        "each": played.iter().map(|p| json!({
            "map": opts.maps[p.pair.0], "armies": [short(p.armies.0), short(p.armies.1)],
            "seed": p.pair.2, "a_team": p.a_team, "won": p.won.map(|t| t == p.a_team),
            "lead": lead(p), "minutes": p.minutes, "decided": p.decided, "score": p.score(),
            "hash": p.hash,
        })).collect::<Vec<_>>(),
    });
    std::fs::write(path, serde_json::to_string_pretty(&report)?)
        .with_context(|| path.display().to_string())
}

/// Whether the match was still on at `minute`.
fn reached(p: &Played, minute: u64) -> bool {
    p.minutes >= minute as f64 - 0.01
}

/// How every army grows, against how its enemies do in the same matches.
fn print_growth(played: &[Played], side: f64) {
    println!("\nhow the armies grow, a player (own | enemy's), over the matches that got so far");
    print!("{:<9}", "");
    for name in GROWTH {
        print!("{name:>14}");
    }
    println!();
    for f in ARMIES {
        for (i, minute) in GROWTH_MARKS.iter().enumerate() {
            let mut sum = [[0.0; GROWTH.len()]; 2];
            let mut n = 0.0;
            for p in played.iter().filter(|p| reached(p, *minute)) {
                for (team, of) in [(0, p.armies.0), (1, p.armies.1)] {
                    if of != f {
                        continue;
                    }
                    n += 1.0;
                    for (s, l) in sum.iter_mut().zip([&p.logs[team], &p.logs[1 - team]]) {
                        for (x, y) in s.iter_mut().zip(l.growth[i]) {
                            *x += y / side;
                        }
                    }
                }
            }
            if n < 1.0 {
                continue;
            }
            print!("{} {minute:>2} min", short(f));
            for (k, (own, foe)) in sum[0].iter().zip(sum[1]).enumerate() {
                let digits = usize::from(k < 9);
                print!("{:>8.*} |{:>4.*}", digits, own / n, digits, foe / n);
            }
            println!();
        }
    }
}

/// `commanders:usf` or `strategies:ukf`: every choice of that army against its enemies, on
/// the same seeds.
pub fn run_choices(vfs: &Vfs, what: &str, opts: &RubricOpts) -> Result<()> {
    let (kind, who) = what
        .split_once(':')
        .context("commanders:usf or strategies:ukf")?;
    let f = army(who).with_context(|| format!("no army {who}"))?;
    let mut rows = Vec::new();
    let choices: Vec<(String, Option<u32>, Option<&'static str>)> = match kind {
        "commanders" => f
            .commander_roster()
            .iter()
            .map(|c| {
                (
                    format!("{} {}", c.server_id, c.key()),
                    Some(c.server_id),
                    None,
                )
            })
            .collect(),
        "strategies" => poz2_sim::ai_ladder::strategies_for(f)
            .iter()
            .map(|s| (s.key.to_string(), None, Some(s.key)))
            .collect(),
        _ => bail!("commanders:usf or strategies:ukf"),
    };
    for (name, commander, strategy) in choices {
        let mut o = opts.clone();
        // What A was asked to play besides stays.
        if commander.is_some() {
            o.sides[0].commander = commander;
        }
        if strategy.is_some() {
            o.sides[0].strategy = strategy;
        }
        o.a_army = Some(f);
        let mine = play_all(vfs, &o)?;
        let n = mine.len() as f64;
        let mean = |x: &dyn Fn(&Played) -> f64| mine.iter().map(x).sum::<f64>() / n;
        let score = mean(&|p| p.score());
        let sd = (mean(&|p| (p.score() - score).powi(2)) / n).sqrt();
        let win = mean(&|p| 100.0 * p.shares()[0]);
        let lead = mean(&|p| f64::from(p.logs[p.a_team].vp - p.logs[1 - p.a_team].vp));
        rows.push((score, format!(
            "{name:<52} {n:>4.0} matches  score {score:>5.1} +-{sd:.1}  win {win:>5.1}%  VP {lead:>+5.0}"
        )));
        eprintln!("{}", rows.last().map_or("", |r| r.1.as_str()));
    }
    rows.sort_by(|x, y| y.0.total_cmp(&x.0));
    println!(
        "{what} for A [{}] against B [{}], {}v{} on {}",
        opts.sides[0].name,
        opts.sides[1].name,
        opts.side,
        opts.side,
        opts.maps.join(", ")
    );
    for r in rows {
        println!("{}", r.1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_error_is_that_of_the_pairs_and_unknown_for_one() {
        assert_eq!(spread(&[vec![40.0, 60.0]]), (50.0, None));
        // Two pairs: 50 and 60 on average.
        let (mean, err) = spread(&[vec![40.0, 60.0], vec![55.0, 65.0]]);
        assert_eq!(mean, 55.0);
        assert!((err.unwrap() - 5.0).abs() < 1e-9, "{err:?}");
        // A match without a partner counts once, not twice.
        let (mean, _) = spread(&[vec![40.0, 60.0], vec![80.0]]);
        assert_eq!(mean, 60.0);
        assert_eq!(spread(&[vec![50.0], vec![50.0]]), (50.0, Some(0.0)));
    }

    /// #140: a bank for a call-in is a plan, not waste; what lies on top of it is.
    #[test]
    fn a_bank_for_one_call_in_is_not_idle() {
        assert_eq!(unspent([0.0, 2500.0, 0.0], 10), 0.0);
        assert_eq!(unspent([0.0, 5000.0, 0.0], 10), 500.0 - MUNITIONS_KEPT);
        assert_eq!(unspent([1000.0, 0.0, 100.0], 10), 130.0);
        assert_eq!(unspent([0.0; 3], 0), 0.0);
    }

    #[test]
    fn a_side_is_what_its_words_say() {
        let p = Player::parse("L12,none,+camo,cmd=186415", 20).unwrap();
        assert_eq!((p.level, p.commander), (12, Some(186_415)));
        assert_eq!(
            p.rules,
            RuleSet::default().with(RuleSet::find("camo").unwrap())
        );
        for wrong in [
            "cmd=18641",
            "+nonsense",
            "strat=nonsense",
            "want=nonsense",
            "weights=nonsense",
            "nonsense",
        ] {
            assert!(Player::parse(wrong, 20).is_err(), "{wrong}");
        }
    }
}
