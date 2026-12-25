//! Milestone 48: the 163-squad fire-rate / burst / cyclic-DPS zero-drift gate, the
//! indirect-fire and barrage audit, the stock M5 Half-track tie-breaker (BUG-007) and the
//! tank / AT penetration and deflection audit, all against the live `AttribArchive.sga`.
//!
//! Live tests skip when no CoH2 install is found.
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use crate::combat::weapon_cycle::{fielded_band_distance, fielded_cyclic_dps, RetailWeaponCycle};
use poz2_rgd::RgdValue;

// ---- helpers ------------------------------------------------------------------------------

fn playable_stems(l: &Live) -> Vec<String> {
    let mut v: Vec<String> = l.db.squad_kits.keys().cloned().collect();
    v.sort();
    v
}

fn raw_cycle(l: &Live, stem: &str) -> Option<RetailWeaponCycle> {
    let path = l.weapons.get(&stem.to_ascii_lowercase())?;
    RetailWeaponCycle::decode(&l.vfs, path)
}

/// Every fielded weapon of a squad with a retail stem: `(label, weapon)`.
fn fielded_weapons(l: &Live, stem: &str) -> Vec<(String, WeaponStats)> {
    let bp = l.blueprint(stem);
    let mut out = Vec::new();
    if !bp.weapon.weapon_stem.is_empty() && bp.weapon.damage > 0.0 {
        out.push((format!("{stem} primary"), bp.weapon.clone()));
    }
    for sw in &bp.secondary_weapons {
        out.push((format!("{stem} hp{}", sw.hardpoint), sw.weapon.clone()));
    }
    out
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= (b.abs() * 1e-3).max(1e-3)
}

/// Every timing drift of a fielded weapon against its raw retail file.
fn timing_drifts(label: &str, w: &WeaponStats, r: &RetailWeaponCycle) -> Vec<String> {
    let mut out = Vec::new();
    let mut chk = |field: &str, fielded: f32, retail: f32| {
        if !close(fielded, retail) {
            out.push(format!(
                "{label} [{}] {field}: {fielded} fielded, {retail} retail",
                r.stem
            ));
        }
    };
    chk("fire_aim", w.aim_time_secs, r.fire_aim);
    chk("ready_aim", w.ready_aim_time_secs, r.ready_aim);
    chk("aim_mult_near", w.aim_mult_near, r.aim_mult.near);
    chk("aim_mult_mid", w.aim_mult_mid, r.aim_mult.mid);
    chk("aim_mult_far", w.aim_mult_far, r.aim_mult.far);
    chk("wind_up", w.wind_up_secs, r.wind_up);
    chk("wind_down", w.wind_down_secs, r.wind_down);
    chk("burst_duration", w.burst_duration_secs, r.burst_duration);
    chk(
        "burst_rate_of_fire",
        w.burst_rate_of_fire,
        r.burst_rate_of_fire,
    );
    if r.can_burst {
        chk(
            "burst_dur_mult_near",
            w.burst_dur_mult_near,
            r.burst_duration_mult.near,
        );
        chk(
            "burst_dur_mult_mid",
            w.burst_dur_mult_mid,
            r.burst_duration_mult.mid,
        );
        chk(
            "burst_dur_mult_far",
            w.burst_dur_mult_far,
            r.burst_duration_mult.far,
        );
        chk(
            "burst_rof_mult_near",
            w.burst_rof_mult_near,
            r.burst_rate_of_fire_mult.near,
        );
        chk(
            "burst_rof_mult_mid",
            w.burst_rof_mult_mid,
            r.burst_rate_of_fire_mult.mid,
        );
        chk(
            "burst_rof_mult_far",
            w.burst_rof_mult_far,
            r.burst_rate_of_fire_mult.far,
        );
        chk(
            "moving_burst_mult",
            w.moving_burst_mult,
            r.moving_burst_mult,
        );
    } else {
        chk("rounds_per_burst", w.rounds_per_burst as f32, 1.0);
    }
    // Single-shot guns reload after every shot; their cooldown only stands in for the
    // reload on the bare shot-cycle paths (building and ground attacks).
    let stand_in =
        r.shots_per_clip() == 1 && r.cooldown <= 0.05 && close(w.cooldown_secs, w.reload_secs);
    if !stand_in {
        chk("cooldown", w.cooldown_secs, r.cooldown);
    }
    chk("cd_mult_near", w.cd_mult_near, r.cooldown_mult.near);
    chk("cd_mult_mid", w.cd_mult_mid, r.cooldown_mult.mid);
    chk("cd_mult_far", w.cd_mult_far, r.cooldown_mult.far);
    chk(
        "moving_cooldown_mult",
        w.moving_cooldown_mult,
        r.moving_cooldown_mult,
    );
    chk(
        "shots_per_clip",
        w.mag_size as f32,
        r.shots_per_clip() as f32,
    );
    chk("reload", w.reload_secs, r.reload_duration);
    chk("reload_mult_near", w.reload_mult_near, r.reload_mult.near);
    chk("reload_mult_mid", w.reload_mult_mid, r.reload_mult.mid);
    chk("reload_mult_far", w.reload_mult_far, r.reload_mult.far);
    out
}

/// Near / mid / far cyclic DPS drift of a fielded weapon against the raw retail formula.
fn dps_drifts(label: &str, w: &WeaponStats, r: &RetailWeaponCycle) -> Vec<String> {
    let mut out = Vec::new();
    for (band, name) in [(0usize, "near"), (1, "mid"), (2, "far")] {
        let fielded = fielded_cyclic_dps(w, fielded_band_distance(w, band));
        let retail = r.cyclic_dps(band);
        if !close(fielded, retail) {
            out.push(format!(
                "{label} [{}] dps_{name}: {fielded:.4} fielded, {retail:.4} retail",
                r.stem
            ));
        }
    }
    out
}

