//! A crewed weapon goes up and down once for an order, never round and round.
use poz2_map::portable_math::PortableMath;
use crate::*;
use std::f32::consts::{FRAC_PI_2, PI};

const MORTARS: [(PlayerId, &str); 2] = [
    (0, "hm-120_38_mortar_squad_mp"),
    (1, "mortar_team_81mm_mp"),
];
const MACHINE_GUNS: [(PlayerId, &str); 2] = [
    (0, "m1910_maxim_heavy_machine_gun_squad_mp"),
    (1, "mg42_heavy_machine_gun_squad_mp"),
];
const GUNS: [(PlayerId, &str); 5] = [
    MORTARS[0],
    MORTARS[1],
    MACHINE_GUNS[0],
    MACHINE_GUNS[1],
    (1, "pak40_75mm_at_gun_squad_mp"),
];

/// A field with nobody on it: no base guns, no bases in reach.
fn field() -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 96,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    w.continue_after_victory = true;
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.popcap_max = 500;
    }
    w.squads.clear();
    w.buildings.retain(|b| b.kind != BuildingKind::BaseBunker);
    w
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32, yaw: f32) {
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
    sq.facing_yaw = yaw;
    sq.turret_yaw = yaw;
    sq.desired_facing = None;
}

fn gun(w: &mut SimWorld, (pid, stem): (PlayerId, &str), x: f32, z: f32, yaw: f32) -> SquadId {
    let bp = w.stats.retail_unit_blueprint(stem).unwrap_or_else(|| panic!("{stem}")).clone();
    let id = w.spawn_blueprint(pid, bp).expect(stem);
    w.squads.get_mut(&id).unwrap().retail_squad = stem.to_string();
    put(w, id, x, z, yaw);
    w.squads.get_mut(&id).unwrap().setup_progress = 1.0;
    id
}

/// Riflemen of the other side who never die, shoot or walk.
fn target(w: &mut SimWorld, of: PlayerId, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(1 - of, SquadRole::LineInfantry).unwrap();
    put(w, id, x, z, 0.0);
    w.squads.get_mut(&id).unwrap().hold_fire = true;
    id
}

fn house(w: &mut SimWorld, id: u32, x: f32, z: f32, half_w: f32, half_d: f32) {
    w.world_buildings.push(WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: half_w.max(half_d),
        hp: 1e6,
        max_hp: 1e6,
        half_w,
        half_d,
        num_slots: 6,
        num_squad_slots: 1,
        ..Default::default()
    });
}

fn order(w: &mut SimWorld, id: SquadId, cmd: SimCommand) {
    let owner = w.squads[&id].owner;
    w.apply_commands(owner, &[cmd]);
}

fn face(id: SquadId, (x, z): (f32, f32), yaw: f32) -> SimCommand {
    SimCommand::Move { squad_id: id, x, z, facing: Some(yaw) }
}

/// What a gun did while it was watched.
#[derive(Debug, Default, Clone, Copy)]
struct Tally {
    /// Times it began to go down, and times it was taken up.
    downs: u32,
    ups: u32,
    /// Ticks it stood ready to fire.
    ready: u32,
    ticks: u32,
    shots: u32,
}

/// Run `secs` seconds; `each` is called before every tick with its number.
fn watch(
    w: &mut SimWorld,
    id: SquadId,
    secs: u32,
    mut each: impl FnMut(&mut SimWorld, u32),
) -> Tally {
    let mut t = Tally::default();
    for n in 0..secs * SIM_TICK_HZ {
        let was = w.squads[&id].setup_progress;
        each(w, n);
        // Nobody is hurt, held down or driven off: only the gun counts.
        for s in w.squads.values_mut() {
            s.models = s.max_models;
            s.hp_per_model = 1e5;
            s.current_model_hp = s.hp_per_model;
            s.model_hps = vec![s.hp_per_model; s.max_models as usize];
            s.suppression = 0.0;
        }
        let cooled = w.squads[&id].shot_cooldown;
        w.step();
        let sq = &w.squads[&id];
        t.ticks += 1;
        t.downs += u32::from(was <= 0.0 && sq.setup_progress > 0.0);
        t.ups += u32::from(was > 0.0 && sq.setup_progress <= 0.0);
        t.ready += u32::from(sq.setup_progress >= 1.0 && sq.packup_timer_secs <= 0.0);
        t.shots += u32::from(sq.shot_cooldown > cooled);
    }
    t
}

fn each_second(n: u32) -> bool {
    n.is_multiple_of(SIM_TICK_HZ)
}

// ---- mortars ----------------------------------------------------------------------------

