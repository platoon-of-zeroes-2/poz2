//! Milestone 57: JD's M57 playtest (BUG-121 to BUG-133, BUG-140), the simulation side.
//!
//! The `live_*` tests read the retail install (`AttribArchive.sga`, General Mud's `.sgb`)
//! and return early when it is not mounted.
use crate::*;
use crate::squads::dismounted_crews::DismountedCrewKind;

type Live = crate::combat::veterancy_and_ballistics_tests::Live;

fn rich(mut w: SimWorld) -> SimWorld {
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn live_pair(f0: Faction, f1: Faction) -> Option<(Live, SimWorld)> {
    let l = crate::combat::veterancy_and_ballistics_tests::live()?;
    let w = rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        l.db.clone(),
        &MatchSetup {
            seed: 5757,
            players: vec![(0, f0), (1, f1)],
        },
    ));
    Some((l, w))
}

fn offline_pair(f0: Faction, f1: Faction) -> SimWorld {
    rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 5757,
            players: vec![(0, f0), (1, f1)],
        },
    ))
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn spawn_stem(w: &mut SimWorld, player: PlayerId, stem: &str) -> SquadId {
    let bp = w
        .stats
        .retail_unit_blueprint(stem)
        .unwrap_or_else(|| panic!("{stem}: not fielded"))
        .clone();
    let id = w.spawn_blueprint(player, bp).expect(stem);
    w.squads.get_mut(&id).unwrap().retail_squad = stem.to_string();
    id
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let s = w.squads.get_mut(&id).unwrap();
    s.target_pos = None;
    s.waypoints.clear();
    s.order = OrderKind::None;
    s.cur_speed = 0.0;
}

fn sandbag_slot(rows: &[&crate::RetailConstructionRow]) -> u32 {
    rows.iter()
        .find(|r| r.spec.ebp == "wg_sandbag_fence__construction__mp")
        .map(|r| r.spec.ui_pos_raw)
        .unwrap()
}

