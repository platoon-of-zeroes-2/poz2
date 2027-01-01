//! What an encyclopedia says about a unit, worked out from its blueprint alone: no map, no match,
//! no pictures and no window.
//!
//! The Encyclopedia of the game (`poz2-render`) and the one of the website (`poz2-web`) share the
//! rules in here: which units an army has ([`army_units`]), what sort each is ([`UnitClass`]), what
//! the weapons are measured against ([`Targets`]), what veterancy and passives make of a gun
//! ([`drilled`]) and what a squad's guns do at a distance ([`arms_dps`]), all of it by
//! [`crate::combat::weapon_cycle`]. [`sheet`] puts them together for a unit as it is fielded, at a
//! rank, behind cover and with soldiers missing; the game's own calculator adds upgrades, pickups
//! and crews to that. `the_website_and_the_game_say_the_same` in `poz2-render` holds the two
//! together, and `a_sheet_is_the_squad_that_fights` below holds this one to
//! [`crate::duel_sim::muster`].
//!
//! Nothing here changes a match or [`ArmyStatsDb`].

use crate::base::british_company_tanks::BRITISH_SPEC_ROSTER;
use crate::combat::weapon_cycle::{fielded_band_distance, fielded_dps_against, fielded_dps_on_foot, fielded_dps_on_the_move};
use crate::construction::engineer_constructions::howitzer_emplacement_squad;
use crate::doctrine::sbps_stem;
use crate::duel_sim::DuelCover;
use crate::protocol::RetailUnitIdentity;
use crate::squads::conditional_passives::{PassiveWhen, Standing, passives_of, sum_of};
use crate::stats::{ArmyStatsDb, ReinforceTerms, UnitBlueprintStats, VetRankModifiers, WeaponStats};
use crate::{ConstructionRuntime, Faction, SquadRole, UnitVariant, construction_runtime, retail_roster, variant_blueprint};

/// Every unit `army` can field, by name: what its buildings train and what its commanders
/// call in.
pub fn army_units(stats: &ArmyStatsDb, army: Faction) -> Vec<UnitBlueprintStats> {
    let core = [
        SquadRole::Pioneer,
        SquadRole::LineInfantry,
        SquadRole::MachineGun,
        SquadRole::AtGun,
        SquadRole::LightTank,
    ];
    let mut units: Vec<UnitBlueprintStats> = core.map(|role| stats.get_for_faction(army, role).clone()).into();
    let mut extended: Vec<_> = stats.extended_roster.iter().filter(|((f, _), _)| *f == army).collect();
    extended.sort_by_key(|((_, role), _)| *role as u8);
    units.extend(extended.into_iter().map(|(_, unit)| unit.clone()));
    units.extend(retail_roster(army).map(|unit| stats.roster_blueprint(unit)));
    if army == Faction::British {
        units.extend(BRITISH_SPEC_ROSTER.iter().map(|unit| stats.roster_blueprint(unit)));
    }
    if UnitVariant::T70.faction() == army {
        units.push(variant_blueprint(stats, UnitVariant::T70));
    }
    // `attrib/sbps/races/<army>/...`
    let race = |path: &str| path.split('/').nth(3).and_then(Faction::from_code);
    let mut called: Vec<_> = stats.doctrine_units.iter().filter(|(path, _)| race(path) == Some(army)).collect();
    called.sort_by_key(|(path, _)| path.as_str());
    units.extend(called.into_iter().map(|(_, unit)| unit.clone()));

    let mut seen = std::collections::HashSet::new();
    units.retain(|u| {
        u.models > 0
            && u.hp_per_model > 0.0
            && !u.display_name.trim().is_empty()
            // Two blueprints of one name differ in ways only their files know.
            && seen.insert(u.display_name.trim().to_lowercase())
    });
    units.sort_by_key(|u| u.display_name.to_lowercase());
    units
}

/// How thick a vehicle's front is. The limits only sort units into groups; what a group's
/// armor is comes from the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmorClass {
    Light,
    Medium,
    Heavy,
}

impl ArmorClass {
    pub const ALL: [Self; 3] = [Self::Light, Self::Medium, Self::Heavy];
    const MEDIUM_FROM: f32 = 100.0;
    const HEAVY_FROM: f32 = 250.0;

