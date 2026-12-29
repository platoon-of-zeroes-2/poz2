//! Milestone 33 lane A: retail vehicle criticals that clear only on a full repair,
//! abandoned vehicles any infantry can recrew, true directional cover (flanking a sandbag
//! line negates it, craters shelter from every side) and the per-model formation cover
//! preview.
//!
//! The `live_` test reads the retail numbers from `AttribArchive.sga` and skips when no
//! CoH2 install is found.
use poz2_map::portable_math::PortableMath;
use crate::*;
use poz2_map::TerrainSpline;
use poz2_map::TerrainSplinePoint;
use poz2_rgd::{RgdFile, RgdValue};

// ---- helpers ------------------------------------------------------------------------

fn setup() -> MatchSetup {
    MatchSetup {
        seed: 3333,
        players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
    }
}

/// The synthetic 256 m map with an empty 2 m cover grid (128 x 128 cells).
fn fine_map() -> ScenarioMap {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    map
}

fn world() -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(fine_map(), ArmyStatsDb::defaults(), &setup());
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    w.squads.get_mut(&id).unwrap().order = OrderKind::None;
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn set_hp_ratio(w: &mut SimWorld, id: SquadId, ratio: f32) {
    let t = w.squads.get_mut(&id).unwrap();
    let hp = t.hp_per_model * ratio;
    t.model_hps.fill(hp);
    t.current_model_hp = hp;
}

fn sandbag(id: u32, x: f32, z: f32, yaw: f32) -> FieldDefense {
    FieldDefense {
        id,
        owner: 0,
        team: 0,
        faction: Faction::Soviet,
        kind: FieldDefenseKind::Sandbags,
        x,
        z,
        yaw,
        hp: 220.0,
        max_hp: 220.0,
        build_progress: 1.0,
        build_time_secs: 0.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    }
}

/// A four-man rifle squad of player 1 lined up along `z`, soldiers 1.2 m apart in `x`.
fn line_squad(w: &mut SimWorld, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    let hp = sq.hp_per_model;
    sq.models = 4;
    sq.max_models = 4;
    sq.model_hps = vec![hp; 4];
    sq.slot_offsets = vec![(-1.8, 0.0), (-0.6, 0.0), (0.6, 0.0), (1.8, 0.0)];
    sq.slot_goal_offsets = sq.slot_offsets.clone();
    id
}

/// Repair `tank` with a fresh engineer squad of the same side until it is back at full
/// health (or `secs` runs out), checking at `check_ratio` that nothing cleared early.
fn engineer_repair(w: &mut SimWorld, tank: SquadId, check_ratio: f32, secs: f32) {
    let owner = w.squads[&tank].owner;
    let (tx, tz) = (w.squads[&tank].x, w.squads[&tank].z);
    let eng = w.spawn_squad(owner, SquadRole::Pioneer).unwrap();
    put(w, eng, tx + 6.0, tz);
    w.apply_commands(
        owner,
        &[SimCommand::RepairVehicle {
            squad_id: eng,
            target_squad_id: tank,
        }],
    );
    let mut checked = false;
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        let t = &w.squads[&tank];
        if !checked && t.hp_ratio() >= check_ratio && t.hp_ratio() < 0.95 {
            checked = true;
            assert!(
                t.has_vehicle_critical(),
                "a repair to {:.0}% clears nothing",
                t.hp_ratio() * 100.0
            );
        }
        if t.hp_ratio() >= 0.999 {
            break;
        }
    }
    assert!(checked, "the repair passed {check_ratio} on its way up");
}

// ---- 1. criticals clear only on a full repair --------------------------------------

