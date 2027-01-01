//! What the encyclopedia holds: every unit, commander, ability, upgrade and construction of the
//! loaded database, with the links between them (issues #64, #65 and #66).
//!
//! The catalog is built when the window opens and dropped when it closes, so that a mod that
//! changed the numbers in between is read anew. An entry's place in it ([`EntryId`]) is what
//! the lists, the links and the history of the window remember.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use poz2_sim::abilities::kit_upgrade_visibility::is_replacement_stem;
use poz2_sim::base::british_company_tanks::BRITISH_SPEC_ROSTER;
use poz2_sim::commanders::commander_cards::{air_plan, army_effect};
use poz2_sim::commanders::directional_air_strikes::doctrine_directional_air_strike;
use poz2_sim::commanders::loiter_strikes::loiter_strike;
use poz2_sim::doctrine::{DoctrineAbility, DoctrineEffect, DoctrineKind, StrikePayload, sbps_stem};
use poz2_sim::duel_sim::buffs::{outside_buffs, own_buffs};
use poz2_sim::indirect::retail_barrages::RetailBarrage;
use poz2_sim::protocol::RetailUnitIdentity;
use poz2_sim::squad_kits::{AbilityArchetype, RetailAbilitySpec, RetailSquadKit};
use poz2_sim::stats::{ArmyStatsDb, ReinforceTerms, UnitBlueprintStats, WeaponStats};
use poz2_sim::{BuildingTech, Faction, RetailCommander, RetailConstructionRow, SquadRole, UnitVariant, retail_roster};

use super::builds::{builds_of, construction};
use super::loadout::{Buff, Fielded, Loadout, UpgradeOption, buffs_of, field, options_of, pickup_weapons, slots_of};
use super::reinforce::{crew_terms, terms_of};
use super::search::{Name, Search};
use super::unit_card::{MEASURED, Targets, cost_line, measure};
use super::unlocks::{Unlocks, granted_by};
use super::{ARMIES, Category, Scope, View, number, one_line};

/// Where an entry stands in the [`Catalog`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum EntryId {
    Unit(u16),
    Commander(u16),
    Ability(u16),
    Upgrade(u16),
    Construction(u16),
}

impl EntryId {
    pub(super) fn category(self) -> Category {
        match self {
            Self::Unit(_) => Category::Units,
            Self::Commander(_) => Category::Commanders,
            Self::Ability(_) => Category::Abilities,
            Self::Upgrade(_) => Category::Upgrades,
            Self::Construction(_) => Category::Constructions,
        }
    }
}

pub(super) struct UnitEntry {
    pub(super) army: Faction,
    pub(super) unit: UnitBlueprintStats,
    /// Portrait and squad symbol.
    pub(super) portrait: &'static str,
    pub(super) symbol: &'static str,
    /// The special abilities on its command card; [`Self::ability_ids`] are their entries.
    pub(super) abilities: Vec<RetailAbilitySpec>,
    pub(super) ability_ids: Vec<Option<EntryId>>,
    pub(super) options: Vec<UpgradeOption>,
    pub(super) option_ids: Vec<Option<EntryId>>,
    /// What it can put up in the field, in the order of its build menu.
    pub(super) builds: Vec<RetailConstructionRow>,
    pub(super) build_ids: Vec<Option<EntryId>>,
    /// The buffs it can switch on itself, and those that others can give it.
    pub(super) buffs: Vec<Buff>,
    pub(super) support: Vec<Buff>,
    pub(super) slots: u8,
    pub(super) max_vet: u8,
    /// One soldier for it before veterancy and upgrades, when it can be reinforced.
    pub(super) reinforce: Option<ReinforceTerms>,
    /// The commander abilities that field it.
    pub(super) called_by: Vec<EntryId>,
}

