//! Mines as their files have them: when they arm, who sets them off, whom the blast takes.

use std::collections::BTreeMap;

use poz2_rgd::{RgdTable, RgdValue};

use crate::combat::veterancy_and_ballistics_tests::live;
use crate::construction::mine_profile::{live_mines, offline_mines};
use crate::construction::retail_constructions::{ability_mine_ebp, MineTrigger};
use crate::squad_kits::AbilityArchetype;
use crate::stats::{read_rgd, RgdPathIndex};
use crate::*;

fn duel(a: Faction, b: Faction) -> SimWorld {
    let setup = MatchSetup { seed: 7, players: vec![(0, a), (1, b)] };
    SimWorld::from_map_with_setup(gameplay_tests::test_map(false), ArmyStatsDb::defaults(), &setup)
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// A squad of `player` standing at `(x, z)`, its men on the spot and holding their fire.
fn squad_at(w: &mut SimWorld, player: PlayerId, sbps: &str, x: f32, z: f32) -> SquadId {
    let role = if sbps == "t_34_76_squad_mp" { SquadRole::LightTank } else { SquadRole::LineInfantry };
    let id = w.spawn_squad(player, role).unwrap();
    assert_eq!(w.squads[&id].retail_squad, sbps);
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.hold_fire = true;
    id
}

fn health(w: &SimWorld, id: SquadId) -> f32 {
    w.squads.get(&id).map_or(0.0, |s| s.model_hps.iter().sum())
}

fn lies(w: &SimWorld, id: u32) -> bool {
    w.field_defenses.iter().any(|d| d.id == id && !d.destroyed)
}

fn lay(w: &mut SimWorld, player: PlayerId, kind: FieldDefenseKind, x: f32, z: f32) -> u32 {
    let team = w.players[player as usize].team;
    w.kit_place_defense(player, team, kind, (x, z));
    w.field_defenses.last().unwrap().id
}

const AT: (f32, f32) = (0.0, -60.0);

/// Every army's plain mine waits out its 2.5 s, as the Teller always did.
#[test]
fn a_plain_land_mine_is_harmless_until_it_has_armed() {
    for (army, foe) in [(Faction::Soviet, "grenadier_squad_mp"), (Faction::British, "grenadier_squad_mp")] {
        let mut w = duel(army, Faction::Wehrmacht);
        let men = squad_at(&mut w, 1, foe, AT.0, AT.1);
        let hp = health(&w, men);
        let mine = lay(&mut w, 0, FieldDefenseKind::LandMine, AT.0, AT.1);
        steps(&mut w, 2.0);
        assert!(lies(&w, mine) && health(&w, men) == hp, "{army:?}: laid, not armed");
        steps(&mut w, 1.0);
        assert!(!lies(&w, mine) && health(&w, men) < hp, "{army:?}: armed");
    }
}

/// `tm-35_mine_mp` `damage_friendly` 0.25: two of the layer's own men lose 50 each and live,
/// the enemy on it loses two men.
#[test]
fn a_land_mine_deals_its_own_side_a_quarter() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let friends = squad_at(&mut w, 0, "conscript_squad_mp", AT.0, AT.1);
    let foes = squad_at(&mut w, 1, "grenadier_squad_mp", AT.0, AT.1);
    let (before, men, enemies) = (health(&w, friends), w.squads[&friends].models, w.squads[&foes].models);
    let mine = lay(&mut w, 0, FieldDefenseKind::LandMine, AT.0, AT.1);
    while lies(&w, mine) {
        w.step();
    }
    assert!((before - health(&w, friends) - 100.0).abs() < 0.5, "{}", before - health(&w, friends));
    assert_eq!(w.squads[&friends].models, men, "nobody dies");
    assert_eq!(w.squads[&foes].models, enemies - 2);
}

/// `teller_mine_mp`: 400 to everything within 5 m, however many men, when a tank trips it.
#[test]
fn a_teller_mine_takes_the_men_beside_the_tank_with_it() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let mine = lay(&mut w, 0, FieldDefenseKind::TellerMine, AT.0, AT.1);
    let men = squad_at(&mut w, 1, "conscript_squad_mp", AT.0 + 1.0, AT.1);
    steps(&mut w, 3.5);
    assert!(lies(&w, mine), "men walk over it");
    let tank = squad_at(&mut w, 1, "t_34_76_squad_mp", AT.0, AT.1);
    let hull = health(&w, tank);
    w.step();
    assert!(!lies(&w, mine));
    assert!((hull - health(&w, tank) - 400.0).abs() < 0.5);
    assert!(w.squads[&tank].engine_damaged);
    assert!(w.squads.get(&men).is_none_or(|s| s.models <= 1), "{:?}", w.squads.get(&men).map(|s| s.models));
}

