//! Anti-aircraft guns against every kind of plane, and what a plane shot down takes with it.
use crate::commanders::aircraft_in_flight::{AircraftInFlight, FlightMission};
use crate::commanders::anti_aircraft::*;
use crate::commanders::directional_air_strikes::directional_air_strike;
use crate::commanders::loiter_strikes::P47_ROCKET_LOITER;
use crate::construction::emplacements_and_repair_tests::emplacement;
use crate::*;

/// Player 0 is British, player 1 the US Forces whose planes come.
fn field(seed: u64) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed,
            players: vec![(0, Faction::British), (1, Faction::UsForces)],
        },
    );
    for p in &mut w.players {
        p.popcap_max = 500;
    }
    w
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

const MISSIONS: [&str; 6] = ["recon", "smoke", "loiter", "strike", "gun", "troops"];

/// Player 1 sends a plane over the middle of the map.
fn send(w: &mut SimWorld, what: &str) {
    match what {
        "recon" => {
            w.launch_recon_flight(1, (0.0, 0.0), 50.0, 0.0, "Recon".into());
        }
        "smoke" => {
            w.launch_smoke_run(1, (-14.0, 0.0), (14.0, 0.0), "Smoke Bombs".into());
        }
        "loiter" => w.m57_start_loiter(1, 1, &P47_ROCKET_LOITER, "P-47 Rockets", 0.0, 0.0),
        "strike" => {
            let spec = *directional_air_strike("usf_strafing_run").unwrap();
            w.launch_directional_strike(1, &spec, "Strafing Run", (0.0, 0.0), 0.0);
        }
        "gun" => {
            w.spawn_paradrop_weapon(1, SquadRole::MachineGun, "M2HB", None, 0.0, 0.0);
        }
        "troops" => {
            let bp = w.stats.get_for_faction(Faction::UsForces, SquadRole::LineInfantry).clone();
            w.launch_troop_plane(1, bp, 0.0, 0.0).unwrap();
        }
        _ => unreachable!(),
    }
}

fn first(w: &SimWorld) -> AircraftInFlight {
    w.aircraft_in_flight().into_iter().next().expect("a plane")
}

/// Fly on until there is a plane.
fn until_there(w: &mut SimWorld) -> AircraftInFlight {
    for _ in 0..(20 * SIM_TICK_HZ) {
        if !w.aircraft_in_flight().is_empty() {
            break;
        }
        w.step();
    }
    first(w)
}

#[test]
fn guns_fire_at_planes_of_every_mission_and_bring_them_down() {
    for what in MISSIONS {
        let (mut shots, mut hurt, mut down) = (0, false, 0);
        for seed in 1..=12 {
            let mut w = field(seed);
            for (x, z) in [(-20.0, 5.0), (0.0, 25.0), (20.0, 5.0), (0.0, -25.0)] {
                emplacement(&mut w, FieldDefenseKind::Bofors, x, z);
            }
            send(&mut w, what);
            for _ in 0..(40 * SIM_TICK_HZ) {
                let before = w.aircraft_in_flight();
                w.step();
                for s in w.anti_aircraft_shots() {
                    assert_eq!((s.team, s.squad_id), (0, None));
                    let reach = BOFORS_AA.range_m + 0.01;
                    assert!(dist_sq(s.from.0, s.from.1, s.to.0, s.to.1) <= reach * reach);
                    shots += 1;
                }
                hurt |= before.iter().any(|a| w.aircraft_hp(a.id) < AIRCRAFT_HP);
            }
            assert!(w.aircraft_in_flight().is_empty(), "{what}: still in the air");
            down += w.plane_crashes.len();
        }
        assert!(shots > 0 && hurt, "{what}: {shots} shots");
        assert!(down >= 3, "{what}: {down} of 12 calls lost a plane");
    }
}

#[test]
fn a_guns_own_planes_are_safe_and_a_braced_or_silent_bofors_fires_at_none() {
    for (what, foe) in [("own", false), ("braced", true), ("silent", true)] {
        let mut w = field(3);
        let id = emplacement(&mut w, FieldDefenseKind::Bofors, 0.0, 5.0);
        match what {
            "own" => {
                let bp = w.stats.get_for_faction(Faction::British, SquadRole::LineInfantry).clone();
                w.launch_troop_plane(0, bp, 0.0, 0.0).unwrap();
            }
            "braced" => {
                w.brace_emplacement(0, id);
            }
            _ => {
                w.m66.hold_fire.insert(id);
            }
        }
        if foe {
            send(&mut w, "troops");
        }
        for _ in 0..(8 * SIM_TICK_HZ) {
            w.step();
            assert!(w.anti_aircraft_shots().is_empty(), "{what}");
        }
    }
}

