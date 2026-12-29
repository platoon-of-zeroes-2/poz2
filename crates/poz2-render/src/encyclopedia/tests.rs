use std::collections::HashSet;
use std::sync::LazyLock;

use poz2_sim::combat::weapon_cycle::{fielded_band_distance, fielded_cyclic_dps, fielded_dps_against};
use poz2_sim::penetration_ratio;
use poz2_sim::stats::{ArmyStatsDb, WeaponStats};

use super::catalog::{ArticleKind, CommanderEntry, UnitEntry, army_units, matches_search};
use super::compare::stat_rows;
use super::loadout::*;
use super::unit_card::{SOLDIER, UnitCard, dps_bands, median, unit_card};
use super::*;
use crate::lobby::GO_EDGE;
use crate::ui_chrome::{NoChrome, Plate};
use crate::ui_chrome_tests::{cut_texts, flat_boxes, overlap, plate_of, rect_of, ui_app, with};

/// The numbers of the player's install, or `None` on a machine without the game.
fn live() -> Option<&'static ArmyStatsDb> {
    static LIVE: LazyLock<Option<ArmyStatsDb>> = LazyLock::new(|| {
        let db = ArmyStatsDb::load_from_vfs(&crate::british_model_tests::live_vfs()?);
        (db.rgds_loaded > 0).then_some(db)
    });
    LIVE.as_ref()
}

/// The offline estimates, and the install's data when there is one.
fn databases() -> Vec<ArmyStatsDb> {
    [ArmyStatsDb::defaults()].into_iter().chain(live().cloned()).collect()
}

fn catalogs() -> Vec<Catalog> {
    databases().iter().map(Catalog::of).collect()
}

/// The unit of squad file `stem`.
fn unit_id(catalog: &Catalog, army: Faction, stem: &str) -> EntryId {
    let at = catalog.units.iter().position(|u| u.army == army && poz2_sim::doctrine::sbps_stem(&u.unit.retail_squad) == stem);
    EntryId::Unit(at.unwrap_or_else(|| panic!("{army:?} has no {stem}")) as u16)
}

fn unit<'a>(catalog: &'a Catalog, army: Faction, stem: &str) -> &'a UnitEntry {
    catalog.unit(unit_id(catalog, army, stem)).unwrap()
}

const GRENADIERS: &str = "grenadier_squad_mp";
const CONSCRIPTS: &str = "conscript_squad_mp";
const M5: &str = "m5_halftrack_squad_mp";
const MG42: &str = "mg42_heavy_machine_gun_squad_mp";
const SHOCK_TROOPS: &str = "shock_troops_mp";

fn option_at(unit: &UnitEntry, stem: &str) -> u8 {
    let at = unit.options.iter().position(|o| o.stem.contains(stem));
    at.unwrap_or_else(|| panic!("{} has no {stem}", unit.unit.display_name)) as u8
}

fn pickup_at(label: &str) -> u8 {
    PICKUPS.iter().position(|p| p.label == label).unwrap() as u8
}

/// The loadout after these clicks on `unit`'s card.
fn loaded(catalog: &Catalog, unit: &UnitEntry, clicks: &[LoadChange]) -> Loadout {
    let mut load = Loadout::default();
    clicks.iter().for_each(|click| load.change(*click, unit, catalog));
    load
}

fn fielded(catalog: &Catalog, unit: &UnitEntry, clicks: &[LoadChange]) -> Fielded {
    field(catalog, unit, &loaded(catalog, unit, clicks))
}

fn card_of(catalog: &Catalog, unit: &UnitEntry) -> UnitCard {
    unit_card(&unit.unit, &fielded(catalog, unit, &[]), &catalog.targets)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 0.002 * b.abs().max(1.0)
}

/// A made-up gun with numbers that are easy to follow.
fn gun(stats: &ArmyStatsDb) -> WeaponStats {
    let mut w = stats.get_for_faction(Faction::Soviet, SquadRole::LineInfantry).weapon.clone();
    (w.damage, w.is_mortar, w.deflection_damage_multiplier) = (10.0, false, 0.0);
    w
}

// ------------------------------------------------------------------------------ the entries

#[test]
fn every_army_lists_its_units_with_and_without_the_game() {
    for stats in databases() {
        for (army, label) in ARMIES {
            let units = army_units(&stats, army);
            assert!(units.len() >= 10, "{label}: {}", units.len());
            let names: HashSet<_> = units.iter().map(|u| u.display_name.to_lowercase()).collect();
            assert_eq!(names.len(), units.len(), "{label}: a name twice");
            for filter in RoleFilter::ALL {
                assert!(units.iter().any(|u| filter.holds(u)), "{label}: no {}", filter.label());
            }
            for unit in &units {
                let kinds = RoleFilter::ALL[1..].iter().filter(|f| f.holds(unit)).count();
                assert!(kinds >= 1, "{label}: {} is under no filter", unit.display_name);
            }
        }
    }
}

/// The card repeats the loaded blueprint, whatever it says.
#[test]
fn a_card_reads_the_loaded_numbers() {
    for catalog in catalogs() {
        for entry in &catalog.units {
            let (unit, card) = (&entry.unit, card_of(&catalog, entry));
            let fact = |label: &str| card.facts.iter().find(|(l, _)| *l == label).unwrap().1.clone();
            assert_eq!(fact("HP PER MODEL"), number(unit.hp_per_model));
            assert_eq!(fact("SQUAD HP"), number(unit.hp_per_model * unit.models as f32));
            assert_eq!(fact("MODELS"), unit.models.to_string());
            assert_eq!(fact("POPULATION"), unit.popcap.to_string());
            assert!(fact("ARMOR FRONT / REAR").starts_with(&number(unit.armor_front)));
            assert!(fact("WEAPON RANGE").starts_with(&number(unit.weapon.range_far)));
            assert!(card.dps.iter().flat_map(|g| g.dps).all(|d| d.is_finite() && d >= 0.0), "{}", card.name);
            assert!(card.pens.iter().flat_map(|p| p.chance).all(|c| (0.0..=1.0).contains(&c)), "{}", card.name);
            let steps = vet_steps(entry, &Loadout::default());
            assert_eq!(steps.len(), entry.max_vet as usize);
            assert!(steps.iter().all(|s| !s.gains.is_empty() && s.gains.iter().all(|g| !g.words.is_empty())));
        }
    }
}

/// Change the database (a mod, a patch) and the window says something else.
#[test]
fn nothing_is_written_down_in_the_window() {
    let mut stats = ArmyStatsDb::defaults();
    let before = army_units(&stats, Faction::Soviet);
    for unit in stats.extended_roster.values_mut() {
        unit.hp_per_model = 1234.0;
    }
    assert!(before.iter().all(|u| u.hp_per_model != 1234.0));
    let after = Catalog::of(&stats);
    assert!(after.units.iter().any(|u| card_of(&after, u).facts[0].1 == "1234"));
}

#[test]
fn the_install_supplies_descriptions_veterancy_and_call_ins() {
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    assert!(catalog.live && !Catalog::of(&ArmyStatsDb::defaults()).live);
    let armor = &catalog.targets.armor;
    assert_eq!(armor.len(), 3);
    assert!(armor.windows(2).all(|w| w[0].1 < w[1].1), "each class is thicker: {armor:?}");
    for (army, label) in ARMIES {
        let units: Vec<_> = catalog.units.iter().filter(|u| u.army == army).collect();
        assert!(units.iter().filter(|u| u.max_vet >= 3).count() * 2 > units.len(), "{label}: veterancy");
        let told = units.iter().filter(|u| !card_of(&catalog, u).brief.is_empty()).count();
        assert!(told * 2 > units.len(), "{label}: descriptions");
        let commanders: Vec<_> = catalog.commanders.iter().filter(|c| c.commander.faction == army).collect();
        let known = |c: &&&CommanderEntry| c.ladder.iter().all(|a| catalog.article(*a).unwrap().cp.is_some());
        let full = commanders.iter().filter(known).count();
        assert!(full * 10 >= commanders.len() * 9, "{label}: {full} of {} ladders", commanders.len());
    }
}

