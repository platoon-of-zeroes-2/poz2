//! All-five-faction retail discrepancy auditor.
//!
//! Compares the simulation tables POZ2 actually spends
//! ([`building_cost_for_faction`], [`building_build_time`], [`TechUpgrade::cost_for_faction`],
//! [`SquadUpgrade::cost`], [`role_cost`], and the [`ArmyStatsDb`] blueprint
//! behind each [`SquadRole`]) with `retail-truth-all-factions.json` from
//! `poz2 export-truth`. Squad hit points, model count, and speed are not
//! in that JSON; when a VFS is mounted they are read from the squad's loadout
//! entity in `AttribArchive.sga`.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use poz2_rgd::{RgdFile, RgdValue};
use poz2_sim::stats::{ArmyStatsDb, SquadAbilitySpec, extended_roster_sbps};
use poz2_sim::{
    BuildingKind, Faction, SquadRole, SquadUpgrade, TechUpgrade, UnitBlueprintStats, UnitVariant,
    building_build_secs_for_faction, building_cost_for_faction, role_cost, variant_blueprint,
};
use poz2_vfs::Vfs;
use serde::Serialize;

/// Default report path. It lives next to the retail truth dump, outside the git repo.
pub const DEFAULT_REPORT_OUT: &str =
    "~/data-home/ai-data/opencoh2-decompile/parity-audit-report.json";

const SCHEMA: &str = "opencoh2.parity-audit.v1";
const COST_TOL: f64 = 0.51;
const SPEED_TOL: f64 = 0.05;
/// A faction JSON with at least this many squads is a full roster. Smaller
/// fixtures are partial, so a missing role stem is not reported as absent.
const FULL_ROSTER_MIN: usize = 8;

const AUDIT_ROLES: [SquadRole; 13] = [
    SquadRole::Pioneer,
    SquadRole::LineInfantry,
    SquadRole::EliteInfantry,
    SquadRole::Sniper,
    SquadRole::ScoutVehicle,
    SquadRole::MachineGun,
    SquadRole::Mortar,
    SquadRole::AtGun,
    SquadRole::Halftrack,
    SquadRole::AssaultGun,
    SquadRole::LightTank,
    SquadRole::TankDestroyer,
    SquadRole::RocketArtillery,
];

/// Retail light tanks that are not the faction's [`SquadRole::LightTank`] stem.
const UNMAPPED_LIGHT_TANKS: [(Faction, &str, &str); 2] = [
    (Faction::UsForces, "m5a1_stuart_squad_mp", "M5A1 Stuart"),
    (Faction::Okw, "panzer_ii_luchs_squad_mp", "Panzer II Luchs"),
];

