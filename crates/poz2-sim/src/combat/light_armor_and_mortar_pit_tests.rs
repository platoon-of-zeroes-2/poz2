//! Milestone 74 lane B: light-vehicle armor (BUG-398), the mortar pit's second mortar
//! (BUG-396) and the scorecard's live totals (BUG-399). The live tests return early when
//! the install is not mounted.
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::abilities::execution_audit_tests::{put, range_world, spawn};
use crate::*;
use crate::construction::emplacement_abilities::{EmplacementAbility, RoundKind};
use crate::indirect::mortar_pit::*;
use std::f32::consts::PI;

const ENDLESS_HP: f32 = 1.0e7;
const KUBEL: &str = "kubelwagen_squad_mp";

/// Hits and penetrations of `shooter` on a parked `target` that never dies, over `secs`.
/// `behind` turns the target's tail to the gun. Every shot's damage is checked against its
/// own hit and penetration flags by `each(hit, penetrated, damage)`.
struct Volley {
    shots: u32,
    hits: u32,
    pens: u32,
}

#[allow(clippy::too_many_arguments)]
fn fire_at(
    l: &Live,
    army: Faction,
    shooter: &str,
    target: &str,
    dist: f32,
    behind: bool,
    secs: u32,
    mut each: impl FnMut(bool, bool, f32),
) -> Volley {
    let mut w = range_world(&l.db, army, 7400);
    let a = spawn(&mut w, l, 0, shooter, 0.0, 0.0, 0.0).unwrap_or_else(|| panic!("{shooter}"));
    let b = spawn(&mut w, l, 1, target, 0.0, dist, PI).unwrap_or_else(|| panic!("{target}"));
    let mut v = Volley { shots: 0, hits: 0, pens: 0 };
    for _ in 0..secs * SIM_TICK_HZ {
        put(&mut w, b, 0.0, dist, if behind { 0.0 } else { PI });
        let t = w.squads.get_mut(&b).unwrap();
        (t.hold_fire, t.hp_per_model, t.current_model_hp) = (true, ENDLESS_HP, ENDLESS_HP);
        t.model_hps.fill(ENDLESS_HP);
        let s = w.squads.get_mut(&a).unwrap();
        s.shot_cooldown = s.shot_cooldown.min(0.3);
        s.vision_radius = 90.0; // a spotter's eyes
        w.step();
        let dealt = ENDLESS_HP - w.squads[&b].current_model_hp;
        let shots: Vec<_> = w.last_shots.iter().filter(|s| s.team == 0).collect();
        v.shots += shots.len() as u32;
        v.hits += shots.iter().filter(|s| s.hit).count() as u32;
        v.pens += shots.iter().filter(|s| s.hit && s.penetrated).count() as u32;
        if let [one] = shots[..] {
            each(one.hit, one.penetrated, dealt);
        }
    }
    v
}

// ---- BUG-398: light vehicles --------------------------------------------------------------

/// The sim's role says what is a vehicle, for every unit of the archive: nineteen fielded
/// cars and half-tracks carry 10 armor or less, so armor never could.
#[test]
fn live_m74_light_vehicles_are_vehicles_whatever_their_armor() {
    let Some(l) = live() else { return };
    for (stem, front, rear, size) in [
        (KUBEL, 3.0, 1.9, 14.0),
        ("m3a1_scout_car_squad_mp", 3.8, 3.5, 18.0),
        ("universal_carrier_squad_mp", 5.8, 4.1, 16.0),
        ("scoutcar_sdkfz222_mp", 9.0, 4.5, 18.0),
    ] {
        let Some(b) = l.try_blueprint(stem) else {
            panic!("{stem} is fielded");
        };
        assert!(b.role.is_vehicle(), "{stem}: {:?}", b.role);
        assert!((b.armor_front - front).abs() < 0.01, "{stem}: front {}", b.armor_front);
        assert!((b.armor_rear - rear).abs() < 0.01, "{stem}: rear {}", b.armor_rear);
        assert!((b.target_size - size).abs() < 0.01, "{stem}: size {}", b.target_size);
    }
    let soft: Vec<_> = l
        .sbps
        .keys()
        .filter_map(|s| l.try_blueprint(s).map(|b| (s, b)))
        .filter(|(_, b)| !b.role.is_vehicle() && b.armor_front > 10.0)
        .map(|(s, _)| s)
        .collect();
    assert!(soft.is_empty(), "armored infantry: {soft:?}");
}

