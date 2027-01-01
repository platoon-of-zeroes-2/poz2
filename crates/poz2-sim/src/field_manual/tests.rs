//! The sheets of every unit, on the offline tables and, where there is one, the installed game.

use super::*;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::duel_sim::{DuelSide, muster};

/// The offline table, and the install's where there is one.
fn databases() -> Vec<ArmyStatsDb> {
    [ArmyStatsDb::defaults()].into_iter().chain(live().map(|l| l.db)).collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.01 * b.abs().max(0.5)
}

#[test]
fn every_unit_is_of_some_class_and_every_army_has_all_of_them() {
    for stats in databases() {
        for army in Faction::all() {
            let units = army_units(&stats, army);
            for class in UnitClass::ALL {
                assert!(units.iter().any(|u| class.holds(u)), "{army:?}: no {class:?}");
            }
            for unit in &units {
                let classes = UnitClass::ALL.iter().filter(|c| c.holds(unit)).count();
                assert!((1..=2).contains(&classes), "{}: {classes}", unit.display_name);
            }
        }
    }
}

/// The figures are those of the squad that the simulation sends into a duel.
#[test]
fn a_sheet_is_the_squad_that_fights() {
    for stats in databases() {
        let targets = Targets::of(&stats);
        for (army, unit) in Faction::all().into_iter().flat_map(|army| army_units(&stats, army).into_iter().map(move |u| (army, u))) {
            // A gun on a site is manned by the crew its construction brings, and the offline
            // table's Soviet guns by six, whatever it says (`GameState::spawn_blueprint`).
            let crewed = unit.role.is_team_weapon() && army == Faction::Soviet;
            if stays_put(&unit) || crewed && unit.weapon.weapon_stem.is_empty() {
                continue;
            }
            let most = if army == Faction::Okw { 5 } else { 3 };
            for (vet, fallen) in [(0, 0), (most, u32::from(unit.models > 1))] {
                let side = DuelSide { vet, fallen, ..DuelSide::stock(army, unit.clone()) };
                let sq = muster(&stats, &side).unwrap();
                let it = sheet(&stats, &targets, army, &unit, Stance { vet, fallen, ..Stance::default() });
                let mods = sq.vet_mods();
                let figures = [
                    ("models", it.models as f32, sq.models as f32),
                    ("health", it.hp_per_model, sq.hp_per_model),
                    ("armor", it.armor.0, mods.armor(sq.armor_front)),
                    ("range", it.main.range_far, mods.weapon_range(sq.weapon.range_far)),
                    ("damage", it.main.damage, (sq.weapon.damage + mods.damage_add) * mods.damage_mult),
                ];
                for (what, says, is) in figures {
                    assert!(near(says, is), "{} vet {vet}: {what} {says}, not {is}", unit.retail_squad);
                }
            }
        }
    }
}

#[test]
fn a_curve_ends_where_the_last_weapon_does() {
    let stats = ArmyStatsDb::defaults();
    let targets = Targets::of(&stats);
    let rifles = stats.get_for_faction(Faction::Soviet, SquadRole::LineInfantry);
    let it = sheet(&stats, &targets, Faction::Soviet, rifles, Stance::default());
    let curve = it.curve(SOLDIER);
    assert_eq!((curve.len(), it.reach()), (CURVE_STEPS, rifles.weapon.range_far));
    assert!(curve.iter().all(|d| d.is_finite() && *d > 0.0) && curve[0] > curve[CURVE_STEPS - 1]);
    assert!(near(it.dps(SOLDIER, curve_distance(it.reach(), 20)), curve[20]));
}

#[test]
fn losses_cover_and_ranks_change_the_sheet() {
    let stats = ArmyStatsDb::defaults();
    let targets = Targets::of(&stats);
    let mut rifles = stats.get_for_faction(Faction::Soviet, SquadRole::LineInfantry).clone();
    let of = |unit: &UnitBlueprintStats, stance| sheet(&stats, &targets, Faction::Soviet, unit, stance);
    let whole = of(&rifles, Stance::default());
    let half = of(&rifles, Stance { fallen: 3, ..Stance::default() });
    assert_eq!((half.models, half.squad_hp), (3, whole.squad_hp / 2.0));
    assert!(near(half.dps(SOLDIER, 10.0), whole.dps(SOLDIER, 10.0) / 2.0));
    assert_eq!(of(&rifles, Stance { fallen: 99, ..Stance::default() }).models, 1, "somebody stands");

    let taken = |cover| {
        let it = of(&rifles, Stance { cover, ..Stance::default() });
        it.size * it.damage_taken
    };
    assert!(taken(DuelCover::Heavy) < taken(DuelCover::Light) && taken(DuelCover::Light) < taken(DuelCover::Open));
    let tank = stats.get_for_faction(Faction::Soviet, SquadRole::LightTank);
    let (open, wall) = (of(tank, Stance::default()), of(tank, Stance { cover: DuelCover::Heavy, ..Stance::default() }));
    assert_eq!((open.size, open.damage_taken), (wall.size, wall.damage_taken), "a hull takes no cover");

    let rank = VetRankModifiers { rank: 1, accuracy_mult: 1.5, received_accuracy_mult: 0.8, bonus_hp: 10.0, ..Default::default() };
    rifles.vet_ranks = vec![rank];
    let veteran = of(&rifles, Stance { vet: 1, ..Stance::default() });
    assert!(near(veteran.hp_per_model, whole.hp_per_model + 10.0) && near(veteran.size, whole.size * 0.8));
    assert!(veteran.dps(SOLDIER, 30.0) > whole.dps(SOLDIER, 30.0) * 1.2);
}
