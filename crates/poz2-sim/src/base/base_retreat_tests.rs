//! Milestone 84b gates (BUG-479, BUG-481): retreats that end in the open base yard, and the
//! 25-pounder base barrage at its retail pace.
use poz2_map::portable_math::PortableMath;
use crate::*;

fn steps(w: &mut SimWorld, n: usize) {
    for _ in 0..n {
        w.step();
    }
}

/// British player 0 against the Wehrmacht on the open test map, both posts and both weapon
/// racks standing when `built`.
pub(crate) fn british_world(built: bool) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 84,
            players: vec![(0, Faction::British), (1, Faction::Wehrmacht)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 5000.0;
        p.resources.fuel = 5000.0;
        p.popcap_max = 500;
    }
    w.step();
    if built {
        w.players[0].unlocked_weapon_racks = true;
        for t in [TechUpgrade::BritishPlatoonPost, TechUpgrade::BritishCompanyPost] {
            w.apply_commands(0, &[SimCommand::ResearchUpgrade { upgrade: t }]);
            steps(&mut w, 120 * SIM_TICK_HZ as usize);
        }
        assert_eq!(w.british_base_guns(0).len(), 2, "both posts and their guns stand");
        assert!(w.british_weapon_racks(0).iter().all(|r| r.built), "both racks stand");
    }
    w
}

fn placed(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawned");
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.desired_facing = None;
    sq.waypoints.clear();
    sq.target_pos = None;
    id
}

/// `pid`'s HQ: centre, forward and right unit vectors.
fn hq_frame(w: &SimWorld, pid: PlayerId) -> ((f32, f32), (f32, f32), (f32, f32)) {
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == pid && b.kind == BuildingKind::Hq)
        .expect("an HQ");
    let (fx, fz) = (hq.yaw.psin(), hq.yaw.pcos());
    ((hq.x, hq.z), (fx, fz), (fz, -fx))
}

// ---------------------------------------------------------------------------------------
// BUG-479: retreats end at the base entrance
// ---------------------------------------------------------------------------------------

/// Order `ids` home and step until every retreat is over: the seconds each took. Fails on
/// a squad that makes under 1 m in any 2 s once it is on the move.
fn run_home(w: &mut SimWorld, pid: PlayerId, ids: &[SquadId], limit_secs: u32, what: &str) -> Vec<f32> {
    for &id in ids {
        w.apply_commands(pid, &[SimCommand::Retreat { squad_id: id }]);
        assert!(w.squads[&id].retreating, "{what}: squad {id} retreats");
    }
    let mut trail: Vec<Vec<(f32, f32)>> = vec![Vec::new(); ids.len()];
    let mut secs = vec![0.0; ids.len()];
    for t in 1..=limit_secs * SIM_TICK_HZ {
        w.step();
        for (i, id) in ids.iter().enumerate() {
            let sq = &w.squads[id];
            if !sq.retreating {
                continue;
            }
            secs[i] = t as f32 * SIM_DT;
            trail[i].push((sq.x, sq.z));
            // The first 4 s are a gun crew packing up.
            let back = 2 * SIM_TICK_HZ as usize;
            let n = trail[i].len();
            if n > 4 * SIM_TICK_HZ as usize {
                let (a, b) = (trail[i][n - 1 - back], trail[i][n - 1]);
                assert!(dist_sq(a.0, a.1, b.0, b.1) > 1.0, "{what}: squad {id} stalls at {b:?}");
            }
        }
        if ids.iter().all(|id| !w.squads[id].retreating) {
            return secs;
        }
    }
    let left: Vec<_> = ids.iter().filter(|id| w.squads[id].retreating).collect();
    panic!("{what}: {left:?} still retreating after {limit_secs} s");
}

