//! Milestone 19 lane B: retail combat pace, no free base healing, OKW veterancy 1-5,
//! the commander CP audit, OKW unit and mechanics parity, and pathing rules.
use crate::*;

fn live_db() -> Option<ArmyStatsDb> {
    let dir = poz2_vfs::discover_coh2_install(None).ok()?;
    let vfs = poz2_vfs::Vfs::mount(&dir, "english").ok()?;
    Some(ArmyStatsDb::load_from_vfs(&vfs))
}

fn world2_with(db: ArmyStatsDb, f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        db,
        &MatchSetup {
            seed: 1919,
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

fn put(w: &mut SimWorld, id: SquadId, x: f32, z: f32) {
    let sq = w.squads.get_mut(&id).unwrap();
    sq.x = x;
    sq.z = z;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.retreating = false;
    sq.order = OrderKind::None;
}

/// Seconds until one of two line-infantry squads is wiped at `gap` metres, both in
/// `cover` (forced every tick), or 240 when nobody dies.
fn duel_secs(
    db: &ArmyStatsDb,
    f0: Faction,
    f1: Faction,
    gap: f32,
    cover: CoverLevel,
    upgrade: Option<SquadUpgrade>,
) -> f32 {
    let mut w = world2_with(db.clone(), f0, f1);
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    put(&mut w, a, -gap * 0.5, 60.0);
    put(&mut w, b, gap * 0.5, 60.0);
    let cell = match cover {
        CoverLevel::Open => 0,
        CoverLevel::Light => 1,
        CoverLevel::Heavy => 2,
    };
    w.map_mut().cover.cells.fill(cell);
    for id in [a, b] {
        if let Some(lmg) = upgrade.filter(|_| id == a) {
            let sq = w.squads.get_mut(&id).unwrap();
            apply_special_weapon_upgrade(sq, lmg);
        }
    }
    for tick in 0..(240 * SIM_TICK_HZ) {
        w.step();
        let alive = |id| w.squads.get(&id).is_some_and(|s| s.models > 0);
        if !alive(a) || !alive(b) {
            return tick as f32 * SIM_DT;
        }
    }
    240.0
}

#[test]
#[ignore]
fn print_line_infantry_duels() {
    let Some(db) = live_db() else {
        return;
    };
    for f in Faction::all() {
        let bp = db.get_for_faction(f, SquadRole::LineInfantry);
        let w = &bp.weapon;
        println!(
            "{f:?} {} x{} hp {} w {} dmg {} acc {}/{}/{} rng {}/{}/{} cd {} aim {} wu {} wd {} burst {} rpb {} mag {} rel {} cyc20 {:.2} cover h {:?} l {:?}",
            bp.display_name,
            bp.models,
            bp.hp_per_model,
            w.name,
            w.damage,
            w.acc_near,
            w.acc_mid,
            w.acc_far,
            w.range_near,
            w.range_mid,
            w.range_far,
            w.cooldown_secs,
            w.aim_time_secs,
            w.wind_up_secs,
            w.wind_down_secs,
            w.burst_duration_secs,
            w.rounds_per_burst,
            w.mag_size,
            w.reload_secs,
            w.effective_shot_cycle_secs(20.0, false, 1.0),
            w.cover_table.heavy.as_tuple(),
            w.cover_table.light.as_tuple(),
        );
    }
    for (f0, f1) in [
        (Faction::Soviet, Faction::Wehrmacht),
        (Faction::UsForces, Faction::Okw),
        (Faction::British, Faction::Wehrmacht),
    ] {
        for gap in [10.0, 20.0, 35.0] {
            let open = duel_secs(&db, f0, f1, gap, CoverLevel::Open, None);
            let light = duel_secs(&db, f0, f1, gap, CoverLevel::Light, None);
            let heavy = duel_secs(&db, f0, f1, gap, CoverLevel::Heavy, None);
            println!(
                "{f0:?} vs {f1:?} @ {gap} m: open {open:.1}s light {light:.1}s heavy {heavy:.1}s"
            );
        }
    }
}

#[test]
#[ignore]
fn print_upgrade_and_hmg_pace() {
    let Some(db) = live_db() else {
        return;
    };
    for (f0, up) in [
        (Faction::Wehrmacht, SquadUpgrade::Mg42Lmg),
        (Faction::Soviet, SquadUpgrade::Dp28),
        (Faction::British, SquadUpgrade::Bren),
        (Faction::UsForces, SquadUpgrade::Bar),
        (Faction::Okw, SquadUpgrade::Stg44),
    ] {
        let plain = duel_secs(&db, f0, Faction::Soviet, 20.0, CoverLevel::Open, None);
        let upg = duel_secs(&db, f0, Faction::Soviet, 20.0, CoverLevel::Open, Some(up));
        println!("{f0:?} {up:?} vs Conscripts @20m: plain {plain:.1}s upgraded {upg:.1}s");
    }
    for f in Faction::all() {
        let mut w = world2_with(db.clone(), f, Faction::Soviet);
        let mg = w.spawn_squad(0, SquadRole::MachineGun).unwrap();
        let inf = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        put(&mut w, mg, 0.0, 30.0);
        put(&mut w, inf, 0.0, 60.0);
        w.squads.get_mut(&mg).unwrap().facing_yaw = 0.0;
        let mut t = 120.0;
        for tick in 0..(120 * SIM_TICK_HZ) {
            w.step();
            if w.squads.get(&inf).is_none_or(|s| s.models == 0) {
                t = tick as f32 * SIM_DT;
                break;
            }
            if let Some(s) = w.squads.get_mut(&inf) {
                s.target_pos = None;
                s.retreating = false;
            }
        }
        let wpn = &db.get_for_faction(f, SquadRole::MachineGun).weapon;
        println!(
            "{f:?} HMG {} wipes Conscripts @30m in {t:.1}s (dmg {} rpb {} burst {} cd {} acc {}/{}/{})",
            wpn.name,
            wpn.damage,
            wpn.rounds_per_burst,
            wpn.burst_duration_secs,
            wpn.cooldown_secs,
            wpn.acc_near,
            wpn.acc_mid,
            wpn.acc_far
        );
    }
}

#[test]
#[ignore]
fn print_okw_light_vehicles() {
    let Some(db) = live_db() else {
        return;
    };
    for stem in [
        "panzer_ii_luchs_squad_mp",
        "kubelwagen_squad_mp",
        "sws_halftrack_squad_mp",
    ] {
        let bp = db.roster_blueprint(roster_unit(stem).unwrap());
        let w = &bp.weapon;
        println!(
            "{stem}: {} hp {} armor {}/{} vet {:?} w {} dmg {} pen {}/{}/{} cd {} aim {} burst {} rpb {} mag {} rel {} cyc20 {:.2}",
            bp.display_name,
            bp.hp_per_model,
            bp.armor_front,
            bp.armor_rear,
            bp.vet_ranks
                .iter()
                .map(|r| r.xp_required)
                .collect::<Vec<_>>(),
            w.name,
            w.damage,
            w.pen_near,
            w.pen_mid,
            w.pen_far,
            w.cooldown_secs,
            w.aim_time_secs,
            w.burst_duration_secs,
            w.rounds_per_burst,
            w.mag_size,
            w.reload_secs,
            w.effective_shot_cycle_secs(20.0, false, 1.0),
        );
    }
}

/// Forensics: drive a Luchs into each enemy base and log every hit it takes.
#[test]
#[ignore]
fn print_luchs_in_enemy_base() {
    let Some(db) = live_db() else {
        return;
    };
    for f1 in Faction::all() {
        let mut w = world2_with(db.clone(), Faction::Okw, f1);
        let bp = w
            .stats
            .roster_blueprint(roster_unit("panzer_ii_luchs_squad_mp").unwrap());
        let luchs = w.spawn_blueprint(0, bp).unwrap();
        let (hx, hz) = (w.players[1].hq_x, w.players[1].hq_z);
        put(&mut w, luchs, hx * 0.6, hz * 0.6);
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: luchs,
                x: hx,
                z: hz,
                facing: None,
            }],
        );
        let mut hp = w.squads[&luchs].total_hp();
        let mut log = Vec::new();
        for _ in 0..(90 * SIM_TICK_HZ) {
            w.step();
            let Some(sq) = w.squads.get(&luchs) else {
                log.push(format!("t={:.1} squad removed", w.tick as f32 * SIM_DT));
                break;
            };
            let now = if sq.models == 0 { 0.0 } else { sq.total_hp() };
            if now < hp - 0.01 {
                let shots: Vec<String> = w
                    .last_shots
                    .iter()
                    .filter(|s| dist_sq(s.to.0, s.to.1, sq.x, sq.z) < 16.0)
                    .map(|s| {
                        format!(
                            "from({:.0},{:.0}) cannon={} pen={}",
                            s.from.0, s.from.1, s.is_cannon, s.penetrated
                        )
                    })
                    .collect();
                let booms: Vec<String> = w
                    .last_explosions
                    .iter()
                    .filter(|e| dist_sq(e.x, e.z, sq.x, sq.z) < (e.radius + 3.0).powi(2))
                    .map(|e| format!("boom({:.0},{:.0} r{})", e.x, e.z, e.radius))
                    .collect();
                let tick_text: Vec<&str> = w.tickers.iter().map(|t| t.text.as_str()).collect();
                log.push(format!(
                    "t={:.1} at ({:.0},{:.0}) hp {:.0}->{:.0} shots {:?} booms {:?} tickers {:?}",
                    w.tick as f32 * SIM_DT,
                    sq.x,
                    sq.z,
                    hp,
                    now,
                    shots,
                    booms,
                    tick_text
                ));
                hp = now;
            }
            if now <= 0.0 {
                break;
            }
        }
        println!(
            "== OKW Luchs into {f1:?} base (HQ {hx:.0},{hz:.0}): {} hits",
            log.len()
        );
        for l in log.iter().take(40) {
            println!("  {l}");
        }
    }
}

