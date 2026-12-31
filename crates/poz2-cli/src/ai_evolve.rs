//! `poz2 ai-evolve`: teaches the decision model ([`poz2_sim::ai_decision_model`]) by self-play.
//!
//! Every generation draws a number of random directions in the space of the open weights. For
//! each, one AI plays with the champion's weights moved that way and the other with them moved
//! the opposite way, twice, with the seats changed, so that army, seat and map cancel out. How
//! much better the first one did by the rubric ([`crate::ai_rubric`]) says how much that
//! direction is worth. All weights then take one step along the sum, which remembers the
//! generations before.
//!
//! The fields are played side by side: one against one for the most part, two against two and
//! four against four so that team games do not pay for it. The matches of a generation use
//! seeds of their own; what the result is worth is measured afterwards with `poz2 ai-rubric`
//! on maps and seeds no generation has seen.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use poz2_map::ScenarioMap;
use poz2_sim::ArmyStatsDb;
use poz2_sim::ai_decision_model::{DecisionWeights, ONE};
use poz2_vfs::Vfs;

use crate::ai_bench::{in_parallel, workers};
use crate::ai_rubric::{Job, Player, RETAIL_PAIRS, RubricOpts, play, read_weights};

/// Points of the rubric for a win at the first tick over one at the last: a quick finish counts,
/// and never as much as the win itself.
const SPEED: f64 = 10.0;

#[derive(Debug, Clone)]
pub struct EvolveOpts {
    /// `map:players a side:ticks:directions a generation[:weight]`.
    pub fields: Vec<String>,
    pub generations: u64,
    pub from: String,
    /// Only weights whose name holds one of these words (none: all).
    pub only: Vec<String>,
    pub sigma: f32,
    pub step: f32,
    pub keep: f32,
    pub seed: u64,
    pub level: u8,
    /// What both play besides the model, as for the rubric.
    pub rules: String,
    pub out: PathBuf,
    pub jobs: usize,
}

