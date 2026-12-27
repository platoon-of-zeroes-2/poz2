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