#[test]
fn damage_follows_hits_and_penetration() {
    let stats = ArmyStatsDb::defaults();
    let mut w = gun(&stats);
    let near = fielded_band_distance(&w, 0);
    let bare = fielded_dps_against(&w, near, 1.0, 0.0);
    assert!((bare - fielded_cyclic_dps(&w, near)).abs() < 1e-3, "the sim's own figure");

    let pen = w.interp_penetration(near);
    assert!((fielded_dps_against(&w, near, 1.0, pen * 4.0) - bare * 0.25).abs() < 1e-3, "three of four bounce");
    w.deflection_damage_multiplier = 0.5;
    assert!((fielded_dps_against(&w, near, 1.0, pen * 4.0) - bare * 0.625).abs() < 1e-3, "and do half their damage");

    let accuracy = w.interp_accuracy(near);
    assert!((fielded_dps_against(&w, near, 0.5, 0.0) - bare * 0.5).abs() < 1e-3);
    let sure = fielded_dps_against(&w, near, 1000.0, 0.0);
    assert!((sure - bare / accuracy.min(1.0)).abs() < 1e-2, "no more than every shot hits");
    assert_eq!(fielded_dps_against(&w, w.range_far + 1.0, 1.0, 0.0), 0.0, "out of range");
    // PT-28: the Shock Troops' PPSh-41 promised 0.7 a second against a Panzer IV.
    let mut ppsh = gun(&stats);
    (ppsh.pen_near, ppsh.pen_mid, ppsh.pen_far) = (1.0, 1.0, 1.0);
    assert_eq!(fielded_dps_against(&ppsh, near, 1.0, 180.0), 0.0);
    w.is_mortar = true;
    assert_eq!(fielded_dps_against(&w, near, 1.0, 0.0), 0.0, "aims at ground");
}

#[test]
fn penetration_is_a_chance() {
    assert_eq!(penetration_ratio(50.0, 200.0), 0.25);
    assert_eq!(penetration_ratio(300.0, 200.0), 1.0);
    assert_eq!(penetration_ratio(0.0, 0.0), 1.0);
    // PT-28: a pistol round (penetration 1) has no share at all of a medium tank's plate.
    assert_eq!(penetration_ratio(1.0, 180.0), 0.0);
    assert_eq!(median(vec![9.0, 1.0, f32::NAN, 5.0]), Some(5.0));
    assert_eq!(median(Vec::new()), None);
}

#[test]
fn veterancy_is_told_in_words() {
    let rank = poz2_sim::VetRankModifiers {
        accuracy_mult: 1.4,
        received_accuracy_mult: 0.75,
        bonus_hp: 80.0,
        ..Default::default()
    };
    let words: Vec<String> = gains_of(&rank).into_iter().map(|(_, words)| words).collect();
    for part in ["+40% accuracy", "-25% hits taken", "+80 HP"] {
        assert!(words.iter().any(|w| w == part), "{part}: {words:?}");
    }
}

/// Issue #64: all five abilities of every commander have an entry, in the order they unlock,
/// and the entry leads back.
#[test]
fn ladders_climb_and_every_step_is_an_entry() {
    for catalog in catalogs() {
        for (at, entry) in catalog.commanders.iter().enumerate() {
            let name = entry.commander.name;
            assert_eq!(entry.ladder.len(), entry.commander.abilities.len(), "{name}");
            let steps: Vec<u32> = entry.ladder.iter().map(|a| catalog.article(*a).unwrap().cp.unwrap_or(u32::MAX)).collect();
            assert!(steps.is_sorted(), "{name}: {steps:?}");
            for id in &entry.ladder {
                let ability = catalog.article(*id).unwrap();
                assert_eq!((id.category(), ability.army), (Category::Abilities, entry.commander.faction));
                assert!(!ability.name.trim().is_empty() && !ability.brief.contains('\n'));
                assert!(links_of(ability, "COMMANDERS WHO HAVE IT").contains(&EntryId::Commander(at as u16)), "{name}");
            }
        }
        for (army, label) in ARMIES {
            assert!(catalog.commanders.iter().any(|c| c.commander.faction == army), "{label}");
        }
    }
}

fn links_of(article: &catalog::Article, title: &str) -> Vec<EntryId> {
    article.links.iter().filter(|(t, _)| *t == title).flat_map(|(_, ids)| ids.clone()).collect()
}

/// Issue #66: an ability names every unit that has it and a unit every ability; so for
/// upgrades and for the units that commanders call in.
#[test]
fn the_links_hold_both_ways() {
    for catalog in catalogs() {
        for (at, entry) in catalog.units.iter().enumerate() {
            let id = EntryId::Unit(at as u16);
            for ability in entry.ability_ids.iter().map(|a| a.expect("every ability has an entry")) {
                assert!(links_of(catalog.article(ability).unwrap(), "UNITS THAT HAVE IT").contains(&id));
            }
            for upgrade in entry.option_ids.iter().flatten() {
                assert!(links_of(catalog.article(*upgrade).unwrap(), "UNITS THAT CAN BE FITTED WITH IT").contains(&id));
            }
            for call in &entry.called_by {
                assert!(links_of(catalog.article(*call).unwrap(), "UNITS IT FIELDS").contains(&id));
            }
        }
        for article in catalog.abilities.iter().chain(&catalog.upgrades) {
            let ids: Vec<EntryId> = article.links.iter().flat_map(|(_, ids)| ids.clone()).collect();
            assert!(ids.iter().all(|id| catalog.army(*id).is_some() && !catalog.name(*id).is_empty()), "{}", article.name);
            if article.kind == ArticleKind::Squad {
                assert!(!ids.is_empty(), "{} belongs to nobody", article.name);
            }
        }
        // No two rows of one army and category read the same.
        for category in Category::ALL {
            let mut seen = HashSet::new();
            for id in catalog.all(category) {
                assert!(seen.insert((badge(catalog.army(id).unwrap()), catalog.name(id).to_lowercase())), "{}", catalog.name(id));
            }
        }
    }
}

#[test]
fn abilities_and_upgrades_say_what_they_do() {
    for catalog in catalogs() {
        let find = |category: Category, army: Faction, words: &str| {
            let hit = catalog.all(category).find(|id| catalog.army(*id) == Some(army) && matches_search(catalog.name(*id), words));
            catalog.article(hit.unwrap_or_else(|| panic!("{army:?}: {words}"))).unwrap()
        };
        let says = |a: &catalog::Article, label: &str| a.facts.iter().any(|(l, _)| *l == label);
        // On the command cards, and off the map.
        let bundle = find(Category::Abilities, Faction::Wehrmacht, "panzerfaust");
        assert!(["COST", "RANGE", "DAMAGE"].iter().all(|l| says(bundle, l)), "{:?}", bundle.facts);
        for (army, words) in [
            (Faction::Soviet, "molotov"),
            (Faction::Soviet, "rgd-33"),
            (Faction::Wehrmacht, "rifle grenade"),
            (Faction::Okw, "flare"),
            (Faction::UsForces, "smoke"),
        ] {
            find(Category::Abilities, army, words);
        }
        for (army, _) in ARMIES {
            let called = catalog.abilities.iter().filter(|a| a.army == army && a.kind == ArticleKind::Army);
            let (strikes, call_ins): (Vec<_>, Vec<_>) = called.partition(|a| says(a, "SHELLS") || says(a, "AIRCRAFT"));
            assert!(!strikes.is_empty(), "{army:?}: strikes with their numbers");
            assert!(call_ins.iter().any(|a| !links_of(a, "UNITS IT FIELDS").is_empty()), "{army:?}: call-ins");
            assert!(catalog.upgrades.iter().any(|u| u.army == army && u.kind == ArticleKind::Army), "{army:?}: tech");
        }
        for (army, words, change) in [
            (Faction::Wehrmacht, "mg42 lmg", "MG42"),
            (Faction::Wehrmacht, "veteran squad leader", "+1 soldier"),
            (Faction::Soviet, "mobilize reserves", "+1 soldier"),
            (Faction::Soviet, "quad .50", "Main weapon becomes"),
            (Faction::British, "weapon rack bren", "Bren"),
            (Faction::British, "weapon rack piat", "PIAT"),
            (Faction::UsForces, "weapon rack bazooka", "Bazooka"),
        ] {
            let upgrade = find(Category::Upgrades, army, words);
            assert!(says(upgrade, "COST"), "{words}");
            assert!(upgrade.lines.iter().any(|l| l.contains(change)), "{words}: {:?}", upgrade.lines);
        }
    }
}

