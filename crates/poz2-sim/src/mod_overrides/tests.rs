//! Mod packs against the offline stats, the example mod in `mods/examples`, and whole
//! matches with a pack in play. The live test skips when no CoH2 install is found.
use std::path::Path;

use poz2_vfs::{ModDependency, ModOverrideFile, ModPackDiscovery, ModPackManifest, ModVersion};

use super::*;
use crate::custom_factions::FactionSide;
use crate::{
    BuildingKind, MatchSetup, PlayerController, SimCommand, SimWorld, TacticalAiController,
};
use crate::gameplay_tests;

fn version(major: u32) -> ModVersion {
    ModVersion {
        major,
        minor: 0,
        patch: 0,
    }
}

fn pack_of(id: &str, kind: ModPackKind, files: &[(&str, &str)]) -> NativeModPack {
    NativeModPack {
        manifest: ModPackManifest {
            format: 1,
            id: id.into(),
            name: id.into(),
            version: version(1),
            author: String::new(),
            description: String::new(),
            kind,
            dependencies: Vec::new(),
            overrides: files.iter().map(|(path, _)| path.to_string()).collect(),
        },
        root: Default::default(),
        files: files
            .iter()
            .map(|(path, text)| ModOverrideFile {
                path: path.to_string(),
                text: text.to_string(),
            })
            .collect(),
        content_hash: format!("hash of {id}"),
    }
}

fn tuning(text: &str) -> NativeModPack {
    pack_of("test", ModPackKind::Tuning, &[("a.toml", text)])
}

fn applied(text: &str) -> (ArmyStatsDb, ModApplyReport) {
    let mut db = ArmyStatsDb::defaults();
    let report = db.apply_mod_pack(&tuning(text)).unwrap();
    (db, report)
}

/// The error of a pack, after checking that it changed nothing.
fn refused(pack: &NativeModPack) -> String {
    let mut db = ArmyStatsDb::defaults();
    let before = dump(&db);
    let error = db.apply_mod_pack(pack).unwrap_err().to_string();
    assert_eq!(dump(&db), before, "a refused pack left changes: {error}");
    error
}

fn dump(db: &ArmyStatsDb) -> serde_json::Value {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut db = db.clone();
    out.insert("mods".into(), format!("{:?}", db.mods));
    out.insert("t70".into(), format!("{:?}", db.live_t70));
    let mut abilities: Vec<String> = db
        .doctrine_abilities
        .values()
        .map(|a| format!("{a:?}"))
        .collect();
    abilities.extend(db.commander_abilities.values().map(|a| format!("{a:?}")));
    abilities.sort();
    out.insert("abilities".into(), abilities.concat());
    let mut squads: Vec<String> = db
        .blueprints_mut()
        .iter()
        .map(|b| format!("{b:?}"))
        .collect();
    squads.sort();
    out.insert("squads".into(), squads.concat());
    serde_json::to_value(out).unwrap()
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 * b.abs().max(1.0)
}

#[test]
fn numbers_replace_and_percentages_scale() {
    let base = ArmyStatsDb::defaults().aef_riflemen;
    let (db, report) = applied(
        r#"
        [squads.riflemen]
        display_name = "Rifles"
        cost_mp = 251.4
        cost_mun = 15
        cost_fuel = 5
        popcap = "+50%"
        models = 7
        hp_per_model = "+25%"
        sight = "x1.2"
        speed = "-10%"
        armor = 2
        armor_rear = 1.5
        target_size = "-20%"
        reinforce_cost_mp = 33
        "#,
    );
    let bp = &db.aef_riflemen;
    assert_eq!(report.squads_changed, [base.retail_squad.as_str()]);
    assert_eq!(bp.display_name, "Rifles");
    // Prices are whole.
    assert_eq!((bp.cost_mp, bp.cost_mun, bp.cost_fuel), (251.0, 15.0, 5.0));
    assert_eq!(bp.popcap, (base.popcap as f64 * 1.5).round() as u32);
    assert_eq!(bp.models, 7);
    assert!(close(bp.hp_per_model, base.hp_per_model * 1.25));
    assert!(close(bp.vision_radius, base.vision_radius * 1.2));
    assert!(close(bp.speed, base.speed * 0.9));
    // `armor` sets both sides, then the single side applies.
    assert_eq!((bp.armor_front, bp.armor_rear), (2.0, 1.5));
    assert!(close(bp.target_size, base.target_size * 0.8));
    assert_eq!(bp.reinforce_cost_mp, 33.0);
    // Nothing else moved.
    let plain = ArmyStatsDb::defaults();
    assert_eq!(
        format!("{:?}", db.german_grenadier),
        format!("{:?}", plain.german_grenadier)
    );
}

