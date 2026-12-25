//! Milestone 49: movement overhaul, tank crush against infantry dodge, vehicle alley
//! traffic and reverse polish, BUG-025, BUG-027 and BUG-055 (see [`crate::vehicles::vehicle_crushing`]).
//! Live tests skip when no CoH2 install is found.
use crate::*;
use crate::gameplay_tests::{place, test_map};
use crate::combat::veterancy_and_ballistics_tests::live;
use crate::construction::build_sites::BUILD_SITE_GROUND_RING_FRAC;
use crate::indirect::shell_flight::{
    offmap_shell_flight_secs, ArtilleryArc, OFFMAP_SHELL_FLIGHT_DEFAULT_SECS,
    OFFMAP_SHELL_FLIGHT_MAX_SECS, OFFMAP_SHELL_FLIGHT_MIN_SECS,
};
use crate::vehicles::vehicle_crushing::{
    crush_speed_mult, CRUSH_DODGE_REACTION_SECS, CRUSH_MEDIUM_SLOW_DELAY_SECS,
    CRUSH_MEDIUM_SLOW_MULT, CRUSH_MEDIUM_SLOW_SECS,
};
use crate::pathing::NavAgent;

fn world(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 4949,
            players: vec![(0, f0), (1, f1)],
        },
    );
    // The test map's victory flag (0, 20) is a solid pole; keep the lanes clear.
    w.points.clear();
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.resources.munitions = 2000.0;
        p.resources.fuel = 2000.0;
        p.popcap_max = 500;
    }
    w
}

fn quiet(w: &mut SimWorld, ids: &[SquadId]) {
    for id in ids {
        if let Some(s) = w.squads.get_mut(id) {
            s.hold_fire = true;
            s.coax_mg_cd = 1000.0;
        }
    }
}

fn mv(w: &mut SimWorld, player: PlayerId, id: SquadId, x: f32, z: f32) {
    w.apply_commands(
        player,
        &[SimCommand::Move {
            squad_id: id,
            x,
            z,
            facing: None,
        }],
    );
}

/// Sample the segment every 0.4 m: does it cross ground `agent` cannot stand on?
fn segment_blocked(
    nav: &crate::pathing::NavGrid,
    a: (f32, f32),
    b: (f32, f32),
    agent: NavAgent,
) -> bool {
    let len = dist_sq(a.0, a.1, b.0, b.1).sqrt();
    let n = (len / 0.4).ceil().max(1.0) as i32;
    (0..=n).any(|k| {
        let t = k as f32 / n as f32;
        nav.is_blocked_world_for(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, agent)
    })
}

// ---- 1. Infantry passing (audit guards) ------------------------------------------------------------------

/// Audit guard: two friendly rifle squads walking head-on down the same line curve round
/// each other (`formation::sidestep_dir`) and pass as two squads, both reaching their goals,
/// with no to-and-fro jitter.
#[test]
fn friendly_squads_walking_head_on_pass_side_by_side() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, a, 0.0, -25.0);
    place(&mut w, b, 0.0, 25.0);
    quiet(&mut w, &[a, b]);
    mv(&mut w, 0, a, 0.0, 25.0);
    mv(&mut w, 0, b, 0.0, -25.0);
    let mut min_gap = f32::MAX;
    let mut last_x = (0.0f32, 0.0f32);
    let mut reversals = 0;
    let mut last_dx = (0.0f32, 0.0f32);
    for _ in 0..200 {
        quiet(&mut w, &[a, b]);
        w.step();
        let (sa, sb) = (&w.squads[&a], &w.squads[&b]);
        min_gap = min_gap.min(dist_sq(sa.x, sa.z, sb.x, sb.z).sqrt());
        let dx = (sa.x - last_x.0, sb.x - last_x.1);
        // Count sideways direction flips of any size: a jittering squad flips every tick.
        if dx.0 * last_dx.0 < -1e-6 {
            reversals += 1;
        }
        if dx.1 * last_dx.1 < -1e-6 {
            reversals += 1;
        }
        if dx.0.abs() > 1e-6 {
            last_dx.0 = dx.0;
        }
        if dx.1.abs() > 1e-6 {
            last_dx.1 = dx.1;
        }
        last_x = (sa.x, sb.x);
    }
    assert!(
        min_gap >= 1.2,
        "the squads merged into one blob (closest {min_gap:.2} m)"
    );
    assert!(
        reversals <= 4,
        "sideways jitter ({reversals} direction flips)"
    );
    let (sa, sb) = (&w.squads[&a], &w.squads[&b]);
    assert!(
        sa.z > 20.0 && sb.z < -20.0,
        "both squads got through ({}, {})",
        sa.z,
        sb.z
    );
}

