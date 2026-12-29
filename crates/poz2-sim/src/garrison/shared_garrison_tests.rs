//! #123: several squads in one house, up to retail's `hold_ext/num_squad_slots` squads and
//! `hold_ext/num_slots` men.
use std::collections::{BTreeMap, BTreeSet};

use super::garrison_fire_ports_tests::{GAP_M, HOUSE, HOUSE_Z, dummy, hut, put, world};
use super::garrison_windows::{decode_garrison_markers, slot_floor};
use crate::building_fire::BuildingFireStage;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::*;

/// The hut of the window tests with places for `squads` and `men`, and eight north windows.
fn shared(squads: u32, men: u32) -> SimWorld {
    let mut w = world();
    hut(&mut w, 8);
    (
        w.world_buildings[0].num_squad_slots,
        w.world_buildings[0].num_slots,
    ) = (squads, men);
    w
}

fn rifles(w: &mut SimWorld, player: PlayerId, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(player, SquadRole::LineInfantry).unwrap();
    put(w, id, x, z);
    id
}

/// Six Conscripts of player 0 out in the yard.
fn conscripts(w: &mut SimWorld) -> SquadId {
    let id = rifles(w, 0, 0.0, HOUSE_Z + 25.0);
    assert_eq!(w.squads[&id].models, 6);
    id
}

fn cut_to(w: &mut SimWorld, id: SquadId, men: usize) {
    let sq = w.squads.get_mut(&id).unwrap();
    sq.model_hps.truncate(men);
    sq.models = men as u32;
}

fn go_in(squad_id: SquadId) -> SimCommand {
    SimCommand::Garrison {
        squad_id,
        building_id: HOUSE,
    }
}

/// Send `id` in from inside the walls; whether it got in.
fn enter(w: &mut SimWorld, id: SquadId) -> bool {
    put(w, id, 0.0, HOUSE_Z);
    let owner = w.squads[&id].owner;
    w.apply_commands(owner, &[go_in(id)]);
    inside(w, id)
}

fn inside(w: &SimWorld, id: SquadId) -> bool {
    let listed = w.world_buildings[0].occupants.contains(&id);
    assert_eq!(
        listed,
        w.squads[&id].garrisoned_in == Some(HOUSE),
        "both halves agree on {id}"
    );
    listed
}

/// A house of 12 men and 2 squads with two Conscript squads in it.
fn two_inside() -> (SimWorld, SquadId, SquadId) {
    let mut w = shared(2, 12);
    let (a, b) = (conscripts(&mut w), conscripts(&mut w));
    assert!(enter(&mut w, a) && enter(&mut w, b));
    (w, a, b)
}

// ---- Going in and out ------------------------------------------------------------------------

#[test]
fn two_squads_share_a_house_with_two_places() {
    let (mut w, a, b) = two_inside();
    assert_eq!(w.world_buildings[0].occupants, [a, b]);
    // Room for the men of a third, but no place for a third squad.
    w.world_buildings[0].num_slots = 24;
    let c = conscripts(&mut w);
    assert!(!enter(&mut w, c));
    assert!(!w.pending_garrison.contains_key(&c));
    assert_eq!(w.world_buildings[0].occupants, [a, b]);
}

#[test]
fn men_count_as_well_as_squads() {
    let mut w = shared(4, 6);
    let (a, b, c) = (conscripts(&mut w), conscripts(&mut w), conscripts(&mut w));
    cut_to(&mut w, b, 3);
    cut_to(&mut w, c, 3);
    assert!(enter(&mut w, a) && !enter(&mut w, b), "six men fill it");
    w.apply_commands(0, &[SimCommand::Ungarrison { squad_id: a }]);
    assert!(enter(&mut w, b) && enter(&mut w, c), "three and three fit");
    // A hold smaller than the squad never takes it.
    let mut w = shared(1, 5);
    let a = conscripts(&mut w);
    assert!(!enter(&mut w, a));
}

/// One place left and two squads at the door in the same tick.
#[test]
fn the_last_place_goes_to_the_lower_id() {
    let mut w = shared(1, 6);
    let (a, b) = (conscripts(&mut w), conscripts(&mut w));
    w.apply_commands(0, &[go_in(b), go_in(a)]);
    assert_eq!(w.pending_garrison.len(), 2);
    let door = w.world_buildings[0].door_approach_points()[0];
    for id in [a, b] {
        (
            w.squads.get_mut(&id).unwrap().x,
            w.squads.get_mut(&id).unwrap().z,
        ) = door;
    }
    w.step();
    assert!(inside(&w, a) && !inside(&w, b));
    assert!(w.pending_garrison.is_empty());
    let late = &w.squads[&b];
    assert!(
        late.waypoints.is_empty() && late.target_pos.is_none(),
        "stopped at once"
    );
}

