//! The web encyclopedia: every unit of the five armies, what it can take and what its guns do,
//! at any rank, behind any cover and with any number of soldiers left.
//!
//! Every figure is worked out by `poz2-sim` ([`poz2_sim::field_manual`], which the game's own
//! Encyclopedia uses too, and [`poz2_sim::duel_sim`]) from an [`ArmyStatsDb`]. The website has
//! no game installed, so there are two places for it to come from ([`Codex`]):
//!
//! - a file that somebody with the game wrote ([`poz2_sim::stats_export`]), with retail's numbers
//!   and none of its texts;
//! - without one, [`ArmyStatsDb::defaults`], the tables POZ2 falls back on. **Those are
//!   estimates.** The pages say so, and name the units that have no figures of their own in
//!   there ([`Shared`]).
//!
//! Nothing of the original game is in here: no pictures, no texts and no files.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{LazyLock, Mutex, OnceLock};

use axum::body::Bytes;
use poz2_sim::combat::weapon_cycle::fielded_band_distance;
use poz2_sim::duel_sim::{DuelCover, DuelError, DuelRange, DuelReport, DuelSetup, DuelSide, Outcome, simulate_until};
use poz2_sim::field_manual::{
    ArmorClass, SOLDIER, Sheet, Stance, Targets, UnitClass, army_units, curve_distance, sheet, takes_cover,
};
use poz2_sim::stats::{ArmyStatsDb, UnitBlueprintStats, WeaponStats};
use poz2_sim::{Faction, SquadRole, stats_export, stats_hash};
use serde::Serialize;
use serde_json::{Value, json};

/// Covers the pages offer, in their order, and what the addresses call them.
pub const COVERS: [(&str, DuelCover); 3] =
    [("open", DuelCover::Open), ("light", DuelCover::Light), ("heavy", DuelCover::Heavy)];
/// The nearest and the furthest a duel is fought at (m).
pub const DUEL_RANGE: std::ops::RangeInclusive<u32> = 1..=80;
/// Fights of a duel. Nobody gets to ask for more.
pub const DUEL_FIGHTS: u32 = 20;
/// Duels whose reports are kept: the same question has the same answer.
const KEPT_DUELS: usize = 512;
/// Debug builds of the simulation need more stack than a thread of the web server has.
const STACK: usize = 16 * 1024 * 1024;

/// What the website calls an army: in addresses, and on the page. The names are those of the
/// ladder.
pub fn army_names(army: Faction) -> (&'static str, &'static str) {
    match army {
        Faction::Soviet => ("soviet", "Soviet"),
        Faction::Wehrmacht => ("ostheer", "Wehrmacht"),
        Faction::UsForces => ("usf", "USF"),
        Faction::Okw => ("okw", "OKW"),
        Faction::British => ("british", "British"),
    }
}

/// The armies in the order of the filters.
pub const ARMIES: [Faction; 5] =
    [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British];

/// The roles in the order of the filters: what the addresses and the page call them.
pub const ROLES: [(UnitClass, &str, &str); 5] = [
    (UnitClass::Infantry, "infantry", "Infantry"),
    (UnitClass::TeamWeapons, "team", "Team Weapons"),
    (UnitClass::LightArmor, "light", "Light Armor"),
    (UnitClass::Tanks, "tank", "Medium & Heavy"),
    (UnitClass::Artillery, "artillery", "Artillery"),
];

/// Names for the units that POZ2's tables call after the commander ability they come with.
const TITLES: [(&str, &str); 13] = [
    ("assault_grenadier_squad_mp", "Assault Grenadier Squad"),
    ("brit_medic_squad_mp", "Medic Squad"),
    ("churchill_avre_squad_mp", "Churchill AVRE"),
    ("churchill_crocodile_mp", "Churchill Crocodile"),
    ("dodge_wc51_squad_mp", "WC51 Truck"),
    ("glider_commandos_only_mp", "Commando Glider"),
    ("guards_airbourne_mp", "Airborne Guards"),
    ("m3_halftrack_squad__resupply_mp", "M3 Resupply Half-Track"),
    ("mechanized_250_halftrack_mp", "SdKfz 250 Half-Track"),
    ("opel_blitz_supply_squad", "Opel Blitz Supply Truck"),
    ("paratrooper_combat_group_squad_mp", "Paratrooper Combat Group"),
    ("sexton_spg_squad_mp", "Sexton Self-Propelled Gun"),
    ("valentine_observation_mp", "Valentine Command Tank"),
];

