//! The M5 with its Quad .50: it fires, all round, at men, cars and planes, and carries nobody.
use crate::abilities::execution_audit_tests::{put, range_world, spawn};
use crate::combat::situational_modifiers::QUAD_FIFTY;
use crate::combat::veterancy_and_ballistics_tests::{Live, live};
use crate::commanders::commander_cards_tests::run;
use crate::*;

const M5S: [(Faction, &str, &str); 2] = [
    (Faction::Soviet, "m5_halftrack_squad_mp", "conscript_squad_mp"),
    (Faction::UsForces, "aef_halftrack_squad_mp", "riflemen_squad_mp"),
];

fn upgrade(w: &mut SimWorld, m5: SquadId) {
    w.apply_commands(
        0,
        &[SimCommand::UpgradeSquad {
            squad_id: m5,
            upgrade: SquadUpgrade::QuadFifty,
        }],
    );
}

/// An M5 at the middle, looking north, its Quad .50 fitted.
fn quad(l: &Live, army: Faction, stem: &str) -> (SimWorld, SquadId) {
    let mut w = range_world(&l.db, army, 5);
    let m5 = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).unwrap();
    upgrade(&mut w, m5);
    run(&mut w, stats::QUAD_FIFTY_INSTALL_SECS + 1.0);
    assert!(w.squads[&m5].has_quad_fifty, "{stem} has its quad mount");
    put(&mut w, m5, 0.0, 0.0, 0.0);
    (w, m5)
}

/// Shots of the M5 by weapon in `secs`, the damage to `foe`, and the most he was suppressed.
fn fires_at(w: &mut SimWorld, foe: SquadId, secs: u32) -> (Vec<String>, f32, f32) {
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let (mut stems, mut hurt, mut most) = (Vec::new(), 0.0, 0.0f32);
    for _ in 0..(secs * SIM_TICK_HZ) {
        w.step();
        stems.extend(
            w.last_shots
                .iter()
                .filter(|s| s.team == 0)
                .map(|s| s.weapon_stem.as_str().to_string()),
        );
        let sq = w.squads.get_mut(&foe).unwrap();
        hurt += sq.max_hp() - sq.total_hp();
        most = most.max(sq.suppression);
        let hp = sq.hp_per_model;
        sq.model_hps = vec![hp; sq.max_models as usize];
        sq.models = sq.max_models;
    }
    (stems, hurt, most)
}

#[test]
fn the_quad_fifty_fires_all_round_and_the_front_gun_is_gone() {
    let Some(l) = live() else { return };
    for (army, stem, _) in M5S {
        // Before the nose, behind the tail and to the side: it is a turret.
        for at in [(0.0, 25.0), (0.0, -25.0), (25.0, 0.0)] {
            let (mut w, m5) = quad(&l, army, stem);
            assert!(w.squads[&m5].secondary_weapons.is_empty(), "{stem}: no pintle gun");
            let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", at.0, at.1, 0.0).unwrap();
            let (stems, hurt, most) = fires_at(&mut w, foe, 8);
            assert!(!stems.is_empty(), "{stem} at {at:?} fires");
            assert!(stems.iter().all(|s| s == QUAD_FIFTY), "{stem}: {stems:?}");
            assert!(hurt > 60.0, "{stem} at {at:?} did {hurt} damage");
            assert!(most > 0.4, "{stem} at {at:?} suppressed to {most}");
        }
        let (mut w, _) = quad(&l, army, stem);
        let car = spawn(&mut w, &l, 1, "scoutcar_sdkfz222_mp", 0.0, -25.0, 0.0).unwrap();
        let (stems, hurt, _) = fires_at(&mut w, car, 8);
        assert!(!stems.is_empty() && hurt > 20.0, "{stem}: {hurt} to a 222");
    }
}

