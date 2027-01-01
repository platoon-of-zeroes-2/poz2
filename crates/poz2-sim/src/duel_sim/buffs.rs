//! The combat buffs one unit can fight under, for the Encyclopedia and the duel.
//!
//! Nothing here is a list of its own. A unit's buffs follow from the tables the simulation
//! runs them by: its command card ([`crate::squad_kits`]) joined with what each ability does
//! ([`EFFECTS`](crate::abilities::ability_effects::EFFECTS)), the officers of its army, the
//! orders of its commanders ([`ARMY_EFFECTS`]) and the standing auras ([`COMMAND_AURAS`]). A
//! mod that gives a squad another ability gives it that buff here as well.

use crate::abilities::ability_effects::{Disarm, Mod, Part, Reach, ability_parts, part_key};
use crate::abilities::ability_orders::HEROIC_CHARGE;
use crate::abilities::upgrade_effects::modifiers_of;
use crate::command_auras::COMMAND_AURAS;
use crate::commanders::commander_cards::{ARMY_EFFECTS, ARMY_PREFIX, ArmyPart, FORWARD_STATION, When, standing_parts};
use crate::doctrine::DoctrineAbility;
use crate::garrison::firing_positions::{FIRING_POSITIONS_COOLDOWN_MULT, FIRING_POSITIONS_RANGE_ADD_M, is_firing_positions_key};
use crate::squad_kits::{AbilityTargetMode, RetailAbilitySpec, RetailSquadKit};
use crate::stats::{ArmyStatsDb, UnitBlueprintStats, VetRankModifiers};
use crate::{Faction, SquadRole};

/// Who gives a buff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuffSource {
    /// The unit itself, from its own command card.
    Own,
    /// Another squad of its army, by name.
    Squad(String),
    /// An order of a commander, or what a commander ability leaves on the field.
    Order,
    /// A unit of its army that only has to stand near.
    Aura,
}

/// Modifiers that start together.
#[derive(Debug, Clone, PartialEq)]
pub struct BuffPart {
    /// The key it runs under on a squad; empty for a gun that simply stays mounted.
    pub(crate) key: String,
    /// Veterancy of the unit that it needs.
    pub vet: u8,
    pub mods: VetRankModifiers,
    /// The gun it mounts instead of the unit's own.
    pub gun: Option<&'static str>,
    /// It holds only until the squad fights.
    pub calm: bool,
}

/// Something that can be switched on for a unit before it fights.
#[derive(Debug, Clone, PartialEq)]
pub struct BuffOption {
    /// The ability's file stem, or `army:<order or aura>`.
    pub key: String,
    pub name: String,
    pub icon: String,
    pub source: BuffSource,
    /// Seconds it lasts; 0 until it is switched off.
    pub secs: f32,
    /// Veterancy the ability opens at.
    pub vet: u8,
    /// What the ability asks of the squad and its player (`squad:<upgrade>`, `player:...`).
    pub gates: Vec<String>,
    pub forbidden: Vec<String>,
    /// The unit stays where it is for as long as it lasts.
    pub still: bool,
    pub parts: Vec<BuffPart>,
    /// What it does to the enemy it is aimed at.
    pub foe: Vec<BuffPart>,
    /// It can be aimed at vehicles only.
    pub foe_vehicles: bool,
}

impl BuffOption {
    /// What it gives a unit of veterancy `vet` that is fighting.
    pub fn mods(&self, vet: u8) -> VetRankModifiers {
        let mut all = VetRankModifiers::default();
        for part in self.parts.iter().filter(|p| vet >= p.vet && !p.calm) {
            all.combine(&part.mods);
        }
        all
    }

    /// Whether the two are one order at two ranks of the officer who gives it: the files of the
    /// better one carry the rank behind the name. Only one of them is in force.
    pub fn same_order(&self, other: &Self) -> bool {
        let of = |a: &str, b: &str| a.strip_prefix(b).is_some_and(|rank| rank.starts_with("_vet")); // data-driven-ok: two full stems beside each other
        self.source == other.source && (of(&self.key, &other.key) || of(&other.key, &self.key))
    }

    /// The gun the unit fires under it.
    pub fn gun(&self, vet: u8) -> Option<&'static str> {
        self.parts.iter().filter(|p| vet >= p.vet).find_map(|p| p.gun)
    }
}

