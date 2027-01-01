//! The duel's own rules on the offline tables, and its fights on the installed game.

use std::sync::LazyLock;

use super::buffs::BuffSource;
use super::*;
use crate::abilities::execution_audit_tests::army_of;
use crate::combat::veterancy_and_ballistics_tests::{Live, live};
use crate::stats::VetRankModifiers;
use crate::SquadRole;

/// The installed game, read once for all of them.
fn game() -> Option<&'static Live> {
    static GAME: LazyLock<Option<Live>> = LazyLock::new(live);
    GAME.as_ref()
}

fn side(l: &Live, stem: &str) -> DuelSide {
    DuelSide::stock(army_of(&l.db, stem), l.blueprint(stem))
}

fn fight(l: &Live, a: &DuelSide, b: &DuelSide, range: DuelRange) -> DuelReport {
    let report = simulate(&l.db, &DuelSetup::new(a.clone(), b.clone(), range)).unwrap();
    let wins = report.sides[0].wins + report.sides[1].wins + report.draws;
    assert_eq!((wins, report.rounds.len()), (DEFAULT_SEEDS, DEFAULT_SEEDS as usize));
    report
}

fn rifles(army: Faction) -> DuelSide {
    DuelSide::stock(army, ArmyStatsDb::defaults().get_for_faction(army, SquadRole::LineInfantry).clone())
}

const AT_25: DuelRange = DuelRange::Fixed(25.0);

// ---- the offline tables --------------------------------------------------------------------

#[test]
fn the_same_duel_ends_the_same_on_any_number_of_threads() {
    let stats = ArmyStatsDb::defaults();
    let setup = DuelSetup::new(rifles(Faction::Soviet), rifles(Faction::Wehrmacht), DuelRange::ClosingIn);
    let go = AtomicBool::new(false);
    let one = simulate_with(&stats, &setup, &go, 1).unwrap();
    assert_eq!(one, simulate_with(&stats, &setup, &go, 4).unwrap());
    assert_eq!(one, simulate(&stats, &setup).unwrap());
    let mut ends: Vec<u32> = one.rounds.iter().map(|r| r.secs.to_bits()).collect();
    ends.sort_unstable();
    ends.dedup();
    assert!(ends.len() > 5, "the seeds fight the same fight: {:?}", one.rounds);
}

#[test]
fn neither_side_gains_from_being_named_first() {
    let stats = ArmyStatsDb::defaults();
    let (a, b) = (rifles(Faction::Soviet), rifles(Faction::Wehrmacht));
    let one = simulate(&stats, &DuelSetup::new(a.clone(), b.clone(), AT_25)).unwrap();
    let other = simulate(&stats, &DuelSetup::new(b, a.clone(), AT_25)).unwrap();
    assert_eq!((one.sides, one.draws, one.secs), ([other.sides[1], other.sides[0]], other.draws, other.secs));
    let mirror = simulate(&stats, &DuelSetup::new(a.clone(), a, AT_25)).unwrap();
    assert_eq!(mirror.sides[0].wins, mirror.sides[1].wins, "{:?}", mirror.sides);
}

#[test]
fn units_that_cannot_hurt_each_other_draw() {
    let stats = ArmyStatsDb::defaults();
    let mut idle = rifles(Faction::Soviet);
    idle.squad.weapon.damage = 0.0;
    idle.squad.spawn_weapons.clear();
    let mut setup = DuelSetup::new(idle.clone(), idle, AT_25);
    let report = simulate(&stats, &setup).unwrap();
    assert_eq!(report.draws, DEFAULT_SEEDS);
    assert!(report.secs <= STALEMATE_SECS + 1.0, "{} s", report.secs);
    assert_eq!((report.winner(), report.extremes()), (None, None));
    // Neither does one that is cut short.
    setup.sides = [rifles(Faction::Soviet), rifles(Faction::Wehrmacht)];
    setup.max_secs = 1.0;
    assert_eq!(simulate(&stats, &setup).unwrap().draws, DEFAULT_SEEDS);
}

#[test]
fn a_duel_can_be_given_up() {
    let setup = DuelSetup::new(rifles(Faction::Soviet), rifles(Faction::Wehrmacht), AT_25);
    assert_eq!(simulate_until(&ArmyStatsDb::defaults(), &setup, &AtomicBool::new(true)), Err(DuelError::Cancelled));
}

