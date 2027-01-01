//! The STANDARD and ADVANCED tabs of a unit, and the duel of the comparison (issue #69).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use poz2_sim::Squad;
use poz2_sim::duel_sim::{DuelError, DuelRange, goes_indoors, muster};
use poz2_sim::squads::conditional_passives::{Standing, passives_of, sum_of};

use super::super::dossier::AdvancedBadge;
use super::super::duel::WinBar;
use super::*;

const PARATROOPERS: &str = "paratrooper_squad_mp";
const PANZER_IV: &str = "panzer_iv_squad_mp";
const ZIS3: &str = "m1942_zis-3_76mm_at_gun_squad_mp";

fn squad_of(stats: &ArmyStatsDb, catalog: &Catalog, unit: &UnitEntry, load: &Loadout) -> Result<Squad, DuelError> {
    muster(stats, &load.duellist(unit, catalog))
}

/// The loadouts worth a look on `unit`: as it comes, and each setting by itself.
fn settings(catalog: &Catalog, unit: &UnitEntry) -> Vec<Loadout> {
    let top = LoadChange::Vet(unit.max_vet);
    let one = |change: LoadChange| loaded(catalog, unit, &[top, change]);
    let mut out = vec![Loadout::default(), loaded(catalog, unit, &[top]), one(LoadChange::FewerModels)];
    out.extend((0..unit.options.len()).map(|at| one(LoadChange::Upgrade(at as u8))));
    out.extend((0..unit.buffs.len()).map(|at| one(LoadChange::Buff(at as u8))));
    out.extend((0..unit.support.len()).map(|at| one(LoadChange::Support(at as u8))));
    if takes_pickups(unit) {
        out.push(one(LoadChange::Pickup(pickup_at("Bren"))));
    }
    out.dedup();
    out
}

/// The figures on the card are those of the squad that goes into the duel, whatever is switched on.
#[test]
fn live_the_card_shows_the_squad_that_fights() {
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    let (mut tried, mut wrong) = (0, Vec::new());
    for unit in &catalog.units {
        // Guns on a site and barrage trucks have rules of their own for what they fire.
        for load in settings(&catalog, unit) {
            let (card, sq) = (field(&catalog, unit, &load), squad_of(stats, &catalog, unit, &load).unwrap());
            tried += 1;
            let mods = sq.vet_mods();
            let w = &sq.weapon;
            let pen = (w.pen_near + mods.live.penetration_add) * mods.penetration_mult;
            // What hangs on the ground it stands on comes with the first steps of the fight.
            let held = |stem: &str| load.fitted(unit).any(|o| o.stem == stem);
            let standing = Standing { vet: load.vet, members: card.models as u8, in_cover: load.cover != Cover::Open, halted: !load.moving };
            let mut ground = sum_of(&passives_of(&unit.unit.retail_squad, &w.weapon_stem, held), &standing);
            load.fitted(unit).for_each(|o| ground.combine(&o.covered[usize::from(load.cover == Cover::Open)]));
            let figures = [
                ("models", card.models as f32, sq.models as f32),
                ("health", card.hp_per_model, sq.hp_per_model),
                ("armor", card.armor.0, mods.armor(sq.armor_front)),
                ("range", card.main.range_far, mods.weapon_range(w.range_far)),
                ("damage", card.main.damage, (w.damage + mods.damage_add) * mods.damage_mult),
                ("penetration", card.main.pen_near, pen),
                ("reload", card.main.reload_secs, w.reload_secs * mods.reload_mult * ground.reload_mult),
            ];
            let set: Vec<String> = load.fitted(unit).map(|o| o.stem.clone()).chain(load.switched_on(unit).map(|b| b.option.key.clone())).collect();
            for (what, says, is) in figures {
                if (says - is).abs() > 0.01 * is.abs().max(0.5) {
                    wrong.push(format!("{} vet {} {set:?}: {what} {says}, not {is}", unit.unit.retail_squad, load.vet));
                }
            }
        }
    }
    println!("{tried} loadouts, {} figures differ", wrong.len());
    assert!(tried > 1000, "{tried}");
    assert!(wrong.is_empty(), "{} of {tried}:\n{}", wrong.len(), wrong[..wrong.len().min(60)].join("\n"));
}

