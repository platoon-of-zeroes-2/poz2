//! Veterancy belongs to a vehicle's crew: empty hulls lose it, US crews carry it along.
use crate::vehicles::crew_veterancy::CrewVeterancy;
use crate::*;

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 9412,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

/// Player `player`'s `sbps` standing at `(x, z)`.
fn spawn(w: &mut SimWorld, player: PlayerId, sbps: &str, x: f32, z: f32) -> SquadId {
    let bp = match roster_unit(sbps) {
        Some(unit) => w.stats.roster_blueprint(unit),
        None => w.stats.retail_unit_blueprint(sbps).cloned().expect(sbps),
    };
    let id = w.spawn_blueprint(player, bp).unwrap();
    put(w, id, x, z);
    id
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
}

/// Earn `sq` rank 2 with 100 XP to spare and some kills.
fn make_veteran(w: &mut SimWorld, id: SquadId) -> CrewVeterancy {
    let sq = w.squads.get_mut(&id).unwrap();
    crate::sandbox::set_veterancy(sq, 2);
    sq.vet_xp += 100.0;
    sq.infantry_kills = 14;
    sq.vehicle_kills = 3;
    sq.building_kills = 1;
    let v = CrewVeterancy::of(sq);
    assert_eq!(v.level, 2);
    assert!(v.xp > 100.0);
    v
}

fn dismount(w: &mut SimWorld, vehicle: SquadId) -> SquadId {
    let before: std::collections::BTreeSet<SquadId> = w.squads.keys().copied().collect();
    w.apply_commands(0, &[SimCommand::DismountVehicleCrew { squad_id: vehicle }]);
    *w.squads
        .keys()
        .find(|id| !before.contains(id))
        .expect("the crew climbed out")
}

fn board(w: &mut SimWorld, player: PlayerId, crew: SquadId, vehicle: SquadId) {
    let (x, z) = (w.squads[&vehicle].x, w.squads[&vehicle].z);
    put(w, crew, x + 3.0, z);
    w.apply_commands(
        player,
        &[SimCommand::RecrewVehicle {
            squad_id: crew,
            vehicle_id: vehicle,
        }],
    );
    for _ in 0..(5 * SIM_TICK_HZ) {
        if !w.squads[&vehicle].abandoned_vehicle {
            return;
        }
        w.step();
    }
    panic!("nobody climbed in");
}

const NOTHING: CrewVeterancy = CrewVeterancy {
    level: 0,
    xp: 0.0,
    infantry_kills: 0,
    vehicle_kills: 0,
    building_kills: 0,
};

/// (a) A tank of any army: abandoned it is at rank 0, and so is its new crew of riflemen.
#[test]
fn an_abandoned_tank_loses_its_veterancy_for_good() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, tank, 0.0, 0.0);
    let green = w.squads[&tank].clone();
    make_veteran(&mut w, tank);
    assert!(w.abandon_vehicle(tank));
    let hull = &w.squads[&tank];
    assert_eq!(CrewVeterancy::of(hull), NOTHING);
    assert_eq!(hull.total_kills(), 0);
    // The ranks' body bonuses are gone too.
    assert!((hull.speed - green.speed).abs() < 1e-3);
    assert!((hull.hp_per_model - green.hp_per_model).abs() < 1e-2);
    assert!((hull.vision_radius - green.vision_radius).abs() < 1e-2);

    // Fire on the empty hull teaches it nothing.
    w.award_squad_vet_xp(tank, 5000.0);
    assert_eq!(CrewVeterancy::of(&w.squads[&tank]), NOTHING);

    // Veteran conscripts take it over: they are no tank crew.
    let squad = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let theirs = make_veteran(&mut w, squad);
    board(&mut w, 0, squad, tank);
    let t = &w.squads[&tank];
    assert_eq!(t.owner, 0);
    assert_eq!(CrewVeterancy::of(t), NOTHING);
    assert_eq!(
        CrewVeterancy::of(&w.squads[&squad]),
        theirs,
        "the men who stayed out keep theirs"
    );
    // From here it earns its own.
    w.award_squad_vet_xp(tank, 10.0);
    assert!(w.squads[&tank].vet_xp > 0.0);
}

/// A killing hit that leaves an abandoned hull behind wipes its veterancy as well.
#[test]
fn a_hull_emptied_by_the_killing_hit_is_at_rank_zero() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    make_veteran(&mut w, tank);
    let v = w.squads.get_mut(&tank).unwrap();
    v.model_hps.clear();
    v.models = 0;
    v.current_model_hp = 0.0;
    crate::vehicles::vehicle_criticals::abandon_in_place(v);
    assert_eq!(CrewVeterancy::of(v), NOTHING);
    assert!((v.hp_ratio() - vehicles::vehicle_criticals::ABANDONED_VEHICLE_HP_RATIO).abs() < 1e-3);
}

