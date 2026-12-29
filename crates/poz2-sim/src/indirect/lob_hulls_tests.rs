//! The lobbing tank guns (Brummbär, Sherman 105 mm bulldozer, StuG III E, M8 Scott): whatever
//! they shoot at, a shell flies there first. And every casemate gun turns before it shoots the
//! ground.
use std::collections::BTreeMap;

use crate::combat::veterancy_and_ballistics_tests::live;
use crate::movement::infantry_gait_tests::{gap, set_down, stand, steps, world};
use crate::movement::infantry_way_finding_tests::put_house;
use crate::squads::retail_roster_tables::fire_rule;
use crate::vehicles::vehicle_facing::vehicle_casemate_half_arc_rad;
use crate::*;
use poz2_rgd::RgdValue;

const SEC: usize = SIM_TICK_HZ as usize;

const LOBBERS: [(Faction, &str); 4] = [
    (Faction::Wehrmacht, "brummbar_squad_mp"),
    (Faction::UsForces, "m4a3_76mm_sherman_bulldozer_squad_mp"),
    (Faction::Wehrmacht, "stug_iii_e_commander_squad_mp"),
    (Faction::UsForces, "m8a1_hmc_squad_mp"),
];

fn enemy_of(army: Faction) -> Faction {
    if matches!(army, Faction::Wehrmacht | Faction::Okw) {
        Faction::Soviet
    } else {
        Faction::Wehrmacht
    }
}

/// A world without points, and `stem` of player 0 at the origin looking along +z.
fn gunnery(army: Faction, stem: &str) -> (SimWorld, SquadId) {
    let mut w = world(army, enemy_of(army));
    w.points.clear();
    let bp = w.stats.retail_unit_blueprint(stem).expect(stem).clone();
    let id = w.spawn_blueprint(0, bp).expect(stem);
    set_down(&mut w, id, (0.0, 0.0), 0.0);
    w.squads.get_mut(&id).unwrap().retail_squad = stem.to_string();
    (w, id)
}

/// A tank of player 1 at `at` that never shoots back.
fn target_tank(w: &mut SimWorld, at: (f32, f32)) -> SquadId {
    let id = stand(w, 1, SquadRole::LightTank, at, 0.0);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.hold_fire = true;
    // It outlives the test.
    sq.model_hps = vec![5000.0];
    id
}

fn shell_ground(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    w.apply_commands(0, &[SimCommand::AttackGround { squad_id: id, x, z }]);
}

/// The gun's shells in the air.
fn in_flight(w: &SimWorld, gun: SquadId) -> Vec<&ActiveGrenade> {
    let mine = |g: &&ActiveGrenade| g.source_squad == Some(gun);
    w.grenades.iter().filter(mine).collect()
}

/// Step until `gun` has a shell in the air, at most `secs`.
fn wait_for_shell(w: &mut SimWorld, gun: SquadId, secs: usize) -> u32 {
    for _ in 0..secs * SEC {
        w.step();
        if let Some(g) = in_flight(w, gun).first() {
            return g.id;
        }
    }
    panic!("no shell in {secs} s");
}

fn flat_shots(w: &SimWorld, gun: SquadId) -> usize {
    let mine = |s: &&ShotEvent| s.shooter_id == Some(gun) && s.is_cannon;
    w.last_shots.iter().filter(mine).count()
}

fn hp(w: &SimWorld, id: SquadId) -> f32 {
    w.squads[&id].total_hp()
}

