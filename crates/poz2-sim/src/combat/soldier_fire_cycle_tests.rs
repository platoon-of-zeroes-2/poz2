//! Milestone 52: JD's playtest fixes (BUG-073, BUG-075, BUG-077, BUG-079).
use poz2_map::portable_math::PortableMath;
use crate::*;
use crate::combat::soldier_fire_cycles::ShotShooter;

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 5252,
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
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.target_pos = None;
    sq.waypoints.clear();
    sq.cur_speed = 0.0;
}

/// A still squad of `role` for player `pid` at `(x, z)`, facing +z.
fn squad(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawned");
    put(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.facing_yaw = 0.0;
    sq.turret_yaw = 0.0;
    sq.desired_facing = None;
    id
}

/// A squad that never shoots back.
fn dummy(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = squad(w, pid, role, x, z);
    w.squads.get_mut(&id).unwrap().hold_fire = true;
    id
}

/// Cut squad `id` down to its first `n` men.
fn keep_men(w: &mut SimWorld, id: SquadId, n: usize) {
    let sq = w.squads.get_mut(&id).unwrap();
    sq.models = n as u32;
    sq.model_hps.truncate(n);
    sq.model_origins.truncate(n);
    sq.slot_offsets.truncate(n);
    sq.slot_goal_offsets.truncate(n);
}

// ---- 1. Every soldier on his own firing clock (BUG-075) ------------------------------------

/// Each soldier of a rifle squad fires on his own aim, cooldown and reload clock: they open
/// staggered, their rhythms drift apart, and every burst is its own shot from where that
/// soldier stands, named in `last_shot_shooters`.
#[test]
fn soldiers_fire_on_their_own_clocks_not_in_lockstep() {
    for (f, foe_f) in [
        (Faction::Wehrmacht, Faction::Soviet),
        (Faction::Soviet, Faction::Wehrmacht),
        (Faction::UsForces, Faction::Okw),
        (Faction::British, Faction::Wehrmacht),
        (Faction::Okw, Faction::UsForces),
    ] {
        let mut w = world(f, foe_f);
        let a = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, -60.0);
        let b = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, -38.0);
        let saved = w.squads[&b].clone();
        let models = w.squads[&a].models as usize;
        assert!(models >= 3, "{f:?}");
        let mut first: Vec<Option<u64>> = vec![None; models];
        let mut fired = vec![0u32; models];
        let (mut ticks_with_fire, mut all_together) = (0u32, 0u32);
        for _ in 0..(40 * SIM_TICK_HZ) {
            w.step();
            w.squads.insert(b, saved.clone());
            let mine: Vec<ShotShooter> = w
                .last_shot_shooters
                .iter()
                .filter(|s| s.squad_id == a)
                .copied()
                .collect();
            if mine.is_empty() {
                continue;
            }
            ticks_with_fire += 1;
            if mine.len() == models {
                all_together += 1;
            }
            let sq = &w.squads[&a];
            let mut froms: Vec<(f32, f32)> = Vec::new();
            for s in &mine {
                let m = s.model_index as usize;
                assert!(m < models, "{f:?} model {m}");
                assert_eq!(s.slot, None, "{f:?}: the rifle, not a slot weapon");
                fired[m] += 1;
                first[m].get_or_insert(w.tick);
                let shot = &w.last_shots[s.shot_index];
                assert_eq!(shot.team, 0);
                let (ox, oz) = sq.slot_offsets[m];
                let gap = dist_sq(shot.from.0, shot.from.1, sq.x + ox, sq.z + oz).sqrt();
                assert!(
                    gap < 0.5,
                    "{f:?}: soldier {m}'s shot leaves from where he stands ({gap:.2} m off)"
                );
                assert!(
                    froms
                        .iter()
                        .all(|p| dist_sq(p.0, p.1, shot.from.0, shot.from.1) > 0.04),
                    "{f:?}: two soldiers' shots share a muzzle"
                );
                froms.push(shot.from);
            }
        }
        assert!(
            fired.iter().all(|&n| n >= 4),
            "{f:?}: every soldier fires ({fired:?})"
        );
        let mut starts: Vec<u64> = first.iter().map(|t| t.unwrap()).collect();
        starts.sort_unstable();
        starts.dedup();
        assert!(
            starts.len() >= models - 1,
            "{f:?}: the soldiers open fire staggered ({first:?})"
        );
        let volleys: u32 = fired.iter().sum();
        assert!(
            ticks_with_fire as f32 >= volleys as f32 * 0.6,
            "{f:?}: {volleys} bursts land on only {ticks_with_fire} ticks"
        );
        assert!(
            all_together * 10 <= ticks_with_fire,
            "{f:?}: the whole squad fired together on {all_together} of {ticks_with_fire} firing ticks"
        );
    }
}

