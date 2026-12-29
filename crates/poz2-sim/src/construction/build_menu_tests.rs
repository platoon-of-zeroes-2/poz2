//! What a squad's build menu lists, and when.
use crate::abilities::command_card::CommandCardActionKind;
use crate::*;

fn field(us: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 41,
            players: vec![(0, us), (1, Faction::Wehrmacht)],
        },
    );
    let p = &mut w.players[0];
    (p.resources.manpower, p.resources.munitions, p.resources.fuel) = (5000.0, 2000.0, 2000.0);
    p.popcap_max = 500;
    w
}

fn trained(w: &mut SimWorld, role: SquadRole, sbps: &str) -> SquadId {
    let id = w.spawn_squad(0, role).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = sbps.into();
    // On the field, not walking on.
    (sq.x, sq.z) = (-40.0, 0.0);
    sq.target_pos = None;
    sq.waypoints.clear();
    id
}

fn has_build_button(w: &SimWorld, id: SquadId) -> bool {
    let card = w.audit_command_card_slots(id);
    card.iter().flatten().any(|a| a.kind == CommandCardActionKind::BuildMenu)
}

fn commander_with(faction: Faction, key: &str) -> u32 {
    RETAIL_COMMANDERS
        .iter()
        .find(|c| c.faction == faction && c.doctrine().iter().any(|r| r.key() == key))
        .unwrap_or_else(|| panic!("a commander with {key}"))
        .server_id
}

fn commander_without_riflemen_defenses() -> u32 {
    RETAIL_COMMANDERS
        .iter()
        .find(|c| {
            c.faction == Faction::UsForces
                && c.doctrine().iter().all(|r| {
                    !["riflemen_defensive_buildings", "cover_specialization", "allow_building_campfires"]
                        .contains(&r.upgrade)
                })
        })
        .unwrap()
        .server_id
}

fn choose(w: &mut SimWorld, server_id: u32) {
    w.players[0].retail_commanders = [Some(server_id), None, None];
    w.apply_commands(0, &[SimCommand::SelectRetailCommander { server_id }]);
    assert_eq!(w.players[0].active_retail_commander, Some(server_id));
    for _ in 0..2 * SIM_TICK_HZ {
        w.step();
    }
}

#[test]
fn riflemen_build_nothing_until_a_commander_lets_them() {
    let server_id = commander_with(Faction::UsForces, "riflemen_defensive_buildings");
    let mut w = field(Faction::UsForces);
    let rifles = trained(&mut w, SquadRole::LineInfantry, "riflemen_squad_mp");
    // Such a commander in the loadout is not one that is chosen.
    w.players[0].retail_commanders = [Some(server_id), None, None];
    assert!(w.squad_buildable_defenses(rifles).is_empty());
    assert!(!w.squad_can_build_defenses(rifles));
    assert!(!w.squad_can_build_base_structures(rifles));
    assert!(!has_build_button(&w, rifles), "no button that opens an empty menu");
    for kind in [FieldDefenseKind::Sandbags, FieldDefenseKind::LandMine, FieldDefenseKind::Bunker] {
        w.apply_commands(0, &[SimCommand::BuildFieldDefense { squad_id: rifles, kind, x: -36.0, z: 0.0, yaw: 0.0 }]);
    }
    assert!(w.field_defenses.is_empty(), "and no order gets round it");

    // Another company's commander changes nothing.
    let mut other = w.clone();
    choose(&mut other, commander_without_riflemen_defenses());
    assert!(!other.squad_can_build_defenses(rifles));

    choose(&mut w, server_id);
    let listed = w.squad_buildable_defenses(rifles);
    assert!(listed.contains(&FieldDefenseKind::Sandbags) && listed.contains(&FieldDefenseKind::LandMine), "{listed:?}");
    assert!(w.squad_can_build_defenses(rifles) && has_build_button(&w, rifles));
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense { squad_id: rifles, kind: FieldDefenseKind::Sandbags, x: -36.0, z: 0.0, yaw: 0.0 }],
    );
    assert_eq!(w.field_defenses.len(), 1);
}