#[test]
fn a_squads_weapon_changes_for_that_squad_only() {
    let base = ArmyStatsDb::defaults().german_grenadier.weapon;
    let (db, _) = applied(
        r#"
        [squads.grenadier.weapon]
        damage = "+50%"
        range = "+20%"
        accuracy = "x0.5"
        accuracy_far = 0.4
        penetration = "+100%"
        cooldown_secs = "-50%"
        reload_secs = 3
        mag_size = 12
        suppression = 0.02
        "#,
    );
    let w = &db.german_grenadier.weapon;
    assert!(close(w.damage, base.damage * 1.5));
    assert!(close(w.range_far, base.range_far * 1.2));
    assert!(close(w.range_near, base.range_near * 1.2));
    assert!(close(w.acc_near, base.acc_near * 0.5));
    assert!(close(w.acc_far, 0.4));
    assert!(close(w.pen_mid, base.pen_mid * 2.0));
    assert!(close(w.cooldown_secs, base.cooldown_secs * 0.5));
    assert_eq!((w.reload_secs, w.mag_size), (3.0, 12));
    assert!(close(w.suppression_per_shot, 0.02));
}

#[test]
fn a_weapon_entry_reaches_every_copy_of_the_weapon() {
    let stem = "panzerschreck_atw_mp";
    let mut db = ArmyStatsDb::defaults();
    let base = db.slot_weapon(stem).unwrap();
    // One squad carries it as its main weapon, one as a second.
    db.soviet_guards.weapon = base.clone();
    db.soviet_guards.spawn_weapons[0].weapon = base.clone();
    let text = format!("[weapons.{stem}]\ndamage = \"+10%\"\nrange_near = 1\n");
    let report = db.apply_mod_pack(&tuning(&text)).unwrap();
    assert_eq!(report.weapons_changed, [stem]);
    for w in [
        &db.slot_weapon(stem).unwrap(),
        &db.soviet_guards.weapon,
        &db.soviet_guards.spawn_weapons[0].weapon,
    ] {
        assert!(close(w.damage, base.damage * 1.1));
        assert_eq!(w.range_near, 1.0);
    }
}

#[test]
fn a_changed_squad_trains_at_its_new_price_wherever_it_is_listed() {
    // Commander units are repriced to the retail roster when a building trains them.
    for build in crate::COMMANDER_BUILDS {
        let id = build.unit.sbps;
        let base = ArmyStatsDb::defaults().roster_blueprint(&build.unit);
        let (db, _) = applied(&format!(
            "[squads.{id}]\ncost_mp = 123\npopcap = 9\nspeed = \"x0.5\""
        ));
        let bp = db.roster_blueprint(&build.unit);
        assert_eq!((bp.cost_mp, bp.popcap), (123.0, 9), "{id}");
        assert!(close(bp.speed, base.speed * 0.5), "{id}");
    }
}

#[test]
fn the_t70_can_be_changed_and_copied() {
    let (db, _) = applied(
        "[squads.t-70m_mp]\ncost_mp = 111\n[squads.new_t70]\nbase = \"t-70m_mp\"\ncost_fuel = 7",
    );
    let trained = variant_blueprint(&db, UnitVariant::T70);
    assert_eq!(trained.cost_mp, 111.0);
    let copy = db.squad_blueprint("new_t70").unwrap();
    assert_eq!((copy.cost_mp, copy.cost_fuel), (111.0, 7.0));
}