/// Everything the ADVANCED tab offers can be staged, and what it does not offer cannot.
#[test]
fn live_a_building_is_offered_to_whoever_goes_in() {
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    for unit in &catalog.units {
        let mut side = Loadout::default().duellist(unit, &catalog);
        side.cover = poz2_sim::duel_sim::DuelCover::Building;
        let name = &unit.unit.retail_squad;
        assert_eq!(muster(stats, &side).is_ok(), goes_indoors(&unit.unit), "{name}");
        let load = loaded(&catalog, unit, &[LoadChange::Cover(Cover::Building)]);
        assert!(load.cover == Cover::Open || goes_indoors(&unit.unit), "{name}");
    }
}

#[test]
fn a_buff_changes_the_figures_while_it_is_on() {
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    let at = |list: &[Buff], name: &str| list.iter().position(|b| b.option.name.contains(name)).unwrap_or_else(|| panic!("no {name}")) as u8;
    // The Paratroopers' Tactical Assault is there for the Thompsons only.
    let paras = unit(&catalog, Faction::UsForces, PARATROOPERS);
    let assault = at(&paras.buffs, "Tactical Assault");
    assert!(loaded(&catalog, paras, &[]).buff_barred(paras, assault as usize).unwrap().starts_with("needs"));
    assert_eq!(loaded(&catalog, paras, &[LoadChange::Buff(assault)]), Loadout::default());
    let thompson = option_at(paras, "thompson");
    let armed = [LoadChange::Upgrade(thompson), LoadChange::Buff(assault)];
    let (without, with) = (fielded(&catalog, paras, &armed[..1]), fielded(&catalog, paras, &armed));
    assert!(with.passives.iter().any(|p| p.on && p.name.contains("Tactical Assault")), "{:?}", with.passives);
    assert_ne!((with.speed, with.size, dps_bands(&with, SOLDIER)), (without.speed, without.size, dps_bands(&without, SOLDIER)));
    // Sold with the guns it needs.
    let sold = loaded(&catalog, paras, &[armed[0], armed[1], armed[0]]);
    assert_eq!(sold, Loadout::default());

    // A commander's order, in the ranks of the army that has it alone.
    let volks = unit(&catalog, Faction::Okw, "volksgrenadier_squad_mp");
    let order = LoadChange::Support(at(&volks.support, "Fatherland"));
    let (plain, lit) = (fielded(&catalog, volks, &[]), fielded(&catalog, volks, &[order]));
    assert_ne!((plain.size, plain.damage_taken, dps_bands(&plain, SOLDIER)), (lit.size, lit.damage_taken, dps_bands(&lit, SOLDIER)));
    assert_eq!(loaded(&catalog, volks, &[order]).advanced(), 1);
    let grens = unit(&catalog, Faction::Wehrmacht, GRENADIERS);
    assert!(grens.support.iter().all(|b| !b.option.name.contains("Fatherland")));
    // One officer gives his aura at one rank.
    let inspired: Vec<u8> = (0..grens.support.len()).filter(|i| grens.support[*i].option.name.contains("Inspiring")).map(|i| i as u8).collect();
    assert_eq!(inspired.len(), 2);
    let told: Vec<_> = inspired.iter().map(|i| grens.support[*i as usize].told_apart(&grens.support)).collect();
    assert!(told[0] != told[1] && told.iter().flatten().all(|t| t.starts_with("Vet ")), "{told:?}");
    let both = loaded(&catalog, grens, &[LoadChange::Support(inspired[0]), LoadChange::Support(inspired[1])]);
    assert!(!both.supported(inspired[0] as usize) && both.supported(inspired[1] as usize));
}

