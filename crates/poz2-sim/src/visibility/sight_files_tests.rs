//! Sight by the files: cones, what an extended sight finds, and what structures see and stop.

use crate::abilities::squad_kit_tests::{duel, kit_squad, steps};
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::construction::construction_markers::building_marker_ebp;
use poz2_map::portable_math::PortableMath;
use crate::visibility::sight_files::{live_structures, offline_structures};
use crate::*;

const MEN: (SquadRole, &str) = (SquadRole::LineInfantry, "riflemen_squad_mp");
const TANK: (SquadRole, &str) = (SquadRole::LightTank, "m4a3_sherman_squad_mp");

/// An empty field: no squads, points or buildings, both headquarters far off.
fn field(army: Faction) -> SimWorld {
    let mut w = duel(army, Faction::UsForces);
    w.squads.clear();
    w.points.clear();
    w.buildings.clear();
    for p in &mut w.players {
        (p.hq_x, p.hq_z) = (4000.0, 4000.0);
    }
    w
}

fn unit(w: &mut SimWorld, pid: PlayerId, (role, sbps): (SquadRole, &str), x: f32, z: f32) -> SquadId {
    let id = kit_squad(w, pid, role, sbps, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.vet_level, sq.hold_fire, sq.facing_yaw) = (3, true, 0.0);
    id
}

fn press(w: &mut SimWorld, id: SquadId, stem: &str) {
    let (x, z) = (w.squads[&id].x, w.squads[&id].z);
    assert!(w.activate_squad_ability(0, id, stem, (x, z), None, None), "{stem}");
}

/// Whether `id` is a dot on the minimap of player 0, and whether his team sees it.
fn dot_and_view(w: &SimWorld, id: SquadId) -> (bool, bool) {
    let (x, z) = (w.squads[&id].x, w.squads[&id].z);
    (w.minimap_contacts(0).iter().any(|c| (c.x, c.z) == (x, z)), w.is_squad_visible_to_team(id, 0))
}

/// `extended_sight_reveals_ingame` is false: a detection ability puts its finds on the minimap
/// and lifts no fog, and finds only what its squad's file names.
#[test]
fn detection_abilities_find_by_the_squads_own_file() {
    for (army, who, stem, reach, vehicles) in [
        (Faction::Soviet, (SquadRole::LineInfantry, "conscript_squad_mp"), "conscript_tank_detection_mp", 90.0, true),
        (Faction::Soviet, (SquadRole::TankDestroyer, "su-85_mp"), "su76_su85_zis3_53k_isu152_infantry_tracking_mp", 70.0, false),
        (Faction::British, (SquadRole::LightTank, "cromwell_mk4_75mm_squad_mp"), "cromwell_hunt_vehicle_boost_mp", 60.0, true),
    ] {
        let mut w = field(army);
        let eye = unit(&mut w, 0, who, 0.0, 0.0);
        // The PTRS package Conscripts need for it.
        let has = &mut w.m23.squads.entry(eye).or_default().installed_kit_upgrades;
        has.insert("conscript_ptrs_package".into());
        let men = unit(&mut w, 1, MEN, reach - 2.0, 0.0);
        let tank = unit(&mut w, 1, TANK, 0.0, reach - 2.0);
        let far = unit(&mut w, 1, if vehicles { TANK } else { MEN }, 0.0, -reach - 2.0);
        steps(&mut w, 0.5);
        assert!(w.minimap_contacts(0).is_empty(), "{stem} is off");
        press(&mut w, eye, stem);
        steps(&mut w, 0.5);
        assert_eq!(dot_and_view(&w, tank), (vehicles, false), "{stem}: tank");
        assert_eq!(dot_and_view(&w, men), (!vehicles, false), "{stem}: men");
        assert_eq!(dot_and_view(&w, far), (false, false), "{stem}: too far");
        let secs = w.m23.squads[&eye].active_buffs[stem].remaining_secs.expect(stem);
        steps(&mut w, secs + 0.5);
        assert!(w.minimap_contacts(0).is_empty(), "{stem} has run out");
    }
}

