//! The roster of generals, who a saved id stands for, and what a persona does to the AI.
use std::collections::BTreeSet;

use super::*;
use crate::ai::TacticalAiController;
use crate::ai_ladder::strategies_for;
use crate::{ArmyStatsDb, MatchSetup, PlayerController, RetailCommander, SimWorld};

const SEEDS: std::ops::Range<u64> = 0..200;

#[test]
fn every_army_has_a_full_roster_of_distinct_generals() {
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for faction in Faction::all() {
        let all = personas_for(faction);
        assert!(all.len() >= 4, "{faction:?}");
        let styles: BTreeSet<&str> = all.iter().map(|p| p.style).collect();
        assert_eq!(styles.len(), all.len(), "{faction:?}: no two play alike");
        for p in all {
            assert_eq!(p.faction, faction, "{}", p.id);
            assert!(ids.insert(p.id) && names.insert(p.name), "{} twice", p.id);
            assert!(is_general_id(p.id) && p.id != RANDOM_GENERAL_ID);
            assert_eq!(by_id(p.id), Some(p));
            assert!(p.title.ends_with(p.name), "{}", p.title);
            // Badges cut names at 14 characters; the fonts of the lobby are ASCII.
            assert!(p.name.chars().count() <= 14, "{}", p.name);
            assert!(p.row_label().chars().count() <= 48, "{}", p.row_label());
            assert!(p.tooltip.chars().count() <= 90, "{}: {}", p.id, p.tooltip.len());
            assert!(!p.tooltip.contains('\n'));
            for text in [p.name, p.title, p.style, p.tooltip] {
                assert!(text.is_ascii() && !text.trim().is_empty(), "{text}");
            }
            let b = p.bias;
            for v in [b.aggression, b.flanking, b.artillery, b.emplacements, b.armor] {
                assert!((0.0..=1.0).contains(&v), "{}", p.id);
            }
        }
    }
    assert_eq!(all_personas().count(), ids.len());
}

/// A misspelt strategy or a commander of another army would silently do nothing.
#[test]
fn every_general_brings_a_real_commander_and_real_build_orders() {
    for p in all_personas() {
        let commander = RetailCommander::by_server_id(p.commander)
            .unwrap_or_else(|| panic!("{}: commander {}", p.id, p.commander));
        assert_eq!(commander.faction, p.faction, "{}", p.id);
        assert!(!p.builds.is_empty());
        for (key, weight) in p.builds {
            assert!(*weight > 0);
            assert!(
                strategies_for(p.faction).iter().any(|s| s.key == *key),
                "{}: no strategy {key}",
                p.id
            );
        }
        let thrown: BTreeSet<_> = SEEDS.filter_map(|seed| p.pick_build(seed, 1)).collect();
        assert_eq!(thrown.len(), p.builds.len(), "{}: every build comes up", p.id);
    }
}

#[test]
fn a_replay_opening_always_maps_to_the_same_general_of_its_army() {
    for faction in Faction::all() {
        let mut seen = BTreeSet::new();
        for n in 0..60 {
            let id = format!("somebody_{n}__{faction:?}__0");
            let general = from_legacy_id(&id, faction);
            assert_eq!(general.faction, faction);
            assert_eq!(for_seat(&id, faction, 1, 0), Some(general));
            assert_eq!(for_seat(&id, faction, 99, 3), Some(general), "whatever the match");
            seen.insert(general.id);
        }
        assert_eq!(seen.len(), personas_for(faction).len(), "all of them stand in");
    }
    // Pinned: a change of the hash would hand saved lobbies another general.
    let stand_in = |id, faction| from_legacy_id(id, faction).id;
    assert_eq!(stand_in("builtin:soviet:penal-m3a1", Faction::Soviet), "general:soviet:rokossovsky");
    assert_eq!(stand_in("builtin:german:grenadier", Faction::Wehrmacht), "general:german:kesselring");
}

#[test]
fn a_general_only_leads_their_own_army() {
    assert_eq!(for_seat("general:aef:patton", Faction::UsForces, 5, 0).unwrap().name, "Patton");
    assert_eq!(for_seat("general:aef:patton", Faction::Okw, 5, 0), None);
    assert_eq!(for_seat("general:aef:nobody", Faction::UsForces, 5, 0), None);
}