pub(super) struct CommanderEntry {
    pub(super) commander: &'static RetailCommander,
    /// The entries of its five abilities, the first to unlock on top.
    pub(super) ladder: Vec<EntryId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ArticleKind {
    /// On a squad's command card: an ability, or an upgrade.
    Squad,
    /// Of a commander, or researched at a building.
    Army,
}

/// An ability, an upgrade or a construction.
#[derive(Debug, Clone)]
pub(super) struct Article {
    pub(super) kind: ArticleKind,
    pub(super) army: Faction,
    pub(super) name: String,
    pub(super) icon: String,
    /// What sort of thing it is ("Grenade", "Off-map strike").
    pub(super) sort: &'static str,
    pub(super) brief: String,
    /// Command points, when a commander has it and the data says.
    pub(super) cp: Option<u32>,
    pub(super) facts: Vec<(&'static str, String)>,
    pub(super) lines: Vec<String>,
    /// Links under their headings.
    pub(super) links: Vec<(&'static str, Vec<EntryId>)>,
    /// The archive files it stands for.
    pub(super) stems: Vec<String>,
    /// The `player:` upgrades that owning it grants.
    opens: Vec<String>,
    pub(super) gates: Vec<String>,
    /// Units that have it, by place.
    users: Vec<u16>,
}

impl Article {
    pub(super) fn new(kind: ArticleKind, army: Faction, name: &str, icon: &str, sort: &'static str) -> Self {
        Self {
            kind,
            army,
            name: one_line(name),
            icon: icon.into(),
            sort,
            brief: String::new(),
            cp: None,
            facts: Vec::new(),
            lines: Vec::new(),
            links: Vec::new(),
            stems: Vec::new(),
            opens: Vec::new(),
            gates: Vec::new(),
            users: Vec::new(),
        }
    }

    pub(super) fn fact(&mut self, label: &'static str, value: String) {
        if !value.is_empty() && self.facts.iter().all(|(l, _)| *l != label) {
            self.facts.push((label, value));
        }
    }

    pub(super) fn metres(&mut self, label: &'static str, v: f32) {
        if v > 0.05 {
            self.fact(label, format!("{} m", number(v)));
        }
    }

    pub(super) fn seconds(&mut self, label: &'static str, v: f32) {
        if v > 0.05 {
            self.fact(label, format!("{} s", number(v)));
        }
    }

    pub(super) fn count(&mut self, label: &'static str, v: f32) {
        if v > 0.05 {
            self.fact(label, number(v));
        }
    }
}

pub(crate) struct Catalog {
    pub(super) units: Vec<UnitEntry>,
    pub(super) commanders: Vec<CommanderEntry>,
    pub(super) abilities: Vec<Article>,
    pub(super) upgrades: Vec<Article>,
    pub(super) constructions: Vec<Article>,
    /// Every entry with its name as the search reads it.
    names: Vec<(EntryId, Name)>,
    pub(super) targets: Targets,
    /// The weapons of `loadout::PICKUPS`, with their icons.
    pub(super) pickups: Vec<Option<(WeaponStats, String)>>,
    pub(super) conscript_hp: f32,
    /// One soldier for a team weapon that an army took from another.
    pub(super) crews: HashMap<(Faction, SquadRole), ReinforceTerms>,
    /// Read from an installed game, not the offline estimates.
    pub(super) live: bool,
    /// The most of every figure among the units of each [`Kind`], worked out for the first page.
    peaks: OnceLock<[HashMap<&'static str, f32>; 3]>,
}

/// Units whose figures a bar can compare: a tank's plate says nothing about a rifleman's coat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Infantry,
    Guns,
    Vehicles,
}

impl Kind {
    fn of(role: SquadRole) -> Self {
        match role {
            role if role.is_vehicle() => Self::Vehicles,
            role if role.is_team_weapon() => Self::Guns,
            _ => Self::Infantry,
        }
    }
}

/// Every unit `army` can field, by name: what its buildings train and what its commanders
/// call in.
pub(crate) fn army_units(stats: &ArmyStatsDb, army: Faction) -> Vec<UnitBlueprintStats> {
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
        units.push(poz2_sim::variant_blueprint(stats, UnitVariant::T70));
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

/// Orders and fire discipline, not abilities worth an entry.
pub(super) fn is_order(a: &RetailAbilitySpec) -> bool {
    matches!(a.archetype, AbilityArchetype::HoldFire | AbilityArchetype::Prioritize)
        || ["force_reload", "handbrake", "german_hulldown_disable", "garrisoned_squad_facing", "vehicle_free_fire", "minesweeper_put"]
            .iter()
            .any(|stem| a.stem.starts_with(stem))
}

/// The abilities of a squad's card that have a page, but for those that nobody can ever unlock.
fn abilities_of<'a>(unlocks: &Unlocks, kit: &'a RetailSquadKit) -> Vec<&'a RetailAbilitySpec> {
    let never = unlocks.never(kit);
    let told = |a: &&RetailAbilitySpec| !a.display_name.trim().is_empty() && !is_order(a);
    kit.abilities.iter().filter(told).filter(|a| unlocks.offers(&a.gates, &a.display_gates, &never)).collect()
}

fn sort_of(archetype: AbilityArchetype) -> &'static str {
    use AbilityArchetype as A;
    match archetype {
        A::GrenadeFrag | A::GrenadeBundle | A::RifleGrenade => "Grenade",
        A::GrenadeIncendiary => "Incendiary grenade",
        A::SmokeGrenade | A::BarrageSmoke | A::VehicleSmoke => "Smoke",
        A::AtGrenade => "Anti-tank snare",
        A::Satchel | A::DemolitionCharge | A::FieldDemolition => "Explosive charge",
        A::BarrageFlare => "Flare",
        A::BarrageHe | A::BarrageDelayedFuse | A::BarrageCreeping | A::Airburst => "Barrage",
        A::BarrageRocket => "Rocket barrage",
        A::BarrageIncendiary | A::BarrageWhitePhosphorus => "Incendiary barrage",
        A::CounterBattery => "Counter-battery fire",
        A::Offmap => "Off-map strike",
        A::SpeedBurst => "Speed burst",
        A::Camouflage => "Camouflage",
        A::VehicleSelfRepair | A::Repair => "Repair",
        A::Heal => "Healing",
        A::OfficerAura | A::Propaganda => "Command",
        A::SpottingMarkTarget => "Detection",
        A::SpecialRoundsAntiTank | A::SpecialRoundsAntiInfantry => "Special rounds",
        A::FireMode | A::StanceToggle => "Firing mode",
        A::MineLaying | A::Tripwire => "Mines and traps",
        A::Ram => "Ram",
        A::FlameAttack => "Flame attack",
        _ => "Squad ability",
    }
}

fn doctrine_sort(kind: DoctrineKind) -> &'static str {
    match kind {
        DoctrineKind::CallIn => "Call-in",
        DoctrineKind::Strike => "Off-map strike",
        DoctrineKind::Overwatch => "Off-map overwatch",
        DoctrineKind::Recon => "Reconnaissance",
        DoctrineKind::Buff => "Timed bonus",
        DoctrineKind::Airdrop => "Air drop",
        DoctrineKind::Emplacement => "Emplacement",
        DoctrineKind::Trap => "Mines and traps",
        DoctrineKind::Passive => "Passive",
    }
}

