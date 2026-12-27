//! Milestone 70 (sim lane): intel bulletins (BUG-290), crushing (BUG-291) and map wire
//! (BUG-287).
use crate::*;
use poz2_map::{CrushTier, ScenarioMap};

use crate::vehicles::vehicle_crush::{built_defense_crush_tier, CrushKind, WIRE_CUT_SECS};
use crate::protocol::{BulletinApply, BulletinFilter, RETAIL_UNIT_IDENTITIES};

fn world_with(map: ScenarioMap, a: Faction, b: Faction, stats: ArmyStatsDb) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        map,
        stats,
        &MatchSetup {
            seed: 7001,
            players: vec![(0, a), (1, b)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 9000.0;
        p.resources.fuel = 3000.0;
        p.resources.munitions = 3000.0;
        p.popcap_max = 5000;
    }
    w
}

fn army_is_allied(f: Faction) -> bool {
    matches!(f, Faction::Soviet | Faction::UsForces | Faction::British)
}

pub(crate) fn world(a: Faction, b: Faction) -> SimWorld {
    world_with(
        gameplay_tests::test_map(false),
        a,
        b,
        ArmyStatsDb::defaults(),
    )
}

pub(crate) fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.desired_facing = None;
}

/// Field the retail squad `sbps` for `pid` at `(x, z)`, facing +z.
pub(crate) fn field(w: &mut SimWorld, pid: PlayerId, sbps: &str, x: f32, z: f32) -> SquadId {
    let bp = blueprint(&w.stats, sbps).unwrap_or_else(|| panic!("{sbps} is not fielded"));
    let id = w.spawn_blueprint(pid, bp).expect("spawned");
    put(w, id, x, z);
    id
}

fn blueprint(db: &ArmyStatsDb, sbps: &str) -> Option<UnitBlueprintStats> {
    db.retail_unit_blueprint(sbps).cloned().or_else(|| {
        RETAIL_ROSTER
            .iter()
            .chain(crate::base::british_company_tanks::BRITISH_SPEC_ROSTER)
            .find(|u| u.sbps == sbps)
            .map(|u| db.roster_blueprint(u))
    })
}

/// Nobody else on the map gets in the way.
pub(crate) fn clear_field(w: &mut SimWorld, keep: &[SquadId]) {
    w.squads.retain(|id, _| keep.contains(id));
    for p in &mut w.players {
        p.popcap_used = 0;
    }
}

pub(crate) fn add_prop(map: &mut ScenarioMap, stem: &str, x: f32, z: f32) -> u32 {
    let id = 7000 + map.placed_entities.len() as u32;
    map.placed_entities.push(poz2_map::PlacedEntity {
        id,
        ebp_name: stem.into(),
        basis_x: [0.0, 0.0, 1.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [-1.0, 0.0, 0.0],
        pos: [x, 0.0, z],
    });
    id
}

pub(crate) fn built(
    id: u32,
    faction: Faction,
    kind: FieldDefenseKind,
    x: f32,
    z: f32,
) -> FieldDefense {
    FieldDefense {
        id,
        owner: 1,
        team: 1,
        faction,
        kind,
        x,
        z,
        yaw: 0.0,
        hp: 240.0,
        max_hp: 240.0,
        build_progress: 1.0,
        build_time_secs: 10.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    }
}

fn wreck(id: u32, sbps: &str, x: f32, z: f32) -> TankWreck {
    TankWreck {
        id,
        faction: Faction::Wehrmacht,
        role: SquadRole::LightTank,
        display_name: sbps.to_string(),
        x,
        z,
        yaw: 0.0,
        retail_squad: sbps.to_string(),
    }
}

/// Drive `id` to `(x, z)`; returns `(ticks, widest swerve off the goal's x, slowest speed once rolling)`.
fn drive(w: &mut SimWorld, id: SquadId, x: f32, z: f32, secs: f32) -> (u32, f32, f32) {
    let owner = w.squads[&id].owner;
    w.apply_commands(
        owner,
        &[SimCommand::Move {
            squad_id: id,
            x,
            z,
            facing: None,
        }],
    );
    let (mut wide, mut slow, mut top) = (0.0f32, f32::MAX, 0.0f32);
    for t in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        let s = &w.squads[&id];
        wide = wide.max((s.x - x).abs());
        top = top.max(s.cur_speed);
        let left = dist_sq(s.x, s.z, x, z).sqrt();
        if top > 0.8 * s.speed && left > 12.0 {
            slow = slow.min(s.cur_speed);
        }
        if s.target_pos.is_none() && left < 3.0 {
            return (t, wide, slow);
        }
    }
    let s = &w.squads[&id];
    panic!("never arrived: at ({:.1}, {:.1}) for ({x}, {z})", s.x, s.z);
}

