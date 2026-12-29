//! Milestone 36: the 163-squad live zero-drift gate (body, cost, reinforce, handling,
//! primary and secondary weapons, Vet 1-5), live slot weapons, the M37 visual-state
//! contract and the M38 voice-trigger contract.
//!
//! Live tests skip when no CoH2 install is found.
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{
    fielded_ballistic, live, raw_ballistics, vet_drifts, Live,
};
use poz2_rgd::{RgdTable, RgdValue};
use std::collections::{BTreeMap, BTreeSet};

/// The 163 playable squads: the squad-kit table's keys.
fn playable_stems(l: &Live) -> Vec<String> {
    let mut v: Vec<String> = l.db.squad_kits.keys().cloned().collect();
    v.sort();
    v
}

/// The loadout entity the loader reads the body from: the sole entry, else the first
/// entry with more than one model (a team weapon's crew).
#[allow(
    clippy::type_complexity,
    reason = "tuple result, destructured at its few call sites"
)]
pub(crate) fn body_entity(l: &Live, stem: &str) -> Option<(u32, RgdTable, Vec<(u32, RgdTable, String)>)> {
    let sbps = l.rgd(l.sbps.get(stem)?);
    let list = sbps
        .root
        .get_path(&["squad_loadout_ext", "unit_list"])
        .and_then(RgdValue::as_table)?;
    let mut all = Vec::new();
    for e in &list.entries {
        let t = e.value.as_table()?;
        let n = t
            .get("num")
            .and_then(RgdValue::as_f32)
            .unwrap_or(0.0)
            .round() as u32;
        let ty = t.get("type").and_then(RgdValue::as_str).unwrap_or("");
        if n == 0 || ty.is_empty() {
            continue;
        }
        let Some(p) = l.ebps.get(&ty.to_ascii_lowercase()) else {
            continue;
        };
        all.push((n, l.rgd(p).root, ty.to_ascii_lowercase()));
    }
    let pick = if all.len() == 1 {
        all.first()
    } else {
        all.iter().find(|(n, _, _)| *n > 1).or(all.first())
    }?;
    Some((pick.0, pick.1.clone(), all))
}

fn f(t: &RgdTable, p: &[&str]) -> Option<f32> {
    t.get_path(p).and_then(RgdValue::as_f32)
}

/// Every body, handling and reinforce drift of a fielded squad against its archive files.
fn body_drifts(l: &Live, stem: &str) -> Vec<String> {
    let Some(bp) = l.try_blueprint(stem) else {
        return vec![format!("{stem}: not fielded")];
    };
    let Some((n, body, all)) = body_entity(l, stem) else {
        return vec![format!("{stem}: no loadout")];
    };
    let mut out = Vec::new();
    let mut chk = |field: &str, fielded: f32, retail: Option<f32>| {
        if let Some(r) = retail
            && (fielded - r).abs() > (r.abs() * 1e-3).max(1e-3)
        {
            out.push(format!("{stem} {field}: {fielded} fielded, {r} retail"));
        }
    };
    chk(
        "hp",
        bp.hp_per_model,
        f(&body, &["health_ext", "hitpoints"]).filter(|v| *v > 10.0),
    );
    chk(
        "armor",
        bp.armor_front,
        f(&body, &["health_ext", "armor"]).filter(|v| *v > 0.0),
    );
    chk(
        "rear_armor",
        bp.armor_rear,
        f(&body, &["health_ext", "rear_armor"]).filter(|v| *v > 0.0),
    );
    chk(
        "target_size",
        bp.target_size,
        f(&body, &["health_ext", "target_size"]).filter(|v| *v > 0.0),
    );
    // An anti-tank gun moves on its carriage (M56 BUG-117): the lone gun entity's
    // `moving_ext` sets the squad's motion, Relic's `-1` meaning the engine default
    // (3.0 / 4.0), and a carriage with no speed (the emplaced Pak 43) keeps the crew's walk.
    // Milestone 63 (BUG-211): every gun on a carriage, whatever role the sim files it under
    // (the 45 mm, HM-120, pack howitzer, leIG 18 and Land Mattress too): a `team_weapons`
    // entity that rolls (`speed_max`) and turns under 200 deg/s.
    let is_gun_entity = |e: &(u32, RgdTable, String)| {
        l.ebps
            .get(&e.2)
            .is_some_and(|p| p.contains("/team_weapons/"))
    };
    let carriage = all
        .iter()
        .find(|e| {
            let rot = f(&e.1, &["moving_ext", "rotation_rate"]).unwrap_or(0.0);
            all.len() > 1
                && is_gun_entity(e)
                && (bp.role == SquadRole::AtGun
                    || (f(&e.1, &["moving_ext", "speed_max"]).unwrap_or(0.0) > 0.5
                        && (1.0..200.0).contains(&rot)))
        })
        .map(|e| e.1.clone());
    if let Some(gun) = &carriage {
        let mv = |k: &str| f(gun, &["moving_ext", k]);
        let default = |v: Option<f32>, d: f32| v.map(|v| if v < 0.0 { d } else { v });
        let crew_speed = f(&body, &["moving_ext", "speed_max"]).filter(|v| *v > 0.5);
        chk(
            "speed",
            bp.speed,
            mv("speed_max").filter(|v| *v > 0.5).or(crew_speed),
        );
        chk(
            "accel",
            bp.acceleration,
            default(mv("acceleration"), 3.0).filter(|v| (0.05..40.0).contains(v)),
        );
        chk(
            "decel",
            bp.deceleration,
            default(mv("deceleration"), 4.0).filter(|v| (0.05..60.0).contains(v)),
        );
        chk(
            "rotation",
            bp.rotation_rate_deg,
            mv("rotation_rate").filter(|v| (1.0..200.0).contains(v)),
        );
    } else {
        chk(
            "speed",
            bp.speed,
            f(&body, &["moving_ext", "speed_max"]).filter(|v| *v > 0.5),
        );
        chk(
            "accel",
            bp.acceleration,
            f(&body, &["moving_ext", "acceleration"]).filter(|v| (0.05..40.0).contains(v)),
        );
        chk(
            "decel",
            bp.deceleration,
            f(&body, &["moving_ext", "deceleration"]).filter(|v| (0.05..60.0).contains(v)),
        );
        chk(
            "rotation",
            bp.rotation_rate_deg,
            f(&body, &["moving_ext", "rotation_rate"]).filter(|v| (1.0..1500.0).contains(v)),
        );
    }
    chk(
        "sight",
        bp.vision_radius,
        f(&body, &["sight_ext", "sight_package", "outer_radius"]).filter(|v| *v > 10.0),
    );
    // Squad size: every soldier the loadout spawns; a team weapon's gun (its lone `num` 1
    // entity) is not a soldier.
    let is_gun = |e: &(u32, RgdTable, String)| all.len() > 1 && is_gun_entity(e);
    let soldiers: u32 = all.iter().filter(|e| !is_gun(e)).map(|e| e.0).sum();
    chk(
        "models",
        bp.models as f32,
        Some(if soldiers > 0 { soldiers } else { n } as f32),
    );
    // Reinforcement: one soldier of the body entity at `cost_percentage` / `time_percentage`
    // of its `cost_ext`; no `squad_reinforce_ext` or an emplacement body means none.
    let sbps = l.rgd(&l.sbps[stem]);
    let pct = |k: &str| {
        f(
            &sbps.root,
            &["squad_reinforce_ext", "time_cost_percentage", k],
        )
    };
    let rbody = all
        .iter()
        .filter(|e| !is_gun(e))
        .find(|e| e.0 > 1)
        .or_else(|| all.iter().find(|e| !is_gun(e)));
    let (mp, secs) = match (pct("cost_percentage"), rbody) {
        (Some(cp), Some(b)) if !b.2.contains("emplacement") => (
            (f(&b.1, &["cost_ext", "time_cost", "cost", "manpower"]).unwrap_or(0.0) * cp).round(),
            f(&b.1, &["cost_ext", "time_cost", "time_seconds"]).unwrap_or(0.0)
                * pct("time_percentage").unwrap_or(1.0),
        ),
        _ => (0.0, 0.0),
    };
    chk("reinforce_mp", bp.reinforce_cost_mp, Some(mp));
    chk(
        "reinforce_secs",
        bp.reinforce_time_per_model_secs,
        Some(secs),
    );
    out
}

