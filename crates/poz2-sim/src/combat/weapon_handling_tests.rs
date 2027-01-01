//! What a weapon's file says about its aim and its shells is what the match does.
use crate::abilities::execution_audit_tests::{army_of, put, range_world, spawn};
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::construction::emplacement_abilities::EmplacementAbility;
use crate::construction::emplacements_and_repair_tests::emplacement;
use crate::*;
use poz2_rgd::RgdValue;

const HOUSE: u32 = 9100;

fn house(x: f32, z: f32) -> WorldBuilding {
    WorldBuilding {
        id: HOUSE,
        entity_id: HOUSE,
        x,
        z,
        radius: 7.0,
        hp: 5000.0,
        max_hp: 5000.0,
        num_slots: 12,
        num_squad_slots: 1,
        half_w: 6.0,
        half_d: 4.0,
        ..Default::default()
    }
}

/// A gun of `stem` at the origin, a silent `foe` 34 m ahead, and a friend off to the side who
/// sees past whatever stands between them.
fn across(l: &Live, stem: &str, foe: &str) -> (SimWorld, SquadId, SquadId) {
    let mut w = range_world(&l.db, army_of(&l.db, stem), 11);
    let gun = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
    let mark = spawn(&mut w, l, 1, foe, 0.0, 34.0, 0.0).expect(foe);
    w.squads.get_mut(&mark).unwrap().hold_fire = true;
    let eyes = spawn(&mut w, l, 0, stem, 25.0, 30.0, 0.0).unwrap();
    w.squads.get_mut(&eyes).unwrap().hold_fire = true;
    (w, gun, mark)
}

fn hp(w: &SimWorld, id: SquadId) -> f32 {
    w.squads.get(&id).map_or(0.0, Squad::total_hp)
}

/// Health `mark` loses in `secs` while `gun`, held where it stands, attacks it.
fn lost_in(w: &mut SimWorld, gun: SquadId, mark: SquadId, secs: u32) -> f32 {
    let before = hp(w, mark);
    w.apply_commands(0, &[SimCommand::AttackSquad { squad_id: gun, target_id: mark }]);
    for _ in 0..secs * SIM_TICK_HZ {
        let sq = w.squads.get_mut(&gun).unwrap();
        (sq.x, sq.z) = (0.0, 0.0);
        w.step();
    }
    before - hp(w, mark)
}

/// Every weapon a squad is fielded with, or an ability loads, carries the switches, arc and
/// aim time of its own file.
#[test]
fn live_every_weapon_handles_as_its_file_says() {
    let Some(l) = live() else { return };
    let mut weapons: Vec<WeaponStats> = Vec::new();
    for stem in l.db.squad_kits.keys() {
        let Some(bp) = l.try_blueprint(stem) else { continue };
        weapons.push(bp.weapon.clone());
        weapons.extend(bp.secondary_weapons.iter().map(|s| s.weapon.clone()));
        weapons.extend(bp.spawn_weapons.iter().map(|s| s.weapon.clone()));
    }
    for stem in crate::stats::RETAIL_SLOT_WEAPON_STEMS {
        weapons.push(l.db.slot_weapon(stem).expect(stem));
    }
    let (mut checked, mut through, mut short_looks) = (0, 0, 0);
    for w in weapons.iter().filter(|w| !w.weapon_stem.is_empty()) {
        let file = l.rgd(&l.weapons[&w.weapon_stem]);
        let at = |path: &[&str]| file.root.get_path(&[&["weapon_bag"], path].concat());
        let num = |path: &[&str]| at(path).and_then(RgdValue::as_f32).unwrap_or(0.0);
        let flag = |key: &str| at(&["behaviour", key]).and_then(RgdValue::as_bool).unwrap_or(false);
        let h = w.handling.unwrap_or_else(|| panic!("{} was read", w.weapon_stem));
        let stem = &w.weapon_stem;
        assert_eq!(h.ignore_shot_blocking, flag("ignore_shot_blocking"), "{stem}");
        assert_eq!(h.piercing, flag("piercing"), "{stem}");
        assert_eq!(h.post_firing_aim_secs, num(&["aim", "post_firing_aim_time"]), "{stem}");
        assert_eq!(h.left_deg, num(&["tracking", "normal", "max_left"]).abs().min(180.0), "{stem}");
        assert_eq!(h.right_deg, num(&["tracking", "normal", "max_right"]).abs().min(180.0), "{stem}");
        assert_eq!(h.fire_cone_deg, num(&["tracking", "fire_cone_angle"]), "{stem}");
        checked += 1;
        through += u32::from(h.piercing);
        short_looks += u32::from(h.post_firing_aim_secs > 0.0 && h.post_firing_aim_secs < 4.0);
    }
    assert!(checked > 300 && through >= 6 && short_looks > 50, "{checked} {through} {short_looks}");
}

