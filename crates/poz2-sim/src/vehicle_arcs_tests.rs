//! BUG-674: every gun a vehicle mounts lays as far to either side as its retail weapon file
//! says, and the vehicle's machine guns fire inside that arc and nowhere else.
use poz2_map::portable_math::PortableMath;
use super::commanders::commander_cards_tests::each;
use super::abilities::execution_audit_tests::{army_of, foe_of, put, range_world, spawn};
use super::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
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
                    let inside = sq.secondary_weapons[gi].in_arc(sq.facing_yaw, sq.turret_yaw, yaw);
                    w.step();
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
