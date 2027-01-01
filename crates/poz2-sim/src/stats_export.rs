//! The stats of an installed game as a file for a machine without one: `poz2
//! export-encyclopedia-stats` writes it, `poz2-web serve --stats-json` reads it.
//!
//! It holds numbers and the names of blueprints. Of the game's texts, names and icons nothing
//! gets in: the names shown are those of POZ2's own offline tables ([`ArmyStatsDb::defaults`]),
//! and a blueprint without one there is called after its file ([`title_of`]). A string that is
//! neither of those nor a blueprint's name ends the export, so a text field added to the stats
//! later is noticed instead of published.
//!
//! The file is made from somebody's own copy of the game and is never committed.

use std::collections::BTreeMap;

use serde_json::{Map, Number, Value, json};

use crate::field_manual::army_units;
use crate::stats::{ArmyStatsDb, UnitBlueprintStats};
use crate::{Faction, SquadRole};

const FORMAT: &str = "poz2-stats";
/// Raised when older files no longer say what the simulation needs.
const VERSION: u64 = 1;

/// Parts of the stats that only the 3D client or a command card shows. Emptied.
const UNUSED_TABLES: [&str; 1] = ["build_markers"];
/// The same, for parts that may be missing.
const UNUSED_FIELDS: [&str; 2] = ["ui_texts", "retail_visuals"];

/// What a stats file says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// The POZ2 that wrote it.
    pub poz2: String,
    /// [`ArmyStatsDb::content_hash`] of the stats it was made from.
    pub hash: String,
}

/// The names of POZ2's own tables, by blueprint.
struct OwnNames {
    squads: BTreeMap<String, String>,
    weapons: BTreeMap<String, String>,
}

impl OwnNames {
    fn read() -> Self {
        let mut db = ArmyStatsDb::defaults();
        let mut names = Self { squads: BTreeMap::new(), weapons: BTreeMap::new() };
        // First as the encyclopedia without a game calls them: the links to its units go by name.
        for army in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces, Faction::Okw, Faction::British] {
            army_units(&db, army).iter().for_each(|unit| names.add(unit));
        }
        for unit in db.blueprints_mut() {
            names.add(unit);
        }
        names
    }

    fn add(&mut self, unit: &UnitBlueprintStats) {
        let mut weapons = vec![&unit.weapon];
        weapons.extend(unit.secondary_weapons.iter().map(|s| &s.weapon));
        weapons.extend(unit.spawn_weapons.iter().map(|s| &s.weapon));
        for w in weapons {
            if !w.weapon_stem.is_empty() {
                self.weapons.entry(w.weapon_stem.to_string()).or_insert_with(|| w.name.clone());
            }
        }
        if !unit.retail_squad.is_empty() {
            self.squads.entry(unit.retail_squad.clone()).or_insert_with(|| unit.display_name.clone());
        }
    }
}

/// A name for the blueprint `stem`: `partisan_kar_98k_rifle_mp` is `Partisan Kar 98k Rifle`.
pub fn title_of(stem: &str) -> String {
    let words = stem.split(['_', ' ']).filter(|w| !matches!(*w, "" | "mp"));
    let word = |w: &str| {
        let letters = w.bytes().take_while(|b| !b.is_ascii_digit()).count();
        // `m1919a4`, `dp-28`; but `152mm` and `raketenwerfer43`.
        let model = letters < w.len() && (1..=5).contains(&letters);
        // `lmg`, `svt`, `ii`; an anti-tank gun's `at`.
        let initials = !w.bytes().any(|b| b"aeiouy0123456789".contains(&b)) || matches!(w, "aa" | "ap" | "at" | "ii" | "iii" | "iv" | "vi");
        match w {
            "mk" => "Mk.".to_string(),
            "sdkfz" => "SdKfz".to_string(),
            _ if model || initials => w.to_ascii_uppercase(),
            _ => w.get(..1).map_or(w.to_string(), |first| first.to_ascii_uppercase() + &w[1..]),
        }
    };
    words.map(word).collect::<Vec<_>>().join(" ")
}

/// Whether `text` is names of files, fields or variants, and not words for a reader.
/// Some retail files have a space in their name (`shock troops_ppsh-41_sub_machine_gun_mp`).
fn is_identifier(text: &str) -> bool {
    let stem = text.contains('_') && !text.bytes().any(|b| b.is_ascii_uppercase());
    text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-./\\:|+".contains(&b) || stem && b == b' ')
}

