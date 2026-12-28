//! Milestone 27 lane A: retail `build_sync` touch markers and the vehicle repair rim.
//! Live-archive tests return early when no CoH2 install is mounted.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::construction::construction_markers::*;

// ---- helpers ------------------------------------------------------------------------

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 2727,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// Distance from each of `sid`'s men to the marker he claimed on `site`.
fn marker_gaps(w: &SimWorld, sid: SquadId, site: WorkSite) -> Vec<Option<f32>> {
    let sq = &w.squads[&sid];
    let slots = w.site_slots(site).expect("site slots");
    let Some(claim) = w.m27.claims.get(&sid) else {
        return Vec::new();
    };
    assert_eq!(claim.site, site);
    SimWorld::model_positions(sq)
        .iter()
        .zip(claim.slots.iter())
        .map(|(p, k)| k.map(|k| dist_sq(p.0, p.1, slots.slots[k].0, slots.slots[k].1).sqrt()))
        .collect()
}

fn stats(xs: &[f32]) -> (f32, f32, f32) {
    let min = xs.iter().copied().fold(f32::MAX, f32::min);
    let max = xs.iter().copied().fold(f32::MIN, f32::max);
    (min, xs.iter().sum::<f32>() / xs.len() as f32, max)
}

// ---- 1. retail markers from AttribArchive.sga -----------------------------------------

/// Regenerate `build_markers.json` from the live archive:
/// `M27_MARKERS_OUT=<path> cargo test -p poz2-sim regenerate_offline_markers -- --ignored`.
#[test]
#[ignore]
fn regenerate_offline_markers() {
    let Some(vfs) = live_vfs() else { return };
    let out = std::env::var("M27_MARKERS_OUT").expect("M27_MARKERS_OUT");
    let constructions = crate::construction::retail_constructions::offline_retail_constructions();
    let markers = load_build_markers_from_vfs(&vfs, &constructions);
    let hulls = load_vehicle_hulls_from_vfs(&vfs);
    std::fs::write(&out, offline_markers_json(&markers, &hulls)).unwrap();
}

/// The blueprint table of `M25-blueprint.md` §1: slots and the min / mean / max gap of the
/// markers outside the simbox, measured from the live archive.
const RETAIL_MARKER_TABLE: [(&str, usize, (f32, f32, f32)); 11] = [
    ("barracks_mp", 12, (0.20, 0.53, 1.06)),
    ("tank_depot_mp", 14, (0.53, 0.85, 1.30)),
    ("bunker_mp", 12, (-0.41, 0.23, 0.66)),
    ("observation_post_fuel_mp", 10, (1.25, 1.66, 2.08)),
    ("repair_station_mp", 12, (-0.45, 0.52, 1.05)),
    ("sand_bag_soviet__construction__mp", 15, (0.09, 0.31, 0.47)),
    (
        "german_sandbag_fence__construction__",
        8,
        (0.83, 0.98, 1.13),
    ),
    ("barbed_wire_fence__construction__mp", 6, (0.98, 1.06, 1.13)),
    ("teller_mine_mp", 4, (0.67, 0.75, 0.89)),
    ("soviet_mine_mp", 6, (0.19, 0.49, 0.75)),
    ("mine_field_mp", 4, (0.43, 0.53, 0.67)),
];

#[test]
fn live_build_sync_markers_match_the_retail_table() {
    let Some(vfs) = live_vfs() else { return };
    let constructions = crate::construction::retail_constructions::offline_retail_constructions();
    let live = load_build_markers_from_vfs(&vfs, &constructions);
    for (ebp, slots, (min, mean, max)) in RETAIL_MARKER_TABLE {
        let set = live.get(ebp).unwrap_or_else(|| panic!("{ebp} decodes"));
        assert_eq!(set.markers.len(), slots, "{ebp} build_sync slots");
        let got = stats(&set.rim_gaps());
        for (g, want, what) in [
            (got.0, min, "min"),
            (got.1, mean, "mean"),
            (got.2, max, "max"),
        ] {
            assert!(
                (g - want).abs() <= 0.02,
                "{ebp} {what} rim gap {g:.3}, retail {want}"
            );
        }
    }
    // Every base building of the five armies and every buildable defense has its geometry.
    for f in [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
        Faction::British,
    ] {
        for k in [
            BuildingKind::Hq,
            BuildingKind::Barracks,
            BuildingKind::SupportDepot,
            BuildingKind::MotorPool,
            BuildingKind::TankDepot,
        ] {
            let ebp = building_marker_ebp(f, k).unwrap();
            assert!(
                live.contains_key(ebp),
                "{f:?} {k:?} ({ebp}) has a simbox or markers"
            );
        }
    }
    for row in constructions.iter() {
        if crate::construction::retail_constructions::construction_runtime(&row.spec.ebp)
            .field_kind()
            .is_some()
        {
            assert!(live.contains_key(&row.spec.ebp), "{} decodes", row.spec.ebp);
        }
    }
}

