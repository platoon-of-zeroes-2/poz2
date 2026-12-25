//! Milestone 87 lane 2 gates (BUG-640 to BUG-643).
use crate::*;
use crate::vehicles::tank_hulls::{Hull, SOLDIER_HULL_CLEARANCE_M};
use crate::combat::gun_footprints::{gun_footprint, GunWalls};
use crate::vehicles::tank_hulls::MEN_APART_M;

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
    }
}

fn world_on(map: ScenarioMap, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 87,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.popcap_max = 500;
    }
    w.step();
    w
}

fn world(f0: Faction, f1: Faction) -> SimWorld {
    world_on(gameplay_tests::test_map(false), f0, f1)
}

fn spawn(w: &mut SimWorld, pid: PlayerId, stem: &str, x: f32, z: f32) -> SquadId {
    let bp = w
        .stats
        .retail_unit_blueprint(stem)
        .unwrap_or_else(|| panic!("{stem}"))
        .clone();
    let id = w.spawn_blueprint(pid, bp).expect(stem);
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.retail_squad = stem.to_string();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.waypoints.clear();
    sq.target_pos = None;
    id
}

fn go(w: &mut SimWorld, id: SquadId, x: f32, z: f32, facing: Option<f32>) {
    let owner = w.squads[&id].owner;
    w.apply_commands(
        owner,
        &[SimCommand::Move {
            squad_id: id,
            x,
            z,
            facing,
        }],
    );
}

fn men(w: &SimWorld, id: SquadId) -> Vec<(f32, f32)> {
    let sq = &w.squads[&id];
    let men = sq.slot_offsets.iter().take(sq.models as usize);
    men.map(|o| (sq.x + o.0, sq.z + o.1)).collect()
}

/// Where the men stand, where the renderer draws them, and where a preview would put them.
fn all_spots(w: &SimWorld, id: SquadId) -> Vec<(f32, f32)> {
    let sq = &w.squads[&id];
    let mut out = men(w, id);
    let snaps = w.cover_snapped_model_offsets(id);
    out.extend(snaps.iter().map(|o| (sq.x + o.0, sq.z + o.1)));
    let ghosts = w.preview_formation(sq.x, sq.z, sq.facing_yaw, false, sq.models as usize);
    out.extend(ghosts.iter().map(|s| (s.x, s.z)));
    out
}

fn closest_pair(spots: &[(f32, f32)]) -> f32 {
    let mut best = f32::MAX;
    for (i, a) in spots.iter().enumerate() {
        for b in &spots[i + 1..] {
            best = best.min((a.0 - b.0).hypot(a.1 - b.1));
        }
    }
    best
}

// ---- BUG-640: wreck hulls ---------------------------------------------------------------

/// The test map with a StuG wreck at the origin, turned by `yaw`, as `poz2-map` loads one:
/// its cover line across the hull, and no cell of the grid blocked under it.
fn map_with_stug(yaw: f32) -> ScenarioMap {
    let mut map = gameplay_tests::test_map(false);
    let (s, c) = yaw.sin_cos();
    map.placed_entities.push(poz2_map::PlacedEntity {
        id: 8701,
        ebp_name: "map_object_stugiii_long".into(),
        basis_x: [c, 0.0, -s],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [s, 0.0, c],
        pos: [0.0, 0.0, 0.0],
    });
    map.cover.objects.push(CoverObject {
        entity_id: 8701,
        x: 0.0,
        z: 0.0,
        tangent_x: c,
        tangent_z: -s,
        normal_x: s,
        normal_z: c,
        half_len: 3.2,
        half_depth: 1.8,
        level: 2,
        ..CoverObject::default()
    });
    map
}

const STUG: (f32, f32) = (3.2, 1.8);

fn stug_box(yaw: f32) -> Hull {
    Hull::Box {
        x: 0.0,
        z: 0.0,
        yaw,
        half_len: STUG.0,
        half_width: STUG.1,
    }
}