#[test]
fn a_duel_has_as_many_fights_as_it_is_asked_for() {
    let mut setup = DuelSetup::new(rifles(Faction::Soviet), rifles(Faction::Wehrmacht), AT_25);
    for seeds in [1, 7] {
        setup.seeds = seeds;
        assert_eq!(simulate(&ArmyStatsDb::defaults(), &setup).unwrap().rounds.len(), seeds as usize);
    }
}

// ---- the installed game --------------------------------------------------------------------

#[test]
fn live_shock_troops_rule_up_close_and_grenadiers_far_off() {
    let Some(l) = game() else { return };
    let (shocks, grens) = (side(l, "shock_troops_mp"), side(l, "grenadier_squad_mp"));
    let near = fight(l, &shocks, &grens, DuelRange::Fixed(5.0));
    let far = fight(l, &shocks, &grens, DuelRange::Fixed(35.0));
    assert!(near.sides[0].wins >= 17, "at 5 m: {:?}", near.sides);
    assert!(far.sides[1].wins >= 17, "at 35 m: {:?}", far.sides);
    assert!(near.secs < far.secs);
    // They walk up to where they are strong.
    let closing = fight(l, &shocks, &grens, DuelRange::ClosingIn);
    assert!(closing.sides[0].wins >= 15, "closing in: {:?}", closing.sides);
}

#[test]
fn live_submachine_guns_win_conscripts_the_near_ground() {
    let Some(l) = game() else { return };
    let (stock, mut assault) = (side(l, "conscript_squad_mp"), side(l, "conscript_squad_mp"));
    assault.upgrades = vec!["conscript_assault_package_ingame".into()];
    let report = fight(l, &assault, &stock, DuelRange::Fixed(10.0));
    assert!(report.sides[0].wins >= 15, "{:?}", report.sides);
}

#[test]
fn live_cover_veterancy_and_numbers_decide_an_even_fight() {
    let Some(l) = game() else { return };
    let stock = side(l, "grenadier_squad_mp");
    let sides = [
        ("heavy cover", DuelSide { cover: DuelCover::Heavy, ..stock.clone() }),
        ("a house", DuelSide { cover: DuelCover::Building, ..stock.clone() }),
        ("veterancy", DuelSide { vet: 3, ..stock.clone() }),
    ];
    for (what, better) in sides {
        let report = fight(l, &better, &stock, AT_25);
        assert!(report.sides[0].wins >= 15, "{what}: {:?}", report.sides);
    }
    let thinned = DuelSide { fallen: 2, ..stock.clone() };
    let report = fight(l, &thinned, &stock, AT_25);
    assert!(report.sides[1].wins >= 17, "two men short: {:?}", report.sides);
    assert_eq!((report.sides[0].models, report.sides[1].models), (2, 4));
}

#[test]
fn live_armor_is_a_matter_of_penetration() {
    let Some(l) = game() else { return };
    let share = |report: &DuelReport, at: usize| report.sides[at].penetrations / report.sides[at].hits.max(1.0);
    let t34 = side(l, "t_34_76_squad_mp");
    let (light, heavy) = (side(l, "panzer_iv_squad_mp"), side(l, "tiger_squad_mp"));
    // Seen without the hull machine guns, whose rounds never go through either.
    let on_p4 = fight(l, &t34, &light, AT_25);
    let on_tiger = fight(l, &t34, &heavy, AT_25);
    assert!(on_tiger.sides[1].wins >= 19 && on_tiger.sides[1].wins >= on_p4.sides[1].wins, "{:?}", on_tiger.sides);
    assert!(share(&on_tiger, 0) < share(&on_p4, 0), "{:?} / {:?}", on_tiger.sides[0], on_p4.sides[0]);
    // The Tiger's gun goes through a T-34 nearly every time.
    assert!(on_tiger.sides[1].penetrations >= 3.0, "{:?}", on_tiger.sides[1]);
    let gun = fight(l, &side(l, "m1942_zis-3_76mm_at_gun_squad_mp"), &light, DuelRange::Fixed(50.0));
    assert!(gun.sides[0].wins >= 18 && gun.sides[0].penetrations >= 3.0, "{:?}", gun.sides);
}

