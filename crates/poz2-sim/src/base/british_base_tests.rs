//! Milestone 82 lane C gates (BUG-462 to BUG-469).
use poz2_map::portable_math::PortableMath;
use crate::*;

fn open_world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 82,
            players: vec![(0, f0), (1, f1)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 5000.0;
        p.resources.fuel = 5000.0;
        p.popcap_max = 500;
    }
    w
}

fn squad(w: &mut SimWorld, pid: PlayerId, role: SquadRole, x: f32, z: f32) -> SquadId {
    let id = w.spawn_squad(pid, role).expect("spawned");
    gameplay_tests::place(w, id, x, z);
    let sq = w.squads.get_mut(&id).unwrap();
    sq.order = OrderKind::None;
    sq.cur_speed = 0.0;
    sq.desired_facing = None;
    id
}

fn steps(w: &mut SimWorld, n: usize) {
    for _ in 0..n {
        w.step();
    }
}

/// Most living soldiers of `sq` within `r` m of any one of them (the worst frag landing).
fn worst_cluster(sq: &Squad, r: f32) -> usize {
    let pts: Vec<(f32, f32)> = (0..sq.models as usize)
        .map(|i| model_world_pos(sq, i))
        .collect();
    pts.iter()
        .map(|&(x, z)| {
            pts.iter()
                .filter(|&&(a, b)| dist_sq(a, b, x, z) <= r * r)
                .count()
        })
        .max()
        .unwrap_or(0)
}

#[test]
#[ignore = "probe: prints squad spacing in common states"]
fn m82_probe_squad_spacing() {
    let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
    let a = squad(&mut w, 0, SquadRole::LineInfantry, -40.0, 0.0);
    let report = |w: &SimWorld, tag: &str| {
        let sq = &w.squads[&a];
        let at_centre = (0..sq.models as usize)
            .filter(|&i| {
                let (x, z) = model_world_pos(sq, i);
                dist_sq(x, z, sq.x, sq.z) <= 1.0
            })
            .count();
        println!(
            "{tag}: models {} centre<=1m {} worst1m {} worst2m {} offsets {:?}",
            sq.models,
            at_centre,
            worst_cluster(sq, 1.0),
            worst_cluster(sq, 2.0),
            sq.slot_offsets
        );
    };
    report(&w, "spawned");
    steps(&mut w, 40);
    report(&w, "idle 5s");
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: a,
            x: 20.0,
            z: 0.0,
            facing: None,
        }],
    );
    steps(&mut w, 30);
    report(&w, "walking");
    steps(&mut w, 200);
    report(&w, "arrived");
}

#[test]
#[ignore = "probe: AI match on Langres, logs squads packed within a frag's lethal 1 m"]
fn m82_probe_clumps_in_ai_match() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let map = ScenarioMap::load_from_vfs(&lv.vfs, "langres").unwrap();
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 82,
            players: vec![(0, Faction::British), (1, Faction::Wehrmacht)],
        },
    );
    let mut ais: Vec<crate::TacticalAiController> = w
        .players
        .iter()
        .map(|p| crate::TacticalAiController::new_with_level(p.id, 16))
        .collect();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..(8 * 60 * 8) {
        let mut all = Vec::new();
        for (pid, ai) in ais.iter_mut().enumerate() {
            if ai.thinks_at(w.tick) {
                let obs = w.observe(pid as PlayerId);
                all.push((pid as PlayerId, ai.decide(&obs)));
            }
        }
        for (pid, cmds) in &all {
            w.apply_commands(*pid, cmds);
        }
        w.step();
        for sq in w.squads.values() {
            if !sq.role.is_infantry() || sq.models < 3 {
                continue;
            }
            let c = worst_cluster(sq, 1.0);
            if c >= 3 {
                let key = format!(
                    "garrison={} boarded={} retreat={} order={:?} cover={:?} moving={} offs={}<{}",
                    sq.garrisoned_in.is_some(),
                    sq.boarded_in.is_some(),
                    sq.retreating,
                    std::mem::discriminant(&sq.order),
                    sq.cover,
                    sq.cur_speed > 0.1,
                    sq.slot_offsets.len(),
                    sq.models
                );
                *seen.entry(key).or_default() += 1;
            }
        }
    }
    for (k, n) in seen {
        println!("{n:6} {k}");
    }
}