/// With the Bren and PIAT racks standing in front of the HQ, squads coming home from any
/// side end their retreat in the open yard without a stall, never on a rack and without
/// passing between the two, unpinned and still able to reinforce.
#[test]
fn bug479_retreat_ends_in_the_yard_in_front_of_the_racks() {
    let base = british_world(true);
    let ((hx, hz), (fx, fz), (rx, rz)) = hq_frame(&base, 0);
    let at = |s: f32, f: f32| (hx + rx * s + fx * f, hz + rz * s + fz * f);
    let muster = base.base_muster_point(0, 0).expect("an open yard");
    for role in [SquadRole::LineInfantry, SquadRole::MachineGun] {
        for (s, f) in [(0.0, 60.0), (4.0, 60.0), (-4.0, 60.0), (20.0, 50.0), (-25.0, 45.0), (30.0, 5.0)] {
            let what = format!("{role:?} from ({s}, {f})");
            let mut w = base.clone();
            let (x, z) = at(s, f);
            let id = placed(&mut w, 0, role, x, z);
            w.squads.get_mut(&id).unwrap().suppression = 0.5;
            run_home(&mut w, 0, &[id], 15, &what);
            let sq = &w.squads[&id];
            let fwd = (sq.x - hx) * fx + (sq.z - hz) * fz;
            let racks = crate::base::british_base::BRITISH_BREN_RACK_PAD.1;
            assert!(
                fwd > racks + 1.0,
                "{what}: stops {fwd:.1} m in front of the HQ"
            );
            assert!(
                dist_sq(sq.x, sq.z, muster.0, muster.1).sqrt()
                    <= base::base_retreat::RETREAT_MUSTER_RADIUS_M + 0.01,
                "{what}"
            );
            for r in w.british_weapon_racks(0) {
                let d = dist_sq(sq.x, sq.z, r.x, r.z).sqrt();
                assert!(d > crate::base::british_base::BRITISH_RACK_RADIUS_M, "{what}: {d:.1} m from the {:?} rack", r.weapon);
            }
            assert!(sq.waypoints.is_empty() && sq.target_pos.is_none() && sq.cur_speed == 0.0, "{what}: stands");
            assert_eq!(sq.suppression_status, SuppressionStatus::Normal, "{what}");
            assert!(w.m50_squad_keeps_reinforcing(sq), "{what}: the HQ reinforces it there");
        }
    }
}

/// Six squads running home together each get their own spot in the yard.
#[test]
fn bug479_squads_retreating_together_spread_over_the_yard() {
    let mut w = british_world(true);
    let ((hx, hz), (fx, fz), (rx, rz)) = hq_frame(&w, 0);
    let ids: Vec<SquadId> = (0..6)
        .map(|i| {
            let s = -10.0 + 4.0 * i as f32;
            placed(&mut w, 0, SquadRole::LineInfantry, hx + rx * s + fx * 50.0, hz + rz * s + fz * 50.0)
        })
        .collect();
    run_home(&mut w, 0, &ids, 15, "six squads");
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            let (a, b) = (&w.squads[a], &w.squads[b]);
            let d = dist_sq(a.x, a.z, b.x, b.z).sqrt();
            assert!(d > 1.0, "squads {} and {} pile up ({d:.1} m)", a.id, b.id);
        }
    }
}

/// Every other army retreats to the ground in front of its HQ door too.
#[test]
fn bug479_every_army_stops_short_of_its_hq() {
    for f in [Faction::Soviet, Faction::Wehrmacht, Faction::Okw, Faction::UsForces, Faction::British] {
        let enemy = if matches!(f, Faction::Wehrmacht | Faction::Okw) { Faction::Soviet } else { Faction::Wehrmacht };
        let mut w = SimWorld::from_map_with_setup(
            gameplay_tests::test_map(false),
            ArmyStatsDb::defaults(),
            &MatchSetup { seed: 84, players: vec![(0, f), (1, enemy)] },
        );
        w.step();
        let ((hx, hz), (fx, fz), _) = hq_frame(&w, 0);
        let id = placed(&mut w, 0, SquadRole::LineInfantry, hx + fx * 55.0, hz + fz * 55.0);
        run_home(&mut w, 0, &[id], 15, &format!("{f:?}"));
        let sq = &w.squads[&id];
        let d = dist_sq(sq.x, sq.z, hx, hz).sqrt();
        assert!((7.0..=24.5).contains(&d), "{f:?}: stops {d:.1} m from the HQ");
        assert!(w.m50_squad_keeps_reinforcing(sq), "{f:?}: reinforces there");
    }
}

