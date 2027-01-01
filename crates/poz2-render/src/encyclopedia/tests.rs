use std::collections::HashSet;
use std::sync::LazyLock;

use poz2_sim::combat::weapon_cycle::{fielded_band_distance, fielded_cyclic_dps, fielded_dps_against};
use poz2_sim::field_manual::{SOLDIER, army_units, median};
use poz2_sim::penetration_ratio;
use poz2_sim::stats::{ArmyStatsDb, WeaponStats};

use super::catalog::{ArticleKind, CommanderEntry, UnitEntry};
use super::compare::stat_rows;
use super::loadout::*;
use super::search::Search;
use super::unit_card::{UnitCard, dps_bands, unit_card};
use super::*;
use crate::lobby::GO_EDGE;
use crate::ui_theme::{UiTheme, UiThemeId};
use crate::ui_chrome::{NoChrome, Plate};
use crate::ui_button::{Button, Interaction};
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

/// The entry on top of the list.
fn catalog_first(app: &mut App) -> EntryId {
    let world = app.world();
    world.resource::<Shelf>().0.as_ref().unwrap().list(&world.resource::<Encyclopedia>().view)[0]
}

/// Whether every word of `search` is in `name` as it is spelled.
fn matches_search(name: &str, search: &str) -> bool {
    Search::of(search).is_in(name)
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

/// The website's encyclopedia (#157) says of a unit what this one does: at every rank, behind every
/// cover and with any number of soldiers left.
#[test]
fn the_website_and_the_game_say_the_same() {
    use poz2_sim::field_manual::{Stance, Targets, sheet};
    for stats in databases() {
        let (catalog, targets) = (Catalog::of(&stats), Targets::of(&stats));
        let mut tried = 0;
        for entry in &catalog.units {
            let bp = &entry.unit;
            for (vet, cover, fallen) in (0..=entry.max_vet)
                .flat_map(|vet| Cover::ALL.map(|cover| (vet, cover)))
                .flat_map(|(vet, cover)| (0..bp.models as u8).map(move |fallen| (vet, cover, fallen)))
            {
                let mut load = Loadout { vet, cover, fallen, ..Loadout::default() };
                load.settle(entry, &catalog);
                let game = field(&catalog, entry, &load);
                let web = sheet(&stats, &targets, entry.army, bp, Stance { vet, cover: load.duellist(entry, &catalog).cover, fallen: u32::from(fallen) });
                let figures = |models, hp, squad_hp, (front, rear), size, taken, speed, sight, halted: Option<f32>, immobile| {
                    (models, [hp, squad_hp, front, rear, size, taken, speed, sight, halted.unwrap_or_default()], immobile)
                };
                let (a, b) = (
                    figures(game.models, game.hp_per_model, game.squad_hp, game.armor, game.size, game.damage_taken, game.speed, game.sight, game.sight_halted, game.immobile),
                    figures(web.models, web.hp_per_model, web.squad_hp, web.armor, web.size, web.damage_taken, web.speed, web.sight, web.sight_halted, web.immobile),
                );
                let at = format!("{} vet {vet} {cover:?} without {fallen}", bp.retail_squad);
                assert!((a.0, a.2) == (b.0, b.2) && a.1.iter().zip(b.1).all(|(a, b)| near(*a, b)), "{at}: {a:?} and {b:?}");
                assert_eq!(game.reinforce, web.reinforce, "{at}");
                let card = unit_card(bp, &game, &catalog.targets);
                assert!(near(card.reach, web.reach()), "{at}");
                for (group, target) in card.dps.iter().zip([Some(SOLDIER), targets.tank].into_iter().flatten()) {
                    let curve = web.curve(target);
                    assert!(group.curve.len() == curve.len() && group.curve.iter().zip(&curve).all(|(a, b)| near(*a, *b)), "{at}: {}", group.title);
                }
                tried += 1;
            }
        }
        assert!(tried > 1000, "{tried}");
    }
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
            for construction in entry.build_ids.iter().map(|c| c.expect("every construction has an entry")) {
                assert!(links_of(catalog.article(construction).unwrap(), "UNITS THAT BUILD IT").contains(&id));
            }
            for call in &entry.called_by {
                assert!(links_of(catalog.article(*call).unwrap(), "UNITS IT FIELDS").contains(&id));
            }
        }
        for article in catalog.abilities.iter().chain(&catalog.upgrades).chain(&catalog.constructions) {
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

/// Issue #65: a search looks through all five armies and all five categories, whatever the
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
fn soldiers_fall_and_another_joins() {
    for catalog in catalogs() {
        let grenadiers = unit(&catalog, Faction::Wehrmacht, GRENADIERS);
        let full = fielded(&catalog, grenadiers, &[]);
        assert_eq!((full.models, full.max_models), (4, 4));
        let short = fielded(&catalog, grenadiers, &[LoadChange::FewerModels]);
        assert_eq!((short.models, short.max_models), (3, 4));
        assert!(near(short.squad_hp, full.squad_hp * 0.75));
        assert!(near(dps_bands(&short, SOLDIER)[0], dps_bands(&full, SOLDIER)[0] * 0.75), "three rifles fire");

        let assault = unit(&catalog, Faction::Wehrmacht, "assault_grenadier_squad_mp");
        let all = fielded(&catalog, assault, &[]);
        assert_eq!((all.models, all.max_models), (assault.unit.models, assault.unit.models));
        let leader = LoadChange::Upgrade(option_at(assault, "veteran_squad_leader"));
        let more = fielded(&catalog, assault, &[leader]);
        assert_eq!((more.models, more.max_models), (all.models + 1, all.models + 1));
        assert!(near(more.squad_hp, more.hp_per_model * more.models as f32) && more.cost[1] > all.cost[1]);
        let hit = fielded(&catalog, assault, &[leader, LoadChange::FewerModels, LoadChange::FewerModels]);
        assert_eq!((hit.models, hit.max_models), (all.models - 1, all.models + 1));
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

        // Two of a kind, and no click takes a third.
        let two = loaded(&catalog, grenadiers, &[Pickup(bren), Pickup(bren)]);
        assert_eq!(two.pickups[bren as usize], 2);
        assert_eq!(loaded(&catalog, grenadiers, &[Pickup(bren); 3]), two);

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
        .add_plugins((EncyclopediaPlugin, crate::ui_theme::UiThemePlugin, crate::lobby::escape_stack::EscapeStackPlugin));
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

/// Turn the wheel by one notch with the pointer at `at`, in the pixels of [`rect_of`].
fn wheel(app: &mut App, at: Option<Vec2>, y: f32) {
    let k = app.world().resource::<UiScale>().0;
    let mut windows = app.world_mut().query_filtered::<&mut Window, With<PrimaryWindow>>();
    windows.single_mut(app.world_mut()).unwrap().set_physical_cursor_position(at.map(|at| (at * k).as_dvec2()));
    let unit = bevy::input::mouse::MouseScrollUnit::Line;
    app.world_mut().write_message(MouseWheel { phase: bevy::input::touch::TouchPhase::Moved, unit, x: 0.0, y, window: Entity::PLACEHOLDER });
    app.world_mut().run_schedule(Update);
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
    while let Some(parent) = app.world().get::<ChildOf>(e).map(|p| p.parent()) {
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
        assert_eq!(boxes.iter().find(|b| overlap(**b, rect)), None, "{what}: {rect:?} on another button");
        boxes.push(rect);
    }
    let mut words: [Vec<(Rect, String)>; 2] = Default::default();
    for e in with::<Text>(app) {
        let Some(rect) = rect_of(app.world(), e) else { continue };
        let line = &app.world().get::<Text>(e).unwrap().0;
        assert!(holds(app, e, rect), "{what}: {line:?} {rect:?} leaves {page:?}");
        let words = &mut words[usize::from(under(app, e, card))];
        if !line.trim().is_empty() {
            let inner = Rect::from_center_half_size(rect.center(), (rect.half_size() - 1.0).max(Vec2::ZERO));
            if let Some((other, under)) = words.iter().find(|(other, _)| overlap(*other, inner)) {
                panic!("{what}: {line:?} {inner:?} is written over {under:?} {other:?}");
            }
            words.push((inner, line.clone()));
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
                (Some(u), ..) => u.options.len() * 3 + u.abilities.len() * 2 + card_of(&catalog, u).brief.len() / 40 + u.builds.len() * 2,
                (_, Some(c), _) => c.ladder.iter().map(|a| catalog.article(*a).unwrap().brief.chars().count()).sum(),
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
            // Give or take the pixel each is rounded to.
            let page = page.inflate(1.0 / k);
            assert!(page.contains(sheet.min) && page.contains(sheet.max), "{w}x{h}: {sheet:?} in {page:?}");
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
        let middle = rect_of(app.world(), card).unwrap().center();
        wheel(&mut app, Some(middle), -1.0);
        assert_eq!(app.world().resource::<Encyclopedia>().view.scroll, scroll, "the list stays");
        assert_eq!(app.world().get::<ScrollPosition>(card).unwrap().y, CARD_NOTCH);
        // A click on the calculator does not throw the reader back to the top.
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::Vet(2)));
        let card = with::<DetailCard>(&mut app)[0];
        assert_eq!(app.world().get::<ScrollPosition>(card).unwrap().y, CARD_NOTCH);
        // The line that opened it shows beside it, and closes it again.
        for want in [false, true] {
            click(&mut app, BookButton::Open);
            assert_eq!(on_screen(&mut app), want, "{w}x{h}");
        }
        // A field of the lobby beside it has the keys, and Escape, first.
        app.world_mut().resource_mut::<LobbyState>().editing_join_addr = true;
        let typed = |app: &mut App| {
            crate::observer_hud::tests::press(app, &[KeyCode::KeyX]);
            app.world().resource::<Encyclopedia>().view.search.clone()
        };
        assert_eq!(typed(&mut app), "");
        app.world_mut().resource_mut::<LobbyState>().editing_join_addr = false;
        assert_eq!(typed(&mut app), "x");
        crate::observer_hud::tests::press(&mut app, &[KeyCode::Escape]);
        assert!(on_screen(&mut app), "the search field is left first");
        crate::observer_hud::tests::press(&mut app, &[KeyCode::Escape]);
        assert!(!on_screen(&mut app) && app.world().resource::<OnlineState>().automatch_open);
        // From the bare menu it is the whole window.
        app.insert_resource(OnlineState::default());
        click(&mut app, BookButton::Open);
        assert!(on_screen(&mut app) && !app.world().resource::<Encyclopedia>().floats());
    }
}

/// Under a match lobby it opens beside the teams: every seat of a full room, who may join, Start and
/// the bar it was opened from stay in sight and in use. A sheet of the lobby takes its place, and so
/// does the match.
#[test]
fn it_stands_beside_the_teams_of_a_lobby() {
    use bevy::ecs::system::RunSystemOnce;
    use crate::lobby::LobbyButton;
    use crate::lobby::match_pane::LobbyUtilityBar;
    // The War Room has a line of the same kind.
    let press_line = |app: &mut App| {
        let lines = with::<BookButton>(app).into_iter().filter(|e| app.world().get::<BookButton>(*e) == Some(&BookButton::Open));
        let line = lines.into_iter().find(|e| rect_of(app.world(), *e).is_some()).expect("the line under the teams");
        app.world_mut().entity_mut(line).insert(Interaction::Pressed);
        app.world_mut().run_schedule(Update);
        app.world_mut().entity_mut(line).insert(Interaction::None);
        settle(app);
    };
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    for (w, h) in SCREENS {
        let mut app = crate::ui_chrome_tests::lobby_app(w, h);
        let mut world = poz2_sim::SimWorld::from_map_with_stats(crate::fog::tests::flat_map(), stats.clone(), 1);
        world.squads.clear();
        app.insert_resource(crate::gui::m31_lane_c_hud_tests::sim_resource(world))
            .insert_resource(MainMenu { shown: false })
            .init_resource::<crate::lobby::GameOptions>()
            .add_plugins((EncyclopediaPlugin, crate::lobby::escape_stack::EscapeStackPlugin));
        // The app has started already.
        app.world_mut().run_system_once(spawn_book).unwrap();
        settle(&mut app);
        press_line(&mut app);
        assert!(on_screen(&mut app) && app.world().resource::<Encyclopedia>().floats(), "{w}x{h}");
        let body = with::<BookBody>(&mut app)[0];
        let book = rect_of(app.world(), body).unwrap();
        let k = app.world().resource::<UiScale>().0;
        assert!(book.min.y > 0.0 && book.max.x <= w / k && book.height() >= 500.0, "{w}x{h}: {book:?}");
        let clear = |app: &mut App, e: Entity, what: &str| {
            let rect = rect_of(app.world(), e).unwrap_or_else(|| panic!("{w}x{h}: no {what}"));
            assert!(!overlap(rect, book), "{w}x{h}: {what} {rect:?} under {book:?}");
        };
        let bar = with::<LobbyUtilityBar>(&mut app)[0];
        clear(&mut app, bar, "the bar");
        for e in with::<LobbyButton>(&mut app) {
            match app.world().get::<LobbyButton>(e) {
                Some(LobbyButton::Start) => clear(&mut app, e, "Start"),
                // A small window has no room for both teams and a page that can be read.
                Some(LobbyButton::Faction(slot)) if (w >= 1920.0 || *slot == 0) && rect_of(app.world(), e).is_some() => clear(&mut app, e, "a seat"),
                _ => {}
            }
        }
        for category in Category::ALL {
            show(&mut app, catalog.all(category).next().unwrap(), Loadout::default());
            let (page, card) = (with::<BookSlate>(&mut app)[0], with::<DetailCard>(&mut app)[0]);
            // Each edge is rounded to a whole pixel by itself.
            let page = rect_of(app.world(), page).unwrap().inflate(1.5 / k);
            for e in with::<BookButton>(&mut app) {
                let Some(rect) = rect_of(app.world(), e).filter(|_| !under(&app, e, card)) else { continue };
                let own = app.world().get::<BookButton>(e) == Some(&BookButton::Open);
                assert!(own || page.contains(rect.min) && page.contains(rect.max), "{w}x{h} {category:?}: {rect:?} in {page:?}");
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h} {category:?}");
        }
        app.world_mut().resource_mut::<LobbyState>().map_modal_open = true;
        settle(&mut app);
        assert!(!on_screen(&mut app), "the maps lie over it");
        app.world_mut().resource_mut::<LobbyState>().map_modal_open = false;
        for want in [true, false, true] {
            press_line(&mut app);
            assert_eq!(on_screen(&mut app), want, "{w}x{h}: its line opens and closes it");
        }
        app.world_mut().resource_mut::<LobbyState>().loading_visible = true;
        settle(&mut app);
        assert!(!on_screen(&mut app), "the match does not wait");
    }
}

/// The steel plates have a bright centre seam: stretched behind the unit card it was a white
/// stripe down the text. In the riveted theme the frame stays, round a plain dark slate; the
/// others have no plate at all, and no line round anything that is written on.
#[test]
fn no_steel_plate_lies_behind_the_page() {
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    for ((w, h), id) in [(1280.0, 720.0), (1920.0, 1080.0), (3840.0, 2160.0)].into_iter().flat_map(|s| UiThemeId::ALL.map(|id| (s, id))) {
        let mut app = book_app(w, h, stats.clone());
        app.insert_resource(UiTheme { id });
        let riveted = id == UiThemeId::ClassicGunmetal;
        for category in Category::ALL {
            show(&mut app, catalog.all(category).next().unwrap(), Loadout::default());
            let (body, slate) = (with::<BookBody>(&mut app)[0], with::<BookSlate>(&mut app)[0]);
            assert_eq!(plate_of(&app, body), riveted.then_some(Plate::RivetedFrame), "{id:?}");
            let world = app.world();
            assert!(world.get::<NoChrome>(slate).is_some() && world.get::<ImageNode>(slate).is_none(), "{id:?}");
            let fill = world.get::<BackgroundColor>(slate).unwrap().0;
            assert_eq!(fill.alpha() > 0.95, riveted, "{id:?}: the slate hides the seam where there is one: {fill:?}");
            // Whatever text there is, no large plate lies between it and the slate.
            for text in with::<Text>(&mut app) {
                let mut up = app.world().get::<ChildOf>(text).map(|p| p.parent());
                while let Some(e) = up.filter(|e| *e != body) {
                    let plate = plate_of(&app, e);
                    assert!(!matches!(plate, Some(Plate::Window | Plate::Panel)), "{w}x{h} {category:?}");
                    assert!(riveted || plate.is_none(), "{id:?} {category:?}: {plate:?}");
                    up = app.world().get::<ChildOf>(e).map(|p| p.parent());
                }
            }
            if riveted {
                continue;
            }
            // No box anywhere: what has a line has it at one side only, or is a picture.
            let lined = |v: Val| matches!(v, Val::Px(px) if px > 0.0);
            for e in with::<Node>(&mut app).into_iter().filter(|e| under(&app, *e, slate)) {
                let (node, skin) = (app.world().get::<Node>(e).unwrap(), app.world().get::<Skin>(e));
                let all_round = lined(node.border.left) && lined(node.border.right) && lined(node.border.top) && lined(node.border.bottom);
                let line = app.world().get::<BorderColor>(e).map_or(0.0, |line| line.top.alpha());
                assert!(!all_round || line == 0.0 || skin == Some(&Skin::Frame), "{id:?} {category:?}: a box {node:?}");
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
    assert!(shown.iter().filter(|l| *l == "WEHR" || *l == "OKW").count() >= FEWEST_ROWS);
    for (army, lit) in [(Faction::Okw, true), (Faction::Wehrmacht, true), (Faction::Soviet, false)] {
        let chip = find_button(&mut app, BookButton::Nation(army)).unwrap();
        assert_eq!(app.world().get::<Look>(chip).unwrap().1 == GO_EDGE, lit, "{army:?}");
    }
    assert!(app.world().resource::<Encyclopedia>().is_on(BookButton::Nations(Nations::axis())));

    click(&mut app, BookButton::Filter(RoleFilter::Tanks));
    let book = app.world().resource::<Encyclopedia>().clone();
    let tanks = catalog.list(&book.view);
    assert!(!tanks.is_empty() && tanks.iter().all(|id| catalog.unit(*id).unwrap().unit.role.is_vehicle()));
    let pick = tanks[tanks.len().min(book.rows()) - 1];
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

/// The search field heads the roster, under the shields of the armies and over everything that
/// narrows the list, and each hit says what it is and whose.
#[test]
fn the_search_field_heads_the_roster() {
    let mut app = book_app(1920.0, 1080.0, ArmyStatsDb::defaults());
    turn_to(&mut app, |b| b.open = true);
    let field = with::<SearchField>(&mut app)[0];
    let field = rect_of(app.world(), field).unwrap();
    assert!(lines(&mut app).iter().any(|l| l == page::SEARCH_PROMPT));
    let card = with::<DetailCard>(&mut app)[0];
    assert!(field.max.x < rect_of(app.world(), card).unwrap().min.x, "beside the sheet: {field:?}");
    let place = |app: &mut App, button: BookButton| {
        let button = find_button(app, button).unwrap();
        rect_of(app.world(), button).unwrap()
    };
    let shields = ARMIES.map(|(army, _)| place(&mut app, BookButton::Nation(army)));
    assert!(shields.iter().all(|shield| shield.max.y < field.min.y && shield.max.x < 500.0), "{shields:?}");
    let first = catalog_first(&mut app);
    for below in [BookButton::Filter(RoleFilter::All), BookButton::Entry(first)] {
        assert!(place(&mut app, below).min.y > field.max.y, "{below:?} is below it");
    }

    click(&mut app, BookButton::Nation(Faction::Soviet));
    type_text(&mut app, "mg42");
    let shown = lines(&mut app);
    assert!(shown.iter().any(|l| l == "mg42"));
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
        assert!(shown.iter().any(|l| l == "FITTED"), "it has it");
        assert!(shown.iter().any(|l| l.contains("not with the Quad")), "the medics are gone");
        if catalog.live {
            assert!(shown.iter().any(|l| l.contains(": not for the Quad")), "{shown:?}");
        }
        // Nothing to merge, no crew to change and nothing to pick up on a half-track.
        for none in ["MERGED CONSCRIPTS", "CREW", "WEAPON SLOTS"] {
            assert!(!shown.iter().any(|l| l == none), "{none}");
        }
        show(&mut app, unit_id(&catalog, Faction::Wehrmacht, GRENADIERS), Loadout::default());
        click(&mut app, BookButton::Advanced(Side::Shown, true));
        click(&mut app, BookButton::Pickups(Some(Side::Shown)));
        for pickup in ["Bren", "Bazooka"] {
            click(&mut app, BookButton::Load(Side::Shown, LoadChange::Pickup(pickup_at(pickup))));
        }
        let shown = lines(&mut app);
        assert!(shown.iter().any(|l| l == "2/2 slots") && !shown.iter().any(|l| l == "MERGED CONSCRIPTS"));
        assert!(shown.iter().any(|l| l == "Greyed out: no free weapon slot."), "{shown:?}");
        click(&mut app, BookButton::Pickups(None));
        assert!(lines(&mut app).iter().any(|l| l == "1 Bren, 1 Bazooka"));
        show(&mut app, unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS), Loadout::default());
        assert!(lines(&mut app).iter().any(|l| l == "MERGED CONSCRIPTS"));
        show(&mut app, unit_id(&catalog, Faction::Wehrmacht, MG42), Loadout::default());
        assert!(lines(&mut app).iter().any(|l| l == "CREW"));
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::CrewArmy(Some(Faction::Soviet))));
        let EntryId::Unit(shock) = unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS) else { unreachable!() };
        click(&mut app, BookButton::Load(Side::Shown, LoadChange::Crew(shock)));
        click(&mut app, BookButton::Advanced(Side::Shown, false));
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
    assert!(on_screen(&mut app) && !app.world().resource::<Encyclopedia>().typing, "out of the search field");
    crate::observer_hud::tests::press(&mut app, &[KeyCode::Escape]);
    assert!(!on_screen(&mut app));
}

#[test]
fn typing_searches_only_while_it_is_open() {
    let mut app = book_app(1920.0, 1080.0, ArmyStatsDb::defaults());
    crate::observer_hud::tests::press(&mut app, &[KeyCode::KeyX]);
    assert_eq!(app.world().resource::<Encyclopedia>().view.search, "");
    turn_to(&mut app, |b| b.open(false));
    crate::observer_hud::tests::press(&mut app, &[KeyCode::KeyX]);
    assert_eq!(app.world().resource::<Encyclopedia>().view.search, "x");
}

/// Whether the field is drawn as the one that is typed into.
fn field_is_lit(app: &mut App) -> bool {
    let field = with::<SearchField>(app)[0];
    let world = app.world();
    let lit = world.get::<BorderColor>(field).unwrap().top == TYPING_EDGE;
    assert_eq!(world.get::<BackgroundColor>(field).unwrap().0 == TYPING_BG, lit);
    lit
}

/// #146: the field shows who has the keyboard. Whatever takes it away or gives it back, a letter
/// goes into the field exactly when it is lit.
#[test]
fn the_search_field_is_lit_exactly_while_it_takes_the_keys() {
    let mut app = book_app(1920.0, 1080.0, ArmyStatsDb::defaults());
    app.init_resource::<OptionsModalState>().init_resource::<KeybindConfig>().init_resource::<ChatState>();
    turn_to(&mut app, |b| b.open(true));
    let check = |app: &mut App, want: bool, when: &str| {
        settle(app);
        assert_eq!(field_is_lit(app), want, "{when}");
        let before = app.world().resource::<Encyclopedia>().view.search.clone();
        crate::observer_hud::tests::press(app, &[KeyCode::KeyX]);
        let after = app.world().resource::<Encyclopedia>().view.search.clone();
        assert_eq!(after != before, want, "{when}: {before:?} {after:?}");
        assert_eq!(field_is_lit(app), want, "{when}, after the letter");
    };
    check(&mut app, true, "just opened");
    crate::observer_hud::tests::press(&mut app, &[KeyCode::Escape]);
    check(&mut app, false, "after Escape");
    click(&mut app, BookButton::Search);
    check(&mut app, true, "clicked");
    // A click on nothing in particular.
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
    app.world_mut().run_schedule(Update);
    app.world_mut().resource_mut::<ButtonInput<MouseButton>>().reset_all();
    check(&mut app, false, "a click beside it");
    click(&mut app, BookButton::ClearSearch);
    check(&mut app, true, "CLEAR leaves it ready");
    let row = app.world().resource::<Shelf>().0.as_ref().unwrap().list(&app.world().resource::<Encyclopedia>().view)[0];
    click(&mut app, BookButton::Entry(row));
    check(&mut app, false, "a row of the list");
    click(&mut app, BookButton::Search);
    type Take = fn(&mut World, bool);
    let takers: [(&str, Take); 4] = [
        ("the lobby's field", |w, on| w.resource_mut::<LobbyState>().editing_join_addr = on),
        ("Options", |w, on| w.resource_mut::<OptionsModalState>().open = on),
        ("Hotkeys", |w, on| w.resource_mut::<KeybindConfig>().modal_open = on),
        ("the chat", |w, on| w.resource_mut::<ChatState>().typing = on),
    ];
    for (who, take) in takers {
        take(app.world_mut(), true);
        check(&mut app, false, who);
        take(app.world_mut(), false);
        check(&mut app, true, who);
    }
}

/// The caret stands where the next letter goes: before the hint in an empty field, right behind
/// what was typed, and in sight however wide that is.
#[test]
fn the_caret_stands_where_the_next_letter_goes() {
    for (w, h) in SCREENS {
        let mut app = book_app(w, h, ArmyStatsDb::defaults());
        turn_to(&mut app, |b| b.open(false));
        for words in ["", "mg", "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW"] {
            turn_to(&mut app, |b| b.view.search = words.into());
            let (field, caret) = (with::<SearchField>(&mut app)[0], with::<SearchCaret>(&mut app)[0]);
            let line = with::<Text>(&mut app).into_iter().find(|e| under(&app, *e, field)).unwrap();
            let rect = |e: Entity| rect_of(app.world(), e).unwrap();
            let (field, caret, line) = (rect(field), rect(caret), rect(line));
            assert!(field.contains(caret.min) && field.contains(caret.max), "{w}x{h} {words:?}: {caret:?} in {field:?}");
            assert!((caret.center().y - field.center().y).abs() <= 1.5, "{w}x{h}: {caret:?} in {field:?}");
            let gap = if words.is_empty() { line.min.x - caret.max.x } else { caret.min.x - line.max.x };
            assert!((-0.5..=2.5).contains(&gap), "{w}x{h} {words:?}: {gap} px between {caret:?} and {line:?}");
        }
        // It blinks while the field has the keys, and is gone without them.
        let caret = |app: &mut App| {
            let caret = with::<SearchCaret>(app)[0];
            app.world().get::<BackgroundColor>(caret).unwrap().0 != Color::NONE
        };
        app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(100)));
        let mut looks = Vec::new();
        for _ in 0..20 {
            app.update();
            looks.push(caret(&mut app));
        }
        assert!(looks.contains(&true) && looks.contains(&false), "{looks:?}");
        app.world_mut().resource_mut::<Encyclopedia>().typing = false;
        for _ in 0..12 {
            app.update();
            assert!(!caret(&mut app));
        }
    }
}

// ---------------------------------------------------------------------------- issue #104

/// Opened beside the floating book, the maps to veto lie over it: it goes, so the next Escape and
/// the wheel are theirs.
#[test]
fn the_book_makes_way_for_the_maps_to_veto() {
    let mut app = book_app(1920.0, 1080.0, ArmyStatsDb::defaults());
    let mut online = OnlineState::default();
    online.automatch_open = true;
    app.insert_resource(online);
    turn_to(&mut app, |b| b.open(true));
    assert!(on_screen(&mut app));
    app.world_mut().resource_mut::<OnlineState>().veto_modal_open = true;
    settle(&mut app);
    assert!(!on_screen(&mut app) && app.world().resource::<OnlineState>().vetoes_shown());
}

/// The screens a page is laid out for, each with the whole window and the floating one.
const LAYOUTS: [(f32, f32, bool); 6] = [
    (1280.0, 720.0, false),
    (1280.0, 720.0, true),
    (1920.0, 1080.0, false),
    (1920.0, 1080.0, true),
    (2560.0, 1440.0, false),
    (2560.0, 1440.0, true),
];

/// The buttons of the card that are wholly in sight, and what each does.
fn on_card(app: &mut App) -> Vec<(Rect, BookButton)> {
    let card = with::<DetailCard>(app)[0];
    let sheet = rect_of(app.world(), card).unwrap();
    let buttons = with::<CardButton>(app).into_iter().filter_map(|e| Some((rect_of(app.world(), e)?, app.world().get::<CardButton>(e)?.0)));
    buttons.filter(|(rect, _)| sheet.contains(rect.min) && sheet.contains(rect.max)).collect()
}

/// A button takes the pointer from the card under it. The wheel still turns the card, and it
/// turns the list when the pointer is there.
#[test]
fn the_wheel_turns_the_card_under_a_hovered_button() {
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    for (w, h, floats) in LAYOUTS {
        let mut app = book_app(w, h, stats.clone());
        turn_to(&mut app, |b| b.floats = floats);
        show(&mut app, unit_id(&catalog, Faction::Wehrmacht, GRENADIERS), Loadout::default());
        let offset = |app: &mut App| {
            let card = with::<DetailCard>(app)[0];
            app.world().get::<ScrollPosition>(card).unwrap().y
        };
        let row = |app: &App| app.world().resource::<Encyclopedia>().view.scroll;
        let (rect, button) = on_card(&mut app).into_iter().find(|(_, b)| matches!(b, BookButton::Load(..))).expect("a tick box in sight");
        let hovered = find_button(&mut app, button).unwrap();
        app.world_mut().entity_mut(hovered).insert(Interaction::Hovered);
        wheel(&mut app, Some(rect.center()), -1.0);
        assert_eq!((offset(&mut app), row(&app)), (CARD_NOTCH, 0), "{w}x{h}: over {button:?}");
        wheel(&mut app, Some(rect.center()), 1.0);
        assert_eq!((offset(&mut app), row(&app)), (0.0, 0));

        // On a row of the list, below the end of the card, and with no pointer at all.
        let first = with::<BookButton>(&mut app).into_iter().find(|e| matches!(app.world().get(*e), Some(BookButton::Entry(_)))).unwrap();
        let first = rect_of(app.world(), first).unwrap().center();
        let card = with::<DetailCard>(&mut app)[0];
        let sheet = rect_of(app.world(), card).unwrap();
        for (turns, at) in [Some(first), Some(Vec2::new(sheet.center().x, sheet.max.y + 4.0)), None].into_iter().enumerate() {
            wheel(&mut app, at, -1.0);
            settle(&mut app);
            assert_eq!((offset(&mut app), row(&app)), (0.0, 3 * (turns + 1)), "{w}x{h}: at {at:?}");
        }
    }
}

/// At the end of the wheel the last button of a card is wholly in sight.
#[test]
fn the_last_button_of_a_card_can_be_read() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let pages = [unit_id(&catalog, Faction::Wehrmacht, GRENADIERS), unit_id(&catalog, Faction::Soviet, CONSCRIPTS), EntryId::Commander(0)];
        for (w, h, floats) in LAYOUTS {
            let mut app = book_app(w, h, stats.clone());
            turn_to(&mut app, |b| b.floats = floats);
            for id in pages {
                show(&mut app, id, Loadout::default());
                let card = with::<DetailCard>(&mut app)[0];
                let middle = rect_of(app.world(), card).unwrap().center();
                for _ in 0..80 {
                    wheel(&mut app, Some(middle), -1.0);
                    app.update();
                }
                let sheet = rect_of(app.world(), card).unwrap();
                let buttons = with::<CardButton>(&mut app);
                let last = buttons.into_iter().filter_map(|e| rect_of(app.world(), e)).max_by(|a, b| a.max.y.total_cmp(&b.max.y)).unwrap();
                let what = format!("{w}x{h} floats: {floats}, {}", catalog.name(id));
                assert!(last.max.y <= sheet.max.y - 2.0 && last.min.y >= sheet.min.y, "{what}: {last:?} in {sheet:?}");
                // What the last of a commander's abilities does is written under its link.
                assert!(last.max.y > sheet.max.y - 300.0, "{what}: this is the end of it, {last:?} in {sheet:?}");
            }
        }
    }
}