#[test]
fn rear_echelons_put_up_defenses_but_no_production_buildings() {
    let mut w = field(Faction::UsForces);
    let echelon = trained(&mut w, SquadRole::Pioneer, "rear_echelon_squad_mp");
    assert!(!engineers_build_base_structures(Faction::UsForces));
    assert!(!w.squad_can_build_base_structures(echelon));
    assert!(w.squad_buildable_base_structures(echelon).is_empty());
    let listed = w.squad_buildable_defenses(echelon);
    for kind in [FieldDefenseKind::BarbedWire, FieldDefenseKind::TankTrap, FieldDefenseKind::Bunker] {
        assert!(listed.contains(&kind), "{kind:?} in {listed:?}");
    }
    assert!(has_build_button(&w, echelon));
    let had = w.buildings.len();
    for kind in [BuildingKind::Barracks, BuildingKind::SupportDepot, BuildingKind::MotorPool, BuildingKind::TankDepot] {
        w.apply_commands(0, &[SimCommand::BuildStructure { kind, x: -60.0, z: 25.0 }]);
    }
    assert_eq!(w.buildings.len(), had);
}

#[test]
fn only_soviet_and_wehrmacht_engineers_raise_production_buildings() {
    for (faction, tiers) in [
        (Faction::Soviet, 4),
        (Faction::Wehrmacht, 4),
        (Faction::UsForces, 0),
        (Faction::Okw, 0),
        (Faction::British, 0),
    ] {
        let mut w = field(faction);
        let engineers = trained(&mut w, SquadRole::Pioneer, retail_builder_sbps(faction));
        let line = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        assert_eq!(w.squad_buildable_base_structures(engineers).len(), tiers, "{faction:?}");
        assert_eq!(w.squad_can_build_base_structures(engineers), tiers > 0, "{faction:?}");
        assert!(!w.squad_can_build_base_structures(line), "{faction:?}");
        assert!(w.squad_can_build_defenses(engineers), "{faction:?}");
    }
    let mut w = field(Faction::Soviet);
    let conscripts = trained(&mut w, SquadRole::LineInfantry, "conscript_squad_mp");
    assert_eq!(w.squad_buildable_defenses(conscripts), [FieldDefenseKind::Sandbags]);
    w.squads.get_mut(&conscripts).unwrap().models = 0;
    assert!(!w.squad_can_build_defenses(conscripts), "the dead build nothing");
}

/// Two buttons that wait for the Conscripts' PTRS package (the camouflage toggle sits on `S`)
/// kept their cells on the simulation's card, and with the repair kit there was none left for
/// the build menu.
#[test]
fn conscripts_with_the_repair_kit_keep_reinforce_and_the_build_menu() {
    let mut w = field(Faction::Soviet);
    let conscripts = trained(&mut w, SquadRole::LineInfantry, "conscript_squad_mp");
    w.players[0].command_points = 20;
    // One that does not bring the assault package too, whose Hit the Dirt has the same cell.
    let has = |c: &RetailCommander, key: &str| c.doctrine().iter().any(|r| r.key() == key);
    let commander = RETAIL_COMMANDERS
        .iter()
        .find(|c| has(c, "conscript_repair_kit") && !has(c, "conscript_assault_package"))
        .unwrap();
    choose(&mut w, commander.server_id);
    let card = |w: &SimWorld| {
        let (card, overflow) = w.command_card_layout(conscripts);
        let has = |k: &CommandCardActionKind| card.iter().flatten().any(|a| a.kind == *k);
        let core = [CommandCardActionKind::Reinforce, CommandCardActionKind::BuildMenu].map(|k| has(&k));
        let ability = |stem: &str| {
            card.iter()
                .flatten()
                .any(|a| matches!(&a.kind, CommandCardActionKind::Ability { stem: s, .. } if s == stem))
        };
        let extra = [ability("soviet_conscript_repair_ability_mp"), ability("ambush_camo_hold_fire_mp")];
        (core, extra, overflow)
    };
    assert_eq!(card(&w), ([true, true], [true, false], 0));
    // With the package fitted the toggle is a real button.
    let package = crate::squad_kits::offline_kit_static("conscript_squad_mp")
        .and_then(|k| k.upgrade("conscript_ptrs_package"))
        .unwrap();
    w.install_kit_upgrade(conscripts, package);
    let (core, extra, overflow) = card(&w);
    assert_eq!(extra, [true, true]);
    assert!(core[0]);
    // The card is then full, and the build menu has no cell of its own in this layout; the
    // screen gives it its retail cell (`fixed_card_plan`).
    assert_eq!((core[1], overflow), (false, 1));
}