// ---- BUG-290: intel bulletins ---------------------------------------------------------

/// The value of `stat` on a fielded squad, for the stats a squad carries.
fn stat_of(s: &Squad, stat: BulletinStat) -> Option<f32> {
    use BulletinStat as S;
    Some(match stat {
        S::Reload => s.weapon.reload_secs,
        S::Cooldown => s.weapon.cooldown_secs,
        S::Accuracy => s.weapon.acc_mid,
        S::Penetration => s.weapon.pen_mid,
        S::Range => s.weapon.range_far,
        S::Suppression => s.weapon.suppression_per_shot,
        S::Armor => s.armor_front,
        S::MaxSpeed => s.speed,
        S::Rotation => s.rotation_rate_rad,
        S::Sight => s.vision_radius,
        S::ReceivedAccuracy => s.target_size,
        S::MaxHealth => s.hp_per_model,
        S::ReceivedSuppression => s.bulletin_mods.received_suppression,
        S::Experience => s.bulletin_mods.experience,
        S::TurretTraverse => s.bulletin_mods.turret_traverse,
        _ => return None,
    })
}

/// Every bulletin of every army, equipped on its own, puts exactly its retail modifiers on
/// every fielded squad it names, anti-tank guns, infantry and tanks included, and on no
/// other squad of the army.
#[test]
fn bug290_every_bulletin_puts_its_retail_value_on_the_units_it_names() {
    let (mut checks, mut at_guns) = (0usize, 0usize);
    for army in Faction::all() {
        let enemy = if army_is_allied(army) {
            Faction::Wehrmacht
        } else {
            Faction::Soviet
        };
        let mut plain = world(army, enemy);
        let mut boosted = world(army, enemy);
        let units: Vec<&RetailUnitIdentity> = RETAIL_UNIT_IDENTITIES
            .iter()
            .filter(|u| {
                u.faction == army
                    && u.weapon_hardpoint.is_some()
                    && blueprint(&plain.stats, u.sbps).is_some()
            })
            .collect();
        for row in army.equippable_bulletins() {
            let stored = boosted.set_player_retail_bulletins(0, [Some(row.server_id), None, None]);
            assert_eq!(
                stored[0],
                Some(row.server_id),
                "{army:?} {} equips",
                row.name
            );
            for unit in &units {
                let bp = blueprint(&plain.stats, unit.sbps).unwrap();
                let a = plain.spawn_blueprint(0, bp.clone()).expect("plain");
                let b = boosted.spawn_blueprint(0, bp).expect("boosted");
                let mut want: BTreeMap<String, (BulletinStat, f32)> = BTreeMap::new();
                for m in row.modifiers_for(army) {
                    // A mortar's barrage shells carry the penetration of its one tube.
                    let weapon = matches!(m.apply, BulletinApply::Weapon(hp) if Some(hp) == unit.weapon_hardpoint
                        || (m.stat == BulletinStat::Penetration && unit.barrage_hardpoints.contains(&hp)));
                    let body = matches!(
                        m.apply,
                        BulletinApply::Entity
                            | BulletinApply::Squad
                            | BulletinApply::EntityType
                            | BulletinApply::SquadType
                    );
                    if !unit.is_reached_by(m) || !(weapon || body) {
                        continue;
                    }
                    let Some(base) = stat_of(&plain.squads[&a], m.stat) else {
                        continue;
                    };
                    let e = want
                        .entry(format!("{:?}", m.stat))
                        .or_insert((m.stat, base));
                    e.1 = m.apply_to(e.1);
                }
                for stat in [
                    BulletinStat::Reload,
                    BulletinStat::Accuracy,
                    BulletinStat::Penetration,
                    BulletinStat::Range,
                    BulletinStat::Armor,
                    BulletinStat::MaxSpeed,
                    BulletinStat::ReceivedAccuracy,
                    BulletinStat::MaxHealth,
                    BulletinStat::Sight,
                    BulletinStat::Experience,
                ] {
                    want.entry(format!("{stat:?}"))
                        .or_insert((stat, stat_of(&plain.squads[&a], stat).unwrap()));
                }
                for (stat, value) in want.values() {
                    let got = stat_of(&boosted.squads[&b], *stat).unwrap();
                    assert!(
                        (got - value).abs() <= 1e-3 * value.abs().max(1.0),
                        "{army:?} '{}' ({}) on {} {stat:?}: {got} for {value}",
                        row.name,
                        row.effect,
                        unit.sbps
                    );
                    checks += 1;
                }
                if row.category.contains("at_gun")
                    || row.rgd_path.contains("at-gun")
                    || row.rgd_path.contains("at_gun")
                {
                    at_guns += usize::from(
                        row.modifiers_for(army).any(|m| unit.is_reached_by(m))
                            && plain.squads[&a].role == SquadRole::AtGun,
                    );
                }
                clear_field(&mut plain, &[]);
                clear_field(&mut boosted, &[]);
            }
        }
    }
    assert!(checks > 50_000, "{checks} checks");
    assert!(
        at_guns >= 20,
        "{at_guns} anti-tank gun bulletin and gun pairs"
    );
}