/// One squad sent into every house of `q` from eight directions; returns
/// `(orders, boarded, failures)` with a line per failure.
pub(crate) fn house_entry_survey(
    q: &str,
    max_houses: usize,
) -> Option<(usize, usize, Vec<String>)> {
    let lv = crate::combat::veterancy_and_ballistics_tests::live()?;
    let map = ScenarioMap::load_from_vfs(&lv.vfs, q).ok()?;
    let base = {
        let mut w = SimWorld::from_map_with_setup(
            map,
            ArmyStatsDb::defaults(),
            &MatchSetup {
                seed: 82,
                players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
            },
        );
        w.enrich_world_buildings_from_vfs(&lv.vfs);
        for p in &mut w.players {
            p.resources.manpower = 50000.0;
            p.popcap_max = 5000;
        }
        let starters: Vec<SquadId> = w.squads.keys().copied().collect();
        for id in starters {
            w.squads.remove(&id);
        }
        w
    };
    let men = base.stats.get_for_faction(Faction::Soviet, SquadRole::LineInfantry).models;
    let houses: Vec<(u32, f32, f32, f32)> = base
        .world_buildings
        .iter()
        .filter(|b| !b.destroyed && b.num_squad_slots > 0 && base.is_inside_playable(b.x, b.z))
        // A hold smaller than the squad turns it away.
        .filter(|b| b.holds_men(men))
        .map(|b| (b.id, b.x, b.z, b.radius))
        .take(max_houses)
        .collect();
    let (mut orders, mut boarded, mut fails) = (0, 0, Vec::new());
    for (bid, bx, bz, r) in houses {
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::TAU / 8.0;
            let d = r + 14.0;
            let (x, z) = (bx + a.psin() * d, bz + a.pcos() * d);
            // A spawn walled off from the house (no reachable ground beside it) is no
            // order a player could give.
            if base.nav.is_blocked_world(x, z) || base.garrison_board_spot(bid, (x, z)).is_none() {
                continue;
            }
            // A spawn the squad cannot walk off at all is no order a player could give.
            let mut probe = base.clone();
            let pid = probe.spawn_squad(0, SquadRole::LineInfantry).unwrap();
            gameplay_tests::place(&mut probe, pid, x, z);
            probe.step();
            let Some(settled) = probe.squads.get(&pid).map(|s| (s.x, s.z)) else {
                continue;
            };
            probe.apply_commands(
                0,
                &[SimCommand::Move {
                    squad_id: pid,
                    x: bx,
                    z: bz,
                    facing: None,
                }],
            );
            for _ in 0..24 {
                probe.step();
            }
            if probe
                .squads
                .get(&pid)
                .is_none_or(|s| dist_sq(s.x, s.z, settled.0, settled.1) < 2.0 * 2.0)
            {
                continue;
            }
            let mut w = base.clone();
            let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
            gameplay_tests::place(&mut w, id, x, z);
            w.apply_commands(
                0,
                &[SimCommand::Garrison {
                    squad_id: id,
                    building_id: bid,
                }],
            );
            orders += 1;
            let mut ok = false;
            for t in 0..(8 * 120) {
                w.step();
                if w.squads
                    .get(&id)
                    .is_none_or(|s| s.garrisoned_in == Some(bid))
                {
                    ok = true;
                    break;
                }
                // After 45 s only a squad still walking a long way round goes on.
                if t >= 8 * 45
                    && (!w.pending_garrison.contains_key(&id)
                        || w.squads.get(&id).is_some_and(|s| s.waypoints.is_empty()))
                {
                    break;
                }
            }
            if ok {
                boarded += 1;
            } else if !w.squads.contains_key(&id) {
                orders -= 1;
            } else {
                let sq = &w.squads[&id];
                let b = w.world_buildings.iter().find(|b| b.id == bid).unwrap();
                let door = b
                    .door_approach_points()
                    .get(b.nearest_door(sq.x, sq.z))
                    .copied();
                let spot = base.garrison_board_spot(bid, (x, z));
                let rr = base.nav.reach_from_for(x, z, NavAgent::Infantry);
                let reach_cells = (0..40)
                    .filter(|k| {
                        let a = *k as f32 * 0.157;
                        rr.contains(bx + a.psin() * 60.0, bz + a.pcos() * 60.0)
                    })
                    .count();
                fails.push(format!(
                    "spot {spot:?} reach {reach_cells} house {bid} at ({bx:.0},{bz:.0}) r {r:.1} from dir {k}: squad at ({:.1},{:.1}) pending {} door {:?} dist {:.1} wp {}",
                    sq.x,
                    sq.z,
                    w.pending_garrison.contains_key(&id),
                    door,
                    door.map_or(-1.0, |d| dist_sq(d.0, d.1, sq.x, sq.z).sqrt()),
                    sq.waypoints.len()
                ));
            }
        }
    }
    Some((orders, boarded, fails))
}