/// Deliberate departures from a retail primary's damage (the same list as the M36 gate):
/// snipers one-shot by the sim's kill rule; barrage vehicles and the AVRE fire through
/// abilities and keep a damage figure for the generic attack order. Their timing and DPS are
/// still checked, on the fielded damage.
const INTENTIONAL_DAMAGE: &[&str] = &[
    "sniper_team_mp",
    "sniper_squad_mp",
    "katyusha_bm-13n_squad_mp",
    "m7b1_priest_squad_mp",
    "brit_land_mattress_launcher_squad_mp",
    "churchill_avre_squad_mp",
    "panzerwerfer_squad_mp",
    "sdkfz_251_wurfrahmen_40_halftrack_squad_mp",
    "sexton_spg_squad_mp",
    "t34_calliope_squad_mp",
];

/// All timing and DPS drifts of every playable squad's weapons and the live slot weapons.
fn all_weapon_drifts(l: &Live) -> (Vec<String>, usize) {
    let mut drifts = Vec::new();
    let mut audited = 0usize;
    for stem in playable_stems(l) {
        for (label, w) in fielded_weapons(l, &stem) {
            let Some(mut r) = raw_cycle(l, &w.weapon_stem) else {
                drifts.push(format!("{label}: no weapon file for {}", w.weapon_stem));
                continue;
            };
            if label.ends_with("primary") && INTENTIONAL_DAMAGE.contains(&stem.as_str()) {
                r.damage = w.damage;
                // A dummy turret (the AVRE's) authors no accuracy; the sim's petard does.
                if r.accuracy.near + r.accuracy.mid + r.accuracy.far <= 0.0 {
                    r.accuracy = crate::combat::weapon_cycle::Nmf {
                        near: w.acc_near,
                        mid: w.acc_mid,
                        far: w.acc_far,
                    };
                }
            }
            audited += 1;
            drifts.extend(timing_drifts(&label, &w, &r));
            drifts.extend(dps_drifts(&label, &w, &r));
        }
    }
    if let Some(slots) = l.db.live_slot_weapons.as_ref() {
        let mut keys: Vec<_> = slots.keys().cloned().collect();
        keys.sort();
        for k in keys {
            let w = &slots[&k];
            let Some(r) = raw_cycle(l, &w.weapon_stem) else {
                continue;
            };
            audited += 1;
            let label = format!("slot {k}");
            drifts.extend(timing_drifts(&label, w, &r));
            drifts.extend(dps_drifts(&label, w, &r));
        }
    }
    (drifts, audited)
}

#[test]
#[ignore]
fn report_m48_weapon_timing_drifts() {
    let Some(l) = live() else { return };
    let (drifts, audited) = all_weapon_drifts(&l);
    eprintln!("M48: {audited} weapons audited, {} drifts", drifts.len());
    for stem in playable_stems(&l) {
        let bp = l.blueprint(&stem);
        for (label, w) in fielded_weapons(&l, &stem) {
            if let Some(r) = raw_cycle(&l, &w.weapon_stem)
                && r.accuracy.near <= 0.0
                && r.accuracy.far <= 0.0
                && r.damage > 0.0
            {
                eprintln!(
                    "INDIRECT {label} [{}] role {:?} is_mortar {} acc {} {} {} aoe {} scatter {} {}",
                    r.stem,
                    bp.role,
                    w.is_mortar,
                    w.acc_near,
                    w.acc_mid,
                    w.acc_far,
                    w.aoe_radius,
                    w.scatter_angle_deg,
                    w.scatter_distance_max
                );
            }
        }
    }
    for d in &drifts {
        eprintln!("DRIFT {d}");
    }
}

#[test]
#[ignore]
fn dump_m48_raw_weapon() {
    let Some(l) = live() else { return };
    let stem = std::env::var("M48_WEAPON").unwrap_or_else(|_| "m5_halftrack_m2hb_hmg_mp".into());
    let r = raw_cycle(&l, &stem).expect("weapon");
    eprintln!("{r:#?}");
    for b in 0..3 {
        eprintln!(
            "band {b}: shot {:.3} reload {:.3} clip {:.3} dps {:.3}",
            r.shot_cycle_secs(b),
            r.reload_cycle_secs(b),
            r.clip_secs(b),
            r.cyclic_dps(b)
        );
    }
}

// ---- 1. The 163-squad fire-rate / burst / cyclic DPS gate --------------------------------

/// Every primary, vehicle secondary and live slot weapon of the 163 playable squads: every
/// timing field (fire and ready aim and the aim curve, wind up and down, burst duration and
/// rate with their curves, moving burst and cooldown multipliers, cooldown and reload with
/// their curves, shots per clip) and the near / mid / far cyclic DPS against the raw
/// archive formula, with zero drift.
#[test]
fn every_playable_weapon_fires_at_the_retail_rate() {
    let Some(l) = live() else { return };
    assert_eq!(playable_stems(&l).len(), 167, "playable squads");
    let (drifts, audited) = all_weapon_drifts(&l);
    eprintln!("M48 fire-rate gate: {audited} weapons");
    assert!(audited >= 480, "weapons audited: {audited}");
    assert!(
        drifts.is_empty(),
        "fire-rate drift from the archive:\n{}",
        drifts.join("\n")
    );
}

