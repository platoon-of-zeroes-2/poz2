//! The loadout calculator of a unit card (issue #67): what the unit is worth with the
//! veterancy, upgrades, picked-up weapons, losses, crew and merged Conscripts the reader sets.
//!
//! Everything is worked out from the loaded blueprint, its command card and the slot weapons
//! of the same database; the rules are those of the simulation (`install_kit_upgrade`,
//! `m72_fit_effects`, `can_pick_up_slot_item`, `is_m26_merge_target`), restated on a
//! blueprint because the simulation applies them to a squad on a map.

use poz2_sim::abilities::kit_upgrade_visibility::is_replacement_stem;
use poz2_sim::abilities::upgrade_effects::{FLAME_HALFTRACK_UPGRADE, UpgradeCondition, UpgradeEffects};
use poz2_sim::combat::flamethrowers::sapper_flamethrower;
use poz2_sim::combat::weapon_pickups::DEFAULT_PICKUP_SLOT_CAP;
use poz2_sim::construction::engineer_constructions::howitzer_emplacement_squad;
use poz2_sim::doctrine::sbps_stem;
use poz2_sim::duel_sim::buffs::{BuffOption, BuffSource};
use poz2_sim::duel_sim::{DuelCover, DuelSide, goes_indoors};
use poz2_sim::protocol::RetailUnitIdentity;
use poz2_sim::squad_kits::{RetailAbilitySpec, RetailSquadKit, RetailSquadUpgradeSpec, UpgradeArchetype};
use poz2_sim::squads::conditional_passives::{ConditionalPassive, PassiveWhen, Standing, passives_of, sum_of};
use poz2_sim::squads::squad_merge::{CONSCRIPT_ARMOR, CONSCRIPT_TARGET_SIZE};
use poz2_sim::stats::{self, ArmyStatsDb, ReinforceTerms, UnitBlueprintStats, VetRankModifiers, WeaponStats};
use poz2_sim::vehicles::quad_halftrack as quad;
use poz2_sim::vehicles::universal_carrier as carrier;
use poz2_sim::{ConstructionRuntime, CoverLevel, Faction, SquadRole, SquadUpgrade, construction_runtime, retail_slot_loadout};

use super::catalog::{Catalog, UnitEntry};
use super::number;
use super::unlocks::Unlocks;

/// A weapon that lies on the battlefield for any squad with a free slot.
pub(super) struct Pickup {
    pub(super) label: &'static str,
    pub(super) stem: &'static str,
}

/// The place of the flamethrower among [`PICKUPS`].
fn flamethrower() -> usize {
    PICKUPS.iter().position(|p| p.stem == FLAMETHROWER).unwrap_or_default()
}

const fn pickup(label: &'static str, stem: &'static str) -> Pickup {
    Pickup { label, stem }
}

const FLAMETHROWER: &str = "assault_engineer_flamethrower";
/// Why a squad with one of the two takes no other (`can_pick_up_slot_item`).
const ONE_SPECIALIST: &str = "one flamethrower or sweeper";

pub(super) const PICKUPS: [Pickup; 11] = [
    pickup("Bren", "tommy_bren_light_machine_gun_mp"),
    pickup("Bazooka", "m9_bazooka_mp"),
    pickup("Panzerschreck", "panzerschreck_54_atw_mp"),
    pickup("PIAT", "piat_launcher_mp"),
    pickup("LMG 42", "grenadier_mg42lmg_mp"),
    pickup("Flamethrower", FLAMETHROWER),
    pickup("BAR", "riflemen_bar_30_06_light_machine_gun_mp"),
    pickup("DP-28", "guard_troop_dp-28_light_machine_gun_mp"),
    pickup("PTRS-41", "guard_troop_ptrs_41_mp"),
    // The Obersoldaten's and the Paratroopers' packages hand these out, and both guns fall.
    pickup("LMG 34", "obersoldaten_mg34_lmg_moving_no_prone_mp"),
    pickup("M1919A6", "paratrooper_m1919a6_lmg_moving_mp"),
];

/// Retail `tommy_increased_squad_size_mp` (Bolster Squads) grows these by one soldier.
const BOLSTERED: [&str; 2] = ["tommy_squad_mp", "sapper_squad_mp"];
const BOLSTER_STEM: &str = "tommy_increased_squad_size_mp";

/// Veterancy bonuses that stop while an upgrade is fitted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct LostVet {
    /// Those of the gun the upgrade takes off.
    pub(super) gun: bool,
    /// The reach of the vehicle's reinforcement point: retail `reinforce_requirements` asks for
    /// the upgrade to be absent, and nobody rides in it any more.
    pub(super) reinforce: bool,
}

/// One upgrade a unit can be fitted with, and what it changes.
#[derive(Debug, Clone)]
pub(super) struct UpgradeOption {
    pub(super) stem: String,
    pub(super) name: String,
    pub(super) icon: String,
    /// Manpower, munitions, fuel.
    pub(super) cost: [f32; 3],
    pub(super) secs: f32,
    /// Weapon slots that must be free, and those it then holds.
    pub(super) needs: u8,
    pub(super) takes: u8,
    pub(super) vet: u8,
    pub(super) soldiers: u32,
    pub(super) mods: VetRankModifiers,
    pub(super) speed_add: f32,
    /// What holds only in cover, at a halt and so on, in words; not part of the numbers.
    pub(super) sometimes: Vec<String>,
    /// What it does to the sight of a unit that has come to a halt.
    halted: VetRankModifiers,
    /// What it does in cover, and out of it.
    pub(super) covered: [VetRankModifiers; 2],
    /// The gun every soldier (or the vehicle) fires instead of its own.
    pub(super) main: Option<WeaponStats>,
    /// Further weapons: how many of each.
    pub(super) arms: Vec<(u32, WeaponStats)>,
    removes: Vec<String>,
    /// The vehicle's other factory guns come off.
    strips: bool,
    sweeper: bool,
    /// The seven-man Conscripts carry no slot weapon.
    closes_slots: bool,
    pub(super) lost: LostVet,
    pub(super) gates: Vec<String>,
    forbids: Vec<String>,
    grants: Vec<String>,
}

impl UpgradeOption {
    fn bare(stem: &str, name: &str, icon: &str, cost: [f32; 3], secs: f32) -> Self {
        Self {
            stem: stem.into(),
            name: name.trim().into(),
            icon: icon.into(),
            cost,
            secs,
            needs: 0,
            takes: 0,
            vet: 0,
            soldiers: 0,
            mods: VetRankModifiers::default(),
            speed_add: 0.0,
            sometimes: Vec::new(),
            halted: VetRankModifiers::default(),
            covered: Default::default(),
            main: None,
            arms: Vec::new(),
            removes: Vec::new(),
            strips: false,
            sweeper: false,
            closes_slots: false,
            lost: LostVet::default(),
            gates: Vec::new(),
            forbids: Vec::new(),
            grants: Vec::new(),
        }
    }

    /// Whether the two cannot be fitted together, by either one's own requirement.
    fn clashes(&self, other: &Self) -> bool {
        let bars = |a: &Self, b: &Self| {
            a.forbids.iter().any(|f| match f.split_once(':') {
                Some(("squad", stem)) => stem == b.stem,
                Some(("slot", item)) => b.grants.iter().any(|g| g == item),
                _ => false,
            })
        };
        self.stem != other.stem && (bars(self, other) || bars(other, self))
    }

    /// Whether a soldier carries a flamethrower or a mine sweeper for it.
    fn specialist(&self) -> bool {
        self.sweeper || self.arms.iter().any(|(_, w)| w.weapon_stem == FLAMETHROWER)
    }

    /// What it changes, in words.
    pub(super) fn changes(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.soldiers > 0 {
            out.push(format!("+{} soldier in the squad", self.soldiers));
        }
        let gun = |w: &WeaponStats| {
            let dps: Vec<String> = super::unit_card::weapon_dps(w).map(number).into();
            // data-driven-ok: POZ2's own words
            let kills = executes_below(w).map(|share| format!(", executes infantry at {}", health_line(share)));
            let fire = format!("{} damage a hit, {} m, {} damage a second near / mid / far", number(w.damage), number(w.range_far), dps.join(" / "));
            fire + &kills.unwrap_or_default()
        };
        if let Some(w) = &self.main {
            out.push(format!("Main weapon becomes {}: {}", weapon_name(w), gun(w)));
        }
        for (count, w) in &self.arms {
            out.push(format!("{count} x {}: {}", weapon_name(w), gun(w)));
        }
        if self.sweeper {
            out.push("One soldier sweeps for mines and does not fire".into());
        }
        if self.closes_slots {
            out.push("The squad carries no slot weapon".into());
        }
        out.extend(gains_of(&self.mods).into_iter().map(|(_, words)| words));
        if self.speed_add.abs() > 0.01 {
            out.push(format!("{:+.1} m/s speed", self.speed_add));
        }
        out.extend(self.sometimes.iter().cloned());
        if self.lost.reinforce {
            out.push("Nobody rides in it or reinforces at it any more".into());
        }
        out
    }
}