#[test]
fn new_squads_copy_their_base_after_the_pack_changed_it() {
    // The grandchild sorts first, so the entries' order cannot be what makes this work.
    let (db, report) = applied(
        r#"
        [squads.a_veterans]
        base = "z_light"
        display_name = "Veterans"
        hp_per_model = "+100%"
        [squads.z_light]
        base = "grenadier"
        models = 3
        [squads.grenadier]
        hp_per_model = 50
        "#,
    );
    assert_eq!(report.squads_added, ["a_veterans", "z_light"]);
    let retail = db.german_grenadier.retail_squad.clone();
    let bp = db.squad_blueprint("a_veterans").unwrap();
    assert_eq!(bp.retail_squad, "a_veterans");
    assert_eq!((bp.models, bp.hp_per_model), (3, 100.0));
    assert_eq!(db.mods.added_squads["a_veterans"], retail);
    // It keeps the command card, and the base is only what the pack made it.
    assert_eq!(
        db.squad_kits["a_veterans"].abilities,
        db.squad_kits[&retail].abilities
    );
    assert_eq!(db.german_grenadier.hp_per_model, 50.0);
    assert_eq!(
        db.german_grenadier.models,
        ArmyStatsDb::defaults().german_grenadier.models
    );
}

#[test]
fn commander_abilities_change_on_the_card_and_in_the_older_handler() {
    let plain = ArmyStatsDb::defaults();
    let kind = CommanderAbilityKind::SectorArtillery;
    let path = RETAIL_COMMANDERS
        .iter()
        .flat_map(|c| &c.abilities)
        .find(|slot| slot.sim_kind == Some(kind))
        .unwrap()
        .rgd_path;
    let base = &plain.doctrine_abilities[path];
    for name in ["SectorArtillery", path, sbps_stem(path)] {
        let (db, _) = applied(&format!(
            "[commander_abilities.\"{name}\"]\ncp_required = 3\ncost_mun = \"+50%\"\nrecharge_secs = 40"
        ));
        let card = &db.doctrine_abilities[path];
        assert_eq!((card.cp_required, card.recharge_secs), (3, 40.0), "{name}");
        assert_eq!(card.cost_mun, (base.cost_mun * 1.5).round(), "{name}");
        let older = db.commander_ability(kind).unwrap();
        assert_eq!(
            (older.cp_required, older.recharge_secs),
            (3, 40.0),
            "{name}"
        );
    }
}

#[test]
fn a_call_in_priced_by_its_squads_gets_a_price_of_its_own() {
    let mut db = ArmyStatsDb::defaults();
    let row = crate::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .find(|row| row.squads.len() == 1 && matches!(row.effect(), DoctrineEffect::CallIn { .. }))
        .unwrap();
    db.doctrine_abilities
        .get_mut(row.rgd_path)
        .unwrap()
        .priced_by_squads = true;
    db.doctrine_units.get_mut(row.squads[0]).unwrap().cost_mp = 200.0;
    let text = format!(
        "[commander_abilities.\"{}\"]\ncost_mp = \"+10%\"",
        row.rgd_path
    );
    db.apply_mod_pack(&tuning(&text)).unwrap();
    let spec = &db.doctrine_abilities[row.rgd_path];
    assert_eq!((spec.cost_mp, spec.priced_by_squads), (220.0, false));
}