/// One flamethrower or mine sweeper to a squad, whichever comes first.
#[test]
fn a_flamethrower_and_a_sweeper_shut_each_other_out() {
    use LoadChange::{Pickup, Upgrade};
    const WHY: &str = "one flamethrower or sweeper";
    for catalog in catalogs() {
        let flame = pickup_at("Flamethrower");
        let mut pairs = 0;
        for squad in catalog.units.iter().filter(|u| u.slots > 0) {
            let name = &squad.unit.display_name;
            let ours = |at: &usize| ["flamethrower", "minesweeper"].iter().any(|kind| squad.options[*at].stem.contains(kind));
            let fits: Vec<usize> = (0..squad.options.len()).filter(ours).filter(|at| Loadout::default().upgrade_barred(squad, *at).is_none()).collect();
            for &fit in &fits {
                let what = format!("{name}: {}", squad.options[fit].name);
                // The one from the ground first, then the fitted one first.
                let held = loaded(&catalog, squad, &[Pickup(flame)]);
                assert_eq!(held.pickups[flame as usize], 1, "{what}");
                assert_eq!(held.upgrade_barred(squad, fit).as_deref(), Some(WHY), "{what}");
                assert_eq!(loaded(&catalog, squad, &[Pickup(flame), Upgrade(fit as u8)]), held, "{what}");
                assert_eq!(held.pickup_barred(squad, flame as usize, &catalog), Some(WHY), "{what}: a second");
                let fitted = loaded(&catalog, squad, &[Upgrade(fit as u8)]);
                assert!(fitted.has(fit), "{what}");
                assert_eq!(fitted.pickup_barred(squad, flame as usize, &catalog), Some(WHY), "{what}");
                assert_eq!(loaded(&catalog, squad, &[Upgrade(fit as u8), Pickup(flame)]), fitted, "{what}");
                // Whatever brings a squad both all the same, the fitted one stays.
                let mut both = Loadout { pickups: held.pickups, ..fitted };
                both.change(LoadChange::Vet(1), squad, &catalog);
                assert_eq!((both.pickups[flame as usize], both.has(fit)), (0, true), "{what}");
                let free = loaded(&catalog, squad, &[Upgrade(fit as u8), Upgrade(fit as u8), Pickup(flame)]);
                assert_eq!(free.pickups[flame as usize], 1, "{what}: laid down again");
                pairs += 1;
            }
        }
        assert!(pairs >= 5, "{pairs}");
    }
}