/// The playtest: three of four soldiers knelt inside the front plate of a StuG wreck. From
/// every side, at every heading, whether the map placed the wreck or a battle left it.
#[test]
fn bug640_nobody_kneels_inside_a_wreck_whatever_its_heading() {
    for battle in [false, true] {
        for yaw in [0.0f32, 0.6, std::f32::consts::FRAC_PI_2, 2.4, -0.9] {
            for (along, across) in [
                (3.9, 0.0),
                (-3.9, 0.0),
                (0.0, 2.5),
                (0.0, -2.5),
                (2.0, 0.5),
                (0.0, 0.0),
            ] {
                let mut w = if battle {
                    let mut w = world(Faction::British, Faction::Wehrmacht);
                    w.wrecks.push(TankWreck {
                        id: 8702,
                        faction: Faction::Wehrmacht,
                        role: SquadRole::TankDestroyer,
                        display_name: "StuG III G".into(),
                        x: 0.0,
                        z: 0.0,
                        yaw,
                        retail_squad: "stug_iii_squad_mp".into(),
                    });
                    w
                } else {
                    world_on(map_with_stug(yaw), Faction::British, Faction::Wehrmacht)
                };
                let hull = match w.wreck_hull_extents(8702) {
                    Some((half_len, half_width)) => Hull::Box {
                        x: 0.0,
                        z: 0.0,
                        yaw,
                        half_len,
                        half_width,
                    },
                    None => stug_box(yaw),
                };
                let (s, c) = yaw.sin_cos();
                let goal = (s * along + c * across, c * along - s * across);
                let id = spawn(
                    &mut w,
                    0,
                    "tommy_squad_mp",
                    goal.0 * 2.5 + 1.0,
                    goal.1 * 2.5 - 12.0,
                );
                go(&mut w, id, goal.0, goal.1, None);
                steps(&mut w, 14.0);
                let at = format!("battle {battle} yaw {yaw} to ({along}, {across})");
                assert!(w.squads[&id].target_pos.is_none(), "{at}: arrived");
                for (x, z) in all_spots(&w, id) {
                    assert!(
                        !hull.clips(x, z, SOLDIER_HULL_CLEARANCE_M - 0.02),
                        "{at}: a man at ({x:.2}, {z:.2})"
                    );
                }
                let apart = closest_pair(&men(&w, id));
                assert!(
                    apart > MEN_APART_M - 0.1,
                    "{at}: two men {apart:.2} m apart"
                );
            }
        }
    }
}

/// The wreck still shelters them: a squad sent to its long side lines up along that side.
#[test]
fn bug640_a_map_wreck_gives_cover_along_its_hull() {
    for yaw in [0.0f32, 1.0] {
        let w = world_on(map_with_stug(yaw), Faction::British, Faction::Wehrmacht);
        let o = w
            .map
            .cover
            .objects
            .iter()
            .find(|o| o.entity_id == 8701)
            .unwrap();
        assert!((o.tangent_x - yaw.sin()).abs() < 1e-5 && (o.tangent_z - yaw.cos()).abs() < 1e-5);
        assert!((o.half_len - STUG.0).abs() < 1e-3 && (o.half_depth - STUG.1).abs() < 1e-3);
        let (s, c) = yaw.sin_cos();
        // Behind its right side, looking over it.
        let (x, z) = (c * 2.5, -s * 2.5);
        let slots = w.preview_formation(x, z, (-c).atan2(s), true, 4);
        let close = slots
            .iter()
            .filter(|p| {
                let across = p.x * c - p.z * s;
                (STUG.1..STUG.1 + 1.2).contains(&across) && p.level == 2
            })
            .count();
        assert!(
            close >= 3,
            "yaw {yaw}: {close} of 4 against the hull: {slots:?}"
        );
    }
}

/// A tank blown up among men who stand in cover: they get out of its hull.
#[test]
fn bug640_men_leave_the_hull_of_a_tank_wrecked_among_them() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    let id = spawn(&mut w, 0, "tommy_squad_mp", 0.0, 0.0);
    steps(&mut w, 2.0);
    w.wrecks.push(TankWreck {
        id: 8703,
        faction: Faction::Wehrmacht,
        role: SquadRole::LightTank,
        display_name: "Tiger".into(),
        x: 0.4,
        z: 0.2,
        yaw: 0.7,
        retail_squad: "tiger_squad_mp".into(),
    });
    steps(&mut w, 6.0);
    let hulls = w.m84_hulls_near(0.0, 0.0, 2.0);
    for (x, z) in all_spots(&w, id) {
        assert!(
            !hulls
                .iter()
                .any(|h| h.clips(x, z, SOLDIER_HULL_CLEARANCE_M - 0.05)),
            "({x:.2}, {z:.2})"
        );
    }
}