/// Whether field `key` holds words or a picture for the player.
fn is_shown(key: &str) -> bool {
    matches!(key, "name" | "display_name" | "description" | "label" | "source_name")
        || key.split('_').any(|word| matches!(word, "text" | "icon"))
}

/// Takes everything out of the stats that is not a number or the name of a blueprint.
struct Stripper {
    names: OwnNames,
    /// Text in places nobody expects it, with the path to it.
    found: Vec<String>,
}

impl Stripper {
    fn strip(&mut self, value: &mut Value, at: &str) {
        match value {
            Value::Object(fields) => self.strip_fields(fields, at),
            Value::Array(items) => items.iter_mut().for_each(|item| self.strip(item, at)),
            Value::String(text) if !is_identifier(text) => self.found.push(format!("{at}: {text:?}")),
            Value::Number(n) => *n = shorten(n),
            _ => {}
        }
    }

    fn strip_fields(&mut self, fields: &mut Map<String, Value>, at: &str) {
        let own = |key: &str, names: &BTreeMap<String, String>| {
            let stem = fields.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())?;
            Some(names.get(stem).cloned().unwrap_or_else(|| title_of(stem)))
        };
        let (squad, weapon) = (own("retail_squad", &self.names.squads), own("weapon_stem", &self.names.weapons));
        for field in UNUSED_FIELDS {
            fields.remove(field);
        }
        for (key, value) in fields.iter_mut() {
            if is_shown(key) && value.is_string() {
                let name = match key.as_str() {
                    "display_name" => &squad,
                    "name" => &weapon,
                    _ => &None,
                };
                *value = name.clone().unwrap_or_default().into();
                continue;
            }
            if !is_identifier(key) {
                self.found.push(format!("{at}, a key: {key:?}"));
            }
            self.strip(value, &format!("{at}.{key}"));
        }
    }
}

/// `n` in the fewest digits that are still the same `f32`: 0.3, not 0.30000001192092896.
fn shorten(n: &Number) -> Number {
    let short = || {
        let wide = n.as_f64().filter(|_| n.is_f64())?;
        let narrow = wide as f32;
        (f64::from(narrow) == wide).then(|| narrow.to_string().parse().ok().and_then(Number::from_f64))?
    };
    short().unwrap_or_else(|| n.clone())
}

/// Run `f` with room for a whole [`ArmyStatsDb`] and what serde makes of it: more than a thread
/// has that is not the first one.
fn with_room<T: Send>(f: impl FnOnce() -> Result<T, String> + Send) -> Result<T, String> {
    std::thread::scope(|s| {
        let thread = std::thread::Builder::new().stack_size(16 * 1024 * 1024).spawn_scoped(s, f);
        thread.map_err(|e| e.to_string())?.join().unwrap_or_else(|_| Err("the stats cannot be read".to_string()))
    })
}

/// `stats` as a file, without any of the game's texts.
pub fn to_json(stats: &ArmyStatsDb) -> Result<String, String> {
    with_room(|| write(stats))
}

/// The stats in a file that [`to_json`] wrote.
pub fn from_json(file: &str) -> Result<(ArmyStatsDb, Origin), String> {
    with_room(|| read(file))
}

fn write(stats: &ArmyStatsDb) -> Result<String, String> {
    let hash = stats.content_hash();
    let mut stats = stats.clone();
    // JSON has no keys of two parts, so these go into a list.
    let mut roster: Vec<_> = std::mem::take(&mut stats.extended_roster).into_iter().collect();
    roster.sort_by_key(|((army, role), _)| (*army as u8, *role as u8));
    let mut roster = serde_json::to_value(roster).map_err(|e| format!("extended_roster: {e}"))?;
    let mut stats = serde_json::to_value(stats).map_err(|e| e.to_string())?;
    for table in UNUSED_TABLES {
        stats[table] = json!({});
    }
    let mut stripper = Stripper { names: OwnNames::read(), found: Vec::new() };
    stripper.strip(&mut roster, "extended_roster");
    stripper.strip(&mut stats, "stats");
    if let [first, ..] = stripper.found.as_slice() {
        return Err(format!("text in {} unexpected places, the first {first}", stripper.found.len()));
    }
    let file = json!({
        "format": FORMAT,
        "version": VERSION,
        "poz2": env!("CARGO_PKG_VERSION"),
        "hash": hash,
        "extended_roster": roster,
        "stats": stats,
    });
    let file = file.to_string();
    read(&file).map_err(|e| format!("the file cannot be read back: {e}"))?;
    Ok(file)
}

