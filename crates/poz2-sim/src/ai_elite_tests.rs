//! Milestone 59 tests: the rank 16 to 20 strategies and micro.
//!
//! Ranks 16 to 20 get a strategy (four per army, picked from a seed) and human-style micro
//! on top of rank 15. They get nothing a human does not have: the same resources, income,
//! popcap, unit stats and fog of war.
use poz2_map::portable_math::PortableMath;
use std::collections::BTreeSet;

use super::ai_elite::*;
use crate::ai::TechStep;
use crate::ai_team_lanes::LanePlan;
use crate::ai_objectives::{AiM85, Wishes};
use crate::ai_spending::Refill;
use crate::ai_tactics::*;
use crate::*;

const FACTIONS: [Faction; 5] = [
    Faction::Soviet,
    Faction::Wehrmacht,
    Faction::Okw,
    Faction::UsForces,
    Faction::British,
];

// ---- helpers ------------------------------------------------------------------------

fn world(f0: Faction, f1: Faction, seed: u64) -> SimWorld {
    SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed,
            players: vec![(0, f0), (1, f1)],
        },
    )
}

/// One decision round the way the bench, the soak harness and the renderer drive it.
fn drive(w: &mut SimWorld, ais: &mut [TacticalAiController]) -> Vec<(PlayerId, SimCommand)> {
    let mut all = Vec::new();
    for (pid, ai) in ais.iter_mut().enumerate() {
        if ai.thinks_at(w.tick) {
            let obs = w.observe(pid as PlayerId);
            all.push((pid as PlayerId, ai.decide(&obs)));
        }
    }
    let mut sent = Vec::new();
    for (pid, cmds) in all {
        sent.extend(cmds.iter().cloned().map(|c| (pid, c)));
        w.apply_commands(pid, &cmds);
    }
    sent
}

fn levelled(w: &SimWorld, levels: [u8; 2]) -> Vec<TacticalAiController> {
    w.players
        .iter()
        .map(|p| {
            TacticalAiController::new_with_level(p.id, levels[p.team as usize])
                .with_strategy_seed(w.seed)
        })
        .collect()
}

fn own(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedSquad {
    ObservedSquad {
        id,
        role,
        x,
        z,
        hp_ratio: 1.0,
        models: if role.is_vehicle() || role == SquadRole::Sniper {
            1
        } else {
            4
        },
        max_models: if role.is_vehicle() || role == SquadRole::Sniper {
            1
        } else {
            4
        },
        suppression: 0.0,
        retreating: false,
        cover: CoverLevel::Open,
        idle: true,
        order: OrderKind::None,
        in_combat: false,
        can_snare: false,
        garrisoned: false,
        ambulance: false,
    }
}

fn enemy(id: u32, role: SquadRole, x: f32, z: f32) -> ObservedEnemy {
    ObservedEnemy {
        squad_id: id,
        owner: 1,
        role,
        x,
        z,
        models: 4,
        ticks_since_seen: 0,
        garrisoned: false,
    }
}

/// A player-0 observation of the test map with no squads, enemies or points, late enough
/// that nothing is an opening move. The HQ is moved far from the origin, where the
/// scenarios play.
fn bare_obs(faction: Faction) -> PlayerObservation {
    let mut obs = world(faction, Faction::Wehrmacht, 59).observe(0);
    obs.own_squads.clear();
    obs.enemies.clear();
    obs.points.clear();
    obs.incoming_hazards.clear();
    obs.tick = 4000;
    obs.hq = (-110.0, 0.0);
    obs.map_half_extent = (160.0, 160.0);
    obs
}

fn elite(level: u8) -> TacticalAiController {
    TacticalAiController::new_with_level(0, level).with_strategy_seed(59)
}

fn orders_for(cmds: &[SimCommand], squad: u32) -> Vec<&SimCommand> {
    cmds.iter()
        .filter(|c| c.squad_id() == Some(squad))
        .collect()
}

fn retreats(cmds: &[SimCommand], squad: u32) -> bool {
    cmds.iter()
        .any(|c| matches!(c, SimCommand::Retreat { squad_id } if *squad_id == squad))
}

fn dist(ax: f32, az: f32, bx: f32, bz: f32) -> f32 {
    ((ax - bx).powi(2) + (az - bz).powi(2)).sqrt()
}

/// Where a move, attack-move or reverse order sends `squad`.
fn destination(cmds: &[SimCommand], squad: u32) -> Option<(f32, f32)> {
    cmds.iter().find_map(|c| match *c {
        SimCommand::Move { squad_id, x, z, .. }
        | SimCommand::AttackMove { squad_id, x, z }
        | SimCommand::ReverseMove { squad_id, x, z }
            if squad_id == squad =>
        {
            Some((x, z))
        }
        _ => None,
    })
}

// ---- 1. the strategy tables ---------------------------------------------------------

#[test]
fn every_army_has_four_distinct_named_strategies() {
    let mut keys = BTreeSet::new();
    for faction in FACTIONS {
        let list = strategies_for(faction);
        assert_eq!(list.len(), 4, "{faction:?}");
        let names: BTreeSet<&str> = list.iter().map(|s| s.name).collect();
        assert_eq!(names.len(), 4, "{faction:?} strategy names repeat");
        for s in list {
            assert_eq!(s.faction, faction, "{}", s.key);
            assert!(keys.insert(s.key), "key {} is used twice", s.key);
            assert!(s.opening.len() >= 8, "{} has a real opening", s.key);
            assert!(s.late.len() >= 6, "{} has a late army", s.key);
            assert!(!s.commander.is_empty(), "{} names its commander", s.key);
            // The four openings of an army differ inside their first six steps.
            for other in list.iter().filter(|o| o.key != s.key) {
                assert_ne!(
                    &s.opening[..6],
                    &other.opening[..6],
                    "{} opens like {}",
                    s.key,
                    other.key
                );
            }
        }
    }
    assert_eq!(keys.len(), 20);
}

#[test]
fn every_strategy_step_is_something_its_army_can_really_do() {
    for faction in FACTIONS {
        for s in strategies_for(faction) {
            let units = s
                .opening
                .iter()
                .filter_map(|step| match step {
                    Step::U(unit) => Some(*unit),
                    _ => None,
                })
                .chain(s.late.iter().map(|(unit, _)| *unit));
            for unit in units {
                match unit {
                    Unit::Retail(sbps) => {
                        let row = roster_unit(sbps)
                            .unwrap_or_else(|| panic!("{}: no roster unit {sbps}", s.key));
                        assert_eq!(
                            row.faction, faction,
                            "{}: {sbps} belongs to another army",
                            s.key
                        );
                        assert_eq!(unit.role(), row.role);
                        assert_eq!(unit.building(faction), row.building);
                    }
                    Unit::Variant(v) => assert_eq!(v.faction(), faction, "{}", s.key),
                    Unit::Role(_) => {}
                }
            }
            for step in s.opening {
                match *step {
                    Step::R(tech) => assert_eq!(tech.faction(), faction, "{}: {tech:?}", s.key),
                    Step::B(tech) => assert_eq!(tech.faction(), faction, "{}: {tech:?}", s.key),
                    Step::T(kind) => assert!(
                        matches!(
                            kind,
                            BuildingKind::Barracks
                                | BuildingKind::SupportDepot
                                | BuildingKind::MotorPool
                                | BuildingKind::TankDepot
                        ),
                        "{}: {kind:?} is no tier building",
                        s.key
                    ),
                    Step::U(_) => {}
                }
            }
            // An army that has to tech asks for at least one vehicle or support weapon.
            assert!(
                s.late.iter().any(|(unit, _)| unit.role().is_vehicle()),
                "{} never fields a vehicle",
                s.key
            );
        }
    }
}

#[test]
fn the_strategy_pick_is_a_pure_function_of_seed_player_and_army() {
    for faction in FACTIONS {
        for seed in [0u64, 1, 42, 77, u64::MAX] {
            for player in 0..4u8 {
                let a = pick_strategy(seed, player, faction);
                let b = pick_strategy(seed, player, faction);
                assert_eq!(a.key, b.key);
                assert_eq!(a.faction, faction);
            }
        }
    }
}

#[test]
fn seeds_spread_over_all_four_strategies_of_every_army() {
    for faction in FACTIONS {
        for player in 0..4u8 {
            let mut count = std::collections::BTreeMap::new();
            for seed in 0..200u64 {
                *count
                    .entry(pick_strategy(seed, player, faction).key)
                    .or_insert(0u32) += 1;
            }
            assert_eq!(count.len(), 4, "{faction:?} P{player} plays only {count:?}");
            for (key, n) in &count {
                assert!(
                    (25..=80).contains(n),
                    "{faction:?} P{player}: {key} came up {n} times in 200"
                );
            }
        }
    }
    // Two players of one army in one match are not forced onto the same strategy.
    let differ = (0..50u64).filter(|&s| {
        pick_strategy(s, 0, Faction::Soviet).key != pick_strategy(s, 2, Faction::Soviet).key
    });
    assert!(differ.count() >= 20);
}

/// The strategy the armies and the size of the game ask for (Milestone 86).
fn by_the_game(obs: &PlayerObservation, faction: Faction, seed: u64) -> &'static str {
    let s = crate::ai_meta::strategy(obs, faction, seed, true).expect("a strategy");
    s.key
}

#[test]
fn a_rank_sixteen_plus_ai_names_its_strategy_after_its_first_think() {
    for faction in FACTIONS {
        let w = world(faction, Faction::Wehrmacht, 5);
        let obs = w.observe(0);
        for level in 16..=20u8 {
            let mut ai = TacticalAiController::new_with_level(0, level).with_strategy_seed(w.seed);
            assert!(
                ai.strategy_name().is_none(),
                "no army known before the first think"
            );
            ai.decide(&obs);
            let s = ai.strategy().expect("a strategy");
            assert_eq!(s.faction, faction);
            assert_eq!(s.key, by_the_game(&obs, faction, w.seed));
            assert_eq!(ai.strategy_name(), Some(s.name));
        }
        // Different match seeds, different openings; one seed, one opening.
        let names: BTreeSet<&str> = (0..40u64)
            .map(|seed| {
                let mut ai = TacticalAiController::new_with_level(0, 20).with_strategy_seed(seed);
                ai.decide(&obs);
                ai.strategy_name().unwrap()
            })
            .collect();
        // (All four but for the Soviets, who leave one at home one against one.)
        let at_home = faction == Faction::Soviet;
        assert_eq!(
            names.len(),
            4 - usize::from(at_home),
            "{faction:?} showed only {names:?} over 40 seeds"
        );
    }
}