#[test]
fn markers_are_mirrored_into_engine_model_space() {
    // Retail barracks `build_sync_01` sits at relic (-2.25, 2.99): S_x puts it at (+2.25, 2.99).
    let db = ArmyStatsDb::defaults();
    let set = &db.build_markers["barracks_mp"];
    assert!(
        (set.markers[0].0 - 2.25).abs() < 0.01 && (set.markers[0].1 - 2.99).abs() < 0.01,
        "{:?}",
        set.markers[0]
    );
    assert_eq!((set.half_x, set.half_z), (2.85, 3.06));
    // Repair station markers are `build_marker_001..012`.
    assert_eq!(db.build_markers["repair_station_mp"].markers.len(), 12);
}

#[test]
fn offline_marker_table_is_the_live_archive() {
    let Some(vfs) = live_vfs() else { return };
    let constructions = crate::construction::retail_constructions::offline_retail_constructions();
    let live = load_build_markers_from_vfs(&vfs, &constructions);
    let hulls = load_vehicle_hulls_from_vfs(&vfs);
    let db = ArmyStatsDb::defaults();
    assert_eq!(
        *live, *db.build_markers,
        "embedded build_sync table is out of date"
    );
    assert_eq!(
        *hulls, *db.vehicle_hulls,
        "embedded hull table is out of date"
    );
    // T-34/76: simbox 1.81 x 3.44 (3.6 x 6.9 m).
    assert_eq!(hulls.get("t_34_76_squad_mp").copied(), Some((1.81, 3.44)));
}

#[test]
fn markers_turn_with_the_building_yaw() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let (x, z) = base::base_territory::base_site(&w, 0, BuildingKind::Barracks);
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x,
            z,
        }],
    );
    let idx = w
        .buildings
        .iter()
        .position(|b| b.owner == 0 && b.kind == BuildingKind::Barracks)
        .unwrap();
    let bid = w.buildings[idx].id;
    w.buildings[idx].yaw = 0.0;
    let flat = w.site_slots(WorkSite::Building(bid)).unwrap();
    assert!(flat.from_markers);
    assert_eq!(flat.slots.len(), 12);
    let (bx, bz) = (w.buildings[idx].x, w.buildings[idx].z);
    let m0 = w.stats.build_markers["barracks_mp"].markers[0];
    assert!(
        (flat.slots[0].0 - (bx + m0.0)).abs() < 1e-3
            && (flat.slots[0].1 - (bz + m0.1)).abs() < 1e-3
    );
    // A quarter turn: `from_rotation_y(π/2)` maps local +Z onto world +X.
    w.buildings[idx].yaw = std::f32::consts::FRAC_PI_2;
    let turned = w.site_slots(WorkSite::Building(bid)).unwrap();
    assert!(
        (turned.slots[0].0 - (bx + m0.1)).abs() < 1e-3,
        "{:?}",
        turned.slots[0]
    );
    assert!(
        (turned.slots[0].1 - (bz - m0.0)).abs() < 1e-3,
        "{:?}",
        turned.slots[0]
    );
}

// ---- 2. builders walk onto their markers ----------------------------------------------

fn build_barracks_from(start: (f32, f32)) -> (SimWorld, SquadId, BuildingId) {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.squads.retain(|_, s| s.role != SquadRole::Pioneer);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, start.0, start.1);
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: -60.0,
            z: 12.0,
        }],
    );
    let bid = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Barracks)
        .unwrap()
        .id;
    w.apply_commands(
        0,
        &[SimCommand::ConstructBuilding {
            squad_id: eng,
            building_id: bid,
        }],
    );
    (w, eng, bid)
}