/// Bursts of one soldier of squad `id`'s weapon over `secs` against an undying target.
fn bursts_per_soldier(f: Faction, foe_f: Faction, men: Option<usize>, secs: u32, dist: f32) -> f64 {
    let mut w = world(f, foe_f);
    let a = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, -60.0);
    if let Some(n) = men {
        keep_men(&mut w, a, n);
    }
    let b = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, -60.0 + dist);
    let saved = w.squads[&b].clone();
    let models = w.squads[&a].models as f64;
    let mut bursts = 0usize;
    for _ in 0..(secs * SIM_TICK_HZ) {
        w.step();
        w.squads.insert(b, saved.clone());
        let s = &w.squads[&a];
        assert_eq!(s.models as f64, models, "nobody dies");
        bursts += w.last_shots.iter().filter(|s| s.team == 0).count();
    }
    bursts as f64 / models
}

/// Staggered, jittered per-soldier clocks keep the squad's damage output: over ten
/// minutes each soldier of a full squad fires as many bursts as a lone soldier on the old
/// squad-wide clock (within 2%).
#[test]
fn per_soldier_fire_keeps_the_squads_fire_rate() {
    for (f, foe_f, dist) in [
        (Faction::Wehrmacht, Faction::Soviet, 22.0),
        (Faction::Soviet, Faction::Wehrmacht, 30.0),
        (Faction::UsForces, Faction::Okw, 12.0),
        (Faction::British, Faction::Wehrmacht, 26.0),
    ] {
        let lone = bursts_per_soldier(f, foe_f, Some(1), 600, dist);
        let squad = bursts_per_soldier(f, foe_f, None, 600, dist);
        let drift = squad / lone - 1.0;
        assert!(lone > 60.0, "{f:?}: the lone soldier keeps firing ({lone})");
        assert!(
            drift.abs() < 0.02,
            "{f:?}: {squad:.1} bursts per soldier vs {lone:.1} alone ({:+.2}%)",
            drift * 100.0
        );
    }
}

/// The per-soldier clocks are part of the deterministic state: two runs agree tick for
/// tick, and a snapshot taken mid-fight resumes into the same fight.
#[test]
fn per_soldier_fire_is_deterministic_and_survives_snapshots() {
    let setup = || {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let a = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, -60.0);
        let b = squad(&mut w, 1, SquadRole::LineInfantry, 0.0, -36.0);
        (w, a, b)
    };
    let (mut x, a, _) = setup();
    let (mut y, _, _) = setup();
    for _ in 0..(10 * SIM_TICK_HZ) {
        x.step();
        y.step();
        assert_eq!(x.state_hash(), y.state_hash());
        assert_eq!(x.last_shot_shooters, y.last_shot_shooters);
    }
    assert!(!x.m52.fire.is_empty(), "the clocks are live mid-fight");
    let mut z = SimWorld::from_snapshot_bytes(&x.snapshot_bytes().unwrap()).unwrap();
    assert_eq!(z.state_hash(), x.state_hash());
    let mut seen = 0;
    for _ in 0..(10 * SIM_TICK_HZ) {
        x.step();
        z.step();
        assert_eq!(z.state_hash(), x.state_hash());
        assert_eq!(z.last_shot_shooters, x.last_shot_shooters);
        seen += x
            .last_shot_shooters
            .iter()
            .filter(|s| s.squad_id == a)
            .count();
    }
    assert!(seen > 0);
    // The clocks feed the hash: a nudged clock is a different state.
    let h = x.state_hash();
    if let Some(c) = x.m52.fire.values_mut().next() {
        c.cooldowns[0] += 0.125;
    }
    assert_ne!(x.state_hash(), h);
}

/// The cycle spread is the retail `min..max` half range, applied symmetrically.
#[test]
fn cycle_jitter_spans_the_retail_min_max_range_and_averages_zero() {
    let mut wpn = ArmyStatsDb::defaults()
        .get_for_faction(Faction::Wehrmacht, SquadRole::LineInfantry)
        .weapon
        .clone();
    wpn.aim_time_spread_secs = 0.25;
    wpn.cooldown_spread_secs = 0.5;
    wpn.burst_duration_spread_secs = 0.0;
    wpn.reload_spread_secs = 0.4;
    let j = |w: &WeaponStats, u: f32, reload: bool| {
        w.cycle_jitter_secs(20.0, false, 1.0, 1.0, reload, [u; 3])
    };
    assert!(
        j(&wpn, 0.5, false).abs() < 1e-6 && j(&wpn, 0.5, true).abs() < 1e-6,
        "the middle draw is the mean"
    );
    assert!(
        (j(&wpn, 1.0, false) + j(&wpn, 0.0, false)).abs() < 1e-5,
        "symmetric about the mean"
    );
    assert!(j(&wpn, 1.0, false) > 0.0 && j(&wpn, 1.0, true) > 0.0);
    let double = WeaponStats {
        aim_time_spread_secs: 0.5,
        cooldown_spread_secs: 1.0,
        reload_spread_secs: 0.8,
        ..wpn.clone()
    };
    for reload in [false, true] {
        assert!(
            (j(&double, 0.9, reload) - 2.0 * j(&wpn, 0.9, reload)).abs() < 1e-4,
            "linear in the spread"
        );
    }
    let none = WeaponStats {
        aim_time_spread_secs: 0.0,
        cooldown_spread_secs: 0.0,
        reload_spread_secs: 0.0,
        ..wpn.clone()
    };
    assert_eq!(
        none.cycle_jitter_secs(20.0, false, 1.0, 1.0, false, [1.0; 3]),
        0.0
    );
}