#[test]
fn without_a_host_seed_the_ai_opens_with_rifles_and_commits_after_the_first_shots() {
    for faction in FACTIONS {
        let w = world(faction, Faction::Soviet, 9);
        let mut obs = w.observe(0);
        obs.enemies.clear();
        let mut ai = TacticalAiController::new_with_level(0, 18);
        let cmds = ai.decide(&obs);
        // Nothing seen yet: no strategy, no commander locked in, rifle squads on order.
        assert!(
            ai.strategy().is_none(),
            "{faction:?} committed with nothing to go on"
        );
        assert!(!cmds.iter().any(|c| matches!(
            c,
            SimCommand::SelectRetailCommander { .. } | SimCommand::SelectCommander { .. }
        )));
        // (Or the first tier, where the ladder begins with it.)
        let (unit, tech) = purchases(&cmds);
        assert!(
            unit || tech,
            "{faction:?} has nothing to do before it commits: {cmds:?}"
        );
        assert!(
            cmds.iter().all(|c| match c {
                // (The MG42 is trained while the first building goes up.)
                SimCommand::Produce { role } => matches!(
                    role,
                    SquadRole::LineInfantry | SquadRole::Pioneer | SquadRole::MachineGun
                ),
                SimCommand::ProduceVariant { .. } | SimCommand::ProduceRetail { .. } => false,
                _ => true,
            }),
            "{faction:?} opens with {cmds:?}"
        );
        // An enemy in sight is not enough yet: nothing random has happened.
        obs.tick += 400;
        obs.enemies
            .push(enemy(900, SquadRole::LineInfantry, 3.0, 4.0));
        ai.decide(&obs);
        assert!(
            ai.strategy().is_none(),
            "{faction:?} committed the moment it saw an enemy"
        );
        // The first shots land. Still open for three seconds...
        obs.tick += 16;
        obs.own_squads[0].hp_ratio = 0.9;
        ai.decide(&obs);
        assert!(
            ai.strategy().is_none(),
            "{faction:?} committed on the first hit"
        );
        // ...then it commits, seeded by what this match has shown it.
        obs.tick += (PRELUDE_CONTACT_SECS * 8.0) as u64;
        obs.enemies[0].x = 6.5;
        ai.decide(&obs);
        let picked = ai
            .strategy()
            .unwrap_or_else(|| panic!("{faction:?} did not commit after contact"));
        assert_eq!(picked.key, by_the_game(&obs, faction, play_seed(&obs)));
        // It never changes its mind afterwards.
        obs.tick += 400;
        obs.enemies[0].x = -40.0;
        ai.decide(&obs);
        assert_eq!(ai.strategy().unwrap().key, picked.key);
    }
}

#[test]
fn the_contact_seed_reads_only_what_the_ai_sees_and_differs_between_matches() {
    let w = world(Faction::Okw, Faction::Soviet, 9);
    let mut obs = w.observe(0);
    obs.tick = 500;
    obs.enemies = vec![enemy(900, SquadRole::LineInfantry, 3.0, 4.0)];
    // Same picture, same seed (a replay commits the same way).
    assert_eq!(play_seed(&obs), play_seed(&obs.clone()));
    // The map fingerprint alone is public knowledge and ignores the match.
    let mut bare = obs.clone();
    bare.enemies.clear();
    bare.resources.manpower += 100.0;
    assert_eq!(observation_seed(&obs), observation_seed(&bare));
    // A different first contact gives a different seed: where the enemy stood, how hard a
    // squad was hit, when it happened.
    let mut seeds = BTreeSet::new();
    seeds.insert(play_seed(&obs));
    let mut moved = obs.clone();
    moved.enemies[0].x += 1.0;
    seeds.insert(play_seed(&moved));
    let mut hurt = obs.clone();
    hurt.own_squads[0].hp_ratio = 0.93;
    seeds.insert(play_seed(&hurt));
    let mut later = obs.clone();
    later.tick += 2;
    seeds.insert(play_seed(&later));
    assert_eq!(seeds.len(), 4);
    // Over many contact pictures every strategy of the army comes up.
    let mut keys = BTreeSet::new();
    for i in 0..64 {
        let mut o = obs.clone();
        o.enemies[0].z += i as f32;
        keys.insert(pick_strategy(play_seed(&o), 0, Faction::Okw).key);
    }
    assert_eq!(keys.len(), 4);
}

#[test]
fn without_contact_the_ai_commits_at_the_deadline_and_a_host_seed_commits_at_once() {
    let w = world(Faction::UsForces, Faction::Soviet, 9);
    let mut obs = w.observe(0);
    obs.enemies.clear();
    let mut ai = TacticalAiController::new_with_level(0, 20);
    obs.tick = (PRELUDE_MAX_SECS * 8.0) as u64 - 8;
    ai.decide(&obs);
    assert!(ai.strategy().is_none());
    obs.tick += 8;
    ai.decide(&obs);
    assert!(ai.strategy().is_some(), "no commitment at the deadline");
    // An enemy seen and no shot for twenty seconds also commits.
    let mut watcher = TacticalAiController::new_with_level(0, 20);
    let mut quiet = w.observe(0);
    quiet.enemies = vec![enemy(900, SquadRole::LineInfantry, 60.0, 60.0)];
    quiet.tick = 300;
    watcher.decide(&quiet);
    quiet.tick += (PRELUDE_SIGHTING_SECS * 8.0) as u64 - 8;
    watcher.decide(&quiet);
    assert!(watcher.strategy().is_none());
    quiet.tick += 8;
    watcher.decide(&quiet);
    assert!(
        watcher.strategy().is_some(),
        "no commitment twenty seconds after the first sighting"
    );
    // With a host seed there is no prelude: the first think names the strategy.
    let mut seeded = TacticalAiController::new_with_level(0, 20).with_strategy_seed(77);
    let mut first = w.observe(0);
    first.enemies.clear();
    seeded.decide(&first);
    assert_eq!(
        seeded.strategy().map(|s| s.key),
        Some(by_the_game(&first, Faction::UsForces, 77))
    );
}

#[test]
fn unseeded_matches_vary_their_strategies_and_replay_identically() {
    // The same army in the same seat, four world seeds, no host seed: the strategies are not
    // all the same, and each world seed gives the same pick twice.
    let run = |seed: u64| {
        let mut w = world(Faction::Okw, Faction::Soviet, seed);
        let mut ais: Vec<TacticalAiController> = w
            .players
            .iter()
            .map(|p| TacticalAiController::new_with_level(p.id, 20))
            .collect();
        let mut log = Log::new();
        let hashes = play(&mut w, &mut ais, 8 * 170, &mut log);
        (
            ais[0].strategy().map(|s| s.key),
            ais[1].strategy().map(|s| s.key),
            hashes.last().copied(),
        )
    };
    let mut picks = BTreeSet::new();
    for seed in [1u64, 2, 3, 4, 5, 6] {
        let (a, b) = (run(seed), run(seed));
        assert_eq!(a, b, "seed {seed} replays differently");
        assert!(
            a.0.is_some() && a.1.is_some(),
            "seed {seed}: no commitment after 170 s"
        );
        picks.insert((a.0, a.1));
    }
    assert!(
        picks.len() >= 2,
        "six matches, one and the same pair of strategies: {picks:?}"
    );
}

#[test]
fn ranks_one_to_fifteen_have_no_strategy_and_no_elite_tuning() {
    let w = world(Faction::Soviet, Faction::Wehrmacht, 5);
    let obs = w.observe(0);
    for level in 1..=15u8 {
        let mut ai = TacticalAiController::new_with_level(0, level).with_strategy_seed(1);
        ai.decide(&obs);
        assert!(ai.strategy().is_none(), "L{level}");
        assert!(ai.elite_tuning().is_none(), "L{level}");
        assert!(EliteTuning::for_level(level).is_none());
        // Below rank 16 the think cadence is the level's own: no reflex thinks.
        let last = obs.tick;
        let every = ai.skill().think_every_ticks;
        for t in last + 1..last + every {
            assert!(!ai.thinks_at(t), "L{level} thinks early at +{}", t - last);
        }
        assert!(ai.thinks_at(last + every));
    }
}

// ---- 2. the rank 16 to 20 progression -----------------------------------------------

#[test]
fn every_rank_from_sixteen_to_twenty_is_a_distinct_step_up() {
    let t: Vec<EliteTuning> = (16..=20)
        .map(|l| EliteTuning::for_level(l).unwrap())
        .collect();
    assert_eq!(t[0].level, 16);
    assert_eq!(t[4].level, 20);
    for w in t.windows(2) {
        let (lo, hi) = (&w[0], &w[1]);
        assert_ne!(lo, hi, "L{} plays like L{}", hi.level, lo.level);
        // Reactions get faster, never slower.
        assert!(hi.dodge_reaction_ticks <= lo.dodge_reaction_ticks);
        assert!(hi.dodge_reaction_secs < lo.dodge_reaction_secs);
        // Kiting gets more precise: a tighter sniper band, a longer step back.
        assert!(hi.sniper_band_m.0 > lo.sniper_band_m.0);
        assert!(hi.sniper_band_m.1 <= lo.sniper_band_m.1);
        assert!(hi.sniper_scoot_m > lo.sniper_scoot_m);
        assert!(hi.sniper_flee_m > lo.sniper_flee_m);
        // Flanking discipline and multi-front attention never drop.
        assert!(hi.arc_margin > lo.arc_margin);
        assert!(hi.raiders >= lo.raiders);
        assert!(hi.flankers >= lo.flankers);
        // BUG-552 (M85): a squad on its way thinks again sooner.
        assert!(hi.second_thoughts <= lo.second_thoughts);
        // The race for the victory points.
        assert!(hi.vp_race_m >= lo.vp_race_m);
        assert!(hi.vp_race_share >= lo.vp_race_share);
        // It meets an enemy a little further out (BUG-552).
        let contact = crate::ai_infantry_contact::contact_distance;
        assert!(contact(hi.level) > contact(lo.level));
    }
    // Rank 16 plays no race; rank 20 runs it with every squad.
    assert_eq!((t[0].vp_race_m, t[0].vp_race_share), (0.0, 0));
    assert_eq!((t[4].vp_race_m, t[4].vp_race_share), (25.0, 6));
    // Four squads in six play the race at rank 17, five at rank 18, all from rank 19.
    let racing = |l: usize| (0..12u32).filter(|id| t[l].race_for(*id) > 0.0).count();
    assert_eq!(
        [racing(0), racing(1), racing(2), racing(3), racing(4)],
        [0, 8, 10, 12, 12]
    );
    // The ends of the scale match the brief.
    assert!((t[0].dodge_reaction_secs - 0.65).abs() < 1e-6);
    assert!((t[4].dodge_reaction_secs - 0.20).abs() < 1e-6);
    assert_eq!(t[4].sniper_band_m, (32.0, 42.0));
    assert_eq!((t[0].sniper_scoot_m, t[4].sniper_scoot_m), (6.0, 10.0));
    assert_eq!((t[0].sniper_flee_m, t[4].sniper_flee_m), (18.0, 22.0));
    assert_eq!((t[0].second_thoughts, t[4].second_thoughts), (4.0, 2.5));
    assert!(t[4].raiders > t[0].raiders && t[4].flankers > t[0].flankers);
    // The think cadence and the order budget keep rising with rank too.
    let skills: Vec<AiSkill> = (15..=20).map(|l| AiLevel::new(l).skill()).collect();
    for w in skills.windows(2) {
        assert!(w[1].think_every_ticks <= w[0].think_every_ticks);
        assert!(w[1].orders_per_think > w[0].orders_per_think);
    }
    assert!(skills[5].think_every_ticks < skills[0].think_every_ticks);
}

