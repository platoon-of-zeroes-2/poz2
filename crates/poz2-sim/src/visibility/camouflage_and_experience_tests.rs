//! Milestone 50: retail mechanics deep audit, BUG-061 off-map smoke and white-phosphorus
//! waves and compact mapless snapshots (see [`crate::commanders::offmap_screens`]). Live tests skip when no CoH2
//! install is found.
use crate::*;
use crate::gameplay_tests::{place, test_map};
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::base::reinforcement_points::{
    base_building_reinforce_radius, OFFICER_RETREAT_POINT_DELAY_SECS, OFFICER_RETREAT_POINT_STEM,
    RETAIL_TRANSPORT_REINFORCE_BY_SBPS,
};
use crate::commanders::offmap_screens::{
    wp_speed_mult, OFFMAP_WP_BURN_RADIUS_M, OFFMAP_WP_BURN_SECS, OFFMAP_WP_MIN_SPEED_FRAC,
    OffmapScreen, SMOKE_ROUND_RADIUS_M,
};
use crate::visibility::camouflage::{
    squad_camo_detection_radius, BASE_CAMO_DETECTION_M, 
};

fn ai_match(w: &mut SimWorld, ticks: u64) {
    let mut ais: Vec<TacticalAiController> = (0..w.players.len())
        .map(|i| TacticalAiController::new(format!("AI-{i}"), if i % 2 == 0 { 0.8 } else { 0.95 }))
        .collect();
    for _ in 0..ticks {
        if w.tick.is_multiple_of(4) {
            let mut all = Vec::new();
            for (pid, ai) in ais.iter_mut().enumerate() {
                let obs = w.observe(pid as u8);
                all.push((pid as u8, ai.decide(&obs)));
            }
            for (pid, cmds) in all {
                w.apply_commands(pid, &cmds);
            }
        }
        w.step();
    }
}

fn duel(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 5050,
            players: vec![(0, f0), (1, f1)],
        },
    );
    w.points.clear();
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

// ---- 5. Compact mapless snapshots ---------------------------------------------------------

#[test]
fn compact_snapshot_round_trips_on_the_test_map() {
    let map = test_map(false);
    let mut a = SimWorld::from_map_with_setup(
        map.clone(),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 77,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    ai_match(&mut a, 240);
    let full = a.snapshot_bytes().unwrap();
    let compact = a.snapshot_bytes_without_map().unwrap();
    assert!(
        compact.len() * 4 < full.len(),
        "compact {} vs full {}",
        compact.len(),
        full.len()
    );
    assert_eq!(
        a.snapshot_bytes_without_map().unwrap(),
        compact,
        "the same world gives the same bytes"
    );
    let mut b = SimWorld::from_snapshot_bytes_with_map(&compact, map).unwrap();
    assert_eq!(b.state_hash(), a.state_hash());
    assert!(
        b.snapshot_bytes().unwrap() == full,
        "the restored world is the original, map included"
    );
    for t in 0..120 {
        a.step();
        b.step();
        assert_eq!(
            a.state_hash(),
            b.state_hash(),
            "diverged {t} ticks after the restore"
        );
    }
    // The full snapshot is untouched by the compact codec.
    assert!(SimWorld::from_snapshot_bytes(&a.snapshot_bytes().unwrap()).is_ok());
}

#[test]
fn compact_snapshot_carries_the_changed_cover_grid() {
    let map = test_map(false);
    let mut a = duel(Faction::Soviet, Faction::Wehrmacht);
    let n = a.map.cover.cells.len();
    assert!(n > 0);
    a.map_mut().cover.cells[n / 2] = poz2_map::COVER_CELL_HEAVY;
    a.map_mut().cover.cells[n / 3] = 0;
    let compact = a.snapshot_bytes_without_map().unwrap();
    let b = SimWorld::from_snapshot_bytes_with_map(&compact, map).unwrap();
    assert_eq!(b.map.cover.cells, a.map.cover.cells);
    assert_eq!(b.state_hash(), a.state_hash());
}

#[test]
fn compact_snapshot_rejects_another_map_and_damaged_bytes() {
    let a = duel(Faction::Soviet, Faction::Wehrmacht);
    let compact = a.snapshot_bytes_without_map().unwrap();
    // A map that differs only in cover is the same scenario: the snapshot's cover wins.
    let b = SimWorld::from_snapshot_bytes_with_map(&compact, test_map(true)).unwrap();
    assert_eq!(b.map.cover.cells, a.map.cover.cells);
    let mut moved = test_map(false);
    moved.placed_entities.push(poz2_map::PlacedEntity {
        id: 4242,
        ebp_name: "map_entry_point".into(),
        basis_x: [1.0, 0.0, 0.0],
        basis_y: [0.0, 1.0, 0.0],
        basis_z: [0.0, 0.0, 1.0],
        pos: [1.0, 0.0, 1.0],
    });
    let err = SimWorld::from_snapshot_bytes_with_map(&compact, moved)
        .err()
        .unwrap();
    assert!(
        err.contains("not the snapshot's scenario"),
        "a changed scenario is refused: {err}"
    );
    let map = || test_map(false);
    assert!(
        SimWorld::from_snapshot_bytes_with_map(&compact[..compact.len() / 2], map()).is_err(),
        "truncated"
    );
    let mut flipped = compact.clone();
    let at = flipped.len() - 9;
    flipped[at] ^= 0x5a;
    assert!(
        SimWorld::from_snapshot_bytes_with_map(&flipped, map()).is_err(),
        "damaged"
    );
    assert!(SimWorld::from_snapshot_bytes_with_map(&[], map()).is_err());
    // A full snapshot is not a compact one, and the other way round.
    assert!(SimWorld::from_snapshot_bytes_with_map(&a.snapshot_bytes().unwrap(), map()).is_err());
    assert!(SimWorld::from_snapshot_bytes(&compact).is_err());
    let mut bad_len = compact.clone();
    bad_len[20..28].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(SimWorld::from_snapshot_bytes_with_map(&bad_len, map()).is_err());
}

#[test]
fn the_packer_round_trips_awkward_inputs() {
    let mut cases: Vec<Vec<u8>> = vec![
        Vec::new(),
        vec![7],
        vec![0; 200_000],
        (0..70_000u32)
            .flat_map(|i| (i % 251).to_le_bytes())
            .collect(),
        b"abcabcabcabcabcabcabcabcabcabcabcabcabc".to_vec(),
    ];
    let mut x = 0x1234_5678u32;
    cases.push(
        (0..50_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect(),
    );
    for c in &cases {
        let packed = crate::snapshot::compact_snapshot::lz::compress(c);
        assert_eq!(
            &crate::snapshot::compact_snapshot::lz::decompress(&packed, c.len()).unwrap(),
            c,
            "len {}",
            c.len()
        );
    }
    assert!(
        crate::snapshot::compact_snapshot::lz::compress(&cases[2]).len() < 200,
        "a long run packs to almost nothing"
    );
}

#[test]
fn live_langres_compact_snapshot_is_small_and_deterministic() {
    let Some(l) = live() else { return };
    let load = || poz2_map::ScenarioMap::load_from_vfs(&l.vfs, "(2-4)_langres/langres").unwrap();
    let s = MatchSetup {
        seed: 40,
        players: vec![
            (0, Faction::Soviet),
            (0, Faction::British),
            (1, Faction::Wehrmacht),
            (1, Faction::Okw),
        ],
    };
    let mut a =
        SimWorld::from_map_with_rules(load(), l.db.clone(), &s, &MatchRules::allied_logistics());
    ai_match(&mut a, 600);
    let full = a.snapshot_bytes().unwrap();
    let t0 = std::time::Instant::now();
    let compact = a.snapshot_bytes_without_map().unwrap();
    let enc = t0.elapsed();
    let t1 = std::time::Instant::now();
    let mut b = SimWorld::from_snapshot_bytes_with_map(&compact, load()).unwrap();
    let dec = t1.elapsed();
    eprintln!(
        "M50 live Langres: full {:.2} MB, compact {:.1} KB ({:.1}x), encode {enc:?}, decode {dec:?}",
        full.len() as f64 / 1_048_576.0,
        compact.len() as f64 / 1024.0,
        full.len() as f64 / compact.len() as f64
    );
    assert!(
        compact.len() < 400 * 1024,
        "compact Langres snapshot {} bytes",
        compact.len()
    );
    assert_eq!(b.state_hash(), a.state_hash());
    assert!(
        b.snapshot_bytes().unwrap() == full,
        "bit-identical to the full snapshot once restored"
    );
    for t in 0..200 {
        a.step();
        b.step();
        assert_eq!(
            a.state_hash(),
            b.state_hash(),
            "diverged {t} ticks after the restore"
        );
    }
    let (da, db) = (
        a.snapshot_field_digests().unwrap(),
        b.snapshot_field_digests().unwrap(),
    );
    let differ: Vec<&str> = da
        .iter()
        .zip(&db)
        .filter(|(x, y)| x != y)
        .map(|(x, _)| x.0)
        .collect();
    assert!(
        differ.is_empty(),
        "fields differ after 200 ticks: {differ:?}"
    );
}

// ---- 4. BUG-061: off-map smoke and white-phosphorus waves -----------------------------------

fn strike_row_at(path_tail: &str) -> &'static crate::doctrine::DoctrineAbility {
    crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .find(|r| {
            r.rgd_path.ends_with(path_tail)
                && matches!(r.effect(), crate::doctrine::DoctrineEffect::Barrage { .. })
        })
        .unwrap_or_else(|| panic!("no barrage row {path_tail}"))
}

fn live_world(db: ArmyStatsDb, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        test_map(false),
        db,
        &MatchSetup {
            seed: 61,
            players: vec![(0, f0), (1, f1)],
        },
    );
    w.points.clear();
    for p in &mut w.players {
        p.resources.munitions = 9000.0;
    }
    w
}

