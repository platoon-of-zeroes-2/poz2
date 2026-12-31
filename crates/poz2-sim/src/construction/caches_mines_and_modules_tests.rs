//! Milestone 22 wave 1 lane A: resource caches, Teller mines and S-mine fields, Ambush
//! camouflage, the Jaeger Command Squad, the grenade audit, retail upgrade times, the
//! directional smoke run, US Forces and British base modules, infantry pass-through and
//! capture fan-out, the shared line-defense axis and the retail command-point curve.
use poz2_map::portable_math::PortableMath;
use crate::*;

fn duel(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 22,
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

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// Add a point of `kind` at `(x, z)` owned by `owner` and return its index.
fn add_point(w: &mut SimWorld, kind: PointKind, x: f32, z: f32, owner: Option<TeamId>) -> usize {
    let id = w.points.iter().map(|p| p.id).max().unwrap_or(0) + 1;
    w.points.push(CapturePoint {
        id,
        kind,
        x,
        z,
        sector_id: 0,
        owner_team: owner,
        capture_progress: if owner.is_some() { 1.0 } else { 0.0 },
        capturing_team: None,
        contested: false,
    });
    w.points.len() - 1
}

/// A finished field defense of `kind` for `owner` at `(x, z)`.
fn lay(w: &mut SimWorld, owner: PlayerId, kind: FieldDefenseKind, x: f32, z: f32, yaw: f32) -> u32 {
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    let (team, faction) = (
        w.players[owner as usize].team,
        w.players[owner as usize].faction,
    );
    let squares = if kind == FieldDefenseKind::SMineField {
        SMINE_FIELD_SQUARES
    } else {
        0
    };
    w.field_defenses.push(FieldDefense {
        id,
        owner,
        team,
        faction,
        kind,
        x,
        z,
        yaw,
        hp: kind.max_hp(),
        max_hp: kind.max_hp(),
        build_progress: 1.0,
        build_time_secs: kind.build_secs(),
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: squares,
        squares_target: squares,
        square_mines: vec![SMINE_MINES_PER_SQUARE; squares as usize],
    });
    id
}

fn defense(w: &SimWorld, id: u32) -> &FieldDefense {
    w.field_defenses.iter().find(|d| d.id == id).unwrap()
}

// ---------------------------------------------------------------------------------------
// 1. Resource caches
// ---------------------------------------------------------------------------------------

#[test]
fn caches_carry_the_retail_price_time_health_and_income() {
    assert_eq!(FieldDefenseKind::FuelCache.cost(), (250.0, 0.0, 0.0));
    assert_eq!(FieldDefenseKind::MunitionsCache.cost(), (250.0, 0.0, 0.0));
    assert_eq!(FieldDefenseKind::FuelCache.build_secs(), 80.0);
    assert_eq!(FieldDefenseKind::MunitionsCache.max_hp(), 500.0);
    assert_eq!(
        (FUEL_CACHE_FUEL_PER_MIN, MUNITIONS_CACHE_MUN_PER_MIN),
        (3.0, 5.0)
    );
    // 0.00625 fuel and 0.010416 munitions per 8 Hz tick.
    assert!((FUEL_CACHE_FUEL_PER_MIN / 60.0 * SIM_DT - 0.00625).abs() < 1e-6);
    assert!((MUNITIONS_CACHE_MUN_PER_MIN / 60.0 * SIM_DT - 0.010416).abs() < 1e-5);
}

#[test]
fn cache_builders_are_the_four_engineer_squads_and_never_okw() {
    for f in [Faction::Soviet, Faction::Wehrmacht, Faction::UsForces] {
        assert!(
            FieldDefenseKind::builds_resource_caches(f, SquadRole::Pioneer),
            "{f:?}"
        );
        assert!(
            !FieldDefenseKind::builds_resource_caches(f, SquadRole::LineInfantry),
            "{f:?}"
        );
    }
    // BUG-232 (M66, JD's call): British caches are built by Infantry Sections only.
    assert!(!FieldDefenseKind::builds_resource_caches(
        Faction::British,
        SquadRole::Pioneer
    ));
    assert!(FieldDefenseKind::builds_resource_caches(
        Faction::British,
        SquadRole::LineInfantry
    ));
    assert!(!FieldDefenseKind::builds_resource_caches(
        Faction::Okw,
        SquadRole::Pioneer
    ));
    assert!(!FieldDefenseKind::builds_resource_caches(
        Faction::Okw,
        SquadRole::LineInfantry
    ));
}

#[test]
fn a_cache_snaps_onto_a_friendly_point_and_refuses_the_rest() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let strat = add_point(&mut w, PointKind::Strategic, -40.0, 40.0, Some(0));
    let fuel = add_point(&mut w, PointKind::Fuel, -40.0, -40.0, Some(0));
    let enemy = add_point(&mut w, PointKind::Strategic, 40.0, 40.0, Some(1));
    let vp = w
        .points
        .iter()
        .position(|p| p.kind == PointKind::Victory)
        .unwrap();
    w.points[vp].owner_team = Some(0);
    let (vx, vz) = (w.points[vp].x, w.points[vp].z);

    assert_eq!(w.cache_site(0, -36.0, 43.0), Ok(strat));
    // Milestone 26: caches go on standard strategic points only, never on resource points.
    assert_eq!(
        w.cache_site(0, -40.0, -40.0),
        Err(CacheSiteBlock::ResourcePoint)
    );
    let _ = fuel;
    assert_eq!(w.cache_site(0, 40.0, 40.0), Err(CacheSiteBlock::NotOwned));
    assert_eq!(w.cache_site(0, vx, vz), Err(CacheSiteBlock::VictoryPoint));
    assert_eq!(w.cache_site(0, 0.0, -100.0), Err(CacheSiteBlock::NoPoint));
    let _ = enemy;

    let pioneer = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, pioneer, -50.0, 40.0);
    let mp0 = w.players[0].resources.manpower;
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: pioneer,
            kind: FieldDefenseKind::FuelCache,
            x: -35.0,
            z: 44.0,
            yaw: 1.0,
        }],
    );
    let cache = w.field_defenses.last().expect("cache placed").clone();
    assert_eq!(cache.kind, FieldDefenseKind::FuelCache);
    assert_eq!(cache.point_index, Some(strat));
    assert_eq!((cache.x, cache.z), (-40.0, 40.0), "snapped to the flag");
    assert_eq!(
        mp0 - w.players[0].resources.manpower,
        RESOURCE_CACHE_COST_MP
    );
    assert_eq!(w.cache_site(0, -40.0, 40.0), Err(CacheSiteBlock::Occupied));

    // A second cache on the same point is refused and costs nothing.
    let before = w.field_defenses.len();
    let mp1 = w.players[0].resources.manpower;
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: pioneer,
            kind: FieldDefenseKind::MunitionsCache,
            x: -40.0,
            z: 40.0,
            yaw: 0.0,
        }],
    );
    assert_eq!(w.field_defenses.len(), before);
    assert_eq!(w.players[0].resources.manpower, mp1);
}

