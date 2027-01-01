//! BUG-674: every gun a vehicle mounts lays as far to either side as its retail weapon file
//! says, and the vehicle's machine guns fire inside that arc and nowhere else.
use poz2_map::portable_math::PortableMath;
use super::commanders::commander_cards_tests::each;
use super::abilities::execution_audit_tests::{army_of, foe_of, put, range_world, spawn};
use super::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::vehicles::secondary_weapons_and_visuals_tests::body_entity;
use crate::vehicles::vehicle_secondary_weapons::{GunUnlock, SecondaryMount};
use crate::vehicle_arcs::{main_gun_half_arc_deg, retail_gun_arc_deg};
use poz2_rgd::RgdValue;

/// `(max_left, max_right, fire_cone_angle)` of weapon `stem` in the archive.
fn retail(l: &Live, stem: &str) -> Option<(f32, f32, f32)> {
    let file = l.rgd(l.weapons.get(stem)?);
    let num = |keys: &[&str]| file.root.get_path(keys).and_then(RgdValue::as_f32);
    Some((
        num(&["weapon_bag", "tracking", "normal", "max_left"])?.abs(),
        num(&["weapon_bag", "tracking", "normal", "max_right"])?.abs(),
        num(&["weapon_bag", "tracking", "fire_cone_angle"]).unwrap_or(0.0),
    ))
}

fn vehicles(l: &Live) -> Vec<String> {
    let mut out: Vec<String> =
        l.db.squad_kits
            .keys()
            .filter(|s| l.sbps.get(*s).is_some_and(|p| p.contains("/vehicles/")))
            .cloned()
            .collect();
    out.sort();
    out
}