/// A lobby loadout sent as a command equips on every peer, reaches the squads already on
/// the map and is taken once, at the start.
#[test]
fn bug290_a_loadout_command_equips_commanders_bulletins_and_the_starting_squads() {
    let army = Faction::Wehrmacht;
    let mut w = world(army, Faction::Soviet);
    let starters: Vec<SquadId> = w
        .squads
        .values()
        .filter(|s| s.owner == 0)
        .map(|s| s.id)
        .collect();
    assert!(!starters.is_empty(), "the army starts with squads");
    let sbps = w.squads[&starters[0]].retail_squad.clone();
    let unit = RetailUnitIdentity::by_sbps(&sbps).unwrap();
    // A bulletin that scales something the starting squad carries.
    let (row, m) = army
        .equippable_bulletins()
        .into_iter()
        .find_map(|row| {
            let m = row.modifiers_for(army).find(|m| {
                unit.is_reached_by(m)
                    && m.filter != BulletinFilter::Player
                    && matches!(
                        m.stat,
                        BulletinStat::Reload
                            | BulletinStat::Accuracy
                            | BulletinStat::ReceivedAccuracy
                    )
            })?;
            Some((row, m))
        })
        .expect("a bulletin for the starting squad");
    let before = stat_of(&w.squads[&starters[0]], m.stat).unwrap();
    let commander = RETAIL_COMMANDERS
        .iter()
        .find(|c| c.faction == army)
        .unwrap()
        .server_id;
    let load = SimCommand::SetRetailLoadout {
        commanders: [Some(commander), None, None],
        bulletins: [Some(row.server_id), None, None],
    };
    w.apply_commands(0, std::slice::from_ref(&load));
    assert_eq!(w.players[0].retail_bulletins[0], Some(row.server_id));
    assert_eq!(w.players[0].retail_commanders[0], Some(commander));
    let after = stat_of(&w.squads[&starters[0]], m.stat).unwrap();
    assert!(
        (after - m.apply_to(before)).abs() < 1e-3,
        "{} {:?}: {after} from {before}",
        row.name,
        m.stat
    );
    // Once only: a second loadout changes nothing, and nothing stacks.
    w.apply_commands(
        0,
        &[SimCommand::SetRetailLoadout {
            commanders: [None; 3],
            bulletins: [None; 3],
        }],
    );
    assert_eq!(w.players[0].retail_bulletins[0], Some(row.server_id));
    assert_eq!(stat_of(&w.squads[&starters[0]], m.stat).unwrap(), after);
    // Too late for the other player.
    for _ in 0..=abilities::bulletin_effects::LOADOUT_WINDOW_TICKS {
        w.step();
    }
    w.apply_commands(1, &[load]);
    assert_eq!(w.players[1].retail_bulletins, [None; 3]);
}

/// A clear north-south lane of the test map, off the capture point in its middle.
const LANE_X: f32 = 40.0;

// ---- BUG-291: crushing ----------------------------------------------------------------

