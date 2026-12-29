//! Teaches the decision model ([`poz2_sim::ai_decision_model`]) by self-play.
//!
//! In every match each team plays with weights of its own: those of the last round, moved at
//! random. What a weight is worth is how many tickets the team that had more of it led by. Each
//! round moves all weights a step in the direction that won tickets.
//!
//! ```text
//! cargo run --release -p poz2-sim --example ai_model_tuner -- mode=tune rounds=4 matches=2400 \
//!     fields=(2-4)_langres/langres:1:9600,4p_minsk_pocket_frontline:2:14400 out=weights
//! cargo run --release -p poz2-sim --example ai_model_tuner -- mode=duel a=weights/round4.txt b=none
//! cargo run --release -p poz2-sim --example ai_model_tuner -- mode=print a=weights/round4.txt
//! ```
//!
//! It needs the installed game.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use poz2_map::ScenarioMap;
use poz2_sim::ai_decision_model::{DecisionWeights, ONE};
use poz2_sim::ai_ladder::RuleSet;
use poz2_sim::match_play::match_metrics::ai_with_terrain;
use poz2_sim::{
    ArmyStatsDb, Faction, MatchSetup, PlayerController, SimWorld, TacticalAiController,
};
use poz2_vfs::Vfs;

const ALLIES: [Faction; 3] = [Faction::Soviet, Faction::UsForces, Faction::British];
const AXIS: [Faction; 2] = [Faction::Wehrmacht, Faction::Okw];
/// Tickets a won match is worth on top of the lead, and the lead that counts at most.
const WIN: f32 = 60.0;
const LEAD: f32 = 350.0;
/// ... and what a win at the first tick would be worth on top: less than [`WIN`], so a slow
/// win beats every quick defeat.
const SPEED: f32 = 40.0;

/// What a match was worth to team 0: its lead, whether it won, and how soon (`played`: the
/// share of the time allowed).
fn fitness(lead: f32, won: i32, played: f32) -> f32 {
    lead.clamp(-LEAD, LEAD) + won as f32 * (WIN + SPEED * (1.0 - played.clamp(0.0, 1.0)))
}

struct Field {
    name: String,
    map: ScenarioMap,
    side: usize,
    ticks: u64,
}

struct Bench {
    vfs: Vfs,
    stats: ArmyStatsDb,
    fields: Vec<Field>,
    level: u8,
}

struct Job {
    field: usize,
    pair: usize,
    seed: u64,
    /// The weights of either team; `None` plays without the model.
    brains: [Option<Arc<DecisionWeights>>; 2],
}

/// Small, seeded and the same everywhere.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// About normal: twelve dice.
    fn normal(&mut self) -> f32 {
        let unit = |d: u64| (d >> 40) as f32 / (1u64 << 24) as f32;
        (0..12).map(|_| unit(self.next())).sum::<f32>() - 6.0
    }
}

impl Bench {
    /// The lead of team 0 in tickets, who won (1, 0, -1), and the share of the time it took.
    fn play(&self, job: &Job) -> (f32, i32, f32) {
        let field = &self.fields[job.field];
        let armies = (ALLIES[job.pair / 2], AXIS[job.pair % 2]);
        let setup = MatchSetup {
            seed: job.seed,
            players: (0..field.side * 2)
                .map(|i| {
                    if i % 2 == 0 {
                        (0, armies.0)
                    } else {
                        (1, armies.1)
                    }
                })
                .collect(),
        };
        let mut world =
            SimWorld::from_map_with_setup(field.map.clone(), self.stats.clone(), &setup);
        world.enrich_world_buildings_from_vfs(&self.vfs);
        world.bake_house_nav();
        let model = RuleSet::find("decision-model").expect("the rule");
        let mut ais: Vec<TacticalAiController> = (world.players.iter())
            .map(|p| {
                let mut ai = TacticalAiController::new_with_level(p.id, self.level)
                    .with_strategy_seed(job.seed);
                let brain = job.brains[usize::from(p.team)].clone();
                let rules = RuleSet::for_level(self.level);
                ai.m86.rules = if brain.is_some() {
                    rules.with(model)
                } else {
                    rules.without(model)
                };
                ai.m86.brain.weights = brain;
                ai_with_terrain(ai, &world)
            })
            .collect();
        while world.tick < field.ticks && world.winner_team.is_none() {
            let mut orders = Vec::new();
            for (pid, ai) in ais.iter_mut().enumerate() {
                if ai.thinks_at(world.tick) {
                    orders.push((pid as u8, ai.decide(&world.observe(pid as u8))));
                }
            }
            for (pid, cmds) in &orders {
                world.apply_commands(*pid, cmds);
            }
            world.step();
        }
        let lead = world.team_vp[0] - world.team_vp[1];
        let won = match world.winner_team {
            Some(0) => 1,
            Some(_) => -1,
            None if lead.abs() < 25 => 0,
            None => lead.signum(),
        };
        (
            lead as f32,
            won,
            world.tick as f32 / field.ticks.max(1) as f32,
        )
    }