/// Step until `secs` have passed, returning the tick each new smoke cloud appeared at.
fn smoke_arrivals(w: &mut SimWorld, secs: f32) -> Vec<u64> {
    let mut seen: std::collections::BTreeSet<u32> = w.smoke_clouds.iter().map(|c| c.id).collect();
    let mut out = Vec::new();
    for _ in 0..(secs * SIM_TICK_HZ as f32).ceil() as u32 {
        w.step();
        for c in &w.smoke_clouds {
            if seen.insert(c.id) {
                out.push(w.tick);
            }
        }
    }
    out
}

/// A synthetic smoke action: the classifier, the landing time (fire time plus flight) and
/// the cloud.
#[test]
fn a_queued_off_map_smoke_shell_lands_as_a_cloud_at_its_time() {
    let mut w = duel(Faction::Okw, Faction::Soviet);
    let group = crate::indirect::retail_barrages::RetailSalvoGroup {
        action: "off_map_artillery".into(),
        weapon: "grw34_81mm_mortar_team_smoke_mp".into(),
        num_salvo: 2.0,
        prep_delay_secs: 3.0,
        shell_interval_secs: Some(1.0),
        ..Default::default()
    };
    assert_eq!(OffmapScreen::of(&group), Some(OffmapScreen::Smoke));
    let wp = crate::indirect::retail_barrages::RetailSalvoGroup {
        weapon: "rifle_company_white_phosphorous_mp".into(),
        ..group.clone()
    };
    assert_eq!(OffmapScreen::of(&wp), Some(OffmapScreen::WhitePhosphorus));
    let flare = crate::indirect::retail_barrages::RetailSalvoGroup {
        weapon: "off_map_propaganda_artillery".into(),
        ..group.clone()
    };
    assert_eq!(
        OffmapScreen::of(&flare),
        None,
        "propaganda leaflets leave no smoke"
    );
    let start = w.tick;
    w.m50_queue_screen_group(
        OffmapScreen::Smoke,
        &group,
        0,
        0,
        "Test",
        10.0,
        5.0,
        1.0,
        1.5,
    );
    assert_eq!(w.m50.pending_screens.len(), 2);
    let ticks = smoke_arrivals(&mut w, 8.0);
    // Fire times 3.0 and 4.0 s, plus 1.5 s flight: 36 and 44 ticks.
    assert_eq!(ticks, vec![start + 36, start + 44]);
    let c = w.smoke_clouds.last().unwrap();
    assert_eq!((c.x, c.z, c.radius), (10.0, 5.0, SMOKE_ROUND_RADIUS_M));
    assert!(w.point_in_smoke(10.0, 5.0));
    assert!(w.m50.pending_screens.is_empty());
}