/// Live archive: the spreads are the retail `weapon_bag` min..max half ranges.
#[test]
fn live_weapon_spreads_match_the_retail_min_max() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let half = |r: &poz2_rgd::RgdFile, p: &[&str]| -> f32 {
        let mut mn = p.to_vec();
        mn.push("min");
        let mut mx = p.to_vec();
        mx.push("max");
        let a = r
            .root
            .get_path(&mn)
            .and_then(poz2_rgd::RgdValue::as_f32)
            .unwrap_or(0.0);
        let b = r
            .root
            .get_path(&mx)
            .and_then(poz2_rgd::RgdValue::as_f32)
            .unwrap_or(a);
        ((b - a) * 0.5).max(0.0)
    };
    let mut checked = 0;
    for f in Faction::all() {
        for role in [
            SquadRole::LineInfantry,
            SquadRole::Pioneer,
            SquadRole::EliteInfantry,
        ] {
            let wpn = &l.db.get_for_faction(f, role).weapon;
            let Some(path) = l.weapons.get(&wpn.weapon_stem.to_ascii_lowercase()) else {
                continue;
            };
            let r = l.rgd(path);
            let ctx = format!("{f:?} {role:?} {}", wpn.weapon_stem);
            assert!(
                (wpn.cooldown_spread_secs - half(&r, &["weapon_bag", "cooldown", "duration"]))
                    .abs()
                    < 1e-4,
                "{ctx}"
            );
            assert!(
                (wpn.reload_spread_secs - half(&r, &["weapon_bag", "reload", "duration"])).abs()
                    < 1e-4,
                "{ctx}"
            );
            assert!(
                (wpn.aim_time_spread_secs - half(&r, &["weapon_bag", "aim", "fire_aim_time"]))
                    .abs()
                    < 1e-4,
                "{ctx}"
            );
            checked += 1;
        }
    }
    assert!(checked >= 10, "{checked} weapons checked");
}

// ---- 2. Nothing fires into the fog (BUG-075 audit) ------------------------------------------

/// Whether `shooter` hurts or fires at `foe` within `secs` (shots leaving from beside it,
/// shells in the air or blasts).
fn engages(
    w: &mut SimWorld,
    shooter: (f32, f32),
    team: TeamId,
    foe: SquadId,
    secs: f32,
) -> Option<f32> {
    let hp0 = w.squads[&foe].total_hp();
    for t in 0..(secs * SIM_TICK_HZ as f32) as u32 {
        w.step();
        let shot = w.last_shots.iter().any(|s| {
            s.team == team && dist_sq(s.from.0, s.from.1, shooter.0, shooter.1) < 8.0 * 8.0
        });
        let shell = !w.grenades.is_empty() || !w.explosions.is_empty();
        let hurt = w.squads.get(&foe).is_none_or(|f| f.total_hp() < hp0 - 0.01);
        if shot || shell || hurt {
            return Some(t as f32 / SIM_TICK_HZ as f32);
        }
    }
    None
}