/// `schu_mine_42_mp` names no trigger type and fires the TM-35's weapon: heavy armour sets it
/// off too.
#[test]
fn a_schu_mine_goes_off_under_a_medium_tank() {
    let mut w = duel(Faction::Okw, Faction::Soviet);
    let mine = w.lay_ability_retail_mine(0, "schu_mine_42_mp", AT).unwrap();
    steps(&mut w, 3.0);
    let tank = squad_at(&mut w, 1, "t_34_76_squad_mp", AT.0, AT.1);
    let hull = health(&w, tank);
    w.step();
    assert!(!lies(&w, mine));
    assert!((hull - health(&w, tank) - 200.0).abs() < 0.5);
    assert!(w.squads[&tank].engine_damaged && !w.squads[&tank].engine_destroyed);
}

/// `axis_mine_anti_personnel_mp`: 40 to two men of a squad at most, as far out as it reaches.
#[test]
fn an_anti_personnel_mine_hurts_two_men_of_a_squad() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let men = squad_at(&mut w, 1, "grenadier_squad_mp", AT.0, AT.1);
    let hp = health(&w, men);
    let mine = w.lay_ability_retail_mine(0, "anti_personnel_mines", AT).unwrap();
    while lies(&w, mine) {
        w.step();
    }
    assert!((hp - health(&w, men) - 80.0).abs() < 0.5, "{}", hp - health(&w, men));
}

/// The 221's Riegel 43 was a plain mine any rifleman set off for 200.
#[test]
fn the_221_lays_a_riegel_that_only_a_vehicle_trips() {
    let mut w = duel(Faction::Okw, Faction::Soviet);
    let ebp = ability_mine_ebp("scout_car_221_lay_heavy_mine").expect("a mine of its own");
    let mine = w.lay_ability_retail_mine(0, ebp, AT).unwrap();
    let men = squad_at(&mut w, 1, "conscript_squad_mp", AT.0, AT.1);
    steps(&mut w, 4.0);
    assert!(lies(&w, mine), "men stand on it");
    w.squads.remove(&men);
    let tank = squad_at(&mut w, 1, "t_34_76_squad_mp", AT.0, AT.1);
    let hull = health(&w, tank);
    w.step();
    assert!((hull - health(&w, tank) - 320.0).abs() < 0.5);
    assert!(w.squads[&tank].engine_destroyed, "its treads are gone");
}

/// `flare_mine_mp` arms like any mine.
#[test]
fn a_tripwire_flare_takes_two_and_a_half_seconds_to_set() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    squad_at(&mut w, 1, "grenadier_squad_mp", AT.0, AT.1);
    let team = w.players[0].team;
    w.m21_place_trip_flare(0, team, AT.0, AT.1);
    steps(&mut w, 2.0);
    assert!(w.tripwire_flares[0].burning_secs.is_none());
    steps(&mut w, 1.0);
    assert!(w.tripwire_flares[0].burning_secs.is_some());
}

/// Every `entity_blueprint` a `spawn_entity` under `t` names.
fn spawned(t: &RgdTable, out: &mut Vec<String>) {
    if let Some(ebp) = t.get("entity_blueprint").and_then(RgdValue::as_str) {
        out.push(ebp.rsplit(['/', '\\']).next().unwrap_or(ebp).to_ascii_lowercase());
    }
    for e in &t.entries {
        if let Some(sub) = e.value.as_table() {
            spawned(sub, out);
        }
    }
}

/// Every mine-laying ability on a squad's card lays the mine its own file spawns.
#[test]
fn live_every_mine_ability_lays_the_mine_its_file_spawns() {
    let Some(l) = live() else { return };
    let idx = RgdPathIndex::build(&l.vfs);
    let mut seen = BTreeMap::new();
    for kit in l.db.squad_kits.values() {
        for a in kit.abilities.iter().filter(|a| a.archetype == AbilityArchetype::MineLaying) {
            let mut mines = Vec::new();
            for path in idx.abilities.get(&a.stem).into_iter().flatten() {
                spawned(&read_rgd(&l.vfs, path).unwrap().root, &mut mines);
            }
            seen.insert(a.stem.clone(), mines);
        }
    }
    assert!(seen.len() >= 4, "{seen:?}");
    for (ability, mines) in &seen {
        let ours = ability_mine_ebp(ability);
        assert!(ours.is_some_and(|m| mines.iter().any(|f| f == m)), "{ability}: {ours:?}, its file {mines:?}");
    }
}

/// The embedded table is what the installed game's files say, and every mine is in it.
#[test]
fn live_the_offline_mines_are_the_installed_ones() {
    let Some(l) = live() else { return };
    let read = live_mines(&l.vfs, &RgdPathIndex::build(&l.vfs));
    assert_eq!(read.len(), 16);
    assert_eq!(&read, offline_mines());
    for row in l.db.retail_constructions.iter() {
        let runtime = crate::construction_runtime(&row.spec.ebp);
        let is_mine = matches!(runtime, ConstructionRuntime::Mine(_))
            || matches!(runtime, ConstructionRuntime::Field(k) if k.is_mine());
        assert_eq!(l.db.mine_of_row(&row.spec.ebp).is_some(), is_mine, "{}", row.spec.ebp);
        // The words on the tile and the file agree, save for the mines against men.
        if let ConstructionRuntime::Mine(p) = runtime
            && p.trigger != MineTrigger::Infantry
        {
            assert_eq!(p.trigger, read[&row.spec.ebp].trigger, "{}", row.spec.ebp);
        }
    }
}