fn bunker(at: (f32, f32)) -> FieldDefense {
    FieldDefense {
        id: 77,
        owner: 1,
        team: 1,
        faction: Faction::Wehrmacht,
        kind: FieldDefenseKind::Bunker,
        x: at.0,
        z: at.1,
        yaw: 0.0,
        hp: 5000.0,
        max_hp: 5000.0,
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

/// Attack Ground hit the very point the moment it was ordered. The shell flies now.
#[test]
fn attack_ground_with_a_lob_gun_flies_a_shell() {
    for (army, stem) in LOBBERS {
        let (mut w, id) = gunnery(army, stem);
        let foe = stand(&mut w, 1, SquadRole::LineInfantry, (0.0, 24.0), 0.0);
        w.squads.get_mut(&foe).unwrap().hold_fire = true;
        // The order alone fires.
        w.squads.get_mut(&id).unwrap().hold_fire = true;
        let full = hp(&w, foe);
        shell_ground(&mut w, id, 0.0, 24.0);
        let shell = wait_for_shell(&mut w, id, 20);
        assert_eq!(flat_shots(&w, id), 0, "{stem}: a shot and a shell");
        let arc = w
            .shell_arc(shell)
            .unwrap_or_else(|| panic!("{stem}: no arc"));
        assert!(arc.flight_secs > 0.3 && arc.apex_m > 0.1, "{stem}: {arc:?}");
        let flight = (arc.flight_secs / SIM_DT).ceil() as usize;
        assert_eq!(hp(&w, foe), full, "{stem}: hurt before the shell came down");
        steps(&mut w, flight.saturating_sub(2));
        assert!(
            w.squads.get(&foe).is_some_and(|f| f.total_hp() == full),
            "{stem}: hurt in flight"
        );
        steps(&mut w, 60 * SEC);
        assert!(
            w.squads.get(&foe).is_none_or(|f| f.total_hp() < full),
            "{stem}: a minute of shells hurt no one"
        );
    }
}

/// Told to shell a point beyond its range, a gun drives into range first; one that cannot drive
/// stays silent.
#[test]
fn a_lob_gun_told_to_shell_beyond_its_range_drives_closer() {
    for (army, stem) in LOBBERS {
        let (mut w, id) = gunnery(army, stem);
        set_down(&mut w, id, (0.0, -45.0), 0.0);
        let range = combat::attack_ground::attack_ground_range(&w.squads[&id]);
        let aim = (0.0, -45.0 + range + 12.0);
        let mut stuck = w.clone();
        shell_ground(&mut w, id, aim.0, aim.1);
        wait_for_shell(&mut w, id, 90);
        let from = (w.squads[&id].x, w.squads[&id].z);
        let far = gap(from, aim);
        assert!(
            far <= range + 1.5,
            "{stem} fired from {far:.1} m of {range}"
        );
        assert!(far > range - 6.0, "{stem} went to {far:.1} m of {range}");

        stuck.squads.get_mut(&id).unwrap().engine_destroyed = true;
        shell_ground(&mut stuck, id, aim.0, aim.1);
        for _ in 0..30 * SEC {
            stuck.step();
            assert!(
                in_flight(&stuck, id).is_empty(),
                "{stem} shot beyond its range"
            );
            assert_eq!(flat_shots(&stuck, id), 0, "{stem} shot beyond its range");
        }
    }
}

/// A shell that hits a tank reaches it after its flight, wherever the tank has driven.
#[test]
fn a_brummbar_shell_reaches_a_tank_after_its_flight() {
    for (army, stem) in LOBBERS.into_iter().take(3) {
        let (mut w, id) = gunnery(army, stem);
        // Every round goes home and through.
        let gun = &mut w.squads.get_mut(&id).unwrap().weapon;
        (gun.acc_near, gun.acc_mid, gun.acc_far) = (10.0, 10.0, 10.0);
        (gun.pen_near, gun.pen_mid, gun.pen_far) = (5000.0, 5000.0, 5000.0);
        let damage = gun.damage;
        let foe = target_tank(&mut w, (0.0, 25.0));
        w.apply_commands(
            0,
            &[SimCommand::AttackSquad {
                squad_id: id,
                target_id: foe,
            }],
        );
        let full = hp(&w, foe);
        let shell = wait_for_shell(&mut w, id, 20);
        assert_eq!(hp(&w, foe), full, "{stem}: hurt as the gun fired");
        assert_eq!(flat_shots(&w, id), 0, "{stem}");
        let gone = w.clone();
        // It drives off sideways while the shell is in the air: out of the blast.
        let mut x = 0.0;
        while w.grenades.iter().any(|g| g.id == shell) {
            assert_eq!(hp(&w, foe), full, "{stem}: hurt in flight");
            x += 1.5;
            set_down(&mut w, foe, (x, 25.0), 0.0);
            w.step();
        }
        let took = full - hp(&w, foe);
        assert!(
            (took - damage).abs() < 1.0,
            "{stem}: took {took} of {damage} at {x} m"
        );

        // One that is gone when the shell lands: it bursts where the tank was.
        let mut w = gone;
        w.squads.remove(&foe);
        w.squads.get_mut(&id).unwrap().hold_fire = true;
        steps(&mut w, 5 * SEC);
        assert!(!w.grenades.iter().any(|g| g.id == shell));
    }
}

/// A round that does not go through glances off, and says so.
#[test]
fn a_brummbar_shell_glances_off_a_plate_it_cannot_beat() {
    let (mut w, id) = gunnery(Faction::Wehrmacht, "brummbar_squad_mp");
    let gun = &mut w.squads.get_mut(&id).unwrap().weapon;
    (gun.acc_near, gun.acc_mid, gun.acc_far) = (10.0, 10.0, 10.0);
    gun.deflection_damage_multiplier = 0.5;
    let damage = gun.damage;
    let foe = target_tank(&mut w, (0.0, 25.0));
    let sq = w.squads.get_mut(&foe).unwrap();
    (sq.armor_front, sq.armor_rear) = (1.0e9, 1.0e9);
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: id,
            target_id: foe,
        }],
    );
    let full = hp(&w, foe);
    let shell = wait_for_shell(&mut w, id, 20);
    let mut deflected = false;
    while w.grenades.iter().any(|g| g.id == shell) {
        w.step();
        deflected |= w.tickers.iter().any(|t| t.text == "DEFLECTED!");
    }
    let took = full - hp(&w, foe);
    assert!((took - damage * 0.5).abs() < 1.0, "took {took} of {damage}");
    assert!(deflected);
}