#[test]
fn a_late_squad_walks_on_while_there_is_room() {
    let mut w = shared(2, 12);
    let (a, b) = (conscripts(&mut w), conscripts(&mut w));
    put(&mut w, b, 0.0, HOUSE_Z + 40.0);
    w.apply_commands(0, &[go_in(a), go_in(b)]);
    let mut waited = false;
    for _ in 0..40 * SIM_TICK_HZ {
        w.step();
        waited |= inside(&w, a) && !inside(&w, b);
        if inside(&w, b) {
            break;
        }
    }
    assert!(waited, "a was in first");
    assert!(inside(&w, a) && inside(&w, b));
}

#[test]
fn an_enemy_cannot_enter_a_held_house() {
    let mut w = shared(4, 24);
    let a = conscripts(&mut w);
    let foe = rifles(&mut w, 1, 0.0, HOUSE_Z + 25.0);
    assert!(enter(&mut w, a));
    assert!(!enter(&mut w, foe) && w.pending_garrison.is_empty());
    // Nor when both stand at the door of the empty house together.
    w.apply_commands(0, &[SimCommand::Ungarrison { squad_id: a }]);
    let door = w.world_buildings[0].door_approach_points()[0];
    for id in [a, foe] {
        put(&mut w, id, door.0, door.1);
        w.pending_garrison.insert(id, HOUSE);
    }
    w.step();
    assert!(inside(&w, a) && !inside(&w, foe));
}

#[test]
fn a_teammate_shares_the_house() {
    let players = vec![
        (0, Faction::Soviet),
        (0, Faction::Soviet),
        (1, Faction::Wehrmacht),
    ];
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup { seed: 31, players },
    );
    hut(&mut w, 2);
    (
        w.world_buildings[0].num_squad_slots,
        w.world_buildings[0].num_slots,
    ) = (2, 12);
    let (mine, his) = (
        rifles(&mut w, 0, 0.0, HOUSE_Z),
        rifles(&mut w, 1, 0.0, HOUSE_Z),
    );
    assert!(enter(&mut w, mine) && enter(&mut w, his));
    // Each sends out only his own.
    w.apply_commands(0, &[SimCommand::Ungarrison { squad_id: his }]);
    assert!(inside(&w, his));
}

#[test]
fn a_refused_squad_stays_in_its_house() {
    let mut w = shared(1, 12);
    let mut next_door = w.world_buildings[0].clone();
    (next_door.id, next_door.entity_id, next_door.x) = (HOUSE + 1, HOUSE + 1, 40.0);
    w.world_buildings.push(next_door);
    let (a, b) = (conscripts(&mut w), conscripts(&mut w));
    assert!(enter(&mut w, a));
    put(&mut w, b, 40.0, HOUSE_Z);
    w.apply_commands(
        0,
        &[SimCommand::Garrison {
            squad_id: b,
            building_id: HOUSE + 1,
        }],
    );
    assert_eq!(w.world_buildings[1].occupants, [b]);
    w.apply_commands(0, &[go_in(b)]);
    assert_eq!(
        w.squads[&b].garrisoned_in,
        Some(HOUSE + 1),
        "it was put out in the street"
    );
    assert_eq!(w.world_buildings[1].occupants, [b]);
}

#[test]
fn one_squad_leaves_and_the_other_stays() {
    let (mut w, a, b) = two_inside();
    let c = conscripts(&mut w);
    assert!(!enter(&mut w, c));
    w.apply_commands(0, &[SimCommand::Ungarrison { squad_id: a }]);
    assert!(!inside(&w, a) && inside(&w, b));
    assert!(enter(&mut w, c));
    assert_eq!(w.world_buildings[0].occupants, [b, c]);
    // Everybody out at once: nobody is left in the walls.
    w.apply_commands(
        0,
        &[b, c].map(|squad_id| SimCommand::Ungarrison { squad_id }),
    );
    for _ in 0..5 * SIM_TICK_HZ {
        w.step();
    }
    for id in [b, c] {
        let sq = &w.squads[&id];
        assert!(
            !w.world_buildings[0].footprint_contains(sq.x, sq.z, -0.1),
            "at ({}, {})",
            sq.x,
            sq.z
        );
    }
    assert!(w.world_buildings[0].occupants.is_empty());
}