/// Squads the archive arms with no weapon of their own: trucks, the ambulance, the glider
/// and the Goliath (its charge is an ability).
const UNARMED: &[&str] = &[
    "opel_blitz_squad_mp",
    "zis_6_supply_truck_mp",
    "dodge_wc51_ambulance_squad_mp",
    "glider_commandos_only_mp",
    "goliath_mp",
];

/// Deliberate departures from a retail primary, by squad and field: barrage vehicles fire
/// their rockets and shells through abilities and keep a damage figure for the generic
/// attack order; snipers one-shot by the sim's own kill rule.
const INTENTIONAL_PRIMARY: &[(&str, &str)] = &[
    ("sniper_team_mp", "damage"),
    ("sniper_squad_mp", "damage"),
    ("katyusha_bm-13n_squad_mp", "damage"),
    ("m7b1_priest_squad_mp", "damage"),
    ("brit_land_mattress_launcher_squad_mp", "damage"),
    ("churchill_avre_squad_mp", "damage"),
    ("panzerwerfer_squad_mp", "damage"),
    ("sdkfz_251_wurfrahmen_40_halftrack_squad_mp", "damage"),
    ("sexton_spg_squad_mp", "damage"),
    ("t34_calliope_squad_mp", "damage"),
];

fn intentional_primary(stem: &str, field: &str) -> bool {
    INTENTIONAL_PRIMARY
        .iter()
        .any(|(s, f)| *s == stem && (*f == "*" || *f == field))
}

/// Retail weapon stems a squad's loadout entities mount on any hardpoint.
fn hardpoint_weapon_stems(l: &Live, stem: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some((_, _, all)) = body_entity(l, stem) else {
        return out;
    };
    fn walk(t: &RgdTable, out: &mut Vec<String>) {
        for e in &t.entries {
            if let Some(sub) = e.value.as_table() {
                if let Some(w) = sub.get("weapon").and_then(RgdValue::as_str) {
                    let w = w
                        .rsplit(['\\', '/'])
                        .next()
                        .unwrap_or(w)
                        .trim_end_matches(".lua");
                    let w = w.trim_end_matches(".rgd").to_ascii_lowercase();
                    if !w.is_empty() {
                        out.push(w);
                    }
                }
                walk(sub, out);
            }
        }
    }
    for (_, ebps, _) in &all {
        if let Some(c) = ebps.get("combat_ext").and_then(RgdValue::as_table) {
            walk(c, &mut out);
        }
        out.extend(l.spawn_guns(ebps).0.into_iter().map(|g| g.1));
    }
    out.sort();
    out.dedup();
    out
}