/// A house between the gun and its target takes the shell when it gets there, not at once.
#[test]
fn a_brummbar_shell_shot_at_a_wall_bursts_on_the_wall() {
    let (mut w, id) = gunnery(Faction::Wehrmacht, "brummbar_squad_mp");
    let foe = stand(&mut w, 1, SquadRole::LineInfantry, (0.0, 30.0), 0.0);
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    put_house(&mut w, (0.0, 18.0), (6.0, 3.0));
    let whole = w.world_buildings[0].hp;
    // Straight past the sight check: Attack Ground at the men behind the house.
    shell_ground(&mut w, id, 0.0, 30.0);
    let shell = wait_for_shell(&mut w, id, 20);
    let to = w.shell_arc(shell).unwrap().to;
    assert!(
        to.0.abs() < 0.5 && (14.5..=16.5).contains(&to.1),
        "aimed at {to:?}, not the wall"
    );
    assert_eq!(
        w.world_buildings[0].hp, whole,
        "the wall went before the shell came"
    );
    while w.grenades.iter().any(|g| g.id == shell) {
        w.step();
    }
    assert!(
        w.world_buildings[0].hp < whole,
        "the shell did nothing to the house"
    );
}

/// Bunkers and base buildings take the shell when it lands, once.
#[test]
fn a_brummbar_lobs_at_a_bunker() {
    for ordered in [true, false] {
        let (mut w, id) = gunnery(Faction::UsForces, "m4a3_76mm_sherman_bulldozer_squad_mp");
        w.field_defenses.push(bunker((0.0, 25.0)));
        if ordered {
            assert!(w.order_attack_field_defense(0, id, 77));
        }
        let left = |w: &SimWorld| w.field_defenses.iter().find(|d| d.id == 77).unwrap().hp;
        let (mut shells, mut flying) = (0, None);
        for _ in 0..60 * SEC {
            let (before, landing) = (left(&w), flying);
            w.step();
            assert_eq!(flat_shots(&w, id), 0, "a flat shot (ordered {ordered})");
            flying = in_flight(&w, id).first().map(|g| g.id);
            if flying.is_some() && flying != landing {
                shells += 1;
            }
            let lost = before - left(&w);
            if lost > 0.0 {
                assert!(
                    landing.is_some() && flying != landing,
                    "hurt with no shell landing"
                );
                let damage = w.squads[&id].weapon.damage;
                assert!(lost <= damage * 2.0, "{lost} from one shell of {damage}");
            }
        }
        assert!(
            shells >= 3,
            "{shells} shells in a minute (ordered {ordered})"
        );
        assert!(
            left(&w) < 5000.0,
            "unhurt by {shells} shells (ordered {ordered})"
        );
    }
}