/// Single-fire weapons (no `burst.can_burst`) fire one round a cycle and carry no burst time.
#[test]
fn single_fire_weapons_never_carry_a_burst() {
    let Some(l) = live() else { return };
    let mut checked = 0;
    for stem in playable_stems(&l) {
        for (label, w) in fielded_weapons(&l, &stem) {
            let Some(r) = raw_cycle(&l, &w.weapon_stem) else {
                continue;
            };
            if !r.can_burst {
                checked += 1;
                assert_eq!(w.burst_duration_secs, 0.0, "{label} [{}]", r.stem);
                assert_eq!(w.rounds_per_burst, 1, "{label} [{}]", r.stem);
                assert_eq!(w.rounds_in_burst(w.range_near, false), 1, "{label}");
            }
        }
    }
    assert!(checked >= 100, "{checked}");
}

#[test]
fn burst_rounds_round_the_exact_retail_count_once() {
    // 2.75 s at 7.5 rounds/s = 20.625 (21 flat). Mid band x0.5 duration and x0.875 rate:
    // 9.02 rounds (9), where scaling the flat 21 gave 9.19 and far 21 x 0.25 x 0.5 = 2.63
    // (3) against the exact 2.58 (3).
    let w = WeaponStats {
        range_near: 10.0,
        range_mid: 20.0,
        range_far: 35.0,
        burst_duration_secs: 2.75,
        burst_rate_of_fire: 7.5,
        rounds_per_burst: 21,
        burst_dur_mult_mid: 0.5,
        burst_rof_mult_mid: 0.875,
        burst_dur_mult_far: 0.25,
        burst_rof_mult_far: 0.5,
        ..Default::default()
    };
    assert!((w.burst_rounds_exact(10.0, false) - 20.625).abs() < 1e-4);
    assert!((w.burst_rounds_exact(20.0, false) - 9.0234375).abs() < 1e-4);
    assert_eq!(w.rounds_in_burst(20.0, false), 9);
    assert_eq!(w.rounds_in_burst(35.0, false), 3);
    // Offline weapons without a decoded rate keep their flat count's rate.
    let mut off = w.clone();
    off.burst_rate_of_fire = 0.0;
    assert!((off.burst_rounds_exact(10.0, false) - 21.0).abs() < 1e-4);
}

#[test]
fn lmgs_keep_their_retail_moving_fire_rate() {
    let Some(l) = live() else { return };
    for (stem, mult) in [
        ("tommy_bren_light_machine_gun_mp", 0.125),
        ("sapper_bren_light_machine_gun_mp", 0.125),
        ("commando_bren_lmg_moving_mp", 0.125),
        ("riflemen_bar_30_06_light_machine_gun_mp", 0.1),
    ] {
        let w = l.db.slot_weapon(stem).unwrap_or_else(|| panic!("{stem}"));
        assert!(
            (w.moving_cooldown_mult - mult).abs() < 1e-4,
            "{stem}: {}",
            w.moving_cooldown_mult
        );
    }
}

#[test]
fn british_sniper_boys_rifle_has_no_made_up_cooldown() {
    let Some(l) = live() else { return };
    let w = l.blueprint("sniper_british_squad_mp").weapon;
    assert_eq!(w.weapon_stem, "boys_at_rifle_sniper_mp");
    assert_eq!(
        w.cooldown_secs, 0.0,
        "retail cooldown 0 (was a fallback 3.2 s)"
    );
    assert_eq!(w.mag_size, 5, "reload after five shots");
    let r = raw_cycle(&l, "boys_at_rifle_sniper_mp").unwrap();
    assert!((fielded_cyclic_dps(&w, w.range_near) - r.cyclic_dps(0)).abs() < 1e-3);
}

#[test]
fn a_secondary_reloads_instead_of_cooling_down_on_its_last_round() {
    use crate::combat::weapon_cycle::next_secondary_cycle;
    let mut gun = WeaponStats {
        range_near: 10.0,
        range_mid: 30.0,
        range_far: 50.0,
        aim_time_secs: 0.5,
        wind_down_secs: 0.5,
        cooldown_secs: 6.0,
        reload_secs: 6.0,
        mag_size: 1,
        ..Default::default()
    };
    let mut mag = 0;
    // Single-shot cannon: one reload cycle a shot, never cooldown + reload.
    for _ in 0..3 {
        let t = next_secondary_cycle(&gun, &mut mag, 20.0, false, 1.0, 1.0);
        assert!((t - 7.0).abs() < 1e-4, "{t}");
    }
    // A three-round clip: shot, shot, reload.
    gun.mag_size = 3;
    gun.cooldown_secs = 1.0;
    let mut mag = 0;
    let t: Vec<f32> = (0..6)
        .map(|_| next_secondary_cycle(&gun, &mut mag, 20.0, false, 1.0, 1.0))
        .collect();
    assert_eq!(t, vec![2.0, 2.0, 7.0, 2.0, 2.0, 7.0]);
}

// ---- 2. Indirect fire ---------------------------------------------------------------------