// ---- 3. zero cheating ---------------------------------------------------------------

#[test]
fn a_rank_twenty_ai_starts_earns_and_caps_exactly_like_rank_one() {
    for (f0, f1) in [
        (Faction::Soviet, Faction::Wehrmacht),
        (Faction::UsForces, Faction::Okw),
        (Faction::British, Faction::Soviet),
    ] {
        let w = world(f0, f1, 11);
        let (a, b) = (w.observe(0), w.observe(1));
        // The observation, which is all the AI gets, has no level in it: both seats see the
        // same kind of start whatever rank will play them.
        assert_eq!(a.popcap_max, b.popcap_max);
        assert_eq!(a.command_points, b.command_points);
        let run = |levels: [u8; 2]| {
            let mut w = world(f0, f1, 11);
            let mut ais = levelled(&w, levels);
            // Nobody spends: income alone moves the bank.
            for _ in 0..240 {
                for (pid, ai) in ais.iter_mut().enumerate() {
                    if ai.thinks_at(w.tick) {
                        let _ = ai.decide(&w.observe(pid as PlayerId));
                    }
                }
                w.step();
            }
            (
                w.players[0].resources.clone(),
                w.players[0].popcap_max,
                w.players[1].resources.clone(),
            )
        };
        let (r20, cap20, _) = run([20, 1]);
        let (r1, cap1, _) = run([1, 20]);
        assert_eq!(r20, r1, "{f0:?}: rank 20 banked something rank 1 did not");
        assert_eq!(cap20, cap1);
    }
}

#[test]
fn ranks_sixteen_to_twenty_see_and_target_only_what_their_team_sees() {
    for (levels, f0, f1, seed) in [
        ([20u8, 16u8], Faction::Soviet, Faction::Wehrmacht, 3u64),
        ([18, 19], Faction::UsForces, Faction::Okw, 4),
        ([17, 20], Faction::British, Faction::Soviet, 5),
    ] {
        let mut w = world(f0, f1, seed);
        let mut ais = levelled(&w, levels);
        for _ in 0..1800 {
            // What each AI is shown this tick, and what it then orders.
            let mut all = Vec::new();
            for (pid, ai) in ais.iter_mut().enumerate() {
                if !ai.thinks_at(w.tick) {
                    continue;
                }
                let pid = pid as PlayerId;
                let team = w.players[pid as usize].team;
                let obs = w.observe(pid);
                for e in obs.enemies.iter().filter(|e| e.ticks_since_seen == 0) {
                    assert!(
                        w.is_squad_visible_to_team(e.squad_id, team),
                        "P{pid} was shown a hidden squad"
                    );
                }
                for h in &obs.incoming_hazards {
                    assert!(
                        w.is_point_visible_to_team(team, h.x, h.z),
                        "P{pid} was shown a hidden grenade"
                    );
                }
                let cmds = ai.decide(&obs);
                for c in &cmds {
                    // An attack order names a squad the observation listed: seen now, or
                    // remembered where it was last seen.
                    if let SimCommand::AttackSquad { target_id, .. } = c {
                        assert!(
                            obs.enemies.iter().any(|e| e.squad_id == *target_id),
                            "P{pid} ordered an attack on squad {target_id} it never saw"
                        );
                    }
                }
                all.push((pid, cmds));
            }
            for (pid, cmds) in all {
                w.apply_commands(pid, &cmds);
            }
            w.step();
        }
    }
}

#[test]
fn hidden_enemies_change_nothing_a_rank_twenty_ai_does() {
    // Two worlds that differ only in enemy squads outside the AI's sight give the same
    // observation, so the AI (which reads nothing else) gives the same orders.
    let mut obs = bare_obs(Faction::Wehrmacht);
    obs.own_squads = vec![
        own(1, SquadRole::LineInfantry, 0.0, 0.0),
        own(2, SquadRole::MachineGun, -6.0, 4.0),
        own(3, SquadRole::LightTank, -12.0, -4.0),
    ];
    obs.enemies = vec![enemy(900, SquadRole::LineInfantry, 30.0, 0.0)];
    let mut a = elite(20);
    let mut b = elite(20);
    let first = a.decide(&obs);
    assert_eq!(first, b.decide(&obs));
    // A remembered sighting is used as remembered: the AI aims at where it was, not at
    // wherever the squad went since.
    let mut later = obs.clone();
    later.tick += 16;
    later.enemies[0].ticks_since_seen = 16;
    assert_eq!(a.decide(&later), b.decide(&later));
}

// ---- 4. grenade and satchel dodging -------------------------------------------------

fn grenade_at(x: f32, z: f32, satchel: bool) -> ObservedHazard {
    ObservedHazard {
        x,
        z,
        from_x: x,
        from_z: z + 25.0,
        radius: if satchel { 7.0 } else { 5.0 },
        secs_left: 2.5,
        satchel,
        shell: false,
    }
}

/// Ticks from the think that first sees the grenade to the dodge order, and where to.
fn dodge_delay(level: u8, hazard: ObservedHazard, squad: ObservedSquad) -> Option<(u64, f32, f32)> {
    let mut obs = bare_obs(Faction::Soviet);
    obs.own_squads = vec![squad];
    // A quiet think first, so the grenade arrives between two thinks like in a match.
    let mut ai = elite(level);
    ai.decide(&obs);
    let seen_at = obs.tick + ai.skill().think_every_ticks;
    obs.incoming_hazards = vec![hazard];
    for tick in seen_at..seen_at + 12 {
        obs.tick = tick;
        obs.incoming_hazards[0].secs_left =
            hazard.secs_left - (tick - seen_at) as f32 / SIM_TICK_HZ as f32;
        if !ai.thinks_at(tick) {
            continue;
        }
        if let Some((x, z)) = destination(&ai.decide(&obs), 1) {
            return Some((tick - seen_at, x, z));
        }
    }
    None
}

#[test]
fn ranks_sixteen_to_twenty_dodge_grenades_on_a_shrinking_reaction_time() {
    let hazard = grenade_at(1.0, 1.0, false);
    let mut delays = Vec::new();
    for level in 16..=20u8 {
        let (delay, x, z) = dodge_delay(level, hazard, own(1, SquadRole::LineInfantry, 0.0, 0.0))
            .unwrap_or_else(|| panic!("L{level} never dodged"));
        assert!(
            dist(x, z, hazard.x, hazard.z) > hazard.radius + 1.0,
            "L{level} stepped to ({x:.1},{z:.1}), still in the blast"
        );
        assert_eq!(
            delay,
            EliteTuning::for_level(level).unwrap().dodge_reaction_ticks,
            "L{level}"
        );
        delays.push(delay);
    }
    assert!(
        delays.windows(2).all(|w| w[1] <= w[0]),
        "reaction must not slow down with rank: {delays:?}"
    );
    assert!(
        delays[0] > delays[4],
        "rank 16 reacts slower than rank 20: {delays:?}"
    );
    assert_eq!(delays[4], 0, "rank 20 steps out on the think that sees it");
    // Human, not instant: rank 16 is still standing there two ticks after it saw the grenade.
    assert!(delays[0] >= 3);
}

#[test]
fn a_dodge_between_two_thinks_is_a_reflex_that_moves_only_the_squads_in_the_blast() {
    let mut obs = bare_obs(Faction::Soviet);
    obs.own_squads = vec![
        own(1, SquadRole::LineInfantry, 0.0, 0.0),
        own(2, SquadRole::LineInfantry, 40.0, 0.0),
    ];
    obs.points = vec![ObservedPoint {
        id: 7,
        kind: PointKind::Fuel,
        x: 60.0,
        z: 0.0,
        owner_team: None,
        capture_progress: 0.0,
        sector_id: 0,
    }];
    let mut ai = elite(16);
    obs.incoming_hazards = vec![grenade_at(1.0, 1.0, false)];
    let first = ai.decide(&obs);
    assert!(
        destination(&first, 1).is_none(),
        "rank 16 does not react on the tick it sees the grenade"
    );
    let due = obs.tick + EliteTuning::for_level(16).unwrap().dodge_reaction_ticks;
    assert!(
        due < obs.tick + ai.skill().think_every_ticks,
        "the reflex falls between two thinks"
    );
    for tick in obs.tick + 1..due {
        assert!(
            !ai.thinks_at(tick),
            "no think before the reaction time is up"
        );
    }
    assert!(ai.thinks_at(due));
    obs.tick = due;
    let reflex = ai.decide(&obs);
    assert!(destination(&reflex, 1).is_some());
    assert!(
        reflex.iter().all(|c| c.squad_id() == Some(1)),
        "a reflex orders nothing else: {reflex:?}"
    );
    // The reflex is not a think: the regular cadence is unchanged.
    assert!(!ai.thinks_at(due + 1) || due + 1 >= 4000 + ai.skill().think_every_ticks);
    // The squad is left alone while it runs: no order sends it back into the blast.
    obs.tick = 4000 + ai.skill().think_every_ticks;
    let next = ai.decide(&obs);
    assert!(
        orders_for(&next, 1).is_empty(),
        "the dodging squad was re-ordered: {next:?}"
    );
}

#[test]
fn vehicles_drive_off_a_satchel_but_ignore_a_hand_grenade() {
    for level in 16..=20u8 {
        let tank = own(1, SquadRole::LightTank, 0.0, 0.0);
        let satchel = grenade_at(1.0, 1.0, true);
        let (_, x, z) = dodge_delay(level, satchel, tank.clone())
            .unwrap_or_else(|| panic!("L{level} tank sat on the satchel"));
        assert!(dist(x, z, satchel.x, satchel.z) > satchel.radius + 1.5);
        assert!(
            dodge_delay(level, grenade_at(1.0, 1.0, false), tank).is_none(),
            "L{level} tank ran from a grenade"
        );
    }
    // Garrisoned and retreating squads are not pulled about.
    let mut housed = own(1, SquadRole::LineInfantry, 0.0, 0.0);
    housed.garrisoned = true;
    assert!(dodge_delay(20, grenade_at(1.0, 1.0, false), housed).is_none());
}

