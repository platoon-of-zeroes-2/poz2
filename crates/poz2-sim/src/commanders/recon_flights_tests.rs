//! Recon planes see what they fly over, and smoke planes drop where they are.
use crate::commanders::anti_aircraft::AIRCRAFT_HP;
use crate::commanders::recon_flights::{
    DIRECTIONAL_RECON, P47_RECON_LANE_M, RECON_APPROACH_M, STUKA_RECON_LANE_M,
    TYPHOON_RECON_SIGHT_M, bearing, flies_recon, is_directional_recon, recon_path,
};
use crate::*;
use poz2_map::portable_math::PortableMath;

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
    assert_eq!(r, STUKA_RECON_LANE_M);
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
    // In sight for the 141 m of the pass, and 3.8 s of wake after it.
    let lasted = secs(seen_until) - secs(seen_from);
    assert!((6.0..8.0).contains(&lasted), "seen for {lasted} s");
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
    let sees = |w: &SimWorld| w.recon_reveals.iter().filter(|r| r.radius == STUKA_RECON_LANE_M).count();
    // Its last look is over a tick later.
    w.step();
    w.step();
    assert_eq!(sees(&w), 0);
    assert!(w.recon_flight(id).is_none());
    assert!(w.fow_lingers.iter().any(|l| l.radius == STUKA_RECON_LANE_M), "its wake lingers");
    for _ in 0..(4 * SIM_TICK_HZ) {
        w.step();
        assert_eq!(sees(&w), 0);
        assert!(!w.fow_lingers.iter().any(|l| l.radius == STUKA_RECON_LANE_M
            && dist_sq(l.x, l.z, at.0, at.1) <= STUKA_RECON_LANE_M * STUKA_RECON_LANE_M));
    }
    assert!(!w.fow_lingers.iter().any(|l| l.radius == STUKA_RECON_LANE_M), "and fades");
}

/// Every recon plane sees as far to each side as its retail sight cone reaches.
#[test]
fn each_recon_plane_sees_its_retail_lane() {
    let sees = |w: &SimWorld| w.recon_flight(w.active_aircraft[0].id).unwrap().reveal_radius_m;
    for (key, metres) in [
        ("aerial_superiority_recon_plane", STUKA_RECON_LANE_M),
        ("recon_loiter", P47_RECON_LANE_M),
        // Circling 30 m out, they keep 75 m round the target in sight.
        ("il-2_recon", 45.0),
        ("recon_plane", 45.0),
    ] {
        let mut w = field();
        w.execute_doctrine(0, card(key), 0.0, 0.0);
        assert_eq!(sees(&w), metres, "{key}");
    }
}

/// The archive's own cones, and what they come to across the line of flight.
#[test]
fn live_recon_planes_look_as_far_as_the_archive_says() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    for (path, lane) in [
        ("german/vehicles/stuka_aircraft/stuka_air_superiority_recon", STUKA_RECON_LANE_M),
        ("aef/vehicles/planes/p47_recon", P47_RECON_LANE_M),
        ("british/vehicles/hawker_typhoon/recon_hawker_typhoon_mp", TYPHOON_RECON_SIGHT_M),
    ] {
        let file = l.vfs.read(&format!("attrib/ebps/races/{path}.rgd")).unwrap();
        let root = poz2_rgd::RgdFile::parse(&file).unwrap().root;
        let sight = |key: &str| {
            root.get_path(&["sight_ext", "sight_package", key]).and_then(|v| v.as_f32()).unwrap()
        };
        let (radius, cone) = (sight("outer_radius"), sight("cone_angle"));
        let reach = radius * (cone.min(180.0) * 0.5).to_radians().psin();
        assert!((reach - lane).abs() < 0.1, "{path}: {radius} m through {cone}, lane {lane}");
    }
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

// ---------------------------------------------------------------------------------------
// Issue #87: recon sweeps aimed with a second click
// ---------------------------------------------------------------------------------------