// ---------------------------------------------------------------------------------------
// Real checks. Live-data tests return early when no Company of Heroes 2 install is found.
// ---------------------------------------------------------------------------------------

fn offline(f0: Faction, f1: Faction) -> SimWorld {
    world2_with(ArmyStatsDb::defaults(), f0, f1)
}

fn spawn_roster(w: &mut SimWorld, player: PlayerId, sbps: &str) -> SquadId {
    let bp = w.stats.roster_blueprint(roster_unit(sbps).unwrap());
    w.spawn_blueprint(player, bp).unwrap()
}

fn quiet(w: &mut SimWorld) {
    for sq in w.squads.values_mut() {
        sq.hold_fire = true;
    }
}

fn victory_point(w: &SimWorld) -> (f32, f32) {
    let p = w
        .points
        .iter()
        .find(|p| p.kind == PointKind::Victory)
        .unwrap();
    (p.x, p.z)
}

/// 2. No free healing at the HQ: a wounded squad parked beside its own HQ stays wounded.
#[test]
fn hq_gives_no_free_healing() {
    for f in [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
        Faction::British,
    ] {
        let mut w = offline(f, Faction::Soviet);
        let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
        put(&mut w, inf, hx + 8.0, hz + 6.0);
        {
            let sq = w.squads.get_mut(&inf).unwrap();
            for hp in &mut sq.model_hps {
                *hp *= 0.5;
            }
            sq.current_model_hp = sq.model_hps.last().copied().unwrap_or(0.0);
        }
        let before = w.squads[&inf].total_hp();
        for _ in 0..(20 * SIM_TICK_HZ) {
            w.step();
        }
        let after = w.squads[&inf].total_hp();
        assert!(
            after <= before + 0.01,
            "{f:?}: HQ healed {before} -> {after}"
        );
    }
}

