//! Two units side by side (issue #65): the aligned rows of the comparison and which side of
//! each is the better one.

use super::Side;
use super::loadout::Fielded;
use super::number;
use super::unit_card::{SOLDIER, Targets, armor_line, dps_bands, penetration};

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
    StatRow { label, values, better, delta }
}

pub(super) fn stat_rows(left: &Fielded, right: &Fielded, targets: &Targets) -> Vec<StatRow> {
    use Wants::{Less, More};
    let both = |of: &dyn Fn(&Fielded) -> f32| [of(left), of(right)];
    let words = |of: &dyn Fn(&Fielded) -> String| [of(left), of(right)];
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
        stat("SPEED", "m/s", both(&|u| u.speed), More),
        stat("SIGHT", "m", both(&|u| u.sight), More),
        stat("RANGE", "m", both(&|u| u.main.range_far), More),
    ];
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
    rows
}