/// Rifles on a Kübelwagen meet 3.0 armor from the front and 1.9 from behind. It used to
/// count as infantry: the front plate from every side.
#[test]
fn live_m74_rifles_meet_the_kubelwagens_rear_plate() {
    let Some(l) = live() else { return };
    let share = |behind| {
        let v = fire_at(
            &l, Faction::Soviet, "conscript_squad_mp", KUBEL, 10.0, behind, 240, |_, _, _| {},
        );
        println!("behind {behind}: {} shots {} hits {} pens", v.shots, v.hits, v.pens);
        assert!(v.hits > 200, "{} hits", v.hits);
        v.pens as f32 / v.hits as f32
    };
    let pen = l.try_blueprint("conscript_squad_mp").unwrap().weapon.interp_penetration(10.0);
    let (front, rear) = (share(false), share(true));
    println!("front {front} rear {rear} pen {pen}");
    assert!((front - (pen / 3.0).min(1.0)).abs() < 0.07, "front {front}, pen {pen}");
    assert!((rear - (pen / 1.9).min(1.0)).abs() < 0.07, "rear {rear}, pen {pen}");
    assert!(rear > front + 0.1);
}

/// A ZiS-3 (0.06 / 0.05 / 0.04) on a Kübelwagen (size 14) hits 84 %, 70 % and 56 % of the
/// time, and a hit that penetrates deals the shell's damage. A miss flies into the scatter
/// cone: an AP round bursts under 1 m wide, so one that comes down on the car hurts it by its
/// own bands, up to the whole shell, and that is seldom. The car takes 0.8 of every hit (BUG-626, M86). It used to fire infantry rounds, aimed at a soldier the car does not have.
#[test]
fn live_m74_at_gun_hits_a_kubelwagen_as_a_vehicle() {
    let Some(l) = live() else { return };
    let stem = "m1942_zis-3_76mm_at_gun_squad_mp";
    let gun = l.try_blueprint(stem).expect("the ZiS-3 is fielded");
    let w = &gun.weapon;
    assert_eq!([w.acc_near, w.acc_mid, w.acc_far].map(|a| (a * 100.0).round()), [6.0, 5.0, 4.0]);
    for (dist, want) in [(w.range_near.max(8.0), 0.84), (w.range_mid, 0.70), (w.far_breakpoint() - 0.5, 0.56)] {
        let (mut missed, mut grazed) = (0, 0);
        let v = fire_at(&l, Faction::Soviet, stem, KUBEL, dist, false, 400, |hit, pen, dealt| {
            if !hit {
                missed += 1;
                grazed += u32::from(dealt > 0.0);
                assert!(dealt <= w.damage * 0.8 * 1.01, "a miss at {dist} m dealt {dealt}");
            } else if pen {
                assert!(dealt >= w.damage * 0.8 * 0.99, "a hit deals the shell: {dealt}");
            }
        });
        let rate = v.hits as f32 / v.shots as f32;
        println!("{dist} m: {} shots, {rate}, {grazed} of {missed} misses grazed", v.shots);
        assert!(grazed * 5 <= missed, "{grazed} of {missed} misses hurt the car");
        assert!(v.shots > 250 && missed > 0, "{} shots, {missed} missed", v.shots);
        assert!((rate - want).abs() < 0.07, "{dist} m: hit {rate}, retail {want}");
    }
}

// ---- BUG-396: the mortar pit's second mortar ----------------------------------------------

/// A flat British against Wehrmacht match without base guns, and a finished mortar pit of
/// player 0 at the origin.
fn pit_world() -> (SimWorld, u32) {
    let mut w = range_world(&ArmyStatsDb::defaults(), Faction::British, 7410);
    let pit = add_pit(&mut w, Faction::British);
    (w, pit)
}

