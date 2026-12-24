//! Retail movement, kinematics, and five-faction tech trees from `AttribArchive.sga`.
//!
//! Movement scalars live on `ebps` `moving_ext`. Turn radius, pivot, and reverse are not
//! entity speeds: they are steps on `attrib/turn_plan/*.rgd`. `acceleration` / `deceleration`
//! of `-1` is a Relic sentinel (inherit the default), not a measured m/s². Squad popcap in
//! the older truth dump is the loadout entity `population_ext` sum only. This file also
//! records `squad_population_ext.personnel_pop` on its own so the two are not added twice.
//!
//! Army files (`attrib/army/{faction}.rgd`) hold starting buildings and starting squads.
//! `racebps` does not. An army slot key (`tier1` … `tier4`) and the building's `unit_type`
//! tier can disagree; both are recorded and the disagreements are listed.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use poz2_rgd::{RgdFile, RgdTable, RgdValue, UcsTable};
use poz2_sim::Faction;
use poz2_sim::stats::ArmyStatsDb;
use poz2_vfs::Vfs;
use serde::Serialize;

use crate::truth_extract::{self, BuildingTruth};

pub const DEFAULT_MOVEMENT_OUT: &str =
    "~/data-home/ai-data/opencoh2-decompile/retail-movement-truth.json";
pub const DEFAULT_TECH_OUT: &str =
    "~/data-home/ai-data/opencoh2-decompile/retail-5faction-tech-truth.json";

const MOVEMENT_SCHEMA: &str = "opencoh2.retail-movement-truth.v1";
const TECH_SCHEMA: &str = "opencoh2.retail-5faction-tech-truth.v1";

const RACES: [&str; 5] = ["soviet", "german", "aef", "west_german", "british"];

const COVER_KEYS: [&str; 10] = [
    "tp_open",
    "tp_heavy",
    "tp_light",
    "tp_negative",
    "tp_garrison_cover",
    "tp_defcover",
    "tp_defcover_narrow",
    "tp_smoke",
    "tp_trench",
    "tp_water",
];

const HEADLINE_NEEDLES: [&str; 24] = [
    "t_34_76",
    "t_34_85",
    "kv-1",
    "kv-2",
    "is-2",
    "is2",
    "panzer_iv",
    "tiger",
    "sherman",
    "stuart",
    "pershing",
    "cromwell",
    "churchill",
    "king_tiger",
    "puma",
    "luchs",
    "jagdtiger",
    "panther",
    "ostwind",
    "stug",
    "su-85",
    "su-76",
    "katyusha",
    "m5a1",
];

const FIELD_UNITS: [(&str, &str); 4] = [
    ("usf_lieutenant", "lieutenant_squad_mp.rgd"),
    ("usf_captain", "captain_squad_mp.rgd"),
    ("usf_major", "major_squad_mp.rgd"),
    ("usf_ambulance", "dodge_wc51_ambulance_mp.rgd"),
];

#[derive(Serialize)]
pub struct ExportSummary {
    pub movement_path: PathBuf,
    pub movement_bytes: u64,
    pub tech_path: PathBuf,
    pub tech_bytes: u64,
    pub elapsed_ms: u128,
    pub entities: usize,
    pub squads: usize,
    pub turn_plans: usize,
    pub sim_gaps: usize,
    pub headline_lines: Vec<String>,
    pub gap_lines: Vec<String>,
    pub mismatch_lines: Vec<String>,
}

#[derive(Serialize)]
struct MovementDoc {
    schema: String,
    game: String,
    locale: String,
    install_dir: String,
    notes: Vec<String>,
    posture_pace_speeds: PaceSpeeds,
    pathfinding: PathfindingGlobals,
    turn_plans: Vec<TurnPlan>,
    entities: Vec<EntityRow>,
    squads: Vec<SquadRow>,
    formations: Vec<FormationRow>,
    headline_vehicles: Vec<HeadlineVehicle>,
    sim_gaps: Vec<SimGap>,
    sentinel_fallbacks: Vec<SentinelFallback>,
    sim_does_not_model: Vec<&'static str>,
}

#[derive(Serialize)]
struct PaceSpeeds {
    veryfast: Option<f64>,
    fast: Option<f64>,
    medium: Option<f64>,
    slow: Option<f64>,
    veryslow: Option<f64>,
    stopped: Option<f64>,
}

#[derive(Serialize)]
struct PathfindingGlobals {
    default_pass_type: Option<String>,
    default_max_squad_radius: Option<f64>,
    retreat_move_type: Option<String>,
    /// Path-cost weight. This is not a reverse speed.
    reverse_in_combat_multiplier: Option<f64>,
    reverse_in_combat_movement: Option<bool>,
}

#[derive(Serialize)]
struct TurnPlan {
    path: String,
    stem: String,
    pivot_bonus_seconds: Option<f64>,
    pivot_bonus_seconds_multiplier: Option<f64>,
    match_direction_bonus_seconds: Option<f64>,
    can_reverse: bool,
    steps: Vec<TurnStep>,
}

#[derive(Serialize)]
struct TurnStep {
    turn_type: String,
    radius_multiplier: Option<f64>,
    max_distance_to_try: Option<f64>,
    max_target_distance_to_try: Option<f64>,
    delay_bonus_seconds: Option<f64>,
}

#[derive(Serialize)]
struct EntityRow {
    path: String,
    stem: String,
    faction: String,
    speed_max: Option<f64>,
    acceleration: Option<f64>,
    deceleration: Option<f64>,
    acceleration_is_sentinel: bool,
    deceleration_is_sentinel: bool,
    rotation_rate: Option<f64>,
    rotation_rate_stand: Option<f64>,
    rotation_rate_crouch: Option<f64>,
    rotation_rate_prone: Option<f64>,
    turn_radius: Option<f64>,
    pivot_rate: Option<f64>,
    pivot_bonus_seconds: Option<f64>,
    can_reverse: Option<bool>,
    reverse_speed_max: Option<f64>,
    crush_mode: Option<String>,
    crushing_mode: Option<String>,
    pathfinding_size: Option<f64>,
    pass_type: Option<String>,
    turning_behavior_template: Option<String>,
    personnel_pop: Option<f64>,
    vehicle_pop: Option<f64>,
}

#[derive(Serialize)]
struct LoadoutSlot {
    entity: String,
    count: f64,
}

#[derive(Serialize)]
struct SquadRow {
    path: String,
    stem: String,
    faction: String,
    loadout: Vec<LoadoutSlot>,
    squad_size: f64,
    /// `squad_population_ext.personnel_pop`. Not added on top of `entity_popcap_sum`.
    squad_population_personnel: Option<f64>,
    entity_popcap_sum: f64,
    has_squad_cover_ext: bool,
    formation_open: Option<String>,
    formation_heavy: Option<String>,
    formation_light: Option<String>,
    cover_formations: BTreeMap<String, String>,
    default_stance: Option<String>,
    retreat_speed_modifier: Option<f64>,
    retreat_speed_usage: Option<String>,
}

#[derive(Serialize)]
struct FormationSpot {
    u: f64,
    v: f64,
}

#[derive(Serialize)]
struct FormationRow {
    path: String,
    stem: String,
    kind: String,
    scale: Option<f64>,
    rotation_rate: Option<f64>,
    squad_formation: Option<String>,
    elements: Vec<String>,
    spots: Vec<FormationSpot>,
}

#[derive(Serialize)]
struct HeadlineVehicle {
    faction: String,
    stem: String,
    path: String,
    speed_max: Option<f64>,
    acceleration: Option<f64>,
    deceleration: Option<f64>,
    rotation_rate: Option<f64>,
    pass_type: Option<String>,
    turning_behavior_template: Option<String>,
    can_reverse: Option<bool>,
    reverse_speed_max: Option<f64>,
    crush_mode: Option<String>,
    sim_blueprint: Option<String>,
    sim_speed: Option<f64>,
    sim_acceleration: Option<f64>,
    sim_deceleration: Option<f64>,
    sim_rotation_rate: Option<f64>,
}

