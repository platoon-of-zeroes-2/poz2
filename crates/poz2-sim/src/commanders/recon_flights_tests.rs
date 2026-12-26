//! Recon planes see what they fly over, and smoke planes drop where they are.
use crate::commanders::anti_aircraft::AIRCRAFT_HP;
use crate::*;

fn field() -> SimWorld {
    let map = gameplay_tests::test_map(false);
    SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 92,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    )
}

fn lit(w: &SimWorld, x: f32, z: f32) -> bool {
    w.recon_reveals
        .iter()
        .any(|r| r.team == 0 && dist_sq(r.x, r.z, x, z) <= r.radius * r.radius)
        || w.fow_lingers
            .iter()
            .any(|l| l.team == 0 && dist_sq(l.x, l.z, x, z) <= l.radius * l.radius)
}

/// The recon card of a Soviet commander, straight from the doctrine table.
fn card(key: &str) -> &'static crate::doctrine::DoctrineAbility {
    RETAIL_COMMANDERS
        .iter()
        .flat_map(|c| c.doctrine())
        .find(|r| r.key() == key)
        .unwrap_or_else(|| panic!("no card {key}"))
}

#[test]
fn a_recon_pass_sees_only_what_the_plane_is_over() {
    let mut w = field();
    let at = (10.0, 0.0);
    w.fow_lingers.clear();
    w.execute_doctrine(0, card("aerial_superiority_recon_plane"), at.0, at.1);
    assert!(w.recon_reveals.is_empty(), "nothing is seen at the click");
    assert_eq!(w.active_aircraft.len(), 1, "but a plane is on its way");
    let id = w.active_aircraft[0].id;
    let r = w.recon_flight(id).unwrap().reveal_radius_m;
    assert_eq!(r, 50.0);
    assert!(dist_sq(w.active_aircraft[0].x, w.active_aircraft[0].z, at.0, at.1).sqrt() >= 249.0);
    let (mut seen_from, mut seen_until) = (None, None);
    let mut spots = Vec::new();
    for t in 0..(30 * SIM_TICK_HZ) {
        w.step();
        w.fow_lingers.retain(|l| (l.radius - r).abs() < 0.01);
        if let Some(a) = w.active_aircraft.iter().find(|a| a.id == id) {
            let near = dist_sq(a.x, a.z, at.0, at.1).sqrt();
            // Every live reveal of the plane is right beneath it.
            for v in w.recon_reveals.iter().filter(|v| v.radius == r) {
                assert!(dist_sq(v.x, v.z, a.x, a.z).sqrt() <= a.speed_mps * SIM_DT * 1.5);
                spots.push(v.x + v.z);
            }
            if near > r + 1.0 && seen_from.is_none() {
                assert!(!lit(&w, at.0, at.1), "dark until the plane comes: {near}");
            }
        }
        if lit(&w, at.0, at.1) {
            seen_from.get_or_insert(t);
            seen_until = Some(t);
        }
    }
    assert!(w.active_aircraft.is_empty() && w.m72.recon_flights.is_empty(), "it flew off");
    spots.dedup();
    assert!(spots.len() > 20, "the reveal moves: {}", spots.len());
    let secs = |t: Option<u32>| t.expect("the target was seen") as f32 * SIM_DT;
    assert!(secs(seen_from) > 3.0, "seen from {}", secs(seen_from));
    // In sight for the 100 m of the pass, and 3.8 s of wake after it.
    let lasted = secs(seen_until) - secs(seen_from);
    assert!((5.0..7.0).contains(&lasted), "seen for {lasted} s");
}