#[test]
fn okw_pioneers_cannot_build_a_cache() {
    let mut w = duel(Faction::Okw, Faction::Soviet);
    add_point(&mut w, PointKind::Strategic, -40.0, 40.0, Some(0));
    let pioneer = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, pioneer, -45.0, 40.0);
    let before = w.field_defenses.len();
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: pioneer,
            kind: FieldDefenseKind::FuelCache,
            x: -40.0,
            z: 40.0,
            yaw: 0.0,
        }],
    );
    assert_eq!(w.field_defenses.len(), before);
}

#[test]
fn a_finished_cache_pays_its_owner_only() {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 3,
            players: vec![
                (0, Faction::Wehrmacht),
                (0, Faction::Soviet),
                (1, Faction::UsForces),
            ],
        },
    );
    let pt = add_point(&mut w, PointKind::Strategic, -40.0, 40.0, Some(0));
    let id = lay(
        &mut w,
        0,
        FieldDefenseKind::MunitionsCache,
        -40.0,
        40.0,
        0.0,
    );
    w.field_defenses
        .iter_mut()
        .find(|d| d.id == id)
        .unwrap()
        .point_index = Some(pt);
    assert_eq!(
        w.cache_income_per_min(0),
        (0.0, MUNITIONS_CACHE_MUN_PER_MIN)
    );
    assert_eq!(
        w.cache_income_per_min(1),
        (0.0, 0.0),
        "the teammate gets nothing"
    );
    let base = w.income_per_min(0).1;
    w.field_defenses
        .iter_mut()
        .find(|d| d.id == id)
        .unwrap()
        .build_progress = 0.5;
    assert_eq!(
        w.cache_income_per_min(0),
        (0.0, 0.0),
        "an unfinished cache pays nothing"
    );
    assert!(w.income_per_min(0).1 < base);

    // One minute of income: the owner's munitions run ahead of the teammate's by 5.
    w.field_defenses
        .iter_mut()
        .find(|d| d.id == id)
        .unwrap()
        .build_progress = 1.0;
    let m0 = (
        w.players[0].resources.munitions,
        w.players[1].resources.munitions,
    );
    steps(&mut w, 60.0);
    let gain0 = w.players[0].resources.munitions - m0.0;
    let gain1 = w.players[1].resources.munitions - m0.1;
    let extra = gain0 - gain1;
    let expect = MUNITIONS_CACHE_MUN_PER_MIN * w.stats.munitions_income_mult;
    assert!((extra - expect).abs() < 0.05, "{extra} vs {expect}");
}

#[test]
fn a_standing_cache_locks_its_point_against_the_enemy() {
    let mut w = duel(Faction::Wehrmacht, Faction::UsForces);
    let pt = add_point(&mut w, PointKind::Strategic, 0.0, -60.0, Some(0));
    let id = lay(&mut w, 0, FieldDefenseKind::FuelCache, 0.0, -60.0, 0.0);
    w.field_defenses
        .iter_mut()
        .find(|d| d.id == id)
        .unwrap()
        .point_index = Some(pt);
    assert_eq!(w.cache_guards()[pt], Some(0));
    let riflemen = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, riflemen, 0.0, -60.0);
    steps(&mut w, 30.0);
    assert_eq!(
        w.points[pt].owner_team,
        Some(0),
        "no decap while the cache stands"
    );
    assert!((w.points[pt].capture_progress - 1.0).abs() < 1e-3);
    assert!(!w.points[pt].contested);

    // Destroying the cache lifts the lock.
    w.damage_field_defense(id, 10_000.0);
    assert!(defense(&w, id).destroyed);
    assert_eq!(w.cache_guards()[pt], None);
    put(&mut w, riflemen, 0.0, -60.0);
    steps(&mut w, 30.0);
    assert_ne!(
        w.points[pt].owner_team,
        Some(0),
        "the point falls once the cache is gone"
    );
}

#[test]
fn caches_take_double_damage_unbuilt_and_full_once_built() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let id = lay(&mut w, 0, FieldDefenseKind::FuelCache, -40.0, 40.0, 0.0);
    // BUG-288: placing a cache doubles the damage it takes and finishing it halves that again.
    let received = |w: &SimWorld| w.defense_target(id).unwrap().received_damage;
    assert_eq!(received(&w), RESOURCE_CACHE_BUILT_DAMAGE_MULT);
    w.field_defenses
        .iter_mut()
        .find(|d| d.id == id)
        .unwrap()
        .build_progress = 0.5;
    assert_eq!(received(&w), RESOURCE_CACHE_UNBUILT_DAMAGE_MULT);
    w.damage_field_defense(id, 100.0);
    assert_eq!(defense(&w, id).hp, RESOURCE_CACHE_HP - 100.0);
}

// ---------------------------------------------------------------------------------------
// 2. Teller mines and S-mine fields
// ---------------------------------------------------------------------------------------