/// Every fielded indirect-fire weapon (accuracy `0 / 0 / 0`): marked a mortar, scatter-only,
/// retail damage, blast radius and scatter, and the retail shell-to-shell cycle at each band.
#[test]
fn every_indirect_weapon_fires_on_the_retail_shell_cycle() {
    let Some(l) = live() else { return };
    let mut drifts = Vec::new();
    let mut seen = 0;
    for stem in playable_stems(&l) {
        let bp = l.blueprint(&stem);
        if bp.weapon.weapon_stem.is_empty() {
            continue;
        }
        let w = &bp.weapon;
        let Some(r) = raw_cycle(&l, &w.weapon_stem) else {
            continue;
        };
        if !r.is_indirect() {
            continue;
        }
        seen += 1;
        if !w.is_mortar {
            drifts.push(format!("{stem} [{}]: not fired as indirect", r.stem));
        }
        if w.acc_near + w.acc_mid + w.acc_far != 0.0 {
            drifts.push(format!(
                "{stem} [{}]: direct-hit accuracy {} {} {}",
                r.stem, w.acc_near, w.acc_mid, w.acc_far
            ));
        }
        if !close(w.damage, r.damage) {
            drifts.push(format!(
                "{stem} [{}]: damage {} vs {}",
                r.stem, w.damage, r.damage
            ));
        }
        for band in 0..3 {
            let d = fielded_band_distance(w, band);
            let fielded = w.mortar_shot_cycle_secs(d, 1.0, 1.0);
            let retail = r.indirect_cycle_secs(band);
            if !close(fielded, retail) {
                drifts.push(format!(
                    "{stem} [{}] band {band}: cycle {fielded:.3} s fielded, {retail:.3} s retail",
                    r.stem
                ));
            }
        }
    }
    assert!(seen >= 9, "indirect weapons: {seen}");
    assert!(
        drifts.is_empty(),
        "indirect-fire drift:\n{}",
        drifts.join("\n")
    );
}

#[test]
fn mortar_half_tracks_lob_scattered_shells_on_the_retail_cycle() {
    let Some(l) = live() else { return };
    // GrW 34 half-track: aim 0.5 + wind up 2.3 + wind down 1.5 + cooldown 6, no reload.
    let grw = l.blueprint("mortar_250_halftrack_squad_mp").weapon;
    assert_eq!(grw.weapon_stem, "grw34_81mm_mortar_halftrack_mp");
    assert!(grw.is_mortar, "fires indirect (was a direct-fire gun)");
    assert_eq!((grw.acc_near, grw.acc_far), (0.0, 0.0));
    assert_eq!(grw.reload_secs, 0.0, "retail reload 0 (was a made-up 3 s)");
    assert!((grw.mortar_shot_cycle_secs(30.0, 1.0, 1.0) - 10.3).abs() < 0.01);
    // M21: aim 0.5 + 2 + 2 + cooldown 6.5 = 11.0 s (was 17.5 s with a made-up reload).
    let m21 = l.blueprint("m21_mortar_halftrack_squad_mp").weapon;
    assert_eq!(m21.reload_secs, 0.0);
    assert!((m21.mortar_shot_cycle_secs(30.0, 1.0, 1.0) - 11.0).abs() < 0.01);
}

// ---- 3. BUG-007: the stock M5 Half-track ---------------------------------------------------

/// Live tie-breaker: every M5 entity mounts its M2HB on `hardpoint_01` from the factory, no
/// entity or squad modifier disables it, and the Quad .50 package changes hardpoint 1.
#[test]
fn stock_m5_halftracks_mount_a_live_m2hb() {
    let Some(l) = live() else { return };
    for ebps in [
        "m5_halftrack_mp",
        "m5_halftrack_usf_mp",
        "m5_halftrack_british_mp",
    ] {
        let root = l.rgd(&l.ebps[ebps]).root;
        let hps = root
            .get_path(&["combat_ext", "hardpoints"])
            .and_then(RgdValue::as_table)
            .expect(ebps);
        let first = hps
            .entries
            .first()
            .and_then(|e| e.value.as_table())
            .expect("hardpoint_01");
        let gun = first
            .get_path(&["weapon_table", "weapon", "weapon"])
            .and_then(RgdValue::as_str);
        assert_eq!(gun, Some("m5_halftrack_m2hb_hmg_mp"), "{ebps}");
        let text = format!("{root:?}");
        assert!(
            !text.contains("enable_weapon_modifier"),
            "{ebps}: nothing toggles a weapon at spawn"
        );
        assert!(!text.contains("disable_weapon"), "{ebps}");
        // The M2HB gunner is crewed from creation.
        assert!(text.contains("Attach_Pintle"), "{ebps}: gunner crew role");
    }
    for up in [
        "m5_halftrack_72k_aa_gun_package_mp",
        "usf_m5_halftrack_72k_aa_gun_package_mp",
        "m5_halftrack_72k_aa_gun_package_british_mp",
    ] {
        let path = l
            .vfs
            .iter()
            .find(|e| e.vfs_path.ends_with(&format!("/{up}.rgd")))
            .map(|e| e.vfs_path.clone())
            .expect(up);
        let root = l.rgd(&path).root;
        let cw = root
            .get_path(&["upgrade_bag", "actions", "change_weapon"])
            .and_then(RgdValue::as_table)
            .expect(up);
        assert_eq!(
            cw.get("hardpoint").and_then(RgdValue::as_f32),
            Some(1.0),
            "{up}"
        );
        assert_eq!(
            cw.get("weapon").and_then(RgdValue::as_str),
            Some("m5_halftrack_quad_50_cal_m2hb_mp"),
            "{up}"
        );
    }
    for stem in ["m5_halftrack_squad_mp", "m5_halftrack_squad_brits_mp"] {
        let bp = l.blueprint(stem);
        assert_eq!(bp.weapon.weapon_stem, "m5_halftrack_m2hb_hmg_mp", "{stem}");
    }
}