fn barrage_facts(article: &mut Article, barrage: &RetailBarrage) {
    article.count("SHELLS", barrage.shells() as f32);
    article.count("DAMAGE", barrage.max_damage());
    article.metres("RANGE", barrage.ability_range);
}

fn squad_ability(stats: &ArmyStatsDb, army: Faction, kit: &RetailSquadKit, a: &RetailAbilitySpec) -> Article {
    let mut article = Article::new(ArticleKind::Squad, army, &a.display_name, &a.icon_name, sort_of(a.archetype));
    article.stems.push(a.stem.clone());
    article.gates = a.gates.clone();
    article.brief = one_line(&crate::gui::game_words(stats.ability_text(&a.stem)).join(" "));
    if a.is_passive {
        article.fact("COST", "Passive".into());
    } else {
        article.fact("COST", cost_line(a.cost_mp, a.cost_mun, a.cost_fuel));
        article.seconds("COOLDOWN", a.recharge_secs);
    }
    if a.vet_required > 0 {
        article.fact("VETERANCY", format!("Vet {}", a.vet_required));
    }
    if a.range_max > 0.05 && a.range_min > 0.05 {
        article.fact("RANGE", format!("{}-{} m", number(a.range_min), number(a.range_max)));
    } else {
        article.metres("RANGE", a.range_max);
    }
    article.metres("BLAST RADIUS", a.aoe_radius);
    article.count("DAMAGE", a.damage);
    article.count("SHELLS", f32::from(a.shells));
    article.seconds("DURATION", a.duration_secs);
    article.count("BLAST PENETRATION", a.blast_pen);
    article.metres("SCATTER", a.scatter);
    if let Some(barrage) = stats.indirect.barrage(&kit.sbps, &a.stem).or_else(|| stats.retail_kit_barrages.get(&a.stem)) {
        barrage_facts(&mut article, barrage);
    }
    article
}