#[test]
fn who_moves_neither_digs_in_nor_sits_in_a_house() {
    for catalog in catalogs() {
        let grens = unit(&catalog, Faction::Wehrmacht, GRENADIERS);
        let inside = [LoadChange::Moving(true), LoadChange::Cover(Cover::Building)];
        assert!(!loaded(&catalog, grens, &inside).moving);
        let out = loaded(&catalog, grens, &[inside[1], inside[0]]);
        assert!(out.moving && out.cover == Cover::Open);
        let kept = loaded(&catalog, grens, &[LoadChange::Cover(Cover::Light), inside[0]]);
        assert!(kept.moving && kept.cover == Cover::Light);
        for unit in &catalog.units {
            for (at, _) in unit.buffs.iter().enumerate().filter(|(_, buff)| buff.option.still) {
                let change = LoadChange::Buff(at as u8);
                let load = loaded(&catalog, unit, &[LoadChange::Vet(5), change, LoadChange::Moving(true)]);
                assert!(!load.moving || !load.buffed(at), "{}", unit.unit.display_name);
                let load = loaded(&catalog, unit, &[LoadChange::Vet(5), LoadChange::Moving(true), change]);
                assert!(!load.moving || !load.buffed(at), "{}", unit.unit.display_name);
            }
        }
        // They hit less on the move, and a gun crew does not fire at all.
        let fire = |stem: &str, army: Faction, clicks: &[LoadChange]| dps_bands(&fielded(&catalog, self::unit(&catalog, army, stem), clicks), SOLDIER);
        let (halted, moving) = (fire(GRENADIERS, Faction::Wehrmacht, &[]), fire(GRENADIERS, Faction::Wehrmacht, &[LoadChange::Moving(true)]));
        assert!(moving.iter().zip(halted).all(|(m, h)| *m < h), "{moving:?} {halted:?}");
        assert!(fire(MG42, Faction::Wehrmacht, &[])[1] > 1.0);
        assert_eq!(fire(MG42, Faction::Wehrmacht, &[LoadChange::Moving(true)]), [0.0; 3]);
        // A roof is better than none.
        let roof = fielded(&catalog, grens, &[LoadChange::Cover(Cover::Building)]);
        let open = fielded(&catalog, grens, &[]);
        assert!(roof.size * roof.damage_taken < open.size * open.damage_taken);
    }
}

/// The plain tab is the one a page opens with, and the other one says from behind it what is set.
#[test]
fn the_advanced_tab_says_that_something_is_set() {
    let stats = databases().pop().unwrap();
    let catalog = Catalog::of(&stats);
    let grens = unit_id(&catalog, Faction::Wehrmacht, GRENADIERS);
    let mut app = book_app(1280.0, 720.0, stats);
    show(&mut app, grens, Loadout::default());
    let tab = |on| BookButton::Advanced(Side::Shown, on);
    let load = |change| BookButton::Load(Side::Shown, change);
    let has = |app: &mut App, words: &str| lines(app).iter().any(|l| l == words);
    assert!(has(&mut app, "STANDARD") && has(&mut app, "ADVANCED") && has(&mut app, "COVER") && !has(&mut app, "HALTED"));
    assert!(with::<AdvancedBadge>(&mut app).is_empty());

    click(&mut app, load(LoadChange::Cover(Cover::Heavy)));
    click(&mut app, load(LoadChange::Vet(2)));
    assert!(with::<AdvancedBadge>(&mut app).is_empty(), "cover and veterancy are its own");

    click(&mut app, tab(true));
    assert!(has(&mut app, "HALTED") && !has(&mut app, "COVER"));
    click(&mut app, load(LoadChange::Moving(true)));
    click(&mut app, BookButton::Pickups(Some(Side::Shown)));
    click(&mut app, load(LoadChange::Pickup(pickup_at("Bren"))));
    click(&mut app, BookButton::Pickups(None));
    click(&mut app, tab(false));
    assert_eq!(with::<AdvancedBadge>(&mut app).len(), 1);
    assert!(has(&mut app, "2 ON"), "{:?}", lines(&mut app));
    click(&mut app, tab(true));
    click(&mut app, load(LoadChange::Moving(false)));
    assert!(has(&mut app, "1 ON"));
    click(&mut app, BookButton::Pickups(Some(Side::Shown)));
    click(&mut app, load(LoadChange::DropPickup(pickup_at("Bren"))));
    click(&mut app, BookButton::Pickups(None));
    assert!(with::<AdvancedBadge>(&mut app).is_empty());

    // The next unit starts on the plain one again.
    turn_to(&mut app, |b| b.press(BookButton::Entry(unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS)), &catalog));
    assert!(has(&mut app, "COVER"));
}