    pub fn of(unit: &UnitBlueprintStats) -> Option<Self> {
        unit.role.is_vehicle().then_some(match unit.armor_front {
            a if a < Self::MEDIUM_FROM => Self::Light,
            a if a < Self::HEAVY_FROM => Self::Medium,
            _ => Self::Heavy,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light vehicles",
            Self::Medium => "Medium tanks",
            Self::Heavy => "Heavy tanks",
        }
    }
}

/// The sorts of unit a reader looks for. A mortar team is of two of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitClass {
    Infantry,
    TeamWeapons,
    LightArmor,
    Tanks,
    Artillery,
}

impl UnitClass {
    pub const ALL: [Self; 5] = [Self::Infantry, Self::TeamWeapons, Self::LightArmor, Self::Tanks, Self::Artillery];

    pub fn holds(self, unit: &UnitBlueprintStats) -> bool {
        let shells = unit.role == SquadRole::RocketArtillery || unit.weapon.is_mortar;
        match self {
            Self::Infantry => is_foot(unit),
            Self::TeamWeapons => unit.role.is_team_weapon(),
            Self::LightArmor => !shells && ArmorClass::of(unit) == Some(ArmorClass::Light),
            Self::Tanks => !shells && matches!(ArmorClass::of(unit), Some(ArmorClass::Medium | ArmorClass::Heavy)),
            Self::Artillery => shells,
        }
    }
}

/// Soldiers with nothing but what they carry.
pub fn is_foot(unit: &UnitBlueprintStats) -> bool {
    !unit.role.is_vehicle() && !unit.role.is_team_weapon()
}

/// Whether the unit is an emplacement: its gun is on an engineer's menu, and the simulation
/// keeps what is built from there on its site.
pub fn stays_put(unit: &UnitBlueprintStats) -> bool {
    RetailUnitIdentity::by_sbps(sbps_stem(&unit.retail_squad)).is_some_and(|gun| {
        howitzer_emplacement_squad(gun.ebps).is_some()
            || matches!(construction_runtime(gun.ebps), ConstructionRuntime::Field(kind) if kind.is_weapon_emplacement())
    })
}

/// Soldiers who can get behind something: a hull and an emplacement stand as they are.
pub fn takes_cover(unit: &UnitBlueprintStats) -> bool {
    !unit.role.is_vehicle() && !stays_put(unit)
}

/// One soldier for a depleted `unit` of `army`: the simulation's own terms
/// ([`ArmyStatsDb::reinforce_terms`]). `None` for a vehicle and for one that has nobody to lose
/// and live on.
pub fn reinforce_terms(stats: &ArmyStatsDb, army: Faction, unit: &UnitBlueprintStats) -> Option<ReinforceTerms> {
    (!unit.role.is_vehicle() && unit.models > 1).then(|| stats.reinforce_terms(army, &unit.retail_squad, unit.role))
}

pub fn median(mut values: Vec<f32>) -> Option<f32> {
    values.retain(|v| v.is_finite());
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied()
}

/// What the weapons are measured against: the medians of the loaded data.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Targets {
    /// `(class, front armor)`.
    pub armor: Vec<(ArmorClass, f32)>,
    /// `(size, front armor)` of a medium tank.
    pub tank: Option<(f32, f32)>,
    /// What light cover, heavy cover and a building leave of the hits and of their damage: the
    /// `cover_table` of the weapons that squads on foot carry.
    cover: Option<[(f32, f32); 3]>,
}

impl Targets {
    pub fn of(stats: &ArmyStatsDb) -> Self {
        let units: Vec<_> = Faction::all().into_iter().flat_map(|army| army_units(stats, army)).collect();
        let of = |class: ArmorClass, value: fn(&UnitBlueprintStats) -> f32| {
            median(units.iter().filter(|u| ArmorClass::of(u) == Some(class)).map(value).collect())
        };
        let armor = ArmorClass::ALL.into_iter().filter_map(|c| Some((c, of(c, |u| u.armor_front)?))).collect();
        let tank = of(ArmorClass::Medium, |u| u.target_size).zip(of(ArmorClass::Medium, |u| u.armor_front));
        let rifles = || units.iter().filter(|u| is_foot(u)).map(|u| &u.weapon);
        let behind = |cover: DuelCover| {
            let mods = || rifles().map(|w| w.received_cover_mods(cover == DuelCover::Building, cover.level()));
            Some((median(mods().map(|m| m.0).collect())?, median(mods().map(|m| m.1).collect())?))
        };
        let all = [DuelCover::Light, DuelCover::Heavy, DuelCover::Building].map(behind);
        let cover = all.iter().all(Option::is_some).then(|| all.map(Option::unwrap_or_default));
        Self { armor, tank, cover }
    }