/// The fielded stock M5 shoots its M2HB at infantry before any upgrade, live and offline.
#[test]
fn a_stock_m5_halftrack_shoots_its_m2hb() {
    let mut dbs = vec![("offline", ArmyStatsDb::defaults())];
    if let Some(l) = live() {
        dbs.push(("live", l.db));
    }
    for (tag, db) in dbs {
        for (f, enemy) in [
            (Faction::Soviet, Faction::Wehrmacht),
            (Faction::British, Faction::Wehrmacht),
        ] {
            let mut w = SimWorld::from_map_with_setup(
                gameplay_tests::test_map(false),
                db.clone(),
                &MatchSetup {
                    seed: 48,
                    players: vec![(0, f), (1, enemy)],
                },
            );
            let m5 = w.spawn_squad(0, SquadRole::Halftrack).unwrap();
            let sq = &w.squads[&m5];
            assert!(sq.is_m5_halftrack(), "{tag} {f:?}: {}", sq.display_name);
            assert!(!sq.has_quad_fifty);
            assert!(sq.weapon_online(), "{tag} {f:?}: stock M2HB is live");
            assert_eq!(
                sq.weapon.weapon_stem, "m5_halftrack_m2hb_hmg_mp",
                "{tag} {f:?}"
            );
            let inf = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
            gameplay_tests::place(&mut w, m5, 0.0, 0.0);
            gameplay_tests::place(&mut w, inf, 12.0, 0.0);
            w.squads.get_mut(&inf).unwrap().hold_fire = true;
            let hp0 = w.squads[&inf].total_hp();
            for _ in 0..(12 * SIM_TICK_HZ) {
                w.step();
            }
            let hp1 = w.squads.get(&inf).map_or(0.0, |s| s.total_hp());
            assert!(hp1 < hp0, "{tag} {f:?}: the M2HB hits ({hp0} -> {hp1})");
        }
    }
}

#[test]
fn offline_m5_m2hb_matches_the_live_weapon() {
    let off = stats::m5_m2hb_weapon();
    let Some(l) = live() else { return };
    let r = raw_cycle(&l, "m5_halftrack_m2hb_hmg_mp").unwrap();
    let d = timing_drifts("offline m5", &off, &r);
    assert!(d.is_empty(), "{}", d.join("\n"));
    assert!(dps_drifts("offline m5", &off, &r).is_empty());
    let live_w = l.blueprint("m5_halftrack_squad_mp").weapon;
    for (a, b) in [
        (off.damage, live_w.damage),
        (off.acc_near, live_w.acc_near),
        (off.acc_far, live_w.acc_far),
        (off.pen_near, live_w.pen_near),
        (off.pen_far, live_w.pen_far),
        (off.range_far, live_w.range_far),
        (off.range_mid, live_w.range_mid),
    ] {
        assert!(close(a, b), "{a} vs {b}");
    }
}

#[test]
#[ignore]
fn report_m48_barrages() {
    let Some(l) = live() else { return };
    for row in crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES {
        let base = row.effect();
        if !matches!(base, crate::doctrine::DoctrineEffect::Barrage { .. }) {
            continue;
        }
        let liv = l.db.live_doctrine_effect(row);
        let b = l.db.retail_barrages.get(row.rgd_path);
        eprintln!(
            "OFFMAP {} abilities={:?}\n   guess {base:?}\n   live  {liv:?}\n   raw {:?}",
            row.name,
            row.abilities,
            b.map(|b| (b.ability.clone(), b.shells(), b.recharge_secs)),
        );
        for g in b.map(|b| b.groups.as_slice()).unwrap_or(&[]) {
            eprintln!(
                "     group {} {} salvo={} delay={} interval={:?} radius={} repeat={:?} shells={} times={:?} shell={:?}",
                g.action,
                g.weapon,
                g.num_salvo,
                g.prep_delay_secs,
                g.shell_interval_secs,
                g.radius,
                g.repeat,
                g.shells(),
                g.fire_times(1.0).iter().take(6).collect::<Vec<_>>(),
                g.shell.as_ref().map(|s| (
                    s.cycle.damage,
                    s.aoe_radius,
                    s.rounds_per_salvo(),
                    s.windup_secs(),
                    s.flat_cycle_secs(),
                    s.range_min,
                    s.cycle.range_max
                )),
            );
        }
    }
}

// ---------------------------------------------------------------------------------------
// Off-map barrages, read live
// ---------------------------------------------------------------------------------------

fn strike_row(stem: &str) -> &'static crate::doctrine::DoctrineAbility {
    crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .find(|r| {
            r.abilities.contains(&stem)
                && matches!(r.effect(), crate::doctrine::DoctrineEffect::Barrage { .. })
        })
        .unwrap_or_else(|| panic!("no barrage row {stem}"))
}

fn live_strike_world(l: Live) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        l.db,
        &MatchSetup {
            seed: 48,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    for p in &mut w.players {
        p.resources.munitions = 9000.0;
    }
    w
}

