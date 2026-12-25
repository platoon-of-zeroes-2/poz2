//! Milestone 45b: regressions for the stuck retreats the 20-minute M45 soak
//! (`poz2 soak-test --full`, seed 42) caught (BUG-014).
//!
//! 1. Nordwind, t = 1831..9600: Wehrmacht Grenadiers retreating north ran at 5 m/s in place
//!    at (159.7, 12.2), the lower cusp where two houses' padded Milestone 35 foot discs
//!    overlap (the houses stand 7.9 m apart; each padded disc is 4.8 m). The nav grid knows
//!    nothing of house foot discs, so A* routed the retreat straight through the 2 m gap,
//!    the per-tick detour pass projected its waypoints onto the cusps, and the push-out put
//!    the squad back on the lower cusp every tick. Every re-plan used the same grid and
//!    returned the same route; retreats are never given up, so the squad ran in place until
//!    the 35 s retreat cancel, and the AI ordered it straight back.
//! 2. Red Ball Express, t = 4981..5032: OKW Sturmpioneers retreating west past a house: the
//!    detour corner round its foot disc landed in a hedgerow, so the squad bounced about 2 m
//!    round the corner it could never reach. Both bounces re-centred the M34 watchdog's 1 m
//!    circle, so the watchdog never counted them stalled.
//! 3. Red Ball Express after the fix, t = 8330..9300: a T-34 in a hedgerow pocket, sent on
//!    a straight-line route (A* ran out of budget), shoved 1 to 2 m to and fro by its
//!    neighbour: the same 1 m circle never filled, so the move was never dropped.
use crate::*;
use crate::movement::travel_progress::{
    foot_replan_grid, guard_travel_progress, GuardAction, Replanner, WIDE_GIVE_UP_TICKS,
    WIDE_REPLAN_TICKS,
};

// ---- helpers ------------------------------------------------------------------------

fn duel(f0: Faction, f1: Faction) -> SimWorld {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 45,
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
    sq.hold_fire = true;
}

/// A map house with no blueprint footprint (the soak's heuristic 6 m radius).
fn house(id: u32, x: f32, z: f32) -> WorldBuilding {
    WorldBuilding {
        id,
        entity_id: id,
        x,
        z,
        radius: 6.0,
        hp: 1000.0,
        max_hp: 1000.0,
        num_slots: 6,
        num_squad_slots: 1,
        ..Default::default()
    }
}

/// Two houses 7.9 m apart (Nordwind's pair) straddling the point `m`, side by side across
/// the direction `(ux, uz)`.
fn house_pair(w: &mut SimWorld, m: (f32, f32), (ux, uz): (f32, f32)) {
    let (px, pz) = (-uz, ux);
    w.world_buildings
        .push(house(4501, m.0 + px * 3.95, m.1 + pz * 3.95));
    w.world_buildings
        .push(house(4502, m.0 - px * 3.95, m.1 - pz * 3.95));
}

fn padded_foot_discs(w: &SimWorld) -> Vec<(f32, f32, f32)> {
    w.house_foot_discs()
        .into_iter()
        .map(|(_, x, z, r)| (x, z, r + STRUCTURE_INFANTRY_CLEARANCE))
        .collect()
}

/// Whether the segment `a -> b` passes inside any disc by more than `slack` metres.
fn leg_cuts(a: (f32, f32), b: (f32, f32), discs: &[(f32, f32, f32)], slack: f32) -> bool {
    discs.iter().any(|&(cx, cz, r)| {
        let (sx, sz) = (b.0 - a.0, b.1 - a.1);
        let len2 = (sx * sx + sz * sz).max(1e-6);
        let t = (((cx - a.0) * sx + (cz - a.1) * sz) / len2).clamp(0.0, 1.0);
        let (px, pz) = (a.0 + sx * t, a.1 + sz * t);
        dist_sq(px, pz, cx, cz) < (r - slack).max(0.0).powi(2)
    })
}

/// The soak test's stuck rule: 48 ticks above 0.35 m/s with under 1 m net displacement and
/// never more than 2.5 m from where the window began.
#[derive(Default)]
struct StuckWatch {
    track: std::collections::VecDeque<(f32, f32)>,
}

impl StuckWatch {
    fn stuck(&mut self, sq: &Squad) -> bool {
        if sq.models == 0 || sq.cur_speed <= 0.35 {
            self.track.clear();
            return false;
        }
        self.track.push_back((sq.x, sq.z));
        if self.track.len() > 49 {
            self.track.pop_front();
        }
        if self.track.len() < 49 {
            return false;
        }
        let (x0, z0) = self.track[0];
        let net = dist_sq(sq.x, sq.z, x0, z0).sqrt();
        let roam = self
            .track
            .iter()
            .map(|&(x, z)| dist_sq(x, z, x0, z0))
            .fold(0.0f32, f32::max)
            .sqrt();
        net < 1.0 && roam < 2.5
    }
}

