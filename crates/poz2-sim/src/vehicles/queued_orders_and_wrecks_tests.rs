//! Milestone 44 lane A: shift-queued typed orders, wrecks as heavy cover with crush classes
//! and salvage, per-model cover snapping and garrison window switching, Sherman HE/AP,
//! vehicle smoke, Hold Position, automatic mine disarming, and bridges.
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::construction::bridges::{retail_bridge, BRIDGE_RECEIVED_DAMAGE_MULT, RETAIL_BRIDGES};
use crate::construction::mine_sweeping::MINE_DISARM_RANGE_M;
use crate::garrison::garrison_windows::GARRISON_WINDOW_REPOSITION_SECS;
use crate::vehicles::sherman_ammo::{
    SHERMAN_AMMO_RECHARGE_SECS, SHERMAN_AMMO_SWITCH_SECS, SHERMAN_AP_AOE_RADIUS_M,
    SHERMAN_AP_PENETRATION, SHERMAN_HE_AOE_DAMAGE, SHERMAN_HE_AOE_DISTANCE, SHERMAN_HE_AOE_RADIUS_M,
    SHERMAN_HE_GARRISON_DAMAGE_MULT, SHERMAN_HE_NAME, SHERMAN_HE_PENETRATION,
};
use crate::vehicles::vehicle_wrecks::{
    wreck_profile, OKW_SALVAGE_FUEL, OKW_SALVAGE_RANGE_M, OKW_SALVAGE_SECS, RETAIL_WRECKS,
    SALVAGE_RANGE_M, SALVAGE_RATE, SALVAGE_RATE_WEHRMACHT, WRECK_ARMOR, WRECK_COVER_RIM_M, WRECK_HP,
    WRECK_HULL_HALF_LEN_M, WRECK_HULL_HALF_WIDTH_M,
};
use crate::protocol::QueuedOrder;
use poz2_rgd::{RgdFile, RgdValue};

// ---- helpers ------------------------------------------------------------------------

fn live_vfs() -> Option<poz2_vfs::Vfs> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    poz2_vfs::Vfs::mount(&dir, "english").ok()
}

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 4444,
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

fn spawn(w: &mut SimWorld, player: PlayerId, sbps: &str) -> SquadId {
    let id = match roster_unit(sbps) {
        Some(unit) => {
            let bp = w.stats.roster_blueprint(unit);
            w.spawn_blueprint(player, bp).unwrap()
        }
        None => match w.stats.retail_unit_blueprint(sbps).cloned() {
            Some(bp) => w.spawn_blueprint(player, bp).unwrap(),
            None => {
                let role = match sbps {
                    "combat_engineer_squad_mp"
                    | "pioneer_squad_mp"
                    | "rear_echelon_squad_mp"
                    | "assault_pioneer_squad_mp"
                    | "sapper_squad_mp" => SquadRole::Pioneer,
                    _ => SquadRole::LineInfantry,
                };
                w.spawn_squad(player, role).unwrap()
            }
        },
    };
    w.squads.get_mut(&id).unwrap().retail_squad = sbps.to_string();
    id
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

fn hold_fire(w: &mut SimWorld, id: SquadId) {
    w.squads.get_mut(&id).unwrap().hold_fire = true;
}

fn wreck(w: &mut SimWorld, id: u32, sbps: &str, x: f32, z: f32, yaw: f32) {
    w.wrecks.push(TankWreck {
        id,
        faction: Faction::UsForces,
        role: SquadRole::LightTank,
        display_name: sbps.to_string(),
        x,
        z,
        yaw,
        retail_squad: sbps.to_string(),
    });
}

fn has_wreck(w: &SimWorld, id: u32) -> bool {
    w.wrecks.iter().any(|x| x.id == id)
}

fn house(w: &mut SimWorld, id: u32, x: f32, z: f32) {
    w.world_buildings.push(WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: 5.0,
        hp: 1000.0,
        max_hp: 1000.0,
        num_slots: 12,
        num_squad_slots: 1,
        half_w: 4.0,
        half_d: 3.0,
        ..Default::default()
    });
}

fn lay(w: &mut SimWorld, owner: PlayerId, kind: FieldDefenseKind, x: f32, z: f32) -> u32 {
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    w.field_defenses.push(FieldDefense {
        id,
        owner,
        team: w.players[owner as usize].team,
        faction: w.players[owner as usize].faction,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: 40.0,
        max_hp: 40.0,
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
    id
}

// ---- 1. shift-queued typed orders ------------------------------------------------------

#[test]
fn queued_move_capture_move_chain_runs_in_order_and_a_plain_order_clears_it() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, 0.0, -20.0);
    let vp = w
        .points
        .iter()
        .find(|p| p.kind == PointKind::Victory)
        .unwrap();
    let (vp_id, vp_x, vp_z) = (vp.id, vp.x, vp.z);
    let q = |order| SimCommand::QueueOrder {
        squad_id: inf,
        order,
    };
    w.apply_commands(
        0,
        &[
            q(QueuedOrder::Move {
                x: 0.0,
                z: -5.0,
                facing: None,
            }),
            q(QueuedOrder::Capture { point_id: vp_id }),
            q(QueuedOrder::Move {
                x: 12.0,
                z: 30.0,
                facing: None,
            }),
        ],
    );
    // The idle squad started the first move at once; the other two wait in order.
    assert!(w.squads[&inf].target_pos.is_some(), "first order runs now");
    assert_eq!(
        w.queued_order_waypoints(inf),
        vec![(vp_x, vp_z), (12.0, 30.0)]
    );
    let mut captured_at = None;
    for t in 0..(150 * SIM_TICK_HZ) {
        w.step();
        let pt = w.points.iter().find(|p| p.id == vp_id).unwrap();
        if captured_at.is_none() && pt.owner_team == Some(0) {
            captured_at = Some(t);
            let sq = &w.squads[&inf];
            assert!(
                dist_sq(sq.x, sq.z, vp_x, vp_z) < 15.0 * 15.0,
                "captured from the point"
            );
        }
        let sq = &w.squads[&inf];
        if captured_at.is_some()
            && sq.order_queue.is_empty()
            && !SimWorld::squad_has_active_order(sq)
        {
            break;
        }
    }
    assert!(
        captured_at.is_some(),
        "the queued capture ran after the move"
    );
    let sq = &w.squads[&inf];
    assert!(
        dist_sq(sq.x, sq.z, 12.0, 30.0) < 3.0 * 3.0,
        "then the last move ({}, {})",
        sq.x,
        sq.z
    );
    assert!(w.queued_order_waypoints(inf).is_empty());

    // Queue two more, then a plain order replaces the whole plan.
    w.apply_commands(
        0,
        &[
            q(QueuedOrder::Move {
                x: 30.0,
                z: 30.0,
                facing: None,
            }),
            q(QueuedOrder::AttackMove { x: 30.0, z: 0.0 }),
            q(QueuedOrder::ReverseMove { x: 0.0, z: 0.0 }),
        ],
    );
    assert_eq!(w.queued_order_waypoints(inf).len(), 2);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: inf,
            x: -10.0,
            z: 0.0,
            facing: None,
        }],
    );
    assert!(
        w.squads[&inf].order_queue.is_empty(),
        "a plain order clears the queue"
    );
    assert!(w.queued_order_waypoints(inf).is_empty());
}