#[test]
fn mines_carry_the_retail_numbers_and_builders() {
    assert_eq!(FieldDefenseKind::TellerMine.cost(), (0.0, 50.0, 0.0));
    assert_eq!(FieldDefenseKind::TellerMine.build_secs(), 30.0);
    assert_eq!(FieldDefenseKind::TellerMine.max_hp(), 20.0);
    assert_eq!(TELLER_MINE_DAMAGE, 400.0);
    assert_eq!(
        FieldDefenseKind::SMineField.cost(),
        (0.0, 15.0, 0.0),
        "15 MU for the patch"
    );
    assert_eq!(
        FieldDefenseKind::SMineField.build_secs(),
        10.0,
        "10 s for the patch"
    );
    assert_eq!(
        (SMINE_MINES_PER_SQUARE, SMINE_DAMAGE, SMINE_SQUARE_SPACING_M),
        (4, 40.0, 7.0)
    );
    use FieldDefenseKind as K;
    let lg = Some(CommanderId::LuftwaffeGround);
    assert!(K::can_build(
        Faction::Wehrmacht,
        SquadRole::Pioneer,
        None,
        K::TellerMine
    ));
    assert!(K::can_build(
        Faction::Wehrmacht,
        SquadRole::Pioneer,
        None,
        K::SMineField
    ));
    assert!(!K::can_build(
        Faction::Okw,
        SquadRole::Pioneer,
        None,
        K::SMineField
    ));
    // Milestone 53 (BUG-091): OKW's S-mine field is the retail row
    // `mine_field_westgerman_mp`, open once Heavy Fortifications is bought.
    assert!(
        !K::can_build(Faction::Okw, SquadRole::Pioneer, lg, K::SMineField),
        "a retail row"
    );
    assert!(!K::can_build(
        Faction::Okw,
        SquadRole::Pioneer,
        lg,
        K::TellerMine
    ));
    assert!(!K::can_build(
        Faction::Soviet,
        SquadRole::Pioneer,
        None,
        K::TellerMine
    ));
}

#[test]
fn live_land_mine_constants_match_their_weapon_files() {
    let Some(vfs) = poz2_vfs::discover_coh2_install(None)
        .ok()
        .and_then(|dir| poz2_vfs::Vfs::mount(&dir, "english").ok())
    else {
        eprintln!("CoH2 not installed; skipping");
        return;
    };
    let read = |stem: &str| {
        let file = format!("/{stem}.rgd");
        let path = vfs
            .iter()
            .map(|e| e.vfs_path.clone())
            .find(|p| p.starts_with("attrib/ebps/") && p.ends_with(&file) || p.starts_with("attrib/weapon/") && p.ends_with(&file))
            .unwrap_or_else(|| panic!("{stem}"));
        poz2_rgd::RgdFile::parse(&vfs.read(&path).unwrap()).unwrap()
    };
    let hardpoint = ["combat_ext", "hardpoints", "hardpoint", "weapon_table", "weapon", "weapon"];
    for (mine, weapon) in [
        ("soviet_mine_mp", "tm-35_mine_mp"),
        ("brit_mine_mp", "tm-35_mine_mp"),
        ("aef_mine_mp", "usf_mine_mp"),
        ("aef_mine_riflemen_mp", "usf_mine_mp"),
        ("tommy_aef_mine_mp", "usf_mine_mp"),
    ] {
        assert_eq!(construction_runtime(mine), ConstructionRuntime::Field(FieldDefenseKind::LandMine));
        let laid = format!("{:?}", read(mine).root.get_path(&hardpoint));
        assert!(laid.contains(weapon), "{mine} fires {laid}");
        let file = read(weapon);
        let num = |keys: &[&str]| {
            let path: Vec<&str> = std::iter::once("weapon_bag").chain(keys.iter().copied()).collect();
            file.root.get_path(&path).and_then(|v| v.as_f32().or(v.as_i32().map(|i| i as f32))).unwrap_or_else(|| panic!("{weapon} {keys:?}"))
        };
        assert_eq!((num(&["damage", "min"]), num(&["damage", "max"])), (LAND_MINE_DAMAGE, LAND_MINE_DAMAGE));
        assert_eq!(num(&["area_effect", "area_info", "radius"]), LAND_MINE_BLAST_RADIUS_M);
        let blast = crate::construction::minefields::LAND_MINE_BLAST;
        assert_eq!(num(&["area_effect", "damage_max_members_per_squad"]), blast.max_members as f32);
        for (band, frac, mult) in [
            ("near", blast.near_frac, blast.near_mult),
            ("mid", blast.mid_frac, blast.mid_mult),
            ("far", blast.far_frac, blast.far_mult),
        ] {
            assert!((num(&["area_effect", "distance", band]) - frac * LAND_MINE_BLAST_RADIUS_M).abs() < 1e-4, "{band}");
            assert_eq!(num(&["area_effect", "damage", band]), mult, "{band}");
        }
    }
}

#[test]
fn a_land_mine_takes_its_retail_damage_off_a_vehicle_and_two_soldiers() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, tank, 0.0, -60.0);
    let hp0 = w.squads[&tank].total_hp();
    assert!(hp0 > LAND_MINE_DAMAGE, "it survives the mine");
    lay(&mut w, 0, FieldDefenseKind::LandMine, 0.0, -60.0, 0.0);
    w.step();
    assert!((hp0 - w.squads[&tank].total_hp() - LAND_MINE_DAMAGE).abs() < 0.5);

    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let inf = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, 0.0, -60.0);
    let men = w.squads[&inf].models;
    lay(&mut w, 0, FieldDefenseKind::LandMine, 0.0, -60.0, 0.0);
    w.step();
    assert_eq!(w.squads[&inf].models, men - 2);
}

#[test]
fn a_teller_mine_arms_then_wrecks_a_vehicle_engine_and_ignores_infantry() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let mine = lay(&mut w, 0, FieldDefenseKind::TellerMine, 0.0, -60.0, 0.0);
    let inf = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, 0.0, -60.0);
    steps(&mut w, MINE_ARM_SECS + 1.0);
    assert!(
        !defense(&w, mine).destroyed,
        "infantry never set off a Teller mine"
    );
    w.squads.get_mut(&inf).unwrap().models = 0;

    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, tank, 0.0, -60.0);
    let hp0 = w.squads[&tank].total_hp();
    w.step();
    assert!(defense(&w, mine).destroyed);
    let lost = hp0 - w.squads.get(&tank).map_or(0.0, |s| s.total_hp());
    assert!((lost - TELLER_MINE_DAMAGE.min(hp0)).abs() < 0.5, "{lost}");
    if let Some(t) = w.squads.get(&tank).filter(|s| s.models > 0) {
        assert!(t.engine_damaged, "retail: 100% vehicle_damage_engine");
    }
}

#[test]
fn a_fresh_teller_mine_is_not_armed_for_two_and_a_half_seconds() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let mine = lay(&mut w, 0, FieldDefenseKind::TellerMine, 0.0, -60.0, 0.0);
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, tank, 0.0, -60.0);
    steps(&mut w, 2.0);
    assert!(!defense(&w, mine).destroyed);
    steps(&mut w, 1.0);
    assert!(defense(&w, mine).destroyed);
}