/// An Interrogation lets the headquarters find everybody for ten seconds, on the minimap only.
#[test]
fn an_interrogation_dots_the_whole_map_and_lifts_no_fog() {
    let mut w = field(Faction::Wehrmacht);
    (w.players[0].hq_x, w.players[0].hq_z) = (0.0, -60.0);
    let foes = [unit(&mut w, 1, MEN, 80.0, 90.0), unit(&mut w, 1, TANK, -80.0, 90.0)];
    w.m72.interrogations.insert(0, 10.0);
    let before = w.state_hash();
    steps(&mut w, 9.0);
    assert_ne!(before, w.state_hash());
    for id in foes {
        assert_eq!(dot_and_view(&w, id), (true, false));
    }
    assert!(w.minimap_contacts(1).is_empty());
    steps(&mut w, 1.5);
    assert!(w.minimap_contacts(0).is_empty());
}

/// The Pathfinders' beacon sees nothing (`outer_radius` 0) and finds everybody within 35 m.
#[test]
fn a_radio_beacon_finds_but_does_not_see() {
    let mut w = field(Faction::UsForces);
    let path = unit(&mut w, 0, (SquadRole::LineInfantry, "pathfinders_squad_mp"), 0.0, 0.0);
    w.apply_commands(0, &[SimCommand::PlaceRadioBeacon { squad_id: path, x: 0.0, z: 1.0 }]);
    steps(&mut w, 8.0);
    assert!(w.radio_beacons[0].is_built());
    w.squads.remove(&path);
    w.fow_lingers.clear();
    let near = unit(&mut w, 1, MEN, 20.0, 0.0);
    let far = unit(&mut w, 1, MEN, 0.0, 40.0);
    assert_eq!(dot_and_view(&w, near), (true, false));
    assert_eq!(dot_and_view(&w, far), (false, false));
    assert!(!w.is_point_visible_to_team(0, 5.0, 0.0));
}

/// The Jagdpanzer IV looks ahead through 140 degrees and sees 4.5 m all round.
#[test]
fn a_jagdpanzer_iv_does_not_see_behind_itself() {
    let mut w = field(Faction::Okw);
    let jp = unit(&mut w, 0, (SquadRole::TankDestroyer, "jagdpanzer_tank_destroyer_squad_mp"), 0.0, 0.0);
    w.squads.get_mut(&jp).unwrap().vision_radius = 45.0;
    let ring = |deg: f32, r: f32| {
        let a = deg.to_radians();
        (r * a.psin(), r * a.pcos())
    };
    for (deg, r, seen) in [
        (0.0, 44.0, true),
        (65.0, 44.0, true),
        (-65.0, 44.0, true),
        (0.0, 46.0, false),
        (75.0, 20.0, false),
        (180.0, 20.0, false),
        (180.0, 4.0, true),
    ] {
        let (x, z) = ring(deg, r);
        assert_eq!(w.is_point_visible_to_team(0, x, z), seen, "{deg} degrees, {r} m");
    }
    // In play: the tank behind it stays unseen until the hull has turned round.
    let behind = unit(&mut w, 1, TANK, 0.0, -25.0);
    assert!(!w.is_squad_visible_to_team(behind, 0));
    w.squads.get_mut(&jp).unwrap().facing_yaw = std::f32::consts::PI;
    assert!(w.is_squad_visible_to_team(behind, 0));
}

/// Camouflage is found from ten metres, but not by a tank that looks the other way.
#[test]
fn a_hidden_squad_behind_a_jagdpanzer_iv_stays_unseen() {
    let mut w = field(Faction::Okw);
    let jp = unit(&mut w, 0, (SquadRole::TankDestroyer, "jagdpanzer_tank_destroyer_squad_mp"), 0.0, 0.0);
    let men = unit(&mut w, 1, MEN, 0.0, -8.0);
    for (z, stealthed, seen) in [(-8.0, false, false), (-8.0, true, false), (-4.0, true, true), (8.0, true, true), (14.0, true, false)] {
        let sq = w.squads.get_mut(&men).unwrap();
        (sq.z, sq.stealthed) = (z, stealthed);
        assert_eq!(w.is_squad_visible_to_team(men, 0), seen, "{z} m, hidden {stealthed}");
    }
    // Somebody beside it who sees that ground is enough for it.
    w.squads.get_mut(&men).unwrap().z = -8.0;
    unit(&mut w, 0, (SquadRole::LineInfantry, "volksgrenadier_squad_mp"), 20.0, -8.0);
    assert!(w.is_squad_visible_to_team(men, 0));
    w.squads.remove(&jp);
    assert!(!w.is_squad_visible_to_team(men, 0), "nobody is near enough");
}