fn commander_ability(stats: &ArmyStatsDb, army: Faction, path: &'static str, name: &'static str) -> Article {
    let row = DoctrineAbility::by_path(path);
    let spec = stats.doctrine_ability(path);
    let shown = spec.map(|s| s.display_name.as_str()).filter(|n| !n.trim().is_empty()).unwrap_or(name);
    let icon = spec.map(|s| s.icon_name.as_str()).filter(|i| !i.is_empty()).or(row.map(|r| r.icon)).unwrap_or_default();
    let kind = row.map_or(DoctrineKind::Passive, DoctrineAbility::play_kind);
    let mut article = Article::new(ArticleKind::Army, army, shown, icon, doctrine_sort(kind));
    article.stems.push(path.into());
    article.opens.extend(row.map(|r| r.upgrade.to_string()).filter(|u| !u.is_empty()));
    let Some(spec) = spec else {
        article.brief = "Its numbers and description are read from an installed game.".into();
        return article;
    };
    article.brief = one_line(&spec.description);
    article.cp = Some(spec.cp_required);
    article.fact("COMMAND POINTS", spec.cp_required.to_string());
    if spec.is_passive {
        article.fact("COST", "Passive".into());
    } else {
        article.fact("COST", cost_line(spec.cost_mp, spec.cost_mun, spec.cost_fuel));
        article.seconds("COOLDOWN", spec.recharge_secs);
    }
    let Some(row) = row else { return article };
    let files = || std::iter::once(row.key()).chain(row.abilities.iter().copied());
    if let Some(strike) = files().find_map(loiter_strike) {
        article.count("AIRCRAFT", strike.planes.iter().filter(|p| p.1 > 0.0).count() as f32);
        article.metres("AREA RADIUS", strike.radius_m);
        article.seconds("DURATION", strike.planes.iter().map(|p| p.1).fold(0.0, f32::max));
        article.count("PASSES PER PLANE", f32::from(strike.attacks_per_plane));
        article.count("ROUNDS PER PASS", f32::from(strike.rockets_per_pass));
        article.count("DAMAGE", strike.rocket_damage);
        article.metres("BLAST RADIUS", strike.rocket_radius_m);
    } else if let Some(plan) = files().find_map(air_plan) {
        article.count("AIRCRAFT", plan.sorties.len() as f32);
        article.metres("AREA RADIUS", plan.radius);
        article.seconds("DURATION", plan.sorties.iter().map(|s| s.loiter).fold(0.0, f32::max));
        if let Some(first) = plan.sorties.first() {
            article.count("PASSES PER PLANE", f32::from(first.attacks));
            article.count("ROUNDS PER PASS", f32::from(first.gun.guns) * f32::from(first.gun.rounds));
            article.count("DAMAGE", first.gun.damage);
            article.metres("BLAST RADIUS", first.gun.aoe);
        }
    } else if let Some(run) = doctrine_directional_air_strike(row) {
        article.count("SHELLS", run.total_rounds() as f32);
        article.count("DAMAGE", run.damage);
        article.metres("BLAST RADIUS", run.aoe_radius_m);
        article.metres("STRIP LENGTH", run.corridor_len_m());
    } else {
        effect_facts(&mut article, stats.live_doctrine_effect(row));
        if let Some(barrage) = stats.retail_barrages.get(path) {
            barrage_facts(&mut article, barrage);
        }
    }
    if let Some(effect) = army_effect(row.key()) {
        article.seconds("DURATION", effect.secs);
    }
    article
}

fn effect_facts(article: &mut Article, effect: DoctrineEffect) {
    match effect {
        DoctrineEffect::Barrage { shells, spread, delay, interval, radius, damage, payload, .. } => {
            article.count("SHELLS", shells as f32);
            if payload == StrikePayload::Smoke {
                article.fact("PAYLOAD", "Smoke".into());
            } else {
                article.count("DAMAGE", damage);
                article.metres("BLAST RADIUS", radius);
            }
            article.metres("AREA RADIUS", spread);
            article.seconds("FIRST IMPACT", delay);
            article.seconds("DURATION", interval * shells.saturating_sub(1) as f32);
        }
        DoctrineEffect::Recon { radius, secs } => {
            article.metres("AREA RADIUS", radius);
            article.seconds("DURATION", secs);
        }
        DoctrineEffect::Medical { radius, .. } => article.metres("AREA RADIUS", radius),
        DoctrineEffect::Supply { manpower, munitions, fuel } => {
            article.fact("DELIVERS", cost_line(manpower, munitions, fuel));
        }
        DoctrineEffect::Mines { count } => article.count("MINES", count as f32),
        _ => {}
    }
}

fn squad_upgrade(stats: &ArmyStatsDb, army: Faction, option: &UpgradeOption) -> Article {
    let mut article = Article::new(ArticleKind::Squad, army, &option.name, &option.icon, "Squad upgrade");
    article.stems.push(option.stem.clone());
    article.gates = option.gates.clone();
    article.brief = one_line(&crate::gui::game_words(stats.upgrade_text(&option.stem)).join(" "));
    article.fact("COST", cost_line(option.cost[0], option.cost[1], option.cost[2]));
    article.seconds("FITTING TIME", option.secs);
    let slots = if option.takes == 0 { "None".into() } else { option.takes.to_string() };
    article.fact("WEAPON SLOTS", slots);
    if option.vet > 0 {
        article.fact("VETERANCY", format!("Vet {}", option.vet));
    }
    article.lines = option.changes();
    article
}

fn tech_upgrade(tech: BuildingTech) -> Article {
    let mut article = Article::new(ArticleKind::Army, tech.faction(), tech.label(), tech.icon_symbol(), "Technology");
    article.brief = one_line(tech.description());
    let (mp, mun, fuel) = tech.cost();
    article.fact("COST", cost_line(mp, mun, fuel));
    article.seconds("RESEARCH TIME", tech.research_secs());
    if let Some(first) = tech.prerequisite() {
        article.fact("AFTER", first.label().into());
    }
    if let Some(other) = tech.exclusive_with() {
        article.fact("RULES OUT", other.label().into());
    }
    article.stems.push(tech.retail_blueprint().into());
    article.opens = granted_by(tech);
    article
}