#[test]
fn s_mine_squares_are_laid_one_after_another() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let pioneer = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, pioneer, -40.0, 0.0);
    let mun0 = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: pioneer,
            kind: FieldDefenseKind::SMineField,
            x: -40.0,
            z: 2.0,
            yaw: 0.0,
        }],
    );
    let id = w.field_defenses.last().unwrap().id;
    assert_eq!(mun0 - w.players[0].resources.munitions, SMINE_FIELD_COST_MUN);
    assert_eq!(defense(&w, id).squares_target, 4);
    let mut seen = Vec::new();
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        let d = defense(&w, id);
        if seen.last() != Some(&d.squares_built) {
            seen.push(d.squares_built);
        }
        if d.build_progress >= 1.0 {
            break;
        }
    }
    assert_eq!(seen, vec![0, 1, 2, 3, 4], "squares appear one at a time");
    assert_eq!(
        defense(&w, id).square_mines,
        vec![SMINE_MINES_PER_SQUARE; 4]
    );
}

/// Cancelled or left half laid, an S-mine field is gone at once with its squares and markers,
/// and the whole price comes back, for the Pioneers and for the Sturmpioneers.
#[test]
fn an_s_mine_field_called_off_leaves_nothing_behind() {
    for (army, by_row) in [(Faction::Wehrmacht, false), (Faction::Okw, true)] {
        for cancel in [true, false] {
            let mut w = duel(army, Faction::Soviet);
            let pioneer = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
            put(&mut w, pioneer, -40.0, 0.0);
            let (x, z, yaw) = (-40.0, 2.0, 0.0);
            if by_row {
                w.players[0].doctrine_unlocks.insert("attrib/commander_ability/west_german/commander/passive/heavy_fortifications.rgd".into());
            }
            let mun0 = w.players[0].resources.munitions;
            let order = if by_row {
                let ebp = "mine_field_westgerman_mp".to_string();
                SimCommand::BuildRetailConstruction { squad_id: pioneer, ebp, x, z, yaw }
            } else {
                SimCommand::BuildFieldDefense {
                    squad_id: pioneer,
                    kind: FieldDefenseKind::SMineField,
                    x,
                    z,
                    yaw,
                }
            };
            w.apply_commands(0, &[order]);
            let id = w.field_defenses.last().expect("a site").id;
            assert_eq!(mun0 - w.players[0].resources.munitions, SMINE_FIELD_COST_MUN, "{army:?}");
            while defense(&w, id).squares_built < 2 {
                w.step();
            }
            let layout = w.minefield_layout(id).unwrap();
            assert!(!layout.complete && layout.signs.is_empty(), "no signs yet");
            assert!(layout.squares.iter().all(|s| !s.armed), "no live mines yet");
            let mun = w.players[0].resources.munitions;
            if cancel {
                w.apply_commands(0, &[SimCommand::CancelFieldDefense { defense_id: id }]);
            } else {
                let away = SimCommand::Move { squad_id: pioneer, x: -60.0, z: 0.0, facing: None };
                w.apply_commands(0, &[away]);
                w.step();
            }
            let back = w.players[0].resources.munitions - mun;
            assert!((back - SMINE_FIELD_COST_MUN).abs() < 0.1, "{army:?} {cancel}: {back}");
            assert!(w.field_defenses.iter().all(|d| d.id != id));
            assert!(w.minefield_layout(id).is_none() && w.minefields_known_to(0).is_empty());
            assert_ne!(w.squads[&pioneer].order, OrderKind::ConstructDefense(id), "{army:?} {cancel}");
        }
    }
}

#[test]
fn s_mines_go_off_under_infantry_only_and_sweepers_clear_a_square() {
    let mut w = duel(Faction::Wehrmacht, Faction::UsForces);
    let field = lay(&mut w, 0, FieldDefenseKind::SMineField, 0.0, -60.0, 0.0);
    steps(&mut w, MINE_ARM_SECS + 0.25);
    let car = w.spawn_squad(1, SquadRole::ScoutVehicle).unwrap();
    put(&mut w, car, 0.0, -60.0);
    steps(&mut w, 1.0);
    assert_eq!(
        defense(&w, field).square_mines[0],
        SMINE_MINES_PER_SQUARE,
        "vehicles pass"
    );
    w.squads.get_mut(&car).unwrap().models = 0;

    let riflemen = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, riflemen, 0.0, -60.0);
    let hp0 = w.squads[&riflemen].total_hp();
    w.step();
    assert_eq!(
        defense(&w, field).square_mines[0],
        SMINE_MINES_PER_SQUARE - 1
    );
    assert!(w.squads[&riflemen].total_hp() < hp0);
    assert!(w.squads[&riflemen].suppression > 0.0);

    // A minesweeper clears every mine of the square it reaches.
    let (cx, cz) = smine_square_center(0.0, -60.0, 0.0, 2);
    assert_eq!(
        (cx, cz),
        (14.0, -60.0),
        "segments run along the defense axis, 7 m apart"
    );
    w.squads.get_mut(&riflemen).unwrap().models = 0;
    let re = w.spawn_squad(1, SquadRole::Pioneer).unwrap();
    {
        let sq = w.squads.get_mut(&re).unwrap();
        sq.has_minesweeper = true;
        sq.sweep_timer_secs = 0.0;
    }
    assert!(w.sweep_smine_square(1, cx, cz, MINE_SWEEP_RADIUS).is_some());
    assert_eq!(defense(&w, field).square_mines[2], 0);
}

// ---------------------------------------------------------------------------------------
// 3. Ambush camouflage
// ---------------------------------------------------------------------------------------

const AMBUSH_ROW: &str = "attrib/commander_ability/german/commander/passive/ambush_camouflage.rgd";

#[test]
fn ambush_camo_is_offered_only_with_ambush_training_and_at_the_retail_price() {
    assert_eq!(SquadUpgrade::AmbushCamo.cost(), (0.0, 20.0, 0.0));
    assert_eq!(SquadUpgrade::AmbushCamo.install_secs(), 30.0);
    assert_eq!(
        DoctrineUnlock::for_key("ambush_camouflage"),
        Some(DoctrineUnlock::AmbushCamouflage)
    );
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    let pak = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    assert!(
        !w.squad_available_upgrades(gren)
            .contains(&SquadUpgrade::AmbushCamo)
    );
    w.players[0].doctrine_unlocks.insert(AMBUSH_ROW.to_string());
    assert!(
        w.squad_available_upgrades(gren)
            .contains(&SquadUpgrade::AmbushCamo)
    );
    assert!(
        w.squad_available_upgrades(mg)
            .contains(&SquadUpgrade::AmbushCamo)
    );
    assert!(
        !w.squad_available_upgrades(pak)
            .contains(&SquadUpgrade::AmbushCamo),
        "no PaK 40 squad lists ambush_camou_package in this build"
    );
}