#[derive(Serialize)]
struct SimGap {
    faction: String,
    faction_code: String,
    retail_squad: String,
    display_name: String,
    entity_stem: String,
    field: String,
    retail: f64,
    sim: f64,
    delta: f64,
}

#[derive(Serialize)]
struct SentinelFallback {
    faction: String,
    faction_code: String,
    retail_squad: String,
    display_name: String,
    entity_stem: String,
    field: String,
    retail_sentinel: f64,
    sim_fallback: f64,
}

#[derive(Serialize)]
struct TechDoc {
    schema: String,
    game: String,
    locale: String,
    install_dir: String,
    notes: Vec<String>,
    factions: Vec<FactionTech>,
}

#[derive(Serialize)]
struct FactionTech {
    code: String,
    display_name: String,
    race: RaceInfo,
    starting_resources: ResourceBag,
    population_caps: PopCaps,
    starting_buildings: Vec<StartingBuilding>,
    production_roster: Vec<ProductionSlot>,
    production_buildings: Vec<BuildingTruth>,
    emplacements: Vec<ExtraBuilding>,
    weapon_racks: Vec<ExtraBuilding>,
    defensive_structures: Vec<ExtraBuilding>,
    field_units_not_buildings: Vec<FieldUnit>,
    tier_slot_mismatches: Vec<String>,
}

#[derive(Serialize)]
struct RaceInfo {
    path: String,
    battlefront: Option<String>,
    path_name: Option<String>,
    race_type: Option<String>,
    server_id: Option<i64>,
    ui_priority: Option<f64>,
}

#[derive(Serialize, Default)]
struct ResourceBag {
    manpower: Option<f64>,
    fuel: Option<f64>,
    munition: Option<f64>,
    action: Option<f64>,
    command: Option<f64>,
    popcap: Option<f64>,
}

#[derive(Serialize, Default)]
struct PopCaps {
    base_personnel_cap: Option<f64>,
    max_personnel_cap: Option<f64>,
    base_vehicle_cap: Option<f64>,
    max_vehicle_cap: Option<f64>,
    base_medic_cap: Option<f64>,
    max_medic_cap: Option<f64>,
}

#[derive(Serialize)]
struct StartingBuilding {
    key: String,
    building: String,
    army_tier: Option<String>,
    starting_squads: Vec<String>,
}

#[derive(Serialize)]
struct ProductionSlot {
    unit_type: String,
    icon_name: String,
    screen_name_id: Option<i64>,
    screen_name: String,
}

#[derive(Serialize)]
struct ExtraBuilding {
    kind: String,
    path: String,
    stem: String,
    tier: String,
    unit_types: Vec<String>,
    manpower: f64,
    fuel: f64,
    munition: f64,
    time_seconds: f64,
    popcap: f64,
    spawned_squads: Vec<String>,
}

#[derive(Serialize)]
struct FieldUnit {
    role: String,
    stem: String,
    path: String,
}

struct Buckets {
    ebps: Vec<String>,
    sbps: Vec<String>,
    formations: Vec<String>,
    turn_plans: Vec<String>,
    extra: Vec<String>,
    field_units: Vec<(String, String)>,
    tuning: Option<String>,
}

/// Refuse repo paths and identical outputs before any attribute walk.
pub(crate) fn check_output_paths(movement_out: &Path, tech_out: &Path) -> Result<()> {
    truth_extract::ensure_output_outside_repo(movement_out)?;
    truth_extract::ensure_output_outside_repo(tech_out)?;
    if normalize_path(movement_out) == normalize_path(tech_out) {
        bail!("movement and tech output paths must be different files");
    }
    Ok(())
}

pub fn export_movement_truth(
    vfs: &Vfs,
    install_dir: &Path,
    locale: &str,
    movement_out: &Path,
    tech_out: &Path,
) -> Result<ExportSummary> {
    let started = Instant::now();
    check_output_paths(movement_out, tech_out)?;
    let (movement, tech) = assemble(vfs, install_dir, locale)?;
    let summary_bits = summarize(&movement, &tech);
    let movement_bytes = write_json(movement_out, &movement)?;
    let tech_bytes = write_json(tech_out, &tech)?;
    Ok(ExportSummary {
        movement_path: movement_out.to_path_buf(),
        movement_bytes,
        tech_path: tech_out.to_path_buf(),
        tech_bytes,
        elapsed_ms: started.elapsed().as_millis(),
        entities: summary_bits.0,
        squads: summary_bits.1,
        turn_plans: summary_bits.2,
        sim_gaps: summary_bits.3,
        headline_lines: summary_bits.4,
        gap_lines: summary_bits.5,
        mismatch_lines: summary_bits.6,
    })
}

pub fn print_summary(summary: &ExportSummary) {
    println!(
        "Movement truth: {} entities, {} squads, {} turn plans, {} sim scalar gaps",
        summary.entities, summary.squads, summary.turn_plans, summary.sim_gaps
    );
    println!(
        "Wrote {} ({} bytes)",
        summary.movement_path.display(),
        summary.movement_bytes
    );
    println!(
        "Wrote {} ({} bytes)",
        summary.tech_path.display(),
        summary.tech_bytes
    );
    println!("Headline vehicles:");
    for line in &summary.headline_lines {
        println!("  {line}");
    }
    if summary.gap_lines.is_empty() {
        println!("No scalar sim gaps above 0.05.");
    } else {
        println!("Largest scalar gaps:");
        for line in summary.gap_lines.iter().take(20) {
            println!("  {line}");
        }
    }
    if summary.mismatch_lines.is_empty() {
        println!("Army tech slots match ebp unit-type tiers.");
    } else {
        println!("Army slot vs ebp tier:");
        for line in &summary.mismatch_lines {
            println!("  {line}");
        }
    }
    println!("Elapsed: {} ms", summary.elapsed_ms);
}

fn assemble(vfs: &Vfs, install_dir: &Path, locale: &str) -> Result<(MovementDoc, TechDoc)> {
    let buckets = classify(vfs);
    let turn_plans = parse_turn_plans(vfs, &buckets.turn_plans);
    let mut entities = parse_entities(vfs, &buckets.ebps, &turn_plans);
    entities.sort_by(|a, b| a.path.cmp(&b.path));
    let mut squads = parse_squads(vfs, &buckets.sbps, &entities);
    squads.sort_by(|a, b| a.path.cmp(&b.path));
    let mut formations = parse_formations(vfs, &buckets.formations);
    formations.sort_by(|a, b| a.path.cmp(&b.path));
    if entities.is_empty() {
        bail!("parsed no moving_ext entities from AttribArchive.sga");
    }
    if squads.is_empty() {
        bail!("parsed no squads from AttribArchive.sga");
    }

    let (pace, pathfinding) = parse_tuning(vfs, buckets.tuning.as_deref());
    let db = ArmyStatsDb::load_from_vfs(vfs);
    let (sim_gaps, sentinel_fallbacks) = compare_sim(&db, &squads, &entities);
    let headline_vehicles = headline_vehicles(&entities, &squads, &db);

    let ucs = UcsTable::load_from_coh2_dir(&vfs.root_dir, locale).unwrap_or_default();
    let retail = truth_extract::extract_retail_truth(vfs, install_dir, locale)?;
    let tech = build_tech(vfs, install_dir, locale, &ucs, retail.factions, &buckets)?;

    let movement = MovementDoc {
        schema: MOVEMENT_SCHEMA.to_string(),
        game: "Company of Heroes 2".to_string(),
        locale: locale.to_string(),
        install_dir: install_dir.display().to_string(),
        notes: movement_notes(),
        posture_pace_speeds: pace,
        pathfinding,
        turn_plans,
        entities,
        squads,
        formations,
        headline_vehicles,
        sim_gaps,
        sentinel_fallbacks,
        sim_does_not_model: vec![
            "pass_type",
            "turning_behavior_template",
            "crush_mode",
            "reverse_turn_steps",
            "radius_multiplier",
            "pivot_bonus_seconds",
            "turn_radius",
            "reverse_speed_max",
        ],
    };
    Ok((movement, tech))
}