#[test]
fn engine_damaged_cuts_speed_to_retail_forty_percent_until_fully_repaired() {
    let mut w = world();
    let healthy = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    let hurt = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, healthy, -80.0, -20.0);
    put(&mut w, hurt, -80.0, 20.0);
    assert!(w.apply_vehicle_critical(hurt, VehicleCritical::EngineDamaged));
    assert!(w.squads[&hurt].engine_damaged);
    assert!(w.tickers.iter().any(|t| t.text == "ENGINE DAMAGED!"));
    assert_eq!(
        w.squads[&hurt].vehicle_criticals(),
        vec![VehicleCritical::EngineDamaged]
    );
    w.apply_commands(
        1,
        &[
            SimCommand::Move {
                squad_id: healthy,
                x: 60.0,
                z: -20.0,
                facing: None,
            },
            SimCommand::Move {
                squad_id: hurt,
                x: 60.0,
                z: 20.0,
                facing: None,
            },
        ],
    );
    let top = w.squads[&hurt].speed;
    let mut fastest = 0.0f32;
    for _ in 0..(8 * SIM_TICK_HZ) {
        w.step();
        fastest = fastest.max(w.squads[&hurt].cur_speed);
    }
    assert!(
        fastest <= top * ENGINE_DAMAGED_SPEED_MULT + 0.05,
        "engine-damaged top speed {fastest:.2} vs retail cap {:.2}",
        top * ENGINE_DAMAGED_SPEED_MULT
    );
    let ran = w.squads[&healthy].x + 80.0;
    let crawled = w.squads[&hurt].x + 80.0;
    assert!(crawled > 1.0, "a damaged engine still drives");
    assert!(
        crawled < ran * 0.6,
        "damaged {crawled:.1} m vs healthy {ran:.1} m"
    );

    // 80% does not clear it, a repair back to full health does.
    let (hx, hz) = (w.squads[&hurt].x, w.squads[&hurt].z);
    put(&mut w, hurt, hx, hz);
    set_hp_ratio(&mut w, hurt, 0.8);
    clear_criticals_if_repaired(w.squads.get_mut(&hurt).unwrap());
    assert!(
        w.squads[&hurt].engine_damaged,
        "80% leaves the engine damaged"
    );
    set_hp_ratio(&mut w, hurt, 0.5);
    engineer_repair(&mut w, hurt, 0.8, 120.0);
    assert!(w.squads[&hurt].hp_ratio() >= 0.99);
    assert!(
        !w.squads[&hurt].engine_damaged,
        "a full repair fixes the engine"
    );
    assert!(!w.squads[&hurt].has_vehicle_critical());
}

#[test]
fn main_gun_destroyed_silences_the_cannon_but_not_the_machine_guns() {
    let mut w = world();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, tank, 0.0, 0.0);
    put(&mut w, inf, 0.0, 22.0);
    w.squads.get_mut(&inf).unwrap().hold_fire = true;
    assert!(w.apply_vehicle_critical(tank, VehicleCritical::MainGunDestroyed));
    let hp0: f32 = w.squads[&inf].model_hps.iter().sum();
    let (mut cannon, mut mg) = (0, 0);
    let tank_team = w.squads[&tank].team;
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
        for s in w.last_shots.iter().filter(|s| s.team == tank_team) {
            if s.is_cannon {
                cannon += 1;
            } else {
                mg += 1;
            }
        }
        if let Some(sq) = w.squads.get_mut(&inf) {
            sq.x = 0.0;
            sq.z = 22.0;
            sq.target_pos = None;
            sq.waypoints.clear();
            sq.retreating = false;
        }
    }
    assert_eq!(cannon, 0, "a destroyed main gun never fires");
    assert!(mg > 0, "the coaxial and hull MGs keep firing");
    let hp1: f32 = w.squads.get(&inf).map_or(0.0, |s| s.model_hps.iter().sum());
    assert!(hp1 < hp0, "the MGs still hurt the infantry");

    // 80% keeps the gun silent; full health brings it back.
    set_hp_ratio(&mut w, tank, 0.8);
    clear_criticals_if_repaired(w.squads.get_mut(&tank).unwrap());
    assert!(w.squads[&tank].main_gun_destroyed, "80% is not enough");
    set_hp_ratio(&mut w, tank, 1.0);
    clear_criticals_if_repaired(w.squads.get_mut(&tank).unwrap());
    assert!(!w.squads[&tank].main_gun_destroyed, "100% repairs the gun");
}