#[test]
fn a_dodge_never_steps_into_a_second_blast_or_off_the_map() {
    let mut obs = bare_obs(Faction::Soviet);
    let sq = own(1, SquadRole::LineInfantry, 0.0, 0.0);
    obs.own_squads = vec![sq.clone()];
    // Blasts left, right and behind: the only way out is forward.
    obs.incoming_hazards = vec![
        grenade_at(0.0, 0.0, false),
        ObservedHazard {
            x: 9.0,
            z: 0.0,
            from_x: 9.0,
            from_z: 30.0,
            radius: 5.0,
            secs_left: 2.0,
            satchel: false,
            shell: false,
        },
        ObservedHazard {
            x: -9.0,
            z: 0.0,
            from_x: -9.0,
            from_z: 30.0,
            radius: 5.0,
            secs_left: 2.0,
            satchel: false,
            shell: false,
        },
        ObservedHazard {
            x: 0.0,
            z: 9.0,
            from_x: 0.0,
            from_z: 30.0,
            radius: 5.0,
            secs_left: 2.0,
            satchel: false,
            shell: false,
        },
    ];
    for dirs in [6usize, 8, 12, 16] {
        let (x, z) = dodge_exit(&obs, &sq, dirs).expect("a way out");
        for h in &obs.incoming_hazards {
            assert!(
                dist(x, z, h.x, h.z) > h.radius + 1.9,
                "{dirs} directions: ({x:.1},{z:.1}) is inside a blast"
            );
        }
    }
    // At the map edge the step stays on the map.
    obs.map_half_extent = (20.0, 20.0);
    let edge = own(1, SquadRole::LineInfantry, 12.0, 12.0);
    obs.incoming_hazards = vec![grenade_at(12.0, 12.0, false)];
    let (x, z) = dodge_exit(&obs, &edge, 16).expect("a way out");
    assert!(
        x.abs() <= 14.0 && z.abs() <= 14.0,
        "stepped off the map to ({x:.1},{z:.1})"
    );
}

// ---- 5. sniper kiting and screening -------------------------------------------------

/// A sniper at the origin, a rifle squad 20 m in front of it, an enemy squad `d` m out.
fn sniper_scene(d: f32) -> PlayerObservation {
    let mut obs = bare_obs(Faction::Soviet);
    obs.own_squads = vec![
        own(1, SquadRole::Sniper, 0.0, 0.0),
        own(2, SquadRole::LineInfantry, 20.0, 0.0),
    ];
    obs.enemies = vec![enemy(900, SquadRole::LineInfantry, d, 0.0)];
    obs
}

#[test]
fn a_screened_sniper_shoots_from_inside_its_band_then_steps_back() {
    for level in 16..=20u8 {
        let t = EliteTuning::for_level(level).unwrap();
        let mut obs = sniper_scene(37.0);
        let mut ai = elite(level);
        let cmds = ai.decide(&obs);
        assert!(!retreats(&cmds, 1), "L{level}");
        assert!(
            cmds.iter().any(|c| matches!(
                c,
                SimCommand::AttackSquad {
                    squad_id: 1,
                    target_id: 900
                }
            )),
            "L{level} sniper in its band did not take the shot: {cmds:?}"
        );
        // The shot is out: it steps back by the rank's distance, away from the target.
        obs.tick += 16;
        obs.own_squads[0].in_combat = true;
        obs.own_squads[0].idle = false;
        let cmds = ai.decide(&obs);
        let (x, z) = destination(&cmds, 1)
            .unwrap_or_else(|| panic!("L{level} sniper did not step back: {cmds:?}"));
        let back = dist(x, z, 37.0, 0.0) - 37.0;
        assert!(
            (back - t.sniper_scoot_m).abs() < 0.5,
            "L{level} stepped back {back:.1} m, wants {}",
            t.sniper_scoot_m
        );
        assert!((6.0..=10.0).contains(&back));
        // While it steps back it is left alone.
        obs.tick += ai.skill().think_every_ticks;
        assert!(orders_for(&ai.decide(&obs), 1).is_empty());
    }
}

#[test]
fn a_sniper_picks_weapon_crews_and_snipers_before_rifle_squads() {
    let mut obs = sniper_scene(36.0);
    obs.enemies
        .push(enemy(901, SquadRole::MachineGun, 36.0, 10.0));
    let cmds = elite(20).decide(&obs);
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            SimCommand::AttackSquad {
                squad_id: 1,
                target_id: 901
            }
        )),
        "{cmds:?}"
    );
    obs.enemies[1].role = SquadRole::Sniper;
    let cmds = elite(20).decide(&obs);
    assert!(cmds.iter().any(|c| matches!(
        c,
        SimCommand::AttackSquad {
            squad_id: 1,
            target_id: 901
        }
    )));
    // A four-man elite squad comes before a full rifle squad too.
    obs.enemies[1].role = SquadRole::EliteInfantry;
    let cmds = elite(20).decide(&obs);
    assert!(cmds.iter().any(|c| matches!(
        c,
        SimCommand::AttackSquad {
            squad_id: 1,
            target_id: 901
        }
    )));
}

#[test]
fn a_sniper_too_close_backs_into_its_band_and_one_too_far_walks_up_behind_the_screen() {
    for level in 16..=20u8 {
        let (lo, hi) = EliteTuning::for_level(level).unwrap().sniper_band_m;
        // 25 m: inside the minimum, yet outside the flee radius.
        let obs = sniper_scene(25.0);
        let cmds = elite(level).decide(&obs);
        assert!(!retreats(&cmds, 1));
        let (x, z) =
            destination(&cmds, 1).unwrap_or_else(|| panic!("L{level} sniper stayed at 25 m"));
        let d = dist(x, z, 25.0, 0.0);
        assert!(
            d >= lo && d <= hi,
            "L{level} backs off to {d:.1} m, band is {lo}-{hi}"
        );
        // 60 m with the screen up front: it closes to the band, never past the screen.
        let mut far = sniper_scene(60.0);
        far.own_squads[1].x = 40.0;
        let cmds = elite(level).decide(&far);
        let (x, z) =
            destination(&cmds, 1).unwrap_or_else(|| panic!("L{level} sniper stayed at 60 m"));
        let d = dist(x, z, 60.0, 0.0);
        assert!(
            d >= lo && d <= hi,
            "L{level} walks up to {d:.1} m, band is {lo}-{hi}"
        );
        assert!(
            x < 40.0,
            "L{level} sniper walked past its screen to x={x:.1}"
        );
    }
}

#[test]
fn a_sniper_with_no_infantry_in_front_never_goes_in_alone() {
    for level in 16..=20u8 {
        let mut obs = sniper_scene(38.0);
        obs.own_squads.truncate(1);
        obs.points = vec![ObservedPoint {
            id: 4,
            kind: PointKind::Victory,
            x: 30.0,
            z: 0.0,
            owner_team: Some(1),
            capture_progress: 0.0,
            sector_id: 0,
        }];
        let cmds = elite(level).decide(&obs);
        assert!(
            !cmds.iter().any(|c| matches!(
                c,
                SimCommand::AttackSquad { squad_id: 1, .. }
                    | SimCommand::Capture { squad_id: 1, .. }
                    | SimCommand::AttackMove { squad_id: 1, .. }
            )),
            "L{level} lone sniper went in: {cmds:?}"
        );
        let (x, z) = destination(&cmds, 1)
            .unwrap_or_else(|| panic!("L{level} lone sniper stood still in the band"));
        assert!(
            dist(x, z, 38.0, 0.0) > 44.0,
            "L{level} lone sniper did not back off"
        );
    }
}

#[test]
fn a_sniper_retreats_the_moment_a_vehicle_or_a_flanker_closes() {
    for level in 16..=20u8 {
        let t = EliteTuning::for_level(level).unwrap();
        // A scout car inside the flee radius.
        let mut car = sniper_scene(37.0);
        car.enemies.push(enemy(
            901,
            SquadRole::ScoutVehicle,
            0.0,
            t.sniper_flee_m - 1.0,
        ));
        let cmds = elite(level).decide(&car);
        assert!(
            retreats(&cmds, 1),
            "L{level} sniper stayed with a scout car at {} m",
            t.sniper_flee_m - 1.0
        );
        assert!(
            orders_for(&cmds, 1).len() == 1,
            "L{level}: the retreat is the sniper's only order"
        );
        // Infantry round the flank, inside the flee radius.
        let mut flank = sniper_scene(37.0);
        flank.enemies.push(enemy(
            902,
            SquadRole::LineInfantry,
            -4.0,
            -(t.sniper_flee_m - 1.0),
        ));
        assert!(
            retreats(&elite(level).decide(&flank), 1),
            "L{level} sniper stayed with a flanker on it"
        );
        // Wounded and shot at: home.
        let mut hurt = sniper_scene(37.0);
        hurt.own_squads[0].hp_ratio = 0.5;
        hurt.own_squads[0].in_combat = true;
        assert!(
            retreats(&elite(level).decide(&hurt), 1),
            "L{level} wounded sniper stayed"
        );
        // Infantry outside the flee radius is no reason to run.
        let mut calm = sniper_scene(37.0);
        calm.enemies.push(enemy(
            903,
            SquadRole::LineInfantry,
            0.0,
            t.sniper_flee_m + 3.0,
        ));
        assert!(
            !retreats(&elite(level).decide(&calm), 1),
            "L{level} sniper ran from infantry {} m out",
            t.sniper_flee_m + 3.0
        );
    }
    // The flee radius grows with rank: at 21 m rank 20 goes, rank 16 holds.
    let mut edge = sniper_scene(37.0);
    edge.enemies
        .push(enemy(904, SquadRole::LineInfantry, 0.0, -21.0));
    assert!(retreats(&elite(20).decide(&edge), 1));
    assert!(!retreats(&elite(16).decide(&edge), 1));
    // Only what is seen counts: a vehicle remembered from five seconds ago does not send it home.
    let mut stale = sniper_scene(37.0);
    stale.enemies.push(ObservedEnemy {
        ticks_since_seen: 40,
        ..enemy(905, SquadRole::ScoutVehicle, 0.0, 15.0)
    });
    assert!(!retreats(&elite(20).decide(&stale), 1));
}

// ---- 6. the tank and light-vehicle dance --------------------------------------------

/// A tank at the origin with enemy snare infantry `d` m out along +x.
fn tank_scene(role: SquadRole, hp: f32, d: f32) -> PlayerObservation {
    let mut obs = bare_obs(Faction::Soviet);
    let mut tank = own(1, role, 0.0, 0.0);
    tank.hp_ratio = hp;
    obs.own_squads = vec![tank];
    obs.enemies = vec![enemy(900, SquadRole::LineInfantry, d, 0.0)];
    obs
}

fn reverse_of(cmds: &[SimCommand], squad: u32) -> Option<(f32, f32)> {
    cmds.iter().find_map(|c| match *c {
        SimCommand::ReverseMove { squad_id, x, z } if squad_id == squad => Some((x, z)),
        _ => None,
    })
}