fn read(file: &str) -> Result<(ArmyStatsDb, Origin), String> {
    #[derive(serde::Deserialize)]
    struct Head {
        format: String,
        version: u64,
    }
    #[derive(serde::Deserialize)]
    struct File {
        poz2: String,
        hash: String,
        extended_roster: Vec<((Faction, SquadRole), UnitBlueprintStats)>,
        stats: ArmyStatsDb,
    }
    let head: Head = serde_json::from_str(file).map_err(|e| format!("not a POZ2 stats file: {e}"))?;
    if head.format != FORMAT || head.version != VERSION {
        return Err(format!("this is {} {}, not {FORMAT} {VERSION}: export it again", head.format, head.version));
    }
    let File { poz2, hash, extended_roster, mut stats } = serde_json::from_str(file).map_err(|e| e.to_string())?;
    stats.extended_roster = extended_roster.into_iter().collect();
    Ok((stats, Origin { poz2, hash }))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::stats_hash::OFFICIAL_VANILLA_STATS_HASH;

    /// The digits and blueprint names of a unit, without what the player reads or looks at.
    fn numbers(unit: &UnitBlueprintStats) -> String {
        let mut unit = unit.clone();
        unit.display_name.clear();
        unit.forget_texts();
        unit.retail_visuals = Default::default();
        unit.vet_ranks.iter_mut().for_each(|rank| rank.label.clear());
        let own = std::iter::once(&mut unit.weapon);
        let more = unit.secondary_weapons.iter_mut().map(|s| &mut s.weapon);
        let others = unit.spawn_weapons.iter_mut().map(|s| &mut s.weapon);
        own.chain(more).chain(others).for_each(|w| w.name.clear());
        format!("{unit:?}")
    }

    /// Every string below `value` that somebody reads (`shown`), or every other one.
    fn strings(value: &Value, shown: bool, here: bool, into: &mut BTreeSet<String>) {
        match value {
            Value::String(s) if here == shown && !s.is_empty() => {
                into.insert(s.clone());
            }
            Value::Array(items) => items.iter().for_each(|v| strings(v, shown, here, into)),
            Value::Object(fields) => fields.iter().for_each(|(key, v)| {
                strings(v, shown, key == "ui_texts" || here && !v.is_string() || is_shown(key), into);
            }),
            _ => {}
        }
    }

    fn same_numbers(a: &ArmyStatsDb, b: &ArmyStatsDb) {
        let (mut a, mut b) = (a.clone(), b.clone());
        assert_eq!(a.extended_roster.len(), b.extended_roster.len());
        for (key, unit) in &a.extended_roster {
            assert_eq!(numbers(unit), numbers(&b.extended_roster[key]), "{key:?}");
        }
        // By blueprint: two maps of the same units have their own orders.
        let all = |db: &mut ArmyStatsDb| {
            let mut all: Vec<_> = db.blueprints_mut().into_iter().map(|u| numbers(u)).collect();
            all.sort();
            all
        };
        let (a, b) = (all(&mut a), all(&mut b));
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(&b) {
            assert_eq!(a, b);
        }
    }

    #[test]
    fn the_numbers_come_back_and_the_words_do_not() {
        let mut stats = ArmyStatsDb::defaults();
        stats.soviet_conscript.help_text = "Words of the game.".into();
        stats.soviet_conscript.display_name = "Their Conscripts".into();
        stats.soviet_conscript.weapon.name = "Their Rifle".into();
        stats.soviet_conscript.weapon.damage = 0.1 + 0.2;
        stats.commander_abilities.values_mut().for_each(|a| a.description = "More words.".into());
        let file = to_json(&stats).unwrap();
        for words in ["Words of", "Their", "More words", "Icons_"] {
            assert!(!file.contains(words), "{words}");
        }
        let (read, origin) = from_json(&file).unwrap();
        assert_eq!(origin, Origin { poz2: env!("CARGO_PKG_VERSION").into(), hash: stats.content_hash() });
        same_numbers(&stats, &read);
        let own = ArmyStatsDb::defaults().soviet_conscript;
        assert_eq!((&read.soviet_conscript.display_name, &read.soviet_conscript.retail_squad), (&own.display_name, &own.retail_squad));
        // The same stats are the same file, whatever order their maps are in.
        assert_eq!(to_json(&stats).unwrap(), file);
    }

    #[test]
    fn words_in_an_unknown_place_end_the_export() {
        let mut stats = ArmyStatsDb::defaults();
        stats.slot_item_weapons.insert("item_mp".into(), "A very good rifle".into());
        let why = to_json(&stats).unwrap_err();
        assert!(why.contains("slot_item_weapons") && why.contains("A very good rifle"), "{why}");
    }

    #[test]
    fn another_file_is_refused() {
        let file = to_json(&ArmyStatsDb::defaults()).unwrap();
        let newer = file.replace("\"version\":1}", "\"version\":2}");
        assert_ne!(newer, file);
        for (other, why) in [(newer.as_str(), "export it again"), ("{}", "not a POZ2 stats file"), ("", "not a POZ2 stats file")] {
            assert!(from_json(other).is_err_and(|e| e.contains(why)), "{why}");
        }
        assert!(from_json(&file[..file.len() / 2]).is_err());
    }

    #[test]
    fn a_stem_makes_a_title() {
        for (stem, title) in [
            ("partisan_kar_98k_rifle_mp", "Partisan Kar 98k Rifle"),
            ("203mm_b-4_commander_mp", "203mm B-4 Commander"),
            ("shock troops_ppsh-41_sub_machine_gun_mp", "Shock Troops PPSH-41 Sub Machine Gun"),
            ("commando_sten_mk_vi_silenced_smg_mp", "Commando Sten Mk. VI Silenced SMG"),
            ("m1_57mm_at_gun__mp", "M1 57mm AT Gun"),
            ("raketenwerfer43_88mm_mp", "Raketenwerfer43 88mm"),
            ("", ""),
        ] {
            assert_eq!(title_of(stem), title);
        }
    }

    /// Of an installed game every number gets into the file, and no word of it that POZ2 does
    /// not have of its own.
    #[test]
    fn live_the_installed_game_is_exported_without_its_words() {
        let Ok(dir) = poz2_vfs::discover_coh2_install(None) else { return };
        let vfs = poz2_vfs::Vfs::mount(&dir, "English").unwrap();
        let stats = ArmyStatsDb::load_from_vfs(&vfs);
        let file = to_json(&stats).unwrap();
        let (read, origin) = from_json(&file).unwrap();
        assert_eq!(origin.hash, OFFICIAL_VANILLA_STATS_HASH);
        same_numbers(&stats, &read);
        assert!(read.live_squads.len() > 100 && !read.soviet_conscript.vet_ranks.is_empty());

        let file: Value = serde_json::from_str(&file).unwrap();
        let (mut shown, mut rest) = (BTreeSet::new(), BTreeSet::new());
        strings(&file, true, false, &mut shown);
        strings(&file, false, false, &mut rest);
        let names = OwnNames::read();
        let own: BTreeSet<&String> = names.squads.values().chain(names.weapons.values()).collect();
        let stems: BTreeSet<String> = rest.iter().map(|stem| title_of(stem)).collect();
        for name in &shown {
            assert!(own.contains(name) || stems.contains(name), "{name:?} is not POZ2's");
        }
        // Nothing that the game shows its players is anywhere else in the file.
        let mut words = BTreeSet::new();
        let mut raw = stats;
        raw.extended_roster.clear();
        strings(&serde_json::to_value(raw).unwrap(), true, false, &mut words);
        assert!(words.len() > 500, "{}", words.len());
        // `Bunker` and `Repair` are also variants of POZ2's own.
        let mut known = BTreeSet::new();
        let defaults: Value = serde_json::from_str(&to_json(&ArmyStatsDb::defaults()).unwrap()).unwrap();
        strings(&defaults, false, false, &mut known);
        let leaked: Vec<_> = words.intersection(&rest).filter(|w| !known.contains(*w)).collect();
        assert!(leaked.is_empty(), "{leaked:?}");
    }
}