/// The G43s a Jaeger Command Squad comes with take no slot, so three of its men still take up
/// a weapon from the ground.
#[test]
fn weapons_without_a_slot_bar_no_pickup() {
    for catalog in catalogs() {
        let jaegers = unit(&catalog, Faction::Wehrmacht, "jaeger_officer_squad_mp");
        let bren = pickup_at("Bren");
        for fallen in 0..jaegers.unit.models as usize {
            let clicks = [vec![LoadChange::FewerModels; fallen], vec![LoadChange::Pickup(bren)]].concat();
            let load = loaded(&catalog, jaegers, &clicks);
            let left = jaegers.unit.models as usize - fallen;
            assert_eq!((load.slots(jaegers), load.pickups[bren as usize]), ((1, 1), 1), "{left} left");
            let armed = field(&catalog, jaegers, &load);
            assert_eq!(armed.arms.iter().map(|(n, _)| *n as usize).sum::<usize>(), left, "a weapon for each: {:?}", armed.arms.len());
            assert!(armed.arms.iter().any(|(n, w)| *n == 1 && w.name == "Bren"), "{left} left");
        }
    }
}

/// The tiles of the page: label, and where it stands.
fn tile_places(app: &mut App) -> Vec<(String, Rect)> {
    let texts = with::<Text>(app).into_iter().map(|e| (app.world().get::<Text>(e).unwrap().0.clone(), app.world().get::<ChildOf>(e).unwrap().parent()));
    let tiles = texts.filter(|(label, _)| ABILITY_LABELS.contains(&label.as_str()));
    tiles.collect::<Vec<_>>().into_iter().filter_map(|(label, tile)| Some((label, rect_of(app.world(), tile)?))).collect()
}

const ABILITY_LABELS: [&str; 9] =
    ["COST", "COOLDOWN", "RANGE", "BLAST RADIUS", "DAMAGE", "SHELLS", "BLAST PENETRATION", "SCATTER", "DURATION"];

/// A figure stands in the same place on every page of an ability, veteran or not.
#[test]
fn every_figure_of_an_ability_has_its_place() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        for (w, h, floats) in LAYOUTS {
            let mut app = book_app(w, h, stats.clone());
            turn_to(&mut app, |b| b.floats = floats);
            let mut places: Vec<(String, Vec2)> = Vec::new();
            let mut widths: Vec<f32> = Vec::new();
            // Those with a full grid, of a squad and of a commander, veteran and not.
            let full = |a: &&(usize, &catalog::Article)| {
                let has = |l: &str| a.1.facts.iter().any(|(label, _)| *label == l);
                has("RANGE") && has("DAMAGE") && has("SHELLS") && a.1.name.len() < 40
            };
            let numbered: Vec<(usize, &catalog::Article)> = catalog.abilities.iter().enumerate().collect();
            let veteran = |a: &catalog::Article| a.facts.iter().any(|(label, _)| *label == "VETERANCY");
            let (vets, plain): (Vec<_>, Vec<_>) = numbered.iter().filter(full).partition(|(_, a)| veteran(a));
            let (vets, plain): (Vec<_>, Vec<_>) = (vets.into_iter().take(4).collect(), plain.into_iter().take(4).collect());
            assert!(!plain.is_empty() && (!catalog.live || !vets.is_empty()));
            for (at, article) in vets.into_iter().chain(plain) {
                show(&mut app, EntryId::Ability(at as u16), Loadout::default());
                let tiles = tile_places(&mut app);
                let top = tiles.iter().find(|(label, _)| label == "COST").unwrap().1.min;
                for (label, rect) in tiles.iter().filter(|(label, _)| label != "DURATION") {
                    widths.push(rect.width());
                    let place = rect.min - top;
                    // Rows can differ in height with a value of two lines, columns in nothing.
                    match places.iter().find(|(l, _)| l == label) {
                        Some((_, known)) => {
                            assert!((known.x - place.x).abs() < 1.5, "{w}x{h} {}: {label} at {place}, not {known}", article.name);
                            assert_eq!(known.y > 10.0, place.y > 10.0, "{w}x{h} {}: {label} in its row", article.name);
                        }
                        None => places.push((label.clone(), place)),
                    }
                }
                let shown = lines(&mut app);
                assert!(!shown.iter().any(|l| l == "VETERANCY"), "no tile for the rank");
                assert_eq!(shown.iter().any(|l| l.contains(" \u{b7} Vet ")), veteran(article), "{}: {shown:?}", article.name);
            }
            assert!(places.len() >= 6, "{places:?}");
            let (least, most) = widths.iter().fold((f32::MAX, 0.0f32), |(a, b), w| (a.min(*w), b.max(*w)));
            assert!(most - least < 1.5, "{w}x{h}: tiles of {least} to {most} px");
        }
    }
}