#[test]
fn a_loitering_recon_plane_keeps_its_area_in_sight_and_leaves() {
    let mut w = field();
    let at = (0.0, 0.0);
    w.execute_doctrine(0, card("il-2_recon"), at.0, at.1);
    let id = w.active_aircraft[0].id;
    let mut dark = 0;
    let mut circling = 0;
    for t in 0..(90 * SIM_TICK_HZ) {
        w.step();
        let Some(a) = w.active_aircraft.iter().find(|a| a.id == id) else {
            assert!(t as f32 * SIM_DT > 62.0, "gone after {} s", t as f32 * SIM_DT);
            break;
        };
        let orbit = w.recon_flight(id).unwrap().orbit.unwrap();
        if orbit.turned > 0.0 && orbit.left > 0.0 {
            circling += 1;
            assert!((dist_sq(a.x, a.z, at.0, at.1).sqrt() - 30.0).abs() < 0.5);
            if orbit.turned > std::f32::consts::TAU {
                for (dx, dz) in [(0.0, 0.0), (70.0, 0.0), (-70.0, 0.0), (0.0, 70.0), (0.0, -70.0)] {
                    dark += u32::from(!lit(&w, at.0 + dx, at.1 + dz));
                }
            }
        }
    }
    assert!((circling as f32 * SIM_DT - 60.0).abs() < 3.0, "{circling} ticks on station");
    assert_eq!(dark, 0, "the 75 m about the target stay lit");
    assert!(w.active_aircraft.is_empty(), "it went home");
}

#[test]
fn a_recon_plane_that_is_shot_down_sees_no_more() {
    let mut w = field();
    let at = (0.0, 0.0);
    w.execute_doctrine(0, card("aerial_superiority_recon_plane"), at.0, at.1);
    let id = w.active_aircraft[0].id;
    // Half way in.
    for _ in 0..(2 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(!lit(&w, at.0, at.1));
    w.damage_aircraft(id, AIRCRAFT_HP + 1.0, Some(1)).expect("shot down");
    let sees = |w: &SimWorld| w.recon_reveals.iter().filter(|r| r.radius == 50.0).count();
    // Its last look is over a tick later.
    w.step();
    w.step();
    assert_eq!(sees(&w), 0);
    assert!(w.recon_flight(id).is_none());
    assert!(w.fow_lingers.iter().any(|l| l.radius == 50.0), "its wake lingers");
    for _ in 0..(4 * SIM_TICK_HZ) {
        w.step();
        assert_eq!(sees(&w), 0);
        assert!(!w.fow_lingers.iter().any(|l| l.radius == 50.0
            && dist_sq(l.x, l.z, at.0, at.1) <= 50.0 * 50.0));
    }
    assert!(!w.fow_lingers.iter().any(|l| l.radius == 50.0), "and fades");
}

#[test]
fn flares_and_listening_posts_send_no_plane() {
    let mut w = field();
    w.execute_doctrine(0, card("early_warning"), 0.0, 0.0);
    assert!(w.active_aircraft.is_empty());
    assert_eq!(w.recon_reveals.len(), 1);
}

#[test]
fn smoke_falls_only_when_the_plane_is_over_its_lane() {
    let mut w = field();
    let id = w.launch_smoke_run(0, (0.0, 0.0), (28.0, 0.0), "Smoke".into());
    let mut first = None;
    for t in 1..=(8 * SIM_TICK_HZ) {
        w.step();
        let Some(a) = w.active_aircraft.iter().find(|a| a.id == id) else {
            break;
        };
        // No canister lies ahead of the plane.
        assert!(w.smoke_clouds.iter().all(|c| c.x <= a.x + 0.01), "tick {t}");
        if a.x < 0.0 {
            assert!(w.smoke_clouds.is_empty(), "nothing falls on the approach");
        } else if !w.smoke_clouds.is_empty() {
            first.get_or_insert(t);
        }
    }
    let first = first.expect("smoke") as f32 * SIM_DT;
    assert!((2.0..3.0).contains(&first), "the first canister after {first} s");
    assert_eq!(w.smoke_clouds.len(), SMOKE_RUN_DROPS as usize);
    // Shot down on the way in, it drops nothing.
    let mut w = field();
    let id = w.launch_smoke_run(0, (0.0, 0.0), (28.0, 0.0), "Smoke".into());
    w.step();
    w.damage_aircraft(id, AIRCRAFT_HP + 1.0, Some(1)).expect("shot down");
    let before = w.smoke_clouds.len();
    for _ in 0..(5 * SIM_TICK_HZ) {
        w.step();
    }
    assert!(w.smoke_clouds.len() <= before, "no lane of smoke");
}
