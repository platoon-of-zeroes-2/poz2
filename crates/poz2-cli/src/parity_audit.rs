//! All-five-faction retail discrepancy auditor.
//!
//! Compares what POZ2 fields and charges with `retail-truth-all-factions.json` from
//! `poz2 export-truth`, blueprint by blueprint: base buildings
//! ([`building_cost_for_faction`]), base research ([`BuildingTech`]), the squad behind each
//! [`SquadRole`] ([`ArmyStatsDb`]), and that squad's own command card
//! ([`ArmyStatsDb::squad_kits`]). Everything is matched by retail stem, never by a word in a
//! name. Squad hit points, model count, speed and the squad's own share of its population are
//! not in that JSON; when a VFS is mounted they are read from `AttribArchive.sga`.
//!
//! Things that look like differences, are not, and make no row:
//!
//! * **Headquarters.** Retail prices the entity, but no match ever builds one.
//! * **Posts that arrive with a purchase** (British and US Forces). An entity that costs
//!   nothing is compared by the research that raises it, which is what the sim charges.
//! * **[`poz2_sim::role_cost`]**, the price of a role with no army. It is what is left when no
//!   blueprint is known; the AI spends each army's real price
//!   (`PlayerObservation::role_costs`).
//! * **The damage of a weapon that deals none.** A rocket launcher lays with a dummy whose file
//!   says 0, and only its barrages fire; a sniper rifle also says 0 and kills through
//!   `soldier_sniped`. Both keep a stand-in in the stats: it marks the squad as armed, and a
//!   sniped man takes it. No round of a dummy is ever fired (automatic fire asks
//!   `primary_holds_auto_fire`, Attack Ground the file's `attack_ground_type`).
//! * **A gun fitted as the vehicle takes the field** (the Sd.Kfz. 222, the flame half-track).
//!   The truth JSON lists the hardpoints as authored; the vehicle's own `action_apply_ext`
//!   upgrade swaps them. Those guns are looked up through that upgrade and compared with
//!   their weapon file ([`fitted_weapon`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use poz2_rgd::{RgdFile, RgdTable, RgdValue};
use poz2_sim::squad_kits::RetailSquadKit;
use poz2_sim::stats::{ArmyStatsDb, extended_roster_sbps};
use poz2_sim::{
    BuildingKind, BuildingTech, Faction, SquadRole, UnitBlueprintStats, UnitVariant,
    building_build_secs_for_faction, building_cost_for_faction, variant_blueprint,
};
use poz2_vfs::Vfs;
use serde::Serialize;

/// Default report path. It lives next to the retail truth dump, outside the git repo.
pub const DEFAULT_REPORT_OUT: &str =
    "~/data-home/ai-data/poz2-audit-cache/parity-audit-report.json";

const SCHEMA: &str = "opencoh2.parity-audit.v2";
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
    /// `squad_population_ext.personnel_pop`: the squad's own population, on top of its men's.
    squad_pop: f64,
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
        audit_building(faction, file, building, out);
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
        let Some(squad) = find_squad(file, stem) else {
            continue;
        };
        match db.retail_unit_blueprint(stem) {
            Some(bp) => audit_squad(
                faction,
                SquadRole::LightTank,
                squad,
                bp,
                db,
                "retail_unit_blueprint",
                vfs,
                index,
                out,
            ),
            None => audit_unmapped_light_tank(faction, name, squad, db, out),
        }
    }
}

/// The research that raises a post no engineer builds.
fn raised_by(faction: Faction, kind: BuildingKind) -> Option<BuildingTech> {
    Some(match (faction, kind) {
        (Faction::UsForces, BuildingKind::Barracks) => BuildingTech::UsfActivatePlatoon,
        (Faction::UsForces, BuildingKind::SupportDepot) => BuildingTech::UsfActivateCompany,
        (Faction::UsForces, BuildingKind::MotorPool) => BuildingTech::UsfActivateBattalion,
        (Faction::British, BuildingKind::Barracks) => BuildingTech::BritishPlatoonPost,
        (Faction::British, BuildingKind::SupportDepot) => BuildingTech::BritishCompanyPost,
        _ => return None,
    })
}