/// Live: beside the wrecks of all 44 ranked maps, two in three of which block no cell of the
/// compiled grid, every slot the game offers and every man lies outside the turned box.
#[test]
fn live_bug640_every_map_wreck_keeps_men_out_of_its_turned_hull() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let (mut hulls, mut slots, mut spots, mut bad) = (0, 0, 0, Vec::new());
    for m in poz2_map::scan_official_mp_maps(&lv.vfs, None) {
        if !m.is_automatch() {
            continue;
        }
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("").to_string();
        let mut w = world_on(map, Faction::British, Faction::Wehrmacht);
        let props: Vec<_> = w
            .map_vehicle_props()
            .into_iter()
            .filter(|p| p.cover_level > 0 && p.half_len >= 1.0)
            .collect();
        let mut walked = 0;
        for p in props {
            hulls += 1;
            let hull = Hull::Box {
                x: p.x,
                z: p.z,
                yaw: p.yaw,
                half_len: p.half_len,
                half_width: p.half_width,
            };
            let (s, c) = p.yaw.sin_cos();
            let (l, a) = (p.half_len + 0.7, p.half_width + 0.7);
            for (along, across) in [(l, 0.0), (-l, 0.0), (0.0, a), (0.0, -a)] {
                let (gx, gz) = (p.x + s * along + c * across, p.z + c * along - s * across);
                if w.nav.is_blocked_world_for(gx, gz, NavAgent::Infantry) {
                    continue;
                }
                for f in w.preview_formation(gx, gz, p.yaw, false, 5) {
                    slots += 1;
                    if hull.clips(f.x, f.z, SOLDIER_HULL_CLEARANCE_M - 0.02) {
                        bad.push(format!(
                            "{name} {} slot ({:.1}, {:.1})",
                            p.ebp_name, f.x, f.z
                        ));
                    }
                }
                // Three wrecks a map are walked to.
                if walked < 12 {
                    walked += 1;
                    let id = spawn(&mut w, 0, "tommy_squad_mp", gx + s * 0.1, gz + c * 0.1);
                    let sq = w.squads.get_mut(&id).unwrap();
                    sq.hp_per_model = 1.0e6;
                    sq.model_hps.fill(1.0e6);
                    steps(&mut w, 5.0);
                    for (x, z) in all_spots(&w, id) {
                        spots += 1;
                        if hull.clips(x, z, SOLDIER_HULL_CLEARANCE_M - 0.05) {
                            bad.push(format!("{name} {} man ({x:.1}, {z:.1})", p.ebp_name));
                        }
                    }
                    w.squads.remove(&id);
                }
            }
        }
    }
    eprintln!("BUG-640 live: {hulls} hulls, {slots} slots, {spots} soldier spots");
    assert!(hulls > 1000 && spots > 1000);
    assert!(
        bad.is_empty(),
        "{} in a hull: {:?}",
        bad.len(),
        &bad[..bad.len().min(10)]
    );
}

// ---- BUG-641: crew shock ----------------------------------------------------------------

/// No penetrating hit shocks a crew, however badly the hull is hurt.
#[test]
fn bug641_a_routine_penetration_never_shocks_the_crew() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = spawn(&mut w, 1, "panzer_iv_squad_mp", 0.0, 0.0);
    for hp in [0.39, 0.25, 0.1, 0.01] {
        for r in 0..20 {
            let r = r as f32 / 20.0;
            w.roll_vehicle_criticals(tank, hp, true, [r, r]);
        }
        assert_eq!(w.squads[&tank].crew_shocked_ticks, 0, "at {hp}");
    }
    assert!(w.squads[&tank].main_gun_destroyed && w.squads[&tank].engine_destroyed);
    // The crit itself is still there for what really shocks a crew.
    assert!(w.apply_vehicle_critical(tank, crate::vehicles::vehicle_criticals::VehicleCritical::CrewShocked));
    assert_eq!(w.squads[&tank].crew_shocked_ticks, CREW_SHOCK_TICKS);
}

