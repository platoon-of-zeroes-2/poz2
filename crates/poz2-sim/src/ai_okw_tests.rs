//! What the AI does with trucks, Kubelwagens and Raketenwerfers ([`crate::ai_okw`]).
use super::ai_tactics_tests::{at_gun, bare, field, foe, gap, playing, point, squad, think, world};
use crate::ai_ladder::{Posture, Rule, SEC};
use crate::ai_objectives::AiM85;
use crate::ai_observed_match::{Battery, GunPose};
use crate::ai_okw::ScoutCar;
use crate::ai_observed_enemies::{KnownRetreatPoint, RetreatPointKind};
use crate::{
    BuildingKind, Faction, MinimapContact, ObservedGarrisonSpot, OrderKind, PlayerController,
    PlayerObservation, PointKind, SimCommand, SquadRole,
};

/// An Oberkommando West player at the west edge, the enemy's headquarters 320 m to the east.
fn west(team_size: usize) -> PlayerObservation {
    let mut obs = bare(Faction::Okw);
    let side = |t: u8, army| (0..team_size).map(move |_| (t, army));
    let players = side(0, Faction::Okw).chain(side(1, Faction::Soviet));
    obs.m85.m86.roster = (world(players.collect()).observe(0)).m85.m86.roster;
    obs.hq = (-160.0, 0.0);
    obs.m68b.retreat_points = vec![KnownRetreatPoint {
        owner: 1,
        x: 160.0,
        z: 0.0,
        kind: RetreatPointKind::Hq,
    }];
    obs
}

/// Ground a truck can stand on, every ten metres along the middle of the map.
fn road(obs: &mut PlayerObservation) {
    obs.m85.m86.okw.truck_ground = (-15..=15).map(|k| (k as f32 * 10.0, 0.0)).collect();
}

fn dot(x: f32, z: f32, owner: u8) -> MinimapContact {
    MinimapContact { owner, x, z, vehicle: false }
}

#[test]
fn trucks_go_out_as_far_as_in_replays_and_never_to_the_front_line() {
    let ai = playing(Rule::ForwardTrucks);
    let mut big = west(4);
    road(&mut big);
    let site = |obs: &PlayerObservation, kind| ai.truck_site(obs, kind, &[]);
    let from_home = |at: (f32, f32)| gap(at, (-160.0, 0.0));
    let first = site(&big, BuildingKind::MotorPool).unwrap();
    assert!((90.0..=116.0).contains(&from_home(first)), "{first:?}");
    // In a small game they go half as far. The one with the medics always stays at home.
    let mut small = west(2);
    road(&mut small);
    let second = site(&small, BuildingKind::MotorPool).unwrap();
    assert!((45.0..=80.0).contains(&from_home(second)), "{second:?}");
    assert_eq!(site(&small, BuildingKind::Barracks), None);
    assert_eq!(site(&big, BuildingKind::Barracks), None);
    // Not beside a point the enemy holds, nor where he was seen just now.
    big.points = vec![point(1, PointKind::Fuel, first.0 + 10.0, Some(1), 1.0)];
    let back = site(&big, BuildingKind::MotorPool).unwrap();
    assert!(gap(back, (first.0 + 10.0, 0.0)) >= 45.0, "{back:?}");
    big.points.clear();
    foe(&mut big, 9, SquadRole::LineInfantry, first, (0.0, 0.0));
    let back = site(&big, BuildingKind::MotorPool).unwrap();
    assert!(gap(back, first) >= 60.0, "{back:?}");
    // Nowhere safe, or the rule off: in the base, like everybody's buildings.
    big.m85.m86.okw.truck_ground = vec![first];
    assert_eq!(site(&big, BuildingKind::MotorPool), None);
    let other = playing(Rule::RakRaids);
    assert_eq!(other.truck_site(&small, BuildingKind::MotorPool, &[]), None);
}