// ---- Losses ----------------------------------------------------------------------------------

/// A garrison shot dead in a standing house used to keep the house shut for the whole match.
#[test]
fn a_shot_out_garrison_frees_the_house() {
    let mut w = shared(1, 6);
    let a = conscripts(&mut w);
    assert!(enter(&mut w, a));
    let foe = rifles(&mut w, 1, 0.0, HOUSE_Z + GAP_M);
    cut_to(&mut w, a, 1);
    w.squads.get_mut(&a).unwrap().model_hps[0] = 0.5;
    w.squads.get_mut(&a).unwrap().hold_fire = true;
    for _ in 0..60 * SIM_TICK_HZ {
        w.step();
        if !w.squads.contains_key(&a) {
            break;
        }
    }
    assert!(!w.squads.contains_key(&a), "shot out");
    assert!(!w.world_buildings[0].destroyed && w.world_buildings[0].occupants.is_empty());
    assert!(enter(&mut w, foe));
}

#[test]
fn collapse_kills_every_squad_inside() {
    let (mut w, a, b) = two_inside();
    let wiped = |w: &SimWorld| {
        w.tickers
            .iter()
            .filter(|t| t.text == "SQUAD WIPED!")
            .count()
    };
    let (lost, tickers) = (w.players[0].squads_lost, wiped(&w));
    w.apply_world_structure_damage(HOUSE, 1e8, None);
    assert!(w.world_buildings[0].destroyed && w.world_buildings[0].occupants.is_empty());
    assert!(!w.squads.contains_key(&a) && !w.squads.contains_key(&b));
    assert_eq!(w.players[0].squads_lost, lost + 2);
    assert_eq!(wiped(&w), tickers + 2);
}

/// `(damage to each squad, wear of the house)` of `squads` squads inside after `secs` of
/// `fire`.
fn burn(squads: usize, secs: u32, fire: impl Fn(&mut SimWorld)) -> (Vec<f32>, f32) {
    let mut w = shared(2, 12);
    let ids: Vec<SquadId> = (0..squads).map(|_| conscripts(&mut w)).collect();
    for id in &ids {
        assert!(enter(&mut w, *id));
    }
    // Counted in full steps on a house of ordinary health.
    (w.world_buildings[0].hp, w.world_buildings[0].max_hp) = (1000.0, 1000.0);
    fire(&mut w);
    let hp = |w: &SimWorld| {
        ids.iter()
            .map(|id| w.squads[id].total_hp())
            .collect::<Vec<_>>()
    };
    let before = hp(&w);
    for _ in 0..secs * SIM_TICK_HZ {
        w.step();
    }
    let hurt = before.iter().zip(hp(&w)).map(|(a, b)| a - b).collect();
    (hurt, 1000.0 - w.world_buildings[0].hp)
}

#[test]
fn a_burning_house_burns_all_and_wears_once() {
    let alight = |w: &mut SimWorld| {
        w.heat_building(HOUSE, 1e6, None);
        assert_eq!(w.building_fire_stage(HOUSE), BuildingFireStage::Burning);
    };
    let zone = |w: &mut SimWorld| {
        let source = DamageSource {
            player: 1,
            squad_id: None,
            name: "Molotov Cocktail".into(),
            role: SquadRole::LineInfantry,
            is_mortar: false,
        };
        // Wide enough for every man, and too short to light the house.
        w.spawn_fire_zone(0.0, HOUSE_Z, 9.0, 1, SIM_TICK_HZ, 5.0, &source);
    };
    let (one, two) = (burn(1, 2, alight), burn(2, 2, alight));
    assert!(one.0[0] > 0.0 && one.1 > 0.0, "{one:?}");
    assert_eq!((two.0[0], two.0[1], two.1), (one.0[0], one.0[0], one.1));
    let (one, two) = (burn(1, 1, zone), burn(2, 1, zone));
    assert!(one.0[0] > 0.0 && one.1 > 0.0, "{one:?}");
    assert!(two.0.iter().all(|hurt| *hurt > 0.0), "{two:?}");
    assert_eq!(two.1, one.1, "the same fire on the same walls");
}