/// Live: on every British base of the ranked maps, with both racks up, a section that
/// marched up to 45 m out into the field gets home and out of its retreat, clear of the racks.
#[test]
fn live_bug479_retreats_finish_on_all_ranked_maps() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool: Vec<_> = poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .collect();
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let (mut bases, mut mustered, mut bad) = (0, 0, Vec::new());
    for m in &pool {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("").to_string();
        let starts = map.team_starting_positions();
        let n = starts[0].len().min(starts[1].len());
        let players: Vec<(u8, Faction)> = (0..n * 2).map(|i| ((i % 2) as u8, Faction::British)).collect();
        let mut w = SimWorld::from_map_with_setup(map, ArmyStatsDb::defaults(), &MatchSetup { seed: 84, players });
        for p in &mut w.players {
            p.resources.manpower = 5000.0;
            p.unlocked_weapon_racks = true;
        }
        w.step();
        let mut sent = Vec::new();
        for pid in 0..w.players.len() as PlayerId {
            let ((hx, hz), (fx, fz), _) = hq_frame(&w, pid);
            let Some(id) = w.spawn_squad(pid, SquadRole::LineInfantry) else {
                continue;
            };
            let (x, z) = (hx + fx * 45.0, hz + fz * 45.0);
            w.apply_commands(pid, &[SimCommand::Move { squad_id: id, x, z, facing: None }]);
            sent.push((pid, id));
        }
        for sq in w.squads.values_mut() {
            sq.hold_fire = true;
        }
        steps(&mut w, 15 * SIM_TICK_HZ as usize);
        for &(pid, id) in &sent {
            w.apply_commands(pid, &[SimCommand::Retreat { squad_id: id }]);
            mustered += usize::from(w.m84.musters.contains_key(&id));
        }
        bases += sent.len();
        steps(&mut w, 30 * SIM_TICK_HZ as usize);
        for (pid, id) in sent {
            let Some(sq) = w.squads.get(&id) else {
                continue;
            };
            let on_rack = w.british_weapon_racks(pid).iter().any(|r| {
                dist_sq(sq.x, sq.z, r.x, r.z) < crate::base::british_base::BRITISH_RACK_RADIUS_M * crate::base::british_base::BRITISH_RACK_RADIUS_M
            });
            if sq.retreating || on_rack || !w.m50_squad_keeps_reinforcing(sq) {
                let p = &w.players[pid as usize];
                bad.push(format!(
                    "{name} p{pid}: retreating {} rack {on_rack} {:.0} m from the HQ",
                    sq.retreating,
                    dist_sq(sq.x, sq.z, p.hq_x, p.hq_z).sqrt()
                ));
            }
        }
    }
    eprintln!("BUG-479: {bases} bases, {mustered} with an open yard, {} bad", bad.len());
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(mustered * 10 >= bases * 9, "{mustered} of {bases} bases have an open yard");
}

// ---------------------------------------------------------------------------------------
// BUG-481: the 25-pounder base barrage
// ---------------------------------------------------------------------------------------

/// Call the high-explosive barrage of player 0 on `(x, z)` with a pyrotechnics section
/// beside it as spotter.
pub(crate) fn call_he(w: &mut SimWorld, x: f32, z: f32) {
    let id = placed(w, 0, SquadRole::LineInfantry, x + 20.0, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.installed_upgrades.push("tommy_pyrotechnics_supplies".to_string());
    let mun = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[SimCommand::FireBaseArtillery { mode: BaseArtilleryMode::HighExplosive, x, z }],
    );
    assert!(w.players[0].resources.munitions < mun, "the call is paid");
}