/// The same in a firefight: anti-tank guns and rifles hammer a tank held at a third of its
/// health for a minute.
#[test]
fn bug641_a_tank_under_fire_below_forty_percent_is_never_stunned() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = spawn(&mut w, 1, "panzer_iv_squad_mp", 0.0, 30.0);
    w.squads.get_mut(&tank).unwrap().hold_fire = true;
    spawn(&mut w, 0, "m1942_zis-3_76mm_at_gun_squad_mp", 0.0, 0.0);
    spawn(&mut w, 0, "m1942_zis-3_76mm_at_gun_squad_mp", 8.0, 0.0);
    let mut hits = 0;
    for _ in 0..(60 * SIM_TICK_HZ) {
        let sq = w.squads.get_mut(&tank).unwrap();
        let third = sq.hp_per_model * 0.33;
        hits += u32::from(sq.model_hps[0] < third - 1.0);
        sq.model_hps[0] = third;
        sq.current_model_hp = third;
        w.step();
        let sq = w.squads.get(&tank).expect("alive");
        assert_eq!(sq.crew_shocked_ticks, 0, "after {hits} hits");
    }
    assert!(hits >= 10, "the guns hit it: {hits}");
    assert!(w.tickers.iter().all(|t| t.text != "CREW SHOCKED!"));
}

// ---- BUG-642: guns and buildings --------------------------------------------------------

fn house(id: u32, x: f32, z: f32, half_w: f32, half_d: f32, yaw: f32) -> WorldBuilding {
    WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: half_w.max(half_d),
        hp: 1000.0,
        max_hp: 1000.0,
        half_w,
        half_d,
        footprint_yaw: yaw,
        num_slots: 6,
        num_squad_slots: 1,
        ..Default::default()
    }
}

fn clips(w: &SimWorld, walls: &GunWalls, id: SquadId) -> bool {
    let sq = &w.squads[&id];
    walls.clip(
        gun_footprint(&sq.retail_squad, sq.role).unwrap(),
        (sq.x, sq.z),
        sq.facing_yaw,
    )
}

const GUNS: [(PlayerId, &str); 6] = [
    (1, "pak40_75mm_at_gun_squad_mp"),
    (1, "pak43_88mm_at_gun_squad_mp"),
    (0, "m1942_zis-3_76mm_at_gun_squad_mp"),
    (1, "mg42_heavy_machine_gun_squad_mp"),
    (0, "m1910_maxim_heavy_machine_gun_squad_mp"),
    (0, "hm-120_38_mortar_squad_mp"),
];

/// Ordered to set up against, along or into a house, every gun ends up clear of it, in
/// firing position, near where it was told; and never is it down with a part in the wall.
#[test]
fn bug642_no_gun_sets_up_inside_a_building() {
    for (pid, stem) in GUNS {
        for house_yaw in [0.0f32, 0.5] {
            for (x, z, facing) in [
                (0.0, -4.6, Some(0.0)),
                (0.0, -4.6, Some(std::f32::consts::PI)),
                (0.0, -4.9, Some(std::f32::consts::FRAC_PI_2)),
                (7.0, 0.0, Some(0.4)),
                (0.5, 0.5, Some(2.0)),
                (-2.0, -5.0, None),
            ] {
                let mut w = world(Faction::Soviet, Faction::Wehrmacht);
                w.world_buildings
                    .push(house(8710, 0.0, 0.0, 6.0, 4.0, house_yaw));
                let id = spawn(&mut w, pid, stem, 3.0, -24.0);
                go(&mut w, id, x, z, facing);
                let walls = w.m87_gun_walls();
                let at = format!("{stem}, house {house_yaw}, to ({x}, {z}) {facing:?}");
                let mut ready = false;
                for _ in 0..(60 * SIM_TICK_HZ) {
                    w.step();
                    let sq = &w.squads[&id];
                    if sq.setup_progress > 0.0 && sq.target_pos.is_none() {
                        assert!(
                            !clips(&w, &walls, id),
                            "{at}: sets up in the wall at ({:.1}, {:.1})",
                            sq.x,
                            sq.z
                        );
                    }
                    ready = sq.setup_progress >= 1.0 && sq.target_pos.is_none();
                    if ready {
                        break;
                    }
                }
                let sq = &w.squads[&id];
                assert!(ready, "{at}: never set up at ({:.1}, {:.1})", sq.x, sq.z);
                let far = (sq.x - x).hypot(sq.z - z);
                assert!(far < 14.0, "{at}: {far:.1} m off");
                if let Some(f) = facing {
                    let looks = sq.desired_facing.unwrap_or(sq.facing_yaw);
                    assert!(wrap_angle(looks - f).abs() < 0.1, "{at}: looks {looks:.2}");
                }
            }
        }
    }
}

