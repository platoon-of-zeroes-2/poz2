//! Friendly vehicles pass a parked hull instead of driving into it, and follow at a distance.
use crate::movement::infantry_gait_tests::{gap, stand, world};
use crate::vehicles::convoy_spacing::{Driver, VehNear};
use crate::*;

const NORTH: f32 = 0.0;

fn at(w: &SimWorld, id: SquadId) -> (f32, f32) {
    (w.squads[&id].x, w.squads[&id].z)
}

fn go(w: &mut SimWorld, id: SquadId, to: (f32, f32)) {
    let owner = w.squads[&id].owner;
    w.apply_commands(
        owner,
        &[SimCommand::Move {
            squad_id: id,
            x: to.0,
            z: to.1,
            facing: None,
        }],
    );
}

fn field() -> SimWorld {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    w
}

/// One right in the way, or half in it to either side.
#[test]
fn a_tank_drives_round_a_parked_friend() {
    for aside in [0.0, 1.5, -1.5] {
        let mut w = field();
        let parked = stand(&mut w, 0, SquadRole::LightTank, (aside, 0.0), 1.2);
        let tank = stand(&mut w, 0, SquadRole::LightTank, (0.0, -28.0), NORTH);
        let was = at(&w, parked);
        go(&mut w, tank, (0.0, 28.0));
        let mut nearest = f32::MAX;
        for _ in 0..(40 * SIM_TICK_HZ) {
            w.step();
            nearest = nearest.min(gap(at(&w, tank), at(&w, parked)));
            if w.squads[&tank].target_pos.is_none() {
                break;
            }
        }
        assert!(gap(at(&w, tank), (0.0, 28.0)) < 1.5, "{aside}: it got there");
        assert!(nearest > 5.0, "{aside}: it passed at {nearest} m");
        let shoved = gap(at(&w, parked), was);
        assert!(shoved < 0.3, "{aside}: it shoved him {shoved} m");
    }
}

/// A slow tank in front, a fast one behind it: the fast one stays off its tail.
#[test]
fn a_tank_keeps_its_distance_behind_a_slower_friend() {
    let mut w = field();
    let front = stand(&mut w, 0, SquadRole::LightTank, (0.0, -20.0), NORTH);
    let back = stand(&mut w, 0, SquadRole::LightTank, (0.0, -34.0), NORTH);
    w.squads.get_mut(&front).unwrap().speed = 2.0;
    go(&mut w, front, (0.0, 50.0));
    go(&mut w, back, (0.0, 40.0));
    let mut nearest = f32::MAX;
    for _ in 0..(22 * SIM_TICK_HZ) {
        w.step();
        nearest = nearest.min(gap(at(&w, back), at(&w, front)));
    }
    assert!(nearest > 5.0, "{nearest} m behind him");
    assert!(at(&w, back).1 > 0.0, "it kept on driving");
}

fn driver(speed: f32) -> Driver {
    Driver {
        id: 1,
        team: 0,
        at: (0.0, 0.0),
        way: NORTH,
        left: 40.0,
        speed,
    }
}

fn hull(id: SquadId, team: TeamId, x: f32, z: f32) -> VehNear {
    VehNear {
        id,
        team,
        x,
        z,
        fx: 0.0,
        fz: 1.0,
        speed: 0.0,
        parked: true,
    }
}

#[test]
fn the_open_side_of_a_parked_friend_is_taken() {
    let open = |_: (f32, f32)| false;
    let d = driver(4.0);
    // He stands a little to the right: it passes on the left, and the other way round.
    assert!(d.swerve(&[hull(2, 0, 1.0, 9.0)], open) < -0.1);
    assert!(d.swerve(&[hull(2, 0, -1.0, 9.0)], open) > 0.1);
    // A wall there, or another tank: the other side, or neither.
    assert!(d.swerve(&[hull(2, 0, 1.0, 9.0)], |p| p.0 < 0.0) > 0.1);
    let row = [hull(2, 0, 1.0, 9.0), hull(3, 0, -3.8, 9.0)];
    assert!(d.swerve(&row, open) > 0.1);
    assert_eq!(d.swerve(&[hull(2, 0, 1.0, 9.0)], |_| true), 0.0);
    // An enemy, one beside the way, one far ahead, and one at the goal are no reason to turn.
    assert_eq!(d.swerve(&[hull(2, 1, 1.0, 9.0)], open), 0.0);
    assert_eq!(d.swerve(&[hull(2, 0, 6.0, 9.0)], open), 0.0);
    assert_eq!(d.swerve(&[hull(2, 0, 1.0, 30.0)], open), 0.0);
    let short = Driver { left: 10.0, ..d };
    assert_eq!(short.swerve(&[hull(2, 0, 1.0, 9.0)], open), 0.0);
}

#[test]
fn only_who_drives_ahead_slows_a_column() {
    let d = driver(6.0);
    let moving = |z: f32, fz: f32| VehNear {
        fz,
        speed: 3.0,
        parked: false,
        ..hull(2, 0, 0.0, z)
    };
    assert!((d.pace(&[moving(7.0, 1.0)]) - 3.0).abs() < 1e-3);
    assert!(d.pace(&[moving(4.0, 1.0)]) < 3.0);
    assert!(d.pace(&[moving(4.0, 1.0)]) > 0.0, "it never waits for good");
    for z in [-7.0, 20.0] {
        assert_eq!(d.pace(&[moving(z, 1.0)]), f32::MAX);
    }
    assert_eq!(d.pace(&[moving(7.0, -1.0)]), f32::MAX, "one who comes along");
}