#[test]
fn live_a_machine_gun_pins_what_walks_at_it() {
    let Some(l) = game() else { return };
    let report = fight(l, &side(l, "mg42_heavy_machine_gun_squad_mp"), &side(l, "conscript_squad_mp"), DuelRange::ClosingIn);
    assert!(report.sides[1].pinned >= 10 && report.sides[1].peak_suppression >= 1.0, "{:?}", report.sides);
    assert_eq!(report.sides[0].suppressed, 0);
}

#[test]
fn live_small_arms_and_an_unarmed_truck_end_in_a_draw() {
    let Some(l) = game() else { return };
    let ambulance = side(l, "dodge_wc51_ambulance_squad_mp");
    let report = fight(l, &ambulance, &ambulance, AT_25);
    assert_eq!(report.draws, DEFAULT_SEEDS, "{:?}", report.sides);
    // Out of everybody's reach.
    let far = fight(l, &side(l, "conscript_squad_mp"), &side(l, "grenadier_squad_mp"), DuelRange::Fixed(50.0));
    assert_eq!((far.draws, far.sides[0].shots, far.sides[1].shots), (DEFAULT_SEEDS, 0.0, 0.0));
}

#[test]
fn live_a_unit_on_the_move_shoots_worse_or_not_at_all() {
    let Some(l) = game() else { return };
    let (grens, cons) = (side(l, "grenadier_squad_mp"), side(l, "conscript_squad_mp"));
    let still = fight(l, &grens, &cons, AT_25);
    let moving = fight(l, &DuelSide { moving: true, ..grens }, &cons, AT_25);
    assert!(moving.sides[0].wins < still.sides[0].wins, "{:?} / {:?}", moving.sides, still.sides);
    let mg = DuelSide { moving: true, ..side(l, "mg42_heavy_machine_gun_squad_mp") };
    assert_eq!(fight(l, &mg, &cons, AT_25).sides[0].wins, 0);
}

#[test]
fn live_a_vehicle_has_no_place_in_a_house() {
    let Some(l) = game() else { return };
    let tank = DuelSide { cover: DuelCover::Building, ..side(l, "tiger_squad_mp") };
    let setup = DuelSetup::new(side(l, "conscript_squad_mp"), tank, AT_25);
    assert_eq!(simulate(&l.db, &setup), Err(DuelError::NoRoom(1)));
}

#[test]
fn live_every_range_keeps_its_distance() {
    let Some(l) = game() else { return };
    let plain = side(l, "grenadier_squad_mp");
    for moving in [false, true] {
        for cover in [DuelCover::Open, DuelCover::Building] {
            let a = DuelSide { moving, ..side(l, "conscript_squad_mp") };
            let b = DuelSide { cover, ..plain.clone() };
            for metres in [5.0f32, 25.0] {
                let stage = Stage::build(&l.db, &DuelSetup::new(a.clone(), b.clone(), DuelRange::Fixed(metres)), false).unwrap();
                let mut w = stage.world.clone();
                let apart = |w: &SimWorld| {
                    let [a, b] = stage.ids.map(|id| w.squads.get(&id).map(|s| (s.x, s.z)));
                    Some(dist_sq(a?.0, a?.1, b?.0, b?.1).sqrt())
                };
                let start = apart(&w).unwrap();
                let wall = if cover == DuelCover::Building { 12.0 } else { metres };
                assert!(start > metres - 0.1 && start < metres.max(wall), "{cover:?} {metres} m: {start}");
                for ran in 0..80 {
                    stage.lead(&mut w, ran);
                    w.step();
                    stage.hold_range(&mut w);
                    let Some(now) = apart(&w) else { break };
                    assert!((now - start).abs() < 0.05, "{cover:?} moving {moving} {metres} m: {now}");
                }
            }
        }
    }
}

// ---- the buffs -----------------------------------------------------------------------------

/// Every squad blueprint the game fields, with its army.
fn fielded(l: &Live) -> Vec<DuelSide> {
    let mut stems: Vec<&String> = l.db.squad_kits.keys().collect();
    stems.sort();
    stems.into_iter().filter_map(|stem| Some(DuelSide::stock(army_of(&l.db, stem), l.try_blueprint(stem)?))).collect()
}

fn names(list: &[BuffOption]) -> Vec<&str> {
    list.iter().map(|b| b.name.as_str()).collect()
}

