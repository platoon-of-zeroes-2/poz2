//! Per-unit squad kit audit of the live Steam Company of Heroes 2 archives.
//!
//! `poz2 squad-kit-audit` enumerates every playable multiplayer squad POZ2 fields
//! (the retail roster, the commander Tier 4 roster, the core and extended role blueprints,
//! the unit identity table and every call-in squad of the retail commander table), reads
//! each squad's complete retail kit from `AttribArchive.sga` (squad and entity abilities,
//! squad and entity upgrades, construction menus, crew and weapon slots, with UCS names and
//! `coh2ui.gfx` icon checks), spawns the same squad in a headless POZ2 world to read
//! what the live M23 kit exposes (`SimWorld::squad_kit`, `squad_retail_abilities`,
//! `squad_retail_upgrades`, plus the legacy upgrade offers), and diffs the two by exact
//! retail stem, archetype and ui slot.
//!
//! It is the Stage 3 zero-drift gate: the live-install test
//! `zero_drift_across_all_163_playable_squads` fails `cargo test -p poz2-cli` on any extra
//! or missing ability or upgrade, archetype or slot drift, vet-gating hole, wrong mortar
//! barrage cadence or failed high-profile regression check.
//!
//! Barrage numbers come from the ability's `artillery_attack` action (`num_salvo`,
//! `use_hardpoint`) and the hardpoint weapon it fires. The shell interval is an estimate:
//! `fire_aim_time + wind_up + wind_down + cooldown + reload / (reload_frequency + 1)`, the
//! weapon fire cycle; Relic does not store a barrage interval.
//!
//! The JSON report is written outside the git repo only.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use poz2_art::GfxIconAtlas;
use poz2_map::{CoverGrid, Heightfield, MapPoint, ScenarioInfo, ScenarioMap};
use poz2_rgd::{KeyDictionary, RgdFile, UcsTable};
use poz2_sim::abilities::target_priority_toggles;
use poz2_sim::{
    AbilityArchetype, ArmyStatsDb, BuildingTech, COMMANDER_T4_ROSTER, CommanderId, Faction,
    FactionTech, FieldDefenseKind, MatchSetup, RETAIL_DOCTRINE_ABILITIES, RETAIL_ROSTER,
    RetailAbilityView, RetailUpgradeView, SimWorld, SquadRole, SquadUpgrade, UpgradeArchetype,
};
use poz2_vfs::Vfs;
use serde::Serialize;
use serde_json::Value;

/// Default report path: the local audit cache, never the git repo.
pub const DEFAULT_OUT: &str =
    "~/data-home/ai-data/poz2-audit-cache/squad-kit-audit.json";

const SCHEMA: &str = "opencoh2.squad-kit-audit.v2";

const ROLES: [SquadRole; 13] = [
    SquadRole::Pioneer,
    SquadRole::LineInfantry,
    SquadRole::EliteInfantry,
    SquadRole::Sniper,
    SquadRole::ScoutVehicle,
    SquadRole::MachineGun,
    SquadRole::AtGun,
    SquadRole::Mortar,
    SquadRole::Halftrack,
    SquadRole::AssaultGun,
    SquadRole::LightTank,
    SquadRole::TankDestroyer,
    SquadRole::RocketArtillery,
];

const CORE_ROLES: [SquadRole; 5] = [
    SquadRole::Pioneer,
    SquadRole::LineInfantry,
    SquadRole::MachineGun,
    SquadRole::AtGun,
    SquadRole::LightTank,
];

const COMMANDERS: [CommanderId; 15] = [
    CommanderId::GuardMotor,
    CommanderId::ShockRifle,
    CommanderId::CombinedArms,
    CommanderId::FestungArmor,
    CommanderId::FestungSupport,
    CommanderId::JaegerArmor,
    CommanderId::AirborneCompany,
    CommanderId::InfantryCompany,
    CommanderId::ArmorCompany,
    CommanderId::SpecialOperations,
    CommanderId::LuftwaffeGround,
    CommanderId::Breakthrough,
    CommanderId::RoyalArtillery,
    CommanderId::CommandoRegiment,
    CommanderId::RoyalEngineer,
];

const DEFENSE_KINDS: [FieldDefenseKind; 14] = [
    FieldDefenseKind::Sandbags,
    FieldDefenseKind::BarbedWire,
    FieldDefenseKind::LandMine,
    FieldDefenseKind::TankTrap,
    FieldDefenseKind::Bunker,
    FieldDefenseKind::MortarPit,
    FieldDefenseKind::Pak43,
    FieldDefenseKind::SlitTrench,
    FieldDefenseKind::Bofors,
    FieldDefenseKind::SeventeenPounder,
    FieldDefenseKind::TellerMine,
    FieldDefenseKind::SMineField,
    FieldDefenseKind::FuelCache,
    FieldDefenseKind::MunitionsCache,
];

/// Legacy squad upgrades `squad_available_upgrades` can offer (the audit maps each to
/// retail upgrade words; one it cannot map counts as extra).
const SQUAD_UPGRADES: [SquadUpgrade; 14] = [
    SquadUpgrade::SevenMan,
    SquadUpgrade::QuadFifty,
    SquadUpgrade::MineSweeper,
    SquadUpgrade::Flamethrower,
    SquadUpgrade::Ptrs,
    SquadUpgrade::Dp28,
    SquadUpgrade::Mg42Lmg,
    SquadUpgrade::Panzerschreck,
    SquadUpgrade::Bar,
    SquadUpgrade::Bazooka,
    SquadUpgrade::Stg44,
    SquadUpgrade::Bren,
    SquadUpgrade::Piat,
    SquadUpgrade::AmbushCamo,
];