/// The primary the squad fields, by its `weapon_stem`, against that retail weapon file.
/// A transport whose retail primary is a dummy fields one of its real hardpoint guns.
fn primary_drifts(l: &Live, stem: &str) -> Vec<String> {
    let bp = l.blueprint(stem);
    let ws = bp.weapon.weapon_stem.to_ascii_lowercase();
    if UNARMED.contains(&stem) {
        return if bp.weapon.damage > 0.0 && !ws.is_empty() {
            vec![format!("{stem}: armed with {ws}, retail is unarmed")]
        } else {
            Vec::new()
        };
    }
    let retail = l
        .fielded_weapon_file(stem, &bp)
        .map(|w| w.to_ascii_lowercase());
    // A transport whose only modeled gun is a dummy and that has no stock hardpoint gun is
    // unarmed until an upgrade fits one (the WC51 before its .50 cal, the Schwerer).
    let dummy = retail
        .as_deref()
        .is_some_and(crate::vehicles::vehicle_secondary_weapons::is_dummy_weapon_stem);
    // The "gun" of the infrared half-track is its lamp.
    let lamp = retail.as_deref() == Some("infrared_searchlight_mp");
    if (dummy || lamp) && bp.weapon.damage <= 0.0 {
        return Vec::new();
    }
    if ws.is_empty() {
        return vec![format!("{stem}: primary carries no retail weapon stem")];
    }
    let mut out = Vec::new();
    if retail.as_deref() != Some(ws.as_str()) {
        let promoted = dummy && hardpoint_weapon_stems(l, stem).contains(&ws);
        if !promoted && !intentional_primary(stem, "stem") {
            out.push(format!("{stem}: fields {ws}, retail primary {retail:?}"));
        }
    }
    for (field, v) in raw_ballistics(l, &ws) {
        let d = fielded_ballistic(&bp.weapon, field);
        if (d - v).abs() > (v.abs() * 1e-3).max(1e-3) && !intentional_primary(stem, field) {
            out.push(format!("{stem} [{ws}] {field}: {d} fielded, {v} retail"));
        }
    }
    out
}

/// Every secondary weapon against its retail weapon file.
fn secondary_drifts(l: &Live, stem: &str) -> Vec<String> {
    let bp = l.blueprint(stem);
    let mut out = Vec::new();
    for sw in &bp.secondary_weapons {
        if sw.weapon.weapon_stem != sw.weapon_stem {
            out.push(format!(
                "{stem} hp{} {}: weapon_stem {}",
                sw.hardpoint, sw.weapon_stem, sw.weapon.weapon_stem
            ));
        }
        for (field, v) in raw_ballistics(l, &sw.weapon_stem) {
            let d = fielded_ballistic(&sw.weapon, field);
            if (d - v).abs() > (v.abs() * 1e-3).max(1e-3) {
                out.push(format!(
                    "{stem} hp{} [{}] {field}: {d} fielded, {v} retail",
                    sw.hardpoint, sw.weapon_stem
                ));
            }
        }
    }
    out
}

#[test]
#[ignore]
fn report_m36_live_drifts() {
    let Some(l) = live() else { return };
    let stems = playable_stems(&l);
    eprintln!("{} playable squads", stems.len());
    let filt = std::env::var("M36_FILTER").unwrap_or_default();
    for stem in &stems {
        if !filt.is_empty() && !stem.contains(&filt) {
            continue;
        }
        if l.try_blueprint(stem).is_none() {
            eprintln!("MISSING {stem}");
            continue;
        }
        if std::env::var("M36_VERBOSE").is_ok() {
            let bp = l.blueprint(stem);
            eprintln!(
                "UNIT {stem} role={:?} primary={} dmg={} secondaries={:?} visuals={:?}",
                bp.role,
                bp.weapon.weapon_stem,
                bp.weapon.damage,
                bp.secondary_weapons
                    .iter()
                    .map(|s| (
                        s.hardpoint,
                        s.mount,
                        s.weapon_stem.clone(),
                        s.required_upgrade.clone()
                    ))
                    .collect::<Vec<_>>(),
                bp.retail_visuals,
            );
        }
        for d in body_drifts(&l, stem) {
            eprintln!("BODY {d}");
        }
        for d in vet_drifts(&l, stem) {
            eprintln!("VET {d}");
        }
        for d in primary_drifts(&l, stem) {
            eprintln!("WPN {d}");
        }
        for d in secondary_drifts(&l, stem) {
            eprintln!("SEC {d}");
        }
    }
}

fn walk_animator(t: &RgdTable, out: &mut Vec<(String, String)>) {
    if t.get("$REF").and_then(RgdValue::as_str) == Some("action\\animator_set_state.lua") {
        let m = t
            .get("state_machine_name")
            .and_then(RgdValue::as_str)
            .unwrap_or("");
        let s = t
            .get("do_action_state_name")
            .and_then(RgdValue::as_str)
            .unwrap_or("");
        out.push((m.to_string(), s.to_string()));
        return;
    }
    for e in &t.entries {
        if let Some(s) = e.value.as_table() {
            walk_animator(s, out);
        }
    }
}

#[test]
#[ignore]
fn census_m36_animator_states() {
    let Some(l) = live() else { return };
    let mut census: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for stem in playable_stems(&l) {
        let sbps = l.rgd(&l.sbps[&stem]);
        if let Some(v) = sbps
            .root
            .get("squad_veterancy_ext")
            .and_then(RgdValue::as_table)
        {
            let mut out = Vec::new();
            walk_animator(v, &mut out);
            for (m, s) in out {
                census
                    .entry(format!("VET {m}={s}"))
                    .or_default()
                    .push(stem.clone());
            }
        }
    }
    for e in l.vfs.iter() {
        let p = &e.vfs_path;
        let tag = if p.starts_with("attrib/upgrade/") && p.ends_with("_mp.rgd") {
            "UPG"
        } else if p.starts_with("attrib/slot_item/") {
            "SLOT"
        } else {
            continue;
        };
        let r = l.rgd(p);
        let mut out = Vec::new();
        walk_animator(&r.root, &mut out);
        let stem = p
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".rgd")
            .to_string();
        for (m, s) in out {
            census
                .entry(format!("{tag} {m}={s}"))
                .or_default()
                .push(stem.clone());
        }
    }
    for (k, v) in census {
        eprintln!("{k}: {} {:?}", v.len(), &v[..v.len().min(12)]);
    }
}

// ---- helpers for the sim tests ------------------------------------------------------------

