//! Enemy buildings show once scouted, and stay as they were last seen.
use crate::*;

fn field(us: Faction, them: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 94,
            players: vec![(0, us), (1, them)],
        },
    );
    // Nobody wanders into sight on their own.
    w.squads.clear();
    w.attendants.clear();
    w
}

fn enemy_hq(w: &SimWorld) -> PlacedBuilding {
    w.buildings
        .iter()
        .find(|b| b.team == 1 && b.kind == BuildingKind::Hq)
        .unwrap()
        .clone()
}

/// An enemy barracks half built at `(x, z)`.
fn enemy_site(w: &mut SimWorld, x: f32, z: f32) -> StructureId {
    let id = w.buildings.iter().map(|b| b.id).max().unwrap() + 1;
    let hq = enemy_hq(w);
    w.buildings.push(PlacedBuilding {
        id,
        kind: BuildingKind::Barracks,
        x,
        z,
        hp: 300.0,
        max_hp: 1000.0,
        build_progress: 0.4,
        build_time_secs: 60.0,
        rally_point: Some((1.0, 2.0)),
        ..hq
    });
    StructureId::Building(id)
}

fn building(w: &mut SimWorld, id: StructureId) -> &mut PlacedBuilding {
    let StructureId::Building(id) = id else { panic!("a base building") };
    w.buildings.iter_mut().find(|b| b.id == id).unwrap()
}

/// A squad of team 0 standing at `(x, z)`.
fn scout(w: &mut SimWorld, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    post(w, id, x, z);
    id
}

fn post(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.x, sq.z) = (x, z);
    sq.target_pos = None;
    sq.waypoints.clear();
}

/// Step once with nothing left of what was seen before.
fn look(w: &mut SimWorld) {
    w.fow_lingers.clear();
    w.step();
}

/// Take `id` home and let the fog close behind it.
fn withdraw(w: &mut SimWorld, id: SquadId) {
    post(w, id, -80.0, 20.0);
    w.fow_lingers.clear();
    look(w);
    look(w);
}

#[test]
fn unscouted_enemy_buildings_are_hidden_from_the_first_tick() {
    let mut w = field(Faction::Soviet, Faction::UsForces);
    let hq = StructureId::Building(enemy_hq(&w).id);
    for step in 0..3 {
        assert!(w.building_visibility_for_team(0, hq).is_hidden(), "step {step}");
        assert!(w.building_visibility_for_team(1, hq).is_live(), "its owner sees it");
        assert!(w.visible_buildings_for_team(0).iter().all(|b| b.live && b.memory.team() == 0));
        assert!(w.placed_buildings_for_viewer(Some(0)).iter().all(|b| b.team == 0));
        assert!(w.base_modules_for_viewer(Some(0)).is_empty(), "nor its yard");
        assert!(w.ghost_buildings_for_team(0).is_empty());
        look(&mut w);
    }
    let new = enemy_site(&mut w, 60.0, 40.0);
    look(&mut w);
    assert!(w.building_visibility_for_team(0, new).is_hidden(), "nor what it puts up");
    // An observer, an all-vision replay or a match without fog sees all of it.
    assert_eq!(w.placed_buildings_for_viewer(None).len(), w.buildings.len());
    assert_eq!(w.base_modules_for_viewer(None).len(), w.base_modules.len());
    let all = w.visible_buildings_for_viewer(None);
    assert_eq!(all.len(), w.buildings.len() + w.base_modules.len());
    assert!(all.iter().all(|b| b.live));
}