/// White phosphorus: the screen, the 19 s, 6 m burn and the slow, which ends a second after
/// the squad leaves the burn. Retreating squads are not slowed.
#[test]
fn white_phosphorus_burns_and_slows_infantry_in_its_cloud() {
    let mut w = duel(Faction::British, Faction::Wehrmacht);
    let victim = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    place(&mut w, victim, 30.0, 0.0);
    w.squads.get_mut(&victim).unwrap().hold_fire = true;
    let group = crate::indirect::retail_barrages::RetailSalvoGroup {
        action: "off_map_artillery".into(),
        weapon: "rifle_company_white_phosphorous_mp".into(),
        num_salvo: 1.0,
        prep_delay_secs: 0.5,
        shell_interval_secs: Some(1.0),
        ..Default::default()
    };
    w.m50_queue_screen_group(
        OffmapScreen::WhitePhosphorus,
        &group,
        0,
        0,
        "Mortar Cover",
        30.0,
        0.0,
        1.0,
        1.0,
    );
    let hp0 = w.squads[&victim].total_hp();
    for _ in 0..16 {
        w.step();
    }
    assert!(
        w.smoke_clouds
            .iter()
            .any(|c| c.radius == SMOKE_ROUND_RADIUS_M),
        "the WP screen is up"
    );
    let zone = w
        .fire_zones
        .iter()
        .find(|z| z.radius == OFFMAP_WP_BURN_RADIUS_M)
        .expect("the WP burn");
    assert_eq!(
        zone.max_ttl_ticks,
        (OFFMAP_WP_BURN_SECS * SIM_TICK_HZ as f32) as u32
    );
    assert!((zone.dps - 3.75).abs() < 1e-4);
    assert!(
        w.m50.wp_slowed.contains_key(&victim),
        "the squad in the burn is slowed"
    );
    let speed = w.squads[&victim].speed;
    let mult = wp_speed_mult(&w.m50, victim, speed);
    assert!(
        (mult - ((speed - 2.0) / speed).max(OFFMAP_WP_MIN_SPEED_FRAC)).abs() < 1e-5,
        "posture speed -2: {mult}"
    );
    for _ in 0..24 {
        w.step();
    }
    assert!(
        w.squads.get(&victim).is_none_or(|s| s.total_hp() < hp0),
        "the burn hurts"
    );
    // Out of the burn, the slow wears off after its second.
    if let Some(s) = w.squads.get_mut(&victim) {
        s.x = 60.0;
        s.z = 0.0;
        s.target_pos = None;
        s.waypoints.clear();
    }
    for _ in 0..9 {
        w.step();
    }
    assert!(
        !w.m50.wp_slowed.contains_key(&victim),
        "the slow ends a second after leaving"
    );
    // The burn ends with its 19 s.
    for _ in 0..(OFFMAP_WP_BURN_SECS * SIM_TICK_HZ as f32) as u32 {
        w.step();
    }
    assert!(w.m50.wp_burns.is_empty());
    assert!(w.m50.is_empty());
}

/// Live OKW Assault Artillery: the HE shells land as before and the 15-shell closing smoke
/// screen lands at its retail times (16 s prep + wind-up + 0.375 s interval, plus flight).
#[test]
fn live_assault_artillery_lands_its_closing_smoke_screen() {
    let Some(l) = live() else { return };
    let row = strike_row_at("west_german/commander/ability/assault_artillery.rgd");
    let live_b = l.db.retail_barrages[row.rgd_path].clone();
    let smoke: Vec<_> = live_b
        .groups
        .iter()
        .filter(|g| OffmapScreen::of(g) == Some(OffmapScreen::Smoke))
        .cloned()
        .collect();
    assert_eq!(smoke.len(), 1, "one smoke action");
    let g = &smoke[0];
    assert_eq!(g.weapon, "grw34_81mm_mortar_team_smoke_mp");
    assert_eq!(g.shells(), 15);
    let he = live_b
        .groups
        .iter()
        .filter(|g| g.damage() >= crate::indirect::retail_barrages::LIVE_BARRAGE_SMOKE_DAMAGE)
        .map(|g| g.shells())
        .sum::<u32>();
    assert!(he > 0, "Assault Artillery fires HE too");
    let mut w = live_world(l.db, Faction::Okw, Faction::Soviet);
    let grenades0 = w.grenades.len();
    let start = w.tick;
    w.execute_doctrine(0, row, 20.0, -10.0);
    assert_eq!(
        w.grenades.len() - grenades0,
        he as usize,
        "the HE shells are unchanged"
    );
    assert_eq!(
        w.m50.pending_screens.len(),
        15,
        "BUG-061: the smoke shells are queued"
    );
    let flight = w.m49_offmap_group_flight_secs(g);
    let mut want: Vec<u64> = g
        .fire_times(1.0)
        .iter()
        .map(|t| start + ((t.max(SIM_DT) + flight) * SIM_TICK_HZ as f32).ceil() as u64)
        .collect();
    want.sort_unstable();
    let got = smoke_arrivals(&mut w, 30.0);
    assert_eq!(got.len(), 15);
    for (g, wnt) in got.iter().zip(&want) {
        assert!(g.abs_diff(*wnt) <= 1, "smoke at tick {g}, retail {wnt}");
    }
    assert!(
        got[0] > start + 16 * SIM_TICK_HZ as u64,
        "no smoke before the 16 s prep"
    );
    assert!(
        w.smoke_clouds
            .iter()
            .all(|c| ((c.x - 20.0).powi(2) + (c.z + 10.0).powi(2)).sqrt() <= 40.0 + 1e-3)
    );
}

/// Live British Mortar Cover (`mortar_artillery`): HE plus ten white-phosphorus shells, each
/// a screen and a burn.
#[test]
fn live_mortar_cover_lands_white_phosphorus() {
    let Some(l) = live() else { return };
    let row = strike_row_at("british/commander/ability/mortar_artillery.rgd");
    let b = &l.db.retail_barrages[row.rgd_path];
    let wp: Vec<_> = b
        .groups
        .iter()
        .filter(|g| OffmapScreen::of(g) == Some(OffmapScreen::WhitePhosphorus))
        .collect();
    assert_eq!(wp.len(), 1);
    assert_eq!(wp[0].shells(), 10);
    let mut w = live_world(l.db.clone(), Faction::British, Faction::Wehrmacht);
    w.execute_doctrine(0, row, 0.0, 30.0);
    assert_eq!(
        w.m50
            .pending_screens
            .iter()
            .filter(|s| s.kind == OffmapScreen::WhitePhosphorus)
            .count(),
        10
    );
    let arrivals = smoke_arrivals(&mut w, 25.0);
    assert_eq!(arrivals.len(), 10);
    assert!(
        w.fire_zones
            .iter()
            .filter(|z| z.radius == OFFMAP_WP_BURN_RADIUS_M)
            .count()
            >= 1
    );
}