/// A weapon's name; one the game gives none is named after its file.
pub(super) fn weapon_name(w: &WeaponStats) -> String {
    let name = w.name.trim();
    if !name.is_empty() && !name.contains("_mp") {
        return name.into();
    }
    let stem = if name.is_empty() { w.weapon_stem.as_str() } else { name };
    stem.trim_end_matches("_mp").split('_').filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The share of his full health at or below which a hit of `w` kills a soldier outright (the
/// retail `soldier_sniped` critical, `snipe_kills`).
pub(super) fn executes_below(w: &WeaponStats) -> Option<f32> {
    Some(w.snipe_health_frac).filter(|share| *share > 0.0)
}

/// `share` of a soldier's health in words; a sniper asks for none in particular.
pub(super) fn health_line(share: f32) -> String {
    if share >= 1.0 { "any HP".into() } else { format!("{}% HP or less", number(share * 100.0)) }
}

const AT_A_HALT: &str = "at a halt";

/// When the two of [`UpgradeOption::covered`] hold.
const IN_COVER: &str = "in cover";
const OUT_OF_COVER: &str = "out of cover";

/// Put the numbers of `effects` on `fit`, and into words what does not always hold.
fn fold(fit: &mut UpgradeOption, effects: &UpgradeEffects, kit: Option<&RetailSquadKit>) {
    let (mut mods, mut speed, mut sometimes) = (VetRankModifiers::default(), 0.0, Vec::new());
    let mut halted = VetRankModifiers::default();
    for m in &effects.modifiers {
        if !m.ability.is_empty() {
            let named = kit.and_then(|k| k.ability(&m.ability)).map(|a| a.display_name.as_str());
            let name = named.filter(|n| !n.trim().is_empty()).unwrap_or("One ability");
            if m.name == "ability_cost_munition_multiplier" {
                let price = if m.value <= 0.0 { "is free".into() } else { format!("costs {:+.0}%", (m.value - 1.0) * 100.0) };
                sometimes.push(format!("{name} {price}"));
            } else if m.name == "ability_recharge_time_modifier" {
                let change = if m.add { format!("{:+.0} s", m.value) } else { format!("{:+.0}%", (m.value - 1.0) * 100.0) };
                sometimes.push(format!("{name} recharge {change}"));
            }
            continue;
        }
        let mut one = VetRankModifiers::default();
        let mut faster = 0.0;
        fold_one(&m.name, m.add, m.value, &mut one, &mut faster);
        let when = match m.condition {
            UpgradeCondition::Always => {
                mods.combine(&one);
                speed += faster;
                continue;
            }
            UpgradeCondition::InCover => {
                fit.covered[0].combine(&one);
                IN_COVER
            }
            UpgradeCondition::OutOfCover => {
                fit.covered[1].combine(&one);
                OUT_OF_COVER
            }
            UpgradeCondition::Stationary => {
                halted.sight_mult *= one.sight_mult;
                halted.sight_add += one.sight_add;
                AT_A_HALT
            }
            UpgradeCondition::OutOfCombat => "out of combat",
        };
        sometimes.extend(gains_of(&one).into_iter().map(|(_, words)| format!("{words} ({when})")));
    }
    sometimes.dedup();
    (fit.mods, fit.speed_add, fit.sometimes, fit.halted) = (mods, speed, sometimes, halted);
}

/// The retail modifier `name` on the field it changes.
fn fold_one(name: &str, add: bool, v: f32, to: &mut VetRankModifiers, speed: &mut f32) {
    match (name, add) {
        ("accuracy_weapon_modifier", false) => to.accuracy_mult = v,
        ("received_accuracy_modifier", false) => to.received_accuracy_mult = v,
        ("received_damage_modifier", false) => to.received_damage_mult = v,
        ("cooldown_weapon_modifier", false) => to.cooldown_mult = v,
        ("reload_weapon_modifier", false) => to.reload_mult = v,
        ("damage_weapon_modifier", false) => to.damage_mult = v,
        ("damage_weapon_modifier", true) => to.damage_add = v,
        ("weapon_penetration_modifier" | "penetration_weapon_modifier", false) => to.penetration_mult = v,
        ("range_weapon_modifier", false) => to.range_mult = v,
        ("range_weapon_modifier", true) => to.range_add = v,
        ("weapon_suppression_modifier", false) => to.suppression_mult = v,
        ("detect_global_camouflage_radius", true) => to.detect_camo_add = v,
        ("capture_rate_squad_modifier", false) => to.capture_rate_mult = v,
        ("capture_revert_rate_squad_modifier", false) => to.capture_revert_rate_mult = v,
        ("squad_cost_manpower_modifier", false) => to.squad_cost_mp_mult = v,
        ("received_experience_squad_modifier", false) => to.received_xp_mult = v,
        ("weapon_burst_length_modifier", false) => to.burst_length_mult = v,
        ("weapon_scatter_modifier", false) => to.scatter_mult = v,
        ("horizontal_speed_weapon_modifier", false) => to.turret_traverse_mult = v,
        ("armor_modifier", false) => to.armor_mult = v,
        ("armor_modifier", true) => to.armor_add = v,
        ("speed_maximum_modifier", false) => to.speed_mult = v,
        ("speed_maximum_modifier", true) => *speed = v,
        ("rotation_speed_modifier", false) => to.rotation_mult = v,
        ("acceleration_multiplier", false) => to.acceleration_mult = v,
        ("deceleration_multiplier", false) => to.deceleration_mult = v,
        ("sight_radius_modifier", false) => to.sight_mult = v,
        ("sight_radius_modifier", true) => to.sight_add = v,
        ("health_maximum_modifier", false) => to.max_hp_mult = v,
        ("health_maximum_modifier", true) => to.bonus_hp = v,
        _ => {}
    }
}

/// What a bonus belongs to: the gun, the reinforcement point, or the unit itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Gun,
    Reinforce,
    Body,
}

/// Each bonus of `m` in words, with what it belongs to.
pub(super) fn gains_of(m: &VetRankModifiers) -> Vec<(Part, String)> {
    let mut out = Vec::new();
    let mut mult = |part: Part, v: f32, what: &str| {
        if (v - 1.0).abs() > 0.005 {
            out.push((part, format!("{:+.0}% {what}", (v - 1.0) * 100.0)));
        }
    };
    use Part::{Body, Gun, Reinforce};
    mult(Gun, m.accuracy_mult, "accuracy");
    mult(Gun, m.moving_accuracy_mult, "accuracy on the move");
    mult(Gun, m.cooldown_mult, "cooldown");
    mult(Gun, m.reload_mult, "reload");
    mult(Gun, m.damage_mult, "damage");
    mult(Gun, m.penetration_mult, "penetration");
    mult(Gun, m.range_mult, "range");
    mult(Gun, m.suppression_mult, "suppression");
    mult(Gun, m.burst_length_mult, "burst length");
    mult(Gun, m.burst_rof_mult, "rate of fire");
    mult(Gun, m.scatter_mult, "scatter");
    mult(Gun, m.turret_traverse_mult, "turret traverse");
    mult(Body, m.received_accuracy_mult, "hits taken");
    mult(Body, m.moving_received_accuracy_mult, "hits taken on the move");
    mult(Body, m.received_damage_mult, "damage taken");
    mult(Body, m.armor_mult, "armor");
    mult(Body, m.max_hp_mult, "HP");
    mult(Body, m.speed_mult, "speed");
    mult(Body, m.acceleration_mult, "acceleration");
    mult(Body, m.rotation_mult, "turn rate");
    mult(Body, m.sight_mult, "sight");
    mult(Body, m.capture_rate_mult, "capture rate");
    mult(Body, m.live.received_suppression_mult, "suppression taken");
    mult(Body, m.squad_cost_mp_mult, "reinforcement cost");
    mult(Body, m.received_xp_mult, "experience gained");
    mult(Reinforce, m.reinforce_radius_mult, "reinforcement radius");
    for (part, v, what) in [
        (Gun, m.damage_add, "damage"),
        (Gun, m.live.penetration_add, "penetration"),
        (Gun, m.range_add, "m range"),
        (Body, m.bonus_hp, "HP"),
        (Body, m.armor_add, "armor"),
        (Body, m.live.speed_add, "m/s speed"),
        (Body, m.sight_add, "m sight"),
        (Body, m.detect_camo_add, "m camouflage detection"),
    ] {
        if v.abs() > 0.01 {
            let sign = if v > 0.0 { "+" } else { "" };
            out.push((part, format!("{sign}{} {what}", number(v))));
        }
    }
    // A round of suppression is a small figure: one decimal would round it away.
    if m.live.suppression_add.abs() > 1e-4 {
        out.push((Gun, format!("{:+.3} suppression a round", m.live.suppression_add)));
    }
    out
}

/// `m` without the bonuses `lost` takes away.
fn without(m: &VetRankModifiers, lost: LostVet) -> VetRankModifiers {
    let mut m = m.clone();
    if lost.gun {
        for v in [
            &mut m.accuracy_mult,
            &mut m.moving_accuracy_mult,
            &mut m.cooldown_mult,
            &mut m.reload_mult,
            &mut m.damage_mult,
            &mut m.penetration_mult,
            &mut m.range_mult,
            &mut m.suppression_mult,
            &mut m.burst_length_mult,
            &mut m.burst_rof_mult,
            &mut m.scatter_mult,
            &mut m.turret_traverse_mult,
        ] {
            *v = 1.0;
        }
        (m.damage_add, m.range_add) = (0.0, 0.0);
    }
    if lost.reinforce {
        m.reinforce_radius_mult = 1.0;
    }
    m
}

pub(super) fn is_foot(unit: &UnitBlueprintStats) -> bool {
    !unit.role.is_vehicle() && !unit.role.is_team_weapon()
}

/// A squad on foot that can hold weapons it was not issued with: one the game gives slots.
pub(super) fn takes_pickups(unit: &UnitEntry) -> bool {
    is_foot(&unit.unit) && unit.slots > 0
}

/// A squad on foot that can take over a team weapon.
pub(super) fn takes_over(unit: &UnitBlueprintStats) -> bool {
    is_foot(unit) && unit.role != SquadRole::Sniper
}

/// Whether the unit is an emplacement: its gun is on an engineer's menu, and the simulation
/// keeps what is built from there on its site.
fn stays_put(unit: &UnitBlueprintStats) -> bool {
    RetailUnitIdentity::by_sbps(sbps_stem(&unit.retail_squad)).is_some_and(|gun| {
        howitzer_emplacement_squad(gun.ebps).is_some()
            || matches!(construction_runtime(gun.ebps), ConstructionRuntime::Field(kind) if kind.is_weapon_emplacement())
    })
}

/// Weapon slots of a squad: its kit's, else its blueprint's, else what the simulation gives.
pub(super) fn slots_of(unit: &UnitBlueprintStats, kit: Option<&RetailSquadKit>) -> u8 {
    if !is_foot(unit) {
        return 0;
    }
    kit.map(|k| k.max_weapon_slots).or(unit.weapon_slots).unwrap_or(DEFAULT_PICKUP_SLOT_CAP as u8)
}

fn is_m5(unit: &UnitBlueprintStats) -> bool {
    let stem = unit.retail_squad.as_str();
    ["m5_halftrack_squad_mp", "m5_halftrack_squad_brits_mp", "aef_halftrack_squad_mp"].contains(&stem)
}

/// A slot weapon of the database, named and with its file's stem on it.
fn slot_weapon(stats: &ArmyStatsDb, stem: &str) -> Option<WeaponStats> {
    let mut w = stats.slot_weapon(stem)?;
    if w.weapon_stem.is_empty() {
        w.weapon_stem = stem.into();
    }
    Some(w)
}

/// The weapons of [`PICKUPS`] in the same order, each with its icon.
pub(super) fn pickup_weapons(stats: &ArmyStatsDb) -> Vec<Option<(WeaponStats, String)>> {
    PICKUPS
        .iter()
        .map(|p| {
            let live = slot_weapon(stats, p.stem);
            let mut w = if p.stem == FLAMETHROWER { sapper_flamethrower(live) } else { live? };
            w.name = p.label.into();
            Some((w, weapon_icon(stats, p.stem)))
        })
        .collect()
}

/// Every upgrade `unit` can be fitted with, but for those that nobody can ever unlock.
pub(super) fn options_of(
    stats: &ArmyStatsDb,
    unlocks: &Unlocks,
    army: Faction,
    unit: &UnitBlueprintStats,
    kit: Option<&RetailSquadKit>,
) -> Vec<UpgradeOption> {
    let mut options: Vec<UpgradeOption> = Vec::new();
    let never = kit.map(|k| unlocks.never(k)).unwrap_or_default();
    for spec in kit.into_iter().flat_map(|k| &k.upgrades) {
        // One lost gun bought again: the whole package stands beside it.
        let whole = |o: &RetailSquadUpgradeSpec| !is_replacement_stem(&o.stem) && o.archetype == spec.archetype;
        let again = is_replacement_stem(&spec.stem) && kit.is_some_and(|k| k.upgrades.iter().any(whole));
        if !again && !spec.display_name.trim().is_empty() && !never.contains(&spec.stem.as_str()) {
            options.push(kit_option(stats, unit, spec, kit));
        }
    }
    if is_m5(unit) {
        let stem = quad::m5_quad_stem_for(&unit.retail_squad);
        let price = [0.0, stats::QUAD_FIFTY_COST_MUN, 0.0];
        let mut fit = UpgradeOption::bare(stem, "Quad .50 Cal (Anti-air Package)", quad::M5_QUAD_ICON, price, stats::QUAD_FIFTY_INSTALL_SECS);
        let mut gun = slot_weapon(stats, "m5_halftrack_quad_50_cal_m2hb_mp").unwrap_or_else(stats::quad_fifty_weapon);
        gun.name = "Quad .50 Cal M2HB".into();
        fit.main = Some(gun);
        fit.strips = true;
        fit.lost = LostVet { gun: true, reinforce: true };
        options.retain(|o| o.stem != stem);
        options.push(fit);
    }
    if unit.retail_squad.contains("universal_carrier") {
        for (stem, other) in [(carrier::UC_VICKERS_STEM, carrier::UC_WASP_STEM), (carrier::UC_WASP_STEM, carrier::UC_VICKERS_STEM)] {
            let Some(spec) = carrier::uc_upgrade_spec(stem) else { continue };
            let mut fit = UpgradeOption::bare(stem, &spec.display_name, &spec.icon_name, [0.0, spec.cost_mun, 0.0], spec.time_secs);
            if stem == carrier::UC_WASP_STEM {
                fit.main = Some(carrier::wasp_weapon());
                fit.mods.armor_add = 1.2;
            } else {
                fit.arms.push((1, carrier::vickers_k_weapon(&unit.weapon)));
            }
            fit.forbids.push(format!("squad:{other}"));
            options.push(fit);
        }
    }
    if slots_of(unit, kit) > 0 {
        let racks: &[(SquadUpgrade, &str)] = match army {
            Faction::UsForces => &[(SquadUpgrade::Bar, "Weapon rack: BAR"), (SquadUpgrade::Bazooka, "Weapon rack: Bazooka")],
            Faction::British => &[(SquadUpgrade::Bren, "Weapon rack: Bren"), (SquadUpgrade::Piat, "Weapon rack: PIAT")],
            _ => &[],
        };
        let tech = if army == Faction::British { "player:weapon_rack_unlock_mp" } else { "player:weapon_rack_upgrade_mp" };
        for (rack, name) in racks {
            let Some((stem, carriers)) = retail_slot_loadout(*rack) else { continue };
            let Some(mut weapon) = slot_weapon(stats, stem) else { continue };
            weapon.name = rack.label().into();
            let (mp, mun, fuel) = rack.cost();
            let mut fit = UpgradeOption::bare(&format!("rack_{stem}"), name, &weapon_icon(stats, stem), [mp, mun, fuel], 0.0);
            (fit.needs, fit.takes) = (1, 1);
            fit.arms.push((carriers, weapon));
            fit.gates.push(tech.into());
            options.push(fit);
        }
    }
    if army == Faction::British && BOLSTERED.contains(&unit.retail_squad.as_str()) {
        let icon = poz2_sim::BuildingTech::BritishBolsterSquads.icon_symbol();
        let mut fit = UpgradeOption::bare(BOLSTER_STEM, "Bolster Squads (+1 man)", icon, [0.0; 3], 0.0);
        fit.soldiers = 1;
        fit.gates.push(format!("player:{}", poz2_sim::BuildingTech::BritishBolsterSquads.retail_blueprint()));
        options.push(fit);
    }
    options.truncate(u32::BITS as usize);
    options
}

/// The art of slot weapon `stem`: that of a kit upgrade that hands it out.
fn weapon_icon(stats: &ArmyStatsDb, stem: &str) -> String {
    let same = |w: &str| w == stem || (stem.starts_with("panzerschreck") && w.starts_with("panzerschreck"));
    let hands_out = stats.squad_kits.values().flat_map(|k| &k.upgrades).filter(|u| same(&u.weapon_stem) && !u.icon_name.is_empty());
    // The table has no order of its own.
    let art = hands_out.min_by_key(|u| (u.weapons_granted, u.stem.as_str())).map(|u| u.icon_name.clone());
    // No squad buys a Bren: it comes from the British weapon rack.
    let rack = if stem.contains("bren") { "Icons_upgrades_icon_upgrade_british_bren" } else { "" };
    art.unwrap_or_else(|| rack.into())
}

fn kit_option(
    stats: &ArmyStatsDb,
    unit: &UnitBlueprintStats,
    spec: &RetailSquadUpgradeSpec,
    kit: Option<&RetailSquadKit>,
) -> UpgradeOption {
    use UpgradeArchetype as U;
    let cost = [spec.cost_mp, spec.cost_mun, spec.cost_fuel];
    let mut fit = UpgradeOption::bare(&spec.stem, &spec.display_name, &spec.icon_name, cost, spec.time_secs);
    let vehicle = unit.role.is_vehicle();
    fold(&mut fit, &spec.effects, kit);
    fit.soldiers = u32::from(spec.effects.soldiers_added);
    fit.vet = spec.vet_required;
    (fit.gates, fit.forbids) = (spec.gates.clone(), spec.forbidden.clone());
    fit.grants = spec.grants_slot_items.clone();
    fit.removes = spec.effects.weapons_removed.iter().filter(|w| **w != spec.weapon_stem).cloned().collect();
    if !vehicle {
        (fit.needs, fit.takes) = (spec.slot_item_size.max(spec.slots_taken), spec.slots_taken);
    }
    fit.sweeper = spec.archetype == U::Minesweeper;
    fit.closes_slots = spec.archetype == U::SquadSize && unit.retail_squad.contains("conscript");
    fit.lost.reinforce = spec.stem == FLAME_HALFTRACK_UPGRADE;

    let own_mount = |stem: &str| {
        unit.secondary_weapons.iter().find(|s| s.required_upgrade.is_some() && s.weapon_stem == stem)
    };
    let guns = &spec.effects.guns;
    if !guns.is_empty() {
        fit.strips = vehicle;
        let mut rest = guns.iter().filter(|g| own_mount(g).is_none());
        fit.main = rest.next().and_then(|g| slot_weapon(stats, g));
    }
    // A mount of its own that wakes up with the upgrade.
    let mounts = unit.secondary_weapons.iter().filter(|s| s.required_upgrade.as_deref() == Some(spec.stem.as_str()));
    fit.arms.extend(mounts.map(|s| (1, s.weapon.clone())));
    if !guns.is_empty() || !fit.arms.is_empty() || spec.weapon_stem.is_empty() || fit.sweeper {
        return fit;
    }
    let carriers = match spec.archetype {
        _ if vehicle => 1,
        U::Flamethrower => 1,
        _ if spec.weapons_granted > 0 => u32::from(spec.weapons_granted),
        U::Lmg | U::AssaultWeapon | U::AtWeapon | U::Pintle => u32::from(spec.slot_item_size.max(1)),
        _ => 0,
    };
    let live = slot_weapon(stats, &spec.weapon_stem);
    let weapon = if spec.archetype == U::Flamethrower { Some(sapper_flamethrower(live)) } else { live };
    if let Some(mut weapon) = weapon.filter(|_| carriers > 0) {
        if spec.archetype != U::Flamethrower {
            weapon.name = spec.display_name.trim_start_matches(|c: char| c.is_ascii_digit() || c == 'x' || c == ' ').into();
        }
        fit.arms.push((carriers, weapon));
    }
    fit
}

/// Something that can be switched on for a unit: an ability of its own, or what an officer, a
/// commander or a unit beside it gives it. Each is one the simulation runs
/// ([`poz2_sim::duel_sim::buffs`]).
#[derive(Debug, Clone)]
pub(super) struct Buff {
    pub(super) option: BuffOption,
    /// The gun it mounts, when it is another shell or belt.
    gun: Option<WeaponStats>,
}

pub(super) fn buffs_of(stats: &ArmyStatsDb, options: Vec<BuffOption>) -> Vec<Buff> {
    let gun = |option: &BuffOption| option.parts.iter().find_map(|p| p.gun).and_then(|stem| slot_weapon(stats, stem));
    options.into_iter().take(u32::BITS as usize).map(|option| Buff { gun: gun(&option), option }).collect()
}

impl Buff {
    /// Who gives it, where that is not the unit itself.
    pub(super) fn giver(&self) -> Option<String> {
        let rank = if self.option.vet > 0 { format!(", Vet {}", self.option.vet) } else { String::new() };
        match &self.option.source {
            BuffSource::Own => None,
            BuffSource::Squad(name) => Some(format!("{name}{rank}")),
            BuffSource::Order => Some("Commander".into()),
            BuffSource::Aura => Some("Near one of its own".into()),
        }
    }

    /// What tells it from another one of `list` with its name: the officer, or his rank where it is
    /// the same one.
    pub(super) fn told_apart(&self, list: &[Self]) -> Option<String> {
        let twin = list.iter().find(|b| b.option.name == self.option.name && b.option.key != self.option.key)?;
        if twin.option.source == self.option.source { Some(format!("Vet {}", self.option.vet)) } else { self.giver() }
    }

    /// How long it lasts.
    pub(super) fn lasts(&self) -> Option<String> {
        (self.option.secs > 0.0).then(|| format!("{} s", number(self.option.secs)))
    }

    /// What it changes on a unit of veterancy `vet`, in words.
    pub(super) fn words(&self, vet: u8) -> String {
        let say = |mods: &VetRankModifiers| gains_of(mods).into_iter().map(|(_, words)| words).collect::<Vec<_>>();
        let mut out = say(&self.option.mods(vet));
        out.extend(self.gun.as_ref().filter(|_| self.option.gun(vet).is_some()).map(|gun| {
            format!("fires {}, {} damage a hit, {} penetration", weapon_name(gun), number(gun.damage), number(gun.pen_near))
        }));
        let mut foe = VetRankModifiers::default();
        for part in self.option.foe.iter().filter(|p| vet >= p.vet) {
            foe.combine(&part.mods);
        }
        let foe = say(&foe);
        if !foe.is_empty() {
            let whom = if self.option.foe_vehicles { "an enemy vehicle" } else { "the enemy" };
            out.push(format!("on {whom}: {}", foe.join(", ")));
        }
        if self.option.still {
            out.push("the unit stays where it is".into());
        }
        out.join(", ")
    }
}

/// What the soldiers stand behind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Cover {
    #[default]
    Open,
    Light,
    Heavy,
    /// Inside a building: a switch of its own, beside the other three.
    Building,
}

