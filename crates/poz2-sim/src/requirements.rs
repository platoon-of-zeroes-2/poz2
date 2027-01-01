//! What retail asks before an ability may be used or an upgrade bought: the `requirements`
//! tree of its file, kept as a tree.
//!
//! [`Requirement::read`] keeps what the sim can answer and drops the rest (a soldier's state,
//! a gun's critical, a territory: other rules see to those), so that what is not read never
//! shuts a button. `required_not` is worked into the leaves. [`SimWorld::requirement_met`]
//! answers for one squad.

use std::cell::OnceCell;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::abilities::squad_kit_card::{is_tech_unlock, sim_models_player_upgrade};
use crate::squad_kits::{ref_stem, RetailSquadKit};
use crate::*;

/// One requirement. The default asks for nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Requirement {
    /// `required_all_in_list`, and the list a file holds.
    All(Vec<Requirement>),
    /// `required_any_in_list`.
    Any(Vec<Requirement>),
    /// One of the leaves below must not hold (`required_not`, `is_present` false).
    Not(Box<Requirement>),
    /// `required_player_upgrade`.
    Player(String),
    /// `required_squad_upgrade`, `required_entity_upgrade`.
    Squad(String),
    /// `required_slot_item` with `min_owned` 1. `max_owned` 0 is its [`Requirement::Not`].
    Item(String),
    /// `required_slot_item_size/required_free_slot_size`.
    FreeSlots(u8),
    /// `required_structure`, `required_entity`: a finished building of the player.
    Structure(String),
    /// `required_resource/resource/command`.
    CommandPoints(u8),
}

impl Default for Requirement {
    fn default() -> Self {
        Self::All(Vec::new())
    }
}

/// Why a requirement is not met.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GateFail {
    Commander,
    Tech,
    Exclusive,
    Slots,
}

/// The answer to one requirement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Met {
    Yes,
    /// The sim cannot tell (an upgrade nothing in it grants): it is let pass either way round.
    Unknown,
    No(GateFail),
}

impl Requirement {
    /// Out of an `ability_bag` or `upgrade_bag` `requirements` list.
    pub(crate) fn read(requirements: &Value) -> Self {
        all(&nodes(requirements), false).unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Self::All(list) if list.is_empty())
    }

    /// What an [`Requirement::All`] lists; any other requirement is its own one part.
    pub fn parts(&self) -> &[Requirement] {
        match self {
            Self::All(list) => list,
            one => std::slice::from_ref(one),
        }
    }

    /// Also ask for `more`.
    pub(crate) fn and(&mut self, more: Requirement) {
        *self = match std::mem::take(self) {
            Self::All(mut list) => {
                list.push(more);
                Self::All(list)
            }
            one => Self::All(vec![one, more]),
        };
    }

    /// Without the leaf `out`, wherever it is asked for.
    pub(crate) fn without(self, out: &Requirement) -> Self {
        let keep = |list: Vec<Requirement>| list.into_iter().filter(|r| r != out).map(|r| r.without(out)).collect();
        match self {
            Self::All(list) => Self::All(keep(list)),
            // A choice with one way always open asks for nothing.
            Self::Any(list) if list.contains(out) => Self::default(),
            Self::Any(list) => Self::Any(keep(list)),
            one if one == *out => Self::default(),
            one => one,
        }
    }

    /// The free weapon slots it cannot do without: those asked for outside any choice.
    pub(crate) fn free_slots(&self) -> u8 {
        match self {
            Self::All(list) => list.iter().map(Self::free_slots).max().unwrap_or(0),
            Self::FreeSlots(n) => *n,
            _ => 0,
        }
    }
}

/// The name of the requirement `value` is (`required_any_in_list`), empty for anything else.
fn kind(value: &Value) -> String {
    value
        .get("$REF")
        .and_then(Value::as_str)
        .filter(|r| r.starts_with("requirements"))
        .map(ref_stem)
        .unwrap_or_default()
}

/// The topmost requirements under `value`, in file order.
fn nodes(value: &Value) -> Vec<&Value> {
    if !kind(value).is_empty() {
        return vec![value];
    }
    match value {
        Value::Object(map) => map.values().flat_map(nodes).collect(),
        Value::Array(items) => items.iter().flat_map(nodes).collect(),
        _ => Vec::new(),
    }
}

