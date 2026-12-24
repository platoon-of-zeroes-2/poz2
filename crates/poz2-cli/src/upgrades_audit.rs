//! Retail upgrade audit for all five Company of Heroes 2 factions.
//!
//! Walks the mounted Steam `AttribArchive.sga` and writes JSON outside the git repo.
//! Building upgrades are the strings in `upgrade_ext.standard_upgrades`. Squad upgrades
//! are the strings in `squad_upgrade_ext.upgrades` (that extension has no
//! `standard_upgrades` list). A commander gate is a `required_player_upgrade` whose
//! file lives under `attrib/upgrade/**/commander/**` or whose stem is the `upgrade`
//! field of one of the multiplayer commander abilities.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use poz2_rgd::{KeyDictionary, RgdFile, RgdTable, RgdValue, UcsTable};
use poz2_sim::doctrine::DoctrineAbility;
use poz2_sim::stats::{LiveRetailCommander, decode_retail_commanders};
use poz2_vfs::Vfs;
use serde::Serialize;

/// Default dump path. It lives in the local decompile cache, never in the git repo.
pub const DEFAULT_OUT: &str =
    "~/data-home/ai-data/opencoh2-decompile/retail-upgrades-audit.json";

const SCHEMA: &str = "opencoh2.retail-upgrades-audit.v1";
const FACTIONS: [&str; 5] = ["soviet", "german", "aef", "west_german", "british"];

#[derive(Debug, Serialize)]
pub struct ExportSummary {
    pub out_path: PathBuf,
    pub bytes: u64,
    pub elapsed_ms: u128,
    pub audit: UpgradesAudit,
}

#[derive(Debug, Serialize)]
pub struct UpgradesAudit {
    pub schema: String,
    pub game: String,
    pub locale: String,
    pub install_dir: String,
    pub notes: Vec<String>,
    pub summary: AuditSummary,
    pub buildings: Vec<BuildingAudit>,
    pub squads: Vec<SquadAudit>,
    pub commanders: Vec<CommanderAudit>,
}

#[derive(Debug, Serialize)]
pub struct AuditSummary {
    pub buildings: usize,
    pub building_upgrades: usize,
    pub squads_with_upgrades: usize,
    pub squad_upgrades: usize,
    pub commanders: usize,
    pub commander_abilities: usize,
    pub medical_buildings: Vec<MedicalBuilding>,
    pub factions_without_medical_building: Vec<String>,
    pub british_hq: Vec<BritishUpgradeRow>,
    pub british_platoon: Vec<BritishUpgradeRow>,
    pub british_company: Vec<BritishUpgradeRow>,
    pub commander_gated_building_upgrades: usize,
    pub commander_gated_squad_upgrades: usize,
    pub ability_squad_unlocks: usize,
    pub ability_building_unlocks: usize,
    pub ability_squad_upgrade_unlocks: usize,
    pub ability_ability_unlocks: usize,
    pub ability_weapon_or_slot_unlocks: usize,
    pub unique_unlocked_squads: usize,
    pub unique_unlocked_buildings: usize,
    pub unique_unlocked_squad_upgrades: usize,
    pub unique_unlocked_abilities: usize,
    pub unresolved_abilities: Vec<UnresolvedAbility>,
    pub doctrine_gaps: Vec<DoctrineGap>,
}

#[derive(Debug, Serialize)]
pub struct MedicalBuilding {
    pub faction: String,
    pub building_stem: String,
    pub building_label: String,
    pub building_path: String,
    pub role: String,
    pub upgrade_stem: String,
    pub upgrade_label: String,
    pub upgrade_path: String,
    pub icon_name: String,
    pub cost_manpower: f64,
    pub cost_munition: f64,
    pub cost_fuel: f64,
    pub time_seconds: f64,
    pub commander_gated: bool,
}

#[derive(Debug, Serialize)]
pub struct BritishUpgradeRow {
    pub post: String,
    pub building_stem: String,
    pub upgrade_stem: String,
    pub label: String,
    pub ui_position: Option<i64>,
    pub cost_manpower: f64,
    pub cost_munition: f64,
    pub cost_fuel: f64,
    pub time_seconds: f64,
    pub required_buildings: Vec<String>,
    pub required_player_upgrades: Vec<String>,
    pub forbidden_upgrades: Vec<String>,
    pub added_upgrades: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct UnresolvedAbility {
    pub commander: String,
    pub faction: String,
    pub ability: String,
    pub path: String,
    pub upgrade_stem: String,
}

#[derive(Debug, Serialize)]
pub struct DoctrineGap {
    pub ability_path: String,
    pub ability_name: String,
    pub commanders: Vec<String>,
    pub not_in_sim_table: bool,
    pub live_squads_missing_from_sim: Vec<String>,
    pub live_upgrade_missing_from_sim: bool,
}

#[derive(Debug, Serialize)]
pub struct BuildingAudit {
    pub faction: String,
    pub stem: String,
    pub path: String,
    pub label: String,
    pub icon_name: String,
    pub tier: String,
    pub role: String,
    pub unit_types: Vec<String>,
    pub upgrade_list_key: String,
    pub upgrades: Vec<UpgradeRecord>,
    pub has_medical_upgrade: bool,
}

#[derive(Debug, Serialize)]
pub struct SquadAudit {
    pub faction: String,
    pub tree: String,
    pub stem: String,
    pub path: String,
    pub label: String,
    pub icon_name: String,
    pub slot_count: f64,
    pub upgrade_list_key: String,
    pub upgrades: Vec<UpgradeRecord>,
}

#[derive(Debug, Serialize)]
pub struct UpgradeRecord {
    pub stem: String,
    pub path: String,
    pub unresolved: bool,
    pub ui_position: Option<i64>,
    pub label: String,
    pub icon_name: String,
    pub owner_type: String,
    pub cost_manpower: f64,
    pub cost_munition: f64,
    pub cost_fuel: f64,
    pub time_seconds: f64,
    pub speech_code: String,
    pub defined_in_commander_tree: bool,
    pub is_medical: bool,
    pub is_commander_gated: bool,
    pub requires_weapon_rack: bool,
    pub free_slots_required: Option<f64>,
    pub slot_item: String,
    pub added_upgrades: Vec<String>,
    pub added_abilities: Vec<String>,
    pub required_buildings: Vec<String>,
    pub forbidden_structures: Vec<String>,
    pub required_player_upgrades: Vec<String>,
    pub forbidden_upgrades: Vec<String>,
    pub commander_upgrades: Vec<String>,
    pub granted_by_commanders: Vec<String>,
    pub command_points: Option<f64>,
    pub requirements: Vec<Requirement>,
    #[serde(skip)]
    gates: Vec<UpgradeGate>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Requirement {
    pub kind: String,
    pub negated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_present: Option<bool>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub upgrade_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub structure_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub slot_item: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ui_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_points: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required_free_slot_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_completed: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_completed: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Requirement>,
}

#[derive(Debug, Clone)]
struct UpgradeGate {
    upgrade: String,
    kind: String,
    forbids: bool,
    commander_upgrade: bool,
    commanders: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CommanderAudit {
    pub faction: String,
    pub stem: String,
    pub path: String,
    pub server_id: Option<i32>,
    pub name: String,
    pub portrait_icon: String,
    pub abilities: Vec<CommanderAbilityAudit>,
}

#[derive(Debug, Serialize)]
pub struct CommanderAbilityAudit {
    pub index: usize,
    pub key: String,
    pub path: String,
    pub name: String,
    pub description: String,
    pub icon_name: String,
    pub upgrade_stem: String,
    pub upgrade_path: String,
    pub ability_stem: String,
    pub ability_path: String,
    pub cp_required: f64,
    pub cost_manpower: f64,
    pub cost_munition: f64,
    pub cost_fuel: f64,
    pub upgrade_time_seconds: f64,
    pub recharge_seconds: f64,
    pub has_modifiers: bool,
    pub grants: Grants,
}

#[derive(Debug, Default, Serialize)]
pub struct Grants {
    pub upgrades: Vec<String>,
    pub squads: Vec<GrantRef>,
    pub buildings: Vec<GrantRef>,
    pub squad_upgrades: Vec<GrantRef>,
    pub weapons: Vec<String>,
    pub slot_items: Vec<String>,
    pub abilities: Vec<String>,
    pub entities: Vec<String>,
    pub modifier_targets: Vec<String>,
    pub target_unit_types: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GrantRef {
    pub stem: String,
    pub path: String,
    pub via: String,
}

#[derive(Default)]
struct Catalog {
    /// Upgrade stem -> archive paths, sorted.
    upgrades: HashMap<String, Vec<String>>,
    /// Ability stem -> archive paths, sorted.
    abilities: HashMap<String, Vec<String>>,
    /// Multiplayer squad stem -> path.
    squads: HashMap<String, String>,
    /// Every non-wreck squad blueprint stem -> path, including planes that are not `_mp`.
    all_squads: HashMap<String, String>,
    /// Building stem -> path.
    buildings: HashMap<String, String>,
}

struct Cache<'a> {
    vfs: &'a Vfs,
    parsed: HashMap<String, Option<RgdFile>>,
}

impl<'a> Cache<'a> {
    fn new(vfs: &'a Vfs) -> Self {
        Self {
            vfs,
            parsed: HashMap::new(),
        }
    }