#[test]
fn live_the_named_buffs_are_offered_where_the_game_has_them() {
    let Some(l) = game() else { return };
    let own = |stem: &str| own_buffs(&l.db, &l.blueprint(stem)).into_iter().map(|b| b.key).collect::<Vec<_>>();
    for (stem, ability) in [
        ("paratrooper_squad_mp", "paratrooper_assault_move_test_mp"),
        ("conscript_squad_mp", "conscript_oorah_mp"),
        ("tommy_squad_raid_mp", "tommy_sprint_mp"),
        ("panzer_iv_squad_mp", "panzer_panther_tiger_ostwind_blitzkrieg_mp"),
        ("tiger_squad_mp", "panther_tiger_blitzkrieg_mp"),
        ("guards_troops_mp", "guard_hit_the_dirt_mp"),
    ] {
        assert!(own(stem).iter().any(|k| k == ability), "{stem}: {:?}", own(stem));
    }
    let outside = |stem: &str| outside_buffs(&l.db, army_of(&l.db, stem), &l.blueprint(stem));
    for (stem, keys) in [
        ("volksgrenadier_squad_mp", &["army:for_the_father_land", "army:valiant_assault"][..]),
        ("conscript_squad_mp", &["army:for_mother_russia", "army:soviet_commissar_inspire", "commissar_hold_the_line"]),
        ("panzer_iv_squad_mp", &["army:command_tank_defensive_mp"]),
        ("tommy_squad_mp", &["army:british_hold_the_line", "army:command_vehicle"]),
    ] {
        let has = outside(stem);
        for key in keys {
            assert!(has.iter().any(|b| b.key == *key), "{stem} lacks {key}: {:?}", names(&has));
        }
    }
    // Nobody is offered another army's order, nor one that does nothing in a fight.
    assert!(outside("conscript_squad_mp").iter().all(|b| b.key != "army:for_the_father_land" && b.key != "army:rapid_advance"));
}

/// The modifiers that the running effects leave on `sq`, body included, against `base`.
fn changed(sq: &Squad, base: &Squad) -> Vec<(&'static str, f32)> {
    let (m, n) = (sq.vet_mods(), base.vet_mods());
    vec![
        ("accuracy", m.accuracy_mult / n.accuracy_mult),
        ("received accuracy", m.received_accuracy_mult / n.received_accuracy_mult),
        ("received damage", m.received_damage_mult / n.received_damage_mult),
        ("cooldown", m.cooldown_mult / n.cooldown_mult),
        ("reload", m.reload_mult / n.reload_mult),
        ("damage", m.damage_mult / n.damage_mult),
        ("penetration", m.penetration_mult / n.penetration_mult),
        ("more penetration", m.live.penetration_add - n.live.penetration_add),
        ("range", m.range_mult / n.range_mult),
        ("more range", m.range_add - n.range_add),
        ("suppression", m.suppression_mult / n.suppression_mult),
        ("more suppression", m.live.suppression_add - n.live.suppression_add),
        ("burst", m.burst_length_mult / n.burst_length_mult),
        ("received suppression", m.live.received_suppression_mult / n.live.received_suppression_mult),
        ("armor", sq.armor_front),
        ("speed", sq.speed + m.live.speed_add - n.live.speed_add),
        ("health", sq.hp_per_model / base.hp_per_model),
    ]
}

fn told(m: &VetRankModifiers, base: &Squad) -> Vec<f32> {
    vec![
        m.accuracy_mult,
        m.received_accuracy_mult,
        m.received_damage_mult,
        m.cooldown_mult,
        m.reload_mult,
        m.damage_mult,
        m.penetration_mult,
        m.live.penetration_add,
        m.range_mult,
        m.range_add,
        m.suppression_mult,
        m.live.suppression_add,
        m.burst_length_mult,
        m.live.received_suppression_mult,
        m.armor(base.armor_front),
        base.speed * m.speed_mult + m.live.speed_add,
        m.max_hp_mult,
    ]
}