/// Issue #64: whatever picture an entry names is one the game's art has.
#[test]
fn every_entry_has_its_picture() {
    let (Some(stats), Some(vfs)) = (live(), crate::british_model_tests::live_vfs()) else { return };
    let kits = poz2_sim::SimWorld::from_map_with_stats(crate::fog::tests::flat_map(), stats.clone(), 1).all_kit_icon_symbols();
    let bank = crate::gui::PreloadedUiIcons::load_with_kits(&vfs, &kits).icons;
    let catalog = Catalog::of(stats);
    let (mut missing, mut bare) = (Vec::new(), HashSet::new());
    for id in Category::ALL.into_iter().flat_map(|c| catalog.all(c)) {
        let mut names = vec![catalog.icon(id)];
        names.extend(catalog.unit(id).map(|u| u.portrait));
        for name in names {
            if name.is_empty() {
                bare.insert(catalog.name(id));
            } else if !bank.contains_key(name) {
                missing.push(format!("{}: {name}", catalog.name(id)));
            }
        }
    }
    assert_eq!(missing, Vec::<String>::new());
    assert!(bare.len() <= 6, "without a picture in the game's own files: {bare:?}");
    assert!(catalog.pickups.iter().all(|p| p.as_ref().is_some_and(|(_, icon)| bank.contains_key(icon))));
}

// --------------------------------------------------------------------- filters and search

#[test]
fn the_nations_are_switched_on_and_off() {
    use Faction::{British, Okw, Soviet, UsForces, Wehrmacht};
    let all = Nations::ALL;
    let soviet = all.toggle(Soviet);
    assert!(soviet.has(Soviet) && soviet.count() == 1, "the first click picks one out");
    let both = soviet.toggle(Okw);
    assert!(both.has(Soviet) && both.has(Okw) && both.count() == 2);
    assert_eq!(both.toggle(Okw), soviet);
    assert_eq!(soviet.toggle(Soviet), Nations::ALL, "never an empty list");
    assert!([Soviet, UsForces, British].iter().all(|a| Nations::allies().has(*a)) && Nations::allies().count() == 3);
    assert!([Wehrmacht, Okw].iter().all(|a| Nations::axis().has(*a)) && Nations::axis().count() == 2);

    let catalog = Catalog::of(&ArmyStatsDb::defaults());
    let mut book = Encyclopedia::default();
    for category in Category::ALL {
        book.press(BookButton::Category(category), &catalog);
        book.press(BookButton::Nations(Nations::axis()), &catalog);
        book.press(BookButton::Nation(British), &catalog);
        let armies: HashSet<_> = catalog.list(&book.view).iter().map(|id| badge(catalog.army(*id).unwrap())).collect();
        assert_eq!(armies, HashSet::from(["WEHR", "OKW", "UKF"]), "{category:?}");
        assert!(book.is_on(BookButton::Nation(British)) && !book.is_on(BookButton::Nation(Soviet)));
    }
}

#[test]
fn the_search_finds_words_in_any_order_and_case() {
    assert!(matches_search("Panzer IV Command Tank", "tank pan"));
    assert!(matches_search("Conscripts", ""));
    assert!(!matches_search("Conscripts", "guards"));
    assert!(matches_search("MG 42 Team", "mg42") && matches_search("MG42 Team", "mg-42"));
    let catalog = Catalog::of(&ArmyStatsDb::defaults());
    let mut book = Encyclopedia::default();
    let name = catalog.units[3].unit.display_name.trim().to_string();
    (book.view.entry, book.view.scroll) = (Some(EntryId::Unit(7)), 2);
    for c in name.chars() {
        book.type_key(&if c == ' ' { Key::Space } else { Key::Character(c.to_string().into()) });
    }
    assert!(name.chars().count() <= SEARCH_CHARS);
    assert_eq!(book.view.search, name);
    assert_eq!((book.view.entry, book.view.scroll), (None, 0), "a new list starts at its top");
    let list = catalog.list(&book.view);
    assert_eq!(book.shown(&list), Some(EntryId::Unit(3)), "the exact name comes first");
    book.type_key(&Key::Backspace);
    assert!(book.view.search.chars().count() < name.chars().count());
    for _ in 0..100 {
        book.type_key(&Key::Character("m".into()));
    }
    assert_eq!(book.view.search.chars().count(), SEARCH_CHARS);
    assert!(catalog.list(&book.view).is_empty());
    book.press(BookButton::ClearSearch, &catalog);
    assert!(!catalog.list(&book.view).is_empty());
}

/// Issue #65: a search looks through all five armies and all four categories, whatever the
/// filters say.
#[test]
fn the_search_looks_everywhere() {
    for catalog in catalogs() {
        let mut book = Encyclopedia::default();
        book.press(BookButton::Nation(Faction::Soviet), &catalog);
        book.press(BookButton::Filter(RoleFilter::Tanks), &catalog);
        let hits = |search: &str| catalog.list(&View { search: search.into(), ..book.view.clone() });
        // "e" is in the name of something of every kind and army.
        let found: HashSet<_> =
            hits("e").into_iter().map(|id| (id.category().badge(), badge(catalog.army(id).unwrap()))).collect();
        assert_eq!(found.len(), Category::ALL.len() * ARMIES.len(), "{found:?}");
        for category in Category::ALL {
            for id in catalog.all(category) {
                assert!(hits(catalog.name(id)).contains(&id), "{}", catalog.name(id));
            }
        }
    }
}

#[test]
fn the_list_scrolls_no_further_than_its_end() {
    let mut book = Encyclopedia::default();
    book.scroll_by(LIST_ROWS as i32, LIST_ROWS + 4);
    assert_eq!(book.view.scroll, 4);
    book.scroll_by(-(LIST_ROWS as i32), LIST_ROWS + 4);
    assert_eq!(book.view.scroll, 0);
    book.scroll_by(LIST_ROWS as i32, 3);
    assert_eq!(book.view.scroll, 0);
}

/// Issue #64: a link opens the entry in its own list, and Back returns to where one was,
/// down to the loadout.
#[test]
fn back_retraces_the_links() {
    let catalog = Catalog::of(&ArmyStatsDb::defaults());
    let mut book = Encyclopedia::default();
    book.press(BookButton::Nation(Faction::Okw), &catalog);
    let first = catalog.list(&book.view)[1];
    book.press(BookButton::Entry(first), &catalog);
    book.press(BookButton::Load(Side::Shown, LoadChange::Vet(1)), &catalog);
    let start = book.view.clone();
    for id in [EntryId::Commander(0), catalog.commanders[0].ladder[2], EntryId::Upgrade(40)] {
        book.press(BookButton::Jump(id), &catalog);
        let list = catalog.list(&book.view);
        assert_eq!((book.shown(&list), book.view.category), (Some(id), id.category()));
        let row = list.iter().position(|e| *e == id).expect("it is in the list");
        assert!((book.view.scroll..book.view.scroll + book.rows()).contains(&row), "and in sight");
    }
    assert_eq!(book.history.len(), 3);
    book.press(BookButton::Back, &catalog);
    assert_eq!(book.view.entry, Some(catalog.commanders[0].ladder[2]));
    book.press(BookButton::Back, &catalog);
    book.press(BookButton::Back, &catalog);
    assert_eq!(book.view, start);
    book.press(BookButton::Back, &catalog);
    assert_eq!(book.view, start, "there is nothing before it");
    for _ in 0..HISTORY + 9 {
        book.press(BookButton::Jump(first), &catalog);
    }
    assert_eq!(book.history.len(), HISTORY);
}

// ------------------------------------------------------------------------- the calculator

/// Issue #67: a star opens the abilities of its rank, and its bonuses reach the numbers.
#[test]
fn a_star_lights_abilities_and_moves_the_numbers() {
    for catalog in catalogs() {
        let mut lit = 0;
        for unit in &catalog.units {
            for ability in unit.abilities.iter().filter(|a| (1..=unit.max_vet).contains(&a.vet_required)) {
                let at = |rank: u8| ability_state(unit, &Loadout { vet: rank, ..Loadout::default() }, ability);
                assert_eq!(at(ability.vet_required - 1), AbilityState::Vet(ability.vet_required));
                assert!(!matches!(at(ability.vet_required), AbilityState::Vet(_)), "{}", ability.display_name);
                lit += u32::from(at(ability.vet_required) == AbilityState::Ready);
            }
        }
        assert!(lit > 20, "{lit}");

        let conscripts = unit(&catalog, Faction::Soviet, CONSCRIPTS);
        let (green, veteran) = (fielded(&catalog, conscripts, &[]), fielded(&catalog, conscripts, &[LoadChange::Vet(3)]));
        let mut all = poz2_sim::VetRankModifiers::default();
        conscripts.unit.vet_ranks.iter().filter(|r| r.rank <= 3).for_each(|r| all.combine(r));
        assert!(!catalog.live || all.received_accuracy_mult < 1.0, "their ranks make them harder to hit");
        assert!(near(veteran.size, green.size * all.received_accuracy_mult));
        assert!(near(veteran.main.reload_secs, green.main.reload_secs * all.reload_mult));
        assert!(near(veteran.main.acc_near, green.main.acc_near * all.accuracy_mult));
        assert!(!catalog.live || dps_bands(&veteran, SOLDIER)[2] > dps_bands(&green, SOLDIER)[2] * 1.4, "and shoot better");
        let steps = vet_steps(conscripts, &Loadout { vet: 2, ..Loadout::default() });
        assert_eq!(steps.iter().map(|s| s.reached).collect::<Vec<_>>(), [true, true, false]);
    }
}