/// Told to shoot at one squad after another all round it, in the open and between two houses,
/// the mortar never leaves its baseplate, and it fires at every one of them.
#[test]
fn a_mortar_shoots_all_round_without_packing_up() {
    for stem in MORTARS {
        for walled in [false, true] {
            let mut w = field();
            if walled {
                house(&mut w, 9601, 0.0, 4.2, 5.0, 3.0);
                house(&mut w, 9602, 0.0, -4.4, 5.0, 3.0);
            }
            let id = gun(&mut w, stem, 0.0, 0.0, FRAC_PI_2);
            // It may have to be shoved clear first.
            watch(&mut w, id, 12, |_, _| {});
            let marks: Vec<SquadId> = (0..8)
                .map(|k| {
                    let a = k as f32 * PI / 4.0;
                    // Somebody of its side looks on: it does not shoot at what nobody sees.
                    let spotter = target(&mut w, 1 - stem.0, a.psin() * 48.0, a.pcos() * 48.0);
                    w.squads.get_mut(&spotter).unwrap().facing_yaw = a + PI;
                    target(&mut w, stem.0, a.psin() * 34.0, a.pcos() * 34.0)
                })
                .collect();
            w.step();
            for (k, &m) in marks.iter().enumerate() {
                let t = watch(&mut w, id, 14, |w, n| {
                    if each_second(n) {
                        order(w, id, SimCommand::AttackSquad { squad_id: id, target_id: m });
                    }
                });
                assert_eq!((t.ups, t.ready), (0, t.ticks), "{stem:?} {walled} target {k}: {t:?}");
                assert!(t.shots > 0, "{stem:?} {walled} target {k}: {t:?}");
            }
        }
    }
}

/// Nor for a facing or for ground to shell behind it.
#[test]
fn a_mortar_turns_on_its_baseplate() {
    for stem in MORTARS {
        let mut w = field();
        let id = gun(&mut w, stem, 0.0, 0.0, 0.0);
        let t = watch(&mut w, id, 60, |w, n| {
            if n.is_multiple_of(5 * SIM_TICK_HZ) {
                let yaw = n as f32 * 1.7;
                let cmd = if (n / (5 * SIM_TICK_HZ)).is_multiple_of(2) {
                    face(id, (0.0, 0.0), wrap_angle(yaw))
                } else {
                    SimCommand::AttackGround { squad_id: id, x: yaw.psin() * 34.0, z: yaw.pcos() * 34.0 }
                };
                order(w, id, cmd);
            }
        });
        assert_eq!((t.ups, t.ready), (0, t.ticks), "{stem:?}: {t:?}");
        // (The Soviet 120 mm fills the machine guns' role, which has no such order.)
        if squad_can_attack_ground(&w.squads[&id]) {
            assert!(t.shots >= 4, "{stem:?}: {t:?}");
        }
    }
}

// ---- machine guns and anti-tank guns ----------------------------------------------------

/// One order to look the other way, or the same one every second: up once and down once.
#[test]
fn a_gun_told_to_look_elsewhere_goes_up_and_down_once() {
    for stem in [MACHINE_GUNS[0], MACHINE_GUNS[1], GUNS[4]] {
        for repeat in [false, true] {
            let mut w = field();
            let id = gun(&mut w, stem, 0.0, 0.0, 0.0);
            let t = watch(&mut w, id, 40, |w, n| {
                if n == 0 || repeat && each_second(n) {
                    order(w, id, face(id, (0.0, 0.0), 2.4));
                }
            });
            assert_eq!((t.ups, t.downs), (1, 1), "{stem:?} {repeat}: {t:?}");
            assert!(wrap_angle(w.squads[&id].facing_yaw - 2.4).abs() < 0.05, "{stem:?}");
        }
    }
}

/// The AI and an impatient player give an order again and again. A gun that has its target in
/// front of it stays down through all of them.
#[test]
fn a_repeated_order_leaves_a_gun_in_position() {
    for stem in GUNS {
        for kind in 0..3 {
            let mut w = field();
            let id = gun(&mut w, stem, 0.0, 0.0, 0.0);
            // An anti-tank gun would walk on past riflemen.
            w.squads.get_mut(&id).unwrap().prioritize_vehicles = false;
            let foe = target(&mut w, stem.0, 0.0, 30.0);
            let hq = w.buildings.iter().position(|b| b.owner != stem.0).unwrap();
            (w.buildings[hq].x, w.buildings[hq].z) = (4.0, 38.0);
            (w.buildings[hq].hp, w.buildings[hq].max_hp) = (1e6, 1e6);
            let building_id = w.buildings[hq].id;
            let t = watch(&mut w, id, 30, |w, n| {
                if each_second(n) {
                    let cmd = match kind {
                        0 => SimCommand::AttackMove { squad_id: id, x: -8.0, z: 60.0 },
                        1 => SimCommand::AttackSquad { squad_id: id, target_id: foe },
                        _ => SimCommand::AttackBuilding { squad_id: id, building_id },
                    };
                    order(w, id, cmd);
                }
            });
            assert_eq!((t.ups, t.ready), (0, t.ticks), "{stem:?} order {kind}: {t:?}");
        }
    }
}