#[test]
fn a_snared_tank_pops_smoke_as_it_backs_out() {
    let mut obs = tank_scene(SquadRole::LightTank, 1.0, 14.0);
    let mut ai = elite(20);
    ai.decide(&obs);
    // The snare lands: a fifth of the hull gone between two thinks.
    obs.tick += ai.skill().think_every_ticks;
    obs.own_squads[0].hp_ratio = 0.8;
    obs.own_squads[0].in_combat = true;
    let cmds = ai.decide(&obs);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, SimCommand::PopVehicleSmoke { squad_id: 1 })),
        "no smoke: {cmds:?}"
    );
}

// ---- 7. squad preservation ----------------------------------------------------------

/// A rifle squad at the origin with two full squads beside it and one enemy squad 25 m out.
fn firefight(hp: f32) -> PlayerObservation {
    let mut obs = bare_obs(Faction::Soviet);
    let mut hurt = own(1, SquadRole::LineInfantry, 0.0, 0.0);
    hurt.hp_ratio = hp;
    hurt.models = 3;
    hurt.in_combat = true;
    hurt.idle = false;
    obs.own_squads = vec![
        hurt,
        own(2, SquadRole::LineInfantry, 5.0, 6.0),
        own(3, SquadRole::LineInfantry, -5.0, -6.0),
    ];
    obs.enemies = vec![enemy(900, SquadRole::LineInfantry, 25.0, 0.0)];
    obs
}

#[test]
fn a_shot_up_squad_goes_home_to_reinforce_instead_of_wandering() {
    for level in 16..=20u8 {
        // One man left of four, nobody shooting, a point to take: it goes home first.
        let mut obs = bare_obs(Faction::Soviet);
        let mut remnant = own(1, SquadRole::LineInfantry, 0.0, 0.0);
        remnant.models = 1;
        remnant.hp_ratio = 0.25;
        obs.own_squads = vec![remnant];
        obs.points = vec![ObservedPoint {
            id: 4,
            kind: PointKind::Fuel,
            x: 30.0,
            z: 0.0,
            owner_team: None,
            capture_progress: 0.0,
            sector_id: 0,
        }];
        let cmds = elite(level).decide(&obs);
        assert!(
            retreats(&cmds, 1),
            "L{level} sent a one-man squad on: {cmds:?}"
        );
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, SimCommand::Capture { squad_id: 1, .. }))
        );
        // At the HQ it reinforces (manpower allowing) and is not sent out.
        obs.own_squads[0].x = obs.hq.0 + 5.0;
        obs.own_squads[0].z = obs.hq.1;
        obs.resources.manpower = 400.0;
        obs.m85.refills = vec![Refill {
            squad: 1,
            price: 30.0,
        }];
        let cmds = elite(level).decide(&obs);
        assert!(
            cmds.iter()
                .any(|c| matches!(c, SimCommand::Reinforce { squad_id: 1 })),
            "L{level}: {cmds:?}"
        );
        assert!(!retreats(&cmds, 1));
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, SimCommand::Capture { squad_id: 1, .. })),
            "L{level} sent a one-man squad out: {cmds:?}"
        );
    }
}

#[test]
fn a_squad_that_cannot_hurt_the_vehicle_on_top_of_it_gets_out() {
    for level in 16..=20u8 {
        let mut obs = firefight(0.65);
        obs.own_squads.truncate(1);
        obs.enemies = vec![enemy(900, SquadRole::LightTank, 12.0, 0.0)];
        assert!(
            retreats(&elite(level).decide(&obs), 1),
            "L{level} left a squad under a tank"
        );
        // With an AT gun covering it, it holds.
        obs.own_squads.push(own(2, SquadRole::AtGun, -20.0, 0.0));
        assert!(
            !retreats(&elite(level).decide(&obs), 1),
            "L{level} ran although its AT gun covers it"
        );
        // AT guns themselves are never pulled by this rule.
        assert!(!retreats(&elite(level).decide(&obs), 2));
    }
}

// ---- 8. machine-gun arcs and team weapons -------------------------------------------

/// An enemy MG at (40, 0) that has pinned squad 1 at the origin; squads 2 and 3 stand to
/// either side, outside its arc.
fn mg_scene() -> (PlayerObservation, ThreatMark) {
    let mut obs = bare_obs(Faction::Soviet);
    let mut pinned = own(1, SquadRole::LineInfantry, 0.0, 0.0);
    pinned.suppression = 0.6;
    pinned.in_combat = true;
    pinned.idle = false;
    obs.own_squads = vec![
        pinned,
        own(2, SquadRole::LineInfantry, 34.0, 44.0),
        own(3, SquadRole::LineInfantry, 34.0, -44.0),
    ];
    obs.enemies = vec![enemy(900, SquadRole::MachineGun, 40.0, 0.0)];
    let mark = ThreatMark {
        squad_id: 900,
        kind: ThreatKind::MachineGun,
        x: 40.0,
        z: 0.0,
        aim: (-40.0f32).patan2(0.0),
        seen_tick: obs.tick,
    };
    (obs, mark)
}

#[test]
fn a_squad_pinned_in_an_mg_arc_steps_out_of_it_sideways_not_through_it() {
    for level in 16..=20u8 {
        let (obs, mark) = mg_scene();
        assert!(mark.covers(0.0, 0.0) && !mark.covers(34.0, 44.0) && !mark.covers(34.0, -44.0));
        let cmds = elite(level).decide(&obs);
        if retreats(&cmds, 1) {
            panic!("L{level} retreated a healthy squad at 60% suppression");
        }
        let (x, z) = destination(&cmds, 1)
            .unwrap_or_else(|| panic!("L{level} left squad 1 in the arc: {cmds:?}"));
        assert!(
            !mark.covers(x, z),
            "L{level} sends the pinned squad to ({x:.0},{z:.0}), still in the arc"
        );
        // Sideways: not closer to the gun than it stands now, by more than a few metres.
        assert!(dist(x, z, 40.0, 0.0) >= 20.0, "L{level} walks into the gun");
    }
}

#[test]
fn from_rank_eighteen_two_squads_go_round_the_gun_one_per_side() {
    for level in 16..=20u8 {
        let (obs, mark) = mg_scene();
        let cmds = elite(level).decide(&obs);
        let spots: Vec<(f32, f32)> = [2u32, 3]
            .iter()
            .filter_map(|&id| {
                cmds.iter().find_map(|c| match *c {
                    SimCommand::AttackMove { squad_id, x, z } if squad_id == id => Some((x, z)),
                    _ => None,
                })
            })
            .filter(|&(x, z)| dist(x, z, 40.0, 0.0) <= 24.0)
            .collect();
        if level >= 18 {
            assert_eq!(
                spots.len(),
                2,
                "L{level} did not send two flankers: {cmds:?}"
            );
            assert!(
                spots.iter().all(|&(x, z)| !mark.covers(x, z)),
                "L{level} flank spot inside the arc: {spots:?}"
            );
            assert!(
                spots[0].1 * spots[1].1 < 0.0,
                "L{level} sent both flankers round the same side: {spots:?}"
            );
            // Each takes the side it already stands on.
            assert!(
                spots[0].1 > 0.0 && spots[1].1 < 0.0,
                "L{level} crossed its flankers: {spots:?}"
            );
        } else {
            assert!(
                spots.len() <= 1,
                "L{level} sent {} flankers; two start at rank 18",
                spots.len()
            );
        }
        // Nobody is sent through the arc.
        for id in [2u32, 3] {
            if let Some((x, z)) = destination(&cmds, id) {
                assert!(
                    !mark.covers(x, z) || dist(x, z, 40.0, 0.0) < 6.0,
                    "L{level} sends squad {id} into the arc at ({x:.0},{z:.0})"
                );
            }
        }
    }
}

#[test]
fn an_own_mg_that_is_not_shooting_the_enemy_in_its_reach_turns_onto_it() {
    for level in 16..=20u8 {
        let mut obs = bare_obs(Faction::Soviet);
        obs.own_squads = vec![
            own(1, SquadRole::MachineGun, 0.0, 0.0),
            own(2, SquadRole::LineInfantry, -6.0, 8.0),
        ];
        obs.enemies = vec![enemy(900, SquadRole::LineInfantry, 0.0, -25.0)];
        let mut ai = elite(level);
        let cmds = ai.decide(&obs);
        let facing = cmds.iter().find_map(|c| match *c {
            SimCommand::Move {
                squad_id: 1,
                x,
                z,
                facing: Some(f),
            } => Some((x, z, f)),
            _ => None,
        });
        let (x, z, f) =
            facing.unwrap_or_else(|| panic!("L{level} MG kept its back to the enemy: {cmds:?}"));
        assert!(
            dist(x, z, 0.0, 0.0) < 0.5,
            "L{level} MG moved instead of turning"
        );
        assert!(
            angle_diff(f, (0.0f32).patan2(-25.0)).abs() < 0.05,
            "L{level} MG faces {f:.2}"
        );
        // It is not turned again every think.
        obs.tick += ai.skill().think_every_ticks;
        let again = ai.decide(&obs);
        assert!(
            !again
                .iter()
                .any(|c| matches!(c, SimCommand::Move { squad_id: 1, .. })),
            "L{level} MG re-set up at once"
        );
        // A gun that is firing and not being suppressed is on target: leave it alone.
        let mut busy = obs.clone();
        busy.own_squads[0].in_combat = true;
        let cmds = elite(level).decide(&busy);
        assert!(
            !cmds
                .iter()
                .any(|c| matches!(c, SimCommand::Move { squad_id: 1, .. })),
            "L{level} tore down a firing MG"
        );
    }
}

#[test]
fn an_own_at_gun_turns_onto_the_vehicle_it_is_not_shooting() {
    for level in 16..=20u8 {
        let mut obs = bare_obs(Faction::Soviet);
        obs.own_squads = vec![
            own(1, SquadRole::AtGun, 0.0, 0.0),
            own(2, SquadRole::LineInfantry, -6.0, 8.0),
        ];
        obs.enemies = vec![enemy(900, SquadRole::LightTank, 30.0, 20.0)];
        let cmds = elite(level).decide(&obs);
        let f = cmds
            .iter()
            .find_map(|c| match *c {
                SimCommand::Move {
                    squad_id: 1,
                    facing: Some(f),
                    ..
                } => Some(f),
                _ => None,
            })
            .unwrap_or_else(|| panic!("L{level} AT gun did not turn: {cmds:?}"));
        assert!(
            angle_diff(f, (30.0f32).patan2(20.0)).abs() < 0.05,
            "L{level} AT gun faces {f:.2}"
        );
    }
}

// ---- 9. build orders ----------------------------------------------------------------

/// An AI that plays strategy `index` of `faction`, whatever the size of the game asks for.
fn playing(level: u8, faction: Faction, index: usize) -> TacticalAiController {
    let mut ai = TacticalAiController::new_with_level(0, level).with_strategy_seed(1);
    ai.m86.strategy = Some(strategies_for(faction)[index].key);
    ai
}