#[test]
fn ambush_camo_hides_in_cover_and_the_first_strike_aims_true_for_five_seconds() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, -40.0, -40.0);
    w.squads
        .get_mut(&gren)
        .unwrap()
        .squad_upgrades
        .push(SquadUpgrade::AmbushCamo);
    w.squads.get_mut(&gren).unwrap().last_combat_tick = None;
    w.squads.get_mut(&gren).unwrap().cover = CoverLevel::Open;
    w.step_ambush_camo();
    assert!(!w.squads[&gren].stealthed, "no camouflage in the open");
    w.squads.get_mut(&gren).unwrap().cover = CoverLevel::Light;
    w.step_ambush_camo();
    assert!(w.squads[&gren].stealthed);

    // Fighting in the last 5 s keeps it visible.
    let tick = w.tick;
    w.squads.get_mut(&gren).unwrap().last_combat_tick = Some(tick);
    w.step_ambush_camo();
    assert!(!w.squads[&gren].stealthed);
    w.squads.get_mut(&gren).unwrap().last_combat_tick = None;
    w.step_ambush_camo();

    assert_eq!(w.ambush_strike_mults(gren), (1.0, 1.0));
    w.note_ambush_shot(gren);
    assert!(!w.squads[&gren].stealthed, "firing breaks camouflage");
    assert_eq!(
        w.ambush_strike_mults(gren),
        (1.25, 1.0),
        "retail x1.25 accuracy, no damage bonus"
    );
    w.tick += (AMBUSH_BONUS_SECS * SIM_TICK_HZ as f32) as u64;
    assert_eq!(w.ambush_strike_mults(gren), (1.0, 1.0));
}

// ---------------------------------------------------------------------------------------
// 4. Jaeger Command Squad
// ---------------------------------------------------------------------------------------

#[test]
fn the_jaeger_command_squad_is_its_own_retail_unit() {
    let w = duel(Faction::Wehrmacht, Faction::Soviet);
    let path = "attrib/sbps/races/german/soldiers/officer_squad/jaeger_officer_squad_mp.rgd";
    let bp = w
        .stats
        .doctrine_unit(path)
        .expect("doctrine blueprint")
        .clone();
    assert_eq!(bp.retail_squad, JAEGER_COMMAND_SQUAD);
    assert_eq!((bp.models, bp.hp_per_model, bp.popcap), (5, 80.0, 8));
    assert_eq!((bp.vision_radius, bp.speed), (42.0, 3.0));
    assert!(
        !bp.weapon.name.to_ascii_lowercase().contains("stg"),
        "{}",
        bp.weapon.name
    );
    assert_ne!(
        bp.display_name,
        w.stats
            .get_for_faction(Faction::Wehrmacht, SquadRole::EliteInfantry)
            .display_name
    );

    let mut w = w;
    let sid = w.spawn_blueprint(0, bp).unwrap();
    let sq = &w.squads[&sid];
    let g43 = sq
        .slot_weapons
        .iter()
        .find(|s| s.weapon.name == "G43 Rifle")
        .expect("three G43s");
    assert_eq!(g43.carriers, JAEGER_COMMAND_G43_CARRIERS);
    assert_eq!(g43.weapon.damage, 16.0);
    assert!(
        sq.has_upgrade(SquadUpgrade::AmbushCamo),
        "spawns with ambush_camou_package"
    );
    let offered = w.squad_available_upgrades(sid);
    assert!(
        !offered.contains(&SquadUpgrade::Panzerschreck),
        "{offered:?}"
    );
    let g = base_tech::commander_grenade(&w.squads[&sid]).expect("rifle grenade");
    assert_eq!(
        g.payload,
        GrenadePayload::RifleGrenade,
        "never the bundle grenade"
    );
}

// ---------------------------------------------------------------------------------------
// 5. Grenade audit
// ---------------------------------------------------------------------------------------

#[test]
fn grenades_use_retail_damage_radius_and_falloff() {
    assert_eq!(GrenadePayload::Blast.blast(), (4.0, 80.0));
    assert_eq!(GrenadePayload::RifleGrenade.blast(), (3.0, 80.0));
    assert_eq!(GrenadePayload::BundleGrenade.blast(), (5.0, 100.0));
    assert_eq!(GrenadePayload::SatchelCharge.blast(), (5.0, 340.0));
    assert_eq!(GrenadePayload::Molotov.blast(), (4.0, 10.0));
    let frag = GrenadePayload::Blast.aoe_profile();
    // Frag bands 1 / 2 / 3 m of 4, damage x1 / 0.75 / 0.25.
    assert_eq!(
        (
            frag.near_frac * 4.0,
            frag.mid_frac * 4.0,
            frag.far_frac * 4.0
        ),
        (1.0, 2.0, 3.0)
    );
    assert_eq!((frag.mid_mult, frag.far_mult), (0.75, 0.25));
    let bundle = GrenadePayload::BundleGrenade.aoe_profile();
    assert!((bundle.mid_frac * 5.0 - 2.1).abs() < 1e-4);
    assert_eq!(bundle.far_mult, 0.3);
    let molotov = GrenadePayload::Molotov.aoe_profile();
    assert_eq!(
        (molotov.near_frac, molotov.mid_mult, molotov.far_mult),
        (1.0, 1.0, 1.0)
    );
}