/// Whether the modifier changes how a fight goes. Sight, capturing and prices do not.
fn fights((name, add, value): &Mod) -> bool {
    use crate::abilities::ability_effects as e;
    let none = if *add { 0.0 } else { 1.0 };
    let counts = [
        e::ACC, e::RECV_ACC, e::RECV_DMG, e::RECV_SUPP, e::COOLDOWN, e::RELOAD, e::DAMAGE, e::PEN, e::RANGE, e::SUPP,
        e::COAX_SUPP, e::BURST, e::ARMOR, e::HEALTH,
    ];
    // Being slower is a price, never the point of an ability.
    let faster = [e::POSTURE, e::SPEED].contains(name) && *value > none;
    faster || (counts.contains(name) && *value != none)
}

fn buff_part(key: String, part: &Part) -> BuffPart {
    BuffPart { key, vet: part.vet, mods: modifiers_of(part), gun: part.gun.map(|(gun, _)| gun), calm: false }
}

/// Whether part `part` of ability `spec` is aimed at the enemy, by the rule of
/// [`crate::SimWorld::m72_run_ability`].
fn hostile(spec: &RetailAbilitySpec, part: &Part) -> bool {
    use crate::abilities::ability_effects::ACC;
    part.reach == Reach::Target
        && (spec.target_mode.aims_at_enemy() || part.mods.iter().any(|(name, add, v)| *name == ACC && !add && *v < 1.0))
}

/// Ability `spec` on a unit its friendly parts reach, as `reached` says.
fn of_ability(spec: &RetailAbilitySpec, source: BuffSource, reached: impl Fn(&Part) -> bool) -> Option<BuffOption> {
    let parts = ability_parts(&spec.stem)?;
    if parts.iter().any(|p| p.disarm == Disarm::All) {
        return None;
    }
    // A shell change leaves the new gun mounted; the seconds are the crew's work.
    let loads = |p: &Part| p.gun.is_some_and(|(_, after)| after.is_empty());
    let on = |p: &Part, i: usize| match p.gun {
        Some((gun, _)) if loads(p) => {
            BuffPart { key: String::new(), vet: p.vet, mods: VetRankModifiers::default(), gun: Some(gun), calm: false }
        }
        _ => buff_part(part_key(&spec.stem, i), p),
    };
    let each = || parts.iter().enumerate();
    // What only holds the crew while it gets ready is over when the fight starts.
    let ready = |p: &Part| p.mods.is_empty() && p.gun.is_none() && p.secs > 0.0;
    let own: Vec<(usize, &Part)> = each().filter(|(_, p)| !hostile(spec, p) && reached(p) && !ready(p)).collect();
    let foe: Vec<(usize, &Part)> = each().filter(|(_, p)| source == BuffSource::Own && hostile(spec, p)).collect();
    let counts = |list: &[(usize, &Part)]| list.iter().any(|(_, p)| p.gun.is_some() || p.mods.iter().any(fights));
    if !counts(&own) && !counts(&foe) {
        return None;
    }
    let secs = own.iter().chain(&foe).filter(|(_, p)| !loads(p)).map(|(_, p)| p.secs);
    let secs = if secs.clone().any(|s| s <= 0.0) { 0.0 } else { secs.fold(0.0, f32::max) };
    Some(BuffOption {
        key: spec.stem.clone(),
        name: spec.display_name.trim().into(),
        icon: spec.icon_name.clone(),
        source,
        secs,
        vet: spec.vet_required,
        gates: spec.gates.clone(),
        forbidden: spec.forbidden.clone(),
        still: own.iter().any(|(_, p)| p.hold || p.pinned),
        parts: own.into_iter().map(|(i, p)| on(p, i)).collect(),
        foe: foe.into_iter().map(|(i, p)| on(p, i)).collect(),
        foe_vehicles: spec.target_mode == AbilityTargetMode::EnemyVehicle,
    })
}

/// The Guards' Firing Positions: the one stance the simulation keeps outside [`EFFECTS`]. Its
/// pace is that of the shots and of the reload alike.
fn firing_positions(spec: &RetailAbilitySpec) -> BuffOption {
    let mods = VetRankModifiers {
        cooldown_mult: FIRING_POSITIONS_COOLDOWN_MULT,
        reload_mult: FIRING_POSITIONS_COOLDOWN_MULT,
        range_add: FIRING_POSITIONS_RANGE_ADD_M,
        ..VetRankModifiers::default()
    };
    BuffOption {
        key: spec.stem.clone(),
        name: spec.display_name.trim().into(),
        icon: spec.icon_name.clone(),
        source: BuffSource::Own,
        secs: 0.0,
        vet: spec.vet_required,
        gates: spec.gates.clone(),
        forbidden: spec.forbidden.clone(),
        still: true,
        parts: vec![BuffPart { key: spec.stem.clone(), vet: 0, mods, gun: None, calm: false }],
        foe: Vec::new(),
        foe_vehicles: false,
    }
}

