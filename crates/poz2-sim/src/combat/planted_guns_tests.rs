//! A gun that has gone down stays where it went down.
use poz2_map::portable_math::PortableMath;
use crate::abilities::execution_audit_tests::{range_world, spawn};
use crate::combat::at_gun_handling::gun_is_planted;
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::*;

const GUNS: [&str; 2] = [
    "le_ig_18_inf_support_gun_squad_mp",
    "pak40_75mm_at_gun_squad_mp",
];

/// Wheel the gun to (20, 10), look the other way, and let men crowd it: from the tick it is
/// there it stands on the spot, and it goes down only once its carriage has turned.
#[test]
fn a_deployed_field_gun_never_slides_off_its_spot() {
    let Some(l) = live() else { return };
    for stem in GUNS {
        let mut w = range_world(&l.db, Faction::Okw, 1);
        let gun = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
        // One squad stands on the spot already, and one is sent there after the gun is down.
        let near = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", 21.0, 10.5, 0.0).unwrap();
        let late = spawn(&mut w, &l, 0, "volksgrenadier_squad_mp", 45.0, 10.0, 0.0).unwrap();
        for s in w.squads.values_mut() {
            s.hold_fire = true;
        }
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: gun,
                x: 20.0,
                z: 10.0,
                facing: Some(-1.5),
            }],
        );
        let mut spot = None;
        let mut down_at = None;
        for t in 0..(60 * SIM_TICK_HZ) {
            if t == 25 * SIM_TICK_HZ {
                w.apply_commands(
                    0,
                    &[SimCommand::Move {
                        squad_id: late,
                        x: 19.5,
                        z: 10.0,
                        facing: None,
                    }],
                );
            }
            w.step();
            let s = &w.squads[&gun];
            if s.target_pos.is_some() {
                assert!(spot.is_none(), "{stem} set off again");
                continue;
            }
            let (x, z) = *spot.get_or_insert((s.x, s.z));
            assert_eq!((s.x, s.z), (x, z), "{stem} slid at tick {t}");
            if s.setup_progress > 0.0 {
                assert!(gun_is_planted(s));
                assert!(
                    wrap_angle(s.facing_yaw + 1.5).abs() < 0.02,
                    "{stem} goes down looking {}",
                    s.facing_yaw
                );
            }
            if s.setup_progress >= 1.0 {
                down_at.get_or_insert(t);
            }
        }
        let (x, z) = spot.expect("it got there");
        assert!(dist_sq(x, z, 20.0, 10.0) < 0.05, "{stem} stands at ({x}, {z})");
        assert!(down_at.is_some(), "{stem} went down");
        // The men gave way instead.
        assert!(w.squads[&near].models > 0 && w.squads[&late].models > 0);
    }
}

/// A friendly tank driving by does not make the crew of a gun that is down roll it aside.
#[test]
fn a_passing_tank_does_not_move_a_deployed_field_gun() {
    let Some(l) = live() else { return };
    for stem in GUNS {
        let mut w = range_world(&l.db, Faction::Okw, 1);
        let gun = spawn(&mut w, &l, 0, stem, 20.0, 10.0, 0.0).unwrap();
        let tank = spawn(&mut w, &l, 0, "panther_squad_mp", 20.0, -25.0, 0.0).unwrap();
        for _ in 0..(8 * SIM_TICK_HZ) {
            w.step();
        }
        let s = &w.squads[&gun];
        assert!(s.setup_progress >= 1.0, "{stem} is down");
        let (at, man) = ((s.x, s.z), s.slot_offsets[0]);
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: tank,
                x: 20.0,
                z: 45.0,
                facing: None,
            }],
        );
        for t in 0..(20 * SIM_TICK_HZ) {
            w.step();
            let s = &w.squads[&gun];
            assert_eq!((s.x, s.z), at, "{stem} moved at tick {t}");
            let off = (s.slot_offsets[0].0 - man.0).phypot(s.slot_offsets[0].1 - man.1);
            assert!(off < 0.3, "{stem}: its gunner left it by {off} m at tick {t}");
        }
        assert!(w.squads[&tank].z > 30.0, "the tank got by");
    }
}