#[test]
fn live_every_vehicle_gun_keeps_its_retail_arc() {
    let Some(l) = live() else { return };
    let mut wrong = Vec::new();
    let mut checked = 0;
    for stem in vehicles(&l) {
        let mut w = range_world(&l.db, army_of(&l.db, &stem), 1);
        let Some(id) = spawn(&mut w, &l, 0, &stem, 0.0, 0.0, 0.0) else {
            continue;
        };
        let sq = &w.squads[&id];
        if !sq.role.is_vehicle() {
            continue;
        }
        let guns = std::iter::once(&sq.weapon.weapon_stem)
            .chain(sq.secondary_weapons.iter().map(|s| &s.weapon_stem));
        for gun in guns.filter(|g| !g.is_empty()) {
            let Some((left, right, _)) = retail(&l, gun) else {
                continue;
            };
            checked += 1;
            let ours = retail_gun_arc_deg(gun).map_or((180.0, 180.0), |(l, r, _)| (l, r));
            if (ours.0 - left.min(180.0)).abs() > 0.5 || (ours.1 - right.min(180.0)).abs() > 0.5 {
                wrong.push(format!("{stem} {gun}: {ours:?}, retail {left} {right}"));
            }
        }
    }
    assert!(checked > 150, "{checked} guns");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn casemates_and_cars_lay_their_gun_over_the_bow_only() {
    let Some(l) = live() else { return };
    for (stem, deg) in [
        ("su-85_mp", 15.0),
        ("su-76m_mp", 5.0),
        ("isu-152_mp", 15.0),
        ("stug_iii_squad_mp", 15.0),
        ("jagdpanzer_tank_destroyer_squad_mp", 15.0),
        ("elefant_tank_destroyer_squad_mp", 15.0),
        ("jagdtiger_td_squad_mp", 8.0),
        ("brummbar_squad_mp", 25.0),
        ("kubelwagen_squad_mp", 30.0),
        ("m3a1_scout_car_squad_mp", 35.0),
        ("sdkfz_251_halftrack_squad_mp", 35.0),
    ] {
        let mut w = range_world(&l.db, army_of(&l.db, stem), 1);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
        let got = main_gun_half_arc_deg(&w.squads[&id]);
        assert_eq!(got, Some(deg), "{stem}");
    }
    for stem in [
        "scoutcar_sdkfz222_mp",
        "panzer_iv_squad_mp",
        "m10_tank_destroyer_squad_mp",
    ] {
        let mut w = range_world(&l.db, army_of(&l.db, stem), 1);
        let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
        assert_eq!(main_gun_half_arc_deg(&w.squads[&id]), None, "{stem}");
    }
}

/// JD's Kubelwagen: driving past a squad on its flank it holds its fire; ahead it shoots.
#[test]
fn a_kubelwagen_does_not_shoot_out_of_its_side_window() {
    let Some(l) = live() else { return };
    let fires = |foe: (f32, f32), drive: bool| {
        let mut w = range_world(&l.db, Faction::Okw, 4);
        let car = spawn(&mut w, &l, 0, "kubelwagen_squad_mp", 0.0, -30.0, 0.0).unwrap();
        let mark = spawn(&mut w, &l, 1, "conscript_squad_mp", foe.0, foe.1, 0.0).unwrap();
        let sq = w.squads.get_mut(&mark).unwrap();
        sq.shot_cooldown = 1.0e6;
        if drive {
            w.apply_commands(
                0,
                &[SimCommand::Move {
                    squad_id: car,
                    x: 0.0,
                    z: 60.0,
                    facing: None,
                }],
            );
        }
        let mut worst = 0.0f32;
        let mut shots = 0;
        for _ in 0..10 * SIM_TICK_HZ {
            w.step();
            let c = &w.squads[&car];
            for s in w.last_shots.iter().filter(|s| s.team == 0) {
                shots += 1;
                let yaw = (s.to.0 - s.from.0).patan2(s.to.1 - s.from.1);
                worst = worst.max(wrap_angle(yaw - c.facing_yaw).abs().to_degrees());
            }
            if drive && c.z > -5.0 {
                break;
            }
        }
        (shots, worst)
    };
    let (shots, worst) = fires((0.0, -5.0), false);
    assert!(shots > 0, "it shoots at what is ahead");
    assert!(worst <= 32.0, "{worst}");
    // Abeam while it drives past: never more than its 30 degrees off the bow.
    let (_, worst) = fires((22.0, -18.0), true);
    assert!(worst <= 32.0, "fired {worst} degrees off the bow");
}

/// Each machine gun and other secondary fires at infantry that stands inside its arc and
/// range, and never at infantry outside of it.
#[test]
fn live_secondary_guns_fire_inside_their_arc_and_range_only() {
    let Some(l) = live() else { return };
    let stems = vehicles(&l);
    let faults: Vec<String> = each(&stems, |stem| {
        let mut out = Vec::new();
        let army = army_of(&l.db, stem);
        let foe = if foe_of(army) == Faction::Soviet {
            "conscript_squad_mp"
        } else {
            "grenadier_squad_mp"
        };
        let mut probe = range_world(&l.db, army, 1);
        let Some(id) = spawn(&mut probe, &l, 0, stem, 0.0, 0.0, 0.0) else {
            return out;
        };
        let guns = probe.squads[&id].secondary_weapons.clone();
        for (gi, gun) in guns.iter().enumerate() {
            // Guns a purchase brings, grenades and rounds that need a click are another
            // matter; a machine gun fires on its own.
            let mg = [
                "mg34", "mg42", "30cal", "50cal", "dt_", "besa", "vickers", "bren", "dshk",
                // The Soviet bow and coaxial guns have no maker in their names.
                "coaxial", "coaxil", "vehicle_hull", "hull_gun",
            ]
            .iter()
            .any(|k| gun.weapon_stem.contains(k));
            if !mg || gun.required_upgrade.is_some() {
                continue;
            }
            let range = gun.weapon.range_far;
            let mut spoke = false;
            for step in 0..12 {
                let yaw = (step as f32 * 30.0).to_radians();
                let dist = range * 0.6;
                let mut w = range_world(&l.db, army, 2);
                let id = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0).unwrap();
                let (x, z) = (yaw.psin() * dist, yaw.pcos() * dist);
                let mark = spawn(&mut w, &l, 1, foe, x, z, 0.0).unwrap();
                for _ in 0..24 {
                    // Neither hull nor turret turns to help, and the target lives.
                    put(&mut w, id, 0.0, 0.0, 0.0);
                    put(&mut w, mark, x, z, 0.0);
                    w.squads.get_mut(&id).unwrap().shot_cooldown = 1.0e6;
                    let m = w.squads.get_mut(&mark).unwrap();
                    m.shot_cooldown = 1.0e6;
                    m.hp_per_model = 1.0e6;
                    m.model_hps.fill(1.0e6);
                    let sq = &w.squads[&id];
                    let before = sq.secondary_bears(&sq.secondary_weapons[gi], yaw);
                    w.step();
                    // A gun on another gun turns with it, within the tick.
                    let sq = &w.squads[&id];
                    let inside = before || sq.secondary_bears(&sq.secondary_weapons[gi], yaw);
                    let fired = w
                        .last_shots
                        .iter()
                        .any(|s| s.team == 0 && s.weapon_stem.as_str() == gun.weapon_stem);
                    spoke |= fired;
                    if fired && !inside {
                        out.push(format!("{stem} {} fired at {step}x30", gun.weapon_stem));
                        break;
                    }
                }
            }
            if !spoke {
                out.push(format!("{stem} {} never fired", gun.weapon_stem));
            }
        }
        out
    })
    .into_iter()
    .flatten()
    .collect();
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

// ---- issue #98: both machine guns, and whose shot it was -----------------------------------

/// A T-34/76 fires its coaxial and its bow gun together at infantry ahead of it, and each
/// burst goes out round by round for as long as retail says it lasts.
#[test]
fn live_issue98_a_t34_fires_its_coaxial_and_hull_guns_together() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Soviet, 98);
    let tank = spawn(&mut w, &l, 0, "t_34_76_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let men = spawn(&mut w, &l, 1, "volksgrenadier_squad_mp", 0.0, 18.0, 0.0).unwrap();
    let guns: Vec<(u8, SecondaryMount)> =
        w.squads[&tank].secondary_weapons.iter().map(|g| (g.hardpoint, g.mount)).collect();
    let of = |mount| guns.iter().find(|g| g.1 == mount).unwrap_or_else(|| panic!("{guns:?}")).0;
    let (coax, hull) = (of(SecondaryMount::Coaxial), of(SecondaryMount::Hull));
    let (mut together, mut late) = (false, BTreeMap::<u8, u32>::new());
    let mut sums = BTreeMap::<u8, (u32, u32)>::new();
    let mut late_hits = 0u32;
    for _ in 0..12 * SIM_TICK_HZ {
        put(&mut w, tank, 0.0, 0.0, 0.0);
        put(&mut w, men, 0.0, 18.0, 0.0);
        let m = w.squads.get_mut(&men).unwrap();
        m.hold_fire = true;
        m.model_hps.fill(1.0e6);
        w.step();
        let mut now = BTreeSet::new();
        for (i, s) in w.last_shots.iter().enumerate() {
            let Some(hp) = s.hardpoint.filter(|hp| s.shooter_id == Some(tank) && (*hp == coax || *hp == hull))
            else {
                continue;
            };
            now.insert(hp);
            let r = w.last_burst_rounds.iter().find(|r| r.shot_index == i).expect("its rounds");
            if r.follow_up {
                late_hits += u32::from(s.hit);
                *late.entry(hp).or_default() += 1;
                sums.get_mut(&hp).unwrap().0 += r.rounds;
            } else {
                if let Some((sum, burst)) = sums.insert(hp, (r.rounds, r.rounds_in_burst)) {
                    assert_eq!(sum, burst, "hardpoint {hp}: a whole burst");
                }
            }
        }
        together |= now.len() == 2;
    }
    assert!(together, "never at once");
    assert!(late_hits > 0, "a burst's rounds land as it fires them");
    assert!(late.len() == 2 && late.values().all(|n| *n > 4), "{late:?}");
}