/// 3. OKW squads run to Vet 5, the others to Vet 3.
#[test]
fn okw_veterancy_caps_at_five_others_at_three() {
    let mut w = offline(Faction::Okw, Faction::Soviet);
    let okw = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let sov = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    assert_eq!(w.squads[&okw].max_veterancy(), 5);
    assert_eq!(w.squads[&sov].max_veterancy(), 3);
}

/// 3. Live archive: every OKW roster unit's authored thresholds escalate strictly; the
///    Kubelwagen and Luchs carry all five ranks (530..3525 and 870..5786 XP).
#[test]
fn okw_live_vet_thresholds_escalate_to_five() {
    let Some(db) = live_db() else {
        return;
    };
    for unit in retail_roster(Faction::Okw) {
        let bp = db.roster_blueprint(unit);
        let xp: Vec<f32> = bp.vet_ranks.iter().map(|r| r.xp_required).collect();
        assert!(xp.windows(2).all(|p| p[1] > p[0]), "{}: {xp:?}", unit.sbps);
    }
    for (stem, first, last) in [
        ("kubelwagen_squad_mp", 530.0, 3525.0),
        ("panzer_ii_luchs_squad_mp", 870.0, 5786.0),
    ] {
        let bp = db.roster_blueprint(roster_unit(stem).unwrap());
        assert_eq!(bp.vet_ranks.len(), 5, "{stem}");
        assert_eq!(bp.vet_ranks.iter().map(|r| r.rank).max(), Some(5), "{stem}");
        assert!((bp.vet_ranks[0].xp_required - first).abs() < 0.5, "{stem}");
        assert!((bp.vet_ranks[4].xp_required - last).abs() < 0.5, "{stem}");
    }
}

/// 1. Retail pace: line infantry trade at 20 m for half a minute in the open, and heavy
///    cover more than doubles it.
#[test]
fn line_infantry_duels_take_retail_time() {
    let Some(db) = live_db() else {
        return;
    };
    for (f0, f1) in [
        (Faction::Soviet, Faction::Wehrmacht),
        (Faction::UsForces, Faction::Okw),
    ] {
        let open = duel_secs(&db, f0, f1, 20.0, CoverLevel::Open, None);
        let heavy = duel_secs(&db, f0, f1, 20.0, CoverLevel::Heavy, None);
        assert!((18.0..=60.0).contains(&open), "{f0:?} v {f1:?} open {open}");
        assert!(
            heavy >= open * 2.0,
            "{f0:?} v {f1:?} heavy {heavy} open {open}"
        );
    }
}

