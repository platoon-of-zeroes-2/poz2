//! The 2 cm flak on the roof of the OKW Schwerer Panzer Headquarters.
use crate::abilities::execution_audit_tests::{put, range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::{Live, live};
use crate::commanders::anti_aircraft::AIRCRAFT_HP;
use crate::*;

fn headquarters(l: &Live, army: Faction, built: f32) -> SimWorld {
    let mut w = range_world(&l.db, army, 4);
    let kind = BuildingKind::MotorPool;
    let max_hp = building_max_hp_for_faction(army, kind);
    let id = w.next_building_id;
    w.next_building_id += 1;
    w.buildings.push(PlacedBuilding {
        id,
        owner: 0,
        team: 0,
        kind,
        x: 0.0,
        z: 0.0,
        yaw: 0.0,
        hp: max_hp,
        max_hp,
        fire_cooldown: 0.0,
        build_progress: built,
        build_time_secs: 3000.0,
        rally_point: None,
        production_queue: Vec::new(),
    });
    w
}

/// Damage to, and most suppression of, an enemy squad at `at` in 10 s.
fn fires_at(w: &mut SimWorld, l: &Live, stem: &str, at: (f32, f32)) -> (f32, f32) {
    let foe = spawn(w, l, 1, stem, at.0, at.1, 0.0).unwrap();
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let (mut hurt, mut most) = (0.0, 0.0f32);
    for _ in 0..(10 * SIM_TICK_HZ) {
        put(w, foe, at.0, at.1, 0.0);
        w.step();
        let sq = w.squads.get_mut(&foe).unwrap();
        hurt += sq.max_hp() - sq.total_hp();
        most = most.max(sq.suppression);
        let hp = sq.hp_per_model;
        sq.model_hps = vec![hp; sq.max_models as usize];
        sq.models = sq.max_models;
    }
    w.squads.remove(&foe);
    (hurt, most)
}

#[test]
fn the_headquarters_flak_fires_at_the_ground_all_round() {
    let Some(l) = live() else { return };
    let mut w = headquarters(&l, Faction::Okw, 1.0);
    for at in [(0.0, 30.0), (30.0, 0.0), (0.0, -30.0), (-30.0, 0.0)] {
        let (hurt, most) = fires_at(&mut w, &l, "conscript_squad_mp", at);
        assert!(hurt > 0.0 && most > 0.0, "men at {at:?}: {hurt}, {most}");
    }
    let (hurt, _) = fires_at(&mut w, &l, "m3a1_scout_car_squad_mp", (0.0, 30.0));
    assert!(hurt > 0.0, "a scout car takes {hurt}");
    let (hurt, _) = fires_at(&mut w, &l, "conscript_squad_mp", (0.0, 60.0));
    assert_eq!(hurt, 0.0, "out of its reach");
    // Not while the truck unpacks, and no other army's motor pool.
    let mut w = headquarters(&l, Faction::Okw, 0.1);
    assert_eq!(fires_at(&mut w, &l, "conscript_squad_mp", (0.0, 30.0)).0, 0.0);
    let mut w = headquarters(&l, Faction::Wehrmacht, 1.0);
    assert_eq!(fires_at(&mut w, &l, "conscript_squad_mp", (0.0, 30.0)).0, 0.0);
}

/// Shots at a plane of `owner` that flies over, and the least health it had.
fn flown_over(w: &mut SimWorld, owner: PlayerId) -> (usize, f32) {
    let plane = w.launch_recon_flight(owner, (0.0, 0.0), 50.0, 0.0, "Recon".into());
    let (mut shots, mut least) = (0, f32::MAX);
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        let fired = w.anti_aircraft_shots().iter();
        shots += fired
            .filter(|s| s.squad_id.is_none() && s.from == (0.0, 0.0) && s.aircraft_id == plane)
            .count();
        if w.active_aircraft.iter().any(|a| a.id == plane) {
            least = least.min(w.aircraft_hp(plane));
        }
    }
    (shots, least)
}

#[test]
fn the_headquarters_flak_fires_at_planes() {
    let Some(l) = live() else { return };
    let mut w = headquarters(&l, Faction::Okw, 1.0);
    let (shots, least) = flown_over(&mut w, 1);
    assert!(shots > 0 && least < AIRCRAFT_HP, "{shots} shots, {least} left");
    assert_eq!(flown_over(&mut w, 0).0, 0, "its own planes are safe");
    let mut w = headquarters(&l, Faction::Okw, 0.1);
    assert_eq!(flown_over(&mut w, 1), (0, AIRCRAFT_HP));
    // Men on the ground do not take the gun off the plane, nor the other way round.
    let mut w = headquarters(&l, Faction::Okw, 1.0);
    w.launch_recon_flight(1, (0.0, 0.0), 50.0, 60.0, "Recon".into());
    let (hurt, _) = fires_at(&mut w, &l, "conscript_squad_mp", (0.0, 30.0));
    assert!(hurt > 0.0);
}