/// The list of pickups hangs under all of the controls, however many orders there are.
#[test]
fn the_list_of_pickups_covers_no_control() {
    let stats = databases().pop().unwrap();
    let catalog = Catalog::of(&stats);
    let most = catalog.units.iter().filter(|u| takes_pickups(u)).max_by_key(|u| u.support.len()).unwrap();
    let id = unit_id(&catalog, most.army, &most.unit.retail_squad);
    let order = BookButton::Load(Side::Shown, LoadChange::Support(0));
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0)] {
        let mut app = book_app(w, h, stats.clone());
        show(&mut app, id, Loadout::default());
        click(&mut app, BookButton::Advanced(Side::Shown, true));
        assert!(find_button(&mut app, order).is_some());
        click(&mut app, BookButton::Pickups(Some(Side::Shown)));
        let menu = with::<PickupMenu>(&mut app)[0];
        let menu = rect_of(app.world(), menu).unwrap();
        for button in with::<CardButton>(&mut app) {
            let what = app.world().get::<CardButton>(button).unwrap().0;
            let control = matches!(what, BookButton::Advanced(..) | BookButton::Pickups(Some(_)))
                || matches!(what, BookButton::Load(_, LoadChange::Support(_) | LoadChange::Moving(_) | LoadChange::Cover(_)));
            let Some(rect) = rect_of(app.world(), button).filter(|_| control) else { continue };
            assert!(!overlap(menu, rect), "{w}x{h}: {what:?} {rect:?} under {menu:?}");
        }
        click(&mut app, BookButton::Pickups(None));
        assert!(find_button(&mut app, order).is_some());
    }
}

/// Run frames until the duel is over.
fn fight_out(app: &mut App) {
    let begun = Instant::now();
    while app.world().resource::<Encyclopedia>().duel_runs() {
        assert!(begun.elapsed() < Duration::from_secs(120), "the duel never ends");
        app.update();
        std::thread::sleep(Duration::from_millis(2));
    }
    settle(app);
}

const RUN: BookButton = BookButton::Duel(DuelPress::Run);

fn closing() -> u8 {
    DuelRange::PRESETS.iter().position(|range| *range == DuelRange::ClosingIn).unwrap() as u8
}

/// The widths of the two sides of the bar, as shares of it.
fn bar_shares(app: &mut App) -> [f32; 2] {
    let parts: BTreeMap<u8, f32> = with::<WinBar>(app)
        .into_iter()
        .filter_map(|e| {
            let place = match app.world().get::<WinBar>(e).unwrap() {
                WinBar::Whole => 0,
                WinBar::Won(Side::Pinned) => 1,
                WinBar::Won(Side::Shown) => 2,
            };
            Some((place, app.world().get::<ComputedNode>(e)?.size().x))
        })
        .collect();
    [parts[&1] / parts[&0], parts[&2] / parts[&0]]
}