#[test]
fn queued_orders_wait_for_a_salvage_and_survive_a_snapshot() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = spawn(&mut w, 0, "combat_engineer_squad_mp");
    put(&mut w, eng, 0.0, -50.0);
    wreck(&mut w, 9100, "m4a3_sherman_squad_mp", 0.0, -42.0, 0.0);
    w.apply_commands(
        0,
        &[
            SimCommand::QueueOrder {
                squad_id: eng,
                order: QueuedOrder::SalvageWreck { wreck_id: 9100 },
            },
            SimCommand::QueueOrder {
                squad_id: eng,
                order: QueuedOrder::Move {
                    x: 20.0,
                    z: -50.0,
                    facing: None,
                },
            },
        ],
    );
    assert_eq!(w.queued_order_waypoints(eng), vec![(20.0, -50.0)]);
    steps(&mut w, 8.0);
    assert!(w.salvage_progress(eng).is_some(), "salvaging");
    assert_eq!(
        w.squads[&eng].order_queue.len(),
        1,
        "the move waits for the salvage"
    );
    let back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.state_hash(), w.state_hash());
    assert_eq!(back.queued_order_waypoints(eng), vec![(20.0, -50.0)]);
    assert_eq!(back.salvage_progress(eng), w.salvage_progress(eng));
}

// ---- 2. wrecks: cover, crush, salvage ---------------------------------------------------

#[test]
fn a_wreck_is_directional_heavy_cover_beside_its_hull() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    // Hull along z at (0, -40): its east side at x = +1.52.
    wreck(&mut w, 9001, "m4a3_sherman_squad_mp", 0.0, -40.0, 0.0);
    assert_eq!(
        w.cover_at(3.0, -40.0),
        CoverLevel::Heavy,
        "green beside the hull"
    );
    assert_eq!(
        w.cover_at(1.52 + WRECK_COVER_RIM_M + 1.0, -40.0),
        CoverLevel::Open,
        "open past the rim"
    );
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, 3.0, -40.0);
    let models = w.squads[&inf].models as usize;
    w.squads.get_mut(&inf).unwrap().slot_offsets = vec![(0.0, 0.0); models];
    let sq = w.squads[&inf].clone();
    let (from_west, _) = w.effective_cover_against(&sq, -30.0, -40.0);
    assert_eq!(from_west, CoverLevel::Heavy, "the hull stands between");
    let (from_east, _) = w.effective_cover_against(&sq, 30.0, -40.0);
    assert_ne!(from_east, CoverLevel::Heavy, "flanked from the open side");
    // Without the hull the same spot is open.
    w.wrecks.clear();
    let (none, _) = w.effective_cover_against(&sq, -30.0, -40.0);
    assert_eq!(none, CoverLevel::Open);
}

#[test]
fn wreck_crush_classes_follow_the_retail_hulls() {
    assert_eq!(wreck_profile("is-2_mp", "IS-2").crush, CrushTier::Heavy);
    assert_eq!(
        wreck_profile("m4a3_sherman_squad_mp", "M4A3 Sherman").crush,
        CrushTier::Medium
    );
    assert_eq!(
        wreck_profile("m3a1_scout_car_squad_mp", "M3A1").crush,
        CrushTier::Light
    );

    // A Sherman (medium crusher) cannot drive through an IS-2 hull; a Tiger crushes it.
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let sherman = spawn(&mut w, 0, "m4a3_sherman_squad_mp");
    hold_fire(&mut w, sherman);
    wreck(&mut w, 9002, "is-2_mp", 0.0, -40.0, 0.0);
    put(&mut w, sherman, -20.0, -40.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: sherman,
            x: 20.0,
            z: -40.0,
            facing: None,
        }],
    );
    for _ in 0..(12 * SIM_TICK_HZ) {
        w.step();
        let s = &w.squads[&sherman];
        let inside =
            s.x.abs() < WRECK_HULL_HALF_WIDTH_M && (s.z + 40.0).abs() < WRECK_HULL_HALF_LEN_M;
        assert!(
            !inside,
            "the Sherman never enters the IS-2 hull ({}, {})",
            s.x, s.z
        );
    }
    assert!(
        has_wreck(&w, 9002),
        "a medium crusher leaves a heavy hull standing"
    );

    let tiger = spawn(&mut w, 1, "tiger_squad_mp");
    hold_fire(&mut w, tiger);
    w.squads.get_mut(&sherman).unwrap().models = 0;
    w.squads.remove(&sherman);
    put(&mut w, tiger, 0.0, -60.0);
    w.apply_commands(
        1,
        &[SimCommand::Move {
            squad_id: tiger,
            x: 0.0,
            z: -20.0,
            facing: None,
        }],
    );
    let mut crushed = false;
    for _ in 0..(15 * SIM_TICK_HZ) {
        w.step();
        if w.last_crushed_wrecks.iter().any(|x| x.id == 9002) {
            crushed = true;
            break;
        }
    }
    assert!(
        crushed && !has_wreck(&w, 9002),
        "the Tiger crushes the IS-2 hull"
    );
    let words: Vec<&str> = w.tickers.iter().map(|t| t.text.as_str()).collect();
    assert!(
        !words.iter().any(|t| t.contains("CRUSHED")),
        "it is heard and seen, not read: {words:?}"
    );

    // A light scout car is held outside a Sherman hull.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let car = spawn(&mut w, 0, "m3a1_scout_car_squad_mp");
    hold_fire(&mut w, car);
    wreck(
        &mut w,
        9003,
        "m4a3_sherman_squad_mp",
        0.0,
        -40.0,
        std::f32::consts::FRAC_PI_2,
    );
    put(&mut w, car, 0.0, -60.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: car,
            x: 0.0,
            z: -20.0,
            facing: None,
        }],
    );
    for _ in 0..(10 * SIM_TICK_HZ) {
        w.step();
        let s = &w.squads[&car];
        // Hull along x now: half-width along z.
        let inside =
            s.x.abs() < WRECK_HULL_HALF_LEN_M && (s.z + 40.0).abs() < WRECK_HULL_HALF_WIDTH_M;
        assert!(
            !inside,
            "the scout car never enters the Sherman hull ({}, {})",
            s.x, s.z
        );
    }
    assert!(has_wreck(&w, 9003));
}