#[test]
fn random_generals_follow_the_seed_and_do_not_repeat_on_an_army() {
    let faction = Faction::Soviet;
    let seats: Vec<_> = (0..4).map(|p| (p, faction, RANDOM_GENERAL_ID)).collect();
    let mut first = BTreeSet::new();
    for seed in SEEDS {
        let out = resolve_seats(&seats, seed);
        assert_eq!(out, resolve_seats(&seats, seed));
        let ids: BTreeSet<_> = out.values().map(|p| p.id).collect();
        assert_eq!(ids.len(), 4, "seed {seed}");
        first.insert(out[&0].id);
    }
    assert_eq!(first.len(), personas_for(faction).len(), "everybody gets a turn");

    // A picked general stays with whoever picked them; an unfit id is the Standard AI.
    for seed in SEEDS {
        let out = resolve_seats(
            &[
                (1, faction, RANDOM_GENERAL_ID),
                (2, faction, "general:soviet:zhukov"),
                (3, faction, "general:aef:patton"),
                (4, Faction::British, RANDOM_GENERAL_ID),
            ],
            seed,
        );
        assert_eq!(out[&2].name, "Zhukov");
        assert_ne!(out[&1].name, "Zhukov");
        assert!(!out.contains_key(&3));
        assert_eq!(out[&4].faction, Faction::British);
    }
}

#[test]
fn a_persona_leans_the_controller_and_survives_a_level_change() {
    let ai = |level: u8| TacticalAiController::new_with_level(0, level);
    let general = |name: &str| all_personas().find(|p| p.name == name).unwrap();
    let plain = ai(18);
    assert!(plain.persona().is_none());

    let ridgway = ai(18).with_persona(general("Ridgway"), 7, 0);
    assert_eq!(ridgway.persona().unwrap().name, "Ridgway");
    assert_eq!(ridgway.m86.commander, Some(254449));
    assert!(ridgway.m86.strategy.is_some_and(|k| k.starts_with("usf-")));
    let (a, b) = (plain.elite_tuning().unwrap(), ridgway.elite_tuning().unwrap());
    assert_eq!(b.raiders, a.raiders + 1);
    // A gun has two sides: a third flanker has none left to take (it panicked the AI).
    for level in 16..=20 {
        let bold = ai(level).with_persona(general("Ridgway"), 7, 0).elite_tuning().unwrap();
        assert_eq!(bold.flankers, 2, "rank {level}");
    }
    assert_eq!(b.dodge_reaction_ticks, a.dodge_reaction_ticks, "no better hands");
    let up = ridgway.with_level(20);
    let top = ai(20).elite_tuning().unwrap();
    assert_eq!(up.elite_tuning().unwrap().raiders, top.raiders + 1);
    assert_eq!(up.level().get(), 20);

    // Below rank 16 there are no strategies, and nothing to break.
    let low = ai(8).with_persona(general("Kesselring"), 7, 1);
    assert!(low.elite_tuning().is_none());
    assert_eq!(low.level().get(), 8);
}

#[test]
fn biases_pull_apart_and_a_middling_general_plays_like_the_standard_ai() {
    let general = |name: &str| all_personas().find(|p| p.name == name).unwrap();
    let (patton, monty, slim) = (general("Patton"), general("Montgomery"), general("Slim"));
    assert!(patton.push_caution() < 1.0 && monty.push_caution() > 1.0);
    assert!(patton.aggression(0.85) > monty.aggression(0.85));
    assert!((slim.push_caution() - 1.0).abs() < 0.02);
    assert_eq!((slim.field_cap(3), slim.extra_flankers()), (3, 0));
    assert_eq!(general("Chuikov").field_cap(3), 4);
    assert_eq!(patton.field_cap(3), 2);
    assert_eq!(patton.field_cap(1), 1, "never none at all");

    let line = |n: usize| move |r: SquadRole| if r == SquadRole::LineInfantry { n } else { 0 };
    assert!(slim.wishes(line(6)).is_empty());
    assert_eq!(general("Konev").wishes(line(1)), [], "riflemen come first");
    assert_eq!(general("Konev").wishes(line(3)), [(SquadRole::Mortar, false)]);
    assert_eq!(general("Guderian").wishes(line(3)), [(SquadRole::LightTank, false)]);
    let dug_in: Vec<_> = general("Kesselring").wishes(line(3)).iter().map(|w| w.0).collect();
    assert_eq!(dug_in, [SquadRole::MachineGun, SquadRole::Mortar]);
}

fn play(soviet: &str, german: &str, seed: u64, ticks: u32) -> SimWorld {
    let players = vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)];
    let map = crate::gameplay_tests::test_map(false);
    let setup = MatchSetup { seed, players };
    let mut w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &setup);
    let mut ais: Vec<TacticalAiController> = [soviet, german]
        .iter()
        .zip(0u8..)
        .map(|(id, p)| {
            let ai = TacticalAiController::new_with_level(p, 18).with_strategy_seed(seed);
            match by_id(id) {
                Some(general) => ai.with_persona(general, seed, p),
                None => ai,
            }
        })
        .collect();
    for _ in 0..ticks {
        let orders: Vec<_> = ais
            .iter_mut()
            .zip(0u8..)
            .filter(|(ai, _)| ai.thinks_at(w.tick))
            .map(|(ai, p)| (p, ai.decide(&w.observe(p))))
            .collect();
        for (p, cmds) in orders {
            w.apply_commands(p, &cmds);
        }
        w.step();
    }
    for (ai, id) in ais.iter().zip([soviet, german]) {
        if let Some(general) = by_id(id) {
            let key = ai.strategy().expect("a strategy").key;
            assert!(general.builds.iter().any(|b| b.0 == key), "{id} plays {key}");
        }
    }
    w
}