#[test]
fn a_strategys_own_units_come_between_the_riflemen_in_their_order() {
    // BUG-552 (M85): ranks 16 to 20 climb the army's own ladder, and the units that make the
    // strategy what it is take their turn between the rifle squads.
    let mut with_own = 0;
    for faction in FACTIONS {
        for index in 0..4 {
            let strategy = &strategies_for(faction)[index];
            let mut ai = playing(20, faction, index);
            // Every building and tech, and a bank that pays for anything.
            let mut obs = bare_obs(faction);
            // Universal Carriers are bought in the first five minutes only (v0.88.0).
            obs.tick = 280 * u64::from(SIM_TICK_HZ);
            obs.built_structures = vec![
                BuildingKind::Hq,
                BuildingKind::Barracks,
                BuildingKind::SupportDepot,
                BuildingKind::MotorPool,
                BuildingKind::TankDepot,
            ];
            obs.faction_techs = FactionTech::ALL.to_vec();
            obs.building_techs = BuildingTech::ALL.to_vec();
            obs.resources = Resources {
                manpower: 3000.0,
                munitions: 900.0,
                fuel: 900.0,
            };
            ai.decide(&obs);
            assert_eq!(ai.strategy().map(|s| s.key), Some(strategy.key));
            // Tanks, anti-tank guns and the vehicles saved for have their own rules.
            let first = strategy.opening.iter().find_map(|s| match s {
                Step::U(u)
                    if !matches!(
                        u.role(),
                        SquadRole::LineInfantry
                            | SquadRole::AtGun
                            | SquadRole::LightTank
                            | SquadRole::AssaultGun
                            | SquadRole::TankDestroyer
                    ) && u.cost(&obs).2 < 25.0
                        && u.unlocked(&obs) =>
                {
                    Some(*u)
                }
                _ => None,
            });
            obs.own_squads.clear();
            assert_eq!(ai.elite_due(&obs), None, "riflemen come first");
            obs.own_squads = (1..=4)
                .map(|id| own(id, SquadRole::LineInfantry, -90.0, 6.0 * id as f32))
                .collect();
            assert_eq!(ai.elite_due(&obs), first, "{}", strategy.key);
            // The early 81 mm mortar does not stand in for the Captain's pack howitzer.
            if strategy.key == "usf-captain-at-scott-jackson" {
                let mut with_mortar = obs.clone();
                with_mortar
                    .own_squads
                    .extend((5..=8).map(|id| own(id, SquadRole::LineInfantry, -80.0, 0.0)));
                with_mortar
                    .own_squads
                    .push(own(9, SquadRole::Mortar, -90.0, 0.0));
                let mut ai = ai.clone();
                ai.elite_census(&with_mortar);
                let howitzer = Unit::Retail("m1_75mm_pack_howitzer_squad_mp");
                let mut due = Vec::new();
                for role in [
                    None,
                    Some(SquadRole::Halftrack),
                    Some(SquadRole::ScoutVehicle),
                ] {
                    with_mortar.queued_roles.extend(role);
                    ai.elite_census(&with_mortar);
                    due.extend(ai.elite_due(&with_mortar));
                }
                assert!(due.contains(&howitzer), "{due:?}");
            }
            let Some(first) = first else { continue };
            with_own += 1;
            let is_first = |c: Option<SimCommand>| match (c, first) {
                (Some(SimCommand::Produce { role }), Unit::Role(r)) => role == r,
                (Some(SimCommand::ProduceVariant { variant }), Unit::Variant(v)) => variant == v,
                (Some(SimCommand::ProduceRetail { sbps }), Unit::Retail(s)) => sbps == s,
                _ => false,
            };
            let line = Some(SquadRole::LineInfantry);
            let none = (0.0, 0.0, 0.0);
            assert!(is_first(ai.elite_pick(&obs, line, none, false)));
            assert!(is_first(ai.elite_pick(&obs, None, none, false)));
            // What the enemy brings is answered first, and a tier whose fuel is in as well.
            let gun = Some(SquadRole::AtGun);
            assert!(matches!(
                ai.elite_pick(&obs, gun, none, false),
                Some(SimCommand::Produce {
                    role: SquadRole::AtGun
                })
            ));
            assert!(ai.elite_pick(&obs, None, none, true).is_none());
            // The bank is saved for it, for as long as it takes to earn the rest and no longer.
            let rifles = |c: Option<SimCommand>| {
                matches!(
                    c,
                    Some(SimCommand::Produce {
                        role: SquadRole::LineInfantry
                    })
                )
            };
            obs.resources.manpower = first.cost(&obs).0 - 60.0;
            assert!(ai.elite_pick(&obs, line, none, false).is_none(), "saves");
            obs.tick += 8 * 60;
            assert!(rifles(ai.elite_pick(&obs, line, none, false)), "gives up");
        }
    }
    assert!(
        with_own >= 14,
        "only {with_own} of 20 openings have units of their own"
    );
}

#[test]
fn a_barracks_only_the_strategy_needs_waits_for_four_rifle_squads() {
    // BUG-552 (M85): the Soviet sniper and Penal openings, which put the Barracks up first and
    // stood there without riflemen. Every other step of a path is the army's own.
    let mut late = 0;
    for faction in FACTIONS {
        let army = crate::ai_spending::own_path(faction);
        for index in 0..4 {
            let mut ai = playing(20, faction, index);
            let mut obs = bare_obs(faction);
            ai.decide(&obs);
            let wants = strategies_for(faction)[index]
                .opening
                .iter()
                .any(|s| matches!(s, Step::T(BuildingKind::Barracks)));
            let barracks = TechStep::Build(BuildingKind::Barracks);
            for squads in [0, 3, 4] {
                obs.own_squads = (1..=squads)
                    .map(|id| own(id, SquadRole::LineInfantry, -90.0, 6.0 * id as f32))
                    .collect();
                let mut path = ai.elite_path(&obs, faction).expect("a strategy");
                if !army.contains(&barracks) {
                    let there = path.iter().position(|s| *s == barracks);
                    assert_eq!(there, (wants && squads >= 4).then_some(1), "{squads}");
                    late += usize::from(there.is_some());
                    path.retain(|s| *s != barracks);
                }
                assert_eq!(path.len(), army.len());
                assert!(army.iter().all(|s| path.contains(s)), "{path:?}");
            }
        }
    }
    assert!(late >= 2, "{late} openings raise it later");
}

#[test]
fn the_macro_never_orders_what_it_cannot_pay_for() {
    // Every purchase command of a think fits the bank the observation shows, together.
    for faction in FACTIONS {
        for index in 0..4 {
            let mut w = world(faction, Faction::Wehrmacht, 11);
            let mut ais = [playing(20, faction, index)];
            for _ in 0..(8 * 75) {
                if ais[0].thinks_at(w.tick) {
                    let obs = w.observe(0);
                    let cmds = ais[0].decide(&obs);
                    let mut spent = (0.0f32, 0.0f32, 0.0f32);
                    for c in &cmds {
                        let cost = match c {
                            SimCommand::Produce { role } => Unit::Role(*role).cost(&obs),
                            SimCommand::ProduceVariant { variant } => {
                                Unit::Variant(*variant).cost(&obs)
                            }
                            SimCommand::ResearchFactionTech { tech } => tech.cost(),
                            SimCommand::ResearchBuildingTech { tech } => tech.cost(),
                            _ => (0.0, 0.0, 0.0),
                        };
                        spent = (spent.0 + cost.0, spent.1 + cost.1, spent.2 + cost.2);
                    }
                    assert!(
                        spent.0 <= obs.resources.manpower + 0.5
                            && spent.1 <= obs.resources.munitions + 0.5
                            && spent.2 <= obs.resources.fuel + 0.5,
                        "{} tick {}: ordered {spent:?} with {:?} in the bank: {cmds:?}",
                        strategies_for(faction)[index].key,
                        w.tick,
                        obs.resources
                    );
                    w.apply_commands(0, &cmds);
                }
                w.step();
                let p = &w.players[0];
                assert!(
                    p.resources.manpower >= -0.01
                        && p.resources.munitions >= -0.01
                        && p.resources.fuel >= -0.01
                );
            }
        }
    }
}

#[test]
fn the_four_strategies_of_an_army_field_different_openings() {
    // Against nobody: what each strategy has bought differs by minute twelve. (Every opening
    // starts with four rifle squads: BUG-552, M85; and those of the Oberkommando West with two
    // infantry guns: BUG-625, M86.) Two armies differ less since issue 140: all British strategies
    // save for the AEC first, and the decision model evens out the plans of the Ostheer.
    let minutes = 12;
    for (level, faction) in [16u8, 20]
        .into_iter()
        .flat_map(|l| FACTIONS.map(|f| (l, f)))
    {
        let mut seen: BTreeSet<Vec<(u8, usize)>> = BTreeSet::new();
        for index in 0..4 {
            let mut w = world(faction, Faction::Wehrmacht, 11);
            let mut ai = playing(level, faction, index);
            let mut bought: Vec<SquadRole> = Vec::new();
            for _ in 0..(8 * 60 * minutes) {
                if ai.thinks_at(w.tick) {
                    let obs = w.observe(0);
                    let cmds = ai.decide(&obs);
                    w.apply_commands(0, &cmds);
                }
                w.step();
            }
            for s in &w.observe(0).own_squads {
                bought.push(s.role);
            }
            let mut tally: Vec<(u8, usize)> = ALL_ROLES
                .iter()
                .enumerate()
                .map(|(i, r)| (i as u8, bought.iter().filter(|b| *b == r).count()))
                .filter(|t| t.1 > 0)
                .collect();
            tally.sort();
            assert!(
                bought.len() >= 5,
                "L{level} {}: only {} squads after {minutes} minutes",
                strategies_for(faction)[index].key,
                bought.len()
            );
            seen.insert(tally);
        }
        let least = match faction {
            Faction::British | Faction::Wehrmacht => 2,
            _ => 3,
        };
        assert!(
            seen.len() >= least,
            "L{level} {faction:?}: its four strategies field only {} different armies by minute {minutes}",
            seen.len()
        );
    }
}

