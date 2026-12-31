//! Issue #93: no two soldiers in one another.

use super::elbow_floor::MAN_FLOOR_M;
use super::infantry_gait_tests::{gap, go, men, set_down, stand, world};
use crate::*;
use poz2_map::portable_math::PortableMath;

/// The two nearest men of `ids`, and how far apart they stand.
fn nearest(w: &SimWorld, ids: &[SquadId]) -> f32 {
    let all: Vec<(f32, f32)> = ids.iter().flat_map(|&id| men(w, id)).collect();
    let mut best = f32::INFINITY;
    for i in 0..all.len() {
        for k in 0..i {
            best = best.min(gap(all[i], all[k]));
        }
    }
    best
}

fn steps(w: &mut SimWorld, n: u32) {
    for _ in 0..n {
        w.step();
    }
}

/// Nobody shoots: only where they stand is looked at.
fn cease_fire(w: &mut SimWorld) {
    for s in w.squads.values_mut() {
        s.hold_fire = true;
        s.shot_cooldown = 1e6;
    }
}

/// Squads put down on one point, of one side or of both, do not stay in each other.
#[test]
fn issue93_squads_on_one_spot_come_apart() {
    for owners in [&[0u8, 0][..], &[0, 1], &[0, 0, 0, 0], &[0, 1, 0, 1]] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let ids: Vec<SquadId> = owners
            .iter()
            .map(|&o| stand(&mut w, o, SquadRole::LineInfantry, (0.0, 0.0), 0.0))
            .collect();
        cease_fire(&mut w);
        steps(&mut w, 40);
        let ids: Vec<SquadId> = ids.into_iter().filter(|id| w.squads.contains_key(id)).collect();
        let near = nearest(&w, &ids);
        assert!(near >= MAN_FLOOR_M - 0.01, "{owners:?}: {near:.2} m");
    }
}

/// All men of a squad on one spot: apart again within the second.
#[test]
fn issue93_a_squad_does_not_collapse_into_one_man() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let id = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, 0.0), 0.0);
    w.squads.get_mut(&id).unwrap().slot_offsets.fill((0.0, 0.0));
    steps(&mut w, 8);
    let near = nearest(&w, &[id]);
    assert!(near >= MAN_FLOOR_M - 0.01, "{near:.2} m");
}

/// Two squads told to go to one place, one after the other: they stand apart there, and once
/// they do nobody stirs.
#[test]
fn issue93_two_squads_sent_to_one_place_stand_still_beside_each_other() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let a = stand(&mut w, 0, SquadRole::LineInfantry, (-15.0, 0.0), 0.0);
    let b = stand(&mut w, 0, SquadRole::LineInfantry, (15.0, 0.0), 0.0);
    go(&mut w, a, 0.0, 0.0, Some(0.0));
    steps(&mut w, 24);
    go(&mut w, b, 0.0, 0.0, Some(0.0));
    steps(&mut w, 25 * SIM_TICK_HZ);
    let was = [men(&w, a), men(&w, b)];
    for _ in 0..40 {
        w.step();
        let near = nearest(&w, &[a, b]);
        assert!(near >= MAN_FLOOR_M - 0.01, "{near:.2} m");
    }
    for (id, was) in [a, b].into_iter().zip(was) {
        for (now, was) in men(&w, id).into_iter().zip(was) {
            assert!(gap(now, was) < 0.02, "squad {id}: a man went {:.2} m", gap(now, was));
        }
    }
}

/// Pushed together against a building nobody is pushed into it.
#[test]
fn issue93_nobody_is_pushed_into_a_wall() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    w.world_buildings.push(WorldBuilding {
        id: 9301,
        entity_id: 9301,
        x: 0.0,
        z: 6.0,
        radius: 5.0,
        hp: 1e6,
        max_hp: 1e6,
        half_w: 5.0,
        half_d: 5.0,
        ..Default::default()
    });
    w.bake_house_nav();
    let ids = [(-0.5, 0.2), (0.5, 0.2), (0.0, 0.0)]
        .map(|at| stand(&mut w, 0, SquadRole::LineInfantry, at, 0.0));
    let within = garrison::house_footprints::HouseBox::of(w.world_buildings.last().unwrap());
    for n in 0..60 {
        w.step();
        if n < 8 {
            continue;
        }
        for id in ids {
            for m in men(&w, id) {
                assert!(!within.holds(m), "tick {n}: a man of {id} in the house at {m:?}");
            }
        }
    }
    let near = nearest(&w, &ids);
    assert!(near >= MAN_FLOOR_M - 0.01, "{near:.2} m");
}

