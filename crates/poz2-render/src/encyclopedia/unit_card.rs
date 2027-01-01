//! What a unit card says about a unit, as numbers and words, before anything is drawn.

use poz2_sim::combat::weapon_cycle::{fielded_band_distance, fielded_dps_against, fielded_dps_on_foot, fielded_dps_on_the_move};
use poz2_sim::penetration_ratio;
use poz2_sim::stats::{ArmyStatsDb, UnitBlueprintStats, WeaponStats};

use super::catalog::army_units;
use super::loadout::{Cover, Fielded, executes_below, health_line, weapon_name};
use super::{ARMIES, ArmorClass, number, one_line};

pub(super) const BANDS: [&str; 3] = ["Near", "Mid", "Far"];

pub(super) fn median(mut values: Vec<f32>) -> Option<f32> {
    values.retain(|v| v.is_finite());
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied()
}

/// What the weapons are measured against: the medians of the loaded data.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Targets {
    /// `(class, front armor)`.
    pub(super) armor: Vec<(ArmorClass, f32)>,
    /// `(size, front armor)` of a medium tank.
    pub(super) tank: Option<(f32, f32)>,
    /// What light cover, heavy cover and a building leave of the hits and of their damage: the
    /// `cover_table` of the weapons that squads on foot carry.
    cover: Option<[(f32, f32); 3]>,
}

impl Targets {
    pub(crate) fn of(stats: &ArmyStatsDb) -> Self {
        let units: Vec<_> = ARMIES.iter().flat_map(|(army, _)| army_units(stats, *army)).collect();
        let of = |class: ArmorClass, value: fn(&UnitBlueprintStats) -> f32| {
            median(units.iter().filter(|u| ArmorClass::of(u) == Some(class)).map(value).collect())
        };
        let armor = ArmorClass::ALL.into_iter().filter_map(|c| Some((c, of(c, |u| u.armor_front)?))).collect();
        let tank = of(ArmorClass::Medium, |u| u.target_size).zip(of(ArmorClass::Medium, |u| u.armor_front));
        let rifles = || units.iter().filter(|u| !u.role.is_vehicle() && !u.role.is_team_weapon()).map(|u| &u.weapon);
        let behind = |cover: Cover| {
            let mods = || rifles().map(|w| w.received_cover_mods(cover == Cover::Building, cover.level()));
            Some((median(mods().map(|m| m.0).collect())?, median(mods().map(|m| m.1).collect())?))
        };
        let all = [Cover::Light, Cover::Heavy, Cover::Building].map(behind);
        let cover = all.iter().all(Option::is_some).then(|| all.map(Option::unwrap_or_default));
        Self { armor, tank, cover }
    }

    /// The share of the hits, and of their damage, that reaches a man behind `cover`.
    pub(super) fn shelter(&self, cover: Cover) -> (f32, f32) {
        match (cover, self.cover) {
            (Cover::Light, Some([light, ..])) => light,
            (Cover::Heavy, Some([_, heavy, _])) => heavy,
            (Cover::Building, Some([.., house])) => house,
            _ => (1.0, 1.0),
        }
    }
}

/// Infantry in the open: target size 1, armor 1.
pub(super) const SOLDIER: (f32, f32) = (1.0, 1.0);

/// What a unit does to `(size, armor)` at `dist` m, everything firing. [`SOLDIER`] is the one
/// target on foot: a weapon's own row against infantry counts there, as it does in a match.
fn dps_at(unit: &Fielded, target: (f32, f32), dist: f32) -> f32 {
    let one = |w: &WeaponStats| match (unit.moving, target == SOLDIER) {
        (false, true) => fielded_dps_on_foot(w, dist, target.0, target.1),
        (false, false) => fielded_dps_against(w, dist, target.0, target.1),
        (true, true) => fielded_dps_on_the_move(w, dist, target.0 * w.infantry_acc_mult, target.1) * w.infantry_dmg_mult,
        (true, false) => fielded_dps_on_the_move(w, dist, target.0, target.1),
    };
    unit.arms.iter().map(|(count, w)| *count as f32 * one(w)).sum()
}

/// [`dps_at`] each band of its main weapon.
pub(super) fn dps_bands(unit: &Fielded, target: (f32, f32)) -> [f32; 3] {
    std::array::from_fn(|band| dps_at(unit, target, fielded_band_distance(&unit.main, band)))
}

/// Points of a [`DpsGroup::curve`].
pub(super) const CURVE_STEPS: usize = 64;

/// How far the longest weapon of the squad that hurts anybody fires, in metres.
fn reach_of(unit: &Fielded) -> f32 {
    unit.arms.iter().map(|(_, w)| w).filter(|w| w.damage > 0.0).map(|w| w.range_far).fold(unit.main.range_far, f32::max)
}

