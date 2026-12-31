//! BUG-289: every fielded gun against its live weapon file, and time-to-kill regressions.
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::protocol::RETAIL_UNIT_IDENTITIES;
use crate::stats::WeaponStats;
use poz2_rgd::{RgdTable, RgdValue};

/// Every distinct gun a multiplayer squad of the live roster carries, by weapon stem, with
/// one squad that carries it.
fn fielded_guns(l: &Live) -> std::collections::BTreeMap<String, (WeaponStats, &'static str)> {
    let mut out = std::collections::BTreeMap::new();
    for u in RETAIL_UNIT_IDENTITIES.iter() {
        let Some(bp) = l.db.retail_unit_blueprint(u.sbps) else {
            continue;
        };
        let mut add = |w: &WeaponStats| {
            if !w.weapon_stem.is_empty() {
                out.entry(w.weapon_stem.clone())
                    .or_insert_with(|| (w.clone(), u.sbps));
            }
        };
        add(&bp.weapon);
        bp.secondary_weapons.iter().for_each(|s| add(&s.weapon));
        bp.spawn_weapons.iter().for_each(|s| add(&s.weapon));
    }
    out
}

fn num(t: &RgdTable, path: &str) -> Option<f32> {
    t.get_path(&path.split('/').collect::<Vec<_>>())
        .and_then(RgdValue::as_f32)
}