/// The requirements a list or `required_not` holds.
fn parts(value: &Value) -> Vec<&Value> {
    match value {
        Value::Object(map) => map.values().flat_map(nodes).collect(),
        _ => Vec::new(),
    }
}

/// All of `list` (`negated`: not one of them may fail to fail). `None`: nothing to ask.
fn all(list: &[&Value], negated: bool) -> Option<Requirement> {
    let mut out: Vec<Requirement> = Vec::new();
    for value in list {
        match read_one(value, negated) {
            Some(Requirement::All(inner)) => out.extend(inner),
            Some(one) => out.push(one),
            None => {}
        }
    }
    match out.len() {
        0 => None,
        1 => out.pop(),
        _ => Some(Requirement::All(out)),
    }
}

/// One of `list`. `None` where one of them cannot be read: it may be the one that holds.
fn any(list: &[&Value], negated: bool) -> Option<Requirement> {
    let read: Option<Vec<Requirement>> = list.iter().map(|v| read_one(v, negated)).collect();
    let mut out = read.filter(|out| !out.is_empty())?;
    if out.len() == 1 { out.pop() } else { Some(Requirement::Any(out)) }
}

/// One requirement, or its opposite. `None` when the sim does not read it.
fn read_one(value: &Value, negated: bool) -> Option<Requirement> {
    let name = |key: &str| {
        let stem = ref_stem(value.get(key).and_then(Value::as_str).unwrap_or(""));
        (!stem.is_empty()).then_some(stem)
    };
    let count = |v: Option<&Value>| v.and_then(Value::as_f64).map_or(0, |n| n.clamp(0.0, 255.0) as u8);
    let (leaf, there) = match kind(value).as_str() {
        "required_all_in_list" if negated => return any(&parts(value), true),
        "required_all_in_list" => return all(&parts(value), false),
        // It always holds: nothing to ask, and a choice with it in asks nothing either.
        "required_none" => return None,
        "required_any_in_list" if negated => return all(&parts(value), true),
        "required_any_in_list" => return any(&parts(value), false),
        // Several under one `required_not`: none of them may hold.
        "required_not" if negated => return any(&parts(value), false),
        "required_not" => return all(&parts(value), true),
        upgrade @ ("required_player_upgrade" | "required_squad_upgrade" | "required_entity_upgrade") => {
            let stem = name("upgrade_name")?;
            let there = value.get("is_present").and_then(Value::as_bool).unwrap_or(true);
            let leaf = if upgrade == "required_player_upgrade" { Requirement::Player(stem) } else { Requirement::Squad(stem) };
            (leaf, there)
        }
        "required_slot_item" => {
            let none = count(value.get("max_owned")) == 0;
            if !none && count(value.get("min_owned")) == 0 {
                return None;
            }
            (Requirement::Item(name("slot_item")?), !none)
        }
        // "Not that many free" only tells a package from its replacement after a drop
        // (`abilities::kit_upgrade_visibility`).
        "required_slot_item_size" if !negated => (Requirement::FreeSlots(count(value.get("required_free_slot_size"))), true),
        // The engineers' old build orders ask for a building not to stand: the build menu's.
        "required_structure" if !negated => (Requirement::Structure(name("structure_name")?), true),
        "required_entity" if !negated => (Requirement::Structure(name("entity_blueprint_name")?), true),
        "required_resource" if !negated => {
            let points = count(value.get("resource").and_then(|r| r.get("command")));
            if points == 0 {
                return None;
            }
            (Requirement::CommandPoints(points), true)
        }
        // Ranks have a field of their own (`vet_required`).
        _ => return None,
    };
    Some(if there == negated { Requirement::Not(Box::new(leaf)) } else { leaf })
}

/// Who a requirement is asked of.
struct Asker<'a> {
    world: &'a SimWorld,
    player: PlayerId,
    /// His upgrades, listed when the first one is asked for.
    owned: OnceCell<BTreeSet<String>>,
    /// The squad and its card; without them what is asked of a squad stays unknown.
    squad: Option<(&'a Squad, Option<&'a RetailSquadKit>)>,
}