/// The card of a clicked wreck: name, army and health, full before the first blast, worn
/// after it, the same in a loaded game, and gone with the hull.
#[test]
fn a_wreck_card_reads_its_name_and_health() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    wreck(&mut w, 9005, "m4a3_sherman_squad_mp", 0.0, -40.0, 0.0);
    let hull = w.wrecks.iter().find(|x| x.id == 9005).unwrap().clone();
    let card = w.wreck_card(9005).expect("a card");
    assert_eq!((card.id, card.hp, card.max_hp), (9005, 270.0, 270.0));
    assert_eq!((card.faction, card.role), (hull.faction, hull.role));
    assert_eq!(card.retail_squad, "m4a3_sherman_squad_mp");
    assert!(!card.name.is_empty());

    w.damage_wrecks_near(0.0, -40.0, 3.0, 160.0, false);
    let worn = w.wreck_card(9005).unwrap();
    assert_eq!((worn.hp, worn.max_hp), (110.0, 270.0));
    let back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.wreck_card(9005), Some(worn));

    // A hull saved without a display name still reads as something.
    w.wrecks.iter_mut().find(|x| x.id == 9005).unwrap().display_name.clear();
    assert_eq!(w.wreck_card(9005).unwrap().name, "m4a3 sherman squad");

    w.damage_wrecks_near(0.0, -40.0, 3.0, 160.0, false);
    assert_eq!(w.wreck_card(9005), None);
}

/// A tank shot dead in play leaves a hull whose card names the tank.
#[test]
fn a_tank_killed_in_play_leaves_a_named_wreck_with_health() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let tank = spawn(&mut w, 0, "m4a3_sherman_squad_mp");
    put(&mut w, tank, 0.0, -40.0);
    let name = w.squads[&tank].display_name.clone();
    w.squads.get_mut(&tank).unwrap().models = 0;
    w.cleanup_dead_squads(vec![tank]);
    let id = w.wrecks.first().expect("a hull").id;
    let card = w.wreck_card(id).unwrap();
    assert_eq!(card.name, name);
    assert!(card.max_hp > 0.0 && card.hp == card.max_hp);
}

#[test]
fn heavy_blasts_break_a_wreck_and_light_ones_bounce_off() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    wreck(&mut w, 9004, "m4a3_sherman_squad_mp", 0.0, -40.0, 0.0);
    assert_eq!(w.wreck_hp(9004), Some((270.0, 270.0)));
    w.damage_wrecks_near(0.0, -40.0, 3.0, 60.0, false);
    assert_eq!(
        w.wreck_hp(9004),
        Some((270.0, 270.0)),
        "a grenade bounces off armor 67"
    );
    w.damage_wrecks_near(0.0, -40.0, 3.0, 160.0, false);
    assert_eq!(w.wreck_hp(9004), Some((110.0, 270.0)));
    w.damage_wrecks_near(0.0, -40.0, 3.0, 160.0, false);
    assert!(!has_wreck(&w, 9004), "the second shell breaks it");
    assert!(
        w.last_crushed_wrecks.iter().any(|x| x.id == 9004),
        "the renderer sees it go"
    );
}

/// Step until wreck `id` is gone; returns the resources jump of that tick.
fn salvage_until_gone(
    w: &mut SimWorld,
    player: usize,
    id: u32,
    max_secs: f32,
) -> Option<(f32, f32, f32)> {
    for t in 0..(max_secs * SIM_TICK_HZ as f32) as u32 {
        let r0 = w.players[player].resources.clone();
        w.step();
        if !has_wreck(w, id) {
            let r1 = &w.players[player].resources;
            return Some((
                t as f32 * SIM_DT,
                r1.fuel - r0.fuel,
                r1.munitions - r0.munitions,
            ));
        }
    }
    None
}

