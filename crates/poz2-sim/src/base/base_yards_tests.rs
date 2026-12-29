//! Milestone 85 gates: the US Forces and British bases against the two retail base stamps
//! (BUG-521 to BUG-524).
use poz2_map::portable_math::PortableMath;
use crate::movement::infantry_gait_tests::{gap, go, men, stand, steps, world};
use crate::*;
use crate::base::base_modules::BaseModuleKind as K;

/// One object of a retail base stamp in the engine's axes: `+Z` out of the base, `x` toward
/// the left hand of someone who looks out of it, `yaw` its model's (radians, `0` = `+Z`).
struct Stamped {
    ebp: String,
    at: (f32, f32),
    yaw: f32,
}

/// The objects of a base stamp: one `DATAENTY` chunk each, holding its blueprint, its model
/// and a 4 by 3 matrix (Relic's `z` runs the other way).
fn stamp(lv: &combat::veterancy_and_ballistics_tests::Live, name: &str) -> Vec<Stamped> {
    let path = format!("data/art/stamps/{name}.stamp");
    let b = lv.vfs.read(&path).expect(&path);
    let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize;
    let f32_at = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    let mut out = Vec::new();
    for i in 0..b.len().saturating_sub(8) {
        if &b[i..i + 8] != b"DATAENTY" {
            continue;
        }
        let mut p = i + 20 + u32_at(i + 16) + 8 + 1;
        let n = u32_at(p);
        let ebp = String::from_utf8_lossy(&b[p + 4..p + 4 + n]).replace('\\', "/");
        p += 4 + n;
        p += 4 + u32_at(p);
        let m = |k: usize| f32_at(p + 4 * k);
        out.push(Stamped {
            ebp: ebp.rsplit('/').next().unwrap_or(&ebp).to_string(),
            at: (m(9), -m(11)),
            yaw: m(6).patan2(-m(8)),
        });
    }
    out
}

fn find<'a>(all: &'a [Stamped], ebp: &str) -> &'a Stamped {
    all.iter()
        .find(|s| s.ebp.starts_with(ebp))
        .unwrap_or_else(|| panic!("{ebp} in the stamp"))
}

fn turned(yaw: f32, want: f32, within_deg: f32) -> bool {
    wrap_angle(yaw - want).abs() <= within_deg.to_radians()
}

/// The British yard is the retail stamp's: the wings, the racks between them, their headings
/// and the 25-pounders in their pits.
#[test]
fn live_bug523_the_british_yard_is_the_retail_stamp() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let all = stamp(&lv, "british_base");
    let hq = find(&all, "british_hq_truck_mp").at;
    let from_hq = |ebp: &str| {
        let s = find(&all, ebp);
        ((s.at.0 - hq.0, s.at.1 - hq.1), s.yaw)
    };
    for (kind, ebp) in [
        (K::BritishPlatoonPost, "british_building_1"),
        (K::BritishWeaponRack, "brit_weapon_rack_bren_lmg_mp"),
        (K::BritishPiatRack, "brit_weapon_rack_piat_launcher_mp"),
    ] {
        let (at, yaw) = from_hq(ebp);
        assert!(gap(kind.pad_offset(), at) < 0.02, "{kind:?}: retail {at:?}");
        // The headquarters and the posts are drawn half round (BUG-480), as retail has them.
        let half_round = if kind.building().is_some() {
            std::f32::consts::PI
        } else {
            0.0
        };
        assert!(
            turned(kind.pad_turn() + half_round, yaw, 0.1),
            "{kind:?}: retail {yaw}"
        );
    }
    assert!(turned(
        std::f32::consts::PI,
        find(&all, "british_hq_truck_mp").yaw,
        0.1
    ));

    // The Company Post covers the ground it has in retail (`simbox`), the other way round:
    // its gun on the enemy side (JD, BUG-470).
    let (at, yaw) = from_hq("british_building_2");
    assert!(turned(yaw, 0.0, 0.1));
    let file = lv.rgd(&lv.ebps["british_building_2_mp"]);
    let simbox = file
        .root
        .get("entity_blueprint_ext")
        .and_then(|v| v.as_table())
        .unwrap();
    let simbox = simbox.get("simbox").and_then(|v| v.as_table()).unwrap();
    let axis = |t: &poz2_rgd::RgdTable, key: &str, hash: u32| {
        let v = t.get(key).and_then(|v| v.as_table()).unwrap();
        v.entries
            .iter()
            .find(|e| e.key_hash == hash)
            .and_then(|e| e.value.as_f32())
            .unwrap()
    };
    const RGD_Z: u32 = 0x433a_c680;
    let half = axis(simbox, "scale", RGD_Z);
    let mid = at.1 + axis(simbox, "offset", RGD_Z);
    let ours = SimWorld::m85_post_discs(
        K::BritishCompanyPost,
        K::BritishCompanyPost.pad_offset(),
        0.0,
    );
    let back = ours.iter().map(|d| d.1 - d.2).fold(f32::MAX, f32::min);
    let front = ours.iter().map(|d| d.1 + d.2).fold(f32::MIN, f32::max);
    assert!(
        (back - (mid - half)).abs() < 0.5 && (front - (mid + half)).abs() < 0.5,
        "{back:.1}..{front:.1}, retail {:.1}..{:.1}",
        mid - half,
        mid + half
    );
    assert!((K::BritishCompanyPost.pad_offset().0 - at.0).abs() < 0.5);
}