// ---------------------------------------------------------------------------------------------
// Report types
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq)]
pub struct Cost {
    pub manpower: f64,
    pub munition: f64,
    pub fuel: f64,
    pub command: f64,
    pub popcap: f64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct UiPos {
    pub raw: i64,
    pub row: i64,
    pub col: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Requirements {
    pub vet_required: Option<f64>,
    pub player_upgrades: Vec<String>,
    pub squad_upgrades: Vec<String>,
    pub forbidden_upgrades: Vec<String>,
    pub structures: Vec<String>,
    pub slot_items: Vec<String>,
    pub free_slot_size: Option<f64>,
    pub kinds: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BarrageWeapon {
    pub hardpoint: Option<i64>,
    pub stem: String,
    pub name: String,
    pub damage_min: Option<f64>,
    pub damage_max: Option<f64>,
    pub aoe_radius: Option<f64>,
    pub range_min: Option<f64>,
    pub range_max: Option<f64>,
    pub fire_aim_time: Option<f64>,
    pub wind_up: Option<f64>,
    pub wind_down: Option<f64>,
    pub cooldown: Option<f64>,
    pub reload: Option<f64>,
    pub reload_frequency: Option<f64>,
    pub can_burst: bool,
    pub burst_duration: Option<f64>,
    pub burst_rate_of_fire: Option<f64>,
    pub scatter_angle: Option<f64>,
    pub scatter_distance_max: Option<f64>,
    pub scatter_distance_ratio: Option<f64>,
    pub projectile: String,
    /// `fire_aim_time + wind_up + wind_down + cooldown + reload / (reload_frequency + 1)`.
    pub estimated_shell_interval_secs: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BarrageAction {
    pub action: String,
    pub num_salvo: Option<f64>,
    pub use_hardpoint: Option<i64>,
    pub weapon_ref: String,
    pub numbers: BTreeMap<String, f64>,
    pub weapon: Option<BarrageWeapon>,
    /// `num_salvo` times the shots of one burst (1 when the weapon does not burst).
    pub estimated_shells: Option<f64>,
    pub estimated_duration_secs: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AbilityKit {
    pub stem: String,
    pub rgd_path: String,
    pub sources: Vec<String>,
    pub display_name: String,
    pub icon_name: String,
    pub icon_in_gfx: bool,
    pub ui_position: Option<UiPos>,
    pub cost: Cost,
    pub recharge_secs: Option<f64>,
    pub duration_secs: Option<f64>,
    pub range_min: Option<f64>,
    pub range_max: Option<f64>,
    pub vet_required: Option<f64>,
    pub commander_or_upgrade_required: Vec<String>,
    pub requirements: Requirements,
    pub activation: String,
    pub player_visible: bool,
    pub hidden_reason: String,
    pub archetype: String,
    pub barrage_details: Vec<BarrageAction>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpgradeKit {
    pub stem: String,
    pub rgd_path: String,
    pub sources: Vec<String>,
    pub display_name: String,
    pub icon_name: String,
    pub icon_in_gfx: bool,
    pub ui_position: Option<UiPos>,
    pub cost: Cost,
    pub time_seconds: Option<f64>,
    pub slot_item_size: Option<f64>,
    pub slot_items_granted: Vec<String>,
    pub vet_required: Option<f64>,
    pub commander_or_tech_required: Vec<String>,
    pub requirements: Requirements,
    pub player_visible: bool,
    pub archetype: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConstructionKit {
    pub menu: String,
    pub ebp: String,
    pub ebp_path: String,
    pub display_name: String,
    pub icon_name: String,
    pub icon_in_gfx: bool,
    pub ui_position: Option<UiPos>,
    pub cost: Cost,
    pub time_seconds: Option<f64>,
    pub commander_or_tech_required: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoadoutEntity {
    pub ebp: String,
    pub ebp_path: String,
    pub count: f64,
    pub hardpoint_weapons: Vec<String>,
    pub is_team_weapon: bool,
    pub recrew_max_squad_size: Option<f64>,
    pub min_capture_crew_size: Option<f64>,
    pub max_capture_crew_size: Option<f64>,
    pub slot_item_numbers: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CrewAndSlots {
    pub squad_models: f64,
    pub loadout: Vec<LoadoutEntity>,
    pub squad_item_slots: Option<f64>,
    pub can_pick_up_items: Option<bool>,
    pub squad_upgrade_slots: Option<f64>,
    pub recrewable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RetailKit {
    pub abilities: Vec<AbilityKit>,
    pub upgrades: Vec<UpgradeKit>,
    pub constructions: Vec<ConstructionKit>,
    pub crew_and_weapon_slots: CrewAndSlots,
    pub hidden_ability_count: usize,
    pub hidden_upgrade_count: usize,
    /// Upgrades retail lists on a loadout entity's own blueprint (`ebps`
    /// `upgrade_ext/standard_upgrades`) rather than the squad card: the M5 Half-track's
    /// M17 Quad .50 package lives on `m5_halftrack_mp`. They back the legacy upgrade the
    /// sim offers for that vehicle, but the squad's `RetailSquadKit` never carries them.
    pub entity_standard_upgrades: Vec<UpgradeKit>,
}

/// One ability button `SimWorld::squad_retail_abilities` exposes.
#[derive(Debug, Clone, Serialize)]
pub struct SimAbility {
    pub stem: String,
    /// `poz2_sim::AbilityArchetype`.
    pub archetype: String,
    pub label: String,
    pub ui_pos_raw: u32,
    pub passive: bool,
    pub vet_required: u8,
    /// Every kit variant folded into this button (`RetailSquadKit::buttons`).
    pub button_variants: Vec<String>,
    pub shells: u8,
    pub shell_interval_secs: f32,
    /// Lock on a fresh squad of a bare army (empty when usable).
    pub lock_bare: String,
    /// Lock with every doctrine, faction tech and building tech owned.
    pub lock_unlocked: String,
}

/// One upgrade button `SimWorld::squad_retail_upgrades` exposes.
#[derive(Debug, Clone, Serialize)]
pub struct SimUpgrade {
    pub stem: String,
    /// `poz2_sim::UpgradeArchetype`.
    pub archetype: String,
    pub label: String,
    pub ui_pos_raw: u32,
    pub vet_required: u8,
    pub cost_mun: f32,
    pub lock_bare: String,
    pub lock_unlocked: String,
}

/// One row of the live `RetailSquadKit` (`SimWorld::squad_kit`).
#[derive(Debug, Clone, Serialize)]
pub struct KitEntry {
    pub stem: String,
    pub archetype: String,
    pub ui_pos_raw: u32,
    pub passive: bool,
    pub shells: u8,
    pub shell_interval_secs: f32,
}

/// A commander squad upgrade `commander_unlocked_squad_upgrades` offers.
#[derive(Debug, Clone, Serialize)]
pub struct SimCommanderUpgrade {
    pub id: String,
    pub label: String,
    pub retail_stem: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SimBarrage {
    pub name: String,
    pub shells: u32,
    pub first_delay_secs: f32,
    pub interval_secs: f32,
    pub range: f32,
    pub recharge_secs: f32,
    pub cost_mun: f32,
    pub damage: f32,
    pub radius: f32,
    pub scatter: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SimKit {
    pub spawned: bool,
    pub blueprint_source: String,
    pub display_name: String,
    pub role: String,
    pub models: u32,
    pub weapon_slots_max: u8,
    /// `SimWorld::squad_kit` returned the squad's `RetailSquadKit`.
    pub live_kit: bool,
    pub kit_sbps: String,
    pub kit_abilities: Vec<KitEntry>,
    pub kit_upgrades: Vec<KitEntry>,
    /// Kit upgrades the sim hides on purpose for this squad as spawned (Milestone 35: a
    /// weapon package the squad already carries, or a single-weapon replacement offered
    /// only after a drop).
    pub hidden_upgrades: Vec<String>,
    /// `squad_retail_abilities` buttons (bare and unlocked worlds merged by stem).
    pub abilities: Vec<SimAbility>,
    /// `squad_retail_upgrades` buttons.
    pub upgrades: Vec<SimUpgrade>,
    /// Legacy `SquadUpgrade`s `squad_available_upgrades` still offers (unlocked world).
    pub legacy_upgrades: Vec<String>,
    pub commander_upgrades: Vec<SimCommanderUpgrade>,
    pub gating_violations: Vec<String>,
    pub constructions: Vec<String>,
    /// `poz2_sim::barrage_spec`: what the squad's barrage command fires.
    pub barrage: Option<SimBarrage>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiffEntry {
    pub archetype: String,
    pub stem: String,
    pub name: String,
    pub active: bool,
    pub gate: String,
    pub note: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SquadDiff {
    pub matched_abilities: Vec<String>,
    pub matched_upgrades: Vec<String>,
    pub missing_abilities: Vec<DiffEntry>,
    pub extra_abilities: Vec<DiffEntry>,
    pub missing_upgrades: Vec<DiffEntry>,
    pub extra_upgrades: Vec<DiffEntry>,
    /// Matched stems whose archetype, ui slot or passive flag differs from retail.
    pub drift: Vec<String>,
    pub retail_construction_count: usize,
    pub sim_construction_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SquadKitRecord {
    pub sbps: String,
    pub sbps_path: String,
    pub faction: String,
    pub sources: Vec<String>,
    pub display_name: String,
    pub pbgid: Option<i64>,
    pub icon_name: String,
    pub icon_in_gfx: bool,
    pub retail: RetailKit,
    pub poz2: SimKit,
    pub diff: SquadDiff,
}

#[derive(Debug, Clone, Serialize)]
pub struct ArchetypeGroup {
    pub archetype: String,
    pub kind: String,
    pub missing_count: usize,
    pub squads: Vec<String>,
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MortarBarrageRow {
    pub ability: String,
    pub name: String,
    pub archetype: String,
    pub activation: String,
    pub vet_required: Option<f64>,
    pub gated_by: Vec<String>,
    pub munitions: f64,
    pub recharge_secs: Option<f64>,
    pub range_max: Option<f64>,
    pub range_min: Option<f64>,
    pub num_salvo: Option<f64>,
    pub estimated_shells: Option<f64>,
    pub estimated_shell_interval_secs: Option<f64>,
    pub estimated_duration_secs: Option<f64>,
    pub weapon: String,
    pub scatter_angle: Option<f64>,
    pub scatter_distance_max: Option<f64>,
    pub aoe_radius: Option<f64>,
    pub damage_max: Option<f64>,
    pub in_poz2: bool,
}

/// One HE barrage of a mortar's live `RetailSquadKit`.
#[derive(Debug, Clone, Serialize)]
pub struct LiveKitBarrage {
    pub stem: String,
    pub archetype: String,
    pub shells: u8,
    pub shell_interval_secs: f32,
    pub retail_shells: Option<f64>,
    pub retail_shell_interval_secs: Option<f64>,
    pub exposed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MortarUnit {
    pub sbps: String,
    pub faction: String,
    pub name: String,
    /// Label in [`GATED_MORTARS`], empty when the cadence is not hard-gated.
    pub gated_as: String,
    pub retail: Vec<MortarBarrageRow>,
    pub live_kit_barrages: Vec<LiveKitBarrage>,
    pub cadence_violations: Vec<String>,
    pub poz2_barrage: Option<SimBarrage>,
    pub poz2_abilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegressionCheck {
    pub name: String,
    pub sbps: String,
    pub passed: bool,
    pub detail: String,
}

/// Gate numbers: everything but the counts of retail rows must be zero.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub squads_audited: usize,
    pub squads_by_faction: BTreeMap<String, usize>,
    pub squads_spawned_in_sim: usize,
    pub squads_with_live_kit: usize,
    pub retail_visible_abilities: usize,
    pub retail_hidden_abilities: usize,
    pub retail_visible_upgrades: usize,
    pub retail_constructions: usize,
    pub exposed_ability_buttons: usize,
    pub exposed_upgrades: usize,
    pub matched_abilities: usize,
    pub matched_upgrades: usize,
    pub extra_abilities: usize,
    pub extra_upgrades: usize,
    pub missing_active_abilities: usize,
    pub missing_passive_abilities: usize,
    pub missing_upgrades: usize,
    pub archetype_or_slot_drift: usize,
    pub gating_violations: usize,
    pub missing_ability_archetypes: usize,
    pub missing_upgrade_archetypes: usize,
    pub mortars_gated: usize,
    pub mortar_cadence_violations: usize,
    pub regression_checks: usize,
    pub regression_failures: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SquadKitAudit {
    pub schema: String,
    pub install_dir: String,
    pub locale: String,
    pub gfx_parsed: bool,
    pub ucs_loaded: bool,
    pub summary: Summary,
    pub missing_by_archetype: Vec<ArchetypeGroup>,
    pub extra_by_archetype: Vec<ArchetypeGroup>,
    pub mortars: Vec<MortarUnit>,
    pub regressions: Vec<RegressionCheck>,
    pub squads: Vec<SquadKitRecord>,
    pub notes: Vec<String>,
}

#[derive(Debug)]
pub struct ExportSummary {
    pub out_path: PathBuf,
    pub bytes: u64,
    pub elapsed_ms: u128,
    pub audit: SquadKitAudit,
}

// ---------------------------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------------------------

/// Run the audit and write it. Refuses any output path inside the git repo before reading.
pub fn export_squad_kit_audit(
    vfs: &Vfs,
    install_dir: &Path,
    locale: &str,
    out: &Path,
) -> Result<ExportSummary> {
    let started = Instant::now();
    ensure_output_outside_repo(out)?;
    let audit = run_squad_kit_audit(vfs, install_dir, locale)?;
    let bytes = write_json(out, &audit)?;
    Ok(ExportSummary {
        out_path: out.to_path_buf(),
        bytes,
        elapsed_ms: started.elapsed().as_millis(),
        audit,
    })
}

pub fn run_squad_kit_audit(vfs: &Vfs, install_dir: &Path, locale: &str) -> Result<SquadKitAudit> {
    let mut ctx = Ctx::new(vfs, install_dir, locale);
    if ctx.rgd_count == 0 {
        bail!("no attrib/*.rgd files mounted; is AttribArchive.sga present?");
    }
    let stats = ArmyStatsDb::load_from_vfs(vfs);
    let targets = enumerate_targets(&stats);
    let mut probe = SimProbe::new(&stats);

    let mut squads = Vec::new();
    for target in &targets {
        let Some(record) = audit_squad(&mut ctx, &mut probe, &stats, target) else {
            continue;
        };
        squads.push(record);
    }
    squads.sort_by(|a, b| {
        faction_ord(&a.faction)
            .cmp(&faction_ord(&b.faction))
            .then(a.sbps.cmp(&b.sbps))
    });

    let missing_by_archetype = group_by_archetype(&squads, true);
    let extra_by_archetype = group_by_archetype(&squads, false);
    let mortars = mortar_breakdown(&squads);
    let mut regressions = regression_checks(&squads);
    // Milestone 25: the engineer constructions POZ2 builds match every builder's live
    // `squad_engineer_ext` menu (blueprints, prices, build times, icons, menu slots).
    regressions.extend(engineer_construction_checks(
        &squads,
        &audited_constructions(),
    ));
    let summary = summarize(&squads, &missing_by_archetype, &mortars, &regressions);
    Ok(SquadKitAudit {
        schema: SCHEMA.to_string(),
        install_dir: install_dir.display().to_string(),
        locale: locale.to_string(),
        gfx_parsed: ctx.gfx.is_some(),
        ucs_loaded: ctx.ucs.is_some(),
        summary,
        missing_by_archetype,
        extra_by_archetype,
        mortars,
        regressions,
        squads,
        notes: notes(),
    })
}

/// Every playable multiplayer squad the audit covers, with the blueprint this build fields
/// for it: `(army, retail squad stem, blueprint)`.
pub(crate) fn playable_blueprints(
    stats: &ArmyStatsDb,
) -> Vec<(Faction, String, poz2_sim::UnitBlueprintStats)> {
    enumerate_targets(stats)
        .into_iter()
        .filter_map(|t| {
            let path = t.path_hint.clone().unwrap_or_default();
            let (bp, _) = blueprint_for(stats, &t, &path);
            Some((t.faction, t.stem, bp?))
        })
        .collect()
}

fn notes() -> Vec<String> {
    vec![
        "Retail kits read live from AttribArchive.sga: sbps squad_ability_ext / squad_upgrade_ext / squad_engineer_ext / squad_item_slot_ext plus every squad_loadout_ext entity's ability_ext / upgrade_ext / recrewable_ext / combat_ext.".into(),
        "player_visible = the ability or upgrade has a ui_info icon_name and a UCS screen_name; nameless passives stay visible only when they are camouflage or ambush. Single-player and Theater of War rows are hidden. Hidden rows are counted, not listed.".into(),
        "POZ2 kits come from spawning each squad in a headless SimWorld built on ArmyStatsDb::load_from_vfs, twice: a bare army, and an army holding every doctrine unlock, faction tech and building tech. The audit reads SimWorld::squad_kit (the live M23 RetailSquadKit), squad_retail_abilities, squad_retail_upgrades, and the legacy squad_available_upgrades / commander_unlocked_squad_upgrades offers.".into(),
        "Diff is by exact retail stem. Missing: a player-visible retail ability or upgrade absent from the live kit, or in the kit but not reachable on the card (an ability counts as reachable when it is a button's current pick or one of the button's folded variants). Extra: a kit row, card button or legacy/commander upgrade offer with no player-visible retail stem on that squad.".into(),
        "Drift: a matched stem whose sim archetype (AbilityArchetype::from_audit / UpgradeArchetype::from_audit of the retail classification), ui_position or passive flag differs from the retail read.".into(),
        "Gating: a veterancy-gated button must be locked on a fresh (vet 0) squad.".into(),
        "Mortar cadence: every HE / delayed-fuse barrage of the gated mortars must fire 3..=6 shells at least 3.5 s apart, match the retail artillery_attack salvo and fire-cycle interval to 0.01, be on the card, and poz2_sim::barrage_spec must obey the same bounds. The shell interval is the barrage weapon's fire cycle (Relic stores no barrage interval) or the action's explicit time_range_between_shells.".into(),
    ]
}

// ---------------------------------------------------------------------------------------------
// Targets
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Target {
    faction: Faction,
    stem: String,
    path_hint: Option<String>,
    sources: BTreeSet<String>,
}

fn enumerate_targets(stats: &ArmyStatsDb) -> Vec<Target> {
    let mut by_stem: BTreeMap<String, Target> = BTreeMap::new();
    let mut add = |faction: Faction, stem: &str, path: Option<&str>, source: String| {
        if stem.is_empty() {
            return;
        }
        let entry = by_stem.entry(stem.to_string()).or_insert_with(|| Target {
            faction,
            stem: stem.to_string(),
            path_hint: None,
            sources: BTreeSet::new(),
        });
        if entry.path_hint.is_none() {
            entry.path_hint = path.map(str::to_string);
        }
        entry.sources.insert(source);
    };
    for unit in RETAIL_ROSTER {
        add(
            unit.faction,
            unit.sbps,
            Some(unit.sbps_path),
            "retail_roster".into(),
        );
    }
    for unit in COMMANDER_T4_ROSTER {
        add(
            unit.faction,
            unit.sbps,
            Some(unit.sbps_path),
            "commander_t4_roster".into(),
        );
    }
    for faction in Faction::all() {
        for role in ROLES {
            let core = CORE_ROLES.contains(&role);
            if !core && poz2_sim::stats::extended_roster_sbps(faction, role).is_none() {
                continue;
            }
            let bp = stats.get_for_faction(faction, role);
            let stem = if bp.retail_squad.is_empty() {
                poz2_sim::stats::extended_roster_sbps(faction, role).unwrap_or("")
            } else {
                bp.retail_squad.as_str()
            };
            add(faction, stem, None, format!("core_role:{role:?}"));
        }
        let heavy = stats.heavy_tank_for_faction(faction);
        add(faction, &heavy.retail_squad, None, "heavy_tank".into());
    }
    for unit in poz2_sim::protocol::RETAIL_UNIT_IDENTITIES {
        add(unit.faction, unit.sbps, None, "unit_identity".into());
    }
    for ability in RETAIL_DOCTRINE_ABILITIES {
        let Some(faction) = faction_of_path(ability.rgd_path) else {
            continue;
        };
        for path in ability.squads {
            add(
                faction,
                stem_of(path),
                Some(path),
                format!("doctrine:{}", ability.name),
            );
        }
    }
    by_stem.into_values().collect()
}

// ---------------------------------------------------------------------------------------------
// Archive context
// ---------------------------------------------------------------------------------------------

struct Ctx<'a> {
    vfs: &'a Vfs,
    dict: KeyDictionary,
    ucs: Option<UcsTable>,
    gfx: Option<GfxIconAtlas>,
    by_stem: HashMap<String, Vec<String>>,
    rgd_count: usize,
    cache: HashMap<String, Option<Rc<Value>>>,
}

impl<'a> Ctx<'a> {
    fn new(vfs: &'a Vfs, install_dir: &Path, locale: &str) -> Self {
        let mut by_stem: HashMap<String, Vec<String>> = HashMap::new();
        let mut rgd_count = 0;
        for entry in vfs.iter() {
            let path = &entry.vfs_path;
            if path.starts_with("attrib/") && path.ends_with(".rgd") {
                rgd_count += 1;
                by_stem
                    .entry(stem_of(path).to_string())
                    .or_default()
                    .push(path.clone());
            }
        }
        for paths in by_stem.values_mut() {
            paths.sort();
        }
        Self {
            vfs,
            dict: KeyDictionary::from_coh2_dir(install_dir),
            ucs: UcsTable::load_from_coh2_dir(install_dir, locale).ok(),
            gfx: GfxIconAtlas::parse_from_vfs(vfs),
            by_stem,
            rgd_count,
            cache: HashMap::new(),
        }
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

    /// Best `attrib/<kind>/…/<stem>.rgd`: no AI / campaign copies, the faction's own folder first.
    fn resolve(&self, kind: &str, stem: &str, faction: Option<&str>) -> Option<String> {
        let prefix = format!("attrib/{kind}/");
        self.by_stem
            .get(stem)?
            .iter()
            .filter(|p| p.starts_with(&prefix))
            .min_by_key(|p| {
                let off = faction.is_some_and(|f| faction_code_of_path(p) != Some(f));
                (u8::from(is_noise(p)), u8::from(off), p.len())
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

    fn loc(&self, value: Option<&Value>) -> String {
        let id = match value {
            Some(Value::Number(n)) => n.as_f64().map(|f| f as i64),
            Some(Value::String(s)) => s.trim().trim_start_matches('$').parse::<i64>().ok(),
            _ => None,
        };
        match (id, &self.ucs) {
            (Some(id), Some(ucs)) if id > 0 => ucs
                .get(id as i32)
                .map(|t| t.trim().to_string())
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    fn icon_in_gfx(&self, name: &str) -> bool {
        !name.is_empty()
            && self.gfx.as_ref().is_some_and(|atlas| {
                atlas.has_icon(name)
                    || atlas.sub_image_size(name).is_some()
                    || atlas.sprite_layout(name).is_some()
                    || atlas.has_icon(&name.to_ascii_lowercase())
            })
    }
}

// ---------------------------------------------------------------------------------------------
// Retail extraction
// ---------------------------------------------------------------------------------------------

struct EntityInfo {
    stem: String,
    hardpoints: Vec<String>,
    is_vehicle_like: bool,
}

fn audit_squad(
    ctx: &mut Ctx<'_>,
    probe: &mut SimProbe,
    stats: &ArmyStatsDb,
    target: &Target,
) -> Option<SquadKitRecord> {
    let fcode = faction_code(target.faction);
    let sbps_path = target
        .path_hint
        .clone()
        .filter(|p| ctx.vfs.get(p).is_some())
        .or_else(|| ctx.resolve("sbps", &target.stem, Some(fcode)))?;
    let doc = ctx.doc(&sbps_path)?;
    let ui = find_info(doc.get("squad_ui_ext").unwrap_or(&Value::Null)).cloned();
    let ui = ui.unwrap_or(Value::Null);
    let display_name = ctx.loc(ui.get("screen_name"));
    let icon_name = text(&ui, "icon_name");
    let unit_types = squad_types(&doc);
    let is_vehicle_squad = unit_types.iter().any(|t| is_vehicle_type(t));

    // Loadout entities.
    let mut loadout = Vec::new();
    let mut entities = Vec::new();
    let mut squad_models = 0.0;
    for (ebp, count) in loadout_of(&doc) {
        squad_models += count;
        let Some((epath, edoc)) = ctx.doc_for("ebps", &ebp, Some(fcode)) else {
            continue;
        };
        let hardpoints = hardpoint_weapons(&edoc);
        let is_team_weapon = edoc.get("team_weapon_ext").is_some();
        let recrew = recrew_info(&edoc, fcode);
        let mut slot_numbers = BTreeMap::new();
        if let Some(slot) = edoc.get("slot_item_ext") {
            for (k, v) in scalars(slot) {
                slot_numbers.insert(k, v);
            }
        }
        let types = entity_types(&edoc);
        let is_vehicle_like = is_vehicle_squad || types.iter().any(|t| is_vehicle_type(t));
        loadout.push(LoadoutEntity {
            ebp: ebp.clone(),
            ebp_path: epath.clone(),
            count,
            hardpoint_weapons: hardpoints.clone(),
            is_team_weapon,
            recrew_max_squad_size: recrew.0,
            min_capture_crew_size: recrew.1,
            max_capture_crew_size: recrew.2,
            slot_item_numbers: slot_numbers,
        });
        entities.push((
            EntityInfo {
                stem: ebp,
                hardpoints,
                is_vehicle_like,
            },
            edoc,
        ));
    }

    // Abilities: squad first, then each entity.
    let mut ability_sources: Vec<(String, String, Option<usize>)> = Vec::new();
    for stem in list_strings(at(&doc, "squad_ability_ext/abilities")) {
        ability_sources.push((stem, "squad".into(), None));
    }
    for (i, (info, edoc)) in entities.iter().enumerate() {
        for stem in list_strings(at(edoc, "ability_ext/abilities")) {
            ability_sources.push((stem, format!("entity:{}", info.stem), Some(i)));
        }
    }
    let mut abilities: Vec<AbilityKit> = Vec::new();
    for (stem, source, entity_index) in ability_sources {
        if let Some(existing) = abilities.iter_mut().find(|a| a.stem == stem) {
            if !existing.sources.contains(&source) {
                existing.sources.push(source);
            }
            continue;
        }
        let ents: Vec<&EntityInfo> = entities.iter().map(|(e, _)| e).collect();
        if let Some(kit) = ability_kit(
            ctx,
            &stem,
            fcode,
            &source,
            entity_index,
            &ents,
            is_vehicle_squad,
        ) {
            abilities.push(kit);
        }
    }

    // Upgrades: squad, then entities.
    let mut upgrade_sources: Vec<(String, String)> = Vec::new();
    for stem in list_strings(at(&doc, "squad_upgrade_ext/upgrades")) {
        upgrade_sources.push((stem, "squad".into()));
    }
    for (info, edoc) in &entities {
        for stem in list_strings(at(edoc, "upgrade_ext/upgrades")) {
            upgrade_sources.push((stem, format!("entity:{}", info.stem)));
        }
    }
    let mut upgrades: Vec<UpgradeKit> = Vec::new();
    for (stem, source) in upgrade_sources {
        if let Some(existing) = upgrades.iter_mut().find(|u| u.stem == stem) {
            if !existing.sources.contains(&source) {
                existing.sources.push(source);
            }
            continue;
        }
        if let Some(kit) = upgrade_kit(ctx, &stem, fcode, &source) {
            upgrades.push(kit);
        }
    }

    // Entity-blueprint standard upgrades (vehicle packages bought on the entity card).
    let mut entity_standard_upgrades: Vec<UpgradeKit> = Vec::new();
    for (info, edoc) in &entities {
        for stem in list_strings(at(edoc, "upgrade_ext/standard_upgrades")) {
            let source = format!("entity_standard:{}", info.stem);
            if upgrades.iter().any(|u| u.stem == stem) {
                continue;
            }
            if let Some(existing) = entity_standard_upgrades.iter_mut().find(|u| u.stem == stem) {
                if !existing.sources.contains(&source) {
                    existing.sources.push(source);
                }
                continue;
            }
            if let Some(kit) = upgrade_kit(ctx, &stem, fcode, &source) {
                entity_standard_upgrades.push(kit);
            }
        }
    }

    let constructions = construction_kits(ctx, &doc, fcode);
    let crew = CrewAndSlots {
        squad_models,
        squad_item_slots: num(&doc, "squad_item_slot_ext/num_slots"),
        can_pick_up_items: at(&doc, "squad_item_slot_ext/can_pick_up").and_then(Value::as_bool),
        squad_upgrade_slots: num(&doc, "squad_upgrade_ext/number_of_slots"),
        recrewable: loadout.iter().any(|l| l.recrew_max_squad_size.is_some()),
        loadout,
    };

    // Retail's kv-8_mp blueprint carries an orphan German Hull Down disable toggle
    // with no matching enable ability; POZ2 intentionally removes Hull Down from KV-8.
    if target.stem == "kv-8_mp" {
        for a in &mut abilities {
            if a.stem == "german_hulldown_disable" {
                a.player_visible = false;
            }
        }
    }

    // The leFH 18 leaves its rank 5 Direct Fire off, on purpose.
    abilities.retain(|a| a.stem != target_priority_toggles::LEFH_DIRECT_FIRE);

    // The Jagdpanzer IV's and Jagdtiger's Free Fire toggle is worded as the Prioritize Vehicles
    // button of the other OKW tanks, on purpose.
    for a in &mut abilities {
        a.stem = target_priority_toggles::worded_for(target.stem.as_str(), &a.stem).to_string();
    }

    sort_by_position(&mut abilities, |a| (a.ui_position, a.stem.clone()));
    sort_by_position(&mut upgrades, |u| (u.ui_position, u.stem.clone()));
    let hidden_ability_count = abilities.iter().filter(|a| !a.player_visible).count();
    let hidden_upgrade_count = upgrades.iter().filter(|u| !u.player_visible).count();
    let retail = RetailKit {
        abilities,
        upgrades,
        constructions,
        crew_and_weapon_slots: crew,
        hidden_ability_count,
        hidden_upgrade_count,
        entity_standard_upgrades,
    };

    let sim = probe.kit(stats, target, &sbps_path);
    let diff = diff_kits(&retail, &sim);
    Some(SquadKitRecord {
        sbps: target.stem.clone(),
        sbps_path,
        faction: fcode.to_string(),
        sources: target.sources.iter().cloned().collect(),
        display_name,
        pbgid: doc.get("pbgid").and_then(Value::as_i64),
        icon_in_gfx: ctx.icon_in_gfx(&icon_name),
        icon_name,
        retail,
        poz2: sim,
        diff,
    })
}

fn sort_by_position<T, F: Fn(&T) -> (Option<UiPos>, String)>(items: &mut [T], key: F) {
    items.sort_by(|a, b| {
        let (pa, sa) = key(a);
        let (pb, sb) = key(b);
        let ra = pa.map(|p| p.raw).unwrap_or(i64::MAX);
        let rb = pb.map(|p| p.raw).unwrap_or(i64::MAX);
        ra.cmp(&rb).then(sa.cmp(&sb))
    });
}

#[allow(clippy::too_many_arguments)]
fn ability_kit(
    ctx: &mut Ctx<'_>,
    stem: &str,
    fcode: &str,
    source: &str,
    entity_index: Option<usize>,
    entities: &[&EntityInfo],
    is_vehicle_squad: bool,
) -> Option<AbilityKit> {
    let (path, doc) = ctx.doc_for("abilities", stem, Some(fcode))?;
    let bag = doc.get("ability_bag").cloned().unwrap_or(Value::Null);
    let ui = bag.get("ui_info").cloned().unwrap_or(Value::Null);
    let display_name = ctx.loc(ui.get("screen_name"));
    let icon_name = text(&ui, "icon_name");
    let lname = display_name.to_ascii_lowercase();
    let activation = match text(&bag, "activation").as_str() {
        "always_on" => "passive".to_string(),
        _ if lname.starts_with("(passive")
            || stem.ends_with("_ui_mp")
            || stem.contains("_icon_")
            || (stem.starts_with("elite_") && lname.contains("experts")) =>
        {
            "passive".to_string()
        }
        "" => "unknown".to_string(),
        other => other.to_string(),
    };
    let mut reqs = Requirements::default();
    if let Some(r) = bag.get("requirements") {
        walk_requirements(r, false, &mut reqs);
    }
    finish_requirements(&mut reqs);

    // Barrage actions.
    let mut barrage = Vec::new();
    if let Some(actions) = bag.get("action_list") {
        collect_barrage_actions(actions, &mut barrage);
    }
    let caster: Vec<&EntityInfo> = match entity_index {
        Some(i) => entities.get(i).copied().into_iter().collect(),
        None => entities.to_vec(),
    };
    for action in &mut barrage {
        let weapon_stem = if !action.weapon_ref.is_empty() {
            Some(action.weapon_ref.clone())
        } else {
            action.use_hardpoint.and_then(|hp| {
                caster.iter().find_map(|e| {
                    usize::try_from(hp - 1)
                        .ok()
                        .and_then(|i| e.hardpoints.get(i))
                        .cloned()
                })
            })
        };
        if let Some(ws) = weapon_stem {
            action.weapon = barrage_weapon(ctx, &ws, fcode, action.use_hardpoint);
        }
        let explicit_interval = match (
            action.numbers.get("time_range_between_shells_min"),
            action.numbers.get("time_range_between_shells_max"),
        ) {
            (Some(a), Some(b)) => Some(round3((a + b) / 2.0)),
            (Some(a), None) | (None, Some(a)) => Some(*a),
            _ => None,
        };
        if let (Some(i), Some(w)) = (explicit_interval, action.weapon.as_mut()) {
            w.estimated_shell_interval_secs = Some(i);
        }
        if let (Some(salvo), Some(w)) = (action.num_salvo, &action.weapon) {
            let per_salvo = if w.can_burst {
                let shots = w.burst_duration.unwrap_or(0.0) * w.burst_rate_of_fire.unwrap_or(0.0);
                shots.round().max(1.0)
            } else {
                1.0
            };
            action.estimated_shells = Some(round3(salvo * per_salvo));
            action.estimated_duration_secs =
                w.estimated_shell_interval_secs.map(|i| round3(i * salvo));
        } else if let Some(salvo) = action.num_salvo {
            action.estimated_shells = Some(salvo);
        }
    }
    let is_barrage = barrage
        .iter()
        .any(|a| a.num_salvo.is_some() || a.action.contains("artillery"));

    let name_known = !display_name.is_empty();
    let icon_known = !icon_name.is_empty();
    let key = format!("{stem} {display_name}").to_ascii_lowercase();
    let camo_like = ["camo", "ambush", "infiltrat", "stealth"]
        .iter()
        .any(|w| key.contains(w))
        && !key.contains("deep_snow");
    let sp_only = stem.ends_with("_sp")
        || reqs.player_upgrades.iter().any(|u| {
            u.contains("theatre_of_war") || u.contains("theater_of_war") || u.ends_with("_sp")
        });
    let (player_visible, hidden_reason) = if sp_only {
        (false, "single-player / Theater of War gate".to_string())
    } else if (name_known && icon_known) || (activation == "passive" && camo_like) {
        (true, String::new())
    } else if !icon_known && !name_known {
        (false, "no ui icon and no screen_name".to_string())
    } else if !icon_known {
        (false, "no ui icon".to_string())
    } else {
        (false, "no screen_name".to_string())
    };
    let is_vehicle_caster = caster.iter().any(|e| e.is_vehicle_like) || is_vehicle_squad;
    let archetype = classify_ability(&key, &activation, is_barrage, is_vehicle_caster);
    let range_max = num(&bag, "range").filter(|r| *r > 0.0);
    let range_min = barrage
        .iter()
        .filter_map(|b| b.weapon.as_ref().and_then(|w| w.range_min))
        .next();
    let mut gated: Vec<String> = reqs.player_upgrades.clone();
    for u in &reqs.squad_upgrades {
        push_unique(&mut gated, format!("squad_upgrade:{u}"));
    }
    for s in &reqs.structures {
        push_unique(&mut gated, format!("structure:{s}"));
    }
    Some(AbilityKit {
        stem: stem.to_string(),
        rgd_path: path,
        sources: vec![source.to_string()],
        icon_in_gfx: ctx.icon_in_gfx(&icon_name),
        display_name,
        icon_name,
        ui_position: ui_pos(bag.get("ui_position")),
        cost: cost_of(bag.get("cost")),
        recharge_secs: num(&bag, "recharge_time"),
        duration_secs: num(&bag, "duration_time").filter(|d| *d >= 0.0),
        range_min,
        range_max,
        vet_required: reqs.vet_required,
        commander_or_upgrade_required: gated,
        requirements: reqs,
        activation,
        player_visible,
        hidden_reason,
        archetype: archetype.to_string(),
        barrage_details: barrage,
    })
}

fn collect_barrage_actions(value: &Value, out: &mut Vec<BarrageAction>) {
    match value {
        Value::Object(map) => {
            let refname = map
                .get("$REF")
                .and_then(Value::as_str)
                .map(ref_stem)
                .unwrap_or_default();
            let has_salvo = map.contains_key("num_salvo");
            if has_salvo || refname.contains("artillery") {
                let mut numbers = BTreeMap::new();
                for (k, v) in map {
                    if let Some(f) = v.as_f64()
                        && k != "id"
                    {
                        numbers.insert(k.clone(), round3(f));
                    }
                }
                let weapon_ref = ["weapon", "weapon_name", "weapon_blueprint"]
                    .iter()
                    .find_map(|k| map.get(*k).and_then(Value::as_str))
                    .map(ref_stem)
                    .unwrap_or_default();
                out.push(BarrageAction {
                    action: refname,
                    num_salvo: map.get("num_salvo").and_then(Value::as_f64).map(round3),
                    use_hardpoint: map
                        .get("use_hardpoint")
                        .and_then(Value::as_f64)
                        .map(|f| f as i64)
                        .filter(|h| *h > 0),
                    weapon_ref,
                    numbers,
                    weapon: None,
                    estimated_shells: None,
                    estimated_duration_secs: None,
                });
            }
            for child in map.values() {
                collect_barrage_actions(child, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|i| collect_barrage_actions(i, out)),
        _ => {}
    }
}

fn barrage_weapon(
    ctx: &mut Ctx<'_>,
    stem: &str,
    fcode: &str,
    hardpoint: Option<i64>,
) -> Option<BarrageWeapon> {
    let (_, doc) = ctx.doc_for("weapon", stem, Some(fcode))?;
    let bag = doc.get("weapon_bag")?;
    let avg = |path_min: &str, path_max: &str| -> Option<f64> {
        match (num(bag, path_min), num(bag, path_max)) {
            (Some(a), Some(b)) => Some((a + b) / 2.0),
            (Some(a), None) | (None, Some(a)) => Some(a),
            _ => None,
        }
    };
    let aim = avg("aim/fire_aim_time/min", "aim/fire_aim_time/max");
    let wind_up = num(bag, "fire/wind_up");
    let wind_down = num(bag, "fire/wind_down");
    let cooldown = avg("cooldown/duration/min", "cooldown/duration/max");
    let reload = avg("reload/duration/min", "reload/duration/max");
    let freq = avg("reload/frequency/min", "reload/frequency/max");
    let can_burst = at(bag, "burst/can_burst")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let burst_duration = avg("burst/duration/min", "burst/duration/max");
    let burst_rof = avg("burst/rate_of_fire/min", "burst/rate_of_fire/max");
    let interval = {
        let parts = [aim, wind_up, wind_down];
        if parts.iter().all(Option::is_none) && cooldown.is_none() && reload.is_none() {
            None
        } else {
            let mut sum: f64 = parts.iter().flatten().sum();
            let cooldown = cooldown.unwrap_or(0.0);
            let clip = freq.unwrap_or(0.0).max(0.0).round() + 1.0;
            sum += match reload.filter(|r| *r > 0.0) {
                Some(r) => (cooldown * (clip - 1.0) + r) / clip,
                None => cooldown,
            };
            if can_burst {
                sum += burst_duration.unwrap_or(0.0);
            }
            Some(round3(sum))
        }
    };
    Some(BarrageWeapon {
        hardpoint,
        stem: stem.to_string(),
        name: text(bag, "name"),
        damage_min: num(bag, "damage/min"),
        damage_max: num(bag, "damage/max"),
        aoe_radius: num(bag, "area_effect/area_info/radius"),
        range_min: num(bag, "range/min"),
        range_max: num(bag, "range/max"),
        fire_aim_time: aim.map(round3),
        wind_up,
        wind_down,
        cooldown: cooldown.map(round3),
        reload: reload.map(round3),
        reload_frequency: freq.map(round3),
        can_burst,
        burst_duration: burst_duration.map(round3),
        burst_rate_of_fire: burst_rof.map(round3),
        scatter_angle: num(bag, "scatter/angle_scatter"),
        scatter_distance_max: num(bag, "scatter/distance_scatter_max"),
        scatter_distance_ratio: num(bag, "scatter/distance_scatter_ratio"),
        projectile: ref_stem(&text(bag, "projectile/projectile")),
        estimated_shell_interval_secs: interval,
    })
}

fn upgrade_kit(ctx: &mut Ctx<'_>, stem: &str, fcode: &str, source: &str) -> Option<UpgradeKit> {
    let (path, doc) = ctx.doc_for("upgrade", stem, Some(fcode))?;
    let bag = doc.get("upgrade_bag").cloned().unwrap_or(Value::Null);
    let ui = bag.get("ui_info").cloned().unwrap_or(Value::Null);
    let display_name = ctx.loc(ui.get("screen_name"));
    let icon_name = text(&ui, "icon_name");
    let mut reqs = Requirements::default();
    if let Some(r) = bag.get("requirements") {
        walk_requirements(r, false, &mut reqs);
    }
    finish_requirements(&mut reqs);
    let mut granted = Vec::new();
    if let Some(actions) = bag.get("actions") {
        for item in deep_strings(actions, "slot_item") {
            push_unique(&mut granted, item);
        }
    }
    let mut gated: Vec<String> = reqs.player_upgrades.clone();
    for s in &reqs.structures {
        push_unique(&mut gated, format!("structure:{s}"));
    }
    for u in &reqs.squad_upgrades {
        push_unique(&mut gated, format!("squad_upgrade:{u}"));
    }
    let player_visible = !display_name.is_empty() && !icon_name.is_empty();
    // A package that hands out a mine detector is a minesweeper, whatever its name says
    // (the Assault Pioneers' Support Package, BUG-342).
    let key = if granted.iter().any(|g| g.contains("minesweeper")) {
        "minesweeper".to_string()
    } else {
        format!("{stem} {display_name}").to_ascii_lowercase()
    };
    Some(UpgradeKit {
        stem: stem.to_string(),
        rgd_path: path,
        sources: vec![source.to_string()],
        icon_in_gfx: ctx.icon_in_gfx(&icon_name),
        archetype: classify_upgrade(&key).to_string(),
        display_name,
        icon_name,
        ui_position: ui_pos(bag.get("ui_position")),
        cost: cost_of(at(&bag, "time_cost/cost")),
        time_seconds: num(&bag, "time_cost/time_seconds"),
        slot_item_size: reqs.free_slot_size,
        slot_items_granted: granted,
        vet_required: reqs.vet_required,
        commander_or_tech_required: gated,
        requirements: reqs,
        player_visible,
    })
}

fn construction_kits(ctx: &mut Ctx<'_>, doc: &Value, fcode: &str) -> Vec<ConstructionKit> {
    let mut out = Vec::new();
    let Some(eng) = doc.get("squad_engineer_ext") else {
        return out;
    };
    let mut groups = Vec::new();
    for key in ["construction_groups", "construction_menus"] {
        if let Some(g) = eng.get(key) {
            flatten_rows(g, &mut groups);
        }
    }
    for group in groups {
        let menu = text(group, "construction_menu");
        let mut items = Vec::new();
        if let Some(list) = group.get("construction_items") {
            flatten_rows(list, &mut items);
        }
        for item in items {
            let ebp = ref_stem(&text(item, "ebp"));
            if ebp.is_empty() || out.iter().any(|c: &ConstructionKit| c.ebp == ebp) {
                continue;
            }
            let (ebp_path, name, icon, cost, time, gated) =
                match ctx.doc_for("ebps", &ebp, Some(fcode)) {
                    Some((p, e)) => {
                        let info = find_info(e.get("ui_ext").unwrap_or(&Value::Null))
                            .cloned()
                            .unwrap_or(Value::Null);
                        let mut reqs = Requirements::default();
                        for k in ["construction_ext", "requirement_ext"] {
                            if let Some(v) = e.get(k) {
                                walk_requirements(v, false, &mut reqs);
                            }
                        }
                        finish_requirements(&mut reqs);
                        let mut gated = reqs.player_upgrades.clone();
                        for s in reqs.structures {
                            push_unique(&mut gated, format!("structure:{s}"));
                        }
                        (
                            p,
                            ctx.loc(info.get("screen_name")),
                            text(&info, "icon_name"),
                            cost_of(at(&e, "cost_ext/time_cost/cost")),
                            num(&e, "cost_ext/time_cost/time_seconds"),
                            gated,
                        )
                    }
                    None => (
                        String::new(),
                        String::new(),
                        String::new(),
                        Cost::default(),
                        None,
                        Vec::new(),
                    ),
                };
            out.push(ConstructionKit {
                menu: menu.clone(),
                ebp,
                ebp_path,
                display_name: name,
                icon_in_gfx: ctx.icon_in_gfx(&icon),
                icon_name: icon,
                ui_position: ui_pos(item.get("ui_position")),
                cost,
                time_seconds: time,
                commander_or_tech_required: gated,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Requirements
// ---------------------------------------------------------------------------------------------

fn walk_requirements(value: &Value, negated: bool, out: &mut Requirements) {
    match value {
        Value::Object(map) => {
            let kind = map
                .get("$REF")
                .and_then(Value::as_str)
                .filter(|r| r.starts_with("requirements"))
                .map(ref_stem)
                .unwrap_or_default();
            let mut child_negated = negated;
            if !kind.is_empty() {
                push_unique(&mut out.kinds, kind.clone());
                let present = map
                    .get("is_present")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let positive = present != negated;
                match kind.as_str() {
                    "required_not" => child_negated = !negated,
                    "required_squad_veterancy" | "required_entity_veterancy" if !negated => {
                        if let Some(rank) = map.get("veterancy_rank").and_then(Value::as_f64) {
                            out.vet_required = Some(out.vet_required.unwrap_or(0.0).max(rank));
                        }
                    }
                    "required_player_upgrade" => {
                        let name = ref_stem(
                            map.get("upgrade_name")
                                .and_then(Value::as_str)
                                .unwrap_or(""),
                        );
                        if !name.is_empty() {
                            if positive {
                                push_unique(&mut out.player_upgrades, name);
                            } else {
                                push_unique(&mut out.forbidden_upgrades, name);
                            }
                        }
                    }
                    "required_squad_upgrade" | "required_entity_upgrade" => {
                        let name = ref_stem(
                            map.get("upgrade_name")
                                .and_then(Value::as_str)
                                .unwrap_or(""),
                        );
                        if !name.is_empty() {
                            if positive {
                                push_unique(&mut out.squad_upgrades, name);
                            } else {
                                push_unique(&mut out.forbidden_upgrades, format!("squad:{name}"));
                            }
                        }
                    }
                    "required_structure"
                    | "required_structure_entity"
                    | "required_entity_blueprint" => {
                        let name = [
                            "structure_name",
                            "entity_blueprint_name",
                            "entity_blueprint",
                            "structure_blueprint",
                        ]
                        .iter()
                        .find_map(|k| map.get(*k).and_then(Value::as_str))
                        .map(ref_stem)
                        .unwrap_or_default();
                        if !name.is_empty() && positive {
                            push_unique(&mut out.structures, name);
                        }
                    }
                    "required_slot_item" => {
                        let name =
                            ref_stem(map.get("slot_item").and_then(Value::as_str).unwrap_or(""));
                        if !name.is_empty() {
                            push_unique(&mut out.slot_items, name);
                        }
                    }
                    "required_slot_item_size" => {
                        if let Some(size) =
                            map.get("required_free_slot_size").and_then(Value::as_f64)
                        {
                            out.free_slot_size = Some(size);
                        }
                    }
                    _ => {}
                }
            }
            for (k, child) in map {
                if k == "$REF" {
                    continue;
                }
                walk_requirements(child, child_negated, out);
            }
        }
        Value::Array(items) => items
            .iter()
            .for_each(|i| walk_requirements(i, negated, out)),
        _ => {}
    }
}

fn finish_requirements(reqs: &mut Requirements) {
    reqs.kinds.sort();
    reqs.player_upgrades.sort();
    reqs.squad_upgrades.sort();
    reqs.structures.sort();
}

// ---------------------------------------------------------------------------------------------
// Archetypes
// ---------------------------------------------------------------------------------------------

fn any(key: &str, words: &[&str]) -> bool {
    words.iter().any(|w| key.contains(w))
}

/// Ability archetype from the stem, English name and icon, plus the barrage flag.
fn classify_ability(key: &str, activation: &str, barrage: bool, vehicle: bool) -> &'static str {
    if any(
        key,
        &[
            "counter_barrage",
            "counter barrage",
            "counter_battery",
            "counter-battery",
            "counter battery",
        ],
    ) {
        return "barrage_counter_battery";
    }
    if any(
        key,
        &[
            "prioritiz",
            "prioritis",
            "vehicle_hold_fire",
            "free_fire",
            "free fire",
        ],
    ) {
        return "prioritize_vehicles";
    }
    if key.contains("repair") {
        return if vehicle
            || any(
                key,
                &["emergency", "critical", "crew_repair", "self_repair"],
            ) {
            "vehicle_self_repair"
        } else {
            "repair"
        };
    }
    if key.contains("propaganda") {
        return "barrage_propaganda";
    }
    if any(key, &["self_defense", "self defense", "nahvw"]) {
        return "grenade_frag";
    }
    if any(
        key,
        &[
            "strafe",
            "strafing",
            "il-2",
            "il_2",
            "air_strike",
            "airstrike",
            "bombing_run",
            "bomb_run",
            "recon_plane",
            "recon run",
            "loiter",
        ],
    ) {
        return "offmap_call_in";
    }
    let barrage = barrage || (key.contains("barrage") && !key.contains("hold"));
    if barrage {
        if key.contains("victor") {
            return "barrage_victor_target";
        }
        if key.contains("flare") {
            return "barrage_flare";
        }
        if any(key, &["white_phos", "white phos", "phosph", "_wp_"]) {
            return "barrage_white_phosphorus";
        }
        if key.contains("smoke") {
            return "barrage_smoke";
        }
        if key.contains("incendiary") {
            return "barrage_incendiary";
        }
        if key.contains("creeping") {
            return "barrage_creeping";
        }
        if key.contains("airburst") {
            return "barrage_airburst";
        }
        if any(key, &["flame", "croc"]) {
            return "flame_burst";
        }
        if any(
            key,
            &[
                "rocket",
                "katyusha",
                "kaytusha",
                "werfer",
                "calliope",
                "mattress",
                "stuka",
                "wurfrahmen",
                "tulip",
            ],
        ) {
            return "barrage_rocket";
        }
        if any(key, &["centaur", "bofors", "weapon_burst", "suppressive"]) {
            return "suppressive_barrage";
        }
        return "barrage_he";
    }
    if any(key, &["hold_fire", "hold fire"]) {
        return "hold_fire";
    }
    if any(key, &["tripwire", "trip_flare", "trip flare", "trip-wire"]) {
        return "tripwire_flare";
    }
    if (key.contains("merge") && !key.contains("emergency")) || key.contains("reinforce_other") {
        return "merge";
    }
    if key.contains("vault") {
        return "vault";
    }
    if key.contains("satchel") {
        return "satchel_charge";
    }
    if any(key, &["molotov", "cocktail"]) {
        return "grenade_incendiary";
    }
    if any(
        key,
        &[
            "panzerfaust",
            "faust",
            "rpg-43",
            "rpg_43",
            "rpg43",
            "at_grenade",
            "at grenade",
            "anti_tank_grenade",
            "anti-tank grenade",
            "anti tank grenade",
            "sticky",
            "no_74",
            "no. 74",
            "rifle_at_",
            "m9a1",
            "panzer_grenade",
            "panzergranate",
        ],
    ) {
        return "at_grenade";
    }
    if any(
        key,
        &[
            "grenade",
            "mills",
            "gammon",
            "bundle",
            "stielhand",
            "pinapple",
            "pineapple",
            "rgd-33",
            "rgd_33",
            "rgd-5",
            "rgd_5",
            "f1_",
        ],
    ) && !key.contains("launcher")
    {
        if key.contains("smoke") {
            return "smoke_grenade";
        }
        if key.contains("incendiary") {
            return "grenade_incendiary";
        }
        if any(
            key,
            &[
                "rifle_grenade",
                "rifle grenade",
                "gewehr",
                "grenade_launcher",
                "m9_rifle",
            ],
        ) {
            return "rifle_grenade";
        }
        if any(key, &["bundle", "gammon"]) {
            return "grenade_bundle";
        }
        return "grenade_frag";
    }
    if any(
        key,
        &[
            "demolition",
            "demo_charge",
            "demo charge",
            "engineer_demo",
            "_demo_",
            "booby",
            "explosive_charge",
            "detonat",
            "_trap",
            " trap",
        ],
    ) {
        return "demolition_charge";
    }
    if any(key, &["mine", "minefield", "mines"])
        && !any(key, &["minesweeper", "sweeper", "determine"])
    {
        return "mine_laying";
    }
    if key.contains("smoke") {
        return if vehicle {
            "vehicle_smoke"
        } else {
            "smoke_grenade"
        };
    }
    if key.contains("flare") {
        return "flare";
    }
    if any(
        key,
        &[
            "destroy_cover",
            "destroy cover",
            "destroy_barrier",
            "destroy barrier",
            "wire_cutting",
            "wire cutters",
            "scuttle",
        ],
    ) {
        return "field_demolition";
    }
    if any(key, &["garrisoned_squad_facing", "direct face"]) {
        return "garrison_facing";
    }
    if any(key, &["equip_", "equip "]) {
        return "equip_weapon";
    }
    if any(
        key,
        &[
            "fragmentation",
            "assassinate",
            "petard",
            "spigot",
            "canister",
            "he_round",
            "he round",
            "he_shell",
            "high_explosive",
            "high explosive",
            "incendiary_round",
            "incendiary round",
            "incendiary_ammo",
            "incendiary rounds",
            "he_ammo",
            "airburst",
            "he shells",
            "he-shell",
            "shrapnel",
        ],
    ) {
        return "special_rounds_anti_infantry";
    }
    if any(
        key,
        &[
            "shell_shock",
            "shell shock",
            "crippling",
            "damage_engine",
            "hvap",
            "apcr",
            "armor_piercing",
            "armour_piercing",
            "armor piercing",
            "armour piercing",
            "armor-piercing",
            "ap_round",
            "ap round",
            "ap_ammo",
            "ap rounds",
            "weak_point",
            "weak point",
            "tungsten",
            "sabot",
            "apds",
            "piercing",
            "critical_shot",
            "critical shot",
            "stun_shot",
            "stun shot",
            "precision_shot",
            "precision shot",
            "tread",
            "immobiliz",
            "disabling",
            "accurate_shot",
        ],
    ) {
        return "special_rounds_anti_tank";
    }
    if any(key, &["incendiary", "flame", "flamethrower"]) {
        return "flame_attack";
    }
    if any(
        key,
        &[
            "button",
            "mark_target",
            "mark target",
            "mark_vehicle",
            "mark vehicle",
            "marked",
            "target_vehicle",
            "spot",
            "scope",
            "binocular",
            "recon",
            "sight",
            "observ",
            "reveal",
            "radio",
            "intel",
            "detect",
            "scout",
        ],
    ) {
        return "spotting_mark_target";
    }
    if any(
        key,
        &[
            "camo",
            "camouflage",
            "ambush",
            "infiltrat",
            "stealth",
            "prowl",
            "cautious",
            "hide",
            "concealed",
        ],
    ) {
        return "camouflage";
    }
    if any(key, &["repair", "maintenance", "salvage"]) {
        return "repair";
    }
    if any(
        key,
        &[
            "heal",
            "medkit",
            "medic",
            "first_aid",
            "first aid",
            "bandage",
            "aid_station",
            "triage",
        ],
    ) {
        return "heal";
    }
    if any(
        key,
        &[
            "pintle",
            "top_gunner",
            "coax",
            "mg_mode",
            "machine_gun_toggle",
        ],
    ) {
        return "pintle_mg";
    }
    if any(key, &["ramming", "_ram_", "ram_mp", "crush"]) {
        return "ram";
    }
    if any(key, &["secure mode", "point_capture", "secure_mode"]) {
        return "stance_toggle";
    }
    if any(
        key,
        &[
            "blitz",
            "overdrive",
            "emergency",
            "speed",
            "sprint",
            "oorah",
            "ura!",
            "fire_up",
            "fire up",
            "double_time",
            "double time",
            "flank",
            "full_throttle",
            "full throttle",
            "rush",
            "evasive",
            "smoke_and_run",
            "move_fast",
            "assault_move",
            "tactical assault",
            "maneuver",
            "hunt",
        ],
    ) {
        return "speed_burst";
    }
    if any(
        key,
        &[
            "handbrake",
            "hunker",
            "spearhead",
            "hull_down",
            "hull down",
            "hulldown",
            "lockdown",
            "lock_down",
            "brace",
            "dig_in",
            "dig in",
            "entrench",
            "firing_position",
            "firing position",
            "hit_the_dirt",
            "hit the dirt",
            "stand_fast",
            "stand fast",
            "setup",
            "deploy",
            "emplace",
            "fortify",
            "hold_the_line",
            "hold the line",
            "defensive",
            "assault_position",
        ],
    ) {
        return "stance_toggle";
    }
    if any(
        key,
        &[
            "supervise",
            "step_back",
            "step back",
            "on_me",
            "on me",
            "take_position",
            "take position",
            "inspire",
            "rally",
            "officer",
            "command",
            "tactics",
            "aura",
            "coordinat",
            "for_the_motherland",
            "motherland",
            "fear",
            "propaganda",
            "valor",
            "morale",
            "leader",
            "smoke_and",
            "fire_and_movement",
            "fire and movement",
            "artillery_officer",
            "requisition",
            "call",
        ],
    ) {
        return "officer_aura";
    }
    if any(
        key,
        &[
            "direct_fire",
            "direct fire",
            "tracking",
            "take_aim",
            "take aim",
            "covering_fire",
            "fire_superiority",
            "fire superiority",
            "reload",
            "suppress",
            "suppressive",
            "pin_down",
            "sustained",
            "focus",
            "barrage_fire",
            "concentrated",
            "overwatch",
            "volley",
            "marksman",
            "rapid_fire",
            "rapid fire",
            "fire_at_will",
            "aimed",
            "assault_fire",
        ],
    ) {
        return "fire_mode";
    }
    if any(
        key,
        &[
            "capture", "defuse", "decrew", "recrew", "abandon", "dismount", "bail", "unload",
            "load_", "put_away",
        ],
    ) {
        return "crew_utility";
    }
    if any(key, &["prioritiz", "prioritis", "target_priority"]) {
        return "prioritize_vehicles";
    }
    if any(
        key,
        &["convert", "construct", "hq", "headquarters", "truck"],
    ) {
        return "hq_deploy";
    }
    if activation == "passive" {
        return "passive_other";
    }
    "other"
}

fn classify_upgrade(key: &str) -> &'static str {
    if any(key, &["mobilize", "7_man", "seven"]) {
        return "upgrade_squad_size";
    }
    if any(
        key,
        &[
            "quad_", "quad .50", "quad50", "m17", "anti_air", "anti-air", "flak",
        ],
    ) {
        return "upgrade_aa_package";
    }
    if any(
        key,
        &[
            "veteran_squad_leader",
            "squad leader",
            "squad_leader",
            "veteran",
        ],
    ) {
        return "upgrade_veteran_leader";
    }
    if any(key, &["minesweeper", "sweeper", "hazard", "mine_detector"]) {
        return "upgrade_minesweeper";
    }
    if any(key, &["flame", "flammen"]) {
        return "upgrade_flamethrower";
    }
    if any(key, &["ambush", "camo", "camouflage"]) {
        return "upgrade_camouflage";
    }
    if any(
        key,
        &[
            "pintle",
            "top_gunner",
            "top gunner",
            "mg_upgrade",
            "mg42_pintle",
            "pintle_mg",
            "cupola",
            "vickers_k",
            "coax",
        ],
    ) {
        return "upgrade_pintle_mg";
    }
    if any(
        key,
        &[
            "skirt",
            "schuerzen",
            "armor_upgrade",
            "armour",
            "armor kit",
            "sandbag_armor",
            "applique",
            "track",
            "add_on_armor",
        ],
    ) {
        return "upgrade_vehicle_armor";
    }
    if any(key, &["commander", "panzer_commander", "hatch"]) {
        return "upgrade_vehicle_commander";
    }
    if any(key, &["scope", "optics", "spotting"]) {
        return "upgrade_optics";
    }
    if any(
        key,
        &[
            "ptrs",
            "schreck",
            "bazooka",
            "piat",
            "boys",
            "_at_",
            "anti-tank",
            "anti_tank",
            "panzerbuchse",
            "m1919a6_at",
        ],
    ) {
        return "upgrade_at_weapon";
    }
    if any(
        key,
        &[
            "lmg",
            "dp-28",
            "dp28",
            "bren",
            "m1919",
            "_bar",
            "bar_",
            "m1918",
            "browning",
            "mg34",
            "mg42",
            "light machine",
            "vickers",
        ],
    ) {
        return "upgrade_lmg";
    }
    if any(
        key,
        &[
            "ppsh",
            "mp40",
            "mp44",
            "stg",
            "thompson",
            "smg",
            "assault",
            "sten",
            "m3_grease",
            "cqc",
            "sub_machine",
            "submachine",
            "g43",
            "fg42",
            "rifle",
            "carbine",
            "sniper",
            "infrared",
        ],
    ) {
        return "upgrade_assault_weapon";
    }
    if any(key, &["medkit", "medic", "heal", "aid"]) {
        return "upgrade_medkit";
    }
    if any(key, &["grenade", "launcher"]) {
        return "upgrade_grenades";
    }
    if any(key, &["repair", "salvage", "heavy_squad", "heavy engineer"]) {
        return "upgrade_repair_package";
    }
    "upgrade_other"
}

/// Retail keywords of each POZ2 squad upgrade.
fn squad_upgrade_words(upgrade: SquadUpgrade) -> &'static [&'static str] {
    match upgrade {
        SquadUpgrade::SevenMan => &["mobilize", "7_man", "seven"],
        SquadUpgrade::QuadFifty => &["quad", "m17", "aa_gun"],
        SquadUpgrade::MineSweeper => &["minesweeper", "sweeper", "hazard"],
        SquadUpgrade::Flamethrower => &["flame"],
        SquadUpgrade::Ptrs => &["ptrs"],
        SquadUpgrade::Dp28 => &["dp-28", "dp28", "dp_28"],
        SquadUpgrade::Mg42Lmg => &["lmg42", "lmg_42", "mg42", "lmg"],
        SquadUpgrade::Panzerschreck => &["schreck"],
        SquadUpgrade::Bar => &["_bar", "bar_", "m1918", "browning"],
        SquadUpgrade::Bazooka => &["bazooka"],
        SquadUpgrade::Stg44 => &["stg44", "stg_44", "stg", "mp44"],
        SquadUpgrade::Bren => &["bren"],
        SquadUpgrade::Piat => &["piat"],
        SquadUpgrade::AmbushCamo => &["ambush", "camo"],
    }
}

// ---------------------------------------------------------------------------------------------
// POZ2 probe
// ---------------------------------------------------------------------------------------------

struct SimProbe {
    worlds: HashMap<(u8, bool), SimWorld>,
}

/// One world's read of a squad's command card.
#[derive(Default)]
struct CardRead {
    abilities: Vec<(RetailAbilityView, Vec<String>)>,
    upgrades: Vec<RetailUpgradeView>,
}

fn lock_label<T: std::fmt::Debug>(lock: Option<T>) -> String {
    lock.map(|l| format!("{l:?}")).unwrap_or_default()
}

impl SimProbe {
    fn new(stats: &ArmyStatsDb) -> Self {
        let mut worlds = HashMap::new();
        for faction in Faction::all() {
            for unlocked in [false, true] {
                let opponent = if faction == Faction::Wehrmacht {
                    Faction::Soviet
                } else {
                    Faction::Wehrmacht
                };
                let mut w = SimWorld::from_map_with_setup(
                    probe_map(),
                    stats.clone(),
                    &MatchSetup {
                        seed: 23,
                        players: vec![(0, faction), (1, opponent)],
                    },
                );
                if let Some(p) = w.players.get_mut(0) {
                    p.resources.manpower = 1.0e6;
                    p.resources.munitions = 1.0e6;
                    p.resources.fuel = 1.0e6;
                    p.popcap_max = 100_000;
                    if unlocked {
                        for ability in RETAIL_DOCTRINE_ABILITIES {
                            if faction_of_path(ability.rgd_path) == Some(faction) {
                                p.doctrine_unlocks.insert(ability.rgd_path.to_string());
                            }
                        }
                        p.unlocked_molotov = true;
                        p.unlocked_at_grenade = true;
                        p.unlocked_medics = true;
                        p.unlocked_platoon_post = true;
                        p.unlocked_company_post = true;
                        p.unlocked_weapon_racks = true;
                        for tech in FactionTech::ALL {
                            p.faction_techs.insert(tech);
                        }
                        for tech in BuildingTech::ALL {
                            if tech.faction() == faction {
                                p.building_techs.insert(tech);
                            }
                        }
                    }
                }
                worlds.insert((faction_index(faction), unlocked), w);
            }
        }
        Self { worlds }
    }

    /// Spawn the squad in the bare and the fully unlocked world and read what the live
    /// M23 kit exposes: `SimWorld::squad_kit`, `squad_retail_abilities`,
    /// `squad_retail_upgrades`, plus the legacy upgrade paths the HUD still offers.
    fn kit(&mut self, stats: &ArmyStatsDb, target: &Target, sbps_path: &str) -> SimKit {
        let faction = target.faction;
        let (bp, source) = blueprint_for(stats, target, sbps_path);
        let mut out = SimKit {
            spawned: false,
            blueprint_source: source,
            display_name: String::new(),
            role: String::new(),
            models: 0,
            weapon_slots_max: 0,
            live_kit: false,
            kit_sbps: String::new(),
            kit_abilities: Vec::new(),
            kit_upgrades: Vec::new(),
            hidden_upgrades: Vec::new(),
            abilities: Vec::new(),
            upgrades: Vec::new(),
            legacy_upgrades: Vec::new(),
            commander_upgrades: Vec::new(),
            gating_violations: Vec::new(),
            constructions: Vec::new(),
            barrage: None,
        };
        let Some(bp) = bp else {
            return out;
        };
        out.display_name = bp.display_name.clone();
        out.role = format!("{:?}", bp.role);
        out.models = bp.models;
        let mut role = bp.role;
        let mut bare = CardRead::default();
        let mut unl = CardRead::default();
        for unlocked in [false, true] {
            let Some(world) = self.worlds.get_mut(&(faction_index(faction), unlocked)) else {
                continue;
            };
            let mut bp = bp.clone();
            // The audit target's stem is the retail squad: the kit lookup key.
            bp.retail_squad = target.stem.clone();
            let Some(id) = world.spawn_blueprint(0, bp) else {
                continue;
            };
            out.spawned = true;
            // Keep squads apart so weapon-rack and HQ checks see the HQ.
            if let Some(hq) = world.players.first().map(|p| (p.hq_x, p.hq_z))
                && let Some(sq) = world.squads.get_mut(&id)
            {
                sq.x = hq.0 + 4.0;
                sq.z = hq.1 + 4.0;
                sq.retreating = false;
            }
            let Some(sq) = world.squads.get(&id).cloned() else {
                continue;
            };
            out.display_name = sq.display_name.clone();
            out.role = format!("{:?}", sq.role);
            role = sq.role;
            out.models = sq.models;
            out.weapon_slots_max = sq.weapon_slots_max;
            let kit = world.squad_kit(&sq).cloned();
            let read = CardRead {
                abilities: world
                    .squad_retail_abilities(id)
                    .into_iter()
                    .map(|v| {
                        let variants = kit
                            .as_ref()
                            .and_then(|k| {
                                k.buttons()
                                    .into_iter()
                                    .find(|b| b.iter().any(|a| a.stem == v.spec.stem))
                            })
                            .map(|b| b.iter().map(|a| a.stem.clone()).collect())
                            .unwrap_or_default();
                        (v, variants)
                    })
                    .collect(),
                upgrades: world.squad_retail_upgrades(id),
            };
            if let Some(kit) = &kit {
                out.live_kit = true;
                out.kit_sbps = kit.sbps.clone();
                out.kit_abilities = kit
                    .abilities
                    .iter()
                    .map(|a| KitEntry {
                        stem: a.stem.clone(),
                        archetype: format!("{:?}", a.archetype),
                        ui_pos_raw: a.ui_pos_raw,
                        passive: a.is_passive,
                        shells: a.shells,
                        shell_interval_secs: a.shell_interval_secs,
                    })
                    .collect();
                for u in &kit.upgrades {
                    // Milestone 57 (BUG-121): an upgrade behind an unmet retail
                    // `usage_and_display` gate (a commander's) is not on the card either.
                    if (poz2_sim::SimWorld::kit_upgrade_hidden(&sq, kit, u)
                        || !world.upgrade_displayed(&sq, u))
                        && !out.hidden_upgrades.contains(&u.stem)
                    {
                        out.hidden_upgrades.push(u.stem.clone());
                    }
                }
                out.kit_upgrades = kit
                    .upgrades
                    .iter()
                    .map(|u| KitEntry {
                        stem: u.stem.clone(),
                        archetype: format!("{:?}", u.archetype),
                        ui_pos_raw: u.ui_pos_raw,
                        passive: false,
                        shells: 0,
                        shell_interval_secs: 0.0,
                    })
                    .collect();
            }
            if unlocked {
                out.legacy_upgrades = world
                    .squad_available_upgrades(id)
                    .into_iter()
                    .map(|u| format!("{u:?}"))
                    .collect();
                out.commander_upgrades = world
                    .commander_unlocked_squad_upgrades(0, id)
                    .into_iter()
                    .map(|u| SimCommanderUpgrade {
                        id: format!("{u:?}"),
                        label: u.label().to_string(),
                        retail_stem: stem_of(u.retail_path()).to_string(),
                    })
                    .collect();
                unl = read;
            } else {
                out.barrage = poz2_sim::barrage_spec(faction, &sq).map(|b| SimBarrage {
                    name: b.name.to_string(),
                    shells: b.shells,
                    first_delay_secs: b.first_delay_secs,
                    interval_secs: b.interval_secs,
                    range: b.range,
                    recharge_secs: b.recharge_secs,
                    cost_mun: b.cost_mun,
                    damage: b.damage,
                    radius: b.radius,
                    scatter: b.scatter,
                });
                bare = read;
            }
            world.squads.remove(&id);
        }

        // Ability buttons: the unlocked world's picks first, then any variant the bare
        // world surfaced instead.
        for (v, variants) in unl.abilities.iter().chain(bare.abilities.iter()) {
            if out.abilities.iter().any(|a| a.stem == v.spec.stem) {
                continue;
            }
            let lock_in = |read: &CardRead| {
                read.abilities
                    .iter()
                    .find(|(o, _)| o.spec.stem == v.spec.stem)
                    .map(|(o, _)| lock_label(o.locked_reason))
                    .unwrap_or_else(|| "variant not picked".into())
            };
            out.abilities.push(SimAbility {
                stem: v.spec.stem.clone(),
                archetype: format!("{:?}", v.spec.archetype),
                label: v.spec.display_name.clone(),
                ui_pos_raw: v.spec.ui_pos_raw,
                passive: v.spec.is_passive,
                vet_required: v.spec.vet_required,
                button_variants: variants.clone(),
                shells: v.spec.shells,
                shell_interval_secs: v.spec.shell_interval_secs,
                lock_bare: lock_in(&bare),
                lock_unlocked: lock_in(&unl),
            });
        }
        for v in unl.upgrades.iter().chain(bare.upgrades.iter()) {
            if out.upgrades.iter().any(|u| u.stem == v.spec.stem) {
                continue;
            }
            let lock_in = |read: &CardRead| {
                read.upgrades
                    .iter()
                    .find(|o| o.spec.stem == v.spec.stem)
                    .map(|o| lock_label(o.locked_reason))
                    .unwrap_or_else(|| "absent".into())
            };
            out.upgrades.push(SimUpgrade {
                stem: v.spec.stem.clone(),
                archetype: format!("{:?}", v.spec.archetype),
                label: v.spec.display_name.clone(),
                ui_pos_raw: v.spec.ui_pos_raw,
                vet_required: v.spec.vet_required,
                cost_mun: v.spec.cost_mun,
                lock_bare: lock_in(&bare),
                lock_unlocked: lock_in(&unl),
            });
        }

        // M23 gating: a veterancy-gated button must be locked on a fresh (vet 0) squad.
        for (v, _) in &bare.abilities {
            if v.spec.vet_required > 0 && v.locked_reason.is_none() {
                out.gating_violations.push(format!(
                    "ability {} needs vet {} but is usable at vet 0",
                    v.spec.stem, v.spec.vet_required
                ));
            }
        }
        for v in &bare.upgrades {
            if v.spec.vet_required > 0 && v.locked_reason.is_none() && !v.installed {
                out.gating_violations.push(format!(
                    "upgrade {} needs vet {} but is buyable at vet 0",
                    v.spec.stem, v.spec.vet_required
                ));
            }
        }

        for kind in DEFENSE_KINDS {
            let base = FieldDefenseKind::can_build(faction, role, None, kind);
            let any_cmd = COMMANDERS
                .iter()
                .filter(|c| c.faction() == faction)
                .any(|c| FieldDefenseKind::can_build(faction, role, Some(*c), kind));
            if base {
                out.constructions.push(format!("{kind:?}"));
            } else if any_cmd {
                out.constructions.push(format!("{kind:?} (commander)"));
            }
        }
        out
    }
}

fn blueprint_for(
    stats: &ArmyStatsDb,
    target: &Target,
    sbps_path: &str,
) -> (Option<poz2_sim::UnitBlueprintStats>, String) {
    if let Some(unit) = poz2_sim::roster_unit(&target.stem) {
        return (
            Some(stats.roster_blueprint(unit)),
            "roster_blueprint".into(),
        );
    }
    if let Some(bp) = stats.doctrine_unit(sbps_path) {
        return (Some(bp.clone()), "doctrine_unit".into());
    }
    if let Some(path) = &target.path_hint
        && let Some(bp) = stats.doctrine_unit(path)
    {
        return (Some(bp.clone()), "doctrine_unit".into());
    }
    for role in ROLES {
        let core = CORE_ROLES.contains(&role);
        if !core && poz2_sim::stats::extended_roster_sbps(target.faction, role).is_none() {
            continue;
        }
        let bp = stats.get_for_faction(target.faction, role);
        let stem = if bp.retail_squad.is_empty() {
            poz2_sim::stats::extended_roster_sbps(target.faction, role).unwrap_or("")
        } else {
            bp.retail_squad.as_str()
        };
        if stem == target.stem {
            return (Some(bp.clone()), format!("role_blueprint:{role:?}"));
        }
    }
    let heavy = stats.heavy_tank_for_faction(target.faction);
    if heavy.retail_squad == target.stem {
        return (Some(heavy.clone()), "heavy_tank".into());
    }
    if target.stem == "t-70m_mp" {
        return (
            Some(poz2_sim::variant_blueprint(
                stats,
                poz2_sim::UnitVariant::T70,
            )),
            "variant_blueprint:T70".into(),
        );
    }
    if let Some(bp) = stats.dismount_blueprint(&target.stem) {
        return (Some(bp), "dismount_blueprint".into());
    }
    (None, "none".into())
}

fn probe_map() -> ScenarioMap {
    ScenarioMap {
        vfs_base: String::new(),
        info: ScenarioInfo {
            scenario_name: "squad-kit-probe".into(),
            max_players: 2,
            playable_width: 256.0,
            playable_height: 256.0,
            points: vec![
                MapPoint {
                    x: -80.0,
                    y: 0.0,
                    owner_id: 0,
                    ebp_name: "starting_position".into(),
                },
                MapPoint {
                    x: 80.0,
                    y: 0.0,
                    owner_id: 1,
                    ebp_name: "starting_position".into(),
                },
            ],
        },
        heightfield: Heightfield {
            width: 2,
            height: 2,
            cell_size: 256.0,
            heights: vec![0.0; 4],
            min_height: 0.0,
            max_height: 0.0,
        },
        impass: None,
        territory: None,
        cover: CoverGrid {
            width: 32,
            height: 32,
            cells: vec![0; 32 * 32],
            objects: Vec::new(),
        },
        placed_entities: Vec::new(),
        terrain_layers: Vec::new(),
        terrain_decals: Vec::new(),
        terrain_splines: Vec::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// Diff
// ---------------------------------------------------------------------------------------------

/// Retail upgrades a multiplayer card can carry: visible, and not a single-player
/// (`_sp`) Theater of War row (those can never be bought in multiplayer).
fn retail_mp_upgrade(u: &UpgradeKit) -> bool {
    u.player_visible && !u.stem.ends_with("_sp")
}

fn ui_raw(pos: Option<UiPos>) -> u32 {
    pos.and_then(|p| u32::try_from(p.raw).ok())
        .unwrap_or(u32::MAX)
}

/// Exact stem diff of the retail card (read here from `AttribArchive.sga`) against what
/// the live POZ2 world exposes (`SimWorld::squad_kit`, `squad_retail_abilities`,
/// `squad_retail_upgrades`, the legacy and commander upgrade offers).
fn diff_kits(retail: &RetailKit, sim: &SimKit) -> SquadDiff {
    let mut diff = SquadDiff {
        retail_construction_count: retail.constructions.len(),
        sim_construction_count: sim.constructions.len(),
        ..Default::default()
    };

    // ---- Abilities -------------------------------------------------------------------
    let visible: Vec<&AbilityKit> = retail
        .abilities
        .iter()
        .filter(|a| a.player_visible)
        .collect();
    let exposed: BTreeSet<&str> = sim
        .abilities
        .iter()
        .flat_map(|a| {
            std::iter::once(a.stem.as_str()).chain(a.button_variants.iter().map(String::as_str))
        })
        .collect();
    for a in &visible {
        let entry = || DiffEntry {
            archetype: a.archetype.clone(),
            stem: a.stem.clone(),
            name: a.display_name.clone(),
            active: a.activation != "passive",
            gate: gate_label(a.vet_required, &a.commander_or_upgrade_required),
            note: barrage_note(a),
        };
        let Some(k) = sim.kit_abilities.iter().find(|k| k.stem == a.stem) else {
            let mut e = entry();
            e.note = format!("not in the live RetailSquadKit; {}", e.note);
            diff.missing_abilities.push(e);
            continue;
        };
        if !exposed.contains(a.stem.as_str()) {
            let mut e = entry();
            e.note = format!("in the kit but not on squad_retail_abilities; {}", e.note);
            diff.missing_abilities.push(e);
            continue;
        }
        let want = format!("{:?}", AbilityArchetype::from_audit(&a.archetype, &a.stem));
        if k.archetype != want {
            diff.drift.push(format!(
                "ability {}: archetype {} (retail {} -> {want})",
                a.stem, k.archetype, a.archetype
            ));
        }
        let slot = ui_raw(a.ui_position);
        if k.ui_pos_raw != slot {
            diff.drift.push(format!(
                "ability {}: ui slot {} (retail {slot})",
                a.stem, k.ui_pos_raw
            ));
        }
        if k.passive != (a.activation == "passive") {
            diff.drift.push(format!(
                "ability {}: passive {} (retail {})",
                a.stem, k.passive, a.activation
            ));
        }
        diff.matched_abilities
            .push(format!("{} <- {} ({})", a.stem, k.archetype, a.archetype));
    }
    let is_retail = |stem: &str| visible.iter().any(|a| a.stem == stem);
    let hidden_note = |stem: &str| {
        if retail.abilities.iter().any(|a| a.stem == stem) {
            "retail lists this stem as a hidden (non-player) ability"
        } else {
            "not on the retail squad"
        }
    };
    let mut extra_seen = BTreeSet::new();
    for k in &sim.kit_abilities {
        if !is_retail(&k.stem) && extra_seen.insert(k.stem.clone()) {
            diff.extra_abilities.push(DiffEntry {
                archetype: k.archetype.clone(),
                stem: k.stem.clone(),
                name: k.stem.clone(),
                active: !k.passive,
                gate: "kit".into(),
                note: format!("in the live RetailSquadKit; {}", hidden_note(&k.stem)),
            });
        }
    }
    for s in &sim.abilities {
        if !is_retail(&s.stem) && extra_seen.insert(s.stem.clone()) {
            diff.extra_abilities.push(DiffEntry {
                archetype: s.archetype.clone(),
                stem: s.stem.clone(),
                name: s.label.clone(),
                active: !s.passive,
                gate: s.lock_unlocked.clone(),
                note: format!("on squad_retail_abilities; {}", hidden_note(&s.stem)),
            });
        }
    }

    // ---- Upgrades --------------------------------------------------------------------
    let visible_up: Vec<&UpgradeKit> = retail
        .upgrades
        .iter()
        // BUG-340 (M72): a vehicle's own packages (pintle gunners, side skirts, dozer blade)
        // stand on its entity blueprint and are on the card like a squad's. The M5 quad and
        // the Universal Carrier packages keep buttons of their own.
        .chain(
            retail
                .entity_standard_upgrades
                .iter()
                .filter(|u| poz2_sim::abilities::upgrade_effects::entity_upgrade_is_kit_button(&u.stem)),
        )
        .filter(|u| retail_mp_upgrade(u))
        .collect();
    for r in &visible_up {
        let entry = |note: String| DiffEntry {
            archetype: r.archetype.clone(),
            stem: r.stem.clone(),
            name: r.display_name.clone(),
            active: true,
            gate: gate_label(r.vet_required, &r.commander_or_tech_required),
            note,
        };
        let Some(k) = sim.kit_upgrades.iter().find(|k| k.stem == r.stem) else {
            diff.missing_upgrades
                .push(entry("not in the live RetailSquadKit".into()));
            continue;
        };
        if !sim.upgrades.iter().any(|u| u.stem == r.stem) && !sim.hidden_upgrades.contains(&r.stem)
        {
            diff.missing_upgrades
                .push(entry("in the kit but not on squad_retail_upgrades".into()));
            continue;
        }
        let want = format!("{:?}", UpgradeArchetype::from_audit(&r.archetype));
        if k.archetype != want {
            diff.drift.push(format!(
                "upgrade {}: archetype {} (retail {} -> {want})",
                r.stem, k.archetype, r.archetype
            ));
        }
        let slot = ui_raw(r.ui_position);
        if k.ui_pos_raw != slot {
            diff.drift.push(format!(
                "upgrade {}: ui slot {} (retail {slot})",
                r.stem, k.ui_pos_raw
            ));
        }
        diff.matched_upgrades.push(r.stem.clone());
    }
    // BUG-247 (M66): upgrades the hub added by JD's call count as retail.
    let is_retail_up = |stem: &str| {
        visible_up.iter().any(|u| u.stem == stem)
            || poz2_sim::abilities::firefly_tulips::SIM_ADDED_UPGRADES.contains(&stem)
    };
    let mut extra_up_seen = BTreeSet::new();
    for k in &sim.kit_upgrades {
        if !is_retail_up(&k.stem) && extra_up_seen.insert(k.stem.clone()) {
            diff.extra_upgrades.push(DiffEntry {
                archetype: k.archetype.clone(),
                stem: k.stem.clone(),
                name: k.stem.clone(),
                active: true,
                gate: "kit".into(),
                note: "in the live RetailSquadKit, not on the retail multiplayer card".into(),
            });
        }
    }
    for s in &sim.upgrades {
        if !is_retail_up(&s.stem) && extra_up_seen.insert(s.stem.clone()) {
            diff.extra_upgrades.push(DiffEntry {
                archetype: s.archetype.clone(),
                stem: s.stem.clone(),
                name: s.label.clone(),
                active: true,
                gate: s.lock_unlocked.clone(),
                note: "on squad_retail_upgrades, not on the retail multiplayer card".into(),
            });
        }
    }
    // Legacy upgrade paths the HUD still offers: each must stand for a retail upgrade of
    // this squad, or (BAR, Bazooka, Bren, PIAT, commander rack unlocks) a retail weapon-rack
    // pickup the squad can make.
    for name in &sim.legacy_upgrades {
        let up = SQUAD_UPGRADES
            .iter()
            .find(|u| format!("{u:?}") == *name)
            .copied();
        let words = up.map(squad_upgrade_words).unwrap_or(&[]);
        let words_hit = |r: &&UpgradeKit| {
            any(
                &format!("{} {}", r.stem, r.display_name).to_ascii_lowercase(),
                words,
            )
        };
        let backed = visible_up.iter().any(words_hit)
            || retail
                .entity_standard_upgrades
                .iter()
                .filter(|u| retail_mp_upgrade(u))
                .any(|u| words_hit(&u))
            || up.is_some_and(|u| rack_pickup_backed(retail, u));
        if !backed {
            diff.extra_upgrades.push(DiffEntry {
                archetype: "legacy_squad_upgrade".into(),
                stem: format!("legacy:{name}"),
                name: name.clone(),
                active: true,
                gate: "squad_available_upgrades".into(),
                note: "legacy SquadUpgrade offered with no retail upgrade or rack pickup behind it"
                    .into(),
            });
        }
    }
    for c in &sim.commander_upgrades {
        let family = commander_upgrade_words(&c.id);
        let backed = is_retail_up(&c.retail_stem)
            || visible_up
                .iter()
                .any(|r| any(&r.stem.to_ascii_lowercase(), family))
            || (c.retail_stem.contains("weapon_rack") && retail_can_pick_up(retail));
        if !backed {
            diff.extra_upgrades.push(DiffEntry {
                archetype: "commander_squad_upgrade".into(),
                stem: format!("commander:{}", c.retail_stem),
                name: c.label.clone(),
                active: true,
                gate: "commander_unlocked_squad_upgrades".into(),
                note: format!(
                    "{} offered; the retail card has neither {} nor a per-squad variant of it",
                    c.id, c.retail_stem
                ),
            });
        }
    }
    diff
}

/// The retail squad can pick weapons up (`squad_item_slot_ext/can_pick_up`, one slot).
fn retail_can_pick_up(retail: &RetailKit) -> bool {
    let c = &retail.crew_and_weapon_slots;
    c.can_pick_up_items == Some(true) && c.squad_item_slots.unwrap_or(0.0) >= 1.0
}

/// A base weapon-rack pickup: USF racks hold the BAR and the Bazooka, UKF racks the Bren
/// and the PIAT; the squad must be able to pick weapons up in retail.
fn rack_pickup_backed(retail: &RetailKit, upgrade: SquadUpgrade) -> bool {
    let rack_item = matches!(
        upgrade,
        SquadUpgrade::Bar | SquadUpgrade::Bazooka | SquadUpgrade::Bren | SquadUpgrade::Piat
    );
    rack_item && retail_can_pick_up(retail)
}

/// Words of a commander squad upgrade's per-squad retail stems (`CommanderSquadUpgrade`
/// by its `Debug` name): the doctrine package one squad carries under its own stem
/// (`light_infantry_panzergren_package` for `light_infantry_package`).
fn commander_upgrade_words(id: &str) -> &'static [&'static str] {
    match id {
        "ConscriptPpsh" => &["ppsh", "assault_package"],
        "ConscriptPtrs" => &["ptrs"],
        "JaegerG43" => &["light_infantry"],
        "InfraredStg44" => &["infrared"],
        "VolksMp40" => &["cqc", "mp40"],
        "VolksRepairKit" => &["repair_kit", "repair_package"],
        "PanzerCommander" => &["tank_commander", "panzer_commander"],
        "SpottingScope" => &["optics", "scope"],
        "RiflemenM1919" => &["m1919"],
        "RearEchelonRifleGrenade" => &["grenade_launcher", "rifle_grenade"],
        "HeavyEngineers" => &["heavy_squad", "heavy_engineer"],
        "CaptainBar" => &["_bar"],
        "LieutenantBazooka" => &["bazooka"],
        "ParatrooperM1919" => &["m1919"],
        "ParatrooperThompson" => &["thompson"],
        "ParatrooperBazooka" => &["bazooka"],
        _ => &[],
    }
}

fn gate_label(vet: Option<f64>, gated: &[String]) -> String {
    let mut parts = Vec::new();
    if let Some(v) = vet
        && v > 0.0
    {
        parts.push(format!("vet{}", v as i64));
    }
    if !gated.is_empty() {
        parts.push(gated.join("+"));
    }
    if parts.is_empty() {
        "always".into()
    } else {
        parts.join(", ")
    }
}

fn barrage_note(a: &AbilityKit) -> String {
    let Some(b) = a.barrage_details.iter().find(|b| b.num_salvo.is_some()) else {
        return format!(
            "{} mun, recharge {}s",
            a.cost.munition,
            a.recharge_secs.unwrap_or(0.0)
        );
    };
    format!(
        "{} salvo(s) ~{} shells, ~{}s apart, weapon {}, {} mun, recharge {}s, range {}",
        b.num_salvo.unwrap_or(0.0),
        b.estimated_shells.unwrap_or(0.0),
        b.weapon
            .as_ref()
            .and_then(|w| w.estimated_shell_interval_secs)
            .unwrap_or(0.0),
        b.weapon.as_ref().map(|w| w.stem.as_str()).unwrap_or("?"),
        a.cost.munition,
        a.recharge_secs.unwrap_or(0.0),
        a.range_max.unwrap_or(0.0)
    )
}

/// `(count, squads, examples)` of one `(archetype, kind)` group.
type GroupTally = (usize, BTreeSet<String>, Vec<String>);

fn group_by_archetype(squads: &[SquadKitRecord], missing: bool) -> Vec<ArchetypeGroup> {
    let mut map: BTreeMap<(String, String), GroupTally> = BTreeMap::new();
    for s in squads {
        let (abilities, upgrades) = if missing {
            (&s.diff.missing_abilities, &s.diff.missing_upgrades)
        } else {
            (&s.diff.extra_abilities, &s.diff.extra_upgrades)
        };
        for (kind, list) in [("ability", abilities), ("upgrade", upgrades)] {
            for e in list {
                let kind = if kind == "ability" && !e.active {
                    "passive".to_string()
                } else {
                    kind.to_string()
                };
                let entry = map.entry((e.archetype.clone(), kind)).or_default();
                entry.0 += 1;
                entry.1.insert(s.sbps.clone());
                let example = format!("{}: {} [{}] ({})", s.sbps, e.name, e.stem, e.gate);
                if entry.2.len() < 12 {
                    entry.2.push(example);
                }
            }
        }
    }
    let mut out: Vec<ArchetypeGroup> = map
        .into_iter()
        .map(
            |((archetype, kind), (count, squads, examples))| ArchetypeGroup {
                archetype,
                kind,
                missing_count: count,
                squads: squads.into_iter().collect(),
                examples,
            },
        )
        .collect();
    out.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then(b.missing_count.cmp(&a.missing_count))
            .then(a.archetype.cmp(&b.archetype))
    });
    out
}

// ---------------------------------------------------------------------------------------------
// Mortars
// ---------------------------------------------------------------------------------------------

/// The mortars whose HE barrage cadence is hard-gated: `(label, sbps)`.
pub const GATED_MORTARS: [(&str, &str); 8] = [
    ("PM-41 82mm", "pm-82_41_mortar_squad_mp"),
    ("HM-38 120mm", "hm-120_38_mortar_squad_mp"),
    ("GrW 34 81mm", "mortar_team_81mm_mp"),
    ("USF M1 81mm", "m1_81mm_mortar_squad_mp"),
    ("UKF M1 81mm", "m1_81mm_mortar_british_squad_mp"),
    ("SdKfz 250/7", "mortar_250_halftrack_squad_mp"),
    ("M21 Mortar Half-track", "m21_mortar_halftrack_squad_mp"),
    ("British 3-inch Mortar Pit", "brit_3_inch_mortar_team_mp"),
];

/// Retail HE barrage cadence bounds: shells `3..=6`, at least this many seconds apart
/// (retail 4.1-8.7 s; never the old 0.7-1.1 s dump).
pub const MIN_HE_SHELL_INTERVAL_SECS: f32 = 3.5;
pub const HE_SHELLS: std::ops::RangeInclusive<u8> = 3..=6;

/// How many tubes fire the barrage `stem`, each the whole salvo: two in the British mortar pit
/// unless the ability is that of a pit with one mortar left.
fn barrage_tubes(stem: &str) -> u8 {
    let pit = stem.starts_with("brit_3_inch_mortar_emplacement_barrage");
    1 + u8::from(pit && !stem.contains("_single"))
}

fn is_he_barrage(archetype: &str) -> bool {
    archetype == "BarrageHe" || archetype == "BarrageDelayedFuse"
}

fn mortar_breakdown(squads: &[SquadKitRecord]) -> Vec<MortarUnit> {
    let mut out = Vec::new();
    for s in squads {
        // Mortar teams, mortar half-tracks and the mortar pit: by blueprint, sim role or name.
        let gate_label = GATED_MORTARS
            .iter()
            .find(|(_, sbps)| *sbps == s.sbps)
            .map(|(l, _)| l.to_string());
        let is_mortar_unit = gate_label.is_some()
            || s.sbps.contains("mortar")
            || s.poz2.role == "Mortar"
            || s.display_name.to_ascii_lowercase().contains("mortar");
        if !is_mortar_unit {
            continue;
        }
        let covered = |stem: &str| {
            s.diff
                .matched_abilities
                .iter()
                .any(|m| m.starts_with(&format!("{stem} <- ")))
        };
        let mut rows = Vec::new();
        for a in &s.retail.abilities {
            let is_mortar_kind = a.archetype.starts_with("barrage")
                || a.archetype == "flare"
                || a.archetype == "hold_fire";
            if !is_mortar_kind || !a.player_visible {
                continue;
            }
            let b = a.barrage_details.iter().find(|b| b.num_salvo.is_some());
            let w = b.and_then(|b| b.weapon.as_ref());
            rows.push(MortarBarrageRow {
                ability: a.stem.clone(),
                name: a.display_name.clone(),
                archetype: a.archetype.clone(),
                activation: a.activation.clone(),
                vet_required: a.vet_required,
                gated_by: a.commander_or_upgrade_required.clone(),
                munitions: a.cost.munition,
                recharge_secs: a.recharge_secs,
                range_max: a.range_max,
                range_min: a.range_min,
                num_salvo: b.and_then(|b| b.num_salvo),
                estimated_shells: b.and_then(|b| b.estimated_shells),
                estimated_shell_interval_secs: w.and_then(|w| w.estimated_shell_interval_secs),
                estimated_duration_secs: b.and_then(|b| b.estimated_duration_secs),
                weapon: w.map(|w| w.stem.clone()).unwrap_or_default(),
                scatter_angle: w.and_then(|w| w.scatter_angle),
                scatter_distance_max: w.and_then(|w| w.scatter_distance_max),
                aoe_radius: w.and_then(|w| w.aoe_radius),
                damage_max: w.and_then(|w| w.damage_max),
                in_poz2: covered(&a.stem),
            });
        }
        // The live kit's barrages, checked against the retail read and the cadence bounds.
        let mut live = Vec::new();
        let mut violations = Vec::new();
        for k in s
            .poz2
            .kit_abilities
            .iter()
            .filter(|k| is_he_barrage(&k.archetype))
        {
            let r = rows.iter().find(|r| r.ability == k.stem);
            let exposed = s
                .poz2
                .abilities
                .iter()
                .any(|a| a.stem == k.stem || a.button_variants.contains(&k.stem));
            // Both tubes of the mortar pit fire the salvo of its twin abilities (BUG-511).
            let tubes = barrage_tubes(&k.stem);
            let retail_shells = r
                .and_then(|r| r.estimated_shells)
                .map(|n| n * f64::from(tubes));
            let retail_interval = r.and_then(|r| r.estimated_shell_interval_secs);
            if gate_label.is_some() {
                if !HE_SHELLS.contains(&(k.shells / tubes)) {
                    violations.push(format!("{}: {} shells (want 3..=6)", k.stem, k.shells));
                }
                if k.shell_interval_secs < MIN_HE_SHELL_INTERVAL_SECS {
                    violations.push(format!(
                        "{}: {:.3}s between shells (want >= {MIN_HE_SHELL_INTERVAL_SECS}s)",
                        k.stem, k.shell_interval_secs
                    ));
                }
                if let Some(rs) = retail_shells
                    && (f64::from(k.shells) - rs).abs() > 0.01
                {
                    violations.push(format!("{}: kit {} shells, retail {rs}", k.stem, k.shells));
                }
                if let Some(ri) = retail_interval
                    && (f64::from(k.shell_interval_secs) - ri).abs() > 0.01
                {
                    violations.push(format!(
                        "{}: kit {:.3}s apart, retail {ri:.3}s",
                        k.stem, k.shell_interval_secs
                    ));
                }
                if !exposed {
                    violations.push(format!("{}: not exposed on the command card", k.stem));
                }
            }
            live.push(LiveKitBarrage {
                stem: k.stem.clone(),
                archetype: k.archetype.clone(),
                shells: k.shells,
                shell_interval_secs: k.shell_interval_secs,
                retail_shells,
                retail_shell_interval_secs: retail_interval,
                exposed,
            });
        }
        if gate_label.is_some() {
            if live.is_empty() {
                violations.push("no HE barrage in the live kit".into());
            }
            match &s.poz2.barrage {
                Some(b) => {
                    let shells_ok = u8::try_from(b.shells).is_ok_and(|n| HE_SHELLS.contains(&n));
                    if !shells_ok || b.interval_secs < MIN_HE_SHELL_INTERVAL_SECS {
                        violations.push(format!(
                            "barrage_spec fires {} shells {:.3}s apart",
                            b.shells, b.interval_secs
                        ));
                    }
                }
                None => violations.push("barrage_spec: no barrage".into()),
            }
        }
        out.push(MortarUnit {
            sbps: s.sbps.clone(),
            faction: s.faction.clone(),
            name: s.display_name.clone(),
            gated_as: gate_label.unwrap_or_default(),
            retail: rows,
            live_kit_barrages: live,
            cadence_violations: violations,
            poz2_barrage: s.poz2.barrage.clone(),
            poz2_abilities: s
                .poz2
                .abilities
                .iter()
                .map(|a| format!("{} [{}] ({})", a.label, a.stem, a.archetype))
                .collect(),
        });
    }
    out
}

// ---------------------------------------------------------------------------------------------
// High-profile regression checks
// ---------------------------------------------------------------------------------------------

/// Retail `squad_engineer_ext` menus `m25_constructions` covers: everything but the
/// base-building `advanced` menu, which `SimCommand::BuildStructure` places.
fn engineer_menu_is_field_construction(menu: &str) -> bool {
    menu != "advanced"
}

/// The construction table as the archive lists it: the rows the hub moved to another
/// builder by JD's call (BUG-232, `poz2_sim::construction::resource_caches::MOVED_CONSTRUCTIONS`: the British caches
/// on the Infantry Section) are checked against their retail builder's menu.
fn audited_constructions() -> Vec<poz2_sim::RetailConstructionRow> {
    let mut table = poz2_sim::offline_retail_constructions().as_ref().clone();
    for row in &mut table {
        if let Some(&(_, retail, _)) = poz2_sim::construction::resource_caches::MOVED_CONSTRUCTIONS
            .iter()
            .find(|&&(ebp, _, sim)| row.spec.ebp == ebp && row.builder_sbps == sim)
        {
            row.builder_sbps = retail.to_string();
        }
    }
    table
}

/// Milestone 25 gate, one check per builder squad: the engineer constructions POZ2
/// builds (`poz2_sim::construction::retail_constructions`, `table`) against the builder's live
/// `squad_engineer_ext` menu as this audit read it from `AttribArchive.sga`. A retail item
/// the table lacks, a table item retail no longer lists, or a price, build time, icon or
/// menu slot that drifted fails the check, so a missing engineer buildable cannot slip
/// through silently.
fn engineer_construction_checks(
    squads: &[SquadKitRecord],
    table: &[poz2_sim::RetailConstructionRow],
) -> Vec<RegressionCheck> {
    let mut builders: Vec<&str> = table.iter().map(|r| r.builder_sbps.as_str()).collect();
    builders.sort_unstable();
    builders.dedup();
    builders
        .into_iter()
        .map(|builder| {
            let problems = match squads.iter().find(|s| s.sbps == builder) {
                None => vec!["builder squad not audited".to_string()],
                Some(record) => {
                    engineer_construction_problems(&record.retail.constructions, table, builder)
                }
            };
            RegressionCheck {
                name: "M25 engineer constructions match squad_engineer_ext".into(),
                sbps: builder.to_string(),
                passed: problems.is_empty(),
                detail: problems.join("; "),
            }
        })
        .collect()
}

/// The Infantry Section's own two retail caches have no table row: they are the same
/// buildings as the Sappers' two, which the sim already puts on its menu (BUG-232).
fn section_cache(builder: &str, ebp: &str) -> bool {
    builder == "tommy_squad_mp" && poz2_sim::construction::resource_caches::SECTION_CACHES.contains(&ebp)
}

/// Every drift between `builder`'s retail construction menus (`retail`, base-building
/// `advanced` menu excluded) and its `table` rows.
fn engineer_construction_problems(
    retail: &[ConstructionKit],
    table: &[poz2_sim::RetailConstructionRow],
    builder: &str,
) -> Vec<String> {
    let mut problems: Vec<String> = Vec::new();
    let retail: Vec<&ConstructionKit> = retail
        .iter()
        .filter(|c| engineer_menu_is_field_construction(&c.menu) && !section_cache(builder, &c.ebp))
        .collect();
    let rows: Vec<&poz2_sim::RetailConstructionRow> =
        table.iter().filter(|r| r.builder_sbps == builder).collect();
    let close = |a: f64, b: f32| (a - f64::from(b)).abs() < 1e-3;
    for c in &retail {
        let Some(row) = rows.iter().find(|r| r.spec.ebp == c.ebp) else {
            problems.push(format!("missing from m25_constructions: {}", c.ebp));
            continue;
        };
        let (mp, mun, fuel) = (row.spec.cost_mp, row.spec.cost_mun, row.spec.cost_fuel);
        if !close(c.cost.manpower, mp) || !close(c.cost.munition, mun) || !close(c.cost.fuel, fuel)
        {
            problems.push(format!(
                "{} cost retail {}/{}/{} vs table {mp}/{mun}/{fuel}",
                c.ebp, c.cost.manpower, c.cost.munition, c.cost.fuel
            ));
        }
        if let Some(t) = c.time_seconds
            && !close(t, row.spec.build_secs)
        {
            problems.push(format!(
                "{} build time retail {t}s vs table {}s",
                c.ebp, row.spec.build_secs
            ));
        }
        if !c.icon_name.is_empty() && c.icon_name != row.spec.icon_name {
            problems.push(format!(
                "{} icon retail {} vs table {}",
                c.ebp, c.icon_name, row.spec.icon_name
            ));
        }
        if c.ui_position.is_some() && ui_raw(c.ui_position) != row.spec.ui_pos_raw {
            problems.push(format!(
                "{} menu slot retail {} vs table {}",
                c.ebp,
                ui_raw(c.ui_position),
                row.spec.ui_pos_raw
            ));
        }
        if !c.ebp_path.is_empty() && c.ebp_path != row.rgd_path {
            problems.push(format!(
                "{} blueprint retail {} vs table {}",
                c.ebp, c.ebp_path, row.rgd_path
            ));
        }
    }
    for row in &rows {
        if !retail.iter().any(|c| c.ebp == row.spec.ebp) {
            problems.push(format!("not on the retail menu any more: {}", row.spec.ebp));
        }
    }
    problems
}

fn regression_checks(squads: &[SquadKitRecord]) -> Vec<RegressionCheck> {
    let mut out = Vec::new();
    let mut check = |name: &str, sbps: &str, f: &dyn Fn(&SquadKitRecord) -> Result<(), String>| {
        let (passed, detail) = match squads.iter().find(|s| s.sbps == sbps) {
            Some(s) => match f(s) {
                Ok(()) => (true, String::new()),
                Err(e) => (false, e),
            },
            None => (false, "squad not audited".into()),
        };
        out.push(RegressionCheck {
            name: name.to_string(),
            sbps: sbps.to_string(),
            passed,
            detail,
        });
    };
    // Everything the live world exposes for the squad: kit stems, card buttons and the
    // legacy and commander upgrade offers.
    fn ability_stems(s: &SquadKitRecord) -> Vec<(&str, &str, &str)> {
        let mut v: Vec<(&str, &str, &str)> = s
            .poz2
            .abilities
            .iter()
            .map(|a| (a.stem.as_str(), a.archetype.as_str(), a.label.as_str()))
            .collect();
        for k in &s.poz2.kit_abilities {
            v.push((k.stem.as_str(), k.archetype.as_str(), ""));
        }
        v
    }
    fn upgrade_keys(s: &SquadKitRecord) -> Vec<String> {
        let mut v: Vec<String> = s
            .poz2
            .upgrades
            .iter()
            .map(|u| format!("{} {} {}", u.stem, u.label, u.archetype).to_ascii_lowercase())
            .collect();
        v.extend(
            s.poz2
                .kit_upgrades
                .iter()
                .map(|k| format!("{} {}", k.stem, k.archetype).to_ascii_lowercase()),
        );
        v.extend(
            s.poz2
                .legacy_upgrades
                .iter()
                .map(|l| format!("legacy {l}").to_ascii_lowercase()),
        );
        v.extend(
            s.poz2
                .commander_upgrades
                .iter()
                .map(|c| format!("{} {} {}", c.id, c.label, c.retail_stem).to_ascii_lowercase()),
        );
        v
    }
    fn exposes(s: &SquadKitRecord, stem: &str) -> bool {
        s.poz2
            .abilities
            .iter()
            .any(|a| a.stem == stem || a.button_variants.iter().any(|v| v == stem))
    }
    fn none_of(
        s: &SquadKitRecord,
        what: &str,
        bad: &dyn Fn(&str, &str, &str) -> bool,
    ) -> Result<(), String> {
        let hits: Vec<String> = ability_stems(s)
            .into_iter()
            .filter(|(stem, arche, label)| bad(stem, arche, label))
            .map(|(stem, arche, _)| format!("{stem} ({arche})"))
            .collect();
        if hits.is_empty() {
            Ok(())
        } else {
            Err(format!("{what}: {}", hits.join(", ")))
        }
    }

    check(
        "Guards Rifle Infantry: zero satchel",
        "guards_troops_mp",
        &|s| {
            none_of(s, "satchel exposed", &|stem, arche, _| {
                arche == "Satchel" || stem.contains("satchel")
            })
        },
    );
    check(
        "Guards Rifle Infantry: zero 7-man",
        "guards_troops_mp",
        &|s| {
            let hits: Vec<String> = upgrade_keys(s)
                .into_iter()
                .filter(|k| {
                    k.contains("sevenman") || k.contains("mobilize") || k.contains("squadsize")
                })
                .collect();
            if hits.is_empty() {
                Ok(())
            } else {
                Err(format!("7-man offered: {hits:?}"))
            }
        },
    );
    check(
        "Guards Rifle Infantry: frag grenade",
        "guards_troops_mp",
        &|s| {
            if exposes(s, "guards_throw_defensive_grenade_mp")
                && s.poz2
                    .kit_abilities
                    .iter()
                    .any(|k| k.archetype == "GrenadeFrag")
            {
                Ok(())
            } else {
                Err("guards_throw_defensive_grenade_mp (GrenadeFrag) not exposed".into())
            }
        },
    );
    check(
        "Guards Rifle Infantry: DP-28 LMG",
        "guards_troops_mp",
        &|s| {
            if s.poz2
                .upgrades
                .iter()
                .any(|u| u.stem.starts_with("guard_dp-28_lmg_package"))
            {
                Ok(())
            } else {
                Err("guard_dp-28_lmg_package* not on squad_retail_upgrades".into())
            }
        },
    );
    check(
        "Guards Rifle Infantry: Button Vehicle",
        "guards_troops_mp",
        &|s| {
            if exposes(s, "button_vehicle_mp") {
                Ok(())
            } else {
                Err("button_vehicle_mp not exposed".into())
            }
        },
    );
    check(
        "Guards Rifle Infantry: Firing Positions (vet 1)",
        "guards_troops_mp",
        &|s| match s.poz2.abilities.iter().find(|a| {
            a.stem == "guard_hit_the_dirt_mp"
                || a.button_variants
                    .iter()
                    .any(|v| v == "guard_hit_the_dirt_mp")
        }) {
            Some(a) if a.stem != "guard_hit_the_dirt_mp" || a.lock_bare.starts_with("Vet") => {
                Ok(())
            }
            Some(a) => Err(format!(
                "guard_hit_the_dirt_mp usable at vet 0 (lock '{}')",
                a.lock_bare
            )),
            None => Err("guard_hit_the_dirt_mp not exposed".into()),
        },
    );
    for (name, sbps) in [
        (
            "M21 Mortar Half-track: zero Calliope rocket barrage",
            "m21_mortar_halftrack_squad_mp",
        ),
        (
            "M7B1 Priest: zero Calliope rocket barrage",
            "m7b1_priest_squad_mp",
        ),
    ] {
        check(name, sbps, &|s| {
            none_of(s, "rocket barrage exposed", &|stem, arche, label| {
                arche == "BarrageRocket"
                    || stem.contains("calliope")
                    || label.to_ascii_lowercase().contains("calliope")
            })
        });
    }
    for (name, sbps) in [
        ("Riflemen: zero smoke grenade", "riflemen_squad_mp"),
        (
            "Royal Engineers (Sappers): zero smoke grenade",
            "sapper_squad_mp",
        ),
        (
            "Assault Engineers: zero smoke grenade",
            "assault_engineer_squad_mp",
        ),
    ] {
        check(name, sbps, &|s| {
            none_of(s, "smoke grenade exposed", &|stem, arche, _| {
                arche == "SmokeGrenade" || (stem.contains("smoke") && stem.contains("grenade"))
            })
        });
    }
    check(
        "Land Mattress: zero Mortar Barrage",
        "brit_land_mattress_launcher_squad_mp",
        &|s| {
            none_of(s, "mortar barrage exposed", &|stem, arche, label| {
                arche == "BarrageHe"
                    || stem.contains("mortar")
                    || label.to_ascii_lowercase().contains("mortar")
            })
        },
    );
    for (name, sbps) in [
        ("Commissar Squad: zero PTRS", "commissar_squad_mp"),
        (
            "Commissar Command Squad: zero PTRS",
            "commissar_commander_squad_mp",
        ),
        ("Partisans (SMG): zero extra PTRS", "partisans_smg_mp"),
        ("Partisans (Rifles): zero extra PTRS", "partisans_rifle_mp"),
        ("Partisans (LMG): zero extra PTRS", "partisans_lmg_mp"),
        ("Partisans (AT): zero extra PTRS", "partisans_squad_mp"),
    ] {
        check(name, sbps, &|s| {
            let retail_ptrs = s
                .retail
                .upgrades
                .iter()
                .any(|u| retail_mp_upgrade(u) && u.stem.contains("ptrs"));
            let hits: Vec<String> = upgrade_keys(s)
                .into_iter()
                .filter(|k| k.contains("ptrs"))
                .collect();
            if hits.is_empty() || retail_ptrs {
                Ok(())
            } else {
                Err(format!("PTRS offered: {hits:?}"))
            }
        });
    }
    out
}

fn summarize(
    squads: &[SquadKitRecord],
    missing_groups: &[ArchetypeGroup],
    mortars: &[MortarUnit],
    regressions: &[RegressionCheck],
) -> Summary {
    let mut by_faction = BTreeMap::new();
    for s in squads {
        *by_faction.entry(s.faction.clone()).or_insert(0) += 1;
    }
    let sum = |f: &dyn Fn(&SquadKitRecord) -> usize| squads.iter().map(f).sum::<usize>();
    Summary {
        squads_audited: squads.len(),
        squads_by_faction: by_faction,
        squads_spawned_in_sim: squads.iter().filter(|s| s.poz2.spawned).count(),
        squads_with_live_kit: squads.iter().filter(|s| s.poz2.live_kit).count(),
        retail_visible_abilities: sum(&|s| {
            s.retail
                .abilities
                .iter()
                .filter(|a| a.player_visible)
                .count()
        }),
        retail_hidden_abilities: sum(&|s| s.retail.hidden_ability_count),
        retail_visible_upgrades: sum(&|s| {
            s.retail
                .upgrades
                .iter()
                .filter(|u| retail_mp_upgrade(u))
                .count()
        }),
        retail_constructions: sum(&|s| s.retail.constructions.len()),
        exposed_ability_buttons: sum(&|s| s.poz2.abilities.len()),
        exposed_upgrades: sum(&|s| s.poz2.upgrades.len()),
        matched_abilities: sum(&|s| s.diff.matched_abilities.len()),
        matched_upgrades: sum(&|s| s.diff.matched_upgrades.len()),
        extra_abilities: sum(&|s| s.diff.extra_abilities.len()),
        extra_upgrades: sum(&|s| s.diff.extra_upgrades.len()),
        missing_active_abilities: sum(&|s| {
            s.diff.missing_abilities.iter().filter(|e| e.active).count()
        }),
        missing_passive_abilities: sum(&|s| {
            s.diff
                .missing_abilities
                .iter()
                .filter(|e| !e.active)
                .count()
        }),
        missing_upgrades: sum(&|s| s.diff.missing_upgrades.len()),
        archetype_or_slot_drift: sum(&|s| s.diff.drift.len()),
        gating_violations: sum(&|s| s.poz2.gating_violations.len()),
        missing_ability_archetypes: missing_groups
            .iter()
            .filter(|g| g.kind == "ability")
            .count(),
        missing_upgrade_archetypes: missing_groups
            .iter()
            .filter(|g| g.kind == "upgrade")
            .count(),
        mortars_gated: mortars.iter().filter(|m| !m.gated_as.is_empty()).count(),
        mortar_cadence_violations: mortars.iter().map(|m| m.cadence_violations.len()).sum(),
        regression_checks: regressions.len(),
        regression_failures: regressions.iter().filter(|r| !r.passed).count(),
    }
}

// ---------------------------------------------------------------------------------------------
// Printing
// ---------------------------------------------------------------------------------------------

pub fn print_summary(summary: &ExportSummary) {
    let a = &summary.audit;
    let t = &a.summary;
    println!("Squad kit audit  : {}", summary.out_path.display());
    println!(
        "Bytes / time     : {} bytes in {} ms",
        summary.bytes, summary.elapsed_ms
    );
    println!(
        "gfx / UCS        : {} / {}",
        if a.gfx_parsed { "parsed" } else { "MISSING" },
        if a.ucs_loaded { "loaded" } else { "MISSING" }
    );
    println!();
    println!(
        "1. Playable squads audited: {} ({})",
        t.squads_audited,
        t.squads_by_faction
            .iter()
            .map(|(f, n)| format!("{f} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    println!(
        "   spawned in sim {}; live RetailSquadKit {}; retail visible abilities {} (hidden {}), MP upgrades {}; constructions {}",
        t.squads_spawned_in_sim,
        t.squads_with_live_kit,
        t.retail_visible_abilities,
        t.retail_hidden_abilities,
        t.retail_visible_upgrades,
        t.retail_constructions
    );
    println!(
        "   exposed by squad_retail_abilities: {} buttons ({} retail abilities matched by stem); squad_retail_upgrades: {} ({} matched)",
        t.exposed_ability_buttons, t.matched_abilities, t.exposed_upgrades, t.matched_upgrades
    );
    println!();
    println!("2. Zero-drift gate");
    let row = |label: &str, n: usize| {
        println!(
            "   {:<38} {:>5}  {}",
            label,
            n,
            if n == 0 { "ok" } else { "DRIFT" }
        );
    };
    row("extra abilities", t.extra_abilities);
    row("extra upgrades", t.extra_upgrades);
    row("missing active abilities", t.missing_active_abilities);
    row("missing passive abilities", t.missing_passive_abilities);
    row("missing upgrades", t.missing_upgrades);
    row("archetype / ui slot drift", t.archetype_or_slot_drift);
    row("vet gating violations", t.gating_violations);
    row("mortar cadence violations", t.mortar_cadence_violations);
    row("regression check failures", t.regression_failures);
    for (title, groups) in [
        ("EXTRA", &a.extra_by_archetype),
        ("MISSING", &a.missing_by_archetype),
    ] {
        for g in groups.iter() {
            println!(
                "   {title} {:<28} {:<8} x{:<3} e.g. {}",
                g.archetype,
                g.kind,
                g.missing_count,
                g.examples
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
        }
    }
    for s in &a.squads {
        for d in &s.diff.drift {
            println!("   DRIFT {}: {d}", s.sbps);
        }
        for g in &s.poz2.gating_violations {
            println!("   GATING {}: {g}", s.sbps);
        }
    }
    println!();
    println!(
        "3. Mortar HE barrage cadence (live RetailSquadKit; shells 3..=6, >= {MIN_HE_SHELL_INTERVAL_SECS}s apart)"
    );
    for m in a.mortars.iter().filter(|m| !m.gated_as.is_empty()) {
        println!(
            "   {:<26} {:<34} {}",
            m.gated_as,
            m.sbps,
            if m.cadence_violations.is_empty() {
                "ok"
            } else {
                "VIOLATION"
            }
        );
        for b in &m.live_kit_barrages {
            println!(
                "     {:<50} {:<18} {} shells every {:.3}s (retail {} / {}s){}",
                b.stem,
                b.archetype,
                b.shells,
                b.shell_interval_secs,
                fmt_opt(b.retail_shells),
                fmt_opt(b.retail_shell_interval_secs),
                if b.exposed { "" } else { "  NOT EXPOSED" }
            );
        }
        if let Some(b) = &m.poz2_barrage {
            println!(
                "     barrage_spec {:<37} {} shells every {:.3}s, range {}, recharge {}s, {} mun",
                b.name, b.shells, b.interval_secs, b.range, b.recharge_secs, b.cost_mun
            );
        }
        for v in &m.cadence_violations {
            println!("     VIOLATION {v}");
        }
    }
    println!();
    println!(
        "4. Regression checks: {} of {} pass",
        t.regression_checks - t.regression_failures,
        t.regression_checks
    );
    for r in &a.regressions {
        println!(
            "   {} {:<52} {}{}",
            if r.passed { "ok  " } else { "FAIL" },
            r.name,
            r.sbps,
            if r.detail.is_empty() {
                String::new()
            } else {
                format!("  ({})", r.detail)
            }
        );
    }
}

fn fmt_opt(v: Option<f64>) -> String {
    v.map(|x| format!("{}", round3(x)))
        .unwrap_or_else(|| "-".into())
}

// ---------------------------------------------------------------------------------------------
// JSON helpers
// ---------------------------------------------------------------------------------------------

fn at<'v>(value: &'v Value, path: &str) -> Option<&'v Value> {
    let mut cur = value;
    for part in path.split('/').filter(|p| !p.is_empty()) {
        cur = match cur {
            Value::Object(map) => map.get(part)?,
            Value::Array(items) => items.iter().find_map(|item| item.get(part))?,
            _ => return None,
        };
    }
    Some(cur)
}

fn num(value: &Value, path: &str) -> Option<f64> {
    at(value, path).and_then(Value::as_f64).map(round3)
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
        row: raw.div_euclid(10),
        col: raw.rem_euclid(10),
    })
}

fn cost_of(value: Option<&Value>) -> Cost {
    let Some(v) = value else {
        return Cost::default();
    };
    Cost {
        manpower: num(v, "manpower").unwrap_or(0.0),
        munition: num(v, "munition").unwrap_or(0.0),
        fuel: num(v, "fuel").unwrap_or(0.0),
        command: num(v, "command").unwrap_or(0.0),
        popcap: num(v, "popcap").unwrap_or(0.0),
    }
}

/// `{"ability": ["a", "b"]}`, `{"ability": "a"}` or `["a"]` -> stems.
fn list_strings(value: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => {
                let s = ref_stem(s);
                if !s.is_empty() && !out.contains(&s) {
                    out.push(s);
                }
            }
            Value::Array(items) => items.iter().for_each(|i| walk(i, out)),
            Value::Object(map) => {
                for (k, child) in map {
                    if k != "$REF" {
                        walk(child, out);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(v) = value {
        walk(v, &mut out);
    }
    out
}

fn deep_strings(value: &Value, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(v: &Value, key: &str, out: &mut Vec<String>) {
        match v {
            Value::Object(map) => {
                for (k, child) in map {
                    if k == key
                        && let Some(s) = child.as_str()
                    {
                        let s = ref_stem(s);
                        if !s.is_empty() && !out.contains(&s) {
                            out.push(s);
                        }
                        continue;
                    }
                    walk(child, key, out);
                }
            }
            Value::Array(items) => items.iter().for_each(|i| walk(i, key, out)),
            _ => {}
        }
    }
    walk(value, key, &mut out);
    out
}

/// Flatten hash-keyed list tables (`{"0x…": [rows]}`, `{"0x…": row}`, `[rows]`) into rows.
fn flatten_rows<'v>(value: &'v Value, out: &mut Vec<&'v Value>) {
    match value {
        Value::Array(items) => {
            for item in items {
                flatten_rows(item, out);
            }
        }
        Value::Object(map) => {
            let is_row = map.keys().any(|k| !k.starts_with("0x") && k != "$REF");
            if is_row {
                out.push(value);
            } else {
                for child in map.values() {
                    flatten_rows(child, out);
                }
            }
        }
        _ => {}
    }
}

fn scalars(value: &Value) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    if let Value::Object(map) = value {
        for (k, v) in map {
            if let Some(f) = v.as_f64() {
                out.push((k.clone(), round3(f)));
            } else if let Some(b) = v.as_bool() {
                out.push((k.clone(), f64::from(u8::from(b))));
            }
        }
    }
    out
}

/// The `info` table of a `*_ui_ext` (first table holding `screen_name` or `icon_name`).
fn find_info(value: &Value) -> Option<&Value> {
    match value {
        Value::Object(map) => {
            if map.contains_key("screen_name") || map.contains_key("icon_name") {
                return Some(value);
            }
            if let Some(found) = map.get("info").and_then(find_info) {
                return Some(found);
            }
            map.values().find_map(find_info)
        }
        Value::Array(items) => items.iter().find_map(find_info),
        _ => None,
    }
}

fn loadout_of(doc: &Value) -> Vec<(String, f64)> {
    let mut rows = Vec::new();
    if let Some(list) = at(doc, "squad_loadout_ext/unit_list") {
        flatten_rows(list, &mut rows);
    }
    let mut out: Vec<(String, f64)> = Vec::new();
    for row in rows {
        let ebp = ref_stem(&text(row, "type"));
        if ebp.is_empty() {
            continue;
        }
        let n = num(row, "num").unwrap_or(1.0);
        if let Some(e) = out.iter_mut().find(|(s, _)| *s == ebp) {
            e.1 += n;
        } else {
            out.push((ebp, n));
        }
    }
    out
}

fn hardpoint_weapons(edoc: &Value) -> Vec<String> {
    let mut rows = Vec::new();
    if let Some(h) = at(edoc, "combat_ext/hardpoints") {
        flatten_rows(h.get("hardpoint").unwrap_or(h), &mut rows);
    }
    rows.iter()
        .filter(|r| r.get("weapon_table").is_some())
        .map(|r| {
            r.get("weapon_table")
                .map(|t| {
                    deep_strings(t, "weapon")
                        .into_iter()
                        .next()
                        .unwrap_or_default()
                })
                .unwrap_or_default()
        })
        .collect()
}

fn recrew_info(edoc: &Value, fcode: &str) -> (Option<f64>, Option<f64>, Option<f64>) {
    let Some(ext) = edoc.get("recrewable_ext") else {
        return (None, None, None);
    };
    let mut rows = Vec::new();
    if let Some(list) = ext.get("race_list") {
        flatten_rows(list, &mut rows);
    }
    let row = rows
        .iter()
        .find(|r| text(r, "ext_key") == fcode)
        .or(rows.first());
    let Some(row) = row else {
        return (None, None, None);
    };
    let info = row.get("info").unwrap_or(row);
    (
        num(info, "recrew_max_squad_size"),
        num(info, "min_capture_crew_size"),
        num(info, "max_capture_crew_size"),
    )
}

fn squad_types(doc: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(t) = doc.get("squad_type_ext") {
        out = list_strings(Some(t));
    }
    out.iter().map(|s| s.to_ascii_lowercase()).collect()
}

fn entity_types(doc: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(t) = doc.get("type_ext") {
        out = list_strings(Some(t));
    }
    out.iter().map(|s| s.to_ascii_lowercase()).collect()
}

/// Exact unit / squad type tokens that mark a vehicle (`tank_detection` is infantry).
fn is_vehicle_type(t: &str) -> bool {
    matches!(
        t,
        "vehicle"
            | "tank"
            | "light_vehicle"
            | "heavy_vehicle"
            | "armour"
            | "armor"
            | "halftrack"
            | "light_armour"
            | "heavy_armour"
    )
}

fn round3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn ref_stem(raw: &str) -> String {
    let s = raw.trim();
    let last = s.rsplit(['\\', '/']).next().unwrap_or(s);
    last.trim_end_matches(".lua")
        .trim_end_matches(".rgd")
        .to_string()
}

fn stem_of(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".rgd").unwrap_or(name)
}

fn push_unique(out: &mut Vec<String>, value: String) {
    if !out.contains(&value) {
        out.push(value);
    }
}

fn faction_code(f: Faction) -> &'static str {
    match f {
        Faction::Soviet => "soviet",
        Faction::Wehrmacht => "german",
        Faction::UsForces => "aef",
        Faction::Okw => "west_german",
        Faction::British => "british",
    }
}

fn faction_index(f: Faction) -> u8 {
    match f {
        Faction::Soviet => 0,
        Faction::Wehrmacht => 1,
        Faction::UsForces => 2,
        Faction::Okw => 3,
        Faction::British => 4,
    }
}

fn faction_ord(code: &str) -> u8 {
    match code {
        "soviet" => 0,
        "german" => 1,
        "aef" => 2,
        "west_german" => 3,
        "british" => 4,
        _ => 9,
    }
}

/// Race folder of an attrib path (`…/races/<race>/…` or `attrib/<kind>/<race>/…`).
fn faction_code_of_path(path: &str) -> Option<&'static str> {
    let parts: Vec<&str> = path.split('/').collect();
    let race = parts
        .iter()
        .position(|p| *p == "races")
        .and_then(|i| parts.get(i + 1))
        .or_else(|| parts.get(2))?;
    match *race {
        "soviet" => Some("soviet"),
        "german" => Some("german"),
        "aef" => Some("aef"),
        "west_german" => Some("west_german"),
        "british" => Some("british"),
        _ => None,
    }
}

fn faction_of_path(path: &str) -> Option<Faction> {
    match faction_code_of_path(path)? {
        "soviet" => Some(Faction::Soviet),
        "german" => Some(Faction::Wehrmacht),
        "aef" => Some(Faction::UsForces),
        "west_german" => Some(Faction::Okw),
        "british" => Some(Faction::British),
        _ => None,
    }
}

/// AI, campaign, scenario and test copies that must not shadow the multiplayer file.
fn is_noise(path: &str) -> bool {
    path.starts_with("attrib/ai_")
        || [
            "/campaign/",
            "/sp/",
            "/scenario",
            "/test",
            "/dev/",
            "/theater_of_war/",
            "/tow/",
            "/fatality/",
        ]
        .iter()
        .any(|w| path.contains(w))
}

// ---------------------------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------------------------

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<u64> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let file =
        File::create(path).with_context(|| format!("failed to create {}", path.display()))?;
    let mut writer = BufWriter::new(file);
    serde_json::to_writer_pretty(&mut writer, value)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(std::fs::metadata(path)?.len())
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn normalize_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn output_is_inside_repo(path: &Path) -> bool {
    let root = normalize_path(&repo_root());
    let root = root.canonicalize().unwrap_or(root);
    let mut target = normalize_path(path);
    // Resolve symlinks on the deepest existing ancestor.
    let mut tail = Vec::new();
    while !target.exists() {
        let Some(name) = target.file_name().map(|n| n.to_os_string()) else {
            break;
        };
        tail.push(name);
        if !target.pop() {
            break;
        }
    }
    let mut resolved = target.canonicalize().unwrap_or(target);
    for name in tail.into_iter().rev() {
        resolved.push(name);
    }
    resolved.starts_with(&root)
}

fn ensure_output_outside_repo(path: &Path) -> Result<()> {
    if output_is_inside_repo(path) {
        bail!(
            "refusing to write {} inside the git repo; pick a path outside it",
            path.display()
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The retail menu rows `table` describes, as this audit reads them (tests).
    fn kits_from_table(
        table: &[poz2_sim::RetailConstructionRow],
        builder: &str,
    ) -> Vec<ConstructionKit> {
        table
            .iter()
            .filter(|r| r.builder_sbps == builder)
            .map(|r| ConstructionKit {
                menu: "basic".into(),
                ebp: r.spec.ebp.clone(),
                ebp_path: r.rgd_path.clone(),
                display_name: r.spec.display_name.clone(),
                icon_name: r.spec.icon_name.clone(),
                icon_in_gfx: true,
                ui_position: Some(UiPos {
                    raw: i64::from(r.spec.ui_pos_raw),
                    row: i64::from(r.spec.ui_pos_raw / 10),
                    col: i64::from(r.spec.ui_pos_raw % 10),
                }),
                cost: Cost {
                    manpower: f64::from(r.spec.cost_mp),
                    munition: f64::from(r.spec.cost_mun),
                    fuel: f64::from(r.spec.cost_fuel),
                    ..Cost::default()
                },
                time_seconds: Some(f64::from(r.spec.build_secs)),
                commander_or_tech_required: r.spec.req_upgrades.clone(),
            })
            .collect()
    }

    #[test]
    fn engineer_construction_check_catches_missing_and_drifted_buildables() {
        let table = audited_constructions();
        assert_eq!(
            table.len(),
            125,
            "125 retail field-construction menu items (Milestone 69)"
        );
        let builders = [
            "combat_engineer_squad_mp",
            "pioneer_squad_mp",
            "rear_echelon_squad_mp",
            "assault_pioneer_squad_mp",
            "sapper_squad_mp",
            "riflemen_squad_mp",
        ];
        let per_builder: Vec<usize> = builders
            .iter()
            .map(|b| table.iter().filter(|r| r.builder_sbps == *b).count())
            .collect();
        assert_eq!(per_builder, vec![12, 12, 8, 9, 11, 5]);
        // Milestone 69 (BUG-276): the line infantry's own `[B]` menus, the Grenadiers' bunker
        // first among them.
        assert!(
            table
                .iter()
                .any(|r| r.builder_sbps == "grenadier_squad_mp" && r.spec.ebp == "bunker_mp"),
            "Grenadiers build bunkers"
        );
        for builder in builders {
            let mut kits = kits_from_table(&table, builder);
            // The base-building menu is `BuildStructure`'s, never a table row.
            kits.push(ConstructionKit {
                menu: "advanced".into(),
                ebp: "barracks_mp".into(),
                ..kits[0].clone()
            });
            assert!(
                engineer_construction_problems(&kits, &table, builder).is_empty(),
                "{builder}"
            );
        }
        let builder = "combat_engineer_squad_mp";
        // A retail item the table lacks (a future PMD-7) fails the gate.
        let mut kits = kits_from_table(&table, builder);
        kits.push(ConstructionKit {
            ebp: "pmd7_mines_mp".into(),
            ..kits[0].clone()
        });
        let problems = engineer_construction_problems(&kits, &table, builder);
        assert_eq!(
            problems,
            vec!["missing from m25_constructions: pmd7_mines_mp".to_string()]
        );
        // A dropped retail item and a price change fail it too.
        let mut kits = kits_from_table(&table, builder);
        kits.retain(|c| c.ebp != "light_anti_vehicle_mines");
        let pmd6 = kits
            .iter_mut()
            .find(|c| c.ebp == "anti_personnel_mines")
            .unwrap();
        pmd6.cost.munition = 15.0;
        pmd6.time_seconds = Some(12.0);
        let problems = engineer_construction_problems(&kits, &table, builder).join("\n");
        assert!(
            problems.contains("anti_personnel_mines cost retail 0/15/0"),
            "{problems}"
        );
        assert!(
            problems.contains("anti_personnel_mines build time retail 12s"),
            "{problems}"
        );
        assert!(
            problems.contains("not on the retail menu any more: light_anti_vehicle_mines"),
            "{problems}"
        );
        // An unaudited builder fails rather than passing silently.
        let checks = engineer_construction_checks(&[], &table);
        assert_eq!(
            checks.len(),
            25,
            "one check per builder, line infantry included (M69)"
        );
        assert!(checks.iter().all(|c| !c.passed));
    }

    #[test]
    fn live_archive_guards_mortars_and_totals() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping squad kit audit: Company of Heroes 2 install not found");
            return;
        };
        let vfs =
            Vfs::mount(&dir, "english").unwrap_or_else(|e| panic!("mount {}: {e}", dir.display()));
        let audit = run_squad_kit_audit(&vfs, &dir, "english").expect("squad kit audit");
        // Milestone 25: all engineer menu items of the five builders match the archive;
        // Milestone 57 adds the Riflemen's five (BUG-121), Milestone 69 every other squad
        // with a menu (BUG-276): 125 in all.
        let construction_checks: Vec<&RegressionCheck> = audit
            .regressions
            .iter()
            .filter(|r| r.name == "M25 engineer constructions match squad_engineer_ext")
            .collect();
        assert_eq!(
            construction_checks.len(),
            25,
            "every squad with a construction menu (M69)"
        );
        for check in construction_checks {
            assert!(check.passed, "{}: {}", check.sbps, check.detail);
        }
        let live_items: usize = audit
            .squads
            .iter()
            .filter(|s| {
                audited_constructions()
                    .iter()
                    .any(|r| r.builder_sbps == s.sbps)
            })
            .map(|s| {
                s.retail
                    .constructions
                    .iter()
                    .filter(|c| {
                        engineer_menu_is_field_construction(&c.menu)
                            && !section_cache(&s.sbps, &c.ebp)
                    })
                    .count()
            })
            .sum();
        assert_eq!(live_items, 125, "retail field-construction menu items");
        assert!(
            audit.summary.squads_audited >= 150,
            "only {} squads",
            audit.summary.squads_audited
        );
        assert_eq!(
            audit.summary.squads_audited,
            audit.summary.squads_spawned_in_sim
        );
        assert_eq!(audit.summary.squads_by_faction.len(), 5);
        let squad = |stem: &str| {
            audit
                .squads
                .iter()
                .find(|s| s.sbps == stem)
                .unwrap_or_else(|| panic!("missing {stem}"))
        };
        // Guards: retail RGD-33 frag, Button Vehicle, Vet 1 Firing Positions; no satchel.
        let guards = squad("guards_troops_mp");
        let visible: Vec<&str> = guards
            .retail
            .abilities
            .iter()
            .filter(|a| a.player_visible)
            .map(|a| a.stem.as_str())
            .collect();
        assert!(
            visible.contains(&"guards_throw_defensive_grenade_mp"),
            "{visible:?}"
        );
        assert!(visible.contains(&"button_vehicle_mp"), "{visible:?}");
        let firing = guards
            .retail
            .abilities
            .iter()
            .find(|a| a.stem == "guard_hit_the_dirt_mp")
            .expect("firing positions");
        assert_eq!(firing.vet_required, Some(1.0));
        assert_eq!(firing.activation, "toggle");
        assert!(
            !guards
                .retail
                .abilities
                .iter()
                .any(|a| a.archetype == "satchel_charge")
        );
        // PM-41: HE barrage fires 4 salvos of the hardpoint-2 barrage weapon; Flare costs 30.
        let pm41 = squad("pm-82_41_mortar_squad_mp");
        let he = pm41
            .retail
            .abilities
            .iter()
            .find(|a| a.stem == "sync_mortar_barrage_mp")
            .expect("pm-41 barrage");
        let action = he
            .barrage_details
            .iter()
            .find(|b| b.num_salvo.is_some())
            .expect("salvo");
        assert_eq!(action.num_salvo, Some(4.0));
        assert_eq!(action.use_hardpoint, Some(2));
        let weapon = action.weapon.as_ref().expect("barrage weapon");
        assert_eq!(weapon.stem, "pm41_82mm_mortar_barrage_mp");
        assert!(weapon.estimated_shell_interval_secs.unwrap_or(0.0) > 3.0);
        assert_eq!(he.range_max, Some(80.0));
        let flare = pm41
            .retail
            .abilities
            .iter()
            .find(|a| a.archetype == "barrage_flare")
            .expect("pm-41 flare");
        assert_eq!(flare.cost.munition, 30.0);
        assert!(
            audit
                .mortars
                .iter()
                .any(|m| m.sbps == "pm-82_41_mortar_squad_mp")
        );
    }

    #[test]
    fn refuses_output_inside_repo() {
        let inside = repo_root().join("target/squad-kit-audit.json");
        assert!(output_is_inside_repo(&inside));
        assert!(ensure_output_outside_repo(&inside).is_err());
        let nested = repo_root().join("crates/../docs/x.json");
        assert!(output_is_inside_repo(&nested));
        assert!(!output_is_inside_repo(&crate::research_paths::expand(DEFAULT_OUT)));
    }

    #[test]
    fn classifies_mortar_barrages_and_grenades() {
        assert_eq!(
            classify_ability(
                "sync_mortar_barrage_mp mortar barrage",
                "targeted",
                true,
                false
            ),
            "barrage_he"
        );
        assert_eq!(
            classify_ability(
                "smoke_sync_mortar_barrage_mp smoke barrage",
                "targeted",
                true,
                false
            ),
            "barrage_smoke"
        );
        assert_eq!(
            classify_ability(
                "mortar_fire_flares_ability_mp fire flares",
                "targeted",
                true,
                false
            ),
            "barrage_flare"
        );
        assert_eq!(
            classify_ability("mortar_team_incendiary_barrage_mp", "targeted", true, false),
            "barrage_incendiary"
        );
        assert_eq!(
            classify_ability("mortar counter barrage", "toggle", false, false),
            "barrage_counter_battery"
        );
        assert_eq!(
            classify_ability("kaytusha_rocket_truck_barrage_mp", "targeted", true, true),
            "barrage_rocket"
        );
        assert_eq!(
            classify_ability(
                "guards_throw_defensive_grenade_mp f1 grenade",
                "targeted",
                false,
                false
            ),
            "grenade_frag"
        );
        assert_eq!(
            classify_ability("satchel charge", "targeted", false, false),
            "satchel_charge"
        );
        assert_eq!(
            classify_ability("molotov cocktail", "targeted", false, false),
            "grenade_incendiary"
        );
        assert_eq!(
            classify_ability("rpg-43 anti-tank grenade", "targeted", false, false),
            "at_grenade"
        );
        assert_eq!(
            classify_ability("button_vehicle_mp", "targeted", false, false),
            "spotting_mark_target"
        );
        assert_eq!(
            classify_ability(
                "guard_hit_the_dirt_mp firing positions",
                "toggle",
                false,
                false
            ),
            "stance_toggle"
        );
        assert_eq!(
            classify_ability("vehicle smoke launcher", "timed", false, true),
            "vehicle_smoke"
        );
        assert_eq!(
            classify_ability("hvap rounds", "timed", false, true),
            "special_rounds_anti_tank"
        );
    }

    #[test]
    fn requirements_follow_negation_and_vet() {
        let v = json!({
            "required_squad_veterancy": {"$REF": "requirements\\required_squad_veterancy.lua", "veterancy_rank": 1.0},
            "required_not": {"$REF": "requirements\\required_not.lua", "requirement_table": {
                "required_player_upgrade": {"$REF": "requirements\\required_player_upgrade.lua", "upgrade_name": "upgrade\\soviet\\x\\blocked.lua"}
            }},
            "required_player_upgrade": [{"$REF": "requirements\\required_player_upgrade.lua", "upgrade_name": "upgrade\\soviet\\x\\commander_thing.lua"}]
        });
        let mut r = Requirements::default();
        walk_requirements(&v, false, &mut r);
        assert_eq!(r.vet_required, Some(1.0));
        assert_eq!(r.player_upgrades, vec!["commander_thing".to_string()]);
        assert_eq!(r.forbidden_upgrades, vec!["blocked".to_string()]);
    }

    #[test]
    fn barrage_actions_capture_salvo_and_hardpoint() {
        let v = json!({"start_target_actions": {"artillery_attack": {
            "$REF": "action\\artillery_attack.lua", "num_salvo": 4.0, "use_hardpoint": 2.0, "id": 5
        }}});
        let mut out = Vec::new();
        collect_barrage_actions(&v, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].action, "artillery_attack");
        assert_eq!(out[0].num_salvo, Some(4.0));
        assert_eq!(out[0].use_hardpoint, Some(2));
        assert!(!out[0].numbers.contains_key("id"));
    }

    #[test]
    fn list_strings_reads_single_and_list_forms() {
        let one = json!({"ability": "a_mp"});
        let many = json!({"ability": ["a_mp", "b_mp", "a_mp"]});
        assert_eq!(list_strings(Some(&one)), vec!["a_mp"]);
        assert_eq!(list_strings(Some(&many)), vec!["a_mp", "b_mp"]);
    }

    fn retail_ability(stem: &str, arche: &str, pos: i64) -> AbilityKit {
        AbilityKit {
            stem: stem.into(),
            rgd_path: String::new(),
            sources: vec![],
            display_name: stem.into(),
            icon_name: "icon".into(),
            icon_in_gfx: true,
            ui_position: Some(UiPos {
                raw: pos,
                row: pos / 10,
                col: pos % 10,
            }),
            cost: Cost::default(),
            recharge_secs: None,
            duration_secs: None,
            range_min: None,
            range_max: None,
            vet_required: None,
            commander_or_upgrade_required: vec![],
            requirements: Requirements::default(),
            activation: "targeted".into(),
            player_visible: true,
            hidden_reason: String::new(),
            archetype: arche.into(),
            barrage_details: vec![],
        }
    }

    fn kit_entry(stem: &str, arche: &str, pos: u32) -> KitEntry {
        KitEntry {
            stem: stem.into(),
            archetype: arche.into(),
            ui_pos_raw: pos,
            passive: false,
            shells: 0,
            shell_interval_secs: 0.0,
        }
    }

    fn button(stem: &str, arche: &str, pos: u32, variants: &[&str]) -> SimAbility {
        SimAbility {
            stem: stem.into(),
            archetype: arche.into(),
            label: stem.into(),
            ui_pos_raw: pos,
            passive: false,
            vet_required: 0,
            button_variants: variants.iter().map(|s| s.to_string()).collect(),
            shells: 0,
            shell_interval_secs: 0.0,
            lock_bare: String::new(),
            lock_unlocked: String::new(),
        }
    }

    fn retail_kit(abilities: Vec<AbilityKit>) -> RetailKit {
        RetailKit {
            abilities,
            upgrades: vec![],
            constructions: vec![],
            crew_and_weapon_slots: CrewAndSlots {
                squad_models: 6.0,
                loadout: vec![],
                squad_item_slots: Some(2.0),
                can_pick_up_items: Some(false),
                squad_upgrade_slots: None,
                recrewable: false,
            },
            hidden_ability_count: 0,
            hidden_upgrade_count: 0,
            entity_standard_upgrades: vec![],
        }
    }

    fn sim_kit(kit: Vec<KitEntry>, abilities: Vec<SimAbility>) -> SimKit {
        SimKit {
            spawned: true,
            blueprint_source: "test".into(),
            display_name: "Guards".into(),
            role: "EliteInfantry".into(),
            models: 6,
            weapon_slots_max: 2,
            live_kit: true,
            kit_sbps: "guards_troops_mp".into(),
            kit_abilities: kit,
            kit_upgrades: vec![],
            hidden_upgrades: vec![],
            abilities,
            upgrades: vec![],
            legacy_upgrades: vec![],
            commander_upgrades: vec![],
            gating_violations: vec![],
            constructions: vec![],
            barrage: None,
        }
    }

    #[test]
    fn diff_matches_by_exact_stem_and_folds_button_variants() {
        let retail = retail_kit(vec![
            retail_ability("frag_mp", "grenade_frag", 0),
            retail_ability("frag_vet_mp", "grenade_frag", 0),
            retail_ability("button_vehicle_mp", "spotting_mark_target", 1),
        ]);
        let sim = sim_kit(
            vec![
                kit_entry("frag_mp", "GrenadeFrag", 0),
                kit_entry("frag_vet_mp", "GrenadeFrag", 0),
                kit_entry("button_vehicle_mp", "SpotttingTypo", 1),
            ],
            vec![
                button("frag_mp", "GrenadeFrag", 0, &["frag_mp", "frag_vet_mp"]),
                button(
                    "button_vehicle_mp",
                    "SpotttingTypo",
                    1,
                    &["button_vehicle_mp"],
                ),
            ],
        );
        let d = diff_kits(&retail, &sim);
        assert!(d.extra_abilities.is_empty(), "{:?}", d.extra_abilities);
        assert!(d.missing_abilities.is_empty(), "{:?}", d.missing_abilities);
        assert_eq!(d.matched_abilities.len(), 3);
        // `spotting_mark_target` + a `button` stem folds to SpecialRoundsAntiTank.
        assert_eq!(d.drift.len(), 1, "{:?}", d.drift);
        assert!(d.drift[0].contains("button_vehicle_mp"));
    }

    #[test]
    fn diff_flags_extra_and_missing_stems() {
        let retail = retail_kit(vec![
            retail_ability("frag_mp", "grenade_frag", 0),
            retail_ability("firing_positions_mp", "stance_toggle", 2),
        ]);
        let sim = sim_kit(
            vec![
                kit_entry("frag_mp", "GrenadeFrag", 0),
                kit_entry("satchel_mp", "Satchel", 3),
                kit_entry("firing_positions_mp", "StanceToggle", 2),
            ],
            // Firing Positions is in the kit but not on the card.
            vec![
                button("frag_mp", "GrenadeFrag", 0, &["frag_mp"]),
                button("satchel_mp", "Satchel", 3, &["satchel_mp"]),
            ],
        );
        let d = diff_kits(&retail, &sim);
        assert_eq!(d.extra_abilities.len(), 1, "{:?}", d.extra_abilities);
        assert_eq!(d.extra_abilities[0].stem, "satchel_mp");
        assert_eq!(d.missing_abilities.len(), 1);
        assert_eq!(d.missing_abilities[0].stem, "firing_positions_mp");
        assert!(
            d.missing_abilities[0]
                .note
                .contains("not on squad_retail_abilities")
        );
    }

    #[test]
    fn legacy_rack_pickups_need_a_retail_pickup_squad() {
        let mut retail = retail_kit(vec![]);
        let mut sim = sim_kit(vec![], vec![]);
        sim.legacy_upgrades = vec!["Bar".into(), "SevenMan".into()];
        let d = diff_kits(&retail, &sim);
        let stems: Vec<&str> = d.extra_upgrades.iter().map(|e| e.stem.as_str()).collect();
        assert_eq!(stems, vec!["legacy:Bar", "legacy:SevenMan"]);
        retail.crew_and_weapon_slots.can_pick_up_items = Some(true);
        let d = diff_kits(&retail, &sim);
        let stems: Vec<&str> = d.extra_upgrades.iter().map(|e| e.stem.as_str()).collect();
        assert_eq!(stems, vec!["legacy:SevenMan"]);
    }

    /// M31: the M5 Half-track's Quad .50 package lives on its entity blueprint
    /// (`upgrade_ext/standard_upgrades`), and that row backs the sim's legacy QuadFifty.
    #[test]
    fn entity_standard_upgrade_backs_the_legacy_quad_fifty() {
        let mut retail = retail_kit(vec![]);
        let mut sim = sim_kit(vec![], vec![]);
        sim.legacy_upgrades = vec!["QuadFifty".into()];
        let d = diff_kits(&retail, &sim);
        assert_eq!(d.extra_upgrades.len(), 1, "no entity row: flagged");
        retail.entity_standard_upgrades.push(UpgradeKit {
            stem: "m5_halftrack_72k_aa_gun_package_mp".into(),
            rgd_path: String::new(),
            sources: vec!["entity_standard:m5_halftrack_mp".into()],
            display_name: "M17 Quad .50 AA".into(),
            icon_name: "quad".into(),
            icon_in_gfx: true,
            ui_position: None,
            cost: Cost::default(),
            time_seconds: Some(30.0),
            slot_item_size: None,
            slot_items_granted: vec![],
            vet_required: None,
            commander_or_tech_required: vec![],
            requirements: Requirements::default(),
            player_visible: true,
            archetype: "vehicle_package".into(),
        });
        let d = diff_kits(&retail, &sim);
        assert!(d.extra_upgrades.is_empty(), "{:?}", d.extra_upgrades);
        assert!(
            d.missing_upgrades.is_empty(),
            "the quad package is not demanded from the kit"
        );
    }

    /// Stage 3's permanent hard zero-drift gate: every playable multiplayer squad's live
    /// POZ2 kit equals its retail card in JD's Steam install, mortar barrages keep the
    /// retail cadence, and the high-profile regressions stay fixed. Writes the report to
    /// the audit cache. Skips only when no Company of Heroes 2 install is found.
    #[test]
    fn zero_drift_across_all_163_playable_squads() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else {
            eprintln!("skipping zero-drift gate: Company of Heroes 2 install not found");
            return;
        };
        let vfs =
            Vfs::mount(&dir, "english").unwrap_or_else(|e| panic!("mount {}: {e}", dir.display()));
        let out = crate::research_paths::expand(DEFAULT_OUT);
        let report = if out.parent().is_some_and(Path::is_dir) {
            export_squad_kit_audit(&vfs, &dir, "english", &out)
                .expect("squad kit audit")
                .audit
        } else {
            run_squad_kit_audit(&vfs, &dir, "english").expect("squad kit audit")
        };
        let s = &report.summary;
        // Collect every gate failure so one run names all the drift.
        let mut fails: Vec<String> = Vec::new();
        let mut gate = |ok: bool, what: String| {
            if !ok {
                fails.push(what);
            }
        };
        let entries = |missing: bool| {
            report
                .squads
                .iter()
                .flat_map(|q| {
                    let (a, u) = if missing {
                        (&q.diff.missing_abilities, &q.diff.missing_upgrades)
                    } else {
                        (&q.diff.extra_abilities, &q.diff.extra_upgrades)
                    };
                    a.iter()
                        .chain(u.iter())
                        .map(move |e| format!("{}: {} [{}] {}", q.sbps, e.name, e.stem, e.note))
                })
                .collect::<Vec<_>>()
        };
        gate(
            s.squads_audited >= 163,
            format!("only {} squads audited", s.squads_audited),
        );
        gate(
            s.squads_spawned_in_sim == s.squads_audited,
            format!(
                "{} of {} squads spawned",
                s.squads_spawned_in_sim, s.squads_audited
            ),
        );
        gate(
            s.squads_with_live_kit == s.squads_audited,
            format!(
                "{} of {} squads have a live RetailSquadKit",
                s.squads_with_live_kit, s.squads_audited
            ),
        );
        gate(
            s.extra_abilities == 0,
            format!("{} extra abilities", s.extra_abilities),
        );
        gate(
            s.extra_upgrades == 0,
            format!("{} extra upgrades", s.extra_upgrades),
        );
        gate(
            s.missing_active_abilities == 0,
            format!("{} missing active abilities", s.missing_active_abilities),
        );
        gate(
            s.missing_passive_abilities == 0,
            format!("{} missing passive abilities", s.missing_passive_abilities),
        );
        gate(
            s.missing_upgrades == 0,
            format!("{} missing upgrades", s.missing_upgrades),
        );
        for e in entries(false) {
            gate(false, format!("EXTRA {e}"));
        }
        for e in entries(true) {
            gate(false, format!("MISSING {e}"));
        }
        for q in &report.squads {
            for d in &q.diff.drift {
                gate(false, format!("DRIFT {}: {d}", q.sbps));
            }
            for g in &q.poz2.gating_violations {
                gate(false, format!("GATING {}: {g}", q.sbps));
            }
        }

        // Every gated mortar is audited and fires its HE barrage at the retail cadence.
        for (label, sbps) in GATED_MORTARS {
            let Some(m) = report.mortars.iter().find(|m| m.sbps == sbps) else {
                gate(false, format!("MORTAR {label} ({sbps}) not audited"));
                continue;
            };
            gate(
                !m.live_kit_barrages.is_empty(),
                format!("MORTAR {label}: no HE barrage in the live kit"),
            );
            for b in &m.live_kit_barrages {
                gate(
                    b.shell_interval_secs >= MIN_HE_SHELL_INTERVAL_SECS,
                    format!(
                        "MORTAR {label} {}: {}s between shells",
                        b.stem, b.shell_interval_secs
                    ),
                );
                gate(
                    HE_SHELLS.contains(&(b.shells / barrage_tubes(&b.stem))),
                    format!("MORTAR {label} {}: {} shells", b.stem, b.shells),
                );
            }
            match &m.poz2_barrage {
                Some(spec) => {
                    gate(
                        spec.interval_secs >= MIN_HE_SHELL_INTERVAL_SECS,
                        format!(
                            "MORTAR {label}: barrage_spec {}s between shells",
                            spec.interval_secs
                        ),
                    );
                    gate(
                        (3..=6).contains(&spec.shells),
                        format!("MORTAR {label}: barrage_spec {} shells", spec.shells),
                    );
                }
                None => gate(false, format!("MORTAR {label}: no barrage_spec")),
            }
            for v in &m.cadence_violations {
                gate(false, format!("MORTAR {label}: {v}"));
            }
        }
        gate(
            s.mortars_gated == GATED_MORTARS.len(),
            format!(
                "{} of {} mortars gated",
                s.mortars_gated,
                GATED_MORTARS.len()
            ),
        );

        gate(
            s.regression_checks >= 18,
            format!("only {} regression checks", s.regression_checks),
        );
        for r in report.regressions.iter().filter(|r| !r.passed) {
            gate(
                false,
                format!("REGRESSION {} ({}): {}", r.name, r.sbps, r.detail),
            );
        }
        assert!(
            fails.is_empty(),
            "squad kit zero-drift gate: {} failure(s) across {} squads\n{}",
            fails.len(),
            s.squads_audited,
            fails.join("\n")
        );
    }
}
