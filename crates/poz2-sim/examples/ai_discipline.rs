//! Plays whole matches between two sets of AI rules, each pairing twice with the seats
//! changed, and prints how the armies stand in the field
//! ([`poz2_sim::match_play::field_discipline`]) and who wins. What a rule is worth in points,
//! `poz2 ai-rubric` says.
//!
//! ```text
//! cargo run --release -p poz2-sim --example ai_discipline -- \
//!     a=default b=default,-gun-screen level=10 maps=2p_crossing_in_the_woods side=1 seeds=2
//! ```
//!
//! `army=soviet` plays only pairings with that army, `commander=7546` gives that army's
//! commander to both sides' AIs, `mix=1` lists what was fielded and `verbose=1` every match.
//! It needs the installed game.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use poz2_map::ScenarioMap;
use poz2_sim::ai_ladder::{RULES, RuleSet};
use poz2_sim::match_play::field_discipline::{Discipline, DisciplineProbe};
use poz2_sim::match_play::match_metrics::ai_with_terrain;
use poz2_sim::{
    ArmyStatsDb, Faction, MatchSetup, PlayerController, RetailCommander, SimWorld,
    TacticalAiController,
};
use poz2_vfs::Vfs;

const ALLIES: [Faction; 3] = [Faction::Soviet, Faction::UsForces, Faction::British];
const AXIS: [Faction; 2] = [Faction::Wehrmacht, Faction::Okw];

/// The first rule of the honing round this bench was written for: `before` leaves it and all
/// after it out.
const HONED_FROM: &str = "refill-in-turn";

/// A set of rules from words like `default,-gun-screen`, `before,+wire-cut` or `none`.
fn rules(spec: &str, level: u8) -> RuleSet {
    let mut set = RuleSet::for_level(level);
    for word in spec.split(',').map(str::trim) {
        let find = |key: &str| RuleSet::find(key).unwrap_or_else(|| panic!("no rule {key}"));
        if word == "none" {
            set = RuleSet::default();
        } else if word == "before" {
            let first = RULES
                .iter()
                .position(|r| r.key == HONED_FROM)
                .expect("the rule");
            set = (RULES[first..].iter()).fold(set, |s, r| s.without(r.rule));
        } else if let Some(key) = word.strip_prefix('+') {
            set = set.with(find(key));
        } else if let Some(key) = word.strip_prefix('-') {
            set = set.without(find(key));
        }
    }
    set
}

struct Job {
    map: usize,
    armies: (Faction, Faction),
    seed: u64,
    a_team: usize,
}

struct Played {
    line: String,
    /// Side A won, lost or neither.
    result: i32,
    lead: i32,
    sides: [Discipline; 2],
    acted: [Vec<u32>; 2],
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
    let number = |key: &str, or: u64| get(key, &or.to_string()).parse::<u64>().expect("a number");
    let level = number("level", 10) as u8;
    let level_b = number("level_b", u64::from(level)) as u8;
    let side = number("side", 1).max(1) as usize;
    let ticks = number("ticks", 9600);
    let specs = [get("a", "default"), get("b", "default")];
    let sets = [rules(&specs[0], level), rules(&specs[1], level_b)];
    let only = args
        .get("army")
        .map(|a| Faction::from_code(a).expect("an army"));
    let names: Vec<String> = get("maps", "(2-4)_langres/langres")
        .split(',')
        .map(str::to_string)
        .collect();