/// The Oberkommando has five ranks, the others three.
#[test]
fn only_the_okw_reaches_the_fifth_rank() {
    for catalog in catalogs() {
        for unit in catalog.units.iter().filter(|u| u.max_vet > 0) {
            let most = if unit.army == Faction::Okw { 5 } else { 3 };
            assert_eq!(unit.max_vet, most, "{}", unit.unit.display_name);
            assert_eq!(loaded(&catalog, unit, &[LoadChange::Vet(9)]).vet, most);
        }
    }
}

/// Issue #67: with the quad .50 the M5's bonuses for its machine gun and its passengers are
/// struck out with the reason, and those of the hull stay.
#[test]
fn the_quad_fifty_gets_none_of_the_half_tracks_gun_veterancy() {
    for (catalog, stats) in catalogs().iter().zip(databases()) {
        let m5 = unit(catalog, Faction::Soviet, M5);
        let quad = LoadChange::Upgrade(option_at(m5, "aa_gun_package"));
        let (bare, fitted) = (loaded(catalog, m5, &[]), loaded(catalog, m5, &[quad]));
        assert!(vet_steps(m5, &bare).iter().flat_map(|s| &s.gains).all(|g| g.lost.is_none()));
        let lost: Vec<Gain> = vet_steps(m5, &fitted).into_iter().flat_map(|s| s.gains).filter(|g| g.lost.is_some()).collect();
        assert!(lost.iter().all(|g| g.lost.as_ref().unwrap().contains("Quad")), "{lost:?}");

        let (green, top) = (fielded(catalog, m5, &[quad]), fielded(catalog, m5, &[quad, LoadChange::Vet(3)]));
        assert_eq!(green.main.weapon_stem, top.main.weapon_stem);
        assert_eq!(dps_bands(&green, SOLDIER), dps_bands(&top, SOLDIER), "the quad fires no faster");
        assert_ne!(green.main.damage, fielded(catalog, m5, &[]).main.damage, "it is another gun");
        if stats.rgds_loaded > 0 {
            assert!(!lost.is_empty(), "the retail ranks quicken the gun and widen the reinforcement");
            assert!(top.speed > green.speed && top.sight > green.sight, "the hull keeps its own");
            let (own, best) = (fielded(catalog, m5, &[]), fielded(catalog, m5, &[LoadChange::Vet(3)]));
            assert!(dps_bands(&best, SOLDIER)[0] > dps_bands(&own, SOLDIER)[0], "its own gun is quickened");
        }
        // The medics leave with the passengers.
        let medical = m5.abilities.iter().find(|a| a.display_name.contains("Medical")).unwrap();
        assert_eq!(ability_state(m5, &bare, medical), AbilityState::Ready);
        assert!(matches!(ability_state(m5, &fitted, medical), AbilityState::Barred(_)));
    }
}

#[test]
fn soldiers_fall_and_a_fifth_joins() {
    for catalog in catalogs() {
        let grenadiers = unit(&catalog, Faction::Wehrmacht, GRENADIERS);
        let full = fielded(&catalog, grenadiers, &[]);
        assert_eq!((full.models, full.max_models), (4, 4));
        let short = fielded(&catalog, grenadiers, &[LoadChange::FewerModels]);
        assert_eq!((short.models, short.max_models), (3, 4));
        assert!(near(short.squad_hp, full.squad_hp * 0.75));
        assert!(near(dps_bands(&short, SOLDIER)[0], dps_bands(&full, SOLDIER)[0] * 0.75), "three rifles fire");

        let leader = LoadChange::Upgrade(option_at(grenadiers, "veteran_squad_leader"));
        let five = fielded(&catalog, grenadiers, &[leader]);
        assert_eq!((five.models, five.max_models), (5, 5));
        assert!(near(five.squad_hp, five.hp_per_model * 5.0) && five.cost[1] > full.cost[1]);
        let four = fielded(&catalog, grenadiers, &[leader, LoadChange::FewerModels]);
        assert_eq!((four.models, four.max_models), (4, 5));
        let last = fielded(&catalog, grenadiers, &[LoadChange::FewerModels; 9]);
        assert_eq!(last.models, 1, "somebody is left");

        let conscripts = unit(&catalog, Faction::Soviet, CONSCRIPTS);
        let reserves = LoadChange::Upgrade(option_at(conscripts, "mobilize_reserves"));
        let seven = loaded(&catalog, conscripts, &[reserves]);
        assert_eq!(seven.max_models(conscripts, &catalog), 7);
        assert_eq!(seven.slots(conscripts).1, 0, "and no slot weapon");
    }
}

/// A native upgrade and what lies on the ground share the slots.
#[test]
fn slot_weapons_take_the_free_slots() {
    use LoadChange::{Pickup, Upgrade};
    for catalog in catalogs() {
        let grenadiers = unit(&catalog, Faction::Wehrmacht, GRENADIERS);
        let (bren, bazooka) = (pickup_at("Bren"), pickup_at("Bazooka"));
        let both = loaded(&catalog, grenadiers, &[Pickup(bren), Pickup(bazooka)]);
        assert_eq!(both.slots(grenadiers), (2, 2));
        assert_eq!((both.pickups[bren as usize], both.pickups[bazooka as usize]), (1, 1));
        let armed = field(&catalog, grenadiers, &both);
        let carried: Vec<(u32, &str)> = armed.arms.iter().map(|(n, w)| (*n, w.name.as_str())).collect();
        assert_eq!(carried[0].0, 2, "two keep their rifles: {carried:?}");
        assert!(carried.contains(&(1, "Bren")) && carried.contains(&(1, "Bazooka")), "{carried:?}");
        let tank = catalog.targets.tank.unwrap();
        assert!(dps_bands(&armed, tank)[0] > dps_bands(&fielded(&catalog, grenadiers, &[]), tank)[0]);

        // The slots are full: the machine gun has to wait.
        let lmg = option_at(grenadiers, "grenadier_mg42_lmg");
        assert_eq!(both.upgrade_barred(grenadiers, lmg as usize).as_deref(), Some("no free weapon slot"));
        assert_eq!(both.pickup_barred(grenadiers, pickup_at("PIAT") as usize, &catalog), Some("no free weapon slot"));
        assert_eq!(loaded(&catalog, grenadiers, &[Pickup(bren), Pickup(bazooka), Upgrade(lmg)]), both);
        let one = loaded(&catalog, grenadiers, &[Upgrade(lmg), Pickup(bazooka), Pickup(bren)]);
        assert_eq!((one.slots(grenadiers), one.pickups[bren as usize]), ((2, 2), 0));

        // Two of a kind, and a third click lets go of them.
        let two = loaded(&catalog, grenadiers, &[Pickup(bren), Pickup(bren)]);
        assert_eq!(two.pickups[bren as usize], 2);
        assert_eq!(loaded(&catalog, grenadiers, &[Pickup(bren); 3]), Loadout::default());

        // A tank picks up nothing.
        let m5 = unit(&catalog, Faction::Soviet, M5);
        assert_eq!(loaded(&catalog, m5, &[Pickup(bren)]), Loadout::default());
    }
}