#[test]
fn bug291_built_defenses_give_way_to_their_retail_crush_class() {
    // (defense army, kind, class that breaks it)
    for (army, kind, tier) in [
        (
            Faction::Soviet,
            FieldDefenseKind::BarbedWire,
            Some(CrushTier::Light),
        ),
        (
            Faction::Wehrmacht,
            FieldDefenseKind::BarbedWire,
            Some(CrushTier::Light),
        ),
        (
            Faction::Okw,
            FieldDefenseKind::BarbedWire,
            Some(CrushTier::Medium),
        ),
        (
            Faction::Soviet,
            FieldDefenseKind::Sandbags,
            Some(CrushTier::Medium),
        ),
        (Faction::Wehrmacht, FieldDefenseKind::TankTrap, None),
    ] {
        for (sbps, class) in [
            ("m3a1_scout_car_squad_mp", CrushTier::Light),
            ("t-70m_mp", CrushTier::Light),
            ("t_34_76_squad_mp", CrushTier::Medium),
            ("kv-8_mp", CrushTier::Heavy),
        ] {
            let mut w = world(Faction::Soviet, army);
            if blueprint(&w.stats, sbps).is_none() {
                continue;
            }
            let tank = field(&mut w, 0, sbps, LANE_X, -20.0);
            clear_field(&mut w, &[tank]);
            assert_eq!(w.squads[&tank].crush_tier(), Some(class), "{sbps}");
            w.field_defenses.push(built(9300, army, kind, LANE_X, 0.0));
            let (_, wide, slow) = drive(&mut w, tank, LANE_X, 25.0, 40.0);
            let gone = w
                .field_defenses
                .iter()
                .find(|d| d.id == 9300)
                .is_none_or(|d| d.destroyed);
            let breaks = tier.is_some_and(|t| t.crushed_by(class));
            assert_eq!(gone, breaks, "{sbps} over a {army:?} {kind:?}");
            let events: Vec<_> = w
                .m70
                .crush_events
                .iter()
                .filter(|e| e.source_id == 9300)
                .collect();
            if breaks {
                assert!(
                    wide < 1.5,
                    "{sbps} swerved {wide:.1} m for a {kind:?} it crushes"
                );
                assert!(
                    slow > 0.7 * w.squads[&tank].speed,
                    "{sbps} stalled on a {kind:?}: {slow:.1} m/s"
                );
                assert!(events.len() <= 1 && events.iter().all(|e| e.by == tank));
            } else {
                assert!(wide > 1.5, "{sbps} drove through a {kind:?}");
            }
        }
    }
    assert_eq!(
        built_defense_crush_tier(FieldDefenseKind::SlitTrench, Faction::British),
        None
    );
}

/// A crushed wall leaves no cover and no obstacle behind, the tick it breaks.
#[test]
fn bug291_crushed_sandbags_clear_their_cover_at_once() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = field(&mut w, 0, "t_34_76_squad_mp", LANE_X, -12.0);
    clear_field(&mut w, &[tank]);
    w.field_defenses.push(built(
        9300,
        Faction::Wehrmacht,
        FieldDefenseKind::Sandbags,
        LANE_X,
        0.0,
    ));
    let cells = w.stamp_heavy_cover_strip(LANE_X, 0.0, 0.0, 2.46, 1.8);
    w.note_defense_cover(9300, cells);
    assert_eq!(w.cover_at(LANE_X, 0.0), CoverLevel::Heavy);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: tank,
            x: LANE_X,
            z: 25.0,
            facing: None,
        }],
    );
    for _ in 0..80 {
        w.step();
        if w.field_defenses.iter().all(|d| d.destroyed) {
            assert_eq!(
                w.cover_at(LANE_X, 0.0),
                CoverLevel::Open,
                "the wall's cover is gone with it"
            );
            assert!(
                w.tickers.iter().all(|t| !t.text.contains("CRUSHED")),
                "the bags burst without a text"
            );
            let e = w.m70.crush_events.last().expect("a crush event");
            assert_eq!(
                (e.kind, e.source_id, e.by, e.tick),
                (CrushKind::Sandbags, 9300, tank, w.tick)
            );
            // The nose touched it: the hull's centre is still a hull length short.
            assert!(
                w.squads[&tank].z < -1.5,
                "broke at the nose, not under the turret: {}",
                w.squads[&tank].z
            );
            return;
        }
    }
    panic!("the T-34 never reached the sandbags");
}