#[test]
fn a_kubelwagen_with_a_rank_scouts_from_behind_the_squads() {
    let mut ai = playing(Rule::KubelScout);
    let mut obs = west(2);
    field(&mut obs, squad(1, SquadRole::LineInfantry, 0.0, 0.0));
    field(&mut obs, squad(2, SquadRole::LineInfantry, -5.0, 10.0));
    field(&mut obs, squad(3, SquadRole::ScoutVehicle, -90.0, 0.0));
    let car = |able, looks| {
        vec![ScoutCar {
            squad: 3,
            able,
            looks,
        }]
    };
    obs.m85.m86.okw.cars = car(false, false);
    assert!(think(&mut ai, &obs).is_empty(), "no rank yet: it fights");
    obs.m85.m86.okw.cars = car(true, false);
    let cmds = think(&mut ai, &obs);
    let Some(SimCommand::Move { squad_id: 3, x, .. }) = cmds.first() else {
        panic!("{cmds:?}");
    };
    assert!((-36.0..=-20.0).contains(x), "behind the squads: {x}");
    // There it looks.
    let toggle = SimCommand::ToggleVehicleDetection { squad_id: 3 };
    obs.own_squads[2].x = *x;
    let looks = think(&mut ai, &obs);
    assert_eq!(looks, vec![toggle.clone()]);
    obs.m85.m86.okw.cars = car(true, true);
    assert!(think(&mut ai, &obs).is_empty(), "and goes on looking");
    // A tank comes: it backs away, at full speed.
    foe(&mut obs, 9, SquadRole::LightTank, (15.0, 0.0), (0.0, 0.0));
    let flees = think(&mut ai, &obs);
    let back = |c: &SimCommand| matches!(c, SimCommand::ReverseMove { squad_id: 3, x: to, .. } if *to < *x - 15.0);
    assert!(flees.iter().any(back), "{flees:?}");
    assert!(flees.contains(&toggle), "{flees:?}");
}

/// The rules for vehicles come first in a think and used to keep the car for themselves: no
/// Kubelwagen ever scouted in a match, whatever this module said.
#[test]
fn a_whole_think_lets_the_kubelwagen_scout() {
    let mut obs = west(2);
    field(&mut obs, squad(1, SquadRole::LineInfantry, 0.0, 0.0));
    field(&mut obs, squad(2, SquadRole::LineInfantry, -5.0, 10.0));
    field(&mut obs, squad(3, SquadRole::ScoutVehicle, -26.0, 0.0));
    for (able, wants) in [(false, false), (true, true)] {
        obs.m85.m86.okw.cars = vec![ScoutCar {
            squad: 3,
            able,
            looks: false,
        }];
        let mut ai = crate::TacticalAiController::new_with_level(0, 20);
        let cmds = ai.decide(&obs);
        let looks = SimCommand::ToggleVehicleDetection { squad_id: 3 };
        assert_eq!(cmds.contains(&looks), wants, "able {able}: {cmds:?}");
    }
}

/// It is the only vehicle that takes ground by itself, and twice as fast there as a squad.
#[test]
fn a_kubelwagen_takes_the_ground_nobody_is_on() {
    let point = |id, x: f32| crate::ObservedPoint {
        id,
        kind: crate::PointKind::Fuel,
        x,
        z: 0.0,
        owner_team: None,
        capture_progress: 0.0,
        sector_id: 0,
    };
    let sent = |obs: &PlayerObservation| {
        let mut ai = crate::TacticalAiController::new_with_level(0, 20);
        ai.decide(obs).into_iter().find_map(|c| match c {
            SimCommand::Capture {
                squad_id: 3,
                point_id,
            } => Some(point_id),
            _ => None,
        })
    };
    let mut obs = west(2);
    obs.points = vec![point(1, -40.0)];
    field(&mut obs, squad(3, SquadRole::ScoutVehicle, -90.0, 0.0));
    assert_eq!(sent(&obs), None, "some other car: it cannot");
    obs.m85.m86.okw.cars = vec![ScoutCar {
        squad: 3,
        able: false,
        looks: false,
    }];
    assert_eq!(sent(&obs), Some(1));
    // With its rank it scouts, and takes what lies by the way.
    obs.m85.m86.okw.cars[0].able = true;
    assert_eq!(sent(&obs), Some(1));
    obs.points[0].x = 0.0;
    assert_eq!(sent(&obs), None);
    // Not where riflemen are.
    obs.m85.m86.okw.cars[0].able = false;
    assert_eq!(sent(&obs), Some(1));
    foe(
        &mut obs,
        9,
        SquadRole::LineInfantry,
        (20.0, 0.0),
        (0.0, 0.0),
    );
    assert_eq!(sent(&obs), None);
}

