//! Milestone 54b (BUG-095): which retail commanders open which engineer constructions, read
//! straight from the installed `AttribArchive.sga`.
//!
//! Three archive tables decide what a builder's `[B]` menu offers:
//!
//! - the builder squad's `squad_engineer_ext/construction_groups` (every group but the
//!   base-building `advanced` menu) lists the constructions ([`live_builder_menu`]);
//! - each construction blueprint's `requirement_ext/requirement_table` names the player
//!   upgrades (or structures) that open it ([`live_construction_requirements`]);
//! - each commander's `commander_bag/commander_abilities` names its five cards, and each
//!   card's `commander_ability_bag` the `ability` it casts and the `upgrade` it grants.
//!
//! [`live_commander_construction_unlocks`] joins them: one
//! [`CommanderConstructionUnlock`] per (commander, card, construction) where the card's
//! upgrade alone opens the construction. The regression tests of the sim and the `[B]` menu
//! check every row against what the game exposes.
use std::collections::{BTreeMap, BTreeSet};

use poz2_rgd::{RgdFile, RgdTable, RgdValue, rgd_key_hash};
use poz2_vfs::Vfs;

use crate::construction::retail_constructions::retail_builder_sbps;
use crate::protocol::{Faction, RetailCommander};

/// One commander card that opens one engineer construction, as the live archive files it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommanderConstructionUnlock {
    /// `commander_bag/server_item/server_id`.
    pub server_id: u32,
    /// Commander file stem (`guard_rifle_anti_tank_tactics`).
    pub commander: String,
    pub faction: Faction,
    /// Whether the sim's 67-commander multiplayer catalog (`RETAIL_COMMANDERS`) lists it.
    pub in_catalog: bool,
    /// `attrib/commander_ability/**` path of the card.
    pub card: String,
    /// `commander_ability_bag/ability` (empty for a bare upgrade).
    pub ability: String,
    /// `commander_ability_bag/upgrade`.
    pub upgrade: String,
    /// The army's builder squad (`combat_engineer_squad_mp`, ...).
    pub builder_sbps: String,
    /// Construction blueprint stem.
    pub ebp: String,
}

fn read(vfs: &Vfs, path: &str) -> Option<RgdFile> {
    RgdFile::parse(&vfs.read(path).ok()?).ok()
}

fn text(v: Option<&RgdValue>) -> String {
    v.and_then(RgdValue::as_str).unwrap_or_default().to_string()
}

/// The first archive path under `prefix` whose file stem is `stem`.
fn find_stem(vfs: &Vfs, prefix: &str, stem: &str) -> Option<String> {
    let file = format!("/{stem}.rgd");
    vfs.iter()
        .map(|e| e.vfs_path.as_str())
        .find(|p| p.starts_with(prefix) && p.ends_with(&file))
        .map(str::to_string)
}

/// Requirements of one `requirement_table` as disjunctive normal form: any clause
/// suffices, every term of a clause is needed. Terms are player upgrades,
/// `structure:<ebp>` or `race:<race>`; an absent-upgrade test (`is_present` false: the
/// single-player `sp_mine_upgrade`) is always met, and other requirement kinds (resources,
/// territory) add no term.
pub fn requirement_clauses(table: &RgdTable) -> Vec<Vec<String>> {
    let mut clauses: Vec<Vec<String>> = vec![Vec::new()];
    for entry in &table.entries {
        let Some(sub) = requirement(entry.key_hash, &entry.value) else {
            continue;
        };
        clauses = clauses
            .iter()
            .flat_map(|a| {
                sub.iter()
                    .map(move |b| a.iter().chain(b).cloned().collect())
            })
            .collect();
    }
    clauses
}