impl Cover {
    pub(super) const ALL: [Self; 3] = [Self::Open, Self::Light, Self::Heavy];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Light => "LIGHT",
            Self::Heavy => "HEAVY",
            Self::Building => "IN A BUILDING",
        }
    }

    /// The name the simulation has for it.
    pub(super) fn level(self) -> CoverLevel {
        match self {
            Self::Open => CoverLevel::Open,
            Self::Light => CoverLevel::Light,
            Self::Heavy | Self::Building => CoverLevel::Heavy,
        }
    }

    fn staged(self) -> DuelCover {
        match self {
            Self::Open => DuelCover::Open,
            Self::Light => DuelCover::Light,
            Self::Heavy => DuelCover::Heavy,
            Self::Building => DuelCover::Building,
        }
    }
}

/// Soldiers who can get behind something: a hull and an emplacement stand as they are.
pub(super) fn takes_cover(unit: &UnitBlueprintStats) -> bool {
    !unit.role.is_vehicle() && !stays_put(unit)
}

/// Whether the unit can keep moving while it fights, or at least be moved.
pub(super) fn moves(unit: &UnitBlueprintStats) -> bool {
    !stays_put(unit) && unit.speed > 0.0
}

/// What the reader has set on one unit card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Loadout {
    pub(super) vet: u8,
    /// Bit `n`: the unit's `n`-th upgrade is fitted.
    pub(super) upgrades: u32,
    /// How many of each of [`PICKUPS`] the squad picked up.
    pub(super) pickups: [u8; PICKUPS.len()],
    /// Soldiers missing from the whole squad.
    pub(super) fallen: u8,
    /// The army whose infantry is offered as a new crew.
    pub(super) crew_army: Option<Faction>,
    /// The squad that mans the weapon, by its place in the catalog.
    pub(super) crew: Option<u16>,
    /// Conscripts among the soldiers.
    pub(super) merged: u8,
    pub(super) cover: Cover,
    /// Bit `n`: the `n`-th of the unit's own buffs is on.
    pub(super) buffs: u32,
    /// The same of what others give it.
    pub(super) support: u32,
    /// It keeps moving.
    pub(super) moving: bool,
}

