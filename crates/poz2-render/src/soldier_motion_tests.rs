//! What a soldier's motion on screen must be like, in numbers.
//!
//! JD: "I still noticed some movement issues with infantry". The films of
//! [`crate::soldier_film_tests`] are taken with the real simulation and the real drawing systems,
//! so these tests watch what a player watches. Before M85 the same films showed 68 to 488
//! jolts a squad, changes of speed of 500 m/s² and limbs whipped round at 31 m/s.

use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

use super::*;
use crate::m20_replay_tests::flat_world;
use crate::soldier_film_tests::{
    Frame, Motion, ON_FOOT, Seen, Stage, alone, errand, footfalls, ground_speed, limb_plays, lone, loops, motion, plays,
    soldier_bones,
};

/// `work` done for every job, on several cores, the results in the jobs' order.
fn all_at_once<T: Sync, R: Send>(jobs: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let done: Vec<Mutex<Option<R>>> = jobs.iter().map(|_| Mutex::new(None)).collect();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    std::thread::scope(|s| {
        for _ in 0..cores {
            s.spawn(|| {
                while let Some((k, job)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|k| Some((k, jobs.get(k)?))) {
                    *done[k].lock().unwrap() = Some(work(job));
                }
            });
        }
    });
    done.into_iter().map(|d| d.into_inner().unwrap().expect("every job was done")).collect()
}

/// What is wrong with how soldiers moved in a film taken at `fps`. Nothing, it is hoped.
fn faults(m: &Motion, fps: f32) -> Vec<&'static str> {
    // At 30 frames a second one frame shows two steps of the body, and a change begun in one
    // of them is seen a little steeper than it was.
    let slack = if fps < 40.0 { 1.35 } else { 1.05 };
    [
        (m.jolts > 0, "somebody jolted"),
        (m.hardest > 15.0 * slack, "somebody changed speed harder than a man can"),
        // Nobody can tell on men who hardly change their speed at all. A share below one says that
        // the ticks went by unseen, unless something else moved in their rhythm a frame later.
        (m.rough > 0.5 && m.ticking > 1.25, "the ticks of the simulation can be seen"),
        (m.rough > 2.0 && m.ticking < 0.8, "the ticks of the simulation can be seen a frame late"),
        (m.spin > 8.05, "somebody spun round"),
        (m.twist > 62.0 * slack, "somebody jerked round"),
        // A standing man may shift his weight without taking a step.
        (m.slid > 0.2 + 0.01 * m.walked, "feet slid over the ground"),
    ]
    .into_iter()
    .filter_map(|(bad, what)| bad.then_some(what))
    .collect()
}

