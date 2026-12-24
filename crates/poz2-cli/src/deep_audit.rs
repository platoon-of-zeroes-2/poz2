//! Full-spectrum retail deep audit of the live Steam Company of Heroes 2 archives.
//!
//! `poz2 deep-audit` reads `AttribArchive.sga` (RGD attributes), `Data.sga` / art
//! archives (`.stamp` base footprints, `.rgm` model paths), `UIHigh.sga` (`coh2ui.gfx`
//! icons), and the `Sound*.sga` archives (weapon audio folders) through the mounted VFS, and
//! writes one JSON report outside the git repo. It covers eight areas the simulation
//! used to hard-code:
//!
//! 1. grenades, mines and thrown explosives (cost, range, wind-up, fuse, AoE, cover, filter);
//! 2. squad weapon upgrades (cost, install time, slot size, prerequisites, buyers);
//! 3. command-card `ui_position` for HQs, production buildings, engineers and infantry;
//! 4. base stampers, `.stamp` footprint volumes, HQ and base-building entities;
//! 5. off-map call-ins (FOW vision, directional aim, plane sight, salvo timing, scatter);
//! 6. resource caches, CP XP table, medic healing and engineer repair numbers;
//! 7. weapon arcs, ranges, traverse, burst/reload, FOW scatter and audio folders;
//! 8. the Jaeger Command Squad compared against Panzergrenadiers.
//!
//! `ui_position` is recorded raw. The report also splits it into `row = raw / 10` and
//! `column = raw % 10`; that split is a reading of the retail numbers (abilities use
//! 2x/3x, construction menus 1x/2x), not a format Relic documents.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use poz2_art::GfxIconAtlas;
use poz2_rgd::{KeyDictionary, RgdFile, UcsTable};
use poz2_vfs::{Vfs, VfsSource};
use serde::Serialize;
use serde_json::Value;

/// Default report path: the local decompile cache, never the git repo.
pub const DEFAULT_OUT: &str =
    "~/data-home/ai-data/opencoh2-decompile/retail-deep-audit.json";

const SCHEMA: &str = "opencoh2.retail-deep-audit.v1";
/// Steam build this audit was written against.
const EXPECTED_BUILD: &str = "4.0.24336.0";
const FACTIONS: [&str; 5] = ["soviet", "german", "aef", "west_german", "british"];

/// RGD keys that the built-in dictionary and `RelicCoH2.exe` harvest leave unresolved.
/// A candidate that hashes to a key in the files names it in the JSON; the rest are harmless.
const CANDIDATE_KEYS: &[&str] = &[
    "reveal_on_fire",
    "reveals_on_fire",
    "reveal_attacker",
    "reveal_shooter",
    "reveals_shooter",
    "fow_reveal",
    "fow_reveal_on_fire",
    "reveal_in_fow",
    "reveal_when_firing",
    "fire_reveals",
    "shot_reveals",
    "reveal_on_attack",
    "reveal_fow",
    "can_reveal",
    "is_revealed_on_fire",
    "reveal_firer",
    "reveal_firing_unit",
    "x",
    "y",
    "z",
    "cp_1",
    "cp_2",
    "cp_3",
    "command_point_1",
    "command_point_01",
    "xp_per_command_point",
    "command_point_xp",
    "tp_garrison_halftrack",
    "tp_bunker",
    "tp_trench",
    "tp_defcover_narrow",
    "tp_ice",
    "tp_snow",
    "tp_deep_snow",
];