/// (b) The crew of a rank 2 Sherman climbs out as a rank 2 crew, (c) and makes a new Jackson
/// a rank 2 Jackson.
#[test]
fn a_us_crew_carries_its_veterancy_from_tank_to_tank() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let sherman = spawn(&mut w, 0, "m4a3_sherman_squad_mp", -30.0, 0.0);
    let earned = make_veteran(&mut w, sherman);
    let crew = dismount(&mut w, sherman);
    assert_eq!(w.squads[&crew].retail_squad, US_VEHICLE_CREW_SQUAD);
    assert_eq!(CrewVeterancy::of(&w.squads[&crew]), earned);
    assert!(w.squads[&sherman].abandoned_vehicle);
    assert_eq!(CrewVeterancy::of(&w.squads[&sherman]), NOTHING);

    // A new Jackson whose own crew has walked off.
    let jackson = spawn(&mut w, 0, "m36_tank_destroyer_squad_mp", 30.0, 0.0);
    let green_crew = dismount(&mut w, jackson);
    assert_eq!(CrewVeterancy::of(&w.squads[&green_crew]), NOTHING);
    let ranks_seen = |w: &SimWorld| {
        w.last_voice_events
            .iter()
            .filter(|t| matches!(t, match_play::voice_triggers::VoiceTriggerEvent::VetGained { .. }))
            .count()
    };
    board(&mut w, 0, crew, jackson);
    assert_eq!(CrewVeterancy::of(&w.squads[&jackson]), earned);
    assert!(!w.squads.contains_key(&crew), "the crew is inside");
    w.step();
    assert_eq!(ranks_seen(&w), 0, "boarding is no promotion");

    // The green crew takes the empty Sherman, which stays green.
    board(&mut w, 0, green_crew, sherman);
    assert_eq!(CrewVeterancy::of(&w.squads[&sherman]), NOTHING);

    // What the crew earns in the Jackson comes along when it climbs out again.
    w.award_squad_vet_xp(jackson, 50.0);
    let more = CrewVeterancy::of(&w.squads[&jackson]);
    assert!(more.xp > earned.xp);
    let crew = dismount(&mut w, jackson);
    assert_eq!(CrewVeterancy::of(&w.squads[&crew]), more);
}

/// Out and back into the same tank changes nothing about it.
#[test]
fn a_us_crew_returns_to_its_own_tank_unchanged() {
    for stem in [
        "m4a3_sherman_squad_mp",
        "m5a1_stuart_squad_mp",
        "dodge_wc51_ambulance_squad_mp",
    ] {
        let mut w = world(Faction::UsForces, Faction::Wehrmacht);
        let tank = spawn(&mut w, 0, stem, 0.0, 0.0);
        let earned = make_veteran(&mut w, tank);
        let was = w.squads[&tank].clone();
        let crew = dismount(&mut w, tank);
        assert_eq!(CrewVeterancy::of(&w.squads[&crew]), earned, "{stem}");
        board(&mut w, 0, crew, tank);
        let now = &w.squads[&tank];
        assert_eq!(CrewVeterancy::of(now), earned, "{stem}");
        assert!((now.speed - was.speed).abs() < 1e-3, "{stem}");
        assert!((now.total_hp() - was.total_hp()).abs() < 0.1, "{stem}");
        assert!((now.vision_radius - was.vision_radius).abs() < 1e-2, "{stem}");
    }
}

/// Every US vehicle's crew climbs out, repairs it all round and finds its way back in on foot,
/// long hulls too.
#[test]
fn every_us_crew_repairs_its_vehicle_and_walks_back_in() {
    let mut dbs = vec![ArmyStatsDb::defaults()];
    if let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() {
        dbs.push(l.db.clone());
    }
    let live = dbs.len() > 1;
    let mut tried = std::collections::BTreeSet::new();
    for db in dbs {
        for stem in [
            "m4a3_sherman_squad_mp",
            "m4a3e8_sherman_easy_8_squad_mp",
            "m4a3_76mm_sherman_bulldozer_squad_mp",
            "t34_calliope_squad_mp",
            "m26_pershing_mp",
            "m36_tank_destroyer_squad_mp",
            "m5a1_stuart_squad_mp",
            "m8a1_hmc_squad_mp",
            "m20_utility_car_squad_mp",
        ] {
            let mut w = world(Faction::UsForces, Faction::Wehrmacht);
            w.stats = db.clone();
            let bp = match roster_unit(stem) {
                Some(unit) => w.stats.roster_blueprint(unit),
                None => match w.stats.retail_unit_blueprint(stem).cloned() {
                    Some(bp) => bp,
                    None => continue,
                },
            };
            let tank = w.spawn_blueprint(0, bp).unwrap();
            put(&mut w, tank, -30.0, 0.0);
            let earned = make_veteran(&mut w, tank);
            let sq = w.squads.get_mut(&tank).unwrap();
            let hp = sq.hp_per_model - 100.0;
            sq.current_model_hp = hp;
            sq.model_hps = vec![hp];
            let crew = dismount(&mut w, tank);
            w.apply_commands(
                0,
                &[SimCommand::RepairVehicle {
                    squad_id: crew,
                    target_squad_id: tank,
                }],
            );
            for _ in 0..40 * SIM_TICK_HZ {
                w.step();
            }
            assert!(w.squads[&tank].hp_ratio() > 0.99, "{stem} repaired");
            w.apply_commands(
                0,
                &[SimCommand::RecrewVehicle {
                    squad_id: crew,
                    vehicle_id: tank,
                }],
            );
            for _ in 0..8 * SIM_TICK_HZ {
                w.step();
            }
            assert!(!w.squads[&tank].abandoned_vehicle, "{stem}: still outside");
            assert_eq!(CrewVeterancy::of(&w.squads[&tank]), earned, "{stem}");
            tried.insert(stem);
        }
    }
    // The commander tanks (Pershing, Calliope) may need the archive.
    assert!(tried.len() >= if live { 9 } else { 5 }, "{tried:?}");
}