#[test]
fn a_squad_builds_only_what_its_retail_menu_lists() {
    // Each in the role whose whole menu it used to get. In a match most of the infantry here
    // fight as elite infantry, which has no menu by role.
    use FieldDefenseKind::{BarbedWire, LandMine, Sandbags, SlitTrench, TankTrap};
    use SquadRole::{LineInfantry, Pioneer};
    let refused: [(Faction, SquadRole, &str, &[FieldDefenseKind]); 10] = [
        (Faction::Soviet, LineInfantry, "guards_airbourne_mp", &[Sandbags]),
        (Faction::Soviet, LineInfantry, "partisans_squad_mp", &[Sandbags]),
        (Faction::Soviet, LineInfantry, "partisans_rifle_mp", &[Sandbags]),
        (Faction::Soviet, LineInfantry, "partisans_smg_mp", &[Sandbags]),
        (Faction::Soviet, LineInfantry, "partisans_lmg_mp", &[Sandbags]),
        (Faction::Wehrmacht, Pioneer, "stormtrooper_squad_mp", &[Sandbags, BarbedWire]),
        (Faction::Okw, LineInfantry, "panzerfusilier_squad_mp", &[Sandbags]),
        (Faction::British, LineInfantry, "tommy_squad_raid_mp", &[Sandbags, SlitTrench]),
        (Faction::UsForces, Pioneer, "rear_echelon_squad_mp", &[LandMine, Sandbags]),
        (Faction::UsForces, Pioneer, "assault_engineer_squad_mp", &[TankTrap]),
    ];
    for (faction, role, sbps, kinds) in refused {
        let mut w = field(faction);
        let id = trained(&mut w, role, sbps);
        let listed = w.squad_buildable_defenses(id);
        for &kind in kinds {
            assert!(!listed.contains(&kind), "{sbps} lists {kind:?}: {listed:?}");
            w.apply_commands(0, &[SimCommand::BuildFieldDefense { squad_id: id, kind, x: -36.0, z: 0.0, yaw: 0.0 }]);
            assert!(w.field_defenses.is_empty(), "{sbps} was sent to build {kind:?}");
        }
    }
    // A squad with nothing to build has no button for it.
    for (faction, sbps) in [(Faction::Okw, "panzerfusilier_squad_mp"), (Faction::Soviet, "conscript_squad_mp")] {
        let mut w = field(faction);
        let id = trained(&mut w, LineInfantry, sbps);
        assert_eq!(has_build_button(&w, id), sbps == "conscript_squad_mp", "{sbps}");
    }
    // The squads whose menus do list them keep them.
    for (faction, role, sbps, kind) in [
        (Faction::Soviet, LineInfantry, "conscript_squad_mp", Sandbags),
        (Faction::Okw, LineInfantry, "volksgrenadier_squad_mp", Sandbags),
        (Faction::British, LineInfantry, "tommy_squad_mp", SlitTrench),
        (Faction::UsForces, Pioneer, "assault_engineer_squad_mp", LandMine),
    ] {
        let mut w = field(faction);
        let id = trained(&mut w, role, sbps);
        assert!(w.squad_buildable_defenses(id).contains(&kind), "{sbps} {kind:?}");
    }
}