/// The AI sends its guns the same order again and again. A gun that stands beside the spot
/// because the spot is in the wall stays there, in firing position.
#[test]
fn bug642_a_repeated_order_does_not_send_the_gun_to_and_fro() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(8711, 0.0, 0.0, 6.0, 4.0, 0.0));
    let id = spawn(&mut w, 1, "pak40_75mm_at_gun_squad_mp", 0.0, -20.0);
    let mut down = 0;
    for sec in 0..60 {
        go(&mut w, id, 0.0, -4.6, Some(0.0));
        steps(&mut w, 1.0);
        if sec >= 30 {
            down += u32::from(w.squads[&id].setup_progress >= 1.0);
        }
    }
    assert_eq!(down, 30, "it stays in firing position");
    // An order to another spot is still one.
    go(&mut w, id, 0.0, -30.0, None);
    steps(&mut w, 1.0);
    assert!(w.squads[&id].target_pos.is_some());
}

/// In the open nothing is shoved.
#[test]
fn bug642_a_gun_in_the_open_stays_where_it_was_told() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(8712, 0.0, 0.0, 6.0, 4.0, 0.0));
    let id = spawn(&mut w, 1, "pak40_75mm_at_gun_squad_mp", 0.0, -40.0);
    go(&mut w, id, 0.0, -20.0, Some(0.0));
    steps(&mut w, 25.0);
    let sq = &w.squads[&id];
    assert!((sq.x.hypot(sq.z + 20.0)) < 0.6 && sq.setup_progress >= 1.0);
}

// ---- BUG-643: rubble --------------------------------------------------------------------

/// Whether a `stem` sent from (0, -30) to (0, 30) goes over the pile at the origin.
fn drives_over(w: &mut SimWorld, stem: &str) -> bool {
    let id = spawn(w, 1, stem, 0.0, -30.0);
    w.squads.get_mut(&id).unwrap().facing_yaw = 0.0;
    go(w, id, 0.0, 30.0, None);
    let mut over = false;
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&id];
        over |= sq.x.abs() < 19.0 && sq.z.abs() < 3.0;
        if sq.target_pos.is_none() {
            break;
        }
    }
    let sq = &w.squads[&id];
    let left = sq.x.hypot(sq.z - 30.0);
    assert!(
        left < 4.0,
        "{stem} stops {left:.1} m short at ({:.1}, {:.1})",
        sq.x,
        sq.z
    );
    w.squads.remove(&id);
    over
}

#[test]
fn bug643_tanks_drive_over_a_collapsed_house_and_round_a_standing_one() {
    for (stem, tank) in [
        ("panzer_iv_squad_mp", true),
        ("tiger_squad_mp", true),
        ("m20_utility_car_squad_mp", false),
        ("grenadier_squad_mp", false),
    ] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        // The compiled grid blocks the cells its walls reach into as well.
        w.nav.set_obstacle_rect(0.0, 0.0, 21.0, 5.0, 0.0, true);
        w.world_buildings
            .push(house(8720, 0.0, 0.0, 20.0, 4.0, 0.0));
        w.step();
        assert!(!drives_over(&mut w, stem), "{stem} goes round the house");
        // Its walls broken open, it still stands.
        w.world_buildings[0].breached_faces = 0b11;
        w.world_buildings[0].hp = 40.0;
        assert!(
            !drives_over(&mut w, stem),
            "{stem} goes round what still stands of it"
        );
        w.collapse_world_building(8720, None);
        w.step();
        assert_eq!(drives_over(&mut w, stem), tank, "{stem} and the rubble");
    }
}

