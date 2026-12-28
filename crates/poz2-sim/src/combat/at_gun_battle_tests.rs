//! Anti-tank guns in a fight: what their shells do to cover and houses, and when they fire.
use crate::abilities::execution_audit_tests::{army_of, range_world, spawn};
use crate::combat::at_gun_handling::squad_at_gun_retail;
use crate::combat::at_guns_and_beacons_tests::finished_defense;
use crate::combat::veterancy_and_ballistics_tests::{Live, live};
use crate::*;

const GUNS: [&str; 6] = [
    "pak40_75mm_at_gun_squad_mp",
    "m1942_zis-3_76mm_at_gun_squad_mp",
    "m1937_53-k_45mm_at_gun_squad_mp",
    "m1_57mm_at_gun_squad_mp",
    "brit_6_pounder_at_gun_squad_mp",
    "raketenwerfer43_88mm_puppchen_antitank_gun_squad_mp",
];

fn enemy_tank(gun: Faction) -> &'static str {
    if matches!(gun, Faction::Wehrmacht | Faction::Okw) {
        "t_34_76_squad_mp"
    } else {
        "panzer_iv_squad_mp"
    }
}

/// Every squad's health and pinning reset, so the fight never ends.
fn mend(w: &mut SimWorld) {
    for s in w.squads.values_mut() {
        s.models = s.max_models;
        s.hp_per_model = 1.0e5;
        s.current_model_hp = s.hp_per_model;
        s.model_hps = vec![s.hp_per_model; s.max_models as usize];
        s.suppression = 0.0;
    }
}

/// A gun at the origin, down and looking north at a tank 34 m off that does not shoot back.
fn duel(l: &Live, stem: &str) -> (SimWorld, SquadId, SquadId) {
    let army = army_of(&l.db, stem);
    let mut w = range_world(&l.db, army, 11);
    w.map_mut().cover.objects.clear();
    let gun = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
    let mark = spawn(&mut w, l, 1, enemy_tank(army), 0.0, 34.0, 0.0).unwrap();
    w.squads.get_mut(&mark).unwrap().hold_fire = true;
    (w, gun, mark)
}

fn run(w: &mut SimWorld, secs: u32) {
    for _ in 0..secs * SIM_TICK_HZ {
        mend(w);
        w.step();
    }
}

// ---- cover ----------------------------------------------------------------------------------

/// A shell that has a tank for its target tears down the sandbags it passes through; the
/// gun's own side's sandbags, and those beside its way, stand.
#[test]
fn shells_tear_down_the_sandbags_in_their_way() {
    let Some(l) = live() else { return };
    for stem in ["pak40_75mm_at_gun_squad_mp", "t_34_85_squad_mp"] {
        let (mut w, _, _) = duel(&l, stem);
        let crossed = finished_defense(&mut w, 1, FieldDefenseKind::Sandbags, 0.0, 17.0, 0.0);
        let beside = finished_defense(&mut w, 1, FieldDefenseKind::Sandbags, 14.0, 17.0, 0.0);
        let own = finished_defense(&mut w, 0, FieldDefenseKind::Sandbags, 0.0, 9.0, 0.0);
        run(&mut w, 25);
        let stands = |id| w.field_defenses.iter().any(|d| d.id == id && !d.destroyed);
        assert!(!stands(crossed), "{stem}: the wall in the way");
        assert!(stands(beside), "{stem}: the wall beside the way");
        assert!(stands(own), "{stem}: its own side's wall");
    }
}

fn fence(id: u32, z: f32, tier: poz2_map::CrushTier, hp: f32) -> poz2_map::CoverObject {
    poz2_map::CoverObject {
        entity_id: id,
        x: 1.5,
        z,
        half_len: 2.5,
        half_depth: 0.2,
        crush_tier: tier,
        hp,
        max_hp: hp,
        ..Default::default()
    }
}

/// A fence crossed off its centre breaks at the first shell; a heavy wall takes several.
#[test]
fn shells_break_the_fences_and_walls_in_their_way() {
    let Some(l) = live() else { return };
    let (mut w, gun, _) = duel(&l, "pak40_75mm_at_gun_squad_mp");
    w.map_mut().cover.objects = vec![
        fence(71, 12.0, poz2_map::CrushTier::Light, 40.0),
        fence(72, 20.0, poz2_map::CrushTier::Heavy, 500.0),
        poz2_map::CoverObject {
            x: 20.0,
            ..fence(73, 12.0, poz2_map::CrushTier::Light, 40.0)
        },
    ];
    let sq = w.squads[&gun].clone();
    let damage = sq.weapon.damage;
    w.shred_cover_on_the_way(&sq, (0.0, 34.0), 0.0);
    let hp = |w: &SimWorld, id| {
        w.map
            .cover
            .objects
            .iter()
            .find(|o| o.entity_id == id)
            .map(|o| o.hp)
    };
    assert_eq!(hp(&w, 71), None, "the fence is gone");
    assert_eq!(hp(&w, 72), Some(500.0 - damage), "the wall is chipped");
    assert_eq!(hp(&w, 73), Some(40.0), "the fence beside the way stands");
    assert!(w.destroyed_props.contains(&71), "the renderer hears of it");
    for _ in 0..3 {
        w.shred_cover_on_the_way(&sq, (0.0, 34.0), 0.0);
    }
    assert_eq!(hp(&w, 72), None, "four shells open the wall");
}