fn title(unit: &UnitBlueprintStats) -> String {
    let given = TITLES.iter().find(|(stem, _)| *stem == unit.retail_squad).map(|(_, title)| *title);
    given.unwrap_or(unit.display_name.trim()).to_string()
}

/// `name` as the last part of an address: `Conscript Squad` is `conscripts`.
fn slug(name: &str) -> String {
    let mut words: Vec<String> = vec![String::new()];
    for c in name.chars().flat_map(char::to_lowercase) {
        let plain = match c {
            'ä' => "a",
            'ö' => "o",
            'ü' => "u",
            'ß' => "ss",
            '\'' | '"' | '“' | '”' | '’' | '.' => "",
            c if c.is_ascii_alphanumeric() => {
                words.last_mut().expect("never empty").push(c);
                continue;
            }
            _ => {
                words.push(String::new());
                continue;
            }
        };
        words.last_mut().expect("never empty").push_str(plain);
    }
    words.retain(|w| !w.is_empty());
    const PEOPLE: [&str; 6] = ["conscript", "engineer", "grenadier", "medic", "pioneer", "sturmpioneer"];
    if let [.., who, squad] = words.as_mut_slice()
        && squad == "squad"
        && PEOPLE.contains(&who.as_str())
    {
        who.push('s');
        words.pop();
    }
    words.join("_")
}

/// What is left of an id once the words people leave out or add are gone.
fn loose(id: &str) -> String {
    let words = id.split('_').filter(|w| !matches!(*w, "" | "squad" | "team" | "mp" | "tank"));
    words.map(|w| w.strip_suffix('s').unwrap_or(w)).collect::<Vec<_>>().join("_")
}

/// What sort of unit it is, in a word or two.
fn role_name(unit: &UnitBlueprintStats) -> &'static str {
    match (unit.role, ArmorClass::of(unit)) {
        (SquadRole::Pioneer, _) => "Engineers",
        (SquadRole::LineInfantry, _) => "Infantry",
        (SquadRole::EliteInfantry, _) => "Elite infantry",
        (SquadRole::Sniper, _) if unit.models == 1 => "Sniper",
        (SquadRole::Sniper, _) => "Recon infantry",
        (SquadRole::MachineGun, _) => "Machine gun",
        (SquadRole::AtGun, _) => "Anti-tank gun",
        (SquadRole::Mortar, _) => "Indirect fire team",
        (SquadRole::RocketArtillery, _) => "Self-propelled artillery",
        (SquadRole::ScoutVehicle, _) => "Scout vehicle",
        (SquadRole::Halftrack, _) => "Transport vehicle",
        (SquadRole::AssaultGun, _) => "Assault gun",
        (SquadRole::TankDestroyer, _) => "Tank destroyer",
        (SquadRole::LightTank, Some(ArmorClass::Heavy)) => "Heavy tank",
        (SquadRole::LightTank, Some(ArmorClass::Medium)) => "Medium tank",
        (SquadRole::LightTank, _) => "Light tank",
    }
}

/// `v` with `digits` decimals, and 0 for what is no number.
fn round(v: f32, digits: i32) -> f64 {
    let by = 10f64.powi(digits);
    let v = (f64::from(v) * by).round() / by;
    if v.is_finite() { v + 0.0 } else { 0.0 }
}

/// A rate of damage, with as many digits as it is worth.
fn rate(v: f32) -> f64 {
    round(v, if v.abs() < 10.0 { 3 } else { 2 })
}