/// Every shot a vehicle fires names the vehicle and the hardpoint of the gun that fired it.
#[test]
fn live_issue98_every_vehicle_shot_names_its_shooter_and_hardpoint() {
    let Some(l) = live() else { return };
    let stems = vehicles(&l);
    let results: Vec<(usize, Vec<String>)> = each(&stems, |stem| {
        let mut out = Vec::new();
        let army = army_of(&l.db, stem);
        let foe = if foe_of(army) == Faction::Soviet { "conscript_squad_mp" } else { "grenadier_squad_mp" };
        let mut w = range_world(&l.db, army, 3);
        let Some(id) = spawn(&mut w, &l, 0, stem, 0.0, 0.0, 0.0) else {
            return (0, out);
        };
        if !w.squads[&id].role.is_vehicle() {
            return (0, out);
        }
        let men = spawn(&mut w, &l, 1, foe, 0.0, 18.0, 0.0).unwrap();
        let mut shots = 0;
        for _ in 0..8 * SIM_TICK_HZ {
            put(&mut w, men, 0.0, 18.0, 0.0);
            let m = w.squads.get_mut(&men).unwrap();
            m.hold_fire = true;
            m.model_hps.fill(1.0e6);
            w.step();
            let sq = &w.squads[&id];
            for s in w.last_shots.iter().filter(|s| s.team == 0) {
                shots += 1;
                let gun = s.hardpoint.and_then(|hp| {
                    if hp == sq.main_hardpoint() {
                        return Some(sq.weapon.weapon_stem.as_str());
                    }
                    sq.secondary_weapons
                        .iter()
                        .find(|g| g.hardpoint == hp && g.weapon_stem == s.weapon_stem.as_str())
                        .map(|g| g.weapon_stem.as_str())
                        .or_else(|| {
                            (hp == sq.main_hardpoint() + 1)
                                .then(|| sq.slot_weapons.first().map(|g| g.weapon.weapon_stem.as_str()))?
                        })
                });
                if s.shooter_id != Some(id) || gun != Some(s.weapon_stem.as_str()) {
                    out.push(format!(
                        "{stem}: {} by {:?} at {:?}, which holds {gun:?}",
                        s.weapon_stem.as_str(), s.shooter_id, s.hardpoint
                    ));
                }
            }
        }
        out.dedup();
        out.truncate(3);
        (shots, out)
    });
    let armed = results.iter().filter(|r| r.0 > 0).count();
    let faults: Vec<&String> = results.iter().flat_map(|r| &r.1).collect();
    assert!(faults.is_empty(), "{faults:#?}");
    assert!(armed > 50, "only {armed} vehicles fired");
}