/// Armored Vehicle Detection names Conscripts, Penals, Guards, Shock Troops and Engineers:
/// nobody else of the army looks for vehicles by it.
#[test]
fn armored_vehicle_detection_wakes_only_who_its_file_names() {
    for (who, wakes) in [
        ((SquadRole::LineInfantry, "conscript_squad_mp"), true),
        ((SquadRole::Pioneer, "combat_engineer_squad_mp"), true),
        ((SquadRole::MachineGun, "m1910_maxim_heavy_machine_gun_squad_mp"), false),
        ((SquadRole::EliteInfantry, "partisans_squad_mp"), false),
    ] {
        let mut w = field(Faction::Soviet);
        unit(&mut w, 0, who, 0.0, 0.0);
        let tank = unit(&mut w, 1, TANK, 60.0, 0.0);
        w.m72_start_card(0, "tank_detection", 30.0);
        steps(&mut w, 0.5);
        assert_eq!(dot_and_view(&w, tank).0, wakes, "{}", who.1);
        // The AI of any army has them, and knows a vehicle's.
        assert_eq!(w.okw_view(0).dots.iter().map(|d| d.vehicle).collect::<Vec<_>>(), vec![true; usize::from(wakes)]);
    }
}

/// A fallen command post of the US or the British still looks out 35 m; a Soviet headquarters
/// falls blind after a second and a half.
#[test]
fn ruins_see_by_their_own_files() {
    for (army, kind, sees) in [
        (Faction::UsForces, BuildingKind::Barracks, true),
        (Faction::British, BuildingKind::Barracks, true),
        (Faction::Soviet, BuildingKind::Hq, false),
    ] {
        let mut w = field(army);
        building(&mut w, 0, kind, 0.0, 0.0);
        building(&mut w, 0, BuildingKind::TankDepot, 4000.0, 4000.0);
        if kind == BuildingKind::Hq {
            (w.players[0].hq_x, w.players[0].hq_z) = (0.0, 0.0);
        }
        let foe = unit(&mut w, 1, MEN, 32.0, 0.0);
        steps(&mut w, 0.25);
        assert!(w.is_squad_visible_to_team(foe, 0), "{army:?}: standing");
        w.apply_building_damage(&[(w.buildings[0].id, 50_000.0)]);
        steps(&mut w, 1.0);
        assert!(w.buildings[0].hp <= 0.0, "{army:?}: a ruin");
        assert!(w.is_squad_visible_to_team(foe, 0), "{army:?}: just fallen");
        steps(&mut w, 2.0);
        assert_eq!(w.is_squad_visible_to_team(foe, 0), sees, "{army:?}: the ruin");
    }
}

/// The guns of a base: the OKW's flak stops no shot and the US nest sees farther, where the
/// bunkers of the others do both.
#[test]
fn base_guns_go_by_their_own_files() {
    for (army, stops, sight) in
        [(Faction::Okw, false, 35.0), (Faction::UsForces, false, 45.0), (Faction::Wehrmacht, true, 35.0)]
    {
        let mut w = field(army);
        building(&mut w, 0, BuildingKind::BaseBunker, 0.0, 0.0);
        let card = w.standing_building_card(&w.buildings[0]).expect("a card");
        assert_eq!((card.shot_box.is_some(), card.sight_m), (stops, sight), "{army:?}");
    }
}