#[test]
fn a_grenade_hurts_both_squads() {
    let (mut w, a, b) = two_inside();
    let hp = |w: &SimWorld| [a, b].map(|id| w.squads.get(&id).map_or(0.0, Squad::total_hp));
    let before = hp(&w);
    w.apply_aoe_blast(0.0, HOUSE_Z, 6.0, 60.0, 0.0, None, 0.0);
    let after = hp(&w);
    assert!(
        after[0] < before[0] && after[1] < before[1],
        "{before:?} -> {after:?}"
    );
}

/// A house a teammate's squad is walking to is taken, for his side only: two computer players
/// used to send a squad each into the same one.
#[test]
fn a_house_with_a_squad_on_its_way_is_spoken_for() {
    let mut w = shared(2, 24);
    let id = conscripts(&mut w);
    put(&mut w, id, 0.0, HOUSE_Z + 40.0);
    let spot = |w: &SimWorld, player: PlayerId| {
        let obs = w.observe(player);
        let g = obs
            .garrison_spots
            .iter()
            .find(|g| g.building_id == HOUSE)
            .expect("the hut");
        (g.occupied, g.friendly)
    };
    assert_eq!(spot(&w, 0), (false, false));
    w.apply_commands(0, &[go_in(id)]);
    assert!(!inside(&w, id), "it has to walk");
    assert_eq!(spot(&w, 0), (true, true));
    assert_eq!(spot(&w, 1), (false, false), "the enemy is not told");
    w.apply_commands(0, &[SimCommand::Stop { squad_id: id }]);
    assert_eq!(spot(&w, 0), (false, false));
}

// ---- Windows ---------------------------------------------------------------------------------

/// The soldiers of each squad of team 0 who open fire on `foe` in `secs`.
fn men_firing(w: &mut SimWorld, foe: SquadId, secs: u32) -> BTreeMap<SquadId, BTreeSet<u32>> {
    let mut men: BTreeMap<SquadId, BTreeSet<u32>> = BTreeMap::new();
    let at = (w.squads[&foe].x, w.squads[&foe].z);
    for _ in 0..secs * SIM_TICK_HZ {
        put(w, foe, at.0, at.1);
        w.step();
        for s in w
            .last_shot_shooters
            .iter()
            .filter(|s| w.squads.get(&s.squad_id).is_some_and(|q| q.team == 0))
        {
            men.entry(s.squad_id).or_default().insert(s.model_index);
        }
    }
    men
}

#[test]
fn two_squads_share_the_windows() {
    // Windows, then the men of the first and of the second squad who shoot.
    for (windows, first, second) in [(1, 1, 0), (2, 1, 1), (3, 2, 1), (8, 4, 4)] {
        let mut w = world();
        hut(&mut w, windows);
        (
            w.world_buildings[0].num_squad_slots,
            w.world_buildings[0].num_slots,
        ) = (2, 12);
        let (a, b) = (conscripts(&mut w), conscripts(&mut w));
        assert!(enter(&mut w, a) && enter(&mut w, b));
        let foe = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
        let men = men_firing(&mut w, foe, 30);
        let count = |id| men.get(&id).map_or(0, BTreeSet::len);
        assert_eq!((count(a), count(b)), (first, second), "{windows} windows");
    }
}