    fn rgd(&mut self, path: &str) -> Option<&RgdFile> {
        if path.is_empty() {
            return None;
        }
        if !self.parsed.contains_key(path) {
            let parsed = self
                .vfs
                .read(path)
                .ok()
                .and_then(|bytes| RgdFile::parse(&bytes).ok());
            self.parsed.insert(path.to_string(), parsed);
        }
        self.parsed.get(path).and_then(Option::as_ref)
    }
}

struct Link {
    building_path: String,
    building_stem: String,
    via: String,
}

struct SquadLink {
    squad_path: String,
    squad_stem: String,
    upgrade_stem: String,
    via: String,
}

pub fn export_upgrades_audit(
    vfs: &Vfs,
    install_dir: &Path,
    locale: &str,
    out: &Path,
) -> Result<ExportSummary> {
    let started = Instant::now();
    ensure_output_outside_repo(out)?;
    let audit = audit_upgrades(vfs, install_dir, locale)?;
    let bytes = write_json(out, &audit)?;
    Ok(ExportSummary {
        out_path: out.to_path_buf(),
        bytes,
        elapsed_ms: started.elapsed().as_millis(),
        audit,
    })
}

pub fn print_summary(summary: &ExportSummary) {
    let audit = &summary.audit;
    let counts = &audit.summary;
    println!(
        "Wrote {} ({} bytes, {} ms)",
        summary.out_path.display(),
        summary.bytes,
        summary.elapsed_ms
    );
    println!(
        "Buildings {} ({} upgrades)   squads {} ({} upgrades)   commanders {} ({} abilities)",
        counts.buildings,
        counts.building_upgrades,
        counts.squads_with_upgrades,
        counts.squad_upgrades,
        counts.commanders,
        counts.commander_abilities
    );
    println!(
        "Commander-gated upgrades: {} building, {} squad",
        counts.commander_gated_building_upgrades, counts.commander_gated_squad_upgrades
    );
    println!(
        "Commander ability grants: {} squad, {} building, {} squad-upgrade, {} ability, {} weapon/slot",
        counts.ability_squad_unlocks,
        counts.ability_building_unlocks,
        counts.ability_squad_upgrade_unlocks,
        counts.ability_ability_unlocks,
        counts.ability_weapon_or_slot_unlocks
    );
    println!(
        "Unique unlocks: {} squads, {} buildings, {} squad upgrades, {} abilities",
        counts.unique_unlocked_squads,
        counts.unique_unlocked_buildings,
        counts.unique_unlocked_squad_upgrades,
        counts.unique_unlocked_abilities
    );
    println!("\nMedical building upgrades");
    println!(
        "{:<14} {:<28} {:<42} {:>6} {:>5} {:>5} {:>6}",
        "faction", "building", "upgrade", "mp", "mun", "fuel", "sec"
    );
    for row in &counts.medical_buildings {
        println!(
            "{:<14} {:<28} {:<42} {:>6.0} {:>5.0} {:>5.0} {:>6.1}  {}",
            row.faction,
            row.building_stem,
            format!("{} ({})", row.upgrade_stem, row.upgrade_label),
            row.cost_manpower,
            row.cost_munition,
            row.cost_fuel,
            row.time_seconds,
            if row.commander_gated {
                "commander"
            } else {
                "base"
            }
        );
    }
    if !counts.factions_without_medical_building.is_empty() {
        println!(
            "No medical building upgrade: {}",
            counts.factions_without_medical_building.join(", ")
        );
    }
    print_british("British Field Headquarters", &counts.british_hq);
    print_british("British Platoon Command Post", &counts.british_platoon);
    print_british("British Company Command Post", &counts.british_company);
    println!(
        "\nUnresolved commander abilities (no squad, building, weapon, ability, or modifier): {}",
        counts.unresolved_abilities.len()
    );
    for row in counts.unresolved_abilities.iter().take(12) {
        println!(
            "  {} / {}  upgrade {}",
            row.commander, row.ability, row.upgrade_stem
        );
    }
    let missing_table = counts
        .doctrine_gaps
        .iter()
        .filter(|gap| gap.not_in_sim_table)
        .count();
    let missing_squads = counts
        .doctrine_gaps
        .iter()
        .filter(|gap| !gap.live_squads_missing_from_sim.is_empty())
        .count();
    println!(
        "Doctrine table gaps: {missing_table} abilities absent from the sim table, {missing_squads} abilities whose live squads the table does not name"
    );
}

fn print_british(title: &str, rows: &[BritishUpgradeRow]) {
    println!("\n{title}");
    if rows.is_empty() {
        println!("  (none)");
        return;
    }
    for row in rows {
        let forbid = if row.forbidden_upgrades.is_empty() {
            "none".to_string()
        } else {
            row.forbidden_upgrades.join(", ")
        };
        let need = if row.required_buildings.is_empty() && row.required_player_upgrades.is_empty() {
            "none".to_string()
        } else {
            let mut parts = row.required_buildings.clone();
            parts.extend(row.required_player_upgrades.iter().cloned());
            parts.join(", ")
        };
        println!(
            "  {:<40} {:<32} {:>5.0}mp {:>4.0}mun {:>5.0}fuel {:>5.1}s",
            row.upgrade_stem,
            row.label,
            row.cost_manpower,
            row.cost_munition,
            row.cost_fuel,
            row.time_seconds
        );
        println!("    requires: {need}");
        println!("    forbids:  {forbid}");
        if !row.added_upgrades.is_empty() {
            println!("    adds:     {}", row.added_upgrades.join(", "));
        }
    }
}

pub(crate) fn audit_upgrades(vfs: &Vfs, install_dir: &Path, locale: &str) -> Result<UpgradesAudit> {
    let ucs = UcsTable::load_from_coh2_dir(install_dir, locale).unwrap_or_default();
    let dict = KeyDictionary::from_coh2_dir(install_dir);
    let mut cache = Cache::new(vfs);
    let catalog = build_catalog(vfs);

    let mut buildings = Vec::new();
    let mut building_links: HashMap<String, Vec<Link>> = HashMap::new();
    for path in &catalog_paths(vfs, is_building_path) {
        if let Some(building) = parse_building(&mut cache, &dict, &ucs, &catalog, path) {
            index_building_links(&building, &mut building_links);
            buildings.push(building);
        }
    }

    let squad_paths = catalog_paths(vfs, is_squad_path);
    let mut squads = Vec::new();
    let mut squad_links: HashMap<String, Vec<SquadLink>> = HashMap::new();
    let mut squad_upgrade_links: HashMap<String, Vec<SquadLink>> = HashMap::new();
    for path in &squad_paths {
        if let Some(squad) = parse_squad(&mut cache, &dict, &ucs, &catalog, path) {
            index_squad_links(&squad, &mut squad_upgrade_links);
            if !squad.upgrades.is_empty() {
                squads.push(squad);
            }
        }
    }
    // Call-in squads such as the Tiger name the commander upgrade on
    // squad_requirement_ext, not on a squad upgrade row.
    index_squad_requirements(&mut cache, &dict, &ucs, &squad_paths, &mut squad_links);

    let live = decode_retail_commanders(vfs);
    let mut commanders = Vec::new();
    for row in &live {
        if let Some(commander) = parse_commander(&mut cache, &dict, &ucs, &catalog, row) {
            commanders.push(commander);
        }
    }
    if buildings.is_empty() {
        bail!("parsed no multiplayer buildings from AttribArchive.sga");
    }
    if commanders.is_empty() {
        bail!("parsed no multiplayer commanders from AttribArchive.sga");
    }

    let granted = commander_grant_index(&commanders);
    for building in &mut buildings {
        for upgrade in &mut building.upgrades {
            mark_commander(upgrade, &granted);
        }
        building.has_medical_upgrade = building.upgrades.iter().any(|upgrade| upgrade.is_medical);
    }
    for squad in &mut squads {
        for upgrade in &mut squad.upgrades {
            mark_commander(upgrade, &granted);
        }
    }
    let ability_links = index_ability_requirements(&mut cache, &dict, &ucs, &catalog);
    attach_reverse_grants(
        &mut commanders,
        &building_links,
        &squad_links,
        &squad_upgrade_links,
    );
    attach_required_abilities(&mut commanders, &ability_links, &mut cache, &dict, &catalog);

    buildings.sort_by(|a, b| {
        (faction_ord(&a.faction), role_ord(&a.role), &a.path).cmp(&(
            faction_ord(&b.faction),
            role_ord(&b.role),
            &b.path,
        ))
    });
    squads.sort_by(|a, b| (&a.faction, &a.tree, &a.path).cmp(&(&b.faction, &b.tree, &b.path)));

    let summary = summarize(&buildings, &squads, &commanders);
    Ok(UpgradesAudit {
        schema: SCHEMA.to_string(),
        game: "Company of Heroes 2".to_string(),
        locale: locale.to_string(),
        install_dir: install_dir.display().to_string(),
        notes: audit_notes(),
        summary,
        buildings,
        squads,
        commanders,
    })
}

fn audit_notes() -> Vec<String> {
    vec![
        "Building upgrades are upgrade_ext.standard_upgrades. Squad upgrades are squad_upgrade_ext.upgrades; the retail squad extension has no standard_upgrades list.".to_string(),
        "Included buildings are multiplayer files under attrib/ebps/races/<faction>/buildings that are an HQ, production tier, bunker, emplacement, weapon rack, forward assembly, or that list at least one standard upgrade. Wrecks, unbuilt shells, props, and invisible helpers are left out.".to_string(),
        "Squad rows are multiplayer files under soldiers, vehicles, and team_weapons that list at least one squad upgrade. Team weapons are included because core machine-gun, mortar, and anti-tank squads live there.".to_string(),
        "A commander gate is a required (not forbidden) player, squad, or entity upgrade whose resolved file is under attrib/upgrade/**/commander/**, or whose stem is the upgrade field of a multiplayer commander ability.".to_string(),
        "Medical means the upgrade stem, its own icon_name, or its UCS label contains medic, medical, healing, infirmary, or aid station. Requirement names, UI previews, and the speech bank are not medical identity. The substring health does not count.".to_string(),
        "A commander ability with an empty ability field is also opened at attrib/abilities when a file shares the upgrade stem. Abilities whose requirements require that player upgrade are harvested too, which is how call-ins such as Paratroopers name a squad the upgrade file itself does not.".to_string(),
        "Commanders are the multiplayer set decode_retail_commanders returns (the 68 lobby commanders, including Soviet Combined Arms Army and excluding edition and other Theatre of War files).".to_string(),
        "Platoon Command Post AEC and Bofors research upgrades do not name each other in their requirement tables. Company Hammer and Anvil do.".to_string(),
    ]
}

fn commander_grant_index(commanders: &[CommanderAudit]) -> HashMap<String, BTreeSet<String>> {
    let mut granted: HashMap<String, BTreeSet<String>> = HashMap::new();
    for commander in commanders {
        for ability in &commander.abilities {
            if ability.upgrade_stem.is_empty() {
                continue;
            }
            granted
                .entry(ability.upgrade_stem.clone())
                .or_default()
                .insert(commander.name.clone());
        }
    }
    granted
}

fn mark_commander(upgrade: &mut UpgradeRecord, granted: &HashMap<String, BTreeSet<String>>) {
    for gate in &mut upgrade.gates {
        if let Some(names) = granted.get(&gate.upgrade) {
            gate.commander_upgrade = true;
            gate.commanders = names.iter().cloned().collect();
        }
    }
    upgrade.commander_upgrades = upgrade
        .gates
        .iter()
        .filter(|gate| gate.commander_upgrade && !gate.forbids)
        .map(|gate| gate.upgrade.clone())
        .collect();
    dedup_strings(&mut upgrade.commander_upgrades);
    upgrade.granted_by_commanders = upgrade
        .gates
        .iter()
        .filter(|gate| gate.commander_upgrade && !gate.forbids)
        .flat_map(|gate| gate.commanders.iter().cloned())
        .collect();
    if upgrade.defined_in_commander_tree
        && let Some(names) = granted.get(&upgrade.stem)
    {
        upgrade.granted_by_commanders.extend(names.iter().cloned());
    }
    dedup_strings(&mut upgrade.granted_by_commanders);
    upgrade.granted_by_commanders.sort();
    upgrade.is_commander_gated = upgrade.defined_in_commander_tree
        || upgrade
            .gates
            .iter()
            .any(|gate| gate.commander_upgrade && !gate.forbids);
}

fn index_building_links(building: &BuildingAudit, links: &mut HashMap<String, Vec<Link>>) {
    for upgrade in &building.upgrades {
        links.entry(upgrade.stem.clone()).or_default().push(Link {
            building_path: building.path.clone(),
            building_stem: building.stem.clone(),
            via: "listed_on_building".to_string(),
        });
        for gate in &upgrade.gates {
            if gate.forbids || gate.kind != "required_player_upgrade" {
                continue;
            }
            links.entry(gate.upgrade.clone()).or_default().push(Link {
                building_path: building.path.clone(),
                building_stem: building.stem.clone(),
                via: "building_requires".to_string(),
            });
        }
    }
}

fn index_squad_links(squad: &SquadAudit, upgrade_links: &mut HashMap<String, Vec<SquadLink>>) {
    for upgrade in &squad.upgrades {
        for gate in &upgrade.gates {
            if gate.forbids || gate.kind != "required_player_upgrade" {
                continue;
            }
            upgrade_links
                .entry(gate.upgrade.clone())
                .or_default()
                .push(SquadLink {
                    squad_path: squad.path.clone(),
                    squad_stem: squad.stem.clone(),
                    upgrade_stem: upgrade.stem.clone(),
                    via: "squad_upgrade_requires".to_string(),
                });
        }
    }
}

fn attach_reverse_grants(
    commanders: &mut [CommanderAudit],
    building_links: &HashMap<String, Vec<Link>>,
    squad_links: &HashMap<String, Vec<SquadLink>>,
    squad_upgrade_links: &HashMap<String, Vec<SquadLink>>,
) {
    for commander in commanders {
        for ability in &mut commander.abilities {
            let stem = ability.upgrade_stem.clone();
            if stem.is_empty() {
                continue;
            }
            if let Some(links) = squad_links.get(&stem) {
                for link in links {
                    push_grant(
                        &mut ability.grants.squads,
                        &link.squad_stem,
                        &link.squad_path,
                        &link.via,
                    );
                }
            }
            if let Some(links) = squad_upgrade_links.get(&stem) {
                for link in links {
                    push_grant(
                        &mut ability.grants.squad_upgrades,
                        &link.upgrade_stem,
                        &link.squad_path,
                        &link.via,
                    );
                }
            }
            if let Some(links) = building_links.get(&stem) {
                for link in links {
                    push_grant(
                        &mut ability.grants.buildings,
                        &link.building_stem,
                        &link.building_path,
                        &link.via,
                    );
                }
            }
        }
    }
}

fn index_ability_requirements(
    cache: &mut Cache<'_>,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    catalog: &Catalog,
) -> HashMap<String, Vec<String>> {
    let mut paths: Vec<&String> = catalog.abilities.values().flatten().collect();
    paths.sort();
    paths.dedup();
    let mut links: HashMap<String, Vec<String>> = HashMap::new();
    for path in paths {
        if path.contains("/pm/")
            || path.contains("/campaign/")
            || path.contains("/intel_bulletin/")
            || path.contains("/custom_commanders/")
        {
            continue;
        }
        let Some(rgd) = cache.rgd(path) else {
            continue;
        };
        let Some(bag) = rgd.root.get("ability_bag").and_then(RgdValue::as_table) else {
            continue;
        };
        let Some(requirements) = bag.get("requirements").and_then(RgdValue::as_table) else {
            continue;
        };
        let gates = gates_from(&read_requirement_block(requirements, dict, ucs, false), "");
        for gate in gates {
            if gate.forbids || gate.kind != "required_player_upgrade" || gate.upgrade.is_empty() {
                continue;
            }
            let list = links.entry(gate.upgrade).or_default();
            if !list.iter().any(|have| have == path) {
                list.push(path.clone());
            }
        }
    }
    links
}

fn attach_required_abilities(
    commanders: &mut [CommanderAudit],
    ability_links: &HashMap<String, Vec<String>>,
    cache: &mut Cache<'_>,
    dict: &KeyDictionary,
    catalog: &Catalog,
) {
    for commander in commanders {
        for ability in &mut commander.abilities {
            let stem = ability.upgrade_stem.clone();
            if stem.is_empty() {
                continue;
            }
            let Some(paths) = ability_links.get(&stem) else {
                continue;
            };
            for path in paths {
                if path == &ability.path {
                    continue;
                }
                push_unique(&mut ability.grants.abilities, stem_of(path).to_string());
                let harvested = cache.rgd(path).map(|rgd| {
                    let mut extra = Grants::default();
                    harvest_grants(&rgd.root, dict, catalog, &mut extra);
                    extra
                });
                if let Some(extra) = harvested {
                    merge_grants(&mut ability.grants, extra);
                }
            }
            dedup_strings(&mut ability.grants.abilities);
            dedup_strings(&mut ability.grants.upgrades);
            dedup_strings(&mut ability.grants.weapons);
            dedup_strings(&mut ability.grants.slot_items);
            ability.grants.squads.sort_by(|a, b| a.stem.cmp(&b.stem));
            ability.grants.buildings.sort_by(|a, b| a.stem.cmp(&b.stem));
        }
    }
}

fn merge_grants(into: &mut Grants, extra: Grants) {
    for upgrade in extra.upgrades {
        push_unique(&mut into.upgrades, upgrade);
    }
    for squad in extra.squads {
        push_grant(&mut into.squads, &squad.stem, &squad.path, &squad.via);
    }
    for building in extra.buildings {
        push_grant(
            &mut into.buildings,
            &building.stem,
            &building.path,
            &building.via,
        );
    }
    for upgrade in extra.squad_upgrades {
        push_grant(
            &mut into.squad_upgrades,
            &upgrade.stem,
            &upgrade.path,
            &upgrade.via,
        );
    }
    for weapon in extra.weapons {
        push_unique(&mut into.weapons, weapon);
    }
    for item in extra.slot_items {
        push_unique(&mut into.slot_items, item);
    }
    for ability in extra.abilities {
        push_unique(&mut into.abilities, ability);
    }
    for entity in extra.entities {
        push_unique(&mut into.entities, entity);
    }
    for target in extra.modifier_targets {
        push_unique(&mut into.modifier_targets, target);
    }
    for kind in extra.target_unit_types {
        push_unique(&mut into.target_unit_types, kind);
    }
}

fn squad_path(catalog: &Catalog, stem: &str) -> String {
    catalog
        .squads
        .get(stem)
        .or_else(|| catalog.all_squads.get(stem))
        .cloned()
        .unwrap_or_default()
}

fn parse_building(
    cache: &mut Cache<'_>,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    catalog: &Catalog,
    path: &str,
) -> Option<BuildingAudit> {
    let faction = race_of(path)?.to_string();
    let stem = stem_of(path).to_string();
    let (label, icon, types, list_key, upgrade_stems) = {
        let rgd = cache.rgd(path)?;
        let types = unit_types_of(&rgd.root);
        let (label, icon) = ui_label_icon(&rgd.root, ucs, "ui_ext");
        let (list_key, upgrade_stems) = ext_upgrade_stems(&rgd.root, "upgrade_ext");
        (label, icon, types, list_key, upgrade_stems)
    };
    let role = role_of(path, &types);
    if upgrade_stems.is_empty() && !keep_building_role(role) {
        return None;
    }
    let mut upgrades = Vec::new();
    for upgrade_stem in &upgrade_stems {
        upgrades.push(load_upgrade(
            cache,
            dict,
            ucs,
            catalog,
            &faction,
            upgrade_stem,
        ));
    }
    upgrades.sort_by(|a, b| {
        (a.ui_position.unwrap_or(i64::MAX), a.stem.as_str())
            .cmp(&(b.ui_position.unwrap_or(i64::MAX), b.stem.as_str()))
    });
    let tier = tier_of(&types).unwrap_or("").to_string();
    Some(BuildingAudit {
        faction,
        stem,
        path: path.to_string(),
        label,
        icon_name: icon,
        tier,
        role: role.to_string(),
        unit_types: types,
        upgrade_list_key: list_key,
        has_medical_upgrade: upgrades.iter().any(|upgrade| upgrade.is_medical),
        upgrades,
    })
}

fn parse_squad(
    cache: &mut Cache<'_>,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    catalog: &Catalog,
    path: &str,
) -> Option<SquadAudit> {
    let faction = race_of(path)?.to_string();
    let stem = stem_of(path).to_string();
    let tree = squad_tree(path)?.to_string();
    let (label, icon, slot_count, list_key, upgrade_stems) = {
        let rgd = cache.rgd(path)?;
        let (label, icon) = ui_label_icon(&rgd.root, ucs, "squad_ui_ext");
        let ext = rgd
            .root
            .get("squad_upgrade_ext")
            .and_then(RgdValue::as_table);
        let slot_count = ext
            .and_then(|table| table.get("number_of_slots"))
            .and_then(as_f64)
            .unwrap_or(0.0);
        let (list_key, upgrade_stems) = ext_upgrade_stems(&rgd.root, "squad_upgrade_ext");
        (label, icon, slot_count, list_key, upgrade_stems)
    };
    let mut upgrades = Vec::new();
    for upgrade_stem in &upgrade_stems {
        upgrades.push(load_upgrade(
            cache,
            dict,
            ucs,
            catalog,
            &faction,
            upgrade_stem,
        ));
    }
    upgrades.sort_by(|a, b| {
        (a.ui_position.unwrap_or(i64::MAX), a.stem.as_str())
            .cmp(&(b.ui_position.unwrap_or(i64::MAX), b.stem.as_str()))
    });
    Some(SquadAudit {
        faction,
        tree,
        stem,
        path: path.to_string(),
        label,
        icon_name: icon,
        slot_count: round6(slot_count),
        upgrade_list_key: list_key,
        upgrades,
    })
}

fn parse_commander(
    cache: &mut Cache<'_>,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    catalog: &Catalog,
    row: &LiveRetailCommander,
) -> Option<CommanderAudit> {
    let faction = row
        .races
        .first()
        .cloned()
        .or_else(|| race_of(&row.rgd_path).map(str::to_string))
        .unwrap_or_default();
    let mut abilities = Vec::new();
    for (index, (path, name)) in row.abilities.iter().enumerate() {
        abilities.push(parse_ability(
            cache, dict, ucs, catalog, &faction, index, path, name,
        ));
    }
    Some(CommanderAudit {
        faction,
        stem: stem_of(&row.rgd_path).to_string(),
        path: row.rgd_path.clone(),
        server_id: row.server_id,
        name: row.name.clone(),
        portrait_icon: row.portrait_icon.clone(),
        abilities,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn parse_ability(
    cache: &mut Cache<'_>,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    catalog: &Catalog,
    faction: &str,
    index: usize,
    path: &str,
    fallback_name: &str,
) -> CommanderAbilityAudit {
    let key = stem_of(path).to_string();
    let (name, description, icon, upgrade_stem, ability_stem) = {
        let bag = cache.rgd(path).and_then(|rgd| {
            rgd.root
                .get("commander_ability_bag")
                .and_then(RgdValue::as_table)
        });
        if let Some(bag) = bag {
            (
                loc_field(ucs, bag, "name").unwrap_or_else(|| fallback_name.to_string()),
                loc_field(ucs, bag, "description").unwrap_or_default(),
                str_field(bag, "icon"),
                ref_stem(&str_field(bag, "upgrade")),
                ref_stem(&str_field(bag, "ability")),
            )
        } else {
            (
                fallback_name.to_string(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            )
        }
    };
    let upgrade_path = best_path(&catalog.upgrades, &upgrade_stem, faction).unwrap_or_default();
    // The bag's ability field is often empty. The strike or call-in then lives in
    // attrib/abilities under the same stem as the upgrade.
    let (ability_stem, ability_path) = if ability_stem.is_empty() {
        match best_path(&catalog.abilities, &upgrade_stem, faction) {
            Some(path) => (upgrade_stem.clone(), path),
            None => (ability_stem, String::new()),
        }
    } else {
        let ability_path =
            best_path(&catalog.abilities, &ability_stem, faction).unwrap_or_default();
        (ability_stem, ability_path)
    };
    let mut grants = Grants::default();
    if !upgrade_stem.is_empty() {
        push_unique(&mut grants.upgrades, upgrade_stem.clone());
    }
    if !ability_stem.is_empty() {
        push_unique(&mut grants.abilities, ability_stem.clone());
    }
    let mut cp_values = Vec::new();
    let mut upgrade_cost = (0.0, 0.0, 0.0, 0.0);
    let mut ability_cost = (0.0, 0.0, 0.0, 0.0);
    if let Some(rgd) = cache.rgd(path) {
        harvest_grants(&rgd.root, dict, catalog, &mut grants);
    }
    if let Some(rgd) = cache.rgd(&upgrade_path) {
        if let Some(bag) = rgd.root.get("upgrade_bag").and_then(RgdValue::as_table) {
            upgrade_cost = bag_cost(bag);
            if let Some(cp) = command_points_in(bag) {
                cp_values.push(cp);
            }
        }
        harvest_grants(&rgd.root, dict, catalog, &mut grants);
    }
    if let Some(rgd) = cache.rgd(&ability_path) {
        if let Some(bag) = rgd.root.get("ability_bag").and_then(RgdValue::as_table) {
            ability_cost = bag_cost(bag);
            if let Some(cp) = command_points_in(bag) {
                cp_values.push(cp);
            }
        }
        harvest_grants(&rgd.root, dict, catalog, &mut grants);
    }
    grants.upgrades.retain(|stem| stem != &upgrade_stem);
    grants.upgrades.insert(0, upgrade_stem.clone());
    grants.upgrades.retain(|stem| !stem.is_empty());
    dedup_strings(&mut grants.upgrades);
    dedup_strings(&mut grants.abilities);
    dedup_strings(&mut grants.weapons);
    dedup_strings(&mut grants.slot_items);
    dedup_strings(&mut grants.entities);
    dedup_strings(&mut grants.modifier_targets);
    dedup_strings(&mut grants.target_unit_types);
    grants.squads.sort_by(|a, b| a.stem.cmp(&b.stem));
    grants.buildings.sort_by(|a, b| a.stem.cmp(&b.stem));
    let ability_paid = ability_cost.0 + ability_cost.1 + ability_cost.2 > 0.0;
    let (cost_manpower, cost_munition, cost_fuel) = if ability_paid {
        (ability_cost.0, ability_cost.1, ability_cost.2)
    } else {
        (upgrade_cost.0, upgrade_cost.1, upgrade_cost.2)
    };
    let cp_required = cp_values.into_iter().fold(0.0, f64::max);
    CommanderAbilityAudit {
        index,
        key,
        path: path.to_string(),
        name,
        description,
        icon_name: icon,
        upgrade_stem,
        upgrade_path,
        ability_stem,
        ability_path,
        cp_required: round6(cp_required),
        cost_manpower: round6(cost_manpower),
        cost_munition: round6(cost_munition),
        cost_fuel: round6(cost_fuel),
        upgrade_time_seconds: round6(upgrade_cost.3),
        recharge_seconds: round6(ability_cost.3),
        has_modifiers: !grants.modifier_targets.is_empty(),
        grants,
    }
}

fn load_upgrade(
    cache: &mut Cache<'_>,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    catalog: &Catalog,
    faction: &str,
    stem: &str,
) -> UpgradeRecord {
    let path = best_path(&catalog.upgrades, stem, faction).unwrap_or_default();
    let Some(loaded) = cache.rgd(&path).map(|rgd| {
        let bag = rgd.root.get("upgrade_bag").and_then(RgdValue::as_table);
        extract_upgrade(stem, &path, bag, dict, ucs, catalog)
    }) else {
        return empty_upgrade(stem);
    };
    loaded
}

fn extract_upgrade(
    stem: &str,
    path: &str,
    bag: Option<&RgdTable>,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    catalog: &Catalog,
) -> UpgradeRecord {
    let Some(bag) = bag else {
        return empty_upgrade(stem);
    };
    let ui = bag.get("ui_info").and_then(RgdValue::as_table);
    let label = ui
        .and_then(|table| loc_field(ucs, table, "screen_name"))
        .unwrap_or_default();
    let icon_name = ui
        .map(|table| str_field(table, "icon_name"))
        .unwrap_or_default();
    let (manpower, munition, fuel, time_seconds) = bag_cost(bag);
    let speech_code = bag
        .get_path(&["speech_code_3", "code_1"])
        .and_then(RgdValue::as_str)
        .unwrap_or("")
        .to_string();
    let requirements = bag
        .get("requirements")
        .and_then(RgdValue::as_table)
        .map(|table| read_requirement_block(table, dict, ucs, false))
        .unwrap_or_default();
    let mut grants = Grants::default();
    if let Some(actions) = bag.get("actions").and_then(RgdValue::as_table) {
        harvest_grants(actions, dict, catalog, &mut grants);
    }
    let gates = gates_from(&requirements, faction_hint_from_path(path));
    let gates = gates
        .into_iter()
        .map(|mut gate| {
            gate.commander_upgrade = upgrade_path_is_commander(&catalog.upgrades, &gate.upgrade);
            gate
        })
        .collect::<Vec<_>>();
    let required_buildings = structure_names(&requirements, false);
    let forbidden_structures = structure_names(&requirements, true);
    let required_player_upgrades: Vec<String> = gates
        .iter()
        .filter(|gate| !gate.forbids && gate.kind == "required_player_upgrade")
        .map(|gate| gate.upgrade.clone())
        .collect();
    let forbidden_upgrades: Vec<String> = gates
        .iter()
        .filter(|gate| gate.forbids)
        .map(|gate| gate.upgrade.clone())
        .collect();
    let commander_upgrades = gates
        .iter()
        .filter(|gate| gate.commander_upgrade && !gate.forbids)
        .map(|gate| gate.upgrade.clone())
        .collect::<Vec<_>>();
    let defined_in_commander_tree = path.contains("/commander/") && !path.contains("/pm/");
    let free_slots_required = first_slot_size(&requirements);
    let slot_item = grants.slot_items.first().cloned().unwrap_or_default();
    let requires_weapon_rack = required_buildings
        .iter()
        .chain(required_player_upgrades.iter())
        .any(|name| name.contains("weapon_rack"));
    let is_medical = is_medical_upgrade(stem, &icon_name, &label);
    let command_points = command_points_in(bag);
    let mut added_upgrades = grants.upgrades;
    added_upgrades.retain(|name| name != stem);
    UpgradeRecord {
        stem: stem.to_string(),
        path: path.to_string(),
        unresolved: false,
        ui_position: bag.get("ui_position").and_then(as_i64),
        label,
        icon_name,
        owner_type: str_field(bag, "owner_type"),
        cost_manpower: round6(manpower),
        cost_munition: round6(munition),
        cost_fuel: round6(fuel),
        time_seconds: round6(time_seconds),
        speech_code,
        defined_in_commander_tree,
        is_medical,
        is_commander_gated: defined_in_commander_tree
            || commander_upgrades.iter().any(|name| !name.is_empty()),
        requires_weapon_rack,
        free_slots_required,
        slot_item,
        added_upgrades,
        added_abilities: grants.abilities,
        required_buildings,
        forbidden_structures,
        required_player_upgrades,
        forbidden_upgrades,
        commander_upgrades,
        granted_by_commanders: Vec::new(),
        command_points,
        requirements,
        gates,
    }
}

fn empty_upgrade(stem: &str) -> UpgradeRecord {
    UpgradeRecord {
        stem: stem.to_string(),
        path: String::new(),
        unresolved: true,
        ui_position: None,
        label: String::new(),
        icon_name: String::new(),
        owner_type: String::new(),
        cost_manpower: 0.0,
        cost_munition: 0.0,
        cost_fuel: 0.0,
        time_seconds: 0.0,
        speech_code: String::new(),
        defined_in_commander_tree: false,
        is_medical: is_medical_name(stem),
        is_commander_gated: false,
        requires_weapon_rack: false,
        free_slots_required: None,
        slot_item: String::new(),
        added_upgrades: Vec::new(),
        added_abilities: Vec::new(),
        required_buildings: Vec::new(),
        forbidden_structures: Vec::new(),
        required_player_upgrades: Vec::new(),
        forbidden_upgrades: Vec::new(),
        commander_upgrades: Vec::new(),
        granted_by_commanders: Vec::new(),
        command_points: None,
        requirements: Vec::new(),
        gates: Vec::new(),
    }
}

fn read_requirement_block(
    table: &RgdTable,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    negated: bool,
) -> Vec<Requirement> {
    let mut out = Vec::new();
    for entry in &table.entries {
        let kind = dict.format_key(entry.key_hash);
        if kind == "$REF" || kind == "reason" || kind == "ui_name" {
            continue;
        }
        let Some(child) = entry.value.as_table() else {
            continue;
        };
        if kind == "requirement_table" || kind == "requirements" {
            let nested_negated = negated;
            out.extend(read_requirement_block(child, dict, ucs, nested_negated));
            continue;
        }
        out.push(read_one_requirement(&kind, child, dict, ucs, negated));
    }
    out
}

fn read_one_requirement(
    kind: &str,
    table: &RgdTable,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    negated: bool,
) -> Requirement {
    let is_present = table.get("is_present").and_then(RgdValue::as_bool);
    let upgrade_name = ref_stem(&str_field(table, "upgrade_name"));
    let structure_name = ref_stem(&first_nonempty(&[
        str_field(table, "structure_name"),
        str_field(table, "entity_blueprint_name"),
        str_field(table, "entity_blueprint"),
    ]));
    let slot_item = ref_stem(&str_field(table, "slot_item"));
    let reason = str_field(table, "reason");
    let ui_name = table
        .get("ui_name")
        .and_then(|value| loc_value(ucs, value))
        .unwrap_or_default();
    let command_points = table
        .get_path(&["resource", "command"])
        .and_then(as_f64)
        .map(round6);
    let required_free_slot_size = table
        .get("required_free_slot_size")
        .and_then(as_f64)
        .map(round6);
    let min_completed = table.get("min_completed").and_then(as_f64).map(round6);
    let max_completed = table.get("max_completed").and_then(as_f64).map(round6);
    let child_negated = negated ^ (kind == "required_not");
    let mut children = Vec::new();
    if let Some(inner) = table
        .get("requirement_table")
        .or_else(|| table.get("requirements"))
        .and_then(RgdValue::as_table)
    {
        children.extend(read_requirement_block(inner, dict, ucs, child_negated));
    }
    for entry in &table.entries {
        let child_kind = dict.format_key(entry.key_hash);
        if !child_kind.starts_with("required_") || child_kind == "required_free_slot_size" {
            continue;
        }
        if let Some(child) = entry.value.as_table() {
            children.push(read_one_requirement(
                &child_kind,
                child,
                dict,
                ucs,
                child_negated,
            ));
        }
    }
    Requirement {
        kind: kind.to_string(),
        negated,
        is_present,
        upgrade_name,
        structure_name,
        slot_item,
        reason,
        ui_name,
        command_points,
        required_free_slot_size,
        min_completed,
        max_completed,
        children,
    }
}

fn gates_from(requirements: &[Requirement], _faction: &str) -> Vec<UpgradeGate> {
    let mut out = Vec::new();
    collect_gates(requirements, &mut out);
    out
}

fn collect_gates(requirements: &[Requirement], out: &mut Vec<UpgradeGate>) {
    for requirement in requirements {
        if !requirement.upgrade_name.is_empty()
            && matches!(
                requirement.kind.as_str(),
                "required_player_upgrade" | "required_squad_upgrade" | "required_entity_upgrade"
            )
        {
            let absent = requirement.is_present == Some(false);
            let forbids = if requirement.negated { !absent } else { absent };
            out.push(UpgradeGate {
                upgrade: requirement.upgrade_name.clone(),
                kind: requirement.kind.clone(),
                forbids,
                commander_upgrade: false,
                commanders: Vec::new(),
            });
        }
        collect_gates(&requirement.children, out);
    }
}

fn structure_names(requirements: &[Requirement], want_forbidden: bool) -> Vec<String> {
    let mut out = Vec::new();
    collect_structures(requirements, want_forbidden, &mut out);
    dedup_strings(&mut out);
    out
}

fn collect_structures(requirements: &[Requirement], want_forbidden: bool, out: &mut Vec<String>) {
    for requirement in requirements {
        if !requirement.structure_name.is_empty()
            && (requirement.kind == "required_structure"
                || requirement.kind == "required_entity"
                || !requirement.structure_name.is_empty())
        {
            let forbidden = requirement.negated;
            if forbidden == want_forbidden {
                push_unique(out, requirement.structure_name.clone());
            }
        }
        collect_structures(&requirement.children, want_forbidden, out);
    }
}

fn first_slot_size(requirements: &[Requirement]) -> Option<f64> {
    for requirement in requirements {
        if let Some(size) = requirement.required_free_slot_size {
            return Some(size);
        }
        if let Some(size) = first_slot_size(&requirement.children) {
            return Some(size);
        }
    }
    None
}

fn harvest_grants(root: &RgdTable, dict: &KeyDictionary, catalog: &Catalog, grants: &mut Grants) {
    walk_value(
        &RgdValue::Table(root.clone()),
        dict,
        "",
        false,
        catalog,
        grants,
        0,
    );
}

fn walk_value(
    value: &RgdValue,
    dict: &KeyDictionary,
    key: &str,
    in_requirement: bool,
    catalog: &Catalog,
    grants: &mut Grants,
    depth: usize,
) {
    if depth > 28 {
        return;
    }
    match value {
        RgdValue::String(text) | RgdValue::WString(text) => {
            note_string(key, text, in_requirement, catalog, grants);
        }
        RgdValue::Table(table) | RgdValue::List(table) => {
            for entry in &table.entries {
                let child_key = dict.format_key(entry.key_hash);
                let child_req = in_requirement || requirement_context(&child_key);
                walk_value(
                    &entry.value,
                    dict,
                    &child_key,
                    child_req,
                    catalog,
                    grants,
                    depth + 1,
                );
            }
        }
        _ => {}
    }
}

fn requirement_context(key: &str) -> bool {
    key == "requirements"
        || key == "requirement_table"
        || key == "requirements_target"
        || key == "target_requirements"
        || key == "target_special_validation"
        || key == "target_infos"
        || key.starts_with("required_")
}

fn note_string(
    key: &str,
    text: &str,
    in_requirement: bool,
    catalog: &Catalog,
    grants: &mut Grants,
) {
    let text = text.trim();
    if text.is_empty() || text.ends_with(".lua") || text.contains('\\') {
        return;
    }
    if text.starts_with("attrib/") {
        classify_path(text, catalog, grants);
        return;
    }
    if in_requirement {
        if key == "unit_type" {
            push_unique(&mut grants.target_unit_types, text.to_string());
        }
        return;
    }
    match key {
        "squad" | "squad_to_spawn" | "squad_blueprint" | "aircraft_squad_name" => {
            let stem = ref_stem(text);
            if stem.is_empty() {
                return;
            }
            let path = squad_path(catalog, &stem);
            push_grant(&mut grants.squads, &stem, &path, "ability_squad");
        }
        "upgrade" | "upgrade_name" => {
            let stem = ref_stem(text);
            if !stem.is_empty() {
                push_unique(&mut grants.upgrades, stem);
            }
        }
        "ability" | "ability_to_add" => {
            let stem = ref_stem(text);
            if !stem.is_empty() && !stem.starts_with("Icons_") {
                push_unique(&mut grants.abilities, stem);
            }
        }
        "slot_item" => {
            let stem = ref_stem(text);
            if !stem.is_empty() {
                push_unique(&mut grants.slot_items, stem);
            }
        }
        "weapon" => {
            let stem = ref_stem(text);
            if !stem.is_empty() && stem != "weapon" {
                push_unique(&mut grants.weapons, stem);
            }
        }
        "structure_name" | "entity_blueprint" | "entity_blueprint_name" => {
            let stem = ref_stem(text);
            if stem.is_empty() {
                return;
            }
            if let Some(path) = catalog.buildings.get(&stem) {
                push_grant(&mut grants.buildings, &stem, path, "construct");
            } else {
                push_unique(&mut grants.entities, stem);
            }
        }
        "target_type_name" => push_unique(&mut grants.modifier_targets, text.to_string()),
        "unit_type" => push_unique(&mut grants.target_unit_types, text.to_string()),
        _ => {}
    }
}

fn classify_path(path: &str, catalog: &Catalog, grants: &mut Grants) {
    let stem = ref_stem(path);
    if path.contains("/sbps/") {
        let resolved = if squad_path(catalog, &stem).is_empty() {
            path.to_string()
        } else {
            squad_path(catalog, &stem)
        };
        push_grant(&mut grants.squads, &stem, &resolved, "path_ref");
    } else if path.contains("/buildings/") {
        push_grant(&mut grants.buildings, &stem, path, "path_ref");
    } else if path.contains("/ebps/") {
        push_unique(&mut grants.entities, stem);
    } else if path.contains("/weapon/") {
        push_unique(&mut grants.weapons, stem);
    } else if path.contains("/abilities/") || path.contains("/ability/") {
        push_unique(&mut grants.abilities, stem);
    } else if path.contains("/upgrade/") {
        push_unique(&mut grants.upgrades, stem);
    } else if path.contains("/slot_item/") {
        push_unique(&mut grants.slot_items, stem);
    }
}

fn push_grant(out: &mut Vec<GrantRef>, stem: &str, path: &str, via: &str) {
    if stem.is_empty() {
        return;
    }
    if let Some(existing) = out.iter_mut().find(|item| item.stem == stem) {
        if existing.path.is_empty() && !path.is_empty() {
            existing.path = path.to_string();
        }
        if !existing.via.split('+').any(|part| part == via) {
            existing.via.push('+');
            existing.via.push_str(via);
        }
        return;
    }
    out.push(GrantRef {
        stem: stem.to_string(),
        path: path.to_string(),
        via: via.to_string(),
    });
}

/// Index squads whose `squad_requirement_ext` requires a player upgrade.
///
/// `parse_squad` only keeps squads that have upgrade rows. Call-in squads such as
/// Guards and the Tiger often have upgrades too, but the unlock itself is the
/// requirement table, so this second walk covers every multiplayer squad file.
fn index_squad_requirements(
    cache: &mut Cache<'_>,
    dict: &KeyDictionary,
    ucs: &UcsTable,
    paths: &[String],
    links: &mut HashMap<String, Vec<SquadLink>>,
) {
    for path in paths {
        let Some(rgd) = cache.rgd(path) else {
            continue;
        };
        let Some(table) = rgd
            .root
            .get("squad_requirement_ext")
            .and_then(RgdValue::as_table)
        else {
            continue;
        };
        let requirements = read_requirement_block(table, dict, ucs, false);
        let gates = gates_from(&requirements, "");
        let stem = stem_of(path).to_string();
        for gate in gates {
            if gate.forbids || gate.kind != "required_player_upgrade" {
                continue;
            }
            let upgrade = gate.upgrade;
            links.entry(upgrade.clone()).or_default().push(SquadLink {
                squad_path: path.clone(),
                squad_stem: stem.clone(),
                upgrade_stem: upgrade,
                via: "squad_requirement".to_string(),
            });
        }
    }
}

fn summarize(
    buildings: &[BuildingAudit],
    squads: &[SquadAudit],
    commanders: &[CommanderAudit],
) -> AuditSummary {
    let mut medical_buildings = Vec::new();
    for building in buildings {
        for upgrade in &building.upgrades {
            if !upgrade.is_medical {
                continue;
            }
            medical_buildings.push(MedicalBuilding {
                faction: building.faction.clone(),
                building_stem: building.stem.clone(),
                building_label: building.label.clone(),
                building_path: building.path.clone(),
                role: building.role.clone(),
                upgrade_stem: upgrade.stem.clone(),
                upgrade_label: upgrade.label.clone(),
                upgrade_path: upgrade.path.clone(),
                icon_name: upgrade.icon_name.clone(),
                cost_manpower: upgrade.cost_manpower,
                cost_munition: upgrade.cost_munition,
                cost_fuel: upgrade.cost_fuel,
                time_seconds: upgrade.time_seconds,
                commander_gated: upgrade.is_commander_gated,
            });
        }
    }
    medical_buildings.sort_by(|a, b| {
        (&a.faction, &a.building_stem, &a.upgrade_stem).cmp(&(
            &b.faction,
            &b.building_stem,
            &b.upgrade_stem,
        ))
    });
    let factions_without_medical_building = FACTIONS
        .iter()
        .filter(|code| !medical_buildings.iter().any(|row| row.faction == **code))
        .map(|code| (*code).to_string())
        .collect();
    let british_hq = british_rows(buildings, "british_hq_truck_mp", "hq");
    let british_platoon = british_rows(buildings, "british_building_1_mp", "platoon");
    let british_company = british_rows(buildings, "british_building_2_mp", "company");

    let mut unresolved = Vec::new();
    let mut gaps: BTreeMap<String, DoctrineGap> = BTreeMap::new();
    let mut unique_squads = BTreeSet::new();
    let mut unique_buildings = BTreeSet::new();
    let mut unique_squad_upgrades = BTreeSet::new();
    let mut unique_abilities = BTreeSet::new();
    let mut ability_squad_unlocks = 0;
    let mut ability_building_unlocks = 0;
    let mut ability_squad_upgrade_unlocks = 0;
    let mut ability_ability_unlocks = 0;
    let mut ability_weapon_or_slot_unlocks = 0;
    for commander in commanders {
        for ability in &commander.abilities {
            ability_squad_unlocks += ability.grants.squads.len();
            ability_building_unlocks += ability.grants.buildings.len();
            ability_squad_upgrade_unlocks += ability.grants.squad_upgrades.len();
            ability_ability_unlocks += ability.grants.abilities.len();
            ability_weapon_or_slot_unlocks +=
                ability.grants.weapons.len() + ability.grants.slot_items.len();
            for squad in &ability.grants.squads {
                unique_squads.insert(squad.stem.clone());
            }
            for building in &ability.grants.buildings {
                unique_buildings.insert(building.stem.clone());
            }
            for upgrade in &ability.grants.squad_upgrades {
                unique_squad_upgrades.insert(format!("{}@{}", upgrade.stem, upgrade.path));
            }
            for name in &ability.grants.abilities {
                unique_abilities.insert(name.clone());
            }
            let resolved = !ability.grants.squads.is_empty()
                || !ability.grants.buildings.is_empty()
                || !ability.grants.squad_upgrades.is_empty()
                || !ability.grants.weapons.is_empty()
                || !ability.grants.slot_items.is_empty()
                || ability.grants.abilities.len() > usize::from(!ability.ability_stem.is_empty())
                || ability.has_modifiers
                || !ability.grants.entities.is_empty();
            if !resolved {
                unresolved.push(UnresolvedAbility {
                    commander: commander.name.clone(),
                    faction: commander.faction.clone(),
                    ability: ability.name.clone(),
                    path: ability.path.clone(),
                    upgrade_stem: ability.upgrade_stem.clone(),
                });
            }
            record_doctrine_gap(&mut gaps, commander, ability);
        }
    }
    unresolved.sort_by(|a, b| {
        (&a.faction, &a.commander, &a.ability).cmp(&(&b.faction, &b.commander, &b.ability))
    });
    let mut doctrine_gaps: Vec<DoctrineGap> = gaps.into_values().collect();
    doctrine_gaps.sort_by(|a, b| a.ability_path.cmp(&b.ability_path));

    AuditSummary {
        buildings: buildings.len(),
        building_upgrades: buildings.iter().map(|b| b.upgrades.len()).sum(),
        squads_with_upgrades: squads.len(),
        squad_upgrades: squads.iter().map(|s| s.upgrades.len()).sum(),
        commanders: commanders.len(),
        commander_abilities: commanders.iter().map(|c| c.abilities.len()).sum(),
        medical_buildings,
        factions_without_medical_building,
        british_hq,
        british_platoon,
        british_company,
        commander_gated_building_upgrades: buildings
            .iter()
            .flat_map(|b| b.upgrades.iter())
            .filter(|u| u.is_commander_gated)
            .count(),
        commander_gated_squad_upgrades: squads
            .iter()
            .flat_map(|s| s.upgrades.iter())
            .filter(|u| u.is_commander_gated)
            .count(),
        ability_squad_unlocks,
        ability_building_unlocks,
        ability_squad_upgrade_unlocks,
        ability_ability_unlocks,
        ability_weapon_or_slot_unlocks,
        unique_unlocked_squads: unique_squads.len(),
        unique_unlocked_buildings: unique_buildings.len(),
        unique_unlocked_squad_upgrades: unique_squad_upgrades.len(),
        unique_unlocked_abilities: unique_abilities.len(),
        unresolved_abilities: unresolved,
        doctrine_gaps,
    }
}

fn record_doctrine_gap(
    gaps: &mut BTreeMap<String, DoctrineGap>,
    commander: &CommanderAudit,
    ability: &CommanderAbilityAudit,
) {
    let Some(row) = DoctrineAbility::by_path(&ability.path) else {
        let gap = gaps
            .entry(ability.path.clone())
            .or_insert_with(|| DoctrineGap {
                ability_path: ability.path.clone(),
                ability_name: ability.name.clone(),
                commanders: Vec::new(),
                not_in_sim_table: true,
                live_squads_missing_from_sim: Vec::new(),
                live_upgrade_missing_from_sim: !ability.upgrade_stem.is_empty(),
            });
        push_unique(&mut gap.commanders, commander.name.clone());
        return;
    };
    let sim_squads: BTreeSet<&str> = row.squads.iter().map(|path| stem_of(path)).collect();
    let missing: Vec<String> = ability
        .grants
        .squads
        .iter()
        .filter(|squad| !sim_squads.contains(squad.stem.as_str()))
        .map(|squad| squad.stem.clone())
        .collect();
    let upgrade_missing = !ability.upgrade_stem.is_empty()
        && !row.upgrade.is_empty()
        && row.upgrade != ability.upgrade_stem;
    if missing.is_empty() && !upgrade_missing {
        return;
    }
    let gap = gaps
        .entry(ability.path.clone())
        .or_insert_with(|| DoctrineGap {
            ability_path: ability.path.clone(),
            ability_name: ability.name.clone(),
            commanders: Vec::new(),
            not_in_sim_table: false,
            live_squads_missing_from_sim: missing.clone(),
            live_upgrade_missing_from_sim: upgrade_missing,
        });
    push_unique(&mut gap.commanders, commander.name.clone());
    for stem in missing {
        push_unique(&mut gap.live_squads_missing_from_sim, stem);
    }
}

fn british_rows(buildings: &[BuildingAudit], stem: &str, post: &str) -> Vec<BritishUpgradeRow> {
    let Some(building) = buildings
        .iter()
        .find(|b| b.stem == stem && b.faction == "british")
    else {
        return Vec::new();
    };
    building
        .upgrades
        .iter()
        .map(|upgrade| BritishUpgradeRow {
            post: post.to_string(),
            building_stem: building.stem.clone(),
            upgrade_stem: upgrade.stem.clone(),
            label: upgrade.label.clone(),
            ui_position: upgrade.ui_position,
            cost_manpower: upgrade.cost_manpower,
            cost_munition: upgrade.cost_munition,
            cost_fuel: upgrade.cost_fuel,
            time_seconds: upgrade.time_seconds,
            required_buildings: upgrade.required_buildings.clone(),
            required_player_upgrades: upgrade.required_player_upgrades.clone(),
            forbidden_upgrades: upgrade.forbidden_upgrades.clone(),
            added_upgrades: upgrade.added_upgrades.clone(),
        })
        .collect()
}

fn build_catalog(vfs: &Vfs) -> Catalog {
    let mut catalog = Catalog::default();
    for entry in vfs.iter() {
        let path = entry.vfs_path.as_str();
        if !path.ends_with(".rgd") {
            continue;
        }
        let stem = stem_of(path).to_string();
        if stem.is_empty() {
            continue;
        }
        if path.starts_with("attrib/upgrade/") {
            catalog
                .upgrades
                .entry(stem)
                .or_default()
                .push(path.to_string());
        } else if path.starts_with("attrib/abilities/") {
            catalog
                .abilities
                .entry(stem)
                .or_default()
                .push(path.to_string());
        } else if path.starts_with("attrib/sbps/") && !path.contains("wreck") {
            catalog
                .all_squads
                .entry(stem.clone())
                .or_insert_with(|| path.to_string());
            if is_squad_path(path) {
                catalog
                    .squads
                    .entry(stem)
                    .or_insert_with(|| path.to_string());
            }
        } else if is_building_path(path) {
            catalog
                .buildings
                .entry(stem)
                .or_insert_with(|| path.to_string());
        }
    }
    for paths in catalog.upgrades.values_mut() {
        paths.sort();
    }
    for paths in catalog.abilities.values_mut() {
        paths.sort();
    }
    catalog
}

fn catalog_paths(vfs: &Vfs, pred: impl Fn(&str) -> bool) -> Vec<String> {
    let mut paths: Vec<String> = vfs
        .iter()
        .map(|entry| entry.vfs_path.clone())
        .filter(|path| pred(path))
        .collect();
    paths.sort();
    paths
}

fn is_mp_file(path: &str) -> bool {
    if !path.ends_with(".rgd") || path.contains("/campaign/") {
        return false;
    }
    let stem = stem_of(path);
    stem.ends_with("_mp") || stem.contains("_mp_")
}

fn is_building_path(path: &str) -> bool {
    if !is_mp_file(path) || !path.contains("/ebps/races/") || !path.contains("/buildings/") {
        return false;
    }
    const SKIP: [&str; 9] = [
        "wreck",
        "stamper",
        "unbuilt",
        "invisible",
        "invisi",
        "temp_",
        "/props/",
        "__construction__",
        "popcap_",
    ];
    !SKIP.iter().any(|needle| path.contains(needle))
}

fn is_squad_path(path: &str) -> bool {
    if !is_mp_file(path) || !path.contains("/sbps/races/") || path.contains("wreck") {
        return false;
    }
    path.contains("/soldiers/") || path.contains("/vehicles/") || path.contains("/team_weapons/")
}

fn keep_building_role(role: &str) -> bool {
    matches!(
        role,
        "hq" | "production" | "bunker" | "emplacement" | "weapon_rack" | "forward_assembly"
    )
}

fn role_of(path: &str, types: &[String]) -> &'static str {
    if types.iter().any(|kind| kind == "hq") || path.contains("/hq/") {
        "hq"
    } else if path.contains("weapon_rack") {
        "weapon_rack"
    } else if path.contains("emplacement") {
        "emplacement"
    } else if path.contains("bunker") {
        "bunker"
    } else if path.contains("forward") {
        "forward_assembly"
    } else if tier_of(types).is_some() || types.iter().any(|kind| kind == "production_building") {
        "production"
    } else if path.contains("defensive") {
        "defensive"
    } else {
        "other"
    }
}

fn tier_of(types: &[String]) -> Option<&'static str> {
    if types.iter().any(|kind| kind == "hq") {
        Some("hq")
    } else if types.iter().any(|kind| kind == "motor_pool_heavy") {
        Some("t4")
    } else if types.iter().any(|kind| kind == "motor_pool_light") {
        Some("t3")
    } else if types.iter().any(|kind| kind == "armory") {
        Some("t2")
    } else if types.iter().any(|kind| kind == "barracks") {
        Some("t1")
    } else {
        None
    }
}

fn role_ord(role: &str) -> u8 {
    match role {
        "hq" => 0,
        "production" => 1,
        "forward_assembly" => 2,
        "bunker" => 3,
        "emplacement" => 4,
        "weapon_rack" => 5,
        "defensive" => 6,
        _ => 9,
    }
}

fn faction_ord(code: &str) -> u8 {
    FACTIONS
        .iter()
        .position(|faction| *faction == code)
        .unwrap_or(9) as u8
}

fn squad_tree(path: &str) -> Option<&'static str> {
    if path.contains("/soldiers/") {
        Some("soldiers")
    } else if path.contains("/vehicles/") {
        Some("vehicles")
    } else if path.contains("/team_weapons/") {
        Some("team_weapons")
    } else {
        None
    }
}

fn ext_upgrade_stems(root: &RgdTable, ext_name: &str) -> (String, Vec<String>) {
    let Some(ext) = root.get(ext_name).and_then(RgdValue::as_table) else {
        return (String::new(), Vec::new());
    };
    if let Some(list) = ext.get("standard_upgrades").and_then(RgdValue::as_table) {
        let names = ref_list(list, "upgrade");
        if !names.is_empty() {
            return ("standard_upgrades".to_string(), names);
        }
    }
    if let Some(list) = ext.get("upgrades").and_then(RgdValue::as_table) {
        let names = ref_list(list, "upgrade");
        if !names.is_empty() {
            return ("upgrades".to_string(), names);
        }
    }
    let direct = ref_list(ext, "upgrade");
    if direct.is_empty() {
        (String::new(), Vec::new())
    } else {
        ("upgrade".to_string(), direct)
    }
}

fn ref_list(table: &RgdTable, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for value in table.get_all(key) {
        if let Some(text) = value.as_str() {
            let stem = ref_stem(text);
            if !stem.is_empty() {
                push_unique(&mut out, stem);
            }
        }
    }
    out
}

fn best_path(index: &HashMap<String, Vec<String>>, stem: &str, faction: &str) -> Option<String> {
    let paths = index.get(stem)?;
    let mut ranked = paths.clone();
    ranked.sort_by_key(|path| path_rank(path, faction));
    ranked.into_iter().next()
}

fn path_rank(path: &str, faction: &str) -> (u8, u8, u8, usize) {
    let faction_miss = u8::from(!path.contains(&format!("/{faction}/")));
    let side = u8::from(
        path.contains("/pm/") || path.contains("/intel_bulletin/") || path.contains("/campaign/"),
    );
    let commander_penalty = 0;
    (faction_miss, side, commander_penalty, path.len())
}

fn upgrade_path_is_commander(index: &HashMap<String, Vec<String>>, stem: &str) -> bool {
    index.get(stem).is_some_and(|paths| {
        paths.iter().any(|path| {
            path.contains("/commander/")
                && !path.contains("/pm/")
                && !path.contains("/intel_bulletin/")
        })
    })
}

fn faction_hint_from_path(path: &str) -> &str {
    race_of(path).unwrap_or("")
}

fn bag_cost(bag: &RgdTable) -> (f64, f64, f64, f64) {
    let cost = bag
        .get_path(&["time_cost", "cost"])
        .or_else(|| bag.get("cost"))
        .and_then(RgdValue::as_table);
    let time = bag
        .get_path(&["time_cost", "time_seconds"])
        .or_else(|| bag.get("recharge_time"))
        .and_then(as_f64)
        .unwrap_or(0.0);
    (
        cost_field(cost, "manpower"),
        cost_field(cost, "munition"),
        cost_field(cost, "fuel"),
        time,
    )
}

fn command_points_in(table: &RgdTable) -> Option<f64> {
    let mut found = None;
    walk_command(table, &mut found, 0);
    found.map(round6)
}

fn walk_command(table: &RgdTable, found: &mut Option<f64>, depth: usize) {
    if depth > 16 {
        return;
    }
    if let Some(cp) = table.get_path(&["resource", "command"]).and_then(as_f64) {
        *found = Some(found.unwrap_or(0.0).max(cp));
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            walk_command(child, found, depth + 1);
        }
    }
}

fn is_medical_upgrade(stem: &str, icon: &str, label: &str) -> bool {
    is_medical_name(stem) || is_medical_name(icon) || is_medical_name(label)
}

fn is_medical_name(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("medic")
        || lower.contains("medical")
        || lower.contains("healing")
        || lower.contains("infirmary")
        || lower.contains("aid_station")
        || lower.contains("aid station")
    {
        return true;
    }
    let mut rest = lower.as_str();
    while let Some(index) = rest.find("heal") {
        let after = index + 4;
        if rest.as_bytes().get(after).copied() != Some(b't') {
            return true;
        }
        rest = &rest[after..];
    }
    false
}

fn unit_types_of(root: &RgdTable) -> Vec<String> {
    let Some(list) = root
        .get_path(&["type_ext", "unit_type_list"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut types = Vec::new();
    for entry in &list.entries {
        if let Some(value) = entry.value.as_str()
            && !value.is_empty()
        {
            push_unique(&mut types, value.to_string());
        }
    }
    types.sort();
    types
}

fn ui_label_icon(root: &RgdTable, ucs: &UcsTable, ext: &str) -> (String, String) {
    let Some(info) = root
        .get(ext)
        .and_then(RgdValue::as_table)
        .and_then(find_ui_info)
    else {
        return (String::new(), String::new());
    };
    (
        loc_field(ucs, info, "screen_name").unwrap_or_default(),
        str_field(info, "icon_name"),
    )
}

fn find_ui_info(table: &RgdTable) -> Option<&RgdTable> {
    if table.get("screen_name").is_some() || table.get("icon_name").is_some() {
        return Some(table);
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table()
            && let Some(found) = find_ui_info(child)
        {
            return Some(found);
        }
    }
    None
}

fn loc_field(ucs: &UcsTable, table: &RgdTable, key: &str) -> Option<String> {
    table.get(key).and_then(|value| loc_value(ucs, value))
}

fn loc_value(ucs: &UcsTable, value: &RgdValue) -> Option<String> {
    match value {
        RgdValue::Int(id) if *id != 0 => ucs.get(*id).map(|text| text.trim().to_string()),
        RgdValue::Float(id) if *id != 0.0 && id.fract() == 0.0 => {
            ucs.get(*id as i32).map(|text| text.trim().to_string())
        }
        RgdValue::String(text) | RgdValue::WString(text) => ucs
            .resolve_locstring(text)
            .map(|resolved| resolved.trim().to_string())
            .or_else(|| {
                let trimmed = text.trim();
                (!trimmed.is_empty() && trimmed.parse::<i32>().is_err())
                    .then(|| trimmed.to_string())
            }),
        _ => None,
    }
}

fn str_field(table: &RgdTable, key: &str) -> String {
    table
        .get(key)
        .and_then(RgdValue::as_str)
        .unwrap_or("")
        .to_string()
}

fn first_nonempty(values: &[String]) -> String {
    values
        .iter()
        .find(|value| !value.is_empty())
        .cloned()
        .unwrap_or_default()
}

fn cost_field(table: Option<&RgdTable>, key: &str) -> f64 {
    table
        .and_then(|row| row.get(key))
        .and_then(as_f64)
        .unwrap_or(0.0)
}

fn as_f64(value: &RgdValue) -> Option<f64> {
    value
        .as_f32()
        .map(f64::from)
        .or_else(|| value.as_i32().map(f64::from))
}

fn as_i64(value: &RgdValue) -> Option<i64> {
    value
        .as_i32()
        .map(i64::from)
        .or_else(|| as_f64(value).map(|number| number.round() as i64))
}

fn round6(value: f64) -> f64 {
    let rounded = (value * 1_000_000.0).round() / 1_000_000.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        rounded.round()
    } else {
        rounded
    }
}

fn ref_stem(raw: &str) -> String {
    let raw = raw.trim().replace('\\', "/");
    if raw.is_empty() || raw.ends_with(".lua") {
        return String::new();
    }
    let file = raw.rsplit('/').next().unwrap_or(&raw);
    file.strip_suffix(".rgd").unwrap_or(file).to_string()
}

fn stem_of(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".rgd").unwrap_or(file)
}

fn race_of(path: &str) -> Option<&str> {
    let mut parts = path.split('/');
    if parts.next() != Some("attrib") {
        return None;
    }
    let kind = parts.next()?;
    if kind != "ebps"
        && kind != "sbps"
        && kind != "upgrade"
        && kind != "abilities"
        && kind != "commander"
        && kind != "commander_ability"
    {
        return None;
    }
    if kind == "ebps" || kind == "sbps" {
        if parts.next() != Some("races") {
            return None;
        }
        return parts.next();
    }
    parts.next()
}

fn push_unique(out: &mut Vec<String>, value: String) {
    if !value.is_empty() && !out.iter().any(|have| have == &value) {
        out.push(value);
    }
}

fn dedup_strings(values: &mut Vec<String>) {
    let mut seen = BTreeSet::new();
    values.retain(|value| !value.is_empty() && seen.insert(value.clone()));
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<u64> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let file = File::create(path).with_context(|| format!("create {}", path.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(std::fs::metadata(path)?.len())
}

fn repo_root() -> PathBuf {
    normalize_path(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

fn normalize_path(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut out = PathBuf::new();
    for component in abs.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn output_is_inside_repo(path: &Path) -> bool {
    normalize_path(path).starts_with(repo_root())
}

pub(crate) fn ensure_output_outside_repo(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        bail!("export-upgrades-audit output path is empty");
    }
    if output_is_inside_repo(path) {
        bail!(
            "refusing to write the upgrades audit inside the git repo ({})",
            normalize_path(path).display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::protocol::RETAIL_COMMANDERS;
    use poz2_vfs::discover_coh2_install;
    use std::sync::OnceLock;

    #[test]
    fn refuses_output_inside_the_repo() {
        let inside = repo_root().join("crates/poz2-cli/retail-upgrades-audit.json");
        assert!(output_is_inside_repo(&inside));
        let err = ensure_output_outside_repo(&inside).unwrap_err();
        assert!(
            err.to_string().contains("git repo"),
            "unexpected error: {err}"
        );

        let default_out = crate::research_paths::expand(DEFAULT_OUT);
        assert!(!output_is_inside_repo(&default_out));
        assert!(ensure_output_outside_repo(&default_out).is_ok());

        let sibling = repo_root()
            .parent()
            .expect("repo parent")
            .join(format!(
                "{}-decompile/retail-upgrades-audit.json",
                repo_root().file_name().expect("repo name").to_string_lossy()
            ));
        assert!(
            !output_is_inside_repo(&sibling),
            "a sibling directory that starts with the repo name is not inside the repo"
        );

        let dotted = repo_root().join("crates/../retail-upgrades-audit.json");
        assert!(output_is_inside_repo(&dotted));
        assert!(ensure_output_outside_repo(Path::new("")).is_err());
    }

    fn steam() -> Option<&'static UpgradesAudit> {
        static AUDIT: OnceLock<Option<UpgradesAudit>> = OnceLock::new();
        AUDIT
            .get_or_init(|| {
                let Ok(dir) = discover_coh2_install(None) else {
                    eprintln!("skipping upgrades audit: Company of Heroes 2 install not found");
                    return None;
                };
                let vfs = Vfs::mount(&dir, "english").unwrap_or_else(|err| {
                    panic!("mount {}: {err}", dir.display());
                });
                Some(
                    audit_upgrades(&vfs, &dir, "english")
                        .unwrap_or_else(|err| panic!("upgrades audit failed: {err}")),
                )
            })
            .as_ref()
    }

    fn building<'a>(audit: &'a UpgradesAudit, faction: &str, stem: &str) -> &'a BuildingAudit {
        audit
            .buildings
            .iter()
            .find(|building| building.faction == faction && building.stem == stem)
            .unwrap_or_else(|| panic!("missing building {faction}/{stem}"))
    }

    fn squad<'a>(audit: &'a UpgradesAudit, faction: &str, stem: &str) -> &'a SquadAudit {
        audit
            .squads
            .iter()
            .find(|squad| squad.faction == faction && squad.stem == stem)
            .unwrap_or_else(|| panic!("missing squad {faction}/{stem}"))
    }

    fn upgrade<'a>(upgrades: &'a [UpgradeRecord], stem: &str) -> &'a UpgradeRecord {
        upgrades
            .iter()
            .find(|upgrade| upgrade.stem == stem)
            .unwrap_or_else(|| panic!("missing upgrade {stem}"))
    }