/// Writes `retail_mines.json`: see [`crate::construction::mine_profile`].
#[test]
#[ignore = "writes crates/poz2-sim/src/retail_mines.json"]
fn regenerate_retail_mines() {
    let Some(l) = live() else { return };
    let rows: Vec<String> = live_mines(&l.vfs, &RgdPathIndex::build(&l.vfs))
        .iter()
        .map(|(ebp, mine)| format!("\"{ebp}\":{}", serde_json::to_string(mine).unwrap()))
        .collect();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/retail_mines.json");
    std::fs::write(path, format!("{{\n{}\n}}\n", rows.join(",\n"))).unwrap();
}

/// `axis_mine_anti_personnel_mp` penetrates 5: a car's plate lets it in, a tank's turns nearly
/// all of it away.
#[test]
fn an_anti_personnel_mine_hurts_a_car_beside_it_and_no_tiger() {
    for (front, lost) in [(3.0, 40.0), (300.0, 0.0)] {
        let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
        let men = squad_at(&mut w, 1, "grenadier_squad_mp", AT.0, AT.1);
        let car = w.spawn_squad(1, SquadRole::LightTank).unwrap();
        gameplay_tests::place(&mut w, car, AT.0 + 2.0, AT.1);
        let sq = w.squads.get_mut(&car).unwrap();
        (sq.armor_front, sq.armor_rear, sq.order, sq.hold_fire) = (front, front, OrderKind::None, true);
        let (hull, hp) = (health(&w, car), health(&w, men));
        let mine = w.lay_ability_retail_mine(0, "anti_personnel_mines", AT).unwrap();
        while lies(&w, mine) {
            w.step();
        }
        assert!(health(&w, men) < hp);
        assert!((hull - health(&w, car) - lost).abs() < 0.5, "plate {front}: {}", hull - health(&w, car));
    }
}

/// `on_penetrated_actions` asks for a vehicle, not for the one that set the mine off.
#[test]
fn every_vehicle_in_a_mines_blast_takes_its_critical() {
    for (kind, ebp) in [(Some(FieldDefenseKind::TellerMine), ""), (None, "schu_mine_42_mp"), (None, "riegel_43_mine_mp")] {
        let army = if ebp.is_empty() { Faction::Wehrmacht } else { Faction::Okw };
        let mut w = duel(army, Faction::Soviet);
        let mine = match kind {
            Some(kind) => lay(&mut w, 0, kind, AT.0, AT.1),
            None => w.lay_ability_retail_mine(0, ebp, AT).unwrap(),
        };
        steps(&mut w, 4.0);
        let trips = squad_at(&mut w, 1, "t_34_76_squad_mp", AT.0, AT.1);
        let beside = squad_at(&mut w, 1, "t_34_76_squad_mp", AT.0 + 5.0, AT.1);
        let hull = health(&w, beside);
        w.step();
        assert!(!lies(&w, mine), "{ebp}");
        assert!(health(&w, beside) < hull, "{ebp}");
        for tank in [trips, beside] {
            let sq = &w.squads[&tank];
            assert!(sq.engine_damaged || sq.engine_destroyed, "{ebp}");
        }
    }
}

/// A pack that swaps `mine_ext/trigger_type` swaps who sets the plain mines off.
#[test]
fn a_packs_trigger_type_holds_for_land_mines_and_tellers() {
    for (kind, ebp, army) in [
        (FieldDefenseKind::LandMine, "soviet_mine_mp", Faction::Soviet),
        (FieldDefenseKind::TellerMine, "teller_mine_mp", Faction::Wehrmacht),
    ] {
        let foe = if army == Faction::Soviet { Faction::Wehrmacht } else { Faction::Soviet };
        let mut w = duel(army, foe);
        let mine = w.stats.retail_mines.get_mut(ebp).expect("in the table");
        mine.trigger = if mine.trigger == MineTrigger::Any { MineTrigger::Vehicles } else { MineTrigger::Any };
        let men_trip = mine.trigger == MineTrigger::Any;
        let id = lay(&mut w, 0, kind, AT.0, AT.1);
        let men = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        gameplay_tests::place(&mut w, men, AT.0, AT.1);
        let sq = w.squads.get_mut(&men).unwrap();
        (sq.order, sq.hold_fire) = (OrderKind::None, true);
        steps(&mut w, 4.0);
        assert_eq!(!lies(&w, id), men_trip, "{ebp}");
        assert!(w.squads.get(&men).is_none_or(|s| !s.engine_damaged), "{ebp}");
    }
}