/// Only the fallen house opens: ground shut for another reason, the house next door and a
/// ruin that cannot be crushed stay shut for every tank.
#[test]
fn bug643_what_still_stands_beside_the_rubble_blocks() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.world_buildings.push(house(8721, 0.0, 0.0, 6.0, 4.0, 0.0));
    w.world_buildings
        .push(house(8722, 14.0, 0.0, 6.0, 4.0, 0.0));
    w.nav.set_obstacle_rect(-20.0, 0.0, 6.0, 4.0, 0.0, true);
    w.step();
    let shut = |w: &SimWorld, x: f32, a: NavAgent| w.nav.is_blocked_world_for(x, 0.0, a);
    for x in [-20.0, 0.0, 14.0] {
        assert!(shut(&w, x, NavAgent::HeavyTracked), "at {x} before");
    }
    w.collapse_world_building(8721, None);
    w.step();
    for a in [NavAgent::Tracked, NavAgent::HeavyTracked] {
        assert!(!shut(&w, 0.0, a), "{a:?} on the rubble");
        assert!(shut(&w, 14.0, a), "{a:?} in the house next door");
        assert!(shut(&w, -20.0, a), "{a:?} on shut ground");
    }
    for a in [
        NavAgent::Infantry,
        NavAgent::Wheeled,
        NavAgent::LightTracked,
    ] {
        assert!(shut(&w, 0.0, a), "{a:?} on the rubble");
    }
    // A bunker raised on the pile is no rubble.
    w.nav.set_obstacle_disc(0.0, 0.0, 2.6, true);
    assert!(shut(&w, 0.0, NavAgent::HeavyTracked));
}

/// Live: on the ranked maps the houses that fall open to tanks and the ones that stand do not.
#[test]
fn live_bug643_fallen_houses_open_to_tanks_and_standing_ones_do_not() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let (mut fallen, mut ruins, mut standing, mut bad) = (0, 0, 0, Vec::new());
    for m in poz2_map::scan_official_mp_maps(&lv.vfs, None) {
        if !m.is_automatch() {
            continue;
        }
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("").to_string();
        let mut w = world_on(map, Faction::Soviet, Faction::Wehrmacht);
        let houses: Vec<_> = w.world_buildings.iter().map(|b| (b.id, b.x, b.z)).collect();
        let felled: Vec<_> = houses.iter().step_by(3).copied().collect();
        for h in &felled {
            w.collapse_world_building(h.0, None);
        }
        w.step();
        let boxes: Vec<_> = w
            .world_buildings
            .iter()
            .filter(|b| !b.destroyed)
            .map(garrison::house_footprints::HouseBox::of)
            .collect();
        for &(id, x, z) in &houses {
            let open = |a| !w.nav.is_blocked_world_for(x, z, a);
            if !felled.iter().any(|f| f.0 == id) {
                standing += 1;
                if open(NavAgent::HeavyTracked) {
                    bad.push(format!(
                        "{name}: standing house at ({x:.0}, {z:.0}) is open"
                    ));
                }
            } else if w.nav.solid_tier_world(x, z) == Some(poz2_map::CrushTier::Uncrushable) {
                // Nordwind's `building_damaged_3x2`, Hamburg's `building_corner_01`: ruins
                // retail cannot break, and boulders beside a house.
                ruins += 1;
                if open(NavAgent::HeavyTracked) {
                    bad.push(format!("{name}: solid ruin at ({x:.0}, {z:.0}) is open"));
                }
            } else if !boxes.iter().any(|b| b.holds((x, z))) {
                fallen += 1;
                if !open(NavAgent::Tracked) || !open(NavAgent::HeavyTracked) {
                    bad.push(format!("{name}: rubble at ({x:.0}, {z:.0}) is shut"));
                }
                if open(NavAgent::Wheeled) {
                    bad.push(format!(
                        "{name}: rubble at ({x:.0}, {z:.0}) is open to wheels"
                    ));
                }
            }
        }
    }
    eprintln!(
        "BUG-643 live: {fallen} houses felled, {ruins} solid ruins, {standing} left standing"
    );
    assert!(ruins > 0 && fallen > 100 && standing > 200);
    assert!(
        bad.is_empty(),
        "{}: {:?}",
        bad.len(),
        &bad[..bad.len().min(10)]
    );
}