/// Two friendly squads sent the same way side by side, starting a metre apart, spread out
/// and walk as two squads; neither is held back.
#[test]
fn friendly_squads_walking_side_by_side_spread_out() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let a = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let b = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, a, 0.0, -25.0);
    place(&mut w, b, 0.5, -24.0);
    quiet(&mut w, &[a, b]);
    mv(&mut w, 0, a, 0.0, 25.0);
    mv(&mut w, 0, b, 0.5, 26.0);
    let mut mid_gap = 0.0f32;
    for t in 0..200 {
        quiet(&mut w, &[a, b]);
        w.step();
        if t == 64 {
            let (sa, sb) = (&w.squads[&a], &w.squads[&b]);
            mid_gap = dist_sq(sa.x, sa.z, sb.x, sb.z).sqrt();
        }
    }
    assert!(
        mid_gap >= 2.5,
        "walking as one blob ({mid_gap:.2} m apart mid-route)"
    );
    let (sa, sb) = (&w.squads[&a], &w.squads[&b]);
    assert!(
        sa.target_pos.is_none() && sb.target_pos.is_none(),
        "both arrived"
    );
    assert!(
        sa.z > 22.0 && sb.z > 22.0,
        "neither held back ({}, {})",
        sa.z,
        sb.z
    );
}

// ---- 2. Friendly vehicles ---------------------------------------------------------------

/// A friendly T-34 driving down a lane with a wall on one side: the men of the friendly squad in
/// its path are clear of the hull when it passes, never pressed into the wall, and unhurt.
/// Milestone 85 (BUG-586): each of them steps aside by himself; their squad used to be moved.
#[test]
fn a_friendly_tank_clears_its_own_infantry_without_pinning_them_to_a_wall() {
    for start_x in [0.8f32, -0.4] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
        assert!(w.squads[&tank].can_crush_infantry());
        // A wall about 2 m to the squad's right (+x) along the whole lane.
        for k in -6..=6 {
            w.nav.set_obstacle_disc(3.6, k as f32 * 2.0, 1.4, true);
        }
        place(&mut w, tank, 0.0, -25.0);
        place(&mut w, inf, start_x, 0.0);
        w.squads.get_mut(&tank).unwrap().facing_yaw = 0.0;
        quiet(&mut w, &[tank, inf]);
        // Everyone takes his place on this side of the wall first.
        for _ in 0..24 {
            w.step();
        }
        mv(&mut w, 0, tank, 0.0, 25.0);
        let m0 = w.squads[&inf].models;
        for _ in 0..120 {
            quiet(&mut w, &[tank, inf]);
            w.step();
            let hull = w.m85_hull_of(&w.squads[&tank]);
            for (x, z) in crate::movement::infantry_gait_tests::men(&w, inf) {
                assert!(
                    !w.nav.is_blocked_world_for(x, z, NavAgent::Infantry),
                    "pressed into the wall at ({x}, {z})"
                );
                assert!(
                    !hull.clips(x, z, 0.3),
                    "start {start_x}: a man at ({x}, {z}) still in the lane as the hull passed"
                );
            }
        }
        assert_eq!(
            w.squads[&inf].models, m0,
            "a friendly tank never hurts its own infantry"
        );
        assert!(
            w.squads[&tank].z > 15.0,
            "the tank drove on ({})",
            w.squads[&tank].z
        );
    }
}

/// A friendly tank reversing away from a squad standing at its nose shoves nobody: its
/// lane is behind the hull.
#[test]
fn a_tank_reversing_away_never_shoves_the_squad_at_its_nose() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let inf = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    place(&mut w, tank, 0.0, -6.0);
    place(&mut w, inf, 0.0, -1.5);
    w.squads.get_mut(&tank).unwrap().facing_yaw = 0.0;
    quiet(&mut w, &[tank, inf]);
    w.apply_commands(
        0,
        &[SimCommand::ReverseMove {
            squad_id: tank,
            x: 0.0,
            z: -26.0,
        }],
    );
    let x0 = w.squads[&inf].x;
    for _ in 0..40 {
        quiet(&mut w, &[tank, inf]);
        w.step();
    }
    assert!(
        w.squads[&tank].z < -10.0,
        "the tank backed away ({})",
        w.squads[&tank].z
    );
    assert!(
        (w.squads[&inf].x - x0).abs() < 0.05,
        "the squad was shoved ({} -> {})",
        x0,
        w.squads[&inf].x
    );
}