/// Whatever is clicked, a unit holds no more than its slots and its numbers stay numbers.
#[test]
fn no_click_breaks_a_card() {
    for catalog in catalogs() {
        for unit in &catalog.units {
            let mut load = Loadout::default();
            let clicks = (0..unit.options.len() as u8)
                .map(LoadChange::Upgrade)
                .chain((0..PICKUPS.len() as u8).map(LoadChange::Pickup))
                .chain([LoadChange::Vet(5), LoadChange::MoreMerged, LoadChange::FewerModels, LoadChange::MoreMerged])
                .chain((0..unit.options.len() as u8).map(LoadChange::Upgrade))
                .chain([LoadChange::Vet(0)]);
            for click in clicks {
                load.change(click, unit, &catalog);
                let name = &unit.unit.display_name;
                let it = field(&catalog, unit, &load);
                assert!(it.models >= 1 && it.models <= it.max_models && u32::from(load.merged) < it.models, "{name}");
                assert!(it.squad_hp > 0.0 && it.size > 0.0 && it.speed >= 0.0, "{name}: {click:?}");
                assert!(dps_bands(&it, SOLDIER).iter().all(|d| d.is_finite() && *d >= 0.0), "{name}: {click:?}");
                let (held, all) = load.slots(unit);
                assert!(load.pickups.iter().all(|n| *n == 0) || held <= all, "{name}: {held} of {all}");
            }
        }
    }
}

/// An MG 42 at 5 of 6 taken over by Shock Troops: their bodies, its fire.
#[test]
fn shock_troops_man_an_mg42() {
    for catalog in catalogs() {
        let (gun, shock) = (unit(&catalog, Faction::Wehrmacht, MG42), unit(&catalog, Faction::Soviet, SHOCK_TROOPS));
        let EntryId::Unit(at) = unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS) else { unreachable!() };
        let crew = [LoadChange::CrewArmy(Some(Faction::Soviet)), LoadChange::Crew(at), LoadChange::FewerModels];
        let (own, manned) = (fielded(&catalog, gun, &[]), fielded(&catalog, gun, &crew));
        assert_eq!((manned.models, manned.max_models), (5, 6));
        assert!(near(manned.hp_per_model, shock.unit.hp_per_model) && near(manned.squad_hp, shock.unit.hp_per_model * 5.0));
        assert_eq!(manned.armor, (shock.unit.armor_front, shock.unit.armor_rear));
        assert!(manned.armor.0 > own.armor.0 && near(manned.size, shock.unit.target_size));
        assert_eq!(dps_bands(&manned, SOLDIER), dps_bands(&own, SOLDIER), "the gun is the same");
        assert!(manned.notes.iter().any(|n| n.contains("Shock Troops")));
        let back = [&crew[..], &[LoadChange::CrewArmy(None)]].concat();
        assert_eq!(loaded(&catalog, gun, &back).crew, None);

        // Only a team weapon can change hands, and only foot soldiers take it over.
        let grenadiers = unit(&catalog, Faction::Wehrmacht, GRENADIERS);
        assert_eq!(loaded(&catalog, grenadiers, &crew[..2]), Loadout::default());
        let EntryId::Unit(m5) = unit_id(&catalog, Faction::Soviet, M5) else { unreachable!() };
        assert_eq!(loaded(&catalog, gun, &[LoadChange::Crew(m5)]).crew, None);
    }
}

/// Conscripts merge into Soviet squads and nobody else's, and leave them their weapons.
#[test]
fn conscripts_merge_into_soviet_squads_only() {
    for catalog in catalogs() {
        for unit in &catalog.units {
            let load = loaded(&catalog, unit, &[LoadChange::MoreMerged]);
            let can = load.merges(unit, &catalog);
            assert_eq!(load.merged > 0, can, "{}", unit.unit.display_name);
            if can {
                assert_eq!(unit.army, Faction::Soviet);
                assert!(!unit.unit.role.is_vehicle() && !unit.unit.retail_squad.contains("conscript"));
            }
        }
        let shock = unit(&catalog, Faction::Soviet, SHOCK_TROOPS);
        let (own, mixed) = (fielded(&catalog, shock, &[]), fielded(&catalog, shock, &[LoadChange::MoreMerged; 3]));
        assert_eq!(mixed.models, own.models);
        assert!(mixed.armor.0 < own.armor.0, "three of six wear no armor");
        assert!(near(mixed.squad_hp, shock.unit.hp_per_model * 3.0 + catalog.conscript_hp * 3.0));
        assert_eq!(dps_bands(&mixed, SOLDIER), dps_bands(&own, SOLDIER), "they fire the squad's weapons");
        let most = loaded(&catalog, shock, &[LoadChange::MoreMerged; 20]);
        assert_eq!(u32::from(most.merged), shock.unit.models - 1);
        let fewer = loaded(&catalog, shock, &[[LoadChange::MoreMerged; 5], [LoadChange::FewerModels; 5]].concat());
        assert_eq!(fewer.merged, 0, "the last one standing is a Shock Trooper");
    }
}

// ------------------------------------------------------------------------- the comparison

#[test]
fn the_comparison_knows_the_better_side() {
    for catalog in catalogs() {
        let (left, right) = (unit(&catalog, Faction::Soviet, SHOCK_TROOPS), unit(&catalog, Faction::Wehrmacht, GRENADIERS));
        let row = |left: &Fielded, right: &Fielded, label: &str| {
            let rows = stat_rows(left, right, &catalog.targets);
            rows.into_iter().find(|r| r.label == label).unwrap_or_else(|| panic!("{label}"))
        };
        let (shock, grens) = (fielded(&catalog, left, &[]), fielded(&catalog, right, &[]));
        let armor = row(&shock, &grens, "ARMOR FRONT / REAR");
        assert!(armor.better == Some(Side::Pinned) && armor.delta.starts_with('-'), "{armor:?}");
        let cost = row(&shock, &grens, "COST, MANPOWER");
        assert_eq!(cost.better, Some(Side::Shown), "the cheaper one: {cost:?}");
        // Each side's own loadout counts.
        let strong = fielded(&catalog, right, &[LoadChange::Vet(3), LoadChange::Upgrade(option_at(right, "grenadier_mg42_lmg"))]);
        assert_eq!(row(&grens, &strong, "DPS FAR, INFANTRY").better, Some(Side::Shown));
        assert_eq!(row(&grens, &strong, "COST, MUNITIONS").better, Some(Side::Pinned));
        let small = Fielded { size: grens.size * 0.8, ..grens.clone() };
        assert_eq!(row(&grens, &small, "TARGET SIZE").better, Some(Side::Shown), "smaller is better");
        for same in stat_rows(&grens, &grens, &catalog.targets) {
            assert_eq!((same.better, same.delta.as_str()), (None, "="), "{}", same.label);
        }
        let labels: Vec<_> = stat_rows(&grens, &shock, &catalog.targets).iter().map(|r| r.label).collect();
        for part in ["COST", "POPULATION", "HP", "ARMOR", "SPEED", "SIGHT", "RANGE", "NEAR", "MID", "FAR", "PENETRATION"] {
            assert!(labels.iter().any(|l| l.contains(part)), "{part}");
        }
    }
}

// ----------------------------------------------------------------------------- the window

fn book_app(w: f32, h: f32, stats: ArmyStatsDb) -> App {
    let mut app = ui_app(w, h);
    let mut world = poz2_sim::SimWorld::from_map_with_stats(crate::fog::tests::flat_map(), stats, 1);
    world.squads.clear();
    app.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(world))
        .insert_resource(LobbyState::new(Vec::new(), "maps/test.sgb", true))
        .add_plugins(EncyclopediaPlugin);
    settle(&mut app);
    app
}

fn settle(app: &mut App) {
    for _ in 0..5 {
        app.update();
    }
}

fn turn_to(app: &mut App, change: impl FnOnce(&mut Encyclopedia)) {
    change(&mut app.world_mut().resource_mut::<Encyclopedia>());
    settle(app);
}

/// The page of `id` as the list opens it.
fn show(app: &mut App, id: EntryId, load: Loadout) {
    turn_to(app, |b| {
        b.open = true;
        b.view = View { category: id.category(), entry: Some(id), load, ..View::default() };
    });
}

fn on_screen(app: &mut App) -> bool {
    let body = with::<BookBody>(app)[0];
    rect_of(app.world(), body).is_some()
}

fn find_button(app: &mut App, want: BookButton) -> Option<Entity> {
    let of_page = with::<BookButton>(app).into_iter().find(|e| app.world().get::<BookButton>(*e) == Some(&want));
    of_page.or_else(|| with::<CardButton>(app).into_iter().find(|e| app.world().get::<CardButton>(*e) == Some(&CardButton(want))))
}

fn click(app: &mut App, want: BookButton) {
    let found = find_button(app, want).unwrap_or_else(|| panic!("no {want:?}"));
    assert!(rect_of(app.world(), found).is_some(), "{want:?} is on screen");
    app.world_mut().entity_mut(found).insert(Interaction::Pressed);
    app.world_mut().run_schedule(Update);
    if let Ok(mut button) = app.world_mut().get_entity_mut(found) {
        button.insert(Interaction::None);
    }
    settle(app);
}

