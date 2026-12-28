//! How soon a fallen team weapon is taken up: an AI needs two seconds, a player's order none.
use crate::abilities::execution_audit_tests::{range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::combat::weapon_pickups::PICKUP_REACTION_TICKS;
use crate::*;

const GRANDMASTER: u8 = 20;

fn orders_recrew(cmds: &[SimCommand]) -> bool {
    cmds.iter()
        .any(|c| matches!(c, SimCommand::RecrewWeapon { .. }))
}

/// A Soviet squad `away` metres from an MG 42 whose crew has just died.
fn beside_a_fallen_gun(
    l: &combat::veterancy_and_ballistics_tests::Live,
    away: f32,
) -> (SimWorld, SquadId) {
    let mut w = range_world(&l.db, Faction::Soviet, 4);
    let men = spawn(&mut w, l, 0, "conscript_squad_mp", 0.0, 0.0, 0.0).unwrap();
    // The match has gone on for a while.
    for _ in 0..40 * SIM_TICK_HZ {
        w.step();
    }
    w.dropped_weapons.push(DroppedWeapon {
        id: 7001,
        role: SquadRole::MachineGun,
        faction: Faction::Wehrmacht,
        x: w.squads[&men].x + away,
        z: w.squads[&men].z,
        hp: 100.0,
        max_hp: 100.0,
        yaw: 0.0,
        display_name: "MG42 Heavy Machine Gun".into(),
        weapon: None,
        retail_squad: "mg42_heavy_machine_gun_squad_mp".into(),
    });
    (w, men)
}

/// The best AI there is leaves a gun lying for two seconds, then sends for it.
#[test]
fn a_grandmaster_waits_two_seconds_before_it_sends_for_a_gun() {
    assert_eq!(PICKUP_REACTION_TICKS, 2 * SIM_TICK_HZ);
    let Some(l) = live() else { return };
    let (mut w, _) = beside_a_fallen_gun(&l, 14.0);
    let mut ai = TacticalAiController::new_with_level(0, GRANDMASTER);
    let mut sent = None;
    for t in 0..6 * SIM_TICK_HZ {
        if orders_recrew(&ai.fieldcraft_orders_for_test(&w.observe(0))) {
            sent = Some(t);
            break;
        }
        w.step();
    }
    let sent = sent.expect("it does send somebody");
    assert!(
        (PICKUP_REACTION_TICKS..=PICKUP_REACTION_TICKS + 2).contains(&sent),
        "after {sent} ticks"
    );
}

/// Men who stand on the spot do not crew it any sooner of their own accord.
#[test]
fn men_beside_a_gun_take_two_seconds_to_crew_it_unasked() {
    let Some(l) = live() else { return };
    let (mut w, _) = beside_a_fallen_gun(&l, 2.0);
    let mut taken = None;
    for t in 1..=6 * SIM_TICK_HZ {
        w.step();
        if w.dropped_weapons.is_empty() {
            taken = Some(t);
            break;
        }
    }
    let taken = taken.expect("they do crew it");
    assert!(
        (PICKUP_REACTION_TICKS..=PICKUP_REACTION_TICKS + 2).contains(&taken),
        "after {taken} ticks"
    );
}

/// A player who orders it gets it at once.
#[test]
fn an_order_crews_the_gun_at_once() {
    let Some(l) = live() else { return };
    let (mut w, men) = beside_a_fallen_gun(&l, 2.0);
    w.apply_commands(
        0,
        &[SimCommand::RecrewWeapon {
            squad_id: men,
            drop_id: 7001,
        }],
    );
    w.step();
    assert!(w.dropped_weapons.is_empty());
}