/// Units whose figures are the very same ones. Offline, whoever has none of their own borrows
/// those of their army's nearest relative.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Shared {
    /// Same health, armor, size and speed (vehicles only: most soldiers are alike).
    pub body: Vec<String>,
    /// Same main weapon, whatever it is called.
    pub gun: Vec<String>,
}

pub struct Unit {
    pub id: String,
    pub name: String,
    pub army: Faction,
    pub unit: UnitBlueprintStats,
    pub shared: Shared,
    /// Its JSON in every stance, once somebody asks.
    stances: OnceLock<Bytes>,
}

impl Unit {
    pub fn max_vet(&self) -> u8 {
        if self.army == Faction::Okw { 5 } else { 3 }
    }
}

/// One side of a duel somebody asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Corner {
    /// Index into [`Catalog::units`].
    pub unit: usize,
    pub vet: u8,
    /// Index into [`COVERS`].
    pub cover: usize,
    pub models: u32,
}

/// Two sides and how far apart they stand; `None` lets them close in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Duel {
    pub sides: [Corner; 2],
    pub range: Option<u32>,
}

/// Whose numbers they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The tables POZ2 falls back on without a game: estimates, with many units borrowing the
    /// figures of a relative.
    Estimates,
    /// A file exported from an installed game.
    Retail,
}

pub struct Catalog {
    source: Source,
    stats: ArmyStatsDb,
    targets: Targets,
    units: Vec<Unit>,
    index: Bytes,
    duels: Mutex<HashMap<Duel, Bytes>>,
}

/// The catalog of a website: made once, kept as long as the server runs. Without a file it is
/// the one of the offline tables, made when somebody first asks.
#[derive(Clone, Copy, Default)]
pub struct Codex(Option<&'static Catalog>);

impl std::fmt::Debug for Codex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Codex").field(&self.0.map(|c| c.source)).finish()
    }
}

impl Codex {
    /// The catalog of the stats file at `path`. It stays in memory for good.
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let (stats, origin) = stats_export::from_json(&file)?;
        if !stats_hash::is_official(&origin.hash) {
            eprintln!(
                "poz2-web: the encyclopedia's stats were exported by POZ2 {}, which read the game differently; export them again",
                origin.poz2
            );
        }
        let made = with_room(|| Catalog::new(stats, Source::Retail)).ok_or("the stats make no catalog")?;
        Ok(Self(Some(Box::leak(Box::new(made)))))
    }

    pub fn catalog(self) -> &'static Catalog {
        static ESTIMATES: LazyLock<Catalog> = LazyLock::new(|| {
            let made = with_room(|| Catalog::new(ArmyStatsDb::defaults(), Source::Estimates));
            made.expect("the offline tables make a catalog")
        });
        self.0.unwrap_or_else(|| &ESTIMATES)
    }
}

/// Run `f` on a thread with [`STACK`]. `None` if it did not come back.
fn with_room<T: Send>(f: impl FnOnce() -> T + Send) -> Option<T> {
    std::thread::scope(|s| std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, f).ok()?.join().ok())
}

impl Catalog {
    pub fn new(stats: ArmyStatsDb, source: Source) -> Self {
        let targets = Targets::of(&stats);
        let mut units: Vec<Unit> = Vec::new();
        for army in ARMIES {
            let prefix = army_names(army).0;
            let mut stems = std::collections::HashSet::new();
            for unit in army_units(&stats, army) {
                if !unit.retail_squad.is_empty() && !stems.insert(unit.retail_squad.clone()) {
                    continue;
                }
                let name = title(&unit);
                let plain = format!("{prefix}_{}", slug(&name));
                let taken = |id: &str| units.iter().any(|u| u.id == id);
                let id = (1..).map(|n| if n == 1 { plain.clone() } else { format!("{plain}_{n}") }).find(|id| !taken(id));
                units.push(Unit { id: id.unwrap_or(plain), name, army, unit, shared: Shared::default(), stances: OnceLock::new() });
            }
        }
        // By name within an army: the page and the address bar use the titles from above.
        units.sort_by_key(|u| (ARMIES.iter().position(|a| *a == u.army), u.name.to_lowercase()));
        // In retail's numbers two units alike are alike, and nobody borrows.
        if source == Source::Estimates {
            find_shared(&stats, &mut units);
        }
        let mut made = Self { source, stats, targets, units, index: Bytes::new(), duels: Mutex::default() };
        made.index = made.write_index();
        made
    }

