//! Milestone 85: `poz2 gameplay-bench` and `poz2 movement-bench`, the numbers behind
//! "the AI plays better" and "squads walk smoother".
//!
//! `gameplay-bench` plays every army against every army at one AI level (or two) on one or
//! more maps and seeds, and prints win records, the 5×5 matrix of victory-point leads and
//! the tables of [`poz2_sim::match_play::match_metrics`]. With `--level-b` every pairing is played with
//! either side on either level, and the figures are given per level.
//!
//! `movement-bench` marches squads over the four audit maps with nobody to fight, then
//! plays AI matches there, and prints the movement counts of both.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use anyhow::{Context, Result};
use poz2_map::ScenarioMap;
use poz2_sim::match_play::match_metrics::{
    ai_with_terrain, homecoming_audit, march_audit_with, raise_whole_base, trace_line, watch_lines,
    way_out_audit, BattleCounts, BattleProbe, FlowCase, FlowCounts, FlowProbe, HomecomingReport,
    MarchReport,
};
use poz2_sim::{
    ArmyStatsDb, Faction, MatchSetup, PlayerController, SIM_TICK_HZ, SimWorld, TacticalAiController,
};
use poz2_vfs::Vfs;

pub(crate) const ARMIES: [Faction; 5] = [
    Faction::Soviet,
    Faction::Wehrmacht,
    Faction::UsForces,
    Faction::Okw,
    Faction::British,
];

/// The maps of the movement audit: hedgerows, woods, a town front and open steppe.
pub const MOVEMENT_MAPS: [&str; 4] = [
    "(2-4)_langres/langres",
    "2p_crossing_in_the_woods",
    "4p_minsk_pocket_frontline",
    "8p_coh2_thesteppes_frontline",
];

/// A victory-point lead under this at the final whistle is a draw.
pub(crate) const DRAW_VP: i32 = 25;

#[derive(Debug, Clone)]
pub struct GameplayOpts {
    pub levels: [u8; 2],
    pub seed: u64,
    pub seeds: u64,
    pub ticks: u64,
    pub maps: Vec<String>,
    /// Players a side.
    pub side: usize,
    pub jobs: usize,
    pub only: Option<String>,
    pub blind: bool,
    pub cases: usize,
    pub verbose: bool,
    /// Print squad `id` and its orders from one tick to another.
    pub trace: Option<(u32, u64, u64)>,
    /// Print a player's points and squads every so many seconds.
    pub watch: Option<(u8, u64)>,
}

impl GameplayOpts {
    /// The two sides compared, tag and name, when they play at different levels.
    fn sides(&self) -> Option<[(String, String); 2]> {
        (self.levels[0] != self.levels[1])
            .then(|| self.levels.map(|l| (format!("L{l}"), format!("level {l}"))))
    }

    fn level(&self, first: bool) -> u8 {
        self.levels[usize::from(!first)]
    }
}

struct Job {
    map: usize,
    armies: (Faction, Faction),
    seed: u64,
    /// Whether team 0 and team 1 are the first of the two sides compared.
    first: [bool; 2],
}

struct Played {
    name: String,
    armies: (Faction, Faction),
    first: [bool; 2],
    vp: [i32; 2],
    ticks: u64,
    /// The team the match itself named as its winner before the time was up.
    won: Option<usize>,
    battle: Vec<(usize, Faction, BattleCounts)>,
    flow: FlowCounts,
    cases: Vec<FlowCase>,
    trace: Vec<String>,
    bounced: u32,
    hash: u64,
}

impl Played {
    /// `Some(team)` that won, `None` for a draw.
    fn winner(&self) -> Option<usize> {
        if self.won.is_some() {
            return self.won;
        }
        let d = self.vp[0] - self.vp[1];
        (d.abs() >= DRAW_VP).then_some(usize::from(d < 0))
    }
}

pub fn short(f: Faction) -> &'static str {
    match f {
        Faction::Soviet => "SOV",
        Faction::Wehrmacht => "OST",
        Faction::UsForces => "USF",
        Faction::Okw => "OKW",
        Faction::British => "UKF",
    }
}

/// The army of a short name ([`short`]) or a retail code.
pub fn army(name: &str) -> Option<Faction> {
    ARMIES
        .into_iter()
        .find(|&f| short(f).eq_ignore_ascii_case(name.trim()))
        .or_else(|| Faction::from_code(name))
}