// ---- 3. Enemy tanks: dodge and crush ----------------------------------------------------

/// An enemy T-34 bearing down at speed: the healthy squad does not move on the first tick it
/// sees the tank (a human reaction), then sprints sideways out of the lane and survives.
#[test]
fn healthy_infantry_react_then_sidestep_an_enemy_tank() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let tank = w.spawn_squad(0, SquadRole::TankDestroyer).unwrap();
    let inf = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    assert!(w.squads[&tank].can_crush_infantry());
    place(&mut w, inf, 0.0, 0.0);
    let m0 = w.squads[&inf].models;
    let x0 = w.squads[&inf].x;
    let mut z = -12.0f32;
    let mut first = true;
    let mut sprinted_at = None;
    for tick in 0..80 {
        {
            let t = w.squads.get_mut(&tank).unwrap();
            t.x = 0.0;
            t.z = z;
            t.facing_yaw = 0.0;
            t.cur_speed = 5.0;
        }
        quiet(&mut w, &[tank, inf]);
        w.step();
        z += 5.0 * SIM_DT;
        let s = &w.squads[&inf];
        if first {
            assert!((s.x - x0).abs() < 1e-3, "sprinted before reacting");
            assert!(s.crush_notice_secs > 0.0, "the squad noticed the tank");
            first = false;
        }
        if sprinted_at.is_none() && (s.x - x0).abs() > 0.2 {
            sprinted_at = Some(tick);
        }
    }
    let at = sprinted_at.expect("the squad dodged");
    let reaction_ticks = (CRUSH_DODGE_REACTION_SECS / SIM_DT).ceil() as i32;
    assert!(
        at + 1 >= reaction_ticks,
        "sprinted after {} ticks, reaction is {reaction_ticks}",
        at + 1
    );
    assert_eq!(
        w.squads[&inf].models, m0,
        "the healthy squad got out of the way"
    );
    assert!(
        w.squads[&inf].x.abs() > 2.0,
        "out of the lane ({})",
        w.squads[&inf].x
    );
}

/// Drive a crusher by hand straight up the z axis through `inf` at 5 m/s.
fn drive_through(w: &mut SimWorld, tank: SquadId, inf: SquadId, each: impl Fn(&mut Squad)) -> u32 {
    let m0 = w.squads[&inf].models;
    let mut z = -30.0f32;
    while z < 20.0 {
        {
            let t = w.squads.get_mut(&tank).unwrap();
            t.x = 0.0;
            t.z = z;
            t.facing_yaw = 0.0;
            t.cur_speed = 5.0;
        }
        if let Some(s) = w.squads.get_mut(&inf) {
            each(s);
        }
        quiet(w, &[tank, inf]);
        w.step();
        z += 5.0 * SIM_DT;
    }
    m0 - w.squads.get(&inf).map(|s| s.models).unwrap_or(0)
}

/// Pinned, retreating, or caught setting up a team weapon: no dodge, run over. Each crushed
/// soldier is one kill for the tank, and the vet XP comes with it.
#[test]
fn pinned_retreating_and_setting_up_squads_are_run_over_one_soldier_at_a_time() {
    // Pinned.
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let tank = w.spawn_squad(0, SquadRole::TankDestroyer).unwrap();
    let inf = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    place(&mut w, inf, 0.0, 0.0);
    let xp0 = w.squads[&tank].vet_xp;
    let lost = drive_through(&mut w, tank, inf, |s| {
        s.suppression = 1.0;
        s.suppression_status = SuppressionStatus::Pinned;
    });
    assert!(lost >= 2, "pinned squad run over ({lost})");
    assert_eq!(
        w.squads[&tank].infantry_kills, lost,
        "one kill per crushed soldier"
    );
    assert!(w.squads[&tank].vet_xp > xp0, "crush kills earn vet XP");

    // Retreating down the lane: never crushed since Milestone 55 (BUG-098, JD's rule).
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let tank = w.spawn_squad(0, SquadRole::TankDestroyer).unwrap();
    let inf = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    place(&mut w, inf, 0.0, 0.0);
    let lost = drive_through(&mut w, tank, inf, |s| {
        s.retreating = true;
        s.x = 0.0;
        s.z = 0.0;
        s.target_pos = None;
    });
    assert_eq!(lost, 0, "retreating squad spared ({lost})");

    // A mortar team caught half set up.
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let tank = w.spawn_squad(0, SquadRole::TankDestroyer).unwrap();
    let mortar = w.spawn_squad(1, SquadRole::Mortar).unwrap();
    place(&mut w, mortar, 0.0, 0.0);
    let lost = drive_through(&mut w, tank, mortar, |s| {
        s.setup_progress = 0.3;
    });
    assert!(lost >= 1, "a crew caught setting up is run over ({lost})");
}