/// A gun brings a plane that stays in its reach down as fast as retail's does: a round every
/// `rounds a second`, each with its chance to destroy the aircraft.
#[test]
fn the_time_to_shoot_a_plane_down_is_retails() {
    let (mut secs, planes) = (0.0, 60);
    let mut w = field(11);
    emplacement(&mut w, FieldDefenseKind::Bofors, 0.0, 0.0);
    for _ in 0..planes {
        w.m57.loiters.clear();
        w.m57_start_loiter(1, 1, &P47_ROCKET_LOITER, "P-47 Rockets", 0.0, 0.0);
        w.m57.loiters[0].planes[0].arrive_secs = 0.0;
        w.m57.loiters[0].planes[0].leave_secs = 1000.0;
        w.m57.loiters[0].planes[1].arrive_secs = 1000.0;
        let id = first(&w).id;
        while w.plane_crash_of(id).is_none() {
            w.step();
            secs += SIM_DT;
        }
    }
    let mean = secs / planes as f32;
    let retail = 1.0 / BOFORS_AA.kills_per_sec;
    assert!((retail * 0.7..retail * 1.3).contains(&mean), "{mean} s, retail {retail} s");
}

#[test]
fn a_smoke_or_recon_plane_shot_down_drops_and_sees_no_more() {
    let mut w = field(1);
    send(&mut w, "smoke");
    let id = until_there(&mut w).id;
    let site = w.shoot_down_aircraft(id).expect("down");
    assert_eq!(w.plane_crash_of(id), Some(&site));
    steps(&mut w, 6.0);
    assert!(w.smoke_clouds.is_empty());
    send(&mut w, "recon");
    let id = until_there(&mut w).id;
    w.shoot_down_aircraft(id).expect("down");
    steps(&mut w, 0.5);
    assert!(w.recon_reveals.is_empty() && w.recon_flight(id).is_none());
}

#[test]
fn a_loitering_plane_shot_down_leaves_the_circle_early() {
    let mut w = field(1);
    send(&mut w, "loiter");
    steps(&mut w, 10.0);
    let planes = w.aircraft_in_flight();
    assert_eq!(planes.len(), 2);
    assert!(planes.iter().all(|p| p.mission == FlightMission::Loiter));
    // The plane is where the client draws it.
    let drawn = &w.active_loiter_strikes()[0].planes;
    assert_eq!((planes[0].x, planes[0].z, planes[0].yaw), drawn[0]);
    // Rockets still on their rails go down with it, the other plane's do not.
    let foe = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    gameplay_tests::place(&mut w, foe, 0.0, 0.0);
    for p in &mut w.m57.loiters[0].planes {
        p.next_attack_secs = 0.0;
        p.attacks_left = 1;
    }
    w.step();
    let per_pass = P47_ROCKET_LOITER.rockets_per_pass as usize;
    assert_eq!(w.grenades.len(), 2 * per_pass);
    w.shoot_down_aircraft(planes[0].id).expect("down");
    assert!((per_pass..2 * per_pass - 3).contains(&w.grenades.len()), "{}", w.grenades.len());
    assert_eq!(w.active_loiter_strikes()[0].planes.len(), 1);
    w.shoot_down_aircraft(planes[1].id).expect("down");
    assert!(w.active_loiter_strikes().is_empty(), "nobody is left to hunt");
    assert_eq!(w.plane_crashes.len(), 2);
    assert!(w.shoot_down_aircraft(planes[1].id).is_none(), "only once");
}

/// Blasts of a strike when its plane is shot down `after` seconds, if at all.
fn blasts(stem: &str, after: Option<f32>) -> usize {
    let mut w = field(1);
    let spec = *directional_air_strike(stem).unwrap();
    let id = w.launch_directional_strike(1, &spec, "Strike", (0.0, 0.0), 0.0);
    let mut n = 0;
    for t in 0..(30 * SIM_TICK_HZ) {
        if after.is_some_and(|s| (s * SIM_TICK_HZ as f32) as u32 == t) {
            assert!(w.shoot_down_aircraft(id).is_some(), "{stem} was in the air at {after:?}");
            assert!(w.active_directional_strikes().is_empty());
            w.m55.last_explosions.clear();
        }
        w.step();
        n += w.m55.last_explosions.len();
    }
    n
}