/// Who holds his fire, cannot reach the target or was ordered to shoot at somebody behind
/// another wall leaves the window to the others; a machine gun takes its one first.
#[test]
fn a_window_goes_to_somebody_who_can_use_it() {
    let mut w = world();
    hut(&mut w, 1);
    let south = GarrisonSlotMarker {
        pos: [0.0, 0.25, -3.0],
        out: (0.0, -1.0),
    };
    w.world_buildings[0].window_markers.push(south);
    (
        w.world_buildings[0].num_squad_slots,
        w.world_buildings[0].num_slots,
    ) = (3, 24);
    let (a, b) = (conscripts(&mut w), conscripts(&mut w));
    assert!(enter(&mut w, a) && enter(&mut w, b));
    let north = |w: &SimWorld, id: SquadId| {
        let ports = w.garrison_fire_ports(&w.squads[&id], None).unwrap();
        ports.free_toward(0.0, HOUSE_Z + GAP_M, GAP_M * GAP_M, false)
    };
    let shares = |w: &SimWorld| (north(w, a), north(w, b));
    assert_eq!(shares(&w), (1, 0));

    w.squads.get_mut(&a).unwrap().hold_fire = true;
    assert_eq!(shares(&w).1, 1);
    // An ordered shot is fired all the same, and takes its window.
    let ahead = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
    w.squads.get_mut(&a).unwrap().focus_target = Some(ahead);
    assert_eq!(shares(&w), (1, 0));
    w.squads.get_mut(&a).unwrap().focus_target = None;
    w.squads.remove(&ahead);
    w.squads.get_mut(&a).unwrap().hold_fire = false;

    let range = w.squads[&a].weapon.range_far;
    w.squads.get_mut(&a).unwrap().weapon.range_far = GAP_M - 1.0;
    assert_eq!(shares(&w).1, 1);
    assert!(w.garrison_bears_on(&w.squads[&b], 0.0, HOUSE_Z + GAP_M));
    w.squads.get_mut(&a).unwrap().weapon.range_far = range;
    assert!(!w.garrison_bears_on(&w.squads[&b], 0.0, HOUSE_Z + GAP_M));

    let behind = dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z - GAP_M);
    w.squads.get_mut(&a).unwrap().focus_target = Some(behind);
    assert_eq!(shares(&w).1, 1, "a was sent to the south window");
    w.squads.get_mut(&a).unwrap().focus_target = None;

    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    assert!(enter(&mut w, mg));
    assert_eq!(shares(&w), (0, 0));
    assert!(
        w.garrison_fire_ports(&w.squads[&mg], None).is_none(),
        "nothing limits the gun"
    );
}

#[test]
fn both_squads_are_drawn_at_windows() {
    let mut w = shared(2, 12);
    let a = conscripts(&mut w);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    assert!(enter(&mut w, a) && enter(&mut w, mg));
    let at = w.garrison_window_occupants(HOUSE);
    assert_eq!(at.len(), 8, "a man at every window");
    let slots: BTreeSet<u8> = at.iter().map(|(_, win, _)| win.slot).collect();
    assert_eq!(slots.len(), at.len(), "one man each");
    let ids: Vec<SquadId> = at.iter().map(|(id, ..)| *id).collect();
    assert_eq!(
        ids,
        [mg, mg, mg, mg, a, a, a, a],
        "the gun first, squad by squad"
    );
}

// ---- Saves -----------------------------------------------------------------------------------

#[test]
fn a_shared_house_survives_a_snapshot() {
    let (mut w, a, b) = two_inside();
    dummy(&mut w, SquadRole::LineInfantry, 0.0, HOUSE_Z + GAP_M);
    let mut copy = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(copy.world_buildings[0].occupants, [a, b]);
    assert_eq!(copy.state_hash(), w.state_hash());
    for _ in 0..100 {
        w.step();
        copy.step();
    }
    assert_eq!(copy.state_hash(), w.state_hash());
    copy.world_buildings[0].occupants.reverse();
    assert_ne!(
        copy.state_hash(),
        w.state_hash(),
        "the order decides who shoots"
    );
}

// ---- The installed game ----------------------------------------------------------------------

fn number(t: &poz2_rgd::RgdTable, path: &[&str]) -> Option<f32> {
    let v = t.get_path(path)?;
    v.as_f32().or_else(|| v.as_i32().map(|n| n as f32))
}

/// The parsed blueprints of the map objects with `hold_ext`.
fn holds(vfs: &poz2_vfs::Vfs) -> Vec<(String, poz2_rgd::RgdFile)> {
    let paths = vfs.iter().map(|e| e.vfs_path.clone());
    paths
        .filter(|p| p.starts_with("attrib/ebps/environment/") && p.ends_with(".rgd"))
        .filter_map(|p| {
            let rgd = poz2_rgd::RgdFile::parse(&vfs.read(&p).ok()?).ok()?;
            rgd.root.get("hold_ext").is_some().then_some((p, rgd))
        })
        .collect()
}

#[test]
fn live_no_map_house_holds_more_squads() {
    let Some(lv) = live() else { return };
    let squads = holds(&lv.vfs)
        .iter()
        .filter_map(|(_, r)| number(&r.root, &["hold_ext", "num_squad_slots"]))
        .max_by(f32::total_cmp);
    assert_eq!(
        squads,
        Some(super::garrison_entry::MOST_HOUSE_SQUADS as f32)
    );
}