fn kit_of<'a>(stats: &'a ArmyStatsDb, squad: &UnitBlueprintStats) -> Option<&'a RetailSquadKit> {
    stats.squad_kits.get(&squad.retail_squad)
}

/// Whether the ability is a button with a name: a passive is switched on by nobody.
fn offered(spec: &RetailAbilitySpec) -> bool {
    !spec.is_passive && !spec.display_name.trim().is_empty()
}

/// The buffs on the unit's own command card, in its order.
pub fn own_buffs(stats: &ArmyStatsDb, squad: &UnitBlueprintStats) -> Vec<BuffOption> {
    let vehicle = squad.role.is_vehicle();
    let reached = |p: &Part| match p.reach {
        Reach::Own => true,
        // An officer's order is for another squad.
        Reach::Target => false,
        Reach::Infantry(_) => !vehicle,
        Reach::Vehicles(_) => vehicle,
    };
    let mut out: Vec<BuffOption> = Vec::new();
    for spec in kit_of(stats, squad).into_iter().flat_map(|k| &k.abilities).filter(|a| offered(a)) {
        let buff = if !vehicle && ability_parts(&spec.stem).is_none() && is_firing_positions_key(&spec.stem) {
            Some(firing_positions(spec))
        } else {
            of_ability(spec, BuffSource::Own, reached)
        };
        let Some(buff) = buff else { continue };
        // Loading the shells it already fires changes nothing.
        let stock = buff.parts.iter().any(|p| p.key.is_empty() && p.gun == Some(squad.weapon.weapon_stem.as_str()));
        if !stock && out.iter().all(|b| b.key != buff.key) {
            out.push(buff);
        }
    }
    out
}

/// Whether an officer may order `squad` about: everyone on foot, and for the Air and Sea
/// officer's charge no team weapon (`try_heroic_charge` picks nobody else).
fn takes_orders(squad: &UnitBlueprintStats, stem: &str) -> bool {
    !squad.role.is_vehicle() && !(stem == HEROIC_CHARGE && squad.role.is_team_weapon())
}

/// The doctrine row whose effect runs under `name`.
fn row_of(name: &str) -> Option<&'static DoctrineAbility> {
    let row = match name {
        // The crate and the post run under the name of what they leave behind.
        "medical_supplies" => "air_drop_medical_supplies",
        FORWARD_STATION => "forward_repair_station",
        _ => name,
    };
    DoctrineAbility::by_key(row)
}

fn army_parts(name: &str, parts: &[ArmyPart], squad: &UnitBlueprintStats) -> Vec<BuffPart> {
    let reaches = |(_, p): &(usize, &ArmyPart)| p.who.reaches(squad.role, &squad.retail_squad);
    parts
        .iter()
        .enumerate()
        .filter(reaches)
        .map(|(i, p)| BuffPart {
            calm: matches!(p.when, When::Calm(_) | When::Quiet(_) | When::OwnGroundCalm(_)),
            ..buff_part(format!("{ARMY_PREFIX}{name}#{i}"), &p.part)
        })
        .collect()
}

/// The order or standing effect `name` on `squad`, when its army has it.
fn of_army(stats: &ArmyStatsDb, army: Faction, name: &str, secs: f32, parts: &[ArmyPart], squad: &UnitBlueprintStats) -> Option<BuffOption> {
    let row = row_of(name).filter(|row| row.race() == Some(army))?;
    let reached = |p: &&ArmyPart| p.who.reaches(squad.role, &squad.retail_squad);
    let calm = |p: &ArmyPart| matches!(p.when, When::Calm(_) | When::Quiet(_) | When::OwnGroundCalm(_));
    parts.iter().filter(reached).any(|p| !calm(p) && p.part.mods.iter().any(fights)).then(|| {
        let told = stats.doctrine_ability(row.rgd_path);
        let named = told.map(|t| t.display_name.trim()).filter(|n| !n.is_empty());
        let art = told.map(|t| t.icon_name.as_str()).filter(|i| !i.is_empty());
        BuffOption {
            key: format!("{ARMY_PREFIX}{name}"),
            name: named.unwrap_or(row.name).into(),
            icon: art.unwrap_or(row.icon).into(),
            source: BuffSource::Order,
            secs,
            vet: 0,
            gates: Vec::new(),
            forbidden: Vec::new(),
            still: parts.iter().filter(reached).any(|p| p.part.pinned || p.part.hold),
            parts: army_parts(name, parts, squad),
            foe: Vec::new(),
            foe_vehicles: false,
        }
    })
}