#[test]
fn rear_echelons_lay_the_m7_and_no_m6() {
    let mut w = field(Faction::UsForces);
    let echelon = trained(&mut w, SquadRole::Pioneer, "rear_echelon_squad_mp");
    let check = |w: &SimWorld, when: &str| {
        assert!(!w.squad_buildable_defenses(echelon).contains(&FieldDefenseKind::LandMine), "{when}");
        let menu = w.squad_retail_constructions(echelon);
        let m7 = menu.iter().find(|v| v.spec.ebp == "m7_mines_mp").unwrap();
        assert!(m7.unlocked && m7.simulated, "{when}");
        assert!(!menu.iter().any(|v| v.spec.ebp.starts_with("aef_mine")), "{when}");
    };
    check(&w, "without a commander");
    choose(&mut w, commander_with(Faction::UsForces, "riflemen_defensive_buildings"));
    check(&w, "with one");
    let order = SimCommand::BuildRetailConstruction {
        squad_id: echelon,
        ebp: "m7_mines_mp".into(),
        x: -36.0,
        z: 0.0,
        yaw: 0.0,
    };
    w.apply_commands(0, &[order]);
    assert_eq!(w.field_defenses.len(), 1);
}

/// What no squad of any army may build that its own files do not list; and the squads named as
/// having nothing this build simulates hold just that.
#[test]
fn live_squads_without_rows_have_nothing_we_simulate() {
    use crate::commanders::commander_constructions::live_builder_menu;
    use crate::construction::construction_orders::MENUS_WITH_NOTHING_SIMULATED;
    let Some(vfs) = poz2_vfs::discover_coh2_install(None)
        .ok()
        .and_then(|dir| poz2_vfs::Vfs::mount(&dir, "english").ok())
    else {
        eprintln!("CoH2 not installed; skipping");
        return;
    };
    for sbps in MENUS_WITH_NOTHING_SIMULATED {
        let menu = live_builder_menu(&vfs, sbps).expect(sbps);
        assert!(!menu.is_empty(), "{sbps} has a menu");
        for ebp in menu {
            assert_eq!(construction_runtime(&ebp), ConstructionRuntime::Unsimulated, "{sbps}: {ebp}");
        }
    }
    // Every squad a building trains or a commander calls, in the role it has in a match.
    let stats = ArmyStatsDb::load_from_vfs(&vfs);
    let mut checked = 0;
    for faction in Faction::all() {
        let trains = [SquadRole::Pioneer, SquadRole::LineInfantry].iter().map(|role| stats.get_for_faction(faction, *role).clone());
        let roster = RETAIL_ROSTER.iter().filter(|u| u.faction == faction).map(|u| stats.roster_blueprint(u));
        let folder = format!("attrib/sbps/races/{}/", faction.code());
        let mut paths: Vec<_> = stats.doctrine_units.keys().filter(|p| p.starts_with(&folder)).collect();
        paths.sort();
        let called = paths.into_iter().map(|p| stats.doctrine_units[p].clone());
        let mut w = field(faction);
        w.stats = stats.clone();
        w.players[0].popcap_max = 10_000;
        w.players[0].resources.manpower = 1e6;
        for blueprint in trains.chain(roster).chain(called) {
            let Some(id) = w.spawn_blueprint(0, blueprint) else { continue };
            let sbps = w.squads[&id].retail_squad.clone();
            let menu = live_builder_menu(&vfs, &sbps).unwrap_or_default();
            for kind in w.squad_buildable_defenses(id) {
                // The caches: BUG-232 gave the British ones to the Infantry Sections.
                if kind.is_resource_cache() {
                    continue;
                }
                let retail = menu.iter().any(|ebp| match construction_runtime(ebp) {
                    ConstructionRuntime::Field(k) => k == kind,
                    ConstructionRuntime::Bunker { .. } => kind == FieldDefenseKind::Bunker,
                    _ => false,
                });
                assert!(retail, "{sbps} builds {kind:?}, its menu is {menu:?}");
                checked += 1;
            }
        }
    }
    assert!(checked > 10, "{checked}");
}