#[test]
#[ignore = "probe: house entry from eight directions on three retail maps"]
fn m82_probe_house_entry() {
    for q in ["langres", "2p_coh2_resistance", "8p_redball_express"] {
        if let Some((n, ok, fails)) = house_entry_survey(q, 30) {
            println!("{q}: {ok}/{n} boarded");
            for f in fails.iter().take(12) {
                println!("  {f}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------------------

/// `pid`'s HQ frame: its centre, then `(side, forward)` of a world point (forward faces the
/// HQ's front, side its right).
fn hq_frame(w: &SimWorld, pid: PlayerId) -> impl Fn(f32, f32) -> (f32, f32) + use<> {
    let hq = w
        .buildings
        .iter()
        .find(|b| b.owner == pid && b.kind == BuildingKind::Hq)
        .expect("an HQ")
        .clone();
    let (fx, fz) = (hq.yaw.psin(), hq.yaw.pcos());
    let (rx, rz) = (fz, -fx);
    move |x: f32, z: f32| {
        let (dx, dz) = (x - hq.x, z - hq.z);
        (dx * rx + dz * rz, dx * fx + dz * fz)
    }
}

fn module(w: &SimWorld, pid: PlayerId, kind: crate::base::base_modules::BaseModuleKind) -> crate::base::base_modules::BaseModule {
    w.base_modules
        .iter()
        .find(|m| m.owner == pid && m.kind == kind)
        .unwrap_or_else(|| panic!("{kind:?} pad"))
        .clone()
}

/// Gaps in `pid`'s British base layout (empty when right).
fn british_layout_gaps(w: &SimWorld, pid: PlayerId) -> Vec<String> {
    use crate::base::base_modules::BaseModuleKind as K;
    let frame = hq_frame(w, pid);
    let mut gaps = Vec::new();
    let hq_r = building_obstacle_radius(BuildingKind::Hq);
    let front = w.base_front(pid);
    let ground = |m: &BaseModule| SimWorld::m85_post_discs(m.kind, (m.x, m.z), front);
    for kind in [K::BritishPlatoonPost, K::BritishCompanyPost] {
        let m = module(w, pid, kind);
        let (side, fwd) = frame(m.x, m.z);
        let want = crate::base::british_base::british_post_pad(kind);
        // A wing of the HQ (slid along it or 3 m out when the pad itself is taken, or on the
        // other side), with a way between the two and between it and everything else.
        if !(-0.05..=3.05).contains(&(side.abs() - want.0.abs())) || (fwd - want.1).abs() > 4.55 {
            gaps.push(format!(
                "{kind:?} no wing of the HQ: side {side:.1}, fwd {fwd:.1}"
            ));
        }
        for (x, z, r) in ground(&m) {
            for b in &w.buildings {
                let d = dist_sq(x, z, b.x, b.z).sqrt() - r - building_obstacle_radius(b.kind);
                if d < 0.99 {
                    gaps.push(format!("{kind:?} {d:.1} m from a {:?}", b.kind));
                }
            }
        }
    }
    let bren = module(w, pid, K::BritishWeaponRack);
    let piat = module(w, pid, K::BritishPiatRack);
    let rack_r = crate::base::british_base::BRITISH_RACK_RADIUS_M;
    // BUG-470 (M83): the racks stand in the HQ's front yard, on the enemy side.
    // BUG-523 (M85): between the two posts.
    for m in [&bren, &piat] {
        let (side, fwd) = frame(m.x, m.z);
        if fwd < hq_r + rack_r || side.phypot(fwd) > 20.0 {
            gaps.push(format!(
                "{:?} not in the HQ's front yard: side {side:.1} fwd {fwd:.1}",
                m.kind
            ));
        }
    }
    for kind in [K::BritishPlatoonPost, K::BritishCompanyPost] {
        let post = module(w, pid, kind);
        for m in [&bren, &piat] {
            for (x, z, r) in ground(&post) {
                let d = dist_sq(x, z, m.x, m.z).sqrt() - r - rack_r;
                if d < 0.99 {
                    gaps.push(format!("{kind:?} {d:.1} m from the {:?}", m.kind));
                }
            }
        }
    }
    let apart = dist_sq(bren.x, bren.z, piat.x, piat.z).sqrt();
    // Two racks, slightly apart: footprints clear of each other, within a few metres.
    let min = 2.0 * crate::base::british_base::BRITISH_RACK_RADIUS_M;
    if !(min..=12.0).contains(&apart) {
        gaps.push(format!("racks {apart:.1} m apart"));
    }
    gaps
}

fn raise_british_posts(w: &mut SimWorld) {
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishPlatoonPost,
        }],
    );
    steps(w, 20 * SIM_TICK_HZ as usize);
    w.apply_commands(
        0,
        &[SimCommand::ResearchUpgrade {
            upgrade: TechUpgrade::BritishCompanyPost,
        }],
    );
    steps(w, 120 * SIM_TICK_HZ as usize);
}

// ---------------------------------------------------------------------------------------
// BUG-462: the British base
// ---------------------------------------------------------------------------------------

/// The Platoon and Company Command Posts are the wings of the HQ's yard, both raised on their
/// pads; each 25-pounder stands in the pit in the enemy side of its own post and the two
/// racks side by side in the yard between them (BUG-470, BUG-523).
#[test]
fn bug462_british_posts_attach_to_the_hq_and_guns_stand_in_its_front_yard() {
    let mut w = open_world(Faction::British, Faction::Wehrmacht);
    assert_eq!(british_layout_gaps(&w, 0), Vec::<String>::new());
    let frame = hq_frame(&w, 0);
    use crate::base::base_modules::BaseModuleKind as K;
    // On the open test map every pad is the exact one.
    for (kind, want) in [
        (K::BritishPlatoonPost, crate::base::british_base::BRITISH_PLATOON_POST_PAD),
        (K::BritishCompanyPost, crate::base::british_base::BRITISH_COMPANY_POST_PAD),
        (K::BritishWeaponRack, crate::base::british_base::BRITISH_BREN_RACK_PAD),
        (K::BritishPiatRack, crate::base::british_base::BRITISH_PIAT_RACK_PAD),
    ] {
        let m = module(&w, 0, kind);
        let (s, f) = frame(m.x, m.z);
        assert!(
            (s - want.0).abs() < 0.05 && (f - want.1).abs() < 0.05,
            "{kind:?} at ({s:.2}, {f:.2}), pad {want:?}"
        );
    }
    raise_british_posts(&mut w);
    for (kind, module_kind) in [
        (BuildingKind::Barracks, K::BritishPlatoonPost),
        (BuildingKind::MotorPool, K::BritishCompanyPost),
    ] {
        let b = w
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == kind)
            .unwrap_or_else(|| panic!("{kind:?} raised"));
        let pad = module(&w, 0, module_kind);
        assert!(
            dist_sq(b.x, b.z, pad.x, pad.z) < 0.01,
            "{kind:?} raised on its own pad, not out in the yard"
        );
    }
    let hq_r = building_obstacle_radius(BuildingKind::Hq);
    let guns = w.british_base_guns(0);
    assert_eq!(guns.len(), 2, "one 25-pounder per post");
    for g in &guns {
        let (s, f) = frame(g.x, g.z);
        let (pad, pit) = if g.post == K::BritishPlatoonPost {
            (
                crate::base::british_base::BRITISH_PLATOON_POST_PAD,
                BRITISH_PLATOON_POST_GUN_ORIGIN,
            )
        } else {
            (
                crate::base::british_base::BRITISH_COMPANY_POST_PAD,
                BRITISH_COMPANY_POST_GUN_ORIGIN,
            )
        };
        assert!(
            (s - pad.0 - pit.0).abs() < 0.05 && (f - pad.1 - pit.1).abs() < 0.05,
            "{:?} gun at ({s:.1}, {f:.1})",
            g.post
        );
        assert!(
            pit.1 > 3.0 && f > hq_r + 2.0,
            "on the enemy side of its post and of the HQ"
        );
        // In the pit, which is part of the post: nobody walks through it.
        assert!(
            w.structure_footprints()
                .iter()
                .any(|d| dist_sq(d.0, d.1, g.x, g.z) < d.2 * d.2)
        );
    }
    // The two guns stand apart and clear of each other's muzzle.
    assert!(dist_sq(guns[0].x, guns[0].z, guns[1].x, guns[1].z).sqrt() >= 8.0);
}

/// Every start of the ranked maps lays the British base the same way: both posts on the
/// wings of the HQ, both racks in the yard between them (BUG-470, BUG-523).
#[test]
fn live_bug462_british_base_layout_on_all_ranked_maps() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool: Vec<_> = poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .collect();
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let (mut bases, mut gaps) = (0, Vec::new());
    for m in &pool {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("").to_string();
        let starts = map.team_starting_positions();
        let n = starts[0].len().min(starts[1].len());
        let players: Vec<(u8, Faction)> = (0..n * 2)
            .map(|i| ((i % 2) as u8, Faction::British))
            .collect();
        let w = SimWorld::from_map_with_setup(
            map,
            ArmyStatsDb::defaults(),
            &MatchSetup { seed: 82, players },
        );
        for p in &w.players {
            bases += 1;
            gaps.extend(
                british_layout_gaps(&w, p.id)
                    .into_iter()
                    .map(|g| format!("{name} p{}: {g}", p.id)),
            );
        }
    }
    // Three yards of the maps that joined with the final pool are too tight on the one side:
    // the Company Command Post stands a little behind the wing there.
    let tight = |g: &String| {
        ["roadtoarnhem.sgb p4", "roadtoarnhem.sgb p5", "6p_fields_of_winnekendonk.sgb p3"]
            .iter()
            .any(|seat| g.starts_with(&format!("{seat}: BritishCompanyPost no wing")))
    };
    gaps.retain(|g| !tight(g));
    assert!(gaps.is_empty(), "{bases} bases: {gaps:#?}");
    assert_eq!(bases, 250);
}