/// BUG-062: an officer's off-map smoke call fired nothing (every shell was skipped as
/// harmless); it now lays its whole retail screen.
#[test]
fn live_officer_smoke_call_lays_its_screen() {
    let Some(l) = live() else { return };
    let b =
        l.db.retail_kit_barrages
            .get("officer_smoke_artillery")
            .cloned()
            .expect("officer smoke call");
    let shells: u32 = b
        .groups
        .iter()
        .filter(|g| OffmapScreen::of(g) == Some(OffmapScreen::Smoke))
        .map(|g| g.shells())
        .sum();
    assert_eq!(shells, b.shells(), "every shell is smoke");
    let mut w = live_world(l.db.clone(), Faction::UsForces, Faction::Wehrmacht);
    let sid = *w
        .squads
        .iter()
        .find(|(_, s)| s.owner == 0)
        .expect("a starting squad")
        .0;
    assert!(w.m48_fire_kit_offmap_barrage(sid, "officer_smoke_artillery", (15.0, 15.0)));
    assert_eq!(w.m50.pending_screens.len(), shells as usize);
    let arrivals = smoke_arrivals(&mut w, 45.0);
    assert_eq!(arrivals.len(), shells as usize);
}

// ---- shared helpers for the audit tests -------------------------------------------------

fn steps(w: &mut SimWorld, secs: f32) {
    for _ in 0..(secs * SIM_TICK_HZ as f32).round() as u32 {
        w.step();
    }
}

/// A still squad of `role` wearing the retail squad `sbps` at `(x, z)`.
fn squad_at(
    w: &mut SimWorld,
    pid: PlayerId,
    role: SquadRole,
    sbps: &str,
    x: f32,
    z: f32,
) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawned");
    place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    if !sbps.is_empty() {
        sq.retail_squad = sbps.to_string();
    }
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.waypoints.clear();
    sq.target_pos = None;
    id
}

/// The first loadout entity of the retail squad `stem` (what the sim reads its hull or
/// soldier values from).
fn first_loadout_ebps(l: &crate::combat::veterancy_and_ballistics_tests::Live, stem: &str) -> Option<poz2_rgd::RgdFile> {
    let sbps = l.rgd(l.sbps.get(stem)?);
    let list = sbps
        .root
        .get_path(&["squad_loadout_ext", "unit_list"])?
        .as_table()?;
    for e in &list.entries {
        if let Some(ty) = e
            .value
            .as_table()
            .and_then(|t| t.get("type"))
            .and_then(poz2_rgd::RgdValue::as_str)
        {
            return l.ebps.get(&ty.to_ascii_lowercase()).map(|p| l.rgd(p));
        }
    }
    None
}

/// The gun of a team weapon, which its crew's file may come before (the 6-pounder), or the
/// first entity of any other squad.
fn lead_loadout_ebps(l: &crate::combat::veterancy_and_ballistics_tests::Live, stem: &str) -> Option<poz2_rgd::RgdFile> {
    let sbps = l.rgd(l.sbps.get(stem)?);
    let list = sbps.root.get_path(&["squad_loadout_ext", "unit_list"])?.as_table()?;
    let gun = |f: &poz2_rgd::RgdFile| {
        let types = f.root.get_path(&["type_ext", "unit_type_list"]).and_then(poz2_rgd::RgdValue::as_table);
        types.is_some_and(|t| {
            let named = |v: &poz2_rgd::RgdValue| v.as_str() == Some("team_weapon");
            t.entries.iter().any(|e| named(&e.value) || e.value.as_table().is_some_and(|t| t.entries.iter().any(|e| named(&e.value))))
        })
    };
    (list.entries.iter())
        .filter_map(|e| e.value.as_table()?.get("type")?.as_str())
        .filter_map(|ty| l.ebps.get(&ty.to_ascii_lowercase()).map(|p| l.rgd(p)))
        .find(gun)
        .or_else(|| first_loadout_ebps(l, stem))
}

fn rgd_f32(f: &poz2_rgd::RgdFile, path: &[&str]) -> Option<f32> {
    f.root.get_path(path).and_then(poz2_rgd::RgdValue::as_f32)
}

// ---- 1. experience --------------------------------------------------------------------------

#[test]
fn live_xp_rewards_match_the_tuning_file() {
    let Some(l) = live() else { return };
    let t = l.rgd("attrib/tuning/tuning.rgd");
    assert_eq!(
        rgd_f32(&t, &["reward", "deal_damage_xp_multiplier"]),
        Some(l.db.tuning.deal_damage_xp)
    );
    assert_eq!(
        rgd_f32(&t, &["reward", "take_damage_xp_multiplier"]),
        Some(l.db.tuning.take_damage_xp)
    );
    assert_eq!(
        rgd_f32(&t, &["reward", "resource_multiplier", "manpower"]),
        Some(l.db.tuning.xp_per_manpower)
    );
    assert_eq!(
        rgd_f32(&t, &["reward", "resource_multiplier", "fuel"]),
        Some(l.db.tuning.xp_per_fuel)
    );
    assert_eq!(
        rgd_f32(&t, &["reward", "resource_multiplier", "munition"]),
        Some(0.0),
        "munitions earn no XP"
    );
}