/// Every house of a retail map has the places its blueprint gives it, and takes in as many
/// squads as that allows.
#[test]
fn live_house_places_match_hold_ext() {
    let Some(lv) = live() else { return };
    let map = ScenarioMap::load_from_vfs(&lv.vfs, "langres").unwrap();
    let setup = MatchSetup {
        seed: 3,
        players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
    };
    let mut w = SimWorld::from_map_with_setup(map, lv.db.clone(), &setup);
    w.enrich_world_buildings_from_vfs(&lv.vfs);
    w.players[0].popcap_max = 5000;
    let retail: BTreeMap<String, (f32, f32)> = holds(&lv.vfs)
        .into_iter()
        .filter_map(|(path, r)| {
            let places = |field| number(&r.root, &["hold_ext", field]);
            Some((
                poz2_map::walls::prop_stem(&path),
                (places("num_slots")?, places("num_squad_slots")?),
            ))
        })
        .collect();
    let mut shared = 0;
    for b in w.world_buildings.clone() {
        let ebp = &w
            .map()
            .placed_entities
            .iter()
            .find(|e| e.id == b.entity_id)
            .unwrap()
            .ebp_name;
        let stem = poz2_map::walls::prop_stem(ebp);
        assert_eq!(
            (b.num_slots as f32, b.num_squad_slots as f32),
            retail[&stem],
            "{stem}"
        );
        let squads: Vec<SquadId> = (0..=b.num_squad_slots)
            .map(|_| w.spawn_squad(0, SquadRole::LineInfantry).unwrap())
            .collect();
        let men = w.squads[&squads[0]].models;
        let went_in = squads
            .iter()
            .filter(|id| w.enter_garrison(**id, b.id))
            .count() as u32;
        assert_eq!(went_in, b.num_squad_slots.min(b.num_slots / men), "{stem}");
        shared += u32::from(went_in > 1);
        w.squads.clear();
    }
    assert!(shared > 0, "a house that takes several squads");
}

// ---- Dug-in firing slots ---------------------------------------------------------------------

#[test]
fn a_dug_in_slot_keeps_its_height_and_a_breach_does_not() {
    for subtype in ["medium", "infantry only"] {
        assert_eq!(
            (slot_floor(subtype, -1.25), slot_floor(subtype, 2.5)),
            (-1.25, 2.5)
        );
    }
    assert_eq!(
        (
            slot_floor("destroyed panel", -6.0),
            slot_floor("destroyed panel", 0.5)
        ),
        (0.0, 0.5)
    );
}

/// The Pantherturm's and the trenches' firing slots lie below the ground, as authored.
#[test]
fn live_dug_in_slots_keep_their_authored_height() {
    use crate::construction::construction_markers::KEY_TRANSFORM_M31;
    let Some(lv) = live() else { return };
    let mut dug_in = BTreeSet::new();
    for (path, rgd) in holds(&lv.vfs) {
        let markers = decode_garrison_markers(&rgd.root);
        assert!(markers.breaches.iter().all(|m| m.pos[1] >= 0.0), "{path}");
        let Some(table) = rgd
            .root
            .get_path(&["marker_ext", "Markers"])
            .and_then(|v| v.as_table())
        else {
            continue;
        };
        let mut authored: Vec<(String, f32)> = table
            .entries
            .iter()
            .filter_map(|e| e.value.as_table())
            .filter(|m| {
                let text = |key| m.get(key).and_then(|v| v.as_str());
                text("type") == Some("combat slot") && text("subtype") == Some("medium")
            })
            .filter_map(|m| {
                let y = m.get_by_hash(KEY_TRANSFORM_M31)?.as_f32()?;
                Some((m.get("name")?.as_str()?.to_ascii_lowercase(), y))
            })
            .collect();
        authored.sort_by(|a, b| a.0.cmp(&b.0));
        if !authored.iter().any(|(_, y)| *y < -0.5) || authored.len() != markers.windows.len() {
            continue;
        }
        let heights: Vec<f32> = markers.windows.iter().map(|m| m.pos[1]).collect();
        assert_eq!(
            heights,
            authored.iter().map(|(_, y)| *y).collect::<Vec<_>>(),
            "{path}"
        );
        dug_in.insert(poz2_map::walls::prop_stem(&path));
    }
    for hold in ["pantherturm", "trench"] {
        assert!(
            dug_in.iter().any(|stem| stem.contains(hold)),
            "{hold}: {dug_in:?}"
        );
    }
}