#[test]
fn engineers_walk_onto_their_barracks_build_sync_markers() {
    let (mut w, eng, bid) = build_barracks_from((-60.0, 45.0));
    let site = WorkSite::Building(bid);
    let progress = |w: &SimWorld| {
        w.buildings
            .iter()
            .find(|b| b.id == bid)
            .unwrap()
            .build_progress
    };
    // Walking in: no work while every man is away from his marker.
    let mut started = false;
    for _ in 0..(25 * SIM_TICK_HZ) {
        let before = progress(&w);
        w.step();
        let near = marker_gaps(&w, eng, site)
            .iter()
            .flatten()
            .any(|g| *g <= MARKER_WORK_REACH_M);
        if progress(&w) > before {
            assert!(near, "no hammering before a man reaches his marker");
            started = true;
            break;
        }
    }
    assert!(
        started,
        "construction starts once the men reach their markers"
    );
    steps(&mut w, 3.0);
    let gaps = marker_gaps(&w, eng, site);
    let models = w.squads[&eng].models as usize;
    assert_eq!(gaps.len(), models);
    for g in &gaps {
        let g = g.expect("every engineer holds a marker (12 slots, max 8 builders)");
        assert!(
            g <= MARKER_ARRIVAL_M,
            "engineer stands on his build_sync marker ({gaps:?})"
        );
    }
    // Distinct markers, all on the retail barracks set.
    let claim = &w.m27.claims[&eng];
    let mut ks: Vec<usize> = claim.slots.iter().flatten().copied().collect();
    ks.sort();
    ks.dedup();
    assert_eq!(ks.len(), models, "one marker per man");
    // The men face the building.
    let sq = &w.squads[&eng];
    let b = w.buildings.iter().find(|b| b.id == bid).unwrap();
    let want = (b.x - sq.x).patan2(b.z - sq.z);
    let turn = wrap_angle(sq.desired_facing.unwrap_or(sq.facing_yaw) - want);
    assert!(turn.abs() < 0.05, "facing the barracks ({turn})");
    let before = progress(&w);
    steps(&mut w, 0.5);
    assert!(
        progress(&w) > before,
        "construction advances on the markers"
    );
}

#[test]
fn engineers_seven_metres_off_do_not_build() {
    let (mut w, eng, bid) = build_barracks_from((-60.0, 45.0));
    let b = w.buildings.iter().find(|b| b.id == bid).unwrap().clone();
    // Freeze the squad 7 m outside the barracks simbox, not walking.
    for _ in 0..(4 * SIM_TICK_HZ) {
        let sq = w.squads.get_mut(&eng).unwrap();
        sq.x = b.x;
        sq.z = b.z + 3.06 + 7.0;
        sq.target_pos = None;
        sq.waypoints.clear();
        sq.slot_offsets = vec![(0.0, 0.0); sq.models as usize];
        sq.slot_goal_offsets = sq.slot_offsets.clone();
        sq.speed = 0.0;
        let before = w
            .buildings
            .iter()
            .find(|x| x.id == bid)
            .unwrap()
            .build_progress;
        w.step();
        let after = w
            .buildings
            .iter()
            .find(|x| x.id == bid)
            .unwrap()
            .build_progress;
        assert!(
            after <= before + 1e-6,
            "no construction from 7 m away ({before} -> {after})"
        );
    }
}

#[test]
fn engineers_touch_the_soviet_sandbag_markers() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, con, -30.0, 40.0);
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: con,
            kind: FieldDefenseKind::Sandbags,
            x: -30.0,
            z: 20.0,
            yaw: 0.0,
        }],
    );
    let did = w.field_defenses.last().unwrap().id;
    assert_eq!(w.squads[&con].order, OrderKind::ConstructDefense(did));
    let site = WorkSite::Defense(did);
    let slots = w.site_slots(site).unwrap();
    assert!(
        slots.from_markers,
        "sandbags use their retail build_sync markers"
    );
    let progress = |w: &SimWorld| {
        w.field_defenses
            .iter()
            .find(|d| d.id == did)
            .unwrap()
            .build_progress
    };
    let mut started = false;
    for _ in 0..(20 * SIM_TICK_HZ) {
        let before = progress(&w);
        w.step();
        let near = marker_gaps(&w, con, site)
            .iter()
            .flatten()
            .any(|g| *g <= MARKER_WORK_REACH_M);
        if progress(&w) > before {
            assert!(near, "no work before a man reaches his marker");
            started = true;
            break;
        }
    }
    assert!(started, "the wall gets built once the men reach it");
    steps(&mut w, 2.5);
    let d = w
        .field_defenses
        .iter()
        .find(|d| d.id == did)
        .unwrap()
        .clone();
    if d.build_progress < 0.999 {
        for g in marker_gaps(&w, con, site) {
            assert!(
                g.expect("every man holds a marker") <= MARKER_ARRIVAL_M,
                "on his sandbag marker"
            );
        }
        // Markers hug the bags: each keeps its retail gap (at most 0.47 m) to the wall's face.
        let shape = w.defense_work_shape(did).unwrap();
        for m in &slots.slots {
            assert!(
                shape.rim_distance(m.0, m.1) <= 0.48,
                "sandbag marker {m:?} touches the wall"
            );
        }
        for p in SimWorld::model_positions(&w.squads[&con]) {
            assert!(
                shape.rim_distance(p.0, p.1) <= 0.48 + MARKER_ARRIVAL_M,
                "hands on the sandbags at {p:?}"
            );
            assert!(p.1 > d.z, "near face (the squad came from +z): {p:?}");
        }
    }
}