#[test]
fn packs_build_on_each_other_in_load_order() {
    let set = pack_of(
        "set",
        ModPackKind::Balance,
        &[("a.toml", "squads.riflemen.cost_mp = 200")],
    );
    let more = pack_of(
        "more",
        ModPackKind::Balance,
        &[("a.toml", "squads.riflemen.cost_mp = \"+50%\"")],
    );
    let cost = |packs: &[NativeModPack]| {
        let mut db = ArmyStatsDb::defaults();
        db.apply_mod_packs(packs).unwrap();
        (db.aef_riflemen.cost_mp, db.mods.set_hash())
    };
    let (first, second) = (
        cost(&[set.clone(), more.clone()]),
        cost(&[more.clone(), set.clone()]),
    );
    assert_eq!((first.0, second.0), (300.0, 200.0));
    assert_ne!(first.1, second.1);

    // One call or two, the result is the same.
    let mut db = ArmyStatsDb::defaults();
    db.apply_mod_pack(&set).unwrap();
    db.apply_mod_pack(&more).unwrap();
    assert_eq!((db.aef_riflemen.cost_mp, db.mods.set_hash()), first);
    assert!(
        db.apply_mod_pack(&set)
            .unwrap_err()
            .to_string()
            .contains("already applied")
    );

    // A later bad pack undoes the good one before it.
    let bad = pack_of(
        "bad",
        ModPackKind::Balance,
        &[("a.toml", "squads.riflemen.models = 0")],
    );
    let mut db = ArmyStatsDb::defaults();
    let before = dump(&db);
    assert!(db.apply_mod_packs(&[set.clone(), bad]).is_err());
    assert_eq!(dump(&db), before);

    let mut needy = more;
    needy.manifest.dependencies = vec![ModDependency {
        id: "set".into(),
        min_version: Some(version(2)),
    }];
    assert!(refused(&needy).contains("needs mod 'set' loaded before it"));
    let error = ArmyStatsDb::defaults()
        .apply_mod_packs(&[set, needy])
        .unwrap_err();
    assert!(error.to_string().contains("2.0.0 or newer"), "{error}");
}