/// One click on the calculator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoadChange {
    Vet(u8),
    Upgrade(u8),
    Pickup(u8),
    /// One less of a weapon that was picked up.
    DropPickup(u8),
    ClearPickups,
    Cover(Cover),
    MoreModels,
    FewerModels,
    CrewArmy(Option<Faction>),
    Crew(u16),
    MoreMerged,
    FewerMerged,
    /// One of the unit's own buffs, on or off.
    Buff(u8),
    /// One that others give it.
    Support(u8),
    Moving(bool),
}

/// Whether bit `at` of `bits` is set.
fn bit(bits: u32, at: usize) -> bool {
    at < u32::BITS as usize && bits & (1 << at) != 0
}

impl Loadout {
    pub(super) fn has(&self, at: usize) -> bool {
        bit(self.upgrades, at)
    }

    pub(super) fn buffed(&self, at: usize) -> bool {
        bit(self.buffs, at)
    }

    pub(super) fn supported(&self, at: usize) -> bool {
        bit(self.support, at)
    }

    /// The buffs in force: its own, then those of others.
    pub(super) fn switched_on<'a>(&'a self, unit: &'a UnitEntry) -> impl Iterator<Item = &'a Buff> {
        let own = unit.buffs.iter().enumerate().filter(|(at, _)| self.buffed(*at));
        own.chain(unit.support.iter().enumerate().filter(|(at, _)| self.supported(*at))).map(|(_, buff)| buff)
    }