#[test]
fn optics_damaged_cuts_sight_to_twelve_metres_until_fully_repaired() {
    let mut w = world();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, tank, 0.0, 0.0);
    let sight = w.effective_sight_radius(&w.squads[&tank]);
    assert!(sight > 30.0, "a tank sees {sight} m");
    assert!(w.apply_vehicle_critical(tank, VehicleCritical::OpticsDamaged));
    assert!(w.squads[&tank].has_vehicle_critical());
    assert!(w.tickers.iter().any(|t| t.text == "OPTICS DAMAGED!"));
    assert_eq!(
        w.squads[&tank].effective_vision_radius(),
        OPTICS_DAMAGED_SIGHT_M
    );
    assert_eq!(
        w.effective_sight_radius(&w.squads[&tank]),
        OPTICS_DAMAGED_SIGHT_M
    );

    // BUG-450 (M79): a routine penetration never damages the optics, whatever it rolls.
    let other = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    w.roll_vehicle_criticals(other, 0.3, 0.9);
    assert!(!w.squads[&other].optics_damaged);
    assert_eq!(w.squads[&other].crew_shocked_ticks, 0);

    // A full repair still fixes them at once (they also clear by themselves after
    // `vehicles::vehicle_criticals::OPTICS_DAMAGED_SECS`; see `water_and_snares_tests`).
    set_hp_ratio(&mut w, tank, 1.0);
    clear_criticals_if_repaired(w.squads.get_mut(&tank).unwrap());
    let t = &w.squads[&tank];
    assert!(!t.optics_damaged, "a full repair fixes the optics");
    assert_eq!(w.effective_sight_radius(t), sight);
}

#[test]
fn retail_main_gun_band_is_twenty_percent_at_ten_in_a_hundred() {
    let mut w = world();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    w.roll_vehicle_criticals(tank, 0.21, 0.0);
    assert!(!w.squads[&tank].main_gun_destroyed, "above the 0.2 band");
    w.roll_vehicle_criticals(tank, 0.20, 0.11);
    assert!(
        !w.squads[&tank].main_gun_destroyed,
        "weight 10 of 100 misses at 0.11"
    );
    w.roll_vehicle_criticals(tank, 0.20, 0.09);
    assert!(w.squads[&tank].main_gun_destroyed);
}

// ---- 2. abandoned vehicles ----------------------------------------------------------

#[test]
fn abandoned_vehicle_is_recrewed_by_enemy_infantry_and_changes_hands() {
    let mut w = world();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, tank, 0.0, 0.0);
    let pop1 = w.players[1].popcap_used;
    let pop0 = w.players[0].popcap_used;
    let tank_pop = w.squads[&tank].popcap;
    assert!(w.abandon_vehicle(tank));
    assert!(!w.abandon_vehicle(tank), "already abandoned");
    {
        let t = &w.squads[&tank];
        assert!(t.abandoned_vehicle && t.engine_destroyed);
        assert!(!t.weapon_online(), "an abandoned hull does not fire");
        assert!(t.vehicle_criticals().contains(&VehicleCritical::Abandoned));
    }
    assert!(w.tickers.iter().any(|t| t.text == "VEHICLE ABANDONED!"));
    // It takes no orders from its old owner.
    w.apply_commands(
        1,
        &[SimCommand::Move {
            squad_id: tank,
            x: 40.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 2.0);
    assert!(w.squads[&tank].x.abs() < 0.01);

    // Enemy infantry nearby does not shoot it on its own: it is neutral.
    let watcher = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, watcher, 0.0, -60.0);
    let hp = w.squads[&tank].total_hp();
    steps(&mut w, 3.0);
    assert_eq!(
        w.squads[&tank].total_hp(),
        hp,
        "nobody auto-targets an abandoned hull"
    );

    // A six-man enemy squad recrews it: two men climb in, four walk on.
    let crew = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, crew, 0.0, -14.0);
    let models = w.squads[&crew].models;
    assert!(models > RECREW_TRANSFER_MODELS);
    assert!(w.can_recrew_vehicle(0, crew, tank));
    assert!(
        !w.can_recrew_vehicle(1, crew, tank),
        "only the squad's own player orders it"
    );
    let crew_pop = w.squads[&crew].popcap;
    w.apply_commands(
        0,
        &[SimCommand::RecrewVehicle {
            squad_id: crew,
            vehicle_id: tank,
        }],
    );
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        if !w.squads[&tank].abandoned_vehicle {
            break;
        }
    }
    let t = &w.squads[&tank];
    assert!(!t.abandoned_vehicle, "the enemy squad climbed in");
    assert_eq!(t.owner, 0);
    assert_eq!(t.team, w.players[0].team);
    assert!(t.weapon_online());
    assert!(w.tickers.iter().any(|t| t.text == "VEHICLE RE-CREWED"));
    assert_eq!(w.squads[&crew].models, models - RECREW_TRANSFER_MODELS);
    assert_eq!(w.players[1].popcap_used, pop1 - tank_pop);
    let watcher_pop = w.squads[&watcher].popcap;
    assert_eq!(
        w.players[0].popcap_used,
        pop0 + tank_pop + watcher_pop + crew_pop
    );

    // The new owner drives it once the destroyed engine is repaired to full health.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: tank,
            x: 30.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 2.0);
    assert!(
        w.squads[&tank].x.abs() < 0.01,
        "engine destroyed until repaired"
    );
    set_hp_ratio(&mut w, tank, 1.0);
    clear_criticals_if_repaired(w.squads.get_mut(&tank).unwrap());
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: tank,
            x: 30.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 4.0);
    assert!(
        w.squads[&tank].x > 2.0,
        "repaired, it drives for its new owner"
    );
}