#[derive(Debug, Clone, Serialize)]
pub struct Discrepancy {
    pub kind: String,
    /// Simulation symbol the number comes from (`building_cost`, `ArmyStatsDb`, ...).
    pub table: String,
    pub faction: String,
    pub faction_code: String,
    pub subject: String,
    pub field: String,
    pub retail: Option<f64>,
    pub poz2: Option<f64>,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditReport {
    pub schema: String,
    pub truth_path: String,
    pub stats_source: String,
    pub factions_audited: usize,
    pub discrepancy_count: usize,
    pub counts_by_kind: BTreeMap<String, usize>,
    pub counts_by_faction: BTreeMap<String, usize>,
    pub discrepancies: Vec<Discrepancy>,
}

#[derive(Debug, serde::Deserialize)]
struct RetailTruthFile {
    factions: Vec<FactionFile>,
}

#[derive(Debug, serde::Deserialize)]
struct FactionFile {
    code: String,
    squads: Vec<SquadFile>,
    buildings: Vec<BuildingFile>,
}

#[derive(Debug, serde::Deserialize)]
struct SquadFile {
    stem: String,
    display_name: String,
    #[serde(default)]
    upgrades: Vec<UpgradeFile>,
    #[serde(default)]
    abilities: Vec<AbilityFile>,
    weapons: WeaponsFile,
    cost: CostFile,
}

#[derive(Debug, serde::Deserialize)]
struct BuildingFile {
    stem: String,
    tier: String,
    display_name: String,
    #[serde(default)]
    tech_upgrades: Vec<UpgradeFile>,
    cost: CostFile,
}

#[derive(Debug, serde::Deserialize)]
struct UpgradeFile {
    blueprint: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    #[allow(dead_code)]
    path: String,
    cost_manpower: f64,
    cost_munition: f64,
    cost_fuel: f64,
    #[serde(default)]
    time_seconds: f64,
    #[serde(default)]
    applied_by_default: bool,
}

#[derive(Debug, serde::Deserialize)]
struct AbilityFile {
    blueprint: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    cooldown_seconds: f64,
    #[serde(default)]
    cost_manpower: f64,
    #[serde(default)]
    cost_munition: f64,
    #[serde(default)]
    cost_fuel: f64,
}

#[derive(Debug, Default, serde::Deserialize)]
struct WeaponsFile {
    #[serde(default)]
    primary: Option<WeaponFile>,
    #[serde(default)]
    secondary: Option<WeaponFile>,
    #[serde(default)]
    others: Vec<WeaponFile>,
}

#[derive(Debug, serde::Deserialize)]
struct WeaponFile {
    #[serde(default)]
    blueprint: String,
    damage: f64,
    penetration: PenFile,
    suppression: f64,
    range: f64,
}

#[derive(Debug, serde::Deserialize)]
struct PenFile {
    near: f64,
    mid: f64,
    far: f64,
}

#[derive(Debug, serde::Deserialize)]
struct CostFile {
    manpower: f64,
    fuel: f64,
    munition: f64,
    popcap: f64,
    build_time_seconds: f64,
}

struct BodyStats {
    models: u32,
    hp: Option<f64>,
    speed: Option<f64>,
}

/// Load the truth JSON, score it against `ArmyStatsDb::load_from_vfs`, and write the report.
/// Refuses any output path inside the git repo before reading the truth file.
pub fn run_parity_audit(vfs: &Vfs, truth_path: &Path, out: &Path) -> Result<AuditReport> {
    ensure_output_outside_repo(out)?;
    let truth = load_truth(truth_path)?;
    let db = ArmyStatsDb::load_from_vfs(vfs);
    let mut report = audit(&truth, &db, Some(vfs), "ArmyStatsDb::load_from_vfs");
    report.truth_path = truth_path.display().to_string();
    write_report(out, &report)?;
    Ok(report)
}

fn load_truth(path: &Path) -> Result<RetailTruthFile> {
    let file = File::open(path).with_context(|| {
        format!(
            "open retail truth {} (run `poz2 export-truth` first)",
            path.display()
        )
    })?;
    serde_json::from_reader(BufReader::new(file))
        .with_context(|| format!("parse retail truth {}", path.display()))
}

fn audit(
    truth: &RetailTruthFile,
    db: &ArmyStatsDb,
    vfs: Option<&Vfs>,
    stats_source: &str,
) -> AuditReport {
    let index = vfs.map(archive_index);
    let mut rows = Vec::new();
    let mut factions_audited = 0usize;
    for faction_file in &truth.factions {
        let Some(faction) = Faction::from_code(&faction_file.code) else {
            continue;
        };
        factions_audited += 1;
        audit_faction(faction, faction_file, db, vfs, index.as_ref(), &mut rows);
    }
    rows.sort_by(|a, b| {
        (&a.faction_code, &a.kind, &a.subject, &a.field).cmp(&(
            &b.faction_code,
            &b.kind,
            &b.subject,
            &b.field,
        ))
    });
    let mut counts_by_kind = BTreeMap::new();
    let mut counts_by_faction = BTreeMap::new();
    for row in &rows {
        *counts_by_kind.entry(row.kind.clone()).or_insert(0) += 1;
        *counts_by_faction.entry(row.faction.clone()).or_insert(0) += 1;
    }
    AuditReport {
        schema: SCHEMA.to_string(),
        truth_path: String::new(),
        stats_source: stats_source.to_string(),
        factions_audited,
        discrepancy_count: rows.len(),
        counts_by_kind,
        counts_by_faction,
        discrepancies: rows,
    }
}

fn audit_faction(
    faction: Faction,
    file: &FactionFile,
    db: &ArmyStatsDb,
    vfs: Option<&Vfs>,
    index: Option<&ArchiveIndex>,
    out: &mut Vec<Discrepancy>,
) {
    for building in &file.buildings {
        audit_building(faction, building, out);
        for upgrade in &building.tech_upgrades {
            audit_tech_upgrade(faction, building, upgrade, out);
        }
    }
    let full_roster = file.squads.len() >= FULL_ROSTER_MIN;
    for role in AUDIT_ROLES {
        let stem = role_stem(db, faction, role);
        let subject_role = role_label(role);
        let Some(squad) = find_squad(file, &stem) else {
            if full_roster && !stem.is_empty() {
                push(
                    out,
                    faction,
                    "squad_missing",
                    "ArmyStatsDb",
                    &format!("{subject_role} ({stem})"),
                    "blueprint",
                    None,
                    None,
                    format!(
                        "POZ2 fields `{stem}` for {subject_role}, and that squad is not in the retail truth"
                    ),
                );
            }
            continue;
        };
        let bp = db.get_for_faction(faction, role);
        audit_squad(faction, role, squad, bp, db, "ArmyStatsDb", vfs, index, out);
        audit_role_cost(faction, role, squad, out);
    }
    if faction == Faction::Soviet
        && let Some(squad) = find_squad(file, "t-70m_mp")
    {
        let bp = variant_blueprint(db, UnitVariant::T70);
        audit_squad(
            faction,
            SquadRole::LightTank,
            squad,
            &bp,
            db,
            "variant_blueprint",
            vfs,
            index,
            out,
        );
    }
    for (owner, stem, name) in UNMAPPED_LIGHT_TANKS {
        if owner != faction {
            continue;
        }
        if role_uses_stem(db, faction, stem) {
            continue;
        }
        if let Some(squad) = find_squad(file, stem) {
            audit_unmapped_light_tank(faction, name, squad, db, out);
        }
    }
}

fn audit_building(faction: Faction, building: &BuildingFile, out: &mut Vec<Discrepancy>) {
    let Some(kind) = tier_kind(&building.tier) else {
        return;
    };
    let (mp, fuel) = building_cost_for_faction(faction, kind);
    let time = building_build_secs_for_faction(faction, kind);
    let subject = format!("{} [{}]", building.display_name, building.tier);
    let shared = format!(
        "{} for {} (BuildingKind::{:?})",
        "building_cost_for_faction / building_build_secs_for_faction",
        short_faction(faction),
        kind
    );
    let hq_note = if building.tier == "hq" {
        " POZ2 pre-places the HQ and charges nothing to construct it."
    } else if building.cost.manpower + building.cost.fuel < 1.0 {
        " Retail building entity cost is 0; the gate is a tech upgrade."
    } else {
        ""
    };
    let detail = format!("{shared}.{hq_note} Retail stem {}.", building.stem);
    push_cost(
        out,
        faction,
        "building_cost",
        "building_cost",
        &subject,
        "manpower",
        building.cost.manpower,
        f64::from(mp),
        &detail,
    );
    push_cost(
        out,
        faction,
        "building_cost",
        "building_cost",
        &subject,
        "fuel",
        building.cost.fuel,
        f64::from(fuel),
        &detail,
    );
    if building.cost.munition > COST_TOL {
        push(
            out,
            faction,
            "building_cost",
            "building_cost",
            &subject,
            "munition",
            Some(building.cost.munition),
            Some(0.0),
            detail.clone(),
        );
    }
    push_cost(
        out,
        faction,
        "building_time",
        "building_build_time",
        &subject,
        "build_time",
        building.cost.build_time_seconds,
        f64::from(time),
        &detail,
    );
}

fn audit_tech_upgrade(
    faction: Faction,
    building: &BuildingFile,
    upgrade: &UpgradeFile,
    out: &mut Vec<Discrepancy>,
) {
    if upgrade.applied_by_default {
        return;
    }
    let subject = format!("{} / {}", building.display_name, upgrade_title(upgrade));
    match tech_match(upgrade) {
        TechMatch::Single(tech) => {
            let (mp, mun, fuel) = tech.cost_for_faction(faction);
            let detail = format!(
                "TechUpgrade::{tech:?} costs {:.0}/{:.0}/{:.0} MP/Mun/Fuel in {:.0}s. Retail {}.",
                mp,
                mun,
                fuel,
                tech.research_secs(),
                upgrade.blueprint
            );
            push_resource_triplet(
                out,
                faction,
                "tech_upgrade",
                "TechUpgrade::cost",
                &subject,
                upgrade.cost_manpower,
                upgrade.cost_munition,
                upgrade.cost_fuel,
                f64::from(mp),
                f64::from(mun),
                f64::from(fuel),
                &detail,
            );
            push_cost(
                out,
                faction,
                "tech_upgrade",
                "TechUpgrade::research_secs",
                &subject,
                "research_time",
                upgrade.time_seconds,
                f64::from(tech.research_secs()),
                &detail,
            );
        }
        TechMatch::GrenadePackage => {
            // One combined research unlocks Molotovs and AT grenades together.
            let (mp, mun, fuel) = TechUpgrade::Molotov.cost_for_faction(faction);
            let secs = TechUpgrade::Molotov.research_secs();
            let detail = format!(
                "TechUpgrade::Molotov is the combined Conscript Grenade Package ({mp:.0}/{mun:.0}/{fuel:.0} in {secs:.0}s). Retail {}.",
                upgrade.blueprint
            );
            push_resource_triplet(
                out,
                faction,
                "tech_upgrade",
                "TechUpgrade::cost",
                &subject,
                upgrade.cost_manpower,
                upgrade.cost_munition,
                upgrade.cost_fuel,
                f64::from(mp),
                f64::from(mun),
                f64::from(fuel),
                &detail,
            );
            push_cost(
                out,
                faction,
                "tech_upgrade",
                "TechUpgrade::research_secs",
                &subject,
                "research_time",
                upgrade.time_seconds,
                f64::from(secs),
                &detail,
            );
        }
        TechMatch::None => {
            let seven = squad_upgrade_for(&upgrade.blueprint, &upgrade.label);
            if seven == Some(SquadUpgrade::SevenMan) {
                let (mp, mun, fuel) = SquadUpgrade::SevenMan.cost();
                let detail = format!(
                    "Building tech has no TechUpgrade. Closest sim row is SquadUpgrade::SevenMan ({mp:.0}/{mun:.0}/{fuel:.0} MP/Mun/Fuel). Retail {}.",
                    upgrade.blueprint
                );
                push_resource_triplet(
                    out,
                    faction,
                    "tech_upgrade",
                    "SquadUpgrade::cost",
                    &subject,
                    upgrade.cost_manpower,
                    upgrade.cost_munition,
                    upgrade.cost_fuel,
                    f64::from(mp),
                    f64::from(mun),
                    f64::from(fuel),
                    &detail,
                );
                return;
            }
            push(
                out,
                faction,
                "tech_missing",
                "TechUpgrade",
                &subject,
                "blueprint",
                Some(upgrade.cost_manpower),
                None,
                format!(
                    "No TechUpgrade covers {} ({}). Retail cost {:.0} MP / {:.0} Mun / {:.0} Fuel in {:.0}s.",
                    upgrade_title(upgrade),
                    upgrade.blueprint,
                    upgrade.cost_manpower,
                    upgrade.cost_munition,
                    upgrade.cost_fuel,
                    upgrade.time_seconds
                ),
            );
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn audit_squad(
    faction: Faction,
    role: SquadRole,
    squad: &SquadFile,
    bp: &UnitBlueprintStats,
    db: &ArmyStatsDb,
    table: &str,
    vfs: Option<&Vfs>,
    index: Option<&ArchiveIndex>,
    out: &mut Vec<Discrepancy>,
) {
    let subject = format!("{} [{}]", squad_title(squad), role_label(role));
    let detail = format!(
        "{table} blueprint `{}` (retail_squad `{}`) vs retail stem {}.",
        bp.display_name, bp.retail_squad, squad.stem
    );
    push_cost(
        out,
        faction,
        "squad_stat",
        table,
        &subject,
        "manpower",
        squad.cost.manpower,
        f64::from(bp.cost_mp),
        &detail,
    );
    push_cost(
        out,
        faction,
        "squad_stat",
        table,
        &subject,
        "fuel",
        squad.cost.fuel,
        f64::from(bp.cost_fuel),
        &detail,
    );
    push_cost(
        out,
        faction,
        "squad_stat",
        table,
        &subject,
        "munition",
        squad.cost.munition,
        f64::from(bp.cost_mun),
        &detail,
    );
    push_cost(
        out,
        faction,
        "squad_stat",
        table,
        &subject,
        "popcap",
        squad.cost.popcap,
        f64::from(bp.popcap),
        &detail,
    );
    push_cost(
        out,
        faction,
        "squad_stat",
        table,
        &subject,
        "build_time",
        squad.cost.build_time_seconds,
        f64::from(bp.build_time_secs),
        &detail,
    );
    if let Some(weapon) = signature_weapon(&squad.weapons) {
        let wdetail = format!("{detail} Retail weapon `{}`.", weapon.blueprint);
        push_approx(
            out,
            faction,
            "squad_weapon",
            table,
            &subject,
            "damage",
            weapon.damage,
            f64::from(bp.weapon.damage),
            &wdetail,
        );
        push_approx(
            out,
            faction,
            "squad_weapon",
            table,
            &subject,
            "penetration_near",
            weapon.penetration.near,
            f64::from(bp.weapon.pen_near),
            &wdetail,
        );
        push_approx(
            out,
            faction,
            "squad_weapon",
            table,
            &subject,
            "penetration_mid",
            weapon.penetration.mid,
            f64::from(bp.weapon.pen_mid),
            &wdetail,
        );
        push_approx(
            out,
            faction,
            "squad_weapon",
            table,
            &subject,
            "penetration_far",
            weapon.penetration.far,
            f64::from(bp.weapon.pen_far),
            &wdetail,
        );
        push_approx(
            out,
            faction,
            "squad_weapon",
            table,
            &subject,
            "range",
            weapon.range,
            f64::from(bp.weapon.range_far),
            &wdetail,
        );
        push_tol(
            out,
            faction,
            "squad_weapon",
            table,
            &subject,
            "suppression",
            weapon.suppression,
            f64::from(bp.weapon.suppression_per_shot),
            0.001,
            &wdetail,
        );
    }
    if let (Some(vfs), Some(index)) = (vfs, index)
        && let Some(body) = read_body(vfs, index, &squad.stem)
    {
        push_tol(
            out,
            faction,
            "squad_body",
            table,
            &subject,
            "models",
            f64::from(body.models),
            f64::from(bp.models),
            0.1,
            &detail,
        );
        if let Some(hp) = body.hp {
            push_cost(
                out,
                faction,
                "squad_body",
                table,
                &subject,
                "hp_per_model",
                hp,
                f64::from(bp.hp_per_model),
                &detail,
            );
        }
        if let Some(speed) = body.speed {
            push_tol(
                out,
                faction,
                "squad_body",
                table,
                &subject,
                "speed",
                speed,
                f64::from(bp.speed),
                SPEED_TOL,
                &detail,
            );
        }
    }
    audit_squad_upgrades(faction, &subject, squad, out);
    audit_squad_abilities(
        faction,
        &subject,
        squad,
        db,
        out,
        &ability_cover(faction, role),
    );
}

struct AbilityCover {
    molotov: bool,
    at_grenade: bool,
    oorah: bool,
    rifle_grenade: bool,
    smoke: bool,
}

fn ability_cover(faction: Faction, role: SquadRole) -> AbilityCover {
    let soviet_line = faction == Faction::Soviet && role == SquadRole::LineInfantry;
    let throws_blast = faction != Faction::Soviet && !role.is_vehicle();
    AbilityCover {
        molotov: soviet_line,
        at_grenade: soviet_line,
        oorah: soviet_line,
        rifle_grenade: throws_blast,
        smoke: !role.is_vehicle(),
    }
}

fn audit_squad_abilities(
    faction: Faction,
    subject: &str,
    squad: &SquadFile,
    db: &ArmyStatsDb,
    out: &mut Vec<Discrepancy>,
    cover: &AbilityCover,
) {
    let mut best: HashMap<&str, &AbilityFile> = HashMap::new();
    for ability in &squad.abilities {
        if is_commander_granted(&ability.path) {
            continue;
        }
        let Some(family) = signature_family(&ability.blueprint, &ability.label) else {
            continue;
        };
        match best.get(family) {
            None => {
                best.insert(family, ability);
            }
            Some(prev) if ability_rank(ability) < ability_rank(prev) => {
                best.insert(family, ability);
            }
            Some(_) => {}
        }
    }
    for (family, ability) in best {
        let title = if ability.label.is_empty() {
            ability.blueprint.clone()
        } else {
            format!("{} ({})", ability.label, ability.blueprint)
        };
        let spec = covered_spec(db, cover, family);
        let Some(spec) = spec else {
            push(
                out,
                faction,
                "squad_ability",
                "ArmyStatsDb",
                subject,
                family,
                Some(ability.cost_munition),
                None,
                format!(
                    "Missing signature ability {title}. Retail {:.0} MP / {:.0} Mun / {:.0} Fuel, cooldown {:.0}s. Covered only when a sim command throws that family.",
                    ability.cost_manpower,
                    ability.cost_munition,
                    ability.cost_fuel,
                    ability.cooldown_seconds
                ),
            );
            continue;
        };
        let detail = format!(
            "Sim ability `{}` ({}) vs retail {title}.",
            spec.id, spec.display_name
        );
        push_cost(
            out,
            faction,
            "squad_ability",
            "SquadAbilitySpec",
            subject,
            &format!("{family}_munition"),
            ability.cost_munition,
            f64::from(spec.cost_mun),
            &detail,
        );
        push_cost(
            out,
            faction,
            "squad_ability",
            "SquadAbilitySpec",
            subject,
            &format!("{family}_cooldown"),
            ability.cooldown_seconds,
            f64::from(spec.recharge_secs),
            &detail,
        );
    }
}

fn covered_spec<'a>(
    db: &'a ArmyStatsDb,
    cover: &AbilityCover,
    family: &str,
) -> Option<&'a SquadAbilitySpec> {
    match family {
        "molotov" if cover.molotov => Some(&db.soviet_molotov),
        "at_grenade" if cover.at_grenade => Some(&db.soviet_at_grenade),
        "oorah" if cover.oorah => Some(&db.soviet_oorah),
        "rifle_grenade" if cover.rifle_grenade => Some(&db.german_rifle_grenade),
        "smoke" if cover.smoke => Some(&db.smoke_grenade),
        _ => None,
    }
}

fn ability_rank(ability: &AbilityFile) -> (u8, usize) {
    let homing = ability.blueprint.contains("homing") || ability.blueprint.contains("vet");
    (u8::from(homing), ability.blueprint.len())
}

fn audit_squad_upgrades(
    faction: Faction,
    subject: &str,
    squad: &SquadFile,
    out: &mut Vec<Discrepancy>,
) {
    for upgrade in &squad.upgrades {
        if upgrade.applied_by_default {
            continue;
        }
        if upgrade.cost_manpower + upgrade.cost_munition + upgrade.cost_fuel <= COST_TOL {
            continue;
        }
        let title = upgrade_title(upgrade);
        match squad_upgrade_for(&upgrade.blueprint, &upgrade.label) {
            Some(sim) => {
                let (mp, mun, fuel) = sim.cost();
                let detail = format!(
                    "SquadUpgrade::{sim:?} is {:.0}/{:.0}/{:.0} MP/Mun/Fuel, install {:.0}s. Retail {} takes {:.0}s.",
                    mp,
                    mun,
                    fuel,
                    sim.install_secs(),
                    upgrade.blueprint,
                    upgrade.time_seconds
                );
                let before = out.len();
                push_resource_triplet(
                    out,
                    faction,
                    "squad_upgrade",
                    "SquadUpgrade::cost",
                    &format!("{subject} / {title}"),
                    upgrade.cost_manpower,
                    upgrade.cost_munition,
                    upgrade.cost_fuel,
                    f64::from(mp),
                    f64::from(mun),
                    f64::from(fuel),
                    &detail,
                );
                if out.len() == before {
                    push_cost(
                        out,
                        faction,
                        "squad_upgrade",
                        "SquadUpgrade::install_secs",
                        &format!("{subject} / {title}"),
                        "install_time",
                        upgrade.time_seconds,
                        f64::from(sim.install_secs()),
                        &detail,
                    );
                }
            }
            None => push(
                out,
                faction,
                "squad_upgrade_missing",
                "SquadUpgrade",
                &format!("{subject} / {title}"),
                "blueprint",
                Some(upgrade.cost_munition.max(upgrade.cost_manpower)),
                None,
                format!(
                    "No SquadUpgrade covers {} ({}). Retail {:.0} MP / {:.0} Mun / {:.0} Fuel in {:.0}s.",
                    title,
                    upgrade.blueprint,
                    upgrade.cost_manpower,
                    upgrade.cost_munition,
                    upgrade.cost_fuel,
                    upgrade.time_seconds
                ),
            ),
        }
    }
}

fn audit_role_cost(
    faction: Faction,
    role: SquadRole,
    squad: &SquadFile,
    out: &mut Vec<Discrepancy>,
) {
    let (mp, mun, fuel) = role_cost(role);
    let subject = format!("{} [{}]", squad_title(squad), role_label(role));
    let detail = format!(
        "role_cost({role:?}) is what the tactical AI spends, and it is faction-agnostic. The fielded blueprint is compared separately."
    );
    push_resource_triplet(
        out,
        faction,
        "ai_role_cost",
        "role_cost",
        &subject,
        squad.cost.manpower,
        squad.cost.munition,
        squad.cost.fuel,
        f64::from(mp),
        f64::from(mun),
        f64::from(fuel),
        &detail,
    );
}

fn audit_unmapped_light_tank(
    faction: Faction,
    name: &str,
    squad: &SquadFile,
    db: &ArmyStatsDb,
    out: &mut Vec<Discrepancy>,
) {
    let stand_in = &db
        .get_for_faction(faction, SquadRole::LightTank)
        .retail_squad;
    let subject = format!("{name} ({})", squad.stem);
    let detail = format!(
        "POZ2 has no blueprint for this retail light tank. {faction} SquadRole::LightTank fields `{stand_in}`.",
        faction = short_faction(faction)
    );
    for (field, retail) in [
        ("manpower", squad.cost.manpower),
        ("fuel", squad.cost.fuel),
        ("popcap", squad.cost.popcap),
        ("build_time", squad.cost.build_time_seconds),
    ] {
        push(
            out,
            faction,
            "squad_unmapped",
            "SquadRole",
            &subject,
            field,
            Some(retail),
            None,
            detail.clone(),
        );
    }
}

fn signature_weapon(weapons: &WeaponsFile) -> Option<&WeaponFile> {
    let mut best: Option<&WeaponFile> = None;
    for weapon in weapons
        .primary
        .iter()
        .chain(weapons.secondary.iter())
        .chain(weapons.others.iter())
    {
        let replace = match best {
            None => true,
            Some(prev) => weapon.damage > prev.damage + 0.01,
        };
        if replace {
            best = Some(weapon);
        }
    }
    best
}

fn signature_family(blueprint: &str, label: &str) -> Option<&'static str> {
    let text = format!("{blueprint} {label}").to_ascii_lowercase();
    if text.contains("satchel") {
        return Some("satchel");
    }
    if text.contains("molotov") {
        return Some("molotov");
    }
    if text.contains("panzerfaust") {
        return Some("panzerfaust");
    }
    if text.contains("oorah") {
        return Some("oorah");
    }
    if text.contains("creeping") {
        return Some("creeping_barrage");
    }
    if text.contains("kaytusha")
        || text.contains("katyusha")
        || text.contains("rocket_truck_barrage")
        || text.contains("rocket barrage")
    {
        return Some("rocket_barrage");
    }
    if text.contains("mills") {
        return Some("mills");
    }
    if text.contains("incendiary") && text.contains("grenade") {
        return Some("incendiary_grenade");
    }
    if text.contains("smoke") && text.contains("grenade") {
        return Some("smoke");
    }
    if text.contains("rifle_grenade") || text.contains("rifle grenade") {
        return Some("rifle_grenade");
    }
    if text.contains("anti_tank_grenade")
        || text.contains("anti-tank grenade")
        || text.contains("at_grenade")
    {
        return Some("at_grenade");
    }
    if text.contains("fragmentation")
        || text.contains("model_24")
        || text.contains("bundled_grenade")
        || (text.contains("frag") && text.contains("grenade"))
    {
        return Some("frag");
    }
    None
}

fn is_commander_granted(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.contains("commander_ability") || path.contains("/commander/")
}

enum TechMatch {
    Single(TechUpgrade),
    GrenadePackage,
    None,
}

fn tech_match(upgrade: &UpgradeFile) -> TechMatch {
    let text = format!("{} {}", upgrade.blueprint, upgrade.label).to_ascii_lowercase();
    if text.contains("grenade_package") || text.contains("hq_grenade") {
        return TechMatch::GrenadePackage;
    }
    if text.contains("molotov") {
        return TechMatch::Single(TechUpgrade::Molotov);
    }
    if text.contains("at_grenade")
        || text.contains("anti-tank grenade")
        || text.contains("anti_tank_grenade")
    {
        return TechMatch::Single(TechUpgrade::AtGrenades);
    }
    if text.contains("medic")
        || text.contains("healing")
        || text.contains("infirmary")
        || text.contains("medical")
    {
        return TechMatch::Single(TechUpgrade::FieldMedics);
    }
    TechMatch::None
}

fn squad_upgrade_for(blueprint: &str, label: &str) -> Option<SquadUpgrade> {
    let text = format!("{blueprint} {label}").to_ascii_lowercase();
    let has = |needle: &str| text.contains(needle);
    if has("quad_fifty") || has("quad50") || has("m17") || (has("quad") && (has("50") || has("aa")))
    {
        return Some(SquadUpgrade::QuadFifty);
    }
    if has("minesweeper") || has("mine_sweeper") || has("hazard_removal") || has("mine_detector") {
        return Some(SquadUpgrade::MineSweeper);
    }
    if has("flamethrower") || has("flame_thrower") || has("flammenwerfer") {
        return Some(SquadUpgrade::Flamethrower);
    }
    if has("ptrs") {
        return Some(SquadUpgrade::Ptrs);
    }
    if has("dp28") || has("dp_28") || has("dp-28") {
        return Some(SquadUpgrade::Dp28);
    }
    if has("lmg42") || has("lmg_42") || has("mg42_lmg") || (has("lmg") && has("42")) {
        return Some(SquadUpgrade::Mg42Lmg);
    }
    if has("panzerschreck") {
        return Some(SquadUpgrade::Panzerschreck);
    }
    if has("bazooka") {
        return Some(SquadUpgrade::Bazooka);
    }
    if has("stg44") || has("stg_44") || has("mp44") || has("mp_44") {
        return Some(SquadUpgrade::Stg44);
    }
    if has("bren") {
        return Some(SquadUpgrade::Bren);
    }
    if has("piat") {
        return Some(SquadUpgrade::Piat);
    }
    if has("m1918") || has("bar_lmg") || has("_bar") || has("browning_automatic") {
        return Some(SquadUpgrade::Bar);
    }
    if has("seven_man")
        || has("7_man")
        || has("mobilize_reserve")
        || has("increased_squad_size")
        || has("bolster")
    {
        return Some(SquadUpgrade::SevenMan);
    }
    None
}

fn role_stem(db: &ArmyStatsDb, faction: Faction, role: SquadRole) -> String {
    let bound = &db.get_for_faction(faction, role).retail_squad;
    if !bound.is_empty() {
        return bound.clone();
    }
    extended_roster_sbps(faction, role)
        .unwrap_or("")
        .to_string()
}

fn role_uses_stem(db: &ArmyStatsDb, faction: Faction, stem: &str) -> bool {
    AUDIT_ROLES
        .into_iter()
        .any(|role| role_stem(db, faction, role) == stem)
}

fn find_squad<'a>(file: &'a FactionFile, stem: &str) -> Option<&'a SquadFile> {
    if stem.is_empty() {
        return None;
    }
    file.squads.iter().find(|squad| squad.stem == stem)
}