/// One requirement as clauses (`Some(vec![vec![]])`: always met), `None` when the sim does
/// not read that kind.
fn requirement(hash: u32, value: &RgdValue) -> Option<Vec<Vec<String>>> {
    let t = value.as_table()?;
    if hash == rgd_key_hash("required_player_upgrade") {
        if t.get("is_present").and_then(RgdValue::as_bool) == Some(false) {
            return Some(vec![Vec::new()]);
        }
        let name = text(t.get("upgrade_name"));
        return (!name.is_empty()).then(|| vec![vec![name]]);
    }
    if hash == rgd_key_hash("required_structure") {
        return Some(vec![vec![format!(
            "structure:{}",
            text(t.get("structure_name"))
        )]]);
    }
    if hash == rgd_key_hash("required_entity") {
        return Some(vec![vec![format!(
            "structure:{}",
            text(t.get("entity_blueprint_name"))
        )]]);
    }
    if hash == rgd_key_hash("required_race") {
        return Some(vec![vec![format!("race:{}", text(t.get("race")))]]);
    }
    let children = t.get("requirements").and_then(RgdValue::as_table);
    if hash == rgd_key_hash("required_any_in_list") {
        let out: Vec<Vec<String>> = children?
            .entries
            .iter()
            .filter_map(|e| requirement(e.key_hash, &e.value))
            .flatten()
            .collect();
        return (!out.is_empty()).then_some(out);
    }
    if hash == rgd_key_hash("required_all_in_list") {
        return Some(
            children
                .map(requirement_clauses)
                .unwrap_or_else(|| vec![Vec::new()]),
        );
    }
    None
}

/// A construction's requirements for a `faction` builder as the embedded table writes them
/// (`RetailConstructionSpec::req_upgrades`): one entry per clause, its terms sorted and
/// joined with `+`, entries sorted; empty when nothing is required. A clause asking for
/// another army (`required_race`: the British alternative on `slit_trench_german_mp`) is
/// dropped; one asking for this army needs nothing more for it.
pub fn live_construction_requirements(
    vfs: &Vfs,
    ebps_path: &str,
    faction: Faction,
) -> Option<Vec<String>> {
    let rgd = read(vfs, ebps_path)?;
    let Some(table) = rgd
        .root
        .get_path(&["requirement_ext", "requirement_table"])
        .and_then(RgdValue::as_table)
    else {
        return Some(Vec::new());
    };
    let own = format!("race:{}", faction.code());
    let mut entries = BTreeSet::new();
    for clause in requirement_clauses(table) {
        if clause.iter().any(|t| t.starts_with("race:") && *t != own) {
            continue;
        }
        let mut clause: Vec<String> = clause.into_iter().filter(|t| *t != own).collect();
        if clause.is_empty() {
            // One clause needs nothing: always available.
            return Some(Vec::new());
        }
        clause.sort();
        clause.dedup();
        entries.insert(clause.join("+"));
    }
    Some(entries.into_iter().collect())
}

/// Every construction `builder_sbps`'s `squad_engineer_ext` lists outside the base-building
/// `advanced` menu, in archive order.
pub fn live_builder_menu(vfs: &Vfs, builder_sbps: &str) -> Option<Vec<String>> {
    let path = find_stem(vfs, "attrib/sbps/", builder_sbps)?;
    let rgd = read(vfs, &path)?;
    let groups = rgd
        .root
        .get_path(&["squad_engineer_ext", "construction_groups"])
        .and_then(RgdValue::as_table)?;
    let mut out = Vec::new();
    for group in groups.entries.iter().filter_map(|e| e.value.as_table()) {
        if text(group.get("construction_menu")) == "advanced" {
            continue;
        }
        let Some(items) = group.get("construction_items").and_then(RgdValue::as_table) else {
            continue;
        };
        for item in items.entries.iter().filter_map(|e| e.value.as_table()) {
            let ebp = text(item.get("ebp"));
            if !ebp.is_empty() {
                out.push(ebp);
            }
        }
    }
    Some(out)
}