    pub fn source(&self) -> Source {
        self.source
    }

    pub fn units(&self) -> &[Unit] {
        &self.units
    }

    /// The place of the unit that `id` means: its id, the stem of its blueprint, or something
    /// close enough to an id that no other unit is meant.
    pub fn find(&self, id: &str) -> Option<usize> {
        if id.is_empty() || id.len() > 80 {
            return None;
        }
        let id = id.to_ascii_lowercase().replace('-', "_");
        let is = |u: &Unit| u.id == id || u.unit.retail_squad == id;
        self.units.iter().position(is).or_else(|| {
            let wanted = loose(&id);
            let mut near = self.units.iter().enumerate().filter(|(_, u)| loose(&u.id) == wanted);
            near.next().filter(|_| near.next().is_none()).map(|(at, _)| at)
        })
    }

    pub fn sheet(&self, unit: &Unit, stance: Stance) -> Sheet {
        sheet(&self.stats, &self.targets, unit.army, &unit.unit, stance)
    }

    /// Every unit as it is fielded, as JSON.
    pub fn index(&self) -> Bytes {
        self.index.clone()
    }

    fn write_index(&self) -> Bytes {
        let units: Vec<Value> = self.units.iter().map(|u| self.entry(u)).collect();
        let armies = ARMIES.map(|a| json!({ "id": army_names(a).0, "name": army_names(a).1 }));
        let roles = ROLES.map(|(_, id, name)| json!({ "id": id, "name": name }));
        let target = |(size, armor): (f32, f32)| json!({ "size": round(size, 2), "armor": round(armor, 1) });
        let index = json!({
            "source": match self.source {
                Source::Estimates => "offline_estimates",
                Source::Retail => "retail",
            },
            "armies": armies,
            "roles": roles,
            "covers": COVERS.map(|(id, _)| id),
            "targets": { "infantry": target(SOLDIER), "armor": self.targets.tank.map(target) },
            "units": units,
        });
        index.to_string().into()
    }

    /// What the list, the search and the scales of the page need of a unit, and its curves.
    fn entry(&self, u: &Unit) -> Value {
        let (it, bp) = (self.sheet(u, Stance::default()), &u.unit);
        let roles: Vec<_> = ROLES.iter().filter(|(class, ..)| class.holds(bp)).map(|(_, id, _)| *id).collect();
        json!({
            "id": u.id,
            "name": u.name,
            "army": army_names(u.army).0,
            "roles": roles,
            "role": role_name(bp),
            "cost": { "mp": round(bp.cost_mp, 0), "mun": round(bp.cost_mun, 0), "fuel": round(bp.cost_fuel, 0),
                      "pop": bp.popcap, "secs": round(bp.build_time_secs, 0) },
            "max_vet": u.max_vet(),
            "has_ranks": !bp.vet_ranks.is_empty(),
            "takes_cover": takes_cover(bp),
            "vehicle": bp.role.is_vehicle(),
            "indirect": bp.weapon.is_mortar,
            "shared": u.shared,
            "base": self.standing(&it, &it),
            "fire": self.fire(&it),
        })
    }