/// A crush kills only the soldiers under the hull's leading strip, not the whole squad at
/// once: a squad strung out across the lane loses the men in the lane.
#[test]
fn a_crush_kills_only_the_soldiers_under_the_tracks() {
    let mut w = world(Faction::Wehrmacht, Faction::Soviet);
    let tank = w.spawn_squad(0, SquadRole::TankDestroyer).unwrap();
    let inf = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
    place(&mut w, inf, 0.0, 0.0);
    let n = w.squads[&inf].models as usize;
    assert!(n >= 4);
    // One soldier in the lane, the rest well off to the side.
    {
        let s = w.squads.get_mut(&inf).unwrap();
        s.slot_offsets = (0..n)
            .map(|i| {
                if i == 0 {
                    (0.0, 0.0)
                } else {
                    (6.0 + i as f32, 0.0)
                }
            })
            .collect();
        s.slot_goal_offsets = s.slot_offsets.clone();
    }
    let lost = drive_through(&mut w, tank, inf, |s| {
        s.suppression = 1.0;
        s.suppression_status = SuppressionStatus::Pinned;
        s.x = 0.0;
        s.z = 0.0;
        // Soldier 0 stands in the lane until he is gone; the survivors stay well aside.
        let in_lane = s.models as usize == n;
        let m = s.slot_offsets.len();
        s.slot_offsets = (0..m)
            .map(|i| {
                if i == 0 && in_lane {
                    (0.0, 0.0)
                } else {
                    (6.0 + i as f32, 0.0)
                }
            })
            .collect();
        s.slot_goal_offsets = s.slot_offsets.clone();
    });
    assert_eq!(lost, 1, "only the soldier under the tracks died");
}

/// Retail `crush_mode_actions_medium`: a medium crusher (T-34/76) running a soldier over
/// drops to half its top speed for 1.5 s, 0.5 s after the crush.
#[test]
fn a_medium_crusher_slows_after_running_a_soldier_over() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    assert_eq!(
        w.squads[&tank].crush_tier(),
        Some(poz2_map::CrushTier::Medium)
    );
    w.m49_note_crush(tank);
    assert_eq!(
        crush_speed_mult(&w.m49.crush_slow, tank),
        1.0,
        "the slowdown waits its delay"
    );
    for _ in 0..(CRUSH_MEDIUM_SLOW_DELAY_SECS / SIM_DT).round() as usize {
        w.step_m49_after_movement();
    }
    assert_eq!(
        crush_speed_mult(&w.m49.crush_slow, tank),
        CRUSH_MEDIUM_SLOW_MULT
    );
    for _ in 0..(CRUSH_MEDIUM_SLOW_SECS / SIM_DT).round() as usize {
        w.step_m49_after_movement();
    }
    assert_eq!(
        crush_speed_mult(&w.m49.crush_slow, tank),
        1.0,
        "the slowdown wears off"
    );
    assert!(w.m49.crush_slow.is_empty());

    // In motion: a slowed tank tops out at half speed.
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    place(&mut w, tank, 0.0, -60.0);
    w.squads.get_mut(&tank).unwrap().facing_yaw = 0.0;
    quiet(&mut w, &[tank]);
    mv(&mut w, 0, tank, 0.0, 90.0);
    for _ in 0..60 {
        w.step();
    }
    let top = w.squads[&tank].speed;
    w.m49.crush_slow.insert(tank, (0.0, 10.0));
    for _ in 0..30 {
        quiet(&mut w, &[tank]);
        w.step();
    }
    assert!(
        w.squads[&tank].cur_speed <= top * CRUSH_MEDIUM_SLOW_MULT + 0.05,
        "slowed to {}",
        w.squads[&tank].cur_speed
    );
}

// ---- 4. Vehicle traffic and reverse ------------------------------------------------------