    /// The share of the hits, and of their damage, that reaches a man behind `cover`.
    pub fn shelter(&self, cover: DuelCover) -> (f32, f32) {
        match (cover, self.cover) {
            (DuelCover::Light, Some([light, ..])) => light,
            (DuelCover::Heavy, Some([_, heavy, _])) => heavy,
            (DuelCover::Building, Some([.., house])) => house,
            _ => (1.0, 1.0),
        }
    }
}

/// Infantry in the open: target size 1, armor 1.
pub const SOLDIER: (f32, f32) = (1.0, 1.0);

/// Every weapon of a squad that fires, and how many of it.
pub type Arms = [(u32, WeaponStats)];

/// What `arms` do together to `(size, armor)` at `dist` m, everything firing. [`SOLDIER`] is the
/// one target on foot: a weapon's own row against infantry counts there, as it does in a match.
pub fn arms_dps(arms: &Arms, moving: bool, target: (f32, f32), dist: f32) -> f32 {
    let one = |w: &WeaponStats| match (moving, target == SOLDIER) {
        (false, true) => fielded_dps_on_foot(w, dist, target.0, target.1),
        (false, false) => fielded_dps_against(w, dist, target.0, target.1),
        (true, true) => fielded_dps_on_the_move(w, dist, target.0 * w.infantry_acc_mult, target.1) * w.infantry_dmg_mult,
        (true, false) => fielded_dps_on_the_move(w, dist, target.0, target.1),
    };
    arms.iter().map(|(count, w)| *count as f32 * one(w)).sum()
}

/// How far the longest of `arms` that hurts anybody fires, in metres, or `main` if that is further.
pub fn reach_of(main: &WeaponStats, arms: &Arms) -> f32 {
    arms.iter().map(|(_, w)| w).filter(|w| w.damage > 0.0).map(|w| w.range_far).fold(main.range_far, f32::max)
}

/// Points of a [`dps_curve`].
pub const CURVE_STEPS: usize = 64;

/// How far out step `i` of a [`dps_curve`] to `reach` m is. The last one stands a hair inside the
/// range, where the weapon still fires.
pub fn curve_distance(reach: f32, i: usize) -> f32 {
    reach * 0.999 * i as f32 / (CURVE_STEPS - 1) as f32
}

/// [`arms_dps`] from the muzzle to `reach` m, in even steps.
pub fn dps_curve(arms: &Arms, moving: bool, target: (f32, f32), reach: f32) -> Vec<f32> {
    (0..CURVE_STEPS).map(|i| arms_dps(arms, moving, target, curve_distance(reach, i))).collect()
}

/// Whose hands a weapon is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mount {
    Main,
    /// A soldier's slot weapon.
    Slot,
    /// A vehicle's other guns.
    Hull,
}

/// `w` of a squad with the bonuses `m`, as the simulation gives them out: everything that reshapes
/// the gun itself is the main gun's, and a hull's other guns share the damage.
pub fn drilled(w: &WeaponStats, m: &VetRankModifiers, mount: Mount, moving: bool) -> WeaponStats {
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

/// How a unit of a [`sheet`] stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stance {
    pub vet: u8,
    pub cover: DuelCover,
    /// Soldiers missing. One always stands.
    pub fallen: u32,
}

/// A unit as it is fielded, in some [`Stance`], halted.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub models: u32,
    pub max_models: u32,
    pub hp_per_model: f32,
    pub squad_hp: f32,
    /// Front and rear.
    pub armor: (f32, f32),
    pub size: f32,
    /// What veterancy and cover leave of the damage of a hit.
    pub damage_taken: f32,
    pub speed: f32,
    /// An emplacement: it never leaves the place it was built on.
    pub immobile: bool,
    pub sight: f32,
    /// What it sees once it has come to a halt, where that is another figure.
    pub sight_halted: Option<f32>,
    pub reinforce: Option<ReinforceTerms>,
    pub main: WeaponStats,
    /// Every weapon that fires, and how many of it.
    pub arms: Vec<(u32, WeaponStats)>,
}