/// Rifles, machine guns and autocannons leave cover alone.
#[test]
fn small_shells_leave_cover_standing() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Wehrmacht, 3);
    for (stem, heavy) in [
        ("grenadier_squad_mp", false),
        ("mg42_heavy_machine_gun_squad_mp", false),
        ("scoutcar_sdkfz222_mp", false),
        ("mortar_team_81mm_mp", false),
        ("panzer_iv_squad_mp", true),
        ("pak40_75mm_at_gun_squad_mp", true),
        ("m1937_53-k_45mm_at_gun_squad_mp", true),
    ] {
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
        assert_eq!(
            crate::combat::cover_shredding::shreds_cover(&w.squads[&id]),
            heavy,
            "{stem}"
        );
    }
}

// ---- houses ---------------------------------------------------------------------------------

fn house(id: u32, x: f32, z: f32, half_w: f32, half_d: f32) -> WorldBuilding {
    WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: half_w.max(half_d),
        hp: 1.0e6,
        max_hp: 1.0e6,
        half_w,
        half_d,
        num_slots: 6,
        num_squad_slots: 1,
        ..Default::default()
    }
}

/// What reaches the tank behind `w`'s buildings in 20 s, ordered or left to itself.
fn hurt_behind(w: &mut SimWorld, l: &Live, gun: SquadId, mark: SquadId, told: bool) -> f32 {
    // A comrade past the house sees what the gun cannot.
    let owner = w.squads[&gun].retail_squad.clone();
    let eyes = spawn(w, l, 0, &owner, 28.0, 30.0, 0.0).unwrap();
    w.squads.get_mut(&eyes).unwrap().hold_fire = true;
    if told {
        w.apply_commands(
            0,
            &[SimCommand::AttackSquad {
                squad_id: gun,
                target_id: mark,
            }],
        );
    }
    let mut hurt = 0.0;
    for _ in 0..20 * SIM_TICK_HZ {
        mend(w);
        let full = w.squads[&mark].total_hp();
        for (id, at) in [(gun, (0.0, 0.0)), (mark, (0.0, 34.0))] {
            let sq = w.squads.get_mut(&id).unwrap();
            (sq.x, sq.z) = at;
            sq.target_pos = None;
            sq.waypoints.clear();
        }
        w.step();
        hurt += full - w.squads.get(&mark).map_or(0.0, Squad::total_hp);
    }
    hurt
}

#[test]
fn no_direct_shell_passes_a_standing_house() {
    let Some(l) = live() else { return };
    for stem in GUNS
        .into_iter()
        .chain(["t_34_85_squad_mp", "panzer_iv_squad_mp"])
    {
        for told in [false, true] {
            // Square in the way, and only its corner across the line of fire.
            for x in [0.0, 5.5] {
                let (mut w, gun, mark) = duel(&l, stem);
                w.world_buildings.push(house(9100, x, 17.0, 6.0, 4.0));
                let hurt = hurt_behind(&mut w, &l, gun, mark, told);
                assert_eq!(hurt, 0.0, "{stem} told={told} house at {x}");
            }
        }
    }
}

/// Base buildings stop shells as houses do, once they are up and while they stand.
#[test]
fn no_direct_shell_passes_a_base_building() {
    let Some(l) = live() else { return };
    let (mut w, gun, mark) = duel(&l, "pak40_75mm_at_gun_squad_mp");
    let mut b = w.buildings[0].clone();
    b.id = 9200;
    (b.x, b.z) = (0.0, 17.0);
    b.build_progress = 1.0;
    b.hp = 1.0e6;
    b.max_hp = 1.0e6;
    w.buildings.push(b);
    assert_eq!(hurt_behind(&mut w, &l, gun, mark, true), 0.0);
    w.buildings.retain(|b| b.id != 9200);
    let sq = w.squads.get_mut(&gun).unwrap();
    sq.facing_yaw = 0.0;
    sq.setup_progress = 1.0;
    assert!(
        hurt_behind(&mut w, &l, gun, mark, true) > 0.0,
        "a clear line"
    );
}