impl Asker<'_> {
    fn owns(&self, stem: &str) -> bool {
        self.owned.get_or_init(|| self.world.player_retail_upgrades(self.player)).contains(stem)
    }

    fn ask(&self, r: &Requirement) -> Met {
        match r {
            Requirement::All(list) => {
                let mut out = Met::Yes;
                for met in list.iter().map(|r| self.ask(r)) {
                    match met {
                        Met::No(_) => return met,
                        Met::Unknown => out = Met::Unknown,
                        Met::Yes => {}
                    }
                }
                out
            }
            Requirement::Any(list) => {
                let mut out = None;
                for met in list.iter().map(|r| self.ask(r)) {
                    match (met, out) {
                        (Met::Yes, _) => return met,
                        (Met::Unknown, _) | (Met::No(_), None) => out = Some(met),
                        // Of several closed ways the one research opens is named last: the
                        // commander is what the player has to choose.
                        (Met::No(GateFail::Commander), Some(Met::No(GateFail::Tech))) => {
                            out = Some(met);
                        }
                        _ => {}
                    }
                }
                out.unwrap_or(Met::Unknown)
            }
            Requirement::Not(one) => match self.ask(one) {
                Met::Yes => Met::No(GateFail::Exclusive),
                Met::Unknown => Met::Unknown,
                Met::No(_) => Met::Yes,
            },
            Requirement::Player(stem) => {
                if self.owns(stem) {
                    Met::Yes
                } else if !sim_models_player_upgrade(stem) {
                    Met::Unknown
                } else if is_tech_unlock(stem) {
                    Met::No(GateFail::Tech)
                } else {
                    Met::No(GateFail::Commander)
                }
            }
            Requirement::Structure(ebp) => {
                let kind = crate::behavioral_parity::retail_structure_kind(ebp);
                let built = kind.is_some_and(|kind| {
                    self.world.has_building(self.player, kind)
                        || kind == BuildingKind::Barracks && self.world.fields_grenadiers(self.player)
                }) || self.world.has_retail_requirement(self.player, &format!("structure:{ebp}"));
                if built {
                    Met::Yes
                } else if kind.is_none() && !matches!(ebp.as_str(), "british_building_1_mp" | "british_building_2_mp") {
                    Met::Unknown
                } else {
                    Met::No(GateFail::Tech)
                }
            }
            Requirement::CommandPoints(n) => match self.world.players.get(self.player as usize) {
                Some(p) if p.command_points < u32::from(*n) => Met::No(GateFail::Commander),
                _ => Met::Yes,
            },
            Requirement::Squad(stem) => self.squad.map_or(Met::Unknown, |(sq, kit)| self.ask_upgrade(sq, kit, stem)),
            Requirement::Item(item) => self.squad.map_or(Met::Unknown, |(sq, kit)| self.ask_item(sq, kit, item)),
            Requirement::FreeSlots(n) => self.squad.map_or(Met::Unknown, |(sq, kit)| {
                let fits = kit.is_none_or(|kit| self.world.weapon_slots_free(sq, kit) >= u32::from(*n));
                if fits { Met::Yes } else { Met::No(GateFail::Slots) }
            }),
        }
    }

    fn ask_upgrade(&self, sq: &Squad, kit: Option<&RetailSquadKit>, stem: &str) -> Met {
        let yes = |met: bool| if met { Met::Yes } else { Met::No(GateFail::Tech) };
        let state = self.world.m23.squads.get(&sq.id);
        let fitted = state.is_some_and(|s| s.installed_kit_upgrades.contains(stem));
        // Retail's counter barrage stance excludes the ordered barrage. The stance of a built
        // howitzer ([`EMPLACEMENT_COUNTER_BATTERY_STEM`]) is the sim's own and does not.
        // data-driven-ok: a mortar's, a half-track's and a howitzer's stance, and their cooldowns
        let counter = (stem.contains("counter_barrage") || stem.contains("counter_battery"))
            && self.world.m23.counter_battery.get(&sq.id).is_some_and(|stance| {
                stance != crate::construction::engineer_constructions::EMPLACEMENT_COUNTER_BATTERY_STEM
            });
        // The ambush camouflage has a flag of its own beside the card's upgrade.
        let ambush = stem == AMBUSH_PACKAGE && sq.has_upgrade(SquadUpgrade::AmbushCamo);
        let running = state.is_some_and(|s| s.active_toggles.contains(stem));
        // So has the mine detector, which can also be put away.
        // data-driven-ok: each army sells the one detector `has_minesweeper` stands for
        let sweeper = stem.contains("minesweeper") && sq.has_minesweeper;
        if fitted || counter || ambush || running || sweeper {
            return Met::Yes;
        }
        if kit.is_some_and(|k| k.spawn_upgrades.iter().any(|u| u == stem)) {
            return Met::Yes;
        }
        if stem == "base_conscript_molotov_unlock_mp" {
            return yes(self.owns(stem));
        }
        if let Some(met) = crate::construction::field_defense_art::spawn_marker_met(sq, stem, false) {
            return yes(met);
        }
        // An upgrade some squad's card sells is one this squad does not have. Anything else is
        // a marker retail puts on at spawn or in a script.
        if self.world.stats.is_sold_upgrade(stem) { Met::No(GateFail::Tech) } else { Met::Unknown }
    }

    fn ask_item(&self, sq: &Squad, kit: Option<&RetailSquadKit>, item: &str) -> Met {
        if self.world.m53_carries_slot_item(sq, kit, item) {
            return Met::Yes;
        }
        let givers = kit.map_or(0, |k| {
            k.upgrades.iter().filter(|u| u.grants_slot_items.iter().any(|s| s == item)).count()
        });
        if givers == 0 { Met::Unknown } else { Met::No(GateFail::Tech) }
    }
}