#[test]
fn a_scouted_building_stays_as_it_was_last_seen() {
    let mut w = field(Faction::Soviet, Faction::Wehrmacht);
    let site = enemy_site(&mut w, 30.0, 40.0);
    let eyes = scout(&mut w, 12.0, 40.0);
    look(&mut w);
    assert!(w.building_visibility_for_team(0, site).is_live());
    // In sight the picture keeps up.
    building(&mut w, site).hp = 450.0;
    building(&mut w, site).build_progress = 0.6;
    look(&mut w);
    let seen = w.visible_buildings_for_team(0).into_iter().find(|b| b.memory.id() == site).unwrap();
    assert!(seen.live);
    assert_eq!((seen.memory.hp(), seen.memory.construction_progress()), (450.0, 0.6));

    withdraw(&mut w, eyes);
    building(&mut w, site).hp = 1000.0;
    building(&mut w, site).build_progress = 1.0;
    look(&mut w);
    let ghost = match w.building_visibility_for_team(0, site) {
        BuildingVisibility::Ghost(seen) => seen.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!((ghost.hp(), ghost.construction_progress()), (450.0, 0.6), "as last seen");
    assert!(!ghost.is_complete() && !ghost.is_ruin());
    assert_eq!(ghost.position(), (30.0, 40.0));
    assert_eq!(ghost.kind(), StructureKind::Building(BuildingKind::Barracks));
    assert_eq!((ghost.owner(), ghost.team(), ghost.faction), (1, 1, Faction::Wehrmacht));
    let b = ghost.as_building().unwrap();
    assert!(b.rally_point.is_none() && b.production_queue.is_empty(), "no intelligence given away");
    // What is drawn is the ghost, once; an observer gets the truth.
    let StructureId::Building(id) = site else { unreachable!() };
    let hp = |viewer| {
        let all = w.placed_buildings_for_viewer(viewer);
        all.iter().filter(|b| b.id == id).map(|b| b.hp).collect::<Vec<_>>()
    };
    assert_eq!(hp(Some(0)), [450.0]);
    assert_eq!(hp(Some(1)), [1000.0]);
    assert_eq!(hp(None), [1000.0]);

    // Destroyed in the fog: the player goes on believing in it, until somebody looks.
    w.buildings.retain(|b| b.id != id);
    look(&mut w);
    assert!(w.building_visibility_for_team(0, site).is_ghost());
    assert_eq!(w.ghost_buildings_for_team(0).len(), 1);
    post(&mut w, eyes, 12.0, 40.0);
    look(&mut w);
    assert!(w.building_visibility_for_team(0, site).is_hidden(), "the stale ghost is gone");
    withdraw(&mut w, eyes);
    assert!(w.building_visibility_for_team(0, site).is_hidden(), "and does not come back");
}

#[test]
fn a_building_that_falls_in_sight_is_forgotten_and_a_husk_is_a_ruin() {
    let mut w = field(Faction::Soviet, Faction::Wehrmacht);
    let site = enemy_site(&mut w, 30.0, 40.0);
    let eyes = scout(&mut w, 12.0, 40.0);
    look(&mut w);
    let StructureId::Building(id) = site else { unreachable!() };
    w.buildings.retain(|b| b.id != id);
    // Even before the next tick nothing is drawn of it.
    assert!(w.building_visibility_for_team(0, site).is_hidden());
    look(&mut w);
    withdraw(&mut w, eyes);
    assert!(w.building_visibility_for_team(0, site).is_hidden());

    // A headquarters leaves a ruin its owner can repair: that is what is remembered.
    let hq = enemy_hq(&w);
    post(&mut w, eyes, hq.x - 25.0, hq.z);
    let husk = w.buildings.iter_mut().find(|b| b.id == hq.id).unwrap();
    (husk.hp, husk.build_progress) = (0.0, 0.0);
    w.fow_lingers.clear();
    w.step_scouted_buildings();
    let seen = w.visible_buildings_for_team(0);
    let seen = seen.iter().find(|b| b.memory.id() == StructureId::Building(hq.id)).unwrap();
    assert!(seen.live && seen.memory.is_ruin() && !seen.memory.is_complete());
}

#[test]
fn a_recon_plane_scouts_the_enemy_base() {
    let mut w = field(Faction::Soviet, Faction::UsForces);
    let hq = enemy_hq(&w);
    let id = StructureId::Building(hq.id);
    let plane = RETAIL_COMMANDERS
        .iter()
        .flat_map(|c| c.doctrine())
        .find(|r| r.key() == "aerial_superiority_recon_plane")
        .unwrap();
    w.execute_doctrine(0, plane, hq.x, hq.z);
    let mut live = false;
    for _ in 0..40 * SIM_TICK_HZ {
        w.step();
        live |= w.building_visibility_for_team(0, id).is_live();
    }
    assert!(live, "the plane saw it");
    assert!(w.active_aircraft.is_empty());
    assert!(w.building_visibility_for_team(0, id).is_ghost(), "and it stays on the map");
    assert!(
        w.ghost_buildings_for_team(0).iter().any(|g| g.as_module().is_some()),
        "with its yard"
    );
}

#[test]
fn field_defenses_are_remembered_with_their_upgrade_and_mines_are_not() {
    let mut w = field(Faction::Soviet, Faction::Wehrmacht);
    let place = |w: &mut SimWorld, id: u32, kind: FieldDefenseKind, x: f32| {
        w.field_defenses.push(FieldDefense {
            id,
            owner: 1,
            team: 1,
            faction: Faction::Wehrmacht,
            kind,
            x,
            z: 40.0,
            yaw: 0.5,
            hp: kind.max_hp(),
            max_hp: kind.max_hp(),
            build_progress: 1.0,
            build_time_secs: 1.0,
            fire_cd: 0.0,
            destroyed: false,
            bunker_upgrade: BunkerUpgrade::None,
            point_index: None,
            squares_built: 0,
            squares_target: 0,
            square_mines: Vec::new(),
        });
        StructureId::Defense(id)
    };
    let bunker = place(&mut w, 700, FieldDefenseKind::Bunker, 30.0);
    let mine = place(&mut w, 701, FieldDefenseKind::TellerMine, 34.0);
    look(&mut w);
    assert!(w.building_visibility_for_team(0, bunker).is_hidden());
    let eyes = scout(&mut w, 2.0, 40.0);
    look(&mut w);
    assert!(w.building_visibility_for_team(0, bunker).is_live());
    assert!(w.building_visibility_for_team(0, mine).is_hidden(), "sight shows no mine");
    assert_eq!(w.field_defenses_for_viewer(Some(0)).len(), 1);
    withdraw(&mut w, eyes);

    let d = w.field_defenses.iter_mut().find(|d| d.id == 700).unwrap();
    d.bunker_upgrade = BunkerUpgrade::Command;
    look(&mut w);
    let ghosts = w.ghost_buildings_for_team(0);
    assert_eq!(ghosts.len(), 1);
    assert_eq!(ghosts[0].bunker_upgrade(), BunkerUpgrade::None, "upgraded in the fog");

    // Shot to pieces in the fog: neither its loss nor its rubble shows.
    let d = w.field_defenses.iter_mut().find(|d| d.id == 700).unwrap();
    (d.destroyed, d.hp) = (true, 0.0);
    look(&mut w);
    let rubble = w.building_rubbles.iter().find(|r| r.defense_id == Some(700)).unwrap().clone();
    assert!(w.building_visibility_for_team(0, bunker).is_ghost());
    assert!(!w.building_rubble_known_to_viewer(Some(0), &rubble));
    assert!(w.building_rubble_known_to_viewer(Some(1), &rubble), "its owner knows");
    assert!(w.building_rubble_known_to_viewer(None, &rubble));
    post(&mut w, eyes, 2.0, 40.0);
    look(&mut w);
    assert!(w.building_visibility_for_team(0, bunker).is_hidden());
    assert!(w.field_defenses_for_viewer(Some(0)).is_empty());
    assert!(w.building_rubble_known_to_viewer(Some(0), &rubble));
}

#[test]
fn scouted_buildings_survive_a_snapshot_and_stay_in_step() {
    let mut w = field(Faction::Soviet, Faction::UsForces);
    let site = enemy_site(&mut w, 30.0, 40.0);
    let eyes = scout(&mut w, 12.0, 40.0);
    look(&mut w);
    withdraw(&mut w, eyes);
    let StructureId::Building(id) = site else { unreachable!() };
    w.buildings.retain(|b| b.id != id);
    look(&mut w);

    let bytes = w.snapshot_bytes().unwrap();
    let mut back = SimWorld::from_snapshot_bytes(&bytes).unwrap();
    assert_eq!(bytes, back.snapshot_bytes().unwrap());
    assert!(back.building_visibility_for_team(0, site).is_ghost());
    for _ in 0..40 {
        assert_eq!(w.state_hash(), back.state_hash());
        w.step();
        back.step();
    }
    assert_eq!(w.snapshot_bytes().unwrap(), back.snapshot_bytes().unwrap());
    // What a team remembers is part of the state peers compare.
    back.scouted_buildings = Default::default();
    assert_ne!(w.state_hash(), back.state_hash());
}