/// Every off-map artillery strike reads its shells, timing, scatter and blast from the
/// archive (the keyword profile once fired the 152 mm as 5 shells and Assault Artillery as
/// smoke). Pinned against `attrib/abilities/**` and the fired `weapon/**` files.
#[test]
fn off_map_strikes_read_their_live_barrage() {
    let Some(l) = live() else { return };
    let db = &l.db;
    let b = |stem: &str| {
        db.retail_barrages
            .get(strike_row(stem).rgd_path)
            .unwrap_or_else(|| panic!("{stem} not read live"))
    };
    assert!(
        db.retail_barrages.len() >= 25,
        "live barrages: {}",
        db.retail_barrages.len()
    );

    // Soviet 152 mm: 12 shells, 3 s prep, 0.625 s apart in a 25 m disc, 200 HP 8 m blasts.
    let s152 = b("shock_152_artillery_offmap_mp");
    assert_eq!(s152.shells(), 12);
    let g = &s152.groups[0];
    assert!(
        close(g.prep_delay_secs, 3.0) && close(g.interval_secs(), 0.625) && close(g.radius, 25.0)
    );
    let shell = g.shell.as_ref().unwrap();
    assert!(
        close(shell.cycle.damage, 200.0)
            && close(shell.aoe_radius, 8.0)
            && close(shell.range_min, 35.0)
    );

    // Time on Target: a ranging shot, four, then three converging (1 + 4 + 3).
    let tot = b("time_on_target_artillery");
    assert_eq!(
        tot.groups.iter().map(|g| g.shells()).collect::<Vec<_>>(),
        vec![1, 4, 3]
    );
    assert_eq!(
        tot.groups
            .iter()
            .map(|g| g.prep_delay_secs)
            .collect::<Vec<_>>(),
        vec![4.0, 5.0, 6.0]
    );

    // 240 mm: a 400 HP ranging shot at 5 s, then six 320 HP shells from 10 s, 8 s apart.
    let h240 = b("siege_240mm_barrage");
    assert_eq!(h240.shells(), 7);
    assert!(close(h240.groups[1].interval_secs(), 8.0) && close(h240.groups[1].radius, 30.0));
    assert!(close(h240.max_damage(), 400.0));

    // Railway gun: 3 x 600 HP, the follow-ups 6 + 8 s in.
    let rail = b("railway_gun_artillery");
    assert_eq!(rail.shells(), 3);
    assert!(
        close(rail.groups[1].prep_delay_secs, 14.0) && close(rail.groups[1].interval_secs(), 12.0)
    );

    // Overwatch strikes repeat: Sector 1 shell every 3 s for 45 s, Zeroing every 5 s.
    assert_eq!(b("sector_artillery").groups[0].repeat, Some((3.0, 45.0)));
    assert_eq!(b("sector_artillery").shells(), 15);
    assert_eq!(b("zeroing_artillery").shells(), 9);

    // Assault Artillery is a 105 mm HE barrage (20 + 10) closed by a smoke screen.
    let aa = b("assault_artillery");
    assert_eq!(
        aa.groups
            .iter()
            .filter(|g| g.damage() >= 100.0)
            .map(|g| g.shells())
            .sum::<u32>(),
        30
    );
    let crate::doctrine::DoctrineEffect::Barrage {
        payload, damage, ..
    } = db.live_doctrine_effect(strike_row("assault_artillery"))
    else {
        unreachable!()
    };
    assert_eq!(payload, crate::doctrine::StrikePayload::Blast);
    assert!(close(damage, 160.0));

    // Smoke strikes drop their own three smoke bombs (M85, BUG-519).
    let smoke = strike_row("off_map_smoke_artillery");
    assert!(crate::indirect::retail_barrages::fires_live_barrage(
        &smoke.effect(),
        b("off_map_smoke_artillery")
    ));
    let crate::doctrine::DoctrineEffect::Barrage {
        payload, shells, ..
    } = db.live_doctrine_effect(smoke)
    else {
        unreachable!()
    };
    assert_eq!(
        (payload, shells),
        (crate::doctrine::StrikePayload::Smoke, 3)
    );
}

/// Casting the 152 mm strike lands its twelve live shells on the retail timeline, each in
/// the 25 m scatter disc with the 200 HP, 8 m blast.
#[test]
fn a_live_off_map_strike_lands_its_retail_shells() {
    let Some(l) = live() else { return };
    let row = strike_row("shock_152_artillery_offmap_mp");
    let g = l.db.retail_barrages[row.rgd_path].groups[0].clone();
    let mut w = live_strike_world(l);
    let before = w.grenades.len();
    w.execute_doctrine(0, row, 30.0, -20.0);
    let shells = &w.grenades[before..];
    assert_eq!(shells.len(), 12);
    let want = g.fire_times(1.0);
    // Milestone 49 (BUG-055): each shell lands its incoming flight after it is fired, and
    // Milestone 85 (BUG-508, BUG-509): it falls from its own `source_offset`, each gap drawn
    // from 0.5 to 0.75 s.
    let flight = w.m49_offmap_group_flight_secs(&g);
    assert_eq!(Some(flight), g.drop_secs());
    assert!((2.0..=5.0).contains(&flight), "{flight}");
    assert_eq!(g.shell_interval_range, Some((0.5, 0.75)));
    assert!(close(shells[0].fuse_total, want[0] + flight));
    for pair in shells.windows(2) {
        let gap = pair[1].fuse_total - pair[0].fuse_total;
        assert!((0.499..=0.751).contains(&gap), "gap {gap}");
    }
    for s in shells {
        assert!(((s.target_x - 30.0).powi(2) + (s.target_z + 20.0).powi(2)).sqrt() <= 25.0 + 1e-3);
        assert_eq!(
            s.payload,
            GrenadePayload::Shell {
                radius_dm: 80,
                damage: 200
            }
        );
    }
    assert!(close(want[0], 3.0 + 2.0) && close(want[11] - want[0], 11.0 * 0.625));
}