/// Give `player` the commander that holds the card `key`, ready to cast; the card's slot.
fn slot_of(w: &mut SimWorld, player: PlayerId, key: &str) -> u8 {
    let faction = w.players[player as usize].faction;
    let commander = RETAIL_COMMANDERS
        .iter()
        .find(|c| c.faction == faction && c.doctrine().iter().any(|r| r.key() == key))
        .expect("a commander with the card");
    let server_id = commander.server_id;
    w.set_player_retail_commanders(player, [Some(server_id), None, None]);
    w.apply_commands(player, &[SimCommand::SelectRetailCommander { server_id }]);
    let p = &mut w.players[player as usize];
    p.command_points = 20;
    p.resources.manpower = 5_000.0;
    p.resources.munitions = 5_000.0;
    p.resources.fuel = 5_000.0;
    commander.doctrine().iter().position(|r| r.key() == key).unwrap() as u8
}

const SWEEP: &str = "aerial_superiority_recon_plane";

#[test]
fn a_directional_recon_flies_its_bearing_from_edge_to_edge() {
    for heading in [0.0, std::f32::consts::FRAC_PI_2, 0.7, -2.5f32] {
        let mut w = field();
        let slot = slot_of(&mut w, 1, SWEEP);
        assert!(w.ability_is_directional_recon(1, slot));
        let tail = (30.0, -20.0);
        let path = w.recon_call_path(1, tail, Some(heading));
        w.apply_commands(
            1,
            &[SimCommand::CallOffMapDirectional { slot, x: tail.0, z: tail.1, heading_rad: heading }],
        );
        assert_eq!(w.active_aircraft.len(), 1, "{heading}");
        let first = w.active_aircraft[0].clone();
        assert!(wrap_angle(first.yaw - heading).abs() < 1e-4);
        let (hw, hh) = (w.playable_width * 0.5, w.playable_height * 0.5);
        assert!(first.x.abs() > hw || first.z.abs() > hh, "it appears off the map");
        let (ux, uz) = heading.psin_cos();
        let along = |x: f32, z: f32| (x - tail.0) * ux + (z - tail.1) * uz;
        let aside = |x: f32, z: f32| (x - tail.0) * uz - (z - tail.1) * ux;
        for edge in [path.edge_in, path.edge_out] {
            assert!(aside(edge.0, edge.1).abs() < 0.01);
            let out = (edge.0.abs() - hw).abs().min((edge.1.abs() - hh).abs());
            assert!(out < 0.01, "{edge:?} lies on the border");
        }
        let (mut last, mut nearest) = (f32::MIN, f32::MAX);
        while let Some(a) = w.active_aircraft.first().cloned() {
            let at = along(a.x, a.z);
            assert!(at > last && aside(a.x, a.z).abs() < 0.05);
            (last, nearest) = (at, nearest.min(at.abs()));
            w.step();
        }
        assert!(nearest <= RECON_STEP_M, "it passed the first click: {nearest}");
        assert!(last > along(path.edge_out.0, path.edge_out.1), "and left on the far side");
    }
}
const RECON_STEP_M: f32 = crate::commanders::recon_flights::RECON_PLANE_SPEED_MPS * SIM_DT;

#[test]
fn a_recon_call_without_a_bearing_comes_from_the_base() {
    let mut w = field();
    let slot = slot_of(&mut w, 1, SWEEP);
    let at = (30.0, -20.0);
    w.apply_commands(1, &[SimCommand::UseRetailCommanderAbility { slot, x: at.0, z: at.1 }]);
    let (hx, hz) = (w.players[1].hq_x, w.players[1].hq_z);
    let a = &w.active_aircraft[0];
    assert_eq!(a.yaw, (at.0 - hx).patan2(at.1 - hz));
    assert_eq!(w.recon_call_path(1, at, None).heading, a.yaw);
}

#[test]
fn a_dragged_recon_flies_over_the_first_click_toward_the_second() {
    let mut w = field();
    let slot = slot_of(&mut w, 1, SWEEP);
    let drag = SimCommand::UseDirectionalCommanderAbility {
        slot,
        start_x: 10.0,
        start_z: 40.0,
        end_x: 10.0,
        end_z: 0.0,
    };
    w.apply_commands(1, &[drag]);
    let a = &w.active_aircraft[0];
    assert!((a.x - 10.0).abs() < 0.01 && a.z > 40.0, "({}, {})", a.x, a.z);
    assert!(wrap_angle(a.yaw - std::f32::consts::PI).abs() < 1e-4);
}