#[test]
fn live_bug289_every_fielded_gun_matches_its_weapon_file() {
    let Some(l) = live() else { return };
    let guns = fielded_guns(&l);
    let mut bad = Vec::new();
    for (stem, (w, squad)) in &guns {
        if crate::vehicles::vehicle_secondary_weapons::is_dummy_weapon_stem(stem) {
            continue; // Carried for show: these never fire ([`squads::retail_roster_tables::RetailFireRule`]).
        }
        let Some(path) = l.weapons.get(stem) else {
            bad.push(format!("{stem} ({squad}): no weapon file"));
            continue;
        };
        let root = l.rgd(path).root;
        let wb = root
            .get("weapon_bag")
            .and_then(RgdValue::as_table)
            .unwrap_or(&root);
        let point_blank = wb
            .get_path(&["behaviour", "point_blank"])
            .and_then(RgdValue::as_bool);
        if point_blank != Some(w.point_blank) {
            bad.push(format!(
                "{stem} ({squad}): point blank sim {} live {point_blank:?}",
                w.point_blank
            ));
        }
        let mut same = |what: &str, sim: f32, path: &str| {
            if let Some(live) = num(wb, path)
                && (live - sim).abs() > 0.002 * live.abs().max(1.0)
            {
                bad.push(format!("{stem} ({squad}): {what} sim {sim} live {live}"));
            }
        };
        if !w.snipe_only {
            same("damage", w.damage, "damage/max");
        }
        same("accuracy near", w.acc_near, "accuracy/near");
        same("accuracy mid", w.acc_mid, "accuracy/mid");
        same("accuracy far", w.acc_far, "accuracy/far");
        same("penetration near", w.pen_near, "penetration/near");
        same("penetration far", w.pen_far, "penetration/far");
        same(
            "moving accuracy",
            w.moving_acc_mult,
            "moving/accuracy_multiplier",
        );
        same(
            "moving cooldown",
            w.moving_cooldown_mult,
            "moving/cooldown_multiplier",
        );
        same(
            "moving burst",
            w.moving_burst_mult,
            "moving/burst_multiplier",
        );
        for (row, m) in [
            ("tp_heavy", w.cover_table.heavy),
            ("tp_light", w.cover_table.light),
            ("tp_negative", w.cover_table.negative),
            ("tp_garrison_cover", w.cover_table.garrison),
        ] {
            same(
                &format!("{row} accuracy"),
                m.accuracy_multiplier,
                &format!("cover_table/{row}/accuracy_multiplier"),
            );
            same(
                &format!("{row} damage"),
                m.damage_multiplier,
                &format!("cover_table/{row}/damage_multiplier"),
            );
            same(
                &format!("{row} suppression"),
                m.suppression_multiplier,
                &format!("cover_table/{row}/suppression_multiplier"),
            );
        }
        same("blast radius", w.aoe_radius, "area_effect/area_info/radius");
        if w.aoe_radius > 0.0 {
            same(
                "blast members",
                w.aoe.max_members as f32,
                "area_effect/damage_max_members_per_squad",
            );
            same("blast near", w.aoe.near_mult, "area_effect/damage/near");
            same(
                "blast mid",
                w.aoe.mid_mult * w.aoe.near_mult,
                "area_effect/damage/mid",
            );
            same(
                "blast far",
                w.aoe.far_mult * w.aoe.near_mult,
                "area_effect/damage/far",
            );
            same(
                "blast near band",
                w.aoe.near_frac * w.aoe_radius,
                "area_effect/distance/near",
            );
            same(
                "blast mid band",
                w.aoe.mid_frac * w.aoe_radius,
                "area_effect/distance/mid",
            );
            same(
                "blast far band",
                w.aoe.far_frac * w.aoe_radius,
                "area_effect/distance/far",
            );
            // What the firer's own side takes, nothing at all without friendly fire.
            let harms = wb.get_path(&["area_effect", "has_friendly_fire"]).and_then(RgdValue::as_bool);
            if harms == Some(true) {
                let own = w.aoe_friendly.unwrap_or([f32::NAN; 3]);
                same("own side near", own[0], "area_effect/damage_friendly/near");
                same("own side mid", own[1], "area_effect/damage_friendly/mid");
                same("own side far", own[2], "area_effect/damage_friendly/far");
            } else {
                assert_eq!(w.aoe_friendly, Some([0.0; 3]), "{stem}");
            }
        }
        // What a round the plate stops still does.
        let chips = wb.get_path(&["deflection", "has_deflection_damage"]).and_then(RgdValue::as_bool);
        if chips == Some(true) {
            same(
                "deflected",
                w.deflection_damage_multiplier,
                "deflection/deflection_damage_multiplier",
            );
        } else {
            assert_eq!(w.deflection_damage_multiplier, 0.0, "{stem}");
        }
        if w.is_cannon || w.is_mortar {
            same(
                "scatter angle",
                w.scatter_angle_deg,
                "scatter/angle_scatter",
            );
            same(
                "scatter max",
                w.scatter_distance_max,
                "scatter/distance_scatter_max",
            );
            same(
                "scatter ratio",
                w.scatter_distance_ratio,
                "scatter/distance_scatter_ratio",
            );
            same(
                "scatter offset",
                w.scatter_distance_offset,
                "scatter/distance_scatter_offset",
            );
            if num(wb, "scatter/fow_angle_multiplier").is_some_and(|v| v > 0.0) {
                same("scatter in fog", w.scatter_fow_angle_mult, "scatter/fow_angle_multiplier");
                same("depth in fog", w.scatter_fow_distance_mult, "scatter/fow_distance_multiplier");
            }
        }
    }
    println!("{} guns", guns.len());
    assert!(
        bad.is_empty(),
        "{} of {} guns' values differ:\n{}",
        bad.len(),
        guns.len(),
        bad.join("\n")
    );
}