/// Each secondary hangs on the hardpoint retail's `parent_hardpoint` names.
#[test]
fn live_issue98_secondaries_hang_on_their_retail_hardpoint() {
    let Some(l) = live() else { return };
    let mut checked = 0;
    for stem in vehicles(&l) {
        let Some(bp) = l.try_blueprint(&stem) else { continue };
        let Some((_, body, _)) = body_entity(&l, &stem) else { continue };
        let Some(list) = body.get_path(&["combat_ext", "hardpoints"]).and_then(RgdValue::as_table) else {
            continue;
        };
        for g in bp.secondary_weapons.iter().filter(|g| g.required_upgrade.is_none()) {
            let raw = list.entries[usize::from(g.hardpoint) - 1]
                .value
                .as_table()
                .and_then(|t| t.get("parent_hardpoint"))
                .and_then(|v| v.as_f32())
                .filter(|p| *p >= 1.0)
                .map(|p| p as u8);
            assert_eq!(g.parent, raw, "{stem} {}", g.weapon_stem);
            checked += 1;
        }
    }
    assert!(checked > 60, "{checked}");
}

/// The Crocodile's coaxial machine gun turns with the 75 mm it hangs on, not with the bow
/// flamethrower.
#[test]
fn live_issue98_the_crocodiles_coaxial_gun_follows_its_75mm() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::British, 5);
    let tank = spawn(&mut w, &l, 0, "churchill_crocodile_mp", 0.0, 0.0, 0.0).unwrap();
    let men = spawn(&mut w, &l, 1, "grenadier_squad_mp", 20.0, 0.0, 0.0).unwrap();
    let coax = w.squads[&tank]
        .secondary_weapons
        .iter()
        .find(|g| g.parent.is_some_and(|p| p != w.squads[&tank].main_hardpoint()))
        .expect("a gun on another gun")
        .hardpoint;
    let mut fired = false;
    for _ in 0..15 * SIM_TICK_HZ {
        put(&mut w, tank, 0.0, 0.0, 0.0);
        put(&mut w, men, 20.0, 0.0, 0.0);
        let m = w.squads.get_mut(&men).unwrap();
        m.hold_fire = true;
        m.model_hps.fill(1.0e6);
        w.step();
        fired |= w.last_shots.iter().any(|s| s.shooter_id == Some(tank) && s.hardpoint == Some(coax));
    }
    assert!(fired, "at an enemy on its beam");
}