/// An enemy it is told to shoot stands behind it: it turns round once, however often the order
/// comes, and then shoots.
#[test]
fn a_gun_turns_once_to_the_squad_it_is_told_to_shoot() {
    for stem in [MACHINE_GUNS[0], MACHINE_GUNS[1], GUNS[4]] {
        for gap in [4, 8, 11, 400] {
            let mut w = field();
            let id = gun(&mut w, stem, 0.0, 0.0, 0.0);
            let foe = target(&mut w, stem.0, 5.0, -28.0);
            let t = watch(&mut w, id, 40, |w, n| {
                if n.is_multiple_of(gap) {
                    order(w, id, SimCommand::AttackSquad { squad_id: id, target_id: foe });
                }
            });
            assert_eq!((t.ups, t.downs), (1, 1), "{stem:?} every {gap}: {t:?}");
            assert!(t.shots > 0, "{stem:?} every {gap}: {t:?}");
        }
    }
}

/// Its target walks to and fro over the edge of its range: the gun follows it once, not every
/// time it takes a step back.
#[test]
fn a_target_at_the_edge_of_its_range_does_not_unsettle_a_gun() {
    for stem in GUNS {
        let mut w = field();
        let id = gun(&mut w, stem, 0.0, -60.0, 0.0);
        let far = w.squads[&id].vet_weapon_range_far().min(100.0);
        let foe = target(&mut w, stem.0, 0.0, -60.0 + far);
        order(&mut w, id, SimCommand::AttackSquad { squad_id: id, target_id: foe });
        let t = watch(&mut w, id, 90, |w, n| {
            let z = -60.0 + far + if (n / 24).is_multiple_of(2) { 1.5 } else { -1.5 };
            put(w, foe, 0.0, z, 0.0);
        });
        assert!(t.ups <= 1 && t.downs <= 1, "{stem:?}: {t:?}");
        assert!(t.shots > 0, "{stem:?}: {t:?}");
    }
}

/// On an attack-move an enemy at the edge of sight comes and goes. The gun waits a while before
/// it packs up, instead of doing so each time.
#[test]
fn a_gun_on_an_attack_move_waits_before_it_packs_up_again() {
    for stem in [MACHINE_GUNS[0], MACHINE_GUNS[1]] {
        let mut w = field();
        let id = gun(&mut w, stem, 0.0, 0.0, 0.0);
        let foe = target(&mut w, stem.0, 0.0, 30.0);
        order(&mut w, id, SimCommand::AttackMove { squad_id: id, x: 0.0, z: 90.0 });
        let t = watch(&mut w, id, 60, |w, n| {
            let z = if (n / 12).is_multiple_of(2) { 30.0 } else { 80.0 };
            put(w, foe, 0.0, z, 0.0);
        });
        assert_eq!(t.ups, 0, "{stem:?}: {t:?}");
    }
}

/// Ground in front of its barrel: it lays the barrel there and fires. Ground behind it: it
/// turns round once.
#[test]
fn a_gun_shells_the_ground_inside_its_arc_from_where_it_is() {
    for stem in [MACHINE_GUNS[0], MACHINE_GUNS[1], GUNS[4]] {
        for (yaw, ups) in [(0.35f32, 0), (-0.35, 0), (2.8, 1)] {
            let mut w = field();
            let id = gun(&mut w, stem, 0.0, 0.0, 0.0);
            let t = watch(&mut w, id, 40, |w, n| {
                if each_second(n) {
                    let (x, z) = (yaw.psin() * 28.0, yaw.pcos() * 28.0);
                    order(w, id, SimCommand::AttackGround { squad_id: id, x, z });
                }
            });
            // (Machine guns have no such order.)
            if squad_can_attack_ground(&w.squads[&id]) {
                assert_eq!((t.ups, t.downs), (ups, ups), "{stem:?} {yaw}: {t:?}");
                assert!(t.shots > 0, "{stem:?} {yaw}: {t:?}");
            } else {
                assert_eq!(t.ups, 0, "{stem:?} {yaw}: {t:?}");
            }
        }
    }
}