/// 5. The Kubelwagen captures by itself; another vehicle on its own does not.
#[test]
fn kubelwagen_captures_alone() {
    let mut w = offline(Faction::Okw, Faction::Soviet);
    let (px, pz) = victory_point(&w);
    let kubel = spawn_roster(&mut w, 0, "kubelwagen_squad_mp");
    put(&mut w, kubel, px + 4.0, pz);
    quiet(&mut w);
    for _ in 0..(15 * SIM_TICK_HZ) {
        w.step();
    }
    let pt = w
        .points
        .iter()
        .find(|p| p.kind == PointKind::Victory)
        .unwrap();
    assert!(
        pt.owner_team == Some(0) || pt.capture_progress > 0.0,
        "Kubelwagen caps: owner {:?} progress {}",
        pt.owner_team,
        pt.capture_progress
    );

    let mut w = offline(Faction::Okw, Faction::Soviet);
    let (px, pz) = victory_point(&w);
    let luchs = spawn_roster(&mut w, 0, "panzer_ii_luchs_squad_mp");
    put(&mut w, luchs, px + 4.0, pz);
    quiet(&mut w);
    for _ in 0..(15 * SIM_TICK_HZ) {
        w.step();
    }
    let pt = w
        .points
        .iter()
        .find(|p| p.kind == PointKind::Victory)
        .unwrap();
    assert_eq!(pt.owner_team, None);
    assert_eq!(pt.capture_progress, 0.0);
}

/// 5. Kubelwagen: camouflage in cover hides it from plain infantry; Detection Mode (+20 m
///    over its 10 m) spots it at 25 m and halves the detector's speed.
#[test]
fn kubelwagen_camouflage_and_detection_mode() {
    let mut w = offline(Faction::Okw, Faction::Okw);
    w.map_mut().cover.cells.fill(2);
    let hider = spawn_roster(&mut w, 0, "kubelwagen_squad_mp");
    let rifles = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    let seeker = spawn_roster(&mut w, 1, "kubelwagen_squad_mp");
    put(&mut w, hider, -30.0, 70.0);
    put(&mut w, rifles, -30.0, 90.0);
    // 27 m: past the Kubelwagen's retail 25 m camouflage detection (Milestone 50).
    put(&mut w, seeker, -3.0, 70.0);
    quiet(&mut w);
    // Milestone 20: the in-cover camouflage is on by default; the toggle still works.
    assert!(
        w.squads[&hider].vehicle_camo,
        "Kübelwagen camo is on from spawn"
    );
    w.apply_commands(0, &[SimCommand::ToggleVehicleCamo { squad_id: hider }]);
    assert!(!w.squads[&hider].vehicle_camo);
    w.apply_commands(0, &[SimCommand::ToggleVehicleCamo { squad_id: hider }]);
    assert!(w.squads[&hider].vehicle_camo);
    for _ in 0..4 {
        w.step();
    }
    assert!(w.squads[&hider].stealthed, "hidden in heavy cover");
    assert!(
        !w.is_squad_visible_to_team(hider, 1),
        "20 m rifles and a 27 m Kubel miss it"
    );
    let look = [SimCommand::ToggleVehicleDetection { squad_id: seeker }];
    w.apply_commands(1, &look);
    assert!(!w.squads[&seeker].vehicle_detection, "refused at Vet 0");
    w.squads.get_mut(&seeker).unwrap().vet_level = 1;
    w.apply_commands(1, &look);
    assert!(w.squads[&seeker].vehicle_detection);
    assert_eq!(
        w.squads[&seeker].okw_toggle_speed_mult(),
        OKW_TOGGLE_SPEED_MULT
    );
    assert!(
        w.is_squad_visible_to_team(hider, 1),
        "Detection Mode sees 45 m"
    );
    // Out in the open the camouflage drops.
    w.map_mut().cover.cells.fill(0);
    w.step();
    assert!(!w.squads[&hider].stealthed);
}