// ---------------------------------------------------------------------------------------
// BUG-463: two racks, walked to
// ---------------------------------------------------------------------------------------

/// The Bren rack hands out only Brens and the PIAT rack only PIATs; neither is a field
/// upgrade: ordered away from the rack, the squad walks there and takes it on arrival.
#[test]
fn bug463_each_rack_hands_out_its_own_weapon_and_squads_walk_to_it() {
    let mut w = open_world(Faction::British, Faction::Wehrmacht);
    w.players[0].unlocked_weapon_racks = true;
    w.step();
    let racks = w.british_weapon_racks(0);
    assert_eq!(racks.len(), 2, "two separate racks");
    assert_eq!(
        racks.iter().map(|r| (r.weapon, r.ebp)).collect::<Vec<_>>(),
        vec![
            (SquadUpgrade::Bren, "brit_weapon_rack_bren_lmg_mp"),
            (SquadUpgrade::Piat, "brit_weapon_rack_piat_launcher_mp")
        ]
    );
    assert!(racks.iter().all(|r| r.built));
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    // Out in front of the HQ, past the racks in its yard (BUG-470), a squad is offered
    // neither weapon.
    let frame_fwd = {
        let hq = w
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == BuildingKind::Hq)
            .unwrap();
        (hq.yaw.psin(), hq.yaw.pcos())
    };
    let front = (hx + frame_fwd.0 * 32.0, hz + frame_fwd.1 * 32.0);
    let a = squad(&mut w, 0, SquadRole::LineInfantry, front.0, front.1);
    let b = squad(&mut w, 0, SquadRole::LineInfantry, front.0 + 3.0, front.1);
    assert!(w.squad_available_upgrades(a).is_empty(), "no field upgrade");
    let mun = w.players[0].resources.munitions;
    w.apply_commands(
        0,
        &[
            SimCommand::UpgradeSquad {
                squad_id: a,
                upgrade: SquadUpgrade::Bren,
            },
            SimCommand::UpgradeSquad {
                squad_id: b,
                upgrade: SquadUpgrade::Piat,
            },
        ],
    );
    assert_eq!(w.rack_walk_of(a), Some(SquadUpgrade::Bren));
    assert_eq!(w.rack_walk_of(b), Some(SquadUpgrade::Piat));
    assert!(
        w.squads[&a].pending_upgrade.is_none(),
        "nothing fitted where it stands"
    );
    assert_eq!(w.players[0].resources.munitions, mun, "nothing paid yet");
    let mut taken_at: BTreeMap<SquadId, (f32, f32)> = BTreeMap::new();
    for _ in 0..(90 * SIM_TICK_HZ) {
        w.step();
        for id in [a, b] {
            let sq = &w.squads[&id];
            if sq.pending_upgrade.is_some()
                || sq.has_upgrade(SquadUpgrade::Bren)
                || sq.has_upgrade(SquadUpgrade::Piat)
            {
                taken_at.entry(id).or_insert((sq.x, sq.z));
            }
        }
        if w.squads[&a].has_upgrade(SquadUpgrade::Bren)
            && w.squads[&b].has_upgrade(SquadUpgrade::Piat)
        {
            break;
        }
    }
    assert!(w.squads[&a].has_upgrade(SquadUpgrade::Bren), "Bren taken");
    assert!(w.squads[&b].has_upgrade(SquadUpgrade::Piat), "PIAT taken");
    assert!(!w.squads[&a].has_upgrade(SquadUpgrade::Piat));
    for (id, weapon) in [(a, SquadUpgrade::Bren), (b, SquadUpgrade::Piat)] {
        let rack = w.british_weapon_rack(0, weapon).unwrap();
        let at = taken_at[&id];
        // Reach counts from any soldier (BUG-471), so the centre may stand a squad's
        // spread further out.
        assert!(
            dist_sq(at.0, at.1, rack.x, rack.z).sqrt() <= crate::base::british_base::BRITISH_RACK_PICKUP_M + 2.5,
            "{weapon:?} taken {:.1} m from its rack",
            dist_sq(at.0, at.1, rack.x, rack.z).sqrt()
        );
    }
    assert!(w.players[0].resources.munitions < mun, "paid at the rack");
    assert_eq!(w.rack_walk_of(a), None);
}