/// Two friendly tanks meeting nose to nose in a 9 m alley, one of them hard against the
/// wall on its yielding side: that one holds its line, the other slides past, and neither
/// ends inside a wall or stuck.
#[test]
fn two_tanks_meeting_in_an_alley_slide_past_without_locking_noses() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let a = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    let b = w.spawn_squad(0, SquadRole::LightTank).unwrap();
    // Alley walls at x = -6 and x = +5 from z = -24 to 24.
    for k in -12..=12 {
        w.nav.set_obstacle_disc(-6.5, k as f32 * 2.0, 1.2, true);
        w.nav.set_obstacle_disc(5.5, k as f32 * 2.0, 1.2, true);
    }
    // A drives +z (yields to +x, into the near wall); B drives -z (yields to -x, open).
    place(&mut w, a, 1.5, -22.0);
    place(&mut w, b, 1.5, 22.0);
    w.squads.get_mut(&a).unwrap().facing_yaw = 0.0;
    w.squads.get_mut(&b).unwrap().facing_yaw = std::f32::consts::PI;
    quiet(&mut w, &[a, b]);
    mv(&mut w, 0, a, 1.5, 30.0);
    mv(&mut w, 0, b, 1.5, -30.0);
    for _ in 0..400 {
        quiet(&mut w, &[a, b]);
        w.step();
        for id in [a, b] {
            let s = &w.squads[&id];
            assert!(
                !w.nav.is_blocked_world(s.x, s.z),
                "tank {id} in a wall at ({}, {})",
                s.x,
                s.z
            );
        }
    }
    assert!(
        w.squads[&a].z > 24.0,
        "tank A got through the alley ({})",
        w.squads[&a].z
    );
    assert!(
        w.squads[&b].z < -24.0,
        "tank B got through the alley ({})",
        w.squads[&b].z
    );
}

/// A short plain move behind a tracked hull backs up all the way, even round a detour, and
/// never spins the hull round.
#[test]
fn a_short_move_behind_stays_in_reverse_gear_to_the_end() {
    for (gx, gz, obstacle) in [(2.5f32, -14.0f32, false), (-3.0, -16.0, true)] {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let tank = w.spawn_squad(0, SquadRole::LightTank).unwrap();
        place(&mut w, tank, 0.0, 0.0);
        if obstacle {
            w.nav.set_obstacle_disc(-1.0, -8.0, 1.5, true);
        }
        w.squads.get_mut(&tank).unwrap().facing_yaw = 0.0;
        quiet(&mut w, &[tank]);
        mv(&mut w, 0, tank, gx, gz);
        let mut worst = 0.0f32;
        let mut ticks = 0;
        while w.squads[&tank].target_pos.is_some() && ticks < 300 {
            quiet(&mut w, &[tank]);
            w.step();
            worst = worst.max(wrap_angle(w.squads[&tank].facing_yaw).abs());
            ticks += 1;
        }
        let s = &w.squads[&tank];
        assert!(
            s.target_pos.is_none(),
            "arrived ({}, {}) in {ticks} ticks",
            s.x,
            s.z
        );
        assert!(
            dist_sq(s.x, s.z, gx, gz).sqrt() < 2.0,
            "at the goal ({}, {})",
            s.x,
            s.z
        );
        assert!(
            worst < 1.2,
            "the hull swung round {worst:.2} rad (obstacle {obstacle})"
        );
        assert!(s.reverse_latch.is_none(), "the latch clears on arrival");
    }
}

// ---- 5. BUG-027: A* budget exhaustion ---------------------------------------------------

/// A wall across the map with a gap near x = 0. The goal is reachable, but a tiny A* budget
/// runs out long before it. The route now carries on from the closest cell it reached and
/// threads the gap; it never runs a straight line into the wall.
#[test]
fn an_exhausted_search_carries_on_from_its_best_cell_and_never_cuts_through_the_wall() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    w.nav.set_obstacle_rect(-62.0, 0.0, 56.0, 1.5, 0.0, true);
    w.nav.set_obstacle_rect(62.0, 0.0, 56.0, 1.5, 0.0, true);
    let (start, goal) = ((-60.0f32, -40.0f32), (-4.0f32, 40.0f32));
    let agent = NavAgent::Infantry;
    assert!(
        segment_blocked(&w.nav, start, goal, agent),
        "the straight line crosses the wall"
    );

    let full = w.nav.find_path_for(start.0, start.1, goal.0, goal.1, agent);
    let budgeted = w
        .nav
        .find_path_budgeted(start.0, start.1, goal.0, goal.1, agent, 120);
    for path in [&full, &budgeted] {
        let mut from = start;
        for &p in path.iter() {
            assert!(
                !segment_blocked(&w.nav, from, p, agent),
                "leg {from:?} -> {p:?} cuts through the wall"
            );
            from = p;
        }
    }
    assert!(
        budgeted.len() > 1,
        "not a single straight-line waypoint: {budgeted:?}"
    );
    let end = *budgeted.last().unwrap();
    assert!(
        dist_sq(end.0, end.1, goal.0, goal.1).sqrt() < 1.5,
        "the stitched route reaches the goal: {end:?}"
    );
}