    /// How many of the settings of the ADVANCED tab are not as the unit comes.
    pub(super) fn advanced(&self) -> u32 {
        let guns = self.pickups.iter().map(|n| u32::from(*n)).sum::<u32>();
        guns + self.support.count_ones() + u32::from(self.moving) + u32::from(self.cover == Cover::Building)
    }

    /// Why the unit's own buff `at` cannot be switched on now.
    pub(super) fn buff_barred(&self, unit: &UnitEntry, at: usize) -> Option<String> {
        let option = &unit.buffs.get(at)?.option;
        if option.vet > self.vet {
            return Some(format!("needs Vet {}", option.vet));
        }
        gates_shut(unit, self, &option.gates, &option.forbidden).map(|shut| match shut {
            AbilityState::Barred(why) => why,
            AbilityState::Needs(what) => format!("needs {what}"),
            AbilityState::Ready | AbilityState::Vet(_) => String::new(),
        })
    }

    /// The first upgrade that lets a unit of veterancy `vet` use its buff `at`, when that waits for
    /// one.
    pub(super) fn upgrade_for(unit: &UnitEntry, catalog: &Catalog, vet: u8, at: usize) -> Option<u8> {
        let with = |upgrade: u8| {
            let mut load = Self { vet, ..Self::default() };
            load.change(LoadChange::Upgrade(upgrade), unit, catalog);
            load
        };
        (0..unit.options.len() as u8).find(|upgrade| with(*upgrade).buff_barred(unit, at).is_none())
    }

    /// The unit as it is set up here, for a fight in the simulation.
    pub(super) fn duellist(&self, unit: &UnitEntry, catalog: &Catalog) -> DuelSide {
        let held = self.pickups.iter().zip(&PICKUPS);
        DuelSide {
            vet: self.vet,
            upgrades: self.fitted(unit).map(|o| o.stem.clone()).collect(),
            pickups: held.flat_map(|(n, pickup)| std::iter::repeat_n(pickup.stem.to_string(), usize::from(*n))).collect(),
            fallen: u32::from(self.fallen),
            merged: u32::from(self.merged),
            crew: self.crew_of(catalog).map(|crew| crew.unit.clone()),
            cover: self.cover.staged(),
            buffs: self.switched_on(unit).map(|buff| buff.option.key.clone()).collect(),
            moving: self.moving,
            ..DuelSide::stock(unit.army, unit.unit.clone())
        }
    }

    pub(super) fn fitted<'a>(&'a self, unit: &'a UnitEntry) -> impl Iterator<Item = &'a UpgradeOption> {
        unit.options.iter().enumerate().filter(|(at, _)| self.has(*at)).map(|(_, option)| option)
    }

