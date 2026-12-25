//! The tactical micro lab: its scenarios stand up, its runs repeat, its figures add up.
//!
//! These tests need no game files. The baseline over every scenario is separate:
//!
//! ```text
//! cargo test --release -p poz2-sim --test tactical_lab baseline_sweep -- --ignored --nocapture
//! ```
//!
//! It takes the game's own stats when Company of Heroes 2 is installed. Settings, all
//! optional: `TACTICAL_LAB_STATS=offline` for the built-in stats, `TACTICAL_LAB_SEEDS=8`,
//! `TACTICAL_LAB_ONLY=td_reserve` for the scenarios whose name contains that text,
//! `TACTICAL_LAB_REPEAT=0` to skip the second run that checks determinism,
//! `TACTICAL_LAB_THREADS=6` to leave some of the machine to others.

use std::path::PathBuf;
use std::time::Instant;

use poz2_sim::tactical_lab::{
    ArmoredMicroReport, LabReport, LabScenario, LabStage, LabUnit, ReplayCheckpoint, SUBJECT,
    arena, as_shipped, catalog, run, run_world, scenarios_named, stage_scenarios, sweep, table,
};
use poz2_sim::{ArmyStatsDb, Faction, SIM_TICK_HZ, SimCommand, SimWorld};

fn workers() -> usize {
    setting("TACTICAL_LAB_THREADS").map_or_else(
        || std::thread::available_parallelism().map_or(4, usize::from),
        |n| n.parse().expect("TACTICAL_LAB_THREADS is a number"),
    )
}

/// A preset cut to `secs`.
fn short(key: &str, variant: &str, secs: u32) -> LabScenario {
    let mut s = scenarios_named(key)
        .into_iter()
        .find(|s| s.variant == variant)
        .unwrap_or_else(|| panic!("no scenario {key}/{variant}"));
    s.secs = secs;
    s
}

#[test]
fn the_catalog_covers_every_stage_and_question() {
    for stage in [LabStage::Early, LabStage::Mid, LabStage::Late] {
        assert!(stage_scenarios(stage).len() >= 5, "{stage:?}");
    }
    for key in [
        "early_infantry_fight",
        "early_mg_garrison",
        "early_light_vehicle",
        "aec_vs_luchs",
        "first_medium_duel",
        "td_reserve_discipline",
        "wounded_tank_escape",
        "ukf_no_midgame_uc",
        "late_heavy_armor",
        "late_artillery_duel",
        "late_vp_push",
    ] {
        assert!(!scenarios_named(key).is_empty(), "{key}");
    }
    let all = catalog();
    let mut names: Vec<_> = all.iter().map(LabScenario::name).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), all.len(), "two scenarios share a name");
    assert!(all.iter().all(|s| (120..=300).contains(&s.secs)));
}

/// Every unit of every preset is on the field, on its own side of the map, at its health.
#[test]
fn every_scenario_stands_up() {
    let stats = ArmyStatsDb::defaults();
    for scenario in catalog() {
        let name = scenario.name();
        let world = scenario
            .open(&stats, 7)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            world.squads.len(),
            scenario.sides.iter().map(|s| s.units.len()).sum::<usize>(),
            "{name}"
        );
        assert_eq!(
            world.tick,
            scenario.stage.clock_secs() * u64::from(SIM_TICK_HZ)
        );
        for (pid, side) in (0u8..).zip(&scenario.sides) {
            assert_eq!(world.players[usize::from(pid)].resources, side.bank);
            let own: Vec<_> = world.squads.values().filter(|s| s.owner == pid).collect();
            for (sq, unit) in own.iter().zip(&side.units) {
                assert_eq!(sq.retail_squad, unit.sbps, "{name}");
                assert!(
                    (sq.hp_ratio() - unit.health).abs() < 0.02,
                    "{name}: {} at {}",
                    unit.sbps,
                    sq.hp_ratio()
                );
                let back = if pid == 0 { -sq.x } else { sq.x };
                assert!(
                    (back - unit.back).abs() < 9.0,
                    "{name}: {} stands {back} m back, wanted {}",
                    unit.sbps,
                    unit.back
                );
            }
        }
        for pid in 0..2u8 {
            let army = world.players[usize::from(pid)].faction;
            let built = world.buildings.iter().filter(|b| b.owner == pid).count();
            assert!(
                built >= 2,
                "{name}: the {army:?} base has {built} buildings"
            );
        }
    }
}

#[test]
fn a_run_repeats_exactly_and_a_seed_changes_it() {
    let stats = ArmyStatsDb::defaults();
    let scenario = [short("wounded_tank_escape", "t34_76", 45)];
    let once = sweep(&scenario, &stats, &[1, 2], 2, &as_shipped).unwrap();
    let again = sweep(&scenario, &stats, &[1, 2], 1, &as_shipped).unwrap();
    assert_eq!(once, again);
    assert_eq!((once[0].seed, once[1].seed), (1, 2));
    assert_ne!(
        once[0].micro.determinism_hash,
        once[1].micro.determinism_hash
    );
}