/// A goal behind a pocket the budget cannot get out of: the route ends on the cell that came
/// closest (the squad re-plans from there), not on a straight line through the wall.
#[test]
fn a_search_that_cannot_finish_ends_on_its_best_progress_cell() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    // A U-shaped pocket open to the south; the goal lies north of its closed end.
    w.nav.set_obstacle_rect(0.0, 10.0, 40.0, 1.5, 0.0, true);
    w.nav.set_obstacle_rect(-40.0, -15.0, 1.5, 26.0, 0.0, true);
    w.nav.set_obstacle_rect(40.0, -15.0, 1.5, 26.0, 0.0, true);
    let (start, goal) = ((0.0f32, 0.0f32), (0.0f32, 30.0f32));
    let agent = NavAgent::Infantry;
    let path = w
        .nav
        .find_path_budgeted(start.0, start.1, goal.0, goal.1, agent, 60);
    let mut from = start;
    for &p in &path {
        assert!(
            !segment_blocked(&w.nav, from, p, agent),
            "leg {from:?} -> {p:?} cuts through the wall"
        );
        from = p;
    }
    let end = *path.last().unwrap();
    assert!(
        end.1 < 10.0,
        "stopped short on the near side of the wall: {end:?}"
    );
    // With the full budget the route goes round the pocket.
    let full = w.nav.find_path_for(start.0, start.1, goal.0, goal.1, agent);
    let end = *full.last().unwrap();
    assert!(
        dist_sq(end.0, end.1, goal.0, goal.1).sqrt() < 1.5,
        "full search reaches the goal: {end:?}"
    );
}

// ---- 6. BUG-025: build sites on impassable ground ---------------------------------------

/// Every army's base buildings refuse a site whose footprint covers a cliff or house cell,
/// and keep taking open ground.
#[test]
fn build_sites_on_blocked_ground_are_refused_for_all_five_armies() {
    let armies = [
        Faction::Soviet,
        Faction::Wehrmacht,
        Faction::UsForces,
        Faction::Okw,
        Faction::British,
    ];
    for f in armies {
        let mut w = world(f, Faction::Soviet);
        let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
        let (sx, sz) = (hx * 0.5, hz * 0.5);
        for kind in [
            BuildingKind::Barracks,
            BuildingKind::SupportDepot,
            BuildingKind::MotorPool,
            BuildingKind::TankDepot,
        ] {
            assert!(
                w.can_place_building(sx, sz, kind),
                "{f:?} {kind:?}: open ground takes it"
            );
            assert!(w.build_site_ground_clear(sx, sz, kind));
        }
        // A cliff spur under one edge of the footprint.
        let r = building_obstacle_radius(BuildingKind::Barracks) * BUILD_SITE_GROUND_RING_FRAC;
        w.nav.set_obstacle_disc(sx + r, sz, 2.5, true);
        for kind in [
            BuildingKind::Barracks,
            BuildingKind::SupportDepot,
            BuildingKind::MotorPool,
            BuildingKind::TankDepot,
        ] {
            assert!(
                !w.can_place_building(sx, sz, kind),
                "{f:?} {kind:?}: a cliff under the footprint"
            );
        }
    }
}

/// The order path refuses it too: a Soviet engineer told to build on a cliff spends nothing
/// and places nothing.
#[test]
fn a_build_order_on_a_cliff_is_refused_and_costs_nothing() {
    let mut w = world(Faction::Soviet, Faction::Wehrmacht);
    let eng = w.spawn_squad(0, SquadRole::Pioneer).unwrap();
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    let (sx, sz) = (hx * 0.5, hz * 0.5);
    place(&mut w, eng, sx + 8.0, sz);
    w.nav.set_obstacle_disc(sx, sz, 1.5, true);
    let mp0 = w.players[0].resources.manpower;
    let n0 = w.buildings.len();
    w.apply_commands(
        0,
        &[SimCommand::BuildStructure {
            kind: BuildingKind::Barracks,
            x: sx,
            z: sz,
        }],
    );
    assert_eq!(w.buildings.len(), n0, "nothing placed on the cliff");
    assert_eq!(w.players[0].resources.manpower, mp0, "nothing paid");
}

// ---- 7. BUG-055: shell flight and suppression --------------------------------------------