#[test]
fn a_small_squad_climbs_in_whole_and_a_lethal_hit_can_abandon() {
    let mut w = world();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, tank, 0.0, 0.0);
    assert!(w.apply_vehicle_critical(tank, VehicleCritical::Abandoned));
    let crew = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, crew, 3.0, 0.0);
    {
        let c = w.squads.get_mut(&crew).unwrap();
        c.model_hps.truncate(2);
        c.models = 2;
    }
    w.apply_commands(
        1,
        &[SimCommand::RecrewVehicle {
            squad_id: crew,
            vehicle_id: tank,
        }],
    );
    steps(&mut w, 1.0);
    assert!(
        !w.squads.contains_key(&crew),
        "a two-man squad climbs in whole"
    );
    assert!(!w.squads[&tank].abandoned_vehicle);
    assert_eq!(w.squads[&tank].owner, 1, "its own side keeps it");

    // The killing hit: the retail 5-in-90 roll, about 5.6% of kills.
    let victim = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, victim, 0.0, 40.0);
    let hits = (0..20_000u64)
        .filter(|&t| vehicles::vehicle_criticals::lethal_hit_abandons(t, victim))
        .count();
    let rate = hits as f32 / 20_000.0;
    assert!(
        (rate - VEHICLE_ABANDON_CHANCE).abs() < 0.01,
        "abandon rate {rate:.3}"
    );
    // When it lands, the emptied hull stands again at low health, abandoned.
    {
        let v = w.squads.get_mut(&victim).unwrap();
        v.model_hps.clear();
        v.models = 0;
        v.current_model_hp = 0.0;
        vehicles::vehicle_criticals::abandon_in_place(v);
    }
    let v = &w.squads[&victim];
    assert!(v.abandoned_vehicle && v.engine_destroyed && v.models == 1);
    assert!((v.hp_ratio() - ABANDONED_VEHICLE_HP_RATIO).abs() < 1e-3);
    assert!(!v.weapon_online());
}

// ---- 3. directional cover -----------------------------------------------------------

#[test]
fn sandbags_cover_only_against_fire_across_them() {
    let mut w = world();
    // Bags along x at z = 40; the squad hugs their north face.
    w.field_defenses.push(sandbag(900, 40.0, 40.0, 0.0));
    let line_z = 40.0 + FIELD_SANDBAG_HALF_DEPTH_M + COVER_HUG_GAP_M;
    let sq = line_squad(&mut w, 40.0, line_z);
    let d = w.squads[&sq].clone();
    // Across the bags from the south, square on and at 30 degrees.
    assert_eq!(
        w.effective_cover_against(&d, 40.0, 10.0),
        (CoverLevel::Heavy, false)
    );
    assert_eq!(
        w.effective_cover_against(&d, 57.0, 11.0).0,
        CoverLevel::Heavy
    );
    // From behind (north) and from the flank along the wall: no cover at all.
    assert_eq!(
        w.effective_cover_against(&d, 40.0, 70.0),
        (CoverLevel::Open, false)
    );
    assert_eq!(
        w.effective_cover_against(&d, 80.0, line_z).0,
        CoverLevel::Open
    );
    assert_eq!(w.effective_cover_against(&d, 0.0, 45.0).0, CoverLevel::Open);
    // Retail knows no angle, only whether the bags lie on the shot line: from far aside they
    // still do, from beside their end no man has them between.
    assert_eq!(
        w.effective_cover_against(&d, 80.0, 32.0).0,
        CoverLevel::Heavy
    );
    assert_eq!(
        w.effective_cover_against(&d, 80.0, 39.0).0,
        CoverLevel::Open
    );
}

