//! Milestone 58: whole-roster retail-invariant gates against the live `AttribArchive.sga`
//! (patch 4.0.24336.0). Every `live_*` test returns early when the install is not mounted.
use crate::*;
use crate::combat::veterancy_and_ballistics_tests::{live, Live};
use poz2_rgd::{RgdTable, RgdValue};

// ---- helpers ------------------------------------------------------------------------------

fn playable_stems(l: &Live) -> Vec<String> {
    let mut v: Vec<String> = l.db.squad_kits.keys().cloned().collect();
    v.sort();
    v
}

fn f(t: &RgdTable, p: &[&str]) -> Option<f32> {
    t.get_path(p).and_then(RgdValue::as_f32)
}

/// Every loadout entity of a squad: `(count, entity root, entity stem)`.
fn loadout(l: &Live, stem: &str) -> Vec<(u32, RgdTable, String)> {
    let Some(path) = l.sbps.get(stem) else {
        return Vec::new();
    };
    let sbps = l.rgd(path);
    let Some(list) = sbps
        .root
        .get_path(&["squad_loadout_ext", "unit_list"])
        .and_then(RgdValue::as_table)
    else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for e in &list.entries {
        let Some(t) = e.value.as_table() else {
            continue;
        };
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
    all
}

#[test]
#[ignore]
fn report_m58_costs() {
    let Some(l) = live() else { return };
    for stem in playable_stems(&l) {
        let Some(bp) = l.try_blueprint(&stem) else {
            eprintln!("NOT FIELDED {stem}");
            continue;
        };
        let all = loadout(&l, &stem);
        let sum = |k: &[&str]| {
            all.iter()
                .map(|(n, t, _)| *n as f32 * f(t, k).unwrap_or(0.0))
                .sum::<f32>()
        };
        let mp = sum(&["cost_ext", "time_cost", "cost", "manpower"]);
        let mu = sum(&["cost_ext", "time_cost", "cost", "munition"]);
        let fu = sum(&["cost_ext", "time_cost", "cost", "fuel"]);
        let secs = sum(&["cost_ext", "time_cost", "time_seconds"]);
        let sq = l.rgd(&l.sbps[&stem]);
        let pop = sum(&["population_ext", "personnel_pop"])
            + f(&sq.root, &["squad_population_ext", "personnel_pop"]).unwrap_or(0.0);
        let d = |a: f32, b: f32| (a - b).abs() > 0.5;
        if d(bp.cost_mp, mp)
            || d(bp.cost_mun, mu)
            || d(bp.cost_fuel, fu)
            || d(bp.build_time_secs, secs)
            || d(bp.popcap as f32, pop)
        {
            eprintln!(
                "COST {stem}: fielded {}/{}/{} {}s pop {} | retail {mp}/{mu}/{fu} {secs}s pop {pop}",
                bp.cost_mp, bp.cost_mun, bp.cost_fuel, bp.build_time_secs, bp.popcap
            );
        }
    }
    for u in crate::protocol::RETAIL_ROSTER {
        let all = loadout(&l, u.sbps);
        let sum = |k: &[&str]| {
            all.iter()
                .map(|(n, t, _)| *n as f32 * f(t, k).unwrap_or(0.0))
                .sum::<f32>()
        };
        let mp = sum(&["cost_ext", "time_cost", "cost", "manpower"]);
        let mu = sum(&["cost_ext", "time_cost", "cost", "munition"]);
        let fu = sum(&["cost_ext", "time_cost", "cost", "fuel"]);
        let secs = sum(&["cost_ext", "time_cost", "time_seconds"]);
        let sq = l.rgd(&l.sbps[u.sbps]);
        let pop = sum(&["population_ext", "personnel_pop"])
            + f(&sq.root, &["squad_population_ext", "personnel_pop"]).unwrap_or(0.0);
        let d = |a: f32, b: f32| (a - b).abs() > 0.5;
        if d(u.manpower, mp)
            || d(u.munitions, mu)
            || d(u.fuel, fu)
            || d(u.build_secs, secs)
            || d(u.popcap as f32, pop)
        {
            eprintln!(
                "ROSTER {}: table {}/{}/{} {}s pop {} | retail {mp}/{mu}/{fu} {secs}s pop {pop}",
                u.sbps, u.manpower, u.munitions, u.fuel, u.build_secs, u.popcap
            );
        }
    }
    for t in BuildingTech::ALL {
        let rgd = l.rgd(t.retail_path());
        let c = |k: &str| f(&rgd.root, &["upgrade_bag", "time_cost", "cost", k]).unwrap_or(0.0);
        let secs = f(&rgd.root, &["upgrade_bag", "time_cost", "time_seconds"]).unwrap_or(0.0);
        let (mp, mu, fu) = t.cost();
        if (mp, mu, fu, t.research_secs()) != (c("manpower"), c("munition"), c("fuel"), secs) {
            eprintln!(
                "TECH {t:?}: sim {mp}/{mu}/{fu} {}s | retail {}/{}/{} {secs}s",
                t.research_secs(),
                c("manpower"),
                c("munition"),
                c("fuel")
            );
        }
    }
}

/// Dump every `attrib/**.rgd` as JSON under `$M58_DUMP_DIR` (audit aid, not a gate).
#[test]
#[ignore]
fn dump_m58_attrib_json() {
    let Some(l) = live() else { return };
    let Ok(dir) = std::env::var("M58_DUMP_DIR") else {
        return;
    };
    let dict = poz2_rgd::KeyDictionary::from_coh2_dir(&l.vfs.root_dir);
    let mut n = 0;
    for e in l.vfs.iter() {
        let p = e.vfs_path.as_str();
        if !p.starts_with("attrib/") || !p.ends_with(".rgd") {
            continue;
        }
        let Ok(bytes) = l.vfs.read(p) else { continue };
        let Ok(rgd) = poz2_rgd::RgdFile::parse(&bytes) else {
            continue;
        };
        let out = std::path::Path::new(&dir).join(p.replace(".rgd", ".json"));
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        std::fs::write(
            &out,
            serde_json::to_string_pretty(&rgd.to_json(&dict)).unwrap(),
        )
        .unwrap();
        n += 1;
    }
    eprintln!("dumped {n} rgd files to {dir}");
}

/// Dump the sim's fielded tables as JSON under `$M58_DUMP_DIR` (audit aid, not a gate).
#[test]
#[ignore]
fn dump_m58_fielded_json() {
    let Some(l) = live() else { return };
    let Ok(dir) = std::env::var("M58_DUMP_DIR") else {
        return;
    };
    let mut bps = std::collections::BTreeMap::new();
    for stem in playable_stems(&l) {
        if let Some(bp) = l.try_blueprint(&stem) {
            bps.insert(stem, bp);
        }
    }
    let dir = std::path::Path::new(&dir);
    std::fs::write(
        dir.join("fielded_blueprints.json"),
        serde_json::to_string_pretty(&bps).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("fielded_kits.json"),
        serde_json::to_string_pretty(&*l.db.squad_kits).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("fielded_doctrine.json"),
        serde_json::to_string_pretty(&l.db.doctrine_abilities).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("fielded_constructions.json"),
        serde_json::to_string_pretty(&*l.db.retail_constructions).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("fielded_arcs.json"),
        serde_json::to_string_pretty(&l.db.retail_projectile_arcs).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("fielded_barrages.json"),
        serde_json::to_string_pretty(&l.db.retail_barrages).unwrap(),
    )
    .unwrap();
    std::fs::write(
        dir.join("fielded_kit_barrages.json"),
        serde_json::to_string_pretty(&l.db.retail_kit_barrages).unwrap(),
    )
    .unwrap();
}

// ---- world helpers ------------------------------------------------------------------------

fn rich(mut w: SimWorld) -> SimWorld {
    for p in &mut w.players {
        p.resources.manpower = 9000.0;
        p.resources.munitions = 9000.0;
        p.resources.fuel = 9000.0;
        p.popcap_max = 900;
    }
    w
}

fn live_world(l: &Live, f0: Faction, f1: Faction) -> SimWorld {
    rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        l.db.clone(),
        &MatchSetup {
            seed: 5858,
            players: vec![(0, f0), (1, f1)],
        },
    ))
}