/// Shooters whose weapons outrange their sight hold fire on an unspotted enemy inside their
/// range, and open up as soon as a friendly spotter reveals it.
#[test]
fn long_range_units_never_fire_at_unspotted_enemies_and_engage_once_spotted() {
    // (army, shooter, target role, range from shooter, sight override)
    #[allow(
        clippy::type_complexity,
        reason = "local snapshot tuple, used only in this function"
    )]
    let cases: [(Faction, SquadRole, SquadRole, f32, Option<f32>, &str); 7] = [
        (
            Faction::Soviet,
            SquadRole::Sniper,
            SquadRole::LineInfantry,
            49.0,
            None,
            "sniper",
        ),
        (
            Faction::Wehrmacht,
            SquadRole::AtGun,
            SquadRole::LightTank,
            50.0,
            None,
            "Pak 40",
        ),
        (
            Faction::Wehrmacht,
            SquadRole::TankDestroyer,
            SquadRole::LightTank,
            49.0,
            None,
            "Panther",
        ),
        (
            Faction::UsForces,
            SquadRole::TankDestroyer,
            SquadRole::LightTank,
            54.0,
            None,
            "M36",
        ),
        (
            Faction::Soviet,
            SquadRole::MachineGun,
            SquadRole::LineInfantry,
            42.0,
            None,
            "Maxim",
        ),
        (
            Faction::Wehrmacht,
            SquadRole::Mortar,
            SquadRole::LineInfantry,
            62.0,
            None,
            "mortar",
        ),
        (
            Faction::British,
            SquadRole::LineInfantry,
            SquadRole::LineInfantry,
            30.0,
            Some(20.0),
            "Tommies",
        ),
    ];
    for (f, role, target_role, d, sight, name) in cases {
        let foe_f = if f == Faction::Soviet {
            Faction::Wehrmacht
        } else {
            Faction::Soviet
        };
        let mut w = world(f, foe_f);
        let s = squad(&mut w, 0, role, 0.0, -60.0);
        if let Some(r) = sight {
            w.squads.get_mut(&s).unwrap().vision_radius = r;
        }
        let foe = dummy(&mut w, 1, target_role, 0.0, -60.0 + d);
        assert!(
            d <= w.squads[&s].weapon.range_far,
            "{name}: the target is in range"
        );
        assert!(
            !w.is_squad_visible_to_team(foe, 0),
            "{name}: the target starts in the fog"
        );
        assert_eq!(
            engages(&mut w, (0.0, -60.0), 0, foe, 12.0),
            None,
            "{name} fired into the fog"
        );
        // A spotter walks up: the shooter opens fire at once.
        let spotter = dummy(&mut w, 0, SquadRole::Pioneer, 8.0, -60.0 + d - 14.0);
        assert!(
            w.is_squad_visible_to_team(foe, 0),
            "{name}: the spotter reveals it"
        );
        let t = engages(&mut w, (0.0, -60.0), 0, foe, 12.0);
        assert!(
            t.is_some_and(|t| t <= 10.0),
            "{name} engages once spotted ({t:?})"
        );
        // Spotter gone (and the shooter's own muzzle flash aside): no more new engagements.
        w.squads.remove(&spotter);
        let _ = w.squads.get_mut(&foe).map(|f| f.firing_reveal_ticks = 0);
    }
}

/// A base bunker's machine gun fires only at what its team sees.
#[test]
fn base_bunker_waits_for_sight() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let (bx, bz, byaw) = w
        .buildings
        .iter()
        .find(|b| b.team == 0 && b.kind == BuildingKind::BaseBunker)
        .map(|b| (b.x, b.z, b.yaw))
        .expect("team 0 has a base bunker");
    // Straight out of its arc, inside its 42 m reach, past the base buildings' sight.
    let mut spot = None;
    for d in [41.0f32, 40.0, 39.0, 38.0] {
        for da in [0.0f32, 0.3, -0.3, 0.6, -0.6, 0.9, -0.9] {
            let (x, z) = (bx + (byaw + da).psin() * d, bz + (byaw + da).pcos() * d);
            let id = dummy(&mut w, 1, SquadRole::LineInfantry, x, z);
            let hidden = !w.is_squad_visible_to_team(id, 0);
            w.squads.remove(&id);
            if hidden && x.abs() < 120.0 && z.abs() < 120.0 {
                spot = Some((x, z));
                break;
            }
        }
        if spot.is_some() {
            break;
        }
    }
    let (x, z) = spot.expect("a fogged spot inside the bunker's reach");
    let foe = dummy(&mut w, 1, SquadRole::LineInfantry, x, z);
    assert_eq!(
        engages(&mut w, (bx, bz), 0, foe, 6.0),
        None,
        "the bunker fired into the fog"
    );
    let (dx, dz) = ((bx - x) / 41.0, (bz - z) / 41.0);
    dummy(&mut w, 0, SquadRole::Pioneer, x + dx * 12.0, z + dz * 12.0);
    assert!(w.is_squad_visible_to_team(foe, 0));
    assert!(
        engages(&mut w, (bx, bz), 0, foe, 6.0).is_some(),
        "the bunker opens up once it sees"
    );
}

/// A built mortar pit (and every other emplacement that picks its own target) waits for a
/// spotter too.
#[test]
fn mortar_pit_waits_for_a_spotter() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let id = w.next_defense_id;
    w.next_defense_id += 1;
    w.field_defenses.push(FieldDefense {
        id,
        owner: 0,
        team: 0,
        faction: Faction::Soviet,
        kind: FieldDefenseKind::MortarPit,
        x: 0.0,
        z: -60.0,
        yaw: 0.0,
        hp: 600.0,
        max_hp: 600.0,
        build_progress: 1.0,
        build_time_secs: 0.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    });
    let foe = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, 0.0);
    assert!(!w.is_squad_visible_to_team(foe, 0));
    assert_eq!(
        engages(&mut w, (0.0, -60.0), 0, foe, 8.0),
        None,
        "the pit shelled the fog"
    );
    dummy(&mut w, 0, SquadRole::Pioneer, 6.0, -14.0);
    assert!(
        engages(&mut w, (0.0, -60.0), 0, foe, 8.0).is_some(),
        "the pit fires once it sees"
    );
}