    fn play_all(&self, jobs: &[Job]) -> Vec<(f32, i32, f32)> {
        let next = AtomicUsize::new(0);
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get().min(12));
        let mut out: Vec<(usize, (f32, i32, f32))> = std::thread::scope(|s| {
            let hands: Vec<_> = (0..workers)
                .map(|_| {
                    s.spawn(|| {
                        let mut out = Vec::new();
                        loop {
                            let k = next.fetch_add(1, Ordering::Relaxed);
                            let Some(job) = jobs.get(k) else { break out };
                            out.push((k, self.play(job)));
                        }
                    })
                })
                .collect();
            hands
                .into_iter()
                .flat_map(|h| h.join().expect("a match"))
                .collect()
        });
        out.sort_by_key(|o| o.0);
        out.into_iter().map(|o| o.1).collect()
    }

    /// `a` against `b`, each pairing with the teams changed.
    fn duel(&self, a: Option<&DecisionWeights>, b: Option<&DecisionWeights>, n: usize, seed: u64) {
        let side = |w: Option<&DecisionWeights>| w.cloned().map(Arc::new);
        let (a, b) = (side(a), side(b));
        for (f, field) in self.fields.iter().enumerate() {
            let jobs: Vec<Job> = (0..n)
                .map(|k| Job {
                    field: f,
                    pair: k / 2 % 6,
                    seed: seed + (k / 2) as u64,
                    brains: if k % 2 == 0 {
                        [a.clone(), b.clone()]
                    } else {
                        [b.clone(), a.clone()]
                    },
                })
                .collect();
            let (mut score, mut leads) = (0.0f64, Vec::new());
            for (k, (lead, won, _)) in self.play_all(&jobs).into_iter().enumerate() {
                let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
                score += 0.5 + 0.5 * sign * f64::from(won);
                leads.push(sign * f64::from(lead));
            }
            let m = leads.len().max(1) as f64;
            let mean = leads.iter().sum::<f64>() / m;
            let spread = leads.iter().map(|l| (l - mean).powi(2)).sum::<f64>().sqrt() / m;
            println!(
                "duel on {} {}v{}: {} matches, A {:.1}% +-{:.1}, lead {mean:+.1} +-{spread:.1}",
                field.name,
                field.side,
                field.side,
                leads.len(),
                100.0 * score / m,
                50.0 / m.sqrt()
            );
        }
    }
}

fn read(path: &str) -> Option<DecisionWeights> {
    match path {
        "none" => None,
        "game" => Some(DecisionWeights::default()),
        "untaught" => Some(DecisionWeights::untaught()),
        _ => {
            let text = std::fs::read_to_string(path).expect("a file of weights");
            Some(DecisionWeights(
                text.split_whitespace()
                    .map(|w| w.parse().expect("a weight"))
                    .collect(),
            ))
        }
    }
}

fn write(path: &str, w: &DecisionWeights) {
    let text: Vec<String> = w.0.iter().map(ToString::to_string).collect();
    std::fs::write(path, text.join(" ")).expect("the weights are written");
}