/// The Jagdtiger's piercing shell goes through a house to the tank behind it while the ability
/// runs, and at no other time.
#[test]
fn live_a_jagdtigers_piercing_shell_goes_through_a_house() {
    let Some(l) = live() else { return };
    let (mut w, gun, mark) = across(&l, "jagdtiger_td_squad_mp", "is-2_mp");
    w.world_buildings.push(house(0.0, 17.0));
    // It stands the whole test.
    w.squads.get_mut(&mark).unwrap().model_hps.fill(1.0e5);
    assert_eq!(lost_in(&mut w, gun, mark, 15), 0.0, "its plain shell bursts on the wall");
    let ability = "jagdtiger_piercing_shell_ability_mp";
    w.squads.get_mut(&gun).unwrap().vet_level = 5;
    assert!(w.activate_squad_ability(0, gun, ability, (0.0, 34.0), None, None), "{ability}");
    assert!(lost_in(&mut w, gun, mark, 30) > 0.0, "the piercing shell flies on");
    for _ in 0..8 * SIM_TICK_HZ {
        w.step();
    }
    assert_eq!(lost_in(&mut w, gun, mark, 15), 0.0, "34 s later it is over");
}

/// The 17-pounder's piercing round reaches a tank behind a house; its plain one does not.
#[test]
fn a_seventeen_pounder_shoots_through_houses_with_its_piercing_round() {
    let hurt = |piercing: bool| {
        let mut w = range_world(&ArmyStatsDb::defaults(), Faction::British, 5);
        w.world_buildings.push(house(0.0, 17.0));
        let gun = emplacement(&mut w, FieldDefenseKind::SeventeenPounder, 0.0, 0.0);
        let mark = w.spawn_squad(1, SquadRole::LightTank).unwrap();
        put(&mut w, mark, 0.0, 34.0, 0.0);
        w.squads.get_mut(&mark).unwrap().hold_fire = true;
        w.recon_reveals.push(ReconReveal { team: 0, x: 0.0, z: 34.0, radius: 15.0, remaining_secs: 1.0e6 });
        if piercing {
            let ability = EmplacementAbility::PiercingShot;
            w.apply_commands(0, &[SimCommand::EmplacementAbility { defense_id: gun, ability, x: 0.0, z: 0.0 }]);
        }
        let before = hp(&w, mark);
        for _ in 0..12 * SIM_TICK_HZ {
            if w.squads.contains_key(&mark) {
                put(&mut w, mark, 0.0, 34.0, 0.0);
            }
            w.step();
        }
        before - hp(&w, mark)
    };
    assert_eq!(hurt(false), 0.0);
    assert!(hurt(true) > 0.0);
}

/// A Tulip strike "can smash through any battlefield obstacle" but not "any player owned
/// building": a house of the map does not save the tank behind it, an enemy barracks does.
#[test]
fn live_tulip_rockets_pass_map_houses_and_stop_at_a_base_building() {
    let Some(l) = live() else { return };
    let hurt = |map_house: bool, base: bool| {
        let (mut w, gun, mark) = across(&l, "sherman_firefly_squad_mp", "tiger_squad_mp");
        if map_house {
            w.world_buildings.push(house(0.0, 17.0));
        }
        if base {
            let mut b = w.buildings.iter().find(|b| b.team == 1).cloned().expect("their base");
            (b.id, b.x, b.z) = (70_001, 0.0, 17.0);
            w.buildings.push(b);
        }
        let ability = "firefly_tulip_rocket_barrage_skill_shot_mp";
        let kit = w.squad_kit(&w.squads[&gun]).unwrap().clone();
        for up in &kit.upgrades {
            w.squads.get_mut(&gun).unwrap().installed_upgrades.push(up.stem.clone());
        }
        let gates = kit.ability(ability).unwrap().gates.clone();
        crate::abilities::execution_audit_tests::grant(&mut w, gun, &gates);
        let before = hp(&w, mark);
        assert!(w.activate_squad_ability(0, gun, ability, (0.0, 30.0), None, None));
        before - hp(&w, mark)
    };
    assert!(hurt(false, false) > 0.0, "a clear line");
    assert!(hurt(true, false) > 0.0, "through an ambient house");
    assert_eq!(hurt(false, true), 0.0, "stopped by a building of its enemy");
}

/// A turret goes back to the front when its own gun's `post_firing_aim_time` is over: 2 s for
/// the Comet, 4 s for the Cromwell.
#[test]
fn live_a_turret_looks_where_it_shot_for_as_long_as_its_file_says() {
    let Some(l) = live() else { return };
    for (stem, secs) in [("comet_tank_squad_mp", 2.0f32), ("cromwell_mk4_75mm_squad_mp", 4.0)] {
        let mut w = range_world(&l.db, Faction::British, 3);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
        let sq = w.squads.get_mut(&id).unwrap();
        assert_eq!(sq.weapon.handling.unwrap().post_firing_aim_secs, secs, "{stem}");
        sq.turret_yaw = 1.5;
        sq.gun_crew.turret_idle_ticks = 0;
        let mut turned = 0.0;
        for tick in 1..=6 * SIM_TICK_HZ {
            w.step();
            if (w.squads[&id].turret_yaw - 1.5).abs() > 0.001 {
                turned = tick as f32 * SIM_DT;
                break;
            }
        }
        assert!((turned - secs).abs() <= 0.3, "{stem} turned back after {turned} s");
    }
}