/// Every squad the sim fields, roster and doctrine, ranks up at its own retail
/// `squad_veterancy_ext` `experience_value` thresholds (the Milestone 32 audit covered the
/// 50 hand-picked squads).
#[test]
fn live_every_fielded_squad_carries_its_retail_xp_thresholds() {
    let Some(l) = live() else { return };
    let mut drifts = Vec::new();
    let mut checked = 0;
    // The base roster by stem, every doctrine call-in by its sbps path.
    let mut rows: Vec<(String, UnitBlueprintStats)> = crate::protocol::RETAIL_ROSTER
        .iter()
        .filter_map(|u| {
            l.try_blueprint(u.sbps)
                .filter(|bp| bp.retail_squad == u.sbps)
                .map(|bp| (u.sbps.to_string(), bp))
        })
        .collect();
    for (path, bp) in &l.db.doctrine_units {
        let stem = path
            .rsplit('/')
            .next()
            .and_then(|f| f.strip_suffix(".rgd"))
            .unwrap_or(path);
        rows.push((stem.to_string(), bp.clone()));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows.dedup_by(|a, b| a.0 == b.0);
    for (stem, bp) in &rows {
        let Some(path) = l.sbps.get(stem) else {
            continue;
        };
        let raw: Vec<f32> = crate::combat::veterancy_and_ballistics_tests::raw_vet_ranks(&l.rgd(path), 1)
            .iter()
            .map(|r| r.0)
            .collect();
        if raw.is_empty() {
            continue;
        }
        let got: Vec<f32> = bp.vet_ranks.iter().map(|r| r.xp_required).collect();
        if raw.len() != got.len() || raw.iter().zip(&got).any(|(a, b)| (a - b).abs() > 0.5) {
            drifts.push(format!("{stem}: {got:?} fielded, {raw:?} retail"));
        }
        checked += 1;
    }
    assert!(
        drifts.is_empty(),
        "XP thresholds drift from the archive:\n{}",
        drifts.join("\n")
    );
    assert!(checked > 100, "only {checked} squads checked");
}

// ---- 2. camouflage detection, revert and smoke --------------------------------------------

#[test]
fn camouflaged_units_are_seen_at_their_retail_detection_radii() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    let sniper = squad_at(&mut w, 0, SquadRole::Sniper, "sniper_squad_mp", 0.0, -40.0);
    w.squads.get_mut(&sniper).unwrap().hold_fire = true;
    let hide = |w: &mut SimWorld, id: SquadId| w.squads.get_mut(&id).unwrap().stealthed = true;
    hide(&mut w, sniper);
    let seen = |w: &mut SimWorld, seer: SquadId, d: f32, target: SquadId| {
        place(w, seer, 0.0, -40.0 + d);
        w.is_squad_visible_to_team(target, 1)
    };
    // Infantry 10 m (the sim used 12 m).
    let rifles = squad_at(
        &mut w,
        1,
        SquadRole::LineInfantry,
        "conscript_squad_mp",
        0.0,
        0.0,
    );
    assert!(seen(&mut w, rifles, 9.5, sniper));
    assert!(!seen(&mut w, rifles, 10.5, sniper));
    // Snipers too (the sim used 18 m).
    let counter = squad_at(&mut w, 1, SquadRole::Sniper, "sniper_team_mp", 0.0, 0.0);
    place(&mut w, rifles, 100.0, 100.0);
    assert!(!seen(&mut w, counter, 11.0, sniper));
    place(&mut w, counter, 100.0, 110.0);
    // Scout vehicles 25 m (the sim used 18 m).
    let scout = squad_at(
        &mut w,
        1,
        SquadRole::ScoutVehicle,
        "m3a1_scout_car_squad_mp",
        0.0,
        0.0,
    );
    assert!(seen(&mut w, scout, 24.5, sniper));
    assert!(!seen(&mut w, scout, 25.5, sniper));
    place(&mut w, scout, 100.0, 120.0);
    // Kübelwagen 25 m, 45 m with Detection Mode on.
    let kubel = squad_at(
        &mut w,
        1,
        SquadRole::ScoutVehicle,
        "kubelwagen_squad_mp",
        0.0,
        0.0,
    );
    assert!(!seen(&mut w, kubel, 26.0, sniper));
    w.squads.get_mut(&kubel).unwrap().vehicle_detection = true;
    assert!(seen(&mut w, kubel, 44.5, sniper));
    assert!(!seen(&mut w, kubel, 45.5, sniper));
    assert_eq!(KUBELWAGEN_BASE_DETECTION_M, 25.0);
    // A camouflaged Luchs gives itself away to anyone within its own 15 m.
    let luchs = squad_at(
        &mut w,
        0,
        SquadRole::LightTank,
        "panzer_ii_luchs_squad_mp",
        0.0,
        -40.0,
    );
    place(&mut w, sniper, 200.0, -200.0);
    place(&mut w, kubel, 100.0, 130.0);
    hide(&mut w, luchs);
    assert!(seen(&mut w, rifles, 14.5, luchs));
    assert!(!seen(&mut w, rifles, 15.5, luchs));
}

#[test]
fn camouflage_reverts_after_the_retail_time_and_escalates() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let hz = SIM_TICK_HZ;
    let sniper = squad_at(&mut w, 0, SquadRole::Sniper, "sniper_team_mp", 0.0, -40.0);
    let shot = |w: &mut SimWorld, hidden: bool, wait_secs: u64| {
        w.tick += wait_secs * hz as u64;
        w.squads.get_mut(&sniper).unwrap().stealthed = hidden;
        w.m50_camo_break_ticks(sniper)
    };
    assert_eq!(
        shot(&mut w, true, 0),
        Some(6 * hz),
        "revert_time 6 s (the sim used 4 s)"
    );
    assert_eq!(
        shot(&mut w, false, 3),
        Some(6 * hz),
        "a shot while revealed restarts the revert"
    );
    assert_eq!(
        shot(&mut w, true, 7),
        Some(12 * hz),
        "a new break inside combat_reset_time doubles it"
    );
    assert_eq!(
        shot(&mut w, true, 9),
        Some(20 * hz),
        "...up to revert_max 20 s"
    );
    assert_eq!(
        shot(&mut w, true, 11),
        Some(6 * hz),
        "10 s of quiet starts over"
    );
    let other = |w: &mut SimWorld, role: SquadRole, sbps: &str| {
        let id = squad_at(w, 0, role, sbps, 30.0, -40.0);
        let sq = w.squads.get_mut(&id).unwrap();
        (sq.stealthed, sq.vehicle_camo) = (true, role.is_vehicle());
        w.m50_camo_break_ticks(id)
    };
    assert_eq!(
        other(&mut w, SquadRole::EliteInfantry, "commando_squad_mp"),
        Some(10 * hz)
    );
    assert_eq!(
        other(&mut w, SquadRole::ScoutVehicle, "kubelwagen_squad_mp"),
        None,
        "its `camouflage_ext` has times, and nothing switches it on"
    );
    assert_eq!(
        other(&mut w, SquadRole::LightTank, "panzer_ii_luchs_squad_mp"),
        Some(15 * hz)
    );
    assert_eq!(
        other(&mut w, SquadRole::LineInfantry, "conscript_squad_mp"),
        None
    );
    // The escalation rides snapshots and the lockstep hash.
    let back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.m50.camo_breaks, w.m50.camo_breaks);
    assert_eq!(back.state_hash(), w.state_hash());
    // Breaks are forgotten once they can no longer escalate.
    steps(&mut w, 17.0);
    assert!(w.m50.camo_breaks.is_empty());
}