#[test]
fn engineers_salvage_a_sherman_hull_for_its_retail_fuel_and_munitions() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = spawn(&mut w, 0, "combat_engineer_squad_mp");
    assert!(w.can_salvage_wrecks(eng));
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    assert!(!w.can_salvage_wrecks(inf), "riflemen cannot salvage");
    put(&mut w, eng, 0.0, -55.0);
    wreck(&mut w, 9005, "m4a3_sherman_squad_mp", 0.0, -40.0, 0.0);
    let xp0 = w.squads[&eng].vet_xp;
    w.apply_commands(
        0,
        &[SimCommand::SalvageWreck {
            squad_id: eng,
            wreck_id: 9005,
        }],
    );
    let (secs, fuel, mun) = salvage_until_gone(&mut w, 0, 9005, 90.0).expect("salvaged");
    // 50 s at salvage_rate 1.0 after the walk.
    assert!((50.0..70.0).contains(&secs), "took {secs} s");
    assert!((fuel - 20.0).abs() < 0.5, "+20 fuel ({fuel})");
    assert!((mun - 25.0).abs() < 0.5, "+25 munitions ({mun})");
    assert!(w.squads[&eng].vet_xp > xp0, "salvage earns experience");
    assert!(w.salvage_progress(eng).is_none());

    // OKW Volksgrenadiers: pioneer_volks_salvage, 10 s for 5 fuel.
    let mut w = world(Faction::Okw, Faction::Soviet);
    let volks = spawn(&mut w, 0, "volksgrenadier_squad_mp");
    assert!(w.can_salvage_wrecks(volks));
    put(&mut w, volks, 3.5, -40.0);
    wreck(&mut w, 9006, "t_34_76_squad_mp", 0.0, -40.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::SalvageWreck {
            squad_id: volks,
            wreck_id: 9006,
        }],
    );
    let (secs, fuel, mun) = salvage_until_gone(&mut w, 0, 9006, 20.0).expect("salvaged");
    assert!((secs - OKW_SALVAGE_SECS).abs() < 0.3, "took {secs} s");
    assert!(
        (fuel - 5.0).abs() < 0.3 && mun.abs() < 0.3,
        "+5 fuel ({fuel}, {mun})"
    );

    // A new plain order stops a salvage.
    let mut w = world(Faction::Okw, Faction::Soviet);
    let volks = spawn(&mut w, 0, "volksgrenadier_squad_mp");
    put(&mut w, volks, 3.5, -40.0);
    wreck(&mut w, 9007, "t_34_76_squad_mp", 0.0, -40.0, 0.0);
    w.apply_commands(
        0,
        &[SimCommand::SalvageWreck {
            squad_id: volks,
            wreck_id: 9007,
        }],
    );
    steps(&mut w, 3.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: volks,
            x: 20.0,
            z: -40.0,
            facing: None,
        }],
    );
    assert!(w.salvage_progress(volks).is_none());
    steps(&mut w, 12.0);
    assert!(has_wreck(&w, 9007));
}

// ---- 3. cover snapping, garrison windows ------------------------------------------------

#[test]
fn soldiers_beside_a_wreck_snap_against_the_hull_and_look_over_it() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    wreck(&mut w, 9010, "m4a3_sherman_squad_mp", 0.0, -40.0, 0.0);
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, 3.2, -40.0);
    steps(&mut w, 1.0);
    let sq = w.squads[&inf].clone();
    let snapped = w.cover_snapped_model_offsets(inf);
    assert_eq!(snapped.len(), sq.models as usize, "one slot per soldier");
    let mut hugging = 0;
    for &(ox, oz, yaw) in &snapped {
        let (x, z) = (sq.x + ox, sq.z + oz);
        assert!(
            !(x.abs() < WRECK_HULL_HALF_WIDTH_M && (z + 40.0).abs() < WRECK_HULL_HALF_LEN_M),
            "not inside the hull"
        );
        if (x - (WRECK_HULL_HALF_WIDTH_M + COVER_HUG_GAP_M)).abs() < 0.05 {
            hugging += 1;
            // Looking west across the hull.
            assert!(yaw.psin() < -0.9, "faces over the hull (yaw {yaw})");
        }
    }
    assert!(
        hugging >= 2,
        "the men beside the hull press against it ({snapped:?})"
    );
    // A moving squad gets no snapped slots.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: inf,
            x: 30.0,
            z: -40.0,
            facing: None,
        }],
    );
    w.step();
    assert!(w.cover_snapped_model_offsets(inf).is_empty());
}

#[test]
fn a_garrisoned_hmg_takes_two_seconds_to_switch_to_a_window_on_another_wall() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    house(&mut w, 9200, 0.0, -60.0);
    let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
    put(&mut w, mg, 0.0, -60.0);
    w.apply_commands(
        0,
        &[SimCommand::Garrison {
            squad_id: mg,
            building_id: 9200,
        }],
    );
    assert_eq!(w.squads[&mg].garrisoned_in, Some(9200));
    let east = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, east, 22.0, -60.0);
    hold_fire(&mut w, east);
    steps(&mut w, 1.0);
    let (yaw, moving) = w.garrison_weapon_window(mg).expect("aimed");
    assert!(!moving && yaw.psin() > 0.9, "east window first ({yaw})");
    // The east threat goes; a west one shows up.
    w.squads.get_mut(&east).unwrap().models = 0;
    w.squads.remove(&east);
    let west = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, west, -22.0, -60.0);
    hold_fire(&mut w, west);
    w.step();
    let (_, moving) = w.garrison_weapon_window(mg).unwrap();
    assert!(moving, "carrying the gun to the west wall");
    assert!(
        w.squads[&mg].shot_cooldown > GARRISON_WINDOW_REPOSITION_SECS - 0.3,
        "no shots meanwhile"
    );
    steps(&mut w, GARRISON_WINDOW_REPOSITION_SECS - 0.5);
    assert!(
        w.garrison_weapon_window(mg).unwrap().1,
        "still moving at 1.5 s"
    );
    steps(&mut w, 0.75);
    let (yaw, moving) = w.garrison_weapon_window(mg).unwrap();
    assert!(
        !moving && yaw.psin() < -0.9,
        "set up at the west window ({yaw})"
    );

    // Leaving with a click south walks out of a south door.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: mg,
            x: 0.0,
            z: -90.0,
            facing: None,
        }],
    );
    assert!(w.squads[&mg].garrisoned_in.is_none());
    assert!(
        w.squads[&mg].z < -60.0,
        "out the south door ({})",
        w.squads[&mg].z
    );
}