#[test]
fn the_figures_of_a_tank_fight_add_up() {
    let stats = ArmyStatsDb::defaults();
    let r = run(
        &short("td_reserve_discipline", "stug_v_t34_76", 90),
        &stats,
        3,
        &as_shipped,
    )
    .unwrap()
    .micro;
    assert_eq!(r.armor_survival_rate.whole, 1.0, "one StuG fielded");
    let life = r.mean_armor_lifespan_secs.value().unwrap();
    assert!((1.0..=90.0).contains(&life), "{life}");
    assert!(r.td_behind_infantry_ratio.whole > 0.0, "it met the enemy");
    assert!(r.anti_armor_target_share.whole >= r.anti_armor_share_in_reach.whole);
    assert!(
        r.value_trade.part > 0.0 && r.value_trade.whole > 0.0,
        "both sides bled"
    );
    for share in [
        r.armor_survival_rate,
        r.anti_armor_target_share,
        r.anti_armor_share_in_reach,
        r.td_behind_infantry_ratio,
        r.rear_exposure_rate,
        r.front_toward_threat,
        r.repair_cycle_completion,
        r.repair_disengaged,
        r.repair_mended,
        r.foot_survival,
        r.cover_share,
    ] {
        assert!(share.part >= 0.0 && share.part <= share.whole, "{share:?}");
    }
}

#[test]
fn a_tank_that_starts_damaged_opens_a_repair_cycle() {
    let stats = ArmyStatsDb::defaults();
    let r = run(
        &short("wounded_tank_escape", "panzer4", 5),
        &stats,
        1,
        &as_shipped,
    )
    .unwrap()
    .micro;
    assert_eq!(r.repair_cycle_completion.whole, 1.0);
    assert_eq!(r.repair_cycle_completion.part, 0.0, "not in five seconds");
}

#[test]
fn pooling_adds_what_was_counted() {
    let mut a = ArmoredMicroReport::default();
    let mut b = ArmoredMicroReport::default();
    assert_eq!(a.anti_armor_target_share.value(), None);
    (a.runs, b.runs) = (1, 1);
    a.anti_armor_target_share.part = 1.0;
    a.anti_armor_target_share.whole = 1.0;
    b.anti_armor_target_share.whole = 3.0;
    (b.midgame_uc_buys, b.determinism_hash) = (2, 9);
    a.pool(&b);
    assert_eq!(a.anti_armor_target_share.value(), Some(0.25));
    assert_eq!((a.runs, a.midgame_uc_buys), (2, 2));
}

/// Anybody can write a scenario: in code, or as JSON from outside.
#[test]
fn a_custom_scenario_runs_and_survives_json() {
    let stats = ArmyStatsDb::defaults();
    let mut custom = LabScenario::new(
        LabStage::Mid,
        "custom",
        "two_t34_v_panther",
        10,
        (
            Faction::Soviet,
            vec![
                LabUnit::new("t_34_76_squad_mp", 40.0, -10.0),
                LabUnit::new("t_34_76_squad_mp", 40.0, 10.0).vet(2),
            ],
        ),
        (
            Faction::Wehrmacht,
            vec![LabUnit::new("panther_squad_mp", 40.0, 0.0).hurt(0.5)],
        ),
    );
    custom.tickets = [300, 300];
    let json = serde_json::to_string(&custom).unwrap();
    let back: LabScenario = serde_json::from_str(&json).unwrap();
    assert_eq!(back, custom);
    let report = run(&back, &stats, 1, &as_shipped).unwrap();
    assert_eq!(report.micro.armor_survival_rate.whole, 2.0);

    custom.sides[0].units[0].sbps = "maus_squad_mp".into();
    assert!(custom.open(&stats, 1).is_err());
}

/// A saved match gives the same world the match had, and the lab plays on from there.
#[test]
fn a_replay_tick_becomes_a_starting_position() {
    let stats = ArmyStatsDb::defaults();
    let map = arena();
    let setup = poz2_sim::MatchSetup {
        seed: 11,
        players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
    };
    let mut live = SimWorld::from_map_with_setup(map.clone(), stats.clone(), &setup);
    live.bake_house_nav();
    let walker = *live
        .squads
        .iter()
        .find(|(_, s)| s.owner == 0)
        .map(|(id, _)| id)
        .expect("a match opens with an engineer squad");
    let order = SimCommand::Move {
        squad_id: walker,
        x: -40.0,
        z: 10.0,
        facing: None,
    };
    let checkpoint = 30 * u64::from(SIM_TICK_HZ);
    while live.tick < checkpoint {
        if live.tick == 16 {
            live.apply_commands(0, std::slice::from_ref(&order));
        }
        live.step();
    }
    let file = serde_json::json!({
        "version": 1,
        "name": "test",
        "is_autosave": false,
        "timestamp_unix": 0,
        "map_path": "tactical_lab",
        "map_name": "Tactical lab",
        "setup": { "seed": setup.seed, "players": setup.players },
        "local_player_id": 1,
        "total_ticks": 2 * checkpoint,
        "commands": [(16, 0, &order)],
    });
    let replay = ReplayCheckpoint::from_bytes(file.to_string().as_bytes()).unwrap();
    assert_eq!(replay.secs(), 60);
    let mut world = replay.world_at(checkpoint, map, stats, None);
    assert_eq!(world.state_hash(), live.state_hash());
    let report = run_world(&mut world, 5, SUBJECT, &as_shipped);
    assert_eq!(report.runs, 1);
    assert_eq!(world.tick, checkpoint + 5 * u64::from(SIM_TICK_HZ));

    let newer = file.to_string().replace("\"version\":1", "\"version\":2");
    assert!(ReplayCheckpoint::from_bytes(newer.as_bytes()).is_err());
}