/// Attack-ground is the one order that fires blind on purpose.
#[test]
fn attack_ground_still_fires_into_the_fog() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let mortar = squad(&mut w, 0, SquadRole::Mortar, 0.0, -60.0);
    let foe = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, 0.0);
    assert!(!w.is_squad_visible_to_team(foe, 0));
    w.apply_commands(
        0,
        &[SimCommand::AttackGround {
            squad_id: mortar,
            x: 0.0,
            z: 0.0,
        }],
    );
    assert!(
        engages(&mut w, (0.0, -60.0), 0, foe, 15.0).is_some(),
        "the barrage goes out"
    );
}

/// An attack order on a squad that slips into the fog walks to where it was last seen and
/// does not shoot at it blind.
#[test]
fn attack_order_chases_the_last_known_spot_without_blind_fire() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let rifles = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, -60.0);
    let foe = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, -32.0);
    w.apply_commands(
        0,
        &[SimCommand::AttackSquad {
            squad_id: rifles,
            target_id: foe,
        }],
    );
    for _ in 0..SIM_TICK_HZ {
        w.step();
    }
    // The foe slips away into the fog.
    put(&mut w, foe, 30.0, 30.0);
    w.squads.get_mut(&foe).unwrap().firing_reveal_ticks = 0;
    let last_known = (0.0f32, -32.0f32);
    assert!(!w.is_squad_visible_to_team(foe, 0));
    let hp0 = w.squads[&foe].total_hp();
    let d0 = {
        let s = &w.squads[&rifles];
        dist_sq(s.x, s.z, last_known.0, last_known.1).sqrt()
    };
    let mut shots_at_foe = 0;
    for _ in 0..(6 * SIM_TICK_HZ) {
        w.step();
        shots_at_foe += w
            .last_shots
            .iter()
            .filter(|s| s.team == 0 && dist_sq(s.to.0, s.to.1, 30.0, 30.0) < 25.0)
            .count();
        if !w.is_squad_visible_to_team(foe, 0) {
            assert!(w.squads[&foe].total_hp() >= hp0 - 0.01, "no blind hits");
        }
    }
    assert_eq!(shots_at_foe, 0, "no blind fire");
    let s = &w.squads[&rifles];
    let d1 = dist_sq(s.x, s.z, last_known.0, last_known.1).sqrt();
    assert!(
        d1 < d0 - 4.0 || d1 < 3.0,
        "the rifles head for the last-known spot ({d0:.1} -> {d1:.1} m)"
    );
}

/// BUG-604: nor does an order given when he is out of sight already start on the way to where he
/// really is.
#[test]
fn bug604_an_attack_order_starts_for_the_last_known_spot() {
    let mut w = world(Faction::UsForces, Faction::Wehrmacht);
    let rifles = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, -60.0);
    let foe = dummy(&mut w, 1, SquadRole::LineInfantry, 0.0, -32.0);
    for _ in 0..SIM_TICK_HZ {
        w.step();
    }
    put(&mut w, foe, 60.0, 30.0);
    w.squads.get_mut(&foe).unwrap().firing_reveal_ticks = 0;
    assert!(!w.is_squad_visible_to_team(foe, 0));
    let order = SimCommand::AttackSquad {
        squad_id: rifles,
        target_id: foe,
    };
    w.apply_commands(0, &[order]);
    let (x, z) = *w.squads[&rifles].waypoints.last().expect("on their way");
    assert!(dist_sq(x, z, 0.0, -32.0) < 9.0, "to ({x}, {z})");
}

// ---- 3. Wire is built from beside each segment (BUG-073) -----------------------------------