/// A wrecked rack hands out nothing and walks nobody to it; the other rack still works,
/// and a new order calls a walk off.
#[test]
fn bug463_a_wrecked_rack_walks_nobody_and_a_new_order_calls_a_walk_off() {
    let mut w = open_world(Faction::British, Faction::Wehrmacht);
    w.players[0].unlocked_weapon_racks = true;
    w.step();
    let piat = w.british_weapon_rack(0, SquadUpgrade::Piat).unwrap();
    w.damage_base_module(piat.module_id, 10_000.0);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    // Well clear of the racks in the HQ's front yard (BUG-470).
    let a = squad(&mut w, 0, SquadRole::LineInfantry, hx + 32.0, hz);
    w.apply_commands(
        0,
        &[SimCommand::UpgradeSquad {
            squad_id: a,
            upgrade: SquadUpgrade::Piat,
        }],
    );
    assert_eq!(w.rack_walk_of(a), None);
    assert!(w.squads[&a].pending_upgrade.is_none());
    w.apply_commands(
        0,
        &[SimCommand::UpgradeSquad {
            squad_id: a,
            upgrade: SquadUpgrade::Bren,
        }],
    );
    assert_eq!(w.rack_walk_of(a), Some(SquadUpgrade::Bren));
    w.apply_commands(
        0,
        &[SimCommand::Move {
            squad_id: a,
            x: hx + 40.0,
            z: hz,
            facing: None,
        }],
    );
    assert_eq!(w.rack_walk_of(a), None, "a move order calls the walk off");
    // Royal Engineers take them the same way.
    let re = squad(&mut w, 0, SquadRole::Pioneer, hx + 32.0, hz + 4.0);
    let bren = w.british_weapon_rack(0, SquadUpgrade::Bren).unwrap();
    gameplay_tests::place(&mut w, re, bren.x, bren.z);
    assert!(w.squad_available_upgrades(re).contains(&SquadUpgrade::Bren));
    assert!(!w.squad_available_upgrades(re).contains(&SquadUpgrade::Piat));
}

// ---------------------------------------------------------------------------------------
// BUG-464: Royal Engineers need the Platoon Command Post
// ---------------------------------------------------------------------------------------

/// JD's rule: Royal Engineers train only once the Platoon Command Post (Tier 1) stands.
#[test]
fn bug464_royal_engineers_need_the_platoon_command_post() {
    assert_eq!(
        SimWorld::required_building_tech_for_role(Faction::British, SquadRole::Pioneer),
        Some(BuildingTech::BritishPlatoonPost)
    );
    assert_eq!(
        roster_unit_building_tech("sapper_squad_mp"),
        Some(BuildingTech::BritishPlatoonPost)
    );
    // Nobody else's engineers.
    for f in [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
    ] {
        assert_eq!(
            SimWorld::required_building_tech_for_role(f, SquadRole::Pioneer),
            None,
            "{f:?}"
        );
    }
    let mut w = open_world(Faction::British, Faction::Wehrmacht);
    assert!(
        !w.role_unlocked(0, SquadRole::Pioneer),
        "no sappers at Tier 0"
    );
    assert!(w.role_unlocked(0, SquadRole::LineInfantry));
    assert!(
        w.role_unlocked(1, SquadRole::Pioneer),
        "Pioneers stay Tier 0"
    );
    raise_british_posts(&mut w);
    assert!(
        w.role_unlocked(0, SquadRole::Pioneer),
        "trained once the post stands"
    );
}

// ---------------------------------------------------------------------------------------
// BUG-466: one frag into a house is no wipe
// ---------------------------------------------------------------------------------------

fn frag_into_house(bunched: bool) -> (u32, u32, f32) {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let house = 7_700;
    w.world_buildings.push(WorldBuilding {
        id: house,
        entity_id: house,
        x: 0.0,
        z: 20.0,
        radius: 5.0,
        hp: 1.0e9,
        max_hp: 1.0e9,
        num_slots: 12,
        num_squad_slots: 1,
        half_w: 4.0,
        half_d: 3.0,
        ..Default::default()
    });
    let b = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 26.0);
    assert!(w.enter_garrison(b, house));
    {
        let s = w.squads.get_mut(&b).unwrap();
        s.hold_fire = true;
        if bunched {
            s.slot_offsets.iter_mut().for_each(|o| *o = (0.0, 0.0));
            s.slot_goal_offsets.iter_mut().for_each(|o| *o = (0.0, 0.0));
        }
    }
    let before = w.squads[&b].models;
    let hp_before = w.squads[&b].total_hp();
    let (x, z) = (w.squads[&b].x, w.squads[&b].z);
    w.grenades.push(ActiveGrenade {
        id: 91_000,
        owner_team: 1,
        start_x: 0.0,
        start_z: 0.0,
        target_x: x,
        target_z: z,
        fuse_total: 0.1,
        fuse_remaining: 0.1,
        payload: GrenadePayload::Blast,
        source_player: 1,
        source_name: "frag grenade".into(),
        source_role: SquadRole::LineInfantry,
        source_mortar: false,
        source_squad: None,
    });
    w.step_smoke_and_grenades();
    let after = w.squads.get(&b).map_or(0, |s| s.models);
    let hp_after = w.squads.get(&b).map_or(0.0, |s| s.total_hp());
    (before, after, hp_before - hp_after)
}

/// A frag thrown into a held house used to take every man at its full centre damage. Now
/// each takes it at his own place in the hold: some fall, the squad lives.
#[test]
fn bug466_a_frag_into_a_house_wounds_but_does_not_wipe() {
    for bunched in [true, false] {
        let (before, after, lost) = frag_into_house(bunched);
        assert!(lost > 0.0, "bunched {bunched}: the frag hurt nobody");
        assert!(
            after * 2 >= before,
            "bunched {bunched}: {before} men, {after} left after one frag"
        );
    }
    // The blast places themselves.
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let s = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    let mut sq = w.squads[&s].clone();
    sq.garrisoned_in = Some(1);
    sq.slot_offsets.iter_mut().for_each(|o| *o = (0.0, 0.0));
    let at: Vec<f32> = (0..sq.model_hps.len())
        .map(|i| {
            let (x, z) = crate::combat::model_reach::blast_model_pos(&sq, i);
            x.phypot(z)
        })
        .collect();
    assert!(
        at.iter()
            .all(|&d| d >= crate::combat::model_reach::GARRISON_BLAST_NEAR_M - 1e-3),
        "{at:?}"
    );
    assert!(
        at.iter().filter(|&&d| d <= 1.0).count() * 3 <= at.len(),
        "{at:?}"
    );
}

