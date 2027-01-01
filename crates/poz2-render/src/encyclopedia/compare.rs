//! Two units side by side (issue #65): the aligned rows of the comparison and which side of
//! each is the better one.

use poz2_sim::field_manual::{SOLDIER, Targets};

use super::Side;
use super::loadout::{Fielded, health_line};
use super::number;
use super::unit_card::{armor_line, best_execute, dps_bands, penetration, seconds_line, sight_line, speed_line};

/// Whether more or less of a stat is the better.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wants {
    More,
    Less,
}

/// One stat of both units.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct StatRow {
    pub(super) label: &'static str,
    /// The pinned unit's, then the shown unit's.
    pub(super) values: [String; 2],
    /// The side that is better off; `None` when they are level.
    pub(super) better: Option<Side>,
    /// The figures behind the words, to draw the bars by.
    pub(super) raw: [f32; 2],
    /// What the shown unit has over the pinned one.
    pub(super) delta: String,
}

fn stat(label: &'static str, unit: &str, [left, right]: [f32; 2], wants: Wants) -> StatRow {
    let says = |v: f32| if unit.is_empty() { number(v) } else { format!("{} {unit}", number(v)) };
    worded(label, [says(left), says(right)], [left, right], wants)
}

fn worded(label: &'static str, values: [String; 2], [left, right]: [f32; 2], wants: Wants) -> StatRow {
    let gap = right - left;
    // What rounds to the same figure is no difference to show.
    let level = gap.abs() < 0.005 || values[0] == values[1];
    let better = (!level).then_some(if (gap > 0.0) == (wants == Wants::More) { Side::Shown } else { Side::Pinned });
    let delta = if level {
        "=".into()
    } else if gap.abs() < 0.95 {
        format!("{gap:+.2}")
    } else {
        format!("{}{}", if gap > 0.0 { "+" } else { "" }, number(gap))
    };
    StatRow { label, values, raw: [left, right], better, delta }
}

/// What stands on the side that has no such figure.
const NONE: &str = "-";

/// A stat that not every unit has, as `says` puts it: no row when neither has it, and nothing
/// to weigh when only one does.
fn partial(label: &'static str, [left, right]: [Option<f32>; 2], says: impl Fn(f32) -> String, wants: Wants) -> Option<StatRow> {
    match (left, right) {
        (None, None) => None,
        (Some(l), Some(r)) => Some(worded(label, [says(l), says(r)], [l, r], wants)),
        _ => {
            let values = [left, right].map(|v| v.map_or_else(|| NONE.into(), &says));
            Some(StatRow { label, values, raw: [left, right].map(Option::unwrap_or_default), better: None, delta: String::new() })
        }
    }
}

pub(super) fn stat_rows(left: &Fielded, right: &Fielded, targets: &Targets) -> Vec<StatRow> {
    use Wants::{Less, More};
    let both = |of: &dyn Fn(&Fielded) -> f32| [of(left), of(right)];
    let words = |of: &dyn Fn(&Fielded) -> String| [of(left), of(right)];
    let both_have = |of: &dyn Fn(&Fielded) -> Option<f32>| [of(left), of(right)];
    // Two that see equally far on the move are told apart by what they see at a halt.
    let moving = both(&|u| u.sight);
    let sight = if moving[0] == moving[1] { both(&|u| u.sight_halted.unwrap_or(u.sight)) } else { moving };
    let share = both_have(&|u| best_execute(u).map(|share| share * 100.0));
    let mut executes = partial("EXECUTES INFANTRY AT", share, |v| health_line(v / 100.0), More);
    // Only one can: it is the better one for that.
    if let Some(row) = executes.as_mut().filter(|_| share.iter().any(Option::is_none)) {
        row.better = Some(if share[0].is_some() { Side::Pinned } else { Side::Shown });
    }
    let mut rows = vec![
        stat("COST, MANPOWER", "MP", both(&|u| u.cost[0]), Less),
        stat("COST, MUNITIONS", "MU", both(&|u| u.cost[1]), Less),
        stat("COST, FUEL", "FU", both(&|u| u.cost[2]), Less),
        stat("POPULATION", "", both(&|u| u.popcap as f32), Less),
        stat("MODELS", "", both(&|u| u.models as f32), More),
        stat("HP PER MODEL", "", both(&|u| u.hp_per_model), More),
        stat("SQUAD HP", "", both(&|u| u.squad_hp), More),
        worded("ARMOR FRONT / REAR", words(&|u| armor_line(u.armor)), both(&|u| u.armor.0 + u.armor.1 * 0.001), More),
        worded("TARGET SIZE", words(&|u| format!("{:.2}", u.size)), both(&|u| u.size), Less),
        worded("DAMAGE TAKEN", words(&|u| format!("{:.0}%", u.damage_taken * 100.0)), both(&|u| u.damage_taken), Less),
        worded("SPEED", words(&speed_line), both(&|u| if u.immobile { 0.0 } else { u.speed }), More),
        worded("SIGHT", words(&sight_line), sight, More),
        stat("RANGE", "m", both(&|u| u.main.range_far), More),
    ];
    let manpower = both_have(&|u| u.reinforce.map(|one| one.manpower));
    let secs = both_have(&|u| u.reinforce.map(|one| one.secs));
    let price = partial("REINFORCE, MANPOWER A MAN", manpower, |v| format!("{} MP", number(v)), Less);
    let after = 1 + rows.iter().position(|r| r.label == "COST, FUEL").unwrap_or_default();
    rows.splice(after..after, price.into_iter().chain(partial("REINFORCE, TIME A MAN", secs, seconds_line, Less)));
    let mut bands = |labels: [&'static str; 3], left: [f32; 3], right: [f32; 3]| {
        for (band, label) in labels.into_iter().enumerate() {
            rows.push(stat(label, "", [left[band], right[band]], More));
        }
    };
    let infantry = ["DPS NEAR, INFANTRY", "DPS MID, INFANTRY", "DPS FAR, INFANTRY"];
    bands(infantry, dps_bands(left, SOLDIER), dps_bands(right, SOLDIER));
    if let Some(tank) = targets.tank {
        let armor = ["DPS NEAR, MEDIUM TANK", "DPS MID, MEDIUM TANK", "DPS FAR, MEDIUM TANK"];
        bands(armor, dps_bands(left, tank), dps_bands(right, tank));
    }
    bands(["PENETRATION NEAR", "PENETRATION MID", "PENETRATION FAR"], penetration(left), penetration(right));
    rows.extend(executes);
    rows
}