// ---- 4. vehicles --------------------------------------------------------------------

#[test]
fn the_sherman_switches_between_ap_and_he_with_a_six_second_gun_downtime() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let sherman = spawn(&mut w, 0, "m4a3_sherman_squad_mp");
    put(&mut w, sherman, 0.0, -40.0);
    assert!(w.has_sherman_ammo_switch(sherman));
    let ap = w.squads[&sherman].weapon.clone();
    assert_eq!(w.sherman_ammo(sherman), Some((false, 0.0, 0.0)));
    w.apply_commands(0, &[SimCommand::ToggleShermanAmmo { squad_id: sherman }]);
    let he = w.squads[&sherman].weapon.clone();
    assert_eq!(he.name, SHERMAN_HE_NAME);
    assert_eq!((he.pen_near, he.pen_mid, he.pen_far), (25.0, 25.0, 25.0));
    assert_eq!(he.aoe_radius, SHERMAN_HE_AOE_RADIUS_M);
    assert!(he.aoe_radius > ap.aoe_radius.max(SHERMAN_AP_AOE_RADIUS_M) - 1e-3);
    assert_eq!(he.damage, ap.damage, "160 either way");
    assert!(w.squads[&sherman].shot_cooldown >= SHERMAN_AMMO_SWITCH_SECS - 1e-3);
    // The switch cannot be spammed.
    w.apply_commands(0, &[SimCommand::ToggleShermanAmmo { squad_id: sherman }]);
    assert_eq!(
        w.squads[&sherman].weapon.name, SHERMAN_HE_NAME,
        "recharging"
    );
    steps(&mut w, 3.0);
    assert!(
        w.squads[&sherman].shot_cooldown > 2.5,
        "gun still down at 3 s"
    );
    steps(&mut w, SHERMAN_AMMO_RECHARGE_SECS - 2.5);
    let (he_on, switch, recharge) = w.sherman_ammo(sherman).unwrap();
    assert!(he_on && switch == 0.0 && recharge == 0.0);
    w.apply_commands(0, &[SimCommand::ToggleShermanAmmo { squad_id: sherman }]);
    let back = &w.squads[&sherman].weapon;
    assert_eq!(back.pen_near, ap.pen_near, "AP back");
    assert_eq!(back.name, ap.name);
    // Other tanks have no switch.
    let p4 = spawn(&mut w, 1, "panzer_iv_squad_mp");
    let w0 = w.squads[&p4].weapon.clone();
    w.apply_commands(1, &[SimCommand::ToggleShermanAmmo { squad_id: p4 }]);
    assert_eq!(w.squads[&p4].weapon.name, w0.name);
}

#[test]
fn vehicle_smoke_fires_the_cards_own_discharger_at_its_retail_price() {
    let mut w = world(Faction::Okw, Faction::Soviet);
    let puma = spawn(&mut w, 0, "armored_car_sdkfz_234_squad_mp");
    put(&mut w, puma, 0.0, -40.0);
    let mun = w.players[0].resources.munitions;
    let clouds = w.smoke_clouds.len();
    w.apply_commands(0, &[SimCommand::PopVehicleSmoke { squad_id: puma }]);
    assert_eq!(
        w.smoke_clouds.len(),
        clouds + 1,
        "puma_smoke_screen pops smoke"
    );
    assert!(
        (mun - w.players[0].resources.munitions - 30.0).abs() < 0.01,
        "30 munitions"
    );
    w.apply_commands(0, &[SimCommand::PopVehicleSmoke { squad_id: puma }]);
    assert_eq!(w.smoke_clouds.len(), clouds + 1, "38 s recharge");
    // A tank with no smoke on its card pops none.
    let t34 = {
        let mut w2 = world(Faction::Soviet, Faction::Wehrmacht);
        let t = spawn(&mut w2, 0, "t_34_76_squad_mp");
        let c = w2.smoke_clouds.len();
        w2.apply_commands(0, &[SimCommand::PopVehicleSmoke { squad_id: t }]);
        w2.smoke_clouds.len() - c
    };
    assert_eq!(t34, 0);
}

#[test]
fn prioritize_vehicles_and_hold_position_toggle_cleanly() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let at = w.spawn_squad(0, SquadRole::AtGun).unwrap();
    let before = w.squads[&at].prioritize_vehicles;
    w.apply_commands(0, &[SimCommand::TogglePrioritizeVehicles { squad_id: at }]);
    assert_ne!(w.squads[&at].prioritize_vehicles, before);
    w.apply_commands(0, &[SimCommand::TogglePrioritizeVehicles { squad_id: at }]);
    assert_eq!(w.squads[&at].prioritize_vehicles, before);

    // Hold Position: the squad stops and will not chase a target out of range.
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, 0.0, -40.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, foe, 0.0, 30.0);
    hold_fire(&mut w, foe);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: inf,
            x: 0.0,
            z: -60.0,
            facing: None,
        }],
    );
    w.apply_commands(0, &[SimCommand::ToggleHoldPosition { squad_id: inf }]);
    assert!(w.is_holding_position(inf));
    assert!(
        w.squads[&inf].target_pos.is_none(),
        "holding stops the move"
    );
    let h0 = w.state_hash();
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: inf,
            target_id: foe,
        }],
    );
    let (x0, z0) = (w.squads[&inf].x, w.squads[&inf].z);
    steps(&mut w, 3.0);
    let s = &w.squads[&inf];
    assert!(
        dist_sq(s.x, s.z, x0, z0) < 0.5 * 0.5,
        "did not chase ({}, {})",
        s.x,
        s.z
    );
    // A move order still moves it; toggling again frees it.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: inf,
            x: 10.0,
            z: -40.0,
            facing: None,
        }],
    );
    steps(&mut w, 4.0);
    assert!(w.squads[&inf].x > 5.0, "moves when told to");
    w.apply_commands(0, &[SimCommand::ToggleHoldPosition { squad_id: inf }]);
    assert!(!w.is_holding_position(inf));
    assert_ne!(h0, w.state_hash());
}

