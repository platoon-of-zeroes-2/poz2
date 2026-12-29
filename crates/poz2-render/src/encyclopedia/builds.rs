//! What a squad can put up in the field (issue #104): the rows of the engineer menus the
//! simulation builds from, so that a page and the build menu in the match list the same.

use poz2_sim::base::forward_assembly::is_forward_assembly_ebp;
use poz2_sim::construction::engineer_constructions::howitzer_emplacement_squad;
use poz2_sim::construction::retail_constructions::{FLAK_EMPLACEMENT_RANGE_M, RETAIL_MINE_ARM_SECS};
use poz2_sim::doctrine::sbps_stem;
use poz2_sim::stats::{ArmyStatsDb, UnitBlueprintStats};
use poz2_sim::{
    ConstructionCategory, ConstructionRuntime, Faction, FieldDefenseKind, MineTrigger, MineVehicleCritical, RetailConstructionRow,
    RetailConstructionSpec, SquadRole, construction_runtime, retail_builder_sbps,
};

use super::catalog::{Article, ArticleKind};
use super::unit_card::cost_line;
use super::unlocks::Unlocks;
use super::{number, one_line};

/// The rows of `unit`'s build menu in menu order: its own, or its army's for an engineer squad
/// without any (`SimWorld::squad_retail_constructions`). What the simulation does not run and
/// what nobody can unlock is on no menu in a match and not here.
pub(super) fn builds_of(stats: &ArmyStatsDb, unlocks: &Unlocks, army: Faction, unit: &UnitBlueprintStats) -> Vec<RetailConstructionRow> {
    let menu = |builder: &str| -> Vec<&RetailConstructionRow> {
        stats.retail_constructions.iter().filter(|r| r.builder_sbps == builder).collect()
    };
    let mut rows = menu(sbps_stem(&unit.retail_squad));
    if rows.is_empty() && unit.role == SquadRole::Pioneer {
        rows = menu(retail_builder_sbps(army));
    }
    rows.retain(|r| construction_runtime(&r.spec.ebp) != ConstructionRuntime::Unsimulated && unlocks.opens(&r.spec.req_upgrades));
    rows.sort_by_key(|r| r.spec.ui_pos_raw);
    let mut seen = std::collections::HashSet::new();
    rows.into_iter().filter(|r| seen.insert(r.spec.ebp.as_str())).cloned().collect()
}

fn sort_of(spec: &RetailConstructionSpec) -> &'static str {
    use ConstructionCategory as C;
    match spec.category {
        C::AntiPersonnelMine | C::LightAtMine | C::HeavyAtMine | C::StandardMine => "Mine",
        C::MineField => "Minefield",
        C::Bunker => "Bunker",
        C::RepairBunker => "Repair station",
        C::FlakEmplacement | C::Howitzer => "Emplacement",
        C::ForwardHq => "Forward base",
        C::Sandbags | C::BarbedWire | C::TankTrap | C::SlitTrench => "Field defense",
        C::FuelCache | C::MunitionsCache => "Resource cache",
        C::Other => match construction_runtime(&spec.ebp) {
            ConstructionRuntime::Field(kind) if kind.is_weapon_emplacement() => "Emplacement",
            _ => "Construction",
        },
    }
}

fn trigger(on: MineTrigger) -> &'static str {
    match on {
        MineTrigger::Infantry => "Goes off under infantry only; vehicles drive over it", // data-driven-ok: POZ2's own words
        MineTrigger::Vehicles => "Goes off under vehicles only; infantry walk over it", // data-driven-ok: POZ2's own words
        MineTrigger::InfantryAndLightVehicles => "Goes off under infantry and light vehicles, not under heavy armor", // data-driven-ok: POZ2's own words
    }
}

const ENGINE: &str = "Damages the vehicle's engine";