fn movement_notes() -> Vec<String> {
    vec![
        "speed_max, acceleration, deceleration, and rotation_rate are moving_ext scalars. Units are m/s, m/s^2, and degrees/second.".to_string(),
        "acceleration or deceleration <= 0 (retail uses -1) is a sentinel meaning inherit the default. POZ2 ignores those and keeps its fallback (infantry 10 and 14).".to_string(),
        "No entity in the five race trees stores turn_radius, pivot_rate, can_reverse, reverse_speed_max, or pathfinding_size. Those fields are null when the key is absent.".to_string(),
        "can_reverse is true when the linked turn plan has a reverse or reverse_pivot step. tank_i reverse steps run out to 40 m. There is no reverse speed scalar.".to_string(),
        "pathfinding.reverse_in_combat_multiplier is a path-cost weight, not a speed, and is not copied into reverse_speed_max.".to_string(),
        "turning_behavior_template is the moving_ext.turn_plan name. Crush is crush_ext.default_crush_mode.".to_string(),
        "entity_popcap_sum is loadout count times each entity's personnel_pop + vehicle_pop. squad_population_personnel is the squad extension and is not added again.".to_string(),
        "Formation spot u/v are the two unresolved coordinates in archive order. scale and rotation_rate are the named formation_bag fields.".to_string(),
        "sim_gaps compare ArmyStatsDb speed, acceleration, deceleration, and rotation_rate_deg with the representative loadout entity. A row is emitted only when the retail value is inside the range the sim accepts and the absolute delta is greater than 0.05.".to_string(),
    ]
}

fn tech_notes() -> Vec<String> {
    vec![
        "Starting buildings and starting squads come from attrib/army/{faction}.rgd, not racebps.".to_string(),
        "army_tier is the army file slot (default_mp = hq, tier1 = t1, ...). production_buildings.tier is the ebp unit_type tag. OKW's army slots and unit_type tags disagree; see tier_slot_mismatches.".to_string(),
        "production_buildings are the base_building rows from the retail truth walk (costs, trainable squads, upgrades). Emplacements, weapon racks, and positive-cost defensive structures are listed beside them.".to_string(),
        "US Forces lieutenant, captain, major, and the Dodge ambulance are squads or vehicles, not production buildings. They are listed under field_units_not_buildings.".to_string(),
    ]
}

fn classify(vfs: &Vfs) -> Buckets {
    let mut buckets = Buckets {
        ebps: Vec::new(),
        sbps: Vec::new(),
        formations: Vec::new(),
        turn_plans: Vec::new(),
        extra: Vec::new(),
        field_units: Vec::new(),
        tuning: None,
    };
    for entry in vfs.iter() {
        let path = entry.vfs_path.as_str();
        if path == "attrib/tuning/tuning.rgd" {
            buckets.tuning = Some(path.to_string());
        }
        if path.starts_with("attrib/turn_plan/") && path.ends_with(".rgd") {
            buckets.turn_plans.push(path.to_string());
            continue;
        }
        if (path.starts_with("attrib/formations/") || path.starts_with("attrib/squad_formations/"))
            && path.ends_with(".rgd")
            && !path.contains("/campaign/")
        {
            buckets.formations.push(path.to_string());
            continue;
        }
        if let Some((role, _)) = FIELD_UNITS
            .iter()
            .find(|(_, file)| path.ends_with(file) && !path.contains("/campaign/"))
        {
            buckets
                .field_units
                .push(((*role).to_string(), path.to_string()));
        }
        if extra_kind(path).is_some() {
            buckets.extra.push(path.to_string());
        }
        if !path.ends_with("_mp.rgd") || path.contains("/campaign/") || path.contains("wreck") {
            continue;
        }
        let Some(race) = race_of(path) else {
            continue;
        };
        let _ = race;
        if path.contains("/ebps/")
            && !path.contains("/projectile")
            && !path.contains("/abilities/")
            && !path.contains("/upgrade")
        {
            buckets.ebps.push(path.to_string());
        } else if path.contains("/sbps/") {
            buckets.sbps.push(path.to_string());
        }
    }
    buckets.ebps.sort();
    buckets.sbps.sort();
    buckets.formations.sort();
    buckets.turn_plans.sort();
    buckets.extra.sort();
    buckets.extra.dedup();
    buckets
}

fn extra_kind(path: &str) -> Option<&'static str> {
    if !path.ends_with(".rgd") || path.ends_with("_sp.rgd") {
        return None;
    }
    if !path.contains("/ebps/") || !path.contains("/buildings/") {
        return None;
    }
    if path.contains("/campaign/") || path.contains("wreck") || path.contains("stamper") {
        return None;
    }
    if path.contains("/emplacements/") {
        Some("emplacement")
    } else if path.contains("weapon_rack") {
        Some("weapon_rack")
    } else if path.contains("/defensive_structure") {
        Some("defensive")
    } else {
        None
    }
}

fn parse_turn_plans(vfs: &Vfs, paths: &[String]) -> Vec<TurnPlan> {
    let mut plans = Vec::new();
    for path in paths {
        let Some(rgd) = read_rgd(vfs, path) else {
            continue;
        };
        let Some(bag) = rgd.root.get("turn_plan_bag").and_then(RgdValue::as_table) else {
            continue;
        };
        let steps = bag
            .get("turn_plan")
            .map(steps_from_value)
            .unwrap_or_default();
        let can_reverse = steps
            .iter()
            .any(|step| step.turn_type == "reverse" || step.turn_type == "reverse_pivot");
        plans.push(TurnPlan {
            path: path.clone(),
            stem: stem_of(path).to_string(),
            pivot_bonus_seconds: opt_f64(bag, "pivot_bonus_seconds"),
            pivot_bonus_seconds_multiplier: opt_f64(bag, "pivot_bonus_seconds_multiplier"),
            match_direction_bonus_seconds: opt_f64(bag, "match_direction_bonus_seconds"),
            can_reverse,
            steps,
        });
    }
    plans.sort_by(|a, b| a.stem.cmp(&b.stem));
    plans
}

fn steps_from_value(value: &RgdValue) -> Vec<TurnStep> {
    let Some(table) = value.as_table() else {
        return Vec::new();
    };
    if table.get("turn_type").and_then(RgdValue::as_str).is_some() {
        return vec![TurnStep {
            turn_type: str_field(table, "turn_type"),
            radius_multiplier: opt_f64(table, "radius_multiplier"),
            max_distance_to_try: opt_f64(table, "max_distance_to_try"),
            max_target_distance_to_try: opt_f64(table, "max_target_distance_to_try"),
            delay_bonus_seconds: opt_f64(table, "delay_bonus_seconds"),
        }];
    }
    let mut steps = Vec::new();
    for entry in &table.entries {
        steps.extend(steps_from_value(&entry.value));
    }
    steps
}