#[test]
fn dots_that_stand_still_are_shelled_and_team_mates_share_from_level_15() {
    for (level, shares) in [(14, false), (15, true)] {
        let mut ai = playing(Rule::MapContacts);
        ai.level = level;
        let mut obs = west(2);
        // One on its own minimap, one on a team mate's, one that walks.
        for step in 0..=4u64 {
            let walks = step as f32 * 6.0;
            obs.m85.m86.okw.dots = vec![
                dot(30.0, 0.0, 0),
                dot(30.0, 40.0, 2),
                dot(-60.0 + walks, 80.0, 0),
            ];
            ai.survey(&obs);
            obs.tick += SEC;
        }
        let settled = ai.settled_dots();
        assert!(settled.contains(&(30.0, 0.0)), "{settled:?}");
        assert_eq!(settled.contains(&(30.0, 40.0)), shares, "level {level}");
        assert_eq!(settled.len(), 1 + usize::from(shares), "{settled:?}");
        // Somebody sees him now: he is an enemy like any other.
        foe(
            &mut obs,
            9,
            SquadRole::LineInfantry,
            (30.0, 0.0),
            (0.0, 0.0),
        );
        obs.m85.m86.okw.dots.truncate(1);
        obs.tick += 10 * SEC;
        ai.survey(&obs);
        assert!(ai.settled_dots().is_empty());
    }
}

#[test]
fn two_squads_go_and_look_who_hides_there() {
    let mut ai = playing(Rule::MapContacts);
    let mut obs = west(2);
    field(&mut obs, squad(1, SquadRole::LineInfantry, 0.0, 0.0));
    obs.m85.m86.okw.dots = vec![dot(25.0, 0.0, 0)];
    assert!(think(&mut ai, &obs).is_empty(), "nobody goes alone");
    field(&mut obs, squad(2, SquadRole::LineInfantry, 0.0, 8.0));
    let cmds = think(&mut ai, &obs);
    let hunts = |c: &&SimCommand| matches!(c, SimCommand::AttackMove { x, .. } if *x == 25.0);
    assert_eq!(cmds.iter().filter(hunts).count(), 2, "{cmds:?}");
    // A whole company there is no sniper.
    let mut ai = playing(Rule::MapContacts);
    obs.m85.m86.okw.dots.push(dot(33.0, 0.0, 0));
    assert!(think(&mut ai, &obs).is_empty());
}

/// A Raketenwerfer at `(-40, 0)` looking east.
fn rak(obs: &mut PlayerObservation) {
    at_gun(obs, 5, -40.0);
    obs.m85.guns[0].retreats = true;
}

fn order(x: f32) -> SimCommand {
    SimCommand::Move {
        squad_id: 5,
        x,
        z: 0.0,
        facing: Some(std::f32::consts::FRAC_PI_2),
    }
}