/// The page of one row of the menus.
pub(super) fn construction(stats: &ArmyStatsDb, army: Faction, row: &RetailConstructionRow) -> Article {
    use FieldDefenseKind as K;
    let spec = &row.spec;
    let mut article = Article::new(ArticleKind::Squad, army, &spec.display_name, &spec.icon_name, sort_of(spec));
    article.stems.push(spec.ebp.clone());
    article.gates = spec.req_upgrades.iter().flat_map(|entry| entry.split('+')).map(|term| format!("player:{term}")).collect();
    article.brief = one_line(&crate::gui::game_words(stats.construction_text(&spec.ebp)).join(" "));
    article.fact("COST", cost_line(spec.cost_mp, spec.cost_mun, spec.cost_fuel));
    article.seconds("BUILD TIME", spec.build_secs);
    article.count("HIT POINTS", row.hitpoints);
    let mut lines: Vec<String> = Vec::new();
    let armed = |secs: f32| format!("Armed {} s after it is laid", number(secs));
    match construction_runtime(&spec.ebp) {
        ConstructionRuntime::Mine(mine) => {
            article.count("INFANTRY DAMAGE", mine.infantry_damage);
            article.count("VEHICLE DAMAGE", mine.vehicle_damage);
            article.metres("BLAST RADIUS", mine.blast_radius);
            lines.push(trigger(mine.trigger).into());
            match mine.vehicle_critical {
                MineVehicleCritical::None => {}
                MineVehicleCritical::Debuff(secs) => {
                    lines.push(format!("Halves the vehicle's speed and turning for {} s", number(secs))); // data-driven-ok: POZ2's own words
                }
                MineVehicleCritical::EngineDamage => lines.push(ENGINE.into()),
                MineVehicleCritical::EngineDestroyed => lines.push("Stops the vehicle until it is repaired".into()), // data-driven-ok: POZ2's own words
            }
            lines.push(armed(RETAIL_MINE_ARM_SECS));
        }
        ConstructionRuntime::Field(K::TellerMine) => {
            article.count("VEHICLE DAMAGE", poz2_sim::TELLER_MINE_DAMAGE);
            lines.extend([trigger(MineTrigger::Vehicles).into(), ENGINE.into(), armed(poz2_sim::MINE_ARM_SECS)]);
        }
        ConstructionRuntime::Field(K::SMineField) => {
            article.count("INFANTRY DAMAGE", poz2_sim::SMINE_DAMAGE);
            article.metres("BLAST RADIUS", poz2_sim::SMINE_BLAST_RADIUS_M);
            article.count("MINES", f32::from(poz2_sim::SMINE_FIELD_SQUARES) * f32::from(poz2_sim::SMINE_MINES_PER_SQUARE));
            lines.extend([trigger(MineTrigger::Infantry).into(), armed(poz2_sim::MINE_ARM_SECS)]);
        }
        ConstructionRuntime::Field(K::LandMine) => {
            article.count("INFANTRY DAMAGE", poz2_sim::LAND_MINE_DAMAGE);
            article.count("VEHICLE DAMAGE", poz2_sim::LAND_MINE_DAMAGE);
            article.metres("BLAST RADIUS", poz2_sim::LAND_MINE_BLAST_RADIUS_M);
            lines.extend(["Goes off under infantry and vehicles alike".into(), ENGINE.into()]); // data-driven-ok: POZ2's own words
        }
        ConstructionRuntime::Field(K::FuelCache) => article.fact("INCOME", format!("+{} FU a minute", number(poz2_sim::FUEL_CACHE_FUEL_PER_MIN))),
        ConstructionRuntime::Field(K::MunitionsCache) => {
            article.fact("INCOME", format!("+{} MU a minute", number(poz2_sim::MUNITIONS_CACHE_MUN_PER_MIN)));
        }
        ConstructionRuntime::Field(_) if howitzer_emplacement_squad(&spec.ebp).is_some() => {
            lines.push("Comes with a crew of its own and stays where it is built".into()); // data-driven-ok: POZ2's own words
        }
        ConstructionRuntime::Field(_) | ConstructionRuntime::Unsimulated => {}
        ConstructionRuntime::Bunker { mg, reinforce_m } => {
            lines.extend(mg.then(|| "Has a machine gun".into()));
            article.metres("REINFORCES WITHIN", reinforce_m);
        }
        ConstructionRuntime::Repair => lines.push("Its crew repairs vehicles nearby".into()), // data-driven-ok: POZ2's own words
        ConstructionRuntime::Flak => {
            article.metres("RANGE", FLAK_EMPLACEMENT_RANGE_M);
            lines.push("Fires at infantry and light vehicles".into()); // data-driven-ok: POZ2's own words
        }
        ConstructionRuntime::ForwardHq { reinforce_m } => {
            article.metres("REINFORCES WITHIN", reinforce_m);
            // A Forward Assembly has to buy its medics.
            lines.push(if is_forward_assembly_ebp(&spec.ebp) {
                "Can be given a medical station, whose medics heal infantry nearby".into() // data-driven-ok: POZ2's own words
            } else {
                "Its medics heal infantry nearby".into() // data-driven-ok: POZ2's own words
            });
        }
    }
    if !spec.req_upgrades.is_empty() {
        lines.push("Has to be unlocked before it can be built".into());
    }
    article.lines = lines;
    article
}