#[test]
fn a_flanking_machine_gun_shreds_a_squad_its_sandbags_protect_from_the_front() {
    fn duel(attacker: (f32, f32)) -> (f32, f32) {
        let mut w = world();
        w.field_defenses.push(sandbag(900, 0.0, 0.0, 0.0));
        let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
        put(&mut w, mg, attacker.0, attacker.1);
        let yaw = (0.0 - attacker.0).patan2(0.0 - attacker.1);
        {
            let m = w.squads.get_mut(&mg).unwrap();
            m.facing_yaw = yaw;
            m.turret_yaw = yaw;
        }
        let line_z = FIELD_SANDBAG_HALF_DEPTH_M + COVER_HUG_GAP_M;
        let t = line_squad(&mut w, 0.0, line_z);
        w.squads.get_mut(&t).unwrap().hold_fire = true;
        let full: f32 = w.squads[&t].model_hps.iter().sum();
        let offsets = w.squads[&t].slot_offsets.clone();
        let mut supp = 0.0f32;
        for _ in 0..(6 * SIM_TICK_HZ) {
            w.step();
            let Some(sq) = w.squads.get_mut(&t) else {
                return (full, 1.0);
            };
            supp = supp.max(sq.suppression);
            sq.x = 0.0;
            sq.z = line_z;
            sq.target_pos = None;
            sq.waypoints.clear();
            sq.retreating = false;
            sq.slot_offsets = offsets.clone();
            sq.slot_goal_offsets = offsets.clone();
        }
        let left: f32 = w.squads.get(&t).map_or(0.0, |s| s.model_hps.iter().sum());
        (full - left, supp)
    }
    let (front_lost, front_supp) = duel((0.0, -24.0));
    let (flank_lost, flank_supp) = duel((0.0, 25.0));
    assert!(flank_lost > 0.0, "the flanking gun hits");
    assert!(
        flank_lost > front_lost,
        "flanked behind the bags {flank_lost:.0} hp vs across them {front_lost:.0} hp"
    );
    assert!(
        flank_supp >= front_supp,
        "suppression {flank_supp:.2} vs {front_supp:.2}"
    );
}

#[test]
fn craters_shelter_from_every_direction() {
    let mut w = world();
    w.craters.push(ShellCrater {
        id: 1,
        x: 0.0,
        z: 0.0,
        radius: 3.5,
        heavy_cover: false,
        depth: 0.5,
    });
    w.craters.push(ShellCrater {
        id: 2,
        x: 60.0,
        z: 0.0,
        radius: 3.5,
        heavy_cover: true,
        depth: 1.2,
    });
    let shell = line_squad(&mut w, 0.0, 0.0);
    let deep = line_squad(&mut w, 60.0, 0.0);
    let (s, d) = (w.squads[&shell].clone(), w.squads[&deep].clone());
    for k in 0..8 {
        let ang = k as f32 * std::f32::consts::FRAC_PI_4;
        let (dx, dz) = (ang.psin() * 30.0, ang.pcos() * 30.0);
        assert_eq!(
            w.effective_cover_against(&s, dx, dz),
            (CoverLevel::Light, false),
            "shell crater from {k}"
        );
        assert_eq!(
            w.effective_cover_against(&d, 60.0 + dx, dz).0,
            CoverLevel::Heavy,
            "deep crater from {k}"
        );
    }
}