/// Engineers walk up to each wire segment of a dragged line and build it from beside it:
/// no progress ticks while they are still walking or standing by the previous segment.
#[test]
fn engineers_build_each_wire_segment_from_beside_it() {
    for f in [
        Faction::Wehrmacht,
        Faction::Soviet,
        Faction::UsForces,
        Faction::Okw,
    ] {
        let mut w = world(f, Faction::Soviet);
        w.players[0].doctrine_passive.fortifications = true;
        let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
        put(&mut w, eng, 8.0, -36.0);
        let before = w.next_defense_id;
        let cmds: Vec<SimCommand> = (0..4)
            .rev()
            .map(|i| SimCommand::BuildFieldDefense {
                squad_id: eng,
                kind: FieldDefenseKind::BarbedWire,
                x: 10.0 + 3.6 * i as f32,
                z: -30.0,
                yaw: 0.0,
            })
            .collect();
        w.apply_commands(0, &cmds);
        let ids: Vec<u32> = w
            .field_defenses
            .iter()
            .filter(|d| d.id >= before)
            .map(|d| d.id)
            .collect();
        if ids.len() < 4 {
            // This army lays no wire without its doctrine (nothing to check here).
            continue;
        }
        let mut worked: BTreeSet<u32> = BTreeSet::new();
        for _ in 0..(240 * SIM_TICK_HZ) {
            let prog: BTreeMap<u32, f32> = w
                .field_defenses
                .iter()
                .filter(|d| ids.contains(&d.id))
                .map(|d| (d.id, d.build_progress))
                .collect();
            w.step();
            for d in w.field_defenses.iter().filter(|d| ids.contains(&d.id)) {
                if d.build_progress <= prog[&d.id] + 1e-6 {
                    continue;
                }
                worked.insert(d.id);
                let sq = &w.squads[&eng];
                assert!(
                    sq.target_pos.is_none(),
                    "{f:?}: segment {} grew while the squad walked",
                    d.id
                );
                // Work only counts from a man at his marker beside the segment; once the
                // segment is under way every man of the squad stands right beside it.
                let shape = w.defense_work_shape(d.id).unwrap();
                let gaps: Vec<f32> = SimWorld::model_positions(sq)
                    .iter()
                    .map(|p| shape.rim_distance(p.0, p.1))
                    .collect();
                assert!(
                    gaps.iter().any(|&g| g <= 2.0),
                    "{f:?}: segment {} grew with nobody beside it ({gaps:?})",
                    d.id
                );
                if d.build_progress > 0.2 {
                    assert!(
                        gaps.iter().all(|&g| g <= 2.8),
                        "{f:?}: segment {} is worked from {gaps:?} m off its edge",
                        d.id
                    );
                }
            }
            if ids.iter().all(|id| {
                w.field_defenses
                    .iter()
                    .any(|d| d.id == *id && d.build_progress >= 1.0)
            }) {
                break;
            }
        }
        assert_eq!(worked.len(), 4, "{f:?}: every segment was worked");
        assert!(
            ids.iter().all(|id| w
                .field_defenses
                .iter()
                .any(|d| d.id == *id && d.build_progress >= 1.0)),
            "{f:?}: the whole line stands"
        );
    }
}

// ---- 4. Retail sandbag walls (BUG-079) -----------------------------------------------------

fn sandbag(faction: Faction, id: u32, x: f32, z: f32, yaw: f32) -> FieldDefense {
    FieldDefense {
        id,
        owner: 0,
        team: 0,
        faction,
        kind: FieldDefenseKind::Sandbags,
        x,
        z,
        yaw,
        hp: 220.0,
        max_hp: 220.0,
        build_progress: 1.0,
        build_time_secs: 0.0,
        fire_cd: 0.0,
        destroyed: false,
        bunker_upgrade: BunkerUpgrade::None,
        point_index: None,
        squares_built: 0,
        squares_target: 0,
        square_mines: Vec::new(),
    }
}

/// Each army's sandbag wall is as long and as deep as its retail simbox: the German, OKW
/// and British fence 4.92 m x 1.44 m, the Soviet and US wall 9.6 m x 1.8 m.
#[test]
fn sandbag_walls_have_their_retail_extents() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let expect = [
        (Faction::Wehrmacht, 2.46, 0.72243),
        (Faction::Okw, 2.46, 0.72243),
        (Faction::British, 2.46, 0.72243),
        (Faction::Soviet, 4.8, 0.9),
        (Faction::UsForces, 4.8, 0.9),
    ];
    for (i, (f, len, depth)) in expect.into_iter().enumerate() {
        let id = 900 + i as u32;
        w.field_defenses.push(sandbag(f, id, 0.0, 0.0, 0.0));
        assert!(
            (w.sandbag_half_len(id) - len).abs() < 1e-3,
            "{f:?} half length {}",
            w.sandbag_half_len(id)
        );
        assert!(
            (w.sandbag_half_depth(id) - depth).abs() < 1e-3,
            "{f:?} half depth {}",
            w.sandbag_half_depth(id)
        );
        assert_eq!(
            construction::sandbag_lines::sandbag_half_extents_for(&w.defense_marker_ebp(w.field_defenses.last().unwrap())),
            (len, depth)
        );
    }
    assert_eq!(squads::soviet_army_rules::SANDBAG_HALF_LEN_M, construction::sandbag_lines::FENCE_SANDBAG_HALF_LEN_M);
}