/// Seconds for `shooter` to wipe `victim` (which holds its fire) at `dist` m, mean of 12
/// seeds; `None` past ten minutes.
fn wipe_secs(
    stats: &ArmyStatsDb,
    shooter: &str,
    victim: &str,
    dist: f32,
    cover: u8,
) -> Option<f32> {
    let army = |s: &str| {
        RETAIL_UNIT_IDENTITIES
            .iter()
            .find(|u| u.sbps == s)
            .map(|u| u.faction)
            .unwrap()
    };
    let mut total = 0.0;
    for seed in 0..12 {
        let mut map = gameplay_tests::test_map(false);
        map.cover.cells.fill(cover);
        map.cover.objects.clear();
        let mut w = SimWorld::from_map_with_setup(
            map,
            stats.clone(),
            &MatchSetup {
                seed: 900 + seed,
                players: vec![(0, army(shooter)), (1, army(victim))],
            },
        );
        for p in &mut w.players {
            p.popcap_max = 5000;
        }
        // M79 (BUG-455): the US Forces ring's inner pillboxes reach the duel's ground.
        w.buildings.retain(|b| b.kind != BuildingKind::BaseBunker);
        let a = crate::vehicles::bulletins_and_crush_tests::field(&mut w, 0, shooter, 40.0, -20.0);
        let b = crate::vehicles::bulletins_and_crush_tests::field(&mut w, 1, victim, 40.0, -20.0 + dist);
        crate::vehicles::bulletins_and_crush_tests::clear_field(&mut w, &[a, b]);
        let victim = w.squads.get_mut(&b).unwrap();
        victim.hold_fire = true;
        // Front armor toward the gun.
        (victim.facing_yaw, victim.turret_yaw) = (std::f32::consts::PI, std::f32::consts::PI);
        let mut t = 0;
        while w
            .squads
            .get(&b)
            .is_some_and(|s| s.models > 0 && !s.abandoned_vehicle)
        {
            w.step();
            t += 1;
            if t > 600 * SIM_TICK_HZ {
                return None;
            }
        }
        total += t as f32 * SIM_DT;
    }
    Some(total / 12.0)
}

/// The same wipe from the weapon file alone: every soldier on his own clock, each round an
/// independent roll of accuracy x target size as the burst fires it, one burst on one random
/// living soldier.
fn file_secs(stats: &ArmyStatsDb, shooter: &str, victim: &str, dist: f32, mods: (f32, f32)) -> f32 {
    let a = stats.retail_unit_blueprint(shooter).unwrap();
    let v = stats.retail_unit_blueprint(victim).unwrap();
    let mut rng = 0x9e37_79b9_7f4a_7c15u64;
    let mut roll = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng >> 40) as f32 / (1u64 << 24) as f32
    };
    let mut guns: Vec<&WeaponStats> = Vec::new();
    for s in &a.spawn_weapons {
        guns.extend(std::iter::repeat_n(&s.weapon, s.carriers as usize));
    }
    let crew = if a.role.is_vehicle() {
        1
    } else {
        a.models as usize
    };
    while guns.len() < crew {
        guns.push(&a.weapon);
    }
    let mut total = 0.0;
    for _ in 0..400 {
        let mut hp = vec![v.hp_per_model; v.models as usize];
        // Per gun: when it next does something, shots left in the clip, and the burst running:
        // its soldier, rounds left and when it began.
        type Burst = Option<(usize, u32, f32)>;
        let mut next: Vec<(f32, u32, Burst)> = guns
            .iter()
            .map(|g| {
                (
                    g.ready_aim_time_secs + g.aim_time_secs + roll() * 0.5,
                    g.mag_size,
                    None,
                )
            })
            .collect();
        let mut t = 0.0;
        while hp.iter().any(|h| *h > 0.0) {
            let i = (0..next.len())
                .min_by(|&x, &y| next[x].0.total_cmp(&next[y].0))
                .unwrap();
            let g = guns[i];
            t = next[i].0;
            let (victim_i, left, began) = next[i].2.unwrap_or_else(|| {
                let rounds = g.rounds_this_burst(dist, false, roll());
                let alive: Vec<usize> = (0..hp.len()).filter(|m| hp[*m] > 0.0).collect();
                let pick = ((roll() * alive.len() as f32) as usize).min(alive.len() - 1);
                (alive[pick], rounds, t)
            });
            if roll() <= g.interp_accuracy(dist) * v.target_size * mods.0
                && roll() <= g.interp_penetration(dist) / v.armor_front.max(1.0)
            {
                hp[victim_i] -= g.damage * mods.1;
            }
            // A burst is spread over its duration; the last round closes it.
            next[i] = if left > 1 {
                let gap = g.burst_secs(dist, false) / g.burst_rounds_exact(dist, false);
                (t + gap, next[i].1, Some((victim_i, left - 1, began)))
            } else if next[i].1 <= 1 {
                (began + g.effective_reload_cycle_secs(dist, 1.0), g.mag_size, None)
            } else {
                (began + g.effective_shot_cycle_secs(dist, false, 1.0), next[i].1 - 1, None)
            };
        }
        total += t;
    }
    total / 400.0
}

