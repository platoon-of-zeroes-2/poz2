//! Milestone 77: match analytics (BUG-434) and the Walk-in Trenches rule (BUG-439).
use crate::gameplay_tests::{place, test_world};
use crate::*;
use crate::garrison::walk_in_trenches::trench_line_offsets;
use crate::match_play::match_analytics::pretty_identifier;

fn steps(w: &mut SimWorld, ticks: u32) {
    for _ in 0..ticks {
        w.step();
    }
}

fn trench(w: &mut SimWorld, id: u32, team: u8, x: f32, z: f32, yaw: f32) {
    w.field_defenses.push(FieldDefense {
        id,
        owner: team,
        team,
        faction: Faction::Wehrmacht,
        kind: FieldDefenseKind::SlitTrench,
        x,
        z,
        yaw,
        hp: 600.0,
        max_hp: 600.0,
        build_progress: 1.0,
        build_time_secs: 5.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
}

/// BUG-434: a purchase is logged from `00:00` with its cost and the bank left right after;
/// spending is booked and a cancel refunds it.
#[test]
fn m77_build_order_logs_each_purchase_with_the_float_after_it() {
    let mut w = test_world();
    w.players[0].resources.manpower = 2000.0;
    assert!(w.role_unlocked(0, SquadRole::Pioneer));
    let before = w.players[0].resources.manpower;
    w.apply_commands(0, &[SimCommand::Produce { role: SquadRole::Pioneer }]);
    let after = w.players[0].resources.manpower;
    assert!(after < before, "the HQ took the engineers' price");
    let stats = &w.match_stats.players[0];
    assert_eq!(stats.build_order.len(), 1);
    let entry = &stats.build_order[0];
    assert_eq!(entry.kind, BuildEntryKind::Unit);
    assert_eq!(entry.tick, w.tick);
    assert!(!entry.name.is_empty());
    assert_eq!(entry.role, Some(SquadRole::Pioneer));
    assert!((entry.cost_mp - (before - after)).abs() < 1e-3);
    assert!((entry.float_mp - after).abs() < 1e-3, "the float right after the buy");
    assert!((stats.manpower_spent - (before - after)).abs() < 1e-3);
    assert_eq!(stats.commands_issued, 1);

    // A cancel gives the price back: spent again nothing, no new build-order row.
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && !b.production_queue.is_empty())
        .map(|b| b.id)
        .expect("queued at the HQ");
    w.apply_commands(0, &[SimCommand::CancelProduction { building_id: hq, queue_index: 0 }]);
    let stats = &w.match_stats.players[0];
    assert_eq!(stats.build_order.len(), 1, "a refund is not a purchase");
    assert!(stats.manpower_spent.abs() < 1e-3, "refunded: {}", stats.manpower_spent);
}

/// BUG-438: the Construction tab's Match Start row is the bank before the first order, even
/// when that order comes on the very first tick.
#[test]
fn m77_the_opening_bank_is_the_bank_before_a_first_tick_purchase() {
    let mut w = test_world();
    w.players[0].resources.manpower = 2000.0;
    let opening = [
        w.players[0].resources.manpower,
        w.players[0].resources.munitions,
        w.players[0].resources.fuel,
    ];
    w.apply_commands(0, &[SimCommand::Produce { role: SquadRole::Pioneer }]);
    assert!(w.players[0].resources.manpower < opening[0], "bought on tick 0");
    steps(&mut w, 1);
    let start = w.match_stats.players[0].start_bank;
    for k in 0..3 {
        assert!((start[k] - opening[k]).abs() < 1e-2, "resource {k}: {} vs {}", start[k], opening[k]);
    }
}

/// BUG-434: a gift to a teammate leaves the bank but is not spending or a purchase.
#[test]
fn m77_reinforcing_is_spending_but_not_a_purchase() {
    let mut w = test_world();
    let id = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let before = w.match_stats.players[0].build_order.len();
    let sq = w.squads.get_mut(&id).unwrap();
    sq.models = 1;
    sq.model_hps.truncate(1);
    w.players[0].resources.manpower = 1000.0;
    let bank = w.players[0].resources.manpower;
    w.apply_commands(0, &[SimCommand::Reinforce { squad_id: id }]);
    let paid = bank - w.players[0].resources.manpower;
    let stats = &w.match_stats.players[0];
    assert_eq!(stats.build_order.len(), before, "no build-order row");
    assert!((stats.manpower_spent - paid).abs() < 1e-3);
}

/// BUG-434: float, territory and Float Score are time-weighted over every tick.
#[test]
fn m77_float_score_is_time_weighted() {
    assert_eq!(float_score(0.0, 0.0, 0.0), 100.0);
    assert_eq!(float_score(5000.0, 5000.0, 5000.0), 0.0);
    let half = float_score(FLOAT_SCORE_LIMITS[0] / 2.0, 0.0, 0.0);
    assert!((half - 75.0).abs() < 1e-3, "{half}");
    assert_eq!(score_grade(97.0), "A+");
    assert_eq!(score_grade(40.0), "F");

    let mut w = test_world();
    steps(&mut w, 40);
    let s = &w.match_stats.players[0];
    assert_eq!(s.float_ticks, 40);
    let avg = s.average_float();
    assert!(avg[0] > 0.0, "the starting bank floats");
    assert!(s.start_bank[0] > 0.0);
    assert!((0.0..=100.0).contains(&s.float_score()));
    assert!((0.0..=100.0).contains(&s.territory_pct()));
    assert!((0.0..=100.0).contains(&s.spending_efficiency_pct()));
    // Every graph sample carries the running Float Score.
    steps(&mut w, 120);
    let sample = w.match_stats.graph_samples.last().unwrap();
    assert_eq!(sample.float_score.len(), w.players.len());
}

/// BUG-434: the scorecard's vehicle classes.
#[test]
fn m77_vehicles_are_classed_light_medium_heavy_support() {
    use VehicleClass as V;
    let c = |name: &str, role| VehicleClass::classify(name, role);
    assert_eq!(c("M3A1 Scout Car", SquadRole::ScoutVehicle), Some(V::Light));
    assert_eq!(c("SdKfz 251 Half-track", SquadRole::Halftrack), Some(V::Light));
    assert_eq!(c("T-70M Light Tank", SquadRole::LightTank), Some(V::Light));
    assert_eq!(c("T-34/76 Medium Tank", SquadRole::LightTank), Some(V::Medium));
    assert_eq!(c("Panzer IV Medium Tank", SquadRole::LightTank), Some(V::Medium));
    assert_eq!(c("Cromwell Mk. IV Cruiser Tank", SquadRole::LightTank), Some(V::Medium));
    assert_eq!(c("StuG III G Assault Gun", SquadRole::AssaultGun), Some(V::Medium));
    assert_eq!(c("Tiger Heavy Tank", SquadRole::LightTank), Some(V::Heavy));
    assert_eq!(c("Panther Battle Tank", SquadRole::TankDestroyer), Some(V::Heavy));
    assert_eq!(c("IS-2 Heavy Tank", SquadRole::LightTank), Some(V::Heavy));
    assert_eq!(c("Churchill Crocodile", SquadRole::LightTank), Some(V::Heavy));
    assert_eq!(c("BM-13 Katyusha", SquadRole::RocketArtillery), Some(V::Support));
    assert_eq!(c("Panzerwerfer 42", SquadRole::RocketArtillery), Some(V::Support));
    assert_eq!(c("M7B1 Priest", SquadRole::AssaultGun), Some(V::Support));
    assert_eq!(c("Grenadier Squad", SquadRole::LineInfantry), None);
    assert_eq!(c("Unknown Rocket", SquadRole::RocketArtillery), Some(V::Support));
}

/// BUG-434: damage taken, the infantry / vehicle split, wipes and vehicle classes land on
/// both players' scorecards; the first wipe is stamped.
#[test]
fn m77_hits_and_wipes_fill_both_scorecards() {
    let mut w = test_world();
    w.tick = 4 * SIM_TICK_HZ as u64;
    let src = DamageSource::labeled(0, "Conscript Squad", SquadRole::LineInfantry, false);
    w.record_enemy_hit(Some(&src), 1, "Grenadier Squad", SquadRole::LineInfantry, false, 80.0, 1, false);
    w.record_enemy_hit(Some(&src), 1, "Panzer IV Medium Tank", SquadRole::LightTank, false, 640.0, 1, true);
    let a = &w.match_stats.players[0];
    let v = &w.match_stats.players[1];
    assert_eq!(a.infantry_damage_dealt, 80.0);
    assert_eq!(a.vehicle_damage_dealt, 640.0);
    assert_eq!(a.vehicles_destroyed.medium, 1);
    assert_eq!(a.vehicles_destroyed.total(), 1);
    assert_eq!(a.first_wipe_tick, Some(4 * SIM_TICK_HZ as u64));
    assert_eq!(a.unit_stats["Conscript Squad"].wipes, 1);
    assert_eq!(v.damage_taken, 720.0);
    assert_eq!(v.vehicles_lost.medium, 1);
    assert_eq!(v.unit_stats["Panzer IV Medium Tank"].damage_taken, 640.0);
}

/// BUG-434: old saves and replays without the new fields still load.
#[test]
fn m77_old_stats_and_rules_load_with_defaults() {
    let old = r#"{"damage_dealt":5.0,"units_killed":1,"units_lost":0,"captures":2,
        "points_lost":0,"unit_stats":{}}"#;
    let p: PlayerMatchStats = serde_json::from_str(old).unwrap();
    assert_eq!(p.captures, 2);
    assert!(p.build_order.is_empty() && p.first_vehicle_tick.is_none());
    assert_eq!(p.float_score(), 100.0);
    let sample: GraphSample = serde_json::from_str(
        r#"{"tick":0,"army_value":[1.0],"resource_float":[2.0],"points_held":[3]}"#,
    )
    .unwrap();
    assert!(sample.float_score.is_empty());
    let unit: UnitTypeMatchStats = serde_json::from_str(
        r#"{"unit_name":"A","role":"Pioneer","is_mortar":false,"is_vehicle":false,"produced":1,
        "lost":0,"kills":0,"vehicle_kills":0,"infantry_damage":0.0,"vehicle_damage":0.0,
        "damage_taken":0.0,"damage_from":{}}"#,
    )
    .unwrap();
    assert_eq!((unit.vet_stars, unit.wipes), (0, 0));
    let rules = match_play::match_rules::MatchRules::default();
    assert!(!rules.walk_in_trenches, "Classic retail trenches by default");
    let mut json = serde_json::to_value(&rules).unwrap();
    json.as_object_mut().unwrap().remove("walk_in_trenches");
    let parsed: match_play::match_rules::MatchRules = serde_json::from_value(json).unwrap();
    assert!(!parsed.walk_in_trenches);
}