// ---- 1. The foot-aware re-plan ------------------------------------------------------------

#[test]
fn a_foot_aware_replan_routes_round_two_houses_whose_foot_discs_close_the_gap() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    house_pair(&mut w, (0.0, 0.0), (0.0, 1.0));
    let discs = padded_foot_discs(&w);
    // The houses' padded foot discs overlap: no squad on foot fits through the gap.
    assert!(
        discs
            .iter()
            .all(|&(x, z, r)| dist_sq(0.0, 0.0, x, z) < r * r),
        "the gap is closed"
    );
    // Milestone 56 bakes the house footprints into the nav grid, so plain A* goes around.
    w.bake_house_nav();
    assert!(
        w.nav.is_blocked_world_for(0.0, 0.0, NavAgent::Infantry),
        "the gap cell is a house"
    );
    let plain = w
        .nav
        .find_path_for(0.0, -20.0, 0.0, 30.0, NavAgent::Infantry);
    let mut from = (0.0, -20.0);
    for &p in &plain {
        assert!(
            !leg_cuts(from, p, &discs, 0.48),
            "baked leg {from:?} -> {p:?} cuts a house: {plain:?}"
        );
        from = p;
    }

    let foot: Vec<(f32, f32, f32)> = w
        .house_foot_discs()
        .into_iter()
        .map(|(_, x, z, r)| (x, z, r))
        .collect();
    let grid = foot_replan_grid(&w.nav, &foot);
    let path = grid.find_path_for(0.0, -20.0, 0.0, 30.0, NavAgent::Infantry);
    let mut from = (0.0, -20.0);
    for &p in &path {
        assert!(
            discs
                .iter()
                .all(|&(x, z, r)| dist_sq(p.0, p.1, x, z) >= r * r),
            "waypoint {p:?} inside a padded foot disc"
        );
        // The per-tick detour pass only re-routes a leg that passes well inside the padded
        // rim (0.6 of the 1.2 m pad), so the foot-aware legs must not.
        assert!(
            !leg_cuts(from, p, &discs, 0.48),
            "leg {from:?} -> {p:?} cuts a house"
        );
        from = p;
    }
    assert_eq!(
        path.last().copied(),
        Some((0.0, 30.0)),
        "still ends on the goal"
    );
}

#[test]
fn the_garrison_target_house_and_vehicles_keep_the_plain_grid() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    house_pair(&mut w, (0.0, 0.0), (0.0, 1.0));
    w.bake_house_nav();
    let foot: Vec<(f32, f32, f32)> = w
        .house_foot_discs()
        .into_iter()
        .map(|(_, x, z, r)| (x, z, r))
        .collect();
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    put(&mut w, gren, 0.0, -20.0);
    let sq = w.squads[&gren].clone();
    let mut plan = Replanner::with_foot_discs(&w.nav, &foot);
    let plain = w.nav.find_path_for(0.0, -20.0, 0.0, 30.0, sq.nav_agent());
    assert_eq!(
        plan.path(&sq, (0.0, 30.0), false),
        plain,
        "garrison uses the baked grid"
    );
    let around = plan.path(&sq, (0.0, 30.0), true);
    assert!(w.nav.is_blocked_world_for(0.0, 0.0, NavAgent::Infantry));
    assert!(around.iter().all(|p| {
        !w.world_buildings
            .iter()
            .any(|b| b.footprint_contains(p.0, p.1, 0.0))
    }));
}

// ---- 2. The wide watchdog ----------------------------------------------------------------

/// Drive the guard on a squad at speed whose position bounces 2 m between two spots every
/// few ticks (each bounce leaves the M34 watchdog's 1 m circle). Returns every action.
fn bouncing(sq: &mut Squad, nav: &NavGrid, ticks: u16) -> Vec<(u16, GuardAction)> {
    let mut acted = Vec::new();
    for t in 0..ticks {
        if sq.target_pos.is_none() {
            break;
        }
        let (x, z) = if (t / 3) % 2 == 0 {
            (0.0, 0.0)
        } else {
            (2.0, 0.0)
        };
        sq.x = x;
        sq.z = z;
        sq.cur_speed = 5.0;
        match guard_travel_progress(sq, nav) {
            GuardAction::None => {}
            GuardAction::GaveUp => {
                acted.push((t, GuardAction::GaveUp));
                break;
            }
            a => acted.push((t, a)),
        }
        // Whatever the re-plan said, the ground puts it back on the same two spots.
        sq.target_pos = Some((40.0, 0.0));
        sq.waypoints = vec![(40.0, 0.0), (80.0, 0.0)];
    }
    acted
}