/// A shot saved before it named its shooter still loads.
#[test]
fn issue98_an_older_shot_loads_without_its_shooter() {
    let shot = ShotEvent {
        shooter_id: Some(7),
        hardpoint: Some(2),
        ..Default::default()
    };
    let mut json = serde_json::to_value(shot).unwrap();
    let back: ShotEvent = serde_json::from_value(json.clone()).unwrap();
    assert_eq!((back.shooter_id, back.hardpoint), (Some(7), Some(2)));
    let map = json.as_object_mut().unwrap();
    map.remove("shooter_id");
    map.remove("hardpoint");
    let old: ShotEvent = serde_json::from_value(json).unwrap();
    assert_eq!((old.shooter_id, old.hardpoint), (None, None));
}

/// With Prioritize Vehicles on the 75 mm fires at no infantry, and while it loads at nobody:
/// it lays on them all the same, and the coaxial gun that hangs on it goes on firing.
#[test]
fn live_issue98_a_held_or_empty_cannon_still_lays_its_coaxial_gun() {
    let Some(l) = live() else { return };
    let mut last = None;
    for held in [true, false] {
        let mut w = range_world(&l.db, Faction::British, 6);
        let tank = spawn(&mut w, &l, 0, "churchill_crocodile_mp", 0.0, 0.0, 0.0).unwrap();
        let men = spawn(&mut w, &l, 1, "grenadier_squad_mp", 0.0, 20.0, 0.0).unwrap();
        let sq = w.squads.get_mut(&tank).unwrap();
        assert!(sq.supports_prioritize_vehicles());
        sq.prioritize_vehicles = held;
        let (coax, cannon) = sq
            .secondary_weapons
            .iter()
            .find_map(|g| Some((g.hardpoint, g.parent.filter(|p| *p != sq.main_hardpoint())?)))
            .expect("a gun on another gun");
        // It shot at something behind it last.
        let gun = sq.secondary_weapons.iter_mut().find(|g| g.hardpoint == cannon).unwrap();
        gun.laid_yaw = Some(std::f32::consts::PI);
        if !held {
            gun.cooldown_secs = 60.0;
        }
        let (mut spoke, mut shells) = (false, 0);
        for _ in 0..8 * SIM_TICK_HZ {
            put(&mut w, tank, 0.0, 0.0, 0.0);
            put(&mut w, men, 0.0, 20.0, 0.0);
            let m = w.squads.get_mut(&men).unwrap();
            m.hold_fire = true;
            m.model_hps.fill(1.0e6);
            w.step();
            let by = |hp| {
                w.last_shots
                    .iter()
                    .filter(|s| s.shooter_id == Some(tank) && s.hardpoint == Some(hp))
                    .count()
            };
            spoke |= by(coax) > 0;
            shells += by(cannon);
        }
        assert!(spoke, "the coaxial gun, held {held}");
        assert_eq!(shells, 0, "the cannon, held {held}");
        last = Some((w, tank, cannon));
    }
    let (w, tank, cannon) = last.unwrap();
    // Where it is laid is part of the state two machines compare.
    let mut other = w.clone();
    let gun = |w: &mut SimWorld| {
        let sq = w.squads.get_mut(&tank).unwrap();
        sq.secondary_weapons.iter_mut().find(|g| g.hardpoint == cannon).unwrap().laid_yaw = Some(1.5);
    };
    gun(&mut other);
    assert_ne!(w.state_hash(), other.state_hash());
}

// ---- where the guns sit: retail `origin`, `heading` and `enable_weapon_modifier` -----------

