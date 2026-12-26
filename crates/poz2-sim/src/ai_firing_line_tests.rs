//! AI tanks halt for a shot their gun would spoil on the move, and line up side by side.
use super::ai_tactics_tests::{bare, field, foe, gap, squad};
use crate::abilities::execution_audit_tests::{range_world, spawn};
use crate::ai_firing_line::{ABREAST_M, SteadyShot};
use crate::ai_ladder::SEC;
use crate::combat::attack_stance::{AttackStance, StanceUnitClass};
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::*;

fn orders(ai: &mut TacticalAiController, obs: &PlayerObservation) -> Vec<SimCommand> {
    let (mut cmds, mut handled) = (Vec::new(), Vec::new());
    ai.m85_vehicles(obs, &mut cmds, &mut handled);
    cmds
}

fn sent(cmds: &[SimCommand], id: SquadId) -> Option<(f32, f32)> {
    cmds.iter().find_map(|c| match *c {
        SimCommand::Move { squad_id, x, z, .. } if squad_id == id => Some((x, z)),
        _ => None,
    })
}

/// Tank 1 drives at a machine gun `d` m to the east of it, its riflemen before it.
fn advance(d: f32, role: SquadRole) -> PlayerObservation {
    let mut obs = bare(Faction::Soviet);
    let mut tank = squad(1, SquadRole::LightTank, 0.0, 0.0);
    tank.idle = false;
    field(&mut obs, tank);
    field(&mut obs, squad(2, SquadRole::LineInfantry, 12.0, 0.0));
    foe(&mut obs, 90, role, (d, 0.0), (0.0, 0.0));
    obs
}

fn stops(cmds: &[SimCommand]) -> bool {
    cmds.contains(&SimCommand::Stop { squad_id: 1 })
}

#[test]
fn a_tank_with_a_clear_shot_halts_to_fire() {
    let ai = || TacticalAiController::new_with_level(0, 10);
    let mut obs = advance(35.0, SquadRole::MachineGun);
    // Without a shot (his house, smoke, a gun as good on the move) it drives on.
    let cmds = orders(&mut ai(), &obs);
    assert!(!stops(&cmds) && sent(&cmds, 1).is_some(), "{cmds:?}");
    let shot = SteadyShot { squad: 1, foe: 90 };
    obs.m85.steady_shots = vec![shot];
    let mut one = ai();
    let cmds = orders(&mut one, &obs);
    assert!(stops(&cmds) && sent(&cmds, 1).is_none(), "{cmds:?}");
    // It stands there and shoots.
    obs.own_squads[0].idle = true;
    obs.tick += 3 * SEC;
    assert_eq!(orders(&mut one, &obs), []);
    // The shot is gone: on it goes.
    obs.m85.steady_shots.clear();
    obs.tick += 3 * SEC;
    assert!(sent(&orders(&mut one, &obs), 1).is_some());
}

#[test]
fn a_tank_in_trouble_does_not_halt_to_fire() {
    let shot = vec![SteadyShot { squad: 1, foe: 90 }];
    // Infantry with grenades at its nose: it backs out.
    let mut near = advance(12.0, SquadRole::LineInfantry);
    near.m85.steady_shots = shot.clone();
    let cmds = orders(&mut TacticalAiController::new_with_level(0, 10), &near);
    assert!(!stops(&cmds), "{cmds:?}");
    assert!(matches!(cmds[..], [SimCommand::ReverseMove { squad_id: 1, .. }]));
    // Nearly dead: it goes home.
    let mut hurt = advance(30.0, SquadRole::MachineGun);
    hurt.own_squads[0].hp_ratio = 0.2;
    hurt.m85.steady_shots = shot.clone();
    let cmds = orders(&mut TacticalAiController::new_with_level(0, 10), &hurt);
    assert!(!stops(&cmds) && !cmds.is_empty(), "{cmds:?}");
    // An anti-tank gun outranges it: no place to stand still.
    let mut gun = advance(34.0, SquadRole::AtGun);
    gun.m85.steady_shots = shot;
    let cmds = orders(&mut TacticalAiController::new_with_level(0, 10), &gun);
    assert!(!stops(&cmds), "{cmds:?}");
}