fn offline_world(f0: Faction, f1: Faction) -> SimWorld {
    rich(SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 5858,
            players: vec![(0, f0), (1, f1)],
        },
    ))
}

fn spawn_stem(w: &mut SimWorld, player: PlayerId, stem: &str) -> Option<SquadId> {
    let bp = w.stats.retail_unit_blueprint(stem)?.clone();
    let id = w.spawn_blueprint(player, bp)?;
    w.squads.get_mut(&id).unwrap().retail_squad = stem.to_string();
    Some(id)
}

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    gameplay_tests::place(w, id, x, z);
    let s = w.squads.get_mut(&id).unwrap();
    s.target_pos = None;
    s.waypoints.clear();
    s.order = OrderKind::None;
    s.cur_speed = 0.0;
    s.facing_yaw = 0.0;
    s.turret_yaw = 0.0;
    s.desired_facing = None;
}

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

fn army_of(l: &Live, stem: &str) -> Faction {
    l.db.squad_kits
        .get(stem)
        .and_then(|k| Faction::from_code(&k.faction))
        .unwrap_or(Faction::Soviet)
}

/// What a squad did to a held-fire enemy squad standing `dist` metres in front of it for
/// `secs` seconds, with a friendly spotter beside the target.
#[derive(Debug, Default, Clone, Copy)]
struct FireProbe {
    fired: bool,
    shells: u32,
    max_apex: f32,
    hurt: bool,
}

fn fire_probe(l: &Live, stem: &str, dist: f32, secs: f32) -> Option<FireProbe> {
    let army = army_of(l, stem);
    let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) {
        Faction::Soviet
    } else {
        Faction::Wehrmacht
    };
    let mut w = live_world(l, army, foe);
    let id = spawn_stem(&mut w, 0, stem)?;
    put(&mut w, id, 0.0, -110.0);
    let spotter = w.spawn_squad(0, SquadRole::Pioneer)?;
    put(&mut w, spotter, 9.0, -110.0 + dist);
    w.squads.get_mut(&spotter).unwrap().hold_fire = true;
    let target = w.spawn_squad(1, SquadRole::LineInfantry)?;
    put(&mut w, target, 0.0, -110.0 + dist);
    w.squads.get_mut(&target).unwrap().hold_fire = true;
    let hp0 = w.squads[&target].total_hp();
    let mut out = FireProbe::default();
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        for g in &w.grenades {
            if g.source_squad == Some(id) && seen.insert(g.id) {
                out.shells += 1;
                if let Some(arc) = w.shell_arc(g.id) {
                    out.max_apex = out.max_apex.max(arc.apex_m);
                }
            }
        }
        let Some(a) = w.squads.get(&id) else { break };
        out.fired |= a.last_combat_tick.is_some();
        match w.squads.get(&target) {
            Some(t) => out.hurt |= t.total_hp() < hp0 - 0.01,
            None => {
                out.hurt = true;
                break;
            }
        }
    }
    Some(out)
}

#[test]
#[ignore = "diagnostic: every playable squad's auto-fire against a target at two ranges"]
fn report_m58_fire_probe() {
    let Some(l) = live() else { return };
    for stem in playable_stems(&l) {
        let Some(bp) = l.try_blueprint(&stem) else {
            continue;
        };
        let far = (bp.weapon.range_far * 0.8).clamp(8.0, 200.0);
        let a = fire_probe(&l, &stem, far, 25.0);
        let b = fire_probe(&l, &stem, 12.0, 25.0);
        eprintln!(
            "PROBE {stem} role={:?} w={} mortar={} far={far:.0}: {a:?} | near12: {b:?}",
            bp.role, bp.weapon.weapon_stem, bp.weapon.is_mortar
        );
    }
}

// ---- BUG-145: population and build time ---------------------------------------------------

/// Retail `(population, build seconds)` of a squad, straight from the archive.
fn archive_pop_build(l: &Live, stem: &str) -> (u32, f32) {
    let all = loadout(l, stem);
    let sum = |k: &[&str]| {
        all.iter()
            .map(|(n, t, _)| *n as f32 * f(t, k).unwrap_or(0.0))
            .sum::<f32>()
    };
    let squad = l.rgd(&l.sbps[stem]);
    let pop = sum(&["population_ext", "personnel_pop"])
        + f(&squad.root, &["squad_population_ext", "personnel_pop"]).unwrap_or(0.0);
    (
        pop.round() as u32,
        sum(&["cost_ext", "time_cost", "time_seconds"]),
    )
}

fn assert_pop_build(
    bp: &UnitBlueprintStats,
    stem: &str,
    pop: u32,
    secs: f32,
    bad: &mut Vec<String>,
) {
    if bp.popcap != pop {
        bad.push(format!("{stem}: population {} (retail {pop})", bp.popcap));
    }
    if secs >= 2.0 && (bp.build_time_secs - secs.clamp(6.0, 90.0)).abs() > 0.05 {
        bad.push(format!(
            "{stem}: build {} s (retail {secs})",
            bp.build_time_secs
        ));
    }
}