/// So does a base building ordered shelled, and the crew learns from what it takes off it.
#[test]
fn a_brummbar_lobs_at_a_base_building() {
    let (mut w, id) = gunnery(Faction::Wehrmacht, "brummbar_squad_mp");
    let b = w.buildings.iter().find(|b| b.team == 1).unwrap();
    let (bid, bx, bz, whole) = (b.id, b.x, b.z, b.hp);
    let away = (bz.signum() * -26.0, 0.0);
    set_down(
        &mut w,
        id,
        (bx, bz + away.0),
        if away.0 < 0.0 {
            0.0
        } else {
            std::f32::consts::PI
        },
    );
    w.squads.get_mut(&id).unwrap().hold_fire = true;
    // Seen from close by.
    let scout = stand(
        &mut w,
        0,
        SquadRole::LineInfantry,
        (bx + 12.0, bz + away.0),
        0.0,
    );
    w.squads.get_mut(&scout).unwrap().hold_fire = true;
    let xp = w.squads[&id].vet_xp;
    w.apply_commands(
        0,
        &[SimCommand::AttackBuilding {
            squad_id: id,
            building_id: bid,
        }],
    );
    let left = |w: &SimWorld| {
        w.buildings
            .iter()
            .find(|b| b.id == bid)
            .map_or(0.0, |b| b.hp)
    };
    let shell = wait_for_shell(&mut w, id, 30);
    assert_eq!(left(&w), whole, "hurt before the shell came down");
    for _ in 0..60 * SEC {
        w.step();
    }
    assert!(!w.grenades.iter().any(|g| g.id == shell));
    assert!(left(&w) < whole);
    assert!(w.squads[&id].vet_xp > xp, "no experience for it");
}

/// A match saved with a shell in the air goes on as it would have.
#[test]
fn a_lob_in_flight_survives_a_save() {
    let (mut w, id) = gunnery(Faction::Wehrmacht, "brummbar_squad_mp");
    let gun = &mut w.squads.get_mut(&id).unwrap().weapon;
    (gun.acc_near, gun.acc_mid, gun.acc_far) = (10.0, 10.0, 10.0);
    let foe = target_tank(&mut w, (0.0, 25.0));
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: id,
            target_id: foe,
        }],
    );
    wait_for_shell(&mut w, id, 20);
    let mut back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(w.state_hash(), back.state_hash());
    // The shell's vehicle is part of the match.
    let mut lost = w.clone();
    lost.lob_hulls = Default::default();
    assert_ne!(w.state_hash(), lost.state_hash());
    let full = hp(&w, foe);
    for _ in 0..5 * SEC {
        w.step();
        back.step();
        assert_eq!(w.state_hash(), back.state_hash());
    }
    assert!(hp(&back, foe) < full);
}

