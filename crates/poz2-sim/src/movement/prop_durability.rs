//! Issue #76: what a retail blueprint says its [`poz2_map::RETAIL_PROP_CRUSH`] row is.
//!
//! The one rule behind the table, shared by its generator (`PROP_CRUSH_TABLE=1 poz2
//! ranked-map-audit`) and the test that checks the table against the installed game.

use poz2_map::CrushTier;
use poz2_rgd::{RgdTable, RgdValue};

/// Tier, hitpoints (0: cannot be destroyed), armor and break share of a cover prop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PropRowFacts {
    pub tier: CrushTier,
    pub hp: f32,
    pub armor: f32,
    pub break_share: f32,
}

/// Criticals that kill a prop once its health is down to `max_health_percentage`.
const DEATH_CRITICALS: [&str; 2] = ["world_object_destroy", "burn_world_object_death"];

/// Whether the table answers for the blueprint at `vfs_path`.
pub fn in_prop_table_scope(vfs_path: &str) -> bool {
    vfs_path.starts_with("attrib/ebps/environment/") && vfs_path.ends_with(".rgd")
}

/// The row of the blueprint `stem`, `None` when it is no cover prop or has no
/// `health_ext`. `folder` is its art folder ([`poz2_map::EbpFolderIndex::folder_of`]).
pub fn retail_prop_facts(
    stem: &str,
    root: &RgdTable,
    folder: Option<&str>,
) -> Option<PropRowFacts> {
    poz2_map::classify_cover_prop(stem, folder)?;
    let health = root.get("health_ext").and_then(RgdValue::as_table)?;
    let flag = |t: &RgdTable, k: &str| t.get(k).and_then(RgdValue::as_bool).unwrap_or(false);
    let num = |t: &RgdTable, k: &str| {
        t.get(k)
            .and_then(|v| v.as_f32().or_else(|| v.as_i32().map(|n| n as f32)))
            .unwrap_or(0.0)
    };
    // A set flag stops that crusher class; nothing to stop anyone with is the lightest tier.
    let tier = match root.get("impass_ext").and_then(RgdValue::as_table) {
        Some(t) if !flag(t, "light_crush") => CrushTier::Light,
        Some(t) if !flag(t, "medium_crush") => CrushTier::Medium,
        Some(t) if !flag(t, "heavy_crush") => CrushTier::Heavy,
        Some(_) => CrushTier::Uncrushable,
        None => CrushTier::Light,
    };
    let mut break_share = 0.0f32;
    if let Some(criticals) = health.get("criticals").and_then(RgdValue::as_table) {
        death_share(criticals, &mut break_share);
    }
    Some(PropRowFacts {
        tier,
        hp: if flag(health, "is_invincible") {
            0.0
        } else {
            milli(num(health, "hitpoints"))
        },
        armor: milli(num(health, "armor")),
        break_share: (break_share * 10_000.0).round() / 10_000.0,
    })
}

/// The largest `max_health_percentage` under `t` whose band holds a [`DEATH_CRITICALS`].
fn death_share(t: &RgdTable, best: &mut f32) {
    if let Some(share) = t.get("max_health_percentage").and_then(RgdValue::as_f32) {
        let deadly = t
            .get("critical_info")
            .and_then(RgdValue::as_table)
            .is_some_and(names_death);
        if deadly {
            *best = best.max(share);
        }
        return;
    }
    for e in &t.entries {
        if let Some(inner) = e.value.as_table() {
            death_share(inner, best);
        }
    }
}

fn names_death(t: &RgdTable) -> bool {
    t.get("critical")
        .and_then(RgdValue::as_str)
        .is_some_and(|c| DEATH_CRITICALS.contains(&c))
        && shells_cause(t)
        || t.entries
            .iter()
            .filter_map(|e| e.value.as_table())
            .any(names_death)
}

/// Whether a critical's `applicable_weapons` name anything beside flame and small arms (the
/// other three keys are hashes nobody has read; the shells are among them). Hay goes up at
/// three quarters of its health, but only to a flamethrower.
fn shells_cause(info: &RgdTable) -> bool {
    let Some(by) = info.get("applicable_weapons").and_then(RgdValue::as_table) else {
        return true;
    };
    let set = |v: &RgdValue| v.as_bool().unwrap_or(false);
    let all = by.entries.iter().filter(|e| set(&e.value)).count();
    let hand = ["flame", "small_arms"]
        .iter()
        .filter(|k| by.get(k).is_some_and(set))
        .count();
    all > hand
}

/// Round to the table's three decimals.
fn milli(v: f32) -> f32 {
    (v * 1000.0).round() / 1000.0
}

/// One [`poz2_map::RETAIL_PROP_CRUSH`] source line for `stem`.
pub fn prop_row_source(stem: &str, f: &PropRowFacts) -> String {
    format!(
        "    (\"{stem}\", CrushTier::{:?}, {:?}, {:?}, {:?}),",
        f.tier, f.hp, f.armor, f.break_share
    )
}