/// Four barrels do more than the pintle gun they replace, which suppresses nobody.
#[test]
fn the_quad_fifty_outguns_the_pintle_gun() {
    let Some(l) = live() else { return };
    let (army, stem, _) = M5S[0];
    let mut bare = range_world(&l.db, army, 5);
    spawn(&mut bare, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
    let [one, four] = [bare, quad(&l, army, stem).0].map(|mut w| {
        let foe = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 25.0, 0.0).unwrap();
        let (stems, hurt, most) = fires_at(&mut w, foe, 60);
        (stems, hurt, most)
    });
    assert!(one.0.iter().all(|s| s != QUAD_FIFTY), "{:?}", one.0);
    assert_eq!(one.2, 0.0);
    assert!(four.1 > one.1, "{} against {}", four.1, one.1);
    let pin = SuppressionThresholds::default().pin_activate;
    assert!(four.2 >= pin, "pins him: {}", four.2);
}

#[test]
fn the_quad_fifty_fires_at_planes() {
    let Some(l) = live() else { return };
    let (army, stem, _) = M5S[0];
    for fitted in [true, false] {
        let mut w = range_world(&l.db, army, 5);
        let mut m5 = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        if fitted {
            (w, m5) = quad(&l, army, stem);
        }
        let plane = w.launch_recon_flight(1, (10.0, 0.0), 50.0, 0.0, "Recon".into());
        let (mut shots, mut least) = (0, f32::MAX);
        for _ in 0..(20 * SIM_TICK_HZ) {
            w.step();
            shots += w
                .anti_aircraft_shots()
                .iter()
                .filter(|s| s.squad_id == Some(m5) && s.aircraft_id == plane)
                .count();
            if w.active_aircraft.iter().any(|a| a.id == plane) {
            least = least.min(w.aircraft_hp(plane));
        }
        }
        let full = commanders::anti_aircraft::AIRCRAFT_HP;
        assert_eq!(shots > 0, fitted, "{shots} bursts");
        assert_eq!(least < full, fitted, "{least} of {full}");
    }
}

#[test]
fn a_quad_m5_neither_carries_nor_reinforces() {
    let Some(l) = live() else { return };
    for (army, stem, men) in M5S {
        let mut w = range_world(&l.db, army, 5);
        let m5 = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        let squad = spawn(&mut w, &l, 0, men, 4.0, 0.0, 0.0).unwrap();
        let board = SimCommand::BoardTransport {
            squad_id: squad,
            transport_id: m5,
        };
        w.apply_commands(0, std::slice::from_ref(&board));
        run(&mut w, 6.0);
        assert_eq!(w.squads[&squad].boarded_in, Some(m5), "{stem} takes them");
        assert!(w.can_reinforce_at(0, 4.0, 0.0));
        // They ride along until the mount is fitted, and then have to get out.
        upgrade(&mut w, m5);
        run(&mut w, stats::QUAD_FIFTY_INSTALL_SECS + 2.0);
        assert!(w.squads[&m5].has_quad_fifty);
        assert_eq!(w.squads[&squad].boarded_in, None, "{stem} put them out");
        assert!(w.squads[&squad].models > 0 && w.transport_passengers(m5).is_empty());
        assert!(!w.can_reinforce_at(0, 4.0, 0.0), "{stem} no longer reinforces");
        assert!(!w.squads[&m5].is_transport_capable());
        w.apply_commands(0, &[board]);
        run(&mut w, 6.0);
        assert_eq!(w.squads[&squad].boarded_in, None, "{stem} takes nobody any more");
        // A man short beside it, he gets nobody.
        let s = w.squads.get_mut(&squad).unwrap();
        s.models -= 1;
        s.model_hps.pop();
        let models = s.models;
        put(&mut w, squad, 4.0, 0.0, 0.0);
        w.apply_commands(0, &[SimCommand::Reinforce { squad_id: squad }]);
        run(&mut w, 15.0);
        assert_eq!(w.squads[&squad].models, models, "{stem}");
    }
}