/// A mortar lobs its shells over the same house.
#[test]
fn a_mortar_shell_flies_over_the_house() {
    let Some(l) = live() else { return };
    let (mut w, mortar, mark) = duel(&l, "mortar_team_81mm_mp");
    w.world_buildings.push(house(9100, 0.0, 17.0, 6.0, 4.0));
    w.squads.remove(&mark);
    let men = spawn(&mut w, &l, 1, "conscript_squad_mp", 0.0, 34.0, 0.0).unwrap();
    w.squads.get_mut(&men).unwrap().hold_fire = true;
    assert!(hurt_behind(&mut w, &l, mortar, men, true) > 0.0);
}

// ---- on the move ----------------------------------------------------------------------------

/// Sent hither and thither among enemies all round, with friends in the way: every shot
/// leaves a gun that has not stirred, is down, and is not packing up; and its carriage never
/// turns faster than the retail one.
#[test]
fn a_gun_fires_only_standing_and_turns_at_its_retail_rate() {
    let Some(l) = live() else { return };
    for stem in GUNS {
        let army = army_of(&l.db, stem);
        let mut w = range_world(&l.db, army, 7);
        let gun = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
        spawn(&mut w, &l, 0, stem, 6.0, 4.0, 1.0).unwrap();
        for (x, z) in [(0.0, 40.0), (40.0, 0.0), (-35.0, 10.0), (5.0, -40.0)] {
            let id = spawn(&mut w, &l, 1, enemy_tank(army), x, z, 0.0).unwrap();
            w.squads.get_mut(&id).unwrap().hold_fire = true;
        }
        let rate = squad_at_gun_retail(&w.squads[&gun]).unwrap().rotation_rate;
        let step = rate.to_radians() * SIM_DT + 0.01;
        let mut shots = 0;
        for t in 0..90 * SIM_TICK_HZ {
            // On the way, turned about, sent on, told to look elsewhere: every few seconds.
            let k = t / (10 * SIM_TICK_HZ);
            let to = [(12.0, 6.0), (-8.0, 10.0), (0.0, -9.0)][(k % 3) as usize];
            if t % (10 * SIM_TICK_HZ) == 0 && k % 2 == 1 {
                w.apply_commands(
                    0,
                    &[SimCommand::AttackMove {
                        squad_id: gun,
                        x: to.0,
                        z: to.1,
                    }],
                );
            }
            mend(&mut w);
            let was = w.squads[&gun].clone();
            w.step();
            let sq = &w.squads[&gun];
            let turned = wrap_angle(sq.facing_yaw - was.facing_yaw).abs();
            assert!(turned <= step, "{stem} spun {turned} rad in tick {t}");
            if sq.shot_cooldown <= was.shot_cooldown {
                continue;
            }
            // A new cooldown is a shot, but for the aim a Raketenwerfer takes once down.
            if was.setup_progress < 1.0 {
                continue;
            }
            shots += 1;
            assert_eq!(
                (sq.x, sq.z),
                (was.x, was.z),
                "{stem} fired as it rolled, tick {t}"
            );
            assert!(turned < 1.0e-4, "{stem} fired as it turned, tick {t}");
            assert!(
                sq.setup_progress >= 1.0 && sq.packup_timer_secs <= 0.0,
                "{stem} tick {t}"
            );
            assert!(sq.cur_speed < 0.05, "{stem} tick {t}");
        }
        assert!(shots > 3, "{stem} fired {shots} times");
    }
}

// ---- engines --------------------------------------------------------------------------------

/// Two minutes of shells and rockets, front and rear, on a tank at half its health:
/// its engine runs. Snares and mines are what stops it.
#[test]
fn ordinary_shells_never_damage_an_engine() {
    let Some(l) = live() else { return };
    for (stem, yaw) in [
        ("m1942_zis-3_76mm_at_gun_squad_mp", 0.0),
        ("m1942_zis-3_76mm_at_gun_squad_mp", std::f32::consts::PI),
        ("t_34_85_squad_mp", 0.0),
        ("guards_troops_mp", 0.0),
    ] {
        let mut w = range_world(&l.db, Faction::Soviet, 21);
        for x in [-6.0, 0.0, 6.0] {
            spawn(&mut w, &l, 0, stem, x, 0.0, 0.0).expect(stem);
        }
        let tank = spawn(&mut w, &l, 1, "panzer_iv_squad_mp", 0.0, 25.0, yaw).unwrap();
        w.squads.get_mut(&tank).unwrap().hold_fire = true;
        let mut hits = 0;
        for _ in 0..120 * SIM_TICK_HZ {
            let sq = w.squads.get_mut(&tank).unwrap();
            let half = sq.hp_per_model * 0.55;
            hits += u32::from(sq.model_hps[0] < half - 1.0);
            sq.model_hps[0] = half;
            sq.current_model_hp = half;
            sq.facing_yaw = yaw;
            w.step();
            let sq = w.squads.get(&tank).expect("alive");
            assert!(
                !sq.engine_damaged && !sq.engine_destroyed,
                "{stem} after {hits} hits"
            );
        }
        assert!(hits >= 10, "{stem} hit it {hits} times");
    }
}