fn parse_entities(vfs: &Vfs, paths: &[String], plans: &[TurnPlan]) -> Vec<EntityRow> {
    let plan_by_stem: HashMap<&str, &TurnPlan> = plans
        .iter()
        .map(|plan| (plan.stem.as_str(), plan))
        .collect();
    let mut rows = Vec::new();
    for path in paths {
        let Some(rgd) = read_rgd(vfs, path) else {
            continue;
        };
        let Some(moving) = rgd.root.get("moving_ext").and_then(RgdValue::as_table) else {
            continue;
        };
        let faction = race_of(path).unwrap_or("").to_string();
        let acceleration = opt_f64(moving, "acceleration");
        let deceleration = opt_f64(moving, "deceleration");
        let template = moving
            .get("turn_plan")
            .and_then(RgdValue::as_str)
            .map(ref_stem)
            .filter(|text| !text.is_empty());
        let plan = template
            .as_deref()
            .and_then(|name| plan_by_stem.get(name).copied());
        let explicit_reverse = moving.get("can_reverse").and_then(RgdValue::as_bool);
        let can_reverse = explicit_reverse.or_else(|| plan.map(|plan| plan.can_reverse));
        let reverse_speed_max =
            opt_f64(moving, "reverse_speed_max").or_else(|| opt_f64(moving, "reverse_speed"));
        let crush_mode = rgd
            .root
            .get_path(&["crush_ext", "default_crush_mode"])
            .and_then(RgdValue::as_str)
            .map(|text| text.to_string())
            .filter(|text| !text.is_empty())
            .or_else(|| non_empty_string(moving, "crush_mode"));
        let pop = rgd.root.get("population_ext").and_then(RgdValue::as_table);
        rows.push(EntityRow {
            path: path.clone(),
            stem: stem_of(path).to_string(),
            faction,
            speed_max: opt_f64(moving, "speed_max"),
            acceleration,
            deceleration,
            acceleration_is_sentinel: acceleration.is_some_and(|value| value <= 0.0),
            deceleration_is_sentinel: deceleration.is_some_and(|value| value <= 0.0),
            rotation_rate: opt_f64(moving, "rotation_rate"),
            rotation_rate_stand: opt_f64(moving, "rotation_rate_stand"),
            rotation_rate_crouch: opt_f64(moving, "rotation_rate_crouch"),
            rotation_rate_prone: opt_f64(moving, "rotation_rate_prone"),
            turn_radius: opt_f64(moving, "turn_radius"),
            pivot_rate: opt_f64(moving, "pivot_rate"),
            pivot_bonus_seconds: opt_f64(moving, "pivot_bonus_seconds")
                .or_else(|| plan.and_then(|plan| plan.pivot_bonus_seconds)),
            can_reverse,
            reverse_speed_max,
            crush_mode,
            crushing_mode: non_empty_string(moving, "crushing_mode"),
            pathfinding_size: opt_f64(moving, "pathfinding_size"),
            pass_type: non_empty_string(moving, "pass_type"),
            turning_behavior_template: template,
            personnel_pop: pop.and_then(|table| opt_f64(table, "personnel_pop")),
            vehicle_pop: pop.and_then(|table| opt_f64(table, "vehicle_pop")),
        });
    }
    rows
}

fn parse_squads(vfs: &Vfs, paths: &[String], entities: &[EntityRow]) -> Vec<SquadRow> {
    let mut rows = Vec::new();
    for path in paths {
        let Some(rgd) = read_rgd(vfs, path) else {
            continue;
        };
        let faction = race_of(path).unwrap_or("").to_string();
        let mut loadout = Vec::new();
        if let Some(ext) = rgd
            .root
            .get("squad_loadout_ext")
            .and_then(RgdValue::as_table)
        {
            collect_loadout(ext, &mut loadout);
        }
        let squad_size = round6(loadout.iter().map(|slot| slot.count).sum());
        let entity_popcap_sum = round6(loadout.iter().fold(0.0, |sum, slot| {
            let pop = find_entity(entities, &faction, &slot.entity)
                .map(|entity| {
                    entity.personnel_pop.unwrap_or(0.0) + entity.vehicle_pop.unwrap_or(0.0)
                })
                .unwrap_or(0.0);
            sum + slot.count * pop
        }));
        let formation = rgd
            .root
            .get("squad_formation_ext")
            .and_then(RgdValue::as_table);
        let cover = formation
            .and_then(|table| table.get("cover_formation_table"))
            .and_then(RgdValue::as_table);
        let mut cover_formations = BTreeMap::new();
        if let Some(cover) = cover {
            for key in COVER_KEYS {
                if let Some(name) = cover.get(key).and_then(RgdValue::as_str)
                    && !name.is_empty()
                {
                    cover_formations.insert(key.to_string(), name.to_string());
                }
            }
        }
        let retreat = rgd
            .root
            .get_path(&["squad_retreat_ext", "modifiers", "posture_speed_modifier"])
            .and_then(RgdValue::as_table);
        let pop = rgd
            .root
            .get("squad_population_ext")
            .and_then(RgdValue::as_table);
        rows.push(SquadRow {
            path: path.clone(),
            stem: stem_of(path).to_string(),
            faction,
            loadout,
            squad_size,
            squad_population_personnel: pop.and_then(|table| opt_f64(table, "personnel_pop")),
            entity_popcap_sum,
            has_squad_cover_ext: rgd.root.get("squad_cover_ext").is_some(),
            formation_open: cover_formations.get("tp_open").cloned(),
            formation_heavy: cover_formations.get("tp_heavy").cloned(),
            formation_light: cover_formations.get("tp_light").cloned(),
            cover_formations,
            default_stance: rgd
                .root
                .get_path(&["squad_combat_stance_ext", "default_stance_name"])
                .and_then(RgdValue::as_str)
                .map(|text| text.to_string())
                .filter(|text| !text.is_empty()),
            retreat_speed_modifier: retreat.and_then(|table| opt_f64(table, "value")),
            retreat_speed_usage: retreat.and_then(|table| non_empty_string(table, "usage_type")),
        });
    }
    rows
}

fn collect_loadout(table: &RgdTable, out: &mut Vec<LoadoutSlot>) {
    if let Some(kind) = table.get("type").and_then(RgdValue::as_str)
        && !kind.is_empty()
    {
        let count = table.get("num").and_then(as_f64).unwrap_or(1.0);
        out.push(LoadoutSlot {
            entity: ref_stem(kind),
            count: round6(count),
        });
        return;
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            collect_loadout(child, out);
        }
    }
}

fn parse_formations(vfs: &Vfs, paths: &[String]) -> Vec<FormationRow> {
    let mut rows = Vec::new();
    for path in paths {
        let Some(rgd) = read_rgd(vfs, path) else {
            continue;
        };
        let kind = if path.contains("/squad_formations/") {
            "squad_formation"
        } else {
            "formation"
        };
        let bag = rgd
            .root
            .get("formation_bag")
            .or_else(|| rgd.root.get("squad_formation_bag"))
            .and_then(RgdValue::as_table);
        let Some(bag) = bag else {
            continue;
        };
        let mut elements = Vec::new();
        collect_plain_strings(bag, &mut elements);
        elements.sort();
        elements.dedup();
        let mut spots = Vec::new();
        if let Some(spot_table) = bag.get("spots").and_then(RgdValue::as_table) {
            for entry in &spot_table.entries {
                let Some(spot) = entry.value.as_table() else {
                    continue;
                };
                let nums: Vec<f64> = spot
                    .entries
                    .iter()
                    .filter_map(|item| as_f64(&item.value))
                    .collect();
                if nums.len() >= 2
                    && nums
                        .iter()
                        .all(|value| value.abs() < 500.0 && (value + 9999.0).abs() > 0.1)
                {
                    spots.push(FormationSpot {
                        u: round6(nums[0]),
                        v: round6(nums[1]),
                    });
                }
            }
        }
        rows.push(FormationRow {
            path: path.clone(),
            stem: stem_of(path).to_string(),
            kind: kind.to_string(),
            scale: opt_f64(bag, "scale"),
            rotation_rate: opt_f64(bag, "rotation_rate"),
            squad_formation: non_empty_string(bag, "squad_formation"),
            elements,
            spots,
        });
    }
    rows
}

fn collect_plain_strings(table: &RgdTable, out: &mut Vec<String>) {
    for entry in &table.entries {
        match &entry.value {
            RgdValue::String(text) | RgdValue::WString(text) => {
                if plain_token(text) {
                    out.push(text.clone());
                }
            }
            RgdValue::Table(child) | RgdValue::List(child) => collect_plain_strings(child, out),
            _ => {}
        }
    }
}

fn plain_token(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('$')
        && !text.contains('\\')
        && !text.contains('/')
        && !text.contains(".lua")
}