/// Live archive: the extents above are the retail simboxes (the `simbox.scale` half
/// extents) of every army's sandbag blueprint, built and placed. The Soviet wall has the retail
/// depth and its own length, with or without the archive.
#[test]
fn live_sandbag_simboxes_match_the_sim() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let w = world(Faction::Wehrmacht, Faction::Soviet);
    for f in Faction::all() {
        let d = sandbag(f, 1, 0.0, 0.0, 0.0);
        let ebp = w.defense_marker_ebp(&d);
        let built = ebp.replace("__construction__", "");
        for stem in [ebp.as_str(), built.as_str(), built.trim_end_matches('_')] {
            let Some(path) = l.ebps.get(stem) else {
                continue;
            };
            let (hx, hz) =
                crate::construction::construction_markers::decode_simbox_half(&l.rgd(path).root).expect("simbox");
            let (len, depth) = if hx >= hz { (hx, hz) } else { (hz, hx) };
            let sim = w.retail_sandbag_half_extents(&d);
            let len = if f == Faction::Soviet {
                assert!((len - construction::sandbag_lines::WALL_SANDBAG_HALF_LEN_M).abs() < 1e-3);
                construction::sandbag_lines::SOVIET_SANDBAG_HALF_LEN_M
            } else {
                len
            };
            assert!(
                (sim.0 - len).abs() < 1e-3 && (sim.1 - depth).abs() < 1e-3,
                "{f:?} {stem}: sim {sim:?}, retail ({len}, {depth})"
            );
        }
        assert!(l.ebps.contains_key(&ebp), "{f:?}: {ebp} is in the archive");
    }
    // The retail constants are the German fence and the Soviet (and US) wall.
    // (`decode_simbox_half` rounds to the millimetre.)
    for (stem, len, depth) in [
        (
            "german_sandbag_fence",
            construction::sandbag_lines::FENCE_SANDBAG_HALF_LEN_M,
            construction::sandbag_lines::FENCE_SANDBAG_HALF_DEPTH_M,
        ),
        (
            "sand_bag_soviet_mp",
            construction::sandbag_lines::WALL_SANDBAG_HALF_LEN_M,
            construction::sandbag_lines::WALL_SANDBAG_HALF_DEPTH_M,
        ),
    ] {
        let (hx, hz) = crate::construction::construction_markers::decode_simbox_half(&l.rgd(&l.ebps[stem]).root).unwrap();
        assert!(
            (hx - len).abs() < 1e-3 && (hz - depth).abs() < 1e-3,
            "{stem}: ({hx}, {hz})"
        );
    }
}

fn fine_map() -> ScenarioMap {
    let mut map = gameplay_tests::test_map(false);
    map.cover.width = 128;
    map.cover.height = 128;
    map.cover.cells = vec![0; 128 * 128];
    map
}

/// A finished wall lays heavy cover along its whole length on both faces, not a disc
/// around its middle.
#[test]
fn sandbag_cover_runs_the_whole_wall() {
    let mut w = SimWorld::from_map_with_setup(
        fine_map(),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 52,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    w.field_defenses
        .push(sandbag(Faction::Soviet, 7, 41.0, 41.0, 0.0));
    let (len, depth) = (w.sandbag_half_len(7), w.sandbag_half_depth(7));
    assert!((len - 4.8).abs() < 1e-3);
    w.stamp_heavy_cover_strip(41.0, 41.0, 0.0, len, depth + construction::sandbag_lines::SANDBAG_COVER_REACH_M);
    let (ax, az) = protocol::defense_axis(0.0);
    let (nx, nz) = protocol::defense_normal(0.0);
    for a in [-4.6f32, -2.3, 0.0, 2.3, 4.6] {
        for c in [-2.2f32, 0.0, 2.2] {
            let (x, z) = (41.0 + ax * a + nx * c, 41.0 + az * a + nz * c);
            assert_eq!(w.cover_at(x, z), CoverLevel::Heavy, "along {a} across {c}");
        }
    }
    assert_ne!(
        w.cover_at(41.0 + ax * 9.8, 41.0 + az * 9.8),
        CoverLevel::Heavy,
        "past the end"
    );
    assert_ne!(
        w.cover_at(41.0 + nx * 6.0, 41.0 + nz * 6.0),
        CoverLevel::Heavy,
        "well off the face"
    );
}

// ---- 5. Cover seats hold (BUG-077) ---------------------------------------------------------

/// A squad settled behind a sandbag wall, a foe in front.
fn settled_in_cover() -> (SimWorld, SquadId) {
    let mut w = SimWorld::from_map_with_setup(
        fine_map(),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 52,
            players: vec![(0, Faction::Wehrmacht), (1, Faction::Soviet)],
        },
    );
    w.field_defenses
        .push(sandbag(Faction::Wehrmacht, 1, 41.0, 41.0, 0.0));
    w.stamp_heavy_cover_strip(41.0, 41.0, 0.0, 2.46, 0.72243 + construction::sandbag_lines::SANDBAG_COVER_REACH_M);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, id, 41.0, 30.0);
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: 41.3,
            z: 39.3,
            facing: None,
        }],
    );
    for _ in 0..(15 * SIM_TICK_HZ) {
        w.step();
    }
    assert_eq!(
        w.squads[&id].cover,
        CoverLevel::Heavy,
        "the squad is in cover"
    );
    assert!(w.squads[&id].target_pos.is_none());
    (w, id)
}