/// The Wehrmacht's Ambush Camouflage package.
pub(crate) const AMBUSH_PACKAGE: &str = "ambush_camou_package";

impl ArmyStatsDb {
    /// Whether the upgrade `stem` is on some squad's card.
    pub(crate) fn is_sold_upgrade(&self, stem: &str) -> bool {
        self.squad_kits.values().any(|k| k.upgrade(stem).is_some())
    }
}

impl SimWorld {
    /// Whether squad `sq` with the card `kit` meets `r`; else what is missing.
    pub(crate) fn requirement_met(
        &self,
        sq: &Squad,
        kit: Option<&RetailSquadKit>,
        r: &Requirement,
    ) -> Result<(), GateFail> {
        if r.is_empty() {
            return Ok(());
        }
        let asker = Asker { world: self, player: sq.owner, owned: OnceCell::new(), squad: Some((sq, kit)) };
        match asker.ask(r) {
            Met::No(why) => Err(why),
            Met::Yes | Met::Unknown => Ok(()),
        }
    }

    /// Whether `sq` meets `r` for certain: an upgrade the sim does not know is not there.
    pub(crate) fn requirement_surely_met(&self, sq: &Squad, kit: Option<&RetailSquadKit>, r: &Requirement) -> bool {
        r.is_empty()
            || Asker { world: self, player: sq.owner, owned: OnceCell::new(), squad: Some((sq, kit)) }.ask(r) == Met::Yes
    }

    /// Whether `player` meets what `r` asks of a player; what it asks of a squad is let pass.
    pub(crate) fn player_meets(&self, player: PlayerId, r: &Requirement) -> bool {
        !matches!(Asker { world: self, player, owned: OnceCell::new(), squad: None }.ask(r), Met::No(_))
    }

    /// Weapon slots `sq` has left for upgrades.
    pub(crate) fn weapon_slots_free(&self, sq: &Squad, kit: &RetailSquadKit) -> u32 {
        // M75 (BUG-407): a team weapon's crew carries no slot items, whatever its retail
        // `num_slots` (the pack howitzer's 1, the 17-pounder's 4).
        let most = if sq.role.is_team_weapon() { 0 } else { u32::from(kit.max_weapon_slots.max(sq.weapon_slots_max)) };
        most.saturating_sub(u32::from(sq.weapon_slots_used))
    }
}