/// Run `n` jobs on `workers` threads, results in job order.
pub(crate) fn in_parallel<T: Send>(
    n: usize,
    workers: usize,
    run: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, T)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..workers.clamp(1, n.max(1)))
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        if k >= n {
                            break out;
                        }
                        out.push((k, run(k)));
                    }
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("bench worker panicked"))
            .collect()
    });
    done.sort_by_key(|d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

pub(crate) fn workers(jobs: usize) -> usize {
    if jobs > 0 {
        jobs
    } else {
        // The hub's build queue gives a job 12 threads.
        std::thread::available_parallelism().map_or(4, |n| n.get().min(12))
    }
}

pub(crate) fn open(
    vfs: &Vfs,
    map: &ScenarioMap,
    stats: &ArmyStatsDb,
    setup: &MatchSetup,
) -> SimWorld {
    let mut world = SimWorld::from_map_with_setup(map.clone(), stats.clone(), setup);
    world.enrich_world_buildings_from_vfs(vfs);
    world.bake_house_nav();
    world
}

fn play(
    vfs: &Vfs,
    map: &ScenarioMap,
    stats: &ArmyStatsDb,
    job: &Job,
    map_name: &str,
    opts: &GameplayOpts,
) -> Played {
    let players: Vec<(u8, Faction)> = (0..opts.side.max(1) * 2)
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
    let mut ais: Vec<TacticalAiController> = world
        .players
        .iter()
        .map(|p| {
            let first = job.first[usize::from(p.team.min(1))];
            let ai = TacticalAiController::new_with_level(p.id, opts.level(first));
            if opts.blind {
                ai
            } else {
                ai_with_terrain(ai, &world)
            }
        })
        .collect();
    let mut battle = BattleProbe::new(&world);
    let mut flow = FlowProbe::keeping(opts.cases);
    let mut trace = Vec::new();
    let mut given: std::collections::BTreeMap<String, u32> = Default::default();
    for _ in 0..opts.ticks {
        if world.winner_team.is_some() {
            break;
        }
        let mut orders = Vec::new();
        for (pid, ai) in ais.iter_mut().enumerate() {
            if ai.thinks_at(world.tick) {
                let obs = world.observe(pid as u8);
                orders.push((pid as u8, ai.decide(&obs)));
            }
        }
        // One order at a time, which is how a batch runs anyway, to see what each cost.
        for (pid, cmds) in &orders {
            let bank = |w: &SimWorld| {
                let r = &w.players[usize::from(*pid)].resources;
                [r.manpower, r.munitions, r.fuel]
            };
            for cmd in cmds {
                let before = bank(&world);
                world.apply_commands(*pid, std::slice::from_ref(cmd));
                battle.note_order(*pid, cmd, before, bank(&world));
            }
        }
        if let Some((pid, secs)) = opts.watch {
            for (_, cmds) in orders.iter().filter(|(p, _)| *p == pid) {
                for c in cmds {
                    let name = format!("{c:?}");
                    let kind = name.split([' ', '(']).next().unwrap_or("").to_string();
                    *given.entry(kind).or_default() += 1;
                }
            }
            if world
                .tick
                .is_multiple_of(secs.max(1) * u64::from(SIM_TICK_HZ))
            {
                trace.extend(watch_lines(&world, pid));
                trace.push(format!("    orders since: {given:?}"));
                given.clear();
            }
        }
        world.step();
        battle.on_tick(&world);
        flow.on_tick(&world);
        if let Some((id, from, to)) = opts.trace
            && (from..=to).contains(&world.tick)
        {
            let given = orders.iter().flat_map(|(_, cmds)| cmds);
            trace.extend(
                given
                    .filter(|c| c.squad_id() == Some(id))
                    .map(|c| format!("      order {c:?}")),
            );
            trace.extend(trace_line(&world, id));
        }
    }
    Played {
        name: format!(
            "{map_name} {} v {} seed {}",
            short(job.armies.0),
            short(job.armies.1),
            job.seed
        ),
        armies: job.armies,
        first: job.first,
        vp: world.team_vp,
        ticks: world.tick,
        won: world.winner_team.map(usize::from),
        battle: world
            .players
            .iter()
            .zip(&battle.players)
            .map(|(p, c)| (usize::from(p.team.min(1)), p.faction, c.clone()))
            .collect(),
        flow: flow.counts,
        cases: flow.cases,
        trace,
        bounced: world.m71.bounced,
        hash: world.state_hash(),
    }
}

fn print_trace(lines: &[String], of: &str) {
    for line in lines {
        println!("  {of} {line}");
    }
}

fn print_cases(cases: &[FlowCase], of: &str) {
    for c in cases {
        println!(
            "  case {:<14} {of} t={:<5} sq{} man {} at ({:.1}, {:.1}): {}",
            c.what, c.tick, c.squad, c.man, c.at.0, c.at.1, c.detail
        );
    }
}

pub fn run_gameplay(vfs: &Vfs, opts: &GameplayOpts) -> Result<()> {
    let stats = ArmyStatsDb::load_from_vfs(vfs);
    let maps: Vec<ScenarioMap> = opts
        .maps
        .iter()
        .map(|q| ScenarioMap::load_from_vfs(vfs, q).with_context(|| q.clone()))
        .collect::<Result<_>>()?;
    let sides = opts.sides();
    let mut jobs = Vec::new();
    for (m, _) in maps.iter().enumerate() {
        for sd in 0..opts.seeds.max(1) {
            for (i, &a) in ARMIES.iter().enumerate() {
                for (k, &b) in ARMIES.iter().enumerate() {
                    let tag = format!("{}:{}", short(a), short(b)).to_lowercase();
                    if opts
                        .only
                        .as_deref()
                        .is_some_and(|q| !tag.contains(&q.to_lowercase()))
                    {
                        continue;
                    }
                    let seed = opts.seed + sd * 1000 + (i * 5 + k) as u64;
                    let seatings: &[[bool; 2]] = if sides.is_some() {
                        &[[true, false], [false, true]]
                    } else {
                        &[[true, true]]
                    };
                    for &first in seatings {
                        jobs.push(Job {
                            map: m,
                            armies: (a, b),
                            seed,
                            first,
                        });
                    }
                }
            }
        }
    }
    anyhow::ensure!(!jobs.is_empty(), "no matchup matches {:?}", opts.only);
    let start = Instant::now();
    println!(
        "Gameplay bench: {} match(es), {}v{} on {}, L{} v L{}, {} ticks ({:.0} min), seed {} +{}{}",
        jobs.len(),
        opts.side,
        opts.side,
        opts.maps.join(", "),
        opts.levels[0],
        opts.levels[1],
        opts.ticks,
        opts.ticks as f32 / (SIM_TICK_HZ as f32 * 60.0),
        opts.seed,
        opts.seeds,
        if opts.blind {
            ", AIs without map cover"
        } else {
            ""
        },
    );
    let played = in_parallel(jobs.len(), workers(opts.jobs), |k| {
        let j = &jobs[k];
        play(vfs, &maps[j.map], &stats, j, &opts.maps[j.map], opts)
    });

    if opts.verbose {
        for p in &played {
            println!(
                "{:<52} VP {:>4}/{:<4} {:>5.1} min {} bounced {} {:#018x}",
                p.name,
                p.vp[0],
                p.vp[1],
                p.ticks as f32 / (SIM_TICK_HZ as f32 * 60.0),
                if p.won.is_some() {
                    "decided"
                } else {
                    "time   "
                },
                p.bounced,
                p.hash
            );
        }
    }

    // Win record and VP lead per army, mirrors left out.
    let mut record: Vec<[u32; 3]> = vec![[0; 3]; 5];
    let mut lead: Vec<(i64, u32)> = vec![(0, 0); 5];
    let mut matrix = vec![vec![(0i64, 0u32); 5]; 5];
    let idx = |f: Faction| ARMIES.iter().position(|&a| a == f).unwrap_or(0);
    for p in &played {
        let (a, b) = (idx(p.armies.0), idx(p.armies.1));
        let d = i64::from(p.vp[0] - p.vp[1]);
        matrix[a][b].0 += d;
        matrix[a][b].1 += 1;
        if a == b {
            continue;
        }
        matrix[b][a].0 -= d;
        matrix[b][a].1 += 1;
        lead[a] = (lead[a].0 + d, lead[a].1 + 1);
        lead[b] = (lead[b].0 - d, lead[b].1 + 1);
        match p.winner() {
            Some(0) => {
                record[a][0] += 1;
                record[b][2] += 1;
            }
            Some(_) => {
                record[b][0] += 1;
                record[a][2] += 1;
            }
            None => {
                record[a][1] += 1;
                record[b][1] += 1;
            }
        }
    }
    println!("\narmy   won-drawn-lost   win%  mean VP lead   (mirror matches left out)");
    for (i, f) in ARMIES.iter().enumerate() {
        let [w, d, l] = record[i];
        let n = (w + d + l).max(1);
        println!(
            "{:<6} {:>14} {:>6.1} {:>+13.0}",
            short(*f),
            format!("{w}-{d}-{l}"),
            100.0 * (w as f32 + 0.5 * d as f32) / n as f32,
            lead[i].0 as f32 / lead[i].1.max(1) as f32
        );
    }
    println!("\nmean VP lead of the row over the column");
    print!("{:<6}", "");
    for f in ARMIES {
        print!("{:>7}", short(f));
    }
    println!();
    for (i, f) in ARMIES.iter().enumerate() {
        print!("{:<6}", short(*f));
        for cell in &matrix[i] {
            if cell.1 == 0 {
                print!("{:>7}", "-");
            } else {
                print!("{:>+7.0}", cell.0 as f32 / cell.1 as f32);
            }
        }
        println!();
    }

    // Quality tables per army (and per side, when two are compared).
    let mut total = BattleCounts::default();
    println!("\n{}", BattleCounts::header());
    let sum_of = |f: Faction, first: Option<bool>| {
        let mut sum = BattleCounts::default();
        for p in &played {
            for (team, g, c) in &p.battle {
                if *g == f && first.is_none_or(|r| p.first[*team] == r) {
                    sum.add(c);
                }
            }
        }
        sum
    };
    let rows: Vec<(String, BattleCounts)> = if let Some([one, two]) = &sides {
        let mut rows = Vec::new();
        for (on, (tag, _)) in [(true, one), (false, two)] {
            let mut all = BattleCounts::default();
            for f in ARMIES {
                let c = sum_of(f, Some(on));
                all.add(&c);
                rows.push((format!("{} {tag}", short(f)), c));
            }
            rows.push((format!("ALL {tag}"), all));
        }
        rows
    } else {
        ARMIES
            .iter()
            .map(|&f| (short(f).to_string(), sum_of(f, None)))
            .collect()
    };
    for (name, c) in rows.iter().filter(|(_, c)| c.seats > 0) {
        println!("{}", c.line(name));
        if sides.is_none() {
            total.add(c);
        }
    }
    if sides.is_none() {
        println!("{}", total.line("ALL"));
    }
    println!("\n{}", BattleCounts::tech_header());
    for (name, c) in rows.iter().filter(|(_, c)| c.seats > 0) {
        println!("{}", c.tech_line(name));
    }
    for (kind, what) in ["infantry", "guns", "vehicles"].iter().enumerate() {
        println!("\n{}  {what}", BattleCounts::doing_header());
        for (name, c) in rows.iter().filter(|(_, c)| c.seats > 0) {
            println!("{}", c.doing_line(name, kind));
        }
        if sides.is_none() {
            println!("{}", total.doing_line("ALL", kind));
        }
    }
    println!("\n{}", BattleCounts::economy_header());
    for (name, c) in rows.iter().filter(|(_, c)| c.seats > 0) {
        println!("{}", c.economy_line(name));
    }

    if let Some([(_, one), (_, two)]) = &sides {
        let (mut won, mut drawn, mut lost, mut sum) = (0, 0, 0, 0i64);
        let mut by_army = vec![(0u32, 0u32, 0u32, 0i64); 5];
        for p in &played {
            let team = usize::from(!p.first[0]);
            let d = i64::from(p.vp[team] - p.vp[1 - team]);
            sum += d;
            let army = idx(if team == 0 { p.armies.0 } else { p.armies.1 });
            by_army[army].3 += d;
            match p.winner() {
                None => {
                    drawn += 1;
                    by_army[army].1 += 1;
                }
                Some(t) if t == team => {
                    won += 1;
                    by_army[army].0 += 1;
                }
                Some(_) => {
                    lost += 1;
                    by_army[army].2 += 1;
                }
            }
        }
        let n = played.len().max(1);
        println!(
            "\nhead to head: {one} {won}-{drawn}-{lost} against {two} ({:.1}% of the points), mean VP lead {:+.0}",
            100.0 * (f64::from(won) + 0.5 * f64::from(drawn)) / n as f64,
            sum as f64 / n as f64
        );
        for (f, (w, d, l, s)) in ARMIES.iter().zip(&by_army) {
            println!(
                "  {} with {one} {w}-{d}-{l}, mean VP lead {:+.0}",
                short(*f),
                *s as f64 / f64::from((w + d + l).max(1))
            );
        }
    }

    let mut flow = FlowCounts::default();
    let mut bounced = 0;
    for p in &played {
        flow.add(&p.flow);
        bounced += p.bounced;
        print_cases(&p.cases, &p.name);
        print_trace(&p.trace, &p.name);
    }
    println!("\n{}", FlowCounts::header());
    println!("{}", flow.line("all matches"));
    println!(
        "stall guard caught {bounced} squads; {:.1}s",
        start.elapsed().as_secs_f64()
    );
    Ok(())
}

#[derive(Debug, Clone)]
pub struct MovementOpts {
    pub ticks: u64,
    pub seed: u64,
    pub level: u8,
    pub maps: Vec<String>,
    pub jobs: usize,
    pub cases: usize,
    pub march_only: bool,
    /// Print squad `id` of every march from one tick to another.
    pub trace: Option<(u32, u64, u64)>,
}

pub fn run_movement(vfs: &Vfs, opts: &MovementOpts) -> Result<()> {
    let stats = ArmyStatsDb::load_from_vfs(vfs);
    let names: Vec<String> = if opts.maps.is_empty() {
        MOVEMENT_MAPS.iter().map(ToString::to_string).collect()
    } else {
        opts.maps.clone()
    };
    let maps: Vec<ScenarioMap> = names
        .iter()
        .map(|q| ScenarioMap::load_from_vfs(vfs, q).with_context(|| q.clone()))
        .collect::<Result<_>>()?;
    println!(
        "Movement bench: {} map(s), {} ticks each, seed {}",
        maps.len(),
        opts.ticks,
        opts.seed
    );
    // Marches: each map with a six-man and a five-man army.
    let marches: Vec<(usize, Faction)> = (0..maps.len())
        .flat_map(|m| {
            [Faction::Soviet, Faction::UsForces, Faction::Wehrmacht]
                .into_iter()
                .map(move |f| (m, f))
        })
        .collect();
    let marched: Vec<MarchReport> = in_parallel(marches.len(), workers(opts.jobs), |k| {
        let (m, f) = marches[k];
        let foe = if matches!(f, Faction::Wehrmacht | Faction::Okw) {
            Faction::Soviet
        } else {
            Faction::Wehrmacht
        };
        let setup = MatchSetup {
            seed: opts.seed,
            players: vec![(0, f), (1, foe)],
        };
        let mut world = open(vfs, &maps[m], &stats, &setup);
        let mut lines = Vec::new();
        let mut report = march_audit_with(&mut world, opts.ticks, opts.cases, &mut |w| {
            if let Some((id, from, to)) = opts.trace
                && (from..=to).contains(&w.tick)
            {
                lines.extend(trace_line(w, id));
            }
        });
        report.trace = lines;
        report
    });
    println!("\nmarches, nobody to fight\n{}", FlowCounts::header());
    let mut all = FlowCounts::default();
    let (mut orders, mut arrived, mut bounced) = (0, 0, 0);
    for (m, name) in names.iter().enumerate() {
        let mut sum = FlowCounts::default();
        for (k, r) in marched
            .iter()
            .enumerate()
            .filter(|(k, _)| marches[*k].0 == m)
        {
            sum.add(&r.flow);
            orders += r.orders;
            arrived += r.arrived;
            bounced += r.bounced;
            print_cases(&r.cases, &format!("{name} {}", short(marches[k].1)));
            print_trace(&r.trace, short(marches[k].1));
        }
        all.add(&sum);
        println!("{}", sum.line(tail(name)));
    }
    println!("{}", all.line("ALL marches"));
    println!("orders {orders}, arrived {arrived}, stall guard {bounced}");
    if opts.march_only {
        return Ok(());
    }

    // The same maps as AI matches.
    let gopts = GameplayOpts {
        levels: [opts.level; 2],
        seed: opts.seed,
        seeds: 1,
        ticks: opts.ticks,
        maps: names.clone(),
        side: 1,
        jobs: opts.jobs,
        only: None,
        blind: false,
        cases: opts.cases,
        verbose: false,
        trace: opts.trace,
        watch: None,
    };
    let pairs = [
        (Faction::Soviet, Faction::Wehrmacht),
        (Faction::UsForces, Faction::Okw),
        (Faction::British, Faction::Okw),
    ];
    let jobs: Vec<Job> = (0..maps.len())
        .flat_map(|m| {
            pairs.into_iter().map(move |armies| Job {
                map: m,
                armies,
                seed: opts.seed,
                first: [true, true],
            })
        })
        .collect();
    let played = in_parallel(jobs.len(), workers(opts.jobs), |k| {
        let j = &jobs[k];
        play(vfs, &maps[j.map], &stats, j, &names[j.map], &gopts)
    });
    println!("\nAI matches, L{}\n{}", opts.level, FlowCounts::header());
    let mut all = FlowCounts::default();
    let mut bounced = 0;
    for (m, name) in names.iter().enumerate() {
        let mut sum = FlowCounts::default();
        for (k, p) in played.iter().enumerate().filter(|(k, _)| jobs[*k].map == m) {
            sum.add(&p.flow);
            bounced += p.bounced;
            print_cases(&played[k].cases, &p.name);
            print_trace(&p.trace, &p.name);
        }
        all.add(&sum);
        println!("{}", sum.line(tail(name)));
    }
    println!("{}", all.line("ALL matches"));
    println!("stall guard {bounced}");
    Ok(())
}

/// The last part of a map query.
/// `movement-bench --homecoming`: every start position of every ranked map (or of `maps`),
/// seated by `army`, sends squads home from all round its base. With `full_base` every
/// building of the army stands, and a squad of each kind has to come out of it as well.
pub fn run_homecoming(
    vfs: &Vfs,
    army: Faction,
    full_base: bool,
    opts: &MovementOpts,
) -> Result<()> {
    let stats = ArmyStatsDb::load_from_vfs(vfs);
    let pool: Vec<(String, String)> = crate::map_audit::ranked_pool(vfs)
        .into_iter()
        .filter(|(_, stem, _)| opts.maps.is_empty() || opts.maps.iter().any(|q| stem.contains(q)))
        .map(|(path, stem, _)| (path, stem))
        .collect();
    let reports = in_parallel(pool.len(), workers(opts.jobs), |i| {
        let map = ScenarioMap::load_from_vfs(vfs, &pool[i].0)?;
        let mut setup = crate::map_audit::full_setup(&map, opts.seed);
        for p in &mut setup.players {
            p.1 = army;
        }
        let mut world = open(vfs, &map, &stats, &setup);
        let mut sum = HomecomingReport::default();
        let mut outward = HomecomingReport::default();
        let mut posts = 0;
        if full_base {
            world.squads.clear();
            world.step();
            for id in 0..setup.players.len() {
                posts += raise_whole_base(&mut world, id as u8);
            }
            outward = way_out_audit(&mut world);
        }
        for id in 0..setup.players.len() {
            let r = homecoming_audit(&mut world, id as u8, if full_base { 3 } else { 1 });
            sum.tried += r.tried;
            sum.home += r.home;
            sum.late += r.late;
            sum.cases.extend(r.cases);
        }
        anyhow::Ok((setup.players.len(), sum, outward, posts))
    });
    let (mut starts, mut all) = (0, HomecomingReport::default());
    let (mut buildings, mut all_out) = (0, HomecomingReport::default());
    for ((_, stem), r) in pool.iter().zip(reports) {
        let (n, r, outward, posts) = r?;
        starts += n;
        buildings += posts;
        if outward.home < outward.tried || outward.late > 0 {
            println!(
                "{stem:<44} {} of {} out, {} late",
                outward.home, outward.tried, outward.late
            );
            for c in outward.cases.iter().take(opts.cases.max(4)) {
                println!("    {c}");
            }
        }
        all_out.tried += outward.tried;
        all_out.home += outward.home;
        all_out.late += outward.late;
        if r.home < r.tried || r.late > 0 {
            println!("{stem:<44} {} of {} home, {} late", r.home, r.tried, r.late);
            for c in r.cases.iter().take(opts.cases.max(4)) {
                println!("    {c}");
            }
        }
        all.tried += r.tried;
        all.home += r.home;
        all.late += r.late;
    }
    println!(
        "Homecoming ({}): {} maps, {starts} starts, {} of {} squads home, {} late",
        short(army),
        pool.len(),
        all.home,
        all.tried,
        all.late
    );
    if full_base {
        println!(
            "Way out ({}): {buildings} base buildings, {} of {} squads out, {} late",
            short(army),
            all_out.home,
            all_out.tried,
            all_out.late
        );
    }
    anyhow::ensure!(!pool.is_empty(), "no ranked map matches");
    let lost = (all.tried - all.home) + (all_out.tried - all_out.home);
    anyhow::ensure!(lost == 0, "{lost} squads never got there");
    Ok(())
}

fn tail(q: &str) -> &str {
    q.rsplit('/').next().unwrap_or(q)
}