#[test]
fn grenade_throws_use_retail_wind_up_flight_and_fuse() {
    let mk2 = squad_grenade(Faction::UsForces, SquadRole::LineInfantry).unwrap();
    assert!(
        (mk2.windup_secs - 0.744).abs() < 1e-4,
        "0.125 ready-aim + 0.619 wind-up"
    );
    assert!((mk2.windup_secs) > 0.7 && mk2.windup_secs < 1.3);
    assert!((mk2.fuse_secs - (0.97 + 1.25)).abs() < 1e-4);
    assert_eq!(mk2.range, 20.0);
    let rifle = squad_grenade(Faction::Wehrmacht, SquadRole::LineInfantry).unwrap();
    assert_eq!((rifle.range, rifle.cost_mun), (30.0, 30.0));
    assert!((rifle.windup_secs - 1.625).abs() < 1e-4);
    let satchel = squad_grenade(Faction::Wehrmacht, SquadRole::Pioneer).unwrap();
    assert_eq!((satchel.range, satchel.recharge_secs), (10.0, 30.0));
    assert!((satchel.fuse_secs - (SATCHEL_FLIGHT_SECS + 3.3)).abs() < 1e-4);
    let incendiary = squad_grenade(Faction::Okw, SquadRole::LineInfantry).unwrap();
    assert_eq!(incendiary.cost_mun, 30.0);
    assert!((MOLOTOV_WINDUP_SECS - 1.825).abs() < 1e-4);
}

// ---------------------------------------------------------------------------------------
// 6. Upgrade research times
// ---------------------------------------------------------------------------------------

#[test]
fn squad_upgrades_fit_over_their_retail_time() {
    let cases = [
        (SquadUpgrade::Mg42Lmg, 30.0),
        (SquadUpgrade::Panzerschreck, 30.0),
        (SquadUpgrade::MineSweeper, 10.0),
        (SquadUpgrade::Flamethrower, 20.0),
        (SquadUpgrade::Ptrs, 30.0),
        (SquadUpgrade::Dp28, 40.0),
        (SquadUpgrade::SevenMan, 30.0),
        (SquadUpgrade::Stg44, 45.0),
        (SquadUpgrade::QuadFifty, 30.0),
        (SquadUpgrade::AmbushCamo, 30.0),
        (SquadUpgrade::Bar, 0.0),
        (SquadUpgrade::Bazooka, 0.0),
        (SquadUpgrade::Bren, 0.0),
        (SquadUpgrade::Piat, 0.0),
    ];
    for (up, secs) in cases {
        assert_eq!(squad_upgrade_install_secs(up), secs, "{up:?}");
        assert_eq!(up.install_secs(), secs, "{up:?}");
    }
    assert_eq!(CommanderSquadUpgrade::JaegerG43.install_secs(), 30.0);
    assert_eq!(CommanderSquadUpgrade::ConscriptPtrs.install_secs(), 35.0);
}

// ---------------------------------------------------------------------------------------
// 7. Directional smoke run
// ---------------------------------------------------------------------------------------

fn smoke_slot(w: &mut SimWorld, player: PlayerId) -> u8 {
    let commander = RETAIL_COMMANDERS
        .iter()
        .find(|c| {
            c.faction == w.players[player as usize].faction
                && c.doctrine().iter().any(|r| r.is_smoke_plane_run())
        })
        .expect("a commander with a smoke run");
    w.set_player_retail_commanders(player, [Some(commander.server_id), None, None]);
    w.apply_commands(
        player,
        &[SimCommand::SelectRetailCommander {
            server_id: commander.server_id,
        }],
    );
    w.players[player as usize].command_points = 20;
    commander
        .doctrine()
        .iter()
        .position(|r| r.is_smoke_plane_run())
        .unwrap() as u8
}

#[test]
fn the_directional_command_is_not_a_squad_order() {
    let cmd = SimCommand::UseDirectionalCommanderAbility {
        slot: 0,
        start_x: 0.0,
        start_z: 0.0,
        end_x: 10.0,
        end_z: 0.0,
    };
    assert_eq!(cmd.squad_id(), None);
    assert!(!cmd.replaces_squad_order());
}

#[test]
fn a_smoke_run_needs_no_vision_flies_its_line_and_lays_smoke() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let slot = smoke_slot(&mut w, 0);
    // Deep in fog: nobody of team 0 sees (10, -70).
    assert!(!w.is_point_visible_to_team(0, 10.0, -70.0));
    assert_eq!(
        w.retail_ability_target_block(0, slot, 10.0, -70.0),
        None,
        "smoke runs may target fog"
    );
    let mun0 = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::UseDirectionalCommanderAbility {
            slot,
            start_x: 0.0,
            start_z: -70.0,
            end_x: 20.0,
            end_z: -70.0,
        }],
    );
    assert_eq!(w.active_aircraft.len(), 1, "the plane is in the air");
    assert!(w.players[0].resources.munitions < mun0, "paid");
    let plane = w.active_aircraft[0].clone();
    assert_eq!((plane.end_x, plane.end_z), (20.0, -70.0));
    let smoke0 = w.smoke_clouds.len();
    let mut xs = Vec::new();
    let mut saw_reveal = false;
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
        if let Some(a) = w.active_aircraft.first() {
            xs.push(a.x);
            saw_reveal |= w
                .recon_reveals
                .iter()
                .any(|r| r.team == 0 && (r.radius - SMOKE_PLANE_SIGHT_M).abs() < 0.01);
        }
    }
    assert!(w.active_aircraft.is_empty(), "the plane leaves");
    assert!(xs.windows(2).all(|p| p[1] > p[0]), "flies start -> end");
    assert!(saw_reveal, "the plane sees as it flies");
    let laid: Vec<_> = w.smoke_clouds[smoke0..].to_vec();
    assert_eq!(laid.len(), SMOKE_RUN_DROPS as usize);
    assert!(
        laid.iter()
            .all(|c| (c.z + 70.0).abs() < 0.01 && c.x >= -0.01 && c.x <= 20.01)
    );
    assert!(laid.iter().all(|c| c.radius == SMOKE_RUN_RADIUS_M));
}

#[test]
fn a_smoke_run_still_refuses_an_hq_sector() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let slot = smoke_slot(&mut w, 0);
    let (hx, hz) = (w.players[1].hq_x, w.players[1].hq_z);
    if w.point_in_hq_sector(hx, hz, None) {
        assert_eq!(
            w.retail_ability_target_block(0, slot, hx, hz),
            Some(DoctrineTargetBlock::BaseSector)
        );
        w.apply_commands(
            0,
            &[SimCommand::UseDirectionalCommanderAbility {
                slot,
                start_x: hx,
                start_z: hz - 5.0,
                end_x: hx,
                end_z: hz + 5.0,
            }],
        );
        assert!(w.active_aircraft.is_empty());
    }
}

// ---------------------------------------------------------------------------------------
// 8. Base modules
// ---------------------------------------------------------------------------------------