/// A tile that is alone in its row is no wider than the others.
#[test]
fn a_lone_tile_keeps_its_width() {
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    let mut app = book_app(1920.0, 1080.0, stats);
    for category in [Category::Abilities, Category::Upgrades, Category::Constructions] {
        for id in catalog.all(category).step_by(9) {
            show(&mut app, id, Loadout::default());
            let widths: Vec<f32> = tile_places(&mut app).into_iter().map(|(_, rect)| rect.width()).collect();
            let card = with::<DetailCard>(&mut app)[0];
            let card = rect_of(app.world(), card).unwrap();
            assert!(!widths.is_empty() && widths.iter().all(|w| *w < card.width() / 2.0), "{}: {widths:?}", catalog.name(id));
        }
    }
}

/// Every upgrade of the command cards that no player can ever unlock, and only those, is off
/// the pages. The reason for each group is in the data: the unlock it asks for belongs to
/// commanders of another army, or to no commander, research or building at all.
#[test]
fn only_what_nobody_can_unlock_is_left_out() {
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    let mut left_out: HashSet<(&str, &str)> = HashSet::new();
    for (army, _) in ARMIES {
        let world = all_unlocked(stats, army);
        let owned = world.player_retail_upgrades(0);
        for unit in catalog.units.iter().filter(|u| u.army == army) {
            let stem = poz2_sim::doctrine::sbps_stem(&unit.unit.retail_squad);
            let Some(kit) = stats.squad_kits.get(stem) else { continue };
            let once = |s: &&poz2_sim::squad_kits::RetailSquadUpgradeSpec| !poz2_sim::abilities::kit_upgrade_visibility::is_replacement_stem(&s.stem);
            for spec in kit.upgrades.iter().filter(|s| !s.display_name.trim().is_empty()).filter(once) {
                if unit.options.iter().any(|o| o.stem == spec.stem || o.name.trim() == one_line(&spec.display_name)) {
                    continue;
                }
                let gates = || spec.gates.iter().chain(&spec.display_gates).filter_map(|g| g.trim_start_matches("any:").strip_prefix("player:"));
                let missing = gates().any(|g| !g.split("|player:").any(|up| owned.contains(up)));
                assert!(missing, "{stem} can have {}, but its page does not say so: {:?} {:?}", spec.stem, spec.gates, spec.display_gates);
                left_out.insert((stem, spec.stem.as_str()));
            }
        }
    }
    let known = |(squad, up): &&(&str, &str)| {
        matches!(
            (*squad, *up),
            // German commanders' unlocks on squads of other armies.
            (_, "ambush_camou_package" | "light_infantry_package" | "vehicles_optics")
                // An Oberkommando commander's on a Wehrmacht tank.
                | (_, "tank_commander")
                // Granted by a passive that is in no commander's tree.
                | (_, "grenadier_veteran_squad_leader_mp" | "pioneer_veteran_squad_leader_mp" | "panzer_grenadier_support_package_mp")
                // Specializations that nothing in the game grants.
                | (_, "medic_add_squad_upg" | "riflemen_carbine_dispatch_upg" | "troop_support_medics_upg")
                // The year flags of the Theatre of War missions.
                | (_, "panzerbusche_39_mp")
        )
    };
    let unknown: Vec<_> = left_out.iter().filter(|l| !known(l)).collect();
    assert!(unknown.is_empty(), "{unknown:?}");
    let kinds: HashSet<&str> = left_out.iter().map(|(_, up)| *up).collect();
    assert_eq!(kinds.len(), 11, "{kinds:?}");
    // The German squads whose commanders do unlock it keep it.
    let has = |army: Faction, stem: &str| catalog.units.iter().any(|u| u.army == army && u.options.iter().any(|o| o.stem == stem));
    for stem in ["ambush_camou_package", "vehicles_optics"] {
        assert!(has(Faction::Wehrmacht, stem) && !has(Faction::Okw, stem) && !has(Faction::Soviet, stem), "{stem}");
    }
    for (army, stem) in [(Faction::British, "sappers_heavy_squad_mp"), (Faction::Okw, "volks_stg44_upgrade"), (Faction::Okw, "volks_cqc_upgrade")] {
        assert!(has(army, stem), "{army:?} researches {stem}");
    }
}

/// A match in which player 0 of `army` owns what every commander and every research gives.
fn all_unlocked(stats: &ArmyStatsDb, army: Faction) -> poz2_sim::SimWorld {
    let mut world = poz2_sim::SimWorld::from_map_with_stats(crate::fog::tests::flat_map(), stats.clone(), 1);
    world.squads.clear();
    let player = &mut world.players[0];
    (player.faction, player.popcap_used, player.popcap_max) = (army, 0, 9999);
    let slots = army.commander_roster().into_iter().flat_map(|c| &c.abilities);
    player.doctrine_unlocks.extend(slots.map(|slot| slot.rgd_path.to_string()));
    player.building_techs.extend(poz2_sim::BuildingTech::ALL.into_iter().filter(|t| t.faction() == army));
    (player.unlocked_platoon_post, player.unlocked_company_post) = (true, true);
    player.faction_techs.extend(poz2_sim::FactionTech::for_faction(army));
    world
}

/// Weapon slots are what the game's files give a squad, a sniper's rifle or not.
#[test]
fn the_files_say_who_has_weapon_slots() {
    for catalog in catalogs() {
        for (army, lone) in [(Faction::Soviet, "sniper_team_mp"), (Faction::Wehrmacht, "sniper_squad_mp"), (Faction::British, "sniper_british_squad_mp")] {
            assert_eq!(unit(&catalog, army, lone).slots, 0, "{lone}: one man and his rifle");
        }
        for entry in &catalog.units {
            assert!(!entry.unit.role.is_vehicle() || entry.slots == 0, "{}", entry.unit.display_name);
        }
    }
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    let recon = unit(&catalog, Faction::Okw, "jaeger_light_infantry_recon_squad_mp");
    assert_eq!((recon.unit.role, recon.slots), (SquadRole::Sniper, 2), "four men, two slots, scoped rifles");
    let bren = pickup_at("Bren");
    assert_eq!(loaded(&catalog, recon, &[LoadChange::Pickup(bren)]).pickups[bren as usize], 1);
    let mut app = book_app(1920.0, 1080.0, stats.clone());
    show(&mut app, unit_id(&catalog, Faction::Okw, "jaeger_light_infantry_recon_squad_mp"), Loadout::default());
    let shown = lines(&mut app);
    assert!(shown.iter().any(|l| l == "WEAPON SLOTS") && shown.iter().any(|l| l == "0/2"));
}

/// Misspelled, without its umlaut, in Roman or Arabic numerals: the name is found.
#[test]
fn the_search_forgives() {
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    let hits = |search: &str| -> Vec<&str> {
        catalog.list(&View { search: search.into(), ..View::default() }).into_iter().map(|id| catalog.name(id)).collect()
    };
    for (typed, wanted) in [
        ("panzerschrek", "panzerschreck"),
        ("panzershreck", "panzerschreck"),
        ("katysha", "katyusha"),
        ("panzer 4", "panzer iv"),
        ("panzer iv", "panzer iv"),
        ("pz4", "panzer iv"),
        ("pziv", "panzer iv"),
        ("panzer4", "panzer iv"),
        ("jager", "jäger"),
        ("jaeger", "jäger"),
        ("jäger", "jäger"),
        ("fallschirmjager", "fallschirmjäger"),
        ("falschirmjäger", "fallschirmjäger"),
        ("grenadeir", "grenadier"),
        ("mg-42", "mg42"),
        ("mg 42", "mg42"),
    ] {
        let found = hits(typed);
        let first = found.first().unwrap_or_else(|| panic!("{typed}: nothing"));
        let plain = |s: &str| s.to_lowercase().replace("ae", "a").replace(['ä'], "a").replace([' ', '-'], "");
        assert!(plain(first).contains(&plain(wanted)), "{typed}: {found:?}");
    }
    for mine in ["M7", "Teller", "S-Mine", "TM-35"] {
        let found = hits("mine");
        assert!(found.iter().any(|name| name.contains(mine)), "{mine}: {found:?}");
    }
    assert!(hits("mines").len() >= hits("mine").len() / 2, "the plural is the same word");
}

/// What is spelled right comes before what is only like it, and a short word brings in no
/// strangers.
#[test]
fn a_slip_brings_no_strangers() {
    use super::search::Name;
    let names: Vec<(usize, Name)> =
        ["Panther", "Panzer IV", "Panzerschreck Upgrade", "Tiger", "Anti-Tank Rifle Panzerbüchse", "Panzer", "Puma", "IS-2", "Tank Trap", "Trench"]
            .into_iter()
            .map(Name::of)
            .enumerate()
            .collect();
    let find = |typed: &str| Search::of(typed).find(&names);
    assert_eq!(find("panzer"), [5, 1, 2, 4], "the name itself, its beginning, a word inside; the Panther is another tank");
    assert!(find("pantzer").contains(&1));
    assert_eq!(find("tigre"), [3], "two letters swapped");
    assert_eq!(find("tag"), Vec::<usize>::new(), "three letters forgive nothing");
    assert_eq!(find("is2"), [7]);
    assert_eq!(find("panzer 4"), [1]);
    assert_eq!(find("4"), [1], "a numeral is a word of its own");
    assert_eq!(find("trnch"), [9]);
    assert_eq!(find("-"), (0..names.len()).collect::<Vec<_>>(), "no word asks for nothing");
    for catalog in catalogs() {
        let all: usize = Category::ALL.into_iter().map(|c| catalog.all(c).count()).sum();
        let hits = |search: &str| catalog.list(&View { search: search.into(), ..View::default() }).len();
        for typed in ["tigre", "jgdpanzer", "schreck", "mg42", "is2", "pz4", "sten", "bren"] {
            assert!(hits(typed) * 10 < all, "{typed}: {} of {all}", hits(typed));
        }
        for typed in ["zzz", "qwx", "xyzzyx"] {
            assert_eq!(hits(typed), 0, "{typed}");
        }
        // Every turn of the wheel asks for the list again.
        let start = std::time::Instant::now();
        for _ in 0..20 {
            hits("fallschirmjaeger panzershrek");
        }
        assert!(start.elapsed().as_millis() < 20 * 50, "{:?} for one list", start.elapsed() / 20);
    }
}

/// The page lists what the build menu in a match can offer the squad, in its order.
#[test]
fn a_page_lists_the_build_menu() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let mut builders = 0;
        for (army, label) in ARMIES {
            for entry in catalog.units.iter().filter(|u| u.army == army) {
                let mut world = all_unlocked(&stats, army);
                let name = &entry.unit.display_name;
                let Some(squad) = world.spawn_blueprint(0, entry.unit.clone()) else { panic!("{label}: {name} does not come") };
                let mut menu: Vec<String> = Vec::new();
                for view in world.squad_retail_constructions(squad).into_iter().filter(|v| v.unlocked && v.simulated) {
                    if !menu.contains(&view.spec.ebp) {
                        menu.push(view.spec.ebp);
                    }
                }
                let page: Vec<String> = entry.builds.iter().map(|row| row.spec.ebp.clone()).collect();
                assert_eq!(page, menu, "{label}: {name}");
                let tiles = crate::gui::retail_build_menu_entries(&world, squad);
                assert!(tiles.iter().all(|tile| page.contains(&tile.spec.ebp)), "{label}: {name}");
                builders += usize::from(!page.is_empty());
            }
        }
        assert!(builders >= 15, "{builders}");
    }
}