#[test]
fn bug291_hulls_shatter_wrecks_of_their_class_and_drive_round_the_rest() {
    for (driver, hull, crushes) in [
        ("m3a1_scout_car_squad_mp", "scoutcar_sdkfz222_mp", true),
        ("m3a1_scout_car_squad_mp", "panzer_iv_squad_mp", false),
        ("t_34_76_squad_mp", "panzer_iv_squad_mp", true),
        ("t_34_76_squad_mp", "elefant_tank_destroyer_squad_mp", false),
        ("kv-8_mp", "elefant_tank_destroyer_squad_mp", true),
    ] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        if blueprint(&w.stats, driver).is_none() {
            continue;
        }
        let tank = field(&mut w, 0, driver, LANE_X, -25.0);
        clear_field(&mut w, &[tank]);
        w.wrecks.clear();
        w.wrecks.push(wreck(9400, hull, LANE_X, 0.0));
        let (_, wide, slow) = drive(&mut w, tank, LANE_X, 30.0, 45.0);
        assert_eq!(w.wrecks.is_empty(), crushes, "{driver} at a {hull} hull");
        if crushes {
            assert!(wide < 1.5, "{driver} swerved {wide:.1} m");
        } else {
            assert!(
                (2.0..14.0).contains(&wide),
                "{driver} went {wide:.1} m round a {hull} hull"
            );
        }
        assert!(
            slow > 0.25 * w.squads[&tank].speed,
            "{driver} stopped dead at the {hull} hull ({slow:.1} m/s)"
        );
    }
}

/// A hull that dies across a route sends the cars behind it round, without a bounce.
#[test]
fn bug291_a_new_wreck_replans_the_vehicles_whose_route_it_blocks() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let car = field(&mut w, 0, "m3a1_scout_car_squad_mp", LANE_X, -40.0);
    clear_field(&mut w, &[car]);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: car,
            x: LANE_X,
            z: 40.0,
            facing: None,
        }],
    );
    w.step();
    let straight = w.squads[&car].waypoints.clone();
    w.wrecks
        .push(wreck(9400, "elefant_tank_destroyer_squad_mp", LANE_X, 0.0));
    w.step();
    assert_ne!(
        w.squads[&car].waypoints, straight,
        "the route was planned again"
    );
    drive(&mut w, car, LANE_X, 40.0, 40.0);
    assert_eq!(w.wrecks.len(), 1);
}

/// Retail `crush_light`: a wheeled car drives straight through a wooden fence, stays out of
/// a hedgerow, and the fence is gone for cover and the planner that tick.
#[test]
fn bug291_a_car_drives_through_light_fences() {
    let mut map = gameplay_tests::test_map(false);
    for i in 0..9 {
        let id = add_prop(&mut map, "wood_fence_01", LANE_X, 0.0);
        map.cover.objects.push(poz2_map::CoverObject {
            entity_id: id,
            x: LANE_X + (i as f32 - 4.0) * 4.0,
            z: 0.0,
            tangent_x: 1.0,
            tangent_z: 0.0,
            half_len: 2.0,
            half_depth: 0.2,
            crush_tier: CrushTier::Light,
            hp: 80.0,
            ..Default::default()
        });
    }
    let mut w = world_with(
        map,
        Faction::Soviet,
        Faction::Wehrmacht,
        ArmyStatsDb::defaults(),
    );
    let car = field(&mut w, 0, "m3a1_scout_car_squad_mp", LANE_X, -20.0);
    clear_field(&mut w, &[car]);
    let before = w.map.cover.objects.len();
    let (_, wide, _) = drive(&mut w, car, LANE_X, 25.0, 30.0);
    assert!(wide < 1.5, "the car went round the fence: {wide:.1} m");
    assert!(w.map.cover.objects.len() < before, "the fence stands");
}

// ---- BUG-287: cutting map wire --------------------------------------------------------

fn wired_world(cutter: Faction) -> (SimWorld, u32) {
    let mut map = gameplay_tests::test_map(false);
    let mut mid = 0;
    for i in 0..7 {
        let id = add_prop(&mut map, "barbed_wire_01", 21.0, (i as f32 - 3.0) * 4.4);
        if i == 3 {
            mid = id;
        }
    }
    let enemy = if army_is_allied(cutter) {
        Faction::Wehrmacht
    } else {
        Faction::Soviet
    };
    (world_with(map, cutter, enemy, ArmyStatsDb::defaults()), mid)
}