/// The US Forces yard has every post, the racks and the two nests on the side where the retail
/// stamp has them and turned as they are there.
#[test]
fn live_bug522_the_us_yard_follows_the_retail_stamp() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let all = stamp(&lv, "aefbasestamp");
    for (kind, ebp) in [
        (K::UsfPlatoonPost, "armored_rifle_command"),
        (K::UsfCompanyPost, "company_weapons_pool"),
        (K::UsfBattalionPost, "armor_command"),
    ] {
        let s = find(&all, ebp);
        let ours = kind.pad_offset();
        assert!(
            turned(kind.pad_turn(), s.yaw, 0.1),
            "{kind:?}: retail {:.1}",
            s.yaw.to_degrees()
        );
        assert!(
            ours.0.signum() == s.at.0.signum() && ours.1.signum() == s.at.1.signum(),
            "{kind:?} at {ours:?}, retail {:?}",
            s.at
        );
        assert!(
            turned(ours.0.patan2(ours.1), s.at.0.patan2(s.at.1), 25.0),
            "{kind:?}"
        );
    }
    let racks: Vec<&Stamped> = all
        .iter()
        .filter(|s| s.ebp.contains("weapon_rack") && s.at.0 < -5.0)
        .collect();
    assert_eq!(racks.len(), 2, "the BAR and the bazooka rack");
    let yaw = (racks[0].yaw + racks[1].yaw) / 2.0;
    let mid = (
        (racks[0].at.0 + racks[1].at.0) / 2.0,
        (racks[0].at.1 + racks[1].at.1) / 2.0,
    );
    let ours = K::UsfWeaponRack.pad_offset();
    assert!(
        turned(K::UsfWeaponRack.pad_turn(), yaw, 1.0) && gap(ours, mid) < 2.0,
        "{mid:?}"
    );
    let nests: Vec<&Stamped> = all.iter().filter(|s| s.ebp.contains("nest")).collect();
    assert_eq!(nests.len(), 2);
    for n in nests {
        assert!(
            base::usf_base::USF_INNER_PILLBOX_SITES[..2]
                .iter()
                .any(|&p| gap(p, n.at) < 0.6),
            "a nest at {:?}",
            n.at
        );
    }
}

/// The whole of `pid`'s base looks where its start does: the headquarters, and each post, rack
/// and later building by its own turn from it.
#[test]
fn live_bug521_every_base_looks_where_its_start_does() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let armies = [Faction::UsForces, Faction::British, Faction::Soviet];
    let (mut bases, mut on_their_pads, mut pads) = (0, 0, 0);
    let mut elsewhere = std::collections::BTreeMap::<String, u32>::new();
    let mut nests = [0; base::usf_base::USF_INNER_PILLBOXES + 1];
    for (path, name) in movement::solid_props_tests::ranked_pool(&lv.vfs) {
        let map = ScenarioMap::load_from_vfs(&lv.vfs, &path).unwrap();
        let starts = map.team_starting_positions();
        let n = starts[0].len().min(starts[1].len());
        for army in armies {
            let players = (0..n * 2).map(|i| ((i % 2) as u8, army)).collect();
            let w = SimWorld::from_map_with_setup(
                map.clone(),
                ArmyStatsDb::defaults(),
                &MatchSetup { seed: 85, players },
            );
            for p in &w.players {
                bases += 1;
                let front = w.base_front(p.id);
                let authored = w
                    .map
                    .start_front(p.hq_x, p.hq_z)
                    .expect("an authored start");
                assert!(turned(front, authored, 0.01), "{name}: {army:?}");
                for m in w.base_modules.iter().filter(|m| m.owner == p.id) {
                    pads += 1;
                    assert!(
                        turned(m.yaw, front + m.kind.pad_turn(), 0.01),
                        "{name}: {:?}",
                        m.kind
                    );
                    let (dx, dz) = formation::rotate_local(m.kind.pad_offset(), front);
                    if gap((m.x, m.z), (p.hq_x + dx, p.hq_z + dz)) < 0.05 {
                        on_their_pads += 1;
                    } else {
                        *elsewhere.entry(format!("{:?}", m.kind)).or_default() += 1;
                    }
                }
                if army == Faction::UsForces {
                    let own =
                        |b: &&PlacedBuilding| b.owner == p.id && w.m79_is_usf_inner_pillbox(b);
                    nests[w.buildings.iter().filter(own).count()] += 1;
                }
            }
        }
    }
    eprintln!(
        "BUG-521: {bases} bases, {on_their_pads} of {pads} pads in their place, {elsewhere:?}, \
         bases by nests in the ring {nests:?}"
    );
    assert_eq!(bases, 3 * 250);
    assert!(
        on_their_pads * 100 >= pads * 90,
        "{on_their_pads} of {pads}: {elsewhere:?}"
    );
}