/// From the engineers to a mine, its numbers, and back to all who lay it. A search leads there
/// too.
#[test]
fn constructions_are_pages_of_their_own() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let echelon = unit_id(&catalog, Faction::UsForces, "rear_echelon_squad_mp");
        let entry = catalog.unit(echelon).unwrap();
        let at = entry.builds.iter().position(|row| row.spec.ebp == "m7_mines_mp").expect("they lay the M7");
        let (row, mine) = (&entry.builds[at], entry.build_ids[at].unwrap());
        for (w, h, floats) in LAYOUTS {
            let mut app = book_app(w, h, stats.clone());
            turn_to(&mut app, |b| b.floats = floats);
            show(&mut app, echelon, Loadout::default());
            let shown = lines(&mut app);
            for line in ["CAN BUILD", row.spec.display_name.trim()] {
                assert!(shown.iter().any(|l| l == line), "{line}");
            }
            // Behind the game's picture of munitions, or with its short name where there is none.
            let price = format!("{:.0}", row.spec.cost_mun);
            assert!(shown.iter().any(|l| *l == price || *l == format!("{price} MU")), "{price}: {shown:?}");
            check_page(&mut app, w, h, &format!("{w}x{h} floats: {floats}, a build menu"));
            click(&mut app, BookButton::Jump(mine));
            assert_eq!(app.world().resource::<Encyclopedia>().view.category, Category::Constructions);
            let shown = lines(&mut app);
            for line in ["COST", "BUILD TIME", "WHAT IT DOES", "UNITS THAT BUILD IT"] {
                assert!(shown.iter().any(|l| l == line), "{line}: {shown:?}");
            }
            check_page(&mut app, w, h, &format!("{w}x{h} floats: {floats}, a mine"));
            click(&mut app, BookButton::Jump(echelon));
            assert_eq!(app.world().resource::<Encyclopedia>().view.entry, Some(echelon));
        }
        let find = |search: &str| catalog.list(&View { search: search.into(), ..View::default() });
        assert!(find("mine").contains(&mine) && find("m7").contains(&mine));
        // The figures of the blast are the simulation's.
        let spec = stats.mine_of_row("m7_mines_mp").expect("a mine");
        let facts = &catalog.article(mine).unwrap().facts;
        let fact = |label: &str| facts.iter().find(|(l, _)| *l == label).map(|(_, v)| v.clone());
        assert_eq!(fact("VEHICLE DAMAGE"), Some(number(spec.vehicle_damage())));
        let land_mine = |ebp: &String| {
            poz2_sim::construction_runtime(ebp) == poz2_sim::ConstructionRuntime::Field(poz2_sim::FieldDefenseKind::LandMine)
        };
        let page = catalog.constructions.iter().find(|a| a.stems.iter().any(land_mine)).expect("a land mine");
        for (label, value) in [
            ("INFANTRY DAMAGE", "200".to_string()),
            ("VEHICLE DAMAGE", "200".to_string()),
            ("BLAST RADIUS", "5 m".to_string()),
        ] {
            assert!(page.facts.iter().any(|(l, v)| *l == label && *v == value), "{label}: {:?}", page.facts);
        }
        // Only a Forward Assembly has to buy its medics.
        assert!(catalog.constructions.iter().flat_map(|a| &a.stems).any(|ebp| ebp == "brit_forward_hq_mp"));
        for article in &catalog.constructions {
            let bought = article.lines.iter().any(|l| l.starts_with("Can be given a medical station"));
            let assembly = article.stems.iter().any(|ebp| poz2_sim::base::forward_assembly::is_forward_assembly_ebp(ebp));
            assert_eq!(bought, assembly, "{:?}", article.stems);
            assert!(!(bought && article.lines.iter().any(|l| l.starts_with("Its medics"))));
        }
        // A gun that is built has its page among the units, and leads there.
        for (gun, squad) in [("howitzer_105mm_le_fh18_mp", "howitzer_105mm_le_fh18_artillery_mp"), ("pak43_88mm_at_gun_mp", "pak43_88mm_at_gun_squad_mp")] {
            let page = catalog.constructions.iter().find(|a| a.stems.iter().any(|s| s == gun)).unwrap();
            assert_eq!(links_of(page, "THE GUN AND ITS CREW"), [unit_id(&catalog, Faction::Wehrmacht, squad)], "{:?}", page.links);
            assert_eq!(page.sort, "Emplacement");
            assert!(page.lines.iter().any(|l| l.contains("unlocked")) && !links_of(page, "OPENED BY").is_empty());
        }
    }
}

/// An upgrade that sees farther at a halt says how far, on the tile and in the comparison.
#[test]
fn the_sight_at_a_halt_is_on_the_tile() {
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    let scoped: Vec<(EntryId, u8)> = catalog
        .units
        .iter()
        .enumerate()
        .flat_map(|(at, u)| (0..u.options.len()).map(move |o| (EntryId::Unit(at as u16), o as u8)))
        .filter(|(id, o)| {
            let unit = catalog.unit(*id).unwrap();
            fielded(&catalog, unit, &[LoadChange::Upgrade(*o)]).sight_halted.is_some()
        })
        .collect();
    assert!(scoped.len() >= 10, "{}", scoped.len());
    for (id, option) in &scoped {
        let unit = catalog.unit(*id).unwrap();
        let (bare, it) = (fielded(&catalog, unit, &[]), fielded(&catalog, unit, &[LoadChange::Upgrade(*option)]));
        let name = &unit.unit.display_name;
        assert!(it.sight_halted.unwrap() > it.sight && bare.sight_halted.is_none(), "{name}");
        assert!(!it.notes.iter().any(|n| n.contains("% sight (at a halt)")), "{name}: said twice, {:?}", it.notes);
        let card = unit_card(&unit.unit, &it, &catalog.targets);
        let sight = &card.facts.iter().find(|(l, _)| *l == "SIGHT").unwrap().1;
        assert_eq!(*sight, format!("{} m ({} m halted)", number(it.sight), number(it.sight_halted.unwrap())), "{name}");
        // Its own page still tells what it does.
        let page = unit.option_ids[*option as usize].and_then(|id| catalog.article(id)).unwrap();
        assert!(page.lines.iter().any(|l| l.contains("sight (at a halt)")), "{:?}", page.lines);
        let compared = stat_rows(&bare, &it, &catalog.targets).into_iter().find(|r| r.label == "SIGHT").unwrap();
        assert_eq!((compared.better, &compared.values[1]), (Some(Side::Shown), sight), "{name}");
    }
    let (id, option) = scoped[0];
    let load = loaded(&catalog, catalog.unit(id).unwrap(), &[LoadChange::Upgrade(option)]);
    for (w, h, floats) in LAYOUTS {
        let mut app = book_app(w, h, stats.clone());
        turn_to(&mut app, |b| b.floats = floats);
        show(&mut app, id, load);
        for what in ["tile", "comparison"] {
            assert!(lines(&mut app).iter().any(|l| l.ends_with(" m halted)")), "{what}");
            check_page(&mut app, w, h, &format!("{w}x{h} floats: {floats}, sight on the {what}"));
            turn_to(&mut app, |b| b.pinned = Some((id, load)));
        }
    }
}

/// What is built on its site and never leaves it has no speed; a gun that its crew can push
/// has. The archive's own figure for the carriage agrees.
#[test]
fn an_emplacement_is_immobile() {
    let (Some(stats), Some(vfs)) = (live(), crate::british_model_tests::live_vfs()) else { return };
    let catalog = Catalog::of(stats);
    let speed = |u: &UnitEntry| card_of(&catalog, u).facts.into_iter().find(|(l, _)| *l == "SPEED").unwrap().1;
    let stem = |u: &UnitEntry| poz2_sim::doctrine::sbps_stem(&u.unit.retail_squad).to_string();
    let held: HashSet<String> = catalog.units.iter().filter(|u| speed(u) == "Immobile").map(stem).collect();
    let expected = [
        "m1931_203mm_b-4_howitzer_artillery_commander_mp",
        "m1937_152mm_ml_20_artillery_mp",
        "howitzer_105mm_le_fh18_artillery_mp",
        "pak43_88mm_at_gun_squad_mp",
        "okw_howitzer_105mm_le_fh18_artillery_mp",
        "brit_3_inch_mortar_team_mp",
    ];
    assert_eq!(held, expected.map(String::from).into());
    let mut pushed = 0;
    for unit in catalog.units.iter().filter(|u| u.unit.role.is_team_weapon()) {
        let Some(gun) = poz2_sim::protocol::RetailUnitIdentity::by_sbps(&stem(unit)) else { continue };
        let file = format!("/{}.rgd", gun.ebps);
        let Some(path) = vfs.iter().map(|e| e.vfs_path.clone()).find(|p| p.starts_with("attrib/ebps/") && p.ends_with(&file)) else { continue };
        let rgd = poz2_rgd::RgdFile::parse(&vfs.read(&path).unwrap()).unwrap();
        let figure = |name: &str| rgd.root.get_path(&["moving_ext", name]).and_then(|v| v.as_f32());
        let (Some(pace), Some(turn)) = (figure("speed_max"), figure("rotation_rate")) else { continue };
        // A crew carries what stands still by itself but spins freely: a machine gun, a mortar.
        let rooted = pace < 0.01 && turn < 200.0;
        assert_eq!(speed(unit) == "Immobile", rooted, "{}: {pace} m/s, {turn} degrees a second", unit.unit.display_name);
        pushed += usize::from(pace > 0.01);
    }
    assert!(pushed >= 5, "guns on wheels: {pushed}");
    let (held, moves) = (unit(&catalog, Faction::Wehrmacht, "howitzer_105mm_le_fh18_artillery_mp"), unit(&catalog, Faction::Wehrmacht, MG42));
    let rows = stat_rows(&fielded(&catalog, held, &[]), &fielded(&catalog, moves, &[]), &catalog.targets);
    let row = rows.iter().find(|r| r.label == "SPEED").unwrap();
    assert_eq!((row.values[0].as_str(), row.better), ("Immobile", Some(Side::Shown)));
}

/// The whole description of a unit is on its card, alone and in a comparison, and no caption
/// ends inside a word.
#[test]
fn descriptions_are_whole_and_names_end_with_a_word() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let words: HashSet<String> = Category::ALL
            .into_iter()
            .flat_map(|c| catalog.all(c))
            .map(|id| catalog.name(id).to_string())
            .chain(catalog.units.iter().flat_map(|u| u.options.iter().map(|o| o.name.clone())))
            .chain(catalog.units.iter().flat_map(|u| u.abilities.iter().map(|a| a.display_name.clone())))
            .flat_map(|name| name.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_string()).collect::<Vec<_>>())
            .collect();
        let mut app = book_app(1280.0, 720.0, stats);
        let mut told = Vec::new();
        for at in 0..catalog.units.len() {
            let id = EntryId::Unit(at as u16);
            let brief = card_of(&catalog, &catalog.units[at]).brief;
            if at % 6 != 0 && brief.chars().count() < 190 {
                continue;
            }
            show(&mut app, id, Loadout::default());
            for held in [false, true] {
                turn_to(&mut app, |b| b.pinned = held.then_some((id, Loadout::default())));
                let shown = lines(&mut app);
                assert!(brief.is_empty() || shown.contains(&brief), "{brief}");
                for cut in shown.iter().filter_map(|l| l.strip_suffix('…')) {
                    let last = cut.split_whitespace().last().unwrap().trim_matches(|c: char| !c.is_alphanumeric());
                    // A reason in a tick box is put together from other words.
                    assert!(words.contains(last) || !last.contains(char::is_uppercase), "{cut:?} ends inside a word");
                }
            }
            told.push(brief.chars().count());
        }
        assert!(!catalog.live || told.iter().any(|n| *n > 190), "some are long: {told:?}");
    }
}

/// UP and DOWN are there when there is somewhere to go. The list does not move when they
/// come and go.
#[test]
fn a_list_on_one_page_has_no_page_buttons() {
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    for (w, h, floats) in LAYOUTS {
        let mut app = book_app(w, h, stats.clone());
        turn_to(&mut app, |b| (b.open, b.floats) = (true, floats));
        let place = |app: &mut App| {
            let row = with::<BookButton>(app).into_iter().find(|e| matches!(app.world().get(*e), Some(BookButton::Entry(_)))).unwrap();
            let count = with::<Text>(app).into_iter().find(|e| app.world().get::<Text>(*e).unwrap().0.contains(" of ") && app.world().get::<Text>(*e).unwrap().0.starts_with("1-")).unwrap();
            (rect_of(app.world(), row).unwrap().min.y, rect_of(app.world(), count).unwrap().center().y)
        };
        click(&mut app, BookButton::Nation(Faction::Soviet));
        let paged = |app: &mut App| [BookButton::Up, BookButton::Down].map(|b| find_button(app, b).is_some());
        assert_eq!(paged(&mut app), [true; 2]);
        let long = place(&mut app);
        click(&mut app, BookButton::Filter(RoleFilter::Artillery));
        let count = catalog.list(&app.world().resource::<Encyclopedia>().view).len();
        assert!(count <= app.world().resource::<Encyclopedia>().rows(), "{count}");
        assert_eq!(paged(&mut app), [false; 2]);
        let short = place(&mut app);
        assert!((long.0 - short.0).abs() < 0.6 && (long.1 - short.1).abs() < 0.6, "{w}x{h}: {long:?} to {short:?}");
        // The wheel over a list that is all there does nothing.
        wheel(&mut app, None, -1.0);
        assert_eq!(app.world().resource::<Encyclopedia>().view.scroll, 0);
    }
}

// ------------------------------------------------ what a hit finishes, what a soldier costs

const SAPPERS: &str = "sapper_squad_mp";
const RECON: &str = "jaeger_light_infantry_recon_squad_mp";
const SEVEN_MEN: &str = "mobilize_reserves_conscript";

/// The weapons a squad fires now that execute, as the simulation's own field says.
fn executing(unit: &Fielded) -> Vec<&WeaponStats> {
    unit.arms.iter().map(|(_, w)| w).filter(|w| w.snipe_health_frac > 0.0).collect()
}

