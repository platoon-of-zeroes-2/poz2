//! Milestone 80 (BUG-456): how smoothly a squad walks, measured.
//!
//! [`walk`] orders one squad to a point and follows its centre and its soldiers until
//! everyone has stood still, so a test can put numbers on "janky".
use poz2_map::portable_math::PortableMath;
use crate::*;

/// What one walk looked like.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct WalkStats {
    /// Ticks the centre walked.
    pub ticks: u32,
    /// Largest turn of the squad's facing, and of its line of march, in one tick (rad).
    pub max_turn: f32,
    pub max_bend: f32,
    /// Ticks in mid-route on which the centre covered less than 70% of its stride.
    pub slow_ticks: u32,
    /// Metres the soldiers walked after the centre stopped, all together.
    pub settle_m: f32,
    /// Seconds from the centre stopping until the last soldier stood still.
    pub settle_secs: f32,
    /// Soldiers setting off again after they had stood still.
    pub restarts: u32,
    /// Turn (rad) of the facing after the centre stopped, in its largest tick.
    pub arrive_turn: f32,
    /// Man-ticks spent more than 12 m from the squad's centre.
    pub lost_ticks: u32,
}

impl WalkStats {
    pub(crate) fn add(&mut self, o: &Self) {
        self.ticks += o.ticks;
        self.max_turn = self.max_turn.max(o.max_turn);
        self.max_bend = self.max_bend.max(o.max_bend);
        self.slow_ticks += o.slow_ticks;
        self.settle_m += o.settle_m;
        self.settle_secs += o.settle_secs;
        self.restarts += o.restarts;
        self.arrive_turn = self.arrive_turn.max(o.arrive_turn);
        self.lost_ticks += o.lost_ticks;
    }
}

fn men(sq: &Squad) -> Vec<(f32, f32)> {
    sq.slot_offsets
        .iter()
        .take(sq.models as usize)
        .map(|o| (sq.x + o.0, sq.z + o.1))
        .collect()
}

pub(crate) fn walk(w: &mut SimWorld, id: SquadId, x: f32, z: f32) -> WalkStats {
    let owner = w.squads[&id].owner;
    w.apply_commands(
        owner,
        &[SimCommand::Move {
            squad_id: id,
            x,
            z,
            facing: None,
        }],
    );
    follow(w, id)
}

/// Follow a squad that has its order until it has stood still for six seconds.
pub(crate) fn follow(w: &mut SimWorld, id: SquadId) -> WalkStats {
    let mut st = WalkStats::default();
    let mut last_dir: Option<f32> = None;
    let mut still: Vec<u32> = Vec::new();
    let mut stopped_for = 0u32;
    for tick in 0..2400u32 {
        let before = w.squads[&id].clone();
        w.step();
        let sq = &w.squads[&id];
        let turn = wrap_angle(sq.facing_yaw - before.facing_yaw).abs();
        let (dx, dz) = (sq.x - before.x, sq.z - before.z);
        let made = dx.phypot(dz);
        st.lost_ticks += sq
            .slot_offsets
            .iter()
            .take(sq.models as usize)
            .filter(|o| o.0.phypot(o.1) > 12.0)
            .count() as u32;
        if before.target_pos.is_some() {
            st.ticks += 1;
            let end = before.waypoints.last().copied().unwrap_or((sq.x, sq.z));
            let left = dist_sq(end.0, end.1, sq.x, sq.z).sqrt();
            // The turn onto the route and the last steps are not cornering, and the centre
            // sets off at an easy pace while its men come up (Milestone 85).
            if tick > 12 && left > 2.5 {
                st.max_turn = st.max_turn.max(turn);
                if made > 0.05 {
                    let dir = dx.patan2(dz);
                    if let Some(l) = last_dir {
                        let bend = wrap_angle(dir - l).abs();
                        st.max_bend = st.max_bend.max(bend);
                    }
                    last_dir = Some(dir);
                }
                if made < 0.7 * sq.speed * SIM_DT {
                    st.slow_ticks += 1;
                }
            }
            continue;
        }
        st.arrive_turn = st.arrive_turn.max(turn);
        stopped_for += 1;
        let (a, b) = (men(&before), men(sq));
        still.resize(b.len(), 0);
        for (i, (p, q)) in a.iter().zip(&b).enumerate() {
            let step = dist_sq(p.0, p.1, q.0, q.1).sqrt();
            st.settle_m += step;
            if step > 0.02 {
                st.settle_secs = stopped_for as f32 * SIM_DT;
                st.restarts += u32::from(still[i] >= 4);
                still[i] = 0;
            } else {
                still[i] += 1;
            }
        }
        if stopped_for >= 48 {
            break;
        }
    }
    st
}