    fn crew_of<'a>(&self, catalog: &'a Catalog) -> Option<&'a UnitEntry> {
        self.crew.and_then(|at| catalog.units.get(at as usize))
    }

    /// Soldiers of the whole squad: those it is fielded with, or its new crew's, and the ones
    /// its upgrades add.
    pub(super) fn max_models(&self, unit: &UnitEntry, catalog: &Catalog) -> u32 {
        let base = self.crew_of(catalog).map_or(unit.unit.models, |crew| crew.unit.models);
        base + self.fitted(unit).map(|o| o.soldiers).sum::<u32>()
    }

    pub(super) fn models(&self, unit: &UnitEntry, catalog: &Catalog) -> u32 {
        self.max_models(unit, catalog).saturating_sub(u32::from(self.fallen)).max(1)
    }

    /// What the squad picked up, in words: `2 Bren, 1 PIAT`.
    pub(super) fn picked_up(&self) -> String {
        let held = self.pickups.iter().zip(&PICKUPS).filter(|(n, _)| **n > 0);
        held.map(|(n, pickup)| format!("{n} {}", pickup.label)).collect::<Vec<_>>().join(", ")
    }

    /// `(held, all)` weapon slots.
    pub(super) fn slots(&self, unit: &UnitEntry) -> (u8, u8) {
        let all = if self.fitted(unit).any(|o| o.closes_slots) { 0 } else { unit.slots };
        let gone = |stem: &str| self.fitted(unit).any(|o| o.removes.iter().any(|r| r == stem));
        let issued: u8 = unit.unit.spawn_weapons.iter().filter(|w| !gone(&w.weapon.weapon_stem)).map(|w| w.slots).sum();
        let fitted: u8 = self.fitted(unit).map(|o| o.takes).sum();
        (issued + fitted + self.pickups.iter().sum::<u8>(), all)
    }

    fn free_slots(&self, unit: &UnitEntry) -> u8 {
        let (held, all) = self.slots(unit);
        all.saturating_sub(held)
    }

    /// This loadout with the upgrades that rule out number `at` taken off.
    fn making_way(&self, unit: &UnitEntry, at: usize) -> Self {
        let mut to = *self;
        let clash = |i: usize| unit.options[i].clashes(&unit.options[at]);
        for i in (0..unit.options.len()).filter(|i| clash(*i)) {
            to.upgrades &= !(1 << i);
        }
        to
    }

    /// Why upgrade `at` cannot be fitted now; one that rules it out makes way by itself.
    pub(super) fn upgrade_barred(&self, unit: &UnitEntry, at: usize) -> Option<String> {
        let option = unit.options.get(at)?;
        if self.has(at) {
            return None;
        }
        if option.vet > self.vet {
            return Some(format!("needs Vet {}", option.vet));
        }
        let kin = |gate: &String| {
            let stem = gate.strip_prefix("squad:")?;
            unit.options.iter().position(|o| o.stem == stem)
        };
        let asked: Vec<usize> = option.gates.iter().filter_map(kin).collect();
        if !asked.is_empty() && !asked.iter().any(|i| self.has(*i)) {
            return Some(format!("needs {}", unit.options[asked[0]].name));
        }
        let to = self.making_way(unit, at);
        if is_foot(&unit.unit) && option.specialist() && (to.pickups[flamethrower()] > 0 || to.fitted(unit).any(UpgradeOption::specialist)) {
            return Some(ONE_SPECIALIST.into());
        }
        let armed = option.needs > 0 && !unit.unit.role.is_vehicle();
        (armed && to.free_slots(unit) < option.needs).then(|| "no free weapon slot".into())
    }

    /// Why no more of pickup `at` can be taken.
    pub(super) fn pickup_barred(&self, unit: &UnitEntry, at: usize, catalog: &Catalog) -> Option<&'static str> {
        if !takes_pickups(unit) {
            return Some("no weapon slots");
        }
        if at == flamethrower() && (self.pickups[at] > 0 || self.fitted(unit).any(UpgradeOption::specialist)) {
            return Some(ONE_SPECIALIST);
        }
        if self.free_slots(unit) == 0 {
            return Some("no free weapon slot");
        }
        (self.carriers(unit) >= self.models(unit, catalog)).then_some("every soldier carries one")
    }

    /// Soldiers whose hands a slot weapon fills. One that takes no slot (the G43s a Jaeger
    /// Command Squad comes with) is laid down for a weapon that does.
    fn carriers(&self, unit: &UnitEntry) -> u32 {
        let gone = |stem: &str| self.fitted(unit).any(|o| o.removes.iter().any(|r| r == stem));
        let issued: u32 = unit.unit.spawn_weapons.iter().filter(|w| w.slots > 0 && !gone(&w.weapon.weapon_stem)).map(|w| w.carriers).sum();
        let fitted: u32 = self.fitted(unit).flat_map(|o| &o.arms).map(|(count, _)| *count).sum();
        issued + fitted + self.pickups.iter().map(|n| u32::from(*n)).sum::<u32>()
    }

    pub(super) fn change(&mut self, change: LoadChange, unit: &UnitEntry, catalog: &Catalog) {
        match change {
            LoadChange::Vet(rank) => self.vet = rank.min(unit.max_vet),
            LoadChange::Upgrade(at) => {
                let at = at as usize;
                if self.has(at) {
                    self.upgrades &= !(1 << at);
                } else if at < unit.options.len() && self.upgrade_barred(unit, at).is_none() {
                    *self = self.making_way(unit, at);
                    self.upgrades |= 1 << at;
                }
            }
            LoadChange::Pickup(at) if (at as usize) < PICKUPS.len() => {
                let at = at as usize;
                if self.pickup_barred(unit, at, catalog).is_none() {
                    self.pickups[at] += 1;
                }
            }
            LoadChange::Pickup(_) => {}
            LoadChange::DropPickup(at) => {
                if let Some(n) = self.pickups.get_mut(at as usize) {
                    *n = n.saturating_sub(1);
                }
            }
            LoadChange::ClearPickups => self.pickups = Default::default(),
            LoadChange::Cover(cover) => {
                self.cover = cover;
                self.moving &= cover != Cover::Building;
            }
            LoadChange::Buff(at) => {
                let at = at as usize;
                if self.buffed(at) {
                    self.buffs &= !(1 << at);
                } else if let Some(buff) = unit.buffs.get(at).filter(|_| self.buff_barred(unit, at).is_none()) {
                    self.buffs |= 1 << at;
                    self.moving &= !buff.option.still;
                }
            }
            LoadChange::Support(at) => {
                let at = at as usize;
                if self.supported(at) {
                    self.support &= !(1 << at);
                } else if let Some(buff) = unit.support.get(at) {
                    for (i, _) in unit.support.iter().enumerate().filter(|(_, other)| other.option.same_order(&buff.option)) {
                        self.support &= !(1 << i);
                    }
                    self.support |= 1 << at;
                    self.moving &= !buff.option.still;
                }
            }
            LoadChange::Moving(moving) => {
                self.moving = moving && moves(&unit.unit);
                if self.moving {
                    if self.cover == Cover::Building {
                        self.cover = Cover::Open;
                    }
                    // Nobody digs in and walks on.
                    for (bits, list) in [(&mut self.buffs, &unit.buffs), (&mut self.support, &unit.support)] {
                        for (at, _) in list.iter().enumerate().filter(|(_, buff)| buff.option.still) {
                            *bits &= !(1 << at);
                        }
                    }
                }
            }
            LoadChange::MoreModels => self.fallen = self.fallen.saturating_sub(1),
            LoadChange::FewerModels => self.fallen = self.fallen.saturating_add(1),
            LoadChange::CrewArmy(army) => {
                self.crew_army = army;
                if army.is_none() {
                    self.crew = None;
                }
            }
            LoadChange::Crew(at) => self.crew = catalog.units.get(at as usize).is_some_and(|u| takes_over(&u.unit)).then_some(at),
            LoadChange::MoreMerged => self.merged = self.merged.saturating_add(1),
            LoadChange::FewerMerged => self.merged = self.merged.saturating_sub(1),
        }
        self.settle(unit, catalog);
    }

    /// Take off whatever the last change left without a rank, a slot or a soldier.
    pub(super) fn settle(&mut self, unit: &UnitEntry, catalog: &Catalog) {
        self.vet = self.vet.min(unit.max_vet);
        if !unit.unit.role.is_team_weapon() {
            (self.crew, self.crew_army) = (None, None);
        }
        let roofless = self.cover == Cover::Building && !goes_indoors(&unit.unit);
        if !takes_cover(&unit.unit) || roofless {
            self.cover = Cover::Open;
        }
        self.moving &= moves(&unit.unit);
        // One flamethrower or sweeper: what was fitted stays, what lies on the ground can wait.
        let most = u8::from(takes_pickups(unit) && !self.fitted(unit).any(UpgradeOption::specialist));
        self.pickups[flamethrower()] = self.pickups[flamethrower()].min(most);
        for at in 0..unit.options.len() {
            if self.has(at) {
                let mut rest = *self;
                rest.upgrades &= !(1 << at);
                let why = rest.upgrade_barred(unit, at);
                if why.is_some_and(|why| why.starts_with("needs") || why == ONE_SPECIALIST) {
                    *self = rest;
                }
            }
        }
        for at in 0..u32::BITS as usize {
            if self.buffed(at) && (at >= unit.buffs.len() || self.buff_barred(unit, at).is_some()) {
                self.buffs &= !(1 << at);
            }
            if self.supported(at) && at >= unit.support.len() {
                self.support &= !(1 << at);
            }
        }
        // Weapons that no longer have a slot are dropped, the last kind first.
        while self.pickups.iter().any(|n| *n > 0) && {
            let (held, all) = self.slots(unit);
            held > all
        } {
            if let Some(n) = self.pickups.iter_mut().rev().find(|n| **n > 0) {
                *n -= 1;
            }
        }
        let most = self.max_models(unit, catalog);
        self.fallen = self.fallen.min(most.saturating_sub(1) as u8);
        let room = if self.merges(unit, catalog) { self.models(unit, catalog) - 1 } else { 0 };
        self.merged = self.merged.min(room as u8);
    }

    /// Whether Conscripts can merge into the unit: the simulation's own rule for a squad
    /// (`is_m26_merge_target`), and only the Red Army has Conscripts to give.
    pub(super) fn merges(&self, unit: &UnitEntry, catalog: &Catalog) -> bool {
        let crew = self.crew_of(catalog).is_none_or(|crew| crew.army == Faction::Soviet);
        crew && merge_eligible(unit.army, &unit.unit)
    }

    /// The bonuses the fitted upgrades take away, and the name of the one that does.
    fn lost(&self, unit: &UnitEntry) -> (LostVet, Option<String>) {
        let mut lost = LostVet::default();
        let mut by = None;
        for option in self.fitted(unit).filter(|o| o.lost != LostVet::default()) {
            lost.gun |= option.lost.gun;
            lost.reinforce |= option.lost.reinforce;
            by = Some(option.name.clone());
        }
        (lost, by)
    }
}

pub(super) fn merge_eligible(army: Faction, unit: &UnitBlueprintStats) -> bool {
    let key = format!("{} {}", unit.retail_squad, unit.display_name).to_lowercase();
    let barred = ["conscript", "officer", "commissar", "lieutenant", "captain", "major", "partisan", "commander"];
    army == Faction::Soviet
        && !unit.role.is_vehicle()
        && unit.role != SquadRole::Sniper
        && unit.models > 1
        && !barred.iter().any(|word| key.contains(word))
}

/// One bonus of a rank, as the unit stands.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Gain {
    pub(super) words: String,
    /// Why it does nothing with the upgrades that are fitted.
    pub(super) lost: Option<String>,
}

/// One rank of the unit's veterancy.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct VetStep {
    pub(super) rank: u8,
    pub(super) xp: f32,
    pub(super) reached: bool,
    pub(super) gains: Vec<Gain>,
}

pub(super) fn vet_steps(unit: &UnitEntry, load: &Loadout) -> Vec<VetStep> {
    let (lost, by) = load.lost(unit);
    let by = by.unwrap_or_default();
    (1..=unit.max_vet)
        .map(|rank| {
            let mut gains = Vec::new();
            let mut xp = 0.0;
            for m in unit.unit.vet_ranks.iter().filter(|m| m.rank == rank) {
                xp = m.xp_required;
                gains.extend(gains_of(m).into_iter().map(|(part, words)| Gain {
                    words,
                    lost: match part {
                        Part::Gun if lost.gun => Some(format!("not for the {by}")),
                        Part::Reinforce if lost.reinforce => Some(format!("no reinforcing with the {by}")),
                        _ => None,
                    },
                }));
                for a in &m.ability_mods {
                    let name = unit.abilities.iter().find(|u| u.stem == a.ability).map(|u| u.display_name.as_str());
                    let Some(name) = name.filter(|n| !n.trim().is_empty()) else { continue };
                    let mut said = Vec::new();
                    for (from, to, what) in [
                        (100.0, a.recharge(100.0), "recharge"),
                        (100.0, a.range(100.0), "range"),
                        (100.0, a.cost_mun(100.0), "cost"),
                        (100.0, a.duration(100.0), "duration"),
                    ] {
                        if f32::abs(to - from) > 0.5 {
                            said.push(format!("{:+.0}% {what}", to - from));
                        }
                    }
                    if !said.is_empty() {
                        gains.push(Gain { words: format!("{name}: {}", said.join(", ")), lost: None });
                    }
                }
            }
            for a in unit.abilities.iter().filter(|a| a.vet_required == rank) {
                let state = ability_state(unit, &Loadout { vet: rank, ..*load }, a);
                let lost = match state {
                    AbilityState::Barred(why) => Some(why),
                    _ => None,
                };
                gains.push(Gain { words: format!("Unlocks {}", a.display_name), lost });
            }
            gains.dedup();
            if gains.is_empty() {
                let label = unit.unit.vet_ranks.iter().find(|m| m.rank == rank).map(|m| m.label.trim().to_string());
                let unknown = if unit.unit.vet_ranks.is_empty() {
                    "Its bonuses are read from an installed game"
                } else {
                    "No change in numbers"
                };
                let words = label.filter(|l| !l.is_empty()).unwrap_or_else(|| unknown.into());
                gains.push(Gain { words, lost: None });
            }
            VetStep { rank, xp, reached: rank <= load.vet, gains }
        })
        .collect()
}