/// What the card says a buff does is what the simulation does, for every buff of every squad.
#[test]
fn live_every_buff_does_what_its_figures_say() {
    let Some(l) = game() else { return };
    let (mut tried, mut wrong) = (0, Vec::new());
    for stock in fielded(l) {
        let own = own_buffs(&l.db, &stock.squad);
        let all: Vec<BuffOption> = own.into_iter().chain(outside_buffs(&l.db, stock.army, &stock.squad)).collect();
        if all.is_empty() {
            continue;
        }
        let vet = 5;
        let base = muster(&l.db, &DuelSide { vet, ..stock.clone() }).unwrap();
        for buff in &all {
            let on = muster(&l.db, &DuelSide { vet, buffs: vec![buff.key.clone()], ..stock.clone() }).unwrap();
            tried += 1;
            // What waits for a lull is not in the figures, but the squad starts calm.
            let mut mods = buff.mods(base.vet_level);
            for calm in buff.parts.iter().filter(|p| p.calm) {
                mods.combine(&calm.mods);
            }
            for ((what, is), says) in changed(&on, &base).into_iter().zip(told(&mods, &base)) {
                // The Guards' stance and the received suppression of a kit are kept elsewhere.
                if (is - says).abs() > 0.01 * says.abs().max(1.0) && !is_firing_positions_key(&buff.key) {
                    wrong.push(format!("{} {}: {what} {is}, not {says}", stock.squad.retail_squad, buff.key));
                }
            }
            if let Some(gun) = buff.gun(base.vet_level) {
                assert_eq!(on.weapon.weapon_stem, gun, "{} {}", stock.squad.retail_squad, buff.key);
            }
            assert!(!buff.name.is_empty() && buff.source != BuffSource::Squad(String::new()), "{buff:?}");
        }
    }
    assert!(tried > 300, "only {tried} buffs");
    assert!(wrong.is_empty(), "{} of {tried}:\n{}", wrong.len(), wrong[..wrong.len().min(30)].join("\n"));
}

#[test]
fn live_a_buff_turns_an_even_fight() {
    let Some(l) = game() else { return };
    for (stem, key, range) in [
        ("volksgrenadier_squad_mp", "army:for_the_father_land", AT_25),
        ("conscript_squad_mp", "army:for_mother_russia", AT_25),
        ("conscript_squad_mp", "commissar_hold_the_line", AT_25),
    ] {
        let stock = side(l, stem);
        let buffed = DuelSide { buffs: vec![key.into()], ..stock.clone() };
        let report = fight(l, &buffed, &stock, range);
        assert!(report.sides[0].wins >= 13, "{key}: {:?}", report.sides);
    }
}

#[test]
#[ignore = "prints every buff"]
fn live_report_buffs() {
    let Some(l) = game() else { return };
    for stem in [
        "grenadier_squad_mp", "panzer_iv_squad_mp", "mg42_heavy_machine_gun_squad_mp", "conscript_squad_mp", "guards_troops_mp",
        "t_34_76_squad_mp", "riflemen_squad_mp", "paratrooper_squad_mp", "m4a3_sherman_squad_mp", "tommy_squad_mp",
        "cromwell_mk4_75mm_squad_mp", "volksgrenadier_squad_mp", "panther_ausf_g_squad_mp",
    ] {
        let Some(squad) = l.try_blueprint(stem) else { continue };
        for b in own_buffs(&l.db, &squad).iter().chain(&outside_buffs(&l.db, army_of(&l.db, stem), &squad)) {
            println!("{stem}: {} | {} | {:?} | {} s | vet {} | {:?} | still {} | icon {}", b.key, b.name, b.source, b.secs, b.vet, b.gates, b.still, b.icon);
        }
    }
}

#[test]
#[ignore = "prints timings"]
fn live_report_duels() {
    let Some(l) = game() else { return };
    for (a, b) in [
        ("shock_troops_mp", "grenadier_squad_mp"),
        ("conscript_squad_mp", "grenadier_squad_mp"),
        ("t_34_76_squad_mp", "panzer_iv_squad_mp"),
        ("m1942_zis-3_76mm_at_gun_squad_mp", "panzer_iv_squad_mp"),
        ("m1910_maxim_heavy_machine_gun_squad_mp", "grenadier_squad_mp"),
    ] {
        for range in DuelRange::PRESETS {
            let setup = DuelSetup::new(side(l, a), side(l, b), range);
            let clock = std::time::Instant::now();
            let report = simulate_with(&l.db, &setup, &AtomicBool::new(false), 1).unwrap();
            let one = clock.elapsed().as_millis();
            let clock = std::time::Instant::now();
            simulate(&l.db, &setup).unwrap();
            let [x, y] = report.sides;
            println!(
                "{a} v {b} {range:?}: {} - {} ({} draws), {:.0} s, left {:.1} / {:.1}; {one} ms on one thread, {} ms shared out",
                x.wins, y.wins, report.draws, report.secs, x.models_left, y.models_left, clock.elapsed().as_millis()
            );
        }
    }
}