#[test]
fn a_standing_sweeper_disarms_a_mine_over_two_seconds_without_a_blast() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, 0.0, 40.0);
    w.squads.get_mut(&eng).unwrap().has_minesweeper = true;
    let mine = lay(&mut w, 1, FieldDefenseKind::TellerMine, 5.0, 40.0);
    let far = lay(
        &mut w,
        1,
        FieldDefenseKind::LandMine,
        0.0,
        40.0 + MINE_DISARM_RANGE_M + 2.0,
    );
    let xp0 = w.squads[&eng].vet_xp;
    let mut blasts = 0;
    for _ in 0..(SIM_TICK_HZ * 3 / 2) {
        w.step();
        blasts += w.last_explosions.len();
    }
    let alive = |w: &SimWorld, id| w.field_defenses.iter().any(|d| d.id == id && !d.destroyed);
    assert!(alive(&w, mine), "not instant: still disarming at 1.5 s");
    for _ in 0..(SIM_TICK_HZ * 3 / 4) {
        w.step();
        blasts += w.last_explosions.len();
    }
    assert!(!alive(&w, mine), "retail `defuse_seconds` 2: disarmed by 2.25 s");
    assert_eq!(blasts, 0, "no detonation");
    assert!(w.squads[&eng].vet_xp > xp0, "small experience");
    assert!(alive(&w, far), "out of disarm reach");

    // A sweeper driving fast past a mine does not disarm it.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, 0.0, 40.0);
    w.squads.get_mut(&eng).unwrap().has_minesweeper = true;
    let mine = lay(&mut w, 1, FieldDefenseKind::LandMine, 3.0, 40.0);
    for _ in 0..(3 * SIM_TICK_HZ) {
        w.squads.get_mut(&eng).unwrap().cur_speed = 4.0;
        w.step();
    }
    assert!(alive(&w, mine), "moving too fast to disarm");
}

// ---- 5. bridges ---------------------------------------------------------------------

#[test]
fn retail_bridges_come_from_scenario_props() {
    assert_eq!(
        retail_bridge("environment\\art_ambient\\bridges\\bridge_25_01").map(|b| b.3),
        Some(1200.0)
    );
    assert_eq!(
        retail_bridge("bridge_25_01_rebuilt").map(|b| b.2),
        Some(15.0)
    );
    assert!(retail_bridge("bridge_25_01_wrecked").is_none());
    assert!(retail_bridge("bridge_moltke_railings").is_none());
    let ent = poz2_map::PlacedEntity {
        id: 77,
        ebp_name: "environment\\art_ambient\\bridges\\foot_bridge_25_01".into(),
        // BUG-179: the deck runs along the prop's local x (every retail bridge on the 44
        // ranked maps spans its river that way), not its local z.
        basis_x: [1.0, 0.0, 0.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [0.0, 0.0, 1.0],
        pos: [10.0, 0.0, -30.0],
    };
    let b = crate::construction::bridges::gather_map_bridges(&[ent]);
    assert_eq!(b.len(), 1);
    assert_eq!(
        (b[0].x, b[0].z, b[0].hp, b[0].half_len),
        (10.0, -30.0, 500.0, 15.0)
    );
    assert!(
        (b[0].yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
        "span along +x"
    );
    assert!(b[0].contains(22.0, -30.0) && !b[0].contains(10.0, -27.0));
}

#[test]
fn a_bridge_collapses_closing_its_span_and_engineers_rebuild_it() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.add_bridge(0.0, -40.0, std::f32::consts::FRAC_PI_2, 15.0, 5.0, 1200.0);
    assert!(!w.nav.is_blocked_world(0.0, -40.0));
    let victim = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, victim, 4.0, -40.0);
    // One 1000-damage blast takes 200 (x0.2); small ones do nothing.
    w.damage_bridges_near(0.0, -40.0, 4.0, 1000.0);
    assert_eq!(w.bridge_state(id), Some((1000.0, 1200.0, false)));
    w.m44_blast(0.0, -40.0, 4.0, 40.0, false);
    assert_eq!(
        w.bridge_state(id),
        Some((1000.0, 1200.0, false)),
        "a grenade does not hurt it"
    );
    w.m44_blast(0.0, -40.0, 4.0, 5000.0, false);
    let (hp, _, down) = w.bridge_state(id).unwrap();
    assert!(down && hp == 0.0, "collapsed");
    assert!(
        !w.squads.contains_key(&victim),
        "the squad on the span fell"
    );
    for x in [-12.0, 0.0, 12.0] {
        assert!(w.nav.is_blocked_world(x, -40.0), "span closed at x={x}");
    }
    assert!(!w.nav.is_blocked_world(25.0, -40.0), "the banks stay open");

    // Riflemen cannot repair it; engineers can, from the nearer bank.
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    w.apply_commands(
        0,
        &[SimCommand::RepairBridge {
            squad_id: inf,
            bridge_id: id,
        }],
    );
    assert!(!w.m44.bridge_repairs.contains_key(&inf));
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    put(&mut w, eng, 30.0, -44.0);
    // A short repair for the test: 100 hp at 2.5 hp per man per second.
    w.bridges.iter_mut().find(|b| b.id == id).unwrap().max_hp = 100.0;
    w.apply_commands(
        0,
        &[SimCommand::RepairBridge {
            squad_id: eng,
            bridge_id: id,
        }],
    );
    assert!(w.m44.bridge_repairs.contains_key(&eng));
    steps(&mut w, 25.0);
    let (hp, max, down) = w.bridge_state(id).unwrap();
    assert!(!down && hp == max, "rebuilt ({hp}/{max})");
    for x in [-12.0, 0.0, 12.0] {
        assert!(
            !w.nav.is_blocked_world(x, -40.0),
            "span open again at x={x}"
        );
    }
    let e = &w.squads[&eng];
    assert!(e.x > 10.0, "repaired from the east bank ({}, {})", e.x, e.z);
}