#[test]
fn sandbag_builders_seven_metres_off_do_not_build() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let con = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, con, -30.0, 40.0);
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: con,
            kind: FieldDefenseKind::Sandbags,
            x: -30.0,
            z: 20.0,
            yaw: 0.0,
        }],
    );
    let did = w.field_defenses.last().unwrap().id;
    for _ in 0..(3 * SIM_TICK_HZ) {
        let sq = w.squads.get_mut(&con).unwrap();
        sq.x = -30.0;
        sq.z = 20.0 + 0.45 + 7.0;
        sq.target_pos = None;
        sq.waypoints.clear();
        sq.slot_offsets = vec![(0.0, 0.0); sq.models as usize];
        sq.slot_goal_offsets = sq.slot_offsets.clone();
        sq.speed = 0.0;
        w.step();
        let p = w
            .field_defenses
            .iter()
            .find(|d| d.id == did)
            .unwrap()
            .build_progress;
        assert!(p <= 1e-6, "no sandbags from 7 m away ({p})");
    }
}

#[test]
fn at_most_eight_builders_share_a_site_and_mines_have_their_own_slots() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.squads.retain(|_, s| s.role != SquadRole::Pioneer);
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: -60.0,
            z: 12.0,
        }],
    );
    let idx = w
        .buildings
        .iter()
        .position(|b| b.owner == 0 && b.kind == BuildingKind::Barracks)
        .unwrap();
    // The Tank Depot needs earlier tiers: lay its site directly.
    w.buildings[idx].kind = BuildingKind::TankDepot;
    let bid = w.buildings[idx].id;
    let mut crews = Vec::new();
    for i in 0..3 {
        let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
        put(&mut w, eng, -70.0 + 10.0 * i as f32, 40.0);
        crews.push(eng);
    }
    for &eng in &crews {
        w.apply_commands(
            0,
            &[SimCommand::ConstructBuilding {
                squad_id: eng,
                building_id: bid,
            }],
        );
    }
    steps(&mut w, 1.0);
    let slots = w.site_slots(WorkSite::Building(bid)).unwrap();
    assert_eq!(slots.slots.len(), 14, "tank depot build_sync_01..14");
    let mut held: Vec<usize> = crews
        .iter()
        .flat_map(|id| {
            let c = w
                .m27
                .claims
                .get(id)
                .unwrap_or_else(|| panic!("squad {id} claimed ({:?})", w.squads[id].order));
            c.slots.iter().flatten().copied().collect::<Vec<_>>()
        })
        .collect();
    let n = held.len();
    held.sort();
    held.dedup();
    assert_eq!(held.len(), n, "no two men share a marker");
    let men: usize = crews.iter().map(|id| w.squads[id].models as usize).sum();
    assert_eq!(n, men.min(MAX_BUILDERS_PER_SITE), "retail max_engineers 8");
}

#[test]
fn every_buildable_defense_has_retail_touch_slots() {
    let db = ArmyStatsDb::defaults();
    for (ebp, slots, _) in RETAIL_MARKER_TABLE {
        assert_eq!(
            db.build_markers[ebp].markers.len(),
            slots,
            "{ebp} (offline)"
        );
    }
    // A field defense without markers falls back to points just outside its footprint.
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let pio = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, pio, 0.0, 40.0);
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: pio,
            kind: FieldDefenseKind::TellerMine,
            x: 0.0,
            z: 30.0,
            yaw: 0.0,
        }],
    );
    let did = w.field_defenses.last().unwrap().id;
    let s = w.site_slots(WorkSite::Defense(did)).unwrap();
    assert!(s.from_markers);
    assert_eq!(s.slots.len(), 4, "teller_mine_mp build_sync_01..04");
}

// ---- 3. vehicle repair at the hull's simbox edge --------------------------------------

fn damaged_t34(w: &mut SimWorld, x: f32, z: f32, yaw: f32) -> SquadId {
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    put(w, tank, x, z);
    let t = w.squads.get_mut(&tank).unwrap();
    t.facing_yaw = yaw;
    t.turret_yaw = yaw;
    t.retail_squad = "t_34_76_squad_mp".into();
    t.current_model_hp = t.hp_per_model * 0.3;
    if let Some(last) = t.model_hps.last_mut() {
        *last = t.current_model_hp;
    }
    tank
}