/// Asked for, fought, shown; out of date once anything is another one, and good again once it is
/// not.
#[test]
fn a_duel_is_fought_shown_and_outdated() {
    for stats in databases() {
        let catalog = Catalog::of(&stats);
        let (shock, grens) = (unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS), unit_id(&catalog, Faction::Wehrmacht, GRENADIERS));
        let mut app = book_app(1280.0, 720.0, stats);
        turn_to(&mut app, |b| b.pinned = Some((shock, Loadout::default())));
        show(&mut app, grens, Loadout::default());
        let said = |app: &mut App, words: &str| lines(app).iter().any(|l| l.contains(words));
        assert!(said(&mut app, "DUEL SIMULATOR") && said(&mut app, "SIMULATE DUEL (20x)") && with::<WinBar>(&mut app).is_empty());

        click(&mut app, BookButton::Duel(DuelPress::Range(0)));
        turn_to(&mut app, |b| b.press(RUN, &catalog));
        fight_out(&mut app);
        assert!(said(&mut app, "20 \u{2013} 0 \u{b7} 100%"), "{:?}", lines(&mut app));
        assert!(said(&mut app, "wins with") && said(&mut app, "s a fight") && said(&mut app, "Damage a fight"));
        let shares = bar_shares(&mut app);
        assert!((shares[0] - 1.0).abs() < 0.01 && shares[1] < 0.01, "{shares:?}");

        // Another range, another fight; the same range again, the same result.
        click(&mut app, BookButton::Duel(DuelPress::Range(3)));
        assert!(said(&mut app, "has changed since"));
        click(&mut app, BookButton::Duel(DuelPress::Range(0)));
        assert!(!said(&mut app, "has changed since") && said(&mut app, "wins with"));
        // And with either of the units.
        for side in [Side::Pinned, Side::Shown] {
            click(&mut app, BookButton::Load(side, LoadChange::Cover(Cover::Heavy)));
            assert!(said(&mut app, "has changed since") && !said(&mut app, "wins with"), "{side:?}");
            click(&mut app, BookButton::Load(side, LoadChange::Cover(Cover::Open)));
            assert!(said(&mut app, "wins with"), "{side:?}");
        }
        // The sides change places, and so does the result.
        click(&mut app, BookButton::Swap);
        assert!(said(&mut app, "0 \u{2013} 20 \u{b7} 100%") && !said(&mut app, "has changed since"), "{:?}", lines(&mut app));
        let shares = bar_shares(&mut app);
        assert!(shares[0] < 0.01 && (shares[1] - 1.0).abs() < 0.01, "{shares:?}");

        // A third unit has no result yet.
        turn_to(&mut app, |b| b.press(BookButton::Entry(unit_id(&catalog, Faction::Soviet, CONSCRIPTS)), &catalog));
        assert!(with::<WinBar>(&mut app).is_empty());
    }
}

/// While they fight the strip says so, and a fight nobody waits for is given up.
#[test]
fn a_duel_that_is_no_longer_wanted_is_given_up() {
    let stats = databases().pop().unwrap();
    let catalog = Catalog::of(&stats);
    let (shock, grens) = (unit_id(&catalog, Faction::Soviet, SHOCK_TROOPS), unit_id(&catalog, Faction::Wehrmacht, GRENADIERS));
    let mut app = book_app(1280.0, 720.0, stats);
    turn_to(&mut app, |b| b.pinned = Some((shock, Loadout::default())));
    show(&mut app, grens, Loadout::default());
    let ask = |app: &mut App| {
        app.world_mut().resource_mut::<Encyclopedia>().press(RUN, &catalog);
        app.update();
        app.update();
    };
    for leave in [
        BookButton::Load(Side::Shown, LoadChange::Vet(1)),
        BookButton::Load(Side::Pinned, LoadChange::FewerModels),
        BookButton::Duel(DuelPress::Range(closing())),
        BookButton::Entry(unit_id(&catalog, Faction::Soviet, CONSCRIPTS)),
        BookButton::Unpin,
    ] {
        ask(&mut app);
        assert!(app.world().resource::<Encyclopedia>().duel_runs(), "{leave:?}");
        assert!(lines(&mut app).iter().any(|l| l == "Simulating..."), "{leave:?}");
        assert!(find_button(&mut app, RUN).is_none(), "it cannot be asked for twice");
        turn_to(&mut app, |b| b.press(leave, &catalog));
        assert!(!app.world().resource::<Encyclopedia>().duel_runs(), "{leave:?}");
        assert!(with::<WinBar>(&mut app).is_empty(), "{leave:?}");
    }
    // With the window gone nobody waits either, and new tables start afresh.
    turn_to(&mut app, |b| b.pinned = Some((shock, Loadout::default())));
    ask(&mut app);
    turn_to(&mut app, |b| b.set_open(false));
    assert!(!app.world().resource::<Encyclopedia>().duel_runs());
    turn_to(&mut app, |b| b.set_open(true));
    ask(&mut app);
    turn_to(&mut app, |b| b.turn_over(&catalog, &catalog));
    assert!(!app.world().resource::<Encyclopedia>().duel_runs());
}