/// A line for every weapon that executes, none for the others, whatever the calculator hands
/// the squad.
#[test]
fn a_card_says_which_weapons_execute() {
    for catalog in catalogs() {
        let mut marksmen = 0;
        for entry in &catalog.units {
            let options = (0..entry.options.len() as u8).map(|i| vec![LoadChange::Upgrade(i)]);
            for clicks in [Vec::new()].into_iter().chain(options) {
                let it = fielded(&catalog, entry, &clicks);
                let card = unit_card(&entry.unit, &it, &catalog.targets);
                let guns = executing(&it);
                assert_eq!(card.executes.is_empty(), guns.is_empty(), "{}: {:?}", card.name, card.executes);
                for w in &guns {
                    let share = w.snipe_health_frac;
                    let health = if share >= 1.0 { "any HP".into() } else { format!("{}% HP or less", number(share * 100.0)) };
                    let said = card.executes.iter().any(|l| l.contains(&weapon_name(w)) && l.ends_with(&format!(": executes infantry at {health}")));
                    assert!(said, "{}: {:?}", card.name, card.executes);
                }
                marksmen += usize::from(!guns.is_empty());
            }
        }
        assert!(marksmen > 0);
    }
}

/// The scoped rifles are bought, and lost with the men who carry them: the line comes and goes
/// with the calculator, on the card and in the comparison.
#[test]
fn the_execute_line_follows_the_calculator() {
    for catalog in catalogs() {
        let recon = unit(&catalog, Faction::Okw, RECON);
        let rifles = recon.options.iter().position(|o| o.arms.iter().any(|(_, w)| w.snipe_health_frac > 0.0));
        let rifles = rifles.expect("the package with scoped rifles") as u8;
        let plain = fielded(&catalog, recon, &[]);
        assert!(card_of(&catalog, recon).executes.is_empty());
        let scoped = fielded(&catalog, recon, &[LoadChange::Upgrade(rifles)]);
        let line = unit_card(&recon.unit, &scoped, &catalog.targets).executes;
        let name = weapon_name(executing(&scoped)[0]);
        assert!(line.len() == 1 && line[0].contains(&name) && line[0].contains("% HP or less"), "{line:?}");
        // The page of the upgrade says so too.
        let bought = recon.options[rifles as usize].changes().join(" ");
        assert!(bought.contains(", executes infantry at "), "{bought}");

        let row = |left: &Fielded, right: &Fielded| {
            stat_rows(left, right, &catalog.targets).into_iter().find(|r| r.label == "EXECUTES INFANTRY AT")
        };
        assert!(row(&plain, &plain).is_none(), "no row for two that cannot");
        let one = row(&scoped, &plain).expect("one can");
        assert_eq!((one.better, one.values[1].as_str()), (Some(Side::Pinned), "-"));
        assert!(one.values[0].ends_with("% HP or less"), "{:?}", one.values);
        assert_eq!(row(&plain, &scoped).unwrap().better, Some(Side::Shown));
        assert_eq!(row(&scoped, &scoped).unwrap().better, None);
        // A rifle that needs no wound at all is the better one.
        let mut sniper = scoped.clone();
        sniper.arms.iter_mut().filter(|(_, w)| w.snipe_health_frac > 0.0).for_each(|(_, w)| w.snipe_health_frac = 1.0);
        let both = row(&scoped, &sniper).unwrap();
        assert_eq!((both.values[1].as_str(), both.better), ("any HP", Some(Side::Shown)));
    }
}

/// The snipers' rifles kill at any health, and no weapon of a vehicle executes.
#[test]
fn snipers_execute_at_any_health() {
    for catalog in catalogs() {
        for (army, stem) in [(Faction::Soviet, "sniper_team_mp"), (Faction::Wehrmacht, "sniper_squad_mp"), (Faction::British, "sniper_british_squad_mp")] {
            let line = card_of(&catalog, unit(&catalog, army, stem)).executes;
            assert!(line.len() == 1 && line[0].ends_with(": executes infantry at any HP"), "{stem} live {}: {line:?}", catalog.live);
        }
        // The built-in stats give the Pathfinders no scoped Garands to begin with.
        let scouts = card_of(&catalog, unit(&catalog, Faction::UsForces, "pathfinder_squad_mp")).executes;
        assert_eq!(scouts.len(), usize::from(catalog.live), "{scouts:?}");
        assert!(scouts.iter().all(|l| l.starts_with("2 x ") && l.ends_with("% HP or less")), "{scouts:?}");
        for entry in catalog.units.iter().filter(|u| u.unit.role.is_vehicle()) {
            assert!(card_of(&catalog, entry).executes.is_empty(), "{}", entry.unit.display_name);
        }
    }
}

/// The two German and American machine guns that fall: real weapons of one slot each, with a
/// picture, offline and live.
#[test]
fn the_lmg_34_and_the_m1919a6_can_be_picked_up() {
    for catalog in catalogs() {
        let squad = unit(&catalog, Faction::Soviet, CONSCRIPTS);
        for label in ["LMG 34", "M1919A6"] {
            let at = pickup_at(label);
            let (weapon, icon) = catalog.pickups[at as usize].as_ref().unwrap_or_else(|| panic!("{label} is no weapon"));
            assert!(weapon.damage > 0.0 && weapon.range_far > 0.0 && !icon.is_empty(), "{label}: {icon:?}");
            let load = loaded(&catalog, squad, &[LoadChange::Pickup(at)]);
            assert_eq!((load.pickups[at as usize], load.slots(squad).0), (1, 1), "{label}");
            let armed = field(&catalog, squad, &load);
            assert!(armed.arms.iter().any(|(n, w)| *n == 1 && w.name == label), "{label}");
            assert!(dps_bands(&armed, SOLDIER)[2] > dps_bands(&fielded(&catalog, squad, &[]), SOLDIER)[2], "{label}");
        }
    }
}

/// `squad` beside its headquarters with one man down, and what the simulation takes to replace
/// him: manpower, and seconds.
fn replaced(world: &mut poz2_sim::SimWorld, id: poz2_sim::SquadId) -> (f32, f32) {
    let (x, z) = world.buildings.iter().find(|b| b.owner == 0).map(|b| (b.x + 5.0, b.z + 5.0)).unwrap();
    world.players[0].resources.manpower = 5000.0;
    let squad = world.squads.get_mut(&id).unwrap();
    (squad.x, squad.z) = (x, z);
    if squad.models > 1 {
        squad.models -= 1;
        squad.model_hps.pop();
    }
    world.apply_commands(0, &[poz2_sim::SimCommand::Reinforce { squad_id: id }]);
    (5000.0 - world.players[0].resources.manpower, world.squads[&id].reinforce_timer_total_secs)
}

/// The tiles say what the simulation takes, for every unit of every army. Those it does not
/// reinforce have no such tiles.
#[test]
fn a_soldier_costs_what_the_simulation_takes() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let mut priced = 0;
        for entry in &catalog.units {
            let mut world = all_unlocked(&stats, entry.army);
            let id = world.spawn_blueprint(0, entry.unit.clone()).unwrap();
            let (paid, secs) = replaced(&mut world, id);
            let what = format!("{} live: {}", entry.unit.retail_squad, catalog.live);
            let card = card_of(&catalog, entry);
            let tiles = card.facts.iter().filter(|(label, _)| label.starts_with("REINFORCE")).count();
            match fielded(&catalog, entry, &[]).reinforce {
                Some(one) => {
                    assert!(near(one.manpower, paid) && near(one.secs, secs), "{what}: {one:?}, not {paid} and {secs}");
                    assert_eq!(tiles, 2, "{what}");
                    priced += 1;
                }
                None => assert_eq!((paid, tiles), (0.0, 0), "{what}"),
            }
            assert!(!entry.unit.role.is_vehicle() || tiles == 0, "{what}");
        }
        assert!(priced > 50, "{priced}");
    }
}

/// Veterancy, an upgrade and a new crew change the price as they do in a match.
#[test]
fn the_reinforce_price_follows_the_calculator() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let price = |entry: &UnitEntry, clicks: &[LoadChange]| fielded(&catalog, entry, clicks).reinforce.unwrap();
        let sappers = unit(&catalog, Faction::British, SAPPERS);
        let mut world = all_unlocked(&stats, Faction::British);
        let id = world.spawn_blueprint(0, sappers.unit.clone()).unwrap();
        world.squads.get_mut(&id).unwrap().vet_level = 3;
        let veteran = price(sappers, &[LoadChange::Vet(3)]);
        assert!(near(veteran.manpower, replaced(&mut world, id).0), "{veteran:?}");
        assert_eq!(veteran.manpower < price(sappers, &[]).manpower, catalog.live, "only the files know of the discount");

        let conscripts = unit(&catalog, Faction::Soviet, CONSCRIPTS);
        let seven = LoadChange::Upgrade(option_at(conscripts, SEVEN_MEN));
        assert_eq!(price(conscripts, &[seven]).manpower < price(conscripts, &[]).manpower, catalog.live);

        // An MG 42 the Soviets took is served by their own machine gunners, and a German crew
        // changes nothing.
        let gun = unit(&catalog, Faction::Wehrmacht, MG42);
        let crew = |army: Faction, stem: &str| {
            let EntryId::Unit(at) = unit_id(&catalog, army, stem) else { unreachable!() };
            price(gun, &[LoadChange::CrewArmy(Some(army)), LoadChange::Crew(at)])
        };
        let mut world = all_unlocked(&stats, Faction::Soviet);
        let id = world.spawn_blueprint(0, gun.unit.clone()).unwrap();
        let own = stats.get_for_faction(Faction::Soviet, SquadRole::MachineGun).clone();
        poz2_sim::combat::captured_weapons::crew_captured_weapon(world.squads.get_mut(&id).unwrap(), Faction::Soviet, &own);
        let (paid, secs) = replaced(&mut world, id);
        let taken = crew(Faction::Soviet, SHOCK_TROOPS);
        assert!(near(taken.manpower, paid) && near(taken.secs, secs), "{taken:?}, not {paid} and {secs}");
        assert_eq!(crew(Faction::Wehrmacht, GRENADIERS), price(gun, &[]));
    }
}

/// The comparison weighs the two prices, shows a dash for the side that has none, and leaves
/// the rows out for two vehicles.
#[test]
fn the_comparison_has_the_price_of_a_soldier() {
    for catalog in catalogs() {
        let rows = |left: &UnitEntry, right: &UnitEntry| {
            let rows = stat_rows(&fielded(&catalog, left, &[]), &fielded(&catalog, right, &[]), &catalog.targets);
            rows.into_iter().filter(|r| r.label.starts_with("REINFORCE")).collect::<Vec<_>>()
        };
        let (sappers, shock) = (unit(&catalog, Faction::British, SAPPERS), unit(&catalog, Faction::Soviet, SHOCK_TROOPS));
        let m5 = unit(&catalog, Faction::Soviet, M5);
        assert!(rows(m5, m5).is_empty());
        let two = rows(sappers, shock);
        assert_eq!(two.len(), 2);
        let price = |u: &UnitEntry| u.reinforce.unwrap().manpower;
        let cheaper = match price(sappers).total_cmp(&price(shock)) {
            std::cmp::Ordering::Less => Some(Side::Pinned),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some(Side::Shown),
        };
        assert_eq!(two[0].better, cheaper, "the cheaper soldier is the better one");
        for row in rows(m5, sappers) {
            assert_eq!((row.values[0].as_str(), row.better), ("-", None), "{}", row.label);
        }
    }
}

const UNIT_LABELS: [&str; 16] = [
    "HP PER MODEL", "SQUAD HP", "MODELS", "ARMOR FRONT / REAR", "REINFORCE", "REINFORCE TIME", "TARGET SIZE",
    "DAMAGE TAKEN", "SPEED", "SIGHT", "WEAPON RANGE", "DAMAGE A HIT", "ACCURACY %", "COOLDOWN", "RELOAD", "PENETRATION",
];