fn type_text(app: &mut App, words: &str) {
    turn_to(app, |b| {
        for c in words.chars() {
            b.type_key(&if c == ' ' { Key::Space } else { Key::Character(c.to_string().into()) });
        }
    });
}

fn lines(app: &mut App) -> Vec<String> {
    let texts = with::<Text>(app).into_iter().filter(|e| rect_of(app.world(), *e).is_some()).collect::<Vec<_>>();
    texts.into_iter().map(|e| app.world().get::<Text>(e).unwrap().0.clone()).collect()
}

fn under(app: &App, mut e: Entity, top: Entity) -> bool {
    while let Some(parent) = app.world().get::<Parent>(e).map(|p| p.get()) {
        if parent == top {
            return true;
        }
        e = parent;
    }
    false
}

/// Everything stays inside the window (the card's own lines inside the card, however far it
/// scrolls), no caption is cut and no button lies on another.
fn check_page(app: &mut App, w: f32, h: f32, what: &str) {
    let k = app.world().resource::<UiScale>().0;
    let body = with::<BookBody>(app)[0];
    let page = rect_of(app.world(), body).expect("the window shows");
    assert!(page.min.x >= 0.0 && page.min.y >= 0.0 && page.max.x <= w / k && page.max.y <= h / k, "{what}: {page:?}");
    let card = with::<DetailCard>(app)[0];
    let sheet = rect_of(app.world(), card).expect("the card shows");
    assert!(page.contains(sheet.min) && page.contains(sheet.max), "{what}: {sheet:?} leaves {page:?}");
    let holds = |app: &App, e: Entity, rect: Rect| {
        if under(app, e, card) {
            rect.min.x >= sheet.min.x && rect.max.x <= sheet.max.x && rect.min.y >= sheet.min.y - 1.0
        } else {
            page.contains(rect.min) && page.contains(rect.max)
        }
    };
    let mut boxes: [Vec<Rect>; 2] = Default::default();
    for e in with::<Button>(app) {
        let Some(rect) = rect_of(app.world(), e) else { continue };
        assert!(holds(app, e, rect), "{what}: {rect:?} leaves {page:?}");
        let boxes = &mut boxes[usize::from(under(app, e, card))];
        assert!(boxes.iter().all(|b| !overlap(*b, rect)), "{what}: {rect:?} on another button");
        boxes.push(rect);
    }
    let mut words: [Vec<Rect>; 2] = Default::default();
    for e in with::<Text>(app) {
        let Some(rect) = rect_of(app.world(), e) else { continue };
        let line = &app.world().get::<Text>(e).unwrap().0;
        assert!(holds(app, e, rect), "{what}: {line:?} {rect:?} leaves {page:?}");
        let words = &mut words[usize::from(under(app, e, card))];
        if !line.trim().is_empty() {
            let inner = Rect::from_center_half_size(rect.center(), (rect.half_size() - 1.0).max(Vec2::ZERO));
            assert!(words.iter().all(|other| !overlap(*other, inner)), "{what}: {line:?} is written over another line");
            words.push(inner);
        }
    }
    assert_eq!(cut_texts(app), Vec::<String>::new(), "{what}");
    assert_eq!(flat_boxes(app), Vec::<String>::new(), "{what}");
}

const SCREENS: [(f32, f32); 4] = [(1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (3840.0, 2160.0)];

#[test]
fn the_longest_pages_fit_every_window() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let longest = |category: Category, army: Faction| {
            let weigh = |id: &EntryId| match (catalog.unit(*id), catalog.commander(*id), catalog.article(*id)) {
                (Some(u), ..) => u.options.len() * 3 + u.abilities.len() * 2 + card_of(&catalog, u).brief.len().min(190) / 40,
                (_, Some(c), _) => c.ladder.iter().map(|a| catalog.article(*a).unwrap().brief.chars().count().min(260)).sum(),
                (.., Some(a)) => a.brief.len() / 40 + a.lines.len() * 2 + a.links.iter().map(|l| l.1.len()).sum::<usize>(),
                _ => 0,
            };
            catalog.all(category).filter(|id| catalog.army(*id) == Some(army)).max_by_key(weigh).unwrap()
        };
        for (w, h) in SCREENS {
            let mut app = book_app(w, h, stats.clone());
            assert!(!on_screen(&mut app));
            for (army, label) in ARMIES {
                for category in Category::ALL {
                    let id = longest(category, army);
                    show(&mut app, id, Loadout { vet: 3, ..Loadout::default() });
                    check_page(&mut app, w, h, &format!("{w}x{h} {label} {} live: {}", catalog.name(id), catalog.live));
                }
            }
            // A team weapon under a new crew, a search, and two units side by side.
            let gun = unit_id(&catalog, Faction::Wehrmacht, MG42);
            let EntryId::Unit(shock) = unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS) else { unreachable!() };
            show(&mut app, gun, Loadout { crew_army: Some(Faction::Soviet), crew: Some(shock), ..Loadout::default() });
            check_page(&mut app, w, h, &format!("{w}x{h} crew"));
            turn_to(&mut app, |b| b.pinned = Some((longest(Category::Units, Faction::Soviet), Loadout::default())));
            check_page(&mut app, w, h, &format!("{w}x{h} comparison"));
            turn_to(&mut app, |b| (b.pinned, b.view) = (None, View { search: "barrage".into(), ..View::default() }));
            check_page(&mut app, w, h, &format!("{w}x{h} search"));
        }
    }
}

/// Every single card: no caption is cut, whatever the unit, commander, ability or upgrade is
/// called.
#[test]
fn no_caption_of_any_entry_is_cut() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let mut app = book_app(1920.0, 1080.0, stats);
        for id in Category::ALL.into_iter().flat_map(|c| catalog.all(c)) {
            show(&mut app, id, Loadout::default());
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{}", catalog.name(id));
        }
    }
}

/// Over a War Room or a search it is a smaller window, everything in it in its place, and a
/// card too long for it can be read by turning the wheel over it. The screen behind stays
/// lit, and Escape closes the book alone.
#[test]
fn it_floats_over_a_search() {
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    for (w, h) in SCREENS {
        let mut app = book_app(w, h, stats.clone());
        let mut online = OnlineState::default();
        online.automatch_open = true;
        app.insert_resource(online);
        app.world_mut().spawn((Button, BookButton::Open, Node { width: Val::Px(9.0), height: Val::Px(9.0), ..default() }));
        settle(&mut app);
        click(&mut app, BookButton::Open);
        assert!(app.world().resource::<Encyclopedia>().floats());
        let body = with::<BookBody>(&mut app)[0];
        let body = rect_of(app.world(), body).unwrap();
        let k = app.world().resource::<UiScale>().0;
        assert!(body.width() * body.height() < 0.62 * (w / k) * (h / k), "{w}x{h}: {body:?} leaves the War Room in view");
        let screen = with::<BookScreen>(&mut app)[0];
        assert_eq!(app.world().get::<BackgroundColor>(screen).unwrap().0, Color::NONE);
        assert_eq!(app.world().get::<FocusPolicy>(screen), Some(&FocusPolicy::Pass));
        for category in Category::ALL {
            show(&mut app, catalog.all(category).next().unwrap(), Loadout::default());
            let (page, card) = (with::<BookSlate>(&mut app)[0], with::<DetailCard>(&mut app)[0]);
            let (page, sheet) = (rect_of(app.world(), page).unwrap(), rect_of(app.world(), card).unwrap());
            assert!(page.contains(sheet.min) && page.contains(sheet.max), "{w}x{h}: {sheet:?}");
            for e in with::<Button>(&mut app) {
                let Some(rect) = rect_of(app.world(), e).filter(|r| r.width() > 10.0) else { continue };
                let holds = if under(&app, e, card) {
                    rect.min.x >= sheet.min.x && rect.max.x <= sheet.max.x
                } else {
                    page.contains(rect.min) && page.contains(rect.max)
                };
                assert!(holds, "{w}x{h} {category:?}: {rect:?} in {page:?}");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h} {category:?}");
        }
        show(&mut app, unit_id(&catalog, Faction::Wehrmacht, GRENADIERS), Loadout::default());
        let scroll = app.world().resource::<Encyclopedia>().view.scroll;
        let card = with::<DetailCard>(&mut app)[0];
        app.world_mut().entity_mut(card).insert(Interaction::Hovered);
        app.world_mut().send_event(MouseWheel {
            unit: bevy::input::mouse::MouseScrollUnit::Line,
            x: 0.0,
            y: -1.0,
            window: Entity::PLACEHOLDER,
        });
        app.world_mut().run_schedule(Update);
        assert_eq!(app.world().resource::<Encyclopedia>().view.scroll, scroll, "the list stays");
        assert_eq!(app.world().get::<ScrollPosition>(card).unwrap().offset_y, CARD_NOTCH);
        // A click on the calculator does not throw the reader back to the top.
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::Vet(2)));
        let card = with::<DetailCard>(&mut app)[0];
        assert_eq!(app.world().get::<ScrollPosition>(card).unwrap().offset_y, CARD_NOTCH);
        crate::observer_hud::tests::press(&mut app, &[KeyCode::Escape]);
        assert!(!on_screen(&mut app) && app.world().resource::<OnlineState>().automatch_open);
        // From the bare menu it is the whole window.
        app.insert_resource(OnlineState::default());
        click(&mut app, BookButton::Open);
        assert!(on_screen(&mut app) && !app.world().resource::<Encyclopedia>().floats());
    }
}