fn world(db: ArmyStatsDb, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 36,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn spawn(w: &mut SimWorld, l: &Live, pid: PlayerId, stem: &str) -> SquadId {
    let id = w.spawn_blueprint(pid, l.blueprint(stem)).expect(stem);
    let sq = w.squads.get_mut(&id).unwrap();
    if sq.retail_squad.is_empty() {
        sq.retail_squad = stem.to_string();
    }
    id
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
}

fn steps(w: &mut SimWorld, n: u32) {
    for _ in 0..n {
        w.step();
    }
}

// ---- 1. The 163-squad zero-drift gate -------------------------------------------------------

#[test]
fn every_playable_squad_matches_the_archive() {
    let Some(l) = live() else { return };
    let stems = playable_stems(&l);
    assert_eq!(stems.len(), 170, "playable squads");
    let mut drifts = Vec::new();
    let (mut vet_tables, mut secondaries) = (0usize, 0usize);
    for stem in &stems {
        let bp = l
            .try_blueprint(stem)
            .unwrap_or_else(|| panic!("{stem}: not fielded"));
        assert!(l.db.live_squads.contains(stem), "{stem}: not read live");
        vet_tables += usize::from(!bp.vet_ranks.is_empty());
        secondaries += bp.secondary_weapons.len();
        drifts.extend(body_drifts(&l, stem));
        drifts.extend(vet_drifts(&l, stem));
        drifts.extend(primary_drifts(&l, stem));
        drifts.extend(secondary_drifts(&l, stem));
    }
    eprintln!(
        "M36 gate: {} squads, {vet_tables} vet tables, {secondaries} secondary weapons",
        stems.len()
    );
    assert!(
        drifts.is_empty(),
        "drift from the archive:\n{}",
        drifts.join("\n")
    );
    assert!(
        secondaries >= 100,
        "secondary weapons decoded: {secondaries}"
    );
}

#[test]
fn the_t70_and_the_m5_are_read_live_not_hand_built() {
    let Some(l) = live() else { return };
    let t70 = variant_blueprint(&l.db, UnitVariant::T70);
    assert_eq!(t70.retail_squad, "t-70m_mp");
    assert_eq!(t70.weapon.weapon_stem, "t70_m1938_45mm_mp");
    assert!(
        t70.secondary_weapons
            .iter()
            .any(|s| s.weapon_stem == "t70_coaxial_vehicle_turret_mp")
    );
    for stem in ["m5_halftrack_squad_mp", "m5_halftrack_squad_brits_mp"] {
        let bp = l.blueprint(stem);
        assert_eq!(
            bp.weapon.weapon_stem, "m5_halftrack_m2hb_hmg_mp",
            "{stem}: armed with its live .50 cal"
        );
        assert!(bp.weapon.damage > 0.0);
    }
    // Dummy-primary transports fight with their real hardpoint guns.
    assert_eq!(
        l.blueprint("sdkfz_251_halftrack_squad_mp")
            .weapon
            .weapon_stem,
        "halftrack_mg42_vehicle_mp"
    );
    assert_eq!(
        l.blueprint("m15a1_aa_halftrack_squad_mp")
            .weapon
            .weapon_stem,
        "m15a1_halftrack_37mm_mp"
    );
    // The WC51 .50 cal is unarmed until its 45-munition gunner upgrade.
    let wc51 = l.blueprint("dodge_wc51_50cal_squad_mp");
    assert!(wc51.weapon.damage <= 0.0);
    let gun = &wc51.secondary_weapons[0];
    assert_eq!(gun.required_upgrade.as_deref(), Some("wc51_top_gunner_mp"));
    assert_eq!(gun.mount, SecondaryMount::Pintle);
}

#[test]
fn reinforcement_uses_the_squad_s_own_retail_price_and_time() {
    let Some(l) = live() else { return };
    let mut w = world(l.db.clone(), Faction::Wehrmacht, Faction::Soviet);
    for stem in [
        "grenadier_squad_mp",
        "pioneer_squad_mp",
        "captain_squad_mp",
        "conscript_squad_mp",
    ] {
        let pid = if stem.starts_with("conscript") { 1 } else { 0 };
        let faction = w.players[pid as usize].faction;
        let bp = l.blueprint(stem);
        let id = spawn(&mut w, &l, pid, stem);
        let (mp, secs) = w.reinforce_cost_and_time(faction, id);
        assert!(bp.reinforce_cost_mp > 0.0, "{stem}");
        assert_eq!(
            (mp, secs),
            (bp.reinforce_cost_mp, bp.reinforce_time_per_model_secs),
            "{stem}"
        );
    }
}

#[test]
fn ability_only_hardpoint_guns_are_not_secondaries() {
    let Some(l) = live() else { return };
    for (stem, banned) in [
        ("katyusha_bm-13n_squad_mp", "rocket"),
        ("m7b1_priest_squad_mp", "105mm"),
        ("sexton_spg_squad_mp", "25_pounder"),
        ("brit_land_mattress_launcher_squad_mp", "rocket"),
        ("panzerwerfer_squad_mp", "rockets"),
    ] {
        let bp = l.blueprint(stem);
        let bad: Vec<_> = bp
            .secondary_weapons
            .iter()
            .filter(|s| s.weapon_stem.contains(banned))
            .collect();
        assert!(
            bad.is_empty(),
            "{stem}: ability guns fire on their own: {bad:?}"
        );
    }
    // Their machine guns still do.
    assert!(
        l.blueprint("m7b1_priest_squad_mp")
            .secondary_weapons
            .iter()
            .any(|s| s.weapon_stem.contains("50cal"))
    );
    assert!(
        l.blueprint("panzerwerfer_squad_mp")
            .secondary_weapons
            .iter()
            .any(|s| s.weapon_stem.contains("mg42"))
    );
}

#[test]
fn secondary_mounts_follow_the_retail_hardpoints() {
    let Some(l) = live() else { return };
    let mount = |stem: &str, w: &str| {
        l.blueprint(stem)
            .secondary_weapons
            .iter()
            .find(|s| s.weapon_stem == w)
            .unwrap_or_else(|| panic!("{stem}: no {w}"))
            .mount
    };
    assert_eq!(
        mount("panzer_iv_squad_mp", "generic_mg34_coaxial_mp"),
        SecondaryMount::Coaxial
    );
    assert_eq!(
        mount("panzer_iv_squad_mp", "generic_mg34_hull_mp"),
        SecondaryMount::Hull
    );
    assert_eq!(
        mount("panzer_iv_squad_mp", "mg42_turret_mounted_pziv_mp"),
        SecondaryMount::Pintle
    );
    assert_eq!(
        mount("t_34_76_squad_mp", "t34_76_85_coaxial_vehicle_hull_mp"),
        SecondaryMount::Hull
    );
    assert_eq!(
        mount("is-2_mp", "coaxial_vehicle_turret_rear_mp"),
        SecondaryMount::RearTurret
    );
    assert_eq!(
        mount("is-2_mp", "dshk_38_pintle_mounted_tank_mp"),
        SecondaryMount::Pintle
    );
    assert_eq!(
        mount("churchill_crocodile_mp", "churchill_mk7_75mm_croc_mp"),
        SecondaryMount::Coaxial
    );
    // Arcs: ±6° on the turret, ±18° on the hull, all round on a pintle, ±30° to the rear.
    let (hull, turret) = (0.0f32, 1.0f32);
    assert!(SecondaryMount::Coaxial.in_arc(hull, turret, turret + 0.09));
    assert!(!SecondaryMount::Coaxial.in_arc(hull, turret, turret + 0.15));
    assert!(SecondaryMount::Hull.in_arc(hull, turret, 0.30));
    assert!(!SecondaryMount::Hull.in_arc(hull, turret, 0.35));
    assert!(SecondaryMount::Pintle.in_arc(hull, turret, -3.0));
    assert!(SecondaryMount::RearTurret.in_arc(hull, turret, turret + std::f32::consts::PI - 0.5));
    assert!(!SecondaryMount::RearTurret.in_arc(hull, turret, turret));
}

// ---- 2. Secondaries fire with their own stats ---------------------------------------------

#[test]
fn tank_secondaries_fire_on_their_own_cycles_and_the_pintle_waits_for_its_upgrade() {
    let Some(l) = live() else { return };
    let mut w = world(l.db.clone(), Faction::Wehrmacht, Faction::Soviet);
    let tank = spawn(&mut w, &l, 0, "panzer_iv_squad_mp");
    let inf = spawn(&mut w, &l, 1, "conscript_squad_mp");
    put(&mut w, tank, 0.0, 0.0, 0.0);
    put(&mut w, inf, 0.0, 18.0, 0.0);
    w.squads.get_mut(&inf).unwrap().hold_fire = true;
    let mut seen: BTreeMap<String, u32> = BTreeMap::new();
    for _ in 0..(8 * SIM_TICK_HZ) {
        // Keep the main gun quiet so only the secondaries speak.
        w.squads.get_mut(&tank).unwrap().shot_cooldown = 100.0;
        w.squads
            .get_mut(&inf)
            .unwrap()
            .model_hps
            .iter_mut()
            .for_each(|h| *h = 1e6);
        w.step();
        for s in &w.last_shots {
            *seen.entry(s.weapon_stem.to_string()).or_default() += 1;
        }
    }
    assert!(
        seen.get("generic_mg34_coaxial_mp").copied().unwrap_or(0) > 0,
        "{seen:?}"
    );
    assert!(
        seen.get("generic_mg34_hull_mp").copied().unwrap_or(0) > 0,
        "{seen:?}"
    );
    assert!(
        !seen.contains_key("mg42_turret_mounted_pziv_mp"),
        "pintle before its upgrade: {seen:?}"
    );
    assert!(w.squads[&tank].visual_states().pintle_weapon.is_none());

    // Buying the top gunner wakes the pintle MG42.
    w.squads
        .get_mut(&tank)
        .unwrap()
        .installed_upgrades
        .push("panzer_top_gunner_mp".into());
    seen.clear();
    for _ in 0..(8 * SIM_TICK_HZ) {
        w.squads.get_mut(&tank).unwrap().shot_cooldown = 100.0;
        w.squads
            .get_mut(&inf)
            .unwrap()
            .model_hps
            .iter_mut()
            .for_each(|h| *h = 1e6);
        w.step();
        for s in &w.last_shots {
            *seen.entry(s.weapon_stem.to_string()).or_default() += 1;
        }
    }
    assert!(
        seen.get("mg42_turret_mounted_pziv_mp")
            .copied()
            .unwrap_or(0)
            > 0,
        "{seen:?}"
    );
    assert_eq!(
        w.squads[&tank].visual_states().pintle_weapon,
        Some(PintleVisualKind::Mg42)
    );
}

#[test]
fn secondaries_hold_their_arcs() {
    let Some(l) = live() else { return };
    let mut w = world(l.db.clone(), Faction::Wehrmacht, Faction::Soviet);
    let tank = spawn(&mut w, &l, 0, "panzer_iv_squad_mp");
    let inf = spawn(&mut w, &l, 1, "conscript_squad_mp");
    // Enemy 90° off the hull's left, turret locked straight ahead.
    put(&mut w, tank, 0.0, 0.0, 0.0);
    put(&mut w, inf, -18.0, 0.0, 0.0);
    w.squads.get_mut(&inf).unwrap().hold_fire = true;
    let mut stems = BTreeSet::new();
    for _ in 0..(5 * SIM_TICK_HZ) {
        let t = w.squads.get_mut(&tank).unwrap();
        t.shot_cooldown = 100.0;
        t.turret_yaw = 0.0;
        t.facing_yaw = 0.0;
        t.desired_facing = None;
        w.step();
        stems.extend(w.last_shots.iter().map(|s| s.weapon_stem.to_string()));
    }
    assert!(!stems.contains("generic_mg34_coaxial_mp"), "{stems:?}");
    assert!(!stems.contains("generic_mg34_hull_mp"), "{stems:?}");
}

#[test]
fn shots_name_their_retail_weapon() {
    let Some(l) = live() else { return };
    let mut w = world(l.db.clone(), Faction::Wehrmacht, Faction::Soviet);
    let gren = spawn(&mut w, &l, 0, "grenadier_squad_mp");
    let cons = spawn(&mut w, &l, 1, "conscript_squad_mp");
    put(&mut w, gren, 0.0, 0.0, 0.0);
    put(&mut w, cons, 0.0, 20.0, std::f32::consts::PI);
    let mut stems = BTreeSet::new();
    for _ in 0..(6 * SIM_TICK_HZ) {
        w.step();
        stems.extend(w.last_shots.iter().map(|s| s.weapon_stem.to_string()));
    }
    let g = l.blueprint("grenadier_squad_mp").weapon.weapon_stem;
    let c = l.blueprint("conscript_squad_mp").weapon.weapon_stem;
    assert!(stems.contains(&g) && stems.contains(&c), "{stems:?}");
    // Every retail weapon stem fits a shot event inline.
    for stem in l.weapons.keys() {
        assert!(
            stem.len() <= crate::combat::weapon_stem::WEAPON_STEM_MAX,
            "{stem}: {} bytes",
            stem.len()
        );
        assert_eq!(WeaponStem::new(stem).as_str(), stem);
    }
    let shot = ShotEvent {
        from: (0.0, 0.0),
        to: (1.0, 1.0),
        team: 0,
        is_cannon: false,
        hit: true,
        penetrated: false,
        is_sniper: false,
        sniper_kill: false,
        weapon_stem: WeaponStem::new("panzerschreck_54_atw_mp"),
        ..Default::default()
    };
    let json = serde_json::to_string(&shot).unwrap();
    assert!(
        json.contains("\"weapon_stem\":\"panzerschreck_54_atw_mp\""),
        "{json}"
    );
    let back: ShotEvent = serde_json::from_str(&json).unwrap();
    assert_eq!(&*back.weapon_stem, "panzerschreck_54_atw_mp");
}

#[test]
fn retail_scatter_and_projectile_speed_are_read() {
    let Some(l) = live() else { return };
    let pz = l.blueprint("panzer_iv_squad_mp").weapon;
    assert!(pz.has_retail_scatter(), "{pz:?}");
    assert!(pz.projectile_speed > 0.0 || pz.tracer_speed > 0.0);
    assert!(pz.flight_secs(40.0) > 0.0);
    let (lat, depth) = pz.scatter_extent(40.0);
    assert!(lat > 0.0 && depth > 0.0);
    for (u, v) in [(0.0, 0.0), (1.0, 1.0), (0.3, 0.8)] {
        let (x, z) = pz.scatter_point(0.0, 0.0, 0.0, 40.0, u, v).unwrap();
        assert!(
            x.abs() <= lat + 1e-3 && (z - 40.0).abs() <= depth + 1e-3,
            "({x}, {z})"
        );
    }
    let mortar = l.blueprint("mortar_team_81mm_mp").weapon;
    assert!(mortar.has_retail_scatter(), "{mortar:?}");
}

// ---- 3. Live slot weapons -------------------------------------------------------------------

#[test]
fn slot_weapons_are_read_live_for_every_army() {
    let Some(l) = live() else { return };
    let table =
        l.db.live_slot_weapons
            .as_ref()
            .expect("live slot weapon table");
    assert!(table.len() >= 40, "{} slot weapons", table.len());
    for stem in [
        "guard_troop_ptrs_41_mp",
        "grenadier_mg42lmg_mp",
        "m9_bazooka_mp",
        "volksgrenadier_mp44_smg_mp",
        "piat_launcher_mp",
    ] {
        let w = l.db.slot_weapon(stem).unwrap_or_else(|| panic!("{stem}"));
        assert_eq!(w.weapon_stem, stem);
        assert_eq!(
            serde_json::to_value(&w).unwrap(),
            serde_json::to_value(stats::retail_slot_weapon(stem).unwrap()).unwrap()
        );
    }
    // Every kit upgrade that hands out a weapon resolves to live stats.
    let mut missing = Vec::new();
    for kit in l.db.squad_kits.values() {
        for u in &kit.upgrades {
            if !u.weapon_stem.is_empty()
                && l.weapons.contains_key(&u.weapon_stem)
                && l.db.slot_weapon(&u.weapon_stem).is_none()
            {
                missing.push(u.weapon_stem.clone());
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "kit weapons without live slot stats: {missing:?}"
    );
    // Inside a step the live table answers `retail_slot_weapon`; outside it, only the
    // embedded offline table does.
    let offline_gaps = table
        .keys()
        .filter(|k| stats::retail_slot_weapon(k).is_none())
        .count();
    assert!(offline_gaps > 0);
    let _scope = crate::combat::live_slot_weapons::LiveSlotWeaponScope::enter(l.db.live_slot_weapons.clone());
    for stem in table.keys() {
        assert!(stats::retail_slot_weapon(stem).is_some(), "{stem}");
    }
}

#[test]
fn legacy_upgrades_name_retail_upgrade_files() {
    let Some(l) = live() else { return };
    let upgrades: BTreeSet<String> = l
        .vfs
        .iter()
        .filter(|e| e.vfs_path.starts_with("attrib/upgrade/"))
        .filter_map(|e| {
            e.vfs_path
                .rsplit('/')
                .next()?
                .strip_suffix(".rgd")
                .map(str::to_string)
        })
        .collect();
    for u in [
        SquadUpgrade::Mg42Lmg,
        SquadUpgrade::Dp28,
        SquadUpgrade::Bren,
        SquadUpgrade::Bar,
        SquadUpgrade::Stg44,
        SquadUpgrade::Bazooka,
        SquadUpgrade::Piat,
        SquadUpgrade::Ptrs,
        SquadUpgrade::Panzerschreck,
    ] {
        if let Some(stem) = crate::squads::squad_visual_states::legacy_upgrade_stem(u) {
            assert!(upgrades.contains(stem), "{u:?}: {stem}");
        }
    }
}

// ---- 4. Visual states (Milestone 37 contract) -----------------------------------------------

#[test]
fn skirts_pintles_blades_and_held_weapons_follow_vet_and_upgrades() {
    let Some(l) = live() else { return };
    let mut w = world(l.db.clone(), Faction::Wehrmacht, Faction::Soviet);
    let vs = |w: &SimWorld, id: SquadId| w.squads[&id].visual_states();

    // Vet 2 puts the Schürzen on the Panzer IV, StuG, Panther, Ostwind and Elefant.
    for stem in [
        "panzer_iv_squad_mp",
        "stug_iii_squad_mp",
        "panther_squad_mp",
        "ostwind_squad_mp",
        "elefant_tank_destroyer_squad_mp",
    ] {
        assert_eq!(
            l.blueprint(stem).retail_visuals.skirts_vet_rank(),
            Some(2),
            "{stem}"
        );
        let id = spawn(&mut w, &l, 0, stem);
        assert!(!vs(&w, id).has_skirts, "{stem}: skirts at vet 0");
        w.squads.get_mut(&id).unwrap().vet_level = 1;
        assert!(!vs(&w, id).has_skirts, "{stem}: skirts at vet 1");
        w.squads.get_mut(&id).unwrap().vet_level = 2;
        assert!(vs(&w, id).has_skirts, "{stem}: no skirts at vet 2");
    }
    // The M20 takes its skirts by upgrade.
    let m20 = l.blueprint("m20_utility_car_squad_mp");
    assert_eq!(
        m20.retail_visuals.skirts_upgrades(),
        vec!["m20_side_skirts_mp"]
    );
    let mut sq = w.squads.values().next().unwrap().clone();
    sq.retail_visuals = m20.retail_visuals.clone();
    sq.secondary_weapons = m20.secondary_weapons.clone();
    sq.vet_level = 0;
    sq.installed_upgrades.clear();
    assert!(!sq.visual_states().has_skirts);
    sq.installed_upgrades.push("m20_side_skirts_mp".into());
    assert!(sq.visual_states().has_skirts);

    // Factory pintles on light vehicles; upgrade pintles on tanks.
    let mut w2 = world(l.db.clone(), Faction::Okw, Faction::UsForces);
    let kubel = spawn(&mut w2, &l, 0, "kubelwagen_squad_mp");
    assert_eq!(vs(&w2, kubel).pintle_weapon, Some(PintleVisualKind::Mg34));
    let sherman = spawn(&mut w2, &l, 1, "m4a3_sherman_squad_mp");
    assert_eq!(vs(&w2, sherman).pintle_weapon, None);
    w2.squads
        .get_mut(&sherman)
        .unwrap()
        .installed_upgrades
        .push("sherman_top_gunner_mp".into());
    assert_eq!(
        vs(&w2, sherman).pintle_weapon,
        Some(PintleVisualKind::Cal50)
    );
    let dozer = spawn(&mut w2, &l, 1, "m4a3_76mm_sherman_bulldozer_squad_mp");
    assert!(vs(&w2, dozer).has_dozer_blade);
    assert!(!vs(&w2, sherman).has_dozer_blade);
    let is2 = l.blueprint("is-2_mp");
    assert_eq!(
        is2.retail_visuals.upgrade_pintles,
        vec![("is2_top_gunner_mp".to_string(), PintleVisualKind::Dshk)]
    );

    // Guards spawn with their PTRS pair fitted and in two soldiers' hands.
    let mut w3 = world(l.db.clone(), Faction::Soviet, Faction::Wehrmacht);
    let guards = spawn(&mut w3, &l, 0, "guards_troops_mp");
    let g = vs(&w3, guards);
    assert_eq!(
        g.held_slot_weapons
            .iter()
            .filter(|s| *s == "guard_troop_ptrs_41_mp")
            .count(),
        2,
        "{g:?}"
    );
    assert!(w3.squads[&guards].holds_upgrade("ptrs_41_at_rifle_package_guard_troop_mp"));
    // A DP-28 bought through the kit lands in soldiers' hands beside the PTRS pair, and
    // the purchase raises one UpgradeComplete.
    let before = w3.squads[&guards].slot_weapons.len();
    w3.apply_commands(
        0,
        &[SimCommand::PurchaseSquadKitUpgrade {
            squad_id: guards,
            upgrade_stem: "guard_dp-28_lmg_package_mp".into(),
        }],
    );
    let mut completed = false;
    for _ in 0..(90 * SIM_TICK_HZ) {
        w3.step();
        completed |= w3.last_voice_events.iter().any(|e| matches!(
            e,
            VoiceTriggerEvent::UpgradeComplete { upgrade_name, .. } if upgrade_name == "guard_dp-28_lmg_package_mp"
        ));
        if w3.squads[&guards].slot_weapons.len() > before {
            break;
        }
    }
    let gv = vs(&w3, guards);
    assert!(
        gv.held_slot_weapons
            .iter()
            .any(|s| s == "guard_troop_dp-28_light_machine_gun_mp"),
        "{gv:?}"
    );
    assert_eq!(
        gv.held_slot_weapons
            .iter()
            .filter(|s| *s == "guard_troop_ptrs_41_mp")
            .count(),
        2,
        "{gv:?}"
    );
    assert!(w3.squads[&guards].holds_upgrade("guard_dp-28_lmg_package_mp"));
    assert!(completed, "no UpgradeComplete for the DP-28");
}

// ---- 5. Voice triggers (Milestone 38 contract) ----------------------------------------------

fn offline_world() -> SimWorld {
    world(ArmyStatsDb::defaults(), Faction::Soviet, Faction::Wehrmacht)
}

#[test]
fn voice_events_clear_every_tick_and_report_refused_orders() {
    let mut w = offline_world();
    let pid: PlayerId = 0;
    w.players[0].resources.manpower = 0.0;
    w.players[0].resources.munitions = 0.0;
    w.players[0].resources.fuel = 0.0;
    w.apply_commands(
        pid,
        &[SimCommand::Produce {
            role: SquadRole::LineInfantry,
        }],
    );
    w.step();
    assert!(
        w.last_voice_events.iter().any(|e| matches!(
            e,
            VoiceTriggerEvent::ResourceDenied {
                owner: 0,
                kind: ResourceDeniedKind::Manpower
            }
        )),
        "{:?}",
        w.last_voice_events
    );
    w.step();
    assert!(
        !w.last_voice_events
            .iter()
            .any(|e| matches!(e, VoiceTriggerEvent::ResourceDenied { .. })),
        "cleared on the next tick: {:?}",
        w.last_voice_events
    );
    // Population, not money, when that is what is short.
    w.players[0].resources.manpower = 5000.0;
    w.players[0].resources.fuel = 5000.0;
    w.players[0].resources.munitions = 5000.0;
    w.players[0].popcap_max = 0;
    w.apply_commands(
        pid,
        &[SimCommand::Produce {
            role: SquadRole::LineInfantry,
        }],
    );
    w.step();
    assert!(
        w.last_voice_events.iter().any(|e| matches!(
            e,
            VoiceTriggerEvent::ResourceDenied {
                owner: 0,
                kind: ResourceDeniedKind::Popcap
            }
        )),
        "{:?}",
        w.last_voice_events
    );
}

#[test]
fn combat_raises_spotting_losses_kills_and_wipes() {
    let mut w = offline_world();
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, a, 0.0, 0.0, 0.0);
    put(&mut w, b, 0.0, 90.0, std::f32::consts::PI);
    steps(&mut w, 2);
    // Walk into sight of each other.
    put(&mut w, b, 0.0, 22.0, std::f32::consts::PI);
    let mut all: Vec<(u64, VoiceTriggerEvent)> = Vec::new();
    for _ in 0..(90 * SIM_TICK_HZ) {
        w.step();
        all.extend(w.last_voice_events.iter().cloned().map(|e| (w.tick, e)));
        if !w.squads.contains_key(&a) || !w.squads.contains_key(&b) {
            steps(&mut w, 1);
            all.extend(w.last_voice_events.iter().cloned().map(|e| (w.tick, e)));
            break;
        }
    }
    let has = |f: &dyn Fn(&VoiceTriggerEvent) -> bool| all.iter().any(|(_, e)| f(e));
    assert!(
        has(&|e| matches!(e, VoiceTriggerEvent::EnemySpotted { .. })),
        "{all:?}"
    );
    assert!(
        has(&|e| matches!(e, VoiceTriggerEvent::ModelLost { .. })),
        "{all:?}"
    );
    assert!(
        has(&|e| matches!(e, VoiceTriggerEvent::EnemyKilled { .. })),
        "{all:?}"
    );
    assert!(
        has(&|e| matches!(e, VoiceTriggerEvent::SquadWiped { .. })),
        "{all:?}"
    );
    // A spotter calls out once per 10 s at most.
    let mut last: BTreeMap<SquadId, u64> = BTreeMap::new();
    for (tick, e) in &all {
        if let VoiceTriggerEvent::EnemySpotted { spotter_id, .. } = e
            && let Some(prev) = last.insert(*spotter_id, *tick)
        {
            assert!(
                tick - prev >= crate::match_play::voice_triggers::SPOTTED_SPOTTER_COOLDOWN_TICKS,
                "{spotter_id} at {prev} and {tick}"
            );
        }
    }
}

#[test]
fn voice_events_are_deterministic() {
    let run = || {
        let mut w = offline_world();
        for (pid, x, z) in [(0, 0.0, 0.0), (0, 6.0, 0.0), (1, 0.0, 24.0), (1, 6.0, 24.0)] {
            let id = w.spawn_squad(pid, SquadRole::LineInfantry).unwrap();
            put(
                &mut w,
                id,
                x,
                z,
                if pid == 0 { 0.0 } else { std::f32::consts::PI },
            );
        }
        let mut out = Vec::new();
        for _ in 0..(40 * SIM_TICK_HZ) {
            w.step();
            out.extend(w.last_voice_events.iter().cloned().map(|e| (w.tick, e)));
        }
        out
    };
    let (a, b) = (run(), run());
    assert!(!a.is_empty());
    assert_eq!(a, b);
}

#[test]
fn state_changes_between_snapshots_become_voice_events() {
    let mut w = offline_world();
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, id, 0.0, 0.0, 0.0);
    put(&mut w, tank, 60.0, 60.0, 0.0);
    w.step();

    // Veterancy.
    w.m36_begin_tick();
    w.award_squad_vet_xp(id, 100_000.0);
    w.m36_end_tick();
    assert!(w.squads[&id].vet_level >= 1);
    assert!(
        w.last_voice_events.iter().any(|e| matches!(e, VoiceTriggerEvent::VetGained { squad_id, level, .. } if *squad_id == id && *level >= 1)),
        "{:?}",
        w.last_voice_events
    );

    // A finished upgrade.
    w.m36_begin_tick();
    w.squads
        .get_mut(&id)
        .unwrap()
        .installed_upgrades
        .push("conscript_ptrs_package".into());
    w.m36_end_tick();
    assert!(w.last_voice_events.iter().any(|e| matches!(
        e,
        VoiceTriggerEvent::UpgradeComplete { upgrade_name, .. } if upgrade_name == "conscript_ptrs_package"
    )));

    // A vehicle critical, then repairs starting and finishing.
    w.m36_begin_tick();
    w.squads.get_mut(&tank).unwrap().engine_damaged = true;
    w.m36_end_tick();
    assert!(
        w.last_voice_events.iter().any(|e| matches!(
            e,
            VoiceTriggerEvent::VehicleCritical {
                critical: VehicleCritical::EngineDamaged,
                ..
            }
        )),
        "{:?}",
        w.last_voice_events
    );
}