fn parse_tuning(vfs: &Vfs, path: Option<&str>) -> (PaceSpeeds, PathfindingGlobals) {
    let empty_pace = PaceSpeeds {
        veryfast: None,
        fast: None,
        medium: None,
        slow: None,
        veryslow: None,
        stopped: None,
    };
    let empty_path = PathfindingGlobals {
        default_pass_type: None,
        default_max_squad_radius: None,
        retreat_move_type: None,
        reverse_in_combat_multiplier: None,
        reverse_in_combat_movement: None,
    };
    let Some(path) = path else {
        return (empty_pace, empty_path);
    };
    let Some(rgd) = read_rgd(vfs, path) else {
        return (empty_pace, empty_path);
    };
    let pace_table = find_pace_table(&rgd.root);
    let pace = if let Some(table) = pace_table {
        PaceSpeeds {
            veryfast: opt_f64(table, "veryfast"),
            fast: opt_f64(table, "fast"),
            medium: opt_f64(table, "medium"),
            slow: opt_f64(table, "slow"),
            veryslow: opt_f64(table, "veryslow"),
            stopped: opt_f64(table, "stopped"),
        }
    } else {
        empty_pace
    };
    let path_table = find_named_table(&rgd.root, "pathfinding");
    let pathfinding = if let Some(table) = path_table {
        PathfindingGlobals {
            default_pass_type: non_empty_string(table, "default_pass_type"),
            default_max_squad_radius: opt_f64(table, "default_max_squad_radius"),
            retreat_move_type: non_empty_string(table, "retreat_move_type"),
            reverse_in_combat_multiplier: opt_f64(table, "reverse_in_combat_multiplier"),
            reverse_in_combat_movement: table
                .get("reverse_in_combat_movement")
                .and_then(RgdValue::as_bool),
        }
    } else {
        empty_path
    };
    (pace, pathfinding)
}

fn find_pace_table(table: &RgdTable) -> Option<&RgdTable> {
    fn walk(table: &RgdTable, depth: usize) -> Option<&RgdTable> {
        if depth > 8 {
            return None;
        }
        let hits = ["veryfast", "fast", "medium", "slow", "veryslow", "stopped"]
            .iter()
            .filter(|key| table.get(key).and_then(as_f64).is_some())
            .count();
        if hits >= 4 {
            return Some(table);
        }
        for entry in &table.entries {
            if let Some(child) = entry.value.as_table()
                && let Some(found) = walk(child, depth + 1)
            {
                return Some(found);
            }
        }
        None
    }
    walk(table, 0)
}

fn find_named_table<'a>(table: &'a RgdTable, name: &str) -> Option<&'a RgdTable> {
    fn walk<'a>(table: &'a RgdTable, name: &str, depth: usize) -> Option<&'a RgdTable> {
        if depth > 8 {
            return None;
        }
        if let Some(child) = table.get(name).and_then(RgdValue::as_table) {
            return Some(child);
        }
        for entry in &table.entries {
            if let Some(child) = entry.value.as_table()
                && let Some(found) = walk(child, name, depth + 1)
            {
                return Some(found);
            }
        }
        None
    }
    walk(table, name, 0)
}

fn compare_sim(
    db: &ArmyStatsDb,
    squads: &[SquadRow],
    entities: &[EntityRow],
) -> (Vec<SimGap>, Vec<SentinelFallback>) {
    let mut gaps = Vec::new();
    let mut sentinels = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (faction, bp) in fielded(db) {
        if bp.retail_squad.is_empty() || !seen.insert((faction.code(), bp.retail_squad.clone())) {
            continue;
        }
        let Some(squad) = squads.iter().find(|squad| {
            squad.faction == faction.code() && squad.stem.eq_ignore_ascii_case(&bp.retail_squad)
        }) else {
            continue;
        };
        let Some(entity) = representative(squad, entities) else {
            continue;
        };
        push_gap(
            &mut gaps,
            faction,
            bp,
            entity,
            "speed",
            entity.speed_max,
            f64::from(bp.speed),
            0.5,
            10_000.0,
        );
        if entity.acceleration_is_sentinel {
            if let Some(retail) = entity.acceleration
                && bp.acceleration > 0.0
            {
                sentinels.push(sentinel_row(
                    faction,
                    bp,
                    entity,
                    "acceleration",
                    retail,
                    f64::from(bp.acceleration),
                ));
            }
        } else {
            push_gap(
                &mut gaps,
                faction,
                bp,
                entity,
                "acceleration",
                entity.acceleration,
                f64::from(bp.acceleration),
                0.05,
                40.0,
            );
        }
        if entity.deceleration_is_sentinel {
            if let Some(retail) = entity.deceleration
                && bp.deceleration > 0.0
            {
                sentinels.push(sentinel_row(
                    faction,
                    bp,
                    entity,
                    "deceleration",
                    retail,
                    f64::from(bp.deceleration),
                ));
            }
        } else {
            push_gap(
                &mut gaps,
                faction,
                bp,
                entity,
                "deceleration",
                entity.deceleration,
                f64::from(bp.deceleration),
                0.05,
                60.0,
            );
        }
        push_gap(
            &mut gaps,
            faction,
            bp,
            entity,
            "rotation_rate",
            entity.rotation_rate,
            f64::from(bp.rotation_rate_deg),
            1.0,
            1500.0,
        );
    }
    gaps.sort_by(|a, b| {
        b.delta
            .abs()
            .partial_cmp(&a.delta.abs())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    (gaps, sentinels)
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn push_gap(
    gaps: &mut Vec<SimGap>,
    faction: Faction,
    bp: &poz2_sim::stats::UnitBlueprintStats,
    entity: &EntityRow,
    field: &str,
    retail: Option<f64>,
    sim: f64,
    min_retail: f64,
    max_retail: f64,
) {
    let Some(retail) = retail else {
        return;
    };
    if retail < min_retail || retail >= max_retail {
        return;
    }
    let delta = round6(retail - sim);
    if delta.abs() <= 0.05 {
        return;
    }
    gaps.push(SimGap {
        faction: faction.display_name().to_string(),
        faction_code: faction.code().to_string(),
        retail_squad: bp.retail_squad.clone(),
        display_name: bp.display_name.clone(),
        entity_stem: entity.stem.clone(),
        field: field.to_string(),
        retail: round6(retail),
        sim: round6(sim),
        delta,
    });
}

fn sentinel_row(
    faction: Faction,
    bp: &poz2_sim::stats::UnitBlueprintStats,
    entity: &EntityRow,
    field: &str,
    retail: f64,
    sim: f64,
) -> SentinelFallback {
    SentinelFallback {
        faction: faction.display_name().to_string(),
        faction_code: faction.code().to_string(),
        retail_squad: bp.retail_squad.clone(),
        display_name: bp.display_name.clone(),
        entity_stem: entity.stem.clone(),
        field: field.to_string(),
        retail_sentinel: round6(retail),
        sim_fallback: round6(sim),
    }
}

fn fielded(db: &ArmyStatsDb) -> Vec<(Faction, &poz2_sim::stats::UnitBlueprintStats)> {
    let mut rows = vec![
        (Faction::Soviet, &db.soviet_engineer),
        (Faction::Soviet, &db.soviet_conscript),
        (Faction::Soviet, &db.soviet_maxim),
        (Faction::Soviet, &db.soviet_t34),
        (Faction::Soviet, &db.soviet_zis3),
        (Faction::Soviet, &db.soviet_guards),
        (Faction::Soviet, &db.soviet_shocks),
        (Faction::Soviet, &db.soviet_hm120),
        (Faction::Soviet, &db.soviet_t34_85),
        (Faction::Soviet, &db.soviet_kv8),
        (Faction::Soviet, &db.soviet_kv1),
        (Faction::Soviet, &db.soviet_is2),
        (Faction::Wehrmacht, &db.german_pioneer),
        (Faction::Wehrmacht, &db.german_grenadier),
        (Faction::Wehrmacht, &db.german_mg42),
        (Faction::Wehrmacht, &db.german_panzer4),
        (Faction::Wehrmacht, &db.ostheer_pak40),
        (Faction::Wehrmacht, &db.german_tiger),
        (Faction::UsForces, &db.aef_rear_echelon),
        (Faction::UsForces, &db.aef_riflemen),
        (Faction::UsForces, &db.aef_m2hb),
        (Faction::UsForces, &db.aef_m1_57mm),
        (Faction::UsForces, &db.aef_sherman),
        (Faction::UsForces, &db.aef_pershing),
        (Faction::Okw, &db.okw_sturmpioneer),
        (Faction::Okw, &db.okw_volksgrenadier),
        (Faction::Okw, &db.okw_mg34),
        (Faction::Okw, &db.okw_raketenwerfer),
        (Faction::Okw, &db.okw_panzer4),
        (Faction::Okw, &db.okw_king_tiger),
        (Faction::British, &db.british_engineer),
        (Faction::British, &db.british_section),
        (Faction::British, &db.british_vickers),
        (Faction::British, &db.british_6pdr),
        (Faction::British, &db.british_cromwell),
        (Faction::British, &db.british_churchill),
    ];
    for ((faction, _), bp) in &db.extended_roster {
        rows.push((*faction, bp));
    }
    rows
}

fn representative<'a>(squad: &SquadRow, entities: &'a [EntityRow]) -> Option<&'a EntityRow> {
    let mut best: Option<(f64, &'a EntityRow)> = None;
    for slot in &squad.loadout {
        let Some(entity) = find_entity(entities, &squad.faction, &slot.entity) else {
            continue;
        };
        let vehicle = entity.vehicle_pop.unwrap_or(0.0);
        let score = if vehicle > 0.0 {
            1_000.0 + vehicle * 10.0 + slot.count
        } else {
            slot.count
        };
        if best.as_ref().is_none_or(|(current, _)| score > *current) {
            best = Some((score, entity));
        }
    }
    best.map(|(_, entity)| entity)
}

fn find_entity<'a>(entities: &'a [EntityRow], faction: &str, stem: &str) -> Option<&'a EntityRow> {
    let mut matches: Vec<&EntityRow> = entities
        .iter()
        .filter(|entity| entity.stem.eq_ignore_ascii_case(stem) && entity.faction == faction)
        .collect();
    if matches.is_empty() {
        matches = entities
            .iter()
            .filter(|entity| entity.stem.eq_ignore_ascii_case(stem))
            .collect();
    }
    matches.into_iter().min_by_key(|entity| {
        let rank = if entity.path.contains("/vehicles/") || entity.path.contains("/soldiers/") {
            0
        } else {
            1
        };
        (rank, entity.path.len())
    })
}