/// 5. Luchs: camouflage only from Vet 1, after 5.5 s out of combat, at half speed.
#[test]
fn luchs_camouflage_needs_vet_one() {
    let mut w = offline(Faction::Okw, Faction::Soviet);
    let luchs = spawn_roster(&mut w, 0, "panzer_ii_luchs_squad_mp");
    put(&mut w, luchs, -30.0, 70.0);
    quiet(&mut w);
    w.apply_commands(0, &[SimCommand::ToggleVehicleCamo { squad_id: luchs }]);
    assert!(!w.squads[&luchs].vehicle_camo, "refused at Vet 0");
    w.squads.get_mut(&luchs).unwrap().vet_level = 1;
    w.apply_commands(0, &[SimCommand::ToggleVehicleCamo { squad_id: luchs }]);
    assert!(w.squads[&luchs].vehicle_camo);
    assert_eq!(
        w.squads[&luchs].okw_toggle_speed_mult(),
        OKW_TOGGLE_SPEED_MULT
    );
    for _ in 0..(6 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(w.squads[&luchs].stealthed);
}

/// 5. Live archive: the Luchs 2 cm fires its 9-round clip at the 0.25 s aim cadence, then
///    reloads 2.95 s (it used to fire one round every reload).
#[test]
fn luchs_live_autocannon_cadence() {
    let Some(db) = live_db() else {
        return;
    };
    let bp = db.roster_blueprint(roster_unit("panzer_ii_luchs_squad_mp").unwrap());
    let wpn = &bp.weapon;
    assert_eq!(wpn.cooldown_secs, 0.0, "{}", wpn.name);
    assert_eq!(wpn.mag_size, 9);
    assert!((wpn.reload_secs - 2.95).abs() < 0.05);
    assert!(wpn.effective_shot_cycle_secs(20.0, false, 1.0) < 0.5);
    let kubel = db.roster_blueprint(roster_unit("kubelwagen_squad_mp").unwrap());
    assert!(
        kubel.display_name.contains("bel"),
        "live Kubelwagen, not the placeholder"
    );
    assert_eq!(kubel.vet_ranks.len(), 5);
}

/// 5. Panzer Authorization gates the Pz IV J, Jagdpanzer IV, Panther and King Tiger.
#[test]
fn panzer_authorization_gates_okw_armor() {
    let gated = [
        "panzer_iv_ausf_j_battle_group_mp",
        "jagdpanzer_tank_destroyer_squad_mp",
        "panther_ausf_g_squad_mp",
        "king_tiger_squad_mp",
    ];
    for sbps in gated {
        assert_eq!(
            roster_unit_building_tech(sbps),
            Some(BuildingTech::OkwPanzerAuthorization),
            "{sbps}"
        );
    }
    let mut w = offline(Faction::Okw, Faction::Soviet);
    let panther = roster_unit("panther_ausf_g_squad_mp").unwrap();
    let id = w.next_building_id;
    w.next_building_id += 1;
    let kind = panther.building;
    w.buildings.push(PlacedBuilding {
        id,
        owner: 0,
        team: 0,
        kind,
        x: -60.0,
        z: 40.0,
        yaw: 0.0,
        hp: building_max_hp(kind),
        max_hp: building_max_hp(kind),
        fire_cooldown: 0.0,
        build_progress: 1.0,
        build_time_secs: 1.0,
        rally_point: None,
        production_queue: Vec::new(),
    });
    assert!(
        !w.roster_unit_unlocked(0, panther),
        "locked before the research"
    );
    w.players[0]
        .building_techs
        .insert(BuildingTech::OkwPanzerAuthorization);
    assert!(w.roster_unit_unlocked(0, panther));
}

/// 5. The sWS Supply Half-Track trains at the OKW HQ and sets up as a headquarters.
#[test]
fn sws_truck_deploys_into_a_headquarters() {
    let hq = roster_unit("sws_halftrack_squad_mp").unwrap();
    assert_eq!(hq.building, BuildingKind::Hq);
    assert_eq!(hq.faction, Faction::Okw);
    let mut w = offline(Faction::Okw, Faction::Soviet);
    let truck = spawn_roster(&mut w, 0, "sws_halftrack_squad_mp");
    put(&mut w, truck, -55.0, -40.0);
    let mp = w.players[0].resources.manpower;
    w.apply_commands(
        0,
        &[SimCommand::DeploySwsTruck {
            squad_id: truck,
            kind: BuildingKind::Barracks,
        }],
    );
    assert!(
        !w.squads.contains_key(&truck),
        "the truck becomes the building"
    );
    assert!(
        w.players[0].resources.manpower < mp,
        "the building is paid for"
    );
    let b = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Barracks)
        .expect("headquarters placed");
    assert!(b.build_progress < 1.0);
    let (bid, secs) = (b.id, b.build_time_secs);
    for _ in 0..((secs + 2.0) * SIM_TICK_HZ as f32) as u32 {
        w.step();
    }
    let b = w.buildings.iter().find(|b| b.id == bid).unwrap();
    assert!(b.is_complete(), "set up after {secs} s");
    // A second truck cannot set up the same headquarters twice.
    let truck2 = spawn_roster(&mut w, 0, "sws_halftrack_squad_mp");
    put(&mut w, truck2, -55.0, 40.0);
    w.apply_commands(
        0,
        &[SimCommand::DeploySwsTruck {
            squad_id: truck2,
            kind: BuildingKind::Barracks,
        }],
    );
    assert!(w.squads.contains_key(&truck2));
}