/// Red smoke stands on the target the moment the call is made; the guns then fire in turn,
/// a shell every 2.2 s, each 3.5 to 4.5 s in the air, scattered over a 12 m circle.
#[test]
fn bug481_barrage_smokes_first_and_fires_shell_by_shell() {
    let mut w = british_world(true);
    call_he(&mut w, 0.0, 0.0);
    assert_eq!(w.signal_smokes().len(), 1, "red smoke with the order");
    assert_eq!((w.signal_smokes()[0].x, w.signal_smokes()[0].z), (0.0, 0.0));
    assert!(w.grenades.is_empty(), "no shell on the tick of the order");
    assert_eq!(w.base_rounds_waiting(0), 9, "4 salvos of the Platoon Post, 5 of the Company Post");

    let guns: Vec<(f32, f32)> = w.british_base_guns(0).iter().map(|g| (g.x, g.z)).collect();
    struct Shell {
        launched: f32,
        last_seen: f32,
        flight: f32,
        target: (f32, f32),
        from: (f32, f32),
    }
    let mut shells: BTreeMap<u32, Shell> = BTreeMap::new();
    let mut smoke_until = 0.0;
    for t in 1..=45 * SIM_TICK_HZ {
        w.step();
        let now = t as f32 * SIM_DT;
        for g in &w.grenades {
            shells
                .entry(g.id)
                .or_insert(Shell {
                    launched: now,
                    last_seen: now,
                    flight: g.fuse_total,
                    target: (g.target_x, g.target_z),
                    from: (g.start_x, g.start_z),
                })
                .last_seen = now;
        }
        if !w.signal_smokes().is_empty() {
            smoke_until = now;
        }
    }
    let shells: Vec<_> = shells.into_values().collect();
    assert_eq!(shells.len(), 9);
    for s in &shells {
        assert!((3.5..=4.5).contains(&s.flight), "flight {:.2} s", s.flight);
        assert!(s.target.0.phypot(s.target.1) <= 12.01, "scatter: {:?}", s.target);
        assert!(guns.contains(&s.from), "fired from a post's gun: {:?}", s.from);
    }
    for g in &guns {
        assert!(shells.iter().filter(|s| s.from == *g).count() >= 4, "both guns fire");
    }
    for p in shells.windows(2) {
        let gap = p[1].launched - p[0].launched;
        assert!((2.0..=2.4).contains(&gap), "{gap:.2} s between two shells");
    }
    let first = shells.iter().map(|s| s.last_seen).fold(f32::MAX, f32::min);
    assert!((3.5..=5.5).contains(&first), "first shell lands {first:.1} s after the smoke");
    let last = shells.iter().map(|s| s.last_seen).fold(0.0, f32::max);
    assert!(last > 20.0, "the last shell lands at {last:.1} s");
    assert!(smoke_until >= last - 0.5, "the smoke burns until the last shell ({smoke_until:.1} s, {last:.1} s)");
}

/// Scatter covers the whole 12 m circle: over many calls the mean miss is 2/3 of it.
#[test]
fn bug481_scatter_fills_a_twelve_metre_circle() {
    let mut w = british_world(true);
    let mut miss = Vec::new();
    for _ in 0..12 {
        w.m22.artillery_cd.clear();
        w.m84.base_rounds.clear();
        call_he(&mut w, 0.0, 0.0);
        miss.extend(w.m84.base_rounds.iter().map(|r| r.target.0.phypot(r.target.1)));
    }
    let mean = miss.iter().sum::<f32>() / miss.len() as f32;
    let max = miss.iter().copied().fold(0.0, f32::max);
    assert!((7.0..=9.0).contains(&mean) && (10.0..=12.01).contains(&max), "mean {mean:.1}, max {max:.1}");
}

/// A post wrecked in mid-barrage fires no more; the other gun finishes its own salvos.
#[test]
fn bug481_a_wrecked_post_stops_firing() {
    let mut w = british_world(true);
    let gun = w.british_base_guns(0)[0];
    call_he(&mut w, 0.0, 0.0);
    w.buildings.iter_mut().find(|b| b.id == gun.building_id).unwrap().hp = 0.0;
    let mut from = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for _ in 0..30 * SIM_TICK_HZ {
        w.step();
        for g in &w.grenades {
            ids.insert(g.id);
            from.insert((g.start_x.to_bits(), g.start_z.to_bits()));
        }
    }
    assert_eq!(ids.len(), 5, "the Company Post's five shells");
    assert!(!from.contains(&(gun.x.to_bits(), gun.z.to_bits())));
}

/// A barrage survives a save and is part of the state hash.
#[test]
fn bug481_barrage_is_saved_and_hashed() {
    let mut w = british_world(true);
    let calm = w.state_hash();
    call_he(&mut w, 0.0, 0.0);
    let hot = w.state_hash();
    assert_ne!(calm, hot);
    let json = serde_json::to_string(&w.m84).unwrap();
    let back: squads::crew_repair::M84State = serde_json::from_str(&json).unwrap();
    assert_eq!((back.base_rounds.len(), back.signal_smokes.len()), (9, 1));
    w.m84.base_rounds.clear();
    assert_ne!(hot, w.state_hash(), "the queued rounds are hashed");
}