/// Riflemen-sized squads walking all over three retail maps: the numbers BUG-456 is about.
#[test]
#[ignore = "prints numbers; needs the installed game"]
fn probe_walks_on_retail_maps() {
    for q in [
        "langres.sgb",
        "2p_crossing_in_the_woods.sgb",
        "8p_redball_express.sgb",
    ] {
        if let Some((walks, sum)) = walks_on(q) {
            println!("{q}: {walks} walks {sum:?}");
        }
    }
}

/// One squad walked to every point and a spread of cover on map `q`, added up; `None`
/// without the retail install.
fn walks_on(q: &str) -> Option<(u32, WalkStats)> {
    let lv = crate::combat::veterancy_and_ballistics_tests::live()?;
    let map = ScenarioMap::load_from_vfs(&lv.vfs, q).unwrap();
    let mut w = SimWorld::from_map_with_setup(
        map,
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 80,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    for p in &mut w.players {
        p.resources.manpower = 5000.0;
        p.popcap_max = 500;
    }
    let start: Vec<SquadId> = w.squads.keys().copied().collect();
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    for s in start {
        w.squads.remove(&s);
    }
    w.buildings.retain(|b| b.owner == 0);
    let mut goals: Vec<(f32, f32)> = w.points.iter().map(|p| (p.x + 4.0, p.z + 3.0)).collect();
    let step = (w.map.cover.objects.len() / 18).max(1);
    goals.extend(
        w.map
            .cover
            .objects
            .iter()
            .step_by(step)
            .map(|o| (o.x + o.normal_x * 1.5, o.z + o.normal_z * 1.5)),
    );
    let mut sum = WalkStats::default();
    let mut walks = 0;
    for (x, z) in goals {
        let (hw, hh) = (w.playable_width * 0.45, w.playable_height * 0.45);
        if x.abs() > hw || z.abs() > hh || w.nav.is_blocked_world(x, z) {
            continue;
        }
        let s = walk(&mut w, id, x, z);
        sum.add(&s);
        walks += 1;
    }
    Some((walks, sum))
}

/// BUG-456: on a hedgerow map a squad never stops or snaps round in mid-route, nearly
/// nobody walks on after it has stopped, and no man is left behind. Before, 36 such walks
/// had 60 to 100 halts, 33 men set off again over three maps and men trailed by 80 m.
#[test]
fn live_bug456_squads_flow_across_langres() {
    let Some((walks, s)) = walks_on("langres.sgb") else {
        return;
    };
    assert!(walks >= 30, "{walks} walks");
    assert_eq!(s.slow_ticks, 0, "halts in mid-route: {s:?}");
    let turn = movement::infantry_flow::INFANTRY_TURN_RAD_PER_SEC * SIM_DT + 1e-3;
    assert!(s.max_turn <= turn && s.arrive_turn <= turn, "a snap: {s:?}");
    assert!(
        s.settle_m / walks as f32 <= 4.0,
        "shuffling after arrival: {s:?}"
    );
    assert!(s.restarts <= 2, "men setting off again: {s:?}");
    // One man for five or six seconds, over all the walks: a way round a hedge of his own.
    assert!(s.lost_ticks <= 48, "men left behind: {s:?}");
}

fn field() -> (SimWorld, SquadId) {
    let mut w = SimWorld::from_map_with_setup(
        gameplay_tests::test_map(false),
        ArmyStatsDb::defaults(),
        &MatchSetup {
            seed: 80,
            players: vec![(0, Faction::Soviet), (1, Faction::Wehrmacht)],
        },
    );
    let id = w.spawn_squad(0, SquadRole::LineInfantry).unwrap();
    w.squads.retain(|&s, _| s == id);
    (w, id)
}

/// BUG-456: a right-angled route is rounded: the squad keeps its pace through the corner
/// and its line of march bends over several ticks.
#[test]
fn bug456_a_squad_rounds_a_waypoint_at_full_pace() {
    let (mut w, id) = field();
    let start = (w.squads[&id].x, w.squads[&id].z);
    let nav = w.nav.clone();
    let mut sq = w.squads.remove(&id).unwrap();
    let corner = (start.0 + 10.0, start.1);
    let end = (start.0 + 10.0, start.1 + 10.0);
    sq.waypoints = vec![corner, end];
    sq.target_pos = Some(corner);
    sq.facing_yaw = std::f32::consts::FRAC_PI_2;
    let (mut last, mut slowest, mut bend, mut nearest) = (None, f32::MAX, 0.0f32, f32::MAX);
    for tick in 0..60 {
        let Some(_) = sq.target_pos else { break };
        let at = (sq.x, sq.z);
        movement::infantry_flow::look_ahead(&mut sq, &nav, &[], 0.3);
        let (tx, tz) = sq.target_pos.unwrap();
        let pace = sq.speed;
        let solid = vehicles::vehicle_drive::Solid::default();
        step_squad_travel(&mut sq, &nav, &[], &solid, &[], &[], tx, tz, pace);
        let (dx, dz) = (sq.x - at.0, sq.z - at.1);
        nearest = nearest.min(dist_sq(sq.x, sq.z, corner.0, corner.1).sqrt());
        if tick < 6 || dist_sq(sq.x, sq.z, end.0, end.1) < 6.0 {
            continue;
        }
        slowest = slowest.min(dx.phypot(dz) / (pace * SIM_DT));
        let dir = dx.patan2(dz);
        if let Some(l) = last {
            bend = bend.max(wrap_angle(dir - l).abs());
        }
        last = Some(dir);
    }
    assert!(slowest > 0.95, "slowed to {slowest:.2} of its pace");
    assert!(bend < 0.6, "bent {bend:.2} rad in one tick");
    assert!(nearest < 1.5, "cut the corner by {nearest:.2} m");
    assert!(dist_sq(sq.x, sq.z, end.0, end.1) < 0.1, "and arrives");
}

/// BUG-456: the men walk into the formation the order solved and stay in it: no slot
/// changes hands after the squad stops, and nobody sets off again.
#[test]
fn bug456_slots_stay_with_their_men_on_arrival() {
    let (mut w, id) = field();
    let (x, z) = (w.squads[&id].x, w.squads[&id].z);
    for (dx, dz) in [(24.0, 6.0), (-18.0, 10.0), (3.0, -20.0)] {
        let s = walk(&mut w, id, x + dx, z + dz);
        assert!(s.settle_m < 6.0 && s.restarts == 0, "{s:?}");
        let goals = w.squads[&id].slot_goal_offsets.clone();
        for _ in 0..40 {
            w.step();
            assert_eq!(
                goals, w.squads[&id].slot_goal_offsets,
                "a seat changed hands"
            );
        }
    }
}

/// BUG-456: ordering the same capture again (the AI does every think) changes nothing.
#[test]
fn bug456_a_repeated_capture_order_is_no_new_order() {
    let (mut w, id) = field();
    let point = w.points[0].id;
    let order = [SimCommand::Capture {
        squad_id: id,
        point_id: point,
    }];
    w.apply_commands(0, &order);
    for _ in 0..24 {
        w.step();
    }
    let before = w.squads[&id].clone();
    w.apply_commands(0, &order);
    assert_eq!(before.waypoints, w.squads[&id].waypoints);
    assert_eq!(before.slot_goal_offsets, w.squads[&id].slot_goal_offsets);
    assert_eq!(before.nav_progress.best, w.squads[&id].nav_progress.best);
}

/// Two fences on Red Ball Express meet leaving a gap a man can slip through but no route is
/// planned through. Men who had slipped in hopped on the spot there for good.
#[test]
fn bug456_a_man_in_a_pocket_between_fences_finds_the_gap_out() {
    use crate::pathing::{FootWall, NavAgent};
    let mut w = vehicles::bulletins_and_crush_tests::world(Faction::Soviet, Faction::Wehrmacht);
    // A pen of 6 x 6 m round a cell centre; the east side has a gap of half a metre on the
    // line between two cells.
    let (gw, gh) = w.nav.dims();
    let (cx, cz) = w.nav.cell_center(gw / 2, gh / 4);
    let fence = |x: f32, z: f32, along_x: bool, half_len: f32| FootWall {
        entity_id: 1,
        x: cx + x,
        z: cz + z,
        tangent_x: f32::from(u8::from(along_x)),
        tangent_z: f32::from(u8::from(!along_x)),
        half_len,
        half_depth: 0.1,
        vaultable: false,
        breakable: false,
    };
    w.nav.set_foot_walls(vec![
        fence(0.0, 3.0, true, 3.1),
        fence(0.0, -3.0, true, 3.1),
        fence(-3.0, 0.0, false, 3.1),
        // From -3.1 to 0.75 and from 1.25 to 3.1.
        fence(3.0, -1.175, false, 1.925),
        fence(3.0, 2.175, false, 0.925),
    ]);
    let agent = NavAgent::Infantry;
    let nav = &w.nav;
    let free = |a: (f32, f32), b: (f32, f32)| !nav.foot_step_crosses(a, b);
    let at = (cx + 1.5, cz + 1.0);
    let out = nav
        .foot_pocket_exit(at, agent, &free)
        .expect("a way out of the pen");
    assert!(out.0 > cx + 3.0, "through the gap, not {out:?}");
    assert!(!nav.foot_step_crosses(at, out));
    // Open ground is no pocket, so nobody else is sent anywhere.
    assert_eq!(nav.foot_pocket_exit((cx + 20.0, cz), agent, &free), None);
}