/// The AI's re-order of a squad onto the spot it already holds keeps every man in his seat.
#[test]
fn a_move_onto_the_held_spot_keeps_the_seats() {
    let (mut w, id) = settled_in_cover();
    let before = SimWorld::model_positions(&w.squads[&id]);
    let goals = w.squads[&id].slot_goal_offsets.clone();
    let (x, z, yaw) = (w.squads[&id].x, w.squads[&id].z, w.squads[&id].facing_yaw);
    for k in 0..12 {
        let wob = if k % 2 == 0 { 0.4 } else { -0.4 };
        w.apply_commands(
            0,
            &[SimCommand::Move {
                squad_id: id,
                x: x + wob,
                z,
                facing: Some(yaw + wob),
            }],
        );
        w.step();
    }
    let sq = &w.squads[&id];
    assert_eq!(sq.slot_goal_offsets, goals, "the seats are not re-solved");
    for (a, b) in before.iter().zip(SimWorld::model_positions(sq)) {
        assert!(
            dist_sq(a.0, a.1, b.0, b.1) < 0.05 * 0.05,
            "a man moved {a:?} -> {b:?}"
        );
    }
    assert_eq!(sq.cover, CoverLevel::Heavy);
    // A real move still moves.
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: id,
            x: x + 10.0,
            z: z - 6.0,
            facing: None,
        }],
    );
    w.step();
    assert!(
        w.squads[&id].target_pos.is_some(),
        "a move off the spot is obeyed"
    );
}

/// In a firefight the squad's men hold their seats: no man walks off and back.
#[test]
fn men_in_cover_hold_their_seats_under_fire() {
    let (mut w, id) = settled_in_cover();
    let foe = squad(&mut w, 1, SquadRole::LineInfantry, 44.0, 62.0);
    let _ = foe;
    let mut hist: Vec<Vec<(f32, f32)>> = Vec::new();
    for _ in 0..(20 * SIM_TICK_HZ) {
        w.step();
        let Some(sq) = w.squads.get(&id) else { break };
        if sq.models as usize != hist.first().map_or(sq.models as usize, Vec::len) {
            hist.clear();
        }
        hist.push(SimWorld::model_positions(sq));
    }
    let men = hist.last().map_or(0, Vec::len);
    for m in 0..men {
        let path: Vec<(f32, f32)> = hist.iter().map(|h| h[m]).collect();
        let far = path
            .iter()
            .map(|p| dist_sq(p.0, p.1, path[0].0, path[0].1).sqrt())
            .fold(0.0, f32::max);
        assert!(far < 0.35, "man {m} wandered {far:.2} m from his seat");
    }
}

/// The skirmish AI leaves a squad that already holds cover (or is already shooting) alone.
#[test]
fn the_ai_does_not_reorder_a_squad_in_cover() {
    let (w, id) = settled_in_cover();
    let obs = w.observe(0);
    let mut sq = obs.own_squads.iter().find(|s| s.id == id).unwrap().clone();
    let ai = crate::ai::TacticalAiController::new("AI-0", 0.8);
    assert!(sq.idle);
    assert_eq!(
        ai.fight_in_cover(&sq, 41.0, 66.0, &mut Vec::new()),
        None,
        "in heavy cover: stay"
    );
    sq.cover = CoverLevel::Open;
    sq.in_combat = true;
    assert_eq!(
        ai.fight_in_cover(&sq, 41.0, 66.0, &mut Vec::new()),
        None,
        "already shooting: stay"
    );
    sq.in_combat = false;
    assert!(
        ai.fight_in_cover(&sq, 41.0, 66.0, &mut Vec::new())
            .is_some(),
        "idle in the open: it still faces up"
    );
}

/// Separation and structure push-outs move a squad's centre, never its men.
#[test]
fn nudging_an_idle_centre_leaves_the_men_where_they_stand() {
    let (mut w, id) = settled_in_cover();
    let sq = w.squads.get_mut(&id).unwrap();
    let before = SimWorld::model_positions(sq);
    construction::sandbag_lines::keep_men_in_place(sq, sq.x + 0.7, sq.z - 0.4);
    for (a, b) in before.iter().zip(SimWorld::model_positions(sq)) {
        assert!(dist_sq(a.0, a.1, b.0, b.1) < 1e-6);
    }
    // Milestone 85: nor a marching squad's, whose places at the end of its way stay put too.
    sq.target_pos = Some((0.0, 0.0));
    let before = SimWorld::model_positions(sq);
    let places = sq.slot_goal_offsets.clone();
    construction::sandbag_lines::keep_men_in_place(sq, sq.x + 1.0, sq.z);
    for (a, b) in before.iter().zip(SimWorld::model_positions(sq)) {
        assert!(dist_sq(a.0, a.1, b.0, b.1) < 1e-6);
    }
    assert_eq!(sq.slot_goal_offsets, places);
}