/// BUG-439: with the rule on, an infantry squad that stops in an empty slit trench takes
/// it with no order: its centre settles on the trench, its soldiers line the recess, and
/// it has Heavy cover from every side. With the rule off nothing changes.
#[test]
fn m77_walk_in_trench_seats_an_idle_squad_along_the_recess() {
    for walk_in in [false, true] {
        let mut w = test_world();
        w.rules.walk_in_trenches = walk_in;
        let yaw = 0.6;
        trench(&mut w, 7701, 0, 20.0, 20.0, yaw);
        let id = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
        let (ax, az) = defense_axis(yaw);
        place(&mut w, id, 20.0 + ax * 3.0, 20.0 + az * 3.0);
        steps(&mut w, 10 * SIM_TICK_HZ);
        if !walk_in {
            assert!(w.fighting_position_of(id).is_none(), "retail: only a garrison order");
            assert!(w.m77_trench_seated().is_empty());
            continue;
        }
        assert_eq!(w.fighting_position_of(id), Some(7701));
        assert!(w.in_fighting_position(id), "the centre settled on the trench");
        assert!(w.m77_trench_seated().contains(&id));
        let sq = &w.squads[&id];
        for (ex, ez) in [(60.0, 20.0), (-20.0, 20.0), (20.0, 60.0), (20.0, -20.0)] {
            assert_eq!(w.effective_cover_against(sq, ex, ez).0, CoverLevel::Heavy, "from ({ex}, {ez})");
        }
        // Every soldier stands inside the dug footprint.
        let (nx, nz) = defense_normal(yaw);
        for i in 0..sq.models as usize {
            let (mx, mz) = model_world_pos(sq, i);
            let (rx, rz) = (mx - 20.0, mz - 20.0);
            let along = rx * ax + rz * az;
            let side = rx * nx + rz * nz;
            assert!(along.abs() <= 3.6, "soldier {i} along {along}");
            assert!(side.abs() <= 0.5, "soldier {i} off the line by {side}");
        }
        // An order walks it out and frees the trench.
        let sq_id = id;
        w.apply_commands(0, &[SimCommand::Move { squad_id: sq_id, x: 60.0, z: 60.0, facing: None }]);
        steps(&mut w, 15 * SIM_TICK_HZ);
        assert!(w.fighting_position_of(sq_id).is_none(), "left the trench");
    }
}