#[test]
fn us_forces_and_british_bases_lay_their_module_pads() {
    let w = duel(Faction::UsForces, Faction::British);
    let usf: Vec<_> = w
        .base_modules
        .iter()
        .filter(|m| m.owner == 0)
        .map(|m| m.kind)
        .collect();
    assert_eq!(usf, BaseModuleKind::USF.to_vec());
    let brit: Vec<_> = w
        .base_modules
        .iter()
        .filter(|m| m.owner == 1)
        .map(|m| m.kind)
        .collect();
    assert_eq!(brit, BaseModuleKind::BRITISH.to_vec());
    assert!(
        w.base_modules
            .iter()
            .all(|m| m.state == BaseModuleState::Pad)
    );
    let w2 = duel(Faction::Wehrmacht, Faction::Okw);
    assert!(w2.base_modules.is_empty());
}

#[test]
fn a_british_post_builds_itself_on_its_pad_when_researched() {
    let mut w = duel(Faction::British, Faction::Wehrmacht);
    let pad = w
        .base_modules
        .iter()
        .find(|m| m.owner == 0 && m.kind == BaseModuleKind::BritishPlatoonPost)
        .unwrap()
        .clone();
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishPlatoonPost,
        }],
    );
    w.step();
    let m = w.base_modules.iter().find(|m| m.id == pad.id).unwrap();
    assert_eq!(m.state, BaseModuleState::Constructing, "no engineer needed");
    steps(&mut w, 20.0);
    let m = w
        .base_modules
        .iter()
        .find(|m| m.id == pad.id)
        .unwrap()
        .clone();
    assert_eq!(m.state, BaseModuleState::Built);
    let b = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Barracks)
        .expect("post raised");
    assert_eq!((b.x, b.z), (pad.x, pad.z), "on its own pad");
}

#[test]
fn a_destroyed_command_post_is_a_husk_until_engineers_rebuild_it() {
    let mut w = duel(Faction::British, Faction::Wehrmacht);
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishPlatoonPost,
        }],
    );
    steps(&mut w, 20.0);
    let post = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Barracks)
        .unwrap()
        .id;
    w.apply_building_damage(&[(post, 1.0e6)]);
    let husk = w
        .buildings
        .iter()
        .find(|b| b.id == post)
        .expect("the post stays as a husk")
        .clone();
    assert!(husk.hp <= 0.0 && !husk.is_complete());
    w.step();
    let m = w
        .base_modules
        .iter()
        .find(|m| m.kind == BaseModuleKind::BritishPlatoonPost && m.owner == 0)
        .unwrap()
        .clone();
    assert_eq!(m.state, BaseModuleState::Wrecked);
    assert!(!w.base_module_functional(0, BaseModuleKind::BritishPlatoonPost));

    let sapper = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let (bx, bz) = (husk.x, husk.z);
    put(&mut w, sapper, bx + 5.0, bz);
    w.apply_commands(
        0,
        &[SimCommand::RepairBaseModule {
            squad_id: sapper,
            module_id: m.id,
        }],
    );
    for _ in 0..(200 * SIM_TICK_HZ) {
        w.step();
        if w.buildings.iter().any(|b| b.id == post && b.is_complete()) {
            break;
        }
    }
    let b = w.buildings.iter().find(|b| b.id == post).unwrap();
    assert!(
        b.is_complete() && (b.hp - b.max_hp).abs() < 0.5,
        "back at full health"
    );
    w.step();
    assert!(w.base_module_functional(0, BaseModuleKind::BritishPlatoonPost));
}

#[test]
fn a_wrecked_weapon_rack_hands_out_nothing_until_repaired() {
    let mut w = duel(Faction::British, Faction::Wehrmacht);
    w.players[0].unlocked_weapon_racks = true;
    w.step();
    let rack = w
        .base_modules
        .iter()
        .find(|m| m.owner == 0 && m.kind == BaseModuleKind::BritishWeaponRack)
        .unwrap()
        .clone();
    assert_eq!(rack.state, BaseModuleState::Built);
    assert_eq!(rack.max_hp, 600.0, "brit_weapon_rack_bren_lmg_mp hitpoints");
    // BUG-463 (M82): the Bren is taken at the Bren rack itself, not anywhere near the HQ.
    let (hx, hz) = (rack.x, rack.z);
    let bren = |w: &SimWorld| w.british_rack_in_reach(0, SquadUpgrade::Bren, hx, hz);
    assert!(bren(&w));
    w.damage_base_module(rack.id, 10_000.0);
    assert!(!bren(&w));

    let sapper = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, sapper, rack.x + 3.0, rack.z);
    w.apply_commands(
        0,
        &[SimCommand::RepairBaseModule {
            squad_id: sapper,
            module_id: rack.id,
        }],
    );
    steps(&mut w, 2.0);
    assert!(!bren(&w), "half repaired is still wrecked");
    steps(&mut w, 60.0);
    let r = w.base_modules.iter().find(|m| m.id == rack.id).unwrap();
    assert_eq!((r.state, r.hp), (BaseModuleState::Built, 600.0));
    assert!(bren(&w));
}

#[test]
fn us_forces_racks_cannot_be_destroyed() {
    let mut w = duel(Faction::UsForces, Faction::Wehrmacht);
    let rack = w
        .base_modules
        .iter()
        .find(|m| m.owner == 0 && m.kind == BaseModuleKind::UsfWeaponRack)
        .unwrap()
        .clone();
    assert_eq!(rack.max_hp, 0.0);
    w.damage_base_module(rack.id, 10_000.0);
    assert_ne!(
        w.base_modules
            .iter()
            .find(|m| m.id == rack.id)
            .unwrap()
            .state,
        BaseModuleState::Wrecked
    );
}