fn add_pit(w: &mut SimWorld, faction: Faction) -> u32 {
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    let kind = FieldDefenseKind::MortarPit;
    w.field_defenses.push(FieldDefense {
        id,
        owner: 0,
        team: w.players[0].team,
        faction,
        kind,
        x: 0.0,
        z: 0.0,
        yaw: 0.0,
        hp: kind.max_hp(),
        max_hp: kind.max_hp(),
        build_progress: 1.0,
        build_time_secs: 90.0,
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

fn buy(w: &mut SimWorld, pit: u32) {
    w.apply_commands(0, &[SimCommand::UpgradeMortarPit { defense_id: pit }]);
}

/// An enemy squad `z` metres up the range that never dies, moves or shoots, with a friendly
/// spotter beside the pit.
fn endless_foe(w: &mut SimWorld, z: f32) -> SquadId {
    let spotter = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(w, spotter, 6.0, 0.0, 0.0);
    let s = w.squads.get_mut(&spotter).unwrap();
    (s.hold_fire, s.vision_radius) = (true, 120.0);
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    hold_still(w, foe, z);
    foe
}

/// Put `foe` back at `z` with full endless health; returns what it had lost.
fn hold_still(w: &mut SimWorld, foe: SquadId, z: f32) -> f32 {
    put(w, foe, 0.0, z, PI);
    let s = w.squads.get_mut(&foe).unwrap();
    let lost = s.model_hps.iter().map(|h| (ENDLESS_HP - h).max(0.0)).sum();
    s.hold_fire = true;
    s.hp_per_model = ENDLESS_HP;
    s.current_model_hp = ENDLESS_HP;
    s.model_hps.fill(ENDLESS_HP);
    lost
}

/// Shells fired and damage dealt by the pit over `secs`.
fn pit_fire(w: &mut SimWorld, foe: SquadId, z: f32, secs: u32) -> (u32, f32) {
    let (mut shells, mut dealt) = (0, 0.0);
    for _ in 0..secs * SIM_TICK_HZ {
        w.step();
        shells += w.last_shots.iter().filter(|s| s.team == 0).count() as u32;
        dealt += hold_still(w, foe, z);
    }
    (shells, dealt)
}

/// 100 manpower buys the second mortar once; it is manned after 20 s.
#[test]
fn mortar_pit_second_mortar_is_bought_and_manned() {
    let (mut w, pit) = pit_world();
    let idle = w.mortar_pit_second_tube(pit).expect("a British pit sells it");
    assert!(!idle.ordered && !idle.done && idle.progress == 0.0);
    assert_eq!(w.mortar_pit_tubes(pit), 1, "a new pit mans one mortar");

    w.players[0].resources.manpower = 99.0;
    buy(&mut w, pit);
    assert!(!w.mortar_pit_second_tube(pit).unwrap().ordered, "99 manpower is too little");
    w.players[0].resources.manpower = 1000.0;
    w.apply_commands(1, &[SimCommand::UpgradeMortarPit { defense_id: pit }]);
    assert!(!w.mortar_pit_second_tube(pit).unwrap().ordered, "not the enemy's to buy");

    let before = w.players[0].resources.clone();
    let hash = w.state_hash();
    buy(&mut w, pit);
    let after = w.players[0].resources.clone();
    assert_eq!(before.manpower - after.manpower, SECOND_TUBE_COST_MP);
    assert_eq!((before.munitions, before.fuel), (after.munitions, after.fuel));
    assert_ne!(w.state_hash(), hash);
    buy(&mut w, pit);
    assert_eq!(w.players[0].resources.manpower, after.manpower, "once per pit");

    for _ in 0..10 * SIM_TICK_HZ {
        w.step();
    }
    let half = w.mortar_pit_second_tube(pit).unwrap();
    assert!((half.progress - 0.5).abs() < 0.02 && !half.done, "{half:?}");
    assert_eq!(w.mortar_pit_tubes(pit), 1);
    // Saved and loaded mid-work.
    let saved: M74State = serde_json::from_str(&serde_json::to_string(&w.m74).unwrap()).unwrap();
    assert_eq!(saved, w.m74);
    for _ in 0..10 * SIM_TICK_HZ + 1 {
        w.step();
    }
    let done = w.mortar_pit_second_tube(pit).unwrap();
    assert!(done.done && done.progress == 1.0, "{done:?}");
    assert_eq!(w.mortar_pit_tubes(pit), 2);

    // The pit goes, and its second mortar with it.
    let i = w.field_defenses.iter().position(|d| d.id == pit).unwrap();
    w.field_defenses[i].hp = 0.0;
    w.field_defenses[i].destroyed = true;
    w.step();
    assert!(w.mortar_pit_second_tube(pit).is_none() && w.m74.second_tubes.is_empty());

    // Nothing else sells one: not an unfinished pit, not another army's.
    let site = add_pit(&mut w, Faction::British);
    w.field_defenses.last_mut().unwrap().build_progress = 0.5;
    let soviet = add_pit(&mut w, Faction::Soviet);
    for id in [site, soviet] {
        buy(&mut w, id);
        assert!(w.mortar_pit_second_tube(id).is_none());
    }
    assert!(w.m74.second_tubes.is_empty());
}

/// The second mortar nearly doubles the pit's auto-fire: one shell per 10.3 s from the
/// first tube and one per 11.3 s from the second, between 25 and 85 m.
#[test]
fn mortar_pit_second_mortar_doubles_the_auto_fire() {
    let secs = 600;
    let run = |twin: bool| {
        let (mut w, pit) = pit_world();
        if twin {
            buy(&mut w, pit);
            for _ in 0..=(SECOND_TUBE_SECS * SIM_TICK_HZ as f32) as u32 {
                w.step();
            }
            assert_eq!(w.mortar_pit_tubes(pit), 2);
        }
        let foe = endless_foe(&mut w, 60.0);
        pit_fire(&mut w, foe, 60.0, secs)
    };
    let ((one, dmg_one), (two, dmg_two)) = (run(false), run(true));
    println!("one mortar: {one} shells, {dmg_one:.0} damage; two: {two}, {dmg_two:.0}");
    let rate = |cycle: f32| secs as f32 / cycle;
    let want_one = rate(PIT_TUBE_CYCLE_SECS[0]);
    let want_two = want_one + rate(PIT_TUBE_CYCLE_SECS[1]);
    assert!((one as f32 - want_one).abs() <= 2.0, "{one} shells, retail {want_one:.0}");
    assert!((two as f32 - want_two).abs() <= 3.0, "{two} shells, retail {want_two:.0}");
    let gain = dmg_two / dmg_one;
    assert!((1.4..2.6).contains(&gain), "damage x{gain:.2}");

    // Its reach: nothing inside 25 m, nothing past 85 m.
    for (z, fires) in [(20.0, false), (30.0, true), (80.0, true), (90.0, false)] {
        let (mut w, _) = pit_world();
        let foe = endless_foe(&mut w, z);
        assert_eq!(pit_fire(&mut w, foe, z, 15).0 > 0, fires, "{z} m");
    }
}

/// Barrages fire three light or four heavy shells per manned mortar.
#[test]
fn mortar_pit_barrages_fire_from_every_manned_mortar() {
    for (ability, per_tube, kind) in [
        (EmplacementAbility::MortarBarrage, 3, RoundKind::MortarHe),
        (EmplacementAbility::MortarHeavyBarrage, 4, RoundKind::MortarHeavyHe),
    ] {
        let run = |twin: bool| {
            let (mut w, pit) = pit_world();
            // The 10 lb shells come with Anvil or Hammer (Milestone 85, BUG-511).
            w.players[0]
                .building_techs
                .insert(BuildingTech::BritishAnvilSpec);
            if twin {
                buy(&mut w, pit);
                w.m74.second_tubes.get_mut(&pit).unwrap().build_left = 0.0;
            }
            let foe = endless_foe(&mut w, 60.0);
            w.m66.hold_fire.insert(pit);
            let fire = SimCommand::EmplacementAbility { defense_id: pit, ability, x: 0.0, z: 60.0 };
            w.apply_commands(0, &[fire]);
            assert!(w.m66.rounds.iter().all(|r| r.kind == kind));
            let n = w.m66.rounds.len();
            let last = w
                .m66
                .rounds
                .iter()
                .map(|r| r.delay_secs)
                .fold(0.0, f32::max);
            // The second tube reloads its 10 lb shells for 6 s, the first for 4 s.
            assert!((15.0..36.0).contains(&last), "{ability:?} lasts {last} s");
            let (_, dealt) = pit_fire(&mut w, foe, 60.0, 38);
            assert!(w.m66.rounds.is_empty(), "every shell landed");
            (n, dealt)
        };
        let ((one, dmg_one), (two, dmg_two)) = (run(false), run(true));
        println!("{ability:?}: {one} shells {dmg_one:.0}, {two} shells {dmg_two:.0}");
        assert_eq!((one, two), (per_tube, per_tube * 2), "{ability:?}");
        assert!(dmg_two > dmg_one * 1.3, "{ability:?}: {dmg_one} then {dmg_two}");
    }
}

/// The module's numbers are the archive's.
#[test]
fn live_m74_mortar_pit_numbers_are_the_archives() {
    let Some(l) = live() else { return };
    let up = l.rgd("attrib/upgrade/british/items/mortar_pit_second_mortar.rgd");
    let f = |r: &RgdFile, p: &[&str]| {
        r.root.get_path(p).and_then(RgdValue::as_f32).unwrap_or_else(|| panic!("{p:?}"))
    };
    let cost = |k: &str| f(&up, &["upgrade_bag", "time_cost", "cost", k]);
    assert_eq!(
        [cost("manpower"), cost("munition"), cost("fuel")],
        [SECOND_TUBE_COST_MP, 0.0, 0.0]
    );
    assert_eq!(f(&up, &["upgrade_bag", "time_cost", "time_seconds"]), SECOND_TUBE_SECS);
    let gun = pit_mortar();
    for (i, cycle) in PIT_TUBE_CYCLE_SECS.iter().enumerate() {
        let stem = format!("brit_3_inch_mortar_{}_auto_light_he_mp", i + 1);
        let file = l.rgd(&l.weapons[&stem]);
        let g = |p: &[&str]| f(&file, &[&["weapon_bag"], p].concat());
        let aim = g(&["aim", "fire_aim_time", "max"]);
        let total = aim
            + g(&["fire", "wind_up"])
            + g(&["fire", "wind_down"])
            + g(&["cooldown", "duration", "max"])
            + g(&["reload", "duration", "max"]);
        assert!((total - cycle).abs() < 0.01, "{stem}: {total} s a shell, {cycle} here");
        assert_eq!(g(&["damage", "max"]), gun.damage);
        assert_eq!([g(&["range", "min"]), g(&["range", "max"])], [PIT_RANGE_MIN_M, PIT_RANGE_MAX_M]);
        assert_eq!(g(&["area_effect", "area_info", "radius"]), gun.aoe_radius);
        assert_eq!(g(&["scatter", "angle_scatter"]), gun.scatter_angle_deg);
        assert_eq!(g(&["scatter", "distance_scatter_max"]), gun.scatter_distance_max);
    }
}

// ---- BUG-399: the scorecard's live totals --------------------------------------------------

/// Income counts as gathered; the starting bank does not, and neither does spending.
#[test]
fn match_stats_count_the_resources_a_player_gathers() {
    let (mut w, _) = pit_world();
    assert_eq!(w.match_stats.players[0].manpower_gathered, 0.0, "the bank is not income");
    let bank = w.players[0].resources.clone();
    for _ in 0..60 * SIM_TICK_HZ {
        w.step();
    }
    let (now, st) = (w.players[0].resources.clone(), w.match_stats.players[0].clone());
    assert!(st.manpower_gathered > 90.0, "{}", st.manpower_gathered);
    assert!(st.munitions_gathered > 0.0 && st.fuel_gathered > 0.0);
    for (gathered, banked) in [
        (st.manpower_gathered, now.manpower - bank.manpower),
        (st.munitions_gathered, now.munitions - bank.munitions),
        (st.fuel_gathered, now.fuel - bank.fuel),
    ] {
        assert!((gathered - banked).abs() < 1.0, "gathered {gathered}, banked {banked}");
    }
    let spent = w.match_stats.players[0].manpower_gathered;
    let pit = w.field_defenses[0].id;
    buy(&mut w, pit);
    assert_eq!(w.match_stats.players[0].manpower_gathered, spent);
    // An older save has no such fields.
    let mut old = serde_json::to_value(&st).unwrap();
    for k in ["squads_wiped", "manpower_gathered", "munitions_gathered", "fuel_gathered"] {
        assert!(old.as_object_mut().unwrap().remove(k).is_some(), "{k}");
    }
    let old: PlayerMatchStats = serde_json::from_value(old).unwrap();
    assert_eq!((old.squads_wiped, old.manpower_gathered), (0, 0.0));
}

/// A wiped squad is one wipe for whoever finished it, however it died; soldiers killed
/// short of that are none, and nor are one's own.
#[test]
fn match_stats_count_wiped_squads() {
    let (mut w, _) = pit_world();
    let mine = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, mine, 60.0, 60.0, 0.0);
    let source = DamageSource::from_squad(&w.squads[&mine]);
    let foe = |w: &mut SimWorld, pid, x: f32| {
        let id = w.spawn_squad(pid, SquadRole::LineInfantry).unwrap();
        put(w, id, x, 0.0, 0.0);
        id
    };
    let wipes = |w: &SimWorld| w.match_stats.players.iter().map(|p| p.squads_wiped).collect::<Vec<_>>();

    let a = foe(&mut w, 1, -60.0);
    let one_man = w.squads[&a].hp_per_model;
    assert!(!w.hurt_and_record(a, one_man, &source));
    assert_eq!(wipes(&w), [0, 0], "a wounded squad is no wipe");
    while !w.hurt_and_record(a, 1.0e6, &source) {
        assert!(w.squads[&a].models > 0, "one soldier a round");
    }
    w.cleanup_dead_squads(vec![a]);
    assert_eq!(wipes(&w), [1, 0]);

    // A blast wipes two at once.
    let (b, c) = (foe(&mut w, 1, -60.0), foe(&mut w, 1, -58.0));
    w.apply_aoe_blast_hit(
        -59.0, 0.0, 12.0, 1.0e6, 0.0, Some(&source), 0.0, Default::default(), None,
    );
    assert!(!w.squads.contains_key(&b) && !w.squads.contains_key(&c));
    assert_eq!(wipes(&w), [3, 0]);

    // Friendly fire is nobody's wipe.
    let own = foe(&mut w, 0, -60.0);
    while !w.hurt_and_record(own, 1.0e6, &source) {}
    assert_eq!(wipes(&w), [3, 0]);
}

/// A destroyed light vehicle is a vehicle on the scorecard, not a soldier.
#[test]
fn live_m74_a_destroyed_kubelwagen_is_a_vehicle_kill() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 7411);
    let gun = spawn(&mut w, &l, 0, "conscript_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let car = spawn(&mut w, &l, 1, KUBEL, 0.0, 20.0, 0.0).unwrap();
    let source = DamageSource::from_squad(&w.squads[&gun]);
    assert!(w.hurt_and_record(car, 1.0e6, &source));
    let st = &w.match_stats.players[0];
    assert_eq!((st.squads_wiped, st.units_killed), (1, 1));
    let rows: Vec<_> = st.unit_stats.values().filter(|u| u.vehicle_kills > 0).collect();
    assert_eq!(rows.len(), 1, "{:?}", st.unit_stats);
}

/// Soldiers a tank runs over count for its owner.
#[test]
fn match_stats_count_crushed_soldiers() {
    let mut w = range_world(&ArmyStatsDb::defaults(), Faction::Soviet, 7412);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let foe = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, tank, 0.0, -10.0, 0.0);
    put(&mut w, foe, 0.0, 0.0, PI);
    w.squads.get_mut(&tank).unwrap().hold_fire = true;
    assert!(w.squads[&tank].can_crush_infantry());
    let men = w.squads[&foe].models;
    for i in 0..4 * SIM_TICK_HZ {
        let Some(f) = w.squads.get_mut(&foe) else { break };
        (f.hold_fire, f.suppression_status) = (true, SuppressionStatus::Pinned);
        f.suppression = 1.0;
        let t = w.squads.get_mut(&tank).unwrap();
        (t.x, t.z) = (0.0, -10.0 + 5.0 * i as f32 * SIM_DT);
        t.cur_speed = 5.0;
        t.facing_yaw = 0.0;
        w.step();
    }
    let left = w.squads.get(&foe).map_or(0, |f| f.models);
    let st = &w.match_stats.players[0];
    assert!(left < men, "nobody was run over");
    assert_eq!(st.units_killed, men - left);
    assert_eq!(st.squads_wiped, u32::from(left == 0));
    assert!(st.damage_dealt > 0.0);
}