#[test]
fn a_firing_sniper_stays_revealed_six_seconds() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let sniper = squad_at(&mut w, 0, SquadRole::Sniper, "sniper_team_mp", 0.0, -40.0);
    let foe = squad_at(
        &mut w,
        1,
        SquadRole::LineInfantry,
        "grenadier_squad_mp",
        0.0,
        -70.0,
    );
    w.squads.get_mut(&foe).unwrap().hold_fire = true;
    let mut fired_at = None;
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        if w.squads[&sniper].stealth_reveal_ticks > 0 {
            fired_at = Some(w.squads[&sniper].stealth_reveal_ticks);
            break;
        }
    }
    let ticks = fired_at.expect("the sniper fired");
    assert!(
        ticks <= 6 * SIM_TICK_HZ && ticks > 6 * SIM_TICK_HZ - 2,
        "{ticks}"
    );
}

#[test]
fn live_camouflage_values_match_every_retail_squad() {
    let Some(l) = live() else { return };
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    let proto = w.squads.values().next().cloned().expect("a starting squad");
    w.squads.clear();
    let mut drifts = Vec::new();
    let mut checked = 0;
    let mut stems: Vec<&String> = l.sbps.keys().collect();
    stems.sort();
    for stem in stems {
        let path = &l.sbps[stem];
        if !path.starts_with("attrib/sbps/races/") || path.contains("/campaign/") {
            continue;
        }
        let Some(e) = first_loadout_ebps(&l, stem) else {
            continue;
        };
        let Some(r) = rgd_f32(&e, &["sight_ext", "detect_camouflage", "tp_global"]) else {
            continue;
        };
        // Aircraft (90 m), buildings (3 m) and props (0) are not squads the sim fields.
        if ![10.0, 15.0, 25.0].contains(&r) {
            continue;
        }
        let mut sq = proto.clone();
        sq.retail_squad = stem.clone();
        sq.role = l
            .try_blueprint(stem)
            .map_or(SquadRole::LineInfantry, |b| b.role);
        sq.vehicle_detection = false;
        let got = squad_camo_detection_radius(&sq);
        if (got - r).abs() > 1e-3 {
            drifts.push(format!("{stem}: {got} m fielded, {r} m retail"));
        }
        checked += 1;
    }
    assert!(
        drifts.is_empty(),
        "camouflage detection drift:\n{}",
        drifts.join("\n")
    );
    assert!(checked > 150, "only {checked} squads checked");
    let hiding: Vec<_> = l.db.squad_kits.values().filter_map(|k| Some((&k.sbps, k.camouflage.as_ref()?.profile))).collect();
    assert!(hiding.len() > 30, "{} squads hide", hiding.len());
    for (stem, p) in hiding {
        let e = lead_loadout_ebps(&l, stem).unwrap_or_else(|| panic!("{stem}"));
        let c =
            |k: &str| rgd_f32(&e, &["camouflage_ext", k]).unwrap_or_else(|| panic!("{stem} {k}"));
        assert_eq!(
            (
                c("revert_time"),
                c("revert_multiplier"),
                c("revert_max"),
                c("combat_reset_time"),
                c("detection_radius")
            ),
            (
                p.revert_secs,
                p.revert_multiplier,
                p.revert_max_secs,
                p.combat_reset_secs,
                p.detection_radius
            ),
            "{stem}"
        );
    }
    for f in Faction::all() {
        let ebp = crate::construction::construction_markers::building_marker_ebp(f, BuildingKind::Hq).unwrap();
        let e = l.rgd(&l.ebps[ebp]);
        assert_eq!(
            rgd_f32(&e, &["sight_ext", "detect_camouflage", "tp_global"]),
            Some(BASE_CAMO_DETECTION_M),
            "{ebp}"
        );
    }
    let luchs_gun = l.rgd(&l.weapons["luchs_kwk38_20mm_mp"]);
    assert_eq!(
        rgd_f32(
            &luchs_gun,
            &[
                "weapon_bag",
                "fire",
                "on_fire_actions",
                "timed_action",
                "duration"
            ]
        ),
        Some(10.0)
    );
}

#[test]
fn smoke_blocks_direct_fire_but_not_attack_ground() {
    let mut w = duel(Faction::Soviet, Faction::Wehrmacht);
    w.squads.clear();
    let rifles = squad_at(
        &mut w,
        0,
        SquadRole::LineInfantry,
        "conscript_squad_mp",
        0.0,
        -40.0,
    );
    let foe = squad_at(
        &mut w,
        1,
        SquadRole::LineInfantry,
        "grenadier_squad_mp",
        0.0,
        -62.0,
    );
    {
        // Enough health to be there still after two shells.
        let sq = w.squads.get_mut(&foe).unwrap();
        sq.hold_fire = true;
        sq.hp_per_model *= 10.0;
        sq.model_hps.fill(sq.hp_per_model);
        sq.current_model_hp = sq.hp_per_model;
    }
    w.smoke_clouds.push(SmokeCloud {
        id: 9001,
        x: 0.0,
        z: -51.0,
        radius: 4.0,
        remaining_secs: 600.0,
    });
    let hp = |w: &SimWorld| w.squads[&foe].total_hp();
    let hp0 = hp(&w);
    assert!(!w.is_squad_visible_to_team(foe, 0), "the screen hides it");
    steps(&mut w, 6.0);
    assert_eq!(hp(&w), hp0, "nothing auto-acquires through smoke");
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: rifles,
            target_id: foe,
        }],
    );
    steps(&mut w, 4.0);
    assert_eq!(hp(&w), hp0, "an attack order waits for sight too");
    // A mortar's attack-ground lobs straight over the screen.
    let mortar = squad_at(&mut w, 0, SquadRole::Mortar, "", 0.0, -10.0);
    w.apply_commands(0, &[SimCommand::Stop { squad_id: rifles }]);
    w.apply_commands(
        0,
        &[SimCommand::AttackGround {
            squad_id: mortar,
            x: 0.0,
            z: -62.0,
        }],
    );
    let mut lobbed = false;
    for _ in 0..(15 * SIM_TICK_HZ) {
        w.step();
        lobbed |= !w.grenades.is_empty() || !w.explosions.is_empty();
    }
    assert!(lobbed, "attack-ground fires through smoke");
    assert!(hp(&w) < hp0, "and its shells land on the hidden squad");
    // Control: once the screen clears the rifles open fire.
    w.smoke_clouds.clear();
    let hp1 = hp(&w);
    steps(&mut w, 6.0);
    assert!(hp(&w) < hp1, "in the open the rifles fire");
}