#[test]
fn british_base_artillery_fires_from_a_standing_platoon_post() {
    let mut w = duel(Faction::British, Faction::Wehrmacht);
    let target = (0.0, 0.0);
    let reveal = ReconReveal {
        team: 0,
        x: 0.0,
        z: 0.0,
        radius: 30.0,
        remaining_secs: 60.0,
    };
    w.recon_reveals.push(reveal);
    w.apply_commands(
        0,
        &[SimCommand::FireBaseArtillery {
            mode: BaseArtilleryMode::HighExplosive,
            x: target.0,
            z: target.1,
        }],
    );
    assert!(
        w.base_rounds_waiting(0) == 0,
        "no Platoon Command Post, no 25-pounders"
    );

    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishPlatoonPost,
        }],
    );
    steps(&mut w, 20.0);
    w.recon_reveals.push(reveal);
    let g0 = w.base_rounds_waiting(0);
    w.apply_commands(
        0,
        &[SimCommand::FireBaseArtillery {
            mode: BaseArtilleryMode::HighExplosive,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert_eq!(w.base_rounds_waiting(0), g0, "a post with no spotter does not fire");

    let section = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    w.squads
        .get_mut(&section)
        .unwrap()
        .installed_upgrades
        .push("tommy_pyrotechnics_supplies".to_string());
    put(&mut w, section, 60.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::FireBaseArtillery {
            mode: BaseArtilleryMode::HighExplosive,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert_eq!(
        w.base_rounds_waiting(0),
        g0,
        "the section's marker reaches 30 m, not 60"
    );
    put(&mut w, section, 20.0, 0.0);
    let mun_before = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::FireBaseArtillery {
            mode: BaseArtilleryMode::HighExplosive,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert_eq!(
        w.base_rounds_waiting(0) - g0,
        4,
        "qf_25lb_coordinated_fire_base_mp: 4 salvos from the Platoon Post"
    );
    assert_eq!(
        w.base_artillery_cooldown(0, BaseArtilleryMode::HighExplosive),
        80.0
    );
    assert!((w.players[0].resources.munitions - (mun_before - 45.0)).abs() < 0.1);
    let g1 = w.base_rounds_waiting(0);
    w.apply_commands(
        0,
        &[SimCommand::FireBaseArtillery {
            mode: BaseArtilleryMode::HighExplosive,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert_eq!(w.base_rounds_waiting(0), g1, "on recharge");
    let (mun, recharge, salvos, _, radius, damage) =
        base_artillery_mission(BaseArtilleryMode::CounterBattery);
    assert_eq!(
        (mun, recharge, salvos, radius, damage),
        (30.0, 90.0, 4, 6.0, 160.0)
    );
    let (he_mun, he_recharge, he_salvos, _, _, _) =
        base_artillery_mission(BaseArtilleryMode::HighExplosive);
    assert_eq!((he_mun, he_recharge, he_salvos), (45.0, 80.0, 4));
}

// ---------------------------------------------------------------------------------------
// 9. Pass-through and fan-out
// ---------------------------------------------------------------------------------------

#[test]
fn moving_friendly_infantry_pass_through_each_other() {
    assert!(friendly_infantry_pass_through(
        (0, true, true),
        (0, true, false)
    ));
    assert!(friendly_infantry_pass_through(
        (0, true, false),
        (0, true, true)
    ));
    assert!(
        !friendly_infantry_pass_through((0, true, false), (0, true, false)),
        "standing squads separate"
    );
    assert!(
        !friendly_infantry_pass_through((0, true, true), (1, true, true)),
        "never through the enemy"
    );
    assert!(
        !friendly_infantry_pass_through((0, true, true), (0, false, true)),
        "vehicles still push"
    );
}

#[test]
fn capture_orders_fan_out_by_squad_id() {
    let slots: Vec<(f32, f32)> = (1..=8)
        .map(|id| fan_out_slot(10.0, -5.0, id, CAPTURE_FAN_RADIUS_M))
        .collect();
    for (i, a) in slots.iter().enumerate() {
        let d = ((a.0 - 10.0).powi(2) + (a.1 + 5.0).powi(2)).sqrt();
        assert!((CAPTURE_FAN_RADIUS_M * 0.6 - 1e-3..=CAPTURE_FAN_RADIUS_M + 1e-3).contains(&d));
        for b in &slots[i + 1..] {
            assert!(
                ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() > 1.0,
                "{a:?} {b:?}"
            );
        }
    }
    assert_eq!(
        fan_out_slot(1.0, 2.0, 7, 4.5),
        fan_out_slot(1.0, 2.0, 7, 4.5),
        "deterministic"
    );
}

#[test]
fn two_squads_sent_to_one_point_do_not_pile_up() {
    let mut w = duel(Faction::UsForces, Faction::Wehrmacht);
    let pt = add_point(&mut w, PointKind::Strategic, -30.0, -30.0, None);
    let pid = w.points[pt].id;
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, a, -60.0, -30.0);
    put(&mut w, b, -60.0, -26.0);
    w.apply_commands(
        0,
        &[
            SimCommand::Capture {
                squad_id: a,
                point_id: pid,
            },
            SimCommand::Capture {
                squad_id: b,
                point_id: pid,
            },
        ],
    );
    let ta = *w.squads[&a].waypoints.last().unwrap();
    let tb = *w.squads[&b].waypoints.last().unwrap();
    assert!(
        ((ta.0 - tb.0).powi(2) + (ta.1 - tb.1).powi(2)).sqrt() > 1.0,
        "{ta:?} {tb:?}"
    );
}

// ---------------------------------------------------------------------------------------
// 11. Shared cleanups
// ---------------------------------------------------------------------------------------

#[test]
fn defense_axis_follows_the_render_yaw_convention() {
    // Render stores `yaw = atan2(dz, dx)` for a line dragged along (dx, dz).
    for (dx, dz) in [
        (1.0f32, 0.0f32),
        (0.0, 1.0),
        (1.0, 1.0),
        (-2.0, 1.0),
        (1.0, -3.0),
    ] {
        let yaw = dz.patan2(dx);
        let (ax, az) = defense_axis(yaw);
        let len = (dx * dx + dz * dz).sqrt();
        assert!(
            (ax - dx / len).abs() < 1e-5 && (az - dz / len).abs() < 1e-5,
            "{dx},{dz}"
        );
        let (nx, nz) = defense_normal(yaw);
        assert!((ax * nx + az * nz).abs() < 1e-6, "normal is perpendicular");
    }
}

#[test]
fn command_points_follow_the_flat_retail_curve() {
    let tuning = match_tuning::MatchTuning::default();
    for cp in [1, 5, 12, 31] {
        assert_eq!(tuning.command_point_cost(cp), tuning.command_point_cost(0));
    }
    assert_eq!(CP_XP_PASSIVE_PER_TICK, 0.3075);
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let xp0 = w.players[0].command_xp;
    let cp0 = w.players[0].command_points;
    w.step();
    let gained =
        w.players[0].command_xp - xp0 + (w.players[0].command_points - cp0) as f32 * 1032.0;
    assert!(gained >= CP_XP_PASSIVE_PER_TICK - 1e-4, "{gained}");
}