/// Whether an ability of the unit can be used as the unit stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AbilityState {
    Ready,
    /// The rank it opens at.
    Vet(u8),
    /// An upgrade it needs.
    Needs(String),
    /// An upgrade that switches it off.
    Barred(String),
}

pub(super) fn ability_state(unit: &UnitEntry, load: &Loadout, ability: &RetailAbilitySpec) -> AbilityState {
    let shut = gates_shut(unit, load, &ability.gates, &ability.forbidden);
    match shut {
        Some(AbilityState::Barred(why)) => AbilityState::Barred(why),
        _ if ability.vet_required > load.vet => AbilityState::Vet(ability.vet_required),
        shut => shut.unwrap_or(AbilityState::Ready),
    }
}

/// What the fitted upgrades leave shut of something with these `gates` and `forbidden`: an
/// upgrade that bars it, or else one of those it asks for, itself or for the gun it hands out.
fn gates_shut(unit: &UnitEntry, load: &Loadout, gates: &[String], forbidden: &[String]) -> Option<AbilityState> {
    let means = |gate: &String, o: &UpgradeOption| match gate.split_once(':') {
        Some(("squad", stem)) => o.stem == stem,
        Some(("slot", item)) => o.grants.iter().any(|g| g == item),
        _ => false,
    };
    if let Some(option) = load.fitted(unit).find(|o| forbidden.iter().any(|f| means(f, o))) {
        return Some(AbilityState::Barred(format!("not with the {}", option.name)));
    }
    let asked = || (0..unit.options.len()).filter(|at| gates.iter().any(|gate| means(gate, &unit.options[*at])));
    let first = asked().next()?;
    (!asked().any(|at| load.has(at))).then(|| AbilityState::Needs(unit.options[first].name.clone()))
}

/// A passive of the unit, and what it does as the unit stands.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct PassiveLine {
    /// What it is called, or what it waits for: `To the Last Man (4 men lost)`, `In cover`.
    pub(super) name: String,
    /// What it changes: now if it is `on`, else once it is.
    pub(super) words: String,
    /// Whether the figures count it.
    pub(super) on: bool,
    /// The ability that stands for it on the command card.
    pub(super) ability: &'static str,
}

/// What `mods` and the rest of a passive change, in words.
fn passive_words(mods: &VetRankModifiers, passive: &ConditionalPassive) -> String {
    let mut words: Vec<String> = gains_of(mods).into_iter().map(|(_, words)| words).collect();
    if passive.speed_add != 0.0 {
        words.push(format!("{:+.0} m/s speed", passive.speed_add));
    }
    if passive.mends {
        words.push("wounds heal".into());
    }
    words.join(", ")
}

/// The passives of a squad in `standing`, with `lost` soldiers missing.
fn passive_lines(unit: &UnitEntry, list: &[ConditionalPassive], standing: &Standing, lost: u32) -> Vec<PassiveLine> {
    let mut out = Vec::new();
    let from = |vet: u8| if standing.vet < vet { format!(", from Vet {vet}") } else { String::new() };
    let steps: Vec<&ConditionalPassive> = list.iter().filter(|p| matches!(p.when, PassiveWhen::MembersAtMost(_))).collect();
    if let Some(step) = steps.first() {
        let called = unit.abilities.iter().find(|a| a.stem == step.ability).map(|a| a.display_name.trim());
        // data-driven-ok: the word where no game is installed
        let called = called.filter(|name| !name.is_empty()).unwrap_or("To the Last Man");
        let on = steps.iter().any(|p| p.holds(standing) == Some(true));
        let (name, words) = if on {
            let men = if lost == 1 { "man" } else { "men" };
            (format!("{called} ({lost} {men} lost)"), passive_words(&sum_of(steps.iter().copied(), standing), step))
        } else {
            (format!("{called} (for every man lost{})", from(step.vet)), passive_words(&step.mods, step))
        };
        out.push(PassiveLine { name, words, on, ability: step.ability });
    }
    for passive in list.iter().filter(|p| !matches!(p.when, PassiveWhen::MembersAtMost(_))) {
        let when = match passive.when {
            PassiveWhen::Always | PassiveWhen::MembersAtMost(_) => "Always",
            PassiveWhen::InCover => "In cover",
            PassiveWhen::OutOfCover => "Out of cover",
            PassiveWhen::Halted => "At a halt",
            PassiveWhen::OutOfCombat => "Out of combat",
            PassiveWhen::OutOfCombatInSupply => "Out of combat and in supply",
            PassiveWhen::NearOwnVehicle => "Near a vehicle of its own", // data-driven-ok: POZ2's own words
            PassiveWhen::InHomeSector => "In its own base",
        };
        out.push(PassiveLine {
            name: format!("{when}{}", from(passive.vet)),
            words: passive_words(&passive.mods, passive),
            on: passive.holds(standing) == Some(true),
            ability: passive.ability,
        });
    }
    out
}

/// A unit as the reader has set it up: what the card, the bars and the comparison show.
#[derive(Debug, Clone)]
pub(super) struct Fielded {
    pub(super) models: u32,
    pub(super) max_models: u32,
    /// The mean of the soldiers that stand.
    pub(super) hp_per_model: f32,
    pub(super) squad_hp: f32,
    pub(super) armor: (f32, f32),
    pub(super) size: f32,
    /// What veterancy and upgrades leave of the damage of a hit.
    pub(super) damage_taken: f32,
    pub(super) speed: f32,
    /// An emplacement: it never leaves the place it was built on.
    pub(super) immobile: bool,
    /// It fires on the move, if it can.
    pub(super) moving: bool,
    pub(super) sight: f32,
    /// What it sees once it has come to a halt, where that is another figure.
    pub(super) sight_halted: Option<f32>,
    pub(super) cost: [f32; 3],
    /// One soldier who fills a gap in it, when it can be reinforced.
    pub(super) reinforce: Option<ReinforceTerms>,
    pub(super) popcap: u32,
    pub(super) main: WeaponStats,
    /// Every weapon that fires, and how many of it.
    pub(super) arms: Vec<(u32, WeaponStats)>,
    /// What the numbers leave out or assume.
    pub(super) notes: Vec<String>,
    /// Its passives: those that hold now, and those that wait for something.
    pub(super) passives: Vec<PassiveLine>,
}

/// Whose hands a weapon is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mount {
    Main,
    /// A soldier's slot weapon.
    Slot,
    /// A vehicle's other guns.
    Hull,
}

/// `w` of a squad with the bonuses `m`, as the simulation gives them out: everything that reshapes
/// the gun itself is the main gun's, and a hull's other guns share the damage.
fn drilled(w: &WeaponStats, m: &VetRankModifiers, mount: Mount, moving: bool) -> WeaponStats {
    let mut w = w.clone();
    if mount != Mount::Slot {
        w.damage = (w.damage + if mount == Mount::Main { m.damage_add } else { 0.0 }) * m.damage_mult;
    }
    let accuracy = m.accuracy_mult * if moving { m.moving_accuracy_mult } else { 1.0 };
    for acc in [&mut w.acc_near, &mut w.acc_mid, &mut w.acc_far] {
        *acc *= accuracy;
    }
    let more = if mount == Mount::Main { m.live.penetration_add } else { 0.0 };
    for pen in [&mut w.pen_near, &mut w.pen_mid, &mut w.pen_far] {
        *pen = (*pen + more) * m.penetration_mult;
    }
    w.cooldown_secs *= m.cooldown_mult;
    w.reload_secs *= m.reload_mult;
    w.suppression_per_shot *= m.suppression_mult;
    if mount != Mount::Main {
        return w;
    }
    w.burst_duration_secs *= m.burst_length_mult;
    w.burst_rate_of_fire *= m.burst_rof_mult;
    let far = m.weapon_range(w.range_far);
    if (far - w.range_far).abs() > 0.01 {
        // The bands stay where they are: it only reaches further.
        w.range_far_band = w.far_breakpoint();
        w.range_far = far;
    }
    w
}