/// A figure stands in the same place on the card of an infantryman, a gun and a tank, and the
/// card with an execute line fits, at every size and in both halves of a comparison.
#[test]
fn every_figure_of_a_unit_has_its_place() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let tank = catalog.units.iter().position(|u| u.unit.role.is_vehicle() && u.unit.armor_front > 100.0).unwrap();
        let recon = unit(&catalog, Faction::Okw, RECON);
        let rifles = recon.options.iter().position(|o| o.arms.iter().any(|(_, w)| w.snipe_health_frac > 0.0)).unwrap();
        let scoped = loaded(&catalog, recon, &[LoadChange::Upgrade(rifles as u8)]);
        let recon = unit_id(&catalog, Faction::Okw, RECON);
        let pages = [
            (unit_id(&catalog, Faction::Soviet, CONSCRIPTS), Loadout::default()),
            (unit_id(&catalog, Faction::Wehrmacht, MG42), Loadout::default()),
            (recon, scoped),
            (EntryId::Unit(tank as u16), Loadout::default()),
        ];
        for (w, h, floats) in LAYOUTS {
            let mut app = book_app(w, h, stats.clone());
            turn_to(&mut app, |b| b.floats = floats);
            let mut places: Vec<(String, Rect)> = Vec::new();
            for (id, load) in pages {
                show(&mut app, id, load);
                let what = format!("{w}x{h} floats: {floats}, {}", catalog.name(id));
                if !floats {
                    check_page(&mut app, w, h, &what);
                }
                assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{what}");
                let texts = with::<Text>(&mut app).into_iter().map(|e| (app.world().get::<Text>(e).unwrap().0.clone(), app.world().get::<ChildOf>(e).unwrap().parent()));
                let tiles = texts.filter(|(label, _)| UNIT_LABELS.contains(&label.as_str())).collect::<Vec<_>>();
                let priced = catalog.unit(id).unwrap().reinforce.is_some();
                assert_eq!(tiles.len(), if priced { 16 } else { 14 }, "{what}: {tiles:?}");
                // A last row under the end of the card is turned to with the wheel.
                let tiles: Vec<(String, Rect)> = tiles.into_iter().filter_map(|(l, e)| Some((l, rect_of(app.world(), e)?))).collect();
                let top = tiles.iter().find(|(label, _)| label == "HP PER MODEL").unwrap().1.min;
                for (label, rect) in tiles {
                    let place = Rect::from_corners(rect.min - top, rect.max - top);
                    match places.iter().find(|(l, _)| *l == label) {
                        Some((_, known)) => {
                            assert!((known.min.x - place.min.x).abs() < 1.5 && (known.width() - place.width()).abs() < 1.5, "{what}: {label}");
                            assert!((known.min.y - place.min.y).abs() < rect.height(), "{what}: {label} in its row");
                        }
                        None => places.push((label, place)),
                    }
                }
            }
            // The two marksmen side by side, each with its line and the rows of the table.
            show(&mut app, recon, scoped);
            turn_to(&mut app, |b| b.pinned = Some((recon, scoped)));
            let texts = with::<Text>(&mut app);
            let shown: Vec<&str> = texts.iter().map(|e| app.world().get::<Text>(*e).unwrap().0.as_str()).collect();
            assert_eq!(shown.iter().filter(|l| l.contains(": executes infantry at ")).count(), 2, "{w}x{h}: {shown:?}");
            let priced = catalog.unit(recon).unwrap().reinforce.is_some();
            for (label, there) in [("EXECUTES INFANTRY AT", true), ("REINFORCE, MANPOWER A MAN", priced), ("REINFORCE, TIME A MAN", priced)] {
                assert_eq!(shown.contains(&label), there, "{w}x{h}: {label}");
            }
            if !floats {
                check_page(&mut app, w, h, &format!("{w}x{h} two marksmen"));
            }
            assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
        }
    }
}

/// The abilities Relic copied from one army to another, or left over from the Ardennes Assault
/// campaign, are off the pages: the unlock each asks for is one no player of that army can own,
/// and in a match with everything unlocked the button never shows. All others are there.
#[test]
fn abilities_nobody_can_unlock_are_left_out() {
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    let mut left_out: Vec<(Faction, &str, &str)> = Vec::new();
    let mut flags: HashSet<&str> = HashSet::new();
    for (army, _) in ARMIES {
        let mut world = all_unlocked(stats, army);
        let owned = world.player_retail_upgrades(0);
        let possible = |gate: &String| gate.trim_start_matches("any:").split('|').any(|g| g.strip_prefix("player:").is_none_or(|up| owned.contains(up)));
        for entry in catalog.units.iter().filter(|u| u.army == army) {
            let stem = poz2_sim::doctrine::sbps_stem(&entry.unit.retail_squad);
            let Some(kit) = stats.squad_kits.get(stem) else { continue };
            let id = world.spawn_blueprint(0, entry.unit.clone()).unwrap();
            for a in kit.abilities.iter().filter(|a| !a.display_name.trim().is_empty() && !catalog::is_order(a)) {
                let gates = || a.gates.iter().chain(&a.display_gates);
                if entry.abilities.iter().any(|kept| kept.stem == a.stem) {
                    // One of several unlocks is enough where the card says so.
                    let either = |g: &String| a.display_gates.iter().any(|d| d.starts_with("any:") && d.contains(g.as_str()) && possible(d));
                    flags.extend(gates().filter(|g| !possible(g) && !either(g)).map(|g| g.as_str()));
                    continue;
                }
                // The squad's own upgrade it waits for is one that is off the page itself.
                let unbought = |g: &String| {
                    g.strip_prefix("squad:").is_some_and(|up| kit.upgrades.iter().any(|u| u.stem == up) && !entry.options.iter().any(|o| o.stem == up))
                };
                assert!(!gates().all(possible) || gates().any(unbought), "{stem} can have {}, but its page does not say so", a.stem);
                assert!(!world.ability_displayed(&world.squads[&id], a), "{stem} shows {} in a match", a.stem);
                left_out.push((army, stem, &a.stem));
            }
            world.squads.remove(&id);
        }
    }
    // What is kept without an owner: the Oberkommando's headquarters and the Volksgrenadiers'
    // grenade are flags the game itself sets, not unlocks of a commander.
    let mut flags: Vec<&str> = flags.into_iter().collect();
    flags.sort_unstable();
    assert_eq!(flags, ["player:building_1", "player:volk_fire_grenade"]);
    let known = |(army, _, ability): &&(Faction, &str, &str)| match army {
        Faction::Soviet => false,
        // The vehicle repair of a campaign perk, the tank commander's of another army, the
        // Soviet tank hunters' ambush, and what waits for the Panzergrenadiers' unowned package.
        Faction::Wehrmacht => matches!(
            *ability,
            "german_vehicle_emergency_repair_ability_mp"
                | "german_vehicle_emergency_repair_ability_251_mp"
                | "vehicle_emergency_repair_ability_mp"
                | "coordinated_barrage"
                | "heat_shells_ability_mp"
                | "at_gun_ambush_tactics"
                | "panzer_grenadier_mark_target"
                | "panzer_grenadier_rudimentary_repair_ability_mp"
        ),
        // The perks of the campaign's companies.
        Faction::UsForces => matches!(
            *ability,
            "cover_specialization_hunker_down"
                | "officer_stop_retreat_mp"
                | "lt_specialization_focus"
                | "pm_airborne_assassinate_shot"
                | "cmd_paratroopers_from_pathfinders"
                | "vehicle_crew_repair_toggle_mp"
                | "at_gun_ambush_tactics"
        ),
        Faction::Okw => matches!(*ability, "panzer_defensive_smoke" | "tank_throw_defensive_grenade_mp" | "lay_heavy_at_mine"),
        Faction::British => matches!(
            *ability,
            "mortar_pit_counter_battery_mp" | "emplacement_stand_fast_mp" | "vehicle_crew_repair_toggle_mp" | "at_gun_ambush_tactics"
        ),
    };
    let unknown: Vec<_> = left_out.iter().filter(|l| !known(l)).collect();
    assert!(unknown.is_empty(), "{unknown:?}");
    let of = |army| left_out.iter().filter(|(a, ..)| *a == army).count();
    assert_eq!(ARMIES.map(|(army, _)| of(army)), [0, 22, 18, 4, 4], "{left_out:?}");
    // Those whose commanders do unlock them keep them.
    let has = |army: Faction, stem: &str| catalog.units.iter().any(|u| u.army == army && u.abilities.iter().any(|a| a.stem == stem));
    for (army, stem) in [
        (Faction::Soviet, "at_gun_ambush_tactics"),
        (Faction::Soviet, "vehicle_crew_repair_toggle_mp"),
        (Faction::Okw, "heat_shells_ability_mp"),
        (Faction::Wehrmacht, "lay_heavy_at_mine"),
        (Faction::Wehrmacht, "panzer_defensive_smoke"),
    ] {
        assert!(has(army, stem), "{army:?}: {stem}");
    }
}

/// A narrow or a much enlarged window: the way out is in sight, and the way back before it.
#[test]
fn the_header_fits_a_narrow_window() {
    let stats = ArmyStatsDb::defaults();
    let catalog = Catalog::of(&stats);
    let ids = [unit_id(&catalog, Faction::Wehrmacht, GRENADIERS), catalog.all(Category::Commanders).next().unwrap()];
    for (w, h, scale) in [(1280.0, 1024.0, 1.0), (1280.0, 720.0, 1.25), (1366.0, 768.0, 1.25), (1024.0, 768.0, 1.0)] {
        let mut app = book_app(w, h, stats.clone());
        app.world_mut().resource_mut::<UiScale>().0 *= scale;
        turn_to(&mut app, |b| b.set_open(true));
        for id in ids {
            turn_to(&mut app, |b| b.press(BookButton::Jump(id), &catalog));
        }
        let page = with::<BookBody>(&mut app)[0];
        let page = rect_of(app.world(), page).unwrap();
        for way in [BookButton::Back, BookButton::Close] {
            let button = with::<BookButton>(&mut app).into_iter().find(|e| app.world().get(*e) == Some(&way)).unwrap();
            let rect = rect_of(app.world(), button).unwrap();
            assert!(page.contains(rect.min) && page.contains(rect.max), "{w}x{h}: {way:?} {rect:?} in {page:?}");
        }
        assert_eq!(cut_texts(&mut app), Vec::<String>::new(), "{w}x{h}");
    }
}

/// A list that was left at its end shows its beginning once all of it has room.
#[test]
fn a_list_with_room_for_all_is_not_rolled_up() {
    let stats = ArmyStatsDb::defaults();
    let mut app = book_app(1920.0, 1080.0, stats);
    turn_to(&mut app, |b| {
        b.set_open(true);
        b.view.scroll = 500;
    });
    let book = app.world().resource::<Encyclopedia>();
    assert!(book.view.scroll < 500, "{}", book.view.scroll);
    let count = app.world().resource::<Shelf>().0.as_ref().unwrap().list(&book.view).len();
    assert_eq!(book.view.scroll, count.saturating_sub(book.rows()));
}

// ------------------------------------------------------------- passives, cover, pickups

const PENAL_BATTALION: &str = "penal_battalion_mp";
const TOMMIES: &str = "tommy_squad_mp";

/// Issue #169: To the Last Man grows with every soldier lost, from the first star on.
#[test]
fn the_last_men_of_a_penal_battalion_fight_harder() {
    for catalog in catalogs() {
        let penal = unit(&catalog, Faction::Soviet, PENAL_BATTALION);
        let four = [LoadChange::FewerModels; 4];
        let green = |clicks: &[LoadChange]| fielded(&catalog, penal, clicks);
        let veteran = |clicks: &[LoadChange]| green(&[&[LoadChange::Vet(1)], clicks].concat());
        let (full, two) = (veteran(&[]), veteran(&four));
        assert_eq!((full.models, two.models, full.max_models), (6, 2, 6));

        // Four steps: accuracy and cooldown better, fewer hits taken; the game leaves the reload.
        assert!(near(two.main.acc_mid, full.main.acc_mid * 1.04f32.powi(4)), "{} {}", two.main.acc_mid, full.main.acc_mid);
        assert!(near(two.main.cooldown_secs, full.main.cooldown_secs * 0.98f32.powi(4)));
        assert!(near(two.main.reload_secs, full.main.reload_secs));
        assert!(near(two.size, full.size * 0.97f32.powi(4)));
        assert!(near(two.squad_hp, full.squad_hp / 3.0), "nobody is healthier for it");

        // Each of the two does more than one of the six, at every range and along the whole curve.
        let (all, left) = (dps_bands(&full, SOLDIER), dps_bands(&two, SOLDIER));
        assert!(all.iter().zip(left).all(|(six, two)| two / 2.0 > six / 6.0 * 1.12 && two < *six), "{all:?} {left:?}");
        let curve = |it: &Fielded| unit_card(&penal.unit, it, &catalog.targets).dps[0].curve.clone();
        let steps = curve(&full).into_iter().zip(curve(&two)).filter(|(six, _)| *six > 0.0).collect::<Vec<_>>();
        assert!(steps.len() > 10 && steps.iter().all(|(six, two)| two / 2.0 > six / 6.0 * 1.1), "{steps:?}");

        // Without the star the same losses are only losses.
        assert!(near(dps_bands(&green(&four), SOLDIER)[1], dps_bands(&green(&[]), SOLDIER)[1] / 3.0));

        // In words, and only as strong as it is now.
        let said = |it: &Fielded| it.passives.iter().find(|p| p.name.contains("Last Man")).unwrap().clone();
        let (now, before) = (said(&two), said(&full));
        assert!(now.on && now.name.contains("(4 men lost)") && now.words == "+17% accuracy, -8% cooldown, -11% hits taken", "{now:?}");
        assert!(!before.on && before.name.contains("(for every man lost)"), "{before:?}");
        assert!(said(&green(&four)).name.contains("from Vet 1"));
        // Every single loss counts.
        let ladder: Vec<f32> = (0..6).map(|n| veteran(&vec![LoadChange::FewerModels; n]).main.acc_far).collect();
        assert!(ladder.windows(2).all(|w| near(w[1], w[0] * 1.04)), "{ladder:?}");
    }
}