#[test]
fn a_move_bouncing_two_metres_in_place_is_dropped_inside_the_soak_window() {
    let w = duel(Faction::Soviet, Faction::Wehrmacht);
    let mut sq = w.squads.values().next().unwrap().clone();
    sq.retreating = false;
    sq.order = OrderKind::None;
    sq.target_pos = Some((40.0, 0.0));
    sq.waypoints = vec![(40.0, 0.0), (80.0, 0.0)];
    let acted = bouncing(&mut sq, &w.nav, 200);
    let gave_up = acted
        .iter()
        .find(|a| a.1 == GuardAction::GaveUp)
        .map(|a| a.0);
    assert!(
        gave_up.is_some_and(|t| t < (WIDE_GIVE_UP_TICKS + 2).min(48)),
        "dropped inside the 6 s soak window: {acted:?}"
    );
    assert!(sq.target_pos.is_none() && sq.cur_speed == 0.0, "halted");
}

#[test]
fn a_retreat_bouncing_in_place_keeps_replanning_and_is_never_dropped() {
    let w = duel(Faction::Soviet, Faction::Wehrmacht);
    let mut sq = w.squads.values().next().unwrap().clone();
    sq.retreating = true;
    sq.order = OrderKind::None;
    sq.target_pos = Some((40.0, 0.0));
    sq.waypoints = vec![(40.0, 0.0), (80.0, 0.0)];
    let acted = bouncing(&mut sq, &w.nav, 200);
    assert!(
        acted.iter().all(|a| a.1 == GuardAction::Replanned),
        "never dropped: {acted:?}"
    );
    let ticks: Vec<u16> = acted.iter().map(|a| a.0).collect();
    // Milestone 71: the trail watchdog re-plans in between, so it is the gaps that count.
    assert!(
        ticks[0] <= WIDE_REPLAN_TICKS
            && ticks.last().is_some_and(|t| *t >= 200 - WIDE_REPLAN_TICKS),
        "{ticks:?}"
    );
    assert!(
        ticks.windows(2).all(|w| w[1] - w[0] <= WIDE_REPLAN_TICKS),
        "re-planned every 3 s ({ticks:?})"
    );
    assert!(sq.retreating, "still on its way home");
}

// ---- 3. The Nordwind retreat, end to end -------------------------------------------------

#[test]
fn a_retreat_through_two_houses_whose_foot_discs_overlap_gets_home() {
    let mut w = duel(Faction::Wehrmacht, Faction::Soviet);
    let gren = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    let (hx, hz) = (w.players[0].hq_x, w.players[0].hq_z);
    // Start 70 m from the HQ toward the middle of the map.
    let d = (hx * hx + hz * hz).sqrt().max(1.0);
    let start = (hx - hx / d * 70.0, hz - hz / d * 70.0);
    put(&mut w, gren, start.0, start.1);
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: gren }]);
    let home = *w.squads[&gren].waypoints.last().expect("a route home");
    // The houses stand side by side across the straight line home, 25 m out.
    let (dx, dz) = (home.0 - start.0, home.1 - start.1);
    let len = (dx * dx + dz * dz).sqrt();
    let u = (dx / len, dz / len);
    let m = (start.0 + u.0 * 25.0, start.1 + u.1 * 25.0);
    put(&mut w, gren, start.0, start.1);
    house_pair(&mut w, m, u);
    w.bake_house_nav();
    assert!(
        w.nav.is_blocked_world_for(m.0, m.1, NavAgent::Infantry),
        "the houses close the gap"
    );
    w.apply_commands(0, &[SimCommand::Retreat { squad_id: gren }]);
    assert!(w.squads[&gren].retreating);

    let discs = padded_foot_discs(&w);
    let mut watch = StuckWatch::default();
    for _ in 0..(60 * SIM_TICK_HZ) {
        w.step();
        let sq = &w.squads[&gren];
        assert!(
            !watch.stuck(sq),
            "stuck at ({:.1}, {:.1}) on the way home",
            sq.x,
            sq.z
        );
        if !sq.retreating {
            break;
        }
    }
    let sq = &w.squads[&gren];
    assert!(
        !sq.retreating,
        "made it home: still retreating at ({:.1}, {:.1})",
        sq.x, sq.z
    );
    let along = (sq.x - start.0) * u.0 + (sq.z - start.1) * u.1;
    assert!(
        along > 25.0 + 8.0,
        "got past the houses ({along:.1} m along)"
    );
    assert!(
        discs
            .iter()
            .all(|&(x, z, r)| dist_sq(sq.x, sq.z, x, z) >= (r - 0.3).powi(2)),
        "never ends inside a house"
    );
}