/// Enemies on both sides of a gun, and an order every second for the one and the other by
/// turns: it stays down most of the time. An anti-tank gun that picks its targets itself shoots.
#[test]
fn a_gun_between_two_enemies_is_not_taken_up_for_each_in_turn() {
    for stem in [MACHINE_GUNS[0], MACHINE_GUNS[1], GUNS[4]] {
        for told in [true, false] {
            let mut w = field();
            let id = gun(&mut w, stem, 0.0, 0.0, 0.0);
            w.squads.get_mut(&id).unwrap().prioritize_vehicles = false;
            let foes = [target(&mut w, stem.0, 28.0, 0.0), target(&mut w, stem.0, -28.0, 0.0)];
            let t = watch(&mut w, id, 120, |w, n| {
                if told && each_second(n) {
                    let target_id = foes[(n / SIM_TICK_HZ % 2) as usize];
                    order(w, id, SimCommand::AttackSquad { squad_id: id, target_id });
                }
            });
            assert!(t.ups <= 10, "{stem:?} {told}: {t:?}");
            assert!(t.ready * 2 >= t.ticks, "{stem:?} {told}: {t:?}");
            // (A machine gun looks for targets only within its arc.)
            if stem == GUNS[4] && !told {
                assert!(t.shots > 5, "{stem:?} {told}: {t:?}");
            }
        }
    }
}

// ---- beside a wall ----------------------------------------------------------------------

/// Between two houses, told every second to look into one of them or to shoot somebody behind
/// it: the gun finds a place, goes down there and stays.
#[test]
fn a_boxed_in_gun_settles() {
    for stem in GUNS {
        for gap in [3.2f32, 3.8, 5.0] {
            for (kind, yaw) in [(0, 0.0f32), (0, 2.0), (1, 0.0), (1, 2.6), (2, 0.4)] {
                let mut w = field();
                // Two long walls with a lane between them.
                house(&mut w, 9603, 0.0, gap * 0.5 + 3.0, 30.0, 3.0);
                house(&mut w, 9604, 0.0, -gap * 0.5 - 3.0, 30.0, 3.0);
                let id = gun(&mut w, stem, 0.0, 0.0, FRAC_PI_2);
                let foe = target(&mut w, stem.0, yaw.psin() * 30.0, yaw.pcos() * 30.0);
                let mut give = |w: &mut SimWorld, n: u32| {
                    if each_second(n) {
                        let cmd = match kind {
                            0 => face(id, (0.0, 0.0), yaw),
                            1 => SimCommand::AttackSquad { squad_id: id, target_id: foe },
                            _ => SimCommand::AttackGround {
                                squad_id: id,
                                x: yaw.psin() * 30.0,
                                z: yaw.pcos() * 30.0,
                            },
                        };
                        order(w, id, cmd);
                    }
                };
                let at = format!("{stem:?}, {gap} m, order {kind} {yaw}");
                let first = watch(&mut w, id, 45, &mut give);
                assert!(first.ups <= 3, "{at}: {first:?}");
                let then = watch(&mut w, id, 45, &mut give);
                assert_eq!((then.ups, then.ready), (0, then.ticks), "{at}: {first:?} {then:?}");
            }
        }
    }
}

/// Friends stand round a gun by a wall, and more of them come past.
#[test]
fn friends_do_not_unsettle_a_gun_beside_a_house() {
    for stem in GUNS {
        for yaw in [0.0, FRAC_PI_2, 2.4] {
            let mut w = field();
            house(&mut w, 9605, 0.0, 6.0, 6.0, 4.0);
            let id = gun(&mut w, stem, 0.0, -8.0, 0.0);
            order(&mut w, id, face(id, (0.0, 0.6), yaw));
            watch(&mut w, id, 30, |_, _| {});
            let at = (w.squads[&id].x, w.squads[&id].z);
            let mates: Vec<SquadId> = (0..3)
                .map(|k| {
                    let m = w.spawn_squad(stem.0, SquadRole::LineInfantry).unwrap();
                    put(&mut w, m, at.0 + k as f32 - 1.0, at.1 - 1.4, 0.0);
                    m
                })
                .collect();
            let t = watch(&mut w, id, 60, |w, n| {
                if n.is_multiple_of(10 * SIM_TICK_HZ) {
                    let side = if (n / (10 * SIM_TICK_HZ)).is_multiple_of(2) { 1.0 } else { -1.0 };
                    let to = (at.0 + side * 12.0, at.1 - 0.5);
                    order(w, mates[0], SimCommand::Move { squad_id: mates[0], x: to.0, z: to.1, facing: None });
                }
            });
            assert_eq!((t.ups, t.ready), (0, t.ticks), "{stem:?} {yaw}: {t:?}");
        }
    }
}
