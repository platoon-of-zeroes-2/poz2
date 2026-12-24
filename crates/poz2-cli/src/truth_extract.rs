//! Offline retail truth for all five Company of Heroes 2 factions.
//!
//! Reads the mounted Steam archives (RGD attributes, UCS strings, `coh2ui.gfx`) and writes
//! a JSON dump outside the git repo. Popcap is the sum of each loadout entity's
//! `population_ext` only: the squad's own `squad_population_ext` is not added again.
//! HMG suppression is `suppression.amount` times the infantry
//! `weapon_multipliers.suppression_multiplier`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use poz2_art::GfxIconAtlas;
use poz2_rgd::{RgdFile, RgdTable, RgdValue, UcsTable};
use poz2_sim::protocol::{Faction, RETAIL_BULLETINS, RETAIL_COMMANDERS};
use poz2_sim::stats::{
    LiveRetailBulletin, LiveRetailCommander, decode_retail_bulletins, decode_retail_commanders,
};
use poz2_vfs::Vfs;
use serde::Serialize;

/// Default dump path. It lives in the local decompile cache, never in the git repo.
pub const DEFAULT_TRUTH_OUT: &str =
    "~/data-home/ai-data/opencoh2-decompile/retail-truth-all-factions.json";

const SCHEMA: &str = "opencoh2.retail-truth.v1";
const AUDIO_KEYS: [&str; 5] = [
    "audio_event",
    "sound_event",
    "fire_event",
    "audio_event_name",
    "fire_sound",
];

#[derive(Debug, Serialize)]
pub struct ExportSummary {
    pub out_path: PathBuf,
    pub bytes: u64,
    pub elapsed_ms: u128,
    pub truth: RetailTruth,
}

#[derive(Debug, Serialize)]
pub struct RetailTruth {
    pub schema: String,
    pub game: String,
    pub locale: String,
    pub install_dir: String,
    pub ucs_strings: usize,
    pub gfx_parsed: bool,
    pub gfx_sprites: usize,
    pub icons_checked: usize,
    pub icons_resolved_in_gfx: usize,
    pub factions: Vec<FactionTruth>,
    pub cross_check: GlobalCrossCheck,
}

