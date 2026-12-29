//! Issue #68: what the installed game says about its squads, abilities, upgrades and
//! constructions, in its own words.
//!
//! A squad's words live on its blueprint ([`crate::UnitBlueprintStats`]); the rest are in
//! [`UiTextTable`], apart from the rules they describe: the words follow the install, the
//! rules do not. No text is kept in the source: with no game installed there is none.

use crate::ArmyStatsDb;
use crate::stats::{RgdPathIndex, read_rgd, resolve_ucs_val};
use poz2_rgd::{RgdTable, RgdValue, UcsTable};
use poz2_vfs::Vfs;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Retail `help_text` and `extra_text` of one ability, upgrade or construction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiText {
    pub help_text: String,
    pub extra_text: String,
}

/// [`UiText`] by `ability:<stem>`, `upgrade:<stem>` or `construction:<ebp stem>`.
pub type UiTextTable = Arc<BTreeMap<String, UiText>>;

/// A game string as a card shows it: its written-out line breaks made real, and the runs of
/// spaces the game's own layout swallows collapsed.
pub(crate) fn clean(raw: &str) -> String {
    raw.replace("\\n", "\n")
        .lines()
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// The string `t` names under `key`, blank when it names none.
fn field(t: &RgdTable, ucs: &UcsTable, key: &str) -> String {
    t.get(key)
        .and_then(|v| resolve_ucs_val(ucs, v))
        .map(|s| clean(&s))
        .unwrap_or_default()
}

/// `squad_ui_ext/race_list` text of a squad: the entry of its own army (`race`, the folder
/// name), else the one for every army (`ext_key` blank). Never another army's.
pub(crate) fn squad_field(root: &RgdTable, race: &str, ucs: &UcsTable, key: &str) -> String {
    let Some(list) = root
        .get_path(&["squad_ui_ext", "race_list"])
        .and_then(RgdValue::as_table)
    else {
        return String::new();
    };
    [race, ""]
        .into_iter()
        .filter_map(|want| {
            list.entries
                .iter()
                .filter_map(|e| e.value.as_table())
                .find(|t| t.get("ext_key").and_then(RgdValue::as_str).unwrap_or("") == want)?
                .get("info")
                .and_then(RgdValue::as_table)
        })
        .map(|info| field(info, ucs, key))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}

/// The words for every ability and upgrade on a squad's card and every engineer construction
/// of `db`.
pub(crate) fn load_ui_texts(
    vfs: &Vfs,
    idx: &RgdPathIndex,
    ucs: &UcsTable,
    db: &ArmyStatsDb,
) -> UiTextTable {
    let mut table = BTreeMap::new();
    if ucs.is_empty() {
        return Arc::new(table);
    }
    let mut read = |key: String, path: &str, at: &[&str]| {
        let Some(rgd) = read_rgd(vfs, path) else {
            return;
        };
        let Some(info) = rgd.root.get_path(at).and_then(RgdValue::as_table) else {
            return;
        };
        let text = UiText {
            help_text: field(info, ucs, "help_text"),
            extra_text: field(info, ucs, "extra_text"),
        };
        if text != UiText::default() {
            table.entry(key).or_insert(text);
        }
    };
    let mut abilities: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut upgrades: BTreeSet<(&str, &str)> = [
        (crate::vehicles::universal_carrier::UC_VICKERS_STEM, "british"),
        (crate::vehicles::universal_carrier::UC_WASP_STEM, "british"),
        (crate::vehicles::quad_halftrack::M5_QUAD_STEM_SOVIET, "soviet"),
        (crate::vehicles::quad_halftrack::M5_QUAD_STEM_USF, "aef"),
        (crate::vehicles::quad_halftrack::M5_QUAD_STEM_BRITISH, "british"),
    ]
    .into();
    for kit in db.squad_kits.values() {
        let race = kit.faction.as_str();
        abilities.extend(kit.abilities.iter().map(|a| (a.stem.as_str(), race)));
        upgrades.extend(kit.upgrades.iter().map(|u| (u.stem.as_str(), race)));
    }
    for (stem, race) in abilities {
        if let Some(path) = idx.ability(stem, race) {
            read(format!("ability:{stem}"), path, &["ability_bag", "ui_info"]);
        }
    }
    for (stem, race) in upgrades {
        if let Some(path) = idx.upgrade(stem, race) {
            read(format!("upgrade:{stem}"), path, &["upgrade_bag", "ui_info"]);
        }
    }
    for row in db.retail_constructions.iter() {
        read(format!("construction:{}", row.spec.ebp), &row.rgd_path, &["ui_ext"]);
    }
    Arc::new(table)
}

impl ArmyStatsDb {
    /// What the game says of the ability `stem`; `None` with no game installed.
    pub fn ability_text(&self, stem: &str) -> Option<&UiText> {
        self.ui_texts.get(&format!("ability:{stem}"))
    }

    /// What the game says of the squad upgrade `stem`.
    pub fn upgrade_text(&self, stem: &str) -> Option<&UiText> {
        self.ui_texts.get(&format!("upgrade:{stem}"))
    }

    /// What the game says of the building or field defence `ebp` engineers put up.
    pub fn construction_text(&self, ebp: &str) -> Option<&UiText> {
        self.ui_texts.get(&format!("construction:{ebp}"))
    }
}

#[cfg(test)]
#[path = "ui_text_tests.rs"]
mod tests;