/// Every (commander, card, construction) of the installed game where the card's upgrade by
/// itself opens a construction of the commander's army's builder. Sorted by army, server id,
/// card and construction.
pub fn live_commander_construction_unlocks(vfs: &Vfs) -> Vec<CommanderConstructionUnlock> {
    // Card key -> archive paths (several races may share a key).
    let mut cards: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in vfs.iter() {
        let p = e.vfs_path.as_str();
        if let Some(stem) = p
            .strip_prefix("attrib/commander_ability/")
            .and_then(|r| r.rsplit('/').next())
            .and_then(|f| f.strip_suffix(".rgd"))
        {
            cards
                .entry(stem.to_string())
                .or_default()
                .push(p.to_string());
        }
    }
    // Builder -> [(ebp, requirement entries)].
    let mut menus: BTreeMap<Faction, Vec<(String, Vec<String>)>> = BTreeMap::new();
    for faction in Faction::all() {
        let builder = retail_builder_sbps(faction);
        let items = live_builder_menu(vfs, builder).unwrap_or_default();
        let mut rows = Vec::new();
        for ebp in items {
            let Some(path) = find_stem(vfs, "attrib/ebps/", &ebp) else {
                continue;
            };
            rows.push((
                ebp,
                live_construction_requirements(vfs, &path, faction).unwrap_or_default(),
            ));
        }
        menus.insert(faction, rows);
    }
    let mut out = Vec::new();
    let commanders: Vec<String> = vfs
        .iter()
        .map(|e| e.vfs_path.clone())
        .filter(|p| p.starts_with("attrib/commander/") && p.ends_with(".rgd"))
        .collect();
    for path in commanders {
        let Some(rgd) = read(vfs, &path) else {
            continue;
        };
        let Some(bag) = rgd.root.get("commander_bag").and_then(RgdValue::as_table) else {
            continue;
        };
        let Some(server_id) = bag
            .get_path(&["server_item", "server_id"])
            .and_then(RgdValue::as_i32)
            .and_then(|v| u32::try_from(v).ok())
        else {
            continue;
        };
        let race = text(bag.get_path(&["server_item", "races", "race"]));
        let Some(faction) = Faction::from_code(&race) else {
            continue;
        };
        let stem = path
            .rsplit('/')
            .next()
            .unwrap_or(&path)
            .trim_end_matches(".rgd")
            .to_string();
        let keys: Vec<String> = bag
            .get("commander_abilities")
            .and_then(RgdValue::as_table)
            .map(|t| {
                t.get_all("commander_ability")
                    .map(|v| text(Some(v)))
                    .collect()
            })
            .unwrap_or_default();
        for key in keys {
            let Some(paths) = cards.get(&key) else {
                continue;
            };
            // The card in the commander's own race folder, else the shared one (OKW's PaK 43
            // card lives under `german/`).
            let own = format!("attrib/commander_ability/{race}/");
            let card = paths
                .iter()
                .find(|p| p.starts_with(&own))
                .unwrap_or(&paths[0])
                .clone();
            let Some(ca) = read(vfs, &card) else {
                continue;
            };
            let Some(cab) = ca
                .root
                .get("commander_ability_bag")
                .and_then(RgdValue::as_table)
            else {
                continue;
            };
            let (ability, upgrade) = (text(cab.get("ability")), text(cab.get("upgrade")));
            if upgrade.is_empty() {
                continue;
            }
            for (ebp, reqs) in menus.get(&faction).into_iter().flatten() {
                if reqs.contains(&upgrade) {
                    out.push(CommanderConstructionUnlock {
                        server_id,
                        commander: stem.clone(),
                        faction,
                        in_catalog: RetailCommander::by_server_id(server_id).is_some(),
                        card: card.clone(),
                        ability: ability.clone(),
                        upgrade: upgrade.clone(),
                        builder_sbps: retail_builder_sbps(faction).to_string(),
                        ebp: ebp.clone(),
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| {
        (a.faction, a.server_id, &a.card, &a.ebp).cmp(&(b.faction, b.server_id, &b.card, &b.ebp))
    });
    out.dedup();
    out
}