    let game = poz2_vfs::discover_coh2_install(None).expect("the installed game");
    let vfs = Vfs::mount(&game, "english").expect("its archives");
    let stats = ArmyStatsDb::load_from_vfs(&vfs);
    let commander = args
        .get("commander")
        .map(|c| c.parse::<u32>().expect("a server id"));
    let maps: Vec<ScenarioMap> = names
        .iter()
        .map(|q| ScenarioMap::load_from_vfs(&vfs, q).expect("the map"))
        .collect();
    let mut jobs = Vec::new();
    for map in 0..maps.len() {
        for sd in 0..number("seeds", 1).max(1) {
            for (i, a) in ALLIES.into_iter().enumerate() {
                for (k, b) in AXIS.into_iter().enumerate() {
                    if only.is_some_and(|f| f != a && f != b) {
                        continue;
                    }
                    let seed = number("seed", 42) + sd * 1000 + (i * 2 + k) as u64;
                    jobs.extend((0..2).map(|a_team| Job {
                        map,
                        armies: (a, b),
                        seed,
                        a_team,
                    }));
                }
            }
        }
    }
    let next = AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().min(12));
    let mut played: Vec<(usize, Played)> = std::thread::scope(|s| {
        let hands: Vec<_> = (0..workers.min(jobs.len()))
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        let Some(job) = jobs.get(k) else { break out };
                        let name = &names[job.map];
                        out.push((
                            k,
                            play(
                                &vfs,
                                &maps[job.map],
                                name,
                                &stats,
                                job,
                                &sets,
                                [level, level_b],
                                side,
                                ticks,
                                commander,
                            ),
                        ));
                    }
                })
            })
            .collect();
        hands
            .into_iter()
            .flat_map(|h| h.join().expect("a match"))
            .collect()
    });
    played.sort_by_key(|p| p.0);

    println!(
        "{} matches, {side}v{side}, level {level} v {level_b}, on {}\nA = {}\nB = {}",
        played.len(),
        names.join(", "),
        specs[0],
        specs[1]
    );
    let mut sums = [Discipline::default(), Discipline::default()];
    let mut acted = [vec![0u32; RULES.len()], vec![0u32; RULES.len()]];
    let (mut won, mut drawn, mut lost, mut lead) = (0, 0, 0, 0i64);
    for (_, p) in &played {
        if args.contains_key("verbose") {
            println!("{}", p.line);
        }
        match p.result {
            1 => won += 1,
            0 => drawn += 1,
            _ => lost += 1,
        }
        lead += i64::from(p.lead);
        for i in 0..2 {
            sums[i].add(&p.sides[i]);
            for (n, m) in acted[i].iter_mut().zip(&p.acted[i]) {
                *n += m;
            }
        }
    }
    let n = played.len().max(1) as f64;
    let mean = lead as f64 / n;
    let spread = (played.iter())
        .map(|(_, p)| (f64::from(p.lead) - mean).powi(2))
        .sum::<f64>();
    println!(
        "A won {won}, drew {drawn}, lost {lost} ({:.1}% +-{:.1}); mean lead in tickets {mean:+.0} +-{:.0}",
        100.0 * (f64::from(won) + 0.5 * f64::from(drawn)) / n,
        50.0 / n.sqrt(),
        spread.sqrt() / n
    );
    println!("\n{:<44}{:>10}{:>10}", "a player and match", "A", "B");
    for ((name, a), (_, b)) in sums[0].rows().into_iter().zip(sums[1].rows()) {
        println!("{name:<44}{a:>10.2}{b:>10.2}");
    }
    if args.contains_key("mix") {
        println!(
            "\n{:<44}{:>10}{:>10}",
            "squads fielded, a player and match", "A", "B"
        );
        let keys: std::collections::BTreeSet<_> = sums
            .iter()
            .flat_map(|s| s.fielded.keys().cloned())
            .collect();
        for k in keys {
            let each = |s: &Discipline| {
                let seats = sums_of(&played, k.0).max(1);
                f64::from(s.fielded.get(&k).copied().unwrap_or(0)) / f64::from(seats)
            };
            println!(
                "{:<44}{:>10.2}{:>10.2}",
                format!("{} {}", k.0, k.1),
                each(&sums[0]),
                each(&sums[1])
            );
        }
    }
    println!("\nrules that differ in use, times a player and match");
    for (r, (a, b)) in RULES.iter().zip(acted[0].iter().zip(&acted[1])) {
        let each = |n: u32| f64::from(n) / f64::from(sums[0].seats.max(1));
        if (each(*a) - each(*b)).abs() >= 0.2 || sets[0].has(r.rule) != sets[1].has(r.rule) {
            println!("{:<44}{:>10.2}{:>10.2}", r.key, each(*a), each(*b));
        }
    }
}