/// The guns retail switches off at the factory are silent until the rank that brings them.
#[test]
fn live_guns_switched_off_at_the_factory_wait_for_their_rank() {
    let Some(l) = live() else { return };
    let mut locked = Vec::new();
    for stem in vehicles(&l) {
        let Some(bp) = l.try_blueprint(&stem) else { continue };
        for g in bp.secondary_weapons.iter().filter(|g| g.unlock != GunUnlock::Always) {
            locked.push(format!("{stem} {} {:?}", g.hardpoint, g.unlock));
        }
    }
    let want = [
        "churchill_default_squad_mp 6 Rank(1)",
        "churchill_default_squad_mp 7 Rank(1)",
        "comet_tank_squad_mp 5 Rank(3)",
        "comet_tank_squad_mp 6 Rank(3)",
        "m26_pershing_mp 4 Rank(2)",
        "sturmtiger_squad_mp 3 Never",
    ];
    assert_eq!(locked, want);
}

/// Shots of `gun` (a part of its stem) in `secs` by a hull held still at infantry `yaw` radians
/// to the left of its nose.
fn side_shots(l: &Live, stem: &str, gun: &str, vet: u8, yaw: f32, dist: f32, secs: u32) -> usize {
    let army = army_of(&l.db, stem);
    let foe = if foe_of(army) == Faction::Soviet { "conscript_squad_mp" } else { "grenadier_squad_mp" };
    let mut w = range_world(&l.db, army, 9);
    let id = spawn(&mut w, l, 0, stem, 0.0, 0.0, 0.0).expect(stem);
    crate::sandbox::set_veterancy(w.squads.get_mut(&id).unwrap(), vet);
    assert_eq!(w.squads[&id].vet_level, vet);
    let (x, z) = (yaw.psin() * dist, yaw.pcos() * dist);
    let men = spawn(&mut w, l, 1, foe, x, z, 0.0).unwrap();
    let mut shots = 0;
    for _ in 0..secs * SIM_TICK_HZ {
        put(&mut w, id, 0.0, 0.0, 0.0);
        put(&mut w, men, x, z, 0.0);
        w.squads.get_mut(&id).unwrap().shot_cooldown = 1.0e6;
        let m = w.squads.get_mut(&men).unwrap();
        m.hold_fire = true;
        m.hp_per_model = 1.0e6;
        m.model_hps.fill(1.0e6);
        w.step();
        shots += w.last_shots.iter().filter(|s| s.weapon_stem.as_str().contains(gun)).count();
    }
    shots
}

/// A Comet throws its crew's grenades at men beside it from rank 3 on, a Churchill uses its
/// hull defence from rank 1, and each side gun covers its own side: nothing ahead.
#[test]
fn live_side_guns_cover_their_side_once_the_crew_has_the_rank() {
    let Some(l) = live() else { return };
    let quarter = std::f32::consts::FRAC_PI_2;
    let comet = |vet, yaw| side_shots(&l, "comet_tank_squad_mp", "comet_auto_crew_grenades", vet, yaw, 10.0, 20);
    assert_eq!(comet(0, quarter), 0, "no free grenades for a green crew");
    assert!(comet(3, quarter) > 0 && comet(3, -quarter) > 0);
    let churchill = |gun: &str, vet, yaw| side_shots(&l, "churchill_default_squad_mp", gun, vet, yaw, 20.0, 12);
    let (left, right) = ("churchill_hull_defense_left", "churchill_hull_defense_right");
    assert_eq!(churchill(left, 0, quarter), 0);
    assert!(churchill(left, 1, quarter) > 0, "the left one covers the left");
    assert!(churchill(right, 1, -quarter) > 0, "the right one the right");
    for (gun, yaw) in [(left, 0.0), (right, 0.0), (left, -quarter), (right, quarter)] {
        assert_eq!(churchill(gun, 1, yaw), 0, "{gun} at {yaw}");
    }
}

