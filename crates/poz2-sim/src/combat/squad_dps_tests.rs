//! Layer 3 firefights: the damage a second nine line and elite squads of the five armies deal
//! at their weapon's near, middle and far range, in the running sim, against what their weapon
//! files say and against what the Encyclopedia shows ([`fielded_dps_on_foot`]).
use crate::abilities::execution_audit_tests::{put, range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::combat::weapon_cycle::{fielded_band_distance, fielded_dps_on_foot, RetailWeaponCycle};
use crate::commanders::commander_cards_tests::each;
use crate::stats::WeaponStats;
use crate::*;

const SQUADS: [(&str, Faction); 9] = [
    ("conscript_squad_mp", Faction::Soviet),
    ("grenadier_squad_mp", Faction::Wehrmacht),
    ("riflemen_squad_mp", Faction::UsForces),
    ("volksgrenadier_squad_mp", Faction::Okw),
    ("tommy_squad_mp", Faction::British),
    ("panzer_grenadier_squad_mp", Faction::Wehrmacht),
    ("penal_battalion_mp", Faction::Soviet),
    ("shock_troops_mp", Faction::Soviet),
    ("obersoldaten_squad_mp", Faction::Okw),
];

/// Health no squad gets through in one tick.
const HP: f32 = 1.0e6;
const SECS: u32 = 100;
const SEEDS: u64 = 6;

/// What each man of a fresh squad fires: the weapons it is fielded with, then its own.
fn guns(bp: &stats::UnitBlueprintStats) -> Vec<(u32, WeaponStats)> {
    let mut out: Vec<(u32, WeaponStats)> =
        bp.spawn_weapons.iter().map(|s| (s.carriers, s.weapon.clone())).collect();
    let held: u32 = out.iter().map(|(n, _)| n).sum();
    out.push((bp.models.saturating_sub(held), bp.weapon.clone()));
    out.retain(|(n, _)| *n > 0);
    out
}

/// Damage a second of a `stem` squad standing in the open, `dist` m from men who cannot die.
fn in_the_sim(l: &Live, stem: &str, army: Faction, foe: &str, dist: f32) -> f32 {
    let mut dealt = 0.0;
    for seed in 0..SEEDS {
        let mut w = range_world(&l.db, army, 4100 + seed);
        let a = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).unwrap_or_else(|| panic!("{stem}"));
        let b = spawn(&mut w, l, 1, foe, 0.0, dist, std::f32::consts::PI).unwrap();
        for _ in 0..SECS * SIM_TICK_HZ {
            put(&mut w, a, 0.0, 0.0, 0.0);
            put(&mut w, b, 0.0, dist, std::f32::consts::PI);
            let t = w.squads.get_mut(&b).unwrap();
            t.hold_fire = true;
            t.hp_per_model = HP;
            t.model_hps.fill(HP);
            (t.suppression, t.suppression_status) = (0.0, SuppressionStatus::Normal);
            let full = HP * t.model_hps.len() as f32;
            w.step();
            dealt += full - w.squads[&b].model_hps.iter().sum::<f32>();
        }
    }
    dealt / (SECS * SEEDS as u32) as f32
}

#[test]
fn live_squads_deal_the_damage_their_files_and_the_encyclopedia_say() {
    let Some(l) = live() else { return };
    let cases: Vec<(&str, Faction, usize)> =
        SQUADS.iter().flat_map(|&(s, f)| (0..3).map(move |b| (s, f, b))).collect();
    let rows = each(&cases, |&(stem, army, band)| {
        let bp = l.db.retail_unit_blueprint(stem).unwrap_or_else(|| panic!("{stem}"));
        let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) { "conscript_squad_mp" } else { "grenadier_squad_mp" };
        let target = l.db.retail_unit_blueprint(foe).unwrap();
        // Just inside the band: a rifle's far band is the end of its range.
        let dist = (fielded_band_distance(&bp.weapon, band) - 0.5).max(3.0);
        let guns = guns(bp);
        let shown: f32 = guns
            .iter()
            .map(|(n, w)| *n as f32 * fielded_dps_on_foot(w, dist, target.target_size, target.armor_front))
            .sum();
        let sim = in_the_sim(&l, stem, army, foe, dist);
        let line = format!(
            "{stem:28} {:4} {dist:4.1} m: sim {sim:5.1} a second, files and Encyclopedia {shown:5.1} ({:+.0}%)",
            ["near", "mid", "far"][band],
            (sim / shown - 1.0) * 100.0
        );
        println!("{line}");
        // The Encyclopedia's figure is the file's own at the band itself.
        for (_, w) in &guns {
            let file = RetailWeaponCycle::decode(&l.vfs, &l.weapons[&w.weapon_stem]).unwrap();
            let shown = crate::combat::weapon_cycle::fielded_cyclic_dps(w, fielded_band_distance(w, band));
            let want = file.cyclic_dps(band);
            assert!((shown - want).abs() <= 0.01 * want.max(0.1), "{}: {shown} shown, {want} in its file", w.weapon_stem);
        }
        // One submachine gun hit a second and a half decides the PPSh's far figure.
        let slack = (0.10 * shown).max(0.2);
        ((sim - shown).abs() > slack).then_some(line)
    });
    let bad: Vec<String> = rows.into_iter().flatten().collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Bursts average the rounds their file fires, whatever fraction of a round that is.
#[test]
fn live_bursts_average_the_rounds_of_the_file() {
    let Some(l) = live() else { return };
    let mut fractional = 0;
    for (stem, _) in SQUADS {
        for (_, w) in guns(l.db.retail_unit_blueprint(stem).unwrap()) {
            for band in 0..3 {
                let dist = fielded_band_distance(&w, band);
                let want = w.burst_rounds_exact(dist, false);
                fractional += u32::from((want - want.round()).abs() > 0.05);
                let n = 1000;
                let got = (0..n).map(|i| w.rounds_this_burst(dist, false, (i as f32 + 0.5) / n as f32)).sum::<u32>();
                assert!((got as f32 / n as f32 - want).abs() < 2e-3, "{}: {got} in {n}, {want} each", w.weapon_stem);
            }
        }
    }
    assert!(fractional > 3, "{fractional}");
}