fn main() {
    let args: BTreeMap<String, String> = std::env::args()
        .skip(1)
        .filter_map(|a| {
            a.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect();
    let get = |key: &str, or: &str| args.get(key).cloned().unwrap_or_else(|| or.to_string());
    let number = |key: &str, or: f32| get(key, &or.to_string()).parse::<f32>().expect("a number");
    let mode = get("mode", "duel");
    if mode == "print" {
        let w = read(&get("a", "game")).expect("weights");
        for row in w.0.chunks(12) {
            let row: Vec<String> = row.iter().map(ToString::to_string).collect();
            println!("    {},", row.join(", "));
        }
        return;
    }
    let game = poz2_vfs::discover_coh2_install(None).expect("the installed game");
    let vfs = Vfs::mount(&game, "english").expect("its archives");
    let stats = ArmyStatsDb::load_from_vfs(&vfs);
    let fields = get(
        "fields",
        "(2-4)_langres/langres:1:9600,2p_crossing_in_the_woods:1:9600",
    )
    .split(',')
    .map(|f| {
        let mut part = f.split(':');
        let name = part.next().expect("a map").to_string();
        let mut count = |or: u64| part.next().map_or(or, |n| n.parse().expect("a number"));
        Field {
            map: ScenarioMap::load_from_vfs(&vfs, &name).expect("the map"),
            side: count(1) as usize,
            ticks: count(9600),
            name,
        }
    })
    .collect();
    let bench = Bench {
        vfs,
        stats,
        fields,
        level: number("level", 18.0) as u8,
    };
    let matches = number("matches", 240.0) as usize;
    let seed = number("seed", 5000.0) as u64;
    if mode == "duel" {
        let (a, b) = (read(&get("a", "game")), read(&get("b", "none")));
        bench.duel(a.as_ref(), b.as_ref(), matches, seed);
        return;
    }
    let mut weights = read(&get("a", "untaught")).expect("weights to begin with");
    // `only=sector unit 4,leaning 5 bias` moves those alone: fewer of them, and further each.
    let only = get("only", "");
    let mut open = DecisionWeights::open_weights();
    open.retain(|(_, name)| only.is_empty() || only.split(',').any(|o| o == name));
    assert!(!open.is_empty(), "no weight is called {only}");
    let (sigma, step) = (number("sigma", 0.25), number("step", 0.5));
    let out = get("out", "weights");
    std::fs::create_dir_all(&out).expect("the folder");
    // One round says little about any one weight; the rounds before it say something too.
    let keep = number("keep", 0.7);
    let mut pooled = vec![0.0f32; open.len()];
    let mut rounds = 0.0f32;
    for round in 1..=number("rounds", 4.0) as u64 {
        let mut dice = Dice(seed.wrapping_mul(7919) + round);
        let mut moves: Vec<[Vec<f32>; 2]> = Vec::new();
        let jobs: Vec<Job> = (0..matches)
            .map(|k| {
                let mut side = || {
                    let e: Vec<f32> = open.iter().map(|_| dice.normal()).collect();
                    let mut w = weights.clone();
                    for ((at, _), e) in open.iter().zip(&e) {
                        let moved = f32::from(w.0[*at]) + e * sigma * ONE as f32;
                        w.0[*at] = moved.round().clamp(-8192.0, 8192.0) as i16;
                    }
                    (e, Some(Arc::new(w)))
                };
                let (a, b) = (side(), side());
                moves.push([a.0, b.0]);
                Job {
                    field: k % bench.fields.len(),
                    pair: k / bench.fields.len() % 6,
                    seed: seed * 1000 * round + k as u64,
                    brains: [a.1, b.1],
                }
            })
            .collect();
        let worth: Vec<f32> = (bench.play_all(&jobs).iter())
            .map(|&(lead, won, played)| fitness(lead, won, played))
            .collect();
        // Armies and maps are not even: only the difference to their mean counts.
        let mut mean: BTreeMap<(usize, usize), (f32, f32)> = BTreeMap::new();
        for (job, y) in jobs.iter().zip(&worth) {
            let m = mean.entry((job.field, job.pair)).or_default();
            *m = (m.0 + y, m.1 + 1.0);
        }
        let rest: Vec<f32> = (jobs.iter().zip(&worth))
            .map(|(job, y)| y - mean[&(job.field, job.pair)].0 / mean[&(job.field, job.pair)].1)
            .collect();
        let spread = (rest.iter().map(|y| y * y).sum::<f32>() / rest.len() as f32).sqrt();
        // Tickets a step of `sigma` on one side is worth, and how sure that is.
        let n = matches as f32;
        let error = spread / (2.0 * n).sqrt();
        let slope: Vec<f32> = (0..open.len())
            .map(|j| {
                (moves.iter().zip(&rest))
                    .map(|(m, y)| (m[0][j] - m[1][j]) * y)
                    .sum::<f32>()
                    / (2.0 * n)
            })
            .collect();
        let between = slope.iter().map(|s| s * s).sum::<f32>() / slope.len() as f32;
        let signal = (between - error * error).max(0.05 * error * error);
        let trust = signal / (signal + error * error);
        rounds = rounds * keep + 1.0;
        for (p, s) in pooled.iter_mut().zip(&slope) {
            *p = *p * keep + s;
        }
        let size = pooled.iter().map(|s| s * s).sum::<f32>().sqrt().max(1e-6);
        for ((at, _), s) in open.iter().zip(&pooled) {
            let go = s / size * step * sigma * (open.len() as f32).sqrt();
            weights.0[*at] = (f32::from(weights.0[*at]) + go * ONE as f32)
                .round()
                .clamp(-8192.0, 8192.0) as i16;
        }
        let mut best: Vec<(f32, &str)> = pooled
            .iter()
            .map(|p| p / rounds)
            .collect::<Vec<_>>()
            .iter()
            .zip(&open)
            .map(|(s, o)| (*s, o.1.as_str()))
            .collect();
        best.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
        println!(
            "round {round}: spread {spread:.0}, error {error:.1} tickets, slopes {:.1}, trust {trust:.2}; {:?}",
            between.sqrt(),
            &best[..best.len().min(8)]
        );
        write(&format!("{out}/round{round}.txt"), &weights);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #140: of two wins the quicker one is worth more, and the slowest win more than any
    /// defeat with the same tickets.
    #[test]
    fn a_quick_win_is_worth_more_and_never_a_loss() {
        let (quick, slow) = (fitness(100.0, 1, 0.3), fitness(100.0, 1, 1.0));
        assert!(quick > slow);
        assert_eq!(slow, 100.0 + WIN, "a win on tickets at the end, as it was");
        assert_eq!(fitness(-100.0, -1, 0.3), -quick, "the same for both teams");
        assert!(slow > fitness(100.0, -1, 0.0) && SPEED < WIN);
        assert_eq!(fitness(10.0, 0, 0.5), 10.0, "a draw has no speed");
    }
}