/// The 81 mm arc: the old fixed 2.1 s fuse is gone; the flight follows range, inside a
/// believable mortar window, and long shots take longer than mid-range ones.
#[test]
fn mortar_flight_follows_the_retail_arc() {
    let arc = ArtilleryArc::MORTAR_81MM;
    let t = |d: f32| arc.flight_secs(d);
    for d in [10.0, 20.0, 35.0, 50.0, 65.0, 80.0] {
        assert!((1.5..=3.3).contains(&t(d)), "{d} m: {:.2} s", t(d));
    }
    assert!(
        t(80.0) > t(40.0) + 0.5,
        "80 m {:.2} s vs 40 m {:.2} s",
        t(80.0),
        t(40.0)
    );
    // Past the reach of the base speed the shell flies near 45 deg: t ~ sqrt(2 d / g).
    assert!((t(80.0) - (2.0 * 80.0 / 25.0f32).sqrt()).abs() < 0.35);
    // A heavier fall (HM-38 120 mm: 27 m/s, 50 m/s^2) lands sooner.
    let hm38 = ArtilleryArc {
        speed: 27.0,
        gravity: 50.0,
        ..arc
    };
    assert!(hm38.flight_secs(60.0) < t(60.0));
}

/// A mortar team's auto-fire shell lands after its arc's flight for the shot it fired, not
/// on a fixed 2.1 s.
#[test]
fn a_mortar_shell_lands_after_its_flight_for_that_range() {
    let fuses: Vec<(f32, f32)> = [30.0f32, 70.0]
        .iter()
        .map(|&range| {
            let mut w = world(Faction::Wehrmacht, Faction::Soviet);
            let mortar = w.spawn_squad(0, SquadRole::Mortar).unwrap();
            let target = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
            place(&mut w, mortar, 0.0, 0.0);
            place(&mut w, target, 0.0, range);
            // A friendly spotter beside the target keeps it in sight; nobody else shoots.
            let spotter = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
            place(&mut w, spotter, 6.0, range - 6.0);
            w.squads.get_mut(&target).unwrap().model_hps = vec![100_000.0; 4];
            let mut shell = None;
            for _ in 0..400 {
                quiet(&mut w, &[target, spotter]);
                w.squads.get_mut(&target).unwrap().x = 0.0;
                w.squads.get_mut(&target).unwrap().z = range;
                w.step();
                if let Some(g) = w.grenades.iter().find(|g| g.source_squad == Some(mortar)) {
                    shell = Some(g.clone());
                    break;
                }
            }
            let g = shell.expect("the mortar fired");
            let d = dist_sq(g.start_x, g.start_z, g.target_x, g.target_z).sqrt();
            let want = w.mortar_shell_flight_secs(&w.squads[&mortar].weapon, d);
            assert!(
                (g.fuse_total - want).abs() < 1e-4,
                "fuse {} vs flight {want}",
                g.fuse_total
            );
            assert!((g.fuse_total - 2.1).abs() > 1e-3 || (want - 2.1).abs() < 1e-3);
            (d, g.fuse_total)
        })
        .collect();
    assert!(
        fuses[1].1 > fuses[0].1 + 0.3,
        "a long shot flies longer: {fuses:?}"
    );
}

/// A keyword off-map strike's shells land their incoming flight after they are fired.
#[test]
fn off_map_shells_land_after_their_incoming_flight() {
    let flight = offmap_shell_flight_secs(Some(ArtilleryArc::OFFMAP_MEDIUM));
    assert!(
        (OFFMAP_SHELL_FLIGHT_MIN_SECS..=OFFMAP_SHELL_FLIGHT_MAX_SECS).contains(&flight),
        "{flight}"
    );
    assert_eq!(
        offmap_shell_flight_secs(None),
        OFFMAP_SHELL_FLIGHT_DEFAULT_SECS
    );
    // A far-off flat arc still lands inside the whistle window.
    let slow = ArtilleryArc {
        speed: 5.0,
        gravity: 5.0,
        speed_per_m: 0.0,
        speed_increment: 0.5,
        high_angle: true,
    };
    assert_eq!(
        offmap_shell_flight_secs(Some(slow)),
        OFFMAP_SHELL_FLIGHT_MAX_SECS
    );
}