/// Every stock gun rests where its hardpoint's `heading` points: the rear machine guns back.
#[test]
fn live_every_secondary_rests_where_its_heading_points() {
    let Some(l) = live() else { return };
    let (mut checked, mut back) = (0, 0);
    for stem in vehicles(&l) {
        let Some(bp) = l.try_blueprint(&stem) else { continue };
        for g in bp.secondary_weapons.iter().filter(|g| g.is_stock()) {
            // The guns of these come with an upgrade they spawn with: their hardpoint is empty.
            if ["scoutcar_sdkfz222_mp", "sdkfz_251_halftrack_squad_mp_2"].contains(&stem.as_str()) {
                continue;
            }
            let rest = g.rest_yaw().abs();
            assert!(g.origin.is_some() && g.heading.is_some(), "{stem} {}", g.weapon_stem);
            if g.mount == SecondaryMount::RearTurret {
                assert!(rest > 3.1, "{stem} {} rests at {rest}", g.weapon_stem);
                back += 1;
            } else if !["hull_defense", "auto_crew_grenades"].iter().any(|k| g.weapon_stem.contains(k)) {
                assert!(rest < 0.1, "{stem} {} rests at {rest}", g.weapon_stem);
            }
            checked += 1;
        }
    }
    assert!(checked > 60 && back >= 5, "{checked} {back}");
}

/// The M15A1's gun turns 135 degrees either way and not over the rest: from one end of its arc
/// it goes the long way round to a target past the other, and does not press against the stop.
#[test]
fn live_an_m15a1_swings_its_gun_the_long_way_round() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::UsForces, 4);
    let id = spawn(&mut w, &l, 0, "m15a1_aa_halftrack_squad_mp", 0.0, 0.0, 0.0).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    assert!((sq.retail_visuals.main_rest_yaw.unwrap().abs() - std::f32::consts::PI).abs() < 1e-3, "over the tail");
    // The short way from one side to the other leads over the cab.
    sq.turret_yaw = 50f32.to_radians();
    let want = -80f32.to_radians();
    let mut laid = false;
    for _ in 0..5 * SIM_TICK_HZ {
        sq.facing_yaw = 0.0;
        laid |= crate::vehicles::vehicle_facing::aim_vehicle_gun(sq, want);
    }
    assert!(laid, "stuck at {}", sq.turret_yaw.to_degrees());
    // Driving, the hull does not help: nothing dead ahead, everything behind.
    sq.target_pos = Some((0.0, 50.0));
    for (deg, bears) in [(0.0f32, false), (30.0, false), (60.0, true), (180.0, true), (-60.0, true)] {
        let mut laid = false;
        for _ in 0..8 * SIM_TICK_HZ {
            sq.facing_yaw = 0.0;
            laid = crate::vehicles::vehicle_facing::aim_vehicle_gun(sq, deg.to_radians());
        }
        assert_eq!(laid, bears, "{deg}");
    }
    // Standing still, it turns its tail until a target dead ahead is in the arc.
    sq.target_pos = None;
    (sq.facing_yaw, sq.turret_yaw) = (0.0, std::f32::consts::PI);
    let laid = (0..10 * SIM_TICK_HZ).any(|_| crate::vehicles::vehicle_facing::aim_vehicle_gun(sq, 0.0));
    assert!(laid && sq.facing_yaw.abs() > 40f32.to_radians(), "nose at {}", sq.facing_yaw.to_degrees());
}

/// The M15A1 is the only vehicle whose main gun looks back.
#[test]
fn live_no_other_main_gun_rests_off_the_nose() {
    let Some(l) = live() else { return };
    let rests = |s: &String| l.try_blueprint(s).is_some_and(|b| b.retail_visuals.main_rest_yaw.is_some());
    assert_eq!(vehicles(&l).into_iter().filter(rests).collect::<Vec<_>>(), ["m15a1_aa_halftrack_squad_mp"]);
}