fn tier_kind(tier: &str) -> Option<BuildingKind> {
    match tier {
        "hq" => Some(BuildingKind::Hq),
        "t1" => Some(BuildingKind::Barracks),
        "t2" => Some(BuildingKind::SupportDepot),
        "t3" => Some(BuildingKind::MotorPool),
        "t4" => Some(BuildingKind::TankDepot),
        _ => None,
    }
}

fn short_faction(faction: Faction) -> &'static str {
    match faction {
        Faction::Soviet => "Soviet",
        Faction::Wehrmacht => "Wehrmacht",
        Faction::UsForces => "US Forces",
        Faction::Okw => "OKW",
        Faction::British => "British",
    }
}

fn role_label(role: SquadRole) -> &'static str {
    match role {
        SquadRole::Pioneer => "Pioneer",
        SquadRole::LineInfantry => "Line Infantry",
        SquadRole::EliteInfantry => "Elite Infantry",
        SquadRole::Sniper => "Sniper",
        SquadRole::ScoutVehicle => "Scout Vehicle",
        SquadRole::MachineGun => "Machine Gun",
        SquadRole::Mortar => "Mortar",
        SquadRole::AtGun => "AT Gun",
        SquadRole::Halftrack => "Halftrack",
        SquadRole::AssaultGun => "Assault Gun",
        SquadRole::LightTank => "Light Tank",
        SquadRole::TankDestroyer => "Tank Destroyer",
        SquadRole::RocketArtillery => "Rocket Artillery",
    }
}