/// Seats of one side that played `army`.
fn sums_of(played: &[(usize, Played)], army: &str) -> u32 {
    let mine = |d: &Discipline| d.fielded.keys().any(|k| k.0 == army);
    (played.iter())
        .map(|(_, p)| {
            p.sides
                .iter()
                .filter(|d| mine(d))
                .map(|d| d.seats)
                .sum::<u32>()
        })
        .sum::<u32>()
        / 2
}

#[allow(clippy::too_many_arguments)]
fn play(
    vfs: &Vfs,
    map: &ScenarioMap,
    name: &str,
    stats: &ArmyStatsDb,
    job: &Job,
    sets: &[RuleSet; 2],
    levels: [u8; 2],
    side: usize,
    ticks: u64,
    commander: Option<u32>,
) -> Played {
    let setup = MatchSetup {
        seed: job.seed,
        players: (0..side * 2)
            .map(|i| match i % 2 {
                0 => (0, job.armies.0),
                _ => (1, job.armies.1),
            })
            .collect(),
    };
    let mut world = SimWorld::from_map_with_setup(map.clone(), stats.clone(), &setup);
    world.enrich_world_buildings_from_vfs(vfs);
    world.bake_house_nav();
    let mut ais: Vec<TacticalAiController> = world
        .players
        .iter()
        .map(|p| {
            let i = usize::from(usize::from(p.team) != job.a_team);
            let mut ai =
                TacticalAiController::new_with_level(p.id, levels[i]).with_strategy_seed(job.seed);
            ai.m86.rules = sets[i];
            let brings = |id: &u32| {
                RetailCommander::by_server_id(*id).is_some_and(|c| c.faction == p.faction)
            };
            ai.m86.commander = commander.filter(brings);
            ai_with_terrain(ai, &world)
        })
        .collect();
    let mut probe = DisciplineProbe::new(&world);
    while world.tick < ticks && world.winner_team.is_none() {
        let mut orders = Vec::new();
        for (pid, ai) in ais.iter_mut().enumerate() {
            if ai.thinks_at(world.tick) {
                let obs = world.observe(pid as u8);
                orders.push((pid as u8, ai.decide(&obs)));
            }
        }
        for (pid, cmds) in &orders {
            for cmd in cmds {
                let bank = |w: &SimWorld| w.players[usize::from(*pid)].resources.munitions;
                let before = bank(&world);
                world.apply_commands(*pid, std::slice::from_ref(cmd));
                let paid = before - bank(&world);
                probe.note_order(&world, *pid, cmd, paid);
            }
        }
        world.step();
        probe.on_tick(&world);
    }
    let lead = world.team_vp[job.a_team] - world.team_vp[1 - job.a_team];
    let result = match world.winner_team {
        Some(t) if usize::from(t) == job.a_team => 1,
        Some(_) => -1,
        None if lead.abs() < 25 => 0,
        None => lead.signum(),
    };
    let crowds: Vec<String> = (world.players.iter().zip(&probe.players))
        .filter(|(_, d)| d.longest_crowd >= 20)
        .map(|(p, d)| {
            let (secs, end) = (d.longest_crowd, d.crowd_ended);
            format!(
                "P{} {:?} {secs} s until {end} s ({} in all)",
                p.id, p.faction, d.crowded_secs
            )
        })
        .collect();
    let mut sides = [Discipline::default(), Discipline::default()];
    let mut acted = [vec![0u32; RULES.len()], vec![0u32; RULES.len()]];
    for ((p, d), ai) in world.players.iter().zip(&probe.players).zip(&ais) {
        let i = usize::from(usize::from(p.team) != job.a_team);
        sides[i].add(d);
        for (n, m) in acted[i].iter_mut().zip(&ai.m86.acted) {
            *n += m;
        }
    }
    Played {
        line: format!(
            "{name} {:?} v {:?} seed {} A in seat {}: tickets {}/{} {:.1} min {:#018x} crowds {crowds:?}",
            job.armies.0,
            job.armies.1,
            job.seed,
            job.a_team,
            world.team_vp[0],
            world.team_vp[1],
            world.tick as f32 / 480.0,
            world.state_hash()
        ),
        result,
        lead,
        sides,
        acted,
    }
}