/// Every gun that sits in the hull turns the hull before it shoots the ground beside it: no
/// shot leaves outside the gun's arc.
#[test]
fn live_every_casemate_pivots_before_attack_ground() {
    let Some(l) = live() else { return };
    let mut seen = BTreeMap::new();
    let mut squads: Vec<_> = l.db.squad_kits.keys().cloned().collect();
    squads.sort();
    for stem in squads {
        let Some(bp) = l.try_blueprint(&stem).filter(|b| b.role.is_vehicle()) else {
            continue;
        };
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        w.stats = l.db.clone();
        w.points.clear();
        let Some(id) = w.spawn_blueprint(0, bp) else {
            continue;
        };
        set_down(&mut w, id, (0.0, 0.0), 0.0);
        let sq = w.squads.get_mut(&id).unwrap();
        sq.retail_squad = stem.clone();
        sq.hold_fire = true;
        let Some(arc) = vehicle_casemate_half_arc_rad(sq).filter(|a| *a < 1.0) else {
            continue;
        };
        if !combat::attack_ground::squad_can_attack_ground(sq) {
            continue;
        }
        let reach = combat::attack_ground::attack_ground_range(sq) * 0.7;
        // Square off the bow.
        shell_ground(&mut w, id, reach, 0.0);
        let mut fired = None;
        for tick in 0..60 * SEC {
            w.step();
            let shot = flat_shots(&w, id) > 0
                || w.last_shots.iter().any(|s| s.shooter_id == Some(id))
                || !in_flight(&w, id).is_empty();
            if shot {
                fired = Some(tick);
                break;
            }
        }
        // A piece that only fires barrages carries a stand-in gun.
        let Some(tick) = fired else {
            let silent = fire_rule(&stem, &w.squads[&id].weapon).is_some_and(|r| !r.auto_target);
            assert!(silent, "{stem} never fired");
            continue;
        };
        let sq = &w.squads[&id];
        let off = wrap_angle(std::f32::consts::FRAC_PI_2 - sq.facing_yaw).abs();
        assert!(
            off <= arc + 0.05,
            "{stem} fired {off} rad off its bow, arc {arc}"
        );
        assert!(tick > 2, "{stem} fired at once");
        seen.insert(stem, tick);
    }
    for stem in [
        "brummbar_squad_mp",
        "stug_iii_squad_mp",
        "su-85_mp",
        "elefant_tank_destroyer_squad_mp",
    ] {
        assert!(
            seen.contains_key(stem),
            "{stem} is not among {:?}",
            seen.keys()
        );
    }
}