/// A table to read: every strategy at rank 16 against each army of rank 15 from both seats,
/// twenty minutes on Langres. Its matches won, drawn (25 victory points or less apart) and
/// lost, its mean lead, and when its units other than riflemen and engineers arrive (minute,
/// and in how many of its matches).
///
/// `cargo test --release -p poz2-sim --lib live_strategy_table -- --ignored --nocapture`
#[test]
#[ignore = "a table: 600 matches, three minutes in a release build"]
fn live_strategy_table() {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, atomic::AtomicUsize, atomic::Ordering};
    const SEEDS: u64 = 3;
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut matches = Vec::new();
    for seed in 0..SEEDS {
        for faction in FACTIONS {
            for index in 0..4usize {
                for foe in FACTIONS {
                    matches.extend([0usize, 1].map(|side| (faction, index, foe, side, seed)));
                }
            }
        }
    }
    let next = AtomicUsize::new(0);
    // Per strategy: the leads, and the ticks at which each unit arrived.
    type Row = (Vec<i64>, BTreeMap<String, Vec<u64>>);
    let table: Mutex<BTreeMap<(usize, usize), Row>> = Mutex::default();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(4));
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(faction, index, foe, side, seed)) = matches.get(k) else {
                        break;
                    };
                    let key = strategies_for(faction)[index].key;
                    let armies = |i: usize| if i == side { faction } else { foe };
                    let match_seed = 4200 + seed * 97 + k as u64;
                    let mut w =
                        crate::movement::infantry_gait_tests::live_world(&lv, "langres", match_seed, armies);
                    let mut ais: Vec<TacticalAiController> = (0..2usize)
                        .map(|i| {
                            let pid = i as PlayerId;
                            let (level, seed) = if i == side {
                                let of = |s: &u64| pick_strategy(*s, pid, faction).key == key;
                                (16, (0..4000u64).find(of).expect("a seed for it"))
                            } else {
                                (15, match_seed)
                            };
                            let ai = TacticalAiController::new_with_level(pid, level)
                                .with_strategy_seed(seed);
                            crate::match_play::match_metrics::ai_with_terrain(ai, &w)
                        })
                        .collect();
                    let mut seen: BTreeSet<SquadId> = BTreeSet::new();
                    let mut count: BTreeMap<String, u32> = BTreeMap::new();
                    let mut came: Vec<(String, u64)> = Vec::new();
                    for _ in 0..(20 * 60 * SIM_TICK_HZ) {
                        drive(&mut w, &mut ais);
                        w.step();
                        for sq in w.squads.values() {
                            if usize::from(sq.owner) != side || !seen.insert(sq.id) {
                                continue;
                            }
                            let unit = format!("{:?}", sq.role);
                            let n = count.entry(unit.clone()).or_insert(0);
                            *n += 1;
                            if !matches!(sq.role, SquadRole::LineInfantry | SquadRole::Pioneer) {
                                came.push((format!("{unit}{n}"), w.tick));
                            }
                        }
                        if w.winner_team.is_some() {
                            break;
                        }
                    }
                    let end = w.observe(side as PlayerId);
                    let row = FACTIONS.iter().position(|f| *f == faction).unwrap_or(0);
                    let mut table = table.lock().unwrap();
                    let row = table.entry((row, index)).or_default();
                    row.0.push(i64::from(end.own_vp) - i64::from(end.enemy_vp));
                    for (unit, tick) in came {
                        row.1.entry(unit).or_default().push(tick);
                    }
                }
            });
        }
    });
    let mean = |v: &[u64]| v.iter().sum::<u64>() / v.len().max(1) as u64;
    for ((faction, index), (leads, units)) in table.into_inner().unwrap() {
        let won = leads.iter().filter(|l| **l > 25).count();
        let lost = leads.iter().filter(|l| **l < -25).count();
        let mut units: Vec<(u64, String)> = units
            .iter()
            .filter(|(_, ticks)| ticks.len() * 4 >= leads.len())
            .map(|(unit, ticks)| {
                let minute = mean(ticks) as f32 / (60 * SIM_TICK_HZ) as f32;
                (mean(ticks), format!("{unit}@{minute:.1}({})", ticks.len()))
            })
            .collect();
        units.sort();
        let units: Vec<String> = units.into_iter().map(|u| u.1).collect();
        println!(
            "{:<34} {won:>2}-{}-{lost:<2} {:>+5} {}",
            strategies_for(FACTIONS[faction])[index].key,
            leads.len() - won - lost,
            leads.iter().sum::<i64>() / leads.len().max(1) as i64,
            units.join(" ")
        );
    }
}

// ---- 10. determinism, replay and snapshot lockstep ----------------------------------

type Log = Vec<(u64, PlayerId, SimCommand)>;

fn play(w: &mut SimWorld, ais: &mut [TacticalAiController], ticks: u64, log: &mut Log) -> Vec<u64> {
    let mut hashes = Vec::new();
    for _ in 0..ticks {
        let tick = w.tick;
        for (pid, cmd) in drive(w, ais) {
            log.push((tick, pid, cmd));
        }
        w.step();
        hashes.push(w.state_hash());
    }
    hashes
}

#[test]
fn the_same_seed_plays_the_same_match_twice() {
    for (f0, f1, levels) in [
        (Faction::Soviet, Faction::Okw, [20u8, 18]),
        (Faction::British, Faction::Wehrmacht, [19, 17]),
        (Faction::UsForces, Faction::Soviet, [16, 20]),
    ] {
        let run = || {
            let mut w = world(f0, f1, 5959);
            let mut ais = levelled(&w, levels);
            let mut log = Log::new();
            let hashes = play(&mut w, &mut ais, 8 * 150, &mut log);
            let names: Vec<_> = ais.iter().map(|a| a.strategy().map(|s| s.key)).collect();
            (hashes, log, names)
        };
        let (a, b) = (run(), run());
        assert!(a.1.len() > 50, "{f0:?} vs {f1:?}: the AIs did something");
        assert_eq!(a.2, b.2);
        assert_eq!(a.1, b.1, "{f0:?} vs {f1:?}: command streams differ");
        assert_eq!(a.0, b.0, "{f0:?} vs {f1:?}: world hashes differ");
    }
}

#[test]
fn replaying_the_recorded_commands_reproduces_the_match_without_any_ai() {
    let mut w = world(Faction::Wehrmacht, Faction::British, 5960);
    let mut ais = levelled(&w, [20, 20]);
    let mut log = Log::new();
    let hashes = play(&mut w, &mut ais, 8 * 150, &mut log);
    let mut replay = world(Faction::Wehrmacht, Faction::British, 5960);
    let mut at = 0;
    for (i, want) in hashes.iter().enumerate() {
        let tick = replay.tick;
        while at < log.len() && log[at].0 == tick {
            // Same batching as live play: one `apply_commands` call per player and tick.
            let pid = log[at].1;
            let mut batch = Vec::new();
            while at < log.len() && log[at].0 == tick && log[at].1 == pid {
                batch.push(log[at].2.clone());
                at += 1;
            }
            replay.apply_commands(pid, &batch);
        }
        replay.step();
        assert_eq!(replay.state_hash(), *want, "replay diverged at step {i}");
    }
    assert_eq!(at, log.len());
}

#[test]
fn a_snapshot_taken_mid_match_continues_in_lockstep_with_the_original() {
    let mut w = world(Faction::Okw, Faction::UsForces, 5961);
    let mut ais = levelled(&w, [20, 19]);
    let mut log = Log::new();
    play(&mut w, &mut ais, 8 * 90, &mut log);
    // Save the world and the AIs' own state, restore both, and play on side by side.
    let bytes = w.snapshot_bytes().expect("snapshot");
    let mut w2 = SimWorld::from_snapshot_bytes(&bytes).expect("restore");
    let mut ais2 = ais.clone();
    assert_eq!(w.state_hash(), w2.state_hash());
    let (mut log_a, mut log_b) = (Log::new(), Log::new());
    let a = play(&mut w, &mut ais, 8 * 60, &mut log_a);
    let b = play(&mut w2, &mut ais2, 8 * 60, &mut log_b);
    assert!(log_a.len() > 20);
    assert_eq!(log_a, log_b, "commands differ after the snapshot");
    assert_eq!(a, b, "world hashes differ after the snapshot");
}

#[test]
fn every_army_plays_a_rank_twenty_opening_that_goes_for_ground_and_wastes_no_orders() {
    for faction in FACTIONS {
        let mut w = world(faction, Faction::Wehrmacht, 5962);
        let mut ais = levelled(&w, [20, 15]);
        let mut log = Log::new();
        play(&mut w, &mut ais, 8 * 180, &mut log);
        let name = ais[0]
            .strategy_name()
            .unwrap_or_else(|| panic!("{faction:?}: no strategy after three minutes"));
        assert!(strategies_for(faction).iter().any(|s| s.name == name));
        // It goes for ground: capture orders went out.
        assert!(
            log.iter()
                .any(|l| l.1 == 0 && matches!(l.2, SimCommand::Capture { .. })),
            "{faction:?} ({name}) never ordered a capture in three minutes"
        );
        // Orders stay inside the rank's budget: no squad is ordered about every think.
        let mine = log.iter().filter(|l| l.1 == 0).count();
        assert!(
            mine < 8 * 180 * 3,
            "{faction:?} sent {mine} commands in three minutes"
        );
        let p = &w.players[0];
        assert!(
            p.popcap_used <= p.popcap_max,
            "{faction:?} is over its popcap"
        );
    }
}

#[test]
fn a_strategys_style_sets_how_much_it_digs_in_and_how_carefully_it_pushes() {
    for faction in FACTIONS {
        for (index, strategy) in strategies_for(faction).iter().enumerate() {
            for level in 16..=20u8 {
                let mut ai = playing(level, faction, index);
                ai.decide(&bare_obs(faction));
                let (mines, houses) = ai.elite_field_caps().unwrap();
                assert_eq!(
                    houses,
                    2 + usize::from(strategy.style.fortify),
                    "{}",
                    strategy.key
                );
                assert_eq!(
                    mines,
                    2 + usize::from(strategy.style.fortify),
                    "{} L{level}",
                    strategy.key
                );
                assert!(
                    mines <= 4,
                    "{}: mines eat the munitions squad weapons need",
                    strategy.key
                );
                assert_eq!(ai.elite_push_caution(), strategy.style.push_caution);
                assert!(
                    (0.8..=1.2).contains(&strategy.style.push_caution),
                    "{}",
                    strategy.key
                );
            }
        }
    }
    // Rank 15 keeps its own fixed caps.
    let mut l15 = TacticalAiController::new_with_level(0, 15);
    l15.decide(&bare_obs(Faction::Soviet));
    assert!(l15.elite_field_caps().is_none());
    assert_eq!(l15.elite_push_caution(), 1.0);
}

// ---- 11. raids ----------------------------------------------------------------------

/// `n` idle rifle squads in a line near the origin, an enemy fuel point (id 7) and an enemy
/// victory point (id 8) deep on the enemy side.
fn raid_scene(n: u32) -> PlayerObservation {
    let mut obs = bare_obs(Faction::Soviet);
    obs.own_squads = (1..=n)
        .map(|i| own(i, SquadRole::LineInfantry, 0.0, i as f32 * 9.0 - 30.0))
        .collect();
    let point = |id: u32, kind: PointKind, x: f32, z: f32| ObservedPoint {
        id,
        kind,
        x,
        z,
        owner_team: Some(1),
        capture_progress: 0.0,
        sector_id: 0,
    };
    obs.points = vec![
        point(7, PointKind::Fuel, 90.0, 60.0),
        point(8, PointKind::Victory, 90.0, -60.0),
    ];
    obs
}