/// Infantry firefights and gun duels last as long as the weapon files say, within a tenth or
/// so: in the open, behind green cover, and against armor.
#[test]
fn live_bug289_time_to_kill_follows_the_weapon_files() {
    let Some(l) = live() else { return };
    const OPEN: (u8, (f32, f32)) = (0, (1.0, 1.0));
    const GREEN: (u8, (f32, f32)) = (2, (0.5, 0.5));
    let mut bad = Vec::new();
    // Green cover from 12 m: within 10 m none counts.
    for (a, b, dist, (cells, mods)) in [
        ("conscript_squad_mp", "grenadier_squad_mp", 10.0, OPEN),
        ("conscript_squad_mp", "grenadier_squad_mp", 20.0, OPEN),
        ("conscript_squad_mp", "grenadier_squad_mp", 12.0, GREEN),
        ("grenadier_squad_mp", "conscript_squad_mp", 20.0, OPEN),
        ("grenadier_squad_mp", "conscript_squad_mp", 32.0, OPEN),
        ("riflemen_squad_mp", "grenadier_squad_mp", 20.0, OPEN),
        ("riflemen_squad_mp", "grenadier_squad_mp", 12.0, GREEN),
        ("volksgrenadier_squad_mp", "riflemen_squad_mp", 20.0, OPEN),
        ("tommy_squad_mp", "grenadier_squad_mp", 20.0, OPEN),
        ("shock_troops_mp", "grenadier_squad_mp", 12.0, GREEN),
        (
            "panzer_grenadier_squad_mp",
            "conscript_squad_mp",
            10.0,
            OPEN,
        ),
        ("panzer_iv_squad_mp", "m4a3_sherman_squad_mp", 30.0, OPEN),
        ("m4a3_sherman_squad_mp", "panzer_iv_squad_mp", 30.0, OPEN),
        ("t_34_76_squad_mp", "panzer_iv_squad_mp", 30.0, OPEN),
        (
            "cromwell_mk4_75mm_squad_mp",
            "panzer_iv_squad_mp",
            30.0,
            OPEN,
        ),
        ("panther_squad_mp", "t_34_76_squad_mp", 30.0, OPEN),
    ] {
        if l.db.retail_unit_blueprint(a).is_none() || l.db.retail_unit_blueprint(b).is_none() {
            bad.push(format!("{a} or {b} is not fielded"));
            continue;
        }
        let sim = wipe_secs(&l.db, a, b, dist, cells).unwrap_or(f32::INFINITY);
        let file = file_secs(&l.db, a, b, dist, mods);
        println!("{a} > {b} at {dist} m, cover {cells}: sim {sim:.1} s, files {file:.1} s");
        let slack = if l.db.retail_unit_blueprint(b).unwrap().armor_front > 10.0 {
            0.25
        } else {
            0.15
        };
        if (sim / file - 1.0).abs() > slack {
            bad.push(format!(
                "{a} > {b} at {dist} m, cover {cells}: sim {sim:.1} s, files {file:.1} s"
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The sim's plain ground is right at x1.0: the weapons' `tp_open` row (x1.25 accuracy) is a
/// red-cover type, whose icon on every soldier is `Negative_Cover`; unpainted ground is
/// `tp_defcover`, x1.0 for every gun.
#[test]
fn live_bug289_plain_ground_is_neutral_and_tp_open_is_red_cover() {
    let Some(l) = live() else { return };
    let soldier = l.rgd(&l.ebps["rifleman_soldier_mp"]).root;
    fn has(t: &RgdTable, s: &str) -> bool {
        t.entries.iter().any(|e| {
            e.value.as_str().is_some_and(|v| v.contains(s))
                || e.value.as_table().is_some_and(|c| has(c, s))
        })
    }
    let cover = |row: &str| {
        soldier
            .get_path(&["cover_ext", row])
            .and_then(RgdValue::as_table)
            .map(|t| has(t, "Negative_Cover"))
    };
    assert_eq!(
        (cover("tp_open"), cover("tp_negative"), cover("tp_defcover")),
        (Some(true), Some(true), Some(false))
    );
    for stem in fielded_guns(&l).keys() {
        let root = l.rgd(&l.weapons[stem]).root;
        let wb = root
            .get("weapon_bag")
            .and_then(RgdValue::as_table)
            .unwrap_or(&root);
        for leaf in [
            "accuracy_multiplier",
            "damage_multiplier",
            "suppression_multiplier",
        ] {
            assert_eq!(
                num(wb, &format!("cover_table/tp_defcover/{leaf}")).unwrap_or(1.0),
                1.0,
                "{stem} {leaf}"
            );
        }
    }
}

/// What a shell does to men in green cover and in a house comes from its own gun: field guns
/// and rockets ignore green cover and lose three quarters of their punch on a house; mortars
/// lose half on both.
#[test]
fn live_bug289_shells_meet_cover_and_houses_by_their_own_rows() {
    let Some(l) = live() else { return };
    let mut bad = Vec::new();
    for (sbps, heavy, hold) in [
        ("mortar_team_81mm_mp", 0.5, 0.5),
        ("pm-82_41_mortar_squad_mp", 0.5, 0.5),
        ("m1_81mm_mortar_squad_mp", 0.5, 0.5),
        ("howitzer_105mm_le_fh18_artillery_mp", 1.0, 0.25),
        ("m1937_152mm_ml_20_artillery_mp", 1.0, 0.25),
        ("katyusha_bm-13n_squad_mp", 1.0, 0.25),
        ("panzerwerfer_squad_mp", 1.0, 0.25),
        ("sdkfz_251_wurfrahmen_40_halftrack_squad_mp", 1.0, 0.25),
        ("m7b1_priest_squad_mp", 1.0, 0.25),
        ("sexton_spg_squad_mp", 1.0, 0.25),
        ("t34_calliope_squad_mp", 0.5, 0.25),
        ("brit_land_mattress_launcher_squad_mp", 0.5, 0.25),
    ] {
        let Some(u) = RETAIL_UNIT_IDENTITIES.iter().find(|u| u.sbps == sbps) else {
            bad.push(format!("{sbps}: unknown"));
            continue;
        };
        let mut w = SimWorld::from_map_with_setup(
            gameplay_tests::test_map(false),
            l.db.clone(),
            &MatchSetup {
                seed: 5,
                players: vec![(0, u.faction), (1, Faction::Wehrmacht)],
            },
        );
        w.players[0].popcap_max = 5000;
        let id = crate::vehicles::bulletins_and_crush_tests::field(&mut w, 0, sbps, 40.0, -40.0);
        let got = w.shell_cover_mults(&DamageSource::from_squad(&w.squads[&id]), true);
        if got != Some((heavy, hold)) {
            bad.push(format!(
                "{sbps}: {got:?}, not ({heavy}, {hold}) [{}]",
                w.squads[&id].weapon.weapon_stem
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // A tank gun's direct hit on a garrison.
    for (sbps, hold) in [
        ("panzer_iv_squad_mp", 0.25),
        ("m26_pershing_mp", 0.35),
        ("m1_57mm_at_gun_squad_mp", 0.5),
        ("panzer_ii_luchs_squad_mp", 0.4),
    ] {
        let bp =
            l.db.retail_unit_blueprint(sbps)
                .unwrap_or_else(|| panic!("{sbps}"));
        assert!(
            (garrison_shell_damage_mult(&bp.weapon) - hold).abs() < 1e-3,
            "{sbps}"
        );
    }
}