/// The guns that lob are the guns whose projectile retail calls artillery, no others: neither
/// "slow" nor "howitzer" makes one.
#[test]
fn live_slow_howitzers_are_the_artillery_projectiles() {
    let Some(l) = live() else { return };
    let mut lobbers = Vec::new();
    let mut bad = Vec::new();
    for stem in l.db.squad_kits.keys() {
        let Some(bp) = l.try_blueprint(stem).filter(|b| b.role.is_vehicle()) else {
            continue;
        };
        let Some(path) = l.weapons.get(&bp.weapon.weapon_stem) else {
            continue;
        };
        let weapon = l.rgd(path);
        let projectile = weapon
            .root
            .get_path(&["weapon_bag", "projectile", "projectile"])
            .and_then(RgdValue::as_str)
            .map(squad_kits::ref_stem)
            .unwrap_or_default();
        let artillery = l.ebps.get(&projectile).is_some_and(|p| {
            l.rgd(p)
                .root
                .get_path(&["projectile_ext", "artillery", "is_artillery"])
                .and_then(RgdValue::as_bool)
                == Some(true)
        });
        let rule = fire_rule(stem, &bp.weapon);
        let lobs = rule.is_some_and(|r| r.lob().is_some());
        // These lob through their barrage or ability alone, or are mortars, which lob anyway.
        let otherwise = rule.is_some_and(|r| !r.auto_target) || bp.weapon.is_mortar;
        if lobs {
            lobbers.push(stem.clone());
        }
        if lobs != artillery && !(artillery && otherwise) {
            bad.push(format!(
                "{stem}: lobs {lobs}, {projectile} artillery {artillery}"
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    for (_, stem) in LOBBERS {
        assert!(
            lobbers.iter().any(|s| s == stem),
            "{stem} is not among {lobbers:?}"
        );
    }
}

/// Repeating the order to shell a defence loads no gun: every click used to fire a shell.
#[test]
fn ordering_the_same_defence_again_does_not_load_the_gun() {
    for (army, stem) in LOBBERS {
        let shells = |every_tick: bool| {
            let (mut w, id) = gunnery(army, stem);
            w.field_defenses.push(bunker((0.0, 25.0)));
            assert!(w.order_attack_field_defense(0, id, 77));
            let first = w.next_fx_id;
            let mut seen = std::collections::BTreeSet::new();
            for _ in 0..15 * SEC {
                if every_tick {
                    assert!(w.order_attack_field_defense(0, id, 77));
                }
                w.step();
                seen.extend(in_flight(&w, id).iter().map(|g| g.id));
            }
            assert!(seen.iter().all(|&s| s >= first));
            seen.len()
        };
        let (once, always) = (shells(false), shells(true));
        assert!(once >= 1, "{stem}");
        assert!(
            always <= once,
            "{stem}: {always} shells, ordered once {once}"
        );
    }
}

/// A gun of the enemy without a crew, at `at`.
fn empty_gun(w: &mut SimWorld, at: (f32, f32)) {
    w.dropped_weapons.push(DroppedWeapon {
        id: 5151,
        role: SquadRole::AtGun,
        faction: Faction::Soviet,
        x: at.0,
        z: at.1,
        hp: 350.0,
        max_hp: 350.0,
        yaw: 0.0,
        display_name: "Gun".into(),
        weapon: None,
        retail_squad: String::new(),
    });
}

fn empty_gun_hp(w: &SimWorld) -> f32 {
    w.dropped_weapons
        .iter()
        .find(|d| d.id == 5151)
        .map_or(0.0, |d| d.hp)
}

/// An empty gun ordered broken takes the shell when it lands, and so do the men beside it.
#[test]
fn a_lob_gun_shells_an_empty_gun() {
    for abandoned in [false, true] {
        for (army, stem) in LOBBERS {
            let (mut w, id) = gunnery(army, stem);
            empty_gun(&mut w, (0.0, 24.0));
            let foe = stand(&mut w, 1, SquadRole::LineInfantry, (1.0, 24.0), 0.0);
            w.squads.get_mut(&foe).unwrap().hold_fire = true;
            // Its machine guns stay out of it.
            w.squads.get_mut(&id).unwrap().coax_mg_cd = 1.0e6;
            let full = hp(&w, foe);
            let order = if abandoned {
                SimCommand::AttackAbandonedWeapon {
                    squad_id: id,
                    weapon_id: 5151,
                }
            } else {
                SimCommand::AttackDrop {
                    squad_id: id,
                    drop_id: 5151,
                }
            };
            w.apply_commands(0, &[order]);
            let shell = wait_for_shell(&mut w, id, 20);
            assert_eq!(flat_shots(&w, id), 0, "{stem}: a shot and a shell");
            while w.grenades.iter().any(|g| g.id == shell) {
                assert_eq!(empty_gun_hp(&w), 350.0, "{stem}: hurt in flight");
                assert_eq!(hp(&w, foe), full, "{stem}: hurt in flight");
                w.step();
            }
            assert!(empty_gun_hp(&w) < 350.0, "{stem}: the shell missed the gun");
            for _ in 0..90 * SEC {
                w.step();
            }
            assert_eq!(empty_gun_hp(&w), 0.0, "{stem}: it never broke");
            let left = w.squads.get(&foe).map_or(0.0, Squad::total_hp);
            assert!(left < full, "{stem}: nobody beside it was hurt");
        }
    }
}