pub(super) fn field(catalog: &Catalog, unit: &UnitEntry, load: &Loadout) -> Fielded {
    let bp = &unit.unit;
    let crew = load.crew_of(catalog).filter(|_| bp.role.is_team_weapon());
    let body = crew.map_or(bp, |crew| &crew.unit);
    let mut notes = Vec::new();
    let (mut hp, mut armor) = (body.hp_per_model, (body.armor_front, body.armor_rear));
    let (mut size, mut speed, mut sight) = (body.target_size, bp.speed, bp.vision_radius);
    let mut cost = [bp.cost_mp, bp.cost_mun, bp.cost_fuel];
    let (mut fits, mut halted) = (VetRankModifiers::default(), VetRankModifiers::default());

    // What the squad's passives and its cover come to as it stands.
    let (models, max_models) = (load.models(unit, catalog), load.max_models(unit, catalog));
    let gun = load.fitted(unit).filter_map(|o| o.main.as_ref()).last().unwrap_or(&bp.weapon);
    let loaded = load.switched_on(unit).filter(|buff| buff.option.gun(load.vet).is_some()).filter_map(|buff| buff.gun.as_ref()).last();
    let gun = loaded.unwrap_or(gun);
    let in_cover = load.cover != Cover::Open;
    let standing = Standing { vet: load.vet, members: models as u8, in_cover, halted: !load.moving };
    let list = passives_of(sbps_stem(&bp.retail_squad), &gun.weapon_stem, |stem| load.fitted(unit).any(|o| o.stem == stem));
    let mut passives = passive_lines(unit, &list, &standing, max_models - models);
    let mut now = sum_of(&list, &standing);
    // What it only sees at a halt is told apart from what it sees on the move.
    for passive in list.iter().filter(|p| p.when == PassiveWhen::Halted && p.holds(&standing) == Some(true)) {
        now.sight_add -= passive.mods.sight_add;
        halted.sight_add += passive.mods.sight_add;
    }
    for option in load.fitted(unit) {
        for (mods, when, on) in [(&option.covered[0], IN_COVER, in_cover), (&option.covered[1], OUT_OF_COVER, !in_cover)] {
            let words: Vec<String> = gains_of(mods).into_iter().map(|(_, words)| words).collect();
            if words.is_empty() {
                continue;
            }
            passives.push(PassiveLine { name: format!("{} ({when})", option.name), words: words.join(", "), on, ability: "" });
            if on {
                now.combine(mods);
            }
        }
    }
    for buff in load.switched_on(unit) {
        now.combine(&buff.option.mods(load.vet));
        let from = [buff.giver(), buff.lasts()].into_iter().flatten().collect::<Vec<_>>().join(", ");
        let name = if from.is_empty() { buff.option.name.clone() } else { format!("{} ({from})", buff.option.name) };
        passives.push(PassiveLine { name, words: buff.words(load.vet), on: true, ability: "" });
    }
    let shelter = if takes_cover(bp) { catalog.targets.shelter(load.cover) } else { (1.0, 1.0) };

    for option in load.fitted(unit) {
        let m = &option.mods;
        hp = hp * m.max_hp_mult + m.bonus_hp;
        armor = (m.armor(armor.0), m.armor(armor.1));
        speed = speed * m.speed_mult + option.speed_add;
        sight = m.sight_radius(sight);
        size *= m.received_accuracy_mult;
        for (sum, part) in cost.iter_mut().zip(option.cost) {
            *sum += part;
        }
        fits.combine(m);
        if !load.moving {
            halted.combine(&option.halted);
        }
        let counted = [(&option.halted, AT_A_HALT), (&option.covered[0], IN_COVER), (&option.covered[1], OUT_OF_COVER)];
        let shown: Vec<String> =
            counted.into_iter().flat_map(|(mods, when)| gains_of(mods).into_iter().map(move |(_, words)| format!("{words} ({when})"))).collect();
        notes.extend(option.sometimes.iter().filter(|line| !shown.contains(line)).map(|line| format!("{}: {line}. Not counted here.", option.name)));
    }
    let (lost, _) = load.lost(unit);
    let mut vet = VetRankModifiers::default();
    for rank in bp.vet_ranks.iter().filter(|m| (1..=load.vet).contains(&m.rank)) {
        vet.combine(&without(rank, lost));
    }
    hp = hp * vet.max_hp_mult + vet.bonus_hp;
    armor = (vet.armor(armor.0), vet.armor(armor.1));
    size *= vet.received_accuracy_mult;
    speed *= vet.speed_mult;
    sight = vet.sight_radius(sight);
    hp = hp * now.max_hp_mult + now.bonus_hp;
    armor = (now.armor(armor.0), now.armor(armor.1));
    speed = speed * now.speed_mult + now.live.speed_add;
    sight = now.sight_radius(sight);
    if load.moving {
        size *= vet.moving_received_accuracy_mult * now.moving_received_accuracy_mult;
    }

    let mut squad_hp = hp * models as f32;
    if load.merged > 0 && models > 1 {
        let (merged, all) = (f32::from(load.merged), models as f32);
        let share = merged / all;
        // A merged Conscript keeps his own health, armor and target size, and is shot at under
        // the squad's veterancy.
        squad_hp = hp * (all - merged) + catalog.conscript_hp * merged;
        hp = squad_hp / all;
        size = size * (1.0 - share) + CONSCRIPT_TARGET_SIZE * vet.received_accuracy_mult * share;
        let blend = |own: f32| own * (1.0 - share) + CONSCRIPT_ARMOR * share;
        armor = (blend(armor.0), blend(armor.1));
        notes.push(format!("{} of {models} soldiers are merged Conscripts, who fire this squad's own weapons.", load.merged));
    }
    if let Some(crew) = crew {
        notes.push(format!("Manned by {}: their health, armor and target size, the weapon's own fire.", crew.unit.display_name));
    }

    // Of a merged Conscript too: it is the squad that stands there.
    size *= now.received_accuracy_mult * shelter.0;

    // A gun taken from another army is served by its new army's own gunners from then on.
    let taken = crew.filter(|crew| crew.army != unit.army).and_then(|crew| catalog.crews.get(&(crew.army, bp.role)));
    let price_mult = vet.squad_cost_mp_mult * fits.squad_cost_mp_mult;
    let reinforce = unit.reinforce.map(|own| taken.copied().unwrap_or(own).drilled(price_mult));

    let drill = {
        let mut all = vet.clone();
        all.combine(&fits);
        all.combine(&now);
        all
    };
    let main = drilled(gun, &drill, Mount::Main, load.moving);
    let mut arms: Vec<(u32, WeaponStats)> = Vec::new();
    for (at, count) in load.pickups.iter().enumerate().filter(|(_, n)| **n > 0) {
        arms.extend(catalog.pickups[at].iter().map(|(w, _)| (u32::from(*count), w.clone())));
    }
    arms.extend(load.fitted(unit).flat_map(|o| o.arms.iter().cloned()));
    let gone = |stem: &str| load.fitted(unit).any(|o| o.removes.iter().any(|r| r == stem));
    arms.extend(bp.spawn_weapons.iter().filter(|w| !gone(&w.weapon.weapon_stem)).map(|w| (w.carriers, w.weapon.clone())));
    let mut hands = models;
    if is_foot(bp) {
        // Those who carry a special weapon are the last to go without it.
        for (count, _) in &mut arms {
            *count = (*count).min(hands);
            hands -= *count;
        }
        if load.fitted(unit).any(|o| o.sweeper) {
            hands = hands.saturating_sub(1);
        }
    } else {
        hands = 1;
    }
    let mut hull: Vec<(u32, WeaponStats)> = Vec::new();
    if bp.role.is_vehicle() {
        std::mem::swap(&mut hull, &mut arms);
    }
    if !load.fitted(unit).any(|o| o.strips) && !drill.live.secondaries_disarmed {
        // One that has to be bought is not part of the unit as it arrives.
        hull.extend(bp.secondary_weapons.iter().filter(|w| w.required_upgrade.is_none()).map(|w| (1, w.weapon.clone())));
    }
    let mut fire = vec![(hands, main.clone())];
    let mounts = [(arms, Mount::Slot), (hull, Mount::Hull)];
    fire.extend(mounts.into_iter().flat_map(|(arms, mount)| arms.into_iter().map(move |arm| (arm, mount))).map(|((count, w), mount)| {
        (count, drilled(&w, &drill, mount, load.moving))
    }));
    // A crew that carries its gun along does not fire it.
    let packed = load.moving && bp.role.is_team_weapon();
    fire.retain(|(count, w)| *count > 0 && w.damage > 0.0 && !packed);
    Fielded {
        models,
        max_models,
        hp_per_model: hp,
        squad_hp,
        armor,
        size,
        damage_taken: vet.received_damage_mult * fits.received_damage_mult * now.received_damage_mult * shelter.1,
        speed,
        immobile: stays_put(bp),
        moving: load.moving,
        sight,
        sight_halted: Some(halted.sight_radius(sight)).filter(|far| (far - sight).abs() > 0.05),
        cost,
        reinforce: reinforce.filter(|_| max_models > 1),
        popcap: bp.popcap,
        main,
        arms: fire,
        notes,
        passives,
    }
}