/// Kit barrages (mortar, howitzer and rocket abilities on a squad's command card) against
/// the separate read of the ability and its tubes in [`crate::indirect::indirect_fire::IndirectBook`]:
/// shells, shell interval, blast, wind-up and scatter. Returns `(checked, drifts)`.
fn kit_barrage_drifts(l: &Live) -> (usize, Vec<String>) {
    let idx = crate::stats::RgdPathIndex::build(&l.vfs);
    let mut checked = 0;
    let mut out = Vec::new();
    for kit in l.db.squad_kits.values() {
        for a in kit.abilities.iter().filter(|a| a.shells > 0) {
            if a.stem.ends_with("interrogation") {
                continue; // the officer's own rifle, fired at a wounded man
            }
            // A tank crew's grenades and smoke are no barrage in the sim: read them here.
            let crew = || {
                crate::indirect::retail_barrages::decode_retail_barrage(
                    &l.vfs,
                    idx.ability(&a.stem, &kit.faction)?,
                    |w| idx.weapons.get(&w.to_ascii_lowercase()).cloned(),
                )
            };
            let own = l.db.indirect.barrage(&kit.sbps, &a.stem).cloned();
            let Some(b) = own.or_else(crew) else {
                out.push(format!("{} {}: no artillery action", kit.sbps, a.stem));
                continue;
            };
            let g = &b.groups[0];
            let Some(s) = l.db.indirect.shells.get(&g.weapon).or(g.shell.as_ref()) else {
                continue; // fires a hardpoint weapon: covered by the weapon audit
            };
            checked += 1;
            let shells: u32 = b
                .groups
                .iter()
                .filter(|g| g.gate.is_none_or(|gate| gate.open_at_order(0)))
                .map(|g| g.shells())
                .sum();
            // One shell a tube (the Firefly's tulips) has no interval.
            let interval = match g.shell_interval_secs {
                None if g.shells() == 1 => a.shell_interval_secs,
                own => own.unwrap_or(s.flat_cycle_secs()),
            };
            let want = [
                ("shells", a.shells as f32, shells as f32),
                ("interval", a.shell_interval_secs, interval),
                ("damage", a.damage, s.cycle.damage),
                ("aoe", a.aoe_radius, s.aoe_radius),
                ("windup", a.windup_secs, s.windup_secs()),
                ("scatter", a.scatter, s.scatter_distance_max),
                ("scatter_ratio", a.scatter_ratio, s.scatter_distance_ratio),
                ("range_max", a.range_max, b.ability_range),
                ("recharge", a.recharge_secs, b.recharge_secs.max(0.0)),
            ];
            for (what, kit_v, raw) in want {
                if (kit_v - raw).abs() > 2e-3 + 2e-3 * raw.abs() {
                    out.push(format!(
                        "{} {} {what}: kit {kit_v} raw {raw}",
                        kit.sbps, a.stem
                    ));
                }
            }
        }
    }
    out.sort();
    out.dedup();
    (checked, out)
}

#[test]
#[ignore]
fn report_m48_kit_barrages() {
    let Some(l) = live() else { return };
    let (n, d) = kit_barrage_drifts(&l);
    eprintln!("checked {n}");
    for line in d {
        eprintln!("KIT {line}");
    }
}

/// Every kit barrage matches an independent read of its ability and weapon; off-map kit
/// calls fire their whole multi-wave live timeline.
#[test]
fn kit_barrages_match_the_live_abilities() {
    let Some(l) = live() else { return };
    let (n, drifts) = kit_barrage_drifts(&l);
    assert!(n >= 80, "kit barrages checked: {n}");
    assert!(
        drifts.is_empty(),
        "kit barrage drift:\n{}",
        drifts.join("\n")
    );
    // OKW Coordinated Barrage: 3 shells, then 2 more 1.5 s later.
    let cb = &l.db.retail_kit_barrages["coordinated_barrage"];
    assert_eq!(cb.shells(), 5);
    // WC51 155 mm call: 5 + 4 + 3 shells in three waves.
    assert_eq!(
        l.db.retail_kit_barrages["wc51_artillery_155mm_mp"].shells(),
        12
    );
    let mut w = live_strike_world(l);
    let sid = *w
        .squads
        .iter()
        .find(|(_, s)| s.owner == 0)
        .expect("a starting squad")
        .0;
    let before = w.grenades.len();
    assert!(w.m48_fire_kit_offmap_barrage(sid, "coordinated_barrage", (20.0, 10.0)));
    let fired = &w.grenades[before..];
    assert_eq!(fired.len(), 5);
    assert!(fired.iter().all(|g| g.payload
        == GrenadePayload::Shell {
            radius_dm: 60,
            damage: 160
        }));
}

// ---------------------------------------------------------------------------------------
// Penetration and deflection
// ---------------------------------------------------------------------------------------

fn pen_drifts(label: &str, w: &WeaponStats, r: &RetailWeaponCycle) -> Vec<String> {
    let mut out = Vec::new();
    for (band, fielded, raw) in [
        ("near", w.pen_near, r.penetration.near),
        ("mid", w.pen_mid, r.penetration.mid),
        ("far", w.pen_far, r.penetration.far),
        (
            "deflection_damage",
            w.deflection_damage_multiplier,
            r.deflection_damage_multiplier,
        ),
    ] {
        if !close(fielded, raw) {
            out.push(format!(
                "{label} [{}] pen {band}: {fielded} fielded, {raw} retail",
                r.stem
            ));
        }
    }
    out
}

