//! Each healing aura waits as long as its own file says.

use crate::abilities::heal_auras::{live_auras, offline_table, HealZone, AMBULANCE, MEDIC_STATION, TIMED_HEAL};
use crate::abilities::squad_kit_tests::{duel, kit_squad, live_vfs, steps};
use crate::*;

/// Health a wounded squad beside the healer `sbps` gains in a second, `calm` seconds after it
/// was last in combat.
fn gain(army: Faction, sbps: &str, stem: &str, calm: f32) -> f32 {
    let mut w = duel(army, Faction::Soviet);
    let healer = kit_squad(&mut w, 0, SquadRole::ScoutVehicle, sbps, 0.0, 0.0);
    let men = kit_squad(&mut w, 0, SquadRole::LineInfantry, "riflemen_squad_mp", 5.0, 0.0);
    w.m23.squads.entry(healer).or_default().active_toggles.insert(stem.to_string());
    steps(&mut w, 15.0);
    let now = w.tick;
    let sq = w.squads.get_mut(&men).unwrap();
    sq.last_combat_tick = Some(now - (calm * SIM_TICK_HZ as f32) as u64);
    sq.model_hps.iter_mut().for_each(|hp| *hp *= 0.3);
    let was = sq.total_hp();
    steps(&mut w, 1.0);
    w.squads[&men].total_hp() - was
}

/// The Opel Blitz's area waits six seconds, where every aura used to wait ten.
#[test]
fn the_opel_heals_who_has_been_calm_for_six_seconds() {
    let gain = |calm| gain(Faction::Wehrmacht, "opel_blitz_squad_mp", "opel_heal_area", calm);
    assert_eq!(gain(3.0), 0.0);
    assert!(gain(6.5) > 5.0);
}

#[test]
fn live_heal_auras_match_the_embedded_table() {
    let Some(vfs) = live_vfs() else { return };
    let live = live_auras(&vfs);
    assert_eq!(live, offline_table());
    let calm: Vec<f32> = live.values().map(|a| a.calm_secs).collect();
    assert_eq!(calm, [6.0, 6.0, 8.0, 6.0, 10.0], "{live:?}");
}

#[test]
#[ignore = "rewrites src/retail_heal_auras.json from the installed game"]
fn regenerate_heal_auras() {
    let Some(vfs) = live_vfs() else { return };
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/retail_heal_auras.json");
    std::fs::write(path, serde_json::to_string(&live_auras(&vfs)).unwrap() + "\n").unwrap();
}

/// `opel_heal_area` asks for `not` `is_in_hold`, the Infantry Section's medic does not: who
/// rides past an Opel Blitz gets nothing from it.
#[test]
fn an_opel_mends_nobody_in_a_vehicle() {
    for (aura, mends) in [(AMBULANCE, false), (MEDIC_STATION, false), (TIMED_HEAL, true)] {
        let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
        let truck = kit_squad(&mut w, 0, SquadRole::ScoutVehicle, "opel_blitz_squad_mp", 0.0, 0.0);
        let men = kit_squad(&mut w, 0, SquadRole::LineInfantry, "grenadier_squad_mp", 0.0, 0.0);
        let sq = w.squads.get_mut(&men).unwrap();
        sq.last_combat_tick = None;
        sq.model_hps.iter_mut().for_each(|hp| *hp *= 0.3);
        let was = sq.total_hp();
        let zone = || HealZone { team: 0, x: 0.0, z: 0.0, radius: 10.0, rate: 8.0, aura: w.heal_aura(aura) };
        let zone = [zone()];
        w.squads.get_mut(&men).unwrap().boarded_in = Some(truck);
        w.heal_in_zones(&zone);
        assert_eq!(w.squads[&men].total_hp() > was, mends, "{aura}: aboard");
        let was = w.squads[&men].total_hp();
        w.squads.get_mut(&men).unwrap().boarded_in = None;
        w.heal_in_zones(&zone);
        assert!(w.squads[&men].total_hp() > was, "{aura}: on foot");
    }
}