#[derive(Debug, Serialize)]
pub struct GlobalCrossCheck {
    pub commanders_live: usize,
    pub commanders_poz2: usize,
    pub commanders_match: bool,
    pub bulletins_live: usize,
    pub bulletins_poz2: usize,
    pub bulletins_match: bool,
    /// Capped at 24 lines. Empty when every live `server_id` and path matches POZ2.
    pub server_id_mismatches: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct FactionTruth {
    pub code: String,
    pub display_name: String,
    pub squads: Vec<SquadTruth>,
    pub buildings: Vec<BuildingTruth>,
    pub commanders: RosterCrossCheck,
    pub bulletins: RosterCrossCheck,
}

#[derive(Debug, Serialize)]
pub struct RosterCrossCheck {
    pub count: usize,
    pub server_ids: Vec<u32>,
    pub entries: Vec<RosterEntry>,
    pub missing_from_poz2: Vec<u32>,
    pub missing_from_vfs: Vec<u32>,
    pub matches_poz2: bool,
}

#[derive(Debug, Serialize)]
pub struct RosterEntry {
    pub server_id: Option<i64>,
    pub rgd_path: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct SquadTruth {
    pub blueprint: String,
    pub stem: String,
    pub pbgid: i64,
    pub display_name: String,
    pub ui_ext: UiExtTruth,
    pub upgrades: Vec<UpgradeTruth>,
    pub abilities: Vec<AbilityTruth>,
    pub veterancy: Vec<VetRankTruth>,
    pub transport: TransportTruth,
    pub weapons: SquadWeaponsTruth,
    pub cost: CostTruth,
}

#[derive(Debug, Serialize)]
pub struct UiExtTruth {
    pub icon_name: String,
    pub symbol_icon_name: String,
    pub portrait_name: String,
}

#[derive(Debug, Serialize)]
pub struct UpgradeTruth {
    pub blueprint: String,
    pub path: String,
    pub label: String,
    pub cost_manpower: f64,
    pub cost_munition: f64,
    pub cost_fuel: f64,
    pub time_seconds: f64,
    pub applied_by_default: bool,
}

#[derive(Debug, Serialize)]
pub struct AbilityTruth {
    pub blueprint: String,
    pub path: String,
    pub label: String,
    pub cooldown_seconds: f64,
    pub cost_manpower: f64,
    pub cost_munition: f64,
    pub cost_fuel: f64,
}

#[derive(Debug, Serialize)]
pub struct VetRankTruth {
    pub rank: u8,
    pub xp: f64,
}

#[derive(Debug, Serialize)]
pub struct TransportTruth {
    pub num_slots: u32,
    pub num_squad_slots: u32,
}

#[derive(Debug, Serialize)]
pub struct SquadWeaponsTruth {
    pub primary: Option<WeaponTruth>,
    pub secondary: Option<WeaponTruth>,
    pub others: Vec<WeaponTruth>,
}

#[derive(Debug, Serialize)]
pub struct WeaponTruth {
    pub blueprint: String,
    pub path: String,
    pub damage: f64,
    pub penetration: PenetrationTruth,
    pub suppression: f64,
    pub nearby_suppression_radius: f64,
    pub cooldown: f64,
    pub range: f64,
    pub audio_event: String,
}

#[derive(Debug, Serialize)]
pub struct PenetrationTruth {
    pub near: f64,
    pub mid: f64,
    pub far: f64,
}

#[derive(Debug, Serialize)]
pub struct CostTruth {
    pub manpower: f64,
    pub fuel: f64,
    pub munition: f64,
    pub popcap: f64,
    pub build_time_seconds: f64,
}

#[derive(Debug, Serialize)]
pub struct BuildingTruth {
    pub blueprint: String,
    pub stem: String,
    pub tier: String,
    pub pbgid: i64,
    pub display_name: String,
    pub icon_name: String,
    pub symbol_icon_name: String,
    pub unit_types: Vec<String>,
    pub trainable_squads: Vec<TrainableSquad>,
    pub tech_upgrades: Vec<UpgradeTruth>,
    pub construction_menus: Vec<ConstructionBinding>,
    pub cost: CostTruth,
}

#[derive(Debug, Serialize)]
pub struct TrainableSquad {
    pub squad: String,
    pub path: String,
    pub ui_position: i32,
    pub spawn_at_map_entry_point: bool,
}

#[derive(Debug, Serialize)]
pub struct ConstructionBinding {
    pub menu: String,
    pub ui_position: i32,
    pub squad_blueprint: String,
    pub squad_stem: String,
}

struct PendingBind {
    ebp: String,
    menu: String,
    ui_position: i32,
    squad_blueprint: String,
    squad_stem: String,
}

struct Catalog<'a> {
    vfs: &'a Vfs,
    ebps: HashMap<String, Vec<String>>,
    sbps: HashMap<String, Vec<String>>,
    weapon: HashMap<String, Vec<String>>,
    ability: HashMap<String, Vec<String>>,
    upgrade: HashMap<String, Vec<String>>,
    slot_item: HashMap<String, Vec<String>>,
    cache: HashMap<String, Option<RgdFile>>,
}

/// Extract retail truth and write pretty JSON. Refuses any path inside the git repo before
/// reading attributes, so a bad `--out` does no archive work beyond the already-mounted VFS.
pub fn export_truth(
    vfs: &Vfs,
    install_dir: &Path,
    locale: &str,
    out: &Path,
) -> Result<ExportSummary> {
    ensure_output_outside_repo(out)?;
    let started = Instant::now();
    let truth = extract_retail_truth(vfs, install_dir, locale)?;
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let file = File::create(out).with_context(|| format!("creating {}", out.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, &truth)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    let bytes = std::fs::metadata(out)
        .with_context(|| format!("stat {}", out.display()))?
        .len();
    Ok(ExportSummary {
        out_path: out.to_path_buf(),
        bytes,
        elapsed_ms: started.elapsed().as_millis(),
        truth,
    })
}

pub fn print_summary(summary: &ExportSummary) {
    let truth = &summary.truth;
    let cross = &truth.cross_check;
    println!(
        "Wrote {} ({} bytes) in {} ms",
        summary.out_path.display(),
        summary.bytes,
        summary.elapsed_ms
    );
    println!(
        "UCS strings: {}    GFX sprites: {} (parsed: {})    icons {}/{} resolved",
        truth.ucs_strings,
        truth.gfx_sprites,
        truth.gfx_parsed,
        truth.icons_resolved_in_gfx,
        truth.icons_checked
    );
    println!(
        "Commanders: live {} / POZ2 {} match {}",
        cross.commanders_live,
        cross.commanders_poz2,
        yes_no(cross.commanders_match)
    );
    println!(
        "Bulletins:  live {} / POZ2 {} match {}",
        cross.bulletins_live,
        cross.bulletins_poz2,
        yes_no(cross.bulletins_match)
    );
    println!();
    println!(
        "{:<22} {:>7} {:>9} {:>9} {:>9} {:>11} {:>9}  tiers",
        "FACTION", "SQUADS", "BUILDINGS", "UPGRADES", "ABILITIES", "COMMANDERS", "BULLETINS"
    );
    for faction in &truth.factions {
        let squad_upgrades: usize = faction.squads.iter().map(|s| s.upgrades.len()).sum();
        let tech_upgrades: usize = faction
            .buildings
            .iter()
            .map(|b| b.tech_upgrades.len())
            .sum();
        let abilities: usize = faction.squads.iter().map(|s| s.abilities.len()).sum();
        println!(
            "{:<22} {:>7} {:>9} {:>9} {:>9} {:>11} {:>9}  {}",
            faction.display_name,
            faction.squads.len(),
            faction.buildings.len(),
            squad_upgrades + tech_upgrades,
            abilities,
            faction.commanders.count,
            faction.bulletins.count,
            tier_summary(&faction.buildings)
        );
        println!(
            "  roster match  commanders {}   bulletins {}",
            yes_no(faction.commanders.matches_poz2),
            yes_no(faction.bulletins.matches_poz2)
        );
    }
}

pub(crate) fn extract_retail_truth(
    vfs: &Vfs,
    install_dir: &Path,
    locale: &str,
) -> Result<RetailTruth> {
    let ucs = UcsTable::load_from_coh2_dir(install_dir, locale)
        .with_context(|| format!("loading UCS locale {locale} from {}", install_dir.display()))?;
    let mut catalog = Catalog::index(vfs);
    let mut icons = HashSet::new();
    let mut built = Vec::new();
    for faction in Faction::all() {
        let (squads, buildings) = extract_faction(&mut catalog, &ucs, faction, &mut icons)
            .with_context(|| format!("extracting {}", faction.code()))?;
        built.push((faction, squads, buildings));
    }

    let live_commanders = decode_retail_commanders(vfs);
    let live_bulletins = decode_retail_bulletins(vfs);
    for commander in &live_commanders {
        remember_icon(&mut icons, &commander.portrait_icon);
    }
    for bulletin in &live_bulletins {
        remember_icon(&mut icons, &bulletin.icon);
    }

    let factions = built
        .into_iter()
        .map(|(faction, squads, buildings)| FactionTruth {
            code: faction.code().to_string(),
            display_name: faction.display_name().to_string(),
            squads,
            buildings,
            commanders: roster_for_commanders(&live_commanders, faction),
            bulletins: roster_for_bulletins(&live_bulletins, faction),
        })
        .collect();

    let gfx = GfxIconAtlas::parse_from_vfs(vfs);
    let (icons_checked, icons_resolved_in_gfx) = match &gfx {
        Some(atlas) => {
            let mut resolved = 0usize;
            for name in &icons {
                if icon_in_gfx(atlas, name) {
                    resolved += 1;
                }
            }
            (icons.len(), resolved)
        }
        None => (icons.len(), 0),
    };

    let cross_check = global_cross_check(&live_commanders, &live_bulletins);
    Ok(RetailTruth {
        schema: SCHEMA.to_string(),
        game: "Company of Heroes 2".to_string(),
        locale: locale.to_string(),
        install_dir: install_dir.display().to_string(),
        ucs_strings: ucs.len(),
        gfx_parsed: gfx.is_some(),
        gfx_sprites: gfx.as_ref().map(GfxIconAtlas::sprite_count).unwrap_or(0),
        icons_checked,
        icons_resolved_in_gfx,
        factions,
        cross_check,
    })
}

fn extract_faction(
    catalog: &mut Catalog<'_>,
    ucs: &UcsTable,
    faction: Faction,
    icons: &mut HashSet<String>,
) -> Result<(Vec<SquadTruth>, Vec<BuildingTruth>)> {
    let code = faction.code();
    let squad_prefix = format!("attrib/sbps/races/{code}/");
    let building_prefix = format!("attrib/ebps/races/{code}/buildings/base_building/");
    let mut squad_paths = Vec::new();
    let mut building_paths = Vec::new();
    for entry in catalog.vfs.iter() {
        let path = entry.vfs_path.as_str();
        if !path.ends_with("_mp.rgd") || path.contains("/campaign/") {
            continue;
        }
        if path.starts_with(&squad_prefix) {
            squad_paths.push(path.to_string());
        } else if path.starts_with(&building_prefix) && !excluded_building(path) {
            building_paths.push(path.to_string());
        }
    }
    squad_paths.sort();
    building_paths.sort();

    let mut squads = Vec::new();
    let mut binds = Vec::new();
    for path in &squad_paths {
        if let Some(squad) = extract_squad(catalog, ucs, code, path, icons, &mut binds) {
            squads.push(squad);
        }
    }
    squads.sort_by(|a, b| a.blueprint.cmp(&b.blueprint));

    let mut buildings = Vec::new();
    for path in &building_paths {
        if let Some(building) = extract_building(catalog, ucs, code, path, icons) {
            buildings.push(building);
        }
    }
    for building in &mut buildings {
        let mut menus: Vec<ConstructionBinding> = binds
            .iter()
            .filter(|bind| bind.ebp == building.stem)
            .map(|bind| ConstructionBinding {
                menu: bind.menu.clone(),
                ui_position: bind.ui_position,
                squad_blueprint: bind.squad_blueprint.clone(),
                squad_stem: bind.squad_stem.clone(),
            })
            .collect();
        menus.sort_by(|a, b| {
            (&a.menu, a.ui_position, &a.squad_stem).cmp(&(&b.menu, b.ui_position, &b.squad_stem))
        });
        menus.dedup_by(|a, b| {
            a.menu == b.menu && a.ui_position == b.ui_position && a.squad_stem == b.squad_stem
        });
        building.construction_menus = menus;
    }
    buildings
        .sort_by(|a, b| (tier_ord(&a.tier), &a.blueprint).cmp(&(tier_ord(&b.tier), &b.blueprint)));
    Ok((squads, buildings))
}

fn extract_squad(
    catalog: &mut Catalog<'_>,
    ucs: &UcsTable,
    faction: &str,
    path: &str,
    icons: &mut HashSet<String>,
    binds: &mut Vec<PendingBind>,
) -> Option<SquadTruth> {
    let stem = stem_of(path)?.to_string();
    let facts = {
        let rgd = catalog.rgd(path)?;
        squad_facts(&rgd.root, ucs)
    };
    remember_icon(icons, &facts.ui.icon_name);
    remember_icon(icons, &facts.ui.symbol_icon_name);
    remember_icon(icons, &facts.ui.portrait_name);

    for group in &facts.construction {
        for item in &group.items {
            binds.push(PendingBind {
                ebp: item.ebp.clone(),
                menu: group.menu.clone(),
                ui_position: item.ui_position,
                squad_blueprint: path.to_string(),
                squad_stem: stem.clone(),
            });
        }
    }

    let mut cost = CostTruth {
        manpower: 0.0,
        fuel: 0.0,
        munition: 0.0,
        popcap: 0.0,
        build_time_seconds: 0.0,
    };
    let mut transport = TransportTruth {
        num_slots: 0,
        num_squad_slots: 0,
    };
    let mut weapon_stems = Vec::new();
    for (count, entity_stem) in &facts.loadout {
        let Some(entity_path) = best_path(&catalog.ebps, entity_stem, Some(faction)) else {
            continue;
        };
        let entity_path = entity_path.clone();
        let entity = {
            let rgd = match catalog.rgd(&entity_path) {
                Some(rgd) => rgd,
                None => continue,
            };
            entity_facts(&rgd.root)
        };
        let n = f64::from(*count);
        cost.manpower += entity.manpower * n;
        cost.munition += entity.munition * n;
        cost.fuel += entity.fuel * n;
        cost.build_time_seconds += entity.time_seconds * n;
        cost.popcap += entity.popcap * n;
        if entity.num_slots > transport.num_slots
            || (entity.num_slots == transport.num_slots
                && entity.num_squad_slots > transport.num_squad_slots)
        {
            transport.num_slots = entity.num_slots;
            transport.num_squad_slots = entity.num_squad_slots;
        }
        for weapon in entity.weapons {
            push_unique(&mut weapon_stems, &weapon);
        }
    }
    if facts.squad_slots > transport.num_slots {
        transport.num_slots = facts.squad_slots;
        transport.num_squad_slots = facts.squad_squad_slots;
    }
    cost.manpower = round6(cost.manpower);
    cost.munition = round6(cost.munition);
    cost.fuel = round6(cost.fuel);
    cost.popcap = round6(cost.popcap);
    cost.build_time_seconds = round6(cost.build_time_seconds);

    for upgrade_stem in &facts.apply_upgrades {
        for weapon in weapons_from_upgrade(catalog, faction, upgrade_stem) {
            push_unique(&mut weapon_stems, &weapon);
        }
    }

    let mut weapons = Vec::new();
    for weapon_stem in &weapon_stems {
        if let Some(weapon) = resolve_weapon(catalog, faction, weapon_stem) {
            weapons.push(weapon);
        }
    }
    let mut weapons_iter = weapons.into_iter();
    let weapon_block = SquadWeaponsTruth {
        primary: weapons_iter.next(),
        secondary: weapons_iter.next(),
        others: weapons_iter.collect(),
    };

    let mut upgrades = Vec::new();
    for upgrade_stem in &facts.purchased_upgrades {
        if let Some(row) = resolve_upgrade(catalog, ucs, faction, upgrade_stem, false) {
            push_upgrade(&mut upgrades, row);
        }
    }
    for upgrade_stem in &facts.apply_upgrades {
        if let Some(row) = resolve_upgrade(catalog, ucs, faction, upgrade_stem, true) {
            push_upgrade(&mut upgrades, row);
        }
    }

    let mut abilities = Vec::new();
    for ability_stem in &facts.abilities {
        if let Some(row) = resolve_ability(catalog, ucs, faction, ability_stem) {
            if abilities
                .iter()
                .any(|a: &AbilityTruth| a.blueprint == row.blueprint)
            {
                continue;
            }
            abilities.push(row);
        }
    }

    Some(SquadTruth {
        blueprint: path.to_string(),
        stem,
        pbgid: facts.pbgid,
        display_name: facts.display_name,
        ui_ext: facts.ui,
        upgrades,
        abilities,
        veterancy: facts.veterancy,
        transport,
        weapons: weapon_block,
        cost,
    })
}

fn extract_building(
    catalog: &mut Catalog<'_>,
    ucs: &UcsTable,
    faction: &str,
    path: &str,
    icons: &mut HashSet<String>,
) -> Option<BuildingTruth> {
    let stem = stem_of(path)?.to_string();
    let facts = {
        let rgd = catalog.rgd(path)?;
        building_facts(&rgd.root, ucs)
    };
    let tier = tier_of(&facts.unit_types)?.to_string();
    remember_icon(icons, &facts.icon_name);
    remember_icon(icons, &facts.symbol_icon_name);

    let mut trainable = Vec::new();
    for spawn in &facts.spawns {
        let squad_path = best_path(&catalog.sbps, &spawn.squad, Some(faction)).unwrap_or_default();
        trainable.push(TrainableSquad {
            squad: spawn.squad.clone(),
            path: squad_path,
            ui_position: spawn.ui_position,
            spawn_at_map_entry_point: spawn.at_entry,
        });
    }
    trainable.sort_by(|a, b| (a.ui_position, &a.squad).cmp(&(b.ui_position, &b.squad)));

    let mut tech_upgrades = Vec::new();
    for upgrade_stem in &facts.upgrades {
        if let Some(row) = resolve_upgrade(catalog, ucs, faction, upgrade_stem, false) {
            push_upgrade(&mut tech_upgrades, row);
        }
    }
    tech_upgrades.sort_by(|a, b| a.blueprint.cmp(&b.blueprint));

    Some(BuildingTruth {
        blueprint: path.to_string(),
        stem,
        tier,
        pbgid: facts.pbgid,
        display_name: facts.display_name,
        icon_name: facts.icon_name,
        symbol_icon_name: facts.symbol_icon_name,
        unit_types: facts.unit_types,
        trainable_squads: trainable,
        tech_upgrades,
        construction_menus: Vec::new(),
        cost: facts.cost,
    })
}

struct SquadFacts {
    pbgid: i64,
    display_name: String,
    ui: UiExtTruth,
    purchased_upgrades: Vec<String>,
    apply_upgrades: Vec<String>,
    abilities: Vec<String>,
    veterancy: Vec<VetRankTruth>,
    loadout: Vec<(u32, String)>,
    construction: Vec<ConstructGroup>,
    squad_slots: u32,
    squad_squad_slots: u32,
}

struct ConstructGroup {
    menu: String,
    items: Vec<ConstructItem>,
}

struct ConstructItem {
    ebp: String,
    ui_position: i32,
}

struct SpawnFact {
    squad: String,
    ui_position: i32,
    at_entry: bool,
}

struct BuildingFacts {
    pbgid: i64,
    display_name: String,
    icon_name: String,
    symbol_icon_name: String,
    unit_types: Vec<String>,
    spawns: Vec<SpawnFact>,
    upgrades: Vec<String>,
    cost: CostTruth,
}

struct EntityFacts {
    manpower: f64,
    munition: f64,
    fuel: f64,
    time_seconds: f64,
    popcap: f64,
    num_slots: u32,
    num_squad_slots: u32,
    weapons: Vec<String>,
}

fn squad_facts(root: &RgdTable, ucs: &UcsTable) -> SquadFacts {
    let (display_name, ui) = squad_ui(root, ucs);
    let purchased_upgrades = ext_refs(root, "squad_upgrade_ext", "upgrades", "upgrade");
    let apply_upgrades = ext_refs(root, "squad_upgrade_apply_ext", "upgrades", "upgrade");
    let abilities = ext_refs(root, "squad_ability_ext", "abilities", "ability");
    let veterancy = veterancy_of(root);
    let loadout = loadout_of(root);
    let construction = construction_of(root);
    let (squad_slots, squad_squad_slots) = squad_transport(root);
    SquadFacts {
        pbgid: pbgid_of(root),
        display_name,
        ui,
        purchased_upgrades,
        apply_upgrades,
        abilities,
        veterancy,
        loadout,
        construction,
        squad_slots,
        squad_squad_slots,
    }
}

fn building_facts(root: &RgdTable, ucs: &UcsTable) -> BuildingFacts {
    let ui = root.get("ui_ext").and_then(RgdValue::as_table);
    let display_name = ui
        .and_then(|t| loc_field(ucs, t, "screen_name"))
        .unwrap_or_default();
    let icon_name = ui.map(|t| str_field(t, "icon_name")).unwrap_or_default();
    let symbol_icon_name = ui
        .map(|t| str_field(t, "symbol_icon_name"))
        .unwrap_or_default();
    let unit_types = unit_types_of(root);
    let spawns = spawns_of(root);
    let upgrades = ext_refs(root, "upgrade_ext", "standard_upgrades", "upgrade");
    let (manpower, munition, fuel, time_seconds, popcap) = cost_of(root);
    BuildingFacts {
        pbgid: pbgid_of(root),
        display_name,
        icon_name,
        symbol_icon_name,
        unit_types,
        spawns,
        upgrades,
        cost: CostTruth {
            manpower: round6(manpower),
            fuel: round6(fuel),
            munition: round6(munition),
            popcap: round6(popcap),
            build_time_seconds: round6(time_seconds),
        },
    }
}

fn entity_facts(root: &RgdTable) -> EntityFacts {
    let (manpower, munition, fuel, time_seconds, popcap) = cost_of(root);
    let (num_slots, num_squad_slots) = hold_of(root);
    EntityFacts {
        manpower,
        munition,
        fuel,
        time_seconds,
        popcap,
        num_slots,
        num_squad_slots,
        weapons: hardpoint_weapons(root),
    }
}

fn squad_ui(root: &RgdTable, ucs: &UcsTable) -> (String, UiExtTruth) {
    let Some(info) = root
        .get("squad_ui_ext")
        .and_then(RgdValue::as_table)
        .and_then(find_ui_info)
    else {
        return (String::new(), empty_ui());
    };
    let display_name = loc_field(ucs, info, "screen_name").unwrap_or_default();
    let portrait = first_nonempty(&[
        str_field(info, "portrait_name_summer"),
        str_field(info, "portrait_name_winter"),
        str_field(info, "portrait_name"),
        str_field(info, "portrait_icon_summer"),
    ]);
    (
        display_name,
        UiExtTruth {
            icon_name: str_field(info, "icon_name"),
            symbol_icon_name: str_field(info, "symbol_icon_name"),
            portrait_name: portrait,
        },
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

fn veterancy_of(root: &RgdTable) -> Vec<VetRankTruth> {
    let Some(ext) = root.get("squad_veterancy_ext").and_then(RgdValue::as_table) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_veterancy(ext, &mut out, 0);
    out
}

fn collect_veterancy(table: &RgdTable, out: &mut Vec<VetRankTruth>, depth: usize) -> bool {
    if depth > 24 {
        return false;
    }
    let ranks: Vec<_> = table.get_all("veterancy_rank").collect();
    if !ranks.is_empty() {
        let mut rank = 0u8;
        for value in ranks {
            let Some(row) = value.as_table() else {
                continue;
            };
            rank += 1;
            let xp = row.get("experience_value").and_then(as_f64).unwrap_or(0.0);
            out.push(VetRankTruth {
                rank,
                xp: round6(xp),
            });
        }
        return !out.is_empty();
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table()
            && collect_veterancy(child, out, depth + 1)
        {
            return true;
        }
    }
    false
}

fn loadout_of(root: &RgdTable) -> Vec<(u32, String)> {
    let Some(list) = root
        .get_path(&["squad_loadout_ext", "unit_list"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_loadout(list, &mut out, 0);
    out
}

fn collect_loadout(table: &RgdTable, out: &mut Vec<(u32, String)>, depth: usize) {
    if depth > 24 {
        return;
    }
    if let (Some(num), Some(kind)) = (
        table.get("num").and_then(as_f64),
        table.get("type").and_then(RgdValue::as_str),
    ) && num > 0.0
        && !kind.is_empty()
    {
        out.push((num.round() as u32, ref_stem(kind)));
        return;
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            collect_loadout(child, out, depth + 1);
        }
    }
}

fn construction_of(root: &RgdTable) -> Vec<ConstructGroup> {
    let Some(groups) = root
        .get_path(&["squad_engineer_ext", "construction_groups"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_construction(groups, &mut out, 0);
    out
}

fn collect_construction(table: &RgdTable, out: &mut Vec<ConstructGroup>, depth: usize) {
    if depth > 24 {
        return;
    }
    if let Some(menu) = table.get("construction_menu").and_then(RgdValue::as_str)
        && !menu.is_empty()
    {
        let mut items = Vec::new();
        collect_ebp_items(table, &mut items, 0);
        out.push(ConstructGroup {
            menu: menu.to_string(),
            items,
        });
        return;
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            collect_construction(child, out, depth + 1);
        }
    }
}

fn collect_ebp_items(table: &RgdTable, out: &mut Vec<ConstructItem>, depth: usize) {
    if depth > 24 {
        return;
    }
    if let Some(ebp) = table.get("ebp").and_then(RgdValue::as_str)
        && !ebp.is_empty()
    {
        let ui = table
            .get("ui_position")
            .and_then(as_f64)
            .unwrap_or(0.0)
            .round() as i32;
        out.push(ConstructItem {
            ebp: ref_stem(ebp),
            ui_position: ui,
        });
        return;
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            collect_ebp_items(child, out, depth + 1);
        }
    }
}

fn spawns_of(root: &RgdTable) -> Vec<SpawnFact> {
    let Some(items) = root
        .get_path(&["spawner_ext", "spawn_items"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_spawns(items, &mut out, 0);
    out
}

fn collect_spawns(table: &RgdTable, out: &mut Vec<SpawnFact>, depth: usize) {
    if depth > 24 {
        return;
    }
    if let Some(squad) = table.get("squad").and_then(RgdValue::as_str)
        && !squad.is_empty()
    {
        let ui = table
            .get("ui_position")
            .and_then(as_f64)
            .unwrap_or(0.0)
            .round() as i32;
        let at_entry = table
            .get("spawn_at_map_entry_point")
            .and_then(RgdValue::as_bool)
            .unwrap_or(false);
        out.push(SpawnFact {
            squad: ref_stem(squad),
            ui_position: ui,
            at_entry,
        });
        return;
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            collect_spawns(child, out, depth + 1);
        }
    }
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
            types.push(value.to_string());
        }
    }
    types.sort();
    types.dedup();
    types
}

fn tier_of(types: &[String]) -> Option<&'static str> {
    if types.iter().any(|t| t == "hq") {
        Some("hq")
    } else if types.iter().any(|t| t == "motor_pool_heavy") {
        Some("t4")
    } else if types.iter().any(|t| t == "motor_pool_light") {
        Some("t3")
    } else if types.iter().any(|t| t == "armory") {
        Some("t2")
    } else if types.iter().any(|t| t == "barracks") {
        Some("t1")
    } else {
        None
    }
}

fn ext_refs(root: &RgdTable, ext: &str, list_key: &str, item_key: &str) -> Vec<String> {
    let Some(ext) = root.get(ext).and_then(RgdValue::as_table) else {
        return Vec::new();
    };
    if let Some(list) = ext.get(list_key).and_then(RgdValue::as_table) {
        let names = ref_names(list, item_key);
        if !names.is_empty() {
            return names;
        }
    }
    ref_names(ext, item_key)
}

fn ref_names(table: &RgdTable, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for value in table.get_all(key) {
        if let Some(text) = value.as_str() {
            let stem = ref_stem(text);
            if !stem.is_empty() {
                push_unique(&mut out, &stem);
            }
        }
    }
    out
}

fn hardpoint_weapons(root: &RgdTable) -> Vec<String> {
    let Some(hardpoints) = root
        .get_path(&["combat_ext", "hardpoints"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in &hardpoints.entries {
        let Some(hardpoint) = entry.value.as_table() else {
            continue;
        };
        let Some(table) = hardpoint.get("weapon_table").and_then(RgdValue::as_table) else {
            continue;
        };
        for weapon_entry in &table.entries {
            let Some(weapon) = weapon_entry.value.as_table() else {
                continue;
            };
            if let Some(name) = weapon.get("weapon").and_then(RgdValue::as_str)
                && !name.is_empty()
            {
                push_unique(&mut out, &ref_stem(name));
            }
        }
    }
    out
}

fn weapons_from_upgrade(catalog: &mut Catalog<'_>, faction: &str, stem: &str) -> Vec<String> {
    let Some(path) = best_path(&catalog.upgrade, stem, Some(faction)) else {
        return Vec::new();
    };
    let path = path.clone();
    let slots = {
        let Some(rgd) = catalog.rgd(&path) else {
            return Vec::new();
        };
        deep_ref_names(&rgd.root, "slot_item")
    };
    let mut weapons = Vec::new();
    for slot in slots {
        let Some(slot_path) = best_path(&catalog.slot_item, &slot, Some(faction)) else {
            continue;
        };
        let slot_path = slot_path.clone();
        let Some(rgd) = catalog.rgd(&slot_path) else {
            continue;
        };
        if let Some(weapon) = rgd
            .root
            .get_path(&["slot_item_bag", "weapon", "weapon"])
            .and_then(RgdValue::as_str)
            && !weapon.is_empty()
        {
            push_unique(&mut weapons, &ref_stem(weapon));
        }
    }
    weapons
}

fn deep_ref_names(table: &RgdTable, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    collect_deep_refs(table, key, &mut out, 0);
    out
}

fn collect_deep_refs(table: &RgdTable, key: &str, out: &mut Vec<String>, depth: usize) {
    if depth > 16 {
        return;
    }
    for value in table.get_all(key) {
        if let Some(text) = value.as_str() {
            let stem = ref_stem(text);
            if !stem.is_empty() {
                push_unique(out, &stem);
            }
        }
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            collect_deep_refs(child, key, out, depth + 1);
        }
    }
}

fn resolve_weapon(catalog: &mut Catalog<'_>, faction: &str, stem: &str) -> Option<WeaponTruth> {
    let path = best_path(&catalog.weapon, stem, Some(faction))?.clone();
    let rgd = catalog.rgd(&path)?;
    Some(weapon_truth(&rgd.root, stem, &path))
}

fn weapon_truth(root: &RgdTable, stem: &str, path: &str) -> WeaponTruth {
    let bag = root.get("weapon_bag").and_then(RgdValue::as_table);
    let damage = bag.and_then(damage_of).unwrap_or(0.0);
    let penetration = bag
        .and_then(|b| b.get("penetration"))
        .and_then(RgdValue::as_table)
        .map(penetration_of)
        .unwrap_or(PenetrationTruth {
            near: 0.0,
            mid: 0.0,
            far: 0.0,
        });
    let cooldown = bag
        .and_then(|b| b.get("cooldown"))
        .and_then(RgdValue::as_table)
        .and_then(duration_avg)
        .unwrap_or(0.0);
    let range = bag.and_then(range_of).unwrap_or(0.0);
    let (suppression, nearby) = bag.map(suppression_of).unwrap_or((0.0, 0.0));
    let audio_event = bag.map(audio_of).unwrap_or_default();
    WeaponTruth {
        blueprint: stem.to_string(),
        path: path.to_string(),
        damage: round6(damage),
        penetration: PenetrationTruth {
            near: round6(penetration.near),
            mid: round6(penetration.mid),
            far: round6(penetration.far),
        },
        suppression: round6(suppression),
        nearby_suppression_radius: round6(nearby),
        cooldown: round6(cooldown),
        range: round6(range),
        audio_event,
    }
}

fn damage_of(bag: &RgdTable) -> Option<f64> {
    let damage = bag.get("damage")?.as_table()?;
    let min = damage.get("min").and_then(as_f64).unwrap_or(0.0);
    let max = damage.get("max").and_then(as_f64).unwrap_or(0.0);
    let avg = if min > 0.0 && max > 0.0 {
        (min + max) * 0.5
    } else {
        max.max(min)
    };
    (avg > 0.0).then_some(avg)
}

fn penetration_of(table: &RgdTable) -> PenetrationTruth {
    PenetrationTruth {
        near: table.get("near").and_then(as_f64).unwrap_or(0.0),
        mid: table.get("mid").and_then(as_f64).unwrap_or(0.0),
        far: table.get("far").and_then(as_f64).unwrap_or(0.0),
    }
}

fn range_of(bag: &RgdTable) -> Option<f64> {
    let range = bag.get("range")?.as_table()?;
    let max = range.get("max").and_then(as_f64).unwrap_or(0.0);
    if max > 0.0 {
        return Some(max);
    }
    range
        .get_path(&["distance", "far"])
        .and_then(as_f64)
        .filter(|n| *n > 0.0)
}

fn duration_avg(table: &RgdTable) -> Option<f64> {
    let duration = table.get("duration")?;
    if let Some(n) = as_f64(duration) {
        return Some(n);
    }
    let row = duration.as_table()?;
    let min = row.get("min").and_then(as_f64).unwrap_or(0.0);
    let max = row.get("max").and_then(as_f64).unwrap_or(min);
    Some((min + max) * 0.5)
}

/// Retail HMG files store a tiny `suppression.amount` that the infantry target row scales.
fn suppression_of(bag: &RgdTable) -> (f64, f64) {
    let multiplier = bag
        .get("target_type_table")
        .and_then(RgdValue::as_table)
        .and_then(|table| {
            table.entries.iter().find_map(|entry| {
                let row = entry.value.as_table()?;
                let unit_type = row.get("unit_type").and_then(RgdValue::as_str)?;
                if unit_type.eq_ignore_ascii_case("infantry") {
                    row.get_path(&["weapon_multipliers", "suppression_multiplier"])
                        .and_then(as_f64)
                        .filter(|n| *n > 0.0)
                } else {
                    None
                }
            })
        })
        .unwrap_or(1.0);
    let amount = bag
        .get_path(&["suppression", "amount"])
        .and_then(as_f64)
        .unwrap_or(0.0);
    let nearby = bag
        .get_path(&["suppression", "nearby_suppression_radius"])
        .and_then(as_f64)
        .unwrap_or(0.0);
    let suppression = if amount > 0.0 {
        amount * multiplier
    } else {
        0.0
    };
    (suppression, nearby.max(0.0))
}

fn audio_of(bag: &RgdTable) -> String {
    if let Some(found) = audio_key(bag) {
        return found;
    }
    for key in ["fire", "burst"] {
        if let Some(child) = bag.get(key).and_then(RgdValue::as_table)
            && let Some(found) = audio_key(child)
        {
            return found;
        }
    }
    String::new()
}

fn audio_key(table: &RgdTable) -> Option<String> {
    for key in AUDIO_KEYS {
        if let Some(value) = table.get(key).and_then(RgdValue::as_str)
            && !value.is_empty()
        {
            return Some(value.to_string());
        }
    }
    None
}

fn resolve_upgrade(
    catalog: &mut Catalog<'_>,
    ucs: &UcsTable,
    faction: &str,
    stem: &str,
    applied_by_default: bool,
) -> Option<UpgradeTruth> {
    let path = best_path(&catalog.upgrade, stem, Some(faction))?.clone();
    let rgd = catalog.rgd(&path)?;
    let bag = rgd.root.get("upgrade_bag").and_then(RgdValue::as_table);
    let cost = bag
        .and_then(|b| b.get_path(&["time_cost", "cost"]))
        .and_then(RgdValue::as_table);
    let time_seconds = bag
        .and_then(|b| b.get_path(&["time_cost", "time_seconds"]))
        .and_then(as_f64)
        .unwrap_or(0.0);
    let label = bag
        .and_then(|b| b.get("ui_info"))
        .and_then(RgdValue::as_table)
        .and_then(|ui| loc_field(ucs, ui, "screen_name"))
        .unwrap_or_default();
    Some(UpgradeTruth {
        blueprint: stem.to_string(),
        path,
        label,
        cost_manpower: round6(cost_field(cost, "manpower")),
        cost_munition: round6(cost_field(cost, "munition")),
        cost_fuel: round6(cost_field(cost, "fuel")),
        time_seconds: round6(time_seconds),
        applied_by_default,
    })
}

fn resolve_ability(
    catalog: &mut Catalog<'_>,
    ucs: &UcsTable,
    faction: &str,
    stem: &str,
) -> Option<AbilityTruth> {
    let path = best_path(&catalog.ability, stem, Some(faction))?.clone();
    let rgd = catalog.rgd(&path)?;
    let bag = rgd.root.get("ability_bag").and_then(RgdValue::as_table);
    let cost = bag.and_then(|b| b.get("cost")).and_then(RgdValue::as_table);
    let cooldown = bag
        .and_then(|b| {
            b.get("recharge_time")
                .and_then(as_f64)
                .or_else(|| b.get("cooldown").and_then(as_f64))
        })
        .unwrap_or(0.0);
    let label = bag
        .and_then(|b| b.get("ui_info"))
        .and_then(RgdValue::as_table)
        .and_then(|ui| loc_field(ucs, ui, "screen_name"))
        .unwrap_or_default();
    Some(AbilityTruth {
        blueprint: stem.to_string(),
        path,
        label,
        cooldown_seconds: round6(cooldown),
        cost_manpower: round6(cost_field(cost, "manpower")),
        cost_munition: round6(cost_field(cost, "munition")),
        cost_fuel: round6(cost_field(cost, "fuel")),
    })
}

fn cost_of(root: &RgdTable) -> (f64, f64, f64, f64, f64) {
    let cost = root
        .get_path(&["cost_ext", "time_cost", "cost"])
        .and_then(RgdValue::as_table);
    let time_seconds = root
        .get_path(&["cost_ext", "time_cost", "time_seconds"])
        .and_then(as_f64)
        .unwrap_or(0.0);
    let personnel = root
        .get_path(&["population_ext", "personnel_pop"])
        .and_then(as_f64)
        .unwrap_or(0.0);
    let vehicle = root
        .get_path(&["population_ext", "vehicle_pop"])
        .and_then(as_f64)
        .unwrap_or(0.0);
    (
        cost_field(cost, "manpower"),
        cost_field(cost, "munition"),
        cost_field(cost, "fuel"),
        time_seconds,
        personnel + vehicle,
    )
}

fn cost_field(table: Option<&RgdTable>, key: &str) -> f64 {
    table
        .and_then(|t| t.get(key))
        .and_then(as_f64)
        .unwrap_or(0.0)
}

fn hold_of(root: &RgdTable) -> (u32, u32) {
    let Some(hold) = root.get("hold_ext").and_then(RgdValue::as_table) else {
        return (0, 0);
    };
    let slots = hold
        .get("num_slots")
        .and_then(as_f64)
        .unwrap_or(0.0)
        .round()
        .max(0.0) as u32;
    let squads = hold
        .get("num_squad_slots")
        .and_then(as_f64)
        .unwrap_or(0.0)
        .round()
        .max(0.0) as u32;
    (slots, squads)
}

fn squad_transport(root: &RgdTable) -> (u32, u32) {
    let from_hold = hold_of(root);
    if from_hold != (0, 0) {
        return from_hold;
    }
    if let Some(ext) = root.get("squad_hold_ext").and_then(RgdValue::as_table) {
        let slots = ext
            .get("num_slots")
            .and_then(as_f64)
            .unwrap_or(0.0)
            .round()
            .max(0.0) as u32;
        let squads = ext
            .get("num_squad_slots")
            .and_then(as_f64)
            .unwrap_or(0.0)
            .round()
            .max(0.0) as u32;
        if slots > 0 || squads > 0 {
            return (slots, squads);
        }
    }
    (0, 0)
}

fn roster_for_commanders(live: &[LiveRetailCommander], faction: Faction) -> RosterCrossCheck {
    let code = faction.code();
    let rows: Vec<LiveRow> = live
        .iter()
        .filter(|row| race_matches(&row.races, code))
        .map(|row| LiveRow {
            server_id: row.server_id,
            rgd_path: row.rgd_path.clone(),
            name: row.name.clone(),
        })
        .collect();
    let seed: Vec<u32> = RETAIL_COMMANDERS
        .iter()
        .filter(|row| row.faction == faction)
        .map(|row| row.server_id)
        .collect();
    roster_check(rows, &seed)
}

fn roster_for_bulletins(live: &[LiveRetailBulletin], faction: Faction) -> RosterCrossCheck {
    let code = faction.code();
    let rows: Vec<LiveRow> = live
        .iter()
        .filter(|row| race_matches(&row.races, code))
        .map(|row| LiveRow {
            server_id: row.server_id,
            rgd_path: row.rgd_path.clone(),
            name: row.name.clone(),
        })
        .collect();
    let seed: Vec<u32> = RETAIL_BULLETINS
        .iter()
        .filter(|row| row.serves(faction))
        .map(|row| row.server_id)
        .collect();
    roster_check(rows, &seed)
}

struct LiveRow {
    server_id: Option<i32>,
    rgd_path: String,
    name: String,
}

fn roster_check(mut rows: Vec<LiveRow>, seed: &[u32]) -> RosterCrossCheck {
    rows.sort_by(|a, b| {
        a.server_id
            .cmp(&b.server_id)
            .then(a.rgd_path.cmp(&b.rgd_path))
    });
    let live_ids = id_set(rows.iter().map(|row| row.server_id));
    let seed_ids: BTreeSet<u32> = seed.iter().copied().collect();
    let missing_from_poz2: Vec<u32> = live_ids.difference(&seed_ids).copied().collect();
    let missing_from_vfs: Vec<u32> = seed_ids.difference(&live_ids).copied().collect();
    let matches_poz2 = missing_from_poz2.is_empty() && missing_from_vfs.is_empty();
    let server_ids: Vec<u32> = live_ids.iter().copied().collect();
    let entries: Vec<RosterEntry> = rows
        .into_iter()
        .map(|row| RosterEntry {
            server_id: row.server_id.map(i64::from),
            rgd_path: row.rgd_path,
            name: row.name,
        })
        .collect();
    RosterCrossCheck {
        count: entries.len(),
        server_ids,
        entries,
        missing_from_poz2,
        missing_from_vfs,
        matches_poz2,
    }
}

fn global_cross_check(
    commanders: &[LiveRetailCommander],
    bulletins: &[LiveRetailBulletin],
) -> GlobalCrossCheck {
    let commander_live = id_set(commanders.iter().map(|row| row.server_id));
    let commander_seed: BTreeSet<u32> = RETAIL_COMMANDERS.iter().map(|row| row.server_id).collect();
    let bulletin_live = id_set(bulletins.iter().map(|row| row.server_id));
    let bulletin_seed: BTreeSet<u32> = RETAIL_BULLETINS.iter().map(|row| row.server_id).collect();
    let commanders_match =
        commander_live == commander_seed && commanders.len() == RETAIL_COMMANDERS.len();
    let bulletins_match =
        bulletin_live == bulletin_seed && bulletins.len() == RETAIL_BULLETINS.len();

    let mut server_id_mismatches = path_mismatches(
        "commander",
        commanders
            .iter()
            .map(|row| (row.server_id, row.rgd_path.as_str())),
        RETAIL_COMMANDERS
            .iter()
            .map(|row| (row.server_id, row.rgd_path)),
    );
    server_id_mismatches.extend(path_mismatches(
        "bulletin",
        bulletins
            .iter()
            .map(|row| (row.server_id, row.rgd_path.as_str())),
        RETAIL_BULLETINS
            .iter()
            .map(|row| (row.server_id, row.rgd_path)),
    ));
    server_id_mismatches.sort();
    server_id_mismatches.dedup();
    server_id_mismatches.truncate(24);

    GlobalCrossCheck {
        commanders_live: commanders.len(),
        commanders_poz2: RETAIL_COMMANDERS.len(),
        commanders_match,
        bulletins_live: bulletins.len(),
        bulletins_poz2: RETAIL_BULLETINS.len(),
        bulletins_match,
        server_id_mismatches,
    }
}

fn path_mismatches<'a>(
    kind: &str,
    live: impl Iterator<Item = (Option<i32>, &'a str)>,
    seed: impl Iterator<Item = (u32, &'a str)>,
) -> Vec<String> {
    let seed_paths: HashMap<u32, &str> = seed.collect();
    let mut lines = Vec::new();
    let mut seen_live = BTreeSet::new();
    for (id, path) in live {
        let Some(id) = nonnegative_id(id) else {
            lines.push(format!("{kind} missing server_id vfs={path}"));
            continue;
        };
        seen_live.insert(id);
        match seed_paths.get(&id) {
            None => lines.push(format!("{kind} {id} missing from poz2")),
            Some(seed_path) if *seed_path != path => {
                lines.push(format!("{kind} {id} vfs={path} poz2={seed_path}"));
            }
            Some(_) => {}
        }
    }
    for id in seed_paths.keys() {
        if !seen_live.contains(id) {
            lines.push(format!("{kind} {id} missing from vfs"));
        }
    }
    lines
}

fn id_set(ids: impl Iterator<Item = Option<i32>>) -> BTreeSet<u32> {
    ids.filter_map(nonnegative_id).collect()
}

fn nonnegative_id(id: Option<i32>) -> Option<u32> {
    id.filter(|n| *n >= 0).map(|n| n as u32)
}

fn race_matches(races: &[String], code: &str) -> bool {
    races.iter().any(|race| race.eq_ignore_ascii_case(code))
}

impl<'a> Catalog<'a> {
    fn index(vfs: &'a Vfs) -> Self {
        let mut ebps: HashMap<String, Vec<String>> = HashMap::new();
        let mut sbps: HashMap<String, Vec<String>> = HashMap::new();
        let mut weapon: HashMap<String, Vec<String>> = HashMap::new();
        let mut ability: HashMap<String, Vec<String>> = HashMap::new();
        let mut upgrade: HashMap<String, Vec<String>> = HashMap::new();
        let mut slot_item: HashMap<String, Vec<String>> = HashMap::new();
        for entry in vfs.iter() {
            let path = &entry.vfs_path;
            if !path.ends_with(".rgd") {
                continue;
            }
            let Some(stem) = stem_of(path) else {
                continue;
            };
            let bucket = if path.starts_with("attrib/ebps/") {
                Some(&mut ebps)
            } else if path.starts_with("attrib/sbps/") {
                Some(&mut sbps)
            } else if path.starts_with("attrib/weapon/") {
                Some(&mut weapon)
            } else if path.starts_with("attrib/abilities/")
                || path.starts_with("attrib/ai_ability/")
            {
                Some(&mut ability)
            } else if path.starts_with("attrib/upgrade/") {
                Some(&mut upgrade)
            } else if path.starts_with("attrib/slot_item/") {
                Some(&mut slot_item)
            } else {
                None
            };
            if let Some(bucket) = bucket {
                bucket
                    .entry(stem.to_ascii_lowercase())
                    .or_default()
                    .push(path.clone());
            }
        }
        Self {
            vfs,
            ebps,
            sbps,
            weapon,
            ability,
            upgrade,
            slot_item,
            cache: HashMap::new(),
        }
    }

    fn rgd(&mut self, path: &str) -> Option<&RgdFile> {
        if !self.cache.contains_key(path) {
            let parsed = self
                .vfs
                .read(path)
                .ok()
                .and_then(|bytes| RgdFile::parse(&bytes).ok());
            self.cache.insert(path.to_string(), parsed);
        }
        self.cache.get(path).and_then(Option::as_ref)
    }
}

fn best_path(
    map: &HashMap<String, Vec<String>>,
    stem: &str,
    faction: Option<&str>,
) -> Option<String> {
    let cands = map.get(&stem.to_ascii_lowercase())?;
    let mut best: Option<&String> = None;
    for cand in cands {
        let replace = match best {
            None => true,
            Some(current) => path_better(cand, current, faction),
        };
        if replace {
            best = Some(cand);
        }
    }
    best.cloned()
}

fn path_better(cand: &str, current: &str, faction: Option<&str>) -> bool {
    let rank_cand = path_rank(cand, faction);
    let rank_current = path_rank(current, faction);
    rank_cand < rank_current || (rank_cand == rank_current && cand < current)
}

fn path_rank(path: &str, faction: Option<&str>) -> (u8, u8, u8, u8) {
    let campaign = u8::from(path.contains("/campaign/"));
    let ai = u8::from(path.contains("/ai_") || path.contains("/ai/"));
    let sp = u8::from(path.ends_with("_sp.rgd"));
    let race_miss = match faction {
        Some(code) => u8::from(!path.split('/').any(|seg| seg.eq_ignore_ascii_case(code))),
        None => 0,
    };
    (campaign, ai, sp, race_miss)
}

fn excluded_building(path: &str) -> bool {
    const BAD: [&str; 7] = [
        "wreck",
        "stamper",
        "unbuilt",
        "invisible",
        "temp_",
        "/props/",
        "/map_placement",
    ];
    BAD.iter().any(|needle| path.contains(needle))
}

fn icon_in_gfx(atlas: &GfxIconAtlas, name: &str) -> bool {
    atlas.sub_image_size(name).is_some()
        || atlas.sprite_layout(name).is_some()
        || atlas.sub_image_size(&name.to_ascii_lowercase()).is_some()
        || atlas.sprite_layout(&name.to_ascii_lowercase()).is_some()
}

fn remember_icon(icons: &mut HashSet<String>, name: &str) {
    if !name.is_empty() {
        icons.insert(name.to_string());
    }
}

fn push_unique(out: &mut Vec<String>, stem: &str) {
    if !stem.is_empty() && !out.iter().any(|have| have.eq_ignore_ascii_case(stem)) {
        out.push(stem.to_string());
    }
}

fn push_upgrade(out: &mut Vec<UpgradeTruth>, row: UpgradeTruth) {
    if out.iter().any(|have| {
        have.blueprint == row.blueprint && have.applied_by_default == row.applied_by_default
    }) {
        return;
    }
    out.push(row);
}

fn stem_of(path: &str) -> Option<&str> {
    path.rsplit('/')
        .next()
        .and_then(|file| file.strip_suffix(".rgd"))
}

fn ref_stem(raw: &str) -> String {
    let file = raw.trim().rsplit(['/', '\\']).next().unwrap_or(raw);
    file.strip_suffix(".rgd")
        .unwrap_or(file)
        .to_ascii_lowercase()
}

fn pbgid_of(root: &RgdTable) -> i64 {
    root.get("pbgid")
        .and_then(|v| {
            v.as_i32()
                .map(i64::from)
                .or_else(|| as_f64(v).map(|n| n.round() as i64))
        })
        .unwrap_or(0)
}

fn loc_field(ucs: &UcsTable, table: &RgdTable, key: &str) -> Option<String> {
    let value = table.get(key)?;
    match value {
        RgdValue::Int(id) if *id != 0 => ucs.get(*id).map(|text| text.trim().to_string()),
        RgdValue::Float(id) if *id != 0.0 && id.fract() == 0.0 => {
            ucs.get(*id as i32).map(|text| text.trim().to_string())
        }
        RgdValue::String(text) | RgdValue::WString(text) => ucs
            .resolve_locstring(text)
            .map(|resolved| resolved.trim().to_string()),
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

fn empty_ui() -> UiExtTruth {
    UiExtTruth {
        icon_name: String::new(),
        symbol_icon_name: String::new(),
        portrait_name: String::new(),
    }
}

fn as_f64(value: &RgdValue) -> Option<f64> {
    value
        .as_f32()
        .map(f64::from)
        .or_else(|| value.as_i32().map(f64::from))
}

fn round6(value: f64) -> f64 {
    let rounded = (value * 1_000_000.0).round() / 1_000_000.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        rounded.round()
    } else {
        rounded
    }
}

fn tier_ord(tier: &str) -> u8 {
    match tier {
        "hq" => 0,
        "t1" => 1,
        "t2" => 2,
        "t3" => 3,
        "t4" => 4,
        _ => 9,
    }
}

fn tier_summary(buildings: &[BuildingTruth]) -> String {
    let mut parts = Vec::new();
    for label in ["hq", "t1", "t2", "t3", "t4"] {
        let count = buildings.iter().filter(|b| b.tier == label).count();
        if count > 0 {
            parts.push(format!("{label}:{count}"));
        }
    }
    parts.join(" ")
}

fn yes_no(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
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
        bail!("export-truth output path is empty");
    }
    if output_is_inside_repo(path) {
        bail!(
            "refusing to write retail truth inside the git repo ({})",
            normalize_path(path).display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_sim::stats::ArmyStatsDb;
    use poz2_sim::{SquadRole, UnitVariant, variant_blueprint};
    use poz2_vfs::discover_coh2_install;
    use std::sync::OnceLock;

    struct SteamReady {
        truth: RetailTruth,
        db: ArmyStatsDb,
    }

    #[allow(
        clippy::large_enum_variant,
        reason = "one instance, held in a static OnceLock"
    )]
    enum SteamLoad {
        Missing,
        Ready(SteamReady),
        Failed(String),
    }

    fn steam() -> &'static SteamLoad {
        static STEAM: OnceLock<SteamLoad> = OnceLock::new();
        STEAM.get_or_init(|| {
            let Ok(dir) = discover_coh2_install(None) else {
                eprintln!("skipping retail truth parity: Company of Heroes 2 install not found");
                return SteamLoad::Missing;
            };
            let vfs = match Vfs::mount(&dir, "english") {
                Ok(vfs) => vfs,
                Err(err) => return SteamLoad::Failed(format!("mount {}: {err}", dir.display())),
            };
            match extract_retail_truth(&vfs, &dir, "english") {
                Ok(truth) => {
                    let db = ArmyStatsDb::load_from_vfs(&vfs);
                    SteamLoad::Ready(SteamReady { truth, db })
                }
                Err(err) => SteamLoad::Failed(err.to_string()),
            }
        })
    }

    fn ready() -> Option<&'static SteamReady> {
        match steam() {
            SteamLoad::Missing => None,
            SteamLoad::Failed(err) => panic!("retail truth extract failed: {err}"),
            SteamLoad::Ready(ready) => Some(ready),
        }
    }

    fn faction<'a>(truth: &'a RetailTruth, code: &str) -> &'a FactionTruth {
        truth
            .factions
            .iter()
            .find(|faction| faction.code == code)
            .unwrap_or_else(|| panic!("missing faction {code}"))
    }

    fn squad<'a>(faction: &'a FactionTruth, stem: &str) -> &'a SquadTruth {
        faction
            .squads
            .iter()
            .find(|squad| squad.stem == stem)
            .unwrap_or_else(|| panic!("missing squad {stem} in {}", faction.code))
    }

    fn building<'a>(faction: &'a FactionTruth, stem: &str) -> &'a BuildingTruth {
        faction
            .buildings
            .iter()
            .find(|building| building.stem == stem)
            .unwrap_or_else(|| panic!("missing building {stem} in {}", faction.code))
    }

    fn all_weapons(squad: &SquadTruth) -> Vec<&WeaponTruth> {
        squad
            .weapons
            .primary
            .iter()
            .chain(squad.weapons.secondary.iter())
            .chain(squad.weapons.others.iter())
            .collect()
    }

    #[test]
    fn truth_output_path_stays_outside_the_git_repo() {
        let inside = repo_root().join("crates/poz2-cli/retail-truth-all-factions.json");
        assert!(output_is_inside_repo(&inside));
        assert!(ensure_output_outside_repo(&inside).is_err());

        let default_out = crate::research_paths::expand(DEFAULT_TRUTH_OUT);
        assert!(!output_is_inside_repo(&default_out));
        assert!(ensure_output_outside_repo(&default_out).is_ok());

        let sibling = repo_root()
            .parent()
            .expect("repo parent")
            .join(format!(
                "{}-decompile/retail-truth-all-factions.json",
                repo_root().file_name().expect("repo name").to_string_lossy()
            ));
        assert!(
            !output_is_inside_repo(&sibling),
            "a sibling folder that starts with the repo name is not inside the repo"
        );

        let dotted = repo_root().join("crates/../retail-truth.json");
        assert!(output_is_inside_repo(&dotted));
        assert!(ensure_output_outside_repo(Path::new("")).is_err());
    }

    #[test]
    fn all_five_factions_have_squads_buildings_upgrades_and_bulletins() {
        let Some(ready) = ready() else {
            return;
        };
        let truth = &ready.truth;
        assert_eq!(truth.factions.len(), 5);
        let expected = [
            ("soviet", &["hq", "t1", "t2", "t3", "t4"][..]),
            ("german", &["hq", "t1", "t2", "t3", "t4"][..]),
            ("aef", &["hq", "t1", "t2", "t3"][..]),
            ("west_german", &["hq", "t1", "t2", "t3"][..]),
            ("british", &["hq", "t1", "t2"][..]),
        ];
        for (code, tiers) in expected {
            let faction = faction(truth, code);
            assert!(!faction.squads.is_empty(), "{code} squads");
            assert!(!faction.buildings.is_empty(), "{code} buildings");
            assert!(
                faction.buildings.iter().any(|b| b.tier == "hq"),
                "{code} hq"
            );
            for tier in tiers {
                assert!(
                    faction.buildings.iter().any(|b| b.tier == *tier),
                    "{code} missing {tier}"
                );
            }
            if code == "aef" || code == "west_german" || code == "british" {
                assert!(
                    faction.buildings.iter().all(|b| b.tier != "t4"),
                    "{code} has no T4 base building"
                );
            }
            let upgrades: usize = faction.squads.iter().map(|s| s.upgrades.len()).sum();
            assert!(upgrades > 0, "{code} upgrades");
            assert!(faction.bulletins.count > 0, "{code} bulletins");
            assert!(faction.commanders.count > 0, "{code} commanders");
            assert!(faction.commanders.matches_poz2, "{code} commanders");
            assert!(faction.bulletins.matches_poz2, "{code} bulletins");
        }

        let soviet = faction(truth, "soviet");
        assert_eq!(building(soviet, "hq_mp").tier, "hq");
        assert_eq!(building(soviet, "barracks_mp").tier, "t1");
        assert_eq!(building(soviet, "weapon_support_center_mp").tier, "t2");
        assert_eq!(building(soviet, "motorpool_mp").tier, "t3");
        assert_eq!(building(soviet, "tank_depot_mp").tier, "t4");
        assert_eq!(
            building(faction(truth, "german"), "german_hq_mp").tier,
            "hq"
        );
        assert_eq!(
            building(faction(truth, "aef"), "rifle_command_mp").tier,
            "hq"
        );
        assert_eq!(
            building(faction(truth, "west_german"), "heavy_armor_support_mp").tier,
            "t1"
        );
        assert_eq!(
            building(faction(truth, "west_german"), "infantry_support_mp").tier,
            "t3"
        );
        assert_eq!(
            building(faction(truth, "british"), "british_hq_truck_mp").tier,
            "hq"
        );
        assert_eq!(
            building(faction(truth, "british"), "british_building_1_mp").tier,
            "t1"
        );
        assert_eq!(
            building(faction(truth, "british"), "british_building_2_mp").tier,
            "t2"
        );

        let hq = building(soviet, "hq_mp");
        assert!(
            hq.trainable_squads
                .iter()
                .any(|row| row.squad == "conscript_squad_mp")
        );
        assert!(
            hq.trainable_squads
                .iter()
                .any(|row| row.squad == "combat_engineer_squad_mp")
        );
        assert!(
            hq.tech_upgrades
                .iter()
                .any(|row| row.blueprint == "hq_healing_aura_mp")
        );
        assert!(
            hq.tech_upgrades
                .iter()
                .any(|row| row.blueprint == "hq_grenade_package_mp")
        );
        let barracks = building(soviet, "barracks_mp");
        assert!(barracks.construction_menus.iter().any(|menu| {
            menu.menu == "advanced" && menu.squad_stem == "combat_engineer_squad_mp"
        }));
        assert!(
            truth
                .factions
                .iter()
                .flat_map(|faction| &faction.squads)
                .any(|squad| squad.transport.num_slots > 0),
            "a transport entity hold_ext should surface on its squad"
        );
    }

    #[test]
    fn commanders_and_bulletins_match_poz2_rosters() {
        let Some(ready) = ready() else {
            return;
        };
        let cross = &ready.truth.cross_check;
        assert_eq!(cross.commanders_live, 68);
        assert_eq!(cross.commanders_poz2, RETAIL_COMMANDERS.len());
        assert!(cross.commanders_match);
        assert_eq!(cross.bulletins_live, 332);
        assert_eq!(cross.bulletins_live, RETAIL_BULLETINS.len());
        assert_eq!(cross.bulletins_poz2, RETAIL_BULLETINS.len());
        assert!(cross.bulletins_match);
        assert!(
            cross.server_id_mismatches.is_empty(),
            "{:?}",
            cross.server_id_mismatches
        );
        let summed: usize = ready
            .truth
            .factions
            .iter()
            .map(|f| f.commanders.count)
            .sum();
        assert_eq!(summed, 68, "each commander belongs to one faction");
    }

    #[test]
    fn hmg_suppression_is_positive_for_all_five_factions() {
        let Some(ready) = ready() else {
            return;
        };
        let hmgs = [
            (Faction::Soviet, "m1910_maxim_heavy_machine_gun_squad_mp"),
            (Faction::Wehrmacht, "mg42_heavy_machine_gun_squad_mp"),
            (Faction::UsForces, "m2hb_50cal_hmg_squad_mp"),
            (Faction::Okw, "mg34_heavy_machine_gun_squad_mp"),
            (Faction::British, "british_machine_gun_squad_mp"),
        ];
        for (faction_id, stem) in hmgs {
            let sim = ready.db.get_for_faction(faction_id, SquadRole::MachineGun);
            assert!(
                sim.weapon.suppression_per_shot > 0.0,
                "{} sim HMG suppression",
                faction_id.code()
            );
            let squad = squad(faction(&ready.truth, faction_id.code()), stem);
            let best = all_weapons(squad)
                .into_iter()
                .map(|weapon| weapon.suppression)
                .fold(0.0, f64::max);
            assert!(best > 0.0, "{stem} extracted suppression {best}");
            assert!(
                squad
                    .weapons
                    .primary
                    .as_ref()
                    .is_some_and(|weapon| weapon.suppression > 0.0),
                "{stem} primary should be the team weapon"
            );
        }
        let maxim = squad(
            faction(&ready.truth, "soviet"),
            "m1910_maxim_heavy_machine_gun_squad_mp",
        );
        let weapon = maxim.weapons.primary.as_ref().expect("maxim primary");
        assert!(weapon.blueprint.contains("maxim"), "{}", weapon.blueprint);
        assert!(weapon.nearby_suppression_radius >= 10.0);
    }

    #[test]
    fn guards_ptrs_penetration_matches_retail_and_sim() {
        let Some(ready) = ready() else {
            return;
        };
        let guards = squad(faction(&ready.truth, "soviet"), "guards_troops_mp");
        let ptrs = all_weapons(guards)
            .into_iter()
            .find(|weapon| weapon.blueprint.contains("ptrs"))
            .expect("guards PTRS weapon");
        assert!(
            ptrs.penetration.near >= 70.0,
            "near {}",
            ptrs.penetration.near
        );
        assert!(ptrs.penetration.mid >= 60.0, "mid {}", ptrs.penetration.mid);
        assert!(ptrs.penetration.far >= 50.0, "far {}", ptrs.penetration.far);
        assert!(
            guards
                .upgrades
                .iter()
                .any(|upgrade| upgrade.blueprint.contains("ptrs") && upgrade.applied_by_default)
        );
        assert_eq!(
            guards
                .veterancy
                .iter()
                .take(3)
                .map(|rank| rank.xp)
                .collect::<Vec<_>>(),
            vec![640.0, 1280.0, 2560.0]
        );
        let sim_ptrs = poz2_sim::stats::retail_slot_weapon("guard_troop_ptrs_41_mp")
            .expect("Guards PTRS-41 slot weapon missing from poz2-sim");
        assert!(
            sim_ptrs.pen_near >= 70.0,
            "sim PTRS pen_near {}",
            sim_ptrs.pen_near
        );
        assert!(
            sim_ptrs.pen_mid >= 60.0,
            "sim PTRS pen_mid {}",
            sim_ptrs.pen_mid
        );
        assert!(
            sim_ptrs.pen_far >= 50.0,
            "sim PTRS pen_far {}",
            sim_ptrs.pen_far
        );
    }

    #[test]
    fn t70_veterancy_thresholds_match_variant_blueprint() {
        let Some(ready) = ready() else {
            return;
        };
        let t70 = squad(faction(&ready.truth, "soviet"), "t-70m_mp");
        let xp: Vec<f64> = t70.veterancy.iter().take(3).map(|rank| rank.xp).collect();
        assert_eq!(xp, vec![870.0, 1740.0, 3480.0]);
        let blueprint = variant_blueprint(&ready.db, UnitVariant::T70);
        let sim_xp: Vec<f64> = blueprint
            .vet_ranks
            .iter()
            .map(|rank| f64::from(rank.xp_required))
            .collect();
        assert_eq!(sim_xp, xp);
        assert_eq!(t70.cost.manpower, 260.0);
        assert_eq!(t70.cost.fuel, 70.0);
        assert_eq!(t70.cost.build_time_seconds, 40.0);
        assert_eq!(t70.cost.popcap, 6.0);
    }

    #[test]
    fn conscript_display_name_comes_from_ucs() {
        let Some(ready) = ready() else {
            return;
        };
        let conscript = squad(faction(&ready.truth, "soviet"), "conscript_squad_mp");
        assert!(
            conscript
                .display_name
                .to_ascii_lowercase()
                .contains("conscript"),
            "{}",
            conscript.display_name
        );
        assert!(!conscript.ui_ext.icon_name.is_empty());
        assert_eq!(conscript.cost.manpower, 240.0);
        assert_eq!(conscript.cost.popcap, 6.0);
        assert_eq!(conscript.cost.build_time_seconds, 24.0);
        assert!(ready.truth.ucs_strings > 1000);
        assert!(ready.truth.gfx_parsed);
        assert!(ready.truth.gfx_sprites > 0);
    }

    #[test]
    fn retail_truth_serializes_to_json() {
        let Some(ready) = ready() else {
            return;
        };
        let text = serde_json::to_string_pretty(&ready.truth).expect("serialize");
        let parsed: serde_json::Value = serde_json::from_str(&text).expect("parse");
        assert_eq!(parsed["schema"], SCHEMA);
        assert_eq!(parsed["factions"].as_array().map(Vec::len), Some(5));
        assert!(parsed["factions"][0]["squads"].as_array().is_some());
        assert!(parsed["cross_check"]["commanders_match"].as_bool().unwrap());
    }
}