fn headline_vehicles(
    entities: &[EntityRow],
    squads: &[SquadRow],
    db: &ArmyStatsDb,
) -> Vec<HeadlineVehicle> {
    let fielded_rows = fielded(db);
    let mut rows = Vec::new();
    for entity in entities {
        if !is_headline(&entity.stem) || entity.speed_max.unwrap_or(0.0) <= 1.0 {
            continue;
        }
        let sim = sim_blueprint_for_entity(entity, squads, &fielded_rows);
        rows.push(HeadlineVehicle {
            faction: entity.faction.clone(),
            stem: entity.stem.clone(),
            path: entity.path.clone(),
            speed_max: entity.speed_max,
            acceleration: entity.acceleration,
            deceleration: entity.deceleration,
            rotation_rate: entity.rotation_rate,
            pass_type: entity.pass_type.clone(),
            turning_behavior_template: entity.turning_behavior_template.clone(),
            can_reverse: entity.can_reverse,
            reverse_speed_max: entity.reverse_speed_max,
            crush_mode: entity.crush_mode.clone(),
            sim_blueprint: sim.map(|bp| bp.retail_squad.clone()),
            sim_speed: sim.map(|bp| round6(f64::from(bp.speed))),
            sim_acceleration: sim.map(|bp| round6(f64::from(bp.acceleration))),
            sim_deceleration: sim.map(|bp| round6(f64::from(bp.deceleration))),
            sim_rotation_rate: sim.map(|bp| round6(f64::from(bp.rotation_rate_deg))),
        });
    }
    rows.sort_by(|a, b| (&a.faction, &a.stem).cmp(&(&b.faction, &b.stem)));
    rows
}

fn is_headline(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    if lower.contains("wreck") || lower.contains("crew") || lower.contains("soldier") {
        return false;
    }
    HEADLINE_NEEDLES.iter().any(|needle| lower.contains(needle))
}

fn sim_blueprint_for_entity<'a>(
    entity: &EntityRow,
    squads: &[SquadRow],
    fielded_rows: &'a [(Faction, &poz2_sim::stats::UnitBlueprintStats)],
) -> Option<&'a poz2_sim::stats::UnitBlueprintStats> {
    for squad in squads {
        if squad.faction != entity.faction {
            continue;
        }
        if !squad
            .loadout
            .iter()
            .any(|slot| slot.entity.eq_ignore_ascii_case(&entity.stem))
        {
            continue;
        }
        if let Some((_, bp)) = fielded_rows.iter().find(|(faction, bp)| {
            faction.code() == squad.faction && bp.retail_squad.eq_ignore_ascii_case(&squad.stem)
        }) {
            return Some(*bp);
        }
    }
    None
}

fn build_tech(
    vfs: &Vfs,
    install_dir: &Path,
    locale: &str,
    ucs: &UcsTable,
    mut faction_truths: Vec<truth_extract::FactionTruth>,
    buckets: &Buckets,
) -> Result<TechDoc> {
    let mut extras: HashMap<&str, Vec<ExtraBuilding>> = HashMap::new();
    for path in &buckets.extra {
        let Some(kind) = extra_kind(path) else {
            continue;
        };
        let Some(race) = race_of(path) else {
            continue;
        };
        let Some(rgd) = read_rgd(vfs, path) else {
            continue;
        };
        let (manpower, munition, fuel, time_seconds, popcap) = cost_of(&rgd.root);
        if kind == "defensive" && manpower + fuel + munition <= 0.0 {
            continue;
        }
        let unit_types = unit_types_of(&rgd.root);
        let mut spawned = Vec::new();
        if let Some(spawner) = rgd.root.get("spawner_ext").and_then(RgdValue::as_table) {
            collect_keyed_strings(spawner, "squad", &mut spawned);
            collect_keyed_strings(spawner, "squad_blueprint", &mut spawned);
        }
        extras.entry(race).or_default().push(ExtraBuilding {
            kind: kind.to_string(),
            path: path.clone(),
            stem: stem_of(path).to_string(),
            tier: tier_of(&unit_types).unwrap_or("").to_string(),
            unit_types,
            manpower: round6(manpower),
            fuel: round6(fuel),
            munition: round6(munition),
            time_seconds: round6(time_seconds),
            popcap: round6(popcap),
            spawned_squads: spawned,
        });
    }

    let mut factions = Vec::new();
    for faction in Faction::all() {
        let code = faction.code();
        let production_buildings = faction_truths
            .iter_mut()
            .find(|row| row.code == code)
            .map(|row| std::mem::take(&mut row.buildings))
            .unwrap_or_default();
        let army = read_rgd(vfs, &format!("attrib/army/{code}.rgd"));
        let race_rgd = read_rgd(vfs, &format!("attrib/racebps/{code}.rgd"));
        let starting_buildings = army
            .as_ref()
            .map(|rgd| starting_buildings_of(&rgd.root))
            .unwrap_or_default();
        let production_roster = army
            .as_ref()
            .map(|rgd| production_roster_of(&rgd.root, ucs))
            .unwrap_or_default();
        let starting_resources = army
            .as_ref()
            .and_then(|rgd| {
                rgd.root
                    .get_path(&["army_bag", "starting_resources"])
                    .and_then(RgdValue::as_table)
            })
            .map(resource_bag)
            .unwrap_or_default();
        let population_caps = army
            .as_ref()
            .and_then(|rgd| {
                rgd.root
                    .get_path(&["army_bag", "race_population_cap_table"])
                    .and_then(RgdValue::as_table)
            })
            .map(pop_caps)
            .unwrap_or_default();
        let race = race_info(code, race_rgd.as_ref());
        let mut mismatches = Vec::new();
        for starting in &starting_buildings {
            let Some(expected) = starting.army_tier.as_deref() else {
                continue;
            };
            let Some(building) = production_buildings
                .iter()
                .find(|building| building.stem.eq_ignore_ascii_case(&starting.building))
            else {
                continue;
            };
            if building.tier.is_empty() || building.tier == expected {
                continue;
            }
            mismatches.push(format!(
                "{code} {} army key {} maps to {expected} but ebp unit_type tier is {}",
                starting.building, starting.key, building.tier
            ));
        }
        let mut emplacements = Vec::new();
        let mut weapon_racks = Vec::new();
        let mut defensive_structures = Vec::new();
        if let Some(rows) = extras.remove(code) {
            for row in rows {
                match row.kind.as_str() {
                    "emplacement" => emplacements.push(row),
                    "weapon_rack" => weapon_racks.push(row),
                    _ => defensive_structures.push(row),
                }
            }
        }
        let mut field_units_not_buildings = Vec::new();
        for (role, path) in &buckets.field_units {
            if race_of(path) != Some(code) {
                continue;
            }
            field_units_not_buildings.push(FieldUnit {
                role: role.clone(),
                stem: stem_of(path).to_string(),
                path: path.clone(),
            });
        }
        field_units_not_buildings.sort_by(|a, b| a.path.cmp(&b.path));
        factions.push(FactionTech {
            code: code.to_string(),
            display_name: faction.display_name().to_string(),
            race,
            starting_resources,
            population_caps,
            starting_buildings,
            production_roster,
            production_buildings,
            emplacements,
            weapon_racks,
            defensive_structures,
            field_units_not_buildings,
            tier_slot_mismatches: mismatches,
        });
    }

    if factions
        .iter()
        .all(|faction| faction.production_buildings.is_empty())
    {
        bail!("tech extract produced no production buildings");
    }
    Ok(TechDoc {
        schema: TECH_SCHEMA.to_string(),
        game: "Company of Heroes 2".to_string(),
        locale: locale.to_string(),
        install_dir: install_dir.display().to_string(),
        notes: tech_notes(),
        factions,
    })
}