    /// What a unit in some stance can take, next to the same unit fresh from its building.
    fn standing(&self, it: &Sheet, fresh: &Sheet) -> Value {
        // How much more has to be thrown at it: fewer hits land, and each does less.
        let spared = it.size * it.damage_taken / (fresh.size * fresh.damage_taken).max(1e-6);
        json!({
            "models": it.models,
            "max_models": it.max_models,
            "hp": round(it.hp_per_model, 1),
            "squad_hp": round(it.squad_hp, 0),
            "effective_hp": round(it.squad_hp / spared.max(1e-6), 0),
            "front": round(it.armor.0, 1),
            "rear": round(it.armor.1, 1),
            "size": round(it.size, 2),
            "speed": if it.immobile { 0.0 } else { round(it.speed, 1) },
            "sight": round(it.sight, 1),
            "reinforce": it.reinforce.map(|r| json!({ "mp": round(r.manpower, 0), "secs": round(r.secs, 1) })),
        })
    }

    /// The guns of `it` and their curves over [`curve_distance`].
    fn fire(&self, it: &Sheet) -> Value {
        let curve = |target| it.curve(target).into_iter().map(rate).collect::<Vec<_>>();
        let reach = it.reach();
        json!({
            "reach": round(reach, 1),
            "step": f64::from(curve_distance(reach, 1)),
            "infantry": curve(SOLDIER),
            "armor": self.targets.tank.map(curve),
            "guns": it.arms.iter().map(|(count, w)| gun(*count, w)).collect::<Vec<_>>(),
        })
    }

    /// The unit at `at` in every stance there is, as JSON: stance
    /// `(vet * covers + cover) * models + fallen` of `stances`, and its guns at `fire` of `fires`,
    /// which many stances share.
    pub fn stances(&self, at: usize) -> Bytes {
        let u = &self.units[at];
        u.stances.get_or_init(|| self.write_stances(u)).clone()
    }

    fn write_stances(&self, u: &Unit) -> Bytes {
        let fresh = self.sheet(u, Stance::default());
        let (mut fires, mut seen) = (Vec::new(), HashMap::new());
        let mut stances = Vec::new();
        for vet in 0..=u.max_vet() {
            for (_, cover) in COVERS {
                for fallen in 0..u.unit.models.max(1) {
                    let it = self.sheet(u, Stance { vet, cover, fallen });
                    let fire = *seen.entry(format!("{:?}{:?}", it.main, it.arms)).or_insert_with(|| {
                        fires.push(self.fire(&it));
                        fires.len() - 1
                    });
                    let mut stance = self.standing(&it, &fresh);
                    stance["fire"] = json!(fire);
                    stances.push(stance);
                }
            }
        }
        let all = json!({ "id": u.id, "vets": u.max_vet() + 1, "covers": COVERS.len(),
                          "models": u.unit.models.max(1), "stances": stances, "fires": fires });
        all.to_string().into()
    }

    /// The report of `duel`, if it has been fought before.
    pub fn fought(&self, duel: &Duel) -> Option<Bytes> {
        self.duels.lock().unwrap_or_else(|e| e.into_inner()).get(duel).cloned()
    }

    /// Fight `duel` out. `stop` ends it early, with [`DuelError::Cancelled`].
    pub fn fight(&self, duel: &Duel, stop: &AtomicBool) -> Result<Bytes, DuelError> {
        let side = |c: Corner| {
            let u = &self.units[c.unit];
            let fallen = u.unit.models.saturating_sub(c.models);
            DuelSide { vet: c.vet, cover: COVERS[c.cover].1, fallen, ..DuelSide::stock(u.army, u.unit.clone()) }
        };
        let range = duel.range.map_or(DuelRange::ClosingIn, |m| DuelRange::Fixed(m as f32));
        let setup = DuelSetup { seeds: DUEL_FIGHTS, ..DuelSetup::new(side(duel.sides[0]), side(duel.sides[1]), range) };
        let fought = with_room(|| simulate_until(&self.stats, &setup, stop));
        let report = self.report(duel, &fought.unwrap_or(Err(DuelError::Cancelled))?);
        let mut kept = self.duels.lock().unwrap_or_else(|e| e.into_inner());
        if kept.len() >= KEPT_DUELS {
            kept.clear();
        }
        kept.insert(*duel, report.clone());
        Ok(report)
    }