fn rgd_str(l: &Live, path: &str, keys: &[&str]) -> Option<String> {
    let rgd = poz2_rgd::RgdFile::parse(&l.vfs.read(path).ok()?).ok()?;
    match rgd.root.get_path(keys)? {
        poz2_rgd::RgdValue::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn rgd_f32(l: &Live, path: &str, keys: &[&str]) -> Option<f32> {
    let rgd = poz2_rgd::RgdFile::parse(&l.vfs.read(path).ok()?).ok()?;
    rgd.root.get_path(keys)?.as_f32()
}

const FIELD_DEFENSES_PATH: &str =
    "attrib/commander_ability/aef/commander/passive/riflemen_defensive_buildings.rgd";

// ---------------------------------------------------------------------------------------
// BUG-121: Riflemen carbines and sandbags
// ---------------------------------------------------------------------------------------

#[test]
fn bug121_stock_riflemen_have_no_carbine_button_until_the_commander_unlock() {
    let mut w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
    let rifle = spawn_stem(&mut w, 0, "riflemen_squad_mp");
    let kit = w
        .squad_kit(&w.squads[&rifle])
        .expect("riflemen kit")
        .clone();
    let carbine = kit
        .upgrade("riflemen_carbine_dispatch_upg")
        .expect("carbine package in the kit");
    assert_eq!(
        carbine.display_gates,
        vec!["player:riflemen_carbine_specialization".to_string()]
    );
    let stems = |w: &SimWorld| {
        w.squad_retail_upgrades(rifle)
            .iter()
            .map(|u| u.spec.stem.clone())
            .collect::<Vec<_>>()
    };
    assert!(
        !stems(&w).contains(&"riflemen_carbine_dispatch_upg".to_string()),
        "hidden on stock Riflemen"
    );
    assert!(!w.upgrade_displayed(&w.squads[&rifle], carbine));
    // The commander upgrade shows it.
    w.players[0]
        .doctrine_unlocks
        .insert("attrib/upgrade/aef/riflemen_carbine_specialization.rgd".into());
    assert!(stems(&w).contains(&"riflemen_carbine_dispatch_upg".to_string()));
}

#[test]
fn bug121_riflemen_build_retail_sandbags_with_field_defenses() {
    let mut w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
    let rifle = spawn_stem(&mut w, 0, "riflemen_squad_mp");
    let menu = w.squad_retail_constructions(rifle);
    let mut ebps: Vec<&str> = menu.iter().map(|v| v.spec.ebp.as_str()).collect();
    ebps.sort_unstable();
    assert_eq!(
        ebps,
        [
            "aef_mine_riflemen_mp",
            "aef_sandbagwall_cover_specialization__construction__",
            "buildable_campfire_mp",
            "fighting_position_riflemen_mp",
            "wg_sandbag_fence__construction__mp",
        ]
    );
    let sandbags = menu
        .iter()
        .find(|v| v.spec.ebp == "wg_sandbag_fence__construction__mp")
        .unwrap();
    assert!(
        !sandbags.unlocked,
        "stock Riflemen build no sandbags (retail usage_and_display)"
    );
    assert_eq!((sandbags.spec.build_secs, sandbags.cost_mp), (90.0, 0.0));
    assert_eq!(
        construction_runtime("wg_sandbag_fence__construction__mp"),
        ConstructionRuntime::Field(FieldDefenseKind::Sandbags)
    );
    assert_eq!(
        construction_runtime("fighting_position_riflemen_mp"),
        ConstructionRuntime::Bunker {
            mg: false,
            reinforce_m: 0.0
        }
    );
    w.players[0]
        .doctrine_unlocks
        .insert(FIELD_DEFENSES_PATH.into());
    let menu = w.squad_retail_constructions(rifle);
    for ebp in [
        "aef_mine_riflemen_mp",
        "wg_sandbag_fence__construction__mp",
        "fighting_position_riflemen_mp",
    ] {
        assert!(
            menu.iter().any(|v| v.spec.ebp == ebp && v.unlocked),
            "{ebp} unlocked by Riflemen Field Defenses"
        );
    }
}

#[test]
fn live_bug121_riflemen_menu_and_carbine_gate_match_the_archive() {
    let Some((l, _)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let ucs =
        poz2_rgd::UcsTable::load_from_coh2_dir(&l.vfs.root_dir, "english").unwrap_or_default();
    let live = crate::construction::retail_constructions::load_retail_constructions_from_vfs(&l.vfs, &ucs);
    let rows: Vec<_> = live
        .iter()
        .filter(|r| r.builder_sbps == "riflemen_squad_mp")
        .collect();
    assert_eq!(rows.len(), 5);
    assert_eq!(sandbag_slot(&rows), 0, "retail ui_position 0");
    let offline = offline_retail_constructions();
    for r in &rows {
        let o = offline
            .iter()
            .find(|o| o.builder_sbps == r.builder_sbps && o.spec.ebp == r.spec.ebp)
            .unwrap_or_else(|| panic!("{} in the embedded table", r.spec.ebp));
        assert_eq!(
            (o.spec.ui_pos_raw, o.hitpoints, o.spec.build_secs),
            (r.spec.ui_pos_raw, r.hitpoints, r.spec.build_secs),
            "{}",
            r.spec.ebp
        );
    }
    let sandbags = rows
        .iter()
        .find(|r| r.spec.ebp == "wg_sandbag_fence__construction__mp")
        .unwrap();
    assert_eq!(
        (
            sandbags.hitpoints,
            sandbags.spec.build_secs,
            sandbags.spec.display_name.as_str()
        ),
        (240.0, 90.0, "Sandbags")
    );
    let mine = rows
        .iter()
        .find(|r| r.spec.ebp == "aef_mine_riflemen_mp")
        .unwrap();
    assert_eq!(
        (
            mine.spec.cost_mun,
            mine.spec.build_secs,
            mine.spec.display_name.as_str()
        ),
        (30.0, 40.0, "M5 Mine")
    );
    assert_eq!(
        rgd_str(
            &l,
            &sandbags.rgd_path,
            &["entity_blueprint_ext", "animator"]
        )
        .map(|s| s.to_ascii_lowercase()),
        Some(r"armies\west_german\structures\sandbag_fence\sandbag_fence".into())
    );
    assert!(l.vfs.read(crate::construction::field_defense_art::RIFLEMEN_SANDBAG_RGM).is_ok());
    // The carbine package is display-gated by the commander-only specialization.
    let kit = l.db.squad_kits.get("riflemen_squad_mp").expect("live kit");
    let carbine = kit
        .upgrade("riflemen_carbine_dispatch_upg")
        .expect("carbine");
    assert!(
        carbine
            .display_gates
            .iter()
            .any(|g| g == "player:riflemen_carbine_specialization")
    );
    assert_eq!(carbine.cost_mun, 10.0);
}

// ---------------------------------------------------------------------------------------
// BUG-122: hedgehogs
// ---------------------------------------------------------------------------------------

#[test]
fn bug122_usf_tank_traps_are_hedgehogs() {
    assert_eq!(
        defense_marker_ebp(Faction::UsForces, FieldDefenseKind::TankTrap),
        "aef_tank_trap__construction__mp"
    );
    assert_eq!(
        defense_marker_ebp(Faction::UsForces, FieldDefenseKind::BarbedWire),
        "aef_barbed_wire_fence__construction__mp"
    );
    assert_eq!(
        defense_marker_ebp(Faction::Wehrmacht, FieldDefenseKind::TankTrap),
        "tank_trap__construction__"
    );
    assert_eq!(
        crate::construction::field_defense_art::field_defense_art_rgm(Faction::UsForces, FieldDefenseKind::TankTrap),
        Some(crate::construction::field_defense_art::HEDGEHOG_TANK_TRAP_RGM)
    );
    assert_eq!(
        crate::construction::field_defense_art::field_defense_art_rgm(Faction::Wehrmacht, FieldDefenseKind::TankTrap),
        None
    );
    assert_eq!(
        construction_runtime("aef_tank_trap__construction__mp"),
        ConstructionRuntime::Field(FieldDefenseKind::TankTrap)
    );
}

#[test]
fn live_bug122_hedgehog_model_and_hit_points() {
    let Some((l, _)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let path =
        "attrib/ebps/races/aef/buildings/defensive_structures/aef_tank_trap__construction__mp.rgd";
    let anim = rgd_str(&l, path, &["entity_blueprint_ext", "animator"])
        .unwrap()
        .to_ascii_lowercase()
        .replace('\\', "/");
    assert_eq!(format!("data/art/{anim}.rgm"), crate::construction::field_defense_art::HEDGEHOG_TANK_TRAP_RGM);
    assert_eq!(
        rgd_f32(&l, path, &["health_ext", "hitpoints"]),
        Some(crate::construction::field_defense_art::HEDGEHOG_TANK_TRAP_HP)
    );
    assert!(
        l.vfs.read(crate::construction::field_defense_art::HEDGEHOG_TANK_TRAP_RGM).is_ok(),
        "hedgehog_03.rgm in the archive"
    );
}

// ---------------------------------------------------------------------------------------
// BUG-123: General Mud wrecks
// ---------------------------------------------------------------------------------------

#[test]
fn bug123_vehicle_prop_table_and_wreck_cover() {
    let pz = poz2_map::retail_vehicle_prop("map_object_panzeriv").expect("Panzer IV wreck");
    assert_eq!(
        pz.rgm,
        "data/art/environment/objects/vehicles/wrecked_vehicles/panzer_iv_wreck/panzer_iv_wreck.rgm"
    );
    assert_eq!(
        (pz.hp, pz.cover_level, pz.group),
        (450.0, 2, poz2_map::VehiclePropGroup::Wreck)
    );
    assert!(
        poz2_map::RETAIL_VEHICLE_PROPS
            .windows(2)
            .all(|p| p[0].stem < p[1].stem),
        "sorted for lookup"
    );
    assert_eq!(poz2_map::RETAIL_VEHICLE_PROPS.len(), 217);
    let class = poz2_map::classify_cover_prop("map_object_panzeriv", None).expect("cover");
    assert_eq!(class.level, 2);
    assert!(
        (class.half_len - 3.1).abs() < 1e-3 && (class.half_depth - 1.8).abs() < 1e-3,
        "retail simbox, not 1.5 x 1.0"
    );
}

#[test]
fn live_bug123_general_mud_lists_its_wrecks() {
    let Some((l, _)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let map = poz2_map::ScenarioMap::load_from_vfs(&l.vfs, "6p_general_mud").expect("General Mud");
    let props = map.map_vehicle_props();
    let count = |stem: &str| {
        props
            .iter()
            .filter(|p| p.ebp_name.eq_ignore_ascii_case(stem))
            .count()
    };
    assert_eq!(count("map_object_panzeriv"), 7);
    assert_eq!(
        count("map_object_m4sherman_76mm") + count("map_object_m4sherman_dozer"),
        2
    );
    assert!(count("soviet_truck") >= 7);
    for p in &props {
        assert!(l.vfs.read(p.rgm).is_ok(), "{} model {}", p.ebp_name, p.rgm);
        assert!(p.half_len > 0.5 && p.half_width > 0.2);
    }
    // The archive agrees with the table: HP and model of the Panzer IV wreck.
    let path = "attrib/ebps/environment/art_ambient/objects/vehicles/wrecked_vehicles/map_object_panzeriv.rgd";
    assert_eq!(rgd_f32(&l, path, &["health_ext", "hitpoints"]), Some(450.0));
    // The sim hands the same list to the renderer, minus destroyed props.
    let mut w = SimWorld::from_map_with_setup(
        map,
        l.db.clone(),
        &MatchSetup {
            seed: 57,
            players: vec![(0, Faction::UsForces), (1, Faction::Wehrmacht)],
        },
    );
    let n = w.map_vehicle_props().len();
    assert_eq!(n, props.len());
    let first = w.map_vehicle_props()[0].entity_id;
    w.destroyed_props.insert(first);
    assert_eq!(w.map_vehicle_props().len(), n - 1);
    // Wrecks are heavy cover on the sim's grid.
    let pz = w
        .map_vehicle_props()
        .into_iter()
        .find(|p| p.ebp_name == "map_object_panzeriv")
        .unwrap();
    assert_eq!(
        w.map
            .cover
            .cover_at_world(pz.x, pz.z, w.playable_width, w.playable_height),
        2
    );
}

// ---------------------------------------------------------------------------------------
// BUG-124 / BUG-131: USF base and weapon rack
// ---------------------------------------------------------------------------------------

#[test]
fn bug124_usf_posts_stand_inactive_from_the_start() {
    let mut w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
    let base = w.usf_base_structures(0);
    assert_eq!(base.len(), 4);
    assert!(base[0].kind == BuildingKind::Hq && base[0].active);
    for s in &base[1..] {
        assert!(!s.active, "{:?} inactive until its officer comes", s.kind);
        assert!(
            s.rgm
                .starts_with("data/art/armies/aef/structures/aef_base_building_")
        );
    }
    assert!(w.usf_base_structures(1).is_empty(), "Wehrmacht has none");
    w.players[0]
        .building_techs
        .insert(BuildingTech::UsfActivatePlatoon);
    w.raise_usf_post(0, BuildingTech::UsfActivatePlatoon);
    steps(&mut w, 0.25);
    let base = w.usf_base_structures(0);
    let lt = base
        .iter()
        .find(|s| s.kind == BuildingKind::Barracks)
        .unwrap();
    assert!(lt.active && lt.building_id.is_some());
    assert_eq!(lt.ebp, "armored_rifle_command_mp");
}

#[test]
fn bug131_weapon_rack_stands_after_research_and_serves_its_pad() {
    let mut w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
    let rack = w.usf_weapon_rack(0).expect("rack pad");
    assert!(!rack.built);
    assert!(!w.weapon_racks_in_reach(0, rack.x, rack.z));
    w.players[0]
        .faction_techs
        .insert(FactionTech::UsfWeaponRacks);
    steps(&mut w, 0.25);
    let rack = w.usf_weapon_rack(0).unwrap();
    assert!(rack.built, "Weapon Racks raises the rack");
    assert_eq!(rack.rgm, crate::base::usf_base::USF_WEAPON_RACK_RGM);
    assert!(w.weapon_racks_in_reach(0, rack.x, rack.z));
    assert!(w.near_usf_weapon_rack(0, rack.x + 5.0, rack.z));
}

// ---------------------------------------------------------------------------------------
// BUG-125 / BUG-130: ambulance and crews
// ---------------------------------------------------------------------------------------

#[test]
fn live_bug125_ambulance_heal_toggle_stops_and_move_cancels_it() {
    let Some((_l, mut w)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let amb = spawn_stem(&mut w, 0, "dodge_wc51_ambulance_squad_mp");
    put(&mut w, amb, 0.0, 0.0);
    w.squads.get_mut(&amb).unwrap().ambulance_heal_active = false;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: amb,
            x: 30.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 0.5);
    w.apply_commands(0, &[SimCommand::ToggleAmbulanceHeal { squad_id: amb }]);
    assert!(w.squads[&amb].ambulance_heal_active);
    assert!(
        w.squads[&amb].target_pos.is_none(),
        "switching the heal area on stops the ambulance"
    );
    steps(&mut w, 1.0);
    assert!(w.is_ambulance_healing(amb));
    assert!(
        w.active_medics.is_empty(),
        "no medics jog out of the ambulance"
    );
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: amb,
            x: 40.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 0.25);
    assert!(
        !w.squads[&amb].ambulance_heal_active,
        "a move switches the heal area off"
    );
    assert!(
        w.squads[&amb].target_pos.is_some() || !w.squads[&amb].waypoints.is_empty(),
        "and the ambulance drives"
    );
}

#[test]
fn live_bug130_dismounted_crews_are_vehicle_crews_and_medics() {
    let Some((l, mut w)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    for (stem, kind, men, sbps) in [
        (
            "m4a3_sherman_squad_mp",
            DismountedCrewKind::VehicleCrew,
            4,
            US_VEHICLE_CREW_SQUAD,
        ),
        (
            "dodge_wc51_ambulance_squad_mp",
            DismountedCrewKind::Medics,
            3,
            US_MEDIC_SQUAD,
        ),
    ] {
        let v = spawn_stem(&mut w, 0, stem);
        put(&mut w, v, 10.0, 10.0);
        let before: BTreeSet<SquadId> = w.squads.keys().copied().collect();
        w.apply_commands(0, &[SimCommand::DismountVehicleCrew { squad_id: v }]);
        let crew = *w
            .squads
            .keys()
            .find(|id| !before.contains(id))
            .expect("a crew");
        assert_eq!(w.dismounted_crew_kind(crew), Some(kind), "{stem}");
        assert_eq!(w.squads[&crew].models, men);
        assert_eq!(w.squads[&crew].retail_squad, sbps);
        assert!(w.squads[&crew].retail_squad != "riflemen_squad_mp");
        assert!(l.vfs.read(kind.model_rgm()).is_ok(), "{:?} model", kind);
    }
    let crew = w
        .squads
        .values()
        .find(|s| s.retail_squad == US_VEHICLE_CREW_SQUAD)
        .unwrap();
    assert!(
        crew.weapon.name.to_ascii_lowercase().contains("grease"),
        "M3 Grease Guns: {}",
        crew.weapon.name
    );
    assert!(w.can_squad_repair_vehicles(crew.id), "vehicle crews repair");
    // The archive's crew model is the one we name.
    let anim = rgd_str(
        &l,
        "attrib/ebps/races/aef/soldiers/vehicle_crew_troop/vehicle_crew_troop_mp.rgd",
        &["entity_blueprint_ext", "animator"],
    )
    .unwrap()
    .to_ascii_lowercase()
    .replace('\\', "/");
    assert_eq!(format!("data/art/{anim}.rgm"), crate::squads::dismounted_crews::VEHICLE_CREW_RGM);
}

// ---------------------------------------------------------------------------------------
// BUG-126: the Major
// ---------------------------------------------------------------------------------------

#[test]
fn bug126_major_after_either_post_with_its_mechanized_unlock() {
    for (post, mech) in [
        (
            BuildingTech::UsfActivatePlatoon,
            BuildingTech::UsfMechanizedPlatoon,
        ),
        (
            BuildingTech::UsfActivateCompany,
            BuildingTech::UsfMechanizedCompany,
        ),
    ] {
        let mut w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
        assert!(!w.can_research_building_tech(0, BuildingTech::UsfActivateBattalion));
        w.players[0].building_techs.insert(post);
        w.raise_usf_post(0, post);
        assert!(
            !w.can_research_building_tech(0, BuildingTech::UsfActivateBattalion),
            "{post:?} alone"
        );
        w.players[0].building_techs.insert(mech);
        assert!(
            w.can_research_building_tech(0, BuildingTech::UsfActivateBattalion),
            "{post:?} + {mech:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// BUG-127: paratroopers
// ---------------------------------------------------------------------------------------

fn drop_paras(w: &mut SimWorld, x: f32, z: f32) -> SquadId {
    let bp = w
        .stats
        .retail_unit_blueprint("paratrooper_squad_mp")
        .expect("paratroopers")
        .clone();
    w.deploy_paradrop(0, bp, x, z).expect("on their way");
    let before: Vec<SquadId> = w.squads.keys().copied().collect();
    // The transport flies in; they are a squad once they jump.
    loop {
        w.step();
        if let Some(id) = w.squads.keys().copied().find(|id| !before.contains(id)) {
            return id;
        }
        assert!(!w.troop_planes().is_empty(), "nobody jumped");
    }
}

#[test]
fn live_bug127_paratroopers_fall_from_the_sky() {
    let Some((_l, mut w)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let sid = drop_paras(&mut w, 0.0, 20.0);
    let men = w.squads[&sid].models as usize;
    assert!(men >= 5);
    assert_eq!(w.active_paratrooper_drops().len(), 1);
    for i in 0..men {
        let a = w.parachute_altitude_m(sid, i).expect("in the air");
        assert!((35.0..=45.0).contains(&a), "soldier {i} leaves at {a} m");
    }
    let start = w.parachute_altitude_m(sid, 0).unwrap();
    steps(&mut w, 2.0);
    let mid = w.parachute_altitude_m(sid, 0).unwrap();
    assert!(
        (start - mid - 2.0 * crate::commanders::paradrops::PARADROP_DROP_SPEED_MPS).abs() < 0.6,
        "6 m/s: {start} -> {mid}"
    );
    assert!(w.is_paradropping(sid));
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: sid,
            x: 30.0,
            z: 20.0,
            facing: None,
        }],
    );
    let hung = (w.squads[&sid].x, w.squads[&sid].z);
    steps(&mut w, 0.25);
    assert_eq!(
        (w.squads[&sid].x, w.squads[&sid].z),
        hung,
        "no walking under a parachute"
    );
    steps(&mut w, 6.5);
    assert!(w.parachute_altitude_m(sid, 0).is_none(), "down");
    assert!(w.active_paratrooper_drops().is_empty());
    assert_eq!(
        w.squads[&sid].models as usize, men,
        "open ground: everyone lands"
    );
}

/// BUG-617: whatever paratroopers were told under their parachutes was forgotten. They landed
/// and stood there, those called home "retreating" and deaf to any order for half a minute.
#[test]
fn live_bug617_an_order_given_in_the_air_is_walked_on_the_ground() {
    let Some((_l, mut w)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let sid = drop_paras(&mut w, 0.0, 20.0);
    steps(&mut w, 1.0);
    let hung = (w.squads[&sid].x, w.squads[&sid].z);
    let (x, z) = (30.0, 20.0);
    let there = SimCommand::Move {
        squad_id: sid,
        x,
        z,
        facing: None,
    };
    let then = SimCommand::Move {
        squad_id: sid,
        x,
        z: 50.0,
        facing: None,
    };
    let then = SimCommand::Queued(Box::new(then));
    let attack = SimCommand::AttackMove {
        squad_id: sid,
        x,
        z,
    };
    let end = |orders: &[SimCommand], secs: f32| {
        let mut w = w.clone();
        w.apply_commands(0, orders);
        steps(&mut w, 1.0);
        assert!(w.is_paradropping(sid));
        assert_eq!((w.squads[&sid].x, w.squads[&sid].z), hung, "hanging");
        steps(&mut w, secs);
        assert!(w.active_paratrooper_drops().is_empty(), "down");
        let sq = &w.squads[&sid];
        (dist_sq(sq.x, sq.z, x, z).sqrt(), sq.z, sq.retreating)
    };
    assert!(end(std::slice::from_ref(&attack), 20.0).0 < 6.0);
    assert!(end(std::slice::from_ref(&there), 20.0).0 < 6.0);
    // One after the other.
    let (off, _, _) = end(&[there.clone(), then.clone()], 13.0);
    assert!(off < 14.0, "{off:.1} m from the first spot");
    let (_, z, _) = end(&[there.clone(), then], 40.0);
    assert!((z - 50.0).abs() < 6.0, "at z {z:.1}");
    let stop = SimCommand::Stop { squad_id: sid };
    assert!(end(&[there, stop], 20.0).0 > 26.0, "called off");
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let far = dist_sq(0.0, 20.0, hx, hz).sqrt();
    let mut home = w.clone();
    home.apply_commands(0, &[SimCommand::Retreat { squad_id: sid }]);
    steps(&mut home, 13.0);
    let sq = &home.squads[&sid];
    let left = dist_sq(sq.x, sq.z, hx, hz).sqrt();
    assert!(
        left < far - 15.0,
        "{left:.0} m from home, {far:.0} m before"
    );
}

#[test]
fn live_bug127_beacon_tightens_the_drop_and_obstacles_kill() {
    let Some((_l, mut w)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    w.radio_beacons.push(RadioBeacon {
        id: 1,
        owner: 0,
        team: 0,
        x: 0.0,
        z: 30.0,
        yaw: 0.0,
        hp: RADIO_BEACON_HP,
        max_hp: RADIO_BEACON_HP,
        built_progress: 1.0,
        revealed: false,
        planted_by: 0,
        planted_tick: 0,
    });
    let sid = drop_paras(&mut w, 0.0, 30.0);
    let d = w.active_paratrooper_drops()[0].clone();
    assert!(d.near_beacon);
    for m in &d.models {
        assert!(
            dist_sq(m.land_x, m.land_z, 0.0, 30.0).sqrt() <= 8.0,
            "beside the beacon: ({}, {})",
            m.land_x,
            m.land_z
        );
    }
    let far = drop_paras(&mut w, 0.0, -40.0);
    let spread = w
        .active_paratrooper_drops()
        .iter()
        .find(|d| d.squad_id == far)
        .unwrap()
        .clone();
    assert!(!spread.near_beacon);
    let len = spread
        .models
        .iter()
        .flat_map(|a| {
            spread
                .models
                .iter()
                .map(move |b| dist_sq(a.land_x, a.land_z, b.land_x, b.land_z).sqrt())
        })
        .fold(0.0, f32::max);
    assert!(
        len > 15.0,
        "away from a beacon the stick spreads along 25 m ({len})"
    );
    let _ = sid;
    // A drop onto a house kills the men who land on it.
    w.nav.set_obstacle_disc(60.0, 60.0, 30.0, true);
    let doomed = drop_paras(&mut w, 60.0, 60.0);
    assert!(
        w.active_paratrooper_drops()
            .iter()
            .find(|d| d.squad_id == doomed)
            .unwrap()
            .models
            .iter()
            .all(|m| m.doomed)
    );
    steps(&mut w, 9.0);
    assert_eq!(
        w.squads.get(&doomed).map_or(0, |s| s.models),
        0,
        "everyone landed on the obstacle"
    );
}

#[test]
fn live_bug127_beacon_is_a_120_hp_structure() {
    let Some((l, _)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let path = l.vfs.iter().map(|e| e.vfs_path.clone()).find(|p| {
        p.starts_with("attrib/ebps/races/aef/") && p.ends_with("/airborne_beacon_mp.rgd")
    });
    let Some(path) = path else { return };
    assert_eq!(
        rgd_f32(&l, &path, &["health_ext", "hitpoints"]),
        Some(RADIO_BEACON_HP)
    );
    let anim = rgd_str(&l, &path, &["entity_blueprint_ext", "animator"])
        .unwrap()
        .to_ascii_lowercase();
    assert!(
        anim.ends_with(r"usf_pathfinder_beacon\usf_pathfinder_beacon"),
        "{anim}"
    );
}

#[test]
fn live_bug127_paradrop_numbers_match_the_archive() {
    let Some((l, _)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let ab = "attrib/abilities/aef/modal_ability/dispatch_ability/paratroopers_paradrop_mp.rgd";
    let pd = [
        "ability_bag",
        "action_list",
        "start_target_actions",
        "paradrop_action",
    ];
    let at = |k: &[&str]| {
        let mut keys: Vec<&str> = pd.to_vec();
        keys.extend_from_slice(k);
        rgd_f32(&l, ab, &keys)
    };
    assert_eq!(at(&["drop_height"]), Some(crate::commanders::paradrops::PARADROP_DROP_HEIGHT_M));
    assert_eq!(
        at(&["entity_height_scatter"]),
        Some(crate::commanders::paradrops::PARADROP_HEIGHT_SCATTER_M)
    );
    assert_eq!(
        at(&["group_landing_scatter_radius"]),
        Some(crate::commanders::paradrops::PARADROP_GROUP_SCATTER_M)
    );
    let near = at(&[
        "group_landing_scatter_addition",
        "additional_scatter_near_entity",
    ])
    .unwrap();
    assert!((near - crate::commanders::paradrops::PARADROP_BEACON_SCATTER_ADD_M).abs() < 1e-3);
    let speed = rgd_f32(
        &l,
        "attrib/ebps/races/aef/soldiers/paratrooper/paratrooper_mp.rgd",
        &["paradrop_ext", "drop_speed"],
    );
    assert_eq!(speed, Some(crate::commanders::paradrops::PARADROP_DROP_SPEED_MPS));
}

// ---------------------------------------------------------------------------------------
// BUG-128: AT guns and tanks
// ---------------------------------------------------------------------------------------

#[test]
fn live_bug128_tanks_steer_at_their_retail_rotation_rate() {
    let Some((_l, mut w)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let tank = spawn_stem(&mut w, 0, "m4a3_sherman_squad_mp");
    put(&mut w, tank, 0.0, -60.0);
    w.squads.get_mut(&tank).unwrap().facing_yaw = 0.0;
    let rate = w.squads[&tank].rotation_rate_rad;
    assert!(
        (rate.to_degrees() - 34.0).abs() < 0.1,
        "Sherman moving_ext rotation_rate 34"
    );
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: tank,
            x: 60.0,
            z: -60.0,
            facing: None,
        }],
    );
    let mut last = w.squads[&tank].facing_yaw;
    let mut max_step: f32 = 0.0;
    for _ in 0..16 {
        w.step();
        let y = w.squads[&tank].facing_yaw;
        max_step = max_step.max(wrap_angle(y - last).abs());
        last = y;
    }
    assert!(
        max_step <= rate * SIM_DT + 1e-4,
        "{} deg/tick > retail {}",
        max_step.to_degrees(),
        (rate * SIM_DT).to_degrees()
    );
    assert!(
        max_step >= rate * SIM_DT * 0.9,
        "it does turn at the full rate"
    );
    // Top speed and acceleration are the archive's.
    let s = &w.squads[&tank];
    assert_eq!((s.speed, s.acceleration, s.deceleration), (6.4, 2.2, 4.4));
}

#[test]
fn live_bug128_at_gun_lays_its_barrel_slowly_and_pivots_before_moving() {
    let Some((_l, mut w)) = live_pair(Faction::Wehrmacht, Faction::UsForces) else {
        return;
    };
    let gun = spawn_stem(&mut w, 0, "pak40_75mm_at_gun_squad_mp");
    put(&mut w, gun, 0.0, 0.0);
    let traverse = w.squads[&gun].weapon.traverse_deg_per_sec;
    let rate = if traverse > 0.0 {
        traverse
    } else {
        crate::combat::at_gun_handling::AT_GUN_DEFAULT_TRAVERSE_DEG
    };
    assert!(rate <= 30.0, "PaK 40 barrel traverse {rate} deg/s");
    {
        let sq = w.squads.get_mut(&gun).unwrap();
        sq.facing_yaw = 0.0;
        sq.turret_yaw = 0.0;
        let half = crewed_weapon_half_arc(sq);
        // A target 25 deg right: several ticks to lay on it, not one.
        let mut ticks = 0;
        while !crate::combat::at_gun_handling::traverse_at_gun(sq, 25f32.to_radians(), half) {
            ticks += 1;
            assert!(ticks < 100);
        }
        assert!(
            ticks as f32 >= (20.0 / rate) * SIM_TICK_HZ as f32 - 1.0,
            "{ticks} ticks at {rate} deg/s"
        );
    }
    // Ordered 90 deg to the side, the gun swings round before it rolls.
    put(&mut w, gun, 0.0, 0.0);
    w.squads.get_mut(&gun).unwrap().facing_yaw = 0.0;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: gun,
            x: 30.0,
            z: 0.0,
            facing: None,
        }],
    );
    // BUG-254 (M68): a set-up gun first lifts its trails where it stands.
    let lift = crate::combat::team_weapon_crews::team_weapon_teardown_secs(&w.squads[&gun]);
    steps(&mut w, lift);
    w.step();
    w.step();
    let s = &w.squads[&gun];
    assert!(
        dist_sq(s.x, s.z, 0.0, 0.0) < 0.05,
        "no sideways slide: at ({}, {})",
        s.x,
        s.z
    );
    assert!(s.facing_yaw > 0.05, "it pivots");
    steps(&mut w, 8.0);
    assert!(w.squads[&gun].x > 5.0, "then it moves");
}

// ---------------------------------------------------------------------------------------
// BUG-129: M8A1 HMC
// ---------------------------------------------------------------------------------------

#[test]
fn live_bug129_m8_lobs_shells_at_the_retail_rate() {
    let Some((l, mut w)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let m8 = spawn_stem(&mut w, 0, "m8a1_hmc_squad_mp");
    put(&mut w, m8, -15.0, 0.0);
    assert!(
        crate::vehicles::howitzer_motor_carriage::is_m8_howitzer_weapon(&w.squads[&m8].weapon),
        "{}",
        w.squads[&m8].weapon.name
    );
    let mut target = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, target, 15.0, 0.0);
    w.squads.get_mut(&target).unwrap().hold_fire = true;
    let mut shells = BTreeSet::new();
    let mut apex: f32 = 0.0;
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        for g in &w.grenades {
            if g.source_squad == Some(m8) && shells.insert(g.id) {
                let arc = w.shell_arc(g.id).expect("tagged arc");
                assert!(!arc.low_angle);
                assert_eq!(arc.projectile_stem, crate::vehicles::howitzer_motor_carriage::M8_SHELL_PROJECTILE);
                apex = apex.max(arc.apex_m);
            }
        }
        if w.squads.get(&target).is_none_or(|s| s.models == 0) {
            target = w
                .spawn_squad(1, SquadRole::LineInfantry)
                .expect("a fresh target");
            put(&mut w, target, 15.0, 0.0);
            w.squads.get_mut(&target).unwrap().hold_fire = true;
        }
    }
    // Retail cycle aim 0.125 + wind-up 0.6 + reload ~3.575 + wind-down 1.0 = ~5.3 s.
    assert!(
        (10..=13).contains(&shells.len()),
        "{} shells a minute",
        shells.len()
    );
    assert!(apex > 6.0, "a high arc: apex {apex} m");
    let reload = rgd_f32(
        &l,
        "attrib/weapon/aef/ballistic_weapon/tank_gun/m8a1_hmc_m3_75mm_direct_mp.rgd",
        &["weapon_bag", "reload", "duration", "max"],
    );
    if let Some(r) = reload {
        assert!((r - 3.65).abs() < 0.01, "live reload max {r}");
    }
}

// ---------------------------------------------------------------------------------------
// BUG-132: Sherman bulldozer
// ---------------------------------------------------------------------------------------

#[test]
fn bug132_stock_sherman_has_no_barrier_abilities() {
    let mut w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
    let sherman = spawn_stem(&mut w, 0, "m4a3_sherman_squad_mp");
    let kit = w
        .squad_kit(&w.squads[&sherman])
        .expect("Sherman kit")
        .clone();
    let dozer: Vec<RetailAbilitySpec> = kit
        .abilities
        .iter()
        .filter(|a| a.stem.starts_with("sherman_bulldozer"))
        .cloned()
        .collect();
    assert_eq!(
        dozer.len(),
        2,
        "the retail kit lists both barrier abilities"
    );
    for a in &dozer {
        assert_eq!(
            a.display_gates,
            vec![format!("squad:{}", crate::construction::field_defense_art::DOZER_MARKER)]
        );
        let sq = &w.squads[&sherman];
        assert!(
            !w.ability_displayed(sq, a),
            "{} hidden on a stock Sherman",
            a.stem
        );
        assert!(w.ability_lock(sq, a).is_some(), "{} cannot fire", a.stem);
    }
    let on_card = |w: &SimWorld, id| {
        w.audit_command_card_slots(id)
            .iter()
            .flatten()
            .any(|c| format!("{:?}", c.kind).contains("sherman_bulldozer"))
    };
    assert!(!on_card(&w, sherman), "not on the command card");
    // A dozer blade fitted brings them back.
    w.squads
        .get_mut(&sherman)
        .unwrap()
        .installed_upgrades
        .push(crate::construction::field_defense_art::DOZER_BLADE_UPGRADE.into());
    assert!(
        dozer
            .iter()
            .all(|a| w.ability_displayed(&w.squads[&sherman], a))
    );
    // The Bulldozer Sherman carries the blade from the factory.
    let mut w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
    let bd = spawn_stem(&mut w, 0, "m4a3_76mm_sherman_bulldozer_squad_mp");
    let sq = &w.squads[&bd];
    let kit = w.squad_kit(sq).expect("Bulldozer kit");
    let destroy = kit
        .ability("sherman_bulldozer_destroy_barrier_mp")
        .expect("destroy barrier");
    assert!(w.ability_displayed(sq, destroy));
    assert!(crate::construction::field_defense_art::spawn_marker_met(sq, crate::construction::field_defense_art::DOZER_MARKER, false) == Some(true));
}

// ---------------------------------------------------------------------------------------
// BUG-140: P-47 loiter
// ---------------------------------------------------------------------------------------

#[test]
fn live_bug140_p47_rockets_loiter_and_hunt_vehicles() {
    let Some((l, mut w)) = live_pair(Faction::UsForces, Faction::Wehrmacht) else {
        return;
    };
    let row = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .find(|r| r.rgd_path.ends_with("p47_rocket_attack.rgd"))
        .expect("P-47 row");
    let tank = spawn_stem(&mut w, 1, "panther_squad_mp");
    put(&mut w, tank, 10.0, 30.0);
    w.squads.get_mut(&tank).unwrap().hold_fire = true;
    let hp0 = w.squads[&tank].current_model_hp;
    w.execute_doctrine(0, row, 0.0, 30.0);
    let views = w.active_loiter_strikes();
    assert_eq!(views.len(), 1);
    assert_eq!(
        (views[0].radius, views[0].aircraft_kind),
        (50.0, crate::commanders::directional_air_strikes::AircraftKind::P47)
    );
    assert!(views[0].planes.is_empty(), "first plane arrives after 6 s");
    assert_eq!(crate::commanders::loiter_strikes::ability_loiter_radius(row.rgd_path), Some(50.0));
    steps(&mut w, 7.0);
    assert_eq!(w.active_loiter_strikes()[0].planes.len(), 1);
    let mut rockets = BTreeSet::new();
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        for g in &w.grenades {
            if w.is_loiter_rocket(g.id) {
                rockets.insert(g.id);
            }
        }
    }
    assert!(rockets.len() >= 12, "two planes' passes: {}", rockets.len());
    assert!(
        w.squads
            .get(&tank)
            .is_none_or(|t| t.current_model_hp < hp0 || t.models == 0),
        "the Panther is hit"
    );
    steps(&mut w, 20.0);
    assert!(
        w.active_loiter_strikes().is_empty(),
        "both planes gone after 25 s / 23 s"
    );
    // The archive's loiter numbers.
    let ab = "attrib/abilities/aef/modal_ability/commander_ability/p47_rocket_attack.rgd";
    assert_eq!(
        rgd_f32(&l, ab, &["ability_bag", "ui_reticule_radius_max"]),
        Some(crate::commanders::loiter_strikes::P47_ROCKET_LOITER.radius_m)
    );
    assert_eq!(
        rgd_f32(&l, ab, &["ability_bag", "cost", "munition"]),
        Some(225.0)
    );
    let w47 = "attrib/weapon/aef/explosive_weapons/heavy_artillery/p47_rockets.rgd";
    assert_eq!(
        rgd_f32(&l, w47, &["weapon_bag", "damage", "max"]),
        Some(crate::commanders::loiter_strikes::P47_ROCKET_LOITER.rocket_damage)
    );
    assert_eq!(
        rgd_f32(
            &l,
            w47,
            &["weapon_bag", "area_effect", "area_info", "radius"]
        ),
        Some(crate::commanders::loiter_strikes::P47_ROCKET_LOITER.rocket_radius_m)
    );
    assert!(l.vfs.read(crate::commanders::loiter_strikes::P47_ROCKET_RGM).is_ok());
}

#[test]
fn bug140_no_vehicle_no_rockets() {
    let mut w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
    let row = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .find(|r| r.rgd_path.ends_with("p47_rocket_attack.rgd"))
        .unwrap();
    w.execute_doctrine(0, row, 0.0, 30.0);
    assert_eq!(w.active_loiter_strikes().len(), 1);
    steps(&mut w, 30.0);
    assert!(!w.grenades.iter().any(|g| w.is_loiter_rocket(g.id)));
    assert!(w.m57.loiter_rockets.is_empty());
}

// ---------------------------------------------------------------------------------------
// BUG-133: level 20 AI
// ---------------------------------------------------------------------------------------

fn osq(id: SquadId, role: SquadRole, x: f32, z: f32, models: u32) -> ObservedSquad {
    ObservedSquad {
        id,
        role,
        x,
        z,
        hp_ratio: 1.0,
        models,
        max_models: models,
        suppression: 0.0,
        retreating: false,
        cover: CoverLevel::Open,
        idle: true,
        order: OrderKind::None,
        in_combat: false,
        can_snare: false,
        garrisoned: false,
        ambulance: false,
    }
}

#[test]
fn bug133_contact_on_route_and_a_hurt_vehicles_way_back() {
    use crate::ai_attack_move;
    let w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
    let mut obs = w.observe(0);
    obs.hq = (-100.0, 0.0);
    obs.own_squads.clear();
    obs.enemies.clear();
    obs.enemies.push(ObservedEnemy {
        squad_id: 90,
        owner: 1,
        role: SquadRole::LineInfantry,
        x: 20.0,
        z: 25.0,
        models: 5,
        ticks_since_seen: 0,
        garrisoned: false,
    });
    assert!(
        ai_attack_move::contact_on_route(&obs, 0.0, 0.0, 40.0, 0.0),
        "an enemy 25 m off the path"
    );
    assert!(!ai_attack_move::contact_on_route(&obs, 0.0, -80.0, 40.0, -80.0));
    assert!(
        !ai_attack_move::contact_on_route(&obs, 0.0, 0.0, 5.0, 0.0),
        "a hop into cover stays a move"
    );
    obs.enemies[0].ticks_since_seen = 400;
    assert!(
        !ai_attack_move::contact_on_route(&obs, 0.0, 0.0, 40.0, 0.0),
        "an old sighting is no contact"
    );
    // A tank under 45% backs off to its engineers.
    obs.own_squads
        .push(osq(3, SquadRole::Pioneer, -60.0, 0.0, 4));
    let tank = ObservedSquad {
        hp_ratio: 0.4,
        ..osq(4, SquadRole::LightTank, 0.0, 0.0, 1)
    };
    let (x, _) = ai_attack_move::wounded_tank_retreat_spot(&tank, &obs).expect("back off");
    assert!(
        x < -20.0 && x > -60.0,
        "toward the engineers at -60, not past them: {x}"
    );
    let healthy = ObservedSquad {
        hp_ratio: 0.6,
        ..tank
    };
    assert!(ai_attack_move::wounded_tank_retreat_spot(&healthy, &obs).is_none());
}

/// The first think of an AI at `level` with a foe seen beside the walk to the flag.
fn first_orders_with_contact(level: u8) -> (Vec<SimCommand>, SquadId) {
    let mut w = offline_pair(Faction::UsForces, Faction::Wehrmacht);
    let mut ai = crate::ai::TacticalAiController::new_with_level(0, level);
    let pt = w.points.first().map(|p| (p.x, p.z)).unwrap_or((0.0, 0.0));
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, pt.0 - 38.0, pt.1 + 12.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let mine = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, mine, pt.0 - 60.0, pt.1);
    w.update_team_intel();
    let obs = w.observe(0);
    assert!(
        obs.enemies
            .iter()
            .any(|e| e.squad_id == foe && e.ticks_since_seen == 0),
        "the foe is seen"
    );
    (ai.decide(&obs), foe)
}

#[test]
fn bug133_level_20_attack_moves_toward_a_contested_flag() {
    let (orders, _) = first_orders_with_contact(20);
    let i = orders
        .iter()
        .position(|c| matches!(c, SimCommand::AttackMove { .. }))
        .unwrap_or_else(|| panic!("level 20 attack-moves: {orders:?}"));
    let SimCommand::AttackMove { squad_id, .. } = orders[i] else {
        unreachable!()
    };
    assert!(
        matches!(orders.get(i + 1), Some(SimCommand::Queued(c)) if matches!(**c, SimCommand::Capture { squad_id: s, .. } if s == squad_id)),
        "and captures once there: {orders:?}"
    );
    // Level 5 walks straight to the flag.
    let (orders, _) = first_orders_with_contact(5);
    assert!(
        !orders
            .iter()
            .any(|c| matches!(c, SimCommand::AttackMove { .. })),
        "{orders:?}"
    );
    assert!(
        orders
            .iter()
            .any(|c| matches!(c, SimCommand::Capture { .. })),
        "{orders:?}"
    );
}