#[test]
fn map_walls_are_directional_and_broad_area_cover_is_not() {
    let mut w = world();
    w.map_mut().cover.objects.push(CoverObject {
        entity_id: 7,
        destructible: true,
        x: -40.0,
        z: 40.0,
        tangent_x: 1.0,
        tangent_z: 0.0,
        normal_x: 0.0,
        normal_z: 1.0,
        half_len: 4.0,
        half_depth: 0.5,
        level: 2,
        crush_tier: CrushTier::Heavy,
        hp: 600.0,
        max_hp: 600.0,
        blocks_infantry: false,
        ..Default::default()
    });
    let behind = line_squad(&mut w, -40.0, 41.2);
    let d = w.squads[&behind].clone();
    assert_eq!(
        w.effective_cover_against(&d, -40.0, 10.0).0,
        CoverLevel::Heavy
    );
    assert_eq!(
        w.effective_cover_against(&d, -40.0, 70.0).0,
        CoverLevel::Open
    );

    // A broad field of Light grid cover (brush) shelters from all sides.
    let (gx0, gz0) = (64 + 20, 64 - 30);
    for gz in gz0 - 6..gz0 + 6 {
        for gx in gx0 - 6..gx0 + 6 {
            w.map_mut().cover.cells[gz * 128 + gx] = 1;
        }
    }
    let (bx, bz) = (
        gx0 as f32 * 2.0 - 128.0 + 1.0,
        gz0 as f32 * 2.0 - 128.0 + 1.0,
    );
    let brush = line_squad(&mut w, bx, bz);
    let b = w.squads[&brush].clone();
    for (ax, az) in [
        (bx, bz + 30.0),
        (bx, bz - 30.0),
        (bx + 30.0, bz),
        (bx - 30.0, bz),
    ] {
        assert_eq!(w.effective_cover_against(&b, ax, az).0, CoverLevel::Light);
    }
}

// ---- 4. formation cover preview -----------------------------------------------------

#[test]
fn formation_preview_paints_every_living_model_its_true_cover() {
    let mut w = world();
    w.field_defenses.push(sandbag(900, 40.0, 40.0, 0.0));
    w.craters.push(ShellCrater {
        id: 5,
        x: -40.0,
        z: -40.0,
        radius: 6.0,
        heavy_cover: false,
        depth: 0.6,
    });
    let stamped = w.map_mut().cover.stamp_negative_road_cover(
        &[TerrainSpline {
            texture_stem: "road_asphalt\\rural_highway_01".into(),
            tex_scale: 1.0,
            points: [(-60.0, -90.0), (60.0, -90.0)]
                .into_iter()
                .map(|(x, z)| TerrainSplinePoint {
                    x,
                    z,
                    width: 12.0,
                    y_offset: 0.0,
                })
                .collect(),
        }],
        256.0,
        256.0,
    );
    assert!(stamped > 0);
    let sq = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, sq, 40.0, 70.0);
    // Four men fit the 4.8 m bag line shoulder to shoulder (a fifth and sixth would kneel
    // one rank behind, out of its cover, and the preview would say so).
    {
        let s = w.squads.get_mut(&sq).unwrap();
        let hp = s.hp_per_model;
        s.models = 4;
        s.max_models = 4;
        s.model_hps = vec![hp; 4];
    }
    let living = w.squads[&sq].models as usize;

    // Green: every man hugs the sandbags.
    let bags = w.preview_formation_cover_slots(sq, 40.3, 42.0, None);
    assert_eq!(bags.len(), living);
    for &(x, z, lvl, neg) in &bags {
        assert_eq!(lvl, CoverLevel::Heavy, "({x:.1}, {z:.1}) behind the bags");
        assert!(!neg);
    }
    // Yellow: inside the crater.
    let crater = w.preview_formation_cover_slots(sq, -40.0, -40.0, None);
    assert_eq!(crater.len(), living);
    assert!(
        crater.iter().all(|s| s.2 == CoverLevel::Light && !s.3),
        "{crater:?}"
    );
    // Red: out on the road.
    let road = w.preview_formation_cover_slots(sq, 0.0, -90.0, Some(0.0));
    assert!(
        road.iter().all(|s| s.2 == CoverLevel::Open && s.3),
        "{road:?}"
    );
    // White: open grass.
    let open = w.preview_formation_cover_slots(sq, 0.0, 90.0, None);
    assert!(
        open.iter().all(|s| s.2 == CoverLevel::Open && !s.3),
        "{open:?}"
    );

    // Only living soldiers get a dot.
    {
        let s = w.squads.get_mut(&sq).unwrap();
        s.model_hps.truncate(3);
        s.models = 3;
    }
    assert_eq!(
        w.preview_formation_cover_slots(sq, 0.0, 90.0, None).len(),
        3
    );
    assert!(
        w.preview_formation_cover_slots(9_999, 0.0, 0.0, None)
            .is_empty()
    );

    // The dots are where the Move order sends the men.
    let preview = w.preview_formation_cover_slots(sq, 40.3, 42.0, None);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: sq,
            x: 40.3,
            z: 42.0,
            facing: None,
        }],
    );
    steps(&mut w, 30.0);
    let s = &w.squads[&sq];
    assert!(s.target_pos.is_none(), "arrived");
    assert_eq!(s.cover, CoverLevel::Heavy);
    for &(px, pz, ..) in &preview {
        let near = s
            .slot_offsets
            .iter()
            .take(s.models as usize)
            .map(|o| dist_sq(s.x + o.0, s.z + o.1, px, pz).sqrt())
            .fold(f32::MAX, f32::min);
        assert!(
            near < 0.4,
            "a man stands on the dot ({px:.1}, {pz:.1}): {near:.2} m off"
        );
    }
}