/// Which shots the world counts: in good reach, in sight, with a gun that needs the halt.
#[test]
fn a_steady_shot_is_one_the_gun_would_spoil_on_the_move() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 1);
    let tank = spawn(&mut w, &l, 0, "t_34_76_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let near = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 30.0, 0.0).unwrap();
    let far = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 60.0, 0.0).unwrap();
    for s in w.squads.values_mut() {
        s.hold_fire = true;
    }
    w.step();
    let gun = w.squads[&tank].weapon.moving_acc_mult;
    assert!(gun < 0.75, "a T-34 on the move keeps {gun} of its accuracy");
    let shots = w.observe(0).m85.steady_shots;
    assert_eq!(shots, [SteadyShot { squad: tank, foe: near }], "not {far}");
    w.squads.get_mut(&tank).unwrap().weapon.moving_acc_mult = 1.0;
    assert!(w.observe(0).m85.steady_shots.is_empty());
}

#[test]
fn tanks_line_up_side_by_side() {
    let mut obs = bare(Faction::Soviet);
    for (id, x) in [(1, 0.0), (3, -9.0), (4, -18.0)] {
        field(&mut obs, squad(id, SquadRole::LightTank, x, 0.0));
    }
    field(&mut obs, squad(2, SquadRole::LineInfantry, 30.0, 0.0));
    foe(&mut obs, 90, SquadRole::MachineGun, (60.0, 0.0), (0.0, 0.0));
    let mut ai = TacticalAiController::new_with_level(0, 10);
    let mut spots: Vec<(f32, f32)> = Vec::new();
    // They stand one behind the other; what each is told is seen by the next one.
    for _ in 0..3 {
        let cmds = orders(&mut ai, &obs);
        for id in [1, 3, 4] {
            if let Some(to) = sent(&cmds, id) {
                let s = obs.own_squads.iter_mut().find(|s| s.id == id).unwrap();
                (s.x, s.z) = to;
            }
        }
        obs.tick += 3 * SEC;
        spots = [1, 3, 4]
            .iter()
            .map(|id| obs.own_squads.iter().find(|s| s.id == *id).unwrap())
            .map(|s| (s.x, s.z))
            .collect();
    }
    for (i, a) in spots.iter().enumerate() {
        let d = gap(*a, (60.0, 0.0));
        assert!((20.0..=32.0).contains(&d), "{a:?} is {d} m from him");
        for b in &spots[i + 1..] {
            assert!(gap(*a, *b) >= ABREAST_M - 0.1, "{spots:?}");
        }
    }
    // And there they stay.
    assert_eq!(orders(&mut ai, &obs), []);
}

/// An ally's tank counts like one of its own.
#[test]
fn a_tank_leaves_an_ally_his_place() {
    let mut obs = bare(Faction::Soviet);
    field(&mut obs, squad(1, SquadRole::LightTank, 0.0, 0.0));
    foe(&mut obs, 90, SquadRole::MachineGun, (60.0, 0.0), (0.0, 0.0));
    let ai = TacticalAiController::new_with_level(0, 10);
    let me = obs.own_squads[0].clone();
    let (spot, him) = ((33.0, 0.0), Some((60.0, 0.0)));
    assert_eq!(ai.abreast(&obs, &me, spot, him), spot);
    obs.m71.allies.push(crate::ai_observed_team::AllySquad {
        squad_id: 70,
        owner: 2,
        role: SquadRole::LightTank,
        x: 34.0,
        z: 1.0,
        retreating: false,
    });
    let to = ai.abreast(&obs, &me, spot, him);
    assert!(gap(to, (34.0, 1.0)) >= ABREAST_M, "{to:?}");
    assert!((gap(to, (60.0, 0.0)) - 27.0).abs() < 0.1, "as far from him: {to:?}");
}

/// Whoever takes a seat over does not inherit the stances its player had set class by class.
#[test]
fn an_ai_takeover_drops_the_class_stances() {
    let mut w = super::ai_tactics_tests::world(vec![
        (0, Faction::Soviet),
        (1, Faction::Wehrmacht),
    ]);
    for p in &mut w.players {
        p.class_attack_stances
            .insert(StanceUnitClass::Infantry, AttackStance::SmartCloseIn);
    }
    w.apply_commands(0, &[SimCommand::SetAiTakeover { enabled: true }]);
    assert!(w.players[0].class_attack_stances.is_empty());
    assert_eq!(w.players[1].class_attack_stances.len(), 1, "his alone");
    // Set after it, they stay: a second takeover order changes nothing.
    w.set_ai_takeover(1, false);
    assert_eq!(w.players[1].class_attack_stances.len(), 1);
}