/// Penetration and deflection damage of every fielded squad weapon and slot weapon (tank,
/// TD and AT guns, PTRS, Bazooka, Panzerschreck, PIAT, Boys) against its weapon file.
fn all_pen_drifts(l: &Live) -> (Vec<String>, usize) {
    let mut drifts = Vec::new();
    let mut audited = 0;
    for stem in playable_stems(l) {
        for (label, w) in fielded_weapons(l, &stem) {
            let Some(mut r) = raw_cycle(l, &w.weapon_stem) else {
                continue;
            };
            audited += 1;
            // The dummy turrets of the intentional list (Priest, Sexton, Land Mattress,
            // Walking Stuka) author no penetration; the sim's stand-in shell does.
            let raw_pen = r.penetration.near + r.penetration.mid + r.penetration.far;
            if label.ends_with("primary")
                && INTENTIONAL_DAMAGE.contains(&stem.as_str())
                && raw_pen <= 0.0
            {
                r.penetration = crate::combat::weapon_cycle::Nmf {
                    near: w.pen_near,
                    mid: w.pen_mid,
                    far: w.pen_far,
                };
            }
            drifts.extend(pen_drifts(&label, &w, &r));
        }
    }
    if let Some(slots) = l.db.live_slot_weapons.as_ref() {
        for (k, w) in slots.iter() {
            let Some(r) = raw_cycle(l, &w.weapon_stem) else {
                continue;
            };
            audited += 1;
            drifts.extend(pen_drifts(&format!("slot {k}"), w, &r));
        }
    }
    drifts.sort();
    (drifts, audited)
}

#[test]
#[ignore]
fn report_m48_pen_drifts() {
    let Some(l) = live() else { return };
    let (d, n) = all_pen_drifts(&l);
    eprintln!("audited {n}, drifts {}", d.len());
    for line in d {
        eprintln!("PEN {line}");
    }
}

/// Every infantry AT snare carries its weapon's retail penetration bands and range, and
/// samples them the way the sim samples the weapon itself.
#[test]
fn at_snares_carry_their_live_penetration() {
    let Some(l) = live() else { return };
    for row in crate::stats::RETAIL_AT_SNARES {
        let r = raw_cycle(&l, row.weapon).unwrap_or_else(|| panic!("{}", row.weapon));
        let p = r.penetration;
        assert_eq!(row.penetration, [p.near, p.mid, p.far], "{}", row.weapon);
        assert!(close(row.weapon_range, r.range_max), "{} range", row.weapon);
        // The weapon as the sim's own decoder fields it.
        let mut w = WeaponStats::default();
        crate::stats::patch_weapon_from_rgd(&l.vfs, &l.weapons[row.weapon], &mut w, false);
        for d in [0.5, 8.0, 15.0, 18.0] {
            assert!(
                close(w.interp_penetration(d), row.penetration_at(d)),
                "{} at {d} m",
                row.weapon
            );
        }
    }
    let pf = crate::stats::retail_at_snare("grenadier_panzerfaust_mp").unwrap();
    assert!(close(pf.penetration_at(5.0), 160.0) && close(pf.penetration_at(30.0), 140.0));
}

/// An RPG-43 (100 penetration) on armor 40 times thicker always bounces: no damage, no
/// snare (it used to penetrate anything).
#[test]
fn an_at_grenade_bounces_off_armor_it_cannot_beat() {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 48,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    w.players[0].resources.munitions = 9000.0;
    w.players[0].unlocked_at_grenade = true;
    let thrower = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    for (id, x) in [(thrower, 0.0), (tank, 10.0)] {
        let s = w.squads.get_mut(&id).unwrap();
        s.x = x;
        s.z = 0.0;
    }
    {
        let t = w.squads.get_mut(&tank).unwrap();
        t.armor_front = 4000.0;
        t.armor_rear = 4000.0;
        for hp in &mut t.model_hps {
            *hp *= 0.5;
        }
    }
    let hp = w.squads[&tank].total_hp();
    w.apply_commands(
        0,
        &[SimCommand::ThrowAtGrenade {
            squad_id: thrower,
            x: 10.0,
            z: 0.0,
        }],
    );
    // BUG-244 (M66): the snare fires after its wind-up.
    w.finish_snare_windups();
    assert!(w.squads[&thrower].at_grenade_cooldown_ticks > 0, "thrown");
    // BUG-448 (M79): a deflected RPG-43 still lands its retail `deflection_damage_multiplier`
    // (0.8) of its 100 damage, and never snares the engine.
    let lost = hp - w.squads[&tank].total_hp();
    let want = 100.0 * crate::abilities::at_snares::snare_deflection_damage_mult("rpg_43_anti_tank_grenade_mp");
    assert!((lost - want).abs() < 1.0, "bounced for {lost}, want {want}");
    assert!(!w.squads[&tank].engine_damaged);
}

/// Near / mid / far penetration and deflection damage of every fielded weapon (tanks, TDs,
/// AT guns, PTRS, Bazooka, Panzerschreck, PIAT, Boys and every slot weapon) match the
/// archive.
#[test]
fn every_weapon_penetrates_at_the_retail_rate() {
    let Some(l) = live() else { return };
    let (d, n) = all_pen_drifts(&l);
    assert!(n >= 480, "weapons audited: {n}");
    assert!(d.is_empty(), "penetration drift:\n{}", d.join("\n"));
    let slots = l.db.live_slot_weapons.as_ref().expect("live slot weapons");
    for want in ["ptrs", "bazooka", "panzerschreck", "piat"] {
        assert!(
            slots.values().any(|w| w.weapon_stem.contains(want)),
            "no slot weapon {want}"
        );
    }
}