// ---- 5. live retail numbers ---------------------------------------------------------

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn find_f32(t: &poz2_rgd::RgdTable, ref_suffix: &str) -> Option<f32> {
    if t.get("$REF")
        .and_then(RgdValue::as_str)
        .is_some_and(|r| r.ends_with(ref_suffix))
    {
        return t.get("value").and_then(RgdValue::as_f32);
    }
    t.entries
        .iter()
        .filter_map(|e| e.value.as_table())
        .find_map(|c| find_f32(c, ref_suffix))
}

fn find_str<'a>(t: &'a poz2_rgd::RgdTable, key: &str) -> Option<&'a str> {
    t.get(key).and_then(RgdValue::as_str).or_else(|| {
        t.entries
            .iter()
            .filter_map(|e| e.value.as_table())
            .find_map(|c| find_str(c, key))
    })
}

/// `(max_health_percentage, [(critical, weight)])` bands of an ebps `health_ext/criticals`.
fn critical_bands(rgd: &RgdFile) -> Vec<(f32, Vec<(String, f32)>)> {
    let Some(criticals) = rgd
        .root
        .get_path(&["health_ext", "criticals"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    // Lists may be one list table or repeated keys; take either shape.
    let unroll = |v: &'_ RgdValue, key: &str| -> Vec<poz2_rgd::RgdTable> {
        let Some(t) = v.as_table() else {
            return Vec::new();
        };
        if t.get(key).is_some() {
            vec![t.clone()]
        } else {
            t.entries
                .iter()
                .filter_map(|e| e.value.as_table().cloned())
                .collect()
        }
    };
    criticals
        .get_all_by_hash(0xd1b3_2d81)
        .flat_map(|v| unroll(v, "max_health_percentage"))
        .map(|band| {
            let max = band
                .get("max_health_percentage")
                .and_then(RgdValue::as_f32)
                .unwrap_or(-1.0);
            let rows = band
                .get("critical_info")
                .and_then(RgdValue::as_table)
                .map(|h| {
                    h.get_all("info")
                        .flat_map(|v| unroll(v, "critical"))
                        .map(|r| {
                            (
                                r.get("critical")
                                    .and_then(RgdValue::as_str)
                                    .unwrap_or("")
                                    .to_string(),
                                r.get("weight").and_then(RgdValue::as_f32).unwrap_or(0.0),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            (max, rows)
        })
        .collect()
}

/// Share of `critical` in the band that holds it, with that band's health ratio, for a
/// frontal hit (the rear-only `_no_critical_rear` row is another hit direction's).
fn critical_share(bands: &[(f32, Vec<(String, f32)>)], critical: &str) -> Option<(f32, f32, f32)> {
    bands.iter().find_map(|(max, rows)| {
        let w = rows.iter().find(|(c, _)| c == critical)?.1;
        let total: f32 = rows
            .iter()
            .filter(|r| r.0 != "_no_critical_rear")
            .map(|r| r.1)
            .sum();
        Some((*max, w, total))
    })
}

#[test]
fn live_retail_vehicle_critical_numbers_match_the_sim() {
    let Some(vfs) = live_vfs() else {
        eprintln!("no CoH2 install: skipping");
        return;
    };
    let read = |p: &str| RgdFile::parse(&vfs.read(p).expect(p)).expect(p);
    let engine = read("attrib/critical/vehicle_damage_engine.rgd");
    assert_eq!(
        find_f32(&engine.root, "speed_maximum_modifier.lua"),
        Some(ENGINE_DAMAGED_SPEED_MULT)
    );
    assert_eq!(
        find_f32(&engine.root, "rotation_speed_modifier.lua"),
        Some(ENGINE_DAMAGED_ROTATION_MULT)
    );
    let gun = read("attrib/critical/vehicle_destroy_maingun.rgd");
    assert_eq!(
        find_f32(&gun.root, "enable_weapon_modifier.lua"),
        Some(-1.0)
    );
    let abandon = read("attrib/critical/vehicle_abandon.rgd");
    assert_eq!(
        find_str(&abandon.root, "critical"),
        Some("vehicle_destroy_engine")
    );

    // Sherman and Panzer IV hull tables: main gun at the 0.2 band 10 of 100, abandon on
    // the killing hit 5 of 110 (Sherman) and 5 of 90 (Panzer IV).
    let sherman = critical_bands(&read(
        "attrib/ebps/races/aef/vehicles/m4a3_sherman/m4a3_76mm_sherman_mp.rgd",
    ));
    let (band, w, total) =
        critical_share(&sherman, "vehicle_destroy_maingun").expect("main gun row");
    assert!((band - MAIN_GUN_CRITICAL_HP_RATIO).abs() < 1e-4);
    assert!((w / total - MAIN_GUN_CRITICAL_CHANCE).abs() < 1e-4);
    let (band, w, total) = critical_share(&sherman, "vehicle_abandon").expect("abandon row");
    assert!(band.abs() < 1e-4, "abandon rolls on the killing hit");
    assert_eq!((w, total), (5.0, 110.0), "the Sherman adds a brew-up row");
    let p4 = critical_bands(&read(
        "attrib/ebps/races/german/vehicles/panzer_iv_sdkfz_161/panzer_iv_sdkfz_161_mp.rgd",
    ));
    let (_, w, total) = critical_share(&p4, "vehicle_abandon").expect("abandon row");
    assert!(
        (w / total - VEHICLE_ABANDON_CHANCE).abs() < 1e-6,
        "Panzer IV abandon {w}/{total}"
    );
}

/// Audit tool: the abandon and main-gun weights of every retail multiplayer vehicle.
/// `cargo test -p poz2-sim report_live_vehicle_critical_weights -- --ignored --nocapture`
#[test]
#[ignore]
fn report_live_vehicle_critical_weights() {
    let Some(vfs) = live_vfs() else {
        return;
    };
    let mut abandon: std::collections::BTreeMap<String, u32> = Default::default();
    let mut main_gun: std::collections::BTreeMap<String, u32> = Default::default();
    for e in vfs.iter() {
        let p = &e.vfs_path;
        if !p.starts_with("attrib/ebps/races/")
            || !p.contains("/vehicles/")
            || !p.ends_with("_mp.rgd")
        {
            continue;
        }
        let Some(rgd) = vfs.read(p).ok().and_then(|b| RgdFile::parse(&b).ok()) else {
            continue;
        };
        let bands = critical_bands(&rgd);
        if let Some((b, w, t)) = critical_share(&bands, "vehicle_abandon") {
            *abandon.entry(format!("band {b:.2}: {w}/{t}")).or_default() += 1;
        }
        if let Some((b, w, t)) = critical_share(&bands, "vehicle_destroy_maingun") {
            *main_gun.entry(format!("band {b:.2}: {w}/{t}")).or_default() += 1;
        }
    }
    println!("vehicle_abandon: {abandon:#?}");
    println!("vehicle_destroy_maingun: {main_gun:#?}");
}