// ---- 3. reinforcement and retreat points --------------------------------------------------

#[test]
fn reinforce_radii_follow_each_armys_buildings_and_transports() {
    for (f, hq_r) in [
        (Faction::Soviet, 30.0),
        (Faction::Wehrmacht, 25.0),
        (Faction::UsForces, 20.0),
        (Faction::Okw, 25.0),
        (Faction::British, 30.0),
    ] {
        let enemy = if f.is_allies() {
            Faction::Wehrmacht
        } else {
            Faction::Soviet
        };
        let mut w = duel(f, enemy);
        w.squads.clear();
        let hq = w
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
            .cloned()
            .expect("HQ");
        let len = (hq.x * hq.x + hq.z * hq.z).sqrt().max(1.0);
        let (dx, dz) = (-hq.x / len, -hq.z / len);
        let at = |r: f32| (hq.x + dx * r, hq.z + dz * r);
        let (x, z) = at(hq_r - 0.5);
        assert!(w.can_reinforce_at(0, x, z), "{f:?} HQ {hq_r} m");
        let (x, z) = at(hq_r + 0.5);
        assert!(!w.can_reinforce_at(0, x, z), "{f:?} HQ not past {hq_r} m");
        // A production building: 20 m, none for the OKW trucks.
        let mut b = hq.clone();
        b.id = 9999;
        b.kind = BuildingKind::Barracks;
        b.x = 0.0;
        b.z = 0.0;
        w.buildings.push(b);
        assert_eq!(
            w.can_reinforce_at(0, 19.5, 0.0),
            f != Faction::Okw,
            "{f:?} barracks"
        );
        assert!(!w.can_reinforce_at(0, 20.5, 0.0));
    }
    // Transports: Sd.Kfz. 250 15 m, OKW Opel Blitz 25 m, M5 20 m; the 251/17 none.
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    w.squads.clear();
    let probe = |w: &mut SimWorld, sbps: &str, r: f32, works: bool| {
        let id = squad_at(w, 0, SquadRole::Halftrack, sbps, 60.0, 60.0);
        assert_eq!(
            w.can_reinforce_at(0, 60.0 + r - 0.5, 60.0),
            works,
            "{sbps} inside {r} m"
        );
        assert!(
            !w.can_reinforce_at(0, 60.0 + r + 0.5, 60.0),
            "{sbps} past {r} m"
        );
        w.squads.remove(&id);
    };
    probe(&mut w, "infantry_250_halftrack_mp", 15.0, true);
    probe(&mut w, "opel_blitz_squad_mp", 25.0, true);
    probe(&mut w, "sdkfz_251_halftrack_squad_mp", 20.0, true);
    probe(&mut w, "sdkfz_251_17_flak_halftrack_squad_mp", 1.0, false);
    probe(&mut w, "", 20.0, true);
}

#[test]
fn a_reinforcement_at_a_radio_beacon_completes_and_one_out_of_reach_is_refunded() {
    let mut w = duel(Faction::UsForces, Faction::Wehrmacht);
    w.squads.clear();
    let para = squad_at(
        &mut w,
        0,
        SquadRole::EliteInfantry,
        "paratrooper_squad_mp",
        40.0,
        40.0,
    );
    assert!(!w.can_reinforce_squad_at(para), "nothing in reach yet");
    w.radio_beacons.push(crate::RadioBeacon {
        id: 77,
        owner: 0,
        team: 0,
        x: 45.0,
        z: 40.0,
        yaw: 0.0,
        hp: 100.0,
        max_hp: 100.0,
        built_progress: 1.0,
        revealed: false,
        planted_by: para,
        planted_tick: 0,
    });
    let full = w.squads[&para].models;
    {
        let sq = w.squads.get_mut(&para).unwrap();
        sq.models -= 1;
        sq.model_hps.pop();
    }
    assert!(w.can_reinforce_squad_at(para));
    let mp0 = w.players[0].resources.manpower;
    w.apply_commands(0, &[SimCommand::Reinforce { squad_id: para }]);
    let paid = mp0 - w.players[0].resources.manpower;
    assert!(paid > 0.0, "paid");
    steps(&mut w, 30.0);
    assert_eq!(
        w.squads[&para].models, full,
        "the beacon reinforcement completes (it was refunded on the next tick)"
    );
    // Walking out of reach refunds it.
    {
        let sq = w.squads.get_mut(&para).unwrap();
        sq.models -= 1;
        sq.model_hps.pop();
    }
    w.apply_commands(0, &[SimCommand::Reinforce { squad_id: para }]);
    assert_eq!(w.squads[&para].reinforce_queue, 1);
    let mp1 = w.players[0].resources.manpower;
    place(&mut w, para, 120.0, 40.0);
    w.step();
    assert!(
        w.players[0].resources.manpower >= mp1 + paid - 1.0,
        "refunded out of reach"
    );
    assert_eq!(w.squads[&para].reinforce_queue, 0);
}

fn activate(w: &mut SimWorld, id: SquadId, stem: &str) {
    let (x, z) = (w.squads[&id].x, w.squads[&id].z);
    w.apply_commands(
        0,
        &[SimCommand::ActivateSquadAbility {
            squad_id: id,
            ability_stem: stem.to_string(),
            target_x: x,
            target_z: z,
            target_squad: None,
            end_x: None,
            end_z: None,
        }],
    );
}