/// An off-map shell that carries retail suppression pins infantry round its burst; the same
/// shell without it leaves them alone.
#[test]
fn an_off_map_shell_suppresses_with_its_retail_amount() {
    let run = |supp: f32| {
        let mut w = world(Faction::Soviet, Faction::Wehrmacht);
        let inf = w.spawn_squad(1, SquadRole::LineInfantry).unwrap();
        place(&mut w, inf, 0.0, 3.0);
        w.squads.get_mut(&inf).unwrap().hold_fire = true;
        let id = w.next_fx_id;
        w.next_fx_id += 1;
        if supp > 0.0 {
            w.m49.shell_suppression.insert(id, supp);
        }
        w.grenades.push(ActiveGrenade {
            id,
            owner_team: 0,
            start_x: -20.0,
            start_z: 0.0,
            target_x: 0.0,
            target_z: 0.0,
            fuse_total: SIM_DT,
            fuse_remaining: SIM_DT,
            // Light enough not to kill the squad outright.
            payload: GrenadePayload::Shell {
                radius_dm: 60,
                damage: 1,
            },
            source_player: 0,
            source_name: "Off-map test".into(),
            source_role: SquadRole::LineInfantry,
            source_mortar: true,
            source_squad: None,
        });
        w.step();
        assert!(
            w.m49.shell_suppression.is_empty(),
            "the table entry is used up"
        );
        w.squads.get(&inf).map(|s| s.suppression).unwrap_or(0.0)
    };
    assert_eq!(run(0.0), 0.0, "no authored suppression, none dealt");
    assert!(run(0.8) > 0.2, "an 0.8 shell suppresses ({})", run(0.8));
}

// ---- 8. Live archive --------------------------------------------------------------------

/// The live arcs the sim reads match the retail rounds this milestone was tuned on.
#[test]
fn live_mortar_rounds_carry_the_retail_arcs() {
    let Some(l) = live() else { return };
    let arcs = &l.db.retail_projectile_arcs;
    assert!(
        arcs.len() > 40,
        "artillery projectiles read: {}",
        arcs.len()
    );
    for stem in [
        "grw_34_81mm_mortar_round_mp",
        "aef_m43a1_light_he_81mm_mortar_round_mp",
        "brit_3_inch_mortar_round_slot_1_mp",
    ] {
        assert_eq!(arcs.get(stem), Some(&ArtilleryArc::MORTAR_81MM), "{stem}");
    }
    let hm38 = arcs["russian_hm_38_120mm_mortar_round_mp"];
    assert_eq!(
        (hm38.speed, hm38.gravity, hm38.high_angle),
        (27.0, 50.0, true)
    );
    assert_eq!(
        arcs.get("offmap_usf_medium_artillery_shell_mp"),
        Some(&ArtilleryArc::OFFMAP_MEDIUM)
    );
}

/// Live T-34/76 `crush_ext`: crushes soldiers in medium mode, whose action slows it by half
/// for 1.5 s after 0.5 s; live soldiers turn at 150 deg/s on the move.
#[test]
fn live_crush_and_soldier_movement_match_the_constants() {
    let Some(l) = live() else { return };
    let t34 = l.rgd(&l.ebps["t_34_76_mp"]);
    let ce = |k: &[&str]| t34.root.get_path(k).cloned();
    assert_eq!(
        ce(&["crush_ext", "crushes_humans"]).and_then(|v| v.as_bool()),
        Some(true)
    );
    assert_eq!(
        ce(&["crush_ext", "default_crush_mode"])
            .and_then(|v| v.as_str().map(str::to_string))
            .as_deref(),
        Some("crush_medium")
    );
    let delayed = ["crush_ext", "crush_mode_actions_medium", "delay"];
    let f = |tail: &[&str]| {
        let path: Vec<&str> = delayed.iter().chain(tail).copied().collect();
        t34.root.get_path(&path).and_then(|v| v.as_f32())
    };
    assert_eq!(f(&["delay"]), Some(CRUSH_MEDIUM_SLOW_DELAY_SECS));
    assert_eq!(
        f(&["delayed_actions", "apply_modifiers_action", "duration"]),
        Some(CRUSH_MEDIUM_SLOW_SECS)
    );
    assert_eq!(
        f(&[
            "delayed_actions",
            "apply_modifiers_action",
            "modifiers",
            "speed_maximum_modifier",
            "value"
        ]),
        Some(CRUSH_MEDIUM_SLOW_MULT)
    );
    let rifle = l.rgd(&l.ebps["rifleman_soldier_mp"]);
    assert_eq!(
        rifle
            .root
            .get_path(&["moving_ext", "rotation_rate"])
            .and_then(|v| v.as_f32()),
        Some(150.0)
    );
    assert_eq!(
        rifle
            .root
            .get_path(&["moving_ext", "speed_max"])
            .and_then(|v| v.as_f32()),
        Some(3.0)
    );
}