/// Two squads that meet head on, at a run and crawling under fire, get past each other.
#[test]
fn issue93_squads_that_meet_get_past_each_other() {
    for crawling in [false, true] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let a = stand(&mut w, 0, SquadRole::LineInfantry, (-10.0, 0.0), 1.57);
        let b = stand(&mut w, 0, SquadRole::LineInfantry, (10.0, 0.0), -1.57);
        go(&mut w, a, 10.0, 0.0, None);
        go(&mut w, b, -10.0, 0.0, None);
        for _ in 0..60 * SIM_TICK_HZ {
            if crawling {
                for id in [a, b] {
                    let sq = w.squads.get_mut(&id).unwrap();
                    sq.suppression = 0.5;
                    sq.suppression_status = SuppressionStatus::Suppressed;
                }
            }
            w.step();
        }
        let at = |id: SquadId| w.squads[&id].x;
        assert!(at(a) > 8.0 && at(b) < -8.0, "{crawling}: {:.1} and {:.1}", at(a), at(b));
    }
}

/// Men in a house and aboard a vehicle are where their house and their vehicle put them.
#[test]
fn issue93_men_under_a_roof_are_left_alone() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let ids = [0.0, 0.0].map(|x| stand(&mut w, 0, SquadRole::LineInfantry, (x, 0.0), 0.0));
    w.squads.get_mut(&ids[0]).unwrap().garrisoned_in = Some(9302);
    w.squads.get_mut(&ids[1]).unwrap().boarded_in = Some(9303);
    let was = ids.map(|id| w.squads[&id].slot_offsets.clone());
    w.step_men_apart();
    assert_eq!(ids.map(|id| w.squads[&id].slot_offsets.clone()), was);
}

/// The same crowd in two worlds goes the same way, and so does one that was saved half way.
#[test]
fn issue93_a_crowd_parts_the_same_way_every_time() {
    let build = || {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        for k in 0..6 {
            let at = (k as f32 * 0.3, 0.0);
            let id = stand(&mut w, k % 2, SquadRole::LineInfantry, at, 0.0);
            set_down(&mut w, id, at, 0.0);
            go(&mut w, id, 0.0, 12.0, None);
        }
        w
    };
    let (mut a, mut b) = (build(), build());
    for n in 0..80 {
        a.step();
        b.step();
        assert_eq!(a.state_hash(), b.state_hash(), "tick {n}");
    }
    let bytes = a.snapshot_bytes().expect("saved");
    let mut c = SimWorld::from_snapshot_bytes(&bytes).expect("loaded");
    for n in 0..40 {
        a.step();
        c.step();
        assert_eq!(a.state_hash(), c.state_hash(), "tick {n} after the save");
    }
}

/// The floor is half the box of every soldier of the installed game.
#[test]
fn live_the_floor_between_two_men_is_half_a_soldiers_box() {
    let Some(lv) = combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let mut widths: Vec<(String, f32)> = Vec::new();
    for (stem, path) in &lv.ebps {
        if !path.contains("soldiers") || !stem.ends_with("_mp") {
            continue;
        }
        let bytes = lv.vfs.read(path).expect(stem);
        let rgd = poz2_rgd::RgdFile::parse(&bytes).expect(stem);
        if let Some((half_x, half_z)) = simbox_half_xz(&rgd.root) {
            widths.push((stem.clone(), half_x.max(half_z)));
        }
    }
    widths.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(widths.len() > 100, "{} soldiers read", widths.len());
    let odd: Vec<_> = widths.iter().filter(|w| (w.1 - MAN_FLOOR_M).abs() > 1e-3).collect();
    assert!(odd.is_empty(), "{odd:?}");
}

/// Two squads that walk the same way as one crowd do not walk in each other all the way.
#[test]
fn issue93_squads_on_one_route_do_not_walk_in_each_other() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let ids = [0.0, 0.05].map(|x| stand(&mut w, 0, SquadRole::LineInfantry, (x, -20.0), 0.0));
    for id in ids {
        let men = w.squads[&id].models as usize;
        w.squads.get_mut(&id).unwrap().gait.steps = vec![(0.0, 0.3); men];
        go(&mut w, id, 0.0, 40.0, None);
    }
    steps(&mut w, 6 * SIM_TICK_HZ);
    let mut worst = f32::INFINITY;
    for _ in 0..16 {
        w.step();
        assert!(ids.iter().all(|id| w.squads[id].target_pos.is_some()), "still walking");
        let (a, b) = (men(&w, ids[0]), men(&w, ids[1]));
        for p in &a {
            worst = b.iter().map(|q| gap(*p, *q)).fold(worst, f32::min);
        }
    }
    assert!(worst > 0.8 * MAN_FLOOR_M, "{worst:.2} m");
}