/// Soldiers go round the ends of a British post, 15 m long, and round a US Forces post whose
/// officer has not been called yet. They walked through both.
#[test]
fn bug524_nobody_walks_through_a_post() {
    for army in [Faction::British, Faction::UsForces] {
        let mut w = world(army, Faction::Wehrmacht);
        w.players[0].resources.manpower = 5000.0;
        if army == Faction::British {
            for upgrade in [
                TechUpgrade::BritishPlatoonPost,
                TechUpgrade::BritishCompanyPost,
            ] {
                w.apply_commands(0, &[SimCommand::ResearchUpgrade { upgrade }]);
                steps(&mut w, 120 * SIM_TICK_HZ as usize);
            }
        }
        let front = w.base_front(0);
        let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
        let at = |side: f32, fwd: f32| {
            let (dx, dz) = formation::rotate_local((side, fwd), front);
            (hx + dx, hz + dz)
        };
        // Across each post, a line at a time along its length.
        let posts: Vec<K> = w
            .base_modules
            .iter()
            .filter(|m| m.owner == 0)
            .map(|m| m.kind)
            .collect();
        let mut walked = 0;
        for kind in posts.into_iter().filter(|k| k.building().is_some()) {
            let pad = kind.pad_offset();
            let walls = SimWorld::m85_post_discs(kind, at(pad.0, pad.1), front);
            let lines: &[f32] = match kind {
                K::BritishPlatoonPost => &[-6.5, 0.0, 5.0],
                K::BritishCompanyPost => &[0.0, 5.0, 9.5],
                _ => &[0.0],
            };
            for &along in lines {
                let from = at(pad.0 + 13.0 * pad.0.signum(), pad.1 + along);
                let to = at(pad.0 - 5.7 * pad.0.signum(), pad.1 + along);
                if w.nav.is_blocked_world(from.0, from.1) {
                    continue;
                }
                walked += 1;
                let id = stand(&mut w, 0, SquadRole::LineInfantry, from, front);
                go(&mut w, id, to.0, to.1, None);
                for _ in 0..30 * SIM_TICK_HZ {
                    w.step();
                    for m in men(&w, id) {
                        let depth = walls
                            .iter()
                            .map(|d| d.2 - gap(m, (d.0, d.1)))
                            .fold(f32::MIN, f32::max);
                        assert!(
                            depth < 0.35,
                            "{kind:?} at {along}: a man {depth:.1} m inside it"
                        );
                    }
                    if w.squads[&id].target_pos.is_none() {
                        break;
                    }
                }
                let sq = &w.squads[&id];
                assert!(
                    gap((sq.x, sq.z), to) < 4.0,
                    "{kind:?} at {along}: it gets round"
                );
                w.squads.remove(&id);
            }
        }
        assert!(walked >= 3, "{army:?}: {walked} walks");
    }
}

/// What a British wing trains comes out into the yard between the two.
#[test]
fn bug523_the_british_posts_open_on_their_yard() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    w.players[0].resources.manpower = 5000.0;
    for upgrade in [
        TechUpgrade::BritishPlatoonPost,
        TechUpgrade::BritishCompanyPost,
    ] {
        w.apply_commands(0, &[SimCommand::ResearchUpgrade { upgrade }]);
        steps(&mut w, 120 * SIM_TICK_HZ as usize);
    }
    let front = w.base_front(0);
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    for kind in [BuildingKind::Barracks, BuildingKind::MotorPool] {
        let b = w
            .buildings
            .iter()
            .find(|b| b.owner == 0 && b.kind == kind)
            .unwrap();
        let bid = b.id;
        let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        w.m85_come_out(id, bid);
        let sq = &w.squads[&id];
        let (dx, dz) = (sq.x - hx, sq.z - hz);
        let side = dx * front.pcos() - dz * front.psin();
        let fwd = dx * front.psin() + dz * front.pcos();
        assert!(
            side.abs() < 8.0 && (2.0..11.0).contains(&fwd),
            "{kind:?}: ({side:.1}, {fwd:.1})"
        );
        let discs = w.structure_footprints();
        for m in men(&w, id) {
            assert!(
                discs.iter().all(|d| gap(m, (d.0, d.1)) > d.2),
                "{kind:?}: a man in a wall"
            );
        }
        w.squads.remove(&id);
    }
}