fn starting_buildings_of(root: &RgdTable) -> Vec<StartingBuilding> {
    let Some(table) = root
        .get_path(&["army_bag", "starting_buildings"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    collect_starting(table, &mut rows);
    rows
}

fn collect_starting(table: &RgdTable, out: &mut Vec<StartingBuilding>) {
    let building = table.get("building").and_then(RgdValue::as_str);
    let key = table.get("key").and_then(RgdValue::as_str);
    if let (Some(building), Some(key)) = (building, key)
        && !building.is_empty()
    {
        let mut starting_squads = Vec::new();
        collect_keyed_strings(table, "squad", &mut starting_squads);
        out.push(StartingBuilding {
            key: key.to_string(),
            building: building.to_string(),
            army_tier: army_key_tier(key).map(|tier| tier.to_string()),
            starting_squads,
        });
        return;
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            collect_starting(child, out);
        }
    }
}

fn army_key_tier(key: &str) -> Option<&'static str> {
    match key {
        "default" | "default_mp" => Some("hq"),
        "tier1" => Some("t1"),
        "tier2" => Some("t2"),
        "tier3" => Some("t3"),
        "tier4" => Some("t4"),
        _ => None,
    }
}

fn production_roster_of(root: &RgdTable, ucs: &UcsTable) -> Vec<ProductionSlot> {
    let Some(table) = root
        .get_path(&["army_bag", "production_buildings"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    collect_roster(table, ucs, &mut rows);
    rows
}

fn collect_roster(table: &RgdTable, ucs: &UcsTable, out: &mut Vec<ProductionSlot>) {
    let unit_type = table
        .get("unit_type")
        .and_then(RgdValue::as_str)
        .unwrap_or("");
    let icon = table
        .get("icon_name")
        .and_then(RgdValue::as_str)
        .unwrap_or("");
    if !unit_type.is_empty() && !icon.is_empty() {
        let screen_name_id = table.get("screen_name").and_then(as_i64);
        let screen_name = screen_name_id
            .and_then(|id| i32::try_from(id).ok())
            .and_then(|id| ucs.get(id))
            .unwrap_or("")
            .trim()
            .to_string();
        out.push(ProductionSlot {
            unit_type: unit_type.to_string(),
            icon_name: icon.to_string(),
            screen_name_id,
            screen_name,
        });
        return;
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            collect_roster(child, ucs, out);
        }
    }
}

fn resource_bag(table: &RgdTable) -> ResourceBag {
    ResourceBag {
        manpower: opt_f64(table, "manpower"),
        fuel: opt_f64(table, "fuel"),
        munition: opt_f64(table, "munition"),
        action: opt_f64(table, "action"),
        command: opt_f64(table, "command"),
        popcap: opt_f64(table, "popcap"),
    }
}

fn pop_caps(table: &RgdTable) -> PopCaps {
    PopCaps {
        base_personnel_cap: opt_f64(table, "base_personnel_cap"),
        max_personnel_cap: opt_f64(table, "max_personnel_cap"),
        base_vehicle_cap: opt_f64(table, "base_vehicle_cap"),
        max_vehicle_cap: opt_f64(table, "max_vehicle_cap"),
        base_medic_cap: opt_f64(table, "base_medic_cap"),
        max_medic_cap: opt_f64(table, "max_medic_cap"),
    }
}

fn race_info(code: &str, rgd: Option<&RgdFile>) -> RaceInfo {
    let bag = rgd.and_then(|file| file.root.get("race_bag").and_then(RgdValue::as_table));
    RaceInfo {
        path: format!("attrib/racebps/{code}.rgd"),
        battlefront: bag.and_then(|table| non_empty_string(table, "battlefront")),
        path_name: bag.and_then(|table| non_empty_string(table, "path_name")),
        race_type: bag.and_then(|table| non_empty_string(table, "race_type")),
        server_id: bag.and_then(|table| table.get("server_id").and_then(as_i64)),
        ui_priority: bag.and_then(|table| opt_f64(table, "ui_priority")),
    }
}

fn collect_keyed_strings(table: &RgdTable, key: &str, out: &mut Vec<String>) {
    for value in table.get_all(key) {
        if let Some(text) = value.as_str() {
            let stem = ref_stem(text);
            if !stem.is_empty() && !out.iter().any(|have| have == &stem) {
                out.push(stem);
            }
        }
    }
    for entry in &table.entries {
        if let Some(child) = entry.value.as_table() {
            collect_keyed_strings(child, key, out);
        }
    }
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
        cost.and_then(|table| opt_f64(table, "manpower"))
            .unwrap_or(0.0),
        cost.and_then(|table| opt_f64(table, "munition"))
            .unwrap_or(0.0),
        cost.and_then(|table| opt_f64(table, "fuel")).unwrap_or(0.0),
        time_seconds,
        personnel + vehicle,
    )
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

fn summarize(
    movement: &MovementDoc,
    tech: &TechDoc,
) -> (
    usize,
    usize,
    usize,
    usize,
    Vec<String>,
    Vec<String>,
    Vec<String>,
) {
    let headline_lines = movement
        .headline_vehicles
        .iter()
        .filter(|row| {
            matches!(
                row.stem.as_str(),
                "t_34_76_mp"
                    | "t_34_85_mp"
                    | "panzer_iv_sdkfz_161_mp"
                    | "tiger_sdkfz_181_mp"
                    | "m4a3_sherman_mp"
                    | "m5a1_stuart_mp"
                    | "cromwell_mk4_75mm_mp"
                    | "puma_sdkfz_234_mp"
                    | "king_tiger_mp"
                    | "jagdtiger_mp"
            ) || row.stem.contains("churchill")
                || row.stem.contains("kv-1")
                || row.stem.contains("pershing")
                || row.stem.contains("panther")
        })
        .take(40)
        .map(|row| {
            format!(
                "{} {} speed {:?} rot {:?} acc {:?} dec {:?} pass {:?} plan {:?} reverse {:?} crush {:?} sim {:?} / {:?}",
                row.faction,
                row.stem,
                row.speed_max,
                row.rotation_rate,
                row.acceleration,
                row.deceleration,
                row.pass_type,
                row.turning_behavior_template,
                row.can_reverse,
                row.crush_mode,
                row.sim_speed,
                row.sim_rotation_rate
            )
        })
        .collect();
    let gap_lines = movement
        .sim_gaps
        .iter()
        .map(|gap| {
            format!(
                "{} {} {} retail {} sim {} delta {}",
                gap.faction_code, gap.retail_squad, gap.field, gap.retail, gap.sim, gap.delta
            )
        })
        .collect();
    let mismatch_lines = tech
        .factions
        .iter()
        .flat_map(|faction| faction.tier_slot_mismatches.iter().cloned())
        .collect();
    (
        movement.entities.len(),
        movement.squads.len(),
        movement.turn_plans.len(),
        movement.sim_gaps.len(),
        headline_lines,
        gap_lines,
        mismatch_lines,
    )
}

fn read_rgd(vfs: &Vfs, path: &str) -> Option<RgdFile> {
    let bytes = vfs.read(path).ok()?;
    RgdFile::parse(&bytes).ok()
}

fn race_of(path: &str) -> Option<&'static str> {
    for code in RACES {
        if path.contains(&format!("/races/{code}/")) {
            return Some(code);
        }
    }
    None
}