/// The Flammpanzerwagen's two projectors share the ground between them: one burns what is to
/// its left, the other what is to its right.
#[test]
fn live_the_flammpanzerwagen_burns_each_side_with_one_projector() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::Okw, 4);
    let id = spawn(&mut w, &l, 0, "sdkfz_251_halftrack_squad_mp_2", 0.0, 0.0, 0.0).unwrap();
    let sq = w.squads.get_mut(&id).unwrap();
    sq.target_pos = Some((0.0, 50.0));
    let left = sq.secondary_weapons.iter().find(|s| s.weapon_stem == "halftrack_flammenwerfer_mp").unwrap().clone();
    for (deg, by_left, by_right) in [(90.0f32, true, false), (-90.0, false, true), (0.0, true, true)] {
        let yaw = deg.to_radians();
        let mut laid = false;
        for _ in 0..8 * SIM_TICK_HZ {
            laid = crate::vehicles::vehicle_facing::aim_vehicle_gun(sq, yaw);
        }
        assert_eq!((sq.secondary_bears(&left, yaw), laid), (by_left, by_right), "{deg}");
    }
}

/// A house stops the Crocodile's 75 mm shell, whatever its flamethrower does.
#[test]
fn live_a_house_stops_the_crocodiles_75mm() {
    let Some(l) = live() else { return };
    let fired = |house: bool| {
        let mut w = range_world(&l.db, Faction::British, 4);
        let tank = spawn(&mut w, &l, 0, "churchill_crocodile_mp", 0.0, 0.0, 0.0).unwrap();
        let eyes = spawn(&mut w, &l, 0, "tommy_squad_mp", 12.0, 38.0, 0.0).unwrap();
        let foe = spawn(&mut w, &l, 1, "panzer_grenadier_squad_mp", 0.0, 38.0, 0.0).unwrap();
        for id in [eyes, foe] {
            w.squads.get_mut(&id).unwrap().hold_fire = true;
        }
        if house {
            w.world_buildings.push(WorldBuilding {
                id: 5,
                entity_id: 50,
                z: 20.0,
                radius: 6.0,
                hp: 8000.0,
                max_hp: 8000.0,
                num_slots: 6,
                num_squad_slots: 1,
                ..Default::default()
            });
        }
        (0..10 * SIM_TICK_HZ).any(|_| {
            for (id, x, z) in [(tank, 0.0, 0.0), (eyes, 12.0, 38.0), (foe, 0.0, 38.0)] {
                put(&mut w, id, x, z, 0.0);
            }
            w.step();
            w.last_shots.iter().any(|s| s.weapon_stem.as_str().contains("75mm"))
        })
    };
    assert!(fired(false), "it fires over open ground");
    assert!(!fired(true), "not through the house");
}

/// The Crocodile's 75 mm turret needs its time to come round (40 degrees a second): nothing at
/// an enemy behind it at first, and then it fires.
#[test]
fn live_the_crocodiles_75mm_takes_its_time_to_turn() {
    let Some(l) = live() else { return };
    let back = std::f32::consts::PI;
    let gun = "churchill_mk7_75mm_croc";
    let shots = |yaw, secs| side_shots(&l, "churchill_crocodile_mp", gun, 0, yaw, 20.0, secs);
    assert!(shots(0.0, 3) > 0, "ahead at once");
    assert_eq!(shots(back, 4), 0, "180 degrees take it 4.5 s");
    assert!(shots(back, 9) > 0);
}

/// The Crocodile's bow flamethrower reaches 25 degrees to the right and 10 to the left.
#[test]
fn live_the_crocodiles_flamethrower_reaches_further_to_the_right() {
    let Some(l) = live() else { return };
    let mut w = range_world(&l.db, Faction::British, 4);
    let id = spawn(&mut w, &l, 0, "churchill_crocodile_mp", 0.0, 0.0, 0.0).unwrap();
    for (deg, reaches) in [(-22.0f32, true), (22.0, false), (8.0, true)] {
        let sq = w.squads.get_mut(&id).unwrap();
        // Driving: the hull does not help.
        sq.target_pos = Some((0.0, 50.0));
        (sq.facing_yaw, sq.turret_yaw) = (0.0, 0.0);
        let mut laid = false;
        for _ in 0..4 * SIM_TICK_HZ {
            laid = crate::vehicles::vehicle_facing::aim_vehicle_gun(sq, deg.to_radians());
        }
        let off = (sq.turret_yaw.to_degrees() - deg).abs();
        assert_eq!(off < 0.1, reaches, "{deg}: {}", sq.turret_yaw.to_degrees());
        assert!(laid || !reaches);
    }
}