/// One weapon against infantry at its own three bands.
pub(super) fn weapon_dps(w: &WeaponStats) -> [f32; 3] {
    std::array::from_fn(|band| fielded_dps_on_foot(w, fielded_band_distance(w, band), SOLDIER.0, SOLDIER.1))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DpsGroup {
    pub(super) title: &'static str,
    /// Near, mid, far.
    pub(super) dps: [f32; 3],
    /// From the muzzle to [`UnitCard::reach`], in even steps.
    pub(super) curve: Vec<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PenRow {
    pub(super) label: &'static str,
    pub(super) armor: f32,
    /// Near, mid, far.
    pub(super) chance: [f32; 3],
}

/// Everything the window says about a unit besides its loadout.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnitCard {
    pub(super) name: String,
    pub(super) brief: String,
    pub(super) facts: Vec<(&'static str, String)>,
    /// The weapons that kill a wounded soldier outright, and below what health.
    pub(super) executes: Vec<String>,
    pub(super) distances: [f32; 3],
    /// Where the curves end, in metres.
    pub(super) reach: f32,
    pub(super) dps: Vec<DpsGroup>,
    /// Said in place of the bars by a weapon that has no aimed fire.
    pub(super) area: Option<String>,
    pub(super) pens: Vec<PenRow>,
}

pub(super) fn cost_line(mp: f32, mun: f32, fuel: f32) -> String {
    let parts: Vec<String> = [(mp, "MP"), (mun, "MU"), (fuel, "FU")]
        .into_iter()
        .filter(|(v, _)| *v > 0.0)
        .map(|(v, unit)| format!("{v:.0} {unit}"))
        .collect();
    if parts.is_empty() { "Free".into() } else { parts.join(" ") }
}

pub(super) fn armor_line((front, rear): (f32, f32)) -> String {
    if (front - rear).abs() < 0.05 { number(front) } else { format!("{} / {}", number(front), number(rear)) }
}

pub(super) fn speed_line(unit: &Fielded) -> String {
    if unit.immobile { "Immobile".into() } else { format!("{} m/s", number(unit.speed)) }
}

/// What the unit sees, and what once it stands still where an upgrade makes that more.
pub(super) fn sight_line(unit: &Fielded) -> String {
    let halted = unit.sight_halted.map(|far| format!(" ({} m halted)", number(far)));
    format!("{} m{}", number(unit.sight), halted.unwrap_or_default())
}

/// `v` to a hundredth, without the zeros at its end.
fn hundredths(v: f32) -> String {
    format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').into()
}

pub(super) fn seconds_line(secs: f32) -> String {
    format!("{} s", hundredths(secs))
}

/// The weapons the squad fires now that execute: how many of each, and below what share of a
/// soldier's health.
fn executioners(unit: &Fielded) -> Vec<(u32, String, f32)> {
    let mut out: Vec<(u32, String, f32)> = Vec::new();
    for (count, w) in &unit.arms {
        let Some(share) = executes_below(w) else { continue };
        let name = weapon_name(w);
        match out.iter_mut().find(|(_, n, s)| *n == name && *s == share) {
            Some((all, ..)) => *all += count,
            None => out.push((*count, name, share)),
        }
    }
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out
}

/// The most health at which one of the squad's weapons executes.
pub(super) fn best_execute(unit: &Fielded) -> Option<f32> {
    executioners(unit).first().map(|(_, _, share)| *share)
}

fn execute_lines(unit: &Fielded) -> Vec<String> {
    let line = |(count, name, share): (u32, String, f32)| {
        let several = if count > 1 { format!("{count} x ") } else { String::new() };
        // data-driven-ok: POZ2's own words
        format!("{several}{name}: executes infantry at {}", health_line(share))
    };
    executioners(unit).into_iter().map(line).collect()
}

/// Penetration at the three bands of the main weapon.
pub(super) fn penetration(unit: &Fielded) -> [f32; 3] {
    std::array::from_fn(|band| unit.main.interp_penetration(fielded_band_distance(&unit.main, band)))
}

/// Every label that [`measure`] has a figure for.
pub(super) const MEASURED: [&str; 16] = [
    "SQUAD HP",
    "HP PER MODEL",
    "MODELS",
    "ARMOR FRONT / REAR",
    "TARGET SIZE",
    "DAMAGE TAKEN",
    "SPEED",
    "SIGHT",
    "WEAPON RANGE",
    "DAMAGE A HIT",
    "ACCURACY %",
    "COOLDOWN",
    "RELOAD",
    "PENETRATION",
    "REINFORCE",
    "REINFORCE TIME",
];

/// The figure behind the word a card has for `label`, to draw its bar by. `None` has no length.
pub(super) fn measure(label: &str, unit: &Fielded) -> Option<f32> {
    let w = &unit.main;
    let near = fielded_band_distance(w, 0);
    Some(match label {
        "HP PER MODEL" => unit.hp_per_model,
        "SQUAD HP" => unit.squad_hp,
        "MODELS" => unit.models as f32,
        "ARMOR FRONT / REAR" => unit.armor.0,
        "TARGET SIZE" => unit.size,
        "DAMAGE TAKEN" => unit.damage_taken,
        "SPEED" if !unit.immobile => unit.speed,
        "SIGHT" => unit.sight,
        "WEAPON RANGE" => w.range_far,
        "DAMAGE A HIT" => w.damage,
        "ACCURACY %" => w.interp_accuracy(near),
        "COOLDOWN" => w.cooldown_secs,
        "RELOAD" => w.reload_secs,
        "PENETRATION" => w.interp_penetration(near),
        "REINFORCE" => unit.reinforce?.manpower,
        "REINFORCE TIME" => unit.reinforce?.secs,
        _ => return None,
    })
}

pub(crate) fn unit_card(bp: &UnitBlueprintStats, unit: &Fielded, targets: &Targets) -> UnitCard {
    let w = &unit.main;
    let distances: [f32; 3] = std::array::from_fn(|band| fielded_band_distance(w, band));
    let reach = reach_of(unit);
    let group = |title, target| {
        // The last step stands a hair inside the range, where the weapon still fires.
        let step = |i: usize| dps_at(unit, target, reach * 0.999 * i as f32 / (CURVE_STEPS - 1) as f32);
        DpsGroup { title, dps: dps_bands(unit, target), curve: (0..CURVE_STEPS).map(step).collect() }
    };
    let mut dps = vec![group("AGAINST INFANTRY", SOLDIER)];
    dps.extend(targets.tank.map(|tank| group("AGAINST A MEDIUM TANK", tank)));
    let aimed = dps.iter().any(|group| group.dps.iter().any(|d| *d >= 0.05));
    let area = (!aimed).then(|| {
        if unit.moving {
            "Nothing it has fires on the move.".into()
        } else if w.damage > 0.0 && w.aoe_radius > 0.0 {
            format!("Fires at an area: {} damage within {} m of each shell.", number(w.damage), number(w.aoe_radius))
        } else {
            "No aimed fire of its own.".into()
        }
    });
    let penetration = penetration(unit);
    let pens = targets
        .armor
        .iter()
        .map(|(class, armor)| PenRow {
            label: class.label(),
            armor: *armor,
            chance: penetration.map(|pen| penetration_ratio(pen, *armor)),
        })
        .collect();
    let models = if unit.models == unit.max_models {
        unit.models.to_string()
    } else {
        format!("{} / {}", unit.models, unit.max_models)
    };
    let accuracy = distances.map(|dist| format!("{:.0}", w.interp_accuracy(dist) * 100.0)).join(" / ");
    let mut facts = vec![
        ("HP PER MODEL", number(unit.hp_per_model)),
        ("SQUAD HP", number(unit.squad_hp)),
        ("MODELS", models),
        ("COST", cost_line(unit.cost[0], unit.cost[1], unit.cost[2])),
        ("POPULATION", unit.popcap.to_string()),
        ("ARMOR FRONT / REAR", armor_line(unit.armor)),
        ("TARGET SIZE", format!("{:.2}", unit.size)),
        ("DAMAGE TAKEN", format!("{:.0}%", unit.damage_taken * 100.0)),
        ("SPEED", speed_line(unit)),
        ("SIGHT", sight_line(unit)),
        ("WEAPON RANGE", format!("{} m", number(w.range_far))),
        ("DAMAGE A HIT", number(w.damage)),
        ("ACCURACY %", accuracy),
        ("COOLDOWN", format!("{:.2} s", w.cooldown_secs)),
        ("RELOAD", format!("{:.2} s", w.reload_secs)),
        ("PENETRATION", penetration.map(number).join(" / ")),
    ];
    if let Some(one) = unit.reinforce {
        facts.push(("REINFORCE", format!("{} MP / man", number(one.manpower))));
        facts.push(("REINFORCE TIME", format!("{} / man", seconds_line(one.secs))));
    }
    UnitCard {
        name: bp.display_name.clone(),
        brief: one_line(&crate::gui::unit_words(bp).join(" ")),
        facts,
        executes: execute_lines(unit),
        distances,
        reach,
        dps,
        area,
        pens,
    }
}