fn squad_title(squad: &SquadFile) -> String {
    if squad.display_name.is_empty() {
        squad.stem.clone()
    } else {
        squad.display_name.clone()
    }
}

fn upgrade_title(upgrade: &UpgradeFile) -> String {
    if upgrade.label.is_empty() {
        upgrade.blueprint.clone()
    } else {
        upgrade.label.clone()
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn push_resource_triplet(
    out: &mut Vec<Discrepancy>,
    faction: Faction,
    kind: &str,
    table: &str,
    subject: &str,
    retail_mp: f64,
    retail_mun: f64,
    retail_fuel: f64,
    sim_mp: f64,
    sim_mun: f64,
    sim_fuel: f64,
    detail: &str,
) {
    push_cost(
        out, faction, kind, table, subject, "manpower", retail_mp, sim_mp, detail,
    );
    push_cost(
        out, faction, kind, table, subject, "munition", retail_mun, sim_mun, detail,
    );
    push_cost(
        out,
        faction,
        kind,
        table,
        subject,
        "fuel",
        retail_fuel,
        sim_fuel,
        detail,
    );
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn push_cost(
    out: &mut Vec<Discrepancy>,
    faction: Faction,
    kind: &str,
    table: &str,
    subject: &str,
    field: &str,
    retail: f64,
    sim: f64,
    detail: &str,
) {
    push_tol(
        out, faction, kind, table, subject, field, retail, sim, COST_TOL, detail,
    );
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn push_approx(
    out: &mut Vec<Discrepancy>,
    faction: Faction,
    kind: &str,
    table: &str,
    subject: &str,
    field: &str,
    retail: f64,
    sim: f64,
    detail: &str,
) {
    let scale = retail.abs().max(sim.abs());
    let tol = (0.02 * scale).max(0.05);
    push_tol(
        out, faction, kind, table, subject, field, retail, sim, tol, detail,
    );
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn push_tol(
    out: &mut Vec<Discrepancy>,
    faction: Faction,
    kind: &str,
    table: &str,
    subject: &str,
    field: &str,
    retail: f64,
    sim: f64,
    tol: f64,
    detail: &str,
) {
    if (retail - sim).abs() > tol {
        push(
            out,
            faction,
            kind,
            table,
            subject,
            field,
            Some(retail),
            Some(sim),
            detail.to_string(),
        );
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "flat helper: bundling its inputs into a struct would only move the list"
)]
fn push(
    out: &mut Vec<Discrepancy>,
    faction: Faction,
    kind: &str,
    table: &str,
    subject: &str,
    field: &str,
    retail: Option<f64>,
    sim: Option<f64>,
    detail: String,
) {
    out.push(Discrepancy {
        kind: kind.to_string(),
        table: table.to_string(),
        faction: short_faction(faction).to_string(),
        faction_code: faction.code().to_string(),
        subject: subject.to_string(),
        field: field.to_string(),
        retail,
        poz2: sim,
        detail,
    });
}

struct ArchiveIndex {
    ebps: HashMap<String, String>,
    sbps: HashMap<String, String>,
}

fn archive_index(vfs: &Vfs) -> ArchiveIndex {
    let mut ebps: HashMap<String, String> = HashMap::new();
    let mut sbps: HashMap<String, String> = HashMap::new();
    for entry in vfs.iter() {
        let path = entry.vfs_path.as_str();
        if !path.ends_with(".rgd") {
            continue;
        }
        let bucket = if path.contains("/ebps/") {
            &mut ebps
        } else if path.contains("/sbps/") {
            &mut sbps
        } else {
            continue;
        };
        let Some(stem) = stem_of(path) else {
            continue;
        };
        let key = stem.to_ascii_lowercase();
        match bucket.get(&key) {
            Some(current) if !path_better(path, current) => {}
            _ => {
                bucket.insert(key, path.to_string());
            }
        }
    }
    ArchiveIndex { ebps, sbps }
}

fn path_better(cand: &str, current: &str) -> bool {
    let score = |path: &str| {
        let mp = u8::from(path.contains("_mp"));
        let base = u8::from(
            path.contains("/base_building/")
                || path.contains("/soldiers/")
                || path.contains("/vehicles/"),
        );
        (mp, base, path.len() as u32)
    };
    score(cand) > score(current)
}

fn stem_of(path: &str) -> Option<&str> {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.strip_suffix(".rgd").or(Some(file))
}

fn read_body(vfs: &Vfs, index: &ArchiveIndex, squad_stem: &str) -> Option<BodyStats> {
    let sbps_path = index.sbps.get(&stem_key(squad_stem))?;
    let bytes = vfs.read(sbps_path).ok()?;
    let rgd = RgdFile::parse(&bytes).ok()?;
    let list = rgd
        .root
        .get_path(&["squad_loadout_ext", "unit_list"])?
        .as_table()?;
    let mut loadout = Vec::new();
    for entry in &list.entries {
        let Some(table) = entry.value.as_table() else {
            continue;
        };
        let count = table.get("num").and_then(number).unwrap_or(0.0).round();
        if count < 1.0 {
            continue;
        }
        let Some(raw) = table.get("type").and_then(RgdValue::as_str) else {
            continue;
        };
        loadout.push((count as u32, stem_key(raw)));
    }
    if loadout.is_empty() {
        return None;
    }
    let body_idx = loadout
        .iter()
        .position(|(count, _)| loadout.len() == 1 || *count > 1)
        .unwrap_or(0);
    let (models, entity_stem) = &loadout[body_idx];
    let entity_path = index.ebps.get(entity_stem)?;
    let entity_bytes = vfs.read(entity_path).ok()?;
    let entity = RgdFile::parse(&entity_bytes).ok()?;
    let hp = entity
        .root
        .get_path(&["health_ext", "hitpoints"])
        .and_then(number)
        .filter(|hp| *hp > 10.0);
    let speed = entity
        .root
        .get_path(&["moving_ext", "speed_max"])
        .and_then(number)
        .filter(|speed| *speed > 0.5);
    Some(BodyStats {
        models: *models,
        hp,
        speed,
    })
}

fn stem_key(raw: &str) -> String {
    let raw = raw.replace('\\', "/");
    let base = raw.rsplit('/').next().unwrap_or(raw.as_str());
    base.strip_suffix(".rgd")
        .unwrap_or(base)
        .to_ascii_lowercase()
}

fn number(value: &RgdValue) -> Option<f64> {
    value
        .as_f32()
        .map(f64::from)
        .or_else(|| value.as_i32().map(f64::from))
}

pub fn print_summary(report: &AuditReport, out: &Path) {
    println!(
        "Parity audit : {} discrepancies across {} factions",
        report.discrepancy_count, report.factions_audited
    );
    println!("Truth        : {}", report.truth_path);
    println!("Stats source : {}", report.stats_source);
    println!("Report       : {}", out.display());
    println!();
    for (kind, count) in &report.counts_by_kind {
        println!("  {kind:<24} {count}");
    }
    println!();
    print_table("Largest gaps", &top_rows(report, 30));
    let abilities: Vec<&Discrepancy> = report
        .discrepancies
        .iter()
        .filter(|row| row.kind == "squad_ability" && row.poz2.is_none())
        .collect();
    if !abilities.is_empty() {
        println!();
        let shown = abilities.len().min(40);
        print_table("Missing signature abilities", &abilities[..shown]);
        if abilities.len() > shown {
            println!("  ({} more in the JSON report)", abilities.len() - shown);
        }
    }
}

fn top_rows(report: &AuditReport, limit: usize) -> Vec<&Discrepancy> {
    let mut rows: Vec<&Discrepancy> = report.discrepancies.iter().collect();
    rows.sort_by(|a, b| {
        magnitude(b)
            .partial_cmp(&magnitude(a))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.faction_code.cmp(&b.faction_code))
            .then_with(|| a.subject.cmp(&b.subject))
            .then_with(|| a.field.cmp(&b.field))
    });
    rows.truncate(limit);
    rows
}

fn magnitude(row: &Discrepancy) -> f64 {
    match (row.retail, row.poz2) {
        (Some(retail), Some(sim)) => (retail - sim).abs(),
        (Some(retail), None) => retail.abs().max(1.0),
        (None, Some(sim)) => sim.abs().max(1.0),
        (None, None) => 1.0,
    }
}

fn print_table(title: &str, rows: &[&Discrepancy]) {
    println!("## {title}");
    println!();
    println!("| Faction | Table | Subject | Field | Retail | POZ2 |");
    println!("|---|---|---|---|---:|---:|");
    for row in rows {
        println!(
            "| {} | {} | {} | {} | {} | {} |",
            cell(&row.faction),
            cell(&row.table),
            cell(&row.subject),
            cell(&row.field),
            fmt_num(row.retail),
            fmt_num(row.poz2)
        );
    }
}

fn cell(text: &str) -> String {
    text.replace('|', "/")
}

fn fmt_num(value: Option<f64>) -> String {
    match value {
        Some(number) if (number - number.round()).abs() < 0.05 => {
            format!("{}", number.round() as i64)
        }
        Some(number) => format!("{number:.2}"),
        None => "none".to_string(),
    }
}

fn write_report(path: &Path, report: &AuditReport) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }
    let mut writer =
        BufWriter::new(File::create(path).with_context(|| format!("create {}", path.display()))?);
    serde_json::to_writer_pretty(&mut writer, report)?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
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

fn ensure_output_outside_repo(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        bail!("parity-audit output path is empty");
    }
    if output_is_inside_repo(path) {
        bail!(
            "refusing to write the parity audit inside the git repo ({})",
            normalize_path(path).display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use poz2_vfs::discover_coh2_install;
    use std::sync::OnceLock;

    fn cost(
        manpower: f64,
        fuel: f64,
        munition: f64,
        popcap: f64,
        build_time_seconds: f64,
    ) -> serde_json::Value {
        serde_json::json!({
            "manpower": manpower,
            "fuel": fuel,
            "munition": munition,
            "popcap": popcap,
            "build_time_seconds": build_time_seconds
        })
    }

    fn empty_weapons() -> serde_json::Value {
        serde_json::json!({"primary": null, "secondary": null, "others": []})
    }

    #[test]
    fn report_path_stays_outside_the_git_repo() {
        let inside = repo_root().join("crates/poz2-cli/parity-audit-report.json");
        assert!(output_is_inside_repo(&inside));
        assert!(ensure_output_outside_repo(&inside).is_err());

        let default_out = crate::research_paths::expand(DEFAULT_REPORT_OUT);
        assert!(!output_is_inside_repo(&default_out));
        assert!(ensure_output_outside_repo(&default_out).is_ok());

        let sibling = repo_root()
            .parent()
            .expect("repo parent")
            .join(format!(
                "{}-decompile/parity-audit-report.json",
                repo_root().file_name().expect("repo name").to_string_lossy()
            ));
        assert!(
            !output_is_inside_repo(&sibling),
            "a sibling folder that starts with the repo name is not inside the repo"
        );
        let dotted = repo_root().join("crates/../parity-audit-report.json");
        assert!(output_is_inside_repo(&dotted));
        assert!(ensure_output_outside_repo(Path::new("")).is_err());
    }

    #[test]
    fn synthetic_mismatches_are_flagged_and_exact_rows_pass() {
        let db = ArmyStatsDb::defaults();
        let engineer = db.get_for_faction(Faction::Soviet, SquadRole::Pioneer);
        let (t1_mp, t1_fuel) = building_cost_for_faction(Faction::Soviet, BuildingKind::Barracks);
        let t1_time = building_build_secs_for_faction(Faction::Soviet, BuildingKind::Barracks);
        let truth: RetailTruthFile = serde_json::from_value(serde_json::json!({
            "factions": [{
                "code": "soviet",
                "squads": [
                    {
                        "stem": "combat_engineer_squad_mp",
                        "display_name": "Combat Engineers",
                        "upgrades": [],
                        "abilities": [],
                        "weapons": empty_weapons(),
                        "cost": cost(
                            f64::from(engineer.cost_mp),
                            f64::from(engineer.cost_fuel),
                            f64::from(engineer.cost_mun),
                            f64::from(engineer.popcap),
                            f64::from(engineer.build_time_secs)
                        )
                    },
                    {
                        "stem": "conscript_squad_mp",
                        "display_name": "Conscript Infantry Squad",
                        "upgrades": [{
                            "blueprint": "mobilize_reserves_conscript",
                            "label": "Mobilize Reserves",
                            "cost_manpower": 0.0,
                            "cost_munition": 50.0,
                            "cost_fuel": 0.0,
                            "time_seconds": 30.0,
                            "applied_by_default": false
                        }],
                        "abilities": [],
                        "weapons": empty_weapons(),
                        "cost": cost(999.0, 0.0, 0.0, 6.0, 22.0)
                    },
                    {
                        "stem": "penal_battalion_mp",
                        "display_name": "Penal Battalion",
                        "upgrades": [],
                        "abilities": [{
                            "blueprint": "satchel_charge_throw_ability_mp",
                            "path": "attrib/abilities/soviet/modal_ability/grenades/satchel_charge_throw_ability_mp.rgd",
                            "label": "Throw Satchel Charge",
                            "cooldown_seconds": 30.0,
                            "cost_manpower": 0.0,
                            "cost_munition": 45.0,
                            "cost_fuel": 0.0
                        }],
                        "weapons": empty_weapons(),
                        "cost": cost(300.0, 0.0, 0.0, 6.0, 32.0)
                    }
                ],
                "buildings": [
                    {
                        "stem": "hq_mp",
                        "tier": "hq",
                        "display_name": "Regimental Field Headquarters",
                        "tech_upgrades": [
                            {
                                "blueprint": "hq_grenade_package_mp",
                                "label": "Conscript Grenade Package",
                                "cost_manpower": 150.0,
                                "cost_munition": 0.0,
                                "cost_fuel": 15.0,
                                "time_seconds": 25.0,
                                "applied_by_default": false
                            },
                            {
                                "blueprint": "hq_healing_aura_mp",
                                "label": "Field Infirmary",
                                "cost_manpower": 200.0,
                                "cost_munition": 0.0,
                                "cost_fuel": 0.0,
                                "time_seconds": 25.0,
                                "applied_by_default": false
                            }
                        ],
                        "cost": cost(0.0, 0.0, 0.0, 0.0, 0.0)
                    },
                    {
                        "stem": "barracks_mp",
                        "tier": "t1",
                        "display_name": "Special Rifle Command",
                        "tech_upgrades": [],
                        "cost": cost(f64::from(t1_mp), f64::from(t1_fuel), 0.0, 0.0, f64::from(t1_time))
                    },
                    {
                        "stem": "tank_depot_mp",
                        "tier": "t4",
                        "display_name": "Mechanized Armor Kampaneya",
                        "tech_upgrades": [],
                        "cost": cost(280.0, 100.0, 0.0, 0.0, 150.0)
                    }
                ]
            }]
        }))
        .expect("synthetic truth");

        let report = audit(&truth, &db, None, "ArmyStatsDb::defaults");
        assert_eq!(report.factions_audited, 1);
        assert_eq!(report.discrepancy_count, report.discrepancies.len());

        // The Soviet T4 costs its retail 280 MP / 100 fuel and, since Milestone 58
        // (BUG-152), takes its retail 150 builder-seconds: no gap in cost or build time.
        assert_eq!(
            building_cost_for_faction(Faction::Soviet, BuildingKind::TankDepot),
            (280.0, 100.0)
        );
        assert_eq!(
            building_build_secs_for_faction(Faction::Soviet, BuildingKind::TankDepot),
            150.0
        );
        assert!(!report.discrepancies.iter().any(|row| {
            matches!(row.kind.as_str(), "building_cost" | "building_time")
                && row.subject.contains("Mechanized Armor Kampaneya")
        }));

        assert!(
            !report
                .discrepancies
                .iter()
                .any(|row| row.subject.contains("Special Rifle")),
            "a building that matches building_cost must not be flagged"
        );
        assert!(
            !report
                .discrepancies
                .iter()
                .any(|row| row.kind == "squad_stat" && row.subject.contains("Combat Engineers")),
            "an injected exact blueprint must pass"
        );
        assert!(report.discrepancies.iter().any(|row| {
            row.kind == "squad_stat"
                && row.subject.contains("Conscript")
                && row.field == "manpower"
                && row.retail == Some(999.0)
        }));
        // Mobilize Reserves is 50 munitions in the sim too: no gap.
        assert!(!report.discrepancies.iter().any(|row| {
            row.kind == "squad_upgrade"
                && row.subject.contains("Mobilize Reserves")
                && matches!(row.field.as_str(), "manpower" | "munition" | "fuel")
        }));
        // Soviet Field Infirmary matches retail: 200 MP, 25 s. No manpower gap.
        assert!(!report.discrepancies.iter().any(|row| {
            row.kind == "tech_upgrade"
                && row.subject.contains("Field Infirmary")
                && row.field == "manpower"
        }));
        // The combined grenade package matches retail 150 MP / 15 fuel / 25 s.
        assert!(
            !report.discrepancies.iter().any(|row| {
                row.kind == "tech_upgrade" && row.subject.contains("Grenade Package")
            })
        );
        assert!(report.discrepancies.iter().any(|row| {
            row.kind == "squad_ability"
                && row.field == "satchel"
                && row.subject.contains("Penal")
                && row.poz2.is_none()
        }));
    }

    #[test]
    fn live_steam_audit_runs_and_writes_outside_the_repo() {
        let Some(ready) = steam() else {
            return;
        };
        let out = std::env::temp_dir().join("poz2-parity-audit-test.json");
        let report = run_parity_audit(
            &ready.vfs,
            &crate::research_paths::expand(crate::truth_extract::DEFAULT_TRUTH_OUT),
            &out,
        )
        .expect("live parity audit");
        let _ = std::fs::remove_file(&out);
        assert_eq!(report.factions_audited, 5);
        assert_eq!(report.discrepancy_count, report.discrepancies.len());
        assert!(report.discrepancy_count > 0);
        let counted: usize = report.counts_by_kind.values().sum();
        assert_eq!(counted, report.discrepancy_count);
        for code in ["soviet", "german", "aef", "west_german", "british"] {
            assert!(
                report
                    .discrepancies
                    .iter()
                    .any(|row| row.faction_code == code),
                "missing discrepancies for {code}"
            );
        }
        let (_, fuel) = building_cost_for_faction(Faction::Soviet, BuildingKind::TankDepot);
        let row = report.discrepancies.iter().find(|row| {
            row.faction_code == "soviet"
                && row.kind == "building_cost"
                && row.field == "fuel"
                && row.subject.contains("Mechanized")
        });
        if (f64::from(fuel) - 100.0).abs() > COST_TOL {
            let row = row.expect("live Soviet T4 fuel gap");
            assert!((row.retail.expect("retail fuel") - 100.0).abs() < 0.01);
            assert!((row.poz2.expect("sim fuel") - f64::from(fuel)).abs() < 0.01);
        } else {
            assert!(row.is_none());
        }
    }

    struct SteamReady {
        vfs: Vfs,
    }

    fn steam() -> Option<&'static SteamReady> {
        static STEAM: OnceLock<Option<SteamReady>> = OnceLock::new();
        STEAM
            .get_or_init(|| {
                let Ok(dir) = discover_coh2_install(None) else {
                    eprintln!("skipping live parity audit: Company of Heroes 2 install not found");
                    return None;
                };
                if !&crate::research_paths::expand(crate::truth_extract::DEFAULT_TRUTH_OUT).is_file() {
                    eprintln!("skipping live parity audit: retail truth JSON is missing");
                    return None;
                }
                match Vfs::mount(&dir, "english") {
                    Ok(vfs) => Some(SteamReady { vfs }),
                    Err(err) => {
                        panic!("mount {}: {err}", dir.display());
                    }
                }
            })
            .as_ref()
    }
}