#[test]
fn raids_take_a_few_fresh_squads_and_never_strip_the_line() {
    for level in 16..=20u8 {
        for n in [3u32, 4, 5, 7, 9] {
            let obs = raid_scene(n);
            let mut ai = elite(level);
            ai.decide(&obs);
            let quota = ai.elite_tuning().unwrap().raiders + ai.strategy().unwrap().style.raiders;
            let want = quota.min((n as usize).saturating_sub(3) / 2);
            let raids = ai.elite_raid_list();
            // One enemy point is worth a raid here (the fuel): one raider at most.
            assert_eq!(
                raids.len(),
                want.min(1),
                "L{level} with {n} squads: {raids:?}"
            );
            assert!(
                raids.iter().all(|r| r.1 == 7),
                "L{level} raids a victory point: {raids:?}"
            );
            assert!(
                n as usize - raids.len() >= 3.min(n as usize),
                "L{level} stripped its line"
            );
        }
    }
}

#[test]
fn raids_wait_for_minute_three_and_avoid_points_with_enemies_near() {
    for level in 16..=20u8 {
        // Early: every squad is taking ground near home.
        let mut early = raid_scene(7);
        early.tick = 8 * 120;
        let mut ai = elite(level);
        ai.decide(&early);
        assert!(
            ai.elite_raid_list().is_empty(),
            "L{level} raids at minute two"
        );
        // An enemy squad seen by the fuel point: no raid there.
        let mut guarded = raid_scene(7);
        guarded.enemies = vec![enemy(900, SquadRole::LineInfantry, 100.0, 70.0)];
        let mut ai = elite(level);
        ai.decide(&guarded);
        assert!(
            ai.elite_raid_list().is_empty(),
            "L{level} raids a guarded point"
        );
        // A raid under way is called off when the enemy shows up at the point, or the
        // raider is shot up.
        let mut obs = raid_scene(7);
        let mut ai = elite(level);
        ai.decide(&obs);
        let raids = ai.elite_raid_list();
        assert_eq!(raids.len(), 1, "L{level}");
        let raider = raids[0].0;
        obs.tick += 40;
        obs.own_squads
            .iter_mut()
            .find(|s| s.id == raider)
            .unwrap()
            .hp_ratio = 0.4;
        ai.decide(&obs);
        assert!(
            ai.elite_raid_list().iter().all(|r| r.0 != raider),
            "L{level} kept a shot-up raider on its raid"
        );
    }
    // Rank 15 does not raid this way.
    let mut l15 = TacticalAiController::new_with_level(0, 15);
    l15.decide(&raid_scene(7));
    assert!(l15.elite_raid_list().is_empty());
}

// ---- 12. what separates rank 16 from rank 20 ------------------------------------------

fn purchases(cmds: &[SimCommand]) -> (bool, bool) {
    let unit = cmds.iter().any(|c| {
        matches!(
            c,
            SimCommand::Produce { .. }
                | SimCommand::ProduceVariant { .. }
                | SimCommand::ProduceRetail { .. }
        )
    });
    let tech = cmds.iter().any(|c| {
        matches!(
            c,
            SimCommand::BuildStructure { .. }
                | SimCommand::ResearchFactionTech { .. }
                | SimCommand::ResearchBuildingTech { .. }
        )
    });
    (unit, tech)
}

#[test]
fn reinforcements_ordered_in_a_think_are_paid_before_its_purchase() {
    // BUG-159. A squad refilling at the HQ and a unit the bank covers by a hair: the sim
    // pays the reinforcement first, so the unit order would bounce. The macro counts it.
    for level in 16..=20u8 {
        let w = world(Faction::Soviet, Faction::Wehrmacht, 7);
        let (line_mp, _, _) = Unit::Role(SquadRole::LineInfantry).cost(&w.observe(0));
        for wounded in [false, true] {
            let mut ai = playing(level, Faction::Soviet, 0);
            let mut obs = w.observe(0);
            // A bank that buys nothing on the first think (the strategy is picked there).
            obs.resources = Resources {
                manpower: 0.0,
                munitions: 0.0,
                fuel: 0.0,
            };
            ai.decide(&obs);
            obs.tick += 80;
            obs.resources.manpower = line_mp + 22.0;
            if wounded {
                let mut sq = own(900, SquadRole::LineInfantry, obs.hq.0 + 3.0, obs.hq.1);
                sq.models = 2;
                sq.hp_ratio = 0.5;
                obs.own_squads.push(sq);
                obs.m85.refills.push(Refill {
                    squad: 900,
                    price: 25.0,
                });
            }
            let cmds = ai.decide(&obs);
            let reinforced = cmds
                .iter()
                .any(|c| matches!(c, SimCommand::Reinforce { squad_id: 900 }));
            let (unit, _) = purchases(&cmds);
            assert_eq!(reinforced, wounded, "L{level}: {cmds:?}");
            assert_eq!(unit, !wounded, "L{level} wounded {wounded}: {cmds:?}");
        }
    }
}

#[test]
fn a_victory_point_nobody_holds_outpulls_a_nearer_backfield_point() {
    let mut obs = bare_obs(Faction::Soviet);
    obs.hq = (-140.0, 0.0);
    obs.tick = 200;
    let (hx, hz) = obs.hq;
    let point = |id: u32, kind: PointKind, x: f32, z: f32, owner: Option<TeamId>| ObservedPoint {
        id,
        kind,
        x,
        z,
        owner_team: owner,
        capture_progress: 0.0,
        sector_id: 0,
    };
    let sq = own(1, SquadRole::LineInfantry, hx + 2.0, hz);
    obs.own_squads = vec![sq.clone()];
    // A strategic point 40 m to the side of the base, a victory point `d` metres ahead.
    let at = |d: f32| {
        let mut o = obs.clone();
        o.points = vec![
            point(1, PointKind::Strategic, hx, hz + 40.0, None),
            point(2, PointKind::Victory, hx + d, hz, None),
        ];
        o
    };
    let pick = |obs: &PlayerObservation, race: f32| {
        let mut st = AiM85::default();
        st.survey(obs);
        let wishes = Wishes {
            race,
            ..Wishes::default()
        };
        st.objective(obs, &sq, wishes, &LanePlan::default())
            .map(|p| p.id)
    };
    // Close by it is worth more to anybody, on the far side of the map to nobody.
    assert_eq!(pick(&at(60.0), 0.0), Some(2));
    // Between the two lie the flags that only somebody who runs for them sets out for.
    let race = |level: u8| EliteTuning::for_level(level).unwrap().vp_race_m;
    let far: Vec<f32> = (0..=60)
        .map(|k| 60.0 + 4.0 * k as f32)
        .filter(|d| pick(&at(*d), 0.0) == Some(1))
        .collect();
    let edge = far.first().copied().unwrap_or(280.0);
    let d = edge + 2.0;
    assert_eq!(pick(&at(d), 0.0), Some(1), "the nearer point wins at {d} m");
    for level in 17..=20u8 {
        assert_eq!(
            pick(&at(d), race(level)),
            Some(2),
            "L{level} took the backfield point first"
        );
    }
    // An own squad nearer and already close to the flag: it is theirs.
    let mut covered = at(d);
    covered
        .own_squads
        .push(own(2, SquadRole::LineInfantry, hx + d - 25.0, hz));
    assert_eq!(pick(&covered, race(20)), Some(1));
    // A held victory point is an ordinary objective again: no race bonus.
    let mut held = at(d);
    held.points[1].owner_team = Some(1);
    assert_eq!(pick(&held, race(20)), pick(&held, 0.0));
}

#[test]
fn wehrmacht_openings_reach_a_motor_pool_vehicle_before_battle_phase_three() {
    // BUG-163: a tank that needs Battle Phase 3 and a Tank Depot costs 395 fuel all told and
    // arrives after minute 19. Every Wehrmacht opening fields a Motor Pool vehicle first.
    for s in strategies_for(Faction::Wehrmacht) {
        let phase3 = s
            .opening
            .iter()
            .position(|x| *x == Step::R(FactionTech::BattlePhase3));
        let vehicle = s.opening.iter().position(|x| match x {
            Step::U(u) => {
                u.building(Faction::Wehrmacht) == BuildingKind::MotorPool
                    && u.cost(&bare_obs(Faction::Wehrmacht)).2 > 0.0
            }
            _ => false,
        });
        let v =
            vehicle.unwrap_or_else(|| panic!("{}: no Motor Pool vehicle in the opening", s.key));
        assert!(
            phase3.is_none_or(|p| v < p),
            "{}: Battle Phase 3 before the first vehicle",
            s.key
        );
        // Mainline infantry first: two grenadier squads before any team weapon.
        let first_team_weapon = s.opening.iter().position(|x| {
            matches!(x, Step::U(u) if matches!(u.role(), SquadRole::MachineGun | SquadRole::Mortar | SquadRole::AtGun | SquadRole::Sniper))
        });
        let grenadiers_before = s.opening[..first_team_weapon.unwrap_or(s.opening.len())]
            .iter()
            .filter(|x| matches!(x, Step::U(u) if u.role() == SquadRole::LineInfantry))
            .count();
        assert!(
            grenadiers_before >= 2,
            "{}: {grenadiers_before} grenadier squads before the first team weapon",
            s.key
        );
    }
}

#[test]
fn a_hurt_tank_in_its_base_stands_still_to_be_mended() {
    for level in 16..=20u8 {
        let mut obs = bare_obs(Faction::Wehrmacht);
        let mut tank = own(1, SquadRole::LightTank, obs.hq.0 + 23.0, obs.hq.1);
        tank.hp_ratio = 0.3;
        // Its engineer is busy 22 m further out.
        let mut engineer = own(2, SquadRole::Pioneer, obs.hq.0 + 45.0, obs.hq.1);
        engineer.idle = false;
        engineer.order = OrderKind::ConstructBuilding(77);
        obs.own_squads = vec![tank, engineer];
        let mut ai = elite(level);
        for _ in 0..8 {
            let cmds = ai.decide(&obs);
            assert!(
                orders_for(&cmds, 1).is_empty(),
                "L{level}: the hurt tank was sent about: {cmds:?}"
            );
            obs.tick += ai.skill().think_every_ticks;
        }
    }
}

/// BUG-198 (Red Ball Express, a Land Mattress): rocket artillery has no front armor to
/// keep on a threat, so the rank 16+ vehicle rule leaves it to the artillery rules.
#[test]
fn rocket_artillery_is_not_reverse_kited_like_a_tank() {
    for level in 16..=20u8 {
        let obs = tank_scene(SquadRole::RocketArtillery, 1.0, 20.0);
        let cmds = elite(level).decide(&obs);
        assert!(
            reverse_of(&cmds, 1).is_none(),
            "L{level} reverse-kited a rocket launcher: {cmds:?}"
        );
    }
}