#[test]
fn live_m58_every_playable_squad_has_its_retail_population_and_build_time() {
    let Some(l) = live() else { return };
    let stems = playable_stems(&l);
    assert_eq!(stems.len(), 170, "playable multiplayer squads");
    assert_eq!(squads::retail_roster_tables::RETAIL_SQUAD_POP_BUILD.len(), stems.len());
    assert!(
        squads::retail_roster_tables::RETAIL_SQUAD_POP_BUILD
            .windows(2)
            .all(|p| p[0].0 < p[1].0),
        "sorted for lookup"
    );
    let mut bad = Vec::new();
    for stem in &stems {
        let (pop, secs) = archive_pop_build(&l, stem);
        match squads::retail_roster_tables::retail_pop_build(stem) {
            Some((tp, ts)) if tp == pop && (ts - secs).abs() < 0.01 => {}
            row => bad.push(format!("{stem}: table {row:?}, archive ({pop}, {secs})")),
        }
        match l.try_blueprint(stem) {
            Some(bp) => assert_pop_build(&bp, stem, pop, secs, &mut bad),
            None => bad.push(format!("{stem}: not fielded")),
        }
    }
    assert!(
        bad.is_empty(),
        "{} drift from the archive:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn m58_offline_tables_carry_the_retail_population_and_build_time() {
    let db = ArmyStatsDb::defaults();
    let mut bad = Vec::new();
    let mut seen = 0;
    for (stem, pop, secs) in squads::retail_roster_tables::RETAIL_SQUAD_POP_BUILD {
        let Some(bp) = db.retail_unit_blueprint(stem) else {
            continue;
        };
        seen += 1;
        assert_pop_build(bp, stem, *pop, *secs, &mut bad);
    }
    assert!(
        seen >= 100,
        "only {seen} offline blueprints are bound to a retail squad"
    );
    assert!(
        bad.is_empty(),
        "{} offline rows drift:\n{}",
        bad.len(),
        bad.join("\n")
    );
    // The numbers JD would notice: an AEC took 38 s instead of 60, a Commando section 5
    // population instead of 9.
    let get = |stem: &str| {
        db.retail_unit_blueprint(stem)
            .unwrap_or_else(|| panic!("{stem}"))
    };
    assert_eq!(get("aec_armoured_car_squad_mp").build_time_secs, 60.0);
    assert_eq!(get("commando_squad_mp").popcap, 9);
    assert_eq!(get("panzer_grenadier_squad_mp").popcap, 8);
    assert_eq!(get("major_squad_mp").popcap, 3);
}

// ---- BUG-148: transport holds -------------------------------------------------------------

/// Retail `hold_ext` of a squad's vehicle: `(soldier slots, squad slots, HMG, mortar)`.
fn archive_hold(l: &Live, stem: &str) -> Option<(u8, u8, bool, bool)> {
    for (_, ent, ent_stem) in loadout(l, stem) {
        let squads = f(&ent, &["hold_ext", "num_squad_slots"]).unwrap_or(0.0);
        if squads < 1.0 || !l.ebps[&ent_stem].contains("/vehicles/") {
            continue;
        }
        let mut types = Vec::new();
        if let Some(t) = ent
            .get_path(&["hold_ext", "acceptable_types"])
            .and_then(RgdValue::as_table)
        {
            for e in &t.entries {
                if let Some(s) = e.value.as_str() {
                    types.push(s.to_string());
                }
            }
        }
        let has = |k: &str| types.iter().any(|t| t == k);
        assert!(
            has("hold_infantry"),
            "{stem}: a hold that takes no infantry"
        );
        return Some((
            f(&ent, &["hold_ext", "num_slots"]).unwrap_or(0.0) as u8,
            squads as u8,
            has("hold_heavy_machine_gun"),
            has("hold_mortar"),
        ));
    }
    None
}

#[test]
fn live_m58_every_transport_hold_matches_the_archive() {
    let Some(l) = live() else { return };
    assert!(
        squads::retail_roster_tables::RETAIL_HOLDS
            .windows(2)
            .all(|p| p[0].squad < p[1].squad),
        "sorted for lookup"
    );
    let mut bad = Vec::new();
    let mut transports = 0;
    for stem in playable_stems(&l) {
        let retail = archive_hold(&l, &stem);
        let table = squads::retail_roster_tables::retail_hold(&stem)
            .map(|h| (h.model_slots, h.squad_slots, h.machine_guns, h.mortars));
        if retail != table {
            bad.push(format!("{stem}: table {table:?}, archive {retail:?}"));
        }
        // The spawned squad follows its hold.
        let army = army_of(&l, &stem);
        let mut w = live_world(&l, army, Faction::Wehrmacht);
        let Some(id) = spawn_stem(&mut w, 0, &stem) else {
            continue;
        };
        let sq = &w.squads[&id];
        if sq.is_transport_capable() != retail.is_some() {
            bad.push(format!(
                "{stem}: carries troops {} (retail hold {retail:?})",
                sq.is_transport_capable()
            ));
        }
        let Some((slots, squads, hmg, mortar)) = retail else {
            continue;
        };
        transports += 1;
        if SimWorld::transport_capacity(sq) != usize::from(squads) {
            bad.push(format!(
                "{stem}: seats {} squads (retail {squads})",
                SimWorld::transport_capacity(sq)
            ));
        }
        put(&mut w, id, 0.0, -40.0);
        let gun = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
        let tube = w.spawn_squad(0, SquadRole::Mortar).unwrap();
        let men = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        // Team weapons crew four to six; give the small holds a crew that fits.
        for s in [gun, tube] {
            let q = w.squads.get_mut(&s).unwrap();
            q.models = q.models.min(u32::from(slots));
        }
        if w.m53_can_board(&w.squads[&gun], id) != hmg {
            bad.push(format!(
                "{stem}: takes a machine gun team {} (retail {hmg})",
                !hmg
            ));
        }
        if w.m53_can_board(&w.squads[&tube], id) != mortar {
            bad.push(format!(
                "{stem}: takes a mortar team {} (retail {mortar})",
                !mortar
            ));
        }
        // No more soldiers than seats.
        w.squads.get_mut(&men).unwrap().models = u32::from(slots);
        assert!(
            w.m53_can_board(&w.squads[&men], id),
            "{stem}: {slots} men fit {slots} seats"
        );
        w.squads.get_mut(&men).unwrap().models = u32::from(slots) + 1;
        assert!(
            !w.m53_can_board(&w.squads[&men], id),
            "{stem}: {} men do not fit {slots} seats",
            slots + 1
        );
    }
    assert_eq!(
        transports,
        squads::retail_roster_tables::RETAIL_HOLDS.len(),
        "every table row is a playable transport"
    );
    assert!(
        bad.is_empty(),
        "{} hold rules drift from the archive:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn m58_holds_seat_two_squads_in_the_251_and_none_in_the_222() {
    let mut w = offline_world(Faction::Wehrmacht, Faction::Soviet);
    let ht = spawn_stem(&mut w, 0, "sdkfz_251_halftrack_squad_mp").expect("251");
    put(&mut w, ht, 0.0, -40.0);
    assert!(w.squads[&ht].is_transport_capable());
    assert_eq!(SimWorld::transport_capacity(&w.squads[&ht]), 2);
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(0, SquadRole::Mortar).unwrap();
    let c = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    for (i, s) in [a, b, c].into_iter().enumerate() {
        put(&mut w, s, 3.0, -42.0 + 2.0 * i as f32);
    }
    let board = |w: &mut SimWorld, s: SquadId| {
        w.apply_commands(
            0,
            &[SimCommand::BoardTransport {
                squad_id: s,
                transport_id: ht,
            }],
        );
        steps(w, 12.0);
        w.squads[&s].boarded_in == Some(ht)
    };
    assert!(board(&mut w, a), "infantry boards");
    assert!(
        board(&mut w, b),
        "a 251 takes a mortar team (retail `hold_mortar`)"
    );
    assert!(!board(&mut w, c), "two squads fill it");
    assert_eq!(w.transport_passengers(ht).len(), 2);
    if let Some(car) = spawn_stem(&mut w, 0, "scoutcar_sdkfz222_mp") {
        assert!(
            !w.squads[&car].is_transport_capable(),
            "the SdKfz 222 has no hold"
        );
    }
}

// ---- BUG-147, BUG-149, BUG-150: fire rules ------------------------------------------------

#[test]
fn live_m58_every_primary_weapon_fire_rule_matches_the_archive() {
    let Some(l) = live() else { return };
    assert!(
        squads::retail_roster_tables::RETAIL_FIRE_RULES
            .windows(2)
            .all(|p| p[0].squad < p[1].squad),
        "sorted for lookup"
    );
    let mut bad = Vec::new();
    let mut rules = 0;
    for stem in playable_stems(&l) {
        let Some(bp) = l.try_blueprint(&stem) else {
            continue;
        };
        let ws = bp.weapon.weapon_stem.clone();
        let Some(wpath) = l.weapons.get(&ws) else {
            assert!(
                squads::retail_roster_tables::RETAIL_FIRE_RULES.iter().all(|r| r.squad != stem),
                "{stem}: a rule for no weapon"
            );
            continue;
        };
        let w = l.rgd(wpath);
        let min = f(&w.root, &["weapon_bag", "range", "min"]).unwrap_or(0.0);
        let auto = w
            .root
            .get_path(&["weapon_bag", "behaviour", "enable_auto_target_search"])
            .and_then(RgdValue::as_bool)
            .unwrap_or(true)
            && !crate::vehicles::vehicle_secondary_weapons::is_dummy_weapon_stem(&ws);
        let projectile = w
            .root
            .get_path(&["weapon_bag", "projectile", "projectile"])
            .and_then(RgdValue::as_str)
            .map(|p| {
                p.rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
        let mut lob = String::new();
        let mut arc = (0.0, 0.0, 0.0);
        if let Some(p) = l.ebps.get(&projectile).filter(|_| auto) {
            let p = l.rgd(p);
            let art = |k: &str| p.root.get_path(&["projectile_ext", "artillery", k]);
            let angle = art("firing_angle_type")
                .and_then(|v| v.as_i32().or_else(|| v.as_f32().map(|x| x as i32)));
            if art("is_artillery").and_then(RgdValue::as_bool) == Some(true) && angle == Some(2) {
                lob = projectile.clone();
                arc = (
                    f(&p.root, &["projectile_ext", "speed"]).unwrap_or(0.0),
                    f(&p.root, &["projectile_ext", "acceleration"]).unwrap_or(0.0),
                    f(
                        &p.root,
                        &["projectile_ext", "artillery", "speed_distance_multiplier"],
                    )
                    .unwrap_or(0.0),
                );
            }
        }
        let wants_rule = min > 0.0 || !auto || !lob.is_empty();
        let row = squads::retail_roster_tables::RETAIL_FIRE_RULES.iter().find(|r| r.squad == stem);
        match (wants_rule, row) {
            (false, None) => {}
            (true, Some(r)) => {
                rules += 1;
                let close = |a: f32, b: f32| (a - b).abs() < 0.001;
                if r.weapon != ws
                    || !close(r.min_range, min)
                    || r.auto_target != auto
                    || r.lob_projectile != lob
                    || !(close(r.lob_arc.0, arc.0)
                        && close(r.lob_arc.1, arc.1)
                        && close(r.lob_arc.2, arc.2))
                {
                    bad.push(format!(
                        "{stem}: table {r:?}, archive {ws} min {min} auto {auto} lob {lob} {arc:?}"
                    ));
                }
                // The fielded weapon resolves to its rule by weapon stem too.
                assert_eq!(
                    squads::retail_roster_tables::fire_rule(&stem, &bp.weapon).map(|x| x.weapon),
                    Some(r.weapon),
                    "{stem}"
                );
            }
            (want, row) => bad.push(format!("{stem}: rule wanted {want}, table {row:?}")),
        }
    }
    assert_eq!(
        rules,
        squads::retail_roster_tables::RETAIL_FIRE_RULES.len(),
        "every table row is a playable squad"
    );
    assert!(
        bad.is_empty(),
        "{} fire rules drift from the archive:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn live_m58_artillery_fires_by_its_retail_rule() {
    let Some(l) = live() else { return };
    let mut bad = Vec::new();
    for rule in squads::retail_roster_tables::RETAIL_FIRE_RULES {
        let Some(bp) = l.try_blueprint(rule.squad) else {
            continue;
        };
        let max = bp.weapon.range_far;
        if !rule.auto_target {
            // Beyond any pintle machine gun: the piece itself must stay silent.
            let far = (max * 0.6).clamp(60.0, 180.0);
            let p = fire_probe(&l, rule.squad, far, 30.0).expect(rule.squad);
            if p.fired || p.shells > 0 || p.hurt {
                bad.push(format!(
                    "{}: fired on its own at {far} m ({p:?})",
                    rule.squad
                ));
            }
            continue;
        }
        if rule.min_range >= 10.0 {
            let inside = fire_probe(&l, rule.squad, rule.min_range * 0.6, 30.0).expect(rule.squad);
            if inside.shells > 0 {
                bad.push(format!(
                    "{}: shelled a target inside its {} m minimum ({inside:?})",
                    rule.squad, rule.min_range
                ));
            }
            let mid = (rule.min_range + max) * 0.5;
            let out = fire_probe(&l, rule.squad, mid, 40.0).expect(rule.squad);
            if out.shells == 0 || !out.hurt {
                bad.push(format!("{}: no shell at {mid} m ({out:?})", rule.squad));
            }
        }
        if !rule.lob_projectile.is_empty() {
            let out = fire_probe(&l, rule.squad, max * 0.8, 40.0).expect(rule.squad);
            if out.shells == 0 || !out.hurt || out.max_apex <= 0.2 {
                bad.push(format!(
                    "{}: no lobbed shell at {} m ({out:?})",
                    rule.squad,
                    max * 0.8
                ));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} artillery pieces break their retail fire rule:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn m58_offline_howitzers_hold_fire_and_mortars_keep_their_minimum() {
    let db = ArmyStatsDb::defaults();
    let rule_of = |stem: &str| {
        let bp = db
            .retail_unit_blueprint(stem)
            .unwrap_or_else(|| panic!("{stem}"));
        (bp.role, squads::retail_roster_tables::fire_rule(stem, &bp.weapon), bp.weapon.clone())
    };
    for stem in [
        "howitzer_105mm_le_fh18_artillery_mp",
        "m1937_152mm_ml_20_artillery_mp",
        "katyusha_bm-13n_squad_mp",
    ] {
        let (role, rule, _) = rule_of(stem);
        assert!(
            squads::retail_roster_tables::primary_holds_auto_fire(role, rule),
            "{stem} fires only its barrage"
        );
    }
    let (role, rule, weapon) = rule_of("m21_mortar_halftrack_squad_mp");
    assert!(
        !squads::retail_roster_tables::primary_holds_auto_fire(role, rule),
        "the M21's mortar fires on its own"
    );
    assert_eq!(squads::retail_roster_tables::primary_min_range(rule, &weapon), 40.0);
    let (_, rule, weapon) = rule_of("mortar_team_81mm_mp");
    assert_eq!(squads::retail_roster_tables::primary_min_range(rule, &weapon), 25.0);
    let (_, rule, _) = rule_of("brummbar_squad_mp");
    let arc = rule
        .and_then(squads::retail_roster_tables::RetailFireRule::lob)
        .expect("the Brummbär lobs its shell");
    assert!(!arc.high_angle && arc.flight_secs(35.0) > 0.5 && arc.flight_secs(35.0) < 2.0);
    // A weapon no table names: mortars keep the old 14 m, everything else none.
    let mut unknown = weapon.clone();
    unknown.weapon_stem = "some_new_mortar".into();
    assert_eq!(
        squads::retail_roster_tables::primary_min_range(squads::retail_roster_tables::fire_rule("x", &unknown), &unknown),
        squads::retail_roster_tables::UNLISTED_MORTAR_MIN_RANGE_M
    );
    assert!(squads::retail_roster_tables::primary_holds_auto_fire(
        SquadRole::RocketArtillery,
        None
    ));
    assert!(!squads::retail_roster_tables::primary_holds_auto_fire(SquadRole::Mortar, None));
}

// ---- BUG-080 and the thrown-charge roster ---------------------------------------------------

/// `(ability stem, payload, sim radius, sim damage, retail radius, retail damage)` of every
/// thrown explosive charge in the squad kits whose blast differs from its retail weapon.
fn charge_drift(l: &Live) -> Vec<String> {
    let mut bad = Vec::new();
    for (stem, weapon, _) in crate::combat::suppression_and_grenade_tests::KIT_CHARGES {
        let Some(spec) = crate::squad_kits::offline_ability_static(stem) else {
            bad.push(format!("{stem}: no kit ability"));
            continue;
        };
        let payload = crate::abilities::squad_kit_actions::kit_grenade_payload(spec).0;
        if matches!(
            payload,
            GrenadePayload::Molotov | GrenadePayload::IncendiaryGrenade
        ) {
            continue;
        }
        let Some(path) = l.weapons.get(*weapon) else {
            bad.push(format!("{stem}: weapon {weapon} is not in the archive"));
            continue;
        };
        let rgd = l.rgd(path);
        let dmg = f(&rgd.root, &["weapon_bag", "damage", "max"]).unwrap_or(0.0);
        let radius = f(
            &rgd.root,
            &["weapon_bag", "area_effect", "area_info", "radius"],
        )
        .unwrap_or(0.0);
        let (sim_radius, sim_dmg) = payload.blast();
        if (sim_dmg - dmg).abs() > 0.5 || (sim_radius - radius).abs() > 0.05 {
            bad.push(format!("{stem} ({payload:?}): sim {sim_dmg} dmg / {sim_radius} m, retail {weapon} {dmg} dmg / {radius} m"));
        }
    }
    bad
}

#[test]
#[ignore = "diagnostic: every kit charge whose blast differs from its retail weapon"]
fn report_m58_charge_drift() {
    let Some(l) = live() else { return };
    for row in charge_drift(&l) {
        eprintln!("CHARGE {row}");
    }
}

#[test]
fn m58_heavy_gammon_is_a_satchel_class_charge_and_the_demo_charge_spares_no_friend() {
    let spec = crate::squad_kits::offline_ability_static("tommy_gammon_bomb_heavy_mp")
        .expect("heavy Gammon in the kits");
    let (payload, _, fuse) = crate::abilities::squad_kit_actions::kit_grenade_payload(spec);
    assert_eq!(
        payload,
        GrenadePayload::SatchelCharge,
        "BUG-080: 340 damage over 5 m, not the 100-damage bundle"
    );
    assert_eq!(payload.blast(), (5.0, 340.0));
    assert!(
        fuse >= crate::indirect::shell_flight::GAMMON_HEAVY_DELAY_SECS,
        "it still lies 3.3 s before it goes off"
    );
    // The medium Gammon and the Mills bomb stay ordinary grenades.
    for stem in ["tommy_gammon_bomb_medium_mp", "tommy_mills_bomb_mp"] {
        let spec = crate::squad_kits::offline_ability_static(stem).unwrap();
        assert_ne!(
            crate::abilities::squad_kit_actions::kit_grenade_payload(spec).0,
            GrenadePayload::SatchelCharge,
            "{stem}"
        );
    }
    // Its retail friendly-fire shares ride on the thrown bomb itself (the blast is named for
    // the squad, which the name rule cannot read).
    let named = combat::friendly_fire::banded_friendly_fire_override("Heavy Gammon Bomb")
        .expect("heavy Gammon friendly-fire bands");
    assert_eq!(named, combat::friendly_fire::HEAVY_GAMMON_FRIENDLY_FIRE);
    let mut w = offline_world(Faction::British, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, -110.0);
    w.squads.get_mut(&id).unwrap().pending_throw = Some(PendingThrow {
        target_x: 0.0,
        target_z: -100.0,
        windup_remaining: 0.0,
        payload,
        fuse_secs: fuse,
    });
    w.step();
    let thrown = w
        .grenades
        .iter()
        .find(|g| g.source_squad == Some(id))
        .expect("the bomb is in the air");
    assert_eq!(
        w.m55.grenade_ff.get(&thrown.id),
        Some(&combat::friendly_fire::HEAVY_GAMMON_FRIENDLY_FIRE)
    );
    // A Soviet satchel keeps the ordinary rule.
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, -110.0);
    w.squads.get_mut(&id).unwrap().pending_throw = Some(PendingThrow {
        target_x: 0.0,
        target_z: -100.0,
        windup_remaining: 0.0,
        payload,
        fuse_secs: fuse,
    });
    w.step();
    let thrown = w
        .grenades
        .iter()
        .find(|g| g.source_squad == Some(id))
        .expect("the satchel is in the air");
    assert!(!w.m55.grenade_ff.contains_key(&thrown.id));
    // JD's rule: a demolition charge hurts its own side in full, at every distance.
    for name in [
        "Demolition Charge",
        "demolition_charge_mp",
        "Timed Demolition Charge",
    ] {
        let ff = combat::friendly_fire::banded_friendly_fire_override(name)
            .unwrap_or_else(|| panic!("{name}: no friendly-fire rule"));
        assert_eq!((ff.near, ff.mid, ff.far), (1.0, 1.0, 1.0), "{name}");
    }
}

// ---- BUG-109: the Counter Battery base mission ----------------------------------------------

#[test]
fn m58_counter_battery_needs_a_commander_that_lists_it() {
    let w = offline_world(Faction::British, Faction::Wehrmacht);
    assert!(w.base_artillery_unlocked(0, crate::indirect::base_artillery::BaseArtilleryMode::HighExplosive));
    assert!(w.base_artillery_unlocked(0, crate::indirect::base_artillery::BaseArtilleryMode::Smoke));
    assert!(
        !w.base_artillery_unlocked(0, crate::indirect::base_artillery::BaseArtilleryMode::CounterBattery),
        "no commander picked"
    );
    // No retail British commander carries the passive, so no pick unlocks it either.
    for c in crate::protocol::RETAIL_COMMANDERS
        .iter()
        .filter(|c| c.faction == Faction::British)
    {
        assert!(
            c.abilities
                .iter()
                .all(|a| a.rgd_path != squads::retail_roster_tables::BRITISH_COUNTER_BATTERY_PASSIVE),
            "{} lists counter battery: the base mission must work for it",
            c.name
        );
    }
}

#[test]
fn live_m58_the_counter_battery_passive_exists_and_no_commander_lists_it() {
    let Some(l) = live() else { return };
    assert!(
        l.vfs.read(squads::retail_roster_tables::BRITISH_COUNTER_BATTERY_PASSIVE).is_ok(),
        "the passive is in the archive"
    );
    for c in crate::stats::decode_retail_commanders(&l.vfs) {
        assert!(
            c.abilities
                .iter()
                .all(|(file, _)| file != squads::retail_roster_tables::BRITISH_COUNTER_BATTERY_PASSIVE),
            "{} lists counter battery now: unlock the base mission for it",
            c.name
        );
    }
}

// ---- BUG-115 / BUG-151: upgrades that need supplied territory -----------------------------

fn has_key_deep(t: &RgdTable, key: &str) -> bool {
    t.get(key).is_some()
        || t.entries
            .iter()
            .any(|e| e.value.as_table().is_some_and(|c| has_key_deep(c, key)))
}

#[test]
fn live_m58_every_supply_gated_upgrade_matches_the_archive() {
    let Some(l) = live() else { return };
    let mut upgrades: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    for e in l.vfs.iter() {
        let p = e.vfs_path.as_str();
        if p.starts_with("attrib/upgrade/") && p.ends_with(".rgd") {
            let stem = p
                .rsplit('/')
                .next()
                .unwrap()
                .trim_end_matches(".rgd")
                .to_string();
            upgrades.entry(stem).or_insert_with(|| p.to_string());
        }
    }
    let needs = |stem: &str| -> Option<bool> {
        let rgd = l.rgd(upgrades.get(stem)?);
        let req = rgd
            .root
            .get_path(&["upgrade_bag", "requirements"])
            .and_then(RgdValue::as_table)?;
        Some(has_key_deep(req, "required_in_territory"))
    };
    let mut bad = Vec::new();
    // Every upgrade a squad kit offers, plus the vehicle upgrades the sim sells by name.
    let mut stems: std::collections::BTreeSet<String> =
        l.db.squad_kits
            .values()
            .flat_map(|k| k.upgrades.iter().map(|u| u.stem.clone()))
            .collect();
    stems.extend(squads::retail_roster_tables::RETAIL_SUPPLY_UPGRADES.iter().map(|s| s.to_string()));
    for stem in &stems {
        let retail = needs(stem).unwrap_or(false);
        if retail != squads::retail_roster_tables::upgrade_needs_supply(stem) {
            bad.push(format!(
                "{stem}: archive in-territory requirement {retail}, table {}",
                squads::retail_roster_tables::upgrade_needs_supply(stem)
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} supply rows drift:\n{}",
        bad.len(),
        bad.join("\n")
    );
    assert!(squads::retail_roster_tables::RETAIL_SUPPLY_UPGRADES.len() >= 50);
    assert!(
        squads::retail_roster_tables::RETAIL_SUPPLY_UPGRADES.windows(2).all(|w| w[0] < w[1]),
        "sorted for the binary search"
    );
}

#[test]
fn m58_a_map_without_territory_supplies_every_upgrade() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let sq = w.squads[&id].clone();
    for stem in squads::retail_roster_tables::RETAIL_SUPPLY_UPGRADES {
        assert!(squads::retail_roster_tables::upgrade_needs_supply(stem));
        assert!(
            !w.upgrade_out_of_supply(&sq, stem),
            "{stem}: no territory map, so supplied everywhere"
        );
    }
    assert!(!squads::retail_roster_tables::upgrade_needs_supply("not_an_upgrade"));
}

// ---- BUG-130: dismount weapon labels --------------------------------------------------------

#[test]
fn m58_dismount_weapons_are_named_for_their_stem() {
    use crate::stats::dismount_weapon_label as label;
    assert_eq!(
        label("m1911_colt_45_pistol_medic_mp", "Nagant Revolver"),
        "M1911 Pistol"
    );
    assert_eq!(
        label(
            "m3_grease_gun_vehicle_crew_mp",
            "M3 Grease Gun (Vehicle Crew)"
        ),
        "M3 Grease Gun"
    );
    assert_eq!(
        label("mosin_nagant_rifle_mp", "Mosin-Nagant Rifle"),
        "Mosin-Nagant Rifle"
    );
}

// ---- BUG-146: the British HQ roster -----------------------------------------------------------

#[test]
fn m58_the_british_hq_trains_the_vickers_and_the_universal_carrier() {
    use BuildingKind as B;
    let at = |role| SimWorld::required_building_for_role(Faction::British, role);
    assert_eq!(at(SquadRole::LineInfantry), B::Hq);
    assert_eq!(
        at(SquadRole::MachineGun),
        B::Hq,
        "retail `british_hq_truck_mp` spawns the Vickers"
    );
    assert_eq!(
        at(SquadRole::ScoutVehicle),
        B::Hq,
        "retail `british_hq_truck_mp` spawns the Universal Carrier"
    );
    for role in [
        SquadRole::AtGun,
        SquadRole::Mortar,
        SquadRole::LightTank,
        SquadRole::TankDestroyer,
    ] {
        assert_ne!(at(role), B::Hq, "{role:?} still needs a command post");
    }
}

// ---- BUG-152 / BUG-153: construction speed and base-building hit points ---------------------

#[test]
fn m58_each_builder_adds_his_retail_share() {
    let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
    let decrease = match_tuning::MatchTuning::default().build_decrease;
    assert_eq!(construction::construction_rates::retail_builder_rate(0, decrease), 0.0);
    assert!(near(construction::construction_rates::retail_builder_rate(1, decrease), 1.0));
    assert!(near(construction::construction_rates::retail_builder_rate(4, decrease), 3.85), "four pioneers");
    assert!(near(construction::construction_rates::retail_builder_rate(6, decrease), 5.625), "six conscripts");
    assert!(
        near(construction::construction_rates::retail_builder_rate(8, decrease), construction::construction_rates::retail_builder_rate(30, decrease)),
        "retail max_engineers 8"
    );
}

/// `(army, building kind, retail entity)` of every base building the sim places.
const BASE_BUILDINGS: &[(Faction, BuildingKind, &str)] = &[
    (Faction::Soviet, BuildingKind::Hq, "hq_mp"),
    (Faction::Soviet, BuildingKind::Barracks, "barracks_mp"),
    (
        Faction::Soviet,
        BuildingKind::SupportDepot,
        "weapon_support_center_mp",
    ),
    (Faction::Soviet, BuildingKind::MotorPool, "motorpool_mp"),
    (Faction::Soviet, BuildingKind::TankDepot, "tank_depot_mp"),
    (Faction::Wehrmacht, BuildingKind::Hq, "german_hq_mp"),
    (
        Faction::Wehrmacht,
        BuildingKind::Barracks,
        "bereich_festung_mp",
    ),
    (
        Faction::Wehrmacht,
        BuildingKind::SupportDepot,
        "dolch_aktionen_mp",
    ),
    (
        Faction::Wehrmacht,
        BuildingKind::MotorPool,
        "hintere_panzerwerk_mp",
    ),
    (
        Faction::Wehrmacht,
        BuildingKind::TankDepot,
        "schweres_kriegswerk_mp",
    ),
    (
        Faction::Wehrmacht,
        BuildingKind::BaseBunker,
        "axis_bunker_starting_position_mp",
    ),
    (Faction::Okw, BuildingKind::Hq, "west_german_hq_mp"),
    (
        Faction::Okw,
        BuildingKind::Barracks,
        "heavy_armor_support_mp",
    ),
    (
        Faction::Okw,
        BuildingKind::SupportDepot,
        "light_armor_support_mp",
    ),
    (Faction::Okw, BuildingKind::MotorPool, "infantry_support_mp"),
    (
        Faction::UsForces,
        BuildingKind::Barracks,
        "rifle_command_mp",
    ),
    (
        Faction::UsForces,
        BuildingKind::SupportDepot,
        "company_weapons_pool_mp",
    ),
    (
        Faction::UsForces,
        BuildingKind::MotorPool,
        "armor_command_mp",
    ),
    (Faction::British, BuildingKind::Hq, "british_hq_truck_mp"),
    (
        Faction::British,
        BuildingKind::Barracks,
        "british_building_1_mp",
    ),
    (
        Faction::British,
        BuildingKind::MotorPool,
        "british_building_2_mp",
    ),
    (
        Faction::British,
        BuildingKind::BaseBunker,
        "british_bunker_starting_position_mp",
    ),
];

#[test]
fn live_m58_base_buildings_have_their_retail_hit_points_and_build_time() {
    let Some(l) = live() else { return };
    let mut bad = Vec::new();
    for &(faction, kind, ebp) in BASE_BUILDINGS {
        let Some(path) = l.ebps.get(ebp) else {
            bad.push(format!("{ebp}: not in the archive"));
            continue;
        };
        let rgd = l.rgd(path);
        let hp = f(&rgd.root, &["health_ext", "hitpoints"]).unwrap_or(0.0);
        let sim_hp = building_max_hp_for_faction(faction, kind);
        if (hp - sim_hp).abs() > 0.5 {
            bad.push(format!(
                "{ebp} ({faction:?} {kind:?}): retail {hp} hit points, sim {sim_hp}"
            ));
        }
        if let Some(sim_secs) = construction::construction_rates::retail_building_secs(faction, kind) {
            let secs = f(&rgd.root, &["cost_ext", "time_cost", "time_seconds"]).unwrap_or(0.0);
            if (secs - sim_secs).abs() > 0.01
                || (building_build_secs_for_faction(faction, kind) - secs).abs() > 0.01
            {
                bad.push(format!(
                    "{ebp} ({faction:?} {kind:?}): retail {secs} s, sim {sim_secs} s"
                ));
            }
        }
    }
    let tuning = l.rgd("attrib/tuning/tuning.rgd");
    let decrease = f(&tuning.root, &["building_info", "build_decrease"]).unwrap_or(-1.0);
    if (decrease - l.db.tuning.build_decrease).abs() > 1e-5 {
        bad.push(format!(
            "tuning build_decrease {decrease}, sim {}",
            l.db.tuning.build_decrease
        ));
    }
    assert!(
        bad.is_empty(),
        "{} base-building rows drift:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn m58_every_army_starts_with_a_3000_point_headquarters() {
    for (a, b) in [
        (Faction::Soviet, Faction::Wehrmacht),
        (Faction::UsForces, Faction::Okw),
        (Faction::British, Faction::Okw),
    ] {
        let w = offline_world(a, b);
        for hq in w.buildings.iter().filter(|b| b.kind == BuildingKind::Hq) {
            assert_eq!(
                (hq.hp, hq.max_hp),
                (3000.0, 3000.0),
                "{:?}",
                w.players[hq.owner as usize].faction
            );
        }
        assert_eq!(
            w.buildings
                .iter()
                .filter(|b| b.kind == BuildingKind::Hq)
                .count(),
            2
        );
    }
    assert_eq!(
        building_max_hp_for_faction(Faction::Okw, BuildingKind::Barracks),
        1920.0
    );
    assert_eq!(
        building_max_hp_for_faction(Faction::Okw, BuildingKind::MotorPool),
        1600.0
    );
    assert_eq!(
        building_max_hp_for_faction(Faction::Soviet, BuildingKind::TankDepot),
        2000.0
    );
    assert_eq!(building_max_hp(BuildingKind::BaseBunker), 640.0);
}

/// Seconds a full squad of `builder` takes over `ebp` from its first stroke of work, and
/// what its retail builder rate predicts.
fn timed_construction(
    l: &Live,
    army: Faction,
    builder: &str,
    pick: &str,
) -> Option<(String, f32, f32)> {
    let foe = if matches!(army, Faction::Wehrmacht | Faction::Okw) {
        Faction::Soviet
    } else {
        Faction::Wehrmacht
    };
    let mut w = live_world(l, army, foe);
    let id = spawn_stem(&mut w, 0, builder)?;
    put(&mut w, id, -3.0, -110.0);
    w.squads.get_mut(&id).unwrap().hold_fire = true;
    let row = w
        .squad_retail_constructions(id)
        .into_iter()
        .find(|r| r.unlocked && r.simulated && r.spec.ebp.contains(pick))?;
    let ebp = row.spec.ebp.clone();
    let placed = w.field_defenses.len();
    w.apply_commands(
        0,
        &[SimCommand::BuildRetailConstruction {
            squad_id: id,
            ebp: ebp.clone(),
            x: 0.0,
            z: -110.0,
            yaw: 0.0,
        }],
    );
    if w.field_defenses.len() != placed + 1 {
        return None;
    }
    let did = w.field_defenses.last().unwrap().id;
    let models = w.squads[&id].models;
    let want = row.build_secs / (construction::construction_rates::retail_builder_rate(models, w.stats.tuning.build_decrease) * w.squad_construct_rate(id));
    let mut started = None;
    for tick in 0..(120 * SIM_TICK_HZ) {
        w.step();
        let d = w.field_defenses.iter().find(|d| d.id == did)?;
        if started.is_none() && d.build_progress > 0.0 {
            started = Some(tick);
        }
        if d.build_progress >= 0.999 {
            return Some((ebp, (tick - started?) as f32 / SIM_TICK_HZ as f32, want));
        }
    }
    Some((ebp, f32::INFINITY, want))
}

#[test]
fn live_m58_a_full_squad_builds_at_the_retail_builder_rate() {
    let Some(l) = live() else { return };
    let mut seen = 0;
    for (army, builder, pick) in [
        (Faction::Soviet, "combat_engineer_squad_mp", "mine"),
        (Faction::Soviet, "conscript_squad_mp", "sand_bag"),
        (Faction::Wehrmacht, "pioneer_squad_mp", "bunker"),
        (Faction::Wehrmacht, "grenadier_squad_mp", "sandbag"),
        (
            Faction::UsForces,
            "rear_echelon_squad_mp",
            "fighting_position",
        ),
        (Faction::British, "sapper_squad_mp", "mine"),
    ] {
        let Some((ebp, took, want)) = timed_construction(&l, army, builder, pick) else {
            eprintln!("{builder}: nothing with `{pick}` to build here");
            continue;
        };
        seen += 1;
        // The men reach their work markers one after another, so the first seconds run
        // short-handed; a squad never beats its full rate.
        assert!(
            took >= want * 0.95 && took <= want * 1.6 + 2.0,
            "{builder} on {ebp}: {took} s, retail rate predicts {want} s"
        );
    }
    assert!(seen >= 4, "only {seen} constructions could be timed");
}

// ---- BUG-154: grenade assaults ------------------------------------------------------------

/// `(ability, the weapon each man throws)`.
const VOLLEY_WEAPONS: &[(&str, &str)] = &[
    (
        "assault_grenadier_grenade",
        "assault_grenadier_squad_stielgranate_mp",
    ),
    (
        "assault_guards_grenade_mp",
        "guard_troop_assault_grenade_rgd_33_sleeved_mp",
    ),
    (
        "infiltration_tactics_grenade",
        "assault_grenadier_stielgranate_mp",
    ),
];

#[test]
fn live_m58_every_grenade_assault_is_thrown_by_every_man() {
    use crate::squad_kits::AbilityArchetype as A;
    let Some(l) = live() else { return };
    let mut abilities: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    for e in l.vfs.iter() {
        let p = e.vfs_path.as_str();
        if p.starts_with("attrib/abilities/") && p.ends_with(".rgd") {
            let stem = p
                .rsplit('/')
                .next()
                .unwrap()
                .trim_end_matches(".rgd")
                .to_string();
            abilities.entry(stem).or_insert_with(|| p.to_string());
        }
    }
    let mut bad = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for kit in l.db.squad_kits.values() {
        for a in &kit.abilities {
            let thrown = matches!(
                a.archetype,
                A::GrenadeFrag
                    | A::GrenadeBundle
                    | A::GrenadeIncendiary
                    | A::RifleGrenade
                    | A::Satchel
                    | A::AtGrenade
            );
            if !thrown || !seen.insert(a.stem.clone()) {
                continue;
            }
            let Some(path) = abilities.get(&a.stem) else {
                continue;
            };
            let rgd = l.rgd(path);
            let all = rgd
                .root
                .get_path(&["ability_bag", "squad_caster"])
                .and_then(RgdValue::as_str)
                == Some("all_entities");
            let sim = abilities::grenade_volleys::volley_grenade_damage(&a.stem).is_some()
                || abilities::grenade_volleys::RETAIL_AT_GRENADE_VOLLEYS.contains(&a.stem.as_str());
            if all != sim {
                bad.push(format!(
                    "{} ({:?}): archive every-man throw {all}, sim {sim}",
                    a.stem, a.archetype
                ));
            }
        }
    }
    for (stem, weapon) in VOLLEY_WEAPONS {
        let dmg =
            abilities::grenade_volleys::volley_grenade_damage(stem).unwrap_or_else(|| panic!("{stem}: not a volley"));
        let rgd = l.rgd(&l.weapons[*weapon]);
        let retail = f(&rgd.root, &["weapon_bag", "damage", "max"]).unwrap_or(0.0);
        let radius = f(
            &rgd.root,
            &["weapon_bag", "area_effect", "area_info", "radius"],
        )
        .unwrap_or(0.0);
        if (retail - dmg).abs() > 0.01 || (radius - GrenadePayload::Blast.blast().0).abs() > 0.01 {
            bad.push(format!(
                "{stem}: {weapon} is {retail} dmg / {radius} m, sim {dmg} dmg / {} m",
                GrenadePayload::Blast.blast().0
            ));
        }
    }
    assert_eq!(VOLLEY_WEAPONS.len(), abilities::grenade_volleys::RETAIL_GRENADE_VOLLEYS.len());
    assert!(
        bad.is_empty(),
        "{} volley rows drift:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn m58_a_grenade_assault_is_one_grenade_a_man() {
    let mut w = offline_world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 0.0, -110.0);
    let men = w.squads[&id].models;
    assert!(men >= 4);
    let throw = PendingThrow {
        target_x: 0.0,
        target_z: -98.0,
        windup_remaining: 0.0,
        payload: GrenadePayload::Blast,
        fuse_secs: 2.0,
    };
    w.squads.get_mut(&id).unwrap().pending_throw = Some(throw);
    w.m58.pending_volleys.insert(id, 40.0);
    w.step();
    let thrown: Vec<&ActiveGrenade> = w
        .grenades
        .iter()
        .filter(|g| g.source_squad == Some(id))
        .collect();
    assert_eq!(thrown.len() as u32, men, "one grenade a man");
    assert!(w.m58.pending_volleys.is_empty());
    for g in &thrown {
        assert_eq!(w.m58.grenade_damage.get(&g.id), Some(&40.0));
        let off = dist_sq(g.target_x, g.target_z, 0.0, -98.0).sqrt();
        assert!(off <= abilities::grenade_volleys::VOLLEY_SPREAD_M + 0.01, "{off}");
    }
    // They land together and every override is spent when they have gone off.
    steps(&mut w, 2.0 + abilities::grenade_volleys::VOLLEY_STAGGER_SECS * men as f32 + 0.5);
    assert!(w.grenades.iter().all(|g| g.source_squad != Some(id)));
    assert!(w.m58.grenade_damage.is_empty());
    // An ordinary throw stays one grenade, and a throw called off drops its volley.
    w.squads.get_mut(&id).unwrap().pending_throw = Some(throw);
    w.step();
    assert_eq!(
        w.grenades
            .iter()
            .filter(|g| g.source_squad == Some(id))
            .count(),
        1
    );
    w.squads.get_mut(&id).unwrap().pending_throw = Some(PendingThrow {
        windup_remaining: 5.0,
        ..throw
    });
    w.m58.pending_volleys.insert(id, 40.0);
    w.squads.get_mut(&id).unwrap().retreating = true;
    w.step();
    assert!(w.m58.pending_volleys.is_empty());
    assert_eq!(
        abilities::grenade_volleys::at_grenade_throws("conscript_anti_tank_grenade_assault_mp", 6),
        6
    );
    assert_eq!(
        abilities::grenade_volleys::at_grenade_throws("conscript_anti_tank_grenade_mp", 6),
        1
    );
}

#[test]
fn live_m58_assault_guards_throw_a_volley_of_forty_damage_grenades() {
    let Some(l) = live() else { return };
    let mut w = live_world(&l, Faction::Soviet, Faction::Wehrmacht);
    let Some(id) = spawn_stem(&mut w, 0, "guards_troops_assault_mp") else {
        return;
    };
    put(&mut w, id, 0.0, -110.0);
    w.squads.get_mut(&id).unwrap().hold_fire = true;
    let men = w.squads[&id].models;
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: "assault_guards_grenade_mp".to_string(),
            target_x: 0.0,
            target_z: -98.0,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..(6 * SIM_TICK_HZ) {
        w.step();
        for g in w.grenades.iter().filter(|g| g.source_squad == Some(id)) {
            if seen.insert(g.id) {
                assert_eq!(w.m58.grenade_damage.get(&g.id), Some(&40.0));
            }
        }
    }
    assert_eq!(seen.len() as u32, men, "every Assault Guard throws");
}

// ---- BUG-156: flame vehicles burn infantry on their own ------------------------------------

#[test]
fn live_m58_every_flame_vehicle_attacks_infantry_unasked() {
    let Some(l) = live() else { return };
    let mut seen = 0;
    for stem in playable_stems(&l) {
        let Some(bp) = l.try_blueprint(&stem) else {
            continue;
        };
        if !bp.role.is_vehicle() || !bp.weapon.weapon_stem.contains("flamethrower") {
            continue;
        }
        seen += 1;
        let probe = fire_probe(&l, &stem, 12.0, 12.0)
            .unwrap_or_else(|| panic!("{stem}: cannot be fielded"));
        assert!(
            probe.fired && probe.hurt,
            "{stem} ({}) leaves infantry at 12 m alone: {probe:?}",
            bp.weapon.weapon_stem
        );
    }
    assert!(
        seen >= 3,
        "KV-8, Crocodile and the flame Hetzer; saw {seen}"
    );
}

// ---- BUG-070: white phosphorus silences vehicles -------------------------------------------

#[test]
fn m58_white_phosphorus_switches_a_vehicles_weapons_off() {
    let mut w = offline_world(Faction::UsForces, Faction::Wehrmacht);
    let tank = w.spawn_squad(1, SquadRole::LightTank).unwrap();
    put(&mut w, tank, 0.0, -100.0);
    let bait = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, bait, 0.0, -80.0);
    w.squads.get_mut(&bait).unwrap().hold_fire = true;
    let group = crate::indirect::retail_barrages::RetailSalvoGroup {
        action: "off_map_artillery".into(),
        weapon: "rifle_company_white_phosphorous_mp".into(),
        num_salvo: 1.0,
        prep_delay_secs: 0.5,
        shell_interval_secs: Some(1.0),
        ..Default::default()
    };
    w.m50_queue_screen_group(
        crate::commanders::offmap_screens::OffmapScreen::WhitePhosphorus,
        &group,
        0,
        0,
        "Mortar Cover",
        0.0,
        -100.0,
        1.0,
        1.0,
    );
    steps(&mut w, 2.0);
    assert!(
        w.m50.wp_guns_off.contains_key(&tank),
        "the tank in the burn has its weapons off"
    );
    assert!(
        !w.m50.wp_slowed.contains_key(&tank),
        "white phosphorus slows soldiers, not vehicles"
    );
    let hp_tank = w.squads[&tank].total_hp();
    // In the cloud for the rest of the burn: not one shot, and no damage to the hull.
    w.squads.get_mut(&tank).unwrap().last_combat_tick = None;
    steps(&mut w, crate::commanders::offmap_screens::OFFMAP_WP_BURN_SECS - 4.0);
    assert!(
        w.squads[&tank].last_combat_tick.is_none(),
        "a tank in white phosphorus holds its fire"
    );
    assert_eq!(w.squads[&tank].total_hp(), hp_tank);
    // Its weapons come back a second after the burn is out.
    steps(&mut w, 6.0);
    assert!(w.m50.wp_guns_off.is_empty());
    assert!(w.m50.is_empty());
}

#[test]
#[ignore = "diagnostic: seconds the starting builders take over each base building"]
fn report_m58_base_building_seconds() {
    for faction in [Faction::Soviet, Faction::Wehrmacht] {
        for kind in [
            BuildingKind::Barracks,
            BuildingKind::SupportDepot,
            BuildingKind::MotorPool,
            BuildingKind::TankDepot,
        ] {
            let mut w = offline_world(faction, Faction::Okw);
            let hq = w
                .buildings
                .iter()
                .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
                .map(|b| (b.x, b.z))
                .unwrap();
            let builder = w
                .squads
                .values()
                .find(|s| s.owner == 0 && s.role == SquadRole::Pioneer)
                .map(|s| s.id)
                .unwrap();
            let (x, z) = (hq.0 + 18.0, hq.1 + 6.0);
            w.apply_commands(0, &[SimCommand::BuildStructure { kind, x, z }]);
            let Some(bid) = w
                .buildings
                .iter()
                .find(|b| b.owner == 0 && b.kind == kind)
                .map(|b| b.id)
            else {
                eprintln!("BUILD {faction:?} {kind:?}: not placed");
                continue;
            };
            let (mut first, mut done, mut max_touch) = (None, None, 0);
            for tick in 0..(400 * SIM_TICK_HZ) {
                w.step();
                max_touch = max_touch
                    .max(w.builders_on_slots(builder, construction::construction_markers::WorkSite::Building(bid)));
                let b = w.buildings.iter().find(|b| b.id == bid).unwrap();
                if first.is_none() && b.build_progress > 0.0 {
                    first = Some(tick);
                }
                if b.is_complete() {
                    done = Some(tick);
                    break;
                }
            }
            let secs = |t: Option<u32>| t.map(|t| t as f32 / SIM_TICK_HZ as f32);
            eprintln!(
                "BUILD {faction:?} {kind:?}: models {} max touching {max_touch} first work {:?} s, done {:?} s, retail {} s",
                w.squads[&builder].models,
                secs(first),
                secs(done),
                building_build_secs_for_faction(faction, kind)
            );
        }
    }
}