/// 5. Sturmpioneers: barbed wire by default; S-mine field, flak (bunker) and tank traps only
///    with Heavy Fortifications; never sandbags.
#[test]
fn sturmpioneer_build_menu_follows_the_archive() {
    use FieldDefenseKind as K;
    let base = |k| FieldDefenseKind::can_build(Faction::Okw, SquadRole::Pioneer, None, k);
    assert!(base(K::BarbedWire));
    for k in [
        K::LandMine,
        K::Bunker,
        K::TankTrap,
        K::Sandbags,
        K::SlitTrench,
    ] {
        assert!(!base(k), "{k:?} is gated");
    }
    // Milestone 53 (BUG-091): Heavy Fortifications opens retail rows (S-mine field, flak
    // emplacement, tank traps) once bought, not field tiles for a commander that offers it.
    let lgf = Some(CommanderId::LuftwaffeGround);
    for k in [K::LandMine, K::Bunker, K::TankTrap] {
        assert!(
            !FieldDefenseKind::can_build(Faction::Okw, SquadRole::Pioneer, lgf, k),
            "{k:?}"
        );
    }
    assert!(!FieldDefenseKind::can_build(
        Faction::Okw,
        SquadRole::Pioneer,
        lgf,
        K::Sandbags
    ));
    let so = Some(CommanderId::SpecialOperations);
    assert!(!FieldDefenseKind::can_build(
        Faction::Okw,
        SquadRole::Pioneer,
        so,
        K::LandMine
    ));

    // In the world, the order is refused until a fortification passive is bought.
    let mut w = offline(Faction::Okw, Faction::Soviet);
    let pio = w
        .squads
        .values()
        .find(|s| s.owner == 0 && s.role == SquadRole::Pioneer)
        .unwrap()
        .id;
    let defs = w.field_defenses.len();
    let (x, z) = (w.squads[&pio].x + 6.0, w.squads[&pio].z);
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: pio,
            kind: K::LandMine,
            x,
            z,
            yaw: 0.0,
        }],
    );
    assert_eq!(w.field_defenses.len(), defs, "no S-mines by default");
    let row = crate::doctrine_table::RETAIL_DOCTRINE_ABILITIES
        .iter()
        .find(|r| r.upgrade == "heavy_fortifications")
        .unwrap();
    w.players[0]
        .doctrine_unlocks
        .insert(row.rgd_path.to_string());
    w.apply_commands(
        0,
        &[SimCommand::BuildFieldDefense {
            squad_id: pio,
            kind: K::SMineField,
            x,
            z,
            yaw: 0.0,
        }],
    );
    assert_eq!(
        w.field_defenses.len(),
        defs + 1,
        "Heavy Fortifications opens the S-mine field"
    );
}

/// 6. A building's rally point is set through `SetBuildingRally`.
#[test]
fn set_building_rally_moves_the_rally_point() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
        .unwrap()
        .id;
    w.apply_commands(
        0,
        &[SimCommand::SetBuildingRally {
            building_id: hq,
            x: -40.0,
            z: 12.0,
        }],
    );
    let b = w.buildings.iter().find(|b| b.id == hq).unwrap();
    assert_eq!(b.rally_point, Some((-40.0, 12.0)));
    // Not for the other player's building.
    w.apply_commands(
        1,
        &[SimCommand::SetBuildingRally {
            building_id: hq,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert_eq!(
        w.buildings.iter().find(|b| b.id == hq).unwrap().rally_point,
        Some((-40.0, 12.0))
    );
}

fn house(w: &mut SimWorld, id: u32, x: f32, z: f32, r: f32) {
    w.world_buildings.push(WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: r,
        hp: WORLD_BUILDING_HP,
        max_hp: WORLD_BUILDING_MAX_HP,
        occupant: None,
        destroyed: false,
        num_slots: 6,
        num_squad_slots: 1,
        percent_unload_on_death: 0.0,
        ..Default::default()
    });
}

/// 6. Vehicles never drive through a map house.
#[test]
fn vehicles_go_around_map_buildings() {
    let mut w = offline(Faction::Okw, Faction::Soviet);
    house(&mut w, 9101, 30.0, -40.0, 6.0);
    let kubel = spawn_roster(&mut w, 0, "kubelwagen_squad_mp");
    put(&mut w, kubel, 30.0, -70.0);
    quiet(&mut w);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: kubel,
            x: 30.0,
            z: -10.0,
            facing: None,
        }],
    );
    let mut closest = f32::MAX;
    for _ in 0..(40 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&kubel];
        closest = closest.min(dist_sq(sq.x, sq.z, 30.0, -40.0).sqrt());
    }
    let sq = &w.squads[&kubel];
    assert!(
        closest >= 6.0 * WORLD_BUILDING_VEHICLE_BLOCK_FRAC - 0.3,
        "drove {closest:.2} m from the centre"
    );
    assert!(
        dist_sq(sq.x, sq.z, 30.0, -10.0) < 6.0 * 6.0,
        "still arrives ({}, {})",
        sq.x,
        sq.z
    );
}