#[test]
fn a_strike_aircraft_shot_down_drops_no_more() {
    for stem in [
        "usf_strafing_run",
        "stuka_fragmentation_bomb",
        "il-2_precision_bomb_strike",
        "strategic_bombing_mp",
    ] {
        let spec = directional_air_strike(stem).unwrap();
        let (opens, whole) = (spec.first_impact_secs(), blasts(stem, None));
        assert!(whole > 0, "{stem}");
        assert_eq!(blasts(stem, Some((opens - 1.0).max(0.0))), 0, "{stem}: before the run");
        if whole >= 8 {
            let half = blasts(stem, Some(opens + spec.attack_time_secs * 0.5));
            assert!(half > 0 && half < whole, "{stem}: {half} of {whole}");
        }
    }
}

#[test]
fn a_transport_shot_down_before_the_drop_takes_the_gun_with_it() {
    let mut w = field(1);
    let lying = w.dropped_weapons.len();
    send(&mut w, "gun");
    steps(&mut w, 2.0);
    let plane = first(&w);
    assert_eq!(plane.mission, FlightMission::WeaponDrop);
    w.shoot_down_aircraft(plane.id).expect("down");
    assert!(w.paradrop_weapons.is_empty());
    steps(&mut w, 15.0);
    assert_eq!(w.dropped_weapons.len(), lying);
    // Once the gun is out it lands without the plane.
    send(&mut w, "gun");
    while !w.paradrop_weapons[0].released() {
        w.step();
    }
    let id = first(&w).id;
    w.shoot_down_aircraft(id).expect("down");
    assert!(w.aircraft_in_flight().is_empty());
    steps(&mut w, 15.0);
    assert_eq!(w.dropped_weapons.len(), lying + 1);
}

#[test]
fn a_transport_shot_down_before_the_jump_takes_the_squad_with_it() {
    let mut w = field(1);
    let (men, pop) = (w.squads.len(), w.players[1].popcap_used);
    send(&mut w, "troops");
    assert!(w.players[1].popcap_used > pop, "their room is kept from the call");
    steps(&mut w, 2.0);
    let plane = first(&w);
    assert_eq!(plane.mission, FlightMission::TroopDrop);
    w.shoot_down_aircraft(plane.id).expect("down");
    assert_eq!(w.players[1].popcap_used, pop);
    steps(&mut w, 15.0);
    assert_eq!(w.squads.len(), men);
    // Once they have jumped they come down, plane or no plane.
    send(&mut w, "troops");
    while w.active_paratrooper_drops().is_empty() {
        w.step();
    }
    let id = first(&w).id;
    w.shoot_down_aircraft(id).expect("down");
    steps(&mut w, 15.0);
    assert_eq!(w.squads.len(), men + 1);
    let sq = w.squads.values().max_by_key(|s| s.id).unwrap();
    assert_eq!((sq.owner, w.players[1].popcap_used), (1, pop + sq.popcap));
}

#[test]
fn planes_on_their_way_survive_a_snapshot() {
    let mut w = field(9);
    emplacement(&mut w, FieldDefenseKind::Bofors, 0.0, 10.0);
    for what in MISSIONS {
        send(&mut w, what);
    }
    steps(&mut w, 1.0);
    let mut back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    for _ in 0..(12 * SIM_TICK_HZ) {
        assert_eq!(back.state_hash(), w.state_hash());
        assert_eq!(back.aircraft_in_flight(), w.aircraft_in_flight());
        w.step();
        back.step();
    }
}

/// What reaches and hits hardest among the vehicles is what does in retail.
#[test]
fn each_vehicle_has_its_retail_gun() {
    let mut w = field(1);
    let id = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let mut gun = |stem: &str| {
        let sq = w.squads.get_mut(&id).unwrap();
        sq.retail_squad = stem.to_string();
        sq.cur_speed = 0.0;
        sq.target_pos = None;
        SimWorld::squad_aa_gun(sq)
    };
    assert_eq!(gun("ostwind_squad_mp"), Some(OSTWIND_AA));
    assert_eq!(gun("sdkfz_251_17_flak_halftrack_squad_mp"), Some(FLAK_HALFTRACK_AA));
    assert_eq!(gun("centaur_aa_tank_squad_mp"), Some(CENTAUR_AA));
    assert_eq!(gun("riflemen_squad_mp"), None);
    let m15 = gun("m15a1_aa_halftrack_squad_mp").unwrap();
    assert_eq!(m15.range_m, M15A1_HALTED_RANGE_M);
    assert!((m15.kills_per_sec - 0.709).abs() < 0.01);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.target_pos = Some((50.0, 50.0));
    assert_eq!(SimWorld::squad_aa_gun(sq), Some(M15A1_AA), "on the move");
    sq.target_pos = None;
    sq.retail_squad = "ostwind_squad_mp".to_string();
    sq.vet_level = 2;
    assert_eq!(SimWorld::squad_aa_gun(sq), Some(OSTWIND_VET2_AA));
}