// ---- by hand -----------------------------------------------------------------------------

fn setting(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn game_files() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

/// The game's own stats where it is installed.
fn sweep_stats() -> (ArmyStatsDb, &'static str) {
    if setting("TACTICAL_LAB_STATS").as_deref() != Some("offline")
        && let Some(vfs) = game_files()
    {
        return (ArmyStatsDb::load_from_vfs(&vfs), "game");
    }
    (ArmyStatsDb::defaults(), "offline")
}

/// The baseline of the shipped AI: every scenario, several seeds, each run twice.
#[test]
#[ignore = "a measurement, not a check; run with --release --ignored --nocapture"]
fn baseline_sweep() {
    let (stats, source) = sweep_stats();
    let seeds: Vec<u64> = (1..=setting("TACTICAL_LAB_SEEDS")
        .map_or(4, |n| n.parse().expect("TACTICAL_LAB_SEEDS is a number")))
        .collect();
    let only = setting("TACTICAL_LAB_ONLY").unwrap_or_default();
    let scenarios: Vec<LabScenario> = catalog()
        .into_iter()
        .filter(|s| s.name().contains(&only))
        .collect();
    let start = Instant::now();
    let reports: Vec<LabReport> =
        sweep(&scenarios, &stats, &seeds, workers(), &as_shipped).unwrap();
    let took = start.elapsed().as_secs_f32();
    let game: u32 = scenarios.iter().map(|s| s.secs).sum::<u32>() * seeds.len() as u32;
    println!(
        "tactical lab: poz2-sim {}, {source} stats, {} scenarios x {} seeds = {} runs, \
         {:.0} match minutes in {took:.1} s on {} threads",
        env!("CARGO_PKG_VERSION"),
        scenarios.len(),
        seeds.len(),
        reports.len(),
        game as f32 / 60.0,
        workers(),
    );
    println!("{}", table(&reports));
    if setting("TACTICAL_LAB_REPEAT").as_deref() != Some("0") {
        let again = sweep(&scenarios, &stats, &seeds, workers(), &as_shipped).unwrap();
        assert_eq!(reports, again, "two sweeps of one build differ");
        println!(
            "determinism: {} of {} runs repeated exactly",
            again.len(),
            reports.len()
        );
    }
}

/// Play on from a tick of a real saved match: `TACTICAL_LAB_REPLAY=<file>`, and
/// `TACTICAL_LAB_AT=<seconds>` (default: half-way).
#[test]
#[ignore = "needs a saved match and the installed game"]
fn replay_checkpoint() {
    let (Some(path), Some(vfs)) = (setting("TACTICAL_LAB_REPLAY"), game_files()) else {
        println!("skipped: set TACTICAL_LAB_REPLAY, with Company of Heroes 2 installed");
        return;
    };
    let path = PathBuf::from(path);
    let replay = ReplayCheckpoint::read(&path).unwrap();
    let at = setting("TACTICAL_LAB_AT").map_or(replay.secs() / 2, |s| {
        s.parse().expect("TACTICAL_LAB_AT is in seconds")
    });
    let map = poz2_map::ScenarioMap::load_from_vfs(&vfs, &replay.map_path).unwrap();
    let stats = ArmyStatsDb::load_from_vfs(&vfs);
    let start = Instant::now();
    let world = replay.world_at(at * u64::from(SIM_TICK_HZ), map, stats, Some(&vfs));
    println!(
        "{} ({:?}), {} squads at {} s, loaded in {:.1} s",
        replay.map_name,
        replay.players(),
        world.squads.len(),
        world.tick / u64::from(SIM_TICK_HZ),
        start.elapsed().as_secs_f32()
    );
    println!("{}", ArmoredMicroReport::header());
    for team in 0..2 {
        let report = run_world(&mut world.clone(), 180, team, &as_shipped);
        println!("{}", report.row(&format!("replay, team {team}")));
        assert_eq!(
            report,
            run_world(&mut world.clone(), 180, team, &as_shipped)
        );
    }
}