/// Live: the same generals and seed play the same match, other generals another one, and
/// they field armies and lock in the commander they are known for.
#[test]
fn generals_play_a_deterministic_match_with_their_own_commander() {
    let ticks = 8 * 300;
    let duel = || play("general:soviet:konev", "general:german:guderian", 14, ticks);
    let (a, b) = (duel(), duel());
    assert_eq!(a.state_hash(), b.state_hash());
    let other = play("general:soviet:rokossovsky", "general:german:kesselring", 14, ticks);
    assert_ne!(a.state_hash(), other.state_hash());
    for (w, ids) in [
        (&a, ["general:soviet:konev", "general:german:guderian"]),
        (&other, ["general:soviet:rokossovsky", "general:german:kesselring"]),
    ] {
        for (p, id) in w.players.iter().zip(ids) {
            let general = by_id(id).unwrap();
            assert_eq!(p.active_retail_commander, Some(general.commander), "{id}");
            let squads = w.squads.values().filter(|s| s.owner == p.id).count();
            // Two to six are standing after five minutes of fighting, by the seed.
            assert!(squads >= 2, "{id} fields {squads} squads");
        }
    }
}

/// A table to read: every general, and the Standard AI in the same seat with the same seeds,
/// against the Standard AI of each army, twenty minutes on Langres, all at rank 18. Matches
/// won, drawn (25 victory points or less apart) and lost, and the mean lead.
///
/// `cargo test --release -p poz2-sim --lib live_general_table -- --ignored --nocapture`,
/// with `GENERAL=Ridgway` for one of them.
#[test]
#[ignore = "a table: 900 matches, some minutes in a release build"]
fn live_general_table() {
    use std::sync::{Mutex, atomic::AtomicUsize, atomic::Ordering};
    const LEVEL: u8 = 18;
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let only = std::env::var("GENERAL").ok();
    let mut matches = Vec::new();
    for faction in Faction::all() {
        for general in std::iter::once(None).chain(personas_for(faction).iter().map(Some)) {
            if only.as_ref().is_some_and(|name| general.is_none_or(|g| g.name != name.as_str())) {
                continue;
            }
            for (n, foe) in (0u64..).zip(Faction::all()) {
                for seed in 0..3 {
                    matches.extend([0u8, 1].map(|side| (faction, general, foe, side, 97 * seed + n)));
                }
            }
        }
    }
    let next = AtomicUsize::new(0);
    let table: Mutex<BTreeMap<String, Vec<i64>>> = Mutex::default();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().saturating_sub(4));
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                while let Some(&(faction, general, foe, side, seed)) =
                    matches.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let army = |i: usize| if i == usize::from(side) { faction } else { foe };
                    let live_world = crate::movement::infantry_gait_tests::live_world;
                    let mut w = live_world(&lv, "langres", 9000 + seed, army);
                    let mut ais: Vec<TacticalAiController> = (0..2u8)
                        .map(|p| {
                            let ai = TacticalAiController::new_with_level(p, LEVEL)
                                .with_strategy_seed(9000 + seed);
                            let ai = match general.filter(|_| p == side) {
                                Some(g) => ai.with_persona(g, seed, p),
                                None => ai,
                            };
                            crate::match_play::match_metrics::ai_with_terrain(ai, &w)
                        })
                        .collect();
                    for _ in 0..(20 * 60 * crate::SIM_TICK_HZ) {
                        for (p, ai) in (0u8..).zip(&mut ais) {
                            if ai.thinks_at(w.tick) {
                                let cmds = ai.decide(&w.observe(p));
                                w.apply_commands(p, &cmds);
                            }
                        }
                        w.step();
                        if w.winner_team.is_some() {
                            break;
                        }
                    }
                    let end = w.observe(side);
                    let lead = i64::from(end.own_vp) - i64::from(end.enemy_vp);
                    let name = general.map_or("- Standard AI", |g| g.name);
                    let row = format!("{:<12} {name}", format!("{faction:?}"));
                    table.lock().unwrap().entry(row).or_default().push(lead);
                }
            });
        }
    });
    for (row, leads) in table.into_inner().unwrap() {
        let won = leads.iter().filter(|l| **l > 25).count();
        let lost = leads.iter().filter(|l| **l < -25).count();
        let mean = leads.iter().sum::<i64>() / leads.len() as i64;
        println!("{row:<30} {won:>2}-{}-{lost:<2} {mean:>+5}", leads.len() - won - lost);
    }
}