/// The buffs others can give `squad`, a unit of `army`: its officers first, then the orders
/// and the auras.
///
/// An order that asks for own ground, or for a vehicle near by, is taken to have it; an aura
/// is that of a unit at the lowest rank that has it at all.
pub fn outside_buffs(stats: &ArmyStatsDb, army: Faction, squad: &UnitBlueprintStats) -> Vec<BuffOption> {
    let mut out: Vec<BuffOption> = Vec::new();
    let own = kit_of(stats, squad);
    let mut kits: Vec<(&String, &RetailSquadKit)> = stats.squad_kits.iter().collect();
    kits.retain(|(stem, kit)| Faction::from_code(&kit.faction) == Some(army) && **stem != squad.retail_squad);
    // The table has no order of its own.
    kits.sort_by_key(|(stem, _)| stem.as_str());
    for (stem, kit) in kits {
        // A squad nobody can field gives no orders.
        let Some(giver) = stats.squad_blueprint(stem).map(|g| g.display_name.trim().to_string()).filter(|n| !n.is_empty()) else {
            continue;
        };
        for spec in kit.abilities.iter().filter(|a| offered(a)) {
            let reached = |p: &Part| match p.reach {
                Reach::Own => false,
                Reach::Target => takes_orders(squad, &spec.stem),
                Reach::Infantry(_) => !squad.role.is_vehicle(),
                Reach::Vehicles(_) => squad.role.is_vehicle(),
            };
            let on_card = own.is_some_and(|k| k.ability(&spec.stem).is_some());
            let Some(buff) = of_ability(spec, BuffSource::Squad(giver.clone()), reached).filter(|_| !on_card) else { continue };
            // Two officers with one order, or one order at two ranks: the first stands for both.
            if out.iter().all(|b| b.key != buff.key && (b.name != buff.name || b.parts != buff.parts)) {
                out.push(buff);
            }
        }
    }
    for order in ARMY_EFFECTS {
        out.extend(of_army(stats, army, order.key, order.secs, order.parts, squad));
    }
    for (name, parts) in standing_parts() {
        out.extend(of_army(stats, army, name, 0.0, parts, squad));
    }
    for aura in COMMAND_AURAS {
        // Nobody stands in the circle of his own aura.
        let giver = aura.carriers.iter().find(|c| stats.squad_kits.get(**c).and_then(|k| Faction::from_code(&k.faction)) == Some(army));
        let Some(giver) = giver.filter(|c| **c != squad.retail_squad) else { continue };
        let rank = aura.parts.iter().map(|p| p.vet).min().unwrap_or_default();
        let given = aura.parts.iter().enumerate().filter(|(i, p)| p.vet == rank && (aura.stacks == 1 || *i == 0));
        let reached: Vec<_> = given.filter(|(_, p)| p.reaches.reaches(squad.role, &squad.retail_squad)).collect();
        if !reached.iter().any(|(_, p)| p.part.mods.iter().any(fights)) {
            continue;
        }
        let card = stats.squad_kits.get(*giver);
        let icon = card.and_then(|k| k.abilities.iter().find(|a| a.is_passive && !a.icon_name.is_empty()));
        out.push(BuffOption {
            key: format!("{ARMY_PREFIX}{}", aura.aura),
            name: aura.name.into(),
            icon: icon.map(|a| a.icon_name.clone()).unwrap_or_default(),
            source: BuffSource::Aura,
            secs: 0.0,
            vet: 0,
            gates: Vec::new(),
            forbidden: Vec::new(),
            still: false,
            parts: reached.into_iter().map(|(i, p)| buff_part(format!("{ARMY_PREFIX}{}#{i}", aura.aura), &p.part)).collect(),
            foe: Vec::new(),
            foe_vehicles: false,
        });
    }
    out
}

/// Whether the role can be told to come closer: a gun that has to be set up cannot.
pub(super) fn advances(role: SquadRole) -> bool {
    !role.is_team_weapon()
}