#[test]
fn the_majors_retreat_point_takes_retreating_squads_after_ten_seconds() {
    let mut w = duel(Faction::UsForces, Faction::Wehrmacht);
    w.squads.clear();
    let major = squad_at(
        &mut w,
        0,
        SquadRole::LineInfantry,
        "major_squad_mp",
        10.0,
        10.0,
    );
    let rifles = squad_at(
        &mut w,
        0,
        SquadRole::LineInfantry,
        "riflemen_squad_mp",
        14.0,
        14.0,
    );
    let hq = (w.players[0].hq_x, w.players[0].hq_z);
    let probe = (20.0, 20.0);
    assert_eq!(w.retreat_destination(0, probe.0, probe.1), hq);
    activate(&mut w, major, OFFICER_RETREAT_POINT_STEM);
    assert!(w.m50.retreat_points.contains_key(&major), "point set");
    assert!(
        !w.squads[&major].retreating && !w.squads[&rifles].retreating,
        "it is not a forced retreat"
    );
    assert!(
        w.squad_kit_state(major)
            .is_some_and(|s| s.active_toggles.contains(OFFICER_RETREAT_POINT_STEM))
    );
    steps(&mut w, 9.5);
    assert_eq!(
        w.retreat_destination(0, probe.0, probe.1),
        hq,
        "not before the 10 s delay"
    );
    steps(&mut w, 1.0);
    let (mx, mz) = (
        w.m50.retreat_points[&major].x,
        w.m50.retreat_points[&major].z,
    );
    assert_eq!(
        w.retreat_destination(0, probe.0, probe.1),
        (mx, mz),
        "the nearer point takes retreats"
    );
    // It rides snapshots and the lockstep hash.
    let back = SimWorld::from_snapshot_bytes(&w.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(back.m50.retreat_points, w.m50.retreat_points);
    assert_eq!(back.state_hash(), w.state_hash());
    // A move order interrupts it.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: major,
            x: 30.0,
            z: 10.0,
            facing: None,
        }],
    );
    w.step();
    assert!(w.m50.retreat_points.is_empty(), "a move folds the point");
    assert!(
        !w.squad_kit_state(major)
            .is_some_and(|s| s.active_toggles.contains(OFFICER_RETREAT_POINT_STEM))
    );
    assert_eq!(w.retreat_destination(0, probe.0, probe.1), hq);
    // Toggled on again and off by hand.
    steps(&mut w, 8.0);
    {
        let sq = w.squads.get_mut(&major).unwrap();
        sq.waypoints.clear();
        sq.target_pos = None;
        sq.cur_speed = 0.0;
    }
    activate(&mut w, major, OFFICER_RETREAT_POINT_STEM);
    assert!(w.m50.retreat_points.contains_key(&major));
    activate(&mut w, major, OFFICER_RETREAT_POINT_STEM);
    w.step();
    assert!(w.m50.retreat_points.is_empty(), "toggled off");
    // The Major's death folds it too.
    activate(&mut w, major, OFFICER_RETREAT_POINT_STEM);
    assert!(w.m50.retreat_points.contains_key(&major));
    w.squads.get_mut(&major).unwrap().models = 0;
    w.step();
    assert!(w.m50.retreat_points.is_empty(), "dead Major");
}

#[test]
fn live_reinforce_radii_and_the_retreat_point_match_the_archive() {
    let Some(l) = live() else { return };
    let radius =
        |e: &poz2_rgd::RgdFile| rgd_f32(e, &["spawner_ext", "reinforce_radius"]).unwrap_or(0.0);
    for (stem, r) in RETAIL_TRANSPORT_REINFORCE_BY_SBPS {
        let e = first_loadout_ebps(&l, stem).unwrap_or_else(|| panic!("{stem}"));
        assert_eq!(radius(&e), *r, "{stem}");
    }
    let mut stems: Vec<&String> = l.sbps.keys().collect();
    stems.sort();
    for stem in stems {
        let path = &l.sbps[stem];
        if !path.starts_with("attrib/sbps/races/")
            || !path.contains("/vehicles/")
            || path.contains("/campaign/")
        {
            continue;
        }
        let Some(e) = first_loadout_ebps(&l, stem) else {
            continue;
        };
        if radius(&e) > 0.0 && stem.ends_with("_mp") {
            assert!(
                RETAIL_TRANSPORT_REINFORCE_BY_SBPS
                    .iter()
                    .any(|(s, _)| s == stem),
                "{stem} reinforces within {} m in retail",
                radius(&e)
            );
        }
    }
    for f in Faction::all() {
        for kind in [
            BuildingKind::Hq,
            BuildingKind::Barracks,
            BuildingKind::SupportDepot,
            BuildingKind::MotorPool,
            BuildingKind::TankDepot,
            BuildingKind::BaseBunker,
        ] {
            let Some(ebp) = crate::construction::construction_markers::building_marker_ebp(f, kind) else {
                continue;
            };
            let Some(path) = l.ebps.get(ebp) else {
                continue;
            };
            assert_eq!(
                radius(&l.rgd(path)),
                base_building_reinforce_radius(f, kind),
                "{f:?} {kind:?} {ebp}"
            );
        }
    }
    let a = l.rgd("attrib/abilities/aef/toggle_ability/officer_retreat_point_mp.rgd");
    assert_eq!(
        rgd_f32(&a, &["ability_bag", "initial_delay_time"]),
        Some(OFFICER_RETREAT_POINT_DELAY_SECS)
    );
    assert_eq!(
        rgd_f32(&a, &["ability_bag", "toggled_recharge_time_off"]),
        Some(120.0)
    );
    assert_eq!(
        a.root
            .get_path(&["ability_bag", "can_interrupt"])
            .and_then(poz2_rgd::RgdValue::as_bool),
        Some(true)
    );
}

/// First `area_info.radius` anywhere under `t`.
fn area_radius(t: &poz2_rgd::RgdTable) -> Option<f32> {
    if let Some(r) = t
        .get("area_info")
        .and_then(poz2_rgd::RgdValue::as_table)
        .and_then(|a| a.get("radius"))
        .and_then(poz2_rgd::RgdValue::as_f32)
    {
        return Some(r);
    }
    t.entries
        .iter()
        .filter_map(|e| e.value.as_table())
        .find_map(area_radius)
}

/// Retail heal rates are SCAR-scripted (`AE_MedicHeal`), so only the areas can be checked
/// against the archive: the WC54 heal area and the USF medics' auto-heal both reach 20 m.
#[test]
fn live_heal_areas_match_the_archive() {
    let Some(l) = live() else { return };
    let amb = l.rgd("attrib/abilities/aef/timed_ability/ambulance_heal_area.rgd");
    assert_eq!(area_radius(&amb.root), Some(AMBULANCE_HEAL_RADIUS_M));
    assert_eq!(
        rgd_f32(&amb, &["ability_bag", "range"]),
        Some(AMBULANCE_HEAL_RADIUS_M)
    );
    let medic = l.rgd("attrib/abilities/aef/always_on_ability/medic_auto_heal.rgd");
    assert_eq!(area_radius(&medic.root), Some(US_MEDIC_HEAL_RADIUS_M));
}