    #[test]
    fn live_archive_has_base_medical_british_and_commander_upgrades() {
        let Some(audit) = steam() else {
            return;
        };
        assert_eq!(audit.schema, SCHEMA);
        assert_eq!(audit.summary.commanders, RETAIL_COMMANDERS.len());
        assert_eq!(audit.summary.commanders, 68);
        assert!(
            audit
                .commanders
                .iter()
                .all(|commander| commander.abilities.len() == 5)
        );

        for code in FACTIONS {
            let production = audit
                .buildings
                .iter()
                .filter(|building| {
                    building.faction == code
                        && !building.upgrades.is_empty()
                        && (building.role == "hq" || building.role == "production")
                })
                .count();
            assert!(production > 0, "{code} has no base building upgrades");
        }

        let soviet = building(audit, "soviet", "hq_mp");
        let infirmary = upgrade(&soviet.upgrades, "hq_healing_aura_mp");
        assert!(infirmary.is_medical);
        assert_eq!(infirmary.label, "Field Infirmary");
        assert_eq!(infirmary.cost_manpower, 200.0);
        assert_eq!(infirmary.time_seconds, 25.0);
        assert!(soviet.has_medical_upgrade);

        let bunker = building(audit, "german", "bunker_mp");
        let medic_bunker = upgrade(&bunker.upgrades, "bunker_medic_station_mp");
        assert!(medic_bunker.is_medical);
        assert_eq!(medic_bunker.cost_munition, 60.0);
        assert!(!upgrade(&bunker.upgrades, "bunker_mg42_addition_mp").is_medical);

        let okw = building(audit, "west_german", "heavy_armor_support_mp");
        assert_eq!(okw.label, "Battlegroup Headquarters");
        let field_medics = upgrade(&okw.upgrades, "medic_healing_mp");
        assert!(field_medics.is_medical);
        assert_eq!(field_medics.label, "Field Medics");
        assert_eq!(field_medics.cost_manpower, 50.0);
        assert_eq!(field_medics.cost_fuel, 10.0);

        let forward = building(audit, "british", "brit_forward_hq_mp");
        let forward_medics = upgrade(&forward.upgrades, "advanced_assembly_research_medics_mp");
        assert!(forward_medics.is_medical);
        assert!(forward.has_medical_upgrade);
        assert!(!upgrade(&forward.upgrades, "advanced_assembly_research_repair_mp").is_medical);
        assert!(!upgrade(&forward.upgrades, "fwd_hq_retreat_mp").is_medical);
        assert!(
            audit
                .summary
                .medical_buildings
                .iter()
                .any(|row| row.upgrade_stem == "hq_healing_aura_mp")
                && audit
                    .summary
                    .medical_buildings
                    .iter()
                    .any(|row| row.upgrade_stem == "bunker_medic_station_mp")
                && audit
                    .summary
                    .medical_buildings
                    .iter()
                    .any(|row| row.upgrade_stem == "medic_healing_mp")
                && audit
                    .summary
                    .medical_buildings
                    .iter()
                    .any(|row| row.upgrade_stem == "advanced_assembly_research_medics_mp")
        );

        let hq = building(audit, "british", "british_hq_truck_mp");
        assert_eq!(hq.label, "Field Headquarters");
        for stem in [
            "tech_structure_1_mp",
            "tech_structure_2_mp",
            "tommy_increased_squad_size_mp",
            "tommy_mills_bomb_mp",
            "weapon_rack_unlock_mp",
        ] {
            assert!(
                hq.upgrades.iter().any(|upgrade| upgrade.stem == stem),
                "British HQ missing {stem}"
            );
        }
        let platoon_tech = upgrade(&hq.upgrades, "tech_structure_1_mp");
        assert!(!platoon_tech.is_medical);
        assert_eq!(platoon_tech.label, "Platoon Command Post");
        assert_eq!(platoon_tech.cost_manpower, 180.0);
        assert_eq!(platoon_tech.cost_fuel, 30.0);
        let company_tech = upgrade(&hq.upgrades, "tech_structure_2_mp");
        assert_eq!(company_tech.label, "Company Command Post");
        assert!(
            company_tech
                .required_buildings
                .iter()
                .any(|name| name == "british_building_1_mp")
        );
        assert_eq!(company_tech.cost_manpower, 280.0);
        assert_eq!(company_tech.cost_fuel, 115.0);
        assert_eq!(company_tech.time_seconds, 45.0);

        let platoon = building(audit, "british", "british_building_1_mp");
        assert_eq!(platoon.label, "Platoon Command Post");
        let aec = upgrade(&platoon.upgrades, "platoon_aec_research_building_mp");
        let bofors = upgrade(&platoon.upgrades, "platoon_bofors_research_building_mp");
        assert!(
            aec.forbidden_upgrades.is_empty() && bofors.forbidden_upgrades.is_empty(),
            "platoon research files do not forbid each other"
        );
        assert!(
            aec.added_upgrades
                .iter()
                .any(|name| name == "platoon_aec_research_mp")
        );
        assert_eq!(audit.summary.british_platoon.len(), platoon.upgrades.len());

        let company = building(audit, "british", "british_building_2_mp");
        assert_eq!(company.label, "Company Command Post");
        let hammer = upgrade(&company.upgrades, "company_hammer_building_mp");
        let anvil = upgrade(&company.upgrades, "company_anvil_building_mp");
        assert!(
            hammer
                .forbidden_upgrades
                .iter()
                .any(|name| name == "company_anvil_mp" || name == "company_anvil_building_mp")
        );
        assert!(
            anvil
                .forbidden_upgrades
                .iter()
                .any(|name| name == "company_hammer_mp" || name == "company_hammer_building_mp")
        );
        assert!(!audit.summary.british_hq.is_empty());
        assert!(!audit.summary.british_company.is_empty());

        let grenadiers = squad(audit, "german", "grenadier_squad_mp");
        let ambush = upgrade(&grenadiers.upgrades, "ambush_camou_package");
        assert!(
            ambush.is_commander_gated,
            "ambush package is a commander upgrade"
        );
        assert!(
            ambush
                .commander_upgrades
                .iter()
                .any(|name| name == "ambush_camouflage")
        );
        assert!(ambush.path.contains("/commander/"));

        let assembly = upgrade(&forward.upgrades, "forward_assembly_fhq");
        assert!(assembly.defined_in_commander_tree || assembly.is_commander_gated);
        assert!(assembly.path.contains("/commander/"));

        assert!(
            audit.summary.ability_squad_unlocks > 40,
            "commander squad unlocks {}",
            audit.summary.ability_squad_unlocks
        );
        assert!(audit.summary.commander_gated_squad_upgrades > 0);
        assert!(audit.summary.commander_gated_building_upgrades > 0);
        let guards = audit
            .commanders
            .iter()
            .flat_map(|c| c.abilities.iter())
            .find(|a| a.upgrade_stem == "guard_troops" || a.key == "guard_troops");
        let guards = guards.expect("guard troops commander ability");
        assert!(
            guards
                .grants
                .squads
                .iter()
                .any(|squad| squad.stem == "guards_troops_mp"),
            "guards grants: {:?}",
            guards.grants.squads
        );

        let paratroopers = audit
            .commanders
            .iter()
            .flat_map(|commander| commander.abilities.iter())
            .find(|ability| ability.upgrade_stem == "paratroopers_mp")
            .expect("paratroopers commander ability");
        assert!(
            paratroopers
                .grants
                .squads
                .iter()
                .any(|squad| squad.stem == "paratroopers_plane_paras")
                || paratroopers
                    .grants
                    .abilities
                    .iter()
                    .any(|name| name == "paratroopers_paradrop_mp"),
            "paratroopers grants: {:?}",
            paratroopers.grants
        );
        let pathfinders = audit
            .commanders
            .iter()
            .flat_map(|commander| commander.abilities.iter())
            .find(|ability| ability.upgrade_stem == "pathfinders")
            .expect("pathfinders commander ability");
        assert!(
            pathfinders
                .grants
                .squads
                .iter()
                .any(|squad| squad.stem == "pathfinder_squad_mp"),
            "pathfinders grants: {:?}",
            pathfinders.grants.squads
        );

        let repair = building(audit, "west_german", "light_armor_support_mp");
        if repair
            .upgrades
            .iter()
            .any(|upgrade| upgrade.stem == "repair_engineers_mp")
        {
            assert!(!upgrade(&repair.upgrades, "repair_engineers_mp").is_medical);
        }
    }
}