/// A squad pinned on its way lies in the places of one that stands there. The men of that one
/// stay beside them: they do not step into them and out again.
#[test]
fn issue93_a_man_held_off_his_place_stands_still() {
    for off in [0.1, 0.3] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let b = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, 0.0), 0.0);
        let a = stand(&mut w, 0, SquadRole::LineInfantry, (30.0, 0.0), 0.0);
        cease_fire(&mut w);
        steps(&mut w, 24);
        let mark = men(&w, b)[0];
        let sq = w.squads.get_mut(&a).unwrap();
        (sq.x, sq.z) = (mark.0 + off - sq.slot_offsets[0].0, mark.1 - sq.slot_offsets[0].1);
        sq.target_pos = Some((sq.x, sq.z + 40.0));
        (sq.suppression, sq.suppression_status) = (1.0, SuppressionStatus::Pinned);
        let lies = sq.clone();
        let mut held = false;
        for n in 0..48 {
            w.squads.insert(a, lies.clone());
            let was = men(&w, b);
            w.step();
            w.squads.insert(a, lies.clone());
            if n < 24 {
                continue;
            }
            let near = nearest(&w, &[a, b]);
            assert!(near > MAN_FLOOR_M - 0.02, "{off}, tick {n}: {near:.2} m");
            for (now, was) in men(&w, b).into_iter().zip(was) {
                assert!(gap(now, was) < 0.03, "{off}, tick {n}: {:.2} m", gap(now, was));
                held |= gap(now, men(&w, a)[0]) < MAN_FLOOR_M + 0.05;
            }
        }
        assert!(held, "{off}: nobody was in the way");
    }
}

/// A man who has reached his place while his squad's middle still does its last steps, with one
/// of another squad half in that place: he waits beside him. He used to step into the other
/// man and out again every tick until the middle had arrived.
#[test]
fn a_man_who_got_there_before_his_squad_does_not_sway() {
    for off in [0.3, 0.36, 0.4] {
        let mut w = world(Faction::Wehrmacht, Faction::Soviet);
        let b = stand(&mut w, 0, SquadRole::LineInfantry, (0.0, 0.0), 0.0);
        let a = stand(&mut w, 0, SquadRole::LineInfantry, (40.0, 0.0), 0.0);
        cease_fire(&mut w);
        go(&mut w, b, 8.0, 0.0, Some(0.0));
        steps(&mut w, 10 * SIM_TICK_HZ);
        let mark = men(&w, b)[0];
        // Its men stay where they are, its middle has two metres to go.
        let sq = w.squads.get_mut(&b).unwrap();
        assert!(sq.target_pos.is_none(), "it stands");
        let end = (sq.x, sq.z);
        sq.x -= 2.0;
        sq.slot_offsets.iter_mut().for_each(|o| o.0 += 2.0);
        sq.target_pos = Some(end);
        sq.march.formed_for = Some(end);
        sq.march.opened_for = Some(end);
        let sq = w.squads.get_mut(&a).unwrap();
        (sq.x, sq.z) = (mark.0 + off - sq.slot_offsets[0].0, mark.1 - sq.slot_offsets[0].1);
        (sq.suppression, sq.suppression_status) = (1.0, SuppressionStatus::Pinned);
        let lies = sq.clone();
        let (mut last, mut arriving, mut turns) = ((0.0f32, 0.0f32), 0, 0);
        for _ in 0..16 {
            w.squads.insert(a, lies.clone());
            let was = men(&w, b)[0];
            w.step();
            if w.squads[&b].target_pos.is_none() {
                break;
            }
            arriving += 1;
            let now = men(&w, b)[0];
            let step = (now.0 - was.0, now.1 - was.1);
            let long = |s: (f32, f32)| s.0.phypot(s.1) > 0.03;
            turns += u32::from(long(step) && long(last) && step.0 * last.0 + step.1 * last.1 < 0.0);
            last = step;
        }
        assert!(arriving >= 5, "{off}: it was there after {arriving} ticks");
        assert!(turns <= 1, "{off}: he turned back {turns} times in {arriving} ticks");
    }
}

/// A wedge drops back behind a friend on the same route, and closes up when that one stops, a
/// little at a time.
#[test]
fn issue93_a_wedge_drops_back_and_closes_up_step_by_step() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let ids = [0.0, 0.05].map(|x| stand(&mut w, 0, SquadRole::LineInfantry, (x, -20.0), 0.0));
    for id in ids {
        go(&mut w, id, 0.0, 60.0, None);
    }
    let shift = |w: &SimWorld, id: SquadId| w.squads[&id].gait.behind;
    let (mut most, mut was) = (0.0f32, ids.map(|_| (0.0, 0.0)));
    for n in 0..12 * SIM_TICK_HZ {
        if n == 6 * SIM_TICK_HZ {
            // Whoever leads turns off.
            let leads = ids.into_iter().find(|&id| shift(&w, id) == (0.0, 0.0)).expect("one leads");
            w.apply_commands(0, &[SimCommand::Stop { squad_id: leads }]);
        }
        w.step();
        for (id, was) in ids.into_iter().zip(&mut was) {
            let now = shift(&w, id);
            // Over at once only with the march itself.
            if w.squads[&id].gait.yaw.is_some() {
                let by = gap(now, *was);
                assert!(by <= super::elbow_floor::WEDGE_EASE_M + 1e-4, "tick {n}: {by:.2} m");
            }
            most = most.max(now.0.phypot(now.1));
            *was = now;
        }
    }
    assert!(most > 0.9, "neither fell back: {most:.2} m");
    for id in ids {
        let left = shift(&w, id);
        assert!(left.0.phypot(left.1) < 0.05, "and it closes up: {left:?}");
    }
}