/// 6. Infantry step out of a moving light vehicle's lane (friend or foe).
#[test]
fn infantry_sidestep_a_moving_light_vehicle() {
    let mut w = offline(Faction::Okw, Faction::Soviet);
    let kubel = spawn_roster(&mut w, 0, "kubelwagen_squad_mp");
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, kubel, 40.0, -40.0);
    put(&mut w, inf, 40.0, -10.0);
    quiet(&mut w);
    w.squads.get_mut(&kubel).unwrap().facing_yaw = 0.0;
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: kubel,
            x: 40.0,
            z: 30.0,
            facing: None,
        }],
    );
    let models = w.squads[&inf].models;
    // Milestone 85 (BUG-586): the men do, each for himself, not the squad as one block.
    let home = movement::infantry_gait_tests::men(&w, inf);
    let mut aside = 0.0f32;
    for _ in 0..(12 * SIM_TICK_HZ) {
        w.step();
        let hull = w.m85_hull_of(&w.squads[&kubel]);
        for (man, place) in movement::infantry_gait_tests::men(&w, inf).into_iter().zip(&home) {
            assert!(!hull.clips(man.0, man.1, 0.3), "run into at {man:?}");
            aside = aside.max(movement::infantry_gait_tests::gap(man, *place));
        }
    }
    assert!((0.5..3.0).contains(&aside), "stepped {aside:.2} m aside");
    assert_eq!((w.squads[&inf].x, w.squads[&inf].z), (40.0, -10.0));
    assert_eq!(w.squads[&inf].models, models);
}

/// 6. A retreat that makes under 1.5 m of progress in 35 s is cancelled.
#[test]
fn stuck_retreat_cancels_after_35_seconds() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, 30.0, -60.0);
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: inf }]);
    assert!(w.squads[&inf].retreating);
    let pin = |w: &mut SimWorld| {
        let sq = w.squads.get_mut(&inf).unwrap();
        sq.x = 30.0;
        sq.z = -60.0;
    };
    for _ in 0..((RETREAT_STUCK_SECS - 1.0) * SIM_TICK_HZ as f32) as u32 {
        w.step();
        pin(&mut w);
    }
    assert!(w.squads[&inf].retreating, "still trying at 34 s");
    // Milestone 71: after 5 s it was squeezed past its obstacle once, which is progress; the
    // pin put it back, and the 35 s run from there.
    for _ in 0..(8 * SIM_TICK_HZ) {
        w.step();
        pin(&mut w);
    }
    let sq = &w.squads[&inf];
    assert!(!sq.retreating, "cancelled");
    assert!(sq.waypoints.is_empty() && sq.target_pos.is_none());

    // A retreat that keeps moving is never cancelled.
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, 60.0, -100.0);
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: inf }]);
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(
        w.squads
            .get(&inf)
            .is_some_and(|s| s.retreating || s.retreat_stuck_secs == 0.0)
    );
}

/// 6. Leaving a house: a door (Milestone 31), else the next open spot on growing rings.
#[test]
fn ungarrison_finds_an_open_exit() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    let (bx, bz, r) = (-20.0, -50.0, 5.0);
    house(&mut w, 9201, bx, bz, r);
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, bx, bz + r + 1.0);
    // Wall off the south and its sides.
    for k in -3..=3 {
        w.nav.set_obstacle_disc(
            bx + k as f32 * 2.0,
            bz + r + WORLD_BUILDING_EXIT_PAD,
            2.5,
            true,
        );
    }
    w.apply_commands(
        0,
        &[SimCommand::Garrison {
            squad_id: inf,
            building_id: 9201,
        }],
    );
    assert_eq!(w.squads[&inf].garrisoned_in, Some(9201));
    w.apply_commands(0, &[SimCommand::Ungarrison { squad_id: inf }]);
    let sq = &w.squads[&inf];
    assert!(sq.garrisoned_in.is_none());
    assert!(
        !w.nav.is_blocked_world(sq.x, sq.z),
        "exit at ({}, {}) is open",
        sq.x,
        sq.z
    );
    let d = dist_sq(sq.x, sq.z, bx, bz).sqrt();
    let wb = w.world_buildings.iter().find(|b| b.id == 9201).unwrap();
    assert!(
        !wb.footprint_contains(sq.x, sq.z, 0.0),
        "outside the walls ({d})"
    );
    assert!(d <= r + WORLD_BUILDING_EXIT_PAD + 8.0 * 1.5, "{d}");
}

/// 6. Off-map arrivals use open, rubble-free edge ground connected to the HQ.
#[test]
fn offmap_entry_point_is_open_and_reachable() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let plain = w.offmap_entry_point(0);
    assert!(
        plain.0 < hx,
        "west edge behind the HQ ({}, {})",
        plain.0,
        plain.1
    );
    // Rubble on the nearest edge point moves the entry along the edge.
    w.add_building_rubble(plain.0, plain.1, 0.0, 3.0, None, false, None);
    let moved = w.offmap_entry_point(0);
    assert!(!w.point_on_rubble(moved.0, moved.1));
    assert!(dist_sq(moved.0, moved.1, plain.0, plain.1) > 3.0 * 3.0);
    assert!((moved.0 - plain.0).abs() < 0.01, "same edge");
    // A wall between the HQ and the west edge: that edge is unreachable, use another.
    let mut z = -130.0;
    while z <= 130.0 {
        w.nav.set_obstacle_disc(hx - 25.0, z, 2.5, true);
        z += 2.0;
    }
    let walled = w.offmap_entry_point(0);
    assert!(
        walled.0 > hx - 25.0,
        "entry ({}, {}) is on the HQ's side of the wall",
        walled.0,
        walled.1
    );
    assert!(!w.nav.is_blocked_world(walled.0, walled.1));
    assert!(w.nav.reach_from(hx, hz).contains(walled.0, walled.1));
}