#[test]
fn engineers_repair_a_t34_from_within_two_metres_of_its_hull() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, 20.0, 40.0);
    let tank = damaged_t34(&mut w, 20.0, 15.0, 0.6);
    let hull = w.vehicle_work_shape(&w.squads[&tank]);
    match hull {
        WorkShape::Box {
            half_len,
            half_depth,
            ..
        } => assert_eq!((half_len, half_depth), (1.81, 3.44)),
        WorkShape::Disc { .. } => panic!("T-34 hull is its simbox box"),
    }
    let hp0 = w.squads[&tank].current_model_hp;
    w.apply_commands(
        0,
        &[SimCommand::RepairVehicle {
            squad_id: eng,
            target_squad_id: tank,
        }],
    );
    let mut started = false;
    for _ in 0..(20 * SIM_TICK_HZ) {
        let before = w.squads[&tank].current_model_hp;
        w.step();
        let after = w.squads[&tank].current_model_hp;
        let hull = w.vehicle_work_shape(&w.squads[&tank]);
        let near = w.models_within_rim(eng, &hull, VEHICLE_REPAIR_REACH_M) > 0;
        if after > before {
            assert!(near, "no welding before a man reaches the hull");
            started = true;
            break;
        }
    }
    assert!(started, "repair starts at the hull");
    steps(&mut w, 2.0);
    let t = &w.squads[&tank];
    let hull = w.vehicle_work_shape(t);
    for p in SimWorld::model_positions(&w.squads[&eng]) {
        let gap = hull.rim_distance(p.0, p.1);
        assert!(
            gap <= VEHICLE_REPAIR_RANGE_M,
            "engineer {gap:.2} m off the T-34's simbox edge (men {:?}, tank at ({}, {}), squad at ({}, {}))",
            SimWorld::model_positions(&w.squads[&eng]),
            t.x,
            t.z,
            w.squads[&eng].x,
            w.squads[&eng].z
        );
    }
    let sq = &w.squads[&eng];
    let want = (t.x - sq.x).patan2(t.z - sq.z);
    let turn = wrap_angle(sq.desired_facing.unwrap_or(sq.facing_yaw) - want);
    assert!(turn.abs() < 0.05, "facing the hull ({turn})");
    assert!(
        w.squads[&tank].current_model_hp > hp0,
        "the tank is repaired"
    );
}

#[test]
fn engineers_seven_metres_off_a_t34_do_not_repair() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, 20.0, 40.0);
    let tank = damaged_t34(&mut w, 20.0, 15.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::RepairVehicle {
            squad_id: eng,
            target_squad_id: tank,
        }],
    );
    let hp0 = w.squads[&tank].current_model_hp;
    for _ in 0..(3 * SIM_TICK_HZ) {
        let sq = w.squads.get_mut(&eng).unwrap();
        // 7 m beyond the T-34's rear (simbox half length 3.44 m).
        sq.x = 20.0;
        sq.z = 15.0 - 3.44 - 7.0;
        sq.target_pos = None;
        sq.waypoints.clear();
        sq.slot_offsets = vec![(0.0, 0.0); sq.models as usize];
        sq.slot_goal_offsets = sq.slot_offsets.clone();
        sq.speed = 0.0;
        w.step();
    }
    assert_eq!(
        w.squads[&tank].current_model_hp, hp0,
        "no repair from 7 m away"
    );
    assert_eq!(
        w.squads[&eng].order,
        OrderKind::RepairVehicle(tank),
        "still on the job"
    );
}

// ---- 5. damaged-vehicle smoke and fire stage ------------------------------------------

#[test]
fn vehicle_damage_stage_follows_hull_health() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    for (frac, want) in [(0.75, 0u8), (0.40, 1), (0.15, 2), (0.50, 0), (0.25, 1)] {
        let t = w.squads.get_mut(&tank).unwrap();
        t.current_model_hp = t.hp_per_model * frac;
        t.model_hps = vec![t.current_model_hp];
        assert_eq!(vehicle_damage_stage(t), want, "{}% hp", frac * 100.0);
    }
    let i = w.squads.get_mut(&inf).unwrap();
    for hp in i.model_hps.iter_mut() {
        *hp *= 0.1;
    }
    assert_eq!(
        vehicle_damage_stage(&w.squads[&inf]),
        0,
        "infantry never smokes"
    );
}