#[test]
fn bridges_and_m44_state_survive_a_snapshot_and_change_the_hash() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let id = w.add_bridge(0.0, -40.0, 0.0, 10.0, 5.0, 1200.0);
    let sherman = spawn(&mut w, 0, "m4a3_sherman_squad_mp");
    put(&mut w, sherman, 20.0, -40.0);
    let h0 = w.state_hash();
    w.damage_bridges_near(0.0, -40.0, 2.0, 500.0);
    let h1 = w.state_hash();
    assert_ne!(h0, h1, "bridge health is hashed");
    w.apply_commands(0, &[SimCommand::ToggleShermanAmmo { squad_id: sherman }]);
    assert_ne!(h1, w.state_hash(), "the shell switch is hashed");
    wreck(&mut w, 9300, "m4a3_sherman_squad_mp", 40.0, -40.0, 0.0);
    w.damage_wrecks_near(40.0, -40.0, 2.0, 160.0, false);
    let mut back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.state_hash(), w.state_hash());
    assert_eq!(back.bridge_state(id), w.bridge_state(id));
    assert_eq!(back.sherman_ammo(sherman), w.sherman_ammo(sherman));
    assert_eq!(back.wreck_hp(9300), Some((110.0, 270.0)));
    w.step();
    back.step();
    assert_eq!(back.state_hash(), w.state_hash(), "lockstep after restore");
}

// ---- live retail values ---------------------------------------------------------------

fn read(vfs: &poz2_vfs::Vfs, path: &str) -> RgdFile {
    RgdFile::parse(&vfs.read(path).unwrap_or_else(|_| panic!("{path}")))
        .unwrap_or_else(|_| panic!("{path}"))
}

fn f(rgd: &RgdFile, path: &[&str]) -> f32 {
    rgd.root
        .get_path(path)
        .and_then(RgdValue::as_f32)
        .unwrap_or_else(|| panic!("{path:?}"))
}

fn find(vfs: &poz2_vfs::Vfs, prefix: &str, stem: &str) -> String {
    let suffix = format!("/{stem}.rgd");
    vfs.iter()
        .find(|e| e.vfs_path.starts_with(prefix) && e.vfs_path.ends_with(&suffix))
        .unwrap_or_else(|| panic!("{stem}"))
        .vfs_path
        .clone()
}

/// First `name` value anywhere under `t` (depth first).
fn deep(t: &poz2_rgd::RgdTable, name: &str) -> Option<f32> {
    let key = poz2_rgd::rgd_key_hash(name);
    for e in &t.entries {
        if e.key_hash == key
            && let Some(v) = e.value.as_f32()
        {
            return Some(v);
        }
        if let Some(c) = e.value.as_table()
            && let Some(v) = deep(c, name)
        {
            return Some(v);
        }
    }
    None
}

#[test]
fn live_wreck_hulls_and_salvage_abilities_match() {
    let Some(vfs) = live_vfs() else {
        eprintln!("no CoH2 install: skipping");
        return;
    };
    let sherman = read(
        &vfs,
        "attrib/ebps/environment/art_ambient/objects/vehicles/wrecked_vehicles/wrecked_m4a3_sherman.rgd",
    );
    assert_eq!(f(&sherman, &["health_ext", "hitpoints"]), WRECK_HP);
    assert_eq!(f(&sherman, &["health_ext", "armor"]), WRECK_ARMOR);
    assert_eq!(
        sherman
            .root
            .get_path(&["obj_cover_ext", "cover_type"])
            .and_then(RgdValue::as_str),
        Some("tp_heavy")
    );
    assert_eq!(
        sherman
            .root
            .get_path(&["obj_cover_ext", "is_cover_directional"])
            .and_then(RgdValue::as_bool),
        Some(true)
    );
    for (vehicle, hull, fuel, mun, secs, hp, crush) in RETAIL_WRECKS.iter().copied() {
        let v = read(&vfs, &find(&vfs, "attrib/ebps/races/", vehicle));
        // Retail names the hull either in wreck_entity or in the wreck table's default row.
        let named = v
            .root
            .get_path(&["health_ext", "wreck_entity"])
            .and_then(RgdValue::as_str)
            .filter(|s| !s.is_empty());
        let table = v
            .root
            .get_path(&[
                "health_ext",
                "wreck_entity_option",
                "wreck_entities",
                "default",
            ])
            .and_then(RgdValue::as_str);
        assert_eq!(named.or(table), Some(hull), "{vehicle}");
        let wr = read(&vfs, &find(&vfs, "attrib/ebps/", hull));
        assert_eq!(
            f(&wr, &["cost_ext", "time_cost", "cost", "fuel"]),
            fuel,
            "{hull}"
        );
        assert_eq!(
            f(&wr, &["cost_ext", "time_cost", "cost", "munition"]),
            mun,
            "{hull}"
        );
        assert_eq!(
            f(&wr, &["cost_ext", "time_cost", "time_seconds"]),
            secs,
            "{hull}"
        );
        assert_eq!(f(&wr, &["health_ext", "hitpoints"]), hp, "{hull}");
        let flag = |k: &str| {
            wr.root
                .get_path(&["impass_ext", k])
                .and_then(RgdValue::as_bool)
                .unwrap_or(false)
        };
        let tier = match (
            flag("light_crush"),
            flag("medium_crush"),
            flag("heavy_crush"),
        ) {
            (false, _, _) => CrushTier::Light,
            (true, false, _) => CrushTier::Medium,
            (true, true, false) => CrushTier::Heavy,
            (true, true, true) => CrushTier::Uncrushable,
        };
        assert_eq!(tier, crush, "{hull}");
    }
    let okw = read(
        &vfs,
        "attrib/abilities/west_german/modal_ability/pioneer_volks_salvage.rgd",
    );
    assert_eq!(f(&okw, &["ability_bag", "range"]), OKW_SALVAGE_RANGE_M);
    assert_eq!(deep(&okw.root, "delay"), Some(OKW_SALVAGE_SECS));
    let wreck_row = okw
        .root
        .get_path(&["ability_bag", "action_list", "start_target_actions"])
        .and_then(RgdValue::as_table)
        .expect("actions");
    let mut fuels = Vec::new();
    fn fuels_of(t: &poz2_rgd::RgdTable, out: &mut Vec<f32>) {
        let key = poz2_rgd::rgd_key_hash("fuel");
        for e in &t.entries {
            if e.key_hash == key
                && let Some(v) = e.value.as_f32()
            {
                out.push(v);
            }
            if let Some(c) = e.value.as_table() {
                fuels_of(c, out);
            }
        }
    }
    fuels_of(wreck_row, &mut fuels);
    assert!(fuels.contains(&OKW_SALVAGE_FUEL), "{fuels:?}");
    for (path, rate) in [
        (
            "attrib/abilities/soviet/modal_ability/salvage_ability/engineer_salvage_wreck.rgd",
            SALVAGE_RATE,
        ),
        (
            "attrib/abilities/british/modal_ability/salvage_ability/sapper_salvage_wreck.rgd",
            SALVAGE_RATE,
        ),
        (
            "attrib/abilities/german/modal_ability/salvage_ability/german_salvage_ability_mp.rgd",
            SALVAGE_RATE_WEHRMACHT,
        ),
    ] {
        let a = read(&vfs, path);
        assert_eq!(deep(&a.root, "salvage_rate"), Some(rate), "{path}");
        assert_eq!(f(&a, &["ability_bag", "range"]), SALVAGE_RANGE_M, "{path}");
    }
}