#[test]
fn bug287_engineers_with_cutters_open_the_maps_barbed_wire() {
    // (army, engineer, upgrade its wire cutters come with)
    for (army, sbps, upgrade) in [
        (
            Faction::Soviet,
            "combat_engineer_squad_mp",
            Some("engineer_minesweeper_mp"),
        ),
        (
            Faction::Wehrmacht,
            "pioneer_squad_mp",
            Some("pioneer_minesweeper_mp"),
        ),
        (
            Faction::UsForces,
            "rear_echelon_squad_mp",
            Some("re_minesweeper_upgrade_mp"),
        ),
        (
            Faction::Okw,
            "assault_pioneer_squad_mp",
            Some("assault_pioneer_repair_upgrade"),
        ),
    ] {
        let (mut w, wire) = wired_world(army);
        let eng = field(&mut w, 0, sbps, 10.0, 0.0);
        clear_field(&mut w, &[eng]);
        let cut = SimCommand::CutMapWire {
            squad_id: eng,
            prop_id: wire,
        };
        assert!(w.nav.is_foot_wall_world(21.0, 0.0), "wire stops soldiers");
        if let Some(up) = upgrade {
            assert!(
                !w.squad_can_cut_wire(eng),
                "{sbps} has no cutters before {up}"
            );
            w.apply_commands(0, std::slice::from_ref(&cut));
            assert!(w.m70.wire_cuts.is_empty());
            w.m23
                .squads
                .entry(eng)
                .or_default()
                .installed_kit_upgrades
                .insert(up.to_string());
            w.squads.get_mut(&eng).unwrap().has_minesweeper = true;
        }
        assert!(w.squad_can_cut_wire(eng), "{sbps} carries cutters");
        assert_eq!(w.map_wire_at(20.0, 0.5, 2.0).map(|m| m.prop_id), Some(wire));
        w.apply_commands(0, &[cut]);
        let mut started = None;
        for t in 0..(30 * SIM_TICK_HZ) {
            w.step();
            let cutting = w.m70.wire_cuts.get(&eng).is_some_and(|j| j.cutting);
            if cutting && started.is_none() {
                started = Some(t);
                assert_eq!(w.m70_received_damage_mult(eng), 3.0);
            }
            if w.destroyed_props.contains(&wire) {
                let secs = (t - started.expect("cut on the spot")) as f32 * SIM_DT;
                assert!(
                    (secs - WIRE_CUT_SECS).abs() < 0.3,
                    "{sbps} cut for {secs} s"
                );
                break;
            }
        }
        assert!(w.destroyed_props.contains(&wire), "{sbps} cut the wire");
        assert_eq!(w.nav.solids().len(), 6);
        assert!(
            !w.nav.is_foot_wall_world(21.0, 0.0)
                && !w.nav.is_blocked_world_for(21.0, 0.0, NavAgent::Infantry)
        );
        assert_eq!(w.m70_received_damage_mult(eng), 1.0);
        let e = w.m70.crush_events.last().unwrap();
        assert_eq!((e.kind, e.source_id, e.by), (CrushKind::WireCut, wire, eng));
        // The squad walks straight through the gap it cut.
        let path = w
            .nav
            .find_path_for(10.0, 0.0, 32.0, 0.0, NavAgent::Infantry);
        assert!(path.iter().all(|p| p.1.abs() < 3.0), "{path:?}");
    }
}

#[test]
fn bug287_rifles_royal_engineers_and_enemies_cannot_order_a_cut_and_a_move_calls_it_off() {
    let (mut w, wire) = wired_world(Faction::British);
    let sappers = field(&mut w, 0, "sapper_squad_mp", 10.0, 0.0);
    assert!(
        !w.squad_can_cut_wire(sappers),
        "retail gives Royal Engineers no wire cutters"
    );
    let (mut w2, wire2) = wired_world(Faction::UsForces);
    let rifles = field(&mut w2, 0, "riflemen_squad_mp", 10.0, 0.0);
    assert!(!w2.squad_can_cut_wire(rifles));
    let eng = field(&mut w2, 0, "assault_engineer_squad_mp", 12.0, 0.0);
    assert!(
        w2.squad_can_cut_wire(eng),
        "Assault Engineers carry cutters from the start"
    );
    w2.apply_commands(
        1,
        &[SimCommand::CutMapWire {
            squad_id: eng,
            prop_id: wire2,
        }],
    );
    assert!(w2.m70.wire_cuts.is_empty(), "not the other player's squad");
    w2.apply_commands(
        0,
        &[SimCommand::CutMapWire {
            squad_id: eng,
            prop_id: wire2,
        }],
    );
    assert_eq!(w2.m70.wire_cuts.len(), 1);
    w2.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: eng,
            x: -10.0,
            z: 0.0,
            facing: None,
        }],
    );
    assert!(
        w2.m70.wire_cuts.is_empty(),
        "a move order calls the cut off"
    );
    w.apply_commands(
        0,
        &[SimCommand::CutMapWire {
            squad_id: sappers,
            prop_id: wire,
        }],
    );
    assert!(w.m70.wire_cuts.is_empty());
}