/// 6. Every capture-point flag is a 1 m solid pole with no cover.
#[test]
fn capture_flag_is_solid_and_coverless() {
    let mut map = gameplay_tests::test_map(false);
    map.cover.cells.fill(2);
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 19,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    let (px, pz) = victory_point(&w);
    assert_eq!(w.cover_at(px, pz), CoverLevel::Open);
    assert_eq!(w.cover_at(px + 4.0, pz + 4.0), CoverLevel::Heavy);
    assert!(
        w.structure_footprints()
            .contains(&(px, pz, CAPTURE_FLAG_OBSTACLE_M))
    );
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, inf, px, pz - 15.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: inf,
            x: px,
            z: pz,
            facing: None,
        }],
    );
    for _ in 0..(15 * SIM_TICK_HZ) {
        w.step();
    }
    let sq = &w.squads[&inf];
    assert!(
        dist_sq(sq.x, sq.z, px, pz) >= CAPTURE_FLAG_OBSTACLE_M * CAPTURE_FLAG_OBSTACLE_M - 0.01
    );
}

/// 6. Off-map strikes refuse fog and HQ sectors; drops refuse fog and the enemy HQ sector.
#[test]
fn offmap_abilities_refuse_fog_and_base_sectors() {
    let mut w = offline(Faction::Soviet, Faction::Wehrmacht);
    w.players[0].commander = Some(CommanderId::ShockRifle);
    w.players[0].command_points = 20;
    let k = CommanderAbilityKind::IncendiaryBarrage;
    let (ex, ez) = (w.players[1].hq_x, w.players[1].hq_z);
    assert_eq!(
        w.commander_ability_target_block(0, k, 10.0, -60.0),
        Some(DoctrineTargetBlock::FogOfWar)
    );
    let mun = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::UseCommanderAbility {
            ability: k,
            x: 10.0,
            z: -60.0,
        }],
    );
    assert_eq!(
        w.players[0].resources.munitions, mun,
        "nothing paid into fog"
    );
    assert!(
        w.tickers
            .iter()
            .any(|t| t.text == DoctrineTargetBlock::FogOfWar.ticker_text())
    );
    // Seen, but inside the enemy (or own) base sector.
    w.recon_reveals.push(ReconReveal {
        team: 0,
        x: ex,
        z: ez,
        radius: 30.0,
        remaining_secs: 1.0e6,
    });
    assert_eq!(
        w.commander_ability_target_block(0, k, ex + 5.0, ez),
        Some(DoctrineTargetBlock::BaseSector)
    );
    let (ox, oz) = (w.players[0].hq_x, w.players[0].hq_z);
    assert_eq!(
        w.commander_ability_target_block(0, k, ox + 5.0, oz),
        Some(DoctrineTargetBlock::BaseSector)
    );
    // Seen open ground: cast.
    w.recon_reveals.push(ReconReveal {
        team: 0,
        x: 10.0,
        z: -60.0,
        radius: 30.0,
        remaining_secs: 1.0e6,
    });
    assert_eq!(w.commander_ability_target_block(0, k, 10.0, -60.0), None);
    w.apply_commands(
        0,
        &[SimCommand::UseCommanderAbility {
            ability: k,
            x: 10.0,
            z: -60.0,
        }],
    );
    assert!(
        w.players[0].resources.munitions < mun,
        "cast on visible open ground"
    );
    // Drops: own base allowed, enemy base refused.
    let drop = CommanderAbilityKind::SupplyDrop;
    assert_eq!(
        w.commander_ability_target_block(0, drop, ox + 5.0, oz),
        None
    );
    assert_eq!(
        w.commander_ability_target_block(0, drop, ex + 5.0, ez),
        Some(DoctrineTargetBlock::BaseSector)
    );
    // Self-targeted or non-off-map abilities are never refused.
    assert_eq!(
        w.commander_ability_target_block(0, CommanderAbilityKind::CallInGuards, 10.0, 90.0),
        None
    );
}

/// Pz2 explosion root cause: the base MG bunker's penetration follows the archive's
/// `bunker_vickers_hmg_mp` (1.9 / 1.6 / 1.3), not a flat 2.0, against light armor.
#[test]
fn base_bunker_mg_penetration_is_retail() {
    assert!((base_bunker_mg_penetration(5.0) - 1.9).abs() < 1e-4);
    assert!((base_bunker_mg_penetration(25.0) - 1.6).abs() < 1e-4);
    assert!((base_bunker_mg_penetration(60.0) - 1.3).abs() < 1e-4);
    let mut prev = f32::MAX;
    for d in 0..60 {
        let p = base_bunker_mg_penetration(d as f32);
        assert!(p <= prev + 1e-6);
        prev = p;
    }
}