/// Cover is that of the combat code, and Infantry Sections shoot by it.
#[test]
fn cover_shelters_soldiers_and_steadies_infantry_sections() {
    for catalog in catalogs() {
        let grenadiers = unit(&catalog, Faction::Wehrmacht, GRENADIERS);
        let at = |unit: &UnitEntry, cover: Cover| fielded(&catalog, unit, &[LoadChange::Cover(cover)]);
        let [open, light, heavy] = Cover::ALL.map(|cover| at(grenadiers, cover));
        let taken = |it: &Fielded| it.size * it.damage_taken;
        assert!(taken(&light) < taken(&open) && taken(&heavy) < taken(&light), "{} {} {}", taken(&open), taken(&light), taken(&heavy));
        assert_eq!(dps_bands(&open, SOLDIER), dps_bands(&heavy, SOLDIER), "they shoot as before");

        let tommies = unit(&catalog, Faction::British, TOMMIES);
        let (out, behind) = (at(tommies, Cover::Open), at(tommies, Cover::Light));
        use poz2_sim::squads::infantry_sections::{SECTION_OPEN_COOLDOWN_MULT, SECTION_OPEN_RELOAD_MULT};
        assert!(near(out.main.cooldown_secs, behind.main.cooldown_secs * SECTION_OPEN_COOLDOWN_MULT));
        assert!(near(out.main.reload_secs, behind.main.reload_secs * SECTION_OPEN_RELOAD_MULT));
        let (slow, fast) = (dps_bands(&out, SOLDIER)[2], dps_bands(&behind, SOLDIER)[2]);
        assert!(fast > slow * 1.01, "sections fire faster in cover: {slow} {fast}");
        let on = |it: &Fielded, name: &str| it.passives.iter().any(|p| p.on && p.name.starts_with(name));
        assert!(on(&out, "Out of cover") && on(&behind, "In cover") && !on(&out, "In cover"));

        // A hull has none to seek.
        let m5 = unit(&catalog, Faction::Soviet, M5);
        assert_eq!(loaded(&catalog, m5, &[LoadChange::Cover(Cover::Heavy)]).cover, Cover::Open);
    }
}

mod duel_tests;

/// Whatever is said to be in force is in the numbers, and nothing else is, on every card.
#[test]
fn passives_never_break_a_card() {
    for catalog in catalogs() {
        let mut with_some = HashSet::new();
        for unit in &catalog.units {
            for (vet, cover, lost) in [(0, Cover::Open, 0), (1, Cover::Light, 1), (3, Cover::Heavy, 4), (5, Cover::Open, 9)] {
                let mut clicks = vec![LoadChange::Vet(vet), LoadChange::Cover(cover)];
                clicks.extend(vec![LoadChange::FewerModels; lost]);
                let it = fielded(&catalog, unit, &clicks);
                let name = &unit.unit.display_name;
                assert!(it.size > 0.0 && it.speed >= 0.0 && it.squad_hp > 0.0 && it.damage_taken > 0.0, "{name}");
                assert!(it.passives.iter().all(|p| !p.words.is_empty()), "{name}: {:?}", it.passives);
                if !it.passives.is_empty() {
                    with_some.insert(unit.army.display_name());
                }
            }
        }
        assert!(with_some.len() >= 4, "{with_some:?}");
    }
}

/// Take one more, one less, and all of them back.
#[test]
fn pickups_are_put_back_one_by_one() {
    use LoadChange::{ClearPickups, DropPickup, Pickup};
    for catalog in catalogs() {
        let grenadiers = unit(&catalog, Faction::Wehrmacht, GRENADIERS);
        let bren = pickup_at("Bren");
        let two = loaded(&catalog, grenadiers, &[Pickup(bren), Pickup(bren)]);
        assert_eq!(two.picked_up(), "2 Bren");
        let one = loaded(&catalog, grenadiers, &[Pickup(bren), Pickup(bren), DropPickup(bren)]);
        assert_eq!(one.pickups[bren as usize], 1);
        assert_eq!(loaded(&catalog, grenadiers, &[DropPickup(bren)]), Loadout::default());
        assert_eq!(loaded(&catalog, grenadiers, &[Pickup(bren), Pickup(pickup_at("PIAT")), ClearPickups]), Loadout::default());
    }
}

/// The list of pickups lies whole inside the page, no word of it is cut, and its buttons are
/// clear of each other.
fn check_menu(app: &mut App, what: &str) {
    let body = with::<BookBody>(app)[0];
    let page = rect_of(app.world(), body).unwrap();
    let menus = with::<PickupMenu>(app);
    assert_eq!(menus.len(), 1, "{what}");
    let sheet = rect_of(app.world(), menus[0]).expect("the list shows");
    assert!(page.contains(sheet.min) && page.contains(sheet.max), "{what}: {sheet:?} leaves {page:?}");
    let mut boxes: Vec<Rect> = Vec::new();
    for e in with::<Button>(app).into_iter().filter(|e| under(app, *e, menus[0])) {
        let rect = rect_of(app.world(), e).expect("every button of it shows");
        assert!(sheet.contains(rect.min) && sheet.contains(rect.max), "{what}: {rect:?} leaves {sheet:?}");
        assert_eq!(boxes.iter().find(|b| overlap(**b, rect)), None, "{what}: {rect:?} on another button");
        boxes.push(rect);
    }
    assert!(boxes.len() > PICKUPS.len(), "{what}: {}", boxes.len());
    for e in with::<Text>(app).into_iter().filter(|e| under(app, *e, menus[0])) {
        let rect = rect_of(app.world(), e).unwrap();
        assert!(sheet.contains(rect.min) && sheet.contains(rect.max), "{what}: {rect:?} leaves {sheet:?}");
    }
    assert_eq!(cut_texts(app), Vec::<String>::new(), "{what}");
    // It hangs from the rule under the controls, or lies as low as it fits: it cuts no line in two.
    let ledge = with::<PickupLedge>(app)[0];
    let ledge = rect_of(app.world(), ledge).expect("the rule shows");
    let gap = sheet.min.y - ledge.max.y;
    let lowest = page.max.y - sheet.max.y < 60.0;
    assert!((0.0..=PICKUP_GAP + 1.0).contains(&gap) || (gap < 0.0 && lowest), "{what}: {sheet:?} under {ledge:?}");
    // What was pressed, and what stands beside it, can still be pressed.
    let side = app.world().resource::<Encyclopedia>().pickups.unwrap();
    for button in [BookButton::Pickups(Some(side)), BookButton::Load(side, LoadChange::Moving(true))] {
        let at = find_button(app, button).expect("it stays on the page");
        let rect = rect_of(app.world(), at).unwrap();
        assert!(!overlap(rect, sheet), "{what}: the list {sheet:?} covers {button:?} at {rect:?}");
    }
}

/// Issue #169: one button opens the list; in it weapons are taken, stacked, put back and cleared.
#[test]
fn the_pickups_have_a_list_of_their_own() {
    let stats = databases().pop().unwrap();
    let catalog = Catalog::of(&stats);
    let grens = unit_id(&catalog, Faction::Wehrmacht, GRENADIERS);
    let mut app = book_app(1280.0, 720.0, stats);
    show(&mut app, grens, Loadout::default());
    let bren = LoadChange::Pickup(pickup_at("Bren"));
    assert!(!lines(&mut app).iter().any(|l| l == "WEAPON PICKUPS"), "the plain tab does not speak of them");
    click(&mut app, BookButton::Advanced(Side::Shown, true));
    assert_eq!(find_button(&mut app, BookButton::Load(Side::Shown, bren)), None, "nothing of it lies on the sheet");
    assert!(lines(&mut app).iter().any(|l| l == "WEAPON PICKUPS") && lines(&mut app).iter().any(|l| l == "none"));

    click(&mut app, BookButton::Pickups(Some(Side::Shown)));
    check_menu(&mut app, "open");
    click(&mut app, BookButton::Load(Side::Shown, bren));
    click(&mut app, BookButton::Load(Side::Shown, bren));
    check_menu(&mut app, "two taken");
    let load = |app: &App| app.world().resource::<Encyclopedia>().view.load;
    assert_eq!(load(&app).picked_up(), "2 Bren");
    let shown = lines(&mut app);
    assert!(shown.iter().any(|l| l == "2/2 slots") && shown.iter().any(|l| l == "2 Bren"), "{shown:?}");
    // The slots are full: a greyed "+" does nothing, not even let go of what is held.
    click(&mut app, BookButton::Load(Side::Shown, bren));
    assert_eq!(load(&app).picked_up(), "2 Bren");
    click(&mut app, BookButton::Load(Side::Shown, LoadChange::DropPickup(pickup_at("Bren"))));
    assert_eq!(load(&app).picked_up(), "1 Bren");
    click(&mut app, BookButton::Load(Side::Shown, LoadChange::ClearPickups));
    assert_eq!(load(&app), Loadout::default());
    assert_eq!(with::<PickupMenu>(&mut app).len(), 1, "it stays until the reader is done");

    // Escape closes it alone.
    turn_to(&mut app, Encyclopedia::step_back);
    assert!(with::<PickupMenu>(&mut app).is_empty() && app.world().resource::<Encyclopedia>().is_open());
    // The unit that is looked up next does not inherit it.
    click(&mut app, BookButton::Pickups(Some(Side::Shown)));
    turn_to(&mut app, |b| b.press(BookButton::Entry(unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS)), &catalog));
    assert!(with::<PickupMenu>(&mut app).is_empty());
}

/// Side by side each squad has its own, on its own half of the page; in every theme and window.
#[test]
fn the_pickups_fit_both_views_in_every_theme() {
    let stats = databases().pop().unwrap();
    let catalog = Catalog::of(&stats);
    let grens = unit_id(&catalog, Faction::Wehrmacht, GRENADIERS);
    let shock = unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS);
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0)] {
        let mut app = book_app(w, h, stats.clone());
        for id in UiThemeId::ALL {
            app.insert_resource(UiTheme { id });
            turn_to(&mut app, |b| (b.pinned, b.advanced) = (None, [true; 2]));
            show(&mut app, grens, Loadout { vet: 3, fallen: 2, ..Loadout::default() });
            check_page(&mut app, w, h, &format!("{w}x{h} {id:?}"));
            click(&mut app, BookButton::Pickups(Some(Side::Shown)));
            check_menu(&mut app, &format!("{w}x{h} {id:?} one"));
            turn_to(&mut app, |b| (b.pinned, b.pickups) = (Some((shock, Loadout::default())), None));
            check_page(&mut app, w, h, &format!("{w}x{h} {id:?} two"));
            let mut middle = Vec::new();
            for side in [Side::Pinned, Side::Shown] {
                click(&mut app, BookButton::Pickups(Some(side)));
                check_menu(&mut app, &format!("{w}x{h} {id:?} {side:?}"));
                let menu = with::<PickupMenu>(&mut app)[0];
                middle.push(rect_of(app.world(), menu).unwrap().center().x);
                click(&mut app, BookButton::Load(side, LoadChange::Pickup(pickup_at("Bren"))));
                click(&mut app, BookButton::Pickups(None));
            }
            assert!(middle[0] < middle[1], "{middle:?}");
            let book = app.world().resource::<Encyclopedia>().clone();
            assert_eq!((book.pinned.unwrap().1.picked_up(), book.view.load.picked_up()), ("1 Bren".into(), "1 Bren".into()));
        }
    }
}

/// Other tables under the open page, as after a mod was switched on: the same unit is still
/// there, fitted out as it was, and one the mod took away is let go.
#[test]
fn a_page_survives_new_tables() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let (grens, shock) =
            (unit_id(&catalog, Faction::Wehrmacht, GRENADIERS), unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS));
        let load = Loadout { vet: 2, fallen: 1, ..Loadout::default() };
        let mut book = Encyclopedia { pinned: Some((shock, load)), ..Encyclopedia::default() };
        (book.view.entry, book.view.load) = (Some(grens), load);
        let before = book.clone();
        let mut fewer = Catalog::of(&stats);
        fewer.units.retain(|entry| entry.unit.retail_squad != unit(&catalog, Faction::Soviet, SHOCK_TROOPS).unit.retail_squad);
        book.turn_over(&catalog, &fewer);
        assert!(!book.same_page(&before), "it is drawn anew");
        assert_eq!(book.pinned, None);
        assert_eq!(fewer.name(book.view.entry.unwrap()), catalog.name(grens));
        assert_eq!(book.view.load, load);
    }
}

/// A mod that makes the squad smaller, or takes its slots or ranks, keeps no more of the page's
/// calculator than the squad can still have.
#[test]
fn a_kept_loadout_fits_the_squad_of_the_new_tables() {
    let stats = databases().pop().unwrap();
    let catalog = Catalog::of(&stats);
    let grens = unit_id(&catalog, Faction::Wehrmacht, GRENADIERS);
    let bren = LoadChange::Pickup(pickup_at("Bren"));
    let load = Loadout { vet: 3, fallen: 3, ..loaded(&catalog, catalog.unit(grens).unwrap(), &[bren, bren]) };
    assert_eq!(load.picked_up(), "2 Bren");
    let mut book = Encyclopedia { pinned: Some((grens, load)), ..Encyclopedia::default() };
    (book.view.entry, book.view.load) = (Some(grens), load);
    let mut poorer = Catalog::of(&stats);
    let EntryId::Unit(at) = grens else { unreachable!() };
    let entry = &mut poorer.units[usize::from(at)];
    (entry.max_vet, entry.slots, entry.unit.models) = (1, 0, 2);
    book.turn_over(&catalog, &poorer);
    for kept in [book.view.load, book.pinned.unwrap().1] {
        assert_eq!((kept.vet, kept.picked_up(), kept.fallen), (1, String::new(), 1));
    }
}
