//! Issue #68: a unit's card says what the game says of it, or nothing.
use super::*;
use poz2_rgd::{RgdEntry, hash::rgd_key_hash};

fn table(rows: Vec<(&str, RgdValue)>) -> RgdTable {
    let entry = |(key, value): (&str, RgdValue)| RgdEntry {
        key_hash: rgd_key_hash(key),
        value,
    };
    RgdTable {
        entries: rows.into_iter().map(entry).collect(),
    }
}

fn words(lines: &str) -> UcsTable {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(lines.encode_utf16().flat_map(u16::to_le_bytes));
    UcsTable::parse(&bytes).unwrap()
}

fn fielded(db: &mut ArmyStatsDb, squad: &str) -> crate::UnitBlueprintStats {
    let found = db.blueprints_mut().into_iter().find(|bp| bp.retail_squad == squad);
    found.expect("a fielded squad").clone()
}

#[test]
fn a_game_string_is_tidied_but_not_reworded() {
    assert_eq!(clean("  Holds  the\tline. "), "Holds the line.");
    assert_eq!(clean("First.\\nSecond  half."), "First.\nSecond half.");
    assert_eq!(clean("Jäger für ¾ Größe"), "Jäger für ¾ Größe");
    assert_eq!(clean(" \\n "), "");
}

#[test]
fn a_squad_reads_its_own_armys_words_or_the_common_ones() {
    let ucs = words("1\tours\r\n2\ttheirs\r\n3\tcommon\r\n");
    let info = |army: &str, rows: Vec<(&str, RgdValue)>| {
        let rows = vec![
            ("ext_key", RgdValue::String(army.into())),
            ("info", RgdValue::Table(table(rows))),
        ];
        ("race", RgdValue::Table(table(rows)))
    };
    let list = table(vec![
        info(
            "soviet",
            vec![("help_text", RgdValue::Int(2)), ("brief_text", RgdValue::Int(2))],
        ),
        info("aef", vec![("help_text", RgdValue::Int(1))]),
        info(
            "",
            vec![("help_text", RgdValue::Int(3)), ("extra_text", RgdValue::Int(3))],
        ),
    ]);
    let ui = table(vec![("race_list", RgdValue::List(list))]);
    let root = table(vec![("squad_ui_ext", RgdValue::Table(ui))]);
    let read = |army, key| squad_field(&root, army, &ucs, key);
    assert_eq!(read("aef", "help_text"), "ours");
    assert_eq!(read("aef", "extra_text"), "common");
    assert_eq!(read("aef", "brief_text"), "", "never another army's");
    assert_eq!(read("british", "help_text"), "common");
}

/// Without the game a doctrine unit copied from its role's blueprint keeps none of its words.
#[test]
fn offline_no_copied_blueprint_carries_borrowed_words() {
    let mut db = ArmyStatsDb::defaults();
    let truck = fielded(&mut db, "zis_6_supply_truck_mp");
    let halftrack = db.get_for_faction(crate::Faction::Soviet, crate::SquadRole::Halftrack);
    assert!(!halftrack.help_text.is_empty(), "there was something to borrow");
    assert_eq!(truck.help_text, "");
    assert_eq!(truck.brief_text, "");
    assert_eq!(truck.extra_text, "");
    assert!(db.ui_texts.is_empty());
}

/// Every squad of the live tables shows the four texts its own blueprint names.
#[test]
fn live_every_fielded_squad_shows_its_own_text() {
    let Some(mut l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let ucs = UcsTable::load_from_coh2_dir(&l.vfs.root_dir, "english").unwrap();
    let mut wrong = Vec::new();
    let mut seen = BTreeSet::new();
    for bp in l.db.blueprints_mut() {
        let Some(path) = l.sbps.get(&bp.retail_squad) else {
            continue;
        };
        let rgd = read_rgd(&l.vfs, path).expect("a squad blueprint");
        let race = path.split('/').nth(3).unwrap();
        seen.insert(bp.retail_squad.clone());
        for (key, shown) in [
            ("screen_name", &bp.display_name),
            ("help_text", &bp.help_text),
            ("brief_text", &bp.brief_text),
            ("extra_text", &bp.extra_text),
        ] {
            let retail = squad_field(&rgd.root, race, &ucs, key);
            if *shown != retail && !(key == "screen_name" && retail.is_empty()) {
                wrong.push(format!("{} {key}", bp.retail_squad));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(seen.len() > 100, "{} squads", seen.len());
}

/// The report of issue #68: the ZiS-6 supply truck read as an M5 half-track with a quad .50.
#[test]
fn live_the_zis6_is_a_supply_truck_and_no_gun_carrier() {
    let Some(mut l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let truck = fielded(&mut l.db, "zis_6_supply_truck_mp");
    let name = truck.display_name.to_lowercase();
    assert!(name.contains("zis-6") && name.contains("supply truck"), "{name}");
    let said = format!("{} {} {}", truck.help_text, truck.brief_text, truck.extra_text);
    let low = said.to_lowercase();
    assert!(!truck.help_text.is_empty());
    assert!(low.contains("resource") || low.contains("suppl"), "names its trade");
    assert!(low.contains("territor") || low.contains("sector") || low.contains("point"));
    for gun in [".50 cal", "m2hb", "m17 quad"] {
        assert!(!low.contains(gun), "{gun}");
    }
}

/// Abilities, upgrades and constructions have their words, and the words stay out of the
/// tables the repository keeps.
#[test]
fn live_cards_have_the_games_help() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let count = |kind: &str| l.db.ui_texts.keys().filter(|k| k.starts_with(kind)).count();
    assert!(count("ability:") > 380, "{}", count("ability:"));
    assert!(count("upgrade:") > 95, "{}", count("upgrade:"));
    assert!(count("construction:") > 50, "{}", count("construction:"));
    let mut silent = Vec::new();
    for kit in l.db.squad_kits.values() {
        for u in &kit.upgrades {
            if l.db.upgrade_text(&u.stem).is_none_or(|t| t.help_text.is_empty()) {
                silent.push(u.stem.clone());
            }
        }
    }
    assert!(silent.is_empty(), "{silent:?}");
    let kept = crate::squad_kits::offline_table_json(&l.db.squad_kits);
    assert!(!kept.contains("help_text") && !kept.contains("extra_text"));
}