/// Take Aim! gives the 57 mm more reach and takes its flanks: 360 degrees x0.175.
#[test]
fn take_aim_limits_sight_to_the_firing_cone() {
    let mut w = field(Faction::UsForces);
    let gun = unit(&mut w, 0, (SquadRole::AtGun, "m1_57mm_at_gun_squad_mp"), 0.0, 0.0);
    w.squads.get_mut(&gun).unwrap().setup_progress = 1.0;
    let sight = w.effective_sight_radius(&w.squads[&gun]);
    let flank = unit(&mut w, 1, MEN, 30.0, 0.0);
    let ahead = unit(&mut w, 1, MEN, 0.0, sight * 1.75 - 3.0);
    let sees = |w: &SimWorld| [flank, ahead].map(|id| w.is_squad_visible_to_team(id, 0));
    assert_eq!(sees(&w), [true, false]);
    press(&mut w, gun, "m1_atgun_take_aim_ability");
    steps(&mut w, 0.25);
    w.fow_lingers.clear();
    assert_eq!(sees(&w), [false, true]);
    let cone = w.sight_cone(&w.squads[&gun]).unwrap();
    assert!((cone.half.to_degrees() - 31.5).abs() < 0.01 && cone.inner == 5.0, "{cone:?}");
}

/// A US Forces fighting position sees 10 m, and 35 m once it has its machine gun.
#[test]
fn a_fighting_position_sees_by_its_own_file() {
    let mut w = field(Faction::UsForces);
    let id = finished(&mut w, 0, FieldDefenseKind::Bunker, 0.0, 0.0);
    let lit = |w: &SimWorld| [8.0, 20.0, 34.0, 36.0, 50.0].map(|x| w.is_point_visible_to_team(0, x, 0.0));
    assert_eq!(lit(&w), [true, false, false, false, false]);
    let d = w.field_defenses.iter_mut().find(|d| d.id == id).unwrap();
    d.bunker_upgrade = crate::protocol::BunkerUpgrade::Mg;
    assert_eq!(lit(&w), [true, true, true, false, false]);
}

fn finished(w: &mut SimWorld, pid: PlayerId, kind: FieldDefenseKind, x: f32, z: f32) -> u32 {
    crate::combat::at_guns_and_beacons_tests::finished_defense(w, pid, kind, x, z, 0.0)
}

fn building(w: &mut SimWorld, pid: PlayerId, kind: BuildingKind, x: f32, z: f32) -> BuildingId {
    let id = 900 + w.buildings.len() as u32;
    w.buildings.push(PlacedBuilding {
        id,
        owner: pid,
        team: w.players[pid as usize].team,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: 1000.0,
        max_hp: 1000.0,
        fire_cooldown: 0.0,
        build_progress: 1.0,
        build_time_secs: 0.0,
        rally_point: None,
        production_queue: Vec::new(),
    });
    id
}

/// The ruin of a Soviet or Ostheer headquarters sees nothing; the others still see 35 m.
#[test]
fn a_ruined_headquarters_sees_by_its_wreck() {
    for army in Faction::all() {
        let mut w = field(army);
        (w.players[0].hq_x, w.players[0].hq_z) = (0.0, 0.0);
        building(&mut w, 0, BuildingKind::Hq, 0.0, 0.0);
        let foe = unit(&mut w, 1, MEN, 20.0, 0.0);
        assert!(w.is_squad_visible_to_team(foe, 0), "{army:?}");
        w.buildings[0].hp = 0.0;
        let blind = matches!(army, Faction::Soviet | Faction::Wehrmacht);
        assert_eq!(w.is_squad_visible_to_team(foe, 0), !blind, "{army:?}");
        let circles = w.team_sight_circles(0);
        assert_eq!(circles.iter().all(|c| dist_sq(c.x, c.z, 20.0, 0.0) > c.radius * c.radius), blind, "{army:?}");
    }
}