impl Sheet {
    pub fn reach(&self) -> f32 {
        reach_of(&self.main, &self.arms)
    }

    /// The near, mid and far distance of the main weapon.
    pub fn bands(&self) -> [f32; 3] {
        std::array::from_fn(|band| fielded_band_distance(&self.main, band))
    }

    pub fn dps(&self, target: (f32, f32), dist: f32) -> f32 {
        arms_dps(&self.arms, false, target, dist)
    }

    pub fn curve(&self, target: (f32, f32)) -> Vec<f32> {
        dps_curve(&self.arms, false, target, self.reach())
    }
}

/// `unit` of `army` in `stance`. `targets` are those of the same `stats`.
pub fn sheet(stats: &ArmyStatsDb, targets: &Targets, army: Faction, unit: &UnitBlueprintStats, stance: Stance) -> Sheet {
    let max_models = unit.models;
    let models = max_models.saturating_sub(stance.fallen).max(1);
    let in_cover = stance.cover != DuelCover::Open && takes_cover(unit);
    let standing = Standing { vet: stance.vet, members: models.min(u32::from(u8::MAX)) as u8, in_cover, halted: true };
    let passives = passives_of(sbps_stem(&unit.retail_squad), &unit.weapon.weapon_stem, |_| false);
    let mut now = sum_of(&passives, &standing);
    // What it only sees at a halt is told apart from what it sees on the move.
    let mut halted = 0.0;
    for passive in passives.iter().filter(|p| p.when == PassiveWhen::Halted && p.holds(&standing) == Some(true)) {
        now.sight_add -= passive.mods.sight_add;
        halted += passive.mods.sight_add;
    }
    let vet = unit.cumulative_vet(stance.vet);
    let shelter = if in_cover { targets.shelter(stance.cover) } else { (1.0, 1.0) };

    let hp_per_model = (unit.hp_per_model * vet.max_hp_mult + vet.bonus_hp) * now.max_hp_mult + now.bonus_hp;
    let plate = |armor: f32| now.armor(vet.armor(armor));
    let sight = now.sight_radius(vet.sight_radius(unit.vision_radius));
    let drill = {
        let mut all = vet.clone();
        all.combine(&now);
        all
    };
    let main = drilled(&unit.weapon, &drill, Mount::Main, false);

    let mut hands = if is_foot(unit) { models } else { 1 };
    let mut others: Vec<(u32, &WeaponStats, Mount)> = Vec::new();
    for gun in &unit.spawn_weapons {
        let mut count = gun.carriers;
        if is_foot(unit) {
            // Those who carry a special weapon are the last to go without it.
            count = count.min(hands);
            hands -= count;
        }
        others.push((count, &gun.weapon, if unit.role.is_vehicle() { Mount::Hull } else { Mount::Slot }));
    }
    if !drill.live.secondaries_disarmed {
        // One that has to be bought is not part of the unit as it arrives.
        others.extend(unit.secondary_weapons.iter().filter(|w| w.required_upgrade.is_none()).map(|w| (1, &w.weapon, Mount::Hull)));
    }
    let mut arms = vec![(hands, main.clone())];
    arms.extend(others.into_iter().map(|(count, w, mount)| (count, drilled(w, &drill, mount, false))));
    arms.retain(|(count, w)| *count > 0 && w.damage > 0.0);

    Sheet {
        models,
        max_models,
        hp_per_model,
        squad_hp: hp_per_model * models as f32,
        armor: (plate(unit.armor_front), plate(unit.armor_rear)),
        size: unit.target_size * vet.received_accuracy_mult * now.received_accuracy_mult * shelter.0,
        damage_taken: vet.received_damage_mult * now.received_damage_mult * shelter.1,
        speed: unit.speed * vet.speed_mult * now.speed_mult + now.live.speed_add,
        immobile: stays_put(unit),
        sight,
        sight_halted: Some(sight + halted).filter(|far| (far - sight).abs() > 0.05),
        reinforce: reinforce_terms(stats, army, unit).map(|terms| terms.drilled(vet.squad_cost_mp_mult)),
        main,
        arms,
    }
}

#[cfg(test)]
mod tests;