/// What decides a fight of armor is said, and that a unit that cannot hurt the other draws.
#[test]
fn live_the_notes_say_what_decided_it() {
    let Some(stats) = live() else { return };
    let catalog = Catalog::of(stats);
    let mut app = book_app(1280.0, 720.0, stats.clone());
    for (held, shown, range, words) in [
        ((Faction::Soviet, ZIS3), (Faction::Wehrmacht, PANZER_IV), 3, "go through"),
        ((Faction::Soviet, CONSCRIPTS), (Faction::Wehrmacht, MG42), 3, "is pinned in"),
        ((Faction::Soviet, SHOCK_TROOPS), (Faction::Wehrmacht, GRENADIERS), 4, "Nobody wins"),
    ] {
        let id = |(army, stem)| unit_id(&catalog, army, stem);
        turn_to(&mut app, |b| b.pinned = Some((id(held), Loadout::default())));
        show(&mut app, id(shown), Loadout::default());
        turn_to(&mut app, |b| {
            b.press(BookButton::Duel(DuelPress::Range(range)), &catalog);
            b.press(RUN, &catalog);
        });
        fight_out(&mut app);
        assert!(lines(&mut app).iter().any(|l| l.contains(words)), "{words}: {:?}", lines(&mut app));
    }
}

/// Both tabs with everything on them, and a fought duel, in every theme at both sizes, in the whole
/// window and in the floating one.
#[test]
fn the_tabs_and_the_duel_fit_in_every_theme() {
    let stats = databases().pop().unwrap();
    let catalog = Catalog::of(&stats);
    let fitted = |army, stem: &str| {
        let unit = unit(&catalog, army, stem);
        let mut clicks = vec![LoadChange::Vet(5), LoadChange::Upgrade(0), LoadChange::Moving(true)];
        clicks.extend((0..unit.buffs.len()).map(|at| LoadChange::Buff(at as u8)));
        clicks.extend((0..unit.support.len()).map(|at| LoadChange::Support(at as u8)));
        (unit_id(&catalog, army, stem), loaded(&catalog, unit, &clicks))
    };
    let (cons, paras) = (fitted(Faction::Soviet, CONSCRIPTS), fitted(Faction::UsForces, PARATROOPERS));
    for (w, h) in [(1280.0, 720.0), (1920.0, 1080.0)] {
        let mut app = book_app(w, h, stats.clone());
        for (at, id) in UiThemeId::ALL.into_iter().enumerate() {
            app.insert_resource(UiTheme { id });
            for advanced in [false, true] {
                turn_to(&mut app, |b| (b.pinned, b.advanced) = (None, [advanced; 2]));
                show(&mut app, paras.0, paras.1);
                check_page(&mut app, w, h, &format!("{w}x{h} {id:?} advanced {advanced}"));
                turn_to(&mut app, |b| b.pinned = Some(cons));
                check_page(&mut app, w, h, &format!("{w}x{h} {id:?} advanced {advanced}, two"));
            }
            if at == 0 {
                turn_to(&mut app, |b| b.press(RUN, &catalog));
                check_page(&mut app, w, h, &format!("{w}x{h} {id:?} running"));
                fight_out(&mut app);
            }
            assert_eq!(with::<WinBar>(&mut app).len(), 3, "the result is kept");
            check_page(&mut app, w, h, &format!("{w}x{h} {id:?} result"));
            turn_to(&mut app, |b| b.duel.set_range(5));
            check_page(&mut app, w, h, &format!("{w}x{h} {id:?} outdated"));
            turn_to(&mut app, |b| b.duel.set_range(2));
            turn_to(&mut app, |b| b.floats = true);
            check_page(&mut app, w, h, &format!("{w}x{h} {id:?} floating"));
            turn_to(&mut app, |b| b.floats = false);
        }
    }
}

/// No unit's tabs hold a caption that is cut, alone or in half the page.
#[test]
fn the_tabs_of_every_unit_fit() {
    let stats = databases().pop().unwrap();
    let catalog = Catalog::of(&stats);
    let (w, h) = (1280.0, 720.0);
    let mut app = book_app(w, h, stats);
    let all: Vec<EntryId> = catalog.all(Category::Units).collect();
    for pair in all.chunks(2) {
        for advanced in [false, true] {
            turn_to(&mut app, |b| {
                b.open = true;
                (b.pinned, b.advanced) = (Some((pair[0], Loadout::default())), [advanced; 2]);
                b.view = View { entry: pair.last().copied(), ..View::default() };
            });
            check_page(&mut app, w, h, &format!("{} and {}, advanced {advanced}", catalog.name(pair[0]), catalog.name(*pair.last().unwrap())));
        }
    }
}