fn stem_of(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .and_then(|file| file.strip_suffix(".rgd"))
        .unwrap_or(path)
}

fn ref_stem(raw: &str) -> String {
    let file = raw.trim().rsplit(['/', '\\']).next().unwrap_or(raw);
    file.strip_suffix(".rgd")
        .unwrap_or(file)
        .to_ascii_lowercase()
}

fn opt_f64(table: &RgdTable, key: &str) -> Option<f64> {
    table.get(key).and_then(as_f64).map(round6)
}

fn non_empty_string(table: &RgdTable, key: &str) -> Option<String> {
    table
        .get(key)
        .and_then(RgdValue::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| text.to_string())
}

fn str_field(table: &RgdTable, key: &str) -> String {
    non_empty_string(table, key).unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_vfs::discover_coh2_install;
    use std::sync::OnceLock;

    #[test]
    fn refuses_output_inside_the_repo_and_identical_paths() {
        let inside = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("retail-movement-truth.json");
        let outside = crate::research_paths::expand(DEFAULT_MOVEMENT_OUT);
        let err = check_output_paths(&inside, &crate::research_paths::expand(DEFAULT_TECH_OUT)).unwrap_err();
        assert!(
            err.to_string().contains("git repo"),
            "unexpected error: {err}"
        );
        let err = check_output_paths(&outside, &outside).unwrap_err();
        assert!(
            err.to_string().contains("different"),
            "unexpected error: {err}"
        );
    }

    fn steam_docs() -> Option<&'static (MovementDoc, TechDoc)> {
        static DOCS: OnceLock<Option<(MovementDoc, TechDoc)>> = OnceLock::new();
        DOCS.get_or_init(|| {
            let Ok(dir) = discover_coh2_install(None) else {
                eprintln!("skipping movement truth: Company of Heroes 2 install not found");
                return None;
            };
            let vfs = Vfs::mount(&dir, "english").unwrap_or_else(|err| {
                panic!("mount {}: {err}", dir.display());
            });
            Some(
                assemble(&vfs, &dir, "english")
                    .unwrap_or_else(|err| panic!("movement truth extract failed: {err}")),
            )
        })
        .as_ref()
    }

    #[test]
    fn retail_movement_and_tech_match_the_live_archives() {
        let Some((movement, tech)) = steam_docs() else {
            return;
        };
        let t34 = movement
            .entities
            .iter()
            .find(|entity| entity.faction == "soviet" && entity.stem == "t_34_76_mp")
            .unwrap_or_else(|| panic!("missing t_34_76_mp"));
        assert_eq!(t34.speed_max, Some(6.5));
        assert_eq!(t34.rotation_rate, Some(36.0));
        assert_eq!(t34.pass_type.as_deref(), Some("medium_crusher"));
        assert_eq!(t34.turning_behavior_template.as_deref(), Some("tank_i"));
        assert_eq!(t34.can_reverse, Some(true));
        assert_eq!(t34.reverse_speed_max, None);

        let soldier = movement
            .entities
            .iter()
            .find(|entity| entity.faction == "soviet" && entity.stem == "conscript_soldier_mp")
            .unwrap_or_else(|| panic!("missing conscript_soldier_mp"));
        assert_eq!(soldier.speed_max, Some(3.0));
        assert_eq!(soldier.acceleration, Some(-1.0));
        assert!(soldier.acceleration_is_sentinel);

        let conscripts = movement
            .squads
            .iter()
            .find(|squad| squad.faction == "soviet" && squad.stem == "conscript_squad_mp")
            .unwrap_or_else(|| panic!("missing conscript_squad_mp"));
        assert_eq!(conscripts.squad_size, 6.0);
        assert_eq!(conscripts.squad_population_personnel, Some(1.0));
        assert_eq!(conscripts.retreat_speed_modifier, Some(2.0));
        assert_eq!(conscripts.retreat_speed_usage.as_deref(), Some("addition"));
        assert_eq!(
            conscripts.formation_open.as_deref(),
            Some("new_standard_blob")
        );

        let tank_i = movement
            .turn_plans
            .iter()
            .find(|plan| plan.stem == "tank_i")
            .unwrap_or_else(|| panic!("missing tank_i"));
        assert!(tank_i.can_reverse);
        assert!(
            tank_i.steps.iter().any(|step| {
                step.turn_type == "reverse" && step.max_distance_to_try == Some(40.0)
            })
        );

        assert!(movement.entities.len() > 100);
        assert!(movement.squads.len() > 100);
        assert_eq!(tech.factions.len(), 5);
        let soviet = tech
            .factions
            .iter()
            .find(|faction| faction.code == "soviet")
            .unwrap();
        assert_eq!(soviet.starting_resources.manpower, Some(390.0));
        assert!(soviet.starting_buildings.iter().any(|building| {
            building.key == "default_mp"
                && building
                    .starting_squads
                    .iter()
                    .any(|squad| squad == "combat_engineer_squad_mp")
        }));
        assert!(
            soviet
                .production_buildings
                .iter()
                .any(|building| building.stem == "hq_mp" && building.tier == "hq")
        );
        for faction in &tech.factions {
            assert!(
                !faction.production_buildings.is_empty(),
                "{} has no production buildings",
                faction.code
            );
        }
        let okw = tech
            .factions
            .iter()
            .find(|faction| faction.code == "west_german")
            .unwrap();
        assert!(
            okw.tier_slot_mismatches
                .iter()
                .any(|line| line.contains("infantry_support")),
            "missing OKW infantry slot mismatch: {:?}",
            okw.tier_slot_mismatches
        );
        let british = tech
            .factions
            .iter()
            .find(|faction| faction.code == "british")
            .unwrap();
        assert!(!british.emplacements.is_empty() || !british.weapon_racks.is_empty());
        let us = tech
            .factions
            .iter()
            .find(|faction| faction.code == "aef")
            .unwrap();
        assert!(
            us.field_units_not_buildings
                .iter()
                .any(|unit| unit.stem == "lieutenant_squad_mp")
        );
        assert!(
            us.field_units_not_buildings
                .iter()
                .any(|unit| unit.stem == "dodge_wc51_ambulance_mp")
        );
        assert!(!us.weapon_racks.is_empty());
    }
}