/// The steel plates have a bright centre seam: stretched behind the unit card it was a
/// white stripe down the text. The riveted frame stays, round a plain dark slate.
#[test]
fn no_steel_plate_lies_behind_the_page() {
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)] {
        let mut app = book_app(w, h, stats.clone());
        for category in Category::ALL {
            show(&mut app, catalog.all(category).next().unwrap(), Loadout::default());
            let (body, slate, card) =
                (with::<BookBody>(&mut app)[0], with::<BookSlate>(&mut app)[0], with::<DetailCard>(&mut app)[0]);
            assert_eq!(plate_of(&app, body), Some(Plate::Window), "the riveted frame");
            let rect = |app: &App, e| rect_of(app.world(), e).expect("on screen");
            let (frame, sheet) = (rect(&app, body), rect(&app, slate));
            for gap in [sheet.min - frame.min, frame.max - sheet.max] {
                assert!(gap.min_element() >= BOOK_FRAME_PX, "{w}x{h}: the frame shows on every side: {gap}");
            }
            for (what, e) in [("the slate", slate), ("the card", card)] {
                let world = app.world();
                assert!(world.get::<NoChrome>(e).is_some() && world.get::<ImageNode>(e).is_none(), "{what}");
                let fill = world.get::<BackgroundColor>(e).unwrap().0.to_srgba();
                assert!(fill.red.max(fill.green).max(fill.blue) < 0.2, "{what} is dark: {fill:?}");
            }
            let fill = app.world().get::<BackgroundColor>(slate).unwrap().0;
            assert!(fill.alpha() > 0.95, "the slate hides the seam");
            // Whatever text there is, no large plate lies between it and the slate.
            for text in with::<Text>(&mut app) {
                let mut up = app.world().get::<Parent>(text).map(|p| p.get());
                while let Some(e) = up.filter(|e| *e != body) {
                    assert!(!matches!(plate_of(&app, e), Some(Plate::Window | Plate::Panel)), "{w}x{h} {category:?}");
                    up = app.world().get::<Parent>(e).map(|p| p.get());
                }
            }
        }
    }
}

#[test]
fn it_is_browsed_with_clicks() {
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    let mut app = book_app(1920.0, 1080.0, stats);
    turn_to(&mut app, |b| b.open = true);
    assert!(lines(&mut app).iter().any(|l| l.contains("offline estimates")), "it says where the numbers are from");

    // Several nations at once: each row says whose it is, and the chips are lit.
    click(&mut app, BookButton::Nation(Faction::Okw));
    assert!(!lines(&mut app).iter().any(|l| l == "WEHR"), "one nation needs no badge");
    click(&mut app, BookButton::Nation(Faction::Wehrmacht));
    let shown = lines(&mut app);
    assert!(shown.iter().filter(|l| *l == "WEHR" || *l == "OKW").count() >= LIST_ROWS);
    for (army, lit) in [(Faction::Okw, true), (Faction::Wehrmacht, true), (Faction::Soviet, false)] {
        let chip = find_button(&mut app, BookButton::Nation(army)).unwrap();
        assert_eq!(app.world().get::<Look>(chip).unwrap().1 == GO_EDGE, lit, "{army:?}");
    }
    assert!(app.world().resource::<Encyclopedia>().is_on(BookButton::Nations(Nations::axis())));

    click(&mut app, BookButton::Filter(RoleFilter::Tanks));
    let book = app.world().resource::<Encyclopedia>().clone();
    let tanks = catalog.list(&book.view);
    assert!(!tanks.is_empty() && tanks.iter().all(|id| catalog.unit(*id).unwrap().unit.role.is_vehicle()));
    let pick = tanks[tanks.len().min(LIST_ROWS) - 1];
    click(&mut app, BookButton::Entry(pick));
    assert!(lines(&mut app).iter().filter(|l| *l == catalog.name(pick)).count() >= 2, "in the list and on the card");
    click(&mut app, BookButton::Close);
    assert!(!on_screen(&mut app));
}

/// Issue #64: from a commander to an ability to the unit it calls, and back again.
#[test]
fn a_commanders_abilities_are_links_and_back_returns() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let mut app = book_app(1920.0, 1080.0, stats);
        let fields = |a: &EntryId| links_of(catalog.article(*a).unwrap(), "UNITS IT FIELDS").first().copied();
        let (at, call, fielded) = catalog
            .commanders
            .iter()
            .enumerate()
            .find_map(|(at, c)| c.ladder.iter().find_map(|a| Some((at, *a, fields(a)?))))
            .unwrap();
        let commander = EntryId::Commander(at as u16);
        turn_to(&mut app, |b| b.open = true);
        click(&mut app, BookButton::Category(Category::Commanders));
        click(&mut app, BookButton::Nations(Nations::ALL));
        show(&mut app, commander, Loadout::default());
        assert!(lines(&mut app).iter().any(|l| l == "COMMAND POINT LADDER"));
        assert!(find_button(&mut app, BookButton::Back).is_none(), "nothing to go back to");
        for ability in &catalog.commanders[at].ladder {
            assert!(find_button(&mut app, BookButton::Jump(*ability)).is_some(), "{}", catalog.name(*ability));
        }
        click(&mut app, BookButton::Jump(call));
        assert_eq!(app.world().resource::<Encyclopedia>().view.category, Category::Abilities);
        assert!(lines(&mut app).iter().any(|l| l == "COMMANDERS WHO HAVE IT"));
        click(&mut app, BookButton::Jump(fielded));
        assert_eq!(app.world().resource::<Encyclopedia>().view.category, Category::Units);
        assert!(lines(&mut app).iter().any(|l| l == "CALLED IN BY"));
        click(&mut app, BookButton::Back);
        assert_eq!(app.world().resource::<Encyclopedia>().view.entry, Some(call));
        click(&mut app, BookButton::Back);
        assert_eq!(app.world().resource::<Encyclopedia>().view.entry, Some(commander));
        // Straight from the commander's page to the unit, too.
        click(&mut app, BookButton::Jump(fielded));
        assert_eq!(app.world().resource::<Encyclopedia>().view.entry, Some(fielded));
    }
}

/// Issue #65: the search field is at the top right, over every filter, and each hit says what
/// it is and whose.
#[test]
fn the_search_field_is_at_the_top_right() {
    let mut app = book_app(1920.0, 1080.0, ArmyStatsDb::defaults());
    turn_to(&mut app, |b| b.open = true);
    let place = |app: &mut App, find: &dyn Fn(&str) -> bool| {
        let texts = with::<Text>(app);
        let hit = texts.into_iter().find(|e| find(&app.world().get::<Text>(*e).unwrap().0)).expect("the line");
        rect_of(app.world(), hit).unwrap()
    };
    let field = place(&mut app, &|l| l == "Search all units, commanders, abilities, upgrades...");
    let body = with::<BookBody>(&mut app)[0];
    let body = rect_of(app.world(), body).unwrap();
    assert!(field.min.x > body.center().x && field.max.y < body.min.y + 80.0, "{field:?} in {body:?}");
    for chip in [BookButton::Category(Category::Units), BookButton::Nation(Faction::Soviet), BookButton::Filter(RoleFilter::All)] {
        let chip = find_button(&mut app, chip).unwrap();
        assert!(rect_of(app.world(), chip).unwrap().min.y > field.max.y, "the filters are below it");
    }

    click(&mut app, BookButton::Nation(Faction::Soviet));
    type_text(&mut app, "mg42");
    let shown = lines(&mut app);
    assert!(shown.iter().any(|l| l == "mg42_"));
    for badge in ["UNIT", "UPGRADE", "WEHR"] {
        assert!(shown.iter().any(|l| l == badge), "{badge}");
    }
    let chip = find_button(&mut app, BookButton::Nation(Faction::Soviet)).unwrap();
    assert_ne!(app.world().get::<Look>(chip).unwrap().1, GO_EDGE, "no filter holds during a search");
    click(&mut app, BookButton::ClearSearch);
    let view = &app.world().resource::<Encyclopedia>().view;
    assert!(!view.searches() && view.nations == Nations::only(Faction::Soviet), "the filters are still there");
}