#[test]
fn a_loiter_takes_no_bearing() {
    let fly = |heading: Option<f32>| {
        let mut w = field();
        let slot = slot_of(&mut w, 0, "il-2_recon");
        assert!(!w.ability_is_directional_recon(0, slot));
        let cmd = match heading {
            Some(heading_rad) => {
                SimCommand::CallOffMapDirectional { slot, x: 0.0, z: 10.0, heading_rad }
            }
            None => SimCommand::UseRetailCommanderAbility { slot, x: 0.0, z: 10.0 },
        };
        w.apply_commands(0, &[cmd]);
        assert_eq!(w.active_aircraft.len(), 1);
        w.step();
        w.state_hash()
    };
    assert_eq!(fly(None), fly(Some(1.1)));
}

#[test]
fn a_bearing_that_is_no_number_sends_nothing() {
    for heading_rad in [f32::NAN, f32::INFINITY] {
        let mut w = field();
        let slot = slot_of(&mut w, 1, SWEEP);
        w.apply_commands(1, &[SimCommand::CallOffMapDirectional { slot, x: 0.0, z: 0.0, heading_rad }]);
        assert!(w.active_aircraft.is_empty());
        assert_eq!(w.players[1].resources.munitions, 5_000.0);
    }
    // One of many turns is a number still, and does not hang the match.
    let mut w = field();
    let slot = slot_of(&mut w, 1, SWEEP);
    w.apply_commands(1, &[SimCommand::CallOffMapDirectional { slot, x: 0.0, z: 0.0, heading_rad: 1e30 }]);
    w.step();
    assert!(w.active_aircraft.iter().all(|a| a.x.is_finite() && a.z.is_finite()));
}

#[test]
fn a_recon_line_from_a_corner_crosses_the_border_where_it_should() {
    let p = recon_path((100.0, 80.0), (90.0, 70.0), (1.0, 0.0), 5.0);
    assert_eq!((p.edge_in, p.edge_out), ((-100.0, 70.0), (100.0, 70.0)));
    assert_eq!(p.exit.0, 90.0 + RECON_APPROACH_M, "far enough out to be gone");
    assert_eq!(p.back_m, RECON_APPROACH_M);
    assert_eq!(bearing((0.0, 0.0), (0.0, 0.5)), None);
    assert_eq!(bearing((0.0, 0.0), (0.0, 5.0)), Some(0.0));
}

/// [`DIRECTIONAL_RECON`] is every recon ability the sim flies that retail aims with a bearing.
#[test]
fn live_directional_recon_matches_the_archive() {
    let Some(l) = crate::combat::veterancy_and_ballistics_tests::live() else {
        return;
    };
    let read = |stem: &str| {
        let end = format!("/{stem}.rgd");
        let path = l
            .vfs
            .iter()
            .map(|e| e.vfs_path.clone())
            .find(|p| p.starts_with("attrib/abilities/") && p.ends_with(&end))
            .unwrap_or_else(|| panic!("{stem}"));
        let rgd = l.rgd(&path);
        rgd.root
            .get_path(&["ability_bag", "ui_direction_requirement"])
            .and_then(poz2_rgd::RgdValue::as_str)
            .unwrap_or("")
            .to_string()
    };
    for stem in DIRECTIONAL_RECON {
        assert_eq!(read(stem), "directional", "{stem}");
    }
    for card in RETAIL_COMMANDERS.iter().flat_map(|c| c.doctrine()) {
        if matches!(card.effect(), crate::doctrine::DoctrineEffect::Recon { .. }) && flies_recon(card) {
            for stem in card.abilities {
                let aimed = read(stem) == "directional";
                assert_eq!(aimed, is_directional_recon(stem), "{stem}");
            }
        }
    }
}