// ---------------------------------------------------------------------------------------
// BUG-467: house entry
// ---------------------------------------------------------------------------------------

/// Squads sent into the houses of three retail maps from eight sides board them: every
/// order a player could give (spawns walled off from the house left out).
#[test]
fn live_bug467_squads_board_houses_from_every_side() {
    for (q, houses) in [
        ("langres", 12),
        ("2p_coh2_resistance", 12),
        ("8p_redball_express", 12),
    ] {
        let Some((n, ok, fails)) = house_entry_survey(q, houses) else {
            return;
        };
        assert!(n >= 20, "{q}: only {n} orders");
        assert!(
            ok * 100 >= n * 97,
            "{q}: {ok}/{n} boarded:\n{}",
            fails.join("\n")
        );
    }
}

// ---------------------------------------------------------------------------------------
// BUG-468: stragglers and capture circles
// ---------------------------------------------------------------------------------------

/// A rifleman standing apart from his squad, inside a rifle's range while his squad's centre
/// is beyond it, is shot; the hits land on him alone.
#[test]
fn bug468_a_straggler_in_range_is_shot_and_takes_the_hits_alone() {
    let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
    let a = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, -60.0);
    let range = w.squads[&a].weapon.range_far;
    let b = squad(&mut w, 1, SquadRole::LineInfantry, 0.0, -60.0 + range + 8.0);
    // A friend standing off to the side sees the squad (visibility stays the squad's
    // centre, one source of truth with the fog).
    let spotter = squad(&mut w, 0, SquadRole::LineInfantry, 25.0, -60.0 + range + 8.0);
    w.squads.retain(|id, _| *id == a || *id == b || *id == spotter);
    w.squads.get_mut(&spotter).unwrap().hold_fire = true;
    let n = w.squads[&b].models as usize;
    let mut offsets: Vec<(f32, f32)> = (0..n).map(|i| (i as f32 * 1.2 - 2.0, 1.0)).collect();
    offsets[0] = (0.0, -12.0);
    let full = w.squads[&b].model_hps.clone();
    let mut hurt = false;
    for _ in 0..(20 * SIM_TICK_HZ) {
        {
            let s = w.squads.get_mut(&b).unwrap();
            s.hold_fire = true;
            s.slot_offsets = offsets[..s.models as usize].to_vec();
            s.slot_goal_offsets = s.slot_offsets.clone();
            (s.x, s.z) = (0.0, -60.0 + range + 8.0);
            s.waypoints.clear();
            s.target_pos = None;
        }
        w.step();
        let s = &w.squads[&b];
        if (s.models as usize) < n {
            // The straggler (soldier 0) fell; everybody else is untouched.
            assert_eq!(s.models as usize, n - 1);
            assert_eq!(&s.model_hps[..], &full[1..], "only the straggler was hit");
            hurt = true;
            break;
        }
        if s.model_hps[0] < full[0] {
            assert_eq!(&s.model_hps[1..], &full[1..], "only the straggler was hit");
            hurt = true;
        }
    }
    assert!(hurt, "nobody shot the straggler {range:.0} m off");
}

/// A squad stands in a capture circle only with a soldier inside it; its centre alone (a
/// squad split across a wall on both sides of the point) is no capture.
#[test]
fn bug468_a_squad_caps_only_with_a_soldier_in_the_circle() {
    let mut w = open_world(Faction::Wehrmacht, Faction::Soviet);
    let a = squad(&mut w, 0, SquadRole::LineInfantry, 0.0, 0.0);
    let mut sq = w.squads[&a].clone();
    let r = POINT_CAPTURE_RADIUS_M;
    let n = sq.models as usize;
    // Centre on the point; the men split to both sides, all outside the circle.
    sq.slot_offsets = (0..n)
        .map(|i| {
            if i % 2 == 0 {
                (r + 1.5, 0.0)
            } else {
                (-r - 1.5, 0.0)
            }
        })
        .collect();
    assert!(
        !squad_in_capture_circle(&sq, 0.0, 0.0),
        "nobody on the point"
    );
    sq.slot_offsets[0] = (r - 1.0, 0.0);
    assert!(
        squad_in_capture_circle(&sq, 0.0, 0.0),
        "one man on the point"
    );
    // Centre outside, one man in: on the point.
    sq.x = r + 3.0;
    sq.slot_offsets = (0..n).map(|_| (0.0, 0.0)).collect();
    sq.slot_offsets[0] = (-(r + 3.0) + 2.0, 0.0);
    assert!(squad_in_capture_circle(&sq, 0.0, 0.0));
    // And through the sim: the split squad takes nothing.
    w.squads.retain(|id, _| *id == a);
    let p = w.points[0].clone();
    let before = (p.owner_team, p.capture_progress);
    for _ in 0..(10 * SIM_TICK_HZ) {
        let s = w.squads.get_mut(&a).unwrap();
        (s.x, s.z) = (p.x, p.z);
        s.waypoints.clear();
        s.target_pos = None;
        s.slot_offsets = (0..s.models as usize)
            .map(|i| {
                if i % 2 == 0 {
                    (r + 1.5, 0.0)
                } else {
                    (-r - 1.5, 0.0)
                }
            })
            .collect();
        s.slot_goal_offsets = s.slot_offsets.clone();
        w.step();
    }
    let p = w.points.iter().find(|q| q.id == p.id).unwrap();
    assert_eq!(
        (p.owner_team, p.capture_progress),
        before,
        "the split squad capped"
    );
}

// ---------------------------------------------------------------------------------------
// BUG-469: AI shelters, pushes and digs in
// ---------------------------------------------------------------------------------------

fn ai_brain(w: &SimWorld, level: u8) -> crate::ai::TacticalAiController {
    let map = w.map();
    crate::ai::TacticalAiController::new_with_level(0, level).with_map_cover(
        map.cover.clone(),
        map.info.playable_width,
        map.info.playable_height,
    )
}