    fn report(&self, duel: &Duel, r: &DuelReport) -> Bytes {
        let side = |at: usize| {
            let (c, s) = (duel.sides[at], &r.sides[at]);
            json!({
                "id": self.units[c.unit].id,
                "name": self.units[c.unit].name,
                "wins": s.wins,
                "models": s.models,
                "models_left": round(s.models_left, 1),
                "health_left": round(s.health_left, 3),
                "damage": round(s.damage, 0),
                "shots": round(s.shots, 0),
                "hits": round(s.hits, 0),
                "suppressed": s.suppressed,
                "pinned": s.pinned,
                "barrage_only": s.barrage_only,
            })
        };
        let rounds: Vec<Value> = r
            .rounds
            .iter()
            .map(|round_| {
                let won = match round_.outcome {
                    Outcome::A => "a",
                    Outcome::B => "b",
                    Outcome::Draw => "draw",
                };
                json!({ "won": won, "secs": round(round_.secs, 1) })
            })
            .collect();
        let all = json!({ "range": duel.range, "fights": r.rounds.len(), "draws": r.draws, "secs": round(r.secs, 1),
                          "a": side(0), "b": side(1), "rounds": rounds });
        all.to_string().into()
    }
}

/// One of a squad's weapons, at its near, mid and far distance.
fn gun(count: u32, w: &WeaponStats) -> Value {
    let bands = [0, 1, 2].map(|band| round(fielded_band_distance(w, band), 1));
    let accuracy = [w.acc_near, w.acc_mid, w.acc_far].map(|v| round(v, 4));
    let penetration = [w.pen_near, w.pen_mid, w.pen_far].map(|v| round(v, 1));
    json!({
        "name": w.name,
        "count": count,
        "indirect": w.is_mortar,
        "range": round(w.range_far, 1),
        "bands": bands,
        "damage": round(w.damage, 1),
        "accuracy": accuracy,
        "penetration": penetration,
        "cooldown": round(w.cooldown_secs, 2),
        "reload": round(w.reload_secs, 2),
        "magazine": w.mag_size,
        "blast": round(w.aoe_radius, 1),
    })
}

/// Say of each unit which others have the same figures. The five every army starts from are
/// where the others borrow, so they are named first and borrow from nobody.
fn find_shared(stats: &ArmyStatsDb, units: &mut [Unit]) {
    let core = [SquadRole::Pioneer, SquadRole::LineInfantry, SquadRole::MachineGun, SquadRole::AtGun, SquadRole::LightTank];
    let lends = |u: &Unit| core.iter().any(|role| stats.get_for_faction(u.army, *role).retail_squad == u.unit.retail_squad);
    let body = |u: &Unit| {
        let b = &u.unit;
        b.role.is_vehicle().then(|| format!("{:?}", (b.hp_per_model, b.armor_front, b.armor_rear, b.target_size, b.speed)))
    };
    let gun = |u: &Unit| {
        let w = WeaponStats { name: String::new(), weapon_stem: Default::default(), ..u.unit.weapon.clone() };
        (w.damage > 0.0).then(|| format!("{w:?}"))
    };
    type Key<'a> = &'a dyn Fn(&Unit) -> Option<String>;
    let alike = |key: Key| -> Vec<Vec<String>> {
        let keys: Vec<_> = units.iter().map(key).collect();
        let others = |at: usize| {
            let mut found: Vec<&Unit> = (0..units.len())
                .filter(|i| *i != at && keys[at].is_some() && keys[*i] == keys[at])
                .map(|i| &units[i])
                .collect();
            found.sort_by_key(|u| (!lends(u), u.army != units[at].army));
            found.into_iter().map(|u| u.name.clone()).collect::<Vec<_>>()
        };
        (0..units.len()).map(|at| if lends(&units[at]) { Vec::new() } else { others(at) }).collect()
    };
    let (bodies, guns) = (alike(&body), alike(&gun));
    for (u, (body, gun)) in units.iter_mut().zip(bodies.into_iter().zip(guns)) {
        u.shared = Shared { body, gun };
    }
}

#[cfg(test)]
mod tests;