/// Rifles, a machine gun, an anti-tank gun and a mortar march, turn, turn about, stop, hop
/// from place to place, retreat and lose men, at 30, 60 and 144 frames a second.
#[test]
fn m85_soldiers_never_jolt_whatever_they_do() {
    let mut jobs = Vec::new();
    for role in ON_FOOT {
        for (name, play) in plays() {
            jobs.extend([30.0f32, 60.0, 144.0].map(|fps| (role, name, play, fps)));
        }
    }
    let films = all_at_once(&jobs, |&(role, _, play, fps)| {
        let mut s = alone(role, -10.0, 0.0);
        s.roll(1.0, fps);
        let from = s.film.len();
        play(&mut s, fps);
        motion(&s.film, from)
    });
    let mut bad = Vec::new();
    for ((role, name, _, fps), m) in jobs.iter().zip(&films) {
        assert!(m.walked > 5.0, "{role:?} {name}: nobody walked");
        for what in faults(m, *fps) {
            bad.push(format!("{role:?} {name} at {fps} fps, {what}: {m}"));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

/// Where everybody is at each tick of a march with a corner in it does not depend on how fast
/// the computer draws.
#[test]
fn m85_the_frame_rate_does_not_change_the_walk() {
    let walk = |fps: u32| {
        let mut s = alone(SquadRole::LineInfantry, -10.0, 0.0);
        let mut at: Vec<Vec<Seen>> = Vec::new();
        let mut roll = |s: &mut Stage, secs: u32| {
            for k in 1..=secs * fps {
                s.frame(1.0 / fps as f32);
                if k % (fps / 8) == 0 {
                    let mut men: Vec<Seen> = s.film.last().unwrap().men.values().copied().collect();
                    men.sort_by_key(|m| m.slot);
                    at.push(men);
                }
            }
        };
        roll(&mut s, 1);
        s.walk_to(30.0, 0.0);
        roll(&mut s, 5);
        s.walk_to(4.0, 20.0);
        roll(&mut s, 14);
        at
    };
    let films = all_at_once(&[32u32, 64, 160], |&fps| walk(fps));
    for film in &films[1..] {
        assert_eq!(film.len(), films[0].len());
        let mut off = (0.0f32, 0.0f32);
        for (a, b) in films[0].iter().flatten().zip(film.iter().flatten()) {
            assert_eq!(a.slot, b.slot);
            off.0 = off.0.max(a.at.distance(b.at));
            off.1 = off.1.max(wrap_pi(a.yaw - b.yaw).abs());
        }
        assert!(off.0 < 0.12 && off.1 < 0.2, "up to {:.3} m and {:.3} rad apart", off.0, off.1);
    }
}

/// The man who is killed falls: where he stood, facing the way he did, and nobody else's body
/// takes his place or starts for somewhere else.
#[test]
fn m85_a_man_falls_where_he_stood() {
    let jobs: Vec<(bool, usize)> = [false, true].into_iter().flat_map(|m| (0..6).map(move |s| (m, s))).collect();
    all_at_once(&jobs, |&(marching, slot)| {
        let mut s = alone(SquadRole::LineInfantry, -10.0, 0.0);
        s.roll(1.0, 60.0);
        if marching {
            s.walk_to(30.0, 6.0);
            s.roll(3.0, 60.0);
        }
        let last = s.film.last().unwrap().men.clone();
        let man = s.man(slot);
        let from = s.film.len() - 2;
        s.kill(slot);
        s.frame(1.0 / 60.0);
        s.frame(1.0 / 60.0);
        let bodies = s.bodies();
        let who = format!("man {slot}, {}", if marching { "marching" } else { "standing" });
        let [(at, yaw)] = bodies[..] else { panic!("{who}: {} bodies", bodies.len()) };
        assert!(at.distance(man.at) < 0.02, "{who} fell {:.2} m from where he was", at.distance(man.at));
        assert!(wrap_pi(yaw - man.yaw).abs() < 0.02, "{who} turned {:.2} rad as he fell", yaw - man.yaw);
        let now = &s.film.last().unwrap().men;
        assert_eq!(now.len(), last.len() - 1, "{who}");
        for (e, was) in last.iter().filter(|(_, m)| m.slot != slot) {
            let is = now.get(e).unwrap_or_else(|| panic!("{who}: man {} lost his body", was.slot));
            assert!(is.at.distance(was.at) < 0.16, "{who}: man {} darted {:.2} m", was.slot, is.at.distance(was.at));
        }
        s.roll(2.0, 60.0);
        let m = motion(&s.film, from);
        assert_eq!(faults(&m, 60.0), Vec::<&str>::new(), "{who}: {m}");
        assert_eq!(s.bodies().len(), 1, "{who}");
    });
}

/// M86: a man nobody drew (his squad was out of sight, or its bodies were not built yet) falls
/// where the simulation had him, whichever place on the list was his. The body used to be laid
/// where the last man of the squad stood.
#[test]
fn m86_the_man_who_is_killed_drops_in_his_own_place_unseen_too() {
    let jobs: Vec<Vec<usize>> = (0..6).map(|a| vec![a]).chain([vec![0, 3], vec![5, 1], vec![4, 3, 0]]).collect();
    all_at_once(&jobs, |dead| {
        let mut s = alone(SquadRole::LineInfantry, -10.0, 0.0);
        s.world.remove_resource::<fallen_soldiers::Fallen>();
        s.walk_to(30.0, 6.0);
        s.roll(3.0, 60.0);
        let id = s.id;
        let stood: Vec<Vec2> = {
            let sq = &s.sim().world.squads[&id];
            assert_eq!(sq.models, 6);
            (0..6).map(|slot| walk_motion::feet(sq, slot)).collect()
        };
        // From the back of the list on, so that the places of the others still hold.
        let mut order = dead.clone();
        order.sort_unstable_by(|a, b| b.cmp(a));
        for &slot in &order {
            s.kill(slot);
        }
        s.frame(1.0 / 60.0);
        let mut left: Vec<Vec2> = s.bodies().iter().map(|b| b.0).collect();
        assert_eq!(left.len(), dead.len(), "{dead:?}");
        for &slot in dead {
            let near = left.iter().position(|at| at.distance(stood[slot]) < 0.05);
            let near = near.unwrap_or_else(|| panic!("nobody lies where man {slot} of {dead:?} stood: {left:?}, {stood:?}"));
            left.swap_remove(near);
        }
    });
}

/// M86: and he falls as himself, seen or not: the Captain as the Captain, his men as his men.
#[test]
fn m86_the_body_is_that_of_the_man_who_was_killed() {
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
    for (seen, slot) in [(true, 0), (true, 1), (false, 0), (false, 1), (false, 3)] {
        let setup = poz2_sim::MatchSetup { seed: 86, players: vec![(0, Faction::UsForces), (1, Faction::Wehrmacht)] };
        let mut w = SimWorld::from_map_with_setup(crate::fog::tests::flat_map(), poz2_sim::ArmyStatsDb::defaults(), &setup);
        w.squads.clear();
        let id = w.spawn_squad(0, SquadRole::EliteInfantry).unwrap();
        let sq = w.squads.get_mut(&id).unwrap();
        sq.retail_squad = "captain_squad_mp".into();
        let own = UnitArtKind::for_squad_unit(Faction::UsForces.code(), sq);
        let men: Vec<UnitArtKind> = (0..sq.models as usize).map(|i| member_art_kind(sq, i, own)).collect();
        assert!(men.len() > 3 && men[0] != men[1] && men[1] != men[3], "{men:?}");
        let mut s = Stage::live(&vfs, w, id);
        if !seen {
            s.world.remove_resource::<fallen_soldiers::Fallen>();
        }
        s.roll(0.5, 60.0);
        s.kill(slot);
        s.frame(1.0 / 60.0);
        let dead: Vec<UnitArtKind> =
            s.world.query::<&anim::DyingCorpseSkeleton>().iter(&s.world).map(|c| c.art_kind).collect();
        assert_eq!(dead, [men[slot]], "man {slot} of {men:?}, seen: {seen}");
    }
}

/// While the match is paused nobody moves, and it takes up again without a jolt. A replay at
/// four times the speed is as smooth as one at normal speed.
#[test]
fn m85_a_pause_and_a_fast_replay_are_smooth() {
    all_at_once(&ON_FOOT, |&role| {
        let mut s = alone(role, -10.0, 0.0);
        s.roll(1.0, 60.0);
        s.walk_to(30.0, 0.0);
        s.roll(3.0, 60.0);
        s.sim().paused = true;
        s.roll(0.1, 60.0);
        let held = s.film.last().unwrap().clone();
        s.roll(1.5, 60.0);
        for (e, was) in &held.men {
            let is = s.film.last().unwrap().men[e];
            assert!(is.at.distance(was.at) < 1.0e-4 && wrap_pi(is.yaw - was.yaw).abs() < 1.0e-3, "{role:?}: {was:?} {is:?}");
        }
        s.sim().paused = false;
        s.frame(1.0 / 60.0);
        let from = s.film.len();
        s.roll(2.0, 60.0);
        let m = motion(&s.film, from);
        assert_eq!(faults(&m, 60.0), Vec::<&str>::new(), "{role:?} after a pause: {m}");

        s.sim().speed_mult = 4.0;
        s.frame(1.0 / 60.0);
        let from = s.film.len();
        s.walk_to(10.0, 20.0);
        s.roll(3.0, 60.0);
        // In the time of the match, of which a frame shows four times as much.
        let film: Vec<Frame> = s.film[from..].iter().map(|f| Frame { dt: f.dt * 4.0, ..f.clone() }).collect();
        let mut m = motion(&film, 0);
        // His legs are as fast as he is on screen.
        m.slid = 0.0;
        assert!(m.walked > 20.0 && m.hardest < 25.0 && m.spin < 8.05, "{role:?} at four times the speed: {m}");
    });
}

/// A crew's gun rolls along with it and never hops from tick to tick.
#[test]
fn m85_a_crews_gun_glides_along() {
    let roles = [SquadRole::MachineGun, SquadRole::AtGun, SquadRole::Mortar];
    let films = all_at_once(&roles, |&role| {
        let mut s = alone(role, -10.0, 0.0);
        s.roll(1.0, 60.0);
        let from = s.film.len();
        s.walk_to(20.0, 0.0);
        s.roll(5.0, 60.0);
        s.walk_to(4.0, 20.0);
        s.roll(14.0, 60.0);
        s.film[from..].iter().map(|f| (f.dt, f.gun)).collect::<Vec<_>>()
    });
    for (role, film) in roles.iter().zip(films) {
        let mut seen = 0;
        let (mut top, mut spin) = (0.0f32, 0.0f32);
        for w in film.windows(3) {
            let [(_, Some(a)), (dt1, Some(b)), (dt2, Some(c))] = w else { continue };
            let hop = ((c.0 - b.0) / *dt2 - (b.0 - a.0) / *dt1).length();
            top = top.max(hop);
            spin = spin.max(wrap_pi(c.1 - b.1).abs() / *dt2);
            seen += 1;
        }
        println!("{role:?}: gun drawn in {seen} frames, its speed changed by {top:.2} m/s at most in one, turned at {spin:.1} rad/s at most");
        assert!(seen > 600, "{role:?}: the gun is drawn in {seen} frames");
        // What counts as a jolt for the men who carry it.
        assert!(top < 1.0, "{role:?}: the gun's speed changed by {top:.2} m/s in one frame");
    }
}

/// How fast the fastest joint of any soldier, alive or falling, goes: a man who is suppressed,
/// gets up again, sets off, stops or is killed never whips his limbs about, and the body that
/// falls takes up the very pose the living man was in.
#[test]
fn m85_limbs_never_whip_about() {
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
    for (name, act) in limb_plays() {
        let mut s = lone(Some(&vfs), SquadRole::LineInfantry, -10.0, 0.0);
        s.roll(1.0, 60.0);
        let from = s.film.len();
        act(&mut s);
        let mut top = (0.0f32, String::new());
        let mut falls = 0;
        for k in from..s.film.len() {
            let (was, now) = (&s.film[k - 1], &s.film[k]);
            for (e, limbs) in &now.limbs {
                // A body that was not there a frame ago is that of the man who is not there now.
                let before = was.limbs.get(e).or_else(|| {
                    falls += 1;
                    was.limbs.iter().find(|(e, _)| !now.limbs.contains_key(e)).map(|(_, l)| l)
                });
                let Some(before) = before else { panic!("{name}: a body out of nowhere") };
                for (i, (a, b)) in before.iter().zip(limbs).enumerate() {
                    let v = a.distance(*b) / now.dt;
                    if v > top.0 {
                        top = (v, format!("joint {i} in frame {}, {:?}", k - from, now.men.get(e).map(|m| m.doing)));
                    }
                }
            }
        }
        println!("{name}: {:.1} m/s, {}", top.0, top.1);
        assert!(top.0 > 5.0, "{name}: nobody moved");
        assert!(top.0 < 19.0, "{name}: {:.1} m/s, {}", top.0, top.1);
        assert_eq!(falls, if name == "losses" { 2 } else { 0 }, "{name}");
    }
}

/// The ground each loop covers is what its planted foot says, every upright loop has three
/// strides and starts on the right foot, so a man changes from one to the next in step.
#[test]
fn m85_soldiers_keep_step_with_the_ground() {
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
    let bones = soldier_bones(&vfs);
    let bank = SoldierAnimBank::load_from_vfs(&vfs);
    let mut all = loops(&vfs);
    let crawl = anim::SoldierClipId::ProneCrawl;
    all.push((crawl, bank.clips[&crawl].clone()));
    for (id, clip) in all {
        let metres = ground_speed(&bones, &clip).expect("a foot stands on the ground").0 * clip.duration;
        let used = anim::loop_ground_m(id).unwrap_or_else(|| panic!("{id:?} goes by the ground"));
        assert!((used / metres - 1.0).abs() < 0.04, "{id:?} covers {metres:.2} m, not {used} m");
        if id == crawl {
            continue;
        }
        let [left, right] = footfalls(&bones, &clip);
        assert_eq!((left.len(), right.len()), (3, 3), "{id:?}: left {left:?} right {right:?}");
        for (feet, first) in [(right, 0.0f32), (left, 1.0 / 6.0)] {
            for u in feet {
                let off = ((u - first) * 3.0 + 0.5).rem_euclid(1.0) - 0.5;
                assert!(off.abs() / 3.0 < 0.08, "{id:?}: a foot comes down at {u:.2}, not {first:.2} and every third");
            }
        }
    }
}

/// Every body is where the simulation has the man, give or take the half tick the smooth way
/// is behind it, however long and crooked the march.
#[test]
fn m85_soldiers_stay_where_the_simulation_has_them() {
    all_at_once(&ON_FOOT, |&role| {
        let mut s = alone(role, -10.0, 0.0);
        s.roll(1.0, 60.0);
        let mut off = Vec::new();
        for (x, z) in [(20.0, 0.0), (20.0, 20.0), (-10.0, 10.0)] {
            s.walk_to(x, z);
            for _ in 0..360 {
                s.frame(1.0 / 60.0);
                let men: Vec<Seen> = s.film.last().unwrap().men.values().copied().collect();
                let id = s.id;
                let sq = &s.sim().world.squads[&id];
                if sq.role == SquadRole::LineInfantry || sq.cur_speed < 0.1 {
                    off.extend(men.iter().map(|m| m.at.distance(walk_motion::feet(sq, m.slot))));
                }
            }
        }
        off.sort_by(f32::total_cmp);
        let at = |share: f32| off[((off.len() - 1) as f32 * share) as usize];
        println!("{role:?}: half of the time within {:.2} m, 95% within {:.2} m, always within {:.2} m", at(0.5), at(0.95), at(1.0));
        if role == SquadRole::LineInfantry {
            assert!(at(0.5) < 0.9 && at(0.95) < 1.9, "median {:.2} m, 95% {:.2} m", at(0.5), at(0.95));
        }
    });
}

/// A real map with its hedges, walls, houses and slopes.
fn on_a_map(vfs: &Vfs, name: &str) -> Vec<(String, Motion)> {
    let map = ScenarioMap::load_from_vfs(vfs, name).unwrap_or_else(|e| panic!("{name}: {e}"));
    let w = SimWorld::from_map(map, 85);
    let goals: Vec<(f32, f32)> = w.points.iter().map(|p| (p.x, p.z)).collect();
    let home = w.squads.values().find(|s| s.owner == 0).map(|s| (s.x, s.z)).expect("a squad to start with");
    let mut near = goals;
    near.sort_by(|a, b| (a.0 - home.0).hypot(a.1 - home.1).total_cmp(&(b.0 - home.0).hypot(b.1 - home.1)));
    let jobs: Vec<(SquadRole, (f32, f32))> =
        near.iter().skip(1).take(4).flat_map(|&g| [(SquadRole::LineInfantry, g), (SquadRole::MachineGun, g)]).collect();
    let films = all_at_once(&jobs, |&(role, goal)| {
        let mut w = w.clone();
        let old: Vec<SquadId> = w.squads.keys().copied().collect();
        let id = w.spawn_squad(0, role).unwrap();
        for s in old {
            w.squads.remove(&s);
        }
        let mut s = Stage::new(w, id);
        s.roll(1.0, 60.0);
        let from = s.film.len();
        s.walk_to(goal.0, goal.1);
        s.roll(45.0, 60.0);
        motion(&s.film, from)
    });
    jobs.iter().zip(films).map(|((role, g), m)| (format!("{name}: {role:?} to ({:.0}, {:.0})", g.0, g.1), m)).collect()
}

/// On Rails and Metal and on Langres, between houses, hedges and wrecks, as on open ground.
#[test]
fn m85_soldiers_walk_smoothly_on_real_maps() {
    let Some(vfs) = crate::building_texture_audit::modded_vfs() else { return };
    let mut bad = Vec::new();
    for name in ["aod_railsandmetal", "(2-4)_langres/langres"] {
        if !vfs.iter().any(|e| e.vfs_path.ends_with(".sgb") && e.vfs_path.contains(name)) {
            eprintln!("skip {name}: not installed");
            continue;
        }
        for (what, m) in on_a_map(&vfs, name) {
            println!("{what}: {m}");
            assert!(m.walked > 30.0, "{what}: {m}");
            bad.extend(faults(&m, 60.0).into_iter().map(|f| format!("{what}, {f}: {m}")));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

/// A squad sent into cover settles into it once and then sits still.
#[test]
fn m85_a_squad_settles_into_cover_and_sits_still() {
    // A stone wall along z at x = 10.
    let mut map = crate::fog::tests::flat_map();
    map.cover.objects.push(poz2_map::CoverObject {
        entity_id: 77,
        destructible: false,
        x: 10.0,
        tangent_x: 0.0,
        tangent_z: 1.0,
        normal_x: -1.0,
        normal_z: 0.0,
        half_len: 5.0,
        level: 2,
        ..Default::default()
    });
    (map.cover.width, map.cover.height) = (32, 32);
    map.cover.cells = vec![0; 32 * 32];
    for z in [15, 16] {
        map.cover.cells[z * 32 + 17] = 2;
    }
    let mut w = SimWorld::from_map(map, 85);
    let start: Vec<SquadId> = w.squads.keys().copied().collect();
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    for s in start {
        w.squads.remove(&s);
    }
    let sq = w.squads.get_mut(&id).unwrap();
    (sq.x, sq.z) = (-6.0, 0.0);
    let mut s = Stage::new(w, id);
    s.roll(1.0, 60.0);
    let from = s.film.len();
    s.walk_to(8.6, 0.0);
    s.roll(12.0, 60.0);
    let m = motion(&s.film, from);
    println!("into cover: {m}");
    let id = s.id;
    assert!(cover_protects(s.sim().world.squads[&id].cover), "they are in cover");
    assert_eq!(faults(&m, 60.0), Vec::<&str>::new(), "{m}");
    let from = s.film.len();
    s.roll(4.0, 60.0);
    let m = motion(&s.film, from);
    assert!(m.walked < 0.02 && m.fidget < 0.05 && m.flips == 0, "they do not sit still: {m}");
}

/// Legs: he runs by his own speed, does not stop them for the instant he turns about in, and
/// crawls at speeds at which nobody walks.
#[test]
fn m85_legs_go_with_the_man() {
    let mut man = walk_motion::Walker::at(Vec2::ZERO, true);
    let mut legs = |speed: f32, lying: bool, secs: f32| {
        man.vel = Vec2::new(speed, 0.0);
        man.stride(true, lying, secs);
        man.moving
    };
    assert!(!legs(0.3, false, 0.016), "nobody runs at 0.3 m/s");
    assert!(legs(0.5, false, 0.016));
    assert!(legs(0.2, false, 0.016), "he keeps running until he has slowed down");
    assert!(legs(0.0, false, 0.05), "he turns about: his legs go on");
    assert!(legs(1.0, false, 0.05));
    assert!(legs(0.0, false, 0.05));
    assert!(!legs(0.0, false, 0.08), "he has stood for longer than that");
    assert!(legs(0.26, true, 0.016), "a pinned man crawls at 0.26 m/s");
    assert!(!legs(0.02, true, 0.2));
}

/// Turning: the short way round, with some weight, never past the mark, the same at any frame
/// rate.
#[test]
fn m85_a_body_turns_with_some_weight() {
    for (from, to) in [(0.0f32, 1.2f32), (3.0, -3.0), (-1.0, 2.0), (0.1, 0.0), (2.9, -2.4)] {
        let ends: Vec<f32> = [32.0f32, 60.0, 144.0, 1000.0]
            .into_iter()
            .map(|fps| {
                let (mut yaw, mut turn) = (from, 0.0f32);
                let way = wrap_pi(to - from).signum();
                let mut at_quarter = None;
                for k in 0..(1.5 * fps) as usize {
                    let (y, t) = walk_motion::turn_body(yaw, turn, to, 1.0 / fps);
                    assert!(t.abs() < 8.05, "{t} rad/s");
                    assert!((t - turn).abs() * fps < 60.5, "he starts and stops turning gently");
                    assert!(wrap_pi(to - y) * way > -0.02, "{from} to {to} at {fps} fps: past the mark, {y}");
                    (yaw, turn) = (y, t);
                    if at_quarter.is_none() && (k + 1) as f32 / fps >= 0.25 {
                        at_quarter = Some(yaw);
                    }
                }
                assert!(wrap_pi(to - yaw).abs() < 0.01, "{from} to {to} at {fps} fps: {yaw}");
                at_quarter.unwrap()
            })
            .collect();
        for e in &ends[..3] {
            assert!(wrap_pi(e - ends[3]).abs() < 0.06, "{from} to {to}: {ends:?} a quarter of a second in");
        }
    }
    assert_eq!(walk_motion::turn_body(0.5, 1.0, f32::NAN, 0.02), (0.5, 0.0));
    assert_eq!(walk_motion::turn_body(f32::NAN, 1.0, 0.7, 0.02), (0.7, 0.0));
    assert_eq!(walk_motion::turn_body(0.5, 1.0, 0.7, 0.0), (0.5, 1.0));
}

/// The way through the ticks: through the middle between two ticks' places, his speed gliding
/// from one tick's to the next, and no walk at all over a jump.
#[test]
fn m85_the_way_through_the_ticks_has_no_corners() {
    let mut w = flat_world(85);
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let mut steps = walk_motion::Footsteps::default();
    let put = |steps: &mut walk_motion::Footsteps, w: &mut SimWorld, at: Vec2| {
        steps.step(w);
        w.tick += 1;
        let sq = w.squads.get_mut(&id).unwrap();
        sq.slot_offsets[0] = (0.0, 0.0);
        (sq.x, sq.z) = (at.x, at.y);
        steps.read(w);
    };
    // Forward, a sharp corner, and back the way he came.
    let places = [(0.0, 0.0), (0.4, 0.0), (0.8, 0.0), (0.8, 0.4), (0.8, 0.8), (0.4, 0.8), (0.8, 0.8)].map(|(x, z)| Vec2::new(x, z));
    let mut last: Option<(Vec2, Vec2)> = None;
    for (k, at) in places.into_iter().enumerate() {
        put(&mut steps, &mut w, at);
        if k < 3 {
            continue;
        }
        let (start, v0) = steps.walk(id, 0, 0.0).unwrap();
        let (end, v1) = steps.walk(id, 0, 1.0).unwrap();
        if let Some((p, v)) = last {
            assert!(p.distance(start) < 1.0e-5 && v.distance(v0) < 1.0e-4, "tick {k}: a corner in his way");
        }
        assert!(end.distance((places[k - 1] + at) * 0.5) < 1.0e-5, "tick {k}: {end}");
        // The speed told is the speed he goes at.
        let (a, b) = (steps.walk(id, 0, 0.49).unwrap().0, steps.walk(id, 0, 0.51).unwrap().0);
        assert!(((b - a) / (0.02 * SIM_DT)).distance(steps.walk(id, 0, 0.5).unwrap().1) < 0.02);
        last = Some((end, v1));
    }
    // Set down somewhere else: he is there, and did not run.
    let name: Vec<u32> = steps.names(id).collect();
    put(&mut steps, &mut w, Vec2::new(40.0, 40.0));
    for a in [0.0, 0.5, 1.0] {
        assert_eq!(steps.walk(id, 0, a), Some((Vec2::new(40.0, 40.0), Vec2::ZERO)));
    }
    assert_eq!(steps.names(id).collect::<Vec<_>>(), name, "they are the same men");
}

/// A man among others walks to his place without touching them more than a shoulder's width,
/// and lets nobody push him off it for good.
#[test]
fn m85_a_man_comes_to_rest_among_others() {
    let near = [Vec2::new(0.0, 0.75), Vec2::new(0.0, -0.75)];
    let mut man = walk_motion::Walker::at(Vec2::new(-4.0, 0.1), true);
    let mut top = 0.0f32;
    for _ in 0..240 {
        man.go(&errand(Vec2::ZERO, Vec2::ZERO), &near, &[], 1.0, 1.0 / 60.0);
        top = top.max(man.speed());
    }
    assert!(man.pos.length() < 1.0e-3 && man.speed() == 0.0, "{man:?}");
    assert!(top <= member_max_step(3.5, 1.0) + 1.0e-3);
    // Nonsense never sends him anywhere.
    let before = man;
    man.go(&errand(Vec2::NAN, Vec2::ZERO), &near, &[], 1.0, 1.0 / 60.0);
    assert_eq!(man.pos, before.pos);
    man.go(&errand(Vec2::X, Vec2::ZERO), &near, &[], 1.0, f32::NAN);
    assert_eq!(man.pos, before.pos);
}