/// Mark Vehicle finds and marks any vehicle, not only tanks, and no infantry.
#[test]
fn mark_vehicle_marks_light_vehicles_and_tank_destroyers() {
    for (role, marked) in [
        (SquadRole::ScoutVehicle, true),
        (SquadRole::Halftrack, true),
        (SquadRole::TankDestroyer, true),
        (SquadRole::LightTank, true),
        (SquadRole::LineInfantry, false),
    ] {
        let mut w = range_world(&ArmyStatsDb::defaults(), Faction::Soviet, 7413);
        w.players[0].commander = Some(CommanderId::GuardMotor);
        w.players[0].command_points = 20;
        let foe = w.spawn_squad(1, SquadRole::LightTank).unwrap();
        put(&mut w, foe, 0.0, 20.0, PI);
        w.squads.get_mut(&foe).unwrap().role = role;
        let armor = w.squads[&foe].armor_front;
        let order = SimCommand::UseCommanderAbility { ability: CommanderAbilityKind::MarkVehicle, x: 0.0, z: 20.0 };
        w.apply_commands(0, &[order]);
        let left = w.squads[&foe].armor_front / armor;
        assert!((left - if marked { 0.72 } else { 1.0 }).abs() < 0.001, "{role:?}: armor x{left}");
    }
}