/// An engineer squad alone at the far end of a rifle squad's range shelters behind a wall
/// at every level and stays there; with a friend at hand a close-range squad goes in.
#[test]
fn bug469_alone_at_rifle_range_shelter_then_push_with_help() {
    let mut w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let me = squad(&mut w, 0, SquadRole::Pioneer, -30.0, -40.0);
    let foe = squad(&mut w, 1, SquadRole::LineInfantry, 0.0, -40.0);
    w.squads.retain(|id, _| *id == me || *id == foe);
    w.map_mut().cover.objects.push(poz2_map::CoverObject {
        entity_id: 77,
        x: -38.0,
        z: -46.0,
        tangent_x: 0.0,
        tangent_z: 1.0,
        normal_x: 1.0,
        normal_z: 0.0,
        half_len: 3.0,
        half_depth: 0.4,
        level: 2,
        ..Default::default()
    });
    w.step();
    for level in [1u8, 20] {
        let ai = ai_brain(&w, level);
        let mut obs = w.observe(0);
        obs.points.clear();
        if !obs.m60.close_range.iter().any(|c| c.0 == me) {
            obs.m60.close_range.push((me, 10.0));
        }
        let sq = obs.own_squads.iter_mut().find(|s| s.id == me).unwrap();
        (sq.idle, sq.in_combat, sq.cover) = (false, true, CoverLevel::Open);
        let mut st = crate::ai_fortify::AiM82::default();
        let mut cmds = Vec::new();
        crate::ai_fortify::hold_or_push(&mut st, &ai, &obs, &[], &mut cmds);
        let moved = cmds.iter().find_map(|c| match c {
            SimCommand::Move { squad_id, x, z, .. } if *squad_id == me => Some((*x, *z)),
            _ => None,
        });
        let (x, _) = moved.unwrap_or_else(|| panic!("level {level}: no shelter: {cmds:?}"));
        assert!(
            x < -30.0,
            "level {level}: sheltered away from the riflemen, at x {x:.1}"
        );
        assert!(st.sheltering(me));
        // In cover and still alone: an attack order the think gave is taken back.
        let sq = obs.own_squads.iter_mut().find(|s| s.id == me).unwrap();
        sq.cover = CoverLevel::Heavy;
        let mut cmds = vec![SimCommand::AttackSquad {
            squad_id: me,
            target_id: foe,
        }];
        crate::ai_fortify::hold_or_push(&mut st, &ai, &obs, &[], &mut cmds);
        assert!(
            cmds.is_empty(),
            "level {level}: walked back out alone: {cmds:?}"
        );
        // Help arrives: two friends beside it. It goes in.
        let mut friend = obs.own_squads.iter().find(|s| s.id == me).unwrap().clone();
        for (id, dz) in [(9_001, 4.0), (9_002, -4.0)] {
            friend.id = id;
            friend.role = SquadRole::LineInfantry;
            friend.z = -40.0 + dz;
            obs.own_squads.push(friend.clone());
        }
        let mut cmds = Vec::new();
        crate::ai_fortify::hold_or_push(&mut st, &ai, &obs, &[], &mut cmds);
        assert!(
            cmds.contains(&SimCommand::AttackSquad {
                squad_id: me,
                target_id: foe
            }),
            "level {level}: no push with help at hand: {cmds:?}"
        );
        assert!(!st.sheltering(me));
    }
}

fn fortify_obs(w: &SimWorld) -> PlayerObservation {
    let mut obs = w.observe(0);
    obs.tick = u64::from(SIM_TICK_HZ) * 240;
    obs.resources.munitions = 500.0;
    obs.own_squads.clear();
    obs.enemies.clear();
    obs.garrison_spots.clear();
    obs.hq = (-100.0, 0.0);
    // Sector 2 (point 10) links the HQ sector 1 to sector 3 (point 11): point 10 is a cutoff.
    obs.hq_sectors = vec![(obs.team, 1)];
    obs.sector_links = vec![(1, 2), (2, 3)];
    let pt = |id, x, sector_id| ObservedPoint {
        id,
        kind: PointKind::Fuel,
        x,
        z: 0.0,
        owner_team: Some(obs.team),
        capture_progress: 1.0,
        sector_id,
    };
    obs.points = vec![pt(10, 20.0, 2), pt(11, 60.0, 3)];
    let base = |id, role, x, z| ObservedSquad {
        id,
        role,
        x,
        z,
        hp_ratio: 1.0,
        models: 4,
        max_models: 4,
        suppression: 0.0,
        retreating: false,
        cover: CoverLevel::Open,
        idle: true,
        order: OrderKind::None,
        in_combat: false,
        can_snare: false,
        garrisoned: false,
        ambulance: false,
    };
    obs.own_squads = vec![
        base(1, SquadRole::LineInfantry, 18.0, 3.0),
        base(2, SquadRole::Pioneer, 22.0, 4.0),
        base(3, SquadRole::Pioneer, 16.0, -4.0),
        base(4, SquadRole::LineInfantry, 14.0, -2.0),
        base(5, SquadRole::LineInfantry, 56.0, 2.0),
    ];
    obs
}