struct Field {
    name: String,
    map: ScenarioMap,
    opts: RubricOpts,
    directions: usize,
    weight: f64,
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

/// `base` with the open weights moved by `by` (in whole weights).
fn moved(
    base: &DecisionWeights,
    open: &[(usize, String)],
    by: impl Fn(usize) -> f32,
) -> DecisionWeights {
    let mut w = base.clone();
    for (k, (at, _)) in open.iter().enumerate() {
        let x = f32::from(w.0[*at]) + by(k) * ONE as f32;
        w.0[*at] = x.round().clamp(-8192.0, 8192.0) as i16;
    }
    w
}

/// What a direction is worth: the rubric over fifty, and the win counted higher the sooner.
fn worth(score: f64, won: Option<bool>, decided: bool, played: f64) -> f64 {
    let sooner = SPEED * (1.0 - played.clamp(0.0, 1.0));
    score - 50.0
        + match won.filter(|_| decided) {
            Some(true) => sooner,
            Some(false) => -sooner,
            None => 0.0,
        }
}

fn field(vfs: &Vfs, text: &str, o: &EvolveOpts) -> Result<Field> {
    let part: Vec<&str> = text.split(':').collect();
    ensure!(
        (4..=5).contains(&part.len()),
        "{text}: map:side:ticks:directions[:weight]"
    );
    let player = Player::parse(&o.rules, o.level)?;
    Ok(Field {
        name: part[0].to_string(),
        map: ScenarioMap::load_from_vfs(vfs, part[0]).with_context(|| part[0].to_string())?,
        opts: RubricOpts {
            sides: [player.clone(), player],
            seed: o.seed,
            seeds: 1,
            ticks: part[2].parse()?,
            maps: vec![part[0].to_string()],
            side: part[1].parse::<usize>()?.clamp(1, 4),
            jobs: o.jobs,
            only: None,
            all_pairs: false,
            survey: false,
            growth: false,
            verbose: false,
            a_army: None,
            json: None,
        },
        directions: part[3].parse()?,
        weight: part.get(4).map_or(Ok(1.0), |w| w.parse())?,
    })
}

pub fn run(vfs: &Vfs, o: &EvolveOpts) -> Result<()> {
    let stats = ArmyStatsDb::load_from_vfs(vfs);
    let fields: Vec<Field> = o
        .fields
        .iter()
        .map(|f| field(vfs, f, o))
        .collect::<Result<_>>()?;
    let mut open = DecisionWeights::open_weights();
    open.retain(|(_, name)| o.only.is_empty() || o.only.iter().any(|w| name.contains(w.as_str())));
    ensure!(!open.is_empty(), "no weight is called {:?}", o.only);
    std::fs::create_dir_all(&o.out)?;
    let mut champion = read_weights(&o.from)?;
    println!(
        "{} open weights, {} fields, from {}",
        open.len(),
        fields.len(),
        o.from
    );
    let mut pooled = vec![0.0f64; open.len()];
    let mut trusted = 0.0f64;
    for generation in 1..=o.generations {
        let begin = Instant::now();
        let mut dice = Dice(o.seed.wrapping_mul(7919).wrapping_add(generation));
        // (field, direction, one job in either seat); the long matches go first.
        let mut plan: Vec<(usize, Vec<f32>, RubricOpts, [Job; 2])> = Vec::new();
        for (f, field) in fields.iter().enumerate() {
            for k in 0..field.directions {
                let eps: Vec<f32> = open.iter().map(|_| dice.normal()).collect();
                let mut opts = field.opts.clone();
                for (side, sign) in [(0, 1.0f32), (1, -1.0)] {
                    let w = moved(&champion, &open, |i| sign * o.sigma * eps[i]);
                    opts.sides[side].use_weights(Arc::new(w))?;
                }
                let n = generation * 1000 + k as u64;
                let armies = RETAIL_PAIRS[(k + generation as usize * 5 + f) % RETAIL_PAIRS.len()];
                let job = |a_team| Job {
                    map: 0,
                    armies,
                    seed: o.seed * 1_000_000 + n,
                    a_team,
                };
                plan.push((f, eps, opts, [job(0), job(1)]));
            }
        }
        plan.sort_by_key(|p| std::cmp::Reverse(fields[p.0].opts.side));
        let results = in_parallel(plan.len() * 2, workers(o.jobs), |i| {
            let (f, _, opts, jobs) = &plan[i / 2];
            let p = play(vfs, &fields[*f].map, &stats, &jobs[i % 2], opts);
            worth(p.score(), p.a_won(), p.decided, p.minutes / opts.minutes())
        });
        let mut slope = vec![0.0f64; open.len()];
        let (mut noise, mut total) = (0.0f64, 0.0f64);
        for (f, field) in fields.iter().enumerate() {
            let of: Vec<(&Vec<f32>, f64)> = (plan.iter().zip(results.chunks(2)))
                .filter(|(p, _)| p.0 == f)
                .map(|(p, r)| (&p.1, (r[0] + r[1]) / 2.0))
                .collect();
            if of.is_empty() {
                continue;
            }
            let n = of.len() as f64;
            for (j, s) in slope.iter_mut().enumerate() {
                *s += field.weight * of.iter().map(|(e, y)| f64::from(e[j]) * y).sum::<f64>() / n;
            }
            let spread = of.iter().map(|(_, y)| y * y).sum::<f64>() / n;
            noise += field.weight * field.weight * spread / n;
            total += field.weight;
        }
        slope.iter_mut().for_each(|s| *s /= total);
        // How far the slopes stand out from what chance alone would give.
        let chance = noise / (total * total);
        let seen = slope.iter().map(|s| s * s).sum::<f64>() / slope.len() as f64;
        for (p, s) in pooled.iter_mut().zip(&slope) {
            *p = *p * f64::from(o.keep) + s;
        }
        trusted = trusted * f64::from(o.keep) + 1.0;
        let size = pooled.iter().map(|s| s * s).sum::<f64>().sqrt().max(1e-9);
        let far = f64::from(o.step * o.sigma) * (open.len() as f64).sqrt() / size;
        champion = moved(&champion, &open, |k| (pooled[k] * far) as f32);
        let mut best: Vec<(f64, &str)> = pooled
            .iter()
            .zip(&open)
            .map(|(s, w)| (s / trusted, w.1.as_str()))
            .collect();
        best.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
        let best: Vec<String> = best
            .iter()
            .take(10)
            .map(|(s, n)| format!("{n} {s:+.2}"))
            .collect();
        println!(
            "generation {generation}: {} matches in {:.0} s, slope {:.2} (chance {:.2}); {}",
            results.len(),
            begin.elapsed().as_secs_f64(),
            seen.sqrt(),
            chance.sqrt(),
            best.join(", ")
        );
        let text: Vec<String> = champion.0.iter().map(ToString::to_string).collect();
        std::fs::write(o.out.join(format!("gen{generation}.txt")), text.join(" "))?;
    }
    for f in &fields {
        println!(
            "  {} {}v{}: {} directions a generation",
            f.name, f.opts.side, f.opts.side, f.directions
        );
    }
    println!("what the last champion says:");
    for (at, name) in &open {
        println!(
            "  {name:<24} {:>7.3}",
            f32::from(champion.0[*at]) / ONE as f32
        );
    }
    Ok(())
}

/// The weights of a file as the source of `ai_decision_weights.rs`.
pub fn print_source(path: &str) -> Result<()> {
    println!(
        "//! The weights of [`crate::ai_decision_model`], written by `poz2 ai-evolve --print`.\n"
    );
    println!("use crate::ai_decision_model as model;\n");
    println!("#[rustfmt::skip]\npub(crate) static WEIGHTS: [i16; model::WEIGHTS] = [");
    for row in read_weights(path)?.0.chunks(14) {
        let row: Vec<String> = row.iter().map(ToString::to_string).collect();
        println!("    {},", row.join(", "));
    }
    println!("];");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #140: of two wins the quicker is worth more, a defeat mirrors it, and a match that ran
    /// out of time says nothing about speed.
    #[test]
    fn a_quick_win_is_worth_more() {
        let quick = worth(70.0, Some(true), true, 0.4);
        assert!(quick > worth(70.0, Some(true), true, 1.0));
        assert_eq!(quick, -worth(30.0, Some(false), true, 0.4));
        assert_eq!(worth(70.0, Some(true), false, 1.0), 20.0);
    }

    #[test]
    fn two_opposite_moves_meet_in_the_middle() {
        let open = DecisionWeights::open_weights();
        let base = DecisionWeights::untaught();
        let (a, b) = (
            moved(&base, &open, |_| 0.25),
            moved(&base, &open, |_| -0.25),
        );
        for (at, _) in &open {
            assert_eq!(a.0[*at] + b.0[*at], 2 * base.0[*at]);
        }
        assert_eq!(moved(&base, &open, |_| 0.0), base);
    }
}