#[test]
fn live_sherman_shells_and_bridges_match() {
    let Some(vfs) = live_vfs() else {
        eprintln!("no CoH2 install: skipping");
        return;
    };
    for stem in [
        "sherman_ammo_switch_he_shell_mp",
        "sherman_ammo_switch_ap_shell_mp",
    ] {
        let a = read(
            &vfs,
            &format!("attrib/abilities/aef/timed_ability/{stem}.rgd"),
        );
        assert_eq!(
            f(&a, &["ability_bag", "duration_time"]),
            SHERMAN_AMMO_SWITCH_SECS,
            "{stem}"
        );
        assert_eq!(
            f(&a, &["ability_bag", "recharge_time"]),
            SHERMAN_AMMO_RECHARGE_SECS,
            "{stem}"
        );
    }
    let he = read(
        &vfs,
        "attrib/weapon/aef/ballistic_weapon/tank_gun/sherman_m3_75mm_he_shell_mp.rgd",
    );
    assert_eq!(
        he.root
            .get_path(&["weapon_bag", "name"])
            .and_then(RgdValue::as_str),
        Some(SHERMAN_HE_NAME)
    );
    for band in ["near", "mid", "far"] {
        assert_eq!(
            f(&he, &["weapon_bag", "penetration", band]),
            SHERMAN_HE_PENETRATION
        );
    }
    assert_eq!(
        f(&he, &["weapon_bag", "area_effect", "area_info", "radius"]),
        SHERMAN_HE_AOE_RADIUS_M
    );
    for (i, band) in ["near", "mid", "far"].iter().enumerate() {
        assert_eq!(
            f(&he, &["weapon_bag", "area_effect", "distance", band]),
            SHERMAN_HE_AOE_DISTANCE[i]
        );
        assert!(
            (f(&he, &["weapon_bag", "area_effect", "damage", band]) - SHERMAN_HE_AOE_DAMAGE[i])
                .abs()
                < 1e-6
        );
    }
    assert!(
        (f(
            &he,
            &[
                "weapon_bag",
                "cover_table",
                "tp_garrison_cover",
                "damage_multiplier"
            ]
        ) - SHERMAN_HE_GARRISON_DAMAGE_MULT)
            .abs()
            < 1e-6
    );
    let ap = read(
        &vfs,
        "attrib/weapon/aef/ballistic_weapon/tank_gun/sherman_m3_75mm_mp.rgd",
    );
    for (i, band) in ["near", "mid", "far"].iter().enumerate() {
        assert_eq!(
            f(&ap, &["weapon_bag", "penetration", band]),
            SHERMAN_AP_PENETRATION[i]
        );
    }
    assert_eq!(
        f(&ap, &["weapon_bag", "area_effect", "area_info", "radius"]),
        SHERMAN_AP_AOE_RADIUS_M
    );
    assert_eq!(
        f(&he, &["weapon_bag", "damage", "max"]),
        f(&ap, &["weapon_bag", "damage", "max"])
    );

    for (stem, _hw, _hl, hp) in RETAIL_BRIDGES.iter().copied() {
        let b = read(
            &vfs,
            &format!("attrib/ebps/environment/art_ambient/bridges/{stem}.rgd"),
        );
        assert_eq!(f(&b, &["health_ext", "hitpoints"]), hp, "{stem}");
        if stem != "bridge_short_span_wooden_w_iron_banding" {
            let m = deep(&b.root, "value").expect("received_damage_modifier");
            assert!(
                (m - BRIDGE_RECEIVED_DAMAGE_MULT).abs() < 1e-6,
                "{stem}: x{m}"
            );
        }
        let wreck = b
            .root
            .get_path(&["health_ext", "wreck_entity"])
            .and_then(RgdValue::as_str)
            .unwrap_or("");
        assert!(wreck.contains("wreck"), "{stem} falls into {wreck}");
    }
    let wrecked = read(
        &vfs,
        "attrib/ebps/environment/art_ambient/bridges/bridge_25_01_wrecked.rgd",
    );
    assert_eq!(
        wrecked
            .root
            .get_path(&["health_ext", "rebuilt_entity"])
            .and_then(RgdValue::as_str),
        Some("bridge_25_01_rebuilt")
    );
    assert_eq!(
        wrecked
            .root
            .get_path(&["health_ext", "can_repair"])
            .and_then(RgdValue::as_bool),
        Some(true)
    );
}