fn audit_building(
    faction: Faction,
    file: &FactionFile,
    building: &BuildingFile,
    out: &mut Vec<Discrepancy>,
) {
    let Some(kind) = tier_kind(&building.tier).filter(|k| *k != BuildingKind::Hq) else {
        return;
    };
    let (mp, fuel) = building_cost_for_faction(faction, kind);
    let subject = format!("{} [{}]", building.display_name, building.tier);
    let mut detail = format!(
        "building_cost_for_faction / building_build_secs_for_faction for {} (BuildingKind::{kind:?}). Retail stem {}.",
        short_faction(faction),
        building.stem
    );
    // A British post's entity costs nothing: its price is the research that raises it. A US
    // post's entity has a price of its own (what it is worth when it falls), compared here; the
    // officer's dispatch the player pays for has its `tech_upgrade` row.
    let arrives = raised_by(faction, kind);
    let free = building.cost.manpower + building.cost.fuel <= COST_TOL;
    let raising = arrives.filter(|_| free).and_then(|tech| {
        file.buildings
            .iter()
            .flat_map(|b| &b.tech_upgrades)
            .find(|u| u.blueprint == tech.retail_blueprint())
    });
    let (manpower, retail_fuel, munition) = match raising {
        Some(up) => {
            detail.push_str(&format!(" Raised by {}.", up.blueprint));
            (up.cost_manpower, up.cost_fuel, up.cost_munition)
        }
        None => (building.cost.manpower, building.cost.fuel, building.cost.munition),
    };
    push_resource_triplet(
        out,
        faction,
        "building_cost",
        "building_cost",
        &subject,
        manpower,
        munition,
        retail_fuel,
        f64::from(mp),
        0.0,
        f64::from(fuel),
        &detail,
    );
    // The research carries the time of a post it raises (`tech_upgrade` rows).
    if arrives.is_none() {
        push_cost(
            out,
            faction,
            "building_time",
            "building_build_time",
            &subject,
            "build_time",
            building.cost.build_time_seconds,
            f64::from(building_build_secs_for_faction(faction, kind)),
            &detail,
        );
    }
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
    let Some(tech) = BuildingTech::ALL
        .into_iter()
        .find(|t| t.retail_blueprint() == upgrade.blueprint)
    else {
        push(
            out,
            faction,
            "tech_missing",
            "BuildingTech",
            &subject,
            "blueprint",
            Some(upgrade.cost_manpower),
            None,
            format!(
                "No BuildingTech is {} ({}). Retail cost {:.0} MP / {:.0} Mun / {:.0} Fuel in {:.0}s.",
                upgrade_title(upgrade),
                upgrade.blueprint,
                upgrade.cost_manpower,
                upgrade.cost_munition,
                upgrade.cost_fuel,
                upgrade.time_seconds
            ),
        );
        return;
    };
    let (mp, mun, fuel) = tech.cost();
    let detail = format!(
        "BuildingTech::{tech:?} costs {mp:.0}/{mun:.0}/{fuel:.0} MP/Mun/Fuel in {:.0}s. Retail {}.",
        tech.research_secs(),
        upgrade.blueprint
    );
    push_resource_triplet(
        out,
        faction,
        "tech_upgrade",
        "BuildingTech::cost",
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
        "BuildingTech::research_secs",
        &subject,
        "research_time",
        upgrade.time_seconds,
        f64::from(tech.research_secs()),
        &detail,
    );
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
    let body = vfs.zip(index).and_then(|(vfs, index)| read_body(vfs, index, &squad.stem));
    push_cost(
        out,
        faction,
        "squad_stat",
        table,
        &subject,
        "popcap",
        squad.cost.popcap + body.as_ref().map_or(0.0, |b| b.squad_pop),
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
    let fitted = vfs
        .zip(index)
        .and_then(|(vfs, index)| fitted_weapon(vfs, index, &squad.stem, &bp.weapon.weapon_stem));
    if let Some(weapon) = same_weapon(&squad.weapons, &bp.weapon.weapon_stem).or(fitted.as_ref()) {
        let wdetail = format!("{detail} Retail weapon `{}`.", weapon.blueprint);
        // A weapon that deals nothing has no penetration to compare either (module docs).
        let deals_damage = weapon.damage > 0.0;
        for (field, retail, sim) in [
            ("damage", weapon.damage, bp.weapon.damage),
            ("penetration_near", weapon.penetration.near, bp.weapon.pen_near),
            ("penetration_mid", weapon.penetration.mid, bp.weapon.pen_mid),
            ("penetration_far", weapon.penetration.far, bp.weapon.pen_far),
        ] {
            if deals_damage {
                push_approx(out, faction, "squad_weapon", table, &subject, field, retail, f64::from(sim), &wdetail);
            }
        }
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
    } else if squad.weapons.primary.is_some() {
        push(
            out,
            faction,
            "squad_weapon",
            table,
            &subject,
            "blueprint",
            None,
            None,
            format!(
                "{detail} The squad fights with `{}`, which its retail loadout does not carry.",
                bp.weapon.weapon_stem
            ),
        );
    }
    if let Some(body) = body {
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
    let kit = db.squad_kits.get(&squad.stem);
    audit_squad_upgrades(faction, &subject, squad, kit, out);
    audit_squad_abilities(faction, &subject, squad, kit, out);
}

/// The squad's signature abilities (grenades, satchels, snares, barrages) against the button
/// its own command card has for each.
fn audit_squad_abilities(
    faction: Faction,
    subject: &str,
    squad: &SquadFile,
    kit: Option<&RetailSquadKit>,
    out: &mut Vec<Discrepancy>,
) {
    let mut seen = BTreeSet::new();
    for ability in &squad.abilities {
        if is_commander_granted(&ability.path)
            || signature_family(&ability.blueprint, &ability.label).is_none()
            || !seen.insert(ability.blueprint.as_str())
        {
            continue;
        }
        let title = if ability.label.is_empty() {
            ability.blueprint.clone()
        } else {
            format!("{} ({})", ability.label, ability.blueprint)
        };
        let Some(spec) = kit.and_then(|k| k.ability(&ability.blueprint)) else {
            push(
                out,
                faction,
                "squad_ability",
                "squad_kits",
                subject,
                &ability.blueprint,
                Some(ability.cost_munition),
                None,
                format!(
                    "The squad's card has no {title}. Retail {:.0} MP / {:.0} Mun / {:.0} Fuel, cooldown {:.0}s.",
                    ability.cost_manpower,
                    ability.cost_munition,
                    ability.cost_fuel,
                    ability.cooldown_seconds
                ),
            );
            continue;
        };
        let detail = format!("Card ability {title}.");
        for (field, retail, sim) in [
            ("manpower", ability.cost_manpower, spec.cost_mp),
            ("munition", ability.cost_munition, spec.cost_mun),
            ("fuel", ability.cost_fuel, spec.cost_fuel),
            ("cooldown", ability.cooldown_seconds, spec.recharge_secs),
        ] {
            push_cost(
                out,
                faction,
                "squad_ability",
                "squad_kits",
                subject,
                &format!("{}_{field}", ability.blueprint),
                retail,
                f64::from(sim),
                &detail,
            );
        }
    }
}

fn audit_squad_upgrades(
    faction: Faction,
    subject: &str,
    squad: &SquadFile,
    kit: Option<&RetailSquadKit>,
    out: &mut Vec<Discrepancy>,
) {
    for upgrade in &squad.upgrades {
        if upgrade.applied_by_default {
            continue;
        }
        if upgrade.cost_manpower + upgrade.cost_munition + upgrade.cost_fuel <= COST_TOL {
            continue;
        }
        let subject = format!("{subject} / {}", upgrade_title(upgrade));
        let Some(spec) = kit.and_then(|k| k.upgrade(&upgrade.blueprint)) else {
            push(
                out,
                faction,
                "squad_upgrade_missing",
                "squad_kits",
                &subject,
                "blueprint",
                Some(upgrade.cost_munition.max(upgrade.cost_manpower)),
                None,
                format!(
                    "The squad's card has no {} ({}). Retail {:.0} MP / {:.0} Mun / {:.0} Fuel in {:.0}s.",
                    upgrade_title(upgrade),
                    upgrade.blueprint,
                    upgrade.cost_manpower,
                    upgrade.cost_munition,
                    upgrade.cost_fuel,
                    upgrade.time_seconds
                ),
            );
            continue;
        };
        let detail = format!("Card upgrade {}.", upgrade.blueprint);
        push_resource_triplet(
            out,
            faction,
            "squad_upgrade",
            "squad_kits",
            &subject,
            upgrade.cost_manpower,
            upgrade.cost_munition,
            upgrade.cost_fuel,
            f64::from(spec.cost_mp),
            f64::from(spec.cost_mun),
            f64::from(spec.cost_fuel),
            &detail,
        );
        push_cost(
            out,
            faction,
            "squad_upgrade",
            "squad_kits",
            &subject,
            "install_time",
            upgrade.time_seconds,
            f64::from(spec.time_secs),
            &detail,
        );
    }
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

/// The retail loadout's weapon `stem`.
fn same_weapon<'a>(weapons: &'a WeaponsFile, stem: &str) -> Option<&'a WeaponFile> {
    weapons
        .primary
        .iter()
        .chain(weapons.secondary.iter())
        .chain(weapons.others.iter())
        .find(|w| w.blueprint.eq_ignore_ascii_case(stem))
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

#[derive(Default)]
struct ArchiveIndex {
    ebps: HashMap<String, String>,
    sbps: HashMap<String, String>,
    upgrades: HashMap<String, String>,
    slot_items: HashMap<String, String>,
    weapons: HashMap<String, String>,
}

fn archive_index(vfs: &Vfs) -> ArchiveIndex {
    let mut index = ArchiveIndex::default();
    for entry in vfs.iter() {
        let path = entry.vfs_path.as_str();
        if !path.ends_with(".rgd") {
            continue;
        }
        let bucket = if path.contains("/ebps/") {
            &mut index.ebps
        } else if path.contains("/sbps/") {
            &mut index.sbps
        } else if path.contains("/upgrade/") {
            &mut index.upgrades
        } else if path.contains("/slot_item/") {
            &mut index.slot_items
        } else if path.contains("/weapon/") {
            &mut index.weapons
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
    index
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
    // A crew moves at its gun's pace: the gun is the entity that turns slowest (a 6-pounder's
    // crew turns slower than other crews, but not as slowly as its gun).
    let carriage = |stem: &String| {
        let entity = RgdFile::parse(&vfs.read(index.ebps.get(stem)?).ok()?).ok()?;
        let num = |key: &str| entity.root.get_path(&["moving_ext", key]).and_then(number);
        let turn = num("rotation_rate").filter(|r| (1.0..200.0).contains(r))?;
        Some((turn, num("speed_max").filter(|v| *v > 0.5)?))
    };
    let gun_speed = (loadout.len() > 1)
        .then(|| loadout.iter().filter_map(|(_, stem)| carriage(stem)).min_by(|a, b| a.0.total_cmp(&b.0)))
        .flatten()
        .map(|(_, speed)| speed);
    let squad_pop = rgd
        .root
        .get_path(&["squad_population_ext", "personnel_pop"])
        .and_then(number)
        .unwrap_or(0.0);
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
        squad_pop,
        models: *models,
        hp,
        speed: gun_speed.or(speed),
    })
}

/// Every string in `table`, as the stem it would name.
fn named_stems(table: &RgdTable, out: &mut BTreeSet<String>) {
    for entry in &table.entries {
        if let Some(text) = entry.value.as_str() {
            out.insert(stem_key(text));
        } else if let Some(child) = entry.value.as_table() {
            named_stems(child, out);
        }
    }
}

/// The weapon file `weapon`, if an upgrade one of the squad's vehicles applies to itself on
/// taking the field (`action_apply_ext`) fits it, straight or through a slot item.
fn fitted_weapon(vfs: &Vfs, index: &ArchiveIndex, squad_stem: &str, weapon: &str) -> Option<WeaponFile> {
    let weapon = stem_key(weapon);
    let root = |path: &String| Some(RgdFile::parse(&vfs.read(path).ok()?).ok()?.root);
    // The stems that `from`'s files name.
    let names = |from: &BTreeSet<String>, files: &HashMap<String, String>, key: Option<&str>| {
        let mut out = BTreeSet::new();
        for root in from.iter().filter_map(|stem| root(files.get(stem)?)) {
            match key {
                Some(key) => {
                    if let Some(part) = root.get(key).and_then(RgdValue::as_table) {
                        named_stems(part, &mut out);
                    }
                }
                None => named_stems(&root, &mut out),
            }
        }
        out
    };
    let squad = BTreeSet::from([stem_key(squad_stem)]);
    let entities = names(&squad, &index.sbps, Some("squad_loadout_ext"));
    let upgrades = names(&entities, &index.ebps, Some("action_apply_ext"));
    let mut fits = names(&upgrades, &index.upgrades, None);
    fits.extend(names(&fits, &index.slot_items, None));
    if !fits.contains(&weapon) {
        return None;
    }
    let path = index.weapons.get(&weapon)?;
    let truth = crate::truth_extract::weapon_truth(&root(path)?, &weapon, path);
    Some(WeaponFile {
        blueprint: truth.blueprint,
        damage: truth.damage,
        penetration: PenFile {
            near: truth.penetration.near,
            mid: truth.penetration.mid,
            far: truth.penetration.far,
        },
        suppression: truth.suppression,
        range: truth.range,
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
            .join("poz2-audit-cache/parity-audit-report.json");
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
        let satchel = db.squad_kits["penal_battalion_mp"]
            .ability("satchel_charge_throw_ability_mp")
            .expect("the Penals' satchel");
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
                            "blueprint": "made_up_package",
                            "label": "Made Up",
                            "cost_manpower": 0.0,
                            "cost_munition": 50.0,
                            "cost_fuel": 0.0,
                            "time_seconds": 30.0,
                            "applied_by_default": false
                        }, {
                            "blueprint": "conscript_ptrs_package",
                            "label": "Tank Hunter Package",
                            "cost_manpower": 0.0,
                            "cost_munition": 999.0,
                            "cost_fuel": 0.0,
                            "time_seconds": 35.0,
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
                            "cooldown_seconds": f64::from(satchel.recharge_secs),
                            "cost_manpower": 0.0,
                            "cost_munition": f64::from(satchel.cost_mun),
                            "cost_fuel": 0.0
                        }, {
                            "blueprint": "made_up_satchel",
                            "path": "attrib/abilities/soviet/modal_ability/grenades/made_up_satchel.rgd",
                            "label": "",
                            "cooldown_seconds": 1.0,
                            "cost_manpower": 0.0,
                            "cost_munition": 1.0,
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
        // An upgrade no card has is missing, one whose price is off drifts, and by its own stem.
        assert!(report.discrepancies.iter().any(|row| {
            row.kind == "squad_upgrade_missing" && row.subject.contains("Made Up")
        }));
        assert!(report.discrepancies.iter().any(|row| {
            row.kind == "squad_upgrade" && row.subject.contains("Tank Hunter") && row.field == "munition"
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
        // The Penals' satchel is on their card; the made-up one is not.
        let satchels: Vec<_> =
            report.discrepancies.iter().filter(|row| row.kind == "squad_ability").collect();
        assert_eq!(satchels.len(), 1, "{satchels:?}");
        assert!(satchels[0].field == "made_up_satchel" && satchels[0].poz2.is_none());
    }

    #[test]
    fn live_the_five_armies_match_the_installed_game() {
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
        let counted: usize = report.counts_by_kind.values().sum();
        assert_eq!(counted, report.discrepancy_count);
        let rows: Vec<String> = report
            .discrepancies
            .iter()
            .map(|r| format!("{} {} {}: {:?} / {:?}", r.kind, r.subject, r.field, r.retail, r.poz2))
            .collect();
        assert!(rows.is_empty(), "{} differences:\n{}", rows.len(), rows.join("\n"));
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