/// BUG-439: a vehicle or a mortar never walks into a trench; a held trench stays held.
#[test]
fn m77_walk_in_trench_takes_infantry_only_and_one_squad() {
    let mut w = test_world();
    w.rules.walk_in_trenches = true;
    trench(&mut w, 7702, 0, -20.0, 20.0, 0.0);
    let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    place(&mut w, mortar, -20.0, 20.0);
    steps(&mut w, 2 * SIM_TICK_HZ);
    assert!(w.fighting_position_of(mortar).is_none());
    let a = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let b = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    place(&mut w, a, -21.0, 20.0);
    place(&mut w, b, -19.0, 20.5);
    steps(&mut w, 2 * SIM_TICK_HZ);
    let seated: Vec<_> = [a, b].into_iter().filter(|s| w.fighting_position_of(*s).is_some()).collect();
    assert_eq!(seated.len(), 1, "one squad holds a trench");
}

#[test]
fn m77_trench_line_fits_seven_soldiers_and_names_read_cleanly() {
    let line = trench_line_offsets(7, 0.0);
    assert_eq!(line.len(), 7);
    let span = line.iter().map(|o| o.0).fold(f32::MIN, f32::max) - line.iter().map(|o| o.0).fold(f32::MAX, f32::min);
    assert!(span <= garrison::walk_in_trenches::WALK_IN_LINE_M, "{span}");
    assert_eq!(pretty_identifier("MedicStation"), "Medic Station");
    assert_eq!(pretty_identifier("bar_upgrade_mp"), "Bar Upgrade");
}