/// BUG-616: the pad of a British command post is taken. Raised elsewhere beside the headquarters
/// it has room for its whole length and leaves the other post its pad: only the disc round its
/// middle was looked at, and with rubble on its own pad the Platoon Post took the Company's.
#[test]
fn bug616_a_post_without_its_pad_leaves_the_other_one_alone() {
    use BuildingKind as B;
    let mut moved = 0;
    let bare = world(Faction::British, Faction::Wehrmacht);
    let pad = |w: &SimWorld, kind: K| {
        let m = w
            .base_modules
            .iter()
            .find(|m| m.owner == 0 && m.kind == kind);
        m.map(|m| (m.x, m.z)).expect("a pad")
    };
    let spots = (0..12).flat_map(|k| [2.0f32, 6.0].map(|r| (k as f32 * 0.524, r)));
    for (at, blocked) in
        spots.flat_map(|s| [K::BritishPlatoonPost, K::BritishCompanyPost].map(|kind| (s, kind)))
    {
        let mut w = bare.clone();
        let (x, z) = pad(&w, blocked);
        w.building_rubbles.push(BuildingRubble {
            id: 77,
            x: x + at.0.psin() * at.1,
            z: z + at.0.pcos() * at.1,
            yaw: 0.0,
            radius: 5.0,
            faction: None,
            is_world_building: false,
            defense_id: None,
        });
        w.raise_british_post(0, TechUpgrade::BritishPlatoonPost);
        w.raise_british_post(0, TechUpgrade::BritishCompanyPost);
        let posts: Vec<_> = (w.buildings.iter())
            .filter(|b| b.owner == 0 && matches!(b.kind, B::Barracks | B::MotorPool))
            .cloned()
            .collect();
        assert_eq!(posts.len(), 2);
        let discs = |b: &PlacedBuilding| {
            let own = (b.x, b.z, building_obstacle_radius(b.kind));
            std::iter::once(own)
                .chain(w.m85_post_wings(b))
                .collect::<Vec<_>>()
        };
        let (a, b) = (discs(&posts[0]), discs(&posts[1]));
        for p in &a {
            for q in &b {
                let room = gap((p.0, p.1), (q.0, q.1)) - p.2 - q.2;
                assert!(room >= 0.0, "{room:.1} m between {p:?} and {q:?}");
            }
        }
        let off = |b: &PlacedBuilding| {
            let own = w
                .base_modules
                .iter()
                .find(|m| m.owner == 0 && m.kind.building() == Some(b.kind));
            own.is_none_or(|m| gap((m.x, m.z), (b.x, b.z)) > 1.0)
        };
        let away = posts.iter().filter(|b| off(b)).count();
        assert!(away <= 1, "the one took the other's pad");
        moved += away;
    }
    assert!(moved >= 24, "{moved} posts beside their pads");
}

/// BUG-616: what a British post trains comes out in sight of its door, where there is room to
/// turn. The post's own wings counted as standing in the way of every spot.
#[test]
fn bug616_a_posts_own_wings_do_not_hide_its_yard() {
    let mut w = world(Faction::British, Faction::Wehrmacht);
    w.raise_british_post(0, TechUpgrade::BritishPlatoonPost);
    w.raise_british_post(0, TechUpgrade::BritishCompanyPost);
    let posts: Vec<_> = (w.buildings.iter())
        .filter(|b| b.owner == 0)
        .filter(|b| matches!(b.kind, BuildingKind::Barracks | BuildingKind::MotorPool))
        .cloned()
        .collect();
    assert_eq!(posts.len(), 2);
    for b in &posts {
        let (yaw, _) = w.m85_door(b);
        let out = building_obstacle_radius(b.kind) + 3.0;
        let at = (b.x + yaw.psin() * out, b.z + yaw.pcos() * out);
        let spot = w.m85_drive_out((b.x, b.z), at, crate::pathing::NavAgent::Wheeled);
        let room = w
            .vehicle_footprints()
            .iter()
            .map(|d| gap((d.0, d.1), spot) - d.2)
            .fold(f32::MAX, f32::min);
        assert!(
            room >= 3.99,
            "{:?}: {room:.1} m of room at {spot:?}",
            b.kind
        );
    }
}