/// Bunkers and base buildings stop shots and hide nobody.
#[test]
fn structures_stop_shots_but_not_sight() {
    let hurt = |stands: &dyn Fn(&mut SimWorld)| {
        let mut w = field(Faction::Wehrmacht);
        stands(&mut w);
        let gun = unit(&mut w, 0, (SquadRole::LineInfantry, "grenadier_squad_mp"), 0.0, -12.0);
        let men = unit(&mut w, 1, MEN, 0.0, 12.0);
        w.squads.get_mut(&gun).unwrap().hold_fire = false;
        for id in [gun, men] {
            w.squads.get_mut(&id).unwrap().vet_level = 0;
        }
        let full = w.squads[&men].total_hp();
        for _ in 0..(8 * SIM_TICK_HZ) {
            // Nobody walks round it.
            w.step();
            gameplay_tests::place(&mut w, gun, 0.0, -12.0);
            if w.squads.contains_key(&men) {
                gameplay_tests::place(&mut w, men, 0.0, 12.0);
            }
        }
        let seen = w.squads.contains_key(&men) && w.is_squad_visible_to_team(men, 0);
        (full - w.squads.get(&men).map_or(0.0, |s| s.total_hp()), seen)
    };
    let (open, _) = hurt(&|_| {});
    assert!(open > 0.0, "they fire");
    type Stands = Box<dyn Fn(&mut SimWorld)>;
    let walls: [(&str, Stands); 3] = [
        ("bunker", Box::new(|w| _ = finished(w, 0, FieldDefenseKind::Bunker, 0.0, 0.0))),
        ("barracks", Box::new(|w| _ = building(w, 0, BuildingKind::Barracks, 0.0, 0.0))),
        ("ruined headquarters", Box::new(|w| {
            building(w, 0, BuildingKind::Hq, 0.0, 0.0);
            w.buildings[0].hp = 0.0;
        })),
    ];
    for (name, stands) in walls {
        assert_eq!(hurt(&*stands), (0.0, true), "a {name}");
    }
    let (past, _) = hurt(&|w| _ = finished(w, 0, FieldDefenseKind::FuelCache, 0.0, 0.0));
    assert!(past > 0.0, "a cache stops nothing");
}

/// A structure gone down lets shots pass at once, and its own gun and garrison never mind it.
#[test]
fn a_fallen_bunker_stops_nothing() {
    let mut w = field(Faction::Wehrmacht);
    let id = finished(&mut w, 0, FieldDefenseKind::Bunker, 0.0, 0.0);
    for cached in [false, true] {
        if cached {
            w.refresh_shot_block_cache();
        }
        assert!(w.shot_blocker_between(0.0, -10.0, 0.0, 10.0), "through it");
        assert!(!w.shot_blocker_between(0.0, 0.0, 0.0, 10.0), "out of it");
        assert!(!w.shot_blocker_between(5.0, -10.0, 5.0, 10.0), "past it");
    }
    w.field_defenses.iter_mut().find(|d| d.id == id).unwrap().destroyed = true;
    assert!(!w.shot_blocker_between(0.0, -10.0, 0.0, 10.0));
}

/// `reveal_area_on_death_time`: 6 s for soldiers, 1.5 s for partisans, 10 s for a Goliath.
#[test]
fn the_fallen_show_their_killers_as_long_as_their_file_says() {
    for (army, who, secs) in [
        (Faction::Soviet, (SquadRole::LineInfantry, "conscript_squad_mp"), 6.0),
        (Faction::Soviet, (SquadRole::LineInfantry, "partisans_rifle_mp"), 1.5),
        (Faction::Okw, (SquadRole::ScoutVehicle, "goliath_mp"), 10.0),
    ] {
        let mut w = field(army);
        let fallen = unit(&mut w, 0, who, 0.0, 0.0);
        w.squads.get_mut(&fallen).unwrap().vision_radius = 35.0;
        let foe = unit(&mut w, 1, MEN, 20.0, 0.0);
        w.squads.get_mut(&fallen).unwrap().models = 0;
        w.cleanup_dead_squads(vec![fallen]);
        steps(&mut w, secs - 0.5);
        assert!(w.is_squad_visible_to_team(foe, 0), "{} before {secs} s", who.1);
        steps(&mut w, 1.0);
        assert!(!w.is_squad_visible_to_team(foe, 0), "{} after {secs} s", who.1);
    }
}