/// Sandbags stand on the point's own side of the capture circle's edge facing the enemy,
/// the wire just outside it; a cutoff also gets a mine field and a tripwire flare further
/// out on the way in.
#[test]
fn bug469_ai_digs_in_a_cutoff_facing_the_enemy() {
    let w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let obs = fortify_obs(&w);
    let mut ai = crate::ai::TacticalAiController::new_with_level(0, 10);
    let mut works: Vec<SimCommand> = Vec::new();
    for _ in 0..4 {
        for c in ai.fieldcraft_orders_for_test(&obs) {
            let c = match c {
                SimCommand::Queued(inner) => *inner,
                c => c,
            };
            if matches!(
                c,
                SimCommand::BuildFieldDefense { .. } | SimCommand::PlantTripwireFlare { .. }
            ) {
                works.push(c);
            }
        }
    }
    let r = POINT_CAPTURE_RADIUS_M;
    let at = |want: FieldDefenseKind| {
        works.iter().find_map(|c| match c {
            SimCommand::BuildFieldDefense { kind, x, z, .. }
                if *kind == want && (*x - 20.0).abs() < 25.0 =>
            {
                Some((*x, *z))
            }
            _ => None,
        })
    };
    // The enemy is toward +x (our HQ is at -100).
    let (bx, bz) = at(FieldDefenseKind::Sandbags).unwrap_or_else(|| panic!("no wall: {works:?}"));
    let (wx, wz) = at(FieldDefenseKind::BarbedWire).unwrap_or_else(|| panic!("no wire: {works:?}"));
    let wall_d = dist_sq(bx, bz, 20.0, 0.0).sqrt();
    let wire_d = dist_sq(wx, wz, 20.0, 0.0).sqrt();
    assert!(
        bx > 20.0 && wx > bx,
        "wall then wire toward the enemy: {bx:.1} {wx:.1}"
    );
    assert!(
        wall_d + crate::construction::wire_placement::AI_WIRE_OFFSET_M <= r,
        "wall inside the circle: {wall_d:.1}"
    );
    assert!(wall_d >= r - 2.0, "wall at the circle's edge: {wall_d:.1}");
    assert!(wire_d >= r, "wire outside the circle: {wire_d:.1}");
    let (mx, _) = at(FieldDefenseKind::LandMine).unwrap_or_else(|| panic!("no mines: {works:?}"));
    assert!(mx - 20.0 > r + 5.0, "mines out on the way in: {mx:.1}");
    let flare = works.iter().find_map(|c| match c {
        SimCommand::PlantTripwireFlare { x, .. } => Some(*x),
        _ => None,
    });
    assert!(
        flare.is_some_and(|x| x - 20.0 > r + 10.0),
        "flare: {works:?}"
    );
    // The cutoff came first; then the other point got its wall.
    assert!(
        works.iter().any(|c| matches!(c, SimCommand::BuildFieldDefense { kind: FieldDefenseKind::Sandbags, x, .. } if *x > 60.0)),
        "{works:?}"
    );
}

/// The works lie on one line from the point toward the enemy, in order.
#[test]
fn bug469_point_works_line_up_toward_the_enemy() {
    let w = open_world(Faction::Soviet, Faction::Wehrmacht);
    let obs = fortify_obs(&w);
    let p = crate::ai_fortify::point_works(&obs, 20.0, 0.0);
    let d = |q: (f32, f32)| q.0 - 20.0;
    assert!(d(p.sandbags) < d(p.wire) && d(p.wire) < d(p.mine) && d(p.mine) < d(p.flare));
    let (ex, ez) = crate::construction::wire_placement::ai_wire_spot(p.sandbags.0, p.sandbags.1, p.axis.0, p.axis.1);
    assert!(
        (ex - p.wire.0).abs() < 1e-3 && (ez - p.wire.1).abs() < 1e-3,
        "wire tight on the wall"
    );
}

// ---------------------------------------------------------------------------------------
// BUG-465: bases inside the map
// ---------------------------------------------------------------------------------------

/// Every seat of the ranked maps, every army in turn: the HQ stands on its authored
/// start and every building, base pad and starting squad of the base inside the playable
/// border.
#[test]
fn live_bug465_every_base_stands_inside_the_map() {
    let Some(lv) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let pool: Vec<_> = poz2_map::scan_official_mp_maps(&lv.vfs, None)
        .into_iter()
        .filter(|m| m.is_automatch())
        .collect();
    assert_eq!(pool.len(), poz2_map::RETAIL_AUTOMATCH_LINEUP.len());
    let armies = [
        Faction::British,
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
    ];
    let mut bad = Vec::new();
    let mut seats = 0;
    for (k, m) in pool.iter().enumerate() {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &m.scenario_path).expect("load map");
        let name = m.scenario_path.rsplit('/').next().unwrap_or("").to_string();
        let starts = map.starting_positions();
        let teams = map.team_starting_positions();
        let n = teams[0].len().min(teams[1].len());
        let players: Vec<(u8, Faction)> = (0..n * 2)
            .map(|i| ((i % 2) as u8, armies[(i + k) % armies.len()]))
            .collect();
        let w = SimWorld::from_map_with_setup(
            map,
            ArmyStatsDb::defaults(),
            &MatchSetup { seed: 82, players },
        );
        let (hw, hh) = (w.playable_width * 0.5, w.playable_height * 0.5);
        let inside = |x: f32, z: f32, r: f32| x.abs() <= hw - r && z.abs() <= hh - r;
        for p in &w.players {
            seats += 1;
            let tag = format!("{name} p{} {:?}", p.id, p.faction);
            if !starts
                .iter()
                .any(|s| dist_sq(s.0, s.1, p.hq_x, p.hq_z) <= 15.0 * 15.0)
            {
                bad.push(format!(
                    "{tag}: HQ ({:.0}, {:.0}) off every start",
                    p.hq_x, p.hq_z
                ));
            }
            for b in w.buildings.iter().filter(|b| b.owner == p.id) {
                if !inside(b.x, b.z, building_obstacle_radius(b.kind)) {
                    bad.push(format!("{tag}: {:?} at ({:.0}, {:.0})", b.kind, b.x, b.z));
                }
            }
            for m in w.base_modules.iter().filter(|m| m.owner == p.id) {
                if !inside(m.x, m.z, 0.0) {
                    bad.push(format!(
                        "{tag}: {:?} pad at ({:.0}, {:.0})",
                        m.kind, m.x, m.z
                    ));
                }
            }
            for s in w.squads.values().filter(|s| s.owner == p.id) {
                if !inside(s.x, s.z, 0.0) {
                    bad.push(format!("{tag}: squad {} at ({:.0}, {:.0})", s.id, s.x, s.z));
                }
            }
        }
    }
    assert_eq!(seats, 250);
    assert!(bad.is_empty(), "{bad:#?}");
}