#[test]
fn a_raketenwerfer_goes_in_close_and_into_houses() {
    let mut ai = playing(Rule::RakRaids);
    let mut obs = west(2);
    rak(&mut obs);
    let gun = obs.own_squads[0].clone();
    assert_eq!(ai.rak_post(&obs, &gun, &order(-20.0)), None, "nobody ahead");
    field(&mut obs, squad(1, SquadRole::LineInfantry, 5.0, 0.0));
    let closer = ai.rak_post(&obs, &gun, &order(-20.0));
    let Some(Some(SimCommand::Move { x, .. })) = closer else {
        panic!("{closer:?}");
    };
    assert!((-10.0..=-4.0).contains(&x), "{x}");
    obs.garrison_spots = vec![ObservedGarrisonSpot {
        building_id: 77,
        x: -10.0,
        z: 8.0,
        radius: 5.0,
        squad_slots: 1,
        occupied: false,
        friendly: false,
    }];
    let house = SimCommand::Garrison {
        squad_id: 5,
        building_id: 77,
    };
    assert_eq!(ai.rak_post(&obs, &gun, &order(-20.0)), Some(Some(house)));
    let mut inside = gun.clone();
    (inside.x, inside.z, inside.garrisoned) = (-10.0, 8.0, true);
    let stays = ai.rak_post(&obs, &inside, &order(-20.0));
    assert_eq!(stays, Some(None), "it stays in there");
    // A gun that cannot run home stands where it always stood.
    obs.m85.guns[0].retreats = false;
    assert_eq!(ai.rak_post(&obs, &gun, &order(-20.0)), None);
}

#[test]
fn the_net_comes_off_before_the_gun_goes_anywhere() {
    let mut ai = playing(Rule::Camo);
    let mut obs = west(2);
    rak(&mut obs);
    obs.m85.m86.okw.nets = vec![(5, "a_net".into(), true)];
    obs.m85.m86.postures = vec![Posture {
        squad: 5,
        holds_fire: false,
        hidden: true,
    }];
    let press = |c: &SimCommand| matches!(c, SimCommand::ActivateSquadAbility { squad_id: 5, .. });
    let mut far = vec![order(0.0)];
    ai.nets_off(&obs, &mut far);
    assert!(press(&far[0]) && far[1] == order(0.0), "{far:?}");
    // Not for a few steps, nor to run home.
    let mut near = vec![order(-34.0)];
    ai.nets_off(&obs, &mut near);
    assert!(near.is_empty(), "{near:?}");
    let home = vec![SimCommand::Retreat { squad_id: 5 }];
    let mut cmds = home.clone();
    ai.nets_off(&obs, &mut cmds);
    assert_eq!(cmds, home);
    // One that is on its way and would be caught by the net goes on.
    obs.own_squads[0].idle = false;
    obs.own_squads[0].order = OrderKind::None;
    let mut none = Vec::new();
    ai.nets_off(&obs, &mut none);
    assert!(none.iter().any(press));
    // And the net goes over it on its post, not on the way.
    assert!(!ai.may_hide(&obs, &obs.own_squads[0].clone()));
    obs.own_squads[0].idle = true;
    assert!(ai.may_hide(&obs, &obs.own_squads[0].clone()));
}

#[test]
fn an_infantry_gun_stands_deep_and_leaves_before_the_riflemen_can_shoot() {
    let mut obs = west(2);
    field(&mut obs, squad(6, SquadRole::Mortar, -20.0, 0.0));
    obs.m85.guns.push(GunPose {
        squad: 6,
        facing: 0.0,
        half_arc: 0.6,
        setup: 1.0,
        retreats: false,
    });
    obs.m85.batteries = vec![Battery {
        squad: 6,
        range: 90.0,
        min: 12.0,
        munitions: 0.0,
    }];
    let gun = obs.own_squads[0].clone();
    let ai = playing(Rule::GunDepth);
    let (behind, gap) = ai.gun_depth(&obs, &gun).unwrap();
    assert!(behind > 45.0 && gap > 55.0, "{behind} {gap}");
    assert_eq!(playing(Rule::Camo).gun_depth(&obs, &gun), None);
    // Riflemen fifty metres off, and nobody beside it.
    foe(
        &mut obs,
        9,
        SquadRole::LineInfantry,
        (28.0, 0.0),
        (0.0, 0.0),
    );
    let leaves = |deep: bool| {
        let mut cmds = Vec::new();
        AiM85::default().guns_step_back(&obs, &mut cmds, deep);
        !cmds.is_empty()
    };
    assert!(leaves(true) && !leaves(false));
    // A mortar crew runs home by itself: it stays near the front.
    obs.m85.guns[0].retreats = true;
    assert_eq!(ai.gun_depth(&obs, &gun), None);
}