/// A fallen barracks still shows what was round it for 1.5 s, a wrecked bunker for 6 s.
#[test]
fn fallen_structures_show_what_they_saw_as_long_as_their_file_says() {
    for (bunker, secs) in [(false, 1.5), (true, 6.0)] {
        let mut w = field(Faction::Wehrmacht);
        let foe = unit(&mut w, 1, MEN, 32.0, 0.0);
        if bunker {
            let id = finished(&mut w, 0, FieldDefenseKind::Bunker, 0.0, 0.0);
            steps(&mut w, 0.25);
            assert!(w.is_squad_visible_to_team(foe, 0), "the bunker sees");
            let d = w.field_defenses.iter_mut().find(|d| d.id == id).unwrap();
            (d.destroyed, d.hp) = (true, 0.0);
        } else {
            building(&mut w, 0, BuildingKind::Barracks, 0.0, 0.0);
            // The match goes on.
            building(&mut w, 0, BuildingKind::Hq, 4000.0, 4000.0);
            steps(&mut w, 0.25);
            assert!(w.is_squad_visible_to_team(foe, 0), "the barracks sees");
            w.apply_building_damage(&[(w.buildings[0].id, 5000.0)]);
        }
        steps(&mut w, secs - 0.5);
        assert!(w.is_squad_visible_to_team(foe, 0), "bunker {bunker}: before {secs} s");
        steps(&mut w, 1.0);
        assert!(!w.is_squad_visible_to_team(foe, 0), "bunker {bunker}: after {secs} s");
    }
}

/// The embedded table is the installed game's, every structure of the sim has its card, and
/// the base buildings and bunkers stop shots.
#[test]
fn live_structure_cards_match_the_archive() {
    let Some(l) = live() else { return };
    let cards = live_structures(&l.vfs);
    assert_eq!(cards, offline_structures());
    for army in Faction::all() {
        for kind in [BuildingKind::Hq, BuildingKind::Barracks, BuildingKind::SupportDepot, BuildingKind::MotorPool, BuildingKind::TankDepot] {
            let Some(ebp) = building_marker_ebp(army, kind) else { continue };
            assert!(cards[ebp].shot_box.is_some() && cards[ebp].sight_m == 35.0, "{ebp}");
        }
    }
    // 77 files carry the flag, 24 of them campaign, construction or stand-in files.
    assert!(cards.values().filter(|c| c.shot_box.is_some()).count() >= 50);
    // `tuning.rgd` still says that an extended sight lifts no fog.
    let tuning = l.rgd("attrib/tuning/tuning.rgd");
    let reveals = tuning.root.get_path(&["fog_of_war", "extended_sight_reveals_ingame"]);
    assert_eq!(reveals.and_then(poz2_rgd::RgdValue::as_bool), Some(false));
}

/// Every ability and upgrade in the files that switches its own squad's extended sight on is
/// known to the kit that has it, and the infrared half-track needs its sweep for it.
#[test]
fn live_extended_sight_is_switched_on_by_the_files() {
    let Some(l) = live() else { return };
    let (mut orders, mut from_rank) = (Vec::new(), Vec::new());
    for kit in l.db.squad_kits.values() {
        let stems = kit.abilities.iter().filter(|a| a.extends_sight).map(|a| a.stem.as_str());
        orders.extend(stems.chain(kit.upgrades.iter().filter(|u| u.extends_sight).map(|u| u.stem.as_str())));
        from_rank.extend(kit.sight.extended_from_vet.map(|rank| (kit.sbps.as_str(), rank)));
    }
    orders.sort_unstable();
    orders.dedup();
    for stem in ["detection_ir_half_track_mp", "kubelwagen_detection_mp", "scout_car_221_radio_mp", "tommy_tank_detection_mp"] {
        assert!(orders.contains(&stem), "{stem} in {orders:?}");
    }
    assert!(!orders.iter().any(|s| s.ends_with("interrogation")), "that one is the headquarters'");
    assert_eq!(from_rank, [("armored_car_sdkfz_234_squad_mp", 5)]);
}

#[test]
#[ignore = "rewrites src/retail_structure_cards.json from the installed game"]
fn regenerate_structure_cards() {
    let Some(l) = live() else { return };
    let rows: Vec<String> = live_structures(&l.vfs)
        .iter()
        .map(|(ebp, card)| format!("\"{ebp}\":{}", serde_json::to_string(card).unwrap()))
        .collect();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/retail_structure_cards.json");
    std::fs::write(path, format!("{{\n{}\n}}\n", rows.join(",\n"))).unwrap();
}