/// Issue #65 and #67: two units of different armies, each with its own loadout.
#[test]
fn two_units_are_compared_side_by_side() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let (grens, shock) =
            (unit_id(&catalog, Faction::Wehrmacht, GRENADIERS), unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS));
        let mut app = book_app(1920.0, 1080.0, stats);
        show(&mut app, grens, Loadout::default());
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::Vet(2)));
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::FewerModels));
        click(&mut app, BookButton::Pin);
        assert_eq!(app.world().resource::<Encyclopedia>().pinned.unwrap().0, grens);
        // The other one comes from the search.
        type_text(&mut app, "shock troops");
        click(&mut app, BookButton::Entry(shock));
        let shown = lines(&mut app);
        for name in [catalog.name(grens), catalog.name(shock), "SQUAD HP", "PENETRATION FAR"] {
            assert!(shown.iter().any(|l| l == name), "{name}");
        }
        assert_eq!(shown.iter().filter(|l| *l == "LOADOUT").count(), 2);
        assert!(shown.iter().any(|l| l == "3/4"), "the pinned side kept its loadout");

        // Each side is fitted out on its own.
        click(&mut app, BookButton::Load(Side::Pinned, LoadChange::Vet(3)));
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::MoreMerged));
        let book = app.world().resource::<Encyclopedia>().clone();
        let (id, held) = book.pinned.unwrap();
        assert_eq!((id, held.vet, held.fallen), (grens, 3, 1));
        assert_eq!((book.view.load.vet, book.view.load.merged), (0, 1));

        // The better figure is green and the other red.
        let armor = with::<Text>(&mut app).into_iter().filter(|e| {
            let line = &app.world().get::<Text>(*e).unwrap().0;
            *line == number(catalog.unit(grens).unwrap().unit.armor_front)
        });
        let reds = armor.filter(|e| app.world().get::<TextColor>(*e).unwrap().0.to_srgba().red > 0.9).count();
        assert!(reds > 0, "Grenadiers have the thinner coat");

        click(&mut app, BookButton::Swap);
        let book = app.world().resource::<Encyclopedia>().clone();
        assert_eq!((book.pinned.unwrap().0, book.view.entry), (shock, Some(grens)));
        assert_eq!((book.pinned.unwrap().1.merged, book.view.load.vet), (1, 3));
        click(&mut app, BookButton::Unpin);
        assert_eq!(lines(&mut app).iter().filter(|l| *l == "LOADOUT").count(), 1);
    }
}

/// Issue #67 on the page: the stars, the ticks and the greyed-out bonuses.
#[test]
fn the_calculator_is_worked_with_clicks() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let mut app = book_app(1920.0, 1080.0, stats);
        let m5 = unit_id(&catalog, Faction::Soviet, M5);
        show(&mut app, m5, Loadout::default());
        let entry = catalog.unit(m5).unwrap();
        assert!(entry.abilities.iter().any(|a| a.vet_required == 1));
        assert!(lines(&mut app).iter().any(|l| l == "Vet 1"), "Overdrive waits for its star");
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::Vet(1)));
        assert!(!lines(&mut app).iter().any(|l| l == "Vet 1"));
        let quad = option_at(entry, "aa_gun_package");
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::Upgrade(quad)));
        let shown = lines(&mut app);
        assert!(shown.iter().any(|l| l == "X"), "the box is ticked");
        assert!(shown.iter().any(|l| l.contains("not with the Quad")), "the medics are gone");
        if catalog.live {
            assert!(shown.iter().any(|l| l.contains(": not for the Quad")), "{shown:?}");
        }
        // Nothing to merge, no crew to change and nothing to pick up on a half-track.
        for none in ["MERGED CONSCRIPTS", "CREW", "WEAPON SLOTS"] {
            assert!(!shown.iter().any(|l| l == none), "{none}");
        }
        show(&mut app, unit_id(&catalog, Faction::Wehrmacht, GRENADIERS), Loadout::default());
        for pickup in ["Bren", "Bazooka"] {
            click(&mut app, BookButton::Load(Side::Shown, LoadChange::Pickup(pickup_at(pickup))));
        }
        let shown = lines(&mut app);
        assert!(shown.iter().any(|l| l == "2/2") && !shown.iter().any(|l| l == "MERGED CONSCRIPTS"));
        assert!(shown.iter().any(|l| l == "no free weapon slot"));
        show(&mut app, unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS), Loadout::default());
        assert!(lines(&mut app).iter().any(|l| l == "MERGED CONSCRIPTS"));
        show(&mut app, unit_id(&catalog, Faction::Wehrmacht, MG42), Loadout::default());
        assert!(lines(&mut app).iter().any(|l| l == "CREW"));
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::CrewArmy(Some(Faction::Soviet))));
        let EntryId::Unit(shock) = unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS) else { unreachable!() };
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::Crew(shock)));
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::FewerModels));
        assert!(lines(&mut app).iter().any(|l| l == "5/6"));
    }
}

/// The longest bar is the most damage, and the others are to its scale.
#[test]
fn the_bars_are_to_scale() {
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    let mut app = book_app(1920.0, 1080.0, stats);
    let at = catalog.units.iter().position(|u| card_of(&catalog, u).area.is_none()).unwrap();
    show(&mut app, EntryId::Unit(at as u16), Loadout::default());
    let dps: Vec<f32> = card_of(&catalog, &catalog.units[at]).dps.iter().flat_map(|g| g.dps).collect();
    let most = dps.iter().copied().fold(0.0, f32::max);
    let mut bars = app.world_mut().query_filtered::<&Node, With<DpsBar>>();
    let widths: Vec<Val> = bars.iter(app.world()).map(|n| n.width).collect();
    assert_eq!(widths.len(), dps.len());
    for want in dps {
        let near = |v: &Val| matches!(v, Val::Percent(p) if (p - want / most * 100.0).abs() < 0.01);
        assert!(widths.iter().any(near), "{want} of {most}: {widths:?}");
    }
}

#[test]
fn it_opens_from_the_menu_only_and_makes_way_for_a_match() {
    let mut app = book_app(1920.0, 1080.0, ArmyStatsDb::defaults());
    // The menu's own button, without the rest of the menu.
    app.world_mut().spawn((Button, BookButton::Open, Node { width: Val::Px(9.0), height: Val::Px(9.0), ..default() }));
    settle(&mut app);
    click(&mut app, BookButton::Open);
    assert!(on_screen(&mut app) && app.world().resource::<Shelf>().0.is_some());
    app.world_mut().resource_mut::<LobbyState>().open = false;
    settle(&mut app);
    assert!(!on_screen(&mut app), "a match has started");
    assert!(app.world().resource::<Shelf>().0.is_none(), "and holds on to nothing");
    click(&mut app, BookButton::Open);
    assert!(!on_screen(&mut app));

    app.world_mut().resource_mut::<LobbyState>().open = true;
    settle(&mut app);
    click(&mut app, BookButton::Open);
    assert!(on_screen(&mut app));
    crate::observer_hud::tests::press(&mut app, &[KeyCode::Escape]);
    assert!(!on_screen(&mut app));
}

#[test]
fn typing_searches_only_while_it_is_open() {
    let mut app = book_app(1920.0, 1080.0, ArmyStatsDb::defaults());
    crate::observer_hud::tests::press(&mut app, &[KeyCode::KeyX]);
    assert_eq!(app.world().resource::<Encyclopedia>().view.search, "");
    turn_to(&mut app, |b| b.open = true);
    crate::observer_hud::tests::press(&mut app, &[KeyCode::KeyX]);
    assert_eq!(app.world().resource::<Encyclopedia>().view.search, "x");
}