// ---------------------------------------------------------------------------------------------
// Report types
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Cost {
    pub manpower: f64,
    pub munition: f64,
    pub fuel: f64,
    pub popcap: f64,
    pub command: f64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct UiPos {
    pub raw: i64,
    /// `raw / 10` (see the module note).
    pub row: i64,
    /// `raw % 10` (see the module note).
    pub column: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModifierRec {
    pub name: String,
    pub usage_type: String,
    pub value: f64,
    pub target: String,
    pub application_type: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AreaEffect {
    pub area_type: String,
    pub radius: Option<f64>,
    pub angle_left: Option<f64>,
    pub angle_right: Option<f64>,
    /// `distance/near|mid|far`: radii where each damage band ends (m).
    pub distance_near: Option<f64>,
    pub distance_mid: Option<f64>,
    pub distance_far: Option<f64>,
    /// `damage/near|mid|far`: damage multipliers inside each band.
    pub damage_near: Option<f64>,
    pub damage_mid: Option<f64>,
    pub damage_far: Option<f64>,
    pub aoe_penetration_near: Option<f64>,
    pub aoe_penetration_mid: Option<f64>,
    pub aoe_penetration_far: Option<f64>,
    pub suppression_near: Option<f64>,
    pub friendly_damage_near: Option<f64>,
    pub has_friendly_fire: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoverMult {
    pub accuracy: f64,
    pub damage: f64,
    pub penetration: f64,
    pub suppression: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TargetTypeMult {
    pub unit_type: String,
    pub accuracy: f64,
    pub damage: f64,
    pub penetration: f64,
    pub suppression: f64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct WeaponDetail {
    pub stem: String,
    pub path: String,
    pub archive: String,
    pub faction: String,
    pub name: String,
    pub weapon_type: String,
    pub damage_min: Option<f64>,
    pub damage_max: Option<f64>,
    pub penetration_near: Option<f64>,
    pub penetration_mid: Option<f64>,
    pub penetration_far: Option<f64>,
    pub accuracy_near: Option<f64>,
    pub accuracy_mid: Option<f64>,
    pub accuracy_far: Option<f64>,
    pub range_min: Option<f64>,
    pub range_max: Option<f64>,
    pub range_near: Option<f64>,
    pub range_mid: Option<f64>,
    pub range_far: Option<f64>,
    pub wind_up: Option<f64>,
    pub wind_down: Option<f64>,
    pub fire_aim_time_min: Option<f64>,
    pub fire_aim_time_max: Option<f64>,
    pub ready_aim_time_min: Option<f64>,
    pub ready_aim_time_max: Option<f64>,
    pub can_burst: Option<bool>,
    pub burst_duration_min: Option<f64>,
    pub burst_duration_max: Option<f64>,
    pub burst_rate_of_fire_min: Option<f64>,
    pub burst_rate_of_fire_max: Option<f64>,
    pub cooldown_min: Option<f64>,
    pub cooldown_max: Option<f64>,
    pub reload_duration_min: Option<f64>,
    pub reload_duration_max: Option<f64>,
    pub reload_frequency_min: Option<f64>,
    pub reload_frequency_max: Option<f64>,
    pub setup_seconds: Option<f64>,
    pub teardown_seconds: Option<f64>,
    pub suppression: Option<f64>,
    /// `tracking/normal/max_left` (degrees, negative = left of the hull/barrel axis).
    pub arc_left: Option<f64>,
    pub arc_right: Option<f64>,
    pub arc_up: Option<f64>,
    pub arc_down: Option<f64>,
    /// `tracking/normal/speed_horizontal` (degrees per second).
    pub traverse_speed: Option<f64>,
    pub elevation_speed: Option<f64>,
    pub fire_cone_angle: Option<f64>,
    pub scatter_angle: Option<f64>,
    pub scatter_distance_max: Option<f64>,
    pub scatter_distance_offset: Option<f64>,
    pub scatter_distance_ratio: Option<f64>,
    /// `scatter/fow_angle_multiplier`: scatter growth when the target sits in fog of war.
    pub fow_angle_multiplier: Option<f64>,
    pub fow_distance_multiplier: Option<f64>,
    pub area_effect: Option<AreaEffect>,
    pub cover: BTreeMap<String, CoverMult>,
    pub target_types: Vec<TargetTypeMult>,
    pub projectile: String,
    /// `projectile_ext/delay_detonate_time` of the projectile entity (grenade fuse).
    pub projectile_fuse_seconds: Option<f64>,
    pub projectile_speed: Option<f64>,
    pub fx_munition_name: String,
    pub fx_tracer_name: String,
    pub fx_action_target_name: String,
    /// Weapon-bag values whose RGD key hash no dictionary resolves (raw `0x…` keys).
    pub unresolved_flags: BTreeMap<String, Value>,
    /// Keys that look like FOW / reveal switches, resolved or candidate-matched.
    pub reveal_flags: BTreeMap<String, Value>,
    /// Sound folders in `Sound*.sga` whose name tokens match this weapon (heuristic).
    pub sound_refs: Vec<String>,
    pub sound_match: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExplosiveAbility {
    pub stem: String,
    pub path: String,
    pub faction: String,
    pub name: String,
    pub icon: String,
    pub category: String,
    pub cost: Cost,
    /// `ability_bag/range` (throw range, m).
    pub range: Option<f64>,
    pub recharge_seconds: Option<f64>,
    pub activation: String,
    pub target: String,
    pub ui_position: Option<UiPos>,
    pub hotkey: String,
    pub can_target_in_fow: Option<bool>,
    /// Every `delay/delay` inside the cast actions (wind-up before the throw, event delay).
    pub cast_delays: Vec<f64>,
    pub reticule_radius: Option<f64>,
    pub required_upgrades: Vec<String>,
    pub target_filter: String,
    pub target_refs: Vec<String>,
    pub accessory_items: Vec<String>,
    pub weapons: Vec<WeaponDetail>,
    pub used_by_squads: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MineRecord {
    pub stem: String,
    pub path: String,
    pub faction: String,
    pub name: String,
    pub animator: String,
    pub cost: Cost,
    pub build_seconds: Option<f64>,
    pub hitpoints: Option<f64>,
    pub trigger_type: String,
    /// `vehicle`, `infantry` or `all` (`mine_ext/trigger_type`, empty = all).
    pub target_filter: String,
    pub initial_delay_seconds: Option<f64>,
    pub defuse_seconds: Option<f64>,
    pub detonate_radius: Option<f64>,
    pub placement_type: String,
    pub field_replace_entity: String,
    pub field_replace_count: Option<f64>,
    pub field_border_entity: String,
    pub spacing_distance: Option<f64>,
    pub weapons: Vec<WeaponDetail>,
    pub child_mines: Vec<MineRecord>,
    pub builders: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExplosivesSection {
    pub abilities: Vec<ExplosiveAbility>,
    pub mines: Vec<MineRecord>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlotItemInfo {
    pub stem: String,
    pub path: String,
    pub slot_size: Option<f64>,
    pub can_stack_max: Option<f64>,
    pub weapon: String,
    pub weapon_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SquadUpgradeRecord {
    pub stem: String,
    pub path: String,
    pub faction: String,
    pub name: String,
    pub icon: String,
    pub hotkey: String,
    pub ui_position: Option<UiPos>,
    pub cost: Cost,
    pub time_seconds: Option<f64>,
    pub owner_type: String,
    pub local_max_limit: Option<f64>,
    pub global_max_limit: Option<f64>,
    pub slot_items: Vec<SlotItemInfo>,
    /// `required_slot_item_size/required_free_slot_size`: weapon slots the squad must have free.
    pub required_free_slot_size: Option<f64>,
    pub required_player_upgrades: Vec<String>,
    /// Player upgrades that must be absent (`is_present = false` or under `required_not`).
    pub blocked_by_player_upgrades: Vec<String>,
    pub required_squad_upgrades: Vec<String>,
    pub required_structures: Vec<String>,
    pub forbidding_squad_upgrades: Vec<String>,
    pub requirement_refs: Vec<String>,
    pub buyers: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SquadSlots {
    pub sbps: String,
    pub faction: String,
    pub upgrade_slots: Option<f64>,
    pub item_slot_numbers: BTreeMap<String, f64>,
}

/// A weapon picked up from a base rack (`slotitem_ext`): retail's BAR, Bazooka, Bren, PIAT.
#[derive(Debug, Clone, Serialize)]
pub struct RackItem {
    pub rack: String,
    pub path: String,
    pub faction: String,
    pub name: String,
    pub item_cost: Cost,
    pub pickup_radius: Option<f64>,
    pub required_player_upgrades: Vec<String>,
    /// Every slot item the pickup grants (Bren racks add an icon dummy plus the gun).
    pub slot_items: Vec<SlotItemInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SquadUpgradesSection {
    pub upgrades: Vec<SquadUpgradeRecord>,
    pub weapon_rack_items: Vec<RackItem>,
    pub squad_slots: Vec<SquadSlots>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CardButton {
    pub stem: String,
    pub path: String,
    pub kind: String,
    pub name: String,
    pub hotkey: String,
    pub icon: String,
    pub ui_group: String,
    pub ui_position: Option<UiPos>,
    pub cost: Option<Cost>,
    pub time_seconds: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommandCard {
    pub faction: String,
    pub owner: String,
    pub owner_path: String,
    pub owner_kind: String,
    pub name: String,
    pub buttons: Vec<CardButton>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EscalateCheck {
    pub hq_ebps: String,
    pub escalate_battle_phase: Option<CardButton>,
    pub grenadier_mg42_lmg: Option<CardButton>,
    pub hq_buttons: Vec<CardButton>,
    pub grenadier_buttons: Vec<CardButton>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UiPositionSection {
    pub encoding_note: String,
    pub escalate_vs_mg42: EscalateCheck,
    pub buildings: Vec<CommandCard>,
    pub engineers: Vec<CommandCard>,
    pub infantry: Vec<CommandCard>,
    /// `ui_group -> raw ui_position -> count` across every MP ability and upgrade.
    pub histogram: BTreeMap<String, BTreeMap<i64, usize>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StampVolume {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub half_x: f64,
    pub half_y: f64,
    pub half_z: f64,
    pub yaw_deg: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct StamperInfo {
    pub stem: String,
    pub path: String,
    pub stamp_file: String,
    pub stamp_offset: [f64; 3],
    pub stamp_rotation: Option<f64>,
    pub camera_relative_rotation: Option<bool>,
    pub deform_decal: String,
    pub deform_scale: [Option<f64>; 2],
    pub animator: String,
    pub volume_count: usize,
    /// `[min_x, min_z, max_x, max_z]` over volume centres, relative to the stamper origin.
    pub volume_bounds: Option<[f64; 4]>,
    pub volumes: Vec<StampVolume>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EntityInfo {
    pub stem: String,
    pub path: String,
    pub name: String,
    pub role: String,
    pub hitpoints: Option<f64>,
    pub armor: Option<f64>,
    pub can_repair: Option<bool>,
    pub wreck_entity: String,
    pub rebuilt_entity: String,
    pub animator: String,
    pub model: ModelRef,
    pub cost: Cost,
    pub build_seconds: Option<f64>,
    pub upgrades: Vec<String>,
    pub spawns: Vec<CardButton>,
    pub weapons: Vec<String>,
    /// Every numeric key holding `offset` anywhere in the blueprint (stamp/attach offsets).
    pub offsets: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BaseRecord {
    pub faction: String,
    pub stamper: Option<StamperInfo>,
    pub hq: Vec<EntityInfo>,
    pub base_buildings: Vec<EntityInfo>,
    pub defenses: Vec<EntityInfo>,
    pub weapon_racks: Vec<EntityInfo>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AircraftInfo {
    pub squad: String,
    pub sbps_path: String,
    pub ebps: Vec<String>,
    pub sight: BTreeMap<String, f64>,
    pub weapons: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OffMapRecord {
    pub stem: String,
    pub path: String,
    pub faction: String,
    pub name: String,
    pub icon: String,
    pub cost: Cost,
    pub recharge_seconds: Option<f64>,
    pub range: Option<f64>,
    pub can_target_in_fow: Option<bool>,
    /// True when the target must be visible: `can_target_in_fow = false` or a sight requirement.
    pub requires_fow_vision: bool,
    pub vision_requirement_refs: Vec<String>,
    pub ui_direction_requirement: String,
    pub directional: bool,
    pub ui_position: Option<UiPos>,
    pub reticule_radius: Option<f64>,
    pub action_kinds: Vec<String>,
    pub required_upgrades: Vec<String>,
    pub aircraft: Vec<AircraftInfo>,
    /// Delay, count, salvo, scatter and radius numbers from the action list.
    pub numbers: BTreeMap<String, f64>,
    pub weapons: Vec<WeaponDetail>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CacheRecord {
    pub faction: String,
    pub stem: String,
    pub path: String,
    pub kind: String,
    pub name: String,
    pub cost: Cost,
    pub build_seconds: Option<f64>,
    pub hitpoints: Option<f64>,
    pub armor: Option<f64>,
    pub can_repair: Option<bool>,
    pub income_modifiers: Vec<ModifierRec>,
    pub construction_rules: BTreeMap<String, bool>,
    pub builders: Vec<CardButton>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CpTable {
    pub entries: usize,
    pub xp_per_command_point: Vec<f64>,
    pub cumulative_xp: Vec<f64>,
    pub resolved_keys: Vec<String>,
    pub xp_resource_multiplier: Cost,
    pub deal_damage_xp_multiplier: Option<f64>,
    pub take_damage_xp_multiplier: Option<f64>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct GenericRecord {
    pub stem: String,
    pub path: String,
    pub faction: String,
    pub name: String,
    pub kind: String,
    pub cost: Option<Cost>,
    pub numbers: BTreeMap<String, f64>,
    pub modifiers: Vec<ModifierRec>,
    pub refs: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EconomySection {
    pub caches: Vec<CacheRecord>,
    pub cache_builders_by_faction: BTreeMap<String, Vec<String>>,
    pub factions_without_caches: Vec<String>,
    pub cp_table: CpTable,
    pub medics: Vec<GenericRecord>,
    pub repair_tuning: BTreeMap<String, f64>,
    pub repair: Vec<GenericRecord>,
    pub engineer_construction_rate: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WeaponClassRecord {
    pub class: String,
    pub weapon: WeaponDetail,
}

#[derive(Debug, Clone, Serialize)]
pub struct IconCheck {
    pub name: String,
    pub in_gfx: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SquadDeep {
    pub sbps: String,
    pub sbps_path: String,
    pub name: String,
    pub pbgid: Option<i64>,
    pub models: Vec<(String, f64)>,
    pub ebps_paths: Vec<String>,
    pub animator: String,
    pub model_rgm: String,
    pub model_rgm_in_vfs: bool,
    pub model: ModelRef,
    pub hitpoints_per_model: Option<f64>,
    pub cost_per_model: Cost,
    pub build_seconds_per_model: Option<f64>,
    pub hardpoint_weapons: Vec<String>,
    pub slot_items: Vec<SlotItemInfo>,
    pub granted_upgrades: Vec<String>,
    pub upgrades: Vec<CardButton>,
    pub abilities: Vec<CardButton>,
    pub icon: IconCheck,
    pub portrait_summer: IconCheck,
    pub portrait_winter: IconCheck,
    pub symbol: IconCheck,
    pub selection_group: String,
    pub upgrade_slots: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JaegerSection {
    pub command_squad: Option<SquadDeep>,
    pub panzergrenadier: Option<SquadDeep>,
    pub commander_upgrade: Option<CardButton>,
    pub commander_ability: Option<GenericRecord>,
    pub differences: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeepAudit {
    pub schema: String,
    pub expected_build: String,
    pub install_dir: String,
    pub locale: String,
    pub archives: Vec<String>,
    pub rgd_files_indexed: usize,
    pub gfx_parsed: bool,
    pub unresolved_key_hashes_named: BTreeMap<String, String>,
    pub explosives: ExplosivesSection,
    pub squad_upgrades: SquadUpgradesSection,
    pub ui_positions: UiPositionSection,
    pub bases: Vec<BaseRecord>,
    pub off_map: Vec<OffMapRecord>,
    pub economy: EconomySection,
    pub weapons: Vec<WeaponClassRecord>,
    pub jaeger: JaegerSection,
}

#[derive(Debug)]
pub struct ExportSummary {
    pub out_path: PathBuf,
    pub bytes: u64,
    pub elapsed_ms: u128,
    pub audit: DeepAudit,
}

// ---------------------------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------------------------

/// Run the deep audit and write it. Refuses any output path inside the git repo first.
pub fn export_deep_audit(
    vfs: &Vfs,
    install_dir: &Path,
    locale: &str,
    out: &Path,
) -> Result<ExportSummary> {
    let started = Instant::now();
    ensure_output_outside_repo(out)?;
    let audit = run_deep_audit(vfs, install_dir, locale)?;
    let bytes = write_json(out, &audit)?;
    Ok(ExportSummary {
        out_path: out.to_path_buf(),
        bytes,
        elapsed_ms: started.elapsed().as_millis(),
        audit,
    })
}

pub fn run_deep_audit(vfs: &Vfs, install_dir: &Path, locale: &str) -> Result<DeepAudit> {
    let mut ctx = Ctx::new(vfs, install_dir, locale);
    if ctx.rgd_paths.is_empty() {
        bail!("no attrib/*.rgd files mounted; is AttribArchive.sga present?");
    }
    let squads = ctx.mp_squads();
    let explosives = audit_explosives(&mut ctx, &squads);
    let squad_upgrades = audit_squad_upgrades(&mut ctx, &squads);
    let ui_positions = audit_ui_positions(&mut ctx, &squads);
    let bases = audit_bases(&mut ctx);
    let off_map = audit_off_map(&mut ctx);
    let economy = audit_economy(&mut ctx, &squads);
    let weapons = audit_weapons(&mut ctx);
    let jaeger = audit_jaeger(&mut ctx);

    let mut archives: Vec<String> = vfs.archives.iter().map(|a| a.name.clone()).collect();
    archives.sort();
    archives.dedup();
    let named = ctx.named_candidates();
    Ok(DeepAudit {
        schema: SCHEMA.to_string(),
        expected_build: EXPECTED_BUILD.to_string(),
        install_dir: install_dir.display().to_string(),
        locale: locale.to_string(),
        archives,
        rgd_files_indexed: ctx.rgd_paths.len(),
        gfx_parsed: ctx.gfx.is_some(),
        unresolved_key_hashes_named: named,
        explosives,
        squad_upgrades,
        ui_positions,
        bases,
        off_map,
        economy,
        weapons,
        jaeger,
    })
}

// ---------------------------------------------------------------------------------------------
// Context: VFS index, RGD -> JSON cache, UCS, gfx, sound folders
// ---------------------------------------------------------------------------------------------

struct Ctx<'a> {
    vfs: &'a Vfs,
    dict: KeyDictionary,
    /// Candidate-key hashes that the built-in + exe dictionary could not resolve.
    harvest_missing: BTreeSet<u32>,
    ucs: Option<UcsTable>,
    rgd_paths: Vec<String>,
    by_stem: HashMap<String, Vec<String>>,
    cache: HashMap<String, Option<Rc<Value>>>,
    gfx: Option<GfxIconAtlas>,
    sound_dirs: Vec<(String, BTreeSet<String>)>,
    weapon_cache: HashMap<String, Option<WeaponDetail>>,
}

impl<'a> Ctx<'a> {
    fn new(vfs: &'a Vfs, install_dir: &Path, locale: &str) -> Self {
        let mut dict = KeyDictionary::from_coh2_dir(install_dir);
        let mut harvest_missing = BTreeSet::new();
        for key in CANDIDATE_KEYS {
            let hash = poz2_rgd::rgd_key_hash(key);
            if dict.resolve(hash).is_none() {
                harvest_missing.insert(hash);
            }
            dict.insert(key);
        }
        let mut rgd_paths = Vec::new();
        let mut by_stem: HashMap<String, Vec<String>> = HashMap::new();
        let mut sound: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for entry in vfs.iter() {
            let path = &entry.vfs_path;
            if path.starts_with("attrib/") && path.ends_with(".rgd") {
                rgd_paths.push(path.clone());
                by_stem
                    .entry(stem_of(path).to_string())
                    .or_default()
                    .push(path.clone());
            } else if (path.starts_with("data/sound/weapons/")
                || path.starts_with("data/sound/effectbehaviors/weapon/"))
                && path.ends_with(".bsc")
            {
                // A weapon folder (`data/sound/weapons/<race>/<weapon>/`) or one effect file.
                let unit = if path.starts_with("data/sound/weapons/") {
                    path.rsplit_once('/').map(|(d, _)| d).unwrap_or(path)
                } else {
                    path.as_str()
                };
                let tokens = sound.entry(unit.to_string()).or_default();
                tokens.extend(name_tokens(stem_of(unit)));
            }
        }
        rgd_paths.sort();
        for paths in by_stem.values_mut() {
            paths.sort();
        }
        let ucs = UcsTable::load_from_coh2_dir(install_dir, locale).ok();
        let gfx = GfxIconAtlas::parse_from_vfs(vfs);
        Self {
            vfs,
            dict,
            harvest_missing,
            ucs,
            rgd_paths,
            by_stem,
            cache: HashMap::new(),
            gfx,
            sound_dirs: sound.into_iter().collect(),
            weapon_cache: HashMap::new(),
        }
    }

    /// Candidate keys the stock dictionary missed that do occur in a parsed file.
    fn named_candidates(&self) -> BTreeMap<String, String> {
        let wanted: BTreeMap<&str, u32> = CANDIDATE_KEYS
            .iter()
            .map(|key| (*key, poz2_rgd::rgd_key_hash(key)))
            .filter(|(_, hash)| self.harvest_missing.contains(hash))
            .collect();
        let mut seen = BTreeSet::new();
        fn walk<'k>(value: &Value, wanted: &BTreeMap<&'k str, u32>, seen: &mut BTreeSet<&'k str>) {
            match value {
                Value::Object(map) => {
                    for (key, child) in map {
                        if let Some((name, _)) = wanted.get_key_value(key.as_str()) {
                            seen.insert(*name);
                        }
                        walk(child, wanted, seen);
                    }
                }
                Value::Array(items) => items.iter().for_each(|c| walk(c, wanted, seen)),
                _ => {}
            }
        }
        for doc in self.cache.values().flatten() {
            walk(doc, &wanted, &mut seen);
        }
        seen.into_iter()
            .map(|name| (format!("{:#010x}", wanted[name]), name.to_string()))
            .collect()
    }

    fn doc(&mut self, path: &str) -> Option<Rc<Value>> {
        if let Some(hit) = self.cache.get(path) {
            return hit.clone();
        }
        let parsed = self
            .vfs
            .read(path)
            .ok()
            .and_then(|bytes| RgdFile::parse(&bytes).ok())
            .map(|rgd| Rc::new(rgd.to_json(&self.dict)));
        self.cache.insert(path.to_string(), parsed.clone());
        parsed
    }

    /// Best `attrib/<kind>/…/<stem>.rgd` path: multiplayer first, then the faction's folder.
    fn resolve(&self, kind: &str, stem: &str, faction: Option<&str>) -> Option<String> {
        let prefix = format!("attrib/{kind}/");
        let paths = self.by_stem.get(stem)?;
        paths
            .iter()
            .filter(|path| path.starts_with(&prefix))
            .min_by_key(|path| {
                let noise = u8::from(is_noise(path));
                let off_faction = match faction {
                    Some(code) => u8::from(faction_of(path) != Some(code)),
                    None => 0,
                };
                (noise, off_faction, path.len())
            })
            .cloned()
    }

    fn doc_for(
        &mut self,
        kind: &str,
        stem: &str,
        faction: Option<&str>,
    ) -> Option<(String, Rc<Value>)> {
        let path = self.resolve(kind, stem, faction)?;
        let doc = self.doc(&path)?;
        Some((path, doc))
    }

    fn paths_under(&self, prefix: &str) -> Vec<String> {
        let start = self.rgd_paths.partition_point(|p| p.as_str() < prefix);
        self.rgd_paths[start..]
            .iter()
            .take_while(|p| p.starts_with(prefix))
            .cloned()
            .collect()
    }

    fn loc(&self, value: Option<&Value>) -> String {
        let Some(value) = value else {
            return String::new();
        };
        let id = match value {
            Value::Number(n) => n.as_f64().map(|f| f as i64),
            Value::String(s) => {
                let s = s.trim();
                s.strip_prefix('$').unwrap_or(s).parse::<i64>().ok()
            }
            _ => None,
        };
        match (id, &self.ucs) {
            (Some(id), Some(ucs)) if id > 0 => ucs
                .get(id as i32)
                .map(|text| text.trim().to_string())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn icon_check(&self, name: &str) -> IconCheck {
        let in_gfx = !name.is_empty()
            && self.gfx.as_ref().is_some_and(|atlas| {
                atlas.has_icon(name)
                    || atlas.sub_image_size(name).is_some()
                    || atlas.sprite_layout(name).is_some()
                    || atlas.has_icon(&name.to_ascii_lowercase())
            });
        IconCheck {
            name: name.to_string(),
            in_gfx,
        }
    }

    fn archive_of(&self, path: &str) -> String {
        match self.vfs.get(path).map(|entry| &entry.source) {
            Some(VfsSource::ArchiveEntry { archive, .. }) => archive.name.clone(),
            Some(VfsSource::LooseFile(file)) => file.display().to_string(),
            None => String::new(),
        }
    }

    /// Multiplayer squad blueprints of the five factions: `(faction, stem, path)`.
    fn mp_squads(&self) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for faction in FACTIONS {
            for path in self.paths_under(&format!("attrib/sbps/races/{faction}/")) {
                let stem = stem_of(&path);
                if stem.ends_with("_mp") && !is_noise(&path) {
                    out.push((faction.to_string(), stem.to_string(), path.clone()));
                }
            }
        }
        out
    }

    fn sound_refs(&self, detail: &WeaponDetail) -> Vec<String> {
        let mut want: BTreeSet<String> = name_tokens(&detail.stem);
        want.extend(name_tokens(&detail.fx_munition_name));
        want.extend(name_tokens(
            detail.fx_tracer_name.trim_end_matches("_tracer"),
        ));
        want.retain(|t| !SOUND_STOP.contains(&t.as_str()));
        if want.is_empty() {
            return Vec::new();
        }
        let race_dir = detail.faction.as_str();
        let mut scored: Vec<(usize, bool, &String)> = self
            .sound_dirs
            .iter()
            .filter_map(|(dir, tokens)| {
                let shared = want.intersection(tokens).count();
                let distinctive = want
                    .intersection(tokens)
                    .any(|t| t.chars().any(|c| c.is_ascii_digit()) && t.len() >= 3);
                (shared >= 2 || distinctive).then(|| (shared, dir.contains(race_dir), dir))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2)));
        scored
            .into_iter()
            .take(4)
            .map(|(_, _, dir)| dir.clone())
            .collect()
    }

    fn weapon(&mut self, stem: &str, faction: Option<&str>) -> Option<WeaponDetail> {
        let key = format!("{stem}|{}", faction.unwrap_or(""));
        if let Some(hit) = self.weapon_cache.get(&key) {
            return hit.clone();
        }
        let detail = self.build_weapon(stem, faction);
        self.weapon_cache.insert(key, detail.clone());
        detail
    }

    fn build_weapon(&mut self, stem: &str, faction: Option<&str>) -> Option<WeaponDetail> {
        let (path, doc) = self.doc_for("weapon", stem, faction)?;
        let bag = doc.get("weapon_bag")?;
        let mut w = WeaponDetail {
            stem: stem.to_string(),
            archive: self.archive_of(&path),
            faction: faction_of(&path).unwrap_or("").to_string(),
            path,
            name: text(bag, "name"),
            weapon_type: text(bag, "weapon_type"),
            damage_min: num(bag, "damage/min"),
            damage_max: num(bag, "damage/max"),
            penetration_near: num(bag, "penetration/near"),
            penetration_mid: num(bag, "penetration/mid"),
            penetration_far: num(bag, "penetration/far"),
            accuracy_near: num(bag, "accuracy/near"),
            accuracy_mid: num(bag, "accuracy/mid"),
            accuracy_far: num(bag, "accuracy/far"),
            range_min: num(bag, "range/min"),
            range_max: num(bag, "range/max"),
            range_near: num(bag, "range/distance/near"),
            range_mid: num(bag, "range/distance/mid"),
            range_far: num(bag, "range/distance/far"),
            wind_up: num(bag, "fire/wind_up"),
            wind_down: num(bag, "fire/wind_down"),
            fire_aim_time_min: num(bag, "aim/fire_aim_time/min"),
            fire_aim_time_max: num(bag, "aim/fire_aim_time/max"),
            ready_aim_time_min: num(bag, "aim/ready_aim_time/min"),
            ready_aim_time_max: num(bag, "aim/ready_aim_time/max"),
            can_burst: boolean(bag, "burst/can_burst"),
            burst_duration_min: num(bag, "burst/duration/min"),
            burst_duration_max: num(bag, "burst/duration/max"),
            burst_rate_of_fire_min: num(bag, "burst/rate_of_fire/min"),
            burst_rate_of_fire_max: num(bag, "burst/rate_of_fire/max"),
            cooldown_min: num(bag, "cooldown/duration/min"),
            cooldown_max: num(bag, "cooldown/duration/max"),
            reload_duration_min: num(bag, "reload/duration/min"),
            reload_duration_max: num(bag, "reload/duration/max"),
            reload_frequency_min: num(bag, "reload/frequency/min"),
            reload_frequency_max: num(bag, "reload/frequency/max"),
            setup_seconds: num(bag, "setup/duration"),
            teardown_seconds: num(bag, "teardown/duration"),
            suppression: num(bag, "suppression/amount"),
            arc_left: num(bag, "tracking/normal/max_left"),
            arc_right: num(bag, "tracking/normal/max_right"),
            arc_up: num(bag, "tracking/normal/max_up"),
            arc_down: num(bag, "tracking/normal/max_down"),
            traverse_speed: num(bag, "tracking/normal/speed_horizontal"),
            elevation_speed: num(bag, "tracking/normal/speed_vertical"),
            fire_cone_angle: num(bag, "tracking/fire_cone_angle"),
            scatter_angle: num(bag, "scatter/angle_scatter"),
            scatter_distance_max: num(bag, "scatter/distance_scatter_max"),
            scatter_distance_offset: num(bag, "scatter/distance_scatter_offset"),
            scatter_distance_ratio: num(bag, "scatter/distance_scatter_ratio"),
            fow_angle_multiplier: num(bag, "scatter/fow_angle_multiplier"),
            fow_distance_multiplier: num(bag, "scatter/fow_distance_multiplier"),
            projectile: text(bag, "projectile/projectile"),
            fx_munition_name: text(bag, "fx_munition_name"),
            fx_tracer_name: text(bag, "fx_tracer_name"),
            fx_action_target_name: text(bag, "fx_action_target_name"),
            ..WeaponDetail::default()
        };
        if let Some(area) = at(bag, "area_effect") {
            let radius = num(area, "area_info/radius");
            if radius.is_some_and(|r| r > 0.0) || num(area, "distance/far").is_some_and(|d| d > 0.0)
            {
                w.area_effect = Some(AreaEffect {
                    area_type: text(area, "area_info/area_type"),
                    radius,
                    angle_left: num(area, "area_info/angle_left"),
                    angle_right: num(area, "area_info/angle_right"),
                    distance_near: num(area, "distance/near"),
                    distance_mid: num(area, "distance/mid"),
                    distance_far: num(area, "distance/far"),
                    damage_near: num(area, "damage/near"),
                    damage_mid: num(area, "damage/mid"),
                    damage_far: num(area, "damage/far"),
                    aoe_penetration_near: num(area, "aoe_penetration/near"),
                    aoe_penetration_mid: num(area, "aoe_penetration/mid"),
                    aoe_penetration_far: num(area, "aoe_penetration/far"),
                    suppression_near: num(area, "suppression/near"),
                    friendly_damage_near: num(area, "damage_friendly/near"),
                    has_friendly_fire: boolean(area, "has_friendly_fire"),
                });
            }
        }
        if let Some(Value::Object(cover)) = at(bag, "cover_table") {
            for (key, row) in cover {
                if let Some(mult) = cover_mult(row) {
                    w.cover.insert(key.clone(), mult);
                }
            }
        }
        if let Some(table) = at(bag, "target_type_table") {
            for row in table_rows(table) {
                let unit_type = text(row, "unit_type");
                if unit_type.is_empty() {
                    continue;
                }
                let m = at(row, "weapon_multipliers").unwrap_or(row);
                w.target_types.push(TargetTypeMult {
                    unit_type,
                    accuracy: num(m, "accuracy_multiplier").unwrap_or(1.0),
                    damage: num(m, "damage_multiplier").unwrap_or(1.0),
                    penetration: num(m, "penetration_multiplier").unwrap_or(1.0),
                    suppression: num(m, "suppression_multiplier").unwrap_or(1.0),
                });
            }
        }
        if let Value::Object(map) = bag {
            for (key, value) in map {
                if !value.is_object() && !value.is_array() {
                    if key.starts_with("0x") {
                        w.unresolved_flags.insert(key.clone(), value.clone());
                    } else if key.contains("reveal") || key.contains("fow") {
                        w.reveal_flags.insert(key.clone(), value.clone());
                    }
                }
            }
            for (key, value) in deep_scalars(bag) {
                if (key.contains("reveal") || key.contains("fow")) && !key.starts_with("scatter/") {
                    w.reveal_flags.insert(key, value);
                }
            }
        }
        if !w.projectile.is_empty()
            && let Some((_, proj)) = self.doc_for("ebps", &w.projectile.clone(), None)
        {
            w.projectile_fuse_seconds = num(&proj, "projectile_ext/delay_detonate_time");
            w.projectile_speed = num(&proj, "projectile_ext/speed");
        }
        w.sound_refs = self.sound_refs(&w);
        w.sound_match = if w.sound_refs.is_empty() {
            "none".to_string()
        } else {
            "name-token overlap with data/sound/weapons folders (heuristic; retail binds audio through art events)".to_string()
        };
        Some(w)
    }

    fn slot_item(&mut self, stem: &str, faction: Option<&str>) -> Option<SlotItemInfo> {
        let (path, doc) = self.doc_for("slot_item", stem, faction)?;
        let bag = doc.get("slot_item_bag")?;
        let weapon = text(bag, "weapon/weapon");
        let weapon_name = if weapon.is_empty() {
            String::new()
        } else {
            self.weapon(&weapon, faction)
                .map(|w| w.name)
                .unwrap_or_default()
        };
        Some(SlotItemInfo {
            stem: stem.to_string(),
            path,
            slot_size: num(bag, "slot_size"),
            can_stack_max: num(bag, "can_stack_max"),
            weapon,
            weapon_name,
        })
    }

    fn ability_button(&mut self, stem: &str, faction: Option<&str>) -> Option<CardButton> {
        let (path, doc) = self.doc_for("abilities", stem, faction)?;
        let bag = doc.get("ability_bag")?;
        Some(CardButton {
            stem: stem.to_string(),
            path,
            kind: "ability".to_string(),
            name: self.loc(at(bag, "ui_info/screen_name")),
            hotkey: text(bag, "ui_info/hotkey_name"),
            icon: text(bag, "ui_info/icon_name"),
            ui_group: text(bag, "ui_group"),
            ui_position: ui_pos(bag.get("ui_position")),
            cost: at(bag, "cost").map(cost_of),
            time_seconds: None,
        })
    }

    fn upgrade_button(&mut self, stem: &str, faction: Option<&str>) -> Option<CardButton> {
        let (path, doc) = self.doc_for("upgrade", stem, faction)?;
        let bag = doc.get("upgrade_bag")?;
        Some(CardButton {
            stem: stem.to_string(),
            path,
            kind: "upgrade".to_string(),
            name: self.loc(at(bag, "ui_info/screen_name")),
            hotkey: text(bag, "ui_info/hotkey_name"),
            icon: text(bag, "ui_info/icon_name"),
            ui_group: text(bag, "ui_group"),
            ui_position: ui_pos(bag.get("ui_position")),
            cost: at(bag, "time_cost/cost").map(cost_of),
            time_seconds: num(bag, "time_cost/time_seconds"),
        })
    }

    fn generic(&mut self, path: &str, kind: &str) -> Option<GenericRecord> {
        let doc = self.doc(path)?;
        let bag = doc
            .get("ability_bag")
            .or_else(|| doc.get("upgrade_bag"))
            .unwrap_or(&doc);
        let name = self.loc(at(bag, "ui_info/screen_name"));
        let cost = at(bag, "cost")
            .or_else(|| at(bag, "time_cost/cost"))
            .map(cost_of);
        let mut numbers = BTreeMap::new();
        for (key, value) in deep_scalars(bag) {
            let leaf = key.rsplit('/').next().unwrap_or(&key);
            if NUMBER_HINTS.iter().any(|hint| leaf.contains(hint))
                && let Some(n) = value.as_f64()
            {
                numbers.insert(key, round5(n));
            }
        }
        Some(GenericRecord {
            stem: stem_of(path).to_string(),
            path: path.to_string(),
            faction: faction_of(path).unwrap_or("").to_string(),
            name,
            kind: kind.to_string(),
            cost,
            numbers,
            modifiers: modifiers_of(bag),
            refs: refs_of(bag),
        })
    }
}

const SOUND_STOP: &[&str] = &[
    "mp", "gun", "weapon", "team", "squad", "fire", "the", "of", "sp", "ai", "vet", "upgrade",
    "item", "axis", "aef", "soviet", "german", "british", "west", "at", "tank", "main", "mm",
    "tracer", "target", "shell", "default", "distant", "mech", "loop", "ring", "out", "duck",
];

const NUMBER_HINTS: &[&str] = &[
    "delay", "count", "num", "shot", "shell", "salvo", "scatter", "radius", "duration", "interval",
    "wave", "plane", "burst", "time", "heal", "repair", "rate", "range", "value", "speed",
    "amount", "spawn", "respawn", "distance",
];

// ---------------------------------------------------------------------------------------------
// 1. Grenades, mines and thrown explosives
// ---------------------------------------------------------------------------------------------

const EXPLOSIVE_WORDS: &[&str] = &[
    "grenade",
    "molotov",
    "cocktail",
    "satchel",
    "gammon",
    "mills_bomb",
    "panzerfaust",
    "faust",
    "sticky_bomb",
    "bundled",
    "greande",
];

fn audit_explosives(ctx: &mut Ctx<'_>, squads: &[(String, String, String)]) -> ExplosivesSection {
    let squad_abilities = squad_ability_index(ctx, squads);
    let mut abilities = Vec::new();
    for path in ctx.paths_under("attrib/abilities/") {
        let stem = stem_of(&path).to_string();
        let Some(faction) = faction_of(&path) else {
            continue;
        };
        if is_noise(&path) || !(stem.ends_with("_mp") || squad_abilities.contains_key(&stem)) {
            continue;
        }
        let thrown = path.contains("/grenades/")
            || path.contains("/accessory_weapons/")
            || EXPLOSIVE_WORDS.iter().any(|w| stem.contains(w));
        if !thrown || stem.contains("unlock") || stem.contains("display_") {
            continue;
        }
        let Some(doc) = ctx.doc(&path) else {
            continue;
        };
        let Some(bag) = doc.get("ability_bag") else {
            continue;
        };
        let actions = at(bag, "action_list").cloned().unwrap_or(Value::Null);
        let accessory_items = deep_strings(&actions, &["accessory_weapon_item", "slot_item"]);
        let direct_weapons = deep_strings(&actions, &["weapon", "weapon_name"]);
        let mut weapons = Vec::new();
        for item in &accessory_items {
            if let Some(slot) = ctx.slot_item(item, Some(faction))
                && !slot.weapon.is_empty()
                && let Some(w) = ctx.weapon(&slot.weapon, Some(faction))
            {
                weapons.push(w);
            }
        }
        for stem in &direct_weapons {
            if let Some(w) = ctx.weapon(stem, Some(faction)) {
                weapons.push(w);
            }
        }
        let mut cast_delays = Vec::new();
        for (key, value) in deep_scalars(&actions) {
            if (key.ends_with("delay/delay") || key == "delay")
                && let Some(n) = value.as_f64()
            {
                cast_delays.push(round5(n));
            }
        }
        let mut target_refs: Vec<String> = refs_of(bag)
            .into_iter()
            .filter(|r| r.contains("type_ability_target_type"))
            .collect();
        target_refs.sort();
        target_refs.dedup();
        let category = explosive_category(&stem, &weapons);
        let target_filter = explosive_filter(&target_refs, &weapons, &category);
        abilities.push(ExplosiveAbility {
            name: ctx.loc(at(bag, "ui_info/screen_name")),
            icon: text(bag, "ui_info/icon_name"),
            category,
            cost: at(bag, "cost").map(cost_of).unwrap_or_default(),
            range: num(bag, "range"),
            recharge_seconds: num(bag, "recharge_time"),
            activation: text(bag, "activation"),
            target: text(bag, "target"),
            ui_position: ui_pos(bag.get("ui_position")),
            hotkey: text(bag, "ui_info/hotkey_name"),
            can_target_in_fow: boolean(bag, "can_target_in_fow"),
            cast_delays,
            reticule_radius: num(bag, "ui_reticule_radius_max"),
            required_upgrades: requirement_names(
                at(bag, "requirements").unwrap_or(&Value::Null),
                "required_player_upgrade",
                true,
            ),
            target_filter,
            target_refs,
            accessory_items,
            weapons,
            used_by_squads: squad_abilities.get(&stem).cloned().unwrap_or_default(),
            faction: faction.to_string(),
            stem,
            path,
        });
    }
    abilities.sort_by(|a, b| {
        faction_ord(&a.faction)
            .cmp(&faction_ord(&b.faction))
            .then(a.stem.cmp(&b.stem))
    });

    let builders = construction_index(ctx, squads);
    let mut mines = Vec::new();
    for faction in FACTIONS {
        for path in ctx.paths_under(&format!("attrib/ebps/races/{faction}/")) {
            let stem = stem_of(&path).to_string();
            if is_noise(&path) || !stem.ends_with("_mp") || !stem.contains("mine") {
                continue;
            }
            if stem.contains("border") || stem.contains("sweeper") || stem.contains("marker") {
                continue;
            }
            let Some(record) = mine_record(ctx, &path, faction, &builders) else {
                continue;
            };
            mines.push(record);
        }
    }
    ExplosivesSection { abilities, mines }
}

fn mine_record(
    ctx: &mut Ctx<'_>,
    path: &str,
    faction: &str,
    builders: &HashMap<String, Vec<CardButton>>,
) -> Option<MineRecord> {
    let doc = ctx.doc(path)?;
    let has_mine = doc.get("mine_ext").is_some();
    let field = at(&doc, "construction_ext/field_placement_info/replace_entity")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !has_mine && field.is_empty() {
        return None;
    }
    let stem = stem_of(path).to_string();
    let trigger_type = text(&doc, "mine_ext/trigger_type");
    let mut weapons = Vec::new();
    for weapon in deep_strings(doc.get("combat_ext").unwrap_or(&Value::Null), &["weapon"]) {
        if let Some(w) = ctx.weapon(&weapon, Some(faction)) {
            weapons.push(w);
        }
    }
    let mut child_mines = Vec::new();
    if !field.is_empty()
        && let Some(child_path) = ctx.resolve("ebps", &field, Some(faction))
        && child_path != path
        && let Some(child) = mine_record(ctx, &child_path, faction, builders)
    {
        child_mines.push(child);
    }
    let target_filter = match trigger_type.as_str() {
        "vehicle" => "vehicle".to_string(),
        "infantry" => "infantry".to_string(),
        "" if !child_mines.is_empty() => child_mines[0].target_filter.clone(),
        _ => "all".to_string(),
    };
    Some(MineRecord {
        name: ctx.loc(find_ui_value(&doc, "screen_name")),
        animator: text(&doc, "entity_blueprint_ext/animator"),
        cost: at(&doc, "cost_ext/time_cost/cost")
            .map(cost_of)
            .unwrap_or_default(),
        build_seconds: num(&doc, "cost_ext/time_cost/time_seconds"),
        hitpoints: num(&doc, "health_ext/hitpoints"),
        trigger_type,
        target_filter,
        initial_delay_seconds: num(&doc, "mine_ext/initial_delay_seconds"),
        defuse_seconds: num(&doc, "mine_ext/defuse_seconds"),
        detonate_radius: num(&doc, "mine_ext/detonate_radius"),
        placement_type: text(&doc, "construction_ext/placement_type"),
        field_replace_count: num(&doc, "construction_ext/field_placement_info/replace_count"),
        field_border_entity: text(&doc, "construction_ext/field_placement_info/border_entity"),
        field_replace_entity: field,
        spacing_distance: num(&doc, "construction_ext/spacing_distance"),
        weapons,
        child_mines,
        builders: builders
            .get(&stem)
            .map(|b| b.iter().map(|c| c.stem.clone()).collect())
            .unwrap_or_default(),
        faction: faction.to_string(),
        stem,
        path: path.to_string(),
    })
}

fn explosive_category(stem: &str, weapons: &[WeaponDetail]) -> String {
    let s = stem;
    if s.contains("smoke") || s.contains("no77") {
        "smoke".into()
    } else if s.contains("molotov")
        || s.contains("cocktail")
        || s.contains("fire_grenade")
        || s.contains("incendiary")
    {
        "incendiary".into()
    } else if s.contains("satchel") || s.contains("gammon") && s.contains("heavy") {
        "satchel".into()
    } else if s.contains("anti_tank")
        || s.contains("antitank")
        || s.contains("_at_")
        || s.contains("heat")
        || s.contains("faust")
        || s.contains("sticky")
        || weapons.iter().any(|w| {
            w.target_types
                .iter()
                .any(|t| t.unit_type == "infantry" && t.damage <= 0.2)
        })
    {
        "anti_tank".into()
    } else if s.contains("rifle_grenade") || s.contains("grenade_shot") {
        "rifle_grenade".into()
    } else {
        "frag".into()
    }
}

fn explosive_filter(target_refs: &[String], weapons: &[WeaponDetail], category: &str) -> String {
    let joined = target_refs.join(" ");
    if joined.contains("vehicle") {
        return "vehicle".into();
    }
    if joined.contains("infantry") {
        return "infantry".into();
    }
    let infantry_immune = weapons.iter().any(|w| {
        w.target_types
            .iter()
            .any(|t| t.unit_type == "infantry" && t.damage <= 0.05)
    });
    if infantry_immune || category == "anti_tank" {
        return "vehicle (weapon multipliers)".into();
    }
    "all".into()
}

// ---------------------------------------------------------------------------------------------
// 2. Squad weapon upgrades
// ---------------------------------------------------------------------------------------------

fn audit_squad_upgrades(
    ctx: &mut Ctx<'_>,
    squads: &[(String, String, String)],
) -> SquadUpgradesSection {
    let mut buyers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut squad_slots = Vec::new();
    for (faction, stem, path) in squads {
        let Some(doc) = ctx.doc(path) else {
            continue;
        };
        for upgrade in list_strings(at(&doc, "squad_upgrade_ext/upgrades")) {
            buyers.entry(upgrade).or_default().insert(stem.clone());
        }
        let mut item_slot_numbers = BTreeMap::new();
        for (key, value) in deep_scalars(doc.get("squad_item_slot_ext").unwrap_or(&Value::Null)) {
            if let Some(n) = value.as_f64() {
                item_slot_numbers.insert(key, round5(n));
            }
        }
        squad_slots.push(SquadSlots {
            sbps: stem.clone(),
            faction: faction.clone(),
            upgrade_slots: num(&doc, "squad_upgrade_ext/number_of_slots"),
            item_slot_numbers,
        });
    }
    let mut stems: BTreeMap<String, Option<String>> = BTreeMap::new();
    for stem in buyers.keys() {
        stems.insert(stem.clone(), None);
    }
    for faction in FACTIONS {
        for path in ctx.paths_under(&format!("attrib/upgrade/{faction}/items/")) {
            if !is_noise(&path) && stem_of(&path).ends_with("_mp") {
                stems.insert(stem_of(&path).to_string(), Some(faction.to_string()));
            }
        }
    }
    let mut upgrades = Vec::new();
    for (stem, faction_hint) in stems {
        let faction_hint = faction_hint.or_else(|| {
            buyers
                .get(&stem)
                .and_then(|b| b.iter().next())
                .and_then(|s| squads.iter().find(|(_, st, _)| st == s))
                .map(|(f, _, _)| f.clone())
        });
        let Some((path, doc)) = ctx.doc_for("upgrade", &stem, faction_hint.as_deref()) else {
            continue;
        };
        let Some(bag) = doc.get("upgrade_bag") else {
            continue;
        };
        let faction = faction_of(&path)
            .map(str::to_string)
            .or(faction_hint)
            .unwrap_or_default();
        if !FACTIONS.contains(&faction.as_str()) {
            continue;
        }
        let item_stems = deep_strings(at(bag, "actions").unwrap_or(&Value::Null), &["slot_item"]);
        let mut slot_items = Vec::new();
        for item in item_stems {
            if let Some(info) = ctx.slot_item(&item, Some(&faction)) {
                slot_items.push(info);
            }
        }
        let requirements = at(bag, "requirements").cloned().unwrap_or(Value::Null);
        upgrades.push(SquadUpgradeRecord {
            name: ctx.loc(at(bag, "ui_info/screen_name")),
            icon: text(bag, "ui_info/icon_name"),
            hotkey: text(bag, "ui_info/hotkey_name"),
            ui_position: ui_pos(bag.get("ui_position")),
            cost: at(bag, "time_cost/cost").map(cost_of).unwrap_or_default(),
            time_seconds: num(bag, "time_cost/time_seconds"),
            owner_type: text(bag, "owner_type"),
            local_max_limit: num(bag, "local_max_limit"),
            global_max_limit: num(bag, "global_max_limit"),
            slot_items,
            required_free_slot_size: deep_number(&requirements, "required_free_slot_size"),
            required_player_upgrades: requirement_names(
                &requirements,
                "required_player_upgrade",
                true,
            ),
            blocked_by_player_upgrades: requirement_names(
                &requirements,
                "required_player_upgrade",
                false,
            ),
            required_squad_upgrades: requirement_names(
                &requirements,
                "required_squad_upgrade",
                true,
            ),
            required_structures: requirement_names(&requirements, "required_structure", true),
            forbidding_squad_upgrades: requirement_names(
                &requirements,
                "required_squad_upgrade",
                false,
            ),
            requirement_refs: refs_of(&requirements),
            buyers: buyers
                .get(&stem)
                .map(|b| b.iter().cloned().collect())
                .unwrap_or_default(),
            faction,
            stem,
            path,
        });
    }
    upgrades.sort_by(|a, b| {
        faction_ord(&a.faction)
            .cmp(&faction_ord(&b.faction))
            .then(a.stem.cmp(&b.stem))
    });
    let mut weapon_rack_items = Vec::new();
    for faction in FACTIONS {
        for path in ctx.paths_under(&format!("attrib/ebps/races/{faction}/buildings/")) {
            if is_noise(&path) || !stem_of(&path).contains("weapon_rack") {
                continue;
            }
            let Some(doc) = ctx.doc(&path) else {
                continue;
            };
            let Some(ext) = doc.get("slotitem_ext").cloned() else {
                continue;
            };
            let mut slot_items = Vec::new();
            for stem in deep_strings(
                ext.get("on_pickup_actions").unwrap_or(&Value::Null),
                &["slot_item"],
            ) {
                if let Some(info) = ctx.slot_item(&stem, Some(faction)) {
                    slot_items.push(info);
                }
            }
            weapon_rack_items.push(RackItem {
                rack: stem_of(&path).to_string(),
                name: ctx.loc(at(&ext, "unlimited_option/item_screen_name")),
                item_cost: at(&ext, "unlimited_option/item_cost")
                    .map(cost_of)
                    .unwrap_or_default(),
                pickup_radius: num(&ext, "pickup_radius"),
                required_player_upgrades: requirement_names(
                    ext.get("pickup_requirements").unwrap_or(&Value::Null),
                    "required_player_upgrade",
                    true,
                ),
                slot_items,
                faction: faction.to_string(),
                path,
            });
        }
    }
    SquadUpgradesSection {
        upgrades,
        weapon_rack_items,
        squad_slots,
    }
}

// ---------------------------------------------------------------------------------------------
// 3. Command-card ui_position
// ---------------------------------------------------------------------------------------------

fn audit_ui_positions(ctx: &mut Ctx<'_>, squads: &[(String, String, String)]) -> UiPositionSection {
    let mut buildings = Vec::new();
    for faction in FACTIONS {
        for path in ctx.paths_under(&format!("attrib/ebps/races/{faction}/buildings/")) {
            if is_noise(&path) || path.contains("wreck") || !stem_of(&path).ends_with("_mp") {
                continue;
            }
            let Some(doc) = ctx.doc(&path) else {
                continue;
            };
            let upgrades = list_strings(at(&doc, "upgrade_ext/standard_upgrades"));
            let spawns = spawn_buttons(ctx, &doc, faction);
            if upgrades.is_empty() && spawns.is_empty() {
                continue;
            }
            let mut buttons = spawns;
            for stem in &upgrades {
                if let Some(button) = ctx.upgrade_button(stem, Some(faction)) {
                    buttons.push(button);
                }
            }
            for stem in list_strings(at(&doc, "ability_ext/abilities")) {
                if let Some(button) = ctx.ability_button(&stem, Some(faction)) {
                    buttons.push(button);
                }
            }
            sort_buttons(&mut buttons);
            buildings.push(CommandCard {
                faction: faction.to_string(),
                owner: stem_of(&path).to_string(),
                name: ctx.loc(find_ui_value(&doc, "screen_name")),
                owner_path: path.clone(),
                owner_kind: "building".to_string(),
                buttons,
            });
        }
    }

    let mut engineers = Vec::new();
    let mut infantry = Vec::new();
    for (faction, stem, path) in squads {
        let Some(doc) = ctx.doc(path) else {
            continue;
        };
        let name = ctx.loc(find_ui_value(
            doc.get("squad_ui_ext").unwrap_or(&Value::Null),
            "screen_name",
        ));
        if let Some(groups) = at(&doc, "squad_engineer_ext/construction_groups") {
            let mut buttons = Vec::new();
            for group in table_rows(groups) {
                let menu = text(group, "construction_menu");
                for item in table_rows(at(group, "construction_items").unwrap_or(&Value::Null)) {
                    let ebp = text(item, "ebp");
                    if ebp.is_empty() {
                        continue;
                    }
                    let (ebp_path, cost, time, icon, label) =
                        match ctx.doc_for("ebps", &ebp, Some(faction)) {
                            Some((p, d)) => (
                                p,
                                at(&d, "cost_ext/time_cost/cost").map(cost_of),
                                num(&d, "cost_ext/time_cost/time_seconds"),
                                find_ui_value(&d, "icon_name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                ctx.loc(find_ui_value(&d, "screen_name")),
                            ),
                            None => (String::new(), None, None, String::new(), String::new()),
                        };
                    buttons.push(CardButton {
                        stem: ebp,
                        path: ebp_path,
                        kind: "construction".to_string(),
                        name: label,
                        hotkey: String::new(),
                        icon,
                        ui_group: menu.clone(),
                        ui_position: ui_pos(item.get("ui_position")),
                        cost,
                        time_seconds: time,
                    });
                }
            }
            if !buttons.is_empty() {
                sort_buttons(&mut buttons);
                engineers.push(CommandCard {
                    faction: faction.clone(),
                    owner: stem.clone(),
                    owner_path: path.clone(),
                    owner_kind: "engineer_construction".to_string(),
                    name: name.clone(),
                    buttons,
                });
            }
        }
        if !path.contains("/soldiers/") {
            continue;
        }
        let mut buttons = Vec::new();
        for ability in list_strings(at(&doc, "squad_ability_ext/abilities")) {
            if let Some(button) = ctx.ability_button(&ability, Some(faction))
                && button.ui_position.is_some()
                && !button.icon.is_empty()
            {
                buttons.push(button);
            }
        }
        for upgrade in list_strings(at(&doc, "squad_upgrade_ext/upgrades")) {
            if let Some(button) = ctx.upgrade_button(&upgrade, Some(faction)) {
                buttons.push(button);
            }
        }
        sort_buttons(&mut buttons);
        infantry.push(CommandCard {
            faction: faction.clone(),
            owner: stem.clone(),
            owner_path: path.clone(),
            owner_kind: "infantry".to_string(),
            name,
            buttons,
        });
    }

    let hq = buildings
        .iter()
        .find(|card| card.owner == "german_hq_mp")
        .cloned();
    let grenadiers = infantry
        .iter()
        .find(|card| card.owner == "grenadier_squad_mp")
        .cloned();
    let escalate = hq
        .as_ref()
        .and_then(|card| {
            card.buttons
                .iter()
                .find(|b| b.stem == "battle_phase_2_mp")
                .cloned()
        })
        .or_else(|| ctx.upgrade_button("battle_phase_2_mp", Some("german")));
    let mg42 = grenadiers
        .as_ref()
        .and_then(|card| {
            card.buttons
                .iter()
                .find(|b| b.stem == "grenadier_mg42_lmg_mp")
                .cloned()
        })
        .or_else(|| ctx.upgrade_button("grenadier_mg42_lmg_mp", Some("german")));
    let note = match (&escalate, &mg42) {
        (Some(e), Some(m)) => format!(
            "Escalate to Battle Phase 1 (`battle_phase_2_mp`, panel `{}`) sits at ui_position {} on german_hq_mp; \
             the Grenadier MG42 (`grenadier_mg42_lmg_mp`, panel `{}`) sits at ui_position {} on grenadier_squad_mp. \
             Same raw slot, different command cards.",
            e.ui_group,
            e.ui_position.map(|p| p.raw).unwrap_or(-1),
            m.ui_group,
            m.ui_position.map(|p| p.raw).unwrap_or(-1)
        ),
        _ => "battle_phase_2_mp or grenadier_mg42_lmg_mp not found".to_string(),
    };
    let escalate_vs_mg42 = EscalateCheck {
        hq_ebps: hq
            .as_ref()
            .map(|c| c.owner_path.clone())
            .unwrap_or_default(),
        escalate_battle_phase: escalate,
        grenadier_mg42_lmg: mg42,
        hq_buttons: hq.map(|c| c.buttons).unwrap_or_default(),
        grenadier_buttons: grenadiers.map(|c| c.buttons).unwrap_or_default(),
        note,
    };

    let mut histogram: BTreeMap<String, BTreeMap<i64, usize>> = BTreeMap::new();
    for prefix in ["attrib/abilities/", "attrib/upgrade/"] {
        for path in ctx.paths_under(prefix) {
            if is_noise(&path) || !stem_of(&path).ends_with("_mp") {
                continue;
            }
            let Some(doc) = ctx.doc(&path) else {
                continue;
            };
            let Some(bag) = doc.get("ability_bag").or_else(|| doc.get("upgrade_bag")) else {
                continue;
            };
            if let Some(pos) = bag.get("ui_position").and_then(Value::as_f64) {
                let group = text(bag, "ui_group");
                *histogram
                    .entry(if group.is_empty() {
                        "(none)".to_string()
                    } else {
                        group
                    })
                    .or_default()
                    .entry(pos as i64)
                    .or_default() += 1;
            }
        }
    }

    UiPositionSection {
        encoding_note: "ui_position is the raw retail integer. row = raw / 10 and column = raw % 10 is an \
            inferred split: squad abilities use 2x-3x, construction menus 1x-2x, squad and building \
            upgrades 0-11 on the unit_upgrade_panel, spawns 1x. 0 means engine auto-placement."
            .to_string(),
        escalate_vs_mg42,
        buildings,
        engineers,
        infantry,
        histogram,
    }
}

fn spawn_buttons(ctx: &mut Ctx<'_>, doc: &Value, faction: &str) -> Vec<CardButton> {
    let mut out = Vec::new();
    let Some(items) = at(doc, "spawner_ext/spawn_items") else {
        return out;
    };
    let mut rows = Vec::new();
    flatten_rows(items, &mut rows);
    for row in rows {
        let squad = text(row, "squad");
        if squad.is_empty() {
            continue;
        }
        let (path, name, icon, hotkey, cost, time) =
            match ctx.doc_for("sbps", &squad, Some(faction)) {
                Some((p, d)) => {
                    let ui = d.get("squad_ui_ext").cloned().unwrap_or(Value::Null);
                    let mut cost = Cost::default();
                    let mut time = 0.0;
                    for (ebp, count) in loadout(&d) {
                        if let Some((_, e)) = ctx.doc_for("ebps", &ebp, Some(faction)) {
                            if let Some(c) = at(&e, "cost_ext/time_cost/cost") {
                                add_cost(&mut cost, &cost_of(c), count);
                            }
                            time +=
                                num(&e, "cost_ext/time_cost/time_seconds").unwrap_or(0.0) * count;
                        }
                    }
                    (
                        p,
                        ctx.loc(find_ui_value(&ui, "screen_name")),
                        find_ui_value(&ui, "icon_name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        find_ui_value(&ui, "hotkey_name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        Some(cost),
                        Some(round5(time)),
                    )
                }
                None => (
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    None,
                    None,
                ),
            };
        out.push(CardButton {
            stem: squad,
            path,
            kind: "spawn".to_string(),
            name,
            hotkey,
            icon,
            ui_group: "production".to_string(),
            ui_position: ui_pos(row.get("ui_position")),
            cost,
            time_seconds: time,
        });
    }
    out
}

fn sort_buttons(buttons: &mut [CardButton]) {
    buttons.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then(
                a.ui_position
                    .map(|p| p.raw)
                    .cmp(&b.ui_position.map(|p| p.raw)),
            )
            .then(a.stem.cmp(&b.stem))
    });
}

// ---------------------------------------------------------------------------------------------
// 4. Base stampers and base entities
// ---------------------------------------------------------------------------------------------

fn audit_bases(ctx: &mut Ctx<'_>) -> Vec<BaseRecord> {
    let mut out = Vec::new();
    for faction in FACTIONS {
        let stamper_path = ctx
            .paths_under(&format!(
                "attrib/ebps/races/{faction}/buildings/base_building/"
            ))
            .into_iter()
            .find(|p| stem_of(p).ends_with("base_stamper"));
        let stamper = stamper_path.and_then(|p| stamper_info(ctx, &p));
        let mut record = BaseRecord {
            faction: faction.to_string(),
            stamper,
            hq: Vec::new(),
            base_buildings: Vec::new(),
            defenses: Vec::new(),
            weapon_racks: Vec::new(),
            note: "Retail places MP base buildings from the starting position and the race's base stamper. \
                The offsets are not attributes in AttribArchive.sga: `aefbasestamp.stamp` and \
                `british_base.stamp` place every building of those two yards (see `m85_yard.rs`), the \
                other armies' stamps hold only terrain flatten / impass boxes, metres relative to the \
                stamper, to align buildings against."
                .to_string(),
        };
        for path in ctx.paths_under(&format!("attrib/ebps/races/{faction}/buildings/")) {
            let stem = stem_of(&path).to_string();
            if is_noise(&path) || stem.ends_with("base_stamper") {
                continue;
            }
            let fixture = stem.contains("weapon_rack") || stem.contains("aef_base");
            if stem.contains("wreck") || !(stem.ends_with("_mp") || fixture) {
                continue;
            }
            let spawns_engineer = ctx.doc(&path).is_some_and(|doc| {
                deep_strings(doc.get("spawner_ext").unwrap_or(&Value::Null), &["squad"])
                    .iter()
                    .any(|squad| squad == engineer_of(faction))
            });
            let role = if stem.contains("weapon_rack") {
                "weapon_rack"
            } else if stem.contains("starting_position")
                || stem.contains("aef_base")
                || (stem.contains("pillbox") && stem.contains("base"))
                || stem.contains("hq_field_artillery")
            {
                "defense"
            } else if spawns_engineer {
                "hq"
            } else if path.contains("/base_building/") || stem.contains("forward_hq") {
                "base_building"
            } else {
                continue;
            };
            let Some(info) = entity_info(ctx, &path, faction, role) else {
                continue;
            };
            match role {
                "weapon_rack" => record.weapon_racks.push(info),
                "defense" => record.defenses.push(info),
                "hq" => record.hq.push(info),
                _ => record.base_buildings.push(info),
            }
        }
        out.push(record);
    }
    out
}

/// The squad each faction's HQ produces first: it marks the HQ entity.
fn engineer_of(faction: &str) -> &'static str {
    match faction {
        "soviet" => "combat_engineer_squad_mp",
        "german" => "pioneer_squad_mp",
        "aef" => "rear_echelon_squad_mp",
        "west_german" => "assault_pioneer_squad_mp",
        _ => "sapper_squad_mp",
    }
}

fn stamper_info(ctx: &mut Ctx<'_>, path: &str) -> Option<StamperInfo> {
    let doc = ctx.doc(path)?;
    let stamp = at(&doc, "action_apply_ext/actions/apply_stamp_action")
        .cloned()
        .unwrap_or(Value::Null);
    let stamp = table_rows(&stamp)
        .into_iter()
        .next()
        .cloned()
        .unwrap_or(stamp);
    let stamp_file = text(&stamp, "stamp_name");
    let deform = at(&doc, "action_apply_ext/actions/apply_deformation_action")
        .cloned()
        .unwrap_or(Value::Null);
    let vfs_stamp = stamp_vfs_path(&stamp_file);
    let volumes = ctx
        .vfs
        .read(&vfs_stamp)
        .ok()
        .map(|bytes| parse_stamp_volumes(&bytes))
        .unwrap_or_default();
    let bounds = volumes.iter().fold(None, |acc: Option<[f64; 4]>, v| {
        Some(match acc {
            None => [v.x, v.z, v.x, v.z],
            Some([a, b, c, d]) => [a.min(v.x), b.min(v.z), c.max(v.x), d.max(v.z)],
        })
    });
    Some(StamperInfo {
        stem: stem_of(path).to_string(),
        path: path.to_string(),
        stamp_file: vfs_stamp,
        stamp_offset: [
            num(&stamp, "offset_x").unwrap_or(0.0),
            num(&stamp, "offset_y").unwrap_or(0.0),
            num(&stamp, "offset_z").unwrap_or(0.0),
        ],
        stamp_rotation: num(&stamp, "rotation"),
        camera_relative_rotation: boolean(&stamp, "camera_relative_rotation"),
        deform_decal: text(&deform, "deform_decal/deform_decal_file"),
        deform_scale: [num(&deform, "scale_x"), num(&deform, "scale_y")],
        animator: text(&doc, "entity_blueprint_ext/animator"),
        volume_count: volumes.len(),
        volume_bounds: bounds.map(|b| b.map(round5)),
        volumes,
    })
}

fn stamp_vfs_path(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase().replace('\\', "/");
    let trimmed = lower.strip_prefix("data:").unwrap_or(&lower);
    format!("data/{}", trimmed.trim_start_matches('/'))
}

/// Parse the `DATABVOL` chunk of a Relic `.stamp`: one flag byte, then 60-byte oriented
/// boxes (centre xyz, half extents xyz, 3x3 rotation).
fn parse_stamp_volumes(bytes: &[u8]) -> Vec<StampVolume> {
    let Some(at_chunk) = bytes.windows(8).position(|w| w == b"DATABVOL") else {
        return Vec::new();
    };
    let read_u32 = |off: usize| -> Option<u32> {
        bytes
            .get(off..off + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let (Some(size), Some(name_len)) = (read_u32(at_chunk + 12), read_u32(at_chunk + 16)) else {
        return Vec::new();
    };
    let start = at_chunk + 20 + name_len as usize + 8;
    let end = (start + size as usize).min(bytes.len());
    if start + 1 > end {
        return Vec::new();
    }
    let data = &bytes[start + 1..end];
    let f = |chunk: &[u8], i: usize| -> f64 {
        let b = &chunk[i * 4..i * 4 + 4];
        round5(f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]])))
    };
    data.as_chunks::<60>()
        .0
        .iter()
        .map(|c| StampVolume {
            x: f(c, 0),
            y: f(c, 1),
            z: f(c, 2),
            half_x: f(c, 3),
            half_y: f(c, 4),
            half_z: f(c, 5),
            yaw_deg: round5(f(c, 8).atan2(f(c, 6)).to_degrees()),
        })
        .filter(|v| {
            v.x.is_finite() && v.z.is_finite() && v.x.abs() < 10_000.0 && v.z.abs() < 10_000.0
        })
        .collect()
}

fn entity_info(ctx: &mut Ctx<'_>, path: &str, faction: &str, role: &str) -> Option<EntityInfo> {
    let doc = ctx.doc(path)?;
    let animator = text(&doc, "entity_blueprint_ext/animator");
    let model = resolve_model(ctx.vfs, &animator);
    let mut offsets = BTreeMap::new();
    for (key, value) in deep_scalars(&doc) {
        if key.contains("offset")
            && !key.contains("decorator")
            && let Some(n) = value.as_f64()
        {
            offsets.insert(key, round5(n));
        }
    }
    Some(EntityInfo {
        stem: stem_of(path).to_string(),
        path: path.to_string(),
        name: ctx.loc(find_ui_value(&doc, "screen_name")),
        role: role.to_string(),
        hitpoints: num(&doc, "health_ext/hitpoints"),
        armor: num(&doc, "health_ext/armor"),
        can_repair: boolean(&doc, "health_ext/can_repair"),
        wreck_entity: text(&doc, "health_ext/wreck_entity"),
        rebuilt_entity: text(&doc, "health_ext/rebuilt_entity"),
        model,
        animator,
        cost: at(&doc, "cost_ext/time_cost/cost")
            .map(cost_of)
            .unwrap_or_default(),
        build_seconds: num(&doc, "cost_ext/time_cost/time_seconds"),
        upgrades: list_strings(at(&doc, "upgrade_ext/standard_upgrades")),
        spawns: spawn_buttons(ctx, &doc, faction),
        weapons: deep_strings(doc.get("combat_ext").unwrap_or(&Value::Null), &["weapon"]),
        offsets,
    })
}

// ---------------------------------------------------------------------------------------------
// 5. Off-map call-ins
// ---------------------------------------------------------------------------------------------

const OFFMAP_ACTIONS: &[&str] = &[
    "air_strike",
    "paradrop",
    "air_recon",
    "plane",
    "offmap",
    "off_map",
];
const OFFMAP_WORDS: &[&str] = &[
    "smoke_bomb",
    "recon",
    "strafe",
    "airstrike",
    "air_strike",
    "bombing",
    "artillery",
    "barrage",
    "howitzer",
    "rocket",
    "stuka",
    "il_2",
    "il2",
    "p47",
    "typhoon",
    "loiter",
    "sweep",
    "bomb",
    "creeping",
    "katyusha",
    "fire_mission",
    "concentration",
];

fn audit_off_map(ctx: &mut Ctx<'_>) -> Vec<OffMapRecord> {
    let mut out = Vec::new();
    for path in ctx.paths_under("attrib/abilities/") {
        let stem = stem_of(&path).to_string();
        let Some(faction) = faction_of(&path) else {
            continue;
        };
        if is_noise(&path) || !stem.ends_with("_mp") {
            continue;
        }
        let Some(doc) = ctx.doc(&path) else {
            continue;
        };
        let Some(bag) = doc.get("ability_bag") else {
            continue;
        };
        let refs = refs_of(at(bag, "action_list").unwrap_or(&Value::Null));
        let action_kinds: Vec<String> = refs
            .iter()
            .filter(|r| r.starts_with("action\\"))
            .map(|r| {
                r.trim_start_matches("action\\")
                    .trim_end_matches(".lua")
                    .to_string()
            })
            .collect();
        let is_plane = action_kinds
            .iter()
            .any(|k| OFFMAP_ACTIONS.iter().any(|w| k.contains(w)));
        let caster = text(bag, "squad_caster");
        let player_cast = caster == "player" || path.contains("commander_ability");
        let artillery_word = OFFMAP_WORDS.iter().any(|w| stem.contains(w));
        let artillery_action = action_kinds
            .iter()
            .any(|k| k.contains("artillery") || k.contains("barrage") || k.contains("projectile"));
        if !(is_plane
            || (player_cast && artillery_word && (artillery_action || !action_kinds.is_empty())))
        {
            continue;
        }
        let actions = at(bag, "action_list").cloned().unwrap_or(Value::Null);
        let mut numbers = BTreeMap::new();
        for (key, value) in deep_scalars(&actions) {
            let leaf = key.rsplit('/').next().unwrap_or(&key);
            if leaf == "id" {
                continue;
            }
            if NUMBER_HINTS.iter().any(|h| leaf.contains(h))
                && let Some(n) = value.as_f64()
            {
                numbers.insert(key, round5(n));
            }
        }
        let mut aircraft = Vec::new();
        for squad in deep_strings(
            &actions,
            &["aircraft_squad_name", "squad_blueprint", "plane_squad"],
        ) {
            aircraft.push(aircraft_info(ctx, &squad, faction));
        }
        let mut weapons = Vec::new();
        for weapon in deep_strings(&actions, &["weapon", "weapon_name", "artillery_weapon"]) {
            if let Some(w) = ctx.weapon(&weapon, Some(faction)) {
                weapons.push(w);
            }
        }
        for a in &aircraft {
            for weapon in &a.weapons {
                if let Some(w) = ctx.weapon(weapon, Some(faction))
                    && !weapons.iter().any(|have| have.stem == w.stem)
                {
                    weapons.push(w);
                }
            }
        }
        let requirement_refs = refs_of(at(bag, "requirements").unwrap_or(&Value::Null));
        let vision_refs: Vec<String> = requirement_refs
            .iter()
            .chain(refs_of(bag.get("target_special_validation").unwrap_or(&Value::Null)).iter())
            .filter(|r| {
                r.contains("sight") || r.contains("visib") || r.contains("los") || r.contains("fow")
            })
            .cloned()
            .collect();
        let can_target_in_fow = boolean(bag, "can_target_in_fow");
        let direction = text(bag, "ui_direction_requirement");
        out.push(OffMapRecord {
            name: ctx.loc(at(bag, "ui_info/screen_name")),
            icon: text(bag, "ui_info/icon_name"),
            cost: at(bag, "cost").map(cost_of).unwrap_or_default(),
            recharge_seconds: num(bag, "recharge_time"),
            range: num(bag, "range"),
            requires_fow_vision: can_target_in_fow == Some(false) || !vision_refs.is_empty(),
            can_target_in_fow,
            vision_requirement_refs: vision_refs,
            directional: !direction.is_empty() && direction != "nondirectional",
            ui_direction_requirement: direction,
            ui_position: ui_pos(bag.get("ui_position")),
            reticule_radius: num(bag, "ui_reticule_radius_max"),
            action_kinds,
            required_upgrades: requirement_names(
                at(bag, "requirements").unwrap_or(&Value::Null),
                "required_player_upgrade",
                true,
            ),
            aircraft,
            numbers,
            weapons,
            faction: faction.to_string(),
            stem,
            path,
        });
    }
    out.sort_by(|a, b| {
        faction_ord(&a.faction)
            .cmp(&faction_ord(&b.faction))
            .then(a.stem.cmp(&b.stem))
    });
    out
}

fn aircraft_info(ctx: &mut Ctx<'_>, squad: &str, faction: &str) -> AircraftInfo {
    let mut info = AircraftInfo {
        squad: squad.to_string(),
        sbps_path: String::new(),
        ebps: Vec::new(),
        sight: BTreeMap::new(),
        weapons: Vec::new(),
    };
    let Some((path, doc)) = ctx.doc_for("sbps", squad, Some(faction)) else {
        return info;
    };
    info.sbps_path = path;
    for (ebp, _) in loadout(&doc) {
        if let Some((epath, edoc)) = ctx.doc_for("ebps", &ebp, Some(faction)) {
            info.ebps.push(epath);
            for (key, value) in deep_scalars(edoc.get("sight_ext").unwrap_or(&Value::Null)) {
                if let Some(n) = value.as_f64() {
                    info.sight.insert(key, round5(n));
                }
            }
            for weapon in deep_strings(edoc.get("combat_ext").unwrap_or(&Value::Null), &["weapon"])
            {
                push_unique(&mut info.weapons, &weapon);
            }
        }
    }
    info
}

// ---------------------------------------------------------------------------------------------
// 6. Economy: caches, CP table, medics, repair
// ---------------------------------------------------------------------------------------------

fn audit_economy(ctx: &mut Ctx<'_>, squads: &[(String, String, String)]) -> EconomySection {
    let builders = construction_index(ctx, squads);
    let mut caches = Vec::new();
    for faction in FACTIONS {
        for path in ctx.paths_under(&format!("attrib/ebps/races/{faction}/buildings/")) {
            let stem = stem_of(&path).to_string();
            if is_noise(&path) || !stem.ends_with("_mp") {
                continue;
            }
            let fuel = stem.contains("fuel_post") || stem.starts_with("observation_post_fuel");
            let mun =
                stem.contains("munition_post") || stem.starts_with("observation_post_munition");
            if !fuel && !mun {
                continue;
            }
            let Some(doc) = ctx.doc(&path) else {
                continue;
            };
            let mut construction_rules = BTreeMap::new();
            if let Some(Value::Object(ext)) = doc.get("construction_ext") {
                for (key, value) in ext {
                    if key.starts_with("must_")
                        && let Some(b) = value.as_bool()
                    {
                        construction_rules.insert(key.clone(), b);
                    }
                }
            }
            caches.push(CacheRecord {
                faction: faction.to_string(),
                kind: if fuel {
                    "fuel".into()
                } else {
                    "munition".into()
                },
                name: ctx.loc(find_ui_value(&doc, "screen_name")),
                cost: at(&doc, "cost_ext/time_cost/cost")
                    .map(cost_of)
                    .unwrap_or_default(),
                build_seconds: num(&doc, "cost_ext/time_cost/time_seconds"),
                hitpoints: num(&doc, "health_ext/hitpoints"),
                armor: num(&doc, "health_ext/armor"),
                can_repair: boolean(&doc, "health_ext/can_repair"),
                income_modifiers: modifiers_of(
                    at(&doc, "construction_ext/on_construction_actions").unwrap_or(&Value::Null),
                )
                .into_iter()
                .chain(modifiers_of(
                    doc.get("action_apply_ext").unwrap_or(&Value::Null),
                ))
                .filter(|m| m.name.contains("resource") || m.name.contains("income"))
                .collect(),
                construction_rules,
                builders: builders.get(&stem).cloned().unwrap_or_default(),
                stem,
                path,
            });
        }
    }
    let mut cache_builders_by_faction: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for cache in &caches {
        for builder in &cache.builders {
            let faction = faction_of(&builder.path).unwrap_or("").to_string();
            push_unique(
                cache_builders_by_faction.entry(faction).or_default(),
                &builder.stem,
            );
        }
    }
    let factions_without_caches = FACTIONS
        .iter()
        .filter(|f| cache_builders_by_faction.get(**f).is_none_or(Vec::is_empty))
        .map(|f| f.to_string())
        .collect();

    let tuning = ctx.doc("attrib/tuning/tuning.rgd");
    let cp_table = cp_table(ctx, tuning.as_deref());
    let mut repair_tuning = BTreeMap::new();
    if let Some(t) = tuning.as_deref() {
        for (key, value) in deep_scalars(t.get("building_info").unwrap_or(&Value::Null)) {
            if (key.contains("repair") || key.contains("build_decrease"))
                && let Some(n) = value.as_f64()
            {
                repair_tuning.insert(format!("building_info/{key}"), round5(n));
            }
        }
    }

    let mut medic_stems: BTreeSet<String> = BTreeSet::new();
    if let Some(t) = tuning.as_deref() {
        for stem in list_strings(at(t, "ai_info/medics")) {
            medic_stems.insert(stem);
        }
    }
    let mut medics = Vec::new();
    let mut repair = Vec::new();
    for prefix in ["attrib/abilities/", "attrib/upgrade/"] {
        for path in ctx.paths_under(prefix) {
            let stem = stem_of(&path).to_string();
            if is_noise(&path) || faction_of(&path).is_none() {
                continue;
            }
            let medical = medic_stems.contains(&stem)
                || (stem.ends_with("_mp")
                    && (stem.contains("medic")
                        || stem.contains("heal")
                        || stem.contains("aid_station")));
            let repairing = stem.ends_with("_mp") && stem.contains("repair");
            if !(medical || repairing) {
                continue;
            }
            let kind = if prefix.contains("upgrade") {
                "upgrade"
            } else {
                "ability"
            };
            if let Some(record) = ctx.generic(&path, kind) {
                if medical {
                    medics.push(record);
                } else {
                    repair.push(record);
                }
            }
        }
    }
    let mut engineer_construction_rate = BTreeMap::new();
    for (_, stem, path) in squads {
        if let Some(doc) = ctx.doc(path)
            && let Some(rate) = num(&doc, "squad_engineer_ext/construction_rate_multiplier")
        {
            engineer_construction_rate.insert(stem.clone(), rate);
        }
    }
    EconomySection {
        caches,
        cache_builders_by_faction,
        factions_without_caches,
        cp_table,
        medics,
        repair_tuning,
        repair,
        engineer_construction_rate,
    }
}

fn cp_table(ctx: &Ctx<'_>, tuning: Option<&Value>) -> CpTable {
    let mut xp = Vec::new();
    let mut resolved_keys = Vec::new();
    if let Some(Value::Object(table)) =
        tuning.and_then(|t| at(t, "command_point_system/command_point_cost_table"))
    {
        for (key, value) in table {
            if let Some(n) = value.as_f64() {
                xp.push(round5(n));
                if !key.starts_with("0x") {
                    resolved_keys.push(key.clone());
                }
            }
        }
    }
    let mut running = 0.0;
    let cumulative = xp
        .iter()
        .map(|v| {
            running += v;
            round5(running)
        })
        .collect();
    let reward = tuning.and_then(|t| t.get("reward"));
    let _ = ctx;
    CpTable {
        entries: xp.len(),
        cumulative_xp: cumulative,
        xp_per_command_point: xp,
        resolved_keys,
        xp_resource_multiplier: reward.and_then(|r| r.get("resource_multiplier")).map(cost_of).unwrap_or_default(),
        deal_damage_xp_multiplier: reward.and_then(|r| num(r, "deal_damage_xp_multiplier")),
        take_damage_xp_multiplier: reward.and_then(|r| num(r, "take_damage_xp_multiplier")),
        note: "command_point_system/command_point_cost_table keys are unresolved hashes (cp slots); \
            when every slot holds the same XP the order does not matter. XP is earned from resources \
            spent x resource_multiplier and from damage x the damage multipliers."
            .to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// 7. Weapon arcs, ranges, traverse, audio
// ---------------------------------------------------------------------------------------------

const ROCKET_WORDS: &[&str] = &[
    "rocket",
    "katyusha",
    "nebel",
    "calliope",
    "walking_stuka",
    "land_mattress",
    "werfer",
    "bm13",
    "bm_13",
    "pwerfer",
    "stuka_zu_fuss",
];

fn weapon_class(path: &str) -> Option<&'static str> {
    let stem = stem_of(path);
    if ROCKET_WORDS.iter().any(|w| stem.contains(w)) {
        return Some("rocket_artillery");
    }
    if path.contains("/heavy_machine_gun/") {
        return Some("hmg");
    }
    if path.contains("/anti_tank_gun/") {
        return Some("at_gun");
    }
    if path.contains("/mortar/") {
        return Some("mortar");
    }
    if path.contains("/tank_gun/") {
        return Some("tank_gun");
    }
    if path.contains("/heavy_artillery/") || path.contains("/light_artillery/") {
        return Some("artillery");
    }
    None
}

fn audit_weapons(ctx: &mut Ctx<'_>) -> Vec<WeaponClassRecord> {
    let mut out = Vec::new();
    for path in ctx.paths_under("attrib/weapon/") {
        let stem = stem_of(&path).to_string();
        if is_noise(&path) || !stem.ends_with("_mp") {
            continue;
        }
        let Some(class) = weapon_class(&path) else {
            continue;
        };
        let faction = faction_of(&path);
        if let Some(w) = ctx.weapon(&stem, faction)
            && w.path == path
        {
            out.push(WeaponClassRecord {
                class: class.to_string(),
                weapon: w,
            });
        }
    }
    out.sort_by(|a, b| {
        a.class
            .cmp(&b.class)
            .then(faction_ord(&a.weapon.faction).cmp(&faction_ord(&b.weapon.faction)))
            .then(a.weapon.stem.cmp(&b.weapon.stem))
    });
    out
}

// ---------------------------------------------------------------------------------------------
// 8. Jaeger Command Squad vs Panzergrenadiers
// ---------------------------------------------------------------------------------------------

fn audit_jaeger(ctx: &mut Ctx<'_>) -> JaegerSection {
    let command_squad = squad_deep(ctx, "jaeger_officer_squad_mp", "german");
    let panzergrenadier = squad_deep(ctx, "panzer_grenadier_squad_mp", "german");
    let commander_upgrade = ctx.upgrade_button("jaeger_command_squad_mp", Some("german"));
    let commander_ability = ctx
        .resolve("abilities", "jaeger_commander_mp", Some("german"))
        .and_then(|p| ctx.generic(&p, "commander_ability"));
    let mut differences = Vec::new();
    if let (Some(j), Some(p)) = (&command_squad, &panzergrenadier) {
        let pairs: [(&str, String, String); 9] = [
            ("sbps", j.sbps.clone(), p.sbps.clone()),
            ("animator", j.animator.clone(), p.animator.clone()),
            ("model_rgm", j.model_rgm.clone(), p.model_rgm.clone()),
            ("icon", j.icon.name.clone(), p.icon.name.clone()),
            (
                "portrait_summer",
                j.portrait_summer.name.clone(),
                p.portrait_summer.name.clone(),
            ),
            ("symbol", j.symbol.name.clone(), p.symbol.name.clone()),
            (
                "models",
                format!("{:?}", j.models),
                format!("{:?}", p.models),
            ),
            (
                "hardpoint_weapons",
                j.hardpoint_weapons.join(","),
                p.hardpoint_weapons.join(","),
            ),
            (
                "abilities",
                j.abilities
                    .iter()
                    .map(|a| a.stem.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
                p.abilities
                    .iter()
                    .map(|a| a.stem.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
            ),
        ];
        for (field, a, b) in pairs {
            if a != b {
                differences.push(format!("{field}: jaeger `{a}` vs panzergrenadier `{b}`"));
            }
        }
        let j_items: Vec<&str> = j.slot_items.iter().map(|s| s.stem.as_str()).collect();
        let p_items: Vec<&str> = p.slot_items.iter().map(|s| s.stem.as_str()).collect();
        if j_items != p_items {
            differences.push(format!(
                "slot_items: jaeger {j_items:?} vs panzergrenadier {p_items:?}"
            ));
        }
    }
    JaegerSection {
        command_squad,
        panzergrenadier,
        commander_upgrade,
        commander_ability,
        differences,
    }
}

fn squad_deep(ctx: &mut Ctx<'_>, stem: &str, faction: &str) -> Option<SquadDeep> {
    let (sbps_path, doc) = ctx.doc_for("sbps", stem, Some(faction))?;
    let ui = doc.get("squad_ui_ext").cloned().unwrap_or(Value::Null);
    let ui_info = find_ui_table(&ui).cloned().unwrap_or(Value::Null);
    let models = loadout(&doc);
    let mut ebps_paths = Vec::new();
    let mut animator = String::new();
    let mut hp = None;
    let mut cost = Cost::default();
    let mut build = None;
    let mut hardpoint_weapons = Vec::new();
    for (ebp, _) in &models {
        if let Some((epath, edoc)) = ctx.doc_for("ebps", ebp, Some(faction)) {
            ebps_paths.push(epath);
            if animator.is_empty() {
                animator = text(&edoc, "entity_blueprint_ext/animator");
                hp = num(&edoc, "health_ext/hitpoints");
                cost = at(&edoc, "cost_ext/time_cost/cost")
                    .map(cost_of)
                    .unwrap_or_default();
                build = num(&edoc, "cost_ext/time_cost/time_seconds");
            }
            for weapon in deep_strings(edoc.get("combat_ext").unwrap_or(&Value::Null), &["weapon"])
            {
                push_unique(&mut hardpoint_weapons, &weapon);
            }
        }
    }
    let model = resolve_model(ctx.vfs, &animator);
    let apply = doc
        .get("squad_action_apply_ext")
        .cloned()
        .unwrap_or(Value::Null);
    let mut slot_items = Vec::new();
    for item in deep_strings(&apply, &["slot_item"]) {
        if let Some(info) = ctx.slot_item(&item, Some(faction)) {
            slot_items.push(info);
        }
    }
    let granted_upgrades = deep_strings(&apply, &["upgrade"]);
    let mut upgrades = Vec::new();
    for upgrade in list_strings(at(&doc, "squad_upgrade_ext/upgrades")) {
        if let Some(button) = ctx.upgrade_button(&upgrade, Some(faction)) {
            upgrades.push(button);
        }
    }
    let mut abilities = Vec::new();
    for ability in list_strings(at(&doc, "squad_ability_ext/abilities")) {
        if let Some(button) = ctx.ability_button(&ability, Some(faction)) {
            abilities.push(button);
        }
    }
    sort_buttons(&mut upgrades);
    sort_buttons(&mut abilities);
    Some(SquadDeep {
        sbps: stem.to_string(),
        name: ctx.loc(ui_info.get("screen_name")),
        pbgid: doc.get("pbgid").and_then(Value::as_i64),
        models,
        ebps_paths,
        model_rgm_in_vfs: model.rgm_in_vfs,
        model_rgm: model.rgm.clone(),
        model,
        animator,
        hitpoints_per_model: hp,
        cost_per_model: cost,
        build_seconds_per_model: build,
        hardpoint_weapons,
        slot_items,
        granted_upgrades,
        upgrades,
        abilities,
        icon: ctx.icon_check(&text(&ui_info, "icon_name")),
        portrait_summer: ctx.icon_check(&text(&ui_info, "portrait_name_summer")),
        portrait_winter: ctx.icon_check(&text(&ui_info, "portrait_name_winter")),
        symbol: ctx.icon_check(&text(&ui_info, "symbol_icon_name")),
        selection_group: text(&ui_info, "selection_group"),
        upgrade_slots: num(&doc, "squad_upgrade_ext/number_of_slots"),
        sbps_path,
    })
}

// ---------------------------------------------------------------------------------------------
// Cross-section indexes
// ---------------------------------------------------------------------------------------------

/// ability stem -> MP squads that list it.
fn squad_ability_index(
    ctx: &mut Ctx<'_>,
    squads: &[(String, String, String)],
) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for (_, stem, path) in squads {
        if let Some(doc) = ctx.doc(path) {
            for ability in list_strings(at(&doc, "squad_ability_ext/abilities")) {
                let entry = out.entry(ability).or_default();
                push_unique(entry, stem);
            }
        }
    }
    out
}

/// construction ebp stem -> engineer squads that can build it (with their `ui_position`).
fn construction_index(
    ctx: &mut Ctx<'_>,
    squads: &[(String, String, String)],
) -> HashMap<String, Vec<CardButton>> {
    let mut out: HashMap<String, Vec<CardButton>> = HashMap::new();
    for (_, stem, path) in squads {
        let Some(doc) = ctx.doc(path) else {
            continue;
        };
        let Some(groups) = at(&doc, "squad_engineer_ext/construction_groups") else {
            continue;
        };
        for group in table_rows(groups) {
            let menu = text(group, "construction_menu");
            for item in table_rows(at(group, "construction_items").unwrap_or(&Value::Null)) {
                let ebp = text(item, "ebp");
                if ebp.is_empty() {
                    continue;
                }
                let entry = out.entry(ebp).or_default();
                if entry.iter().any(|b| b.stem == *stem) {
                    continue;
                }
                entry.push(CardButton {
                    stem: stem.clone(),
                    path: path.clone(),
                    kind: "builder".to_string(),
                    name: String::new(),
                    hotkey: String::new(),
                    icon: String::new(),
                    ui_group: menu.clone(),
                    ui_position: ui_pos(item.get("ui_position")),
                    cost: None,
                    time_seconds: None,
                });
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// JSON helpers
// ---------------------------------------------------------------------------------------------

fn at<'v>(value: &'v Value, path: &str) -> Option<&'v Value> {
    let mut cur = value;
    for part in path.split('/') {
        if part.is_empty() {
            continue;
        }
        cur = match cur {
            Value::Object(map) => map.get(part)?,
            Value::Array(items) => items.iter().find_map(|item| item.get(part))?,
            _ => return None,
        };
    }
    Some(cur)
}

fn num(value: &Value, path: &str) -> Option<f64> {
    at(value, path).and_then(Value::as_f64).map(round5)
}

fn boolean(value: &Value, path: &str) -> Option<bool> {
    at(value, path).and_then(Value::as_bool)
}

fn text(value: &Value, path: &str) -> String {
    at(value, path)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn ui_pos(value: Option<&Value>) -> Option<UiPos> {
    let raw = value?.as_f64()? as i64;
    Some(UiPos {
        raw,
        row: raw / 10,
        column: raw % 10,
    })
}

fn cost_of(value: &Value) -> Cost {
    Cost {
        manpower: num(value, "manpower").unwrap_or(0.0),
        munition: num(value, "munition").unwrap_or(0.0),
        fuel: num(value, "fuel").unwrap_or(0.0),
        popcap: num(value, "popcap").unwrap_or(0.0),
        command: num(value, "command").unwrap_or(0.0),
    }
}

fn add_cost(into: &mut Cost, add: &Cost, times: f64) {
    into.manpower = round5(into.manpower + add.manpower * times);
    into.munition = round5(into.munition + add.munition * times);
    into.fuel = round5(into.fuel + add.fuel * times);
    into.popcap = round5(into.popcap + add.popcap * times);
    into.command = round5(into.command + add.command * times);
}

fn cover_mult(row: &Value) -> Option<CoverMult> {
    Some(CoverMult {
        accuracy: num(row, "accuracy_multiplier")?,
        damage: num(row, "damage_multiplier")?,
        penetration: num(row, "penetration_multiplier")?,
        suppression: num(row, "suppression_multiplier")?,
    })
}

/// Rows of an RGD list/table: object values (hashed keys) or array items, flattened once.
fn table_rows(value: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    flatten_rows(value, &mut out);
    out
}

fn flatten_rows<'v>(value: &'v Value, out: &mut Vec<&'v Value>) {
    match value {
        Value::Array(items) => {
            for item in items {
                if item.is_array() {
                    flatten_rows(item, out);
                } else {
                    out.push(item);
                }
            }
        }
        Value::Object(map) => {
            let is_row = map.keys().any(|k| !k.starts_with("0x") && k != "$REF");
            if is_row
                && map.values().all(|v| !v.is_object() || map.len() > 1)
                && !map.keys().all(|k| k.starts_with("0x"))
            {
                // A table with named fields is a single row.
                if map.values().any(|v| !v.is_object() && !v.is_array()) {
                    out.push(value);
                    return;
                }
            }
            for child in map.values() {
                match child {
                    Value::Array(_) => flatten_rows(child, out),
                    Value::Object(_) => out.push(child),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// Every string under `value` (string, array, or table of strings).
fn list_strings(value: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(s) => {
                let s = ref_stem(s);
                if !s.is_empty() {
                    push_unique(out, &s);
                }
            }
            Value::Array(items) => items.iter().for_each(|i| walk(i, out)),
            Value::Object(map) => {
                for (key, child) in map {
                    if key != "$REF" {
                        walk(child, out);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(value) = value {
        walk(value, &mut out);
    }
    out
}

/// String values (as stems) under any of `keys`, anywhere below `value`.
fn deep_strings(value: &Value, keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(value: &Value, keys: &[&str], out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    if keys.contains(&key.as_str()) {
                        match child {
                            Value::String(s) => {
                                let s = ref_stem(s);
                                if !s.is_empty() {
                                    push_unique(out, &s);
                                }
                            }
                            Value::Array(items) => {
                                for item in items {
                                    if let Some(s) = item.as_str() {
                                        push_unique(out, &ref_stem(s));
                                    } else {
                                        walk(item, keys, out);
                                    }
                                }
                            }
                            other => walk(other, keys, out),
                        }
                    } else {
                        walk(child, keys, out);
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|i| walk(i, keys, out)),
            _ => {}
        }
    }
    walk(value, keys, &mut out);
    out.retain(|s| !s.is_empty());
    out
}

/// `(slash/path, scalar)` for every scalar below `value`. Array items get `[i]`.
fn deep_scalars(value: &Value) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    fn walk(value: &Value, prefix: &str, out: &mut Vec<(String, Value)>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    if key == "$REF" {
                        continue;
                    }
                    let next = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}/{key}")
                    };
                    walk(child, &next, out);
                }
            }
            Value::Array(items) => {
                for (i, child) in items.iter().enumerate() {
                    walk(child, &format!("{prefix}[{i}]"), out);
                }
            }
            scalar => out.push((prefix.to_string(), scalar.clone())),
        }
    }
    walk(value, "", &mut out);
    out
}

fn deep_number(value: &Value, key: &str) -> Option<f64> {
    deep_scalars(value)
        .into_iter()
        .find(|(path, _)| path.rsplit('/').next() == Some(key))
        .and_then(|(_, v)| v.as_f64())
        .map(round5)
}

fn refs_of(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                if let Some(r) = map.get("$REF").and_then(Value::as_str) {
                    push_unique(out, r);
                }
                map.values().for_each(|c| walk(c, out));
            }
            Value::Array(items) => items.iter().for_each(|c| walk(c, out)),
            _ => {}
        }
    }
    walk(value, &mut out);
    out
}

/// Names a requirement of `kind` (`required_player_upgrade`, `required_structure`, ...) points at,
/// keeping those whose effective presence equals `want_present`. `is_present = false` and
/// nesting under `required_not` each flip the polarity.
fn requirement_names(value: &Value, kind: &str, want_present: bool) -> Vec<String> {
    fn walk(value: &Value, kind: &str, want: bool, negated: bool, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                let reference = map.get("$REF").and_then(Value::as_str).unwrap_or("");
                if reference.contains(kind) {
                    let present = map
                        .get("is_present")
                        .and_then(Value::as_bool)
                        .unwrap_or(true)
                        ^ negated;
                    if present == want {
                        for (key, child) in map {
                            let named = key.contains("name")
                                || key == "upgrade"
                                || key == "slot_item"
                                || key.contains("blueprint");
                            if named
                                && !key.starts_with("ui")
                                && let Some(text) = child.as_str()
                            {
                                push_unique(out, &ref_stem(text));
                            }
                        }
                    }
                }
                let flipped = negated ^ reference.contains("required_not");
                for child in map.values() {
                    walk(child, kind, want, flipped, out);
                }
            }
            Value::Array(items) => items.iter().for_each(|c| walk(c, kind, want, negated, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(value, kind, want_present, false, &mut out);
    out
}

fn modifiers_of(value: &Value) -> Vec<ModifierRec> {
    let mut out = Vec::new();
    fn walk(value: &Value, name_hint: &str, out: &mut Vec<ModifierRec>) {
        match value {
            Value::Object(map) => {
                let is_modifier = map
                    .get("$REF")
                    .and_then(Value::as_str)
                    .is_some_and(|r| r.starts_with("modifiers\\"));
                if is_modifier {
                    let name = map
                        .get("$REF")
                        .and_then(Value::as_str)
                        .map(|r| {
                            r.trim_start_matches("modifiers\\")
                                .trim_end_matches(".lua")
                                .to_string()
                        })
                        .unwrap_or_else(|| name_hint.to_string());
                    out.push(ModifierRec {
                        name,
                        usage_type: text(value, "usage_type"),
                        value: num(value, "value").unwrap_or(0.0),
                        target: text(value, "target_type_name"),
                        application_type: text(value, "application_type"),
                    });
                    return;
                }
                for (key, child) in map {
                    walk(child, key, out);
                }
            }
            Value::Array(items) => items.iter().for_each(|c| walk(c, name_hint, out)),
            _ => {}
        }
    }
    walk(value, "", &mut out);
    out
}

/// First table holding UI fields (`screen_name`, `icon_name`) anywhere in `value`.
fn find_ui_table(value: &Value) -> Option<&Value> {
    match value {
        Value::Object(map) => {
            if map.contains_key("screen_name") || map.contains_key("icon_name") {
                return Some(value);
            }
            map.values().find_map(find_ui_table)
        }
        Value::Array(items) => items.iter().find_map(find_ui_table),
        _ => None,
    }
}

fn find_ui_value<'v>(value: &'v Value, key: &str) -> Option<&'v Value> {
    match value {
        Value::Object(map) => {
            if let Some(ui) = map.get("ui_ext").and_then(find_ui_table)
                && let Some(v) = ui.get(key)
            {
                return Some(v);
            }
            if let Some(v) = map.get(key)
                && (map.contains_key("screen_name") || map.contains_key("icon_name"))
            {
                return Some(v);
            }
            map.values().find_map(|child| find_ui_value(child, key))
        }
        Value::Array(items) => items.iter().find_map(|child| find_ui_value(child, key)),
        _ => None,
    }
}

/// `squad_loadout_ext/unit_list` as `(ebps stem, count)`.
fn loadout(doc: &Value) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    for row in table_rows(at(doc, "squad_loadout_ext/unit_list").unwrap_or(&Value::Null)) {
        let ebp = ref_stem(&text(row, "type"));
        if !ebp.is_empty() {
            out.push((ebp, num(row, "num").unwrap_or(1.0)));
        }
    }
    out
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ModelRef {
    pub animator: String,
    /// `data/art/<animator>.abp` when the animator is an animation blueprint.
    pub abp: String,
    /// Main mesh `.rgm` (direct `<animator>.rgm`, or the `.abp` "Main Mesh" entry).
    pub rgm: String,
    pub rgm_in_vfs: bool,
    /// Weapon and prop models the `.abp` attaches.
    pub attachments: Vec<String>,
    /// Skin textures under `<model dir>/skins/<animator name>*`.
    pub skin_textures: Vec<String>,
}

fn resolve_model(vfs: &Vfs, animator: &str) -> ModelRef {
    let mut out = ModelRef {
        animator: animator.to_string(),
        ..ModelRef::default()
    };
    if animator.is_empty() {
        return out;
    }
    let base = format!(
        "data/art/{}",
        animator.to_ascii_lowercase().replace('\\', "/")
    );
    let dir = base
        .rsplit_once('/')
        .map(|(d, _)| d.to_string())
        .unwrap_or_default();
    let name = base.rsplit('/').next().unwrap_or("").to_string();
    let direct = format!("{base}.rgm");
    if vfs.get(&direct).is_some() {
        out.rgm = direct;
        out.rgm_in_vfs = true;
        return out;
    }
    let abp = format!("{base}.abp");
    if let Ok(bytes) = vfs.read(&abp) {
        out.abp = abp;
        let text = String::from_utf8_lossy(&bytes);
        let mut in_main = false;
        let mut mains = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with("--") {
                in_main = line.to_ascii_lowercase().contains("main mesh");
                continue;
            }
            let Some(quoted) = line.split('"').nth(1) else {
                continue;
            };
            let rel = quoted.replace("\\\\", "/").replace('\\', "/");
            let resolved = normalize_art(&dir, &rel);
            if in_main {
                mains.push(resolved);
            } else if !rel.to_ascii_lowercase().contains("motiontree") {
                out.attachments.push(resolved);
            }
        }
        for mesh in mains {
            for candidate in [
                format!("{mesh}.rgm"),
                format!("{mesh}/{}.rgm", mesh.rsplit('/').next().unwrap_or("")),
            ] {
                if vfs.get(&candidate).is_some() {
                    out.rgm = candidate;
                    out.rgm_in_vfs = true;
                    break;
                }
            }
            if out.rgm_in_vfs {
                break;
            }
            out.rgm = format!("{mesh}.rgm");
        }
    } else {
        out.rgm = direct;
    }
    let skins = format!("{dir}/skins/");
    out.skin_textures = vfs
        .iter()
        .map(|e| e.vfs_path.as_str())
        .filter(|p| p.starts_with(&skins) && p.contains(&format!("/{name}")) && p.ends_with(".rgt"))
        .map(str::to_string)
        .collect();
    out
}

fn normalize_art(dir: &str, rel: &str) -> String {
    let mut parts: Vec<String> = dir
        .split('/')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    for piece in rel.to_ascii_lowercase().split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other.to_string()),
        }
    }
    parts.join("/")
}

// ---------------------------------------------------------------------------------------------
// Path helpers
// ---------------------------------------------------------------------------------------------

fn stem_of(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file)
}

fn ref_stem(raw: &str) -> String {
    let raw = raw.trim().replace('\\', "/");
    if raw.is_empty() || raw.ends_with(".lua") {
        return String::new();
    }
    let file = raw.rsplit('/').next().unwrap_or(&raw);
    file.strip_suffix(".rgd").unwrap_or(file).to_string()
}

fn faction_of(path: &str) -> Option<&'static str> {
    if path.contains("/west_german/") {
        Some("west_german")
    } else if path.contains("/german/") || path.contains("/axis/") {
        Some("german")
    } else if path.contains("/soviet/") {
        Some("soviet")
    } else if path.contains("/aef/") {
        Some("aef")
    } else if path.contains("/british/") {
        Some("british")
    } else {
        None
    }
}

fn faction_ord(code: &str) -> usize {
    FACTIONS
        .iter()
        .position(|f| *f == code)
        .unwrap_or(FACTIONS.len())
}

fn is_noise(path: &str) -> bool {
    const NOISE: &[&str] = &[
        "/campaign/",
        "/sp/",
        "/pm/",
        "/tow/",
        "/metamap/",
        "tutorial",
        "/test",
        "_test",
        "delete_me",
        "/custom_commanders/",
        "/achievement/",
        "/challenges/",
        "_sp.rgd",
        "/dev/",
    ];
    NOISE.iter().any(|n| path.contains(n))
}

fn name_tokens(name: &str) -> BTreeSet<String> {
    name.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(str::to_string)
        .collect()
}

fn push_unique(out: &mut Vec<String>, value: &str) {
    if !value.is_empty() && !out.iter().any(|have| have == value) {
        out.push(value.to_string());
    }
}

fn round5(value: f64) -> f64 {
    if !value.is_finite() {
        return value;
    }
    let rounded = (value * 100_000.0).round() / 100_000.0;
    if rounded == 0.0 { 0.0 } else { rounded }
}

// ---------------------------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------------------------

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
        bail!("deep-audit output path is empty");
    }
    if output_is_inside_repo(path) {
        bail!(
            "refusing to write the deep audit inside the git repo ({})",
            normalize_path(path).display()
        );
    }
    Ok(())
}

fn fmt_pos(pos: Option<UiPos>) -> String {
    match pos {
        Some(p) => format!("{} (row {}, col {})", p.raw, p.row, p.column),
        None => "-".to_string(),
    }
}

fn fmt_opt(v: Option<f64>) -> String {
    v.map(|n| format!("{n}")).unwrap_or_else(|| "-".to_string())
}

pub fn print_summary(summary: &ExportSummary) {
    let a = &summary.audit;
    println!(
        "Deep audit -> {} ({} bytes, {} ms, {} RGD files, gfx parsed: {})",
        summary.out_path.display(),
        summary.bytes,
        summary.elapsed_ms,
        a.rgd_files_indexed,
        a.gfx_parsed
    );
    if !a.unresolved_key_hashes_named.is_empty() {
        println!("Named unresolved keys: {:?}", a.unresolved_key_hashes_named);
    }

    let e = &a.ui_positions.escalate_vs_mg42;
    println!("\n[3] Wehrmacht Escalate vs Grenadier MG42");
    for (label, button) in [
        ("Escalate", &e.escalate_battle_phase),
        ("MG42 LMG", &e.grenadier_mg42_lmg),
    ] {
        if let Some(b) = button {
            println!(
                "  {label:<9} {:<24} panel {:<18} ui_position {} hotkey {} cost {}mp/{}mu/{}f {}s",
                b.stem,
                b.ui_group,
                fmt_pos(b.ui_position),
                b.hotkey,
                b.cost.as_ref().map(|c| c.manpower).unwrap_or(0.0),
                b.cost.as_ref().map(|c| c.munition).unwrap_or(0.0),
                b.cost.as_ref().map(|c| c.fuel).unwrap_or(0.0),
                fmt_opt(b.time_seconds)
            );
        }
    }
    println!(
        "  HQ card: {}",
        e.hq_buttons
            .iter()
            .map(|b| format!("{}@{}", b.stem, fmt_pos(b.ui_position)))
            .collect::<Vec<_>>()
            .join(", ")
    );

    println!(
        "\n[1] Explosives: {} abilities, {} mines",
        a.explosives.abilities.len(),
        a.explosives.mines.len()
    );
    for g in a.explosives.abilities.iter().filter(|g| {
        [
            "conscript_molotov_cocktail_mp",
            "grenadier_model_24_grenade_mp",
            "mk2_fragmentation_grenade_mp",
            "tommy_mills_bomb_mp",
            "panzer_grenadier_bundled_grenade_mp",
            "anti_tank_grenade_mp",
            "rgd_1_smoke_grenade_mp",
        ]
        .contains(&g.stem.as_str())
    }) {
        let w = g.weapons.first();
        println!(
            "  {:<8} {:<38} {}mu range {} recharge {} delays {:?} dmg {} AoE r {} fuse {} filter {}",
            g.faction,
            g.stem,
            g.cost.munition,
            fmt_opt(g.range),
            fmt_opt(g.recharge_seconds),
            g.cast_delays,
            fmt_opt(w.and_then(|w| w.damage_max)),
            fmt_opt(
                w.and_then(|w| w.area_effect.as_ref())
                    .and_then(|ae| ae.radius)
            ),
            fmt_opt(w.and_then(|w| w.projectile_fuse_seconds)),
            g.target_filter
        );
    }
    for m in a
        .explosives
        .mines
        .iter()
        .filter(|m| m.stem == "teller_mine_mp" || m.stem == "mine_field_mp")
    {
        println!(
            "  {:<22} {}mu {}s hp {} trigger '{}' filter {} field x{} weapons {:?}",
            m.stem,
            m.cost.munition,
            fmt_opt(m.build_seconds),
            fmt_opt(m.hitpoints),
            m.trigger_type,
            m.target_filter,
            fmt_opt(m.field_replace_count),
            m.weapons
                .iter()
                .chain(m.child_mines.iter().flat_map(|c| c.weapons.iter()))
                .map(|w| format!("{} dmg {}", w.stem, fmt_opt(w.damage_max)))
                .collect::<Vec<_>>()
        );
    }

    println!(
        "\n[2] Squad upgrades: {} (+{} weapon-rack pickups)",
        a.squad_upgrades.upgrades.len(),
        a.squad_upgrades.weapon_rack_items.len()
    );
    for u in a.squad_upgrades.upgrades.iter().filter(|u| {
        [
            "grenadier_mg42_lmg_mp",
            "panzer_grenadier_panzershreck_atw_item_mp",
            "conscript_ptrs_package",
            "guard_dp-28_lmg_package_mp",
            "paratrooper_m1919a6_lmg_mp",
            "volks_stg44_upgrade",
            "waffen_mg34_lmg_mp",
            "vickers_k_lmg_mp",
            "pioneer_flamethrower_mp",
        ]
        .contains(&u.stem.as_str())
    }) {
        println!(
            "  {:<8} {:<44} {}mp/{}mu/{}f {}s free slots {} pos {} buyers {}",
            u.faction,
            u.stem,
            u.cost.manpower,
            u.cost.munition,
            u.cost.fuel,
            fmt_opt(u.time_seconds),
            fmt_opt(u.required_free_slot_size),
            fmt_pos(u.ui_position),
            u.buyers.join(",")
        );
    }

    for r in &a.squad_upgrades.weapon_rack_items {
        println!(
            "  rack {:<11} {:<44} {}mu needs {:?} items {:?}",
            r.faction,
            r.rack,
            r.item_cost.munition,
            r.required_player_upgrades,
            r.slot_items
                .iter()
                .map(|s| (&s.stem, s.slot_size))
                .collect::<Vec<_>>()
        );
    }

    println!("\n[4] Bases");
    for b in &a.bases {
        let s = b.stamper.as_ref();
        println!(
            "  {:<11} stamper {} -> {} ({} volumes, bounds {:?}); hq {}; base buildings {}; defenses {}; racks {}",
            b.faction,
            s.map(|s| s.stem.as_str()).unwrap_or("-"),
            s.map(|s| s.stamp_file.as_str()).unwrap_or("-"),
            s.map(|s| s.volume_count).unwrap_or(0),
            s.and_then(|s| s.volume_bounds),
            b.hq.iter()
                .map(|e| format!("{} {}hp", e.stem, fmt_opt(e.hitpoints)))
                .collect::<Vec<_>>()
                .join(", "),
            b.base_buildings
                .iter()
                .map(|e| format!("{} {}hp", e.stem, fmt_opt(e.hitpoints)))
                .collect::<Vec<_>>()
                .join(", "),
            b.defenses
                .iter()
                .map(|e| e.stem.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            b.weapon_racks.len()
        );
    }

    println!("\n[5] Off-map call-ins: {}", a.off_map.len());
    for o in a
        .off_map
        .iter()
        .filter(|o| o.stem.contains("smoke") || o.stem.contains("recon"))
        .take(12)
    {
        println!(
            "  {:<8} {:<44} {}mu fow-target {:?} needs-vision {} dir {} actions {:?}",
            o.faction,
            o.stem,
            o.cost.munition,
            o.can_target_in_fow,
            o.requires_fow_vision,
            o.ui_direction_requirement,
            o.action_kinds
        );
    }

    let eco = &a.economy;
    println!(
        "\n[6] Caches: {} blueprints; builders {:?}; no caches: {:?}",
        eco.caches.len(),
        eco.cache_builders_by_faction,
        eco.factions_without_caches
    );
    for c in &eco.caches {
        println!(
            "  {:<11} {:<36} {}mp {}s hp {} income {:?}",
            c.faction,
            c.stem,
            c.cost.manpower,
            fmt_opt(c.build_seconds),
            fmt_opt(c.hitpoints),
            c.income_modifiers
                .iter()
                .map(|m| format!("{} {} {}", m.name, m.usage_type, m.value))
                .collect::<Vec<_>>()
        );
    }
    let mut distinct = eco.cp_table.xp_per_command_point.clone();
    distinct.sort_by(f64::total_cmp);
    distinct.dedup();
    println!(
        "  CP table: {} slots, distinct xp per CP {:?}, cumulative to last {:?}, resource xp multiplier {:?}",
        eco.cp_table.entries,
        distinct,
        eco.cp_table.cumulative_xp.last(),
        eco.cp_table.xp_resource_multiplier
    );
    println!(
        "  repair tuning {:?}; medics {} records; repair {} records",
        eco.repair_tuning,
        eco.medics.len(),
        eco.repair.len()
    );

    println!("\n[7] Weapons: {}", a.weapons.len());
    for r in a.weapons.iter().filter(|r| {
        [
            "hmg_team_mg42_mp",
            "pak40_75mm_at_gun_mp",
            "zis3_76mm_at_gun_mp",
            "m1_57mm_at_gun_mp",
        ]
        .contains(&r.weapon.stem.as_str())
    }) {
        let w = &r.weapon;
        println!(
            "  {:<9} {:<28} arc {}..{} traverse {} range {} burst {} reload {} fow-scatter {} sound {:?}",
            r.class,
            w.stem,
            fmt_opt(w.arc_left),
            fmt_opt(w.arc_right),
            fmt_opt(w.traverse_speed),
            fmt_opt(w.range_max),
            fmt_opt(w.burst_duration_max),
            fmt_opt(w.reload_duration_max),
            fmt_opt(w.fow_angle_multiplier),
            w.sound_refs.first()
        );
    }

    println!("\n[8] Jaeger Command Squad");
    if let Some(j) = &a.jaeger.command_squad {
        println!(
            "  {} ({}) models {:?} rgm {} (in vfs: {}) hp {} icon {} portrait {} symbol {}",
            j.sbps,
            j.name,
            j.models,
            j.model_rgm,
            j.model_rgm_in_vfs,
            fmt_opt(j.hitpoints_per_model),
            j.icon.name,
            j.portrait_summer.name,
            j.symbol.name
        );
        println!(
            "  weapons {:?} slot items {:?}",
            j.hardpoint_weapons,
            j.slot_items.iter().map(|s| &s.stem).collect::<Vec<_>>()
        );
    }
    for d in &a.jaeger.differences {
        println!("  diff {d}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_vfs::discover_coh2_install;
    use std::sync::OnceLock;

    #[test]
    fn refuses_output_inside_the_repo() {
        let inside = repo_root().join("crates/poz2-cli/retail-deep-audit.json");
        assert!(output_is_inside_repo(&inside));
        let err = ensure_output_outside_repo(&inside).unwrap_err();
        assert!(
            err.to_string().contains("git repo"),
            "unexpected error: {err}"
        );
        let dotted = repo_root().join("crates/../retail-deep-audit.json");
        assert!(output_is_inside_repo(&dotted));
        assert!(ensure_output_outside_repo(Path::new("")).is_err());
        assert!(ensure_output_outside_repo(&crate::research_paths::expand(DEFAULT_OUT)).is_ok());
        let sibling = repo_root()
            .parent()
            .expect("repo parent")
            .join(format!(
                "{}-decompile/retail-deep-audit.json",
                repo_root().file_name().expect("repo name").to_string_lossy()
            ));
        assert!(!output_is_inside_repo(&sibling));
    }

    #[test]
    fn ui_position_split_and_stamp_parser() {
        assert_eq!(
            ui_pos(Some(&serde_json::json!(31))),
            Some(UiPos {
                raw: 31,
                row: 3,
                column: 1
            })
        );
        assert_eq!(
            ui_pos(Some(&serde_json::json!(1))),
            Some(UiPos {
                raw: 1,
                row: 0,
                column: 1
            })
        );
        let mut bytes = b"Relic Chunky\r\n\x1a\0".to_vec();
        bytes.extend_from_slice(b"DATABVOL");
        bytes.extend_from_slice(&1002u32.to_le_bytes());
        bytes.extend_from_slice(&61u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&[0xff; 4]);
        bytes.extend_from_slice(&[0; 4]);
        bytes.push(0);
        for f in [
            2.0f32, 0.0, -3.0, 4.0, 0.25, 5.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0,
        ] {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
        let volumes = parse_stamp_volumes(&bytes);
        assert_eq!(volumes.len(), 1);
        assert_eq!(
            (volumes[0].x, volumes[0].z, volumes[0].half_x),
            (2.0, -3.0, 4.0)
        );
        assert!((volumes[0].yaw_deg - 90.0).abs() < 1e-6);
    }

    fn steam() -> Option<&'static ExportSummary> {
        static SUMMARY: OnceLock<Option<ExportSummary>> = OnceLock::new();
        SUMMARY
            .get_or_init(|| {
                let Ok(dir) = discover_coh2_install(None) else {
                    eprintln!("skipping deep audit: Company of Heroes 2 install not found");
                    return None;
                };
                let vfs = Vfs::mount(&dir, "english")
                    .unwrap_or_else(|err| panic!("mount {}: {err}", dir.display()));
                Some(
                    export_deep_audit(&vfs, &dir, "english", &crate::research_paths::expand(DEFAULT_OUT))
                        .unwrap_or_else(|err| panic!("deep audit failed: {err}")),
                )
            })
            .as_ref()
    }

    #[test]
    fn live_deep_audit_writes_report_and_extracts_blind_spots() {
        let Some(summary) = steam() else {
            return;
        };
        let a = &summary.audit;
        assert_eq!(summary.out_path, crate::research_paths::expand(DEFAULT_OUT));
        assert!(crate::research_paths::expand(DEFAULT_OUT).exists() && summary.bytes > 10_000);
        assert!(
            a.archives
                .iter()
                .any(|n| n.eq_ignore_ascii_case("AttribArchive.sga")
                    || n.to_ascii_lowercase().contains("attrib")),
            "archives: {:?}",
            a.archives
        );

        // 1. grenades and mines
        let grenades = &a.explosives.abilities;
        assert!(
            grenades.len() >= 30,
            "only {} explosive abilities",
            grenades.len()
        );
        let mk2 = grenades
            .iter()
            .find(|g| g.stem == "mk2_fragmentation_grenade_mp")
            .expect("Mk2 grenade");
        assert_eq!(mk2.cost.munition, 30.0);
        assert_eq!(mk2.range, Some(20.0));
        let mk2_weapon = mk2.weapons.first().expect("Mk2 weapon");
        assert_eq!(mk2_weapon.damage_max, Some(80.0));
        assert_eq!(
            mk2_weapon.area_effect.as_ref().and_then(|ae| ae.radius),
            Some(4.0)
        );
        assert_eq!(mk2_weapon.projectile_fuse_seconds, Some(1.25));
        assert!(!mk2_weapon.cover.is_empty());
        for stem in [
            "conscript_molotov_cocktail_mp",
            "grenadier_model_24_grenade_mp",
            "tommy_mills_bomb_mp",
            "panzer_grenadier_bundled_grenade_mp",
        ] {
            let g = grenades
                .iter()
                .find(|g| g.stem == stem)
                .unwrap_or_else(|| panic!("missing {stem}"));
            assert!(
                g.range.unwrap_or(0.0) > 0.0 && g.cost.munition > 0.0,
                "{stem}: {g:?}"
            );
            assert!(!g.weapons.is_empty(), "{stem} has no weapon");
        }
        let teller = a
            .explosives
            .mines
            .iter()
            .find(|m| m.stem == "teller_mine_mp")
            .expect("Teller");
        let smine = a
            .explosives
            .mines
            .iter()
            .find(|m| m.stem == "mine_field_mp")
            .expect("S-mine field");
        assert_eq!(teller.target_filter, "vehicle");
        assert_eq!(teller.cost.munition, 50.0);
        assert!(!teller.weapons.is_empty());
        assert_eq!(smine.field_replace_entity, "mine_field_mine_mp");
        assert!(smine.animator.contains("s_mine"));
        assert_ne!(smine.target_filter, "vehicle");
        assert!(smine.child_mines.iter().any(|c| !c.weapons.is_empty()));

        // 2. squad upgrades with real install times
        let ups = &a.squad_upgrades.upgrades;
        let mg42 = ups
            .iter()
            .find(|u| u.stem == "grenadier_mg42_lmg_mp")
            .expect("MG42 upgrade");
        assert_eq!(mg42.cost.munition, 60.0);
        assert_eq!(mg42.time_seconds, Some(30.0));
        assert_eq!(mg42.required_free_slot_size, Some(1.0));
        assert!(mg42.buyers.iter().any(|b| b == "grenadier_squad_mp"));
        assert!(
            mg42.required_player_upgrades
                .iter()
                .any(|u| u == "battle_phase_2_mp")
        );
        assert!(
            ups.iter()
                .filter(|u| u.time_seconds.unwrap_or(0.0) > 0.0)
                .count()
                >= 40
        );
        for faction in FACTIONS {
            assert!(
                ups.iter().any(|u| u.faction == faction),
                "no squad upgrades for {faction}"
            );
        }
        assert!(
            mg42.blocked_by_player_upgrades.is_empty()
                || !mg42
                    .blocked_by_player_upgrades
                    .contains(&"battle_phase_2_mp".to_string())
        );
        let racks = &a.squad_upgrades.weapon_rack_items;
        let bar = racks
            .iter()
            .find(|r| r.rack == "aef_weapon_rack_browning_automatic_rifle_mp")
            .expect("BAR rack");
        assert_eq!(bar.item_cost.munition, 60.0);
        assert!(
            bar.slot_items
                .iter()
                .any(|s| s.stem == "riflemen_m1918_bar_mp")
        );
        assert!(
            racks
                .iter()
                .any(|r| r.faction == "british" && r.rack.contains("bren"))
        );

        // 3. ui_position: Escalate vs MG42
        let e = &a.ui_positions.escalate_vs_mg42;
        let escalate = e.escalate_battle_phase.as_ref().expect("escalate button");
        let lmg = e.grenadier_mg42_lmg.as_ref().expect("mg42 button");
        assert_eq!(escalate.stem, "battle_phase_2_mp");
        assert_eq!(escalate.ui_position.map(|p| p.raw), Some(1));
        assert_eq!(escalate.time_seconds, Some(45.0));
        assert_eq!(lmg.ui_position.map(|p| p.raw), Some(1));
        assert!(e.hq_ebps.ends_with("german_hq_mp.rgd"));
        assert!(
            e.hq_buttons
                .iter()
                .any(|b| b.kind == "spawn" && b.stem == "pioneer_squad_mp")
        );
        for faction in FACTIONS {
            assert!(
                a.ui_positions
                    .buildings
                    .iter()
                    .any(|c| c.faction == faction),
                "{faction} buildings"
            );
            assert!(
                a.ui_positions
                    .engineers
                    .iter()
                    .any(|c| c.faction == faction),
                "{faction} engineers"
            );
        }

        // 4. base stampers
        for faction in FACTIONS {
            let base = a
                .bases
                .iter()
                .find(|b| b.faction == faction)
                .expect("base record");
            let stamper = base
                .stamper
                .as_ref()
                .unwrap_or_else(|| panic!("{faction} stamper"));
            assert!(stamper.volume_count > 0, "{faction} stamp has no volumes");
        }
        let aef = a.bases.iter().find(|b| b.faction == "aef").unwrap();
        assert!(
            aef.hq
                .iter()
                .any(|e| e.stem == "rifle_command_mp" && e.hitpoints == Some(1500.0))
        );
        assert!(
            aef.base_buildings
                .iter()
                .any(|e| e.stem == "armor_command_mp")
        );
        assert!(aef.weapon_racks.len() >= 4);
        let brit = a.bases.iter().find(|b| b.faction == "british").unwrap();
        assert!(
            brit.defenses
                .iter()
                .chain(brit.hq.iter())
                .any(|e| e.stem.contains("hq_field_artillery")
                    || e.stem.contains("starting_position"))
        );

        // 5. off-map
        assert!(a.off_map.len() >= 20, "off-map {}", a.off_map.len());
        let p47 = a
            .off_map
            .iter()
            .find(|o| o.stem == "p47_recon_mp")
            .expect("P-47 recon");
        assert_eq!(p47.cost.munition, 80.0);
        assert!(p47.action_kinds.iter().any(|k| k.contains("air_strike")));
        assert!(!p47.aircraft.is_empty());

        // 6. caches present for four factions, absent for OKW
        for faction in ["soviet", "german", "aef", "british"] {
            assert!(
                a.economy.caches.iter().any(|c| c.faction == faction),
                "{faction} cache blueprint"
            );
            assert!(
                a.economy
                    .cache_builders_by_faction
                    .get(faction)
                    .is_some_and(|b| !b.is_empty()),
                "{faction} cache builders"
            );
        }
        assert!(
            a.economy
                .factions_without_caches
                .iter()
                .any(|f| f == "west_german")
        );
        assert!(!a.economy.caches.iter().any(|c| c.faction == "west_german"));
        assert_eq!(a.economy.cp_table.entries, 32);

        // 7. weapons
        let mg42_hmg = a
            .weapons
            .iter()
            .find(|w| w.weapon.stem == "hmg_team_mg42_mp")
            .expect("MG42 HMG");
        assert_eq!(mg42_hmg.class, "hmg");
        assert_eq!(mg42_hmg.weapon.arc_left, Some(-60.0));
        assert_eq!(mg42_hmg.weapon.arc_right, Some(60.0));
        assert_eq!(mg42_hmg.weapon.traverse_speed, Some(25.0));
        assert_eq!(mg42_hmg.weapon.range_max, Some(45.0));
        for class in ["hmg", "at_gun", "mortar", "tank_gun", "rocket_artillery"] {
            assert!(a.weapons.iter().any(|w| w.class == class), "no {class}");
        }

        // 8. Jaeger Command Squad vs Panzergrenadiers
        let j = a
            .jaeger
            .command_squad
            .as_ref()
            .expect("jaeger command squad");
        let p = a.jaeger.panzergrenadier.as_ref().expect("panzergrenadier");
        assert_eq!(j.sbps, "jaeger_officer_squad_mp");
        assert_ne!(j.sbps_path, p.sbps_path);
        assert!(!j.animator.is_empty() && j.model_rgm.ends_with(".rgm"));
        assert!(j.model_rgm_in_vfs, "jaeger model {:?}", j.model);
        assert!(j.model.abp.ends_with(".abp") && !j.model.skin_textures.is_empty());
        assert!(!j.icon.name.is_empty() && !j.symbol.name.is_empty());
        assert!(!a.jaeger.differences.is_empty());
        assert!(a.jaeger.commander_upgrade.is_some());
    }
}