#[test]
fn the_order_of_files_does_not_matter() {
    let files = [
        (
            "a.toml",
            "[squads.copy]\nbase = \"riflemen\"\nspeed = \"+10%\"",
        ),
        ("b.json", r#"{"squads": {"riflemen": {"speed": "+10%"}}}"#),
    ];
    let run = |files: &[(&str, &str)]| {
        let mut db = ArmyStatsDb::defaults();
        db.apply_mod_pack(&pack_of("m", ModPackKind::Tuning, files))
            .unwrap();
        dump(&db)
    };
    let reversed: Vec<_> = files.iter().rev().copied().collect();
    assert_eq!(run(&files), run(&reversed));
}

#[test]
fn mistakes_are_named_and_change_nothing() {
    for (text, want) in [
        (
            "[squads.riflmen]\ncost_mp = 1",
            "did you mean 'riflemen_squad_mp'",
        ),
        ("[squads.brand_new]\ncost_mp = 1", "needs `base"),
        ("[squads.riflemen]\ncost_manpower = 1", "cost_manpower"),
        (
            "[squads.riflemen]\ncost_mp = \"10%\"",
            "is not a stat change",
        ),
        (
            "[squads.riflemen]\ncost_mp = \"+-5%\"",
            "is not a stat change",
        ),
        (
            "[squads.riflemen]\ncost_mp = \"xinf\"",
            "is not a stat change",
        ),
        (
            "[squads.riflemen]\ncost_mp = \"-120%\"",
            "more than there is",
        ),
        ("[squads.riflemen]\ncost_mp = true", "a number"),
        (
            "[squads.riflemen]\ncost_mp = -5",
            "squads.riflemen.cost_mp: -5 is out of range",
        ),
        ("[squads.riflemen]\nspeed = nan", "NaN is out of range"),
        ("[squads.riflemen]\nspeed = inf", "inf is out of range"),
        ("[squads.riflemen]\nmodels = 2.5", "whole number"),
        ("[squads.riflemen]\nmodels = 13", "out of range (1 to 12)"),
        ("[squads.panzer4]\nmodels = 2", "out of range (1 to 1)"),
        (
            "[squads.riflemen]\ndisplay_name = \" \"",
            "must not be empty",
        ),
        (
            "[squads.riflemen.weapon]\ndamage = -1",
            "squads.riflemen.weapon.damage",
        ),
        (
            "[squads.riflemen.weapon]\nrange_near = 900",
            "bands must rise",
        ),
        ("[squads.riflemen]\n[squads.usf_riflemen]", "are both squad"),
        ("[squads.conscript]\nbase = \"riflemen\"", "exists already"),
        (
            "[squads.\"New Squad\"]\nbase = \"riflemen\"",
            "not a valid id",
        ),
        ("[squads.a]\nbase = \"riflmen\"", "unknown squad 'riflmen'"),
        (
            "[squads.a]\nbase = \"b\"\n[squads.b]\nbase = \"a\"",
            "in a ring: a, b",
        ),
        (
            "[weapons.no_such_gun]\ndamage = 1",
            "unknown weapon 'no_such_gun'",
        ),
        (
            "[weapons.panzerschrek_atw_mp]",
            "did you mean 'panzerschreck_atw_mp'",
        ),
        ("[weapons.\"\"]\ndamage = 1", "unknown weapon"),
        (
            "[commander_abilities.Nonsense]",
            "unknown commander ability",
        ),
        ("[commander_abilities.HullDown]\ncost_mun = 5", "passive"),
        (
            "[commander_abilities.SupplyDrop]\ncp_required = 99",
            "out of range (0 to 30)",
        ),
        (
            "[factions.x]\ndisplay_name = \"X\"\nside = \"axis\"\nbase_faction = \"german\"\n\
          starting_engineer = \"pioneer\"\nroster = []",
            "kind = \"faction\"",
        ),
        ("[squadz]", "squadz"),
        ("squads = [", "a.toml"),
    ] {
        let error = refused(&tuning(text));
        assert!(
            error.contains(want),
            "{text:?}: wanted {want:?} in {error:?}"
        );
        assert!(error.starts_with("mod 'test': a.toml: "), "{error}");
    }
    let twice = pack_of(
        "test",
        ModPackKind::Tuning,
        &[
            ("a.toml", "squads.riflemen.speed = 1"),
            ("b.toml", "squads.riflemen.speed = 2"),
        ],
    );
    assert!(refused(&twice).contains("b.toml: squads.riflemen: is also in a.toml"));
    let mut balance = tuning("[squads.a]\nbase = \"riflemen\"");
    balance.manifest.kind = ModPackKind::Balance;
    assert!(refused(&balance).contains("cannot add squads"));
    let mut faction = tuning("");
    faction.manifest.kind = ModPackKind::Faction;
    assert!(refused(&faction).contains("defines no [factions.<id>]"));
}

#[test]
fn a_percentage_of_zero_is_reported() {
    let (_, report) = applied("[squads.riflemen]\ncost_fuel = \"+10%\"");
    assert_eq!(report.warnings.len(), 1);
    assert!(report.warnings[0].starts_with("squads.riflemen.cost_fuel: the value is 0"));
}

const FACTION: &str = r#"
[factions.testland]
display_name = "Testland"
side = "allies"
base_faction = "british"
starting_engineer = "royal_engineer"
roster = [{ squad = "tommies", building = "hq" }]
commanders = [{ id = "c", display_name = "C", abilities = ["SectorArtillery"] }]
"#;

#[test]
fn custom_factions_resolve_their_ids_and_leave_the_five_armies_alone() {
    let mut db = ArmyStatsDb::defaults();
    let pack = pack_of("test", ModPackKind::Faction, &[("a.toml", FACTION)]);
    assert_eq!(
        db.apply_mod_pack(&pack).unwrap().factions_added,
        ["testland"]
    );
    let def = db.custom_faction("testland").unwrap();
    assert_eq!(
        (def.side, def.base_faction),
        (FactionSide::Allies, Faction::British)
    );
    assert_eq!(def.starting_hq, hq_blueprint(Faction::British));
    assert_eq!(def.starting_engineer, db.british_engineer.retail_squad);
    assert_eq!(def.roster[0].squad, db.british_section.retail_squad);
    assert!(
        db.doctrine_abilities
            .contains_key(&def.commanders[0].abilities[0])
    );
    assert_eq!(db.mods.custom_factions.iter().count(), 1);
    assert_eq!(Faction::all().len(), 5);

    let again = pack_of("other", ModPackKind::Faction, &[("a.toml", FACTION)]);
    let error = db.apply_mod_pack(&again).unwrap_err().to_string();
    assert!(error.contains("already registered"), "{error}");
}

#[test]
fn broken_factions_are_refused() {
    for (from, to, want) in [
        ("factions.testland", "factions.soviet", "retail armies"),
        (
            "\"british\"",
            "\"italian\"",
            "base_faction: 'italian' is not one of soviet",
        ),
        ("\"allies\"", "\"neutral\"", "neutral"),
        (
            "\"royal_engineer\"",
            "\"tommies\"",
            "is not an engineer squad",
        ),
        (
            "side =",
            "starting_hq = \"shed\"\nside =",
            "unknown headquarters 'shed'",
        ),
        (
            "\"tommies\"",
            "\"tomies\"",
            "roster[0].squad: unknown squad",
        ),
        ("\"hq\"", "\"garage\"", "roster[0].building"),
        (
            "[{ squad = \"tommies\", building = \"hq\" }]",
            "[]",
            "at least one squad",
        ),
        ("[\"SectorArtillery\"]", "[]", "1 to 5 abilities"),
        (
            "[\"SectorArtillery\"]",
            "[\"SectorArtillery\", \"SectorArtillery\"]",
            "listed twice",
        ),
        (
            "[\"SectorArtillery\"]",
            "[\"SectorArtilery\"]",
            "unknown commander ability",
        ),
        (
            "[\"SectorArtillery\"]",
            "[\"SupplyDrop\"]",
            "on no commander card",
        ),
        ("id = \"c\"", "id = \"C\"", "commanders[0].id"),
    ] {
        let text = FACTION.replace(from, to);
        assert_ne!(text, FACTION, "{from}");
        let error = refused(&pack_of("test", ModPackKind::Faction, &[("a.toml", &text)]));
        assert!(error.contains(want), "wanted {want:?} in {error:?}");
    }
}

fn sample_mod() -> NativeModPack {
    repository_mod("sample-balance-mod")
}

fn repository_mod(id: &str) -> NativeModPack {
    let found = ModPackDiscovery::scan([workspace_mods().as_path()]);
    assert_eq!(found.errors, []);
    found.load_order(&[id]).unwrap().remove(0)
}

fn check_sample(db: &mut ArmyStatsDb) {
    let before = db.clone();
    let report = db.apply_mod_pack(&sample_mod()).unwrap();
    assert_eq!(report.warnings, [""; 0]);
    assert_eq!(
        report.squads_added,
        ["italy_bersaglieri_mp", "italy_guastatori_mp"]
    );
    assert_eq!(report.factions_added, ["italy"]);
    let price = (f64::from(before.aef_riflemen.cost_mp) * 0.95).round() as f32;
    assert_eq!(db.aef_riflemen.cost_mp, price);

    let italy = db.custom_faction("italy").unwrap();
    assert_eq!(
        (italy.side, italy.base_faction),
        (FactionSide::Axis, Faction::Wehrmacht)
    );
    assert_eq!(italy.commanders[0].abilities.len(), 2);
    let roster = db.custom_roster("italy");
    let names: Vec<&str> = roster
        .iter()
        .map(|(_, bp)| bp.display_name.as_str())
        .collect();
    assert_eq!(names[..2], ["Guastatori", "Bersaglieri"]);
    assert_eq!(roster[1].0.building, BuildingKind::Barracks);
    let line = &roster[1].1;
    assert_eq!((line.cost_mp, line.models), (230.0, 5));
    assert!(close(line.speed, before.german_grenadier.speed * 1.08));
}

#[test]
fn the_example_mod_works() {
    check_sample(&mut ArmyStatsDb::defaults());
}

#[test]
fn live_the_example_mod_works_on_the_installed_game() {
    if let Some(mut live) = crate::combat::veterancy_and_ballistics_tests::live() {
        check_sample(&mut live.db);
    }
}

fn check_showcase(db: &mut ArmyStatsDb) {
    let before = db.clone();
    let report = db.apply_mod_pack(&repository_mod("fast-frontline")).unwrap();
    assert_eq!(report.warnings, [""; 0], "every entry does something");
    assert_eq!(report.squads_added, ["frontline_raiders_mp", "night_patrol_mp"]);
    assert_eq!(report.squads_changed.len(), 20);
    for (new, old) in [
        (&db.aef_riflemen, &before.aef_riflemen),
        (&db.soviet_conscript, &before.soviet_conscript),
        (&db.german_grenadier, &before.german_grenadier),
        (&db.okw_volksgrenadier, &before.okw_volksgrenadier),
        (&db.british_section, &before.british_section),
    ] {
        assert!(close(new.build_time_secs, old.build_time_secs * 0.75));
        assert!(close(new.speed, old.speed * 1.06));
        assert_eq!(new.cost_mp, old.cost_mp);
    }
    assert!(db.german_panzer4.cost_fuel < before.german_panzer4.cost_fuel);
    assert!(db.german_tiger.armor_front > before.german_tiger.armor_front);
    // The new squad starts from the riflemen as the mod leaves them.
    let raiders = db.squad_blueprint("frontline_raiders_mp").unwrap();
    assert_eq!((raiders.display_name.as_str(), raiders.models), ("Frontline Raiders", 4));
    assert!(close(raiders.speed, before.aef_riflemen.speed * 1.06 * 1.10));
    assert_eq!(db.mods.added_squads["frontline_raiders_mp"], "riflemen_squad_mp");
}

#[test]
fn the_showcase_mod_works() {
    check_showcase(&mut ArmyStatsDb::defaults());
}

#[test]
fn live_the_showcase_mod_works_and_plays_in_lockstep_on_the_installed_game() {
    let Some(mut live) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let vanilla = dump(&live.db);
    let mut modded = live.db.clone();
    check_showcase(&mut modded);
    let (_, hashes) = play_with(modded.clone(), 300, "night_patrol_mp");
    assert_eq!(hashes, play_with(modded, 300, "night_patrol_mp").1);
    // A database read from the archives again carries nothing over.
    live.db = ArmyStatsDb::load_from_vfs(&live.vfs);
    assert_eq!(dump(&live.db), vanilla);
}

#[test]
fn a_match_with_the_showcase_mod_is_deterministic() {
    let modded = || {
        let mut db = ArmyStatsDb::defaults();
        db.apply_mod_pack(&repository_mod("fast-frontline")).unwrap();
        db
    };
    let (world, hashes) = play_with(modded(), 800, "night_patrol_mp");
    let (_, again) = play_with(modded(), 800, "night_patrol_mp");
    assert_eq!(hashes, again);
    assert_eq!(world.stats.mods.applied[0].label(), "fast-frontline@1.0.0");
    assert_ne!(hashes, play(ArmyStatsDb::defaults(), 800).1, "the mod is in play");
}

/// A 1v1 between two AI players with a fight in the middle, returning the state hash of
/// every tick.
fn play(db: ArmyStatsDb, ticks: u32) -> (SimWorld, Vec<u64>) {
    play_with(db, ticks, "italy_bersaglieri_mp")
}

/// [`play`] with the modded squad `extra` in the fight, when `db` has it.
fn play_with(db: ArmyStatsDb, ticks: u32, extra: &str) -> (SimWorld, Vec<u64>) {
    let setup = MatchSetup {
        seed: 88,
        players: vec![(0, Faction::UsForces), (1, Faction::Wehrmacht)],
    };
    let mut w = SimWorld::from_map_with_setup(gameplay_tests::test_map(false), db, &setup);
    for (player, squad, x) in [
        (0, "riflemen_squad_mp", -12.0),
        (0, "riflemen_squad_mp", -14.0),
        (1, extra, 12.0),
        (1, "grenadier_squad_mp", 14.0),
    ] {
        let exists = w.stats.squad_blueprint(squad).is_some();
        let id = w.spawn_squad_by_id(player, squad);
        assert_eq!(id.is_some(), exists, "{squad}");
        if let Some(id) = id {
            assert_eq!(w.squads[&id].retail_squad, squad);
            let sq = w.squads.get_mut(&id).unwrap();
            (sq.x, sq.z) = (x, x);
        }
    }
    let mut ai = ["west", "east"].map(|name| TacticalAiController::new(name, 0.55));
    let hashes = (0..ticks)
        .map(|_| {
            for (player, ai) in (0u8..).zip(&mut ai) {
                let orders: Vec<SimCommand> = ai.decide(&w.observe(player));
                w.apply_commands(player, &orders);
            }
            w.step();
            w.state_hash()
        })
        .collect();
    (w, hashes)
}

#[test]
fn a_match_with_a_mod_pack_is_deterministic() {
    // Each run loads the pack from disk and builds its own database, as each peer does.
    let modded = || {
        let mut db = ArmyStatsDb::defaults();
        db.apply_mod_pack(&sample_mod()).unwrap();
        db
    };
    let (world, hashes) = play(modded(), 600);
    let (other, again) = play(modded(), 600);
    assert_eq!(hashes, again);
    assert_eq!(world.stats.mods.set_hash(), other.stats.mods.set_hash());
    // The mod really is in play.
    let (_, plain) = play(ArmyStatsDb::defaults(), 600);
    assert_ne!(hashes, plain);
}

#[test]
fn a_modded_match_survives_a_snapshot() {
    let mut db = ArmyStatsDb::defaults();
    db.apply_mod_pack(&sample_mod()).unwrap();
    let (mut world, _) = play(db, 40);
    let mut back = SimWorld::from_snapshot_bytes(&world.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.stats.mods.applied, world.stats.mods.applied);
    assert_eq!(
        back.stats.mods.custom_factions,
        world.stats.mods.custom_factions
    );
    for _ in 0..80 {
        world.step();
        back.step();
        assert_eq!(world.state_hash(), back.state_hash());
    }
}

/// `id` with everything it depends on before it. A pack that is not installed, or a ring of
/// packs, is left for `load_order` to report.
fn with_dependencies(
    found: &ModPackDiscovery,
    id: &str,
    seen: &mut BTreeSet<String>,
    order: &mut Vec<String>,
) {
    if !seen.insert(id.to_string()) {
        return;
    }
    for dep in found.get(id).iter().flat_map(|p| &p.manifest.dependencies) {
        with_dependencies(found, &dep.id, seen, order);
    }
    order.push(id.to_string());
}

/// Apply every pack in `found` with its dependencies. Returns the problems.
fn check_packs(found: &ModPackDiscovery, db: &ArmyStatsDb) -> Vec<String> {
    let mut problems: Vec<String> = found.errors.iter().map(|e| e.to_string()).collect();
    for pack in &found.packs {
        let id = &pack.manifest.id;
        let mut order = Vec::new();
        with_dependencies(found, id, &mut BTreeSet::new(), &mut order);
        let applied = found
            .load_order(&order)
            .map_err(|e| e.to_string())
            .and_then(|packs| {
                let mut db = db.clone();
                db.apply_mod_packs(&packs).map_err(|e| e.to_string())
            });
        match applied {
            Ok(reports) => println!("{id} {}: {:#?}", pack.content_hash, reports.last()),
            Err(problem) => problems.push(problem),
        }
    }
    problems
}

fn workspace_mods() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods")
}

#[test]
fn every_mod_in_the_repository_applies() {
    let found = ModPackDiscovery::scan([workspace_mods().as_path()]);
    assert_eq!(check_packs(&found, &ArmyStatsDb::defaults()), [""; 0]);
}

/// The modder's check of `docs/modding.md`: the player's own mods folder and the
/// repository's, on the installed game when there is one.
#[test]
#[ignore = "reads the player's mods folder; run it by name"]
fn check_my_mods() {
    let found = poz2_vfs::ModRegistry::discover_native_packs(Some(&workspace_mods()));
    let db = crate::combat::veterancy_and_ballistics_tests::live().map_or_else(ArmyStatsDb::defaults, |live| live.db);
    let problems = check_packs(&found, &db);
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