/// One article for all that say the same, then a telling name for those that still share one.
fn consolidate(raw: Vec<Article>, units: &[UnitEntry]) -> Vec<Article> {
    let mut out: Vec<Article> = Vec::new();
    let mut place: HashMap<(ArticleKindKey, String, String), usize> = HashMap::new();
    for article in raw {
        let key = (
            (article.army.code(), article.kind == ArticleKind::Army),
            article.name.to_lowercase(),
            format!("{:?}{:?}", article.facts, article.lines),
        );
        let Some(&at) = place.get(&key) else {
            place.insert(key, out.len());
            out.push(article);
            continue;
        };
        let into = &mut out[at];
        let merge = |to: &mut Vec<String>, from: Vec<String>| {
            for one in from {
                if !to.contains(&one) {
                    to.push(one);
                }
            }
        };
        merge(&mut into.stems, article.stems);
        merge(&mut into.opens, article.opens);
        merge(&mut into.gates, article.gates);
        for user in article.users {
            if !into.users.contains(&user) {
                into.users.push(user);
            }
        }
        if into.icon.is_empty() {
            into.icon = article.icon;
        }
    }
    let mut names: BTreeMap<(&'static str, String), Vec<usize>> = BTreeMap::new();
    for (at, article) in out.iter().enumerate() {
        names.entry((article.army.code(), article.name.to_lowercase())).or_default().push(at);
    }
    let mut taken = std::collections::HashSet::new();
    for places in names.into_values() {
        let shared = places.len() > 1;
        for at in places {
            let article = &out[at];
            let mut name = article.name.clone();
            if shared {
                let user = article.users.first().and_then(|u| units.get(*u as usize)).map(|u| u.unit.display_name.as_str());
                let sort = user.unwrap_or(article.sort);
                name = format!("{name} ({sort})");
                let vet = article.facts.iter().find(|(l, _)| *l == "VETERANCY").map(|(_, v)| v);
                if let Some(vet) = vet.filter(|_| taken.contains(&(article.army.code(), name.to_lowercase()))) {
                    name = format!("{name}, {vet}");
                }
            }
            let (base, mut n) = (name.clone(), 2);
            while !taken.insert((article.army.code(), name.to_lowercase())) {
                name = format!("{base} {n}");
                n += 1;
            }
            out[at].name = name;
        }
    }
    let order = |army: Faction| ARMIES.iter().position(|(a, _)| *a == army);
    out.sort_by_key(|a| (order(a.army), a.name.to_lowercase()));
    out
}

type ArticleKindKey = (&'static str, bool);

fn push_link(article: &mut Article, title: &'static str, to: EntryId) {
    match article.links.iter_mut().find(|(t, _)| *t == title) {
        Some((_, ids)) if ids.contains(&to) => {}
        Some((_, ids)) => ids.push(to),
        None => article.links.push((title, vec![to])),
    }
}

impl Catalog {
    pub(crate) fn of(stats: &ArmyStatsDb) -> Self {
        let mut units: Vec<UnitEntry> = Vec::new();
        let unlocks = ARMIES.map(|(army, _)| (army, Unlocks::of(army)));
        for (army, unlocks) in &unlocks {
            let army = *army;
            for unit in army_units(stats, army) {
                let art = crate::gui::squad_retail_icons(army, &unit.retail_squad, &unit.display_name);
                let kit = kit_of(stats, army, &unit);
                let abilities: Vec<RetailAbilitySpec> = kit.into_iter().flat_map(|k| abilities_of(unlocks, k)).cloned().collect();
                let options = options_of(stats, unlocks, army, &unit, kit);
                let builds = builds_of(stats, unlocks, army, &unit);
                let ranks = unit.vet_ranks.iter().map(|r| r.rank).filter(|r| (1..=5).contains(r)).max();
                let of_army = if army == Faction::Okw { 5 } else { 3 };
                units.push(UnitEntry {
                    army,
                    portrait: art.map_or("", |a| a.1),
                    symbol: art.map_or("", |a| a.2),
                    ability_ids: vec![None; abilities.len()],
                    abilities,
                    option_ids: vec![None; options.len()],
                    options,
                    build_ids: vec![None; builds.len()],
                    builds,
                    buffs: buffs_of(stats, own_buffs(stats, &unit)),
                    support: buffs_of(stats, outside_buffs(stats, army, &unit)),
                    slots: slots_of(&unit, kit),
                    // Offline the ranks are known, but not what they give.
                    max_vet: if ranks.is_some() || (stats.rgds_loaded == 0 && kit.is_some()) { of_army } else { 0 },
                    reinforce: terms_of(stats, army, &unit),
                    called_by: Vec::new(),
                    unit,
                });
            }
        }

        // Abilities: those on the command cards, then those of the commanders.
        let mut raw = Vec::new();
        let mut kits: Vec<&RetailSquadKit> = stats.squad_kits.values().collect();
        kits.sort_by(|a, b| a.sbps.cmp(&b.sbps));
        for kit in kits {
            let Some(army) = Faction::from_code(&kit.faction) else { continue };
            // A squad that no list has is a variant nobody can look up.
            let Some(user) = unit_of(stats, &units, army, &kit.sbps) else { continue };
            let Some((_, unlocks)) = unlocks.iter().find(|(a, _)| *a == army) else { continue };
            for a in abilities_of(unlocks, kit) {
                let mut article = squad_ability(stats, army, kit, a);
                article.users.push(user);
                raw.push(article);
            }
        }
        let roster: Vec<&'static RetailCommander> = ARMIES.iter().flat_map(|(army, _)| army.commander_roster()).collect();
        let mut held = std::collections::HashSet::new();
        for commander in &roster {
            for slot in &commander.abilities {
                if held.insert((commander.faction.code(), slot.rgd_path)) {
                    raw.push(commander_ability(stats, commander.faction, slot.rgd_path, slot.name));
                }
            }
        }
        let mut abilities = consolidate(raw, &units);

        let mut raw = Vec::new();
        for (at, unit) in units.iter().enumerate() {
            for option in unit.options.iter().filter(|o| !is_replacement_stem(&o.stem)) {
                let mut article = squad_upgrade(stats, unit.army, option);
                article.users.push(at as u16);
                raw.push(article);
            }
        }
        raw.extend(BuildingTech::ALL.into_iter().map(tech_upgrade));
        let mut upgrades = consolidate(raw, &units);

        let mut raw = Vec::new();
        for (at, unit) in units.iter().enumerate() {
            for row in &unit.builds {
                let mut article = construction(stats, unit.army, row);
                article.users.push(at as u16);
                raw.push(article);
            }
        }
        let mut constructions = consolidate(raw, &units);

        // From a unit to its entries.
        for (at, unit) in units.iter_mut().enumerate() {
            let (army, user) = (unit.army, at as u16);
            let find = |articles: &mut [Article], stem: &str| {
                let has = |a: &Article| a.army == army && a.stems.iter().any(|s| s == stem);
                let own = articles.iter().position(|a| has(a) && a.users.contains(&user));
                // Two squads of the list can share one kit.
                let i = own.or_else(|| articles.iter().position(|a| has(a) && a.kind == ArticleKind::Squad))?;
                if own.is_none() {
                    articles[i].users.push(user);
                }
                Some(i as u16)
            };
            for (id, a) in unit.ability_ids.iter_mut().zip(&unit.abilities) {
                *id = find(&mut abilities, &a.stem).map(EntryId::Ability);
            }
            for (id, o) in unit.option_ids.iter_mut().zip(&unit.options) {
                *id = find(&mut upgrades, &o.stem).map(EntryId::Upgrade);
            }
            for (id, row) in unit.build_ids.iter_mut().zip(&unit.builds) {
                *id = find(&mut constructions, &row.spec.ebp).map(EntryId::Construction);
            }
        }

        // From a commander to its abilities and back, and to the units they field.
        let mut commanders = Vec::new();
        for (c, commander) in roster.into_iter().enumerate() {
            let mut ladder = Vec::new();
            for slot in &commander.abilities {
                let own = |a: &Article| a.army == commander.faction && a.stems.iter().any(|s| s == slot.rgd_path);
                let Some(at) = abilities.iter().position(own) else { continue };
                push_link(&mut abilities[at], "COMMANDERS WHO HAVE IT", EntryId::Commander(c as u16));
                ladder.push(at);
            }
            ladder.sort_by_key(|at| abilities[*at].cp.unwrap_or(u32::MAX));
            let ladder = ladder.into_iter().map(|at| EntryId::Ability(at as u16)).collect();
            commanders.push(CommanderEntry { commander, ladder });
        }
        for (at, article) in abilities.iter_mut().enumerate().filter(|(_, a)| a.kind == ArticleKind::Army) {
            for path in article.stems.clone() {
                let Some(row) = DoctrineAbility::by_path(&path) else { continue };
                for squad in row.fielded_squads() {
                    let race = squad.split('/').nth(3).and_then(Faction::from_code).unwrap_or(article.army);
                    let stem = sbps_stem(squad);
                    let Some(user) = unit_of(stats, &units, race, stem) else { continue };
                    push_link(article, "UNITS IT FIELDS", EntryId::Unit(user));
                    let called = &mut units[user as usize].called_by;
                    if !called.contains(&EntryId::Ability(at as u16)) {
                        called.push(EntryId::Ability(at as u16));
                    }
                }
            }
        }

        // From a research or a commander's passive to what it opens, and back.
        let mut openers: HashMap<(&'static str, String), Vec<EntryId>> = HashMap::new();
        for (articles, id) in [(&abilities, EntryId::Ability as fn(u16) -> EntryId), (&upgrades, EntryId::Upgrade)] {
            for (at, article) in articles.iter().enumerate() {
                for stem in &article.opens {
                    openers.entry((article.army.code(), stem.clone())).or_default().push(id(at as u16));
                }
            }
        }
        let mut found: Vec<(EntryId, EntryId, Vec<u16>)> = Vec::new();
        for (articles, id) in
            [(&abilities, EntryId::Ability as fn(u16) -> EntryId), (&upgrades, EntryId::Upgrade), (&constructions, EntryId::Construction)]
        {
            for (at, article) in articles.iter().enumerate() {
                for gate in article.gates.iter().filter_map(|g| g.strip_prefix("player:")) {
                    for opener in openers.get(&(article.army.code(), gate.to_string())).into_iter().flatten() {
                        found.push((*opener, id(at as u16), article.users.clone()));
                    }
                }
            }
        }
        for (opener, opened, users) in found {
            let mut link = |on: EntryId, title: &'static str, to: EntryId| match on {
                EntryId::Upgrade(at) => push_link(&mut upgrades[at as usize], title, to),
                EntryId::Construction(at) => push_link(&mut constructions[at as usize], title, to),
                EntryId::Ability(at) | EntryId::Unit(at) | EntryId::Commander(at) => push_link(&mut abilities[at as usize], title, to),
            };
            link(opener, "OPENS", opened);
            link(opened, "OPENED BY", opener);
            for user in users {
                link(opener, "UNITS IT IS FOR", EntryId::Unit(user));
            }
        }
        for article in upgrades.iter_mut().filter(|a| a.kind == ArticleKind::Army) {
            let tech = BuildingTech::ALL.into_iter().find(|t| article.stems.iter().any(|s| s == t.retail_blueprint()));
            for stem in tech.into_iter().flat_map(|t| t.unlocks_sbps()) {
                if let Some(user) = unit_of(stats, &units, article.army, stem) {
                    push_link(article, "UNITS IT OPENS", EntryId::Unit(user));
                }
            }
        }
        // A gun that is built in the field has a page of its own among the units.
        for (at, unit) in units.iter().enumerate() {
            let Some(gun) = RetailUnitIdentity::by_sbps(sbps_stem(&unit.unit.retail_squad)) else { continue };
            for article in constructions.iter_mut().filter(|a| a.army == unit.army && a.stems.iter().any(|ebp| ebp == gun.ebps)) {
                push_link(article, "THE GUN AND ITS CREW", EntryId::Unit(at as u16)); // data-driven-ok: POZ2's own words
            }
        }
        for (articles, title) in [
            (&mut abilities, "UNITS THAT HAVE IT"),
            (&mut upgrades, "UNITS THAT CAN BE FITTED WITH IT"),
            (&mut constructions, "UNITS THAT BUILD IT"),
        ] {
            for article in articles.iter_mut().filter(|a| a.kind == ArticleKind::Squad) {
                for user in article.users.clone() {
                    push_link(article, title, EntryId::Unit(user));
                }
                // The units first, then what opens it.
                article.links.sort_by_key(|(t, _)| *t != title);
            }
        }

        let mut catalog = Self {
            targets: Targets::of(stats),
            pickups: pickup_weapons(stats),
            conscript_hp: stats.get_for_faction(Faction::Soviet, SquadRole::LineInfantry).hp_per_model,
            crews: crew_terms(stats),
            live: stats.rgds_loaded > 0,
            units,
            commanders,
            abilities,
            upgrades,
            constructions,
            names: Vec::new(),
            peaks: OnceLock::new(),
        };
        catalog.names =
            Category::ALL.into_iter().flat_map(|c| catalog.all(c)).map(|id| (id, Name::of(catalog.name(id)))).collect();
        catalog
    }

    /// How long the bar of `label` is for `fielded`, a unit of `role`: 1 is the most any unit of its
    /// kind has as it comes. `None` for what is no amount.
    pub(super) fn share(&self, label: &str, role: SquadRole, fielded: &Fielded) -> Option<f32> {
        let peaks = self.peaks.get_or_init(|| {
            let mut peaks: [HashMap<&'static str, f32>; 3] = Default::default();
            for unit in &self.units {
                let plain = field(self, unit, &Loadout::default());
                for label in MEASURED {
                    let most = peaks[Kind::of(unit.unit.role) as usize].entry(label).or_default();
                    *most = most.max(measure(label, &plain).filter(|v| v.is_finite()).unwrap_or_default());
                }
            }
            peaks
        });
        let most = *peaks[Kind::of(role) as usize].get(label)?;
        (most > 0.0).then_some((measure(label, fielded)? / most).clamp(0.0, 1.0))
    }

    pub(super) fn unit(&self, id: EntryId) -> Option<&UnitEntry> {
        let EntryId::Unit(at) = id else { return None };
        self.units.get(at as usize)
    }

    pub(super) fn article(&self, id: EntryId) -> Option<&Article> {
        match id {
            EntryId::Ability(at) => self.abilities.get(at as usize),
            EntryId::Upgrade(at) => self.upgrades.get(at as usize),
            EntryId::Construction(at) => self.constructions.get(at as usize),
            _ => None,
        }
    }

    pub(super) fn commander(&self, id: EntryId) -> Option<&CommanderEntry> {
        let EntryId::Commander(at) = id else { return None };
        self.commanders.get(at as usize)
    }

    pub(super) fn name(&self, id: EntryId) -> &str {
        match id {
            EntryId::Unit(_) => self.unit(id).map_or("", |u| u.unit.display_name.trim()),
            EntryId::Commander(_) => self.commander(id).map_or("", |c| c.commander.name),
            _ => self.article(id).map_or("", |a| a.name.as_str()),
        }
    }

    pub(super) fn army(&self, id: EntryId) -> Option<Faction> {
        match id {
            EntryId::Unit(_) => self.unit(id).map(|u| u.army),
            EntryId::Commander(_) => self.commander(id).map(|c| c.commander.faction),
            _ => self.article(id).map(|a| a.army),
        }
    }

    /// The picture of an entry: a unit's symbol, a commander's portrait, an icon.
    pub(super) fn icon(&self, id: EntryId) -> &str {
        match id {
            EntryId::Unit(_) => self.unit(id).map_or("", |u| u.symbol),
            EntryId::Commander(_) => self.commander(id).map_or("", |c| c.commander.portrait_icon),
            _ => self.article(id).map_or("", |a| a.icon.as_str()),
        }
    }

    /// Every entry of `category`, in the order of the armies.
    pub(super) fn all(&self, category: Category) -> impl Iterator<Item = EntryId> + use<> {
        let (count, id): (usize, fn(u16) -> EntryId) = match category {
            Category::Units => (self.units.len(), EntryId::Unit),
            Category::Commanders => (self.commanders.len(), EntryId::Commander),
            Category::Abilities => (self.abilities.len(), EntryId::Ability),
            Category::Upgrades => (self.upgrades.len(), EntryId::Upgrade),
            Category::Constructions => (self.constructions.len(), EntryId::Construction),
        };
        (0..count as u16).map(id)
    }

    /// The list of `view`: its category under its filters, or, with something to search for,
    /// every entry of every army and category that goes by that name.
    pub(super) fn list(&self, view: &View) -> Vec<EntryId> {
        if !view.search.trim().is_empty() {
            return Search::of(&view.search).find(&self.names);
        }
        let shown = |id: &EntryId| {
            self.army(*id).is_some_and(|army| view.nations.has(army))
                && match view.category {
                    Category::Units => self.unit(*id).is_some_and(|u| view.filter.holds(&u.unit)),
                    Category::Commanders | Category::Constructions => true,
                    _ => self.article(*id).is_some_and(|a| match view.scope {
                        Scope::All => true,
                        Scope::Squad => a.kind == ArticleKind::Squad,
                        Scope::Army => a.kind == ArticleKind::Army,
                    }),
                }
        };
        self.all(view.category).filter(shown).collect()
    }
}

fn kit_of<'a>(stats: &'a ArmyStatsDb, army: Faction, unit: &UnitBlueprintStats) -> Option<&'a RetailSquadKit> {
    let own = stats.squad_kits.get(sbps_stem(&unit.retail_squad));
    own.or_else(|| {
        let row = crate::gui::squad_asset_audit::retail_squad_for(army, &unit.retail_squad, &unit.display_name)?;
        stats.squad_kits.get(row.sbps)
    })
}

/// The listed unit that squad file `stem` is: the same file, or a variant under the same name.
fn unit_of(stats: &ArmyStatsDb, units: &[UnitEntry], army: Faction, stem: &str) -> Option<u16> {
    let at = |same: &dyn Fn(&UnitEntry) -> bool| units.iter().position(|u| u.army == army && same(u));
    let named = |name: &str| at(&|u| u.unit.display_name.trim().eq_ignore_ascii_case(name.trim()));
    let place = at(&|u| sbps_stem(&u.unit.retail_squad) == stem)
        .or_else(|| stats.retail_unit_blueprint(stem).and_then(|bp| named(&bp.display_name)))
        .or_else(|| crate::gui::squad_asset_audit::retail_squad_assets(stem).and_then(|row| named(row.screen_name)));
    place.map(|at| at as u16)
}
